//! Numerical calculus kernels used by the evaluator.
//!
//! The kernels operate on dimensionless [`Number`] samples supplied by the
//! evaluator closure; unit propagation and environment binding live in the
//! evaluator. All loops are bounded by public caps so singular, oscillatory,
//! or divergent inputs terminate with a deterministic diagnostic instead of
//! hanging.

use crate::error::ValueError;
use crate::numeric::Number;
use crate::value::Value;

/// Default convergence tolerance when the worksheet does not define `TOL`.
pub const DEFAULT_TOLERANCE: f64 = 1e-10;

/// Largest derivative order supported by the finite-difference kernel.
pub const MAX_DERIVATIVE_ORDER: u8 = 5;

/// Maximum number of adaptive Gauss-Kronrod subintervals.
pub const MAX_INTEGRATION_INTERVALS: usize = 2048;

/// Maximum adaptive subdivision depth for a single nested subinterval.
pub const MAX_INTEGRATION_DEPTH: usize = 80;

/// Maximum Romberg refinement levels (`2^level` midpoint panels).
pub const MAX_ROMBERG_LEVELS: usize = 14;

/// Maximum number of terms in a summation or product.
pub const MAX_ITERATIONS: usize = 100_000;

/// Maximum Richardson refinement levels used for limits and derivatives.
pub const MAX_LIMIT_LEVELS: usize = 40;

/// Internal outcome of evaluating one numerical sample.
#[derive(Debug)]
pub(crate) enum CalculusError {
    /// Evaluation or arithmetic failed.
    ValueError(ValueError),
    /// Worksheet error/undefined sentinel must propagate unchanged.
    Sentinel(Value),
}

impl From<ValueError> for CalculusError {
    fn from(error: ValueError) -> Self {
        Self::ValueError(error)
    }
}

fn convergence(message: impl Into<String>) -> CalculusError {
    CalculusError::ValueError(ValueError::ConvergenceFailure(message.into()))
}

// Central finite-difference weights for orders 1..=5. Each table is symmetric
// (antisymmetric for odd orders) around the centre sample and has leading
// truncation error h^p where p is returned by `derivative_rule`.
const WEIGHTS_ORDER_1: [f64; 11] = [
    -0.000_793_650_793_650_793_7, // -1/1260
    0.009_920_634_920_634_92,     // 5/504
    -0.059_523_809_523_809_52,    // -5/84
    0.238_095_238_095_238_08,     // 5/21
    -0.833_333_333_333_333_4,     // -5/6
    0.0,
    0.833_333_333_333_333_4,
    -0.238_095_238_095_238_08,
    0.059_523_809_523_809_52,
    -0.009_920_634_920_634_92,
    0.000_793_650_793_650_793_7,
];

const WEIGHTS_ORDER_2: [f64; 11] = [
    0.000_317_460_317_460_317_46, // 1/3150
    -0.004_960_317_460_317_46,    // -5/1008
    0.039_682_539_682_539_68,     // 5/126
    -0.238_095_238_095_238_08,    // -5/21
    1.666_666_666_666_666_7,      // 5/3
    -2.927_222_222_222_222_4,     // -5269/1800
    1.666_666_666_666_666_7,
    -0.238_095_238_095_238_08,
    0.039_682_539_682_539_68,
    -0.004_960_317_460_317_46,
    0.000_317_460_317_460_317_46,
];

const WEIGHTS_ORDER_3: [f64; 13] = [
    -0.001_583_994_708_994_709, // -479/302400
    0.022_619_047_619_047_62,   // 19/840
    -0.153_095_238_095_238_1,   // -643/4200
    0.657_275_132_275_132_2,    // 4969/7560
    -1.995_089_285_714_285_7,   // -4469/2240
    2.527_142_857_142_857,      // 1769/700
    0.0,
    -2.527_142_857_142_857,
    1.995_089_285_714_285_7,
    -0.657_275_132_275_132_2,
    0.153_095_238_095_238_1,
    -0.022_619_047_619_047_62,
    0.001_583_994_708_994_709,
];

const WEIGHTS_ORDER_4: [f64; 15] = [
    -0.000_212_842_712_842_712_84, // -59/277200
    0.004_035_794_452_461_12,      // 20137/4989600
    -0.037_463_924_963_924_96,     // -2077/55440
    0.230_569_985_569_985_56,      // 31957/138600
    -1.089_422_398_589_065_2,      // -247081/226800
    4.416_289_682_539_682_5,       // 222581/50400
    -10.747_738_095_238_095,       // -90281/8400
    14.447_883_597_883_598,        // 54613/3780
    -10.747_738_095_238_095,
    4.416_289_682_539_682_5,
    -1.089_422_398_589_065_2,
    0.230_569_985_569_985_56,
    -0.037_463_924_963_924_96,
    0.004_035_794_452_461_12,
    -0.000_212_842_712_842_712_84,
];

