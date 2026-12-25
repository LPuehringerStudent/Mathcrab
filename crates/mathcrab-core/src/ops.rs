//! Checked arithmetic, comparison, and logical operations on [`Value`].

use mathcrab_units::Dimension;

use crate::ast::CompareOp;
use crate::error::ValueError;
use crate::numeric::Number;
use crate::value::{Matrix, QuantityValue, Value, ValueKind};

/// Largest magnitude accepted for a matrix exponent (exact `f64` integer range).
const MAX_MATRIX_EXPONENT: f64 = 9_007_199_254_740_992.0;

pub(crate) fn sentinel_single(value: &Value) -> Option<Value> {
    match value {
        Value::Error(_) | Value::Undefined => Some(value.clone()),
        _ => None,
    }
}

pub(crate) fn sentinel_pair(lhs: &Value, rhs: &Value) -> Option<Value> {
    if let Value::Error(_) = lhs {
        return Some(lhs.clone());
    }
    if let Value::Error(_) = rhs {
        return Some(rhs.clone());
    }
    if matches!(lhs, Value::Undefined) || matches!(rhs, Value::Undefined) {
        return Some(Value::Undefined);
    }
    None
}

fn is_numeric(value: &Value) -> bool {
    matches!(value, Value::Number(_) | Value::Quantity(_))
}

fn non_numeric_kind(lhs: &Value, rhs: &Value) -> ValueKind {
    if is_numeric(lhs) {
        rhs.kind()
    } else {
        lhs.kind()
    }
}

fn is_point(value: &Value) -> bool {
    matches!(value, Value::Quantity(q) if q.is_point())
}

fn type_mismatch(expected: &'static str, found: ValueKind) -> ValueError {
    ValueError::TypeMismatch { expected, found }
}

fn invalid_argument(message: impl Into<String>) -> ValueError {
    ValueError::InvalidArgument(message.into())
}

/// Verify that a matrix's public shape fields are consistent before indexing.
pub(crate) fn validate_matrix(matrix: &Matrix) -> Result<(), ValueError> {
    if matrix.rows == 0 || matrix.cols == 0 {
        return Err(invalid_argument("matrix dimensions must be non-zero"));
    }
    let expected = matrix
        .rows
        .checked_mul(matrix.cols)
        .ok_or_else(|| invalid_argument("matrix shape overflows element count"))?;
    if matrix.data.len() != expected {
        return Err(invalid_argument(
            "matrix data length does not match its shape",
        ));
    }
    Ok(())
}

/// Multiply two matrices using scalar dimension rules for each product/sum.
pub(crate) fn matrix_product(lhs: &Matrix, rhs: &Matrix) -> Result<Matrix, ValueError> {
    validate_matrix(lhs)?;
    validate_matrix(rhs)?;
    if lhs.cols != rhs.rows {
        return Err(invalid_argument(format!(
            "matrix dimensions {}x{} and {}x{} do not allow multiplication",
            lhs.rows, lhs.cols, rhs.rows, rhs.cols
        )));
    }
    let capacity = lhs
        .rows
        .checked_mul(rhs.cols)
        .ok_or_else(|| invalid_argument("matrix product shape overflows"))?;
    if let Some(data) = real_matrix_product(lhs, rhs) {
        return Matrix::new(lhs.rows, rhs.cols, data);
    }
    let mut data = Vec::with_capacity(capacity);
    for row in 0..lhs.rows {
        for col in 0..rhs.cols {
            let mut acc: Option<Value> = None;
            for inner in 0..lhs.cols {
                let left = &lhs.data[row * lhs.cols + inner];
                let right = &rhs.data[inner * rhs.cols + col];
                let product = left.checked_mul(right)?;
                acc = Some(match acc {
                    Some(previous) => previous.checked_add(&product)?,
                    None => product,
                });
            }
            let element =
                acc.ok_or_else(|| invalid_argument("matrix inner dimension must be non-zero"))?;
            data.push(element);
        }
    }
    Matrix::new(lhs.rows, rhs.cols, data)
}

/// Elements of a matrix whose entries are all plain real numbers.
fn real_elements(items: &[Value]) -> Option<Vec<f64>> {
    items
        .iter()
        .map(|item| match item {
            Value::Number(Number::Real(x)) => Some(*x),
            _ => None,
        })
        .collect()
}

/// Product of two conforming real matrices. Overflow anywhere returns `None`
/// so that the checked element-wise product reports it.
fn real_matrix_product(lhs: &Matrix, rhs: &Matrix) -> Option<Vec<Value>> {
    let left = real_elements(&lhs.data)?;
    let right = real_elements(&rhs.data)?;
    let mut data = Vec::with_capacity(lhs.rows * rhs.cols);
    let mut sums = vec![0.0; rhs.cols];
    for row in left.chunks_exact(lhs.cols) {
        sums.fill(0.0);
        for (factor, values) in row.iter().zip(right.chunks_exact(rhs.cols)) {
            for (sum, value) in sums.iter_mut().zip(values) {
                *sum += factor * value;
            }
        }
        // An infinite or undefined intermediate sum never becomes finite again.
        if sums.iter().any(|sum| !sum.is_finite()) {
            return None;
        }
        data.extend(
            sums.iter()
                .map(|&sum| Value::Number(Number::Real(sum + 0.0))),
        );
    }
    Some(data)
}

