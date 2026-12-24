//! Error types for plot configuration, evaluation, and layout.

use crate::model::TraceStyle;
use std::fmt;

use mathcrab_core::Dimension;

/// Errors returned by the plot engine.
///
/// Evaluation and layout fail closed: malformed expressions, incompatible
/// dimensions, invalid ranges, non-finite values, and exhausted budgets are
/// reported as explicit errors rather than silently producing partial plots.
#[derive(Debug, Clone, PartialEq)]
pub enum PlotError {
    /// A plot or sampling configuration value is invalid.
    InvalidConfiguration(String),
    /// An expression could not be parsed.
    Parse {
        /// Source expression that failed to parse.
        expression: String,
        /// Parser diagnostic.
        message: String,
    },
    /// An expression failed evaluation for a non-domain reason.
    Evaluation {
        /// Where the expression was being evaluated.
        context: String,
        /// Core evaluation diagnostic.
        message: String,
    },
    /// A trace is missing an expression required by the plot kind or trace mode.
    MissingExpression {
        /// Index of the offending trace.
        trace: usize,
        /// Human-readable description of the missing input.
        expected: &'static str,
    },
    /// A trace domain is invalid (non-finite or `min >= max`).
    InvalidDomain {
        /// Index of the offending trace.
        trace: usize,
        /// Domain start.
        min: f64,
        /// Domain end.
        max: f64,
    },
    /// A function-of-x trace has no sampling domain.
    MissingDomain {
        /// Index of the offending trace.
        trace: usize,
    },
    /// Vector-style trace inputs have different lengths.
    ShapeMismatch {
        /// Index of the offending trace.
        trace: usize,
        /// Length of the x series.
        x_len: usize,
        /// Length of the y series.
        y_len: usize,
    },
    /// The data of a trace has too few values for its type.
    TooFewValues {
        /// Index of the offending trace.
        trace: usize,
        /// Type of the trace.
        style: TraceStyle,
    },
    /// A trace expression produced a non-scalar value.
    NonScalar {
        /// Index of the offending trace.
        trace: usize,
        /// Which coordinate or context produced the value.
        context: &'static str,
    },
    /// A trace expression produced a complex value where a real plot value is
    /// required.
    NonReal {
        /// Index of the offending trace.
        trace: usize,
        /// Which coordinate or context produced the value.
        context: &'static str,
    },
    /// Values assigned to one axis do not share a physical dimension.
    DimensionMismatch {
        /// Index of the offending trace, or `usize::MAX` for markers.
        trace: usize,
        /// Axis family (`"x"` or `"y"`).
        axis: &'static str,
        /// Axis index (0 primary, 1 secondary).
        axis_index: usize,
        /// Dimension expected by the axis.
        expected: Dimension,
        /// Dimension found on the offending value.
        found: Dimension,
    },
    /// A unit symbol is not known to `mathcrab-units`.
    UnknownUnit {
        /// Unknown unit symbol.
        unit: String,
    },
    /// A unit symbol has a dimension incompatible with the axis or marker.
    IncompatibleUnit {
        /// Unit symbol.
        unit: String,
        /// Dimension required by the axis.
        expected: Dimension,
        /// Dimension of the supplied unit.
        found: Dimension,
    },
    /// An axis range is invalid.
    InvalidRange {
        /// Axis name (`"x"`, `"y"`, or `"radius"`).
        axis: &'static str,
        /// Requested minimum.
        min: f64,
        /// Requested maximum.
        max: f64,
    },
    /// A logarithmic axis range contains non-positive or non-finite bounds.
    InvalidLogRange {
        /// Axis name (`"x"`, `"y"`, or `"radius"`).
        axis: &'static str,
        /// Requested minimum.
        min: f64,
        /// Requested maximum.
        max: f64,
    },
    /// A trace produced no valid, real, plottable samples.
    NoValidSamples {
        /// Index of the offending trace.
        trace: usize,
    },
    /// A trace index or axis index is outside the plot's declared axes.
    AxisOutOfBounds {
        /// Index of the offending trace.
        trace: usize,
        /// Axis family (`"x"` or `"y"`).
        axis: &'static str,
        /// Requested axis index.
        index: usize,
        /// Number of axes in that family.
        count: usize,
    },
    /// A bounded resource limit was exceeded.
    LimitExceeded {
        /// What limit was exceeded (for example `"points per trace"`).
        what: &'static str,
        /// Configured hard limit.
        limit: usize,
        /// Requested amount.
        requested: usize,
    },
    /// A marker is malformed or refers to an invalid axis.
    InvalidMarker {
        /// Index of the offending marker.
        index: usize,
        /// Human-readable diagnostic.
        message: String,
    },
    /// Plot geometry cannot be laid out in the requested canvas.
    InvalidLayout(String),
}

