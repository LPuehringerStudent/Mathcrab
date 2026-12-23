//! Whitespace-delimited numeric matrix files (`READPRN` / `WRITEPRN` / `APPENDPRN`).

use std::path::Path;

use crate::error::IoError;
use crate::matrix::{CellValue, Matrix};
use crate::policy::{IoPolicy, strip_utf8_bom};

/// Options controlling PRN numeric formatting (`WRITEPRN` / `APPENDPRN`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PrnWriteOptions {
    /// Digits after the decimal point (`0..=17`).
    pub precision: usize,
    /// Minimum right-aligned column width; `0` disables padding.
    pub column_width: usize,
}

impl Default for PrnWriteOptions {
    fn default() -> Self {
        Self {
            precision: 6,
            column_width: 12,
        }
    }
}

impl PrnWriteOptions {
    /// Set fixed decimal precision.
    #[must_use]
    pub fn with_precision(mut self, precision: usize) -> Self {
        self.precision = precision;
        self
    }

    /// Set minimum column width.
    #[must_use]
    pub fn with_column_width(mut self, column_width: usize) -> Self {
        self.column_width = column_width;
        self
    }
}

/// Read a whitespace-delimited numeric matrix (`READPRN`).
///
/// Blank lines are ignored. Every non-empty line must contain the same number
/// of finite numeric fields; ragged or non-numeric input fails closed.
///
/// # Errors
///
/// Returns [`IoError`] for policy violations, non-UTF-8 input, non-numeric
/// tokens, non-finite values, ragged columns, or excessive dimensions.
pub fn read_prn(policy: &IoPolicy, path: impl AsRef<Path>) -> Result<Matrix, IoError> {
    let bytes = policy.read_bytes(path)?;
    parse_prn_bytes(&bytes)
}

/// Write a finite numeric [`Matrix`] as whitespace-delimited text (`WRITEPRN`).
///
/// Columns are padded to [`PrnWriteOptions::column_width`] and joined by one
/// space; every row ends with `\n`.
///
/// # Errors
///
/// Returns [`IoError`] for policy violations, non-numeric/non-finite cells, or
/// invalid precision (`> 17`).
pub fn write_prn(
    policy: &IoPolicy,
    path: impl AsRef<Path>,
    matrix: &Matrix,
    options: &PrnWriteOptions,
) -> Result<(), IoError> {
    let content = format_prn(matrix, options)?;
    policy.write_bytes(path, content.as_bytes())
}

/// Append rows to an existing PRN file, or create it if absent (`APPENDPRN`).
///
/// The existing file must be a valid PRN matrix with the same column count as
/// `matrix`. A newline is inserted when the existing file does not end with
/// one. The combined file is still subject to the policy's size cap.
///
/// # Errors
///
/// Returns [`IoError`] for policy violations, column mismatches, malformed
/// existing content, non-numeric cells, or a combined file exceeding the cap.
pub fn append_prn(
    policy: &IoPolicy,
    path: impl AsRef<Path>,
    matrix: &Matrix,
    options: &PrnWriteOptions,
) -> Result<(), IoError> {
    let input = path.as_ref();
    if policy.is_read_only() {
        return Err(IoError::ReadOnly {
            path: input.to_path_buf(),
        });
    }
    let addition = format_prn(matrix, options)?;

    let existing = match policy.read_bytes(input) {
        Ok(bytes) => Some(bytes),
        Err(IoError::Io { source, .. }) if source.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => return Err(error),
    };

    let mut combined = existing.unwrap_or_default();
    if !combined.is_empty() {
        let existing_matrix = parse_prn_bytes(&combined)?;
        if !existing_matrix.is_empty() && existing_matrix.cols() != matrix.cols() {
            return Err(IoError::invalid(format!(
                "cannot append {} columns to existing PRN with {} columns",
                matrix.cols(),
                existing_matrix.cols()
            )));
        }
        if !combined.ends_with(b"\n") {
            combined.push(b'\n');
        }
    }
    combined.extend_from_slice(addition.as_bytes());
    policy.write_bytes(input, &combined)
}

fn format_prn(matrix: &Matrix, options: &PrnWriteOptions) -> Result<String, IoError> {
    if options.precision > 17 {
        return Err(IoError::invalid(format!(
            "PRN precision {} exceeds maximum of 17",
            options.precision
        )));
    }
    let mut output = String::new();
    for row in 0..matrix.rows() {
        for col in 0..matrix.cols() {
            if col > 0 {
                output.push(' ');
            }
            let Some(CellValue::Number(value)) = matrix.get(row, col) else {
                return Err(IoError::invalid(format!(
                    "PRN matrix cell ({row}, {col}) is not a number"
                )));
            };
            let normalized = if *value == 0.0 { 0.0 } else { *value };
            let formatted = format!("{:.*}", options.precision, normalized);
            if options.column_width == 0 {
                output.push_str(&formatted);
            } else {
                let width = options.column_width;
                output.push_str(&format!("{formatted:>width$}"));
            }
        }
        output.push('\n');
    }
    Ok(output)
}

fn parse_prn_bytes(bytes: &[u8]) -> Result<Matrix, IoError> {
    let text = std::str::from_utf8(strip_utf8_bom(bytes))
        .map_err(|error| IoError::invalid(format!("PRN input is not valid UTF-8: {error}")))?;
    let mut rows: Vec<Vec<CellValue>> = Vec::new();
    let mut expected_cols: Option<usize> = None;
    for (line_index, line) in text.lines().enumerate() {
        let line_number = line_index + 1;
        let tokens: Vec<&str> = line.split_whitespace().collect();
        if tokens.is_empty() {
            continue;
        }
        if let Some(expected) = expected_cols {
            if tokens.len() != expected {
                return Err(IoError::parse(
                    line_number,
                    format!(
                        "expected {expected} numeric columns, found {}",
                        tokens.len()
                    ),
                ));
            }
        } else {
            expected_cols = Some(tokens.len());
        }
        let total = rows
            .len()
            .checked_add(1)
            .and_then(|row_count| row_count.checked_mul(tokens.len()))
            .ok_or_else(|| IoError::range("PRN matrix dimensions overflow"))?;
        if total > crate::matrix::MAX_MATRIX_CELLS {
            return Err(IoError::range(format!(
                "PRN matrix exceeds limit of {} cells",
                crate::matrix::MAX_MATRIX_CELLS
            )));
        }
        let mut row = Vec::with_capacity(tokens.len());
        for token in tokens {
            let value: f64 = token.parse().map_err(|_| {
                IoError::parse(line_number, format!("invalid numeric token '{token}'"))
            })?;
            if !value.is_finite() {
                return Err(IoError::parse(
                    line_number,
                    format!("non-finite numeric token '{token}'"),
                ));
            }
            row.push(CellValue::Number(value));
        }
        rows.push(row);
    }
    Matrix::from_rows(rows)
}
