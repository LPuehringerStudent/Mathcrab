//! Descriptive statistics, graphical statistics, and combinatorics.

use mathcrab_units::Dimension;

use crate::error::ValueError;
use crate::numeric::Number;
use crate::value::{Value, ValueKind};

use super::fitting::linear_fit;
use super::real_scalar;
use super::util::{nonnegative_integer, real_integer, real_number, wrong_arity};

#[inline(never)]
pub(crate) fn dispatch(
    original: &str,
    name: &str,
    args: &[Value],
) -> Option<Result<Value, ValueError>> {
    Some(match name {
        "mean" => builtin_mean(args),
        "median" => builtin_median(args),
        "mode" => builtin_mode(args),
        "gmean" => builtin_gmean(args),
        "hmean" => builtin_hmean(args),
        "var" => {
            if original == "Var" {
                builtin_variance(args, true, "Var")
            } else {
                builtin_variance(args, false, original)
            }
        }
        "stdev" => {
            if original == "Stdev" {
                builtin_stdev(args, true, "Stdev")
            } else {
                builtin_stdev(args, false, original)
            }
        }
        "skew" => builtin_skew(args),
        "kurt" => builtin_kurt(args),
        "corr" => builtin_corr(args),
        "cvar" => builtin_cvar(args),
        "stderr" | "std_err" => builtin_stderr(args),
        "hist" => builtin_hist(args, false),
        "histogram" => builtin_hist(args, true),
        "percentile" | "quantile" => builtin_percentile(args),
        "combin" => builtin_combin(args),
        "permut" => builtin_permut(args),
        _ => return None,
    })
}

#[derive(Debug)]
struct StatsData {
    values: Vec<(f64, f64)>,
    real_only: bool,
    dim: Dimension,
    display: Option<String>,
}

impl StatsData {
    fn len(&self) -> usize {
        self.values.len()
    }

    fn is_quantity(&self) -> bool {
        !self.dim.is_dimensionless()
    }

    fn real_slice(&self, label: &'static str) -> Result<Vec<f64>, ValueError> {
        let mut out = Vec::with_capacity(self.values.len());
        for &(re, im) in &self.values {
            if im != 0.0 {
                return Err(ValueError::TypeMismatch {
                    expected: label,
                    found: ValueKind::Number,
                });
            }
            out.push(re);
        }
        Ok(out)
    }
}

fn collect_stats_data(args: &[Value], _name: &str) -> Result<StatsData, ValueError> {
    if args.is_empty() {
        return Err(wrong_arity(_name, "at least 1", 0));
    }
    let mut data = StatsData {
        values: Vec::new(),
        real_only: false,
        dim: Dimension::DIMENSIONLESS,
        display: None,
    };
    let mut mode: Option<bool> = None; // Some(true) = quantity, Some(false) = number
    for arg in args {
        collect_into(arg, &mut data, &mut mode)?;
    }
    if data.values.is_empty() {
        return Err(ValueError::InvalidArgument(
            "data set must not be empty".into(),
        ));
    }
    Ok(data)
}

fn collect_into(
    value: &Value,
    data: &mut StatsData,
    mode: &mut Option<bool>,
) -> Result<(), ValueError> {
    match value {
        Value::Number(number) => {
            if matches!(mode, Some(true)) {
                return Err(ValueError::DimensionMismatch);
            }
            *mode = Some(false);
            data.values.push((number.re(), number.im()));
            Ok(())
        }
        Value::Quantity(quantity) => {
            if matches!(mode, Some(false)) || quantity.is_point() {
                return Err(if quantity.is_point() {
                    ValueError::InvalidTemperatureOperation
                } else {
                    ValueError::DimensionMismatch
                });
            }
            if data.dim.is_dimensionless() {
                data.dim = quantity.dim;
                data.display = quantity.display.clone();
            } else if data.dim != quantity.dim {
                return Err(ValueError::DimensionMismatch);
            } else if data.display.is_none() {
                data.display = quantity.display.clone();
            }
            *mode = Some(true);
            data.real_only = true;
            match quantity.value {
                Number::Real(x) => {
                    data.values.push((x, 0.0));
                    Ok(())
                }
                Number::Complex(_) => Err(ValueError::TypeMismatch {
                    expected: "a real quantity",
                    found: ValueKind::Quantity,
                }),
            }
        }
        Value::Vector(items) => {
            for item in items {
                collect_into(item, data, mode)?;
            }
            Ok(())
        }
        Value::Matrix(matrix) => {
            for item in &matrix.data {
                collect_into(item, data, mode)?;
            }
            Ok(())
        }
        Value::Range(range) => {
            for index in 0..range.len() {
                let item = range.element(index)?;
                collect_into(&item, data, mode)?;
            }
            Ok(())
        }
        other => Err(ValueError::TypeMismatch {
            expected: "a scalar or an array",
            found: other.kind(),
        }),
    }
}

