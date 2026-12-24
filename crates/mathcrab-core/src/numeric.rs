//! Real and complex numeric primitives with finite-result checking.
//!
//! All public arithmetic is checked: non-finite inputs or results become
//! [`ValueError::NonFiniteResult`], zero divisors become
//! [`ValueError::DivisionByZero`], and `-0.0` is canonicalised to `+0.0`.

use std::f64::consts::FRAC_PI_2;

use crate::error::ValueError;

/// Largest `f64` integer that is both exact and cheap to exponentiate bitwise.
const MAX_EXACT_INT_F64: f64 = 9_007_199_254_740_992.0;

const I: Complex = Complex { re: 0.0, im: 1.0 };
const ONE: Complex = Complex { re: 1.0, im: 0.0 };

fn canonical_zero(x: f64) -> f64 {
    if x == 0.0 { 0.0 } else { x }
}

fn finite(x: f64) -> Result<f64, ValueError> {
    if x.is_finite() {
        Ok(canonical_zero(x))
    } else {
        Err(ValueError::NonFiniteResult)
    }
}

/// True when `x` is finite without a fractional part. Unlike `fract`, this
/// needs no library call on baseline x86-64.
#[inline]
pub(crate) fn is_integer(x: f64) -> bool {
    if x.abs() < MAX_EXACT_INT_F64 {
        x as i64 as f64 == x
    } else {
        x.is_finite()
    }
}

/// `x.floor()` without a library call for values in the exact integer range.
#[inline]
pub(crate) fn fast_floor(x: f64) -> f64 {
    if x.abs() < MAX_EXACT_INT_F64 {
        let truncated = x as i64 as f64;
        if truncated > x {
            truncated - 1.0
        } else {
            truncated
        }
    } else {
        x.floor()
    }
}

/// Complex number with finite IEEE-754 binary64 components.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Complex {
    /// Real component.
    pub re: f64,
    /// Imaginary component.
    pub im: f64,
}

impl Complex {
    /// Construct a complex number from raw components.
    ///
    /// Prefer [`Number::complex`] when validation and real canonicalisation are
    /// needed; this constructor only canonicalises negative zero.
    pub const fn new(re: f64, im: f64) -> Self {
        Self {
            re: if re == 0.0 { 0.0 } else { re },
            im: if im == 0.0 { 0.0 } else { im },
        }
    }

    /// True when both components are exactly zero.
    pub fn is_zero(self) -> bool {
        self.re == 0.0 && self.im == 0.0
    }

    /// Magnitude `|z|`, rejecting non-finite results.
    pub fn magnitude(self) -> Result<f64, ValueError> {
        finite(self.re.hypot(self.im))
    }

    /// Principal argument in radians, in `(-π, π]`.
    ///
    /// `arg(0)` is undefined (reference: `EfiCore` `mcarg` throws
    /// "must be nonzero").
    pub fn arg(self) -> Result<f64, ValueError> {
        if self.is_zero() {
            return Err(ValueError::InvalidArgument("arg(0) is undefined".into()));
        }
        finite(canonical_zero(self.im).atan2(canonical_zero(self.re)))
    }

    /// Complex conjugate.
    pub fn conjugate(self) -> Self {
        Self {
            re: canonical_zero(self.re),
            im: canonical_zero(-self.im),
        }
    }
}

fn complex_from_parts(re: f64, im: f64) -> Result<Complex, ValueError> {
    Ok(Complex {
        re: finite(re)?,
        im: finite(im)?,
    })
}

fn c_add(a: Complex, b: Complex) -> Result<Complex, ValueError> {
    complex_from_parts(a.re + b.re, a.im + b.im)
}

fn c_sub(a: Complex, b: Complex) -> Result<Complex, ValueError> {
    complex_from_parts(a.re - b.re, a.im - b.im)
}

fn c_neg(a: Complex) -> Complex {
    Complex {
        re: canonical_zero(-a.re),
        im: canonical_zero(-a.im),
    }
}

/// Split a positive finite float into `(exponent, mantissa)` with
/// `value == mantissa * 2^exponent` and `mantissa` in `[1, 2)`.
fn pow2_parts(value: f64) -> (i32, f64) {
    let bits = value.to_bits();
    let raw_exp = ((bits >> 52) & 0x7ff) as i32;
    if raw_exp == 0 {
        // Subnormal: normalize by 2^64 first, then subtract its exponent.
        let (exp, mantissa) = pow2_parts(value * 18_446_744_073_709_551_616.0);
        return (exp - 64, mantissa);
    }
    let exponent = raw_exp - 1023;
    let mantissa = f64::from_bits((bits & ((1u64 << 52) - 1)) | (1023u64 << 52));
    (exponent, mantissa)
}

