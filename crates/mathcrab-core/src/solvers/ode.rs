//! Differential equation solvers aligned with Mathcad Prime 12 (`EfiDiffEQ`).
//!
//! All initial value solvers return a Mathcad matrix with `n + 1` rows:
//! column 0 contains the independent variable `x` and columns `1..=m` contain
//! the state components `y_i`. Dimensions and display units of `x` and every
//! state component are preserved.
//!
//! - [`rkfixed_value`]: classical 4th-order Runge-Kutta on a fixed grid.
//! - [`rkadapt_value`]: adaptive Dormand-Prince RK5(4) at requested output
//!   points.
//! - [`solve_ode`]: any [`OdeMethod`], including variable-order Adams and BDF
//!   methods with automatic selection, Bulirsch-Stoer extrapolation, and Radau
//!   with a mass matrix.
//! - [`stiffr_value`]: Rosenbrock method of order 4(3).
//! - [`statespace_value`]: linear systems `y' = A(t) y + B(t) u(t)`.
//! - [`radau_value`] / [`stiffb_value`]: L-stable Radau IIA (3-stage, order 5)
//!   implicit integration with simplified Newton iterations and step-doubling
//!   error estimation for stiff systems.
//! - [`sbval_value`], [`bvalfit_value`]: shooting methods for boundary value
//!   problems.
//! - [`odesolve_function`]: returns an interpolated callable [`Value::Function`]
//!   so users can evaluate `y(t)` directly.

use std::collections::HashMap;
use std::sync::Arc;

use crate::ast::Expr;
use crate::error::ValueError;
use crate::linalg::MAX_MATRIX_LEN;
use crate::value::{FunctionValue, Value};

use super::{MAX_ODE_STEPS, ScalarMeta, real_si};

mod boundary;
mod extrapolation;
mod multistep;
mod rosenbrock;

pub(crate) use boundary::shoot;
pub use boundary::{bvalfit_value, sbval_value};
use extrapolation::extrapolation_rows;
use multistep::{Family, multistep_rows};
use rosenbrock::rosenbrock_rows;

/// Numerical method selector used by `Odesolve` when an explicit method is
/// requested.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OdeMethod {
    /// Fixed-step 4th-order Runge-Kutta (`rkfixed`).
    RkFixed,
    /// Adaptive Dormand-Prince RK5(4) (`Rkadapt`).
    RkAdapt,
    /// Variable-order Adams method (`Adams`).
    Adams,
    /// Variable-order backward differentiation formulas (`BDF`).
    Bdf,
    /// Adams that changes to BDF where the system is stiff (`AdamsBDF`).
    AdamsBdf,
    /// Bulirsch-Stoer extrapolation (`Bulstoer`).
    Bulstoer,
    /// Implicit Radau IIA stiff solver (`Radau`).
    Radau,
    /// Implicit stiff solver using a caller-supplied Jacobian (`Stiffb`).
    Stiffb,
}

fn invalid_argument(message: impl Into<String>) -> ValueError {
    ValueError::InvalidArgument(message.into())
}

fn validate_n(n: usize) -> Result<(), ValueError> {
    if n == 0 {
        return Err(invalid_argument(
            "number of solution steps must be a positive integer",
        ));
    }
    if n > MAX_ODE_STEPS {
        return Err(invalid_argument(format!(
            "number of solution steps exceeds maximum of {MAX_ODE_STEPS}"
        )));
    }
    Ok(())
}

fn validate_output_size(n: usize, states: usize) -> Result<(), ValueError> {
    validate_n(n)?;
    let rows = n + 1;
    let cols = states + 1;
    let cells = rows
        .checked_mul(cols)
        .ok_or_else(|| invalid_argument("ODE output matrix size overflows"))?;
    if cells > MAX_MATRIX_LEN {
        return Err(invalid_argument(format!(
            "ODE output matrix exceeds maximum of {MAX_MATRIX_LEN} elements"
        )));
    }
    Ok(())
}

struct OdeInput {
    x0: f64,
    x1: f64,
    y0: Vec<f64>,
    x_meta: ScalarMeta,
    states: Vec<ScalarMeta>,
}

pub(super) fn parse_state_value(
    value: &Value,
    expected: &'static str,
) -> Result<Vec<(f64, ScalarMeta)>, ValueError> {
    match value {
        Value::Vector(items) => {
            if items.is_empty() {
                return Err(invalid_argument("ODE state vector must not be empty"));
            }
            items
                .iter()
                .map(|item| ScalarMeta::from_value(item, expected))
                .collect()
        }
        Value::Matrix(matrix) if matrix.rows == 1 || matrix.cols == 1 => {
            if matrix.data.is_empty() {
                return Err(invalid_argument("ODE state vector must not be empty"));
            }
            matrix
                .data
                .iter()
                .map(|item| ScalarMeta::from_value(item, expected))
                .collect()
        }
        Value::Number(_) | Value::Quantity(_) => Ok(vec![ScalarMeta::from_value(value, expected)?]),
        other => Err(ValueError::TypeMismatch {
            expected: "a real scalar or vector",
            found: other.kind(),
        }),
    }
}

fn parse_ode_input(y0: &Value, x0: &Value, x1: &Value) -> Result<OdeInput, ValueError> {
    let (x0_si, meta0) = ScalarMeta::from_value(x0, "a real scalar")?;
    let (x1_si, meta1) = ScalarMeta::from_value(x1, "a real scalar")?;
    if meta0.dim != meta1.dim {
        return Err(ValueError::DimensionMismatch);
    }
    if x0_si == x1_si {
        return Err(invalid_argument("ODE endpoint values cannot be the same"));
    }
    let parsed_state = parse_state_value(y0, "a real scalar or vector")?;
    let mut y0_si = Vec::with_capacity(parsed_state.len());
    let mut states = Vec::with_capacity(parsed_state.len());
    for (value, meta) in parsed_state {
        y0_si.push(value);
        states.push(meta);
    }
    Ok(OdeInput {
        x0: x0_si,
        x1: x1_si,
        y0: y0_si,
        x_meta: meta0,
        states,
    })
}

fn build_values(metas: &[ScalarMeta], values: &[f64]) -> Result<Vec<Value>, ValueError> {
    values
        .iter()
        .zip(metas)
        .map(|(&value, meta)| meta.to_value(value))
        .collect()
}

pub(super) fn parse_plain_vector(
    value: &Value,
    expected: &'static str,
) -> Result<Vec<(f64, ScalarMeta)>, ValueError> {
    match value {
        Value::Vector(items) => {
            if items.is_empty() {
                return Err(invalid_argument("vector must not be empty"));
            }
            items
                .iter()
                .map(|item| ScalarMeta::from_value(item, expected))
                .collect()
        }
        Value::Matrix(matrix) if matrix.rows == 1 || matrix.cols == 1 => {
            if matrix.data.is_empty() {
                return Err(invalid_argument("vector must not be empty"));
            }
            matrix
                .data
                .iter()
                .map(|item| ScalarMeta::from_value(item, expected))
                .collect()
        }
        Value::Number(_) | Value::Quantity(_) => Ok(vec![ScalarMeta::from_value(value, expected)?]),
        other => Err(ValueError::TypeMismatch {
            expected: "a real vector",
            found: other.kind(),
        }),
    }
}

/// First-order system `y' = f(x, y)` over plain SI magnitudes.
///
/// Implementations write the derivative into `out`, which has one slot per
/// state, so the integrators can reuse their buffers.
pub(crate) trait Derivative {
    fn eval(
        &mut self,
        metas: &StateMetas<'_>,
        x: f64,
        y: &[f64],
        out: &mut [f64],
    ) -> Result<(), ValueError>;
}

