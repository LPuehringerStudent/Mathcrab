//! Values written in several units at once: degrees, minutes and seconds
//! (`DMS`), feet, inches and fractions (`FIF`), and hours, minutes and seconds
//! (`hhmmss`).
//!
//! Each name is a function that reads such a value, and works in the unit
//! placeholder of a result, where [`split_mixed_unit`] writes one.

use std::f64::consts::PI;

use mathcrab_units::Dimension;

use crate::error::ValueError;
use crate::numeric::Number;
use crate::value::{Value, ValueKind};

use super::util::{one_arg, real_f64, real_number, wrong_arity};

const FOOT: f64 = 0.3048;
const INCH: f64 = 0.0254;
const ARC_SECOND: f64 = PI / 648_000.0;
const FULL_TURN: f64 = 1_296_000.0;
/// Fractions of an inch are written with at most this denominator.
const MAX_DENOMINATOR: f64 = 256.0;

#[inline(never)]
pub(crate) fn dispatch(original: &str, args: &[Value]) -> Option<Result<Value, ValueError>> {
    Some(match original {
        "DMS" => read_dms(args),
        "FIF" => read_fif(args),
        "hhmmss" => read_hhmmss(args),
        _ => return None,
    })
}

/// Up to three numbers, given one by one or as a vector.
fn three_parts(name: &str, args: &[Value]) -> Result<[f64; 3], ValueError> {
    let items = match args {
        [Value::Vector(items)] => items.as_slice(),
        items => items,
    };
    if !(1..=3).contains(&items.len()) {
        return Err(wrong_arity(name, "1 to 3", items.len()));
    }
    let mut parts = [0.0; 3];
    for (part, item) in parts.iter_mut().zip(items) {
        *part = real_number(item)?;
    }
    Ok(parts)
}

fn read_dms(args: &[Value]) -> Result<Value, ValueError> {
    let [degrees, minutes, seconds] = three_parts("DMS", args)?;
    real_f64((degrees * 3600.0 + minutes * 60.0 + seconds) * ARC_SECOND)
}

fn read_fif(args: &[Value]) -> Result<Value, ValueError> {
    let meters = match one_arg("FIF", args) {
        Ok(Value::String(text)) => parse_fif(text).ok_or_else(|| {
            ValueError::InvalidArgument("write a length such as 5' 3-1/2\"".into())
        })?,
        _ => {
            let [feet, inches, more_inches] = three_parts("FIF", args)?;
            feet * FOOT + (inches + more_inches) * INCH
        }
    };
    Value::quantity(Number::real(meters)?, Dimension::LENGTH, None)
}

fn read_hhmmss(args: &[Value]) -> Result<Value, ValueError> {
    let seconds = match one_arg("hhmmss", args) {
        Ok(Value::String(text)) => parse_hhmmss(text)
            .ok_or_else(|| ValueError::InvalidArgument("write a time such as 1:30:00".into()))?,
        _ => {
            let [hours, minutes, seconds] = three_parts("hhmmss", args)?;
            hours * 3600.0 + minutes * 60.0 + seconds
        }
    };
    Value::quantity(Number::real(seconds)?, Dimension::TIME, None)
}

fn split_sign(text: &str) -> (f64, &str) {
    let text = text.trim();
    match text.strip_prefix('-') {
        Some(rest) => (-1.0, rest),
        None => (1.0, text.strip_prefix('+').unwrap_or(text)),
    }
}

fn digits(text: &str) -> Option<f64> {
    let all_digits = !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit());
    all_digits.then(|| text.parse().ok()).flatten()
}

fn fraction(text: &str) -> Option<f64> {
    let (top, bottom) = text.split_once('/')?;
    let bottom = digits(bottom).filter(|&bottom| bottom != 0.0)?;
    Some(digits(top)? / bottom)
}