/// Scale by `2^exponent` in chunks so representable results survive even when
/// the individual power of two or the final exponent exceeds the binary64 range.
fn scale_pow2(mut value: f64, mut exponent: i32) -> f64 {
    if value == 0.0 || !value.is_finite() {
        return value;
    }
    while exponent > 900 {
        value *= 2f64.powi(900);
        if !value.is_finite() {
            return value;
        }
        exponent -= 900;
    }
    while exponent < -900 {
        value *= 2f64.powi(-900);
        if value == 0.0 {
            return value;
        }
        exponent += 900;
    }
    value * 2f64.powi(exponent)
}

fn c_mul(a: Complex, b: Complex) -> Result<Complex, ValueError> {
    if a.is_zero() || b.is_zero() {
        return Ok(Complex::new(0.0, 0.0));
    }
    // Normalize both operands before multiplying so huge/tiny components do
    // not overflow or underflow independently. The common power-of-two scale
    // is reapplied in safe chunks, preserving genuinely representable results.
    let scale_a = a.re.abs().max(a.im.abs());
    let scale_b = b.re.abs().max(b.im.abs());
    let (exp_a, mantissa_a) = pow2_parts(scale_a);
    let (exp_b, mantissa_b) = pow2_parts(scale_b);
    let ar = a.re / scale_a;
    let ai = a.im / scale_a;
    let br = b.re / scale_b;
    let bi = b.im / scale_b;
    let expected_exp = exp_a + exp_b;
    let mantissa_scale = mantissa_a * mantissa_b;
    complex_from_parts(
        scale_pow2((ar * br - ai * bi) * mantissa_scale, expected_exp),
        scale_pow2((ar * bi + ai * br) * mantissa_scale, expected_exp),
    )
}

fn c_div(a: Complex, b: Complex) -> Result<Complex, ValueError> {
    if b.is_zero() {
        return Err(ValueError::DivisionByZero);
    }
    // Normalize the divisor by its largest component so both the denominator
    // and intermediate products stay within a safe magnitude range.
    let scale = b.re.abs().max(b.im.abs());
    let br = b.re / scale;
    let bi = b.im / scale;
    let den = br * br + bi * bi;
    let ar = a.re / scale;
    let ai = a.im / scale;
    complex_from_parts((ar * br + ai * bi) / den, (ai * br - ar * bi) / den)
}

fn c_sqrt(z: Complex) -> Result<Complex, ValueError> {
    if z.is_zero() {
        return Ok(Complex::new(0.0, 0.0));
    }
    let magnitude = z.magnitude()?;
    // C99-style branch stable square root: compute the larger component first
    // and derive the smaller from the imaginary part, halving before adding to
    // avoid overflow near f64::MAX and cancellation near the negative real axis.
    if z.re >= 0.0 {
        let t = (magnitude * 0.5 + z.re * 0.5).max(0.0).sqrt();
        let im = if t == 0.0 { 0.0 } else { z.im / (2.0 * t) };
        complex_from_parts(t, im)
    } else {
        let t = (magnitude * 0.5 - z.re * 0.5).max(0.0).sqrt();
        let re = if t == 0.0 {
            0.0
        } else {
            z.im.abs() / (2.0 * t)
        };
        let im = if z.im < 0.0 { -t } else { t };
        complex_from_parts(re, im)
    }
}

fn c_ln(z: Complex) -> Result<Complex, ValueError> {
    if z.is_zero() {
        return Err(ValueError::InvalidArgument("ln(0) is undefined".into()));
    }
    let magnitude = z.magnitude()?;
    let arg = z.arg()?;
    complex_from_parts(magnitude.ln(), arg)
}

fn c_exp(z: Complex) -> Result<Complex, ValueError> {
    let magnitude = z.re.exp();
    if !magnitude.is_finite() {
        return Err(ValueError::NonFiniteResult);
    }
    complex_from_parts(magnitude * z.im.cos(), magnitude * z.im.sin())
}

fn c_sin(z: Complex) -> Result<Complex, ValueError> {
    complex_from_parts(z.re.sin() * z.im.cosh(), z.re.cos() * z.im.sinh())
}

