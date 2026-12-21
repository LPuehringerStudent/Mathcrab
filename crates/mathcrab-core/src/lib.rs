//! Mathcrab core: expression AST, runtime values, and the evaluation engine.

pub mod ast;
pub mod calculus;
pub mod error;
pub mod eval;
pub mod linalg;
mod numeric;
mod ops;
pub mod value;

pub use ast::{
    BinOp, CalculusBound, CompareOp, Expr, IntegrationAlgorithm, IterationDomain, LimitDirection,
    LogicalOp, Statement, is_reserved_name, is_valid_identifier,
};
pub use calculus::{
    DEFAULT_TOLERANCE, MAX_DERIVATIVE_ORDER, MAX_INTEGRATION_DEPTH, MAX_INTEGRATION_INTERVALS,
    MAX_ITERATIONS, MAX_LIMIT_LEVELS, MAX_ROMBERG_LEVELS,
};
pub use error::{EvalError, ValueError};
pub use eval::Environment;
pub use linalg::MAX_MATRIX_LEN;
pub use mathcrab_units::{
    Dimension, Quantity, UnitError, UnitInfo, UnitScale, canonical_si_unit_for_dimension, convert,
    lookup_unit, lookup_unit_info,
};
pub use value::{
    Complex, ComplexForm, FormatOptions, FunctionValue, MAX_CALL_DEPTH, MAX_RANGE_LEN, Matrix,
    Number, QuantityValue, RangeValue, Value, ValueKind, format_value, format_value_in_unit,
};

/// True when `symbol` is an affine temperature unit symbol.
///
/// Parsers use this to recognise literals such as `20 °C` at atom level before
/// implicit multiplication would otherwise treat the symbol as a factor.
pub fn is_affine_unit(symbol: &str) -> bool {
    lookup_unit_info(symbol).is_some_and(|info| info.scale.is_affine())
}
