//! Exponential, logarithmic, trigonometric, Fresnel and elliptic integrals,
//! zeta functions, polylogarithms and the Lambert W function.
//!
//! The definitions and branch cuts are those of the symbolic functions of the
//! same names in Mathcad; the methods are series, continued fractions and
//! asymptotic expansions from the NIST DLMF (chapters 4, 6, 7, 19 and 25).

use std::f64::consts::{EULER_GAMMA, PI};

use super::complex::{C, I, c, r};
use super::special::gamma_number;
use crate::error::ValueError;
use crate::numeric::Number;

const EPS: f64 = 1e-17;

type Special = Result<C, ValueError>;

fn finite(value: C) -> Special {
    if value.is_finite() {
        Ok(value)
    } else {
        Err(ValueError::NonFiniteResult)
    }
}

fn gamma(z: C) -> Special {
    Ok(gamma_number(z.number()?)?.into())
}

// ---------------------------------------------------------------------------
// Exponential integral
// ---------------------------------------------------------------------------

/// `∑ z^k/(k·k!)`, the entire part of the exponential integral.
fn entire_part(z: C) -> C {
    let (mut term, mut sum) = (r(1.0), r(0.0));
    for k in 1..1000 {
        term = (term * z).scale(1.0 / f64::from(k));
        let change = term.scale(1.0 / f64::from(k));
        sum = sum + change;
        if change.abs() < EPS * sum.abs() {
            break;
        }
    }
    sum
}

/// `E1(z)` with the cut along the negative real axis, continued from above.
fn e1(z: C) -> C {
    let near_cut = z.re < 0.0 && z.im.abs() < 0.6 * z.re.abs();
    if z.abs() < 2.0 || near_cut && z.abs() < 40.0 {
        return r(-EULER_GAMMA) - z.ln() - entire_part(-z);
    }
    if near_cut {
        // The series of the cut side; the jump is far below its rounding error.
        let (mut term, mut sum) = (r(1.0), r(1.0));
        for k in 1..200 {
            let next = term.scale(-f64::from(k)) / z;
            if next.abs() >= term.abs() || next.abs() < EPS {
                break;
            }
            term = next;
            sum = sum + term;
        }
        let jump = if z.im == 0.0 { c(0.0, -PI) } else { r(0.0) };
        return (-z).exp() * sum / z + jump;
    }
    (-z).exp() * fraction(z, 1.0)
}

/// Lentz evaluation of `E_n(z)·e^z`.
fn fraction(z: C, n: f64) -> C {
    let mut b = z + r(n);
    let mut upper = r(1e200);
    let mut lower = r(1.0) / b;
    let mut value = lower;
    for k in 1..100_000 {
        let k = f64::from(k);
        let a = -k * (n - 1.0 + k);
        b = b + r(2.0);
        lower = r(1.0) / (b + lower.scale(a));
        upper = b + r(a) / upper;
        let change = upper * lower;
        value = value * change;
        if (change - r(1.0)).abs() < 1e-16 {
            break;
        }
    }
    value
}

/// Exponential integral `Ei(z)`, the principal value on the real axis.
pub(crate) fn exponential_integral(z: C) -> Special {
    if z == r(0.0) {
        return Err(ValueError::NonFiniteResult);
    }
    if z.im == 0.0 {
        return finite(r(-e1(-z).re));
    }
    let turn = if z.im > 0.0 { PI } else { -PI };
    finite((c(0.0, turn) - e1(-z)).without_noise())
}

