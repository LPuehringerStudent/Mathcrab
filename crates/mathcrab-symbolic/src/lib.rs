//! Pure-Rust bounded symbolic algebra engine for Mathcrab.
//!
//! The crate implements RFC 0004 work packages `WP-S0` (canonical boundary),
//! `WP-S1` (polynomial core and algebraic keywords) and `WP-S2` (symbolic
//! calculus, series, limits, solving, rewrites and integral transforms). It
//! depends only on `mathcrab-units`, contains no `unsafe`, has no global
//! mutable state and is deterministic: canonical expressions use total
//! ordering, sorted maps and bounded budgets.
//!
//! # Example
//!
//! ```
//! use mathcrab_symbolic::{NoCancel, SymbolicContext, parse_command};
//!
//! let mut context = SymbolicContext::default();
//! let command = parse_command("simplify(0.1 + 0.2)").expect("valid command");
//! let result = context.execute(&command, &NoCancel).expect("simplified");
//! assert_eq!(result.as_expr().map(ToString::to_string), Some("3/10".into()));
//! ```
//!
//! # Symbolic keywords
//!
//! [`SymbolicContext`] exposes `simplify` / `simplify_max`, `expand`, `factor`,
//! `collect`, `coeffs`, `substitute`, `parfrac`, `combine`, `float`, `explicit`
//! and `assume`, plus symbolic `differentiate`, `integrate`, `series`, `limit`,
//! `solve` / `solve_system`, `rewrite`, `continued_fraction` and `transform`
//! (Laplace, Fourier and Z families). Canonical text round-trips through
//! [`parse_symbolic`] / [`render_canonical`] and commands round-trip through
//! [`parse_command`] / [`render_command`].

#![forbid(unsafe_code)]
#![deny(missing_docs)]

pub mod analysis;
pub mod assume;
pub mod calculus;
pub mod canonical;
pub mod command;
pub mod context;
pub mod error;
pub mod exact;
mod expansions;
pub mod expr;
mod factor_over;
pub mod keywords;
pub mod limits;
mod monomials;
pub mod numeric;
pub mod parse;
pub mod poly;
mod present;
pub mod render;
pub mod rewrite;
mod roots;
mod sampling;
pub mod series;
pub mod solve;
mod special;
pub mod transform;
pub mod units_bridge;
mod util;

pub use analysis::{AnalysisInterval, Extremum, ExtremumScope};
pub use assume::{
    AssumptionPredicate, AssumptionSet, Condition, Domain, Parity, Relation, Sign,
    SymbolAssumptions, parse_assumption_predicate, parse_assumption_predicates,
};
pub use calculus::{CalculusResult, DIVERGENT_INTEGRAL};
pub use canonical::{normalize, normalize_with_budget};
pub use command::{
    CombineKind, CommandResult, ExplicitResult, ExplicitStep, LimitDirection, LimitResult,
    SeriesResult, Simplification, Solution, SolveResult, SymbolicCommand,
};
pub use context::{SymbolicContext, SymbolicOps};
pub use error::{
    AtomicCancel, CancelFlag, DomainError, LimitKind, Limits, NoCancel, ParseFailure,
    SymbolicBudget, SymbolicError,
};
pub use exact::{ApproxF64, ExactInt, ExactRational};
pub use expr::{
    BuiltinFunction, Constant, Equation, Symbol, SymbolicExpr, SymbolicFunction, validate_limits,
};
pub use numeric::{NumericBackend, evaluate_f64, round_significant};
pub use parse::{
    parse_canonical, parse_command, parse_command_with_budget, parse_symbolic,
    parse_symbolic_with_budget,
};
pub use poly::{Monomial, Poly, RationalFunction};
pub use render::{
    combine_modifier_name, constant_name, render_canonical, render_command, render_expr_string,
};
pub use rewrite::{RewriteResult, RewriteRule, RuleContext};
pub use solve::{SolveModifier, SolveSystemResult};
pub use special::is_known_function;
pub use transform::{FourierFactors, RewriteTarget, TransformKind};
pub use units_bridge::{
    format_dimension_unit, parse_unit_literal, unit_dimension, unit_limit_observed,
};

/// Convenience: simplify with a default context and no cancellation.
pub fn simplify(expr: &SymbolicExpr) -> Result<Simplification, SymbolicError> {
    SymbolicContext::default().simplify(expr, &NoCancel)
}

/// Convenience: simplify with the `max` modifier under default settings.
pub fn simplify_max(expr: &SymbolicExpr) -> Result<Simplification, SymbolicError> {
    SymbolicContext::default().simplify_max(expr, &NoCancel)
}

/// Convenience: expand with a default context and no cancellation.
pub fn expand(expr: &SymbolicExpr) -> Result<SymbolicExpr, SymbolicError> {
    SymbolicContext::default().expand(expr, &NoCancel)
}

/// Convenience: factor with a default context and no cancellation.
pub fn factor(expr: &SymbolicExpr) -> Result<SymbolicExpr, SymbolicError> {
    SymbolicContext::default().factor(expr, &NoCancel)
}

/// Convenience: collect with a default context and no cancellation.
pub fn collect(
    expr: &SymbolicExpr,
    variable: Option<&Symbol>,
) -> Result<SymbolicExpr, SymbolicError> {
    SymbolicContext::default().collect(expr, variable, &NoCancel)
}

/// Convenience: coefficients with a default context and no cancellation.
pub fn coeffs(
    expr: &SymbolicExpr,
    variable: Option<&Symbol>,
) -> Result<Vec<SymbolicExpr>, SymbolicError> {
    SymbolicContext::default().coeffs(expr, variable, &NoCancel)
}

/// Convenience: substitute with a default context and no cancellation.
pub fn substitute(
    expr: &SymbolicExpr,
    replacements: &[(SymbolicExpr, SymbolicExpr)],
) -> Result<SymbolicExpr, SymbolicError> {
    SymbolicContext::default().substitute(expr, replacements, &NoCancel)
}

/// Convenience: partial fractions with a default context and no cancellation.
pub fn parfrac(expr: &SymbolicExpr, variable: &Symbol) -> Result<SymbolicExpr, SymbolicError> {
    SymbolicContext::default().parfrac(expr, variable, &NoCancel)
}

/// Convenience: combine with a default context and no cancellation.
pub fn combine(expr: &SymbolicExpr, kind: CombineKind) -> Result<Simplification, SymbolicError> {
    SymbolicContext::default().combine(expr, kind, &NoCancel)
}

/// Convenience: float with a default context and no cancellation.
pub fn float(expr: &SymbolicExpr, digits: Option<u32>) -> Result<SymbolicExpr, SymbolicError> {
    SymbolicContext::default().float(expr, digits, &NoCancel)
}
