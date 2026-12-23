//! Symbolic limits: substitution, series, L'Hôpital and infinity asymptotics.

use crate::assume::AssumptionSet;
use crate::canonical::normalize_budgeted_cancel_ref;
use crate::command::{LimitDirection, LimitResult};
use crate::error::{CancelFlag, DomainError, SymbolicBudget, SymbolicError, checkpoint};
use crate::exact::ExactRational;
use crate::expr::{BuiltinFunction, Constant, Symbol, SymbolicExpr, SymbolicFunction};
use crate::series::{laurent_around, leading_term};
use crate::util;

/// Evaluate a symbolic limit.
pub(crate) fn limit_expression(
    expr: &SymbolicExpr,
    variable: &Symbol,
    point: &SymbolicExpr,
    direction: LimitDirection,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
) -> Result<LimitResult, SymbolicError> {
    let expr = normalize_budgeted_cancel_ref(expr, budget, cancel)?;
    let point = normalize_budgeted_cancel_ref(point, budget, cancel)?;
    let result = if let Some(sign) = util::infinity_symbol(&point) {
        limit_at_infinity(&expr, variable, sign, direction, budget, cancel, 0)?
    } else {
        limit_finite(&expr, variable, &point, direction, budget, cancel, 0)?
    };
    if let LimitResult::Finite(value) = result {
        if let Ok(simplified) = crate::rewrite::simplify_expression(
            &value,
            &AssumptionSet::default(),
            budget,
            false,
            false,
            cancel,
        ) {
            return Ok(LimitResult::Finite(simplified.expr));
        }
        return Ok(LimitResult::Finite(value));
    }
    Ok(result)
}

fn limit_finite(
    expr: &SymbolicExpr,
    variable: &Symbol,
    point: &SymbolicExpr,
    direction: LimitDirection,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
    depth: usize,
) -> Result<LimitResult, SymbolicError> {
    if depth > budget.max_depth.min(32) {
        return Err(SymbolicError::Unsupported {
            operation: "limit",
            reason: "limit recursion depth exceeded".into(),
        });
    }
    checkpoint(cancel)?;
    if point.contains_symbol(variable) {
        return Err(SymbolicError::InvalidInput {
            message: "limit point must not contain the limit variable".into(),
        });
    }
    if util::is_free_of(expr, variable) {
        if contains_singular(expr) {
            return Err(SymbolicError::Domain(DomainError::DivisionByZero));
        }
        return Ok(LimitResult::Finite(expr.clone()));
    }
    let max_degree = budget.max_series_order.min(12) as i32;
    match laurent_around(expr, variable, point, max_degree, budget, cancel) {
        Ok(series) => {
            if let Some((exponent, coefficient)) = leading_term(&series) {
                if exponent > 0 {
                    return Ok(LimitResult::Finite(util::zero()));
                }
                if exponent == 0 {
                    return Ok(LimitResult::Finite(coefficient));
                }
                return pole_limit(&coefficient, -exponent, direction, budget, cancel);
            }
            // Identically zero series.
            return Ok(LimitResult::Finite(util::zero()));
        }
        Err(SymbolicError::LimitExceeded { .. }) => {
            // Series order overflow should surface, not be hidden by a wrong
            // fallback.
        }
        Err(SymbolicError::Unsupported { .. }) | Err(SymbolicError::Domain(_)) => {}
        Err(other) => return Err(other),
    }
    // L'Hôpital fallback for smooth quotients.
    if let Some(result) = lhopital(expr, variable, point, budget, cancel)? {
        return Ok(result);
    }
    // Identities involving absolute values are direction-sensitive.
    if let Some(rewritten) =
        rewrite_absolute_by_direction(expr, variable, point, direction, budget, cancel)?
    {
        return limit_finite(
            &rewritten,
            variable,
            point,
            direction,
            budget,
            cancel,
            depth + 1,
        );
    }
    if direction == LimitDirection::Both {
        let right = limit_finite(
            expr,
            variable,
            point,
            LimitDirection::Right,
            budget,
            cancel,
            depth + 1,
        )?;
        let left = limit_finite(
            expr,
            variable,
            point,
            LimitDirection::Left,
            budget,
            cancel,
            depth + 1,
        )?;
        return Ok(combine_one_sided(left, right));
    }
    // Direct substitution when no hidden denominator vanishes at the point.
    if is_safe_for_direct_substitution(expr, variable, point, budget, cancel)? {
        let substituted = util::substitute_var(expr, variable, point, budget, cancel)?;
        if !contains_singular(&substituted) && !substituted.contains_symbol(variable) {
            return Ok(LimitResult::Finite(substituted));
        }
    }
    if let Some(result) =
        limit_finite_call(expr, variable, point, direction, budget, cancel, depth)?
    {
        return Ok(result);
    }
    Err(SymbolicError::Unsupported {
        operation: "limit",
        reason: "limit could not be determined in the supported subset".into(),
    })
}

fn limit_finite_call(
    expr: &SymbolicExpr,
    variable: &Symbol,
    point: &SymbolicExpr,
    direction: LimitDirection,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
    depth: usize,
) -> Result<Option<LimitResult>, SymbolicError> {
    let SymbolicExpr::Call {
        function: SymbolicFunction::Builtin(builtin),
        args,
    } = expr
    else {
        return Ok(None);
    };
    if args.len() != 1 {
        return Ok(None);
    }
    let inner = match limit_finite(
        &args[0],
        variable,
        point,
        direction,
        budget,
        cancel,
        depth + 1,
    ) {
        Ok(value) => value,
        Err(SymbolicError::Unsupported { .. }) => return Ok(None),
        Err(error) => return Err(error),
    };
    match builtin {
        BuiltinFunction::Exp => match inner {
            LimitResult::Finite(value) => Ok(Some(LimitResult::Finite(util::builtin(
                BuiltinFunction::Exp,
                vec![value],
                budget,
                cancel,
            )?))),
            LimitResult::PositiveInfinity => Ok(Some(LimitResult::PositiveInfinity)),
            LimitResult::NegativeInfinity => Ok(Some(LimitResult::Finite(util::zero()))),
            _ => Ok(Some(LimitResult::DoesNotExist)),
        },
        BuiltinFunction::Ln | BuiltinFunction::Log10 | BuiltinFunction::Log2 => match inner {
            LimitResult::Finite(value) => {
                if value.is_zero() {
                    return Ok(Some(match direction {
                        LimitDirection::Right => LimitResult::NegativeInfinity,
                        LimitDirection::Left => LimitResult::ComplexInfinity,
                        LimitDirection::Both => LimitResult::DoesNotExist,
                    }));
                }
                if matches!(&value, SymbolicExpr::Exact(exact) if exact.is_positive()) {
                    return Ok(Some(LimitResult::Finite(util::builtin(
                        *builtin,
                        vec![value],
                        budget,
                        cancel,
                    )?)));
                }
                Ok(None)
            }
            LimitResult::PositiveInfinity => Ok(Some(LimitResult::PositiveInfinity)),
            LimitResult::NegativeInfinity | LimitResult::ComplexInfinity => {
                Ok(Some(LimitResult::DoesNotExist))
            }
            LimitResult::DoesNotExist => Ok(Some(LimitResult::DoesNotExist)),
        },
        _ => Ok(None),
    }
}

