//! Financial functions: annuities, cash-flow returns, and rate conversions.

use crate::error::ValueError;
use crate::value::Value;

use super::helpers::{finite, finite_result, integer_arg, real_arg, real_vector_arg, wrong_arity};

const MAX_PERIODS: i64 = 1_000_000_000;
const MAX_CUMULATIVE_STEPS: i64 = 100_000;

fn positive_integer(value: &Value, label: &str) -> Result<i64, ValueError> {
    integer_arg(value, label, 1, MAX_PERIODS)
}

fn optional_real(_name: &str, args: &[Value], index: usize) -> Result<f64, ValueError> {
    match args.get(index) {
        Some(value) => real_arg(value),
        None => Ok(0.0),
    }
}

fn optional_type(name: &str, args: &[Value], index: usize) -> Result<f64, ValueError> {
    match args.get(index) {
        Some(value) => {
            let raw = real_arg(value)?;
            if raw == 0.0 || raw == 1.0 {
                Ok(raw)
            } else {
                Err(ValueError::InvalidArgument(format!(
                    "{name} type must be either 0 or 1"
                )))
            }
        }
        None => Ok(0.0),
    }
}

fn check_arity(
    name: &str,
    args: &[Value],
    min: usize,
    max: usize,
    expected: &'static str,
) -> Result<(), ValueError> {
    if args.len() < min || args.len() > max {
        Err(wrong_arity(name, expected, args.len()))
    } else {
        Ok(())
    }
}

fn growth_factor(rate: f64, periods: f64) -> Result<f64, ValueError> {
    if rate <= -1.0 {
        return Err(ValueError::InvalidArgument(
            "rate must be greater than -1".into(),
        ));
    }
    let ln_growth = rate.ln_1p();
    finite((periods * ln_growth).exp())
}

fn future_value_formula(
    rate: f64,
    nper: f64,
    pmt: f64,
    pv: f64,
    kind: f64,
) -> Result<f64, ValueError> {
    if rate == 0.0 {
        return finite(-(pv + pmt * nper));
    }
    if rate <= -1.0 {
        return Err(ValueError::InvalidArgument(
            "rate must be greater than -1".into(),
        ));
    }
    let ln_growth = rate.ln_1p();
    let growth_minus_one = (nper * ln_growth).exp_m1();
    if !growth_minus_one.is_finite() {
        return Err(ValueError::NonFiniteResult);
    }
    let growth = 1.0 + growth_minus_one;
    let annuity = growth_minus_one / rate * (1.0 + rate * kind);
    finite(-(pv * growth + pmt * annuity))
}

fn present_value_formula(
    rate: f64,
    nper: f64,
    pmt: f64,
    fv: f64,
    kind: f64,
) -> Result<f64, ValueError> {
    if rate == 0.0 {
        return finite(-(fv + pmt * nper));
    }
    let ln_growth = rate.ln_1p();
    let growth_minus_one = (nper * ln_growth).exp_m1();
    if !growth_minus_one.is_finite() {
        return Err(ValueError::NonFiniteResult);
    }
    let growth = 1.0 + growth_minus_one;
    if growth == 0.0 {
        return Err(ValueError::DivisionByZero);
    }
    let annuity = growth_minus_one / rate * (1.0 + rate * kind);
    finite(-(fv + pmt * annuity) / growth)
}

fn payment_formula(rate: f64, nper: f64, pv: f64, fv: f64, kind: f64) -> Result<f64, ValueError> {
    if nper == 0.0 {
        return Err(ValueError::DivisionByZero);
    }
    if rate == 0.0 {
        return finite(-(pv + fv) / nper);
    }
    let growth = growth_factor(rate, nper)?;
    let growth_minus_one = (nper * rate.ln_1p()).exp_m1();
    if !growth_minus_one.is_finite() {
        return Err(ValueError::NonFiniteResult);
    }
    let numerator = -(pv * growth + fv) * rate;
    let denominator = (1.0 + rate * kind) * growth_minus_one;
    if denominator == 0.0 {
        return Err(ValueError::DivisionByZero);
    }
    finite(numerator / denominator)
}

