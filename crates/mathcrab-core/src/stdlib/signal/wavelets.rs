//! Wavelet transforms and local cosine transforms.

use std::f64::consts::{FRAC_PI_4, PI, SQRT_2};

use crate::error::ValueError;
use crate::stdlib::real_scalar;
use crate::stdlib::util::wrong_arity;
use crate::value::Value;

use super::channels::{Channels, array, complexes, invalid, real_vector, whole};
use super::{C64, dft_1d};

/// Levels of a transform; more would need arrays beyond any limit.
const MAX_LEVEL: usize = 30;

/// Filter with four coefficients by Daubechies.
const DAUBECHIES: [f64; 4] = {
    const SQRT_3: f64 = 1.732_050_807_568_877_2;
    const SCALE: f64 = 4.0 * SQRT_2;
    [
        (1.0 + SQRT_3) / SCALE,
        (3.0 + SQRT_3) / SCALE,
        (3.0 - SQRT_3) / SCALE,
        (1.0 - SQRT_3) / SCALE,
    ]
};

/// Biorthogonal filters with 5 and 7 coefficients, from the middle outwards
/// and without their factor `√2`. The other pair for the way back has the same
/// numbers with alternating signs.
const SMOOTH: [f64; 4] = [3.0 / 5.0, 1.0 / 4.0, -1.0 / 20.0, 0.0];
const DETAIL: [f64; 4] = [-17.0 / 28.0, 73.0 / 280.0, 3.0 / 56.0, -3.0 / 280.0];

pub(super) fn dispatch(name: &str, args: &[Value]) -> Option<Result<Value, ValueError>> {
    Some(match (name, args) {
        ("wave", [values]) => wave(values, false),
        ("iwave", [values]) => wave(values, true),
        ("wave2d", [image, level]) => wave2d(image, level, false),
        ("iwave2d", [image, level]) => wave2d(image, level, true),
        ("wavescale", [image, level, low, high]) => wavescale(image, level, low, high),
        ("cpt", [values, level]) => cosine_packets(values, level),
        ("wave" | "iwave", _) => Err(wrong_arity(name, "1", args.len())),
        ("wave2d" | "iwave2d" | "cpt", _) => Err(wrong_arity(name, "2", args.len())),
        ("wavescale", _) => Err(wrong_arity(name, "4", args.len())),
        _ => return None,
    })
}

fn wave(values: &Value, inverse: bool) -> Result<Value, ValueError> {
    let input = Channels::real_vector(values)?;
    if !input.rows.is_power_of_two() {
        return Err(invalid("the number of rows must be a power of 2"));
    }
    let mut data = input.reals();
    let mut length = if inverse { 4 } else { input.rows };
    while (4..=input.rows).contains(&length) {
        daubechies_step(&mut data[..length], inverse);
        length = if inverse { 2 * length } else { length / 2 };
    }
    real_vector(&data, &input.unit)
}

fn daubechies_step(data: &mut [f64], inverse: bool) {
    let [a, b, c, d] = DAUBECHIES;
    let half = data.len() / 2;
    let mut out = vec![0.0; data.len()];
    for k in 0..half {
        let at = [0, 1, 2, 3].map(|offset| (2 * k + offset) % data.len());
        let (low, high) = ([a, b, c, d], [d, -c, b, -a]);
        // The detail of the first pair stands behind the one that wraps
        // around the end.
        let detail = half + (k + 1) % half;
        for (index, at) in at.into_iter().enumerate() {
            if inverse {
                out[at] += low[index] * data[k] + high[index] * data[detail];
            } else {
                out[k] += low[index] * data[at];
                out[detail] += high[index] * data[at];
            }
        }
    }
    data.copy_from_slice(&out);
}

