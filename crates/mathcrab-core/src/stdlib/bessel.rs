//! Real Bessel and spherical Bessel functions.

use std::f64::consts::PI;
use std::sync::OnceLock;

use crate::error::ValueError;
use crate::value::Value;

use super::helpers::{MAX_ORDER, finite_result, integer_arg, real_arg, two_args, wrong_arity};

const SWITCH_SMALL: f64 = 12.0;

fn j0_j1_series(x: f64) -> Result<(f64, f64), ValueError> {
    let x2 = x * x / 4.0;
    let mut j0 = 1.0;
    let mut term0 = 1.0;
    let mut j1 = x / 2.0;
    let mut term1 = j1;
    for k in 1..=300usize {
        let kf = k as f64;
        term0 *= -x2 / (kf * kf);
        term1 *= -x2 / (kf * (kf + 1.0));
        j0 += term0;
        j1 += term1;
        if !j0.is_finite() || !j1.is_finite() {
            return Err(ValueError::NonFiniteResult);
        }
        if k > 8 && term0.abs() <= j0.abs() * 1e-17 && term1.abs() <= j1.abs().max(1e-300) * 1e-17 {
            break;
        }
    }
    Ok((j0, j1))
}

fn y0_y1_series(x: f64) -> Result<(f64, f64), ValueError> {
    let (j0, j1) = j0_j1_series(x)?;
    let log_term = (x / 2.0).ln() + std::f64::consts::EULER_GAMMA;
    let x2 = x * x / 4.0;

    let mut term = x2;
    let mut harmonic = 1.0;
    let mut sum0 = 0.0;
    for k in 1..=300usize {
        let contribution = harmonic * term;
        sum0 += if k % 2 == 1 {
            contribution
        } else {
            -contribution
        };
        if term.abs() * harmonic <= 1e-17 * (1.0 + sum0.abs()) && k > 8 {
            break;
        }
        let next = k as f64 + 1.0;
        term *= x2 / (next * next);
        harmonic += 1.0 / next;
    }
    let y0 = 2.0 / PI * log_term * j0 + 2.0 / PI * sum0;

    let mut term = x / 2.0;
    let mut h_k = 0.0;
    let mut h_k1 = 1.0;
    let mut sum1 = 0.0;
    for k in 0..=300usize {
        let coefficient = h_k + h_k1;
        let contribution = coefficient * term;
        sum1 += if k % 2 == 0 {
            contribution
        } else {
            -contribution
        };
        if term.abs() * coefficient <= 1e-17 * (1.0 + sum1.abs()) && k > 8 {
            break;
        }
        let next = k as f64 + 1.0;
        term *= x2 / (next * (next + 1.0));
        h_k += 1.0 / next;
        h_k1 += 1.0 / (next + 1.0);
    }
    let y1 = 2.0 / PI * log_term * j1 - 2.0 / (PI * x) - sum1 / PI;
    if y0.is_finite() && y1.is_finite() {
        Ok((y0, y1))
    } else {
        Err(ValueError::NonFiniteResult)
    }
}

fn asympt_jy(nu: f64, x: f64) -> Result<(f64, f64), ValueError> {
    let mu = 4.0 * nu * nu;
    let mut c = 1.0;
    let mut even = 1.0;
    let mut odd = 0.0;
    let mut previous = 1.0_f64;
    for m in 1..=120usize {
        let mf = m as f64;
        let factor = (mu - (2.0 * mf - 1.0).powi(2)) / (8.0 * mf * x);
        c *= factor;
        if !c.is_finite() {
            break;
        }
        if m > 4 && c.abs() > previous {
            break;
        }
        previous = c.abs();
        if m % 2 == 0 {
            let j = m / 2;
            even += if j % 2 == 0 { c } else { -c };
        } else {
            let j = (m - 1) / 2;
            odd += if j % 2 == 0 { c } else { -c };
        }
    }
    let prefactor = (2.0 / (PI * x)).sqrt();
    let omega = x - nu * PI / 2.0 - PI / 4.0;
    let (sin_omega, cos_omega) = omega.sin_cos();
    let j = prefactor * (cos_omega * even - sin_omega * odd);
    let y = prefactor * (sin_omega * even + cos_omega * odd);
    if j.is_finite() && y.is_finite() {
        Ok((j, y))
    } else {
        Err(ValueError::NonFiniteResult)
    }
}

