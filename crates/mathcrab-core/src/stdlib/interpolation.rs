//! Interpolation by polynomials, rational functions, continued fractions and
//! splines in two directions, prediction, and two ways of smoothing.

use crate::error::ValueError;
use crate::value::Value;

use super::fitting::{SplineKind, eval_cubic_spline, spline_second_derivatives};
use super::real_vector_value;
use super::table::{Table, number, real_with_unit};
use super::util::{real_integer, real_number, three_args, two_args, wrong_arity};

/// Stands for a difference of 0 in a continued fraction, which the next step
/// takes out again.
const TINY: f64 = 1e-65;

/// Most values that `predict` calculates.
const MAX_PREDICTIONS: usize = 1_000_000;

fn invalid(message: &str) -> ValueError {
    ValueError::InvalidArgument(message.into())
}

/// Dispatch by lowercase name. `tol` is the worksheet's `TOL`.
pub(crate) fn dispatch(name: &str, args: &[Value], tol: f64) -> Option<Result<Value, ValueError>> {
    Some(match name {
        "polyint" => three_args(name, args).and_then(|(vx, vy, x)| polyint(vx, vy, x)),
        "polycoeff" => two_args(name, args).and_then(|(vx, vy)| polycoeff(vx, vy)),
        "polyiter" => polyiter(args),
        "rationalint" => three_args(name, args).and_then(|(vx, vy, x)| rationalint(vx, vy, x)),
        "thielecoeff" => {
            two_args("Thielecoeff", args).and_then(|(vx, vy)| thiele_coefficients(vx, vy))
        }
        "thiele" => three_args("Thiele", args).and_then(|(vx, c, x)| thiele(vx, c, x)),
        "bicubic2d" => bicubic(args),
        "predict" => three_args(name, args).and_then(|(v, m, n)| predict(v, m, n)),
        "expsmooth" => two_args(name, args).and_then(|(v, a)| expsmooth(v, a)),
        "vsmooth" => two_args("VSmooth", args).and_then(|(v, w)| vsmooth(v, w, tol)),
        _ => return None,
    })
}

/// Data points with different x values.
fn points(vx: &Value, vy: &Value) -> Result<(Table, Table), ValueError> {
    let (vx, vy) = Table::pair(vx, vy)?;
    let mut sorted = vx.data.clone();
    sorted.sort_by(f64::total_cmp);
    if sorted.windows(2).any(|pair| pair[0] == pair[1]) {
        return Err(invalid("two points have the same x value"));
    }
    Ok((vx, vy))
}

fn nearest(vx: &[f64], x: f64) -> usize {
    let distance = |index: usize| (x - vx[index]).abs();
    (1..vx.len()).fold(0, |best, index| {
        if distance(index) < distance(best) {
            index
        } else {
            best
        }
    })
}

/// Neville's algorithm: the value of the polynomial and its last correction.
fn neville(vx: &[f64], vy: &[f64], x: f64) -> (f64, f64) {
    let count = vx.len();
    let (mut up, mut down) = (vy.to_vec(), vy.to_vec());
    let mut place = nearest(vx, x);
    let (mut y, mut correction) = (vy[place], 0.0);
    for width in 1..count {
        for i in 0..count - width {
            let (left, right) = (vx[i] - x, vx[i + width] - x);
            let step = (up[i + 1] - down[i]) / (left - right);
            down[i] = right * step;
            up[i] = left * step;
        }
        correction = if 2 * place < count - width {
            up[place]
        } else {
            place -= 1;
            down[place]
        };
        y += correction;
    }
    (y, correction)
}

fn value_and_error(vy: &Table, (y, error): (f64, f64)) -> Result<Value, ValueError> {
    vy.values(&[y, error])
}

fn polyint(vx: &Value, vy: &Value, x: &Value) -> Result<Value, ValueError> {
    let (vx, vy) = points(vx, vy)?;
    let x = vx.like(x)?;
    value_and_error(&vy, neville(&vx.data, &vy.data, x))
}

/// Coefficients from the constant one up. They have different units, so the
/// data can't have any.
fn polycoeff(vx: &Value, vy: &Value) -> Result<Value, ValueError> {
    let (vx, vy) = points(vx, vy)?;
    for table in [&vx, &vy] {
        table.like(&number(0.0)?)?;
    }
    let (x, mut c) = (&vx.data, vy.data.clone());
    let count = x.len();
    // Newton's divided differences …
    for width in 1..count {
        for i in (width..count).rev() {
            c[i] = (c[i] - c[i - 1]) / (x[i] - x[i - width]);
        }
    }
    // … multiplied out from the innermost factor.
    for start in (0..count.saturating_sub(1)).rev() {
        for i in start..count - 1 {
            c[i] -= x[start] * c[i + 1];
        }
    }
    real_vector_value(c)
}

