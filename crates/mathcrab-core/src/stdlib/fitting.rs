//! Interpolation, regression, curve fitting, and data smoothing.

use mathcrab_units::Dimension;

use crate::error::ValueError;
use crate::numeric::Number;
use crate::value::{Value, ValueKind};

use super::util::{real_integer, wrong_arity};
use super::{collect_complex_elements, collect_real_elements, real_scalar, real_vector_value};

/// Callback used by `genfit`/`linfit` to invoke a user function value.
pub(crate) type FunctionCall<'a> = &'a dyn Fn(&Value, Vec<Value>) -> Result<Value, ValueError>;

#[inline(never)]
pub(crate) fn dispatch(
    _original: &str,
    name: &str,
    args: &[Value],
) -> Option<Result<Value, ValueError>> {
    Some(match name {
        "linterp" => builtin_linterp(args),
        "cspline" => builtin_spline(args, SplineKind::Cubic, "cspline"),
        "lspline" => builtin_spline(args, SplineKind::Linear, "lspline"),
        "pspline" => builtin_spline(args, SplineKind::Parabolic, "pspline"),
        "bspline" => builtin_bspline(args),
        "interp" => builtin_interp(args),
        "line" => builtin_line_scalar(args, "line", LinePart::Both),
        "slope" => builtin_line_scalar(args, "slope", LinePart::Slope),
        "intercept" => builtin_line_scalar(args, "intercept", LinePart::Intercept),
        "regress" => builtin_regress(args),
        "medfit" => builtin_medfit(args),
        "expfit" => builtin_curve_fit(args, CurveModel::Exp),
        "logfit" => builtin_curve_fit(args, CurveModel::Log),
        "pwrfit" => builtin_curve_fit(args, CurveModel::Power),
        "lgsfit" => builtin_curve_fit(args, CurveModel::Logistic),
        "sinfit" => builtin_curve_fit(args, CurveModel::Sine),
        "lnfit" => builtin_lnfit(args),
        "ksmooth" => builtin_ksmooth(args),
        "medsmooth" => builtin_medsmooth(args),
        "supsmooth" => builtin_supsmooth(args),
        "loess" => builtin_loess(args),
        _ => return None,
    })
}

fn real_vector(value: &Value, label: &'static str) -> Result<Vec<f64>, ValueError> {
    collect_real_elements(value, false, label)
}

fn same_length(vx: &[f64], vy: &[f64]) -> Result<(), ValueError> {
    if vx.len() != vy.len() {
        return Err(ValueError::InvalidArgument(
            "unequal vector dimensions".into(),
        ));
    }
    Ok(())
}

/// A vector of real values with one shared physical dimension and display unit.
#[derive(Clone)]
struct RealSeries {
    values: Vec<f64>,
    dim: Dimension,
    display: Option<String>,
}

impl RealSeries {
    fn new(expected: &'static str, allow_matrix: bool) -> Self {
        let _ = (expected, allow_matrix);
        Self {
            values: Vec::new(),
            dim: Dimension::DIMENSIONLESS,
            display: None,
        }
    }

    fn push(&mut self, value: &Value, expected: &'static str) -> Result<(), ValueError> {
        let (number, dim, display) = match value {
            Value::Number(Number::Real(x)) => (*x, Dimension::DIMENSIONLESS, None),
            Value::Bool(flag) => (f64::from(u8::from(*flag)), Dimension::DIMENSIONLESS, None),
            Value::Number(Number::Complex(_)) => {
                return Err(ValueError::TypeMismatch {
                    expected: "a real number",
                    found: ValueKind::Number,
                });
            }
            Value::Quantity(quantity) => {
                if quantity.is_point() {
                    return Err(ValueError::InvalidTemperatureOperation);
                }
                let Number::Real(x) = quantity.value else {
                    return Err(ValueError::TypeMismatch {
                        expected: "a real quantity",
                        found: ValueKind::Quantity,
                    });
                };
                (x, quantity.dim, quantity.display.clone())
            }
            other => {
                return Err(ValueError::TypeMismatch {
                    expected,
                    found: other.kind(),
                });
            }
        };
        if self.values.is_empty() {
            self.dim = dim;
            self.display = display;
        } else if self.dim != dim {
            return Err(ValueError::DimensionMismatch);
        } else if self.display.is_none() {
            self.display = display;
        }
        self.values.push(number);
        Ok(())
    }

    fn output(&self, value: f64) -> Result<Value, ValueError> {
        Value::quantity(Number::real(value)?, self.dim, self.display.clone())
    }
}

fn collect_real_series(
    value: &Value,
    expected: &'static str,
    allow_matrix: bool,
) -> Result<RealSeries, ValueError> {
    let mut series = RealSeries::new(expected, allow_matrix);
    match value {
        Value::Vector(items) => {
            for item in items {
                series.push(item, expected)?;
            }
        }
        Value::Matrix(matrix) => {
            if !allow_matrix && matrix.rows != 1 && matrix.cols != 1 {
                return Err(ValueError::TypeMismatch {
                    expected: "a vector",
                    found: ValueKind::Matrix,
                });
            }
            for item in &matrix.data {
                series.push(item, expected)?;
            }
        }
        Value::Range(range) => {
            for index in 0..range.len() {
                series.push(&range.element(index)?, expected)?;
            }
        }
        item => series.push(item, expected)?,
    }
    Ok(series)
}

fn series_x_argument(value: &Value, x: &RealSeries) -> Result<f64, ValueError> {
    let mut single = RealSeries::new("a real number", false);
    match value {
        Value::Number(Number::Real(number)) => {
            if !x.dim.is_dimensionless() && *number != 0.0 {
                return Err(ValueError::DimensionMismatch);
            }
            Ok(*number)
        }
        Value::Bool(flag) => Ok(f64::from(u8::from(*flag))),
        Value::Quantity(quantity) => {
            if quantity.dim != x.dim {
                return Err(ValueError::DimensionMismatch);
            }
            if quantity.is_point() {
                return Err(ValueError::InvalidTemperatureOperation);
            }
            let Number::Real(number) = quantity.value else {
                return Err(ValueError::TypeMismatch {
                    expected: "a real quantity",
                    found: ValueKind::Quantity,
                });
            };
            Ok(number)
        }
        other => {
            single.push(other, "a real number")?;
            Ok(single.values[0])
        }
    }
}

fn map_real_x_units<F>(
    x_arg: &Value,
    x_series: &RealSeries,
    y_series: &RealSeries,
    op: F,
) -> Result<Value, ValueError>
where
    F: Fn(f64) -> Result<f64, ValueError>,
{
    match x_arg {
        Value::Vector(items) => {
            let mut data = Vec::with_capacity(items.len());
            for item in items {
                let xv = series_x_argument(item, x_series)?;
                data.push(y_series.output(op(xv)?)?);
            }
            Value::vector(data)
        }
        Value::Matrix(matrix) => {
            let mut data = Vec::with_capacity(matrix.data.len());
            for item in &matrix.data {
                let xv = series_x_argument(item, x_series)?;
                data.push(y_series.output(op(xv)?)?);
            }
            Value::matrix(matrix.rows, matrix.cols, data)
        }
        Value::Range(range) => {
            let mut data = Vec::with_capacity(range.len());
            for index in 0..range.len() {
                let xv = series_x_argument(&range.element(index)?, x_series)?;
                data.push(y_series.output(op(xv)?)?);
            }
            Value::vector(data)
        }
        _ => {
            let xv = series_x_argument(x_arg, x_series)?;
            y_series.output(op(xv)?)
        }
    }
}

// ---------------------------------------------------------------------------
// Linear interpolation
// ---------------------------------------------------------------------------

fn builtin_linterp(args: &[Value]) -> Result<Value, ValueError> {
    let (vx_arg, vy_arg, x_arg) = match args {
        [vx, vy, x] => (vx, vy, x),
        _ => return Err(wrong_arity("linterp", "3", args.len())),
    };
    let vx_series = collect_real_series(vx_arg, "a real vector", false)?;
    let vx = vx_series.values.clone();
    let has_quantity = matches!(vy_arg, Value::Vector(items) if items.iter().any(|v| matches!(v, Value::Quantity(_))))
        || matches!(vy_arg, Value::Matrix(m) if m.data.iter().any(|v| matches!(v, Value::Quantity(_))))
        || matches!(vy_arg, Value::Quantity(_));
    let (vy, y_series) = if has_quantity {
        let series = collect_real_series(vy_arg, "a real vector", false)?;
        let values = series.values.iter().map(|x| (*x, 0.0)).collect();
        (values, Some(series))
    } else {
        (
            collect_complex_elements(vy_arg, false, "a real or complex vector")?,
            None,
        )
    };
    if vx.len() != vy.len() {
        return Err(ValueError::InvalidArgument(
            "unequal vector dimensions".into(),
        ));
    }
    if vx.is_empty() {
        return Err(ValueError::InvalidArgument(
            "vector must not be empty".into(),
        ));
    }
    if vx.windows(2).any(|pair| pair[0] >= pair[1]) {
        return Err(ValueError::InvalidArgument("must be increasing".into()));
    }
    if let Some(y_series) = y_series {
        return map_real_x_units(x_arg, &vx_series, &y_series, |xv| {
            interpolate_linear(&vx, &vy, xv).map(|pair| pair.0)
        });
    }
    map_complex_x_units(x_arg, &vx_series, |xv| interpolate_linear(&vx, &vy, xv))
}

fn map_complex_x_units<F>(x_arg: &Value, x_series: &RealSeries, op: F) -> Result<Value, ValueError>
where
    F: Fn(f64) -> Result<(f64, f64), ValueError>,
{
    let build = |xv: f64| -> Result<Value, ValueError> {
        let (re, im) = op(xv)?;
        Number::complex(re, im).map(Value::Number)
    };
    match x_arg {
        Value::Vector(items) => {
            let mut data = Vec::with_capacity(items.len());
            for item in items {
                let xv = series_x_argument(item, x_series)?;
                data.push(build(xv)?);
            }
            Value::vector(data)
        }
        Value::Matrix(matrix) => {
            let mut data = Vec::with_capacity(matrix.data.len());
            for item in &matrix.data {
                let xv = series_x_argument(item, x_series)?;
                data.push(build(xv)?);
            }
            Value::matrix(matrix.rows, matrix.cols, data)
        }
        Value::Range(range) => {
            let mut data = Vec::with_capacity(range.len());
            for index in 0..range.len() {
                let xv = series_x_argument(&range.element(index)?, x_series)?;
                data.push(build(xv)?);
            }
            Value::vector(data)
        }
        _ => {
            let xv = series_x_argument(x_arg, x_series)?;
            build(xv)
        }
    }
}

