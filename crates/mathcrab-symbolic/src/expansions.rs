//! Series counted by terms, series in several variables and continued
//! fractions, as the worksheet keywords `series` and `confrac` show them.

use crate::error::{CancelFlag, DomainError, LimitKind, SymbolicBudget, SymbolicError, checkpoint};
use crate::exact::ExactRational;
use crate::expr::{Symbol, SymbolicExpr};
use crate::keywords::substitute_expression;
use crate::sampling;
use crate::series::{Expansion, LaurentSeries, MAX_EXTRA_DEGREE, PUISEUX, laurent_around};
use crate::util;

/// Highest power searched for the first term of a series.
const MAX_FIRST_POWER: i32 = 48;
/// Roots of the variable tried when no whole powers do.
const ROOT_DEGREES: [i32; 4] = [2, 3, 4, 6];

/// Series that is certain up to `max_degree`.
fn series_to(
    expr: &SymbolicExpr,
    variable: &Symbol,
    point: &SymbolicExpr,
    max_degree: i32,
    mode: &Expansion,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
) -> Result<LaurentSeries, SymbolicError> {
    if max_degree.unsigned_abs() > budget.max_series_order {
        return Err(SymbolicError::limit(
            LimitKind::SeriesOrder,
            max_degree.unsigned_abs() as usize,
            budget.max_series_order as usize,
        ));
    }
    // Constants need the power zero even when the first power is negative.
    let mut working = max_degree.max(0);
    loop {
        checkpoint(cancel)?;
        let attempt = laurent_around(expr, variable, point, working, mode, budget, cancel);
        working += match &attempt {
            Ok(series) if series.max_degree >= max_degree => {
                let mut series = attempt?.trimmed(budget, cancel)?;
                series.coeffs.retain(|exponent, _| *exponent <= max_degree);
                return Ok(series);
            }
            Ok(series) => max_degree - series.max_degree,
            // A denominator whose first terms cancel looks like zero until
            // enough of them are kept.
            Err(SymbolicError::Domain(DomainError::DivisionByZero)) => 4,
            Err(error) => return Err(error.clone()),
        };
        if working > max_degree.max(0) + MAX_EXTRA_DEGREE {
            return Err(match attempt {
                Err(error) => error,
                Ok(_) => SymbolicError::Unsupported {
                    operation: "series",
                    reason: "too many leading terms cancel".into(),
                },
            });
        }
    }
}

/// Series whose powers reach from the first one, `n`, to `n + span`.
fn series_from_first(
    expr: &SymbolicExpr,
    variable: &Symbol,
    point: &SymbolicExpr,
    span: i32,
    mode: &Expansion,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
) -> Result<LaurentSeries, SymbolicError> {
    let mut max_degree = span;
    loop {
        let mut series = series_to(expr, variable, point, max_degree, mode, budget, cancel)?;
        match series.coeffs.keys().next() {
            Some(first) if first + span <= max_degree => {
                let last = first + span;
                series.coeffs.retain(|exponent, _| *exponent <= last);
                return Ok(series);
            }
            Some(first) => max_degree = first + span,
            None if max_degree >= MAX_FIRST_POWER => return Ok(series),
            None => max_degree = (max_degree + 8).min(MAX_FIRST_POWER),
        }
    }
}

/// `coefficient * base^exponent` for every term.
fn sum_of_terms(
    series: &LaurentSeries,
    mut power: impl FnMut(i32) -> Result<SymbolicExpr, SymbolicError>,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
) -> Result<SymbolicExpr, SymbolicError> {
    let mut terms = Vec::with_capacity(series.coeffs.len());
    for (exponent, coefficient) in &series.coeffs {
        checkpoint(cancel)?;
        let coefficient = util::tidy(coefficient, budget, cancel)?;
        terms.push(util::mul(
            vec![coefficient, power(*exponent)?],
            budget,
            cancel,
        )?);
    }
    util::add(terms, budget, cancel)
}

