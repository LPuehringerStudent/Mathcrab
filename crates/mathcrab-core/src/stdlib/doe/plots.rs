//! Tables for plots.

use super::super::stats::percentile_of_sorted;
use super::*;

/// The averages of `quickscreen` for a plot of effects.
pub(super) fn effects_graph(args: &[Value]) -> Result<Value, ValueError> {
    let (rows, cols, cells) = elements(one_arg("effectsgraph", args)?)?;
    let is_table = rows >= 2 && cols == 4 && string_ref(&cells[3]) == Ok("(+) - (-)");
    if !is_table {
        return Err(invalid("this is no result of quickscreen"));
    }
    let labels = cells[cols..].iter().step_by(cols).cloned().collect();
    let averages = cells[cols..]
        .chunks(cols)
        .flat_map(|row| row[1..3].to_vec());
    Value::vector(vec![
        Value::vector(labels)?,
        Value::matrix(rows - 1, 2, averages.collect())?,
    ])
}

/// For each column of data: the quartiles with the median between them, the
/// ends of the whiskers, and the outliers.
fn boxes(data: &Value) -> Result<(Vec<Vec<f64>>, Vec<Unit>), ValueError> {
    let (_, cols, cells) = elements(data)?;
    let mut boxes = Vec::with_capacity(cols);
    let mut units = Vec::with_capacity(cols);
    for col in 0..cols {
        let mut values = Vec::new();
        let mut unit: Option<Unit> = None;
        for cell in cells[col..].iter().step_by(cols) {
            // Titles and gaps are no data.
            if matches!(cell, Value::Undefined | Value::String(_)) {
                continue;
            }
            let (x, found) = real_with_unit(cell)?;
            if !unit.get_or_insert_with(|| found.clone()).same_kind(&found) {
                return Err(ValueError::DimensionMismatch);
            }
            values.push(x);
        }
        units.push(unit.unwrap_or_else(Unit::plain));
        if values.is_empty() {
            boxes.push(vec![f64::NAN; 5]);
            continue;
        }
        values.sort_by(f64::total_cmp);
        let quartile = |p: f64| percentile_of_sorted(&values, p);
        let (low, high) = (quartile(0.25), quartile(0.75));
        let reach = 1.5 * (high - low);
        let inside = |x: &f64| (low - reach..=high + reach).contains(x);
        let ends = (
            values.iter().copied().find(inside).unwrap_or(low),
            values.iter().rev().copied().find(inside).unwrap_or(high),
        );
        let mut column = vec![low, quartile(0.5), high, ends.0, ends.1];
        column.extend(values.iter().filter(|x| !inside(x)));
        boxes.push(column);
    }
    Ok((boxes, units))
}

/// One column for each column of data, or one row.
fn box_table(boxes: &[Vec<f64>], units: &[Unit], as_rows: bool) -> Result<Value, ValueError> {
    let size = boxes.iter().map(Vec::len).max().unwrap_or(5);
    let cell = |place: usize, col: usize| match boxes[col].get(place) {
        Some(x) if !x.is_nan() => units[col].of(*x),
        _ => Ok(Value::Undefined),
    };
    let (rows, cols) = if as_rows {
        (boxes.len(), size)
    } else {
        (size, boxes.len())
    };
    let cells = (0..rows * cols)
        .map(|at| {
            let (row, col) = (at / cols, at % cols);
            if as_rows {
                cell(col, row)
            } else {
                cell(row, col)
            }
        })
        .collect::<Result<_, _>>()?;
    Value::matrix(rows, cols, cells)
}

pub(super) fn box_plot(args: &[Value]) -> Result<Value, ValueError> {
    let (boxes, units) = boxes(one_arg("boxplot", args)?)?;
    box_table(&boxes, &units, false)
}

pub(super) fn box_plot_graph(args: &[Value]) -> Result<Value, ValueError> {
    let (boxes, units) = boxes(one_arg("boxplotgraph", args)?)?;
    let labels = (0..boxes.len()).map(|col| text(&letter(col))).collect();
    Value::vector(vec![
        Value::vector(labels)?,
        box_table(&boxes, &units, true)?,
    ])
}

/// Causes from the most frequent to the rarest, with the running total in
/// percent.
pub(super) fn pareto(args: &[Value]) -> Result<Value, ValueError> {
    let (_, cols, cells) = elements(one_arg("pareto", args)?)?;
    if cols != 2 {
        return Err(invalid(
            "the data must have a column of names and one of values",
        ));
    }
    let mut unit: Option<Unit> = None;
    let mut rows = Vec::with_capacity(cells.len() / 2);
    for row in cells.chunks(2) {
        let (x, found) = real_with_unit(&row[1])?;
        if !unit.get_or_insert_with(|| found.clone()).same_kind(&found) {
            return Err(ValueError::DimensionMismatch);
        }
        if x <= 0.0 {
            return Err(invalid("the values must be positive"));
        }
        rows.push((x, row));
    }
    rows.sort_by(|a, b| a.0.total_cmp(&b.0));
    rows.reverse();
    let total: f64 = rows.iter().map(|(x, _)| x).sum();
    let count = rows.len();
    let mut sum = 0.0;
    let mut sorted = Vec::with_capacity(3 * count);
    for (place, (x, row)) in rows.into_iter().enumerate() {
        sum += x;
        let percent = if place + 1 == count {
            100.0
        } else {
            100.0 * sum / total
        };
        sorted.extend([row[0].clone(), row[1].clone(), number(percent)?]);
    }
    Value::matrix(count, 3, sorted)
}
