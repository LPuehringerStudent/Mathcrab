//! Evaluation context, assumptions, definitions and command execution.

use std::collections::BTreeMap;

use mathcrab_units::Dimension;

use crate::assume::{
    AssumptionPredicate, AssumptionSet, Condition, Domain, Sign, SymbolAssumptions,
    parse_assumption_predicates,
};
use crate::calculus::{self, CalculusResult};
use crate::canonical::{normalize_budgeted_cancel, normalize_with_context};
use crate::command::{
    CombineKind, CommandResult, ExplicitResult, LimitDirection, LimitResult, SeriesResult,
    Simplification, SolveResult, SymbolicCommand,
};
use crate::error::{CancelFlag, NoCancel, SymbolicBudget, SymbolicError};
use crate::expansions;
use crate::expr::{Equation, Symbol, SymbolicExpr};
use crate::keywords;
use crate::limits;
use crate::parse::{parse_command_with_budget, parse_symbolic_with_budget};
use crate::rewrite::simplify_expression;
use crate::series;
use crate::solve::{self, SolveModifier, SolveSystemResult};
use crate::transform::{self, FourierFactors, RewriteTarget, TransformKind};

/// Symbolic evaluation context: assumptions, limits and definitions, with no
/// global mutable state.
#[derive(Debug, Clone)]
pub struct SymbolicContext {
    assumptions: AssumptionSet,
    limits: SymbolicBudget,
    units_in_symbolics: bool,
    definitions: BTreeMap<Symbol, SymbolicExpr>,
}

impl Default for SymbolicContext {
    fn default() -> Self {
        Self::new(SymbolicBudget::default())
    }
}

impl SymbolicContext {
    /// Create a context with the given operation budget and default
    /// assumptions (complex domain, units in symbolics enabled).
    pub fn new(limits: SymbolicBudget) -> Self {
        Self {
            assumptions: AssumptionSet::default(),
            limits,
            units_in_symbolics: true,
            definitions: BTreeMap::new(),
        }
    }

    /// Create a context with explicit assumptions and budget.
    pub fn with_assumptions(assumptions: AssumptionSet, limits: SymbolicBudget) -> Self {
        Self {
            assumptions,
            limits,
            units_in_symbolics: true,
            definitions: BTreeMap::new(),
        }
    }

    /// Configure whether declared symbol dimensions are injected into
    /// canonical expressions.
    pub fn with_units_in_symbolics(mut self, enabled: bool) -> Self {
        self.units_in_symbolics = enabled;
        self
    }

    /// Enable or disable dimensional symbol injection.
    pub fn set_units_in_symbolics(&mut self, enabled: bool) {
        self.units_in_symbolics = enabled;
    }

    /// Whether dimensional symbol injection is enabled.
    pub fn units_in_symbolics(&self) -> bool {
        self.units_in_symbolics
    }

    /// Current assumptions.
    pub fn assumptions(&self) -> &AssumptionSet {
        &self.assumptions
    }

    /// Current operation budget.
    pub fn limits(&self) -> &SymbolicBudget {
        &self.limits
    }

    /// Alias for [`SymbolicContext::limits`].
    pub fn budget(&self) -> &SymbolicBudget {
        &self.limits
    }

    /// Current symbol definitions used by `explicit`.
    pub fn definitions(&self) -> &BTreeMap<Symbol, SymbolicExpr> {
        &self.definitions
    }

    /// Store a canonical definition for a symbol.
    pub fn define(
        &mut self,
        symbol: &Symbol,
        definition: SymbolicExpr,
    ) -> Result<(), SymbolicError> {
        let normalized = normalize_with_context(
            &definition,
            &self.assumptions,
            self.units_in_symbolics,
            &self.limits,
            &NoCancel,
        )?;
        self.definitions.insert(symbol.clone(), normalized);
        Ok(())
    }

    /// Remove a symbol definition.
    pub fn clear_definition(&mut self, symbol: &Symbol) -> Option<SymbolicExpr> {
        self.definitions.remove(symbol)
    }

    /// Replace all definitions (values are canonicalized in context).
    pub fn with_definitions(
        mut self,
        definitions: BTreeMap<Symbol, SymbolicExpr>,
    ) -> Result<Self, SymbolicError> {
        for (symbol, expression) in definitions {
            self.define(&symbol, expression)?;
        }
        Ok(self)
    }

    /// Merge symbol assumptions, leaving the context unchanged on conflict.
    pub fn assume(
        &mut self,
        symbol: &Symbol,
        assumptions: SymbolAssumptions,
    ) -> Result<(), SymbolicError> {
        self.assumptions.add(symbol, assumptions)
    }

