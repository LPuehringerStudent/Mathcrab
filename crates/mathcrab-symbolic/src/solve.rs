//! Exact single-variable solving and small systems.

use std::collections::{BTreeMap, BTreeSet};

use crate::assume::{AssumptionSet, Condition};
use crate::canonical::normalize_budgeted_cancel_ref;
use crate::command::{Solution, SolveResult};
use crate::error::{CancelFlag, DomainError, LimitKind, SymbolicBudget, SymbolicError, checkpoint};
use crate::exact::ExactRational;
use crate::expr::{BuiltinFunction, Constant, Equation, Symbol, SymbolicExpr, SymbolicFunction};
use crate::sampling;
use crate::util;

/// Solve modifier matching Mathcad's symbolic `solve` options.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum SolveModifier {
    /// Default solver mode: all roots on principal branches, simplified
    /// algebraically without assuming real variables.
    #[default]
    Default,
    /// Return only real roots.
    Real,
    /// Return all complex roots on principal branches.
    Complex,
    /// Return complete solution families, writing periodic ones with the
    /// integer parameter `_n`.
    Fully,
    /// Return all roots, including secondary inverse-trigonometric branches.
    All,
}

impl SolveModifier {
    /// Canonical modifier name, or `None` for the default mode.
    pub const fn name(self) -> Option<&'static str> {
        match self {
            Self::Default => None,
            Self::Real => Some("real"),
            Self::Complex => Some("complex"),
            Self::Fully => Some("fully"),
            Self::All => Some("all"),
        }
    }

    /// Parse a modifier name.
    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "real" => Some(Self::Real),
            "complex" => Some(Self::Complex),
            "fully" => Some(Self::Fully),
            "all" => Some(Self::All),
            _ => None,
        }
    }
}

/// Result of solving a small system of equations.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SolveSystemResult {
    /// Deterministic solution assignments in variable order.
    Solutions {
        /// Each assignment maps every solved variable to its value.
        solutions: Vec<BTreeMap<Symbol, SymbolicExpr>>,
        /// Side conditions required by the solution set.
        conditions: Vec<Condition>,
    },
    /// No assignment satisfies all equations.
    NoSolution,
    /// Every equation is identically satisfied.
    Identity {
        /// Side conditions under which the identity holds.
        conditions: Vec<Condition>,
    },
}

struct SolveCtx<'a> {
    budget: &'a SymbolicBudget,
    cancel: &'a dyn CancelFlag,
    modifier: SolveModifier,
    conditions: BTreeSet<Condition>,
    steps: usize,
}