/// Unit metadata of the independent variable and every state component.
pub(crate) struct StateMetas<'a> {
    pub x: &'a ScalarMeta,
    pub states: &'a [ScalarMeta],
}

impl<F> Derivative for F
where
    F: FnMut(Value, &[Value]) -> Result<Value, ValueError>,
{
    fn eval(
        &mut self,
        metas: &StateMetas<'_>,
        x: f64,
        y: &[f64],
        out: &mut [f64],
    ) -> Result<(), ValueError> {
        let x_value = metas.x.to_value(x)?;
        let y_values = build_values(metas.states, y)?;
        let result = self(x_value, &y_values)?;
        store_derivative(&result, out)
    }
}

/// Copy a derivative function's result into `out`, checking its shape.
pub(crate) fn store_derivative(value: &Value, out: &mut [f64]) -> Result<(), ValueError> {
    let label = "a real derivative value";
    let items = match value {
        Value::Number(_) | Value::Quantity(_) if out.len() == 1 => std::slice::from_ref(value),
        Value::Vector(items) => items.as_slice(),
        Value::Matrix(matrix) if matrix.rows == 1 || matrix.cols == 1 => matrix.data.as_slice(),
        other => {
            return Err(ValueError::TypeMismatch {
                expected: if out.len() == 1 {
                    "a real scalar"
                } else {
                    "a real vector"
                },
                found: other.kind(),
            });
        }
    };
    if items.len() != out.len() {
        return Err(invalid_argument(format!(
            "derivative function must return {} component(s), got {}",
            out.len(),
            items.len()
        )));
    }
    for (slot, item) in out.iter_mut().zip(items) {
        *slot = real_si(item, label)?;
    }
    Ok(())
}

/// A derivative bound to its unit metadata, rejecting non-finite results.
struct System<'a, D> {
    derivative: &'a mut D,
    metas: StateMetas<'a>,
}

impl<D: Derivative> System<'_, D> {
    fn eval(&mut self, x: f64, y: &[f64], out: &mut [f64]) -> Result<(), ValueError> {
        self.derivative.eval(&self.metas, x, y, out)?;
        if out.iter().any(|v| !v.is_finite()) {
            return Err(ValueError::NonFiniteResult);
        }
        Ok(())
    }
}

/// Row-major solution table: `x` followed by the state in every row.
struct SolutionRows {
    width: usize,
    data: Vec<f64>,
}

impl SolutionRows {
    fn new(rows: usize, x: f64, y: &[f64]) -> Self {
        let width = y.len() + 1;
        let mut table = Self {
            width,
            data: Vec::with_capacity(rows * width),
        };
        table.push(x, y);
        table
    }

    fn push(&mut self, x: f64, y: &[f64]) {
        self.data.push(x);
        self.data.extend_from_slice(y);
    }

    /// State of the last row.
    fn last_state(&self) -> &[f64] {
        &self.data[self.data.len() + 1 - self.width..]
    }

    fn into_value(self, metas: &StateMetas<'_>) -> Result<Value, ValueError> {
        let mut data = Vec::with_capacity(self.data.len());
        for row in self.data.chunks_exact(self.width) {
            data.push(metas.x.to_value(row[0])?);
            for (value, meta) in row[1..].iter().zip(metas.states) {
                data.push(meta.to_value(*value)?);
            }
        }
        Value::matrix(self.data.len() / self.width, self.width, data)
    }
}

/// Error a step may have in every state.
///
/// The size of a state counts, and so does the largest one it had before, so
/// that passing through zero does not stop the integration. States that start
/// at zero are held to a small part of the others.
struct ErrorScale {
    rtol: f64,
    peaks: Vec<f64>,
}

impl ErrorScale {
    /// Part of its earlier peak that a state is accurate to.
    const PEAK: f64 = 0.1;
    /// Part of the largest state that every state is accurate to.
    const FLOOR: f64 = 1e-9;

    fn new(rtol: f64, y: &[f64]) -> Self {
        let mut scale = Self {
            rtol,
            peaks: vec![0.0; y.len()],
        };
        scale.update(y);
        scale
    }

    /// Take the state after an accepted step into account.
    fn update(&mut self, y: &[f64]) {
        for (peak, value) in self.peaks.iter_mut().zip(y) {
            *peak = peak.max(value.abs());
        }
    }

    /// Allowed error of state `index` with the magnitude `size`.
    fn allowed(&self, index: usize, size: f64) -> f64 {
        let largest = self.peaks.iter().copied().fold(0.0, f64::max);
        let floor = if largest > 0.0 { largest } else { 1.0 };
        let size = size.max(Self::PEAK * self.peaks[index]);
        self.rtol * (size + Self::FLOOR * floor)
    }
}

/// Call an integrator with its first argument, the number of states, as a
/// literal for small systems. The integrators are inlined into this match, so
/// their loops over the states are unrolled for each of these sizes.
macro_rules! with_state_count {
    ($count:expr, $integrator:ident($($argument:expr),* $(,)?)) => {
        match $count {
            1 => $integrator(1, $($argument),*),
            2 => $integrator(2, $($argument),*),
            3 => $integrator(3, $($argument),*),
            4 => $integrator(4, $($argument),*),
            count => $integrator(count, $($argument),*),
        }
    };
}

/// `out = y + h * Σ weights[s] * stages[s]`, accumulating stage by stage.
#[inline(always)]
fn combine<const S: usize>(
    m: usize,
    out: &mut [f64],
    y: &[f64],
    h: f64,
    stages: [&[f64]; S],
    weights: [f64; S],
) {
    let factors = weights.map(|weight| h * weight);
    let (out, y) = (&mut out[..m], &y[..m]);
    let stages = stages.map(|stage| &stage[..m]);
    for j in 0..m {
        let mut sum = y[j];
        for (factor, stage) in factors.iter().zip(stages) {
            sum += factor * stage[j];
        }
        out[j] = sum;
    }
}

/// Split a workspace into `N` vectors of `m` components.
#[inline(always)]
fn vectors<const N: usize>(buffer: &mut [f64], m: usize) -> [&mut [f64]; N] {
    let mut chunks = buffer.chunks_exact_mut(m);
    std::array::from_fn(|_| chunks.next().unwrap_or_default())
}

/// Vectors of workspace needed by [`rk4_step`].
const RK4_VECTORS: usize = 5;

/// Advance `y` by one classical Runge-Kutta step.
#[inline(always)]
fn rk4_step<D: Derivative>(
    m: usize,
    system: &mut System<'_, D>,
    x: f64,
    y: &mut [f64],
    h: f64,
    work: &mut [f64],
) -> Result<(), ValueError> {
    let [k1, k2, k3, k4, state] = vectors::<RK4_VECTORS>(work, m);
    system.eval(x, y, k1)?;
    combine(m, state, y, h, [k1], [0.5]);
    system.eval(x + 0.5 * h, state, k2)?;
    combine(m, state, y, h, [k2], [0.5]);
    system.eval(x + 0.5 * h, state, k3)?;
    combine(m, state, y, h, [k3], [1.0]);
    system.eval(x + h, state, k4)?;
    let weights = [1.0 / 6.0, 1.0 / 3.0, 1.0 / 3.0, 1.0 / 6.0];
    combine(m, state, y, h, [k1, k2, k3, k4], weights);
    y.copy_from_slice(state);
    Ok(())
}

