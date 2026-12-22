//! Pure-Rust built-in engineering function library.
//!
//! The module is split by Mathcad function family.  `dispatch` is the single
//! entry point used by the evaluator for names not already handled by the
//! core operator/linear-algebra dispatch, and [`all_function_docs`] exposes a
//! static metadata table for the Functions browser.

mod bessel;
mod dd;
mod finance;
mod piecewise;
mod registry;
mod special;
mod strings;
mod trig;
mod util;

pub use registry::{FunctionCategory, FunctionDoc, all_function_docs, function_doc};

use crate::error::ValueError;
use crate::value::Value;

/// Dispatch one built-in call into the standard library families.
///
/// Returns `None` when `name` is not a standard-library function so the
/// evaluator can report its normal unknown-function diagnostic.
#[inline(never)]
pub(crate) fn dispatch(
    _original: &str,
    name: &str,
    args: &[Value],
    origin: i64,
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
    None
}
