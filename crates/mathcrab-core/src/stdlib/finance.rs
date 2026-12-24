//! Financial built-ins matching PTC Mathcad Prime's Efi.Finance semantics.

use mathcrab_units::Dimension;

use crate::error::ValueError;
use crate::numeric::Number;
use crate::value::{Value, ValueKind};

use super::util::{three_args, two_args, wrong_arity};

#[derive(Debug, Clone)]
struct Amount {
    value: f64,
    dim: Dimension,
    display: Option<String>,
}

#[inline(never)]
pub(crate) fn dispatch(name: &str, args: &[Value]) -> Option<Result<Value, ValueError>> {
    Some(match name {
        "fv" => builtin_fv(args),
        "pv" => builtin_pv(args),
        "pmt" => builtin_pmt(args),
        "ipmt" => builtin_ipmt(args),
        "ppmt" => builtin_ppmt(args),
        "nper" => builtin_nper(args),
        "rate" => builtin_rate(args),
        "npv" => builtin_npv(args),
        "irr" => builtin_irr(args),
        "mirr" => builtin_mirr(args),
        "eff" => builtin_eff(args),
        "nom" => builtin_nom(args),
        "cumint" => builtin_cumint(args),
        "cumprn" => builtin_cumprn(args),
        "fvc" => builtin_fvc(args),
        "fvadj" => builtin_fvadj(args),
        "cnper" => builtin_cnper(args),
        "crate" => builtin_crate(args),
        _ => return None,
    })
}

fn require_real(value: &Value) -> Result<f64, ValueError> {
    match value {
        Value::Number(Number::Real(x)) => Ok(*x),
        Value::Number(Number::Complex(_)) => Err(ValueError::TypeMismatch {
            expected: "a real number",
            found: ValueKind::Number,
        }),
        Value::Quantity(_) => Err(ValueError::DimensionMismatch),
        other => Err(ValueError::TypeMismatch {
            expected: "a number",
            found: other.kind(),
        }),
    }
}

fn require_amount(value: &Value) -> Result<Amount, ValueError> {
    match value {
        Value::Number(Number::Real(x)) => Ok(Amount {
            value: *x,
            dim: Dimension::DIMENSIONLESS,
            display: None,
        }),
        Value::Number(Number::Complex(_)) => Err(ValueError::TypeMismatch {
            expected: "a real number",
            found: ValueKind::Number,
        }),
        Value::Quantity(q) => {
            if q.is_point() {
                return Err(ValueError::InvalidTemperatureOperation);
            }
            match q.value {
                Number::Real(x) => Ok(Amount {
                    value: x,
                    dim: q.dim,
                    display: q.display.clone(),
                }),
                Number::Complex(_) => Err(ValueError::TypeMismatch {
                    expected: "a real quantity",
                    found: ValueKind::Quantity,
                }),
            }
        }
        other => Err(ValueError::TypeMismatch {
            expected: "a number or quantity",
            found: other.kind(),
        }),
    }
}

fn optional_amount(value: Option<&Value>, reference: &Amount) -> Result<Amount, ValueError> {
    match value {
        None => Ok(Amount {
            value: 0.0,
            dim: reference.dim,
            display: reference.display.clone(),
        }),
        Some(value) => {
            let amount = require_amount(value)?;
            if amount.dim != reference.dim {
                return Err(ValueError::DimensionMismatch);
            }
            Ok(Amount {
                value: amount.value,
                dim: reference.dim,
                display: reference.display.clone().or(amount.display),
            })
        }
    }
}

fn result_amount(reference: &Amount, value: f64) -> Result<Value, ValueError> {
    if !value.is_finite() {
        return Err(ValueError::NonFiniteResult);
    }
    let number = Number::real(value)?;
    Value::quantity(number, reference.dim, reference.display.clone())
}

fn result_number(value: f64) -> Result<Value, ValueError> {
    if !value.is_finite() {
        return Err(ValueError::NonFiniteResult);
    }
    Number::real(value).map(Value::Number)
}