#[inline(always)]
fn rk4_rows<D: Derivative>(
    m: usize,
    system: &mut System<'_, D>,
    y0: &[f64],
    x0: f64,
    x1: f64,
    n: usize,
) -> Result<SolutionRows, ValueError> {
    let h = (x1 - x0) / (n as f64);
    let mut y = y0.to_vec();
    let mut work = vec![0.0; RK4_VECTORS * y.len()];
    let mut rows = SolutionRows::new(n + 1, x0, &y);
    let mut x = x0;
    for step in 1..=n {
        rk4_step(m, system, x, &mut y, h, &mut work)?;
        x = x0 + (x1 - x0) * (step as f64) / (n as f64);
        rows.push(x, &y);
    }
    Ok(rows)
}

// Dormand-Prince RK5(4) coefficients.
const DP_A21: f64 = 1.0 / 5.0;
const DP_A31: f64 = 3.0 / 40.0;
const DP_A32: f64 = 9.0 / 40.0;
const DP_A41: f64 = 44.0 / 45.0;
const DP_A42: f64 = -56.0 / 15.0;
const DP_A43: f64 = 32.0 / 9.0;
const DP_A51: f64 = 19372.0 / 6561.0;
const DP_A52: f64 = -25360.0 / 2187.0;
const DP_A53: f64 = 64448.0 / 6561.0;
const DP_A54: f64 = -212.0 / 729.0;
const DP_A61: f64 = 9017.0 / 3168.0;
const DP_A62: f64 = -355.0 / 33.0;
const DP_A63: f64 = 46732.0 / 5247.0;
const DP_A64: f64 = 49.0 / 176.0;
const DP_A65: f64 = -5103.0 / 18656.0;
const DP_B1: f64 = 35.0 / 384.0;
const DP_B3: f64 = 500.0 / 1113.0;
const DP_B4: f64 = 125.0 / 192.0;
const DP_B5: f64 = -2187.0 / 6784.0;
const DP_B6: f64 = 11.0 / 84.0;
const DP_E1: f64 = DP_B1 - 5179.0 / 57600.0;
const DP_E3: f64 = DP_B3 - 7571.0 / 16695.0;
const DP_E4: f64 = DP_B4 - 393.0 / 640.0;
const DP_E5: f64 = DP_B5 + 92097.0 / 339200.0;
const DP_E6: f64 = DP_B6 - 187.0 / 2100.0;
const DP_E7: f64 = -1.0 / 40.0;

/// Vectors of workspace needed by [`dp5_step`].
const DP5_VECTORS: usize = 8;

/// Take one Dormand-Prince step from `y`, leaving the fifth-order solution in
/// `y_next` and returning the scaled error norm.
#[inline(always)]
fn dp5_step<D: Derivative>(
    m: usize,
    system: &mut System<'_, D>,
    (x, y): (f64, &[f64]),
    h: f64,
    (atol, rtol): (f64, f64),
    y_next: &mut [f64],
    work: &mut [f64],
) -> Result<f64, ValueError> {
    let y = &y[..m];
    let [k1, k2, k3, k4, k5, k6, k7, state] = vectors::<DP5_VECTORS>(work, m);
    system.eval(x, y, k1)?;
    combine(m, state, y, h, [k1], [DP_A21]);
    system.eval(x + h * 0.2, state, k2)?;
    combine(m, state, y, h, [k1, k2], [DP_A31, DP_A32]);
    system.eval(x + h * 0.3, state, k3)?;
    combine(m, state, y, h, [k1, k2, k3], [DP_A41, DP_A42, DP_A43]);
    system.eval(x + h * 0.8, state, k4)?;
    let weights = [DP_A51, DP_A52, DP_A53, DP_A54];
    combine(m, state, y, h, [k1, k2, k3, k4], weights);
    system.eval(x + h * (8.0 / 9.0), state, k5)?;
    let weights = [DP_A61, DP_A62, DP_A63, DP_A64, DP_A65];
    combine(m, state, y, h, [k1, k2, k3, k4, k5], weights);
    system.eval(x + h, state, k6)?;
    let weights = [DP_B1, 0.0, DP_B3, DP_B4, DP_B5, DP_B6];
    combine(m, y_next, y, h, [k1, k2, k3, k4, k5, k6], weights);
    system.eval(x + h, y_next, k7)?;
    let [k1, k3, k4, k5, k6, k7] = [k1, k3, k4, k5, k6, k7].map(|k| &k[..m]);
    let y_next = &y_next[..m];
    let mut err_sq = 0.0;
    for j in 0..m {
        let err = h
            * (DP_E1 * k1[j]
                + DP_E3 * k3[j]
                + DP_E4 * k4[j]
                + DP_E5 * k5[j]
                + DP_E6 * k6[j]
                + DP_E7 * k7[j]);
        let scale = atol + rtol * y[j].abs().max(y_next[j].abs());
        err_sq += (err / scale) * (err / scale);
    }
    let err_norm = (err_sq / (m as f64)).sqrt();
    if !err_norm.is_finite() {
        return Err(ValueError::NonFiniteResult);
    }
    Ok(err_norm)
}

#[inline(always)]
fn dp5_rows<D: Derivative>(
    m: usize,
    system: &mut System<'_, D>,
    y0: &[f64],
    x0: f64,
    x1: f64,
    n: usize,
    tol: f64,
) -> Result<SolutionRows, ValueError> {
    let tol_eff = (tol * 1e-5).clamp(1e-10, 1e-8);
    let atol = tol_eff * 1e-3;
    let rtol = tol_eff;
    let span = (x1 - x0).abs();
    let dir = if x1 > x0 { 1.0 } else { -1.0 };
    let mut h = dir * (span / (n as f64));
    let mut x = x0;
    let mut y = y0.to_vec();
    let mut y_next = y.clone();
    let mut work = vec![0.0; DP5_VECTORS * y.len()];
    let mut rows = SolutionRows::new(n + 1, x0, &y);
    let mut total_steps = 0usize;
    for step in 1..=n {
        let target = x0 + (x1 - x0) * (step as f64) / (n as f64);
        while dir * (target - x) > 0.0 {
            if (target - x).abs() <= 1e-15 * (1.0 + target.abs()) {
                x = target;
                break;
            }
            let remaining = target - x;
            let mut clipped = false;
            let mut h_try = h;
            if dir * h_try >= dir * remaining {
                h_try = remaining;
                clipped = true;
            }
            total_steps += 1;
            if total_steps > MAX_ODE_STEPS {
                return Err(invalid_argument(
                    "Rkadapt exceeded the maximum number of integration steps",
                ));
            }
            let start = (x, y.as_slice());
            let err_norm = dp5_step(
                m,
                system,
                start,
                h_try,
                (atol, rtol),
                &mut y_next,
                &mut work,
            )?;
            if err_norm <= 1.0 {
                let x_next = if clipped { target } else { x + h_try };
                let x_next = if dir * (x_next - target) >= 0.0 {
                    target
                } else {
                    x_next
                };
                x = x_next;
                std::mem::swap(&mut y, &mut y_next);
                let factor = if err_norm == 0.0 {
                    5.0
                } else {
                    (0.9 * err_norm.powf(-0.2)).clamp(0.2, 5.0)
                };
                if clipped {
                    let candidate = h_try.abs() * factor;
                    if candidate > h.abs() {
                        h = dir * candidate;
                    }
                } else {
                    h = dir * h_try.abs() * factor;
                }
                if h.abs() > span * 2.0 {
                    h = dir * span * 2.0;
                }
            } else {
                let factor = (0.9 * err_norm.powf(-0.2)).clamp(0.1, 0.5);
                h = dir * h_try.abs() * factor;
                if h.abs() <= 1e-15 * (1.0 + x.abs()) {
                    return Err(invalid_argument(
                        "Rkadapt step size underflow (solution may be singular or stiff)",
                    ));
                }
            }
        }
        rows.push(target, &y);
    }
    Ok(rows)
}

