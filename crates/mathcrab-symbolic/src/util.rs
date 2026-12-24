//! Shared internal expression helpers for calculus, solving and transforms.

use std::collections::BTreeMap;

use crate::assume::Condition;
use crate::canonical::normalize_budgeted_cancel_ref;
use crate::error::{CancelFlag, LimitKind, SymbolicBudget, SymbolicError, checkpoint};
use crate::exact::ExactRational;
use crate::expr::{BuiltinFunction, Symbol, SymbolicExpr, SymbolicFunction};

pub(crate) use crate::present::tidy;

/// Canonicalize an expression with the active budget and cancellation flag.
pub(crate) fn normalize(
    expr: &SymbolicExpr,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
) -> Result<SymbolicExpr, SymbolicError> {
    normalize_budgeted_cancel_ref(expr, budget, cancel)
}

/// Exact integer leaf under the active budget.
pub(crate) fn integer(value: i128, budget: &SymbolicBudget) -> Result<SymbolicExpr, SymbolicError> {
    Ok(SymbolicExpr::Exact(ExactRational::integer_with_budget(
        value, budget,
    )?))
}

/// Exact rational leaf under the active budget.
pub(crate) fn rational(
    numerator: i128,
    denominator: i128,
    budget: &SymbolicBudget,
) -> Result<SymbolicExpr, SymbolicError> {
    Ok(SymbolicExpr::Exact(ExactRational::new_with_budget(
        numerator,
        denominator,
        budget,
    )?))
}

/// Zero expression.
pub(crate) fn zero() -> SymbolicExpr {
    SymbolicExpr::Exact(ExactRational::zero())
}

/// One expression.
pub(crate) fn one() -> SymbolicExpr {
    SymbolicExpr::Exact(ExactRational::one())
}

/// Negate an expression.
pub(crate) fn neg(
    expr: SymbolicExpr,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
) -> Result<SymbolicExpr, SymbolicError> {
    let minus_one = integer(-1, budget)?;
    normalize(&SymbolicExpr::Mul(vec![minus_one, expr]), budget, cancel)
}

/// Sum a list of expressions.
pub(crate) fn add(
    terms: Vec<SymbolicExpr>,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
) -> Result<SymbolicExpr, SymbolicError> {
    if terms.is_empty() {
        return Ok(zero());
    }
    if terms.len() == 1 {
        return normalize(&terms[0], budget, cancel);
    }
    normalize(&SymbolicExpr::Add(terms), budget, cancel)
}

/// Product of a list of expressions.
pub(crate) fn mul(
    factors: Vec<SymbolicExpr>,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
) -> Result<SymbolicExpr, SymbolicError> {
    if factors.is_empty() {
        return Ok(one());
    }
    if factors.len() == 1 {
        return normalize(&factors[0], budget, cancel);
    }
    normalize(&SymbolicExpr::Mul(factors), budget, cancel)
}

/// Power expression.
pub(crate) fn pow(
    base: SymbolicExpr,
    exponent: SymbolicExpr,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
) -> Result<SymbolicExpr, SymbolicError> {
    normalize(
        &SymbolicExpr::Pow {
            base: Box::new(base),
            exponent: Box::new(exponent),
        },
        budget,
        cancel,
    )
}

/// Quotient expression `lhs / rhs`.
pub(crate) fn div(
    lhs: SymbolicExpr,
    rhs: SymbolicExpr,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
) -> Result<SymbolicExpr, SymbolicError> {
    let minus_one = integer(-1, budget)?;
    let inverse = pow(rhs, minus_one, budget, cancel)?;
    mul(vec![lhs, inverse], budget, cancel)
}

/// Subtract two expressions.
pub(crate) fn sub(
    lhs: SymbolicExpr,
    rhs: SymbolicExpr,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
) -> Result<SymbolicExpr, SymbolicError> {
    let negative = neg(rhs, budget, cancel)?;
    add(vec![lhs, negative], budget, cancel)
}

/// Builtin function call.
pub(crate) fn builtin(
    function: BuiltinFunction,
    args: Vec<SymbolicExpr>,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
) -> Result<SymbolicExpr, SymbolicError> {
    normalize(
        &SymbolicExpr::Call {
            function: SymbolicFunction::Builtin(function),
            args,
        },
        budget,
        cancel,
    )
}

/// Square root call.
pub(crate) fn sqrt(
    arg: SymbolicExpr,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
) -> Result<SymbolicExpr, SymbolicError> {
    builtin(BuiltinFunction::Sqrt, vec![arg], budget, cancel)
}