fn combine_one_sided(left: LimitResult, right: LimitResult) -> LimitResult {
    if left == right {
        left
    } else {
        LimitResult::DoesNotExist
    }
}

fn pole_limit(
    coefficient: &SymbolicExpr,
    pole_order: i32,
    direction: LimitDirection,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
) -> Result<LimitResult, SymbolicError> {
    let coefficient_sign = real_sign(coefficient, budget, cancel)?;
    let Some(coefficient_sign) = coefficient_sign else {
        if contains_complex_unit(coefficient) {
            return Ok(LimitResult::ComplexInfinity);
        }
        return Ok(LimitResult::DoesNotExist);
    };
    if coefficient_sign == 0 {
        return Ok(LimitResult::Finite(util::zero()));
    }
    let order = pole_order.unsigned_abs();
    let direction_sign = match direction {
        LimitDirection::Both => {
            if order % 2 == 1 {
                return Ok(LimitResult::DoesNotExist);
            }
            1
        }
        LimitDirection::Right => 1,
        LimitDirection::Left => {
            if order % 2 == 1 {
                -1
            } else {
                1
            }
        }
    };
    let sign = coefficient_sign * direction_sign;
    if sign > 0 {
        Ok(LimitResult::PositiveInfinity)
    } else {
        Ok(LimitResult::NegativeInfinity)
    }
}

fn contains_complex_unit(expr: &SymbolicExpr) -> bool {
    let mut stack = vec![expr];
    while let Some(current) = stack.pop() {
        match current {
            SymbolicExpr::Constant(Constant::ImaginaryUnit) => return true,
            SymbolicExpr::Add(children) | SymbolicExpr::Mul(children) => {
                stack.extend(children.iter());
            }
            SymbolicExpr::Pow { base, exponent } => {
                stack.push(base);
                stack.push(exponent);
            }
            SymbolicExpr::Call { args, .. } => stack.extend(args.iter()),
            SymbolicExpr::Quantity { magnitude, .. } => stack.push(magnitude),
            _ => {}
        }
    }
    false
}

/// Best-effort real sign of a constant expression: `Some(1)`, `Some(-1)`,
/// `Some(0)` or `None` when it cannot be established.
fn real_sign(
    expr: &SymbolicExpr,
    _budget: &SymbolicBudget,
    _cancel: &dyn CancelFlag,
) -> Result<Option<i8>, SymbolicError> {
    match expr {
        SymbolicExpr::Exact(value) => Ok(Some(value.signum())),
        SymbolicExpr::Approx(value) => {
            let number = value.value();
            Ok(Some(if number > 0.0 {
                1
            } else if number < 0.0 {
                -1
            } else {
                0
            }))
        }
        SymbolicExpr::Constant(Constant::Pi | Constant::E) => Ok(Some(1)),
        SymbolicExpr::Constant(Constant::ImaginaryUnit) => Ok(None),
        SymbolicExpr::Add(terms) => {
            let mut sign = 0i8;
            for term in terms {
                let Some(term_sign) = real_sign(term, _budget, _cancel)? else {
                    return Ok(None);
                };
                if term_sign == 0 {
                    continue;
                }
                if sign == 0 {
                    sign = term_sign;
                } else if sign != term_sign {
                    return Ok(None);
                }
            }
            Ok(Some(sign))
        }
        SymbolicExpr::Mul(factors) => {
            let mut sign = 1i8;
            for factor in factors {
                let Some(factor_sign) = real_sign(factor, _budget, _cancel)? else {
                    return Ok(None);
                };
                sign *= factor_sign;
                if sign == 0 {
                    return Ok(Some(0));
                }
            }
            Ok(Some(sign))
        }
        SymbolicExpr::Pow { base, exponent } => {
            let Some(base_sign) = real_sign(base, _budget, _cancel)? else {
                return Ok(None);
            };
            if let SymbolicExpr::Exact(value) = exponent.as_ref() {
                if value.is_integer() {
                    let Some(power) = value.as_integer() else {
                        return Ok(None);
                    };
                    if base_sign == 0 {
                        return Ok(if power > 0 { Some(0) } else { None });
                    }
                    if base_sign > 0 {
                        return Ok(Some(1));
                    }
                    return Ok(Some(if power % 2 == 0 { 1 } else { -1 }));
                }
                if value.is_positive() && base_sign > 0 {
                    return Ok(Some(1));
                }
            }
            Ok(None)
        }
        _ => Ok(None),
    }
}

fn contains_singular(expr: &SymbolicExpr) -> bool {
    let mut stack = vec![expr];
    while let Some(current) = stack.pop() {
        match current {
            SymbolicExpr::Pow { base, exponent } => {
                if let SymbolicExpr::Exact(base_value) = base.as_ref()
                    && base_value.is_zero()
                {
                    match exponent.as_ref() {
                        SymbolicExpr::Exact(exp_value) => {
                            if exp_value.is_zero() || exp_value.is_negative() {
                                return true;
                            }
                        }
                        _ => return true,
                    }
                }
                stack.push(base);
                stack.push(exponent);
            }
            SymbolicExpr::Call {
                function: SymbolicFunction::Builtin(builtin),
                args,
            } => {
                if matches!(
                    builtin,
                    BuiltinFunction::Ln | BuiltinFunction::Log10 | BuiltinFunction::Log2
                ) && let Some(SymbolicExpr::Exact(value)) = args.first()
                    && value.is_zero()
                {
                    return true;
                }
                stack.extend(args.iter());
            }
            SymbolicExpr::Add(children) | SymbolicExpr::Mul(children) => {
                stack.extend(children.iter());
            }
            SymbolicExpr::Call { args, .. } => stack.extend(args.iter()),
            SymbolicExpr::Quantity { magnitude, .. } => stack.push(magnitude),
            _ => {}
        }
    }
    false
}

