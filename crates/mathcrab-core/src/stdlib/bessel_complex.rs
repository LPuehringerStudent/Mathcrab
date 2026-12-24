//! Bessel, Hankel, Airy and Kelvin functions of a complex argument, together
//! with their scaled versions.
//!
//! Everything rests on the modified functions `I` and `K` in the right half
//! plane. `K` comes from Temme's series near zero and from Steed's continued
//! fraction elsewhere, `I` from the ratio of two orders and the Wronskian.
//! The other functions and the left half plane follow from the connection
//! formulas (NIST DLMF, chapter 10 and section 9.6).

use std::f64::consts::PI;

use super::complex::{C, I, c, cis_pi, polar, r};
use crate::error::ValueError;

/// Coefficients of `1/Γ(1 + x)`.
const RECIPROCAL_GAMMA: [f64; 23] = [
    1.0,
    std::f64::consts::EULER_GAMMA,
    -0.655_878_071_520_253_9,
    -0.042_002_635_034_095_24,
    0.166_538_611_382_291_5,
    -0.042_197_734_555_544_34,
    -0.009_621_971_527_876_974,
    0.007_218_943_246_663_1,
    -0.001_165_167_591_859_065,
    -0.000_215_241_674_114_950_97,
    0.000_128_050_282_388_116_2,
    -2.013_485_478_078_824e-5,
    -1.250_493_482_142_670_7e-6,
    1.133_027_231_981_696e-6,
    -2.056_338_416_977_607e-7,
    6.116_095_104_481_416e-9,
    5.002_007_644_469_223e-9,
    -1.181_274_570_487_02e-9,
    1.043_426_711_691_100_5e-10,
    7.782_263_439_905_071e-12,
    -3.696_805_618_642_206e-12,
    5.100_370_287_454_476e-13,
    -2.058_326_053_566_507e-14,
];

const ITERATIONS: usize = 2_000_000;
/// Orders above this take too long and are of no practical use.
const MAX_ORDER: f64 = 100_000.0;
const EPS: f64 = 1e-17;

/// `I_ν(z)·e^(-z)` and `K_ν(z)·e^z`.
#[derive(Debug, Clone, Copy)]
struct Modified {
    i: C,
    k: C,
}

/// The modified functions for `ν ≥ 0` and `Re z ≥ 0`, `z ≠ 0`.
fn modified(order: f64, z: C) -> Result<Modified, ValueError> {
    if order > MAX_ORDER || !z.is_finite() {
        return Err(ValueError::NonFiniteResult);
    }
    if z.abs() > 1000.0 && order * order < z.abs() {
        return Ok(modified_far(order, z));
    }
    let steps = (order + 0.5).floor();
    let start = order - steps;
    let (mut k, mut next) = if z.abs() < 2.0 {
        temme(start, z)
    } else {
        steed(start, z)?
    };
    let two_over_z = r(2.0) / z;
    let mut current = start;
    for _ in 0..steps as usize {
        current += 1.0;
        let higher = next * two_over_z.scale(current) + k;
        (k, next) = (next, higher);
    }
    let i = if next.is_finite() {
        r(1.0) / (z * (next + ratio(order, z)? * k))
    } else {
        r(0.0)
    };
    Ok(Modified { i, k })
}

/// Asymptotic expansions for large `|z|`.
fn modified_far(order: f64, z: C) -> Modified {
    let mu = 4.0 * order * order;
    let mut term = r(1.0);
    let (mut same, mut alternating) = (r(1.0), r(1.0));
    let step = r(1.0) / z.scale(8.0);
    for k in 1..60 {
        let odd = f64::from(2 * k - 1);
        term = term * step.scale((mu - odd * odd) / f64::from(k));
        same = same + term;
        alternating = if k % 2 == 0 {
            alternating + term
        } else {
            alternating - term
        };
        if term.abs() < EPS {
            break;
        }
    }
    let root = z.sqrt();
    let turn = if z.im < 0.0 { -1.0 } else { 1.0 };
    let reflected = cis_pi(turn * (order + 0.5)) * z.scale(-2.0).exp() * same;
    Modified {
        i: (alternating + reflected).scale((2.0 * PI).sqrt().recip()) / root,
        k: same.scale((PI / 2.0).sqrt()) / root,
    }
}

