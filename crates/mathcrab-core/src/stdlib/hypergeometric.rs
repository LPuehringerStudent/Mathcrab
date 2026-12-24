//! Hypergeometric functions `ₚF_q`, computed by their series (NIST DLMF,
//! chapters 13, 15 and 16).

use super::complex::{C, r};
use super::special::gamma_number;
use crate::error::ValueError;

const MAX_TERMS: u32 = 20_000_000;

/// The series `∑ (upper)ₖ/(lower)ₖ·x^k/k!`.
fn series(upper: &[C], lower: &[C], x: C) -> Result<C, ValueError> {
    let (mut term, mut sum) = (r(1.0), r(1.0));
    // Kahan summation: the largest terms may cancel.
    let mut lost = r(0.0);
    for k in 0..MAX_TERMS {
        let step = f64::from(k);
        let top = (upper.iter()).fold(x, |product, a| product * (*a + r(step)));
        let bottom = (lower.iter()).fold(r(step + 1.0), |product, b| product * (*b + r(step)));
        term = term * top / bottom;
        if term == r(0.0) {
            break;
        }
        if !term.is_finite() {
            return Err(ValueError::NonFiniteResult);
        }
        let change = term - lost;
        let next = sum + change;
        lost = (next - sum) - change;
        sum = next;
        if term.abs() <= 1e-17 * sum.abs() && (top / bottom).abs() < 1.0 {
            // What is left is a geometric series at worst.
            let ratio = (top / bottom).abs();
            if term.abs() * ratio / (1.0 - ratio) <= 1e-16 * sum.abs() {
                break;
            }
        }
        if k == MAX_TERMS - 1 {
            return Err(ValueError::NonFiniteResult);
        }
    }
    Ok(sum)
}

fn is_nonpositive_integer(value: C) -> bool {
    value.im == 0.0 && value.re <= 0.0 && value.re.fract() == 0.0
}

/// Parameters that occur above and below cancel each other.
fn cancel(upper: &[C], lower: &[C]) -> (Vec<C>, Vec<C>) {
    let mut lower = lower.to_vec();
    let mut left = Vec::new();
    for a in upper {
        match lower.iter().position(|b| b == a) {
            Some(index) => {
                lower.remove(index);
            }
            None => left.push(*a),
        }
    }
    (left, lower)
}

/// Generalised hypergeometric function of the lists `upper` and `lower`.
pub(crate) fn hypergeometric(upper: &[C], lower: &[C], x: C) -> Result<C, ValueError> {
    if x == r(0.0) {
        return Ok(r(1.0));
    }
    let (upper, lower) = cancel(upper, lower);
    // The series ends at the first upper parameter that reaches zero.
    let end = (upper.iter().copied())
        .filter(|a| is_nonpositive_integer(*a))
        .map(|a| -a.re)
        .fold(f64::INFINITY, f64::min);
    if (lower.iter()).any(|b| is_nonpositive_integer(*b) && -b.re < end) {
        return Err(ValueError::DivisionByZero);
    }
    let value = if end.is_finite() {
        series(&upper, &lower, x)?
    } else {
        match (upper.as_slice(), lower.as_slice()) {
            ([], []) => x.exp(),
            ([a], []) => (r(1.0) - x).powc(-*a),
            // Kummer's transformation turns an alternating series around.
            ([a], [b]) if x.re < 0.0 => x.exp() * series(&[*b - *a], &[*b], -x)?,
            ([a, b], [c]) => gauss(*a, *b, *c, x)?,
            (up, low) if up.len() <= low.len() || up.len() == low.len() + 1 && x.abs() < 1.0 => {
                series(up, low, x)?
            }
            (up, low) if up.len() == low.len() + 1 && x.im == 0.0 && x.re.abs() == 1.0 => {
                on_the_edge(up, low, x.re)?
            }
            _ => {
                return Err(ValueError::InvalidArgument(
                    "the hypergeometric series does not converge here".into(),
                ));
            }
        }
    };
    if value.is_finite() {
        Ok(value.without_noise())
    } else {
        Err(ValueError::NonFiniteResult)
    }
}

fn gamma(z: C) -> Result<C, ValueError> {
    Ok(gamma_number(z.number()?)?.into())
}

/// `1/Γ(z)`, zero at the poles.
fn reciprocal_gamma(z: C) -> Result<C, ValueError> {
    if is_nonpositive_integer(z) {
        Ok(r(0.0))
    } else {
        Ok(r(1.0) / gamma(z)?)
    }
}

