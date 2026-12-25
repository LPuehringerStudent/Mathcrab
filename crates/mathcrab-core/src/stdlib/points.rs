//! Coordinates in other systems, spaced points and small vectors.

use std::f64::consts::TAU;

use mathcrab_units::Dimension;

use crate::error::ValueError;
use crate::numeric::Number;
use crate::value::{Value, ValueKind};

use super::util::{
    nonnegative_integer, one_arg, real_integer, real_number, three_args, wrong_arity,
};

const MAX_POINTS: usize = crate::linalg::MAX_MATRIX_LEN;

#[inline(never)]
pub(crate) fn dispatch(name: &str, args: &[Value]) -> Option<Result<Value, ValueError>> {
    Some(match name {
        "vec" => vector_of(args),
        "logspace" => log_space(args),
        "logpts" => log_points(args),
        "pol2xy" => pol2xy(args),
        "xy2pol" => xy2pol(args),
        "cyl2xyz" => cyl2xyz(args),
        "xyz2cyl" => xyz2cyl(args),
        "sph2xyz" => sph2xyz(args),
        "xyz2sph" => xyz2sph(args),
        "siunitsof" => si_units_of(args),
        _ => return None,
    })
}

/// The arguments as a vector. One range or vector keeps its elements.
fn vector_of(args: &[Value]) -> Result<Value, ValueError> {
    match args {
        [Value::Range(range)] => {
            let items = (0..range.len()).map(|index| range.element(index));
            items.collect::<Result<_, _>>().and_then(Value::vector)
        }
        [Value::Vector(_)] => Ok(args[0].clone()),
        [other] => Err(ValueError::TypeMismatch {
            expected: "a range or a vector",
            found: other.kind(),
        }),
        [_, _] | [_, _, _] => Value::vector(args.to_vec()),
        _ => Err(wrong_arity("vec", "1 to 3", args.len())),
    }
}

/// A real number with a unit.
struct Measure {
    value: f64,
    dim: Dimension,
    display: Option<String>,
}

impl Measure {
    fn new(value: &Value) -> Result<Self, ValueError> {
        let (number, dim, display) = match value {
            Value::Quantity(quantity) if quantity.is_point() => {
                return Err(ValueError::InvalidTemperatureOperation);
            }
            Value::Quantity(quantity) => (quantity.value, quantity.dim, quantity.display.clone()),
            Value::Number(number) => (*number, Dimension::DIMENSIONLESS, None),
            other => {
                return Err(ValueError::TypeMismatch {
                    expected: "a real number",
                    found: other.kind(),
                });
            }
        };
        match number {
            Number::Real(value) => Ok(Self {
                value,
                dim,
                display,
            }),
            Number::Complex(_) => Err(ValueError::TypeMismatch {
                expected: "a real number",
                found: ValueKind::Number,
            }),
        }
    }

    fn with(&self, value: f64) -> Result<Value, ValueError> {
        Value::quantity(Number::real(value)?, self.dim, self.display.clone())
    }
}

/// `count` coordinates, given one by one or as a vector.
fn coordinates<'a>(
    name: &str,
    args: &'a [Value],
    count: usize,
    expected: &'static str,
) -> Result<&'a [Value], ValueError> {
    match args {
        [Value::Vector(items)] if items.len() == count => Ok(items),
        [Value::Vector(_)] => Err(ValueError::InvalidArgument(format!(
            "must be a {count} element vector"
        ))),
        items if items.len() == count => Ok(items),
        _ => Err(wrong_arity(name, expected, args.len())),
    }
}

fn pair<'a>(name: &str, args: &'a [Value]) -> Result<(&'a Value, &'a Value), ValueError> {
    let items = coordinates(name, args, 2, "1 or 2")?;
    Ok((&items[0], &items[1]))
}

fn triple<'a>(
    name: &str,
    args: &'a [Value],
) -> Result<(&'a Value, &'a Value, &'a Value), ValueError> {
    let items = coordinates(name, args, 3, "1 or 3")?;
    Ok((&items[0], &items[1], &items[2]))
}

/// Lengths of one kind, so they can be combined.
fn alike<const N: usize>(values: [&Value; N]) -> Result<[Measure; N], ValueError> {
    let mut measures = Vec::with_capacity(N);
    for value in values {
        measures.push(Measure::new(value)?);
    }
    if measures
        .iter()
        .any(|measure| measure.dim != measures[0].dim)
    {
        return Err(ValueError::DimensionMismatch);
    }
    measures
        .try_into()
        .map_err(|_| ValueError::DimensionMismatch)
}

fn angle(value: f64) -> Result<Value, ValueError> {
    Number::real(value).map(Value::Number)
}

fn pol2xy(args: &[Value]) -> Result<Value, ValueError> {
    let (r, theta) = pair("pol2xy", args)?;
    let (r, theta) = (Measure::new(r)?, real_number(theta)?);
    Value::vector(vec![
        r.with(r.value * theta.cos())?,
        r.with(r.value * theta.sin())?,
    ])
}

fn xy2pol(args: &[Value]) -> Result<Value, ValueError> {
    let (x, y) = pair("xy2pol", args)?;
    let [x, y] = alike([x, y])?;
    let theta = y.value.atan2(x.value);
    let theta = if theta < 0.0 { theta + TAU } else { theta };
    Value::vector(vec![x.with(x.value.hypot(y.value))?, angle(theta)?])
}

