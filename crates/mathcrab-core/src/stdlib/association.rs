//! Tests that compare two samples, contingency tables and probability plots.

use crate::error::ValueError;
use crate::value::Value;

use super::data_analysis::ranks_of_sorted;
use super::real_vector_value;
use super::special::{erfc_real, gamma_upper_incomplete, ln_gamma_pos_real, regularized_beta};
use super::table::{Table, number};
use super::util::{one_arg, string_ref, two_args, wrong_arity};

fn invalid(message: &str) -> ValueError {
    ValueError::InvalidArgument(message.into())
}

/// Dispatch by lowercase name.
pub(crate) fn dispatch(name: &str, args: &[Value]) -> Option<Result<Value, ValueError>> {
    Some(match name {
        "ftest" => two_args("Ftest", args).and_then(|(a, b)| f_test(a, b)),
        "kendltau" => two_args("kendltau", args).and_then(|(a, b)| kendall(a, b)),
        "kendltau2" => one_arg("kendltau2", args).and_then(kendall_of_table),
        "spear" => two_args("Spear", args).and_then(|(a, b)| spearman(a, b)),
        "contingtbl" => one_arg("contingtbl", args).and_then(contingency),
        "qqplot" => match args {
            [first] => quantile_plot(first, None),
            [first, second] => quantile_plot(first, Some(second)),
            _ => Err(wrong_arity("qqplot", "1 or 2", args.len())),
        },
        _ => return None,
    })
}

fn variance(sample: &Table) -> Result<f64, ValueError> {
    let count = sample.data.len() as f64;
    if count < 2.0 {
        return Err(invalid("not enough data points"));
    }
    let mean = sample.data.iter().sum::<f64>() / count;
    Ok(sample.data.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / (count - 1.0))
}

/// The larger variance over the smaller one, and the probability of a ratio at
/// least that far from 1 in either direction.
fn f_test(first: &Value, second: &Value) -> Result<Value, ValueError> {
    let (first, second) = (Table::vector(first)?, Table::vector(second)?);
    second.like(&first.value(first.data[0])?)?;
    let mut large = (variance(&first)?, first.data.len() as f64 - 1.0);
    let mut small = (variance(&second)?, second.data.len() as f64 - 1.0);
    if large.0 < small.0 {
        std::mem::swap(&mut large, &mut small);
    }
    if small.0 == 0.0 {
        return Err(invalid("the variance of a sample is 0"));
    }
    let ratio = large.0 / small.0;
    let tail = regularized_beta(
        small.1 / 2.0,
        large.1 / 2.0,
        small.1 / (small.1 + large.1 * ratio),
    )?;
    let probability = 2.0 * tail.min(1.0 - tail);
    real_vector_value([ratio, probability])
}

/// Probability that a normal deviate is at least this far from 0.
fn beyond_deviations(z: f64) -> Result<f64, ValueError> {
    erfc_real(z.abs() / std::f64::consts::SQRT_2)
}

/// Tau, its standard deviations from 0 for `count` points, and the
/// probability.
fn kendall_result(tau: f64, count: f64) -> Result<Value, ValueError> {
    let z = tau / ((4.0 * count + 10.0) / (9.0 * count * (count - 1.0))).sqrt();
    if !z.is_finite() {
        return Err(invalid("tau is not defined for this data"));
    }
    real_vector_value([tau, z, beyond_deviations(z)?])
}

fn kendall(first: &Value, second: &Value) -> Result<Value, ValueError> {
    let (first, second) = Table::pair(first, second)?;
    let (x, y) = (&first.data, &second.data);
    let (mut agreement, mut pairs_x, mut pairs_y) = (0_i64, 0_u64, 0_u64);
    for i in 0..x.len() {
        for j in i + 1..x.len() {
            let (a, b) = (x[i] - x[j], y[i] - y[j]);
            pairs_x += u64::from(a != 0.0);
            pairs_y += u64::from(b != 0.0);
            if a != 0.0 && b != 0.0 {
                agreement += if (a > 0.0) == (b > 0.0) { 1 } else { -1 };
            }
        }
    }
    let tau = agreement as f64 / (pairs_x as f64).sqrt() / (pairs_y as f64).sqrt();
    kendall_result(tau, x.len() as f64)
}