/// Gauss's function `₂F₁(a, b; c; x)` in the whole plane, continued from below
/// on the cut `x > 1`.
fn gauss(a: C, b: C, c: C, x: C) -> Result<C, ValueError> {
    let one = r(1.0);
    let rest = c - a - b;
    if x == one {
        return if rest.re > 0.0 {
            Ok(gamma(c)? * gamma(rest)? * reciprocal_gamma(c - a)? * reciprocal_gamma(c - b)?)
        } else {
            Err(ValueError::NonFiniteResult)
        };
    }
    if x.abs() <= 0.75 {
        return series(&[a, b], &[c], x);
    }
    let whole = |z: C| (z.re - z.re.round()).abs() < 1e-3 && z.im == 0.0;
    let near_one = (one - x).abs();
    if near_one <= 0.75 && !whole(rest) {
        let first = gamma(c)?
            * gamma(rest)?
            * reciprocal_gamma(c - a)?
            * reciprocal_gamma(c - b)?
            * series(&[a, b], &[one - rest], one - x)?;
        let second = (one - x).powc(rest)
            * gamma(c)?
            * gamma(-rest)?
            * reciprocal_gamma(a)?
            * reciprocal_gamma(b)?
            * series(&[c - a, c - b], &[rest + one], one - x)?;
        return Ok(first + second);
    }
    if x.abs() >= 4.0 / 3.0 && !whole(a - b) {
        let inverse = one / x;
        let opposite = r(0.0) - x;
        let part = |a: C, b: C| -> Result<C, ValueError> {
            Ok(gamma(c)?
                * gamma(b - a)?
                * reciprocal_gamma(b)?
                * reciprocal_gamma(c - a)?
                * opposite.powc(-a)
                * series(&[a, a - c + one], &[a - b + one], inverse)?)
        };
        return Ok(part(a, b)? + part(b, a)?);
    }
    // Pfaff's transformation maps the left half plane into the unit disc.
    let moved = x / (x - one);
    if moved.abs() < x.abs().min(0.999_99) {
        return Ok((one - x).powc(-a) * series(&[a, c - b], &[c], moved)?);
    }
    if x.abs() < 1.0 {
        return series(&[a, b], &[c], x);
    }
    if !whole(rest) && !whole(a - b) {
        return Err(ValueError::InvalidArgument(
            "the hypergeometric series does not converge here".into(),
        ));
    }
    // The two parts of the formulas above cancel for whole differences of the
    // parameters, so the function is interpolated between its neighbours.
    const STEP: f64 = 2e-3;
    let mut sum = r(0.0);
    for (steps, weight) in [(1.0, 15.0), (2.0, -6.0), (3.0, 1.0)] {
        for side in [-STEP, STEP] {
            sum = sum + gauss(a, b + r(side * steps), c, x)?.scale(weight / 20.0);
        }
    }
    Ok(sum)
}

/// The sum at `x = ±1`, where the terms fall like a power of their index.
fn on_the_edge(upper: &[C], lower: &[C], x: f64) -> Result<C, ValueError> {
    let total = |list: &[C]| list.iter().fold(r(0.0), |sum, value| sum + *value);
    let excess = total(lower) - total(upper);
    if excess.re <= 0.0 && x > 0.0 || excess.re <= -1.0 {
        return Err(ValueError::NonFiniteResult);
    }
    let start = 200u32;
    let (mut term, mut sum) = (r(1.0), r(0.0));
    // Sums up to 200·2^j terms; the mean of two neighbours for x = -1.
    let mut samples = Vec::new();
    for k in 0..start << 7 {
        let step = f64::from(k);
        sum = sum + term;
        let top = (upper.iter()).fold(r(x), |product, a| product * (*a + r(step)));
        let bottom = (lower.iter()).fold(r(step + 1.0), |product, b| product * (*b + r(step)));
        term = term * top / bottom;
        let count = k + 1;
        if count % start == 0 && (count / start).is_power_of_two() {
            samples.push(if x < 0.0 { sum + term.scale(0.5) } else { sum });
        }
    }
    // Richardson extrapolation of a remainder c₀·N^(-e) + c₁·N^(-e - 1) + …
    let mut exponent = if x < 0.0 { excess + r(2.0) } else { excess };
    while samples.len() > 1 {
        let factor = r(2.0).powc(exponent);
        samples = samples
            .windows(2)
            .map(|pair| (pair[1] * factor - pair[0]) / (factor - r(1.0)))
            .collect();
        exponent = exponent + r(1.0);
    }
    Ok(samples[0])
}

/// Gauss's hypergeometric function with real parameters, `-1 < x < 1`.
pub(crate) fn fhyper(a: f64, b: f64, c: f64, x: f64) -> Result<f64, ValueError> {
    if x.abs() >= 1.0 {
        return Err(ValueError::InvalidArgument(
            "the last argument of fhyper must lie between -1 and 1".into(),
        ));
    }
    Ok(hypergeometric(&[r(a), r(b)], &[r(c)], r(x))?.re)
}

/// Confluent hypergeometric function with real parameters.
pub(crate) fn mhyper(a: f64, b: f64, x: f64) -> Result<f64, ValueError> {
    Ok(hypergeometric(&[r(a)], &[r(b)], r(x))?.re)
}
