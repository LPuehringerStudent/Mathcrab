//! Symbolic command, result and modifier types.

use crate::assume::{AssumptionPredicate, Condition};
use crate::expr::{Equation, Symbol, SymbolicExpr};
use crate::solve::{SolveModifier, SolveSystemResult};
use crate::transform::{RewriteTarget, TransformKind};

/// Result of a simplification request; conditions are never discarded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Simplification {
    /// Simplified expression.
    pub expr: SymbolicExpr,
    /// Sorted, deduplicated conditions not discharged by assumptions.
    pub conditions: Vec<Condition>,
}

/// One root of a solved equation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Solution {
    /// Root value.
    pub value: SymbolicExpr,
    /// Algebraic multiplicity.
    pub multiplicity: u32,
    /// Conditions attached to this root.
    pub conditions: Vec<Condition>,
}

/// Result of solving one equation in one variable.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SolveResult {
    /// Roots found, optionally with a residual factor that was not solved.
    Solutions {
        /// Found roots.
        roots: Vec<Solution>,
        /// Side conditions.
        conditions: Vec<Condition>,
        /// Present when some factor could not be solved completely.
        residual: Option<SymbolicExpr>,
    },
    /// No solutions exist.
    NoSolution,
    /// Equation holds identically under the conditions.
    Identity {
        /// Side conditions.
        conditions: Vec<Condition>,
    },
}

/// Direction for a limit request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LimitDirection {
    /// Two-sided limit.
    Both,
    /// Left-sided limit.
    Left,
    /// Right-sided limit.
    Right,
}

impl LimitDirection {
    /// Canonical command text.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Both => "both",
            Self::Left => "left",
            Self::Right => "right",
        }
    }

    /// Parse a direction name.
    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "both" => Some(Self::Both),
            "left" => Some(Self::Left),
            "right" => Some(Self::Right),
            _ => None,
        }
    }
}

/// Result of a limit request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LimitResult {
    /// Finite limit value.
    Finite(SymbolicExpr),
    /// Limit tends to positive infinity.
    PositiveInfinity,
    /// Limit tends to negative infinity.
    NegativeInfinity,
    /// Limit tends to complex infinity.
    ComplexInfinity,
    /// No limit exists.
    DoesNotExist,
}

/// Truncated series around a point.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeriesResult {
    /// Polynomial part.
    pub polynomial: SymbolicExpr,
    /// Expansion variable.
    pub variable: Symbol,
    /// Big-O metadata exponent (`O(variable^order)`); the returned
    /// polynomial contains terms through degree `order - 1` around the
    /// expansion point.
    pub order: u32,
}

/// How `combine` should combine terms.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum CombineKind {
    /// Combine logarithmic terms.
    Ln,
    /// Combine exponential products/powers.
    Exp,
    /// Combine base-10 logarithms.
    Log,
    /// Combine products of sines and cosines into sums.
    Trig,
    /// Combine products of hyperbolic sines and cosines into sums.
    Hyperbolic,
    /// Combine sums of inverse tangents.
    Atan,
    /// Apply all combine rules.
    #[default]
    All,
}

impl CombineKind {
    /// Canonical modifier name, or `None` for the default `All` kind.
    pub const fn modifier_name(self) -> Option<&'static str> {
        match self {
            Self::Ln => Some("ln"),
            Self::Exp => Some("exp"),
            Self::Log => Some("log"),
            Self::Trig => Some("sincos"),
            Self::Hyperbolic => Some("sinhcosh"),
            Self::Atan => Some("atan"),
            Self::All => None,
        }
    }

    /// Parse a modifier name.
    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "ln" => Some(Self::Ln),
            "exp" => Some(Self::Exp),
            "log" => Some(Self::Log),
            "sincos" | "trig" => Some(Self::Trig),
            "sinhcosh" => Some(Self::Hyperbolic),
            "atan" => Some(Self::Atan),
            "all" => Some(Self::All),
            _ => None,
        }
    }
}