fn require_positive_int(value: &Value) -> Result<i64, ValueError> {
    let x = require_real(value)?;
    let rounded = x.round();
    if x <= 0.0 || x.is_nan() || (x - rounded).abs() > 1e-9 * x.abs().max(1.0) || rounded > 1e15 {
        return Err(ValueError::InvalidArgument(
            "must be positive integer".into(),
        ));
    }
    Ok(rounded as i64)
}

fn require_positive_real(value: &Value) -> Result<f64, ValueError> {
    let x = require_real(value)?;
    if x <= 0.0 || x.is_nan() {
        return Err(ValueError::InvalidArgument("must be positive".into()));
    }
    Ok(x)
}

fn require_rate_gt_minus_one(value: &Value) -> Result<f64, ValueError> {
    let x = require_real(value)?;
    if x <= -1.0 {
        return Err(ValueError::InvalidArgument(
            "must be greater than -1".into(),
        ));
    }
    Ok(x)
}

fn require_nonnegative_rate(value: &Value) -> Result<f64, ValueError> {
    let x = require_real(value)?;
    if x < 0.0 {
        return Err(ValueError::InvalidArgument("must be non-negative".into()));
    }
    Ok(x)
}

fn require_type(value: Option<&Value>) -> Result<i64, ValueError> {
    match value {
        None => Ok(0),
        Some(value) => {
            let x = require_real(value)?;
            if x == 0.0 {
                Ok(0)
            } else if x == 1.0 {
                Ok(1)
            } else {
                Err(ValueError::InvalidArgument("must be either 0 or 1".into()))
            }
        }
    }
}

/// Compute `(1 + r)^n`, `((1 + r)^n - 1) / r`, and the derivative of the
/// latter with respect to `r` accurately for small `r`.
fn power_and_factors(r: f64, n: f64) -> Result<(f64, f64, f64), ValueError> {
    if r == 0.0 {
        return Ok((1.0, n, n * (n - 1.0) / 2.0));
    }
    let q = 1.0 + r;
    if q <= 0.0 {
        return Err(ValueError::InvalidArgument(
            "rate must be greater than -1".into(),
        ));
    }
    if (n * r).abs() < 1e-3 {
        // Series: g(r) = ((1+r)^n - 1)/r = sum_{k>=1} C(n,k) r^(k-1).
        let g_init = n; // C(n,1)
        let mut g = g_init;
        let mut gp = 0.0;
        let mut e = n * (n - 1.0) / 2.0; // k = 2 derivative term
        let mut c_k = n * (n - 1.0) / 2.0 * r; // C(n,2) r
        g += c_k;
        gp += e;
        for k in 2..=64 {
            let kf = k as f64;
            let c_next = c_k * (n - kf) / (kf + 1.0) * r;
            let e_next = e * (kf / (kf - 1.0)) * ((n - kf) / (kf + 1.0)) * r;
            c_k = c_next;
            e = e_next;
            g += c_next;
            gp += e_next;
            if c_next.abs() <= 1e-18 * g.abs().max(1e-300)
                && e_next.abs() <= 1e-18 * gp.abs().max(1e-300)
            {
                break;
            }
        }
        let pow = 1.0 + r * g;
        return Ok((pow, g, gp));
    }
    let nu = n * r.ln_1p();
    let pow_minus_one = nu.exp_m1();
    let pow = 1.0 + pow_minus_one;
    let g = pow_minus_one / r;
    let gp = (n * pow * r / q - pow_minus_one) / (r * r);
    if !pow.is_finite() || !g.is_finite() || !gp.is_finite() {
        return Err(ValueError::NonFiniteResult);
    }
    Ok((pow, g, gp))
}

fn fv_value(rate: f64, nper: i64, pmt: f64, pv: f64, ptype: i64) -> Result<f64, ValueError> {
    let n = nper as f64;
    if rate == 0.0 {
        return Ok(-(pv + pmt * n));
    }
    let (pow, g, _) = power_and_factors(rate, n)?;
    let t = ptype as f64;
    Ok(-(pv * pow + pmt * (1.0 + rate * t) * g))
}