fn c_cos(z: Complex) -> Result<Complex, ValueError> {
    complex_from_parts(z.re.cos() * z.im.cosh(), -z.re.sin() * z.im.sinh())
}

fn c_tan(z: Complex) -> Result<Complex, ValueError> {
    c_div(c_sin(z)?, c_cos(z)?)
}

fn c_sinh(z: Complex) -> Result<Complex, ValueError> {
    complex_from_parts(z.re.sinh() * z.im.cos(), z.re.cosh() * z.im.sin())
}

fn c_cosh(z: Complex) -> Result<Complex, ValueError> {
    complex_from_parts(z.re.cosh() * z.im.cos(), z.re.sinh() * z.im.sin())
}

fn c_tanh(z: Complex) -> Result<Complex, ValueError> {
    c_div(c_sinh(z)?, c_cosh(z)?)
}

fn c_asin(z: Complex) -> Result<Complex, ValueError> {
    let iz = c_mul(I, z)?;
    let z2 = c_mul(z, z)?;
    let one_minus = c_sub(ONE, z2)?;
    let root = c_sqrt(one_minus)?;
    let sum = c_add(iz, root)?;
    let log = c_ln(sum)?;
    c_mul(Complex::new(0.0, -1.0), log)
}

fn c_acos(z: Complex) -> Result<Complex, ValueError> {
    let asin = c_asin(z)?;
    complex_from_parts(FRAC_PI_2 - asin.re, -asin.im)
}

fn c_atan(z: Complex) -> Result<Complex, ValueError> {
    let iz = c_mul(I, z)?;
    let numerator = c_add(ONE, iz)?;
    let denominator = c_sub(ONE, iz)?;
    let ratio = c_div(numerator, denominator)?;
    let log = c_ln(ratio)?;
    c_mul(Complex::new(0.0, -0.5), log)
}

fn c_asinh(z: Complex) -> Result<Complex, ValueError> {
    let z2 = c_mul(z, z)?;
    let sum2 = c_add(z2, ONE)?;
    let root = c_sqrt(sum2)?;
    let sum = c_add(z, root)?;
    c_ln(sum)
}

fn c_acosh(z: Complex) -> Result<Complex, ValueError> {
    let one = ONE;
    let z_minus = c_sub(z, one)?;
    let z_plus = c_add(z, one)?;
    let root = c_mul(c_sqrt(z_minus)?, c_sqrt(z_plus)?)?;
    let sum = c_add(z, root)?;
    c_ln(sum)
}

fn c_atanh(z: Complex) -> Result<Complex, ValueError> {
    let one_plus = c_add(ONE, z)?;
    let one_minus = c_sub(ONE, z)?;
    let ratio = c_div(one_plus, one_minus)?;
    let log = c_ln(ratio)?;
    c_mul(Complex::new(0.5, 0.0), log)
}

fn c_log_base(z: Complex, base: f64) -> Result<Complex, ValueError> {
    let ln_z = c_ln(z)?;
    c_div(ln_z, Complex::new(base.ln(), 0.0))
}

fn pow_real_int(base: f64, exponent: f64) -> Result<f64, ValueError> {
    if exponent == 0.0 {
        return Ok(1.0);
    }
    if base == 0.0 {
        return if exponent > 0.0 {
            Ok(0.0)
        } else {
            Err(ValueError::DivisionByZero)
        };
    }
    let negative_exponent = exponent < 0.0;
    let magnitude = exponent.abs();
    // Every magnitude past the exact range is even.
    let odd = magnitude <= MAX_EXACT_INT_F64 && (magnitude as u64) & 1 == 1;
    let working_magnitude = if negative_exponent {
        1.0 / base.abs()
    } else {
        base.abs()
    };
    let powered = if magnitude > MAX_EXACT_INT_F64 {
        if working_magnitude > 1.0 {
            return Err(ValueError::NonFiniteResult);
        } else if working_magnitude < 1.0 {
            0.0
        } else {
            1.0
        }
    } else {
        // Mathcad real_int_pwr calls the platform Math.Pow for integer exponents.
        finite(working_magnitude.powf(magnitude))?
    };
    let signed = if base < 0.0 && odd { -powered } else { powered };
    finite(signed)
}

