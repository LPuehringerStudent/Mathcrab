//! Deterministic bounded rewrite engine and Phase 1 algebraic rules.

use std::collections::BTreeSet;
use std::fmt;

use crate::assume::{AssumptionSet, Condition};
use crate::canonical::normalize_budgeted_cancel;
use crate::command::Simplification;
use crate::error::{CancelFlag, LimitKind, SymbolicBudget, SymbolicError, checkpoint};
use crate::exact::ExactRational;
use crate::expr::{BuiltinFunction, Constant, SymbolicExpr, SymbolicFunction};
use crate::poly::{Poly, RationalFunction};

/// Result of one rule application.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RewriteResult {
    /// Rewritten expression.
    pub expr: SymbolicExpr,
    /// Side conditions emitted by the rule.
    pub conditions: Vec<Condition>,
}

/// Context passed to rule guards and callbacks.
pub struct RuleContext<'a> {
    /// Active assumptions.
    pub assumptions: &'a AssumptionSet,
    /// Remaining rewrite steps visible to the rule.
    pub remaining_steps: &'a mut usize,
    /// Operation budget.
    pub budget: &'a SymbolicBudget,
    /// Cancellation flag.
    pub cancel: &'a dyn CancelFlag,
}

impl fmt::Debug for RuleContext<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RuleContext")
            .field("assumptions", &self.assumptions)
            .field("remaining_steps", &self.remaining_steps)
            .field("budget", &self.budget)
            .field("cancel", &"<dyn CancelFlag>")
            .finish()
    }
}

/// A deterministic rewrite rule with a stable identifier.
pub trait RewriteRule: Send + Sync {
    /// Stable rule id used for ordering and diagnostics.
    fn id(&self) -> &'static str;
    /// Apply the rule at the current root node.
    fn apply(
        &self,
        expr: &SymbolicExpr,
        context: &mut RuleContext<'_>,
    ) -> Result<Option<RewriteResult>, SymbolicError>;
}

/// Simplify an expression with assumptions and units handling.
pub(crate) fn simplify_expression(
    expr: &SymbolicExpr,
    assumptions: &AssumptionSet,
    budget: &SymbolicBudget,
    units_in_symbolics: bool,
    max_mode: bool,
    cancel: &dyn CancelFlag,
) -> Result<Simplification, SymbolicError> {
    let canonical = crate::canonical::normalize_with_context(
        expr,
        assumptions,
        units_in_symbolics,
        budget,
        cancel,
    )?;
    let rules = builtin_rules(max_mode);
    let mut state = SimplifyState {
        budget,
        assumptions,
        cancel,
        steps: 0,
        seen: BTreeSet::from([canonical.clone()]),
        conditions: BTreeSet::new(),
        changed_in_pass: false,
    };
    let mut current = canonical;
    loop {
        checkpoint(cancel)?;
        state.consume_step(LimitKind::RewriteSteps)?;
        state.changed_in_pass = false;
        let next = rewrite_node(&current, &rules, &mut state, 1)?;
        current = next;
        if !state.changed_in_pass {
            break;
        }
    }
    Ok(Simplification {
        expr: current,
        conditions: state.conditions.into_iter().collect(),
    })
}

struct SimplifyState<'a> {
    budget: &'a SymbolicBudget,
    assumptions: &'a AssumptionSet,
    cancel: &'a dyn CancelFlag,
    steps: usize,
    seen: BTreeSet<SymbolicExpr>,
    conditions: BTreeSet<Condition>,
    changed_in_pass: bool,
}

impl SimplifyState<'_> {
    fn consume_step(&mut self, kind: LimitKind) -> Result<(), SymbolicError> {
        let next = self.steps.saturating_add(1);
        if next > self.budget.max_rewrite_steps {
            return Err(SymbolicError::LimitExceeded {
                kind,
                observed: next as u64,
                allowed: self.budget.max_rewrite_steps as u64,
            });
        }
        self.steps = next;
        Ok(())
    }

    fn add_conditions(&mut self, conditions: &[Condition]) -> Result<(), SymbolicError> {
        for condition in conditions {
            checkpoint(self.cancel)?;
            let normalized = normalize_condition(condition, self.budget, self.cancel)?;
            if !self.assumptions.discharges(&normalized) {
                self.conditions.insert(normalized);
            }
        }
        Ok(())
    }
}

fn normalize_condition(
    condition: &Condition,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
) -> Result<Condition, SymbolicError> {
    Ok(match condition {
        Condition::NonZero(expr) => {
            Condition::NonZero(normalize_budgeted_cancel(expr.clone(), budget, cancel)?)
        }
        Condition::Positive(expr) => {
            Condition::Positive(normalize_budgeted_cancel(expr.clone(), budget, cancel)?)
        }
        Condition::Real(expr) => {
            Condition::Real(normalize_budgeted_cancel(expr.clone(), budget, cancel)?)
        }
        Condition::Integer(expr) => {
            Condition::Integer(normalize_budgeted_cancel(expr.clone(), budget, cancel)?)
        }
        Condition::NotEqual { lhs, rhs } => Condition::NotEqual {
            lhs: normalize_budgeted_cancel(lhs.clone(), budget, cancel)?,
            rhs: normalize_budgeted_cancel(rhs.clone(), budget, cancel)?,
        },
    })
}

