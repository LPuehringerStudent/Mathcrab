//! Taylor and Laurent series expansion around a finite point.

use std::collections::BTreeMap;

use crate::assume::AssumptionSet;
use crate::canonical::normalize_budgeted_cancel_ref;
use crate::command::SeriesResult;
use crate::error::{CancelFlag, DomainError, LimitKind, SymbolicBudget, SymbolicError, checkpoint};
use crate::exact::ExactRational;
use crate::expr::{BuiltinFunction, Constant, Symbol, SymbolicExpr, SymbolicFunction};
use crate::limits::may_vanish_by_oscillation;
use crate::sampling;
use crate::util;

/// Extra working degrees granted to recover terms lost to cancellation.
const MAX_EXTRA_DEGREE: i32 = 24;

/// How the expansion variable `t` approaches zero.
#[derive(Debug, Clone)]
pub(crate) enum Expansion {
    /// From both sides: only true Laurent series qualify.
    TwoSided,
    /// Through positive values, so `sqrt(t^2) = t` and `ln(t)` may be carried
    /// along as the slowly varying coefficient `log`.
    Right {
        /// Expression standing for `ln(t)`.
        log: SymbolicExpr,
    },
}

impl Expansion {
    const fn is_one_sided(&self) -> bool {
        matches!(self, Self::Right { .. })
    }
}

fn oscillating_divisor() -> SymbolicError {
    SymbolicError::Unsupported {
        operation: "limit",
        reason: "an oscillating term passes through zero in a denominator".into(),
    }
}

/// Internal Laurent series representation truncated at `max_degree` and
/// bounded below by `-budget.max_series_order`.
#[derive(Debug, Clone)]
pub(crate) struct LaurentSeries {
    /// Coefficients keyed by maybe-negative integer exponent.
    pub(crate) coeffs: BTreeMap<i32, SymbolicExpr>,
    /// Largest exponent whose coefficient is known (inclusive).
    pub(crate) max_degree: i32,
    /// Largest permitted negative exponent magnitude.
    min_allowed: i32,
}

impl LaurentSeries {
    fn zero(max_degree: i32, min_allowed: i32) -> Self {
        Self {
            coeffs: BTreeMap::new(),
            max_degree,
            min_allowed,
        }
    }

    fn constant(expr: SymbolicExpr, max_degree: i32, min_allowed: i32) -> Self {
        let mut coeffs = BTreeMap::new();
        if max_degree >= 0 && !expr.is_zero() {
            coeffs.insert(0, expr);
        }
        Self {
            coeffs,
            max_degree,
            min_allowed,
        }
    }

    fn is_zero(&self) -> bool {
        self.coeffs.is_empty()
    }

    fn is_constant(&self) -> bool {
        self.coeffs.keys().all(|exponent| *exponent == 0)
    }

    fn leading(&self) -> Option<(i32, &SymbolicExpr)> {
        self.coeffs.iter().next().map(|(exp, coeff)| (*exp, coeff))
    }

    /// Smallest exponent that can carry a nonzero coefficient.
    fn valuation(&self) -> i32 {
        self.leading()
            .map_or(self.max_degree.saturating_add(1), |(exp, _)| exp)
    }

    /// Drop leading coefficients that only simplification reveals to be zero,
    /// such as `sqrt(2)^2 - 2`.
    pub(crate) fn trimmed(
        &self,
        budget: &SymbolicBudget,
        cancel: &dyn CancelFlag,
    ) -> Result<Self, SymbolicError> {
        let mut result = self.clone();
        while let Some((exp, coeff)) = result.leading() {
            if !matches!(coeff, SymbolicExpr::Add(_)) {
                break;
            }
            let reduced = util::tidy(coeff, budget, cancel)?;
            if reduced.is_zero() {
                result.coeffs.remove(&exp);
            } else {
                result.coeffs.insert(exp, reduced);
                break;
            }
        }
        Ok(result)
    }

    fn insert(
        &mut self,
        exponent: i32,
        coefficient: SymbolicExpr,
        budget: &SymbolicBudget,
        cancel: &dyn CancelFlag,
    ) -> Result<(), SymbolicError> {
        if coefficient.is_zero() {
            return Ok(());
        }
        if exponent > self.max_degree {
            return Ok(());
        }
        if exponent < self.min_allowed {
            return Err(SymbolicError::limit(
                LimitKind::SeriesOrder,
                exponent.unsigned_abs() as usize,
                self.min_allowed.unsigned_abs() as usize,
            ));
        }
        if let Some(existing) = self.coeffs.get(&exponent).cloned() {
            let sum = util::add(vec![existing, coefficient], budget, cancel)?;
            if sum.is_zero() {
                self.coeffs.remove(&exponent);
            } else {
                self.coeffs.insert(exponent, sum);
            }
        } else {
            if self.coeffs.len() >= budget.max_terms {
                return Err(SymbolicError::limit(
                    LimitKind::Terms,
                    self.coeffs.len() + 1,
                    budget.max_terms,
                ));
            }
            self.coeffs.insert(exponent, coefficient);
        }
        Ok(())
    }

    fn add(
        &self,
        rhs: &Self,
        budget: &SymbolicBudget,
        cancel: &dyn CancelFlag,
    ) -> Result<Self, SymbolicError> {
        let mut result = Self::zero(self.max_degree.min(rhs.max_degree), self.min_allowed);
        for (exp, coeff) in &self.coeffs {
            result.insert(*exp, coeff.clone(), budget, cancel)?;
        }
        for (exp, coeff) in &rhs.coeffs {
            result.insert(*exp, coeff.clone(), budget, cancel)?;
        }
        Ok(result)
    }

    fn neg(&self, budget: &SymbolicBudget, cancel: &dyn CancelFlag) -> Result<Self, SymbolicError> {
        let mut result = Self::zero(self.max_degree, self.min_allowed);
        for (exp, coeff) in &self.coeffs {
            let negative = util::neg(coeff.clone(), budget, cancel)?;
            result.insert(*exp, negative, budget, cancel)?;
        }
        Ok(result)
    }

    fn sub(
        &self,
        rhs: &Self,
        budget: &SymbolicBudget,
        cancel: &dyn CancelFlag,
    ) -> Result<Self, SymbolicError> {
        let negative = rhs.neg(budget, cancel)?;
        self.add(&negative, budget, cancel)
    }

