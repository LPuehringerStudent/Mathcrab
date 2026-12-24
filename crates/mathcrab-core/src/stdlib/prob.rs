//! Probability distributions, quantiles, deterministic samplers, and `rnd`/`Seed`.

use std::f64::consts::{PI, SQRT_2};
use std::sync::atomic::{AtomicU64, Ordering};

use crate::error::ValueError;
use crate::numeric::Number;
use crate::value::{Value, ValueKind};

use super::real_scalar;
use super::special::{erfc_real, ln_gamma_pos_real, regularized_beta, regularized_gamma_p};
use super::util::{real_f64, wrong_arity};

const RNG_MODULUS: u64 = 2_147_483_647;
const RNG_MULTIPLIER: u64 = 48_271;

/// Advance the Park-Miller state shared through [`crate::Environment`].
pub(super) fn uniform(rng: &AtomicU64) -> f64 {
    let mut state = rng.load(Ordering::Relaxed);
    if state == 0 || state >= RNG_MODULUS {
        state = 1;
    }
    let next = (state * RNG_MULTIPLIER) % RNG_MODULUS;
    rng.store(next, Ordering::Relaxed);
    next as f64 / RNG_MODULUS as f64
}

pub(super) fn standard_normal(rng: &AtomicU64) -> f64 {
    let u1 = uniform(rng).max(1e-300);
    let u2 = uniform(rng);
    (-2.0 * u1.ln()).sqrt() * (2.0 * PI * u2).cos()
}

/// Whether `name` is a density, probability or quantile function.
pub(crate) fn is_distribution(name: &str) -> bool {
    matches!(
        name,
        "dnorm"
            | "pnorm"
            | "qnorm"
            | "dunif"
            | "punif"
            | "qunif"
            | "dexp"
            | "pexp"
            | "qexp"
            | "dgamma"
            | "pgamma"
            | "qgamma"
            | "dbeta"
            | "pbeta"
            | "qbeta"
            | "dchisq"
            | "pchisq"
            | "qchisq"
            | "dt"
            | "pt"
            | "qt"
            | "df"
            | "pf"
            | "qf"
            | "dweibull"
            | "pweibull"
            | "qweibull"
            | "dlnorm"
            | "plnorm"
            | "qlnorm"
            | "dcauchy"
            | "pcauchy"
            | "qcauchy"
            | "dlogis"
            | "plogis"
            | "qlogis"
            | "dbinom"
            | "pbinom"
            | "qbinom"
            | "dpois"
            | "ppois"
            | "qpois"
            | "dgeom"
            | "pgeom"
            | "qgeom"
            | "dhypergeom"
            | "phypergeom"
            | "qhypergeom"
            | "dnbinom"
            | "pnbinom"
            | "qnbinom"
    )
}

