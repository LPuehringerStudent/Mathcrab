//! Error functions, Gamma family, incomplete gamma/beta, and digamma.

use std::f64::consts::PI;

use crate::error::ValueError;
use crate::numeric::Number;
use crate::value::Value;

use super::helpers::{finite, number_arg, one_arg, real_arg, real_result, wrong_arity};

const LANCZOS: [f64; 9] = [
    0.999_999_999_999_809_9,
    676.520_368_121_885_1,
    -1_259.139_216_722_402_8,
    771.323_428_777_653_1,
    -176.615_029_162_140_6,
    12.507_343_278_686_905,
    -0.138_571_095_265_720_12,
    9.984_369_578_019_572e-6,
    1.505_632_735_149_311_6e-7,
];

const HALF_LN_TWO_PI: f64 = 0.918_938_533_204_672_7;
const MAX_ITER: usize = 1000;
const EPS: f64 = 1e-15;
const FPMIN: f64 = 1e-300;

fn is_non_positive_integer(x: f64) -> bool {
    x <= 0.0 && x.fract() == 0.0
}

fn lgamma_positive_real(x: f64) -> f64 {
    debug_assert!(x > 0.0);
    let z = x - 1.0;
    let mut sum = LANCZOS[0];
    for (idx, coeff) in LANCZOS.iter().enumerate().skip(1) {
        sum += coeff / (z + idx as f64);
    }
    let t = z + 7.5;
    HALF_LN_TWO_PI + (z + 0.5) * t.ln() - t + sum.ln()
}

fn ln_gamma_real(x: f64) -> Result<f64, ValueError> {
    if x.is_nan() || x.is_infinite() {
        return Err(ValueError::NonFiniteResult);
    }
    if x > 0.0 {
        return finite(lgamma_positive_real(x));
    }
    if is_non_positive_integer(x) {
        return Err(ValueError::InvalidArgument(
            "Gamma is undefined at non-positive integers".into(),
        ));
    }
    let sin_pix = (PI * x).sin();
    if sin_pix == 0.0 {
        return Err(ValueError::InvalidArgument(
            "Gamma is undefined at non-positive integers".into(),
        ));
    }
    let reflected = lgamma_positive_real(1.0 - x);
    finite(PI.ln() - sin_pix.abs().ln() - reflected)
}

fn gamma_real(x: f64) -> Result<f64, ValueError> {
    if x.is_nan() || x.is_infinite() {
        return Err(ValueError::NonFiniteResult);
    }
    if x > 0.0 {
        let log = lgamma_positive_real(x);
        return if log > 709.782_712_893_384 {
            Err(ValueError::NonFiniteResult)
        } else {
            finite(log.exp())
        };
    }
    if is_non_positive_integer(x) {
        return Err(ValueError::InvalidArgument(
            "Gamma is undefined at non-positive integers".into(),
        ));
    }
    let denominator = (PI * x).sin() * gamma_real(1.0 - x)?;
    if denominator == 0.0 {
        return Err(ValueError::DivisionByZero);
    }
    finite(PI / denominator)
}

fn lanczos_lgamma_number(z: Number) -> Result<Number, ValueError> {
    let zm1 = z.checked_sub(Number::real(1.0)?)?;
    let mut sum = Number::real(LANCZOS[0])?;
    for (idx, coeff) in LANCZOS.iter().enumerate().skip(1) {
        let denom = zm1.checked_add(Number::real(idx as f64)?)?;
        sum = sum.checked_add(Number::real(*coeff)?.checked_div(denom)?)?;
    }
    let t = zm1.checked_add(Number::real(7.5)?)?;
    let half = zm1.checked_add(Number::real(0.5)?)?;
    Number::real(HALF_LN_TWO_PI)?
        .checked_add(half.checked_mul(t.ln()?)?)?
        .checked_sub(t)?
        .checked_add(sum.ln()?)
}

