//! Exact symbolic differentiation and integration.

use std::collections::BTreeSet;

use crate::assume::{AssumptionSet, Condition};
use crate::canonical::normalize_budgeted_cancel_ref;
use crate::error::{CancelFlag, LimitKind, SymbolicBudget, SymbolicError, checkpoint};
use crate::exact::ExactRational;
use crate::expr::{BuiltinFunction, Constant, Symbol, SymbolicExpr, SymbolicFunction};
use crate::poly::RationalFunction;
use crate::sampling;
use crate::util;

mod algebraic;
mod definite;
mod patterns;
mod special;

pub(crate) use patterns::sign_hint;

/// Result of a symbolic calculus operation with side conditions that were
/// required for the transformation to be valid.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CalculusResult {
    /// Resulting expression.
    pub expr: SymbolicExpr,
    /// Side conditions emitted by the operation, sorted and deduplicated.
    pub conditions: Vec<Condition>,
}

struct DiffCtx<'a> {
    budget: &'a SymbolicBudget,
    cancel: &'a dyn CancelFlag,
    conditions: BTreeSet<Condition>,
    steps: usize,
}

impl<'a> DiffCtx<'a> {
    fn new(budget: &'a SymbolicBudget, cancel: &'a dyn CancelFlag) -> Self {
        Self {
            budget,
            cancel,
            conditions: BTreeSet::new(),
            steps: 0,
        }
    }

    fn step(&mut self) -> Result<(), SymbolicError> {
        checkpoint(self.cancel)?;
        self.steps = self.steps.saturating_add(1);
        if self.steps > self.budget.max_rewrite_steps {
            return Err(SymbolicError::limit(
                LimitKind::RewriteSteps,
                self.steps,
                self.budget.max_rewrite_steps,
            ));
        }
        Ok(())
    }

    fn add_condition(&mut self, condition: Condition) -> Result<(), SymbolicError> {
        let normalized = util::normalize_condition(&condition, self.budget, self.cancel)?;
        self.conditions.insert(normalized);
        Ok(())
    }

    fn norm(&self, expr: &SymbolicExpr) -> Result<SymbolicExpr, SymbolicError> {
        normalize_budgeted_cancel_ref(expr, self.budget, self.cancel)
    }

    fn diff(
        &mut self,
        expr: &SymbolicExpr,
        variable: &Symbol,
        depth: usize,
    ) -> Result<SymbolicExpr, SymbolicError> {
        if depth > self.budget.max_depth {
            return Err(SymbolicError::LimitExceeded {
                kind: LimitKind::Depth,
                observed: depth as u64,
                allowed: self.budget.max_depth as u64,
            });
        }
        self.step()?;
        if util::is_free_of(expr, variable) {
            return Ok(util::zero());
        }
        match expr {
            SymbolicExpr::Exact(_) | SymbolicExpr::Approx(_) | SymbolicExpr::Constant(_) => {
                Ok(util::zero())
            }
            SymbolicExpr::Symbol(symbol) => {
                if symbol == variable {
                    Ok(util::one())
                } else {
                    Ok(util::zero())
                }
            }
            SymbolicExpr::Add(terms) => {
                let mut derivatives = Vec::with_capacity(terms.len());
                for term in terms {
                    let derivative = self.diff(term, variable, depth + 1)?;
                    if !derivative.is_zero() {
                        derivatives.push(derivative);
                    }
                }
                util::add(derivatives, self.budget, self.cancel)
            }
            SymbolicExpr::Mul(factors) => {
                let mut sum_terms = Vec::with_capacity(factors.len());
                for (index, factor) in factors.iter().enumerate() {
                    let derivative = self.diff(factor, variable, depth + 1)?;
                    if derivative.is_zero() {
                        continue;
                    }
                    let mut product_factors = Vec::with_capacity(factors.len());
                    for (other_index, other) in factors.iter().enumerate() {
                        if other_index == index {
                            product_factors.push(derivative.clone());
                        } else {
                            product_factors.push(other.clone());
                        }
                    }
                    sum_terms.push(util::mul(product_factors, self.budget, self.cancel)?);
                }
                util::add(sum_terms, self.budget, self.cancel)
            }
            SymbolicExpr::Pow { base, exponent } => {
                let base_has = base.contains_symbol(variable);
                let exponent_has = exponent.contains_symbol(variable);
                if !base_has && !exponent_has {
                    return Ok(util::zero());
                }
                if !exponent_has {
                    let base_derivative = self.diff(base, variable, depth + 1)?;
                    if base_derivative.is_zero() {
                        return Ok(util::zero());
                    }
                    if let SymbolicExpr::Exact(value) = exponent.as_ref() {
                        if value.is_zero() {
                            return Ok(util::zero());
                        }
                        if value == &ExactRational::one() {
                            return Ok(base_derivative);
                        }
                        if value.is_negative() {
                            self.add_condition(Condition::NonZero((**base).clone()))?;
                        }
                    } else {
                        self.add_condition(Condition::NonZero((**base).clone()))?;
                    }
                    let reduced_exponent =
                        util::sub((**exponent).clone(), util::one(), self.budget, self.cancel)?;
                    let power =
                        util::pow((**base).clone(), reduced_exponent, self.budget, self.cancel)?;
                    let scaled = util::mul(
                        vec![(**exponent).clone(), power, base_derivative],
                        self.budget,
                        self.cancel,
                    )?;
                    return self.norm(&scaled);
                }
                let exponent_derivative = self.diff(exponent, variable, depth + 1)?;
                if !base_has {
                    if exponent_derivative.is_zero() {
                        return Ok(util::zero());
                    }
                    if !base.is_known_nonzero() {
                        self.add_condition(Condition::NonZero((**base).clone()))?;
                    }
                    let log_base = if matches!(base.as_ref(), SymbolicExpr::Constant(Constant::E)) {
                        util::one()
                    } else {
                        util::builtin(
                            BuiltinFunction::Ln,
                            vec![(**base).clone()],
                            self.budget,
                            self.cancel,
                        )?
                    };
                    let power = expr.clone();
                    let product = util::mul(
                        vec![power, log_base, exponent_derivative],
                        self.budget,
                        self.cancel,
                    )?;
                    return self.norm(&product);
                }
                let base_derivative = self.diff(base, variable, depth + 1)?;
                self.add_condition(Condition::NonZero((**base).clone()))?;
                let log_base = util::builtin(
                    BuiltinFunction::Ln,
                    vec![(**base).clone()],
                    self.budget,
                    self.cancel,
                )?;
                let first = util::mul(
                    vec![exponent_derivative, log_base],
                    self.budget,
                    self.cancel,
                )?;
                let exponent_times_derivative = util::mul(
                    vec![(**exponent).clone(), base_derivative],
                    self.budget,
                    self.cancel,
                )?;
                let second = if exponent_times_derivative == **base {
                    util::one()
                } else {
                    util::div(
                        exponent_times_derivative,
                        (**base).clone(),
                        self.budget,
                        self.cancel,
                    )?
                };
                let total = util::add(vec![first, second], self.budget, self.cancel)?;
                let result = util::mul(vec![expr.clone(), total], self.budget, self.cancel)?;
                self.norm(&result)
            }
            SymbolicExpr::Call { function, args } => {
                self.diff_call(function, args, variable, depth)
            }
            SymbolicExpr::Quantity {
                magnitude,
                dimension,
            } => {
                let derivative = self.diff(magnitude, variable, depth + 1)?;
                if derivative.is_zero() {
                    return Ok(util::zero());
                }
                self.norm(&SymbolicExpr::Quantity {
                    magnitude: Box::new(derivative),
                    dimension: *dimension,
                })
            }
        }
    }

    /// Chain rule over every argument of a special function.
    fn diff_named_call(
        &mut self,
        name: &str,
        args: &[SymbolicExpr],
        variable: &Symbol,
        depth: usize,
    ) -> Result<SymbolicExpr, SymbolicError> {
        let mut terms = Vec::new();
        for (index, arg) in args.iter().enumerate() {
            let inner = self.diff(arg, variable, depth + 1)?;
            if inner.is_zero() {
                continue;
            }
            let limits = (self.budget, self.cancel);
            let Some(outer) = crate::special::partial_derivative(name, args, index, limits)? else {
                return Err(SymbolicError::Unsupported {
                    operation: "diff",
                    reason: format!("the derivative of {name} is not known"),
                });
            };
            terms.push(util::mul(vec![outer, inner], self.budget, self.cancel)?);
        }
        util::add(terms, self.budget, self.cancel)
    }

