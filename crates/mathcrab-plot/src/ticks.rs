//! Nice-number tick generation, auto-ranging, and deterministic tick labels.

use crate::error::PlotError;
use crate::model::AxisScale;
use crate::model::TickFormat;

const EPS: f64 = 1.0e-12;

/// Most digits after the decimal point of a tick value.
pub const MAX_TICK_DECIMALS: u8 = 12;

/// Compute a Mathcad-style linear tick step.
///
/// Prime's `AxisModel.CalculateBetterTickmarks` rounds the raw step
/// `span / intervals` to the nearest half decade (`1`, `1.5`, `2`, ... times
/// a power of ten), which yields clean steps such as `0.25` for a `0..2.5`
/// range split into ten intervals.
///
/// Returns `1.0` for non-finite or non-positive spans.
pub fn nice_linear_step(span: f64, target_ticks: usize) -> f64 {
    if !span.is_finite() || span <= 0.0 {
        return 1.0;
    }
    let target = target_ticks.max(1) as f64;
    let raw = span / target;
    let magnitude = 10f64.powf(raw.log10().floor());
    let unit = 0.5 * magnitude;
    let step = (raw / unit).round_ties_even() * unit;
    if step.is_finite() && step > 0.0 {
        step
    } else {
        magnitude
    }
}

/// Generate nice linear ticks within `[min, max]`.
///
/// Returns an empty vector for invalid ranges. The returned values are
/// canonicalized multiples of the chosen nice step and strictly inside
/// `[min, max]` up to floating-point epsilon.
pub fn nice_linear_ticks(min: f64, max: f64, target_ticks: usize) -> Vec<f64> {
    if !min.is_finite() || !max.is_finite() || min >= max {
        return Vec::new();
    }
    let step = nice_linear_step(max - min, target_ticks);
    ticks_for_step(min, max, step, 10_000).unwrap_or_default()
}

/// Generate linear ticks at multiples of `step` within `[min, max]`.
///
/// Returns [`PlotError::InvalidConfiguration`] for a non-positive or
/// non-finite step and [`PlotError::LimitExceeded`] when more than `limit`
/// ticks would be produced.
pub fn linear_ticks_with_step(
    min: f64,
    max: f64,
    step: f64,
    limit: usize,
) -> Result<Vec<f64>, PlotError> {
    if !min.is_finite() || !max.is_finite() || min >= max {
        return Err(PlotError::InvalidConfiguration(format!(
            "invalid linear tick range [{min}, {max}]"
        )));
    }
    if !step.is_finite() || step <= 0.0 {
        return Err(PlotError::InvalidConfiguration(format!(
            "tick step must be finite and positive, got {step}"
        )));
    }
    ticks_for_step(min, max, step, limit)
}

fn ticks_for_step(min: f64, max: f64, step: f64, limit: usize) -> Result<Vec<f64>, PlotError> {
    let k_start = (min / step - EPS).ceil();
    let k_end = (max / step + EPS).floor();
    if !k_start.is_finite() || !k_end.is_finite() || k_end < k_start {
        return Ok(Vec::new());
    }
    let count_f = k_end - k_start + 1.0;
    if !count_f.is_finite() || count_f < 0.0 {
        return Ok(Vec::new());
    }
    let count = count_f as usize;
    if count > limit {
        return Err(PlotError::LimitExceeded {
            what: "ticks per axis",
            limit,
            requested: count,
        });
    }
    let mut ticks = Vec::with_capacity(count);
    let decimals = (-step.log10()).ceil().clamp(0.0, 12.0) as i32 + 2;
    let factor = 10f64.powi(decimals);
    let k_start_i = k_start as i64;
    let k_end_i = k_end as i64;
    for k in k_start_i..=k_end_i {
        let raw = k as f64 * step;
        let cleaned = (raw * factor).round() / factor;
        let value = if cleaned == 0.0 { 0.0 } else { cleaned };
        if value >= min - step.abs() * EPS && value <= max + step.abs() * EPS {
            ticks.push(value);
        }
    }
    Ok(ticks)
}