/// Meters in a text such as `5' 3-1/2"`, `3 1/2"` or `-7'`.
fn parse_fif(text: &str) -> Option<f64> {
    let (sign, text) = split_sign(text);
    let (feet, rest) = match text.split_once('\'') {
        Some((feet, rest)) => (digits(feet)?, rest.trim_start()),
        None => (0.0, text),
    };
    let rest = rest.strip_suffix('"').unwrap_or(rest);
    let rest = rest.strip_prefix('-').unwrap_or(rest);
    let inches = if rest.is_empty() {
        0.0
    } else if let Some(split) = rest.find(['-', ' ', '\t']) {
        digits(&rest[..split])? + fraction(rest[split + 1..].trim_start())?
    } else if rest.contains('/') {
        fraction(rest)?
    } else {
        digits(rest)?
    };
    Some(sign * (feet * FOOT + inches * INCH))
}

/// Seconds in a text such as `1:30:12.5`.
fn parse_hhmmss(text: &str) -> Option<f64> {
    let (sign, text) = split_sign(text);
    let mut parts = text.split(':');
    let (hours, minutes, seconds) = (parts.next()?, parts.next()?, parts.next()?);
    if parts.next().is_some() || minutes.len() > 2 {
        return None;
    }
    let (whole, decimals) = seconds.split_once('.').unwrap_or((seconds, "0"));
    digits(whole)?;
    digits(decimals)?;
    let seconds: f64 = seconds.parse().ok()?;
    Some(sign * (digits(hours)? * 3600.0 + digits(minutes)? * 60.0 + seconds))
}

/// Writes a number of SI units in the parts of a mixed unit.
type Write = fn(f64) -> Result<Value, ValueError>;

/// Write `value` in the parts of a mixed unit, for the unit placeholder of a
/// result: a vector for `DMS`, and a text for `FIF` and `hhmmss`, also for each
/// element of a vector or matrix. Returns
/// `None` when `unit` is not one of these.
///
/// # Errors
///
/// The result holds an error when `value` isn't a real angle, length or time.
pub fn split_mixed_unit(value: &Value, unit: &str) -> Option<Result<Value, ValueError>> {
    let (dim, write): (_, Write) = match unit {
        "DMS" => (Dimension::DIMENSIONLESS, write_dms),
        "FIF" => (Dimension::LENGTH, |x| Ok(Value::String(write_fif(x)))),
        "hhmmss" => (Dimension::TIME, |x| Ok(Value::String(write_hhmmss(x)))),
        _ => return None,
    };
    let each = |items: &[Value]| {
        let items = items.iter().map(|item| match split_mixed_unit(item, unit) {
            Some(Ok(Value::Vector(_))) | None => Err(ValueError::TypeMismatch {
                expected: "a real number",
                found: value.kind(),
            }),
            Some(result) => result,
        });
        items.collect::<Result<Vec<_>, _>>()
    };
    let (number, found) = match value {
        Value::Vector(items) => return Some(each(items).and_then(Value::vector)),
        Value::Matrix(matrix) => {
            let data = each(&matrix.data);
            return Some(data.and_then(|data| Value::matrix(matrix.rows, matrix.cols, data)));
        }
        Value::Number(number) => (*number, Dimension::DIMENSIONLESS),
        Value::Quantity(quantity) => (quantity.value, quantity.dim),
        other => {
            return Some(Err(ValueError::TypeMismatch {
                expected: "a real number",
                found: other.kind(),
            }));
        }
    };
    Some(match number {
        _ if found != dim => Err(ValueError::DimensionMismatch),
        Number::Real(x) => write(x),
        Number::Complex(_) => Err(ValueError::TypeMismatch {
            expected: "a real number",
            found: ValueKind::Number,
        }),
    })
}

/// Degrees, minutes and seconds within one turn. All parts carry the sign.
fn write_dms(angle: f64) -> Result<Value, ValueError> {
    let sign = if angle < 0.0 { -1.0 } else { 1.0 };
    let total = (angle.abs() / (2.0 * PI) * FULL_TURN).rem_euclid(FULL_TURN);
    // An angle such as 1.5° must not turn into 1° 29′ 59.99999999″.
    let nearest = total.round();
    let total = if (total - nearest).abs() < 1e-8 {
        nearest
    } else {
        total
    };
    let seconds = total % 60.0;
    let minutes = ((total - seconds) / 60.0).round() % 60.0;
    let degrees = ((total - seconds) / 60.0 - minutes) / 60.0;
    let part = |x: f64| real_f64(sign * x);
    Value::vector(vec![part(degrees)?, part(minutes)?, part(seconds)?])
}