    fn diff_call(
        &mut self,
        function: &SymbolicFunction,
        args: &[SymbolicExpr],
        variable: &Symbol,
        depth: usize,
    ) -> Result<SymbolicExpr, SymbolicError> {
        let builtin = match function {
            SymbolicFunction::Builtin(builtin) => builtin,
            SymbolicFunction::Named(name) => {
                return self.diff_named_call(name.as_str(), args, variable, depth);
            }
        };
        let argument = args
            .first()
            .cloned()
            .ok_or_else(|| SymbolicError::InvalidInput {
                message: "builtin function is missing its argument".into(),
            })?;
        if *builtin == BuiltinFunction::Atan2 {
            let y = args
                .first()
                .cloned()
                .ok_or_else(|| SymbolicError::InvalidInput {
                    message: "atan2 expects two arguments".into(),
                })?;
            let x = args
                .get(1)
                .cloned()
                .ok_or_else(|| SymbolicError::InvalidInput {
                    message: "atan2 expects two arguments".into(),
                })?;
            let dy = self.diff(&y, variable, depth + 1)?;
            let dx = self.diff(&x, variable, depth + 1)?;
            if dy.is_zero() && dx.is_zero() {
                return Ok(util::zero());
            }
            let numerator_left = util::mul(vec![x.clone(), dy], self.budget, self.cancel)?;
            let numerator_right = util::mul(vec![y, dx], self.budget, self.cancel)?;
            let numerator = util::sub(numerator_left, numerator_right, self.budget, self.cancel)?;
            let x_squared = util::pow(x, util::integer(2, self.budget)?, self.budget, self.cancel)?;
            let y = args
                .first()
                .cloned()
                .ok_or_else(|| SymbolicError::InvalidInput {
                    message: "atan2 expects two arguments".into(),
                })?;
            let y_squared = util::pow(y, util::integer(2, self.budget)?, self.budget, self.cancel)?;
            let denominator = util::add(vec![x_squared, y_squared], self.budget, self.cancel)?;
            self.add_condition(Condition::NonZero(denominator.clone()))?;
            return util::div(numerator, denominator, self.budget, self.cancel);
        }
        if *builtin == BuiltinFunction::Dirac
            && let Some(inner) = args.last()
        {
            // Δ(n, u)' = Δ(n + 1, u) * u'
            let inner_derivative = self.diff(inner, variable, depth + 1)?;
            let order = if args.len() == 2 {
                argument
            } else {
                util::zero()
            };
            let order = util::add(vec![order, util::one()], self.budget, self.cancel)?;
            let raised = util::builtin(
                BuiltinFunction::Dirac,
                vec![order, inner.clone()],
                self.budget,
                self.cancel,
            )?;
            return util::mul(vec![raised, inner_derivative], self.budget, self.cancel);
        }
        let du = self.diff(&argument, variable, depth + 1)?;
        if du.is_zero() {
            return Ok(util::zero());
        }
        let u = argument;
        let outer = match builtin {
            BuiltinFunction::Sin => {
                util::builtin(BuiltinFunction::Cos, vec![u], self.budget, self.cancel)?
            }
            BuiltinFunction::Cos => {
                let sin = util::builtin(BuiltinFunction::Sin, vec![u], self.budget, self.cancel)?;
                util::neg(sin, self.budget, self.cancel)?
            }
            BuiltinFunction::Tan => {
                let cos = util::builtin(BuiltinFunction::Cos, vec![u], self.budget, self.cancel)?;
                let exponent = util::integer(-2, self.budget)?;
                util::pow(cos, exponent, self.budget, self.cancel)?
            }
            BuiltinFunction::Cot => {
                let sin = util::builtin(BuiltinFunction::Sin, vec![u], self.budget, self.cancel)?;
                let exponent = util::integer(-2, self.budget)?;
                let positive = util::pow(sin, exponent, self.budget, self.cancel)?;
                util::neg(positive, self.budget, self.cancel)?
            }
            BuiltinFunction::Sec => {
                let sec = util::builtin(
                    BuiltinFunction::Sec,
                    vec![u.clone()],
                    self.budget,
                    self.cancel,
                )?;
                let tan = util::builtin(BuiltinFunction::Tan, vec![u], self.budget, self.cancel)?;
                util::mul(vec![sec, tan], self.budget, self.cancel)?
            }
            BuiltinFunction::Csc => {
                let csc = util::builtin(
                    BuiltinFunction::Csc,
                    vec![u.clone()],
                    self.budget,
                    self.cancel,
                )?;
                let cot = util::builtin(BuiltinFunction::Cot, vec![u], self.budget, self.cancel)?;
                let product = util::mul(vec![csc, cot], self.budget, self.cancel)?;
                util::neg(product, self.budget, self.cancel)?
            }
            BuiltinFunction::Asin => {
                let squared =
                    util::pow(u, util::integer(2, self.budget)?, self.budget, self.cancel)?;
                let denom_arg = util::sub(util::one(), squared, self.budget, self.cancel)?;
                self.add_condition(Condition::NonZero(denom_arg.clone()))?;
                let root = util::sqrt(denom_arg, self.budget, self.cancel)?;
                util::div(util::one(), root, self.budget, self.cancel)?
            }
            BuiltinFunction::Acos => {
                let squared =
                    util::pow(u, util::integer(2, self.budget)?, self.budget, self.cancel)?;
                let denom_arg = util::sub(util::one(), squared, self.budget, self.cancel)?;
                self.add_condition(Condition::NonZero(denom_arg.clone()))?;
                let root = util::sqrt(denom_arg, self.budget, self.cancel)?;
                let quotient = util::div(util::one(), root, self.budget, self.cancel)?;
                util::neg(quotient, self.budget, self.cancel)?
            }
            BuiltinFunction::Atan => {
                let squared =
                    util::pow(u, util::integer(2, self.budget)?, self.budget, self.cancel)?;
                let denominator = util::add(vec![util::one(), squared], self.budget, self.cancel)?;
                self.add_condition(Condition::NonZero(denominator.clone()))?;
                util::div(util::one(), denominator, self.budget, self.cancel)?
            }
            BuiltinFunction::Sinh => {
                util::builtin(BuiltinFunction::Cosh, vec![u], self.budget, self.cancel)?
            }
            BuiltinFunction::Cosh => {
                util::builtin(BuiltinFunction::Sinh, vec![u], self.budget, self.cancel)?
            }
            BuiltinFunction::Tanh => {
                let cosh = util::builtin(BuiltinFunction::Cosh, vec![u], self.budget, self.cancel)?;
                let exponent = util::integer(-2, self.budget)?;
                util::pow(cosh, exponent, self.budget, self.cancel)?
            }
            BuiltinFunction::Asinh => {
                let squared =
                    util::pow(u, util::integer(2, self.budget)?, self.budget, self.cancel)?;
                let arg = util::add(vec![util::one(), squared], self.budget, self.cancel)?;
                let root = util::sqrt(arg, self.budget, self.cancel)?;
                util::div(util::one(), root, self.budget, self.cancel)?
            }
            BuiltinFunction::Acosh => {
                let squared =
                    util::pow(u, util::integer(2, self.budget)?, self.budget, self.cancel)?;
                let arg = util::sub(squared, util::one(), self.budget, self.cancel)?;
                self.add_condition(Condition::NonZero(arg.clone()))?;
                let root = util::sqrt(arg, self.budget, self.cancel)?;
                util::div(util::one(), root, self.budget, self.cancel)?
            }
            BuiltinFunction::Atanh => {
                let squared =
                    util::pow(u, util::integer(2, self.budget)?, self.budget, self.cancel)?;
                let denominator = util::sub(util::one(), squared, self.budget, self.cancel)?;
                self.add_condition(Condition::NonZero(denominator.clone()))?;
                util::div(util::one(), denominator, self.budget, self.cancel)?
            }
            BuiltinFunction::Exp => {
                util::builtin(BuiltinFunction::Exp, vec![u], self.budget, self.cancel)?
            }
            BuiltinFunction::Ln => {
                self.add_condition(Condition::NonZero(u.clone()))?;
                util::div(util::one(), u, self.budget, self.cancel)?
            }
            BuiltinFunction::Log10 => {
                self.add_condition(Condition::NonZero(u.clone()))?;
                let ten = util::integer(10, self.budget)?;
                let ln_ten =
                    util::builtin(BuiltinFunction::Ln, vec![ten], self.budget, self.cancel)?;
                let denominator = util::mul(vec![u, ln_ten], self.budget, self.cancel)?;
                util::div(util::one(), denominator, self.budget, self.cancel)?
            }
            BuiltinFunction::Log2 => {
                self.add_condition(Condition::NonZero(u.clone()))?;
                let two = util::integer(2, self.budget)?;
                let ln_two =
                    util::builtin(BuiltinFunction::Ln, vec![two], self.budget, self.cancel)?;
                let denominator = util::mul(vec![u, ln_two], self.budget, self.cancel)?;
                util::div(util::one(), denominator, self.budget, self.cancel)?
            }
            BuiltinFunction::Sqrt => {
                let root = util::sqrt(u.clone(), self.budget, self.cancel)?;
                let denominator = util::mul(
                    vec![util::integer(2, self.budget)?, root],
                    self.budget,
                    self.cancel,
                )?;
                util::div(util::one(), denominator, self.budget, self.cancel)?
            }
            BuiltinFunction::Cbrt => {
                let cbrt = util::builtin(
                    BuiltinFunction::Cbrt,
                    vec![u.clone()],
                    self.budget,
                    self.cancel,
                )?;
                let squared = util::pow(
                    cbrt,
                    util::integer(2, self.budget)?,
                    self.budget,
                    self.cancel,
                )?;
                let denominator = util::mul(
                    vec![util::integer(3, self.budget)?, squared],
                    self.budget,
                    self.cancel,
                )?;
                util::div(util::one(), denominator, self.budget, self.cancel)?
            }
            BuiltinFunction::Abs => {
                self.add_condition(Condition::NonZero(u.clone()))?;
                util::builtin(BuiltinFunction::Sign, vec![u], self.budget, self.cancel)?
            }
            BuiltinFunction::Sign => util::zero(),
            BuiltinFunction::Heaviside => {
                util::builtin(BuiltinFunction::Dirac, vec![u], self.budget, self.cancel)?
            }
            BuiltinFunction::Floor | BuiltinFunction::Ceil | BuiltinFunction::Kronecker => {
                return Err(SymbolicError::Unsupported {
                    operation: "diff",
                    reason: format!("{builtin} is not differentiable symbolically"),
                });
            }
            BuiltinFunction::Atan2 | BuiltinFunction::Dirac => {
                unreachable!("two-argument functions are handled above")
            }
        };
        util::mul(vec![outer, du], self.budget, self.cancel)
    }
}