// Radau IIA 3-stage order-5 coefficients.
pub(super) fn radau_coefficients() -> ([[f64; 3]; 3], [f64; 3]) {
    let s6 = 6.0_f64.sqrt();
    let a = [
        [
            (88.0 - 7.0 * s6) / 360.0,
            (296.0 - 169.0 * s6) / 1800.0,
            (-2.0 + 3.0 * s6) / 225.0,
        ],
        [
            (296.0 + 169.0 * s6) / 1800.0,
            (88.0 + 7.0 * s6) / 360.0,
            (-2.0 - 3.0 * s6) / 225.0,
        ],
        [(16.0 - s6) / 36.0, (16.0 + s6) / 36.0, 1.0 / 9.0],
    ];
    let c = [(4.0 - s6) / 10.0, (4.0 + s6) / 10.0, 1.0];
    (a, c)
}

fn finite_difference_jacobian<D: Derivative>(
    system: &mut System<'_, D>,
    x: f64,
    y: &[f64],
    jacobian: &mut [f64],
    work: &mut [f64],
) -> Result<(), ValueError> {
    let n = y.len();
    let [trial, plus, minus] = vectors::<3>(work, n);
    trial.copy_from_slice(y);
    for col in 0..n {
        let h = 1e-7 * (1.0 + y[col].abs());
        let original = y[col];
        trial[col] = original + h;
        let has_plus = system.eval(x, trial, plus).is_ok();
        trial[col] = original - h;
        let has_minus = system.eval(x, trial, minus).is_ok();
        trial[col] = original;
        // Fall back to a one-sided difference where only one side exists.
        let step = match (has_plus, has_minus) {
            (true, true) => 2.0 * h,
            (true, false) => {
                system.eval(x, y, minus)?;
                h
            }
            (false, true) => {
                system.eval(x, y, plus)?;
                h
            }
            (false, false) => {
                system.eval(x, y, plus)?;
                return Err(ValueError::NonFiniteResult);
            }
        };
        for row in 0..n {
            jacobian[row * n + col] = (plus[row] - minus[row]) / step;
        }
    }
    Ok(())
}

/// Caller-supplied Jacobian `∂f/∂y`, written row-major into the last argument.
type JacobianClosure<'a> = dyn FnMut(f64, &[f64], &mut [f64]) -> Result<(), ValueError> + 'a;

/// Row-major LU factorisation with partial pivoting of the matrix that stays
/// fixed over the Newton iterations of one step.
struct NewtonMatrix {
    lu: Vec<f64>,
    swaps: Vec<usize>,
    /// Step size the matrix is factored for, until the Jacobian changes.
    step: Option<f64>,
}

impl NewtonMatrix {
    fn new(n: usize) -> Self {
        Self {
            lu: vec![0.0; n * n],
            swaps: vec![0; n],
            step: None,
        }
    }

    /// Factor the matrix stored in `lu`; false when it is singular.
    #[inline(always)]
    fn factor(&mut self, n: usize) -> bool {
        for col in 0..n {
            let mut pivot_row = col;
            let mut pivot_abs = self.lu[col * n + col].abs();
            for row in col + 1..n {
                let candidate = self.lu[row * n + col].abs();
                if candidate > pivot_abs {
                    pivot_abs = candidate;
                    pivot_row = row;
                }
            }
            if !pivot_abs.is_finite() || pivot_abs <= 1e-300 {
                return false;
            }
            self.swaps[col] = pivot_row;
            let (upper, lower) = self.lu.split_at_mut((col + 1) * n);
            let pivot_values = &mut upper[col * n..];
            if pivot_row != col {
                let offset = (pivot_row - col - 1) * n;
                pivot_values.swap_with_slice(&mut lower[offset..offset + n]);
            }
            let pivot = pivot_values[col];
            for row in lower.chunks_exact_mut(n) {
                let factor = row[col] / pivot;
                row[col] = factor;
                if factor != 0.0 {
                    for (slot, value) in row[col + 1..].iter_mut().zip(&pivot_values[col + 1..]) {
                        *slot -= factor * value;
                    }
                }
            }
        }
        true
    }

    /// Solve in place; false when the solution is not finite.
    #[inline(always)]
    fn solve(&self, n: usize, b: &mut [f64]) -> bool {
        let (lu, b) = (&self.lu[..n * n], &mut b[..n]);
        for (col, &row) in self.swaps.iter().enumerate() {
            b.swap(col, row);
        }
        for row in 1..n {
            let mut sum = b[row];
            for col in 0..row {
                sum -= lu[row * n + col] * b[col];
            }
            b[row] = sum;
        }
        for row in (0..n).rev() {
            let values = &lu[row * n..(row + 1) * n];
            let mut sum = b[row];
            for (factor, value) in values[row + 1..].iter().zip(&b[row + 1..]) {
                sum -= factor * value;
            }
            let diagonal = values[row];
            if diagonal.abs() <= 1e-300 || !diagonal.is_finite() {
                return false;
            }
            b[row] = sum / diagonal;
            if !b[row].is_finite() {
                return false;
            }
        }
        true
    }
}

/// Buffers and coefficients shared by every Radau IIA trial step.
struct RadauStepper<'a> {
    /// Row-major matrix `M` in `M y' = f`; the identity when it is missing.
    mass: Option<&'a [f64]>,
    /// Relative and absolute error allowed per step.
    tolerance: (f64, f64),
    a: [[f64; 3]; 3],
    c: [f64; 3],
    /// Matrices for the full step and for the half steps.
    matrices: [NewtonMatrix; 2],
    z: Vec<f64>,
    residual: Vec<f64>,
    stages: Vec<f64>,
    state: Vec<f64>,
}

impl<'a> RadauStepper<'a> {
    fn new(m: usize, mass: Option<&'a [f64]>, tolerance: (f64, f64)) -> Self {
        let (a, c) = radau_coefficients();
        Self {
            mass,
            tolerance,
            a,
            c,
            matrices: std::array::from_fn(|_| NewtonMatrix::new(3 * m)),
            z: vec![0.0; 3 * m],
            residual: vec![0.0; 3 * m],
            stages: vec![0.0; 3 * m],
            state: vec![0.0; m],
        }
    }

    /// Residual of the collocation equations at the current `z`; false when
    /// the derivative is not finite there.
    #[inline(always)]
    fn update_residual<D: Derivative>(
        &mut self,
        m: usize,
        system: &mut System<'_, D>,
        (x, y): (f64, &[f64]),
        h: f64,
    ) -> Result<bool, ValueError> {
        for (i, stage) in self.stages.chunks_exact_mut(m).enumerate() {
            for ((slot, start), offset) in self.state.iter_mut().zip(y).zip(&self.z[i * m..]) {
                *slot = start + offset;
            }
            match system.eval(x + self.c[i] * h, &self.state, stage) {
                Ok(()) => {}
                Err(ValueError::NonFiniteResult) => return Ok(false),
                Err(other) => return Err(other),
            }
        }
        let (stages, z) = (&self.stages[..3 * m], &self.z[..3 * m]);
        let residual = &mut self.residual[..3 * m];
        for (i, weights) in self.a.iter().enumerate() {
            for row in 0..m {
                let mut sum = 0.0;
                for (k, weight) in weights.iter().enumerate() {
                    sum += weight * stages[k * m + row];
                }
                let inertia = match self.mass {
                    Some(mass) => mass[row * m..(row + 1) * m]
                        .iter()
                        .zip(&z[i * m..])
                        .map(|(weight, offset)| weight * offset)
                        .sum(),
                    None => z[i * m + row],
                };
                residual[i * m + row] = inertia - h * sum;
            }
        }
        Ok(true)
    }