    /// Add a domain assumption.
    pub fn assume_domain(&mut self, symbol: &Symbol, domain: Domain) -> Result<(), SymbolicError> {
        self.assumptions.add_domain(symbol, domain)
    }

    /// Add a sign assumption.
    pub fn assume_sign(&mut self, symbol: &Symbol, sign: Sign) -> Result<(), SymbolicError> {
        self.assumptions.add_sign(symbol, sign)
    }

    /// Add a nonzero assumption.
    pub fn assume_nonzero(&mut self, symbol: &Symbol) -> Result<(), SymbolicError> {
        self.assumptions.add_nonzero(symbol)
    }

    /// Add a dimension assumption.
    pub fn assume_dimension(
        &mut self,
        symbol: &Symbol,
        dimension: Dimension,
    ) -> Result<(), SymbolicError> {
        self.assumptions.add_dimension(symbol, dimension)
    }

    /// Apply one parsed assumption predicate.
    pub fn assume_predicate(
        &mut self,
        predicate: &AssumptionPredicate,
    ) -> Result<(), SymbolicError> {
        self.assumptions.add_predicate(predicate)
    }

    /// Apply a list of predicates atomically.
    pub fn assume_predicates(
        &mut self,
        predicates: &[AssumptionPredicate],
    ) -> Result<(), SymbolicError> {
        let mut candidate = self.assumptions.clone();
        for predicate in predicates {
            candidate.add_predicate(predicate)?;
        }
        self.assumptions = candidate;
        Ok(())
    }

    /// Parse and apply comma-separated predicate text atomically.
    pub fn assume_str(&mut self, text: &str) -> Result<Vec<AssumptionPredicate>, SymbolicError> {
        let predicates = parse_assumption_predicates(text)?;
        self.assume_predicates(&predicates)?;
        Ok(predicates)
    }

    /// True when an expression is known real.
    pub fn is_real(&self, expr: &SymbolicExpr) -> bool {
        self.assumptions.is_real(expr)
    }

    /// True when an expression is known positive.
    pub fn is_positive(&self, expr: &SymbolicExpr) -> bool {
        self.assumptions.is_positive(expr)
    }

    /// True when an expression is known non-negative.
    pub fn is_nonnegative(&self, expr: &SymbolicExpr) -> bool {
        self.assumptions.is_nonnegative(expr)
    }

    /// True when an expression is known negative.
    pub fn is_negative(&self, expr: &SymbolicExpr) -> bool {
        self.assumptions.is_negative(expr)
    }

    /// True when an expression is known zero.
    pub fn is_zero(&self, expr: &SymbolicExpr) -> bool {
        self.assumptions.is_zero(expr)
    }

    /// True when an expression is known nonzero.
    pub fn is_nonzero(&self, expr: &SymbolicExpr) -> bool {
        self.assumptions.is_nonzero(expr)
    }

    /// True when an expression is known integer.
    pub fn is_integer(&self, expr: &SymbolicExpr) -> bool {
        self.assumptions.is_integer(expr)
    }

    /// Best-known sign of an expression.
    pub fn sign_of(&self, expr: &SymbolicExpr) -> Sign {
        self.assumptions.sign_of(expr)
    }

    /// Domain of a symbol.
    pub fn domain_of(&self, symbol: &Symbol) -> Domain {
        self.assumptions.domain_of_symbol(symbol)
    }

    /// Dimension of an expression, checking consistency.
    pub fn dimension_of(&self, expr: &SymbolicExpr) -> Result<Dimension, SymbolicError> {
        self.assumptions.dimension_of(expr)
    }

    /// True when a condition is discharged by the context assumptions.
    pub fn discharges(&self, condition: &Condition) -> bool {
        self.assumptions.discharges(condition)
    }

    /// Parse canonical expression text with the context budget.
    pub fn parse_expr(&self, input: &str) -> Result<SymbolicExpr, SymbolicError> {
        self.parse_expr_with_cancel(input, &NoCancel)
    }

    /// Parse canonical expression text with the context budget and cancellation.
    pub fn parse_expr_with_cancel(
        &self,
        input: &str,
        cancel: &dyn CancelFlag,
    ) -> Result<SymbolicExpr, SymbolicError> {
        let parsed = parse_symbolic_with_budget(input, &self.limits, cancel)?;
        self.canonicalize(&parsed, cancel)
    }

    /// Parse a symbolic command with the context budget.
    pub fn parse_command(
        &self,
        input: &str,
        cancel: &dyn CancelFlag,
    ) -> Result<SymbolicCommand, SymbolicError> {
        parse_command_with_budget(input, &self.limits, cancel)
    }

