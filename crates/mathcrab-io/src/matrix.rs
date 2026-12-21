//! Crate-local matrix and cell value types independent of `mathcrab-core`.

use std::fmt;

use crate::error::IoError;

/// Maximum number of cells allowed in a [`Matrix`] (4,000,000).
pub const MAX_MATRIX_CELLS: usize = 4_000_000;

/// One cell in a mixed numeric/text/spreadsheet matrix.
#[derive(Debug, Clone, PartialEq)]
pub enum CellValue {
    /// No value (blank CSV field or absent spreadsheet cell).
    Empty,
    /// Finite floating-point value.
    Number(f64),
    /// Text value.
    Text(String),
    /// Boolean value.
    Bool(bool),
}

impl CellValue {
    /// Return `true` when the cell is [`CellValue::Empty`].
    #[must_use]
    pub fn is_empty(&self) -> bool {
        matches!(self, Self::Empty)
    }

    /// Borrow the number when this cell is [`CellValue::Number`].
    #[must_use]
    pub fn as_number(&self) -> Option<f64> {
        match self {
            Self::Number(value) => Some(*value),
            _ => None,
        }
    }

    /// Borrow the text when this cell is [`CellValue::Text`].
    #[must_use]
    pub fn as_text(&self) -> Option<&str> {
        match self {
            Self::Text(value) => Some(value.as_str()),
            _ => None,
        }
    }

    /// Borrow the boolean when this cell is [`CellValue::Bool`].
    #[must_use]
    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Self::Bool(value) => Some(*value),
            _ => None,
        }
    }
}

impl From<f64> for CellValue {
    fn from(value: f64) -> Self {
        Self::Number(value)
    }
}

impl From<String> for CellValue {
    fn from(value: String) -> Self {
        Self::Text(value)
    }
}

impl From<&str> for CellValue {
    fn from(value: &str) -> Self {
        Self::Text(value.to_string())
    }
}

impl From<bool> for CellValue {
    fn from(value: bool) -> Self {
        Self::Bool(value)
    }
}

/// Rectangular row-major matrix of [`CellValue`].
#[derive(Debug, Clone, PartialEq)]
pub struct Matrix {
    rows: usize,
    cols: usize,
    data: Vec<CellValue>,
}

impl Matrix {
    /// Create an empty-valued `rows × cols` matrix.
    ///
    /// Returns [`IoError::InvalidRange`] if the cell count exceeds
    /// [`MAX_MATRIX_CELLS`].
    pub fn new(rows: usize, cols: usize) -> Result<Self, IoError> {
        let total = rows
            .checked_mul(cols)
            .filter(|total| *total <= MAX_MATRIX_CELLS)
            .ok_or_else(|| {
                IoError::range(format!(
                    "matrix of {rows} x {cols} cells exceeds limit of {MAX_MATRIX_CELLS}"
                ))
            })?;
        Ok(Self {
            rows,
            cols,
            data: vec![CellValue::Empty; total],
        })
    }

    /// Build a rectangular matrix from rows, rejecting ragged input.
    pub fn from_rows(rows: Vec<Vec<CellValue>>) -> Result<Self, IoError> {
        let row_count = rows.len();
        let col_count = rows.first().map_or(0, Vec::len);
        for (index, row) in rows.iter().enumerate() {
            if row.len() != col_count {
                return Err(IoError::invalid(format!(
                    "ragged matrix: row {index} has {} columns, expected {col_count}",
                    row.len()
                )));
            }
        }
        let total = row_count.checked_mul(col_count).ok_or_else(|| {
            IoError::range(format!(
                "matrix dimensions {row_count} x {col_count} overflow"
            ))
        })?;
        if total > MAX_MATRIX_CELLS {
            return Err(IoError::range(format!(
                "matrix of {row_count} x {col_count} cells exceeds limit of {MAX_MATRIX_CELLS}"
            )));
        }
        Ok(Self {
            rows: row_count,
            cols: col_count,
            data: rows.into_iter().flatten().collect(),
        })
    }