    /// Accept the last stage as the step result unless it overflowed.
    fn accept(&self, y: &[f64], next: &mut [f64]) -> bool {
        let last = &self.z[2 * y.len()..];
        for ((slot, start), offset) in next.iter_mut().zip(y).zip(last) {
            *slot = start + offset;
        }
        next.iter().all(|v| v.is_finite())
    }

    #[inline(always)]
    fn factor_matrix(&mut self, which: usize, jacobian: &[f64], m: usize, h: f64) -> bool {
        let dim = 3 * m;
        let matrix = &mut self.matrices[which];
        matrix.step = None;
        for (i, weights) in self.a.iter().enumerate() {
            for (k, weight) in weights.iter().enumerate() {
                let coeff = h * weight;
                for row in 0..m {
                    for col in 0..m {
                        let delta = match self.mass {
                            _ if i != k => 0.0,
                            Some(mass) => mass[row * m + col],
                            None => f64::from(u8::from(row == col)),
                        };
                        matrix.lu[(i * m + row) * dim + k * m + col] =
                            delta - coeff * jacobian[row * m + col];
                    }
                }
            }
        }
        let regular = matrix.factor(dim);
        if regular {
            matrix.step = Some(h);
        }
        regular
    }

    /// Integrate from `(x, y)` over `h` into `next`, using the matrix numbered
    /// `which`. Returns the number of iterations of the simplified Newton
    /// method, or `None` when it does not converge.
    #[inline(always)]
    #[allow(clippy::too_many_arguments)]
    fn step<D: Derivative>(
        &mut self,
        m: usize,
        which: usize,
        system: &mut System<'_, D>,
        jacobian: &[f64],
        (x, y): (f64, &[f64]),
        h: f64,
        next: &mut [f64],
    ) -> Result<Option<usize>, ValueError> {
        let (rtol, atol) = self.tolerance;
        let mut previous = f64::INFINITY;
        self.z.fill(0.0);
        for iteration in 1..=14 {
            if !self.update_residual(m, system, (x, y), h)? {
                return Ok(None);
            }
            // The matrix only steers the iteration, so the rounding noise in
            // step sizes on an even grid does not call for a new one.
            let factored = self.matrices[which].step;
            if factored.is_none_or(|step| (step - h).abs() > 1e-9 * h.abs())
                && !self.factor_matrix(which, jacobian, m, h)
            {
                return Ok(None);
            }
            if !self.matrices[which].solve(3 * m, &mut self.residual) {
                return Ok(None);
            }
            // Size of the change against the error the step may have, for
            // every state on its own: a small state next to a large one is
            // as important.
            let mut size = 0.0_f64;
            for (index, (slot, change)) in self.z.iter_mut().zip(&self.residual).enumerate() {
                *slot -= change;
                let scaled = change.abs() / (rtol * y[index % m].abs() + atol);
                if scaled.is_nan() || scaled > size {
                    size = scaled;
                }
            }
            if !size.is_finite() {
                return Ok(None);
            }
            // The changes shrink by about this rate, so what is left after
            // this one is their geometric series.
            let rate = if iteration == 1 { 1.0 } else { size / previous };
            let left = if rate < 1.0 {
                size * rate / (1.0 - rate)
            } else {
                size
            };
            if left <= NEWTON_ERROR_SHARE {
                return Ok(self.accept(y, next).then_some(iteration));
            }
            if iteration > 3 && rate > 2.0 {
                return Ok(None);
            }
            previous = size;
        }
        Ok(None)
    }
}

/// Share of the allowed error of a step that the Newton method may leave.
const NEWTON_ERROR_SHARE: f64 = 1e-3;

/// A Jacobian is kept for the next step while the Newton method needs at most
/// this many iterations with it.
const KEEP_JACOBIAN_ITERATIONS: usize = 3;