fn value_at(
    expr: &SymbolicExpr,
    variable: &Symbol,
    point: &SymbolicExpr,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
) -> Result<SymbolicExpr, SymbolicError> {
    util::substitute_var(expr, variable, point, budget, cancel)
}

fn is_safe_for_direct_substitution(
    expr: &SymbolicExpr,
    variable: &Symbol,
    point: &SymbolicExpr,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
) -> Result<bool, SymbolicError> {
    checkpoint(cancel)?;
    match expr {
        SymbolicExpr::Add(children) | SymbolicExpr::Mul(children) => {
            for child in children {
                if !is_safe_for_direct_substitution(child, variable, point, budget, cancel)? {
                    return Ok(false);
                }
            }
            Ok(true)
        }
        SymbolicExpr::Pow { base, exponent } => {
            let exponent_exact = match exponent.as_ref() {
                SymbolicExpr::Exact(value) => Some(*value),
                _ => None,
            };
            let risky_power = match exponent_exact {
                Some(value) => value.is_negative() || !value.is_integer(),
                None => true,
            };
            if risky_power && base.contains_symbol(variable) {
                let base_at = value_at(base, variable, point, budget, cancel)?;
                if base_at.is_zero() {
                    return Ok(false);
                }
            }
            if !is_safe_for_direct_substitution(base, variable, point, budget, cancel)? {
                return Ok(false);
            }
            if exponent.contains_symbol(variable)
                && !is_safe_for_direct_substitution(exponent, variable, point, budget, cancel)?
            {
                return Ok(false);
            }
            Ok(true)
        }
        SymbolicExpr::Call {
            function: SymbolicFunction::Builtin(builtin),
            args,
        } => {
            if matches!(
                builtin,
                BuiltinFunction::Ln | BuiltinFunction::Log10 | BuiltinFunction::Log2
            ) && let Some(arg) = args.first()
                && arg.contains_symbol(variable)
            {
                let arg_at = value_at(arg, variable, point, budget, cancel)?;
                if arg_at.is_zero() {
                    return Ok(false);
                }
            }
            for arg in args {
                if !is_safe_for_direct_substitution(arg, variable, point, budget, cancel)? {
                    return Ok(false);
                }
            }
            Ok(true)
        }
        SymbolicExpr::Quantity { magnitude, .. } => {
            is_safe_for_direct_substitution(magnitude, variable, point, budget, cancel)
        }
        _ => Ok(true),
    }
}

fn rewrite_absolute_by_direction(
    expr: &SymbolicExpr,
    variable: &Symbol,
    point: &SymbolicExpr,
    direction: LimitDirection,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
) -> Result<Option<SymbolicExpr>, SymbolicError> {
    if direction == LimitDirection::Both {
        return Ok(None);
    }
    let Some(abs_expr) = find_abs(expr, variable) else {
        return Ok(None);
    };
    let SymbolicExpr::Call { args, .. } = &abs_expr else {
        return Ok(None);
    };
    let Some(argument) = args.first() else {
        return Ok(None);
    };
    let Ok(series) = laurent_around(argument, variable, point, 4, budget, cancel) else {
        return Ok(None);
    };
    let Some((exponent, coefficient)) = leading_term(&series) else {
        return Ok(None);
    };
    let Some(sign) = real_sign(&coefficient, budget, cancel)? else {
        return Ok(None);
    };
    if sign == 0 {
        return Ok(None);
    }
    let mut near_sign = sign;
    if direction == LimitDirection::Left && exponent.unsigned_abs() % 2 == 1 {
        near_sign = -near_sign;
    }
    let replacement = if near_sign > 0 {
        argument.clone()
    } else {
        util::neg(argument.clone(), budget, cancel)?
    };
    let rewritten = util::replace_subexpr(expr, &abs_expr, &replacement, budget, cancel)?;
    Ok(Some(rewritten))
}

fn find_abs(expr: &SymbolicExpr, variable: &Symbol) -> Option<SymbolicExpr> {
    if !expr.contains_symbol(variable) {
        return None;
    }
    match expr {
        SymbolicExpr::Call {
            function: SymbolicFunction::Builtin(BuiltinFunction::Abs),
            args,
        } if args.len() == 1 && args[0].contains_symbol(variable) => Some(expr.clone()),
        SymbolicExpr::Add(children) | SymbolicExpr::Mul(children) => {
            for child in children {
                if let Some(found) = find_abs(child, variable) {
                    return Some(found);
                }
            }
            None
        }
        SymbolicExpr::Pow { base, exponent } => {
            find_abs(base, variable).or_else(|| find_abs(exponent, variable))
        }
        SymbolicExpr::Call { args, .. } => {
            for arg in args {
                if let Some(found) = find_abs(arg, variable) {
                    return Some(found);
                }
            }
            None
        }
        SymbolicExpr::Quantity { magnitude, .. } => find_abs(magnitude, variable),
        _ => None,
    }
}

fn split_quotient(expr: &SymbolicExpr) -> Option<(SymbolicExpr, SymbolicExpr)> {
    match expr {
        SymbolicExpr::Pow { base, exponent } => {
            if let SymbolicExpr::Exact(value) = exponent.as_ref()
                && value.is_negative()
            {
                return Some((util::one(), (**base).clone()));
            }
            None
        }
        SymbolicExpr::Mul(factors) => {
            let mut numerator = Vec::new();
            let mut denominator = Vec::new();
            let mut has_denominator = false;
            for factor in factors {
                if let SymbolicExpr::Pow { base, exponent } = factor
                    && let SymbolicExpr::Exact(value) = exponent.as_ref()
                    && value.is_negative()
                {
                    has_denominator = true;
                    denominator.push((**base).clone());
                } else {
                    numerator.push(factor.clone());
                }
            }
            if !has_denominator || denominator.is_empty() {
                return None;
            }
            let num = if numerator.is_empty() {
                util::one()
            } else {
                SymbolicExpr::Mul(numerator)
            };
            let den = if denominator.len() == 1 {
                denominator.remove(0)
            } else {
                SymbolicExpr::Mul(denominator)
            };
            Some((num, den))
        }
        _ => None,
    }
}

