//! Signals: complex numbers of one unit, one channel in each column.

use crate::error::ValueError;
use crate::numeric::{Complex, Number};
use crate::stdlib::real_scalar;
use crate::stdlib::table::{Unit, elements, number_with_unit};
use crate::stdlib::util::real_integer;
use crate::value::Value;

use super::C64;

/// Largest array a function makes on its own account.
const MAX_ELEMENTS: usize = 8_000_000;

pub(super) fn invalid(message: impl Into<String>) -> ValueError {
    ValueError::InvalidArgument(message.into())
}

/// Samples in rows and columns, stored row by row.
#[derive(Debug, Clone)]
pub(super) struct Channels {
    pub(super) rows: usize,
    pub(super) cols: usize,
    pub(super) data: Vec<C64>,
    pub(super) unit: Unit,
}

impl Channels {
    pub(super) fn new(value: &Value) -> Result<Self, ValueError> {
        let (rows, cols, items) = elements(value)?;
        let mut data = Vec::with_capacity(items.len());
        let mut unit: Option<Unit> = None;
        for item in &items {
            let (number, found) = number_with_unit(item)?;
            if unit.as_ref().is_some_and(|unit| !unit.same_kind(&found)) {
                return Err(ValueError::DimensionMismatch);
            }
            unit.get_or_insert(found);
            data.push(match number {
                Number::Real(re) => C64::new(re, 0.0),
                Number::Complex(Complex { re, im }) => C64::new(re, im),
            });
        }
        Ok(Self {
            rows,
            cols,
            data,
            unit: unit.unwrap_or_else(Unit::plain),
        })
    }

    /// The samples of one channel only.
    pub(super) fn vector(value: &Value) -> Result<Self, ValueError> {
        let channels = Self::new(value)?;
        if channels.cols != 1 {
            return Err(ValueError::TypeMismatch {
                expected: "a vector",
                found: value.kind(),
            });
        }
        Ok(channels)
    }

    /// Real samples.
    pub(super) fn real(value: &Value) -> Result<Self, ValueError> {
        let channels = Self::new(value)?;
        channels.check_real(value)?;
        Ok(channels)
    }

    /// Real samples of one channel.
    pub(super) fn real_vector(value: &Value) -> Result<Self, ValueError> {
        let channels = Self::vector(value)?;
        channels.check_real(value)?;
        Ok(channels)
    }

    fn check_real(&self, value: &Value) -> Result<(), ValueError> {
        if self.is_real() {
            return Ok(());
        }
        Err(ValueError::TypeMismatch {
            expected: "real numbers",
            found: value.kind(),
        })
    }

    /// Numbers without a unit.
    pub(super) fn plain(self) -> Result<Self, ValueError> {
        if self.unit.is_plain() {
            Ok(self)
        } else {
            Err(ValueError::DimensionMismatch)
        }
    }

    pub(super) fn is_real(&self) -> bool {
        self.data.iter().all(|value| value.im == 0.0)
    }

    pub(super) fn column(&self, col: usize) -> Vec<C64> {
        (0..self.rows)
            .map(|row| self.data[row * self.cols + col])
            .collect()
    }

    pub(super) fn reals(&self) -> Vec<f64> {
        self.data.iter().map(|value| value.re).collect()
    }

    /// Each channel through `f`, with the unit of the samples.
    pub(super) fn each_channel(
        &self,
        f: impl Fn(&[C64]) -> Result<Vec<C64>, ValueError>,
    ) -> Result<Value, ValueError> {
        let columns = (0..self.cols)
            .map(|col| f(&self.column(col)))
            .collect::<Result<Vec<_>, _>>()?;
        from_columns(&columns, &self.unit)
    }
}

/// An array of numbers with a unit. One column is a vector.
pub(super) fn array(
    rows: usize,
    cols: usize,
    data: &[C64],
    unit: &Unit,
) -> Result<Value, ValueError> {
    let items = data
        .iter()
        // Adding zero turns -0.0 into +0.0.
        .map(|value| match (value.re + 0.0, value.im + 0.0) {
            (re, 0.0) => unit.of(re),
            (re, im) => unit.of_number(Number::complex(re, im)?),
        })
        .collect::<Result<Vec<_>, _>>()?;
    if cols == 1 {
        Value::vector(items)
    } else {
        Value::matrix(rows, cols, items)
    }
}

/// An array from its columns, all of the same length.
pub(super) fn from_columns(columns: &[Vec<C64>], unit: &Unit) -> Result<Value, ValueError> {
    let (rows, cols) = (columns[0].len(), columns.len());
    let data: Vec<C64> = (0..rows)
        .flat_map(|row| columns.iter().map(move |column| column[row]))
        .collect();
    array(rows, cols, &data, unit)
}

pub(super) fn real_vector(values: &[f64], unit: &Unit) -> Result<Value, ValueError> {
    let data: Vec<C64> = values.iter().map(|&value| C64::new(value, 0.0)).collect();
    array(data.len(), 1, &data, unit)
}

pub(super) fn complexes(values: &[f64]) -> Vec<C64> {
    values.iter().map(|&value| C64::new(value, 0.0)).collect()
}

/// A whole number between two bounds.
pub(super) fn whole(value: &Value, low: usize, high: usize) -> Result<usize, ValueError> {
    let number = real_integer(value)?;
    usize::try_from(number)
        .ok()
        .filter(|number| (low..=high).contains(number))
        .ok_or_else(|| {
            invalid(if high >= MAX_ELEMENTS {
                format!("must be a whole number of at least {low}")
            } else {
                format!("must be a whole number between {low} and {high}")
            })
        })
}

/// A number of elements.
pub(super) fn count(value: &Value, low: usize) -> Result<usize, ValueError> {
    whole(value, low, MAX_ELEMENTS)
}

/// A real number without a unit between two bounds.
pub(super) fn between(value: &Value, low: f64, high: f64) -> Result<f64, ValueError> {
    let number = real_scalar(value, "a real number")?;
    if (low..=high).contains(&number) {
        Ok(number)
    } else {
        Err(invalid(format!("must be between {low} and {high}")))
    }
}