/// `I_(ν+1)(z)/I_ν(z)` from its continued fraction.
fn ratio(order: f64, z: C) -> Result<C, ValueError> {
    const TINY: f64 = 1e-200;
    let two_over_z = r(2.0) / z;
    let mut value = r(TINY);
    let mut upper = value;
    let mut lower = r(0.0);
    for k in 1..ITERATIONS {
        let b = two_over_z.scale(order + k as f64);
        lower = b + lower;
        if lower.abs() < TINY {
            lower = r(TINY);
        }
        upper = b + r(1.0) / upper;
        if upper.abs() < TINY {
            upper = r(TINY);
        }
        lower = r(1.0) / lower;
        let change = upper * lower;
        value = value * change;
        if (change - r(1.0)).abs() < 1e-16 {
            // The first numerator is one as well, so nothing is left to scale.
            return Ok(value);
        }
    }
    Err(ValueError::NonFiniteResult)
}

/// Temme's series for `K_μ·e^z` and `K_(μ+1)·e^z` with `|μ| ≤ 1/2`.
fn temme(order: f64, z: C) -> (C, C) {
    let square = order * order;
    let (mut odd, mut even) = (0.0, 0.0);
    for k in (0..RECIPROCAL_GAMMA.len()).rev() {
        if k % 2 == 0 {
            even = even * square + RECIPROCAL_GAMMA[k];
        } else {
            odd = odd * square + RECIPROCAL_GAMMA[k];
        }
    }
    let (gam1, gam2) = (-odd, even);
    let angle = PI * order;
    let factor = if angle == 0.0 {
        1.0
    } else {
        angle / angle.sin()
    };
    let log = (r(2.0) / z).ln();
    let e = log.scale(order);
    let cosh = (e.exp() + (-e).exp()).scale(0.5);
    let sinhc = if e.abs() < 1e-3 {
        let square = e * e;
        r(1.0) + square.scale(1.0 / 6.0) + (square * square).scale(1.0 / 120.0)
    } else {
        (e.exp() - (-e).exp()).scale(0.5) / e
    };
    let mut f = (cosh.scale(gam1) + (sinhc * log).scale(gam2)).scale(factor);
    let power = e.exp();
    // 1/Γ(1 + μ) and 1/Γ(1 - μ).
    let mut p = power.scale(0.5 / (gam2 - order * gam1));
    let mut q = r(0.5) / power.scale(gam2 + order * gam1);
    let quarter = (z * z).scale(0.25);
    let mut weight = r(1.0);
    let (mut k0, mut k1) = (f, p);
    for step in 1..200 {
        let n = f64::from(step);
        f = (f.scale(n) + p + q).scale(1.0 / (n * n - square));
        weight = (weight * quarter).scale(1.0 / n);
        p = p.scale(1.0 / (n - order));
        q = q.scale(1.0 / (n + order));
        let change = weight * f;
        k0 = k0 + change;
        k1 = k1 + weight * (p - f.scale(n));
        if change.abs() < EPS * k0.abs() {
            break;
        }
    }
    let scale = z.exp();
    (k0 * scale, k1 * scale * (r(2.0) / z))
}

/// Steed's algorithm for `K_μ·e^z` and `K_(μ+1)·e^z` with `|μ| ≤ 1/2`.
fn steed(order: f64, z: C) -> Result<(C, C), ValueError> {
    let first = 0.25 - order * order;
    let mut b = (z + r(1.0)).scale(2.0);
    let mut d = r(1.0) / b;
    let mut delta = d;
    let mut h = d;
    let (mut q1, mut q2) = (r(0.0), r(1.0));
    let mut weight = first;
    let mut q = r(first);
    let mut a = -first;
    let mut sum = r(1.0) + q * delta;
    let mut settled = false;
    for step in 2..ITERATIONS {
        let n = step as f64;
        a -= 2.0 * (n - 1.0);
        weight = -a * weight / n;
        let new = (q1 - b * q2).scale(1.0 / a);
        (q1, q2) = (q2, new);
        q = q + new.scale(weight);
        b = b + r(2.0);
        d = r(1.0) / (b + d.scale(a));
        delta = (b * d - r(1.0)) * delta;
        h = h + delta;
        let change = q * delta;
        sum = sum + change;
        if change.abs() < EPS * sum.abs() {
            settled = true;
            break;
        }
    }
    if !settled {
        return Err(ValueError::NonFiniteResult);
    }
    let k0 = (r(PI / 2.0) / z).sqrt() / sum;
    let k1 = k0 * (r(order + 0.5) + z - h.scale(first)) / z;
    Ok((k0, k1))
}

/// A function of the Bessel family.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    J,
    Y,
    I,
    K,
    /// First Hankel function.
    H1,
    /// Second Hankel function.
    H2,
}