#[inline(always)]
fn radau_rows<D: Derivative>(
    m: usize,
    system: &mut System<'_, D>,
    y0: &[f64],
    (x0, x1): (f64, f64),
    n: usize,
    (mut user_jac, mass): (Option<&mut JacobianClosure<'_>>, Option<&[f64]>),
    tol: f64,
) -> Result<SolutionRows, ValueError> {
    let tol_eff = (tol * 1e-4).clamp(1e-9, 1e-7);
    let atol = tol_eff * 1e-3;
    let rtol = tol_eff;
    let span = (x1 - x0).abs();
    let dir = if x1 > x0 { 1.0 } else { -1.0 };
    let mut h = dir * (span / (n as f64));
    let mut x = x0;
    let mut y = y0.to_vec();
    let mut rows = SolutionRows::new(n + 1, x0, &y);
    let mut total_steps = 0usize;
    let mut stepper = RadauStepper::new(m, mass, (rtol, atol));
    let mut jacobian = vec![0.0; m * m];
    let mut jacobian_usable = false;
    let mut work = vec![0.0; 3 * m];
    let [mut y_full, mut y_half, mut y_two] = [y.clone(), y.clone(), y.clone()];
    for step in 1..=n {
        let target = x0 + (x1 - x0) * (step as f64) / (n as f64);
        while dir * (target - x) > 0.0 {
            if (target - x).abs() <= 1e-15 * (1.0 + target.abs()) {
                x = target;
                break;
            }
            let remaining = target - x;
            let mut clipped = false;
            let mut h_try = h;
            if dir * h_try >= dir * remaining {
                h_try = remaining;
                clipped = true;
            }
            total_steps += 1;
            if total_steps > MAX_ODE_STEPS {
                return Err(invalid_argument(
                    "Radau/Stiffb exceeded the maximum number of integration steps",
                ));
            }
            let fresh = !jacobian_usable;
            if fresh {
                match user_jac.as_mut() {
                    Some(user) => user(x, &y, &mut jacobian)?,
                    None => finite_difference_jacobian(system, x, &y, &mut jacobian, &mut work)?,
                }
                if jacobian.iter().any(|v| !v.is_finite()) {
                    return Err(ValueError::NonFiniteResult);
                }
                for matrix in &mut stepper.matrices {
                    matrix.step = None;
                }
            }
            // Step doubling: one full step against two half steps.
            let half = h_try * 0.5;
            let (start, middle) = ((x, y.as_slice()), x + half);
            let mut iterations =
                stepper.step(m, 0, system, &jacobian, start, h_try, &mut y_full)?;
            if let Some(full) = iterations {
                let first = stepper.step(m, 1, system, &jacobian, start, half, &mut y_half)?;
                iterations = first.map(|first| first.max(full));
            }
            if let Some(so_far) = iterations {
                let start = (middle, y_half.as_slice());
                let second = stepper.step(m, 1, system, &jacobian, start, half, &mut y_two)?;
                iterations = second.map(|second| second.max(so_far));
            }
            jacobian_usable = user_jac.is_none()
                && iterations.is_some_and(|count| count <= KEEP_JACOBIAN_ITERATIONS);
            if iterations.is_none() && !fresh {
                // The Jacobian of an earlier step may be to blame.
                continue;
            }
            let converged = iterations.is_some();
            if converged {
                let mut err_sq = 0.0;
                for j in 0..y.len() {
                    let scale = atol + rtol * y[j].abs().max(y_two[j].abs());
                    let diff = (y_two[j] - y_full[j]) / 31.0;
                    err_sq += (diff / scale) * (diff / scale);
                }
                let err_norm = (err_sq / (y.len() as f64)).sqrt();
                if !err_norm.is_finite() {
                    return Err(ValueError::NonFiniteResult);
                }
                if err_norm <= 1.0 {
                    let x_next = if clipped { target } else { x + h_try };
                    let x_next = if dir * (x_next - target) >= 0.0 {
                        target
                    } else {
                        x_next
                    };
                    x = x_next;
                    std::mem::swap(&mut y, &mut y_two);
                    let factor = if err_norm == 0.0 {
                        4.0
                    } else {
                        (0.9 * err_norm.powf(-1.0 / 6.0)).clamp(0.2, 4.0)
                    };
                    if clipped {
                        let candidate = h_try.abs() * factor;
                        if candidate > h.abs() {
                            h = dir * candidate;
                        }
                    } else {
                        h = dir * h_try.abs() * factor;
                    }
                    if h.abs() > span * 2.0 {
                        h = dir * span * 2.0;
                    }
                } else {
                    let factor = (0.9 * err_norm.powf(-1.0 / 6.0)).clamp(0.1, 0.5);
                    h = dir * h_try.abs() * factor;
                    if h.abs() <= 1e-15 * (1.0 + x.abs()) {
                        return Err(invalid_argument("Radau/Stiffb step size underflow"));
                    }
                }
            } else {
                // Newton failed: reduce step and retry.
                h = dir * h_try.abs() * 0.5;
                if h.abs() <= 1e-15 * (1.0 + x.abs()) {
                    return Err(invalid_argument(
                        "Radau/Stiffb Newton iteration failed at minimum step size",
                    ));
                }
            }
        }
        rows.push(target, &y);
    }
    Ok(rows)
}

/// Validate the inputs of an initial value problem and integrate it with
/// `method`, returning the Mathcad solution matrix.
fn solve_ivp<D: Derivative>(
    y0: &Value,
    x0: &Value,
    x1: &Value,
    n: usize,
    derivative: &mut D,
    method: impl FnOnce(&mut System<'_, D>, &OdeInput) -> Result<SolutionRows, ValueError>,
) -> Result<Value, ValueError> {
    let input = parse_ode_input(y0, x0, x1)?;
    validate_output_size(n, input.states.len())?;
    let metas = StateMetas {
        x: &input.x_meta,
        states: &input.states,
    };
    let mut system = System { derivative, metas };
    let rows = method(&mut system, &input)?;
    rows.into_value(&system.metas)
}

/// [`rkfixed_value`] over any [`Derivative`].
fn rkfixed_with<D: Derivative>(
    y0: &Value,
    x0: &Value,
    x1: &Value,
    n: usize,
    mut derivative: D,
) -> Result<Value, ValueError> {
    solve_ivp(y0, x0, x1, n, &mut derivative, |system, input| {
        with_state_count!(
            input.y0.len(),
            rk4_rows(system, &input.y0, input.x0, input.x1, n)
        )
    })
}

/// [`rkadapt_value`] over any [`Derivative`].
fn rkadapt_with<D: Derivative>(
    y0: &Value,
    x0: &Value,
    x1: &Value,
    n: usize,
    mut derivative: D,
    tol: f64,
) -> Result<Value, ValueError> {
    solve_ivp(y0, x0, x1, n, &mut derivative, |system, input| {
        with_state_count!(
            input.y0.len(),
            dp5_rows(system, &input.y0, input.x0, input.x1, n, tol)
        )
    })
}

/// Function of `x` and the state that returns a matrix of partial derivatives.
pub type JacobianFunction<'a> = dyn FnMut(Value, &[Value]) -> Result<Value, ValueError> + 'a;

/// Optional parts of an initial value problem beyond `y' = f(x, y)`.
#[derive(Default)]
#[allow(missing_debug_implementations)]
pub struct OdeExtras<'a> {
    /// Jacobian `∂f/∂y`; the implicit methods estimate it when it is missing.
    pub jacobian: Option<&'a mut JacobianFunction<'a>>,
    /// Matrix `M` in `M y' = f(x, y)`, which may be singular. Radau only.
    pub mass: Option<&'a Value>,
}

/// Copy the partial derivatives a user function returned into `out`, which has
/// one row per state. A matrix with the partial derivative by `x` in front is
/// accepted as well; `out` decides whether that column is kept.
fn store_partials(value: &Value, states: usize, out: &mut [f64]) -> Result<(), ValueError> {
    let keeps_x = out.len() == states * (states + 1);
    let (cols, entries) = match value {
        Value::Matrix(matrix) if matrix.rows == states => (matrix.cols, matrix.data.as_slice()),
        Value::Number(_) | Value::Quantity(_) if states == 1 => (1, std::slice::from_ref(value)),
        Value::Vector(items) if states == 1 => (items.len(), items.as_slice()),
        Value::Matrix(matrix) => (0, matrix.data.as_slice()),
        other => {
            return Err(ValueError::TypeMismatch {
                expected: "a matrix Jacobian",
                found: other.kind(),
            });
        }
    };
    let skip = cols.checked_sub(states).filter(|extra| *extra <= 1);
    let Some(skip) = skip.filter(|skip| !keeps_x || *skip == 1) else {
        return Err(invalid_argument(if keeps_x {
            format!(
                "the function AJ must return a {states}x{} matrix: the partial derivatives by x, \
                 then those by y",
                states + 1
            )
        } else {
            format!("Jacobian matrix must be {states}x{states}")
        }));
    };
    let skip = if keeps_x { 0 } else { skip };
    let kept = entries.chunks_exact(cols).flat_map(|row| &row[skip..]);
    for (slot, entry) in out.iter_mut().zip(kept) {
        *slot = real_si(entry, "a real Jacobian entry")?;
    }
    Ok(())
}

/// Wrap a user function so that it fills a matrix of SI magnitudes.
fn partials_closure<'a>(
    input: &'a OdeInput,
    function: &'a mut JacobianFunction<'_>,
) -> impl FnMut(f64, &[f64], &mut [f64]) -> Result<(), ValueError> + 'a {
    move |x, y, out| {
        let value = function(input.x_meta.to_value(x)?, &build_values(&input.states, y)?)?;
        store_partials(&value, input.states.len(), out)
    }
}

/// SI magnitudes of a mass matrix.
fn parse_mass(value: &Value, states: usize) -> Result<Vec<f64>, ValueError> {
    match value {
        Value::Matrix(matrix) if matrix.rows == states && matrix.cols == states => matrix
            .data
            .iter()
            .map(|entry| real_si(entry, "a real mass matrix"))
            .collect(),
        Value::Number(_) | Value::Quantity(_) if states == 1 => {
            Ok(vec![real_si(value, "a real mass matrix")?])
        }
        _ => Err(invalid_argument(format!(
            "the mass matrix M must be {states}x{states}"
        ))),
    }
}

/// Integrate `y' = f(x, y)` from `x0` to `x1` with `method`.
///
/// The result has `n + 1` rows with `x` in the first column and the states in
/// the others.
pub fn solve_ode<F>(
    (y0, x0, x1): (&Value, &Value, &Value),
    n: usize,
    rhs: F,
    method: OdeMethod,
    extras: OdeExtras<'_>,
    tol: f64,
) -> Result<Value, ValueError>
where
    F: FnMut(Value, &[Value]) -> Result<Value, ValueError>,
{
    solve_ode_with((y0, x0, x1), n, rhs, method, extras, tol)
}

