//! Outliers, missing values, ranks, local extrema and principal components.
//!
//! Each function follows the documented behaviour of Mathcad Prime, and the
//! tests compare them with values calculated by it.

use crate::error::ValueError;
use crate::value::{Matrix, Value};

use super::prob::student_t_quantile;
use super::table::{Table, elements, number, real_with_unit};
use super::util::{one_arg, real_integer, real_number, string_ref, two_args, wrong_arity};

/// Largest number of iterations `Nipals` may be asked for.
const MAX_ITERATIONS: i64 = 1_000_000;

fn invalid(message: impl Into<String>) -> ValueError {
    ValueError::InvalidArgument(message.into())
}

/// Dispatch by lowercase name. `origin` is the index of the first element.
pub(crate) fn dispatch(
    original: &str,
    name: &str,
    args: &[Value],
    origin: i64,
) -> Option<Result<Value, ValueError>> {
    Some(match name {
        "grubbs" => two_args("Grubbs", args).and_then(|(v, a)| grubbs(v, a, origin, false)),
        "grubbsclassic" => {
            two_args("GrubbsClassic", args).and_then(|(v, a)| grubbs(v, a, origin, true))
        }
        "threesigma" => one_arg("ThreeSigma", args).and_then(|v| three_sigma(v, origin)),
        "trim" => two_args("trim", args).and_then(|(data, at)| trim(data, at, origin)),
        "marknan" => two_args("markNaN", args).and_then(|(data, at)| mark_nan(data, at, origin)),
        "matchnan" => one_arg("matchNaN", args).and_then(|data| match_nan(data, origin)),
        "filternan" => one_arg("filterNaN", args).and_then(filter_nan),
        "order" => one_arg("order", args).and_then(|v| order(v, origin)),
        "rank" if original == "Rank" => one_arg("Rank", args).and_then(rank),
        "localmax" => local_extrema("localmax", args, |value, other| value > other),
        "localmin" => local_extrema("localmin", args, |value, other| value < other),
        "nipals" => nipals(args),
        "nipals2" => two_args("Nipals2", args).and_then(|(model, more)| nipals2(model, more)),
        "scores" => part("scores", args, 0),
        "loadings" => part("loadings", args, 1),
        "pcavariance" => part("PCAvariance", args, 2),
        "pcaeigenvals" => part("PCAeigenvals", args, 3),
        _ => return None,
    })
}

// ---------------------------------------------------------------------------
// Outliers
// ---------------------------------------------------------------------------

/// Distance of every point from the mean, in standard deviations.
fn deviations(table: &Table) -> Result<Vec<f64>, ValueError> {
    let count = table.data.len();
    if count < 3 {
        return Err(invalid("not enough data points"));
    }
    let mean = table.data.iter().sum::<f64>() / count as f64;
    let squares: f64 = table.data.iter().map(|x| (x - mean).powi(2)).sum();
    let deviation = (squares / count as f64).sqrt();
    // Rounding leaves a little when all are the same.
    if deviation <= 4.0 * f64::EPSILON * mean.abs() {
        return Err(invalid("standard deviation cannot be 0"));
    }
    Ok(table
        .data
        .iter()
        .map(|x| (x - mean).abs() / deviation)
        .collect())
}

/// The point with the largest distance; the first one of several.
fn farthest(distances: &[f64]) -> usize {
    (0..distances.len())
        .reduce(|best, index| {
            if distances[index] > distances[best] {
                index
            } else {
                best
            }
        })
        .unwrap_or(0)
}

/// Index of a point: a number in a vector, a pair in a matrix.
fn index_value(table: &Table, index: usize, origin: i64) -> Result<Value, ValueError> {
    position(
        index / table.cols,
        (table.cols > 1).then_some(index % table.cols),
        origin,
    )
}

fn position(row: usize, col: Option<usize>, origin: i64) -> Result<Value, ValueError> {
    let shifted = |index: usize| number((origin + index as i64) as f64);
    match col {
        None => shifted(row),
        Some(col) => Value::vector(vec![shifted(row)?, shifted(col)?]),
    }
}