/// Differentiate `expr` with respect to `variable` `order` times.
pub(crate) fn differentiate_expression(
    expr: &SymbolicExpr,
    variable: &Symbol,
    order: u32,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
) -> Result<CalculusResult, SymbolicError> {
    if order > budget.max_derivative_order {
        return Err(SymbolicError::limit(
            LimitKind::DerivativeOrder,
            order as usize,
            budget.max_derivative_order as usize,
        ));
    }
    let mut current = normalize_budgeted_cancel_ref(expr, budget, cancel)?;
    let mut ctx = DiffCtx::new(budget, cancel);
    for _ in 0..order {
        checkpoint(cancel)?;
        current = ctx.diff(&current, variable, 1)?;
    }
    if RationalFunction::from_expr(&current, budget, cancel)?.is_some() {
        current = crate::keywords::expand_expression(&current, budget, cancel)?;
    }
    Ok(CalculusResult {
        expr: current,
        conditions: ctx.conditions.into_iter().collect(),
    })
}

struct IntCtx<'a> {
    budget: &'a SymbolicBudget,
    cancel: &'a dyn CancelFlag,
    conditions: BTreeSet<Condition>,
    steps: usize,
    max_depth: usize,
}

impl<'a> IntCtx<'a> {
    fn new(budget: &'a SymbolicBudget, cancel: &'a dyn CancelFlag) -> Self {
        Self {
            budget,
            cancel,
            conditions: BTreeSet::new(),
            steps: 0,
            max_depth: budget.max_depth.min(16),
        }
    }

    fn step(&mut self) -> Result<(), SymbolicError> {
        checkpoint(self.cancel)?;
        self.steps = self.steps.saturating_add(1);
        if self.steps > self.budget.max_rewrite_steps {
            return Err(SymbolicError::limit(
                LimitKind::RewriteSteps,
                self.steps,
                self.budget.max_rewrite_steps,
            ));
        }
        Ok(())
    }

    fn add_condition(&mut self, condition: Condition) -> Result<(), SymbolicError> {
        let normalized = util::normalize_condition(&condition, self.budget, self.cancel)?;
        self.conditions.insert(normalized);
        Ok(())
    }

    fn norm(&self, expr: &SymbolicExpr) -> Result<SymbolicExpr, SymbolicError> {
        normalize_budgeted_cancel_ref(expr, self.budget, self.cancel)
    }

    fn diff_once(
        &self,
        expr: &SymbolicExpr,
        variable: &Symbol,
    ) -> Result<SymbolicExpr, SymbolicError> {
        let mut diff_ctx = DiffCtx::new(self.budget, self.cancel);
        diff_ctx.diff(expr, variable, 1)
    }

    fn integrate(
        &mut self,
        expr: &SymbolicExpr,
        variable: &Symbol,
        depth: usize,
    ) -> Result<SymbolicExpr, SymbolicError> {
        if depth > self.max_depth {
            return Err(SymbolicError::Unsupported {
                operation: "integrate",
                reason: "integration recursion depth exceeded".into(),
            });
        }
        self.step()?;
        let mut expr = self.norm(expr)?;
        if let SymbolicExpr::Pow { base, exponent } = &expr
            && matches!(exponent.as_ref(), SymbolicExpr::Exact(value) if *value == ExactRational::new(-1, 1)?)
            && let SymbolicExpr::Mul(factors) = base.as_ref()
        {
            let mut inverses = Vec::with_capacity(factors.len());
            for factor in factors {
                inverses.push(util::pow(
                    factor.clone(),
                    util::integer(-1, self.budget)?,
                    self.budget,
                    self.cancel,
                )?);
            }
            expr = util::mul(inverses, self.budget, self.cancel)?;
        }
        if util::is_free_of(&expr, variable) {
            let var_expr = SymbolicExpr::Symbol(variable.clone());
            return util::mul(vec![expr, var_expr], self.budget, self.cancel);
        }
        if let SymbolicExpr::Add(terms) = &expr {
            let mut integrated = Vec::with_capacity(terms.len());
            for term in terms {
                integrated.push(self.integrate(term, variable, depth + 1)?);
            }
            return util::add(integrated, self.budget, self.cancel);
        }
        if let SymbolicExpr::Quantity {
            magnitude,
            dimension,
        } = &expr
        {
            let inner = self.integrate(magnitude, variable, depth + 1)?;
            return self.norm(&SymbolicExpr::Quantity {
                magnitude: Box::new(inner),
                dimension: *dimension,
            });
        }
        if let Some(result) = self.try_table(&expr, variable)? {
            return self.norm(&result);
        }
        if let Some(result) = self.try_special_product(&expr, variable)? {
            return self.norm(&result);
        }
        if let Some((coefficient, rest)) = self.split_constant_factor(&expr, variable)? {
            let integrated = self.integrate(&rest, variable, depth + 1)?;
            return util::mul(vec![coefficient, integrated], self.budget, self.cancel);
        }
        if let Some(result) = self.try_step_or_delta(&expr, variable, depth)? {
            return self.norm(&result);
        }
        if let Some(result) = self.try_special_functions(&expr, variable, depth)? {
            return self.norm(&result);
        }
        match self.try_rational(&expr, variable) {
            Ok(Some(result)) => return self.norm(&result),
            Ok(None) | Err(SymbolicError::Unsupported { .. }) => {}
            Err(error) => return Err(error),
        }
        if depth < self.max_depth {
            if let Some(result) = self.try_linear_radical(&expr, variable, depth)? {
                return self.norm(&result);
            }
            if let Some(result) = self.try_quadratic_denominator(&expr, variable)? {
                return self.norm(&result);
            }
            if let Some(result) = self.try_linear_factors(&expr, variable)? {
                return self.norm(&result);
            }
            if let Some(result) = self.try_substitution(&expr, variable, depth)? {
                return self.norm(&result);
            }
            if algebraic::divides_by_trigonometric_sum(&expr, variable)
                && let Some(result) = self.try_half_angle(&expr, variable, depth)?
            {
                return self.norm(&result);
            }
            if let Some(result) = self.try_quadratic_radical(&expr, variable)? {
                return self.norm(&result);
            }
            if let Some(result) = self.try_parts(&expr, variable, depth)? {
                return self.norm(&result);
            }
            if let Some(sum) = self.trig_product_to_sum(&expr, variable)?
                && sum != expr
            {
                return self.integrate(&sum, variable, depth + 1);
            }
            if let Some(result) = self.try_half_angle(&expr, variable, depth)? {
                return self.norm(&result);
            }
            // A product of sums may only be integrable term by term.
            let expanded = util::tidy(&expr, self.budget, self.cancel).and_then(|tidied| {
                crate::keywords::expand_expression(&tidied, self.budget, self.cancel)
            })?;
            if expanded != expr {
                return self.integrate(&expanded, variable, depth + 4);
            }
        }
        Err(SymbolicError::Unsupported {
            operation: "integrate",
            reason: "no elementary antiderivative found in the supported subset".into(),
        })
    }

    /// Differentiate the result back and compare a few real samples.
    fn check_antiderivative(
        &self,
        integral: &SymbolicExpr,
        integrand: &SymbolicExpr,
        variable: &Symbol,
    ) -> Result<(), SymbolicError> {
        let mut difference = [self.diff_once(integral, variable)?, integrand.clone()];
        let mut parameters = integrand.symbols();
        parameters.remove(variable);
        for (index, parameter) in parameters.iter().enumerate() {
            let value = util::rational(13 + 7 * index as i128, 10, self.budget)?;
            for side in &mut difference {
                *side = util::substitute_var(side, parameter, &value, self.budget, self.cancel)?;
            }
        }
        for at in [0.37, 0.83, 1.71, 4.3, -0.61] {
            let at = sampling::Complex::real(at);
            let sample = |side: &SymbolicExpr| sampling::sample(side, variable, at);
            let (Some(left), Some(right)) = (sample(&difference[0]), sample(&difference[1])) else {
                continue;
            };
            let gap = (left.re - right.re).hypot(left.im - right.im);
            if right.im == 0.0 && left.im == 0.0 && gap > 1.0e-6 * right.abs().max(1.0) {
                return Err(SymbolicError::Unsupported {
                    operation: "integrate",
                    reason: "the candidate antiderivative failed verification".into(),
                });
            }
        }
        Ok(())
    }

    fn split_constant_factor(
        &mut self,
        expr: &SymbolicExpr,
        variable: &Symbol,
    ) -> Result<Option<(SymbolicExpr, SymbolicExpr)>, SymbolicError> {
        let SymbolicExpr::Mul(factors) = expr else {
            return Ok(None);
        };
        let mut constants = Vec::new();
        let mut variable_factors = Vec::new();
        for factor in factors {
            if util::is_free_of(factor, variable) {
                constants.push(factor.clone());
            } else {
                variable_factors.push(factor.clone());
            }
        }
        if constants.is_empty() || variable_factors.is_empty() {
            return Ok(None);
        }
        let coefficient = util::mul(constants, self.budget, self.cancel)?;
        let rest = util::mul(variable_factors, self.budget, self.cancel)?;
        Ok(Some((coefficient, rest)))
    }