fn ln_gamma_number(z: Number) -> Result<Number, ValueError> {
    if z.is_real() {
        return ln_gamma_real(z.re()).map(Number::Real);
    }
    if z.re() < 0.5 {
        let piz = Number::real(PI)?.checked_mul(z)?;
        let sin_piz = piz.sin()?;
        if sin_piz.is_zero() {
            return Err(ValueError::InvalidArgument(
                "Gamma is undefined at non-positive integers".into(),
            ));
        }
        let one_minus = Number::real(1.0)?.checked_sub(z)?;
        let reflected = ln_gamma_number(one_minus)?;
        return Number::real(PI)?
            .ln()?
            .checked_sub(sin_piz.ln()?)?
            .checked_sub(reflected);
    }
    lanczos_lgamma_number(z)
}

fn gamma_number(z: Number) -> Result<Number, ValueError> {
    if z.is_real() {
        return gamma_real(z.re()).map(Number::Real);
    }
    if z.re() < 0.5 {
        let piz = Number::real(PI)?.checked_mul(z)?;
        let sin_piz = piz.sin()?;
        if sin_piz.is_zero() {
            return Err(ValueError::InvalidArgument(
                "Gamma is undefined at non-positive integers".into(),
            ));
        }
        let one_minus = Number::real(1.0)?.checked_sub(z)?;
        let reflected = gamma_number(one_minus)?;
        let denominator = sin_piz.checked_mul(reflected)?;
        if denominator.is_zero() {
            return Err(ValueError::DivisionByZero);
        }
        return Number::real(PI)?.checked_div(denominator);
    }
    lanczos_lgamma_number(z)?.exp()
}

fn digamma_real(mut x: f64) -> Result<f64, ValueError> {
    if x.is_nan() || x.is_infinite() {
        return Err(ValueError::NonFiniteResult);
    }
    if x <= 0.0 {
        if is_non_positive_integer(x) {
            return Err(ValueError::InvalidArgument(
                "Psi is undefined at non-positive integers".into(),
            ));
        }
        let reflected = digamma_real(1.0 - x)?;
        let sin_pix = (PI * x).sin();
        if sin_pix == 0.0 {
            return Err(ValueError::InvalidArgument(
                "Psi is undefined at non-positive integers".into(),
            ));
        }
        let cot = (PI * x).cos() / sin_pix;
        return finite(reflected - PI * cot);
    }
    let mut result = 0.0;
    while x < 8.0 {
        result -= 1.0 / x;
        x += 1.0;
    }
    let inv = 1.0 / x;
    let inv2 = inv * inv;
    let series = inv2
        * (1.0 / 12.0
            - inv2 * (1.0 / 120.0 - inv2 * (1.0 / 252.0 - inv2 * (1.0 / 240.0 - inv2 / 132.0))));
    let value = result + x.ln() - 0.5 * inv - series;
    finite(value)
}

fn digamma_number(z: Number) -> Result<Number, ValueError> {
    if z.is_real() {
        return digamma_real(z.re()).map(Number::Real);
    }
    if z.re() < 0.5 {
        let one = Number::real(1.0)?;
        let reflected = digamma_number(one.checked_sub(z)?)?;
        let piz = Number::real(PI)?.checked_mul(z)?;
        let sin_piz = piz.sin()?;
        if sin_piz.is_zero() {
            return Err(ValueError::InvalidArgument(
                "Psi is undefined at non-positive integers".into(),
            ));
        }
        let cot = piz.cos()?.checked_div(sin_piz)?;
        let pi_cot = Number::real(PI)?.checked_mul(cot)?;
        return reflected.checked_sub(pi_cot);
    }
    let mut w = z;
    let mut acc = Number::real(0.0)?;
    while w.re() < 8.0 {
        let inv = Number::real(1.0)?.checked_div(w)?;
        acc = acc.checked_sub(inv)?;
        w = w.checked_add(Number::real(1.0)?)?;
    }
    let inv = Number::real(1.0)?.checked_div(w)?;
    let inv2 = inv.checked_mul(inv)?;
    let inv4 = inv2.checked_mul(inv2)?;
    let inv6 = inv4.checked_mul(inv2)?;
    let inv8 = inv4.checked_mul(inv4)?;
    let inv10 = inv8.checked_mul(inv2)?;
    let series = inv2
        .checked_mul(Number::real(1.0 / 12.0)?)?
        .checked_sub(inv4.checked_mul(Number::real(1.0 / 120.0)?)?)?
        .checked_add(inv6.checked_mul(Number::real(1.0 / 252.0)?)?)?
        .checked_sub(inv8.checked_mul(Number::real(1.0 / 240.0)?)?)?
        .checked_add(inv10.checked_mul(Number::real(1.0 / 132.0)?)?)?;
    acc.checked_add(w.ln()?)?
        .checked_sub(inv.checked_mul(Number::real(0.5)?)?)?
        .checked_sub(series)
}

