//! Engineering built-in function library and metadata registry.

mod airy;
mod bessel;
mod finance;
mod helpers;
mod orthogonal;
mod piecewise;
mod registry;
mod special;
mod strings;
mod trig;

use crate::error::ValueError;
use crate::value::Value;

pub use registry::{FUNCTION_DOCS, FunctionDoc, function_doc, function_docs};

/// Dispatch the extended engineering built-ins added by WP-26.
///
/// `original` preserves non-ASCII spelling (for example `Φ` and `δ`) while
/// `lowered` is the ASCII-lowercased dispatch key already computed by the
/// evaluator.
pub(crate) fn dispatch(
    original: &str,
    lowered: &str,
    args: &[Value],
    origin: i64,
) -> Option<Result<Value, ValueError>> {
    if let Some(result) = trig::dispatch(lowered, args) {
        return Some(result);
    }
    if let Some(result) = piecewise::dispatch(original, lowered, args) {
        return Some(result);
    }
    if let Some(result) = special::dispatch(original, lowered, args) {
        return Some(result);
    }
    if let Some(result) = bessel::dispatch(lowered, args) {
        return Some(result);
    }
    if let Some(result) = airy::dispatch(lowered, args) {
        return Some(result);
    }
    if let Some(result) = orthogonal::dispatch(lowered, args) {
        return Some(result);
    }
    if let Some(result) = strings::dispatch(lowered, args, origin) {
        return Some(result);
    }
    if let Some(result) = finance::dispatch(lowered, args) {
        return Some(result);
    }
    None
}
