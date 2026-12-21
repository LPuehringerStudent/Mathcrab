//! Unit-aware scalar root finding aligned with Mathcad Prime 12 `root`.
//!
//! - Four-argument `root(f, x, a, b)` (or the equivalent expression form) uses
//!   Brent's bracketed root finder (`zriddr`/`zbrent` reference semantics).
//! - Two-argument `root(f, x)` starts from the guess `x`, using a safeguarded
//!   secant iteration followed by Müller quadratic interpolation and a bracket
//!   expansion fallback with Brent's method.
//!
//! Values retain the physical dimension of the unknown (`x`, `a`, `b`), and
//! `TOL` tightens convergence bounds with deterministic iteration caps.

use crate::error::ValueError;
use crate::value::Value;

use super::{MAX_ROOT_ITERATIONS, ScalarMeta, real_si, value_from_real};

fn invalid_argument(message: impl Into<String>) -> ValueError {
    ValueError::InvalidArgument(message.into())
}

/// Effective root-finding tolerance derived from Mathcad `TOL`.
///
/// Mathcad's default `TOL` is `1e-3`; the solver uses a significantly tighter
/// internal stopping tolerance so returned roots are display-accurate while
/// still tightening further when the worksheet lowers `TOL`.
fn effective_x_tol(tol: f64) -> f64 {
    if !tol.is_finite() || tol <= 0.0 {
        return 1e-12;
    }
    (tol * 1e-9).clamp(1e-14, 1e-11)
}

fn eval_scalar_at<F>(f: &mut F, x: f64, meta: &ScalarMeta) -> Result<f64, ValueError>
where
    F: FnMut(Value) -> Result<Value, ValueError>,
{
    let sample = meta.to_value(x)?;
    let value = f(sample)?;
    real_si(&value, "a real scalar")
}

fn brent_core<F>(
    f: &mut F,
    mut a: f64,
    mut b: f64,
    mut fa: f64,
    mut fb: f64,
    tol: f64,
) -> Result<f64, ValueError>
where
    F: FnMut(f64) -> Result<f64, ValueError>,
{
    if !fa.is_finite() || !fb.is_finite() {
        return Err(ValueError::NonFiniteResult);
    }
    if fa == 0.0 {
        return Ok(a);
    }
    if fb == 0.0 {
        return Ok(b);
    }
    if (fa > 0.0 && fb > 0.0) || (fa < 0.0 && fb < 0.0) {
        return Err(invalid_argument("root must be bracketed"));
    }
    let mut c = a;
    let mut fc = fa;
    let mut d = b - a;
    let mut e = d;
    for _ in 0..MAX_ROOT_ITERATIONS {
        if (fb > 0.0 && fc > 0.0) || (fb < 0.0 && fc < 0.0) {
            c = a;
            fc = fa;
            d = b - a;
            e = d;
        }
        if fc.abs() < fb.abs() {
            let old_b = b;
            let old_fb = fb;
            let old_c = c;
            let old_fc = fc;
            a = old_b;
            fa = old_fb;
            b = old_c;
            fb = old_fc;
            c = old_b;
            fc = old_fb;
        }
        let tol1 = 2.0 * f64::EPSILON * b.abs() + 0.5 * tol;
        let xm = 0.5 * (c - b);
        if xm.abs() <= tol1 || fb == 0.0 {
            return Ok(b);
        }
        if e.abs() >= tol1 && fa.abs() > fb.abs() {
            let s = fb / fa;
            let (mut p, mut q) = if a == c {
                (2.0 * xm * s, 1.0 - s)
            } else {
                let q0 = fa / fc;
                let r = fb / fc;
                (
                    s * (2.0 * xm * q0 * (q0 - r) - (b - a) * (r - 1.0)),
                    (q0 - 1.0) * (r - 1.0) * (s - 1.0),
                )
            };
            if p > 0.0 {
                q = -q;
            }
            p = p.abs();
            let min1 = 3.0 * xm * q - (tol1 * q).abs();
            let min2 = (e * q).abs();
            if 2.0 * p < min1.min(min2) {
                e = d;
                d = p / q;
            } else {
                d = xm;
                e = d;
            }
        } else {
            d = xm;
            e = d;
        }
        a = b;
        fa = fb;
        if d.abs() > tol1 {
            b += d;
        } else if xm >= 0.0 {
            b += tol1;
        } else {
            b -= tol1;
        }
        fb = f(b)?;
        if !fb.is_finite() {
            return Err(ValueError::NonFiniteResult);
        }
    }
    Err(invalid_argument(
        "root bracketing iteration did not converge",
    ))
}

