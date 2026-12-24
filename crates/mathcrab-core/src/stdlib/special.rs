//! Special functions: error, gamma, incomplete gamma/beta, digamma, and
//! classical orthogonal polynomials.

use std::f64::consts::PI;

use crate::error::ValueError;
use crate::numeric::Number;
use crate::value::Value;

use super::complex::C;
use super::hypergeometric::{fhyper, hypergeometric, mhyper};
use super::integral_functions::{
    as_fraction, beta, cosine_integral, double_factorial, elliptic_e, elliptic_f, elliptic_pi,
    erf_complex, exponential_integral, exponential_integral_of_order, fresnel, is_prime, lambert_w,
    logarithmic_integral, offset_logarithmic_integral, polygamma, polylogarithm, sine_integral,
    zeta,
};
use super::util::{
    dimensionless_number, nonnegative_integer, one_arg, real_f64, real_number, three_args,
    two_args, wrong_arity,
};

const LANCZOS_G: f64 = 7.0;
const LANCZOS_COEFFS: [f64; 9] = [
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

const MAX_POLY_DEGREE: i64 = 100_000;

#[inline(never)]
pub(crate) fn dispatch(
    original: &str,
    name: &str,
    args: &[Value],
) -> Option<Result<Value, ValueError>> {
    Some(match name {
        "erf" => match args {
            [Value::Number(z)] if z.im() != 0.0 => {
                erf_complex((*z).into()).number().map(Value::Number)
            }
            _ => unary_real_special("erf", args, erf_real),
        },
        "erfc" => unary_real_special("erfc", args, erfc_real),
        "Γ" | "gamma" => builtin_gamma(args),
        "lnΓ" | "lnγ" | "lngamma" => unary_number_special("lnGamma", args, ln_gamma_number),
        "psi" if args.len() == 2 => builtin_polygamma(args),
        "psi" => unary_number_special("Psi", args, digamma_number),
        "beta" => {
            let numbers = numbers("beta", "2", args, 2..=2);
            numbers.and_then(|z| beta(z[0], z[1]).map(Value::Number))
        }
        "fact2" => one_arg("fact2", args)
            .and_then(real_number)
            .and_then(double_factorial)
            .and_then(real_f64),
        "isprime" => builtin_is_prime(args),
        "numer" | "denom" => builtin_fraction_part(name, args),
        "fhyper" => reals::<4>("fhyper", "4", args)
            .and_then(|[a, b, c, x]| fhyper(a, b, c, x))
            .and_then(real_f64),
        "mhyper" => reals::<3>("mhyper", "3", args)
            .and_then(|[a, b, x]| mhyper(a, b, x))
            .and_then(real_f64),
        "hypergeom" => builtin_hypergeom(args),
        "ibeta" => builtin_ibeta(args),
        "igamma" => builtin_igamma(args),
        "leg" => builtin_classical_poly("Leg", args, legendre),
        "tcheb" => builtin_classical_poly("Tcheb", args, chebyshev_t),
        "ucheb" => builtin_classical_poly("Ucheb", args, chebyshev_u),
        "her" => builtin_classical_poly("Her", args, hermite),
        "lag" => builtin_classical_poly("Lag", args, laguerre),
        "jac" => builtin_jacobi(args),
        _ => return integral_function(original, name, args),
    })
}

/// The functions defined by integrals and series of a complex number.
fn integral_function(
    original: &str,
    name: &str,
    args: &[Value],
) -> Option<Result<Value, ValueError>> {
    let one = |shown: &str, operation: fn(C) -> Result<C, ValueError>| {
        operation(numbers(shown, "1", args, 1..=1)?[0].into())
    };
    let result = match name {
        "ei" if args.len() == 2 => numbers("Ei", "1 or 2", args, 1..=2)
            .and_then(|z| exponential_integral_of_order(real_order("Ei", z[0])?, z[1].into())),
        "ei" => one("Ei", exponential_integral),
        "li" if original.starts_with('L') => one("Li", offset_logarithmic_integral),
        "li" => one("li", logarithmic_integral),
        "si" => one("Si", |z| sine_integral(z, false)),
        "shi" => one("Shi", |z| sine_integral(z, true)),
        "ci" => one("Ci", |z| cosine_integral(z, false)),
        "chi" => one("Chi", |z| cosine_integral(z, true)),
        "fresnelc" => one("FresnelC", |z| fresnel(z, false)),
        "fresnels" => one("FresnelS", |z| fresnel(z, true)),
        "zeta" => one("Zeta", zeta),
        "dilog" => one("dilog", |z| polylogarithm(2, C { re: 1.0, im: 0.0 } - z)),
        "polylog" => numbers("polylog", "2", args, 2..=2)
            .and_then(|z| polylogarithm(real_order("polylog", z[0])? as i64, z[1].into())),
        "lambertw" => numbers("LambertW", "1 or 2", args, 1..=2).and_then(|z| match z[..] {
            [branch, z] => lambert_w(real_order("LambertW", branch)?, z.into()),
            _ => lambert_w(0.0, z[0].into()),
        }),
        "elliptick" => one("ellipticK", |m| elliptic_f(ONE, m)),
        "ellipticf" => numbers("ellipticF", "2", args, 2..=2)
            .and_then(|z| elliptic_f(z[0].into(), z[1].into())),
        "elliptice" => numbers("ellipticE", "1 or 2", args, 1..=2).and_then(|z| match z[..] {
            [z, m] => elliptic_e(z.into(), m.into()),
            _ => elliptic_e(ONE, z[0].into()),
        }),
        "ellipticpi" => numbers("ellipticPi", "2 or 3", args, 2..=3).and_then(|z| match z[..] {
            [z, n, m] => elliptic_pi(z.into(), n.into(), m.into()),
            _ => elliptic_pi(ONE, z[0].into(), z[1].into()),
        }),
        _ => return None,
    };
    Some(result.and_then(|value| Ok(Value::Number(value.number()?))))
}

const ONE: C = C { re: 1.0, im: 0.0 };

/// Dimensionless numbers from the arguments, `count` of them.
fn numbers(
    name: &str,
    expected: &'static str,
    args: &[Value],
    count: std::ops::RangeInclusive<usize>,
) -> Result<Vec<Number>, ValueError> {
    if !count.contains(&args.len()) {
        return Err(wrong_arity(name, expected, args.len()));
    }
    args.iter().map(dimensionless_number).collect()
}

fn reals<const N: usize>(
    name: &str,
    expected: &'static str,
    args: &[Value],
) -> Result<[f64; N], ValueError> {
    if args.len() != N {
        return Err(wrong_arity(name, expected, args.len()));
    }
    let mut values = [0.0; N];
    for (value, arg) in values.iter_mut().zip(args) {
        *value = real_number(arg)?;
    }
    Ok(values)
}

fn real_order(name: &str, order: Number) -> Result<f64, ValueError> {
    if order.is_real() && order.re().fract() == 0.0 {
        Ok(order.re())
    } else {
        Err(ValueError::InvalidArgument(format!(
            "the first argument of {name} must be an integer"
        )))
    }
}

fn builtin_polygamma(args: &[Value]) -> Result<Value, ValueError> {
    let z = numbers("Psi", "1 or 2", args, 1..=2)?;
    let order = real_order("Psi", z[0])?;
    if !(0.0..=170.0).contains(&order) {
        return Err(ValueError::InvalidArgument(
            "the first argument of Psi must be an integer from 0 to 170".into(),
        ));
    }
    let value = if order == 0.0 {
        digamma_number(z[1])?
    } else {
        polygamma(order as u32, z[1].into())?.number()?
    };
    Ok(Value::Number(value))
}

fn builtin_is_prime(args: &[Value]) -> Result<Value, ValueError> {
    let x = real_number(one_arg("IsPrime", args)?)?;
    // Numbers above 2^53 have lost their last digits.
    if x.fract() != 0.0 || x.abs() > 9_007_199_254_740_992.0 {
        return Err(ValueError::InvalidArgument(
            "IsPrime needs an integer of at most 2^53".into(),
        ));
    }
    real_f64(f64::from(u8::from(x > 1.0 && is_prime(x as u64))))
}

/// `numer(x)` and `denom(x)`: a decimal number that stands for a fraction is
/// taken apart, any other number is a numerator over 1.
fn builtin_fraction_part(name: &str, args: &[Value]) -> Result<Value, ValueError> {
    let z = numbers(name, "1", args, 1..=1)?[0];
    let (numerator, denominator) = match z {
        Number::Real(x) => as_fraction(x).unwrap_or((x, 1.0)),
        Number::Complex(_) => {
            return Ok(Value::Number(if name == "numer" {
                z
            } else {
                Number::real(1.0)?
            }));
        }
    };
    real_f64(if name == "numer" {
        numerator
    } else {
        denominator
    })
}

fn builtin_hypergeom(args: &[Value]) -> Result<Value, ValueError> {
    let [upper, lower, x] = args else {
        return Err(wrong_arity("hypergeom", "3", args.len()));
    };
    let list = |value: &Value| -> Result<Vec<C>, ValueError> {
        let values = match value {
            Value::Vector(values) => values.iter().collect(),
            Value::Matrix(matrix) if matrix.cols == 1 || matrix.rows == 1 => {
                matrix.data.iter().collect()
            }
            other => vec![other],
        };
        (values.into_iter())
            .map(|value| Ok(dimensionless_number(value)?.into()))
            .collect()
    };
    let x = dimensionless_number(x)?;
    let value = hypergeometric(&list(upper)?, &list(lower)?, x.into())?;
    Ok(Value::Number(value.number()?))
}

fn unary_real_special(
    name: &str,
    args: &[Value],
    operation: fn(f64) -> Result<f64, ValueError>,
) -> Result<Value, ValueError> {
    let value = one_arg(name, args)?;
    let x = real_number(value)?;
    operation(x).and_then(real_f64)
}

fn unary_number_special(
    name: &str,
    args: &[Value],
    operation: fn(Number) -> Result<Number, ValueError>,
) -> Result<Value, ValueError> {
    let value = one_arg(name, args)?;
    let number = dimensionless_number(value)?;
    operation(number).map(Value::Number)
}

fn finite_f64(x: f64) -> Result<f64, ValueError> {
    if x.is_finite() {
        Ok(if x == 0.0 { 0.0 } else { x })
    } else {
        Err(ValueError::NonFiniteResult)
    }
}

// ---------------------------------------------------------------------------
// Error functions
// ---------------------------------------------------------------------------

fn erf_series(x: f64) -> f64 {
    // erf(x) = 2/sqrt(pi) * sum_{n>=0} (-1)^n x^(2n+1)/(n! (2n+1)).
    let x2 = x * x;
    let mut term = x;
    let mut sum = term;
    for n in 1..=500 {
        let nf = n as f64;
        term *= -(x2) * (2.0 * nf - 1.0) / (nf * (2.0 * nf + 1.0));
        sum += term;
        if term.abs() <= 1e-18 * sum.abs() && n > 2 {
            break;
        }
    }
    sum * 2.0 / PI.sqrt()
}

/// Continued fraction for the regularized upper incomplete gamma `Q(a, x)`.
fn gamma_q_cf_h(a: f64, x: f64) -> Result<f64, ValueError> {
    const FPMIN: f64 = 1e-300;
    let mut b = x + 1.0 - a;
    let mut c = 1.0 / FPMIN;
    let mut d = 1.0 / b;
    let mut h = d;
    for i in 1..=500 {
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
        if (del - 1.0).abs() < 1e-16 {
            break;
        }
    }
    finite_f64(h)
}

fn erfc_positive(x: f64) -> Result<f64, ValueError> {
    if x > 27.0 {
        return Ok(0.0);
    }
    let t = x * x;
    let h = gamma_q_cf_h(0.5, t)?;
    let ln_pref = -t + 0.5 * t.ln() - ln_gamma_pos_real(0.5)?;
    let value = ln_pref.exp() * h;
    finite_f64(value)
}

pub(crate) fn erf_real(x: f64) -> Result<f64, ValueError> {
    let ax = x.abs();
    let magnitude = if ax <= 2.0 {
        erf_series(ax)
    } else {
        1.0 - erfc_positive(ax)?
    };
    finite_f64(if x < 0.0 { -magnitude } else { magnitude })
}

pub(crate) fn erfc_real(x: f64) -> Result<f64, ValueError> {
    if x.abs() <= 2.0 {
        return finite_f64(1.0 - erf_series(x));
    }
    if x > 0.0 {
        erfc_positive(x)
    } else {
        finite_f64(2.0 - erfc_positive(-x)?)
    }
}

// ---------------------------------------------------------------------------
// Gamma, log-gamma, digamma
// ---------------------------------------------------------------------------

fn is_nonpositive_integer(x: f64) -> bool {
    x <= 0.0 && x.fract() == 0.0
}

fn lanczos_log_positive(x: f64) -> f64 {
    let z = x - 1.0;
    let t = z + LANCZOS_G + 0.5;
    let mut a = LANCZOS_COEFFS[0];
    for (i, coeff) in LANCZOS_COEFFS.iter().enumerate().skip(1) {
        a += coeff / (z + i as f64);
    }
    0.5 * (2.0 * PI).ln() + (z + 0.5) * t.ln() - t + a.ln()
}

pub(crate) fn ln_gamma_pos_real(x: f64) -> Result<f64, ValueError> {
    if x <= 0.0 || x.is_nan() {
        return Err(ValueError::InvalidArgument(
            "lnGamma requires a positive real argument".into(),
        ));
    }
    let value = if x < 0.5 {
        PI.ln() - (PI * x).sin().abs().ln() - ln_gamma_pos_real(1.0 - x)?
    } else {
        lanczos_log_positive(x)
    };
    finite_f64(value)
}

pub(crate) fn gamma_real(x: f64) -> Result<f64, ValueError> {
    if is_nonpositive_integer(x) {
        return Err(ValueError::InvalidArgument(
            "Gamma is undefined at non-positive integers".into(),
        ));
    }
    if x < 0.5 {
        let sin = (PI * x).sin();
        if sin == 0.0 {
            return Err(ValueError::InvalidArgument(
                "Gamma is undefined at non-positive integers".into(),
            ));
        }
        let g = gamma_real(1.0 - x)?;
        return finite_f64(PI / (sin * g));
    }
    let log_value = lanczos_log_positive(x);
    finite_f64(log_value.exp())
}

fn gamma_complex_lanczos(z: Number) -> Result<Number, ValueError> {
    let one = Number::real(1.0)?;
    let z1 = z.checked_sub(one)?;
    let mut a = Number::real(LANCZOS_COEFFS[0])?;
    for (i, coeff) in LANCZOS_COEFFS.iter().enumerate().skip(1) {
        let denom = z1.checked_add(Number::real(i as f64)?)?;
        let term = Number::real(*coeff)?.checked_div(denom)?;
        a = a.checked_add(term)?;
    }
    let t = z1.checked_add(Number::real(LANCZOS_G + 0.5)?)?;
    let exponent = z1.checked_add(Number::real(0.5)?)?;
    let power = t.checked_pow(exponent)?;
    let exp_neg_t = t.checked_neg()?.exp()?;
    let sqrt_two_pi = Number::real((2.0 * PI).sqrt())?;
    sqrt_two_pi
        .checked_mul(power)?
        .checked_mul(exp_neg_t)?
        .checked_mul(a)
}

pub(crate) fn gamma_number(z: Number) -> Result<Number, ValueError> {
    match z {
        Number::Real(x) => gamma_real(x).map(Number::Real),
        Number::Complex(_) => {
            if z.re() < 0.5 {
                let one = Number::real(1.0)?;
                let one_minus = one.checked_sub(z)?;
                let g = gamma_complex_lanczos(one_minus)?;
                let pi_z = Number::real(PI)?.checked_mul(z)?;
                let sin = pi_z.sin()?;
                let denom = sin.checked_mul(g)?;
                Number::real(PI)?.checked_div(denom)
            } else {
                gamma_complex_lanczos(z)
            }
        }
    }
}

fn ln_gamma_complex_positive(z: Number) -> Result<Number, ValueError> {
    let one = Number::real(1.0)?;
    let z1 = z.checked_sub(one)?;
    let mut a = Number::real(LANCZOS_COEFFS[0])?;
    for (i, coeff) in LANCZOS_COEFFS.iter().enumerate().skip(1) {
        let denom = z1.checked_add(Number::real(i as f64)?)?;
        let term = Number::real(*coeff)?.checked_div(denom)?;
        a = a.checked_add(term)?;
    }
    let t = z1.checked_add(Number::real(LANCZOS_G + 0.5)?)?;
    let exponent = z1.checked_add(Number::real(0.5)?)?;
    let half_ln_2pi = Number::real(0.5 * (2.0 * PI).ln())?;
    let log_term = exponent.checked_mul(t.ln()?)?;
    half_ln_2pi
        .checked_add(log_term)?
        .checked_sub(t)?
        .checked_add(a.ln()?)
}

pub(crate) fn ln_gamma_number(z: Number) -> Result<Number, ValueError> {
    match z {
        Number::Real(x) => {
            if x > 0.0 {
                ln_gamma_pos_real(x).map(Number::Real)
            } else if is_nonpositive_integer(x) {
                Err(ValueError::InvalidArgument(
                    "lnGamma is undefined at non-positive integers".into(),
                ))
            } else {
                gamma_number(z)?.ln()
            }
        }
        Number::Complex(_) => {
            if z.re() > 0.5 {
                ln_gamma_complex_positive(z)
            } else {
                gamma_number(z)?.ln()
            }
        }
    }
}

pub(crate) fn digamma_real(x: f64) -> Result<f64, ValueError> {
    if x <= 0.0 {
        if x.fract() == 0.0 {
            return Err(ValueError::InvalidArgument(
                "Psi is undefined at non-positive integers".into(),
            ));
        }
        let sin = (PI * x).sin();
        if sin == 0.0 {
            return Err(ValueError::InvalidArgument(
                "Psi is undefined at non-positive integers".into(),
            ));
        }
        let cot = (PI * x).cos() / sin;
        return digamma_real(1.0 - x).map(|v| v - PI * cot);
    }
    let mut y = x;
    let mut result = 0.0;
    while y < 8.0 {
        result -= 1.0 / y;
        y += 1.0;
    }
    let inv = 1.0 / y;
    let inv2 = inv * inv;
    let correction = inv2
        * (1.0 / 12.0
            - inv2
                * (1.0 / 120.0
                    - inv2
                        * (1.0 / 252.0
                            - inv2
                                * (1.0 / 240.0
                                    - inv2 * (1.0 / 132.0 - inv2 * (691.0 / 32760.0))))));
    result += y.ln() - 0.5 * inv - correction;
    finite_f64(result)
}

fn number_mul_real(value: Number, x: f64) -> Result<Number, ValueError> {
    value.checked_mul(Number::real(x)?)
}

fn digamma_complex_start(z: Number, depth: usize) -> Result<Number, ValueError> {
    if z.re() < 0.5 && depth < 8 {
        let pi_z = Number::real(PI)?.checked_mul(z)?;
        let sin = pi_z.sin()?;
        if sin.is_zero() {
            return Err(ValueError::InvalidArgument(
                "Psi is undefined at non-positive integers".into(),
            ));
        }
        let cos = pi_z.cos()?;
        let cot = cos.checked_div(sin)?;
        let one_minus = Number::real(1.0)?.checked_sub(z)?;
        let inner = digamma_complex_start(one_minus, depth + 1)?;
        return inner.checked_sub(Number::real(PI)?.checked_mul(cot)?);
    }
    let mut current = z;
    let mut result = Number::real(0.0)?;
    while current.magnitude()? < 8.0 {
        result = result.checked_sub(Number::real(1.0)?.checked_div(current)?)?;
        current = current.checked_add(Number::real(1.0)?)?;
    }
    let inv = Number::real(1.0)?.checked_div(current)?;
    let inv2 = inv.checked_mul(inv)?;
    let inv4 = inv2.checked_mul(inv2)?;
    let inv6 = inv4.checked_mul(inv2)?;
    let inv8 = inv6.checked_mul(inv2)?;
    let inv10 = inv8.checked_mul(inv2)?;
    let inv12 = inv10.checked_mul(inv2)?;
    let corr = inv2
        .checked_mul(Number::real(1.0 / 12.0)?)?
        .checked_sub(inv4.checked_mul(Number::real(1.0 / 120.0)?)?)?
        .checked_add(inv6.checked_mul(Number::real(1.0 / 252.0)?)?)?
        .checked_sub(inv8.checked_mul(Number::real(1.0 / 240.0)?)?)?
        .checked_add(inv10.checked_mul(Number::real(1.0 / 132.0)?)?)?
        .checked_sub(inv12.checked_mul(Number::real(691.0 / 32760.0)?)?)?;
    let half_inv = number_mul_real(inv, 0.5)?;
    let value = current.ln()?.checked_sub(half_inv)?.checked_sub(corr)?;
    result.checked_add(value)
}

pub(crate) fn digamma_number(z: Number) -> Result<Number, ValueError> {
    match z {
        Number::Real(x) => digamma_real(x).map(Number::Real),
        Number::Complex(_) => digamma_complex_start(z, 0),
    }
}

// ---------------------------------------------------------------------------
// Incomplete gamma and beta
// ---------------------------------------------------------------------------

pub(crate) fn regularized_beta(a: f64, b: f64, x: f64) -> Result<f64, ValueError> {
    if a <= 0.0 || b <= 0.0 || a.is_nan() || b.is_nan() {
        return Err(ValueError::InvalidArgument(
            "beta parameters must be positive".into(),
        ));
    }
    if !(0.0..=1.0).contains(&x) {
        return Err(ValueError::InvalidArgument(
            "beta limit must be between 0 and 1".into(),
        ));
    }
    if x == 0.0 {
        return Ok(0.0);
    }
    if x == 1.0 {
        return Ok(1.0);
    }
    let ln_bt = ln_gamma_pos_real(a + b)? - ln_gamma_pos_real(a)? - ln_gamma_pos_real(b)?
        + a * x.ln()
        + b * (1.0 - x).ln();
    let bt = ln_bt.exp();
    let value = if x < (a + 1.0) / (a + b + 2.0) {
        bt * beta_cf(a, b, x)? / a
    } else {
        1.0 - bt * beta_cf(b, a, 1.0 - x)? / b
    };
    finite_f64(value)
}

fn beta_cf(a: f64, b: f64, x: f64) -> Result<f64, ValueError> {
    const FPMIN: f64 = 1e-300;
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
    for m in 1..=1000 {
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
        if (del - 1.0).abs() < 1e-16 {
            break;
        }
    }
    finite_f64(h)
}

pub(crate) fn regularized_gamma_p(a: f64, x: f64) -> Result<f64, ValueError> {
    if a <= 0.0 || a.is_nan() {
        return Err(ValueError::InvalidArgument(
            "gamma parameter must be positive".into(),
        ));
    }
    if x < 0.0 {
        return Err(ValueError::InvalidArgument(
            "gamma limit must be non-negative".into(),
        ));
    }
    if x == 0.0 {
        return Ok(0.0);
    }
    if x < a + 1.0 {
        let mut ap = a;
        let mut sum = 1.0 / a;
        let mut del = sum;
        for _ in 1..=1000 {
            ap += 1.0;
            del *= x / ap;
            sum += del;
            if del.abs() < sum.abs() * 1e-16 {
                break;
            }
        }
        let ln_pref = -x + a * x.ln() - ln_gamma_pos_real(a)?;
        finite_f64(ln_pref.exp() * sum)
    } else {
        let h = gamma_q_cf_h(a, x)?;
        let ln_pref = -x + a * x.ln() - ln_gamma_pos_real(a)?;
        let q = ln_pref.exp() * h;
        finite_f64(1.0 - q)
    }
}

pub(crate) fn gamma_upper_incomplete(a: f64, x: f64) -> Result<f64, ValueError> {
    if a <= 0.0 || a.is_nan() {
        return Err(ValueError::InvalidArgument(
            "Gamma parameter must be positive".into(),
        ));
    }
    if x < 0.0 {
        return Err(ValueError::InvalidArgument(
            "Gamma limit must be non-negative".into(),
        ));
    }
    if x == 0.0 {
        return gamma_real(a);
    }
    if x < a + 1.0 {
        let mut ap = a;
        let mut sum = 1.0 / a;
        let mut del = sum;
        for _ in 1..=1000 {
            ap += 1.0;
            del *= x / ap;
            sum += del;
            if del.abs() < sum.abs() * 1e-16 {
                break;
            }
        }
        let lower = (-x + a * x.ln()).exp() * sum;
        let gamma = gamma_real(a)?;
        finite_f64(gamma - lower)
    } else {
        let h = gamma_q_cf_h(a, x)?;
        let value = (-x + a * x.ln()).exp() * h;
        finite_f64(value)
    }
}

// ---------------------------------------------------------------------------
// Dispatchers for gamma family
// ---------------------------------------------------------------------------

fn builtin_gamma(args: &[Value]) -> Result<Value, ValueError> {
    match args {
        [value] => {
            let number = dimensionless_number(value)?;
            gamma_number(number).map(Value::Number)
        }
        [a, x] => {
            let a = real_number(a)?;
            let x = real_number(x)?;
            gamma_upper_incomplete(a, x).and_then(real_f64)
        }
        _ => Err(wrong_arity("Gamma", "1 or 2", args.len())),
    }
}

fn builtin_ibeta(args: &[Value]) -> Result<Value, ValueError> {
    let (limit, a, b) = three_args("ibeta", args)?;
    let limit = real_number(limit)?;
    let a = real_number(a)?;
    let b = real_number(b)?;
    regularized_beta(a, b, limit).and_then(real_f64)
}

fn builtin_igamma(args: &[Value]) -> Result<Value, ValueError> {
    let (a, x) = two_args("igamma", args)?;
    let a = real_number(a)?;
    let x = real_number(x)?;
    regularized_gamma_p(a, x).and_then(real_f64)
}

// ---------------------------------------------------------------------------
// Classical orthogonal polynomials
// ---------------------------------------------------------------------------

fn degree_from_arg(name: &str, value: &Value) -> Result<i64, ValueError> {
    let n = nonnegative_integer(value)?;
    if n > MAX_POLY_DEGREE {
        return Err(ValueError::InvalidArgument(format!(
            "{name} degree exceeds supported limit"
        )));
    }
    Ok(n)
}

fn builtin_classical_poly(
    name: &str,
    args: &[Value],
    polynomial: fn(i64, Number) -> Result<Number, ValueError>,
) -> Result<Value, ValueError> {
    let (n_arg, x_arg) = two_args(name, args)?;
    let n = degree_from_arg(name, n_arg)?;
    let x = dimensionless_number(x_arg)?;
    polynomial(n, x).map(Value::Number)
}

fn builtin_jacobi(args: &[Value]) -> Result<Value, ValueError> {
    match args {
        [n_arg, a_arg, b_arg, x_arg] => {
            let n = degree_from_arg("Jac", n_arg)?;
            let a = real_number(a_arg)?;
            let b = real_number(b_arg)?;
            if a <= -1.0 || b <= -1.0 || a.is_nan() || b.is_nan() {
                return Err(ValueError::InvalidArgument(
                    "Jacobi parameters must be greater than -1".into(),
                ));
            }
            let x = dimensionless_number(x_arg)?;
            jacobi(n, a, b, x).map(Value::Number)
        }
        _ => Err(wrong_arity("Jac", "4", args.len())),
    }
}

fn legendre(n: i64, x: Number) -> Result<Number, ValueError> {
    if n == 0 {
        return Number::real(1.0);
    }
    if n == 1 {
        return Ok(x);
    }
    let mut p0 = Number::real(1.0)?;
    let mut p1 = x;
    for k in 2..=n {
        let kf = k as f64;
        let first = number_mul_real(x.checked_mul(p1)?, (2.0 * kf - 1.0) / kf)?;
        let second = number_mul_real(p0, (kf - 1.0) / kf)?;
        let pk = first.checked_sub(second)?;
        p0 = p1;
        p1 = pk;
    }
    Ok(p1)
}

fn chebyshev_t(n: i64, x: Number) -> Result<Number, ValueError> {
    if n == 0 {
        return Number::real(1.0);
    }
    if n == 1 {
        return Ok(x);
    }
    let two_x = number_mul_real(x, 2.0)?;
    let mut p0 = Number::real(1.0)?;
    let mut p1 = x;
    for _ in 2..=n {
        let pk = two_x.checked_mul(p1)?.checked_sub(p0)?;
        p0 = p1;
        p1 = pk;
    }
    Ok(p1)
}

fn chebyshev_u(n: i64, x: Number) -> Result<Number, ValueError> {
    if n == 0 {
        return Number::real(1.0);
    }
    if n == 1 {
        return number_mul_real(x, 2.0);
    }
    let two_x = number_mul_real(x, 2.0)?;
    let mut p0 = Number::real(1.0)?;
    let mut p1 = two_x;
    for _ in 2..=n {
        let pk = two_x.checked_mul(p1)?.checked_sub(p0)?;
        p0 = p1;
        p1 = pk;
    }
    Ok(p1)
}

fn hermite(n: i64, x: Number) -> Result<Number, ValueError> {
    if n == 0 {
        return Number::real(1.0);
    }
    if n == 1 {
        return number_mul_real(x, 2.0);
    }
    let two_x = number_mul_real(x, 2.0)?;
    let mut p0 = Number::real(1.0)?;
    let mut p1 = two_x;
    for k in 2..=n {
        let kf = k as f64;
        let first = two_x.checked_mul(p1)?;
        let second = number_mul_real(p0, 2.0 * (kf - 1.0))?;
        let pk = first.checked_sub(second)?;
        p0 = p1;
        p1 = pk;
    }
    Ok(p1)
}

fn laguerre(n: i64, x: Number) -> Result<Number, ValueError> {
    if n == 0 {
        return Number::real(1.0);
    }
    if n == 1 {
        return Number::real(1.0)?.checked_sub(x);
    }
    let mut p0 = Number::real(1.0)?;
    let mut p1 = Number::real(1.0)?.checked_sub(x)?;
    for k in 2..=n {
        let kf = k as f64;
        let coeff = Number::real(2.0 * kf - 1.0)?.checked_sub(x)?;
        let first = coeff.checked_mul(p1)?.checked_div(Number::real(kf)?)?;
        let second = number_mul_real(p0, (kf - 1.0) / kf)?;
        let pk = first.checked_sub(second)?;
        p0 = p1;
        p1 = pk;
    }
    Ok(p1)
}

fn jacobi(n: i64, a: f64, b: f64, x: Number) -> Result<Number, ValueError> {
    if n == 0 {
        return Number::real(1.0);
    }
    let p1 = number_mul_real(
        Number::real(a - b)?.checked_add(number_mul_real(x, a + b + 2.0)?)?,
        0.5,
    )?;
    if n == 1 {
        return Ok(p1);
    }
    let mut p_nm2 = Number::real(1.0)?;
    let mut p_nm1 = p1;
    for k in 2..=n {
        let nf = k as f64;
        let alpha_plus_beta = a + b;
        let two_n_ab = 2.0 * nf + alpha_plus_beta;
        let denom = 2.0 * nf * (nf + alpha_plus_beta) * (2.0 * nf + alpha_plus_beta - 2.0);
        if denom == 0.0 {
            return Err(ValueError::InvalidArgument(
                "Jacobi recurrence is singular".into(),
            ));
        }
        let prefactor = two_n_ab - 1.0;
        let coefficient = number_mul_real(x, two_n_ab * (two_n_ab - 2.0))?
            .checked_add(Number::real(a * a - b * b)?)?;
        let term1 = Number::real(prefactor)?
            .checked_mul(coefficient)?
            .checked_mul(p_nm1)?;
        let term2_coeff = 2.0 * (nf + a - 1.0) * (nf + b - 1.0) * two_n_ab;
        let term2 = number_mul_real(p_nm2, term2_coeff)?;
        let pk = term1
            .checked_sub(term2)?
            .checked_div(Number::real(denom)?)?;
        p_nm2 = p_nm1;
        p_nm1 = pk;
    }
    Ok(p_nm1)
}