#[inline(never)]
pub(crate) fn dispatch(
    name: &str,
    args: &[Value],
    rng: &AtomicU64,
) -> Option<Result<Value, ValueError>> {
    Some(match name {
        // Normal
        "dnorm" => map_first("dnorm", args, 3, |x, p| {
            let (mu, sigma) = normal_params(p)?;
            normal_pdf(real_scalar(x, "a number")?, mu, sigma)
        }),
        "pnorm" => map_first("pnorm", args, 3, |x, p| {
            let (mu, sigma) = normal_params(p)?;
            normal_cdf(real_scalar(x, "a number")?, mu, sigma)
        }),
        "qnorm" => map_first("qnorm", args, 3, |x, p| {
            let (mu, sigma) = normal_params(p)?;
            normal_quantile(real_scalar(x, "a probability")?, mu, sigma)
        }),
        "rnorm" => builtin_rnorm(args, rng),
        "cnorm" => map_first("cnorm", args, 1, |x, _| {
            normal_cdf(real_scalar(x, "a number")?, 0.0, 1.0)
        }),
        // Uniform
        "dunif" => map_first("dunif", args, 3, |x, p| {
            let (a, b) = interval_params(p)?;
            uniform_pdf(real_scalar(x, "a number")?, a, b)
        }),
        "punif" => map_first("punif", args, 3, |x, p| {
            let (a, b) = interval_params(p)?;
            uniform_cdf(real_scalar(x, "a number")?, a, b)
        }),
        "qunif" => map_first("qunif", args, 3, |x, p| {
            let (a, b) = interval_params(p)?;
            uniform_quantile(real_scalar(x, "a probability")?, a, b)
        }),
        "runif" => builtin_runif(args, rng),
        "gaussn" | "onefn" | "whiten" => builtin_noise(name, args, rng),
        // Exponential
        "dexp" => map_first("dexp", args, 2, |x, p| {
            let r = positive_param(p, 0, "rate")?;
            exponential_pdf(real_scalar(x, "a number")?, r)
        }),
        "pexp" => map_first("pexp", args, 2, |x, p| {
            let r = positive_param(p, 0, "rate")?;
            exponential_cdf(real_scalar(x, "a number")?, r)
        }),
        "qexp" => map_first("qexp", args, 2, |x, p| {
            let r = positive_param(p, 0, "rate")?;
            exponential_quantile(real_scalar(x, "a probability")?, r)
        }),
        "rexp" => builtin_rexp(args, rng),
        // Gamma
        "dgamma" => map_first("dgamma", args, 2, |x, p| {
            let s = positive_param(p, 0, "shape")?;
            gamma_pdf(real_scalar(x, "a number")?, s)
        }),
        "pgamma" => map_first("pgamma", args, 2, |x, p| {
            let s = positive_param(p, 0, "shape")?;
            gamma_cdf(real_scalar(x, "a number")?, s)
        }),
        "qgamma" => map_first("qgamma", args, 2, |x, p| {
            let s = positive_param(p, 0, "shape")?;
            gamma_quantile(real_scalar(x, "a probability")?, s)
        }),
        "rgamma" => builtin_rgamma(args, rng),
        // Beta
        "dbeta" => map_first("dbeta", args, 3, |x, p| {
            let (a, b) = two_positive_params(p, "shape")?;
            beta_pdf(real_scalar(x, "a number")?, a, b)
        }),
        "pbeta" => map_first("pbeta", args, 3, |x, p| {
            let (a, b) = two_positive_params(p, "shape")?;
            beta_cdf(real_scalar(x, "a number")?, a, b)
        }),
        "qbeta" => map_first("qbeta", args, 3, |x, p| {
            let (a, b) = two_positive_params(p, "shape")?;
            beta_quantile(real_scalar(x, "a probability")?, a, b)
        }),
        "rbeta" => builtin_rbeta(args, rng),
        // Chi-square
        "dchisq" => map_first("dchisq", args, 2, |x, p| {
            let d = positive_param(p, 0, "degrees of freedom")?;
            chisq_pdf(real_scalar(x, "a number")?, d)
        }),
        "pchisq" => map_first("pchisq", args, 2, |x, p| {
            let d = positive_param(p, 0, "degrees of freedom")?;
            chisq_cdf(real_scalar(x, "a number")?, d)
        }),
        "qchisq" => map_first("qchisq", args, 2, |x, p| {
            let d = positive_param(p, 0, "degrees of freedom")?;
            chisq_quantile(real_scalar(x, "a probability")?, d)
        }),
        "rchisq" => builtin_rchisq(args, rng),
        // Student t
        "dt" => map_first("dt", args, 2, |x, p| {
            let d = positive_param(p, 0, "degrees of freedom")?;
            student_t_pdf(real_scalar(x, "a number")?, d)
        }),
        "pt" => map_first("pt", args, 2, |x, p| {
            let d = positive_param(p, 0, "degrees of freedom")?;
            student_t_cdf(real_scalar(x, "a number")?, d)
        }),
        "qt" => map_first("qt", args, 2, |x, p| {
            let d = positive_param(p, 0, "degrees of freedom")?;
            student_t_quantile(real_scalar(x, "a probability")?, d)
        }),
        "rt" => builtin_rt(args, rng),
        // F
        "df" => map_first("dF", args, 3, |x, p| {
            let (d1, d2) = two_positive_params(p, "degrees of freedom")?;
            f_pdf(real_scalar(x, "a number")?, d1, d2)
        }),
        "pf" => map_first("pF", args, 3, |x, p| {
            let (d1, d2) = two_positive_params(p, "degrees of freedom")?;
            f_cdf(real_scalar(x, "a number")?, d1, d2)
        }),
        "qf" => map_first("qF", args, 3, |x, p| {
            let (d1, d2) = two_positive_params(p, "degrees of freedom")?;
            f_quantile(real_scalar(x, "a probability")?, d1, d2)
        }),
        "rf" => builtin_rf(args, rng),
        // Weibull
        "dweibull" => map_first("dweibull", args, 2, |x, p| {
            let s = positive_param(p, 0, "shape")?;
            weibull_pdf(real_scalar(x, "a number")?, s)
        }),
        "pweibull" => map_first("pweibull", args, 2, |x, p| {
            let s = positive_param(p, 0, "shape")?;
            weibull_cdf(real_scalar(x, "a number")?, s)
        }),
        "qweibull" => map_first("qweibull", args, 2, |x, p| {
            let s = positive_param(p, 0, "shape")?;
            weibull_quantile(real_scalar(x, "a probability")?, s)
        }),
        "rweibull" => builtin_rweibull(args, rng),
        // Log normal
        "dlnorm" => map_first("dlnorm", args, 3, |x, p| {
            let (mu, sigma) = normal_params(p)?;
            lognormal_pdf(real_scalar(x, "a number")?, mu, sigma)
        }),
        "plnorm" => map_first("plnorm", args, 3, |x, p| {
            let (mu, sigma) = normal_params(p)?;
            lognormal_cdf(real_scalar(x, "a number")?, mu, sigma)
        }),
        "qlnorm" => map_first("qlnorm", args, 3, |x, p| {
            let (mu, sigma) = normal_params(p)?;
            lognormal_quantile(real_scalar(x, "a probability")?, mu, sigma)
        }),
        "rlnorm" => builtin_rlnorm(args, rng),
        // Cauchy
        "dcauchy" => map_first("dcauchy", args, 3, |x, p| {
            let (l, s) = location_scale_params(p)?;
            cauchy_pdf(real_scalar(x, "a number")?, l, s)
        }),
        "pcauchy" => map_first("pcauchy", args, 3, |x, p| {
            let (l, s) = location_scale_params(p)?;
            cauchy_cdf(real_scalar(x, "a number")?, l, s)
        }),
        "qcauchy" => map_first("qcauchy", args, 3, |x, p| {
            let (l, s) = location_scale_params(p)?;
            cauchy_quantile(real_scalar(x, "a probability")?, l, s)
        }),
        "rcauchy" => builtin_rcauchy(args, rng),
        // Logistic
        "dlogis" => map_first("dlogis", args, 3, |x, p| {
            let (l, s) = location_scale_params(p)?;
            logistic_pdf(real_scalar(x, "a number")?, l, s)
        }),
        "plogis" => map_first("plogis", args, 3, |x, p| {
            let (l, s) = location_scale_params(p)?;
            logistic_cdf(real_scalar(x, "a number")?, l, s)
        }),
        "qlogis" => map_first("qlogis", args, 3, |x, p| {
            let (l, s) = location_scale_params(p)?;
            logistic_quantile(real_scalar(x, "a probability")?, l, s)
        }),
        "rlogis" => builtin_rlogis(args, rng),
        // Binomial
        "dbinom" => map_first("dbinom", args, 3, |x, p| {
            let n = nonnegative_int_param(p, 0, "trials")?;
            let prob = probability_param(p, 1)?;
            binomial_pdf(real_scalar(x, "a number")?, n as i64, prob)
        }),
        "pbinom" => map_first("pbinom", args, 3, |x, p| {
            let n = nonnegative_int_param(p, 0, "trials")?;
            let prob = probability_param(p, 1)?;
            binomial_cdf(real_scalar(x, "a number")?, n as i64, prob)
        }),
        "qbinom" => map_first("qbinom", args, 3, |x, p| {
            let n = nonnegative_int_param(p, 0, "trials")?;
            let prob = probability_param(p, 1)?;
            binomial_quantile(real_scalar(x, "a probability")?, n as i64, prob)
        }),
        "rbinom" => builtin_rbinom(args, rng),
        // Poisson
        "dpois" => map_first("dpois", args, 2, |x, p| {
            let lambda = positive_param(p, 0, "mean")?;
            poisson_pdf(real_scalar(x, "a number")?, lambda)
        }),
        "ppois" => map_first("ppois", args, 2, |x, p| {
            let lambda = positive_param(p, 0, "mean")?;
            poisson_cdf(real_scalar(x, "a number")?, lambda)
        }),
        "qpois" => map_first("qpois", args, 2, |x, p| {
            let lambda = positive_param(p, 0, "mean")?;
            poisson_quantile(real_scalar(x, "a probability")?, lambda)
        }),
        "rpois" => builtin_rpois(args, rng),
        // Geometric
        "dgeom" => map_first("dgeom", args, 2, |x, p| {
            let prob = probability_param(p, 0)?;
            geometric_pdf(real_scalar(x, "a number")?, prob)
        }),
        "pgeom" => map_first("pgeom", args, 2, |x, p| {
            let prob = probability_param(p, 0)?;
            geometric_cdf(real_scalar(x, "a number")?, prob)
        }),
        "qgeom" => map_first("qgeom", args, 2, |x, p| {
            let prob = probability_param(p, 0)?;
            geometric_quantile(real_scalar(x, "a probability")?, prob)
        }),
        "rgeom" => builtin_rgeom(args, rng),
        // Hypergeometric
        "dhypergeom" => map_first("dhypergeom", args, 4, |x, p| {
            let (a, b, n) = hyper_params(p)?;
            hypergeometric_pdf(real_scalar(x, "a number")?, a, b, n)
        }),
        "phypergeom" => map_first("phypergeom", args, 4, |x, p| {
            let (a, b, n) = hyper_params(p)?;
            hypergeometric_cdf(real_scalar(x, "a number")?, a, b, n)
        }),
        "qhypergeom" => map_first("qhypergeom", args, 4, |x, p| {
            let (a, b, n) = hyper_params(p)?;
            hypergeometric_quantile(real_scalar(x, "a probability")?, a, b, n)
        }),
        "rhypergeom" => builtin_rhypergeom(args, rng),
        // Negative binomial
        "dnbinom" => map_first("dnbinom", args, 3, |x, p| {
            let n = positive_int_param(p, 0, "size")?;
            let q = open_closed_probability_param(p, 1)?;
            negative_binomial_pdf(real_scalar(x, "a number")?, n as i64, q)
        }),
        "pnbinom" => map_first("pnbinom", args, 3, |x, p| {
            let n = positive_int_param(p, 0, "size")?;
            let q = open_closed_probability_param(p, 1)?;
            negative_binomial_cdf(real_scalar(x, "a number")?, n as i64, q)
        }),
        "qnbinom" => map_first("qnbinom", args, 3, |x, p| {
            let n = positive_int_param(p, 0, "size")?;
            let q = open_closed_probability_param(p, 1)?;
            negative_binomial_quantile(real_scalar(x, "a probability")?, n as i64, q)
        }),
        "rnbinom" => builtin_rnbinom(args, rng),
        // Random uniform scalar and seed control
        "rnd" => builtin_rnd(args, rng),
        "seed" => builtin_seed(args, rng),
        _ => return None,
    })
}

fn arity_label(arity: usize) -> &'static str {
    match arity {
        1 => "1",
        2 => "2",
        3 => "3",
        4 => "4",
        _ => "the expected number of",
    }
}

fn map_first<F>(name: &str, args: &[Value], arity: usize, op: F) -> Result<Value, ValueError>
where
    F: Fn(&Value, &[Value]) -> Result<f64, ValueError>,
{
    if args.len() != arity {
        return Err(wrong_arity(name, arity_label(arity), args.len()));
    }
    let params = if args.len() > 1 { &args[1..] } else { &[] };
    match &args[0] {
        Value::Vector(items) => {
            let mut data = Vec::with_capacity(items.len());
            for item in items {
                let value = op(item, params)?;
                data.push(Value::Number(Number::real(value)?));
            }
            Value::vector(data)
        }
        Value::Matrix(matrix) => {
            let mut data = Vec::with_capacity(matrix.data.len());
            for item in &matrix.data {
                let value = op(item, params)?;
                data.push(Value::Number(Number::real(value)?));
            }
            Value::matrix(matrix.rows, matrix.cols, data)
        }
        Value::Range(range) => {
            let len = range.len();
            let mut data = Vec::with_capacity(len);
            for index in 0..len {
                let item = range.element(index)?;
                let value = op(&item, params)?;
                data.push(Value::Number(Number::real(value)?));
            }
            Value::vector(data)
        }
        _ => op(&args[0], params).and_then(real_f64),
    }
}

fn require_finite(value: f64) -> Result<f64, ValueError> {
    if value.is_finite() {
        Ok(if value == 0.0 { 0.0 } else { value })
    } else {
        Err(ValueError::NonFiniteResult)
    }
}

