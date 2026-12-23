//! Delimited text (CSV) reading and writing (`READCSV` / `WRITECSV`).

use std::ops::RangeInclusive;
use std::path::Path;

use crate::error::IoError;
use crate::matrix::{CellValue, Matrix, format_number};
use crate::policy::{IoPolicy, strip_utf8_bom};

/// How bare empty CSV fields are converted into matrix cells.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum EmptyCellMode {
    /// Leave the cell as [`CellValue::Empty`].
    #[default]
    Empty,
    /// Convert the cell to [`CellValue::Text`] containing an empty string.
    Text,
    /// Convert the cell to [`CellValue::Number`] with value `0.0`.
    Zero,
}

/// Options for [`read_csv`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CsvReadOptions {
    /// Field delimiter (default `,`). Must not be `"`, CR, LF, or NUL.
    pub delimiter: char,
    /// Inclusive zero-based row range applied after any skipped header.
    pub row_range: Option<RangeInclusive<usize>>,
    /// Inclusive zero-based column range.
    pub col_range: Option<RangeInclusive<usize>>,
    /// Conversion for bare (unquoted) empty fields.
    pub empty_cell: EmptyCellMode,
    /// Skip the first record as a header before applying `row_range`.
    pub skip_header: bool,
    /// Trim leading/trailing whitespace on unquoted fields before parsing.
    pub trim: bool,
}

impl Default for CsvReadOptions {
    fn default() -> Self {
        Self {
            delimiter: ',',
            row_range: None,
            col_range: None,
            empty_cell: EmptyCellMode::Empty,
            skip_header: false,
            trim: true,
        }
    }
}

impl CsvReadOptions {
    /// Set the field delimiter.
    #[must_use]
    pub fn with_delimiter(mut self, delimiter: char) -> Self {
        self.delimiter = delimiter;
        self
    }

    /// Restrict reading to an inclusive zero-based row range.
    #[must_use]
    pub fn with_row_range(mut self, range: RangeInclusive<usize>) -> Self {
        self.row_range = Some(range);
        self
    }

    /// Restrict reading to an inclusive zero-based column range.
    #[must_use]
    pub fn with_col_range(mut self, range: RangeInclusive<usize>) -> Self {
        self.col_range = Some(range);
        self
    }

    /// Set bare empty-field handling.
    #[must_use]
    pub fn with_empty_cell(mut self, mode: EmptyCellMode) -> Self {
        self.empty_cell = mode;
        self
    }

    /// Skip the first record as a header.
    #[must_use]
    pub fn with_skip_header(mut self, skip: bool) -> Self {
        self.skip_header = skip;
        self
    }

    /// Trim unquoted fields before parsing.
    #[must_use]
    pub fn with_trim(mut self, trim: bool) -> Self {
        self.trim = trim;
        self
    }
}

/// Options for [`write_csv`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CsvWriteOptions {
    /// Field delimiter (default `,`). Must not be `"`, CR, LF, or NUL.
    pub delimiter: char,
}

impl Default for CsvWriteOptions {
    fn default() -> Self {
        Self { delimiter: ',' }
    }
}

impl CsvWriteOptions {
    /// Set the field delimiter.
    #[must_use]
    pub fn with_delimiter(mut self, delimiter: char) -> Self {
        self.delimiter = delimiter;
        self
    }
}

