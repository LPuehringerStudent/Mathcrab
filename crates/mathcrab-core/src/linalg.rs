//! Matrix construction, decomposition, sorting, lookup, and number theory.
//!
//! The routines in this module implement the Mathcad-compatible linear
//! algebra and array builtins. Numeric decompositions operate on a private
//! complex scalar representation with partial pivoting and Householder
//! reflections, while preserving unit dimensions on the value level wherever
//! the operation is dimensionally valid (determinant, inverse, trace, norms,
//! solve, LU, QR, Cholesky, SVD, and generalized inverse).
//!
//! Because the public [`Value`] model stores flat scalar vectors and matrices,
//! multi-part results such as `lu`, `qr`, and `svd` are returned as direct
//! nested [`Value::Vector`] values whose elements are [`Value::Matrix`] or
//! [`Value::Vector`] entries. Indexing such a result (`lu(M)[0]`) returns the
//! nested factor unchanged.

mod dense;

use std::cmp::Ordering;

use mathcrab_units::Dimension;

use crate::error::ValueError;
use crate::numeric::Number;
use crate::ops::validate_matrix;
use crate::value::{Matrix, QuantityValue, Value, ValueKind};

/// Maximum number of scalar elements accepted in constructed matrices.
pub const MAX_MATRIX_LEN: usize = 1_000_000;

/// Default comparison tolerance used by lookup and rank routines.
pub(crate) const DEFAULT_TOL: f64 = 1e-12;

// ============================================================================
// Small complex arithmetic helper
// ============================================================================

#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct C64 {
    re: f64,
    im: f64,
}

impl C64 {
    const ZERO: Self = Self { re: 0.0, im: 0.0 };
    const ONE: Self = Self { re: 1.0, im: 0.0 };

    fn new(re: f64, im: f64) -> Self {
        Self {
            // Adding zero turns -0.0 into +0.0 without a branch.
            re: re + 0.0,
            im: im + 0.0,
        }
    }

    fn from_f64(x: f64) -> Self {
        Self::new(x, 0.0)
    }

    fn from_number(n: Number) -> Self {
        Self::new(n.re(), n.im())
    }

    fn to_number(self) -> Result<Number, ValueError> {
        Number::complex(self.re, self.im)
    }

    #[cfg(test)]
    fn is_zero(self) -> bool {
        self.re == 0.0 && self.im == 0.0
    }

    fn is_finite(self) -> bool {
        self.re.is_finite() && self.im.is_finite()
    }

    fn norm2(self) -> f64 {
        self.re * self.re + self.im * self.im
    }

    fn abs(self) -> f64 {
        self.re.hypot(self.im)
    }

    fn conj(self) -> Self {
        Self::new(self.re, -self.im)
    }

    fn scale(self, s: f64) -> Self {
        Self::new(self.re * s, self.im * s)
    }

    fn add(self, rhs: Self) -> Self {
        Self::new(self.re + rhs.re, self.im + rhs.im)
    }

    fn sub(self, rhs: Self) -> Self {
        Self::new(self.re - rhs.re, self.im - rhs.im)
    }

    fn mul(self, rhs: Self) -> Self {
        Self::new(
            self.re * rhs.re - self.im * rhs.im,
            self.re * rhs.im + self.im * rhs.re,
        )
    }

    fn div(self, rhs: Self) -> Self {
        if rhs.re.abs() >= rhs.im.abs() {
            let r = rhs.im / rhs.re;
            let den = rhs.re + rhs.im * r;
            Self::new((self.re + self.im * r) / den, (self.im - self.re * r) / den)
        } else {
            let r = rhs.re / rhs.im;
            let den = rhs.im + rhs.re * r;
            Self::new((self.re * r + self.im) / den, (self.im * r - self.re) / den)
        }
    }

    fn neg(self) -> Self {
        Self::new(-self.re, -self.im)
    }

    fn sqrt(self) -> Self {
        let r = self.abs();
        if r == 0.0 {
            return Self::ZERO;
        }
        let re = ((r + self.re) / 2.0).max(0.0).sqrt();
        let im_abs = ((r - self.re) / 2.0).max(0.0).sqrt();
        let im = if self.im < 0.0 { -im_abs } else { im_abs };
        Self::new(re, im)
    }
}

// ============================================================================
// Value and unit extraction helpers
// ============================================================================

/// Magnitudes of a matrix or vector, kept in plain `f64` while all are real.
#[derive(Debug, Clone)]
enum Elements {
    Real(Vec<f64>),
    Complex(Vec<C64>),
}

impl Elements {
    fn into_complex(self) -> Vec<C64> {
        match self {
            Self::Real(data) => data.into_iter().map(C64::from_f64).collect(),
            Self::Complex(data) => data,
        }
    }
}

impl From<Vec<f64>> for Elements {
    fn from(data: Vec<f64>) -> Self {
        Self::Real(data)
    }
}

impl From<Vec<C64>> for Elements {
    fn from(data: Vec<C64>) -> Self {
        Self::Complex(data)
    }
}

/// Evaluate `$body` with `$values` bound to the real or complex slice.
macro_rules! with_scalars {
    ($data:expr, |$values:pat_param| $body:expr) => {
        match $data {
            Elements::Real($values) => $body,
            Elements::Complex($values) => $body,
        }
    };
}

struct ExtractedMatrix {
    rows: usize,
    cols: usize,
    data: Elements,
    dim: Dimension,
    display: Option<String>,
}

impl ExtractedMatrix {
    fn is_dimensionless(&self) -> bool {
        self.dim.is_dimensionless()
    }
}

struct ExtractedVector {
    len: usize,
    data: Elements,
    dim: Dimension,
    display: Option<String>,
}

/// Magnitude, dimension and display unit of a scalar element.
fn scalar_parts(value: &Value) -> Result<(C64, Dimension, Option<&str>), ValueError> {
    match value {
        Value::Number(number) => Ok((C64::from_number(*number), Dimension::DIMENSIONLESS, None)),
        Value::Quantity(quantity) => {
            if quantity.is_point() {
                return Err(ValueError::InvalidTemperatureOperation);
            }
            Ok((
                C64::from_number(quantity.value),
                quantity.dim,
                quantity.display.as_deref(),
            ))
        }
        other => Err(ValueError::TypeMismatch {
            expected: "a number or quantity",
            found: other.kind(),
        }),
    }
}

/// Magnitudes of equally dimensioned elements, their dimension, and the
/// display unit when all of them share it.
fn extract_elements(items: &[Value]) -> Result<(Elements, Dimension, Option<String>), ValueError> {
    let mut real = Vec::with_capacity(items.len());
    for item in items {
        let Value::Number(Number::Real(value)) = item else {
            return extract_mixed_elements(items);
        };
        real.push(value + 0.0);
    }
    Ok((real.into(), Dimension::DIMENSIONLESS, None))
}

/// [`extract_elements`] for anything but plain real numbers.
fn extract_mixed_elements(
    items: &[Value],
) -> Result<(Elements, Dimension, Option<String>), ValueError> {
    let Some(first) = items.first() else {
        return Ok((Vec::<f64>::new().into(), Dimension::DIMENSIONLESS, None));
    };
    let (_, dim, first_display) = scalar_parts(first)?;
    let mut display = first_display;
    let mut data = Vec::with_capacity(items.len());
    for item in items {
        let (c, item_dim, item_display) = scalar_parts(item)?;
        if item_dim != dim {
            return Err(ValueError::DimensionMismatch);
        }
        if item_display != first_display {
            display = None;
        }
        data.push(c);
    }
    let display = display.filter(|_| !dim.is_dimensionless());
    let data = if data.iter().all(|c| c.im == 0.0) {
        data.iter().map(|c| c.re).collect::<Vec<_>>().into()
    } else {
        data.into()
    };
    Ok((data, dim, display.map(str::to_owned)))
}

fn extract_matrix(matrix: &Matrix) -> Result<ExtractedMatrix, ValueError> {
    validate_matrix(matrix)?;
    if matrix.data.len() > MAX_MATRIX_LEN {
        return Err(ValueError::InvalidArgument(
            "matrix exceeds maximum element count".into(),
        ));
    }
    let (data, dim, display) = extract_elements(&matrix.data)?;
    Ok(ExtractedMatrix {
        rows: matrix.rows,
        cols: matrix.cols,
        data,
        dim,
        display,
    })
}

fn extract_vector(value: &Value) -> Result<ExtractedVector, ValueError> {
    let Value::Vector(items) = value else {
        return Err(ValueError::TypeMismatch {
            expected: "a vector",
            found: value.kind(),
        });
    };
    if items.len() > MAX_MATRIX_LEN {
        return Err(ValueError::InvalidArgument(
            "vector exceeds maximum element count".into(),
        ));
    }
    let (data, dim, display) = extract_elements(items)?;
    Ok(ExtractedVector {
        len: items.len(),
        data,
        dim,
        display,
    })
}

fn build_scalar(c: C64, dim: Dimension, display: Option<String>) -> Result<Value, ValueError> {
    if !c.is_finite() {
        return Err(ValueError::NonFiniteResult);
    }
    let number = c.to_number()?;
    if dim.is_dimensionless() {
        Ok(Value::Number(number))
    } else {
        let display = display.filter(|symbol| has_dimension(symbol, dim));
        QuantityValue::new(number, dim, display).map(Value::Quantity)
    }
}

fn has_dimension(symbol: &str, dim: Dimension) -> bool {
    mathcrab_units::lookup_unit_text(symbol).is_some_and(|(_, unit_dim)| unit_dim == dim)
}

/// Scalars sharing one dimension and display unit.
fn build_elements(
    data: &Elements,
    dim: Dimension,
    display: Option<String>,
) -> Result<Vec<Value>, ValueError> {
    if let Elements::Real(data) = data
        && dim.is_dimensionless()
    {
        if data.iter().any(|value| !value.is_finite()) {
            return Err(ValueError::NonFiniteResult);
        }
        let number = |value| Value::Number(Number::Real(value + 0.0));
        return Ok(data.iter().map(number).collect());
    }
    let display = display.filter(|symbol| has_dimension(symbol, dim));
    with_scalars!(data, |data| data
        .iter()
        .map(|&value| build_scalar(dense::Scalar::to_c64(value), dim, display.clone()))
        .collect())
}

fn build_vector(
    data: &Elements,
    dim: Dimension,
    display: Option<String>,
) -> Result<Value, ValueError> {
    // Every element was just built as a valid scalar.
    build_elements(data, dim, display).map(Value::Vector)
}