fn matrix_vector_product(matrix: &Matrix, vector: &[Value]) -> Result<Value, ValueError> {
    validate_matrix(matrix)?;
    if vector.len() != matrix.cols {
        return Err(invalid_argument(format!(
            "matrix has {} columns but vector has {} elements",
            matrix.cols,
            vector.len()
        )));
    }
    let mut data = Vec::with_capacity(matrix.rows);
    for row in 0..matrix.rows {
        let mut acc: Option<Value> = None;
        for col in 0..matrix.cols {
            let product = matrix.data[row * matrix.cols + col].checked_mul(&vector[col])?;
            acc = Some(match acc {
                Some(previous) => previous.checked_add(&product)?,
                None => product,
            });
        }
        data.push(acc.ok_or_else(|| invalid_argument("matrix row must be non-empty"))?);
    }
    Value::vector(data)
}

pub(crate) fn vector_dot(lhs: &[Value], rhs: &[Value]) -> Result<Value, ValueError> {
    if lhs.len() != rhs.len() {
        return Err(invalid_argument(format!(
            "dot product requires equal vector lengths, got {} and {}",
            lhs.len(),
            rhs.len()
        )));
    }
    let mut acc: Option<Value> = None;
    for (left, right) in lhs.iter().zip(rhs) {
        let conjugated = conjugate_value(right)?;
        let product = left.checked_mul(&conjugated)?;
        acc = Some(match acc {
            Some(previous) => previous.checked_add(&product)?,
            None => product,
        });
    }
    match acc {
        Some(value) => Ok(value),
        None => Ok(Value::Number(Number::Real(0.0))),
    }
}

fn vector_matrix_product(vector: &[Value], matrix: &Matrix) -> Result<Value, ValueError> {
    validate_matrix(matrix)?;
    if vector.len() != matrix.rows {
        return Err(invalid_argument(format!(
            "vector has {} elements but matrix has {} rows",
            vector.len(),
            matrix.rows
        )));
    }
    let mut data = Vec::with_capacity(matrix.cols);
    for col in 0..matrix.cols {
        let mut acc: Option<Value> = None;
        for row in 0..matrix.rows {
            let product = vector[row].checked_mul(&matrix.data[row * matrix.cols + col])?;
            acc = Some(match acc {
                Some(previous) => previous.checked_add(&product)?,
                None => product,
            });
        }
        data.push(acc.ok_or_else(|| invalid_argument("matrix column must be non-empty"))?);
    }
    Value::vector(data)
}

/// Transpose a validated matrix.
pub(crate) fn matrix_transpose(matrix: &Matrix) -> Result<Matrix, ValueError> {
    validate_matrix(matrix)?;
    let mut data = Vec::with_capacity(matrix.data.len());
    for col in 0..matrix.cols {
        for row in 0..matrix.rows {
            data.push(matrix.data[row * matrix.cols + col].clone());
        }
    }
    Matrix::new(matrix.cols, matrix.rows, data)
}

fn matrix_pow(matrix: &Matrix, exponent: &Value) -> Result<Value, ValueError> {
    validate_matrix(matrix)?;
    let power = match exponent {
        Value::Number(Number::Real(x)) => {
            if *x < 0.0 || x.fract() != 0.0 || *x > MAX_MATRIX_EXPONENT {
                return Err(type_mismatch(
                    "a non-negative integer exponent",
                    ValueKind::Number,
                ));
            }
            *x as u64
        }
        other => {
            return Err(type_mismatch(
                "a non-negative integer exponent",
                other.kind(),
            ));
        }
    };
    if matrix.rows != matrix.cols {
        return Err(type_mismatch(
            "a square matrix for matrix exponentiation",
            ValueKind::Matrix,
        ));
    }
    if power == 0 {
        let mut data = Vec::with_capacity(matrix.rows * matrix.cols);
        for row in 0..matrix.rows {
            for col in 0..matrix.cols {
                data.push(Value::Number(Number::Real(if row == col {
                    1.0
                } else {
                    0.0
                })));
            }
        }
        return Matrix::new(matrix.rows, matrix.cols, data).map(Value::Matrix);
    }
    let mut result: Option<Matrix> = None;
    let mut base = matrix.clone();
    let mut remaining = power;
    while remaining > 0 {
        if remaining & 1 == 1 {
            result = Some(match &result {
                Some(acc) => matrix_product(acc, &base)?,
                None => base.clone(),
            });
        }
        remaining >>= 1;
        if remaining > 0 {
            base = matrix_product(&base, &base)?;
        }
    }
    result
        .map(Value::Matrix)
        .ok_or_else(|| invalid_argument("matrix exponentiation produced no result"))
}

fn add_sub_vectors(lhs: &[Value], rhs: &[Value], subtract: bool) -> Result<Value, ValueError> {
    if lhs.len() != rhs.len() {
        return Err(invalid_argument(format!(
            "vector length {} does not match length {}",
            lhs.len(),
            rhs.len()
        )));
    }
    let mut data = Vec::with_capacity(lhs.len());
    for (left, right) in lhs.iter().zip(rhs) {
        data.push(if subtract {
            left.checked_sub(right)?
        } else {
            left.checked_add(right)?
        });
    }
    Value::vector(data)
}

