//! Shared argument validation helpers for the built-in function library.

use crate::error::ValueError;
use crate::numeric::Number;
use crate::value::{Value, ValueKind};

pub(crate) fn wrong_arity(name: &str, expected: &'static str, got: usize) -> ValueError {
    ValueError::WrongArity {
        name: name.to_string(),
        expected,
        got,
    }
}

pub(crate) fn sentinel_arg(args: &[Value]) -> Option<Value> {
    for arg in args {
        match arg {
            Value::Error(_) => return Some(arg.clone()),
            Value::Undefined => return Some(Value::Undefined),
            _ => {}
        }
    }
    None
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
        [first, second] => Ok((first, second)),
        _ => Err(wrong_arity(name, "2", args.len())),
    }
}

pub(crate) fn three_args<'a>(
    name: &str,
    args: &'a [Value],
) -> Result<(&'a Value, &'a Value, &'a Value), ValueError> {
    match args {
        [first, second, third] => Ok((first, second, third)),
        _ => Err(wrong_arity(name, "3", args.len())),
    }
}

pub(crate) fn dimensionless_number(value: &Value) -> Result<Number, ValueError> {
    match value {
        Value::Number(number) => Ok(*number),
        Value::Quantity(_) => Err(ValueError::DimensionMismatch),
        other => Err(ValueError::TypeMismatch {
            expected: "a number",
            found: other.kind(),
        }),
    }
}

pub(crate) fn real_number(value: &Value) -> Result<f64, ValueError> {
    match value {
        Value::Number(Number::Real(x)) => Ok(*x),
        Value::Number(Number::Complex(_)) => Err(ValueError::TypeMismatch {
            expected: "a real number",
            found: ValueKind::Number,
        }),
        Value::Quantity(_) => Err(ValueError::DimensionMismatch),
        other => Err(ValueError::TypeMismatch {
            expected: "a number",
            found: other.kind(),
        }),
    }
}

pub(crate) fn real_integer(value: &Value) -> Result<i64, ValueError> {
    let x = real_number(value)?;
    let rounded = x.round();
    if (x - rounded).abs() > 1e-12 * x.abs().max(1.0) {
        return Err(ValueError::InvalidArgument("must be integer".into()));
    }
    if rounded < i64::MIN as f64 || rounded > i64::MAX as f64 {
        return Err(ValueError::InvalidArgument("must be integer".into()));
    }
    Ok(rounded as i64)
}

pub(crate) fn nonnegative_integer(value: &Value) -> Result<i64, ValueError> {
    let n = real_integer(value)?;
    if n < 0 {
        return Err(ValueError::InvalidArgument("must be non-negative".into()));
    }
    Ok(n)
}

pub(crate) fn string_ref(value: &Value) -> Result<&str, ValueError> {
    match value {
        Value::String(text) => Ok(text.as_str()),
        other => Err(ValueError::TypeMismatch {
            expected: "a string",
            found: other.kind(),
        }),
    }
}

pub(crate) fn real_f64(x: f64) -> Result<Value, ValueError> {
    Number::real(x).map(Value::Number)
}

pub(crate) fn require_finite(x: f64) -> Result<f64, ValueError> {
    if x.is_finite() {
        Ok(if x == 0.0 { 0.0 } else { x })
    } else {
        Err(ValueError::NonFiniteResult)
    }
}