fn build_matrix(
    rows: usize,
    cols: usize,
    data: &Elements,
    dim: Dimension,
    display: Option<String>,
) -> Result<Value, ValueError> {
    let data = build_elements(data, dim, display)?;
    debug_assert!(!data.is_empty() && data.len() == rows * cols);
    Ok(Value::Matrix(Matrix { rows, cols, data }))
}

fn dim_mul(a: Dimension, b: Dimension) -> Result<Dimension, ValueError> {
    a.checked_mul(b).ok_or(ValueError::DimensionOverflow)
}

fn dim_div(a: Dimension, b: Dimension) -> Result<Dimension, ValueError> {
    a.checked_div(b).ok_or(ValueError::DimensionOverflow)
}

fn dim_inv(a: Dimension) -> Result<Dimension, ValueError> {
    a.checked_powi(-1).ok_or(ValueError::DimensionOverflow)
}

fn dim_pow_usize(base: Dimension, exponent: usize) -> Result<Dimension, ValueError> {
    let mut out = Dimension::DIMENSIONLESS;
    for _ in 0..exponent {
        out = dim_mul(out, base)?;
    }
    Ok(out)
}

fn dim_sqrt(dim: Dimension) -> Result<Dimension, ValueError> {
    let mut out = [0i8; 7];
    for (slot, exponent) in out.iter_mut().zip(dim.0) {
        if exponent % 2 != 0 {
            return Err(ValueError::NonScalarExponent);
        }
        *slot = exponent / 2;
    }
    Ok(Dimension(out))
}

fn invalid_argument(message: impl Into<String>) -> ValueError {
    ValueError::InvalidArgument(message.into())
}

fn require_square(rows: usize, cols: usize) -> Result<(), ValueError> {
    if rows != cols {
        return Err(invalid_argument("matrix must be square"));
    }
    Ok(())
}

fn require_matrix(value: &Value) -> Result<&Matrix, ValueError> {
    match value {
        Value::Matrix(matrix) => Ok(matrix),
        other => Err(ValueError::TypeMismatch {
            expected: "a matrix",
            found: other.kind(),
        }),
    }
}

fn dimensionless_integer(value: &Value, name: &'static str) -> Result<i64, ValueError> {
    match value {
        Value::Number(Number::Real(x)) => {
            if x.fract() != 0.0 || !x.is_finite() {
                return Err(ValueError::TypeMismatch {
                    expected: name,
                    found: ValueKind::Number,
                });
            }
            if *x < i64::MIN as f64 || *x > i64::MAX as f64 {
                return Err(invalid_argument("integer out of range"));
            }
            Ok(*x as i64)
        }
        Value::Number(Number::Complex(_)) => Err(ValueError::TypeMismatch {
            expected: name,
            found: ValueKind::Number,
        }),
        Value::Quantity(_) => Err(ValueError::DimensionMismatch),
        other => Err(ValueError::TypeMismatch {
            expected: name,
            found: other.kind(),
        }),
    }
}

fn positive_dimensionless_integer(value: &Value, name: &'static str) -> Result<usize, ValueError> {
    let n = dimensionless_integer(value, name)?;
    if n <= 0 {
        return Err(ValueError::TypeMismatch {
            expected: name,
            found: ValueKind::Number,
        });
    }
    usize::try_from(n).map_err(|_| invalid_argument("integer out of range"))
}

fn checked_element_count(rows: usize, cols: usize) -> Result<usize, ValueError> {
    if rows == 0 || cols == 0 {
        return Err(invalid_argument("matrix dimensions must be non-zero"));
    }
    let count = rows
        .checked_mul(cols)
        .ok_or_else(|| invalid_argument("matrix shape overflows element count"))?;
    if count > MAX_MATRIX_LEN {
        return Err(invalid_argument(format!(
            "matrix exceeds maximum of {MAX_MATRIX_LEN} elements"
        )));
    }
    Ok(count)
}

fn array_is_vector_or_matrix(value: &Value) -> Result<(usize, usize), ValueError> {
    match value {
        Value::Vector(items) => Ok((items.len(), 1)),
        Value::Matrix(matrix) => {
            validate_matrix(matrix)?;
            Ok((matrix.rows, matrix.cols))
        }
        other => Err(ValueError::TypeMismatch {
            expected: "a vector or matrix",
            found: other.kind(),
        }),
    }
}

fn array_get(value: &Value, row: usize, col: usize) -> Result<&Value, ValueError> {
    match value {
        Value::Vector(items) => {
            if col != 0 {
                return Err(invalid_argument("vector has only one column"));
            }
            items
                .get(row)
                .ok_or_else(|| invalid_argument("array index out of bounds"))
        }
        Value::Matrix(matrix) => {
            validate_matrix(matrix)?;
            if row >= matrix.rows || col >= matrix.cols {
                return Err(invalid_argument("array index out of bounds"));
            }
            Ok(&matrix.data[row * matrix.cols + col])
        }
        other => Err(ValueError::TypeMismatch {
            expected: "a vector or matrix",
            found: other.kind(),
        }),
    }
}

// ============================================================================
// Matrix structure builtins
// ============================================================================

/// Return the origin-aware index of the last element in a vector or range.
pub fn last(value: &Value, origin: i64) -> Result<Value, ValueError> {
    let len = match value {
        Value::Vector(items) => items.len(),
        Value::Range(range) => range.len(),
        other => {
            return Err(ValueError::TypeMismatch {
                expected: "a vector or range",
                found: other.kind(),
            });
        }
    };
    let last = origin as f64 + len as f64 - 1.0;
    Number::real(last).map(Value::Number)
}

/// Return an `n × n` identity matrix with positive integer size `n`.
pub fn identity(n: &Value) -> Result<Value, ValueError> {
    let n = positive_dimensionless_integer(n, "a positive integer")?;
    let cells = checked_element_count(n, n)?;
    let mut data = Vec::with_capacity(cells);
    for row in 0..n {
        for col in 0..n {
            data.push(Value::Number(Number::Real(if row == col {
                1.0
            } else {
                0.0
            })));
        }
    }
    Value::matrix(n, n, data)
}

/// Return the diagonal matrix of a vector, or the diagonal vector of a square
/// matrix.
pub fn diag(value: &Value) -> Result<Value, ValueError> {
    match value {
        Value::Vector(items) => {
            let n = items.len();
            if n == 0 {
                return Err(invalid_argument(
                    "cannot build a diagonal matrix from an empty vector",
                ));
            }
            let cells = checked_element_count(n, n)?;
            let extracted = extract_vector(value)?;
            let zero_value = if extracted.dim.is_dimensionless() {
                Value::Number(Number::Real(0.0))
            } else {
                build_scalar(C64::ZERO, extracted.dim, extracted.display.clone())?
            };
            let mut data = vec![zero_value; cells];
            for (i, item) in items.iter().enumerate() {
                data[i * n + i] = item.clone();
            }
            Value::matrix(n, n, data)
        }
        Value::Matrix(matrix) => {
            validate_matrix(matrix)?;
            require_square(matrix.rows, matrix.cols)?;
            let mut data = Vec::with_capacity(matrix.rows);
            for i in 0..matrix.rows {
                data.push(matrix.data[i * matrix.cols + i].clone());
            }
            Value::vector(data)
        }
        other => Err(ValueError::TypeMismatch {
            expected: "a vector or matrix",
            found: other.kind(),
        }),
    }
}

/// Extract an origin-aware submatrix using inclusive row and column ranges.
///
/// Reversed endpoints reverse the corresponding row or column order, matching
/// Mathcad's `submatrix(M, ir, jr, ic, jc)` behavior.
pub fn submatrix(
    matrix: &Matrix,
    ir: &Value,
    jr: &Value,
    ic: &Value,
    jc: &Value,
    origin: i64,
) -> Result<Value, ValueError> {
    validate_matrix(matrix)?;
    let ir = dimensionless_integer(ir, "an integer index")?;
    let jr = dimensionless_integer(jr, "an integer index")?;
    let ic = dimensionless_integer(ic, "an integer index")?;
    let jc = dimensionless_integer(jc, "an integer index")?;

    let to_index = |value: i64, len: usize, axis: &'static str| -> Result<i64, ValueError> {
        let min = origin;
        let max = origin + len as i64 - 1;
        if value < min || value > max {
            let index = if value < 0 {
                usize::MAX
            } else {
                usize::try_from(value).unwrap_or(usize::MAX)
            };
            return Err(ValueError::IndexOutOfBounds { axis, index, len });
        }
        Ok(value - origin)
    };

    let r0 = to_index(ir, matrix.rows, "row")?;
    let r1 = to_index(jr, matrix.rows, "row")?;
    let c0 = to_index(ic, matrix.cols, "column")?;
    let c1 = to_index(jc, matrix.cols, "column")?;

    let row_indices: Vec<usize> = if r0 <= r1 {
        (r0..=r1).map(|v| v as usize).collect()
    } else {
        (r1..=r0).rev().map(|v| v as usize).collect()
    };
    let col_indices: Vec<usize> = if c0 <= c1 {
        (c0..=c1).map(|v| v as usize).collect()
    } else {
        (c1..=c0).rev().map(|v| v as usize).collect()
    };
    let rows = row_indices.len();
    let cols = col_indices.len();
    let cells = checked_element_count(rows, cols)?;
    let mut data = Vec::with_capacity(cells);
    for &row in &row_indices {
        for &col in &col_indices {
            data.push(matrix.data[row * matrix.cols + col].clone());
        }
    }
    Value::matrix(rows, cols, data)
}

/// Concatenate matrices/scalars horizontally (`augment`).
pub fn augment(values: &[Value]) -> Result<Value, ValueError> {
    if values.is_empty() {
        return Err(invalid_argument("augment requires at least one argument"));
    }
    let mut blocks: Vec<(usize, usize, Vec<Value>)> = Vec::with_capacity(values.len());
    for value in values {
        match value {
            Value::Matrix(matrix) => {
                validate_matrix(matrix)?;
                blocks.push((matrix.rows, matrix.cols, matrix.data.clone()));
            }
            Value::Vector(items) => blocks.push((items.len(), 1, items.clone())),
            Value::Number(_)
            | Value::Quantity(_)
            | Value::Bool(_)
            | Value::String(_)
            | Value::Undefined => blocks.push((1, 1, vec![value.clone()])),
            other => {
                return Err(ValueError::TypeMismatch {
                    expected: "a scalar, string, vector or matrix",
                    found: other.kind(),
                });
            }
        }
    }
    let rows = blocks[0].0;
    let mut total_cols = 0usize;
    for (block_rows, cols, _) in &blocks {
        if *block_rows != rows {
            return Err(invalid_argument("argument dimension mismatch"));
        }
        total_cols = total_cols
            .checked_add(*cols)
            .ok_or_else(|| invalid_argument("matrix shape overflows element count"))?;
    }
    let cells = checked_element_count(rows, total_cols)?;
    let mut data = Vec::with_capacity(cells);
    for row in 0..rows {
        for (_, cols, block) in &blocks {
            for col in 0..*cols {
                data.push(block[row * *cols + col].clone());
            }
        }
    }
    Value::matrix(rows, total_cols, data)
}

