//! Poisson's equation on a square grid (`relax`, `multigrid`).
//!
//! Both follow the methods of Mathcad Prime: successive over-relaxation with
//! Chebyshev acceleration for general five-point equations, and full multigrid
//! for `∇²u = M` on the unit square with zero boundaries. See Press et al.,
//! "Numerical Recipes", chapter "Relaxation methods for boundary value
//! problems", for both algorithms.

use mathcrab_units::Dimension;

use crate::error::ValueError;
use crate::value::Value;

use super::{ScalarMeta, value_from_real};

/// Sweeps after which relaxation gives up.
const MAX_SWEEPS: usize = 100_000;

/// Factor by which relaxation reduces the first residual.
const REDUCTION: f64 = 1e-12;

fn invalid_argument(message: impl Into<String>) -> ValueError {
    ValueError::InvalidArgument(message.into())
}

/// A square grid of SI magnitudes that share one unit.
struct Grid {
    n: usize,
    data: Vec<f64>,
    meta: ScalarMeta,
}

impl Grid {
    fn parse(value: &Value, name: &str) -> Result<Self, ValueError> {
        let Value::Matrix(matrix) = value else {
            return Err(ValueError::TypeMismatch {
                expected: "a square matrix",
                found: value.kind(),
            });
        };
        if matrix.rows != matrix.cols {
            return Err(invalid_argument(format!("{name} must be a square matrix")));
        }
        let mut data = Vec::with_capacity(matrix.data.len());
        let mut unit: Option<ScalarMeta> = None;
        for entry in &matrix.data {
            let (number, meta) = ScalarMeta::from_value(entry, "a real matrix")?;
            // Plain zeros go with every unit.
            if number != 0.0 || !meta.dim.is_dimensionless() {
                match &unit {
                    Some(unit) if unit.dim != meta.dim => {
                        return Err(ValueError::DimensionMismatch);
                    }
                    Some(_) => {}
                    None => unit = Some(meta),
                }
            }
            data.push(number);
        }
        Ok(Self {
            n: matrix.rows,
            data,
            meta: unit.unwrap_or(ScalarMeta {
                dim: Dimension::DIMENSIONLESS,
                display: None,
            }),
        })
    }

    fn is_zero(&self) -> bool {
        self.data.iter().all(|value| *value == 0.0)
    }
}

fn grid_value(n: usize, data: &[f64], unit: &ScalarMeta) -> Result<Value, ValueError> {
    let cells = data
        .iter()
        .map(|value| value_from_real(*value, unit.dim, unit.display.clone()))
        .collect::<Result<_, _>>()?;
    Value::matrix(n, n, cells)
}

/// Solve the five-point equations
/// `a u[i+1,j] + b u[i-1,j] + c u[i,j+1] + d u[i,j-1] + e u[i,j] = f` for the
/// inner points of `u`, whose edges hold the boundary values.
///
/// `radius` is the spectral radius of the Jacobi iteration, between 0 and 1.
pub fn relax(
    coefficients: [&Value; 5],
    f: &Value,
    u: &Value,
    radius: f64,
) -> Result<Value, ValueError> {
    let [a, b, c, d, e] = coefficients;
    let mut grids = Vec::with_capacity(5);
    for (value, name) in [a, b, c, d, e].into_iter().zip(["A", "B", "C", "D", "E"]) {
        grids.push(Grid::parse(value, name)?);
    }
    let (f, u) = (Grid::parse(f, "F")?, Grid::parse(u, "U")?);
    let n = u.n;
    if grids.iter().chain([&f]).any(|grid| grid.n != n) {
        return Err(invalid_argument(
            "the matrices of relax must all have the same size",
        ));
    }
    if n < 3 {
        return Err(invalid_argument("relax needs at least 3 rows"));
    }
    if !(radius > 0.0 && radius <= 1.0) {
        return Err(invalid_argument(
            "the spectral radius of relax must be greater than 0 and at most 1",
        ));
    }
    let factor = grids[0].meta.dim;
    if grids
        .iter()
        .any(|grid| !grid.is_zero() && grid.meta.dim != factor)
    {
        return Err(ValueError::DimensionMismatch);
    }
    // The equations give the unit of a field that starts out as zero.
    let source = f
        .meta
        .dim
        .checked_div(factor)
        .ok_or(ValueError::DimensionMismatch)?;
    let unit = if u.is_zero() && u.meta.dim.is_dimensionless() && !f.is_zero() {
        ScalarMeta {
            dim: source,
            display: None,
        }
    } else {
        if !f.is_zero() && source != u.meta.dim {
            return Err(ValueError::DimensionMismatch);
        }
        u.meta
    };
    let mut field = u.data;
    let [a, b, c, d, e] = std::array::from_fn(|index| grids[index].data.as_slice());
    let inner = || (1..n - 1).flat_map(move |row| (1..n - 1).map(move |col| row * n + col));
    if inner().any(|cell| e[cell] == 0.0) {
        return Err(ValueError::DivisionByZero);
    }
    let residual = |field: &[f64], cell: usize| {
        a[cell] * field[cell + n]
            + b[cell] * field[cell - n]
            + c[cell] * field[cell + 1]
            + d[cell] * field[cell - 1]
            + e[cell] * field[cell]
            - f.data[cell]
    };
    let first: f64 = inner().map(|cell| residual(&field, cell).abs()).sum();
    let mut omega = 1.0;
    let mut smallest = f64::INFINITY;
    let mut stalled = 0usize;
    for sweep in 0..MAX_SWEEPS {
        let mut total = 0.0;
        for color in 0..2 {
            for row in 1..n - 1 {
                for col in (1 + (row + color) % 2..n - 1).step_by(2) {
                    let cell = row * n + col;
                    let rest = residual(&field, cell);
                    total += rest.abs();
                    field[cell] -= omega * rest / e[cell];
                }
            }
            omega = if sweep == 0 && color == 0 {
                1.0 / (1.0 - 0.5 * radius * radius)
            } else {
                1.0 / (1.0 - 0.25 * radius * radius * omega)
            };
        }
        if !total.is_finite() {
            break;
        }
        // Rounding may keep the residual just above the goal.
        if total < 0.5 * smallest {
            smallest = total;
            stalled = 0;
        } else {
            stalled += 1;
        }
        if total <= REDUCTION * first || (stalled > 200 && smallest <= 1e-8 * first) {
            return grid_value(n, &field, &unit);
        }
    }
    Err(invalid_argument(
        "relax does not converge; try a smaller spectral radius",
    ))
}