    /// Canonicalize an expression with context assumptions and units handling.
    pub fn canonicalize(
        &self,
        expr: &SymbolicExpr,
        cancel: &dyn CancelFlag,
    ) -> Result<SymbolicExpr, SymbolicError> {
        normalize_with_context(
            expr,
            &self.assumptions,
            self.units_in_symbolics,
            &self.limits,
            cancel,
        )
    }

    /// Simplify an expression and return it with sorted side conditions.
    pub fn simplify(
        &self,
        expr: &SymbolicExpr,
        cancel: &dyn CancelFlag,
    ) -> Result<Simplification, SymbolicError> {
        simplify_expression(
            expr,
            &self.assumptions,
            &self.limits,
            self.units_in_symbolics,
            false,
            cancel,
        )
    }

    /// Simplify with the `max` modifier: enables extra conditional branch
    /// identities (for example `sqrt(x^2) -> abs(x)` with `Real(x)`).
    pub fn simplify_max(
        &self,
        expr: &SymbolicExpr,
        cancel: &dyn CancelFlag,
    ) -> Result<Simplification, SymbolicError> {
        simplify_expression(
            expr,
            &self.assumptions,
            &self.limits,
            self.units_in_symbolics,
            true,
            cancel,
        )
    }

    /// Expand products and integer powers.
    pub fn expand(
        &self,
        expr: &SymbolicExpr,
        cancel: &dyn CancelFlag,
    ) -> Result<SymbolicExpr, SymbolicError> {
        let canonical = self.canonicalize(expr, cancel)?;
        let expanded = keywords::expand_expression(&canonical, &self.limits, cancel)?;
        normalize_budgeted_cancel(expanded, &self.limits, cancel)
    }

    /// Factor a polynomial or rational function over the rationals.
    pub fn factor(
        &self,
        expr: &SymbolicExpr,
        cancel: &dyn CancelFlag,
    ) -> Result<SymbolicExpr, SymbolicError> {
        let canonical = self.canonicalize(expr, cancel)?;
        keywords::factor_expression(&canonical, &self.limits, cancel)
    }

    /// Factor a polynomial or rational function over the rationals extended by
    /// `roots`, such as `sqrt(2)` or `i`.
    pub fn factor_over(
        &self,
        expr: &SymbolicExpr,
        roots: &[SymbolicExpr],
        cancel: &dyn CancelFlag,
    ) -> Result<SymbolicExpr, SymbolicError> {
        let canonical = self.canonicalize(expr, cancel)?;
        let roots = roots
            .iter()
            .map(|root| self.canonicalize(root, cancel))
            .collect::<Result<Vec<_>, _>>()?;
        crate::factor_over::factor_over_roots(&canonical, &roots, &self.limits, cancel)
    }

    /// Factor a polynomial or rational function by its real roots, or by all
    /// of its roots, in decimals.
    pub fn factor_in_decimals(
        &self,
        expr: &SymbolicExpr,
        complex: bool,
        cancel: &dyn CancelFlag,
    ) -> Result<SymbolicExpr, SymbolicError> {
        let canonical = self.canonicalize(expr, cancel)?;
        crate::factor_over::factor_in_decimals(&canonical, complex, &self.limits, cancel)
    }

    /// Collect terms by powers of `variable` (or the first free symbol).
    pub fn collect(
        &self,
        expr: &SymbolicExpr,
        variable: Option<&Symbol>,
        cancel: &dyn CancelFlag,
    ) -> Result<SymbolicExpr, SymbolicError> {
        let canonical = self.canonicalize(expr, cancel)?;
        keywords::collect_expression(&canonical, variable, &self.limits, cancel)
    }

    /// Polynomial coefficients in ascending powers of `variable`.
    pub fn coeffs(
        &self,
        expr: &SymbolicExpr,
        variable: Option<&Symbol>,
        cancel: &dyn CancelFlag,
    ) -> Result<Vec<SymbolicExpr>, SymbolicError> {
        let canonical = self.canonicalize(expr, cancel)?;
        keywords::coeffs_expression(&canonical, variable, &self.limits, cancel)
    }

    /// Substitute one or more `lhs = rhs` replacements sequentially.
    pub fn substitute(
        &self,
        expr: &SymbolicExpr,
        replacements: &[(SymbolicExpr, SymbolicExpr)],
        cancel: &dyn CancelFlag,
    ) -> Result<SymbolicExpr, SymbolicError> {
        let canonical = self.canonicalize(expr, cancel)?;
        keywords::substitute_expression(canonical, replacements, &self.limits, cancel)
    }

