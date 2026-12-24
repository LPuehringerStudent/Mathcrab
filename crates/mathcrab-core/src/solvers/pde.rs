//! Partial differential equations in one space dimension and time (`numol`,
//! `Pdesolve`), solved with the numerical method of lines.
//!
//! The space interval becomes a line of equally spaced points on which the
//! derivatives by `x` are finite differences of fourth order. That leaves one
//! ordinary differential equation per point and unknown, coupled to its
//! neighbours only. Radau IIA of order 5 integrates them over time: it copes
//! with the stiffness of diffusion, does not amplify waves, and also handles
//! algebraic equations and given boundary values, which appear as equations
//! without a time derivative.

use mathcrab_units::Dimension;

use crate::error::ValueError;
use crate::linalg::MAX_MATRIX_LEN;
use crate::value::Value;

use super::banded::Factors;
use super::ode::{parse_plain_vector, parse_state_value, radau_coefficients};
use super::solve_block::solve_linear;
use super::{MAX_ODE_STEPS, ScalarMeta, real_si, value_from_real};

/// Smallest number of points in space.
pub const MIN_SPACE_POINTS: usize = 6;

/// Points a finite difference reaches to either side at most.
const REACH: usize = 5;

/// Newton iterations per step.
const MAX_NEWTON_ITERATIONS: usize = 8;

fn invalid_argument(message: impl Into<String>) -> ValueError {
    ValueError::InvalidArgument(message.into())
}

/// Grid of a problem: the ends and the number of points in space and time.
#[derive(Debug, Clone, Copy)]
pub struct PdeGrid<'a> {
    /// Vector with the first and the last position.
    pub space: &'a Value,
    /// Number of positions.
    pub space_points: usize,
    /// Vector with the first and the last time.
    pub time: &'a Value,
    /// Number of times.
    pub time_points: usize,
}

/// What is known about one unknown at one end of the space interval.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Edge {
    /// Nothing; the equation itself holds there.
    Free,
    /// The value is given.
    Value,
    /// The derivative by `x` is given.
    Slope,
}

/// Weighted sum over neighbouring points that approximates a derivative.
struct Stencil {
    first: usize,
    weights: Vec<f64>,
    /// Weight of the given derivative at the edge.
    slope: f64,
}

impl Stencil {
    /// Approximate the derivative of `order` at `point` from `count` points
    /// starting at `first`, and from the slope at `point` when `with_slope`.
    ///
    /// The weights make the formula exact for polynomials.
    fn new(
        point: usize,
        first: usize,
        count: usize,
        order: i32,
        dx: f64,
        with_slope: bool,
    ) -> Self {
        let size = count + usize::from(with_slope);
        let mut rows = Vec::with_capacity(size);
        let mut moments = Vec::with_capacity(size);
        for power in 0..size as i32 {
            let mut row: Vec<f64> = (0..count)
                .map(|index| ((first + index) as f64 - point as f64).powi(power))
                .collect();
            if with_slope {
                row.push(if power == 1 { 1.0 } else { 0.0 });
            }
            rows.push(row);
            moments.push(match power == order {
                true => f64::from(order),
                false => 0.0,
            });
        }
        // The points differ, so the system always has a solution.
        let mut weights = solve_linear(rows, moments).unwrap_or_else(|| vec![0.0; size]);
        let slope = if with_slope {
            weights.pop().unwrap_or(0.0) * dx.powi(1 - order)
        } else {
            0.0
        };
        for weight in &mut weights {
            *weight *= dx.powi(-order);
        }
        Self {
            first,
            weights,
            slope,
        }
    }

    /// Apply to the unknown `which` of `unknowns` interleaved ones.
    fn apply(&self, state: &[f64], unknowns: usize, which: usize, slope: f64) -> f64 {
        let start = self.first * unknowns + which;
        self.weights
            .iter()
            .zip(state[start..].iter().step_by(unknowns))
            .map(|(weight, value)| weight * value)
            .sum::<f64>()
            + self.slope * slope
    }
}

