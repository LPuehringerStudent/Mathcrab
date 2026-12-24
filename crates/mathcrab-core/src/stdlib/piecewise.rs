//! Piecewise, sign-step, Kronecker delta, and expression type predicates.

use crate::error::ValueError;
use crate::numeric::Number;
use crate::value::{Value, ValueKind};

use super::util::{dimensionless_number, one_arg, real_f64, real_integer, two_args, wrong_arity};

#[inline(never)]
pub(crate) fn dispatch(name: &str, args: &[Value]) -> Option<Result<Value, ValueError>> {
    Some(match name {
        "Φ" | "phi" | "heaviside" => builtin_heaviside(args),
        "δ" | "delta" => builtin_kronecker_delta(args),
        "Δ" => builtin_dirac(args),
        "isnan" => builtin_is_type(args, "IsNaN", |v| match v {
            Value::Number(n) => n.re().is_nan() || n.im().is_nan(),
            _ => matches!(v, Value::Undefined),
        }),
        "isscalar" => builtin_is_type(args, "IsScalar", |v| {
            matches!(v, Value::Number(_) | Value::Quantity(_))
        }),
        "isarray" => builtin_is_type(args, "IsArray", |v| {
            matches!(v, Value::Vector(_) | Value::Matrix(_))
        }),
        "isstring" => builtin_is_type(args, "IsString", |v| matches!(v, Value::String(_))),
        "isrange" => builtin_is_type(args, "IsRange", |v| matches!(v, Value::Range(_))),
        "isfunction" => builtin_is_type(args, "IsFunction", |v| matches!(v, Value::Function(_))),
        _ => return None,
    })
}

fn builtin_heaviside(args: &[Value]) -> Result<Value, ValueError> {
    let value = one_arg("Φ", args)?;
    match value {
        Value::Number(Number::Real(x)) => heaviside_scalar(*x),
        Value::Number(Number::Complex(_)) => Err(ValueError::TypeMismatch {
            expected: "a real number",
            found: ValueKind::Number,
        }),
        Value::Quantity(q) => match q.value {
            Number::Real(x) => heaviside_scalar(x),
            Number::Complex(_) => Err(ValueError::TypeMismatch {
                expected: "a real quantity",
                found: ValueKind::Quantity,
            }),
        },
        Value::Vector(items) => {
            let mut data = Vec::with_capacity(items.len());
            for item in items {
                data.push(builtin_heaviside(std::slice::from_ref(item))?);
            }
            Value::vector(data)
        }
        Value::Matrix(matrix) => {
            let mut data = Vec::with_capacity(matrix.data.len());
            for item in &matrix.data {
                data.push(builtin_heaviside(std::slice::from_ref(item))?);
            }
            Value::matrix(matrix.rows, matrix.cols, data)
        }
        other => Err(ValueError::TypeMismatch {
            expected: "a number or quantity",
            found: other.kind(),
        }),
    }
}

fn heaviside_scalar(x: f64) -> Result<Value, ValueError> {
    let result = if x < 0.0 {
        0.0
    } else if x > 0.0 {
        1.0
    } else {
        0.5
    };
    real_f64(result)
}

fn require_kronecker_integer(x: f64) -> Result<(), ValueError> {
    // Matches `Efi::isBigInteger` used by `mcdelta`: exact up to 2^53 - 1 and
    // tolerant of binary floating-point rounding near an integer.
    if !x.is_finite() || x.abs() > 9_007_199_254_740_991.0 {
        return Err(ValueError::InvalidArgument("must be integer".into()));
    }
    let frac = x.fract().abs();
    if frac > 1e-10 && frac < 0.999_999_999_9 {
        return Err(ValueError::InvalidArgument("must be integer".into()));
    }
    Ok(())
}

/// The impulse is zero everywhere except at zero, where it has no value.
fn builtin_dirac(args: &[Value]) -> Result<Value, ValueError> {
    let x = match args {
        [x] => x,
        [order, x] => {
            if real_integer(order)? < 0 {
                return Err(ValueError::InvalidArgument(
                    "the order of Δ must not be negative".into(),
                ));
            }
            x
        }
        _ => return Err(wrong_arity("Δ", "1 or 2", args.len())),
    };
    let x = match x {
        Value::Quantity(quantity) => quantity.value,
        other => dimensionless_number(other)?,
    };
    if x.is_zero() {
        return Err(ValueError::NonFiniteResult);
    }
    real_f64(0.0)
}

fn builtin_kronecker_delta(args: &[Value]) -> Result<Value, ValueError> {
    let (m, n) = two_args("δ", args)?;
    let equal = match (m, n) {
        (Value::Number(Number::Real(a)), Value::Number(Number::Real(b))) => {
            require_kronecker_integer(*a)?;
            require_kronecker_integer(*b)?;
            a == b
        }
        (Value::Number(Number::Real(_)), Value::Quantity(_))
        | (Value::Quantity(_), Value::Number(Number::Real(_))) => {
            return Err(ValueError::DimensionMismatch);
        }
        (Value::Quantity(a), Value::Quantity(b)) => {
            if a.dim != b.dim {
                return Err(ValueError::DimensionMismatch);
            }
            match (a.value, b.value) {
                (Number::Real(x), Number::Real(y)) => {
                    require_kronecker_integer(x)?;
                    require_kronecker_integer(y)?;
                    x == y
                }
                _ => {
                    return Err(ValueError::TypeMismatch {
                        expected: "a real quantity",
                        found: ValueKind::Quantity,
                    });
                }
            }
        }
        (Value::Number(Number::Complex(_)), _) | (_, Value::Number(Number::Complex(_))) => {
            return Err(ValueError::TypeMismatch {
                expected: "a real number",
                found: ValueKind::Number,
            });
        }
        (Value::Number(_), other) | (Value::Quantity(_), other) => {
            return Err(ValueError::TypeMismatch {
                expected: "a number or quantity",
                found: other.kind(),
            });
        }
        (other, _) => {
            return Err(ValueError::TypeMismatch {
                expected: "a number or quantity",
                found: other.kind(),
            });
        }
    };
    real_f64(if equal { 1.0 } else { 0.0 })
}

fn builtin_is_type(
    args: &[Value],
    name: &str,
    predicate: impl Fn(&Value) -> bool,
) -> Result<Value, ValueError> {
    let value = one_arg(name, args)?;
    Ok(Value::Bool(predicate(value)))
}