fn finish_real(data: &StatsData, value: f64, label: &str) -> Result<Value, ValueError> {
    if !value.is_finite() {
        return Err(ValueError::NonFiniteResult);
    }
    let _ = label;
    if data.is_quantity() {
        Value::quantity(
            Number::Real(if value == 0.0 { 0.0 } else { value }),
            data.dim,
            data.display.clone(),
        )
    } else {
        Number::real(value).map(Value::Number)
    }
}

fn finish_complex(re: f64, im: f64) -> Result<Value, ValueError> {
    Number::complex(re, im).map(Value::Number)
}

fn builtin_mean(args: &[Value]) -> Result<Value, ValueError> {
    let data = collect_stats_data(args, "mean")?;
    if data.real_only || data.is_quantity() {
        let reals = data.real_slice("real data")?;
        let sum: f64 = reals.iter().sum();
        finish_real(&data, sum / data.len() as f64, "mean")
    } else {
        let n = data.len() as f64;
        let re: f64 = data.values.iter().map(|(re, _)| *re).sum();
        let im: f64 = data.values.iter().map(|(_, im)| *im).sum();
        finish_complex(re / n, im / n)
    }
}

fn builtin_median(args: &[Value]) -> Result<Value, ValueError> {
    let data = collect_stats_data(args, "median")?;
    let mut values = data.real_slice("a real scalar or array")?;
    values.sort_by(|a, b| a.total_cmp(b));
    let n = values.len();
    let value = if n % 2 == 1 {
        values[n / 2]
    } else {
        0.5 * (values[n / 2 - 1] + values[n / 2])
    };
    finish_real(&data, value, "median")
}

fn builtin_mode(args: &[Value]) -> Result<Value, ValueError> {
    let data = collect_stats_data(args, "mode")?;
    if data.len() == 1 {
        let value = data.values[0];
        return if data.is_quantity() {
            finish_real(&data, value.0, "mode")
        } else {
            finish_complex(value.0, value.1)
        };
    }
    let mut groups: Vec<((f64, f64), usize)> = Vec::new();
    for &value in &data.values {
        if let Some((_, count)) = groups
            .iter_mut()
            .find(|(existing, _)| same_value(*existing, value))
        {
            *count += 1;
        } else {
            groups.push((value, 1));
        }
    }
    let max_count = groups.iter().map(|(_, count)| *count).max().unwrap_or(0);
    if max_count <= 1 {
        return Err(ValueError::InvalidArgument(
            "no value occurs more than once".into(),
        ));
    }
    let winners: Vec<(f64, f64)> = groups
        .into_iter()
        .filter(|(_, count)| *count == max_count)
        .map(|(value, _)| value)
        .collect();
    if winners.len() != 1 {
        return Err(ValueError::InvalidArgument(
            "multiple modes in data set".into(),
        ));
    }
    let value = winners[0];
    if data.is_quantity() {
        finish_real(&data, value.0, "mode")
    } else {
        finish_complex(value.0, value.1)
    }
}

fn same_value(a: (f64, f64), b: (f64, f64)) -> bool {
    fn close(x: f64, y: f64) -> bool {
        x == y || (x - y).abs() <= 1e-12 * x.abs().max(y.abs()).max(1.0)
    }
    close(a.0, b.0) && close(a.1, b.1)
}

fn positive_real_values(data: &StatsData, name: &str) -> Result<Vec<f64>, ValueError> {
    let values = data.real_slice("positive real values")?;
    if values.iter().any(|value| *value <= 0.0) {
        return Err(ValueError::InvalidArgument(
            "values must be positive".into(),
        ));
    }
    let _ = name;
    Ok(values)
}

fn builtin_gmean(args: &[Value]) -> Result<Value, ValueError> {
    let data = collect_stats_data(args, "gmean")?;
    let values = positive_real_values(&data, "gmean")?;
    let sum_logs: f64 = values.iter().map(|value| value.ln()).sum();
    let result = (sum_logs / values.len() as f64).exp();
    finish_real(&data, result, "gmean")
}