fn cyl2xyz(args: &[Value]) -> Result<Value, ValueError> {
    let (r, theta, z) = triple("cyl2xyz", args)?;
    let theta = real_number(theta)?;
    let [r, z] = alike([r, z])?;
    Value::vector(vec![
        r.with(r.value * theta.cos())?,
        r.with(r.value * theta.sin())?,
        z.with(z.value)?,
    ])
}

fn xyz2cyl(args: &[Value]) -> Result<Value, ValueError> {
    let (x, y, z) = triple("xyz2cyl", args)?;
    let [x, y, z] = alike([x, y, z])?;
    Value::vector(vec![
        x.with(x.value.hypot(y.value))?,
        angle(y.value.atan2(x.value))?,
        z.with(z.value)?,
    ])
}

/// `phi` is measured from the z axis.
fn sph2xyz(args: &[Value]) -> Result<Value, ValueError> {
    let (r, theta, phi) = triple("sph2xyz", args)?;
    let (theta, phi) = (real_number(theta)?, real_number(phi)?);
    let r = Measure::new(r)?;
    let flat = r.value * phi.sin();
    Value::vector(vec![
        r.with(flat * theta.cos())?,
        r.with(flat * theta.sin())?,
        r.with(r.value * phi.cos())?,
    ])
}

fn xyz2sph(args: &[Value]) -> Result<Value, ValueError> {
    let (x, y, z) = triple("xyz2sph", args)?;
    let [x, y, z] = alike([x, y, z])?;
    let flat = x.value.hypot(y.value);
    Value::vector(vec![
        x.with(flat.hypot(z.value))?,
        angle(y.value.atan2(x.value))?,
        angle(flat.atan2(z.value))?,
    ])
}

fn point_count(value: &Value) -> Result<usize, ValueError> {
    match usize::try_from(nonnegative_integer(value)?) {
        Ok(0) => Err(ValueError::InvalidArgument(
            "must be positive integer".into(),
        )),
        Ok(count) if count <= MAX_POINTS => Ok(count),
        _ => Err(ValueError::InvalidArgument("too many points".into())),
    }
}

fn log_space(args: &[Value]) -> Result<Value, ValueError> {
    let (min, max, count) = three_args("logspace", args)?;
    let [min, max] = alike([min, max])?;
    if min.value <= 0.0 || max.value <= 0.0 {
        return Err(ValueError::InvalidArgument("must be positive".into()));
    }
    let count = point_count(count)?;
    let (start, end) = (min.value.log10(), max.value.log10());
    let point = |index: usize| {
        // The ends are exact, whatever rounding does in between.
        if index == 0 {
            min.value
        } else if index + 1 == count {
            max.value
        } else {
            10_f64.powf(start + (end - start) * index as f64 / (count - 1) as f64)
        }
    };
    // `logspace` is declared `{a}->{a}->{}->{}`: the scale of the endpoints
    // is checked, but the returned grid is dimensionless (worksheets scale it
    // again explicitly, e.g. `logspace(fmin, fmax, n) * Hz`).
    let points = (0..count).map(|index| Number::real(point(index)).map(Value::Number));
    Value::vector(points.collect::<Result<_, _>>()?)
}

fn log_points(args: &[Value]) -> Result<Value, ValueError> {
    let (exponent, decades, per_decade) = three_args("logpts", args)?;
    let exponent = real_number(exponent)?;
    let (decades, per_decade) = (point_count(decades)?, point_count(per_decade)?);
    if decades.saturating_mul(per_decade) > MAX_POINTS {
        return Err(ValueError::InvalidArgument("too many points".into()));
    }
    let mut points = Vec::with_capacity(decades * per_decade);
    for decade in 0..decades {
        let start = 10_f64.powf(exponent + decade as f64);
        let step = start * 9.0 / per_decade as f64;
        for point in 0..per_decade {
            points.push(angle(start + point as f64 * step)?);
        }
    }
    Value::vector(points)
}

/// 1 when `i, j, k` is an even permutation of the three indices, -1 when it is
/// an odd one, and 0 when two of them are the same.
pub(crate) fn permutation_sign(args: &[Value], origin: i64) -> Result<Value, ValueError> {
    let (i, j, k) = three_args("ε", args)?;
    let index = |value: &Value| {
        let index = real_integer(value)?;
        if (origin..origin + 3).contains(&index) {
            Ok(index - origin)
        } else {
            Err(ValueError::InvalidArgument(format!(
                "must be between {origin} and {}",
                origin + 2
            )))
        }
    };
    let (i, j, k) = (index(i)?, index(j)?, index(k)?);
    angle(((j - i) * (k - i) * (k - j) / 2) as f64)
}

/// The unit of `value` in SI units, with the magnitude 1.
fn si_units_of(args: &[Value]) -> Result<Value, ValueError> {
    let mut value = one_arg("SIUnitsOf", args)?;
    loop {
        value = match value {
            Value::Vector(items) if !items.is_empty() => &items[0],
            Value::Matrix(matrix) if !matrix.data.is_empty() => &matrix.data[0],
            Value::Number(_) => return angle(1.0),
            Value::Quantity(quantity) => {
                return Value::quantity(Number::Real(1.0), quantity.dim, None);
            }
            Value::Range(range) => {
                return Value::quantity(Number::Real(1.0), range.dim, None);
            }
            other => {
                return Err(ValueError::TypeMismatch {
                    expected: "a number or quantity",
                    found: other.kind(),
                });
            }
        };
    }
}
