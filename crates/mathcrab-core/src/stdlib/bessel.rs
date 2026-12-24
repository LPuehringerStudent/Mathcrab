//! Bessel, modified Bessel, spherical Bessel, and Airy functions.

use std::f64::consts::PI;

use crate::error::ValueError;
use crate::numeric::Number;
use crate::value::Value;

use super::bessel_complex::{Kind, airy, bessel, kelvin, spherical};
use super::complex::C;
use super::dd::Dd;
use super::special::gamma_real;
use super::util::{dimensionless_number, one_arg, real_f64, real_number, two_args};

const LN2: Dd = Dd {
    hi: std::f64::consts::LN_2,
    lo: 2.319_046_813_846_299_6e-17,
};
const EULER_GAMMA_DD: Dd = Dd {
    hi: std::f64::consts::EULER_GAMMA,
    lo: -4.942_915_152_430_645e-18,
};

const AI0: Dd = Dd {
    hi: 0.355_028_053_887_817_2,
    lo: 2.052_336_324_362_12e-17,
};
const AIP0: Dd = Dd {
    hi: -0.258_819_403_792_806_8,
    lo: 2.522_243_111_610_832e-17,
};
const BI0: Dd = Dd {
    hi: 0.614_926_627_446_000_7,
    lo: 5.089_920_779_489_15e-17,
};
const BIP0: Dd = Dd {
    hi: 0.448_288_357_353_826_4,
    lo: -2.536_323_777_441_730_5e-17,
};

#[inline(never)]
pub(crate) fn dispatch(name: &str, args: &[Value]) -> Option<Result<Value, ValueError>> {
    if let Some(result) = dispatch_extended(name, args) {
        return Some(result);
    }
    Some(match name {
        "j0" => unary_bessel("J0", args, (Kind::J, 0.0), j0_real),
        "j1" => unary_bessel("J1", args, (Kind::J, 1.0), |x| j_int(1, x)),
        "y0" => unary_bessel("Y0", args, (Kind::Y, 0.0), |x| y_int(0, x)),
        "y1" => unary_bessel("Y1", args, (Kind::Y, 1.0), |x| y_int(1, x)),
        "i0" => unary_bessel("I0", args, (Kind::I, 0.0), |x| i_int(0, x)),
        "i1" => unary_bessel("I1", args, (Kind::I, 1.0), |x| i_int(1, x)),
        "k0" => unary_bessel("K0", args, (Kind::K, 0.0), |x| k_int(0, x)),
        "k1" => unary_bessel("K1", args, (Kind::K, 1.0), |x| k_int(1, x)),
        "jn" => order_bessel("Jn", args, |m, z| bessel(Kind::J, m, z, false), j_order),
        "yn" => order_bessel("Yn", args, |m, z| bessel(Kind::Y, m, z, false), y_order),
        "in" => order_bessel("In", args, |m, z| bessel(Kind::I, m, z, false), i_order),
        "kn" => order_bessel("Kn", args, |m, z| bessel(Kind::K, m, z, false), k_order),
        "js" => order_bessel("js", args, |m, z| spherical(Kind::J, m, z), spherical_j),
        "ys" => order_bessel("ys", args, |m, z| spherical(Kind::Y, m, z), spherical_y),
        "ai" => unary_airy("Ai", args, AiryKind::Ai),
        "bi" => unary_airy("Bi", args, AiryKind::Bi),
        "dai" => unary_airy("DAi", args, AiryKind::DAi),
        "dbi" => unary_airy("DBi", args, AiryKind::DBi),
        _ => return None,
    })
}

/// Hankel and Kelvin functions and the scaled versions, `J0.sc` and so on.
fn dispatch_extended(name: &str, args: &[Value]) -> Option<Result<Value, ValueError>> {
    let (base, scaled) = match name.strip_suffix(".sc") {
        Some(base) => (base, true),
        None => (name, false),
    };
    let mut letters = base.chars();
    let first = letters.next()?;
    let family = match first {
        'j' => Kind::J,
        'y' => Kind::Y,
        'i' => Kind::I,
        'k' => Kind::K,
        _ => Kind::H1,
    };
    let named = || match base.strip_prefix("da").or(base.strip_prefix("db")) {
        Some(_) => format!("D{}i{}", base[1..2].to_uppercase(), &name[3..]),
        None => format!("{}{}", first.to_uppercase(), &name[1..]),
    };
    Some(match (base, scaled) {
        ("j0" | "y0" | "i0" | "k0" | "j1" | "y1" | "i1" | "k1", true) => {
            let order = if base.ends_with('1') { 1.0 } else { 0.0 };
            one_complex(&named(), args, |z| bessel(family, order, z, true))
        }
        ("jn" | "yn" | "in" | "kn", true) => {
            with_order(&named(), args, |m, z| bessel(family, m, z, true))
        }
        ("h1", _) => with_order(&named(), args, |m, z| bessel(Kind::H1, m, z, scaled)),
        ("h2", _) => with_order(&named(), args, |m, z| bessel(Kind::H2, m, z, scaled)),
        ("ai" | "bi" | "dai" | "dbi", true) => {
            let (second, derivative) = (base.contains('b'), base.len() == 3);
            one_complex(&named(), args, |z| airy(second, derivative, z, true))
        }
        ("ber" | "bei", false) => kelvin_part(name, args),
        _ => return None,
    })
}

fn one_complex(
    name: &str,
    args: &[Value],
    operation: impl Fn(C) -> Result<C, ValueError>,
) -> Result<Value, ValueError> {
    let z = dimensionless_number(one_arg(name, args)?)?;
    Ok(Value::Number(operation(z.into())?.number()?))
}

fn with_order(
    name: &str,
    args: &[Value],
    operation: impl Fn(f64, C) -> Result<C, ValueError>,
) -> Result<Value, ValueError> {
    let (order, z) = two_args(name, args)?;
    let (order, z) = (real_number(order)?, dimensionless_number(z)?);
    Ok(Value::Number(operation(order, z.into())?.number()?))
}

