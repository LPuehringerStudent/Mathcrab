//! Spectra, correlations, windows, phases and noise.

use std::f64::consts::PI;

use crate::error::ValueError;
use crate::numeric::Number;
use crate::stdlib::interpolation::burg;
use crate::stdlib::real_scalar;
use crate::stdlib::table::Unit;
use crate::stdlib::util::wrong_arity;
use crate::value::Value;

use super::channels::{
    Channels, array, between, complexes, count, from_columns, invalid, real_vector, whole,
};
use super::{C64, dft_1d, spectral_window};

/// Largest value of a spectrum by `music`, where the noise has no part.
const LARGEST_PEAK: f64 = 1.0e8;
/// Largest order of a Walsh function, with 4096 samples.
const MAX_WALSH_ORDER: usize = 12;
/// Products of samples computed one by one.
const DIRECT_PRODUCTS: usize = 4_000_000;

pub(super) fn dispatch(name: &str, args: &[Value]) -> Option<Result<Value, ValueError>> {
    Some(match (name, args) {
        ("chirpz", [signal, low, high, step]) => chirpz(signal, low, high, step),
        ("chirpz", _) => Err(wrong_arity(name, "4", args.len())),
        ("cepstrum", [signal]) => cepstrum(signal),
        ("ccepstrum", [signal]) => complex_cepstrum(signal),
        ("nuttall", [length]) => window(length, 7),
        ("taprect", [length]) => window(length, 2),
        ("cheby", [length, ripple]) => dolph_chebyshev(length, ripple),
        ("costaper", [length, share]) => cosine_taper(length, share),
        ("music", [vectors, noise]) => music(vectors, noise),
        ("covar", [x, y]) => covariance(x, y),
        ("lcorr", [x, y]) => lagged_correlation(x, y),
        ("plcorr", [signal]) => partial_correlation(signal),
        ("burg" | "yulew", [signal, order]) => autoregression(name, signal, order),
        ("phase", [values]) => phase(values),
        ("phasecor", [phases]) => phase_correction(phases),
        ("quantize", [signal, levels]) => quantize(signal, levels),
        ("walsh", [order, index]) => walsh(order, index),
        ("cepstrum" | "ccepstrum" | "nuttall" | "taprect" | "plcorr" | "phase" | "phasecor", _) => {
            Err(wrong_arity(name, "1", args.len()))
        }
        (
            "cheby" | "costaper" | "music" | "covar" | "lcorr" | "burg" | "yulew" | "quantize"
            | "walsh",
            _,
        ) => Err(wrong_arity(name, "2", args.len())),
        _ => return None,
    })
}

// ---------------------------------------------------------------------------
// Spectra
// ---------------------------------------------------------------------------

/// Spectrum at evenly spaced frequencies from `low` up to but not
/// including `high`.
fn chirpz(signal: &Value, low: &Value, high: &Value, step: &Value) -> Result<Value, ValueError> {
    let signal = Channels::new(signal)?;
    let (low, high) = (between(low, 0.0, 1.0)?, between(high, 0.0, 1.0)?);
    let step = real_scalar(step, "a real number")?;
    if low >= high {
        return Err(invalid("the low frequency must be below the high one"));
    }
    if step <= 0.0 {
        return Err(invalid("the step must be greater than 0"));
    }
    let length = ((high - low) / step + 1.0e-9).floor();
    if length < 2.0 {
        return Err(invalid("the step must fit at least twice into the band"));
    }
    if length * signal.rows as f64 > 1.0e8 {
        return Err(invalid("too many frequencies"));
    }
    signal.each_channel(|samples| {
        let at = |k: usize| spectrum_at(samples, low + k as f64 * step);
        Ok((0..length as usize).map(at).collect())
    })
}

fn spectrum_at(samples: &[C64], frequency: f64) -> C64 {
    let terms = samples.iter().enumerate();
    terms.fold(C64::zero(), |sum, (index, sample)| {
        let turn = C64::from_polar(1.0, -2.0 * PI * frequency * index as f64);
        sum.add(sample.mul(turn))
    })
}

/// Spectrum of a signal without a unit. It must not be zero anywhere,
/// because its logarithm follows.
fn spectrum_without_zeros(samples: &[C64]) -> Result<Vec<C64>, ValueError> {
    let spectrum = dft_1d(samples, -1.0)?;
    let largest = spectrum.iter().fold(0.0_f64, |a, b| a.max(b.abs2()));
    if spectrum
        .iter()
        .any(|value| value.abs2() <= 1.0e-30 * largest)
    {
        return Err(invalid(
            "the spectrum of the signal is zero at some frequency, so it has no logarithm",
        ));
    }
    Ok(spectrum)
}