fn vector_scalar_add_sub(
    items: &[Value],
    scalar: &Value,
    subtract: bool,
    scalar_lhs: bool,
) -> Result<Value, ValueError> {
    let mut data = Vec::with_capacity(items.len());
    for item in items {
        let value = if !subtract {
            item.checked_add(scalar)?
        } else if scalar_lhs {
            scalar.checked_sub(item)?
        } else {
            item.checked_sub(scalar)?
        };
        data.push(value);
    }
    Value::vector(data)
}

fn matrix_scalar_add_sub(
    matrix: &Matrix,
    scalar: &Value,
    subtract: bool,
    scalar_lhs: bool,
) -> Result<Value, ValueError> {
    validate_matrix(matrix)?;
    let mut data = Vec::with_capacity(matrix.data.len());
    for item in &matrix.data {
        let value = if !subtract {
            item.checked_add(scalar)?
        } else if scalar_lhs {
            scalar.checked_sub(item)?
        } else {
            item.checked_sub(scalar)?
        };
        data.push(value);
    }
    Value::matrix(matrix.rows, matrix.cols, data)
}

fn add_sub_matrices(lhs: &Matrix, rhs: &Matrix, subtract: bool) -> Result<Value, ValueError> {
    validate_matrix(lhs)?;
    validate_matrix(rhs)?;
    if lhs.rows != rhs.rows || lhs.cols != rhs.cols {
        return Err(invalid_argument(format!(
            "matrix shape {}x{} does not match {}x{}",
            lhs.rows, lhs.cols, rhs.rows, rhs.cols
        )));
    }
    let mut data = Vec::with_capacity(lhs.data.len());
    for (left, right) in lhs.data.iter().zip(&rhs.data) {
        data.push(if subtract {
            left.checked_sub(right)?
        } else {
            left.checked_add(right)?
        });
    }
    Value::matrix(lhs.rows, lhs.cols, data)
}

fn scale_vector(items: &[Value], scalar: &Value) -> Result<Value, ValueError> {
    let mut data = Vec::with_capacity(items.len());
    for item in items {
        data.push(item.checked_mul(scalar)?);
    }
    Value::vector(data)
}

fn scale_matrix(matrix: &Matrix, scalar: &Value) -> Result<Value, ValueError> {
    validate_matrix(matrix)?;
    let mut data = Vec::with_capacity(matrix.data.len());
    for item in &matrix.data {
        data.push(item.checked_mul(scalar)?);
    }
    Value::matrix(matrix.rows, matrix.cols, data)
}

fn divide_vector(items: &[Value], scalar: &Value) -> Result<Value, ValueError> {
    let mut data = Vec::with_capacity(items.len());
    for item in items {
        data.push(item.checked_div(scalar)?);
    }
    Value::vector(data)
}

fn divide_matrix(matrix: &Matrix, scalar: &Value) -> Result<Value, ValueError> {
    validate_matrix(matrix)?;
    let mut data = Vec::with_capacity(matrix.data.len());
    for item in &matrix.data {
        data.push(item.checked_div(scalar)?);
    }
    Value::matrix(matrix.rows, matrix.cols, data)
}

fn divide_scalar_vector(scalar: &Value, items: &[Value]) -> Result<Value, ValueError> {
    let mut data = Vec::with_capacity(items.len());
    for item in items {
        data.push(scalar.checked_div(item)?);
    }
    Value::vector(data)
}

fn divide_scalar_matrix(scalar: &Value, matrix: &Matrix) -> Result<Value, ValueError> {
    validate_matrix(matrix)?;
    let mut data = Vec::with_capacity(matrix.data.len());
    for item in &matrix.data {
        data.push(scalar.checked_div(item)?);
    }
    Value::matrix(matrix.rows, matrix.cols, data)
}

fn divide_vectors(lhs: &[Value], rhs: &[Value]) -> Result<Value, ValueError> {
    if lhs.len() != rhs.len() {
        return Err(invalid_argument(format!(
            "vector length {} does not match length {}",
            lhs.len(),
            rhs.len()
        )));
    }
    let mut data = Vec::with_capacity(lhs.len());
    for (left, right) in lhs.iter().zip(rhs) {
        data.push(left.checked_div(right)?);
    }
    Value::vector(data)
}

/// Complex conjugate of a scalar numeric value. `ValueError::DivisionByZero` is
/// not involved here; non-numeric entries report `TypeMismatch` with the
/// expected "number or quantity".
pub(crate) fn conjugate_value(value: &Value) -> Result<Value, ValueError> {
    match value {
        Value::Number(number) => Ok(Value::Number(number.conj())),
        Value::Quantity(q) => {
            if q.is_point() {
                return Ok(Value::Quantity(q.clone()));
            }
            Value::quantity(q.value.conj(), q.dim, q.display.clone())
        }
        other => Err(type_mismatch("a number or quantity", other.kind())),
    }
}