fn pow_complex_int(z: Complex, exponent: f64) -> Result<Complex, ValueError> {
    if exponent == 0.0 {
        return Ok(Complex::new(1.0, 0.0));
    }
    if z.is_zero() {
        return if exponent > 0.0 {
            Ok(Complex::new(0.0, 0.0))
        } else {
            Err(ValueError::DivisionByZero)
        };
    }
    if exponent.abs() > MAX_EXACT_INT_F64 {
        return complex_power(z, Complex::new(exponent, 0.0));
    }
    let negative = exponent < 0.0;
    let base = if negative {
        c_div(Complex::new(1.0, 0.0), z)?
    } else {
        z
    };
    let mut result = Complex::new(1.0, 0.0);
    let mut factor = base;
    let mut remaining = exponent.abs() as u64;
    while remaining > 0 {
        if remaining & 1 == 1 {
            result = c_mul(result, factor)?;
        }
        remaining >>= 1;
        if remaining > 0 {
            factor = c_mul(factor, factor)?;
        }
    }
    Ok(result)
}

fn complex_power(z: Complex, w: Complex) -> Result<Complex, ValueError> {
    if w.is_zero() {
        return Ok(Complex::new(1.0, 0.0));
    }
    if z.is_zero() {
        return if w.im == 0.0 && w.re > 0.0 {
            Ok(Complex::new(0.0, 0.0))
        } else {
            Err(ValueError::DivisionByZero)
        };
    }
    let log = c_ln(z)?;
    let product = c_mul(w, log)?;
    c_exp(product)
}

/// Canonical numeric scalar: finite real or finite complex with `im != 0`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Number {
    /// Finite IEEE-754 binary64, `-0.0` canonicalised to `+0.0`.
    Real(f64),
    /// Complex with finite components and `im != 0.0`.
    Complex(Complex),
}

impl Number {
    /// Construct a finite real number, canonicalising negative zero.
    pub fn real(value: f64) -> Result<Self, ValueError> {
        Ok(Self::Real(finite(value)?))
    }

    /// Construct a finite complex number, folding `im == 0.0` to real.
    pub fn complex(re: f64, im: f64) -> Result<Self, ValueError> {
        let re = finite(re)?;
        let im = finite(im)?;
        if im == 0.0 {
            Ok(Self::Real(re))
        } else {
            Ok(Self::Complex(Complex { re, im }))
        }
    }

    /// Construct a number from a [`Complex`] pair.
    pub fn from_complex(value: Complex) -> Result<Self, ValueError> {
        Self::complex(value.re, value.im)
    }

    /// Real component.
    pub fn re(self) -> f64 {
        match self {
            Self::Real(x) => x,
            Self::Complex(c) => c.re,
        }
    }

    /// Imaginary component (zero for real numbers).
    pub fn im(self) -> f64 {
        match self {
            Self::Real(_) => 0.0,
            Self::Complex(c) => c.im,
        }
    }

    /// True when the number has no imaginary component.
    pub fn is_real(self) -> bool {
        matches!(self, Self::Real(_))
    }

    /// True when the value is exactly zero.
    pub fn is_zero(self) -> bool {
        self.re() == 0.0 && self.im() == 0.0
    }

    /// Complex conjugate, canonicalised.
    pub fn conj(self) -> Self {
        match self {
            Self::Real(x) => Self::Real(canonical_zero(x)),
            Self::Complex(c) => {
                let re = canonical_zero(c.re);
                let im = canonical_zero(-c.im);
                if im == 0.0 {
                    Self::Real(re)
                } else {
                    Self::Complex(Complex { re, im })
                }
            }
        }
    }

    /// Magnitude as a real number.
    pub fn abs(self) -> Result<Self, ValueError> {
        match self {
            Self::Real(x) => Self::real(x.abs()),
            Self::Complex(c) => Self::real(c.magnitude()?),
        }
    }

    /// Magnitude as a plain `f64`.
    pub fn magnitude(self) -> Result<f64, ValueError> {
        match self {
            Self::Real(x) => finite(x.abs()),
            Self::Complex(c) => c.magnitude(),
        }
    }

    /// Convert to a [`Complex`] pair (real values get zero imaginary part).
    pub fn to_complex(self) -> Complex {
        match self {
            Self::Real(x) => Complex::new(x, 0.0),
            Self::Complex(c) => c,
        }
    }

    /// Checked negation.
    pub fn checked_neg(self) -> Result<Self, ValueError> {
        match self {
            Self::Real(x) => Self::real(-x),
            Self::Complex(c) => Self::from_complex(c_neg(c)),
        }
    }