/// Points with a distance above `limit`, column by column, or else the one
/// closest to it.
fn beyond(table: &Table, distances: &[f64], limit: f64) -> Vec<usize> {
    let mut found: Vec<usize> = (0..distances.len())
        .filter(|&index| distances[index] > limit)
        .collect();
    found.sort_by_key(|index| (index % table.cols, index / table.cols));
    if found.is_empty() {
        found.push(farthest(distances));
    }
    found
}

fn grubbs(
    data: &Value,
    confidence: &Value,
    origin: i64,
    only_farthest: bool,
) -> Result<Value, ValueError> {
    let table = Table::new(data)?;
    let confidence = real_number(confidence)?;
    if !(0.0..=1.0).contains(&confidence) {
        return Err(invalid("must be between 0 and 1"));
    }
    let distances = deviations(&table)?;
    let count = distances.len() as f64;
    let level = (1.0 - confidence) / (2.0 * count);
    let largest = (count - 1.0) / count.sqrt();
    let limit = if level == 0.0 {
        largest
    } else {
        let t = student_t_quantile(level, count - 2.0)?;
        largest * (t * t / (count - 2.0 + t * t)).sqrt()
    };
    let found = if only_farthest {
        vec![farthest(&distances)]
    } else {
        beyond(&table, &distances, limit)
    };
    let mut rows = Vec::with_capacity(3 * found.len());
    for &index in &found {
        rows.push(index_value(&table, index, origin)?);
        rows.push(number(distances[index])?);
        rows.push(number(limit - distances[index])?);
    }
    Value::matrix(found.len(), 3, rows)
}

fn three_sigma(data: &Value, origin: i64) -> Result<Value, ValueError> {
    let table = Table::new(data)?;
    let distances = deviations(&table)?;
    let found = beyond(&table, &distances, 3.0);
    let mut rows = Vec::with_capacity(2 * found.len());
    for &index in &found {
        rows.push(index_value(&table, index, origin)?);
        rows.push(number(distances[index])?);
    }
    Value::matrix(found.len(), 2, rows)
}

// ---------------------------------------------------------------------------
// Rows and missing values
// ---------------------------------------------------------------------------

/// Position in an axis of `len` elements.
fn offset(index: &Value, len: usize, origin: i64) -> Result<usize, ValueError> {
    let index = real_integer(index)?;
    index
        .checked_sub(origin)
        .and_then(|offset| usize::try_from(offset).ok())
        .filter(|&offset| offset < len)
        .ok_or_else(|| invalid("index out of bounds"))
}

/// The indices in `at`: numbers, or pairs of a row and a column.
fn positions(
    at: &Value,
    rows: usize,
    cols: usize,
    origin: i64,
) -> Result<Vec<(usize, Option<usize>)>, ValueError> {
    let items = match at {
        Value::Number(_) => vec![at.clone()],
        _ => elements(at)?.2,
    };
    let position = |item: &Value| match item {
        Value::Vector(_) | Value::Matrix(_) => match &elements(item)?.2[..] {
            [row, col] => Ok((offset(row, rows, origin)?, Some(offset(col, cols, origin)?))),
            _ => Err(invalid("must be a row and a column index")),
        },
        _ => Ok((offset(item, rows, origin)?, None)),
    };
    items.iter().map(position).collect()
}

/// The rows of `data` for which `keep` holds.
fn rows_where(data: &Value, keep: impl Fn(usize) -> bool) -> Result<Value, ValueError> {
    let (_, cols, items) = elements(data)?;
    let kept: Vec<Value> = items
        .into_iter()
        .enumerate()
        .filter_map(|(index, item)| keep(index / cols).then_some(item))
        .collect();
    if kept.is_empty() {
        return Err(invalid("resulting matrix is empty"));
    }
    match data {
        Value::Matrix(_) => Value::matrix(kept.len() / cols, cols, kept),
        _ => Value::vector(kept),
    }
}

fn trim(data: &Value, at: &Value, origin: i64) -> Result<Value, ValueError> {
    let (rows, cols, _) = elements(data)?;
    let mut keep = vec![true; rows];
    for (row, _) in positions(at, rows, cols, origin)? {
        keep[row] = false;
    }
    rows_where(data, |row| keep[row])
}