fn pv_value(rate: f64, nper: i64, pmt: f64, fv: f64, ptype: i64) -> Result<f64, ValueError> {
    let n = nper as f64;
    if rate == 0.0 {
        return Ok(-(fv + pmt * n));
    }
    let (pow, g, _) = power_and_factors(rate, n)?;
    let t = ptype as f64;
    Ok(-(fv + pmt * (1.0 + rate * t) * g) / pow)
}

fn pmt_value(rate: f64, nper: i64, pv: f64, fv: f64, ptype: i64) -> Result<f64, ValueError> {
    let n = nper as f64;
    if rate == 0.0 {
        return Ok(-(pv + fv) / n);
    }
    let (pow, g, _) = power_and_factors(rate, n)?;
    let t = ptype as f64;
    Ok(-(pv * pow + fv) / ((1.0 + rate * t) * g))
}

fn ipmt_value(
    rate: f64,
    per: i64,
    nper: i64,
    pv: f64,
    fv: f64,
    ptype: i64,
) -> Result<f64, ValueError> {
    if per < 1 || per > nper {
        return Err(ValueError::InvalidArgument(
            "period must be between 1 and nper".into(),
        ));
    }
    let pmt = pmt_value(rate, nper, pv, fv, ptype)?;
    if rate == 0.0 {
        return Ok(0.0);
    }
    if ptype == 1 && per == 1 {
        return Ok(0.0);
    }
    if ptype == 0 {
        let (pow, g, _) = power_and_factors(rate, (per - 1) as f64)?;
        Ok(-pv * rate * pow - pmt * g * rate)
    } else {
        let (pow_m, _, _) = power_and_factors(rate, (per - 2) as f64)?;
        let (_, g_pm1, _) = power_and_factors(rate, (per - 1) as f64)?;
        Ok(-pv * rate * pow_m - pmt * g_pm1 * rate)
    }
}

fn npv_slice(values: &[f64], rate: f64) -> Result<f64, ValueError> {
    if rate <= -1.0 {
        return Err(ValueError::InvalidArgument(
            "discount rate must be greater than -1".into(),
        ));
    }
    let q = 1.0 + rate;
    let mut sum = 0.0;
    let mut denom = q;
    for value in values {
        sum += value / denom;
        denom *= q;
    }
    if sum.is_finite() {
        Ok(sum)
    } else {
        Err(ValueError::NonFiniteResult)
    }
}

fn extract_cashflows(value: &Value) -> Result<(Vec<f64>, Amount), ValueError> {
    let items = match value {
        Value::Vector(items) => items,
        other => {
            return Err(ValueError::TypeMismatch {
                expected: "a real vector",
                found: other.kind(),
            });
        }
    };
    let mut amounts = Vec::with_capacity(items.len());
    let mut reference: Option<Amount> = None;
    for item in items {
        let amount = require_amount(item)?;
        match &reference {
            None => reference = Some(amount.clone()),
            Some(current) if current.dim != amount.dim => {
                return Err(ValueError::DimensionMismatch);
            }
            Some(_) => {}
        }
        amounts.push(amount.value);
    }
    let reference = reference.unwrap_or(Amount {
        value: 0.0,
        dim: Dimension::DIMENSIONLESS,
        display: None,
    });
    Ok((amounts, reference))
}

/// Future value of a series of cash flows, one at the end of each period.
fn builtin_fvc(args: &[Value]) -> Result<Value, ValueError> {
    let (rate, flows) = two_args("fvc", args)?;
    let rate = require_rate_gt_minus_one(rate)?;
    let (flows, reference) = extract_cashflows(flows)?;
    let value = flows
        .iter()
        .fold(0.0, |sum, flow| sum * (1.0 + rate) + flow);
    result_amount(&reference, value)
}