    /// Checked addition.
    pub fn checked_add(self, rhs: Self) -> Result<Self, ValueError> {
        match (self, rhs) {
            (Self::Real(a), Self::Real(b)) => Self::real(a + b),
            (a, b) => Self::from_complex(c_add(a.to_complex(), b.to_complex())?),
        }
    }

    /// Checked subtraction.
    pub fn checked_sub(self, rhs: Self) -> Result<Self, ValueError> {
        match (self, rhs) {
            (Self::Real(a), Self::Real(b)) => Self::real(a - b),
            (a, b) => Self::from_complex(c_sub(a.to_complex(), b.to_complex())?),
        }
    }

    /// Checked multiplication.
    pub fn checked_mul(self, rhs: Self) -> Result<Self, ValueError> {
        match (self, rhs) {
            (Self::Real(a), Self::Real(b)) => Self::real(a * b),
            (a, b) => Self::from_complex(c_mul(a.to_complex(), b.to_complex())?),
        }
    }

    /// Checked division; zero divisors return [`ValueError::DivisionByZero`].
    pub fn checked_div(self, rhs: Self) -> Result<Self, ValueError> {
        if rhs.is_zero() {
            return Err(ValueError::DivisionByZero);
        }
        match (self, rhs) {
            (Self::Real(a), Self::Real(b)) => Self::real(a / b),
            (a, b) => Self::from_complex(c_div(a.to_complex(), b.to_complex())?),
        }
    }

    /// Checked exponentiation with integer fast paths and principal complex
    /// branch for general exponents.
    pub fn checked_pow(self, exponent: Self) -> Result<Self, ValueError> {
        let result = self.checked_pow_unbounded(exponent)?;
        // Mathcad mcpwr rejects result components above 1e307 as overflow.
        if result.re().abs() > 1e307 || result.im().abs() > 1e307 {
            return Err(ValueError::NonFiniteResult);
        }
        Ok(result)
    }

    fn checked_pow_unbounded(self, exponent: Self) -> Result<Self, ValueError> {
        match (self, exponent) {
            (Self::Real(base), Self::Real(exp)) if is_integer(exp) => {
                Self::real(pow_real_int(base, exp)?)
            }
            (Self::Real(base), Self::Real(exp)) => {
                if base == 0.0 {
                    if exp > 0.0 {
                        return Ok(Self::Real(0.0));
                    }
                    if exp < 0.0 {
                        return Err(ValueError::DivisionByZero);
                    }
                    return Ok(Self::Real(1.0));
                }
                if base < 0.0 && exp == 0.5 {
                    // Mathcad's mcpwr special-cases exponent 0.5 on the negative
                    // real axis to the exact imaginary root.
                    return Self::complex(0.0, (-base).sqrt());
                }
                Self::from_complex(complex_power(
                    Complex::new(base, 0.0),
                    Complex::new(exp, 0.0),
                )?)
            }
            (Self::Complex(z), Self::Real(exp)) if is_integer(exp) => {
                Self::from_complex(pow_complex_int(z, exp)?)
            }
            (base, exp) => Self::from_complex(complex_power(base.to_complex(), exp.to_complex())?),
        }
    }

    /// Principal square root.
    pub fn sqrt(self) -> Result<Self, ValueError> {
        match self {
            Self::Real(x) if x >= 0.0 => Self::real(x.sqrt()),
            _ => Self::from_complex(c_sqrt(self.to_complex())?),
        }
    }

    /// Real/complex cube root; real inputs take the real cube root.
    pub fn cbrt(self) -> Result<Self, ValueError> {
        match self {
            Self::Real(x) => Self::real(x.cbrt()),
            Self::Complex(c) => Self::from_complex(complex_power(c, Complex::new(1.0 / 3.0, 0.0))?),
        }
    }

    /// Principal natural logarithm (`ln(0)` is an error).
    pub fn ln(self) -> Result<Self, ValueError> {
        match self {
            Self::Real(x) if x > 0.0 => Self::real(x.ln()),
            Self::Real(0.0) => Err(ValueError::InvalidArgument("ln(0) is undefined".into())),
            _ => Self::from_complex(c_ln(self.to_complex())?),
        }
    }

    /// Natural logarithm that is a large negative number at zero.
    pub fn ln_or_floor(self) -> Result<Self, ValueError> {
        match self {
            Self::Real(0.0) => Ok(Self::Real(-1.0e307)),
            _ => self.ln(),
        }
    }