/// An image whose sides `level` halvings divide.
fn image_input(image: &Value, level: &Value) -> Result<(Channels, usize), ValueError> {
    let image = Channels::real(image)?;
    let level = whole(level, 0, MAX_LEVEL)?;
    let side = 1_usize << level;
    if image.rows % side != 0 || image.cols % side != 0 {
        return Err(invalid(format!(
            "the numbers of rows and columns must be divisible by {side}"
        )));
    }
    Ok((image, level))
}

fn wave2d(image: &Value, level: &Value, inverse: bool) -> Result<Value, ValueError> {
    let (image, level) = image_input(image, level)?;
    let (rows, cols) = (image.rows, image.cols);
    let mut data = image.reals();
    let step = if inverse {
        biorthogonal_inverse
    } else {
        biorthogonal
    };
    let mut levels: Vec<usize> = (0..level).collect();
    if inverse {
        levels.reverse();
    }
    for level in levels {
        let (height, width) = (rows >> level, cols >> level);
        for row in 0..height {
            let line = row * cols..row * cols + width;
            let out = step(&data[line.clone()]);
            data[line].copy_from_slice(&out);
        }
        for col in 0..width {
            let line: Vec<f64> = (0..height).map(|row| data[row * cols + col]).collect();
            for (row, value) in step(&line).into_iter().enumerate() {
                data[row * cols + col] = value;
            }
        }
    }
    array(rows, cols, &complexes(&data), &image.unit)
}

/// Offsets around the middle of a filter with the coefficients there.
fn taps(filter: [f64; 4]) -> impl Iterator<Item = (isize, f64)> {
    (-3..=3).map(move |offset: isize| (offset, SQRT_2 * filter[offset.unsigned_abs()]))
}

fn wrapped(at: isize, length: usize) -> usize {
    at.rem_euclid(length as isize) as usize
}

/// Averages in the first half, details in the second one.
fn biorthogonal(data: &[f64]) -> Vec<f64> {
    let half = data.len() / 2;
    let mut out = vec![0.0; data.len()];
    for k in 0..half {
        for (filter, slot, middle) in [(SMOOTH, k, 2 * k), (DETAIL, half + k, 2 * k + 1)] {
            for (offset, weight) in taps(filter) {
                out[slot] += weight * data[wrapped(middle as isize + offset, data.len())];
            }
        }
    }
    out
}

fn biorthogonal_inverse(data: &[f64]) -> Vec<f64> {
    let half = data.len() / 2;
    let mut out = vec![0.0; data.len()];
    // Every second coefficient of the other filter with the opposite sign.
    let flipped = |filter: [f64; 4]| [-filter[0], filter[1], -filter[2], filter[3]];
    let (smooth, detail) = (flipped(DETAIL), flipped(SMOOTH));
    for k in 0..half {
        for (filter, slot, middle) in [(smooth, k, 2 * k), (detail, half + k, 2 * k + 1)] {
            for (offset, weight) in taps(filter) {
                out[wrapped(middle as isize + offset, data.len())] += weight * data[slot];
            }
        }
    }
    out
}

/// Every part of a transformed image stretched to the same range.
fn wavescale(image: &Value, level: &Value, low: &Value, high: &Value) -> Result<Value, ValueError> {
    let (image, level) = image_input(image, level)?;
    let low = real_scalar(low, "a real number")?;
    let high = real_scalar(high, "a real number")?;
    let (rows, cols) = (image.rows, image.cols);
    let mut data = image.reals();
    let mut parts = vec![(0, rows >> level, 0, cols >> level)];
    for level in 1..=level {
        let (height, width) = (rows >> level, cols >> level);
        parts.extend([
            (0, height, width, 2 * width),
            (height, 2 * height, 0, width),
            (height, 2 * height, width, 2 * width),
        ]);
    }
    for (top, bottom, left, right) in parts {
        let places: Vec<usize> = (top..bottom)
            .flat_map(|row| (left..right).map(move |col| row * cols + col))
            .collect();
        let values = || places.iter().map(|&at| data[at]);
        let least = values().fold(f64::INFINITY, f64::min);
        let most = values().fold(f64::NEG_INFINITY, f64::max);
        let stretch = if most > least {
            (high - low) / (most - least)
        } else {
            0.0
        };
        for at in places {
            data[at] = low + (data[at] - least) * stretch;
        }
    }
    array(
        rows,
        cols,
        &complexes(&data),
        &crate::stdlib::table::Unit::plain(),
    )
}

