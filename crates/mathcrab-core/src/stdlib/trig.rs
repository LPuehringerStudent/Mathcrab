//! Complete trigonometric, hyperbolic, and complex helper functions.

use std::f64::consts::PI;

use crate::error::ValueError;
use crate::numeric::Number;
use crate::value::Value;

use super::helpers::{number_arg, one_arg, real_arg, real_result, two_args};

fn unary_number(
    name: &str,
    args: &[Value],
    operation: impl FnOnce(Number) -> Result<Number, ValueError>,
) -> Result<Value, ValueError> {
    let value = one_arg(name, args)?;
    let number = number_arg(value)?;
    operation(number).map(Value::Number)
}

fn reciprocal(number: Number) -> Result<Number, ValueError> {
    Number::real(1.0)?.checked_div(number)
}

fn sine_number(number: Number) -> Result<Number, ValueError> {
    number.sin()
}

fn cosine_number(number: Number) -> Result<Number, ValueError> {
    number.cos()
}

fn cotangent(number: Number) -> Result<Number, ValueError> {
    cosine_number(number)?.checked_div(sine_number(number)?)
}

fn secant(number: Number) -> Result<Number, ValueError> {
    cosine_number(number).and_then(reciprocal)
}

fn cosecant(number: Number) -> Result<Number, ValueError> {
    sine_number(number).and_then(reciprocal)
}

fn hyperbolic_cotangent(number: Number) -> Result<Number, ValueError> {
    number.cosh()?.checked_div(number.sinh()?)
}

fn hyperbolic_secant(number: Number) -> Result<Number, ValueError> {
    number.cosh().and_then(reciprocal)
}

fn hyperbolic_cosecant(number: Number) -> Result<Number, ValueError> {
    number.sinh().and_then(reciprocal)
}

/// `acot(z) = pi/2 - atan(z)`, matching the reference branch cut.
fn arccotangent(number: Number) -> Result<Number, ValueError> {
    Number::real(PI / 2.0)?.checked_sub(number.atan()?)
}

fn arcsecant(number: Number) -> Result<Number, ValueError> {
    if number.is_zero() {
        return Err(ValueError::DivisionByZero);
    }
    reciprocal(number)?.acos()
}

fn arccosecant(number: Number) -> Result<Number, ValueError> {
    if number.is_zero() {
        return Err(ValueError::DivisionByZero);
    }
    reciprocal(number)?.asin()
}

fn hyperbolic_arccotangent(number: Number) -> Result<Number, ValueError> {
    if number.is_real() && number.re().abs() > 1.0 {
        return reciprocal(number)?.atanh();
    }
    let one = Number::real(1.0)?;
    let numerator = number.checked_add(one)?;
    let denominator = number.checked_sub(one)?;
    if denominator.is_zero() {
        return Err(ValueError::DivisionByZero);
    }
    numerator
        .checked_div(denominator)?
        .ln()?
        .checked_mul(Number::real(0.5)?)
}

fn hyperbolic_arcsecant(number: Number) -> Result<Number, ValueError> {
    if number.is_zero() {
        return Err(ValueError::DivisionByZero);
    }
    reciprocal(number)?.acosh()
}

fn hyperbolic_arccosecant(number: Number) -> Result<Number, ValueError> {
    if number.is_zero() {
        return Err(ValueError::DivisionByZero);
    }
    reciprocal(number)?.asinh()
}

fn sinc(number: Number) -> Result<Number, ValueError> {
    if number.re().abs() < 1e-4 && number.im().abs() < 1e-4 {
        let z2 = number.checked_mul(number)?;
        let z4 = z2.checked_mul(z2)?;
        let series = Number::real(1.0)?
            .checked_sub(z2.checked_mul(Number::real(1.0 / 6.0)?)?)?
            .checked_add(z4.checked_mul(Number::real(1.0 / 120.0)?)?)?;
        return Ok(series);
    }
    number.sin()?.checked_div(number)
}

fn angle(args: &[Value]) -> Result<Value, ValueError> {
    let (x_value, y_value) = two_args("angle", args)?;
    let x = real_arg(x_value)?;
    let y = real_arg(y_value)?;
    if x == 0.0 && y == 0.0 {
        return Err(ValueError::InvalidArgument(
            "angle(0, 0) is undefined".into(),
        ));
    }
    let mut angle = y.atan2(x);
    if angle < 0.0 {
        angle += 2.0 * PI;
    }
    real_result(angle)
}

/// Dispatch the WP-26 trig/hyperbolic family. Returns `None` for other names.
pub(crate) fn dispatch(name: &str, args: &[Value]) -> Option<Result<Value, ValueError>> {
    let result = match name {
        "cot" => unary_number("cot", args, cotangent),
        "sec" => unary_number("sec", args, secant),
        "csc" => unary_number("csc", args, cosecant),
        "acot" => unary_number("acot", args, arccotangent),
        "asec" => unary_number("asec", args, arcsecant),
        "acsc" => unary_number("acsc", args, arccosecant),
        "coth" => unary_number("coth", args, hyperbolic_cotangent),
        "sech" => unary_number("sech", args, hyperbolic_secant),
        "csch" => unary_number("csch", args, hyperbolic_cosecant),
        "acoth" => unary_number("acoth", args, hyperbolic_arccotangent),
        "asech" => unary_number("asech", args, hyperbolic_arcsecant),
        "acsch" => unary_number("acsch", args, hyperbolic_arccosecant),
        "sinc" => unary_number("sinc", args, sinc),
        "angle" => angle(args),
        _ => return None,
    };
    Some(result)
}