/// A table of counts with at least two rows and columns.
fn counts(table: &Value) -> Result<Table, ValueError> {
    let table = Table::new(table)?;
    if table.rows < 2 || table.cols < 2 {
        return Err(invalid(
            "a contingency table needs at least two rows and two columns",
        ));
    }
    if table.data.iter().any(|&count| count < 0.0) {
        return Err(invalid("must be non-negative"));
    }
    Ok(table)
}

fn kendall_of_table(table: &Value) -> Result<Value, ValueError> {
    let table = counts(table)?;
    let (rows, cols) = (table.rows, table.cols);
    // Counts strictly below and to the right, or to the left, of a cell.
    let block = |row: usize, columns: std::ops::Range<usize>| -> f64 {
        (row + 1..rows)
            .flat_map(|r| columns.clone().map(move |c| (r, c)))
            .map(|(r, c)| table.at(r, c))
            .sum()
    };
    let (mut agreement, mut pairs_row, mut pairs_col) = (0.0, 0.0, 0.0);
    for row in 0..rows {
        for col in 0..cols {
            let count = table.at(row, col);
            let same = block(row, col + 1..cols);
            let opposite = block(row, 0..col);
            let below: f64 = (row + 1..rows).map(|r| table.at(r, col)).sum();
            let beside: f64 = (col + 1..cols).map(|c| table.at(row, c)).sum();
            agreement += count * (same - opposite);
            pairs_row += count * (same + opposite + below);
            pairs_col += count * (same + opposite + beside);
        }
    }
    let tau = agreement / f64::sqrt(pairs_row) / f64::sqrt(pairs_col);
    kendall_result(tau, table.data.iter().sum())
}

fn spearman(first: &Value, second: &Value) -> Result<Value, ValueError> {
    let (first, second) = Table::pair(first, second)?;
    let ranks = |sample: &Table| {
        let mut indices: Vec<usize> = (0..sample.data.len()).collect();
        indices.sort_by(|&a, &b| sample.data[a].total_cmp(&sample.data[b]));
        let (ranks, groups) = ranks_of_sorted(&indices, &sample.data);
        let ties: f64 = groups.iter().map(|&n| (n as f64).powi(3) - n as f64).sum();
        (ranks, ties)
    };
    let ((x, ties_x), (y, ties_y)) = (ranks(&first), ranks(&second));
    let n = x.len() as f64;
    let cubic = n.powi(3) - n;
    let distance: f64 = x.iter().zip(&y).map(|(x, y)| (x - y).powi(2)).sum();
    let expected = (cubic - (ties_x + ties_y) / 2.0) / 6.0;
    let share = (1.0 - ties_x / cubic) * (1.0 - ties_y / cubic);
    let spread = (n - 1.0) * (n * (n + 1.0)).powi(2) / 36.0 * share;
    let z = (distance - expected) / spread.sqrt();
    let correlation = (1.0 - 6.0 / cubic * (distance + (ties_x + ties_y) / 12.0)) / share.sqrt();
    if !z.is_finite() || !correlation.is_finite() {
        return Err(invalid("the correlation is not defined for this data"));
    }
    let correlation = correlation.clamp(-1.0, 1.0);
    let rest = 1.0 - correlation * correlation;
    // With t = r √((n - 2)/(1 - r²)), the argument of the tail is 1 - r².
    let probability = if rest <= 4.0 * f64::EPSILON {
        0.0
    } else {
        regularized_beta((n - 2.0) / 2.0, 0.5, rest)?
    };
    real_vector_value([distance, z, beyond_deviations(z)?, correlation, probability])
}

