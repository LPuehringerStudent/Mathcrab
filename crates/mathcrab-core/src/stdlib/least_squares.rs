//! Nonlinear and rational curve fitting with confidence limits.

use crate::error::ValueError;
use crate::value::Value;

use super::fitting::{FunctionCall, least_squares, solve_dense};
use super::prob::student_t_quantile;
use super::table::{Table, Unit, elements, number, real_with_unit};
use super::util::{real_integer, real_number, wrong_arity};

/// Largest order of a numerator or denominator.
const MAX_ORDER: i64 = 30;

fn invalid(message: &str) -> ValueError {
    ValueError::InvalidArgument(message.into())
}

/// Functions that call a function of the worksheet.
pub(crate) fn dispatch_callable(
    name: &str,
    args: &[Value],
    call: FunctionCall<'_>,
) -> Result<Value, ValueError> {
    match name {
        "leastsquaresfit" => least_squares_fit(args, call),
        "confidence" => confidence(args, call),
        _ => Err(ValueError::UnknownFunction(name.into())),
    }
}

/// Dispatch by lowercase name.
pub(crate) fn dispatch(name: &str, args: &[Value]) -> Option<Result<Value, ValueError>> {
    Some(match name {
        "rationalfit" => rational_fit("rationalfit", args, false),
        "rationalfitnp" => rational_fit("rationalfitnp", args, true),
        _ => return None,
    })
}

// ---------------------------------------------------------------------------
// The solver
// ---------------------------------------------------------------------------

type Residuals<'a> = &'a dyn Fn(&[f64]) -> Result<Vec<f64>, ValueError>;
type Slopes<'a> = &'a dyn Fn(&[f64]) -> Result<Vec<Vec<f64>>, ValueError>;

/// A sum of squares to minimize. Residuals that can't be calculated mark a
/// point that is not allowed.
struct Problem<'a> {
    residuals: Residuals<'a>,
    /// One row for each residual, one column for each parameter.
    slopes: Slopes<'a>,
    /// Lower and upper bound of each parameter.
    bounds: &'a [(f64, f64)],
    accuracy: f64,
}

fn sum_of_squares(values: &[f64]) -> f64 {
    values.iter().map(|x| x * x).sum()
}

impl Problem<'_> {
    /// Levenberg and Marquardt's method. Parameters at a bound rest there for
    /// as long as the sum would only fall beyond it.
    fn solve(&self, guess: &[f64]) -> Result<Vec<f64>, ValueError> {
        let clamp = |x: f64, (low, high): (f64, f64)| x.max(low).min(high);
        let start = guess.iter().zip(self.bounds);
        let mut point: Vec<f64> = start.map(|(&x, &bound)| clamp(x, bound)).collect();
        let mut residuals = (self.residuals)(&point)?;
        let mut sum = sum_of_squares(&residuals);
        let (mut damping, mut quiet) = (1e-3, 0);
        for _ in 0..500 {
            let slopes = (self.slopes)(&point)?;
            let free: Vec<usize> = (0..point.len())
                .filter(|&k| {
                    let rise: f64 = slopes.iter().zip(&residuals).map(|(s, r)| s[k] * r).sum();
                    let (low, high) = self.bounds[k];
                    !(low >= high
                        || point[k] <= low && rise > 0.0
                        || point[k] >= high && rise < 0.0)
                })
                .collect();
            if free.is_empty() || sum == 0.0 {
                break;
            }
            let lengths: Vec<f64> = free
                .iter()
                .map(|&k| slopes.iter().map(|row| row[k] * row[k]).sum::<f64>().sqrt())
                .map(|length| if length > 0.0 { length } else { 1.0 })
                .collect();
            let mut improved = None;
            while damping < 1e16 {
                // Columns of length 1 make the damping independent of units.
                let scaled = slopes.iter().map(|row| {
                    free.iter()
                        .zip(&lengths)
                        .map(|(&k, l)| row[k] / l)
                        .collect()
                });
                let mut matrix: Vec<Vec<f64>> = scaled.collect();
                let mut right: Vec<f64> = residuals.iter().map(|r| -r).collect();
                for k in 0..free.len() {
                    let mut row = vec![0.0; free.len()];
                    row[k] = f64::sqrt(damping);
                    matrix.push(row);
                    right.push(0.0);
                }
                let step = least_squares(&matrix, &right)?;
                let mut next = point.clone();
                for ((&k, step), length) in free.iter().zip(&step).zip(&lengths) {
                    next[k] = clamp(point[k] + step / length, self.bounds[k]);
                }
                if let Ok(found) = (self.residuals)(&next)
                    && sum_of_squares(&found) <= sum
                {
                    damping = (damping * 0.1).max(1e-15);
                    improved = Some((next, found));
                    break;
                }
                damping *= 10.0;
            }
            let Some((next, found)) = improved else {
                break;
            };
            let change = next
                .iter()
                .zip(&point)
                .map(|(new, old)| (new - old).abs() / new.abs().max(old.abs()).max(1e-300))
                .fold(0.0, f64::max);
            let next_sum = sum_of_squares(&found);
            // In a flat valley, small gains would go on forever.
            quiet = if sum - next_sum <= 1e-11 * sum {
                quiet + 1
            } else {
                0
            };
            let settled = change <= self.accuracy || quiet == 5;
            (point, residuals, sum) = (next, found, next_sum);
            if settled {
                break;
            }
        }
        Ok(point)
    }
}