fn interpolate_linear(vx: &[f64], vy: &[(f64, f64)], x: f64) -> Result<(f64, f64), ValueError> {
    let n = vx.len();
    if n == 1 {
        return Ok(vy[0]);
    }
    let seg = if x <= vx[0] {
        0
    } else if x >= vx[n - 1] {
        n - 2
    } else {
        let pos = vx.partition_point(|value| *value <= x);
        pos.saturating_sub(1).min(n - 2)
    };
    let dx = vx[seg + 1] - vx[seg];
    if dx == 0.0 {
        return Err(ValueError::DivisionByZero);
    }
    let t = (x - vx[seg]) / dx;
    let re = vy[seg].0 + t * (vy[seg + 1].0 - vy[seg].0);
    let im = vy[seg].1 + t * (vy[seg + 1].1 - vy[seg].1);
    Ok((re, im))
}

// ---------------------------------------------------------------------------
// Cubic and B-spline interpolation
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum SplineKind {
    Cubic,
    Linear,
    Parabolic,
}

fn spline_kind_code(kind: SplineKind) -> f64 {
    match kind {
        SplineKind::Linear => 0.0,
        SplineKind::Parabolic => 1.0,
        SplineKind::Cubic => 2.0,
    }
}

fn builtin_spline(args: &[Value], kind: SplineKind, name: &str) -> Result<Value, ValueError> {
    let (vx_arg, vy_arg) = match args {
        [vx, vy] => (vx, vy),
        _ => return Err(wrong_arity(name, "2", args.len())),
    };
    // Two-dimensional grid splines: vx is a 2-column (or 2-row) matrix of
    // axis coordinates and vy is a matrix of grid values.
    if let (Value::Matrix(vx_matrix), Value::Matrix(vy_matrix)) = (vx_arg, vy_arg)
        && ((vx_matrix.cols == 2 && vx_matrix.rows > 1)
            || (vx_matrix.rows == 2 && vx_matrix.cols > 1))
        && vy_matrix.rows > 1
        && vy_matrix.cols > 1
    {
        let axes = grid_axes(vx_matrix)?;
        let grid = grid_values(vy_matrix)?;
        if axes.0.len() != grid.len()
            || axes.1.len() != grid.first().map_or(0, Vec::len)
            || grid.iter().any(|row| row.len() != axes.1.len())
        {
            return Err(ValueError::InvalidArgument(
                "unequal vector dimensions".into(),
            ));
        }
        if axes.0.windows(2).any(|pair| pair[0] >= pair[1])
            || axes.1.windows(2).any(|pair| pair[0] >= pair[1])
        {
            return Err(ValueError::InvalidArgument(
                "x values must be in ascending order".into(),
            ));
        }
        return real_vector_value(vec![
            6.0,
            spline_kind_code(kind),
            axes.0.len() as f64,
            axes.1.len() as f64,
        ]);
    }
    let vx_series = collect_real_series(vx_arg, "a real vector", false)?;
    let vy_series = collect_real_series(vy_arg, "a real vector", false)?;
    let vx = vx_series.values.clone();
    let vy = vy_series.values.clone();
    same_length(&vx, &vy)?;
    if vx.len() < 2 {
        return Err(ValueError::InvalidArgument(
            "at least two data points are required".into(),
        ));
    }
    if vx.windows(2).any(|pair| pair[0] >= pair[1]) {
        return Err(ValueError::InvalidArgument(
            "x values must be in ascending order".into(),
        ));
    }
    let n = vx.len();
    let second = spline_second_derivatives(&vx, &vy, kind)?;
    // Mathcad layout: [0.0, 3.0, endpoint-condition code, second derivatives...]
    let mut vs = vec![0.0; n + 3];
    vs[0] = 0.0;
    vs[1] = 3.0;
    vs[2] = spline_kind_code(kind);
    vs[3..3 + n].copy_from_slice(&second);
    real_vector_value(vs)
}

/// Axis coordinates from a Mathcad 2D spline coordinate matrix.
fn grid_axes(matrix: &crate::value::Matrix) -> Result<(Vec<f64>, Vec<f64>), ValueError> {
    let mut first = RealSeries::new("a real vector", true);
    let mut second = RealSeries::new("a real vector", true);
    if matrix.cols == 2 {
        for row in 0..matrix.rows {
            first.push(&matrix.data[row * 2], "a real vector")?;
            second.push(&matrix.data[row * 2 + 1], "a real vector")?;
        }
    } else {
        for col in 0..matrix.cols {
            first.push(&matrix.data[col], "a real vector")?;
            second.push(&matrix.data[matrix.cols + col], "a real vector")?;
        }
    }
    Ok((first.values, second.values))
}

fn grid_values(matrix: &crate::value::Matrix) -> Result<Vec<Vec<f64>>, ValueError> {
    let mut grid = vec![Vec::with_capacity(matrix.cols); matrix.rows];
    for (index, item) in matrix.data.iter().enumerate() {
        let mut series = RealSeries::new("a real number", true);
        series.push(item, "a real number")?;
        grid[index / matrix.cols].push(series.values[0]);
    }
    Ok(grid)
}

pub(crate) fn spline_second_derivatives(
    vx: &[f64],
    vy: &[f64],
    kind: SplineKind,
) -> Result<Vec<f64>, ValueError> {
    let n = vx.len();
    if n == 2 {
        return Ok(vec![0.0, 0.0]);
    }
    let h: Vec<f64> = (0..n - 1).map(|i| vx[i + 1] - vx[i]).collect();
    let mut matrix = BandMatrix::new(n);
    let mut rhs = vec![0.0; n];
    for i in 1..n - 1 {
        matrix[(i, i - 1)] = h[i - 1];
        matrix[(i, i)] = 2.0 * (h[i - 1] + h[i]);
        matrix[(i, i + 1)] = h[i];
        rhs[i] = 6.0 * ((vy[i + 1] - vy[i]) / h[i] - (vy[i] - vy[i - 1]) / h[i - 1]);
    }
    match kind {
        SplineKind::Linear => {
            matrix[(0, 0)] = 1.0;
            matrix[(n - 1, n - 1)] = 1.0;
        }
        SplineKind::Parabolic => {
            matrix[(0, 0)] = 1.0;
            matrix[(0, 1)] = -1.0;
            matrix[(n - 1, n - 1)] = 1.0;
            matrix[(n - 1, n - 2)] = -1.0;
        }
        SplineKind::Cubic => {
            if n == 3 {
                matrix[(0, 0)] = 1.0;
                matrix[(0, 1)] = -1.0;
                matrix[(n - 1, n - 1)] = 1.0;
                matrix[(n - 1, n - 2)] = -1.0;
            } else {
                matrix[(0, 0)] = -h[1];
                matrix[(0, 1)] = h[0] + h[1];
                matrix[(0, 2)] = -h[0];
                matrix[(n - 1, n - 3)] = -h[n - 2];
                matrix[(n - 1, n - 2)] = h[n - 3] + h[n - 2];
                matrix[(n - 1, n - 1)] = -h[n - 3];
            }
        }
    }
    matrix.solve(rhs)
}

/// Square matrix with two diagonals on either side of the main one, plus room
/// for the two more that partial pivoting can fill in above.
struct BandMatrix {
    rows: Vec<[f64; Self::WIDTH]>,
}

impl BandMatrix {
    const LOWER: usize = 2;
    const UPPER: usize = 4;
    const WIDTH: usize = Self::LOWER + 1 + Self::UPPER;

    fn new(n: usize) -> Self {
        Self {
            rows: vec![[0.0; Self::WIDTH]; n],
        }
    }

    /// Gaussian elimination with partial pivoting inside the band.
    fn solve(mut self, mut b: Vec<f64>) -> Result<Vec<f64>, ValueError> {
        let singular = || ValueError::InvalidArgument("matrix is singular".into());
        let n = b.len();
        for col in 0..n {
            let below = col + 1..(col + 1 + Self::LOWER).min(n);
            let right = col..(col + 1 + Self::UPPER).min(n);
            let mut pivot = col;
            for row in below.clone() {
                if self[(row, col)].abs() > self[(pivot, col)].abs() {
                    pivot = row;
                }
            }
            if self[(pivot, col)].abs() < 1e-300 {
                return Err(singular());
            }
            if pivot != col {
                for k in right.clone() {
                    let swapped = self[(pivot, k)];
                    self[(pivot, k)] = self[(col, k)];
                    self[(col, k)] = swapped;
                }
                b.swap(col, pivot);
            }
            for row in below {
                let factor = self[(row, col)] / self[(col, col)];
                if factor == 0.0 {
                    continue;
                }
                for k in right.clone().skip(1) {
                    let value = self[(col, k)];
                    self[(row, k)] -= factor * value;
                }
                b[row] -= factor * b[col];
            }
        }
        for row in (0..n).rev() {
            let mut sum = b[row];
            for col in row + 1..(row + 1 + Self::UPPER).min(n) {
                sum -= self[(row, col)] * b[col];
            }
            b[row] = sum / self[(row, row)];
        }
        if b.iter().any(|v| !v.is_finite()) {
            return Err(ValueError::NonFiniteResult);
        }
        Ok(b)
    }
}

impl std::ops::Index<(usize, usize)> for BandMatrix {
    type Output = f64;

    fn index(&self, (row, col): (usize, usize)) -> &f64 {
        &self.rows[row][col + Self::LOWER - row]
    }
}