fn param_real(params: &[Value], index: usize, label: &'static str) -> Result<f64, ValueError> {
    let value = params
        .get(index)
        .ok_or_else(|| ValueError::InvalidArgument(format!("missing parameter {label}")))?;
    match value {
        Value::Number(Number::Real(x)) => Ok(*x),
        Value::Number(Number::Complex(_)) => Err(ValueError::TypeMismatch {
            expected: "a real number",
            found: ValueKind::Number,
        }),
        Value::Quantity(_) => Err(ValueError::DimensionMismatch),
        other => Err(ValueError::TypeMismatch {
            expected: "a real number",
            found: other.kind(),
        }),
    }
}

fn positive_param(params: &[Value], index: usize, label: &'static str) -> Result<f64, ValueError> {
    let value = param_real(params, index, label)?;
    if value <= 0.0 {
        return Err(ValueError::InvalidArgument(format!(
            "{label} must be positive"
        )));
    }
    Ok(value)
}

fn two_positive_params(params: &[Value], label: &'static str) -> Result<(f64, f64), ValueError> {
    let first = positive_param(params, 0, label)?;
    let second = positive_param(params, 1, label)?;
    Ok((first, second))
}

fn normal_params(params: &[Value]) -> Result<(f64, f64), ValueError> {
    let mu = param_real(params, 0, "mean")?;
    let sigma = positive_param(params, 1, "standard deviation")?;
    Ok((mu, sigma))
}

fn interval_params(params: &[Value]) -> Result<(f64, f64), ValueError> {
    let a = param_real(params, 0, "lower bound")?;
    let b = param_real(params, 1, "upper bound")?;
    if a >= b {
        return Err(ValueError::InvalidArgument(
            "upper bound must be greater than lower bound".into(),
        ));
    }
    Ok((a, b))
}

fn location_scale_params(params: &[Value]) -> Result<(f64, f64), ValueError> {
    let location = param_real(params, 0, "location")?;
    let scale = positive_param(params, 1, "scale")?;
    Ok((location, scale))
}

fn probability_param(params: &[Value], index: usize) -> Result<f64, ValueError> {
    let p = param_real(params, index, "probability")?;
    if !(0.0..=1.0).contains(&p) {
        return Err(ValueError::InvalidArgument(
            "probability must be between 0 and 1".into(),
        ));
    }
    Ok(p)
}

fn open_closed_probability_param(params: &[Value], index: usize) -> Result<f64, ValueError> {
    let p = param_real(params, index, "probability")?;
    if p <= 0.0 || p > 1.0 {
        return Err(ValueError::InvalidArgument(
            "probability must be in (0, 1]".into(),
        ));
    }
    Ok(p)
}

fn positive_int_param(
    params: &[Value],
    index: usize,
    label: &'static str,
) -> Result<u64, ValueError> {
    let value = params
        .get(index)
        .ok_or_else(|| ValueError::InvalidArgument(format!("missing parameter {label}")))?;
    match value {
        Value::Number(Number::Real(x)) => {
            let rounded = x.round();
            if *x <= 0.0 || (*x - rounded).abs() > 1e-9 * x.abs().max(1.0) {
                return Err(ValueError::InvalidArgument(format!(
                    "{label} must be a positive integer"
                )));
            }
            if rounded > 9.0e15 {
                return Err(ValueError::InvalidArgument(format!("{label} is too large")));
            }
            Ok(rounded as u64)
        }
        Value::Quantity(_) => Err(ValueError::DimensionMismatch),
        other => Err(ValueError::TypeMismatch {
            expected: "a positive integer",
            found: other.kind(),
        }),
    }
}

fn nonnegative_int_param(
    params: &[Value],
    index: usize,
    label: &'static str,
) -> Result<u64, ValueError> {
    let value = params
        .get(index)
        .ok_or_else(|| ValueError::InvalidArgument(format!("missing parameter {label}")))?;
    match value {
        Value::Number(Number::Real(x)) => {
            let rounded = x.round();
            if *x < 0.0 || (*x - rounded).abs() > 1e-9 * x.abs().max(1.0) {
                return Err(ValueError::InvalidArgument(format!(
                    "{label} must be a non-negative integer"
                )));
            }
            if rounded > 9.0e15 {
                return Err(ValueError::InvalidArgument(format!("{label} is too large")));
            }
            Ok(rounded as u64)
        }
        Value::Quantity(_) => Err(ValueError::DimensionMismatch),
        other => Err(ValueError::TypeMismatch {
            expected: "a non-negative integer",
            found: other.kind(),
        }),
    }
}

// ---------------------------------------------------------------------------
// Continuous distributions
// ---------------------------------------------------------------------------

fn normal_pdf(x: f64, mu: f64, sigma: f64) -> Result<f64, ValueError> {
    let z = (x - mu) / sigma;
    require_finite((-0.5 * z * z).exp() / (sigma * (2.0 * PI).sqrt()))
}

fn normal_cdf(x: f64, mu: f64, sigma: f64) -> Result<f64, ValueError> {
    let z = (x - mu) / (sigma * SQRT_2);
    let value = 0.5 * erfc_real(-z)?;
    require_finite(value)
}

pub(crate) fn inverse_normal_cdf(p: f64) -> Result<f64, ValueError> {
    if !(p > 0.0 && p < 1.0) {
        return Err(ValueError::NonFiniteResult);
    }
    // Peter Acklam's rational approximation, refined with one Halley step.
    const A: [f64; 6] = [
        -3.969_683_028_665_376e1,
        2.209_460_984_245_205e2,
        -2.759_285_104_469_687e2,
        1.383_577_518_672_69e2,
        -3.066_479_806_614_716e1,
        2.506_628_277_459_239,
    ];
    const B: [f64; 5] = [
        -5.447_609_879_822_406e1,
        1.615_858_368_580_409e2,
        -1.556_989_798_598_866e2,
        6.680_131_188_771_972e1,
        -1.328_068_155_288_572e1,
    ];
    const C: [f64; 6] = [
        -7.784_894_002_430_293e-3,
        -3.223_964_580_411_365e-1,
        -2.400_758_277_161_838,
        -2.549_732_539_343_734,
        4.374_664_141_464_968,
        2.938_163_982_698_783,
    ];
    const D: [f64; 4] = [
        7.784_695_709_041_462e-3,
        3.224_671_290_700_398e-1,
        2.445_134_137_142_996,
        3.754_408_661_907_416,
    ];
    let mut x = if p < 0.02425 {
        let q = (-2.0 * p.ln()).sqrt();
        (((((C[0] * q + C[1]) * q + C[2]) * q + C[3]) * q + C[4]) * q + C[5])
            / ((((D[0] * q + D[1]) * q + D[2]) * q + D[3]) * q + 1.0)
    } else if p <= 0.97575 {
        let q = p - 0.5;
        let r = q * q;
        (((((A[0] * r + A[1]) * r + A[2]) * r + A[3]) * r + A[4]) * r + A[5]) * q
            / (((((B[0] * r + B[1]) * r + B[2]) * r + B[3]) * r + B[4]) * r + 1.0)
    } else {
        let q = (-2.0 * (1.0 - p).ln()).sqrt();
        -(((((C[0] * q + C[1]) * q + C[2]) * q + C[3]) * q + C[4]) * q + C[5])
            / ((((D[0] * q + D[1]) * q + D[2]) * q + D[3]) * q + 1.0)
    };
    if !x.is_finite() {
        return Err(ValueError::NonFiniteResult);
    }
    for _ in 0..2 {
        let cdf = 0.5 * erfc_real(-x / SQRT_2)?;
        let pdf = (-0.5 * x * x).exp() / (2.0 * PI).sqrt();
        if pdf < 1e-300 || !pdf.is_finite() {
            break;
        }
        let err = cdf - p;
        let u = err / pdf;
        x -= u / (1.0 + 0.5 * x * u);
    }
    require_finite(x)
}

fn normal_quantile(p: f64, mu: f64, sigma: f64) -> Result<f64, ValueError> {
    if !(0.0..=1.0).contains(&p) {
        return Err(ValueError::InvalidArgument(
            "probability must be between 0 and 1".into(),
        ));
    }
    let z = inverse_normal_cdf(p)?;
    require_finite(mu + sigma * z)
}

fn uniform_pdf(x: f64, a: f64, b: f64) -> Result<f64, ValueError> {
    if x < a || x > b {
        Ok(0.0)
    } else {
        require_finite(1.0 / (b - a))
    }
}

fn uniform_cdf(x: f64, a: f64, b: f64) -> Result<f64, ValueError> {
    if x <= a {
        Ok(0.0)
    } else if x >= b {
        Ok(1.0)
    } else {
        require_finite((x - a) / (b - a))
    }
}