    fn try_table(
        &mut self,
        expr: &SymbolicExpr,
        variable: &Symbol,
    ) -> Result<Option<SymbolicExpr>, SymbolicError> {
        // Linear argument substitution table: f(a*x + b).
        if expr == &SymbolicExpr::Symbol(variable.clone()) {
            let x = expr.clone();
            let squared = util::pow(x, util::integer(2, self.budget)?, self.budget, self.cancel)?;
            return Ok(Some(util::div(
                squared,
                util::integer(2, self.budget)?,
                self.budget,
                self.cancel,
            )?));
        }
        match expr {
            SymbolicExpr::Pow { base, exponent } => {
                if util::is_free_of(exponent, variable)
                    && let Some((slope, offset)) =
                        util::split_linear(base, variable, self.budget, self.cancel)?
                    && !slope.is_zero()
                {
                    let u = util::add(
                        vec![
                            util::mul(
                                vec![slope.clone(), SymbolicExpr::Symbol(variable.clone())],
                                self.budget,
                                self.cancel,
                            )?,
                            offset,
                        ],
                        self.budget,
                        self.cancel,
                    )?;
                    let one_over_slope =
                        util::div(util::one(), slope.clone(), self.budget, self.cancel)?;
                    if let SymbolicExpr::Exact(value) = exponent.as_ref()
                        && *value == ExactRational::new(-1, 1)?
                    {
                        let abs_u = util::builtin(
                            BuiltinFunction::Abs,
                            vec![u.clone()],
                            self.budget,
                            self.cancel,
                        )?;
                        let log = util::builtin(
                            BuiltinFunction::Ln,
                            vec![abs_u],
                            self.budget,
                            self.cancel,
                        )?;
                        self.add_condition(Condition::NonZero(u))?;
                        return Ok(Some(util::mul(
                            vec![one_over_slope, log],
                            self.budget,
                            self.cancel,
                        )?));
                    }
                    let next_exponent = util::add(
                        vec![(**exponent).clone(), util::one()],
                        self.budget,
                        self.cancel,
                    )?;
                    let powered =
                        util::pow(u.clone(), next_exponent.clone(), self.budget, self.cancel)?;
                    if let SymbolicExpr::Exact(value) = &next_exponent
                        && value.is_zero()
                    {
                        return Ok(None);
                    }
                    self.add_condition(Condition::NotEqual {
                        lhs: next_exponent.clone(),
                        rhs: util::zero(),
                    })?;
                    let denominator =
                        util::mul(vec![slope, next_exponent], self.budget, self.cancel)?;
                    return Ok(Some(util::div(
                        powered,
                        denominator,
                        self.budget,
                        self.cancel,
                    )?));
                }
                if util::is_free_of(base, variable)
                    && let Some((slope, offset)) =
                        util::split_linear(exponent, variable, self.budget, self.cancel)?
                    && !slope.is_zero()
                {
                    let u = util::add(
                        vec![
                            util::mul(
                                vec![slope.clone(), SymbolicExpr::Symbol(variable.clone())],
                                self.budget,
                                self.cancel,
                            )?,
                            offset,
                        ],
                        self.budget,
                        self.cancel,
                    )?;
                    if !base.is_known_nonzero() {
                        self.add_condition(Condition::NonZero((**base).clone()))?;
                    }
                    let log_base = if matches!(base.as_ref(), SymbolicExpr::Constant(Constant::E)) {
                        util::one()
                    } else {
                        util::builtin(
                            BuiltinFunction::Ln,
                            vec![(**base).clone()],
                            self.budget,
                            self.cancel,
                        )?
                    };
                    let power = util::pow((**base).clone(), u, self.budget, self.cancel)?;
                    let denominator = util::mul(vec![slope, log_base], self.budget, self.cancel)?;
                    return Ok(Some(util::div(
                        power,
                        denominator,
                        self.budget,
                        self.cancel,
                    )?));
                }
                // Powers of elementary trigonometric functions with linear argument.
                if let SymbolicExpr::Exact(exp_value) = exponent.as_ref()
                    && exp_value.is_integer()
                    && let SymbolicExpr::Call {
                        function: SymbolicFunction::Builtin(builtin),
                        args,
                    } = base.as_ref()
                    && args.len() == 1
                    && let Some((slope, offset)) =
                        util::split_linear(&args[0], variable, self.budget, self.cancel)?
                    && !slope.is_zero()
                {
                    let u = util::add(
                        vec![
                            util::mul(
                                vec![slope.clone(), SymbolicExpr::Symbol(variable.clone())],
                                self.budget,
                                self.cancel,
                            )?,
                            offset,
                        ],
                        self.budget,
                        self.cancel,
                    )?;
                    if let Some(result) =
                        self.trig_power_integral(*builtin, *exp_value, u.clone(), &slope)?
                    {
                        return Ok(Some(util::div(result, slope, self.budget, self.cancel)?));
                    }
                }
                Ok(None)
            }
            SymbolicExpr::Call { function, args } => {
                let SymbolicFunction::Builtin(builtin) = function else {
                    return Ok(None);
                };
                if args.len() != 1 {
                    return Ok(None);
                }
                let Some((slope, offset)) =
                    util::split_linear(&args[0], variable, self.budget, self.cancel)?
                else {
                    return Ok(None);
                };
                if slope.is_zero() {
                    return Ok(None);
                }
                let u = util::add(
                    vec![
                        util::mul(
                            vec![slope.clone(), SymbolicExpr::Symbol(variable.clone())],
                            self.budget,
                            self.cancel,
                        )?,
                        offset,
                    ],
                    self.budget,
                    self.cancel,
                )?;
                let integral = match builtin {
                    BuiltinFunction::Exp => {
                        let exp = util::builtin(
                            BuiltinFunction::Exp,
                            vec![u.clone()],
                            self.budget,
                            self.cancel,
                        )?;
                        Some(exp)
                    }
                    BuiltinFunction::Sin => {
                        let cos =
                            util::builtin(BuiltinFunction::Cos, vec![u], self.budget, self.cancel)?;
                        Some(util::neg(cos, self.budget, self.cancel)?)
                    }
                    BuiltinFunction::Cos => Some(util::builtin(
                        BuiltinFunction::Sin,
                        vec![u],
                        self.budget,
                        self.cancel,
                    )?),
                    BuiltinFunction::Tan => {
                        let cos =
                            util::builtin(BuiltinFunction::Cos, vec![u], self.budget, self.cancel)?;
                        let abs = util::builtin(
                            BuiltinFunction::Abs,
                            vec![cos],
                            self.budget,
                            self.cancel,
                        )?;
                        let log = util::builtin(
                            BuiltinFunction::Ln,
                            vec![abs],
                            self.budget,
                            self.cancel,
                        )?;
                        Some(util::neg(log, self.budget, self.cancel)?)
                    }
                    BuiltinFunction::Cot => {
                        let sin =
                            util::builtin(BuiltinFunction::Sin, vec![u], self.budget, self.cancel)?;
                        let abs = util::builtin(
                            BuiltinFunction::Abs,
                            vec![sin],
                            self.budget,
                            self.cancel,
                        )?;
                        Some(util::builtin(
                            BuiltinFunction::Ln,
                            vec![abs],
                            self.budget,
                            self.cancel,
                        )?)
                    }
                    BuiltinFunction::Sec => {
                        let sec = util::builtin(
                            BuiltinFunction::Sec,
                            vec![u.clone()],
                            self.budget,
                            self.cancel,
                        )?;
                        let tan =
                            util::builtin(BuiltinFunction::Tan, vec![u], self.budget, self.cancel)?;
                        let sum = util::add(vec![sec, tan], self.budget, self.cancel)?;
                        let abs = util::builtin(
                            BuiltinFunction::Abs,
                            vec![sum],
                            self.budget,
                            self.cancel,
                        )?;
                        Some(util::builtin(
                            BuiltinFunction::Ln,
                            vec![abs],
                            self.budget,
                            self.cancel,
                        )?)
                    }
                    BuiltinFunction::Csc => {
                        let csc = util::builtin(
                            BuiltinFunction::Csc,
                            vec![u.clone()],
                            self.budget,
                            self.cancel,
                        )?;
                        let cot =
                            util::builtin(BuiltinFunction::Cot, vec![u], self.budget, self.cancel)?;
                        let diff = util::sub(csc, cot, self.budget, self.cancel)?;
                        let abs = util::builtin(
                            BuiltinFunction::Abs,
                            vec![diff],
                            self.budget,
                            self.cancel,
                        )?;
                        Some(util::builtin(
                            BuiltinFunction::Ln,
                            vec![abs],
                            self.budget,
                            self.cancel,
                        )?)
                    }
                    BuiltinFunction::Sinh => Some(util::builtin(
                        BuiltinFunction::Cosh,
                        vec![u],
                        self.budget,
                        self.cancel,
                    )?),
                    BuiltinFunction::Cosh => Some(util::builtin(
                        BuiltinFunction::Sinh,
                        vec![u],
                        self.budget,
                        self.cancel,
                    )?),
                    BuiltinFunction::Tanh => {
                        let cosh = util::builtin(
                            BuiltinFunction::Cosh,
                            vec![u],
                            self.budget,
                            self.cancel,
                        )?;
                        Some(util::builtin(
                            BuiltinFunction::Ln,
                            vec![cosh],
                            self.budget,
                            self.cancel,
                        )?)
                    }
                    BuiltinFunction::Asin => {
                        let u_times_asin =
                            util::mul(vec![u.clone(), expr.clone()], self.budget, self.cancel)?;
                        let squared =
                            util::pow(u, util::integer(2, self.budget)?, self.budget, self.cancel)?;
                        let arg = util::sub(util::one(), squared, self.budget, self.cancel)?;
                        let root = util::sqrt(arg, self.budget, self.cancel)?;
                        Some(util::add(
                            vec![u_times_asin, root],
                            self.budget,
                            self.cancel,
                        )?)
                    }
                    BuiltinFunction::Acos => {
                        let u_times_acos =
                            util::mul(vec![u.clone(), expr.clone()], self.budget, self.cancel)?;
                        let squared =
                            util::pow(u, util::integer(2, self.budget)?, self.budget, self.cancel)?;
                        let arg = util::sub(util::one(), squared, self.budget, self.cancel)?;
                        let root = util::sqrt(arg, self.budget, self.cancel)?;
                        Some(util::sub(u_times_acos, root, self.budget, self.cancel)?)
                    }
                    BuiltinFunction::Atan => {
                        let u_times_atan =
                            util::mul(vec![u.clone(), expr.clone()], self.budget, self.cancel)?;
                        let squared =
                            util::pow(u, util::integer(2, self.budget)?, self.budget, self.cancel)?;
                        let arg = util::add(vec![util::one(), squared], self.budget, self.cancel)?;
                        let log = util::builtin(
                            BuiltinFunction::Ln,
                            vec![arg],
                            self.budget,
                            self.cancel,
                        )?;
                        let term = util::div(
                            log,
                            util::integer(2, self.budget)?,
                            self.budget,
                            self.cancel,
                        )?;
                        Some(util::sub(u_times_atan, term, self.budget, self.cancel)?)
                    }
                    BuiltinFunction::Asinh => {
                        let u_times =
                            util::mul(vec![u.clone(), expr.clone()], self.budget, self.cancel)?;
                        let squared =
                            util::pow(u, util::integer(2, self.budget)?, self.budget, self.cancel)?;
                        let arg = util::add(vec![util::one(), squared], self.budget, self.cancel)?;
                        let root = util::sqrt(arg, self.budget, self.cancel)?;
                        Some(util::sub(u_times, root, self.budget, self.cancel)?)
                    }
                    BuiltinFunction::Acosh => {
                        let u_times =
                            util::mul(vec![u.clone(), expr.clone()], self.budget, self.cancel)?;
                        let squared =
                            util::pow(u, util::integer(2, self.budget)?, self.budget, self.cancel)?;
                        let arg = util::sub(squared, util::one(), self.budget, self.cancel)?;
                        let root = util::sqrt(arg, self.budget, self.cancel)?;
                        Some(util::sub(u_times, root, self.budget, self.cancel)?)
                    }
                    BuiltinFunction::Atanh => {
                        let u_times =
                            util::mul(vec![u.clone(), expr.clone()], self.budget, self.cancel)?;
                        let squared =
                            util::pow(u, util::integer(2, self.budget)?, self.budget, self.cancel)?;
                        let arg = util::sub(util::one(), squared, self.budget, self.cancel)?;
                        let log = util::builtin(
                            BuiltinFunction::Ln,
                            vec![arg],
                            self.budget,
                            self.cancel,
                        )?;
                        let half = util::div(
                            log,
                            util::integer(2, self.budget)?,
                            self.budget,
                            self.cancel,
                        )?;
                        Some(util::add(vec![u_times, half], self.budget, self.cancel)?)
                    }
                    BuiltinFunction::Ln => {
                        let u_times =
                            util::mul(vec![u.clone(), expr.clone()], self.budget, self.cancel)?;
                        Some(util::sub(u_times, u, self.budget, self.cancel)?)
                    }
                    BuiltinFunction::Log10 => {
                        Some(self.formula("$u*log10($u) - $u/ln(10)", &[("u", &u)])?)
                    }
                    BuiltinFunction::Log2 => {
                        Some(self.formula("$u*log2($u) - $u/ln(2)", &[("u", &u)])?)
                    }
                    BuiltinFunction::Sqrt => {
                        let u_pow = util::pow(
                            u.clone(),
                            util::rational(3, 2, self.budget)?,
                            self.budget,
                            self.cancel,
                        )?;
                        Some(util::div(
                            u_pow,
                            util::rational(3, 2, self.budget)?,
                            self.budget,
                            self.cancel,
                        )?)
                    }
                    BuiltinFunction::Cbrt => {
                        let u_pow = util::pow(
                            u.clone(),
                            util::rational(4, 3, self.budget)?,
                            self.budget,
                            self.cancel,
                        )?;
                        Some(util::div(
                            u_pow,
                            util::rational(4, 3, self.budget)?,
                            self.budget,
                            self.cancel,
                        )?)
                    }
                    BuiltinFunction::Abs => Some(self.formula("$u*abs($u)/2", &[("u", &u)])?),
                    BuiltinFunction::Atan2
                    | BuiltinFunction::Heaviside
                    | BuiltinFunction::Dirac
                    | BuiltinFunction::Kronecker
                    | BuiltinFunction::Sign
                    | BuiltinFunction::Floor
                    | BuiltinFunction::Ceil => None,
                };
                if let Some(value) = integral {
                    return Ok(Some(util::div(value, slope, self.budget, self.cancel)?));
                }
                Ok(None)
            }
            _ => Ok(None),
        }
    }