/// Future value of a principal at a rate that changes from period to period.
fn builtin_fvadj(args: &[Value]) -> Result<Value, ValueError> {
    let (principal, rates) = two_args("fvadj", args)?;
    let principal = require_amount(principal)?;
    let (rates, reference) = extract_cashflows(rates)?;
    if !reference.dim.is_dimensionless() {
        return Err(ValueError::DimensionMismatch);
    }
    if rates.iter().any(|rate| *rate <= -1.0) {
        return Err(ValueError::InvalidArgument(
            "interest rate must be greater than -1".into(),
        ));
    }
    let growth: f64 = rates.iter().map(|rate| 1.0 + rate).product();
    result_amount(&principal, principal.value * growth)
}

/// `fv / pv` for two positive amounts of the same unit.
fn growth(pv: &Value, fv: &Value) -> Result<f64, ValueError> {
    let (pv, fv) = (require_amount(pv)?, require_amount(fv)?);
    if pv.dim != fv.dim {
        return Err(ValueError::DimensionMismatch);
    }
    if pv.value <= 0.0 || fv.value <= 0.0 {
        return Err(ValueError::InvalidArgument(
            "present and future value must be positive".into(),
        ));
    }
    Ok(fv.value / pv.value)
}

/// Compounding periods an investment needs to grow from one value to another.
fn builtin_cnper(args: &[Value]) -> Result<Value, ValueError> {
    let (rate, pv, fv) = three_args("cnper", args)?;
    let rate = require_rate_gt_minus_one(rate)?;
    if rate == 0.0 {
        return Err(ValueError::DivisionByZero);
    }
    result_number(growth(pv, fv)?.ln() / rate.ln_1p())
}

/// Rate at which an investment grows from one value to another.
fn builtin_crate(args: &[Value]) -> Result<Value, ValueError> {
    let (periods, pv, fv) = three_args("crate", args)?;
    let periods = require_positive_int(periods)?;
    result_number(growth(pv, fv)?.powf(1.0 / periods as f64) - 1.0)
}

fn builtin_fv(args: &[Value]) -> Result<Value, ValueError> {
    if args.len() < 3 || args.len() > 5 {
        return Err(wrong_arity("fv", "3, 4 or 5", args.len()));
    }
    let rate = require_real(&args[0])?;
    let nper = require_positive_int(&args[1])?;
    let pmt = require_amount(&args[2])?;
    let pv = optional_amount(args.get(3), &pmt)?;
    let ptype = require_type(args.get(4))?;
    let value = fv_value(rate, nper, pmt.value, pv.value, ptype)?;
    result_amount(&pmt, value)
}

fn builtin_pv(args: &[Value]) -> Result<Value, ValueError> {
    if args.len() < 3 || args.len() > 5 {
        return Err(wrong_arity("pv", "3, 4 or 5", args.len()));
    }
    let rate = require_real(&args[0])?;
    let nper = require_positive_int(&args[1])?;
    let pmt = require_amount(&args[2])?;
    let fv = optional_amount(args.get(3), &pmt)?;
    let ptype = require_type(args.get(4))?;
    let value = pv_value(rate, nper, pmt.value, fv.value, ptype)?;
    result_amount(&pmt, value)
}

fn builtin_pmt(args: &[Value]) -> Result<Value, ValueError> {
    if args.len() < 3 || args.len() > 5 {
        return Err(wrong_arity("pmt", "3, 4 or 5", args.len()));
    }
    let rate = require_real(&args[0])?;
    let nper = require_positive_int(&args[1])?;
    let pv = require_amount(&args[2])?;
    let fv = optional_amount(args.get(3), &pv)?;
    let ptype = require_type(args.get(4))?;
    let value = pmt_value(rate, nper, pv.value, fv.value, ptype)?;
    result_amount(&pv, value)
}