/// Generalised exponential integral `Ei(n, z) = ∫₁^∞ e^(-z·t)/t^n dt`.
pub(crate) fn exponential_integral_of_order(n: f64, z: C) -> Special {
    if n.fract() != 0.0 || n.abs() > 100_000.0 {
        return Err(ValueError::InvalidArgument(
            "the order of Ei must be an integer".into(),
        ));
    }
    if z == r(0.0) {
        return if n > 1.0 {
            Ok(r(1.0 / (n - 1.0)))
        } else {
            Err(ValueError::NonFiniteResult)
        };
    }
    let decay = (-z).exp();
    if n <= 0.0 {
        // E₀ = e^(-z)/z, and going down: E_(n-1) = (e^(-z) + (1 - n)·E_n)/z.
        let mut value = decay / z;
        for k in 1..=(-n) as u32 {
            value = (decay + value.scale(f64::from(k))) / z;
        }
        return finite(value);
    }
    if n > 1.0 && z.re >= 0.0 && z.abs() > 1.0 {
        return finite((decay * fraction(z, n)).without_noise());
    }
    let mut value = e1(z);
    if n > 1.0 {
        if z.abs() <= 1.0 {
            return finite(small_order_series(n, z));
        }
        for k in 1..n as u32 {
            value = (decay - z * value).scale(1.0 / f64::from(k));
        }
    }
    finite(value.without_noise())
}

/// `E_n(z)` for `|z| ≤ 1`, where the recurrence loses digits.
fn small_order_series(n: f64, z: C) -> C {
    let last = n as u32 - 1;
    let harmonic: f64 = (1..=last).map(|k| 1.0 / f64::from(k)).sum();
    let (mut term, mut sum) = (r(1.0), r(0.0));
    for k in 0..200 {
        if k > 0 {
            term = (term * -z).scale(1.0 / f64::from(k));
        }
        let change = if k == last {
            term * (r(harmonic - EULER_GAMMA) - z.ln())
        } else {
            term.scale(-1.0 / (f64::from(k) - f64::from(last)))
        };
        sum = sum + change;
        if k > last && change.abs() < EPS * sum.abs() || !term.is_finite() {
            break;
        }
    }
    sum
}

/// Logarithmic integral `li(z) = Ei(ln z)`.
pub(crate) fn logarithmic_integral(z: C) -> Special {
    if z == r(0.0) {
        return Ok(z);
    }
    exponential_integral(z.ln())
}

/// Offset logarithmic integral `Li(z) = li(z) - li(2)`.
pub(crate) fn offset_logarithmic_integral(z: C) -> Special {
    const LI_2: f64 = 1.045_163_780_117_493;
    Ok(logarithmic_integral(z)? - r(LI_2))
}

// ---------------------------------------------------------------------------
// Sine and cosine integrals
// ---------------------------------------------------------------------------

/// `Si(z)`, or `Shi(z)` when `hyperbolic`.
pub(crate) fn sine_integral(z: C, hyperbolic: bool) -> Special {
    if hyperbolic && z.im == 0.0 && z.re.abs() >= 2.0 {
        let x = z.re.abs();
        let value = -(e1(r(-x)).re - e1(r(x)).re) / 2.0;
        return finite(r(value.copysign(z.re)));
    }
    let sign = if hyperbolic { 1.0 } else { -1.0 };
    if z.abs() < 4.0 {
        let square = (z * z).scale(sign);
        let (mut term, mut sum) = (z, z);
        for k in 1..100 {
            let n = f64::from(2 * k);
            term = (term * square).scale(1.0 / (n * (n + 1.0)));
            let change = term.scale(1.0 / (n + 1.0));
            sum = sum + change;
            if change.abs() < EPS * sum.abs() {
                break;
            }
        }
        return Ok(sum);
    }
    if hyperbolic {
        // Shi(z) = -i·Si(i·z)
        let value = sine_integral(I * z, false)?;
        return Ok(c(value.im, -value.re));
    }
    if z.re < 0.0 {
        return Ok(-sine_integral(-z, false)?);
    }
    if z.im == 0.0 {
        return Ok(r(PI / 2.0 + e1(I * z).im));
    }
    if z.re == 0.0 {
        return Ok(c(0.0, sine_integral(r(z.im), true)?.re));
    }
    let difference = e1(I * z) - e1(-I * z);
    finite((c(difference.im / 2.0 + PI / 2.0, -difference.re / 2.0)).without_noise())
}

