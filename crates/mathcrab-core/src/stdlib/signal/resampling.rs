//! Signals at another sampling rate.

use crate::error::ValueError;
use crate::stdlib::util::wrong_arity;
use crate::value::Value;

use super::channels::{Channels, complexes, count, invalid, whole};
use super::filters::smooth_lowpass;
use super::{C64, dft_1d};

/// Largest factor between the two sampling rates.
const MAX_FACTOR: usize = 100_000;
/// Length of the filter that `multirate` uses on its own.
const FILTER_LENGTH: usize = 32;
/// Edge of that filter: nine tenths of the band that can pass.
const PASSED: f64 = 0.45;

pub(super) fn dispatch(name: &str, args: &[Value]) -> Option<Result<Value, ValueError>> {
    Some(match (name, args) {
        ("upsample", [signal, factor]) => upsample(signal, factor),
        ("upsample", _) => Err(wrong_arity(name, "2", args.len())),
        ("resample", [signal, down, up]) => resample(signal, down, up),
        ("resample", _) => Err(wrong_arity(name, "3", args.len())),
        ("multirate", [signal, up, down]) => multirate(signal, up, down, None),
        ("multirate", [signal, up, down, filter]) => multirate(signal, up, down, Some(filter)),
        ("multirate", _) => Err(wrong_arity(name, "3 or 4", args.len())),
        _ => return None,
    })
}

/// A periodic signal at `factor` times as many places. The number of places
/// is even.
fn interpolated(samples: &[C64], factor: usize) -> Result<Vec<C64>, ValueError> {
    let count = samples.len();
    let length = (count * factor).next_multiple_of(2);
    let spectrum = dft_1d(samples, -1.0)?;
    let mut padded = vec![C64::zero(); length];
    for (k, value) in spectrum.iter().enumerate() {
        if 2 * k < count {
            padded[k] = *value;
        } else if 2 * k > count {
            padded[length - (count - k)] = *value;
        } else {
            // Half of the highest frequency belongs to each direction.
            padded[k] = padded[k].add(value.scale(0.5));
            padded[length - k] = padded[length - k].add(value.scale(0.5));
        }
    }
    let is_real = samples.iter().all(|value| value.im == 0.0);
    let mut out = dft_1d(&padded, 1.0)?;
    for value in &mut out {
        *value = value.scale(1.0 / count as f64);
        if is_real {
            value.im = 0.0;
        }
    }
    Ok(out)
}

fn upsample(signal: &Value, factor: &Value) -> Result<Value, ValueError> {
    let factor = whole(factor, 1, MAX_FACTOR)?;
    Channels::new(signal)?.each_channel(|samples| interpolated(samples, factor))
}

fn resample(signal: &Value, down: &Value, up: &Value) -> Result<Value, ValueError> {
    let (down, up) = (whole(down, 1, MAX_FACTOR)?, whole(up, 1, MAX_FACTOR)?);
    Channels::new(signal)?.each_channel(|samples| {
        let fine = interpolated(samples, up)?;
        let length = fine.len() / down;
        if length == 0 {
            return Err(invalid("the signal is too short for these factors"));
        }
        Ok(fine.into_iter().step_by(down).take(length).collect())
    })
}

fn multirate(
    signal: &Value,
    up: &Value,
    down: &Value,
    filter: Option<&Value>,
) -> Result<Value, ValueError> {
    let signal = Channels::new(signal)?;
    let (up, down) = (count(up, 1)?, count(down, 1)?);
    if up.max(down) > MAX_FACTOR {
        return Err(invalid("the factor is too large"));
    }
    let taps = match filter {
        Some(filter) => Channels::vector(filter)?.plain()?.data,
        None => {
            let edge = PASSED / up.max(down) as f64;
            let taps = smooth_lowpass(edge, FILTER_LENGTH);
            complexes(&taps)
                .into_iter()
                .map(|tap| tap.scale(up as f64))
                .collect()
        }
    };
    // The first samples only show how the filter starts.
    let skipped = taps.len() / (2 * down);
    let length = (up * (signal.rows + skipped) / down).saturating_sub(skipped);
    if length == 0 {
        return Err(invalid("the signal is too short for these factors"));
    }
    signal.each_channel(|samples| {
        let sample = |index: usize| {
            // Place in the signal with `up - 1` zeros between two samples.
            let place = (down * (index + skipped + 1)) as isize - up as isize;
            let first = place.rem_euclid(up as isize) as usize;
            let mut sum = C64::zero();
            for (back, tap) in taps.iter().skip(first).step_by(up).enumerate() {
                let at = place.div_euclid(up as isize) - back as isize;
                if let Some(value) = usize::try_from(at).ok().and_then(|at| samples.get(at)) {
                    sum = sum.add(tap.mul(*value));
                }
            }
            sum
        };
        Ok((0..length).map(sample).collect())
    })
}