/// Parameters with the smallest sum of squares of the residuals.
pub(super) fn minimize(residuals: Residuals<'_>, guess: &[f64]) -> Result<Vec<f64>, ValueError> {
    let bounds = vec![(f64::NEG_INFINITY, f64::INFINITY); guess.len()];
    let slopes = |point: &[f64]| numeric_slopes(residuals, &bounds, point);
    Problem {
        residuals,
        slopes: &slopes,
        bounds: &bounds,
        accuracy: 1e-12,
    }
    .solve(guess)
}

/// Differences on both sides, or on one if a side is not allowed.
fn numeric_slopes(
    residuals: Residuals<'_>,
    bounds: &[(f64, f64)],
    point: &[f64],
) -> Result<Vec<Vec<f64>>, ValueError> {
    let here = residuals(point)?;
    let mut slopes = vec![vec![0.0; point.len()]; here.len()];
    for (k, &x) in point.iter().enumerate() {
        let step = 6e-6 * if x == 0.0 { 1.0 } else { x.abs() };
        let at = |x: f64| {
            let (low, high) = bounds[k];
            let mut moved = point.to_vec();
            moved[k] = x;
            let allowed = (low..=high).contains(&x) || low >= high;
            allowed.then(|| residuals(&moved).ok()).flatten()
        };
        let (before, after) = (at(x - step), at(x + step));
        let (from, to, width) = match (before, after) {
            (Some(before), Some(after)) => (before, after, (x + step) - (x - step)),
            (Some(before), None) => (before, here.clone(), x - (x - step)),
            (None, Some(after)) => (here.clone(), after, (x + step) - x),
            (None, None) => return Err(invalid("the fitting function can't be calculated")),
        };
        for ((row, from), to) in slopes.iter_mut().zip(&from).zip(&to) {
            row[k] = (to - from) / width;
        }
    }
    Ok(slopes)
}