/// `Ci(z)`, or `Chi(z)` when `hyperbolic`.
pub(crate) fn cosine_integral(z: C, hyperbolic: bool) -> Special {
    if z == r(0.0) {
        return Err(ValueError::NonFiniteResult);
    }
    if z.im == 0.0 && z.re < 0.0 {
        return Ok(cosine_integral(-z, hyperbolic)? + c(0.0, PI));
    }
    if hyperbolic && z.im == 0.0 && z.re >= 2.0 {
        return finite(r(-(e1(-z).re + e1(z).re) / 2.0));
    }
    if z.abs() < 4.0 {
        let square = (z * z).scale(if hyperbolic { 1.0 } else { -1.0 });
        let (mut term, mut sum) = (r(1.0), r(0.0));
        for k in 1..100 {
            let n = f64::from(2 * k);
            term = (term * square).scale(1.0 / (n * (n - 1.0)));
            let change = term.scale(1.0 / n);
            sum = sum + change;
            if change.abs() < EPS * sum.abs() {
                break;
            }
        }
        return Ok(r(EULER_GAMMA) + z.ln() + sum);
    }
    if hyperbolic {
        let turned = I * z;
        return Ok(cosine_integral(turned, false)? + z.ln() - turned.ln());
    }
    if z.re < 0.0 {
        let turn = if z.im < 0.0 { -PI } else { PI };
        return Ok(cosine_integral(-z, false)? + c(0.0, turn));
    }
    if z.im == 0.0 {
        return Ok(r(-e1(I * z).re));
    }
    if z.re == 0.0 {
        // On the imaginary axis one term lies on the cut of E1.
        let y = z.im.abs();
        let value = -(e1(r(-y)).re + e1(r(y)).re) / 2.0;
        return finite(c(value, (PI / 2.0).copysign(z.im)));
    }
    finite((e1(I * z) + e1(-I * z)).scale(-0.5).without_noise())
}

// ---------------------------------------------------------------------------
// Fresnel integrals
// ---------------------------------------------------------------------------

/// Error function of a complex number.
pub(crate) fn erf_complex(z: C) -> C {
    if z.re < 0.0 {
        return -erf_complex(-z);
    }
    let square = z * z;
    let two_over_root = 2.0 / PI.sqrt();
    if square.re < 0.0 && z.abs() < 5.5 {
        // All terms point the same way.
        let (mut term, mut sum) = (z, z);
        for k in 1..500 {
            term = -(term * square).scale(1.0 / f64::from(k));
            let change = term.scale(1.0 / f64::from(2 * k + 1));
            sum = sum + change;
            if change.abs() < EPS * sum.abs() {
                break;
            }
        }
        return sum.scale(two_over_root);
    }
    if z.abs() < 3.0 {
        let (mut term, mut sum) = (z, z);
        for k in 1..500 {
            term = (term * square).scale(2.0 / f64::from(2 * k + 1));
            sum = sum + term;
            if term.abs() < EPS * sum.abs() {
                break;
            }
        }
        return ((-square).exp() * sum).scale(two_over_root);
    }
    if square.re < 0.0 {
        let step = r(-0.5) / square;
        let (mut term, mut sum) = (r(1.0), r(1.0));
        for k in 1..60 {
            let next = term * step.scale(f64::from(2 * k - 1));
            if next.abs() >= term.abs() || next.abs() < EPS {
                break;
            }
            term = next;
            sum = sum + term;
        }
        return r(1.0) - (-square).exp() * sum / z.scale(PI.sqrt());
    }
    // erfc(z) = e^(-z²)/√π · 1/(z + (1/2)/(z + 1/(z + (3/2)/(z + …))))
    let steps = 60 + (400.0 / z.abs()) as u32;
    let mut tail = z;
    for k in (1..=steps).rev() {
        tail = z + r(f64::from(k) / 2.0) / tail;
    }
    r(1.0) - (-square).exp() / tail.scale(PI.sqrt())
}

