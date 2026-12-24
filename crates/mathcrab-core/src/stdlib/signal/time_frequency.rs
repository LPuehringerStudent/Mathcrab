//! How the spectrum of a signal changes with time.

use std::f64::consts::PI;

use crate::error::ValueError;
use crate::stdlib::real_scalar;
use crate::stdlib::util::wrong_arity;
use crate::value::Value;

use super::channels::{Channels, count, from_columns, invalid, whole};
use super::{C64, dft_1d, spectral_window};

/// Frequencies of `stft` when none are given.
const DEFAULT_FREQUENCIES: usize = 64;
/// Largest number of elements in a result.
const MAX_ELEMENTS: usize = 4_000_000;

pub(super) fn dispatch(name: &str, args: &[Value]) -> Option<Result<Value, ValueError>> {
    Some(match name {
        "stft" => short_time_transform(args),
        "timecorr" | "timefreq" => distribution(name, args),
        _ => return None,
    })
}

/// Spectra of blocks of the signal, one in each column.
fn short_time_transform(args: &[Value]) -> Result<Value, ValueError> {
    if !(1..=4).contains(&args.len()) {
        return Err(wrong_arity("stft", "1 to 4", args.len()));
    }
    let signal = Channels::vector(&args[0])?;
    let length = match args.get(1) {
        Some(length) => count(length, 2)?,
        None => DEFAULT_FREQUENCIES,
    };
    let step = match args.get(2) {
        Some(step) => whole(step, 1, length)?,
        None => (length / 2).max(1),
    };
    let window = match args.get(3) {
        Some(window @ (Value::Vector(_) | Value::Matrix(_))) => {
            let window = Channels::real_vector(window)?.plain()?.reals();
            if window.len() > length {
                return Err(invalid(
                    "the window must not be longer than the number of frequencies",
                ));
            }
            window
        }
        kind => {
            let kind = kind.map_or(Ok(1), |kind| whole(kind, 1, 7))?;
            let window = spectral_window(kind, length);
            let energy: f64 = window.iter().map(|weight| weight * weight).sum();
            window.iter().map(|weight| weight / energy.sqrt()).collect()
        }
    };
    let blocks = signal.rows.div_ceil(step);
    check_size(length, blocks)?;
    let columns = (0..blocks)
        .map(|block| {
            let samples = signal.data[block * step..].iter().zip(&window);
            let mut samples: Vec<C64> = samples
                .map(|(sample, weight)| sample.scale(*weight))
                .collect();
            samples.resize(length, C64::zero());
            dft_1d(&samples, -1.0)
        })
        .collect::<Result<Vec<_>, _>>()?;
    from_columns(&columns, &signal.unit)
}

fn check_size(rows: usize, cols: usize) -> Result<(), ValueError> {
    if rows.saturating_mul(cols) > MAX_ELEMENTS {
        return Err(invalid("the result would have too many elements"));
    }
    Ok(())
}

/// Weights of the products `v[i]·v[i + lag]` around a sample `n`: the place
/// `i - n` of the first weight, and the weights from there on.
type Kernel = (isize, Vec<f64>);

/// The kernel of a named distribution at one lag.
fn kernel(kind: &str, lag: usize, damping: f64, length: usize) -> Option<Kernel> {
    let back = lag as isize;
    Some(match kind {
        // The product whose middle is the sample, or the two beside it.
        "wigner" if lag.is_multiple_of(2) => (-back / 2, vec![1.0]),
        "wigner" => (-(back + 1) / 2, vec![0.5, 0.5]),
        // The products that start or end at the sample.
        "marghill" if lag == 0 => (0, vec![1.0]),
        "marghill" => {
            let mut weights = vec![0.0; lag + 1];
            weights[0] = 0.5;
            weights[lag] = 0.5;
            (-back, weights)
        }
        // All products that reach across the sample.
        "cone" => (-back, vec![1.0; lag + 1]),
        "bornjordan" => (-back, vec![1.0 / (lag + 1) as f64; lag + 1]),
        // A bell curve that gets wider with the lag.
        "choiwill" if lag == 0 => (0, vec![1.0]),
        "choiwill" => {
            let factor = PI * PI * damping / (4.0 * (lag * lag) as f64);
            let reach = ((37.0 / factor).sqrt().ceil()).min(length as f64) as isize;
            let first = -reach - back / 2 - back % 2;
            let weights: Vec<f64> = (0..=2 * reach + back % 2)
                .map(|at| {
                    let from_middle = (first + at) as f64 + lag as f64 / 2.0;
                    (-factor * from_middle * from_middle).exp()
                })
                .collect();
            let sum: f64 = weights.iter().sum();
            (first, weights.iter().map(|weight| weight / sum).collect())
        }
        _ => return None,
    })
}