/// One recorded substitution step of `explicit`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExplicitStep {
    /// Symbol that was substituted.
    pub symbol: Symbol,
    /// Definition used for the substitution (after resolving dependencies).
    pub definition: SymbolicExpr,
    /// Expression after this substitution step.
    pub expression_after: SymbolicExpr,
}

/// Result of the `explicit` keyword: the fully substituted expression plus
/// each intermediate substitution step.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExplicitResult {
    /// Canonical input expression.
    pub original: SymbolicExpr,
    /// Deterministic substitution steps in dependency order.
    pub steps: Vec<ExplicitStep>,
    /// Final expression with definitions substituted.
    pub result: SymbolicExpr,
}

/// Parsed symbolic command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SymbolicCommand {
    /// `simplify(expr)`.
    Simplify(SymbolicExpr),
    /// `simplify(expr, max)`.
    SimplifyMax(SymbolicExpr),
    /// `expand(expr)`.
    Expand(SymbolicExpr),
    /// `factor(expr)`.
    Factor(SymbolicExpr),
    /// `collect(expr[, variable])`.
    Collect {
        /// Expression to collect.
        expr: SymbolicExpr,
        /// Collection variable; `None` chooses the first free symbol.
        variable: Option<Symbol>,
    },
    /// `coeffs(expr[, variable])`.
    Coeffs {
        /// Expression whose coefficients are extracted.
        expr: SymbolicExpr,
        /// Coefficient variable; `None` chooses the first free symbol.
        variable: Option<Symbol>,
    },
    /// `substitute(expr, lhs = rhs, ...)`.
    Substitute {
        /// Expression to substitute into.
        expr: SymbolicExpr,
        /// Ordered replacement pairs.
        replacements: Vec<(SymbolicExpr, SymbolicExpr)>,
    },
    /// `parfrac(expr, variable)`.
    Parfrac {
        /// Rational expression.
        expr: SymbolicExpr,
        /// Partial-fraction variable.
        variable: Symbol,
    },
    /// `combine(expr[, ln|exp|trig])`.
    Combine {
        /// Expression to combine.
        expr: SymbolicExpr,
        /// Combine rule family.
        kind: CombineKind,
    },
    /// `float(expr[, digits])`.
    Float {
        /// Expression to approximate.
        expr: SymbolicExpr,
        /// Optional decimal significant digits.
        digits: Option<u32>,
    },
    /// `explicit(expr[, variables...])`.
    Explicit {
        /// Expression whose definitions are substituted.
        expr: SymbolicExpr,
        /// Variables to expand; empty means all defined free symbols.
        variables: Vec<Symbol>,
    },
    /// `assume(predicates...)`.
    Assume {
        /// Predicates to apply to the context.
        predicates: Vec<AssumptionPredicate>,
    },
    /// `solve(lhs == rhs, variable)`.
    Solve {
        /// Equation to solve.
        equation: Equation,
        /// Unknown symbol.
        variable: Symbol,
    },
    /// `diff(expr, variable[, order])`.
    Differentiate {
        /// Expression to differentiate.
        expr: SymbolicExpr,
        /// Differentiation variable.
        variable: Symbol,
        /// Derivative order.
        order: u32,
    },
    /// `integrate(expr, variable[, lower, upper])`.
    Integrate {
        /// Expression to integrate.
        expr: SymbolicExpr,
        /// Integration variable.
        variable: Symbol,
        /// Optional lower bound.
        lower: Option<SymbolicExpr>,
        /// Optional upper bound.
        upper: Option<SymbolicExpr>,
    },
    /// `series(expr, variable, point, order)`.
    Series {
        /// Expression to expand.
        expr: SymbolicExpr,
        /// Expansion variable.
        variable: Symbol,
        /// Expansion point.
        point: SymbolicExpr,
        /// Truncation order.
        order: u32,
    },
    /// `limit(expr, variable, point[, direction])`.
    Limit {
        /// Expression whose limit is requested.
        expr: SymbolicExpr,
        /// Limit variable.
        variable: Symbol,
        /// Limit point.
        point: SymbolicExpr,
        /// Direction.
        direction: LimitDirection,
    },
    /// `solve(lhs == rhs, variable, modifier)`.
    SolveWithModifier {
        /// Equation to solve.
        equation: Equation,
        /// Unknown symbol.
        variable: Symbol,
        /// Solver modifier.
        modifier: SolveModifier,
    },
    /// `solve([eq1, eq2, ...], [x, y, ...][, modifier])`.
    SolveSystem {
        /// Equations to solve simultaneously.
        equations: Vec<Equation>,
        /// Unknown symbols.
        variables: Vec<Symbol>,
        /// Solver modifier.
        modifier: SolveModifier,
    },
    /// `rewrite(expr, target)`.
    Rewrite {
        /// Expression to rewrite.
        expr: SymbolicExpr,
        /// Rewrite target family.
        target: RewriteTarget,
    },
    /// `confrac(expr[, variable][, terms])`.
    ContinuedFraction {
        /// Expression to expand as a continued fraction.
        expr: SymbolicExpr,
        /// Optional expansion variable.
        variable: Option<Symbol>,
        /// Optional maximum number of continued-fraction terms.
        terms: Option<u32>,
    },
    /// `laplace(expr, source, target)` and siblings.
    Transform {
        /// Transform family.
        kind: TransformKind,
        /// Expression to transform.
        expr: SymbolicExpr,
        /// Source variable.
        source: Symbol,
        /// Target variable.
        target: Symbol,
    },
}