fn secant_search<F>(f: &mut F, guess: f64, f0: f64, tol: f64) -> Option<f64>
where
    F: FnMut(f64) -> Result<f64, ValueError>,
{
    let mut x0 = guess;
    let mut fx0 = f0;
    let mut x1 = if guess == 0.0 { 0.001 } else { guess * 1.001 };
    let mut fx1 = f(x1).ok()?;
    if !fx1.is_finite() {
        x1 = guess + if guess >= 0.0 { 1e-4 } else { -1e-4 };
        fx1 = f(x1).ok()?;
        if !fx1.is_finite() {
            return None;
        }
    }
    let initial_scale = fx0.abs().max(fx1.abs()).max(1e-12);
    for _ in 0..MAX_ROOT_ITERATIONS {
        if fx1 == 0.0 || (fx1.abs() <= tol * initial_scale && fx1.abs() <= 1e-10) {
            return Some(x1);
        }
        let denom = fx1 - fx0;
        if denom.abs() <= f64::MIN_POSITIVE || !denom.is_finite() {
            x1 += 1e-3 * (1.0 + x1.abs());
            fx1 = f(x1).ok()?;
            continue;
        }
        let step = fx1 * (x1 - x0) / denom;
        if !step.is_finite() {
            return None;
        }
        if step.abs() > 1e6 * (1.0 + x1.abs()) {
            return None;
        }
        let x2 = x1 - step;
        if !x2.is_finite() {
            return None;
        }
        let Ok(fx2) = f(x2) else {
            return None;
        };
        if !fx2.is_finite() {
            return None;
        }
        if fx2 == 0.0
            || (x2 - x1).abs() <= tol * (1.0 + x2.abs())
            || (fx2.abs() <= tol * initial_scale && fx2.abs() <= 1e-10)
        {
            return Some(x2);
        }
        x0 = x1;
        fx0 = fx1;
        x1 = x2;
        fx1 = fx2;
    }
    None
}

fn muller_search<F>(f: &mut F, guess: f64, tol: f64) -> Option<f64>
where
    F: FnMut(f64) -> Result<f64, ValueError>,
{
    let h = (0.01 * (1.0 + guess.abs())).max(1e-3);
    let mut x0 = guess - h;
    let mut x1 = guess;
    let mut x2 = guess + h;
    let mut f0 = f(x0).ok()?;
    let mut f1 = f(x1).ok()?;
    let mut f2 = f(x2).ok()?;
    if !f0.is_finite() || !f1.is_finite() || !f2.is_finite() {
        return None;
    }
    for _ in 0..MAX_ROOT_ITERATIONS {
        let h1 = x1 - x0;
        let h2 = x2 - x1;
        if h1 == 0.0 || h2 == 0.0 {
            return None;
        }
        let d1 = (f1 - f0) / h1;
        let d2 = (f2 - f1) / h2;
        let a = (d2 - d1) / (h2 + h1);
        let b = d1 + a * h1;
        let c = f2;
        let next = if a.abs() <= 1e-300 {
            if b.abs() <= 1e-300 {
                return None;
            }
            x2 - c / b
        } else {
            let disc = b * b - 4.0 * a * c;
            if disc < 0.0 {
                return None;
            }
            let sqrt = disc.sqrt();
            let denom = if b >= 0.0 { b + sqrt } else { b - sqrt };
            if denom.abs() <= 1e-300 || !denom.is_finite() {
                return None;
            }
            x2 - 2.0 * c / denom
        };
        if !next.is_finite() {
            return None;
        }
        let fnext = f(next).ok()?;
        if !fnext.is_finite() {
            return None;
        }
        if fnext == 0.0 || (next - x2).abs() <= tol * (1.0 + next.abs()) {
            return Some(next);
        }
        x0 = x1;
        f0 = f1;
        x1 = x2;
        f1 = f2;
        x2 = next;
        f2 = fnext;
    }
    None
}

fn bracket_search<F>(f: &mut F, guess: f64, f_guess: f64, tol: f64) -> Option<f64>
where
    F: FnMut(f64) -> Result<f64, ValueError>,
{
    let mut step = (0.05 * (1.0 + guess.abs())).max(1e-2);
    let mut prev_left_x = guess;
    let mut prev_left_f = f_guess;
    let mut prev_right_x = guess;
    let mut prev_right_f = f_guess;
    for _ in 0..60 {
        let left = guess - step;
        let right = guess + step;
        if !left.is_finite() || !right.is_finite() {
            break;
        }
        let left_f = f(left).ok().filter(|v| v.is_finite());
        if let Some(fl) = left_f {
            if fl == 0.0 {
                return Some(left);
            }
            if (fl > 0.0) != (prev_left_f > 0.0)
                && let Ok(root) = brent_core(f, left, prev_left_x, fl, prev_left_f, tol)
            {
                return Some(root);
            }
            prev_left_x = left;
            prev_left_f = fl;
        }
        let right_f = f(right).ok().filter(|v| v.is_finite());
        if let Some(fr) = right_f {
            if fr == 0.0 {
                return Some(right);
            }
            if (fr > 0.0) != (prev_right_f > 0.0)
                && let Ok(root) = brent_core(f, prev_right_x, right, prev_right_f, fr, tol)
            {
                return Some(root);
            }
            prev_right_x = right;
            prev_right_f = fr;
        }
        step *= 1.8;
        if step > 1e150 {
            break;
        }
    }
    None
}