impl Value {
    /// Checked addition. Numbers promote to complex; quantities require equal
    /// dimensions and obey affine temperature point/delta rules; same-shape
    /// vectors and matrices add element-wise, and scalars broadcast over
    /// arrays as in Mathcad reference `addition_operator` help.
    pub fn checked_add(&self, rhs: &Value) -> Result<Value, ValueError> {
        if let Some(sentinel) = sentinel_pair(self, rhs) {
            return Ok(sentinel);
        }
        match (self, rhs) {
            (Value::Number(a), Value::Number(b)) => a.checked_add(*b).map(Value::Number),
            (Value::Quantity(a), Value::Quantity(b)) => add_sub_quantities(a, b, false),
            (Value::String(a), Value::String(b)) => {
                let mut joined = String::with_capacity(a.len() + b.len());
                joined.push_str(a);
                joined.push_str(b);
                Ok(Value::String(joined))
            }
            (Value::Vector(a), Value::Vector(b)) => add_sub_vectors(a, b, false),
            (Value::Matrix(a), Value::Matrix(b)) => add_sub_matrices(a, b, false),
            // A matrix of one column is a vector as well.
            (Value::Vector(a), Value::Matrix(b)) if b.cols == 1 => {
                add_sub_vectors(a, &b.data, false)
            }
            (Value::Matrix(a), Value::Vector(b)) if a.cols == 1 => {
                add_sub_vectors(&a.data, b, false)
            }
            (Value::Vector(items), scalar) if is_numeric(scalar) => {
                vector_scalar_add_sub(items, scalar, false, false)
            }
            (scalar, Value::Vector(items)) if is_numeric(scalar) => {
                vector_scalar_add_sub(items, scalar, false, true)
            }
            (Value::Matrix(matrix), scalar) if is_numeric(scalar) => {
                matrix_scalar_add_sub(matrix, scalar, false, false)
            }
            (scalar, Value::Matrix(matrix)) if is_numeric(scalar) => {
                matrix_scalar_add_sub(matrix, scalar, false, true)
            }
            (a, b) if is_numeric(a) && is_numeric(b) => Err(ValueError::DimensionMismatch),
            (a, b) => Err(type_mismatch(
                "a number or quantity",
                non_numeric_kind(a, b),
            )),
        }
    }

    /// Checked subtraction with the same dimension, temperature, and
    /// same-shape element-wise rules as [`Value::checked_add`].
    pub fn checked_sub(&self, rhs: &Value) -> Result<Value, ValueError> {
        if let Some(sentinel) = sentinel_pair(self, rhs) {
            return Ok(sentinel);
        }
        match (self, rhs) {
            (Value::Number(a), Value::Number(b)) => a.checked_sub(*b).map(Value::Number),
            (Value::Quantity(a), Value::Quantity(b)) => add_sub_quantities(a, b, true),
            (Value::Vector(a), Value::Vector(b)) => add_sub_vectors(a, b, true),
            (Value::Matrix(a), Value::Matrix(b)) => add_sub_matrices(a, b, true),
            // A matrix of one column is a vector as well.
            (Value::Vector(a), Value::Matrix(b)) if b.cols == 1 => {
                add_sub_vectors(a, &b.data, true)
            }
            (Value::Matrix(a), Value::Vector(b)) if a.cols == 1 => {
                add_sub_vectors(&a.data, b, true)
            }
            (Value::Vector(items), scalar) if is_numeric(scalar) => {
                vector_scalar_add_sub(items, scalar, true, false)
            }
            (scalar, Value::Vector(items)) if is_numeric(scalar) => {
                vector_scalar_add_sub(items, scalar, true, true)
            }
            (Value::Matrix(matrix), scalar) if is_numeric(scalar) => {
                matrix_scalar_add_sub(matrix, scalar, true, false)
            }
            (scalar, Value::Matrix(matrix)) if is_numeric(scalar) => {
                matrix_scalar_add_sub(matrix, scalar, true, true)
            }
            (a, b) if is_numeric(a) && is_numeric(b) => Err(ValueError::DimensionMismatch),
            (a, b) => Err(type_mismatch(
                "a number or quantity",
                non_numeric_kind(a, b),
            )),
        }
    }