impl std::ops::IndexMut<(usize, usize)> for BandMatrix {
    fn index_mut(&mut self, (row, col): (usize, usize)) -> &mut f64 {
        &mut self.rows[row][col + Self::LOWER - row]
    }
}

pub(crate) fn eval_cubic_spline(
    vx: &[f64],
    vy: &[f64],
    second: &[f64],
    x: f64,
) -> Result<f64, ValueError> {
    let n = vx.len();
    if n == 1 {
        return Ok(vy[0]);
    }
    let seg = if x <= vx[0] {
        0
    } else if x >= vx[n - 1] {
        n - 2
    } else {
        let pos = vx.partition_point(|value| *value <= x);
        pos.saturating_sub(1).min(n - 2)
    };
    let h = vx[seg + 1] - vx[seg];
    if h == 0.0 {
        return Err(ValueError::DivisionByZero);
    }
    let a = (vx[seg + 1] - x) / h;
    let b = (x - vx[seg]) / h;
    let value = a * vy[seg]
        + b * vy[seg + 1]
        + (h * h / 6.0) * (second[seg] * (a * a * a - a) + second[seg + 1] * (b * b * b - b));
    if value.is_finite() {
        Ok(value)
    } else {
        Err(ValueError::NonFiniteResult)
    }
}

fn bspline_basis(knots: &[f64], degree: usize, index: usize, x: f64) -> f64 {
    if degree == 0 {
        if knots[index] <= x && x < knots[index + 1] {
            1.0
        } else {
            0.0
        }
    } else {
        let mut value = 0.0;
        let left_den = knots[index + degree] - knots[index];
        if left_den > 0.0 {
            value += (x - knots[index]) / left_den * bspline_basis(knots, degree - 1, index, x);
        }
        let right_den = knots[index + degree + 1] - knots[index + 1];
        if right_den > 0.0 {
            value += (knots[index + degree + 1] - x) / right_den
                * bspline_basis(knots, degree - 1, index + 1, x);
        }
        value
    }
}

fn eval_bspline(knots: &[f64], coeffs: &[f64], degree: usize, x: f64) -> Result<f64, ValueError> {
    let n = coeffs.len();
    if n == 0 {
        return Err(ValueError::InvalidArgument(
            "B-spline has no coefficients".into(),
        ));
    }
    let lo = knots[degree];
    let hi = knots[n];
    if x <= lo {
        return Ok(coeffs[0]);
    }
    if x >= hi {
        return Ok(coeffs[n - 1]);
    }
    let mut value = 0.0;
    for (j, coeff) in coeffs.iter().enumerate() {
        value += coeff * bspline_basis(knots, degree, j, x);
    }
    if value.is_finite() {
        Ok(value)
    } else {
        Err(ValueError::NonFiniteResult)
    }
}

fn builtin_bspline(args: &[Value]) -> Result<Value, ValueError> {
    let (vx_arg, vy_arg, u_arg, degree_arg) = match args {
        [vx, vy, u, n] => (vx, vy, u, n),
        _ => return Err(wrong_arity("bspline", "4", args.len())),
    };
    let vx = collect_real_series(vx_arg, "a real vector", false)?.values;
    let vy = collect_real_series(vy_arg, "a real vector", false)?.values;
    same_length(&vx, &vy)?;
    let u = collect_real_series(u_arg, "a real vector", false)?.values;
    let degree = real_integer(degree_arg)?;
    if !(1..=3).contains(&degree) {
        return Err(ValueError::InvalidArgument(
            "B-spline degree must be 1, 2, or 3".into(),
        ));
    }
    let p = degree as usize;
    let n = vx.len();
    if n < p + 1 {
        return Err(ValueError::InvalidArgument(
            "not enough data points for the requested B-spline degree".into(),
        ));
    }
    let knots: Vec<f64> = if u.len() == n - p + 1 {
        if u.len() < 2 {
            return Err(ValueError::InvalidArgument(
                "knot vector must contain endpoints".into(),
            ));
        }
        let mut knots = Vec::with_capacity(n + p + 1);
        knots.extend(std::iter::repeat_n(u[0], p + 1));
        knots.extend_from_slice(&u[1..u.len() - 1]);
        knots.extend(std::iter::repeat_n(u[u.len() - 1], p + 1));
        knots
    } else if u.len() == n + p + 1 {
        u
    } else {
        return Err(ValueError::InvalidArgument(
            "knot vector length does not match data and degree".into(),
        ));
    };
    if knots.windows(2).any(|pair| pair[0] > pair[1]) {
        return Err(ValueError::InvalidArgument(
            "knots must be in ascending order".into(),
        ));
    }
    let lo = knots[p];
    let hi = knots[n];
    if vx[0] < lo || vx[n - 1] > hi {
        return Err(ValueError::InvalidArgument(
            "knots must cover the data range".into(),
        ));
    }
    let mut matrix = vec![vec![0.0; n]; n];
    for (row, &x) in vx.iter().enumerate() {
        if x >= knots[n] {
            matrix[row][n - 1] = 1.0;
        } else if x <= knots[p] {
            matrix[row][0] = 1.0;
        } else {
            for (col, cell) in matrix[row].iter_mut().enumerate() {
                *cell = bspline_basis(&knots, p, col, x);
            }
        }
    }
    let coeffs = solve_dense(&matrix, &vy)?;
    // Flat adaptation of Mathcad's nested B-spline descriptor, distinguished by
    // the leading tag 4.0 used by the reference wrapper.
    let mut vs = Vec::with_capacity(4 + knots.len() + coeffs.len());
    vs.push(4.0);
    vs.push(p as f64);
    vs.push(knots.len() as f64);
    vs.push(n as f64);
    vs.extend_from_slice(&knots);
    vs.extend_from_slice(&coeffs);
    real_vector_value(vs)
}

// ---------------------------------------------------------------------------
// Universal interp
// ---------------------------------------------------------------------------

fn builtin_interp(args: &[Value]) -> Result<Value, ValueError> {
    let (vs_arg, vx_arg, vy_arg, x_arg) = match args {
        [vs, vx, vy, x] => (vs, vx, vy, x),
        _ => return Err(wrong_arity("interp", "4", args.len())),
    };
    let vs_series = collect_real_series(vs_arg, "a vector", false)?;
    let vs = vs_series.values;
    // Two-dimensional grid spline descriptor [6, kind, rows, cols].
    if vs.len() == 4 && vs[0] == 6.0 {
        let kind = match vs[1] {
            0.0 => SplineKind::Linear,
            1.0 => SplineKind::Parabolic,
            2.0 => SplineKind::Cubic,
            _ => {
                return Err(ValueError::InvalidArgument(
                    "invalid spline interpolation vector".into(),
                ));
            }
        };
        let (vx_matrix, vy_matrix) = match (vx_arg, vy_arg) {
            (Value::Matrix(vx), Value::Matrix(vy)) => (vx, vy),
            _ => {
                return Err(ValueError::InvalidArgument(
                    "invalid spline interpolation vector".into(),
                ));
            }
        };
        let (ax0, ax1) = grid_axes(vx_matrix)?;
        let grid = grid_values(vy_matrix)?;
        if ax0.len() != vs[2] as usize
            || ax1.len() != vs[3] as usize
            || grid.len() != ax0.len()
            || grid.iter().any(|row| row.len() != ax1.len())
        {
            return Err(ValueError::InvalidArgument(
                "invalid spline interpolation vector".into(),
            ));
        }
        return map_grid_query(x_arg, &RealSeries::new("a real vector", true), |point| {
            if point.len() != 2 {
                return Err(ValueError::InvalidArgument(
                    "two-dimensional interp expects a 2 element query".into(),
                ));
            }
            eval_grid_spline(&ax0, &ax1, &grid, kind, point[0], point[1])
        });
    }
    let vx_series = collect_real_series(vx_arg, "a real vector", false)?;
    let vy_series = collect_real_series(vy_arg, "a real vector", false)?;
    let vx = vx_series.values.clone();
    let vy = vy_series.values.clone();
    same_length(&vx, &vy)?;
    if vx.is_empty() {
        return Err(ValueError::InvalidArgument(
            "data vectors must not be empty".into(),
        ));
    }
    let n = vx.len();
    // Mathcad spline descriptor: [0.0, 3.0, endpoint code, second derivatives...]
    if vs.len() == n + 3 && vs[0] == 0.0 && vs[1] == 3.0 {
        let kind = vs[2];
        if !(0.0..=2.0).contains(&kind) || kind.fract() != 0.0 {
            return Err(ValueError::InvalidArgument(
                "invalid spline interpolation vector".into(),
            ));
        }
        let second = &vs[3..3 + n];
        return map_real_x_units(x_arg, &vx_series, &vy_series, |x| {
            eval_cubic_spline(&vx, &vy, second, x)
        });
    }
    // Loess descriptor: [1.0, span, ...padding to length(vx) + 3].
    if vs.len() == n + 3 && vs[0] == 1.0 {
        let span = vs[1];
        if span <= 0.0 {
            return Err(ValueError::InvalidArgument("span must be positive".into()));
        }
        return map_real_x_units(x_arg, &vx_series, &vy_series, |x| {
            loess_eval(&vx, &vy, span, x)
        });
    }
    // Flat adaptation of the nested B-spline descriptor: [4.0, degree, knot_len,
    // coeff_count, knots..., coeffs...].
    if vs.len() >= 4 && vs[0] == 4.0 {
        let degree = vs[1];
        let knot_len = vs[2];
        let coeff_count = vs[3];
        if degree.fract() != 0.0
            || knot_len.fract() != 0.0
            || coeff_count.fract() != 0.0
            || !(1.0..=3.0).contains(&degree)
            || knot_len <= 0.0
            || coeff_count <= 0.0
        {
            return Err(ValueError::InvalidArgument(
                "invalid B-spline interpolation vector".into(),
            ));
        }
        let p = degree as usize;
        let knot_len = knot_len as usize;
        let coeff_count = coeff_count as usize;
        if coeff_count != n || vs.len() < 4 + knot_len + coeff_count {
            return Err(ValueError::InvalidArgument(
                "invalid B-spline interpolation vector".into(),
            ));
        }
        let knots = &vs[4..4 + knot_len];
        let coeffs = &vs[4 + knot_len..4 + knot_len + coeff_count];
        return map_real_x_units(x_arg, &vx_series, &vy_series, |x| {
            eval_bspline(knots, coeffs, p, x)
        });
    }
    // Polynomial regression descriptor from regress(): [3.0, 3.0, degree, c0..ck].
    if vs.len() >= 4 && vs[0] == 3.0 && vs[1] == 3.0 {
        let degree = vs[2];
        if degree.fract() != 0.0 || degree < 1.0 || degree > 1_000_000.0 {
            return Err(ValueError::InvalidArgument(
                "invalid regression interpolation vector".into(),
            ));
        }
        // Multivariate regression query: vx is a matrix of coordinates and
        // x_arg is the query point vector.
        if let Value::Matrix(vx_matrix) = vx_arg
            && vx_matrix.cols > 1
        {
            let terms =
                multivariate_term_count(vx_matrix.cols, degree as usize).ok_or_else(|| {
                    ValueError::InvalidArgument("invalid regression interpolation vector".into())
                })?;
            if vs.len() != 3 + terms {
                return Err(ValueError::InvalidArgument(
                    "invalid regression interpolation vector".into(),
                ));
            }
            let coeffs = &vs[3..];
            return map_multivariate_query(x_arg, &vy_series, |point| {
                if point.len() != vx_matrix.cols {
                    return Err(ValueError::InvalidArgument(
                        "regression query dimension does not match data".into(),
                    ));
                }
                eval_multivariate_polynomial(
                    &multivariate_exponents(vx_matrix.cols, degree as usize)?,
                    coeffs,
                    &point,
                )
            });
        }
        if vs.len() != 4 + degree as usize {
            return Err(ValueError::InvalidArgument(
                "invalid regression interpolation vector".into(),
            ));
        }
        let coeffs = &vs[3..];
        return map_real_x_units(x_arg, &vx_series, &vy_series, |x| {
            let mut value = 0.0;
            for coeff in coeffs.iter().rev() {
                value = value * x + *coeff;
            }
            if value.is_finite() {
                Ok(value)
            } else {
                Err(ValueError::NonFiniteResult)
            }
        });
    }
    if vs.len() <= n && !vs.is_empty() {
        // Raw polynomial coefficient vector fallback.
        let coeffs = &vs;
        return map_real_x_units(x_arg, &vx_series, &vy_series, |x| {
            let mut value = 0.0;
            for coeff in coeffs.iter().rev() {
                value = value * x + *coeff;
            }
            if value.is_finite() {
                Ok(value)
            } else {
                Err(ValueError::NonFiniteResult)
            }
        });
    }
    Err(ValueError::InvalidArgument(
        "unrecognised interpolation vector".into(),
    ))
}