    /// Partial fraction decomposition over the rationals.
    pub fn parfrac(
        &self,
        expr: &SymbolicExpr,
        variable: &Symbol,
        cancel: &dyn CancelFlag,
    ) -> Result<SymbolicExpr, SymbolicError> {
        let canonical = self.canonicalize(expr, cancel)?;
        keywords::parfrac_expression(&canonical, variable, &self.limits, cancel)
    }

    /// Combine logarithms, exponentials or trigonometric products.
    pub fn combine(
        &self,
        expr: &SymbolicExpr,
        kind: CombineKind,
        cancel: &dyn CancelFlag,
    ) -> Result<Simplification, SymbolicError> {
        let canonical = self.canonicalize(expr, cancel)?;
        keywords::combine_expression(&canonical, kind, &self.assumptions, &self.limits, cancel)
    }

    /// Convert exact values to approximate `f64` values, optionally rounding
    /// to a number of significant decimal digits.
    pub fn float(
        &self,
        expr: &SymbolicExpr,
        digits: Option<u32>,
        cancel: &dyn CancelFlag,
    ) -> Result<SymbolicExpr, SymbolicError> {
        let canonical = self.canonicalize(expr, cancel)?;
        keywords::float_expression(&canonical, digits, &self.limits, cancel)
    }

    /// Substitute stored definitions step-by-step (`explicit` keyword).
    pub fn explicit(
        &self,
        expr: &SymbolicExpr,
        variables: &[Symbol],
        cancel: &dyn CancelFlag,
    ) -> Result<ExplicitResult, SymbolicError> {
        let canonical = self.canonicalize(expr, cancel)?;
        keywords::explicit_expression(
            canonical,
            variables,
            &self.definitions,
            &self.limits,
            cancel,
        )
    }

    /// Substitute caller-provided definitions step-by-step (`explicit`).
    pub fn explicit_with_definitions(
        &self,
        expr: &SymbolicExpr,
        variables: &[Symbol],
        definitions: &BTreeMap<Symbol, SymbolicExpr>,
        cancel: &dyn CancelFlag,
    ) -> Result<ExplicitResult, SymbolicError> {
        let canonical = self.canonicalize(expr, cancel)?;
        let mut normalized_definitions = BTreeMap::new();
        for (symbol, definition) in definitions {
            normalized_definitions.insert(symbol.clone(), self.canonicalize(definition, cancel)?);
        }
        keywords::explicit_expression(
            canonical,
            variables,
            &normalized_definitions,
            &self.limits,
            cancel,
        )
    }

    /// Solve an equation for one variable using the default modifier.
    pub fn solve(
        &self,
        equation: &Equation,
        variable: &Symbol,
        cancel: &dyn CancelFlag,
    ) -> Result<SolveResult, SymbolicError> {
        self.solve_with_modifier(equation, variable, SolveModifier::Default, cancel)
    }

    /// Solve an equation for one variable with an explicit solve modifier.
    pub fn solve_with_modifier(
        &self,
        equation: &Equation,
        variable: &Symbol,
        modifier: SolveModifier,
        cancel: &dyn CancelFlag,
    ) -> Result<SolveResult, SymbolicError> {
        solve::solve_equation(equation, variable, modifier, &self.limits, cancel)
    }

    /// Drop the solutions of `unknown` that break an assumption about it.
    ///
    /// A periodic family between two assumed bounds is replaced by its members
    /// there. A solution with other parameters stays unless no value of them
    /// makes it fit.
    pub fn admissible_solutions(
        &self,
        unknown: &Symbol,
        values: Vec<SymbolicExpr>,
        cancel: &dyn CancelFlag,
    ) -> Result<Vec<SymbolicExpr>, SymbolicError> {
        if self.assumptions.is_empty() {
            return Ok(values);
        }
        let family = solve::family_parameter();
        let mut kept: Vec<SymbolicExpr> = Vec::new();
        for value in values {
            let found = if value.contains_symbol(&family)
                && let Some(members) =
                    self.assumptions
                        .members(unknown, &value, &family, &self.limits, cancel)?
            {
                members
            } else if self.admits(&[(unknown.clone(), value.clone())], cancel)? {
                vec![value]
            } else {
                Vec::new()
            };
            for value in found {
                if !kept.contains(&value) {
                    kept.push(value);
                }
            }
        }
        Ok(kept)
    }

    /// Whether every symbol can have the value given for it at the same time,
    /// under the assumptions on the symbols and on the parameters of the
    /// values. Only a certain contradiction counts.
    pub fn admits(
        &self,
        values: &[(Symbol, SymbolicExpr)],
        cancel: &dyn CancelFlag,
    ) -> Result<bool, SymbolicError> {
        let family = solve::family_parameter();
        self.assumptions
            .admits(values, &family, &self.limits, cancel)
    }