/// Whether two orders in a row agreed within the tolerance, the last order, and
/// the value there.
fn polyiter(args: &[Value]) -> Result<Value, ValueError> {
    let [vx, vy, x, order, tolerance] = args else {
        return Err(wrong_arity("polyiter", "5", args.len()));
    };
    let (vx, vy) = points(vx, vy)?;
    let (x, tolerance) = (vx.like(x)?, vy.like(tolerance)?);
    let order = match usize::try_from(real_integer(order)?) {
        Ok(order) if order > 0 => order,
        _ => return Err(invalid("must be positive integer")),
    };
    if order >= vx.data.len() {
        return Err(invalid(
            "the order must be less than the number of data points",
        ));
    }
    // Row `k` of Neville's scheme ends in the polynomial through points 0 to k.
    let mut row = vec![vy.data[0]];
    let mut reached = (false, order);
    for k in 1..=order {
        let mut next = vec![vy.data[k]];
        for (j, above) in row.iter().enumerate() {
            let (old, new) = (vx.data[k - j - 1], vx.data[k]);
            let y = next[j] + (next[j] - above) * (x - new) / (new - old);
            next.push(y);
        }
        let change = (next[k] - row[k - 1]).abs();
        row = next;
        if k > 1 && change < tolerance {
            reached = (true, k);
            break;
        }
    }
    let (converged, last) = reached;
    Value::vector(vec![
        number(f64::from(u8::from(converged)))?,
        number(last as f64)?,
        vy.value(row[last])?,
    ])
}

/// The algorithm of Bulirsch and Stoer for diagonal rational functions.
fn rationalint(vx: &Value, vy: &Value, x: &Value) -> Result<Value, ValueError> {
    let (vx, vy) = points(vx, vy)?;
    let x = vx.like(x)?;
    let (vx, count) = (&vx.data, vx.data.len());
    let mut place = nearest(vx, x);
    if vx[place] == x {
        return value_and_error(&vy, (vy.data[place], 0.0));
    }
    let mut up = vy.data.clone();
    let mut down: Vec<f64> = vy.data.iter().map(|y| y + 1e-25).collect();
    let (mut y, mut correction) = (vy.data[place], 0.0);
    for width in 1..count {
        for i in 0..count - width {
            let difference = up[i + 1] - down[i];
            let factor = (vx[i] - x) * down[i] / (vx[i + width] - x);
            let divisor = factor - up[i + 1];
            if divisor == 0.0 {
                return Err(invalid("the rational function has a pole at this point"));
            }
            down[i] = up[i + 1] * difference / divisor;
            up[i] = factor * difference / divisor;
        }
        correction = if 2 * place < count - width {
            up[place]
        } else {
            place -= 1;
            down[place]
        };
        y += correction;
    }
    value_and_error(&vy, (y, correction))
}

fn not_zero(x: f64) -> f64 {
    if x == 0.0 { TINY } else { x }
}

/// Inverted differences: `c[k]` comes from `k` rounds over the later points.
fn thiele_coefficients(vx: &Value, vy: &Value) -> Result<Value, ValueError> {
    let (vx, vy) = points(vx, vy)?;
    for table in [&vx, &vy] {
        table.like(&number(0.0)?)?;
    }
    let (x, mut c) = (&vx.data, vy.data);
    for k in 1..x.len() {
        for i in k..x.len() {
            c[i] = (x[i] - x[k - 1]) / not_zero(c[i] - c[k - 1]);
        }
    }
    real_vector_value(c)
}

fn thiele(vx: &Value, coefficients: &Value, x: &Value) -> Result<Value, ValueError> {
    let (vx, coefficients) = Table::pair(vx, coefficients)?;
    let x = vx.like(x)?;
    let (c, last) = (&coefficients.data, vx.data.len() - 1);
    let fraction = (0..last).rev().fold(c[last], |inner, k| {
        c[k] + (x - vx.data[k]) / not_zero(inner)
    });
    number(fraction)
}