fn is_smooth(expr: &SymbolicExpr) -> bool {
    let mut stack = vec![expr];
    while let Some(current) = stack.pop() {
        match current {
            SymbolicExpr::Call {
                function:
                    SymbolicFunction::Builtin(
                        BuiltinFunction::Abs
                        | BuiltinFunction::Sign
                        | BuiltinFunction::Floor
                        | BuiltinFunction::Ceil,
                    ),
                ..
            } => return false,
            SymbolicExpr::Add(children) | SymbolicExpr::Mul(children) => {
                stack.extend(children.iter());
            }
            SymbolicExpr::Pow { base, exponent } => {
                stack.push(base);
                stack.push(exponent);
            }
            SymbolicExpr::Call { args, .. } => stack.extend(args.iter()),
            SymbolicExpr::Quantity { magnitude, .. } => stack.push(magnitude),
            _ => {}
        }
    }
    true
}

fn lhopital(
    expr: &SymbolicExpr,
    variable: &Symbol,
    point: &SymbolicExpr,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
) -> Result<Option<LimitResult>, SymbolicError> {
    if !is_smooth(expr) {
        return Ok(None);
    }
    let Some((mut numerator, mut denominator)) = split_quotient(expr) else {
        return Ok(None);
    };
    for _ in 0..6 {
        checkpoint(cancel)?;
        let numerator_at = value_at(&numerator, variable, point, budget, cancel)?;
        let denominator_at = value_at(&denominator, variable, point, budget, cancel)?;
        if !numerator_at.is_zero() {
            if !denominator_at.is_zero() && !contains_singular(&denominator_at) {
                let quotient = util::div(numerator_at, denominator_at, budget, cancel)?;
                return Ok(Some(LimitResult::Finite(quotient)));
            }
            return Ok(None);
        }
        if !denominator_at.is_zero() {
            if contains_singular(&denominator_at) {
                return Ok(None);
            }
            return Ok(Some(LimitResult::Finite(util::zero())));
        }
        let numerator_derivative =
            crate::calculus::differentiate_expression(&numerator, variable, 1, budget, cancel)?
                .expr;
        let denominator_derivative =
            crate::calculus::differentiate_expression(&denominator, variable, 1, budget, cancel)?
                .expr;
        if denominator_derivative.is_zero() {
            return Ok(None);
        }
        numerator = numerator_derivative;
        denominator = denominator_derivative;
    }
    Ok(None)
}

fn limit_at_infinity(
    expr: &SymbolicExpr,
    variable: &Symbol,
    sign: i8,
    direction: LimitDirection,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
    depth: usize,
) -> Result<LimitResult, SymbolicError> {
    if depth > budget.max_depth.min(32) {
        return Err(SymbolicError::Unsupported {
            operation: "limit",
            reason: "infinity limit recursion depth exceeded".into(),
        });
    }
    if util::is_free_of(expr, variable) {
        if contains_singular(expr) {
            return Err(SymbolicError::Domain(DomainError::DivisionByZero));
        }
        return Ok(LimitResult::Finite(expr.clone()));
    }
    let temp = Symbol::new(format!("__mc_inf_t{depth}"));
    let temp_expr = SymbolicExpr::Symbol(temp.clone());
    let inverse = util::div(util::one(), temp_expr, budget, cancel)?;
    let replacement = if sign > 0 {
        inverse
    } else {
        util::neg(inverse, budget, cancel)?
    };
    let shifted = util::substitute_var(expr, variable, &replacement, budget, cancel)?;
    match limit_finite(
        &shifted,
        &temp,
        &util::zero(),
        LimitDirection::Right,
        budget,
        cancel,
        depth + 1,
    ) {
        Ok(result) => return Ok(result),
        Err(SymbolicError::Unsupported { .. }) => {}
        Err(error) => return Err(error),
    }
    limit_at_infinity_structural(expr, variable, sign, direction, budget, cancel, depth + 1)
}

fn sqrt_argument(expr: &SymbolicExpr) -> Option<SymbolicExpr> {
    match expr {
        SymbolicExpr::Call {
            function: SymbolicFunction::Builtin(BuiltinFunction::Sqrt),
            args,
        } if args.len() == 1 => Some(args[0].clone()),
        SymbolicExpr::Pow { base, exponent } if matches!(exponent.as_ref(), SymbolicExpr::Exact(value) if *value == ExactRational::new(1, 2).unwrap_or(ExactRational::zero())) => {
            Some((**base).clone())
        }
        _ => None,
    }
}

fn rationalize_infinity_difference(
    expr: &SymbolicExpr,
    variable: &Symbol,
    sign: i8,
    direction: LimitDirection,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
    depth: usize,
) -> Result<Option<LimitResult>, SymbolicError> {
    let SymbolicExpr::Add(terms) = expr else {
        return Ok(None);
    };
    if terms.len() != 2 {
        return Ok(None);
    }
    let mut sqrt_term = None;
    let mut negative_term = None;
    for term in terms {
        let limit = limit_at_infinity_structural(
            term,
            variable,
            sign,
            direction,
            budget,
            cancel,
            depth + 1,
        );
        match limit {
            Ok(LimitResult::PositiveInfinity) if sqrt_argument(term).is_some() => {
                sqrt_term = Some(term.clone());
            }
            Ok(LimitResult::NegativeInfinity) => negative_term = Some(term.clone()),
            _ => {}
        }
    }
    if sqrt_term.is_none() || negative_term.is_none() {
        return Ok(None);
    }
    let (Some(sqrt_term), Some(negative_term)) = (sqrt_term, negative_term) else {
        return Ok(None);
    };
    let Some(argument) = sqrt_argument(&sqrt_term) else {
        return Ok(None);
    };
    let other = util::neg(negative_term, budget, cancel)?;
    let other_squared = util::pow(other.clone(), util::integer(2, budget)?, budget, cancel)?;
    let numerator = util::sub(argument, other_squared, budget, cancel)?;
    let denominator = util::add(vec![sqrt_term, other], budget, cancel)?;
    let rationalized = util::div(numerator, denominator, budget, cancel)?;
    match limit_at_infinity(
        &rationalized,
        variable,
        sign,
        LimitDirection::Right,
        budget,
        cancel,
        depth + 1,
    ) {
        Ok(result) => Ok(Some(result)),
        Err(SymbolicError::Unsupported { .. }) => Ok(None),
        Err(error) => Err(error),
    }
}

