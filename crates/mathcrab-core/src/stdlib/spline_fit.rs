//! Least-squares splines whose number of knots follows from the data
//! (`Spline2`, `Binterp`, `DWS`).
//!
//! The method is the one of Thijsse, Hollanders and Hendrikse, "A practical
//! algorithm for least-squares spline approximation of data containing noise",
//! Computers in Physics 12 (1998) 393. Splines get more and more intervals
//! until the Durbin-Watson statistic finds no trend left in the residuals.
//! Then intervals are taken away again while the knots move to where the curve
//! bends most (de Boor's method), and the fewest that pass the test win.

use std::f64::consts::PI;

use crate::error::ValueError;
use crate::value::Value;

use super::special::regularized_beta;
use super::table::{Table, elements, number, real_with_unit};
use super::util::{real_integer, real_number, two_args, wrong_arity};

/// Probability below which a trend counts as found.
const DEFAULT_LEVEL: f64 = 0.05;

/// Numbers behind the coefficients: deviation, correlation length, statistic
/// and its two probabilities.
const TRAILING: usize = 5;

fn invalid(message: &str) -> ValueError {
    ValueError::InvalidArgument(message.into())
}

/// Dispatch by lowercase name.
pub(crate) fn dispatch(name: &str, args: &[Value]) -> Option<Result<Value, ValueError>> {
    Some(match name {
        "spline2" => spline2(args),
        "binterp" => two_args("Binterp", args).and_then(|(x, b)| binterp(x, b)),
        "dws" => match args {
            [b] => SplineValues::new(b).and_then(|spline| number(spline.statistic)),
            _ => Err(wrong_arity("DWS", "1", args.len())),
        },
        _ => return None,
    })
}

/// Index of the interval that contains `x`; the outer ones go on forever.
fn interval(breaks: &[f64], x: f64) -> usize {
    breaks
        .partition_point(|&at| at <= x)
        .clamp(1, breaks.len() - 1)
        - 1
}

/// Knot `index` of the B-splines, where the ends count `order` times.
fn knot(breaks: &[f64], order: usize, index: usize) -> f64 {
    breaks[index.saturating_sub(order - 1).min(breaks.len() - 1)]
}

/// Values at `x` of the `order` B-splines that are not 0 in `interval`.
fn basis(breaks: &[f64], order: usize, interval: usize, x: f64) -> Vec<f64> {
    let left = interval + order - 1;
    let at = |index| knot(breaks, order, index);
    let mut values = vec![1.0];
    for degree in 1..order {
        let mut next = vec![0.0; degree + 1];
        for (k, value) in values.iter().enumerate() {
            let (low, high) = (at(left + k + 1 - degree), at(left + k + 1));
            let part = value / (high - low);
            next[k] += part * (high - x);
            next[k + 1] += part * (x - low);
        }
        values = next;
    }
    values
}

/// Value and derivatives of a spline at `x`, `count` numbers in all.
fn derivatives(
    breaks: &[f64],
    order: usize,
    coefficients: &[f64],
    x: f64,
    count: usize,
) -> Vec<f64> {
    let interval = interval(breaks, x);
    let left = interval + order - 1;
    let mut parts = coefficients[interval..interval + order].to_vec();
    let mut results = Vec::with_capacity(count);
    for derivative in 0..count {
        let left_order = order.saturating_sub(derivative);
        if left_order == 0 {
            results.push(0.0);
            continue;
        }
        // The basis of a lower order has fewer repeated ends.
        let values = basis(breaks, left_order, interval, x);
        results.push(parts.iter().zip(&values).map(|(c, b)| c * b).sum());
        let degree = left_order - 1;
        parts = (1..parts.len())
            .map(|k| {
                let low = knot(breaks, order, left + k - degree);
                let high = knot(breaks, order, left + k);
                degree as f64 * (parts[k] - parts[k - 1]) / (high - low)
            })
            .collect();
    }
    results
}

/// Data points in the order of x, with the inverse square of each deviation.
struct Data {
    x: Vec<f64>,
    y: Vec<f64>,
    weights: Vec<f64>,
}

