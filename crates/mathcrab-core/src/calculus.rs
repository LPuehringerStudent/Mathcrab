//! Unit-aware numerical calculus engine aligned with Mathcad Prime 12 (`EfiCalculus`).
//!
//! Provides:
//! - Adaptive Ridder/Richardson central finite-difference derivatives for orders `0..=5`
//!   with exact dimensional propagation (`dim(f) / dim(x)^n`), matching `Efi.Calculus::NthDerivative`.
//! - Definite numerical quadrature supporting:
//!   - Adaptive 21-point Gauss-Kronrod (`G10/K21`) with priority-queue subdivision and a
//!     deterministic subdivision budget ([`MAX_INTEGRAL_SUBDIVISIONS`]).
//!   - Romberg Richardson-extrapolated trapezoidal integration with automatic open-midpoint
//!     shifted fallback when an endpoint fails to evaluate, matching `EfiCalculus` `Romberg`
//!     and `ShiftedRomberg`.
//!   - Infinite-endpoint variable transformations (`(-∞, b]`, `[a, +∞)`, `(-∞, +∞)`)
//!     following QUADPACK `QAGI` (`IntegInfinite`), recognising both IEEE `±∞` and Mathcad's
//!     `±1e307` infinity threshold.
//! - One-sided and two-sided numeric Richardson limit estimation for finite and infinite
//!   targets, with explicit non-convergence diagnostics.

use std::cmp::Ordering;
use std::collections::BinaryHeap;

use mathcrab_units::Dimension;

use crate::ast::{IntegralAlgorithm, LimitDirection};
use crate::error::ValueError;
use crate::numeric::{Complex, Number};
use crate::value::Value;

/// Default Mathcad Prime 12 convergence tolerance (`TOL = 1e-3`).
pub const DEFAULT_TOL: f64 = 1e-3;

/// Magnitude threshold treated as infinity in Mathcad Prime 12 (`|x| >= 1e307`).
pub const INFINITE_BOUND_THRESHOLD: f64 = 1e307;

/// Maximum supported numerical derivative order (`0..=5`, matching Mathcad Prime 12).
pub const MAX_DERIVATIVE_ORDER: u32 = 5;

/// Deterministic cap on adaptive Gauss-Kronrod subintervals so singular or divergent
/// integrands never hang.
pub const MAX_INTEGRAL_SUBDIVISIONS: usize = 512;

/// Deterministic cap on Romberg refinement levels (`2^16` subintervals max).
pub const MAX_ROMBERG_DEPTH: usize = 16;

/// Deterministic cap on open-midpoint shifted Romberg refinement levels (`3^11` max).
const MAX_SHIFTED_ROMBERG_DEPTH: usize = 11;

/// Deterministic cap on summation and product iterations (matches [`crate::MAX_RANGE_LEN`]).
pub const MAX_SUM_PRODUCT_ITERATIONS: usize = crate::value::MAX_RANGE_LEN;

/// Maximum number of Richardson steps in numeric limit estimation.
pub const MAX_LIMIT_STEPS: usize = 28;

/// Scalar evaluation sample carrying a complex value and its physical dimension.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ScalarSample {
    /// Numeric value in SI base units.
    pub value: Complex,
    /// Physical dimension of the sample.
    pub dim: Dimension,
}

impl ScalarSample {
    /// Construct a dimensionless real sample.
    pub const fn real(re: f64) -> Self {
        Self {
            value: Complex::new(re, 0.0),
            dim: Dimension::DIMENSIONLESS,
        }
    }

    /// Extract a scalar sample (real, complex, or non-affine quantity) from a [`Value`].
    pub fn from_value(value: &Value) -> Result<Self, ValueError> {
        let to_complex = |num: Number| match num {
            Number::Real(r) => Complex::new(r, 0.0),
            Number::Complex(c) => c,
        };
        match value {
            Value::Number(num) => Ok(Self {
                value: to_complex(*num),
                dim: Dimension::DIMENSIONLESS,
            }),
            Value::Quantity(q) => {
                if q.is_point() {
                    return Err(ValueError::InvalidTemperatureOperation);
                }
                Ok(Self {
                    value: to_complex(q.value),
                    dim: q.dim,
                })
            }
            other => Err(ValueError::TypeMismatch {
                expected: "a scalar or quantity",
                found: other.kind(),
            }),
        }
    }

    /// Convert back to a [`Value`], checking finiteness and preserving dimension.
    pub fn into_value(self) -> Result<Value, ValueError> {
        let num = Number::complex(self.value.re, self.value.im)?;
        if self.dim.is_dimensionless() {
            Ok(Value::Number(num))
        } else {
            Value::quantity(num, self.dim, None)
        }
    }
}

/// Real scalar or quantity bound for integration or limit evaluation.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum RealBound {
    /// Finite real value with physical dimension.
    Finite {
        /// Numeric value in SI units.
        value: f64,
        /// Physical dimension.
        dim: Dimension,
    },
    /// Positive infinity (`+∞`).
    PosInfinity,
    /// Negative infinity (`-∞`).
    NegInfinity,
}

impl RealBound {
    /// Classify a real scalar/quantity value into a [`RealBound`].
    pub fn from_value(value: &Value) -> Result<Self, ValueError> {
        match value {
            Value::Number(Number::Real(x)) => Ok(Self::from_real(*x, Dimension::DIMENSIONLESS)),
            Value::Quantity(q) => {
                if q.is_point() {
                    return Err(ValueError::InvalidTemperatureOperation);
                }
                match q.value {
                    Number::Real(x) => Ok(Self::from_real(x, q.dim)),
                    Number::Complex(_) => Err(ValueError::TypeMismatch {
                        expected: "a real scalar or quantity",
                        found: value.kind(),
                    }),
                }
            }
            other => Err(ValueError::TypeMismatch {
                expected: "a real scalar or quantity",
                found: other.kind(),
            }),
        }
    }