fn periods_formula(rate: f64, pmt: f64, pv: f64, fv: f64, kind: f64) -> Result<f64, ValueError> {
    if rate <= -1.0 {
        return Err(ValueError::InvalidArgument(
            "rate must be greater than -1".into(),
        ));
    }
    if rate == 0.0 {
        if pmt == 0.0 {
            return Err(ValueError::DivisionByZero);
        }
        return finite(-(pv + fv) / pmt);
    }
    let adjusted_payment = pmt * (1.0 + rate * kind);
    let numerator = adjusted_payment - fv * rate;
    let denominator = adjusted_payment + pv * rate;
    if numerator.signum() != denominator.signum() || numerator == 0.0 || denominator == 0.0 {
        return Err(ValueError::InvalidArgument(
            "cannot determine nper from the supplied values".into(),
        ));
    }
    let ratio = numerator / denominator;
    if ratio <= 0.0 {
        return Err(ValueError::InvalidArgument(
            "cannot determine nper from the supplied values".into(),
        ));
    }
    finite(ratio.ln() / rate.ln_1p())
}

fn interest_payment_formula(
    rate: f64,
    per: f64,
    nper: f64,
    pv: f64,
    fv: f64,
    kind: f64,
) -> Result<f64, ValueError> {
    if per < 1.0 || per > nper {
        return Err(ValueError::InvalidArgument(
            "period must be between 1 and nper".into(),
        ));
    }
    let payment = payment_formula(rate, nper, pv, fv, kind)?;
    if kind == 1.0 {
        if per == 1.0 {
            return Ok(0.0);
        }
        let balance = future_value_formula(rate, per - 1.0, payment, pv, 1.0)?;
        if rate <= -1.0 {
            return Err(ValueError::InvalidArgument(
                "rate must be greater than -1".into(),
            ));
        }
        return finite(balance * rate / (1.0 + rate));
    }
    let balance = future_value_formula(rate, per - 1.0, payment, pv, 0.0)?;
    finite(balance * rate)
}

fn principal_payment_formula(
    rate: f64,
    per: f64,
    nper: f64,
    pv: f64,
    fv: f64,
    kind: f64,
) -> Result<f64, ValueError> {
    let payment = payment_formula(rate, nper, pv, fv, kind)?;
    let interest = interest_payment_formula(rate, per, nper, pv, fv, kind)?;
    finite(payment - interest)
}

fn money_flow_npv(rate: f64, values: &[f64]) -> Result<f64, ValueError> {
    if rate <= -1.0 {
        return Err(ValueError::InvalidArgument(
            "rate must be greater than -1".into(),
        ));
    }
    let base = 1.0 + rate;
    let mut discount: f64 = base;
    let mut total = 0.0;
    for &value in values {
        let term = value / discount;
        if !term.is_finite() {
            return Err(ValueError::NonFiniteResult);
        }
        total += term;
        if !total.is_finite() {
            return Err(ValueError::NonFiniteResult);
        }
        discount *= base;
        if discount.is_infinite() {
            break;
        }
    }
    finite(total)
}

fn irr_residual(values: &[f64], rate: f64) -> Option<f64> {
    if rate <= -1.0 {
        return None;
    }
    let base = 1.0 + rate;
    let mut discount: f64 = base;
    let mut total = 0.0;
    for &value in values {
        if !discount.is_finite() {
            return None;
        }
        if discount == 0.0 {
            return None;
        }
        let term = value / discount;
        if !term.is_finite() {
            return None;
        }
        total += term;
        if !total.is_finite() {
            return None;
        }
        discount *= base;
    }
    Some(total)
}

fn rate_residual(nper: f64, pmt: f64, pv: f64, fv: f64, kind: f64, rate: f64) -> Option<f64> {
    if rate <= -1.0 {
        return None;
    }
    if rate == 0.0 {
        return Some(pv + pmt * nper + fv);
    }
    let ln_growth = rate.ln_1p();
    let growth_minus_one = (nper * ln_growth).exp_m1();
    if !growth_minus_one.is_finite() {
        return None;
    }
    let growth = 1.0 + growth_minus_one;
    let annuity = growth_minus_one / rate * (1.0 + rate * kind);
    let value = pv * growth + pmt * annuity + fv;
    value.is_finite().then_some(value)
}