/// Evaluate a two-dimensional tensor-product spline from axis vectors and grid.
fn eval_grid_spline(
    ax0: &[f64],
    ax1: &[f64],
    grid: &[Vec<f64>],
    kind: SplineKind,
    q0: f64,
    q1: f64,
) -> Result<f64, ValueError> {
    let mut column = Vec::with_capacity(grid.len());
    for row in grid {
        let second = spline_second_derivatives(ax1, row, kind)?;
        column.push(eval_cubic_spline(ax1, row, &second, q1)?);
    }
    let second = spline_second_derivatives(ax0, &column, kind)?;
    eval_cubic_spline(ax0, &column, &second, q0)
}

fn map_grid_query<F>(x_arg: &Value, x_series: &RealSeries, op: F) -> Result<Value, ValueError>
where
    F: Fn(&[f64]) -> Result<f64, ValueError>,
{
    let point_of = |value: &Value| -> Result<Vec<f64>, ValueError> {
        let values = match value {
            Value::Vector(items) => items.to_vec(),
            Value::Matrix(matrix) if matrix.cols == 1 || matrix.rows == 1 => matrix.data.clone(),
            other => vec![other.clone()],
        };
        let mut point = Vec::with_capacity(values.len());
        for item in values {
            point.push(series_x_argument(&item, x_series)?);
        }
        Ok(point)
    };
    match x_arg {
        Value::Vector(items) => {
            let mut data = Vec::with_capacity(items.len());
            for item in items {
                let point = point_of(item)?;
                data.push(Value::Number(Number::real(op(&point)?)?));
            }
            Value::vector(data)
        }
        Value::Matrix(matrix) if matrix.cols == 1 || matrix.rows == 1 => {
            let point = point_of(x_arg)?;
            Number::real(op(&point)?).map(Value::Number)
        }
        Value::Matrix(matrix) => {
            let mut data = Vec::with_capacity(matrix.data.len());
            for item in &matrix.data {
                let point = point_of(item)?;
                data.push(Value::Number(Number::real(op(&point)?)?));
            }
            Value::matrix(matrix.rows, matrix.cols, data)
        }
        _ => {
            let point = point_of(x_arg)?;
            Number::real(op(&point)?).map(Value::Number)
        }
    }
}

fn map_multivariate_query<F>(
    x_arg: &Value,
    y_series: &RealSeries,
    op: F,
) -> Result<Value, ValueError>
where
    F: Fn(Vec<f64>) -> Result<f64, ValueError>,
{
    let point_of = |value: &Value| -> Result<Vec<f64>, ValueError> {
        let series = collect_real_series(value, "a real number", true)?;
        if !matches!(value, Value::Vector(_) | Value::Matrix(_)) {
            return Err(ValueError::TypeMismatch {
                expected: "a vector",
                found: value.kind(),
            });
        }
        Ok(series.values)
    };
    match x_arg {
        Value::Vector(_) | Value::Matrix(_) => {
            // A query vector [x; y] is one point; a matrix with more columns
            // would be a list of points only when each column matches.
            let point = point_of(x_arg)?;
            y_series.output(op(point)?)
        }
        _ => {
            let series = collect_real_series(x_arg, "a real number", false)?;
            y_series.output(op(series.values)?)
        }
    }
}

fn multivariate_term_count(variables: usize, degree: usize) -> Option<usize> {
    if variables == 0 || degree == 0 {
        return None;
    }
    let mut count = 1usize;
    for k in 1..=degree {
        let numerator = (variables + k - 1) as u128;
        // C(variables + k - 1, k)
        let mut combination = 1u128;
        for i in 1..=k as u128 {
            combination = combination.checked_mul(numerator - i + 1)?.checked_div(i)?;
        }
        count = count.checked_add(usize::try_from(combination).ok()?)?;
    }
    Some(count)
}

fn multivariate_exponents(variables: usize, degree: usize) -> Result<Vec<Vec<usize>>, ValueError> {
    fn extend(
        variables: usize,
        remaining: usize,
        current: &mut Vec<usize>,
        out: &mut Vec<Vec<usize>>,
    ) {
        if current.len() == variables {
            if remaining == 0 {
                out.push(current.clone());
            }
            return;
        }
        for power in (0..=remaining).rev() {
            current.push(power);
            extend(variables, remaining - power, current, out);
            current.pop();
        }
    }
    let mut out = Vec::new();
    for total in (1..=degree).rev() {
        // Terms are ordered highest degree first, with earlier variables
        // taking larger exponents, so a degree-1 plane is [x, y, 1].
        let mut current = Vec::with_capacity(variables);
        extend(variables, total, &mut current, &mut out);
    }
    out.push(vec![0; variables]);
    Ok(out)
}

fn eval_multivariate_polynomial(
    exponents: &[Vec<usize>],
    coefficients: &[f64],
    point: &[f64],
) -> Result<f64, ValueError> {
    if exponents.len() != coefficients.len() {
        return Err(ValueError::InvalidArgument(
            "invalid regression interpolation vector".into(),
        ));
    }
    let mut sum = 0.0;
    for (exponent, coefficient) in exponents.iter().zip(coefficients) {
        let mut term = *coefficient;
        for (variable, power) in point.iter().zip(exponent) {
            term *= variable.powi(*power as i32);
        }
        sum += term;
    }
    if sum.is_finite() {
        Ok(sum)
    } else {
        Err(ValueError::NonFiniteResult)
    }
}

// ---------------------------------------------------------------------------
// Linear regression and polynomial regression
// ---------------------------------------------------------------------------

pub(crate) fn linear_fit(vx: &[f64], vy: &[f64]) -> Result<(f64, f64), ValueError> {
    same_length(vx, vy)?;
    let n = vx.len();
    if n < 2 {
        return Err(ValueError::InvalidArgument(
            "at least two data points are required".into(),
        ));
    }
    let mean_x = vx.iter().sum::<f64>() / n as f64;
    let mean_y = vy.iter().sum::<f64>() / n as f64;
    let mut sxx = 0.0;
    let mut sxy = 0.0;
    for (x, y) in vx.iter().zip(vy.iter()) {
        let dx = x - mean_x;
        sxx += dx * dx;
        sxy += dx * (y - mean_y);
    }
    if sxx <= 0.0 || !sxx.is_finite() {
        return Err(ValueError::InvalidArgument(
            "x values must not all be equal".into(),
        ));
    }
    let slope = sxy / sxx;
    let intercept = mean_y - slope * mean_x;
    if intercept.is_finite() && slope.is_finite() {
        Ok((intercept, slope))
    } else {
        Err(ValueError::NonFiniteResult)
    }
}

#[derive(Clone, Copy)]
enum LinePart {
    Both,
    Slope,
    Intercept,
}

fn builtin_line_scalar(args: &[Value], name: &str, part: LinePart) -> Result<Value, ValueError> {
    let (vx_arg, vy_arg) = match args {
        [vx, vy] => (vx, vy),
        _ => return Err(wrong_arity(name, "2", args.len())),
    };
    let vx = real_vector(vx_arg, "a real vector")?;
    let vy = real_vector(vy_arg, "a real vector")?;
    let (intercept, slope) = linear_fit(&vx, &vy)?;
    match part {
        LinePart::Both => real_vector_value([intercept, slope]),
        LinePart::Slope => Number::real(slope).map(Value::Number),
        LinePart::Intercept => Number::real(intercept).map(Value::Number),
    }
}