    fn trig_power_integral(
        &mut self,
        builtin: BuiltinFunction,
        exponent: ExactRational,
        u: SymbolicExpr,
        _slope: &SymbolicExpr,
    ) -> Result<Option<SymbolicExpr>, SymbolicError> {
        let Some(power) = exponent
            .as_integer()
            .and_then(|value| i32::try_from(value).ok())
        else {
            return Ok(None);
        };
        let two = util::integer(2, self.budget)?;
        match (builtin, power) {
            (BuiltinFunction::Sec, 2) => {
                let tan = util::builtin(BuiltinFunction::Tan, vec![u], self.budget, self.cancel)?;
                Ok(Some(tan))
            }
            (BuiltinFunction::Csc, 2) => {
                let cot = util::builtin(BuiltinFunction::Cot, vec![u], self.budget, self.cancel)?;
                Ok(Some(util::neg(cot, self.budget, self.cancel)?))
            }
            (BuiltinFunction::Tan, 2) => {
                let tan = util::builtin(
                    BuiltinFunction::Tan,
                    vec![u.clone()],
                    self.budget,
                    self.cancel,
                )?;
                Ok(Some(util::sub(tan, u, self.budget, self.cancel)?))
            }
            (BuiltinFunction::Cot, 2) => {
                let cot = util::builtin(
                    BuiltinFunction::Cot,
                    vec![u.clone()],
                    self.budget,
                    self.cancel,
                )?;
                let negative = util::neg(cot, self.budget, self.cancel)?;
                Ok(Some(util::sub(negative, u, self.budget, self.cancel)?))
            }
            (BuiltinFunction::Sin, 2) => {
                let half_u = util::div(u.clone(), two.clone(), self.budget, self.cancel)?;
                let sin_u = util::builtin(
                    BuiltinFunction::Sin,
                    vec![u.clone()],
                    self.budget,
                    self.cancel,
                )?;
                let cos_u = util::builtin(BuiltinFunction::Cos, vec![u], self.budget, self.cancel)?;
                let product = util::mul(vec![sin_u, cos_u], self.budget, self.cancel)?;
                let half_product = util::div(product, two, self.budget, self.cancel)?;
                Ok(Some(util::sub(
                    half_u,
                    half_product,
                    self.budget,
                    self.cancel,
                )?))
            }
            (BuiltinFunction::Cos, 2) => {
                let half_u = util::div(u.clone(), two.clone(), self.budget, self.cancel)?;
                let sin_u = util::builtin(
                    BuiltinFunction::Sin,
                    vec![u.clone()],
                    self.budget,
                    self.cancel,
                )?;
                let cos_u = util::builtin(BuiltinFunction::Cos, vec![u], self.budget, self.cancel)?;
                let product = util::mul(vec![sin_u, cos_u], self.budget, self.cancel)?;
                let half_product = util::div(product, two, self.budget, self.cancel)?;
                Ok(Some(util::add(
                    vec![half_u, half_product],
                    self.budget,
                    self.cancel,
                )?))
            }
            _ => self.function_power(builtin, power, &u),
        }
    }

    fn try_special_product(
        &mut self,
        expr: &SymbolicExpr,
        variable: &Symbol,
    ) -> Result<Option<SymbolicExpr>, SymbolicError> {
        let SymbolicExpr::Mul(factors) = expr else {
            return Ok(None);
        };
        let mut exp_arg: Option<SymbolicExpr> = None;
        let mut trig: Option<(BuiltinFunction, SymbolicExpr)> = None;
        let mut extras = Vec::new();
        for factor in factors {
            match factor {
                SymbolicExpr::Call {
                    function: SymbolicFunction::Builtin(BuiltinFunction::Exp),
                    args,
                } if args.len() == 1 => {
                    if exp_arg.is_some() {
                        return Ok(None);
                    }
                    exp_arg = Some(args[0].clone());
                }
                SymbolicExpr::Call {
                    function:
                        SymbolicFunction::Builtin(kind @ (BuiltinFunction::Sin | BuiltinFunction::Cos)),
                    args,
                } if args.len() == 1 => {
                    if trig.is_some() {
                        return Ok(None);
                    }
                    trig = Some((*kind, args[0].clone()));
                }
                other => extras.push(other.clone()),
            }
        }
        let (Some(exp_arg), Some((trig_kind, trig_arg))) = (exp_arg, trig) else {
            return Ok(None);
        };
        if !extras.is_empty() {
            return Ok(None);
        }
        if util::is_free_of(&exp_arg, variable) || util::is_free_of(&trig_arg, variable) {
            return Ok(None);
        }
        let Some((a, _b_exp)) = util::split_linear(&exp_arg, variable, self.budget, self.cancel)?
        else {
            return Ok(None);
        };
        let Some((b, _b_trig)) = util::split_linear(&trig_arg, variable, self.budget, self.cancel)?
        else {
            return Ok(None);
        };
        if a.is_zero() || b.is_zero() {
            return Ok(None);
        }
        let exp_expr = util::builtin(
            BuiltinFunction::Exp,
            vec![exp_arg],
            self.budget,
            self.cancel,
        )?;
        let a2 = util::pow(
            a.clone(),
            util::integer(2, self.budget)?,
            self.budget,
            self.cancel,
        )?;
        let b2 = util::pow(
            b.clone(),
            util::integer(2, self.budget)?,
            self.budget,
            self.cancel,
        )?;
        let denominator = util::add(vec![a2, b2], self.budget, self.cancel)?;
        let sin = util::builtin(
            BuiltinFunction::Sin,
            vec![trig_arg.clone()],
            self.budget,
            self.cancel,
        )?;
        let cos = util::builtin(
            BuiltinFunction::Cos,
            vec![trig_arg],
            self.budget,
            self.cancel,
        )?;
        let numerator = match trig_kind {
            BuiltinFunction::Sin => {
                let left = util::mul(vec![a.clone(), sin], self.budget, self.cancel)?;
                let right = util::mul(vec![b.clone(), cos], self.budget, self.cancel)?;
                util::sub(left, right, self.budget, self.cancel)?
            }
            BuiltinFunction::Cos => {
                let left = util::mul(vec![a, cos], self.budget, self.cancel)?;
                let right = util::mul(vec![b, sin], self.budget, self.cancel)?;
                util::add(vec![left, right], self.budget, self.cancel)?
            }
            _ => return Ok(None),
        };
        let result = util::div(
            util::mul(vec![exp_expr, numerator], self.budget, self.cancel)?,
            denominator,
            self.budget,
            self.cancel,
        )?;
        Ok(Some(result))
    }