    /// Exponential `e^z`.
    pub fn exp(self) -> Result<Self, ValueError> {
        match self {
            Self::Real(x) => Self::real(x.exp()),
            Self::Complex(_) => Self::from_complex(c_exp(self.to_complex())?),
        }
    }

    /// Sine, lifted to complex inputs.
    pub fn sin(self) -> Result<Self, ValueError> {
        match self {
            Self::Real(x) => Self::real(x.sin()),
            Self::Complex(_) => Self::from_complex(c_sin(self.to_complex())?),
        }
    }

    /// Cosine, lifted to complex inputs.
    pub fn cos(self) -> Result<Self, ValueError> {
        match self {
            Self::Real(x) => Self::real(x.cos()),
            Self::Complex(_) => Self::from_complex(c_cos(self.to_complex())?),
        }
    }

    /// Tangent, lifted to complex inputs.
    pub fn tan(self) -> Result<Self, ValueError> {
        match self {
            Self::Real(x) => Self::real(x.tan()),
            Self::Complex(_) => Self::from_complex(c_tan(self.to_complex())?),
        }
    }

    /// Arcsine on the principal branch.
    pub fn asin(self) -> Result<Self, ValueError> {
        match self {
            Self::Real(x) if (-1.0..=1.0).contains(&x) => Self::real(x.asin()),
            _ => Self::from_complex(c_asin(self.to_complex())?),
        }
    }

    /// Arccosine on the principal branch.
    pub fn acos(self) -> Result<Self, ValueError> {
        match self {
            Self::Real(x) if (-1.0..=1.0).contains(&x) => Self::real(x.acos()),
            _ => Self::from_complex(c_acos(self.to_complex())?),
        }
    }

    /// Arctangent on the principal branch.
    pub fn atan(self) -> Result<Self, ValueError> {
        match self {
            Self::Real(x) => Self::real(x.atan()),
            Self::Complex(_) => Self::from_complex(c_atan(self.to_complex())?),
        }
    }

    /// Hyperbolic sine.
    pub fn sinh(self) -> Result<Self, ValueError> {
        match self {
            Self::Real(x) => Self::real(x.sinh()),
            Self::Complex(_) => Self::from_complex(c_sinh(self.to_complex())?),
        }
    }

    /// Hyperbolic cosine.
    pub fn cosh(self) -> Result<Self, ValueError> {
        match self {
            Self::Real(x) => Self::real(x.cosh()),
            Self::Complex(_) => Self::from_complex(c_cosh(self.to_complex())?),
        }
    }

    /// Hyperbolic tangent.
    pub fn tanh(self) -> Result<Self, ValueError> {
        match self {
            Self::Real(x) => Self::real(x.tanh()),
            Self::Complex(_) => Self::from_complex(c_tanh(self.to_complex())?),
        }
    }

    /// Inverse hyperbolic sine.
    pub fn asinh(self) -> Result<Self, ValueError> {
        match self {
            Self::Real(x) => Self::real(x.asinh()),
            Self::Complex(_) => Self::from_complex(c_asinh(self.to_complex())?),
        }
    }

    /// Inverse hyperbolic cosine.
    pub fn acosh(self) -> Result<Self, ValueError> {
        match self {
            Self::Real(x) if x >= 1.0 => Self::real(x.acosh()),
            _ => Self::from_complex(c_acosh(self.to_complex())?),
        }
    }

    /// Inverse hyperbolic tangent.
    pub fn atanh(self) -> Result<Self, ValueError> {
        match self {
            Self::Real(x) if x > -1.0 && x < 1.0 => Self::real(x.atanh()),
            Self::Real(x) if x == 1.0 || x == -1.0 => Err(ValueError::DivisionByZero),
            _ => Self::from_complex(c_atanh(self.to_complex())?),
        }
    }

    /// Base-10 logarithm.
    pub fn log10(self) -> Result<Self, ValueError> {
        match self {
            Self::Real(x) if x > 0.0 => Self::real(x.log10()),
            _ => Self::from_complex(c_log_base(self.to_complex(), 10.0)?),
        }
    }

    /// Base-2 logarithm.
    pub fn log2(self) -> Result<Self, ValueError> {
        match self {
            Self::Real(x) if x > 0.0 => Self::real(x.log2()),
            _ => Self::from_complex(c_log_base(self.to_complex(), 2.0)?),
        }
    }