/// Half the width of the confidence interval of each parameter, or `None` if
/// the data don't determine the parameters, and the quantile behind it.
fn half_widths(
    slopes: &[Vec<f64>],
    residuals: &[f64],
    level: f64,
) -> Result<(Option<Vec<f64>>, f64), ValueError> {
    let (rows, cols) = (slopes.len(), slopes[0].len());
    let freedom = (rows - cols) as f64;
    let quantile = if level == 0.0 {
        0.0
    } else {
        student_t_quantile(0.5 + level / 2.0, freedom)?
    };
    let lengths: Vec<f64> = (0..cols)
        .map(|k| slopes.iter().map(|row| row[k] * row[k]).sum::<f64>().sqrt())
        .collect();
    if lengths.contains(&0.0) {
        return Ok((None, quantile));
    }
    let normal: Vec<Vec<f64>> = (0..cols)
        .map(|i| {
            (0..cols)
                .map(|j| {
                    let product: f64 = slopes.iter().map(|row| row[i] * row[j]).sum();
                    product / lengths[i] / lengths[j]
                })
                .collect()
        })
        .collect();
    let spread = (sum_of_squares(residuals) / freedom).sqrt();
    let mut widths = Vec::with_capacity(cols);
    for k in 0..cols {
        let mut unit = vec![0.0; cols];
        unit[k] = 1.0;
        let variance = match solve_dense(&normal, &unit) {
            Ok(column) if column[k] > 0.0 && column[k] < 1e14 => column[k],
            _ => return Ok((None, quantile)),
        };
        widths.push(quantile * spread * variance.sqrt() / lengths[k]);
    }
    Ok((Some(widths), quantile))
}

/// Parameters with the ends of their confidence intervals. Without an
/// interval, its ends are missing values.
fn with_limits(point: &[f64], widths: Option<&[f64]>, units: &[Unit]) -> Result<Value, ValueError> {
    let mut items = Vec::with_capacity(3 * point.len());
    for (k, (&x, unit)) in point.iter().zip(units).enumerate() {
        items.push(unit.of(x)?);
        for sign in [-1.0, 1.0] {
            items.push(match widths {
                Some(widths) => unit.of(x + sign * widths[k])?,
                None => Value::Undefined,
            });
        }
    }
    Value::matrix(point.len(), 3, items)
}

fn confidence_level(value: &Value) -> Result<f64, ValueError> {
    let level = real_number(value)?;
    if !(0.0..1.0).contains(&level) {
        return Err(invalid("the confidence level must be from 0 to below 1"));
    }
    Ok(level)
}

// ---------------------------------------------------------------------------
// Optional arguments
// ---------------------------------------------------------------------------

/// Standard deviations, bounds, accuracy and an option word. Each may be left
/// out, but they keep this order.
#[derive(Default)]
struct Options {
    deviations: Option<Vec<f64>>,
    bounds: Option<Vec<[Value; 2]>>,
    accuracy: Option<f64>,
}

impl Options {
    fn new(args: &[Value], points: usize, words: &[&str]) -> Result<Self, ValueError> {
        let mut options = Self::default();
        let mut stage = 0;
        for arg in args {
            let next = match arg {
                Value::String(_) => 4,
                Value::Number(_) | Value::Quantity(_) => 3,
                Value::Matrix(matrix) if matrix.cols == 2 => 2,
                _ => 1,
            };
            if next <= stage {
                return Err(invalid(
                    "optional arguments go in the order deviations, bounds, accuracy",
                ));
            }
            stage = next;
            match arg {
                Value::String(word) if words.iter().any(|w| w.eq_ignore_ascii_case(word)) => {}
                Value::String(_) => return Err(invalid("unknown option")),
                _ if next == 1 => {
                    let deviations = Table::vector(arg)?.data;
                    if deviations.len() != points {
                        return Err(invalid("array size mismatch"));
                    }
                    options.deviations = Some(deviations);
                }
                _ if next == 2 => {
                    let items = elements(arg)?.2;
                    let pairs = items.chunks(2).map(|row| [row[0].clone(), row[1].clone()]);
                    options.bounds = Some(pairs.collect());
                }
                _ => {
                    let accuracy = real_number(arg)?;
                    if accuracy <= 0.0 {
                        return Err(invalid("the accuracy must be positive"));
                    }
                    options.accuracy = Some(accuracy);
                }
            }
        }
        Ok(options)
    }

