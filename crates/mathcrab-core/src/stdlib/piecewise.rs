//! Piecewise step functions, Kronecker delta, and worksheet type predicates.

use crate::error::ValueError;
use crate::value::Value;

use super::helpers::{one_arg, real_arg, real_result, two_args};

fn heaviside(args: &[Value]) -> Result<Value, ValueError> {
    let value = one_arg("Heaviside", args)?;
    let x = real_arg(value)?;
    let result = if x > 0.0 {
        1.0
    } else if x < 0.0 {
        0.0
    } else {
        0.5
    };
    real_result(result)
}

fn kronecker_delta(args: &[Value]) -> Result<Value, ValueError> {
    let (first, second) = two_args("δ", args)?;
    let a = real_arg(first)?;
    let b = real_arg(second)?;
    if a.fract() != 0.0 || b.fract() != 0.0 {
        return Err(ValueError::InvalidArgument("must be integer".into()));
    }
    real_result(if a == b { 1.0 } else { 0.0 })
}

fn predicate(args: &[Value], check: impl FnOnce(&Value) -> bool) -> Result<Value, ValueError> {
    let value = one_arg("predicate", args)?;
    Ok(Value::Bool(check(value)))
}

/// Dispatch piecewise and type-predicate functions.
pub(crate) fn dispatch(
    original: &str,
    name: &str,
    args: &[Value],
) -> Option<Result<Value, ValueError>> {
    let result = match (original, name) {
        ("Φ", _) | (_, "heaviside") | (_, "phi") => heaviside(args),
        ("δ", _) | (_, "delta") | (_, "kroneckerdelta") | (_, "kronecker_delta") => {
            kronecker_delta(args)
        }
        (_, "isnan") => predicate(args, |value| match value {
            Value::Number(number) => number.re().is_nan() || number.im().is_nan(),
            Value::Quantity(q) => q.value.re().is_nan() || q.value.im().is_nan(),
            _ => false,
        }),
        (_, "isscalar") => predicate(args, |value| {
            matches!(value, Value::Number(_) | Value::Quantity(_))
        }),
        (_, "isarray") => predicate(args, |value| {
            matches!(value, Value::Vector(_) | Value::Matrix(_))
        }),
        (_, "isstring") => predicate(args, |value| matches!(value, Value::String(_))),
        (_, "isfunction") => predicate(args, |value| matches!(value, Value::Function(_))),
        _ => return None,
    };
    Some(result)
}