    /// Classify a raw `f64` and dimension, treating `|x| >= 1e307` and `±∞` as infinite.
    pub fn from_real(x: f64, dim: Dimension) -> Self {
        if x == f64::INFINITY || (x.is_finite() && x >= INFINITE_BOUND_THRESHOLD) {
            Self::PosInfinity
        } else if x == f64::NEG_INFINITY || (x.is_finite() && x <= -INFINITE_BOUND_THRESHOLD) {
            Self::NegInfinity
        } else {
            Self::Finite { value: x, dim }
        }
    }

    /// True if this bound represents `+∞` or `-∞`.
    pub const fn is_infinite(self) -> bool {
        matches!(self, Self::PosInfinity | Self::NegInfinity)
    }

    /// Dimension of a finite bound, if any.
    pub const fn dim(self) -> Option<Dimension> {
        match self {
            Self::Finite { dim, .. } => Some(dim),
            Self::PosInfinity | Self::NegInfinity => None,
        }
    }
}

/// Validate a Mathcad `TOL` convergence tolerance (must be finite and in `(0, 1]`).
pub fn validate_tol(tol: f64) -> Result<f64, ValueError> {
    if !tol.is_finite() || tol <= 0.0 || tol > 1.0 {
        return Err(ValueError::InvalidArgument(
            "TOL must be a finite number in (0, 1]".into(),
        ));
    }
    Ok(tol)
}

/// Validate a derivative order expression value (must be a dimensionless integer in `0..=5`).
pub fn validate_derivative_order(value: &Value) -> Result<u32, ValueError> {
    let raw = match value {
        Value::Number(Number::Real(x)) => *x,
        other => {
            return Err(ValueError::TypeMismatch {
                expected: "an integer",
                found: other.kind(),
            });
        }
    };
    if !raw.is_finite() || raw.fract() != 0.0 {
        return Err(ValueError::InvalidArgument(
            "derivative order must be an integer between 0 and 5".into(),
        ));
    }
    if !(0.0..=(MAX_DERIVATIVE_ORDER as f64)).contains(&raw) {
        return Err(ValueError::InvalidArgument(format!(
            "derivative order must be between 0 and {MAX_DERIVATIVE_ORDER}"
        )));
    }
    Ok(raw as u32)
}

/// Complex helper arithmetic for numerical calculus kernels (keeps raw `f64` speed and
/// defers final finite validation to the end of each kernel).
#[inline]
fn c_add(a: Complex, b: Complex) -> Complex {
    Complex::new(a.re + b.re, a.im + b.im)
}

#[inline]
fn c_sub(a: Complex, b: Complex) -> Complex {
    Complex::new(a.re - b.re, a.im - b.im)
}

#[inline]
fn c_scale(a: Complex, s: f64) -> Complex {
    Complex::new(a.re * s, a.im * s)
}

#[inline]
fn c_abs(a: Complex) -> f64 {
    a.re.hypot(a.im)
}

#[inline]
fn c_is_finite(a: Complex) -> bool {
    a.re.is_finite() && a.im.is_finite()
}

/// Evaluate a scalar function at `x` with physical dimension `x_dim`.
fn eval_scalar_at<F>(f: &mut F, x: Complex, x_dim: Dimension) -> Result<ScalarSample, ValueError>
where
    F: FnMut(Value) -> Result<Value, ValueError>,
{
    let arg = ScalarSample {
        value: x,
        dim: x_dim,
    }
    .into_value()?;
    let val = f(arg)?;
    ScalarSample::from_value(&val)
}

/// Evaluate the `order`-th central finite-difference stencil (`order` in `1..=5`) at `x`
/// with step `h` along the real axis.
fn central_diff_stencil<F>(
    f: &mut F,
    x: Complex,
    x_dim: Dimension,
    f0: Complex,
    order: u32,
    h: f64,
    expected_dim: Dimension,
) -> Result<Complex, ValueError>
where
    F: FnMut(Value) -> Result<Value, ValueError>,
{
    let mut sample = |offset: f64| -> Result<Complex, ValueError> {
        let pt = Complex::new(x.re + offset, x.im);
        let s = eval_scalar_at(f, pt, x_dim)?;
        if s.dim != expected_dim {
            return Err(ValueError::DimensionMismatch);
        }
        Ok(s.value)
    };

    let raw = match order {
        1 => {
            let fp = sample(h)?;
            let fm = sample(-h)?;
            c_scale(c_sub(fp, fm), 1.0 / (2.0 * h))
        }
        2 => {
            let fp = sample(h)?;
            let fm = sample(-h)?;
            let num = c_sub(c_add(fp, fm), c_scale(f0, 2.0));
            c_scale(num, 1.0 / (h * h))
        }
        3 => {
            let fp2 = sample(2.0 * h)?;
            let fp1 = sample(h)?;
            let fm1 = sample(-h)?;
            let fm2 = sample(-2.0 * h)?;
            // (f(x+2h) - 2 f(x+h) + 2 f(x-h) - f(x-2h)) / (2 h^3)
            let num = c_sub(c_add(c_sub(fp2, c_scale(fp1, 2.0)), c_scale(fm1, 2.0)), fm2);
            c_scale(num, 1.0 / (2.0 * h * h * h))
        }
        4 => {
            let fp2 = sample(2.0 * h)?;
            let fp1 = sample(h)?;
            let fm1 = sample(-h)?;
            let fm2 = sample(-2.0 * h)?;
            // (f(x+2h) - 4 f(x+h) + 6 f(x) - 4 f(x-h) + f(x-2h)) / h^4
            let num = c_add(
                c_sub(
                    c_add(c_sub(fp2, c_scale(fp1, 4.0)), c_scale(f0, 6.0)),
                    c_scale(fm1, 4.0),
                ),
                fm2,
            );
            c_scale(num, 1.0 / (h * h * h * h))
        }
        5 => {
            let fp3 = sample(3.0 * h)?;
            let fp2 = sample(2.0 * h)?;
            let fp1 = sample(h)?;
            let fm1 = sample(-h)?;
            let fm2 = sample(-2.0 * h)?;
            let fm3 = sample(-3.0 * h)?;
            // (f(x+3h) - 4 f(x+2h) + 5 f(x+h) - 5 f(x-h) + 4 f(x-2h) - f(x-3h)) / (2 h^5)
            let num = c_sub(
                c_add(
                    c_sub(
                        c_add(c_sub(fp3, c_scale(fp2, 4.0)), c_scale(fp1, 5.0)),
                        c_scale(fm1, 5.0),
                    ),
                    c_scale(fm2, 4.0),
                ),
                fm3,
            );
            c_scale(num, 1.0 / (2.0 * h.powi(5)))
        }
        _ => {
            return Err(ValueError::InvalidArgument(format!(
                "derivative order must be between 0 and {MAX_DERIVATIVE_ORDER}"
            )));
        }
    };
    if !c_is_finite(raw) {
        return Err(ValueError::NonFiniteResult);
    }
    Ok(raw)
}