    /// Checked multiplication: scalar products, scalar scaling of vectors and
    /// matrices, and standard matrix/vector linear algebra shapes.
    pub fn checked_mul(&self, rhs: &Value) -> Result<Value, ValueError> {
        if let Some(sentinel) = sentinel_pair(self, rhs) {
            return Ok(sentinel);
        }
        if is_point(self) || is_point(rhs) {
            return Err(ValueError::InvalidTemperatureOperation);
        }
        match (self, rhs) {
            (Value::Number(a), Value::Number(b)) => a.checked_mul(*b).map(Value::Number),
            (Value::Number(scalar), Value::Quantity(q)) => {
                let value = scalar.checked_mul(q.value)?;
                Ok(Value::linear_quantity(value, q.dim, q.display.clone()))
            }
            (Value::Quantity(q), Value::Number(scalar)) => {
                let value = q.value.checked_mul(*scalar)?;
                Ok(Value::linear_quantity(value, q.dim, q.display.clone()))
            }
            (Value::Quantity(a), Value::Quantity(b)) => {
                let dim = a
                    .dim
                    .checked_mul(b.dim)
                    .ok_or(ValueError::DimensionOverflow)?;
                let value = a.value.checked_mul(b.value)?;
                Ok(Value::linear_quantity(value, dim, None))
            }
            (Value::Vector(items), scalar) if is_numeric(scalar) => scale_vector(items, scalar),
            (scalar, Value::Vector(items)) if is_numeric(scalar) => scale_vector(items, scalar),
            (Value::Matrix(matrix), scalar) if is_numeric(scalar) => scale_matrix(matrix, scalar),
            (scalar, Value::Matrix(matrix)) if is_numeric(scalar) => scale_matrix(matrix, scalar),
            // Two columns of the same length can only mean the dot product.
            (Value::Matrix(a), Value::Matrix(b))
                if a.rows > 1 && is_column(a, b.rows) && b.cols == 1 =>
            {
                vector_dot(&a.data, &b.data)
            }
            (Value::Matrix(a), Value::Vector(b)) if b.len() > 1 && is_column(a, b.len()) => {
                vector_dot(&a.data, b)
            }
            (Value::Vector(a), Value::Matrix(b)) if a.len() > 1 && is_column(b, a.len()) => {
                vector_dot(a, &b.data)
            }
            (Value::Matrix(a), Value::Matrix(b)) => matrix_product(a, b).map(Value::Matrix),
            (Value::Matrix(a), Value::Vector(b)) => matrix_vector_product(a, b),
            (Value::Vector(a), Value::Matrix(b)) => vector_matrix_product(a, b),
            (Value::Vector(a), Value::Vector(b)) => vector_dot(a, b),
            (a, b) if is_numeric(a) && is_numeric(b) => Err(ValueError::DimensionMismatch),
            (a, b) => Err(type_mismatch(
                "a number or quantity",
                non_numeric_kind(a, b),
            )),
        }
    }

    /// Checked division with zero-divisor, dimension-overflow, and scalar
    /// array-scaling rules. Matrix-by-matrix division is rejected.
    pub fn checked_div(&self, rhs: &Value) -> Result<Value, ValueError> {
        if let Some(sentinel) = sentinel_pair(self, rhs) {
            return Ok(sentinel);
        }
        if is_point(self) || is_point(rhs) {
            return Err(ValueError::InvalidTemperatureOperation);
        }
        match (self, rhs) {
            (Value::Number(a), Value::Number(b)) => a.checked_div(*b).map(Value::Number),
            (Value::Number(a), Value::Quantity(b)) => {
                let value = a.checked_div(b.value)?;
                let dim = Dimension::DIMENSIONLESS
                    .checked_div(b.dim)
                    .ok_or(ValueError::DimensionOverflow)?;
                Ok(Value::linear_quantity(value, dim, None))
            }
            (Value::Quantity(a), Value::Number(b)) => {
                let value = a.value.checked_div(*b)?;
                Ok(Value::linear_quantity(value, a.dim, a.display.clone()))
            }
            (Value::Quantity(a), Value::Quantity(b)) => {
                let value = a.value.checked_div(b.value)?;
                let dim = a
                    .dim
                    .checked_div(b.dim)
                    .ok_or(ValueError::DimensionOverflow)?;
                Ok(Value::linear_quantity(value, dim, None))
            }
            (Value::Vector(items), scalar) if is_numeric(scalar) => divide_vector(items, scalar),
            (Value::Matrix(matrix), scalar) if is_numeric(scalar) => divide_matrix(matrix, scalar),
            (scalar, Value::Vector(items)) if is_numeric(scalar) => {
                divide_scalar_vector(scalar, items)
            }
            (scalar, Value::Matrix(matrix)) if is_numeric(scalar) => {
                divide_scalar_matrix(scalar, matrix)
            }
            (Value::Vector(a), Value::Vector(b)) => divide_vectors(a, b),
            (Value::Vector(a), Value::Matrix(b)) if b.cols == 1 => divide_vectors(a, &b.data),
            (Value::Matrix(a), Value::Vector(b)) if a.cols == 1 => divide_vectors(&a.data, b),
            (Value::Matrix(a), Value::Matrix(b)) if a.cols == 1 && b.cols == 1 => {
                validate_matrix(a)?;
                validate_matrix(b)?;
                if a.rows != b.rows {
                    return Err(invalid_argument(format!(
                        "matrix column length {} does not match length {}",
                        a.rows, b.rows
                    )));
                }
                let mut data = Vec::with_capacity(a.rows);
                for (left, right) in a.data.iter().zip(&b.data) {
                    data.push(left.checked_div(right)?);
                }
                Value::matrix(a.rows, 1, data)
            }
            (Value::Matrix(_), Value::Matrix(_)) => {
                Err(type_mismatch("a scalar divisor", ValueKind::Matrix))
            }
            (a, b) if is_numeric(a) && is_numeric(b) => Err(ValueError::DimensionMismatch),
            (a, b) => Err(type_mismatch(
                "a number or quantity",
                non_numeric_kind(a, b),
            )),
        }
    }

