//! Checked arithmetic, comparison, and logical operations on [`Value`].

use mathcrab_units::Dimension;

use crate::ast::CompareOp;
use crate::error::ValueError;
use crate::numeric::Number;
use crate::value::{QuantityValue, Value, ValueKind};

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

impl Value {
    /// Checked addition. Numbers promote to complex; quantities require equal
    /// dimensions and obey affine temperature point/delta rules.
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
            (a, b) if is_numeric(a) && is_numeric(b) => Err(ValueError::DimensionMismatch),
            (a, b) => Err(type_mismatch(
                "a number or quantity",
                non_numeric_kind(a, b),
            )),
        }
    }

    /// Checked subtraction with the same dimension and temperature rules as
    /// [`Value::checked_add`].
    pub fn checked_sub(&self, rhs: &Value) -> Result<Value, ValueError> {
        if let Some(sentinel) = sentinel_pair(self, rhs) {
            return Ok(sentinel);
        }
        match (self, rhs) {
            (Value::Number(a), Value::Number(b)) => a.checked_sub(*b).map(Value::Number),
            (Value::Quantity(a), Value::Quantity(b)) => add_sub_quantities(a, b, true),
            (a, b) if is_numeric(a) && is_numeric(b) => Err(ValueError::DimensionMismatch),
            (a, b) => Err(type_mismatch(
                "a number or quantity",
                non_numeric_kind(a, b),
            )),
        }
    }

    /// Checked multiplication, including scalar scaling of quantities and
    /// complex quantities.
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
                Value::quantity(value, q.dim, q.display.clone())
            }
            (Value::Quantity(q), Value::Number(scalar)) => {
                let value = q.value.checked_mul(*scalar)?;
                Value::quantity(value, q.dim, q.display.clone())
            }
            (Value::Quantity(a), Value::Quantity(b)) => {
                let dim = a
                    .dim
                    .checked_mul(b.dim)
                    .ok_or(ValueError::DimensionOverflow)?;
                let value = a.value.checked_mul(b.value)?;
                Value::quantity(value, dim, None)
            }
            (a, b) if is_numeric(a) && is_numeric(b) => Err(ValueError::DimensionMismatch),
            (a, b) => Err(type_mismatch(
                "a number or quantity",
                non_numeric_kind(a, b),
            )),
        }
    }

    /// Checked division with zero-divisor and dimension-overflow detection.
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
                Value::quantity(value, dim, None)
            }
            (Value::Quantity(a), Value::Number(b)) => {
                let value = a.value.checked_div(*b)?;
                Value::quantity(value, a.dim, a.display.clone())
            }
            (Value::Quantity(a), Value::Quantity(b)) => {
                let value = a.value.checked_div(b.value)?;
                let dim = a
                    .dim
                    .checked_div(b.dim)
                    .ok_or(ValueError::DimensionOverflow)?;
                Value::quantity(value, dim, None)
            }
            (a, b) if is_numeric(a) && is_numeric(b) => Err(ValueError::DimensionMismatch),
            (a, b) => Err(type_mismatch(
                "a number or quantity",
                non_numeric_kind(a, b),
            )),
        }
    }

    /// Checked exponentiation. Dimensionless bases accept real and complex
    /// exponents; dimensioned bases require an `i8` integer real exponent.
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
                if exp.fract() != 0.0 || !(-128.0..=127.0).contains(&exp) {
                    return Err(ValueError::NonScalarExponent);
                }
                let n = exp as i8;
                let dim = q.dim.checked_powi(n).ok_or(ValueError::DimensionOverflow)?;
                let value = q.value.checked_pow(Number::Real(exp))?;
                Value::quantity(value, dim, None)
            }
            (a, b) if is_numeric(a) && is_numeric(b) => Err(ValueError::NonScalarExponent),
            (a, b) => Err(type_mismatch(
                "a number or quantity",
                non_numeric_kind(a, b),
            )),
        }
    }

    /// Checked arithmetic negation, preserving quantity display for linear
    /// quantities.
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
                Value::quantity(value, q.dim, q.display.clone())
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
        return Value::quantity(value, a.dim, display);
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

/// Evaluate a comparison operator on two values.
pub(crate) fn compare_values(op: CompareOp, lhs: &Value, rhs: &Value) -> Result<Value, ValueError> {
    if let Some(sentinel) = sentinel_pair(lhs, rhs) {
        return Ok(sentinel);
    }
    match op {
        CompareOp::Eq | CompareOp::Ne => {
            let equal = match (lhs, rhs) {
                (Value::Number(a), Value::Number(b)) => a == b,
                (Value::Quantity(a), Value::Quantity(b)) => {
                    if a.dim != b.dim {
                        return Err(ValueError::DimensionMismatch);
                    }
                    a.value == b.value
                }
                (Value::Bool(a), Value::Bool(b)) => a == b,
                (Value::String(a), Value::String(b)) => a == b,
                (a, b) if is_numeric(a) && is_numeric(b) => {
                    return Err(ValueError::DimensionMismatch);
                }
                (Value::Bool(_), b) => return Err(type_mismatch("a boolean", b.kind())),
                (Value::String(_), b) => return Err(type_mismatch("a string", b.kind())),
                (a, b) if !is_numeric(a) => return Err(type_mismatch("a scalar value", b.kind())),
                (_, b) => return Err(type_mismatch("a number or quantity", b.kind())),
            };
            Ok(Value::Bool(if op == CompareOp::Eq {
                equal
            } else {
                !equal
            }))
        }
        CompareOp::Lt | CompareOp::Le | CompareOp::Gt | CompareOp::Ge => {
            let (a, b) = match (lhs, rhs) {
                (Value::Number(a), Value::Number(b)) => {
                    let (Number::Real(x), Number::Real(y)) = (a, b) else {
                        return Err(type_mismatch("a real number", ValueKind::Number));
                    };
                    (*x, *y)
                }
                (Value::Quantity(a), Value::Quantity(b)) => {
                    if a.dim != b.dim {
                        return Err(ValueError::DimensionMismatch);
                    }
                    let (Number::Real(x), Number::Real(y)) = (&a.value, &b.value) else {
                        return Err(type_mismatch("a real quantity", ValueKind::Quantity));
                    };
                    (*x, *y)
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
            let result = match op {
                CompareOp::Lt => a < b,
                CompareOp::Le => a <= b,
                CompareOp::Gt => a > b,
                CompareOp::Ge => a >= b,
                CompareOp::Eq | CompareOp::Ne => false,
            };
            Ok(Value::Bool(result))
        }
    }
}