/// [`solve_ode`] over any [`Derivative`].
pub(crate) fn solve_ode_with<D: Derivative>(
    (y0, x0, x1): (&Value, &Value, &Value),
    n: usize,
    mut derivative: D,
    method: OdeMethod,
    extras: OdeExtras<'_>,
    tol: f64,
) -> Result<Value, ValueError> {
    solve_ivp(y0, x0, x1, n, &mut derivative, |system, input| {
        let bounds = (input.x0, input.x1);
        let y0 = &input.y0;
        let mut closure = extras
            .jacobian
            .map(|function| partials_closure(input, function));
        let jacobian = closure
            .as_mut()
            .map(|closure| closure as &mut JacobianClosure<'_>);
        match method {
            OdeMethod::RkFixed => {
                with_state_count!(y0.len(), rk4_rows(system, y0, input.x0, input.x1, n))
            }
            OdeMethod::RkAdapt => {
                with_state_count!(y0.len(), dp5_rows(system, y0, input.x0, input.x1, n, tol))
            }
            OdeMethod::Adams => multistep_rows(system, y0, bounds, n, Family::Adams, jacobian, tol),
            OdeMethod::Bdf => multistep_rows(system, y0, bounds, n, Family::Bdf, jacobian, tol),
            OdeMethod::AdamsBdf => {
                multistep_rows(system, y0, bounds, n, Family::Automatic, jacobian, tol)
            }
            OdeMethod::Bulstoer => extrapolation_rows(system, y0, bounds, n, tol),
            OdeMethod::Radau | OdeMethod::Stiffb => {
                let mass = extras
                    .mass
                    .map(|mass| parse_mass(mass, y0.len()))
                    .transpose()?;
                let extras = (jacobian, mass.as_deref());
                with_state_count!(y0.len(), radau_rows(system, y0, bounds, n, extras, tol))
            }
        }
    })
}

/// Integrate a stiff initial value problem with a Rosenbrock method
/// (`Stiffr`).
///
/// `partials(x, y)` returns the partial derivatives of the right-hand side:
/// one row per state, first by `x`, then by every state.
pub fn stiffr_value<F, J>(
    (y0, x0, x1): (&Value, &Value, &Value),
    n: usize,
    mut rhs: F,
    mut partials: J,
    tol: f64,
) -> Result<Value, ValueError>
where
    F: FnMut(Value, &[Value]) -> Result<Value, ValueError>,
    J: FnMut(Value, &[Value]) -> Result<Value, ValueError>,
{
    solve_ivp(y0, x0, x1, n, &mut rhs, |system, input| {
        let mut closure = partials_closure(input, &mut partials);
        let bounds = (input.x0, input.x1);
        rosenbrock_rows(system, &input.y0, bounds, n, &mut closure, tol)
    })
}

/// Solve the linear system `y' = A(t) y + B(t) u(t)` (`statespace`).
///
/// `input` returns `B(t) u(t)`; it is `None` for a system without input.
pub fn statespace_value<A, B>(
    (y0, t0, t1): (&Value, &Value, &Value),
    n: usize,
    mut matrix: A,
    mut input: Option<B>,
    tol: f64,
) -> Result<Value, ValueError>
where
    A: FnMut(Value) -> Result<Value, ValueError>,
    B: FnMut(Value) -> Result<Value, ValueError>,
{
    let rhs = |t: Value, y: &[Value]| -> Result<Value, ValueError> {
        let states = y.len();
        let coefficients = matrix(t.clone())?;
        let entries = match &coefficients {
            Value::Matrix(matrix) if matrix.rows == states && matrix.cols == states => {
                matrix.data.as_slice()
            }
            Value::Number(_) | Value::Quantity(_) if states == 1 => {
                std::slice::from_ref(&coefficients)
            }
            _ => {
                return Err(invalid_argument(format!(
                    "the function A must return a {states}x{states} matrix"
                )));
            }
        };
        let forcing = match input.as_mut() {
            Some(input) => match input(t)? {
                Value::Vector(items) if items.len() == states => items,
                Value::Matrix(matrix) if matrix.cols == 1 && matrix.rows == states => {
                    matrix.data.clone()
                }
                value @ (Value::Number(_) | Value::Quantity(_)) if states == 1 => vec![value],
                _ => {
                    return Err(invalid_argument(format!(
                        "B(t)*u(t) must have {states} rows"
                    )));
                }
            },
            None => Vec::new(),
        };
        let slopes = entries
            .chunks_exact(states)
            .enumerate()
            .map(|(row, factors)| {
                let mut sum = forcing.get(row).cloned();
                for (factor, state) in factors.iter().zip(y) {
                    // A plain zero fits any unit.
                    if matches!(factor, Value::Number(number) if number.is_zero()) {
                        continue;
                    }
                    let term = factor.checked_mul(state)?;
                    sum = Some(match sum {
                        Some(sum) => sum.checked_add(&term)?,
                        None => term,
                    });
                }
                Ok(sum.unwrap_or(Value::Number(crate::numeric::Number::Real(0.0))))
            })
            .collect::<Result<Vec<_>, ValueError>>()?;
        Value::vector(slopes)
    };
    let extras = OdeExtras::default();
    solve_ode((y0, t0, t1), n, rhs, OdeMethod::AdamsBdf, extras, tol)
}

/// [`radau_value`] over any [`Derivative`].
fn radau_with<D: Derivative>(
    y0: &Value,
    x0: &Value,
    x1: &Value,
    n: usize,
    mut derivative: D,
    tol: f64,
) -> Result<Value, ValueError> {
    solve_ivp(y0, x0, x1, n, &mut derivative, |system, input| {
        let bounds = (input.x0, input.x1);
        with_state_count!(
            input.y0.len(),
            radau_rows(system, &input.y0, bounds, n, (None, None), tol)
        )
    })
}

/// Integrate an initial value problem with the fixed-step 4th-order
/// Runge-Kutta method (`rkfixed`), returning the Mathcad solution matrix.
pub fn rkfixed_value<F>(
    y0: &Value,
    x0: &Value,
    x1: &Value,
    n: usize,
    rhs: F,
) -> Result<Value, ValueError>
where
    F: FnMut(Value, &[Value]) -> Result<Value, ValueError>,
{
    rkfixed_with(y0, x0, x1, n, rhs)
}

/// Integrate an initial value problem with the adaptive Dormand-Prince
/// RK5(4) method (`Rkadapt`) at `n + 1` equally spaced output points.
pub fn rkadapt_value<F>(
    y0: &Value,
    x0: &Value,
    x1: &Value,
    n: usize,
    rhs: F,
    tol: f64,
) -> Result<Value, ValueError>
where
    F: FnMut(Value, &[Value]) -> Result<Value, ValueError>,
{
    rkadapt_with(y0, x0, x1, n, rhs, tol)
}

/// Integrate an initial value problem with the implicit Radau IIA stiff
/// solver (`Radau`/`Stiffb`).
pub fn radau_value<F>(
    y0: &Value,
    x0: &Value,
    x1: &Value,
    n: usize,
    rhs: F,
    tol: f64,
) -> Result<Value, ValueError>
where
    F: FnMut(Value, &[Value]) -> Result<Value, ValueError>,
{
    radau_with(y0, x0, x1, n, rhs, tol)
}

/// Integrate an initial value problem with the implicit stiff solver using a
/// caller-supplied Jacobian function (`Stiffb`).
pub fn stiffb_value<F, J>(
    y0: &Value,
    x0: &Value,
    x1: &Value,
    n: usize,
    rhs: F,
    mut jacobian: J,
    tol: f64,
) -> Result<Value, ValueError>
where
    F: FnMut(Value, &[Value]) -> Result<Value, ValueError>,
    J: FnMut(Value, &[Value]) -> Result<Value, ValueError>,
{
    let extras = OdeExtras {
        jacobian: Some(&mut jacobian),
        mass: None,
    };
    solve_ode((y0, x0, x1), n, rhs, OdeMethod::Stiffb, extras, tol)
}

/// Weights of the cubic through the four grid points around `x`, and the index
/// of the first of them. `position(i)` is the location of grid point `i` of
/// `count`, in increasing or decreasing order.
fn cubic_weights(
    x: f64,
    count: usize,
    position: impl Fn(usize) -> Result<f64, ValueError>,
) -> Result<(usize, [f64; 4], usize), ValueError> {
    let (first, last) = (position(0)?, position(count - 1)?);
    let slack = 1e-12 * (1.0 + first.abs().max(last.abs()));
    if x < first.min(last) - slack || x > first.max(last) + slack {
        return Err(invalid_argument(
            "the solution of the differential equation is only known inside its interval",
        ));
    }
    let ascending = last >= first;
    let (mut low, mut high) = (0, count - 1);
    while high - low > 1 {
        let middle = usize::midpoint(low, high);
        if (position(middle)? <= x) == ascending {
            low = middle;
        } else {
            high = middle;
        }
    }
    let used = count.min(4);
    let start = low.saturating_sub(1).min(count - used);
    let mut points = [0.0; 4];
    for (index, point) in points.iter_mut().enumerate().take(used) {
        *point = position(start + index)?;
    }
    let mut weights = [0.0; 4];
    for (i, weight) in weights.iter_mut().enumerate().take(used) {
        *weight = 1.0;
        for j in (0..used).filter(|j| *j != i) {
            if points[i] == points[j] {
                return Err(invalid_argument(
                    "ODE solution independent-variable grid contains duplicate points",
                ));
            }
            *weight *= (x - points[j]) / (points[i] - points[j]);
        }
    }
    Ok((start, weights, used))
}

/// Interpolate an ODE solution matrix produced by the ODE solver wrappers at
/// independent-variable value `t`.
///
/// The matrix is expected to hold the independent variable in column 0 and
/// state components in columns `1..`; the return value is a scalar for one
/// state or a vector for multiple states, preserving column dimensions.
pub fn interpolate_solution(table: &Value, t: &Value) -> Result<Value, ValueError> {
    let Value::Matrix(matrix) = table else {
        return Err(ValueError::TypeMismatch {
            expected: "a solution matrix",
            found: table.kind(),
        });
    };
    let (rows, cols) = (matrix.rows, matrix.cols);
    if rows < 2 || cols < 2 {
        return Err(invalid_argument(
            "ODE solution matrix must have at least two rows and columns",
        ));
    }
    let cell = |row: usize, col: usize| {
        ScalarMeta::from_value(&matrix.data[row * cols + col], "a real scalar")
    };
    let (x, meta) = ScalarMeta::from_value(t, "a real scalar")?;
    // A plain zero fits every unit.
    if meta.dim != cell(0, 0)?.1.dim && x != 0.0 {
        return Err(ValueError::DimensionMismatch);
    }
    let (start, weights, used) = cubic_weights(x, rows, |row| Ok(cell(row, 0)?.0))?;
    let mut output = Vec::with_capacity(cols - 1);
    for col in 1..cols {
        let mut sum = 0.0;
        for (index, weight) in weights.iter().enumerate().take(used) {
            sum += weight * cell(start + index, col)?.0;
        }
        if !sum.is_finite() {
            return Err(ValueError::NonFiniteResult);
        }
        output.push(cell(0, col)?.1.to_value(sum)?);
    }
    if output.len() == 1 {
        Ok(output.remove(0))
    } else {
        Value::vector(output)
    }
}

/// Interpolate a solution `u(x, t)` stored with one row per position and one
/// column per time. `grid` holds the first and last position and time.
pub(crate) fn interpolate_field(
    table: &Value,
    grid: &Value,
    at: [&Value; 2],
) -> Result<Value, ValueError> {
    let (Value::Matrix(matrix), Value::Vector(grid)) = (table, grid) else {
        return Err(invalid_argument("the solution has no table"));
    };
    let axis = |axis: usize, count: usize| {
        let ends = grid.get(2 * axis..2 * axis + 2).unwrap_or_default();
        let [first, last] = ends else {
            return Err(invalid_argument("the solution has no grid"));
        };
        let (first, meta) = ScalarMeta::from_value(first, "a real scalar")?;
        let (last, _) = ScalarMeta::from_value(last, "a real scalar")?;
        let (value, own) = ScalarMeta::from_value(at[axis], "a real scalar")?;
        if own.dim != meta.dim && value != 0.0 {
            return Err(ValueError::DimensionMismatch);
        }
        let width = (last - first) / (count - 1) as f64;
        cubic_weights(value, count, |index| Ok(first + width * index as f64))
    };
    let (row, row_weights, rows) = axis(0, matrix.rows)?;
    let (col, col_weights, cols) = axis(1, matrix.cols)?;
    let mut sum = 0.0;
    for (i, a) in row_weights.iter().enumerate().take(rows) {
        for (j, b) in col_weights.iter().enumerate().take(cols) {
            let cell = &matrix.data[(row + i) * matrix.cols + col + j];
            sum += a * b * real_si(cell, "a real scalar")?;
        }
    }
    let (_, meta) = ScalarMeta::from_value(&matrix.data[0], "a real scalar")?;
    meta.to_value(sum)
}

/// Function `name(params)` that reads its values from captured tables.
fn table_function(name: &str, params: &[&str], tables: Vec<(&str, Value)>) -> Value {
    let ident = |name: &str| Expr::Ident(name.to_string());
    let args = tables.iter().map(|(table, _)| ident(table));
    let body = Expr::Call {
        name: SOLUTION_LOOKUP.to_string(),
        args: args
            .chain(params.iter().map(|param| ident(param)))
            .collect(),
    };
    let captured: HashMap<String, Value> = tables
        .into_iter()
        .map(|(name, table)| (name.to_string(), table))
        .collect();
    Value::Function(Arc::new(FunctionValue::new(
        Some(name.to_string()),
        params.iter().map(ToString::to_string).collect(),
        Arc::new(body),
        Arc::new(captured),
    )))
}

/// Name of the call in the body of solution functions.
pub(crate) const SOLUTION_LOOKUP: &str = "__solution";

/// Build an interpolated callable function value (`Value::Function`) from an
/// ODE solution matrix, matching the `Odesolve` helper behavior.
pub fn odesolve_from_table(table: Value) -> Result<Value, ValueError> {
    Ok(solution_function("y", "t", table))
}

/// Solution `name(var)` of an ordinary differential equation.
pub(crate) fn solution_function(name: &str, var: &str, table: Value) -> Value {
    table_function(name, &[var], vec![("__solution_table", table)])
}

/// Solution `name(x, t)` of a partial differential equation, with the tables
/// that [`interpolate_field`] reads.
pub(crate) fn solution_field(name: &str, vars: [&str; 2], table: Value, grid: Value) -> Value {
    let tables = vec![("__solution_table", table), ("__solution_grid", grid)];
    table_function(name, &vars, tables)
}

/// Integrate an ODE and return an interpolated callable function `y(t)`
/// (`Odesolve`).
///
/// `method` selects the numerical integrator; `n` is the number of requested
/// solution intervals (default `100` when called through the evaluator).
pub fn odesolve_function<F>(
    y0: &Value,
    x0: &Value,
    x1: &Value,
    n: usize,
    rhs: F,
    method: OdeMethod,
    tol: f64,
) -> Result<Value, ValueError>
where
    F: FnMut(Value, &[Value]) -> Result<Value, ValueError>,
{
    odesolve_with(y0, x0, x1, n, rhs, method, tol)
}

/// [`odesolve_function`] over any [`Derivative`].
pub(crate) fn odesolve_with<D: Derivative>(
    y0: &Value,
    x0: &Value,
    x1: &Value,
    n: usize,
    derivative: D,
    method: OdeMethod,
    tol: f64,
) -> Result<Value, ValueError> {
    let extras = OdeExtras::default();
    odesolve_from_table(solve_ode_with(
        (y0, x0, x1),
        n,
        derivative,
        method,
        extras,
        tol,
    )?)
}
