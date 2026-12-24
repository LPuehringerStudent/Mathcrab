//! Fitting a polynomial, or any function, of several factors.
//!
//! The factors are scaled for the calculation, so that high powers of large
//! values lose no digits.

use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

use super::super::util::real_number;
use super::super::{least_squares, prob};
use super::samples::single;
use super::*;
use crate::ast::Expr;
use crate::linalg::real_pseudoinverse;
use crate::value::FunctionValue;

/// Most terms of a polynomial.
const MAX_TERMS: usize = 1_000;
/// Highest power of a term.
const MAX_ORDER: usize = 40;

/// Powers of the factors in one term. All 0 is the intercept.
type Term = Vec<u32>;

fn term_name(term: &Term) -> String {
    let name: String = term
        .iter()
        .enumerate()
        .map(|(factor, &power)| letter(factor).repeat(power as usize))
        .collect();
    if name.is_empty() {
        "Intercept".into()
    } else {
        name
    }
}

fn is_intercept(term: &Term) -> bool {
    term.iter().all(|&power| power == 0)
}

/// The terms asked for, in the order of the results: short ones first, then
/// those with low powers, then by name.
fn terms(argument: &Value, factors: usize) -> Result<Vec<Term>, ValueError> {
    let mut terms: Vec<Term> = Vec::new();
    match argument {
        Value::String(names) => {
            terms.push(vec![0; factors]);
            for name in split_list(names)? {
                let mut term = vec![0; factors];
                for factor in factors_of(&name, factors)? {
                    term[factor] += 1;
                }
                terms.push(term);
            }
        }
        Value::Vector(_) | Value::Matrix(_) => {
            let (_, cols, cells) = elements(argument)?;
            // One row may be written as a vector.
            let cols = if cols == 1 && cells.len() == factors + 1 {
                cells.len()
            } else {
                cols
            };
            if cols != factors + 1 {
                return Err(invalid(
                    "each term needs a row with a coefficient and the power of each factor",
                ));
            }
            for row in cells.chunks(cols) {
                let powers = row[1..].iter().map(|power| match real_integer(power) {
                    Ok(power) if (0..=MAX_ORDER as i64).contains(&power) => Ok(power as u32),
                    _ => Err(invalid(format!(
                        "the powers must be integers from 0 to {MAX_ORDER}"
                    ))),
                });
                terms.push(powers.collect::<Result<_, _>>()?);
            }
        }
        order => {
            let order = positive_integer(order, "the order of the polynomial")?;
            // The number of terms is the binomial of order + factors.
            let count = (1..=factors.min(order))
                .fold(1.0, |n, k| n * (order.max(factors) + k) as f64 / k as f64);
            if order > MAX_ORDER || count > MAX_TERMS as f64 {
                return Err(invalid("the polynomial would have too many terms"));
            }
            all_terms(order as u32, &mut vec![0; factors], 0, &mut terms);
        }
    }
    if terms.len() > MAX_TERMS
        || terms
            .iter()
            .any(|t| t.iter().sum::<u32>() > MAX_ORDER as u32)
    {
        return Err(invalid(
            "the polynomial has too many terms or too high powers",
        ));
    }
    let unique: BTreeSet<&Term> = terms.iter().collect();
    if unique.len() < terms.len() {
        return Err(invalid("a term of the polynomial is there twice"));
    }
    terms.sort_by_cached_key(|term| {
        let length: u32 = term.iter().sum();
        let highest = term.iter().copied().max().unwrap_or(0);
        (length, highest, term_name(term))
    });
    Ok(terms)
}

fn all_terms(left: u32, term: &mut Term, factor: usize, terms: &mut Vec<Term>) {
    if factor == term.len() {
        terms.push(term.clone());
        return;
    }
    for power in 0..=left {
        term[factor] = power;
        all_terms(left - power, term, factor + 1, terms);
    }
    term[factor] = 0;
}

fn power(x: f64, power: u32) -> f64 {
    x.powi(power as i32)
}

fn evaluate(term: &Term, point: &[f64]) -> f64 {
    let powers = term.iter().zip(point).map(|(&p, &x)| power(x, p));
    powers.product()
}

fn dot(a: &[f64], b: &[f64]) -> f64 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

fn binomial(n: u32, k: u32) -> f64 {
    (0..k).fold(1.0, |value, i| value * f64::from(n - i) / f64::from(i + 1))
}