fn builtin_hmean(args: &[Value]) -> Result<Value, ValueError> {
    let data = collect_stats_data(args, "hmean")?;
    let values = positive_real_values(&data, "hmean")?;
    let sum_recip: f64 = values.iter().map(|value| 1.0 / value).sum();
    if sum_recip == 0.0 {
        return Err(ValueError::DivisionByZero);
    }
    finish_real(&data, values.len() as f64 / sum_recip, "hmean")
}

fn builtin_variance(args: &[Value], sample: bool, name: &str) -> Result<Value, ValueError> {
    let data = collect_stats_data(args, name)?;
    let n = data.len();
    if n == 0 {
        return Err(ValueError::InvalidArgument("data set is empty".into()));
    }
    let denominator = if sample {
        if n <= 1 { 1.0 } else { (n - 1) as f64 }
    } else {
        n as f64
    };
    let sum_sq = if data.real_only || data.is_quantity() {
        let values = data.real_slice("real data")?;
        let mean = values.iter().sum::<f64>() / n as f64;
        values
            .iter()
            .map(|value| (value - mean).powi(2))
            .sum::<f64>()
    } else {
        let mean_re = data.values.iter().map(|(re, _)| *re).sum::<f64>() / n as f64;
        let mean_im = data.values.iter().map(|(_, im)| *im).sum::<f64>() / n as f64;
        data.values
            .iter()
            .map(|(re, im)| (re - mean_re).powi(2) + (im - mean_im).powi(2))
            .sum::<f64>()
    };
    let variance = sum_sq / denominator;
    if data.is_quantity() {
        let squared = data
            .dim
            .checked_powi(2)
            .ok_or(ValueError::DimensionOverflow)?;
        if squared.is_dimensionless() {
            Number::real(variance).map(Value::Number)
        } else {
            Value::quantity(Number::real(variance)?, squared, None)
        }
    } else {
        Number::real(variance).map(Value::Number)
    }
}

fn builtin_stdev(args: &[Value], sample: bool, name: &str) -> Result<Value, ValueError> {
    let data = collect_stats_data(args, name)?;
    let variance = builtin_variance(args, sample, name)?;
    let var_value = match variance {
        Value::Number(Number::Real(x)) => x,
        Value::Quantity(quantity) => match quantity.value {
            Number::Real(x) => x,
            Number::Complex(_) => {
                return Err(ValueError::TypeMismatch {
                    expected: "a real variance",
                    found: ValueKind::Quantity,
                });
            }
        },
        _ => {
            return Err(ValueError::TypeMismatch {
                expected: "a real variance",
                found: variance.kind(),
            });
        }
    };
    let std = var_value.sqrt();
    finish_real(&data, std, name)
}

fn builtin_skew(args: &[Value]) -> Result<Value, ValueError> {
    let data = collect_stats_data(args, "skew")?;
    let n = data.len();
    if n < 3 {
        return Err(ValueError::InvalidArgument(
            "not enough sample points".into(),
        ));
    }
    let nf = n as f64;
    let mean_re = data.values.iter().map(|(re, _)| *re).sum::<f64>() / nf;
    let mean_im = data.values.iter().map(|(_, im)| *im).sum::<f64>() / nf;
    let mut sum_sq = 0.0;
    let mut sum_cube_re = 0.0;
    let mut sum_cube_im = 0.0;
    for &(re, im) in &data.values {
        let dx = re - mean_re;
        let dy = im - mean_im;
        sum_sq += dx * dx + dy * dy;
        // Real and imaginary parts of (dx + i*dy)^3.
        sum_cube_re += dx * dx * dx - 3.0 * dx * dy * dy;
        sum_cube_im += 3.0 * dx * dx * dy - dy * dy * dy;
    }
    let sample_var = sum_sq / (nf - 1.0);
    if sample_var <= 0.0 {
        return Err(ValueError::InvalidArgument(
            "standard deviation must not be zero".into(),
        ));
    }
    let s = sample_var.sqrt();
    let factor = nf / ((nf - 1.0) * (nf - 2.0) * (s * s * s));
    let skew_re = factor * sum_cube_re;
    let skew_im = factor * sum_cube_im;
    if !skew_re.is_finite() || !skew_im.is_finite() {
        return Err(ValueError::NonFiniteResult);
    }
    finish_complex(skew_re, skew_im)
}

