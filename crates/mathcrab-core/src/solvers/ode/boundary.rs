//! Boundary value problems solved by shooting (`sbval`, `bvalfit`).

use crate::error::ValueError;
use crate::value::Value;

use super::super::ScalarMeta;
use super::{
    StateMetas, System, build_values, dp5_rows, invalid_argument, parse_plain_vector,
    parse_state_value,
};
use crate::solvers::solve_block::solve_linear;

/// Find the unknowns that make `residual` zero with a damped Newton method.
///
/// Each correction uses central differences, so a linear problem converges in
/// one or two iterations.
pub(crate) fn shoot(
    mut guess: Vec<f64>,
    tol: f64,
    mut residual: impl FnMut(&[f64]) -> Result<Vec<f64>, ValueError>,
) -> Result<Vec<f64>, ValueError> {
    let count = guess.len();
    let failed = || invalid_argument("shooting failed: try different initial guess");
    let norm = |values: &[f64]| values.iter().map(|value| value * value).sum::<f64>().sqrt();
    let mut current = residual(&guess)?;
    // The scale of the mismatch also covers results in small units.
    let scale = current
        .iter()
        .chain(&guess)
        .fold(0.0_f64, |scale, value| scale.max(value.abs()))
        .min(1.0);
    let goal = (tol * 1e-6).clamp(1e-12, 1e-9) * if scale > 0.0 { scale } else { 1.0 };
    for _ in 0..80 {
        if norm(&current) <= goal {
            return Ok(guess);
        }
        let mut jacobian = vec![vec![0.0; count]; count];
        for col in 0..count {
            let width = 1e-6 * (scale + guess[col].abs());
            let original = guess[col];
            guess[col] = original + width;
            let plus = residual(&guess)?;
            guess[col] = original - width;
            let minus = residual(&guess)?;
            guess[col] = original;
            for row in 0..count {
                jacobian[row][col] = (plus[row] - minus[row]) / (2.0 * width);
            }
        }
        let target = current.iter().map(|value| -value).collect();
        let delta = solve_linear(jacobian, target).ok_or_else(|| {
            invalid_argument(
                "shooting failed: the boundary conditions do not determine the initial values",
            )
        })?;
        let before = norm(&current);
        let mut fraction = 1.0;
        let accepted = (0..30).any(|_| {
            let trial: Vec<f64> = guess
                .iter()
                .zip(&delta)
                .map(|(value, change)| value + fraction * change)
                .collect();
            fraction *= 0.5;
            match residual(&trial) {
                Ok(next) if norm(&next) < before => {
                    guess = trial;
                    current = next;
                    true
                }
                _ => false,
            }
        });
        if !accepted {
            // Rounding in the integration limits how far the mismatch drops.
            return if before <= goal * 1e4 {
                Ok(guess)
            } else {
                Err(failed())
            };
        }
    }
    Err(failed())
}

/// Everything needed to integrate from one end with trial initial values.
struct Shot<'a> {
    /// Units of the unknown initial values.
    unknowns: &'a [ScalarMeta],
    x_meta: &'a ScalarMeta,
    tol: f64,
}

impl Shot<'_> {
    /// Load the state at `from`, integrate it to `to` and return it there.
    fn fire<F, L>(
        &self,
        rhs: &mut F,
        load: &mut L,
        (from, to): (f64, f64),
        guess: &[f64],
        states: &mut Option<Vec<ScalarMeta>>,
    ) -> Result<Vec<Value>, ValueError>
    where
        F: FnMut(Value, &[Value]) -> Result<Value, ValueError>,
        L: FnMut(Value, &[Value]) -> Result<Value, ValueError>,
    {
        let loaded = load(
            self.x_meta.to_value(from)?,
            &build_values(self.unknowns, guess)?,
        )?;
        let (start, metas): (Vec<f64>, Vec<ScalarMeta>) =
            parse_state_value(&loaded, "a real scalar or vector")?
                .into_iter()
                .unzip();
        let metas = match states {
            Some(known) => {
                if known.len() != metas.len() {
                    return Err(invalid_argument(
                        "the load functions must return vectors of the same length",
                    ));
                }
                if known.iter().zip(&metas).any(|(a, b)| a.dim != b.dim) {
                    return Err(ValueError::DimensionMismatch);
                }
                known.clone()
            }
            None => states.insert(metas).clone(),
        };
        let mut system = System {
            derivative: rhs,
            metas: StateMetas {
                x: self.x_meta,
                states: &metas,
            },
        };
        let tol = self.tol.clamp(1e-12, 1e-8);
        let rows = dp5_rows(start.len(), &mut system, &start, from, to, 1, tol)?;
        build_values(&metas, rows.last_state())
    }
}

/// Endpoints and unknowns of a boundary value problem.
fn parse_ends(points: &[&Value]) -> Result<(Vec<f64>, ScalarMeta), ValueError> {
    let mut numbers = Vec::with_capacity(points.len());
    let mut unit: Option<ScalarMeta> = None;
    for point in points {
        let (number, meta) = ScalarMeta::from_value(point, "a real scalar")?;
        if unit.as_ref().is_some_and(|unit| unit.dim != meta.dim) {
            return Err(ValueError::DimensionMismatch);
        }
        unit.get_or_insert(meta);
        numbers.push(number);
    }
    if numbers[0] == numbers[1] {
        return Err(invalid_argument("the end points cannot be the same"));
    }
    let unit = unit.ok_or_else(|| invalid_argument("end points are missing"))?;
    Ok((numbers, unit))
}

