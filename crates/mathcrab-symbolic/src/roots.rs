//! Roots of rational polynomials: numeric approximations, factors over the
//! rationals recovered from them, and radical expressions for quartics.

use crate::error::{CancelFlag, SymbolicBudget, SymbolicError, checkpoint};
use crate::exact::ApproxF64;
use crate::exact::ExactRational;
use crate::expr::SymbolicExpr;
use crate::poly::{primitive_integer_form, uni_div_rem, uni_trim};
use crate::sampling::{self, Complex};
use crate::util;

/// Sweeps of the simultaneous iteration before giving up.
const MAX_SWEEPS: usize = 500;
/// Largest number of real roots and conjugate pairs recombined into factors.
const MAX_GROUPS: usize = 16;

fn evaluate(coefficients: &[f64], at: Complex) -> (Complex, Complex) {
    let zero = Complex::real(0.0);
    coefficients
        .iter()
        .rev()
        .fold((zero, zero), |(value, slope), coefficient| {
            (
                value.mul(at).add(Complex::real(*coefficient)),
                slope.mul(at).add(value),
            )
        })
}

/// Value of a polynomial with rational coefficients in ascending order.
pub(crate) fn evaluate_dense(dense: &[ExactRational], at: Complex) -> Option<Complex> {
    let coefficients = dense
        .iter()
        .map(|value| value.to_f64().ok())
        .collect::<Option<Vec<_>>>()?;
    Some(evaluate(&coefficients, at).0)
}

/// All complex roots of a square-free polynomial, given by ascending
/// coefficients. Real roots have an imaginary part of exactly zero and other
/// roots come in exact conjugate pairs. `None` when the iteration fails.
pub(crate) fn numeric_roots(dense: &[ExactRational]) -> Option<Vec<Complex>> {
    let mut coefficients = dense
        .iter()
        .map(|value| value.to_f64().ok())
        .collect::<Option<Vec<_>>>()?;
    let leading = *coefficients.last()?;
    coefficients.iter_mut().for_each(|value| *value /= leading);
    let degree = coefficients.len() - 1;
    if degree == 0 {
        return Some(Vec::new());
    }
    // Aberth's iteration from a circle around the centre of the roots.
    let centre = -coefficients[degree - 1] / degree as f64;
    let radius = evaluate(&coefficients, Complex::real(centre))
        .0
        .abs()
        .powf(1.0 / degree as f64)
        .max(1.0e-3);
    let mut roots: Vec<Complex> = (0..degree)
        .map(|k| {
            let angle = std::f64::consts::TAU * k as f64 / degree as f64 + 0.4;
            Complex::new(centre + radius * angle.cos(), radius * angle.sin())
        })
        .collect();
    let mut settled = false;
    for _ in 0..MAX_SWEEPS {
        let mut largest = 0.0_f64;
        for index in 0..degree {
            let at = roots[index];
            let (value, slope) = evaluate(&coefficients, at);
            if value.abs() == 0.0 {
                continue;
            }
            let newton = value.div(slope);
            let mut repulsion = Complex::real(0.0);
            for (other, root) in roots.iter().enumerate() {
                if other != index {
                    repulsion = repulsion.add(Complex::real(1.0).div(at.sub(*root)));
                }
            }
            let step = newton.div(Complex::real(1.0).sub(newton.mul(repulsion)));
            if !step.abs().is_finite() {
                return None;
            }
            roots[index] = at.sub(step);
            largest = largest.max(step.abs() / at.abs().max(1.0e-3));
        }
        if largest < 1.0e-15 {
            settled = true;
            break;
        }
        // Rounding can keep the last bits moving.
        settled = largest < 1.0e-12;
    }
    if !settled {
        return None;
    }
    // A root nearest to its own conjugate is real.
    let mut result = Vec::with_capacity(degree);
    for (index, root) in roots.iter().enumerate() {
        let mirrored = Complex::new(root.re, -root.im);
        let partner = (0..degree).min_by(|a, b| {
            let distance = |k: usize| roots[k].sub(mirrored).abs();
            distance(*a).total_cmp(&distance(*b))
        })?;
        if partner == index {
            result.push(Complex::real(root.re));
        } else if index < partner {
            let real = 0.5 * (root.re + roots[partner].re);
            let imaginary = 0.5 * (root.im - roots[partner].im).abs();
            result.push(Complex::new(real, -imaginary));
            result.push(Complex::new(real, imaginary));
        }
    }
    (result.len() == degree).then_some(result)
}