fn builtin_regress(args: &[Value]) -> Result<Value, ValueError> {
    let (vx_arg, vy_arg, degree_arg) = match args {
        [vx, vy, k] => (vx, vy, k),
        _ => return Err(wrong_arity("regress", "3", args.len())),
    };
    let degree = real_integer(degree_arg)?;
    if degree < 1 {
        return Err(ValueError::InvalidArgument(
            "must be positive integer".into(),
        ));
    }
    let vy_series = collect_real_series(vy_arg, "a real vector", true)?;
    let vy = vy_series.values.clone();
    // Matrix vx: each column is an independent variable (multivariate
    // polynomial regression, e.g. a planar fit for two columns).
    if let Value::Matrix(vx_matrix) = vx_arg
        && vx_matrix.cols > 1
        && vx_matrix.rows > 1
    {
        let rows = vx_matrix.rows;
        let variables = vx_matrix.cols;
        if vy.len() != rows {
            return Err(ValueError::InvalidArgument(
                "unequal vector dimensions".into(),
            ));
        }
        let mut columns = vec![Vec::with_capacity(rows); variables];
        for (index, item) in vx_matrix.data.iter().enumerate() {
            let mut series = RealSeries::new("a real number", true);
            series.push(item, "a real number")?;
            columns[index % variables].push(series.values[0]);
        }
        let exponents = multivariate_exponents(variables, degree as usize)?;
        let terms = exponents.len();
        if rows < terms {
            return Err(ValueError::InvalidArgument(
                "There must be at least as many data points as parameters".into(),
            ));
        }
        let mut matrix = vec![vec![0.0; terms]; rows];
        for (row, cells) in matrix.iter_mut().enumerate() {
            for (col, exponent) in exponents.iter().enumerate() {
                let mut value = 1.0;
                for (variable, power) in exponent.iter().enumerate() {
                    value *= columns[variable][row].powi(*power as i32);
                }
                cells[col] = value;
            }
        }
        let coeffs = least_squares(&matrix, &vy)?;
        let mut vs = Vec::with_capacity(coeffs.len() + 3);
        vs.push(3.0);
        vs.push(3.0);
        vs.push(degree as f64);
        vs.extend_from_slice(&coeffs);
        return real_vector_value(vs);
    }
    let vx = collect_real_series(vx_arg, "a real vector", false)?.values;
    same_length(&vx, &vy)?;
    let terms = degree as usize + 1;
    if vx.len() < terms {
        return Err(ValueError::InvalidArgument(
            "There must be at least as many data points as parameters".into(),
        ));
    }
    let mut matrix = vec![vec![0.0; terms]; vx.len()];
    for (row, &x) in vx.iter().enumerate() {
        let mut power = 1.0;
        for cell in matrix[row].iter_mut() {
            *cell = power;
            power *= x;
        }
    }
    let coeffs = least_squares(&matrix, &vy)?;
    let mut vs = Vec::with_capacity(coeffs.len() + 3);
    vs.push(3.0);
    vs.push(3.0);
    vs.push(degree as f64);
    vs.extend_from_slice(&coeffs);
    real_vector_value(vs)
}

fn builtin_medfit(args: &[Value]) -> Result<Value, ValueError> {
    let (vx_arg, vy_arg) = match args {
        [vx, vy] => (vx, vy),
        _ => return Err(wrong_arity("medfit", "2", args.len())),
    };
    let vx = real_vector(vx_arg, "a real vector")?;
    let vy = real_vector(vy_arg, "a real vector")?;
    same_length(&vx, &vy)?;
    let n = vx.len();
    if n < 3 {
        return Err(ValueError::InvalidArgument(
            "at least three data points are required".into(),
        ));
    }
    let mut pairs: Vec<(f64, f64)> = vx.iter().cloned().zip(vy.iter().cloned()).collect();
    pairs.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
    let group = (n + 1) / 3;
    let split = |slice: &[(f64, f64)]| -> Result<(f64, f64), ValueError> {
        let mut xs: Vec<f64> = slice.iter().map(|p| p.0).collect();
        let mut ys: Vec<f64> = slice.iter().map(|p| p.1).collect();
        xs.sort_by(|a, b| a.total_cmp(b));
        ys.sort_by(|a, b| a.total_cmp(b));
        let median = |v: &[f64]| -> f64 {
            let m = v.len();
            if m % 2 == 1 {
                v[m / 2]
            } else {
                0.5 * (v[m / 2 - 1] + v[m / 2])
            }
        };
        Ok((median(&xs), median(&ys)))
    };
    let (x1, y1) = split(&pairs[..group])?;
    let (x2, y2) = split(&pairs[group..n - group])?;
    let (x3, y3) = split(&pairs[n - group..])?;
    if x3 == x1 {
        return Err(ValueError::InvalidArgument(
            "x values must not all be equal".into(),
        ));
    }
    let slope = (y3 - y1) / (x3 - x1);
    let intercept = ((y1 + y2 + y3) - slope * (x1 + x2 + x3)) / 3.0;
    real_vector_value([intercept, slope])
}

// ---------------------------------------------------------------------------
// Dense linear algebra helpers
// ---------------------------------------------------------------------------

pub(crate) fn solve_dense(matrix: &[Vec<f64>], rhs: &[f64]) -> Result<Vec<f64>, ValueError> {
    let n = rhs.len();
    if matrix.len() != n || matrix.iter().any(|row| row.len() != n) {
        return Err(ValueError::InvalidArgument(
            "matrix dimensions do not match".into(),
        ));
    }
    if n == 0 {
        return Ok(Vec::new());
    }
    let mut a = matrix.to_vec();
    let mut b = rhs.to_vec();
    for col in 0..n {
        let mut pivot = col;
        for row in col + 1..n {
            if a[row][col].abs() > a[pivot][col].abs() {
                pivot = row;
            }
        }
        if a[pivot][col].abs() < 1e-300 {
            return Err(ValueError::InvalidArgument("matrix is singular".into()));
        }
        a.swap(col, pivot);
        b.swap(col, pivot);
        let diag = a[col][col];
        for row in col + 1..n {
            let factor = a[row][col] / diag;
            if factor == 0.0 {
                continue;
            }
            a[row][col] = 0.0;
            for k in col + 1..n {
                a[row][k] -= factor * a[col][k];
            }
            b[row] -= factor * b[col];
        }
    }
    let mut x = vec![0.0; n];
    for i in (0..n).rev() {
        let mut sum = b[i];
        for j in i + 1..n {
            sum -= a[i][j] * x[j];
        }
        if a[i][i].abs() < 1e-300 {
            return Err(ValueError::InvalidArgument("matrix is singular".into()));
        }
        x[i] = sum / a[i][i];
    }
    if x.iter().any(|v| !v.is_finite()) {
        return Err(ValueError::NonFiniteResult);
    }
    Ok(x)
}

pub(crate) fn least_squares(a: &[Vec<f64>], b: &[f64]) -> Result<Vec<f64>, ValueError> {
    let m = a.len();
    if m == 0 || b.len() != m {
        return Err(ValueError::InvalidArgument(
            "invalid least-squares system".into(),
        ));
    }
    let n = a[0].len();
    if n == 0 || a.iter().any(|row| row.len() != n) || m < n {
        return Err(ValueError::InvalidArgument(
            "There must be at least as many data points as parameters".into(),
        ));
    }
    let mut r = a.to_vec();
    let mut y = b.to_vec();
    for j in 0..n {
        let mut norm = 0.0;
        for row in r.iter().skip(j) {
            norm += row[j] * row[j];
        }
        norm = norm.sqrt();
        if norm <= 1e-300 {
            return Err(ValueError::InvalidArgument(
                "matrix is singular or ill-conditioned".into(),
            ));
        }
        if r[j][j] > 0.0 {
            norm = -norm;
        }
        let v0 = r[j][j] - norm;
        let mut v = vec![0.0; m - j];
        v[0] = v0;
        for i in j + 1..m {
            v[i - j] = r[i][j];
        }
        let vnorm2: f64 = v.iter().map(|value| value * value).sum();
        if vnorm2 > 0.0 {
            for col in j..n {
                let dot: f64 = (0..m - j).map(|k| v[k] * r[j + k][col]).sum();
                let factor = 2.0 * dot / vnorm2;
                for k in 0..m - j {
                    r[j + k][col] -= factor * v[k];
                }
            }
            let dot_y: f64 = (0..m - j).map(|k| v[k] * y[j + k]).sum();
            let factor_y = 2.0 * dot_y / vnorm2;
            for k in 0..m - j {
                y[j + k] -= factor_y * v[k];
            }
        }
        r[j][j] = norm;
        for row in r.iter_mut().skip(j + 1) {
            row[j] = 0.0;
        }
    }
    let mut coeffs = vec![0.0; n];
    for j in (0..n).rev() {
        let mut sum = y[j];
        for l in j + 1..n {
            sum -= r[j][l] * coeffs[l];
        }
        if r[j][j].abs() < 1e-300 {
            return Err(ValueError::InvalidArgument(
                "matrix is singular or ill-conditioned".into(),
            ));
        }
        coeffs[j] = sum / r[j][j];
    }
    if coeffs.iter().any(|value| !value.is_finite()) {
        return Err(ValueError::NonFiniteResult);
    }
    Ok(coeffs)
}

// ---------------------------------------------------------------------------
// Nonlinear curve fitting and Levenberg-Marquardt
// ---------------------------------------------------------------------------

fn value_to_f64(value: &Value) -> Result<f64, ValueError> {
    match value {
        Value::Number(Number::Real(x)) => Ok(*x),
        Value::Number(Number::Complex(_)) => Err(ValueError::TypeMismatch {
            expected: "a real number",
            found: ValueKind::Number,
        }),
        Value::Quantity(_) => Err(ValueError::DimensionMismatch),
        other => Err(ValueError::TypeMismatch {
            expected: "a real number",
            found: other.kind(),
        }),
    }
}