/// Position, time, and the unknowns with their two derivatives by `x`.
pub(crate) struct Point<'a> {
    pub x: f64,
    pub t: f64,
    pub u: &'a [f64],
    pub ux: &'a [f64],
    pub uxx: &'a [f64],
}

/// Right-hand side: time derivatives, then residuals of algebraic equations.
type RightHandSide<'a> = dyn FnMut(&Point<'_>, &mut [f64]) -> Result<(), ValueError> + 'a;

/// Given values at the left and the right end for a time. They may depend on
/// the unknowns at both ends, the second argument.
type EdgeValues<'a> = dyn FnMut(f64, [&[f64]; 2], &mut [[f64; 2]]) -> Result<(), ValueError> + 'a;

/// A system on a line of points, in SI magnitudes.
pub(crate) struct LineProblem<'a> {
    pub space: (f64, f64),
    pub points: usize,
    pub time: (f64, f64),
    pub times: usize,
    /// Which equations have a time derivative.
    pub dynamic: Vec<bool>,
    /// What is known at the left and the right end, per unknown.
    pub edges: Vec<[Edge; 2]>,
    /// Unknowns at every point, one point after the other.
    pub initial: Vec<f64>,
    pub rhs: Box<RightHandSide<'a>>,
    pub edge_values: Box<EdgeValues<'a>>,
    pub tol: f64,
}

/// Everything that stays the same while a [`LineProblem`] is solved.
struct Lines<'a, 'b> {
    problem: &'b mut LineProblem<'a>,
    unknowns: usize,
    dx: f64,
    first: Vec<Stencil>,
    second: Vec<Stencil>,
    /// Second derivative at either end when the slope there is given.
    second_with_slope: [Stencil; 2],
    mass: Vec<f64>,
    given: Vec<[f64; 2]>,
    ux: Vec<f64>,
    uxx: Vec<f64>,
}

impl<'a, 'b> Lines<'a, 'b> {
    fn new(problem: &'b mut LineProblem<'a>) -> Self {
        let (points, unknowns) = (problem.points, problem.edges.len());
        let dx = (problem.space.1 - problem.space.0) / (points - 1) as f64;
        let first = (0..points)
            .map(|point| {
                let first = point.saturating_sub(2).min(points - 5);
                Stencil::new(point, first, 5, 1, dx, false)
            })
            .collect();
        let second = (0..points)
            .map(|point| {
                if (2..points - 2).contains(&point) {
                    Stencil::new(point, point - 2, 5, 2, dx, false)
                } else {
                    // One-sided formulas need a sixth point for the same order.
                    let first = if point < 2 { 0 } else { points - 6 };
                    Stencil::new(point, first, 6, 2, dx, false)
                }
            })
            .collect();
        let mut mass = vec![0.0; points * unknowns];
        for (index, slot) in mass.iter_mut().enumerate() {
            let (point, which) = (index / unknowns, index % unknowns);
            let given = |side: usize| problem.edges[which][side] == Edge::Value;
            let fixed = (point == 0 && given(0)) || (point == points - 1 && given(1));
            if problem.dynamic[which] && !fixed {
                *slot = 1.0;
            }
        }
        Self {
            unknowns,
            dx,
            first,
            second,
            second_with_slope: [
                Stencil::new(0, 0, 5, 2, dx, true),
                Stencil::new(points - 1, points - 5, 5, 2, dx, true),
            ],
            mass,
            given: vec![[0.0; 2]; unknowns],
            ux: vec![0.0; unknowns],
            uxx: vec![0.0; unknowns],
            problem,
        }
    }

    /// Fetch the given values at both ends for time `t`.
    fn update_edges(&mut self, t: f64, state: &[f64]) -> Result<(), ValueError> {
        let ends = [
            &state[..self.unknowns],
            &state[state.len() - self.unknowns..],
        ];
        (self.problem.edge_values)(t, ends, &mut self.given)
    }

