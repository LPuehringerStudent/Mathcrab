//! Bulirsch-Stoer integration: modified midpoint steps with more and more
//! subdivisions, extrapolated to a step of zero (Hairer, Nørsett, Wanner,
//! "Solving Ordinary Differential Equations I", II.9).

use crate::error::ValueError;

use super::super::MAX_ODE_STEPS;
use super::{Derivative, ErrorScale, SolutionRows, System, invalid_argument};

/// Subdivisions of the step in successive columns of the extrapolation.
const SUBDIVISIONS: [usize; 9] = [2, 4, 6, 8, 10, 12, 14, 16, 18];

/// Column at which the work per step is about right.
const WANTED_COLUMN: usize = 6;

/// One step of Gragg's modified midpoint rule with `count` substeps.
fn midpoint<D: Derivative>(
    system: &mut System<'_, D>,
    (x, y, slope): (f64, &[f64], &[f64]),
    h: f64,
    count: usize,
    out: &mut Vec<f64>,
) -> Result<(), ValueError> {
    let width = h / count as f64;
    let mut before = y.to_vec();
    let mut now: Vec<f64> = y.iter().zip(slope).map(|(y, f)| y + width * f).collect();
    let mut f = vec![0.0; y.len()];
    for index in 1..count {
        system.eval(x + width * index as f64, &now, &mut f)?;
        for ((before, now), f) in before.iter_mut().zip(&mut now).zip(&f) {
            let next = *before + 2.0 * width * f;
            *before = *now;
            *now = next;
        }
    }
    system.eval(x + h, &now, &mut f)?;
    out.clear();
    out.extend(
        before
            .iter()
            .zip(&now)
            .zip(&f)
            .map(|((before, now), f)| 0.5 * (before + now + width * f)),
    );
    Ok(())
}

/// Integrate from `x0` to `x1` and record `n + 1` equally spaced points.
pub(super) fn extrapolation_rows<D: Derivative>(
    system: &mut System<'_, D>,
    y0: &[f64],
    (x0, x1): (f64, f64),
    n: usize,
    tol: f64,
) -> Result<SolutionRows, ValueError> {
    let rtol = (tol.min(1e-5) * 1e-3).max(1e-12);
    let mut scale = ErrorScale::new(rtol, y0);
    let span = x1 - x0;
    let mut rows = SolutionRows::new(n + 1, x0, y0);
    let mut y = y0.to_vec();
    let mut slope = vec![0.0; y.len()];
    let mut table: Vec<Vec<f64>> = vec![Vec::new(); SUBDIVISIONS.len()];
    let mut x = x0;
    let mut h = span / n as f64;
    let mut steps = 0usize;
    for index in 1..=n {
        let target = x0 + span * (index as f64) / (n as f64);
        while (target - x) * span.signum() > 4.0 * f64::EPSILON * x0.abs().max(x1.abs()) {
            system.eval(x, &y, &mut slope)?;
            let wanted = h;
            let clipped = (h - (target - x)) * span.signum() >= 0.0;
            if clipped {
                h = target - x;
            }
            // Halve the step until the extrapolation converges.
            let (column, taken) = loop {
                steps += 1;
                if steps > MAX_ODE_STEPS {
                    return Err(invalid_argument("Bulstoer needs too many steps"));
                }
                match extrapolate(system, (x, &y, &slope), h, &scale, &mut table) {
                    Ok(Some(column)) => break (column, h),
                    result => {
                        h *= 0.5;
                        if h.abs() <= 1e-14 * span.abs() {
                            result?;
                            return Err(invalid_argument(
                                "the step size of Bulstoer became too small; the solution may \
                                 have a singularity",
                            ));
                        }
                    }
                }
            };
            y.clone_from(&table[0]);
            scale.update(&y);
            let whole = clipped && taken == target - x;
            x = if whole { target } else { x + taken };
            h = if column < WANTED_COLUMN {
                taken * 1.5
            } else {
                taken * 0.9
            };
            if whole && wanted.abs() > h.abs() {
                h = wanted;
            }
        }
        rows.push(target, &y);
    }
    Ok(rows)
}

/// Extrapolate one step into `table[0]`. Returns the number of columns used,
/// or `None` when the error stays above the tolerance.
fn extrapolate<D: Derivative>(
    system: &mut System<'_, D>,
    start: (f64, &[f64], &[f64]),
    h: f64,
    scale: &ErrorScale,
    table: &mut [Vec<f64>],
) -> Result<Option<usize>, ValueError> {
    let y = start.1;
    // `table[i]` holds the estimate from subdivisions `i..=column`.
    for (column, &count) in SUBDIVISIONS.iter().enumerate() {
        midpoint(system, start, h, count, &mut table[column])?;
        let mut error = f64::INFINITY;
        for i in (0..column).rev() {
            let ratio = count as f64 / SUBDIVISIONS[i] as f64;
            let factor = 1.0 / (ratio * ratio - 1.0);
            let (low, high) = table.split_at_mut(i + 1);
            error = 0.0_f64;
            for (index, (old, new)) in low[i].iter_mut().zip(&high[0]).enumerate() {
                let next = new + (new - *old) * factor;
                let size = y[index].abs().max(next.abs());
                let change = ((next - new) / scale.allowed(index, size)).abs();
                error = if change.is_nan() {
                    f64::INFINITY
                } else {
                    error.max(change)
                };
                *old = next;
            }
        }
        if column >= 2 && error <= 1.0 {
            return Ok(Some(column));
        }
    }
    Ok(None)
}