fn builtin_kurt(args: &[Value]) -> Result<Value, ValueError> {
    let data = collect_stats_data(args, "kurt")?;
    let n = data.len();
    if n < 4 {
        return Err(ValueError::InvalidArgument(
            "not enough sample points".into(),
        ));
    }
    let nf = n as f64;
    let mean_re = data.values.iter().map(|(re, _)| *re).sum::<f64>() / nf;
    let mean_im = data.values.iter().map(|(_, im)| *im).sum::<f64>() / nf;
    let mut sum_sq = 0.0;
    let mut sum_fourth_re = 0.0;
    let mut sum_fourth_im = 0.0;
    for &(re, im) in &data.values {
        let dx = re - mean_re;
        let dy = im - mean_im;
        sum_sq += dx * dx + dy * dy;
        // (dx + i*dy)^4 = a^2 - b^2 + 2abi with a = dx^2 - dy^2, b = 2dxdy.
        let a = dx * dx - dy * dy;
        let b = 2.0 * dx * dy;
        sum_fourth_re += a * a - b * b;
        sum_fourth_im += 2.0 * a * b;
    }
    let sample_var = sum_sq / (nf - 1.0);
    if sample_var <= 0.0 {
        return Err(ValueError::InvalidArgument(
            "standard deviation must not be zero".into(),
        ));
    }
    let factor = nf * (nf + 1.0) / ((nf - 1.0) * (nf - 2.0) * (nf - 3.0));
    let scale = factor / (sample_var * sample_var);
    let adjustment = 3.0 * (nf - 1.0) * (nf - 1.0) / ((nf - 2.0) * (nf - 3.0));
    let kurt_re = scale * sum_fourth_re - adjustment;
    let kurt_im = scale * sum_fourth_im;
    if !kurt_re.is_finite() || !kurt_im.is_finite() {
        return Err(ValueError::NonFiniteResult);
    }
    finish_complex(kurt_re, kurt_im)
}

fn two_datasets(args: &[Value], name: &str) -> Result<(StatsData, StatsData), ValueError> {
    let (a_arg, b_arg) = match args {
        [a, b] => (a, b),
        _ => return Err(wrong_arity(name, "2", args.len())),
    };
    let a = collect_stats_data(std::slice::from_ref(a_arg), name)?;
    let b = collect_stats_data(std::slice::from_ref(b_arg), name)?;
    if a.len() != b.len() {
        return Err(ValueError::InvalidArgument(
            "arrays must have the same number of elements".into(),
        ));
    }
    Ok((a, b))
}

fn builtin_cvar(args: &[Value]) -> Result<Value, ValueError> {
    let (a, b) = two_datasets(args, "cvar")?;
    let n = a.len() as f64;
    if a.is_quantity() || b.is_quantity() {
        let av = a.real_slice("real data")?;
        let bv = b.real_slice("real data")?;
        let mean_a = av.iter().sum::<f64>() / n;
        let mean_b = bv.iter().sum::<f64>() / n;
        let cov: f64 = av
            .iter()
            .zip(bv.iter())
            .map(|(x, y)| (x - mean_a) * (y - mean_b))
            .sum::<f64>()
            / n;
        let dim = a
            .dim
            .checked_mul(b.dim)
            .ok_or(ValueError::DimensionOverflow)?;
        Value::quantity(Number::real(cov)?, dim, None)
    } else {
        let mean_ar = a.values.iter().map(|(re, _)| *re).sum::<f64>() / n;
        let mean_ai = a.values.iter().map(|(_, im)| *im).sum::<f64>() / n;
        let mean_br = b.values.iter().map(|(re, _)| *re).sum::<f64>() / n;
        let mean_bi = b.values.iter().map(|(_, im)| *im).sum::<f64>() / n;
        let mut sum_re = 0.0;
        let mut sum_im = 0.0;
        for ((ar, ai), (br, bi)) in a.values.iter().zip(b.values.iter()) {
            // conj(A - meanA) * (B - meanB)
            let xr = ar - mean_ar;
            let xi = -(ai - mean_ai);
            let yr = br - mean_br;
            let yi = bi - mean_bi;
            sum_re += xr * yr - xi * yi;
            sum_im += xr * yi + xi * yr;
        }
        finish_complex(sum_re / n, sum_im / n)
    }
}