    /// Checked exponentiation. Dimensionless bases accept real and complex
    /// exponents; dimensioned bases accept real exponents (whole powers in
    /// `i8` range, and fractional powers on Mathcad's rational dimension
    /// grid); square matrices accept a non-negative integer exponent.
    pub fn checked_pow(&self, rhs: &Value) -> Result<Value, ValueError> {
        if let Some(sentinel) = sentinel_pair(self, rhs) {
            return Ok(sentinel);
        }
        if is_point(self) || is_point(rhs) {
            return Err(ValueError::InvalidTemperatureOperation);
        }
        match (self, rhs) {
            (Value::Number(a), Value::Number(b)) => a.checked_pow(*b).map(Value::Number),
            (Value::Quantity(q), Value::Number(exponent)) => {
                let Number::Real(exp) = *exponent else {
                    return Err(ValueError::NonScalarExponent);
                };
                if !exp.is_finite() {
                    return Err(ValueError::NonScalarExponent);
                }
                let dim = if exp.fract() == 0.0 {
                    if !(-128.0..=127.0).contains(&exp) {
                        return Err(ValueError::NonScalarExponent);
                    }
                    q.dim
                        .checked_powi(exp as i8)
                        .ok_or(ValueError::DimensionOverflow)?
                } else {
                    q.dim
                        .checked_powf(exp)
                        .ok_or(ValueError::DimensionOverflow)?
                };
                let value = q.value.checked_pow(Number::Real(exp))?;
                Ok(Value::linear_quantity(value, dim, None))
            }
            (Value::Matrix(matrix), exponent) => matrix_pow(matrix, exponent),
            (a, b) if is_numeric(a) && is_numeric(b) => Err(ValueError::NonScalarExponent),
            (a, b) => Err(type_mismatch(
                "a number or quantity",
                non_numeric_kind(a, b),
            )),
        }
    }

    /// Checked arithmetic negation, preserving quantity display for linear
    /// quantities and element-wise shape for vectors/matrices.
    pub fn checked_neg(&self) -> Result<Value, ValueError> {
        if let Some(sentinel) = sentinel_single(self) {
            return Ok(sentinel);
        }
        match self {
            Value::Number(n) => n.checked_neg().map(Value::Number),
            Value::Quantity(q) => {
                if q.is_point() {
                    return Err(ValueError::InvalidTemperatureOperation);
                }
                let value = q.value.checked_neg()?;
                Ok(Value::linear_quantity(value, q.dim, q.display.clone()))
            }
            Value::Vector(items) => {
                let mut data = Vec::with_capacity(items.len());
                for item in items {
                    data.push(item.checked_neg()?);
                }
                Value::vector(data)
            }
            Value::Matrix(matrix) => {
                validate_matrix(matrix)?;
                let mut data = Vec::with_capacity(matrix.data.len());
                for item in &matrix.data {
                    data.push(item.checked_neg()?);
                }
                Value::matrix(matrix.rows, matrix.cols, data)
            }
            other => Err(type_mismatch("a number or quantity", other.kind())),
        }
    }

    /// Complex conjugate, preserving quantities and mapping element-wise over
    /// vectors and matrices.
    pub fn checked_conjugate(&self) -> Result<Value, ValueError> {
        if let Some(sentinel) = sentinel_single(self) {
            return Ok(sentinel);
        }
        match self {
            Value::Number(number) => Ok(Value::Number(number.conj())),
            Value::Quantity(quantity) => {
                if quantity.is_point() {
                    return Ok(Value::Quantity(quantity.clone()));
                }
                Value::quantity(
                    quantity.value.conj(),
                    quantity.dim,
                    quantity.display.clone(),
                )
            }
            Value::Vector(items) => {
                let mut data = Vec::with_capacity(items.len());
                for item in items {
                    data.push(item.checked_conjugate()?);
                }
                Value::vector(data)
            }
            Value::Matrix(matrix) => {
                validate_matrix(matrix)?;
                let mut data = Vec::with_capacity(matrix.data.len());
                for item in &matrix.data {
                    data.push(item.checked_conjugate()?);
                }
                Value::matrix(matrix.rows, matrix.cols, data)
            }
            other => Err(type_mismatch("a number or quantity", other.kind())),
        }
    }

    /// Matrix transpose.
    pub fn checked_transpose(&self) -> Result<Value, ValueError> {
        if let Some(sentinel) = sentinel_single(self) {
            return Ok(sentinel);
        }
        match self {
            Value::Matrix(matrix) => matrix_transpose(matrix).map(Value::Matrix),
            other => Err(type_mismatch("a matrix", other.kind())),
        }
    }

    /// Matrix determinant (`|M|`).
    pub fn checked_determinant(&self) -> Result<Value, ValueError> {
        if let Some(sentinel) = sentinel_single(self) {
            return Ok(sentinel);
        }
        crate::linalg::determinant(self)
    }

    /// Matrix inverse (`M⁻¹`).
    pub fn checked_inverse(&self) -> Result<Value, ValueError> {
        if let Some(sentinel) = sentinel_single(self) {
            return Ok(sentinel);
        }
        crate::linalg::inverse(self)
    }

    /// Matrix inverse that refuses a matrix whose inverse rounding would
    /// spoil.
    pub fn checked_strict_inverse(&self) -> Result<Value, ValueError> {
        if let Some(sentinel) = sentinel_single(self) {
            return Ok(sentinel);
        }
        crate::linalg::strict_inverse(self)
    }

    /// Percent operator `x%` = `x / 100`.
    pub fn checked_percent(&self) -> Result<Value, ValueError> {
        if let Some(sentinel) = sentinel_single(self) {
            return Ok(sentinel);
        }
        let hundredth = Value::Number(Number::Real(0.01));
        self.checked_mul(&hundredth)
    }