fn uniform_quantile(p: f64, a: f64, b: f64) -> Result<f64, ValueError> {
    if !(0.0..=1.0).contains(&p) {
        return Err(ValueError::InvalidArgument(
            "probability must be between 0 and 1".into(),
        ));
    }
    require_finite(a + p * (b - a))
}

fn exponential_pdf(x: f64, rate: f64) -> Result<f64, ValueError> {
    if x < 0.0 {
        Ok(0.0)
    } else {
        require_finite(rate * (-rate * x).exp())
    }
}

fn exponential_cdf(x: f64, rate: f64) -> Result<f64, ValueError> {
    if x <= 0.0 {
        Ok(0.0)
    } else {
        require_finite(-(-rate * x).exp_m1())
    }
}

fn exponential_quantile(p: f64, rate: f64) -> Result<f64, ValueError> {
    if !(0.0..=1.0).contains(&p) {
        return Err(ValueError::InvalidArgument(
            "probability must be between 0 and 1".into(),
        ));
    }
    if p == 0.0 {
        return Ok(0.0);
    }
    if p == 1.0 {
        return Err(ValueError::NonFiniteResult);
    }
    require_finite(-(-p).ln_1p() / rate)
}

fn gamma_pdf(x: f64, shape: f64) -> Result<f64, ValueError> {
    if x <= 0.0 {
        return Ok(0.0);
    }
    let log_pdf = (shape - 1.0) * x.ln() - x - ln_gamma_pos_real(shape)?;
    require_finite(log_pdf.exp())
}

fn gamma_cdf(x: f64, shape: f64) -> Result<f64, ValueError> {
    if x <= 0.0 {
        return Ok(0.0);
    }
    regularized_gamma_p(shape, x).and_then(require_finite)
}

fn gamma_quantile(p: f64, shape: f64) -> Result<f64, ValueError> {
    if !(0.0..=1.0).contains(&p) {
        return Err(ValueError::InvalidArgument(
            "probability must be between 0 and 1".into(),
        ));
    }
    if p == 0.0 {
        return Ok(0.0);
    }
    if p == 1.0 {
        return Err(ValueError::NonFiniteResult);
    }
    inverse_gamma_cdf(p, shape)
}

fn inverse_gamma_cdf(p: f64, shape: f64) -> Result<f64, ValueError> {
    let z = inverse_normal_cdf(p)?;
    let mut guess = if shape >= 1.0 {
        let t = 1.0 - 1.0 / (9.0 * shape) + z / (3.0 * shape.sqrt());
        shape * t.max(1e-12).powi(3)
    } else {
        let lg = ln_gamma_pos_real(shape + 1.0)?;
        let x = (p.ln() + lg) / shape;
        if x > -50.0 { x.exp() } else { 1e-12 }
    };
    if !guess.is_finite() || guess <= 0.0 {
        guess = shape.max(1.0);
    }
    let mut lo = 0.0_f64;
    let mut hi = (guess * 2.0).max(shape + 1.0);
    while gamma_cdf(hi, shape)? < p {
        lo = hi;
        hi *= 2.0;
        if !hi.is_finite() {
            return Err(ValueError::NonFiniteResult);
        }
    }
    let mut x = guess.clamp(lo + 1e-300, hi);
    for _ in 0..120 {
        let cdf = gamma_cdf(x, shape)?;
        if (cdf - p).abs() <= 1e-14 * p.max(1e-300) {
            return require_finite(x);
        }
        if cdf < p {
            lo = x;
        } else {
            hi = x;
        }
        let log_pdf = (shape - 1.0) * x.ln() - x - ln_gamma_pos_real(shape)?;
        let pdf = log_pdf.exp();
        let mut next = if pdf.is_finite() && pdf > 1e-300 {
            x - (cdf - p) / pdf
        } else {
            f64::NAN
        };
        if !next.is_finite() || next <= lo || next >= hi {
            next = 0.5 * (lo + hi);
        }
        if (next - x).abs() <= 1e-13 * x.abs().max(1.0) {
            x = next;
            break;
        }
        x = next;
    }
    require_finite(x)
}

fn beta_pdf(x: f64, a: f64, b: f64) -> Result<f64, ValueError> {
    if x < 0.0 || x > 1.0 {
        return Ok(0.0);
    }
    if x == 0.0 {
        return if (a - 1.0).abs() < 1e-15 {
            require_finite(b)
        } else {
            Ok(0.0)
        };
    }
    if x == 1.0 {
        return if (b - 1.0).abs() < 1e-15 {
            require_finite(a)
        } else {
            Ok(0.0)
        };
    }
    let ln_beta = ln_gamma_pos_real(a)? + ln_gamma_pos_real(b)? - ln_gamma_pos_real(a + b)?;
    let log_pdf = (a - 1.0) * x.ln() + (b - 1.0) * (-x).ln_1p() - ln_beta;
    require_finite(log_pdf.exp())
}

fn beta_cdf(x: f64, a: f64, b: f64) -> Result<f64, ValueError> {
    if x <= 0.0 {
        return Ok(0.0);
    }
    if x >= 1.0 {
        return Ok(1.0);
    }
    regularized_beta(a, b, x).and_then(require_finite)
}

fn beta_quantile(p: f64, a: f64, b: f64) -> Result<f64, ValueError> {
    if !(0.0..=1.0).contains(&p) {
        return Err(ValueError::InvalidArgument(
            "probability must be between 0 and 1".into(),
        ));
    }
    if p == 0.0 {
        return Ok(0.0);
    }
    if p == 1.0 {
        return Ok(1.0);
    }
    inverse_beta_cdf(p, a, b)
}

fn inverse_beta_cdf(p: f64, a: f64, b: f64) -> Result<f64, ValueError> {
    let mut lo = 0.0_f64;
    let mut hi = 1.0_f64;
    let mut x = (a / (a + b)).clamp(1e-6, 1.0 - 1e-6);
    for _ in 0..150 {
        let cdf = beta_cdf(x, a, b)?;
        if (cdf - p).abs() <= 1e-14 * p.max(1e-300) {
            return require_finite(x);
        }
        if cdf < p {
            lo = x;
        } else {
            hi = x;
        }
        let ln_beta = ln_gamma_pos_real(a)? + ln_gamma_pos_real(b)? - ln_gamma_pos_real(a + b)?;
        let log_pdf = (a - 1.0) * x.ln() + (b - 1.0) * (-x).ln_1p() - ln_beta;
        let pdf = log_pdf.exp();
        let mut next = if pdf.is_finite() && pdf > 1e-300 {
            x - (cdf - p) / pdf
        } else {
            f64::NAN
        };
        if !next.is_finite() || next <= lo || next >= hi {
            next = 0.5 * (lo + hi);
        }
        if (next - x).abs() <= 1e-14 * x.abs().max(1e-300) {
            x = next;
            break;
        }
        x = next;
    }
    require_finite(x)
}

fn chisq_pdf(x: f64, df: f64) -> Result<f64, ValueError> {
    if x < 0.0 {
        return Ok(0.0);
    }
    if x == 0.0 {
        return if (df - 2.0).abs() < 1e-12 {
            Ok(0.5)
        } else {
            Ok(0.0)
        };
    }
    let shape = 0.5 * df;
    let log_pdf =
        (shape - 1.0) * x.ln() - 0.5 * x - shape * 2.0_f64.ln() - ln_gamma_pos_real(shape)?;
    require_finite(log_pdf.exp())
}

fn chisq_cdf(x: f64, df: f64) -> Result<f64, ValueError> {
    if x <= 0.0 {
        return Ok(0.0);
    }
    regularized_gamma_p(0.5 * df, 0.5 * x).and_then(require_finite)
}

fn chisq_quantile(p: f64, df: f64) -> Result<f64, ValueError> {
    if !(0.0..=1.0).contains(&p) {
        return Err(ValueError::InvalidArgument(
            "probability must be between 0 and 1".into(),
        ));
    }
    if p == 0.0 {
        return Ok(0.0);
    }
    if p == 1.0 {
        return Err(ValueError::NonFiniteResult);
    }
    require_finite(2.0 * inverse_gamma_cdf(p, 0.5 * df)?)
}

fn student_t_pdf(x: f64, df: f64) -> Result<f64, ValueError> {
    let log_pdf = ln_gamma_pos_real(0.5 * (df + 1.0))?
        - ln_gamma_pos_real(0.5 * df)?
        - 0.5 * (df * PI).ln()
        - 0.5 * (df + 1.0) * (x * x / df).ln_1p();
    require_finite(log_pdf.exp())
}

