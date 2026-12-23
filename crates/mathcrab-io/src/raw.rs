//! Plain text and raw binary file operations (`READTEXT`, `WRITETEXT`, `READBIN`, `WRITEBIN`).

use std::path::Path;

use crate::error::IoError;
use crate::policy::{IoPolicy, strip_utf8_bom};

/// Read a UTF-8 text file (`READTEXT`).
///
/// The file is read in full subject to the policy's size cap; invalid UTF-8 is
/// rejected rather than lossily replaced.
///
/// # Errors
///
/// Returns [`IoError`] for policy violations or non-UTF-8 contents.
pub fn read_text(policy: &IoPolicy, path: impl AsRef<Path>) -> Result<String, IoError> {
    let bytes = policy.read_bytes(path)?;
    std::str::from_utf8(strip_utf8_bom(&bytes))
        .map(str::to_string)
        .map_err(|error| IoError::invalid(format!("text file is not valid UTF-8: {error}")))
}

/// Write a UTF-8 text file (`WRITETEXT`), truncating any existing file.
///
/// # Errors
///
/// Returns [`IoError`] for policy violations or filesystem failures.
pub fn write_text(policy: &IoPolicy, path: impl AsRef<Path>, text: &str) -> Result<(), IoError> {
    policy.write_bytes(path, text.as_bytes())
}

/// Read a raw binary file (`READBIN`), subject to the policy's size cap.
///
/// # Errors
///
/// Returns [`IoError`] for policy violations or filesystem failures.
pub fn read_bin(policy: &IoPolicy, path: impl AsRef<Path>) -> Result<Vec<u8>, IoError> {
    policy.read_bytes(path)
}

/// Write a raw binary file (`WRITEBIN`), truncating any existing file.
///
/// # Errors
///
/// Returns [`IoError`] for policy violations or filesystem failures.
pub fn write_bin(policy: &IoPolicy, path: impl AsRef<Path>, bytes: &[u8]) -> Result<(), IoError> {
    policy.write_bytes(path, bytes)
}