fn mark_nan(data: &Value, at: &Value, origin: i64) -> Result<Value, ValueError> {
    let (rows, cols, mut items) = elements(data)?;
    // Two plain numbers are one element of a matrix.
    let one_element = cols > 1
        && matches!(at, Value::Vector(_) | Value::Matrix(_))
        && elements(at)?
            .2
            .iter()
            .all(|item| matches!(item, Value::Number(_)));
    let marked = if one_element {
        positions(&Value::vector(vec![at.clone()])?, rows, cols, origin)?
    } else {
        positions(at, rows, cols, origin)?
    };
    for (row, col) in marked {
        items[row * cols + col.unwrap_or(0)] = Value::Undefined;
    }
    match data {
        Value::Matrix(_) => Value::matrix(rows, cols, items),
        _ => Value::vector(items),
    }
}

fn match_nan(data: &Value, origin: i64) -> Result<Value, ValueError> {
    let (rows, cols, items) = elements(data)?;
    let mut found = Vec::new();
    for col in 0..cols {
        for row in 0..rows {
            if matches!(items[row * cols + col], Value::Undefined) {
                found.push(position(row, (cols > 1).then_some(col), origin)?);
            }
        }
    }
    if found.is_empty() {
        return Err(invalid("no matching values found"));
    }
    Value::vector(found)
}

fn filter_nan(data: &Value) -> Result<Value, ValueError> {
    let (_, cols, items) = elements(data)?;
    rows_where(data, |row| {
        let row = &items[row * cols..(row + 1) * cols];
        !row.iter().any(|item| matches!(item, Value::Undefined))
    })
}

// ---------------------------------------------------------------------------
// Ranks
// ---------------------------------------------------------------------------

/// Indices of the elements from the smallest to the largest. Imaginary parts
/// don't count, and equal elements stay in their order.
fn sorted_indices(v: &Value) -> Result<(Vec<usize>, Vec<f64>), ValueError> {
    let (_, cols, items) = elements(v)?;
    if cols != 1 {
        return Err(ValueError::TypeMismatch {
            expected: "a vector",
            found: v.kind(),
        });
    }
    let mut dimension = None;
    let mut reals = Vec::with_capacity(items.len());
    for item in &items {
        let (value, dim) = match item {
            Value::Number(value) => (value.re(), None),
            Value::Quantity(quantity) => (quantity.value.re(), Some(quantity.dim)),
            other => real_with_unit(other).map(|(value, _)| (value, None))?,
        };
        if *dimension.get_or_insert(dim) != dim {
            return Err(ValueError::DimensionMismatch);
        }
        reals.push(value);
    }
    let mut indices: Vec<usize> = (0..reals.len()).collect();
    indices.sort_by(|&a, &b| reals[a].total_cmp(&reals[b]));
    Ok((indices, reals))
}

fn order(v: &Value, origin: i64) -> Result<Value, ValueError> {
    let (indices, _) = sorted_indices(v)?;
    let mut places = vec![0; indices.len()];
    for (place, &index) in indices.iter().enumerate() {
        places[index] = place;
    }
    let places = places
        .into_iter()
        .map(|place| position(place, None, origin));
    Value::vector(places.collect::<Result<_, _>>()?)
}

/// Ranks from 1 up, with their mean for equal elements.
fn rank(v: &Value) -> Result<Value, ValueError> {
    let (indices, reals) = sorted_indices(v)?;
    let ranks = ranks_of_sorted(&indices, &reals).0;
    Value::vector(ranks.into_iter().map(number).collect::<Result<_, _>>()?)
}

/// Ranks of values whose sorted indices are known, and the sizes of the groups
/// of equal ones.
pub(crate) fn ranks_of_sorted(indices: &[usize], values: &[f64]) -> (Vec<f64>, Vec<usize>) {
    let mut ranks = vec![0.0; values.len()];
    let mut groups = Vec::new();
    let mut start = 0;
    while start < indices.len() {
        let value = values[indices[start]];
        let same = indices[start..]
            .iter()
            .take_while(|&&index| values[index] == value)
            .count()
            .max(1);
        for &index in &indices[start..start + same] {
            ranks[index] = (2 * start + same + 1) as f64 / 2.0;
        }
        groups.push(same);
        start += same;
    }
    (ranks, groups)
}

