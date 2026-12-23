//! Algebraic keyword implementations: expand, factor, collect, coeffs,
//! substitute, parfrac, combine, float, explicit and assumption helpers.

use std::collections::{BTreeMap, BTreeSet};

use crate::assume::{AssumptionSet, Condition};
use crate::canonical::{normalize_budgeted_cancel, normalize_root};
use crate::command::{CombineKind, ExplicitResult, ExplicitStep, Simplification};
use crate::error::{CancelFlag, LimitKind, SymbolicBudget, SymbolicError, checkpoint};
use crate::exact::{ApproxF64, ExactRational};
use crate::expr::{
    BuiltinFunction, Constant, Symbol, SymbolicExpr, SymbolicFunction, validate_limits,
};
use crate::monomials::Packing;
use crate::numeric::round_significant;
use crate::poly::{
    Poly, RationalFunction, factor_univariate_dense, uni_div_exact, uni_div_rem, uni_trim,
};

fn normalize(
    expr: SymbolicExpr,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
) -> Result<SymbolicExpr, SymbolicError> {
    normalize_budgeted_cancel(expr, budget, cancel)
}

fn rational_integer(value: i128, budget: &SymbolicBudget) -> Result<ExactRational, SymbolicError> {
    ExactRational::integer_with_budget(value, budget)
}

// ---------------------------------------------------------------------------
// expand
// ---------------------------------------------------------------------------

pub(crate) fn expand_expression(
    expr: &SymbolicExpr,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
) -> Result<SymbolicExpr, SymbolicError> {
    expand_inner(expr, budget, cancel, 1)
}

fn expand_inner(
    expr: &SymbolicExpr,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
    depth: usize,
) -> Result<SymbolicExpr, SymbolicError> {
    if depth > budget.max_depth {
        return Err(SymbolicError::LimitExceeded {
            kind: LimitKind::Depth,
            observed: depth as u64,
            allowed: budget.max_depth as u64,
        });
    }
    checkpoint(cancel)?;
    match expr {
        SymbolicExpr::Add(terms) => {
            let mut expanded = Vec::with_capacity(terms.len());
            for term in terms {
                expanded.push(expand_inner(term, budget, cancel, depth + 1)?);
            }
            normalize(SymbolicExpr::Add(expanded), budget, cancel)
        }
        SymbolicExpr::Mul(factors) => {
            let mut expanded = Vec::with_capacity(factors.len());
            for factor in factors {
                expanded.push(expand_inner(factor, budget, cancel, depth + 1)?);
            }
            let mut terms = vec![SymbolicExpr::Exact(ExactRational::one())];
            for factor in expanded {
                let factor_terms = match factor {
                    SymbolicExpr::Add(inner) => inner,
                    other => vec![other],
                };
                terms = multiply_term_lists(&terms, &factor_terms, budget, cancel, depth)?;
            }
            sum_of_terms(terms, budget, cancel)
        }
        SymbolicExpr::Pow { base, exponent } => {
            let expanded_base = expand_inner(base, budget, cancel, depth + 1)?;
            let expanded_exponent = expand_inner(exponent, budget, cancel, depth + 1)?;
            if let SymbolicExpr::Exact(value) = &expanded_exponent
                && value.is_integer()
            {
                let Some(integer) = value.as_integer() else {
                    return Err(SymbolicError::Overflow {
                        what: "expansion exponent",
                    });
                };
                if integer == 0 {
                    return normalize(
                        SymbolicExpr::Pow {
                            base: Box::new(expanded_base),
                            exponent: Box::new(expanded_exponent),
                        },
                        budget,
                        cancel,
                    );
                }
                if integer > 0 {
                    let power = u32::try_from(integer).map_err(|_| {
                        SymbolicError::limit(
                            LimitKind::Terms,
                            if integer > 0 { usize::MAX } else { 1 },
                            budget.max_terms,
                        )
                    })?;
                    return expand_power(expanded_base, power, budget, cancel, depth);
                }
            }
            normalize(
                SymbolicExpr::Pow {
                    base: Box::new(expanded_base),
                    exponent: Box::new(expanded_exponent),
                },
                budget,
                cancel,
            )
        }
        SymbolicExpr::Call { function, args } => {
            let mut expanded = Vec::with_capacity(args.len());
            for arg in args {
                expanded.push(expand_inner(arg, budget, cancel, depth + 1)?);
            }
            normalize(
                SymbolicExpr::Call {
                    function: function.clone(),
                    args: expanded,
                },
                budget,
                cancel,
            )
        }
        SymbolicExpr::Quantity {
            magnitude,
            dimension,
        } => {
            let expanded = expand_inner(magnitude, budget, cancel, depth + 1)?;
            normalize(
                SymbolicExpr::Quantity {
                    magnitude: Box::new(expanded),
                    dimension: *dimension,
                },
                budget,
                cancel,
            )
        }
        SymbolicExpr::Exact(_)
        | SymbolicExpr::Approx(_)
        | SymbolicExpr::Symbol(_)
        | SymbolicExpr::Constant(_) => Ok(expr.clone()),
    }
}

fn multiply_term_lists(
    lhs: &[SymbolicExpr],
    rhs: &[SymbolicExpr],
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
    depth: usize,
) -> Result<Vec<SymbolicExpr>, SymbolicError> {
    checkpoint(cancel)?;
    let product_len = lhs
        .len()
        .checked_mul(rhs.len())
        .ok_or_else(|| SymbolicError::limit(LimitKind::Terms, usize::MAX, budget.max_terms))?;
    if product_len > budget.max_terms {
        return Err(SymbolicError::limit(
            LimitKind::Terms,
            product_len,
            budget.max_terms,
        ));
    }
    if lhs.len() == 1 && lhs[0].is_one() {
        return Ok(rhs.to_vec());
    }
    if rhs.len() == 1 && rhs[0].is_one() {
        return Ok(lhs.to_vec());
    }
    if let Some(terms) = multiply_monomials(lhs, rhs, budget) {
        return Ok(terms);
    }
    let mut raw_terms = Vec::with_capacity(product_len);
    for a in lhs {
        for b in rhs {
            checkpoint(cancel)?;
            raw_terms.push(SymbolicExpr::Mul(vec![a.clone(), b.clone()]));
        }
    }
    let combined = if raw_terms.len() == 1 {
        let term = raw_terms
            .into_iter()
            .next()
            .unwrap_or(SymbolicExpr::Exact(ExactRational::zero()));
        normalize(term, budget, cancel)?
    } else {
        normalize(SymbolicExpr::Add(raw_terms), budget, cancel)?
    };
    let _ = depth;
    Ok(match combined {
        SymbolicExpr::Add(terms) => terms,
        other => vec![other],
    })
}

/// Product of two sums of monomials, or `None` when a term is not one.
fn multiply_monomials(
    lhs: &[SymbolicExpr],
    rhs: &[SymbolicExpr],
    budget: &SymbolicBudget,
) -> Option<Vec<SymbolicExpr>> {
    Packing::new(&[lhs, rhs], budget)?.product(lhs, rhs, budget)
}

/// Power of a sum of monomials, or `None` when a term is not one.
fn expand_monomial_power(
    base: &[SymbolicExpr],
    exponent: u32,
    budget: &SymbolicBudget,
) -> Option<Vec<SymbolicExpr>> {
    Packing::new(&[base], budget)?.power(base, exponent, budget)
}

fn expand_power(
    base: SymbolicExpr,
    exponent: u32,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
    depth: usize,
) -> Result<SymbolicExpr, SymbolicError> {
    if exponent == 0 {
        return Ok(SymbolicExpr::Exact(ExactRational::one()));
    }
    let base_terms = match base {
        SymbolicExpr::Add(terms) => terms,
        other => vec![other],
    };
    if base_terms.len() > 1 {
        let mut estimate = 1u64;
        let base_len = base_terms.len() as u64;
        for _ in 0..exponent {
            estimate = estimate.saturating_mul(base_len);
            if estimate > budget.max_terms as u64 {
                return Err(SymbolicError::limit(
                    LimitKind::Terms,
                    estimate.min(usize::MAX as u64) as usize,
                    budget.max_terms,
                ));
            }
        }
    }
    if let Some(terms) = expand_monomial_power(&base_terms, exponent, budget) {
        return Ok(sum(terms));
    }
    let mut result_terms = vec![SymbolicExpr::Exact(ExactRational::one())];
    let mut power_terms = base_terms;
    let mut remaining = exponent;
    while remaining > 0 {
        checkpoint(cancel)?;
        if remaining & 1 == 1 {
            result_terms = multiply_term_lists(&result_terms, &power_terms, budget, cancel, depth)?;
        }
        remaining >>= 1;
        if remaining > 0 {
            power_terms = multiply_term_lists(&power_terms, &power_terms, budget, cancel, depth)?;
        }
    }
    sum_of_terms(result_terms, budget, cancel)
}