/// `FresnelC(z)`, or `FresnelS(z)` when `sine`.
pub(crate) fn fresnel(z: C, sine: bool) -> Special {
    let half = PI.sqrt() / 2.0;
    if z.abs() < 0.5 {
        let fourth = z.powi(4).scale(-(PI / 2.0).powi(2));
        let mut term = if sine { z.powi(3).scale(PI / 2.0) } else { z };
        let first = if sine { 1 } else { 0 };
        let mut sum = term.scale(1.0 / f64::from(2 * first + 1));
        for k in 1..60 {
            let n = f64::from(2 * k + first);
            term = (term * fourth).scale(1.0 / (n * (n - 1.0)));
            let change = term.scale(1.0 / (2.0 * n + 1.0));
            sum = sum + change;
            if change.abs() < EPS * sum.abs() {
                break;
            }
        }
        return Ok(sum);
    }
    if z.im == 0.0 {
        // C(x) + i·S(x) = (1 + i)/2 · erf(√π/2·(1 - i)·x)
        let sum = c(0.5, 0.5) * erf_complex(c(half * z.re, -half * z.re));
        return finite(r(if sine { sum.im } else { sum.re }));
    }
    let plus = c(0.5, 0.5) * erf_complex(z * c(half, -half));
    let minus = c(0.5, -0.5) * erf_complex(z * c(half, half));
    finite(
        if sine {
            (plus - minus).scale(0.5) * -I
        } else {
            (plus + minus).scale(0.5)
        }
        .without_noise(),
    )
}

// ---------------------------------------------------------------------------
// Zeta function and polylogarithm
// ---------------------------------------------------------------------------

/// `B₂ₖ/(2k)!`
const BERNOULLI: [f64; 15] = [
    0.083_333_333_333_333_33,
    -0.001_388_888_888_888_889,
    3.306_878_306_878_307e-5,
    -8.267_195_767_195_767e-7,
    2.087_675_698_786_81e-8,
    -5.284_190_138_687_493e-10,
    1.338_253_653_068_468e-11,
    -3.389_680_296_322_583e-13,
    8.586_062_056_277_845e-15,
    -2.174_868_698_558_062e-16,
    5.509_002_828_360_23e-18,
    -1.395_446_468_581_252_3e-19,
    3.534_707_039_629_467e-21,
    -8.953_517_427_037_547e-23,
    2.267_952_452_337_683e-24,
];

/// Hurwitz zeta function `∑ (k + a)^(-s)` for `Re a > 0`, by Euler–Maclaurin
/// summation.
fn hurwitz_zeta(s: C, a: C) -> C {
    let direct = 15 + (s.im.abs() / 2.0).ceil().min(100_000.0) as u32;
    let mut sum = r(0.0);
    for k in 0..direct {
        sum = sum + (a + r(f64::from(k))).powc(-s);
    }
    let edge = a + r(f64::from(direct));
    let power = edge.powc(-s);
    sum = sum + power * edge / (s - r(1.0)) + power.scale(0.5);
    let mut factor = s * power / edge;
    let step = r(1.0) / (edge * edge);
    for (k, bernoulli) in BERNOULLI.iter().enumerate() {
        let change = factor.scale(*bernoulli);
        sum = sum + change;
        if change.abs() < EPS * sum.abs() {
            break;
        }
        let k = 2.0 * k as f64;
        factor = factor * (s + r(k + 1.0)) * (s + r(k + 2.0)) * step;
    }
    sum
}

/// Riemann zeta function.
pub(crate) fn zeta(s: C) -> Special {
    if s == r(1.0) {
        return Err(ValueError::NonFiniteResult);
    }
    if s.im == 0.0 && s.re < 0.0 && s.re % 2.0 == 0.0 {
        return Ok(r(0.0));
    }
    if s.re < -1.0 {
        // ζ(s) = 2^s·π^(s-1)·sin(πs/2)·Γ(1-s)·ζ(1-s)
        let mirror = r(1.0) - s;
        let turn = s.scale(PI / 2.0);
        let sine = if s.im == 0.0 {
            r(turn.re.sin())
        } else {
            let wave = I * turn;
            (wave.exp() - (-wave).exp()) * c(0.0, -0.5)
        };
        let factor = r(2.0).powc(s) * r(PI).powc(s - r(1.0));
        return finite(factor * sine * gamma(mirror)? * hurwitz_zeta(mirror, r(1.0)));
    }
    finite(hurwitz_zeta(s, r(1.0)))
}