    /// Evaluate all equations at time `t` into `out`.
    fn eval(&mut self, t: f64, state: &[f64], out: &mut [f64]) -> Result<(), ValueError> {
        self.update_edges(t, state)?;
        let (unknowns, last) = (self.unknowns, self.problem.points - 1);
        for (point, out) in out.chunks_exact_mut(unknowns).enumerate() {
            let side = match point {
                0 => Some(0),
                _ if point == last => Some(1),
                _ => None,
            };
            let known = |which: usize, edges: &[[Edge; 2]]| match side {
                Some(side) => (edges[which][side], side),
                None => (Edge::Free, 0),
            };
            for which in 0..unknowns {
                let (ux, uxx) = match known(which, &self.problem.edges) {
                    (Edge::Slope, side) => {
                        let slope = self.given[which][side];
                        let stencil = &self.second_with_slope[side];
                        (slope, stencil.apply(state, unknowns, which, slope))
                    }
                    _ => (
                        self.first[point].apply(state, unknowns, which, 0.0),
                        self.second[point].apply(state, unknowns, which, 0.0),
                    ),
                };
                self.ux[which] = ux;
                self.uxx[which] = uxx;
            }
            let u = &state[point * unknowns..(point + 1) * unknowns];
            let place = Point {
                x: self.problem.space.0 + self.dx * point as f64,
                t,
                u,
                ux: &self.ux,
                uxx: &self.uxx,
            };
            (self.problem.rhs)(&place, out)?;
            for (which, slot) in out.iter_mut().enumerate() {
                if let (Edge::Value, side) = known(which, &self.problem.edges) {
                    *slot = self.given[which][side] - u[which];
                }
            }
            if out.iter().any(|value| !value.is_finite()) {
                return Err(ValueError::NonFiniteResult);
            }
        }
        Ok(())
    }
}

/// Buffers of the Radau IIA integration.
struct Radau {
    a: [[f64; 3]; 3],
    c: [f64; 3],
    band: usize,
    jacobian: Vec<f64>,
    /// Factors for whole and for half steps, with the step they belong to.
    matrices: [(Factors, Option<f64>); 2],
    weights: Vec<f64>,
    /// Slowest Newton iteration since the last Jacobian.
    iterations: usize,
}

impl Radau {
    /// Jacobian by differences. Columns too far apart to share a row are
    /// found with one evaluation.
    fn update_jacobian(
        &mut self,
        lines: &mut Lines<'_, '_>,
        t: f64,
        y: &[f64],
    ) -> Result<(), ValueError> {
        let size = y.len();
        let mut base = vec![0.0; size];
        lines.eval(t, y, &mut base)?;
        let mut trial = y.to_vec();
        let mut changed = vec![0.0; size];
        self.jacobian.fill(0.0);
        for first in 0..(2 * self.band + 1).min(size) {
            let columns = (first..size).step_by(2 * self.band + 1);
            for col in columns.clone() {
                let width = (f64::EPSILON.sqrt() * y[col].abs()).max(0.1 / self.weights[col]);
                trial[col] = y[col] + width;
            }
            lines.eval(t, &trial, &mut changed)?;
            for col in columns {
                let width = trial[col] - y[col];
                trial[col] = y[col];
                for row in col.saturating_sub(self.band)..(col + self.band + 1).min(size) {
                    self.jacobian[row * size + col] = (changed[row] - base[row]) / width;
                }
            }
        }
        for (_, step) in &mut self.matrices {
            *step = None;
        }
        self.iterations = 0;
        Ok(())
    }

    fn factor(&mut self, which: usize, mass: &[f64], h: f64) -> bool {
        let size = mass.len();
        let (matrix, step) = &mut self.matrices[which];
        if *step == Some(h) {
            return true;
        }
        matrix.lu.fill(0.0);
        for row in 0..size {
            for col in row.saturating_sub(self.band)..(row + self.band + 1).min(size) {
                let slope = h * self.jacobian[row * size + col];
                for (i, weights) in self.a.iter().enumerate() {
                    for (k, weight) in weights.iter().enumerate() {
                        let inertia = if row == col && i == k { mass[row] } else { 0.0 };
                        matrix.lu[(3 * row + i) * 3 * size + 3 * col + k] =
                            inertia - weight * slope;
                    }
                }
            }
        }
        *step = matrix.factor().then_some(h);
        step.is_some()
    }