    /// Solve a small linear or triangular polynomial system.
    pub fn solve_system(
        &self,
        equations: &[Equation],
        variables: &[Symbol],
        modifier: SolveModifier,
        cancel: &dyn CancelFlag,
    ) -> Result<SolveSystemResult, SymbolicError> {
        solve::solve_system_equations(equations, variables, modifier, &self.limits, cancel)
    }

    /// Differentiate an expression `order` times.
    pub fn differentiate(
        &self,
        expr: &SymbolicExpr,
        variable: &Symbol,
        order: u32,
        cancel: &dyn CancelFlag,
    ) -> Result<SymbolicExpr, SymbolicError> {
        Ok(self
            .differentiate_detailed(expr, variable, order, cancel)?
            .expr)
    }

    /// Differentiate an expression and return side conditions.
    pub fn differentiate_detailed(
        &self,
        expr: &SymbolicExpr,
        variable: &Symbol,
        order: u32,
        cancel: &dyn CancelFlag,
    ) -> Result<CalculusResult, SymbolicError> {
        let canonical = self.canonicalize(expr, cancel)?;
        calculus::differentiate_expression(&canonical, variable, order, &self.limits, cancel)
    }

    /// Integrate an expression indefinitely or over a definite interval.
    pub fn integrate(
        &self,
        expr: &SymbolicExpr,
        variable: &Symbol,
        lower: Option<&SymbolicExpr>,
        upper: Option<&SymbolicExpr>,
        cancel: &dyn CancelFlag,
    ) -> Result<SymbolicExpr, SymbolicError> {
        Ok(self
            .integrate_detailed(expr, variable, lower, upper, cancel)?
            .expr)
    }

    /// Integrate an expression and return side conditions.
    pub fn integrate_detailed(
        &self,
        expr: &SymbolicExpr,
        variable: &Symbol,
        lower: Option<&SymbolicExpr>,
        upper: Option<&SymbolicExpr>,
        cancel: &dyn CancelFlag,
    ) -> Result<CalculusResult, SymbolicError> {
        let canonical = self.canonicalize(expr, cancel)?;
        let lower = lower
            .map(|value| self.canonicalize(value, cancel))
            .transpose()?;
        let upper = upper
            .map(|value| self.canonicalize(value, cancel))
            .transpose()?;
        calculus::integrate_expression(
            &canonical,
            variable,
            lower.as_ref(),
            upper.as_ref(),
            (&self.assumptions, &self.limits),
            cancel,
        )
    }

    /// Cauchy principal value of a definite integral: the poles of the
    /// integrand are left out symmetrically.
    pub fn principal_value(
        &self,
        expr: &SymbolicExpr,
        variable: &Symbol,
        (lower, upper): (&SymbolicExpr, &SymbolicExpr),
        cancel: &dyn CancelFlag,
    ) -> Result<SymbolicExpr, SymbolicError> {
        calculus::principal_value(
            &self.canonicalize(expr, cancel)?,
            variable,
            (
                &self.canonicalize(lower, cancel)?,
                &self.canonicalize(upper, cancel)?,
            ),
            (&self.assumptions, &self.limits),
            cancel,
        )
    }

    /// Shorten a computed result for display: exact special values, collected
    /// exponentials and roots, and the shorter of the factored and expanded
    /// forms. The value is unchanged wherever the input is defined.
    pub fn present(
        &self,
        expr: &SymbolicExpr,
        cancel: &dyn CancelFlag,
    ) -> Result<SymbolicExpr, SymbolicError> {
        crate::present::tidy(expr, &self.limits, cancel)
    }

    /// Compute a truncated Taylor/Laurent series around a point.
    pub fn series(
        &self,
        expr: &SymbolicExpr,
        variable: &Symbol,
        point: &SymbolicExpr,
        order: u32,
        cancel: &dyn CancelFlag,
    ) -> Result<SeriesResult, SymbolicError> {
        let canonical = self.canonicalize(expr, cancel)?;
        let point = self.canonicalize(point, cancel)?;
        series::series_expression(&canonical, variable, &point, order, &self.limits, cancel)
    }

    /// Series around a point with `terms` powers, counted from the first one
    /// that occurs: two terms of `sin(x)^2` reach up to `x^3`.
    pub fn series_terms(
        &self,
        expr: &SymbolicExpr,
        variable: &Symbol,
        point: &SymbolicExpr,
        terms: u32,
        cancel: &dyn CancelFlag,
    ) -> Result<SymbolicExpr, SymbolicError> {
        let canonical = self.canonicalize(expr, cancel)?;
        let point = self.canonicalize(point, cancel)?;
        expansions::leading_terms(&canonical, variable, &point, terms, &self.limits, cancel)
    }