/// Polygamma function `Ψ⁽ⁿ⁾(z)` for `n ≥ 1`.
pub(crate) fn polygamma(n: u32, z: C) -> Special {
    let order = f64::from(n);
    let s = r(order + 1.0);
    // Move the argument to the right of 1, where the sum is accurate.
    let mut at = z;
    let mut sum = r(0.0);
    let mut steps = 0;
    while at.re < 1.0 {
        if at == r(0.0) || steps > 1_000_000 {
            return Err(ValueError::NonFiniteResult);
        }
        sum = sum + at.powi(-(n as i32) - 1);
        at = at + r(1.0);
        steps += 1;
    }
    sum = sum + hurwitz_zeta(s, at);
    let size = gamma(s)?;
    let sign = if n % 2 == 1 { 1.0 } else { -1.0 };
    finite((sum * size).scale(sign))
}

/// Polylogarithm `Li_n(z)` of integer order.
pub(crate) fn polylogarithm(n: i64, z: C) -> Special {
    if !(-60..=10_000).contains(&n) {
        return Err(ValueError::InvalidArgument(
            "the order of polylog must lie between -60 and 10000".into(),
        ));
    }
    if z == r(0.0) {
        return Ok(z);
    }
    if n <= 0 {
        return finite(rational_polylogarithm(n.unsigned_abs() as usize, z));
    }
    if z == r(1.0) {
        return if n == 1 {
            Err(ValueError::NonFiniteResult)
        } else {
            zeta(r(n as f64))
        };
    }
    if n == 1 {
        return finite(-(r(1.0) - z).ln());
    }
    let order = n as i32;
    let size = z.abs();
    if size <= 0.5 || n > 60 && size <= 1.0 {
        let (mut power, mut sum) = (r(1.0), r(0.0));
        for k in 1..2000 {
            power = power * z;
            let change = power.scale(f64::from(k).powi(-order));
            sum = sum + change;
            if change.abs() < EPS * sum.abs() {
                break;
            }
        }
        return finite(sum);
    }
    if size >= 2.0 {
        let inner = polylogarithm(n, r(1.0) / z)?;
        let inner = if n % 2 == 0 { -inner } else { inner };
        // ln(-z), from above for the cut z > 1.
        let log = if z.im == 0.0 && z.re > 0.0 {
            c(size.ln(), PI)
        } else {
            (-z).ln()
        };
        // Li(z) ± Li(1/z) = -2·∑ η(2k)·ln(-z)^(n - 2k)/(n - 2k)!
        let mut sum = r(0.0);
        let (mut power, mut left) = (r(1.0), n);
        let mut powers = vec![power];
        for k in 1..=order {
            power = (power * log).scale(1.0 / f64::from(k));
            powers.push(power);
        }
        while left >= 0 {
            let twice = (n - left) as f64;
            let eta = match twice {
                0.0 => 0.5,
                _ => (1.0 - (1.0 - twice).exp2()) * hurwitz_zeta(r(twice), r(1.0)).re,
            };
            sum = sum + powers[left as usize].scale(2.0 * eta);
            left -= 2;
        }
        return finite((inner - sum).without_noise());
    }
    // Expansion around z = 1 in powers of ln z.
    let log = z.ln();
    let mut term = r(1.0);
    let mut sum = r(0.0);
    let last = n - 1;
    let mut before = f64::INFINITY;
    for k in 0..200i64 {
        if k > 0 {
            term = (term * log).scale(1.0 / k as f64);
        }
        let factor = if k == last {
            let harmonic: f64 = (1..=last).map(|k| 1.0 / k as f64).sum();
            // ln(-ln z), from below the cut.
            let angle = if log.im == 0.0 && log.re > 0.0 {
                PI
            } else {
                (-log).arg()
            };
            r(harmonic) - c(log.abs().ln(), angle)
        } else {
            zeta(r((n - k) as f64))?
        };
        let change = term * factor;
        sum = sum + change;
        // Every second value of the zeta function is zero.
        let largest = change.abs();
        if k > last && largest.max(before) < EPS * sum.abs() {
            break;
        }
        before = largest;
    }
    finite(sum.without_noise())
}