const WEIGHTS_ORDER_5: [f64; 17] = [
    0.000_701_626_048_848_271,  // 4201/5987520
    -0.012_677_702_955_480_733, // -2711/213840
    0.108_897_005_772_005_77,   // 24149/221760
    -0.591_193_014_804_125_9,   // -176989/299376
    2.265_706_335_845_225,      // 6782981/2993760
    -6.356_836_219_336_219,     // -352423/55440
    11.433_761_390_358_612,     // 1244725/108864
    -10.474_125_514_403_292,    // -203617/19440
    0.0,
    10.474_125_514_403_292,
    -11.433_761_390_358_612,
    6.356_836_219_336_219,
    -2.265_706_335_845_225,
    0.591_193_014_804_125_9,
    -0.108_897_005_772_005_77,
    0.012_677_702_955_480_733,
    -0.000_701_626_048_848_271,
];

/// Return `(weights, radius, leading_power)` for a derivative order.
fn derivative_rule(order: u8) -> Option<(&'static [f64], usize, i32)> {
    match order {
        1 => Some((&WEIGHTS_ORDER_1, 5, 10)),
        2 => Some((&WEIGHTS_ORDER_2, 5, 10)),
        3 => Some((&WEIGHTS_ORDER_3, 6, 10)),
        4 => Some((&WEIGHTS_ORDER_4, 7, 12)),
        5 => Some((&WEIGHTS_ORDER_5, 8, 12)),
        _ => None,
    }
}

/// Adaptive Richardson-extrapolated central finite difference of `order`.
///
/// The base stencil has leading error `h^p`; the Richardson table removes the
/// `h^p, h^(p+2), ...` expansion terms and selects/returns the best diagonal
/// estimate within [`MAX_LIMIT_LEVELS`] refinement rows.
pub(crate) fn derivative<F>(
    sample: &mut F,
    x: f64,
    order: u8,
    tol: f64,
) -> Result<Number, CalculusError>
where
    F: FnMut(f64) -> Result<Number, CalculusError>,
{
    let (weights, radius, p) = derivative_rule(order).ok_or_else(|| {
        CalculusError::ValueError(ValueError::InvalidArgument(format!(
            "derivative order must be between 1 and {MAX_DERIVATIVE_ORDER}"
        )))
    })?;
    let h0 = 0.25 * (x.abs() * 1e-4).max(1.0);
    let max_levels = MAX_LIMIT_LEVELS.min(14);
    let mut rows: Vec<Vec<Number>> = Vec::new();
    let mut best: Option<(f64, Number)> = None;
    let mut last_error: Option<ValueError> = None;

    for level in 0..=max_levels {
        let h = h0 / 2f64.powi(level as i32);
        if !h.is_finite() || h == 0.0 {
            break;
        }
        let point_scale = h.powi(i32::from(order));
        if point_scale == 0.0 || !point_scale.is_finite() {
            break;
        }
        let scale = 1.0 / point_scale;
        if !scale.is_finite() {
            break;
        }

        let raw = (|| -> Result<Number, CalculusError> {
            let mut sum = Number::Real(0.0);
            for (index, weight) in weights.iter().enumerate() {
                if *weight == 0.0 {
                    continue;
                }
                let offset = index as isize - radius as isize;
                let point = x + offset as f64 * h;
                if !point.is_finite() {
                    return Err(CalculusError::ValueError(ValueError::NonFiniteResult));
                }
                let value = sample(point)?;
                let term = value.checked_mul(Number::real(*weight)?)?;
                sum = sum.checked_add(term)?;
            }
            let scaled = sum.checked_mul(Number::real(scale)?)?;
            Ok(scaled)
        })();

        let raw = match raw {
            Ok(value) => value,
            Err(CalculusError::Sentinel(sentinel)) => {
                return Err(CalculusError::Sentinel(sentinel));
            }
            Err(CalculusError::ValueError(error)) => {
                last_error = Some(error);
                rows.clear();
                continue;
            }
        };

        let mut row = Vec::with_capacity(level + 1);
        row.push(raw);
        if let Some(previous_row) = rows.last() {
            let columns = previous_row.len();
            for column in 1..=columns {
                let current = row[column - 1];
                let previous = previous_row[column - 1];
                let exponent = p + 2 * (column as i32 - 1);
                let denominator = 2f64.powi(exponent) - 1.0;
                let difference = current.checked_sub(previous)?;
                let correction = difference.checked_div(Number::real(denominator)?)?;
                row.push(current.checked_add(correction)?);
            }
            let diagonal = row[row.len() - 1];
            let previous_diagonal = previous_row[previous_row.len() - 1];
            let difference = diagonal.checked_sub(previous_diagonal)?;
            let metric = difference.magnitude()? / diagonal.magnitude()?.max(1.0);
            if best.as_ref().is_none_or(|(current, _)| metric < *current) {
                best = Some((metric, diagonal));
            }
            if metric <= tol {
                return Ok(diagonal);
            }
        }
        rows.push(row);
    }

    if let Some((_, value)) = best {
        return Ok(value);
    }
    if rows.is_empty() {
        return Err(last_error
            .map(CalculusError::ValueError)
            .unwrap_or_else(|| convergence("derivative finite differences failed")));
    }
    let last_row = rows.pop().expect("rows is non-empty");
    Ok(last_row[last_row.len() - 1])
}