    /// Series in several variables around a point, up to the total degree
    /// `degree`.
    pub fn series_in_several(
        &self,
        expr: &SymbolicExpr,
        at: &[(Symbol, SymbolicExpr)],
        degree: u32,
        cancel: &dyn CancelFlag,
    ) -> Result<SymbolicExpr, SymbolicError> {
        let canonical = self.canonicalize(expr, cancel)?;
        let at = at
            .iter()
            .map(|(variable, point)| Ok((variable.clone(), self.canonicalize(point, cancel)?)))
            .collect::<Result<Vec<_>, SymbolicError>>()?;
        expansions::multivariate(&canonical, &at, degree, &self.limits, cancel)
    }

    /// Compute a limit from the left, right or both sides.
    pub fn limit(
        &self,
        expr: &SymbolicExpr,
        variable: &Symbol,
        point: &SymbolicExpr,
        direction: LimitDirection,
        cancel: &dyn CancelFlag,
    ) -> Result<LimitResult, SymbolicError> {
        let canonical = self.canonicalize(expr, cancel)?;
        let point = self.canonicalize(point, cancel)?;
        limits::limit_expression(
            &canonical,
            variable,
            &point,
            direction,
            (&self.assumptions, &self.limits),
            cancel,
        )
    }

    /// Rewrite an expression into a target function or complex form family.
    pub fn rewrite(
        &self,
        expr: &SymbolicExpr,
        target: RewriteTarget,
        cancel: &dyn CancelFlag,
    ) -> Result<SymbolicExpr, SymbolicError> {
        let canonical = self.canonicalize(expr, cancel)?;
        transform::rewrite_expression(&canonical, target, &self.limits, cancel)
    }

    /// Expand a rational expression as a nested continued fraction.
    pub fn continued_fraction(
        &self,
        expr: &SymbolicExpr,
        variable: Option<&Symbol>,
        terms: Option<u32>,
        cancel: &dyn CancelFlag,
    ) -> Result<SymbolicExpr, SymbolicError> {
        let canonical = self.canonicalize(expr, cancel)?;
        transform::continued_fraction_expression(&canonical, variable, terms, &self.limits, cancel)
    }

    /// Partial quotients of a number, as many as `digits` decimals determine,
    /// with the nested fraction. `None` when `expr` is not a real number.
    pub fn number_fraction(
        &self,
        expr: &SymbolicExpr,
        digits: u32,
        cancel: &dyn CancelFlag,
    ) -> Result<Option<(Vec<i128>, SymbolicExpr)>, SymbolicError> {
        let canonical = self.canonicalize(expr, cancel)?;
        let Some(quotients) = expansions::quotients_of_number(&canonical, digits, cancel)? else {
            return Ok(None);
        };
        let nested = expansions::nested_number(&quotients)?;
        Ok(Some((quotients, nested)))
    }

    /// Continued fraction `b0 + x^k1/(b1 + x^k2/(b2 + ...))` of a function at
    /// zero, as pairs of `b` and the exponent behind it, with the nested
    /// fraction. The exponents add up to less than `order`.
    #[allow(clippy::type_complexity)]
    pub fn function_fraction(
        &self,
        expr: &SymbolicExpr,
        variable: &Symbol,
        order: u32,
        cancel: &dyn CancelFlag,
    ) -> Result<(Vec<(SymbolicExpr, Option<i32>)>, SymbolicExpr), SymbolicError> {
        let canonical = self.canonicalize(expr, cancel)?;
        let rows =
            expansions::fraction_of_function(&canonical, variable, order, &self.limits, cancel)?;
        let nested = expansions::nested_function(&rows, variable, &self.limits, cancel)?;
        Ok((rows, nested))
    }

    /// Apply an integral transform family.
    pub fn transform(
        &self,
        expr: &SymbolicExpr,
        kind: TransformKind,
        source: &Symbol,
        target: &Symbol,
        cancel: &dyn CancelFlag,
    ) -> Result<SymbolicExpr, SymbolicError> {
        let canonical = self.canonicalize(expr, cancel)?;
        transform::transform_expression(
            &canonical,
            kind,
            (source, target),
            (&self.assumptions, &self.limits),
            cancel,
        )
    }