fn sum(mut terms: Vec<SymbolicExpr>) -> SymbolicExpr {
    match terms.len() {
        1 => terms.swap_remove(0),
        _ => SymbolicExpr::Add(terms),
    }
}

/// Canonical sum of already expanded terms.
fn sum_of_terms(
    terms: Vec<SymbolicExpr>,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
) -> Result<SymbolicExpr, SymbolicError> {
    normalize(sum(terms), budget, cancel)
}

// ---------------------------------------------------------------------------
// factor
// ---------------------------------------------------------------------------

pub(crate) fn factor_expression(
    expr: &SymbolicExpr,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
) -> Result<SymbolicExpr, SymbolicError> {
    let Some(rf) = RationalFunction::from_expr(expr, budget, cancel)? else {
        return Err(SymbolicError::Unsupported {
            operation: "factor",
            reason: "expression is not a polynomial or rational function over Q".into(),
        });
    };
    if rf.numerator.is_zero() {
        return Ok(SymbolicExpr::Exact(ExactRational::zero()));
    }
    let mut factors = Vec::new();
    append_poly_factors(&rf.numerator, false, &mut factors, budget, cancel)?;
    if !rf.denominator.is_one() {
        append_poly_factors(&rf.denominator, true, &mut factors, budget, cancel)?;
    }
    let result = if factors.is_empty() {
        SymbolicExpr::Exact(ExactRational::one())
    } else if factors.len() == 1 {
        factors
            .into_iter()
            .next()
            .unwrap_or(SymbolicExpr::Exact(ExactRational::one()))
    } else {
        SymbolicExpr::Mul(factors)
    };
    normalize(result, budget, cancel)
}

fn gcd(mut a: i128, mut b: i128) -> i128 {
    while b != 0 {
        (a, b) = (b, a % b);
    }
    a.abs().max(1)
}