    /// Principal argument in radians.
    ///
    /// `arg(0)` is undefined (reference: `EfiCore` `mcarg` throws
    /// "must be nonzero").
    pub fn arg(self) -> Result<f64, ValueError> {
        if self.is_zero() {
            return Err(ValueError::InvalidArgument("arg(0) is undefined".into()));
        }
        match self {
            Self::Real(x) => finite(0.0_f64.atan2(x)),
            Self::Complex(c) => c.arg(),
        }
    }
}

impl std::fmt::Display for Number {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Real(x) => write!(f, "{x}"),
            Self::Complex(c) => {
                if c.re == 0.0 {
                    if c.im == 1.0 {
                        f.write_str("i")
                    } else if c.im == -1.0 {
                        f.write_str("-i")
                    } else {
                        write!(f, "{}i", c.im)
                    }
                } else {
                    let sign = if c.im < 0.0 { '-' } else { '+' };
                    if c.im.abs() == 1.0 {
                        write!(f, "{} {sign} i", c.re)
                    } else {
                        write!(f, "{} {sign} {}i", c.re, c.im.abs())
                    }
                }
            }
        }
    }
}

/// Checked polar-to-rectangular construction.
pub(crate) fn polar_components(radius: f64, theta: f64) -> Result<(f64, f64), ValueError> {
    let radius = finite(radius)?;
    let theta = finite(theta)?;
    let re = radius * theta.cos();
    let im = radius * theta.sin();
    Ok((finite(re)?, finite(im)?))
}

/// Checked sign helper used by `sign` and ordered comparisons.
pub(crate) fn real_sign(value: f64) -> Result<f64, ValueError> {
    let value = finite(value)?;
    if value > 0.0 {
        Ok(1.0)
    } else if value < 0.0 {
        Ok(-1.0)
    } else {
        Ok(0.0)
    }
}

/// Checked `atan2` for real values.
///
/// Mathcad treats `atan2(0, 0)` as a domain error rather than returning zero.
pub(crate) fn checked_atan2(y: f64, x: f64) -> Result<f64, ValueError> {
    let y = finite(y)?;
    let x = finite(x)?;
    if y == 0.0 && x == 0.0 {
        return Err(ValueError::InvalidArgument(
            "atan2(0, 0) is undefined".into(),
        ));
    }
    finite(y.atan2(x))
}

/// Checked `mod` operation on a real pair, matching Mathcad's `mcmod`:
/// remainder has the sign of the dividend, near-integer quotients snap to the
/// nearest integer to absorb binary roundoff, tiny residues snap to zero, and
/// extreme exponent ratios report significance loss.
pub(crate) fn checked_rem(a: f64, b: f64) -> Result<f64, ValueError> {
    if b == 0.0 || b.abs() < 1e-307 {
        return Err(ValueError::DivisionByZero);
    }
    if a == 0.0 || a.abs() < 1e-307 {
        return Ok(0.0);
    }
    let ratio = a / b;
    // Only ratios near the limits need the exact logarithm.
    let clearly_significant = (1e-31..1e31).contains(&ratio.abs());
    let log_ratio = || ratio.abs().log10();
    if !clearly_significant && (!log_ratio().is_finite() || log_ratio().abs() > 32.0) {
        return Err(ValueError::InvalidArgument(
            "modulo arguments lose significance".into(),
        ));
    }
    let abs_b = b.abs();
    let abs_a = a.abs();
    let quotient = a / abs_b;
    let quotient_eps = quotient.abs() * f64::EPSILON;
    let a_eps = abs_a * f64::EPSILON;
    let mut floor_q = fast_floor(quotient);
    let next = floor_q + 1.0;
    if (next - quotient).abs() < quotient_eps {
        floor_q = next;
    } else {
        let prev = floor_q - 1.0;
        if (prev - quotient).abs() < quotient_eps {
            floor_q = prev;
        }
    }
    let remainder = a - floor_q * abs_b;
    let snapped = if remainder.abs() < a_eps {
        0.0
    } else {
        remainder
    };
    let signed = if a < 0.0 && snapped > 0.0 {
        snapped - abs_b
    } else {
        snapped
    };
    finite(signed)
}