    /// Fourier transform, or its inverse, as `a*∫ f(t)*exp(i*b*w*t) dt` with
    /// the given factors `a` and `b`.
    pub fn fourier(
        &self,
        expr: &SymbolicExpr,
        inverse: bool,
        (source, target): (&Symbol, &Symbol),
        factors: &FourierFactors,
        cancel: &dyn CancelFlag,
    ) -> Result<SymbolicExpr, SymbolicError> {
        let kind = if inverse {
            TransformKind::InverseFourier
        } else {
            TransformKind::Fourier
        };
        let limits = (&self.assumptions, &self.limits);
        let direct = || {
            let table = self.transform(expr, kind, source, target, cancel)?;
            transform::with_factors(&table, inverse, target, factors, limits, cancel)
        };
        // The tables are written for the other sign in the exponent. Mirroring
        // the input or the result comes to the same, but only one of them may
        // be in the table, and the first choice has the simpler form.
        let mirrored = || {
            let mirrored = transform::mirrored(expr, inverse, source, factors, limits, cancel)?;
            let Some((expr, factors)) = mirrored else {
                return direct();
            };
            let table = self.transform(&expr, kind, source, target, cancel)?;
            transform::with_factors(&table, inverse, target, &factors, limits, cancel)
        };
        let first = if inverse { mirrored() } else { direct() };
        match first {
            Err(SymbolicError::Unsupported { .. }) if inverse => direct(),
            Err(error @ SymbolicError::Unsupported { .. }) => mirrored().map_err(|_| error),
            result => result,
        }
    }

    /// Execute a parsed symbolic command.
    pub fn execute(
        &mut self,
        command: &SymbolicCommand,
        cancel: &dyn CancelFlag,
    ) -> Result<CommandResult, SymbolicError> {
        match command {
            SymbolicCommand::Simplify(expr) => {
                Ok(CommandResult::Simplified(self.simplify(expr, cancel)?))
            }
            SymbolicCommand::SimplifyMax(expr) => {
                Ok(CommandResult::Simplified(self.simplify_max(expr, cancel)?))
            }
            SymbolicCommand::Expand(expr) => {
                Ok(CommandResult::Expanded(self.expand(expr, cancel)?))
            }
            SymbolicCommand::Factor(expr) => {
                Ok(CommandResult::Factored(self.factor(expr, cancel)?))
            }
            SymbolicCommand::Collect { expr, variable } => Ok(CommandResult::Collected(
                self.collect(expr, variable.as_ref(), cancel)?,
            )),
            SymbolicCommand::Coeffs { expr, variable } => Ok(CommandResult::Coefficients(
                self.coeffs(expr, variable.as_ref(), cancel)?,
            )),
            SymbolicCommand::Substitute { expr, replacements } => Ok(CommandResult::Substituted(
                self.substitute(expr, replacements, cancel)?,
            )),
            SymbolicCommand::Parfrac { expr, variable } => Ok(CommandResult::PartialFractions(
                self.parfrac(expr, variable, cancel)?,
            )),
            SymbolicCommand::Combine { expr, kind } => {
                Ok(CommandResult::Combined(self.combine(expr, *kind, cancel)?))
            }
            SymbolicCommand::Float { expr, digits } => Ok(CommandResult::Approximated(
                self.float(expr, *digits, cancel)?,
            )),
            SymbolicCommand::Explicit { expr, variables } => Ok(CommandResult::Explicit(
                self.explicit(expr, variables, cancel)?,
            )),
            SymbolicCommand::Assume { predicates } => {
                self.assume_predicates(predicates)?;
                Ok(CommandResult::Assumptions(predicates.clone()))
            }
            SymbolicCommand::Solve { equation, variable } => Ok(CommandResult::Solved(
                self.solve(equation, variable, cancel)?,
            )),
            SymbolicCommand::SolveWithModifier {
                equation,
                variable,
                modifier,
            } => Ok(CommandResult::Solved(
                self.solve_with_modifier(equation, variable, *modifier, cancel)?,
            )),
            SymbolicCommand::SolveSystem {
                equations,
                variables,
                modifier,
            } => Ok(CommandResult::SolvedSystem(
                self.solve_system(equations, variables, *modifier, cancel)?,
            )),
            SymbolicCommand::Differentiate {
                expr,
                variable,
                order,
            } => Ok(CommandResult::Differentiated(
                self.differentiate(expr, variable, *order, cancel)?,
            )),
            SymbolicCommand::Integrate {
                expr,
                variable,
                lower,
                upper,
            } => Ok(CommandResult::Integrated(self.integrate(
                expr,
                variable,
                lower.as_ref(),
                upper.as_ref(),
                cancel,
            )?)),
            SymbolicCommand::Series {
                expr,
                variable,
                point,
                order,
            } => Ok(CommandResult::Series(
                self.series(expr, variable, point, *order, cancel)?,
            )),
            SymbolicCommand::Limit {
                expr,
                variable,
                point,
                direction,
            } => Ok(CommandResult::Limit(
                self.limit(expr, variable, point, *direction, cancel)?,
            )),
            SymbolicCommand::Rewrite { expr, target } => Ok(CommandResult::Rewritten(
                self.rewrite(expr, *target, cancel)?,
            )),
            SymbolicCommand::ContinuedFraction {
                expr,
                variable,
                terms,
            } => Ok(CommandResult::ContinuedFraction(self.continued_fraction(
                expr,
                variable.as_ref(),
                *terms,
                cancel,
            )?)),
            SymbolicCommand::Transform {
                kind,
                expr,
                source,
                target,
            } => Ok(CommandResult::Transformed(
                self.transform(expr, *kind, source, target, cancel)?,
            )),
        }
    }
}