    /// Factorial operator `n!`.
    ///
    /// Exact for dimensionless non-negative integer-valued reals up to the
    /// IEEE-754 overflow guard (`170!`); negative or non-integer values report
    /// a domain error and values above `170` report a non-finite result.
    pub fn checked_factorial(&self) -> Result<Value, ValueError> {
        if let Some(sentinel) = sentinel_single(self) {
            return Ok(sentinel);
        }
        match self {
            Value::Number(Number::Real(x)) => {
                let x = *x;
                if !x.is_finite() {
                    return Err(ValueError::NonFiniteResult);
                }
                if x < 0.0 {
                    return Err(invalid_argument("factorial domain error"));
                }
                if (x - (x + 0.1).floor()).abs() > 1e-10 {
                    return Err(invalid_argument("factorial domain error"));
                }
                if x > 170.0 {
                    return Err(ValueError::NonFiniteResult);
                }
                let n = (x + 1.5e-10).floor() as u32;
                let mut acc = 1.0_f64;
                for k in 2..=n {
                    acc *= f64::from(k);
                }
                Number::real(acc).map(Value::Number)
            }
            Value::Number(Number::Complex(_)) => {
                Err(type_mismatch("a real number", ValueKind::Number))
            }
            Value::Quantity(_) => Err(ValueError::DimensionMismatch),
            Value::Vector(items) => {
                let mut data = Vec::with_capacity(items.len());
                for item in items {
                    data.push(item.checked_factorial()?);
                }
                Value::vector(data)
            }
            Value::Matrix(matrix) => {
                validate_matrix(matrix)?;
                let mut data = Vec::with_capacity(matrix.data.len());
                for item in &matrix.data {
                    data.push(item.checked_factorial()?);
                }
                Value::matrix(matrix.rows, matrix.cols, data)
            }
            other => Err(type_mismatch("a number or quantity", other.kind())),
        }
    }
}

fn add_sub_quantities(
    a: &QuantityValue,
    b: &QuantityValue,
    subtract: bool,
) -> Result<Value, ValueError> {
    if a.dim != b.dim {
        return Err(ValueError::DimensionMismatch);
    }
    let a_point = a.is_point();
    let b_point = b.is_point();

    if !a_point && !b_point {
        let value = if subtract {
            a.value.checked_sub(b.value)?
        } else {
            a.value.checked_add(b.value)?
        };
        let display = a.display.clone().or_else(|| b.display.clone());
        return Ok(Value::linear_quantity(value, a.dim, display));
    }

    if a_point && b_point {
        if !subtract {
            return Err(ValueError::InvalidTemperatureOperation);
        }
        let value = a.value.checked_sub(b.value)?;
        return Value::quantity(value, a.dim, None);
    }

    if subtract {
        if a_point {
            let value = a.value.checked_sub(b.value)?;
            return Value::quantity(value, a.dim, a.display.clone());
        }
        return Err(ValueError::InvalidTemperatureOperation);
    }

    let (point, interval) = if a_point { (a, b) } else { (b, a) };
    let value = point.value.checked_add(interval.value)?;
    Value::quantity(value, point.dim, point.display.clone())
}

/// Checked logical negation; only booleans are accepted.
pub(crate) fn logical_not(value: &Value) -> Result<Value, ValueError> {
    if let Some(sentinel) = sentinel_single(value) {
        return Ok(sentinel);
    }
    match value {
        Value::Bool(flag) => Ok(Value::Bool(!flag)),
        other => Err(type_mismatch("a boolean", other.kind())),
    }
}

/// Mathcad's default comparison fuzz factor (`NumVal.default_fuzz`).
const COMPARISON_FUZZ: f64 = 5e-13;

fn fuzzy_equal_real(x: f64, y: f64) -> bool {
    if x == y {
        return true;
    }
    (x - y).abs() < COMPARISON_FUZZ * (x + y).abs()
}

fn fuzzy_equal_number(a: Number, b: Number) -> bool {
    if a.is_real() && b.is_real() {
        return fuzzy_equal_real(a.re(), b.re());
    }
    if a.re() == b.re() && a.im() == b.im() {
        return true;
    }
    (a.re() - b.re()).abs() + (a.im() - b.im()).abs()
        < COMPARISON_FUZZ * ((a.re() + b.re()).abs() + (a.im() + b.im()).abs())
}

fn fuzzy_lt(n1: f64, n2: f64) -> bool {
    n1 < n2 && n2 - n1 >= COMPARISON_FUZZ * (n1 + n2).abs()
}

fn fuzzy_gt(n1: f64, n2: f64) -> bool {
    n1 > n2 && n1 - n2 >= COMPARISON_FUZZ * (n1 + n2).abs()
}

fn fuzzy_le(n1: f64, n2: f64) -> bool {
    n1 <= n2 || (n1 - n2 < COMPARISON_FUZZ * (n1 + n2).abs())
}

fn fuzzy_ge(n1: f64, n2: f64) -> bool {
    n1 >= n2 || (n2 - n1 < COMPARISON_FUZZ * (n1 + n2).abs())
}