/// Concatenate matrices/scalars vertically (`stack`).
pub fn stack(values: &[Value]) -> Result<Value, ValueError> {
    if values.is_empty() {
        return Err(invalid_argument("stack requires at least one argument"));
    }
    let mut blocks: Vec<(usize, usize, Vec<Value>)> = Vec::with_capacity(values.len());
    for value in values {
        match value {
            Value::Matrix(matrix) => {
                validate_matrix(matrix)?;
                blocks.push((matrix.rows, matrix.cols, matrix.data.clone()));
            }
            Value::Vector(items) => blocks.push((items.len(), 1, items.clone())),
            Value::Number(_)
            | Value::Quantity(_)
            | Value::Bool(_)
            | Value::String(_)
            | Value::Undefined => blocks.push((1, 1, vec![value.clone()])),
            other => {
                return Err(ValueError::TypeMismatch {
                    expected: "a scalar, string, vector or matrix",
                    found: other.kind(),
                });
            }
        }
    }
    let cols = blocks[0].1;
    let mut total_rows = 0usize;
    for (rows, block_cols, _) in &blocks {
        if *block_cols != cols {
            return Err(invalid_argument("argument dimension mismatch"));
        }
        total_rows = total_rows
            .checked_add(*rows)
            .ok_or_else(|| invalid_argument("matrix shape overflows element count"))?;
    }
    let cells = checked_element_count(total_rows, cols)?;
    let mut data = Vec::with_capacity(cells);
    for (_, _, block) in &blocks {
        data.extend(block.iter().cloned());
    }
    let _ = cells;
    Value::matrix(total_rows, cols, data)
}

/// Reverse vector elements or matrix row order.
pub fn reverse(value: &Value) -> Result<Value, ValueError> {
    match value {
        Value::Vector(items) => {
            let mut data = items.clone();
            data.reverse();
            Value::vector(data)
        }
        Value::Matrix(matrix) => {
            validate_matrix(matrix)?;
            let mut data = Vec::with_capacity(matrix.data.len());
            for row in (0..matrix.rows).rev() {
                let start = row * matrix.cols;
                data.extend(matrix.data[start..start + matrix.cols].iter().cloned());
            }
            Value::matrix(matrix.rows, matrix.cols, data)
        }
        other => Err(ValueError::TypeMismatch {
            expected: "a vector or matrix",
            found: other.kind(),
        }),
    }
}

/// Build a matrix from explicit row and column counts and a cell generator.
pub fn matrix_from_fn(
    rows_value: &Value,
    cols_value: &Value,
    mut fill: impl FnMut(usize, usize) -> Result<Value, ValueError>,
) -> Result<Value, ValueError> {
    let rows = positive_dimensionless_integer(rows_value, "a positive integer")?;
    let cols = positive_dimensionless_integer(cols_value, "a positive integer")?;
    let cells = checked_element_count(rows, cols)?;
    let mut data = Vec::with_capacity(cells);
    for row in 0..rows {
        for col in 0..cols {
            data.push(fill(row, col)?);
        }
    }
    Value::matrix(rows, cols, data)
}

// ============================================================================
// Dense numerical linear algebra kernels
// ============================================================================

fn det_core(rows: usize, data: &Elements) -> Result<C64, ValueError> {
    with_scalars!(data, |m| dense::determinant(rows, m)
        .map(dense::Scalar::to_c64))
}

fn inverse_core(rows: usize, data: &Elements) -> Result<Elements, ValueError> {
    with_scalars!(data, |m| dense::inverse(rows, m).map(Elements::from))
}

/// Run a two-operand kernel on `f64` when both are real and on [`C64`]
/// otherwise.
macro_rules! with_scalar_pair {
    ($a:expr, $b:expr, |$x:ident, $y:ident| $body:expr) => {
        match ($a, $b) {
            (Elements::Real($x), Elements::Real($y)) => $body,
            (a, b) => {
                let $x = &a.clone().into_complex();
                let $y = &b.clone().into_complex();
                $body
            }
        }
    };
}

fn solve_square_core(
    n: usize,
    a: &Elements,
    rhs_cols: usize,
    b: &Elements,
) -> Result<Elements, ValueError> {
    with_scalar_pair!(a, b, |a, b| dense::solve(n, a, rhs_cols, b)
        .map(Elements::from))
}

fn lu_core(rows: usize, cols: usize, a: &Elements) -> [Elements; 3] {
    with_scalars!(a, |m| {
        let (p, l, u) = dense::lu(rows, cols, m);
        [p.into(), l.into(), u.into()]
    })
}

fn qr_core(rows: usize, cols: usize, a: &Elements) -> Result<[Elements; 2], ValueError> {
    with_scalars!(a, |m| dense::qr(rows, cols, m)
        .map(|(q, r)| [q.into(), r.into()]))
}

fn wilkinson_shift(a: C64, b: C64, c: C64, d: C64) -> C64 {
    let half = a.add(d).scale(0.5);
    let diff = a.sub(d).scale(0.5);
    let disc = diff.mul(diff).add(b.mul(c));
    let root = disc.sqrt();
    let e1 = half.add(root);
    let e2 = half.sub(root);
    if e1.sub(d).abs() <= e2.sub(d).abs() {
        e1
    } else {
        e2
    }
}

fn general_eigenvalues_core(n: usize, a: &Elements) -> Result<Vec<C64>, ValueError> {
    let mut h = with_scalars!(a, |m| Elements::from(dense::hessenberg(n, m)));
    let mut eigenvalues = vec![C64::ZERO; n];
    let max_per = 2000usize;
    let max_total = 4000usize * n;
    let mut total = 0usize;
    for m in (1..n).rev() {
        let mut iter = 0usize;
        loop {
            let at = |row: usize, col: usize| {
                with_scalars!(&h, |h| dense::Scalar::to_c64(h[row * n + col]))
            };
            let decoupled = |row: usize| {
                let scale = at(row - 1, row - 1).abs() + at(row, row).abs();
                at(row, row - 1).abs() <= 1e-14 * scale.max(1.0)
            };
            // Rows above a vanishing subdiagonal entry have no influence on
            // the eigenvalues of the block below it.
            let start = (1..=m).rev().find(|&row| decoupled(row)).unwrap_or(0);
            if start == m {
                eigenvalues[m] = at(m, m);
                break;
            }
            // Shift from the trailing 2 × 2 block.
            let (a2, b2) = (at(m - 1, m - 1), at(m - 1, m));
            let (c2, d2) = (at(m, m - 1), at(m, m));
            if iter >= max_per || total >= max_total {
                return Err(invalid_argument(
                    "matrix eigenvalue iteration did not converge",
                ));
            }
            let mu = wilkinson_shift(a2, b2, c2, d2);
            if mu.im != 0.0 {
                h = h.into_complex().into();
            }
            let (corner, size) = (start * n + start, m + 1 - start);
            match &mut h {
                Elements::Real(h) => {
                    dense::hessenberg_qr_step(n, size, &mut h[corner..], mu.re)?;
                }
                Elements::Complex(h) => {
                    dense::hessenberg_qr_step(n, size, &mut h[corner..], mu)?;
                }
            }
            iter += 1;
            total += 1;
        }
    }
    eigenvalues[0] = with_scalars!(&h, |h| dense::Scalar::to_c64(h[0]));
    if eigenvalues.iter().any(|c| !c.is_finite()) {
        return Err(ValueError::NonFiniteResult);
    }
    Ok(eigenvalues)
}

fn is_hermitian(n: usize, a: &Elements) -> bool {
    with_scalars!(a, |m| dense::is_hermitian(n, m))
}

/// `[U, V^H]` with the singular values.
fn svd_core(
    rows: usize,
    cols: usize,
    a: &Elements,
) -> Result<(Vec<f64>, [Elements; 2]), ValueError> {
    with_scalars!(a, |m| dense::svd(rows, cols, m)
        .map(|(s, u, vh)| (s, [u.into(), vh.into()])))
}

fn singular_values_core(cols: usize, a: &Elements) -> Result<Vec<f64>, ValueError> {
    with_scalars!(a, |m| dense::singular_values(cols, m))
}

/// Pseudoinverse of a real matrix, by rows.
pub(crate) fn real_pseudoinverse(
    rows: usize,
    cols: usize,
    a: &[f64],
) -> Result<Vec<f64>, ValueError> {
    dense::pseudoinverse(rows, cols, a)
}

fn pseudoinverse_core(rows: usize, cols: usize, a: &Elements) -> Result<Elements, ValueError> {
    with_scalars!(a, |m| dense::pseudoinverse(rows, cols, m)
        .map(Elements::from))
}

fn normalize_vector(v: &mut [C64]) {
    let norm = v.iter().map(|c| c.norm2()).sum::<f64>().sqrt();
    if norm > 0.0 && norm.is_finite() {
        for c in v.iter_mut() {
            *c = c.scale(1.0 / norm);
        }
    }
    let mut best_index = 0usize;
    let mut best_abs = 0.0_f64;
    for (index, c) in v.iter().enumerate() {
        let value = c.abs();
        if value > best_abs {
            best_abs = value;
            best_index = index;
        }
    }
    if best_abs > 0.0 {
        let phase = v[best_index].scale(1.0 / best_abs);
        for c in v.iter_mut() {
            *c = c.div(phase);
        }
    }
}

/// Unit eigenvector of `a` for the eigenvalue `lambda`.
fn eigenvector_for(n: usize, a: &Elements, lambda: C64) -> Result<Vec<C64>, ValueError> {
    let mut shifted = a.clone();
    if lambda.im != 0.0 {
        shifted = shifted.into_complex().into();
    }
    match &mut shifted {
        Elements::Real(m) => m.iter_mut().step_by(n + 1).for_each(|x| *x -= lambda.re),
        Elements::Complex(m) => {
            for x in m.iter_mut().step_by(n + 1) {
                *x = x.sub(lambda);
            }
        }
    }
    let direction = with_scalars!(&shifted, |m| {
        dense::least_direction(n, m).map(Elements::from)
    })?;
    let mut v = direction.into_complex();
    normalize_vector(&mut v);
    Ok(v)
}

fn sort_eigenvalues_descending(values: &mut [C64]) {
    values.sort_by(|a, b| {
        b.re.partial_cmp(&a.re)
            .unwrap_or(Ordering::Equal)
            .then_with(|| b.im.partial_cmp(&a.im).unwrap_or(Ordering::Equal))
    });
}