fn append_poly_factors(
    poly: &Poly,
    denominator: bool,
    output: &mut Vec<SymbolicExpr>,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
) -> Result<(), SymbolicError> {
    if poly.is_one() {
        return Ok(());
    }
    if poly.is_zero() {
        output.push(SymbolicExpr::Exact(ExactRational::zero()));
        return Ok(());
    }
    let factors = poly.factor(budget, cancel)?;
    let mut content = ExactRational::one();
    let mut primitive = Vec::with_capacity(factors.len());
    for (factor, multiplicity) in factors {
        if let Some(value) = factor.as_constant() {
            content = content.mul(value, budget)?;
            continue;
        }
        // Integer coefficients: `3*x^2 + 1` rather than `3*(x^2 + 1/3)`.
        let mut scale = 1i128;
        for (_, coefficient) in factor.terms() {
            let denominator = coefficient.denominator_i128();
            let common = gcd(scale, denominator);
            scale = (scale / common)
                .checked_mul(denominator)
                .ok_or(SymbolicError::Overflow {
                    what: "polynomial denominator",
                })?;
        }
        let scale = rational_integer(scale, budget)?;
        for _ in 0..multiplicity {
            content = content.div(scale, budget)?;
        }
        primitive.push((factor.scale(scale, budget, cancel)?, multiplicity));
    }
    if content != ExactRational::one() {
        primitive.push((Poly::constant(content), 1));
    }
    for (factor, multiplicity) in primitive {
        let factor_expr = factor.to_expr(budget, cancel)?;
        let signed_multiplicity = if denominator {
            -i128::from(multiplicity)
        } else {
            i128::from(multiplicity)
        };
        if signed_multiplicity == 1 {
            output.push(factor_expr);
        } else {
            output.push(SymbolicExpr::Pow {
                base: Box::new(factor_expr),
                exponent: Box::new(SymbolicExpr::Exact(rational_integer(
                    signed_multiplicity,
                    budget,
                )?)),
            });
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// collect and coeffs
// ---------------------------------------------------------------------------

fn choose_variable(expr: &SymbolicExpr, variable: Option<&Symbol>) -> Option<Symbol> {
    match variable {
        Some(variable) => Some(variable.clone()),
        None => expr.symbols().into_iter().next(),
    }
}

fn add_coefficient_maps(
    lhs: BTreeMap<u32, SymbolicExpr>,
    rhs: BTreeMap<u32, SymbolicExpr>,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
) -> Result<BTreeMap<u32, SymbolicExpr>, SymbolicError> {
    let mut result = lhs;
    for (degree, coefficient) in rhs {
        checkpoint(cancel)?;
        if coefficient.is_zero() {
            continue;
        }
        if let Some(existing) = result.get(&degree).cloned() {
            let sum = normalize(
                SymbolicExpr::Add(vec![existing, coefficient]),
                budget,
                cancel,
            )?;
            if sum.is_zero() {
                result.remove(&degree);
            } else {
                result.insert(degree, sum);
            }
        } else {
            result.insert(degree, coefficient);
        }
        if result.len() > budget.max_terms {
            return Err(SymbolicError::limit(
                LimitKind::Terms,
                result.len(),
                budget.max_terms,
            ));
        }
    }
    Ok(result)
}

fn mul_coefficient_maps(
    lhs: &BTreeMap<u32, SymbolicExpr>,
    rhs: &BTreeMap<u32, SymbolicExpr>,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
) -> Result<BTreeMap<u32, SymbolicExpr>, SymbolicError> {
    let mut result = BTreeMap::new();
    for (lhs_degree, lhs_coeff) in lhs {
        checkpoint(cancel)?;
        for (rhs_degree, rhs_coeff) in rhs {
            let degree = lhs_degree
                .checked_add(*rhs_degree)
                .ok_or(SymbolicError::Overflow {
                    what: "collect degree",
                })?;
            let coefficient = if lhs_coeff.is_one() {
                rhs_coeff.clone()
            } else if rhs_coeff.is_one() {
                lhs_coeff.clone()
            } else {
                normalize(
                    SymbolicExpr::Mul(vec![lhs_coeff.clone(), rhs_coeff.clone()]),
                    budget,
                    cancel,
                )?
            };
            if coefficient.is_zero() {
                continue;
            }
            if let Some(existing) = result.get(&degree).cloned() {
                let sum = normalize(
                    SymbolicExpr::Add(vec![existing, coefficient]),
                    budget,
                    cancel,
                )?;
                if sum.is_zero() {
                    result.remove(&degree);
                } else {
                    result.insert(degree, sum);
                }
            } else {
                result.insert(degree, coefficient);
            }
            if result.len() > budget.max_terms {
                return Err(SymbolicError::limit(
                    LimitKind::Terms,
                    result.len(),
                    budget.max_terms,
                ));
            }
        }
    }
    Ok(result)
}

fn power_coefficient_map(
    map: &BTreeMap<u32, SymbolicExpr>,
    exponent: u32,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
) -> Result<BTreeMap<u32, SymbolicExpr>, SymbolicError> {
    if exponent == 0 {
        return Ok(BTreeMap::from([(
            0,
            SymbolicExpr::Exact(ExactRational::one()),
        )]));
    }
    let mut result = BTreeMap::from([(0, SymbolicExpr::Exact(ExactRational::one()))]);
    let mut base = map.clone();
    let mut remaining = exponent;
    while remaining > 0 {
        checkpoint(cancel)?;
        if remaining & 1 == 1 {
            result = mul_coefficient_maps(&result, &base, budget, cancel)?;
        }
        remaining >>= 1;
        if remaining > 0 {
            base = mul_coefficient_maps(&base, &base, budget, cancel)?;
        }
    }
    Ok(result)
}

/// Coefficients of a sum of monomials by their power of `variable`, or `None`
/// when a term is anything but a number times positive powers of symbols.
fn group_monomials(
    terms: &[SymbolicExpr],
    variable: &Symbol,
) -> Option<BTreeMap<u32, Vec<SymbolicExpr>>> {
    fn split(
        factor: &SymbolicExpr,
        variable: &Symbol,
        degree: &mut u32,
        rest: &mut Vec<SymbolicExpr>,
    ) -> Option<()> {
        match factor {
            SymbolicExpr::Symbol(symbol) if symbol == variable => {
                *degree = degree.checked_add(1)?;
            }
            SymbolicExpr::Exact(_) | SymbolicExpr::Symbol(_) => rest.push(factor.clone()),
            SymbolicExpr::Pow { base, exponent } => {
                let (SymbolicExpr::Symbol(symbol), SymbolicExpr::Exact(power)) =
                    (base.as_ref(), exponent.as_ref())
                else {
                    return None;
                };
                let power = u32::try_from(power.as_integer()?).ok().filter(|p| *p > 0)?;
                if symbol == variable {
                    *degree = degree.checked_add(power)?;
                } else {
                    rest.push(factor.clone());
                }
            }
            SymbolicExpr::Mul(factors) => {
                for factor in factors {
                    split(factor, variable, degree, rest)?;
                }
            }
            _ => return None,
        }
        Some(())
    }
    let mut groups: BTreeMap<u32, Vec<SymbolicExpr>> = BTreeMap::new();
    for term in terms {
        let (mut degree, mut rest) = (0, Vec::new());
        split(term, variable, &mut degree, &mut rest)?;
        let coefficient = match rest.len() {
            0 => SymbolicExpr::Exact(ExactRational::one()),
            1 => rest.swap_remove(0),
            _ => SymbolicExpr::Mul(rest),
        };
        groups.entry(degree).or_default().push(coefficient);
    }
    Some(groups)
}

fn collect_map(
    expr: &SymbolicExpr,
    variable: &Symbol,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
    depth: usize,
) -> Result<BTreeMap<u32, SymbolicExpr>, SymbolicError> {
    if depth > budget.max_depth {
        return Err(SymbolicError::LimitExceeded {
            kind: LimitKind::Depth,
            observed: depth as u64,
            allowed: budget.max_depth as u64,
        });
    }
    checkpoint(cancel)?;
    match expr {
        SymbolicExpr::Symbol(symbol) if symbol == variable => Ok(BTreeMap::from([(
            1,
            SymbolicExpr::Exact(ExactRational::one()),
        )])),
        SymbolicExpr::Add(terms) => {
            if let Some(groups) = group_monomials(terms, variable) {
                let mut result = BTreeMap::new();
                for (degree, mut terms) in groups {
                    let coefficient = if terms.len() == 1 {
                        terms.swap_remove(0)
                    } else {
                        normalize(SymbolicExpr::Add(terms), budget, cancel)?
                    };
                    if !coefficient.is_zero() {
                        result.insert(degree, coefficient);
                    }
                }
                return Ok(result);
            }
            let mut accumulator = BTreeMap::new();
            for term in terms {
                let map = collect_map(term, variable, budget, cancel, depth + 1)?;
                accumulator = add_coefficient_maps(accumulator, map, budget, cancel)?;
            }
            Ok(accumulator)
        }
        SymbolicExpr::Mul(factors) => {
            let mut accumulator = BTreeMap::from([(0, SymbolicExpr::Exact(ExactRational::one()))]);
            for factor in factors {
                let map = collect_map(factor, variable, budget, cancel, depth + 1)?;
                accumulator = mul_coefficient_maps(&accumulator, &map, budget, cancel)?;
            }
            Ok(accumulator)
        }
        SymbolicExpr::Pow { base, exponent } => {
            if let SymbolicExpr::Exact(value) = exponent.as_ref()
                && value.is_integer()
                && !value.is_negative()
            {
                let Some(integer) = value.as_integer() else {
                    return Ok(BTreeMap::from([(0, expr.clone())]));
                };
                if integer == 0 {
                    return Ok(BTreeMap::from([(0, expr.clone())]));
                }
                if let SymbolicExpr::Symbol(symbol) = base.as_ref()
                    && symbol == variable
                {
                    let degree = u32::try_from(integer).map_err(|_| {
                        SymbolicError::limit(LimitKind::Terms, usize::MAX, budget.max_terms)
                    })?;
                    return Ok(BTreeMap::from([(
                        degree,
                        SymbolicExpr::Exact(ExactRational::one()),
                    )]));
                }
                let base_map = collect_map(base, variable, budget, cancel, depth + 1)?;
                let power = u32::try_from(integer).map_err(|_| {
                    SymbolicError::limit(LimitKind::Terms, usize::MAX, budget.max_terms)
                })?;
                return power_coefficient_map(&base_map, power, budget, cancel);
            }
            Ok(BTreeMap::from([(0, expr.clone())]))
        }
        other => Ok(BTreeMap::from([(0, other.clone())])),
    }
}

pub(crate) fn collect_expression(
    expr: &SymbolicExpr,
    variable: Option<&Symbol>,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
) -> Result<SymbolicExpr, SymbolicError> {
    let Some(variable) = choose_variable(expr, variable) else {
        return normalize(expr.clone(), budget, cancel);
    };
    let map = collect_map(expr, &variable, budget, cancel, 1)?;
    let mut terms = Vec::new();
    for (degree, coefficient) in map {
        if coefficient.is_zero() {
            continue;
        }
        if degree == 0 {
            terms.push(coefficient);
            continue;
        }
        let variable_power = if degree == 1 {
            SymbolicExpr::Symbol(variable.clone())
        } else {
            SymbolicExpr::Pow {
                base: Box::new(SymbolicExpr::Symbol(variable.clone())),
                exponent: Box::new(SymbolicExpr::Exact(rational_integer(
                    i128::from(degree),
                    budget,
                )?)),
            }
        };
        if coefficient.is_one() {
            terms.push(variable_power);
        } else {
            terms.push(SymbolicExpr::Mul(vec![coefficient, variable_power]));
        }
    }
    if terms.is_empty() {
        Ok(SymbolicExpr::Exact(ExactRational::zero()))
    } else if terms.len() == 1 {
        normalize(
            terms
                .pop()
                .unwrap_or(SymbolicExpr::Exact(ExactRational::zero())),
            budget,
            cancel,
        )
    } else {
        normalize(SymbolicExpr::Add(terms), budget, cancel)
    }
}

pub(crate) fn coeffs_expression(
    expr: &SymbolicExpr,
    variable: Option<&Symbol>,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
) -> Result<Vec<SymbolicExpr>, SymbolicError> {
    let Some(variable) = choose_variable(expr, variable) else {
        return Ok(vec![normalize(expr.clone(), budget, cancel)?]);
    };
    let map = collect_map(expr, &variable, budget, cancel, 1)?;
    let max_degree = map.keys().next_back().copied().unwrap_or(0);
    let length = usize::try_from(max_degree)
        .ok()
        .and_then(|degree| degree.checked_add(1))
        .ok_or_else(|| SymbolicError::limit(LimitKind::Terms, usize::MAX, budget.max_terms))?;
    if length > budget.max_terms {
        return Err(SymbolicError::limit(
            LimitKind::Terms,
            length,
            budget.max_terms,
        ));
    }
    let mut coefficients = vec![SymbolicExpr::Exact(ExactRational::zero()); length];
    for degree in 0..=max_degree {
        let value = map
            .get(&degree)
            .cloned()
            .unwrap_or_else(|| SymbolicExpr::Exact(ExactRational::zero()));
        coefficients[degree as usize] = value;
    }
    Ok(coefficients)
}

// ---------------------------------------------------------------------------
// substitute
// ---------------------------------------------------------------------------

pub(crate) fn substitute_expression(
    mut expr: SymbolicExpr,
    replacements: &[(SymbolicExpr, SymbolicExpr)],
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
) -> Result<SymbolicExpr, SymbolicError> {
    for (lhs, rhs) in replacements {
        checkpoint(cancel)?;
        let target = normalize(lhs.clone(), budget, cancel)?;
        let replacement = normalize(rhs.clone(), budget, cancel)?;
        substitute_all(&mut expr, &target, &replacement, budget, cancel)?;
    }
    Ok(expr)
}

/// Replace every occurrence of `target` in a canonical expression, keeping it
/// canonical.
fn substitute_all(
    expr: &mut SymbolicExpr,
    target: &SymbolicExpr,
    replacement: &SymbolicExpr,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
) -> Result<(), SymbolicError> {
    if substitute_node(expr, target, replacement, budget, cancel, 1)? {
        validate_limits(expr, budget)?;
    }
    Ok(())
}

/// Substitute below `expr` and rebuild it when something changed.
fn substitute_node(
    expr: &mut SymbolicExpr,
    target: &SymbolicExpr,
    replacement: &SymbolicExpr,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
    depth: usize,
) -> Result<bool, SymbolicError> {
    if depth > budget.max_depth {
        return Err(SymbolicError::LimitExceeded {
            kind: LimitKind::Depth,
            observed: depth as u64,
            allowed: budget.max_depth as u64,
        });
    }
    checkpoint(cancel)?;
    if expr == target {
        *expr = replacement.clone();
        return Ok(true);
    }
    let mut changed = false;
    let mut visit = |child: &mut SymbolicExpr| -> Result<(), SymbolicError> {
        changed |= substitute_node(child, target, replacement, budget, cancel, depth + 1)?;
        Ok(())
    };
    match expr {
        SymbolicExpr::Add(children)
        | SymbolicExpr::Mul(children)
        | SymbolicExpr::Call { args: children, .. } => children.iter_mut().try_for_each(visit)?,
        SymbolicExpr::Pow { base, exponent } => {
            visit(base)?;
            visit(exponent)?;
        }
        SymbolicExpr::Quantity { magnitude, .. } => visit(magnitude)?,
        SymbolicExpr::Exact(_)
        | SymbolicExpr::Approx(_)
        | SymbolicExpr::Symbol(_)
        | SymbolicExpr::Constant(_) => {}
    }
    if changed {
        normalize_root(expr, budget, cancel, depth)?;
    }
    Ok(changed)
}

// ---------------------------------------------------------------------------
// partial fractions
// ---------------------------------------------------------------------------

pub(crate) fn parfrac_expression(
    expr: &SymbolicExpr,
    variable: &Symbol,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
) -> Result<SymbolicExpr, SymbolicError> {
    let Some(rf) = RationalFunction::from_expr(expr, budget, cancel)? else {
        return Err(SymbolicError::Unsupported {
            operation: "parfrac",
            reason: "partial fractions requires a polynomial or rational function over Q".into(),
        });
    };
    if rf.numerator.is_zero() {
        return Ok(SymbolicExpr::Exact(ExactRational::zero()));
    }
    let mut all_variables = rf.numerator.variables();
    all_variables.extend(rf.denominator.variables());
    if all_variables.iter().any(|symbol| symbol != variable) {
        return Err(SymbolicError::Unsupported {
            operation: "parfrac",
            reason: "partial fractions requires a univariate rational function over Q".into(),
        });
    }
    if rf.denominator.is_one() {
        return normalize(expr.clone(), budget, cancel);
    }
    let numerator = dense_in_variable(&rf.numerator, variable, budget)?;
    let mut denominator = dense_in_variable(&rf.denominator, variable, budget)?;
    uni_trim(&mut denominator);
    if denominator.len() <= 1 {
        return normalize(expr.clone(), budget, cancel);
    }
    let denominator_degree = denominator.len() - 1;
    if denominator_degree > budget.max_solve_degree as usize {
        return Err(SymbolicError::limit(
            LimitKind::SolveDegree,
            denominator_degree,
            budget.max_solve_degree as usize,
        ));
    }
    // Normalize denominator to monic.
    let leading = *denominator
        .last()
        .ok_or_else(|| SymbolicError::InvalidInput {
            message: "missing denominator leading coefficient".into(),
        })?;
    if leading != ExactRational::one() {
        let reciprocal = leading.recip(budget)?;
        denominator = scale_dense(&denominator, reciprocal, budget)?;
        let numerator_scaled = scale_dense(&numerator, reciprocal, budget)?;
        return parfrac_monic(
            expr,
            variable,
            &numerator_scaled,
            &denominator,
            budget,
            cancel,
        );
    }
    parfrac_monic(expr, variable, &numerator, &denominator, budget, cancel)
}

fn parfrac_monic(
    expr: &SymbolicExpr,
    variable: &Symbol,
    numerator: &[ExactRational],
    denominator: &[ExactRational],
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
) -> Result<SymbolicExpr, SymbolicError> {
    let (quotient_dense, remainder) = uni_div_rem(numerator, denominator, budget, cancel)?;
    let (content, factors) = factor_univariate_dense(denominator, budget, cancel)?;
    if content != ExactRational::one() {
        return Err(SymbolicError::InvalidInput {
            message: "partial fraction denominator is not monic".into(),
        });
    }
    if factors.is_empty() {
        return normalize(expr.clone(), budget, cancel);
    }
    let degree = denominator.len() - 1;

    struct Column {
        factor_index: usize,
        power: u32,
        degree: usize,
    }
    let mut columns: Vec<Column> = Vec::new();
    let mut matrix: Vec<Vec<ExactRational>> = vec![vec![ExactRational::zero(); degree + 1]; degree];
    for (factor_index, (factor, multiplicity)) in factors.iter().enumerate() {
        checkpoint(cancel)?;
        let factor_degree = factor.len().saturating_sub(1);
        if factor_degree == 0 {
            continue;
        }
        let mut quotient = denominator.to_vec();
        for power in 1..=*multiplicity {
            checkpoint(cancel)?;
            quotient = uni_div_exact(&quotient, factor, budget, cancel)?;
            for j in 0..factor_degree {
                let column = columns.len();
                if column >= degree {
                    return Err(SymbolicError::InvalidInput {
                        message: "partial fraction system is overdetermined".into(),
                    });
                }
                columns.push(Column {
                    factor_index,
                    power,
                    degree: j,
                });
                for row in 0..degree {
                    if row >= j && row - j < quotient.len() {
                        matrix[row][column] = quotient[row - j];
                    }
                }
            }
        }
    }
    if columns.len() != degree {
        return Err(SymbolicError::InvalidInput {
            message: "partial fraction system has unexpected dimension".into(),
        });
    }
    for (row, row_values) in matrix.iter_mut().enumerate() {
        row_values[degree] = remainder.get(row).copied().unwrap_or(ExactRational::zero());
    }
    // Gauss-Jordan elimination over Q.
    let mut steps = 0usize;
    for column in 0..degree {
        checkpoint(cancel)?;
        let pivot = (column..degree)
            .find(|row| !matrix[*row][column].is_zero())
            .ok_or_else(|| SymbolicError::InvalidInput {
                message: "partial fraction system is singular".into(),
            })?;
        if pivot != column {
            matrix.swap(pivot, column);
        }
        let pivot_value = matrix[column][column];
        if pivot_value != ExactRational::one() {
            let reciprocal = pivot_value.recip(budget)?;
            for entry in matrix[column].iter_mut().skip(column) {
                *entry = entry.mul(reciprocal, budget)?;
            }
        }
        for row in 0..degree {
            if row == column || matrix[row][column].is_zero() {
                continue;
            }
            steps = steps.saturating_add(1);
            if steps > budget.max_rewrite_steps {
                return Err(SymbolicError::limit(
                    LimitKind::RewriteSteps,
                    steps,
                    budget.max_rewrite_steps,
                ));
            }
            let factor = matrix[row][column];
            for j in column..=degree {
                let delta = factor.mul(matrix[column][j], budget)?;
                matrix[row][j] = matrix[row][j].sub(delta, budget)?;
            }
        }
    }
    let solution: Vec<ExactRational> = (0..degree).map(|row| matrix[row][degree]).collect();

    let mut terms = Vec::new();
    let mut quotient = quotient_dense;
    uni_trim(&mut quotient);
    if !quotient.is_empty() && !(quotient.len() == 1 && quotient[0].is_zero()) {
        let poly = Poly::from_univariate(variable, &quotient, budget)?;
        terms.push(poly.to_expr(budget, cancel)?);
    }
    for (factor_index, (factor, multiplicity)) in factors.iter().enumerate() {
        let factor_degree = factor.len().saturating_sub(1);
        if factor_degree == 0 {
            continue;
        }
        let factor_poly = Poly::from_univariate(variable, factor, budget)?;
        let factor_expr = factor_poly.to_expr(budget, cancel)?;
        for power in 1..=*multiplicity {
            let mut numerator_coeffs = vec![ExactRational::zero(); factor_degree];
            for (column_index, column) in columns.iter().enumerate() {
                if column.factor_index == factor_index
                    && column.power == power
                    && column.degree < factor_degree
                {
                    numerator_coeffs[column.degree] = solution[column_index];
                }
            }
            uni_trim(&mut numerator_coeffs);
            if numerator_coeffs.is_empty() {
                continue;
            }
            let numerator_poly = Poly::from_univariate(variable, &numerator_coeffs, budget)?;
            let numerator_expr = numerator_poly.to_expr(budget, cancel)?;
            let denominator_power = SymbolicExpr::Pow {
                base: Box::new(factor_expr.clone()),
                exponent: Box::new(SymbolicExpr::Exact(rational_integer(
                    -i128::from(power),
                    budget,
                )?)),
            };
            let term = if numerator_expr.is_one() {
                denominator_power
            } else {
                normalize(
                    SymbolicExpr::Mul(vec![numerator_expr, denominator_power]),
                    budget,
                    cancel,
                )?
            };
            terms.push(term);
        }
    }
    if terms.is_empty() {
        Ok(SymbolicExpr::Exact(ExactRational::zero()))
    } else if terms.len() == 1 {
        normalize(
            terms
                .pop()
                .unwrap_or(SymbolicExpr::Exact(ExactRational::zero())),
            budget,
            cancel,
        )
    } else {
        normalize(SymbolicExpr::Add(terms), budget, cancel)
    }
}

fn dense_in_variable(
    poly: &Poly,
    variable: &Symbol,
    budget: &SymbolicBudget,
) -> Result<Vec<ExactRational>, SymbolicError> {
    if poly.is_zero() {
        return Ok(Vec::new());
    }
    if let Some(constant) = poly.as_constant() {
        return Ok(vec![constant]);
    }
    let variables = poly.variables();
    if variables.len() == 1
        && variables.contains(variable)
        && let Some((_, coefficients)) = poly.to_univariate(budget)?
    {
        return Ok(coefficients);
    }
    Err(SymbolicError::Unsupported {
        operation: "parfrac",
        reason: "partial fractions requires a univariate rational function over Q".into(),
    })
}

fn scale_dense(
    coefficients: &[ExactRational],
    factor: ExactRational,
    budget: &SymbolicBudget,
) -> Result<Vec<ExactRational>, SymbolicError> {
    let mut result = coefficients.to_vec();
    for value in &mut result {
        *value = value.mul(factor, budget)?;
    }
    uni_trim(&mut result);
    Ok(result)
}

// ---------------------------------------------------------------------------
// combine
// ---------------------------------------------------------------------------

pub(crate) fn combine_expression(
    expr: &SymbolicExpr,
    kind: CombineKind,
    assumptions: &AssumptionSet,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
) -> Result<Simplification, SymbolicError> {
    let normalized = normalize(expr.clone(), budget, cancel)?;
    let mut current = normalized;
    let mut conditions: BTreeSet<Condition> = BTreeSet::new();
    let mut steps = 0usize;
    let mut seen = BTreeSet::new();
    seen.insert(current.clone());
    loop {
        checkpoint(cancel)?;
        steps = steps.saturating_add(1);
        if steps > budget.max_rewrite_steps {
            return Err(SymbolicError::limit(
                LimitKind::RewriteSteps,
                steps,
                budget.max_rewrite_steps,
            ));
        }
        let mut state = CombinePassState {
            kind,
            assumptions,
            budget,
            cancel,
            changed: false,
            new_conditions: Vec::new(),
        };
        let next = combine_node(&current, &mut state, 1)?;
        for condition in state.new_conditions {
            let normalized_condition = normalize_condition_basic(&condition, budget, cancel)?;
            if !assumptions.discharges(&normalized_condition) {
                conditions.insert(normalized_condition);
            }
        }
        if !state.changed || next == current {
            current = next;
            break;
        }
        if seen.contains(&next) {
            break;
        }
        seen.insert(next.clone());
        current = next;
    }
    Ok(Simplification {
        expr: current,
        conditions: conditions.into_iter().collect(),
    })
}

fn normalize_condition_basic(
    condition: &Condition,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
) -> Result<Condition, SymbolicError> {
    Ok(match condition {
        Condition::NonZero(expr) => Condition::NonZero(normalize(expr.clone(), budget, cancel)?),
        Condition::Positive(expr) => Condition::Positive(normalize(expr.clone(), budget, cancel)?),
        Condition::Real(expr) => Condition::Real(normalize(expr.clone(), budget, cancel)?),
        Condition::Integer(expr) => Condition::Integer(normalize(expr.clone(), budget, cancel)?),
        Condition::NotEqual { lhs, rhs } => Condition::NotEqual {
            lhs: normalize(lhs.clone(), budget, cancel)?,
            rhs: normalize(rhs.clone(), budget, cancel)?,
        },
    })
}

struct CombinePassState<'a> {
    kind: CombineKind,
    assumptions: &'a AssumptionSet,
    budget: &'a SymbolicBudget,
    cancel: &'a dyn CancelFlag,
    changed: bool,
    new_conditions: Vec<Condition>,
}

fn combine_node(
    expr: &SymbolicExpr,
    state: &mut CombinePassState<'_>,
    depth: usize,
) -> Result<SymbolicExpr, SymbolicError> {
    if depth > state.budget.max_depth {
        return Err(SymbolicError::LimitExceeded {
            kind: LimitKind::Depth,
            observed: depth as u64,
            allowed: state.budget.max_depth as u64,
        });
    }
    checkpoint(state.cancel)?;
    let mut child_changed = false;
    let rebuilt = match expr {
        SymbolicExpr::Add(children) => {
            let mut next = Vec::with_capacity(children.len());
            for child in children {
                let value = combine_node(child, state, depth + 1)?;
                child_changed |= value != *child;
                next.push(value);
            }
            if child_changed {
                normalize_budgeted_cancel(SymbolicExpr::Add(next), state.budget, state.cancel)?
            } else {
                expr.clone()
            }
        }
        SymbolicExpr::Mul(children) => {
            let mut next = Vec::with_capacity(children.len());
            for child in children {
                let value = combine_node(child, state, depth + 1)?;
                child_changed |= value != *child;
                next.push(value);
            }
            if child_changed {
                normalize_budgeted_cancel(SymbolicExpr::Mul(next), state.budget, state.cancel)?
            } else {
                expr.clone()
            }
        }
        SymbolicExpr::Pow { base, exponent } => {
            let new_base = combine_node(base, state, depth + 1)?;
            let new_exponent = combine_node(exponent, state, depth + 1)?;
            child_changed = new_base != **base || new_exponent != **exponent;
            if child_changed {
                normalize_budgeted_cancel(
                    SymbolicExpr::Pow {
                        base: Box::new(new_base),
                        exponent: Box::new(new_exponent),
                    },
                    state.budget,
                    state.cancel,
                )?
            } else {
                expr.clone()
            }
        }
        SymbolicExpr::Call { function, args } => {
            let mut next = Vec::with_capacity(args.len());
            for arg in args {
                let value = combine_node(arg, state, depth + 1)?;
                child_changed |= value != *arg;
                next.push(value);
            }
            if child_changed {
                normalize_budgeted_cancel(
                    SymbolicExpr::Call {
                        function: function.clone(),
                        args: next,
                    },
                    state.budget,
                    state.cancel,
                )?
            } else {
                expr.clone()
            }
        }
        SymbolicExpr::Quantity {
            magnitude,
            dimension,
        } => {
            let value = combine_node(magnitude, state, depth + 1)?;
            if value != **magnitude {
                normalize_budgeted_cancel(
                    SymbolicExpr::Quantity {
                        magnitude: Box::new(value),
                        dimension: *dimension,
                    },
                    state.budget,
                    state.cancel,
                )?
            } else {
                expr.clone()
            }
        }
        SymbolicExpr::Exact(_)
        | SymbolicExpr::Approx(_)
        | SymbolicExpr::Symbol(_)
        | SymbolicExpr::Constant(_) => expr.clone(),
    };
    if child_changed {
        state.changed = true;
    }
    let combined = match state.kind {
        CombineKind::Ln => combine_ln(&rebuilt, state)?,
        CombineKind::Exp => combine_exp(&rebuilt, state)?,
        CombineKind::Trig => combine_trig(&rebuilt, state)?,
        CombineKind::All => {
            let after_ln = combine_ln(&rebuilt, state)?;
            let after_exp = combine_exp(&after_ln, state)?;
            combine_trig(&after_exp, state)?
        }
    };
    if combined != rebuilt {
        state.changed = true;
        Ok(combined)
    } else {
        Ok(rebuilt)
    }
}

fn ln_term(term: &SymbolicExpr) -> Option<(ExactRational, SymbolicExpr)> {
    match term {
        SymbolicExpr::Call {
            function: SymbolicFunction::Builtin(BuiltinFunction::Ln),
            args,
        } if args.len() == 1 => Some((ExactRational::one(), args[0].clone())),
        SymbolicExpr::Mul(factors) => {
            let mut coefficient: Option<ExactRational> = None;
            let mut log_arg: Option<SymbolicExpr> = None;
            for factor in factors {
                match factor {
                    SymbolicExpr::Exact(value) => {
                        if coefficient.is_some() {
                            return None;
                        }
                        coefficient = Some(*value);
                    }
                    SymbolicExpr::Call {
                        function: SymbolicFunction::Builtin(BuiltinFunction::Ln),
                        args,
                    } if args.len() == 1 => {
                        if log_arg.is_some() {
                            return None;
                        }
                        log_arg = Some(args[0].clone());
                    }
                    _ => return None,
                }
            }
            Some((coefficient?, log_arg?))
        }
        _ => None,
    }
}

fn combine_ln(
    expr: &SymbolicExpr,
    state: &mut CombinePassState<'_>,
) -> Result<SymbolicExpr, SymbolicError> {
    let SymbolicExpr::Add(terms) = expr else {
        return Ok(expr.clone());
    };
    let mut log_indices = Vec::new();
    let mut parsed = Vec::new();
    for (index, term) in terms.iter().enumerate() {
        if let Some(pair) = ln_term(term) {
            log_indices.push(index);
            parsed.push(pair);
        }
    }
    if parsed.is_empty() {
        return Ok(expr.clone());
    }
    if parsed.len() == 1 && parsed[0].0 == ExactRational::one() {
        return Ok(expr.clone());
    }
    let mut product_factors = Vec::new();
    for (coefficient, arg) in &parsed {
        if !state.assumptions.is_positive(arg) {
            state.new_conditions.push(Condition::Positive(arg.clone()));
        }
        let factor = if *coefficient == ExactRational::one() {
            arg.clone()
        } else {
            normalize(
                SymbolicExpr::Pow {
                    base: Box::new(arg.clone()),
                    exponent: Box::new(SymbolicExpr::Exact(*coefficient)),
                },
                state.budget,
                state.cancel,
            )?
        };
        product_factors.push(factor);
    }
    let product = if product_factors.len() == 1 {
        product_factors
            .into_iter()
            .next()
            .unwrap_or_else(|| SymbolicExpr::Exact(ExactRational::one()))
    } else {
        normalize(
            SymbolicExpr::Mul(product_factors),
            state.budget,
            state.cancel,
        )?
    };
    let combined_term = SymbolicExpr::Call {
        function: SymbolicFunction::Builtin(BuiltinFunction::Ln),
        args: vec![product],
    };
    let mut remaining = Vec::new();
    for (index, term) in terms.iter().enumerate() {
        if !log_indices.contains(&index) {
            remaining.push(term.clone());
        }
    }
    remaining.push(combined_term);
    if remaining.len() == 1 {
        normalize(
            remaining
                .pop()
                .unwrap_or(SymbolicExpr::Exact(ExactRational::zero())),
            state.budget,
            state.cancel,
        )
    } else {
        normalize(SymbolicExpr::Add(remaining), state.budget, state.cancel)
    }
}

fn exp_factor(factor: &SymbolicExpr) -> Option<(ExactRational, SymbolicExpr)> {
    match factor {
        SymbolicExpr::Call {
            function: SymbolicFunction::Builtin(BuiltinFunction::Exp),
            args,
        } if args.len() == 1 => Some((ExactRational::one(), args[0].clone())),
        SymbolicExpr::Pow { base, exponent } => {
            let SymbolicExpr::Call {
                function: SymbolicFunction::Builtin(BuiltinFunction::Exp),
                args,
            } = base.as_ref()
            else {
                return None;
            };
            if args.len() != 1 {
                return None;
            }
            let SymbolicExpr::Exact(value) = exponent.as_ref() else {
                return None;
            };
            if !value.is_integer() {
                return None;
            }
            Some((*value, args[0].clone()))
        }
        _ => None,
    }
}

fn combine_exp(
    expr: &SymbolicExpr,
    state: &mut CombinePassState<'_>,
) -> Result<SymbolicExpr, SymbolicError> {
    match expr {
        SymbolicExpr::Mul(factors) => {
            let mut exp_indices = Vec::new();
            let mut exp_parts = Vec::new();
            for (index, factor) in factors.iter().enumerate() {
                if let Some(pair) = exp_factor(factor) {
                    exp_indices.push(index);
                    exp_parts.push(pair);
                }
            }
            if exp_parts.is_empty() {
                return Ok(expr.clone());
            }
            if exp_parts.len() == 1 && exp_parts[0].0 == ExactRational::one() {
                return Ok(expr.clone());
            }
            let mut exponent_terms = Vec::new();
            for (coefficient, arg) in &exp_parts {
                if *coefficient == ExactRational::one() {
                    exponent_terms.push(arg.clone());
                } else {
                    exponent_terms.push(normalize(
                        SymbolicExpr::Mul(vec![SymbolicExpr::Exact(*coefficient), arg.clone()]),
                        state.budget,
                        state.cancel,
                    )?);
                }
            }
            let exponent = if exponent_terms.len() == 1 {
                exponent_terms
                    .into_iter()
                    .next()
                    .unwrap_or(SymbolicExpr::Exact(ExactRational::zero()))
            } else {
                normalize(
                    SymbolicExpr::Add(exponent_terms),
                    state.budget,
                    state.cancel,
                )?
            };
            let new_factor = SymbolicExpr::Call {
                function: SymbolicFunction::Builtin(BuiltinFunction::Exp),
                args: vec![exponent],
            };
            let mut next = Vec::new();
            for (index, factor) in factors.iter().enumerate() {
                if !exp_indices.contains(&index) {
                    next.push(factor.clone());
                }
            }
            next.push(new_factor);
            if next.len() == 1 {
                normalize(
                    next.pop()
                        .unwrap_or(SymbolicExpr::Exact(ExactRational::one())),
                    state.budget,
                    state.cancel,
                )
            } else {
                normalize(SymbolicExpr::Mul(next), state.budget, state.cancel)
            }
        }
        SymbolicExpr::Pow { exponent, .. } => {
            let SymbolicExpr::Exact(value) = exponent.as_ref() else {
                return Ok(expr.clone());
            };
            if !value.is_integer() {
                return Ok(expr.clone());
            }
            let Some((coefficient, arg)) = exp_factor(expr) else {
                return Ok(expr.clone());
            };
            let product = if coefficient == ExactRational::one() {
                arg
            } else {
                normalize(
                    SymbolicExpr::Mul(vec![SymbolicExpr::Exact(coefficient), arg]),
                    state.budget,
                    state.cancel,
                )?
            };
            normalize(
                SymbolicExpr::Call {
                    function: SymbolicFunction::Builtin(BuiltinFunction::Exp),
                    args: vec![product],
                },
                state.budget,
                state.cancel,
            )
        }
        _ => Ok(expr.clone()),
    }
}

fn trig_call(expr: &SymbolicExpr) -> Option<(bool, SymbolicExpr)> {
    let SymbolicExpr::Call {
        function: SymbolicFunction::Builtin(builtin),
        args,
    } = expr
    else {
        return None;
    };
    if args.len() != 1 {
        return None;
    }
    match builtin {
        BuiltinFunction::Sin => Some((true, args[0].clone())),
        BuiltinFunction::Cos => Some((false, args[0].clone())),
        _ => None,
    }
}

fn combine_trig(
    expr: &SymbolicExpr,
    state: &mut CombinePassState<'_>,
) -> Result<SymbolicExpr, SymbolicError> {
    match expr {
        SymbolicExpr::Pow { base, exponent } => {
            let SymbolicExpr::Exact(value) = exponent.as_ref() else {
                return Ok(expr.clone());
            };
            if *value != ExactRational::new(2, 1).unwrap_or(ExactRational::zero()) {
                return Ok(expr.clone());
            }
            let Some((is_sin, arg)) = trig_call(base) else {
                return Ok(expr.clone());
            };
            let two_arg = normalize(
                SymbolicExpr::Add(vec![arg.clone(), arg.clone()]),
                state.budget,
                state.cancel,
            )?;
            let half = ExactRational::new_with_budget(1, 2, state.budget)?;
            let cos_term = SymbolicExpr::Mul(vec![
                SymbolicExpr::Exact(half),
                SymbolicExpr::Call {
                    function: SymbolicFunction::Builtin(BuiltinFunction::Cos),
                    args: vec![two_arg],
                },
            ]);
            let second = if is_sin {
                normalize(
                    SymbolicExpr::Mul(vec![
                        SymbolicExpr::Exact(rational_integer(-1, state.budget)?),
                        cos_term,
                    ]),
                    state.budget,
                    state.cancel,
                )?
            } else {
                normalize(cos_term, state.budget, state.cancel)?
            };
            normalize(
                SymbolicExpr::Add(vec![SymbolicExpr::Exact(half), second]),
                state.budget,
                state.cancel,
            )
        }
        SymbolicExpr::Mul(factors) => {
            let mut trig_positions = Vec::new();
            let mut trig_factors = Vec::new();
            for (index, factor) in factors.iter().enumerate() {
                if let Some(parsed) = trig_call(factor) {
                    trig_positions.push(index);
                    trig_factors.push(parsed);
                    if trig_factors.len() == 2 {
                        break;
                    }
                }
            }
            if trig_factors.len() < 2 {
                return Ok(expr.clone());
            }
            let (first_is_sin, first_arg) = &trig_factors[0];
            let (second_is_sin, second_arg) = &trig_factors[1];
            let mut other_factors = Vec::new();
            for (index, factor) in factors.iter().enumerate() {
                if !trig_positions.contains(&index) {
                    other_factors.push(factor.clone());
                }
            }
            let sum_arg = normalize(
                SymbolicExpr::Add(vec![first_arg.clone(), second_arg.clone()]),
                state.budget,
                state.cancel,
            )?;
            let diff_arg = normalize(
                SymbolicExpr::Add(vec![
                    first_arg.clone(),
                    normalize(
                        SymbolicExpr::Mul(vec![
                            SymbolicExpr::Exact(rational_integer(-1, state.budget)?),
                            second_arg.clone(),
                        ]),
                        state.budget,
                        state.cancel,
                    )?,
                ]),
                state.budget,
                state.cancel,
            )?;
            let (first_call, second_call, second_negative) = match (*first_is_sin, *second_is_sin) {
                (true, true) => (
                    SymbolicExpr::Call {
                        function: SymbolicFunction::Builtin(BuiltinFunction::Cos),
                        args: vec![diff_arg],
                    },
                    SymbolicExpr::Call {
                        function: SymbolicFunction::Builtin(BuiltinFunction::Cos),
                        args: vec![sum_arg],
                    },
                    true,
                ),
                (false, false) => (
                    SymbolicExpr::Call {
                        function: SymbolicFunction::Builtin(BuiltinFunction::Cos),
                        args: vec![diff_arg],
                    },
                    SymbolicExpr::Call {
                        function: SymbolicFunction::Builtin(BuiltinFunction::Cos),
                        args: vec![sum_arg],
                    },
                    false,
                ),
                (true, false) => (
                    SymbolicExpr::Call {
                        function: SymbolicFunction::Builtin(BuiltinFunction::Sin),
                        args: vec![sum_arg],
                    },
                    SymbolicExpr::Call {
                        function: SymbolicFunction::Builtin(BuiltinFunction::Sin),
                        args: vec![diff_arg],
                    },
                    false,
                ),
                (false, true) => {
                    let sin_arg = second_arg.clone();
                    let cos_arg = first_arg.clone();
                    let sin_sum = normalize(
                        SymbolicExpr::Add(vec![sin_arg.clone(), cos_arg.clone()]),
                        state.budget,
                        state.cancel,
                    )?;
                    let sin_diff = normalize(
                        SymbolicExpr::Add(vec![
                            sin_arg,
                            normalize(
                                SymbolicExpr::Mul(vec![
                                    SymbolicExpr::Exact(rational_integer(-1, state.budget)?),
                                    cos_arg,
                                ]),
                                state.budget,
                                state.cancel,
                            )?,
                        ]),
                        state.budget,
                        state.cancel,
                    )?;
                    (
                        SymbolicExpr::Call {
                            function: SymbolicFunction::Builtin(BuiltinFunction::Sin),
                            args: vec![sin_sum],
                        },
                        SymbolicExpr::Call {
                            function: SymbolicFunction::Builtin(BuiltinFunction::Sin),
                            args: vec![sin_diff],
                        },
                        false,
                    )
                }
            };
            let half = ExactRational::new_with_budget(1, 2, state.budget)?;
            let build_term = |call: SymbolicExpr,
                              coefficient: ExactRational,
                              state: &mut CombinePassState<'_>|
             -> Result<SymbolicExpr, SymbolicError> {
                let mut term_factors = vec![SymbolicExpr::Exact(coefficient), call];
                term_factors.extend(other_factors.iter().cloned());
                normalize(SymbolicExpr::Mul(term_factors), state.budget, state.cancel)
            };
            let first_term = build_term(first_call, half, state)?;
            let second_coefficient = if second_negative {
                rational_integer(-1, state.budget)?.mul(half, state.budget)?
            } else {
                half
            };
            let second_term = build_term(second_call, second_coefficient, state)?;
            normalize(
                SymbolicExpr::Add(vec![first_term, second_term]),
                state.budget,
                state.cancel,
            )
        }
        _ => Ok(expr.clone()),
    }
}

// ---------------------------------------------------------------------------
// float
// ---------------------------------------------------------------------------

pub(crate) fn float_expression(
    expr: &SymbolicExpr,
    digits: Option<u32>,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
) -> Result<SymbolicExpr, SymbolicError> {
    if let Some(digits) = digits
        && (digits == 0 || digits > 1000)
    {
        return Err(SymbolicError::InvalidInput {
            message: format!("float digits must be between 1 and 1000, found {digits}"),
        });
    }
    let converted = float_convert(expr, budget, cancel, 1)?;
    let rounded = convert_approx_leaves(&converted, digits, budget, cancel, 1)?;
    normalize(rounded, budget, cancel)
}

fn float_convert(
    expr: &SymbolicExpr,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
    depth: usize,
) -> Result<SymbolicExpr, SymbolicError> {
    if depth > budget.max_depth {
        return Err(SymbolicError::LimitExceeded {
            kind: LimitKind::Depth,
            observed: depth as u64,
            allowed: budget.max_depth as u64,
        });
    }
    checkpoint(cancel)?;
    match expr {
        SymbolicExpr::Exact(value) => Ok(SymbolicExpr::Approx(ApproxF64::new(value.to_f64()?)?)),
        SymbolicExpr::Approx(value) => Ok(SymbolicExpr::Approx(*value)),
        SymbolicExpr::Constant(Constant::Pi) => {
            Ok(SymbolicExpr::Approx(ApproxF64::new(std::f64::consts::PI)?))
        }
        SymbolicExpr::Constant(Constant::E) => {
            Ok(SymbolicExpr::Approx(ApproxF64::new(std::f64::consts::E)?))
        }
        SymbolicExpr::Constant(Constant::ImaginaryUnit) | SymbolicExpr::Symbol(_) => {
            Ok(expr.clone())
        }
        SymbolicExpr::Add(terms) => {
            let mut converted = Vec::with_capacity(terms.len());
            for term in terms {
                converted.push(float_convert(term, budget, cancel, depth + 1)?);
            }
            let rebuilt = normalize(SymbolicExpr::Add(converted), budget, cancel)?;
            maybe_evaluate(rebuilt, budget, cancel, depth)
        }
        SymbolicExpr::Mul(factors) => {
            let mut converted = Vec::with_capacity(factors.len());
            for factor in factors {
                // A sign stays exact so that it does not show up as `-1.0*x`.
                converted.push(match factor {
                    SymbolicExpr::Exact(value) if value.as_integer() == Some(-1) => factor.clone(),
                    other => float_convert(other, budget, cancel, depth + 1)?,
                });
            }
            let rebuilt = normalize(SymbolicExpr::Mul(converted), budget, cancel)?;
            maybe_evaluate(rebuilt, budget, cancel, depth)
        }
        SymbolicExpr::Pow { base, exponent } => {
            let converted_base = float_convert(base, budget, cancel, depth + 1)?;
            let converted_exponent = match exponent.as_ref() {
                // `x^2` keeps its exponent.
                SymbolicExpr::Exact(value) if value.is_integer() => (**exponent).clone(),
                other => float_convert(other, budget, cancel, depth + 1)?,
            };
            let rebuilt = normalize(
                SymbolicExpr::Pow {
                    base: Box::new(converted_base),
                    exponent: Box::new(converted_exponent),
                },
                budget,
                cancel,
            )?;
            maybe_evaluate(rebuilt, budget, cancel, depth)
        }
        SymbolicExpr::Call { function, args } => {
            let mut converted = Vec::with_capacity(args.len());
            for arg in args {
                converted.push(float_convert(arg, budget, cancel, depth + 1)?);
            }
            let rebuilt = normalize(
                SymbolicExpr::Call {
                    function: function.clone(),
                    args: converted,
                },
                budget,
                cancel,
            )?;
            maybe_evaluate(rebuilt, budget, cancel, depth)
        }
        SymbolicExpr::Quantity {
            magnitude,
            dimension,
        } => {
            let converted = float_convert(magnitude, budget, cancel, depth + 1)?;
            normalize(
                SymbolicExpr::Quantity {
                    magnitude: Box::new(converted),
                    dimension: *dimension,
                },
                budget,
                cancel,
            )
        }
    }
}

fn maybe_evaluate(
    expr: SymbolicExpr,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
    depth: usize,
) -> Result<SymbolicExpr, SymbolicError> {
    if is_f64_evaluable(&expr) {
        let value = crate::numeric::evaluate_f64(&expr)?;
        let _ = (budget, cancel, depth);
        Ok(SymbolicExpr::Approx(ApproxF64::new(value)?))
    } else {
        Ok(expr)
    }
}

fn is_f64_evaluable(expr: &SymbolicExpr) -> bool {
    let mut stack = vec![expr];
    while let Some(current) = stack.pop() {
        match current {
            SymbolicExpr::Exact(_) | SymbolicExpr::Approx(_) => {}
            SymbolicExpr::Constant(Constant::Pi | Constant::E) => {}
            SymbolicExpr::Constant(Constant::ImaginaryUnit) => return false,
            SymbolicExpr::Symbol(_) | SymbolicExpr::Quantity { .. } => return false,
            SymbolicExpr::Add(terms) | SymbolicExpr::Mul(terms) => {
                stack.extend(terms.iter());
            }
            SymbolicExpr::Pow { base, exponent } => {
                stack.push(base);
                stack.push(exponent);
            }
            SymbolicExpr::Call { function, args } => {
                if !matches!(function, SymbolicFunction::Builtin(_)) {
                    return false;
                }
                stack.extend(args.iter());
            }
        }
    }
    true
}

fn convert_approx_leaves(
    expr: &SymbolicExpr,
    digits: Option<u32>,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
    depth: usize,
) -> Result<SymbolicExpr, SymbolicError> {
    if digits.is_none() {
        return Ok(expr.clone());
    }
    let Some(digits) = digits else {
        return Ok(expr.clone());
    };
    if depth > budget.max_depth {
        return Err(SymbolicError::LimitExceeded {
            kind: LimitKind::Depth,
            observed: depth as u64,
            allowed: budget.max_depth as u64,
        });
    }
    checkpoint(cancel)?;
    match expr {
        SymbolicExpr::Approx(value) => {
            let rounded = round_significant(value.value(), digits)?;
            Ok(SymbolicExpr::Approx(ApproxF64::new(rounded)?))
        }
        SymbolicExpr::Add(terms) => {
            let mut converted = Vec::with_capacity(terms.len());
            for term in terms {
                converted.push(convert_approx_leaves(
                    term,
                    Some(digits),
                    budget,
                    cancel,
                    depth + 1,
                )?);
            }
            normalize(SymbolicExpr::Add(converted), budget, cancel)
        }
        SymbolicExpr::Mul(factors) => {
            let mut converted = Vec::with_capacity(factors.len());
            for factor in factors {
                converted.push(convert_approx_leaves(
                    factor,
                    Some(digits),
                    budget,
                    cancel,
                    depth + 1,
                )?);
            }
            normalize(SymbolicExpr::Mul(converted), budget, cancel)
        }
        SymbolicExpr::Pow { base, exponent } => {
            let converted_base =
                convert_approx_leaves(base, Some(digits), budget, cancel, depth + 1)?;
            let converted_exponent =
                convert_approx_leaves(exponent, Some(digits), budget, cancel, depth + 1)?;
            normalize(
                SymbolicExpr::Pow {
                    base: Box::new(converted_base),
                    exponent: Box::new(converted_exponent),
                },
                budget,
                cancel,
            )
        }
        SymbolicExpr::Call { function, args } => {
            let mut converted = Vec::with_capacity(args.len());
            for arg in args {
                converted.push(convert_approx_leaves(
                    arg,
                    Some(digits),
                    budget,
                    cancel,
                    depth + 1,
                )?);
            }
            normalize(
                SymbolicExpr::Call {
                    function: function.clone(),
                    args: converted,
                },
                budget,
                cancel,
            )
        }
        SymbolicExpr::Quantity {
            magnitude,
            dimension,
        } => {
            let converted =
                convert_approx_leaves(magnitude, Some(digits), budget, cancel, depth + 1)?;
            normalize(
                SymbolicExpr::Quantity {
                    magnitude: Box::new(converted),
                    dimension: *dimension,
                },
                budget,
                cancel,
            )
        }
        SymbolicExpr::Exact(_) | SymbolicExpr::Symbol(_) | SymbolicExpr::Constant(_) => {
            Ok(expr.clone())
        }
    }
}

// ---------------------------------------------------------------------------
// explicit
// ---------------------------------------------------------------------------

pub(crate) fn explicit_expression(
    expr: SymbolicExpr,
    variables: &[Symbol],
    definitions: &BTreeMap<Symbol, SymbolicExpr>,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
) -> Result<ExplicitResult, SymbolicError> {
    let original = expr;
    let seeds: BTreeSet<Symbol> = if variables.is_empty() {
        original.symbols()
    } else {
        variables.iter().cloned().collect()
    };
    // Expand the target set to include defined dependencies.
    let mut targets: BTreeSet<Symbol> = BTreeSet::new();
    let mut worklist: Vec<Symbol> = seeds.into_iter().collect();
    while let Some(symbol) = worklist.pop() {
        checkpoint(cancel)?;
        if !targets.insert(symbol.clone()) {
            continue;
        }
        if let Some(definition) = definitions.get(&symbol) {
            for dependency in definition.symbols() {
                if definitions.contains_key(&dependency) && !targets.contains(&dependency) {
                    worklist.push(dependency);
                }
            }
        }
        if targets.len() > budget.max_terms {
            return Err(SymbolicError::limit(
                LimitKind::Nodes,
                targets.len(),
                budget.max_terms,
            ));
        }
    }
    let defined_targets: BTreeSet<Symbol> = targets
        .into_iter()
        .filter(|symbol| definitions.contains_key(symbol))
        .collect();
    let mut order: Vec<Symbol> = Vec::new();
    let mut visiting: BTreeSet<Symbol> = BTreeSet::new();
    let mut visited: BTreeSet<Symbol> = BTreeSet::new();
    let mut stack: Vec<(Symbol, bool)> = defined_targets
        .iter()
        .rev()
        .map(|symbol| (symbol.clone(), false))
        .collect();
    while let Some((symbol, expanded)) = stack.pop() {
        checkpoint(cancel)?;
        if expanded {
            visiting.remove(&symbol);
            if visited.insert(symbol.clone()) {
                order.push(symbol);
            }
            continue;
        }
        if visited.contains(&symbol) {
            continue;
        }
        if !visiting.insert(symbol.clone()) {
            return Err(SymbolicError::InvalidInput {
                message: format!("circular symbolic definition involving '{symbol}'"),
            });
        }
        stack.push((symbol.clone(), true));
        if let Some(definition) = definitions.get(&symbol) {
            let mut dependencies: Vec<Symbol> = definition
                .symbols()
                .into_iter()
                .filter(|dependency| defined_targets.contains(dependency))
                .collect();
            dependencies.sort();
            for dependency in dependencies.into_iter().rev() {
                if !visited.contains(&dependency) {
                    stack.push((dependency, false));
                }
            }
        }
    }
    // Resolve definitions recursively in dependency order.
    let mut resolved: BTreeMap<Symbol, SymbolicExpr> = BTreeMap::new();
    for symbol in &order {
        let Some(definition) = definitions.get(symbol) else {
            continue;
        };
        let value = resolve_definition(definition, &order, &resolved, budget, cancel, 1)?;
        resolved.insert(symbol.clone(), value);
    }
    let mut current = original.clone();
    let mut steps = Vec::new();
    for symbol in order {
        checkpoint(cancel)?;
        let Some(definition) = resolved.get(&symbol) else {
            continue;
        };
        if !current.contains_symbol(&symbol) {
            continue;
        }
        let replacement = definition.clone();
        let target = SymbolicExpr::Symbol(symbol.clone());
        substitute_all(&mut current, &target, &replacement, budget, cancel)?;
        steps.push(ExplicitStep {
            symbol,
            definition: replacement,
            expression_after: current.clone(),
        });
    }
    Ok(ExplicitResult {
        original,
        steps,
        result: current,
    })
}

fn resolve_definition(
    expr: &SymbolicExpr,
    target_order: &[Symbol],
    resolved: &BTreeMap<Symbol, SymbolicExpr>,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
    depth: usize,
) -> Result<SymbolicExpr, SymbolicError> {
    if depth > budget.max_depth {
        return Err(SymbolicError::LimitExceeded {
            kind: LimitKind::Depth,
            observed: depth as u64,
            allowed: budget.max_depth as u64,
        });
    }
    checkpoint(cancel)?;
    match expr {
        SymbolicExpr::Symbol(symbol) => {
            if target_order.contains(symbol)
                && let Some(value) = resolved.get(symbol)
            {
                return Ok(value.clone());
            }
            Ok(expr.clone())
        }
        SymbolicExpr::Add(terms) => {
            let mut next = Vec::with_capacity(terms.len());
            for term in terms {
                next.push(resolve_definition(
                    term,
                    target_order,
                    resolved,
                    budget,
                    cancel,
                    depth + 1,
                )?);
            }
            normalize(SymbolicExpr::Add(next), budget, cancel)
        }
        SymbolicExpr::Mul(factors) => {
            let mut next = Vec::with_capacity(factors.len());
            for factor in factors {
                next.push(resolve_definition(
                    factor,
                    target_order,
                    resolved,
                    budget,
                    cancel,
                    depth + 1,
                )?);
            }
            normalize(SymbolicExpr::Mul(next), budget, cancel)
        }
        SymbolicExpr::Pow { base, exponent } => {
            let new_base =
                resolve_definition(base, target_order, resolved, budget, cancel, depth + 1)?;
            let new_exponent =
                resolve_definition(exponent, target_order, resolved, budget, cancel, depth + 1)?;
            normalize(
                SymbolicExpr::Pow {
                    base: Box::new(new_base),
                    exponent: Box::new(new_exponent),
                },
                budget,
                cancel,
            )
        }
        SymbolicExpr::Call { function, args } => {
            let mut next = Vec::with_capacity(args.len());
            for arg in args {
                next.push(resolve_definition(
                    arg,
                    target_order,
                    resolved,
                    budget,
                    cancel,
                    depth + 1,
                )?);
            }
            normalize(
                SymbolicExpr::Call {
                    function: function.clone(),
                    args: next,
                },
                budget,
                cancel,
            )
        }
        SymbolicExpr::Quantity {
            magnitude,
            dimension,
        } => {
            let next =
                resolve_definition(magnitude, target_order, resolved, budget, cancel, depth + 1)?;
            normalize(
                SymbolicExpr::Quantity {
                    magnitude: Box::new(next),
                    dimension: *dimension,
                },
                budget,
                cancel,
            )
        }
        SymbolicExpr::Exact(_) | SymbolicExpr::Approx(_) | SymbolicExpr::Constant(_) => {
            Ok(expr.clone())
        }
    }
}