fn limit_at_infinity_structural(
    expr: &SymbolicExpr,
    variable: &Symbol,
    sign: i8,
    _direction: LimitDirection,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
    depth: usize,
) -> Result<LimitResult, SymbolicError> {
    if depth > budget.max_depth.min(32) {
        return Err(SymbolicError::Unsupported {
            operation: "limit",
            reason: "infinity asymptotic recursion depth exceeded".into(),
        });
    }
    if util::is_free_of(expr, variable) {
        if contains_singular(expr) {
            return Err(SymbolicError::Domain(DomainError::DivisionByZero));
        }
        return Ok(LimitResult::Finite(expr.clone()));
    }
    match expr {
        SymbolicExpr::Symbol(symbol) if symbol == variable => Ok(if sign > 0 {
            LimitResult::PositiveInfinity
        } else {
            LimitResult::NegativeInfinity
        }),
        SymbolicExpr::Add(terms) => {
            let mut finite_sum = Vec::new();
            let mut positive_infinity = false;
            let mut negative_infinity = false;
            let mut does_not_exist = false;
            for term in terms {
                match limit_at_infinity_structural(
                    term,
                    variable,
                    sign,
                    _direction,
                    budget,
                    cancel,
                    depth + 1,
                )? {
                    LimitResult::Finite(value) => finite_sum.push(value),
                    LimitResult::PositiveInfinity => positive_infinity = true,
                    LimitResult::NegativeInfinity => negative_infinity = true,
                    LimitResult::DoesNotExist | LimitResult::ComplexInfinity => {
                        does_not_exist = true;
                    }
                }
            }
            if does_not_exist {
                return Ok(LimitResult::DoesNotExist);
            }
            if positive_infinity && negative_infinity {
                if let Some(result) = rationalize_infinity_difference(
                    expr, variable, sign, _direction, budget, cancel, depth,
                )? {
                    return Ok(result);
                }
                return Err(SymbolicError::Unsupported {
                    operation: "limit",
                    reason: "infinity minus infinity asymptotic comparison is not supported".into(),
                });
            }
            if positive_infinity {
                return Ok(LimitResult::PositiveInfinity);
            }
            if negative_infinity {
                return Ok(LimitResult::NegativeInfinity);
            }
            if finite_sum.is_empty() {
                return Ok(LimitResult::Finite(util::zero()));
            }
            let sum = util::add(finite_sum, budget, cancel)?;
            Ok(LimitResult::Finite(sum))
        }
        SymbolicExpr::Mul(factors) => {
            // Normalize products of exponentials first: exp(a) * exp(b) = exp(a+b).
            let mut exp_args = Vec::new();
            let mut other_factors = Vec::new();
            let mut had_exp = 0usize;
            for factor in factors {
                if let SymbolicExpr::Call {
                    function: SymbolicFunction::Builtin(BuiltinFunction::Exp),
                    args,
                } = factor
                    && args.len() == 1
                {
                    had_exp += 1;
                    exp_args.push(args[0].clone());
                    continue;
                }
                other_factors.push(factor.clone());
            }
            if had_exp > 1 {
                let combined = util::add(exp_args, budget, cancel)?;
                let exp_factor =
                    util::builtin(BuiltinFunction::Exp, vec![combined], budget, cancel)?;
                other_factors.push(exp_factor);
                let rebuilt = util::mul(other_factors, budget, cancel)?;
                return limit_at_infinity_structural(
                    &rebuilt,
                    variable,
                    sign,
                    _direction,
                    budget,
                    cancel,
                    depth + 1,
                );
            }
            let mut finite_product = Vec::new();
            let mut zero_factor = false;
            let mut has_exp_decay = false;
            let mut has_exp_growth = false;
            let mut infinite_signs = Vec::new();
            for factor in factors {
                let result = limit_at_infinity_structural(
                    factor,
                    variable,
                    sign,
                    _direction,
                    budget,
                    cancel,
                    depth + 1,
                )?;
                match result {
                    LimitResult::Finite(value) => {
                        if value.is_zero() {
                            zero_factor = true;
                            if let Some(inner) = exponential_argument(factor) {
                                let inner_limit = limit_at_infinity_structural(
                                    &inner,
                                    variable,
                                    sign,
                                    _direction,
                                    budget,
                                    cancel,
                                    depth + 1,
                                )?;
                                if inner_limit == LimitResult::NegativeInfinity {
                                    has_exp_decay = true;
                                }
                            }
                        } else {
                            finite_product.push(value);
                        }
                    }
                    LimitResult::PositiveInfinity => {
                        infinite_signs.push(1i8);
                        if let Some(inner) = exponential_argument(factor) {
                            let inner_limit = limit_at_infinity_structural(
                                &inner,
                                variable,
                                sign,
                                _direction,
                                budget,
                                cancel,
                                depth + 1,
                            )?;
                            if inner_limit == LimitResult::PositiveInfinity {
                                has_exp_growth = true;
                            }
                        }
                    }
                    LimitResult::NegativeInfinity => {
                        infinite_signs.push(-1i8);
                        if let Some(inner) = exponential_argument(factor) {
                            let inner_limit = limit_at_infinity_structural(
                                &inner,
                                variable,
                                sign,
                                _direction,
                                budget,
                                cancel,
                                depth + 1,
                            )?;
                            if inner_limit == LimitResult::PositiveInfinity {
                                has_exp_growth = true;
                            }
                        }
                    }
                    LimitResult::DoesNotExist | LimitResult::ComplexInfinity => {
                        return Ok(LimitResult::DoesNotExist);
                    }
                }
            }
            if infinite_signs.is_empty() {
                let mut product = util::one();
                for value in finite_product {
                    product = util::mul(vec![product, value], budget, cancel)?;
                }
                if zero_factor {
                    product = util::zero();
                }
                return Ok(LimitResult::Finite(product));
            }
            if zero_factor {
                if has_exp_growth && has_exp_decay {
                    return Err(SymbolicError::Unsupported {
                        operation: "limit",
                        reason: "competing exponential growth and decay require rate comparison"
                            .into(),
                    });
                }
                if has_exp_decay {
                    return Ok(LimitResult::Finite(util::zero()));
                }
                if has_exp_growth {
                    // Growth dominates any polynomial/rational decay.
                    let sign = infinite_signs.iter().product::<i8>();
                    return Ok(if sign > 0 {
                        LimitResult::PositiveInfinity
                    } else {
                        LimitResult::NegativeInfinity
                    });
                }
                return Err(SymbolicError::Unsupported {
                    operation: "limit",
                    reason: "indeterminate zero-times-infinity product at infinity".into(),
                });
            }
            let sign_product: i8 = infinite_signs.iter().product();
            let mut finite_sign = 1i8;
            for value in finite_product {
                let Some(value_sign) = real_sign(&value, budget, cancel)? else {
                    return Err(SymbolicError::Unsupported {
                        operation: "limit",
                        reason: "sign of a finite factor at infinity is unknown".into(),
                    });
                };
                finite_sign *= value_sign;
            }
            let total = sign_product * finite_sign;
            if total > 0 {
                Ok(LimitResult::PositiveInfinity)
            } else {
                Ok(LimitResult::NegativeInfinity)
            }
        }
        SymbolicExpr::Pow { base, exponent } => {
            let base_limit = limit_at_infinity_structural(
                base,
                variable,
                sign,
                _direction,
                budget,
                cancel,
                depth + 1,
            )?;
            let exponent_limit = limit_at_infinity_structural(
                exponent,
                variable,
                sign,
                _direction,
                budget,
                cancel,
                depth + 1,
            )?;
            match (base_limit, exponent_limit) {
                (LimitResult::Finite(base_value), LimitResult::Finite(exp_value)) => {
                    if base_value.is_zero()
                        && matches!(&exp_value, SymbolicExpr::Exact(value) if value.is_negative() || value.is_zero())
                    {
                        return Err(SymbolicError::Domain(DomainError::DivisionByZero));
                    }
                    let value = util::pow(base_value, exp_value, budget, cancel)?;
                    Ok(LimitResult::Finite(value))
                }
                (LimitResult::Finite(base_value), LimitResult::PositiveInfinity) => {
                    match real_sign(&base_value, budget, cancel)? {
                        Some(1) => {
                            let greater_than_one = base_value_gt_one(&base_value, budget, cancel)?;
                            if greater_than_one == Some(true) {
                                Ok(LimitResult::PositiveInfinity)
                            } else if greater_than_one == Some(false) {
                                Ok(LimitResult::Finite(util::zero()))
                            } else {
                                Ok(LimitResult::Finite(base_value))
                            }
                        }
                        Some(0) => Ok(LimitResult::Finite(util::zero())),
                        Some(-1) => Ok(LimitResult::DoesNotExist),
                        _ => Err(SymbolicError::Unsupported {
                            operation: "limit",
                            reason: "base of a growing power has unknown magnitude".into(),
                        }),
                    }
                }
                (LimitResult::Finite(base_value), LimitResult::NegativeInfinity) => {
                    match real_sign(&base_value, budget, cancel)? {
                        Some(1) => {
                            let greater_than_one = base_value_gt_one(&base_value, budget, cancel)?;
                            if greater_than_one == Some(true) {
                                Ok(LimitResult::Finite(util::zero()))
                            } else if greater_than_one == Some(false) {
                                Ok(LimitResult::PositiveInfinity)
                            } else {
                                Ok(LimitResult::Finite(util::one()))
                            }
                        }
                        Some(0) => Ok(LimitResult::PositiveInfinity),
                        _ => Ok(LimitResult::DoesNotExist),
                    }
                }
                (LimitResult::PositiveInfinity, LimitResult::Finite(exp_value)) => {
                    if let SymbolicExpr::Exact(value) = &exp_value
                        && value.is_integer()
                    {
                        if value.is_positive() {
                            return Ok(LimitResult::PositiveInfinity);
                        }
                        if value.is_negative() {
                            return Ok(LimitResult::Finite(util::zero()));
                        }
                        return Ok(LimitResult::Finite(util::one()));
                    }
                    let positive = real_sign(&exp_value, budget, cancel)? == Some(1);
                    let negative = real_sign(&exp_value, budget, cancel)? == Some(-1);
                    if positive {
                        Ok(LimitResult::PositiveInfinity)
                    } else if negative {
                        Ok(LimitResult::Finite(util::zero()))
                    } else {
                        Err(SymbolicError::Unsupported {
                            operation: "limit",
                            reason: "exponent sign is unknown at infinity".into(),
                        })
                    }
                }
                (LimitResult::PositiveInfinity, LimitResult::PositiveInfinity) => {
                    Ok(LimitResult::PositiveInfinity)
                }
                (LimitResult::PositiveInfinity, LimitResult::NegativeInfinity) => {
                    Ok(LimitResult::Finite(util::zero()))
                }
                (LimitResult::NegativeInfinity, LimitResult::Finite(exp_value)) => {
                    if let SymbolicExpr::Exact(value) = &exp_value
                        && value.is_integer()
                    {
                        if value.is_positive() {
                            let odd = value.as_integer().map(|v| v % 2 != 0).unwrap_or(false);
                            if odd && sign < 0 {
                                return Ok(LimitResult::NegativeInfinity);
                            }
                            return Ok(LimitResult::PositiveInfinity);
                        }
                        if value.is_negative() {
                            return Ok(LimitResult::Finite(util::zero()));
                        }
                        return Ok(LimitResult::Finite(util::one()));
                    }
                    Err(SymbolicError::Unsupported {
                        operation: "limit",
                        reason: "power of negative infinity with non-integer exponent".into(),
                    })
                }
                (LimitResult::NegativeInfinity, LimitResult::PositiveInfinity) => {
                    Ok(LimitResult::DoesNotExist)
                }
                _ => Err(SymbolicError::Unsupported {
                    operation: "limit",
                    reason: "unsupported power limit at infinity".into(),
                }),
            }
        }
        SymbolicExpr::Call { function, args } => {
            let SymbolicFunction::Builtin(builtin) = function else {
                return Err(SymbolicError::Unsupported {
                    operation: "limit",
                    reason: "limit of a named function at infinity is not supported".into(),
                });
            };
            if *builtin == BuiltinFunction::Atan2 {
                return Err(SymbolicError::Unsupported {
                    operation: "limit",
                    reason: "limit of atan2 at infinity is not supported".into(),
                });
            }
            if args.len() != 1 {
                return Err(SymbolicError::InvalidInput {
                    message: format!("builtin {builtin} expects one argument"),
                });
            }
            let arg_limit = limit_at_infinity_structural(
                &args[0],
                variable,
                sign,
                _direction,
                budget,
                cancel,
                depth + 1,
            )?;
            apply_builtin_limit(*builtin, arg_limit, budget, cancel)
        }
        SymbolicExpr::Quantity { magnitude, .. } => {
            let inner = limit_at_infinity_structural(
                magnitude,
                variable,
                sign,
                _direction,
                budget,
                cancel,
                depth + 1,
            )?;
            match inner {
                LimitResult::Finite(value) => Ok(LimitResult::Finite(value)),
                LimitResult::PositiveInfinity => Ok(LimitResult::PositiveInfinity),
                LimitResult::NegativeInfinity => Ok(LimitResult::NegativeInfinity),
                LimitResult::ComplexInfinity => Ok(LimitResult::ComplexInfinity),
                LimitResult::DoesNotExist => Ok(LimitResult::DoesNotExist),
            }
        }
        _ => Err(SymbolicError::Unsupported {
            operation: "limit",
            reason: "unsupported expression at infinity".into(),
        }),
    }
}