/// Eigenvalues of a matrix that is not Hermitian.
fn sorted_general_eigenvalues(n: usize, data: &Elements) -> Result<Vec<C64>, ValueError> {
    let mut eigs = general_eigenvalues_core(n, data)?;
    sort_eigenvalues_descending(&mut eigs);
    let scale = with_scalars!(data, |m| dense::max_abs(m)).max(1.0);
    for eig in &mut eigs {
        if eig.im.abs() <= 1e-12 * scale {
            eig.im = 0.0;
        }
    }
    Ok(eigs)
}

// ============================================================================
// Public linear algebra builtins
// ============================================================================

/// Trace (sum of diagonal entries) of a square matrix.
pub fn trace(value: &Value) -> Result<Value, ValueError> {
    let matrix = require_matrix(value)?;
    validate_matrix(matrix)?;
    require_square(matrix.rows, matrix.cols)?;
    scalar_parts(&matrix.data[0])?;
    let mut acc = matrix.data[0].clone();
    for i in 1..matrix.rows {
        scalar_parts(&matrix.data[i * matrix.cols + i])?;
        acc = acc.checked_add(&matrix.data[i * matrix.cols + i])?;
    }
    Ok(acc)
}

/// Determinant of a square matrix.
pub fn determinant(value: &Value) -> Result<Value, ValueError> {
    let matrix = require_matrix(value)?;
    let extracted = extract_matrix(matrix)?;
    require_square(extracted.rows, extracted.cols)?;
    let n = extracted.rows;
    let det = det_core(n, &extracted.data)?;
    let dim = dim_pow_usize(extracted.dim, n)?;
    let display = if n == 1 { extracted.display } else { None };
    build_scalar(det, dim, display)
}

/// Inverse of a non-singular square matrix.
pub fn inverse(value: &Value) -> Result<Value, ValueError> {
    let matrix = require_matrix(value)?;
    let extracted = extract_matrix(matrix)?;
    require_square(extracted.rows, extracted.cols)?;
    let n = extracted.rows;
    let inv = inverse_core(n, &extracted.data)?;
    let dim = dim_inv(extracted.dim)?;
    build_matrix(n, n, &inv, dim, None)
}

/// Inverse of a square matrix, or an error when fewer than about three digits
/// of it would be right.
pub fn strict_inverse(value: &Value) -> Result<Value, ValueError> {
    /// Largest growth of rounding errors that is accepted.
    const LARGEST_CONDITION: f64 = 1e-3 / f64::EPSILON;
    let inverse = inverse(value)?;
    let (a, b) = (
        extract_matrix(require_matrix(value)?)?,
        extract_matrix(require_matrix(&inverse)?)?,
    );
    let n = a.rows;
    let condition = with_scalar_pair!(&a.data, &b.data, |x, y| dense::condition(n, x, y));
    if condition > LARGEST_CONDITION {
        return Err(invalid_argument("matrix is nearly singular"));
    }
    Ok(inverse)
}

/// Matrix rank (number of linearly independent rows/columns).
pub fn rank(value: &Value) -> Result<Value, ValueError> {
    let matrix = require_matrix(value)?;
    let extracted = extract_matrix(matrix)?;
    let rank = with_scalars!(extracted.data, |mut m| {
        dense::rref(extracted.rows, extracted.cols, &mut m)
    });
    Number::real(rank as f64).map(Value::Number)
}

/// Reduced row echelon form of a matrix.
pub fn rref(value: &Value) -> Result<Value, ValueError> {
    let matrix = require_matrix(value)?;
    let mut extracted = extract_matrix(matrix)?;
    if !extracted.is_dimensionless() {
        return Err(ValueError::DimensionMismatch);
    }
    with_scalars!(&mut extracted.data, |m| {
        dense::rref(extracted.rows, extracted.cols, m)
    });
    build_matrix(
        extracted.rows,
        extracted.cols,
        &extracted.data,
        Dimension::DIMENSIONLESS,
        None,
    )
}

/// Matrix norm kind for [`norm_of`] and [`condition_number`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MatrixNorm {
    /// L1 norm: maximum absolute column sum.
    One,
    /// L2 norm: largest singular value.
    Two,
    /// Euclidean/Frobenius norm.
    Euclidean,
    /// Infinity norm: maximum absolute row sum.
    Infinity,
}

fn numerical_norm(kind: MatrixNorm, n: usize, data: &Elements) -> Result<f64, ValueError> {
    if kind == MatrixNorm::Two {
        return Ok(singular_values_core(n, data)?[0]);
    }
    Ok(with_scalars!(data, |m| {
        let magnitudes: Vec<f64> = m.iter().map(|&x| dense::Scalar::abs(x)).collect();
        match kind {
            MatrixNorm::Euclidean => {
                let squares = m.iter().map(|&x| dense::Scalar::norm2(x));
                squares.sum::<f64>().sqrt()
            }
            MatrixNorm::One => (0..n)
                .map(|col| magnitudes[col..].iter().step_by(n).sum::<f64>())
                .fold(0.0, f64::max),
            _ => magnitudes
                .chunks_exact(n)
                .map(|row| row.iter().sum::<f64>())
                .fold(0.0, f64::max),
        }
    }))
}

/// Compute one of the four matrix norms (square matrix required).
pub fn norm_of(value: &Value, kind: MatrixNorm) -> Result<Value, ValueError> {
    let matrix = require_matrix(value)?;
    let extracted = extract_matrix(matrix)?;
    require_square(extracted.rows, extracted.cols)?;
    let n = extracted.rows;
    let result = numerical_norm(kind, n, &extracted.data)?;
    if !result.is_finite() {
        return Err(ValueError::NonFiniteResult);
    }
    build_scalar(C64::from_f64(result), extracted.dim, extracted.display)
}

/// Length of a vector.
pub fn vector_norm(value: &Value) -> Result<Value, ValueError> {
    let extracted = extract_vector(value)?;
    let length = with_scalars!(&extracted.data, |m| {
        let largest = m.iter().map(|&x| dense::Scalar::abs(x)).fold(0.0, f64::max);
        if largest == 0.0 {
            0.0
        } else {
            let parts = m.iter().map(|&x| dense::Scalar::abs(x) / largest);
            largest * parts.map(|part| part * part).sum::<f64>().sqrt()
        }
    });
    build_scalar(C64::from_f64(length), extracted.dim, extracted.display)
}

/// Kronecker product of two matrices.
pub fn kronecker(a: &Value, b: &Value) -> Result<Value, ValueError> {
    let a = extract_matrix(require_matrix(a)?)?;
    let b = extract_matrix(require_matrix(b)?)?;
    let too_large = || invalid_argument("matrix exceeds maximum element count");
    let rows = a.rows.checked_mul(b.rows).ok_or_else(too_large)?;
    let cols = a.cols.checked_mul(b.cols).ok_or_else(too_large)?;
    if checked_element_count(rows, cols)? > MAX_MATRIX_LEN {
        return Err(too_large());
    }
    let dim = dim_mul(a.dim, b.dim)?;
    let data: Elements = with_scalar_pair!(&a.data, &b.data, |x, y| {
        let mut data = Vec::with_capacity(rows * cols);
        for row in 0..rows {
            for col in 0..cols {
                let left = x[(row / b.rows) * a.cols + col / b.cols];
                let right = y[(row % b.rows) * b.cols + col % b.cols];
                data.push(dense::Scalar::mul(left, right));
            }
        }
        data.into()
    });
    let display = match (a.dim.is_dimensionless(), b.dim.is_dimensionless()) {
        (true, _) => b.display,
        (_, true) => a.display,
        _ => None,
    };
    build_matrix(rows, cols, &data, dim, display)
}

/// Compute a condition number `||A|| * ||A^-1||` for a square matrix.
pub fn condition_number(value: &Value, kind: MatrixNorm) -> Result<Value, ValueError> {
    let matrix = require_matrix(value)?;
    let extracted = extract_matrix(matrix)?;
    require_square(extracted.rows, extracted.cols)?;
    let n = extracted.rows;
    let norm_a = numerical_norm(kind, n, &extracted.data)?;
    let inv = inverse_core(n, &extracted.data)?;
    let norm_inv = numerical_norm(kind, n, &inv)?;
    let cond = norm_a * norm_inv;
    if !cond.is_finite() {
        return Err(ValueError::NonFiniteResult);
    }
    Number::real(cond).map(Value::Number)
}

/// Solve `A x = b` (square systems use pivoted elimination; rectangular
/// systems use the least-squares/minimum-norm Moore-Penrose solution).
pub fn lsolve(a_value: &Value, b_value: &Value) -> Result<Value, ValueError> {
    let a_matrix = require_matrix(a_value)?;
    let a = extract_matrix(a_matrix)?;
    let (b_rows, b_cols, b_data, b_dim, b_display, b_is_vector) = match b_value {
        Value::Vector(_) => {
            let extracted = extract_vector(b_value)?;
            if extracted.len == 0 {
                return Err(invalid_argument("rhs vector must be non-empty"));
            }
            (
                extracted.len,
                1usize,
                extracted.data,
                extracted.dim,
                extracted.display,
                true,
            )
        }
        Value::Matrix(matrix) => {
            let extracted = extract_matrix(matrix)?;
            (
                extracted.rows,
                extracted.cols,
                extracted.data,
                extracted.dim,
                extracted.display,
                false,
            )
        }
        other => {
            return Err(ValueError::TypeMismatch {
                expected: "a matrix or vector",
                found: other.kind(),
            });
        }
    };
    if a.rows != b_rows {
        return Err(invalid_argument("array size mismatch"));
    }
    let result_dim = dim_div(b_dim, a.dim)?;
    let display = if result_dim == b_dim && a.dim.is_dimensionless() {
        b_display
    } else {
        None
    };
    let solution = if a.rows == a.cols {
        solve_square_core(a.rows, &a.data, b_cols, &b_data)?
    } else {
        let pinv = pseudoinverse_core(a.rows, a.cols, &a.data)?;
        with_scalar_pair!(&pinv, &b_data, |p, b| {
            dense::product(a.rows, p, b_cols, b).into()
        })
    };
    if b_is_vector {
        build_vector(&solution, result_dim, display)
    } else {
        build_matrix(a.cols, b_cols, &solution, result_dim, display)
    }
}