fn first_model_function(value: &Value) -> Result<(Value, usize), ValueError> {
    match value {
        Value::Function(f) => Ok((value.clone(), f.params.len())),
        Value::Vector(items) => {
            if let Some(first) = items.first() {
                match first {
                    Value::Function(f) => Ok((first.clone(), f.params.len())),
                    other => Err(ValueError::TypeMismatch {
                        expected: "a function",
                        found: other.kind(),
                    }),
                }
            } else {
                Err(ValueError::InvalidArgument(
                    "function vector must not be empty".into(),
                ))
            }
        }
        other => Err(ValueError::TypeMismatch {
            expected: "a function",
            found: other.kind(),
        }),
    }
}

fn invoke_genfit_model(
    call: FunctionCall<'_>,
    function: &Value,
    params_len: usize,
    x: f64,
    parameters: &[f64],
) -> Result<f64, ValueError> {
    let x_value = Value::Number(Number::real(x)?);
    let result = if params_len == 2 {
        let u = if parameters.len() == 1 {
            Value::Number(Number::real(parameters[0])?)
        } else {
            let mut data = Vec::with_capacity(parameters.len());
            for p in parameters {
                data.push(Value::Number(Number::real(*p)?));
            }
            Value::vector(data)?
        };
        call(function, vec![x_value, u])?
    } else if params_len == parameters.len() + 1 {
        let mut args = Vec::with_capacity(parameters.len() + 1);
        args.push(x_value);
        for p in parameters {
            args.push(Value::Number(Number::real(*p)?));
        }
        call(function, args)?
    } else {
        return Err(ValueError::InvalidArgument(
            "fitting function must take (x, u) or (x, parameters...)".into(),
        ));
    };
    value_to_f64(&result)
}

fn evaluate_residuals<F>(
    x: &[f64],
    y: &[f64],
    model: &F,
    parameters: &[f64],
) -> Result<Vec<f64>, ValueError>
where
    F: Fn(f64, &[f64]) -> Result<f64, ValueError>,
{
    let mut residuals = Vec::with_capacity(x.len());
    for (&xi, &yi) in x.iter().zip(y.iter()) {
        let value = model(xi, parameters)?;
        if !value.is_finite() {
            return Err(ValueError::NonFiniteResult);
        }
        residuals.push(yi - value);
    }
    Ok(residuals)
}

fn sse(residuals: &[f64]) -> f64 {
    residuals.iter().map(|r| r * r).sum()
}

fn levenberg_marquardt<F>(
    x: &[f64],
    y: &[f64],
    model: F,
    initial: &[f64],
) -> Result<Vec<f64>, ValueError>
where
    F: Fn(f64, &[f64]) -> Result<f64, ValueError>,
{
    let n = initial.len();
    if n == 0 {
        return Err(ValueError::InvalidArgument(
            "at least one parameter is required".into(),
        ));
    }
    let mut params = initial.to_vec();
    if params.iter().any(|p| !p.is_finite()) {
        return Err(ValueError::InvalidArgument(
            "guess values must be finite".into(),
        ));
    }
    let mut residuals = evaluate_residuals(x, y, &model, &params)?;
    let mut current_sse = sse(&residuals);
    let mut lambda = 1e-3_f64;
    for _ in 0..200 {
        let m = x.len();
        let mut jacobian = vec![vec![0.0; n]; m];
        for (col, &param) in params.iter().enumerate() {
            let step = 1e-7 * param.abs().max(1.0);
            let mut plus = params.clone();
            plus[col] = param + step;
            let mut minus = params.clone();
            minus[col] = param - step;
            let res_plus = evaluate_residuals(x, y, &model, &plus);
            let res_minus = evaluate_residuals(x, y, &model, &minus);
            match (res_plus, res_minus) {
                (Ok(plus_res), Ok(minus_res)) => {
                    for row in 0..m {
                        jacobian[row][col] = (plus_res[row] - minus_res[row]) / (2.0 * step);
                    }
                }
                (Ok(plus_res), Err(_)) => {
                    for row in 0..m {
                        jacobian[row][col] = (plus_res[row] - residuals[row]) / step;
                    }
                }
                (Err(_), Ok(minus_res)) => {
                    for row in 0..m {
                        jacobian[row][col] = (residuals[row] - minus_res[row]) / step;
                    }
                }
                (Err(_), Err(_)) => {
                    return Err(ValueError::InvalidArgument(
                        "fitting function could not be evaluated".into(),
                    ));
                }
            }
        }
        let mut jtj = vec![vec![0.0; n]; n];
        let mut jtr = vec![0.0; n];
        for row in 0..m {
            for i in 0..n {
                let ji = jacobian[row][i];
                jtr[i] -= ji * residuals[row];
                for j in 0..n {
                    jtj[i][j] += ji * jacobian[row][j];
                }
            }
        }
        let mut accepted = false;
        for _ in 0..30 {
            let mut damped = jtj.clone();
            for i in 0..n {
                damped[i][i] += lambda * (jtj[i][i].max(1e-12));
            }
            let Ok(delta) = solve_dense(&damped, &jtr) else {
                lambda *= 10.0;
                if lambda > 1e15 {
                    break;
                }
                continue;
            };
            let mut trial = params.clone();
            for i in 0..n {
                trial[i] += delta[i];
            }
            let trial_res = match evaluate_residuals(x, y, &model, &trial) {
                Ok(res) => res,
                Err(_) => {
                    lambda *= 10.0;
                    if lambda > 1e15 {
                        break;
                    }
                    continue;
                }
            };
            let trial_sse = sse(&trial_res);
            if trial_sse.is_finite() && trial_sse < current_sse {
                let delta_norm = delta
                    .iter()
                    .zip(params.iter())
                    .map(|(d, p)| d.abs() / p.abs().max(1.0))
                    .fold(0.0, f64::max);
                let improvement = current_sse - trial_sse;
                params = trial;
                residuals = trial_res;
                current_sse = trial_sse;
                lambda = (lambda * 0.3).max(1e-12);
                accepted = true;
                if delta_norm <= 1e-11 || improvement <= 1e-15 * (1.0 + current_sse) {
                    return Ok(params);
                }
                break;
            }
            lambda *= 10.0;
            if lambda > 1e15 {
                break;
            }
        }
        if !accepted {
            break;
        }
    }
    Ok(params)
}

#[derive(Clone, Copy)]
enum CurveModel {
    Exp,
    Log,
    Power,
    Logistic,
    Sine,
}

fn exponential_guess(x: &[f64], y: &[f64]) -> Option<Vec<f64>> {
    let offset = {
        let min_y = y.iter().cloned().fold(f64::INFINITY, f64::min);
        if min_y <= 0.0 { min_y - 1.0 } else { 0.0 }
    };
    let mut ly = Vec::with_capacity(y.len());
    for yi in y {
        let shifted = yi - offset;
        if shifted <= 0.0 {
            return None;
        }
        ly.push(shifted.ln());
    }
    let (intercept, slope) = linear_fit(x, &ly).ok()?;
    Some(vec![intercept.exp(), slope, offset])
}

fn power_guess(x: &[f64], y: &[f64]) -> Option<Vec<f64>> {
    let mut lx = Vec::with_capacity(x.len());
    let mut ly = Vec::with_capacity(y.len());
    for (&xi, &yi) in x.iter().zip(y.iter()) {
        if xi <= 0.0 || yi <= 0.0 {
            return None;
        }
        lx.push(xi.ln());
        ly.push(yi.ln());
    }
    let (intercept, slope) = linear_fit(&lx, &ly).ok()?;
    Some(vec![intercept.exp(), slope, 0.0])
}

fn optional_guess(args: &[Value], index: usize) -> Result<Option<Vec<f64>>, ValueError> {
    let Some(value) = args.get(index) else {
        return Ok(None);
    };
    let values = real_vector(value, "a 3 element vector")?;
    if values.len() != 3 {
        return Err(ValueError::InvalidArgument(
            "must be a 3 element vector".into(),
        ));
    }
    Ok(Some(values))
}

fn builtin_curve_fit(args: &[Value], model_kind: CurveModel) -> Result<Value, ValueError> {
    let name = match model_kind {
        CurveModel::Exp => "expfit",
        CurveModel::Log => "logfit",
        CurveModel::Power => "pwrfit",
        CurveModel::Logistic => "lgsfit",
        CurveModel::Sine => "sinfit",
    };
    if !(args.len() == 2 || args.len() == 3) {
        return Err(wrong_arity(name, "2 or 3", args.len()));
    }
    let vx = real_vector(&args[0], "a real vector")?;
    let vy = real_vector(&args[1], "a real vector")?;
    same_length(&vx, &vy)?;
    if vx.len() < 3 {
        return Err(ValueError::InvalidArgument(
            "at least three data points are required".into(),
        ));
    }
    if matches!(model_kind, CurveModel::Exp | CurveModel::Power) && vx.iter().any(|x| *x < 0.0) {
        return Err(ValueError::InvalidArgument(
            "x values must be non-negative".into(),
        ));
    }
    let guess = optional_guess(args, 2)?;
    let initial = match (guess, model_kind) {
        (Some(g), _) => g,
        (None, CurveModel::Exp) => {
            exponential_guess(&vx, &vy).unwrap_or_else(|| vec![1.0, 0.1, 0.0])
        }

        (None, CurveModel::Log) => {
            let min_x = vx.iter().cloned().fold(f64::INFINITY, f64::min);
            let b = if min_x > 0.0 { 0.0 } else { 1.0 - min_x };
            let mean_y = vy.iter().sum::<f64>() / vy.len() as f64;
            vec![1.0, b, mean_y]
        }
        (None, CurveModel::Power) => power_guess(&vx, &vy).unwrap_or_else(|| vec![1.0, 1.0, 0.0]),
        (None, CurveModel::Logistic) => {
            let max_y = vy.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
            let a = if max_y > 0.0 { max_y } else { 1.0 };
            vec![a, 1.0, 1.0]
        }
        (None, CurveModel::Sine) => {
            let mean_y = vy.iter().sum::<f64>() / vy.len() as f64;
            let amplitude = vy
                .iter()
                .map(|y| (y - mean_y).abs())
                .fold(0.0, f64::max)
                .max(1.0);
            vec![amplitude, 0.0, mean_y]
        }
    };
    let model = move |x: f64, p: &[f64]| -> Result<f64, ValueError> {
        let value = match model_kind {
            CurveModel::Exp => p[0] * (p[1] * x).exp() + p[2],
            CurveModel::Log => {
                let arg = x + p[1];
                if arg <= 0.0 {
                    return Err(ValueError::InvalidArgument(
                        "logarithm argument must be positive".into(),
                    ));
                }
                p[0] * arg.ln() + p[2]
            }
            CurveModel::Power => {
                if x < 0.0 {
                    return Err(ValueError::InvalidArgument("x must be non-negative".into()));
                }
                if x == 0.0 && p[1] < 0.0 {
                    return Err(ValueError::NonFiniteResult);
                }
                p[0] * x.powf(p[1]) + p[2]
            }
            CurveModel::Logistic => {
                let denom = 1.0 + p[1] * (-p[2] * x).exp();
                if denom == 0.0 {
                    return Err(ValueError::DivisionByZero);
                }
                p[0] / denom
            }
            CurveModel::Sine => p[0] * (x + p[1]).sin() + p[2],
        };
        if value.is_finite() {
            Ok(value)
        } else {
            Err(ValueError::NonFiniteResult)
        }
    };
    let fitted = levenberg_marquardt(&vx, &vy, model, &initial)?;
    real_vector_value(fitted)
}