fn bisect_or_error<F>(mut f: F, mut lo: f64, mut hi: f64, flo: f64) -> Result<f64, ValueError>
where
    F: FnMut(f64) -> Option<f64>,
{
    for _ in 0..200 {
        let mid = 0.5 * (lo + hi);
        let fmid =
            f(mid).ok_or_else(|| ValueError::InvalidArgument("root solver failed".into()))?;
        if fmid == 0.0 || (hi - lo) <= 1e-14 * (1.0 + mid.abs()) {
            return Ok(mid);
        }
        if flo * fmid > 0.0 {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    Err(ValueError::InvalidArgument(
        "root solver did not converge".into(),
    ))
}

fn robust_root<F>(mut f: F, guess: f64) -> Result<f64, ValueError>
where
    F: FnMut(f64) -> Option<f64>,
{
    if !guess.is_finite() || guess <= -1.0 {
        return Err(ValueError::InvalidArgument(
            "guess must be greater than -1".into(),
        ));
    }
    let mut x0 = guess;
    let mut x1 = if guess.abs() < 1e-8 {
        guess + 0.01
    } else {
        guess * 1.01 + 1e-4
    };
    let mut f0 = f(x0);
    let mut f1 = f(x1);
    if f0 == Some(0.0) {
        return Ok(x0);
    }
    if f1 == Some(0.0) {
        return Ok(x1);
    }
    if f0.is_some() && f1.is_some() {
        let initial_scale = f0
            .unwrap_or(0.0)
            .abs()
            .max(f1.unwrap_or(0.0).abs())
            .max(1.0);
        for _ in 0..200 {
            let (Some(y0), Some(y1)) = (f0, f1) else {
                break;
            };
            if (x1 - x0).abs() <= 1e-14 * (1.0 + x1.abs()) {
                if y1.abs() <= 1e-9 * initial_scale {
                    return Ok(x1);
                }
                break;
            }
            let denominator = y1 - y0;
            let mut x2 = if denominator.abs() < 1e-300 {
                x1 + 1e-4 * (1.0 + x1.abs())
            } else {
                x1 - y1 * (x1 - x0) / denominator
            };
            if !x2.is_finite() || x2 <= -1.0 {
                let midpoint = (-1.0 + x1) * 0.5;
                x2 = if midpoint <= -1.0 {
                    return Err(ValueError::InvalidArgument(
                        "root solver left the valid domain".into(),
                    ));
                } else {
                    midpoint
                };
            }
            let Some(y2) = f(x2) else {
                break;
            };
            x0 = x1;
            f0 = f1;
            x1 = x2;
            f1 = Some(y2);
            if y2 == 0.0 {
                return Ok(x1);
            }
        }
    }

    const GRID: [f64; 36] = [
        -0.999_999,
        -0.999,
        -0.99,
        -0.95,
        -0.9,
        -0.8,
        -0.7,
        -0.6,
        -0.5,
        -0.4,
        -0.3,
        -0.2,
        -0.1,
        -0.05,
        -0.01,
        -0.001,
        0.0,
        0.001,
        0.01,
        0.05,
        0.1,
        0.2,
        0.3,
        0.5,
        0.7,
        1.0,
        1.5,
        2.0,
        3.0,
        5.0,
        10.0,
        20.0,
        50.0,
        100.0,
        1000.0,
        1_000_000.0,
    ];
    let mut previous_x = GRID[0];
    let mut previous_y = f(previous_x);
    let mut best: Option<(f64, f64, f64)> = None;
    for &x in GRID.iter().skip(1) {
        let y = f(x);
        if let (Some(y0), Some(y1)) = (previous_y, y) {
            if y0 == 0.0 {
                return Ok(previous_x);
            }
            if y1 == 0.0 {
                return Ok(x);
            }
            if (y0 > 0.0) != (y1 > 0.0) {
                let distance = (0.5 * (previous_x + x) - guess).abs();
                if best.is_none_or(|(_, _, best_distance)| distance < best_distance) {
                    best = Some((previous_x, x, distance));
                }
            }
        }
        previous_x = x;
        previous_y = y;
    }
    if let Some((lo, hi, _)) = best {
        let flo = f(lo).ok_or_else(|| ValueError::InvalidArgument("root solver failed".into()))?;
        return bisect_or_error(f, lo, hi, flo);
    }
    Err(ValueError::InvalidArgument(
        "root solver did not find a solution".into(),
    ))
}

fn fv_dispatch(args: &[Value]) -> Result<Value, ValueError> {
    check_arity("fv", args, 3, 5, "3 to 5")?;
    let rate = real_arg(&args[0])?;
    let nper = positive_integer(&args[1], "nper")? as f64;
    let pmt = real_arg(&args[2])?;
    let pv = optional_real("fv", args, 3)?;
    let kind = optional_type("fv", args, 4)?;
    finite_result(future_value_formula(rate, nper, pmt, pv, kind)?)
}

fn pv_dispatch(args: &[Value]) -> Result<Value, ValueError> {
    check_arity("pv", args, 3, 5, "3 to 5")?;
    let rate = real_arg(&args[0])?;
    let nper = positive_integer(&args[1], "nper")? as f64;
    let pmt = real_arg(&args[2])?;
    let fv = optional_real("pv", args, 3)?;
    let kind = optional_type("pv", args, 4)?;
    finite_result(present_value_formula(rate, nper, pmt, fv, kind)?)
}

fn pmt_dispatch(args: &[Value]) -> Result<Value, ValueError> {
    check_arity("pmt", args, 3, 5, "3 to 5")?;
    let rate = real_arg(&args[0])?;
    let nper = positive_integer(&args[1], "nper")? as f64;
    let pv = real_arg(&args[2])?;
    let fv = optional_real("pmt", args, 3)?;
    let kind = optional_type("pmt", args, 4)?;
    finite_result(payment_formula(rate, nper, pv, fv, kind)?)
}

fn nper_dispatch(args: &[Value]) -> Result<Value, ValueError> {
    check_arity("nper", args, 3, 5, "3 to 5")?;
    let rate = real_arg(&args[0])?;
    let pmt = real_arg(&args[1])?;
    let pv = real_arg(&args[2])?;
    let fv = optional_real("nper", args, 3)?;
    let kind = optional_type("nper", args, 4)?;
    finite_result(periods_formula(rate, pmt, pv, fv, kind)?)
}

fn rate_dispatch(args: &[Value]) -> Result<Value, ValueError> {
    check_arity("rate", args, 3, 6, "3 to 6")?;
    let nper = positive_integer(&args[0], "nper")? as f64;
    let pmt = real_arg(&args[1])?;
    let pv = real_arg(&args[2])?;
    let fv = optional_real("rate", args, 3)?;
    let kind = optional_type("rate", args, 4)?;
    let guess = match args.get(5) {
        Some(value) => real_arg(value)?,
        None => 0.1,
    };
    let rate = robust_root(|r| rate_residual(nper, pmt, pv, fv, kind, r), guess)?;
    finite_result(rate)
}

fn ipmt_dispatch(args: &[Value]) -> Result<Value, ValueError> {
    check_arity("ipmt", args, 4, 6, "4 to 6")?;
    let rate = real_arg(&args[0])?;
    if rate < 0.0 {
        return Err(ValueError::InvalidArgument("must be non-negative".into()));
    }
    let per = positive_integer(&args[1], "per")? as f64;
    let nper = positive_integer(&args[2], "nper")? as f64;
    let pv = real_arg(&args[3])?;
    let fv = optional_real("ipmt", args, 4)?;
    let kind = optional_type("ipmt", args, 5)?;
    finite_result(interest_payment_formula(rate, per, nper, pv, fv, kind)?)
}

fn ppmt_dispatch(args: &[Value]) -> Result<Value, ValueError> {
    check_arity("ppmt", args, 4, 6, "4 to 6")?;
    let rate = real_arg(&args[0])?;
    let per = positive_integer(&args[1], "per")? as f64;
    let nper = positive_integer(&args[2], "nper")? as f64;
    let pv = real_arg(&args[3])?;
    let fv = optional_real("ppmt", args, 4)?;
    let kind = optional_type("ppmt", args, 5)?;
    finite_result(principal_payment_formula(rate, per, nper, pv, fv, kind)?)
}

fn cumulative_dispatch(name: &str, args: &[Value], principal: bool) -> Result<Value, ValueError> {
    check_arity(name, args, 5, 6, "5 or 6")?;
    let rate = real_arg(&args[0])?;
    if rate < 0.0 {
        return Err(ValueError::InvalidArgument("must be non-negative".into()));
    }
    let nper = positive_integer(&args[1], "nper")?;
    let pv = real_arg(&args[2])?;
    let start = positive_integer(&args[3], "start")?;
    let end = positive_integer(&args[4], "end")?;
    let kind = optional_type(name, args, 5)?;
    if start > end || end > nper {
        return Err(ValueError::InvalidArgument(
            "period range must satisfy 1 <= start <= end <= nper".into(),
        ));
    }
    if end - start + 1 > MAX_CUMULATIVE_STEPS {
        return Err(ValueError::InvalidArgument(
            "period range is too large".into(),
        ));
    }
    let mut total = 0.0;
    for period in start..=end {
        let value = if principal {
            principal_payment_formula(rate, period as f64, nper as f64, pv, 0.0, kind)?
        } else {
            interest_payment_formula(rate, period as f64, nper as f64, pv, 0.0, kind)?
        };
        total += value;
        if !total.is_finite() {
            return Err(ValueError::NonFiniteResult);
        }
    }
    finite_result(total)
}

fn npv_dispatch(args: &[Value]) -> Result<Value, ValueError> {
    if args.len() != 2 {
        return Err(wrong_arity("npv", "2", args.len()));
    }
    let rate = real_arg(&args[0])?;
    let values = real_vector_arg(&args[1])?;
    finite_result(money_flow_npv(rate, &values)?)
}

fn irr_dispatch(args: &[Value]) -> Result<Value, ValueError> {
    check_arity("irr", args, 1, 2, "1 or 2")?;
    let values = real_vector_arg(&args[0])?;
    let guess = match args.get(1) {
        Some(value) => real_arg(value)?,
        None => 0.1,
    };
    if values.len() < 2 {
        return Err(ValueError::InvalidArgument(
            "must contain at least one positive value and one negative value".into(),
        ));
    }
    let has_positive = values.iter().any(|&v| v > 0.0);
    let has_negative = values.iter().any(|&v| v < 0.0);
    if !(has_positive && has_negative) {
        return Err(ValueError::InvalidArgument(
            "must contain at least one positive value and one negative value".into(),
        ));
    }
    let rate = robust_root(|r| irr_residual(&values, r), guess)?;
    finite_result(rate)
}

fn mirr_dispatch(args: &[Value]) -> Result<Value, ValueError> {
    if args.len() != 3 {
        return Err(wrong_arity("mirr", "3", args.len()));
    }
    let values = real_vector_arg(&args[0])?;
    let finance_rate = real_arg(&args[1])?;
    let reinvest_rate = real_arg(&args[2])?;
    if values.len() < 2 {
        return Err(ValueError::InvalidArgument(
            "must contain at least one positive value and one negative value".into(),
        ));
    }
    if finance_rate <= -1.0 || reinvest_rate <= -1.0 {
        return Err(ValueError::InvalidArgument(
            "rates must be greater than -1".into(),
        ));
    }
    let n = values.len();
    let mut future_positive = 0.0;
    let mut present_negative = 0.0;
    for (index, &value) in values.iter().enumerate() {
        if value > 0.0 {
            let exponent = (n - 1 - index) as f64;
            future_positive += value * (1.0 + reinvest_rate).powf(exponent);
        } else if value < 0.0 {
            present_negative += value / (1.0 + finance_rate).powf(index as f64);
        }
    }
    if future_positive <= 0.0 || present_negative >= 0.0 {
        return Err(ValueError::InvalidArgument(
            "must contain at least one positive value and one negative value".into(),
        ));
    }
    let exponent = 1.0 / (n - 1) as f64;
    let ratio = future_positive / -present_negative;
    if ratio < 0.0 || !ratio.is_finite() {
        return Err(ValueError::NonFiniteResult);
    }
    finite_result(ratio.powf(exponent) - 1.0)
}

fn eff_dispatch(args: &[Value]) -> Result<Value, ValueError> {
    if args.len() != 2 {
        return Err(wrong_arity("eff", "2", args.len()));
    }
    let rate = real_arg(&args[0])?;
    let nper = positive_integer(&args[1], "nper")? as f64;
    let base = 1.0 + rate / nper;
    if base < 0.0 {
        return Err(ValueError::InvalidArgument(
            "invalid nominal rate for the given period count".into(),
        ));
    }
    if base == 0.0 {
        return finite_result(-1.0);
    }
    finite_result((nper * (rate / nper).ln_1p()).exp_m1())
}

fn nom_dispatch(args: &[Value]) -> Result<Value, ValueError> {
    if args.len() != 2 {
        return Err(wrong_arity("nom", "2", args.len()));
    }
    let rate = real_arg(&args[0])?;
    let nper = positive_integer(&args[1], "nper")? as f64;
    let base = 1.0 + rate;
    if base < 0.0 {
        return Err(ValueError::InvalidArgument(
            "effective rate must be at least -1".into(),
        ));
    }
    if base == 0.0 {
        return finite_result(-nper);
    }
    finite_result(nper * (rate.ln_1p() / nper).exp_m1())
}

/// Dispatch financial functions.
pub(crate) fn dispatch(name: &str, args: &[Value]) -> Option<Result<Value, ValueError>> {
    let result = match name {
        "fv" => fv_dispatch(args),
        "pv" => pv_dispatch(args),
        "pmt" => pmt_dispatch(args),
        "nper" => nper_dispatch(args),
        "rate" => rate_dispatch(args),
        "ipmt" => ipmt_dispatch(args),
        "ppmt" => ppmt_dispatch(args),
        "cumint" => cumulative_dispatch("cumint", args, false),
        "cumprn" => cumulative_dispatch("cumprn", args, true),
        "npv" => npv_dispatch(args),
        "irr" => irr_dispatch(args),
        "mirr" => mirr_dispatch(args),
        "eff" => eff_dispatch(args),
        "nom" => nom_dispatch(args),
        _ => return None,
    };
    Some(result)
}