    /// Factor of each residual. A deviation of 0 counts as 1.
    fn weights(&self, points: usize) -> Vec<f64> {
        match &self.deviations {
            None => vec![1.0; points],
            Some(deviations) => deviations
                .iter()
                .map(|&s| if s == 0.0 { 1.0 } else { 1.0 / s.abs() })
                .collect(),
        }
    }

    /// Bounds of each parameter in SI units. Plain numbers count as values in
    /// SI units, so that `0` works for every parameter.
    fn bounds(&self, units: &[Unit]) -> Result<Vec<(f64, f64)>, ValueError> {
        let Some(rows) = &self.bounds else {
            return Ok(vec![(f64::NEG_INFINITY, f64::INFINITY); units.len()]);
        };
        if rows.len() != units.len() {
            return Err(invalid("the bounds need one row for each parameter"));
        }
        let bound = |value: &Value, unit: &Unit| {
            let (x, found) = real_with_unit(value)?;
            if found.is_plain() || found.same_kind(unit) {
                Ok(x)
            } else {
                Err(ValueError::DimensionMismatch)
            }
        };
        rows.iter()
            .zip(units)
            .map(|([low, high], unit)| {
                let (low, high) = (bound(low, unit)?, bound(high, unit)?);
                if low > high {
                    return Err(invalid("a lower bound is above its upper bound"));
                }
                Ok((low, high))
            })
            .collect()
    }

    /// The parameters are a little more exact than asked for.
    fn accuracy(&self) -> f64 {
        (self.accuracy.unwrap_or(1e-7) * 1e-2).max(1e-14)
    }
}

// ---------------------------------------------------------------------------
// Functions of the worksheet
// ---------------------------------------------------------------------------

/// Data points and the function to fit to them.
struct Model<'a> {
    x: Vec<Value>,
    y: Table,
    function: &'a Value,
    takes_vector: bool,
    units: Vec<Unit>,
    call: FunctionCall<'a>,
}