/// True when `expr` does not contain `variable`.
pub(crate) fn is_free_of(expr: &SymbolicExpr, variable: &Symbol) -> bool {
    !expr.contains_symbol(variable)
}

/// Replace one exact subexpression with another.
pub(crate) fn replace_subexpr(
    expr: &SymbolicExpr,
    target: &SymbolicExpr,
    replacement: &SymbolicExpr,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
) -> Result<SymbolicExpr, SymbolicError> {
    crate::keywords::substitute_expression(
        expr.clone(),
        &[(target.clone(), replacement.clone())],
        budget,
        cancel,
    )
}

/// Replace a variable symbol with an expression.
pub(crate) fn substitute_var(
    expr: &SymbolicExpr,
    variable: &Symbol,
    replacement: &SymbolicExpr,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
) -> Result<SymbolicExpr, SymbolicError> {
    if is_free_of(expr, variable) {
        return normalize(expr, budget, cancel);
    }
    let target = SymbolicExpr::Symbol(variable.clone());
    if expr == &target {
        return normalize(replacement, budget, cancel);
    }
    replace_subexpr(expr, &target, replacement, budget, cancel)
}

/// Normalize a side condition under the budget.
pub(crate) fn normalize_condition(
    condition: &Condition,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
) -> Result<Condition, SymbolicError> {
    Ok(match condition {
        Condition::NonZero(expr) => Condition::NonZero(normalize(expr, budget, cancel)?),
        Condition::Positive(expr) => Condition::Positive(normalize(expr, budget, cancel)?),
        Condition::Real(expr) => Condition::Real(normalize(expr, budget, cancel)?),
        Condition::Integer(expr) => Condition::Integer(normalize(expr, budget, cancel)?),
        Condition::NotEqual { lhs, rhs } => Condition::NotEqual {
            lhs: normalize(lhs, budget, cancel)?,
            rhs: normalize(rhs, budget, cancel)?,
        },
    })
}

/// Split an expression as a linear function of `variable`: returns `(a, b)`
/// with `expr == a * variable + b` and both `a` and `b` free of `variable`.
pub(crate) fn split_linear(
    expr: &SymbolicExpr,
    variable: &Symbol,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
) -> Result<Option<(SymbolicExpr, SymbolicExpr)>, SymbolicError> {
    checkpoint(cancel)?;
    if is_free_of(expr, variable) {
        return Ok(Some((zero(), expr.clone())));
    }
    let var_expr = SymbolicExpr::Symbol(variable.clone());
    if expr == &var_expr {
        return Ok(Some((one(), zero())));
    }
    match expr {
        SymbolicExpr::Add(terms) => {
            let mut slope = zero();
            let mut intercept = zero();
            for term in terms {
                let Some((a, b)) = split_linear(term, variable, budget, cancel)? else {
                    return Ok(None);
                };
                slope = add(vec![slope, a], budget, cancel)?;
                intercept = add(vec![intercept, b], budget, cancel)?;
            }
            Ok(Some((slope, intercept)))
        }
        SymbolicExpr::Mul(factors) => {
            let mut slope = zero();
            let mut intercept = one();
            for factor in factors {
                let Some((a, b)) = split_linear(factor, variable, budget, cancel)? else {
                    return Ok(None);
                };
                if !a.is_zero() && !slope.is_zero() {
                    return Ok(None);
                }
                let next_slope = add(
                    vec![
                        mul(vec![slope.clone(), b.clone()], budget, cancel)?,
                        mul(vec![intercept.clone(), a], budget, cancel)?,
                    ],
                    budget,
                    cancel,
                )?;
                let next_intercept = mul(vec![intercept, b], budget, cancel)?;
                slope = next_slope;
                intercept = next_intercept;
            }
            Ok(Some((slope, intercept)))
        }
        SymbolicExpr::Pow { base, exponent } => {
            if is_free_of(exponent, variable)
                && let SymbolicExpr::Exact(value) = exponent.as_ref()
                && value.is_integer()
            {
                let Some(exponent_i32) = value.as_integer().and_then(|v| i32::try_from(v).ok())
                else {
                    return Ok(None);
                };
                if exponent_i32 == 0 {
                    return Ok(Some((zero(), one())));
                }
                if exponent_i32 == 1 {
                    return split_linear(base, variable, budget, cancel);
                }
                let Some((base_slope, base_intercept)) =
                    split_linear(base, variable, budget, cancel)?
                else {
                    return Ok(None);
                };
                if base_slope.is_zero() {
                    let constant = pow(base_intercept, (**exponent).clone(), budget, cancel)?;
                    return Ok(Some((zero(), constant)));
                }
                return Ok(None);
            }
            Ok(None)
        }
        SymbolicExpr::Quantity { magnitude, .. } => {
            split_linear(magnitude, variable, budget, cancel)
        }
        SymbolicExpr::Exact(_)
        | SymbolicExpr::Approx(_)
        | SymbolicExpr::Symbol(_)
        | SymbolicExpr::Constant(_)
        | SymbolicExpr::Call { .. } => Ok(None),
    }
}