/// Read a delimited text file into a rectangular mixed-value [`Matrix`].
///
/// Unquoted fields are parsed as finite numbers, booleans (`true`/`false`), or
/// text; quoted fields are always text and preserve whitespace and embedded
/// delimiters/newlines. Bare empty fields follow [`CsvReadOptions::empty_cell`].
///
/// # Errors
///
/// Returns [`IoError`] for policy violations, malformed quoting, invalid
/// ranges, or non-UTF-8 input.
pub fn read_csv(
    policy: &IoPolicy,
    path: impl AsRef<Path>,
    options: &CsvReadOptions,
) -> Result<Matrix, IoError> {
    validate_delimiter(options.delimiter)?;
    let bytes = policy.read_bytes(path)?;
    let text = std::str::from_utf8(strip_utf8_bom(&bytes))
        .map_err(|error| IoError::invalid(format!("CSV input is not valid UTF-8: {error}")))?;

    let mut records = parse_records(text, options.delimiter)?;
    if options.skip_header && !records.is_empty() {
        records.remove(0);
    }

    if let Some(range) = &options.row_range
        && range.start() > range.end()
    {
        return Err(IoError::range(format!(
            "row range {}..={} is reversed",
            range.start(),
            range.end()
        )));
    }
    if let Some(range) = &options.col_range
        && range.start() > range.end()
    {
        return Err(IoError::range(format!(
            "column range {}..={} is reversed",
            range.start(),
            range.end()
        )));
    }

    let selected_records: Vec<&Vec<CsvField>> = match &options.row_range {
        Some(range) => records
            .iter()
            .enumerate()
            .filter(|(index, _)| range.contains(index))
            .map(|(_, record)| record)
            .collect(),
        None => records.iter().collect(),
    };

    let width = match &options.col_range {
        Some(range) => {
            let width = range
                .end()
                .checked_sub(*range.start())
                .and_then(|d| d.checked_add(1));
            match width {
                Some(width) if width <= crate::matrix::MAX_MATRIX_CELLS => width,
                _ => {
                    return Err(IoError::range(format!(
                        "column range {}..={} is too large",
                        range.start(),
                        range.end()
                    )));
                }
            }
        }
        None => selected_records
            .iter()
            .map(|record| record.len())
            .max()
            .unwrap_or(0),
    };

    let mut rows = Vec::with_capacity(selected_records.len());
    for record in selected_records {
        let mut row = Vec::with_capacity(width);
        for col in 0..width {
            let source_col = match &options.col_range {
                Some(range) => range.start() + col,
                None => col,
            };
            let cell = match record.get(source_col) {
                Some(field) => convert_field(field, options),
                None => empty_value(options.empty_cell),
            };
            row.push(cell);
        }
        rows.push(row);
    }

    Matrix::from_rows(rows)
}

/// Write a [`Matrix`] as delimited UTF-8 text with `\n` line endings.
///
/// `Empty` cells are written as bare empty fields; `Text` cells are quoted when
/// necessary so they round-trip as text rather than being parsed as numbers or
/// booleans.
///
/// # Errors
///
/// Returns [`IoError`] for policy violations, non-finite numbers, or invalid
/// delimiters.
pub fn write_csv(
    policy: &IoPolicy,
    path: impl AsRef<Path>,
    matrix: &Matrix,
    options: &CsvWriteOptions,
) -> Result<(), IoError> {
    validate_delimiter(options.delimiter)?;
    let mut output = String::new();
    for row in 0..matrix.rows() {
        for col in 0..matrix.cols() {
            if col > 0 {
                output.push(options.delimiter);
            }
            let cell = matrix
                .get(row, col)
                .ok_or_else(|| IoError::invalid(format!("cell ({row}, {col}) out of bounds")))?;
            match cell {
                CellValue::Empty => {}
                CellValue::Number(value) => output.push_str(&format_number(*value)?),
                CellValue::Bool(value) => output.push_str(if *value { "true" } else { "false" }),
                CellValue::Text(value) => {
                    output.push_str(&format_text_field(value, options.delimiter))
                }
            }
        }
        output.push('\n');
    }
    policy.write_bytes(path, output.as_bytes())
}

fn validate_delimiter(delimiter: char) -> Result<(), IoError> {
    if matches!(delimiter, '"' | '\r' | '\n' | '\0') {
        return Err(IoError::invalid(format!(
            "CSV delimiter {delimiter:?} is not allowed"
        )));
    }
    Ok(())
}

fn format_text_field(value: &str, delimiter: char) -> String {
    let needs_quotes = value.is_empty()
        || value.contains(delimiter)
        || value.contains('"')
        || value.contains('\n')
        || value.contains('\r')
        || value.trim() != value
        || looks_like_special_literal(value);
    if !needs_quotes {
        return value.to_string();
    }
    let mut quoted = String::with_capacity(value.len() + 2);
    quoted.push('"');
    for ch in value.chars() {
        if ch == '"' {
            quoted.push('"');
        }
        quoted.push(ch);
    }
    quoted.push('"');
    quoted
}

fn looks_like_special_literal(value: &str) -> bool {
    if value.eq_ignore_ascii_case("true") || value.eq_ignore_ascii_case("false") {
        return true;
    }
    matches!(
        value.parse::<f64>(),
        Ok(number) if number.is_finite()
    )
}

#[derive(Debug)]
struct CsvField {
    raw: String,
    quoted: bool,
}