fn kelvin_part(name: &str, args: &[Value]) -> Result<Value, ValueError> {
    let (order, x) = two_args(name, args)?;
    let (order, x) = (real_number(order)?, real_number(x)?);
    if order < 0.0 || order.fract() != 0.0 || order > 100_000.0 {
        return Err(ValueError::InvalidArgument(format!(
            "the order of {name} must be a non-negative integer"
        )));
    }
    let value = kelvin(order as u32, x)?;
    real_f64(if name == "ber" { value.re } else { value.im })
}

/// Bessel function of the first kind and order zero.
pub(crate) fn j0_real(x: f64) -> Result<f64, ValueError> {
    j_int(0, x)
}

/// A function of real numbers above zero, and of all others by way of the
/// complex functions.
fn unary_bessel(
    name: &str,
    args: &[Value],
    (kind, order): (Kind, f64),
    operation: fn(f64) -> Result<f64, ValueError>,
) -> Result<Value, ValueError> {
    let z = dimensionless_number(one_arg(name, args)?)?;
    if let Number::Real(x) = z
        && let Ok(value) = operation(x)
    {
        return real_f64(value);
    }
    Ok(Value::Number(
        bessel(kind, order, z.into(), false)?.number()?,
    ))
}

fn order_bessel(
    name: &str,
    args: &[Value],
    complex: fn(f64, C) -> Result<C, ValueError>,
    operation: fn(f64, f64) -> Result<f64, ValueError>,
) -> Result<Value, ValueError> {
    let (order_arg, z_arg) = two_args(name, args)?;
    let order = real_number(order_arg)?;
    let z = dimensionless_number(z_arg)?;
    if let Number::Real(x) = z
        && let Ok(value) = operation(order, x)
    {
        return real_f64(value);
    }
    Ok(Value::Number(complex(order, z.into())?.number()?))
}

fn require_finite_f64(x: f64) -> Result<f64, ValueError> {
    if x.is_finite() {
        Ok(if x == 0.0 { 0.0 } else { x })
    } else {
        Err(ValueError::NonFiniteResult)
    }
}

// ---------------------------------------------------------------------------
// Double-double natural log for positive binary64 inputs
// ---------------------------------------------------------------------------

fn dd_ln_positive(x: f64) -> Dd {
    debug_assert!(x > 0.0);
    let bits = x.to_bits();
    let raw_exp = ((bits >> 52) & 0x7ff) as i32;
    let (exp, mantissa_bits) = if raw_exp == 0 {
        // Normalise subnormal input by scaling by 2^64 first.
        let scaled = x * 18_446_744_073_709_551_616.0;
        let bits = scaled.to_bits();
        let e = ((bits >> 52) & 0x7ff) as i32 - 1023 - 64;
        let m = (bits & ((1u64 << 52) - 1)) | (1023u64 << 52);
        (e, m)
    } else {
        let e = raw_exp - 1023;
        let m = (bits & ((1u64 << 52) - 1)) | (1023u64 << 52);
        (e, m)
    };
    let m = f64::from_bits(mantissa_bits);
    let md = Dd::new(m);
    let one = Dd::new(1.0);
    let t = md.sub(one).div(md.add(one));
    let t2 = t.mul(t);
    let mut term = t;
    let mut sum = t;
    for k in 1..=64 {
        term = term.mul(t2);
        let add = term.div_f64((2 * k + 1) as f64);
        sum = sum.add(add);
        if add.hi.abs() <= 1e-34 * sum.hi.abs().max(1e-300) {
            break;
        }
    }
    let ln_m = sum.mul_f64(2.0);
    ln_m.add(LN2.mul_f64(exp as f64))
}

// ---------------------------------------------------------------------------
// Bessel J and Y
// ---------------------------------------------------------------------------

fn j_series_int(n: u32, x: f64) -> Result<f64, ValueError> {
    if x == 0.0 {
        return Ok(if n == 0 { 1.0 } else { 0.0 });
    }
    let ax = x.abs();
    let dx = Dd::new(ax);
    let half = dx.div_f64(2.0);
    let x2_4 = half.mul(half);
    let mut term = Dd::new(1.0);
    for i in 1..=n {
        term = term.mul(half).div_f64(i as f64);
        if term.is_zero() && i > 8 {
            return Ok(0.0);
        }
    }
    let mut sum = term;
    let mut max_abs = sum.hi.abs().max(1e-300);
    for k in 1..=2000 {
        let kf = k as f64;
        term = term.mul(x2_4).div_f64(kf * (nf_u32(n) + kf)).neg();
        sum = sum.add(term);
        max_abs = max_abs.max(sum.hi.abs());
        if term.hi.abs() <= 1e-33 * max_abs && k > 2 {
            break;
        }
    }
    let mut value = sum.to_f64();
    if x < 0.0 && n % 2 == 1 {
        value = -value;
    }
    require_finite_f64(value)
}

fn nf_u32(n: u32) -> f64 {
    n as f64
}