/// Regularized lower incomplete gamma P(a, x) via series (x < a + 1).
fn gamma_p_series(a: f64, x: f64) -> Result<f64, ValueError> {
    if x == 0.0 {
        return Ok(0.0);
    }
    let log_gamma = lgamma_positive_real(a);
    let mut ap = a;
    let mut sum = 1.0 / a;
    let mut del = sum;
    for _ in 0..MAX_ITER {
        ap += 1.0;
        del *= x / ap;
        sum += del;
        if del.abs() < sum.abs() * EPS {
            break;
        }
    }
    let prefactor = (-x + a * x.ln() - log_gamma).exp();
    finite(prefactor * sum)
}

/// Continued fraction for the regularized upper incomplete gamma Q(a, x).
fn gamma_q_cf(a: f64, x: f64) -> Result<f64, ValueError> {
    let log_gamma = lgamma_positive_real(a);
    let mut b = x + 1.0 - a;
    let mut c = 1.0 / FPMIN;
    let mut d = 1.0 / b;
    let mut h = d;
    for i in 1..=MAX_ITER {
        let fi = i as f64;
        let an = -fi * (fi - a);
        b += 2.0;
        d = an * d + b;
        if d.abs() < FPMIN {
            d = FPMIN;
        }
        c = b + an / c;
        if c.abs() < FPMIN {
            c = FPMIN;
        }
        d = 1.0 / d;
        let del = d * c;
        h *= del;
        if (del - 1.0).abs() < EPS {
            break;
        }
    }
    let prefactor = (-x + a * x.ln() - log_gamma).exp();
    finite(prefactor * h)
}

fn incomplete_gamma_upper(a: f64, x: f64) -> Result<f64, ValueError> {
    if !a.is_finite() || a <= 0.0 {
        return Err(ValueError::InvalidArgument(
            "a must be a positive real number".into(),
        ));
    }
    if x < 0.0 || x.is_nan() || x.is_infinite() {
        return Err(ValueError::InvalidArgument(
            "x must be a non-negative real number".into(),
        ));
    }
    if x == 0.0 {
        return gamma_real(a);
    }
    if x < a + 1.0 {
        let p = gamma_p_series(a, x)?;
        let gamma = gamma_real(a)?;
        return finite(gamma * (1.0 - p));
    }
    let q = gamma_q_cf(a, x)?;
    finite(gamma_real(a)? * q)
}

fn beta_cf(a: f64, b: f64, x: f64) -> f64 {
    let qab = a + b;
    let qap = a + 1.0;
    let qam = a - 1.0;
    let mut c = 1.0;
    let mut d = 1.0 - qab * x / qap;
    if d.abs() < FPMIN {
        d = FPMIN;
    }
    d = 1.0 / d;
    let mut h = d;
    for m in 1..=MAX_ITER {
        let mf = m as f64;
        let m2 = 2.0 * mf;
        let aa = mf * (b - mf) * x / ((qam + m2) * (a + m2));
        d = 1.0 + aa * d;
        if d.abs() < FPMIN {
            d = FPMIN;
        }
        c = 1.0 + aa / c;
        if c.abs() < FPMIN {
            c = FPMIN;
        }
        d = 1.0 / d;
        h *= d * c;
        let aa = -(a + mf) * (qab + mf) * x / ((a + m2) * (qap + m2));
        d = 1.0 + aa * d;
        if d.abs() < FPMIN {
            d = FPMIN;
        }
        c = 1.0 + aa / c;
        if c.abs() < FPMIN {
            c = FPMIN;
        }
        d = 1.0 / d;
        let del = d * c;
        h *= del;
        if (del - 1.0).abs() < EPS {
            break;
        }
    }
    h
}