fn exponential_argument(expr: &SymbolicExpr) -> Option<SymbolicExpr> {
    match expr {
        SymbolicExpr::Call {
            function: SymbolicFunction::Builtin(BuiltinFunction::Exp),
            args,
        } if args.len() == 1 => Some(args[0].clone()),
        _ => None,
    }
}

fn base_value_gt_one(
    base: &SymbolicExpr,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
) -> Result<Option<bool>, SymbolicError> {
    match base {
        SymbolicExpr::Exact(value) => Ok(Some(*value > ExactRational::one())),
        SymbolicExpr::Constant(Constant::E) => Ok(Some(true)),
        SymbolicExpr::Constant(Constant::Pi) => Ok(Some(true)),
        SymbolicExpr::Add(terms) => {
            let mut sum = 0.0f64;
            for term in terms {
                match term {
                    SymbolicExpr::Exact(value) => sum += value.to_f64()?,
                    SymbolicExpr::Constant(Constant::E) => sum += std::f64::consts::E,
                    SymbolicExpr::Constant(Constant::Pi) => sum += std::f64::consts::PI,
                    _ => return Ok(None),
                }
            }
            Ok(Some(sum > 1.0))
        }
        _ => {
            let _ = (budget, cancel);
            Ok(None)
        }
    }
}