/// Result of executing a parsed command on a [`crate::SymbolicContext`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CommandResult {
    /// Result of `simplify` (including conditions).
    Simplified(Simplification),
    /// Result of `expand`.
    Expanded(SymbolicExpr),
    /// Result of `factor`.
    Factored(SymbolicExpr),
    /// Result of `collect`.
    Collected(SymbolicExpr),
    /// Coefficients from `coeffs` in ascending powers.
    Coefficients(Vec<SymbolicExpr>),
    /// Result of `substitute`.
    Substituted(SymbolicExpr),
    /// Result of `parfrac`.
    PartialFractions(SymbolicExpr),
    /// Result of `combine` (including any branch conditions).
    Combined(Simplification),
    /// Result of `float`.
    Approximated(SymbolicExpr),
    /// Result of `explicit`.
    Explicit(ExplicitResult),
    /// Predicates applied by `assume`.
    Assumptions(Vec<AssumptionPredicate>),
    /// Result of `solve`.
    Solved(SolveResult),
    /// Result of a `solve` system.
    SolvedSystem(SolveSystemResult),
    /// Result of `diff`.
    Differentiated(SymbolicExpr),
    /// Result of `integrate`.
    Integrated(SymbolicExpr),
    /// Result of `series`.
    Series(SeriesResult),
    /// Result of `limit`.
    Limit(LimitResult),
    /// Result of `rewrite`.
    Rewritten(SymbolicExpr),
    /// Result of `confrac`.
    ContinuedFraction(SymbolicExpr),
    /// Result of `laplace`, `invlaplace`, `fourier`, `invfourier`, `ztrans` or `invztrans`.
    Transformed(SymbolicExpr),
}

impl CommandResult {
    /// Borrow the primary expression result, when the command produces one.
    pub fn as_expr(&self) -> Option<&SymbolicExpr> {
        match self {
            Self::Simplified(simplification) | Self::Combined(simplification) => {
                Some(&simplification.expr)
            }
            Self::Expanded(expr)
            | Self::Factored(expr)
            | Self::Collected(expr)
            | Self::Substituted(expr)
            | Self::PartialFractions(expr)
            | Self::Approximated(expr) => Some(expr),
            Self::Explicit(result) => Some(&result.result),
            Self::Differentiated(expr)
            | Self::Integrated(expr)
            | Self::Rewritten(expr)
            | Self::ContinuedFraction(expr)
            | Self::Transformed(expr) => Some(expr),
            Self::Series(result) => Some(&result.polynomial),
            Self::Limit(LimitResult::Finite(expr)) => Some(expr),
            Self::Coefficients(_)
            | Self::Assumptions(_)
            | Self::Solved(_)
            | Self::SolvedSystem(_)
            | Self::Limit(_) => None,
        }
    }
}