/// Run Ridder's Richardson-extrapolation tableau starting from step `h_start`.
///
/// Returns `(estimate, error_estimate)` if at least one finite stencil succeeds.
fn ridder_derivative<F>(
    f: &mut F,
    x: Complex,
    x_dim: Dimension,
    f0: Complex,
    order: u32,
    h_start: f64,
    expected_dim: Dimension,
) -> Option<(Complex, f64)>
where
    F: FnMut(Value) -> Result<Value, ValueError>,
{
    const NTAB: usize = 10;
    const CON: f64 = 1.4;
    const CON2: f64 = CON * CON;
    const SAFE: f64 = 2.0;

    if !h_start.is_finite() || h_start <= 0.0 {
        return None;
    }

    let mut table = [[Complex::new(0.0, 0.0); NTAB]; NTAB];
    let mut hh = h_start;
    let first = central_diff_stencil(f, x, x_dim, f0, order, hh, expected_dim).ok()?;
    table[0][0] = first;

    let mut best = first;
    let mut best_err = f64::INFINITY;

    for i in 1..NTAB {
        hh /= CON;
        // Stop before `x + hh` underflows floating-point precision relative to `x`.
        let scale = c_abs(x).max(1.0);
        if hh <= scale * 1e-13 {
            break;
        }
        let Ok(raw) = central_diff_stencil(f, x, x_dim, f0, order, hh, expected_dim) else {
            break;
        };
        table[0][i] = raw;

        let mut fac = CON2;
        for j in 1..=i {
            let num = c_sub(c_scale(table[j - 1][i], fac), table[j - 1][i - 1]);
            table[j][i] = c_scale(num, 1.0 / (fac - 1.0));
            fac *= CON2;

            let err1 = c_abs(c_sub(table[j][i], table[j - 1][i]));
            let err2 = c_abs(c_sub(table[j][i], table[j - 1][i - 1]));
            let errt = err1.max(err2);
            if errt.is_finite() && errt <= best_err {
                best_err = errt;
                best = table[j][i];
            }
        }

        // If higher-order cancellation begins losing digits to roundoff, stop refining.
        if best_err.is_finite() && c_abs(c_sub(table[i][i], table[i - 1][i - 1])) >= SAFE * best_err
        {
            break;
        }
        // Already at machine-level precision.
        if best_err <= 1e-13 * c_abs(best).max(1.0) {
            break;
        }
    }

    if !c_is_finite(best) {
        return None;
    }
    Some((best, best_err))
}

/// Compute the numerical `order`-th derivative (`order` in `0..=5`) of a scalar
/// function `f` at point `at`, propagating physical dimensions (`dim(f) / dim(x)^order`).
///
/// Mirrors Mathcad Prime 12 `Efi.Calculus::NthDerivative` / `nderiv`:
/// - `order == 0` returns `f(at)` directly.
/// - `order` in `1..=5` runs Ridder's Richardson-extrapolated central finite differences
///   across multiple initial step scales and picks the lowest-error estimate.
pub fn numeric_derivative<F>(at: &Value, order: u32, mut f: F) -> Result<Value, ValueError>
where
    F: FnMut(Value) -> Result<Value, ValueError>,
{
    if order > MAX_DERIVATIVE_ORDER {
        return Err(ValueError::InvalidArgument(format!(
            "derivative order must be between 0 and {MAX_DERIVATIVE_ORDER}"
        )));
    }

    let x0 = ScalarSample::from_value(at)?;
    let f0 = eval_scalar_at(&mut f, x0.value, x0.dim)?;

    if order == 0 {
        return f0.into_value();
    }

    let denom_dim = x0
        .dim
        .checked_powi(order as i8)
        .ok_or(ValueError::DimensionOverflow)?;
    let out_dim = f0
        .dim
        .checked_div(denom_dim)
        .ok_or(ValueError::DimensionOverflow)?;

    let scale = c_abs(x0.value).max(1.0);
    // Order-dependent initial step choices balance truncation error against floating-point
    // cancellation (higher-order stencils need larger initial `h` so `h^n` stays well-conditioned).
    let base_h = match order {
        1 => scale * 1e-2,
        2 => scale * 2e-2,
        3 => scale * 5e-2,
        4 => scale * 1e-1,
        5 => scale * 1.5e-1,
        _ => unreachable!(),
    };

    let candidates = [
        base_h,
        base_h * 1e-2,
        base_h * 10.0,
        base_h * 1e-4,
        base_h * 1e-6,
    ];

    let mut overall_best: Option<(Complex, f64)> = None;
    for h_init in candidates {
        if let Some((est, err)) =
            ridder_derivative(&mut f, x0.value, x0.dim, f0.value, order, h_init, f0.dim)
        {
            match overall_best {
                None => overall_best = Some((est, err)),
                Some((_, prev_err)) if err < prev_err => overall_best = Some((est, err)),
                _ => {}
            }
            if err <= 1e-11 * c_abs(est).max(1.0) {
                break;
            }
        }
    }

    let Some((result, err)) = overall_best else {
        return Err(ValueError::InvalidArgument(
            "numerical derivative did not converge".into(),
        ));
    };

    // Guard against wildly divergent finite-difference tables (e.g. jump discontinuity or pole).
    let tol_guard = match order {
        1 | 2 => 1e-3,
        3 => 1e-2,
        4 | 5 => 1e-1,
        _ => 1e-2,
    };
    if err.is_finite() && err > tol_guard * c_abs(result).max(1.0) && err > 1e-4 {
        return Err(ValueError::InvalidArgument(
            "numerical derivative did not converge".into(),
        ));
    }

    // Canonicalize tiny roundoff noise on pure zero derivatives (e.g., d/dx(const) = 0).
    let clean = Complex::new(
        if result.re.abs() <= 1e-15 && err <= 1e-12 {
            0.0
        } else {
            result.re
        },
        if result.im.abs() <= 1e-15 && err <= 1e-12 {
            0.0
        } else {
            result.im
        },
    );

    ScalarSample {
        value: clean,
        dim: out_dim,
    }
    .into_value()
}

