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
//! - [`adams_value`]: Adams-Bashforth-Moulton predictor-corrector.
//! - [`radau_value`] / [`stiffb_value`]: L-stable Radau IIA (3-stage, order 5)
//!   implicit integration with simplified Newton iterations and step-doubling
//!   error estimation for stiff systems.
//! - [`sbval_value`]: shooting method for boundary value problems.
//! - [`odesolve_function`]: returns an interpolated callable [`Value::Function`]
//!   so users can evaluate `y(t)` directly.

use std::collections::HashMap;
use std::sync::Arc;

use crate::ast::Expr;
use crate::error::ValueError;
use crate::linalg::MAX_MATRIX_LEN;
use crate::value::{FunctionValue, Value};

use super::solve_block::solve_linear;
use super::{MAX_ODE_STEPS, ScalarMeta, real_si};

/// Numerical method selector used by `Odesolve` when an explicit method is
/// requested.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OdeMethod {
    /// Fixed-step 4th-order Runge-Kutta (`rkfixed`).
    RkFixed,
    /// Adaptive Dormand-Prince RK5(4) (`Rkadapt`).
    RkAdapt,
    /// Adams-Bashforth-Moulton predictor-corrector (`Adams`).
    Adams,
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

fn parse_state_value(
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

fn parse_derivative_result(
    value: &Value,
    state_dim: usize,
    label: &'static str,
) -> Result<Vec<f64>, ValueError> {
    match value {
        Value::Number(_) | Value::Quantity(_) if state_dim == 1 => Ok(vec![real_si(value, label)?]),
        Value::Vector(items) => {
            if items.len() != state_dim {
                return Err(invalid_argument(format!(
                    "derivative function must return {state_dim} component(s), got {}",
                    items.len()
                )));
            }
            items.iter().map(|item| real_si(item, label)).collect()
        }
        Value::Matrix(matrix) if matrix.rows == 1 || matrix.cols == 1 => {
            if matrix.data.len() != state_dim {
                return Err(invalid_argument(format!(
                    "derivative function must return {state_dim} component(s), got {}",
                    matrix.data.len()
                )));
            }
            matrix
                .data
                .iter()
                .map(|item| real_si(item, label))
                .collect()
        }
        other => Err(ValueError::TypeMismatch {
            expected: if state_dim == 1 {
                "a real scalar"
            } else {
                "a real vector"
            },
            found: other.kind(),
        }),
    }
}

fn parse_plain_vector(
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

fn build_output_matrix(
    rows: &[(f64, Vec<f64>)],
    x_meta: &ScalarMeta,
    states: &[ScalarMeta],
) -> Result<Value, ValueError> {
    let row_count = rows.len();
    let cols = states.len() + 1;
    let mut data = Vec::with_capacity(row_count * cols);
    for (x, y) in rows {
        if y.len() != states.len() {
            return Err(invalid_argument(
                "ODE solver produced an inconsistent state vector length",
            ));
        }
        data.push(x_meta.to_value(*x)?);
        for (value, meta) in y.iter().zip(states) {
            data.push(meta.to_value(*value)?);
        }
    }
    Value::matrix(row_count, cols, data)
}

fn call_rhs<F>(rhs: &mut F, x: f64, y: &[f64]) -> Result<Vec<f64>, ValueError>
where
    F: FnMut(f64, &[f64]) -> Result<Vec<f64>, ValueError>,
{
    let out = rhs(x, y)?;
    if out.len() != y.len() {
        return Err(invalid_argument(format!(
            "derivative function returned {} component(s), expected {}",
            out.len(),
            y.len()
        )));
    }
    if out.iter().any(|v| !v.is_finite()) {
        return Err(ValueError::NonFiniteResult);
    }
    Ok(out)
}

fn axpy(y: &[f64], h: f64, ks: &[&[f64]], weights: &[f64]) -> Vec<f64> {
    let mut out = y.to_vec();
    for (weight, k) in weights.iter().zip(ks) {
        let factor = h * weight;
        for (slot, value) in out.iter_mut().zip(*k) {
            *slot += factor * value;
        }
    }
    out
}

fn rk4_step<F>(rhs: &mut F, x: f64, y: &[f64], h: f64) -> Result<Vec<f64>, ValueError>
where
    F: FnMut(f64, &[f64]) -> Result<Vec<f64>, ValueError>,
{
    let k1 = call_rhs(rhs, x, y)?;
    let y2 = axpy(y, h, &[&k1], &[0.5]);
    let k2 = call_rhs(rhs, x + 0.5 * h, &y2)?;
    let y3 = axpy(y, h, &[&k2], &[0.5]);
    let k3 = call_rhs(rhs, x + 0.5 * h, &y3)?;
    let y4 = axpy(y, h, &[&k3], &[1.0]);
    let k4 = call_rhs(rhs, x + h, &y4)?;
    Ok(axpy(
        y,
        h,
        &[&k1, &k2, &k3, &k4],
        &[1.0 / 6.0, 1.0 / 3.0, 1.0 / 3.0, 1.0 / 6.0],
    ))
}

fn rk4_rows<F>(
    y0: &[f64],
    x0: f64,
    x1: f64,
    n: usize,
    mut rhs: F,
) -> Result<Vec<(f64, Vec<f64>)>, ValueError>
where
    F: FnMut(f64, &[f64]) -> Result<Vec<f64>, ValueError>,
{
    let h = (x1 - x0) / (n as f64);
    let mut y = y0.to_vec();
    let mut rows = Vec::with_capacity(n + 1);
    rows.push((x0, y.clone()));
    let mut x = x0;
    for step in 1..=n {
        let next = rk4_step(&mut rhs, x, &y, h)?;
        y = next;
        x = x0 + (x1 - x0) * (step as f64) / (n as f64);
        rows.push((x, y.clone()));
    }
    Ok(rows)
}

fn adams_rows<F>(
    y0: &[f64],
    x0: f64,
    x1: f64,
    n: usize,
    mut rhs: F,
) -> Result<Vec<(f64, Vec<f64>)>, ValueError>
where
    F: FnMut(f64, &[f64]) -> Result<Vec<f64>, ValueError>,
{
    let h = (x1 - x0) / (n as f64);
    let mut y = y0.to_vec();
    let mut rows = Vec::with_capacity(n + 1);
    rows.push((x0, y.clone()));
    let mut derivatives: Vec<Vec<f64>> = Vec::with_capacity(n + 1);
    derivatives.push(call_rhs(&mut rhs, x0, &y)?);
    let startup = n.min(3);
    for step in 0..startup {
        let x = x0 + (x1 - x0) * (step as f64) / (n as f64);
        y = rk4_step(&mut rhs, x, &y, h)?;
        let x_next = x0 + (x1 - x0) * ((step + 1) as f64) / (n as f64);
        derivatives.push(call_rhs(&mut rhs, x_next, &y)?);
        rows.push((x_next, y.clone()));
    }
    let m = y.len();
    for step in startup..n {
        let i = step;
        let f_i = &derivatives[i];
        let f_i1 = &derivatives[i - 1];
        let f_i2 = &derivatives[i - 2];
        let f_i3 = &derivatives[i - 3];
        let mut predicted = vec![0.0; m];
        for j in 0..m {
            predicted[j] =
                y[j] + h / 24.0 * (55.0 * f_i[j] - 59.0 * f_i1[j] + 37.0 * f_i2[j] - 9.0 * f_i3[j]);
        }
        let x_next = x0 + (x1 - x0) * ((step + 1) as f64) / (n as f64);
        let mut f_pred = call_rhs(&mut rhs, x_next, &predicted)?;
        let mut corrected = vec![0.0; m];
        for _ in 0..2 {
            for j in 0..m {
                corrected[j] =
                    y[j] + h / 24.0 * (9.0 * f_pred[j] + 19.0 * f_i[j] - 5.0 * f_i1[j] + f_i2[j]);
            }
            f_pred = call_rhs(&mut rhs, x_next, &corrected)?;
        }
        y = corrected;
        derivatives.push(f_pred);
        rows.push((x_next, y.clone()));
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

fn dp5_step<F>(
    rhs: &mut F,
    x: f64,
    y: &[f64],
    h: f64,
    atol: f64,
    rtol: f64,
) -> Result<(Vec<f64>, f64), ValueError>
where
    F: FnMut(f64, &[f64]) -> Result<Vec<f64>, ValueError>,
{
    let m = y.len();
    let k1 = call_rhs(rhs, x, y)?;
    let y2 = axpy(y, h, &[&k1], &[DP_A21]);
    let k2 = call_rhs(rhs, x + h * 0.2, &y2)?;
    let y3 = axpy(y, h, &[&k1, &k2], &[DP_A31, DP_A32]);
    let k3 = call_rhs(rhs, x + h * 0.3, &y3)?;
    let y4 = axpy(y, h, &[&k1, &k2, &k3], &[DP_A41, DP_A42, DP_A43]);
    let k4 = call_rhs(rhs, x + h * 0.8, &y4)?;
    let y5 = axpy(
        y,
        h,
        &[&k1, &k2, &k3, &k4],
        &[DP_A51, DP_A52, DP_A53, DP_A54],
    );
    let k5 = call_rhs(rhs, x + h * (8.0 / 9.0), &y5)?;
    let y6 = axpy(
        y,
        h,
        &[&k1, &k2, &k3, &k4, &k5],
        &[DP_A61, DP_A62, DP_A63, DP_A64, DP_A65],
    );
    let k6 = call_rhs(rhs, x + h, &y6)?;
    let y7 = axpy(
        y,
        h,
        &[&k1, &k2, &k3, &k4, &k5, &k6],
        &[DP_B1, 0.0, DP_B3, DP_B4, DP_B5, DP_B6],
    );
    let k7 = call_rhs(rhs, x + h, &y7)?;
    let mut err_sq = 0.0;
    for j in 0..m {
        let err = h
            * (DP_E1 * k1[j]
                + DP_E3 * k3[j]
                + DP_E4 * k4[j]
                + DP_E5 * k5[j]
                + DP_E6 * k6[j]
                + DP_E7 * k7[j]);
        let scale = atol + rtol * y[j].abs().max(y7[j].abs());
        err_sq += (err / scale) * (err / scale);
    }
    let err_norm = (err_sq / (m as f64)).sqrt();
    if !err_norm.is_finite() {
        return Err(ValueError::NonFiniteResult);
    }
    Ok((y7, err_norm))
}

fn dp5_rows<F>(
    y0: &[f64],
    x0: f64,
    x1: f64,
    n: usize,
    mut rhs: F,
    tol: f64,
) -> Result<Vec<(f64, Vec<f64>)>, ValueError>
where
    F: FnMut(f64, &[f64]) -> Result<Vec<f64>, ValueError>,
{
    let tol_eff = (tol * 1e-5).clamp(1e-10, 1e-8);
    let atol = tol_eff * 1e-3;
    let rtol = tol_eff;
    let span = (x1 - x0).abs();
    let dir = if x1 > x0 { 1.0 } else { -1.0 };
    let mut h = dir * (span / (n as f64));
    let mut x = x0;
    let mut y = y0.to_vec();
    let mut rows = Vec::with_capacity(n + 1);
    rows.push((x0, y.clone()));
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
            let (y_next, err_norm) = dp5_step(&mut rhs, x, &y, h_try, atol, rtol)?;
            if err_norm <= 1.0 {
                let x_next = if clipped { target } else { x + h_try };
                let x_next = if dir * (x_next - target) >= 0.0 {
                    target
                } else {
                    x_next
                };
                x = x_next;
                y = y_next;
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
        rows.push((target, y.clone()));
    }
    Ok(rows)
}

// Radau IIA 3-stage order-5 coefficients.
fn radau_coefficients() -> ([[f64; 3]; 3], [f64; 3]) {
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

fn validate_jacobian(rows: Vec<Vec<f64>>, n: usize) -> Result<Vec<Vec<f64>>, ValueError> {
    if rows.len() != n || rows.iter().any(|row| row.len() != n) {
        return Err(invalid_argument(format!("Jacobian matrix must be {n}x{n}")));
    }
    if rows.iter().flatten().any(|v| !v.is_finite()) {
        return Err(ValueError::NonFiniteResult);
    }
    Ok(rows)
}

fn finite_difference_jacobian<F>(
    rhs: &mut F,
    x: f64,
    y: &[f64],
) -> Result<Vec<Vec<f64>>, ValueError>
where
    F: FnMut(f64, &[f64]) -> Result<Vec<f64>, ValueError>,
{
    let n = y.len();
    let mut jacobian = vec![vec![0.0; n]; n];
    let mut trial = y.to_vec();
    for col in 0..n {
        let h = 1e-7 * (1.0 + y[col].abs());
        let original = y[col];
        trial[col] = original + h;
        let plus = match rhs(x, &trial) {
            Ok(v) if v.len() == n && v.iter().all(|c| c.is_finite()) => Some(v),
            _ => None,
        };
        trial[col] = original - h;
        let minus = match rhs(x, &trial) {
            Ok(v) if v.len() == n && v.iter().all(|c| c.is_finite()) => Some(v),
            _ => None,
        };
        trial[col] = original;
        match (plus, minus) {
            (Some(plus), Some(minus)) => {
                for row in 0..n {
                    jacobian[row][col] = (plus[row] - minus[row]) / (2.0 * h);
                }
            }
            (Some(plus), None) => {
                let base = call_rhs(rhs, x, y)?;
                for row in 0..n {
                    jacobian[row][col] = (plus[row] - base[row]) / h;
                }
            }
            (None, Some(minus)) => {
                let base = call_rhs(rhs, x, y)?;
                for row in 0..n {
                    jacobian[row][col] = (base[row] - minus[row]) / h;
                }
            }
            (None, None) => {
                let base = call_rhs(rhs, x, y)?;
                let _ = base;
                return Err(ValueError::NonFiniteResult);
            }
        }
    }
    Ok(jacobian)
}

type JacobianClosure<'a> = dyn FnMut(f64, &[f64]) -> Result<Vec<Vec<f64>>, ValueError> + 'a;

fn step_jacobian<F>(
    rhs: &mut F,
    user_jac: &mut Option<&mut JacobianClosure<'_>>,
    x: f64,
    y: &[f64],
) -> Result<Vec<Vec<f64>>, ValueError>
where
    F: FnMut(f64, &[f64]) -> Result<Vec<f64>, ValueError>,
{
    let n = y.len();
    if let Some(jacobian) = user_jac.as_mut() {
        let rows = jacobian(x, y)?;
        validate_jacobian(rows, n)
    } else {
        let rows = finite_difference_jacobian(rhs, x, y)?;
        validate_jacobian(rows, n)
    }
}

fn radau_rhs_step<F>(rhs: &mut F, x: f64, state: &[f64]) -> Result<Option<Vec<f64>>, ValueError>
where
    F: FnMut(f64, &[f64]) -> Result<Vec<f64>, ValueError>,
{
    match call_rhs(rhs, x, state) {
        Ok(values) => Ok(Some(values)),
        Err(ValueError::NonFiniteResult) => Ok(None),
        Err(other) => Err(other),
    }
}

fn radau_trial_step<F>(
    rhs: &mut F,
    jacobian: &[Vec<f64>],
    x: f64,
    y: &[f64],
    h: f64,
) -> Result<Option<Vec<f64>>, ValueError>
where
    F: FnMut(f64, &[f64]) -> Result<Vec<f64>, ValueError>,
{
    let m = y.len();
    let (a, c) = radau_coefficients();
    let dim = 3 * m;
    let mut matrix = vec![vec![0.0; dim]; dim];
    for i in 0..3 {
        for k in 0..3 {
            let coeff = h * a[i][k];
            for row in 0..m {
                for col in 0..m {
                    let delta = if i == k && row == col { 1.0 } else { 0.0 };
                    matrix[i * m + row][k * m + col] = delta - coeff * jacobian[row][col];
                }
            }
        }
    }
    let y_scale = y.iter().map(|v| v.abs()).fold(1.0_f64, f64::max);
    let newton_tol = 1e-11 * (1.0 + y_scale);
    let mut z = vec![0.0_f64; dim];
    for _ in 0..14 {
        let mut stage_rhs = Vec::with_capacity(3);
        for i in 0..3 {
            let mut state = y.to_vec();
            for j in 0..m {
                state[j] += z[i * m + j];
            }
            let stage_x = x + c[i] * h;
            let Some(values) = radau_rhs_step(rhs, stage_x, &state)? else {
                return Ok(None);
            };
            stage_rhs.push(values);
        }
        let mut g = vec![0.0_f64; dim];
        for i in 0..3 {
            for row in 0..m {
                let mut sum = 0.0;
                for k in 0..3 {
                    sum += a[i][k] * stage_rhs[k][row];
                }
                g[i * m + row] = z[i * m + row] - h * sum;
            }
        }
        let residual_norm = g.iter().map(|v| v.abs()).fold(0.0_f64, f64::max);
        if residual_norm <= newton_tol {
            let mut next = y.to_vec();
            for j in 0..m {
                next[j] += z[2 * m + j];
            }
            if next.iter().any(|v| !v.is_finite()) {
                return Ok(None);
            }
            return Ok(Some(next));
        }
        let rhs_vec: Vec<f64> = g.iter().map(|v| -v).collect();
        let Some(delta) = solve_linear(matrix.clone(), rhs_vec) else {
            return Ok(None);
        };
        if delta.iter().any(|v| !v.is_finite()) {
            return Ok(None);
        }
        let delta_norm = delta.iter().map(|v| v.abs()).fold(0.0_f64, f64::max);
        for (slot, step) in z.iter_mut().zip(&delta) {
            *slot += step;
        }
        if delta_norm <= newton_tol {
            // Recompute residual once on the next iteration or accept now.
            let mut stage_rhs = Vec::with_capacity(3);
            for i in 0..3 {
                let mut state = y.to_vec();
                for j in 0..m {
                    state[j] += z[i * m + j];
                }
                let Some(values) = radau_rhs_step(rhs, x + c[i] * h, &state)? else {
                    return Ok(None);
                };
                stage_rhs.push(values);
            }
            let mut g_norm = 0.0_f64;
            for i in 0..3 {
                for row in 0..m {
                    let mut sum = 0.0;
                    for k in 0..3 {
                        sum += a[i][k] * stage_rhs[k][row];
                    }
                    g_norm = g_norm.max((z[i * m + row] - h * sum).abs());
                }
            }
            if g_norm <= newton_tol {
                let mut next = y.to_vec();
                for j in 0..m {
                    next[j] += z[2 * m + j];
                }
                if next.iter().any(|v| !v.is_finite()) {
                    return Ok(None);
                }
                return Ok(Some(next));
            }
        }
    }
    Ok(None)
}

fn radau_rows<F>(
    y0: &[f64],
    x0: f64,
    x1: f64,
    n: usize,
    mut rhs: F,
    user_jac: Option<&mut JacobianClosure<'_>>,
    tol: f64,
) -> Result<Vec<(f64, Vec<f64>)>, ValueError>
where
    F: FnMut(f64, &[f64]) -> Result<Vec<f64>, ValueError>,
{
    let tol_eff = (tol * 1e-4).clamp(1e-9, 1e-7);
    let atol = tol_eff * 1e-3;
    let rtol = tol_eff;
    let span = (x1 - x0).abs();
    let dir = if x1 > x0 { 1.0 } else { -1.0 };
    let mut h = dir * (span / (n as f64));
    let mut x = x0;
    let mut y = y0.to_vec();
    let mut rows = Vec::with_capacity(n + 1);
    rows.push((x0, y.clone()));
    let mut total_steps = 0usize;
    let mut user_jac = user_jac;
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
            let jacobian = step_jacobian(&mut rhs, &mut user_jac, x, &y)?;
            let full = radau_trial_step(&mut rhs, &jacobian, x, &y, h_try)?;
            let half = if full.is_some() {
                radau_trial_step(&mut rhs, &jacobian, x, &y, h_try * 0.5)?
            } else {
                None
            };
            let two = if let Some(y_half) = &half {
                radau_trial_step(&mut rhs, &jacobian, x + h_try * 0.5, y_half, h_try * 0.5)?
            } else {
                None
            };
            match (full, two) {
                (Some(y_full), Some(y_two)) => {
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
                        y = y_two;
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
                }
                _ => {
                    // Newton failed: reduce step and retry.
                    h = dir * h_try.abs() * 0.5;
                    if h.abs() <= 1e-15 * (1.0 + x.abs()) {
                        return Err(invalid_argument(
                            "Radau/Stiffb Newton iteration failed at minimum step size",
                        ));
                    }
                }
            }
        }
        rows.push((target, y.clone()));
    }
    Ok(rows)
}

fn parse_derivative_closure<'a, F>(
    x_meta: &'a ScalarMeta,
    states: &'a [ScalarMeta],
    rhs: &'a mut F,
) -> impl FnMut(f64, &[f64]) -> Result<Vec<f64>, ValueError> + 'a
where
    F: FnMut(Value, &[Value]) -> Result<Value, ValueError> + 'a,
{
    move |x: f64, y: &[f64]| -> Result<Vec<f64>, ValueError> {
        let x_value = x_meta.to_value(x)?;
        let y_values = build_values(states, y)?;
        let result = rhs(x_value, &y_values)?;
        parse_derivative_result(&result, states.len(), "a real derivative value")
    }
}

/// Integrate an initial value problem with the fixed-step 4th-order
/// Runge-Kutta method (`rkfixed`), returning the Mathcad solution matrix.
pub fn rkfixed_value<F>(
    y0: &Value,
    x0: &Value,
    x1: &Value,
    n: usize,
    mut rhs: F,
) -> Result<Value, ValueError>
where
    F: FnMut(Value, &[Value]) -> Result<Value, ValueError>,
{
    let input = parse_ode_input(y0, x0, x1)?;
    validate_output_size(n, input.states.len())?;
    let rows = {
        let mut numeric = parse_derivative_closure(&input.x_meta, &input.states, &mut rhs);
        rk4_rows(&input.y0, input.x0, input.x1, n, &mut numeric)?
    };
    build_output_matrix(&rows, &input.x_meta, &input.states)
}

/// Integrate an initial value problem with the adaptive Dormand-Prince
/// RK5(4) method (`Rkadapt`) at `n + 1` equally spaced output points.
pub fn rkadapt_value<F>(
    y0: &Value,
    x0: &Value,
    x1: &Value,
    n: usize,
    mut rhs: F,
    tol: f64,
) -> Result<Value, ValueError>
where
    F: FnMut(Value, &[Value]) -> Result<Value, ValueError>,
{
    let input = parse_ode_input(y0, x0, x1)?;
    validate_output_size(n, input.states.len())?;
    let rows = {
        let mut numeric = parse_derivative_closure(&input.x_meta, &input.states, &mut rhs);
        dp5_rows(&input.y0, input.x0, input.x1, n, &mut numeric, tol)?
    };
    build_output_matrix(&rows, &input.x_meta, &input.states)
}

/// Integrate an initial value problem with the Adams-Bashforth-Moulton
/// predictor-corrector method (`Adams`).
pub fn adams_value<F>(
    y0: &Value,
    x0: &Value,
    x1: &Value,
    n: usize,
    mut rhs: F,
    _tol: f64,
) -> Result<Value, ValueError>
where
    F: FnMut(Value, &[Value]) -> Result<Value, ValueError>,
{
    let input = parse_ode_input(y0, x0, x1)?;
    validate_output_size(n, input.states.len())?;
    let rows = {
        let mut numeric = parse_derivative_closure(&input.x_meta, &input.states, &mut rhs);
        adams_rows(&input.y0, input.x0, input.x1, n, &mut numeric)?
    };
    build_output_matrix(&rows, &input.x_meta, &input.states)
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
    stiff_impl(y0, x0, x1, n, rhs, None, tol)
}

fn stiff_impl<F>(
    y0: &Value,
    x0: &Value,
    x1: &Value,
    n: usize,
    mut rhs: F,
    jacobian: Option<&mut JacobianClosure<'_>>,
    tol: f64,
) -> Result<Value, ValueError>
where
    F: FnMut(Value, &[Value]) -> Result<Value, ValueError>,
{
    let input = parse_ode_input(y0, x0, x1)?;
    validate_output_size(n, input.states.len())?;
    let rows = {
        let mut numeric = parse_derivative_closure(&input.x_meta, &input.states, &mut rhs);
        radau_rows(
            &input.y0,
            input.x0,
            input.x1,
            n,
            &mut numeric,
            jacobian,
            tol,
        )?
    };
    build_output_matrix(&rows, &input.x_meta, &input.states)
}

/// Integrate an initial value problem with the implicit stiff solver using a
/// caller-supplied Jacobian function (`Stiffb`).
pub fn stiffb_value<F, J>(
    y0: &Value,
    x0: &Value,
    x1: &Value,
    n: usize,
    mut rhs: F,
    mut jacobian: J,
    tol: f64,
) -> Result<Value, ValueError>
where
    F: FnMut(Value, &[Value]) -> Result<Value, ValueError>,
    J: FnMut(Value, &[Value]) -> Result<Value, ValueError>,
{
    let input = parse_ode_input(y0, x0, x1)?;
    validate_output_size(n, input.states.len())?;
    let states = input.states.clone();
    let x_meta = input.x_meta.clone();
    let mut jac_closure = |x: f64, y: &[f64]| -> Result<Vec<Vec<f64>>, ValueError> {
        let x_value = x_meta.to_value(x)?;
        let y_values = build_values(&states, y)?;
        let value = jacobian(x_value, &y_values)?;
        let matrix = match &value {
            Value::Matrix(matrix) => {
                if matrix.rows != states.len() || matrix.cols != states.len() {
                    return Err(invalid_argument(format!(
                        "Jacobian matrix must be {}x{}",
                        states.len(),
                        states.len()
                    )));
                }
                let mut rows = vec![vec![0.0; states.len()]; states.len()];
                for row in 0..states.len() {
                    for col in 0..states.len() {
                        rows[row][col] = real_si(
                            &matrix.data[row * states.len() + col],
                            "a real Jacobian entry",
                        )?;
                    }
                }
                rows
            }
            Value::Number(_) | Value::Quantity(_) if states.len() == 1 => {
                vec![vec![real_si(&value, "a real Jacobian entry")?]]
            }
            other => {
                return Err(ValueError::TypeMismatch {
                    expected: "a matrix Jacobian",
                    found: other.kind(),
                });
            }
        };
        Ok(matrix)
    };
    let rows = {
        let mut numeric = parse_derivative_closure(&input.x_meta, &input.states, &mut rhs);
        let dyn_jac: &mut JacobianClosure<'_> = &mut jac_closure;
        radau_rows(
            &input.y0,
            input.x0,
            input.x1,
            n,
            &mut numeric,
            Some(dyn_jac),
            tol,
        )?
    };
    build_output_matrix(&rows, &input.x_meta, &input.states)
}

/// Solve a two-point boundary value problem with the shooting method
/// (`sbval`).
///
/// `v` holds initial guesses for the unknown initial conditions. `load(x1, v)`
/// returns the full initial state at `x1`, `rhs(x, y)` is the derivative
/// function, and `score(x2, y)` returns the boundary-condition residual
/// vector (one entry per unknown in `v`).
pub fn sbval_value<F, L, S>(
    v: &Value,
    x1: &Value,
    x2: &Value,
    mut rhs: F,
    mut load: L,
    mut score: S,
    tol: f64,
) -> Result<Value, ValueError>
where
    F: FnMut(Value, &[Value]) -> Result<Value, ValueError>,
    L: FnMut(Value, &[Value]) -> Result<Value, ValueError>,
    S: FnMut(Value, &[Value]) -> Result<Value, ValueError>,
{
    let v_items = parse_plain_vector(v, "a real scalar")?;
    let v_metas: Vec<ScalarMeta> = v_items.iter().map(|(_, m)| m.clone()).collect();
    let mut guess: Vec<f64> = v_items.iter().map(|(value, _)| *value).collect();
    let (x0_si, x0_meta) = ScalarMeta::from_value(x1, "a real scalar")?;
    let (x1_si, x1_meta) = ScalarMeta::from_value(x2, "a real scalar")?;
    if x0_meta.dim != x1_meta.dim {
        return Err(ValueError::DimensionMismatch);
    }
    if x0_si == x1_si {
        return Err(invalid_argument("sbval endpoint values cannot be the same"));
    }
    let unknown_count = guess.len();
    // Probe load(initial_guess) once to establish state dimension and metadata.
    let v0_values = build_values(&v_metas, &guess)?;
    let x0_value = x0_meta.to_value(x0_si)?;
    let initial_state = load(x0_value.clone(), &v0_values)?;
    let state_metas: Vec<ScalarMeta> =
        parse_state_value(&initial_state, "a real scalar or vector")?
            .into_iter()
            .map(|(_, meta)| meta)
            .collect();
    if state_metas.len() < unknown_count {
        return Err(invalid_argument("too many unknowns for sbval"));
    }
    let state_len = state_metas.len();

    let mut residual_for = |v_trial: &[f64]| -> Result<Vec<f64>, ValueError> {
        let v_values = build_values(&v_metas, v_trial)?;
        let y_start_value = load(x0_value.clone(), &v_values)?;
        let y_start_pairs = parse_state_value(&y_start_value, "a real scalar or vector")?;
        if y_start_pairs.len() != state_len {
            return Err(invalid_argument(
                "sbval load function changed the state vector length",
            ));
        }
        for (idx, (_, meta)) in y_start_pairs.iter().enumerate() {
            if meta.dim != state_metas[idx].dim {
                return Err(ValueError::DimensionMismatch);
            }
        }
        let y_start: Vec<f64> = y_start_pairs.iter().map(|(value, _)| *value).collect();
        let rows = {
            let mut numeric = parse_derivative_closure(&x0_meta, &state_metas, &mut rhs);
            dp5_rows(
                &y_start,
                x0_si,
                x1_si,
                1,
                &mut numeric,
                tol.clamp(1e-12, 1e-8),
            )?
        };
        let end = rows
            .last()
            .ok_or_else(|| invalid_argument("sbval integration produced no solution"))?;
        let end_state = build_values(&state_metas, &end.1)?;
        let end_x_value = x1_meta.to_value(x1_si)?;
        let residual_value = score(end_x_value, &end_state)?;
        let residuals = parse_plain_vector(&residual_value, "a real scalar")?;
        if residuals.len() != unknown_count {
            return Err(invalid_argument(format!(
                "sbval score function must return {unknown_count} residual(s), got {}",
                residuals.len()
            )));
        }
        Ok(residuals.into_iter().map(|(value, _)| value).collect())
    };

    let shooting_tol = (tol * 1e-6).clamp(1e-12, 1e-9);
    let mut residuals = residual_for(&guess)?;
    let mut converged = residuals.iter().map(|r| r.abs()).fold(0.0_f64, f64::max) <= shooting_tol;
    for _ in 0..80 {
        if converged {
            break;
        }
        let mut jacobian = vec![vec![0.0; unknown_count]; unknown_count];
        for col in 0..unknown_count {
            let h = 1e-6 * (1.0 + guess[col].abs());
            let original = guess[col];
            guess[col] = original + h;
            let plus = residual_for(&guess)?;
            guess[col] = original - h;
            let minus = residual_for(&guess)?;
            guess[col] = original;
            for row in 0..unknown_count {
                jacobian[row][col] = (plus[row] - minus[row]) / (2.0 * h);
            }
        }
        let rhs_vec: Vec<f64> = residuals.iter().map(|r| -r).collect();
        let delta = solve_linear(jacobian, rhs_vec).ok_or_else(|| {
            invalid_argument("shooting failed: singular boundary sensitivity matrix")
        })?;
        let mut alpha = 1.0_f64;
        let mut accepted = false;
        let base_norm: f64 = residuals.iter().map(|r| r * r).sum::<f64>().sqrt();
        for _ in 0..30 {
            let trial: Vec<f64> = guess
                .iter()
                .zip(&delta)
                .map(|(g, d)| g + alpha * d)
                .collect();
            let Ok(trial_residuals) = residual_for(&trial) else {
                alpha *= 0.5;
                continue;
            };
            let trial_norm: f64 = trial_residuals.iter().map(|r| r * r).sum::<f64>().sqrt();
            if trial_norm.is_finite() && trial_norm < base_norm {
                guess = trial;
                residuals = trial_residuals;
                accepted = true;
                break;
            }
            alpha *= 0.5;
        }
        if !accepted {
            return Err(invalid_argument(
                "shooting failed: try different initial guess",
            ));
        }
        let max_res = residuals.iter().map(|r| r.abs()).fold(0.0_f64, f64::max);
        if max_res <= shooting_tol {
            converged = true;
            break;
        }
    }
    if !converged {
        return Err(invalid_argument(
            "shooting failed: try different initial guess",
        ));
    }
    Value::vector(
        guess
            .iter()
            .zip(&v_metas)
            .map(|(value, meta)| meta.to_value(*value))
            .collect::<Result<Vec<_>, _>>()?,
    )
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
    if matrix.rows < 2 || matrix.cols < 2 {
        return Err(invalid_argument(
            "ODE solution matrix must have at least two rows and columns",
        ));
    }
    let rows = matrix.rows;
    let cols = matrix.cols;
    let mut xs = Vec::with_capacity(rows);
    let mut x_meta: Option<ScalarMeta> = None;
    let mut state_metas: Option<Vec<ScalarMeta>> = None;
    let mut states: Vec<Vec<f64>> = vec![Vec::with_capacity(rows); cols - 1];
    for row in 0..rows {
        let x_cell = &matrix.data[row * cols];
        let (x_value, meta) = ScalarMeta::from_value(x_cell, "a real scalar")?;
        if let Some(existing) = &x_meta {
            if existing.dim != meta.dim {
                return Err(ValueError::DimensionMismatch);
            }
        } else {
            x_meta = Some(meta);
        }
        xs.push(x_value);
        if state_metas.is_none() {
            let mut metas = Vec::with_capacity(cols - 1);
            for col in 1..cols {
                let (_, meta) =
                    ScalarMeta::from_value(&matrix.data[row * cols + col], "a real scalar")?;
                metas.push(meta);
            }
            state_metas = Some(metas);
        }
        for col in 1..cols {
            states[col - 1].push(real_si(&matrix.data[row * cols + col], "a real scalar")?);
        }
    }
    let x_meta = x_meta.unwrap();
    let state_metas = state_metas.unwrap();
    let (t_si, t_meta) = ScalarMeta::from_value(t, "a real scalar")?;
    if t_meta.dim != x_meta.dim {
        return Err(ValueError::DimensionMismatch);
    }
    let ascending = xs[rows - 1] >= xs[0];
    if ascending {
        if t_si < xs[0] - 1e-12 * (1.0 + xs[0].abs())
            || t_si > xs[rows - 1] + 1e-12 * (1.0 + xs[rows - 1].abs())
        {
            return Err(invalid_argument(
                "Odesolve evaluation point is outside the solution interval",
            ));
        }
    } else if t_si > xs[0] + 1e-12 * (1.0 + xs[0].abs())
        || t_si < xs[rows - 1] - 1e-12 * (1.0 + xs[rows - 1].abs())
    {
        return Err(invalid_argument(
            "Odesolve evaluation point is outside the solution interval",
        ));
    }
    // Locate the containing interval.
    let mut interval = 0usize;
    for row in 0..rows - 1 {
        let (lo, hi) = if ascending {
            (xs[row], xs[row + 1])
        } else {
            (xs[row + 1], xs[row])
        };
        if t_si >= lo && t_si <= hi {
            interval = row;
            break;
        }
        if row == rows - 2 {
            interval = row;
        }
    }
    let start = if rows >= 4 {
        interval.saturating_sub(1).min(rows - 4)
    } else {
        0
    };
    let count = rows.min(4);
    let mut output = Vec::with_capacity(cols - 1);
    for (state_index, values) in states.iter().enumerate() {
        let mut interpolated = 0.0;
        for i in 0..count {
            let idx = start + i;
            let mut basis = 1.0;
            for j in 0..count {
                if i == j {
                    continue;
                }
                let other = start + j;
                let denom = xs[idx] - xs[other];
                if denom == 0.0 {
                    return Err(invalid_argument(
                        "ODE solution independent-variable grid contains duplicate points",
                    ));
                }
                basis *= (t_si - xs[other]) / denom;
            }
            interpolated += basis * values[idx];
        }
        if !interpolated.is_finite() {
            return Err(ValueError::NonFiniteResult);
        }
        output.push(state_metas[state_index].to_value(interpolated)?);
    }
    if output.len() == 1 {
        Ok(output.into_iter().next().unwrap())
    } else {
        Value::vector(output)
    }
}

/// Build an interpolated callable function value (`Value::Function`) from an
/// ODE solution matrix, matching the `Odesolve` helper behavior.
pub fn odesolve_from_table(table: Value) -> Result<Value, ValueError> {
    let mut captured = HashMap::new();
    captured.insert("__odesolve_table".to_string(), table);
    let body = Expr::Call {
        name: "__odesolve_interp".to_string(),
        args: vec![
            Expr::Ident("__odesolve_table".to_string()),
            Expr::Ident("t".to_string()),
        ],
    };
    let function = FunctionValue::new(
        Some("y".to_string()),
        vec!["t".to_string()],
        Arc::new(body),
        Arc::new(captured),
    );
    Ok(Value::Function(Arc::new(function)))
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
    mut rhs: F,
    method: OdeMethod,
    tol: f64,
) -> Result<Value, ValueError>
where
    F: FnMut(Value, &[Value]) -> Result<Value, ValueError>,
{
    let input = parse_ode_input(y0, x0, x1)?;
    validate_output_size(n, input.states.len())?;
    let rows = match method {
        OdeMethod::RkFixed => {
            let mut numeric = parse_derivative_closure(&input.x_meta, &input.states, &mut rhs);
            rk4_rows(&input.y0, input.x0, input.x1, n, &mut numeric)?
        }
        OdeMethod::RkAdapt => {
            let mut numeric = parse_derivative_closure(&input.x_meta, &input.states, &mut rhs);
            dp5_rows(&input.y0, input.x0, input.x1, n, &mut numeric, tol)?
        }
        OdeMethod::Adams => {
            let mut numeric = parse_derivative_closure(&input.x_meta, &input.states, &mut rhs);
            adams_rows(&input.y0, input.x0, input.x1, n, &mut numeric)?
        }
        OdeMethod::Radau | OdeMethod::Stiffb => {
            let mut numeric = parse_derivative_closure(&input.x_meta, &input.states, &mut rhs);
            radau_rows(&input.y0, input.x0, input.x1, n, &mut numeric, None, tol)?
        }
    };
    let table = build_output_matrix(&rows, &input.x_meta, &input.states)?;
    odesolve_from_table(table)
}