fn j0_j1_y0_y1_series(x: f64) -> Result<(f64, f64, f64, f64), ValueError> {
    let dx = Dd::new(x);
    let half = dx.div_f64(2.0);
    let x2_4 = half.mul(half);

    let mut t = Dd::new(1.0); // (-1)^k (x^2/4)^k / (k!)^2
    let mut j0 = t;
    let mut harmonic = Dd::new(0.0);
    let mut s0 = Dd::new(0.0);

    let two_gamma = EULER_GAMMA_DD.mul_f64(2.0);
    let mut u = half; // (-1)^k (x/2)^(2k+1) / (k! (k+1)!)
    let mut j1 = u;
    let mut s1 = u.mul(Dd::new(1.0).sub(two_gamma));

    let mut max_abs = 1.0_f64;
    for k in 1..=500 {
        let kf = k as f64;
        t = t.mul(x2_4).div_f64(kf * kf).neg();
        harmonic = harmonic.add(Dd::new(1.0).div_f64(kf));
        j0 = j0.add(t);
        s0 = s0.add(harmonic.mul(t));

        u = u.mul(x2_4).div_f64(kf * (kf + 1.0)).neg();
        j1 = j1.add(u);
        let coeff = harmonic
            .mul_f64(2.0)
            .add(Dd::new(1.0).div_f64(kf + 1.0))
            .sub(two_gamma);
        s1 = s1.add(u.mul(coeff));

        max_abs = max_abs.max(j0.hi.abs()).max(j1.hi.abs());
        if t.hi.abs() <= 1e-34 * max_abs && u.hi.abs() <= 1e-34 * max_abs && k > 2 {
            break;
        }
    }

    let ln_half = dd_ln_positive(x).sub(LN2);
    let y0 = Dd::new(2.0 / PI).mul(ln_half.add(EULER_GAMMA_DD).mul(j0).sub(s0));
    let y1 = Dd::new(2.0 / PI)
        .mul(ln_half.mul(j1))
        .sub(Dd::new(2.0 / PI).div_f64(x))
        .sub(Dd::new(1.0 / PI).mul(s1));
    Ok((
        require_finite_f64(j0.to_f64())?,
        require_finite_f64(j1.to_f64())?,
        require_finite_f64(y0.to_f64())?,
        require_finite_f64(y1.to_f64())?,
    ))
}

/// `J_order(x)` for order 0 or 1 and small positive `x`.
///
/// Sums the same series as [`j0_j1_y0_y1_series`] with the same stopping rule,
/// but tracks the other order only in plain precision and skips `Y` entirely.
fn j01_series(order: u32, x: f64) -> Result<f64, ValueError> {
    let half = Dd::new(x).div_f64(2.0);
    let x2_4 = half.mul(half);
    let first = f64::from(order);
    let (mut term, other_first) = if order == 0 {
        (Dd::new(1.0), half.hi)
    } else {
        (half, 1.0)
    };
    let mut other = other_first;
    let mut sum = term;
    let mut other_sum = other;
    let mut max_abs = 1.0_f64;
    for k in 1..=500 {
        let kf = f64::from(k);
        term = term.mul(x2_4).div_f64(kf * (kf + first)).neg();
        sum = sum.add(term);
        other *= -x2_4.hi / (kf * (kf + 1.0 - first));
        other_sum += other;
        max_abs = max_abs.max(sum.hi.abs()).max(other_sum.abs());
        let limit = 1e-34 * max_abs;
        if term.hi.abs() <= limit && other.abs() <= limit && k > 2 {
            break;
        }
    }
    require_finite_f64(sum.to_f64())
}

fn jy_asymptotic(nu: f64, x: f64) -> Result<(f64, f64), ValueError> {
    if x <= 0.0 || x.is_nan() {
        return Err(ValueError::InvalidArgument(
            "Bessel asymptotic requires positive argument".into(),
        ));
    }
    let mu = 4.0 * nu * nu;
    let omega = x - 0.5 * PI * nu - 0.25 * PI;
    let mut p = 1.0;
    let mut q = 0.0;
    let mut term = 1.0;
    let mut prev_abs = 1.0_f64;
    for k in 1..=500 {
        let kf = k as f64;
        let new_term = term * (mu - (2.0 * kf - 1.0) * (2.0 * kf - 1.0)) / (8.0 * kf * x);
        if k > 2 && new_term.abs() > prev_abs {
            break;
        }
        term = new_term;
        if !term.is_finite() {
            break;
        }
        if k % 2 == 0 {
            let sign = if (k / 2) % 2 == 0 { 1.0 } else { -1.0 };
            p += sign * term;
        } else {
            let sign = if ((k - 1) / 2) % 2 == 0 { 1.0 } else { -1.0 };
            q += sign * term;
        }
        prev_abs = term.abs();
        if term.abs() <= 1e-18 {
            break;
        }
    }
    let amplitude = (2.0 / (PI * x)).sqrt();
    let j = amplitude * (omega.cos() * p - omega.sin() * q);
    let y = amplitude * (omega.sin() * p + omega.cos() * q);
    Ok((require_finite_f64(j)?, require_finite_f64(y)?))
}

fn j_nu_series(nu: f64, x: f64) -> Result<f64, ValueError> {
    if x == 0.0 {
        if nu == 0.0 {
            return Ok(1.0);
        }
        if nu > 0.0 {
            return Ok(0.0);
        }
        return Err(ValueError::InvalidArgument(
            "Jnu(0) is undefined for negative non-integer order".into(),
        ));
    }
    let half = x * 0.5;
    let gamma = gamma_real(nu + 1.0)?;
    if gamma == 0.0 || !gamma.is_finite() {
        return Err(ValueError::InvalidArgument("invalid Bessel order".into()));
    }
    let term0 = half.powf(nu) / gamma;
    // The alternating J_nu series cancels many digits for moderate x and
    // non-integer orders; keep the recurrence in double-double precision.
    let x2_4 = Dd::new(half).mul(Dd::new(half));
    let nu_dd = Dd::new(nu);
    let mut term = Dd::new(term0);
    let mut sum = term;
    let mut max_abs = term.hi.abs().max(1e-300);
    for k in 1..=4000 {
        let kf = k as f64;
        let kd = Dd::new(kf);
        let denom = kd.mul(kd.add(nu_dd));
        term = term.mul(x2_4).div(denom).neg();
        sum = sum.add(term);
        max_abs = max_abs.max(sum.hi.abs());
        if term.hi.abs() <= 1e-33 * max_abs && k > 2 {
            break;
        }
    }
    require_finite_f64(sum.to_f64())
}

