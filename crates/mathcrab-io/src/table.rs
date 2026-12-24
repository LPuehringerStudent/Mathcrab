//! Text files with columns (`READFILE`, `WRITEFILE`).

use std::path::Path;

use crate::error::IoError;
use crate::matrix::{CellValue, MAX_MATRIX_CELLS, Matrix};
use crate::policy::{IoPolicy, strip_utf8_bom};

/// How the columns of a text file are told apart.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Columns {
    /// By tabs, commas, semicolons or spaces, whichever the file uses.
    Delimited,
    /// By their width in characters, for each column.
    Fixed(Vec<usize>),
}

/// The first and last row or column to read, counted from 0. Without a last
/// one, everything from the first on is read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Span {
    /// First row or column.
    pub first: usize,
    /// Last row or column, included.
    pub last: Option<usize>,
}

impl Span {
    /// Whether the span contains `index`.
    #[must_use]
    pub fn contains(self, index: usize) -> bool {
        index >= self.first && self.last.is_none_or(|last| index <= last)
    }

    /// The part of `len` items in the span.
    fn within(self, len: usize) -> std::ops::Range<usize> {
        let end = self.last.map_or(len, |last| len.min(last + 1));
        self.first.min(end)..end
    }
}

/// Which part of a table is read, and how its numbers are written.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TableOptions {
    /// Rows to read. Blank lines below the first one aren't counted.
    pub rows: Span,
    /// Columns to read.
    pub cols: Span,
    /// Whether numbers have a comma for the decimal point.
    pub decimal_comma: bool,
}

impl TableOptions {
    /// The selected rows and columns of a whole table.
    ///
    /// # Errors
    ///
    /// Returns [`IoError`] when there is nothing in the selection.
    pub fn select(&self, table: &Matrix) -> Result<Matrix, IoError> {
        let cols = self.cols.within(table.cols());
        let rows = self.rows.within(table.rows()).map(|row| {
            let cells = cols.clone().map(|col| table.get(row, col));
            cells
                .map(|cell| cell.cloned().unwrap_or(CellValue::Empty))
                .collect()
        });
        full_table(rows.collect())
    }
}

/// Rows filled up to the same length.
fn full_table(mut rows: Vec<Vec<CellValue>>) -> Result<Matrix, IoError> {
    let cols = rows.iter().map(Vec::len).max().unwrap_or(0);
    if cols == 0 {
        return Err(IoError::invalid(
            "there is nothing in these rows and columns",
        ));
    }
    if rows.len().saturating_mul(cols) > MAX_MATRIX_CELLS {
        return Err(IoError::invalid("the table is too large"));
    }
    for row in &mut rows {
        row.resize(cols, CellValue::Empty);
    }
    Matrix::from_rows(rows)
}

/// Read a text file with columns (`READFILE`).
///
/// # Errors
///
/// Returns [`IoError`] for policy violations, text that isn't UTF-8, or an
/// empty selection.
pub fn read_table(
    policy: &IoPolicy,
    path: impl AsRef<Path>,
    columns: &Columns,
    options: &TableOptions,
) -> Result<Matrix, IoError> {
    let bytes = policy.read_bytes(path)?;
    let text = std::str::from_utf8(strip_utf8_bom(&bytes))
        .map_err(|error| IoError::invalid(format!("text file is not valid UTF-8: {error}")))?;
    let lines = || {
        text.lines()
            .skip(options.rows.first)
            .filter(|line| line.contains(|c: char| !matches!(c, ' ' | '\t' | ',' | ';')))
    };
    let delimiter = delimiter_of(lines().take(5));
    let count = options.rows.last.map_or(usize::MAX, |last| {
        (last + 1).saturating_sub(options.rows.first)
    });
    let rows = lines().take(count).map(|line| {
        let mut fields = match columns {
            Columns::Fixed(widths) => fixed_fields(line, widths),
            Columns::Delimited => delimited_fields(line, delimiter),
        };
        if fields.last().is_some_and(|field| field.trim().is_empty()) {
            fields.pop();
        }
        let fields = &fields[options.cols.within(fields.len())];
        let cell = |field: &String| parse_cell(field.trim(), options.decimal_comma);
        fields.iter().map(cell).collect()
    });
    full_table(rows.collect())
}