/// Settings of the factors, one row for each run, with their units.
fn settings(value: &Value) -> Result<(Vec<Vec<f64>>, Vec<Unit>), ValueError> {
    let is_design = matches!(value, Value::Matrix(matrix)
        if matches!(matrix.data.first(), Some(Value::String(_))));
    let columns: Vec<Vec<Value>> = if is_design {
        Design::new(value)?.levels
    } else {
        let (_, cols, cells) = elements(value)?;
        (0..cols)
            .map(|col| cells[col..].iter().step_by(cols).cloned().collect())
            .collect()
    };
    if columns.len() > MAX_FACTORS {
        return Err(invalid("there may be at most 26 factors"));
    }
    let mut units = Vec::with_capacity(columns.len());
    let mut points = vec![Vec::with_capacity(columns.len()); columns[0].len()];
    for column in &columns {
        let (_, unit) = real_with_unit(&column[0])?;
        for (point, cell) in points.iter_mut().zip(column) {
            let (x, found) = real_with_unit(cell)?;
            if !found.same_kind(&unit) {
                return Err(ValueError::DimensionMismatch);
            }
            point.push(x);
        }
        units.push(unit);
    }
    Ok((points, units))
}

/// A polynomial of the scaled factors that fits the results.
struct Fit {
    terms: Vec<Term>,
    points: Vec<Vec<f64>>,
    units: Vec<Unit>,
    results: Results,
    observed: Vec<f64>,
    /// Middle and spread of each factor.
    scales: Vec<(f64, f64)>,
    /// Coefficients of the terms in scaled factors.
    scaled: Vec<f64>,
    /// `None` if the data don't determine the terms.
    factors: Option<Factorization>,
}

/// The terms at each run as a product of orthonormal columns and a triangle.
struct Factorization {
    columns: Vec<Vec<f64>>,
    /// Inverse of the triangle, by rows.
    inverse: Vec<Vec<f64>>,
}

impl Factorization {
    fn new(matrix: &[Vec<f64>]) -> Option<Self> {
        let (rows, cols) = (matrix.len(), matrix[0].len());
        if rows < cols {
            return None;
        }
        let mut columns: Vec<Vec<f64>> = Vec::with_capacity(cols);
        let mut triangle = vec![vec![0.0; cols]; cols];
        for col in 0..cols {
            let mut column: Vec<f64> = matrix.iter().map(|row| row[col]).collect();
            let length = dot(&column, &column).sqrt();
            // The second time removes what rounding left of the first one.
            for _ in 0..2 {
                for (k, other) in columns.iter().enumerate() {
                    let part = dot(&column, other);
                    triangle[k][col] += part;
                    column
                        .iter_mut()
                        .zip(other)
                        .for_each(|(x, y)| *x -= part * y);
                }
            }
            let rest = dot(&column, &column).sqrt();
            if rest.is_nan() || rest <= 1e-11 * length {
                return None;
            }
            triangle[col][col] = rest;
            column.iter_mut().for_each(|x| *x /= rest);
            columns.push(column);
        }
        let mut inverse = vec![vec![0.0; cols]; cols];
        for col in 0..cols {
            for row in (0..=col).rev() {
                let right = if row == col { 1.0 } else { 0.0 };
                let sum: f64 = (row + 1..=col)
                    .map(|k| triangle[row][k] * inverse[k][col])
                    .sum();
                inverse[row][col] = (right - sum) / triangle[row][row];
            }
        }
        Some(Self { columns, inverse })
    }
}