fn j0_j1_positive(x: f64) -> Result<(f64, f64), ValueError> {
    if x == 0.0 {
        return Ok((1.0, 0.0));
    }
    if x < SWITCH_SMALL {
        j0_j1_series(x)
    } else {
        let (j0, _) = asympt_jy(0.0, x)?;
        let (j1, _) = asympt_jy(1.0, x)?;
        Ok((j0, j1))
    }
}

fn j0_j1(x: f64) -> Result<(f64, f64), ValueError> {
    if x.is_nan() || x.is_infinite() {
        return Err(ValueError::NonFiniteResult);
    }
    let ax = x.abs();
    let (j0, j1) = j0_j1_positive(ax)?;
    Ok((j0, if x < 0.0 { -j1 } else { j1 }))
}

fn y0_y1(x: f64) -> Result<(f64, f64), ValueError> {
    if !x.is_finite() || x <= 0.0 {
        return Err(ValueError::InvalidArgument("must be positive".into()));
    }
    if x < SWITCH_SMALL {
        y0_y1_series(x)
    } else {
        let (_, y0) = asympt_jy(0.0, x)?;
        let (_, y1) = asympt_jy(1.0, x)?;
        Ok((y0, y1))
    }
}

fn bessel_j_series(order: usize, x: f64) -> Result<f64, ValueError> {
    let half = x / 2.0;
    let mut term = 1.0;
    for j in 1..=order {
        term *= half / j as f64;
        if term == 0.0 {
            return Ok(0.0);
        }
        if !term.is_finite() {
            return Err(ValueError::NonFiniteResult);
        }
    }
    if order > 5000 {
        return Ok(0.0);
    }
    let x2 = x * x / 4.0;
    let mut sum = term;
    for k in 1..=400usize {
        let kf = k as f64;
        term *= -x2 / (kf * (kf + order as f64));
        sum += term;
        if !sum.is_finite() {
            return Err(ValueError::NonFiniteResult);
        }
        if term.abs() <= sum.abs().max(1e-300) * 1e-17 && k > 4 {
            break;
        }
    }
    Ok(sum)
}

fn j_integer_positive(order: usize, x: f64) -> Result<f64, ValueError> {
    if x == 0.0 {
        return Ok(if order == 0 { 1.0 } else { 0.0 });
    }
    if x < 1.0 {
        return bessel_j_series(order, x);
    }
    if order == 0 {
        return j0_j1_positive(x).map(|pair| pair.0);
    }
    if order == 1 {
        return j0_j1_positive(x).map(|pair| pair.1);
    }
    if order as f64 <= x {
        let (mut prev, mut curr) = j0_j1_positive(x)?;
        for k in 1..order {
            let next = (2.0 * k as f64 / x) * curr - prev;
            if !next.is_finite() {
                return Err(ValueError::NonFiniteResult);
            }
            prev = curr;
            curr = next;
        }
        Ok(curr)
    } else {
        let target_order = order;
        let cap = target_order.max(x.ceil() as usize).max(1) + 40;
        if cap > MAX_ORDER as usize + 80 {
            return Err(ValueError::InvalidArgument("order is too large".into()));
        }
        let mut f = vec![0.0_f64; cap + 2];
        f[cap] = 1.0;
        for k in (1..=cap).rev() {
            let kf = k as f64;
            f[k - 1] = (2.0 * kf / x) * f[k] - f[k + 1];
            if !f[k - 1].is_finite() {
                return Err(ValueError::NonFiniteResult);
            }
        }
        let mut norm = f[0];
        let mut even_sum = 0.0;
        let mut idx = 2;
        while idx <= cap {
            even_sum += f[idx];
            idx += 2;
        }
        norm += 2.0 * even_sum;
        if norm == 0.0 || !norm.is_finite() {
            return Err(ValueError::NonFiniteResult);
        }
        Ok(f[target_order] / norm)
    }
}