/// Monic factors over the rationals of a square-free polynomial without
/// rational roots.
pub(crate) fn split_over_rationals(
    dense: &[ExactRational],
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
) -> Result<Vec<Vec<ExactRational>>, SymbolicError> {
    let mut rest = dense.to_vec();
    uni_trim(&mut rest);
    let mut factors = Vec::new();
    'search: while rest.len() > 4 {
        let Some(roots) = numeric_roots(&rest) else {
            break;
        };
        let (_, primitive) = primitive_integer_form(&rest, budget)?;
        let Some(leading) = primitive.last().map(|value| *value as f64) else {
            break;
        };
        // Quadratic factors of conjugate pairs and linear ones of real roots.
        let groups: Vec<(usize, [f64; 2])> = roots
            .iter()
            .filter(|root| root.im >= 0.0)
            .map(|root| {
                if root.im == 0.0 {
                    (1, [-root.re, 1.0])
                } else {
                    (2, [root.re * root.re + root.im * root.im, -2.0 * root.re])
                }
            })
            .collect();
        if groups.len() > MAX_GROUPS {
            break;
        }
        let degree = rest.len() - 1;
        let mut choices: Vec<(usize, u32)> = (1_u32..1 << groups.len())
            .map(|mask| {
                let total = groups
                    .iter()
                    .enumerate()
                    .filter(|(index, _)| mask >> index & 1 == 1)
                    .map(|(_, (size, _))| size)
                    .sum();
                (total, mask)
            })
            .filter(|(total, _)| (2..=degree / 2).contains(total))
            .collect();
        choices.sort_unstable();
        for (_, mask) in choices {
            checkpoint(cancel)?;
            let mut product = vec![leading];
            for (index, (size, group)) in groups.iter().enumerate() {
                if mask >> index & 1 == 0 {
                    continue;
                }
                let factor = if *size == 1 {
                    vec![group[0], 1.0]
                } else {
                    vec![group[0], group[1], 1.0]
                };
                let mut next = vec![0.0; product.len() + size];
                for (i, a) in product.iter().enumerate() {
                    for (j, b) in factor.iter().enumerate() {
                        next[i + j] += a * b;
                    }
                }
                product = next;
            }
            let near_integer = product.iter().all(|value| {
                value.abs() < 1.0e15
                    && (value - value.round()).abs() < 1.0e-6 * value.abs().max(1.0)
            });
            if !near_integer {
                continue;
            }
            let lead = ExactRational::integer_with_budget(leading as i128, budget)?;
            let candidate = product
                .iter()
                .map(|value| {
                    ExactRational::integer_with_budget(value.round() as i128, budget)?
                        .div(lead, budget)
                })
                .collect::<Result<Vec<_>, _>>()?;
            // Exact division decides; a failed or oversized one is no factor.
            let Ok((quotient, mut remainder)) = uni_div_rem(&rest, &candidate, budget, cancel)
            else {
                continue;
            };
            uni_trim(&mut remainder);
            if remainder.is_empty() {
                factors.push(candidate);
                rest = quotient;
                uni_trim(&mut rest);
                continue 'search;
            }
        }
        break;
    }
    factors.push(rest);
    Ok(factors)
}

/// Decimal leaf for a numeric value.
pub(crate) fn approximate(value: f64) -> Result<SymbolicExpr, SymbolicError> {
    Ok(SymbolicExpr::Approx(ApproxF64::new(value)?))
}

/// The quartic `x^4 + a*x^3 + b*x^2 + c*x + d` as a product of two quadratics
/// `(y^2 + u*y + v) * (y^2 - u*y + w)` in `y = x + shift`.
pub(crate) struct QuarticSplit {
    /// `a/4`.
    pub shift: SymbolicExpr,
    /// Linear coefficient of the first quadratic.
    pub u: SymbolicExpr,
    /// Constant coefficient of the first quadratic.
    pub v: SymbolicExpr,
    /// Constant coefficient of the second quadratic.
    pub w: SymbolicExpr,
    /// `u^2 - 4*v`, the discriminant of the first quadratic.
    pub first: SymbolicExpr,
    /// `u^2 - 4*w`, the discriminant of the second quadratic.
    pub second: SymbolicExpr,
}