// ---------------------------------------------------------------------------
// Definite Numerical Integration (Gauss-Kronrod G10/K21, Romberg, QAGI)
// ---------------------------------------------------------------------------

/// Abscissae of the 21-point Gauss-Kronrod rule on `[-1, 1]` (QUADPACK `dqk21`,
/// symmetric half `[0, 1]` plus center `0.0`).
const XGK21: [f64; 11] = [
    0.995_657_163_025_808_1,
    0.973_906_528_517_171_7,
    0.930_157_491_355_708_2,
    0.865_063_366_688_984_5,
    0.780_817_726_586_416_9,
    0.679_409_568_299_024_4,
    0.562_757_134_668_604_7,
    0.433_395_394_129_247_2,
    0.294_392_862_701_460_2,
    0.148_874_338_981_631_2,
    0.0,
];

/// Weights for the 21-point Kronrod rule corresponding to [`XGK21`].
const WGK21: [f64; 11] = [
    0.011_694_638_867_371_874,
    0.032_558_162_307_964_726,
    0.054_755_896_574_351_995,
    0.075_039_674_810_919_96,
    0.093_125_454_583_697_6,
    0.109_387_158_802_297_64,
    0.123_491_976_262_065_84,
    0.134_709_217_311_473_34,
    0.142_775_938_577_058_1,
    0.147_739_104_901_338_49,
    0.149_445_554_002_916_9,
];

/// Weights for the embedded 10-point Gauss rule at odd indices `1, 3, 5, 7, 9` of [`XGK21`].
const WG10: [f64; 5] = [
    0.066_671_344_308_688_14,
    0.149_451_349_150_580_6,
    0.219_086_362_515_982_04,
    0.269_266_719_309_996_35,
    0.295_524_224_714_752_87,
];

/// Result of a single `G10/K21` panel evaluation on `[a, b]`.
#[derive(Debug, Clone, Copy)]
struct PanelEstimate {
    a: f64,
    b: f64,
    result: Complex,
    error: f64,
    resabs: f64,
}

impl PartialEq for PanelEstimate {
    fn eq(&self, other: &Self) -> bool {
        self.error.to_bits() == other.error.to_bits()
    }
}

impl Eq for PanelEstimate {}

