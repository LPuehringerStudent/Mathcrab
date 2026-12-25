//! Pure-Rust built-in engineering function library.
//!
//! The module is split by Mathcad function family.  `dispatch` is the single
//! entry point used by the evaluator for names not already handled by the
//! core operator/linear-algebra dispatch, and [`all_function_docs`] exposes a
//! static metadata table for the Functions browser.

use std::borrow::Cow;
use std::sync::atomic::AtomicU64;

mod association;
pub(crate) mod bessel;
pub(crate) mod bessel_complex;
pub(crate) mod complex;
pub(crate) mod data_analysis;
mod dd;
pub(crate) mod doe;
mod finance;
pub(crate) mod fitting;
mod format;
pub(crate) mod hypergeometric;
pub(crate) mod image;
pub(crate) mod integral_functions;
pub(crate) mod interpolation;
pub(crate) mod least_squares;
mod mixed_units;
mod piecewise;
pub(crate) mod points;
mod prob;
mod registry;
mod signal;
pub(crate) mod special;
mod spline_fit;
mod stats;
mod strings;
mod table;
mod trig;
pub(crate) mod util;

pub use mixed_units::split_mixed_unit;
pub use registry::{FunctionCategory, FunctionDoc, all_function_docs, function_doc, scaled_name};

use crate::error::ValueError;
use crate::numeric::Number;
use crate::value::{Value, ValueKind};

/// Value of a special function, such as `Si` or `Jn`, for plain numbers.
///
/// `None` when there is no such function, or it has no finite value there.
pub fn special_function_value(name: &str, args: &[Number]) -> Option<Number> {
    let args: Vec<_> = args.iter().copied().map(Value::Number).collect();
    let key = scaled_name(name).to_ascii_lowercase();
    let result = special::dispatch(name, &key, &args).or_else(|| bessel::dispatch(&key, &args))?;
    match result {
        Ok(Value::Number(value)) => {
            (value.re().is_finite() && value.im().is_finite()).then_some(value)
        }
        _ => None,
    }
}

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
    if !crate::eval::accepts_missing_values(name)
        && let Some(sentinel) = util::sentinel_arg(args)
    {
        return Some(Ok(sentinel));
    }
    if let Some(result) = trig::dispatch(name, args) {
        return Some(result);
    }
    if let Some(result) = piecewise::dispatch(name, args) {
        return Some(result);
    }
    if let Some(result) = special::dispatch(original, name, args) {
        return Some(result);
    }
    if let Some(result) = bessel::dispatch(name, args) {
        return Some(result);
    }
    if let Some(result) = strings::dispatch(name, args, origin) {
        return Some(result);
    }
    if let Some(result) = mixed_units::dispatch(original, &columns_as_vectors(args)) {
        return Some(result);
    }
    if let Some(result) = points::dispatch(name, &columns_as_vectors(args)) {
        return Some(result);
    }
    if let Some(result) = finance::dispatch(name, args) {
        return Some(result);
    }
    if let Some(result) = stats::dispatch(original, name, args) {
        return Some(result);
    }
    if let Some(result) = association::dispatch(name, args)
        .or_else(|| least_squares::dispatch(name, args))
        .or_else(|| spline_fit::dispatch(name, args))
    {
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

/// The arguments with every matrix of one column turned into a vector.
pub(crate) fn columns_as_vectors(args: &[Value]) -> Cow<'_, [Value]> {
    let is_column = |value: &Value| matches!(value, Value::Matrix(matrix) if matrix.cols == 1);
    if !args.iter().any(is_column) {
        return Cow::Borrowed(args);
    }
    let values = args.iter().map(|value| match value {
        Value::Matrix(matrix) if matrix.cols == 1 => Value::Vector(matrix.data.clone()),
        other => other.clone(),
    });
    Cow::Owned(values.collect())
}

/// Whether a function of numbers works on each element of vector arguments.
pub(crate) fn maps_over_vectors(name: &str, args: &[Value]) -> bool {
    // Distributions map over the first argument themselves.
    let parameters_are_lists = || {
        args.iter()
            .skip(1)
            .any(|arg| !matches!(arg, Value::Number(_)))
    };
    matches!(
        name,
        "sin"
            | "cos"
            | "tan"
            | "cot"
            | "sec"
            | "csc"
            | "asin"
            | "acos"
            | "atan"
            | "acot"
            | "asec"
            | "acsc"
            | "sinh"
            | "cosh"
            | "tanh"
            | "coth"
            | "sech"
            | "csch"
            | "asinh"
            | "acosh"
            | "atanh"
            | "acoth"
            | "asech"
            | "acsch"
            | "sinc"
            | "angle"
            | "atan2"
            | "exp"
            | "ln"
            | "ln0"
            | "log"
            | "log10"
            | "log2"
            | "sqrt"
            | "cbrt"
            | "factorial"
            | "fact"
            | "re"
            | "im"
            | "arg"
            | "conj"
            | "csgn"
            | "sign"
            | "floor"
            | "ceil"
            | "trunc"
            | "round"
            | "mod"
            | "erf"
            | "erfc"
            | "Φ"
            | "phi"
            | "heaviside"
            | "δ"
            | "Δ"
            | "delta"
            | "Γ"
            | "gamma"
            | "lnΓ"
            | "lnγ"
            | "lngamma"
            | "psi"
            | "ibeta"
            | "igamma"
            | "leg"
            | "tcheb"
            | "ucheb"
            | "her"
            | "lag"
            | "jac"
            | "j0"
            | "j1"
            | "y0"
            | "y1"
            | "i0"
            | "i1"
            | "k0"
            | "k1"
            | "jn"
            | "yn"
            | "in"
            | "kn"
            | "js"
            | "ys"
            | "ai"
            | "bi"
            | "dai"
            | "dbi"
            | "ai.sc"
            | "bi.sc"
            | "dai.sc"
            | "dbi.sc"
            | "j0.sc"
            | "j1.sc"
            | "jn.sc"
            | "y0.sc"
            | "y1.sc"
            | "yn.sc"
            | "i0.sc"
            | "i1.sc"
            | "in.sc"
            | "k0.sc"
            | "k1.sc"
            | "kn.sc"
            | "h1"
            | "h1.sc"
            | "h2"
            | "h2.sc"
            | "ber"
            | "bei"
            | "beta"
            | "chi"
            | "ci"
            | "dilog"
            | "ei"
            | "elliptice"
            | "ellipticf"
            | "elliptick"
            | "ellipticpi"
            | "fact2"
            | "fresnelc"
            | "fresnels"
            | "isprime"
            | "lambertw"
            | "li"
            | "numer"
            | "denom"
            | "polylog"
            | "shi"
            | "si"
            | "zeta"
    ) || (prob::is_distribution(name) && parameters_are_lists())
}

/// Extract a finite real scalar from a dimensionless number.
pub(crate) fn real_scalar(value: &Value, expected: &'static str) -> Result<f64, ValueError> {
    match value {
        Value::Number(Number::Real(x)) => Ok(*x),
        Value::Bool(flag) => Ok(f64::from(u8::from(*flag))),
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
        Value::Bool(flag) => Ok((f64::from(u8::from(*flag)), 0.0)),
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