fn regularized_incomplete_beta(a: f64, b: f64, x: f64) -> Result<f64, ValueError> {
    if !a.is_finite() || !b.is_finite() || a <= 0.0 || b <= 0.0 {
        return Err(ValueError::InvalidArgument(
            "parameters must be positive real numbers".into(),
        ));
    }
    if !(0.0..=1.0).contains(&x) || x.is_nan() {
        return Err(ValueError::InvalidArgument(
            "probability must be between 0 and 1".into(),
        ));
    }
    if x == 0.0 {
        return Ok(0.0);
    }
    if x == 1.0 {
        return Ok(1.0);
    }
    let log_bt = lgamma_positive_real(a + b) - lgamma_positive_real(a) - lgamma_positive_real(b)
        + a * x.ln()
        + b * (1.0 - x).ln();
    let bt = log_bt.exp();
    let value = if x < (a + 1.0) / (a + b + 2.0) {
        bt * beta_cf(a, b, x) / a
    } else {
        1.0 - bt * beta_cf(b, a, 1.0 - x) / b
    };
    finite(value)
}

fn erf_real(x: f64) -> Result<f64, ValueError> {
    if x.is_nan() {
        return Err(ValueError::NonFiniteResult);
    }
    if x == 0.0 {
        return Ok(0.0);
    }
    if x.abs() > 6.0 {
        return Ok(x.signum());
    }
    let ax = x.abs();
    let x2 = ax * ax;
    let p = if x2 < 1.5 {
        gamma_p_series(0.5, x2)?
    } else {
        1.0 - gamma_q_cf(0.5, x2)?
    };
    finite(if x < 0.0 { -p } else { p })
}

fn erfc_real(x: f64) -> Result<f64, ValueError> {
    if x.is_nan() {
        return Err(ValueError::NonFiniteResult);
    }
    if x == 0.0 {
        return Ok(1.0);
    }
    if x > 0.0 {
        if x > 27.0 {
            return Ok(0.0);
        }
        let x2 = x * x;
        if x2 < 1.5 {
            finite(1.0 - gamma_p_series(0.5, x2)?)
        } else {
            gamma_q_cf(0.5, x2)
        }
    } else {
        if x < -27.0 {
            return Ok(2.0);
        }
        let ax = -x;
        let x2 = ax * ax;
        let upper = if x2 < 1.5 {
            1.0 - gamma_p_series(0.5, x2)?
        } else {
            gamma_q_cf(0.5, x2)?
        };
        finite(2.0 - upper)
    }
}

fn erf_series_number(z: Number) -> Result<Number, ValueError> {
    let z2 = z.checked_mul(z)?;
    let mut term = z;
    let mut sum = z;
    for n in 1..=400usize {
        let nf = n as f64;
        let factor = z2.checked_mul(Number::real(-(2.0 * nf - 1.0))?)?;
        let denom = Number::real(nf * (2.0 * nf + 1.0))?;
        term = term.checked_mul(factor)?.checked_div(denom)?;
        sum = sum.checked_add(term)?;
        let magnitude = term.magnitude()?;
        let scale = sum.magnitude()?.max(1e-300);
        if n > 4 && magnitude <= scale * 1e-17 {
            break;
        }
    }
    let coefficient = Number::real(2.0 / PI.sqrt())?;
    sum.checked_mul(coefficient)
}

fn erfc_complex_asympt(z: Number) -> Result<Number, ValueError> {
    let z2 = z.checked_mul(z)?;
    let inv2z2 = Number::real(0.5)?.checked_div(z2)?;
    let mut term = Number::real(1.0)?;
    let mut sum = term;
    let mut previous = 1.0_f64;
    for n in 1..=80usize {
        let factor = Number::real((2 * n - 1) as f64)?
            .checked_mul(inv2z2)?
            .checked_neg()?;
        term = term.checked_mul(factor)?;
        let magnitude = term.magnitude()?;
        if magnitude < 1e-17 {
            sum = sum.checked_add(term)?;
            break;
        }
        if magnitude > previous && n > 5 {
            break;
        }
        previous = magnitude;
        sum = sum.checked_add(term)?;
    }
    let exp_part = z2.checked_neg()?.exp()?;
    let denom = z.checked_mul(Number::real(PI.sqrt())?)?;
    exp_part.checked_mul(sum)?.checked_div(denom)
}