    fn try_rational(
        &mut self,
        expr: &SymbolicExpr,
        variable: &Symbol,
    ) -> Result<Option<SymbolicExpr>, SymbolicError> {
        let Some(rf) = RationalFunction::from_expr(expr, self.budget, self.cancel)? else {
            return Ok(None);
        };
        if rf.denominator.is_one() {
            return Ok(None);
        }
        let mut variables = rf.numerator.variables();
        variables.extend(rf.denominator.variables());
        if variables.iter().any(|symbol| symbol != variable) {
            return Ok(None);
        }
        let decomposition =
            crate::keywords::parfrac_expression(expr, variable, self.budget, self.cancel)?;
        let terms: Vec<SymbolicExpr> = match decomposition {
            SymbolicExpr::Add(terms) => terms,
            other => vec![other],
        };
        let mut integrated_terms = Vec::with_capacity(terms.len());
        for term in terms {
            if util::is_free_of(&term, variable) {
                let var_expr = SymbolicExpr::Symbol(variable.clone());
                integrated_terms.push(util::mul(vec![term, var_expr], self.budget, self.cancel)?);
            } else {
                integrated_terms.push(self.integrate_rational_term(&term, variable)?);
            }
        }
        Ok(Some(util::add(integrated_terms, self.budget, self.cancel)?))
    }

    fn integrate_rational_term(
        &mut self,
        term: &SymbolicExpr,
        variable: &Symbol,
    ) -> Result<SymbolicExpr, SymbolicError> {
        let Some(rf) = RationalFunction::from_expr(term, self.budget, self.cancel)? else {
            return Err(SymbolicError::Unsupported {
                operation: "integrate",
                reason: "rational term could not be normalized".into(),
            });
        };
        if rf.denominator.is_one() {
            return self.integrate(
                &rf.numerator.to_expr(self.budget, self.cancel)?,
                variable,
                1,
            );
        }
        let Some((_, denominator_dense)) = rf.denominator.to_univariate(self.budget)? else {
            return Err(SymbolicError::Unsupported {
                operation: "integrate",
                reason: "rational denominator is not univariate in the integration variable".into(),
            });
        };
        let numerator_dense = match rf.numerator.to_univariate(self.budget)? {
            Some((factor_variable, dense)) => {
                if factor_variable != *variable {
                    return Err(SymbolicError::Unsupported {
                        operation: "integrate",
                        reason: "rational factor does not use the integration variable".into(),
                    });
                }
                dense
            }
            None => {
                if let Some(constant) = rf.numerator.as_constant() {
                    vec![constant]
                } else {
                    return Err(SymbolicError::Unsupported {
                        operation: "integrate",
                        reason: "rational numerator is multivariate".into(),
                    });
                }
            }
        };
        self.integrate_factor_term(&numerator_dense, &denominator_dense, variable)
    }

    fn integrate_factor_term(
        &mut self,
        numerator_dense: &[ExactRational],
        denominator_dense: &[ExactRational],
        variable: &Symbol,
    ) -> Result<SymbolicExpr, SymbolicError> {
        let (_, factors) =
            crate::poly::factor_univariate_dense(denominator_dense, self.budget, self.cancel)?;
        if factors.len() != 1 {
            return Err(SymbolicError::Unsupported {
                operation: "integrate",
                reason: "rational term denominator has multiple factors".into(),
            });
        }
        let (factor, multiplicity) = &factors[0];
        self.integrate_factor_power(numerator_dense, factor, *multiplicity, variable)
    }

    fn integrate_factor_power(
        &mut self,
        numerator_dense: &[ExactRational],
        factor: &[ExactRational],
        multiplicity: u32,
        variable: &Symbol,
    ) -> Result<SymbolicExpr, SymbolicError> {
        let factor_degree = factor.len().saturating_sub(1);
        let leading = factor.last().copied().unwrap_or(ExactRational::zero());
        if leading.is_zero() {
            return Err(SymbolicError::Unsupported {
                operation: "integrate",
                reason: "degenerate rational factor".into(),
            });
        }
        let mut factor_monic = factor.to_vec();
        let mut numerator_scaled = numerator_dense.to_vec();
        if leading != ExactRational::one() {
            let reciprocal = leading.recip(self.budget)?;
            for value in &mut factor_monic {
                *value = value.mul(reciprocal, self.budget)?;
            }
            // The denominator factor is normalized to monic form; the
            // numerator is unchanged because partial-fraction terms are
            // already expressed against monic factors.
            let _ = &mut numerator_scaled;
        }
        if factor_degree == 1 {
            if numerator_scaled.len() > 1 {
                return Err(SymbolicError::Unsupported {
                    operation: "integrate",
                    reason: "linear factor term has non-constant numerator".into(),
                });
            }
            let constant = numerator_scaled
                .first()
                .copied()
                .unwrap_or(ExactRational::zero());
            let linear_expr = self.dense_linear_expr(&factor_monic, variable)?;
            let slope = ExactRational::one();
            if factor_monic[1] != ExactRational::one() {
                return Err(SymbolicError::Unsupported {
                    operation: "integrate",
                    reason: "internal error: factor is not monic".into(),
                });
            }
            if multiplicity == 1 {
                let abs = util::builtin(
                    BuiltinFunction::Abs,
                    vec![linear_expr],
                    self.budget,
                    self.cancel,
                )?;
                let log = util::builtin(BuiltinFunction::Ln, vec![abs], self.budget, self.cancel)?;
                let coefficient = constant.div(slope, self.budget)?;
                return util::mul(
                    vec![SymbolicExpr::Exact(coefficient), log],
                    self.budget,
                    self.cancel,
                );
            }
            let exponent = util::integer(1 - i128::from(multiplicity), self.budget)?;
            let power = util::pow(linear_expr, exponent, self.budget, self.cancel)?;
            let coeff =
                ExactRational::integer_with_budget(1 - i128::from(multiplicity), self.budget)?;
            let scaled_constant = constant.div(coeff, self.budget)?;
            return util::mul(
                vec![SymbolicExpr::Exact(scaled_constant), power],
                self.budget,
                self.cancel,
            );
        }
        if factor_degree == 2 {
            if factor_monic[2] != ExactRational::one() {
                return Err(SymbolicError::Unsupported {
                    operation: "integrate",
                    reason: "internal error: quadratic factor is not monic".into(),
                });
            }
            let d = factor_monic[1].mul(factor_monic[1], self.budget)?;
            let four_ac = ExactRational::integer_with_budget(4, self.budget)?
                .mul(factor_monic[0], self.budget)?
                .mul(factor_monic[2], self.budget)?;
            let discriminant = d.sub(four_ac, self.budget)?;
            if discriminant.is_zero() {
                return Err(SymbolicError::Unsupported {
                    operation: "integrate",
                    reason: "degenerate quadratic factor".into(),
                });
            }
            if discriminant.is_positive() {
                // Irrational roots: partial fractions stop at the quadratic.
                let numerator = patterns::dense_to_expr(&numerator_scaled, variable, self)?;
                let base = patterns::dense_to_expr(&factor_monic, variable, self)?;
                let power = util::integer(i128::from(multiplicity), self.budget)?;
                let term = self.formula(
                    "$p/$q^$n",
                    &[("p", &numerator), ("q", &base), ("n", &power)],
                )?;
                return self
                    .try_quadratic_denominator(&term, variable)?
                    .ok_or_else(|| SymbolicError::Unsupported {
                        operation: "integrate",
                        reason: "quadratic factor has irrational roots".into(),
                    });
            }
            // Hermite-style reduction for repeated irreducible quadratic
            // factors: reduce powers via the standard I_k recurrence.
            return self.integrate_quadratic_power(
                &numerator_scaled,
                &factor_monic,
                multiplicity,
                variable,
            );
        }
        self.integrate_irreducible_power(&numerator_scaled, &factor_monic, multiplicity, variable)
    }

    fn dense_linear_expr(
        &self,
        dense: &[ExactRational],
        variable: &Symbol,
    ) -> Result<SymbolicExpr, SymbolicError> {
        let x = SymbolicExpr::Symbol(variable.clone());
        let b = SymbolicExpr::Exact(dense.first().copied().unwrap_or(ExactRational::zero()));
        let a = SymbolicExpr::Exact(dense.get(1).copied().unwrap_or(ExactRational::zero()));
        util::add(
            vec![b, util::mul(vec![a, x], self.budget, self.cancel)?],
            self.budget,
            self.cancel,
        )
    }