/// LU decomposition with partial pivoting.
///
/// Returns a nested three-element vector `[P, L, U]` with `P * M = L * U`.
pub fn lu(value: &Value) -> Result<Value, ValueError> {
    let matrix = require_matrix(value)?;
    let extracted = extract_matrix(matrix)?;
    let [p, l, u] = lu_core(extracted.rows, extracted.cols, &extracted.data);
    let k = extracted.rows.min(extracted.cols);
    let p_value = build_matrix(
        extracted.rows,
        extracted.rows,
        &p,
        Dimension::DIMENSIONLESS,
        None,
    )?;
    let l_value = build_matrix(extracted.rows, k, &l, Dimension::DIMENSIONLESS, None)?;
    let u_value = build_matrix(k, extracted.cols, &u, extracted.dim, extracted.display)?;
    Ok(Value::Vector(vec![p_value, l_value, u_value]))
}

/// Householder QR decomposition.
///
/// Returns a nested two-element vector `[Q, R]` with `M = Q * R`.
pub fn qr(value: &Value) -> Result<Value, ValueError> {
    let matrix = require_matrix(value)?;
    let extracted = extract_matrix(matrix)?;
    let [q, r] = qr_core(extracted.rows, extracted.cols, &extracted.data)?;
    let q_value = build_matrix(
        extracted.rows,
        extracted.rows,
        &q,
        Dimension::DIMENSIONLESS,
        None,
    )?;
    let r_value = build_matrix(
        extracted.rows,
        extracted.cols,
        &r,
        extracted.dim,
        extracted.display,
    )?;
    Ok(Value::Vector(vec![q_value, r_value]))
}

/// Lower-triangular Cholesky factorization of a Hermitian positive definite
/// square matrix such that `M = L * conj(L^T)`.
pub fn cholesky(value: &Value) -> Result<Value, ValueError> {
    let matrix = require_matrix(value)?;
    let extracted = extract_matrix(matrix)?;
    require_square(extracted.rows, extracted.cols)?;
    let n = extracted.rows;
    let l = with_scalars!(&extracted.data, |m| {
        dense::cholesky(n, m).map(Elements::from)
    })?;
    let dim = dim_sqrt(extracted.dim)?;
    build_matrix(n, n, &l, dim, None)
}

/// Singular values of a matrix (`svds`).
///
/// Mathcad requires at least as many rows as columns.
pub fn svds(value: &Value) -> Result<Value, ValueError> {
    let matrix = require_matrix(value)?;
    let extracted = extract_matrix(matrix)?;
    if extracted.rows < extracted.cols {
        return Err(invalid_argument(
            "number of rows less than number of columns",
        ));
    }
    let values = singular_values_core(extracted.cols, &extracted.data)?;
    build_vector(&values.into(), extracted.dim, extracted.display)
}

/// Singular value decomposition.
///
/// Returns a nested three-element vector `[s, U, VH]` satisfying
/// `A = U * diag(s) * VH`. The first element is a vector of length `cols`,
/// `U` has shape `rows × cols`, and `VH` has shape `cols × cols`.
pub fn svd(value: &Value) -> Result<Value, ValueError> {
    let matrix = require_matrix(value)?;
    let extracted = extract_matrix(matrix)?;
    if extracted.rows < extracted.cols {
        return Err(invalid_argument(
            "number of rows less than number of columns",
        ));
    }
    let (s, [u, vh]) = svd_core(extracted.rows, extracted.cols, &extracted.data)?;
    let s_value = build_vector(&s.into(), extracted.dim, extracted.display)?;
    let u_value = build_matrix(
        extracted.rows,
        extracted.cols,
        &u,
        Dimension::DIMENSIONLESS,
        None,
    )?;
    let vh_value = build_matrix(
        extracted.cols,
        extracted.cols,
        &vh,
        Dimension::DIMENSIONLESS,
        None,
    )?;
    Ok(Value::Vector(vec![s_value, u_value, vh_value]))
}

/// Moore-Penrose generalized inverse (pseudoinverse).
pub fn geninv(value: &Value) -> Result<Value, ValueError> {
    let matrix = require_matrix(value)?;
    let extracted = extract_matrix(matrix)?;
    if extracted.rows < extracted.cols {
        return Err(invalid_argument(
            "number of rows must be greater than or equal to number of columns",
        ));
    }
    let pinv = pseudoinverse_core(extracted.rows, extracted.cols, &extracted.data)?;
    let dim = dim_inv(extracted.dim)?;
    build_matrix(extracted.cols, extracted.rows, &pinv, dim, None)
}

/// Eigenvalues of a square matrix sorted in descending order of real part.
pub fn eigenvals(value: &Value) -> Result<Value, ValueError> {
    let matrix = require_matrix(value)?;
    let extracted = extract_matrix(matrix)?;
    require_square(extracted.rows, extracted.cols)?;
    let n = extracted.rows;
    let eigs = if is_hermitian(n, &extracted.data) {
        with_scalars!(&extracted.data, |m| dense::hermitian_eigenvalues(n, m))?.into()
    } else {
        sorted_general_eigenvalues(n, &extracted.data)?.into()
    };
    build_vector(&eigs, extracted.dim, extracted.display)
}

/// Whether an optional `"L"` or `"R"` asks for left eigenvectors.
fn is_left(value: Option<&Value>) -> Result<bool, ValueError> {
    match value {
        None => Ok(false),
        Some(Value::String(kind)) => match kind.as_str() {
            "L" | "l" => Ok(true),
            "R" | "r" => Ok(false),
            _ => Err(invalid_argument("invalid argument")),
        },
        Some(other) => Err(ValueError::TypeMismatch {
            expected: "a string",
            found: other.kind(),
        }),
    }
}

/// Normalized eigenvectors of a square matrix as columns.
///
/// The optional second argument selects `"R"` (default) for right
/// eigenvectors or `"L"` for left eigenvectors.
pub fn eigenvecs(args: &[Value]) -> Result<Value, ValueError> {
    let matrix = require_matrix(&args[0])?;
    let extracted = extract_matrix(matrix)?;
    require_square(extracted.rows, extracted.cols)?;
    let n = extracted.rows;
    let left = is_left(args.get(1))?;
    let data = if is_hermitian(n, &extracted.data) {
        with_scalars!(&extracted.data, |m| {
            let (_, rows) = dense::hermitian_eigen(n, m)?;
            dense::transposed(n, n, &rows).into()
        })
    } else {
        let mut eigs = sorted_general_eigenvalues(n, &extracted.data)?;
        let mut target = extracted.data;
        if left {
            target = with_scalars!(&target, |m| dense::adjoint(n, n, m).into());
            eigs.iter_mut().for_each(|lambda| *lambda = lambda.conj());
        }
        let mut rows = Vec::with_capacity(n * n);
        for lambda in eigs {
            rows.extend(eigenvector_for(n, &target, lambda)?);
        }
        dense::transposed(n, n, &rows).into()
    };
    build_matrix(n, n, &data, Dimension::DIMENSIONLESS, None)
}

/// Two square matrices of the same size.
fn matrix_pair(a: &Value, b: &Value) -> Result<(ExtractedMatrix, ExtractedMatrix), ValueError> {
    let a = extract_matrix(require_matrix(a)?)?;
    let b = extract_matrix(require_matrix(b)?)?;
    require_square(a.rows, a.cols)?;
    if (a.rows, a.cols) != (b.rows, b.cols) {
        return Err(invalid_argument("array size mismatch"));
    }
    Ok((a, b))
}

/// `a - factor * b`.
fn shifted_by(a: &Elements, factor: C64, b: &Elements) -> Elements {
    if let (Elements::Real(a), Elements::Real(b)) = (a, b)
        && factor.im == 0.0
    {
        let values = a.iter().zip(b).map(|(a, b)| a - factor.re * b);
        return values.collect::<Vec<_>>().into();
    }
    let (a, b) = (a.clone().into_complex(), b.clone().into_complex());
    let values = a.iter().zip(&b).map(|(a, b)| a.sub(factor.mul(*b)));
    values.collect::<Vec<_>>().into()
}

fn is_singular(n: usize, a: &Elements) -> Result<bool, ValueError> {
    let values = singular_values_core(n, a)?;
    Ok(values[n - 1] <= values[0] * n as f64 * f64::EPSILON)
}

/// The values `x` with `det(a - x b) = 0`, the largest first. `None` is an
/// infinite one, which exists when `b` is singular.
fn generalized_eigenvalues(
    n: usize,
    a: &Elements,
    b: &Elements,
) -> Result<Vec<Option<C64>>, ValueError> {
    if !is_singular(n, b)? {
        let quotient = solve_square_core(n, b, n, a)?;
        let values = sorted_general_eigenvalues(n, &quotient)?;
        return Ok(values.into_iter().map(Some).collect());
    }
    // `1 / (x - shift)` is an eigenvalue of `(a - shift b)^-1 b`, and it is
    // zero for the infinite ones.
    let size = |m: &Elements| with_scalars!(m, |m| dense::max_abs(m));
    let ratio = if size(b) > 0.0 && size(a) > 0.0 {
        size(a) / size(b)
    } else {
        1.0
    };
    for shift in [0.0, 0.731, -1.37, 2.93, -5.11] {
        let shift = C64::from_f64(shift * ratio);
        let shifted = shifted_by(a, shift, b);
        if is_singular(n, &shifted)? {
            continue;
        }
        let inverted = solve_square_core(n, &shifted, n, b)?;
        let largest = size(&inverted);
        let mut finite = Vec::with_capacity(n);
        for value in general_eigenvalues_core(n, &inverted)? {
            // A repeated zero is only found to the root of the precision.
            if value.abs() > largest * 1e-7 {
                finite.push(shift.add(C64::ONE.div(value)));
            }
        }
        sort_eigenvalues_descending(&mut finite);
        let scale = finite.iter().map(|value| value.abs()).fold(1.0, f64::max);
        for value in &mut finite {
            if value.im.abs() <= 1e-12 * scale {
                value.im = 0.0;
            }
        }
        let infinite = n - finite.len();
        let values = std::iter::repeat_n(None, infinite);
        return Ok(values.chain(finite.into_iter().map(Some)).collect());
    }
    Err(invalid_argument("matrix is singular"))
}

/// Generalized eigenvalues of a pair of square matrices, the largest first.
/// An infinite one is the largest number there is.
pub fn genvals(a: &Value, b: &Value) -> Result<Value, ValueError> {
    let (a, b) = matrix_pair(a, b)?;
    let values = generalized_eigenvalues(a.rows, &a.data, &b.data)?;
    let values = values
        .into_iter()
        .map(|value| value.unwrap_or(C64::from_f64(f64::MAX)))
        .collect::<Vec<_>>();
    let display = a.display.filter(|_| b.dim.is_dimensionless());
    build_vector(&values.into(), dim_div(a.dim, b.dim)?, display)
}