    /// Advance `y` from `t` by `h` into `next`; false when Newton's method
    /// does not converge.
    fn step(
        &mut self,
        lines: &mut Lines<'_, '_>,
        which: usize,
        (t, y): (f64, &[f64]),
        h: f64,
        next: &mut [f64],
    ) -> Result<bool, ValueError> {
        let size = y.len();
        if !self.factor(which, &lines.mass, h) {
            return Ok(false);
        }
        // Stage values are interleaved, which keeps the matrix banded.
        let mut z = vec![0.0; 3 * size];
        let mut slopes = vec![vec![0.0; size]; 3];
        let mut state = vec![0.0; size];
        let mut delta = vec![0.0; 3 * size];
        let mut previous = f64::INFINITY;
        for iteration in 0..MAX_NEWTON_ITERATIONS {
            for (stage, slope) in slopes.iter_mut().enumerate() {
                for (index, slot) in state.iter_mut().enumerate() {
                    *slot = y[index] + z[3 * index + stage];
                }
                match lines.eval(t + self.c[stage] * h, &state, slope) {
                    Ok(()) => {}
                    Err(ValueError::NonFiniteResult) => return Ok(false),
                    Err(error) => return Err(error),
                }
            }
            for index in 0..size {
                for (i, weights) in self.a.iter().enumerate() {
                    let sum: f64 = weights.iter().zip(&slopes).map(|(w, f)| w * f[index]).sum();
                    delta[3 * index + i] = h * sum - lines.mass[index] * z[3 * index + i];
                }
            }
            if !self.matrices[which].0.solve(&mut delta) {
                return Ok(false);
            }
            let mut change = 0.0_f64;
            for (index, (slot, step)) in z.iter_mut().zip(&delta).enumerate() {
                *slot += step;
                change = change.max((step * self.weights[index / 3]).abs());
            }
            if !change.is_finite() || (iteration > 1 && change > previous) {
                return Ok(false);
            }
            if change <= 1e-3 {
                self.iterations = self.iterations.max(iteration + 1);
                for (index, slot) in next.iter_mut().enumerate() {
                    *slot = y[index] + z[3 * index + 2];
                }
                return Ok(true);
            }
            previous = change;
        }
        Ok(false)
    }
}