/// Extract polynomial coefficients in `variable` with symbolic coefficients.
///
/// Returns `None` when the expression is not a polynomial in `variable` with
/// non-negative integer exponents. Exceeding `max_degree` returns `None`.
pub(crate) fn polynomial_coeffs(
    expr: &SymbolicExpr,
    variable: &Symbol,
    max_degree: u32,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
) -> Result<Option<BTreeMap<u32, SymbolicExpr>>, SymbolicError> {
    checkpoint(cancel)?;
    if is_free_of(expr, variable) {
        let mut map = BTreeMap::new();
        let normalized = normalize(expr, budget, cancel)?;
        if !normalized.is_zero() {
            map.insert(0, normalized);
        }
        return Ok(Some(map));
    }
    if expr == &SymbolicExpr::Symbol(variable.clone()) {
        let mut map = BTreeMap::new();
        map.insert(1, one());
        return Ok(Some(map));
    }
    match expr {
        SymbolicExpr::Add(terms) => {
            let mut accumulator: BTreeMap<u32, SymbolicExpr> = BTreeMap::new();
            for term in terms {
                let Some(part) = polynomial_coeffs(term, variable, max_degree, budget, cancel)?
                else {
                    return Ok(None);
                };
                for (degree, coefficient) in part {
                    let current = accumulator.get(&degree).cloned().unwrap_or_else(zero);
                    let sum = add(vec![current, coefficient], budget, cancel)?;
                    if sum.is_zero() {
                        accumulator.remove(&degree);
                    } else {
                        accumulator.insert(degree, sum);
                    }
                }
            }
            Ok(Some(accumulator))
        }
        SymbolicExpr::Mul(factors) => {
            let mut accumulator: BTreeMap<u32, SymbolicExpr> = BTreeMap::new();
            accumulator.insert(0, one());
            for factor in factors {
                let Some(part) = polynomial_coeffs(factor, variable, max_degree, budget, cancel)?
                else {
                    return Ok(None);
                };
                let mut next: BTreeMap<u32, SymbolicExpr> = BTreeMap::new();
                for (left_degree, left_coefficient) in &accumulator {
                    for (right_degree, right_coefficient) in &part {
                        let degree = left_degree.saturating_add(*right_degree);
                        if degree > max_degree {
                            return Ok(None);
                        }
                        let product = mul(
                            vec![left_coefficient.clone(), right_coefficient.clone()],
                            budget,
                            cancel,
                        )?;
                        let current = next.get(&degree).cloned().unwrap_or_else(zero);
                        let sum = add(vec![current, product], budget, cancel)?;
                        if sum.is_zero() {
                            next.remove(&degree);
                        } else {
                            next.insert(degree, sum);
                        }
                    }
                }
                if next.len() > budget.max_terms {
                    return Err(SymbolicError::limit(
                        LimitKind::Terms,
                        next.len(),
                        budget.max_terms,
                    ));
                }
                accumulator = next;
            }
            Ok(Some(accumulator))
        }
        SymbolicExpr::Pow { base, exponent } => {
            if is_free_of(exponent, variable)
                && let SymbolicExpr::Exact(value) = exponent.as_ref()
                && value.is_integer()
                && !value.is_negative()
            {
                let Some(power) = value.as_integer().and_then(|raw| u32::try_from(raw).ok()) else {
                    return Ok(None);
                };
                if power > max_degree {
                    return Ok(None);
                }
                let Some(base_coeffs) =
                    polynomial_coeffs(base, variable, max_degree, budget, cancel)?
                else {
                    return Ok(None);
                };
                let mut accumulator: BTreeMap<u32, SymbolicExpr> = BTreeMap::new();
                accumulator.insert(0, one());
                for _ in 0..power {
                    checkpoint(cancel)?;
                    let mut next: BTreeMap<u32, SymbolicExpr> = BTreeMap::new();
                    for (left_degree, left_coefficient) in &accumulator {
                        for (right_degree, right_coefficient) in &base_coeffs {
                            let degree = left_degree.saturating_add(*right_degree);
                            if degree > max_degree {
                                return Ok(None);
                            }
                            let product = mul(
                                vec![left_coefficient.clone(), right_coefficient.clone()],
                                budget,
                                cancel,
                            )?;
                            let current = next.get(&degree).cloned().unwrap_or_else(zero);
                            let sum = add(vec![current, product], budget, cancel)?;
                            if sum.is_zero() {
                                next.remove(&degree);
                            } else {
                                next.insert(degree, sum);
                            }
                        }
                    }
                    accumulator = next;
                }
                return Ok(Some(accumulator));
            }
            Ok(None)
        }
        SymbolicExpr::Quantity { .. } | SymbolicExpr::Call { .. } => Ok(None),
        SymbolicExpr::Exact(_)
        | SymbolicExpr::Approx(_)
        | SymbolicExpr::Symbol(_)
        | SymbolicExpr::Constant(_) => Ok(None),
    }
}