/// Find a root inside the real bracket `[a, b]` using Brent's method.
///
/// `f` receives a scalar [`Value`] with the bracket's dimension and returns a
/// real scalar (possibly dimensioned) whose zero is sought. The returned root
/// carries the bracket's dimension and display unit.
pub fn root_bracketed<F>(a: &Value, b: &Value, mut f: F, tol: f64) -> Result<Value, ValueError>
where
    F: FnMut(Value) -> Result<Value, ValueError>,
{
    let (a_si, meta_a) = ScalarMeta::from_value(a, "a real scalar")?;
    let (b_si, meta_b) = ScalarMeta::from_value(b, "a real scalar")?;
    if meta_a.dim != meta_b.dim {
        return Err(ValueError::DimensionMismatch);
    }
    if a_si == b_si {
        return Err(invalid_argument("root bracket endpoints must differ"));
    }
    let meta = meta_a;
    let x_tol = effective_x_tol(tol);
    let mut wrapper = |x: f64| eval_scalar_at(&mut f, x, &meta);
    let fa = wrapper(a_si)?;
    let fb = wrapper(b_si)?;
    let root = brent_core(&mut wrapper, a_si, b_si, fa, fb, x_tol)?;
    value_from_real(root, meta.dim, meta.display)
}

/// Find a root starting from an initial guess (`root(f, x)` semantics).
///
/// Runs a safeguarded secant search, falls back to Müller quadratic
/// interpolation, and finally performs a geometric bracket expansion around
/// the guess before applying Brent's method.
pub fn root_unbracketed<F>(guess: &Value, mut f: F, tol: f64) -> Result<Value, ValueError>
where
    F: FnMut(Value) -> Result<Value, ValueError>,
{
    let (guess_si, meta) = ScalarMeta::from_value(guess, "a real scalar")?;
    let x_tol = effective_x_tol(tol);
    let mut wrapper = |x: f64| eval_scalar_at(&mut f, x, &meta);
    let f0 = wrapper(guess_si)?;
    if f0 == 0.0 {
        return value_from_real(guess_si, meta.dim, meta.display);
    }
    let root = secant_search(&mut wrapper, guess_si, f0, x_tol)
        .or_else(|| muller_search(&mut wrapper, guess_si, x_tol))
        .or_else(|| bracket_search(&mut wrapper, guess_si, f0, x_tol))
        .ok_or_else(|| {
            invalid_argument(format!(
                "root did not converge from initial guess {guess_si}"
            ))
        })?;
    value_from_real(root, meta.dim, meta.display)
}

/// Find a root using a bracket when one is supplied (`a`, `b`) and a guess as
/// a fallback bracket-splitting hint, matching Mathcad's four-argument `root`.
pub fn root_guess_or_bracket<F>(
    guess: &Value,
    a: &Value,
    b: &Value,
    mut f: F,
    tol: f64,
) -> Result<Value, ValueError>
where
    F: FnMut(Value) -> Result<Value, ValueError>,
{
    let (guess_si, meta_guess) = ScalarMeta::from_value(guess, "a real scalar")?;
    let (a_si, meta_a) = ScalarMeta::from_value(a, "a real scalar")?;
    let (b_si, meta_b) = ScalarMeta::from_value(b, "a real scalar")?;
    if meta_a.dim != meta_b.dim || meta_guess.dim != meta_a.dim {
        return Err(ValueError::DimensionMismatch);
    }
    if a_si == b_si {
        return Err(invalid_argument("root bracket endpoints must differ"));
    }
    let meta = meta_a;
    let x_tol = effective_x_tol(tol);
    let mut wrapper = |x: f64| eval_scalar_at(&mut f, x, &meta);
    let fa = wrapper(a_si)?;
    let fb = wrapper(b_si)?;
    if (fa > 0.0 && fb > 0.0) || (fa < 0.0 && fb < 0.0) {
        // Try splitting the bracket at the guess hint.
        let lo = a_si.min(b_si);
        let hi = a_si.max(b_si);
        let g = guess_si.clamp(lo, hi);
        let fg = wrapper(g)?;
        if fg == 0.0 {
            return value_from_real(g, meta.dim, meta.display);
        }
        if (fg > 0.0) != (fa > 0.0) {
            let (l, r, fl, fr) = if a_si <= b_si {
                (a_si, g, fa, fg)
            } else {
                (g, b_si, fg, fb)
            };
            let root = brent_core(&mut wrapper, l, r, fl, fr, x_tol)?;
            return value_from_real(root, meta.dim, meta.display);
        }
        if (fg > 0.0) != (fb > 0.0) {
            let (l, r, fl, fr) = if a_si <= b_si {
                (g, b_si, fg, fb)
            } else {
                (a_si, g, fa, fg)
            };
            let root = brent_core(&mut wrapper, l, r, fl, fr, x_tol)?;
            return value_from_real(root, meta.dim, meta.display);
        }
    }
    let root = brent_core(&mut wrapper, a_si, b_si, fa, fb, x_tol)?;
    value_from_real(root, meta.dim, meta.display)
}