impl Fit {
    fn new(points: &Value, results: &Value, wanted: &Value) -> Result<Self, ValueError> {
        let (points, units) = settings(points)?;
        let results = Results::new(results, points.len())?;
        let terms = terms(wanted, units.len())?;
        let count = points.len() as f64;
        // Moving the factors is only possible if the terms can make up for it.
        let set: BTreeSet<&Term> = terms.iter().collect();
        let closed = terms.iter().all(|term| {
            (0..term.len()).filter(|&f| term[f] > 0).all(|factor| {
                let mut lower = term.clone();
                lower[factor] -= 1;
                set.contains(&lower)
            })
        });
        let scales: Vec<(f64, f64)> = (0..units.len())
            .map(|factor| {
                let column = points.iter().map(|point| point[factor]);
                let mean = column.clone().sum::<f64>() / count;
                let spread = (column.map(|x| (x - mean).powi(2)).sum::<f64>() / count).sqrt();
                let spread = if spread > 0.0 { spread } else { 1.0 };
                (if closed { mean } else { 0.0 }, spread)
            })
            .collect();
        let matrix: Vec<Vec<f64>> = points
            .iter()
            .map(|point| {
                let scaled: Vec<f64> = scale(point, &scales);
                terms.iter().map(|term| evaluate(term, &scaled)).collect()
            })
            .collect();
        let observed = results.averages();
        let factors = Factorization::new(&matrix);
        let scaled = match &factors {
            Some(factors) => {
                let parts: Vec<f64> = factors.columns.iter().map(|q| dot(q, &observed)).collect();
                factors.inverse.iter().map(|row| dot(row, &parts)).collect()
            }
            // The smallest of all coefficients that fit.
            None => {
                let (rows, cols) = (matrix.len(), terms.len());
                let inverse = real_pseudoinverse(rows, cols, &matrix.concat())?;
                inverse
                    .chunks(rows)
                    .map(|row| dot(row, &observed))
                    .collect()
            }
        };
        Ok(Self {
            terms,
            points,
            units,
            results,
            observed,
            scales,
            scaled,
            factors,
        })
    }

    /// How each coefficient follows from those of the scaled factors.
    fn unscaling(&self) -> Vec<Vec<f64>> {
        let part = |term: &Term, from: &Term| -> f64 {
            term.iter()
                .zip(from)
                .zip(&self.scales)
                .map(|((&k, &p), &(middle, spread))| {
                    if k > p {
                        0.0
                    } else {
                        binomial(p, k) * power(-middle, p - k) / power(spread, p)
                    }
                })
                .product()
        };
        let row = |term| self.terms.iter().map(|from| part(term, from)).collect();
        self.terms.iter().map(row).collect()
    }

    fn unit_of(&self, term: &Term) -> Result<Unit, ValueError> {
        term.iter()
            .zip(&self.units)
            .try_fold(self.results.unit.clone(), |unit, (&power, of)| {
                unit.over_power(of, power as i32)
            })
    }

    fn has_intercept(&self) -> bool {
        self.terms.iter().any(is_intercept)
    }

    fn fitted(&self) -> Vec<f64> {
        let points = self.points.iter().map(|point| scale(point, &self.scales));
        points
            .map(|point| value_at(&self.terms, &self.scaled, &point))
            .collect()
    }
}

fn scale(point: &[f64], scales: &[(f64, f64)]) -> Vec<f64> {
    let scaled = point.iter().zip(scales);
    scaled
        .map(|(x, (middle, spread))| (x - middle) / spread)
        .collect()
}

fn value_at(terms: &[Term], coefficients: &[f64], point: &[f64]) -> f64 {
    let parts = terms.iter().zip(coefficients);
    parts.map(|(term, c)| c * evaluate(term, point)).sum()
}

// ---------------------------------------------------------------------------
// The polynomial as a function
// ---------------------------------------------------------------------------

/// A function of a vector with the settings, or of the only factor.
pub(super) fn polyfit(args: &[Value]) -> Result<Value, ValueError> {
    let [points, results, wanted] = args else {
        return Err(wrong_arity("polyfit", "3", args.len()));
    };
    let fit = Fit::new(points, results, wanted)?;
    let mut scales = Vec::with_capacity(2 * fit.scales.len());
    for (&(middle, spread), unit) in fit.scales.iter().zip(&fit.units) {
        scales.extend([unit.of(middle)?, unit.of(spread)?]);
    }
    let powers = fit.terms.iter().flatten().map(|&p| number(f64::from(p)));
    let coefficients = fit.scaled.iter().map(|&c| fit.results.unit.of(c));
    let model = Value::vector(vec![
        Value::matrix(fit.units.len(), 2, scales)?,
        Value::matrix(
            fit.terms.len(),
            fit.units.len(),
            powers.collect::<Result<_, _>>()?,
        )?,
        Value::vector(coefficients.collect::<Result<_, _>>()?)?,
    ])?;
    let argument = |name: &str| Expr::Ident(name.into());
    let body = Expr::Call {
        name: POLYNOMIAL_VALUE.into(),
        args: vec![argument("model"), argument("x")],
    };
    Ok(Value::Function(Arc::new(FunctionValue::new(
        None,
        vec!["x".into()],
        Arc::new(body),
        Arc::new(HashMap::from([("model".to_owned(), model)])),
    ))))
}