/// Fifteen-point Gauss-Kronrod (G7/K15) abscissae on the positive half.
const XGK: [f64; 7] = [
    0.991_455_371_120_812_6,
    0.949_107_912_342_758_5,
    0.864_864_423_359_769_1,
    0.741_531_185_599_394_4,
    0.586_087_235_467_691_1,
    0.405_845_151_377_397_2,
    0.207_784_955_007_898_5,
];

const WGK: [f64; 8] = [
    0.022_935_322_010_529_225,
    0.063_092_092_629_978_55,
    0.104_790_010_322_250_18,
    0.140_653_259_715_525_92,
    0.169_004_726_639_267_9,
    0.190_350_578_064_785_4,
    0.204_432_940_075_298_9,
    0.209_482_141_084_727_83,
];

const WG: [f64; 4] = [
    0.129_484_966_168_869_7,
    0.279_705_391_489_276_7,
    0.381_830_050_505_118_9,
    0.417_959_183_673_469_4,
];

fn gauss_weight_index(index: usize) -> Option<usize> {
    match index {
        1 => Some(0),
        3 => Some(1),
        5 => Some(2),
        _ => None,
    }
}

fn gauss_kronrod_15<F>(sample: &mut F, a: f64, b: f64) -> Result<(Number, f64), CalculusError>
where
    F: FnMut(f64) -> Result<Number, CalculusError>,
{
    let center = 0.5 * (a + b);
    let half = 0.5 * (b - a);
    let mut kronrod = Number::Real(0.0);
    let mut gauss = Number::Real(0.0);

    for index in 0..XGK.len() {
        let dx = half * XGK[index];
        let left = sample(center - dx)?;
        let right = sample(center + dx)?;
        let pair = left.checked_add(right)?;
        let kronrod_weight = Number::real(WGK[index])?;
        kronrod = kronrod.checked_add(pair.checked_mul(kronrod_weight)?)?;
        if let Some(gauss_index) = gauss_weight_index(index) {
            let gauss_weight = Number::real(WG[gauss_index])?;
            gauss = gauss.checked_add(pair.checked_mul(gauss_weight)?)?;
        }
    }

    let center_value = sample(center)?;
    kronrod = kronrod.checked_add(center_value.checked_mul(Number::real(WGK[7])?)?)?;
    gauss = gauss.checked_add(center_value.checked_mul(Number::real(WG[3])?)?)?;

    let half_number = Number::real(half)?;
    kronrod = kronrod.checked_mul(half_number)?;
    gauss = gauss.checked_mul(half_number)?;
    let error = kronrod.checked_sub(gauss)?.magnitude()?;
    Ok((kronrod, error))
}

/// One adaptive Gauss-Kronrod interval in the subdivision work list.
struct QuadInterval {
    a: f64,
    b: f64,
    value: Number,
    error: f64,
    depth: usize,
}

