//! Values of a 3D or contour expression over range variables, such as
//! `f(u, v)` with `u := 0, 0.1..2` defined above the plot.

use mathcrab_core::{Environment, Expr, RangeValue, Value, ValueError};

use crate::contour::sample_grid;
use crate::error::PlotError;
use crate::specialize::specialize;

/// Largest number of nodes of a surface over ranges.
const MAX_NODES: usize = 100_000;

/// One value for each combination of one or two ranges.
pub(crate) struct RangeGrid {
    /// Values of the first range, which is the x axis of a surface.
    pub xs: Vec<Value>,
    /// Values of the second range, or a single placeholder without one.
    pub ys: Vec<Value>,
    /// Whether there are two ranges.
    pub is_surface: bool,
    /// Results row by row, the first range running fastest. `None` where the
    /// expression has no value.
    pub values: Vec<Option<Value>>,
}

fn elements(range: &RangeValue) -> Result<Vec<Value>, PlotError> {
    (0..range.len())
        .map(|index| {
            range.element(index).map_err(|error| PlotError::Evaluation {
                context: "range variable".to_string(),
                message: error.to_string(),
            })
        })
        .collect()
}

/// Evaluate `expr` over the range variables it names, in the order in which
/// they appear. `None` when it names none.
pub(crate) fn evaluate_over_ranges(
    expr: &Expr,
    env: &Environment,
    used: &mut usize,
    max: usize,
) -> Result<Option<RangeGrid>, PlotError> {
    let mut ranges: Vec<(&str, &RangeValue)> = Vec::new();
    for name in expr.mentioned_names() {
        if let Some(Value::Range(range)) = env.get(name)
            && !ranges.iter().any(|(known, _)| *known == name)
        {
            ranges.push((name, range));
        }
    }
    let (first, second) = match ranges.as_slice() {
        [] => return Ok(None),
        [first] => (*first, None),
        [first, second] => (*first, Some(*second)),
        more => {
            return Err(PlotError::InvalidConfiguration(format!(
                "a surface uses two range variables, and this expression has {}",
                more.len()
            )));
        }
    };
    let count = first
        .1
        .len()
        .saturating_mul(second.map_or(1, |(_, range)| range.len()));
    if count > MAX_NODES {
        return Err(PlotError::LimitExceeded {
            what: "points of a surface",
            limit: MAX_NODES,
            requested: count,
        });
    }
    let xs = elements(first.1)?;
    let ys = match second {
        Some((_, range)) => elements(range)?,
        None => vec![Value::Undefined],
    };
    let names: Vec<&str> = ranges.iter().map(|(name, _)| *name).collect();
    let (env, [expr]) = specialize([expr], env, &names);
    let values = sample_grid(
        xs.len(),
        ys.len(),
        &expr,
        &env,
        used,
        max,
        |local, column, row| {
            if let (0, Some((name, _))) = (column, second) {
                local.define(name.to_string(), ys[row].clone());
            }
            local.define(first.0.to_string(), xs[column].clone());
            match local.eval(&expr) {
                Ok(value) => Ok(Some(value)),
                Err(ValueError::UndefinedVariable(name)) => Err(PlotError::Evaluation {
                    context: "plot over ranges".to_string(),
                    message: format!("{name} is not defined"),
                }),
                Err(error) if crate::plot3d::is_domain_error(&error) => Ok(None),
                Err(error) => Err(PlotError::Evaluation {
                    context: "plot over ranges".to_string(),
                    message: error.to_string(),
                }),
            }
        },
    )?;
    Ok(Some(RangeGrid {
        xs,
        ys,
        is_surface: second.is_some(),
        values,
    }))
}