    fn scalar_mul(
        &self,
        scalar: &SymbolicExpr,
        budget: &SymbolicBudget,
        cancel: &dyn CancelFlag,
    ) -> Result<Self, SymbolicError> {
        if scalar.is_zero() {
            return Ok(Self::zero(self.max_degree, self.min_allowed));
        }
        let mut result = Self::zero(self.max_degree, self.min_allowed);
        for (exp, coeff) in &self.coeffs {
            checkpoint(cancel)?;
            let product = util::mul(vec![scalar.clone(), coeff.clone()], budget, cancel)?;
            result.insert(*exp, product, budget, cancel)?;
        }
        Ok(result)
    }

    fn mul(
        &self,
        rhs: &Self,
        budget: &SymbolicBudget,
        cancel: &dyn CancelFlag,
    ) -> Result<Self, SymbolicError> {
        // `(a + O(t^(p+1))) * (b + O(t^(q+1)))` is known up to
        // `min(p + val b, q + val a)`.
        let max_degree = self
            .max_degree
            .saturating_add(rhs.valuation())
            .min(rhs.max_degree.saturating_add(self.valuation()))
            .min(self.max_degree.max(rhs.max_degree));
        let mut result = Self::zero(max_degree, self.min_allowed);
        if self.is_zero() || rhs.is_zero() {
            return Ok(result);
        }
        let mut products: BTreeMap<i32, Vec<SymbolicExpr>> = BTreeMap::new();
        for (left_exp, left_coeff) in &self.coeffs {
            checkpoint(cancel)?;
            for (right_exp, right_coeff) in &rhs.coeffs {
                let exponent = left_exp.saturating_add(*right_exp);
                if exponent > max_degree {
                    continue;
                }
                if exponent < self.min_allowed {
                    return Err(SymbolicError::limit(
                        LimitKind::SeriesOrder,
                        exponent.unsigned_abs() as usize,
                        self.min_allowed.unsigned_abs() as usize,
                    ));
                }
                let product = util::mul(
                    vec![left_coeff.clone(), right_coeff.clone()],
                    budget,
                    cancel,
                )?;
                if !product.is_zero() {
                    products.entry(exponent).or_default().push(product);
                }
            }
        }
        for (exponent, terms) in products {
            let sum = util::add(terms, budget, cancel)?;
            result.insert(exponent, sum, budget, cancel)?;
        }
        Ok(result)
    }

    /// `self/c0 - 1` for a series with leading term `c0*t^0`. The constant is
    /// dropped outright, as `c0/c0` stays unevaluated for a symbolic `c0`.
    fn relative_tail(
        &self,
        inverse_leading: &SymbolicExpr,
        budget: &SymbolicBudget,
        cancel: &dyn CancelFlag,
    ) -> Result<Self, SymbolicError> {
        let mut tail = self.clone();
        tail.coeffs.remove(&0);
        tail.scalar_mul(inverse_leading, budget, cancel)
    }

    fn shift_exp(
        &self,
        delta: i32,
        budget: &SymbolicBudget,
        cancel: &dyn CancelFlag,
    ) -> Result<Self, SymbolicError> {
        let max_degree = self.max_degree.saturating_add(delta);
        let mut result = Self::zero(max_degree, self.min_allowed);
        for (exp, coeff) in &self.coeffs {
            let new_exp = exp.saturating_add(delta);
            result.insert(new_exp, coeff.clone(), budget, cancel)?;
        }
        Ok(result)
    }

    fn inverse(
        &self,
        budget: &SymbolicBudget,
        cancel: &dyn CancelFlag,
    ) -> Result<Self, SymbolicError> {
        let base = self.trimmed(budget, cancel)?;
        let Some((leading_exp, leading_coeff)) = base.leading() else {
            return Err(SymbolicError::Domain(DomainError::DivisionByZero));
        };
        if may_vanish_by_oscillation(leading_coeff) {
            return Err(oscillating_divisor());
        }
        let leading_coeff = leading_coeff.clone();
        if base.is_constant() {
            let inverse_leading = util::div(util::one(), leading_coeff, budget, cancel)?;
            return Ok(Self::constant(
                inverse_leading,
                self.max_degree,
                self.min_allowed,
            ));
        }
        // Normalize base = t^e * c0 * (1 + u), with u having valuation >= 1.
        let normalized = base.shift_exp(-leading_exp, budget, cancel)?;
        let inverse_leading = util::div(util::one(), leading_coeff.clone(), budget, cancel)?;
        let u = normalized.relative_tail(&inverse_leading, budget, cancel)?;
        if u.is_zero() {
            return Self::constant(inverse_leading, normalized.max_degree, self.min_allowed)
                .shift_exp(-leading_exp, budget, cancel);
        }
        // (1 + u)^-1 = sum_{k=0}^{max_degree} (-1)^k u^k.
        let mut result = Self::constant(util::one(), normalized.max_degree, self.min_allowed);
        let mut power = Self::constant(util::one(), normalized.max_degree, self.min_allowed);
        let negative_u = u.neg(budget, cancel)?;
        let max_terms = budget
            .max_series_order
            .saturating_add(self.min_allowed.unsigned_abs())
            .min(256) as i32;
        for k in 1..=max_terms {
            checkpoint(cancel)?;
            power = power.mul(&negative_u, budget, cancel)?;
            if power.is_zero() {
                break;
            }
            let _ = k;
            result = result.add(&power, budget, cancel)?;
        }
        let scaled = result.scalar_mul(&inverse_leading, budget, cancel)?;
        scaled.shift_exp(-leading_exp, budget, cancel)
    }

    fn pow_integer(
        &self,
        exponent: i128,
        budget: &SymbolicBudget,
        cancel: &dyn CancelFlag,
    ) -> Result<Self, SymbolicError> {
        if exponent == 0 {
            return Ok(Self::constant(
                util::one(),
                self.max_degree,
                self.min_allowed,
            ));
        }
        let negative = exponent < 0;
        let base = if negative {
            self.inverse(budget, cancel)?
        } else {
            self.clone()
        };
        let mut magnitude = exponent.unsigned_abs();
        let mut result = Self::constant(util::one(), self.max_degree, self.min_allowed);
        let mut factor = base;
        while magnitude > 0 {
            checkpoint(cancel)?;
            if magnitude & 1 == 1 {
                result = result.mul(&factor, budget, cancel)?;
            }
            magnitude >>= 1;
            if magnitude > 0 {
                factor = factor.mul(&factor, budget, cancel)?;
            }
        }
        Ok(result)
    }