impl PartialOrd for PanelEstimate {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for PanelEstimate {
    fn cmp(&self, other: &Self) -> Ordering {
        self.error.total_cmp(&other.error)
    }
}

/// Evaluate one 21-point Gauss-Kronrod panel on `[a, b]`.
fn gk21_panel<F>(f: &mut F, a: f64, b: f64) -> Result<PanelEstimate, ValueError>
where
    F: FnMut(f64) -> Result<Complex, ValueError>,
{
    let center = 0.5 * (a + b);
    let half_len = 0.5 * (b - a);
    let dhlgth = half_len.abs();

    let fc = f(center)?;
    let mut resg = Complex::new(0.0, 0.0);
    let mut resk = c_scale(fc, WGK21[10]);
    let mut resabs = c_abs(resk);

    let mut fv1 = [Complex::new(0.0, 0.0); 10];
    let mut fv2 = [Complex::new(0.0, 0.0); 10];

    for (j, &w) in WG10.iter().enumerate() {
        let jtw = 2 * j + 1;
        let absc = half_len * XGK21[jtw];
        let fval1 = f(center - absc)?;
        let fval2 = f(center + absc)?;
        fv1[jtw] = fval1;
        fv2[jtw] = fval2;
        let fsum = c_add(fval1, fval2);
        resg = c_add(resg, c_scale(fsum, w));
        resk = c_add(resk, c_scale(fsum, WGK21[jtw]));
        resabs += WGK21[jtw] * (c_abs(fval1) + c_abs(fval2));
    }

    for j in 0..5 {
        let jtwm1 = 2 * j;
        let absc = half_len * XGK21[jtwm1];
        let fval1 = f(center - absc)?;
        let fval2 = f(center + absc)?;
        fv1[jtwm1] = fval1;
        fv2[jtwm1] = fval2;
        let fsum = c_add(fval1, fval2);
        resk = c_add(resk, c_scale(fsum, WGK21[jtwm1]));
        resabs += WGK21[jtwm1] * (c_abs(fval1) + c_abs(fval2));
    }

    let reskh = c_scale(resk, 0.5);
    let mut resasc = WGK21[10] * c_abs(c_sub(fc, reskh));
    for j in 0..10 {
        resasc += WGK21[j] * (c_abs(c_sub(fv1[j], reskh)) + c_abs(c_sub(fv2[j], reskh)));
    }

    let result = c_scale(resk, half_len);
    resabs *= dhlgth;
    resasc *= dhlgth;

    let mut abserr = c_abs(c_scale(c_sub(resk, resg), half_len));
    if resasc != 0.0 && abserr != 0.0 {
        let ratio = (200.0 * abserr / resasc).powf(1.5);
        abserr = resasc * ratio.min(1.0);
    }
    if resabs > f64::MIN_POSITIVE / (50.0 * f64::EPSILON) {
        let min_err = 50.0 * f64::EPSILON * resabs;
        if min_err > abserr {
            abserr = min_err;
        }
    }

    if !c_is_finite(result) || !abserr.is_finite() {
        return Err(ValueError::NonFiniteResult);
    }

    Ok(PanelEstimate {
        a,
        b,
        result,
        error: abserr,
        resabs,
    })
}

/// Adaptive Gauss-Kronrod `G10/K21` quadrature on a finite interval `[a, b]` with `a < b`.
fn adaptive_gk21<F>(
    f: &mut F,
    a: f64,
    b: f64,
    epsabs: f64,
    epsrel: f64,
    max_subdivisions: usize,
) -> Result<Complex, ValueError>
where
    F: FnMut(f64) -> Result<Complex, ValueError>,
{
    let initial = gk21_panel(f, a, b)?;
    let mut total_result = initial.result;
    let mut total_error = initial.error;
    let mut total_abs = initial.resabs;

    let target = epsabs.max(epsrel * c_abs(total_result));
    if total_error <= target {
        return Ok(total_result);
    }

    let mut heap = BinaryHeap::with_capacity(max_subdivisions.min(64) + 1);
    heap.push(initial);

    let mut subdivisions = 1usize;
    while subdivisions < max_subdivisions {
        let Some(worst) = heap.pop() else {
            break;
        };
        let mid = 0.5 * (worst.a + worst.b);
        // Stop splitting if the interval has shrunk to floating-point resolution.
        if mid == worst.a || mid == worst.b {
            heap.push(worst);
            break;
        }

        let left = gk21_panel(f, worst.a, mid)?;
        let right = gk21_panel(f, mid, worst.b)?;

        total_result = c_add(
            c_sub(total_result, worst.result),
            c_add(left.result, right.result),
        );
        total_error = (total_error - worst.error + left.error + right.error).max(0.0);
        total_abs = (total_abs - worst.resabs + left.resabs + right.resabs).max(0.0);

        heap.push(left);
        heap.push(right);
        subdivisions += 1;

        let target = epsabs.max(epsrel * c_abs(total_result));
        if total_error <= target {
            return Ok(total_result);
        }
    }

    // Re-sum panels cleanly to minimise floating-point drift on long adaptive runs.
    let mut sum = Complex::new(0.0, 0.0);
    let mut err_sum = 0.0;
    for panel in &heap {
        sum = c_add(sum, panel.result);
        err_sum += panel.error;
    }

    let loose_guard = (epsabs * 1e3)
        .max(epsrel * 1e3 * c_abs(sum))
        .max(1e-4 * c_abs(sum).max(1.0));
    if !c_is_finite(sum) || err_sum > loose_guard {
        return Err(ValueError::InvalidArgument(
            "definite integral did not converge within subdivision limit".into(),
        ));
    }

    Ok(sum)
}

/// Romberg Richardson-extrapolated trapezoidal integration on `[a, b]` with automatic
/// open-midpoint shifted fallback when either endpoint fails to evaluate.
fn romberg_integrate<F>(
    f: &mut F,
    a: f64,
    b: f64,
    epsabs: f64,
    epsrel: f64,
) -> Result<Complex, ValueError>
where
    F: FnMut(f64) -> Result<Complex, ValueError>,
{
    let fa = match f(a) {
        Ok(val) => val,
        Err(_) => return shifted_romberg_integrate(f, a, b, epsabs, epsrel),
    };
    let fb = match f(b) {
        Ok(val) => val,
        Err(_) => return shifted_romberg_integrate(f, a, b, epsabs, epsrel),
    };

    let width = b - a;
    let mut prev = vec![c_scale(c_add(fa, fb), 0.5 * width)];
    let mut n = 1usize;

    for k in 1..=MAX_ROMBERG_DEPTH {
        let step = width / (n as f64);
        let mut mid_sum = Complex::new(0.0, 0.0);
        for i in 0..n {
            let x = a + (i as f64 + 0.5) * step;
            let val = match f(x) {
                Ok(v) => v,
                Err(_) => return shifted_romberg_integrate(f, a, b, epsabs, epsrel),
            };
            mid_sum = c_add(mid_sum, val);
        }

        let mut curr = Vec::with_capacity(k + 1);
        let trap = c_add(c_scale(prev[0], 0.5), c_scale(mid_sum, 0.5 * step));
        curr.push(trap);

        let mut pow4 = 4.0;
        for j in 1..=k {
            let extrap = c_scale(
                c_sub(c_scale(curr[j - 1], pow4), prev[j - 1]),
                1.0 / (pow4 - 1.0),
            );
            curr.push(extrap);
            pow4 *= 4.0;
        }

        let est = curr[k];
        if !c_is_finite(est) {
            return Err(ValueError::NonFiniteResult);
        }
        if k >= 3 {
            let diff = c_abs(c_sub(est, prev[k - 1]));
            let target = epsabs.max(epsrel * c_abs(est));
            if diff <= target {
                return Ok(est);
            }
        }
        prev = curr;
        n *= 2;
    }

    let est = prev[prev.len() - 1];
    let prev_diag = prev[prev.len() - 2];
    let diff = c_abs(c_sub(est, prev_diag));
    if !c_is_finite(est) || diff > 1e-3 * c_abs(est).max(1.0) {
        return Err(ValueError::InvalidArgument(
            "Romberg integral did not converge within iteration limit".into(),
        ));
    }
    Ok(est)
}

/// Open-midpoint Romberg quadrature (`ShiftedRomberg` in Mathcad Prime 12) that never
/// evaluates endpoints `a` or `b`, tripling panels at each level with `9^j` extrapolation.
fn shifted_romberg_integrate<F>(
    f: &mut F,
    a: f64,
    b: f64,
    epsabs: f64,
    epsrel: f64,
) -> Result<Complex, ValueError>
where
    F: FnMut(f64) -> Result<Complex, ValueError>,
{
    let width = b - a;
    let first = c_scale(f(0.5 * (a + b))?, width);
    let mut prev = vec![first];
    let mut panels = 1usize;

    for k in 1..=MAX_SHIFTED_ROMBERG_DEPTH {
        let step = width / ((3 * panels) as f64);
        let mut add_sum = Complex::new(0.0, 0.0);
        for i in 0..panels {
            let base = a + (i as f64) * (3.0 * step);
            let x1 = base + 0.5 * step;
            let x2 = base + 2.5 * step;
            add_sum = c_add(add_sum, c_add(f(x1)?, f(x2)?));
        }

        let mut curr = Vec::with_capacity(k + 1);
        let mid = c_add(c_scale(prev[0], 1.0 / 3.0), c_scale(add_sum, step));
        curr.push(mid);

        let mut pow9 = 9.0;
        for j in 1..=k {
            let extrap = c_scale(
                c_sub(c_scale(curr[j - 1], pow9), prev[j - 1]),
                1.0 / (pow9 - 1.0),
            );
            curr.push(extrap);
            pow9 *= 9.0;
        }

        let est = curr[k];
        if !c_is_finite(est) {
            return Err(ValueError::NonFiniteResult);
        }
        if k >= 3 {
            let diff = c_abs(c_sub(est, prev[k - 1]));
            let target = epsabs.max(epsrel * c_abs(est));
            if diff <= target {
                return Ok(est);
            }
        }
        prev = curr;
        panels *= 3;
    }

    let est = prev[prev.len() - 1];
    let prev_diag = prev[prev.len() - 2];
    let diff = c_abs(c_sub(est, prev_diag));
    if !c_is_finite(est) || diff > 1e-3 * c_abs(est).max(1.0) {
        return Err(ValueError::InvalidArgument(
            "open Romberg integral did not converge within iteration limit".into(),
        ));
    }
    Ok(est)
}

/// Definite numerical integral `∫_{lower}^{upper} f(x) dx` with unit propagation
/// (`dim(f) * dim(x)`), respecting `tol` and `algorithm`.
pub fn numeric_integral<F>(
    lower: RealBound,
    upper: RealBound,
    tol: f64,
    algorithm: IntegralAlgorithm,
    mut f: F,
) -> Result<Value, ValueError>
where
    F: FnMut(Value) -> Result<Value, ValueError>,
{
    let tol = validate_tol(tol)?;

    // Determine variable dimension from finite bounds and validate compatibility.
    let var_dim = match (lower, upper) {
        (RealBound::Finite { dim: d1, .. }, RealBound::Finite { dim: d2, .. }) => {
            if d1 != d2 {
                return Err(ValueError::DimensionMismatch);
            }
            d1
        }
        (RealBound::Finite { dim, .. }, _) | (_, RealBound::Finite { dim, .. }) => dim,
        (RealBound::PosInfinity, RealBound::PosInfinity)
        | (RealBound::NegInfinity, RealBound::NegInfinity) => {
            return Err(ValueError::InvalidArgument(
                "invalid infinite integration bounds".into(),
            ));
        }
        _ => Dimension::DIMENSIONLESS,
    };

    // Determine effective tolerances: strictly monotone in `tol` while achieving
    // high engineering accuracy (< 1e-9 relative error) at Mathcad's default `TOL = 1e-3`.
    let epsrel = (tol * 1e-6).clamp(1e-12, tol);
    let epsabs = (tol * 1e-7).clamp(1e-13, 1e-9);

    // Handle equal finite bounds (`∫_a^a f(x) dx = 0` with preserved dimension).
    if let (RealBound::Finite { value: a, .. }, RealBound::Finite { value: b, .. }) = (lower, upper)
        && a == b
    {
        let probe_dim = match eval_scalar_at(&mut f, Complex::new(a, 0.0), var_dim) {
            Ok(s) => s.dim,
            Err(_) => {
                let offset = a.abs().max(1.0) * 1e-6;
                eval_scalar_at(&mut f, Complex::new(a + offset, 0.0), var_dim)
                    .map(|s| s.dim)
                    .unwrap_or(Dimension::DIMENSIONLESS)
            }
        };
        let out_dim = probe_dim
            .checked_mul(var_dim)
            .ok_or(ValueError::DimensionOverflow)?;
        return ScalarSample {
            value: Complex::new(0.0, 0.0),
            dim: out_dim,
        }
        .into_value();
    }

    // Track output dimension lazily on first valid evaluation and verify consistency.
    let mut integrand_dim: Option<Dimension> = None;
    let mut eval_complex = |x: f64| -> Result<Complex, ValueError> {
        let sample = eval_scalar_at(&mut f, Complex::new(x, 0.0), var_dim)?;
        if let Some(expected) = integrand_dim {
            if sample.dim != expected {
                return Err(ValueError::DimensionMismatch);
            }
        } else {
            integrand_dim = Some(sample.dim);
        }
        Ok(sample.value)
    };

    let has_infinite = lower.is_infinite() || upper.is_infinite();
    let raw_result = if has_infinite || algorithm == IntegralAlgorithm::Infinite {
        integrate_infinite_or_finite(lower, upper, epsabs, epsrel, &mut eval_complex)?
    } else {
        let (RealBound::Finite { value: a, .. }, RealBound::Finite { value: b, .. }) =
            (lower, upper)
        else {
            unreachable!()
        };
        let (lo, hi, sign) = if a <= b { (a, b, 1.0) } else { (b, a, -1.0) };
        let val = match algorithm {
            IntegralAlgorithm::Romberg => {
                romberg_integrate(&mut eval_complex, lo, hi, epsabs, epsrel)?
            }
            IntegralAlgorithm::Auto | IntegralAlgorithm::Adaptive => adaptive_gk21(
                &mut eval_complex,
                lo,
                hi,
                epsabs,
                epsrel,
                MAX_INTEGRAL_SUBDIVISIONS,
            )?,
            IntegralAlgorithm::Infinite => unreachable!(),
        };
        c_scale(val, sign)
    };

    let f_dim = integrand_dim.unwrap_or(Dimension::DIMENSIONLESS);
    let out_dim = f_dim
        .checked_mul(var_dim)
        .ok_or(ValueError::DimensionOverflow)?;

    ScalarSample {
        value: raw_result,
        dim: out_dim,
    }
    .into_value()
}

/// Evaluate definite integrals with one or both infinite endpoints via QUADPACK `QAGI`
/// variable transformations onto `(0, 1]`, or fall back to adaptive `G10/K21` if finite.
fn integrate_infinite_or_finite<F>(
    lower: RealBound,
    upper: RealBound,
    epsabs: f64,
    epsrel: f64,
    f: &mut F,
) -> Result<Complex, ValueError>
where
    F: FnMut(f64) -> Result<Complex, ValueError>,
{
    match (lower, upper) {
        (RealBound::Finite { value: a, .. }, RealBound::Finite { value: b, .. }) => {
            let (lo, hi, sign) = if a <= b { (a, b, 1.0) } else { (b, a, -1.0) };
            let val = adaptive_gk21(f, lo, hi, epsabs, epsrel, MAX_INTEGRAL_SUBDIVISIONS)?;
            Ok(c_scale(val, sign))
        }
        (RealBound::Finite { value: a, .. }, RealBound::PosInfinity) => {
            let mut g = |t: f64| -> Result<Complex, ValueError> {
                let x = a + (1.0 - t) / t;
                let y = f(x)?;
                if y.is_zero() {
                    return Ok(Complex::new(0.0, 0.0));
                }
                let scaled = c_scale(y, 1.0 / (t * t));
                if !c_is_finite(scaled) {
                    return Err(ValueError::NonFiniteResult);
                }
                Ok(scaled)
            };
            adaptive_gk21(&mut g, 0.0, 1.0, epsabs, epsrel, MAX_INTEGRAL_SUBDIVISIONS)
        }
        (RealBound::PosInfinity, RealBound::Finite { value: b, .. }) => {
            let val = integrate_infinite_or_finite(
                RealBound::Finite {
                    value: b,
                    dim: Dimension::DIMENSIONLESS,
                },
                RealBound::PosInfinity,
                epsabs,
                epsrel,
                f,
            )?;
            Ok(c_scale(val, -1.0))
        }
        (RealBound::NegInfinity, RealBound::Finite { value: b, .. }) => {
            let mut g = |t: f64| -> Result<Complex, ValueError> {
                let x = b - (1.0 - t) / t;
                let y = f(x)?;
                if y.is_zero() {
                    return Ok(Complex::new(0.0, 0.0));
                }
                let scaled = c_scale(y, 1.0 / (t * t));
                if !c_is_finite(scaled) {
                    return Err(ValueError::NonFiniteResult);
                }
                Ok(scaled)
            };
            adaptive_gk21(&mut g, 0.0, 1.0, epsabs, epsrel, MAX_INTEGRAL_SUBDIVISIONS)
        }
        (RealBound::Finite { value: a, .. }, RealBound::NegInfinity) => {
            let val = integrate_infinite_or_finite(
                RealBound::NegInfinity,
                RealBound::Finite {
                    value: a,
                    dim: Dimension::DIMENSIONLESS,
                },
                epsabs,
                epsrel,
                f,
            )?;
            Ok(c_scale(val, -1.0))
        }
        (RealBound::NegInfinity, RealBound::PosInfinity) => {
            let mut g = |t: f64| -> Result<Complex, ValueError> {
                let u = (1.0 - t) / t;
                let yp = f(u)?;
                let ym = f(-u)?;
                let sum = c_add(yp, ym);
                if sum.is_zero() {
                    return Ok(Complex::new(0.0, 0.0));
                }
                let scaled = c_scale(sum, 1.0 / (t * t));
                if !c_is_finite(scaled) {
                    return Err(ValueError::NonFiniteResult);
                }
                Ok(scaled)
            };
            adaptive_gk21(&mut g, 0.0, 1.0, epsabs, epsrel, MAX_INTEGRAL_SUBDIVISIONS)
        }
        (RealBound::PosInfinity, RealBound::NegInfinity) => {
            let val = integrate_infinite_or_finite(
                RealBound::NegInfinity,
                RealBound::PosInfinity,
                epsabs,
                epsrel,
                f,
            )?;
            Ok(c_scale(val, -1.0))
        }
        (RealBound::PosInfinity, RealBound::PosInfinity)
        | (RealBound::NegInfinity, RealBound::NegInfinity) => Err(ValueError::InvalidArgument(
            "invalid infinite integration bounds".into(),
        )),
    }
}

// ---------------------------------------------------------------------------
// Numeric Limit Estimation (One-Sided & Two-Sided Richardson Extrapolation)
// ---------------------------------------------------------------------------

/// Estimate a one-sided numeric limit approaching `target` along `sign` (`+1` for right,
/// `-1` for left) for finite `target`, or approaching `±∞` when `target` is infinite.
fn one_sided_limit<F>(
    target: RealBound,
    sign: f64,
    tol: f64,
    f: &mut F,
) -> Result<ScalarSample, ValueError>
where
    F: FnMut(Value) -> Result<Value, ValueError>,
{
    let target_tol = (tol * 1e-4).clamp(1e-10, 1e-5);
    let mut table: Vec<Vec<Complex>> = Vec::new();
    let mut out_dim: Option<Dimension> = None;
    let mut best: Option<(Complex, f64)> = None;

    match target {
        RealBound::Finite { value: a, dim } => {
            let scale = a.abs().max(1.0);
            let mut h = scale * 0.25;
            for _ in 0..MAX_LIMIT_STEPS {
                if h <= scale * 1e-13 {
                    break;
                }
                let x = a + sign * h;
                if x == a {
                    break;
                }
                if let Ok(sample) = eval_scalar_at(f, Complex::new(x, 0.0), dim) {
                    if let Some(expected) = out_dim {
                        if sample.dim != expected {
                            return Err(ValueError::DimensionMismatch);
                        }
                    } else {
                        out_dim = Some(sample.dim);
                    }
                    push_richardson_row(&mut table, sample.value, 2.0, &mut best);
                    if let Some((est, err)) = best
                        && table.len() >= 4
                        && err <= target_tol * c_abs(est).max(1.0)
                    {
                        return Ok(ScalarSample {
                            value: est,
                            dim: out_dim.unwrap_or(Dimension::DIMENSIONLESS),
                        });
                    }
                }
                h *= 0.5;
            }
        }
        RealBound::PosInfinity | RealBound::NegInfinity => {
            let dir: f64 = if matches!(target, RealBound::PosInfinity) {
                1.0
            } else {
                -1.0
            };
            let mut x_mag: f64 = 4.0;
            for _ in 0..MAX_LIMIT_STEPS {
                let x = dir * x_mag;
                if !x.is_finite() {
                    break;
                }
                if let Ok(sample) =
                    eval_scalar_at(f, Complex::new(x, 0.0), Dimension::DIMENSIONLESS)
                {
                    if let Some(expected) = out_dim {
                        if sample.dim != expected {
                            return Err(ValueError::DimensionMismatch);
                        }
                    } else {
                        out_dim = Some(sample.dim);
                    }
                    push_richardson_row(&mut table, sample.value, 2.0, &mut best);
                    if let Some((est, err)) = best
                        && table.len() >= 4
                        && err <= target_tol * c_abs(est).max(1.0)
                    {
                        return Ok(ScalarSample {
                            value: est,
                            dim: out_dim.unwrap_or(Dimension::DIMENSIONLESS),
                        });
                    }
                }
                x_mag *= 2.0;
            }
        }
    }

    let Some((est, err)) = best else {
        return Err(ValueError::InvalidArgument(
            "numeric limit did not converge".into(),
        ));
    };
    let accept_tol = (tol * 1e-1).clamp(1e-6, 1e-2);
    if !c_is_finite(est) || err > accept_tol * c_abs(est).max(1.0) {
        return Err(ValueError::InvalidArgument(
            "numeric limit did not converge".into(),
        ));
    }
    Ok(ScalarSample {
        value: est,
        dim: out_dim.unwrap_or(Dimension::DIMENSIONLESS),
    })
}

/// Append one sample row to a Neville/Richardson extrapolation table with step ratio `ratio`.
fn push_richardson_row(
    table: &mut Vec<Vec<Complex>>,
    sample: Complex,
    ratio: f64,
    best: &mut Option<(Complex, f64)>,
) {
    let k = table.len();
    let max_order = k.min(8);
    let mut row = Vec::with_capacity(max_order + 1);
    row.push(sample);

    let mut factor = ratio;
    for j in 1..=max_order {
        let prev_row = &table[k - 1];
        if j > prev_row.len() {
            break;
        }
        let next = c_scale(
            c_sub(c_scale(row[j - 1], factor), prev_row[j - 1]),
            1.0 / (factor - 1.0),
        );
        if !c_is_finite(next) {
            break;
        }
        row.push(next);
        factor *= ratio;
    }

    if k > 0 {
        let prev_row = &table[k - 1];
        // Check both raw tail convergence and extrapolated diagonal convergence.
        for j in 0..row.len() {
            let mut err = f64::INFINITY;
            if j < prev_row.len() {
                err = err.min(c_abs(c_sub(row[j], prev_row[j])));
            }
            if j > 0 {
                err = err.min(c_abs(c_sub(row[j], row[j - 1])));
            }
            if err.is_finite() {
                match best {
                    None => *best = Some((row[j], err)),
                    Some((_, best_err)) if err < *best_err => *best = Some((row[j], err)),
                    _ => {}
                }
            }
        }
    }

    table.push(row);
}

/// Estimate the numeric limit `lim_{x → target} f(x)` for two-sided, left, or right
/// approaches using Richardson extrapolation, returning an explicit diagnostic when
/// the limit diverges or left/right limits disagree.
pub fn numeric_limit<F>(
    target: RealBound,
    direction: LimitDirection,
    tol: f64,
    mut f: F,
) -> Result<Value, ValueError>
where
    F: FnMut(Value) -> Result<Value, ValueError>,
{
    let tol = validate_tol(tol)?;

    let sample = match (target, direction) {
        (RealBound::PosInfinity | RealBound::NegInfinity, _) => {
            one_sided_limit(target, 1.0, tol, &mut f)?
        }
        (finite, LimitDirection::Right) => one_sided_limit(finite, 1.0, tol, &mut f)?,
        (finite, LimitDirection::Left) => one_sided_limit(finite, -1.0, tol, &mut f)?,
        (finite, LimitDirection::TwoSided) => {
            let right = one_sided_limit(finite, 1.0, tol, &mut f)?;
            let left = one_sided_limit(finite, -1.0, tol, &mut f)?;
            if right.dim != left.dim {
                return Err(ValueError::DimensionMismatch);
            }
            let diff = c_abs(c_sub(right.value, left.value));
            let scale = c_abs(right.value).max(c_abs(left.value)).max(1.0);
            let agree_tol = (tol * 1e-1).clamp(1e-6, 1e-2);
            if diff > agree_tol * scale {
                return Err(ValueError::InvalidArgument(
                    "two-sided limit does not exist: left and right limits disagree".into(),
                ));
            }
            ScalarSample {
                value: c_scale(c_add(right.value, left.value), 0.5),
                dim: right.dim,
            }
        }
    };

    sample.into_value()
}