fn rewrite_node(
    expr: &SymbolicExpr,
    rules: &[Box<dyn RewriteRule>],
    state: &mut SimplifyState<'_>,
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
            let mut new_children = Vec::with_capacity(children.len());
            for child in children {
                let new_child = rewrite_node(child, rules, state, depth + 1)?;
                child_changed |= new_child != *child;
                new_children.push(new_child);
            }
            if child_changed {
                normalize_budgeted_cancel(
                    SymbolicExpr::Add(new_children),
                    state.budget,
                    state.cancel,
                )?
            } else {
                expr.clone()
            }
        }
        SymbolicExpr::Mul(children) => {
            let mut new_children = Vec::with_capacity(children.len());
            for child in children {
                let new_child = rewrite_node(child, rules, state, depth + 1)?;
                child_changed |= new_child != *child;
                new_children.push(new_child);
            }
            if child_changed {
                normalize_budgeted_cancel(
                    SymbolicExpr::Mul(new_children),
                    state.budget,
                    state.cancel,
                )?
            } else {
                expr.clone()
            }
        }
        SymbolicExpr::Pow { base, exponent } => {
            let new_base = rewrite_node(base, rules, state, depth + 1)?;
            let new_exponent = rewrite_node(exponent, rules, state, depth + 1)?;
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
            let mut new_args = Vec::with_capacity(args.len());
            for arg in args {
                let new_arg = rewrite_node(arg, rules, state, depth + 1)?;
                child_changed |= new_arg != *arg;
                new_args.push(new_arg);
            }
            if child_changed {
                normalize_budgeted_cancel(
                    SymbolicExpr::Call {
                        function: function.clone(),
                        args: new_args,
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
            let new_magnitude = rewrite_node(magnitude, rules, state, depth + 1)?;
            if new_magnitude != **magnitude {
                normalize_budgeted_cancel(
                    SymbolicExpr::Quantity {
                        magnitude: Box::new(new_magnitude),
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
        state.changed_in_pass = true;
    }
    for rule in rules {
        checkpoint(state.cancel)?;
        let remaining = state.budget.max_rewrite_steps.saturating_sub(state.steps);
        let mut remaining_steps = remaining;
        let mut context = RuleContext {
            assumptions: state.assumptions,
            remaining_steps: &mut remaining_steps,
            budget: state.budget,
            cancel: state.cancel,
        };
        let Some(result) = rule.apply(&rebuilt, &mut context)? else {
            continue;
        };
        let normalized = normalize_budgeted_cancel(result.expr, state.budget, state.cancel)?;
        if normalized == rebuilt {
            continue;
        }
        if state.seen.contains(&normalized) {
            // Cycle detected: refuse the step and keep the current form.
            continue;
        }
        state.consume_step(LimitKind::RewriteSteps)?;
        state.add_conditions(&result.conditions)?;
        state.seen.insert(normalized.clone());
        state.changed_in_pass = true;
        return Ok(normalized);
    }
    Ok(rebuilt)
}

fn builtin_rules(max_mode: bool) -> Vec<Box<dyn RewriteRule>> {
    vec![
        Box::new(RationalCancelRule),
        Box::new(ZeroPowerRule),
        Box::new(RadicalRule { max: max_mode }),
        Box::new(ExpLogRule { max: max_mode }),
        Box::new(TrigSpecialRule),
        Box::new(TrigParityRule),
        Box::new(PythagoreanRule),
    ]
}

fn negate_raw(expr: SymbolicExpr, budget: &SymbolicBudget) -> Result<SymbolicExpr, SymbolicError> {
    let minus_one = SymbolicExpr::Exact(ExactRational::new_with_budget(-1, 1, budget)?);
    let mut factors = vec![minus_one, expr];
    factors.sort();
    Ok(SymbolicExpr::Mul(factors))
}

fn split_negative_argument(
    expr: &SymbolicExpr,
    budget: &SymbolicBudget,
) -> Result<Option<SymbolicExpr>, SymbolicError> {
    match expr {
        SymbolicExpr::Exact(value) if value.is_negative() => {
            Ok(Some(SymbolicExpr::Exact(value.neg(budget)?)))
        }
        SymbolicExpr::Approx(value) if value.is_negative() => Ok(Some(SymbolicExpr::Approx(
            crate::exact::ApproxF64::new(-value.value())?,
        ))),
        SymbolicExpr::Mul(factors) => {
            if let Some(SymbolicExpr::Exact(value)) = factors.first()
                && value.is_negative()
            {
                let mut updated = factors.clone();
                updated[0] = SymbolicExpr::Exact(value.neg(budget)?);
                updated.sort();
                return Ok(Some(SymbolicExpr::Mul(updated)));
            }
            Ok(None)
        }
        _ => Ok(None),
    }
}

// ---------------------------------------------------------------------------
// Rational cancellation
// ---------------------------------------------------------------------------

#[derive(Debug)]
struct RationalCancelRule;

impl RewriteRule for RationalCancelRule {
    fn id(&self) -> &'static str {
        "rational-cancel"
    }

    fn apply(
        &self,
        expr: &SymbolicExpr,
        context: &mut RuleContext<'_>,
    ) -> Result<Option<RewriteResult>, SymbolicError> {
        let contains_fraction = contains_negative_power(expr);
        let Some(rf) = RationalFunction::from_expr(expr, context.budget, context.cancel)? else {
            return Ok(None);
        };
        if rf.denominator.is_one() {
            if contains_fraction && rf.numerator.is_zero() {
                return Ok(Some(RewriteResult {
                    expr: SymbolicExpr::Exact(ExactRational::zero()),
                    conditions: Vec::new(),
                }));
            }
            return Ok(None);
        }
        let (reduced, canceled) = rf.reduce(context.budget, context.cancel)?;
        let mut conditions = Vec::new();
        if let Some(gcd) = canceled {
            if rf.numerator == rf.denominator {
                // A quotient of identical expressions keeps the whole
                // denominator nonzero as the side condition.
                conditions.push(Condition::NonZero(
                    rf.numerator.to_expr(context.budget, context.cancel)?,
                ));
            } else {
                conditions.extend(conditions_for_gcd(&gcd, context.budget, context.cancel)?);
            }
        }
        let rewritten = reduced.to_expr(context.budget, context.cancel)?;
        if rewritten == *expr {
            return Ok(None);
        }
        Ok(Some(RewriteResult {
            expr: rewritten,
            conditions,
        }))
    }
}

fn contains_negative_power(expr: &SymbolicExpr) -> bool {
    let mut stack = vec![expr];
    while let Some(current) = stack.pop() {
        match current {
            SymbolicExpr::Pow { base, exponent } => {
                if matches!(exponent.as_ref(), SymbolicExpr::Exact(value) if value.is_negative()) {
                    return true;
                }
                stack.push(base);
                stack.push(exponent);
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

fn conditions_for_gcd(
    gcd: &Poly,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
) -> Result<Vec<Condition>, SymbolicError> {
    let factors = match gcd.factor(budget, cancel) {
        Ok(factors) => factors,
        Err(SymbolicError::Unsupported { .. }) => vec![(gcd.clone(), 1)],
        Err(other) => return Err(other),
    };
    let mut conditions = Vec::new();
    for (factor, _) in factors {
        if factor.is_zero() || factor.is_constant() {
            continue;
        }
        conditions.extend(condition_for_poly_factor(&factor, budget, cancel)?);
    }
    Ok(conditions)
}

fn condition_for_poly_factor(
    factor: &Poly,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
) -> Result<Vec<Condition>, SymbolicError> {
    if let Some((variable, coefficients)) = factor.to_univariate(budget)?
        && coefficients.len() == 2
    {
        let a = coefficients[1];
        let b = coefficients[0];
        let root = b.neg(budget)?.div(a, budget)?;
        if root.is_zero() {
            return Ok(vec![Condition::NonZero(SymbolicExpr::Symbol(variable))]);
        }
        return Ok(vec![Condition::NotEqual {
            lhs: SymbolicExpr::Symbol(variable),
            rhs: SymbolicExpr::Exact(root),
        }]);
    }
    // A single-term monomial factor splits into per-symbol nonzero guards.
    if factor.len() == 1
        && let Some((monomial, coefficient)) = factor.terms().next()
        && *coefficient != ExactRational::one()
        && !coefficient.is_zero()
    {
        let mut conditions = Vec::new();
        for (symbol, _) in monomial.factors() {
            conditions.push(Condition::NonZero(SymbolicExpr::Symbol(symbol.clone())));
        }
        if conditions.is_empty() {
            return Ok(vec![Condition::NonZero(factor.to_expr(budget, cancel)?)]);
        }
        return Ok(conditions);
    }
    Ok(vec![Condition::NonZero(factor.to_expr(budget, cancel)?)])
}

// ---------------------------------------------------------------------------
// Zero power guard
// ---------------------------------------------------------------------------

#[derive(Debug)]
struct ZeroPowerRule;

impl RewriteRule for ZeroPowerRule {
    fn id(&self) -> &'static str {
        "zero-power"
    }

    fn apply(
        &self,
        expr: &SymbolicExpr,
        context: &mut RuleContext<'_>,
    ) -> Result<Option<RewriteResult>, SymbolicError> {
        let SymbolicExpr::Pow { base, exponent } = expr else {
            return Ok(None);
        };
        let SymbolicExpr::Exact(value) = exponent.as_ref() else {
            return Ok(None);
        };
        if !value.is_zero() || base.is_zero() {
            return Ok(None);
        }
        let conditions = if context.assumptions.is_nonzero(base) {
            Vec::new()
        } else {
            vec![Condition::NonZero((**base).clone())]
        };
        Ok(Some(RewriteResult {
            expr: SymbolicExpr::Exact(ExactRational::one()),
            conditions,
        }))
    }
}

// ---------------------------------------------------------------------------
// Radicals
// ---------------------------------------------------------------------------

#[derive(Debug)]
struct RadicalRule {
    max: bool,
}

impl RewriteRule for RadicalRule {
    fn id(&self) -> &'static str {
        "radicals"
    }

    fn apply(
        &self,
        expr: &SymbolicExpr,
        context: &mut RuleContext<'_>,
    ) -> Result<Option<RewriteResult>, SymbolicError> {
        match expr {
            SymbolicExpr::Call {
                function: SymbolicFunction::Builtin(BuiltinFunction::Sqrt),
                args,
            } if args.len() == 1 => {
                let arg = &args[0];
                if let SymbolicExpr::Exact(value) = arg
                    && let Some(simplified) = simplify_sqrt_rational(*value, context)?
                {
                    return Ok(Some(RewriteResult {
                        expr: simplified,
                        conditions: Vec::new(),
                    }));
                }
                if let SymbolicExpr::Pow { base, exponent } = arg
                    && matches!(exponent.as_ref(), SymbolicExpr::Exact(value) if *value == ExactRational::integer(2).unwrap_or(ExactRational::zero()))
                {
                    if context.assumptions.is_positive(base) {
                        return Ok(Some(RewriteResult {
                            expr: (**base).clone(),
                            conditions: Vec::new(),
                        }));
                    }
                    if context.assumptions.is_real(base) {
                        return Ok(Some(RewriteResult {
                            expr: SymbolicExpr::Call {
                                function: SymbolicFunction::Builtin(BuiltinFunction::Abs),
                                args: vec![(**base).clone()],
                            },
                            conditions: Vec::new(),
                        }));
                    }
                    if self.max {
                        return Ok(Some(RewriteResult {
                            expr: SymbolicExpr::Call {
                                function: SymbolicFunction::Builtin(BuiltinFunction::Abs),
                                args: vec![(**base).clone()],
                            },
                            conditions: vec![Condition::Real((**base).clone())],
                        }));
                    }
                }
                Ok(None)
            }
            SymbolicExpr::Pow { base, exponent } => {
                if let SymbolicExpr::Exact(value) = exponent.as_ref()
                    && let SymbolicExpr::Call {
                        function: SymbolicFunction::Builtin(BuiltinFunction::Sqrt),
                        args,
                    } = base.as_ref()
                    && args.len() == 1
                    && let Some(integer) = value.as_integer()
                    && integer != 0
                    && integer % 2 == 0
                {
                    // (sqrt(x))^(2k) = x^k for integer k; for k = 1 this is
                    // the principal-branch identity sqrt(x)^2 = x.
                    let half = integer / 2;
                    if half == 1 {
                        return Ok(Some(RewriteResult {
                            expr: args[0].clone(),
                            conditions: Vec::new(),
                        }));
                    }
                    let half_rational = ExactRational::integer_with_budget(half, context.budget)?;
                    return Ok(Some(RewriteResult {
                        expr: SymbolicExpr::Pow {
                            base: Box::new(args[0].clone()),
                            exponent: Box::new(SymbolicExpr::Exact(half_rational)),
                        },
                        conditions: Vec::new(),
                    }));
                }
                Ok(None)
            }
            _ => Ok(None),
        }
    }
}

fn simplify_sqrt_rational(
    value: ExactRational,
    context: &mut RuleContext<'_>,
) -> Result<Option<SymbolicExpr>, SymbolicError> {
    if value.is_zero() {
        return Ok(Some(SymbolicExpr::Exact(ExactRational::zero())));
    }
    let negative = value.is_negative();
    let absolute = value.abs(context.budget)?;
    let numerator = absolute.numerator_i128().unsigned_abs();
    let denominator = absolute.denominator_i128().unsigned_abs();
    let Some((num_square, num_rest)) = extract_square_factor(numerator, context)? else {
        return Ok(None);
    };
    let Some((den_square, den_rest)) = extract_square_factor(denominator, context)? else {
        return Ok(None);
    };
    let radicand_unsigned = num_rest.checked_mul(den_rest);
    let Some(radicand_unsigned) = radicand_unsigned else {
        return Ok(None);
    };
    let coefficient_den = den_square.checked_mul(den_rest);
    let Some(coefficient_den) = coefficient_den else {
        return Ok(None);
    };
    let Ok(num_square) = i128::try_from(num_square) else {
        return Ok(None);
    };
    let Ok(coefficient_den) = i128::try_from(coefficient_den) else {
        return Ok(None);
    };
    let coefficient = ExactRational::new_with_budget(num_square, coefficient_den, context.budget)?;
    let mut root_factors: Vec<SymbolicExpr> = Vec::new();
    let radicand = if radicand_unsigned == 1 {
        None
    } else {
        let Ok(radicand_i128) = i128::try_from(radicand_unsigned) else {
            return Ok(None);
        };
        Some(ExactRational::new_with_budget(
            radicand_i128,
            1,
            context.budget,
        )?)
    };
    if let Some(radicand) = radicand {
        root_factors.push(SymbolicExpr::Call {
            function: SymbolicFunction::Builtin(BuiltinFunction::Sqrt),
            args: vec![SymbolicExpr::Exact(radicand)],
        });
    }
    if coefficient != ExactRational::one() {
        root_factors.push(SymbolicExpr::Exact(coefficient));
    }
    if negative {
        root_factors.push(SymbolicExpr::Constant(Constant::ImaginaryUnit));
    }
    let result = match root_factors.len() {
        0 => SymbolicExpr::Exact(ExactRational::one()),
        1 => root_factors
            .into_iter()
            .next()
            .unwrap_or(SymbolicExpr::Exact(ExactRational::one())),
        _ => {
            root_factors.sort();
            SymbolicExpr::Mul(root_factors)
        }
    };
    Ok(Some(result))
}

fn extract_square_factor(
    value: u128,
    context: &mut RuleContext<'_>,
) -> Result<Option<(u128, u128)>, SymbolicError> {
    if value == 0 {
        return Ok(Some((0, 0)));
    }
    let mut remaining = value;
    let mut square = 1u128;
    let mut prime = 2u128;
    let mut attempts = 0u64;
    let limit = (context.budget.max_rewrite_steps as u64).min(100_000);
    while prime <= remaining / prime {
        checkpoint(context.cancel)?;
        if attempts >= limit {
            return Ok(None);
        }
        attempts += 1;
        if remaining.is_multiple_of(prime) {
            let mut exponent = 0u32;
            while remaining.is_multiple_of(prime) {
                remaining /= prime;
                exponent += 1;
            }
            let half = exponent / 2;
            if half > 0 {
                let mut factor = prime;
                for _ in 1..half {
                    factor = factor.checked_mul(prime).ok_or(SymbolicError::Overflow {
                        what: "square factor",
                    })?;
                }
                square = square.checked_mul(factor).ok_or(SymbolicError::Overflow {
                    what: "square factor",
                })?;
            }
            if exponent % 2 == 1 {
                // Keep one copy in the rest; no multiplication needed.
            }
        }
        prime = if prime == 2 { 3 } else { prime + 2 };
    }
    // Reconstruct the square-free rest from the original value.
    let square_squared = square.checked_mul(square).ok_or(SymbolicError::Overflow {
        what: "square factor",
    })?;
    if square_squared == 0 || !value.is_multiple_of(square_squared) {
        return Ok(None);
    }
    let rest = value / square_squared;
    Ok(Some((square, rest)))
}

// ---------------------------------------------------------------------------
// Exponential and logarithmic rules
// ---------------------------------------------------------------------------

#[derive(Debug)]
struct ExpLogRule {
    max: bool,
}

impl RewriteRule for ExpLogRule {
    fn id(&self) -> &'static str {
        "exp-log"
    }

    fn apply(
        &self,
        expr: &SymbolicExpr,
        context: &mut RuleContext<'_>,
    ) -> Result<Option<RewriteResult>, SymbolicError> {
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
        let arg = &args[0];
        match builtin {
            BuiltinFunction::Exp => {
                if let SymbolicExpr::Exact(value) = arg {
                    if *value == ExactRational::zero() {
                        return Ok(Some(RewriteResult {
                            expr: SymbolicExpr::Exact(ExactRational::one()),
                            conditions: Vec::new(),
                        }));
                    }
                    if *value == ExactRational::one() {
                        return Ok(Some(RewriteResult {
                            expr: SymbolicExpr::Constant(Constant::E),
                            conditions: Vec::new(),
                        }));
                    }
                }
                if let SymbolicExpr::Call {
                    function: SymbolicFunction::Builtin(BuiltinFunction::Ln),
                    args: inner_args,
                } = arg
                    && inner_args.len() == 1
                {
                    let inner = &inner_args[0];
                    if context.assumptions.is_zero(inner) {
                        return Ok(None);
                    }
                    let conditions = if context.assumptions.is_nonzero(inner) {
                        Vec::new()
                    } else {
                        vec![Condition::NonZero(inner.clone())]
                    };
                    return Ok(Some(RewriteResult {
                        expr: inner.clone(),
                        conditions,
                    }));
                }
                Ok(None)
            }
            BuiltinFunction::Ln => {
                if let SymbolicExpr::Exact(value) = arg
                    && *value == ExactRational::one()
                {
                    return Ok(Some(RewriteResult {
                        expr: SymbolicExpr::Exact(ExactRational::zero()),
                        conditions: Vec::new(),
                    }));
                }
                if matches!(arg, SymbolicExpr::Constant(Constant::E)) {
                    return Ok(Some(RewriteResult {
                        expr: SymbolicExpr::Exact(ExactRational::one()),
                        conditions: Vec::new(),
                    }));
                }
                if let SymbolicExpr::Call {
                    function: SymbolicFunction::Builtin(BuiltinFunction::Exp),
                    args: inner_args,
                } = arg
                    && inner_args.len() == 1
                {
                    let inner = &inner_args[0];
                    if context.assumptions.is_real(inner) {
                        return Ok(Some(RewriteResult {
                            expr: inner.clone(),
                            conditions: Vec::new(),
                        }));
                    }
                    if self.max {
                        return Ok(Some(RewriteResult {
                            expr: inner.clone(),
                            conditions: vec![Condition::Real(inner.clone())],
                        }));
                    }
                }
                Ok(None)
            }
            BuiltinFunction::Log10 | BuiltinFunction::Log2 => {
                if let SymbolicExpr::Exact(value) = arg {
                    let base = if *builtin == BuiltinFunction::Log10 {
                        ExactRational::integer_with_budget(10, context.budget)?
                    } else {
                        ExactRational::integer_with_budget(2, context.budget)?
                    };
                    if let Some(exponent) = exact_integer_log(*value, base, context.budget)? {
                        return Ok(Some(RewriteResult {
                            expr: SymbolicExpr::Exact(exponent),
                            conditions: Vec::new(),
                        }));
                    }
                }
                Ok(None)
            }
            _ => Ok(None),
        }
    }
}

fn exact_integer_log(
    value: ExactRational,
    base: ExactRational,
    budget: &SymbolicBudget,
) -> Result<Option<ExactRational>, SymbolicError> {
    if value.is_zero() || value.is_negative() || base <= ExactRational::one() {
        return Ok(None);
    }
    let mut current = ExactRational::one();
    let mut exponent = 0i32;
    while current < value {
        let next = current.mul(base, budget)?;
        if next == value {
            return Ok(Some(ExactRational::integer_with_budget(
                i128::from(exponent + 1),
                budget,
            )?));
        }
        if next > value {
            break;
        }
        current = next;
        exponent += 1;
        if exponent > 1024 {
            return Ok(None);
        }
    }
    if current == value {
        return Ok(Some(ExactRational::integer_with_budget(
            i128::from(exponent),
            budget,
        )?));
    }
    // Negative powers of 10/2.
    let reciprocal = base.recip(budget)?;
    let mut current = ExactRational::one();
    let mut exponent = 0i32;
    while current > value {
        let next = current.mul(reciprocal, budget)?;
        if next == value {
            return Ok(Some(ExactRational::integer_with_budget(
                i128::from(-(exponent + 1)),
                budget,
            )?));
        }
        if next < value {
            break;
        }
        current = next;
        exponent += 1;
        if exponent > 1024 {
            return Ok(None);
        }
    }
    Ok(None)
}

// ---------------------------------------------------------------------------
// Trigonometric rules
// ---------------------------------------------------------------------------

fn rational_multiple_of_pi(expr: &SymbolicExpr) -> Option<ExactRational> {
    match expr {
        SymbolicExpr::Constant(Constant::Pi) => Some(ExactRational::one()),
        SymbolicExpr::Mul(factors) if factors.len() == 2 => {
            let mut coefficient = None;
            let mut has_pi = false;
            for factor in factors {
                match factor {
                    SymbolicExpr::Exact(value) => {
                        if coefficient.is_some() {
                            return None;
                        }
                        coefficient = Some(*value);
                    }
                    SymbolicExpr::Constant(Constant::Pi) => has_pi = true,
                    _ => return None,
                }
            }
            if has_pi { coefficient } else { None }
        }
        _ => None,
    }
}

fn sqrt_multiple(
    coefficient: ExactRational,
    radicand: i128,
    budget: &SymbolicBudget,
) -> Result<SymbolicExpr, SymbolicError> {
    let radicand = ExactRational::integer_with_budget(radicand, budget)?;
    let root = SymbolicExpr::Call {
        function: SymbolicFunction::Builtin(BuiltinFunction::Sqrt),
        args: vec![SymbolicExpr::Exact(radicand)],
    };
    if coefficient == ExactRational::one() {
        Ok(root)
    } else {
        let mut factors = vec![SymbolicExpr::Exact(coefficient), root];
        factors.sort();
        Ok(SymbolicExpr::Mul(factors))
    }
}

fn reduce_mod(
    value: ExactRational,
    modulus_den: i128,
    budget: &SymbolicBudget,
) -> Result<Option<ExactRational>, SymbolicError> {
    let denominator = value.denominator_i128();
    let Some(period) = denominator.checked_mul(modulus_den) else {
        return Ok(None);
    };
    let remainder = value.numerator_i128().rem_euclid(period);
    Ok(Some(ExactRational::new_with_budget(
        remainder,
        denominator,
        budget,
    )?))
}

fn sin_special(
    r: ExactRational,
    budget: &SymbolicBudget,
) -> Result<Option<SymbolicExpr>, SymbolicError> {
    let Some(r) = reduce_mod(r, 2, budget)? else {
        return Ok(None);
    };
    let zero = ExactRational::zero();
    let one = ExactRational::one();
    let half = ExactRational::new_with_budget(1, 2, budget)?;
    let one_sixth = ExactRational::new_with_budget(1, 6, budget)?;
    let one_quarter = ExactRational::new_with_budget(1, 4, budget)?;
    let one_third = ExactRational::new_with_budget(1, 3, budget)?;
    let two_thirds = ExactRational::new_with_budget(2, 3, budget)?;
    let three_quarters = ExactRational::new_with_budget(3, 4, budget)?;
    let five_sixths = ExactRational::new_with_budget(5, 6, budget)?;
    let seven_sixths = ExactRational::new_with_budget(7, 6, budget)?;
    let five_quarters = ExactRational::new_with_budget(5, 4, budget)?;
    let four_thirds = ExactRational::new_with_budget(4, 3, budget)?;
    let three_halves = ExactRational::new_with_budget(3, 2, budget)?;
    let five_thirds = ExactRational::new_with_budget(5, 3, budget)?;
    let seven_quarters = ExactRational::new_with_budget(7, 4, budget)?;
    let eleven_sixths = ExactRational::new_with_budget(11, 6, budget)?;
    let sign = |negative: bool,
                expr: SymbolicExpr,
                budget: &SymbolicBudget|
     -> Result<SymbolicExpr, SymbolicError> {
        if negative {
            let mut factors = vec![
                SymbolicExpr::Exact(ExactRational::new_with_budget(-1, 1, budget)?),
                expr,
            ];
            factors.sort();
            Ok(SymbolicExpr::Mul(factors))
        } else {
            Ok(expr)
        }
    };
    if r == zero || r == one {
        return Ok(Some(SymbolicExpr::Exact(zero)));
    }
    if r == one_sixth || r == five_sixths {
        return Ok(Some(SymbolicExpr::Exact(half)));
    }
    if r == one_quarter || r == three_quarters {
        return Ok(Some(sqrt_multiple(half, 2, budget)?));
    }
    if r == one_third || r == two_thirds {
        return Ok(Some(sqrt_multiple(half, 3, budget)?));
    }
    if r == half {
        return Ok(Some(SymbolicExpr::Exact(one)));
    }
    if r == seven_sixths || r == eleven_sixths {
        return Ok(Some(sign(true, SymbolicExpr::Exact(half), budget)?));
    }
    if r == five_quarters || r == seven_quarters {
        return Ok(Some(sign(true, sqrt_multiple(half, 2, budget)?, budget)?));
    }
    if r == four_thirds || r == five_thirds {
        return Ok(Some(sign(true, sqrt_multiple(half, 3, budget)?, budget)?));
    }
    if r == three_halves {
        return Ok(Some(SymbolicExpr::Exact(ExactRational::new_with_budget(
            -1, 1, budget,
        )?)));
    }
    Ok(None)
}

fn cos_special(
    r: ExactRational,
    budget: &SymbolicBudget,
) -> Result<Option<SymbolicExpr>, SymbolicError> {
    let shifted = r.add(ExactRational::new_with_budget(1, 2, budget)?, budget)?;
    sin_special(shifted, budget)
}

fn tan_special(
    r: ExactRational,
    budget: &SymbolicBudget,
) -> Result<Option<SymbolicExpr>, SymbolicError> {
    let Some(r) = reduce_mod(r, 1, budget)? else {
        return Ok(None);
    };
    let zero = ExactRational::zero();
    let one = ExactRational::one();
    let half = ExactRational::new_with_budget(1, 2, budget)?;
    let one_sixth = ExactRational::new_with_budget(1, 6, budget)?;
    let one_quarter = ExactRational::new_with_budget(1, 4, budget)?;
    let one_third = ExactRational::new_with_budget(1, 3, budget)?;
    let two_thirds = ExactRational::new_with_budget(2, 3, budget)?;
    let three_quarters = ExactRational::new_with_budget(3, 4, budget)?;
    let five_sixths = ExactRational::new_with_budget(5, 6, budget)?;
    if r == zero {
        return Ok(Some(SymbolicExpr::Exact(zero)));
    }
    if r == half {
        return Ok(None);
    }
    if r == one_quarter {
        return Ok(Some(SymbolicExpr::Exact(one)));
    }
    if r == three_quarters {
        return Ok(Some(SymbolicExpr::Exact(ExactRational::new_with_budget(
            -1, 1, budget,
        )?)));
    }
    if r == one_sixth || r == five_sixths {
        let magnitude = sqrt_multiple(ExactRational::new_with_budget(1, 3, budget)?, 3, budget)?;
        if r == five_sixths {
            let mut factors = vec![
                SymbolicExpr::Exact(ExactRational::new_with_budget(-1, 1, budget)?),
                magnitude,
            ];
            factors.sort();
            return Ok(Some(SymbolicExpr::Mul(factors)));
        }
        return Ok(Some(magnitude));
    }
    if r == one_third || r == two_thirds {
        let magnitude = sqrt_multiple(ExactRational::one(), 3, budget)?;
        if r == two_thirds {
            let mut factors = vec![
                SymbolicExpr::Exact(ExactRational::new_with_budget(-1, 1, budget)?),
                magnitude,
            ];
            factors.sort();
            return Ok(Some(SymbolicExpr::Mul(factors)));
        }
        return Ok(Some(magnitude));
    }
    Ok(None)
}

#[derive(Debug)]
struct TrigSpecialRule;

impl RewriteRule for TrigSpecialRule {
    fn id(&self) -> &'static str {
        "trig-special"
    }

    fn apply(
        &self,
        expr: &SymbolicExpr,
        context: &mut RuleContext<'_>,
    ) -> Result<Option<RewriteResult>, SymbolicError> {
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
        let Some(multiple) = rational_multiple_of_pi(&args[0]) else {
            return Ok(None);
        };
        let value = match builtin {
            BuiltinFunction::Sin => sin_special(multiple, context.budget)?,
            BuiltinFunction::Cos => cos_special(multiple, context.budget)?,
            BuiltinFunction::Tan => tan_special(multiple, context.budget)?,
            _ => None,
        };
        Ok(value.map(|expr| RewriteResult {
            expr,
            conditions: Vec::new(),
        }))
    }
}

#[derive(Debug)]
struct TrigParityRule;

impl RewriteRule for TrigParityRule {
    fn id(&self) -> &'static str {
        "trig-parity"
    }

    fn apply(
        &self,
        expr: &SymbolicExpr,
        context: &mut RuleContext<'_>,
    ) -> Result<Option<RewriteResult>, SymbolicError> {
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
        let Some(absolute) = split_negative_argument(&args[0], context.budget)? else {
            return Ok(None);
        };
        let odd = match builtin {
            BuiltinFunction::Sin
            | BuiltinFunction::Tan
            | BuiltinFunction::Sinh
            | BuiltinFunction::Tanh
            | BuiltinFunction::Asin
            | BuiltinFunction::Atan
            | BuiltinFunction::Asinh
            | BuiltinFunction::Atanh => Some(true),
            BuiltinFunction::Cos | BuiltinFunction::Cosh => Some(false),
            _ => None,
        };
        let Some(odd) = odd else {
            return Ok(None);
        };
        let rewritten_call = SymbolicExpr::Call {
            function: SymbolicFunction::Builtin(*builtin),
            args: vec![absolute],
        };
        let rewritten = if odd {
            negate_raw(rewritten_call, context.budget)?
        } else {
            rewritten_call
        };
        Ok(Some(RewriteResult {
            expr: rewritten,
            conditions: Vec::new(),
        }))
    }
}

// ---------------------------------------------------------------------------
// Pythagorean identity
// ---------------------------------------------------------------------------

#[derive(Debug)]
struct PythagoreanRule;

fn sin_cos_square_term(term: &SymbolicExpr) -> Option<(SymbolicExpr, bool, ExactRational)> {
    fn square_call(expr: &SymbolicExpr) -> Option<(&SymbolicExpr, bool)> {
        let SymbolicExpr::Pow { base, exponent } = expr else {
            return None;
        };
        let SymbolicExpr::Exact(value) = exponent.as_ref() else {
            return None;
        };
        if *value != ExactRational::new(2, 1).ok()? {
            return None;
        }
        let SymbolicExpr::Call { function, args } = base.as_ref() else {
            return None;
        };
        if args.len() != 1 {
            return None;
        }
        match function {
            SymbolicFunction::Builtin(BuiltinFunction::Sin) => Some((&args[0], true)),
            SymbolicFunction::Builtin(BuiltinFunction::Cos) => Some((&args[0], false)),
            _ => None,
        }
    }
    match term {
        SymbolicExpr::Pow { .. } => {
            let (arg, is_sin) = square_call(term)?;
            Some((arg.clone(), is_sin, ExactRational::one()))
        }
        SymbolicExpr::Mul(factors) => {
            let mut coefficient = ExactRational::one();
            let mut square = None;
            for factor in factors {
                if let SymbolicExpr::Exact(value) = factor {
                    coefficient = coefficient.mul(*value, &SymbolicBudget::default()).ok()?;
                } else {
                    let found = square_call(factor)?;
                    if square.is_some() {
                        return None;
                    }
                    square = Some(found);
                }
            }
            let (arg, is_sin) = square?;
            Some((arg.clone(), is_sin, coefficient))
        }
        _ => None,
    }
}

impl RewriteRule for PythagoreanRule {
    fn id(&self) -> &'static str {
        "pythagorean"
    }

    fn apply(
        &self,
        expr: &SymbolicExpr,
        context: &mut RuleContext<'_>,
    ) -> Result<Option<RewriteResult>, SymbolicError> {
        let SymbolicExpr::Add(terms) = expr else {
            return Ok(None);
        };
        for first in 0..terms.len() {
            let Some((arg_first, is_sin_first, coeff_first)) = sin_cos_square_term(&terms[first])
            else {
                continue;
            };
            for second in (first + 1)..terms.len() {
                let Some((arg_second, is_sin_second, coeff_second)) =
                    sin_cos_square_term(&terms[second])
                else {
                    continue;
                };
                if arg_first == arg_second
                    && is_sin_first != is_sin_second
                    && coeff_first == coeff_second
                {
                    let mut remaining = Vec::new();
                    for (index, term) in terms.iter().enumerate() {
                        if index != first && index != second {
                            remaining.push(term.clone());
                        }
                    }
                    let replacement = SymbolicExpr::Exact(coeff_first);
                    remaining.push(replacement);
                    let rewritten = normalize_budgeted_cancel(
                        SymbolicExpr::Add(remaining),
                        context.budget,
                        context.cancel,
                    )?;
                    return Ok(Some(RewriteResult {
                        expr: rewritten,
                        conditions: Vec::new(),
                    }));
                }
            }
        }
        Ok(None)
    }
}