/// Natural cubic splines down the columns, and one across their values.
fn bicubic(args: &[Value]) -> Result<Value, ValueError> {
    let [vx, vy, z, p, q] = args else {
        return Err(wrong_arity("Bicubic2D", "5", args.len()));
    };
    let (vx, vy, z) = (Table::vector(vx)?, Table::vector(vy)?, Table::new(z)?);
    if (vx.rows, vy.rows) != (z.rows, z.cols) {
        return Err(invalid("array size mismatch"));
    }
    for axis in [&vx, &vy] {
        if axis.rows < 2 {
            return Err(invalid("not enough data points"));
        }
        if axis.data.windows(2).any(|pair| pair[0] >= pair[1]) {
            return Err(invalid("must be in ascending order"));
        }
    }
    let (p, q) = (vx.like(p)?, vy.like(q)?);
    let spline = |at: &[f64], values: &[f64], x: f64| {
        let second = spline_second_derivatives(at, values, SplineKind::Linear)?;
        eval_cubic_spline(at, values, &second, x)
    };
    let row = (0..z.cols).map(|col| {
        let column: Vec<f64> = (0..z.rows).map(|row| z.at(row, col)).collect();
        spline(&vx.data, &column, p)
    });
    let row = row.collect::<Result<Vec<_>, _>>()?;
    z.value(spline(&vy.data, &row, q)?)
}

/// Coefficients of a linear prediction by Burg's method, nearest value first.
pub(crate) fn burg(values: &[f64], order: usize) -> Vec<f64> {
    let mut coefficients: Vec<f64> = Vec::with_capacity(order);
    let mut forward = values[1..].to_vec();
    let mut backward = values[..values.len() - 1].to_vec();
    for k in 0..order {
        let products: f64 = forward.iter().zip(&backward).map(|(f, b)| f * b).sum();
        let squares: f64 = forward
            .iter()
            .zip(&backward)
            .map(|(f, b)| f * f + b * b)
            .sum();
        // Without any error left, there is nothing to improve.
        let reflection = if squares == 0.0 {
            0.0
        } else {
            2.0 * products / squares
        };
        let previous = coefficients.clone();
        for (i, coefficient) in coefficients.iter_mut().enumerate() {
            *coefficient -= reflection * previous[k - 1 - i];
        }
        coefficients.push(reflection);
        let count = forward.len();
        let next_forward = (1..count).map(|i| forward[i] - reflection * backward[i]);
        let next_forward: Vec<f64> = next_forward.collect();
        let next_backward = (0..count - 1).map(|i| backward[i] - reflection * forward[i]);
        backward = next_backward.collect();
        forward = next_forward;
    }
    coefficients
}

fn predict(v: &Value, order: &Value, count: &Value) -> Result<Value, ValueError> {
    let v = Table::vector(v)?;
    let positive = |value: &Value| match usize::try_from(real_integer(value)?) {
        Ok(count) if count > 0 => Ok(count),
        _ => Err(invalid("must be positive integer")),
    };
    let (order, count) = (positive(order)?, positive(count)?);
    if order >= v.data.len() {
        return Err(invalid("must be less than the number of data points"));
    }
    if count > MAX_PREDICTIONS {
        return Err(invalid("too many points"));
    }
    let coefficients = burg(&v.data, order);
    let mut values = v.data.clone();
    for _ in 0..count {
        let recent = values.iter().rev();
        let next = coefficients.iter().zip(recent).map(|(c, x)| c * x).sum();
        values.push(next);
    }
    v.values(&values[v.data.len()..])
}

fn expsmooth(v: &Value, weight: &Value) -> Result<Value, ValueError> {
    let v = Table::vector(v)?;
    let weight = real_number(weight)?;
    if !(0.0..=1.0).contains(&weight) {
        return Err(invalid("must be between 0 and 1"));
    }
    let mut level = v.data[0];
    let smooth = v.data.iter().map(|x| {
        level = weight * x + (1.0 - weight) * level;
        level
    });
    v.values(&smooth.collect::<Vec<_>>())
}

/// Running medians, repeated for each width until nothing changes by more than
/// `tol`. The window is cut off at the ends.
fn vsmooth(v: &Value, widths: &Value, tol: f64) -> Result<Value, ValueError> {
    let v = Table::vector(v)?;
    let widths = match widths {
        Value::Number(_) => vec![real_with_unit(widths)?.0],
        _ => Table::vector(widths)?.data,
    };
    let mut values = v.data.clone();
    for width in widths {
        if width < 1.0 || width % 2.0 != 1.0 {
            return Err(invalid("must be odd integer"));
        }
        if width >= values.len() as f64 {
            return Err(invalid(
                "window width must be less than the length of the vector",
            ));
        }
        loop {
            let next = super::fitting::medsmooth_1d(&values, width as usize)?;
            let change = next
                .iter()
                .zip(&values)
                .map(|(a, b)| (a - b).abs())
                .fold(0.0, f64::max);
            values = next;
            if change <= tol {
                break;
            }
        }
    }
    v.values(&values)
}