/// Value of a polynomial made by `polyfit`.
pub(super) fn polynomial_value(args: &[Value]) -> Result<Value, ValueError> {
    let [model, point] = args else {
        return Err(wrong_arity("polyfit", "2", args.len()));
    };
    let (_, _, parts) = elements(model)?;
    let [scales, powers, coefficients] = &parts[..] else {
        return Err(ValueError::DimensionMismatch);
    };
    let (count, _, scales) = elements(scales)?;
    let point = match point {
        Value::Vector(_) | Value::Matrix(_) => elements(point)?.2,
        point => vec![point.clone()],
    };
    if point.len() != count {
        return Err(invalid(format!("the polynomial has {count} factors")));
    }
    let mut scaled = Vec::with_capacity(count);
    for (x, scale) in point.iter().zip(scales.chunks(2)) {
        let (x, unit) = real_with_unit(x)?;
        let (middle, of) = real_with_unit(&scale[0])?;
        if !unit.same_kind(&of) {
            return Err(ValueError::DimensionMismatch);
        }
        scaled.push((x - middle) / real_with_unit(&scale[1])?.0);
    }
    let powers = elements(powers)?.2;
    let coefficients = elements(coefficients)?.2;
    let (_, unit) = real_with_unit(&coefficients[0])?;
    let mut sum = 0.0;
    for (powers, coefficient) in powers.chunks(count).zip(&coefficients) {
        let powers = powers.iter().map(|p| real_number(p).map(|p| p as u32));
        let term: Term = powers.collect::<Result<_, _>>()?;
        sum += real_with_unit(coefficient)?.0 * evaluate(&term, &scaled);
    }
    unit.of(sum)
}

// ---------------------------------------------------------------------------
// Statistics of the fit
// ---------------------------------------------------------------------------

fn optional_number(x: f64) -> Result<Value, ValueError> {
    if x.is_finite() {
        number(x)
    } else {
        Ok(Value::Undefined)
    }
}

/// What the coefficients and the analysis of variance need to know.
struct Statistics {
    predicted: Vec<f64>,
    residuals: Vec<f64>,
    /// Degrees of freedom of the residuals.
    freedom: f64,
    /// Sum of the squares of the residuals.
    rest: f64,
    /// Sum of the squares of the results around their average, or around 0
    /// without an intercept.
    total: f64,
    coefficients: Vec<f64>,
    /// Variance of each coefficient, divided by that of the residuals.
    variances: Vec<f64>,
}

impl Statistics {
    /// `None` if there are not enough points or they don't determine the terms.
    fn new(fit: &Fit) -> Option<Self> {
        let factors = fit.factors.as_ref()?;
        let runs = fit.points.len();
        let freedom = runs.checked_sub(fit.terms.len()).filter(|&n| n > 0)? as f64;
        let predicted = fit.fitted();
        let mut residuals: Vec<f64> = (fit.observed.iter().zip(&predicted))
            .map(|(y, fitted)| y - fitted)
            .collect();
        let middle = if fit.has_intercept() {
            fit.observed.iter().sum::<f64>() / runs as f64
        } else {
            0.0
        };
        let total = fit.observed.iter().map(|y| (y - middle).powi(2)).sum();
        let size = dot(&fit.observed, &fit.observed);
        let mut rest = dot(&residuals, &residuals);
        // What is left of rounding says nothing about the data.
        if rest <= 1e-28 * size * runs as f64 {
            residuals.fill(0.0);
            rest = 0.0;
        }
        let unscaling = fit.unscaling();
        let variances = unscaling
            .iter()
            .map(|row| {
                (0..row.len())
                    .map(|col| {
                        let column = factors.inverse.iter().map(|line| line[col]);
                        row.iter()
                            .zip(column)
                            .map(|(a, b)| a * b)
                            .sum::<f64>()
                            .powi(2)
                    })
                    .sum()
            })
            .collect();
        Some(Self {
            predicted,
            residuals,
            freedom,
            rest,
            total,
            coefficients: unscaling.iter().map(|row| dot(row, &fit.scaled)).collect(),
            variances,
        })
    }