    fn pow_constant(
        &self,
        exponent: &SymbolicExpr,
        mode: &Expansion,
        budget: &SymbolicBudget,
        cancel: &dyn CancelFlag,
    ) -> Result<Self, SymbolicError> {
        if let SymbolicExpr::Exact(value) = exponent
            && value.is_integer()
        {
            let Some(integer) = value.as_integer() else {
                return Err(SymbolicError::Overflow {
                    what: "series exponent",
                });
            };
            return self.pow_integer(integer, budget, cancel);
        }
        let base = self.trimmed(budget, cancel)?;
        let Some((leading_exp, leading_coeff)) = base.leading() else {
            if let SymbolicExpr::Exact(value) = exponent
                && value.is_positive()
            {
                return Ok(Self::zero(self.max_degree, self.min_allowed));
            }
            return Err(SymbolicError::Unsupported {
                operation: "series",
                reason: "series of zero raised to a non-positive or symbolic exponent".into(),
            });
        };
        if may_vanish_by_oscillation(leading_coeff) {
            return Err(oscillating_divisor());
        }
        let leading_coeff = leading_coeff.clone();
        if leading_exp != 0 {
            // For t > 0, (t^e u)^p = t^(e p) u^p, still Laurent when e p is an
            // integer.
            let shifted = match exponent {
                SymbolicExpr::Exact(power) if mode.is_one_sided() => power
                    .mul(
                        ExactRational::integer_with_budget(i128::from(leading_exp), budget)?,
                        budget,
                    )?
                    .as_integer()
                    .and_then(|value| i32::try_from(value).ok()),
                _ => None,
            };
            let Some(delta) = shifted else {
                return Err(SymbolicError::Unsupported {
                    operation: "series",
                    reason: "series with a fractional or Puiseux leading exponent".into(),
                });
            };
            return base
                .shift_exp(-leading_exp, budget, cancel)?
                .pow_constant(exponent, mode, budget, cancel)?
                .shift_exp(delta, budget, cancel);
        }
        if base.is_constant() {
            return Ok(Self::constant(
                scalar_power(&leading_coeff, exponent, budget, cancel)?,
                self.max_degree,
                self.min_allowed,
            ));
        }
        let inverse_leading = util::div(util::one(), leading_coeff.clone(), budget, cancel)?;
        let u = base.relative_tail(&inverse_leading, budget, cancel)?;
        let scalar = scalar_power(&leading_coeff, exponent, budget, cancel)?;
        if u.is_zero() {
            return Ok(Self::constant(scalar, self.max_degree, self.min_allowed));
        }
        // Generalized binomial: (1 + u)^p.
        let mut result = Self::constant(util::one(), self.max_degree, self.min_allowed);
        let mut binomial = util::one();
        let mut power = Self::constant(util::one(), self.max_degree, self.min_allowed);
        let max_terms = budget.max_series_order.min(128) as i32;
        for k in 1..=max_terms {
            checkpoint(cancel)?;
            power = power.mul(&u, budget, cancel)?;
            if power.is_zero() {
                break;
            }
            let k_minus_one = util::integer(i128::from(k - 1), budget)?;
            let numerator = util::sub(exponent.clone(), k_minus_one, budget, cancel)?;
            let denominator = util::integer(i128::from(k), budget)?;
            binomial = util::mul(vec![binomial, numerator], budget, cancel)?;
            binomial = util::div(binomial, denominator, budget, cancel)?;
            let term = power.scalar_mul(&binomial, budget, cancel)?;
            result = result.add(&term, budget, cancel)?;
        }
        result.scalar_mul(&scalar, budget, cancel)
    }

    fn exp(&self, budget: &SymbolicBudget, cancel: &dyn CancelFlag) -> Result<Self, SymbolicError> {
        if let Some((exp, _)) = self.leading()
            && exp < 0
        {
            return Err(SymbolicError::Unsupported {
                operation: "series",
                reason: "essential singularity: exponential of a pole has no finite Laurent series"
                    .into(),
            });
        }
        let c0 = self.coeffs.get(&0).cloned().unwrap_or_else(util::zero);
        let rest = self.sub(
            &Self::constant(c0.clone(), self.max_degree, self.min_allowed),
            budget,
            cancel,
        )?;
        let scale = util::builtin(BuiltinFunction::Exp, vec![c0], budget, cancel)?;
        if rest.is_zero() {
            return Ok(Self::constant(scale, self.max_degree, self.min_allowed));
        }
        let mut result = Self::constant(util::one(), self.max_degree, self.min_allowed);
        let mut term = Self::constant(util::one(), self.max_degree, self.min_allowed);
        let max_terms = budget.max_series_order.min(128) as i32;
        for k in 1..=max_terms {
            checkpoint(cancel)?;
            term = term.mul(&rest, budget, cancel)?;
            let denominator = util::integer(i128::from(k), budget)?;
            term = term.scalar_mul(
                &util::div(util::one(), denominator, budget, cancel)?,
                budget,
                cancel,
            )?;
            if term.is_zero() {
                break;
            }
            result = result.add(&term, budget, cancel)?;
        }
        result.scalar_mul(&scale, budget, cancel)
    }

    fn ln(
        &self,
        mode: &Expansion,
        budget: &SymbolicBudget,
        cancel: &dyn CancelFlag,
    ) -> Result<Self, SymbolicError> {
        let base = self.trimmed(budget, cancel)?;
        let Some((exp, coeff)) = base.leading() else {
            return Err(SymbolicError::Domain(DomainError::DivisionByZero));
        };
        if may_vanish_by_oscillation(coeff) {
            return Err(oscillating_divisor());
        }
        if exp != 0 {
            let Expansion::Right { log } = mode else {
                return Err(SymbolicError::Unsupported {
                    operation: "series",
                    reason: "logarithm of a vanishing or polar series is not Laurent".into(),
                });
            };
            if sampling::constant_real(coeff).is_some_and(|value| value < 0.0) {
                return Err(SymbolicError::Domain(DomainError::FunctionDomain {
                    function: BuiltinFunction::Ln,
                }));
            }
            // ln(t^e u) = e ln(t) + ln(u) for t > 0.
            let shift = util::mul(
                vec![util::integer(i128::from(exp), budget)?, log.clone()],
                budget,
                cancel,
            )?;
            let rest = base
                .shift_exp(-exp, budget, cancel)?
                .ln(mode, budget, cancel)?;
            let shift = Self::constant(shift, rest.max_degree, rest.min_allowed);
            return rest.add(&shift, budget, cancel);
        }
        let c0 = coeff.clone();
        let log_c0 = if matches!(c0, SymbolicExpr::Constant(Constant::E)) {
            util::one()
        } else {
            util::builtin(BuiltinFunction::Ln, vec![c0.clone()], budget, cancel)?
        };
        let mut result = Self::constant(log_c0, self.max_degree, self.min_allowed);
        if self.is_constant() {
            return Ok(result);
        }
        let inverse_leading = util::div(util::one(), c0, budget, cancel)?;
        let u = base.relative_tail(&inverse_leading, budget, cancel)?;
        if u.is_zero() {
            return Ok(result);
        }
        let mut power = Self::constant(util::one(), self.max_degree, self.min_allowed);
        let max_terms = budget.max_series_order.min(128) as i32;
        for k in 1..=max_terms {
            checkpoint(cancel)?;
            power = power.mul(&u, budget, cancel)?;
            if power.is_zero() {
                break;
            }
            let signed_power = if k % 2 == 1 {
                power.clone()
            } else {
                power.neg(budget, cancel)?
            };
            let coefficient = util::div(
                util::one(),
                util::integer(i128::from(k), budget)?,
                budget,
                cancel,
            )?;
            let term = signed_power.scalar_mul(&coefficient, budget, cancel)?;
            result = result.add(&term, budget, cancel)?;
        }
        Ok(result)
    }
}