/// `Li_(-n)(z)`, a rational function.
fn rational_polylogarithm(n: usize, z: C) -> C {
    // ∑ k!·S(n + 1, k + 1)·(z/(1 - z))^(k + 1) with alternating signs is
    // replaced by the Eulerian numbers, which are all positive.
    if n == 0 {
        return z / (r(1.0) - z);
    }
    let mut eulerian = vec![1.0];
    for row in 2..=n {
        let next: Vec<f64> = (0..row)
            .map(|k| {
                let same = eulerian.get(k).copied().unwrap_or(0.0) * (k as f64 + 1.0);
                let before = if k > 0 { eulerian[k - 1] } else { 0.0 };
                same + before * (row - k) as f64
            })
            .collect();
        eulerian = next;
    }
    let sum = eulerian
        .iter()
        .rev()
        .fold(r(0.0), |sum, &number| sum * z + r(number));
    z * sum / (r(1.0) - z).powi(n as i32 + 1)
}

// ---------------------------------------------------------------------------
// Lambert W function
// ---------------------------------------------------------------------------

/// Branch `n` of the inverse of `w·e^w`.
pub(crate) fn lambert_w(branch: f64, z: C) -> Special {
    if branch.fract() != 0.0 || branch.abs() > 1e9 {
        return Err(ValueError::InvalidArgument(
            "the branch of LambertW must be an integer".into(),
        ));
    }
    if z == r(0.0) {
        return if branch == 0.0 {
            Ok(z)
        } else {
            Err(ValueError::NonFiniteResult)
        };
    }
    let edge = -(-1f64).exp();
    let real = z.im == 0.0
        && (branch == 0.0 && z.re >= edge || branch == -1.0 && (edge..0.0).contains(&z.re));
    // Distance from the branch point, where the function behaves like a root.
    let near = z.scale(1f64.exp()) + r(1.0);
    let touches = branch == 0.0 || branch == -1.0 && z.im >= 0.0 || branch == 1.0 && z.im < 0.0;
    let mut w = if touches && near.abs() < 0.3 {
        let p = near.scale(2.0).sqrt();
        let p = if branch == 0.0 { p } else { -p };
        if p.abs() < 1e-8 {
            return Ok(r(-1.0) + p);
        }
        r(-1.0) + p - (p * p).scale(1.0 / 3.0) + (p * p * p).scale(11.0 / 72.0)
    } else if branch == 0.0 && z.abs() < 3.0 {
        // Good enough for Halley's method over the whole disc.
        let log = (z + r(1.0)).ln();
        if (z + r(1.0)).abs() < 0.2 {
            c(0.3, 1.3f64.copysign(if z.im < 0.0 { -1.0 } else { 1.0 }))
        } else {
            log * (r(1.0) - (r(1.0) + log).ln() / (r(2.0) + log))
        }
    } else if real && z.re < 0.0 {
        let log = (-z.re).ln();
        r(log - (-log).ln())
    } else {
        let log = z.ln() + c(0.0, 2.0 * PI * branch);
        log - log.ln()
    };
    for _ in 0..100 {
        // Halley's method on w - z·e^(-w), which cannot overflow.
        let rest = w - z * (-w).exp();
        let slope = w + r(1.0);
        let change = rest / (slope - (w + r(2.0)) * rest / slope.scale(2.0));
        w = w - change;
        if change.abs() <= 1e-16 * w.abs() {
            break;
        }
    }
    finite(if real { r(w.re) } else { w.without_noise() })
}

// ---------------------------------------------------------------------------
// Elliptic integrals
// ---------------------------------------------------------------------------