fn j_integer(order: i64, x: f64) -> Result<f64, ValueError> {
    let magnitude = order.unsigned_abs() as usize;
    let value = j_integer_positive(magnitude, x.abs())?;
    let odd = magnitude % 2 == 1;
    let negative_sign = (order < 0) ^ (x < 0.0);
    Ok(if odd && negative_sign { -value } else { value })
}

fn y_integer_positive(order: usize, x: f64) -> Result<f64, ValueError> {
    let (y0, y1) = y0_y1(x)?;
    match order {
        0 => Ok(y0),
        1 => Ok(y1),
        _ => {
            let mut prev = y0;
            let mut curr = y1;
            for k in 1..order {
                let next = (2.0 * k as f64 / x) * curr - prev;
                if !next.is_finite() {
                    return Err(ValueError::NonFiniteResult);
                }
                prev = curr;
                curr = next;
            }
            Ok(curr)
        }
    }
}

fn y_integer(order: i64, x: f64) -> Result<f64, ValueError> {
    if x <= 0.0 || x.is_nan() {
        return Err(ValueError::InvalidArgument("must be positive".into()));
    }
    let magnitude = order.unsigned_abs() as usize;
    let value = y_integer_positive(magnitude, x)?;
    if magnitude % 2 == 1 && order < 0 {
        Ok(-value)
    } else {
        Ok(value)
    }
}

fn i0_i1_positive(x: f64) -> Result<(f64, f64), ValueError> {
    let x2 = x * x / 4.0;
    if !x2.is_finite() {
        return Err(ValueError::NonFiniteResult);
    }
    let mut i0 = 1.0;
    let mut term0 = 1.0;
    let mut i1 = x / 2.0;
    let mut term1 = i1;
    for k in 1..=3000usize {
        let kf = k as f64;
        term0 *= x2 / (kf * kf);
        term1 *= x2 / (kf * (kf + 1.0));
        i0 += term0;
        i1 += term1;
        if !i0.is_finite() || !i1.is_finite() {
            return Err(ValueError::NonFiniteResult);
        }
        if k > 8 && term0 <= i0.max(1.0) * 1e-17 && term1 <= i1.max(1.0) * 1e-17 {
            break;
        }
    }
    Ok((i0, i1))
}

fn i0_i1(x: f64) -> Result<(f64, f64), ValueError> {
    if x.is_nan() || x.is_infinite() {
        return Err(ValueError::NonFiniteResult);
    }
    let ax = x.abs();
    let (i0, i1) = i0_i1_positive(ax)?;
    Ok((i0, if x < 0.0 { -i1 } else { i1 }))
}

fn i_integer_positive(order: usize, x: f64) -> Result<f64, ValueError> {
    if x == 0.0 {
        return Ok(if order == 0 { 1.0 } else { 0.0 });
    }
    let ax = x.abs();
    let half = ax / 2.0;
    let mut term = 1.0;
    for j in 1..=order {
        term *= half / j as f64;
        if term == 0.0 {
            return Ok(0.0);
        }
        if !term.is_finite() {
            return Err(ValueError::NonFiniteResult);
        }
        if j > 2000 {
            return Ok(0.0);
        }
    }
    if order == 0 {
        let mut sum = 1.0;
        let x2 = ax * ax / 4.0;
        let mut t = 1.0;
        for k in 1..=3000usize {
            let kf = k as f64;
            t *= x2 / (kf * kf);
            sum += t;
            if !sum.is_finite() {
                return Err(ValueError::NonFiniteResult);
            }
            if k > 8 && t <= sum.max(1.0) * 1e-17 {
                break;
            }
        }
        return Ok(sum);
    }
    if order == 1 {
        return i0_i1_positive(ax).map(|pair| pair.1);
    }
    let x2 = ax * ax / 4.0;
    let mut sum = term;
    for k in 1..=3000usize {
        let kf = k as f64;
        term *= x2 / (kf * (kf + order as f64));
        sum += term;
        if !sum.is_finite() {
            return Err(ValueError::NonFiniteResult);
        }
        if k > 8 && term <= sum.max(1.0) * 1e-17 {
            break;
        }
    }
    Ok(sum)
}