fn student_t_cdf(x: f64, df: f64) -> Result<f64, ValueError> {
    if x == 0.0 {
        return Ok(0.5);
    }
    let t = df / (df + x * x);
    let ib = regularized_beta(0.5 * df, 0.5, t)?;
    let value = if x > 0.0 { 1.0 - 0.5 * ib } else { 0.5 * ib };
    require_finite(value)
}

/// Probability of more than `x`, which keeps its digits when it is tiny.
pub(super) fn student_t_upper_tail(x: f64, df: f64) -> Result<f64, ValueError> {
    let tail = 0.5 * regularized_beta(0.5 * df, 0.5, df / (df + x * x))?;
    require_finite(if x >= 0.0 { tail } else { 1.0 - tail })
}

pub(crate) fn student_t_quantile(p: f64, df: f64) -> Result<f64, ValueError> {
    if !(0.0..=1.0).contains(&p) {
        return Err(ValueError::InvalidArgument(
            "probability must be between 0 and 1".into(),
        ));
    }
    if p == 0.5 {
        return Ok(0.0);
    }
    if p == 0.0 || p == 1.0 {
        return Err(ValueError::NonFiniteResult);
    }
    if p < 0.5 {
        return Ok(-student_t_quantile(1.0 - p, df)?);
    }
    let mut lo = 0.0_f64;
    let mut hi = 1.0_f64;
    while student_t_cdf(hi, df)? < p {
        lo = hi;
        hi *= 2.0;
        if !hi.is_finite() {
            return Err(ValueError::NonFiniteResult);
        }
    }
    for _ in 0..150 {
        let mid = 0.5 * (lo + hi);
        let cdf = student_t_cdf(mid, df)?;
        if (cdf - p).abs() <= 1e-14 * p.max(1e-300) {
            return require_finite(mid);
        }
        if cdf < p {
            lo = mid;
        } else {
            hi = mid;
        }
        if (hi - lo).abs() <= 1e-13 * mid.abs().max(1.0) {
            return require_finite(0.5 * (lo + hi));
        }
    }
    require_finite(0.5 * (lo + hi))
}

fn f_pdf(x: f64, d1: f64, d2: f64) -> Result<f64, ValueError> {
    if x < 0.0 {
        return Ok(0.0);
    }
    if x == 0.0 {
        return if (d1 - 2.0).abs() < 1e-12 {
            Ok(1.0)
        } else {
            Ok(0.0)
        };
    }
    let a = 0.5 * d1;
    let b = 0.5 * d2;
    let ln_beta = ln_gamma_pos_real(a)? + ln_gamma_pos_real(b)? - ln_gamma_pos_real(a + b)?;
    let log_pdf =
        a * (d1 / d2).ln() + (a - 1.0) * x.ln() - (a + b) * (d1 * x / d2).ln_1p() - ln_beta;
    require_finite(log_pdf.exp())
}

fn f_cdf(x: f64, d1: f64, d2: f64) -> Result<f64, ValueError> {
    if x <= 0.0 {
        return Ok(0.0);
    }
    let a = 0.5 * d1;
    let b = 0.5 * d2;
    let y = d1 * x / (d1 * x + d2);
    regularized_beta(a, b, y).and_then(require_finite)
}

/// Probability of more than `x`, which keeps its digits when it is tiny.
pub(super) fn f_upper_tail(x: f64, d1: f64, d2: f64) -> Result<f64, ValueError> {
    if x <= 0.0 {
        return Ok(1.0);
    }
    regularized_beta(0.5 * d2, 0.5 * d1, d2 / (d2 + d1 * x)).and_then(require_finite)
}

fn f_quantile(p: f64, d1: f64, d2: f64) -> Result<f64, ValueError> {
    if !(0.0..=1.0).contains(&p) {
        return Err(ValueError::InvalidArgument(
            "probability must be between 0 and 1".into(),
        ));
    }
    if p == 0.0 {
        return Ok(0.0);
    }
    if p == 1.0 {
        return Err(ValueError::NonFiniteResult);
    }
    let y = inverse_beta_cdf(p, 0.5 * d1, 0.5 * d2)?;
    if y >= 1.0 {
        return Err(ValueError::NonFiniteResult);
    }
    require_finite(d2 * y / (d1 * (1.0 - y)))
}

fn weibull_pdf(x: f64, shape: f64) -> Result<f64, ValueError> {
    if x < 0.0 {
        return Ok(0.0);
    }
    if x == 0.0 {
        return if (shape - 1.0).abs() < 1e-12 {
            Ok(1.0)
        } else {
            Ok(0.0)
        };
    }
    let xs = x.powf(shape);
    if xs.is_infinite() {
        return Ok(0.0);
    }
    require_finite(shape * x.powf(shape - 1.0) * (-xs).exp())
}

fn weibull_cdf(x: f64, shape: f64) -> Result<f64, ValueError> {
    if x <= 0.0 {
        return Ok(0.0);
    }
    let xs = x.powf(shape);
    if xs.is_infinite() {
        return Ok(1.0);
    }
    require_finite(-(-xs).exp_m1())
}

fn weibull_quantile(p: f64, shape: f64) -> Result<f64, ValueError> {
    if !(0.0..=1.0).contains(&p) {
        return Err(ValueError::InvalidArgument(
            "probability must be between 0 and 1".into(),
        ));
    }
    if p == 0.0 {
        return Ok(0.0);
    }
    if p == 1.0 {
        return Err(ValueError::NonFiniteResult);
    }
    require_finite((-(-p).ln_1p()).powf(1.0 / shape))
}

fn lognormal_pdf(x: f64, mu: f64, sigma: f64) -> Result<f64, ValueError> {
    if x <= 0.0 {
        return Ok(0.0);
    }
    let z = (x.ln() - mu) / sigma;
    require_finite((-0.5 * z * z).exp() / (x * sigma * (2.0 * PI).sqrt()))
}

fn lognormal_cdf(x: f64, mu: f64, sigma: f64) -> Result<f64, ValueError> {
    if x <= 0.0 {
        return Ok(0.0);
    }
    normal_cdf(x.ln(), mu, sigma)
}

fn lognormal_quantile(p: f64, mu: f64, sigma: f64) -> Result<f64, ValueError> {
    if !(0.0..=1.0).contains(&p) {
        return Err(ValueError::InvalidArgument(
            "probability must be between 0 and 1".into(),
        ));
    }
    if p == 0.0 {
        return Ok(0.0);
    }
    if p == 1.0 {
        return Err(ValueError::NonFiniteResult);
    }
    let z = inverse_normal_cdf(p)?;
    require_finite((mu + sigma * z).exp())
}

fn cauchy_pdf(x: f64, location: f64, scale: f64) -> Result<f64, ValueError> {
    let z = (x - location) / scale;
    require_finite(1.0 / (PI * scale * (1.0 + z * z)))
}

fn cauchy_cdf(x: f64, location: f64, scale: f64) -> Result<f64, ValueError> {
    require_finite(0.5 + ((x - location) / scale).atan() / PI)
}

fn cauchy_quantile(p: f64, location: f64, scale: f64) -> Result<f64, ValueError> {
    if !(0.0..=1.0).contains(&p) {
        return Err(ValueError::InvalidArgument(
            "probability must be between 0 and 1".into(),
        ));
    }
    if p == 0.0 || p == 1.0 {
        return Err(ValueError::NonFiniteResult);
    }
    require_finite(location + scale * (PI * (p - 0.5)).tan())
}

fn logistic_pdf(x: f64, location: f64, scale: f64) -> Result<f64, ValueError> {
    let z = (x - location).abs() / scale;
    let e = (-z).exp();
    require_finite(e / (scale * (1.0 + e) * (1.0 + e)))
}

fn logistic_cdf(x: f64, location: f64, scale: f64) -> Result<f64, ValueError> {
    let z = (x - location) / scale;
    let value = if z >= 0.0 {
        1.0 / (1.0 + (-z).exp())
    } else {
        let e = z.exp();
        e / (1.0 + e)
    };
    require_finite(value)
}

fn logistic_quantile(p: f64, location: f64, scale: f64) -> Result<f64, ValueError> {
    if !(0.0..=1.0).contains(&p) {
        return Err(ValueError::InvalidArgument(
            "probability must be between 0 and 1".into(),
        ));
    }
    if p == 0.0 || p == 1.0 {
        return Err(ValueError::NonFiniteResult);
    }
    require_finite(location + scale * (p.ln() - (-p).ln_1p()))
}

// ---------------------------------------------------------------------------
// Discrete distributions
// ---------------------------------------------------------------------------

