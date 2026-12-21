//! Shared argument validation and scalar conversion helpers for built-ins.

use crate::error::ValueError;
use crate::numeric::Number;
use crate::value::{Value, ValueKind};

/// Largest integer magnitude accepted for polynomial and Bessel orders.
///
/// Keeps all recurrence loops bounded so an adversarial order cannot stall a
/// worksheet recalculation.
pub(crate) const MAX_ORDER: i64 = 100_000;

pub(crate) fn wrong_arity(name: &str, expected: &'static str, got: usize) -> ValueError {
    ValueError::WrongArity {
        name: name.to_string(),
        expected,
        got,
    }
}

pub(crate) fn one_arg<'a>(name: &str, args: &'a [Value]) -> Result<&'a Value, ValueError> {
    match args {
        [arg] => Ok(arg),
        _ => Err(wrong_arity(name, "1", args.len())),
    }
}

pub(crate) fn two_args<'a>(
    name: &str,
    args: &'a [Value],
) -> Result<(&'a Value, &'a Value), ValueError> {
    match args {
        [a, b] => Ok((a, b)),
        _ => Err(wrong_arity(name, "2", args.len())),
    }
}

/// Require a dimensionless scalar number (real or complex).
pub(crate) fn number_arg(value: &Value) -> Result<Number, ValueError> {
    match value {
        Value::Number(number) => Ok(*number),
        Value::Quantity(_) => Err(ValueError::DimensionMismatch),
        other => Err(ValueError::TypeMismatch {
            expected: "a number",
            found: other.kind(),
        }),
    }
}

/// Require a dimensionless real scalar number.
pub(crate) fn real_arg(value: &Value) -> Result<f64, ValueError> {
    match value {
        Value::Number(Number::Real(x)) => Ok(*x),
        Value::Number(Number::Complex(_)) => Err(ValueError::TypeMismatch {
            expected: "a real number",
            found: ValueKind::Number,
        }),
        Value::Quantity(_) => Err(ValueError::DimensionMismatch),
        other => Err(ValueError::TypeMismatch {
            expected: "a real number",
            found: other.kind(),
        }),
    }
}

/// Require an exact integer real scalar, optionally restricted to a range.
pub(crate) fn integer_arg(
    value: &Value,
    label: &str,
    min: i64,
    max: i64,
) -> Result<i64, ValueError> {
    let raw = real_arg(value)?;
    if !raw.is_finite() || raw.fract() != 0.0 {
        return Err(ValueError::InvalidArgument(format!(
            "{label} must be an integer"
        )));
    }
    if raw < min as f64 || raw > max as f64 {
        return Err(ValueError::InvalidArgument(format!(
            "{label} is out of range"
        )));
    }
    Ok(raw as i64)
}

pub(crate) fn non_negative_index(value: &Value, label: &str) -> Result<usize, ValueError> {
    let raw = real_arg(value)?;
    if !raw.is_finite() || raw.fract() != 0.0 || raw < 0.0 || raw > (isize::MAX as f64) {
        return Err(ValueError::InvalidArgument(format!(
            "{label} must be a non-negative integer"
        )));
    }
    Ok(raw as usize)
}

pub(crate) fn real_result(x: f64) -> Result<Value, ValueError> {
    Number::real(x).map(Value::Number)
}

/// Extract a flat real vector from a vector or single-column matrix.
pub(crate) fn real_vector_arg(value: &Value) -> Result<Vec<f64>, ValueError> {
    let items: &[Value] = match value {
        Value::Vector(items) => items,
        Value::Matrix(matrix) if matrix.cols == 1 => &matrix.data,
        other => {
            return Err(ValueError::TypeMismatch {
                expected: "a real vector",
                found: other.kind(),
            });
        }
    };
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        match item {
            Value::Number(Number::Real(x)) => out.push(*x),
            Value::Number(Number::Complex(_)) => {
                return Err(ValueError::TypeMismatch {
                    expected: "a real vector",
                    found: ValueKind::Number,
                });
            }
            Value::Quantity(_) => return Err(ValueError::DimensionMismatch),
            other => {
                return Err(ValueError::TypeMismatch {
                    expected: "a real vector",
                    found: other.kind(),
                });
            }
        }
    }
    Ok(out)
}

pub(crate) fn string_arg(value: &Value) -> Result<&str, ValueError> {
    match value {
        Value::String(text) => Ok(text),
        other => Err(ValueError::TypeMismatch {
            expected: "a string",
            found: other.kind(),
        }),
    }
}

/// Raise a programming-style numeric result with an explicit finite gate.
pub(crate) fn finite(x: f64) -> Result<f64, ValueError> {
    if x.is_finite() {
        Ok(if x == 0.0 { 0.0 } else { x })
    } else {
        Err(ValueError::NonFiniteResult)
    }
}

pub(crate) fn finite_result(x: f64) -> Result<Value, ValueError> {
    Number::real(x).map(Value::Number)
}
