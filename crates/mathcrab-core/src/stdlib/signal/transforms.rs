//! Fourier, Hartley, sine and cosine transforms.

use std::f64::consts::PI;

use crate::error::ValueError;
use crate::stdlib::util::wrong_arity;
use crate::value::Value;

use super::channels::{Channels, array, complexes, invalid};
use super::{C64, dft_1d, dft_2d};

pub(super) fn dispatch(name: &str, args: &[Value]) -> Option<Result<Value, ValueError>> {
    let run: fn(&Value) -> Result<Value, ValueError> = match name {
        "dft" => |x| fourier(x, -1.0),
        "idft" => |x| fourier(x, 1.0),
        "dftr" => real_fourier,
        "idftr" => inverse_real_fourier,
        "dht" => |x| each_real(x, |values| hartley(values, 1.0 / values.len() as f64)),
        "idht" => |x| each_real(x, |values| hartley(values, 1.0)),
        "sintr" => |x| each_real(x, |values| sine(values, 1.0)),
        "isintr" => |x| each_real(x, |values| sine(values, 2.0 / values.len() as f64)),
        "dct" => |x| cosine_2d(x, cosine),
        "idct" => |x| cosine_2d(x, inverse_cosine),
        _ => return None,
    };
    Some(match args {
        [value] => run(value),
        _ => Err(wrong_arity(name, "1", args.len())),
    })
}

/// `Σ x·exp(-2πi·j·k/n)`, or the inverse with the factor `1/n`.
fn fourier(value: &Value, sign: f64) -> Result<Value, ValueError> {
    let Channels {
        rows,
        cols,
        mut data,
        unit,
    } = Channels::new(value)?;
    if cols == 1 {
        data = dft_1d(&data, sign)?;
    } else {
        dft_2d(&mut data, rows, cols, sign)?;
    }
    if sign > 0.0 {
        let scale = 1.0 / data.len() as f64;
        data.iter_mut()
            .for_each(|value| *value = value.scale(scale));
    }
    array(rows, cols, &data, &unit)
}

/// The first half of `dft`; the other half of a real signal mirrors it.
fn real_fourier(value: &Value) -> Result<Value, ValueError> {
    let mut input = Channels::new(value)?;
    input.data.iter_mut().for_each(|value| value.im = 0.0);
    let is_vector = input.cols == 1;
    let length = if is_vector { input.rows } else { input.cols };
    if length % 2 != 0 {
        return Err(invalid(if is_vector {
            "the number of rows must be even"
        } else {
            "the number of columns must be even"
        }));
    }
    let half = length / 2 + 1;
    if is_vector {
        let data = dft_1d(&input.data, -1.0)?;
        return array(half, 1, &data[..half], &input.unit);
    }
    let (rows, cols) = (input.rows, input.cols);
    dft_2d(&mut input.data, rows, cols, -1.0)?;
    let data: Vec<C64> = input
        .data
        .chunks(cols)
        .flat_map(|row| row[..half].iter().copied())
        .collect();
    array(rows, half, &data, &input.unit)
}

fn inverse_real_fourier(value: &Value) -> Result<Value, ValueError> {
    let input = Channels::new(value)?;
    let is_vector = input.cols == 1;
    let half = if is_vector { input.rows } else { input.cols };
    if half < 2 {
        return Err(invalid("the array needs at least two elements"));
    }
    let length = 2 * (half - 1);
    // The missing elements mirror the given ones.
    let (rows, cols) = if is_vector {
        (1, length)
    } else {
        (input.rows, length)
    };
    let mut data = Vec::with_capacity(rows * cols);
    for row in 0..rows {
        for col in 0..cols {
            data.push(if col < half {
                input.data[row * half + col]
            } else {
                input.data[(rows - row) % rows * half + length - col].conj()
            });
        }
    }
    if is_vector {
        data = dft_1d(&data, 1.0)?;
    } else {
        dft_2d(&mut data, rows, cols, 1.0)?;
    }
    let scale = 1.0 / data.len() as f64;
    let reals: Vec<f64> = data.iter().map(|value| value.re * scale).collect();
    let (rows, cols) = if is_vector { (length, 1) } else { (rows, cols) };
    array(rows, cols, &complexes(&reals), &input.unit)
}

fn each_real(
    value: &Value,
    f: impl Fn(&[C64]) -> Result<Vec<f64>, ValueError>,
) -> Result<Value, ValueError> {
    Channels::real(value)?.each_channel(|values| Ok(complexes(&f(values)?)))
}

/// `Σ x·(cos + sin)(2π·j·k/n)`.
fn hartley(values: &[C64], scale: f64) -> Result<Vec<f64>, ValueError> {
    let transformed = dft_1d(values, -1.0)?;
    Ok(transformed
        .iter()
        .map(|value| (value.re - value.im) * scale)
        .collect())
}

/// `Σ x·exp(-πi·j·k/n)` for `k < n`.
fn half_step(values: &[C64], sign: f64) -> Result<Vec<C64>, ValueError> {
    let count = values.len();
    let mut padded = values.to_vec();
    padded.resize(2 * count, C64::zero());
    let mut transformed = dft_1d(&padded, sign)?;
    transformed.truncate(count);
    Ok(transformed)
}

/// `Σ x·sin(π·j·k/n)`.
fn sine(values: &[C64], scale: f64) -> Result<Vec<f64>, ValueError> {
    let transformed = half_step(values, 1.0)?;
    Ok(transformed.iter().map(|value| value.im * scale).collect())
}

/// Orthonormal cosine transform of type II.
fn cosine(values: &[C64]) -> Result<Vec<f64>, ValueError> {
    let count = values.len() as f64;
    let transformed = half_step(values, -1.0)?;
    Ok(transformed
        .iter()
        .enumerate()
        .map(|(k, value)| {
            let turned = value.mul(C64::from_polar(1.0, -PI * k as f64 / (2.0 * count)));
            turned.re * weight(k, count)
        })
        .collect())
}

/// Undoes [`cosine`].
fn inverse_cosine(values: &[C64]) -> Result<Vec<f64>, ValueError> {
    let count = values.len() as f64;
    let turned: Vec<C64> = values
        .iter()
        .enumerate()
        .map(|(k, value)| {
            C64::from_polar(value.re * weight(k, count), PI * k as f64 / (2.0 * count))
        })
        .collect();
    Ok(half_step(&turned, 1.0)?
        .iter()
        .map(|value| value.re)
        .collect())
}

fn weight(k: usize, count: f64) -> f64 {
    if k == 0 {
        (1.0 / count).sqrt()
    } else {
        (2.0 / count).sqrt()
    }
}

/// `transform` along the columns, and along the rows of a matrix.
fn cosine_2d(
    value: &Value,
    transform: fn(&[C64]) -> Result<Vec<f64>, ValueError>,
) -> Result<Value, ValueError> {
    let mut input = Channels::real(value)?;
    let (rows, cols) = (input.rows, input.cols);
    for col in 0..cols {
        for (row, value) in transform(&input.column(col))?.into_iter().enumerate() {
            input.data[row * cols + col] = C64::new(value, 0.0);
        }
    }
    if cols > 1 {
        for row in input.data.chunks_mut(cols) {
            row.copy_from_slice(&complexes(&transform(row)?));
        }
    }
    array(rows, cols, &input.data, &input.unit)
}