impl fmt::Display for PlotError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidConfiguration(message) => {
                write!(f, "invalid plot configuration: {message}")
            }
            Self::Parse {
                expression,
                message,
            } => write!(
                f,
                "failed to parse plot expression {expression:?}: {message}"
            ),
            Self::Evaluation { context, message } => {
                write!(f, "{context}: {message}")
            }
            Self::MissingExpression { trace, expected } => {
                write!(
                    f,
                    "trace {number} is missing {expected}",
                    number = trace.saturating_add(1)
                )
            }
            Self::InvalidDomain { trace, min, max } => {
                write!(
                    f,
                    "trace {number} has invalid domain [{min}, {max}]",
                    number = trace.saturating_add(1)
                )
            }
            Self::MissingDomain { trace } => write!(
                f,
                "trace {number} needs an explicit domain or explicit primary axis bounds",
                number = trace.saturating_add(1)
            ),
            Self::ShapeMismatch {
                trace,
                x_len,
                y_len,
            } => write!(
                f,
                "trace {number} x and y series differ in length ({x_len} vs {y_len})",
                number = trace.saturating_add(1)
            ),
            Self::TooFewValues { trace, style } => {
                let number = trace.saturating_add(1);
                match style {
                    TraceStyle::Box => write!(
                        f,
                        "trace {number}: a box needs at least five values in each row: first quartile, median, third quartile, lower and upper end of the whiskers"
                    ),
                    TraceStyle::Effects => write!(
                        f,
                        "trace {number}: effects need two values for each x, as a matrix with two columns"
                    ),
                    _ => write!(
                        f,
                        "trace {number}: error bars need two values for each x, as a matrix with two columns"
                    ),
                }
            }
            Self::NonScalar { trace, context } => {
                write!(
                    f,
                    "trace {number} produced a non-scalar value in {context}",
                    number = trace.saturating_add(1)
                )
            }
            Self::NonReal { trace, context } => {
                write!(
                    f,
                    "trace {number} produced a complex value in {context}",
                    number = trace.saturating_add(1)
                )
            }
            Self::DimensionMismatch {
                trace,
                axis,
                axis_index,
                expected,
                found,
            } => {
                if *trace == usize::MAX {
                    write!(
                        f,
                        "marker {axis} axis {axis_index} expects dimension {expected}, found {found}"
                    )
                } else {
                    write!(
                        f,
                        "trace {number} {axis} axis {axis_index} expects dimension {expected}, found {found}",
                        number = trace.saturating_add(1)
                    )
                }
            }
            Self::UnknownUnit { unit } => write!(f, "unknown unit: {unit}"),
            Self::IncompatibleUnit {
                unit,
                expected,
                found,
            } => write!(f, "unit {unit} has dimension {found}, expected {expected}"),
            Self::InvalidRange { axis, min, max } => {
                write!(f, "invalid {axis} range [{min}, {max}]")
            }
            Self::InvalidLogRange { axis, min, max } => {
                write!(
                    f,
                    "logarithmic {axis} range [{min}, {max}] must be positive"
                )
            }
            Self::NoValidSamples { trace } => {
                write!(
                    f,
                    "trace {number} produced no valid samples",
                    number = trace.saturating_add(1)
                )
            }
            Self::AxisOutOfBounds {
                trace,
                axis,
                index,
                count,
            } => write!(
                f,
                "trace {number} references {axis} axis {index}, but only {count} exist",
                number = trace.saturating_add(1)
            ),
            Self::LimitExceeded {
                what,
                limit,
                requested,
            } => write!(
                f,
                "plot limit exceeded for {what}: requested {requested}, limit {limit}"
            ),
            Self::InvalidMarker { index, message } => {
                write!(f, "invalid marker {index}: {message}")
            }
            Self::InvalidLayout(message) => write!(f, "invalid plot layout: {message}"),
        }
    }
}

impl std::error::Error for PlotError {}