fn builtin_corr(args: &[Value]) -> Result<Value, ValueError> {
    let (a, b) = two_datasets(args, "corr")?;
    let n = a.len() as f64;
    if a.is_quantity() || b.is_quantity() {
        let av = a.real_slice("real data")?;
        let bv = b.real_slice("real data")?;
        let mean_a = av.iter().sum::<f64>() / n;
        let mean_b = bv.iter().sum::<f64>() / n;
        let cov: f64 = av
            .iter()
            .zip(bv.iter())
            .map(|(x, y)| (x - mean_a) * (y - mean_b))
            .sum::<f64>()
            / n;
        let var_a: f64 = av.iter().map(|x| (x - mean_a).powi(2)).sum::<f64>() / n;
        let var_b: f64 = bv.iter().map(|y| (y - mean_b).powi(2)).sum::<f64>() / n;
        let denom = (var_a * var_b).sqrt();
        if denom == 0.0 {
            return Err(ValueError::InvalidArgument(
                "standard deviation must not be zero".into(),
            ));
        }
        finish_complex(cov / denom, 0.0)
    } else {
        let mean_ar = a.values.iter().map(|(re, _)| *re).sum::<f64>() / n;
        let mean_ai = a.values.iter().map(|(_, im)| *im).sum::<f64>() / n;
        let mean_br = b.values.iter().map(|(re, _)| *re).sum::<f64>() / n;
        let mean_bi = b.values.iter().map(|(_, im)| *im).sum::<f64>() / n;
        let mut cov_re = 0.0;
        let mut cov_im = 0.0;
        let mut var_a = 0.0;
        let mut var_b = 0.0;
        for ((ar, ai), (br, bi)) in a.values.iter().zip(b.values.iter()) {
            let xr = ar - mean_ar;
            let xi = ai - mean_ai;
            let yr = br - mean_br;
            let yi = bi - mean_bi;
            var_a += xr * xr + xi * xi;
            var_b += yr * yr + yi * yi;
            // conj(A - meanA) * (B - meanB)
            cov_re += xr * yr + xi * yi;
            cov_im += xr * yi - xi * yr;
        }
        let denom = (var_a * var_b).sqrt() / n;
        if denom == 0.0 {
            return Err(ValueError::InvalidArgument(
                "standard deviation must not be zero".into(),
            ));
        }
        finish_complex(cov_re / n / denom, cov_im / n / denom)
    }
}

fn builtin_stderr(args: &[Value]) -> Result<Value, ValueError> {
    let (vx_arg, vy_arg) = match args {
        [a, b] => (a, b),
        _ => return Err(wrong_arity("stderr", "2", args.len())),
    };
    let (vx, _, _) = real_array_with_dim_impl(vx_arg, "stderr", false)?;
    let (vy, dim, display) = real_array_with_dim_impl(vy_arg, "stderr", false)?;
    if vx.len() != vy.len() {
        return Err(ValueError::InvalidArgument(
            "unequal vector dimensions".into(),
        ));
    }
    let n = vx.len();
    if n < 3 {
        return Err(ValueError::InvalidArgument(
            "not enough sample points".into(),
        ));
    }
    let (a, b) = linear_fit(&vx, &vy)?;
    let sse: f64 = vx
        .iter()
        .zip(vy.iter())
        .map(|(x, y)| (y - (a + b * x)).powi(2))
        .sum();
    let value = (sse / (n - 2) as f64).sqrt();
    if !value.is_finite() {
        return Err(ValueError::NonFiniteResult);
    }
    if dim.is_dimensionless() {
        Number::real(value).map(Value::Number)
    } else {
        Value::quantity(Number::real(value)?, dim, display)
    }
}