#[derive(Clone)]
struct Fit {
    breaks: Vec<f64>,
    coefficients: Vec<f64>,
    /// Deviation of the residuals, negative if the data left some
    /// coefficients open.
    deviation: f64,
    statistic: f64,
    /// The least and the most that the probability of such a statistic can be
    /// without a trend in the residuals.
    probabilities: (f64, f64),
    /// Whether the spline goes through all points.
    exact: bool,
}

impl Fit {
    fn intervals(&self) -> usize {
        self.breaks.len() - 1
    }

    fn usable(&self) -> bool {
        self.deviation > 0.0 || self.exact
    }
}

/// Solves the banded normal equations. Coefficients that the data leave open
/// become 0; the flag tells whether there were any.
fn solve_banded(mut rows: Vec<Vec<f64>>, mut right: Vec<f64>) -> (Vec<f64>, bool) {
    let (count, width) = (rows.len(), rows[0].len());
    let diagonal: Vec<f64> = rows.iter().map(|row| row[0]).collect();
    let mut open = false;
    for k in 0..count {
        if rows[k][0] + diagonal[k] <= diagonal[k] {
            open = true;
            rows[k].fill(0.0);
            continue;
        }
        let pivot = 1.0 / rows[k][0];
        rows[k][0] = pivot;
        for i in 1..width.min(count - k) {
            let ratio = rows[k][i] * pivot;
            for j in 0..width - i {
                let change = ratio * rows[k][i + j];
                rows[k + i][j] -= change;
            }
            rows[k][i] = ratio;
        }
    }
    for k in 0..count {
        for i in 1..width.min(count - k) {
            let change = rows[k][i] * right[k];
            right[k + i] -= change;
        }
    }
    for k in (0..count).rev() {
        right[k] *= rows[k][0];
        for i in 1..width.min(count - k) {
            let change = rows[k][i] * right[k + i];
            right[k] -= change;
        }
    }
    (right, open)
}

impl Data {
    fn fit(&self, order: usize, breaks: Vec<f64>) -> Result<Fit, ValueError> {
        let count = breaks.len() + order - 2;
        let mut rows = vec![vec![0.0; order]; count];
        let mut right = vec![0.0; count];
        let mut values = Vec::with_capacity(self.x.len());
        for ((&x, y), weight) in self.x.iter().zip(&self.y).zip(&self.weights) {
            let interval = interval(&breaks, x);
            let basis = basis(&breaks, order, interval, x);
            for i in 0..order {
                right[interval + i] += weight * basis[i] * y;
                for j in i..order {
                    rows[interval + i][j - i] += weight * basis[i] * basis[j];
                }
            }
            values.push((interval, basis));
        }
        let (coefficients, open) = solve_banded(rows, right);
        let residuals: Vec<f64> = values
            .iter()
            .zip(&self.y)
            .zip(&self.weights)
            .map(|(((interval, basis), y), weight)| {
                let parts = coefficients[*interval..].iter().zip(basis);
                (parts.map(|(c, b)| c * b).sum::<f64>() - y) * weight.sqrt()
            })
            .collect();
        let squares: f64 = residuals.iter().map(|r| r * r).sum();
        let size: f64 = self
            .y
            .iter()
            .zip(&self.weights)
            .map(|(y, w)| y * y * w)
            .sum();
        let exact = squares <= 1e-24 * size;
        let steps: f64 = residuals.windows(2).map(|r| (r[1] - r[0]).powi(2)).sum();
        let statistic = if squares == 0.0 { 2.0 } else { steps / squares };
        let freedom = self.x.len() as f64 - count as f64;
        let deviation = (squares / freedom.max(1.0)).sqrt();
        Ok(Fit {
            breaks,
            coefficients,
            deviation: if open { -deviation } else { deviation },
            statistic,
            probabilities: durbin_watson(statistic, self.x.len(), count)?,
            exact,
        })
    }

    /// Breaks with the same number of points in each interval.
    fn even_breaks(&self, intervals: usize) -> Vec<f64> {
        let last = self.x.len() - 1;
        (0..=intervals)
            .map(|k| {
                let place = (k * last) as f64 / intervals as f64;
                let index = (place as usize).min(last - 1);
                self.x[index] + (place - index as f64) * (self.x[index + 1] - self.x[index])
            })
            .collect()
    }

