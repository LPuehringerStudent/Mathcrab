//! Evaluation context, assumptions, definitions and command execution.

use std::collections::BTreeMap;

use mathcrab_units::Dimension;

use crate::assume::{
    AssumptionPredicate, AssumptionSet, Condition, Domain, Sign, SymbolAssumptions,
    parse_assumption_predicates,
};
use crate::canonical::{normalize_budgeted_cancel, normalize_with_context};
use crate::command::{
    CombineKind, CommandResult, ExplicitResult, LimitDirection, LimitResult, SeriesResult,
    Simplification, SolveResult, SymbolicCommand,
};
use crate::error::{CancelFlag, NoCancel, SymbolicBudget, SymbolicError};
use crate::expr::{Equation, Symbol, SymbolicExpr};
use crate::keywords;
use crate::parse::{parse_command_with_budget, parse_symbolic_with_budget};
use crate::rewrite::simplify_expression;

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
        normalize_budgeted_cancel(&expanded, &self.limits, cancel)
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
        keywords::substitute_expression(&canonical, replacements, &self.limits, cancel)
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
            &canonical,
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
            &canonical,
            variables,
            &normalized_definitions,
            &self.limits,
            cancel,
        )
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
            SymbolicCommand::Solve { .. } => Err(SymbolicError::Unsupported {
                operation: "solve",
                reason: "symbolic solving is implemented in WP-30 (RFC 0004 WP-S2)".into(),
            }),
            SymbolicCommand::Differentiate { .. } => Err(SymbolicError::Unsupported {
                operation: "diff",
                reason: "differentiation is implemented in WP-30 (RFC 0004 WP-S2)".into(),
            }),
            SymbolicCommand::Integrate { .. } => Err(SymbolicError::Unsupported {
                operation: "integrate",
                reason: "integration is implemented in WP-30 (RFC 0004 WP-S2)".into(),
            }),
            SymbolicCommand::Series { .. } => Err(SymbolicError::Unsupported {
                operation: "series",
                reason: "series expansion is implemented in WP-30 (RFC 0004 WP-S2)".into(),
            }),
            SymbolicCommand::Limit { .. } => Err(SymbolicError::Unsupported {
                operation: "limit",
                reason: "limits are implemented in WP-30 (RFC 0004 WP-S2)".into(),
            }),
        }
    }
}

/// The staged symbolic operation surface from RFC 0004.
///
/// Algebraic operations are implemented in WP-29. Calculus and solving
/// methods report `Unsupported` until WP-S2 (WP-30) lands.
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
    /// Solve one equation in one variable (WP-30).
    fn solve(
        &self,
        equation: &Equation,
        variable: &Symbol,
        cancel: &dyn CancelFlag,
    ) -> Result<SolveResult, SymbolicError>;
    /// Differentiate an expression (WP-30).
    fn differentiate(
        &self,
        expr: &SymbolicExpr,
        variable: &Symbol,
        order: u32,
        cancel: &dyn CancelFlag,
    ) -> Result<SymbolicExpr, SymbolicError>;
    /// Integrate an expression (WP-30).
    fn integrate(
        &self,
        expr: &SymbolicExpr,
        variable: &Symbol,
        lower: Option<&SymbolicExpr>,
        upper: Option<&SymbolicExpr>,
        cancel: &dyn CancelFlag,
    ) -> Result<SymbolicExpr, SymbolicError>;
    /// Compute a truncated series (WP-30).
    fn series(
        &self,
        expr: &SymbolicExpr,
        variable: &Symbol,
        point: &SymbolicExpr,
        order: u32,
        cancel: &dyn CancelFlag,
    ) -> Result<SeriesResult, SymbolicError>;
    /// Compute a limit (WP-30).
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
        _equation: &Equation,
        _variable: &Symbol,
        _cancel: &dyn CancelFlag,
    ) -> Result<SolveResult, SymbolicError> {
        Err(SymbolicError::Unsupported {
            operation: "solve",
            reason: "symbolic solving is implemented in WP-30 (RFC 0004 WP-S2)".into(),
        })
    }

    fn differentiate(
        &self,
        _expr: &SymbolicExpr,
        _variable: &Symbol,
        _order: u32,
        _cancel: &dyn CancelFlag,
    ) -> Result<SymbolicExpr, SymbolicError> {
        Err(SymbolicError::Unsupported {
            operation: "diff",
            reason: "differentiation is implemented in WP-30 (RFC 0004 WP-S2)".into(),
        })
    }

    fn integrate(
        &self,
        _expr: &SymbolicExpr,
        _variable: &Symbol,
        _lower: Option<&SymbolicExpr>,
        _upper: Option<&SymbolicExpr>,
        _cancel: &dyn CancelFlag,
    ) -> Result<SymbolicExpr, SymbolicError> {
        Err(SymbolicError::Unsupported {
            operation: "integrate",
            reason: "integration is implemented in WP-30 (RFC 0004 WP-S2)".into(),
        })
    }

    fn series(
        &self,
        _expr: &SymbolicExpr,
        _variable: &Symbol,
        _point: &SymbolicExpr,
        _order: u32,
        _cancel: &dyn CancelFlag,
    ) -> Result<SeriesResult, SymbolicError> {
        Err(SymbolicError::Unsupported {
            operation: "series",
            reason: "series expansion is implemented in WP-30 (RFC 0004 WP-S2)".into(),
        })
    }

    fn limit(
        &self,
        _expr: &SymbolicExpr,
        _variable: &Symbol,
        _point: &SymbolicExpr,
        _direction: LimitDirection,
        _cancel: &dyn CancelFlag,
    ) -> Result<LimitResult, SymbolicError> {
        Err(SymbolicError::Unsupported {
            operation: "limit",
            reason: "limits are implemented in WP-30 (RFC 0004 WP-S2)".into(),
        })
    }
}
