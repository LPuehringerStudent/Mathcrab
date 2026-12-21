//! Budgets, cancellation and structured error types for the symbolic engine.

use std::fmt;
use std::sync::atomic::{AtomicBool, Ordering};

use mathcrab_units::Dimension;

use crate::expr::{BuiltinFunction, Symbol};

/// Names of budgets reported in [`SymbolicError::LimitExceeded`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LimitKind {
    /// Maximum input bytes accepted by the canonical parser.
    InputBytes,
    /// Maximum number of expression nodes.
    Nodes,
    /// Maximum expression nesting depth.
    Depth,
    /// Maximum rewrite rule applications and canonicalization passes.
    RewriteSteps,
    /// Maximum polynomial or additive/product term count.
    Terms,
    /// Maximum exact integer bit width.
    IntegerBits,
    /// Maximum series order requested.
    SeriesOrder,
    /// Maximum polynomial degree in solving and partial fractions.
    SolveDegree,
    /// Maximum derivative order requested.
    DerivativeOrder,
}

impl LimitKind {
    /// Stable short name for diagnostics.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::InputBytes => "input bytes",
            Self::Nodes => "nodes",
            Self::Depth => "depth",
            Self::RewriteSteps => "rewrite steps",
            Self::Terms => "terms",
            Self::IntegerBits => "integer bits",
            Self::SeriesOrder => "series order",
            Self::SolveDegree => "solve degree",
            Self::DerivativeOrder => "derivative order",
        }
    }
}

impl fmt::Display for LimitKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Deterministic operation budgets, also exported as [`Limits`].
///
/// Defaults are normative for new contexts and match RFC 0004 Section 11.
/// Every budget is checked deterministically; callers cannot disable hard
/// checks for input size or non-finite values.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SymbolicBudget {
    /// Maximum accepted source bytes for parsing.
    pub max_input_bytes: usize,
    /// Maximum number of nodes in a canonical expression.
    pub max_nodes: usize,
    /// Maximum expression tree depth.
    pub max_depth: usize,
    /// Maximum rewrite rule applications and canonicalization passes.
    pub max_rewrite_steps: usize,
    /// Maximum number of terms in a sum, product or polynomial.
    pub max_terms: usize,
    /// Maximum magnitude bit width of exact integers/rationals.
    pub max_integer_bits: u32,
    /// Maximum series order.
    pub max_series_order: u32,
    /// Maximum polynomial degree for solving and partial fractions.
    pub max_solve_degree: u32,
    /// Maximum derivative order.
    pub max_derivative_order: u32,
}

impl SymbolicBudget {
    /// Construct a budget with the same defaults as [`Default`].
    pub const fn new() -> Self {
        Self {
            max_input_bytes: 65_536,
            max_nodes: 100_000,
            max_depth: 256,
            max_rewrite_steps: 10_000,
            max_terms: 10_000,
            max_integer_bits: 127,
            max_series_order: 64,
            max_solve_degree: 16,
            max_derivative_order: 16,
        }
    }
}

impl Default for SymbolicBudget {
    fn default() -> Self {
        Self::new()
    }
}

/// RFC 0004 name for [`SymbolicBudget`].
pub type Limits = SymbolicBudget;

/// Domain-level failure, distinct from unsupported operations and resource limits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DomainError {
    /// A denominator was zero.
    DivisionByZero,
    /// Operation requires matching physical dimensions.
    DimensionMismatch {
        /// Dimension required by the operation.
        expected: Dimension,
        /// Dimension found on the offending operand.
        found: Dimension,
    },
    /// Non-scalar exponent or non-integer power of a dimensioned quantity.
    NonScalarExponent,
    /// A dimension exponent overflowed `i8`.
    DimensionOverflow,
    /// Affine temperature points are not supported in symbolic algebra.
    AffineQuantityNotSupported,
    /// A function was evaluated outside its real domain.
    FunctionDomain {
        /// Function whose domain was violated.
        function: BuiltinFunction,
    },
    /// An approximate value was NaN or infinite.
    NonFiniteApprox,
}

impl fmt::Display for DomainError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::DivisionByZero => f.write_str("division by zero"),
            Self::DimensionMismatch { expected, found } => {
                write!(f, "dimension mismatch: expected {expected}, found {found}")
            }
            Self::NonScalarExponent => f.write_str("non-scalar exponent on dimensioned quantity"),
            Self::DimensionOverflow => f.write_str("dimension exponent overflow"),
            Self::AffineQuantityNotSupported => {
                f.write_str("affine temperature units are not supported in symbolic algebra")
            }
            Self::FunctionDomain { function } => {
                write!(f, "argument outside the domain of {function}")
            }
            Self::NonFiniteApprox => f.write_str("non-finite approximate value"),
        }
    }
}

impl std::error::Error for DomainError {}