fn scalar_power(
    base: &SymbolicExpr,
    exponent: &SymbolicExpr,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
) -> Result<SymbolicExpr, SymbolicError> {
    if let SymbolicExpr::Exact(value) = exponent {
        if *value == ExactRational::new(1, 2)? {
            return util::sqrt(base.clone(), budget, cancel);
        }
        if *value == ExactRational::new(1, 3)? {
            return util::builtin(BuiltinFunction::Cbrt, vec![base.clone()], budget, cancel);
        }
    }
    util::pow(base.clone(), exponent.clone(), budget, cancel)
}

struct SeriesCtx<'a> {
    temp: Symbol,
    max_degree: i32,
    min_allowed: i32,
    budget: &'a SymbolicBudget,
    cancel: &'a dyn CancelFlag,
    steps: usize,
    mode: &'a Expansion,
}

impl<'a> SeriesCtx<'a> {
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

    fn zero(&self) -> LaurentSeries {
        LaurentSeries::zero(self.max_degree, self.min_allowed)
    }

    fn constant(&self, expr: SymbolicExpr) -> LaurentSeries {
        LaurentSeries::constant(expr, self.max_degree, self.min_allowed)
    }

    fn t_series(&self) -> LaurentSeries {
        let mut series = self.zero();
        if self.max_degree >= 1 {
            series.coeffs.insert(1, util::one());
        }
        series
    }

    fn clean_constant_call(
        &self,
        builtin: BuiltinFunction,
        arg: SymbolicExpr,
    ) -> Result<SymbolicExpr, SymbolicError> {
        let call = util::builtin(builtin, vec![arg], self.budget, self.cancel)?;
        let simplified = crate::rewrite::simplify_expression(
            &call,
            &AssumptionSet::default(),
            self.budget,
            false,
            false,
            self.cancel,
        )?;
        Ok(simplified.expr)
    }

    fn node(&mut self, expr: &SymbolicExpr, depth: usize) -> Result<LaurentSeries, SymbolicError> {
        if depth > self.budget.max_depth.min(128) {
            return Err(SymbolicError::LimitExceeded {
                kind: LimitKind::Depth,
                observed: depth as u64,
                allowed: self.budget.max_depth.min(128) as u64,
            });
        }
        self.step()?;
        if !expr.contains_symbol(&self.temp) {
            return Ok(self.constant(expr.clone()));
        }
        if expr == &SymbolicExpr::Symbol(self.temp.clone()) {
            return Ok(self.t_series());
        }
        match expr {
            SymbolicExpr::Exact(_)
            | SymbolicExpr::Approx(_)
            | SymbolicExpr::Symbol(_)
            | SymbolicExpr::Constant(_) => Ok(self.constant(expr.clone())),
            SymbolicExpr::Quantity { .. } => Err(SymbolicError::Unsupported {
                operation: "series",
                reason: "series of a variable-dependent quantity is not supported".into(),
            }),
            SymbolicExpr::Add(terms) => {
                let mut result = self.zero();
                for term in terms {
                    let series = self.node(term, depth + 1)?;
                    result = result.add(&series, self.budget, self.cancel)?;
                }
                Ok(result)
            }
            SymbolicExpr::Mul(factors) => {
                let mut result = self.constant(util::one());
                for factor in factors {
                    let series = self.node(factor, depth + 1)?;
                    result = result.mul(&series, self.budget, self.cancel)?;
                }
                Ok(result)
            }
            SymbolicExpr::Pow { base, exponent } => {
                let base_series = self.node(base, depth + 1)?;
                if !exponent.contains_symbol(&self.temp) {
                    return base_series.pow_constant(exponent, self.mode, self.budget, self.cancel);
                }
                // f(t)^g(t) = exp(g * ln f) when f has a nonzero value.
                let exponent_series = self.node(exponent, depth + 1)?;
                let log_series = base_series.ln(self.mode, self.budget, self.cancel)?;
                let product = exponent_series.mul(&log_series, self.budget, self.cancel)?;
                product.exp(self.budget, self.cancel)
            }
            SymbolicExpr::Call { function, args } => {
                let builtin = match function {
                    SymbolicFunction::Builtin(builtin) => builtin,
                    SymbolicFunction::Named(name) => {
                        return self.named_series(name.as_str(), args, depth);
                    }
                };
                if *builtin == BuiltinFunction::Atan2 {
                    return Err(SymbolicError::Unsupported {
                        operation: "series",
                        reason: "series of atan2 is not supported".into(),
                    });
                }
                if args.len() != 1 {
                    return Err(SymbolicError::InvalidInput {
                        message: format!("builtin {builtin} expects one argument"),
                    });
                }
                let arg_series = self.node(&args[0], depth + 1)?;
                self.call_series(*builtin, arg_series)
            }
        }
    }

