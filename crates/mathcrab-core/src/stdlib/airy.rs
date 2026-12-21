//! Airy functions Ai, Bi and their first derivatives.

use std::f64::consts::PI;

use crate::error::ValueError;
use crate::value::Value;

use super::helpers::{finite_result, one_arg, real_arg};

const AIRY_SWITCH: f64 = 7.5;
const AI_ZERO: f64 = 0.355_028_053_887_817_2;
const AI_PRIME_ZERO: f64 = -0.258_819_403_792_806_8;
const SQRT_3: f64 = 1.732_050_807_568_877_2;

fn airy_series(x: f64) -> Result<(f64, f64, f64, f64), ValueError> {
    let x3 = x * x * x;
    let mut sum_f = 1.0;
    let mut term_f = 1.0;
    let mut scale_f: f64 = 1.0;
    let mut deriv_f = 0.0;
    for k in 1..=300usize {
        let kf = k as f64;
        term_f *= x3 / ((3.0 * kf) * (3.0 * kf - 1.0));
        sum_f += term_f;
        scale_f = scale_f.max(term_f.abs());
        if x != 0.0 {
            deriv_f += (3.0 * kf) * term_f / x;
        }
        if k > 4 && term_f.abs() <= scale_f * 1e-17 {
            break;
        }
    }
    if !sum_f.is_finite() || !deriv_f.is_finite() {
        return Err(ValueError::NonFiniteResult);
    }

    let mut sum_g = x;
    let mut term_g = x;
    let mut scale_g: f64 = x.abs().max(1.0);
    let mut deriv_g = 1.0;
    for k in 1..=300usize {
        let kf = k as f64;
        term_g *= x3 / ((3.0 * kf + 1.0) * (3.0 * kf));
        sum_g += term_g;
        scale_g = scale_g.max(term_g.abs());
        if x != 0.0 {
            deriv_g += (3.0 * kf + 1.0) * term_g / x;
        }
        if k > 4 && term_g.abs() <= scale_g * 1e-17 {
            break;
        }
    }
    if !sum_g.is_finite() || !deriv_g.is_finite() {
        return Err(ValueError::NonFiniteResult);
    }

    let c1 = AI_ZERO;
    let c2 = -AI_PRIME_ZERO;
    let ai = c1 * sum_f - c2 * sum_g;
    let ai_prime = c1 * deriv_f - c2 * deriv_g;
    let bi = SQRT_3 * (c1 * sum_f + c2 * sum_g);
    let bi_prime = SQRT_3 * (c1 * deriv_f + c2 * deriv_g);
    if ai.is_finite() && ai_prime.is_finite() && bi.is_finite() && bi_prime.is_finite() {
        Ok((ai, bi, ai_prime, bi_prime))
    } else {
        Err(ValueError::NonFiniteResult)
    }
}

fn asympt_positive(x: f64) -> Result<(f64, f64, f64, f64), ValueError> {
    let zeta = 2.0 / 3.0 * x * x.sqrt();
    let mut u_plain = 0.0;
    let mut u_alt = 0.0;
    let mut v_plain = 0.0;
    let mut v_alt = 0.0;
    let mut term_u = 1.0;
    let mut previous = 1.0_f64;
    for k in 0..=120usize {
        if k > 0 {
            let kf = k as f64;
            let ratio = (6.0 * kf - 5.0) * (6.0 * kf - 3.0) * (6.0 * kf - 1.0)
                / ((2.0 * kf - 1.0) * 216.0 * kf * zeta);
            term_u *= ratio;
            if !term_u.is_finite() {
                break;
            }
            if k > 4 && term_u.abs() > previous {
                break;
            }
            previous = term_u.abs();
        }
        let kf = k as f64;
        let v_factor = if k == 0 {
            1.0
        } else {
            (6.0 * kf + 1.0) / (1.0 - 6.0 * kf)
        };
        let term_v = term_u * v_factor;
        let sign = if k % 2 == 0 { 1.0 } else { -1.0 };
        u_plain += term_u;
        u_alt += sign * term_u;
        v_plain += term_v;
        v_alt += sign * term_v;
    }
    let inv_pi = 1.0 / PI.sqrt();
    let x_quarter = x.sqrt().sqrt();
    let exp_neg = (-zeta).exp();
    let exp_pos = zeta.exp();
    if !exp_pos.is_finite() {
        return Err(ValueError::NonFiniteResult);
    }
    let ai = exp_neg / (2.0 * PI.sqrt() * x_quarter) * u_alt;
    let ai_prime = -x_quarter * exp_neg / (2.0 * PI.sqrt()) * v_alt;
    let bi = exp_pos * inv_pi / x_quarter * u_plain;
    let bi_prime = x_quarter * exp_pos * inv_pi * v_plain;
    if ai.is_finite() && ai_prime.is_finite() && bi.is_finite() && bi_prime.is_finite() {
        Ok((ai, bi, ai_prime, bi_prime))
    } else {
        Err(ValueError::NonFiniteResult)
    }
}