fn builtin_percentile(args: &[Value]) -> Result<Value, ValueError> {
    let (value_arg, p_arg) = match args {
        [v, p] => (v, p),
        _ => return Err(wrong_arity("percentile", "2", args.len())),
    };
    let (values, dim, display) = real_array_with_dim(value_arg, "percentile")?;
    if values.is_empty() {
        return Err(ValueError::InvalidArgument(
            "array must not be empty".into(),
        ));
    }
    let p = real_scalar(p_arg, "a probability")?;
    if !(0.0..=1.0).contains(&p) {
        return Err(ValueError::InvalidArgument(
            "probability must be between 0 and 1".into(),
        ));
    }
    let mut sorted = values;
    sorted.sort_by(|a, b| a.total_cmp(b));
    let n = sorted.len();
    let value = if n == 1 {
        sorted[0]
    } else {
        // Mathcad percentile uses Weibull plotting positions:
        // r = (n + 1) * p - 1 in zero-based sorted index space.
        let rank = ((n as f64 + 1.0) * p - 1.0).clamp(0.0, (n - 1) as f64);
        let lower = rank.floor() as usize;
        let upper = rank.ceil() as usize;
        let frac = rank - lower as f64;
        if lower == upper {
            sorted[lower]
        } else {
            sorted[lower] + frac * (sorted[upper] - sorted[lower])
        }
    };
    if !value.is_finite() {
        return Err(ValueError::NonFiniteResult);
    }
    if dim.is_dimensionless() {
        Number::real(value).map(Value::Number)
    } else {
        Value::quantity(Number::real(value)?, dim, display)
    }
}

fn real_array_with_dim(
    value: &Value,
    name: &str,
) -> Result<(Vec<f64>, Dimension, Option<String>), ValueError> {
    real_array_with_dim_impl(value, name, true)
}

fn real_array_with_dim_impl(
    value: &Value,
    name: &str,
    allow_complex_real_part: bool,
) -> Result<(Vec<f64>, Dimension, Option<String>), ValueError> {
    let items: Vec<Value> = match value {
        Value::Vector(items) => items.clone(),
        Value::Matrix(matrix) => matrix.data.clone(),
        Value::Range(range) => {
            let mut out = Vec::with_capacity(range.len());
            for index in 0..range.len() {
                out.push(range.element(index)?);
            }
            out
        }
        other => {
            return Err(ValueError::TypeMismatch {
                expected: "a vector",
                found: other.kind(),
            });
        }
    };
    let _ = name;
    let mut values = Vec::with_capacity(items.len());
    let mut dim: Option<Dimension> = None;
    let mut display = None;
    for item in items {
        match item {
            Value::Number(Number::Real(x)) => {
                if dim.is_some() {
                    return Err(ValueError::DimensionMismatch);
                }
                values.push(x);
            }
            Value::Number(Number::Complex(c)) => {
                if dim.is_some() {
                    return Err(ValueError::DimensionMismatch);
                }
                if !allow_complex_real_part {
                    return Err(ValueError::TypeMismatch {
                        expected: "a real vector",
                        found: ValueKind::Number,
                    });
                }
                // Mathcad percentile ignores imaginary parts.
                values.push(c.re);
            }
            Value::Quantity(quantity) => {
                if quantity.is_point() {
                    return Err(ValueError::InvalidTemperatureOperation);
                }
                let Number::Real(x) = quantity.value else {
                    return Err(ValueError::TypeMismatch {
                        expected: "a real quantity",
                        found: ValueKind::Quantity,
                    });
                };
                if let Some(existing) = dim {
                    if existing != quantity.dim {
                        return Err(ValueError::DimensionMismatch);
                    }
                } else {
                    dim = Some(quantity.dim);
                    display = quantity.display.clone();
                }
                values.push(x);
            }
            other => {
                return Err(ValueError::TypeMismatch {
                    expected: "real values",
                    found: other.kind(),
                });
            }
        }
    }
    Ok((values, dim.unwrap_or(Dimension::DIMENSIONLESS), display))
}

fn builtin_combin(args: &[Value]) -> Result<Value, ValueError> {
    let (n_arg, k_arg) = match args {
        [n, k] => (n, k),
        _ => return Err(wrong_arity("combin", "2", args.len())),
    };
    let n = nonnegative_integer(n_arg)?;
    let k = nonnegative_integer(k_arg)?;
    if k > n {
        return Err(ValueError::InvalidArgument("domain error".into()));
    }
    let k = k.min(n - k);
    let mut result = 1.0_f64;
    for i in 1..=k {
        result *= (n - k + i) as f64 / i as f64;
        if !result.is_finite() {
            return Err(ValueError::NonFiniteResult);
        }
    }
    Number::real(result).map(Value::Number)
}

fn builtin_permut(args: &[Value]) -> Result<Value, ValueError> {
    let (n_arg, k_arg) = match args {
        [n, k] => (n, k),
        _ => return Err(wrong_arity("permut", "2", args.len())),
    };
    let n = nonnegative_integer(n_arg)?;
    let k = nonnegative_integer(k_arg)?;
    if k > n {
        return Err(ValueError::InvalidArgument("domain error".into()));
    }
    let mut result = 1.0_f64;
    for i in 0..k {
        result *= (n - i) as f64;
        if !result.is_finite() {
            return Err(ValueError::NonFiniteResult);
        }
    }
    Number::real(result).map(Value::Number)
}