    /// Taylor expansion of a special function in its last argument.
    fn named_series(
        &mut self,
        name: &str,
        args: &[SymbolicExpr],
        depth: usize,
    ) -> Result<LaurentSeries, SymbolicError> {
        let unsupported = |reason: &str| SymbolicError::Unsupported {
            operation: "series",
            reason: format!("{name} {reason}"),
        };
        let (budget, cancel) = (self.budget, self.cancel);
        let Some((last, fixed)) = args.split_last() else {
            return Err(unsupported("has no argument"));
        };
        if fixed.iter().any(|arg| arg.contains_symbol(&self.temp)) {
            return Err(unsupported("can only be expanded in its last argument"));
        }
        let arg = self.node(last, depth + 1)?;
        if arg.leading().is_some_and(|(exponent, _)| exponent < 0) {
            return Err(unsupported("has no expansion at infinity here"));
        }
        let center = arg.coeffs.get(&0).cloned().unwrap_or_else(util::zero);
        let center = util::tidy(&center, budget, cancel)?;
        let rest = arg.sub(&self.constant(center.clone()), budget, cancel)?;
        let call = |arg: SymbolicExpr| {
            let args = fixed.iter().cloned().chain([arg]).collect();
            util::normalize(&SymbolicExpr::named_call(name, args)?, budget, cancel)
        };
        let value = call(center.clone())?;
        if rest.is_zero() {
            return Ok(self.constant(value));
        }
        let singular = || unsupported("is singular at the expansion point");
        let degree = self.max_degree.max(0);
        let limits = (budget, cancel);
        let mut coefficients = Vec::new();
        let explicit =
            center.is_zero() && crate::special::maclaurin(name, fixed, 0, limits)?.is_some();
        if explicit {
            for power in 0..=degree {
                let term = crate::special::maclaurin(name, fixed, power.into(), limits)?;
                coefficients.push(term.ok_or_else(singular)?);
            }
        } else {
            if util::infinity_symbol(&value).is_some()
                || value.symbols().is_empty() && crate::sampling::constant_value(&value).is_none()
            {
                return Err(singular());
            }
            let slot = Symbol::new(format!("{}u", self.temp));
            let slot_expr = SymbolicExpr::Symbol(slot.clone());
            let whole = call(slot_expr.clone())?;
            let mut derivative =
                crate::calculus::differentiate_expression(&whole, &slot, 1, budget, cancel)?.expr;
            coefficients.push(value);
            if crate::special::mentions_named_call(&derivative) {
                let mut factorial = util::one();
                for power in 1..=degree {
                    self.step()?;
                    let at = util::substitute_var(&derivative, &slot, &center, budget, cancel);
                    let at = at.map_err(|_| singular())?;
                    if at.symbols().is_empty() && crate::sampling::constant_value(&at).is_none() {
                        return Err(singular());
                    }
                    let index = util::integer(power.into(), budget)?;
                    factorial = util::mul(vec![factorial, index], budget, cancel)?;
                    coefficients.push(util::div(at, factorial.clone(), budget, cancel)?);
                    if power < degree {
                        derivative = crate::calculus::differentiate_expression(
                            &derivative,
                            &slot,
                            1,
                            budget,
                            cancel,
                        )?
                        .expr;
                    }
                }
            } else {
                // Integrate the elementary expansion of the derivative.
                let mode = Expansion::TwoSided;
                let slope =
                    laurent_around(&derivative, &slot, &center, degree, &mode, budget, cancel)?;
                if slope.leading().is_some_and(|(exponent, _)| exponent < 0)
                    || slope.max_degree < degree - 1
                {
                    return Err(singular());
                }
                for power in 1..=degree {
                    let term = slope.coeffs.get(&(power - 1));
                    let term = term.cloned().unwrap_or_else(util::zero);
                    let index = util::integer(power.into(), budget)?;
                    coefficients.push(util::div(term, index, budget, cancel)?);
                }
            }
        }
        // Horner's scheme in the varying part of the argument.
        let mut result = self.zero();
        for coefficient in coefficients.into_iter().rev() {
            result = result.mul(&rest, budget, cancel)?.add(
                &self.constant(coefficient),
                budget,
                cancel,
            )?;
        }
        Ok(result)
    }

    fn call_series(
        &mut self,
        builtin: BuiltinFunction,
        arg: LaurentSeries,
    ) -> Result<LaurentSeries, SymbolicError> {
        if matches!(
            builtin,
            BuiltinFunction::Abs | BuiltinFunction::Sign | BuiltinFunction::Heaviside
        ) {
            let arg = arg.trimmed(self.budget, self.cancel)?;
            let sign = arg
                .leading()
                .filter(|(exp, _)| *exp == 0 || self.mode.is_one_sided())
                .and_then(|(_, coeff)| sampling::constant_real(coeff))
                .filter(|value| value.abs() > 1.0e-9);
            return match (sign, builtin) {
                (Some(value), BuiltinFunction::Abs) if value > 0.0 => Ok(arg),
                (Some(_), BuiltinFunction::Abs) => arg.neg(self.budget, self.cancel),
                (Some(value), BuiltinFunction::Heaviside) => {
                    Ok(self.constant(util::integer(i128::from(value > 0.0), self.budget)?))
                }
                (Some(value), _) => Ok(self.constant(util::integer(
                    if value > 0.0 { 1 } else { -1 },
                    self.budget,
                )?)),
                (None, _) => Err(SymbolicError::Unsupported {
                    operation: "series",
                    reason: format!("{builtin} is not analytic around the expansion point"),
                }),
            };
        }
        match builtin {
            BuiltinFunction::Exp => arg.exp(self.budget, self.cancel),
            BuiltinFunction::Ln => arg.ln(self.mode, self.budget, self.cancel),
            BuiltinFunction::Log10 => {
                let ln_series = arg.ln(self.mode, self.budget, self.cancel)?;
                let ln_ten = util::builtin(
                    BuiltinFunction::Ln,
                    vec![util::integer(10, self.budget)?],
                    self.budget,
                    self.cancel,
                )?;
                ln_series.scalar_mul(
                    &util::div(util::one(), ln_ten, self.budget, self.cancel)?,
                    self.budget,
                    self.cancel,
                )
            }
            BuiltinFunction::Log2 => {
                let ln_series = arg.ln(self.mode, self.budget, self.cancel)?;
                let ln_two = util::builtin(
                    BuiltinFunction::Ln,
                    vec![util::integer(2, self.budget)?],
                    self.budget,
                    self.cancel,
                )?;
                ln_series.scalar_mul(
                    &util::div(util::one(), ln_two, self.budget, self.cancel)?,
                    self.budget,
                    self.cancel,
                )
            }
            BuiltinFunction::Sqrt => {
                let exponent = util::rational(1, 2, self.budget)?;
                arg.pow_constant(&exponent, self.mode, self.budget, self.cancel)
            }
            BuiltinFunction::Cbrt => {
                let exponent = util::rational(1, 3, self.budget)?;
                arg.pow_constant(&exponent, self.mode, self.budget, self.cancel)
            }
            BuiltinFunction::Sin => self.trig_series(true, &arg),
            BuiltinFunction::Cos => self.trig_series(false, &arg),
            BuiltinFunction::Sinh => self.hyperbolic_series(true, &arg),
            BuiltinFunction::Cosh => self.hyperbolic_series(false, &arg),
            BuiltinFunction::Tan => {
                let sin = self.trig_series(true, &arg)?;
                let cos = self.trig_series(false, &arg)?;
                sin.mul(
                    &cos.inverse(self.budget, self.cancel)?,
                    self.budget,
                    self.cancel,
                )
            }
            BuiltinFunction::Cot => {
                let sin = self.trig_series(true, &arg)?;
                let cos = self.trig_series(false, &arg)?;
                cos.mul(
                    &sin.inverse(self.budget, self.cancel)?,
                    self.budget,
                    self.cancel,
                )
            }
            BuiltinFunction::Sec => {
                let cos = self.trig_series(false, &arg)?;
                cos.inverse(self.budget, self.cancel)
            }
            BuiltinFunction::Csc => {
                let sin = self.trig_series(true, &arg)?;
                sin.inverse(self.budget, self.cancel)
            }
            BuiltinFunction::Tanh => {
                let sinh = self.hyperbolic_series(true, &arg)?;
                let cosh = self.hyperbolic_series(false, &arg)?;
                sinh.mul(
                    &cosh.inverse(self.budget, self.cancel)?,
                    self.budget,
                    self.cancel,
                )
            }
            BuiltinFunction::Asin => self.asin_series(&arg),
            BuiltinFunction::Acos => {
                let asin = self.asin_series(&arg)?;
                let pi_half = util::div(
                    SymbolicExpr::Constant(Constant::Pi),
                    util::integer(2, self.budget)?,
                    self.budget,
                    self.cancel,
                )?;
                let constant = self.constant(pi_half);
                constant.sub(&asin, self.budget, self.cancel)
            }
            BuiltinFunction::Atan => self.atan_series(&arg),
            BuiltinFunction::Asinh => self.asinh_series(&arg),
            BuiltinFunction::Acosh => self.acosh_series(&arg),
            BuiltinFunction::Atanh => self.atanh_series(&arg),
            BuiltinFunction::Abs
            | BuiltinFunction::Sign
            | BuiltinFunction::Floor
            | BuiltinFunction::Ceil
            | BuiltinFunction::Heaviside
            | BuiltinFunction::Dirac
            | BuiltinFunction::Kronecker
            | BuiltinFunction::Atan2 => Err(SymbolicError::Unsupported {
                operation: "series",
                reason: format!("{builtin} is not analytic for a series expansion"),
            }),
        }
    }