fn builtin_lnfit(args: &[Value]) -> Result<Value, ValueError> {
    let (vx_arg, vy_arg) = match args {
        [vx, vy] => (vx, vy),
        _ => return Err(wrong_arity("lnfit", "2", args.len())),
    };
    let vx = real_vector(vx_arg, "a real vector")?;
    let vy = real_vector(vy_arg, "a real vector")?;
    same_length(&vx, &vy)?;
    if vx.len() < 2 {
        return Err(ValueError::InvalidArgument(
            "at least two data points are required".into(),
        ));
    }
    if vx.iter().any(|x| *x <= 0.0) {
        return Err(ValueError::InvalidArgument(
            "x values must be positive".into(),
        ));
    }
    let matrix: Vec<Vec<f64>> = vx.iter().map(|x| vec![x.ln(), 1.0]).collect();
    let coeffs = least_squares(&matrix, &vy)?;
    real_vector_value(coeffs)
}

pub(crate) fn genfit_builtin(args: &[Value], call: FunctionCall<'_>) -> Result<Value, ValueError> {
    let (vx_arg, vy_arg, guess_arg, func_arg) = match args {
        [vx, vy, vg, f] => (vx, vy, vg, f),
        _ => return Err(wrong_arity("genfit", "4", args.len())),
    };
    let vx = real_vector(vx_arg, "a real vector")?;
    let vy = real_vector(vy_arg, "a real vector")?;
    same_length(&vx, &vy)?;
    let (initial, scalar_guess) = match guess_arg {
        Value::Number(Number::Real(x)) => (vec![*x], true),
        Value::Number(Number::Complex(_)) => {
            return Err(ValueError::TypeMismatch {
                expected: "a real number",
                found: ValueKind::Number,
            });
        }
        Value::Quantity(_) => return Err(ValueError::DimensionMismatch),
        Value::Vector(items) => {
            let mut values = Vec::with_capacity(items.len());
            for item in items {
                values.push(value_to_f64(item)?);
            }
            if values.is_empty() {
                return Err(ValueError::InvalidArgument(
                    "guess vector must not be empty".into(),
                ));
            }
            (values, false)
        }
        other => {
            return Err(ValueError::TypeMismatch {
                expected: "a scalar or a vector of guess values",
                found: other.kind(),
            });
        }
    };
    let n = initial.len();
    if vx.len() < n {
        return Err(ValueError::InvalidArgument(
            "There must be at least as many data points as parameters".into(),
        ));
    }
    let (function, params_len) = first_model_function(func_arg)?;
    let model = |x: f64, p: &[f64]| -> Result<f64, ValueError> {
        invoke_genfit_model(call, &function, params_len, x, p)
    };
    let fitted = levenberg_marquardt(&vx, &vy, model, &initial)?;
    if scalar_guess {
        Number::real(fitted[0]).map(Value::Number)
    } else {
        real_vector_value(fitted)
    }
}

pub(crate) fn linfit_builtin(args: &[Value], call: FunctionCall<'_>) -> Result<Value, ValueError> {
    let (vx_arg, vy_arg, func_arg) = match args {
        [vx, vy, f] => (vx, vy, f),
        _ => return Err(wrong_arity("linfit", "3", args.len())),
    };
    let vx = real_vector(vx_arg, "a real vector")?;
    let vy = real_vector(vy_arg, "a real vector")?;
    same_length(&vx, &vy)?;
    if vx.is_empty() {
        return Err(ValueError::InvalidArgument(
            "data vectors must not be empty".into(),
        ));
    }
    let mut matrix: Vec<Vec<f64>> = Vec::with_capacity(vx.len());
    let mut columns: Option<usize> = None;
    for &x in &vx {
        let x_value = Value::Number(Number::real(x)?);
        let basis_values: Vec<f64> = match func_arg {
            Value::Function(_) => {
                let result = call(func_arg, vec![x_value])?;
                match result {
                    Value::Number(Number::Real(value)) => vec![value],
                    Value::Number(Number::Complex(_)) => {
                        return Err(ValueError::TypeMismatch {
                            expected: "a real value",
                            found: ValueKind::Number,
                        });
                    }
                    Value::Quantity(_) => return Err(ValueError::DimensionMismatch),
                    Value::Vector(items) => {
                        let mut vals = Vec::with_capacity(items.len());
                        for item in items {
                            vals.push(value_to_f64(&item)?);
                        }
                        vals
                    }
                    other => {
                        return Err(ValueError::TypeMismatch {
                            expected: "a scalar or vector function result",
                            found: other.kind(),
                        });
                    }
                }
            }
            Value::Vector(functions) => {
                let mut vals = Vec::with_capacity(functions.len());
                for function in functions {
                    match function {
                        Value::Function(_) => {
                            let result = call(function, vec![x_value.clone()])?;
                            vals.push(value_to_f64(&result)?);
                        }
                        other => {
                            return Err(ValueError::TypeMismatch {
                                expected: "a function",
                                found: other.kind(),
                            });
                        }
                    }
                }
                vals
            }
            other => {
                return Err(ValueError::TypeMismatch {
                    expected: "a function",
                    found: other.kind(),
                });
            }
        };
        if basis_values.is_empty() {
            return Err(ValueError::InvalidArgument(
                "basis function returned no values".into(),
            ));
        }
        match columns {
            None => columns = Some(basis_values.len()),
            Some(expected) if expected != basis_values.len() => {
                return Err(ValueError::InvalidArgument(
                    "basis functions returned inconsistent lengths".into(),
                ));
            }
            Some(_) => {}
        }
        matrix.push(basis_values);
    }
    let coeffs = least_squares(&matrix, &vy)?;
    if coeffs.len() == 1 {
        Number::real(coeffs[0]).map(Value::Number)
    } else {
        real_vector_value(coeffs)
    }
}

// ---------------------------------------------------------------------------
// Smoothing and localized regression
// ---------------------------------------------------------------------------

fn builtin_ksmooth(args: &[Value]) -> Result<Value, ValueError> {
    let (vx_arg, vy_arg, bw_arg) = match args {
        [vx, vy, b] => (vx, vy, b),
        _ => return Err(wrong_arity("ksmooth", "3", args.len())),
    };
    let vx = real_vector(vx_arg, "a real vector")?;
    let vy = real_vector(vy_arg, "a real vector")?;
    same_length(&vx, &vy)?;
    if vx.windows(2).any(|pair| pair[0] >= pair[1]) {
        return Err(ValueError::InvalidArgument(
            "x values must be in ascending order".into(),
        ));
    }
    let bw = real_scalar(bw_arg, "a real number")?;
    if bw <= 0.0 {
        return Err(ValueError::InvalidArgument(
            "bandwidth must be positive".into(),
        ));
    }
    let mut out = Vec::with_capacity(vy.len());
    let scale = 0.37_f64;
    let norm = (2.0 * std::f64::consts::PI).sqrt() * scale;
    for &xi in &vx {
        let mut weighted_sum = 0.0;
        let mut weight_sum = 0.0;
        for (&xj, &yj) in vx.iter().zip(vy.iter()) {
            let t = (xi - xj) / bw;
            let weight = (-0.5 * (t / scale).powi(2)).exp() / norm;
            weighted_sum += weight * yj;
            weight_sum += weight;
        }
        if weight_sum == 0.0 {
            return Err(ValueError::NonFiniteResult);
        }
        out.push(weighted_sum / weight_sum);
    }
    real_vector_value(out)
}

fn median_of(values: &mut [f64]) -> f64 {
    values.sort_by(|a, b| a.total_cmp(b));
    let n = values.len();
    if n % 2 == 1 {
        values[n / 2]
    } else {
        0.5 * (values[n / 2 - 1] + values[n / 2])
    }
}

fn medsmooth_window(value: &Value) -> Result<usize, ValueError> {
    let width = real_integer(value)?;
    if width <= 0 {
        return Err(ValueError::InvalidArgument(
            "must be positive integer".into(),
        ));
    }
    if width % 2 == 0 {
        return Err(ValueError::InvalidArgument("must be odd integer".into()));
    }
    Ok(width as usize)
}

pub(crate) fn medsmooth_1d(values: &[f64], width: usize) -> Result<Vec<f64>, ValueError> {
    if width > values.len() {
        return Err(ValueError::InvalidArgument(
            "window width must be less than the length of the vector".into(),
        ));
    }
    let radius = width / 2;
    let mut out = Vec::with_capacity(values.len());
    for i in 0..values.len() {
        let start = i.saturating_sub(radius);
        let end = i.saturating_add(radius).saturating_add(1).min(values.len());
        let mut window = values[start..end].to_vec();
        out.push(median_of(&mut window));
    }
    Ok(out)
}