impl<'a> Model<'a> {
    fn new(
        [vx, vy, function, parameters]: [&'a Value; 4],
        call: FunctionCall<'a>,
    ) -> Result<(Self, Vec<f64>), ValueError> {
        let (x, y) = Table::pair(vx, vy)?;
        let Value::Function(definition) = function else {
            return Err(ValueError::TypeMismatch {
                expected: "a function",
                found: function.kind(),
            });
        };
        let parameters = match parameters {
            Value::Number(_) | Value::Quantity(_) => vec![real_with_unit(parameters)?],
            _ => elements(parameters)?
                .2
                .iter()
                .map(real_with_unit)
                .collect::<Result<_, _>>()?,
        };
        let (point, units): (Vec<f64>, Vec<Unit>) = parameters.into_iter().unzip();
        let takes_vector = match definition.params.len() {
            2 => point.len() > 1,
            count if count == point.len() + 1 => false,
            _ => {
                return Err(invalid(
                    "the function must take x and the parameters, as a vector or one by one",
                ));
            }
        };
        if y.rows < point.len() {
            return Err(invalid("fewer data points than parameters"));
        }
        if y.rows == point.len() {
            return Err(invalid(
                "confidence limits need more data points than parameters",
            ));
        }
        let model = Self {
            x: x.data
                .iter()
                .map(|&at| x.value(at))
                .collect::<Result<_, _>>()?,
            y,
            function,
            takes_vector,
            units,
            call,
        };
        Ok((model, point))
    }

    /// Function minus data at each point, times the weight.
    fn residuals(&self, point: &[f64], weights: &[f64]) -> Result<Vec<f64>, ValueError> {
        let parameters: Vec<Value> = point
            .iter()
            .zip(&self.units)
            .map(|(&x, unit)| unit.of(x))
            .collect::<Result<_, _>>()?;
        let mut residuals = Vec::with_capacity(self.x.len());
        for ((x, y), weight) in self.x.iter().zip(&self.y.data).zip(weights) {
            let mut args = vec![x.clone()];
            if self.takes_vector {
                args.push(Value::vector(parameters.clone())?);
            } else {
                args.extend(parameters.iter().cloned());
            }
            let value = self.y.like(&(self.call)(self.function, args)?)?;
            residuals.push((value - y) * weight);
        }
        Ok(residuals)
    }
}

fn least_squares_fit(args: &[Value], call: FunctionCall<'_>) -> Result<Value, ValueError> {
    let [vx, vy, function, guess, level, options @ ..] = args else {
        return Err(wrong_arity("LeastSquaresFit", "5 to 8", args.len()));
    };
    let (model, guess) = Model::new([vx, vy, function, guess], call)?;
    let level = confidence_level(level)?;
    let options = Options::new(options, model.x.len(), &[])?;
    let weights = options.weights(model.x.len());
    let bounds = options.bounds(&model.units)?;
    let residuals = |point: &[f64]| model.residuals(point, &weights);
    let slopes = |point: &[f64]| numeric_slopes(&residuals, &bounds, point);
    let problem = Problem {
        residuals: &residuals,
        slopes: &slopes,
        bounds: &bounds,
        accuracy: options.accuracy(),
    };
    let point = problem.solve(&guess)?;
    let (widths, _) = half_widths(&slopes(&point)?, &residuals(&point)?, level)?;
    with_limits(&point, widths.as_deref(), &model.units)
}

/// Half widths of the confidence intervals of given parameters, and the
/// quantile of the t distribution behind them.
fn confidence(args: &[Value], call: FunctionCall<'_>) -> Result<Value, ValueError> {
    let [vx, vy, function, parameters, level] = args else {
        return Err(wrong_arity("confidence", "5", args.len()));
    };
    let (model, point) = Model::new([vx, vy, function, parameters], call)?;
    let level = confidence_level(level)?;
    let weights = vec![1.0; model.x.len()];
    let bounds = vec![(f64::NEG_INFINITY, f64::INFINITY); point.len()];
    let residuals = |point: &[f64]| model.residuals(point, &weights);
    let slopes = numeric_slopes(&residuals, &bounds, &point)?;
    let (widths, quantile) = half_widths(&slopes, &residuals(&point)?, level)?;
    let widths = widths.ok_or_else(|| invalid("the data don't determine the parameters"))?;
    let mut items = Vec::with_capacity(2 * point.len());
    for (k, (&width, unit)) in widths.iter().zip(&model.units).enumerate() {
        items.push(unit.of(width)?);
        items.push(number(if k == 0 { quantile } else { 0.0 })?);
    }
    Value::matrix(point.len(), 2, items)
}

// ---------------------------------------------------------------------------
// Rational functions
// ---------------------------------------------------------------------------

/// A numerator of order `top` over a denominator that starts with 1, and data
/// in the order of x.
struct Rational<'a> {
    x: &'a [f64],
    y: &'a [f64],
    weights: &'a [f64],
    top: usize,
}

/// Steps in all in which a denominator is searched for roots.
const SEARCH_STEPS: usize = 400;