    fn trig_series(
        &mut self,
        sine: bool,
        arg: &LaurentSeries,
    ) -> Result<LaurentSeries, SymbolicError> {
        if let Some((exp, _)) = arg.leading()
            && exp < 0
        {
            return Err(SymbolicError::Unsupported {
                operation: "series",
                reason: "essential singularity in trigonometric series".into(),
            });
        }
        let c0 = arg.coeffs.get(&0).cloned().unwrap_or_else(util::zero);
        let rest = arg.sub(&self.constant(c0.clone()), self.budget, self.cancel)?;
        let sin_c0 = self.clean_constant_call(BuiltinFunction::Sin, c0.clone())?;
        let cos_c0 = self.clean_constant_call(BuiltinFunction::Cos, c0)?;
        if rest.is_zero() {
            return Ok(self.constant(if sine { sin_c0 } else { cos_c0 }));
        }
        let sin_rest = self.odd_even_series(true, &rest)?;
        let cos_rest = self.odd_even_series(false, &rest)?;
        if sine {
            let first = cos_rest.scalar_mul(&sin_c0, self.budget, self.cancel)?;
            let second = sin_rest.scalar_mul(&cos_c0, self.budget, self.cancel)?;
            first.add(&second, self.budget, self.cancel)
        } else {
            let first = cos_rest.scalar_mul(&cos_c0, self.budget, self.cancel)?;
            let sin_c0_negative = util::neg(sin_c0, self.budget, self.cancel)?;
            let second = sin_rest.scalar_mul(&sin_c0_negative, self.budget, self.cancel)?;
            first.add(&second, self.budget, self.cancel)
        }
    }

    fn odd_even_series(
        &mut self,
        sine: bool,
        rest: &LaurentSeries,
    ) -> Result<LaurentSeries, SymbolicError> {
        // rest has zero constant term (valuation >= 1).
        let mut result = if sine {
            self.zero()
        } else {
            self.constant(util::one())
        };
        let mut power = self.constant(util::one());
        let max_terms = (self.budget.max_series_order.min(128) as i32) + 2;
        let mut factorial = ExactRational::one();
        for k in 1..=max_terms {
            checkpoint(self.cancel)?;
            power = power.mul(rest, self.budget, self.cancel)?;
            if power.is_zero() {
                break;
            }
            if k == 1 {
                factorial = ExactRational::one();
            } else {
                factorial = factorial.mul(
                    ExactRational::integer_with_budget(i128::from(k), self.budget)?,
                    self.budget,
                )?;
            }
            let use_term = if sine { k % 2 == 1 } else { k % 2 == 0 };
            if !use_term {
                continue;
            }
            let sign_negative = if sine {
                ((k - 1) / 2) % 2 == 1
            } else {
                (k / 2) % 2 == 1
            };
            let mut coefficient = util::div(
                util::one(),
                SymbolicExpr::Exact(factorial),
                self.budget,
                self.cancel,
            )?;
            if sign_negative {
                coefficient = util::neg(coefficient, self.budget, self.cancel)?;
            }
            let term = power.scalar_mul(&coefficient, self.budget, self.cancel)?;
            result = result.add(&term, self.budget, self.cancel)?;
        }
        Ok(result)
    }