fn apply_builtin_limit(
    builtin: BuiltinFunction,
    arg_limit: LimitResult,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
) -> Result<LimitResult, SymbolicError> {
    match builtin {
        BuiltinFunction::Exp => match arg_limit {
            LimitResult::Finite(value) => {
                let result = util::builtin(BuiltinFunction::Exp, vec![value], budget, cancel)?;
                Ok(LimitResult::Finite(result))
            }
            LimitResult::PositiveInfinity => Ok(LimitResult::PositiveInfinity),
            LimitResult::NegativeInfinity => Ok(LimitResult::Finite(util::zero())),
            LimitResult::DoesNotExist | LimitResult::ComplexInfinity => {
                Ok(LimitResult::DoesNotExist)
            }
        },
        BuiltinFunction::Ln | BuiltinFunction::Log10 | BuiltinFunction::Log2 => match arg_limit {
            LimitResult::Finite(value) => match value {
                SymbolicExpr::Exact(exact) if exact.is_positive() => {
                    let call = util::builtin(builtin, vec![value], budget, cancel)?;
                    Ok(LimitResult::Finite(call))
                }
                SymbolicExpr::Exact(exact) if exact.is_zero() => Ok(LimitResult::NegativeInfinity),
                SymbolicExpr::Exact(_) => Ok(LimitResult::DoesNotExist),
                _ => {
                    let call = util::builtin(builtin, vec![value], budget, cancel)?;
                    Ok(LimitResult::Finite(call))
                }
            },
            LimitResult::PositiveInfinity => Ok(LimitResult::PositiveInfinity),
            LimitResult::NegativeInfinity => Ok(LimitResult::DoesNotExist),
            LimitResult::DoesNotExist | LimitResult::ComplexInfinity => {
                Ok(LimitResult::DoesNotExist)
            }
        },
        BuiltinFunction::Atan => match arg_limit {
            LimitResult::Finite(value) => {
                let call = util::builtin(BuiltinFunction::Atan, vec![value], budget, cancel)?;
                Ok(LimitResult::Finite(call))
            }
            LimitResult::PositiveInfinity => {
                let half_pi = util::div(
                    SymbolicExpr::Constant(Constant::Pi),
                    util::integer(2, budget)?,
                    budget,
                    cancel,
                )?;
                Ok(LimitResult::Finite(half_pi))
            }
            LimitResult::NegativeInfinity => {
                let half_pi = util::div(
                    SymbolicExpr::Constant(Constant::Pi),
                    util::integer(2, budget)?,
                    budget,
                    cancel,
                )?;
                let negative = util::neg(half_pi, budget, cancel)?;
                Ok(LimitResult::Finite(negative))
            }
            _ => Ok(LimitResult::DoesNotExist),
        },
        BuiltinFunction::Sin
        | BuiltinFunction::Cos
        | BuiltinFunction::Tan
        | BuiltinFunction::Cot
        | BuiltinFunction::Sec
        | BuiltinFunction::Csc => match arg_limit {
            LimitResult::Finite(value) => {
                let call = util::builtin(builtin, vec![value], budget, cancel)?;
                if contains_singular(&call) {
                    Ok(LimitResult::DoesNotExist)
                } else {
                    Ok(LimitResult::Finite(call))
                }
            }
            _ => Ok(LimitResult::DoesNotExist),
        },
        BuiltinFunction::Sinh => match arg_limit {
            LimitResult::Finite(value) => {
                let call = util::builtin(BuiltinFunction::Sinh, vec![value], budget, cancel)?;
                Ok(LimitResult::Finite(call))
            }
            LimitResult::PositiveInfinity => Ok(LimitResult::PositiveInfinity),
            LimitResult::NegativeInfinity => Ok(LimitResult::NegativeInfinity),
            _ => Ok(LimitResult::DoesNotExist),
        },
        BuiltinFunction::Cosh => match arg_limit {
            LimitResult::Finite(value) => {
                let call = util::builtin(BuiltinFunction::Cosh, vec![value], budget, cancel)?;
                Ok(LimitResult::Finite(call))
            }
            LimitResult::PositiveInfinity | LimitResult::NegativeInfinity => {
                Ok(LimitResult::PositiveInfinity)
            }
            _ => Ok(LimitResult::DoesNotExist),
        },
        BuiltinFunction::Tanh => match arg_limit {
            LimitResult::Finite(value) => {
                let call = util::builtin(BuiltinFunction::Tanh, vec![value], budget, cancel)?;
                Ok(LimitResult::Finite(call))
            }
            LimitResult::PositiveInfinity => Ok(LimitResult::Finite(util::one())),
            LimitResult::NegativeInfinity => Ok(LimitResult::Finite(util::integer(-1, budget)?)),
            _ => Ok(LimitResult::DoesNotExist),
        },
        BuiltinFunction::Asinh => match arg_limit {
            LimitResult::Finite(value) => Ok(LimitResult::Finite(util::builtin(
                BuiltinFunction::Asinh,
                vec![value],
                budget,
                cancel,
            )?)),
            LimitResult::PositiveInfinity => Ok(LimitResult::PositiveInfinity),
            LimitResult::NegativeInfinity => Ok(LimitResult::NegativeInfinity),
            _ => Ok(LimitResult::DoesNotExist),
        },
        BuiltinFunction::Acosh => match arg_limit {
            LimitResult::Finite(value) => {
                if matches!(value, SymbolicExpr::Exact(exact) if exact < ExactRational::one()) {
                    return Ok(LimitResult::DoesNotExist);
                }
                Ok(LimitResult::Finite(util::builtin(
                    BuiltinFunction::Acosh,
                    vec![value],
                    budget,
                    cancel,
                )?))
            }
            LimitResult::PositiveInfinity => Ok(LimitResult::PositiveInfinity),
            _ => Ok(LimitResult::DoesNotExist),
        },
        BuiltinFunction::Asin | BuiltinFunction::Acos => match arg_limit {
            LimitResult::Finite(value) => Ok(LimitResult::Finite(util::builtin(
                builtin,
                vec![value],
                budget,
                cancel,
            )?)),
            _ => Ok(LimitResult::DoesNotExist),
        },
        BuiltinFunction::Atanh => match arg_limit {
            LimitResult::Finite(value) => Ok(LimitResult::Finite(util::builtin(
                BuiltinFunction::Atanh,
                vec![value],
                budget,
                cancel,
            )?)),
            _ => Ok(LimitResult::DoesNotExist),
        },
        BuiltinFunction::Sqrt => match arg_limit {
            LimitResult::Finite(value) => {
                Ok(LimitResult::Finite(util::sqrt(value, budget, cancel)?))
            }
            LimitResult::PositiveInfinity => Ok(LimitResult::PositiveInfinity),
            LimitResult::NegativeInfinity => Ok(LimitResult::ComplexInfinity),
            _ => Ok(LimitResult::DoesNotExist),
        },
        BuiltinFunction::Cbrt => match arg_limit {
            LimitResult::Finite(value) => Ok(LimitResult::Finite(util::builtin(
                BuiltinFunction::Cbrt,
                vec![value],
                budget,
                cancel,
            )?)),
            LimitResult::PositiveInfinity => Ok(LimitResult::PositiveInfinity),
            LimitResult::NegativeInfinity => Ok(LimitResult::NegativeInfinity),
            _ => Ok(LimitResult::DoesNotExist),
        },
        BuiltinFunction::Abs => match arg_limit {
            LimitResult::Finite(value) => {
                let call = util::builtin(BuiltinFunction::Abs, vec![value], budget, cancel)?;
                Ok(LimitResult::Finite(call))
            }
            LimitResult::PositiveInfinity | LimitResult::NegativeInfinity => {
                Ok(LimitResult::PositiveInfinity)
            }
            _ => Ok(LimitResult::DoesNotExist),
        },
        BuiltinFunction::Sign => match arg_limit {
            LimitResult::Finite(value) => {
                let call = util::builtin(BuiltinFunction::Sign, vec![value], budget, cancel)?;
                Ok(LimitResult::Finite(call))
            }
            LimitResult::PositiveInfinity => Ok(LimitResult::Finite(util::one())),
            LimitResult::NegativeInfinity => Ok(LimitResult::Finite(util::integer(-1, budget)?)),
            _ => Ok(LimitResult::DoesNotExist),
        },
        BuiltinFunction::Floor | BuiltinFunction::Ceil => match arg_limit {
            LimitResult::Finite(value) => {
                let call = util::builtin(builtin, vec![value], budget, cancel)?;
                Ok(LimitResult::Finite(call))
            }
            LimitResult::PositiveInfinity => Ok(LimitResult::PositiveInfinity),
            LimitResult::NegativeInfinity => Ok(LimitResult::NegativeInfinity),
            _ => Ok(LimitResult::DoesNotExist),
        },
        BuiltinFunction::Atan2 => Err(SymbolicError::Unsupported {
            operation: "limit",
            reason: "limit of atan2 at infinity is not supported".into(),
        }),
    }
}