/// Series of `expr` around `point` with `terms` powers, counted from the
/// first one that occurs. Half and third powers are used where whole ones do
/// not exist, as for `sqrt(sin(x))`.
pub(crate) fn leading_terms(
    expr: &SymbolicExpr,
    variable: &Symbol,
    point: &SymbolicExpr,
    terms: u32,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
) -> Result<SymbolicExpr, SymbolicError> {
    let Some(span) = i32::try_from(terms)
        .ok()
        .and_then(|terms| terms.checked_sub(1))
    else {
        return Err(SymbolicError::Overflow {
            what: "number of series terms",
        });
    };
    if span < 0 {
        return Err(SymbolicError::InvalidInput {
            message: "a series needs at least one term".into(),
        });
    }
    let shift = util::sub(
        SymbolicExpr::Symbol(variable.clone()),
        point.clone(),
        budget,
        cancel,
    )?;
    let power = |exponent: i32, root: i32| {
        if exponent == 0 {
            return Ok(util::one());
        }
        let exponent = util::rational(i128::from(exponent), i128::from(root), budget)?;
        util::pow(shift.clone(), exponent, budget, cancel)
    };
    let whole = series_from_first(
        expr,
        variable,
        point,
        span,
        &Expansion::TwoSided,
        budget,
        cancel,
    );
    let failed = match whole {
        Ok(series) => return sum_of_terms(&series, |k| power(k, 1), budget, cancel),
        Err(error) => error,
    };
    let is_root = matches!(
        &failed,
        SymbolicError::Unsupported { reason, .. } if reason == PUISEUX
    );
    if !is_root {
        return Err(failed);
    }
    // A logarithm would have to be carried along; no series has one here.
    let log = Symbol::new("__mc_series_log");
    let mode = Expansion::Right {
        log: SymbolicExpr::Symbol(log.clone()),
    };
    for root in ROOT_DEGREES {
        // x = point + t^root for a positive t.
        let exponent = util::integer(i128::from(root), budget)?;
        let powered = util::pow(
            SymbolicExpr::Symbol(variable.clone()),
            exponent,
            budget,
            cancel,
        )?;
        let moved = util::add(vec![point.clone(), powered], budget, cancel)?;
        let inner = util::substitute_var(expr, variable, &moved, budget, cancel)?;
        let Ok(series) = series_from_first(
            &inner,
            variable,
            &util::zero(),
            span.saturating_mul(root),
            &mode,
            budget,
            cancel,
        ) else {
            continue;
        };
        if series
            .coeffs
            .values()
            .any(|value| value.contains_symbol(&log))
        {
            break;
        }
        return sum_of_terms(&series, |k| power(k, root), budget, cancel);
    }
    Err(failed)
}

/// Series in several variables around a point, up to the total degree
/// `degree`.
pub(crate) fn multivariate(
    expr: &SymbolicExpr,
    at: &[(Symbol, SymbolicExpr)],
    degree: u32,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
) -> Result<SymbolicExpr, SymbolicError> {
    let degree = i32::try_from(degree).map_err(|_| SymbolicError::Overflow {
        what: "series degree",
    })?;
    // Move along a line through the point: x = a + s*x, y = b + s*y.
    let scale = Symbol::new("__mc_series_scale");
    let line = at
        .iter()
        .map(|(variable, point)| {
            let variable = SymbolicExpr::Symbol(variable.clone());
            let step = util::mul(
                vec![SymbolicExpr::Symbol(scale.clone()), variable.clone()],
                budget,
                cancel,
            )?;
            Ok((
                variable,
                util::add(vec![point.clone(), step], budget, cancel)?,
            ))
        })
        .collect::<Result<Vec<_>, SymbolicError>>()?;
    let moved = substitute_expression(expr.clone(), &line, budget, cancel)?;
    let series = series_to(
        &moved,
        &scale,
        &util::zero(),
        degree,
        &Expansion::TwoSided,
        budget,
        cancel,
    )?;
    let sum = sum_of_terms(&series, |_| Ok(util::one()), budget, cancel)?;
    let sum = crate::keywords::expand_expression(&sum, budget, cancel)?;
    let back = at
        .iter()
        .filter(|(_, point)| !point.is_zero())
        .map(|(variable, point)| {
            let variable = SymbolicExpr::Symbol(variable.clone());
            let shift = util::sub(variable.clone(), point.clone(), budget, cancel)?;
            Ok((variable, shift))
        })
        .collect::<Result<Vec<_>, SymbolicError>>()?;
    if back.is_empty() {
        return Ok(sum);
    }
    substitute_expression(sum, &back, budget, cancel)
}

/// Continued fraction `b0 + x^k1/(b1 + x^k2/(b2 + ...))` of a function at
/// zero, as pairs of `b` and the exponent behind it. The last pair has no
/// exponent. The exponents add up to less than `order`.
pub(crate) fn fraction_of_function(
    expr: &SymbolicExpr,
    variable: &Symbol,
    order: u32,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
) -> Result<Vec<(SymbolicExpr, Option<i32>)>, SymbolicError> {
    let order = i32::try_from(order).map_err(|_| SymbolicError::Overflow {
        what: "continued fraction order",
    })?;
    let mut tail = series_to(
        expr,
        variable,
        &util::zero(),
        order - 1,
        &Expansion::TwoSided,
        budget,
        cancel,
    )?;
    let mut part = if tail.coeffs.keys().next().is_some_and(|first| *first < 0) {
        util::zero()
    } else {
        tail.coeffs.remove(&0).unwrap_or_else(util::zero)
    };
    let mut rows = Vec::new();
    loop {
        checkpoint(cancel)?;
        tail = tail.trimmed(budget, cancel)?;
        let shown = util::tidy(&part, budget, cancel)?;
        let Some(power) = tail.coeffs.keys().next().copied() else {
            rows.push((shown, None));
            return Ok(rows);
        };
        rows.push((shown, Some(power)));
        // tail = x^k/(b + next)
        tail = tail
            .shift_exp(-power, budget, cancel)?
            .inverse(budget, cancel)?;
        part = tail.coeffs.remove(&0).unwrap_or_else(util::zero);
    }
}