/// Generalized eigenvectors as columns, in the order of [`genvals`]. The
/// largest element of each is 1.
pub fn genvecs(args: &[Value]) -> Result<Value, ValueError> {
    let (a, b) = matrix_pair(&args[0], &args[1])?;
    let n = a.rows;
    let left = is_left(args.get(2))?;
    let mut rows = Vec::with_capacity(n * n);
    for value in generalized_eigenvalues(n, &a.data, &b.data)? {
        let mut pencil = match value {
            Some(value) => shifted_by(&a.data, value, &b.data),
            None => b.data.clone(),
        };
        if left {
            pencil = with_scalars!(&pencil, |m| dense::adjoint(n, n, m).into());
        }
        let mut vector = with_scalars!(&pencil, |m| {
            dense::least_direction(n, m).map(Elements::from)
        })?
        .into_complex();
        let size = |c: &C64| c.re.abs() + c.im.abs();
        let largest = vector
            .iter()
            .copied()
            .reduce(|best, c| if size(&c) > size(&best) { c } else { best })
            .filter(|c| size(c) > 0.0);
        if let Some(largest) = largest {
            vector.iter_mut().for_each(|c| *c = c.div(largest));
        }
        rows.extend(vector);
    }
    let data = dense::transposed(n, n, &rows).into();
    build_matrix(n, n, &data, Dimension::DIMENSIONLESS, None)
}

/// Normalized right eigenvector associated with eigenvalue `lambda`.
pub fn eigenvec(args: &[Value]) -> Result<Value, ValueError> {
    let matrix = require_matrix(&args[0])?;
    let extracted = extract_matrix(matrix)?;
    require_square(extracted.rows, extracted.cols)?;
    let (lambda, lambda_dim, _lambda_display) = scalar_parts(&args[1])?;
    if lambda_dim != extracted.dim {
        return Err(ValueError::DimensionMismatch);
    }
    let n = extracted.rows;
    let mut v = eigenvector_for(n, &extracted.data, lambda)?;
    normalize_vector(&mut v);
    build_vector(&v.into(), Dimension::DIMENSIONLESS, None)
}

// ============================================================================
// Sorting and lookup
// ============================================================================

enum SortKey<'a> {
    Number { value: f64, dim: Dimension },
    String(&'a str),
}

fn build_sort_keys<'a>(keys: &'a [Value]) -> Result<Vec<SortKey<'a>>, ValueError> {
    if keys.is_empty() {
        return Ok(Vec::new());
    }
    let all_strings = keys.iter().all(|v| matches!(v, Value::String(_)));
    if all_strings {
        let mut out = Vec::with_capacity(keys.len());
        for key in keys {
            let Value::String(text) = key else {
                unreachable!();
            };
            out.push(SortKey::String(text.as_str()));
        }
        return Ok(out);
    }
    let mut dim: Option<Dimension> = None;
    let mut out = Vec::with_capacity(keys.len());
    for key in keys {
        let (number, element_dim) = match key {
            Value::Number(number) => (*number, Dimension::DIMENSIONLESS),
            Value::Quantity(quantity) => {
                if quantity.is_point() {
                    return Err(ValueError::InvalidTemperatureOperation);
                }
                (quantity.value, quantity.dim)
            }
            Value::String(_) => {
                return Err(invalid_argument(
                    "vector must have uniform dimension or all strings",
                ));
            }
            other => {
                return Err(ValueError::TypeMismatch {
                    expected: "a number or quantity",
                    found: other.kind(),
                });
            }
        };
        match dim {
            None => dim = Some(element_dim),
            Some(existing) if existing != element_dim => {
                return Err(ValueError::DimensionMismatch);
            }
            Some(_) => {}
        }
        // Mathcad sorting ignores the imaginary part.
        out.push(SortKey::Number {
            value: number.re(),
            dim: element_dim,
        });
    }
    Ok(out)
}

fn sort_indices_by_keys(keys: &[Value]) -> Result<Vec<usize>, ValueError> {
    let parsed = build_sort_keys(keys)?;
    let mut order: Vec<usize> = (0..parsed.len()).collect();
    order.sort_by(|&i, &j| match (&parsed[i], &parsed[j]) {
        (SortKey::Number { value: a, dim: da }, SortKey::Number { value: b, dim: db }) => {
            if da != db {
                Ordering::Equal
            } else {
                a.partial_cmp(b).unwrap_or(Ordering::Equal)
            }
        }
        (SortKey::String(a), SortKey::String(b)) => a.cmp(b),
        _ => Ordering::Equal,
    });
    Ok(order)
}

/// Sort a vector in ascending order (strings lexicographically; complex
/// imaginary parts are ignored).
pub fn sort(value: &Value) -> Result<Value, ValueError> {
    let Value::Vector(items) = value else {
        return Err(ValueError::TypeMismatch {
            expected: "a vector",
            found: value.kind(),
        });
    };
    let order = sort_indices_by_keys(items)?;
    let sorted: Vec<Value> = order.into_iter().map(|i| items[i].clone()).collect();
    Value::vector(sorted)
}

fn origin_index(
    value: &Value,
    origin: i64,
    len: usize,
    axis: &'static str,
) -> Result<usize, ValueError> {
    let index = dimensionless_integer(value, "an integer index")?;
    let min = origin;
    let max = origin + len as i64 - 1;
    if index < min || index > max {
        let encoded = if index < 0 {
            usize::MAX
        } else {
            usize::try_from(index).unwrap_or(usize::MAX)
        };
        return Err(ValueError::IndexOutOfBounds {
            axis,
            index: encoded,
            len,
        });
    }
    Ok((index - origin) as usize)
}

/// Sort matrix rows so that column `n` (origin-aware index) is ascending.
pub fn csort(args: &[Value], origin: i64) -> Result<Value, ValueError> {
    let key_index_arg = &args[1];
    match &args[0] {
        Value::Vector(items) => {
            let col = origin_index(key_index_arg, origin, 1, "column")?;
            let _ = col;
            let order = sort_indices_by_keys(items)?;
            let sorted: Vec<Value> = order.into_iter().map(|i| items[i].clone()).collect();
            Value::vector(sorted)
        }
        Value::Matrix(matrix) => {
            validate_matrix(matrix)?;
            let col = origin_index(key_index_arg, origin, matrix.cols, "column")?;
            let keys: Vec<Value> = (0..matrix.rows)
                .map(|row| matrix.data[row * matrix.cols + col].clone())
                .collect();
            let order = sort_indices_by_keys(&keys)?;
            let mut data = Vec::with_capacity(matrix.data.len());
            for row in order {
                let start = row * matrix.cols;
                data.extend(matrix.data[start..start + matrix.cols].iter().cloned());
            }
            Value::matrix(matrix.rows, matrix.cols, data)
        }
        other => Err(ValueError::TypeMismatch {
            expected: "a vector or matrix",
            found: other.kind(),
        }),
    }
}