impl<'a> SolveCtx<'a> {
    fn new(
        budget: &'a SymbolicBudget,
        cancel: &'a dyn CancelFlag,
        modifier: SolveModifier,
    ) -> Self {
        Self {
            budget,
            cancel,
            modifier,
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

    fn norm(&self, expr: &SymbolicExpr) -> Result<SymbolicExpr, SymbolicError> {
        normalize_budgeted_cancel_ref(expr, self.budget, self.cancel)
    }

    fn add_condition(&mut self, condition: Condition) -> Result<(), SymbolicError> {
        let normalized = util::normalize_condition(&condition, self.budget, self.cancel)?;
        if condition_is_trivial(&normalized) {
            return Ok(());
        }
        self.conditions.insert(normalized);
        Ok(())
    }
}

fn condition_is_trivial(condition: &Condition) -> bool {
    match condition {
        Condition::NonZero(expr) => {
            expr.is_known_nonzero()
                || sampling::constant_value(expr).is_some_and(|value| value.abs() > 1.0e-9)
        }
        Condition::Positive(expr) => {
            matches!(expr, SymbolicExpr::Exact(value) if value.is_positive())
        }
        Condition::Real(expr) => matches!(
            expr,
            SymbolicExpr::Exact(_)
                | SymbolicExpr::Approx(_)
                | SymbolicExpr::Constant(Constant::Pi | Constant::E)
        ),
        Condition::Integer(expr) => {
            matches!(expr, SymbolicExpr::Exact(value) if value.is_integer())
        }
        Condition::NotEqual { lhs, rhs } => {
            matches!((lhs, rhs), (SymbolicExpr::Exact(a), SymbolicExpr::Exact(b)) if a != b)
        }
    }
}

/// Solve an equation for one variable.
pub(crate) fn solve_equation(
    equation: &Equation,
    variable: &Symbol,
    modifier: SolveModifier,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
) -> Result<SolveResult, SymbolicError> {
    let lhs = normalize_budgeted_cancel_ref(&equation.lhs, budget, cancel)?;
    let rhs = normalize_budgeted_cancel_ref(&equation.rhs, budget, cancel)?;
    let residual = util::sub(lhs, rhs, budget, cancel)?;
    if residual.is_zero() {
        return Ok(SolveResult::Identity {
            conditions: Vec::new(),
        });
    }
    if util::is_free_of(&residual, variable) {
        return Ok(SolveResult::NoSolution);
    }
    let mut ctx = SolveCtx::new(budget, cancel, modifier);
    let roots = ctx.solve_zero(&residual, variable, 1)?;
    let mut conditions: Vec<Condition> = ctx.conditions.into_iter().collect();
    let mut kept = Vec::with_capacity(roots.len());
    for (value, multiplicity) in roots {
        if (modifier == SolveModifier::Real && !is_real_root(&value))
            || is_extraneous(&residual, variable, &value, budget, cancel)?
        {
            continue;
        }
        if value.contains_symbol(&family_parameter()) {
            let parameter = SymbolicExpr::Symbol(family_parameter());
            let integer = Condition::Integer(parameter);
            if !conditions.contains(&integer) {
                conditions.push(integer);
            }
        }
        kept.push((value, multiplicity));
    }
    let roots = kept;
    if roots.is_empty() {
        return Ok(SolveResult::NoSolution);
    }
    let solutions = finalize_roots(roots, modifier, budget, cancel, &mut conditions)?;
    if solutions.is_empty() {
        return Ok(SolveResult::NoSolution);
    }
    Ok(SolveResult::Solutions {
        roots: solutions,
        conditions,
        residual: None,
    })
}

/// Every root of a polynomial with rational coefficients, given in ascending
/// order, as `(value, multiplicity)`.
pub(crate) fn polynomial_roots(
    dense: &[ExactRational],
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
) -> Result<Vec<(SymbolicExpr, u32)>, SymbolicError> {
    let coefficients = (0..)
        .zip(dense)
        .filter(|(_, value)| !value.is_zero())
        .map(|(power, value)| (power, SymbolicExpr::Exact(*value)))
        .collect();
    SolveCtx::new(budget, cancel, SolveModifier::Default).solve_factored_exact(&coefficients)
}

/// Integer parameter of a periodic solution family.
pub(crate) fn family_parameter() -> Symbol {
    Symbol::new("_n")
}

fn is_real_root(value: &SymbolicExpr) -> bool {
    match sampling::constant_value(value) {
        Some(number) => number.im.abs() <= 1.0e-9 * number.abs().max(1.0),
        None => is_definitely_real(value),
    }
}

/// Whether `root` numerically fails the equation. Squaring and inverting
/// introduce such roots. With free parameters, only a failure for every trial
/// assignment counts, because a branch may be valid for some signs only.
fn is_extraneous(
    residual: &SymbolicExpr,
    variable: &Symbol,
    root: &SymbolicExpr,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
) -> Result<bool, SymbolicError> {
    let mut parameters = residual.symbols();
    parameters.remove(variable);
    parameters.extend(root.symbols());
    let mut compared = false;
    for (start, step) in [(13, 7), (6, 4), (-17, 5)] {
        let mut equation = residual.clone();
        let mut value = root.clone();
        for (index, parameter) in parameters.iter().enumerate() {
            let at = if *parameter == family_parameter() {
                util::one()
            } else {
                util::rational(start + step * index as i128, 10, budget)?
            };
            equation = util::substitute_var(&equation, parameter, &at, budget, cancel)?;
            value = match util::substitute_var(&value, parameter, &at, budget, cancel) {
                Ok(value) => value,
                Err(SymbolicError::Cancelled) => return Err(SymbolicError::Cancelled),
                Err(_) => return Ok(false),
            };
        }
        let Some(value) = sampling::constant_value(&value) else {
            return Ok(false);
        };
        let terms = match &equation {
            SymbolicExpr::Add(terms) => terms.as_slice(),
            single => std::slice::from_ref(single),
        };
        let mut sum = (0.0, 0.0);
        let mut scale = 1.0_f64;
        for term in terms {
            let Some(term) = sampling::sample(term, variable, value) else {
                // Undefined at the root but defined next to it, like
                // x*ln(x) at 0: not a solution.
                let near = sampling::Complex {
                    re: value.re + 1.0e-6,
                    ..value
                };
                let isolated = sampling::sample(term, variable, near).is_some();
                return Ok(isolated && parameters.is_empty());
            };
            sum = (sum.0 + term.re, sum.1 + term.im);
            scale = scale.max(term.abs());
        }
        if f64::hypot(sum.0, sum.1) <= 1.0e-6 * scale {
            return Ok(false);
        }
        compared = true;
        if parameters.is_empty() {
            break;
        }
    }
    Ok(compared)
}

fn finalize_roots(
    roots: Vec<(SymbolicExpr, u32)>,
    modifier: SolveModifier,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
    extra_conditions: &mut Vec<Condition>,
) -> Result<Vec<Solution>, SymbolicError> {
    let mut merged: Vec<(SymbolicExpr, u32)> = Vec::new();
    for (value, multiplicity) in roots {
        let simplified = crate::rewrite::simplify_expression(
            &value,
            &AssumptionSet::default(),
            budget,
            false,
            modifier == SolveModifier::Fully,
            cancel,
        );
        let (value, side_conditions) = match simplified {
            Ok(simplified) => (simplified.expr, simplified.conditions),
            // Radicals of general coefficients can be too large to rearrange.
            Err(SymbolicError::Overflow { .. } | SymbolicError::LimitExceeded { .. }) => {
                (value, Vec::new())
            }
            Err(error) => return Err(error),
        };
        for condition in side_conditions {
            let normalized = util::normalize_condition(&condition, budget, cancel)?;
            if !condition_is_trivial(&normalized) && !extra_conditions.contains(&normalized) {
                extra_conditions.push(normalized);
            }
        }
        if let Some(existing) = merged.iter_mut().find(|(other, _)| *other == value) {
            existing.1 = existing.1.saturating_add(multiplicity);
        } else {
            merged.push((value, multiplicity));
        }
    }
    merged.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    Ok(merged
        .into_iter()
        .map(|(value, multiplicity)| Solution {
            value,
            multiplicity,
            conditions: Vec::new(),
        })
        .collect())
}

impl<'a> SolveCtx<'a> {
    fn solve_zero(
        &mut self,
        expr: &SymbolicExpr,
        variable: &Symbol,
        depth: usize,
    ) -> Result<Vec<(SymbolicExpr, u32)>, SymbolicError> {
        if depth > self.budget.max_depth.min(32) {
            return Err(SymbolicError::Unsupported {
                operation: "solve",
                reason: "solve recursion depth exceeded".into(),
            });
        }
        self.step()?;
        let expr = self.norm(expr)?;
        if expr.is_zero() {
            return Ok(Vec::new());
        }
        if util::is_free_of(&expr, variable) {
            return Ok(Vec::new());
        }
        // Rational equation: solve numerator, exclude denominator zeros.
        if let Some((numerator, denominator)) =
            split_rational_expression(&expr, variable, self.budget, self.cancel)?
            && !denominator.is_one()
        {
            if denominator.is_zero() {
                return Err(SymbolicError::Domain(DomainError::DivisionByZero));
            }
            let mut roots = self.solve_zero(&numerator, variable, depth + 1)?;
            let mut kept = Vec::new();
            for (root, multiplicity) in roots.drain(..) {
                let den_at_root =
                    util::substitute_var(&denominator, variable, &root, self.budget, self.cancel)?;
                if den_at_root.is_zero() {
                    continue;
                }
                if !den_at_root.is_known_nonzero() {
                    self.add_condition(Condition::NonZero(den_at_root))?;
                }
                kept.push((root, multiplicity));
            }
            return Ok(kept);
        }
        // Products factor directly; a zero factor makes the equation hold.
        if let SymbolicExpr::Mul(factors) = &expr {
            let mut all_roots = Vec::new();
            for factor in factors {
                if util::is_free_of(factor, variable) && !factor.is_zero() {
                    continue;
                }
                if let SymbolicExpr::Pow { base, exponent } = factor
                    && let SymbolicExpr::Exact(power) = exponent.as_ref()
                    && power.is_integer()
                    && !power.is_negative()
                {
                    let Some(power_u32) = power
                        .as_integer()
                        .and_then(|value| u32::try_from(value).ok())
                    else {
                        return Err(SymbolicError::Unsupported {
                            operation: "solve",
                            reason: "factor exponent is too large".into(),
                        });
                    };
                    if power_u32 == 0 {
                        continue;
                    }
                    let roots = self.solve_zero(base, variable, depth + 1)?;
                    all_roots.extend(roots.into_iter().map(|(value, multiplicity)| {
                        (value, multiplicity.saturating_mul(power_u32))
                    }));
                    continue;
                }
                let roots = self.solve_zero(factor, variable, depth + 1)?;
                all_roots.extend(roots);
            }
            if all_roots.is_empty() {
                return Ok(Vec::new());
            }
            return Ok(all_roots);
        }
        if let Some(quotient) = self.without_common_exponential(&expr, variable)? {
            return self.solve_zero(&quotient, variable, depth + 1);
        }
        // Radical equations.
        if let Some(atom) = find_radical_atom(&expr, variable) {
            return self.solve_radical(&expr, &atom, variable, depth);
        }
        if let Some(roots) = self.solve_exponential(&expr, variable, depth)? {
            return Ok(roots);
        }
        if let Some(roots) = self.solve_logarithm_sum(&expr, variable, depth)? {
            return Ok(roots);
        }
        if let Some(roots) = self.solve_with_lambert(&expr, variable, depth)? {
            return Ok(roots);
        }
        if let Some(shifted) = self.single_cosine(&expr, variable)? {
            return self.solve_zero(&shifted, variable, depth + 1);
        }
        let expr = self.unify_sine_cosine(&expr, variable)?;
        // Transcendental principal branches.
        if let Some(atom) = find_transcendental_atom(&expr, variable) {
            return self.solve_transcendental(&expr, &atom, variable, depth);
        }
        // Polynomial / symbolic-coefficient polynomial equations.
        let Some(coefficients) = util::polynomial_coeffs(
            &expr,
            variable,
            self.budget.max_solve_degree,
            self.budget,
            self.cancel,
        )?
        else {
            return Err(SymbolicError::Unsupported {
                operation: "solve",
                reason: "equation is not linear, polynomial, rational, radical or a supported transcendental"
                    .into(),
            });
        };
        let degree = coefficients.keys().next_back().copied().unwrap_or(0);
        let lowest = coefficients.keys().next().copied().unwrap_or(0);
        if lowest > 0 && lowest < degree {
            // x^k * p(x) = 0
            let terms = coefficients
                .iter()
                .map(|(power, coefficient)| {
                    let power = util::integer(i128::from(power - lowest), self.budget)?;
                    let x = SymbolicExpr::Symbol(variable.clone());
                    let power = util::pow(x, power, self.budget, self.cancel)?;
                    util::mul(vec![coefficient.clone(), power], self.budget, self.cancel)
                })
                .collect::<Result<Vec<_>, _>>()?;
            let rest = util::add(terms, self.budget, self.cancel)?;
            let mut roots = self.solve_zero(&rest, variable, depth + 1)?;
            roots.push((util::zero(), lowest));
            return Ok(roots);
        }
        match degree {
            _ if degree == lowest => Ok(vec![(util::zero(), degree)]),
            // The variable cancels and leaves a nonzero constant.
            0 => Ok(Vec::new()),
            1 => self.solve_linear_coeffs(&coefficients),
            2 => self.solve_quadratic_coeffs(&coefficients),
            3 => self.solve_cubic_coeffs(&coefficients),
            4 => {
                // Complex squares have better roots through real quadratics.
                let discriminant = match [4, 2, 0].map(|power| match coefficients.get(&power) {
                    None => Some(0.0),
                    Some(value) => sampling::constant_real(value),
                }) {
                    [Some(a), Some(b), Some(c)] => b * b - 4.0 * a * c,
                    _ => 0.0,
                };
                if discriminant >= 0.0
                    && coefficients
                        .keys()
                        .all(|degree| matches!(degree, 0 | 2 | 4))
                {
                    self.solve_biquadratic_coeffs(&coefficients)
                } else {
                    self.solve_factored_exact(&coefficients)
                }
            }
            _ => self.solve_factored_exact(&coefficients),
        }
    }

    fn solve_linear_coeffs(
        &mut self,
        coefficients: &BTreeMap<u32, SymbolicExpr>,
    ) -> Result<Vec<(SymbolicExpr, u32)>, SymbolicError> {
        let a = coefficients.get(&1).cloned().unwrap_or_else(util::zero);
        let b = coefficients.get(&0).cloned().unwrap_or_else(util::zero);
        if !a.is_known_nonzero() {
            self.add_condition(Condition::NonZero(a.clone()))?;
        }
        let negative_b = util::neg(b, self.budget, self.cancel)?;
        let root = util::div(negative_b, a, self.budget, self.cancel)?;
        if !is_definitely_real(&root) && self.modifier == SolveModifier::Real {
            return Ok(Vec::new());
        }
        Ok(vec![(root, 1)])
    }

    fn solve_quadratic_coeffs(
        &mut self,
        coefficients: &BTreeMap<u32, SymbolicExpr>,
    ) -> Result<Vec<(SymbolicExpr, u32)>, SymbolicError> {
        let a = coefficients.get(&2).cloned().unwrap_or_else(util::zero);
        let b = coefficients.get(&1).cloned().unwrap_or_else(util::zero);
        let c = coefficients.get(&0).cloned().unwrap_or_else(util::zero);
        if !a.is_known_nonzero() {
            self.add_condition(Condition::NonZero(a.clone()))?;
        }
        let b2 = util::pow(
            b.clone(),
            util::integer(2, self.budget)?,
            self.budget,
            self.cancel,
        )?;
        let four = util::integer(4, self.budget)?;
        let four_ac = util::mul(vec![four, a.clone(), c], self.budget, self.cancel)?;
        let discriminant = util::sub(b2, four_ac, self.budget, self.cancel)?;
        let two_a = util::mul(
            vec![util::integer(2, self.budget)?, a],
            self.budget,
            self.cancel,
        )?;
        let negative_b = util::neg(b, self.budget, self.cancel)?;
        if discriminant.is_zero() {
            let root = util::div(negative_b, two_a, self.budget, self.cancel)?;
            return Ok(vec![(root, 2)]);
        }
        let sqrt_discriminant = self.symmetric_sqrt(&discriminant)?;
        let minus = util::sub(
            negative_b.clone(),
            sqrt_discriminant.clone(),
            self.budget,
            self.cancel,
        )?;
        let plus = util::add(
            vec![negative_b, sqrt_discriminant],
            self.budget,
            self.cancel,
        )?;
        let root_one = util::div(minus, two_a.clone(), self.budget, self.cancel)?;
        let root_two = util::div(plus, two_a, self.budget, self.cancel)?;
        Ok(vec![(root_one, 1), (root_two, 1)])
    }

    /// Square root whose negative is a root as well, so `sqrt(a^2)` may be `a`.
    fn symmetric_sqrt(&self, arg: &SymbolicExpr) -> Result<SymbolicExpr, SymbolicError> {
        if arg.symbols().is_empty() {
            return principal_sqrt(arg, self.budget, self.cancel);
        }
        let arg = util::tidy(arg, self.budget, self.cancel)?;
        util::even_root(&arg, self.budget, self.cancel)
    }

    fn solve_biquadratic_coeffs(
        &mut self,
        coefficients: &BTreeMap<u32, SymbolicExpr>,
    ) -> Result<Vec<(SymbolicExpr, u32)>, SymbolicError> {
        let a = coefficients.get(&4).cloned().unwrap_or_else(util::zero);
        let b = coefficients.get(&2).cloned().unwrap_or_else(util::zero);
        let c = coefficients.get(&0).cloned().unwrap_or_else(util::zero);
        let mut quadratic = BTreeMap::new();
        quadratic.insert(2, a);
        quadratic.insert(1, b);
        quadratic.insert(0, c);
        let y_roots = self.solve_quadratic_coeffs(&quadratic)?;
        let mut roots = Vec::new();
        for (y, multiplicity) in y_roots {
            if y.is_zero() {
                roots.push((util::zero(), multiplicity.saturating_mul(2)));
                continue;
            }
            let sqrt_y = self.symmetric_sqrt(&y)?;
            let negative = util::neg(sqrt_y.clone(), self.budget, self.cancel)?;
            roots.push((sqrt_y, multiplicity));
            roots.push((negative, multiplicity));
        }
        Ok(roots)
    }

    fn solve_cubic_coeffs(
        &mut self,
        coefficients: &BTreeMap<u32, SymbolicExpr>,
    ) -> Result<Vec<(SymbolicExpr, u32)>, SymbolicError> {
        if coefficients.keys().all(|degree| matches!(degree, 0 | 3))
            && coefficients
                .values()
                .any(|value| !matches!(value, SymbolicExpr::Exact(_)))
            && let (Some(a), Some(b)) = (coefficients.get(&3), coefficients.get(&0))
        {
            // a*x^3 + b = 0
            if !a.is_known_nonzero() {
                self.add_condition(Condition::NonZero(a.clone()))?;
            }
            let root = util::formula(
                "cbrt(-$b/$a)",
                &[("a", a), ("b", b)],
                self.budget,
                self.cancel,
            )?;
            let mut roots = vec![(root.clone(), 1)];
            for conjugate in [false, true] {
                let omega = omega_expr(conjugate, self.budget, self.cancel)?;
                let turned = util::mul(vec![root.clone(), omega], self.budget, self.cancel)?;
                roots.push((turned, 1));
            }
            return Ok(roots);
        }
        let mut exact = Vec::with_capacity(4);
        for degree in 0..=3 {
            let coefficient = coefficients
                .get(&degree)
                .cloned()
                .unwrap_or_else(util::zero);
            if let SymbolicExpr::Exact(value) = coefficient {
                exact.push(value);
            } else {
                return self.symbolic_cubic(coefficients);
            }
        }
        let (_, factors) = crate::poly::factor_univariate_dense(&exact, self.budget, self.cancel)?;
        let mut roots = Vec::new();
        for (factor, factor_multiplicity) in factors {
            let degree = factor.len().saturating_sub(1);
            match degree {
                1 => {
                    let root = factor[0].neg(self.budget)?.div(factor[1], self.budget)?;
                    roots.push((SymbolicExpr::Exact(root), factor_multiplicity));
                }
                2 => {
                    let mut map = BTreeMap::new();
                    map.insert(
                        0,
                        SymbolicExpr::Exact(
                            factor.first().copied().unwrap_or(ExactRational::zero()),
                        ),
                    );
                    map.insert(
                        1,
                        SymbolicExpr::Exact(
                            factor.get(1).copied().unwrap_or(ExactRational::zero()),
                        ),
                    );
                    map.insert(
                        2,
                        SymbolicExpr::Exact(factor.get(2).copied().unwrap_or(ExactRational::one())),
                    );
                    for (root, quadratic_multiplicity) in self.solve_quadratic_coeffs(&map)? {
                        roots.push((
                            root,
                            factor_multiplicity.saturating_mul(quadratic_multiplicity),
                        ));
                    }
                }
                3 => {
                    let factor_roots = self.cardano_cubic(&factor)?;
                    roots.extend(factor_roots.into_iter().map(|(root, root_multiplicity)| {
                        (root, factor_multiplicity.saturating_mul(root_multiplicity))
                    }));
                }
                _ => {
                    return Err(SymbolicError::Unsupported {
                        operation: "solve",
                        reason: "cubic factor reduced to an unsupported degree".into(),
                    });
                }
            }
        }
        Ok(roots)
    }

    fn cardano_cubic(
        &mut self,
        factor: &[ExactRational],
    ) -> Result<Vec<(SymbolicExpr, u32)>, SymbolicError> {
        // factor is monic cubic: x^3 + a*x^2 + b*x + c.
        if factor.len() != 4 {
            return Err(SymbolicError::Unsupported {
                operation: "solve",
                reason: "cardano expects a monic cubic".into(),
            });
        }
        let a = factor[2];
        let b = factor[1];
        let c = factor[0];
        let one = ExactRational::one();
        let two = ExactRational::integer_with_budget(2, self.budget)?;
        let three = ExactRational::integer_with_budget(3, self.budget)?;
        let four = ExactRational::integer_with_budget(4, self.budget)?;
        let twenty_seven = ExactRational::integer_with_budget(27, self.budget)?;
        let a2 = a.mul(a, self.budget)?;
        let a3 = a2.mul(a, self.budget)?;
        // p = b - a^2/3
        let p = b.sub(a2.div(three, self.budget)?, self.budget)?;
        // q = 2a^3/27 - a*b/3 + c
        let q = two
            .mul(a3, self.budget)?
            .div(twenty_seven, self.budget)?
            .sub(a.mul(b, self.budget)?.div(three, self.budget)?, self.budget)?
            .add(c, self.budget)?;
        let shift = a.div(three, self.budget)?.neg(self.budget)?;
        let p_sur = p.div(three, self.budget)?;
        let q_half = q.div(two, self.budget)?;
        let discriminant = q_half.mul(q_half, self.budget)?.add(
            p_sur.mul(p_sur, self.budget)?.mul(p_sur, self.budget)?,
            self.budget,
        )?;
        if p.is_zero() {
            if q.is_zero() {
                return Ok(vec![(SymbolicExpr::Exact(shift), 3)]);
            }
            let real_cube = q.neg(self.budget)?;
            let cbrt_value = util::builtin(
                BuiltinFunction::Cbrt,
                vec![SymbolicExpr::Exact(real_cube)],
                self.budget,
                self.cancel,
            )?;
            let omega = omega_expr(false, self.budget, self.cancel)?;
            let omega2 = omega_expr(true, self.budget, self.cancel)?;
            let u = util::add(
                vec![cbrt_value.clone(), SymbolicExpr::Exact(shift)],
                self.budget,
                self.cancel,
            )?;
            let second = util::add(
                vec![
                    util::mul(vec![cbrt_value.clone(), omega], self.budget, self.cancel)?,
                    SymbolicExpr::Exact(shift),
                ],
                self.budget,
                self.cancel,
            )?;
            let third = util::add(
                vec![
                    util::mul(vec![cbrt_value, omega2], self.budget, self.cancel)?,
                    SymbolicExpr::Exact(shift),
                ],
                self.budget,
                self.cancel,
            )?;
            return Ok(vec![(u, 1), (second, 1), (third, 1)]);
        }
        if discriminant.is_zero() {
            if q_half.is_zero() {
                return Ok(vec![(SymbolicExpr::Exact(shift), 3)]);
            }
            let u_value = util::builtin(
                BuiltinFunction::Cbrt,
                vec![SymbolicExpr::Exact(q_half.neg(self.budget)?)],
                self.budget,
                self.cancel,
            )?;
            let root_one = util::mul(
                vec![util::integer(2, self.budget)?, u_value.clone()],
                self.budget,
                self.cancel,
            )?;
            let root_two = util::neg(u_value, self.budget, self.cancel)?;
            let r1 = util::add(
                vec![root_one, SymbolicExpr::Exact(shift)],
                self.budget,
                self.cancel,
            )?;
            let r2 = util::add(
                vec![root_two, SymbolicExpr::Exact(shift)],
                self.budget,
                self.cancel,
            )?;
            return Ok(vec![(r1, 1), (r2, 2)]);
        }
        if discriminant.is_positive() {
            let sqrt_d =
                principal_sqrt(&SymbolicExpr::Exact(discriminant), self.budget, self.cancel)?;
            let minus_q_half = SymbolicExpr::Exact(q_half.neg(self.budget)?);
            let u_arg = util::add(
                vec![minus_q_half.clone(), sqrt_d.clone()],
                self.budget,
                self.cancel,
            )?;
            let v_arg = util::sub(minus_q_half, sqrt_d, self.budget, self.cancel)?;
            let u = util::builtin(BuiltinFunction::Cbrt, vec![u_arg], self.budget, self.cancel)?;
            let v = util::builtin(BuiltinFunction::Cbrt, vec![v_arg], self.budget, self.cancel)?;
            let omega = omega_expr(false, self.budget, self.cancel)?;
            let omega2 = omega_expr(true, self.budget, self.cancel)?;
            let shift_expr = SymbolicExpr::Exact(shift);
            let root_one = util::add(
                vec![u.clone(), v.clone(), shift_expr.clone()],
                self.budget,
                self.cancel,
            )?;
            let root_two = util::add(
                vec![
                    util::mul(vec![u.clone(), omega2.clone()], self.budget, self.cancel)?,
                    util::mul(vec![v.clone(), omega.clone()], self.budget, self.cancel)?,
                    shift_expr.clone(),
                ],
                self.budget,
                self.cancel,
            )?;
            let root_three = util::add(
                vec![
                    util::mul(vec![u, omega], self.budget, self.cancel)?,
                    util::mul(vec![v, omega2], self.budget, self.cancel)?,
                    shift_expr,
                ],
                self.budget,
                self.cancel,
            )?;
            return Ok(vec![(root_one, 1), (root_two, 1), (root_three, 1)]);
        }
        // Casus irreducibilis: three distinct real roots via trigonometry.
        let negative_p_over_three = p.neg(self.budget)?.div(three, self.budget)?;
        let sqrt_term = principal_sqrt(
            &SymbolicExpr::Exact(negative_p_over_three),
            self.budget,
            self.cancel,
        )?;
        let amplitude = util::mul(
            vec![SymbolicExpr::Exact(two), sqrt_term.clone()],
            self.budget,
            self.cancel,
        )?;
        let negative_three_over_p = three.neg(self.budget)?.div(p, self.budget)?;
        let sqrt_inner = principal_sqrt(
            &SymbolicExpr::Exact(negative_three_over_p),
            self.budget,
            self.cancel,
        )?;
        let arg_ratio = three
            .mul(q, self.budget)?
            .div(two.mul(p, self.budget)?, self.budget)?;
        let arg_expr = util::mul(
            vec![SymbolicExpr::Exact(arg_ratio), sqrt_inner],
            self.budget,
            self.cancel,
        )?;
        let angle = util::builtin(
            BuiltinFunction::Acos,
            vec![arg_expr],
            self.budget,
            self.cancel,
        )?;
        let third_angle = util::div(angle, SymbolicExpr::Exact(three), self.budget, self.cancel)?;
        let two_pi_over_three = util::div(
            util::mul(
                vec![
                    SymbolicExpr::Exact(two),
                    SymbolicExpr::Constant(Constant::Pi),
                ],
                self.budget,
                self.cancel,
            )?,
            SymbolicExpr::Exact(three),
            self.budget,
            self.cancel,
        )?;
        let mut roots = Vec::with_capacity(3);
        for k in 0..3i128 {
            let offset = util::mul(
                vec![
                    SymbolicExpr::Exact(ExactRational::integer_with_budget(k, self.budget)?),
                    two_pi_over_three.clone(),
                ],
                self.budget,
                self.cancel,
            )?;
            let inner = util::sub(third_angle.clone(), offset, self.budget, self.cancel)?;
            let cos = util::builtin(BuiltinFunction::Cos, vec![inner], self.budget, self.cancel)?;
            let root = util::add(
                vec![
                    util::mul(vec![amplitude.clone(), cos], self.budget, self.cancel)?,
                    SymbolicExpr::Exact(shift),
                ],
                self.budget,
                self.cancel,
            )?;
            roots.push((root, 1));
        }
        let _ = (one, four);
        Ok(roots)
    }

    fn solve_factored_exact(
        &mut self,
        coefficients: &BTreeMap<u32, SymbolicExpr>,
    ) -> Result<Vec<(SymbolicExpr, u32)>, SymbolicError> {
        let degree = coefficients.keys().next_back().copied().unwrap_or(0);
        if degree > self.budget.max_solve_degree {
            return Err(SymbolicError::limit(
                LimitKind::SolveDegree,
                degree as usize,
                self.budget.max_solve_degree as usize,
            ));
        }
        let mut exact = vec![ExactRational::zero(); degree as usize + 1];
        for (power, coefficient) in coefficients {
            if let SymbolicExpr::Exact(value) = coefficient {
                exact[*power as usize] = *value;
            } else if degree == 4 {
                return self.symbolic_quartic(coefficients);
            } else {
                return self.symbolic_binomial_power(coefficients, degree);
            }
        }
        let (_, factors) = crate::poly::factor_univariate_dense(&exact, self.budget, self.cancel)?;
        let mut roots = Vec::new();
        for (factor, multiplicity) in factors {
            let factor_degree = factor.len().saturating_sub(1);
            match factor_degree {
                0 => {}
                1 => {
                    let root = factor[0].neg(self.budget)?.div(factor[1], self.budget)?;
                    roots.push((SymbolicExpr::Exact(root), multiplicity));
                }
                2 => {
                    let mut map = BTreeMap::new();
                    map.insert(
                        0,
                        SymbolicExpr::Exact(
                            factor.first().copied().unwrap_or(ExactRational::zero()),
                        ),
                    );
                    map.insert(
                        1,
                        SymbolicExpr::Exact(
                            factor.get(1).copied().unwrap_or(ExactRational::zero()),
                        ),
                    );
                    map.insert(
                        2,
                        SymbolicExpr::Exact(factor.get(2).copied().unwrap_or(ExactRational::one())),
                    );
                    for (root, factor_multiplicity) in self.solve_quadratic_coeffs(&map)? {
                        roots.push((root, multiplicity.saturating_mul(factor_multiplicity)));
                    }
                }
                3 => {
                    for (root, factor_multiplicity) in self.cardano_cubic(&factor)? {
                        roots.push((root, multiplicity.saturating_mul(factor_multiplicity)));
                    }
                }
                _ => {
                    let factor_roots = self.irreducible_roots(&factor)?;
                    roots.extend(factor_roots.into_iter().map(|root| (root, multiplicity)));
                }
            }
        }
        Ok(roots)
    }

    fn formula(
        &self,
        source: &str,
        bindings: &[(&str, &SymbolicExpr)],
    ) -> Result<SymbolicExpr, SymbolicError> {
        let value = util::formula(source, bindings, self.budget, self.cancel)?;
        util::tidy_or_keep(value, self.budget, self.cancel)
    }

    /// Roots of an irreducible polynomial of degree four or more: by radicals
    /// where its shape allows, and as decimals otherwise. Most polynomials of
    /// degree five and up have no solution by radicals.
    fn irreducible_roots(
        &mut self,
        factor: &[ExactRational],
    ) -> Result<Vec<SymbolicExpr>, SymbolicError> {
        let degree = factor.len() - 1;
        if degree == 4 {
            let lower = [0, 1, 2, 3].map(|power| SymbolicExpr::Exact(factor[power]));
            return self.quartic_roots(&lower);
        }
        // p(x^k) = 0 follows from p(y) = 0.
        let step = (1..=degree)
            .filter(|power| !factor[*power].is_zero())
            .fold(0, |a, b| {
                let (mut a, mut b) = (a, b);
                while b != 0 {
                    (a, b) = (b, a % b);
                }
                a
            });
        if step > 1 && degree / step <= 4 {
            let inner: BTreeMap<u32, SymbolicExpr> = factor
                .iter()
                .step_by(step)
                .zip(0..)
                .filter(|(value, _)| !value.is_zero())
                .map(|(value, power)| (power, SymbolicExpr::Exact(*value)))
                .collect();
            let mut roots = Vec::with_capacity(degree);
            for (value, _) in self.solve_factored_exact(&inner)? {
                roots.extend(self.nth_roots(&value, step as u32)?);
            }
            return Ok(roots);
        }
        let numeric = crate::roots::numeric_roots(factor).ok_or(SymbolicError::Unsupported {
            operation: "solve",
            reason: "the numeric root search did not converge".into(),
        })?;
        numeric.into_iter().map(|root| self.decimal(root)).collect()
    }

    fn decimal(&self, value: sampling::Complex) -> Result<SymbolicExpr, SymbolicError> {
        let real = crate::roots::approximate(value.re)?;
        if value.im == 0.0 {
            return Ok(real);
        }
        let imaginary = util::mul(
            vec![
                crate::roots::approximate(value.im)?,
                SymbolicExpr::Constant(Constant::ImaginaryUnit),
            ],
            self.budget,
            self.cancel,
        )?;
        util::add(vec![real, imaginary], self.budget, self.cancel)
    }

    /// Every solution of `x^n = value`.
    fn nth_roots(&self, value: &SymbolicExpr, n: u32) -> Result<Vec<SymbolicExpr>, SymbolicError> {
        let count = util::integer(i128::from(n), self.budget)?;
        // A negative number has the real root of its magnitude, half a turn on.
        let negative = sampling::constant_real(value).is_some_and(|value| value < 0.0);
        let radicand = if negative {
            util::neg(value.clone(), self.budget, self.cancel)?
        } else {
            value.clone()
        };
        let modulus = self.formula("$v^(1/$n)", &[("v", &radicand), ("n", &count)])?;
        (0..n)
            .map(|k| {
                let turns = util::rational(
                    i128::from(2 * k + u32::from(negative)),
                    i128::from(n),
                    self.budget,
                )?;
                self.formula(
                    "$m*(cos($t*pi) + i*sin($t*pi))",
                    &[("m", &modulus), ("t", &turns)],
                )
            })
            .collect()
    }

    /// Ferrari's method for a monic quartic given by its lower coefficients.
    fn quartic_roots(
        &mut self,
        lower: &[SymbolicExpr; 4],
    ) -> Result<Vec<SymbolicExpr>, SymbolicError> {
        let (budget, cancel) = (self.budget, self.cancel);
        let split = crate::roots::split_quartic(
            lower,
            |cubic| {
                let coefficients = (0..).zip(cubic).filter(|(_, value)| !value.is_zero());
                let roots = self.solve_cubic_coeffs(&coefficients.collect())?;
                Ok(roots.into_iter().map(|(root, _)| root).collect())
            },
            budget,
            cancel,
        )?;
        let mut roots = Vec::with_capacity(4);
        for (discriminant, center) in [(&split.first, "-$u/2"), (&split.second, "$u/2")] {
            // sqrt(-x) = i*sqrt(x) keeps real and imaginary parts apart.
            let negative = sampling::constant_real(discriminant).is_some_and(|value| value < 0.0);
            let root = if negative {
                let positive = util::neg(discriminant.clone(), budget, cancel)?;
                self.formula("i*sqrt($d)", &[("d", &positive)])?
            } else {
                self.formula("sqrt($d)", &[("d", discriminant)])?
            };
            for sign in ["-", "+"] {
                roots.push(self.formula(
                    &format!("{center} {sign} $r/2 - $s"),
                    &[("u", &split.u), ("r", &root), ("s", &split.shift)],
                )?);
            }
        }
        Ok(roots)
    }

    /// Lower coefficients of the monic form of a polynomial.
    fn monic<const N: usize>(
        &mut self,
        coefficients: &BTreeMap<u32, SymbolicExpr>,
    ) -> Result<[SymbolicExpr; N], SymbolicError> {
        let leading = coefficients
            .get(&(N as u32))
            .cloned()
            .unwrap_or_else(util::one);
        if !leading.is_known_nonzero() {
            self.add_condition(Condition::NonZero(leading.clone()))?;
        }
        let mut lower: [SymbolicExpr; N] = std::array::from_fn(|_| util::zero());
        for (power, slot) in (0..).zip(&mut lower) {
            if let Some(value) = coefficients.get(&power) {
                *slot = self.formula("$c/$a", &[("c", value), ("a", &leading)])?;
            }
        }
        Ok(lower)
    }

    fn symbolic_quartic(
        &mut self,
        coefficients: &BTreeMap<u32, SymbolicExpr>,
    ) -> Result<Vec<(SymbolicExpr, u32)>, SymbolicError> {
        let lower = self.monic::<4>(coefficients)?;
        let roots = self.quartic_roots(&lower)?;
        Ok(roots.into_iter().map(|root| (root, 1)).collect())
    }

    /// Cardano's formula with one cube root `c`: the roots are
    /// `c - p/(3*c)` for each of its three values.
    fn symbolic_cubic(
        &mut self,
        coefficients: &BTreeMap<u32, SymbolicExpr>,
    ) -> Result<Vec<(SymbolicExpr, u32)>, SymbolicError> {
        let [d, c, b] = self.monic::<3>(coefficients)?;
        let given = [("b", &b), ("c", &c), ("d", &d)];
        let p = self.formula("$c - $b^2/3", &given)?;
        let q = self.formula("2*$b^3/27 - $b*$c/3 + $d", &given)?;
        let shift = self.formula("$b/3", &given)?;
        if q.is_zero() {
            // y^3 + p*y = 0
            let root = self.formula("-$p", &[("p", &p)])?;
            let root = self.symmetric_sqrt(&root)?;
            return ["-$s", "$r - $s", "-$r - $s"]
                .into_iter()
                .map(|source| Ok((self.formula(source, &[("r", &root), ("s", &shift)])?, 1)))
                .collect();
        }
        let radicand = if p.is_zero() {
            self.formula("-$q", &[("q", &q)])?
        } else {
            self.formula("sqrt($q^2/4 + $p^3/27) - $q/2", &[("p", &p), ("q", &q)])?
        };
        let cube_root = self.formula("cbrt($r)", &[("r", &radicand)])?;
        if !p.is_zero() {
            self.add_condition(Condition::NonZero(p.clone()))?;
        }
        let mut roots = Vec::with_capacity(3);
        for turn in [
            util::one(),
            omega_expr(false, self.budget, self.cancel)?,
            omega_expr(true, self.budget, self.cancel)?,
        ] {
            let inverse = self.formula("1/$w", &[("w", &turn)])?;
            let root = self.formula(
                "$w*$c - $v*$p/(3*$c) - $s",
                &[
                    ("w", &turn),
                    ("v", &inverse),
                    ("c", &cube_root),
                    ("p", &p),
                    ("s", &shift),
                ],
            )?;
            roots.push((root, 1));
        }
        Ok(roots)
    }

    /// `a*x^n + b = 0` with symbolic coefficients.
    fn symbolic_binomial_power(
        &mut self,
        coefficients: &BTreeMap<u32, SymbolicExpr>,
        degree: u32,
    ) -> Result<Vec<(SymbolicExpr, u32)>, SymbolicError> {
        let (Some(constant), Some(leading), 2) = (
            coefficients.get(&0),
            coefficients.get(&degree),
            coefficients.len(),
        ) else {
            return Err(SymbolicError::Unsupported {
                operation: "solve",
                reason: format!(
                    "polynomial equations of degree {degree} require exact rational coefficients"
                ),
            });
        };
        if !leading.is_known_nonzero() {
            self.add_condition(Condition::NonZero(leading.clone()))?;
        }
        let value = self.formula("-$b/$a", &[("a", leading), ("b", constant)])?;
        let roots = self.nth_roots(&value, degree)?;
        Ok(roots.into_iter().map(|root| (root, 1)).collect())
    }

    fn solve_radical(
        &mut self,
        expr: &SymbolicExpr,
        atom: &SymbolicExpr,
        variable: &Symbol,
        depth: usize,
    ) -> Result<Vec<(SymbolicExpr, u32)>, SymbolicError> {
        // Squaring a sum leaves cross terms that must be multiplied out.
        let expanded = crate::keywords::expand_expression(expr, self.budget, self.cancel)?;
        let expr = &crate::rewrite::simplify_expression(
            &expanded,
            &AssumptionSet::default(),
            self.budget,
            false,
            false,
            self.cancel,
        )?
        .expr;
        let temp = Symbol::new("__mc_radical");
        let replaced = util::replace_subexpr(
            expr,
            atom,
            &SymbolicExpr::Symbol(temp.clone()),
            self.budget,
            self.cancel,
        )?;
        let Some(coefficients) =
            util::polynomial_coeffs(&replaced, &temp, 1, self.budget, self.cancel)?
        else {
            return Err(SymbolicError::Unsupported {
                operation: "solve",
                reason: "equation is nonlinear in the radical; multiple radicals are not supported"
                    .into(),
            });
        };
        if coefficients.contains_key(&2) {
            return Err(SymbolicError::Unsupported {
                operation: "solve",
                reason: "equation is nonlinear in the radical".into(),
            });
        }
        let coefficient = coefficients.get(&1).cloned().unwrap_or_else(util::zero);
        if coefficient.is_zero() {
            return Err(SymbolicError::Unsupported {
                operation: "solve",
                reason: "radical term cancels out".into(),
            });
        }
        if !coefficient.is_known_nonzero() {
            self.add_condition(Condition::NonZero(coefficient.clone()))?;
        }
        let constant = coefficients.get(&0).cloned().unwrap_or_else(util::zero);
        let target = util::div(
            util::neg(constant, self.budget, self.cancel)?,
            coefficient,
            self.budget,
            self.cancel,
        )?;
        // Determine radical power and base.
        let (base, root_kind) = match atom {
            SymbolicExpr::Call {
                function: SymbolicFunction::Builtin(BuiltinFunction::Sqrt),
                args,
            } if args.len() == 1 => (args[0].clone(), 2u32),
            SymbolicExpr::Call {
                function: SymbolicFunction::Builtin(BuiltinFunction::Cbrt),
                args,
            } if args.len() == 1 => (args[0].clone(), 3u32),
            SymbolicExpr::Pow { base, exponent } => {
                let power = match exponent.as_ref() {
                    SymbolicExpr::Exact(power) => *power,
                    // base^n = t with a symbolic n: base = t^(1/n).
                    symbolic => {
                        self.add_condition(Condition::NonZero(symbolic.clone()))?;
                        let inverse =
                            util::div(util::one(), symbolic.clone(), self.budget, self.cancel)?;
                        let value = util::pow(target, inverse, self.budget, self.cancel)?;
                        let equation =
                            util::sub((**base).clone(), value, self.budget, self.cancel)?;
                        return self.solve_zero(&equation, variable, depth + 1);
                    }
                };
                let Some(root_kind) = u32::try_from(power.denominator_i128())
                    .ok()
                    .filter(|kind| *kind <= 12)
                else {
                    return Err(SymbolicError::Unsupported {
                        operation: "solve",
                        reason: "unsupported radical exponent".into(),
                    });
                };
                let numerator = util::integer(power.numerator_i128(), self.budget)?;
                let base = util::pow((**base).clone(), numerator, self.budget, self.cancel)?;
                (base, root_kind)
            }
            _ => {
                return Err(SymbolicError::Unsupported {
                    operation: "solve",
                    reason: "unsupported radical form".into(),
                });
            }
        };
        let target_power = util::pow(
            target.clone(),
            util::integer(i128::from(root_kind), self.budget)?,
            self.budget,
            self.cancel,
        )?;
        let squared_equation = util::sub(base, target_power, self.budget, self.cancel)?;
        if squared_equation.is_zero() {
            return Err(SymbolicError::Unsupported {
                operation: "solve",
                reason: "radical equation reduces to an identity with an infinite solution set"
                    .into(),
            });
        }
        let mut candidates = self.solve_zero(&squared_equation, variable, depth + 1)?;
        if candidates.is_empty() {
            return Ok(Vec::new());
        }
        let mut valid = Vec::new();
        for (candidate, multiplicity) in candidates.drain(..) {
            let target_at_candidate =
                util::substitute_var(&target, variable, &candidate, self.budget, self.cancel)?;
            if root_kind % 2 == 0 {
                // Principal square root equality sqrt(base) == target needs
                // target on the non-negative real branch.
                if let SymbolicExpr::Exact(value) = &target_at_candidate
                    && value.is_negative()
                {
                    continue;
                }
                if util::is_free_of(&target_at_candidate, variable)
                    && let Ok(number) = crate::numeric::evaluate_f64(&target_at_candidate)
                    && number < -1.0e-12
                {
                    continue;
                }
            }
            valid.push((candidate, multiplicity));
        }
        Ok(valid)
    }

    fn solve_transcendental(
        &mut self,
        expr: &SymbolicExpr,
        atom: &SymbolicExpr,
        variable: &Symbol,
        depth: usize,
    ) -> Result<Vec<(SymbolicExpr, u32)>, SymbolicError> {
        let SymbolicExpr::Call { function, args } = atom else {
            return Err(SymbolicError::Unsupported {
                operation: "solve",
                reason: "unsupported transcendental atom".into(),
            });
        };
        let is_lambert = |name: &Symbol| name.as_str() == "LambertW";
        let builtin = match function {
            SymbolicFunction::Builtin(builtin) => Some(*builtin),
            // Its inverse is w*exp(w).
            SymbolicFunction::Named(name) if is_lambert(name) => None,
            SymbolicFunction::Named(name) => {
                return Err(SymbolicError::Unsupported {
                    operation: "solve",
                    reason: format!("{name} has no known inverse"),
                });
            }
        };
        if args.len() != 1 {
            return Err(SymbolicError::Unsupported {
                operation: "solve",
                reason: "multivariate transcendental functions are not supported".into(),
            });
        }
        let temp = Symbol::new("__mc_transcendental");
        let replaced = util::replace_subexpr(
            expr,
            atom,
            &SymbolicExpr::Symbol(temp.clone()),
            self.budget,
            self.cancel,
        )?;
        if replaced.contains_symbol(variable) {
            return Err(SymbolicError::Unsupported {
                operation: "solve",
                reason: "mixed algebraic/transcendental equations are not supported".into(),
            });
        }
        // Any equation solvable in the atom itself, not only linear ones.
        let targets = self.solve_zero(&replaced, &temp, depth + 1)?;
        let argument = &args[0];
        let mut inverses = Vec::new();
        for (target, multiplicity) in &targets {
            let Some(builtin) = builtin else {
                inverses.push((self.formula("$w*exp($w)", &[("w", target)])?, *multiplicity));
                continue;
            };
            let values = inverse_values(builtin, target, self.modifier, self.budget, self.cancel)?;
            inverses.extend(values.into_iter().map(|value| (value, *multiplicity)));
        }
        let mut all_roots = Vec::new();
        for (inverse, multiplicity) in inverses {
            if let Some(builtin) = builtin
                && let Some(domain_condition) =
                    transcendental_domain_condition(builtin, argument, self.budget, self.cancel)?
            {
                self.add_condition(domain_condition)?;
            }
            let equation = util::sub(argument.clone(), inverse, self.budget, self.cancel)?;
            let roots = self.solve_zero(&equation, variable, depth + 1)?;
            all_roots.extend(
                roots
                    .into_iter()
                    .map(|(root, inner)| (root, inner.saturating_mul(multiplicity))),
            );
        }
        Ok(all_roots)
    }

    /// `x*exp(x) = c`, `exp(x) + x = c` and `x*ln(x) = c`, by Lambert's W.
    fn solve_with_lambert(
        &mut self,
        expr: &SymbolicExpr,
        variable: &Symbol,
        depth: usize,
    ) -> Result<Option<Vec<(SymbolicExpr, u32)>>, SymbolicError> {
        let (budget, cancel) = (self.budget, self.cancel);
        let mut atoms = Vec::new();
        collect_exponentials(expr, variable, &mut atoms);
        let temp = Symbol::new(format!("__mc_lambert{depth}"));
        let temp_expr = SymbolicExpr::Symbol(temp.clone());
        if let [atom] = atoms.as_slice() {
            // base^u = exp(u*ln(base))
            let exponent = match atom {
                SymbolicExpr::Pow { base, exponent } => {
                    self.formula("$u*ln($b)", &[("u", exponent), ("b", base)])?
                }
                SymbolicExpr::Call { args, .. } => args[0].clone(),
                _ => return Ok(None),
            };
            let Some((slope, offset)) = util::split_linear(&exponent, variable, budget, cancel)?
            else {
                return Ok(None);
            };
            let replaced = util::replace_subexpr(expr, atom, &temp_expr, budget, cancel)?;
            let solutions = crate::special::solve_with_lambert(
                &replaced,
                &temp,
                variable,
                (&slope, &offset),
                (budget, cancel),
            )?;
            return Ok(solutions.map(|found| found.into_iter().map(|root| (root, 1)).collect()));
        }
        // With x = exp(y) a logarithm of x turns into y.
        let variable_expr = SymbolicExpr::Symbol(variable.clone());
        let logarithm = util::builtin(BuiltinFunction::Ln, vec![variable_expr], budget, cancel)?;
        if !atoms.is_empty() || !contains_subexpr(expr, &logarithm) {
            return Ok(None);
        }
        let without = util::replace_subexpr(expr, &logarithm, &temp_expr, budget, cancel)?;
        let exponential = self.formula("exp($y)", &[("y", &temp_expr)])?;
        let equation = util::substitute_var(&without, variable, &exponential, budget, cancel)?;
        let Some(found) = self.solve_with_lambert(&equation, &temp, depth + 1)? else {
            return Ok(None);
        };
        let roots = found.into_iter().map(|(root, multiplicity)| {
            Ok((self.formula("exp($y)", &[("y", &root)])?, multiplicity))
        });
        roots.collect::<Result<_, SymbolicError>>().map(Some)
    }

    /// Equations polynomial in one exponential: `exp(2*x) - 3*exp(x) + 2`,
    /// `4^x = 2^x + 2`.
    fn solve_exponential(
        &mut self,
        expr: &SymbolicExpr,
        variable: &Symbol,
        depth: usize,
    ) -> Result<Option<Vec<(SymbolicExpr, u32)>>, SymbolicError> {
        let mut atoms = Vec::new();
        collect_exponentials(expr, variable, &mut atoms);
        if atoms.is_empty() {
            return Ok(None);
        }
        let (budget, cancel) = (self.budget, self.cancel);
        // Every atom is `base^(slope*x + offset)`; `exp` has no base entry.
        let mut parts = Vec::new();
        for atom in &atoms {
            let (base, exponent) = match atom {
                SymbolicExpr::Pow { base, exponent } => (Some((**base).clone()), &**exponent),
                SymbolicExpr::Call { args, .. } => (None, &args[0]),
                _ => return Ok(None),
            };
            let Some((slope, offset)) = util::split_linear(exponent, variable, budget, cancel)?
            else {
                return Ok(None);
            };
            parts.push((base, slope, offset));
        }
        let common_base = parts
            .iter()
            .map(|(base, _, _)| base.clone())
            .min_by_key(|base| match base {
                Some(SymbolicExpr::Exact(value)) => value.to_f64().map_or(i64::MAX, |v| v as i64),
                _ => i64::MAX,
            })
            .flatten();
        let reference = parts[0].1.clone();
        let mut ratios = Vec::new();
        for (base, slope, _) in &parts {
            let scale = match (base, &common_base) {
                (base, common) if base == common => ExactRational::one(),
                (Some(SymbolicExpr::Exact(base)), Some(SymbolicExpr::Exact(common))) => {
                    match exact_log(*base, *common, budget) {
                        Some(power) => ExactRational::integer_with_budget(power, budget)?,
                        None => return Ok(None),
                    }
                }
                _ => return Ok(None),
            };
            let ratio = util::div(slope.clone(), reference.clone(), budget, cancel)?;
            let SymbolicExpr::Exact(ratio) = util::tidy(&ratio, budget, cancel)? else {
                return Ok(None);
            };
            ratios.push(ratio.mul(scale, budget)?);
        }
        let denominator = ratios.iter().fold(1_i128, |lcm, ratio| {
            let (mut a, mut b) = (lcm, ratio.denominator_i128());
            while b != 0 {
                (a, b) = (b, a % b);
            }
            lcm / a * ratio.denominator_i128()
        });
        if denominator > 12 {
            return Ok(None);
        }
        // u = common_base^(reference*x/denominator)
        let u = Symbol::new("__mc_exponential");
        let u_expr = SymbolicExpr::Symbol(u.clone());
        let mut replaced = expr.clone();
        for ((atom, (base, _, offset)), ratio) in atoms.iter().zip(&parts).zip(&ratios) {
            let power = ratio.mul(ExactRational::new(denominator, 1)?, budget)?;
            let factor = match base {
                _ if offset.is_zero() => util::one(),
                Some(base) => util::pow(base.clone(), offset.clone(), budget, cancel)?,
                None => util::builtin(BuiltinFunction::Exp, vec![offset.clone()], budget, cancel)?,
            };
            let power = util::pow(u_expr.clone(), SymbolicExpr::Exact(power), budget, cancel)?;
            let value = util::mul(vec![factor, power], budget, cancel)?;
            replaced = util::replace_subexpr(&replaced, atom, &value, budget, cancel)?;
        }
        if replaced.contains_symbol(variable) {
            return Ok(None);
        }
        let mut roots = Vec::new();
        for (value, multiplicity) in self.solve_zero(&replaced, &u, depth + 1)? {
            if value.is_zero() {
                continue;
            }
            let exact = match (&value, &common_base) {
                (SymbolicExpr::Exact(value), Some(SymbolicExpr::Exact(base))) => {
                    exact_log(*value, *base, budget)
                }
                _ => None,
            };
            let mut log = match exact {
                Some(power) => util::integer(power, budget)?,
                None => {
                    let ln = |value: SymbolicExpr| {
                        util::builtin(BuiltinFunction::Ln, vec![value], budget, cancel)
                    };
                    match &common_base {
                        Some(base) => {
                            if !base.is_known_nonzero() {
                                self.add_condition(Condition::Positive(base.clone()))?;
                            }
                            util::div(ln(value)?, ln(base.clone())?, budget, cancel)?
                        }
                        None => ln(value)?,
                    }
                }
            };
            if self.modifier == SolveModifier::Fully {
                // The exponential has period 2*pi*i.
                let base = match &common_base {
                    Some(base) => base.clone(),
                    None => SymbolicExpr::Constant(Constant::E),
                };
                log = util::formula(
                    "$l + 2*pi*i*$n/ln($b)",
                    &[
                        ("l", &log),
                        ("b", &base),
                        ("n", &SymbolicExpr::Symbol(family_parameter())),
                    ],
                    budget,
                    cancel,
                )?;
            }
            if !reference.is_known_nonzero() {
                self.add_condition(Condition::NonZero(reference.clone()))?;
            }
            let scale = util::integer(denominator, budget)?;
            let root = util::formula(
                "$d*$l/$r",
                &[("d", &scale), ("l", &log), ("r", &reference)],
                budget,
                cancel,
            )?;
            roots.push((root, multiplicity));
        }
        Ok(Some(roots))
    }

    /// `ln(x) + ln(x - 1) = c` by multiplying the arguments.
    fn solve_logarithm_sum(
        &mut self,
        expr: &SymbolicExpr,
        variable: &Symbol,
        depth: usize,
    ) -> Result<Option<Vec<(SymbolicExpr, u32)>>, SymbolicError> {
        let SymbolicExpr::Add(terms) = expr else {
            return Ok(None);
        };
        let (budget, cancel) = (self.budget, self.cancel);
        let mut constant = Vec::new();
        let mut powers = Vec::new();
        for term in terms {
            if !term.contains_symbol(variable) {
                constant.push(term.clone());
                continue;
            }
            let (coefficient, call) = match term {
                SymbolicExpr::Mul(factors) => match factors.as_slice() {
                    [SymbolicExpr::Exact(value), call] if value.is_integer() => (*value, call),
                    _ => return Ok(None),
                },
                call => (ExactRational::one(), call),
            };
            let SymbolicExpr::Call {
                function: SymbolicFunction::Builtin(BuiltinFunction::Ln),
                args,
            } = call
            else {
                return Ok(None);
            };
            powers.push(util::pow(
                args[0].clone(),
                SymbolicExpr::Exact(coefficient),
                budget,
                cancel,
            )?);
        }
        if powers.len() < 2 {
            return Ok(None);
        }
        let product = util::mul(powers, budget, cancel)?;
        let target = util::neg(util::add(constant, budget, cancel)?, budget, cancel)?;
        let target = util::builtin(BuiltinFunction::Exp, vec![target], budget, cancel)?;
        let target = util::tidy(&target, budget, cancel)?;
        let equation = util::sub(product, target, budget, cancel)?;
        self.solve_zero(&equation, variable, depth + 1).map(Some)
    }

    /// `x` for `x*exp(-x)` when every term of a sum has the exponential, which
    /// is never zero.
    fn without_common_exponential(
        &self,
        expr: &SymbolicExpr,
        variable: &Symbol,
    ) -> Result<Option<SymbolicExpr>, SymbolicError> {
        let SymbolicExpr::Add(terms) = expr else {
            return Ok(None);
        };
        let is_exponential = |factor: &SymbolicExpr| match factor {
            SymbolicExpr::Call {
                function: SymbolicFunction::Builtin(BuiltinFunction::Exp),
                ..
            } => factor.contains_symbol(variable),
            SymbolicExpr::Pow { exponent, .. } => exponent.contains_symbol(variable),
            _ => false,
        };
        let factors = |term: &SymbolicExpr| -> Vec<SymbolicExpr> {
            util::flat_factors(term).into_iter().cloned().collect()
        };
        let Some(common) = factors(&terms[0]).into_iter().find(is_exponential) else {
            return Ok(None);
        };
        let mut rest = Vec::with_capacity(terms.len());
        for term in terms {
            let mut factors = factors(term);
            let Some(position) = factors.iter().position(|factor| *factor == common) else {
                return Ok(None);
            };
            factors.remove(position);
            rest.push(util::mul(factors, self.budget, self.cancel)?);
        }
        util::add(rest, self.budget, self.cancel).map(Some)
    }

    /// `a*sin(u) + b*cos(u) + c` as `cos(u - atan(a/b)) + c/r`, with
    /// `r = b*sqrt(1 + (a/b)^2)`.
    fn single_cosine(
        &self,
        expr: &SymbolicExpr,
        variable: &Symbol,
    ) -> Result<Option<SymbolicExpr>, SymbolicError> {
        let (budget, cancel) = (self.budget, self.cancel);
        let Some(SymbolicExpr::Call {
            function: SymbolicFunction::Builtin(BuiltinFunction::Sin | BuiltinFunction::Cos),
            args,
        }) = find_transcendental_atom(expr, variable)
        else {
            return Ok(None);
        };
        let names = ["__mc_sine", "__mc_cosine"].map(Symbol::new);
        let mut replaced = expr.clone();
        for (kind, name) in [BuiltinFunction::Sin, BuiltinFunction::Cos]
            .into_iter()
            .zip(&names)
        {
            let call = util::builtin(kind, args.clone(), budget, cancel)?;
            let name = SymbolicExpr::Symbol(name.clone());
            replaced = util::replace_subexpr(&replaced, &call, &name, budget, cancel)?;
        }
        let Some((sine, rest)) = util::split_linear(&replaced, &names[0], budget, cancel)? else {
            return Ok(None);
        };
        let Some((cosine, constant)) = util::split_linear(&rest, &names[1], budget, cancel)? else {
            return Ok(None);
        };
        let is_number = |value: &SymbolicExpr| {
            sampling::constant_real(value).is_some_and(|value| value.abs() > 1.0e-12)
        };
        if !is_number(&sine) || !is_number(&cosine) || !util::is_free_of(&constant, variable) {
            return Ok(None);
        }
        let shifted = util::formula(
            "cos($u - atan($a/$b)) + $c/($b*sqrt(1 + ($a/$b)^2))",
            &[
                ("u", &args[0]),
                ("a", &sine),
                ("b", &cosine),
                ("c", &constant),
            ],
            budget,
            cancel,
        )?;
        // `atan(1)` is `π/4`.
        util::tidy_or_keep(shifted, budget, cancel).map(Some)
    }

    /// Eliminate whichever of `sin(u)` and `cos(u)` only occurs squared.
    fn unify_sine_cosine(
        &self,
        expr: &SymbolicExpr,
        variable: &Symbol,
    ) -> Result<SymbolicExpr, SymbolicError> {
        let (budget, cancel) = (self.budget, self.cancel);
        let Some(SymbolicExpr::Call {
            function: SymbolicFunction::Builtin(BuiltinFunction::Sin | BuiltinFunction::Cos),
            args,
        }) = find_transcendental_atom(expr, variable)
        else {
            return Ok(expr.clone());
        };
        let call = |kind| util::builtin(kind, args.clone(), budget, cancel);
        let sin = call(BuiltinFunction::Sin)?;
        let cos = call(BuiltinFunction::Cos)?;
        for (removed, kept) in [(&cos, &sin), (&sin, &cos)] {
            let temp = Symbol::new("__mc_squared");
            let replaced = util::replace_subexpr(
                expr,
                removed,
                &SymbolicExpr::Symbol(temp.clone()),
                budget,
                cancel,
            )?;
            let Some(coefficients) = util::polynomial_coeffs(&replaced, &temp, 8, budget, cancel)?
            else {
                continue;
            };
            if coefficients.len() < 2 && !coefficients.contains_key(&2)
                || coefficients.keys().any(|power| power % 2 != 0)
                || !replaced.contains_symbol(variable)
            {
                continue;
            }
            let terms = coefficients
                .iter()
                .map(|(power, coefficient)| {
                    let half = util::integer(i128::from(power / 2), budget)?;
                    util::formula(
                        "$c*(1 - $k^2)^$m",
                        &[("c", coefficient), ("k", kept), ("m", &half)],
                        budget,
                        cancel,
                    )
                })
                .collect::<Result<Vec<_>, _>>()?;
            return util::add(terms, budget, cancel);
        }
        Ok(expr.clone())
    }
}

/// Exponentials `exp(..)` and `b^(..)` that depend on the variable.
fn contains_subexpr(expr: &SymbolicExpr, wanted: &SymbolicExpr) -> bool {
    if expr == wanted {
        return true;
    }
    match expr {
        SymbolicExpr::Add(children)
        | SymbolicExpr::Mul(children)
        | SymbolicExpr::Call { args: children, .. } => {
            children.iter().any(|child| contains_subexpr(child, wanted))
        }
        SymbolicExpr::Pow { base, exponent } => {
            contains_subexpr(base, wanted) || contains_subexpr(exponent, wanted)
        }
        _ => false,
    }
}

fn collect_exponentials(expr: &SymbolicExpr, variable: &Symbol, atoms: &mut Vec<SymbolicExpr>) {
    if !expr.contains_symbol(variable) {
        return;
    }
    match expr {
        SymbolicExpr::Call {
            function: SymbolicFunction::Builtin(BuiltinFunction::Exp),
            ..
        } => {
            if !atoms.contains(expr) {
                atoms.push(expr.clone());
            }
        }
        SymbolicExpr::Pow { base, exponent }
            if exponent.contains_symbol(variable) && !base.contains_symbol(variable) =>
        {
            if !atoms.contains(expr) {
                atoms.push(expr.clone());
            }
        }
        SymbolicExpr::Add(children)
        | SymbolicExpr::Mul(children)
        | SymbolicExpr::Call { args: children, .. } => {
            for child in children {
                collect_exponentials(child, variable, atoms);
            }
        }
        SymbolicExpr::Pow { base, .. } => collect_exponentials(base, variable, atoms),
        _ => {}
    }
}

/// Integer `k` with `base^k = value`, for positive rationals.
fn exact_log(value: ExactRational, base: ExactRational, budget: &SymbolicBudget) -> Option<i128> {
    if !value.is_positive() || !base.is_positive() || base.is_one() {
        return None;
    }
    let estimate = value.to_f64().ok()?.ln() / base.to_f64().ok()?.ln();
    let power = estimate.round();
    if (estimate - power).abs() > 1.0e-9 || power.abs() > 120.0 {
        return None;
    }
    (base.pow_i32(power as i32, budget).ok()? == value).then_some(power as i128)
}

fn transcendental_domain_condition(
    builtin: BuiltinFunction,
    argument: &SymbolicExpr,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
) -> Result<Option<Condition>, SymbolicError> {
    match builtin {
        BuiltinFunction::Ln | BuiltinFunction::Log10 | BuiltinFunction::Log2 => {
            Ok(Some(Condition::NonZero(argument.clone())))
        }
        BuiltinFunction::Tan | BuiltinFunction::Sec => {
            let cos = util::builtin(BuiltinFunction::Cos, vec![argument.clone()], budget, cancel)?;
            Ok(Some(Condition::NonZero(cos)))
        }
        BuiltinFunction::Cot | BuiltinFunction::Csc => {
            let sin = util::builtin(BuiltinFunction::Sin, vec![argument.clone()], budget, cancel)?;
            Ok(Some(Condition::NonZero(sin)))
        }
        BuiltinFunction::Atanh | BuiltinFunction::Acosh => Ok(Some(Condition::NonZero(util::sub(
            util::one(),
            util::pow(argument.clone(), util::integer(2, budget)?, budget, cancel)?,
            budget,
            cancel,
        )?))),
        _ => Ok(None),
    }
}

fn inverse_values(
    builtin: BuiltinFunction,
    target: &SymbolicExpr,
    modifier: SolveModifier,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
) -> Result<Vec<SymbolicExpr>, SymbolicError> {
    let call =
        |function: BuiltinFunction, arg: SymbolicExpr| -> Result<SymbolicExpr, SymbolicError> {
            util::builtin(function, vec![arg], budget, cancel)
        };
    let mut values = Vec::new();
    if modifier == SolveModifier::Fully {
        let families: &[&str] = match builtin {
            BuiltinFunction::Sin if target.is_zero() => &["pi*$n"],
            BuiltinFunction::Cos if target.is_zero() => &["pi/2 + pi*$n"],
            BuiltinFunction::Sin => &["asin($t) + 2*pi*$n", "pi - asin($t) + 2*pi*$n"],
            BuiltinFunction::Cos => &["acos($t) + 2*pi*$n", "-acos($t) + 2*pi*$n"],
            BuiltinFunction::Tan => &["atan($t) + pi*$n"],
            _ => &[],
        };
        if !families.is_empty() {
            let parameter = SymbolicExpr::Symbol(family_parameter());
            return families
                .iter()
                .map(|family| {
                    util::formula(family, &[("t", target), ("n", &parameter)], budget, cancel)
                })
                .collect();
        }
    }
    match builtin {
        BuiltinFunction::Abs => {
            if sampling::constant_real(target).is_some_and(|value| value < 0.0) {
                return Ok(Vec::new());
            }
            values.push(target.clone());
            if !target.is_zero() {
                values.push(util::neg(target.clone(), budget, cancel)?);
            }
        }
        BuiltinFunction::Exp => {
            if target.is_zero() {
                return Ok(Vec::new());
            }
            values.push(call(BuiltinFunction::Ln, target.clone())?);
        }
        BuiltinFunction::Ln => {
            values.push(call(BuiltinFunction::Exp, target.clone())?);
        }
        BuiltinFunction::Log10 => {
            let ten = util::integer(10, budget)?;
            values.push(util::pow(ten, target.clone(), budget, cancel)?);
        }
        BuiltinFunction::Log2 => {
            let two = util::integer(2, budget)?;
            values.push(util::pow(two, target.clone(), budget, cancel)?);
        }
        BuiltinFunction::Sin => {
            let principal = call(BuiltinFunction::Asin, target.clone())?;
            values.push(principal.clone());
            if modifier == SolveModifier::All {
                let pi = SymbolicExpr::Constant(Constant::Pi);
                values.push(util::sub(pi, principal, budget, cancel)?);
            }
        }
        BuiltinFunction::Cos => {
            let principal = call(BuiltinFunction::Acos, target.clone())?;
            values.push(principal.clone());
            if modifier == SolveModifier::All {
                values.push(util::neg(principal, budget, cancel)?);
            }
        }
        BuiltinFunction::Tan => {
            let principal = call(BuiltinFunction::Atan, target.clone())?;
            values.push(principal.clone());
            if modifier == SolveModifier::All {
                let pi = SymbolicExpr::Constant(Constant::Pi);
                values.push(util::add(vec![principal, pi], budget, cancel)?);
            }
        }
        BuiltinFunction::Cot => {
            let reciprocal = util::div(util::one(), target.clone(), budget, cancel)?;
            values.push(call(BuiltinFunction::Atan, reciprocal)?);
        }
        BuiltinFunction::Sec => {
            let reciprocal = util::div(util::one(), target.clone(), budget, cancel)?;
            values.push(call(BuiltinFunction::Acos, reciprocal)?);
        }
        BuiltinFunction::Csc => {
            let reciprocal = util::div(util::one(), target.clone(), budget, cancel)?;
            values.push(call(BuiltinFunction::Asin, reciprocal)?);
        }
        BuiltinFunction::Sinh => {
            values.push(call(BuiltinFunction::Asinh, target.clone())?);
        }
        BuiltinFunction::Cosh => {
            let principal = call(BuiltinFunction::Acosh, target.clone())?;
            values.push(principal.clone());
            if modifier == SolveModifier::All {
                values.push(util::neg(principal, budget, cancel)?);
            }
        }
        BuiltinFunction::Tanh => {
            values.push(call(BuiltinFunction::Atanh, target.clone())?);
        }
        BuiltinFunction::Asinh => {
            values.push(call(BuiltinFunction::Sinh, target.clone())?);
        }
        BuiltinFunction::Acosh => {
            values.push(call(BuiltinFunction::Cosh, target.clone())?);
        }
        BuiltinFunction::Atanh => {
            values.push(call(BuiltinFunction::Tanh, target.clone())?);
        }
        BuiltinFunction::Asin => {
            values.push(call(BuiltinFunction::Sin, target.clone())?);
        }
        BuiltinFunction::Acos => {
            values.push(call(BuiltinFunction::Cos, target.clone())?);
        }
        BuiltinFunction::Atan => {
            values.push(call(BuiltinFunction::Tan, target.clone())?);
        }
        _ => {
            return Err(SymbolicError::Unsupported {
                operation: "solve",
                reason: format!("{builtin} cannot be inverted by the solver"),
            });
        }
    }
    Ok(values)
}

fn find_radical_atom(expr: &SymbolicExpr, variable: &Symbol) -> Option<SymbolicExpr> {
    if !expr.contains_symbol(variable) {
        return None;
    }
    match expr {
        SymbolicExpr::Call {
            function: SymbolicFunction::Builtin(BuiltinFunction::Sqrt | BuiltinFunction::Cbrt),
            args,
        } if args.len() == 1 && args[0].contains_symbol(variable) => Some(expr.clone()),
        SymbolicExpr::Pow { base, exponent } => {
            if base.contains_symbol(variable)
                && !exponent.contains_symbol(variable)
                && !matches!(exponent.as_ref(), SymbolicExpr::Exact(value) if value.is_integer())
            {
                return Some(expr.clone());
            }
            find_radical_atom(base, variable).or_else(|| find_radical_atom(exponent, variable))
        }
        SymbolicExpr::Add(children) | SymbolicExpr::Mul(children) => {
            for child in children {
                if let Some(found) = find_radical_atom(child, variable) {
                    return Some(found);
                }
            }
            None
        }
        SymbolicExpr::Call { args, .. } => {
            for arg in args {
                if let Some(found) = find_radical_atom(arg, variable) {
                    return Some(found);
                }
            }
            None
        }
        SymbolicExpr::Quantity { magnitude, .. } => find_radical_atom(magnitude, variable),
        _ => None,
    }
}

fn find_transcendental_atom(expr: &SymbolicExpr, variable: &Symbol) -> Option<SymbolicExpr> {
    if !expr.contains_symbol(variable) {
        return None;
    }
    match expr {
        SymbolicExpr::Call {
            function: SymbolicFunction::Builtin(builtin),
            args,
        } if args.len() == 1
            && matches!(
                builtin,
                BuiltinFunction::Abs
                    | BuiltinFunction::Exp
                    | BuiltinFunction::Ln
                    | BuiltinFunction::Log10
                    | BuiltinFunction::Log2
                    | BuiltinFunction::Sin
                    | BuiltinFunction::Cos
                    | BuiltinFunction::Tan
                    | BuiltinFunction::Cot
                    | BuiltinFunction::Sec
                    | BuiltinFunction::Csc
                    | BuiltinFunction::Sinh
                    | BuiltinFunction::Cosh
                    | BuiltinFunction::Tanh
                    | BuiltinFunction::Asinh
                    | BuiltinFunction::Acosh
                    | BuiltinFunction::Atanh
                    | BuiltinFunction::Asin
                    | BuiltinFunction::Acos
                    | BuiltinFunction::Atan
            )
            && args[0].contains_symbol(variable) =>
        {
            Some(expr.clone())
        }
        SymbolicExpr::Call {
            function: SymbolicFunction::Named(name),
            args,
        } if args.len() == 1 && name.as_str() == "LambertW" => Some(expr.clone()),
        SymbolicExpr::Add(children) | SymbolicExpr::Mul(children) => {
            for child in children {
                if let Some(found) = find_transcendental_atom(child, variable) {
                    return Some(found);
                }
            }
            None
        }
        SymbolicExpr::Pow { base, exponent } => find_transcendental_atom(base, variable)
            .or_else(|| find_transcendental_atom(exponent, variable)),
        SymbolicExpr::Call { args, .. } => {
            for arg in args {
                if let Some(found) = find_transcendental_atom(arg, variable) {
                    return Some(found);
                }
            }
            None
        }
        SymbolicExpr::Quantity { magnitude, .. } => find_transcendental_atom(magnitude, variable),
        _ => None,
    }
}

pub(crate) fn split_rational_expression(
    expr: &SymbolicExpr,
    variable: &Symbol,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
) -> Result<Option<(SymbolicExpr, SymbolicExpr)>, SymbolicError> {
    checkpoint(cancel)?;
    if util::is_free_of(expr, variable) {
        return Ok(Some((expr.clone(), util::one())));
    }
    match expr {
        SymbolicExpr::Add(terms) => {
            let mut numerator = util::zero();
            let mut denominator = util::one();
            for term in terms {
                let Some((term_num, term_den)) =
                    split_rational_expression(term, variable, budget, cancel)?
                else {
                    return Ok(None);
                };
                let left = util::mul(vec![numerator, term_den.clone()], budget, cancel)?;
                let right = util::mul(vec![term_num, denominator.clone()], budget, cancel)?;
                numerator = util::add(vec![left, right], budget, cancel)?;
                denominator = util::mul(vec![denominator, term_den], budget, cancel)?;
            }
            Ok(Some((numerator, denominator)))
        }
        SymbolicExpr::Mul(factors) => {
            let mut numerator = util::one();
            let mut denominator = util::one();
            for factor in factors {
                let Some((factor_num, factor_den)) =
                    split_rational_expression(factor, variable, budget, cancel)?
                else {
                    return Ok(None);
                };
                numerator = util::mul(vec![numerator, factor_num], budget, cancel)?;
                denominator = util::mul(vec![denominator, factor_den], budget, cancel)?;
            }
            Ok(Some((numerator, denominator)))
        }
        SymbolicExpr::Pow { base, exponent } => {
            let SymbolicExpr::Exact(value) = exponent.as_ref() else {
                return Ok(None);
            };
            if !value.is_integer() {
                return Ok(None);
            }
            let Some(power) = value.as_integer().and_then(|raw| i32::try_from(raw).ok()) else {
                return Ok(None);
            };
            let magnitude = power.unsigned_abs();
            let (base_num, base_den) =
                match split_rational_expression(base, variable, budget, cancel)? {
                    Some(parts) => parts,
                    None => (base.as_ref().clone(), util::one()),
                };
            let num_power = util::pow(
                base_num,
                util::integer(i128::from(magnitude), budget)?,
                budget,
                cancel,
            )?;
            let den_power = util::pow(
                base_den,
                util::integer(i128::from(magnitude), budget)?,
                budget,
                cancel,
            )?;
            if power >= 0 {
                Ok(Some((num_power, den_power)))
            } else {
                Ok(Some((den_power, num_power)))
            }
        }
        SymbolicExpr::Call { .. } | SymbolicExpr::Quantity { .. } => {
            Ok(Some((expr.clone(), util::one())))
        }
        SymbolicExpr::Exact(_)
        | SymbolicExpr::Approx(_)
        | SymbolicExpr::Symbol(_)
        | SymbolicExpr::Constant(_) => Ok(Some((expr.clone(), util::one()))),
    }
}

fn principal_sqrt(
    arg: &SymbolicExpr,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
) -> Result<SymbolicExpr, SymbolicError> {
    if let SymbolicExpr::Exact(value) = arg
        && value.is_negative()
    {
        let positive = value.neg(budget)?;
        let root = util::sqrt(SymbolicExpr::Exact(positive), budget, cancel)?;
        return util::mul(
            vec![SymbolicExpr::Constant(Constant::ImaginaryUnit), root],
            budget,
            cancel,
        );
    }
    util::sqrt(arg.clone(), budget, cancel)
}

fn omega_expr(
    conjugate: bool,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
) -> Result<SymbolicExpr, SymbolicError> {
    let sqrt_three = util::sqrt(util::integer(3, budget)?, budget, cancel)?;
    let imaginary = util::mul(
        vec![SymbolicExpr::Constant(Constant::ImaginaryUnit), sqrt_three],
        budget,
        cancel,
    )?;
    let real = util::neg(util::one(), budget, cancel)?;
    let numerator = if conjugate {
        util::sub(real, imaginary, budget, cancel)?
    } else {
        util::add(vec![real, imaginary], budget, cancel)?
    };
    util::div(numerator, util::integer(2, budget)?, budget, cancel)
}

fn is_definitely_real(expr: &SymbolicExpr) -> bool {
    match expr {
        SymbolicExpr::Exact(_) | SymbolicExpr::Approx(_) => true,
        SymbolicExpr::Constant(Constant::Pi | Constant::E) => true,
        SymbolicExpr::Constant(Constant::ImaginaryUnit) => false,
        SymbolicExpr::Symbol(_) | SymbolicExpr::Quantity { .. } => true,
        SymbolicExpr::Add(terms) => terms.iter().all(is_definitely_real),
        SymbolicExpr::Mul(factors) => {
            // A product containing i is real only if the imaginary part cancels,
            // which the structural check conservatively rejects.
            factors.iter().all(is_definitely_real)
        }
        SymbolicExpr::Pow { base, exponent } => {
            if !is_definitely_real(base) || !is_definitely_real(exponent) {
                return false;
            }
            if let (SymbolicExpr::Exact(base_value), SymbolicExpr::Exact(exp_value)) =
                (base.as_ref(), exponent.as_ref())
                && base_value.is_negative()
                && !exp_value.is_integer()
            {
                return false;
            }
            true
        }
        SymbolicExpr::Call { function, args } => {
            let SymbolicFunction::Builtin(builtin) = function else {
                return true;
            };
            match builtin {
                BuiltinFunction::Sqrt => {
                    if let Some(SymbolicExpr::Exact(value)) = args.first() {
                        return !value.is_negative();
                    }
                    true
                }
                BuiltinFunction::Ln | BuiltinFunction::Log10 | BuiltinFunction::Log2 => {
                    if let Some(SymbolicExpr::Exact(value)) = args.first() {
                        return value.is_positive();
                    }
                    true
                }
                BuiltinFunction::Asin | BuiltinFunction::Acos => {
                    if let Some(SymbolicExpr::Exact(value)) = args.first() {
                        return value.numerator_i128().abs() <= value.denominator_i128();
                    }
                    true
                }
                BuiltinFunction::Acosh => {
                    if let Some(SymbolicExpr::Exact(value)) = args.first() {
                        return value.numerator_i128() >= value.denominator_i128();
                    }
                    true
                }
                BuiltinFunction::Atanh => {
                    if let Some(SymbolicExpr::Exact(value)) = args.first() {
                        return value.numerator_i128().abs() < value.denominator_i128();
                    }
                    true
                }
                _ => true,
            }
        }
    }
}

/// Solve a small system of equations for a set of variables.
pub(crate) fn solve_system_equations(
    equations: &[Equation],
    variables: &[Symbol],
    modifier: SolveModifier,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
) -> Result<SolveSystemResult, SymbolicError> {
    if equations.is_empty() || variables.is_empty() {
        return Err(SymbolicError::InvalidInput {
            message: "solve system requires at least one equation and one variable".into(),
        });
    }
    if variables.len() > budget.max_solve_degree as usize {
        return Err(SymbolicError::limit(
            LimitKind::SolveDegree,
            variables.len(),
            budget.max_solve_degree as usize,
        ));
    }
    let mut unique_variables = variables.to_vec();
    unique_variables.sort();
    unique_variables.dedup();
    if unique_variables.len() != variables.len() {
        return Err(SymbolicError::InvalidInput {
            message: "solve system variables must be distinct".into(),
        });
    }
    let mut residuals = Vec::with_capacity(equations.len());
    for equation in equations {
        let lhs = normalize_budgeted_cancel_ref(&equation.lhs, budget, cancel)?;
        let rhs = normalize_budgeted_cancel_ref(&equation.rhs, budget, cancel)?;
        let residual = util::sub(lhs, rhs, budget, cancel)?;
        if !residual.is_zero() {
            residuals.push(residual);
        }
    }
    if residuals.is_empty() {
        return Ok(SolveSystemResult::Identity {
            conditions: Vec::new(),
        });
    }
    let mut conditions = BTreeSet::new();
    let mut solutions = solve_system_recursive(
        &residuals,
        variables,
        modifier,
        budget,
        cancel,
        &mut conditions,
        0,
    )?;
    solutions.sort_by(|a, b| {
        for variable in variables {
            let left = a.get(variable);
            let right = b.get(variable);
            let ordering = left.cmp(&right);
            if ordering != std::cmp::Ordering::Equal {
                return ordering;
            }
        }
        std::cmp::Ordering::Equal
    });
    solutions.dedup();
    if solutions.is_empty() {
        return Ok(SolveSystemResult::NoSolution);
    }
    Ok(SolveSystemResult::Solutions {
        solutions,
        conditions: conditions.into_iter().collect(),
    })
}

fn solve_system_recursive(
    equations: &[SymbolicExpr],
    variables: &[Symbol],
    modifier: SolveModifier,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
    conditions: &mut BTreeSet<Condition>,
    depth: usize,
) -> Result<Vec<BTreeMap<Symbol, SymbolicExpr>>, SymbolicError> {
    if depth > variables.len().max(1) + 4 {
        return Err(SymbolicError::Unsupported {
            operation: "solve",
            reason: "system solve recursion depth exceeded".into(),
        });
    }
    checkpoint(cancel)?;
    if variables.is_empty() {
        for equation in equations {
            if !equation.is_zero() {
                let simplified = crate::rewrite::simplify_expression(
                    equation,
                    &AssumptionSet::default(),
                    budget,
                    false,
                    true,
                    cancel,
                )?;
                if !simplified.expr.is_zero() {
                    return Ok(Vec::new());
                }
            }
        }
        return Ok(vec![BTreeMap::new()]);
    }
    if variables.len() == 1 {
        let variable = &variables[0];
        let Some(first_equation) = equations.first() else {
            return Err(SymbolicError::Unsupported {
                operation: "solve",
                reason: "system is underdetermined".into(),
            });
        };
        let equation = Equation {
            lhs: first_equation.clone(),
            rhs: util::zero(),
        };
        let result = solve_equation(&equation, variable, modifier, budget, cancel)?;
        let mut valid = Vec::new();
        match result {
            SolveResult::Solutions {
                roots,
                conditions: root_conditions,
                ..
            } => {
                for condition in root_conditions {
                    conditions.insert(condition);
                }
                for root in roots {
                    let mut accepted = true;
                    for other in equations.iter().skip(1) {
                        let substituted =
                            util::substitute_var(other, variable, &root.value, budget, cancel)?;
                        let simplified = crate::rewrite::simplify_expression(
                            &substituted,
                            &AssumptionSet::default(),
                            budget,
                            false,
                            true,
                            cancel,
                        )?;
                        if !simplified.expr.is_zero() {
                            accepted = false;
                            break;
                        }
                    }
                    if accepted {
                        let mut assignment = BTreeMap::new();
                        assignment.insert(variable.clone(), root.value);
                        valid.push(assignment);
                    }
                }
            }
            SolveResult::NoSolution => return Ok(Vec::new()),
            SolveResult::Identity { conditions: extra } => {
                for condition in extra {
                    conditions.insert(condition);
                }
                if equations.len() > 1 {
                    return Err(SymbolicError::Unsupported {
                        operation: "solve",
                        reason: "system is underdetermined".into(),
                    });
                }
                return Err(SymbolicError::Unsupported {
                    operation: "solve",
                    reason: "system is underdetermined".into(),
                });
            }
        }
        return Ok(valid);
    }
    match try_linear_system(equations, variables, budget, cancel, conditions)? {
        LinearSystemOutcome::Unique(solution) => return Ok(vec![solution]),
        LinearSystemOutcome::Inconsistent => return Ok(Vec::new()),
        LinearSystemOutcome::Underdetermined => {
            return Err(SymbolicError::Unsupported {
                operation: "solve",
                reason: "linear system is underdetermined".into(),
            });
        }
        LinearSystemOutcome::NotLinear => {}
    }
    // Triangular substitution: find an equation linear in one variable with
    // coefficients free of the remaining system variables.
    for (equation_index, equation) in equations.iter().enumerate() {
        for variable in variables {
            let Some((slope, intercept)) = util::split_linear(equation, variable, budget, cancel)?
            else {
                continue;
            };
            if slope.is_zero() {
                continue;
            }
            if slope.contains_symbol(variable) {
                continue;
            }
            // Solve variable = -intercept / slope.
            if !slope.is_known_nonzero() {
                conditions.insert(Condition::NonZero(slope.clone()));
            }
            let value = util::div(util::neg(intercept, budget, cancel)?, slope, budget, cancel)?;
            let remaining_variables: Vec<Symbol> = variables
                .iter()
                .filter(|candidate| *candidate != variable)
                .cloned()
                .collect();
            let mut remaining_equations = Vec::new();
            for (index, other) in equations.iter().enumerate() {
                if index == equation_index {
                    continue;
                }
                let substituted = util::substitute_var(other, variable, &value, budget, cancel)?;
                if !substituted.is_zero() {
                    remaining_equations.push(substituted);
                }
            }
            if remaining_variables.is_empty() {
                // Verify all remaining equations are zero.
                for remaining in &remaining_equations {
                    if !remaining.is_zero() {
                        let depends = remaining
                            .symbols()
                            .iter()
                            .any(|symbol| variables.contains(symbol));
                        if !depends && !remaining.is_zero() {
                            // Might still evaluate to zero via simplify.
                            let simplified = crate::rewrite::simplify_expression(
                                remaining,
                                &AssumptionSet::default(),
                                budget,
                                false,
                                true,
                                cancel,
                            )?;
                            if !simplified.expr.is_zero() {
                                return Ok(Vec::new());
                            }
                        }
                    }
                }
                let mut assignment = BTreeMap::new();
                assignment.insert(variable.clone(), value);
                return Ok(vec![assignment]);
            }
            if remaining_equations.is_empty() {
                return Err(SymbolicError::Unsupported {
                    operation: "solve",
                    reason: "system is underdetermined".into(),
                });
            }
            let partial = solve_system_recursive(
                &remaining_equations,
                &remaining_variables,
                modifier,
                budget,
                cancel,
                conditions,
                depth + 1,
            )?;
            let mut combined = Vec::new();
            for mut assignment in partial {
                let mut resolved = value.clone();
                for (solved_variable, solved_value) in &assignment {
                    if resolved.contains_symbol(solved_variable) {
                        resolved = util::substitute_var(
                            &resolved,
                            solved_variable,
                            solved_value,
                            budget,
                            cancel,
                        )?;
                    }
                }
                assignment.insert(variable.clone(), resolved);
                combined.push(assignment);
            }
            return Ok(combined);
        }
    }
    Err(SymbolicError::Unsupported {
        operation: "solve",
        reason: "nonlinear system is not triangular or linear".into(),
    })
}

enum LinearSystemOutcome {
    NotLinear,
    Inconsistent,
    Underdetermined,
    Unique(BTreeMap<Symbol, SymbolicExpr>),
}

fn try_linear_system(
    equations: &[SymbolicExpr],
    variables: &[Symbol],
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
    conditions: &mut BTreeSet<Condition>,
) -> Result<LinearSystemOutcome, SymbolicError> {
    let n = variables.len();
    let mut rows: Vec<Vec<SymbolicExpr>> = Vec::with_capacity(equations.len());
    for equation in equations {
        checkpoint(cancel)?;
        let mut current = equation.clone();
        let mut row = Vec::with_capacity(n + 1);
        for variable in variables {
            let Some((slope, remainder)) = util::split_linear(&current, variable, budget, cancel)?
            else {
                return Ok(LinearSystemOutcome::NotLinear);
            };
            // The coefficient of each variable must be free of all system
            // variables for the system to be linear.
            if variables.iter().any(|check| slope.contains_symbol(check)) {
                return Ok(LinearSystemOutcome::NotLinear);
            }
            row.push(slope);
            current = remainder;
        }
        if variables.iter().any(|check| current.contains_symbol(check)) {
            return Ok(LinearSystemOutcome::NotLinear);
        }
        let rhs = util::neg(current, budget, cancel)?;
        row.push(rhs);
        rows.push(row);
    }
    let mut pivot_row = 0usize;
    let mut pivot_columns = Vec::new();
    for column in 0..n {
        let Some(found) = (pivot_row..rows.len()).find(|row| !rows[*row][column].is_zero()) else {
            continue;
        };
        if found != pivot_row {
            rows.swap(found, pivot_row);
        }
        let pivot = rows[pivot_row][column].clone();
        let pivot_inverse = util::div(util::one(), pivot, budget, cancel)?;
        // Symbolic coefficients only show that they cancel once simplified.
        rows[pivot_row][column] = util::one();
        for entry in rows[pivot_row].iter_mut().skip(column + 1) {
            let scaled = util::mul(vec![entry.clone(), pivot_inverse.clone()], budget, cancel)?;
            *entry = util::tidy(&scaled, budget, cancel)?;
        }
        for row_index in 0..rows.len() {
            if row_index == pivot_row {
                continue;
            }
            let factor = rows[row_index][column].clone();
            if factor.is_zero() {
                continue;
            }
            let pivot_snapshot = rows[pivot_row].clone();
            rows[row_index][column] = util::zero();
            for j in (column + 1)..=n {
                let product = util::mul(
                    vec![factor.clone(), pivot_snapshot[j].clone()],
                    budget,
                    cancel,
                )?;
                let difference = util::sub(rows[row_index][j].clone(), product, budget, cancel)?;
                rows[row_index][j] = util::tidy(&difference, budget, cancel)?;
            }
        }
        pivot_columns.push(column);
        pivot_row += 1;
        if pivot_row == rows.len() {
            break;
        }
    }
    for row in &rows {
        let all_zero = row[..n].iter().all(|entry| entry.is_zero());
        if all_zero && !row[n].is_zero() {
            return Ok(LinearSystemOutcome::Inconsistent);
        }
    }
    if pivot_columns.len() < n {
        return Ok(LinearSystemOutcome::Underdetermined);
    }
    let mut assignment = BTreeMap::new();
    for (column, variable) in variables.iter().enumerate() {
        let row = rows
            .iter()
            .find(|row| {
                row[column].is_one()
                    && row
                        .iter()
                        .take(n)
                        .enumerate()
                        .all(|(index, entry)| index == column || entry.is_zero())
            })
            .ok_or_else(|| SymbolicError::Unsupported {
                operation: "solve",
                reason: "linear system did not reach reduced row-echelon form".into(),
            })?;
        // Only what the solution divides by has to be nonzero; a vanishing
        // pivot on the way would merely have changed the elimination order.
        collect_divisors(&row[n], conditions);
        assignment.insert(variable.clone(), row[n].clone());
    }
    Ok(LinearSystemOutcome::Unique(assignment))
}

fn collect_divisors(expr: &SymbolicExpr, conditions: &mut BTreeSet<Condition>) {
    match expr {
        SymbolicExpr::Pow { base, exponent } => {
            if matches!(exponent.as_ref(), SymbolicExpr::Exact(value) if value.is_negative()) {
                let condition = Condition::NonZero((**base).clone());
                if !condition_is_trivial(&condition) {
                    conditions.insert(condition);
                }
            }
            collect_divisors(base, conditions);
        }
        SymbolicExpr::Add(children) | SymbolicExpr::Mul(children) => {
            for child in children {
                collect_divisors(child, conditions);
            }
        }
        _ => {}
    }
}