    /// Breaks that share out the bends of an earlier fit evenly, with at least
    /// one point in every interval.
    fn moved_breaks(&self, order: usize, fit: &Fit, intervals: usize) -> Vec<f64> {
        let (breaks, old) = (&fit.breaks, fit.intervals());
        let (first, last) = (breaks[0], breaks[old]);
        // The highest derivative is constant in each interval. Its jumps
        // stand for the next one.
        let highest: Vec<f64> = (0..old)
            .map(|k| {
                let middle = (breaks[k] + breaks[k + 1]) / 2.0;
                derivatives(breaks, order, &fit.coefficients, middle, order)[order - 1]
            })
            .collect();
        let jumps: Vec<f64> = (1..old)
            .map(|k| ((highest[k] - highest[k - 1]) / (breaks[k + 1] - breaks[k - 1])).abs())
            .collect();
        let density: Vec<f64> = (0..old)
            .map(|k| {
                let left = jumps[k.saturating_sub(1)];
                let right = jumps[k.min(old - 2)];
                (left + right).powf(1.0 / order as f64)
            })
            .collect();
        let mut sums = vec![0.0];
        for k in 0..old {
            sums.push(sums[k] + density[k] * (breaks[k + 1] - breaks[k]));
        }
        let total = sums[old];
        let mut moved = vec![first];
        for k in 1..intervals {
            let share = total * k as f64 / intervals as f64;
            moved.push(if total > 0.0 {
                let j = interval(&sums, share);
                if density[j] == 0.0 {
                    (breaks[j] + breaks[j + 1]) / 2.0
                } else {
                    breaks[j] + (share - sums[j]) / density[j]
                }
            } else {
                first + (last - first) * k as f64 / intervals as f64
            });
        }
        moved.push(last);
        self.spread(&mut moved);
        moved
    }

    /// Moves inner breaks so that no two have the same data points before
    /// them.
    fn spread(&self, breaks: &mut [f64]) {
        let points = self.x.len();
        let last = breaks.len() - 1;
        let middle = |index: usize| (self.x[index] + self.x[index + 1]) / 2.0;
        let place = |x: f64| self.x.partition_point(|&at| at <= x).max(1) - 1;
        let (mut before, mut crowded) = (0, false);
        for at in &mut breaks[1..last] {
            let index = place(*at);
            if index > before {
                before = index;
                continue;
            }
            before += 1;
            if before < points - 1 {
                *at = middle(before);
            } else {
                crowded = true;
                *at = self.x[points - 1];
            }
        }
        if !crowded {
            return;
        }
        // No points were left for the last ones, so make room from the end.
        let mut after = points - 2;
        for at in breaks[1..last].iter_mut().rev() {
            if place(*at) < after || after == 0 {
                break;
            }
            after -= 1;
            *at = middle(after);
        }
    }

    /// The spline with the fewest intervals that leaves no trend.
    fn search(&self, order: usize, level: f64) -> Result<Fit, ValueError> {
        let up = |count: usize| (count * 11 / 10).max(count + 1);
        let down = |count: usize| count * 19 / 20;
        // One point more than coefficients is needed for a deviation.
        let most = self.x.len() - order;
        let mut intervals = 1;
        let mut first = true;
        loop {
            // Which side of the test counts as passed: the most the
            // probability can be is good enough to stop adding intervals.
            let mut fit = self.fit(order, self.even_breaks(intervals))?;
            while first && !fit.exact && fit.probabilities.1 < level && intervals < most {
                intervals = up(intervals).min(most);
                fit = self.fit(order, self.even_breaks(intervals))?;
            }
            first = false;
            let mut series = vec![fit];
            let mut fewer = intervals;
            while fewer > 1 {
                fewer = down(fewer);
                let breaks = match series.last() {
                    Some(fit) if fewer > 1 => self.moved_breaks(order, fit, fewer),
                    _ => self.even_breaks(1),
                };
                series.push(self.fit(order, breaks)?);
            }
            let passes = |strict: bool| {
                let good = |fit: &Fit| {
                    let (least, most) = fit.probabilities;
                    fit.exact || if strict { least } else { most } > level
                };
                // The last one that passes while the next one doesn't.
                let place = (0..series.len()).rev().find(|&k| {
                    let next_fails = series.get(k + 1).is_none_or(|next| !good(next));
                    series[k].usable() && good(&series[k]) && next_fails
                })?;
                Some(series[place].clone())
            };
            if let Some(fit) = passes(true) {
                return Ok(fit);
            }
            let more = up(intervals);
            if more * 2 > self.x.len() || more > most {
                let smallest = series
                    .iter()
                    .filter(|fit| fit.usable())
                    .min_by(|a, b| a.deviation.total_cmp(&b.deviation))
                    .cloned();
                return passes(false)
                    .or(smallest)
                    .ok_or_else(|| invalid("no spline fits this data"));
            }
            intervals = more;
        }
    }
}