/// Generate base-10 logarithmic ticks within `[min, max]`.
///
/// The primary ticks are decade powers (`10^k`). When fewer than two decades
/// fall inside the range, the 1-2-5 multiples within the range are used as a
/// deterministic fallback. Invalid or non-positive ranges return an empty
/// vector.
pub fn log10_ticks(min: f64, max: f64) -> Vec<f64> {
    if !min.is_finite() || !max.is_finite() || min <= 0.0 || max <= 0.0 || min >= max {
        return Vec::new();
    }
    let e_min = min.log10();
    let e_max = max.log10();
    let start = e_min.ceil();
    let end = e_max.floor();
    let mut ticks = Vec::new();
    if start <= end && (end - start) <= 300.0 {
        let start_i = start as i32;
        let end_i = end as i32;
        for exponent in start_i..=end_i {
            let value = 10f64.powi(exponent);
            if value >= min * (1.0 - EPS) && value <= max * (1.0 + EPS) {
                ticks.push(clean_log_value(value));
            }
        }
    }
    if ticks.len() >= 2 {
        return ticks;
    }
    let mut fallback = Vec::new();
    let base_start = (e_min.floor() as i32).max(-300);
    let base_end = (e_max.ceil() as i32).min(300);
    for exponent in base_start..=base_end {
        let decade = 10f64.powi(exponent);
        for multiple in [1.0, 2.0, 5.0] {
            let value = clean_log_value(multiple * decade);
            if value >= min * (1.0 - EPS) && value <= max * (1.0 + EPS) {
                fallback.push(value);
            }
        }
    }
    if fallback.len() >= 2 {
        fallback
    } else if ticks.is_empty() {
        vec![min, max]
    } else {
        ticks
    }
}

fn clean_log_value(value: f64) -> f64 {
    if value == 0.0 {
        return 0.0;
    }
    let exponent = value.abs().log10().floor();
    let factor = 10f64.powi((12.0 - exponent).clamp(0.0, 24.0) as i32);
    let rounded = (value * factor).round() / factor;
    if rounded == 0.0 { 0.0 } else { rounded }
}

/// Pad an automatically computed range.
///
/// For [`AxisScale::Linear`] the span is expanded by `padding` on each side.
/// Degenerate ranges are expanded deterministically around the single value.
/// For [`AxisScale::Log10`] padding is applied in log space and the bounds
/// must be strictly positive.
pub fn auto_range(
    min: f64,
    max: f64,
    padding: f64,
    scale: AxisScale,
) -> Result<(f64, f64), PlotError> {
    auto_range_for_axis("axis", min, max, padding, scale)
}

pub(crate) fn auto_range_for_axis(
    axis: &'static str,
    min: f64,
    max: f64,
    padding: f64,
    scale: AxisScale,
) -> Result<(f64, f64), PlotError> {
    if !padding.is_finite() || padding < 0.0 {
        return Err(PlotError::InvalidConfiguration(format!(
            "auto-range padding must be finite and non-negative, got {padding}"
        )));
    }
    if !min.is_finite() || !max.is_finite() || min > max {
        return Err(PlotError::InvalidRange { axis, min, max });
    }
    match scale {
        AxisScale::Linear => {
            if min == max {
                let delta = if min == 0.0 {
                    1.0
                } else {
                    (min.abs() * 0.1).max(1.0e-6)
                };
                Ok((min - delta, max + delta))
            } else {
                let span = max - min;
                let pad = span * padding;
                let lo = min - pad;
                let hi = max + pad;
                if !lo.is_finite() || !hi.is_finite() || lo >= hi {
                    return Err(PlotError::InvalidRange {
                        axis,
                        min: lo,
                        max: hi,
                    });
                }
                Ok((lo, hi))
            }
        }
        AxisScale::Log10 => {
            if min <= 0.0 || max <= 0.0 {
                return Err(PlotError::InvalidLogRange { axis, min, max });
            }
            if min == max {
                let lo = min / 10.0;
                let hi = max * 10.0;
                return Ok((lo, hi));
            }
            let log_lo = min.ln();
            let log_hi = max.ln();
            let pad = (log_hi - log_lo) * padding;
            let lo = (log_lo - pad).exp();
            let hi = (log_hi + pad).exp();
            if !lo.is_finite() || !hi.is_finite() || lo <= 0.0 || lo >= hi {
                return Err(PlotError::InvalidLogRange {
                    axis,
                    min: lo,
                    max: hi,
                });
            }
            Ok((lo, hi))
        }
    }
}

/// Format a tick value deterministically without trailing zeros.
pub fn format_tick(value: f64) -> String {
    if !value.is_finite() {
        return "non-finite".to_string();
    }
    let value = if value == 0.0 { 0.0 } else { value };
    if value == 0.0 {
        return "0".to_string();
    }
    let abs = value.abs();
    if abs >= 1.0e6 || abs < 1.0e-4 {
        format_scientific(value, 4)
    } else {
        trim_fixed(value, 6)
    }
}

/// Format a tick value using an explicit linear step to choose precision.
pub fn format_tick_with_step(value: f64, step: f64) -> String {
    if !value.is_finite() {
        return "non-finite".to_string();
    }
    let value = if value == 0.0 { 0.0 } else { value };
    if value == 0.0 {
        return "0".to_string();
    }
    if !step.is_finite() || step <= 0.0 {
        return format_tick(value);
    }
    let abs = value.abs();
    if abs >= 1.0e7 || abs < 1.0e-5 {
        return format_scientific(value, 4);
    }
    let decimals = decimal_places_for_step(step);
    let raw = format!("{value:.decimals$}");
    trim_trailing_zeros(&raw)
}