// ---------------------------------------------------------------------------
// Local extrema
// ---------------------------------------------------------------------------

/// `localmax` and `localmin`: points for which `beats` holds against every
/// other one in the window around them.
fn local_extrema(
    name: &str,
    args: &[Value],
    beats: fn(f64, f64) -> bool,
) -> Result<Value, ValueError> {
    let window = |value: Option<&Value>| match value.map(real_integer).transpose()? {
        None => Ok(1),
        Some(width) if width > 0 => Ok(usize::try_from(width).unwrap_or(usize::MAX)),
        Some(_) => Err(invalid("must be positive integer")),
    };
    let found = match args {
        [data] | [data, _] => {
            let (rows, cols, items) = elements(data)?;
            if cols != 2 {
                return Err(invalid("the data needs two columns, for x and y"));
            }
            let heights = items.iter().skip(1).step_by(2).cloned().collect();
            let heights = Table::vector(&Value::vector(heights)?)?;
            extrema_of(&heights, window(args.get(1))?, beats)
                .into_iter()
                .filter(|&(row, _)| row < rows)
                .flat_map(|(row, _)| items[2 * row..2 * row + 2].to_vec())
                .collect::<Vec<_>>()
        }
        [x, y, z] | [x, y, z, _] => {
            let ((_, _, x), (_, _, y)) = (elements(x)?, elements(y)?);
            let heights = Table::new(z)?;
            // Mathcad has x along the columns and y along the rows.
            if (x.len(), y.len()) != (heights.cols, heights.rows) {
                return Err(invalid(
                    "the matrix needs a column for each x and a row for each y",
                ));
            }
            let mut found = Vec::new();
            for (row, col) in extrema_of(&heights, window(args.get(3))?, beats) {
                let height = heights.value(heights.at(row, col))?;
                found.extend([x[col].clone(), y[row].clone(), height]);
            }
            found
        }
        _ => return Err(wrong_arity(name, "1 to 4", args.len())),
    };
    if found.is_empty() {
        return Err(invalid("no local extrema found"));
    }
    let cols = if args.len() < 3 { 2 } else { 3 };
    Value::matrix(found.len() / cols, cols, found)
}

/// Rows and columns of the extrema, column by column.
fn extrema_of(heights: &Table, window: usize, beats: fn(f64, f64) -> bool) -> Vec<(usize, usize)> {
    let around = |index: usize, len: usize| {
        index.saturating_sub(window)..index.saturating_add(window).saturating_add(1).min(len)
    };
    let mut found = Vec::new();
    for col in 0..heights.cols {
        for row in 0..heights.rows {
            let height = heights.at(row, col);
            let wins = around(row, heights.rows).all(|r| {
                around(col, heights.cols)
                    .all(|c| (r, c) == (row, col) || beats(height, heights.at(r, c)))
            });
            if wins {
                found.push((row, col));
            }
        }
    }
    found
}

// ---------------------------------------------------------------------------
// Principal components
// ---------------------------------------------------------------------------

/// A model with one score and one loading vector per component.
struct Components {
    /// Centred data, row by row.
    data: Table,
    scores: Vec<Vec<f64>>,
    loadings: Vec<Vec<f64>>,
    eigenvalues: Vec<f64>,
    iterations: i64,
    accuracy: f64,
    scaled: bool,
}