fn real_inverse(spectrum: &[C64]) -> Result<Vec<C64>, ValueError> {
    let scale = 1.0 / spectrum.len() as f64;
    let values = dft_1d(spectrum, 1.0)?;
    Ok(values
        .into_iter()
        .map(|value| C64::new(value.re * scale, 0.0))
        .collect())
}

fn cepstrum(signal: &Value) -> Result<Value, ValueError> {
    Channels::real(signal)?.plain()?.each_channel(|samples| {
        let spectrum = spectrum_without_zeros(samples)?;
        let logs = spectrum.iter().map(|value| 0.5 * value.abs2().ln());
        real_inverse(&complexes(&logs.collect::<Vec<_>>()))
    })
}

/// Cepstrum that keeps the phase. The sign of the signal and its delay by
/// whole samples are left out, otherwise the result would not be real.
fn complex_cepstrum(signal: &Value) -> Result<Value, ValueError> {
    Channels::real(signal)?.plain()?.each_channel(|samples| {
        let spectrum = spectrum_without_zeros(samples)?;
        let length = spectrum.len();
        let half = length / 2;
        let angles: Vec<f64> = spectrum[..=half]
            .iter()
            .map(|value| angle(*value))
            .collect();
        let angles = unwrapped(&angles);
        let first = angles[0];
        let per_sample = 2.0 * PI / length as f64;
        let delay = if half == 0 {
            0.0
        } else {
            ((angles[half] - first) / (per_sample * half as f64)).round()
        };
        let mut logs = vec![C64::zero(); length];
        for k in 0..=half {
            let log = C64::new(
                0.5 * spectrum[k].abs2().ln(),
                angles[k] - first - delay * per_sample * k as f64,
            );
            // The phases of a real signal are odd.
            logs[(length - k) % length] = log.conj();
            logs[k] = log;
        }
        real_inverse(&logs)
    })
}

/// Spectrum from the vectors that belong to the noise.
fn music(vectors: &Value, noise: &Value) -> Result<Value, ValueError> {
    let vectors = Channels::new(vectors)?.plain()?;
    let noise = whole(noise, 1, vectors.cols)?;
    let length = vectors.rows;
    let mut sums = vec![0.0; length / 2 + 1];
    for col in vectors.cols - noise..vectors.cols {
        let spectrum = dft_1d(&vectors.column(col), -1.0)?;
        for (sum, value) in sums.iter_mut().zip(spectrum) {
            *sum += value.abs2();
        }
    }
    let squared = (length * length) as f64;
    let peaks: Vec<f64> = sums
        .iter()
        .map(|sum| (squared / sum).min(LARGEST_PEAK))
        .collect();
    real_vector(&peaks, &Unit::plain())
}

// ---------------------------------------------------------------------------
// Windows
// ---------------------------------------------------------------------------

fn window(length: &Value, kind: usize) -> Result<Value, ValueError> {
    let length = count(length, 2)?;
    real_vector(&spectral_window(kind, length), &Unit::plain())
}

/// Window whose side lobes all have the same height, `ripple` decibels below
/// the main lobe.
fn dolph_chebyshev(length: &Value, ripple: &Value) -> Result<Value, ValueError> {
    let length = count(length, 3)?;
    if length % 2 == 0 {
        return Err(invalid("the length must be odd"));
    }
    let ripple = real_scalar(ripple, "a real number")?;
    if !(ripple > 0.0 && ripple <= 600.0) {
        return Err(invalid("the ripple must be above 0 and at most 600 dB"));
    }
    let order = (length - 1) as f64;
    // The main lobe reaches one ripple above 1.
    let widest = ((1.0 + 10_f64.powf(ripple / 20.0)).acosh() / order).cosh();
    let spectrum: Vec<C64> = (0..length)
        .map(|k| {
            let x = widest * (PI * k as f64 / length as f64).cos();
            let value = if x.abs() <= 1.0 {
                (order * x.acos()).cos()
            } else {
                // The order is even, so the sign does not matter.
                (order * x.abs().acosh()).cosh()
            };
            C64::new(value, 0.0)
        })
        .collect();
    let middle = (length - 1) / 2;
    let values = dft_1d(&spectrum, 1.0)?;
    let peak = values[0].re;
    let ordered: Vec<f64> = (0..length)
        .map(|index| values[index.abs_diff(middle)].re / peak)
        .collect();
    real_vector(&ordered, &Unit::plain())
}

fn cosine_taper(length: &Value, share: &Value) -> Result<Value, ValueError> {
    let length = count(length, 1)?;
    let share = between(share, 0.0, 1.0)?;
    let tapered = (length as f64 * share).floor() as usize;
    let mut window = vec![1.0; length];
    for index in 0..tapered / 2 {
        let value = (PI * (index + 1) as f64 / (tapered + 1) as f64)
            .sin()
            .powi(2);
        window[index] = value;
        window[length - 1 - index] = value;
    }
    real_vector(&window, &Unit::plain())
}