/// The staged symbolic operation surface from RFC 0004.
///
/// Algebraic, calculus, series, limit and solving methods are implemented in
/// WP-29 and WP-30.
pub trait SymbolicOps {
    /// Simplify an expression and report side conditions.
    fn simplify(
        &self,
        expr: &SymbolicExpr,
        cancel: &dyn CancelFlag,
    ) -> Result<Simplification, SymbolicError>;
    /// Expand an expression.
    fn expand(
        &self,
        expr: &SymbolicExpr,
        cancel: &dyn CancelFlag,
    ) -> Result<SymbolicExpr, SymbolicError>;
    /// Solve one equation in one variable.
    fn solve(
        &self,
        equation: &Equation,
        variable: &Symbol,
        cancel: &dyn CancelFlag,
    ) -> Result<SolveResult, SymbolicError>;
    /// Differentiate an expression.
    fn differentiate(
        &self,
        expr: &SymbolicExpr,
        variable: &Symbol,
        order: u32,
        cancel: &dyn CancelFlag,
    ) -> Result<SymbolicExpr, SymbolicError>;
    /// Integrate an expression.
    fn integrate(
        &self,
        expr: &SymbolicExpr,
        variable: &Symbol,
        lower: Option<&SymbolicExpr>,
        upper: Option<&SymbolicExpr>,
        cancel: &dyn CancelFlag,
    ) -> Result<SymbolicExpr, SymbolicError>;
    /// Compute a truncated series.
    fn series(
        &self,
        expr: &SymbolicExpr,
        variable: &Symbol,
        point: &SymbolicExpr,
        order: u32,
        cancel: &dyn CancelFlag,
    ) -> Result<SeriesResult, SymbolicError>;
    /// Compute a limit.
    fn limit(
        &self,
        expr: &SymbolicExpr,
        variable: &Symbol,
        point: &SymbolicExpr,
        direction: LimitDirection,
        cancel: &dyn CancelFlag,
    ) -> Result<LimitResult, SymbolicError>;
}

impl SymbolicOps for SymbolicContext {
    fn simplify(
        &self,
        expr: &SymbolicExpr,
        cancel: &dyn CancelFlag,
    ) -> Result<Simplification, SymbolicError> {
        SymbolicContext::simplify(self, expr, cancel)
    }

    fn expand(
        &self,
        expr: &SymbolicExpr,
        cancel: &dyn CancelFlag,
    ) -> Result<SymbolicExpr, SymbolicError> {
        SymbolicContext::expand(self, expr, cancel)
    }

    fn solve(
        &self,
        equation: &Equation,
        variable: &Symbol,
        cancel: &dyn CancelFlag,
    ) -> Result<SolveResult, SymbolicError> {
        SymbolicContext::solve(self, equation, variable, cancel)
    }

    fn differentiate(
        &self,
        expr: &SymbolicExpr,
        variable: &Symbol,
        order: u32,
        cancel: &dyn CancelFlag,
    ) -> Result<SymbolicExpr, SymbolicError> {
        SymbolicContext::differentiate(self, expr, variable, order, cancel)
    }

    fn integrate(
        &self,
        expr: &SymbolicExpr,
        variable: &Symbol,
        lower: Option<&SymbolicExpr>,
        upper: Option<&SymbolicExpr>,
        cancel: &dyn CancelFlag,
    ) -> Result<SymbolicExpr, SymbolicError> {
        SymbolicContext::integrate(self, expr, variable, lower, upper, cancel)
    }

    fn series(
        &self,
        expr: &SymbolicExpr,
        variable: &Symbol,
        point: &SymbolicExpr,
        order: u32,
        cancel: &dyn CancelFlag,
    ) -> Result<SeriesResult, SymbolicError> {
        SymbolicContext::series(self, expr, variable, point, order, cancel)
    }

    fn limit(
        &self,
        expr: &SymbolicExpr,
        variable: &Symbol,
        point: &SymbolicExpr,
        direction: LimitDirection,
        cancel: &dyn CancelFlag,
    ) -> Result<LimitResult, SymbolicError> {
        SymbolicContext::limit(self, expr, variable, point, direction, cancel)
    }
}