    fn integrate_quadratic_power(
        &mut self,
        numerator_dense: &[ExactRational],
        factor: &[ExactRational],
        multiplicity: u32,
        variable: &Symbol,
    ) -> Result<SymbolicExpr, SymbolicError> {
        if factor.len() != 3 {
            return Err(SymbolicError::Unsupported {
                operation: "integrate",
                reason: "quadratic factor has unexpected degree".into(),
            });
        }
        let c0 = factor[0];
        let b = factor[1];
        let four = ExactRational::integer_with_budget(4, self.budget)?;
        let b2 = b.mul(b, self.budget)?;
        let d = four.mul(c0, self.budget)?.sub(b2, self.budget)?;
        if d.is_zero() {
            return Err(SymbolicError::Unsupported {
                operation: "integrate",
                reason: "degenerate quadratic factor".into(),
            });
        }
        let a2 = d.mul(
            ExactRational::new_with_budget(1, 4, self.budget)?,
            self.budget,
        )?;
        let n0 = numerator_dense
            .first()
            .copied()
            .unwrap_or(ExactRational::zero());
        let n1 = numerator_dense
            .get(1)
            .copied()
            .unwrap_or(ExactRational::zero());
        if numerator_dense.len() > 2 {
            return Err(SymbolicError::Unsupported {
                operation: "integrate",
                reason: "quadratic numerator degree is too high".into(),
            });
        }
        // u = x + b/2, numerator n1*x+n0 = M*u + N.
        let m = n1;
        let half_b = b.mul(
            ExactRational::new_with_budget(1, 2, self.budget)?,
            self.budget,
        )?;
        let n = n0.sub(n1.mul(half_b, self.budget)?, self.budget)?;
        let x = SymbolicExpr::Symbol(variable.clone());
        let u = util::add(
            vec![x, SymbolicExpr::Exact(half_b)],
            self.budget,
            self.cancel,
        )?;
        let u2 = util::pow(
            u.clone(),
            util::integer(2, self.budget)?,
            self.budget,
            self.cancel,
        )?;
        let denominator_poly =
            util::add(vec![u2, SymbolicExpr::Exact(a2)], self.budget, self.cancel)?;
        let mut total = util::zero();

        // Integral of M * u / (u^2 + a2)^k.
        if !m.is_zero() {
            let factor_m = SymbolicExpr::Exact(m);
            let part = if multiplicity == 1 {
                let log = util::builtin(
                    BuiltinFunction::Ln,
                    vec![denominator_poly.clone()],
                    self.budget,
                    self.cancel,
                )?;
                let ratio = util::div(
                    log,
                    util::integer(2, self.budget)?,
                    self.budget,
                    self.cancel,
                )?;
                util::mul(vec![factor_m, ratio], self.budget, self.cancel)?
            } else {
                let exponent = util::integer(1 - i128::from(multiplicity), self.budget)?;
                let power =
                    util::pow(denominator_poly.clone(), exponent, self.budget, self.cancel)?;
                let denom = exact_times(
                    ExactRational::integer_with_budget(-2, self.budget)?,
                    ExactRational::integer_with_budget(i128::from(multiplicity - 1), self.budget)?,
                    self.budget,
                )?;
                let ratio = util::div(power, SymbolicExpr::Exact(denom), self.budget, self.cancel)?;
                util::mul(vec![factor_m, ratio], self.budget, self.cancel)?
            };
            total = util::add(vec![total, part], self.budget, self.cancel)?;
        }
        if !n.is_zero() {
            let base_integral =
                self.integral_quadratic_power(u, a2, denominator_poly, multiplicity)?;
            let part = util::mul(
                vec![SymbolicExpr::Exact(n), base_integral],
                self.budget,
                self.cancel,
            )?;
            total = util::add(vec![total, part], self.budget, self.cancel)?;
        }
        Ok(total)
    }

    fn integral_quadratic_power(
        &mut self,
        u: SymbolicExpr,
        a2: ExactRational,
        denominator_poly: SymbolicExpr,
        power: u32,
    ) -> Result<SymbolicExpr, SymbolicError> {
        let sqrt_a2 = util::sqrt(SymbolicExpr::Exact(a2), self.budget, self.cancel)?;
        let atan_arg = util::div(u.clone(), sqrt_a2.clone(), self.budget, self.cancel)?;
        let atan = util::builtin(
            BuiltinFunction::Atan,
            vec![atan_arg],
            self.budget,
            self.cancel,
        )?;
        let base = util::div(atan, sqrt_a2, self.budget, self.cancel)?;
        if power <= 1 {
            return Ok(base);
        }
        // I_k = u / (2 a2 (k-1) (u^2+a2)^(k-1))
        //       + (2k-3)/(2 a2 (k-1)) * I_{k-1}
        let k = i128::from(power);
        let km1 = i128::from(power - 1);
        let two_a2_km1 = exact_times(
            ExactRational::integer_with_budget(2, self.budget)?,
            a2,
            self.budget,
        )?
        .mul(
            ExactRational::integer_with_budget(km1, self.budget)?,
            self.budget,
        )?;
        let exponent = util::integer(1 - k, self.budget)?;
        let den_power = util::pow(denominator_poly.clone(), exponent, self.budget, self.cancel)?;
        let first = util::div(
            util::mul(vec![u.clone(), den_power], self.budget, self.cancel)?,
            SymbolicExpr::Exact(two_a2_km1),
            self.budget,
            self.cancel,
        )?;
        let coefficient = exact_times(
            ExactRational::integer_with_budget(2 * k - 3, self.budget)?,
            ExactRational::new_with_budget(1, 2, self.budget)?,
            self.budget,
        )?;
        let coefficient = coefficient.div(
            ExactRational::integer_with_budget(km1, self.budget)?,
            self.budget,
        )?;
        let coefficient = coefficient.div(a2, self.budget)?;
        let previous = self.integral_quadratic_power(u, a2, denominator_poly, power - 1)?;
        let second = util::mul(
            vec![SymbolicExpr::Exact(coefficient), previous],
            self.budget,
            self.cancel,
        )?;
        util::add(vec![first, second], self.budget, self.cancel)
    }

    fn try_substitution(
        &mut self,
        expr: &SymbolicExpr,
        variable: &Symbol,
        depth: usize,
    ) -> Result<Option<SymbolicExpr>, SymbolicError> {
        let mut candidates = Vec::new();
        collect_candidates(expr, variable, &mut candidates);
        candidates.sort_by(|a, b| a.node_count().cmp(&b.node_count()).then_with(|| a.cmp(b)));
        candidates.dedup();
        // Prefer non-trivial composite arguments first; plain powers of the
        // integration variable are handled by the table.
        for candidate in candidates {
            checkpoint(self.cancel)?;
            if candidate == *expr || candidate == SymbolicExpr::Symbol(variable.clone()) {
                continue;
            }
            if !candidate.contains_symbol(variable) {
                continue;
            }
            let du = self.diff_once(&candidate, variable)?;
            if du.is_zero() {
                continue;
            }
            let remaining = match divide_by_factor(expr, &du, self.budget, self.cancel)? {
                Some(remaining) => remaining,
                None if expr.node_count() > 60 => continue,
                None => {
                    // Cancel the polynomial part on its own; a transcendental
                    // factor would keep the whole quotient unreduced.
                    let factors = match expr {
                        SymbolicExpr::Mul(factors) => factors.as_slice(),
                        single => std::slice::from_ref(single),
                    };
                    let (algebraic, rest): (Vec<_>, Vec<_>) =
                        factors.iter().cloned().partition(is_algebraic);
                    let algebraic = util::mul(algebraic, self.budget, self.cancel)?;
                    let ratio = util::div(algebraic, du, self.budget, self.cancel)?;
                    let ratio = util::tidy(&ratio, self.budget, self.cancel)?;
                    let rest = util::mul(rest, self.budget, self.cancel)?;
                    let ratio = util::mul(vec![ratio, rest], self.budget, self.cancel)?;
                    util::tidy(&ratio, self.budget, self.cancel)?
                }
            };
            let temp = Symbol::new(format!("__mc_u{depth}"));
            let replaced = util::replace_subexpr(
                &remaining,
                &candidate,
                &SymbolicExpr::Symbol(temp.clone()),
                self.budget,
                self.cancel,
            )?;
            if replaced.contains_symbol(variable) || !replaced.contains_symbol(&temp) {
                // If the candidate does not occur in the remaining ratio the
                // substitution is not valid.
                continue;
            }
            let integrated = match self.integrate(&replaced, &temp, depth + 1) {
                Ok(value) => value,
                Err(SymbolicError::Unsupported { .. } | SymbolicError::Overflow { .. }) => {
                    continue;
                }
                Err(error) => return Err(error),
            };
            let substituted =
                util::substitute_var(&integrated, &temp, &candidate, self.budget, self.cancel)?;
            return Ok(Some(substituted));
        }
        Ok(None)
    }

    fn try_parts(
        &mut self,
        expr: &SymbolicExpr,
        variable: &Symbol,
        depth: usize,
    ) -> Result<Option<SymbolicExpr>, SymbolicError> {
        let SymbolicExpr::Mul(factors) = expr else {
            return Ok(None);
        };
        if factors.len() < 2 {
            return Ok(None);
        }
        let mut categories: Vec<(u8, usize)> = factors
            .iter()
            .enumerate()
            .map(|(index, factor)| (factor_priority(factor), index))
            .collect();
        categories.sort();
        let min_category = categories
            .first()
            .map(|(category, _)| *category)
            .unwrap_or(9);
        if min_category >= 2 {
            // Products of exponentials/trigonometric functions either need a
            // cyclic solve or are handled by the special product table.
            return Ok(None);
        }
        let u_indices: Vec<usize> = categories
            .iter()
            .filter(|(category, _)| *category == min_category)
            .map(|(_, index)| *index)
            .collect();
        let u_factors: Vec<SymbolicExpr> = u_indices
            .iter()
            .map(|index| factors[*index].clone())
            .collect();
        let dv_factors: Vec<SymbolicExpr> = factors
            .iter()
            .enumerate()
            .filter(|(index, _)| !u_indices.contains(index))
            .map(|(_, factor)| factor.clone())
            .collect();
        if dv_factors.is_empty() {
            return Ok(None);
        }
        let u = util::mul(u_factors, self.budget, self.cancel)?;
        let dv = util::mul(dv_factors, self.budget, self.cancel)?;
        // Integrate dv without allowing another integration-by-parts cycle.
        let v = match self.integrate_table_or_rational(&dv, variable, depth + 1) {
            Ok(value) => value,
            Err(SymbolicError::Unsupported { .. }) => return Ok(None),
            Err(error) => return Err(error),
        };
        let du = self.diff_once(&u, variable)?;
        if du.is_zero() {
            return Ok(None);
        }
        // For a polynomial u, require the derivative to reduce the degree, and
        // block cyclic cases where the residual integrand repeats the input.
        let residual = util::mul(vec![v.clone(), du], self.budget, self.cancel)?;
        if residual == *expr {
            return Ok(None);
        }
        let residual_integral = match self.integrate(&residual, variable, depth + 1) {
            Ok(value) => value,
            Err(SymbolicError::Unsupported { .. }) => return Ok(None),
            Err(error) => return Err(error),
        };
        let product = util::mul(vec![u, v], self.budget, self.cancel)?;
        let result = util::sub(product, residual_integral, self.budget, self.cancel)?;
        Ok(Some(result))
    }