fn builtin_nper(args: &[Value]) -> Result<Value, ValueError> {
    if args.len() < 3 || args.len() > 5 {
        return Err(wrong_arity("nper", "3, 4 or 5", args.len()));
    }
    let rate = require_rate_gt_minus_one(&args[0])?;
    let pmt = require_amount(&args[1])?;
    let pv = require_amount(&args[2])?;
    if pv.dim != pmt.dim {
        return Err(ValueError::DimensionMismatch);
    }
    let fv = optional_amount(args.get(3), &pmt)?;
    let ptype = require_type(args.get(4))?;
    let value = if rate == 0.0 {
        if pmt.value == 0.0 {
            return Err(ValueError::DivisionByZero);
        }
        -(pv.value + fv.value) / pmt.value
    } else {
        let q = 1.0 + rate;
        let factor = 1.0 + rate * ptype as f64;
        let numerator = pmt.value * factor - fv.value * rate;
        let denominator = pmt.value * factor + pv.value * rate;
        if denominator == 0.0 || numerator / denominator <= 0.0 {
            return Err(ValueError::InvalidArgument(
                "number of periods is not real".into(),
            ));
        }
        (numerator / denominator).ln() / q.ln()
    };
    result_number(value)
}

fn builtin_ipmt(args: &[Value]) -> Result<Value, ValueError> {
    if args.len() < 4 || args.len() > 6 {
        return Err(wrong_arity("ipmt", "4, 5 or 6", args.len()));
    }
    let rate = require_nonnegative_rate(&args[0])?;
    let per = require_positive_int(&args[1])?;
    let nper = require_positive_int(&args[2])?;
    let pv = require_amount(&args[3])?;
    let fv = optional_amount(args.get(4), &pv)?;
    let ptype = require_type(args.get(5))?;
    let value = ipmt_value(rate, per, nper, pv.value, fv.value, ptype)?;
    result_amount(&pv, value)
}

fn builtin_ppmt(args: &[Value]) -> Result<Value, ValueError> {
    if args.len() < 4 || args.len() > 6 {
        return Err(wrong_arity("ppmt", "4, 5 or 6", args.len()));
    }
    let rate = require_real(&args[0])?;
    let per = require_positive_int(&args[1])?;
    let nper = require_positive_int(&args[2])?;
    let pv = require_amount(&args[3])?;
    let fv = optional_amount(args.get(4), &pv)?;
    let ptype = require_type(args.get(5))?;
    let total = pmt_value(rate, nper, pv.value, fv.value, ptype)?;
    let interest = ipmt_value(rate, per, nper, pv.value, fv.value, ptype)?;
    result_amount(&pv, total - interest)
}

fn builtin_rate(args: &[Value]) -> Result<Value, ValueError> {
    if args.len() < 3 || args.len() > 6 {
        return Err(wrong_arity("rate", "3, 4, 5 or 6", args.len()));
    }
    let nper = require_positive_int(&args[0])?;
    let pmt = require_amount(&args[1])?;
    let pv = require_amount(&args[2])?;
    if pv.dim != pmt.dim {
        return Err(ValueError::DimensionMismatch);
    }
    let fv = optional_amount(args.get(3), &pmt)?;
    let ptype = require_type(args.get(4))?;
    let guess = match args.get(5) {
        None => 0.1,
        Some(value) => require_real(value)?,
    };
    let n = nper as f64;
    let t = ptype as f64;
    let eval = |r: f64| -> Result<(f64, f64), ValueError> {
        if r <= -1.0 {
            return Err(ValueError::InvalidArgument(
                "rate must be greater than -1".into(),
            ));
        }
        let (pow, g, gp) = power_and_factors(r, n)?;
        let f = pmt.value * (1.0 + t * r) * g + pv.value * pow + fv.value;
        let df = pmt.value * (t * g + (1.0 + t * r) * gp) + pv.value * n * pow / (1.0 + r);
        Ok((f, df))
    };
    let mut rate = guess;
    for _ in 0..100 {
        if rate <= -1.0 {
            rate = 0.0;
        }
        let (f, df) = eval(rate)?;
        if !f.is_finite() || !df.is_finite() {
            return Err(ValueError::InvalidArgument("not converging".into()));
        }
        if df.abs() < 1e-300 {
            return Err(ValueError::InvalidArgument("not converging".into()));
        }
        let step = f / df;
        let mut next = rate - step;
        if next <= -1.0 {
            next = (rate - 1.0) * 0.5;
            if next <= -1.0 {
                next = -0.5;
            }
        }
        let converged = (next - rate).abs() <= 1e-14 * next.abs().max(1.0);
        rate = next;
        if converged {
            let (residual, _) = eval(rate)?;
            if residual.abs()
                <= 1e-8 * (pmt.value.abs() * n + pv.value.abs() + fv.value.abs()).max(1.0)
            {
                return result_number(rate);
            }
        }
    }
    Err(ValueError::InvalidArgument("not converging".into()))
}