    fn variance(&self) -> f64 {
        self.rest / self.freedom
    }
}

fn confidence_level(value: Option<&Value>) -> Result<f64, ValueError> {
    let Some(value) = value else {
        return Ok(0.95);
    };
    let level = real_number(value)?;
    if level > 0.0 && level < 1.0 {
        Ok(level)
    } else {
        Err(invalid("the confidence level must be between 0 and 1"))
    }
}

fn coefficient_table(
    fit: &Fit,
    statistics: Option<&Statistics>,
    level: f64,
) -> Result<Value, ValueError> {
    // 0.95 * 100 has digits that nobody wrote.
    let percent = (level * 1e12).round() / 1e10;
    let titles = [
        "Term",
        "Coefficient",
        "Std Error",
        &format!("{percent}% CI Low"),
        &format!("{percent}% CI High"),
        "VIF",
        "T",
        "P",
    ];
    let mut rows = Vec::with_capacity(fit.terms.len());
    let unscaling;
    let coefficients = match statistics {
        Some(statistics) => &statistics.coefficients,
        None => {
            unscaling = fit.unscaling();
            &unscaling.iter().map(|row| dot(row, &fit.scaled)).collect()
        }
    };
    let quantile = match statistics {
        Some(statistics) => prob::student_t_quantile(0.5 + level / 2.0, statistics.freedom)?,
        None => f64::NAN,
    };
    for (place, term) in fit.terms.iter().enumerate() {
        let unit = fit.unit_of(term)?;
        let coefficient = coefficients[place];
        let mut row = vec![text(&term_name(term)), unit.of(coefficient)?];
        let Some(statistics) = statistics else {
            row.resize(titles.len(), Value::Undefined);
            rows.push(row);
            continue;
        };
        let error = (statistics.variance() * statistics.variances[place]).sqrt();
        row.push(unit.of(error)?);
        row.push(unit.of(coefficient - quantile * error)?);
        row.push(unit.of(coefficient + quantile * error)?);
        row.push(if is_intercept(term) {
            Value::Undefined
        } else {
            let column: Vec<f64> = fit
                .points
                .iter()
                .map(|point| evaluate(term, point))
                .collect();
            let middle = if fit.has_intercept() {
                column.iter().sum::<f64>() / column.len() as f64
            } else {
                0.0
            };
            let spread: f64 = column.iter().map(|x| (x - middle).powi(2)).sum();
            optional_number(spread * statistics.variances[place])?
        });
        let ratio = coefficient / error;
        if ratio.is_finite() {
            row.push(number(ratio)?);
            row.push(number(prob::student_t_upper_tail(
                ratio.abs(),
                statistics.freedom,
            )?)?);
        } else {
            row.extend([Value::Undefined, Value::Undefined]);
        }
        rows.push(row);
    }
    titled(&titles, rows)
}

fn arguments<'a>(
    name: &'static str,
    args: &'a [Value],
) -> Result<(Fit, Option<&'a Value>), ValueError> {
    match args {
        [points, results, terms] => Ok((Fit::new(points, results, terms)?, None)),
        [points, results, terms, level] => Ok((Fit::new(points, results, terms)?, Some(level))),
        _ => Err(wrong_arity(name, "3 or 4", args.len())),
    }
}

pub(super) fn coefficients(args: &[Value]) -> Result<Value, ValueError> {
    let (fit, level) = arguments("polyfitc", args)?;
    let level = confidence_level(level)?;
    coefficient_table(&fit, Statistics::new(&fit).as_ref(), level)
}