    fn hyperbolic_series(
        &mut self,
        sinh: bool,
        arg: &LaurentSeries,
    ) -> Result<LaurentSeries, SymbolicError> {
        if let Some((exp, _)) = arg.leading()
            && exp < 0
        {
            return Err(SymbolicError::Unsupported {
                operation: "series",
                reason: "essential singularity in hyperbolic series".into(),
            });
        }
        let c0 = arg.coeffs.get(&0).cloned().unwrap_or_else(util::zero);
        let rest = arg.sub(&self.constant(c0.clone()), self.budget, self.cancel)?;
        let sinh_c0 = self.clean_constant_call(BuiltinFunction::Sinh, c0.clone())?;
        let cosh_c0 = self.clean_constant_call(BuiltinFunction::Cosh, c0)?;
        if rest.is_zero() {
            return Ok(self.constant(if sinh { sinh_c0 } else { cosh_c0 }));
        }
        let sinh_rest = self.hyperbolic_rest_series(true, &rest)?;
        let cosh_rest = self.hyperbolic_rest_series(false, &rest)?;
        if sinh {
            let first = cosh_rest.scalar_mul(&sinh_c0, self.budget, self.cancel)?;
            let second = sinh_rest.scalar_mul(&cosh_c0, self.budget, self.cancel)?;
            first.add(&second, self.budget, self.cancel)
        } else {
            let first = cosh_rest.scalar_mul(&cosh_c0, self.budget, self.cancel)?;
            let second = sinh_rest.scalar_mul(&sinh_c0, self.budget, self.cancel)?;
            first.add(&second, self.budget, self.cancel)
        }
    }

    fn hyperbolic_rest_series(
        &mut self,
        sinh: bool,
        rest: &LaurentSeries,
    ) -> Result<LaurentSeries, SymbolicError> {
        let mut result = if sinh {
            self.zero()
        } else {
            self.constant(util::one())
        };
        let mut power = self.constant(util::one());
        let max_terms = (self.budget.max_series_order.min(128) as i32) + 2;
        let mut factorial = ExactRational::one();
        for k in 1..=max_terms {
            checkpoint(self.cancel)?;
            power = power.mul(rest, self.budget, self.cancel)?;
            if power.is_zero() {
                break;
            }
            if k == 1 {
                factorial = ExactRational::one();
            } else {
                factorial = factorial.mul(
                    ExactRational::integer_with_budget(i128::from(k), self.budget)?,
                    self.budget,
                )?;
            }
            let use_term = if sinh { k % 2 == 1 } else { k % 2 == 0 };
            if !use_term {
                continue;
            }
            let coefficient = util::div(
                util::one(),
                SymbolicExpr::Exact(factorial),
                self.budget,
                self.cancel,
            )?;
            let term = power.scalar_mul(&coefficient, self.budget, self.cancel)?;
            result = result.add(&term, self.budget, self.cancel)?;
        }
        Ok(result)
    }

    fn asin_series(&mut self, arg: &LaurentSeries) -> Result<LaurentSeries, SymbolicError> {
        // asin(u) = -i * ln(i*u + sqrt(1-u^2))
        let one = self.constant(util::one());
        let u2 = arg.mul(arg, self.budget, self.cancel)?;
        let inside = one.sub(&u2, self.budget, self.cancel)?;
        let half = util::rational(1, 2, self.budget)?;
        let root = inside.pow_constant(&half, self.mode, self.budget, self.cancel)?;
        let iu = arg.scalar_mul(
            &SymbolicExpr::Constant(Constant::ImaginaryUnit),
            self.budget,
            self.cancel,
        )?;
        let sum = root.add(&iu, self.budget, self.cancel)?;
        let log = sum.ln(self.mode, self.budget, self.cancel)?;
        let negative_i = util::neg(
            SymbolicExpr::Constant(Constant::ImaginaryUnit),
            self.budget,
            self.cancel,
        )?;
        log.scalar_mul(&negative_i, self.budget, self.cancel)
    }

    fn atan_series(&mut self, arg: &LaurentSeries) -> Result<LaurentSeries, SymbolicError> {
        // atan(u) = (i/2) * (ln(1 - i*u) - ln(1 + i*u))
        let one = self.constant(util::one());
        let iu = arg.scalar_mul(
            &SymbolicExpr::Constant(Constant::ImaginaryUnit),
            self.budget,
            self.cancel,
        )?;
        let minus = one.sub(&iu, self.budget, self.cancel)?;
        let plus = one.add(&iu, self.budget, self.cancel)?;
        let log_minus = minus.ln(self.mode, self.budget, self.cancel)?;
        let log_plus = plus.ln(self.mode, self.budget, self.cancel)?;
        let difference = log_minus.sub(&log_plus, self.budget, self.cancel)?;
        let half_i = util::div(
            SymbolicExpr::Constant(Constant::ImaginaryUnit),
            util::integer(2, self.budget)?,
            self.budget,
            self.cancel,
        )?;
        difference.scalar_mul(&half_i, self.budget, self.cancel)
    }

    fn asinh_series(&mut self, arg: &LaurentSeries) -> Result<LaurentSeries, SymbolicError> {
        let one = self.constant(util::one());
        let u2 = arg.mul(arg, self.budget, self.cancel)?;
        let inside = one.add(&u2, self.budget, self.cancel)?;
        let half = util::rational(1, 2, self.budget)?;
        let root = inside.pow_constant(&half, self.mode, self.budget, self.cancel)?;
        let sum = arg.add(&root, self.budget, self.cancel)?;
        sum.ln(self.mode, self.budget, self.cancel)
    }

    fn acosh_series(&mut self, arg: &LaurentSeries) -> Result<LaurentSeries, SymbolicError> {
        let one = self.constant(util::one());
        let u2 = arg.mul(arg, self.budget, self.cancel)?;
        let inside = u2.sub(&one, self.budget, self.cancel)?;
        let half = util::rational(1, 2, self.budget)?;
        let root = inside.pow_constant(&half, self.mode, self.budget, self.cancel)?;
        let sum = arg.add(&root, self.budget, self.cancel)?;
        sum.ln(self.mode, self.budget, self.cancel)
    }

    fn atanh_series(&mut self, arg: &LaurentSeries) -> Result<LaurentSeries, SymbolicError> {
        let one = self.constant(util::one());
        let numerator = one.add(arg, self.budget, self.cancel)?;
        let denominator = one.sub(arg, self.budget, self.cancel)?;
        let log_num = numerator.ln(self.mode, self.budget, self.cancel)?;
        let log_den = denominator.ln(self.mode, self.budget, self.cancel)?;
        let difference = log_num.sub(&log_den, self.budget, self.cancel)?;
        difference.scalar_mul(
            &util::div(
                util::one(),
                util::integer(2, self.budget)?,
                self.budget,
                self.cancel,
            )?,
            self.budget,
            self.cancel,
        )
    }
}