fn nipals(args: &[Value]) -> Result<Value, ValueError> {
    let [data, count, iterations, scale, accuracy] = args else {
        return Err(wrong_arity("Nipals", "5", args.len()));
    };
    let mut data = Table::new(data)?;
    let count = component_count(count, 1, data.cols)?;
    let iterations = real_integer(iterations)?;
    if !(1..=MAX_ITERATIONS).contains(&iterations) {
        return Err(invalid(format!(
            "the number of iterations must be between 1 and {MAX_ITERATIONS}"
        )));
    }
    let scale = string_ref(scale)?;
    let scaled = scale.eq_ignore_ascii_case("scale");
    if !scaled && !scale.eq_ignore_ascii_case("noscale") {
        return Err(invalid(
            "invalid scale option: use \"scale\" or \"noscale\"",
        ));
    }
    let accuracy = real_number(accuracy)?;
    if accuracy < 0.0 {
        return Err(invalid("must be non-negative"));
    }
    for col in 0..data.cols {
        let column = || (0..data.rows).map(|row| data.at(row, col));
        let mean = column().sum::<f64>() / data.rows as f64;
        let squares: f64 = column().map(|x| (x - mean).powi(2)).sum();
        let deviation = (squares / (data.rows.max(2) - 1) as f64).sqrt();
        let unit = if scaled && deviation > 0.0 {
            deviation
        } else {
            1.0
        };
        for row in 0..data.rows {
            let index = row * data.cols + col;
            data.data[index] = (data.data[index] - mean) / unit;
        }
    }
    let mut model = Components {
        data,
        scores: Vec::new(),
        loadings: Vec::new(),
        eigenvalues: Vec::new(),
        iterations,
        accuracy,
        scaled,
    };
    model.add(count)?;
    model.value()
}

fn component_count(value: &Value, least: usize, most: usize) -> Result<usize, ValueError> {
    usize::try_from(real_integer(value)?)
        .ok()
        .filter(|count| (least..=most).contains(count))
        .ok_or_else(|| {
            invalid(format!(
                "the number of components must be between {least} and {most}"
            ))
        })
}

fn nipals2(model: &Value, more: &Value) -> Result<Value, ValueError> {
    let mut model = Components::from_value(model)?;
    let left = model.data.cols.saturating_sub(model.scores.len());
    model.add(component_count(more, 0, left)?)?;
    model.value()
}

fn part(name: &str, args: &[Value], index: usize) -> Result<Value, ValueError> {
    Ok(model_parts(one_arg(name, args)?)?[index].clone())
}

/// The six parts of a result of `Nipals`.
fn model_parts(model: &Value) -> Result<&[Value], ValueError> {
    let parts = match model {
        Value::Vector(items) => &items[..],
        Value::Matrix(matrix) if matrix.cols == 1 => &matrix.data[..],
        _ => &[],
    };
    let is_array = |part: &Value| matches!(part, Value::Vector(_) | Value::Matrix(_));
    if parts.len() == 6 && parts.iter().all(is_array) {
        Ok(parts)
    } else {
        Err(invalid("must be a result of Nipals or Nipals2"))
    }
}

impl Components {
    fn from_value(model: &Value) -> Result<Self, ValueError> {
        let damaged = || invalid("must be a result of Nipals or Nipals2");
        let parts = model_parts(model)?;
        let tables: Vec<Table> = parts.iter().map(Table::new).collect::<Result<_, _>>()?;
        let [scores, loadings, _, eigenvalues, data, settings] = &tables[..] else {
            return Err(damaged());
        };
        let columns = |table: &Table| -> Vec<Vec<f64>> {
            (0..table.cols)
                .map(|col| (0..table.rows).map(|row| table.at(row, col)).collect())
                .collect()
        };
        let count = eigenvalues.rows;
        if settings.data.len() != 6
            || (scores.rows, scores.cols) != (data.rows, count)
            || (loadings.rows, loadings.cols) != (data.cols, count)
        {
            return Err(damaged());
        }
        Ok(Self {
            scores: columns(scores),
            loadings: columns(loadings),
            eigenvalues: eigenvalues.data.clone(),
            iterations: settings.data[3] as i64,
            accuracy: settings.data[4],
            scaled: settings.data[5] != 0.0,
            data: data.clone(),
        })
    }

