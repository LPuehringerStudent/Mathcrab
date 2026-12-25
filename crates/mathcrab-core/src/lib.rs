//! Mathcrab core: expression AST, runtime values, and the evaluation engine.

pub mod ast;
pub mod calculus;
pub mod error;
pub mod eval;
mod files;
mod hash;
pub mod label;
pub mod linalg;
mod numeric;
mod ops;
pub mod program;
pub mod solvers;
pub mod stdlib;
pub mod value;

pub use ast::{
    BinOp, CompareOp, ElementIndices, Expr, IntegralAlgorithm, IterationBounds, LimitDirection,
    LogicalOp, NumericEval, PRIME_OPERATOR, Statement, SymbolicKeyword, SymbolicParts,
    SymbolicSpec, is_reserved_name, is_valid_identifier, literal_identifier_text,
    literal_subscript, prime_derivative_bases, unit_text,
};
pub use calculus::{
    DEFAULT_TOL, INFINITE_BOUND_THRESHOLD, MAX_DERIVATIVE_ORDER, MAX_INTEGRAL_SUBDIVISIONS,
    MAX_LIMIT_STEPS, MAX_ROMBERG_DEPTH, MAX_SUM_PRODUCT_ITERATIONS, RealBound,
};
pub use error::{EvalError, ValueError};
pub use eval::{CalculationRules, Environment, Equation, is_differential_block_call};
pub use label::NameLabel;
pub use linalg::MAX_MATRIX_LEN;
pub use mathcrab_units::{
    Dimension, PhysicalConstant, Quantity, UnitError, UnitInfo, UnitScale,
    canonical_si_unit_for_dimension, convert, dotted_constant_name, lookup_constant, lookup_unit,
    lookup_unit_info, lookup_unit_text, physical_constants,
};
pub use program::{ConditionalBranch, ConditionalBranchKind, MAX_PROGRAM_STEPS, ProgramStep};
pub use solvers::{
    DEFAULT_CTOL, OdeMethod, SolveBlockSpec, SolveCall, SolveConstraint, SolveConstraintKind,
    SolveGuess, SolveResult,
};
pub use stdlib::{
    FunctionCategory, FunctionDoc, all_function_docs, function_doc, scaled_name,
    special_function_value, split_mixed_unit,
};
pub use value::{
    Complex, ComplexForm, FormatOptions, FunctionValue, MAX_CALL_DEPTH, MAX_RANGE_LEN, Matrix,
    NativeFunction, Number, QuantityValue, RangeValue, Value, ValueKind, format_unicode_exponents,
    format_value, format_value_in_unit,
};

/// True when `symbol` is an affine temperature unit symbol.
///
/// Parsers use this to recognise literals such as `20 °C` at atom level before
/// implicit multiplication would otherwise treat the symbol as a factor.
pub fn is_affine_unit(symbol: &str) -> bool {
    mathcrab_units::is_affine_symbol(symbol)
}