/// Solve `∇²u = M` on the unit square with `u = 0` on its edges, using
/// `cycles` multigrid cycles per grid size.
pub fn multigrid(source: &Value, cycles: usize) -> Result<Value, ValueError> {
    let source = Grid::parse(source, "M")?;
    let n = source.n;
    if n < 4 {
        return Err(invalid_argument("multigrid needs at least 5 rows"));
    }
    if !(n - 1).is_power_of_two() {
        return Err(invalid_argument(
            "the number of rows for multigrid must be one more than a power of 2",
        ));
    }
    // Right-hand sides from the given grid down to 3 x 3.
    let mut sources = vec![source.data];
    let mut size = n;
    while size > 3 {
        sources.push(restrict(&sources[sources.len() - 1], size));
        size = size / 2 + 1;
    }
    sources.reverse();
    let mut field = coarsest(&sources[0]);
    for level in &sources[1..] {
        field = prolong(&field, size);
        size = 2 * size - 1;
        for _ in 0..cycles {
            cycle(&mut field, level, size);
        }
    }
    grid_value(n, &field, &source.meta)
}

/// Exact solution on the 3 x 3 grid with its single inner point.
fn coarsest(source: &[f64]) -> Vec<f64> {
    let mut field = vec![0.0; 9];
    field[4] = -0.25 * 0.25 * source[4];
    field
}

/// One V-cycle with a red-black sweep before and after the coarse correction.
fn cycle(field: &mut [f64], source: &[f64], n: usize) {
    if n == 3 {
        field.copy_from_slice(&coarsest(source));
        return;
    }
    smooth(field, source, n);
    let spacing = ((n - 1) * (n - 1)) as f64;
    let mut residual = vec![0.0; n * n];
    for row in 1..n - 1 {
        for col in 1..n - 1 {
            let cell = row * n + col;
            residual[cell] =
                source[cell] - spacing * (neighbors(field, cell, n) - 4.0 * field[cell]);
        }
    }
    let coarse_size = n / 2 + 1;
    let coarse_source = restrict(&residual, n);
    let mut correction = vec![0.0; coarse_size * coarse_size];
    cycle(&mut correction, &coarse_source, coarse_size);
    for (slot, change) in field.iter_mut().zip(prolong(&correction, coarse_size)) {
        *slot += change;
    }
    smooth(field, source, n);
}

fn neighbors(field: &[f64], cell: usize, n: usize) -> f64 {
    field[cell - n] + field[cell + n] + field[cell - 1] + field[cell + 1]
}

/// Red-black Gauss-Seidel sweep.
fn smooth(field: &mut [f64], source: &[f64], n: usize) {
    let area = 1.0 / ((n - 1) * (n - 1)) as f64;
    for color in 0..2 {
        for row in 1..n - 1 {
            for col in (1 + (row + color + 1) % 2..n - 1).step_by(2) {
                let cell = row * n + col;
                field[cell] = 0.25 * (neighbors(field, cell, n) - area * source[cell]);
            }
        }
    }
}

/// Half-weighted restriction to the grid with every second point.
fn restrict(fine: &[f64], n: usize) -> Vec<f64> {
    let size = n / 2 + 1;
    let mut coarse = vec![0.0; size * size];
    for row in 0..size {
        for col in 0..size {
            let cell = 2 * row * n + 2 * col;
            let edge = row == 0 || col == 0 || row == size - 1 || col == size - 1;
            coarse[row * size + col] = if edge {
                fine[cell]
            } else {
                0.5 * fine[cell] + 0.125 * neighbors(fine, cell, n)
            };
        }
    }
    coarse
}

/// Bilinear interpolation to the grid with twice as many cells.
fn prolong(coarse: &[f64], n: usize) -> Vec<f64> {
    let size = 2 * n - 1;
    let mut fine = vec![0.0; size * size];
    for row in 0..size {
        for col in 0..size {
            let (top, left) = (row / 2, col / 2);
            let (bottom, right) = (row.div_ceil(2), col.div_ceil(2));
            fine[row * size + col] = 0.25
                * (coarse[top * n + left]
                    + coarse[top * n + right]
                    + coarse[bottom * n + left]
                    + coarse[bottom * n + right]);
        }
    }
    fine
}