/// Compute a Laurent series of `expr` around the finite `point` in a fresh
/// shift variable `t`, working to `max_degree`. Cancelling poles lose
/// precision, so the result's own `max_degree` may be smaller. Coefficients
/// are expressions independent of `t`.
pub(crate) fn laurent_around(
    expr: &SymbolicExpr,
    variable: &Symbol,
    point: &SymbolicExpr,
    max_degree: i32,
    mode: &Expansion,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
) -> Result<LaurentSeries, SymbolicError> {
    if point.contains_symbol(variable) {
        return Err(SymbolicError::InvalidInput {
            message: "series/limit expansion point must not contain the expansion variable".into(),
        });
    }
    let temp = choose_temp_symbol(expr, variable, point);
    let shift = util::add(
        vec![point.clone(), SymbolicExpr::Symbol(temp.clone())],
        budget,
        cancel,
    )?;
    let shifted = util::substitute_var(expr, variable, &shift, budget, cancel)?;
    let min_allowed = -(i32::try_from(budget.max_series_order).unwrap_or(i32::MAX));
    let mut ctx = SeriesCtx {
        temp,
        max_degree,
        min_allowed,
        budget,
        cancel,
        steps: 0,
        mode,
    };
    ctx.node(&shifted, 1)
}

fn choose_temp_symbol(expr: &SymbolicExpr, variable: &Symbol, point: &SymbolicExpr) -> Symbol {
    let mut candidate = Symbol::new("__mc_series_t");
    let mut index = 0u32;
    while expr.contains_symbol(&candidate)
        || candidate == *variable
        || point.contains_symbol(&candidate)
    {
        index = index.saturating_add(1);
        candidate = Symbol::new(format!("__mc_series_t{index}"));
    }
    candidate
}

/// Build a truncated series result for `expr` around `point`.
pub(crate) fn series_expression(
    expr: &SymbolicExpr,
    variable: &Symbol,
    point: &SymbolicExpr,
    order: u32,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
) -> Result<SeriesResult, SymbolicError> {
    if order > budget.max_series_order {
        return Err(SymbolicError::limit(
            LimitKind::SeriesOrder,
            order as usize,
            budget.max_series_order as usize,
        ));
    }
    let max_degree = i32::try_from(order).map_err(|_| {
        SymbolicError::limit(
            LimitKind::SeriesOrder,
            u32::MAX as usize,
            budget.max_series_order as usize,
        )
    })?;
    let canonical = normalize_budgeted_cancel_ref(expr, budget, cancel)?;
    let point_canonical = normalize_budgeted_cancel_ref(point, budget, cancel)?;
    let mut working = max_degree;
    let mut series = loop {
        checkpoint(cancel)?;
        let attempt = laurent_around(
            &canonical,
            variable,
            &point_canonical,
            working,
            &Expansion::TwoSided,
            budget,
            cancel,
        );
        let missing = match &attempt {
            Ok(series) if series.max_degree >= max_degree => break attempt?,
            Ok(series) => max_degree - series.max_degree,
            // A denominator whose first terms cancel looks like zero until
            // enough of them are kept.
            Err(SymbolicError::Domain(DomainError::DivisionByZero)) => 4,
            Err(error) => return Err(error.clone()),
        };
        working += missing;
        if working > max_degree + MAX_EXTRA_DEGREE {
            return Err(match attempt {
                Err(error) => error,
                Ok(_) => SymbolicError::Unsupported {
                    operation: "series",
                    reason: "too many leading terms cancel".into(),
                },
            });
        }
    };
    series.coeffs.retain(|exponent, _| *exponent <= max_degree);
    let shift = util::sub(
        SymbolicExpr::Symbol(variable.clone()),
        point_canonical,
        budget,
        cancel,
    )?;
    let mut terms = Vec::new();
    for (exponent, coefficient) in &series.coeffs {
        checkpoint(cancel)?;
        if coefficient.is_zero() {
            continue;
        }
        let power = if *exponent == 0 {
            util::one()
        } else if *exponent == 1 {
            shift.clone()
        } else {
            util::pow(
                shift.clone(),
                util::integer(i128::from(*exponent), budget)?,
                budget,
                cancel,
            )?
        };
        let coefficient = util::tidy(coefficient, budget, cancel)?;
        let term = util::mul(vec![coefficient, power], budget, cancel)?;
        terms.push(term);
    }
    let polynomial = util::add(terms, budget, cancel)?;
    let big_o_order = order.checked_add(1).ok_or(SymbolicError::Overflow {
        what: "series order metadata",
    })?;
    Ok(SeriesResult {
        polynomial,
        variable: variable.clone(),
        order: big_o_order,
    })
}

/// Return the leading exponent and coefficient of a Laurent series, if any.
pub(crate) fn leading_term(series: &LaurentSeries) -> Option<(i32, SymbolicExpr)> {
    series
        .leading()
        .map(|(exponent, coefficient)| (exponent, coefficient.clone()))
}

/// Terms `(coefficient, power)` of the continued fraction
/// `c0 + a1*x^k1/(1 + a2*x^k2/(1 + ...))` at zero, with `c0` first.
pub(crate) fn continued_fraction_terms(
    expr: &SymbolicExpr,
    variable: &Symbol,
    count: u32,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
) -> Result<Vec<(SymbolicExpr, i32)>, SymbolicError> {
    let mut working = i32::try_from(count).unwrap_or(i32::MAX).min(32) + 2;
    'retry: loop {
        let series = laurent_around(
            expr,
            variable,
            &util::zero(),
            working,
            &Expansion::TwoSided,
            budget,
            cancel,
        )?;
        if series.leading().is_some_and(|(exponent, _)| exponent < 0) {
            return Err(SymbolicError::Unsupported {
                operation: "confrac",
                reason: "the expression has a pole at zero".into(),
            });
        }
        let constant = series.coeffs.get(&0).cloned().unwrap_or_else(util::zero);
        let mut terms = vec![(util::tidy(&constant, budget, cancel)?, 0)];
        let mut tail = series.clone();
        tail.coeffs.remove(&0);
        while terms.len() < count as usize {
            tail = tail.trimmed(budget, cancel)?;
            let Some((power, coefficient)) = tail.leading() else {
                // Exhausted precision looks the same as an exact end.
                if working < MAX_EXTRA_DEGREE + 32 && !series.is_constant() {
                    working += 8;
                    if working >= MAX_EXTRA_DEGREE + 32 {
                        return Ok(terms);
                    }
                    continue 'retry;
                }
                return Ok(terms);
            };
            let coefficient = coefficient.clone();
            terms.push((util::tidy(&coefficient, budget, cancel)?, power));
            // tail = a x^k / (1 + next)
            tail = tail
                .shift_exp(-power, budget, cancel)?
                .inverse(budget, cancel)?
                .scalar_mul(&coefficient, budget, cancel)?;
            tail.coeffs.remove(&0);
        }
        return Ok(terms);
    }
}