/// Bounds for the probability of a Durbin-Watson statistic this small without
/// a trend, from beta distributions with the right mean and variance.
fn durbin_watson(
    statistic: f64,
    points: usize,
    coefficients: usize,
) -> Result<(f64, f64), ValueError> {
    if points < coefficients + 2 {
        // Not enough is left over for a test.
        return Ok((1.0, 1.0));
    }
    let (n, freedom) = (points as f64, (points - coefficients) as f64);
    let cosines = (1..coefficients).map(|k| (PI * k as f64 / n).cos());
    let (sum, squares) = cosines.fold((0.0, 0.0), |(s, t), c| (s + c, t + c * c));
    let mean = sum / freedom;
    let spread = n - 2.0 - 2.0 * squares - 2.0 * freedom * mean * mean;
    let size = freedom * (freedom + 2.0) * (1.0 - mean * mean) / spread - 1.0;
    let (low, high) = (size * (1.0 - mean) / 2.0, size * (1.0 + mean) / 2.0);
    if low.is_nan() || low <= 0.0 || high <= 0.0 {
        return Ok((1.0, 1.0));
    }
    let share = (statistic / 4.0).clamp(0.0, 1.0);
    Ok((
        regularized_beta(high, low, share)?,
        regularized_beta(low, high, share)?,
    ))
}

fn spline2(args: &[Value]) -> Result<Value, ValueError> {
    let [vx, vy, degree, options @ ..] = args else {
        return Err(wrong_arity("Spline2", "3 to 6", args.len()));
    };
    if options.len() > 3 {
        return Err(wrong_arity("Spline2", "3 to 6", args.len()));
    }
    let (vx, vy) = Table::pair(vx, vy)?;
    let order = match real_integer(degree)? {
        degree @ 1..=3 => degree as usize + 1,
        _ => return Err(invalid("the degree must be 1, 2 or 3")),
    };

    // Weights are as long as the data, knots are fewer, and the level is a
    // number.
    let (mut deviations, mut knots, mut level) = (None, None, None);
    for option in options {
        if level.is_some() {
            return Err(invalid("the reject level must be the last argument"));
        }
        if matches!(option, Value::Number(_)) {
            let value = real_number(option)?;
            if !(0.0..=1.0).contains(&value) {
                return Err(invalid("must be between 0 and 1"));
            }
            level = Some(value);
            continue;
        }
        let table = Table::vector(option)?;
        if table.rows == vx.rows && knots.is_none() && deviations.is_none() {
            deviations = Some(table.data);
        } else if table.rows < vx.rows && knots.is_none() {
            vx.like(&table.value(table.data[0])?)?;
            knots = Some(table.data);
        } else {
            return Err(invalid("array size mismatch"));
        }
    }

    let mut points: Vec<[f64; 3]> = (0..vx.rows)
        .map(|k| {
            let deviation = deviations.as_ref().map_or(1.0, |d| d[k]);
            let deviation = if deviation == 0.0 { 1.0 } else { deviation };
            [vx.data[k], vy.data[k], deviation.powi(-2)]
        })
        .collect();
    points.sort_by(|a, b| a[0].total_cmp(&b[0]));
    if let Some(knots) = &mut knots {
        knots.sort_by(f64::total_cmp);
        knots.dedup();
        if knots.len() < 2 {
            return Err(invalid("at least two knots are needed"));
        }
        let (first, last) = (knots[0], knots[knots.len() - 1]);
        points.retain(|point| (first..=last).contains(&point[0]));
    }
    if points.len() <= order {
        return Err(invalid("not enough data points"));
    }
    let column = |k: usize| points.iter().map(|point| point[k]).collect::<Vec<_>>();
    let data = Data {
        x: column(0),
        y: column(1),
        weights: column(2),
    };
    let (first, last) = (data.x[0], data.x[data.x.len() - 1]);
    if first == last {
        return Err(invalid("not enough data points"));
    }
    let fit = match knots {
        Some(mut knots) => {
            // Outer knots beyond the data move to its ends.
            let end = knots.len() - 1;
            knots[0] = first;
            knots[end] = last;
            if knots.windows(2).any(|pair| pair[0] >= pair[1]) {
                return Err(invalid("knots must lie within the data"));
            }
            if knots.len() + order - 2 >= data.x.len() {
                return Err(invalid("too many knots for this data"));
            }
            data.fit(order, knots)?
        }
        None => data.search(order, level.unwrap_or(DEFAULT_LEVEL))?,
    };

    let mut result = vec![number(order as f64)?, number(fit.intervals() as f64)?];
    for &at in &fit.breaks {
        result.push(vx.value(at)?);
    }
    for &coefficient in &fit.coefficients {
        result.push(vy.value(coefficient)?);
    }
    result.push(vy.value(fit.deviation)?);
    result.push(number(0.0)?);
    result.push(number(fit.statistic)?);
    result.push(number(fit.probabilities.1)?);
    result.push(number(fit.probabilities.0)?);
    Value::vector(result)
}