fn builtin_medsmooth(args: &[Value]) -> Result<Value, ValueError> {
    if args.is_empty() || args.len() > 3 {
        return Err(wrong_arity("medsmooth", "1, 2 or 3", args.len()));
    }
    let n = match args.get(1) {
        Some(value) => medsmooth_window(value)?,
        None => 3,
    };
    match &args[0] {
        Value::Vector(items) => {
            let mut values = Vec::with_capacity(items.len());
            for item in items {
                values.push(real_scalar(item, "a real number")?);
            }
            if values.is_empty() {
                return Err(ValueError::InvalidArgument(
                    "vector must not be empty".into(),
                ));
            }
            let out = medsmooth_1d(&values, n)?;
            real_vector_value(out)
        }
        Value::Matrix(matrix) => {
            let values: Result<Vec<f64>, ValueError> = matrix
                .data
                .iter()
                .map(|item| real_scalar(item, "a real number"))
                .collect();
            let values = values?;
            let m = match args.get(2) {
                Some(value) => medsmooth_window(value)?,
                None => n,
            };
            if matrix.cols == 1 {
                // A one-column matrix is treated as a vector by Mathcad.
                let out = medsmooth_1d(&values, n)?;
                let data: Result<Vec<Value>, ValueError> = out
                    .into_iter()
                    .map(|value| Number::real(value).map(Value::Number))
                    .collect();
                return Value::matrix(matrix.rows, matrix.cols, data?);
            }
            if n > matrix.rows {
                return Err(ValueError::InvalidArgument(
                    "window hight must be less than the rows of the matrix".into(),
                ));
            }
            if m > matrix.cols {
                return Err(ValueError::InvalidArgument(
                    "window width must be less than the cols of the matrix".into(),
                ));
            }
            let row_radius = n / 2;
            let col_radius = m / 2;
            let mut out = vec![0.0; matrix.rows * matrix.cols];
            for r in 0..matrix.rows {
                let r0 = r.saturating_sub(row_radius);
                let r1 = r
                    .saturating_add(row_radius)
                    .min(matrix.rows.saturating_sub(1));
                for c in 0..matrix.cols {
                    let c0 = c.saturating_sub(col_radius);
                    let c1 = c
                        .saturating_add(col_radius)
                        .min(matrix.cols.saturating_sub(1));
                    let mut window = Vec::new();
                    for rr in r0..=r1 {
                        for cc in c0..=c1 {
                            window.push(values[rr * matrix.cols + cc]);
                        }
                    }
                    out[r * matrix.cols + c] = median_of(&mut window);
                }
            }
            let values: Result<Vec<Value>, ValueError> = out
                .into_iter()
                .map(|value| Number::real(value).map(Value::Number))
                .collect();
            Value::matrix(matrix.rows, matrix.cols, values?)
        }
        other => Err(ValueError::TypeMismatch {
            expected: "a scalar matrix",
            found: other.kind(),
        }),
    }
}

fn linear_fit_at(xs: &[f64], ys: &[f64], weights: Option<&[f64]>, x: f64) -> Option<f64> {
    let n = xs.len();
    if n == 0 {
        return None;
    }
    let mut sw = 0.0;
    let mut swx = 0.0;
    let mut swy = 0.0;
    let mut swxx = 0.0;
    let mut swxy = 0.0;
    for i in 0..n {
        let w = weights.map_or(1.0, |w| w[i]);
        if w <= 0.0 {
            continue;
        }
        let xi = xs[i];
        let yi = ys[i];
        sw += w;
        swx += w * xi;
        swy += w * yi;
        swxx += w * xi * xi;
        swxy += w * xi * yi;
    }
    if sw <= 0.0 {
        return None;
    }
    let det = sw * swxx - swx * swx;
    if det.abs() <= 1e-14 * (sw * swxx).max(1.0) {
        return Some(swy / sw);
    }
    let b = (sw * swxy - swx * swy) / det;
    let a = (swy - b * swx) / sw;
    Some(a + b * x)
}

fn builtin_supsmooth(args: &[Value]) -> Result<Value, ValueError> {
    let (vx_arg, vy_arg) = match args {
        [vx, vy] => (vx, vy),
        _ => return Err(wrong_arity("supsmooth", "2", args.len())),
    };
    let vx = real_vector(vx_arg, "a real vector")?;
    let vy = real_vector(vy_arg, "a real vector")?;
    same_length(&vx, &vy)?;
    let n = vx.len();
    if n < 3 {
        return Err(ValueError::InvalidArgument(
            "at least three data points are required".into(),
        ));
    }
    if vx.windows(2).any(|pair| pair[0] >= pair[1]) {
        return Err(ValueError::InvalidArgument(
            "x values must be strictly ascending".into(),
        ));
    }
    let max_radius = (n - 1).min(20);
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        let mut best_radius = 1usize;
        let mut best_error = f64::INFINITY;
        let mut best_value = vy[i];
        for radius in 1..=max_radius {
            let start = i.saturating_sub(radius);
            let end = (i + radius + 1).min(n);
            if end - start < 3 {
                continue;
            }
            // Leave-one-out cross validation.
            let mut xs_cv = Vec::with_capacity(end - start - 1);
            let mut ys_cv = Vec::with_capacity(end - start - 1);
            for j in start..end {
                if j != i {
                    xs_cv.push(vx[j]);
                    ys_cv.push(vy[j]);
                }
            }
            let Some(predicted) = linear_fit_at(&xs_cv, &ys_cv, None, vx[i]) else {
                continue;
            };
            let error = (predicted - vy[i]).abs();
            if error < best_error {
                best_error = error;
                best_radius = radius;
                let fitted = linear_fit_at(&vx[start..end], &vy[start..end], None, vx[i]);
                if let Some(value) = fitted {
                    best_value = value;
                }
            }
        }
        let start = i.saturating_sub(best_radius);
        let end = (i + best_radius + 1).min(n);
        if let Some(value) = linear_fit_at(&vx[start..end], &vy[start..end], None, vx[i]) {
            best_value = value;
        }
        out.push(best_value);
    }
    real_vector_value(out)
}

fn builtin_loess(args: &[Value]) -> Result<Value, ValueError> {
    let (vx_arg, vy_arg, span_arg) = match args {
        [vx, vy, span] => (vx, vy, span),
        _ => return Err(wrong_arity("loess", "3", args.len())),
    };
    let vx = real_vector(vx_arg, "a real vector")?;
    let vy = real_vector(vy_arg, "a real vector")?;
    same_length(&vx, &vy)?;
    let span = real_scalar(span_arg, "a real number")?;
    if span <= 0.0 {
        return Err(ValueError::InvalidArgument("must be positive".into()));
    }
    if vx.len() < 4 {
        return Err(ValueError::InvalidArgument(
            "must have more than three observations".into(),
        ));
    }
    let mut vs = vec![0.0; vx.len() + 3];
    vs[0] = 1.0; // loess descriptor tag
    vs[1] = span;
    real_vector_value(vs)
}

fn loess_eval(vx: &[f64], vy: &[f64], span: f64, x: f64) -> Result<f64, ValueError> {
    let n = vx.len();
    let min_x = vx.iter().cloned().fold(f64::INFINITY, f64::min);
    let max_x = vx.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
    if x < min_x || x > max_x {
        return Err(ValueError::InvalidArgument(
            "loess cannot extrapolate".into(),
        ));
    }
    if n == 1 {
        return Ok(vy[0]);
    }
    let wanted = ((span * n as f64).ceil() as usize).clamp(1, n);
    let k = wanted.max(3.min(n));
    let mut order: Vec<usize> = (0..n).collect();
    order.sort_by(|&a, &b| {
        (vx[a] - x)
            .abs()
            .total_cmp(&(vx[b] - x).abs())
            .then(a.cmp(&b))
    });
    let selected = &order[..k];
    let max_dist = selected
        .iter()
        .map(|&i| (vx[i] - x).abs())
        .fold(0.0, f64::max);
    let mut xs = Vec::with_capacity(k);
    let mut ys = Vec::with_capacity(k);
    let mut ws = Vec::with_capacity(k);
    for &i in selected {
        let dx = vx[i] - x;
        let dist = dx.abs();
        let ratio = if max_dist > 0.0 {
            (dist / max_dist).min(1.0)
        } else {
            0.0
        };
        let weight = (1.0 - ratio.powi(3)).powi(3);
        xs.push(dx);
        ys.push(vy[i]);
        ws.push(weight);
    }
    // Weighted quadratic fit y = c0 + c1*dx + c2*dx^2.
    let mut m = vec![vec![0.0; 3]; 3];
    let mut rhs = vec![0.0; 3];
    for i in 0..k {
        let w = ws[i];
        if w <= 0.0 {
            continue;
        }
        let basis = [1.0, xs[i], xs[i] * xs[i]];
        for r in 0..3 {
            rhs[r] += w * basis[r] * ys[i];
            for c in 0..3 {
                m[r][c] += w * basis[r] * basis[c];
            }
        }
    }
    if let Ok(coeff) = solve_dense(&m, &rhs) {
        return Ok(coeff[0]);
    }
    // Fallback to weighted linear fit.
    let mut m2 = vec![vec![0.0; 2]; 2];
    let mut rhs2 = vec![0.0; 2];
    for i in 0..k {
        let w = ws[i];
        if w <= 0.0 {
            continue;
        }
        let basis = [1.0, xs[i]];
        for r in 0..2 {
            rhs2[r] += w * basis[r] * ys[i];
            for c in 0..2 {
                m2[r][c] += w * basis[r] * basis[c];
            }
        }
    }
    if let Ok(coeff) = solve_dense(&m2, &rhs2) {
        return Ok(coeff[0]);
    }
    let weight_sum: f64 = ws.iter().sum();
    if weight_sum <= 0.0 {
        return Err(ValueError::NonFiniteResult);
    }
    let weighted: f64 = ws.iter().zip(ys.iter()).map(|(w, y)| w * y).sum();
    Ok(weighted / weight_sum)
}