fn compare_numbers(op: CompareOp, a: Number, b: Number, exact: bool) -> Result<bool, ValueError> {
    let (n1, n2) = if a.im() == 0.0 && b.im() == 0.0 {
        (a.re(), b.re())
    } else if a.re() == 0.0 && b.re() == 0.0 {
        (a.im(), b.im())
    } else {
        return Err(type_mismatch("a real number", ValueKind::Number));
    };
    Ok(compare_reals(op, n1, n2, exact))
}

/// Evaluate a comparison operator on two real numbers.
pub(crate) fn compare_reals(op: CompareOp, a: f64, b: f64, exact: bool) -> bool {
    if exact {
        return match op {
            CompareOp::Eq => a == b,
            CompareOp::Ne => a != b,
            CompareOp::Lt => a < b,
            CompareOp::Le => a <= b,
            CompareOp::Gt => a > b,
            CompareOp::Ge => a >= b,
        };
    }
    match op {
        CompareOp::Eq => fuzzy_equal_real(a, b),
        CompareOp::Ne => !fuzzy_equal_real(a, b),
        CompareOp::Lt => fuzzy_lt(a, b),
        CompareOp::Le => fuzzy_le(a, b),
        CompareOp::Gt => fuzzy_gt(a, b),
        CompareOp::Ge => fuzzy_ge(a, b),
    }
}

/// Whether `matrix` is a single column of `rows` elements.
fn is_column(matrix: &Matrix, rows: usize) -> bool {
    matrix.cols == 1 && matrix.rows == rows
}

/// Evaluate a comparison operator on two values.
pub(crate) fn compare_values(
    op: CompareOp,
    lhs: &Value,
    rhs: &Value,
    exact: bool,
) -> Result<Value, ValueError> {
    let equal_numbers = |a: Number, b: Number| {
        if exact {
            a.re() == b.re() && a.im() == b.im()
        } else {
            fuzzy_equal_number(a, b)
        }
    };
    if let Some(sentinel) = sentinel_pair(lhs, rhs) {
        return Ok(sentinel);
    }
    match op {
        CompareOp::Eq | CompareOp::Ne => {
            let equal = match (lhs, rhs) {
                (Value::Number(a), Value::Number(b)) => equal_numbers(*a, *b),
                (Value::Quantity(a), Value::Quantity(b)) => {
                    if a.dim != b.dim {
                        return Err(ValueError::DimensionMismatch);
                    }
                    equal_numbers(a.value, b.value)
                }
                (Value::Bool(a), Value::Bool(b)) => a == b,
                (Value::String(a), Value::String(b)) => a == b,
                (a, b) if is_numeric(a) && is_numeric(b) => {
                    return Err(ValueError::DimensionMismatch);
                }
                (Value::Bool(_), b) => return Err(type_mismatch("a boolean", b.kind())),
                (Value::String(_), b) => return Err(type_mismatch("a string", b.kind())),
                (a, _) if !is_numeric(a) => return Err(type_mismatch("a scalar value", a.kind())),
                (_, b) => return Err(type_mismatch("a number or quantity", b.kind())),
            };
            Ok(Value::Bool(if op == CompareOp::Eq {
                equal
            } else {
                !equal
            }))
        }
        CompareOp::Lt | CompareOp::Le | CompareOp::Gt | CompareOp::Ge => {
            let result = match (lhs, rhs) {
                (Value::Number(a), Value::Number(b)) => compare_numbers(op, *a, *b, exact)?,
                (Value::Quantity(a), Value::Quantity(b)) => {
                    if a.dim != b.dim {
                        return Err(ValueError::DimensionMismatch);
                    }
                    if a.value.im() == 0.0 && b.value.im() == 0.0
                        || a.value.re() == 0.0 && b.value.re() == 0.0
                    {
                        compare_numbers(op, a.value, b.value, exact)?
                    } else {
                        return Err(type_mismatch("a real quantity", ValueKind::Quantity));
                    }
                }
                (Value::String(a), Value::String(b)) => match op {
                    CompareOp::Lt => a.encode_utf16().lt(b.encode_utf16()),
                    CompareOp::Le => a.encode_utf16().le(b.encode_utf16()),
                    CompareOp::Gt => a.encode_utf16().gt(b.encode_utf16()),
                    CompareOp::Ge => a.encode_utf16().ge(b.encode_utf16()),
                    CompareOp::Eq | CompareOp::Ne => false,
                },
                // Boolean results act as 0/1 when compared again, so
                // nested comparisons such as `(a <= b) < c` work.
                (Value::Bool(a), Value::Bool(b)) => {
                    let (a, b) = (f64::from(u8::from(*a)), f64::from(u8::from(*b)));
                    compare_reals(op, a, b, exact)
                }
                (Value::Bool(a), Value::Number(Number::Real(b))) => {
                    compare_reals(op, f64::from(u8::from(*a)), *b, exact)
                }
                (Value::Number(Number::Real(a)), Value::Bool(b)) => {
                    compare_reals(op, *a, f64::from(u8::from(*b)), exact)
                }
                (a, b) if is_numeric(a) && is_numeric(b) => {
                    return Err(ValueError::DimensionMismatch);
                }
                (a, b) => {
                    return Err(type_mismatch(
                        "a number or quantity",
                        non_numeric_kind(a, b),
                    ));
                }
            };
            Ok(Value::Bool(result))
        }
    }
}