fn j_nu_real(nu: f64, x: f64) -> Result<f64, ValueError> {
    if let Some(n) = integer_order(nu) {
        let n_abs = n.unsigned_abs() as u32;
        if n < 0 && n_abs % 2 == 1 {
            return j_int(n_abs, x).map(|v| -v);
        }
        return j_int(n_abs, x);
    }
    if x < 0.0 {
        return Err(ValueError::InvalidArgument(
            "complex Bessel result for negative argument".into(),
        ));
    }
    if x <= 15.0 {
        j_nu_series(nu, x)
    } else {
        jy_asymptotic(nu, x).map(|(j, _)| j)
    }
}

fn j0_j1_y0_y1(x: f64) -> Result<(f64, f64, f64, f64), ValueError> {
    let ax = x.abs();
    let (j0_abs, j1_abs, y0_abs, y1_abs) = if ax == 0.0 {
        return Err(ValueError::InvalidArgument(
            "Y Bessel functions are undefined at 0".into(),
        ));
    } else if ax <= 15.0 {
        j0_j1_y0_y1_series(ax)?
    } else {
        let (j0, y0) = jy_asymptotic(0.0, ax)?;
        let (j1, y1) = jy_asymptotic(1.0, ax)?;
        (j0, j1, y0, y1)
    };
    let (j0, j1, y0, y1) = if x < 0.0 {
        (j0_abs, -j1_abs, y0_abs, -y1_abs)
    } else {
        (j0_abs, j1_abs, y0_abs, y1_abs)
    };
    Ok((j0, j1, y0, y1))
}

fn j_int(x_sign_abs: u32, x: f64) -> Result<f64, ValueError> {
    let n = x_sign_abs;
    if x == 0.0 {
        return Ok(if n == 0 { 1.0 } else { 0.0 });
    }
    let sign = if x < 0.0 && n % 2 == 1 { -1.0 } else { 1.0 };
    let ax = x.abs();
    if n <= 1 {
        let value = if ax <= 15.0 {
            j01_series(n, ax)?
        } else {
            jy_asymptotic(f64::from(n), ax)?.0
        };
        return Ok(sign * value);
    }
    if ax <= 30.0 {
        return j_series_int(n, ax).map(|v| sign * v);
    }
    if (n as f64) <= ax && n <= 10_000 {
        let (j0, j1, _, _) = j0_j1_y0_y1(ax)?;
        let mut prev = j0;
        let mut curr = j1;
        for k in 1..n {
            let kf = k as f64;
            let next = (2.0 * kf / ax) * curr - prev;
            prev = curr;
            curr = next;
        }
        return require_finite_f64(sign * curr);
    }
    // Miller downward recurrence for orders larger than the argument.
    let extra = 20 + 2 * ((n as f64).sqrt() as u32);
    let nitems = n.saturating_add(extra);
    let (j0, _, _, _) = j0_j1_y0_y1(ax)?;
    let mut next = 0.0; // f_{k+1}
    let mut curr = 1e-30; // f_k
    let mut result = 0.0;
    let mut f0 = 0.0;
    for k in (1..=nitems).rev() {
        let kf = k as f64;
        let prev = (2.0 * kf / ax) * curr - next;
        if k - 1 == n {
            result = prev;
        }
        if k - 1 == 0 {
            f0 = prev;
        }
        next = curr;
        curr = prev;
        if !curr.is_finite() || curr.abs() > 1e200 {
            let scale = 1e-200;
            curr *= scale;
            next *= scale;
            result *= scale;
            f0 *= scale;
        }
    }
    if f0 == 0.0 || result == 0.0 || !result.is_finite() || !f0.is_finite() {
        return j_series_int(n, ax).map(|v| sign * v);
    }
    require_finite_f64(sign * result * (j0 / f0))
}

fn y_int(n: u32, x: f64) -> Result<f64, ValueError> {
    if x == 0.0 {
        return Err(ValueError::InvalidArgument(
            "Y Bessel functions are undefined at 0".into(),
        ));
    }
    let sign = if x < 0.0 && n % 2 == 1 { -1.0 } else { 1.0 };
    let ax = x.abs();
    let (_, _, y0, y1) = j0_j1_y0_y1(ax)?;
    if n == 0 {
        return Ok(sign * y0);
    }
    if n == 1 {
        return Ok(sign * y1);
    }
    let mut prev = y0;
    let mut curr = y1;
    for k in 1..n {
        let kf = k as f64;
        let next = (2.0 * kf / ax) * curr - prev;
        prev = curr;
        curr = next;
    }
    require_finite_f64(sign * curr)
}

fn j_order(nu: f64, x: f64) -> Result<f64, ValueError> {
    j_nu_real(nu, x)
}

fn y_order(nu: f64, x: f64) -> Result<f64, ValueError> {
    if let Some(n) = integer_order(nu) {
        if n < 0 {
            let n_abs = n.unsigned_abs() as u32;
            let sign = if n_abs % 2 == 1 { -1.0 } else { 1.0 };
            return y_int(n_abs, x).map(|v| sign * v);
        }
        return y_int(n as u32, x);
    }
    if x <= 0.0 {
        return Err(ValueError::InvalidArgument(
            "Y Bessel function requires positive argument".into(),
        ));
    }
    let sin = (PI * nu).sin();
    if sin.abs() < 1e-14 {
        return Err(ValueError::InvalidArgument(
            "Y Bessel order is too close to an integer".into(),
        ));
    }
    let cos = (PI * nu).cos();
    let j_pos = j_nu_real(nu, x)?;
    let j_neg = j_nu_real(-nu, x)?;
    require_finite_f64((j_pos * cos - j_neg) / sin)
}

// ---------------------------------------------------------------------------
// Modified Bessel I and K
// ---------------------------------------------------------------------------