fn parse_score(value: &Value, wanted: usize) -> Result<Vec<f64>, ValueError> {
    let entries = parse_plain_vector(value, "a real scalar")?;
    if entries.len() != wanted {
        return Err(invalid_argument(format!(
            "the score function must return {wanted} value(s), got {}",
            entries.len()
        )));
    }
    Ok(entries.into_iter().map(|(number, _)| number).collect())
}

/// Find the unknown initial values of a two-point boundary value problem
/// (`sbval`).
///
/// `v` holds guesses for the unknown initial values. `load(x1, v)` returns the
/// full state at `x1`, `rhs(x, y)` its derivative, and `score(x2, y)` how far
/// the state at `x2` is from the boundary conditions, with one entry per
/// unknown.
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
    let (guess, unknowns): (Vec<f64>, Vec<ScalarMeta>) =
        parse_plain_vector(v, "a real scalar")?.into_iter().unzip();
    let (ends, x_meta) = parse_ends(&[x1, x2])?;
    let shot = Shot {
        unknowns: &unknowns,
        x_meta: &x_meta,
        tol,
    };
    let count = guess.len();
    let mut states = None;
    let found = shoot(guess, tol, |guess| {
        let end = shot.fire(&mut rhs, &mut load, (ends[0], ends[1]), guess, &mut states)?;
        if end.len() < count {
            return Err(invalid_argument("too many unknowns for sbval"));
        }
        parse_score(&score(x_meta.to_value(ends[1])?, &end)?, count)
    })?;
    Value::vector(build_values(&unknowns, &found)?)
}

/// Find the unknown initial values at both ends of a boundary value problem
/// whose solution is fitted at a point between them (`bvalfit`).
///
/// `loads` return the full state at `x1` and `x2` from the guesses `v1` and
/// `v2`; `score(xf, y)` returns what has to agree at `xf`, with one entry per
/// unknown. The result has the values for `v1` in its first column and those
/// for `v2` in the second; a shorter column is filled with zeros.
#[allow(clippy::too_many_arguments)]
pub fn bvalfit_value<F, L1, L2, S>(
    [v1, v2]: [&Value; 2],
    [x1, x2, xf]: [&Value; 3],
    mut rhs: F,
    (mut load1, mut load2): (L1, L2),
    mut score: S,
    tol: f64,
) -> Result<Value, ValueError>
where
    F: FnMut(Value, &[Value]) -> Result<Value, ValueError>,
    L1: FnMut(Value, &[Value]) -> Result<Value, ValueError>,
    L2: FnMut(Value, &[Value]) -> Result<Value, ValueError>,
    S: FnMut(Value, &[Value]) -> Result<Value, ValueError>,
{
    let (mut guess, first): (Vec<f64>, Vec<ScalarMeta>) =
        parse_plain_vector(v1, "a real scalar")?.into_iter().unzip();
    let (more, second): (Vec<f64>, Vec<ScalarMeta>) =
        parse_plain_vector(v2, "a real scalar")?.into_iter().unzip();
    guess.extend(more);
    let (ends, x_meta) = parse_ends(&[x1, x2, xf])?;
    let [start, end, fit] = [ends[0], ends[1], ends[2]];
    if (fit - start) * (fit - end) >= 0.0 {
        return Err(invalid_argument(
            "the fitting point must be between the end points",
        ));
    }
    let shot = |unknowns| Shot {
        unknowns,
        x_meta: &x_meta,
        tol,
    };
    let (left, right) = (shot(&first), shot(&second));
    let count = guess.len();
    let mut states = None;
    let found = shoot(guess, tol, |guess| {
        let (from_left, from_right) = guess.split_at(first.len());
        let near = left.fire(&mut rhs, &mut load1, (start, fit), from_left, &mut states)?;
        let far = right.fire(&mut rhs, &mut load2, (end, fit), from_right, &mut states)?;
        let near = parse_score(&score(x_meta.to_value(fit)?, &near)?, count)?;
        let far = parse_score(&score(x_meta.to_value(fit)?, &far)?, count)?;
        Ok(near
            .iter()
            .zip(&far)
            .map(|(near, far)| near - far)
            .collect())
    })?;
    let (from_left, from_right) = found.split_at(first.len());
    let columns = [
        build_values(&first, from_left)?,
        build_values(&second, from_right)?,
    ];
    let rows = first.len().max(second.len());
    let mut cells = Vec::with_capacity(2 * rows);
    for row in 0..rows {
        for column in &columns {
            cells.push(match column.get(row) {
                Some(value) => value.clone(),
                None => super::super::value_from_real(
                    0.0,
                    mathcrab_units::Dimension::DIMENSIONLESS,
                    None,
                )?,
            });
        }
    }
    Value::matrix(rows, 2, cells)
}