    fn integrate_table_or_rational(
        &mut self,
        expr: &SymbolicExpr,
        variable: &Symbol,
        depth: usize,
    ) -> Result<SymbolicExpr, SymbolicError> {
        if let Some(result) = self.try_table(expr, variable)? {
            return self.norm(&result);
        }
        if let Some(result) = self.try_special_product(expr, variable)? {
            return self.norm(&result);
        }
        if let Some((coefficient, rest)) = self.split_constant_factor(expr, variable)? {
            let integrated = self.integrate_table_or_rational(&rest, variable, depth + 1)?;
            return util::mul(vec![coefficient, integrated], self.budget, self.cancel);
        }
        if let Some(result) = self.try_linear_radical(expr, variable, depth)? {
            return self.norm(&result);
        }
        if let Some(result) = self.try_rational(expr, variable)? {
            return self.norm(&result);
        }
        Err(SymbolicError::Unsupported {
            operation: "integrate",
            reason: "integration-by-parts auxiliary integral is not elementary in this subset"
                .into(),
        })
    }
}

/// Numbers and symbols joined by sums, products and exact powers.
fn is_algebraic(expr: &SymbolicExpr) -> bool {
    match expr {
        SymbolicExpr::Exact(_) | SymbolicExpr::Symbol(_) => true,
        SymbolicExpr::Add(children) | SymbolicExpr::Mul(children) => {
            children.iter().all(is_algebraic)
        }
        SymbolicExpr::Pow { base, exponent } => {
            is_algebraic(base) && matches!(exponent.as_ref(), SymbolicExpr::Exact(_))
        }
        _ => false,
    }
}

fn exact_times(
    a: ExactRational,
    b: ExactRational,
    budget: &SymbolicBudget,
) -> Result<ExactRational, SymbolicError> {
    a.mul(b, budget)
}

fn collect_candidates(expr: &SymbolicExpr, variable: &Symbol, output: &mut Vec<SymbolicExpr>) {
    if !expr.contains_symbol(variable) {
        return;
    }
    match expr {
        SymbolicExpr::Add(children) | SymbolicExpr::Mul(children) => {
            if matches!(expr, SymbolicExpr::Add(_)) {
                output.push(expr.clone());
            }
            for child in children {
                collect_candidates(child, variable, output);
            }
        }
        SymbolicExpr::Pow { base, exponent } => {
            output.push(expr.clone());
            collect_candidates(base, variable, output);
            collect_candidates(exponent, variable, output);
        }
        SymbolicExpr::Call { args, .. } => {
            output.push(expr.clone());
            for arg in args {
                collect_candidates(arg, variable, output);
            }
        }
        SymbolicExpr::Quantity { magnitude, .. } => {
            output.push(expr.clone());
            collect_candidates(magnitude, variable, output);
        }
        SymbolicExpr::Exact(_)
        | SymbolicExpr::Approx(_)
        | SymbolicExpr::Symbol(_)
        | SymbolicExpr::Constant(_) => {}
    }
}

fn divide_by_factor(
    expr: &SymbolicExpr,
    divisor: &SymbolicExpr,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
) -> Result<Option<SymbolicExpr>, SymbolicError> {
    fn extract_parts(expr: &SymbolicExpr) -> (Vec<SymbolicExpr>, Vec<SymbolicExpr>) {
        let mut numeric = Vec::new();
        let mut rest = Vec::new();
        match expr {
            SymbolicExpr::Mul(factors) => {
                for factor in factors {
                    match factor {
                        SymbolicExpr::Exact(_) | SymbolicExpr::Approx(_) => {
                            numeric.push(factor.clone());
                        }
                        _ => rest.push(factor.clone()),
                    }
                }
            }
            SymbolicExpr::Exact(_) | SymbolicExpr::Approx(_) => numeric.push(expr.clone()),
            _ => rest.push(expr.clone()),
        }
        (numeric, rest)
    }

    let (divisor_numeric, mut divisor_rest) = extract_parts(divisor);
    if divisor_rest.is_empty() {
        return Ok(None);
    }
    let (numeric, mut rest) = extract_parts(expr);
    for wanted in divisor_rest.drain(..) {
        let Some(position) = rest.iter().position(|factor| *factor == wanted) else {
            return Ok(None);
        };
        rest.remove(position);
    }
    let ratio_numeric = if divisor_numeric.is_empty() {
        util::one()
    } else {
        let divisor_coeff = util::mul(divisor_numeric, budget, cancel)?;
        if numeric.is_empty() {
            util::div(util::one(), divisor_coeff, budget, cancel)?
        } else {
            let numerator_coeff = util::mul(numeric, budget, cancel)?;
            util::div(numerator_coeff, divisor_coeff, budget, cancel)?
        }
    };
    rest.push(ratio_numeric);
    let remaining = util::mul(rest, budget, cancel)?;
    Ok(Some(remaining))
}

fn factor_priority(factor: &SymbolicExpr) -> u8 {
    match factor {
        SymbolicExpr::Call { function, .. } => match function {
            SymbolicFunction::Builtin(builtin) => match builtin {
                BuiltinFunction::Ln
                | BuiltinFunction::Log10
                | BuiltinFunction::Log2
                | BuiltinFunction::Asin
                | BuiltinFunction::Acos
                | BuiltinFunction::Atan
                | BuiltinFunction::Asinh
                | BuiltinFunction::Acosh
                | BuiltinFunction::Atanh => 0,
                BuiltinFunction::Sin
                | BuiltinFunction::Cos
                | BuiltinFunction::Tan
                | BuiltinFunction::Cot
                | BuiltinFunction::Sec
                | BuiltinFunction::Csc
                | BuiltinFunction::Sinh
                | BuiltinFunction::Cosh
                | BuiltinFunction::Tanh => 2,
                BuiltinFunction::Exp => 3,
                _ => 2,
            },
            SymbolicFunction::Named(_) => 1,
        },
        SymbolicExpr::Symbol(_) => 1,
        SymbolicExpr::Pow { base, .. } => match base.as_ref() {
            SymbolicExpr::Symbol(_) => 1,
            _ => factor_priority(base),
        },
        SymbolicExpr::Add(_) | SymbolicExpr::Mul(_) => 1,
        _ => 1,
    }
}

/// Reason given for an integral that has no value.
pub const DIVERGENT_INTEGRAL: &str = "the integral has no value";

pub(crate) use definite::principal_value;

/// Integrate `expr` with respect to `variable`, optionally between bounds.
pub(crate) fn integrate_expression(
    expr: &SymbolicExpr,
    variable: &Symbol,
    lower: Option<&SymbolicExpr>,
    upper: Option<&SymbolicExpr>,
    (assumptions, budget): (&AssumptionSet, &SymbolicBudget),
    cancel: &dyn CancelFlag,
) -> Result<CalculusResult, SymbolicError> {
    integrate_checked(expr, variable, lower, upper, (assumptions, budget), cancel).map_err(
        |error| match error {
            // Trial rewrites can outgrow exact integers without the integral
            // itself being too large; report that as "not found".
            SymbolicError::Overflow { .. } => SymbolicError::Unsupported {
                operation: "integrate",
                reason: "coefficients grew beyond exact arithmetic".into(),
            },
            other => other,
        },
    )
}

fn integrate_checked(
    expr: &SymbolicExpr,
    variable: &Symbol,
    lower: Option<&SymbolicExpr>,
    upper: Option<&SymbolicExpr>,
    (assumptions, budget): (&AssumptionSet, &SymbolicBudget),
    cancel: &dyn CancelFlag,
) -> Result<CalculusResult, SymbolicError> {
    let normalized = normalize_budgeted_cancel_ref(expr, budget, cancel)?;
    match (lower, upper) {
        (None, None) => {
            let mut ctx = IntCtx::new(budget, cancel);
            let integrated = ctx.integrate(&normalized, variable, 1)?;
            ctx.check_antiderivative(&integrated, &normalized, variable)?;
            Ok(CalculusResult {
                expr: integrated,
                conditions: ctx.conditions.into_iter().collect(),
            })
        }
        (Some(lower), Some(upper)) => {
            if !util::is_free_of(lower, variable) || !util::is_free_of(upper, variable) {
                return Err(SymbolicError::InvalidInput {
                    message: "integration bounds must not contain the integration variable".into(),
                });
            }
            if lower == upper {
                return Ok(CalculusResult {
                    expr: util::zero(),
                    conditions: Vec::new(),
                });
            }
            definite::definite_integral(
                &normalized,
                variable,
                lower,
                upper,
                (assumptions, budget),
                cancel,
            )
        }
        _ => Err(SymbolicError::InvalidInput {
            message: "both lower and upper integration bounds are required".into(),
        }),
    }
}

fn not_found() -> SymbolicError {
    SymbolicError::Unsupported {
        operation: "integrate",
        reason: "no elementary antiderivative found in the supported subset".into(),
    }
}

/// Replace products and powers of sines and cosines with linear arguments in
/// `variable` by a sum of single ones, when there are any.
pub(crate) fn linearize_trigonometric(
    expr: &SymbolicExpr,
    variable: &Symbol,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
) -> Result<Option<SymbolicExpr>, SymbolicError> {
    IntCtx::new(budget, cancel).trig_product_to_sum(expr, variable)
}