pub(super) fn statistics(args: &[Value]) -> Result<Value, ValueError> {
    let (fit, level) = arguments("polyfitstat", args)?;
    let level = confidence_level(level)?;
    if fit.points.len() <= fit.terms.len() {
        return Err(invalid(
            "there are too few points for statistics of so many terms",
        ));
    }
    let statistics = Statistics::new(&fit).ok_or_else(|| {
        invalid("the points don't determine all the terms; polyfitc has possible coefficients")
    })?;
    let unit = &fit.results.unit;
    let square = unit.times(unit)?;
    let runs = fit.points.len();
    let freedom = statistics.freedom;
    let variance = statistics.variance();
    let mut press = 0.0;
    let mut diagnostics = Vec::with_capacity(runs);
    for run in 0..runs {
        let residual = statistics.residuals[run];
        let leverage: f64 = fit
            .factors
            .iter()
            .flat_map(|factors| &factors.columns)
            .map(|column| column[run] * column[run])
            .sum();
        // A run that decides about a term on its own has no residual.
        let free = if leverage > 1.0 - 1e-12 {
            0.0
        } else {
            1.0 - leverage
        };
        if residual != 0.0 && free > 0.0 {
            press += (residual / free).powi(2);
        }
        let studentized = residual / (free * variance).sqrt();
        let without = (freedom * variance - residual * residual / free) / (freedom - 1.0);
        let student = residual / (free * without).sqrt();
        let cook = studentized.powi(2) * leverage / free / fit.terms.len() as f64;
        diagnostics.push(vec![
            number(run as f64)?,
            unit.of(fit.observed[run])?,
            unit.of(statistics.predicted[run])?,
            unit.of(residual)?,
            number(leverage)?,
            optional_number(studentized)?,
            optional_number(student)?,
            optional_number(cook)?,
            optional_number(student * (leverage / free).sqrt())?,
        ]);
    }
    let around = if fit.has_intercept() { 1.0 } else { 0.0 };
    let total_freedom = runs as f64 - around;
    let share = 1.0 - statistics.rest / statistics.total;
    let adjusted = 1.0 - variance / (statistics.total / total_freedom);
    let steps = statistics.residuals.windows(2);
    let steps: f64 = steps.map(|pair| (pair[1] - pair[0]).powi(2)).sum();
    let rows = vec![
        vec![text("Standard Deviation"), unit.of(variance.sqrt())?],
        vec![text("R2"), optional_number(share.max(0.0))?],
        vec![text("Adjusted R2"), optional_number(adjusted.max(0.0))?],
        vec![
            text("Predicted R2"),
            optional_number((1.0 - press / statistics.total).max(0.0))?,
        ],
        vec![text("PRESS"), square.of(press)?],
        vec![
            text("Durbin-Watson"),
            optional_number(steps / statistics.rest)?,
        ],
        vec![
            text("Coefficients"),
            coefficient_table(&fit, Some(&statistics), level)?,
        ],
        vec![
            text("ANOVA"),
            variance_table(&fit, &statistics, &square, total_freedom)?,
        ],
        vec![
            text("Diagnostics"),
            titled(
                &[
                    "Run",
                    "Observed",
                    "Predicted",
                    "Residual",
                    "Leverage",
                    "Studentized R.",
                    "R-Student",
                    "Cook's Dis.",
                    "DFFITS",
                ],
                diagnostics,
            )?,
        ],
    ];
    titled(&["Regression Analysis", "Value"], rows)
}

fn variance_table(
    fit: &Fit,
    statistics: &Statistics,
    square: &Unit,
    total_freedom: f64,
) -> Result<Value, ValueError> {
    let (rest, freedom) = (statistics.rest, statistics.freedom);
    let error = rest / freedom;
    let source = |name: &str, sum: f64, degrees: f64, against: Option<(f64, f64)>| {
        let variance = if degrees > 0.0 { sum / degrees } else { 0.0 };
        let mut row = vec![
            text(name),
            square.of(sum)?,
            number(degrees)?,
            square.of(variance)?,
        ];
        match against {
            Some((error, freedom)) if degrees > 0.0 => {
                row.extend(analysis::f_test(variance, degrees, error, freedom)?);
            }
            _ => row.extend([Value::Undefined, Value::Undefined]),
        }
        Ok::<_, ValueError>(row)
    };
    let residual = Some((error, freedom));
    let mut rows = vec![source(
        "Regression",
        statistics.total - rest,
        total_freedom - freedom,
        residual,
    )?];
    for (place, term) in fit.terms.iter().enumerate() {
        if !is_intercept(term) {
            let sum = statistics.coefficients[place].powi(2) / statistics.variances[place];
            rows.push(source(&term_name(term), sum, 1.0, residual)?);
        }
    }
    rows.push(source("Residual", rest, freedom, None)?);
    let (pure, pure_freedom) = pure_error(fit);
    let lack_freedom = (freedom - pure_freedom).max(0.0);
    let lack = if lack_freedom > 0.0 {
        (rest - pure).max(0.0)
    } else {
        0.0
    };
    // With several results for each run, the residuals are those of the
    // averages, and there is no such ratio.
    let against = (pure_freedom > 0.0 && fit.results.cols == 1)
        .then_some((pure / pure_freedom, pure_freedom));
    rows.push(source("Lack of Fit", lack, lack_freedom, against)?);
    rows.push(source("Pure Error", pure, pure_freedom, None)?);
    let mut total = source("Total", statistics.total, total_freedom, None)?;
    total[3] = Value::Undefined;
    rows.push(total);
    titled(&["Source", "SSE", "DF", "MSE", "F", "P"], rows)
}