fn i_series_int(n: u32, x: f64) -> Result<f64, ValueError> {
    if x == 0.0 {
        return Ok(if n == 0 { 1.0 } else { 0.0 });
    }
    let sign = if x < 0.0 && n % 2 == 1 { -1.0 } else { 1.0 };
    let ax = x.abs();
    let half = ax * 0.5;
    let x2_4 = half * half;
    let mut term = 1.0;
    for i in 1..=n {
        term *= half / i as f64;
        if term == 0.0 && i > 8 {
            return Ok(0.0);
        }
    }
    let mut sum = term;
    for k in 1..=2000 {
        let kf = k as f64;
        term *= x2_4 / (kf * (n as f64 + kf));
        sum += term;
        if term.abs() <= 1e-18 * sum.abs() && k > 2 {
            break;
        }
        if !sum.is_finite() {
            break;
        }
    }
    require_finite_f64(sign * sum)
}

fn i_asymptotic(nu: f64, x: f64) -> Result<f64, ValueError> {
    if x <= 0.0 || x.is_nan() {
        return Err(ValueError::InvalidArgument(
            "I asymptotic requires positive argument".into(),
        ));
    }
    let mu = 4.0 * nu * nu;
    let mut sum = 1.0;
    let mut term = 1.0;
    let mut prev_abs = 1.0_f64;
    for k in 1..=500 {
        let kf = k as f64;
        let new_term = term * -(mu - (2.0 * kf - 1.0) * (2.0 * kf - 1.0)) / (8.0 * kf * x);
        if k > 2 && new_term.abs() > prev_abs {
            break;
        }
        term = new_term;
        if !term.is_finite() {
            break;
        }
        sum += term;
        prev_abs = term.abs();
        if term.abs() <= 1e-18 {
            break;
        }
    }
    let amplitude = x.exp() / (2.0 * PI * x).sqrt();
    require_finite_f64(amplitude * sum)
}

fn i_nu_series(nu: f64, x: f64) -> Result<f64, ValueError> {
    if x == 0.0 {
        if nu == 0.0 {
            return Ok(1.0);
        }
        if nu > 0.0 {
            return Ok(0.0);
        }
        return Err(ValueError::InvalidArgument(
            "Inu(0) is undefined for negative non-integer order".into(),
        ));
    }
    let half = x * 0.5;
    let gamma = gamma_real(nu + 1.0)?;
    if gamma == 0.0 || !gamma.is_finite() {
        return Err(ValueError::InvalidArgument("invalid Bessel order".into()));
    }
    let term0 = half.powf(nu) / gamma;
    let mut term = term0;
    let mut sum = term;
    for k in 1..=2000 {
        let kf = k as f64;
        term *= (x * x * 0.25) / (kf * (nu + kf));
        sum += term;
        if term.abs() <= 1e-18 * sum.abs() && k > 2 {
            break;
        }
        if !sum.is_finite() {
            break;
        }
    }
    require_finite_f64(sum)
}

fn i_order(nu: f64, x: f64) -> Result<f64, ValueError> {
    if let Some(n) = integer_order(nu) {
        let n_abs = n.unsigned_abs() as u32;
        return i_int(n_abs, x);
    }
    if x < 0.0 {
        return Err(ValueError::InvalidArgument(
            "complex Bessel result for negative argument".into(),
        ));
    }
    if x == 0.0 {
        return i_nu_series(nu, x);
    }
    if x <= 30.0 {
        i_nu_series(nu, x)
    } else {
        i_asymptotic(nu, x)
    }
}

fn i_int(n: u32, x: f64) -> Result<f64, ValueError> {
    if x == 0.0 {
        return Ok(if n == 0 { 1.0 } else { 0.0 });
    }
    let sign = if x < 0.0 && n % 2 == 1 { -1.0 } else { 1.0 };
    let ax = x.abs();
    if n <= 1 {
        let (i0, i1) = i0_i1_base(ax)?;
        return Ok(sign * if n == 0 { i0 } else { i1 });
    }
    if ax <= 30.0 {
        return i_series_int(n, ax).map(|v| sign * v);
    }
    // Forward recurrence for modified Bessel functions:
    // I_{k+1}(x) = I_{k-1}(x) - (2*k/x) I_k(x).
    let (i0, i1) = i0_i1_base(ax)?;
    let mut prev = i0;
    let mut curr = i1;
    for k in 1..n {
        let kf = k as f64;
        let next = prev - (2.0 * kf / ax) * curr;
        prev = curr;
        curr = next;
    }
    require_finite_f64(sign * curr)
}

fn k_asymptotic(nu: f64, x: f64) -> Result<f64, ValueError> {
    if x <= 0.0 || x.is_nan() {
        return Err(ValueError::InvalidArgument(
            "K Bessel function requires positive argument".into(),
        ));
    }
    let mu = 4.0 * nu * nu;
    let mut sum = 1.0;
    let mut term = 1.0;
    let mut prev_abs = 1.0_f64;
    for k in 1..=500 {
        let kf = k as f64;
        let new_term = term * (mu - (2.0 * kf - 1.0) * (2.0 * kf - 1.0)) / (8.0 * kf * x);
        if k > 2 && new_term.abs() > prev_abs {
            break;
        }
        term = new_term;
        if !term.is_finite() {
            break;
        }
        sum += term;
        prev_abs = term.abs();
        if term.abs() <= 1e-18 {
            break;
        }
    }
    let amplitude = (PI / (2.0 * x)).sqrt() * (-x).exp();
    require_finite_f64(amplitude * sum)
}