/// Split a monic quartic, given by its lower coefficients `[d, c, b, a]`.
/// Constant coefficients give real quadratics. `cubic_roots` solves the
/// resolvent, given by ascending coefficients.
pub(crate) fn split_quartic(
    lower: &[SymbolicExpr; 4],
    mut cubic_roots: impl FnMut([SymbolicExpr; 4]) -> Result<Vec<SymbolicExpr>, SymbolicError>,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
) -> Result<QuarticSplit, SymbolicError> {
    let [d, c, b, a] = lower;
    let formula = |source: &str, bindings: &[(&str, &SymbolicExpr)]| {
        util::tidy_or_keep(
            util::formula(source, bindings, budget, cancel)?,
            budget,
            cancel,
        )
    };
    let given = [("a", a), ("b", b), ("c", c), ("d", d)];
    let shift = formula("$a/4", &given)?;
    let p = formula("$b - 3*$a^2/8", &given)?;
    let q = formula("$c - $a*$b/2 + $a^3/8", &given)?;
    let r = formula("$d - $a*$c/4 + $a^2*$b/16 - 3*$a^4/256", &given)?;
    let depressed = [("p", &p), ("q", &q), ("r", &r)];
    let sign = |expr: &SymbolicExpr| sampling::constant_real(expr);
    if q.is_zero() {
        let inner = formula("$p^2 - 4*$r", &depressed)?;
        let root = util::sqrt(r.clone(), budget, cancel)?;
        let root = util::tidy_or_keep(root, budget, cancel)?;
        let square = formula("2*$s - $p", &[("s", &root), ("p", &p)])?;
        // y^4 + p*y^2 + r is a quadratic in y^2 when that has real roots, and
        // otherwise a product of conjugate quadratics with v = w = sqrt(r).
        if sign(&inner).is_none_or(|value| value >= 0.0) && sign(&square).is_none_or(|s| s < 0.0) {
            let inner = util::sqrt(inner, budget, cancel)?;
            let bindings = [("p", &p), ("s", &inner)];
            let v = formula("($p - $s)/2", &bindings)?;
            let w = formula("($p + $s)/2", &bindings)?;
            return Ok(QuarticSplit {
                shift,
                u: util::zero(),
                first: formula("-4*$v", &[("v", &v)])?,
                second: formula("-4*$w", &[("w", &w)])?,
                v,
                w,
            });
        }
        let discriminant = formula("-2*$s - $p", &[("s", &root), ("p", &p)])?;
        return Ok(QuarticSplit {
            shift,
            u: util::tidy_or_keep(util::sqrt(square, budget, cancel)?, budget, cancel)?,
            v: root.clone(),
            w: root,
            first: discriminant.clone(),
            second: discriminant,
        });
    }
    // u^2 solves the resolvent cubic, which has a positive root.
    let candidates = cubic_roots([
        formula("-$q^2", &depressed)?,
        formula("$p^2 - 4*$r", &depressed)?,
        formula("2*$p", &depressed)?,
        util::one(),
    ])?;
    let square = candidates
        .iter()
        .filter(|root| sign(root).is_none_or(|value| value > 1.0e-12))
        .min_by_key(|root| crate::present::size(root))
        .ok_or_else(|| SymbolicError::Unsupported {
            operation: "solve",
            reason: "the resolvent of the quartic has no usable root".into(),
        })?;
    let square = &util::tidy_or_keep(square.clone(), budget, cancel)?;
    let u = util::tidy_or_keep(util::sqrt(square.clone(), budget, cancel)?, budget, cancel)?;
    let bindings = [("p", &p), ("q", &q), ("s", square), ("u", &u)];
    Ok(QuarticSplit {
        shift,
        v: formula("($p + $s - $q/$u)/2", &bindings)?,
        w: formula("($p + $s + $q/$u)/2", &bindings)?,
        first: formula("2*$q/$u - $s - 2*$p", &bindings)?,
        second: formula("-2*$q/$u - $s - 2*$p", &bindings)?,
        u,
    })
}