/// A result of `Spline2`, taken apart again.
struct SplineValues {
    order: usize,
    breaks: Table,
    coefficients: Table,
    statistic: f64,
}

impl SplineValues {
    fn new(b: &Value) -> Result<Self, ValueError> {
        let corrupt = || invalid("must be a result of Spline2");
        let (_, cols, items) = elements(b)?;
        let count = |index: usize| {
            let value = items.get(index).and_then(|item| real_integer(item).ok());
            value
                .and_then(|value| usize::try_from(value).ok())
                .filter(|&count| count > 0 && count <= items.len())
                .ok_or_else(corrupt)
        };
        let (order, intervals) = (count(0)?, count(1)?);
        let coefficients = 3 + intervals;
        let end = coefficients + intervals + order - 1;
        if cols != 1 || !(2..=4).contains(&order) || items.len() != end + TRAILING {
            return Err(corrupt());
        }
        let part =
            |from: usize, to: usize| Table::vector(&Value::vector(items[from..to].to_vec())?);
        let breaks = part(2, coefficients)?;
        if breaks.data.windows(2).any(|pair| pair[0] >= pair[1]) {
            return Err(corrupt());
        }
        Ok(Self {
            order,
            breaks,
            coefficients: part(coefficients, end)?,
            statistic: real_with_unit(&items[end + 2])?.0,
        })
    }
}

/// Value and first three derivatives, one row for each and one column for each
/// element of `x`.
fn binterp(x: &Value, b: &Value) -> Result<Value, ValueError> {
    let spline = SplineValues::new(b)?;
    let at = |x: f64| {
        let coefficients = &spline.coefficients.data;
        derivatives(&spline.breaks.data, spline.order, coefficients, x, 4)
    };
    let units = (0..4)
        .map(|k| {
            spline
                .coefficients
                .unit()
                .over_power(spline.breaks.unit(), k)
        })
        .collect::<Result<Vec<_>, _>>()?;
    if matches!(x, Value::Number(_) | Value::Quantity(_)) {
        let values = at(spline.breaks.like(x)?);
        let row = values
            .iter()
            .zip(&units)
            .map(|(&value, unit)| unit.of(value));
        return Value::matrix(1, 4, row.collect::<Result<_, _>>()?);
    }
    let x = Table::vector(x)?;
    spline.breaks.like(&x.value(x.data[0])?)?;
    let columns: Vec<Vec<f64>> = x.data.iter().map(|&x| at(x)).collect();
    let mut items = Vec::with_capacity(4 * columns.len());
    for (k, unit) in units.iter().enumerate() {
        for column in &columns {
            items.push(unit.of(column[k])?);
        }
    }
    Value::matrix(4, columns.len(), items)
}