/// Carlson's `R_F(x, y, z)`.
fn carlson_f(mut x: C, mut y: C, mut z: C) -> C {
    for _ in 0..200 {
        let mean = (x + y + z).scale(1.0 / 3.0);
        let (dx, dy) = (r(1.0) - x / mean, r(1.0) - y / mean);
        let dz = -(dx + dy);
        if dx.abs().max(dy.abs()).max(dz.abs()) < 1e-3 {
            let e2 = dx * dy - dz * dz;
            let e3 = dx * dy * dz;
            let series =
                r(1.0) - e2.scale(0.1) + e3.scale(1.0 / 14.0) + (e2 * e2).scale(1.0 / 24.0)
                    - (e2 * e3).scale(3.0 / 44.0);
            return series / mean.sqrt();
        }
        let (sx, sy, sz) = (x.sqrt(), y.sqrt(), z.sqrt());
        let shift = sx * (sy + sz) + sy * sz;
        x = (x + shift).scale(0.25);
        y = (y + shift).scale(0.25);
        z = (z + shift).scale(0.25);
    }
    r(f64::NAN)
}

/// Carlson's `R_C(x, y)` as a special case of `R_F`.
fn carlson_c(x: C, y: C) -> C {
    carlson_f(x, y, y)
}

/// Carlson's `R_J(x, y, z, p)`; `R_D(x, y, z)` is `R_J(x, y, z, z)`.
fn carlson_j(mut x: C, mut y: C, mut z: C, mut p: C) -> C {
    let mut sum = r(0.0);
    let mut factor = 1.0;
    for _ in 0..200 {
        let mean = (x + y + z + p.scale(2.0)).scale(0.2);
        let (dx, dy, dz) = (r(1.0) - x / mean, r(1.0) - y / mean, r(1.0) - z / mean);
        let dp = -(dx + dy + dz).scale(0.5);
        if dx.abs().max(dy.abs()).max(dz.abs()).max(dp.abs()) < 1e-3 {
            let pp = dp * dp;
            let e2 = dx * dy + dx * dz + dy * dz - pp.scale(3.0);
            let e3 = dx * dy * dz + (e2 * dp).scale(2.0) + (pp * dp).scale(4.0);
            let e4 = ((dx * dy * dz).scale(2.0) + e2 * dp + (pp * dp).scale(3.0)) * dp;
            let e5 = dx * dy * dz * pp;
            let series =
                r(1.0) - e2.scale(3.0 / 14.0) + e3.scale(1.0 / 6.0) + (e2 * e2).scale(9.0 / 88.0)
                    - e4.scale(3.0 / 22.0)
                    - (e2 * e3).scale(9.0 / 52.0)
                    + e5.scale(3.0 / 26.0);
            return sum + series.scale(factor) / (mean * mean.sqrt());
        }
        let (sx, sy, sz, sp) = (x.sqrt(), y.sqrt(), z.sqrt(), p.sqrt());
        let shift = sx * (sy + sz) + sy * sz;
        let d = (sp + sx) * (sp + sy) * (sp + sz);
        let e = (p - x) * (p - y) * (p - z) / (d * d);
        sum = sum + (carlson_c(r(1.0), r(1.0) + e) / d).scale(6.0 * factor);
        factor *= 0.25;
        x = (x + shift).scale(0.25);
        y = (y + shift).scale(0.25);
        z = (z + shift).scale(0.25);
        p = (p + shift).scale(0.25);
    }
    r(f64::NAN)
}

/// Elliptic integral of the first kind from 0 to `z`, with parameter `m`.
pub(crate) fn elliptic_f(z: C, m: C) -> Special {
    let square = z * z;
    let (x, y) = (r(1.0) - square, r(1.0) - m * square);
    if x == r(0.0) && y == r(0.0) {
        return Err(ValueError::NonFiniteResult);
    }
    finite((z * carlson_f(x, y, r(1.0))).without_noise())
}

/// Elliptic integral of the second kind from 0 to `z`, with parameter `m`.
pub(crate) fn elliptic_e(z: C, m: C) -> Special {
    if m == r(1.0) {
        // The integrand is 1.
        return Ok(z);
    }
    let square = z * z;
    let (x, y) = (r(1.0) - square, r(1.0) - m * square);
    let d = carlson_j(x, y, r(1.0), r(1.0));
    finite((z * carlson_f(x, y, r(1.0)) - (m * square * z * d).scale(1.0 / 3.0)).without_noise())
}