// ---------------------------------------------------------------------------
// Correlations and models
// ---------------------------------------------------------------------------

fn without_mean(samples: &[C64]) -> Vec<C64> {
    let sum = samples
        .iter()
        .fold(C64::zero(), |sum, value| sum.add(*value));
    let mean = sum.scale(1.0 / samples.len() as f64);
    samples.iter().map(|value| value.sub(mean)).collect()
}

/// `Σ x[i + lag]·conj(y[i])` for the lags from 0 up and then the negative
/// ones up to -1.
fn products_by_lag(x: &[C64], y: &[C64]) -> Result<Vec<C64>, ValueError> {
    let length = x.len() + y.len() - 1;
    if x.len() * y.len() <= DIRECT_PRODUCTS {
        let mut out = vec![C64::zero(); length];
        for (i, x) in x.iter().enumerate() {
            for (j, y) in y.iter().enumerate() {
                let at = (i + length - j) % length;
                out[at] = out[at].add(x.mul(y.conj()));
            }
        }
        return Ok(out);
    }
    let size = length.next_power_of_two();
    let transform = |values: &[C64]| {
        let mut padded = values.to_vec();
        padded.resize(size, C64::zero());
        dft_1d(&padded, -1.0)
    };
    let (x_spectrum, y_spectrum) = (transform(x)?, transform(y)?);
    let products: Vec<C64> = x_spectrum
        .iter()
        .zip(&y_spectrum)
        .map(|(x, y)| x.mul(y.conj()).scale(1.0 / size as f64))
        .collect();
    let all = dft_1d(&products, 1.0)?;
    let is_real = x.iter().chain(y).all(|value| value.im == 0.0);
    let kept = all[..x.len()].iter().chain(&all[size + 1 - y.len()..]);
    Ok(kept
        .map(|value| C64::new(value.re, if is_real { 0.0 } else { value.im }))
        .collect())
}

fn covariance(x: &Value, y: &Value) -> Result<Value, ValueError> {
    let (x, y) = (Channels::new(x)?, Channels::new(y)?);
    if x.cols != y.cols {
        return Err(invalid("array size mismatch"));
    }
    let columns = (0..x.cols)
        .map(|col| products_by_lag(&without_mean(&x.column(col)), &without_mean(&y.column(col))))
        .collect::<Result<Vec<_>, _>>()?;
    from_columns(&columns, &x.unit.times(&y.unit)?)
}

fn lagged_correlation(x: &Value, y: &Value) -> Result<Value, ValueError> {
    let (x, y) = (Channels::real_vector(x)?, Channels::real_vector(y)?);
    if x.rows != y.rows {
        return Err(invalid("array size mismatch"));
    }
    let (x, y) = (without_mean(&x.data), without_mean(&y.data));
    let energy = |values: &[C64]| values.iter().map(|value| value.abs2()).sum::<f64>();
    let size = (energy(&x) * energy(&y)).sqrt();
    if size == 0.0 {
        return Err(invalid("a constant signal has no correlation"));
    }
    let products = products_by_lag(&y, &x)?;
    let correlation: Vec<f64> = products[..x.len()]
        .iter()
        .map(|value| value.re / size)
        .collect();
    real_vector(&correlation, &Unit::plain())
}

/// The model of each order up to `order` from the autocorrelation: its last
/// coefficient, and all coefficients of the last model.
fn levinson(correlation: &[f64], order: usize) -> (Vec<f64>, Vec<f64>) {
    let mut coefficients: Vec<f64> = Vec::with_capacity(order);
    let mut partial = Vec::with_capacity(order);
    let mut error = correlation[0];
    for k in 0..order {
        let known = coefficients.iter().enumerate();
        let explained: f64 = known.map(|(i, value)| value * correlation[k - i]).sum();
        // Without any error left, there is nothing to improve.
        let reflection = if error <= 0.0 {
            0.0
        } else {
            (correlation[k + 1] - explained) / error
        };
        let previous = coefficients.clone();
        for (i, coefficient) in coefficients.iter_mut().enumerate() {
            *coefficient -= reflection * previous[k - 1 - i];
        }
        coefficients.push(reflection);
        partial.push(reflection);
        error *= 1.0 - reflection * reflection;
    }
    (partial, coefficients)
}

/// Autocorrelation for the lags up to `order`.
fn autocorrelation(samples: &[C64], order: usize) -> Result<Vec<f64>, ValueError> {
    let products = products_by_lag(samples, samples)?;
    Ok(products[..=order].iter().map(|value| value.re).collect())
}

