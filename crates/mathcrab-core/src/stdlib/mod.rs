//! Pure-Rust built-in engineering function library.
//!
//! The module is split by Mathcad function family.  `dispatch` is the single
//! entry point used by the evaluator for names not already handled by the
//! core operator/linear-algebra dispatch, and [`all_function_docs`] exposes a
//! static metadata table for the Functions browser.

use std::sync::atomic::AtomicU64;

pub(crate) mod bessel;
mod dd;
mod finance;
pub(crate) mod fitting;
mod piecewise;
mod prob;
mod registry;
mod signal;
pub(crate) mod special;
mod stats;
mod strings;
mod trig;
mod util;

pub use registry::{FunctionCategory, FunctionDoc, all_function_docs, function_doc};

use crate::error::ValueError;
use crate::numeric::Number;
use crate::value::{Value, ValueKind};

/// Dispatch one built-in call into the standard library families.
///
/// Returns `None` when `name` is not a standard-library function so the
/// evaluator can report its normal unknown-function diagnostic.
#[inline(never)]
pub(crate) fn dispatch(
    original: &str,
    name: &str,
    args: &[Value],
    origin: i64,
    rng: &AtomicU64,
) -> Option<Result<Value, ValueError>> {
    if let Some(sentinel) = util::sentinel_arg(args) {
        return Some(Ok(sentinel));
    }
    if let Some(result) = trig::dispatch(name, args) {
        return Some(result);
    }
    if let Some(result) = piecewise::dispatch(name, args) {
        return Some(result);
    }
    if let Some(result) = special::dispatch(name, args) {
        return Some(result);
    }
    if let Some(result) = bessel::dispatch(name, args) {
        return Some(result);
    }
    if let Some(result) = strings::dispatch(name, args, origin) {
        return Some(result);
    }
    if let Some(result) = finance::dispatch(name, args) {
        return Some(result);
    }
    if let Some(result) = stats::dispatch(original, name, args) {
        return Some(result);
    }
    if let Some(result) = prob::dispatch(name, args, rng) {
        return Some(result);
    }
    if let Some(result) = fitting::dispatch(original, name, args) {
        return Some(result);
    }
    if let Some(result) = signal::dispatch(original, name, args) {
        return Some(result);
    }
    None
}

/// Extract a finite real scalar from a dimensionless number.
pub(crate) fn real_scalar(value: &Value, expected: &'static str) -> Result<f64, ValueError> {
    match value {
        Value::Number(Number::Real(x)) => Ok(*x),
        Value::Number(Number::Complex(_)) => Err(ValueError::TypeMismatch {
            expected: "a real number",
            found: ValueKind::Number,
        }),
        Value::Quantity(_) => Err(ValueError::DimensionMismatch),
        other => Err(ValueError::TypeMismatch {
            expected,
            found: other.kind(),
        }),
    }
}

/// Extract a real or complex dimensionless scalar as `(re, im)`.
pub(crate) fn complex_scalar(value: &Value) -> Result<(f64, f64), ValueError> {
    match value {
        Value::Number(Number::Real(x)) => Ok((*x, 0.0)),
        Value::Number(Number::Complex(c)) => Ok((c.re, c.im)),
        Value::Quantity(_) => Err(ValueError::DimensionMismatch),
        other => Err(ValueError::TypeMismatch {
            expected: "a number",
            found: other.kind(),
        }),
    }
}

/// Collect the real elements of a vector, matrix, scalar, or range.
pub(crate) fn collect_real_elements(
    value: &Value,
    allow_scalar: bool,
    expected: &'static str,
) -> Result<Vec<f64>, ValueError> {
    match value {
        Value::Number(Number::Real(x)) if allow_scalar => Ok(vec![*x]),
        Value::Number(_) | Value::Quantity(_) if allow_scalar => Err(ValueError::TypeMismatch {
            expected: "a real number",
            found: value.kind(),
        }),
        Value::Vector(items) => {
            let mut out = Vec::with_capacity(items.len());
            for item in items {
                out.push(real_scalar(item, expected)?);
            }
            Ok(out)
        }
        Value::Matrix(matrix) => {
            let mut out = Vec::with_capacity(matrix.data.len());
            for item in &matrix.data {
                out.push(real_scalar(item, expected)?);
            }
            Ok(out)
        }
        Value::Range(range) => {
            let len = range.len();
            let mut out = Vec::with_capacity(len);
            for index in 0..len {
                let item = range.element(index)?;
                out.push(real_scalar(&item, expected)?);
            }
            Ok(out)
        }
        other => Err(ValueError::TypeMismatch {
            expected,
            found: other.kind(),
        }),
    }
}

/// Collect the numeric elements of a vector or matrix as `(re, im)` pairs.
pub(crate) fn collect_complex_elements(
    value: &Value,
    allow_scalar: bool,
    expected: &'static str,
) -> Result<Vec<(f64, f64)>, ValueError> {
    match value {
        Value::Number(_) if allow_scalar => complex_scalar(value).map(|pair| vec![pair]),
        Value::Quantity(_) if allow_scalar => Err(ValueError::DimensionMismatch),
        Value::Vector(items) => {
            let mut out = Vec::with_capacity(items.len());
            for item in items {
                out.push(complex_scalar(item)?);
            }
            Ok(out)
        }
        Value::Matrix(matrix) => {
            let mut out = Vec::with_capacity(matrix.data.len());
            for item in &matrix.data {
                out.push(complex_scalar(item)?);
            }
            Ok(out)
        }
        Value::Range(range) => {
            let len = range.len();
            let mut out = Vec::with_capacity(len);
            for index in 0..len {
                let item = range.element(index)?;
                out.push(complex_scalar(&item)?);
            }
            Ok(out)
        }
        other => Err(ValueError::TypeMismatch {
            expected,
            found: other.kind(),
        }),
    }
}

/// Build a numeric vector value from real components.
pub(crate) fn real_vector_value(
    values: impl IntoIterator<Item = f64>,
) -> Result<Value, ValueError> {
    let mut data = Vec::new();
    for value in values {
        data.push(Value::Number(Number::real(value)?));
    }
    Value::vector(data)
}

/// Shift a cyclic index by `-shift` modulo `len`.
pub(crate) fn roll_index(index: usize, shift: usize, len: usize) -> usize {
    if len == 0 {
        return 0;
    }
    (index + len - (shift % len)) % len
}