fn k0_k1_series(x: f64) -> Result<(f64, f64), ValueError> {
    let dx = Dd::new(x);
    let half = dx.div_f64(2.0);
    let x2_4 = half.mul(half);
    let ln_half = dd_ln_positive(x).sub(LN2);
    let ln_gamma = ln_half.add(EULER_GAMMA_DD);

    // K0 series: -(ln(x/2)+gamma) I0 + sum_{k>=1} H_k (x^2/4)^k/(k!)^2.
    let mut t = Dd::new(1.0);
    let mut i0 = t;
    let mut harmonic = Dd::new(0.0);
    let mut s0 = Dd::new(0.0);

    // K1 series in base terms base_k = (x^2/4)^k / (k! (k+1)!).
    let two_gamma = EULER_GAMMA_DD.mul_f64(2.0);
    let mut base = Dd::new(1.0);
    let mut u_sum = base; // U = sum base_k
    let mut s1 = base.mul(Dd::new(1.0).sub(two_gamma));

    let mut max_i0 = 1.0_f64;
    for k in 1..=800 {
        let kf = k as f64;
        t = t.mul(x2_4).div_f64(kf * kf);
        harmonic = harmonic.add(Dd::new(1.0).div_f64(kf));
        i0 = i0.add(t);
        s0 = s0.add(harmonic.mul(t));

        base = base.mul(x2_4).div_f64(kf * (kf + 1.0));
        u_sum = u_sum.add(base);
        let coeff = harmonic
            .mul_f64(2.0)
            .add(Dd::new(1.0).div_f64(kf + 1.0))
            .sub(two_gamma);
        s1 = s1.add(base.mul(coeff));
        max_i0 = max_i0.max(i0.hi.abs());
        if t.hi.abs() <= 1e-35 * max_i0 && base.hi.abs() <= 1e-35 * max_i0 && k > 2 {
            break;
        }
    }
    let k0 = ln_gamma.mul(i0).neg().add(s0);
    let k1 = Dd::new(1.0)
        .div_f64(x)
        .add(ln_half.mul(half).mul(u_sum))
        .sub(half.div_f64(2.0).mul(s1));
    Ok((
        require_finite_f64(k0.to_f64())?,
        require_finite_f64(k1.to_f64())?,
    ))
}

fn i0_i1_base(x: f64) -> Result<(f64, f64), ValueError> {
    let (i0, i1) = if x >= 20.0 {
        (i_asymptotic(0.0, x)?, i_asymptotic(1.0, x)?)
    } else {
        // Series for I0 and I1; positive terms do not cancel.
        let half = x * 0.5;
        let x2_4 = half * half;
        let mut term0 = 1.0;
        let mut i0 = 1.0;
        for k in 1..=800 {
            let kf = k as f64;
            term0 *= x2_4 / (kf * kf);
            i0 += term0;
            if term0 <= 1e-18 * i0 && k > 2 {
                break;
            }
        }
        let mut term1 = half;
        let mut i1 = half;
        for k in 1..=800 {
            let kf = k as f64;
            term1 *= x2_4 / (kf * (kf + 1.0));
            i1 += term1;
            if term1 <= 1e-18 * i1 && k > 2 {
                break;
            }
        }
        (i0, i1)
    };
    Ok((require_finite_f64(i0)?, require_finite_f64(i1)?))
}

fn k0_k1(x: f64) -> Result<(f64, f64), ValueError> {
    if x <= 0.0 || x.is_nan() {
        return Err(ValueError::InvalidArgument(
            "K Bessel function requires positive argument".into(),
        ));
    }
    if x >= 12.0 {
        Ok((k_asymptotic(0.0, x)?, k_asymptotic(1.0, x)?))
    } else {
        k0_k1_series(x)
    }
}

fn k_int(n: u32, x: f64) -> Result<f64, ValueError> {
    if x <= 0.0 || x.is_nan() {
        return Err(ValueError::InvalidArgument(
            "K Bessel function requires positive argument".into(),
        ));
    }
    if x >= 12.0 {
        if n == 0 || n == 1 {
            let (k0, k1) = k0_k1(x)?;
            return Ok(if n == 0 { k0 } else { k1 });
        }
        // Downward recurrence is stable for K and avoids large-order
        // asymptotic breakdown when n is comparable to x.
        let (k0, k1) = k0_k1(x)?;
        let mut prev = k0;
        let mut curr = k1;
        for k in 1..n {
            let kf = k as f64;
            let next = (2.0 * kf / x) * curr + prev;
            prev = curr;
            curr = next;
        }
        return require_finite_f64(curr);
    }
    let (k0, k1) = k0_k1_series(x)?;
    if n == 0 {
        return Ok(k0);
    }
    if n == 1 {
        return Ok(k1);
    }
    let mut prev = k0;
    let mut curr = k1;
    for k in 1..n {
        let kf = k as f64;
        let next = (2.0 * kf / x) * curr + prev;
        prev = curr;
        curr = next;
    }
    require_finite_f64(curr)
}

/// Positive abscissae and weights of the 16-point Gauss-Legendre rule.
const GL16_X: [f64; 8] = [
    0.09501250983763744,
    0.2816035507792589,
    0.4580167776572274,
    0.6178762444026438,
    0.755404408355003,
    0.8656312023878318,
    0.9445750230732326,
    0.9894009349916499,
];
const GL16_W: [f64; 8] = [
    0.1894506104550685,
    0.18260341504492358,
    0.16915651939500254,
    0.14959598881657674,
    0.12462897125553388,
    0.09515851168249279,
    0.062253523938647895,
    0.027152459411754096,
];

fn gauss_legendre_16_panel(f: &impl Fn(f64) -> f64, a: f64, b: f64) -> f64 {
    let center = 0.5 * (a + b);
    let half = 0.5 * (b - a);
    let mut sum = 0.0;
    for i in 0..GL16_X.len() {
        let dx = half * GL16_X[i];
        sum += GL16_W[i] * (f(center - dx) + f(center + dx));
    }
    half * sum
}