fn contingency(table: &Value) -> Result<Value, ValueError> {
    let table = counts(table)?;
    let row_sums: Vec<f64> = (0..table.rows)
        .map(|row| (0..table.cols).map(|col| table.at(row, col)).sum())
        .collect();
    let col_sums: Vec<f64> = (0..table.cols)
        .map(|col| (0..table.rows).map(|row| table.at(row, col)).sum())
        .collect();
    // Rows and columns without any counts say nothing.
    let used = |sums: &[f64]| sums.iter().filter(|&&sum| sum > 0.0).count() as f64;
    let (rows, cols) = (used(&row_sums), used(&col_sums));
    let freedom = (rows - 1.0) * (cols - 1.0);
    if freedom <= 0.0 {
        return Err(invalid(
            "at least two rows and two columns must have counts",
        ));
    }
    let total: f64 = row_sums.iter().sum();
    let mut squares = 0.0;
    for (row, row_sum) in row_sums.iter().enumerate() {
        for (col, col_sum) in col_sums.iter().enumerate() {
            let expected = row_sum * col_sum / total;
            if expected > 0.0 {
                squares += (table.at(row, col) - expected).powi(2) / expected;
            }
        }
    }
    let half = freedom / 2.0;
    let probability =
        gamma_upper_incomplete(half, squares / 2.0)? * (-ln_gamma_pos_real(half)?).exp();
    real_vector_value([
        squares,
        freedom,
        probability,
        (squares / (total * (rows.min(cols) - 1.0))).sqrt(),
        (squares / (squares + total)).sqrt(),
    ])
}

/// Probabilities of the first and the last point of a probability plot.
/// Mathcad uses these two for samples of every size.
const PLOT_ENDS: (f64, f64) = (0.003_163_453_395_107_817, 0.999_526_727_444_826_4);

/// Value below which the share `p` of a sorted sample lies.
fn sample_quantile(sorted: &[f64], p: f64) -> f64 {
    let place = p * (sorted.len() + 1) as f64 - 1.0;
    let last = sorted.len() - 1;
    if place <= 0.0 {
        return sorted[0];
    }
    if place >= last as f64 {
        return sorted[last];
    }
    let index = place as usize;
    sorted[index] + (place - index as f64) * (sorted[index + 1] - sorted[index])
}

/// Quantiles of a sample beside those of the normal or the Weibull
/// distribution or of another sample.
fn quantile_plot(first: &Value, second: Option<&Value>) -> Result<Value, ValueError> {
    let sorted = |value: &Value| -> Result<Table, ValueError> {
        let mut sample = Table::vector(value)?;
        if sample.data.len() < 2 {
            return Err(invalid("not enough data points"));
        }
        sample.data.sort_by(f64::total_cmp);
        Ok(sample)
    };
    let first = sorted(first)?;
    let distribution = match second {
        None => "normal",
        Some(Value::String(name)) => {
            string_ref(&Value::String(name.clone())).map(|_| name.as_str())?
        }
        Some(_) => "",
    };
    let weibull = distribution.eq_ignore_ascii_case("weibull");
    if !weibull && !matches!(distribution, "" | "normal") {
        return Err(invalid("must be \"normal\", \"weibull\" or a vector"));
    }
    if weibull && first.data[0] <= 0.0 {
        return Err(invalid("must be positive"));
    }
    let second = match second {
        Some(value) if distribution.is_empty() => Some(sorted(value)?),
        _ => None,
    };
    let count = second.as_ref().map_or(first.data.len(), |second| {
        second.data.len().min(first.data.len())
    });
    let mut items = Vec::with_capacity(2 * count);
    for index in 0..count {
        let share = index as f64 / (count - 1) as f64;
        let p = PLOT_ENDS.0 + share * (PLOT_ENDS.1 - PLOT_ENDS.0);
        let x = sample_quantile(&first.data, p);
        if weibull {
            items.push(number(x.ln())?);
            items.push(number((-(-p).ln_1p()).ln())?);
        } else {
            items.push(first.value(x)?);
            items.push(match &second {
                Some(second) => second.value(sample_quantile(&second.data, p))?,
                None => number(super::prob::inverse_normal_cdf(p)?)?,
            });
        }
    }
    Value::matrix(count, 2, items)
}