/// Local cosine transforms with 1, 2, 4, … blocks, one array for each level.
fn cosine_packets(values: &Value, level: &Value) -> Result<Value, ValueError> {
    let input = Channels::real(values)?;
    let level = whole(level, 0, MAX_LEVEL - 1)?;
    let side = 1_usize << (level + 1);
    let is_vector = input.cols == 1;
    if input.rows % side != 0 || !is_vector && input.cols % side != 0 {
        return Err(invalid(format!(
            "the numbers of rows and columns must be divisible by {side}"
        )));
    }
    let (rows, cols) = (input.rows, input.cols);
    let mut packets = Vec::with_capacity(level + 1);
    for depth in 0..=level {
        let mut data = input.reals();
        for col in 0..cols {
            let line: Vec<f64> = (0..rows).map(|row| data[row * cols + col]).collect();
            for (row, value) in local_cosine(&line, rows >> depth, (rows >> level) / 2)?
                .into_iter()
                .enumerate()
            {
                data[row * cols + col] = value;
            }
        }
        if !is_vector {
            for line in data.chunks_mut(cols) {
                let out = local_cosine(line, cols >> depth, (cols >> level) / 2)?;
                line.copy_from_slice(&out);
            }
        }
        packets.push(array(rows, cols, &complexes(&data), &input.unit)?);
    }
    Value::vector(packets)
}

/// Cosine transforms of type IV of neighbouring blocks, which overlap by
/// `reach` samples on both sides. The ends of the data are neighbours too.
fn local_cosine(data: &[f64], block: usize, reach: usize) -> Result<Vec<f64>, ValueError> {
    let count = data.len();
    // Rises from 0 at `-reach` to 1 at `reach`.
    let taper = |at: f64| {
        let part = (at / reach as f64).clamp(-1.0, 1.0);
        (FRAC_PI_4 * (1.0 + (PI / 2.0 * part).sin())).sin()
    };
    let scale = (2.0 / block as f64).sqrt();
    let mut out = Vec::with_capacity(count);
    for start in (0..count).step_by(block) {
        // Overlapping samples folded back into the block.
        let folded: Vec<f64> = (0..block)
            .map(|at| {
                let place = at as f64 + 0.5;
                let mut value = data[start + at];
                if at < reach {
                    let outside = data[(start + count - 1 - at) % count];
                    value = value * taper(place) + outside * taper(-place);
                }
                if block - 1 - at < reach {
                    let place = block as f64 - place;
                    let outside = data[(start + 2 * block - 1 - at) % count];
                    value = value * taper(place) - outside * taper(-place);
                }
                value
            })
            .collect();
        out.extend(cosine_iv(&folded)?.into_iter().map(|value| value * scale));
    }
    Ok(out)
}

/// `Σ x·cos(π(j + 1/2)(k + 1/2)/n)`.
fn cosine_iv(values: &[f64]) -> Result<Vec<f64>, ValueError> {
    let count = values.len() as f64;
    let turn = |index: usize| C64::from_polar(1.0, -PI * (index as f64 + 0.5) / (2.0 * count));
    // With `z = x·e^(-iπj/2n)` padded to twice the length, the sum is
    // the real part of its Fourier transform turned back.
    let mut padded: Vec<C64> = values
        .iter()
        .enumerate()
        .map(|(j, value)| C64::from_polar(*value, -PI * j as f64 / (2.0 * count)))
        .collect();
    padded.resize(2 * values.len(), C64::zero());
    let transformed = dft_1d(&padded, -1.0)?;
    Ok((0..values.len())
        .map(|k| transformed[k].mul(turn(k)).re)
        .collect())
}