impl LineProblem<'_> {
    /// Integrate over time. Returns the unknowns at every point for each
    /// output time, in the order of [`LineProblem::initial`].
    pub(crate) fn solve(mut self) -> Result<Vec<Vec<f64>>, ValueError> {
        let (points, times, (t0, t1)) = (self.points, self.times, self.time);
        if points < MIN_SPACE_POINTS {
            return Err(invalid_argument(format!(
                "a partial differential equation needs at least {MIN_SPACE_POINTS} points in space"
            )));
        }
        let size = self.initial.len();
        if (3 * size).saturating_mul(3 * size) > 16 * MAX_MATRIX_LEN {
            return Err(invalid_argument("too many points in space"));
        }
        let rtol = self.tol.clamp(1e-10, 1e-5);
        let mut y = self.initial.clone();
        let mut lines = Lines::new(&mut self);
        let unknowns = lines.unknowns;
        // Size of every unknown over the whole line, for the tolerance.
        let mut scales = vec![0.0_f64; unknowns];
        let mut update_scales = |y: &[f64], weights: &mut [f64]| {
            for (index, value) in y.iter().enumerate() {
                let scale = &mut scales[index % unknowns];
                *scale = scale.max(value.abs());
            }
            let largest = scales.iter().fold(0.0_f64, |a, b| a.max(*b));
            for (index, weight) in weights.iter_mut().enumerate() {
                let own = scales[index % unknowns];
                let scale = if own > 0.0 { own } else { largest };
                *weight = 1.0 / (rtol * if scale > 0.0 { scale } else { 1.0 });
            }
        };
        let (a, c) = radau_coefficients();
        let band = ((REACH + 1) * unknowns - 1).min(size - 1);
        let factors = || (Factors::new(3 * size, Some(3 * band + 2)), None);
        let mut radau = Radau {
            a,
            c,
            band,
            jacobian: vec![0.0; size * size],
            matrices: [factors(), factors()],
            weights: vec![0.0; size],
            iterations: 0,
        };
        update_scales(&y, &mut radau.weights);
        let mut results = vec![y.clone()];
        let interval = (t1 - t0) / (times - 1) as f64;
        let mut h = interval * 1e-3;
        let mut t = t0;
        let [mut whole, mut half, mut two] = [y.clone(), y.clone(), y.clone()];
        let mut fresh = false;
        let mut steps = 0usize;
        for index in 1..times {
            let target = t0 + (t1 - t0) * index as f64 / (times - 1) as f64;
            let end_of = |t: f64| (target - t) <= 1e-12 * interval;
            while !end_of(t) {
                steps += 1;
                if steps > MAX_ODE_STEPS {
                    return Err(invalid_argument("the solver needs too many steps in time"));
                }
                let mut step = h.min(target - t);
                // Two equal steps instead of a tiny one at the end.
                if step < target - t && step > 0.5 * (target - t) {
                    step = 0.5 * (target - t);
                }
                if !fresh && (radau.iterations == 0 || radau.iterations > 3) {
                    radau.update_jacobian(&mut lines, t, &y)?;
                    fresh = true;
                }
                let middle = t + 0.5 * step;
                let done = radau.step(&mut lines, 0, (t, &y), step, &mut whole)?
                    && radau.step(&mut lines, 1, (t, &y), 0.5 * step, &mut half)?
                    && radau.step(&mut lines, 1, (middle, &half), 0.5 * step, &mut two)?;
                let error = if done {
                    let largest = two
                        .iter()
                        .zip(&whole)
                        .zip(&radau.weights)
                        .map(|((two, whole), weight)| ((two - whole) * weight).abs())
                        .fold(0.0, f64::max);
                    largest / 31.0
                } else {
                    f64::INFINITY
                };
                if error <= 1.0 {
                    t = if step == target - t { target } else { t + step };
                    std::mem::swap(&mut y, &mut two);
                    update_scales(&y, &mut radau.weights);
                    fresh = false;
                    let factor = (0.9 * error.powf(-0.2)).clamp(0.5, 4.0);
                    // A step cut short by an output time says little.
                    if factor < 1.0 || step * factor > h {
                        h = step * factor;
                    }
                } else {
                    if done {
                        h = step * (0.9 * error.powf(-0.2)).clamp(0.1, 0.8);
                    } else if fresh {
                        h = step * 0.25;
                    } else {
                        radau.iterations = 0;
                    }
                    if h <= 1e-13 * (t1 - t0) {
                        return Err(invalid_argument(
                            "the step in time became too small; the solution may have a \
                             singularity or need other boundary conditions",
                        ));
                    }
                }
            }
            results.push(y.clone());
        }
        Ok(results)
    }
}

/// Two ends in increasing order.
pub(crate) fn parse_interval(
    value: &Value,
    name: &str,
) -> Result<((f64, f64), ScalarMeta), ValueError> {
    let ends = parse_plain_vector(value, "a vector with two real numbers")?;
    let [(start, meta), (end, other)] = ends.as_slice() else {
        return Err(invalid_argument(format!(
            "the {name} interval must be a vector with 2 elements"
        )));
    };
    if meta.dim != other.dim {
        return Err(ValueError::DimensionMismatch);
    }
    if start >= end {
        return Err(invalid_argument(format!(
            "the first value of the {name} interval must be smaller than the second"
        )));
    }
    Ok(((*start, *end), meta.clone()))
}