fn asympt_negative(t: f64) -> Result<(f64, f64, f64, f64), ValueError> {
    let zeta = 2.0 / 3.0 * t * t.sqrt();
    let mut even_u = 0.0;
    let mut odd_u = 0.0;
    let mut even_v = 0.0;
    let mut odd_v = 0.0;
    let mut term_u = 1.0;
    let mut previous = 1.0_f64;
    for k in 0..=120usize {
        if k > 0 {
            let kf = k as f64;
            let ratio = (6.0 * kf - 5.0) * (6.0 * kf - 3.0) * (6.0 * kf - 1.0)
                / ((2.0 * kf - 1.0) * 216.0 * kf * zeta);
            term_u *= ratio;
            if !term_u.is_finite() {
                break;
            }
            if k > 10 && term_u.abs() > previous {
                break;
            }
            previous = term_u.abs();
        }
        let kf = k as f64;
        let v_factor = if k == 0 {
            1.0
        } else {
            (6.0 * kf + 1.0) / (1.0 - 6.0 * kf)
        };
        let term_v = term_u * v_factor;
        let half_order = k / 2;
        let sign = if half_order % 2 == 0 { 1.0 } else { -1.0 };
        if k % 2 == 0 {
            even_u += sign * term_u;
            even_v += sign * term_v;
        } else {
            odd_u += sign * term_u;
            odd_v += sign * term_v;
        }
    }
    let phase = zeta - PI / 4.0;
    let (sin_phase, cos_phase) = phase.sin_cos();
    let t_quarter = t.sqrt().sqrt();
    let pref = 1.0 / (PI.sqrt() * t_quarter);
    let pref_d = t_quarter / PI.sqrt();
    let ai = pref * (cos_phase * even_u + sin_phase * odd_u);
    let bi = pref * (-sin_phase * even_u + cos_phase * odd_u);
    let ai_prime = pref_d * (sin_phase * even_v - cos_phase * odd_v);
    let bi_prime = pref_d * (cos_phase * even_v + sin_phase * odd_v);
    if ai.is_finite() && ai_prime.is_finite() && bi.is_finite() && bi_prime.is_finite() {
        Ok((ai, bi, ai_prime, bi_prime))
    } else {
        Err(ValueError::NonFiniteResult)
    }
}

fn airy_all(x: f64) -> Result<(f64, f64, f64, f64), ValueError> {
    if x.is_nan() || x.is_infinite() {
        return Err(ValueError::NonFiniteResult);
    }
    if x.abs() < AIRY_SWITCH {
        airy_series(x)
    } else if x > 0.0 {
        asympt_positive(x)
    } else {
        asympt_negative(-x)
    }
}

/// Dispatch Airy functions.
pub(crate) fn dispatch(name: &str, args: &[Value]) -> Option<Result<Value, ValueError>> {
    let selector = match name {
        "ai" => 0usize,
        "bi" => 1usize,
        "dai" => 2usize,
        "dbi" => 3usize,
        _ => return None,
    };
    let result = one_arg(name, args).and_then(|value| {
        let x = real_arg(value)?;
        let values = airy_all(x)?;
        finite_result([values.0, values.1, values.2, values.3][selector])
    });
    Some(result)
}
