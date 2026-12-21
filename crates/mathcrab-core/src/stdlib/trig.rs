//! Trigonometric, hyperbolic, and polar-angle built-ins.

use std::f64::consts::PI;

use crate::error::ValueError;
use crate::numeric::Number;
use crate::value::{Value, ValueKind};

use super::util::{dimensionless_number, one_arg, real_f64, require_finite, wrong_arity};

#[inline(never)]
pub(crate) fn dispatch(name: &str, args: &[Value]) -> Option<Result<Value, ValueError>> {
    Some(match name {
        "cot" => unary(name, args, |n| Number::real(1.0)?.checked_div(n.tan()?)),
        "sec" => unary(name, args, |n| Number::real(1.0)?.checked_div(n.cos()?)),
        "csc" => unary(name, args, |n| Number::real(1.0)?.checked_div(n.sin()?)),
        "coth" => unary(name, args, |n| Number::real(1.0)?.checked_div(n.tanh()?)),
        "sech" => unary(name, args, |n| Number::real(1.0)?.checked_div(n.cosh()?)),
        "csch" => unary(name, args, |n| Number::real(1.0)?.checked_div(n.sinh()?)),
        "acot" => unary(name, args, acot_number),
        "asec" => unary(name, args, |n| {
            let reciprocal = Number::real(1.0)?.checked_div(n)?;
            reciprocal.acos()
        }),
        "acsc" => unary(name, args, |n| {
            let reciprocal = Number::real(1.0)?.checked_div(n)?;
            reciprocal.asin()
        }),
        "acoth" => unary(name, args, |n| {
            let reciprocal = Number::real(1.0)?.checked_div(n)?;
            reciprocal.atanh()
        }),
        "asech" => unary(name, args, |n| {
            let reciprocal = Number::real(1.0)?.checked_div(n)?;
            reciprocal.acosh()
        }),
        "acsch" => unary(name, args, |n| {
            let reciprocal = Number::real(1.0)?.checked_div(n)?;
            reciprocal.asinh()
        }),
        "sinc" => unary(name, args, sinc_number),
        "angle" => builtin_angle(args),
        _ => return None,
    })
}

fn unary(
    name: &str,
    args: &[Value],
    operation: fn(Number) -> Result<Number, ValueError>,
) -> Result<Value, ValueError> {
    let value = one_arg(name, args)?;
    let number = dimensionless_number(value)?;
    operation(number).map(Value::Number)
}

fn sinc_number(number: Number) -> Result<Number, ValueError> {
    if number.is_zero() {
        return Number::real(1.0);
    }
    match number {
        Number::Real(x) if x.abs() < 1e-4 => {
            // Series avoids cancellation in sin(x)/x near zero.
            let x2 = x * x;
            let value = 1.0 - x2 / 6.0 + x2 * x2 / 120.0 - x2 * x2 * x2 / 5040.0;
            Number::real(value)
        }
        Number::Complex(c) if c.re.abs() + c.im.abs() < 1e-4 => {
            // sin(z)/z = 1 - z^2/6 + z^4/120 - ... for complex z.
            let z = number;
            let z2 = z.checked_mul(z)?;
            let z4 = z2.checked_mul(z2)?;
            let z6 = z4.checked_mul(z2)?;
            let c1 = Number::real(1.0)?;
            let c6 = Number::real(1.0 / 6.0)?;
            let c120 = Number::real(1.0 / 120.0)?;
            let c5040 = Number::real(1.0 / 5040.0)?;
            c1.checked_sub(z2.checked_mul(c6)?)?
                .checked_add(z4.checked_mul(c120)?)?
                .checked_sub(z6.checked_mul(c5040)?)
        }
        Number::Real(x) => {
            let value = x.sin() / x;
            finite_number(value)
        }
        Number::Complex(_) => {
            let ratio = number.sin()?.checked_div(number)?;
            Ok(ratio)
        }
    }
}

fn finite_number(x: f64) -> Result<Number, ValueError> {
    Number::real(x)
}

fn acot_number(number: Number) -> Result<Number, ValueError> {
    match number {
        Number::Real(x) => {
            if x == 0.0 {
                return Number::real(PI / 2.0);
            }
            let angle = (1.0 / x).atan();
            let value = if x > 0.0 { angle } else { angle + PI };
            finite_number(value)
        }
        Number::Complex(_) => {
            let reciprocal = Number::real(1.0)?.checked_div(number)?;
            reciprocal.atan()
        }
    }
}

fn builtin_angle(args: &[Value]) -> Result<Value, ValueError> {
    if args.len() != 2 {
        return Err(wrong_arity("angle", "2", args.len()));
    }
    let (x_si, y_si) = match (&args[0], &args[1]) {
        (Value::Number(Number::Real(x)), Value::Number(Number::Real(y))) => (*x, *y),
        (Value::Quantity(qx), Value::Quantity(qy)) => {
            if qx.dim != qy.dim {
                return Err(ValueError::DimensionMismatch);
            }
            let (Number::Real(x), Number::Real(y)) = (qx.value, qy.value) else {
                return Err(ValueError::TypeMismatch {
                    expected: "a real quantity",
                    found: ValueKind::Quantity,
                });
            };
            (x, y)
        }
        (Value::Number(Number::Complex(_)), _) | (_, Value::Number(Number::Complex(_))) => {
            return Err(ValueError::TypeMismatch {
                expected: "a real number",
                found: ValueKind::Number,
            });
        }
        (Value::Quantity(q), _) if matches!(q.value, Number::Complex(_)) => {
            return Err(ValueError::TypeMismatch {
                expected: "a real quantity",
                found: ValueKind::Quantity,
            });
        }
        (_, Value::Quantity(q)) if matches!(q.value, Number::Complex(_)) => {
            return Err(ValueError::TypeMismatch {
                expected: "a real quantity",
                found: ValueKind::Quantity,
            });
        }
        (a, b)
            if matches!(a, Value::Number(_) | Value::Quantity(_))
                && matches!(b, Value::Number(_) | Value::Quantity(_)) =>
        {
            return Err(ValueError::DimensionMismatch);
        }
        (Value::Number(_) | Value::Quantity(_), b) => {
            return Err(ValueError::TypeMismatch {
                expected: "a number or quantity",
                found: b.kind(),
            });
        }
        (a, _) => {
            return Err(ValueError::TypeMismatch {
                expected: "a number or quantity",
                found: a.kind(),
            });
        }
    };
    if x_si == 0.0 && y_si == 0.0 {
        return Err(ValueError::InvalidArgument(
            "angle(0, 0) is undefined".into(),
        ));
    }
    let mut theta = y_si.atan2(x_si);
    if theta < 0.0 {
        theta += 2.0 * PI;
    }
    if theta >= 2.0 * PI {
        theta = 0.0;
    }
    real_f64(require_finite(theta)?)
}