/// `J` and `H1` for `Im z ≥ 0` and `ν ≥ 0`, multiplied by `e^(-|Im z|)` and
/// `e^(-iz)`.
fn upper_half(order: f64, z: C) -> Result<(C, C), ValueError> {
    // -iz, with a real part that is exactly zero on the real axis.
    let w = c(z.im, -z.re);
    let Modified { i, k } = modified(order, w)?;
    let j = cis_pi(order / 2.0) * i * polar(1.0, -z.re);
    let h = cis_pi(-order / 2.0) * k * c(0.0, -2.0 / PI);
    Ok((j, h))
}

/// Value of a function of order `ν` at `z`, or its scaled version.
pub(crate) fn bessel(kind: Kind, order: f64, z: C, scaled: bool) -> Result<C, ValueError> {
    if !order.is_finite() || !z.is_finite() {
        return Err(ValueError::NonFiniteResult);
    }
    if z == r(0.0) {
        let regular = matches!(kind, Kind::J | Kind::I);
        return match order {
            0.0 if regular => Ok(r(1.0)),
            _ if regular && (order > 0.0 || order.fract() == 0.0) => Ok(r(0.0)),
            _ => Err(ValueError::DivisionByZero),
        };
    }
    let value = if order < 0.0 {
        negative_order(kind, -order, z, scaled)?
    } else {
        positive_order(kind, order, z, scaled)?
    };
    let value = value.without_noise();
    let real = z.im == 0.0
        && (order.fract() == 0.0 || z.re > 0.0)
        && (matches!(kind, Kind::J | Kind::I) || matches!(kind, Kind::Y | Kind::K) && z.re > 0.0);
    let value = if real { r(value.re) } else { value };
    if value.is_finite() {
        Ok(value)
    } else {
        Err(ValueError::NonFiniteResult)
    }
}

fn negative_order(kind: Kind, order: f64, z: C, scaled: bool) -> Result<C, ValueError> {
    let value = |kind| positive_order(kind, order, z, scaled);
    let turn = cis_pi(order);
    Ok(match kind {
        Kind::K => value(Kind::K)?,
        Kind::H1 => turn * value(Kind::H1)?,
        Kind::H2 => turn.conj() * value(Kind::H2)?,
        Kind::J if turn.im == 0.0 => value(Kind::J)?.scale(turn.re),
        Kind::J => value(Kind::J)?.scale(turn.re) - value(Kind::Y)?.scale(turn.im),
        Kind::Y if turn.re == 0.0 => value(Kind::J)?.scale(turn.im),
        Kind::Y if turn.im == 0.0 => value(Kind::Y)?.scale(turn.re),
        Kind::Y => value(Kind::J)?.scale(turn.im) + value(Kind::Y)?.scale(turn.re),
        Kind::I if turn.im == 0.0 => value(Kind::I)?,
        Kind::I => {
            // K carries another scale factor than I.
            let k = positive_order(Kind::K, order, z, true)?;
            let factor = -z - r(if scaled { z.re.abs() } else { 0.0 });
            value(Kind::I)? + (k * factor.exp()).scale(turn.im * 2.0 / PI)
        }
    })
}

fn positive_order(kind: Kind, order: f64, z: C, scaled: bool) -> Result<C, ValueError> {
    match kind {
        Kind::I | Kind::K => {
            let right = z.re >= 0.0;
            let w = if right { z } else { -z };
            let Modified { i, k } = modified(order, w)?;
            // Going around zero, from above on the negative axis.
            let turn = if z.im < 0.0 { -1.0 } else { 1.0 };
            Ok(if kind == Kind::I {
                let factor = c(if scaled { 0.0 } else { w.re }, w.im);
                let value = i * factor.exp();
                if right {
                    value
                } else {
                    value * cis_pi(turn * order)
                }
            } else {
                let scale = if scaled { z } else { r(0.0) };
                if right {
                    k * (scale - w).exp()
                } else {
                    cis_pi(-turn * order) * k * (scale - w).exp()
                        - i * (scale + w).exp() * c(0.0, turn * PI)
                }
            })
        }
        _ if z.im < 0.0 => {
            let mirrored = match kind {
                Kind::H1 => Kind::H2,
                Kind::H2 => Kind::H1,
                other => other,
            };
            Ok(positive_order(mirrored, order, z.conj(), scaled)?.conj())
        }
        _ => {
            let (j, h) = upper_half(order, z)?;
            let growth = r(z.im);
            let wave = I * z;
            Ok(match kind {
                Kind::J if scaled => j,
                Kind::J => j * growth.exp(),
                Kind::H1 if scaled => h,
                Kind::H1 => h * wave.exp(),
                Kind::H2 => {
                    let scale = if scaled { wave } else { r(0.0) };
                    j.scale(2.0) * (scale + growth).exp() - h * (scale + wave).exp()
                }
                _ => {
                    let scale = r(if scaled { -z.im } else { 0.0 });
                    let sum = h * (scale + wave).exp() - j * (scale + growth).exp();
                    c(sum.im, -sum.re)
                }
            })
        }
    }
}