/// Sum of the squares of what differs between results for the same settings,
/// with its degrees of freedom.
fn pure_error(fit: &Fit) -> (f64, f64) {
    let mut order: Vec<usize> = (0..fit.points.len()).collect();
    let compare = |a: usize, b: usize| {
        let pairs = fit.points[a].iter().zip(&fit.points[b]);
        pairs
            .map(|(x, y)| x.total_cmp(y))
            .find(|order| order.is_ne())
            .unwrap_or(std::cmp::Ordering::Equal)
    };
    order.sort_by(|&a, &b| compare(a, b));
    let (mut sum, mut freedom) = (0.0, 0);
    for same in order.chunk_by(|&a, &b| compare(a, b).is_eq()) {
        let results: Vec<f64> = same
            .iter()
            .flat_map(|&run| fit.results.of_run(run))
            .collect();
        let mean = results.iter().sum::<f64>() / results.len() as f64;
        sum += results.iter().map(|y| (y - mean).powi(2)).sum::<f64>();
        freedom += results.len() - 1;
    }
    (sum, freedom as f64)
}

// ---------------------------------------------------------------------------
// Any function
// ---------------------------------------------------------------------------

/// Parameters `b` of a function `F(x, b)` of the settings `x` that fit best.
pub(super) fn multidfit(args: &[Value], call: FunctionCall<'_>) -> Result<Value, ValueError> {
    let [points, results, guess, function] = args else {
        return Err(wrong_arity("multidfit", "4", args.len()));
    };
    match function {
        Value::Function(definition) if definition.params.len() == 2 => {}
        Value::Function(_) => {
            return Err(invalid(
                "the function must take a vector of settings and a vector of parameters",
            ));
        }
        other => {
            return Err(ValueError::TypeMismatch {
                expected: "a function",
                found: other.kind(),
            });
        }
    }
    let (points, units) = settings(points)?;
    let results = Results::new(results, points.len())?;
    let observed = results.averages();
    let is_array = matches!(guess, Value::Vector(_) | Value::Matrix(_));
    let guesses = if is_array {
        elements(guess)?.2
    } else {
        vec![guess.clone()]
    };
    let guesses = guesses.iter().map(real_with_unit);
    let (guesses, of): (Vec<f64>, Vec<Unit>) =
        guesses.collect::<Result<Vec<_>, _>>()?.into_iter().unzip();
    if observed.len() < guesses.len() {
        return Err(invalid("there are fewer runs than parameters"));
    }
    let points = points
        .iter()
        .map(|point| {
            let settings = point.iter().zip(&units).map(|(&x, unit)| unit.of(x));
            Value::vector(settings.collect::<Result<_, _>>()?)
        })
        .collect::<Result<Vec<_>, ValueError>>()?;
    let residuals = |parameters: &[f64]| {
        let parameters = parameters.iter().zip(&of).map(|(&x, unit)| unit.of(x));
        let parameters = Value::vector(parameters.collect::<Result<_, _>>()?)?;
        points
            .iter()
            .zip(&observed)
            .map(|(point, y)| {
                let value = single(call(function, vec![point.clone(), parameters.clone()])?);
                let (value, unit) = real_with_unit(&value)?;
                if unit.same_kind(&results.unit) {
                    Ok(value - y)
                } else {
                    Err(ValueError::DimensionMismatch)
                }
            })
            .collect()
    };
    let found = least_squares::minimize(&residuals, &guesses)?;
    let values = found.iter().zip(&of).map(|(&x, unit)| unit.of(x));
    let mut values: Vec<Value> = values.collect::<Result<_, _>>()?;
    if is_array {
        Value::vector(values)
    } else {
        Ok(values.remove(0))
    }
}