fn ln_comb_int(n: f64, k: f64) -> Result<f64, ValueError> {
    if k < 0.0 || k > n {
        return Ok(f64::NEG_INFINITY);
    }
    Ok(ln_gamma_pos_real(n + 1.0)? - ln_gamma_pos_real(k + 1.0)? - ln_gamma_pos_real(n - k + 1.0)?)
}

fn binomial_pdf(k: f64, n: i64, p: f64) -> Result<f64, ValueError> {
    if k < 0.0 || k > n as f64 || (k - k.round()).abs() > 1e-12 {
        return Ok(0.0);
    }
    let k = k.round();
    if p == 0.0 {
        return Ok(if k == 0.0 { 1.0 } else { 0.0 });
    }
    if p == 1.0 {
        return Ok(if k == n as f64 { 1.0 } else { 0.0 });
    }
    let log_pmf = ln_comb_int(n as f64, k)? + k * p.ln() + (n as f64 - k) * (-p).ln_1p();
    require_finite(log_pmf.exp())
}

fn binomial_cdf(k: f64, n: i64, p: f64) -> Result<f64, ValueError> {
    if k < 0.0 {
        return Ok(0.0);
    }
    if k >= n as f64 {
        return Ok(1.0);
    }
    if p == 0.0 {
        return Ok(1.0);
    }
    if p == 1.0 {
        return Ok(0.0);
    }
    let kf = k.floor();
    if kf >= n as f64 {
        return Ok(1.0);
    }
    // P(X <= k) = I_{1-p}(n-k, k+1)
    regularized_beta((n as f64 - kf).max(0.0), kf + 1.0, 1.0 - p).and_then(require_finite)
}

fn binomial_quantile(p: f64, n: i64, prob: f64) -> Result<f64, ValueError> {
    if !(0.0..=1.0).contains(&p) {
        return Err(ValueError::InvalidArgument(
            "probability must be between 0 and 1".into(),
        ));
    }
    if p <= 0.0 {
        return Ok(0.0);
    }
    if p >= 1.0 {
        return Ok(n as f64);
    }
    let mut lo = 0_i64;
    let mut hi = n;
    while lo < hi {
        let mid = lo + (hi - lo) / 2;
        if binomial_cdf(mid as f64, n, prob)? >= p {
            hi = mid;
        } else {
            lo = mid + 1;
        }
    }
    Ok(lo as f64)
}

/// Regularized upper incomplete gamma `Q(a, x)`.
fn gamma_regularized_q(a: f64, x: f64) -> Result<f64, ValueError> {
    if a <= 0.0 {
        return Err(ValueError::InvalidArgument("shape must be positive".into()));
    }
    if x <= 0.0 {
        return Ok(1.0);
    }
    if x < a + 1.0 {
        Ok(1.0 - regularized_gamma_p(a, x)?)
    } else {
        const FPMIN: f64 = 1e-300;
        let mut b = x + 1.0 - a;
        let mut c = 1.0 / FPMIN;
        let mut d = 1.0 / b;
        let mut h = d;
        for i in 1..=500 {
            let fi = i as f64;
            let an = -fi * (fi - a);
            b += 2.0;
            d = an * d + b;
            if d.abs() < FPMIN {
                d = FPMIN;
            }
            c = b + an / c;
            if c.abs() < FPMIN {
                c = FPMIN;
            }
            d = 1.0 / d;
            let del = d * c;
            h *= del;
            if (del - 1.0).abs() < 1e-16 {
                break;
            }
        }
        let ln_pref = -x + a * x.ln() - ln_gamma_pos_real(a)?;
        require_finite(ln_pref.exp() * h)
    }
}

fn poisson_pdf(k: f64, lambda: f64) -> Result<f64, ValueError> {
    if k < 0.0 || (k - k.round()).abs() > 1e-12 {
        return Ok(0.0);
    }
    let k = k.round();
    let log_pmf = k * lambda.ln() - lambda - ln_gamma_pos_real(k + 1.0)?;
    require_finite(log_pmf.exp())
}

fn poisson_cdf(k: f64, lambda: f64) -> Result<f64, ValueError> {
    if k < 0.0 {
        return Ok(0.0);
    }
    let kf = k.floor();
    gamma_regularized_q(kf + 1.0, lambda).and_then(require_finite)
}

fn poisson_quantile_internal(p: f64, lambda: f64) -> Result<f64, ValueError> {
    if p <= 0.0 {
        return Ok(0.0);
    }
    if p >= 1.0 {
        return Err(ValueError::NonFiniteResult);
    }
    let mut hi = (lambda + 8.0 * lambda.sqrt() + 10.0).ceil().max(1.0) as i64;
    while poisson_cdf(hi as f64, lambda)? < p {
        hi = hi.saturating_mul(2).max(hi + 1);
        if hi > 1_000_000_000 {
            return Err(ValueError::NonFiniteResult);
        }
    }
    let mut lo = 0_i64;
    while lo < hi {
        let mid = lo + (hi - lo) / 2;
        if poisson_cdf(mid as f64, lambda)? >= p {
            hi = mid;
        } else {
            lo = mid + 1;
        }
    }
    Ok(lo as f64)
}

fn poisson_quantile(p: f64, lambda: f64) -> Result<f64, ValueError> {
    if !(0.0..=1.0).contains(&p) {
        return Err(ValueError::InvalidArgument(
            "probability must be between 0 and 1".into(),
        ));
    }
    poisson_quantile_internal(p, lambda)
}

fn geometric_pdf(k: f64, q: f64) -> Result<f64, ValueError> {
    if k < 1.0 || (k - k.round()).abs() > 1e-12 {
        return Ok(0.0);
    }
    if q <= 0.0 {
        return Ok(0.0);
    }
    if q >= 1.0 {
        return Ok(if k == 1.0 { 1.0 } else { 0.0 });
    }
    let log_pmf = q.ln() + (k - 1.0) * (-q).ln_1p();
    require_finite(log_pmf.exp())
}

fn geometric_cdf(k: f64, q: f64) -> Result<f64, ValueError> {
    if k < 1.0 {
        return Ok(0.0);
    }
    if q <= 0.0 {
        return Ok(0.0);
    }
    if q >= 1.0 {
        return Ok(1.0);
    }
    let n = k.floor();
    require_finite(-((n * (-q).ln_1p()).exp_m1()))
}

fn geometric_quantile_internal(p: f64, q: f64) -> Result<f64, ValueError> {
    if p <= 0.0 {
        return Ok(0.0);
    }
    if q >= 1.0 {
        return Ok(1.0);
    }
    if p >= 1.0 {
        return Err(ValueError::NonFiniteResult);
    }
    let raw = ((-p).ln_1p() / (-q).ln_1p()).ceil();
    let mut k = raw.max(1.0) as i64;
    while k > 1 && geometric_cdf((k - 1) as f64, q)? >= p {
        k -= 1;
    }
    while geometric_cdf(k as f64, q)? < p {
        k += 1;
        if k > 1_000_000_000 {
            return Err(ValueError::NonFiniteResult);
        }
    }
    Ok(k as f64)
}

fn geometric_quantile(p: f64, q: f64) -> Result<f64, ValueError> {
    if !(0.0..=1.0).contains(&p) {
        return Err(ValueError::InvalidArgument(
            "probability must be between 0 and 1".into(),
        ));
    }
    geometric_quantile_internal(p, q)
}

fn hyper_params(params: &[Value]) -> Result<(u64, u64, u64), ValueError> {
    let a = nonnegative_int_param(params, 0, "successes")?;
    let b = nonnegative_int_param(params, 1, "failures")?;
    let n = nonnegative_int_param(params, 2, "draws")?;
    if n > a + b {
        return Err(ValueError::InvalidArgument(
            "sample size must not exceed population size".into(),
        ));
    }
    Ok((a, b, n))
}

fn hyper_bounds(a: u64, b: u64, n: u64) -> (u64, u64) {
    let lower = n.saturating_sub(b);
    let upper = n.min(a);
    (lower, upper)
}

fn hyper_log_pmf(m: i64, a: u64, b: u64, n: u64) -> Result<f64, ValueError> {
    if m < 0 {
        return Ok(f64::NEG_INFINITY);
    }
    let m = m as f64;
    let a_f = a as f64;
    let b_f = b as f64;
    let n_f = n as f64;
    let ln_a = ln_comb_int(a_f, m)?;
    let ln_b = ln_comb_int(b_f, n_f - m)?;
    let ln_tot = ln_comb_int(a_f + b_f, n_f)?;
    Ok(ln_a + ln_b - ln_tot)
}