/// Checked dimensionless rounding family.
pub(crate) fn checked_round(x: f64, mode: RoundMode) -> Result<f64, ValueError> {
    let x = finite(x)?;
    let out = match mode {
        RoundMode::Ceil => x.ceil(),
        RoundMode::Floor => x.floor(),
        RoundMode::Round => x.round(),
        RoundMode::Trunc => x.trunc(),
    };
    finite(out)
}

/// [`checked_round`] that takes a number within rounding error of an integer
/// as that integer, so that `floor(0.29 · 100)` is `29`.
pub(crate) fn nearly_round(x: f64, mode: RoundMode) -> Result<f64, ValueError> {
    let nearest = x.round();
    if (nearest - x).abs() < x.abs() * f64::EPSILON {
        return finite(nearest);
    }
    checked_round(x, mode)
}

/// Rounding mode for the rounding builtins.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RoundMode {
    /// Towards positive infinity.
    Ceil,
    /// Towards negative infinity.
    Floor,
    /// Nearest integer, halves away from zero.
    Round,
    /// Towards zero.
    Trunc,
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::PI;

    #[test]
    fn real_canonicalises_negative_zero() {
        let n = Number::real(-0.0).unwrap();
        assert_eq!(n, Number::Real(0.0));
        assert!(matches!(n, Number::Real(v) if v.is_sign_positive()));
    }

    #[test]
    fn complex_folds_zero_imaginary() {
        assert_eq!(Number::complex(4.0, 0.0).unwrap(), Number::Real(4.0));
        let z = Number::complex(3.0, 4.0).unwrap();
        assert_eq!(z.re(), 3.0);
        assert_eq!(z.im(), 4.0);
        assert!(!z.is_real());
        assert_eq!(z.conj(), Number::complex(3.0, -4.0).unwrap());
        assert_eq!(z.abs().unwrap(), Number::Real(5.0));
    }

    #[test]
    fn checked_arithmetic_rejects_zero_and_overflow() {
        let one = Number::real(1.0).unwrap();
        let zero = Number::real(0.0).unwrap();
        assert_eq!(one.checked_div(zero), Err(ValueError::DivisionByZero));
        let big = Number::real(1e308).unwrap();
        let ten = Number::real(10.0).unwrap();
        assert_eq!(big.checked_mul(ten), Err(ValueError::NonFiniteResult));
        let czero = Number::complex(0.0, 0.0).unwrap();
        assert_eq!(one.checked_div(czero), Err(ValueError::DivisionByZero));
    }

    #[test]
    fn complex_powers_and_roots_match_principal_branch() {
        let z = Number::complex(3.0, 4.0).unwrap();
        let two = Number::real(2.0).unwrap();
        assert_eq!(
            z.checked_pow(two).unwrap(),
            Number::complex(-7.0, 24.0).unwrap()
        );
        assert_eq!(
            Number::real(-1.0).unwrap().sqrt().unwrap(),
            Number::complex(0.0, 1.0).unwrap()
        );
        let ln_neg = Number::real(-1.0).unwrap().ln().unwrap();
        assert_eq!(ln_neg.re(), 0.0);
        assert!((ln_neg.im() - PI).abs() < 1e-15);
        assert_eq!(
            Number::real(4.0).unwrap().sqrt().unwrap(),
            Number::Real(2.0)
        );
        assert_eq!(
            Number::real(0.0)
                .unwrap()
                .checked_pow(Number::real(0.0).unwrap())
                .unwrap(),
            Number::Real(1.0)
        );
        assert_eq!(
            Number::real(0.0)
                .unwrap()
                .checked_pow(Number::real(-1.0).unwrap()),
            Err(ValueError::DivisionByZero)
        );
    }

    #[test]
    fn inverse_functions_are_lifted_to_complex() {
        let two = Number::real(2.0).unwrap();
        let asin = two.asin().unwrap();
        assert!(!asin.is_real());
        assert!((asin.re() - FRAC_PI_2).abs() < 1e-12);
        let atan = Number::real(1.0).unwrap().atan().unwrap();
        assert!((atan.re() - PI / 4.0).abs() < 1e-12);
        assert!(atan.is_real());
        let acosh = Number::real(2.0).unwrap().acosh().unwrap();
        assert!((acosh.re() - 3.0_f64.sqrt().asinh()).abs() < 1e-12);
        let atanh = Number::real(0.5).unwrap().atanh().unwrap();
        assert!((atanh.re() - 3.0_f64.ln() / 2.0).abs() < 1e-12);
        assert!(Number::real(1.0).unwrap().atanh().is_err());
    }
}
