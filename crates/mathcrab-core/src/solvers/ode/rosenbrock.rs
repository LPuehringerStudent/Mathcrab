//! Rosenbrock integration of stiff systems with the Kaps-Rentrop method of
//! order 4(3) and Shampine's coefficients (Shampine, "Implementation of
//! Rosenbrock methods", ACM TOMS 8, 1982).

use crate::error::ValueError;

use super::super::MAX_ODE_STEPS;
use super::{
    Derivative, ErrorScale, JacobianClosure, NewtonMatrix, SolutionRows, System, invalid_argument,
};

const GAMMA: f64 = 0.5;
/// Position of each stage within the step.
const NODES: [f64; 4] = [0.0, 1.0, 0.6, 0.6];
/// Weights of the earlier stages in the state of each stage.
const STATE: [[f64; 3]; 4] = [
    [0.0; 3],
    [2.0, 0.0, 0.0],
    [48.0 / 25.0, 6.0 / 25.0, 0.0],
    [48.0 / 25.0, 6.0 / 25.0, 0.0],
];
/// Weights of the earlier stages in the right-hand side of each stage.
const COUPLING: [[f64; 3]; 4] = [
    [0.0; 3],
    [-8.0, 0.0, 0.0],
    [372.0 / 25.0, 12.0 / 5.0, 0.0],
    [-112.0 / 125.0, -54.0 / 125.0, -2.0 / 5.0],
];
/// Weight of the partial derivative by the independent variable.
const PARTIAL: [f64; 4] = [0.5, -1.5, 121.0 / 50.0, 29.0 / 250.0];
const SOLUTION: [f64; 4] = [19.0 / 9.0, 0.5, 25.0 / 108.0, 125.0 / 108.0];
const ERROR: [f64; 4] = [17.0 / 54.0, 7.0 / 36.0, 0.0, 125.0 / 108.0];

/// Integrate from `x0` to `x1` and record `n + 1` equally spaced points.
///
/// `partials(x, y, out)` writes one row per state: the partial derivative by
/// `x` followed by those by every state.
pub(super) fn rosenbrock_rows<D: Derivative>(
    system: &mut System<'_, D>,
    y0: &[f64],
    (x0, x1): (f64, f64),
    n: usize,
    partials: &mut JacobianClosure<'_>,
    tol: f64,
) -> Result<SolutionRows, ValueError> {
    let m = y0.len();
    let rtol = (tol.min(1e-5) * 0.1).max(1e-12);
    let mut scale = ErrorScale::new(rtol, y0);
    let span = x1 - x0;
    let direction = span.signum();
    let mut rows = SolutionRows::new(n + 1, x0, y0);
    let mut y = y0.to_vec();
    let mut slope = vec![0.0; m];
    let mut augmented = vec![0.0; m * (m + 1)];
    let mut matrix = NewtonMatrix::new(m);
    let mut stages = vec![vec![0.0; m]; 4];
    let (mut state, mut f) = (vec![0.0; m], vec![0.0; m]);
    let mut x = x0;
    let mut h = span / n as f64;
    let mut steps = 0usize;
    for index in 1..=n {
        let target = x0 + span * (index as f64) / (n as f64);
        while (target - x) * direction > 4.0 * f64::EPSILON * x0.abs().max(x1.abs()) {
            system.eval(x, &y, &mut slope)?;
            partials(x, &y, &mut augmented)?;
            let wanted = h;
            let mut last = false;
            // Shrink the step until its error is small enough.
            let (error, taken) = loop {
                steps += 1;
                if steps > MAX_ODE_STEPS {
                    return Err(invalid_argument("Stiffr needs too many steps"));
                }
                if (h - (target - x)) * direction >= 0.0 {
                    h = target - x;
                    last = true;
                }
                for row in 0..m {
                    for col in 0..m {
                        let diagonal = if row == col { 1.0 / (GAMMA * h) } else { 0.0 };
                        matrix.lu[row * m + col] = diagonal - augmented[row * (m + 1) + col + 1];
                    }
                }
                let start = (x, y.as_slice(), slope.as_slice());
                let error = if matrix.factor(m) {
                    try_step(
                        system,
                        &matrix,
                        &augmented,
                        start,
                        h,
                        &mut stages,
                        &mut state,
                        &mut f,
                        &scale,
                    )
                } else {
                    Ok(f64::INFINITY)
                };
                match error {
                    Ok(error) if error <= 1.0 => break (error, h),
                    result => {
                        let error = result.as_ref().copied().unwrap_or(f64::INFINITY);
                        h *= (0.9 * error.powf(-1.0 / 3.0)).clamp(0.25, 0.9);
                        last = false;
                        if h.abs() <= 1e-15 * span.abs() {
                            result?;
                            return Err(invalid_argument(
                                "the step size of Stiffr became too small; the solution may \
                                 have a singularity",
                            ));
                        }
                    }
                }
            };
            y.copy_from_slice(&state);
            scale.update(&y);
            x = if last { target } else { x + taken };
            h = taken * (0.9 * error.powf(-0.25)).clamp(0.5, 5.0);
            if last && wanted.abs() > h.abs() {
                h = wanted;
            }
        }
        rows.push(target, &y);
    }
    Ok(rows)
}

/// Compute one step into `state` and return its error relative to the
/// tolerance.
#[allow(clippy::too_many_arguments)]
fn try_step<D: Derivative>(
    system: &mut System<'_, D>,
    matrix: &NewtonMatrix,
    augmented: &[f64],
    (x, y, slope): (f64, &[f64], &[f64]),
    h: f64,
    stages: &mut [Vec<f64>],
    state: &mut [f64],
    f: &mut [f64],
    scale: &ErrorScale,
) -> Result<f64, ValueError> {
    let m = y.len();
    f.copy_from_slice(slope);
    for stage in 0..4 {
        let (done, rest) = stages.split_at_mut(stage);
        // The third and the fourth stage share one evaluation.
        if stage == 1 || stage == 2 {
            for (i, slot) in state.iter_mut().enumerate() {
                let change: f64 = done.iter().zip(STATE[stage]).map(|(g, w)| w * g[i]).sum();
                *slot = y[i] + change;
            }
            system.eval(x + NODES[stage] * h, state, f)?;
        }
        let current = &mut rest[0];
        for (i, slot) in current.iter_mut().enumerate() {
            let coupling: f64 = done
                .iter()
                .zip(COUPLING[stage])
                .map(|(g, w)| w * g[i])
                .sum();
            *slot = f[i] + h * PARTIAL[stage] * augmented[i * (m + 1)] + coupling / h;
        }
        if !matrix.solve(m, current) {
            return Ok(f64::INFINITY);
        }
    }
    let mut error = 0.0_f64;
    for (i, slot) in state.iter_mut().enumerate() {
        let sum =
            |weights: [f64; 4]| -> f64 { stages.iter().zip(weights).map(|(g, w)| w * g[i]).sum() };
        *slot = y[i] + sum(SOLUTION);
        let part = (sum(ERROR) / scale.allowed(i, y[i].abs().max(slot.abs()))).abs();
        if part.is_nan() {
            return Ok(f64::INFINITY);
        }
        error = error.max(part);
    }
    Ok(error)
}