fn i_integer(order: i64, x: f64) -> Result<f64, ValueError> {
    let magnitude = order.unsigned_abs() as usize;
    let value = i_integer_positive(magnitude, x)?;
    if magnitude % 2 == 1 && x < 0.0 {
        Ok(-value)
    } else {
        Ok(value)
    }
}

fn gauss_legendre_16() -> &'static [(f64, f64); 16] {
    static NODES: OnceLock<[(f64, f64); 16]> = OnceLock::new();
    NODES.get_or_init(|| {
        let n = 16usize;
        let mut result = [(0.0_f64, 0.0_f64); 16];
        for i in 0..n.div_ceil(2) {
            let mut z = (PI * (i as f64 + 0.75) / (n as f64 + 0.5)).cos();
            for _ in 0..20 {
                let (p1, p2) = legendre_pn(n, z);
                let pp = n as f64 * (z * p1 - p2) / (z * z - 1.0);
                let next = z - p1 / pp;
                if (next - z).abs() < 1e-16 {
                    z = next;
                    break;
                }
                z = next;
            }
            let (p1, p2) = legendre_pn(n, z);
            let pp = n as f64 * (z * p1 - p2) / (z * z - 1.0);
            let weight = 2.0 / ((1.0 - z * z) * pp * pp);
            result[i] = (z, weight);
            result[n - 1 - i] = (-z, weight);
        }
        result
    })
}

fn legendre_pn(n: usize, x: f64) -> (f64, f64) {
    let mut p1 = 1.0;
    let mut p2 = 0.0;
    for j in 1..=n {
        let p3 = p2;
        p2 = p1;
        p1 = ((2 * j - 1) as f64 * x * p2 - (j - 1) as f64 * p3) / j as f64;
    }
    (p1, p2)
}

fn k_integral(x: f64, nu: f64) -> f64 {
    let nodes = gauss_legendre_16();
    let h = 0.25;
    let intervals = 16usize;
    let mut total = 0.0;
    for segment in 0..intervals {
        let a = segment as f64 * h;
        let b = a + h;
        let mid = 0.5 * (a + b);
        let half = 0.5 * (b - a);
        for &(node, weight) in nodes.iter() {
            let t = mid + half * node;
            let ct = t.cosh();
            let value = (-x * ct).exp() * (nu * t).cosh();
            total += weight * half * value;
        }
    }
    total
}

fn asympt_k(nu: f64, x: f64) -> Result<f64, ValueError> {
    let mu = 4.0 * nu * nu;
    let mut c = 1.0;
    let mut sum = 1.0;
    let mut previous = 1.0_f64;
    for m in 1..=120usize {
        let mf = m as f64;
        c *= (mu - (2.0 * mf - 1.0).powi(2)) / (8.0 * mf * x);
        if !c.is_finite() {
            break;
        }
        if m > 4 && c.abs() > previous {
            break;
        }
        previous = c.abs();
        sum += c;
        if m > 8 && c.abs() <= sum.abs() * 1e-17 {
            break;
        }
    }
    let value = (PI / (2.0 * x)).sqrt() * (-x).exp() * sum;
    if value.is_finite() {
        Ok(value)
    } else {
        Err(ValueError::NonFiniteResult)
    }
}