/// Spherical Bessel function of the first (`J`) or second (`Y`) kind.
pub(crate) fn spherical(kind: Kind, order: f64, z: C) -> Result<C, ValueError> {
    if z == r(0.0) {
        return match (kind, order) {
            (Kind::J, 0.0) => Ok(r(1.0)),
            (Kind::J, order) if order > 0.0 => Ok(r(0.0)),
            _ => Err(ValueError::DivisionByZero),
        };
    }
    let value = bessel(kind, order + 0.5, z, false)?;
    Ok((value * r((PI / 2.0).sqrt()) / z.sqrt()).without_noise())
}

/// Kelvin functions `ber` and `bei` as `ber + i·bei`.
pub(crate) fn kelvin(order: u32, x: f64) -> Result<C, ValueError> {
    let half = std::f64::consts::FRAC_1_SQRT_2;
    bessel(Kind::J, f64::from(order), c(-x * half, x * half), false)
}

/// `Ai(z)·e^ζ` and `Ai'(z)·e^ζ` for `z = radius·e^(i·angle)` with
/// `ζ = 2/3·z^(3/2)`, together with `ζ`.
fn airy_first(radius: f64, angle: f64) -> Result<(C, C, C), ValueError> {
    let size = 2.0 / 3.0 * radius * radius.sqrt();
    let turn = 1.5 * angle;
    let z = polar(radius, angle);
    let zeta = polar(size, turn);
    let order = |order: f64| -> Result<C, ValueError> {
        if turn.abs() <= PI / 2.0 {
            return Ok(modified(order, zeta)?.k);
        }
        let side = turn.signum();
        let w = polar(size, turn - side * PI);
        let w = c(w.re.max(0.0), w.im);
        let Modified { i, k } = modified(order, w)?;
        Ok(cis_pi(-side * order) * k * w.scale(-2.0).exp() - i * c(0.0, side * PI))
    };
    let root = polar((radius / 3.0).sqrt(), angle / 2.0);
    let value = root * order(1.0 / 3.0)?.scale(1.0 / PI);
    let slope = (z * order(2.0 / 3.0)?).scale(-1.0 / (PI * 3f64.sqrt()));
    Ok((value, slope, zeta))
}

/// Airy function of the first or `second` kind, or its `derivative`.
pub(crate) fn airy(second: bool, derivative: bool, z: C, scaled: bool) -> Result<C, ValueError> {
    if z == r(0.0) {
        return Ok(r(match (second, derivative) {
            (false, false) => 0.355_028_053_887_817_2,
            (false, true) => -0.258_819_403_792_806_8,
            (true, false) => 0.614_926_627_446_000_7,
            (true, true) => 0.448_288_357_353_826_4,
        }));
    }
    let (radius, angle) = (z.abs(), z.arg());
    let pick = |(value, slope, zeta): (C, C, C)| (if derivative { slope } else { value }, zeta);
    let real = z.im == 0.0;
    let value = if second {
        let growth = if scaled {
            (2.0 / 3.0 * radius * radius.sqrt() * (1.5 * angle).cos()).abs()
        } else {
            0.0
        };
        let mut sum = r(0.0);
        for side in [-1.0, 1.0] {
            let mut turned = angle + side * 2.0 * PI / 3.0;
            if turned.abs() > PI {
                turned -= turned.signum() * 2.0 * PI;
            }
            let (value, zeta) = pick(airy_first(radius, turned)?);
            let phase = if derivative { 5.0 / 6.0 } else { 1.0 / 6.0 };
            sum = sum + cis_pi(side * phase) * value * (-zeta - r(growth)).exp();
        }
        sum
    } else {
        let (value, zeta) = pick(airy_first(radius, angle)?);
        if real && z.re < 0.0 && scaled {
            // Mathcad scales the oscillating part by the real part of e^ζ.
            r((value * (-zeta).exp()).re * zeta.exp().re)
        } else if scaled {
            value
        } else {
            value * (-zeta).exp()
        }
    };
    let value = if real {
        r(value.re)
    } else {
        value.without_noise()
    };
    if value.is_finite() {
        Ok(value)
    } else {
        Err(ValueError::NonFiniteResult)
    }
}
