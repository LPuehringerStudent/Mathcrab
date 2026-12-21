//! Classical orthogonal polynomial families.

use crate::error::ValueError;
use crate::numeric::Number;
use crate::value::Value;

use super::helpers::{MAX_ORDER, integer_arg, number_arg, two_args, wrong_arity};

fn order_arg(value: &Value) -> Result<usize, ValueError> {
    Ok(integer_arg(value, "order", 0, MAX_ORDER)? as usize)
}

fn order_and_x(name: &str, args: &[Value]) -> Result<(usize, Number), ValueError> {
    let (order_value, x_value) = two_args(name, args)?;
    Ok((order_arg(order_value)?, number_arg(x_value)?))
}

fn real_number(value: f64) -> Result<Number, ValueError> {
    Number::real(value)
}

fn legendre(n: usize, x: Number) -> Result<Number, ValueError> {
    if n == 0 {
        return real_number(1.0);
    }
    let mut prev = real_number(1.0)?;
    let mut curr = x;
    for k in 1..n {
        let kf = k as f64;
        let first = real_number(2.0 * kf + 1.0)?
            .checked_mul(x)?
            .checked_mul(curr)?;
        let second = real_number(kf)?.checked_mul(prev)?;
        let next = first
            .checked_sub(second)?
            .checked_div(real_number(kf + 1.0)?)?;
        prev = curr;
        curr = next;
    }
    Ok(curr)
}

fn chebyshev_first(n: usize, x: Number) -> Result<Number, ValueError> {
    if n == 0 {
        return real_number(1.0);
    }
    let mut prev = real_number(1.0)?;
    let mut curr = x;
    let two_x = real_number(2.0)?.checked_mul(x)?;
    for _ in 1..n {
        let next = two_x.checked_mul(curr)?.checked_sub(prev)?;
        prev = curr;
        curr = next;
    }
    Ok(curr)
}

fn chebyshev_second(n: usize, x: Number) -> Result<Number, ValueError> {
    if n == 0 {
        return real_number(1.0);
    }
    let two_x = real_number(2.0)?.checked_mul(x)?;
    let mut prev = real_number(1.0)?;
    let mut curr = two_x;
    for _ in 1..n {
        let next = two_x.checked_mul(curr)?.checked_sub(prev)?;
        prev = curr;
        curr = next;
    }
    Ok(curr)
}

fn hermite(n: usize, x: Number) -> Result<Number, ValueError> {
    if n == 0 {
        return real_number(1.0);
    }
    let two_x = real_number(2.0)?.checked_mul(x)?;
    let mut prev = real_number(1.0)?;
    let mut curr = two_x;
    for k in 1..n {
        let second = real_number(2.0 * k as f64)?.checked_mul(prev)?;
        let next = two_x.checked_mul(curr)?.checked_sub(second)?;
        prev = curr;
        curr = next;
    }
    Ok(curr)
}

fn laguerre(n: usize, x: Number) -> Result<Number, ValueError> {
    if n == 0 {
        return real_number(1.0);
    }
    let mut prev = real_number(1.0)?;
    let mut curr = real_number(1.0)?.checked_sub(x)?;
    for k in 1..n {
        let kf = k as f64;
        let coeff = real_number(2.0 * kf + 1.0)?.checked_sub(x)?;
        let first = coeff.checked_mul(curr)?;
        let second = real_number(kf)?.checked_mul(prev)?;
        let next = first
            .checked_sub(second)?
            .checked_div(real_number(kf + 1.0)?)?;
        prev = curr;
        curr = next;
    }
    Ok(curr)
}

fn jacobi(n: usize, a: Number, b: Number, x: Number) -> Result<Number, ValueError> {
    if n == 0 {
        return real_number(1.0);
    }
    let two = real_number(2.0)?;
    let a_plus_b = a.checked_add(b)?;
    let p1_numerator = a
        .checked_sub(b)?
        .checked_add(a_plus_b.checked_add(two)?.checked_mul(x)?)?;
    let mut prev = real_number(1.0)?;
    let mut curr = p1_numerator.checked_div(two)?;
    let a_sq = a.checked_mul(a)?;
    let b_sq = b.checked_mul(b)?;
    let a_sq_minus_b_sq = a_sq.checked_sub(b_sq)?;
    for k in 1..n {
        let kf = k as f64;
        let k_plus_one = kf + 1.0;
        let ab_plus = a_plus_b.checked_add(real_number(kf)?)?;
        let ab_plus_one = ab_plus.checked_add(real_number(1.0)?)?;
        let two_k_ab = real_number(2.0 * kf)?.checked_add(a_plus_b)?;
        let two_k_ab1 = two_k_ab.checked_add(real_number(1.0)?)?;
        let two_k_ab2 = two_k_ab.checked_add(two)?;

        let inner = two_k_ab
            .checked_mul(two_k_ab2)?
            .checked_mul(x)?
            .checked_add(a_sq_minus_b_sq)?;
        let term1 = two_k_ab1.checked_mul(inner)?.checked_mul(curr)?;
        let ka = real_number(kf)?.checked_add(a)?;
        let kb = real_number(kf)?.checked_add(b)?;
        let term2 = two
            .checked_mul(ka)?
            .checked_mul(kb)?
            .checked_mul(two_k_ab2)?
            .checked_mul(prev)?;
        let denominator = two
            .checked_mul(real_number(k_plus_one)?)?
            .checked_mul(ab_plus_one)?
            .checked_mul(two_k_ab)?;
        if denominator.is_zero() {
            return Err(ValueError::DivisionByZero);
        }
        let next = term1.checked_sub(term2)?.checked_div(denominator)?;
        prev = curr;
        curr = next;
    }
    Ok(curr)
}

/// Dispatch orthogonal polynomials.
pub(crate) fn dispatch(name: &str, args: &[Value]) -> Option<Result<Value, ValueError>> {
    let result = match name {
        "leg" => order_and_x("Leg", args).and_then(|(n, x)| legendre(n, x)),
        "tcheb" => order_and_x("Tcheb", args).and_then(|(n, x)| chebyshev_first(n, x)),
        "ucheb" => order_and_x("Ucheb", args).and_then(|(n, x)| chebyshev_second(n, x)),
        "her" => order_and_x("Her", args).and_then(|(n, x)| hermite(n, x)),
        "lag" => order_and_x("Lag", args).and_then(|(n, x)| laguerre(n, x)),
        "jac" => {
            if args.len() != 4 {
                Err(wrong_arity("Jac", "4", args.len()))
            } else {
                order_arg(&args[0]).and_then(|n| {
                    let a = number_arg(&args[1])?;
                    let b = number_arg(&args[2])?;
                    let x = number_arg(&args[3])?;
                    jacobi(n, a, b, x)
                })
            }
        }
        _ => return None,
    };
    Some(result.map(Value::Number))
}