fn k0_k1(x: f64) -> Result<(f64, f64), ValueError> {
    if !x.is_finite() || x <= 0.0 {
        return Err(ValueError::InvalidArgument("must be positive".into()));
    }
    if x < 5.0 {
        let (i0, i1) = i0_i1_positive(x)?;
        let log_term = (x / 2.0).ln() + std::f64::consts::EULER_GAMMA;
        let x2 = x * x / 4.0;
        let mut term = x2;
        let mut harmonic = 1.0;
        let mut sum0 = 0.0;
        for k in 1..=300usize {
            sum0 += harmonic * term;
            if harmonic * term <= 1e-17 * (1.0 + sum0.abs()) && k > 8 {
                break;
            }
            let next = k as f64 + 1.0;
            term *= x2 / (next * next);
            harmonic += 1.0 / next;
        }
        let k0 = -log_term * i0 + sum0;

        let mut term = x / 2.0;
        let mut h_k = 0.0;
        let mut h_k1 = 1.0;
        let mut sum1 = 0.0;
        for k in 0..=300usize {
            let coeff = h_k + h_k1;
            sum1 += coeff * term;
            if coeff * term <= 1e-17 * (1.0 + sum1.abs()) && k > 8 {
                break;
            }
            let next = k as f64 + 1.0;
            term *= x2 / (next * (next + 1.0));
            h_k += 1.0 / next;
            h_k1 += 1.0 / (next + 1.0);
        }
        let k1 = log_term * i1 + 1.0 / x - 0.5 * sum1;
        Ok((k0, k1))
    } else if x < SWITCH_SMALL {
        Ok((k_integral(x, 0.0), k_integral(x, 1.0)))
    } else {
        Ok((asympt_k(0.0, x)?, asympt_k(1.0, x)?))
    }
}

fn k_integer(order: i64, x: f64) -> Result<f64, ValueError> {
    if x <= 0.0 || x.is_nan() {
        return Err(ValueError::InvalidArgument("must be positive".into()));
    }
    let magnitude = order.unsigned_abs() as usize;
    let (k0, k1) = k0_k1(x)?;
    match magnitude {
        0 => Ok(k0),
        1 => Ok(k1),
        _ => {
            let mut prev = k0;
            let mut curr = k1;
            for k in 1..magnitude {
                let next = prev + (2.0 * k as f64 / x) * curr;
                if !next.is_finite() {
                    return Err(ValueError::NonFiniteResult);
                }
                prev = curr;
                curr = next;
            }
            Ok(curr)
        }
    }
}

fn spherical_j(order: usize, x: f64) -> Result<f64, ValueError> {
    if x == 0.0 {
        return Ok(if order == 0 { 1.0 } else { 0.0 });
    }
    let ax = x.abs();
    let j0 = ax.sin() / ax;
    let j1 = ax.sin() / (ax * ax) - ax.cos() / ax;
    if !j0.is_finite() || !j1.is_finite() {
        return Err(ValueError::NonFiniteResult);
    }
    let value = if order == 0 {
        j0
    } else if order == 1 {
        j1
    } else if order as f64 <= ax {
        let mut prev = j0;
        let mut curr = j1;
        for k in 1..order {
            let next = ((2 * k + 1) as f64 / ax) * curr - prev;
            if !next.is_finite() {
                return Err(ValueError::NonFiniteResult);
            }
            prev = curr;
            curr = next;
        }
        curr
    } else {
        let cap = order.max(ax.ceil() as usize).max(1) + 40;
        if cap > MAX_ORDER as usize + 80 {
            return Err(ValueError::InvalidArgument("order is too large".into()));
        }
        let mut f = vec![0.0_f64; cap + 2];
        f[cap] = 1.0;
        for k in (1..=cap).rev() {
            let kf = k as f64;
            f[k - 1] = ((2.0 * kf + 1.0) / ax) * f[k] - f[k + 1];
            if !f[k - 1].is_finite() {
                return Err(ValueError::NonFiniteResult);
            }
        }
        let (anchor, scale_index) = if j0.abs() >= j1.abs() {
            (j0, 0)
        } else {
            (j1, 1)
        };
        let divisor = f[scale_index];
        if divisor == 0.0 || !divisor.is_finite() {
            return Err(ValueError::NonFiniteResult);
        }
        f[order] * (anchor / divisor)
    };
    let signed = if x < 0.0 && order % 2 == 1 {
        -value
    } else {
        value
    };
    if signed.is_finite() {
        Ok(signed)
    } else {
        Err(ValueError::NonFiniteResult)
    }
}