/// Factors of a product with nested products opened up, or the expression.
pub(crate) fn flat_factors(expr: &SymbolicExpr) -> Vec<&SymbolicExpr> {
    match expr {
        SymbolicExpr::Mul(factors) => factors.iter().flat_map(flat_factors).collect(),
        other => vec![other],
    }
}

/// True when `expr` is the symbol `infinity`, `inf` or `oo`.
pub(crate) fn infinity_symbol(expr: &SymbolicExpr) -> Option<i8> {
    match expr {
        SymbolicExpr::Symbol(symbol) => match symbol.as_str() {
            "infinity" | "inf" | "+infinity" | "+inf" | "oo" | "+oo" => Some(1),
            "-infinity" | "-inf" | "-oo" => Some(-1),
            _ => None,
        },
        SymbolicExpr::Mul(factors) if factors.len() == 2 => {
            let mut has_minus = false;
            let mut has_infinity = false;
            for factor in factors {
                match factor {
                    SymbolicExpr::Exact(value) if *value == ExactRational::new(-1, 1).ok()? => {
                        has_minus = true;
                    }
                    SymbolicExpr::Symbol(symbol) => match symbol.as_str() {
                        "infinity" | "inf" | "oo" => has_infinity = true,
                        _ => return None,
                    },
                    _ => return None,
                }
            }
            if has_infinity {
                Some(if has_minus { -1 } else { 1 })
            } else {
                None
            }
        }
        _ => None,
    }
}

/// Build an expression from a formula whose `$name` placeholders are bound to
/// expressions. Placeholder names are single letters.
pub(crate) fn formula(
    source: &str,
    bindings: &[(&str, &SymbolicExpr)],
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
) -> Result<SymbolicExpr, SymbolicError> {
    let parsed = crate::parse::parse_symbolic(&source.replace('$', "__mc_arg_"))?;
    let bindings: Vec<_> = bindings
        .iter()
        .map(|(name, value)| {
            (
                SymbolicExpr::symbol(format!("__mc_arg_{name}")),
                (*value).clone(),
            )
        })
        .collect();
    crate::keywords::substitute_expression(parsed, &bindings, budget, cancel)
}

/// Like [`tidy`], but an expression whose rearrangement outgrows the limits is
/// kept as it is.
pub(crate) fn tidy_or_keep(
    expr: SymbolicExpr,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
) -> Result<SymbolicExpr, SymbolicError> {
    match tidy(&expr, budget, cancel) {
        Err(SymbolicError::Cancelled) => Err(SymbolicError::Cancelled),
        result => Ok(result.unwrap_or(expr)),
    }
}

/// Square root of `expr` where the sign of the root does not matter, so
/// `sqrt(4*a^2*b)` becomes `2*a*sqrt(b)` rather than keeping `sqrt(a^2)`.
pub(crate) fn even_root(
    expr: &SymbolicExpr,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
) -> Result<SymbolicExpr, SymbolicError> {
    let factors = match expr {
        SymbolicExpr::Mul(factors) => factors.as_slice(),
        single => std::slice::from_ref(single),
    };
    let mut outside = Vec::new();
    let mut inside = Vec::new();
    for factor in factors {
        match factor {
            SymbolicExpr::Pow { base, exponent } => match exponent.as_ref() {
                SymbolicExpr::Exact(value)
                    if value.as_integer().is_some_and(|power| power % 2 == 0) =>
                {
                    let half = value.mul(ExactRational::new(1, 2)?, budget)?;
                    outside.push(pow(
                        (**base).clone(),
                        SymbolicExpr::Exact(half),
                        budget,
                        cancel,
                    )?);
                }
                _ => inside.push(factor.clone()),
            },
            _ => inside.push(factor.clone()),
        }
    }
    if !inside.is_empty() {
        outside.push(sqrt(mul(inside, budget, cancel)?, budget, cancel)?);
    }
    tidy(&mul(outside, budget, cancel)?, budget, cancel)
}
