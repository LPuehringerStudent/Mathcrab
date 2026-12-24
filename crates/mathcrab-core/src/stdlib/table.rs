//! Real data in vectors and matrices, with one unit for all of it.

use mathcrab_units::Dimension;

use crate::error::ValueError;
use crate::numeric::Number;
use crate::value::Value;

fn invalid(message: &str) -> ValueError {
    ValueError::InvalidArgument(message.into())
}

/// Real numbers of one dimension in rows and columns, stored row by row.
#[derive(Debug, Clone)]
pub(crate) struct Table {
    pub(crate) rows: usize,
    pub(crate) cols: usize,
    pub(crate) data: Vec<f64>,
    unit: Unit,
}

/// The unit that a result gets back.
#[derive(Debug, Clone)]
pub(crate) struct Unit {
    dim: Dimension,
    display: Option<String>,
}

impl Unit {
    /// No unit.
    pub(crate) fn plain() -> Self {
        Self {
            dim: Dimension::DIMENSIONLESS,
            display: None,
        }
    }

    pub(crate) fn is_plain(&self) -> bool {
        self.dim.is_dimensionless()
    }

    pub(crate) fn same_kind(&self, other: &Self) -> bool {
        self.dim == other.dim
    }

    /// This unit divided `power` times by another one.
    pub(crate) fn over_power(&self, other: &Self, power: i32) -> Result<Self, ValueError> {
        if power == 0 || other.is_plain() {
            return Ok(self.clone());
        }
        let mut dim = self.dim;
        for _ in 0..power {
            dim = dim
                .checked_div(other.dim)
                .ok_or(ValueError::DimensionOverflow)?;
        }
        Ok(Self { dim, display: None })
    }

    /// This unit times another one.
    pub(crate) fn times(&self, other: &Self) -> Result<Self, ValueError> {
        if other.is_plain() {
            return Ok(self.clone());
        }
        let dim = self
            .dim
            .checked_mul(other.dim)
            .ok_or(ValueError::DimensionOverflow)?;
        Ok(Self { dim, display: None })
    }

    /// `value`, given in SI units, with this unit.
    pub(crate) fn of(&self, value: f64) -> Result<Value, ValueError> {
        self.of_number(Number::real(value)?)
    }

    /// `number`, given in SI units, with this unit.
    pub(crate) fn of_number(&self, number: Number) -> Result<Value, ValueError> {
        if self.dim.is_dimensionless() {
            Ok(Value::Number(number))
        } else {
            Value::quantity(number, self.dim, self.display.clone())
        }
    }
}

/// Magnitude in SI units and unit of a real number.
pub(crate) fn real_with_unit(value: &Value) -> Result<(f64, Unit), ValueError> {
    match number_with_unit(value)? {
        (Number::Real(x), unit) => Ok((x, unit)),
        (Number::Complex(_), _) => Err(ValueError::TypeMismatch {
            expected: "a real number",
            found: value.kind(),
        }),
    }
}

/// Magnitude in SI units and unit of a number.
pub(crate) fn number_with_unit(value: &Value) -> Result<(Number, Unit), ValueError> {
    match value {
        Value::Number(number) => Ok((*number, Unit::plain())),
        Value::Quantity(quantity) if quantity.is_point() => {
            Err(ValueError::InvalidTemperatureOperation)
        }
        Value::Quantity(quantity) => Ok((
            quantity.value,
            Unit {
                dim: quantity.dim,
                display: quantity.display.clone(),
            },
        )),
        Value::Undefined => Err(invalid(
            "the data contains NaN; filterNaN removes the rows that do",
        )),
        other => Err(ValueError::TypeMismatch {
            expected: "a real number",
            found: other.kind(),
        }),
    }
}

/// Elements of an array row by row, with the numbers of rows and columns.
pub(crate) fn elements(value: &Value) -> Result<(usize, usize, Vec<Value>), ValueError> {
    match value {
        Value::Vector(items) if !items.is_empty() => Ok((items.len(), 1, items.clone())),
        Value::Matrix(matrix) if !matrix.data.is_empty() => {
            Ok((matrix.rows, matrix.cols, matrix.data.clone()))
        }
        Value::Range(range) => {
            let items = (0..range.len()).map(|index| range.element(index));
            Ok((range.len(), 1, items.collect::<Result<_, _>>()?))
        }
        other => Err(ValueError::TypeMismatch {
            expected: "a vector or matrix",
            found: other.kind(),
        }),
    }
}

impl Table {
    /// The numbers of a vector or matrix.
    pub(crate) fn new(value: &Value) -> Result<Self, ValueError> {
        let (rows, cols, items) = elements(value)?;
        let mut data = Vec::with_capacity(items.len());
        let mut unit: Option<Unit> = None;
        for item in &items {
            let (x, found) = real_with_unit(item)?;
            if unit.as_ref().is_some_and(|unit| unit.dim != found.dim) {
                return Err(ValueError::DimensionMismatch);
            }
            unit.get_or_insert(found);
            data.push(x);
        }
        let unit = unit.ok_or_else(|| invalid("data set must not be empty"))?;
        Ok(Self {
            rows,
            cols,
            data,
            unit,
        })
    }

    /// The numbers of a vector.
    pub(crate) fn vector(value: &Value) -> Result<Self, ValueError> {
        let table = Self::new(value)?;
        if table.cols != 1 {
            return Err(ValueError::TypeMismatch {
                expected: "a real vector",
                found: value.kind(),
            });
        }
        Ok(table)
    }

    /// Vectors of the same length.
    pub(crate) fn pair(first: &Value, second: &Value) -> Result<(Self, Self), ValueError> {
        let (first, second) = (Self::vector(first)?, Self::vector(second)?);
        if first.rows != second.rows {
            return Err(invalid("array size mismatch"));
        }
        Ok((first, second))
    }

    /// `x` in SI units, which has to be of the same kind as the data.
    pub(crate) fn like(&self, x: &Value) -> Result<f64, ValueError> {
        let (x, unit) = real_with_unit(x)?;
        if unit.dim != self.unit.dim {
            return Err(ValueError::DimensionMismatch);
        }
        Ok(x)
    }

    /// `value` with the unit of the data.
    pub(crate) fn value(&self, value: f64) -> Result<Value, ValueError> {
        self.unit.of(value)
    }

    /// A vector with the unit of the data.
    pub(crate) fn values(&self, values: &[f64]) -> Result<Value, ValueError> {
        Value::vector(
            values
                .iter()
                .map(|&value| self.value(value))
                .collect::<Result<_, _>>()?,
        )
    }

    pub(crate) fn unit(&self) -> &Unit {
        &self.unit
    }

    pub(crate) fn at(&self, row: usize, col: usize) -> f64 {
        self.data[row * self.cols + col]
    }
}

/// A plain number.
pub(crate) fn number(value: f64) -> Result<Value, ValueError> {
    Number::real(value).map(Value::Number)
}