/// Solve a system of partial differential equations (`numol`).
///
/// - `equations = (num_pde, num_pae)` counts the partial differential and the
///   algebraic equations.
/// - `rhs(x, t, u, ux, uxx)` returns `∂u/∂t` for the former and residuals that
///   have to be zero for the latter.
/// - `initial(x)` returns all unknowns at the first time.
/// - `edges(t)` returns a matrix with one row per equation: the condition at
///   the left end, the one at the right end, and `"D"` for given values, `"N"`
///   for given derivatives by `x`, or `"NA"` for none. A side without a
///   condition holds a string instead of a number.
///
/// The result has one row per position. The columns are the output times of
/// the first unknown, followed by those of the others.
pub fn numol_value<F, I, B>(
    grid: PdeGrid<'_>,
    equations: (usize, usize),
    mut rhs: F,
    mut initial: I,
    mut edges: B,
    tol: f64,
) -> Result<Value, ValueError>
where
    F: FnMut([Value; 5]) -> Result<Value, ValueError>,
    I: FnMut(Value) -> Result<Value, ValueError>,
    B: FnMut(Value) -> Result<Value, ValueError>,
{
    let (space, x_meta) = parse_interval(grid.space, "space")?;
    let (time, t_meta) = parse_interval(grid.time, "time")?;
    let (points, times) = (grid.space_points, grid.time_points);
    if points < MIN_SPACE_POINTS {
        return Err(invalid_argument(format!(
            "numol needs at least {MIN_SPACE_POINTS} points in space"
        )));
    }
    if times < 2 {
        return Err(invalid_argument("numol needs at least 2 points in time"));
    }
    let unknowns = equations.0 + equations.1;
    if unknowns == 0 {
        return Err(invalid_argument("numol needs at least one equation"));
    }
    if points.saturating_mul(times).saturating_mul(unknowns) > MAX_MATRIX_LEN {
        return Err(invalid_argument("the result of numol would be too large"));
    }
    let mut start = Vec::with_capacity(points * unknowns);
    let mut metas: Vec<ScalarMeta> = Vec::new();
    for point in 0..points {
        let x = space.0 + (space.1 - space.0) * point as f64 / (points - 1) as f64;
        let values = parse_state_value(&initial(x_meta.to_value(x)?)?, "a real scalar or vector")?;
        if values.len() != unknowns {
            return Err(invalid_argument(format!(
                "pinit must return {unknowns} value(s), got {}",
                values.len()
            )));
        }
        if point == 0 {
            metas = values.iter().map(|(_, meta)| meta.clone()).collect();
        } else if values
            .iter()
            .zip(&metas)
            .any(|((_, meta), first)| meta.dim != first.dim)
        {
            return Err(ValueError::DimensionMismatch);
        }
        start.extend(values.into_iter().map(|(number, _)| number));
    }
    let per = |by: Dimension| -> Result<Vec<Dimension>, ValueError> {
        metas
            .iter()
            .map(|meta| {
                meta.dim
                    .checked_div(by)
                    .ok_or(ValueError::DimensionMismatch)
            })
            .collect()
    };
    let slopes = per(x_meta.dim)?;
    let curvatures = slopes
        .iter()
        .map(|dim| {
            dim.checked_div(x_meta.dim)
                .ok_or(ValueError::DimensionMismatch)
        })
        .collect::<Result<Vec<_>, _>>()?;
    let rates = per(t_meta.dim)?;

    let kinds = parse_edge_kinds(&edges(t_meta.to_value(time.0)?)?, unknowns)?;
    let given = kinds.clone();
    let problem = LineProblem {
        space,
        points,
        time,
        times,
        dynamic: (0..unknowns).map(|index| index < equations.0).collect(),
        edges: kinds,
        initial: start,
        rhs: Box::new(|point, out| {
            let vector = |numbers: &[f64], dim: &dyn Fn(usize) -> Dimension| {
                let mut items = numbers
                    .iter()
                    .enumerate()
                    .map(|(index, number)| value_from_real(*number, dim(index), None))
                    .collect::<Result<Vec<_>, _>>()?;
                match items.len() {
                    1 => Ok(items.remove(0)),
                    _ => Value::vector(items),
                }
            };
            let result = rhs([
                x_meta.to_value(point.x)?,
                t_meta.to_value(point.t)?,
                vector(point.u, &|index| metas[index].dim)?,
                vector(point.ux, &|index| slopes[index])?,
                vector(point.uxx, &|index| curvatures[index])?,
            ])?;
            let values = parse_state_value(&result, "a real scalar or vector")?;
            if values.len() != out.len() {
                return Err(invalid_argument(format!(
                    "pde_func must return {} value(s), got {}",
                    out.len(),
                    values.len()
                )));
            }
            for (index, ((number, meta), slot)) in values.into_iter().zip(out).enumerate() {
                if index < equations.0 && number != 0.0 && meta.dim != rates[index] {
                    return Err(ValueError::DimensionMismatch);
                }
                *slot = number;
            }
            Ok(())
        }),
        edge_values: Box::new(|t, _, out| {
            if given.iter().flatten().all(|edge| *edge == Edge::Free) {
                return Ok(());
            }
            let table = edges(t_meta.to_value(t)?)?;
            let (cols, cells) = edge_table(&table).ok_or_else(invalid_edges)?;
            for (which, sides) in given.iter().enumerate() {
                for (side, edge) in sides.iter().enumerate() {
                    let dim = match edge {
                        Edge::Free => continue,
                        Edge::Value => metas[which].dim,
                        Edge::Slope => slopes[which],
                    };
                    let entry = cells.get(which * cols + side).ok_or_else(invalid_edges)?;
                    let (number, meta) = ScalarMeta::from_value(entry, "a real scalar")?;
                    if number != 0.0 && meta.dim != dim {
                        return Err(ValueError::DimensionMismatch);
                    }
                    out[which][side] = number;
                }
            }
            Ok(())
        }),
        tol,
    };
    let results = problem.solve()?;
    let mut cells = Vec::with_capacity(points * times * unknowns);
    for point in 0..points {
        for (which, meta) in metas.iter().enumerate() {
            for state in &results {
                cells.push(meta.to_value(state[point * unknowns + which])?);
            }
        }
    }
    Value::matrix(points, times * unknowns, cells)
}