/// Structured symbolic error. No operation returns a partial or stale result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SymbolicError {
    /// Malformed canonical input; `position` is a 1-based byte/character offset.
    Parse {
        /// 1-based error position.
        position: usize,
        /// Human-readable diagnostic.
        message: String,
    },
    /// Semantically invalid input that is not a domain or limit failure.
    InvalidInput {
        /// Human-readable diagnostic.
        message: String,
    },
    /// Well-formed request outside the implemented subset.
    Unsupported {
        /// Operation name.
        operation: &'static str,
        /// Why the operation is unsupported.
        reason: String,
    },
    /// Invalid mathematics or units.
    Domain(DomainError),
    /// A deterministic resource budget was exceeded.
    LimitExceeded {
        /// Budget that was exceeded.
        kind: LimitKind,
        /// Observed count.
        observed: u64,
        /// Allowed maximum.
        allowed: u64,
    },
    /// Checked arithmetic overflow outside the configured bit budget.
    Overflow {
        /// What overflowed.
        what: &'static str,
    },
    /// Contradictory assumptions; the context was left unchanged.
    AssumptionConflict {
        /// Symbol involved in the conflict.
        symbol: Symbol,
        /// Human-readable description.
        reason: String,
    },
    /// Numeric bridge failure (reserved for optional adapters).
    NumericBridge {
        /// Diagnostic message.
        message: String,
    },
    /// Caller cancellation was observed at a deterministic checkpoint.
    Cancelled,
}

impl SymbolicError {
    /// Helper for limit errors.
    pub(crate) fn limit(kind: LimitKind, observed: usize, allowed: usize) -> Self {
        Self::LimitExceeded {
            kind,
            observed: observed as u64,
            allowed: allowed as u64,
        }
    }

    /// Construct a parse error with a 1-based position.
    pub fn parse(position: usize, message: impl Into<String>) -> Self {
        Self::Parse {
            position: position.max(1),
            message: message.into(),
        }
    }
}

impl fmt::Display for SymbolicError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Parse { position, message } => {
                write!(f, "parse error at position {position}: {message}")
            }
            Self::InvalidInput { message } => write!(f, "invalid input: {message}"),
            Self::Unsupported { operation, reason } => {
                write!(f, "unsupported operation '{operation}': {reason}")
            }
            Self::Domain(error) => write!(f, "domain error: {error}"),
            Self::LimitExceeded {
                kind,
                observed,
                allowed,
            } => write!(
                f,
                "limit exceeded for {kind}: observed {observed}, allowed {allowed}"
            ),
            Self::Overflow { what } => write!(f, "arithmetic overflow in {what}"),
            Self::AssumptionConflict { symbol, reason } => {
                write!(f, "assumption conflict for {symbol}: {reason}")
            }
            Self::NumericBridge { message } => write!(f, "numeric bridge error: {message}"),
            Self::Cancelled => f.write_str("operation cancelled"),
        }
    }
}

impl std::error::Error for SymbolicError {}

/// Symbolic-specific input parse failure.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseFailure {
    /// 1-based byte/character position.
    pub position: usize,
    /// Human-readable diagnostic.
    pub message: String,
}

impl fmt::Display for ParseFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "parse error at position {}: {}",
            self.position, self.message
        )
    }
}

impl std::error::Error for ParseFailure {}

impl From<ParseFailure> for SymbolicError {
    fn from(value: ParseFailure) -> Self {
        Self::parse(value.position, value.message)
    }
}

/// Cancellation flag shared with callers.
pub trait CancelFlag: Send + Sync {
    /// Return `true` when the running operation should stop.
    fn is_cancelled(&self) -> bool;
}

/// Default non-cancellable flag.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct NoCancel;

impl CancelFlag for NoCancel {
    fn is_cancelled(&self) -> bool {
        false
    }
}

/// Thread-safe caller-controlled cancellation flag backed by [`AtomicBool`].
#[derive(Debug, Default)]
pub struct AtomicCancel {
    flag: AtomicBool,
}

impl AtomicCancel {
    /// Create an uncancelled flag.
    pub const fn new() -> Self {
        Self {
            flag: AtomicBool::new(false),
        }
    }

    /// Request cancellation.
    pub fn cancel(&self) {
        self.flag.store(true, Ordering::SeqCst);
    }

    /// Clear a previous cancellation request.
    pub fn reset(&self) {
        self.flag.store(false, Ordering::SeqCst);
    }
}

impl CancelFlag for AtomicCancel {
    fn is_cancelled(&self) -> bool {
        self.flag.load(Ordering::SeqCst)
    }
}

/// Deterministic cancellation checkpoint helper.
pub(crate) fn checkpoint(cancel: &dyn CancelFlag) -> Result<(), SymbolicError> {
    if cancel.is_cancelled() {
        Err(SymbolicError::Cancelled)
    } else {
        Ok(())
    }
}