fn adaptive_gauss_kronrod<F>(
    sample: &mut F,
    a: f64,
    b: f64,
    tol: f64,
) -> Result<Number, CalculusError>
where
    F: FnMut(f64) -> Result<Number, CalculusError>,
{
    if a == b {
        return Number::real(0.0).map_err(Into::into);
    }
    let (value, error) = gauss_kronrod_15(sample, a, b)?;
    let mut intervals = vec![QuadInterval {
        a,
        b,
        value,
        error,
        depth: 0,
    }];
    let mut total = value;

    loop {
        let mut total_error = 0.0;
        let mut worst_index = 0usize;
        let mut worst_error = -1.0;
        for (index, interval) in intervals.iter().enumerate() {
            total_error += interval.error;
            if interval.error > worst_error {
                worst_error = interval.error;
                worst_index = index;
            }
        }
        let magnitude = total.magnitude()?;
        let target = tol + tol * magnitude;
        if total_error <= target {
            return Ok(total);
        }
        if intervals.len() >= MAX_INTEGRATION_INTERVALS {
            return Err(convergence(format!(
                "adaptive Gauss-Kronrod integration exceeded {MAX_INTEGRATION_INTERVALS} subintervals"
            )));
        }
        let old = intervals.swap_remove(worst_index);
        if old.depth >= MAX_INTEGRATION_DEPTH {
            return Err(convergence(format!(
                "adaptive Gauss-Kronrod integration exceeded depth {MAX_INTEGRATION_DEPTH}"
            )));
        }
        let middle = 0.5 * (old.a + old.b);
        if middle == old.a || middle == old.b {
            return Err(convergence("adaptive integration interval collapsed"));
        }
        let (left_value, left_error) = gauss_kronrod_15(sample, old.a, middle)?;
        let (right_value, right_error) = gauss_kronrod_15(sample, middle, old.b)?;
        total = total.checked_sub(old.value)?;
        total = total.checked_add(left_value)?;
        total = total.checked_add(right_value)?;
        let depth = old.depth + 1;
        intervals.push(QuadInterval {
            a: old.a,
            b: middle,
            value: left_value,
            error: left_error,
            depth,
        });
        intervals.push(QuadInterval {
            a: middle,
            b: old.b,
            value: right_value,
            error: right_error,
            depth,
        });
    }
}

fn romberg<F>(sample: &mut F, a: f64, b: f64, tol: f64) -> Result<Number, CalculusError>
where
    F: FnMut(f64) -> Result<Number, CalculusError>,
{
    if a == b {
        return Number::real(0.0).map_err(Into::into);
    }
    let mut rows: Vec<Vec<Number>> = Vec::with_capacity(MAX_ROMBERG_LEVELS);
    for level in 0..MAX_ROMBERG_LEVELS {
        let panels = 1usize << level;
        let h = (b - a) / panels as f64;
        let mut sum = Number::Real(0.0);
        for panel in 0..panels {
            let point = a + (panel as f64 + 0.5) * h;
            let value = sample(point)?;
            sum = sum.checked_add(value)?;
        }
        let raw = sum.checked_mul(Number::real(h)?)?;
        let mut row = Vec::with_capacity(level + 1);
        row.push(raw);
        for column in 1..=level {
            let current = row[column - 1];
            let previous = rows[level - 1][column - 1];
            let exponent = 2 * column as i32;
            let denominator = Number::real(2f64.powi(exponent) - 1.0)?;
            let difference = current.checked_sub(previous)?;
            let correction = difference.checked_div(denominator)?;
            row.push(current.checked_add(correction)?);
        }
        let diagonal = row[level];
        if level > 0 {
            let previous_diagonal = rows[level - 1][level - 1];
            let difference = diagonal.checked_sub(previous_diagonal)?;
            let metric = difference.magnitude()? / diagonal.magnitude()?.max(1.0);
            if metric <= tol {
                return Ok(diagonal);
            }
        }
        rows.push(row);
    }
    Err(convergence(format!(
        "Romberg integration did not converge within {MAX_ROMBERG_LEVELS} levels"
    )))
}

/// Finite or infinite endpoint passed to the integration kernel.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum IntegralEndpoint {
    /// Finite endpoint in canonical units.
    Finite(f64),
    /// Negative infinite endpoint.
    NegInfinity,
    /// Positive infinite endpoint.
    PosInfinity,
}

fn run_integral_algorithm<F>(
    sample: &mut F,
    a: f64,
    b: f64,
    algorithm: crate::ast::IntegrationAlgorithm,
    tol: f64,
) -> Result<Number, CalculusError>
where
    F: FnMut(f64) -> Result<Number, CalculusError>,
{
    match algorithm {
        crate::ast::IntegrationAlgorithm::AdaptiveGaussKronrod => {
            adaptive_gauss_kronrod(sample, a, b, tol)
        }
        crate::ast::IntegrationAlgorithm::Romberg => romberg(sample, a, b, tol),
    }
}