impl Rational<'_> {
    fn denominator(&self, point: &[f64], x: f64) -> f64 {
        1.0 + x * point[self.top + 1..]
            .iter()
            .rev()
            .fold(0.0, |sum, b| sum * x + b)
    }

    fn numerator(&self, point: &[f64], x: f64) -> f64 {
        point[..=self.top]
            .iter()
            .rev()
            .fold(0.0, |sum, a| sum * x + a)
    }

    fn residuals(&self, point: &[f64]) -> Result<Vec<f64>, ValueError> {
        let mut residuals = Vec::with_capacity(self.x.len());
        for ((&x, y), weight) in self.x.iter().zip(self.y).zip(self.weights) {
            let value = self.numerator(point, x) / self.denominator(point, x);
            if !value.is_finite() {
                return Err(ValueError::NonFiniteResult);
            }
            residuals.push((value - y) * weight);
        }
        Ok(residuals)
    }

    fn slopes(&self, point: &[f64]) -> Vec<Vec<f64>> {
        let row = |(&x, weight): (&f64, &f64)| {
            let bottom = self.denominator(point, x);
            let value = self.numerator(point, x) / bottom;
            let top = (0..=self.top).map(|k| weight * x.powi(k as i32) / bottom);
            let orders = 1..point.len() - self.top;
            let rest = orders.map(|k| -weight * value * x.powi(k as i32) / bottom);
            top.chain(rest).collect()
        };
        self.x.iter().zip(self.weights).map(row).collect()
    }

    /// Fits numerator − y·denominator, which is linear, and divides by the
    /// denominator of the round before.
    fn linear_guess(&self, count: usize) -> Vec<f64> {
        let mut point = vec![0.0; count];
        for _ in 0..8 {
            let scale: Vec<f64> = self
                .x
                .iter()
                .zip(self.weights)
                .map(|(&x, weight)| weight / self.denominator(&point, x).abs().max(1e-6))
                .collect();
            let rows = self
                .x
                .iter()
                .zip(self.y)
                .zip(&scale)
                .map(|((&x, y), scale)| {
                    let top = (0..=self.top).map(|k| scale * x.powi(k as i32));
                    let rest = (1..count - self.top).map(|k| -scale * y * x.powi(k as i32));
                    top.chain(rest).collect()
                });
            let right: Vec<f64> = self.y.iter().zip(&scale).map(|(y, s)| y * s).collect();
            match least_squares(&rows.collect::<Vec<Vec<f64>>>(), &right) {
                Ok(next) => point = next,
                Err(_) => break,
            }
        }
        point
    }

    /// Whether the denominator gets close to 0 between two data points: below a
    /// tenth of what it is at both of them.
    fn has_pole(&self, point: &[f64]) -> bool {
        let steps = (SEARCH_STEPS / self.x.len()).max(4);
        // It may be negative everywhere.
        let sign = self.denominator(point, self.x[0]).signum();
        let value = |x: f64| sign * self.denominator(point, x);
        self.x.windows(2).any(|ends| {
            let least = 0.1 * value(ends[0]).min(value(ends[1]));
            least.is_nan()
                || least <= 0.0
                || (1..steps).any(|k| {
                    let share = k as f64 / steps as f64;
                    value(ends[0] + share * (ends[1] - ends[0])) < least
                })
        })
    }

    /// The best fit found from `guess` and its sum of squares.
    fn solve(
        &self,
        guess: &[f64],
        bounds: &[(f64, f64)],
        accuracy: f64,
        no_poles: bool,
    ) -> Option<(f64, Vec<f64>)> {
        let residuals = |point: &[f64]| {
            if no_poles && self.has_pole(point) {
                return Err(ValueError::NonFiniteResult);
            }
            self.residuals(point)
        };
        let problem = Problem {
            residuals: &residuals,
            slopes: &|point| Ok(self.slopes(point)),
            bounds: &bounds[..guess.len()],
            accuracy,
        };
        let point = problem.solve(guess).ok()?;
        let sum = sum_of_squares(&residuals(&point).ok()?);
        Some((sum, point))
    }

    /// The best fit, with a pole only if it is allowed and much better.
    fn best_fit(&self, bounds: &[(f64, f64)], accuracy: f64, no_poles: bool) -> Option<Vec<f64>> {
        let guess = self.linear_guess(bounds.len());
        // One more order of the denominator at a time, so that more orders
        // never fit worse.
        let mut best = None;
        for count in self.top + 1..=bounds.len() {
            let mut start = best.map_or_else(Vec::new, |(_, point)| point);
            start.resize(count, 0.0);
            best = self.solve(&start, bounds, accuracy, true);
            if best.is_none() {
                break;
            }
        }
        let better = |a: Option<(f64, Vec<f64>)>, b: Option<(f64, Vec<f64>)>| match (a, b) {
            (Some(a), Some(b)) => Some(if b.0 < a.0 { b } else { a }),
            (a, b) => a.or(b),
        };
        let safe = better(best, self.solve(&guess, bounds, accuracy, true));
        let (sum, point) = if no_poles {
            safe?
        } else {
            let free = self.solve(&guess, bounds, accuracy, false);
            match (safe, free) {
                (Some(safe), Some(free)) if free.0 >= 0.5 * safe.0 => {
                    if self.has_pole(&free.1) || free.0 >= safe.0 {
                        safe
                    } else {
                        free
                    }
                }
                (safe, free) => free.or(safe)?,
            }
        };
        sum.is_finite().then_some(point)
    }
}