/// Integral representation `K_nu(x) = integral_0^inf exp(-x cosh t) cosh(nu t) dt`.
///
/// Used for non-integer orders below the asymptotic threshold where the
/// subtraction form `I_-nu - I_nu` loses too many digits.  The integrand is
/// positive, so plain f64 quadrature reaches near machine precision.
fn k_integral(nu: f64, x: f64) -> Result<f64, ValueError> {
    if !x.is_finite() || x <= 0.0 || !nu.is_finite() {
        return Err(ValueError::InvalidArgument(
            "K Bessel function requires positive argument".into(),
        ));
    }
    let abs_nu = nu.abs();
    let mut max_t = 1.0_f64;
    while max_t < 32.0 {
        let cutoff = x * max_t.cosh();
        if !cutoff.is_finite() || cutoff > 60.0 + abs_nu * max_t {
            break;
        }
        max_t *= 1.25;
    }
    let integrand = |t: f64| -> f64 {
        let arg = -x * t.cosh();
        let positive = arg + nu * t;
        let negative = arg - nu * t;
        let first = if positive > -745.0 {
            positive.exp()
        } else {
            0.0
        };
        let second = if negative > -745.0 {
            negative.exp()
        } else {
            0.0
        };
        0.5 * (first + second)
    };
    const PANELS: usize = 8;
    let mut total = 0.0;
    for panel in 0..PANELS {
        let a = max_t * panel as f64 / PANELS as f64;
        let b = max_t * (panel + 1) as f64 / PANELS as f64;
        total += gauss_legendre_16_panel(&integrand, a, b);
    }
    require_finite_f64(total)
}

fn k_order(nu: f64, x: f64) -> Result<f64, ValueError> {
    if x <= 0.0 || x.is_nan() {
        return Err(ValueError::InvalidArgument(
            "K Bessel function requires positive argument".into(),
        ));
    }
    if let Some(n) = integer_order(nu) {
        return k_int(n.unsigned_abs() as u32, x);
    }
    if x >= 12.0 {
        return k_asymptotic(nu, x);
    }
    if x >= 0.001 {
        return k_integral(nu, x);
    }
    let sin = (PI * nu).sin();
    if sin.abs() < 1e-14 {
        return Err(ValueError::InvalidArgument(
            "K Bessel order is too close to an integer".into(),
        ));
    }
    let i_pos = i_nu_series(nu, x)?;
    let i_neg = i_nu_series(-nu, x)?;
    require_finite_f64(0.5 * PI * (i_neg - i_pos) / sin)
}

// ---------------------------------------------------------------------------
// Spherical Bessel functions
// ---------------------------------------------------------------------------

fn spherical_j(m: f64, x: f64) -> Result<f64, ValueError> {
    if x == 0.0 {
        return if m == 0.0 {
            Ok(1.0)
        } else if m > 0.0 {
            Ok(0.0)
        } else {
            Err(ValueError::InvalidArgument(
                "js is undefined for negative order at 0".into(),
            ))
        };
    }
    if x < 0.0 {
        if let Some(n) = integer_order(m) {
            let sign = if n.unsigned_abs() % 2 == 1 { -1.0 } else { 1.0 };
            return spherical_j(m, -x).map(|v| sign * v);
        }
        return Err(ValueError::InvalidArgument(
            "complex spherical Bessel result".into(),
        ));
    }
    let nu = m + 0.5;
    let j = if (nu - nu.round()).abs() < 1e-14 {
        let n = nu.round();
        if (0.0..=1_000.0).contains(&n) {
            j_int(n as u32, x)?
        } else {
            j_nu_real(nu, x)?
        }
    } else {
        j_nu_real(nu, x)?
    };
    require_finite_f64((PI / (2.0 * x)).sqrt() * j)
}

fn spherical_y(m: f64, x: f64) -> Result<f64, ValueError> {
    if x == 0.0 {
        return Err(ValueError::InvalidArgument("ys is undefined at 0".into()));
    }
    if x < 0.0 {
        if let Some(n) = integer_order(m) {
            let sign = if n.unsigned_abs() % 2 == 1 { 1.0 } else { -1.0 };
            return spherical_y(m, -x).map(|v| sign * v);
        }
        return Err(ValueError::InvalidArgument(
            "complex spherical Bessel result".into(),
        ));
    }
    let nu = m + 0.5;
    let y = if (nu - nu.round()).abs() < 1e-14 {
        let n = nu.round();
        if (0.0..=1_000.0).contains(&n) {
            y_int(n as u32, x)?
        } else {
            y_order(nu, x)?
        }
    } else {
        y_order(nu, x)?
    };
    require_finite_f64((PI / (2.0 * x)).sqrt() * y)
}

// ---------------------------------------------------------------------------
// Airy functions
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AiryKind {
    Ai,
    Bi,
    DAi,
    DBi,
}

fn unary_airy(name: &str, args: &[Value], kind: AiryKind) -> Result<Value, ValueError> {
    let z = dimensionless_number(one_arg(name, args)?)?;
    if let Number::Real(x) = z {
        return airy_value(kind, x).and_then(real_f64);
    }
    let second = matches!(kind, AiryKind::Bi | AiryKind::DBi);
    let derivative = matches!(kind, AiryKind::DAi | AiryKind::DBi);
    Ok(Value::Number(
        airy(second, derivative, z.into(), false)?.number()?,
    ))
}