/// Partial quotients of a number, as many as `digits` decimals determine.
/// `None` when the expression is not a real number.
pub(crate) fn quotients_of_number(
    expr: &SymbolicExpr,
    digits: u32,
    cancel: &dyn CancelFlag,
) -> Result<Option<Vec<i128>>, SymbolicError> {
    let tolerance = 10.0_f64.powi(-i32::try_from(digits).unwrap_or(i32::MAX));
    let mut stop = Convergence::new(tolerance);
    let mut quotients = Vec::new();
    if let SymbolicExpr::Exact(value) = expr {
        let (mut numerator, mut denominator) = (value.numerator_i128(), value.denominator_i128());
        while denominator != 0 {
            checkpoint(cancel)?;
            let quotient = numerator.div_euclid(denominator);
            if stop.reached(quotient as f64) {
                break;
            }
            quotients.push(quotient);
            (numerator, denominator) = (denominator, numerator.rem_euclid(denominator));
        }
        return Ok(Some(quotients));
    }
    let Some(value) = sampling::constant_real(expr) else {
        return Ok(None);
    };
    let error = value.abs().max(1.0) * 8.0 * f64::EPSILON;
    let (mut low, mut high) = (value - error, value + error);
    loop {
        if stop.reached(low.floor()) {
            return Ok(Some(quotients));
        }
        let quotient = high.floor();
        if quotient != low.floor() {
            if quotients.is_empty() || (quotient - low < 1.0e-6 && high - quotient < 1.0e-6) {
                // A whole number within the accuracy ends the fraction.
                quotients.push(quotient as i128);
                return Ok(Some(quotients));
            }
            return Err(SymbolicError::Unsupported {
                operation: "confrac",
                reason: format!("{digits} digits of this number cannot be determined"),
            });
        }
        quotients.push(quotient as i128);
        (low, high) = (
            1.0 / (high - quotient),
            1.0 / (low - quotient).max(1.0e-300),
        );
    }
}

/// Decides when the convergents of a continued fraction are close enough.
struct Convergence {
    tolerance: f64,
    /// The last two denominators, if there are any.
    denominators: Option<(f64, f64)>,
}

impl Convergence {
    const fn new(tolerance: f64) -> Self {
        Self {
            tolerance,
            denominators: None,
        }
    }

    /// Whether the fraction is close enough without the next quotient.
    fn reached(&mut self, next: f64) -> bool {
        let Some((before, last)) = self.denominators else {
            self.denominators = Some((0.0, 1.0));
            return false;
        };
        let denominator = next * last + before;
        if 1.0 / (last * denominator) < self.tolerance {
            return true;
        }
        self.denominators = Some((last, denominator));
        false
    }
}

/// Nested form of a number. It is not normalized, because exact arithmetic
/// would turn it back into the fraction it came from.
pub(crate) fn nested_number(quotients: &[i128]) -> Result<SymbolicExpr, SymbolicError> {
    crate::transform::nested_fraction(quotients.to_vec(), &SymbolicBudget::default())
}

/// Nested form of the rows of [`fraction_of_function`].
pub(crate) fn nested_function(
    rows: &[(SymbolicExpr, Option<i32>)],
    variable: &Symbol,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
) -> Result<SymbolicExpr, SymbolicError> {
    let mut nested: Option<SymbolicExpr> = None;
    for (part, power) in rows.iter().rev() {
        nested = Some(match (nested, power) {
            (Some(below), Some(power)) => {
                let numerator = util::pow(
                    SymbolicExpr::Symbol(variable.clone()),
                    util::integer(i128::from(*power), budget)?,
                    budget,
                    cancel,
                )?;
                let fraction = util::div(numerator, below, budget, cancel)?;
                util::add(vec![part.clone(), fraction], budget, cancel)?
            }
            _ => part.clone(),
        });
    }
    Ok(nested.unwrap_or(SymbolicExpr::Exact(ExactRational::zero())))
}