fn rational_fit(name: &str, args: &[Value], no_poles: bool) -> Result<Value, ValueError> {
    let [vx, vy, level, top, bottom, options @ ..] = args else {
        return Err(wrong_arity(name, "5 to 9", args.len()));
    };
    let (vx, vy) = Table::pair(vx, vy)?;
    let level = confidence_level(level)?;
    let order = |value: &Value| match real_integer(value)? {
        order @ 0..=MAX_ORDER => Ok(order as usize),
        _ => Err(invalid("the order must be an integer from 0 to 30")),
    };
    let (top, bottom) = (order(top)?, order(bottom)?);
    let count = top + bottom + 1;
    if vx.rows <= count {
        return Err(invalid("not enough data points for these orders"));
    }
    let options = Options::new(options, vx.rows, &["noscale", "scale"])?;
    let weights = options.weights(vx.rows);

    // Numbers around 1 keep the powers of x apart.
    let largest = |values: &[f64]| {
        let largest = values.iter().fold(0.0, |max: f64, x| max.max(x.abs()));
        if largest == 0.0 { 1.0 } else { largest }
    };
    let (width, height) = (largest(&vx.data), largest(&vy.data));
    let mut points: Vec<[f64; 3]> = (0..vx.rows)
        .map(|k| [vx.data[k] / width, vy.data[k] / height, weights[k]])
        .collect();
    points.sort_by(|a, b| a[0].total_cmp(&b[0]));
    let column = |k: usize| points.iter().map(|point| point[k]).collect::<Vec<_>>();
    let (x, y, weights) = (column(0), column(1), column(2));
    let power = |k: usize| if k <= top { k } else { k - top } as i32;
    let scales: Vec<f64> = (0..count)
        .map(|k| if k <= top { height } else { 1.0 } / width.powi(power(k)))
        .collect();
    let plain = Unit::plain();
    let units = (0..count)
        .map(|k| {
            let unit = if k <= top { vy.unit() } else { &plain };
            unit.over_power(vx.unit(), power(k))
        })
        .collect::<Result<Vec<_>, _>>()?;
    let bounds: Vec<(f64, f64)> = options
        .bounds(&units)?
        .iter()
        .zip(&scales)
        .map(|((low, high), scale)| (low / scale, high / scale))
        .collect();

    // The denominator starts with 1. When it would rather start with 0, the
    // others grow without end, but nothing is left to gain after this.
    let bounds: Vec<(f64, f64)> = bounds
        .iter()
        .enumerate()
        .map(|(k, &(low, high))| {
            let limit = if k <= top { f64::INFINITY } else { 1e6 };
            (low.max(-limit), high.min(limit))
        })
        .collect();

    let rational = Rational {
        x: &x,
        y: &y,
        weights: &weights,
        top,
    };
    let point = rational
        .best_fit(&bounds, options.accuracy(), no_poles)
        .ok_or_else(|| invalid("no fit found"))?;
    let (widths, _) = half_widths(
        &rational.slopes(&point),
        &rational.residuals(&point)?,
        level,
    )?;
    let back = |values: &[f64]| -> Vec<f64> {
        values
            .iter()
            .zip(&scales)
            .map(|(x, scale)| x * scale)
            .collect()
    };
    with_limits(&back(&point), widths.map(|w| back(&w)).as_deref(), &units)
}
