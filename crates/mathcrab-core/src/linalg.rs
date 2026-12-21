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
            re: if re == 0.0 { 0.0 } else { re },
            im: if im == 0.0 { 0.0 } else { im },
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

struct ExtractedMatrix {
    rows: usize,
    cols: usize,
    data: Vec<C64>,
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
    data: Vec<C64>,
    dim: Dimension,
    display: Option<String>,
}

fn scalar_parts(value: &Value) -> Result<(C64, Dimension, Option<String>), ValueError> {
    match value {
        Value::Number(number) => Ok((C64::from_number(*number), Dimension::DIMENSIONLESS, None)),
        Value::Quantity(quantity) => {
            if quantity.is_point() {
                return Err(ValueError::InvalidTemperatureOperation);
            }
            Ok((
                C64::from_number(quantity.value),
                quantity.dim,
                quantity.display.clone(),
            ))
        }
        other => Err(ValueError::TypeMismatch {
            expected: "a number or quantity",
            found: other.kind(),
        }),
    }
}

fn extract_matrix(matrix: &Matrix) -> Result<ExtractedMatrix, ValueError> {
    validate_matrix(matrix)?;
    let len = matrix.data.len();
    if len > MAX_MATRIX_LEN {
        return Err(ValueError::InvalidArgument(
            "matrix exceeds maximum element count".into(),
        ));
    }
    let mut data = Vec::with_capacity(len);
    let mut dim: Option<Dimension> = None;
    let mut display_consistent = true;
    let mut common_display: Option<String> = None;
    for (index, element) in matrix.data.iter().enumerate() {
        let (c, element_dim, element_display) = scalar_parts(element)?;
        match dim {
            None => {
                dim = Some(element_dim);
                common_display = element_display.clone();
            }
            Some(existing) if existing != element_dim => {
                return Err(ValueError::DimensionMismatch);
            }
            Some(_) => {}
        }
        if index > 0 && element_display != common_display {
            display_consistent = false;
        }
        data.push(c);
    }
    let dim = dim.unwrap_or(Dimension::DIMENSIONLESS);
    let display = if display_consistent {
        common_display
    } else {
        None
    };
    Ok(ExtractedMatrix {
        rows: matrix.rows,
        cols: matrix.cols,
        data,
        dim,
        display: if dim.is_dimensionless() {
            None
        } else {
            display
        },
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
    let mut data = Vec::with_capacity(items.len());
    let mut dim: Option<Dimension> = None;
    let mut display_consistent = true;
    let mut common_display: Option<String> = None;
    for (index, item) in items.iter().enumerate() {
        let (c, element_dim, element_display) = scalar_parts(item)?;
        match dim {
            None => {
                dim = Some(element_dim);
                common_display = element_display.clone();
            }
            Some(existing) if existing != element_dim => {
                return Err(ValueError::DimensionMismatch);
            }
            Some(_) => {}
        }
        if index > 0 && element_display != common_display {
            display_consistent = false;
        }
        data.push(c);
    }
    let dim = dim.unwrap_or(Dimension::DIMENSIONLESS);
    let display = if display_consistent {
        common_display
    } else {
        None
    };
    Ok(ExtractedVector {
        len: items.len(),
        data,
        dim,
        display: if dim.is_dimensionless() {
            None
        } else {
            display
        },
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
        let display = display.filter(|symbol| {
            mathcrab_units::lookup_unit_info(symbol).is_some_and(|info| info.dim == dim)
        });
        QuantityValue::new(number, dim, display).map(Value::Quantity)
    }
}

fn build_vector(
    data: &[C64],
    dim: Dimension,
    display: Option<String>,
) -> Result<Value, ValueError> {
    let mut values = Vec::with_capacity(data.len());
    for &c in data {
        values.push(build_scalar(c, dim, display.clone())?);
    }
    Value::vector(values)
}

fn build_matrix(
    rows: usize,
    cols: usize,
    data: &[C64],
    dim: Dimension,
    display: Option<String>,
) -> Result<Value, ValueError> {
    let mut values = Vec::with_capacity(data.len());
    for &c in data {
        values.push(build_scalar(c, dim, display.clone())?);
    }
    Value::matrix(rows, cols, values)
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
            Value::Number(_) | Value::Quantity(_) | Value::Bool(_) | Value::String(_) => {
                blocks.push((1, 1, vec![value.clone()]))
            }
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
            Value::Number(_) | Value::Quantity(_) | Value::Bool(_) | Value::String(_) => {
                blocks.push((1, 1, vec![value.clone()]))
            }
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

fn matrix_max_abs(data: &[C64]) -> f64 {
    data.iter()
        .map(|c| c.abs())
        .filter(|v| v.is_finite())
        .fold(0.0, f64::max)
}

fn det_core(rows: usize, data: &[C64]) -> Result<C64, ValueError> {
    if rows == 0 {
        return Ok(C64::ONE);
    }
    if data.iter().any(|c| !c.is_finite()) {
        return Err(ValueError::NonFiniteResult);
    }
    let mut m = data.to_vec();
    let mut det = C64::ONE;
    for k in 0..rows {
        let mut pivot = k;
        let mut max = m[k * rows + k].abs();
        for i in (k + 1)..rows {
            let value = m[i * rows + k].abs();
            if value > max {
                max = value;
                pivot = i;
            }
        }
        if max == 0.0 || !max.is_finite() {
            return Ok(C64::ZERO);
        }
        if pivot != k {
            for j in 0..rows {
                m.swap(k * rows + j, pivot * rows + j);
            }
            det = det.neg();
        }
        let piv = m[k * rows + k];
        det = det.mul(piv);
        for i in (k + 1)..rows {
            let factor = m[i * rows + k].div(piv);
            if factor.is_zero() {
                m[i * rows + k] = C64::ZERO;
                continue;
            }
            for j in (k + 1)..rows {
                m[i * rows + j] = m[i * rows + j].sub(factor.mul(m[k * rows + j]));
            }
            m[i * rows + k] = C64::ZERO;
        }
    }
    if !det.is_finite() {
        return Err(ValueError::NonFiniteResult);
    }
    Ok(det)
}

fn inverse_core(rows: usize, data: &[C64]) -> Result<Vec<C64>, ValueError> {
    if data.iter().any(|c| !c.is_finite()) {
        return Err(ValueError::NonFiniteResult);
    }
    let scale = matrix_max_abs(data);
    if scale == 0.0 {
        return Err(invalid_argument("matrix is singular"));
    }
    let tol = scale * 1e-14 * rows.max(1) as f64;
    let mut a = data.to_vec();
    let mut inv = vec![C64::ZERO; rows * rows];
    for i in 0..rows {
        inv[i * rows + i] = C64::ONE;
    }
    for k in 0..rows {
        let mut pivot = k;
        let mut max = a[k * rows + k].abs();
        for i in (k + 1)..rows {
            let value = a[i * rows + k].abs();
            if value > max {
                max = value;
                pivot = i;
            }
        }
        if max <= tol || !max.is_finite() {
            return Err(invalid_argument("matrix is singular"));
        }
        if pivot != k {
            for j in 0..rows {
                a.swap(k * rows + j, pivot * rows + j);
                inv.swap(k * rows + j, pivot * rows + j);
            }
        }
        let piv = a[k * rows + k];
        for j in 0..rows {
            a[k * rows + j] = a[k * rows + j].div(piv);
            inv[k * rows + j] = inv[k * rows + j].div(piv);
        }
        for i in 0..rows {
            if i == k {
                continue;
            }
            let factor = a[i * rows + k];
            if factor.is_zero() {
                continue;
            }
            for j in 0..rows {
                a[i * rows + j] = a[i * rows + j].sub(factor.mul(a[k * rows + j]));
                inv[i * rows + j] = inv[i * rows + j].sub(factor.mul(inv[k * rows + j]));
            }
        }
    }
    if inv.iter().any(|c| !c.is_finite()) {
        return Err(ValueError::NonFiniteResult);
    }
    Ok(inv)
}

fn solve_square_core(
    n: usize,
    a: &[C64],
    rhs_cols: usize,
    b: &[C64],
) -> Result<Vec<C64>, ValueError> {
    if a.iter().any(|c| !c.is_finite()) || b.iter().any(|c| !c.is_finite()) {
        return Err(ValueError::NonFiniteResult);
    }
    let scale = matrix_max_abs(a);
    if scale == 0.0 {
        return Err(invalid_argument("matrix is singular"));
    }
    let tol = scale * 1e-14 * n.max(1) as f64;
    let mut m = a.to_vec();
    let mut x = b.to_vec();
    for k in 0..n {
        let mut pivot = k;
        let mut max = m[k * n + k].abs();
        for i in (k + 1)..n {
            let value = m[i * n + k].abs();
            if value > max {
                max = value;
                pivot = i;
            }
        }
        if max <= tol || !max.is_finite() {
            return Err(invalid_argument("matrix is singular"));
        }
        if pivot != k {
            for j in 0..n {
                m.swap(k * n + j, pivot * n + j);
            }
            for j in 0..rhs_cols {
                x.swap(k * rhs_cols + j, pivot * rhs_cols + j);
            }
        }
        let piv = m[k * n + k];
        for j in 0..n {
            m[k * n + j] = m[k * n + j].div(piv);
        }
        for j in 0..rhs_cols {
            x[k * rhs_cols + j] = x[k * rhs_cols + j].div(piv);
        }
        for i in 0..n {
            if i == k {
                continue;
            }
            let factor = m[i * n + k];
            if factor.is_zero() {
                continue;
            }
            for j in 0..n {
                m[i * n + j] = m[i * n + j].sub(factor.mul(m[k * n + j]));
            }
            for j in 0..rhs_cols {
                x[i * rhs_cols + j] = x[i * rhs_cols + j].sub(factor.mul(x[k * rhs_cols + j]));
            }
        }
    }
    if x.iter().any(|c| !c.is_finite()) {
        return Err(ValueError::NonFiniteResult);
    }
    Ok(x)
}

fn lu_core(rows: usize, cols: usize, a: &[C64]) -> (Vec<C64>, Vec<C64>, Vec<C64>) {
    let k = rows.min(cols);
    let mut u_work = a.to_vec();
    let mut l = vec![C64::ZERO; rows * k];
    for i in 0..k {
        l[i * k + i] = C64::ONE;
    }
    let mut perm: Vec<usize> = (0..rows).collect();
    for col in 0..k {
        let mut pivot = col;
        let mut max = u_work[col * cols + col].abs();
        for i in (col + 1)..rows {
            let value = u_work[i * cols + col].abs();
            if value > max {
                max = value;
                pivot = i;
            }
        }
        if max == 0.0 || !max.is_finite() {
            continue;
        }
        if pivot != col {
            for j in 0..cols {
                u_work.swap(col * cols + j, pivot * cols + j);
            }
            perm.swap(col, pivot);
            for j in 0..col {
                l.swap(col * k + j, pivot * k + j);
            }
        }
        let piv = u_work[col * cols + col];
        for i in (col + 1)..rows {
            let factor = u_work[i * cols + col].div(piv);
            l[i * k + col] = factor;
            if !factor.is_zero() {
                for j in col..cols {
                    u_work[i * cols + j] =
                        u_work[i * cols + j].sub(factor.mul(u_work[col * cols + j]));
                }
            }
            u_work[i * cols + col] = C64::ZERO;
        }
    }
    let mut p = vec![C64::ZERO; rows * rows];
    for i in 0..rows {
        let col = perm[i];
        p[i * rows + col] = C64::ONE;
    }
    let mut u = Vec::with_capacity(k * cols);
    for i in 0..k {
        u.extend_from_slice(&u_work[i * cols..(i + 1) * cols]);
    }
    (p, l, u)
}

fn qr_core(rows: usize, cols: usize, a: &[C64]) -> Result<(Vec<C64>, Vec<C64>), ValueError> {
    if a.iter().any(|c| !c.is_finite()) {
        return Err(ValueError::NonFiniteResult);
    }
    let mut r = a.to_vec();
    let mut q = vec![C64::ZERO; rows * rows];
    for i in 0..rows {
        q[i * rows + i] = C64::ONE;
    }
    let steps = rows.min(cols);
    for step in 0..steps {
        let len = rows - step;
        let mut norm2 = 0.0;
        for i in step..rows {
            norm2 += r[i * cols + step].norm2();
        }
        let norm = norm2.sqrt();
        if norm == 0.0 || !norm.is_finite() {
            continue;
        }
        let x0 = r[step * cols + step];
        let phase = if x0.abs() == 0.0 {
            C64::ONE
        } else {
            x0.scale(1.0 / x0.abs())
        };
        let alpha = phase.scale(-norm);
        let mut v = vec![C64::ZERO; len];
        for i in step..rows {
            v[i - step] = r[i * cols + step];
        }
        v[0] = v[0].sub(alpha);
        let v_norm2: f64 = v.iter().map(|c| c.norm2()).sum();
        if v_norm2 <= f64::MIN_POSITIVE || !v_norm2.is_finite() {
            continue;
        }
        let beta = 2.0 / v_norm2;
        for j in step..cols {
            let mut dot = C64::ZERO;
            for i in 0..len {
                dot = dot.add(v[i].conj().mul(r[(step + i) * cols + j]));
            }
            let factor = dot.scale(beta);
            for i in 0..len {
                r[(step + i) * cols + j] = r[(step + i) * cols + j].sub(v[i].mul(factor));
            }
        }
        for i in (step + 1)..rows {
            r[i * cols + step] = C64::ZERO;
        }
        for i in 0..rows {
            let mut dot = C64::ZERO;
            for j in 0..len {
                dot = dot.add(q[i * rows + (step + j)].mul(v[j]));
            }
            let scaled = dot.scale(beta);
            for j in 0..len {
                q[i * rows + (step + j)] = q[i * rows + (step + j)].sub(scaled.mul(v[j].conj()));
            }
        }
    }
    if q.iter().chain(r.iter()).any(|c| !c.is_finite()) {
        return Err(ValueError::NonFiniteResult);
    }
    Ok((q, r))
}

fn mat_mul_square(n: usize, a: &[C64], b: &[C64]) -> Result<Vec<C64>, ValueError> {
    let mut out = vec![C64::ZERO; n * n];
    for i in 0..n {
        for j in 0..n {
            let mut sum = C64::ZERO;
            for k in 0..n {
                sum = sum.add(a[i * n + k].mul(b[k * n + j]));
            }
            if !sum.is_finite() {
                return Err(ValueError::NonFiniteResult);
            }
            out[i * n + j] = sum;
        }
    }
    Ok(out)
}

fn hessenberg_core(n: usize, a: &[C64]) -> Vec<C64> {
    let mut h = a.to_vec();
    if n < 3 {
        return h;
    }
    for k in 0..(n - 2) {
        let len = n - k - 1;
        let mut x = vec![C64::ZERO; len];
        for i in 0..len {
            x[i] = h[(k + 1 + i) * n + k];
        }
        let norm = x.iter().map(|c| c.norm2()).sum::<f64>().sqrt();
        if norm == 0.0 || !norm.is_finite() {
            continue;
        }
        let x0 = x[0];
        let phase = if x0.abs() == 0.0 {
            C64::ONE
        } else {
            x0.scale(1.0 / x0.abs())
        };
        let alpha = phase.scale(-norm);
        let mut v = x;
        v[0] = v[0].sub(alpha);
        let v_norm2: f64 = v.iter().map(|c| c.norm2()).sum();
        if v_norm2 <= f64::MIN_POSITIVE || !v_norm2.is_finite() {
            continue;
        }
        let beta = 2.0 / v_norm2;
        for j in 0..n {
            let mut dot = C64::ZERO;
            for i in 0..len {
                dot = dot.add(v[i].conj().mul(h[(k + 1 + i) * n + j]));
            }
            let factor = dot.scale(beta);
            for i in 0..len {
                h[(k + 1 + i) * n + j] = h[(k + 1 + i) * n + j].sub(v[i].mul(factor));
            }
        }
        for i in 0..n {
            let mut dot = C64::ZERO;
            for j in 0..len {
                dot = dot.add(h[i * n + (k + 1 + j)].mul(v[j]));
            }
            let factor = dot.scale(beta);
            for j in 0..len {
                h[i * n + (k + 1 + j)] = h[i * n + (k + 1 + j)].sub(factor.mul(v[j].conj()));
            }
        }
        for i in (k + 2)..n {
            h[i * n + k] = C64::ZERO;
        }
    }
    h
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

fn general_eigenvalues_core(n: usize, a: &[C64]) -> Result<Vec<C64>, ValueError> {
    if n == 0 {
        return Ok(Vec::new());
    }
    if n == 1 {
        return Ok(vec![a[0]]);
    }
    let mut h = hessenberg_core(n, a);
    let mut eigenvalues = vec![C64::ZERO; n];
    let mut m = n;
    let max_per = 2000usize;
    let max_total = 4000usize * n;
    let mut total = 0usize;
    while m > 1 {
        let mut iter = 0usize;
        loop {
            let sub = h[(m - 1) * n + (m - 2)];
            let scale = h[(m - 2) * n + (m - 2)].abs() + h[(m - 1) * n + (m - 1)].abs();
            let tol = 1e-14 * scale.max(1.0);
            if sub.abs() <= tol {
                h[(m - 1) * n + (m - 2)] = C64::ZERO;
                break;
            }
            if iter >= max_per || total >= max_total {
                return Err(invalid_argument(
                    "matrix eigenvalue iteration did not converge",
                ));
            }
            let a2 = h[(m - 2) * n + (m - 2)];
            let b2 = h[(m - 2) * n + (m - 1)];
            let c2 = h[(m - 1) * n + (m - 2)];
            let d2 = h[(m - 1) * n + (m - 1)];
            let mu = wilkinson_shift(a2, b2, c2, d2);
            let mut block = vec![C64::ZERO; m * m];
            for i in 0..m {
                for j in 0..m {
                    block[i * m + j] = h[i * n + j];
                }
                block[i * m + i] = block[i * m + i].sub(mu);
            }
            let (q, r) = qr_core(m, m, &block)?;
            let mut next = mat_mul_square(m, &r, &q)?;
            for i in 0..m {
                next[i * m + i] = next[i * m + i].add(mu);
            }
            for i in 0..m {
                for j in 0..m {
                    h[i * n + j] = if i > j + 1 {
                        C64::ZERO
                    } else {
                        next[i * m + j]
                    };
                }
            }
            iter += 1;
            total += 1;
        }
        eigenvalues[m - 1] = h[(m - 1) * n + (m - 1)];
        m -= 1;
    }
    eigenvalues[0] = h[0];
    if eigenvalues.iter().any(|c| !c.is_finite()) {
        return Err(ValueError::NonFiniteResult);
    }
    Ok(eigenvalues)
}

fn is_hermitian(n: usize, a: &[C64]) -> bool {
    let scale = matrix_max_abs(a).max(1.0);
    let tol = 1e-11 * scale;
    for i in 0..n {
        if a[i * n + i].im.abs() > tol {
            return false;
        }
        for j in (i + 1)..n {
            if a[i * n + j].sub(a[j * n + i].conj()).abs() > tol {
                return false;
            }
        }
    }
    true
}

fn hermitian_eigen_core(n: usize, a: &[C64]) -> Result<(Vec<f64>, Vec<C64>), ValueError> {
    if n == 0 {
        return Ok((Vec::new(), Vec::new()));
    }
    let mut m = a.to_vec();
    for i in 0..n {
        m[i * n + i] = C64::new(m[i * n + i].re, 0.0);
        for j in (i + 1)..n {
            let avg = m[i * n + j].add(m[j * n + i].conj()).scale(0.5);
            m[i * n + j] = avg;
            m[j * n + i] = avg.conj();
        }
    }
    let mut v = vec![C64::ZERO; n * n];
    for i in 0..n {
        v[i * n + i] = C64::ONE;
    }
    let scale = matrix_max_abs(&m).max(1.0);
    let tol = 1e-14 * scale;
    let max_rotations = 200usize.saturating_mul(n).saturating_mul(n).max(32);
    for _ in 0..max_rotations {
        let mut p = 0usize;
        let mut q = 0usize;
        let mut max = 0.0_f64;
        for i in 0..n {
            for j in (i + 1)..n {
                let value = m[i * n + j].abs();
                if value > max {
                    max = value;
                    p = i;
                    q = j;
                }
            }
        }
        if max <= tol || !max.is_finite() {
            break;
        }
        let apq = m[p * n + q];
        let r = apq.abs();
        if r == 0.0 {
            break;
        }
        let phase = apq.scale(1.0 / r);
        let e_neg = phase.conj();
        let e_pos = phase;
        let app = m[p * n + p].re;
        let aqq = m[q * n + q].re;
        let tau = (aqq - app) / (2.0 * r);
        let t = if tau >= 0.0 {
            1.0 / (tau + (1.0 + tau * tau).sqrt())
        } else {
            -1.0 / (-tau + (1.0 + tau * tau).sqrt())
        };
        let c = 1.0 / (1.0 + t * t).sqrt();
        let s = t * c;

        let u_pp = C64::from_f64(c);
        let u_pq = C64::from_f64(s);
        let u_qp = e_neg.scale(-s);
        let u_qq = e_neg.scale(c);

        for i in 0..n {
            let x = m[i * n + p];
            let y = m[i * n + q];
            m[i * n + p] = x.mul(u_pp).add(y.mul(u_qp));
            m[i * n + q] = x.mul(u_pq).add(y.mul(u_qq));
        }
        // Left multiply by U^H.
        let uh_pq = e_pos.scale(-s);
        let uh_qq = e_pos.scale(c);
        for j in 0..n {
            let x = m[p * n + j];
            let y = m[q * n + j];
            m[p * n + j] = x.scale(c).add(y.mul(uh_pq));
            m[q * n + j] = x.scale(s).add(y.mul(uh_qq));
        }
        for i in 0..n {
            let x = v[i * n + p];
            let y = v[i * n + q];
            v[i * n + p] = x.mul(u_pp).add(y.mul(u_qp));
            v[i * n + q] = x.mul(u_pq).add(y.mul(u_qq));
        }
    }
    let mut values = Vec::with_capacity(n);
    for i in 0..n {
        values.push(m[i * n + i].re);
    }
    if v.iter().any(|c| !c.is_finite()) {
        return Err(ValueError::NonFiniteResult);
    }
    Ok((values, v))
}

fn sorted_hermitian_eigen(n: usize, a: &[C64]) -> Result<(Vec<f64>, Vec<C64>), ValueError> {
    let (vals, v) = hermitian_eigen_core(n, a)?;
    let mut order: Vec<usize> = (0..n).collect();
    order.sort_by(|&i, &j| vals[j].partial_cmp(&vals[i]).unwrap_or(Ordering::Equal));
    let mut sorted_vals = Vec::with_capacity(n);
    let mut sorted_v = vec![C64::ZERO; n * n];
    for (new_col, &old_col) in order.iter().enumerate() {
        sorted_vals.push(vals[old_col]);
        for row in 0..n {
            sorted_v[row * n + new_col] = v[row * n + old_col];
        }
    }
    Ok((sorted_vals, sorted_v))
}

type SvdParts = (Vec<f64>, Vec<C64>, Vec<C64>);

fn svd_core(rows: usize, cols: usize, a: &[C64]) -> Result<SvdParts, ValueError> {
    if rows < cols {
        return Err(invalid_argument(
            "number of rows less than number of columns",
        ));
    }
    if a.iter().any(|c| !c.is_finite()) {
        return Err(ValueError::NonFiniteResult);
    }
    if cols == 0 {
        return Ok((Vec::new(), Vec::new(), Vec::new()));
    }
    // Gram matrix A^H A.
    let mut gram = vec![C64::ZERO; cols * cols];
    for i in 0..cols {
        for j in 0..cols {
            let mut sum = C64::ZERO;
            for k in 0..rows {
                sum = sum.add(a[k * cols + i].conj().mul(a[k * cols + j]));
            }
            gram[i * cols + j] = sum;
        }
    }
    let (vals, v) = sorted_hermitian_eigen(cols, &gram)?;
    let mut s = Vec::with_capacity(cols);
    for &val in &vals {
        s.push(val.max(0.0).sqrt());
    }
    let s_max = s.first().copied().unwrap_or(0.0);
    let zero_tol = s_max * 1e-13;
    let mut u = vec![C64::ZERO; rows * cols];
    for j in 0..cols {
        if s[j] <= zero_tol || s[j] == 0.0 {
            continue;
        }
        for i in 0..rows {
            let mut sum = C64::ZERO;
            for k in 0..cols {
                sum = sum.add(a[i * cols + k].mul(v[k * cols + j]));
            }
            u[i * cols + j] = sum.scale(1.0 / s[j]);
        }
        for prev in 0..j {
            let mut dot = C64::ZERO;
            for i in 0..rows {
                dot = dot.add(u[i * cols + prev].conj().mul(u[i * cols + j]));
            }
            for i in 0..rows {
                u[i * cols + j] = u[i * cols + j].sub(dot.mul(u[i * cols + prev]));
            }
        }
        let norm = (0..rows)
            .map(|i| u[i * cols + j].norm2())
            .sum::<f64>()
            .sqrt();
        if norm > 0.0 {
            for i in 0..rows {
                u[i * cols + j] = u[i * cols + j].scale(1.0 / norm);
            }
        }
    }
    // Complete any zero-singular-value columns to an orthonormal basis.
    for j in 0..cols {
        let norm = (0..rows)
            .map(|i| u[i * cols + j].norm2())
            .sum::<f64>()
            .sqrt();
        if norm > 1e-8 {
            continue;
        }
        let mut filled = false;
        for basis in 0..rows {
            let mut candidate = vec![C64::ZERO; rows];
            candidate[basis] = C64::ONE;
            for other in 0..cols {
                if other == j {
                    continue;
                }
                let other_norm = (0..rows)
                    .map(|i| u[i * cols + other].norm2())
                    .sum::<f64>()
                    .sqrt();
                if other_norm <= 1e-8 {
                    continue;
                }
                let mut dot = C64::ZERO;
                for i in 0..rows {
                    dot = dot.add(u[i * cols + other].conj().mul(candidate[i]));
                }
                for i in 0..rows {
                    candidate[i] = candidate[i].sub(dot.mul(u[i * cols + other]));
                }
            }
            let candidate_norm = candidate.iter().map(|c| c.norm2()).sum::<f64>().sqrt();
            if candidate_norm > 1e-8 {
                for i in 0..rows {
                    u[i * cols + j] = candidate[i].scale(1.0 / candidate_norm);
                }
                filled = true;
                break;
            }
        }
        if !filled {
            return Err(invalid_argument(
                "unable to complete orthonormal singular vector basis",
            ));
        }
    }
    let mut vh = vec![C64::ZERO; cols * cols];
    for i in 0..cols {
        for j in 0..cols {
            vh[i * cols + j] = v[j * cols + i].conj();
        }
    }
    if s.iter().any(|x| !x.is_finite())
        || u.iter().any(|c| !c.is_finite())
        || vh.iter().any(|c| !c.is_finite())
    {
        return Err(ValueError::NonFiniteResult);
    }
    Ok((s, u, vh))
}

fn pseudoinverse_core(rows: usize, cols: usize, a: &[C64]) -> Result<Vec<C64>, ValueError> {
    if rows >= cols {
        let (s, u, vh) = svd_core(rows, cols, a)?;
        let max_s = s.first().copied().unwrap_or(0.0);
        let tol = max_s * 1e-12 * rows.max(cols).max(1) as f64;
        let mut out = vec![C64::ZERO; cols * rows];
        for k in 0..cols {
            if s[k] <= tol || s[k] == 0.0 {
                continue;
            }
            let inv_s = 1.0 / s[k];
            for i in 0..cols {
                let v_ik = vh[k * cols + i].conj();
                for j in 0..rows {
                    let u_jk = u[j * cols + k];
                    out[i * rows + j] = out[i * rows + j].add(v_ik.mul(u_jk.conj()).scale(inv_s));
                }
            }
        }
        if out.iter().any(|c| !c.is_finite()) {
            return Err(ValueError::NonFiniteResult);
        }
        return Ok(out);
    }
    // Wide matrix: decompose A^H (cols x rows, cols > rows) and build pinv.
    let mut ah = vec![C64::ZERO; cols * rows];
    for i in 0..rows {
        for j in 0..cols {
            ah[j * rows + i] = a[i * cols + j].conj();
        }
    }
    let (s, u2, v2h) = svd_core(cols, rows, &ah)?;
    let max_s = s.first().copied().unwrap_or(0.0);
    let tol = max_s * 1e-12 * rows.max(cols).max(1) as f64;
    // pinv(A) = U2 * S^+ * V2h, shape cols x rows.
    let mut out = vec![C64::ZERO; cols * rows];
    for k in 0..rows {
        if s[k] <= tol || s[k] == 0.0 {
            continue;
        }
        let inv_s = 1.0 / s[k];
        for i in 0..cols {
            let u2_ik = u2[i * rows + k];
            for j in 0..rows {
                out[i * rows + j] =
                    out[i * rows + j].add(u2_ik.mul(v2h[k * rows + j]).scale(inv_s));
            }
        }
    }
    if out.iter().any(|c| !c.is_finite()) {
        return Err(ValueError::NonFiniteResult);
    }
    Ok(out)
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

fn null_vector(n: usize, a: &[C64], lambda: C64) -> Result<Vec<C64>, ValueError> {
    let mut shifted = a.to_vec();
    for i in 0..n {
        shifted[i * n + i] = shifted[i * n + i].sub(lambda);
    }
    let (_s, _u, vh) = svd_core(n, n, &shifted)?;
    let mut v = vec![C64::ZERO; n];
    for i in 0..n {
        v[i] = vh[(n - 1) * n + i].conj();
    }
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

fn eigenvalues_with_vectors(
    n: usize,
    data: &[C64],
) -> Result<(Vec<C64>, Option<Vec<C64>>), ValueError> {
    if is_hermitian(n, data) {
        let (vals, v) = sorted_hermitian_eigen(n, data)?;
        let eigs = vals.into_iter().map(C64::from_f64).collect();
        Ok((eigs, Some(v)))
    } else {
        let mut eigs = general_eigenvalues_core(n, data)?;
        sort_eigenvalues_descending(&mut eigs);
        let scale = matrix_max_abs(data).max(1.0);
        for eig in &mut eigs {
            if eig.im.abs() <= 1e-12 * scale {
                eig.im = 0.0;
            }
        }
        Ok((eigs, None))
    }
}

fn eigenvector_for(n: usize, data: &[C64], lambda: C64) -> Result<Vec<C64>, ValueError> {
    null_vector(n, data, lambda)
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

/// Matrix rank (number of linearly independent rows/columns).
pub fn rank(value: &Value) -> Result<Value, ValueError> {
    let matrix = require_matrix(value)?;
    let extracted = extract_matrix(matrix)?;
    let (_rref, rank) = rref_core(extracted.rows, extracted.cols, &extracted.data);
    Number::real(rank as f64).map(Value::Number)
}

/// Reduced row echelon form of a matrix.
pub fn rref(value: &Value) -> Result<Value, ValueError> {
    let matrix = require_matrix(value)?;
    let extracted = extract_matrix(matrix)?;
    if !extracted.is_dimensionless() {
        return Err(ValueError::DimensionMismatch);
    }
    let (rref_data, _rank) = rref_core(extracted.rows, extracted.cols, &extracted.data);
    build_matrix(
        extracted.rows,
        extracted.cols,
        &rref_data,
        Dimension::DIMENSIONLESS,
        None,
    )
}

fn rref_core(rows: usize, cols: usize, data: &[C64]) -> (Vec<C64>, usize) {
    let mut m = data.to_vec();
    if rows == 0 || cols == 0 {
        return (m, 0);
    }
    let scale = matrix_max_abs(data);
    let tol = 1e-12 * scale.max(1.0) * rows.max(cols) as f64;
    let mut pivot_row = 0usize;
    for col in 0..cols {
        if pivot_row >= rows {
            break;
        }
        let mut best = pivot_row;
        let mut max = m[pivot_row * cols + col].abs();
        for row in (pivot_row + 1)..rows {
            let value = m[row * cols + col].abs();
            if value > max {
                max = value;
                best = row;
            }
        }
        if max <= tol || !max.is_finite() {
            continue;
        }
        if best != pivot_row {
            for j in 0..cols {
                m.swap(pivot_row * cols + j, best * cols + j);
            }
        }
        let piv = m[pivot_row * cols + col];
        for j in 0..cols {
            m[pivot_row * cols + j] = m[pivot_row * cols + j].div(piv);
        }
        for row in 0..rows {
            if row == pivot_row {
                continue;
            }
            let factor = m[row * cols + col];
            if factor.is_zero() {
                continue;
            }
            for j in 0..cols {
                m[row * cols + j] = m[row * cols + j].sub(factor.mul(m[pivot_row * cols + j]));
            }
        }
        pivot_row += 1;
    }
    let rank = pivot_row;
    for value in &mut m {
        if value.abs() <= tol * 1e-3 {
            *value = C64::ZERO;
        }
    }
    (m, rank)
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

fn numerical_norm(kind: MatrixNorm, n: usize, data: &[C64]) -> Result<f64, ValueError> {
    Ok(match kind {
        MatrixNorm::One => {
            let mut best = 0.0_f64;
            for col in 0..n {
                let mut sum = 0.0;
                for row in 0..n {
                    sum += data[row * n + col].abs();
                }
                best = best.max(sum);
            }
            best
        }
        MatrixNorm::Infinity => {
            let mut best = 0.0_f64;
            for row in 0..n {
                let mut sum = 0.0;
                for col in 0..n {
                    sum += data[row * n + col].abs();
                }
                best = best.max(sum);
            }
            best
        }
        MatrixNorm::Euclidean => data.iter().map(|c| c.norm2()).sum::<f64>().sqrt(),
        MatrixNorm::Two => {
            let (s, _u, _vh) = svd_core(n, n, data)?;
            s.first().copied().unwrap_or(0.0)
        }
    })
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
        let mut out = vec![C64::ZERO; a.cols * b_cols];
        for i in 0..a.cols {
            for j in 0..b_cols {
                let mut sum = C64::ZERO;
                for k in 0..a.rows {
                    sum = sum.add(pinv[i * a.rows + k].mul(b_data[k * b_cols + j]));
                }
                out[i * b_cols + j] = sum;
            }
        }
        out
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
    let (p, l, u) = lu_core(extracted.rows, extracted.cols, &extracted.data);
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
    let (q, r) = qr_core(extracted.rows, extracted.cols, &extracted.data)?;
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
    if extracted.data.iter().any(|c| !c.is_finite()) {
        return Err(ValueError::NonFiniteResult);
    }
    let scale = matrix_max_abs(&extracted.data).max(1.0);
    if !is_hermitian(n, &extracted.data) {
        return Err(invalid_argument(
            "matrix must be symmetric or Hermitian positive definite",
        ));
    }
    let mut l = vec![C64::ZERO; n * n];
    for i in 0..n {
        for j in 0..=i {
            let mut sum = extracted.data[i * n + j];
            for k in 0..j {
                sum = sum.sub(l[i * n + k].mul(l[j * n + k].conj()));
            }
            if i == j {
                if sum.im.abs() > 1e-10 * scale {
                    return Err(invalid_argument(
                        "matrix must be Hermitian positive definite",
                    ));
                }
                if sum.re <= 0.0 || !sum.re.is_finite() {
                    return Err(invalid_argument("non-positive definite matrix"));
                }
                l[i * n + i] = C64::from_f64(sum.re.sqrt());
            } else {
                if l[j * n + j].is_zero() {
                    return Err(invalid_argument("non-positive definite matrix"));
                }
                l[i * n + j] = sum.div(l[j * n + j]);
            }
        }
    }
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
    let (s, _u, _vh) = svd_core(extracted.rows, extracted.cols, &extracted.data)?;
    let values: Vec<C64> = s.into_iter().map(C64::from_f64).collect();
    build_vector(&values, extracted.dim, extracted.display)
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
    let (s, u, vh) = svd_core(extracted.rows, extracted.cols, &extracted.data)?;
    let s_vec: Vec<C64> = s.into_iter().map(C64::from_f64).collect();
    let s_value = build_vector(&s_vec, extracted.dim, extracted.display)?;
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
    let (eigs, _vectors) = eigenvalues_with_vectors(n, &extracted.data)?;
    build_vector(&eigs, extracted.dim, extracted.display)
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
    let left = match args.get(1) {
        None => false,
        Some(Value::String(kind)) => match kind.as_str() {
            "L" | "l" => true,
            "R" | "r" => false,
            _ => return Err(invalid_argument("invalid argument")),
        },
        Some(other) => {
            return Err(ValueError::TypeMismatch {
                expected: "a string",
                found: other.kind(),
            });
        }
    };
    let (eigs, herm_vectors) = eigenvalues_with_vectors(n, &extracted.data)?;
    let mut columns: Vec<Vec<C64>> = Vec::with_capacity(n);
    if left && !is_hermitian(n, &extracted.data) {
        let mut ah = vec![C64::ZERO; n * n];
        for i in 0..n {
            for j in 0..n {
                ah[i * n + j] = extracted.data[j * n + i].conj();
            }
        }
        for &lambda in &eigs {
            let target = lambda.conj();
            let v = eigenvector_for(n, &ah, target)?;
            columns.push(v);
        }
    } else if let Some(v) = herm_vectors {
        for col in 0..n {
            let mut column = vec![C64::ZERO; n];
            for row in 0..n {
                column[row] = v[row * n + col];
            }
            columns.push(column);
        }
    } else {
        for &lambda in &eigs {
            let v = eigenvector_for(n, &extracted.data, lambda)?;
            columns.push(v);
        }
    }
    let mut data = vec![C64::ZERO; n * n];
    for (col, column) in columns.iter().enumerate() {
        for (row, value) in column.iter().enumerate() {
            data[row * n + col] = *value;
        }
    }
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
    build_vector(&v, Dimension::DIMENSIONLESS, None)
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
    fn lu_qr_and_inverse_kernels_reconstruct() {
        let a = vec![c(1.0, 0.0), c(2.0, 0.0), c(3.0, 0.0), c(4.0, 0.0)];
        let (p, l, u) = lu_core(2, 2, &a);
        // Check P*A == L*U.
        let mut pa = [C64::ZERO; 4];
        let mut lu = [C64::ZERO; 4];
        for i in 0..2 {
            for j in 0..2 {
                let mut s1 = C64::ZERO;
                let mut s2 = C64::ZERO;
                for k in 0..2 {
                    s1 = s1.add(p[i * 2 + k].mul(a[k * 2 + j]));
                    s2 = s2.add(l[i * 2 + k].mul(u[k * 2 + j]));
                }
                pa[i * 2 + j] = s1;
                lu[i * 2 + j] = s2;
            }
        }
        for i in 0..4 {
            assert!(pa[i].sub(lu[i]).abs() < 1e-12);
        }

        let (q, r) = qr_core(2, 2, &a).unwrap();
        for i in 0..2 {
            for j in 0..2 {
                let mut s = C64::ZERO;
                for k in 0..2 {
                    s = s.add(q[i * 2 + k].mul(r[k * 2 + j]));
                }
                assert!(s.sub(a[i * 2 + j]).abs() < 1e-12);
            }
        }

        let inv = inverse_core(2, &a).unwrap();
        for i in 0..2 {
            for j in 0..2 {
                let mut s = C64::ZERO;
                for k in 0..2 {
                    s = s.add(a[i * 2 + k].mul(inv[k * 2 + j]));
                }
                let expected = if i == j { C64::ONE } else { C64::ZERO };
                assert!(s.sub(expected).abs() < 1e-12);
            }
        }
    }

    #[test]
    fn hermitian_jacobi_diagonalizes_matrix() {
        let a = vec![c(2.0, 0.0), c(1.0, -1.0), c(1.0, 1.0), c(2.0, 0.0)];
        let (vals, v) = sorted_hermitian_eigen(2, &a).unwrap();
        let root2 = 2.0_f64.sqrt();
        assert!((vals[0] - (2.0 + root2)).abs() < 1e-10);
        assert!((vals[1] - (2.0 - root2)).abs() < 1e-10);
        // V^H A V should be diagonal.
        for i in 0..2 {
            for j in 0..2 {
                let mut sum = C64::ZERO;
                for r in 0..2 {
                    for cidx in 0..2 {
                        sum = sum.add(
                            v[r * 2 + i]
                                .conj()
                                .mul(a[r * 2 + cidx])
                                .mul(v[cidx * 2 + j]),
                        );
                    }
                }
                let expected = if i == j { c(vals[i], 0.0) } else { C64::ZERO };
                assert!(sum.sub(expected).abs() < 1e-10);
            }
        }
    }

    #[test]
    fn general_qr_eigenvalues_simple_examples() {
        let rotation = vec![c(0.0, 0.0), c(-1.0, 0.0), c(1.0, 0.0), c(0.0, 0.0)];
        let mut vals = general_eigenvalues_core(2, &rotation).unwrap();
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
        let mut vals = general_eigenvalues_core(3, &triangular).unwrap();
        sort_eigenvalues_descending(&mut vals);
        assert!(vals[0].sub(c(5.0, 0.0)).abs() < 1e-8);
        assert!(vals[1].sub(c(3.0, 0.0)).abs() < 1e-8);
        assert!(vals[2].sub(c(-1.0, 0.0)).abs() < 1e-8);
    }

    #[test]
    fn svd_and_pseudoinverse_reconstruct() {
        let a = vec![c(1.0, 0.0), c(2.0, 0.0), c(3.0, 0.0), c(4.0, 0.0)];
        let (s, u, vh) = svd_core(2, 2, &a).unwrap();
        // Reconstruct U * diag(S) * VH.
        for i in 0..2 {
            for j in 0..2 {
                let mut sum = C64::ZERO;
                for k in 0..2 {
                    sum = sum.add(u[i * 2 + k].scale(s[k]).mul(vh[k * 2 + j]));
                }
                assert!(sum.sub(a[i * 2 + j]).abs() < 1e-10);
            }
        }
        let pinv = pseudoinverse_core(2, 2, &a).unwrap();
        for i in 0..2 {
            for j in 0..2 {
                let mut sum = C64::ZERO;
                for k in 0..2 {
                    sum = sum.add(a[i * 2 + k].mul(pinv[k * 2 + j]));
                }
                let expected = if i == j { C64::ONE } else { C64::ZERO };
                assert!(sum.sub(expected).abs() < 1e-10);
            }
        }
    }
}