/// Elliptic integral of the third kind from 0 to `z`.
pub(crate) fn elliptic_pi(z: C, n: C, m: C) -> Special {
    let square = z * z;
    let (x, y) = (r(1.0) - square, r(1.0) - m * square);
    let p = r(1.0) - n * square;
    if p == r(0.0) || x == r(0.0) && y == r(0.0) {
        return Err(ValueError::NonFiniteResult);
    }
    let j = carlson_j(x, y, r(1.0), p);
    finite((z * carlson_f(x, y, r(1.0)) + (n * square * z * j).scale(1.0 / 3.0)).without_noise())
}

// ---------------------------------------------------------------------------
// Whole numbers
// ---------------------------------------------------------------------------

/// Beta function `Γ(x)·Γ(y)/Γ(x + y)`.
pub(crate) fn beta(x: Number, y: Number) -> Result<Number, ValueError> {
    if let (Number::Real(a), Number::Real(b)) = (x, y)
        && a > 0.0
        && b > 0.0
        && a + b > 100.0
    {
        use super::special::ln_gamma_pos_real as ln_gamma;
        return Number::real((ln_gamma(a)? + ln_gamma(b)? - ln_gamma(a + b)?).exp());
    }
    let sum = x.checked_add(y)?;
    let pole = |z: Number| z.is_real() && z.re() <= 0.0 && z.re().fract() == 0.0;
    if pole(sum) && !pole(x) && !pole(y) {
        return Number::real(0.0);
    }
    gamma_number(x)?
        .checked_mul(gamma_number(y)?)?
        .checked_div(gamma_number(sum)?)
}

/// Double factorial `n!!`.
pub(crate) fn double_factorial(n: f64) -> Result<f64, ValueError> {
    if n.fract() != 0.0 || n < -1.0 {
        return Err(ValueError::InvalidArgument(
            "fact2 needs an integer of -1 or more".into(),
        ));
    }
    if n > 400.0 {
        return Err(ValueError::NonFiniteResult);
    }
    let mut product = 1.0;
    let mut factor = n;
    while factor > 1.0 {
        product *= factor;
        factor -= 2.0;
    }
    if f64::is_finite(product) {
        Ok(product)
    } else {
        Err(ValueError::NonFiniteResult)
    }
}

/// Whether an integer is a prime number, by the Miller–Rabin test with bases
/// that decide every 64-bit number.
pub(crate) fn is_prime(n: u64) -> bool {
    const BASES: [u64; 12] = [2, 3, 5, 7, 11, 13, 17, 19, 23, 29, 31, 37];
    if n < 2 {
        return false;
    }
    if let Some(prime) = BASES.iter().find(|&&prime| n.is_multiple_of(prime)) {
        return n == *prime;
    }
    let times = |a: u64, b: u64| (u128::from(a) * u128::from(b) % u128::from(n)) as u64;
    let shift = (n - 1).trailing_zeros();
    BASES.iter().all(|&base| {
        let (mut power, mut square, mut left) = (1, base, (n - 1) >> shift);
        while left > 0 {
            if left & 1 == 1 {
                power = times(power, square);
            }
            square = times(square, square);
            left >>= 1;
        }
        if power == 1 || power == n - 1 {
            return true;
        }
        (1..shift).any(|_| {
            power = times(power, power);
            power == n - 1
        })
    })
}

/// The fraction a decimal number stands for, `None` if it is none with a
/// denominator of up to a million.
pub(crate) fn as_fraction(x: f64) -> Option<(f64, f64)> {
    let (mut before, mut now) = ((0.0, 1.0), (1.0, 0.0));
    let mut rest = x.abs();
    for _ in 0..40 {
        let whole = rest.floor();
        let next = (whole * now.0 + before.0, whole * now.1 + before.1);
        if next.1 > 1e6 || next.0 > 9e15 {
            return None;
        }
        (before, now) = (now, next);
        if (now.0 / now.1 - x.abs()).abs() <= 2.0 * f64::EPSILON * x.abs() {
            return Some((now.0.copysign(x), now.1));
        }
        rest = 1.0 / (rest - whole);
    }
    None
}