/// The simplest fraction that is `x` up to rounding, or else the closest one
/// with a small denominator. `x` lies between 0 and 1.
fn simple_fraction(x: f64) -> (f64, f64) {
    let (mut previous, mut current) = ((1.0, 0.0), (0.0, 1.0));
    let mut rest = x;
    while (x - current.0 / current.1).abs() > 1e-9 && rest > 0.0 {
        rest = 1.0 / rest;
        let whole = rest.floor();
        rest -= whole;
        let next = (
            whole * current.0 + previous.0,
            whole * current.1 + previous.1,
        );
        if next.1 > MAX_DENOMINATOR {
            break;
        }
        (previous, current) = (current, next);
    }
    current
}

fn write_fif(meters: f64) -> String {
    let sign = if meters < 0.0 { "-" } else { "" };
    let length = meters.abs();
    let mut feet = (length / FOOT).floor();
    let left = (length / INCH - feet * 12.0).max(0.0);
    let mut inches = left.floor();
    let (mut top, bottom) = simple_fraction(left - inches);
    if top == bottom {
        top = 0.0;
        inches += 1.0;
    }
    if inches >= 12.0 {
        inches -= 12.0;
        feet += 1.0;
    }
    if top == 0.0 {
        format!("{sign}{feet}' {inches}\"")
    } else if inches == 0.0 {
        format!("{sign}{feet}' {top}/{bottom}\"")
    } else {
        format!("{sign}{feet}' {inches}-{top}/{bottom}\"")
    }
}

/// Hours, minutes and seconds, with the seconds rounded to milliseconds.
fn write_hhmmss(seconds: f64) -> String {
    let sign = if seconds < 0.0 { "-" } else { "" };
    let total = (seconds.abs() * 1000.0).round() / 1000.0;
    let rest = total % 60.0;
    let minutes = ((total - rest) / 60.0).round();
    let (hours, minutes) = ((minutes / 60.0).floor(), minutes % 60.0);
    let rest = (rest * 1000.0).round() / 1000.0;
    format!("{sign}{hours}:{minutes}:{rest}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lengths_and_times_are_read_in_every_spelling() {
        let inches = |text: &str| parse_fif(text).map(|x| (x / INCH * 1e6).round() / 1e6);
        for (text, expected) in [
            ("5' 3-1/2\"", 63.5),
            ("5'3 1/2\"", 63.5),
            ("3-1/2", 3.5),
            ("7'", 84.0),
            ("5' 1/2\"", 60.5),
            ("-1/4\"", -0.25),
            ("+ 2'", f64::NAN),
        ] {
            let read = inches(text);
            assert_eq!(read, Some(expected).filter(|x| !x.is_nan()), "{text}");
        }
        for text in ["", "5'x", "1/0\"", "five", "1-2-3"] {
            assert!(text.is_empty() || parse_fif(text).is_none(), "{text}");
        }
        assert_eq!(parse_hhmmss("1:02:03.5"), Some(3723.5));
        assert_eq!(parse_hhmmss("-0:00:30"), Some(-30.0));
        for text in ["1:2", "1:002:03", "1:02:x", "1:2:3:4", "1:2:1e3"] {
            assert_eq!(parse_hhmmss(text), None, "{text}");
        }
    }

    #[test]
    fn values_are_written_as_mathcad_writes_them() {
        assert_eq!(write_fif(1.6), "5' 2-126/127\"");
        assert_eq!(write_fif(-0.3), "-0' 11-103/127\"");
        assert_eq!(write_fif(-2.5), "-8' 2-54/127\"");
        assert_eq!(write_fif(0.12345), "0' 4-80/93\"");
        assert_eq!(write_fif(0.304_799_999), "1' 0\"");
        assert_eq!(write_fif(7.0 * FOOT), "7' 0\"");
        assert_eq!(write_fif(0.5 * INCH), "0' 1/2\"");
        assert_eq!(write_hhmmss(3723.5), "1:2:3.5");
        assert_eq!(write_hhmmss(-59.9999), "-0:1:0");
    }
}