    /// Build a matrix from finite numeric rows.
    pub fn from_numeric_rows(rows: &[Vec<f64>]) -> Result<Self, IoError> {
        let cell_rows = rows
            .iter()
            .enumerate()
            .map(|(row_index, row)| {
                row.iter()
                    .enumerate()
                    .map(|(col_index, value)| {
                        if value.is_finite() {
                            Ok(CellValue::Number(*value))
                        } else {
                            Err(IoError::invalid(format!(
                                "non-finite number at row {row_index}, column {col_index}"
                            )))
                        }
                    })
                    .collect::<Result<Vec<_>, IoError>>()
            })
            .collect::<Result<Vec<_>, IoError>>()?;
        Self::from_rows(cell_rows)
    }

    /// Extract a rectangular matrix of finite numbers, rejecting other cell types.
    pub fn to_numeric_rows(&self) -> Result<Vec<Vec<f64>>, IoError> {
        let mut rows = Vec::with_capacity(self.rows);
        for row in 0..self.rows {
            let mut values = Vec::with_capacity(self.cols);
            for col in 0..self.cols {
                match self.get(row, col) {
                    Some(CellValue::Number(value)) if value.is_finite() => values.push(*value),
                    Some(other) => {
                        return Err(IoError::invalid(format!(
                            "expected finite number at row {row}, column {col}, found {}",
                            describe_cell(other)
                        )));
                    }
                    None => {
                        return Err(IoError::invalid(format!(
                            "cell ({row}, {col}) is out of bounds"
                        )));
                    }
                }
            }
            rows.push(values);
        }
        Ok(rows)
    }

    /// Number of rows.
    #[must_use]
    pub fn rows(&self) -> usize {
        self.rows
    }

    /// Number of columns.
    #[must_use]
    pub fn cols(&self) -> usize {
        self.cols
    }

    /// Total number of cells.
    #[must_use]
    pub fn len(&self) -> usize {
        self.data.len()
    }

    /// Whether the matrix has no cells.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.data.is_empty()
    }

    /// Borrow the cell at zero-based `(row, col)`.
    #[must_use]
    pub fn get(&self, row: usize, col: usize) -> Option<&CellValue> {
        let index = self.index(row, col)?;
        self.data.get(index)
    }

    /// Mutably borrow the cell at zero-based `(row, col)`.
    #[must_use]
    pub fn get_mut(&mut self, row: usize, col: usize) -> Option<&mut CellValue> {
        let index = self.index(row, col)?;
        self.data.get_mut(index)
    }

    /// Set the cell at zero-based `(row, col)`.
    pub fn set(&mut self, row: usize, col: usize, value: CellValue) -> Result<(), IoError> {
        let index = self.index(row, col).ok_or_else(|| {
            IoError::range(format!(
                "cell ({row}, {col}) is outside {} x {} matrix",
                self.rows, self.cols
            ))
        })?;
        self.data[index] = value;
        Ok(())
    }

    /// Borrow one row's cells.
    #[must_use]
    pub fn row(&self, row: usize) -> Option<&[CellValue]> {
        let start = row.checked_mul(self.cols)?;
        let end = start.checked_add(self.cols)?;
        self.data.get(start..end)
    }

    /// Clone the matrix into nested row vectors.
    #[must_use]
    pub fn to_rows(&self) -> Vec<Vec<CellValue>> {
        (0..self.rows)
            .map(|row| {
                let start = row * self.cols;
                self.data[start..start + self.cols].to_vec()
            })
            .collect()
    }

    fn index(&self, row: usize, col: usize) -> Option<usize> {
        if row >= self.rows || col >= self.cols {
            return None;
        }
        row.checked_mul(self.cols)?.checked_add(col)
    }
}

impl fmt::Display for CellValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => Ok(()),
            Self::Number(value) => write!(f, "{value}"),
            Self::Text(value) => f.write_str(value),
            Self::Bool(value) => write!(f, "{value}"),
        }
    }
}

pub(crate) fn describe_cell(value: &CellValue) -> &'static str {
    match value {
        CellValue::Empty => "empty",
        CellValue::Number(_) => "number",
        CellValue::Text(_) => "text",
        CellValue::Bool(_) => "boolean",
    }
}

/// Deterministic textual formatting for finite numbers.
pub(crate) fn format_number(value: f64) -> Result<String, IoError> {
    if !value.is_finite() {
        return Err(IoError::invalid("cannot write non-finite number"));
    }
    // Normalize -0.0 so round-trips are deterministic.
    let normalized = if value == 0.0 { 0.0 } else { value };
    Ok(normalized.to_string())
}