struct HistogramResult {
    midpoints: Vec<f64>,
    counts: Vec<f64>,
    dim: Dimension,
    display: Option<String>,
}

fn compute_histogram(intvls: &Value, data: &Value) -> Result<HistogramResult, ValueError> {
    let (values, data_dim, data_display) = real_array_with_dim(data, "hist")?;
    if values.is_empty() {
        return Err(ValueError::InvalidArgument(
            "data vector must not be empty".into(),
        ));
    }
    let (bins, endpoints): (usize, Option<Vec<f64>>) = match intvls {
        Value::Number(Number::Real(_)) | Value::Quantity(_) => {
            let n = real_integer(intvls);
            let n = match n {
                Ok(n) if n > 0 => n as usize,
                Ok(_) => {
                    return Err(ValueError::InvalidArgument(
                        "number of intervals must be positive".into(),
                    ));
                }
                Err(err) => return Err(err),
            };
            // Validate no units for the interval count.
            if real_number(intvls).is_err() {
                return Err(ValueError::DimensionMismatch);
            }
            (n, None)
        }
        Value::Vector(_) | Value::Matrix(_) | Value::Range(_) => {
            let (ends, dim, _) = real_array_with_dim(intvls, "hist")?;
            if ends.len() < 2 {
                return Err(ValueError::InvalidArgument(
                    "interval vector must contain at least two endpoints".into(),
                ));
            }
            if dim != data_dim {
                return Err(ValueError::DimensionMismatch);
            }
            if ends.windows(2).any(|pair| pair[0] >= pair[1]) {
                return Err(ValueError::InvalidArgument(
                    "interval endpoints must be strictly ascending".into(),
                ));
            }
            (ends.len() - 1, Some(ends))
        }
        other => {
            return Err(ValueError::TypeMismatch {
                expected: "a positive integer or a real vector",
                found: other.kind(),
            });
        }
    };

    let mut counts = vec![0.0; bins];
    let midpoints;
    let dim;
    let display;
    if let Some(ends) = endpoints {
        for &x in &values {
            if x < ends[0] || x > ends[bins] {
                continue;
            }
            if x == ends[bins] {
                counts[bins - 1] += 1.0;
                continue;
            }
            let idx = ends[..bins]
                .partition_point(|end| *end <= x)
                .saturating_sub(1);
            counts[idx] += 1.0;
        }
        midpoints = (0..bins).map(|i| 0.5 * (ends[i] + ends[i + 1])).collect();
        dim = data_dim;
        display = data_display;
    } else {
        let min = values.iter().cloned().fold(f64::INFINITY, f64::min);
        let max = values.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
        let width = (max - min) / bins as f64;
        if width <= 0.0 {
            counts[0] = values.len() as f64;
            midpoints = vec![min; bins];
        } else {
            for &x in &values {
                let idx = (((x - min) / width).floor() as usize).min(bins - 1);
                counts[idx] += 1.0;
            }
            midpoints = (0..bins).map(|i| min + (i as f64 + 0.5) * width).collect();
        }
        dim = data_dim;
        display = data_display;
    }
    Ok(HistogramResult {
        midpoints,
        counts,
        dim,
        display,
    })
}

fn builtin_hist(args: &[Value], as_matrix: bool) -> Result<Value, ValueError> {
    let (intvls, data) = match args {
        [a, b] => (a, b),
        _ => {
            return Err(wrong_arity(
                if as_matrix { "histogram" } else { "hist" },
                "2",
                args.len(),
            ));
        }
    };
    let result = compute_histogram(intvls, data)?;
    if !as_matrix {
        super::real_vector_value(result.counts)
    } else {
        let rows = result.counts.len();
        let mut data = Vec::with_capacity(rows * 2);
        for (midpoint, count) in result.midpoints.iter().zip(result.counts.iter()) {
            let midpoint_value = if result.dim.is_dimensionless() {
                Value::Number(Number::real(*midpoint)?)
            } else {
                Value::quantity(Number::real(*midpoint)?, result.dim, result.display.clone())?
            };
            data.push(midpoint_value);
            data.push(Value::Number(Number::real(*count)?));
        }
        Value::matrix(rows, 2, data)
    }
}