fn builtin_npv(args: &[Value]) -> Result<Value, ValueError> {
    let (rate_arg, cash_arg) = two_args("npv", args)?;
    let rate = require_real(rate_arg)?;
    let (cashflows, reference) = extract_cashflows(cash_arg)?;
    let value = npv_slice(&cashflows, rate)?;
    result_amount(&reference, value)
}

fn builtin_irr(args: &[Value]) -> Result<Value, ValueError> {
    if args.is_empty() || args.len() > 2 {
        return Err(wrong_arity("irr", "1 or 2", args.len()));
    }
    let (cashflows, _) = extract_cashflows(&args[0])?;
    let guess = match args.get(1) {
        None => 0.1,
        Some(value) => require_real(value)?,
    };
    let has_positive = cashflows.iter().any(|&c| c > 0.0);
    let has_negative = cashflows.iter().any(|&c| c < 0.0);
    if !(has_positive && has_negative) {
        return Err(ValueError::InvalidArgument(
            "must contain at least one positive value and one negative value".into(),
        ));
    }
    let eval = |r: f64| -> Result<(f64, f64), ValueError> {
        if r <= -1.0 {
            return Err(ValueError::InvalidArgument(
                "rate must be greater than -1".into(),
            ));
        }
        let inv = 1.0 / (1.0 + r);
        let mut power = 1.0;
        let mut f = 0.0;
        let mut df = 0.0;
        for (index, &cash) in cashflows.iter().enumerate() {
            f += cash * power;
            if index > 0 {
                df -= (index as f64) * cash * power * inv;
            }
            power *= inv;
        }
        Ok((f, df))
    };
    let mut rate = guess;
    for _ in 0..100 {
        if rate <= -1.0 {
            rate = 0.0;
        }
        let (f, df) = eval(rate)?;
        if !f.is_finite() || !df.is_finite() || df.abs() < 1e-300 {
            return Err(ValueError::InvalidArgument("not converging".into()));
        }
        let step = f / df;
        let mut next = rate - step;
        if next <= -1.0 {
            next = (rate - 1.0) * 0.5;
            if next <= -1.0 {
                next = -0.5;
            }
        }
        let converged = (next - rate).abs() <= 1e-14 * next.abs().max(1.0);
        rate = next;
        if converged {
            let (residual, _) = eval(rate)?;
            let scale: f64 = cashflows.iter().map(|c| c.abs()).sum::<f64>().max(1.0);
            if residual.abs() <= 1e-8 * scale {
                return result_number(rate);
            }
        }
    }
    Err(ValueError::InvalidArgument("not converging".into()))
}