fn partial_correlation(signal: &Value) -> Result<Value, ValueError> {
    let samples = without_mean(&Channels::real_vector(signal)?.data);
    let correlation = autocorrelation(&samples, samples.len() - 1)?;
    if correlation[0] == 0.0 {
        return Err(invalid("a constant signal has no correlation"));
    }
    if samples.len() > 10_000 {
        return Err(invalid("the signal must have at most 10000 samples"));
    }
    let (partial, _) = levinson(&correlation, samples.len() - 1);
    let all: Vec<f64> = std::iter::once(1.0).chain(partial).collect();
    real_vector(&all, &Unit::plain())
}

fn autoregression(name: &str, signal: &Value, order: &Value) -> Result<Value, ValueError> {
    let signal = Channels::real_vector(signal)?;
    if signal.rows < 2 {
        return Err(invalid("the signal must have at least 2 samples"));
    }
    let order = whole(order, 1, (signal.rows - 1).min(5_000))?;
    let coefficients = if name == "burg" {
        burg(&signal.reals(), order)
    } else {
        levinson(&autocorrelation(&signal.data, order)?, order).1
    };
    let filter: Vec<f64> = std::iter::once(1.0)
        .chain(coefficients.into_iter().map(|value| -value))
        .collect();
    real_vector(&filter, &Unit::plain())
}

// ---------------------------------------------------------------------------
// Phases, levels and Walsh functions
// ---------------------------------------------------------------------------

/// Angle above -π and up to π.
fn angle(value: C64) -> f64 {
    // Adding zero turns -0.0 into +0.0, which would give -π.
    (value.im + 0.0).atan2(value.re + 0.0)
}

fn phase(values: &Value) -> Result<Value, ValueError> {
    let is_scalar = matches!(values, Value::Number(_) | Value::Quantity(_));
    let values = if is_scalar {
        Channels::new(&Value::vector(vec![values.clone()])?)?
    } else {
        Channels::new(values)?
    };
    let phases: Vec<f64> = values.data.iter().map(|value| angle(*value)).collect();
    if is_scalar {
        return Ok(Value::Number(Number::real(phases[0])?));
    }
    array(
        values.rows,
        values.cols,
        &complexes(&phases),
        &Unit::plain(),
    )
}

/// Phases without jumps of more than half a turn.
fn unwrapped(phases: &[f64]) -> Vec<f64> {
    let mut turns = 0.0;
    let mut previous = phases[0];
    phases
        .iter()
        .map(|&phase| {
            let jump = phase - previous;
            if jump.abs() > PI {
                turns -= (jump / (2.0 * PI)).round();
            }
            previous = phase;
            phase + 2.0 * PI * turns
        })
        .collect()
}

fn phase_correction(phases: &Value) -> Result<Value, ValueError> {
    Channels::real(phases)?.plain()?.each_channel(|phases| {
        let phases: Vec<f64> = phases.iter().map(|value| value.re).collect();
        Ok(complexes(&unwrapped(&phases)))
    })
}

fn quantize(signal: &Value, levels: &Value) -> Result<Value, ValueError> {
    let mut signal = Channels::real(signal)?;
    let levels = count(levels, 1)?;
    let values = signal.reals();
    let low = values.iter().copied().fold(f64::INFINITY, f64::min);
    let high = values.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let step = (high - low) / (levels - 1) as f64;
    for value in &mut signal.data {
        value.re = if levels == 1 {
            low + (high - low) / 2.0
        } else if step == 0.0 {
            low
        } else {
            low + ((value.re - low) / step + 0.5).floor() * step
        };
    }
    array(signal.rows, signal.cols, &signal.data, &signal.unit)
}

/// Product of the square waves that the bits of `index` select.
fn walsh(order: &Value, index: &Value) -> Result<Value, ValueError> {
    let order = whole(order, 0, MAX_WALSH_ORDER)?;
    let length = 1_usize << order;
    let index = whole(index, 0, length - 1)?;
    let values: Vec<f64> = (0..length)
        .map(|at| {
            let falls = (0..order)
                .filter(|bit| index >> bit & 1 == 1 && at >> (order - 1 - bit) & 1 == 1)
                .count();
            if falls % 2 == 0 { 1.0 } else { -1.0 }
        })
        .collect();
    real_vector(&values, &Unit::plain())
}

/// Noise whose power falls with the frequency, from noise with the same
/// power everywhere.
pub(crate) fn pink_noise(samples: &[f64]) -> Result<Vec<f64>, ValueError> {
    let length = samples.len();
    let mut spectrum = dft_1d(&complexes(samples), -1.0)?;
    let mut power = 0.0;
    for (k, value) in spectrum.iter_mut().enumerate() {
        let frequency = k.min(length - k) as f64;
        let share = if k == 0 { 0.0 } else { 1.0 / frequency };
        power += share;
        *value = value.scale(share.sqrt());
    }
    let scale = (length as f64 / power).sqrt();
    let noise = real_inverse(&spectrum)?;
    Ok(noise.into_iter().map(|value| value.re * scale).collect())
}