fn airy_series(x: f64) -> Result<(f64, f64, f64, f64), ValueError> {
    if x == 0.0 {
        return Ok((AI0.to_f64(), BI0.to_f64(), AIP0.to_f64(), BIP0.to_f64()));
    }
    let dx = Dd::new(x);
    let x3 = dx.mul(dx).mul(dx);
    let mut f_term = Dd::new(1.0);
    let mut g_term = dx;
    let mut f_sum = f_term;
    let mut g_sum = g_term;
    let mut df_sum = Dd::new(0.0);
    let mut dg_sum = Dd::new(1.0);
    let mut max_abs = 1.0_f64;
    for k in 1..=400 {
        let kf = k as f64;
        f_term = f_term.mul(x3).div_f64((3.0 * kf - 1.0) * (3.0 * kf));
        g_term = g_term.mul(x3).div_f64((3.0 * kf) * (3.0 * kf + 1.0));
        f_sum = f_sum.add(f_term);
        g_sum = g_sum.add(g_term);
        df_sum = df_sum.add(f_term.mul_f64(3.0 * kf).div_f64(x));
        dg_sum = dg_sum.add(g_term.mul_f64(3.0 * kf + 1.0).div_f64(x));
        max_abs = max_abs.max(f_sum.hi.abs()).max(g_sum.hi.abs());
        if f_term.hi.abs() <= 1e-34 * max_abs && g_term.hi.abs() <= 1e-34 * max_abs && k > 2 {
            break;
        }
    }
    let ai = AI0.mul(f_sum).add(AIP0.mul(g_sum));
    let bi = BI0.mul(f_sum).add(BIP0.mul(g_sum));
    let dai = AI0.mul(df_sum).add(AIP0.mul(dg_sum));
    let dbi = BI0.mul(df_sum).add(BIP0.mul(dg_sum));
    Ok((ai.to_f64(), bi.to_f64(), dai.to_f64(), dbi.to_f64()))
}

fn airy_asymptotic_positive(x: f64) -> Result<(f64, f64, f64, f64), ValueError> {
    let zeta = (2.0 / 3.0) * x * x.sqrt();
    let mut ai_sum = 1.0;
    let mut bi_sum = 1.0;
    let mut dai_sum = 1.0;
    let mut dbi_sum = 1.0;
    let mut a_term = 1.0;
    let mut prev_abs = 1.0_f64;
    for k in 1..=800 {
        let kf = k as f64;
        let new_a = a_term * (6.0 * kf - 5.0) * (6.0 * kf - 3.0) * (6.0 * kf - 1.0)
            / (216.0 * kf * (2.0 * kf - 1.0) * zeta);
        if k > 2 && new_a.abs() > prev_abs {
            break;
        }
        a_term = new_a;
        if !a_term.is_finite() {
            break;
        }
        let b_term = -((6.0 * kf + 1.0) / (6.0 * kf - 1.0)) * a_term;
        if k % 2 == 0 {
            ai_sum += a_term;
            dai_sum += b_term;
        } else {
            ai_sum -= a_term;
            dai_sum -= b_term;
        }
        bi_sum += a_term;
        dbi_sum += b_term;
        prev_abs = a_term.abs();
        if a_term.abs() <= 1e-18 {
            break;
        }
    }
    let sqrt_pi = PI.sqrt();
    let x_pow = x.powf(0.25);
    let e_neg = (-zeta).exp();
    let e_pos = zeta.exp();
    let ai = e_neg * ai_sum / (2.0 * sqrt_pi * x_pow);
    let dai = -x_pow * e_neg * dai_sum / (2.0 * sqrt_pi);
    let bi = e_pos * bi_sum / (sqrt_pi * x_pow);
    let dbi = x_pow * e_pos * dbi_sum / sqrt_pi;
    Ok((ai, bi, dai, dbi))
}

fn airy_asymptotic_negative(x: f64) -> Result<(f64, f64, f64, f64), ValueError> {
    let t = -x;
    let zeta = (2.0 / 3.0) * t * t.sqrt();
    let theta = zeta - 0.25 * PI;
    let cos_theta = theta.cos();
    let sin_theta = theta.sin();
    let mut pe = 0.0;
    let mut qo = 0.0;
    let mut ve = 0.0;
    let mut vo = 0.0;
    let mut a_term = 1.0;
    let mut prev_abs = 1.0_f64;
    for k in 0..=800 {
        if k > 0 {
            let kf = k as f64;
            let new_a = a_term * (6.0 * kf - 5.0) * (6.0 * kf - 3.0) * (6.0 * kf - 1.0)
                / (216.0 * kf * (2.0 * kf - 1.0) * zeta);
            if k > 2 && new_a.abs() > prev_abs {
                break;
            }
            a_term = new_a;
            if !a_term.is_finite() {
                break;
            }
            prev_abs = a_term.abs();
        }
        let kf = k as f64;
        let b_term = if k == 0 {
            1.0
        } else {
            -((6.0 * kf + 1.0) / (6.0 * kf - 1.0)) * a_term
        };
        let sign = if (k / 2) % 2 == 0 { 1.0 } else { -1.0 };
        if k % 2 == 0 {
            pe += sign * a_term;
            ve += sign * b_term;
        } else {
            qo += sign * a_term;
            vo += sign * b_term;
        }
        if a_term.abs() <= 1e-18 && k > 4 {
            break;
        }
    }
    let amp = 1.0 / (PI.sqrt() * t.powf(0.25));
    let sqrt_t = t.sqrt();
    let ai = amp * (cos_theta * pe + sin_theta * qo);
    let bi = amp * (-sin_theta * pe + cos_theta * qo);
    let dai = amp * sqrt_t * (sin_theta * ve - cos_theta * vo);
    let dbi = amp * sqrt_t * (cos_theta * ve + sin_theta * vo);
    Ok((ai, bi, dai, dbi))
}

fn airy_value(kind: AiryKind, x: f64) -> Result<f64, ValueError> {
    let (ai, bi, dai, dbi) = if x.abs() < 8.0 {
        airy_series(x)?
    } else if x > 0.0 {
        airy_asymptotic_positive(x)?
    } else {
        airy_asymptotic_negative(x)?
    };
    let value = match kind {
        AiryKind::Ai => ai,
        AiryKind::Bi => bi,
        AiryKind::DAi => dai,
        AiryKind::DBi => dbi,
    };
    require_finite_f64(value)
}

// ---------------------------------------------------------------------------
// Order classification helper
// ---------------------------------------------------------------------------

fn integer_order(value: f64) -> Option<i64> {
    if value.is_finite() && value.fract() == 0.0 && value.abs() <= 1e9 {
        Some(value as i64)
    } else {
        None
    }
}