/// Format a tick value in the notation of its axis.
pub fn format_tick_as(
    value: f64,
    step: Option<f64>,
    format: TickFormat,
    decimals: Option<u8>,
) -> String {
    let value = if value == 0.0 { 0.0 } else { value };
    if !value.is_finite() {
        return format_tick(value);
    }
    let decimals = decimals.map(|decimals| usize::from(decimals.min(MAX_TICK_DECIMALS)));
    match (format, decimals) {
        (TickFormat::Automatic, _) => match step {
            Some(step) => format_tick_with_step(value, step),
            None => format_tick(value),
        },
        (TickFormat::Decimal, Some(decimals)) => fixed(value, decimals),
        (TickFormat::Decimal, None) => match step.filter(|step| step.is_finite() && *step > 0.0) {
            Some(step) => trim_fixed(value, decimal_places_for_step(step)),
            None => trim_fixed(value, 12),
        },
        (TickFormat::Scientific | TickFormat::Engineering, _) if value == 0.0 => {
            fixed(0.0, decimals.unwrap_or(0))
        }
        (TickFormat::Scientific | TickFormat::Engineering, _) => {
            let group = if format == TickFormat::Engineering {
                3
            } else {
                1
            };
            let digits = decimals.unwrap_or(4);
            let raw = format!("{value:.precision$e}", precision = digits + group - 1);
            let Some((mantissa, exponent)) = raw.split_once('e') else {
                return raw;
            };
            let (Ok(mantissa), Ok(exponent)) = (mantissa.parse::<f64>(), exponent.parse::<i32>())
            else {
                return raw;
            };
            let mut shown = exponent.div_euclid(group as i32) * group as i32;
            let mut mantissa = mantissa * 10f64.powi(exponent - shown);
            let scale = 10f64.powi(digits as i32);
            if (mantissa * scale).round().abs() >= 10f64.powi(group as i32) * scale {
                shown += group as i32;
                mantissa /= 10f64.powi(group as i32);
            }
            let mantissa = match decimals {
                Some(decimals) => fixed(mantissa, decimals),
                None => trim_fixed(mantissa, digits),
            };
            with_power(&mantissa, shown)
        }
    }
}

fn fixed(value: f64, decimals: usize) -> String {
    let raw = format!("{value:.decimals$}");
    let is_zero = raw
        .trim_start_matches('-')
        .chars()
        .all(|c| matches!(c, '0' | '.'));
    if is_zero {
        raw.trim_start_matches('-').to_string()
    } else {
        raw
    }
}

/// Minimum number of decimal places needed to represent `step` without
/// rounding it (for example `0.25` needs two, not one).
fn decimal_places_for_step(step: f64) -> usize {
    let mut decimals = 0usize;
    let mut scaled = step;
    while decimals < 12 {
        if (scaled - scaled.round()).abs() <= 1.0e-9 * scaled.abs().max(1.0) {
            break;
        }
        scaled *= 10.0;
        decimals += 1;
    }
    decimals
}

fn format_scientific(value: f64, digits: usize) -> String {
    let raw = format!("{value:.digits$e}");
    let Some((mantissa, exponent)) = raw.split_once('e') else {
        return raw;
    };
    let mantissa = trim_trailing_zeros(mantissa);
    let exponent_value: i32 = exponent.parse().unwrap_or(0);
    match mantissa.as_str() {
        "1" => format!("10{}", superscript(exponent_value)),
        "-1" => format!("-10{}", superscript(exponent_value)),
        _ => with_power(&mantissa, exponent_value),
    }
}

fn with_power(mantissa: &str, exponent: i32) -> String {
    if exponent == 0 {
        return mantissa.to_string();
    }
    format!("{mantissa}·10{}", superscript(exponent))
}

fn superscript(exponent: i32) -> String {
    let raised = |c| match c {
        '-' => '⁻',
        '1' => '¹',
        '2' => '²',
        '3' => '³',
        '4' => '⁴',
        '5' => '⁵',
        '6' => '⁶',
        '7' => '⁷',
        '8' => '⁸',
        '9' => '⁹',
        _ => '⁰',
    };
    exponent.to_string().chars().map(raised).collect()
}

fn trim_fixed(value: f64, decimals: usize) -> String {
    let raw = format!("{value:.decimals$}");
    trim_trailing_zeros(&raw)
}

fn trim_trailing_zeros(raw: &str) -> String {
    let trimmed = if raw.contains('.') {
        raw.trim_end_matches('0').trim_end_matches('.')
    } else {
        raw
    };
    if trimmed == "-0" {
        "0".to_string()
    } else {
        trimmed.to_string()
    }
}