/// The kernel at one lag from a matrix with a column for each lag and a row
/// for each place around the sample.
fn own_kernel(matrix: &Channels, lag: usize) -> Kernel {
    let middle = (matrix.rows - 1) / 2;
    let weights = matrix.column(lag).iter().map(|weight| weight.re).collect();
    (-(middle as isize) - lag.div_ceil(2) as isize, weights)
}

fn distribution(name: &str, args: &[Value]) -> Result<Value, ValueError> {
    let signal = args
        .first()
        .ok_or_else(|| wrong_arity(name, "4 or 5", args.len()))?;
    let signal = Channels::real_vector(signal)?;
    let is_spectrum = name == "timefreq";
    let kind = args.get(1).and_then(|kind| match kind {
        Value::String(kind) => Some(kind.as_str()),
        _ => None,
    });
    // The text "custom" may be left out.
    let own = match (kind, args) {
        (Some("custom"), [_, _, step, matrix]) | (None, [_, step, matrix]) => Some((step, matrix)),
        (Some("custom"), _) => return Err(wrong_arity(name, "4", args.len())),
        _ => None,
    };
    let (kernels, rows, step) = if let Some((step, matrix)) = own {
        let matrix = Channels::real(matrix)?.plain()?;
        let kernels: Vec<Kernel> = (0..matrix.cols)
            .map(|lag| own_kernel(&matrix, lag))
            .collect();
        let rows = if is_spectrum {
            2 * matrix.cols - 1
        } else {
            matrix.cols
        };
        (kernels, rows, count(step, 1)?)
    } else {
        let Some(kind) = kind else {
            return Err(ValueError::TypeMismatch {
                expected: "the name of a distribution, such as \"wigner\"",
                found: args.get(1).unwrap_or(&args[0]).kind(),
            });
        };
        if !(4..=5).contains(&args.len()) {
            return Err(wrong_arity(name, "4 or 5", args.len()));
        }
        let rows = count(&args[2], 1)?;
        let step = count(&args[3], 1)?;
        let damping = match args.get(4) {
            Some(damping) if kind == "choiwill" => real_scalar(damping, "a real number")?,
            _ => 1.0,
        };
        if damping <= 0.0 {
            return Err(invalid("the damping must be greater than 0"));
        }
        let lags = if is_spectrum { rows / 2 + 1 } else { rows };
        // Longer lags than the signal have no products.
        let kernels = (0..lags.min(signal.rows))
            .map(|lag| kernel(kind, lag, damping, signal.rows))
            .collect::<Option<Vec<_>>>()
            .ok_or_else(|| {
                invalid(
                    "the distribution must be \"wigner\", \"cone\", \"bornjordan\", \
                     \"marghill\", \"choiwill\" or \"custom\"",
                )
            })?;
        (kernels, rows, step)
    };
    let cols = signal.rows.div_ceil(step);
    check_size(rows, cols)?;
    let samples = signal.reals();
    let columns = (0..cols)
        .map(|col| {
            let lags = kernels.iter().enumerate();
            let lags = lags.map(|(lag, kernel)| products(&samples, col * step, lag, kernel));
            let mut lags: Vec<C64> = lags.map(|value| C64::new(value, 0.0)).collect();
            if is_spectrum {
                return spectrum(&lags, rows);
            }
            lags.resize(rows, C64::zero());
            Ok(lags)
        })
        .collect::<Result<Vec<_>, _>>()?;
    from_columns(&columns, &signal.unit.times(&signal.unit)?)
}

/// Weighted sum of `v[i]·v[i + lag]` around the sample `at`.
fn products(samples: &[f64], at: usize, lag: usize, (first, weights): &Kernel) -> f64 {
    let place = |index: usize| usize::try_from(at as isize + first + index as isize).ok();
    let sum = weights.iter().enumerate().filter_map(|(index, weight)| {
        let start = place(index)?;
        Some(weight * samples.get(start)? * samples.get(start + lag)?)
    });
    sum.sum()
}

/// Spectrum of the correlation, which is the same for lags in both
/// directions.
fn spectrum(lags: &[C64], length: usize) -> Result<Vec<C64>, ValueError> {
    let mut both = vec![C64::zero(); length];
    for (lag, value) in lags.iter().enumerate().take(length / 2 + 1) {
        both[lag] = *value;
        both[(length - lag) % length] = *value;
    }
    let spectrum = dft_1d(&both, -1.0)?;
    Ok(spectrum
        .into_iter()
        .map(|value| C64::new(value.re / length as f64, 0.0))
        .collect())
}