fn invalid_edges() -> ValueError {
    invalid_argument(
        "bc_func must return a row [left, right, \"D\"], [left, right, \"N\"] or \
         [\"NA\", \"NA\", \"NA\"] for every equation",
    )
}

/// Columns and row-major cells of a boundary table. A single row is a vector.
fn edge_table(table: &Value) -> Option<(usize, &[Value])> {
    match table {
        Value::Matrix(matrix) if matrix.cols >= 3 => Some((matrix.cols, &matrix.data)),
        Value::Vector(items) if items.len() >= 3 => Some((items.len(), items)),
        _ => None,
    }
}

/// Read which conditions a boundary table holds.
fn parse_edge_kinds(table: &Value, unknowns: usize) -> Result<Vec<[Edge; 2]>, ValueError> {
    let mut edges = vec![[Edge::Free; 2]; unknowns];
    let (cols, cells) = edge_table(table).ok_or_else(invalid_edges)?;
    if cells.len() / cols > unknowns {
        return Err(invalid_edges());
    }
    for (row, sides) in cells.chunks_exact(cols).zip(&mut edges) {
        let Value::String(kind) = &row[2] else {
            return Err(invalid_edges());
        };
        let kind = match kind.as_str() {
            "D" => Edge::Value,
            "N" => Edge::Slope,
            "NA" => continue,
            _ => return Err(invalid_edges()),
        };
        for (cell, side) in row.iter().zip(sides) {
            match cell {
                Value::String(_) => {}
                other => {
                    real_si(other, "a real boundary value")?;
                    *side = kind;
                }
            }
        }
    }
    Ok(edges)
}