fn parse_records(input: &str, delimiter: char) -> Result<Vec<Vec<CsvField>>, IoError> {
    let mut records = Vec::new();
    let mut record: Vec<CsvField> = Vec::new();
    let mut field = String::new();
    let mut field_quoted = false;
    let mut in_quotes = false;
    let mut after_quote = false;
    let mut record_active = false;
    let mut line = 1usize;
    let mut field_count = 0usize;
    let mut chars = input.chars().peekable();

    while let Some(ch) = chars.next() {
        if in_quotes {
            if ch == '"' {
                if chars.peek() == Some(&'"') {
                    chars.next();
                    field.push('"');
                } else {
                    in_quotes = false;
                    after_quote = true;
                }
            } else {
                if ch == '\n' {
                    line += 1;
                }
                field.push(ch);
            }
            continue;
        }

        if after_quote {
            if ch == delimiter {
                push_field(
                    &mut record,
                    std::mem::take(&mut field),
                    true,
                    &mut field_count,
                )?;
                field_quoted = false;
                after_quote = false;
                record_active = true;
                continue;
            }
            if ch == '\r' || ch == '\n' {
                after_quote = false;
                if ch == '\r' && chars.peek() == Some(&'\n') {
                    chars.next();
                }
                push_field(
                    &mut record,
                    std::mem::take(&mut field),
                    true,
                    &mut field_count,
                )?;
                records.push(std::mem::take(&mut record));
                field_quoted = false;
                record_active = false;
                line += 1;
                continue;
            }
            return Err(IoError::parse(
                line,
                format!("unexpected character {ch:?} after closing quote"),
            ));
        }

        if ch == delimiter {
            push_field(
                &mut record,
                std::mem::take(&mut field),
                field_quoted,
                &mut field_count,
            )?;
            field_quoted = false;
            record_active = true;
        } else if ch == '\r' || ch == '\n' {
            if ch == '\r' && chars.peek() == Some(&'\n') {
                chars.next();
            }
            push_field(
                &mut record,
                std::mem::take(&mut field),
                field_quoted,
                &mut field_count,
            )?;
            records.push(std::mem::take(&mut record));
            field_quoted = false;
            record_active = false;
            line += 1;
        } else if ch == '"' && field.is_empty() && !field_quoted {
            in_quotes = true;
            field_quoted = true;
            record_active = true;
        } else {
            field.push(ch);
            record_active = true;
        }
    }

    if in_quotes {
        return Err(IoError::parse(line, "unterminated quoted field"));
    }
    if record_active || !record.is_empty() || !field.is_empty() || after_quote {
        push_field(
            &mut record,
            field,
            field_quoted || after_quote,
            &mut field_count,
        )?;
        records.push(record);
    }
    Ok(records)
}

fn push_field(
    record: &mut Vec<CsvField>,
    raw: String,
    quoted: bool,
    field_count: &mut usize,
) -> Result<(), IoError> {
    *field_count = field_count
        .checked_add(1)
        .ok_or_else(|| IoError::range("CSV field count overflow"))?;
    if *field_count > crate::matrix::MAX_MATRIX_CELLS {
        return Err(IoError::range(format!(
            "CSV input contains more than {} fields",
            crate::matrix::MAX_MATRIX_CELLS
        )));
    }
    record.push(CsvField { raw, quoted });
    Ok(())
}

fn convert_field(field: &CsvField, options: &CsvReadOptions) -> CellValue {
    if field.quoted {
        return CellValue::Text(field.raw.clone());
    }
    let candidate = if options.trim {
        field.raw.trim()
    } else {
        field.raw.as_str()
    };
    if candidate.is_empty() {
        return empty_value(options.empty_cell);
    }
    if candidate.eq_ignore_ascii_case("true") {
        return CellValue::Bool(true);
    }
    if candidate.eq_ignore_ascii_case("false") {
        return CellValue::Bool(false);
    }
    match candidate.parse::<f64>() {
        Ok(number) if number.is_finite() => CellValue::Number(number),
        _ => CellValue::Text(candidate.to_string()),
    }
}

fn empty_value(mode: EmptyCellMode) -> CellValue {
    match mode {
        EmptyCellMode::Empty => CellValue::Empty,
        EmptyCellMode::Text => CellValue::Text(String::new()),
        EmptyCellMode::Zero => CellValue::Number(0.0),
    }
}
