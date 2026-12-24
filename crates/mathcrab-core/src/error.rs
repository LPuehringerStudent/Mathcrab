//! Evaluation error type shared by the value model and evaluator.

use std::fmt;

use mathcrab_units::UnitError;

use crate::value::ValueKind;

/// Runtime diagnostic returned by evaluation and value operations.
#[derive(Debug, Clone, PartialEq)]
pub enum ValueError {
    /// A variable name was not bound and is not a constant or unit.
    UndefinedVariable(String),
    /// Operands or conversion units have incompatible dimensions.
    DimensionMismatch,
    /// A dimensioned value was raised to a non-integer or out-of-range power.
    NonScalarExponent,
    /// A called function name is not a builtin, constant, or bound function.
    UnknownFunction(String),
    /// A builtin or function was called with the wrong number of arguments.
    WrongArity {
        /// Function name.
        name: String,
        /// Human-readable expected arity.
        expected: &'static str,
        /// Number of arguments supplied.
        got: usize,
    },
    /// A callable argument or literal failed validation.
    InvalidArgument(String),
    /// An operation received a value of the wrong kind.
    TypeMismatch {
        /// Human-readable expected kind.
        expected: &'static str,
        /// Actual kind of the value.
        found: ValueKind,
    },
    /// Division by zero, including complex zero divisors and zero poles.
    DivisionByZero,
    /// An arithmetic result was NaN or infinite.
    NonFiniteResult,
    /// Combining unit exponents overflowed the `i8` range.
    DimensionOverflow,
    /// An array/range/vector index was outside its bounds.
    IndexOutOfBounds {
        /// Axis name (`"row"`, `"column"`, `"index"`).
        axis: &'static str,
        /// Requested index.
        index: usize,
        /// Length of the axis.
        len: usize,
    },
    /// A range had a zero step, wrong direction, or invalid endpoints.
    InvalidRange(String),
    /// A range would materialise more elements than the global cap.
    RangeTooLong {
        /// Maximum allowed element count.
        limit: usize,
    },
    /// Recursive call depth exceeded the configured limit.
    RecursionLimitExceeded {
        /// Function that exceeded the limit.
        name: String,
        /// Maximum allowed depth.
        limit: usize,
    },
    /// The evaluation was stopped from outside.
    Stopped,
    /// A program block exceeded its deterministic execution-step budget.
    ProgramStepLimitExceeded {
        /// Maximum number of program steps allowed.
        limit: usize,
    },
    /// `break` or `continue` was used outside a loop.
    ControlFlowOutsideLoop {
        /// Control-flow keyword (`"break"` or `"continue"`).
        keyword: &'static str,
    },
    /// An arithmetic operation is not defined for affine temperature points.
    InvalidTemperatureOperation,
    /// A temperature point is below absolute zero.
    TemperatureBelowAbsoluteZero,
    /// Underlying unit lookup or conversion error.
    Unit(UnitError),
}

/// Backwards-compatible alias for [`ValueError`].
pub type EvalError = ValueError;

impl fmt::Display for ValueError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UndefinedVariable(name) => write!(f, "this variable is undefined: {name}"),
            Self::DimensionMismatch => f.write_str("the units in this expression do not match"),
            Self::NonScalarExponent => f.write_str("exponents must be dimensionless integers"),
            Self::UnknownFunction(name) => write!(f, "this function is undefined: {name}"),
            Self::WrongArity {
                name,
                expected,
                got,
            } => write!(
                f,
                "function {name} expects {expected} argument(s), got {got}"
            ),
            Self::InvalidArgument(msg) => write!(f, "invalid function argument: {msg}"),
            Self::TypeMismatch { expected, found } => {
                write!(
                    f,
                    "expected {}, found {}",
                    with_article(expected),
                    kind_phrase(*found)
                )
            }
            Self::DivisionByZero => f.write_str("division by zero"),
            Self::NonFiniteResult => f.write_str("result is not finite"),
            Self::DimensionOverflow => f.write_str("unit exponent overflow"),
            Self::IndexOutOfBounds { axis, index, len } => {
                if *index == usize::MAX {
                    write!(f, "negative index out of bounds for {axis} (length {len})")
                } else {
                    write!(f, "index {index} out of bounds for {axis} (length {len})")
                }
            }
            Self::InvalidRange(msg) => write!(f, "invalid range: {msg}"),
            Self::RangeTooLong { limit } => {
                write!(f, "range exceeds maximum length of {limit}")
            }
            Self::RecursionLimitExceeded { name, limit } => {
                write!(
                    f,
                    "recursion limit of {limit} exceeded while calling {name}"
                )
            }
            Self::Stopped => write!(f, "the calculation was stopped"),
            Self::ProgramStepLimitExceeded { limit } => {
                write!(f, "program execution exceeded the maximum of {limit} steps")
            }
            Self::ControlFlowOutsideLoop { keyword } => {
                write!(f, "`{keyword}` can only be used inside a loop")
            }
            Self::InvalidTemperatureOperation => {
                f.write_str("temperature points do not support this operation")
            }
            Self::TemperatureBelowAbsoluteZero => f.write_str("temperature is below absolute zero"),
            Self::Unit(err) => write!(f, "unit error: {err}"),
        }
    }
}

impl std::error::Error for ValueError {}

fn with_article(phrase: &str) -> String {
    if phrase.starts_with("a ") || phrase.starts_with("an ") || phrase.starts_with("the ") {
        return phrase.to_string();
    }
    let first = phrase.chars().next().unwrap_or(' ');
    let article = if "aeiouAEIOU".contains(first) {
        "an"
    } else {
        "a"
    };
    format!("{article} {phrase}")
}

fn kind_phrase(kind: ValueKind) -> &'static str {
    match kind {
        ValueKind::Number => "a number",
        ValueKind::Quantity => "a quantity",
        ValueKind::Bool => "a boolean",
        ValueKind::String => "a string",
        ValueKind::Vector => "a vector",
        ValueKind::Matrix => "a matrix",
        ValueKind::Range => "a range",
        ValueKind::Function => "a function",
        ValueKind::Error => "an error",
        ValueKind::Undefined => "a missing value (NaN)",
    }
}