    /// Find `count` further components in what the others leave over.
    fn add(&mut self, count: usize) -> Result<(), ValueError> {
        let (rows, cols) = (self.data.rows, self.data.cols);
        let total: f64 = self.data.data.iter().map(|x| x * x).sum();
        let mut rest = self.data.clone();
        for (scores, loadings) in self.scores.iter().zip(&self.loadings) {
            subtract(&mut rest, scores, loadings);
        }
        for _ in 0..count {
            let left: f64 = rest.data.iter().map(|x| x * x).sum();
            let (mut scores, mut loadings) = (vec![0.0; rows], vec![0.0; cols]);
            let mut eigenvalue = 0.0;
            // Below this, only rounding errors are left.
            if left > 1e-24 * total {
                loadings = start_direction(&rest);
                let mut passes = 0;
                loop {
                    for (row, score) in rest.data.chunks(cols).zip(&mut scores) {
                        *score = row.iter().zip(&loadings).map(|(x, p)| x * p).sum();
                    }
                    let found: f64 = scores.iter().map(|t| t * t).sum();
                    let accuracy = self.accuracy.max(4.0 * f64::EPSILON);
                    let done = (found - eigenvalue).abs() <= accuracy * found;
                    eigenvalue = found;
                    if done {
                        break;
                    }
                    if passes == self.iterations {
                        return Err(invalid(
                            "no convergence: allow more iterations or a lower accuracy",
                        ));
                    }
                    passes += 1;
                    loadings = vec![0.0; cols];
                    for (row, score) in rest.data.chunks(cols).zip(&scores) {
                        for (loading, x) in loadings.iter_mut().zip(row) {
                            *loading += score * x;
                        }
                    }
                    normalise(&mut loadings);
                }
                subtract(&mut rest, &scores, &loadings);
            }
            self.scores.push(scores);
            self.loadings.push(loadings);
            self.eigenvalues.push(eigenvalue);
        }
        Ok(())
    }

    fn value(&self) -> Result<Value, ValueError> {
        let count = self.eigenvalues.len();
        let columns = |columns: &[Vec<f64>], rows: usize| {
            let items = (0..rows).flat_map(|row| columns.iter().map(move |column| column[row]));
            let items = items.map(number).collect::<Result<_, _>>()?;
            Matrix::new(rows, count, items).map(Value::Matrix)
        };
        let vector = |values: Vec<f64>| {
            Value::vector(values.into_iter().map(number).collect::<Result<_, _>>()?)
        };
        let total: f64 = self.data.data.iter().map(|x| x * x).sum();
        let mut explained = 0.0;
        let variance = self.eigenvalues.iter().map(|eigenvalue| {
            explained += eigenvalue;
            if total > 0.0 { explained / total } else { 0.0 }
        });
        let data = self.data.data.iter().map(|&x| number(x));
        Value::vector(vec![
            columns(&self.scores, self.data.rows)?,
            columns(&self.loadings, self.data.cols)?,
            vector(variance.collect())?,
            vector(self.eigenvalues.clone())?,
            Value::matrix(
                self.data.rows,
                self.data.cols,
                data.collect::<Result<_, _>>()?,
            )?,
            vector(vec![
                self.data.cols as f64,
                self.data.rows as f64,
                count as f64,
                self.iterations as f64,
                self.accuracy,
                f64::from(u8::from(self.scaled)),
            ])?,
        ])
    }
}

/// The first row, so that its score is positive as in Mathcad, or the longest
/// one if there is nothing in the first.
fn start_direction(rest: &Table) -> Vec<f64> {
    let length = |row: &[f64]| row.iter().map(|x| x * x).sum::<f64>();
    let rows = || rest.data.chunks(rest.cols);
    let longest = rows().map(length).fold(0.0, f64::max);
    let row = rows()
        .next()
        .filter(|row| length(row) > 1e-20 * longest)
        .or_else(|| rows().max_by(|a, b| length(a).total_cmp(&length(b))));
    let mut direction = row.map(<[f64]>::to_vec).unwrap_or_default();
    normalise(&mut direction);
    direction
}

fn normalise(vector: &mut [f64]) {
    let length = vector.iter().map(|x| x * x).sum::<f64>().sqrt();
    if length > 0.0 {
        vector.iter_mut().for_each(|x| *x /= length);
    }
}

fn subtract(rest: &mut Table, scores: &[f64], loadings: &[f64]) {
    for (row, score) in rest.data.chunks_mut(loadings.len()).zip(scores) {
        for (x, loading) in row.iter_mut().zip(loadings) {
            *x -= score * loading;
        }
    }
}