fn hypergeometric_pdf(m: f64, a: u64, b: u64, n: u64) -> Result<f64, ValueError> {
    if (m - m.round()).abs() > 1e-12 {
        return Ok(0.0);
    }
    let lower = n.saturating_sub(b);
    let upper = n.min(a);
    if m < lower as f64 || m > upper as f64 {
        return Ok(0.0);
    }
    let log_pmf = hyper_log_pmf(m.round() as i64, a, b, n)?;
    if !log_pmf.is_finite() {
        return Ok(0.0);
    }
    require_finite(log_pmf.exp())
}

fn hypergeometric_cdf(m: f64, a: u64, b: u64, n: u64) -> Result<f64, ValueError> {
    let (lower, upper) = hyper_bounds(a, b, n);
    if m < lower as f64 {
        return Ok(0.0);
    }
    if m >= upper as f64 {
        return Ok(1.0);
    }
    let last = (m.floor() as u64).min(upper);
    let mut max_log = f64::NEG_INFINITY;
    let mut logs = Vec::with_capacity((last - lower + 1) as usize);
    for i in lower..=last {
        let log_pmf = hyper_log_pmf(i as i64, a, b, n)?;
        if log_pmf.is_finite() {
            if log_pmf > max_log {
                max_log = log_pmf;
            }
            logs.push(log_pmf);
        }
    }
    if logs.is_empty() || !max_log.is_finite() {
        return Ok(0.0);
    }
    let sum: f64 = logs.iter().map(|log| (log - max_log).exp()).sum();
    require_finite((max_log.exp() * sum).min(1.0))
}

fn hypergeometric_quantile(p: f64, a: u64, b: u64, n: u64) -> Result<f64, ValueError> {
    if !(0.0..=1.0).contains(&p) {
        return Err(ValueError::InvalidArgument(
            "probability must be between 0 and 1".into(),
        ));
    }
    let (lower, upper) = hyper_bounds(a, b, n);
    if p <= 0.0 {
        return Ok(lower as f64);
    }
    if p >= 1.0 {
        return Ok(upper as f64);
    }
    if lower == upper {
        return Ok(lower as f64);
    }
    let mut lo = lower;
    let mut hi = upper;
    while lo < hi {
        let mid = lo + (hi - lo) / 2;
        if hypergeometric_cdf(mid as f64, a, b, n)? >= p {
            hi = mid;
        } else {
            lo = mid + 1;
        }
    }
    Ok(lo as f64)
}

fn negative_binomial_pdf(k: f64, n: i64, q: f64) -> Result<f64, ValueError> {
    if k < 0.0 || (k - k.round()).abs() > 1e-12 {
        return Ok(0.0);
    }
    let k = k.round();
    if q >= 1.0 {
        return Ok(if k == 0.0 { 1.0 } else { 0.0 });
    }
    let log_pmf = ln_gamma_pos_real(n as f64 + k)?
        - ln_gamma_pos_real(k + 1.0)?
        - ln_gamma_pos_real(n as f64)?
        + n as f64 * q.ln()
        + k * (-q).ln_1p();
    require_finite(log_pmf.exp())
}

fn negative_binomial_cdf(k: f64, n: i64, q: f64) -> Result<f64, ValueError> {
    if k < 0.0 {
        return Ok(0.0);
    }
    if q >= 1.0 {
        return Ok(1.0);
    }
    let kf = k.floor();
    regularized_beta(n as f64, kf + 1.0, q).and_then(require_finite)
}

fn negative_binomial_quantile_internal(p: f64, n: i64, q: f64) -> Result<f64, ValueError> {
    if p <= 0.0 {
        return Ok(0.0);
    }
    if q >= 1.0 {
        return Ok(0.0);
    }
    if p >= 1.0 {
        return Err(ValueError::NonFiniteResult);
    }
    let mut hi = 1_i64;
    while negative_binomial_cdf(hi as f64, n, q)? < p {
        hi = hi.saturating_mul(2).max(hi + 1);
        if hi > 1_000_000_000 {
            return Err(ValueError::NonFiniteResult);
        }
    }
    let mut lo = 0_i64;
    while lo < hi {
        let mid = lo + (hi - lo) / 2;
        if negative_binomial_cdf(mid as f64, n, q)? >= p {
            hi = mid;
        } else {
            lo = mid + 1;
        }
    }
    Ok(lo as f64)
}

fn negative_binomial_quantile(p: f64, n: i64, q: f64) -> Result<f64, ValueError> {
    if !(0.0..=1.0).contains(&p) {
        return Err(ValueError::InvalidArgument(
            "probability must be between 0 and 1".into(),
        ));
    }
    negative_binomial_quantile_internal(p, n, q)
}

// ---------------------------------------------------------------------------
// Samplers
// ---------------------------------------------------------------------------

fn sample_count<'a>(
    args: &'a [Value],
    name: &str,
    expected: usize,
) -> Result<(usize, &'a [Value]), ValueError> {
    if args.len() != expected {
        return Err(wrong_arity(name, arity_label(expected), args.len()));
    }
    let count = positive_int_param(&args[0..1], 0, "sample size")?;
    if count > 1_000_000 {
        return Err(ValueError::InvalidArgument(
            "sample size is too large".into(),
        ));
    }
    Ok((count as usize, &args[1..]))
}

fn gamma_sample(rng: &AtomicU64, shape: f64) -> Result<f64, ValueError> {
    if shape < 1.0 {
        let g = gamma_sample(rng, shape + 1.0)?;
        let u = uniform(rng).max(1e-300);
        return require_finite(g * u.powf(1.0 / shape));
    }
    let d = shape - 1.0 / 3.0;
    let c = 1.0 / (9.0 * d).sqrt();
    for _ in 0..1000 {
        let x = loop {
            let candidate = standard_normal(rng);
            if candidate.is_finite() && candidate.abs() < 10.0 {
                break candidate;
            }
        };
        let v = 1.0 + c * x;
        if v <= 0.0 {
            continue;
        }
        let v = v * v * v;
        let u = uniform(rng);
        let x2 = x * x;
        if u < 1.0 - 0.0331 * x2 * x2 || u.ln() < 0.5 * x2 + d * (1.0 - v + v.ln()) {
            return require_finite(d * v);
        }
    }
    Err(ValueError::NonFiniteResult)
}

fn builtin_rnorm(args: &[Value], rng: &AtomicU64) -> Result<Value, ValueError> {
    let (count, params) = sample_count(args, "rnorm", 3)?;
    let (mu, sigma) = normal_params(params)?;
    let mut out = Vec::with_capacity(count);
    for _ in 0..count {
        out.push(mu + sigma * standard_normal(rng));
    }
    super::real_vector_value(out)
}

/// `n` samples of Gaussian, 1/f or uniform white noise around zero.
fn builtin_noise(name: &str, args: &[Value], rng: &AtomicU64) -> Result<Value, ValueError> {
    let (count, _) = sample_count(args, name, 1)?;
    if count < 2 {
        return Err(ValueError::InvalidArgument("must be >= 2".into()));
    }
    let samples = (0..count).map(|_| match name {
        "whiten" => uniform(rng) - 0.5,
        _ => standard_normal(rng),
    });
    let samples: Vec<f64> = samples.collect();
    super::real_vector_value(if name == "onefn" {
        super::signal::pink_noise(&samples)?
    } else {
        samples
    })
}

fn builtin_runif(args: &[Value], rng: &AtomicU64) -> Result<Value, ValueError> {
    let (count, params) = sample_count(args, "runif", 3)?;
    let (a, b) = interval_params(params)?;
    let mut out = Vec::with_capacity(count);
    for _ in 0..count {
        out.push(a + uniform(rng) * (b - a));
    }
    super::real_vector_value(out)
}

fn builtin_rexp(args: &[Value], rng: &AtomicU64) -> Result<Value, ValueError> {
    let (count, params) = sample_count(args, "rexp", 2)?;
    let rate = positive_param(params, 0, "rate")?;
    let mut out = Vec::with_capacity(count);
    for _ in 0..count {
        let u = uniform(rng).max(1e-300);
        out.push(-u.ln() / rate);
    }
    super::real_vector_value(out)
}

fn builtin_rgamma(args: &[Value], rng: &AtomicU64) -> Result<Value, ValueError> {
    let (count, params) = sample_count(args, "rgamma", 2)?;
    let shape = positive_param(params, 0, "shape")?;
    let mut out = Vec::with_capacity(count);
    for _ in 0..count {
        out.push(gamma_sample(rng, shape)?);
    }
    super::real_vector_value(out)
}

fn builtin_rbeta(args: &[Value], rng: &AtomicU64) -> Result<Value, ValueError> {
    let (count, params) = sample_count(args, "rbeta", 3)?;
    let (a, b) = two_positive_params(params, "shape")?;
    let mut out = Vec::with_capacity(count);
    for _ in 0..count {
        let x = gamma_sample(rng, a)?;
        let y = gamma_sample(rng, b)?;
        let sum = x + y;
        if sum <= 0.0 {
            return Err(ValueError::NonFiniteResult);
        }
        out.push(x / sum);
    }
    super::real_vector_value(out)
}