fn builtin_mirr(args: &[Value]) -> Result<Value, ValueError> {
    if args.len() != 3 {
        return Err(wrong_arity("mirr", "3", args.len()));
    }
    let (cashflows, _) = extract_cashflows(&args[0])?;
    let finance_rate = require_real(&args[1])?;
    let reinvest_rate = require_real(&args[2])?;
    if finance_rate <= -1.0 || reinvest_rate <= -1.0 {
        return Err(ValueError::InvalidArgument(
            "rates must be greater than -1".into(),
        ));
    }
    let n = cashflows.len();
    if n < 2 {
        return Err(ValueError::InvalidArgument(
            "need at least two cash flows".into(),
        ));
    }
    let mut fv_positive = 0.0;
    let mut pv_negative = 0.0;
    let mut has_positive = false;
    let mut has_negative = false;
    for (index, &cash) in cashflows.iter().enumerate() {
        if cash > 0.0 {
            has_positive = true;
            fv_positive += cash * (1.0 + reinvest_rate).powi((n - 1 - index) as i32);
        } else if cash < 0.0 {
            has_negative = true;
            pv_negative += cash / (1.0 + finance_rate).powi(index as i32);
        }
    }
    if !(has_positive && has_negative) || pv_negative == 0.0 {
        return Err(ValueError::InvalidArgument(
            "must contain at least one positive value and one negative value".into(),
        ));
    }
    let ratio = fv_positive / -pv_negative;
    if ratio < 0.0 {
        return Err(ValueError::InvalidArgument(
            "modified internal rate is not real".into(),
        ));
    }
    let value = ratio.powf(1.0 / (n as f64 - 1.0)) - 1.0;
    result_number(value)
}

fn builtin_eff(args: &[Value]) -> Result<Value, ValueError> {
    let (rate_arg, nper_arg) = two_args("eff", args)?;
    let rate = require_real(rate_arg)?;
    let nper = require_positive_int(nper_arg)?;
    let n = nper as f64;
    let ratio = rate / n;
    let base = 1.0 + ratio;
    let value = if base > 0.0 {
        (n * ratio.ln_1p()).exp_m1()
    } else {
        base.powi(nper as i32) - 1.0
    };
    result_number(value)
}

fn builtin_nom(args: &[Value]) -> Result<Value, ValueError> {
    let (apr_arg, nper_arg) = two_args("nom", args)?;
    let apr = require_rate_gt_minus_one(apr_arg)?;
    let nper = require_positive_real(nper_arg)?;
    let value = nper * (apr.ln_1p() / nper).exp_m1();
    result_number(value)
}

fn cumint_value(
    rate: f64,
    nper: i64,
    pv: f64,
    start: i64,
    end: i64,
    ptype: i64,
) -> Result<f64, ValueError> {
    if start < 1 || end < start || end > nper {
        return Err(ValueError::InvalidArgument(
            "must satisfy 1 <= start <= end <= nper".into(),
        ));
    }
    let count = end - start + 1;
    if count > 1_000_000 {
        return Err(ValueError::InvalidArgument(
            "period range is too large".into(),
        ));
    }
    let mut sum = 0.0;
    for per in start..=end {
        sum += ipmt_value(rate, per, nper, pv, 0.0, ptype)?;
    }
    Ok(sum)
}

fn builtin_cumint(args: &[Value]) -> Result<Value, ValueError> {
    if args.len() < 5 || args.len() > 6 {
        return Err(wrong_arity("cumint", "5 or 6", args.len()));
    }
    let rate = require_nonnegative_rate(&args[0])?;
    let nper = require_positive_int(&args[1])?;
    let pv = require_amount(&args[2])?;
    let start = require_positive_int(&args[3])?;
    let end = require_positive_int(&args[4])?;
    let ptype = require_type(args.get(5))?;
    let value = cumint_value(rate, nper, pv.value, start, end, ptype)?;
    result_amount(&pv, value)
}

fn builtin_cumprn(args: &[Value]) -> Result<Value, ValueError> {
    if args.len() < 5 || args.len() > 6 {
        return Err(wrong_arity("cumprn", "5 or 6", args.len()));
    }
    let rate = require_nonnegative_rate(&args[0])?;
    let nper = require_positive_int(&args[1])?;
    let pv = require_amount(&args[2])?;
    let start = require_positive_int(&args[3])?;
    let end = require_positive_int(&args[4])?;
    let ptype = require_type(args.get(5))?;
    let interest = cumint_value(rate, nper, pv.value, start, end, ptype)?;
    let total = pmt_value(rate, nper, pv.value, 0.0, ptype)?;
    let count = (end - start + 1) as f64;
    result_amount(&pv, count * total - interest)
}
