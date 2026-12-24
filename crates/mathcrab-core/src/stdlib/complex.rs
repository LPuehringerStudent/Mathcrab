//! Plain complex arithmetic for the special functions.
//!
//! Unlike [`crate::numeric::Complex`] it is unchecked: overflow becomes an
//! infinity, which the callers look for once at the end.

use std::f64::consts::PI;
use std::ops::{Add, Div, Mul, Neg, Sub};

use crate::error::ValueError;
use crate::numeric::Number;

/// A complex number.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct C {
    pub re: f64,
    pub im: f64,
}

/// `re + im·i`.
pub(crate) const fn c(re: f64, im: f64) -> C {
    C { re, im }
}

/// A real number.
pub(crate) const fn r(re: f64) -> C {
    C { re, im: 0.0 }
}

pub(crate) const I: C = c(0.0, 1.0);

impl C {
    pub fn abs(self) -> f64 {
        self.re.hypot(self.im)
    }

    pub fn arg(self) -> f64 {
        self.im.atan2(self.re)
    }

    pub fn conj(self) -> Self {
        c(self.re, -self.im)
    }

    pub fn scale(self, factor: f64) -> Self {
        c(self.re * factor, self.im * factor)
    }

    pub fn exp(self) -> Self {
        if self.re == f64::NEG_INFINITY {
            return r(0.0);
        }
        if self.im == 0.0 {
            return r(self.re.exp());
        }
        polar(self.re.exp(), self.im)
    }

    pub fn ln(self) -> Self {
        c(self.abs().ln(), self.arg())
    }

    pub fn sqrt(self) -> Self {
        if self.im == 0.0 {
            return if self.re >= 0.0 {
                r(self.re.sqrt())
            } else {
                c(0.0, (-self.re).sqrt())
            };
        }
        let size = ((self.re.abs() + self.abs()) / 2.0).sqrt();
        if self.re >= 0.0 {
            c(size, self.im / (2.0 * size))
        } else {
            c(self.im.abs() / (2.0 * size), size.copysign(self.im))
        }
    }

    /// Principal power.
    pub fn powc(self, exponent: Self) -> Self {
        if self == r(0.0) {
            return if exponent == r(0.0) { r(1.0) } else { r(0.0) };
        }
        if self.im == 0.0 && self.re > 0.0 && exponent.im == 0.0 {
            return r(self.re.powf(exponent.re));
        }
        (self.ln() * exponent).exp()
    }

    pub fn powi(self, exponent: i32) -> Self {
        let mut base = if exponent < 0 { r(1.0) / self } else { self };
        let mut left = exponent.unsigned_abs();
        let mut product = r(1.0);
        while left > 0 {
            if left & 1 == 1 {
                product = product * base;
            }
            base = base * base;
            left >>= 1;
        }
        product
    }

    pub fn is_finite(self) -> bool {
        self.re.is_finite() && self.im.is_finite()
    }

    /// Drop a component that is only rounding noise of the other one.
    pub fn without_noise(self) -> Self {
        let noise = 1e-15 * self.abs();
        c(
            if self.re.abs() <= noise { 0.0 } else { self.re },
            if self.im.abs() <= noise { 0.0 } else { self.im },
        )
    }

    /// The number as a result of a worksheet function.
    pub fn number(self) -> Result<Number, ValueError> {
        if !self.is_finite() {
            return Err(ValueError::NonFiniteResult);
        }
        Number::complex(self.re, self.im)
    }
}

impl From<Number> for C {
    fn from(value: Number) -> Self {
        c(value.re(), value.im())
    }
}

/// `radius·e^(i·angle)`.
pub(crate) fn polar(radius: f64, angle: f64) -> C {
    if radius == 0.0 {
        return r(0.0);
    }
    c(radius * angle.cos(), radius * angle.sin())
}

/// `e^(i·π·x)`, exact where a component is 0 or ±1.
pub(crate) fn cis_pi(x: f64) -> C {
    let turn = x.rem_euclid(2.0);
    match (turn * 2.0) as u8 {
        half if turn * 2.0 == f64::from(half) => match half {
            0 => r(1.0),
            1 => I,
            2 => r(-1.0),
            _ => -I,
        },
        _ => polar(1.0, turn * PI),
    }
}

impl Add for C {
    type Output = Self;
    fn add(self, other: Self) -> Self {
        c(self.re + other.re, self.im + other.im)
    }
}

impl Sub for C {
    type Output = Self;
    fn sub(self, other: Self) -> Self {
        c(self.re - other.re, self.im - other.im)
    }
}

impl Neg for C {
    type Output = Self;
    fn neg(self) -> Self {
        c(-self.re, -self.im)
    }
}

impl Mul for C {
    type Output = Self;
    fn mul(self, other: Self) -> Self {
        // A real factor must not turn an infinity into a NaN.
        if self.im == 0.0 {
            return other.scale(self.re);
        }
        if other.im == 0.0 {
            return self.scale(other.re);
        }
        c(
            self.re * other.re - self.im * other.im,
            self.re * other.im + self.im * other.re,
        )
    }
}

impl Div for C {
    type Output = Self;
    fn div(self, other: Self) -> Self {
        if other.im == 0.0 {
            return c(self.re / other.re, self.im / other.re);
        }
        if other.re.abs() >= other.im.abs() {
            let ratio = other.im / other.re;
            let size = other.re + other.im * ratio;
            c(
                (self.re + self.im * ratio) / size,
                (self.im - self.re * ratio) / size,
            )
        } else {
            let ratio = other.re / other.im;
            let size = other.re * ratio + other.im;
            c(
                (self.re * ratio + self.im) / size,
                (self.im * ratio - self.re) / size,
            )
        }
    }
}