/// Sort matrix columns so that row `n` (origin-aware index) is ascending.
pub fn rsort(args: &[Value], origin: i64) -> Result<Value, ValueError> {
    let key_index_arg = &args[1];
    match &args[0] {
        Value::Vector(items) => {
            let _row = origin_index(key_index_arg, origin, items.len(), "row")?;
            Value::vector(items.clone())
        }
        Value::Matrix(matrix) => {
            validate_matrix(matrix)?;
            let row = origin_index(key_index_arg, origin, matrix.rows, "row")?;
            let keys: Vec<Value> = (0..matrix.cols)
                .map(|col| matrix.data[row * matrix.cols + col].clone())
                .collect();
            let order = sort_indices_by_keys(&keys)?;
            let mut data = Vec::with_capacity(matrix.data.len());
            for r in 0..matrix.rows {
                for &col in &order {
                    data.push(matrix.data[r * matrix.cols + col].clone());
                }
            }
            Value::matrix(matrix.rows, matrix.cols, data)
        }
        other => Err(ValueError::TypeMismatch {
            expected: "a vector or matrix",
            found: other.kind(),
        }),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MatchModifier {
    Eq,
    Not,
    Lt,
    Gt,
    Leq,
    Geq,
    Near,
    Range,
}

fn parse_modifier(value: Option<&Value>) -> Result<MatchModifier, ValueError> {
    let Some(value) = value else {
        return Ok(MatchModifier::Eq);
    };
    let Value::String(text) = value else {
        return Err(ValueError::TypeMismatch {
            expected: "a string",
            found: value.kind(),
        });
    };
    match text.as_str() {
        "eq" => Ok(MatchModifier::Eq),
        "not" => Ok(MatchModifier::Not),
        "lt" => Ok(MatchModifier::Lt),
        "gt" => Ok(MatchModifier::Gt),
        "leq" => Ok(MatchModifier::Leq),
        "geq" => Ok(MatchModifier::Geq),
        "near" => Ok(MatchModifier::Near),
        "range" => Ok(MatchModifier::Range),
        _ => Err(invalid_argument("invalid modifier")),
    }
}

fn numeric_pair<'a>(candidate: &'a Value, target: &'a Value) -> Option<(C64, C64, Dimension)> {
    match (candidate, target) {
        (Value::Number(a), Value::Number(b)) => Some((
            C64::from_number(*a),
            C64::from_number(*b),
            Dimension::DIMENSIONLESS,
        )),
        (Value::Quantity(a), Value::Quantity(b)) => {
            if a.is_point() || b.is_point() || a.dim != b.dim {
                return None;
            }
            Some((C64::from_number(a.value), C64::from_number(b.value), a.dim))
        }
        _ => None,
    }
}

fn real_value(value: &Value) -> Option<(f64, Dimension)> {
    match value {
        Value::Number(Number::Real(x)) => Some((*x, Dimension::DIMENSIONLESS)),
        Value::Quantity(q) => {
            if q.is_point() {
                return None;
            }
            let Number::Real(x) = q.value else {
                return None;
            };
            Some((x, q.dim))
        }
        _ => None,
    }
}

fn almost_equal_pair(a: C64, b: C64, tol: f64) -> bool {
    let scale = a.abs().max(b.abs()).max(1.0);
    a.sub(b).abs() <= tol * scale
}

fn parse_range_bounds(target: &Value) -> Result<(C64, C64, Dimension), ValueError> {
    let (items, dim) = match target {
        Value::Vector(items) => {
            let extracted = extract_vector(target)?;
            (items, extracted.dim)
        }
        _ => {
            return Err(ValueError::TypeMismatch {
                expected: "a vector",
                found: target.kind(),
            });
        }
    };
    if items.len() != 2 {
        return Err(invalid_argument("invalid range"));
    }
    let first = scalar_parts(&items[0])?;
    let second = scalar_parts(&items[1])?;
    if first.1 != dim || second.1 != dim {
        return Err(ValueError::DimensionMismatch);
    }
    if first.0.im != 0.0 || second.0.im != 0.0 {
        return Err(ValueError::TypeMismatch {
            expected: "a real number",
            found: ValueKind::Number,
        });
    }
    Ok((first.0, second.0, dim))
}

fn matches_criterion(
    candidate: &Value,
    target: &Value,
    modifier: MatchModifier,
    tol: f64,
    range_bounds: Option<(C64, C64, Dimension)>,
) -> Result<bool, ValueError> {
    match modifier {
        MatchModifier::Eq => Ok(values_equal(candidate, target, tol)),
        MatchModifier::Not => Ok(!values_equal(candidate, target, tol)),
        MatchModifier::Lt | MatchModifier::Gt | MatchModifier::Leq | MatchModifier::Geq => {
            let Some((z, z_dim)) = real_value(target) else {
                return Err(ValueError::TypeMismatch {
                    expected: "a real scalar",
                    found: target.kind(),
                });
            };
            let Some((c, c_dim)) = real_value(candidate) else {
                return Ok(false);
            };
            if z_dim != c_dim {
                return Ok(false);
            }
            Ok(match modifier {
                MatchModifier::Lt => c < z,
                MatchModifier::Gt => c > z,
                MatchModifier::Leq => c <= z,
                MatchModifier::Geq => c >= z,
                _ => unreachable!(),
            })
        }
        MatchModifier::Near => {
            let Some((z, z_dim)) = real_value(target) else {
                return Err(ValueError::TypeMismatch {
                    expected: "a real scalar",
                    found: target.kind(),
                });
            };
            let Some((c, c_dim)) = real_value(candidate) else {
                return Ok(false);
            };
            if z_dim != c_dim {
                return Ok(false);
            }
            Ok((c - z).abs() <= tol * (1.0 + z.abs().max(c.abs())))
        }
        MatchModifier::Range => {
            let Some((lo, hi, dim)) = range_bounds else {
                return Ok(false);
            };
            let Some((c, c_dim)) = real_value(candidate) else {
                return Ok(false);
            };
            if c_dim != dim {
                return Ok(false);
            }
            let a = lo.re.min(hi.re);
            let b = lo.re.max(hi.re);
            Ok(c >= a && c <= b)
        }
    }
}

fn values_equal(candidate: &Value, target: &Value, tol: f64) -> bool {
    match (candidate, target) {
        (Value::String(a), Value::String(b)) => a == b,
        (Value::Bool(a), Value::Bool(b)) => a == b,
        _ => {
            if let Some((a, b, _dim)) = numeric_pair(candidate, target) {
                almost_equal_pair(a, b, tol)
            } else {
                false
            }
        }
    }
}

fn collect_match_positions(
    z: &Value,
    array: &Value,
    modifier: MatchModifier,
    origin: i64,
    tol: f64,
) -> Result<Vec<(usize, usize)>, ValueError> {
    let (rows, cols) = array_is_vector_or_matrix(array)?;
    if rows == 0 {
        return Err(invalid_argument("no matching values found"));
    }
    let range_bounds = if modifier == MatchModifier::Range {
        Some(parse_range_bounds(z)?)
    } else {
        None
    };
    if matches!(
        modifier,
        MatchModifier::Lt | MatchModifier::Gt | MatchModifier::Leq | MatchModifier::Geq
    ) {
        // Validate target is a real scalar up front.
        if real_value(z).is_none() {
            return Err(ValueError::TypeMismatch {
                expected: "a real scalar",
                found: z.kind(),
            });
        }
    } else if modifier == MatchModifier::Near && real_value(z).is_none() {
        return Err(ValueError::TypeMismatch {
            expected: "a real scalar",
            found: z.kind(),
        });
    }

    if modifier == MatchModifier::Near {
        let Some((z_value, z_dim)) = real_value(z) else {
            return Err(ValueError::TypeMismatch {
                expected: "a real scalar",
                found: z.kind(),
            });
        };
        let mut best = f64::INFINITY;
        for col in 0..cols {
            for row in 0..rows {
                let element = array_get(array, row, col)?;
                if let Some((c, c_dim)) = real_value(element)
                    && c_dim == z_dim
                {
                    best = best.min((c - z_value).abs());
                }
            }
        }
        if !best.is_finite() {
            return Err(invalid_argument("no matching values found"));
        }
        let mut positions = Vec::new();
        for col in 0..cols {
            for row in 0..rows {
                let element = array_get(array, row, col)?;
                if let Some((c, c_dim)) = real_value(element)
                    && c_dim == z_dim
                {
                    let diff = (c - z_value).abs();
                    if diff <= best + tol * (1.0 + z_value.abs().max(c.abs())) {
                        positions.push((row, col));
                    }
                }
            }
        }
        let _ = origin;
        if positions.is_empty() {
            return Err(invalid_argument("no matching values found"));
        }
        return Ok(positions);
    }

    let mut positions = Vec::new();
    for col in 0..cols {
        for row in 0..rows {
            let element = array_get(array, row, col)?;
            if matches_criterion(element, z, modifier, tol, range_bounds)? {
                positions.push((row, col));
            }
        }
    }
    if positions.is_empty() {
        return Err(invalid_argument("no matching values found"));
    }
    Ok(positions)
}

/// Mathcad `match(z, A, [modifier])`.
///
/// For a vector (or one-column matrix) the result is a vector of origin-aware
/// indices. For a matrix with more than one column the result is a nested
/// vector of `[row, col]` index pairs in column-wise scan order.
pub fn match_values(args: &[Value], origin: i64) -> Result<Value, ValueError> {
    let z = &args[0];
    let array = &args[1];
    let modifier = parse_modifier(args.get(2))?;
    let positions = collect_match_positions(z, array, modifier, origin, DEFAULT_TOL)?;
    let (rows, cols) = array_is_vector_or_matrix(array)?;
    if cols <= 1 {
        let mut result = Vec::with_capacity(positions.len());
        for (row, _col) in positions {
            let index = origin as f64 + row as f64;
            result.push(Value::Number(Number::Real(index)));
        }
        Value::vector(result)
    } else {
        let _ = rows;
        let mut result = Vec::with_capacity(positions.len());
        for (row, col) in positions {
            let pair = Value::vector(vec![
                Value::Number(Number::Real(origin as f64 + row as f64)),
                Value::Number(Number::Real(origin as f64 + col as f64)),
            ])?;
            result.push(pair);
        }
        Ok(Value::Vector(result))
    }
}

/// Mathcad `lookup(z, A, B, [modifier])`.
pub fn lookup(args: &[Value], origin: i64) -> Result<Value, ValueError> {
    let z = &args[0];
    let a = &args[1];
    let b = &args[2];
    let modifier = parse_modifier(args.get(3))?;
    let (a_rows, a_cols) = array_is_vector_or_matrix(a)?;
    let (b_rows, b_cols) = array_is_vector_or_matrix(b)?;
    if a_rows != b_rows || a_cols != b_cols {
        return Err(invalid_argument("array size mismatch"));
    }
    let positions = collect_match_positions(z, a, modifier, origin, DEFAULT_TOL)?;
    let mut result = Vec::with_capacity(positions.len());
    for (row, col) in positions {
        result.push(array_get(b, row, col)?.clone());
    }
    Value::vector(result)
}

fn near_match_indices(
    candidates: &[&Value],
    target: &Value,
    tol: f64,
) -> Result<Vec<usize>, ValueError> {
    let Some((z_value, z_dim)) = real_value(target) else {
        return Err(ValueError::TypeMismatch {
            expected: "a real scalar",
            found: target.kind(),
        });
    };
    let mut best = f64::INFINITY;
    for candidate in candidates {
        if let Some((c, c_dim)) = real_value(candidate)
            && c_dim == z_dim
        {
            best = best.min((c - z_value).abs());
        }
    }
    if !best.is_finite() {
        return Err(invalid_argument("no matching values found"));
    }
    let mut matches = Vec::new();
    for (index, candidate) in candidates.iter().enumerate() {
        if let Some((c, c_dim)) = real_value(candidate)
            && c_dim == z_dim
        {
            let diff = (c - z_value).abs();
            if diff <= best + tol * (1.0 + z_value.abs().max(c.abs())) {
                matches.push(index);
            }
        }
    }
    if matches.is_empty() {
        return Err(invalid_argument("no matching values found"));
    }
    Ok(matches)
}

/// Mathcad `vlookup(z, A, c, [modifier])`.
pub fn vlookup(args: &[Value], origin: i64) -> Result<Value, ValueError> {
    let z = &args[0];
    let array = &args[1];
    let column_value = &args[2];
    let modifier = parse_modifier(args.get(3))?;
    let (rows, cols) = array_is_vector_or_matrix(array)?;
    let column = origin_index(column_value, origin, cols, "column")?;
    if modifier == MatchModifier::Near {
        let mut candidates = Vec::with_capacity(rows);
        for row in 0..rows {
            candidates.push(array_get(array, row, 0)?);
        }
        let matched_rows = near_match_indices(&candidates, z, DEFAULT_TOL)?;
        let mut result = Vec::with_capacity(matched_rows.len());
        for row in matched_rows {
            result.push(array_get(array, row, column)?.clone());
        }
        return Value::vector(result);
    }
    let range_bounds = if modifier == MatchModifier::Range {
        Some(parse_range_bounds(z)?)
    } else {
        None
    };
    let mut result = Vec::new();
    for row in 0..rows {
        let first = array_get(array, row, 0)?;
        if matches_criterion(first, z, modifier, DEFAULT_TOL, range_bounds)? {
            result.push(array_get(array, row, column)?.clone());
        }
    }
    if result.is_empty() {
        return Err(invalid_argument("no matching values found"));
    }
    Value::vector(result)
}

/// Mathcad `hlookup(z, A, r, [modifier])`.
pub fn hlookup(args: &[Value], origin: i64) -> Result<Value, ValueError> {
    let z = &args[0];
    let array = &args[1];
    let row_value = &args[2];
    let modifier = parse_modifier(args.get(3))?;
    // Treat a plain vector as a single-row array for horizontal lookup.
    let (rows, cols) = match array {
        Value::Vector(items) => (1usize, items.len()),
        Value::Matrix(matrix) => {
            validate_matrix(matrix)?;
            (matrix.rows, matrix.cols)
        }
        other => {
            return Err(ValueError::TypeMismatch {
                expected: "a matrix",
                found: other.kind(),
            });
        }
    };
    let row = origin_index(row_value, origin, rows, "row")?;
    if modifier == MatchModifier::Near {
        let candidates: Vec<&Value> = match array {
            Value::Vector(items) => items.iter().collect(),
            Value::Matrix(_) => {
                let mut header = Vec::with_capacity(cols);
                for col in 0..cols {
                    header.push(array_get(array, 0, col)?);
                }
                header
            }
            _ => unreachable!(),
        };
        let matched_cols = near_match_indices(&candidates, z, DEFAULT_TOL)?;
        let mut result = Vec::with_capacity(matched_cols.len());
        for col in matched_cols {
            let value = match array {
                Value::Vector(items) => items
                    .get(col)
                    .ok_or_else(|| invalid_argument("array index out of bounds"))?,
                Value::Matrix(_) => array_get(array, row, col)?,
                _ => unreachable!(),
            };
            result.push(value.clone());
        }
        return Value::vector(result);
    }
    let range_bounds = if modifier == MatchModifier::Range {
        Some(parse_range_bounds(z)?)
    } else {
        None
    };
    let mut result = Vec::new();
    for col in 0..cols {
        let first = match array {
            Value::Vector(items) => items
                .get(col)
                .ok_or_else(|| invalid_argument("array index out of bounds"))?,
            Value::Matrix(_) => array_get(array, 0, col)?,
            _ => unreachable!(),
        };
        if matches_criterion(first, z, modifier, DEFAULT_TOL, range_bounds)? {
            let value = match array {
                Value::Vector(items) => items
                    .get(col)
                    .ok_or_else(|| invalid_argument("array index out of bounds"))?,
                Value::Matrix(_) => array_get(array, row, col)?,
                _ => unreachable!(),
            };
            result.push(value.clone());
        }
    }
    if result.is_empty() {
        return Err(invalid_argument("no matching values found"));
    }
    Value::vector(result)
}

/// Mathcad `vhlookup(z1, z2, A, [modifier])`.
pub fn vhlookup(args: &[Value], origin: i64) -> Result<Value, ValueError> {
    let z1 = &args[0];
    let z2 = &args[1];
    let array = &args[2];
    let modifier = parse_modifier(args.get(3))?;
    let matrix = require_matrix(array)?;
    let extracted = extract_matrix(matrix)?;
    let row_matches = if modifier == MatchModifier::Near {
        let candidates: Vec<&Value> = (0..extracted.rows)
            .map(|row| &matrix.data[row * matrix.cols])
            .collect();
        near_match_indices(&candidates, z1, DEFAULT_TOL)?
    } else {
        let range_bounds = if modifier == MatchModifier::Range {
            Some(parse_range_bounds(z1)?)
        } else {
            None
        };
        let mut matches = Vec::new();
        for row in 0..extracted.rows {
            let first = &matrix.data[row * matrix.cols];
            if matches_criterion(first, z1, modifier, DEFAULT_TOL, range_bounds)? {
                matches.push(row);
            }
        }
        matches
    };
    let col_matches = if modifier == MatchModifier::Near {
        let candidates: Vec<&Value> = matrix.data.iter().take(extracted.cols).collect();
        near_match_indices(&candidates, z2, DEFAULT_TOL)?
    } else {
        let range_bounds = if modifier == MatchModifier::Range {
            Some(parse_range_bounds(z2)?)
        } else {
            None
        };
        let mut matches = Vec::new();
        for (col, first) in matrix.data.iter().enumerate().take(extracted.cols) {
            if matches_criterion(first, z2, modifier, DEFAULT_TOL, range_bounds)? {
                matches.push(col);
            }
        }
        matches
    };
    let _ = origin;
    if row_matches.is_empty() || col_matches.is_empty() {
        return Err(invalid_argument("no matching values found"));
    }
    let mut data = Vec::with_capacity(row_matches.len() * col_matches.len());
    for &row in &row_matches {
        for &col in &col_matches {
            data.push(matrix.data[row * matrix.cols + col].clone());
        }
    }
    Value::matrix(row_matches.len(), col_matches.len(), data)
}

// ============================================================================
// Number-theoretic helpers
// ============================================================================

fn is_integer_valued(x: f64) -> bool {
    x.is_finite() && x.fract() == 0.0 && x.abs() <= 9_007_199_254_740_992.0
}

fn collect_integer_args(args: &[Value]) -> Result<Vec<u64>, ValueError> {
    let mut out = Vec::new();
    for arg in args {
        match arg {
            Value::Number(Number::Real(x)) => {
                if !is_integer_valued(*x) {
                    return Err(invalid_argument("must be integer"));
                }
                out.push(x.abs() as u64);
            }
            Value::Number(Number::Complex(_)) => {
                return Err(ValueError::TypeMismatch {
                    expected: "a real number",
                    found: ValueKind::Number,
                });
            }
            Value::Quantity(_) => return Err(ValueError::DimensionMismatch),
            Value::Vector(items) => {
                for item in items {
                    match item {
                        Value::Number(Number::Real(x)) => {
                            if !is_integer_valued(*x) {
                                return Err(invalid_argument("must be integer"));
                            }
                            out.push(x.abs() as u64);
                        }
                        Value::Number(Number::Complex(_)) => {
                            return Err(ValueError::TypeMismatch {
                                expected: "a real number",
                                found: ValueKind::Number,
                            });
                        }
                        Value::Quantity(_) => return Err(ValueError::DimensionMismatch),
                        other => {
                            return Err(ValueError::TypeMismatch {
                                expected: "a real number",
                                found: other.kind(),
                            });
                        }
                    }
                }
            }
            Value::Matrix(matrix) => {
                validate_matrix(matrix)?;
                for item in &matrix.data {
                    match item {
                        Value::Number(Number::Real(x)) => {
                            if !is_integer_valued(*x) {
                                return Err(invalid_argument("must be integer"));
                            }
                            out.push(x.abs() as u64);
                        }
                        Value::Number(Number::Complex(_)) => {
                            return Err(ValueError::TypeMismatch {
                                expected: "a real number",
                                found: ValueKind::Number,
                            });
                        }
                        Value::Quantity(_) => return Err(ValueError::DimensionMismatch),
                        other => {
                            return Err(ValueError::TypeMismatch {
                                expected: "a real number",
                                found: other.kind(),
                            });
                        }
                    }
                }
            }
            other => {
                return Err(ValueError::TypeMismatch {
                    expected: "a number or matrix",
                    found: other.kind(),
                });
            }
        }
    }
    if out.is_empty() {
        return Err(invalid_argument("at least one argument is required"));
    }
    Ok(out)
}

fn gcd_u64(mut a: u64, mut b: u64) -> u64 {
    while b != 0 {
        let r = a % b;
        a = b;
        b = r;
    }
    a
}

/// Greatest common divisor of one or more dimensionless integer scalars,
/// vectors, or matrices.
pub fn gcd(args: &[Value]) -> Result<Value, ValueError> {
    let values = collect_integer_args(args)?;
    let mut acc = values[0];
    for &value in &values[1..] {
        acc = gcd_u64(acc, value);
    }
    Number::real(acc as f64).map(Value::Number)
}

/// Least common multiple of one or more dimensionless integer scalars,
/// vectors, or matrices.
pub fn lcm(args: &[Value]) -> Result<Value, ValueError> {
    let values = collect_integer_args(args)?;
    let mut acc = values[0];
    for &value in &values[1..] {
        if acc == 0 || value == 0 {
            acc = 0;
            continue;
        }
        let g = gcd_u64(acc, value);
        let next = (acc as u128 / g as u128) * value as u128;
        if next > 9_007_199_254_740_992u128 {
            return Err(invalid_argument("significance lost"));
        }
        acc = next as u64;
    }
    Number::real(acc as f64).map(Value::Number)
}

// ============================================================================
// Internal unit tests for numerical kernels
// ============================================================================

#[cfg(test)]
mod tests {
    use super::*;

    fn c(x: f64, y: f64) -> C64 {
        C64::new(x, y)
    }

    #[test]
    fn complex_kernel_basics() {
        assert!((c(3.0, 4.0).abs() - 5.0).abs() < 1e-12);
        let q = c(1.0, 2.0).div(c(3.0, -4.0));
        let expected = c(-0.2, 0.4);
        assert!((q.sub(expected).abs()) < 1e-12);
        let root = c(-1.0, 0.0).sqrt();
        assert!(root.sub(c(0.0, 1.0)).abs() < 1e-12);
    }

    #[test]
    fn general_qr_eigenvalues_simple_examples() {
        let rotation = vec![c(0.0, 0.0), c(-1.0, 0.0), c(1.0, 0.0), c(0.0, 0.0)];
        let mut vals = general_eigenvalues_core(2, &rotation.into()).unwrap();
        sort_eigenvalues_descending(&mut vals);
        let has_i = vals.iter().any(|v| v.sub(c(0.0, 1.0)).abs() < 1e-8);
        let has_neg_i = vals.iter().any(|v| v.sub(c(0.0, -1.0)).abs() < 1e-8);
        assert!(has_i && has_neg_i, "got {vals:?}");

        let triangular = vec![
            c(5.0, 0.0),
            c(1.0, 0.0),
            c(2.0, 0.0),
            c(0.0, 0.0),
            c(3.0, 0.0),
            c(4.0, 0.0),
            c(0.0, 0.0),
            c(0.0, 0.0),
            c(-1.0, 0.0),
        ];
        let mut vals = general_eigenvalues_core(3, &triangular.into()).unwrap();
        sort_eigenvalues_descending(&mut vals);
        assert!(vals[0].sub(c(5.0, 0.0)).abs() < 1e-8);
        assert!(vals[1].sub(c(3.0, 0.0)).abs() < 1e-8);
        assert!(vals[2].sub(c(-1.0, 0.0)).abs() < 1e-8);
    }

    #[test]
    fn general_eigenvalues_match_the_characteristic_invariants() {
        for n in [4, 11, 30] {
            let value = |i: usize, j: usize| ((i * 7 + j * 13) as f64).sin() * (1 + i % 3) as f64;
            let a: Vec<f64> = (0..n * n).map(|k| value(k / n, k % n)).collect();
            let trace: f64 = a.iter().step_by(n + 1).sum();
            let squares: f64 = (0..n * n)
                .map(|k| value(k / n, k % n) * value(k % n, k / n))
                .sum();
            let eigs = general_eigenvalues_core(n, &a.into()).unwrap();
            let sum = eigs.iter().fold(C64::ZERO, |sum, &x| sum.add(x));
            let square_sum = eigs.iter().fold(C64::ZERO, |sum, &x| sum.add(x.mul(x)));
            assert!(sum.sub(c(trace, 0.0)).abs() < 1e-9, "{sum:?} {trace}");
            assert!(square_sum.sub(c(squares, 0.0)).abs() < 1e-8);
        }
    }
}