fn erfc_number(z: Number) -> Result<Number, ValueError> {
    if z.is_real() {
        return erfc_real(z.re()).map(Number::Real);
    }
    let magnitude = z.magnitude()?;
    if magnitude <= 3.0 {
        return Number::real(1.0)?.checked_sub(erf_series_number(z)?);
    }
    if z.re() < 0.0 {
        let positive = Number::real(0.0)?.checked_sub(z)?;
        return Number::real(2.0)?.checked_sub(erfc_complex_asympt(positive)?);
    }
    erfc_complex_asympt(z)
}

fn erf_number(z: Number) -> Result<Number, ValueError> {
    if z.is_real() {
        return erf_real(z.re()).map(Number::Real);
    }
    let magnitude = z.magnitude()?;
    if magnitude <= 3.0 {
        return erf_series_number(z);
    }
    Number::real(1.0)?.checked_sub(erfc_number(z)?)
}

fn erf_call(name: &str, args: &[Value]) -> Result<Value, ValueError> {
    let value = one_arg(name, args)?;
    let number = number_arg(value)?;
    erf_number(number).map(Value::Number)
}

fn erfc_call(name: &str, args: &[Value]) -> Result<Value, ValueError> {
    let value = one_arg(name, args)?;
    let number = number_arg(value)?;
    erfc_number(number).map(Value::Number)
}

fn gamma_call(args: &[Value]) -> Result<Value, ValueError> {
    match args {
        [value] => gamma_number(number_arg(value)?).map(Value::Number),
        [a_value, x_value] => {
            let a = real_arg(a_value)?;
            let x = real_arg(x_value)?;
            real_result(incomplete_gamma_upper(a, x)?)
        }
        _ => Err(wrong_arity("Gamma", "1 or 2", args.len())),
    }
}

fn lngamma_call(args: &[Value]) -> Result<Value, ValueError> {
    let value = one_arg("lnGamma", args)?;
    ln_gamma_number(number_arg(value)?).map(Value::Number)
}

fn psi_call(args: &[Value]) -> Result<Value, ValueError> {
    match args {
        [value] => digamma_number(number_arg(value)?).map(Value::Number),
        [_, _] => Err(ValueError::InvalidArgument("symbolic operator only".into())),
        _ => Err(wrong_arity("Psi", "1", args.len())),
    }
}

fn ibeta_call(args: &[Value]) -> Result<Value, ValueError> {
    if args.len() != 3 {
        return Err(wrong_arity("ibeta", "3", args.len()));
    }
    let probability = real_arg(&args[0])?;
    let a = real_arg(&args[1])?;
    let b = real_arg(&args[2])?;
    real_result(regularized_incomplete_beta(a, b, probability)?)
}

fn igamma_call(name: &str, args: &[Value]) -> Result<Value, ValueError> {
    match args {
        [a_value, x_value] => {
            let a = real_arg(a_value)?;
            let x = real_arg(x_value)?;
            real_result(incomplete_gamma_upper(a, x)?)
        }
        _ => Err(wrong_arity(name, "2", args.len())),
    }
}

/// Dispatch special functions.
pub(crate) fn dispatch(
    original: &str,
    name: &str,
    args: &[Value],
) -> Option<Result<Value, ValueError>> {
    let result = match (original, name) {
        (_, "erf") => erf_call("erf", args),
        (_, "erfc") => erfc_call("erfc", args),
        ("Γ", _) | (_, "gamma") => gamma_call(args),
        ("lnΓ", _) | (_, "lngamma") => lngamma_call(args),
        (_, "psi") => psi_call(args),
        (_, "ibeta") => ibeta_call(args),
        (_, "igamma") => igamma_call("igamma", args),
        _ => return None,
    };
    Some(result)
}