/// Numerically integrate over finite or infinite endpoints.
pub(crate) fn integrate<F>(
    sample: &mut F,
    lower: IntegralEndpoint,
    upper: IntegralEndpoint,
    algorithm: crate::ast::IntegrationAlgorithm,
    tol: f64,
) -> Result<Number, CalculusError>
where
    F: FnMut(f64) -> Result<Number, CalculusError>,
{
    match (lower, upper) {
        (IntegralEndpoint::Finite(a), IntegralEndpoint::Finite(b)) => {
            run_integral_algorithm(sample, a, b, algorithm, tol)
        }
        (IntegralEndpoint::NegInfinity, IntegralEndpoint::Finite(b)) => {
            let mut transformed = |t: f64| -> Result<Number, CalculusError> {
                let x = b - (1.0 - t) / t;
                let jacobian = Number::real(1.0 / (t * t))?;
                sample(x)?.checked_mul(jacobian).map_err(Into::into)
            };
            run_integral_algorithm(&mut transformed, 0.0, 1.0, algorithm, tol)
        }
        (IntegralEndpoint::Finite(a), IntegralEndpoint::PosInfinity) => {
            let mut transformed = |t: f64| -> Result<Number, CalculusError> {
                let x = a + (1.0 - t) / t;
                let jacobian = Number::real(1.0 / (t * t))?;
                sample(x)?.checked_mul(jacobian).map_err(Into::into)
            };
            run_integral_algorithm(&mut transformed, 0.0, 1.0, algorithm, tol)
        }
        (IntegralEndpoint::NegInfinity, IntegralEndpoint::PosInfinity) => {
            let half_tol = tol * 0.5;
            let left = {
                let mut transformed = |t: f64| -> Result<Number, CalculusError> {
                    let x = -(1.0 - t) / t;
                    let jacobian = Number::real(1.0 / (t * t))?;
                    sample(x)?.checked_mul(jacobian).map_err(Into::into)
                };
                run_integral_algorithm(&mut transformed, 0.0, 1.0, algorithm, half_tol)?
            };
            let right = {
                let mut transformed = |t: f64| -> Result<Number, CalculusError> {
                    let x = (1.0 - t) / t;
                    let jacobian = Number::real(1.0 / (t * t))?;
                    sample(x)?.checked_mul(jacobian).map_err(Into::into)
                };
                run_integral_algorithm(&mut transformed, 0.0, 1.0, algorithm, half_tol)?
            };
            left.checked_add(right).map_err(Into::into)
        }
        _ => Err(CalculusError::ValueError(ValueError::InvalidArgument(
            "invalid integral bounds".into(),
        ))),
    }
}

/// Richardson-extrapolate a one-sided limit sequence `sample(h)` as `h -> 0+`.
///
/// The sequence is sampled at `h0, h0/2, ...` and extrapolated assuming an
/// integer-power expansion in `h`. Non-convergence within [`MAX_LIMIT_LEVELS`]
/// returns [`ValueError::ConvergenceFailure`].
pub(crate) fn limit_extrapolate<F>(
    sample: &mut F,
    h0: f64,
    tol: f64,
) -> Result<Number, CalculusError>
where
    F: FnMut(f64) -> Result<Number, CalculusError>,
{
    let mut rows: Vec<Vec<Number>> = Vec::with_capacity(MAX_LIMIT_LEVELS);
    let mut best: Option<(f64, Number)> = None;
    for level in 0..MAX_LIMIT_LEVELS {
        let h = h0 / 2f64.powi(level as i32);
        if !h.is_finite() || h == 0.0 {
            break;
        }
        let value = sample(h)?;
        let mut row = Vec::with_capacity(level + 1);
        row.push(value);
        for column in 1..=level {
            let current = row[column - 1];
            let previous = rows[level - 1][column - 1];
            let denominator = Number::real(2f64.powi(column as i32) - 1.0)?;
            let difference = current.checked_sub(previous)?;
            let correction = difference.checked_div(denominator)?;
            row.push(current.checked_add(correction)?);
        }
        let diagonal = row[level];
        if level > 0 {
            let previous_diagonal = rows[level - 1][level - 1];
            let difference = diagonal.checked_sub(previous_diagonal)?;
            let metric = difference.magnitude()? / diagonal.magnitude()?.max(1.0);
            if best.as_ref().is_none_or(|(current, _)| metric < *current) {
                best = Some((metric, diagonal));
            }
            if metric <= tol {
                return Ok(diagonal);
            }
        }
        rows.push(row);
    }
    if let Some((metric, value)) = best
        && metric <= tol
    {
        return Ok(value);
    }
    Err(convergence(format!(
        "limit extrapolation did not converge within {MAX_LIMIT_LEVELS} levels"
    )))
}