fn spherical_y(order: usize, x: f64) -> Result<f64, ValueError> {
    if !x.is_finite() || x <= 0.0 {
        return Err(ValueError::InvalidArgument("must be positive".into()));
    }
    let y0 = -x.cos() / x;
    let y1 = -x.cos() / (x * x) - x.sin() / x;
    let value = match order {
        0 => y0,
        1 => y1,
        _ => {
            let mut prev = y0;
            let mut curr = y1;
            for k in 1..order {
                let next = ((2 * k + 1) as f64 / x) * curr - prev;
                if !next.is_finite() {
                    return Err(ValueError::NonFiniteResult);
                }
                prev = curr;
                curr = next;
            }
            curr
        }
    };
    if value.is_finite() {
        Ok(value)
    } else {
        Err(ValueError::NonFiniteResult)
    }
}

fn parse_order(name: &str, value: &Value, min: i64) -> Result<i64, ValueError> {
    integer_arg(value, name, min, MAX_ORDER)
}

fn single_real(name: &str, args: &[Value]) -> Result<f64, ValueError> {
    match args {
        [value] => real_arg(value),
        _ => Err(wrong_arity(name, "1", args.len())),
    }
}

fn order_pair(name: &str, args: &[Value]) -> Result<(i64, f64), ValueError> {
    let (order_value, x_value) = two_args(name, args)?;
    let order = parse_order(name, order_value, -MAX_ORDER)?;
    let x = real_arg(x_value)?;
    Ok((order, x))
}

fn order_pair_nonnegative(name: &str, args: &[Value]) -> Result<(usize, f64), ValueError> {
    let (order_value, x_value) = two_args(name, args)?;
    let order = parse_order(name, order_value, 0)?;
    let x = real_arg(x_value)?;
    Ok((order as usize, x))
}

/// Dispatch Bessel and spherical Bessel functions.
pub(crate) fn dispatch(name: &str, args: &[Value]) -> Option<Result<Value, ValueError>> {
    let result = match name {
        "j0" => single_real("J0", args)
            .and_then(|x| j0_j1(x).map(|p| p.0))
            .and_then(finite_result),
        "j1" => single_real("J1", args)
            .and_then(|x| j0_j1(x).map(|p| p.1))
            .and_then(finite_result),
        "jn" => order_pair("Jn", args)
            .and_then(|(n, x)| j_integer(n, x))
            .and_then(finite_result),
        "y0" => single_real("Y0", args)
            .and_then(|x| y0_y1(x).map(|p| p.0))
            .and_then(finite_result),
        "y1" => single_real("Y1", args)
            .and_then(|x| y0_y1(x).map(|p| p.1))
            .and_then(finite_result),
        "yn" => order_pair("Yn", args)
            .and_then(|(n, x)| y_integer(n, x))
            .and_then(finite_result),
        "i0" => single_real("I0", args)
            .and_then(|x| i0_i1(x).map(|p| p.0))
            .and_then(finite_result),
        "i1" => single_real("I1", args)
            .and_then(|x| i0_i1(x).map(|p| p.1))
            .and_then(finite_result),
        "in" => order_pair("In", args)
            .and_then(|(n, x)| i_integer(n, x))
            .and_then(finite_result),
        "k0" => single_real("K0", args)
            .and_then(|x| k0_k1(x).map(|p| p.0))
            .and_then(finite_result),
        "k1" => single_real("K1", args)
            .and_then(|x| k0_k1(x).map(|p| p.1))
            .and_then(finite_result),
        "kn" => order_pair("Kn", args)
            .and_then(|(n, x)| k_integer(n, x))
            .and_then(finite_result),
        "js" => order_pair_nonnegative("js", args)
            .and_then(|(n, x)| spherical_j(n, x))
            .and_then(finite_result),
        "ys" => order_pair_nonnegative("ys", args)
            .and_then(|(n, x)| spherical_y(n, x))
            .and_then(finite_result),
        _ => return None,
    };
    Some(result)
}