/// The delimiter that some of the lines have: a tab before a semicolon before
/// a comma before spaces.
fn delimiter_of<'a>(lines: impl Iterator<Item = &'a str>) -> char {
    let lines: Vec<_> = lines.collect();
    ['\t', ';', ',', ' ']
        .into_iter()
        .find(|&delimiter| lines.iter().any(|line| line.contains(delimiter)))
        .unwrap_or(',')
}

/// Fields between delimiters. One in quotes may contain the delimiter.
fn delimited_fields(line: &str, delimiter: char) -> Vec<String> {
    let mut fields = vec![String::new()];
    let mut quoted = false;
    for c in line.chars() {
        let is_new = fields.last().is_some_and(|field| field.trim().is_empty());
        if c == '"' && (quoted || is_new) {
            quoted = !quoted;
        }
        match fields.last_mut() {
            Some(field) if quoted || c != delimiter => field.push(c),
            // Any number of spaces is one delimiter.
            Some(field) if delimiter == ' ' && field.is_empty() => {}
            _ => fields.push(String::new()),
        }
    }
    fields
}

fn fixed_fields(line: &str, widths: &[usize]) -> Vec<String> {
    let mut chars = line.chars();
    let fields = widths
        .iter()
        .map(|&width| chars.by_ref().take(width).collect());
    fields.collect()
}

fn parse_cell(field: &str, decimal_comma: bool) -> CellValue {
    if field.is_empty() {
        return CellValue::Empty;
    }
    if let Some(value) = parse_number(field, decimal_comma) {
        return CellValue::Number(value);
    }
    let text = field.strip_prefix('"').unwrap_or(field);
    let text = text.strip_suffix('"').unwrap_or(text);
    CellValue::Text(text.replace("\"\"", "\""))
}

/// A number, also with groups of three digits as in `1,234,567.8`.
fn parse_number(field: &str, decimal_comma: bool) -> Option<f64> {
    let (point, group) = if decimal_comma {
        (',', '.')
    } else {
        ('.', ',')
    };
    if !field.starts_with(|c: char| c.is_ascii_digit() || c == '+' || c == '-' || c == point) {
        return None;
    }
    let (whole, rest) = field.split_at(field.find(point).unwrap_or(field.len()));
    let mut groups = whole.split(group);
    let first = groups.next().unwrap_or_default();
    let mut number = first.to_owned();
    for digits in groups {
        if digits.len() != 3 || !first.ends_with(|c: char| c.is_ascii_digit()) {
            return None;
        }
        number.push_str(digits);
    }
    number.push_str(&rest.replacen(point, ".", 1));
    let value: f64 = number.parse().ok()?;
    value.is_finite().then_some(value)
}

/// Write a table with tabs between the columns (`WRITEFILE`).
///
/// # Errors
///
/// Returns [`IoError`] for policy violations or filesystem failures.
pub fn write_table(
    policy: &IoPolicy,
    path: impl AsRef<Path>,
    matrix: &Matrix,
) -> Result<(), IoError> {
    let mut out = String::new();
    for row in 0..matrix.rows() {
        for col in 0..matrix.cols() {
            if col > 0 {
                out.push('\t');
            }
            match matrix.get(row, col) {
                Some(CellValue::Number(value)) => out.push_str(&value.to_string()),
                Some(CellValue::Bool(value)) => out.push(if *value { '1' } else { '0' }),
                Some(CellValue::Text(text)) => {
                    if text.contains(['\t', '\n', '"']) {
                        out.push('"');
                        out.push_str(&text.replace('"', "\"\""));
                        out.push('"');
                    } else {
                        out.push_str(text);
                    }
                }
                Some(CellValue::Empty) | None => {}
            }
        }
        out.push('\n');
    }
    policy.write_bytes(path, out.as_bytes())
}