fn builtin_rchisq(args: &[Value], rng: &AtomicU64) -> Result<Value, ValueError> {
    let (count, params) = sample_count(args, "rchisq", 2)?;
    let df = positive_param(params, 0, "degrees of freedom")?;
    let mut out = Vec::with_capacity(count);
    for _ in 0..count {
        out.push(2.0 * gamma_sample(rng, 0.5 * df)?);
    }
    super::real_vector_value(out)
}

fn builtin_rt(args: &[Value], rng: &AtomicU64) -> Result<Value, ValueError> {
    let (count, params) = sample_count(args, "rt", 2)?;
    let df = positive_param(params, 0, "degrees of freedom")?;
    let mut out = Vec::with_capacity(count);
    for _ in 0..count {
        let z = standard_normal(rng);
        let g = 2.0 * gamma_sample(rng, 0.5 * df)?;
        out.push(z / (g / df).sqrt());
    }
    super::real_vector_value(out)
}

fn builtin_rf(args: &[Value], rng: &AtomicU64) -> Result<Value, ValueError> {
    let (count, params) = sample_count(args, "rF", 3)?;
    let (d1, d2) = two_positive_params(params, "degrees of freedom")?;
    let mut out = Vec::with_capacity(count);
    for _ in 0..count {
        let g1 = 2.0 * gamma_sample(rng, 0.5 * d1)?;
        let g2 = 2.0 * gamma_sample(rng, 0.5 * d2)?;
        out.push((g1 / d1) / (g2 / d2));
    }
    super::real_vector_value(out)
}

fn builtin_rweibull(args: &[Value], rng: &AtomicU64) -> Result<Value, ValueError> {
    let (count, params) = sample_count(args, "rweibull", 2)?;
    let shape = positive_param(params, 0, "shape")?;
    let mut out = Vec::with_capacity(count);
    for _ in 0..count {
        let u = uniform(rng).max(1e-300);
        out.push((-u.ln()).powf(1.0 / shape));
    }
    super::real_vector_value(out)
}

fn builtin_rlnorm(args: &[Value], rng: &AtomicU64) -> Result<Value, ValueError> {
    let (count, params) = sample_count(args, "rlnorm", 3)?;
    let (mu, sigma) = normal_params(params)?;
    let mut out = Vec::with_capacity(count);
    for _ in 0..count {
        out.push((mu + sigma * standard_normal(rng)).exp());
    }
    super::real_vector_value(out)
}

fn builtin_rcauchy(args: &[Value], rng: &AtomicU64) -> Result<Value, ValueError> {
    let (count, params) = sample_count(args, "rcauchy", 3)?;
    let (location, scale) = location_scale_params(params)?;
    let mut out = Vec::with_capacity(count);
    for _ in 0..count {
        out.push(location + scale * (PI * (uniform(rng) - 0.5)).tan());
    }
    super::real_vector_value(out)
}

fn builtin_rlogis(args: &[Value], rng: &AtomicU64) -> Result<Value, ValueError> {
    let (count, params) = sample_count(args, "rlogis", 3)?;
    let (location, scale) = location_scale_params(params)?;
    let mut out = Vec::with_capacity(count);
    for _ in 0..count {
        let u = uniform(rng).clamp(1e-300, 1.0 - 1e-16);
        out.push(location + scale * (u / (1.0 - u)).ln());
    }
    super::real_vector_value(out)
}

fn builtin_rbinom(args: &[Value], rng: &AtomicU64) -> Result<Value, ValueError> {
    let (count, params) = sample_count(args, "rbinom", 3)?;
    let n = nonnegative_int_param(params, 0, "trials")? as i64;
    let prob = probability_param(params, 1)?;
    let mut out = Vec::with_capacity(count);
    for _ in 0..count {
        let u = uniform(rng);
        out.push(binomial_quantile(u, n, prob)?);
    }
    super::real_vector_value(out)
}

fn builtin_rpois(args: &[Value], rng: &AtomicU64) -> Result<Value, ValueError> {
    let (count, params) = sample_count(args, "rpois", 2)?;
    let lambda = positive_param(params, 0, "mean")?;
    let mut out = Vec::with_capacity(count);
    for _ in 0..count {
        let u = uniform(rng);
        out.push(poisson_quantile_internal(u, lambda)?);
    }
    super::real_vector_value(out)
}

fn builtin_rgeom(args: &[Value], rng: &AtomicU64) -> Result<Value, ValueError> {
    let (count, params) = sample_count(args, "rgeom", 2)?;
    let prob = probability_param(params, 0)?;
    if prob <= 0.0 {
        return Err(ValueError::InvalidArgument(
            "probability must be positive".into(),
        ));
    }
    let mut out = Vec::with_capacity(count);
    for _ in 0..count {
        let u = uniform(rng);
        out.push(geometric_quantile_internal(u, prob)?);
    }
    super::real_vector_value(out)
}

fn builtin_rhypergeom(args: &[Value], rng: &AtomicU64) -> Result<Value, ValueError> {
    let (count, params) = sample_count(args, "rhypergeom", 4)?;
    let (a, b, n) = hyper_params(params)?;
    let mut out = Vec::with_capacity(count);
    for _ in 0..count {
        let u = uniform(rng);
        out.push(hypergeometric_quantile(u, a, b, n)?);
    }
    super::real_vector_value(out)
}

fn builtin_rnbinom(args: &[Value], rng: &AtomicU64) -> Result<Value, ValueError> {
    let (count, params) = sample_count(args, "rnbinom", 3)?;
    let n = positive_int_param(params, 0, "size")?;
    let q = probability_param(params, 1)?;
    if q <= 0.0 {
        return Err(ValueError::InvalidArgument(
            "probability must be positive".into(),
        ));
    }
    let mut out = Vec::with_capacity(count);
    if q >= 1.0 {
        out.resize(count, 0.0);
    } else {
        let scale = (1.0 - q) / q;
        for _ in 0..count {
            let lambda = gamma_sample(rng, n as f64)? * scale;
            if lambda <= 0.0 {
                out.push(0.0);
                continue;
            }
            let u = uniform(rng);
            let k = poisson_quantile_internal(u, lambda)?;
            out.push(k);
        }
    }
    super::real_vector_value(out)
}

fn builtin_rnd(args: &[Value], rng: &AtomicU64) -> Result<Value, ValueError> {
    let x = match args {
        [x] => x,
        _ => return Err(wrong_arity("rnd", "1", args.len())),
    };
    let draw = |item: &Value| -> Result<Value, ValueError> {
        let value = real_scalar(item, "a real number")?;
        real_f64(require_finite(uniform(rng) * value)?)
    };
    match x {
        Value::Vector(items) => {
            let mut data = Vec::with_capacity(items.len());
            for item in items {
                data.push(draw(item)?);
            }
            Value::vector(data)
        }
        Value::Matrix(matrix) => {
            let mut data = Vec::with_capacity(matrix.data.len());
            for item in &matrix.data {
                data.push(draw(item)?);
            }
            Value::matrix(matrix.rows, matrix.cols, data)
        }
        Value::Range(range) => {
            let len = range.len();
            let mut data = Vec::with_capacity(len);
            for index in 0..len {
                let item = range.element(index)?;
                data.push(draw(&item)?);
            }
            Value::vector(data)
        }
        _ => draw(x),
    }
}

fn builtin_seed(args: &[Value], rng: &AtomicU64) -> Result<Value, ValueError> {
    let previous = rng.load(Ordering::Relaxed).clamp(1, RNG_MODULUS - 1);
    match args {
        [] => real_f64(previous as f64),
        [x] => {
            let seed = match x {
                Value::Number(Number::Real(value)) => *value,
                Value::Quantity(_) => return Err(ValueError::DimensionMismatch),
                other => {
                    return Err(ValueError::TypeMismatch {
                        expected: "an integer",
                        found: other.kind(),
                    });
                }
            };
            let rounded = seed.round();
            if seed <= 0.0
                || (seed - rounded).abs() > 1e-12 * seed.abs().max(1.0)
                || rounded > (RNG_MODULUS - 1) as f64
            {
                return Err(ValueError::InvalidArgument(
                    "seed must be an integer between 1 and 2147483647".into(),
                ));
            }
            rng.store(rounded as u64, Ordering::Relaxed);
            real_f64(previous as f64)
        }
        _ => Err(wrong_arity("Seed", "1", args.len())),
    }
}
