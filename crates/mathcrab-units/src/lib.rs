//! Dimensional analysis and unit definitions for Mathcrab.
//!
//! Every quantity carries a [`Dimension`]: the exponents of the seven SI base
//! dimensions. Values are always stored in SI base units internally; display
//! units are a presentation concern. [`lookup_unit`] resolves a linear unit
//! symbol to its SI value and dimension, while [`lookup_unit_info`] exposes the
//! scale (linear or affine) and metadata used by the core value model.
//!
//! # Affine temperature units
//! [`Quantity`] remains a linear real SI type with no offset. Absolute
//! temperature points are represented by metadata in [`UnitScale::Affine`]
//! for `°C`/`degC` and `°F`/`degF`; [`UnitScale::to_si`] and
//! [`UnitScale::from_si`] perform the point conversions. [`lookup_unit`] and
//! [`Quantity::from_unit`] keep scale-only factors for those symbols so legacy
//! delta arithmetic remains available.

use std::fmt;
use std::ops::{Div, Mul};

/// Exponents of the SI base dimensions:
/// length, mass, time, electric current, temperature, amount of substance, luminous intensity.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Dimension(pub [i8; 7]);

impl Dimension {
    /// No physical dimension.
    pub const DIMENSIONLESS: Self = Self([0; 7]);
    /// Length (metre).
    pub const LENGTH: Self = Self([1, 0, 0, 0, 0, 0, 0]);
    /// Mass (kilogram).
    pub const MASS: Self = Self([0, 1, 0, 0, 0, 0, 0]);
    /// Time (second).
    pub const TIME: Self = Self([0, 0, 1, 0, 0, 0, 0]);
    /// Electric current (ampere).
    pub const CURRENT: Self = Self([0, 0, 0, 1, 0, 0, 0]);
    /// Thermodynamic temperature (kelvin).
    pub const TEMPERATURE: Self = Self([0, 0, 0, 0, 1, 0, 0]);
    /// Amount of substance (mole).
    pub const AMOUNT: Self = Self([0, 0, 0, 0, 0, 1, 0]);
    /// Luminous intensity (candela).
    pub const LUMINOSITY: Self = Self([0, 0, 0, 0, 0, 0, 1]);

    /// True when every dimension exponent is zero.
    pub fn is_dimensionless(self) -> bool {
        self == Self::DIMENSIONLESS
    }

    /// Raise the dimension to an integer power.
    ///
    /// Exponent overflow wraps in debug builds; callers that accept arbitrary
    /// integers should use [`Dimension::checked_powi`].
    pub fn powi(self, n: i8) -> Self {
        Self(self.0.map(|e| e * n))
    }

    /// Checked component-wise addition of dimension exponents.
    ///
    /// Returns `None` if any exponent leaves the `i8` range.
    pub fn checked_mul(self, rhs: Self) -> Option<Self> {
        let mut out = [0i8; 7];
        for (slot, (a, b)) in out.iter_mut().zip(self.0.into_iter().zip(rhs.0)) {
            let sum = i32::from(a) + i32::from(b);
            *slot = i8::try_from(sum).ok()?;
        }
        Some(Self(out))
    }

    /// Checked component-wise subtraction of dimension exponents.
    ///
    /// Returns `None` if any exponent leaves the `i8` range.
    pub fn checked_div(self, rhs: Self) -> Option<Self> {
        let mut out = [0i8; 7];
        for (slot, (a, b)) in out.iter_mut().zip(self.0.into_iter().zip(rhs.0)) {
            let diff = i32::from(a) - i32::from(b);
            *slot = i8::try_from(diff).ok()?;
        }
        Some(Self(out))
    }

    /// Checked multiplication of every exponent by an integer power.
    pub fn checked_powi(self, n: i8) -> Option<Self> {
        let mut out = [0i8; 7];
        for (slot, e) in out.iter_mut().zip(self.0) {
            let product = i32::from(e) * i32::from(n);
            *slot = i8::try_from(product).ok()?;
        }
        Some(Self(out))
    }
}

// Multiplying quantities adds their dimension exponents.
#[allow(clippy::suspicious_arithmetic_impl)]
impl Mul for Dimension {
    type Output = Self;
    fn mul(self, rhs: Self) -> Self {
        let mut out = self.0;
        for (o, r) in out.iter_mut().zip(rhs.0) {
            *o += r;
        }
        Self(out)
    }
}

impl Div for Dimension {
    type Output = Self;
    fn div(self, rhs: Self) -> Self {
        self * rhs.powi(-1)
    }
}

impl fmt::Display for Dimension {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        const SYMBOLS: [&str; 7] = ["m", "kg", "s", "A", "K", "mol", "cd"];
        let parts: Vec<String> = SYMBOLS
            .iter()
            .zip(self.0)
            .filter(|(_, e)| *e != 0)
            .map(|(s, e)| {
                if e == 1 {
                    (*s).to_string()
                } else {
                    format!("{s}^{e}")
                }
            })
            .collect();
        f.write_str(&parts.join("·"))
    }
}

/// A numeric value with a physical dimension, stored in SI base units.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Quantity {
    /// Magnitude in SI base units.
    pub value: f64,
    /// Physical dimension of the quantity.
    pub dim: Dimension,
}

impl Quantity {
    /// Construct a quantity from an SI magnitude and dimension.
    pub fn new(value: f64, dim: Dimension) -> Self {
        Self { value, dim }
    }

    /// Construct a dimensionless quantity.
    pub fn scalar(value: f64) -> Self {
        Self::new(value, Dimension::DIMENSIONLESS)
    }

    /// Build a quantity from a value expressed in `symbol` units.
    ///
    /// Returns [`UnitError::UnknownUnit`] if the symbol is unknown. Affine
    /// temperature symbols use their scale-only factor here; use
    /// [`UnitScale::to_si`] for absolute temperature points.
    pub fn from_unit(value: f64, symbol: &str) -> Result<Self, UnitError> {
        let unit = lookup_unit_info(symbol).ok_or_else(|| UnitError::UnknownUnit(symbol.into()))?;
        let factor = unit.scale.scale_factor();
        Ok(Self::new(value * factor, unit.dim))
    }

    /// Express this quantity as a number in `symbol` units.
    ///
    /// Returns [`UnitError::UnknownUnit`] for an unknown symbol or
    /// [`UnitError::IncompatibleDimensions`] when the dimensions do not match.
    /// Affine temperature symbols use their scale-only factor here.
    pub fn to_unit(self, symbol: &str) -> Result<f64, UnitError> {
        let unit = lookup_unit_info(symbol).ok_or_else(|| UnitError::UnknownUnit(symbol.into()))?;
        if unit.dim != self.dim {
            return Err(UnitError::IncompatibleDimensions {
                expected: self.dim,
                found: unit.dim,
            });
        }
        Ok(self.value / unit.scale.scale_factor())
    }
}

/// Errors from looking up or converting units.
#[derive(Debug, Clone, PartialEq)]
pub enum UnitError {
    /// The unit symbol is not in the library.
    UnknownUnit(String),
    /// The source and target units have different physical dimensions.
    IncompatibleDimensions {
        /// Source dimension expected by the caller.
        expected: Dimension,
        /// Dimension of the target unit.
        found: Dimension,
    },
}

impl fmt::Display for UnitError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownUnit(symbol) => write!(f, "unknown unit: {symbol}"),
            Self::IncompatibleDimensions { expected, found } => {
                write!(
                    f,
                    "incompatible units: cannot convert {expected} to {found}"
                )
            }
        }
    }
}

impl std::error::Error for UnitError {}

/// Convert a value from one unit symbol to another using scale-only factors.
///
/// Equivalent to parsing with [`Quantity::from_unit`] and formatting with
/// [`Quantity::to_unit`].
pub fn convert(value: f64, from: &str, to: &str) -> Result<f64, UnitError> {
    Quantity::from_unit(value, from)?.to_unit(to)
}

/// How a unit symbol maps between its own scale and canonical SI base units.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum UnitScale {
    /// SI value = input * factor.
    Linear(f64),
    /// SI value = input * scale + offset (temperature points).
    Affine {
        /// Multiplicative factor converting one unit step to kelvin.
        scale: f64,
        /// Offset in kelvin applied after scaling.
        offset: f64,
    },
}

impl UnitScale {
    /// Convert a value expressed in this unit to SI base units.
    pub fn to_si(&self, x: f64) -> f64 {
        match *self {
            Self::Linear(factor) => x * factor,
            Self::Affine { scale, offset } => x * scale + offset,
        }
    }

    /// Convert an SI base value into this unit's scale.
    pub fn from_si(&self, si: f64) -> f64 {
        match *self {
            Self::Linear(factor) => si / factor,
            Self::Affine { scale, offset } => (si - offset) / scale,
        }
    }

    /// True for an affine point scale.
    pub fn is_affine(&self) -> bool {
        matches!(self, Self::Affine { .. })
    }

    /// The multiplicative factor per SI base unit (scale-only for affine).
    pub fn scale_factor(&self) -> f64 {
        match *self {
            Self::Linear(factor) => factor,
            Self::Affine { scale, .. } => scale,
        }
    }
}

/// Metadata for a resolved unit symbol.
#[derive(Debug, Clone, PartialEq)]
pub struct UnitInfo {
    /// The requested symbol (including any metric prefix).
    pub symbol: String,
    /// Physical dimension of the unit.
    pub dim: Dimension,
    /// Linear or affine conversion to SI base units.
    pub scale: UnitScale,
    /// True when the unit accepts SI metric prefixes.
    pub prefixable: bool,
}

struct UnitDef {
    symbol: &'static str,
    dim: Dimension,
    scale: UnitScale,
    prefixable: bool,
}

const fn dim(l: i8, m: i8, t: i8, i: i8, th: i8, n: i8, j: i8) -> Dimension {
    Dimension([l, m, t, i, th, n, j])
}

const UNITS: &[UnitDef] = &[
    UnitDef {
        symbol: "m",
        dim: Dimension::LENGTH,
        scale: UnitScale::Linear(1.0),
        prefixable: true,
    },
    UnitDef {
        symbol: "cm",
        dim: Dimension::LENGTH,
        scale: UnitScale::Linear(0.01),
        prefixable: false,
    },
    UnitDef {
        symbol: "mm",
        dim: Dimension::LENGTH,
        scale: UnitScale::Linear(0.001),
        prefixable: false,
    },
    UnitDef {
        symbol: "km",
        dim: Dimension::LENGTH,
        scale: UnitScale::Linear(1000.0),
        prefixable: false,
    },
    UnitDef {
        symbol: "kg",
        dim: Dimension::MASS,
        scale: UnitScale::Linear(1.0),
        prefixable: false,
    },
    UnitDef {
        symbol: "g",
        dim: Dimension::MASS,
        scale: UnitScale::Linear(0.001),
        prefixable: true,
    },
    UnitDef {
        symbol: "s",
        dim: Dimension::TIME,
        scale: UnitScale::Linear(1.0),
        prefixable: true,
    },
    UnitDef {
        symbol: "min",
        dim: Dimension::TIME,
        scale: UnitScale::Linear(60.0),
        prefixable: false,
    },
    UnitDef {
        symbol: "hr",
        dim: Dimension::TIME,
        scale: UnitScale::Linear(3600.0),
        prefixable: false,
    },
    UnitDef {
        symbol: "A",
        dim: Dimension::CURRENT,
        scale: UnitScale::Linear(1.0),
        prefixable: true,
    },
    UnitDef {
        symbol: "K",
        dim: Dimension::TEMPERATURE,
        scale: UnitScale::Linear(1.0),
        prefixable: true,
    },
    UnitDef {
        symbol: "°C",
        dim: Dimension::TEMPERATURE,
        scale: UnitScale::Affine {
            scale: 1.0,
            offset: 273.15,
        },
        prefixable: false,
    },
    UnitDef {
        symbol: "degC",
        dim: Dimension::TEMPERATURE,
        scale: UnitScale::Affine {
            scale: 1.0,
            offset: 273.15,
        },
        prefixable: false,
    },
    UnitDef {
        symbol: "°F",
        dim: Dimension::TEMPERATURE,
        scale: UnitScale::Affine {
            scale: 5.0 / 9.0,
            offset: 273.15 - 32.0 * 5.0 / 9.0,
        },
        prefixable: false,
    },
    UnitDef {
        symbol: "degF",
        dim: Dimension::TEMPERATURE,
        scale: UnitScale::Affine {
            scale: 5.0 / 9.0,
            offset: 273.15 - 32.0 * 5.0 / 9.0,
        },
        prefixable: false,
    },
    UnitDef {
        symbol: "mol",
        dim: Dimension::AMOUNT,
        scale: UnitScale::Linear(1.0),
        prefixable: true,
    },
    UnitDef {
        symbol: "cd",
        dim: Dimension::LUMINOSITY,
        scale: UnitScale::Linear(1.0),
        prefixable: true,
    },
    UnitDef {
        symbol: "N",
        dim: dim(1, 1, -2, 0, 0, 0, 0),
        scale: UnitScale::Linear(1.0),
        prefixable: true,
    },
    UnitDef {
        symbol: "Pa",
        dim: dim(-1, 1, -2, 0, 0, 0, 0),
        scale: UnitScale::Linear(1.0),
        prefixable: true,
    },
    UnitDef {
        symbol: "J",
        dim: dim(2, 1, -2, 0, 0, 0, 0),
        scale: UnitScale::Linear(1.0),
        prefixable: true,
    },
    UnitDef {
        symbol: "W",
        dim: dim(2, 1, -3, 0, 0, 0, 0),
        scale: UnitScale::Linear(1.0),
        prefixable: true,
    },
    UnitDef {
        symbol: "Hz",
        dim: dim(0, 0, -1, 0, 0, 0, 0),
        scale: UnitScale::Linear(1.0),
        prefixable: true,
    },
    UnitDef {
        symbol: "C",
        dim: dim(0, 0, 1, 1, 0, 0, 0),
        scale: UnitScale::Linear(1.0),
        prefixable: false,
    },
    UnitDef {
        symbol: "V",
        dim: dim(2, 1, -3, -1, 0, 0, 0),
        scale: UnitScale::Linear(1.0),
        prefixable: true,
    },
    UnitDef {
        symbol: "Ω",
        dim: dim(2, 1, -3, -2, 0, 0, 0),
        scale: UnitScale::Linear(1.0),
        prefixable: true,
    },
    UnitDef {
        symbol: "ohm",
        dim: dim(2, 1, -3, -2, 0, 0, 0),
        scale: UnitScale::Linear(1.0),
        prefixable: false,
    },
    UnitDef {
        symbol: "deg",
        dim: Dimension::DIMENSIONLESS,
        scale: UnitScale::Linear(std::f64::consts::PI / 180.0),
        prefixable: false,
    },
    UnitDef {
        symbol: "rad",
        dim: Dimension::DIMENSIONLESS,
        scale: UnitScale::Linear(1.0),
        prefixable: false,
    },
];

/// Look up metadata for a built-in unit symbol.
///
/// Returns `None` for unknown symbols. Affine temperature symbols report
/// [`UnitScale::Affine`]; all other units report [`UnitScale::Linear`].
pub fn lookup_unit_info(symbol: &str) -> Option<UnitInfo> {
    UNITS.iter().find(|u| u.symbol == symbol).map(|u| UnitInfo {
        symbol: u.symbol.to_string(),
        dim: u.dim,
        scale: u.scale,
        prefixable: u.prefixable,
    })
}

/// Look up a built-in unit symbol, returning its value in SI base units.
///
/// Affine temperature symbols return their scale-only factor (one degree step
/// in kelvin) for compatibility; absolute point conversion goes through
/// [`lookup_unit_info`] and [`UnitScale::to_si`].
pub fn lookup_unit(symbol: &str) -> Option<Quantity> {
    lookup_unit_info(symbol).map(|info| Quantity::new(info.scale.scale_factor(), info.dim))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn newton_is_kg_m_per_s2() {
        let n = lookup_unit("N").unwrap();
        assert_eq!(n.dim, Dimension([1, 1, -2, 0, 0, 0, 0]));
    }

    #[test]
    fn dimension_display() {
        assert_eq!(lookup_unit("N").unwrap().dim.to_string(), "m·kg·s^-2");
    }

    #[test]
    fn affine_celsius_and_fahrenheit_metadata() {
        let celsius = lookup_unit_info("°C").unwrap();
        assert_eq!(celsius.dim, Dimension::TEMPERATURE);
        assert_eq!(
            celsius.scale,
            UnitScale::Affine {
                scale: 1.0,
                offset: 273.15
            }
        );
        assert!(celsius.scale.is_affine());
        let fahrenheit = lookup_unit_info("degF").unwrap();
        assert!(fahrenheit.scale.is_affine());
        assert!((fahrenheit.scale.to_si(32.0) - 273.15).abs() < 1e-9);
        assert!((fahrenheit.scale.from_si(273.15) - 32.0).abs() < 1e-9);
        assert!((celsius.scale.to_si(20.0) - 293.15).abs() < 1e-12);
        assert!((celsius.scale.from_si(293.15) - 20.0).abs() < 1e-12);
    }

    #[test]
    fn affine_symbols_keep_scale_only_lookup() {
        let c = lookup_unit("°C").unwrap();
        assert_eq!(c.dim, Dimension::TEMPERATURE);
        assert_eq!(c.value, 1.0);
        let f = lookup_unit("°F").unwrap();
        assert!((f.value - 5.0 / 9.0).abs() < 1e-15);
        assert_eq!(
            lookup_unit("Ω").unwrap().dim,
            Dimension([2, 1, -3, -2, 0, 0, 0])
        );
        assert!((lookup_unit("deg").unwrap().value - std::f64::consts::PI / 180.0).abs() < 1e-15);
    }

    #[test]
    fn quantity_conversion_helpers_match_legacy_api() {
        assert_eq!(Quantity::from_unit(25.0, "cm").unwrap().value, 0.25);
        let q = Quantity::new(1.0, Dimension::LENGTH);
        assert!((q.to_unit("cm").unwrap() - 100.0).abs() < 1e-12);
        assert!(matches!(
            q.to_unit("s"),
            Err(UnitError::IncompatibleDimensions { .. })
        ));
        assert_eq!(convert(1.0, "m", "cm").unwrap(), 100.0);
    }

    #[test]
    fn checked_dimension_arithmetic_rejects_overflow() {
        let d = Dimension::LENGTH;
        assert_eq!(d.checked_mul(d), Some(Dimension([2, 0, 0, 0, 0, 0, 0])));
        assert_eq!(Dimension([2, 0, 0, 0, 0, 0, 0]).checked_powi(i8::MAX), None);
        let huge = Dimension([i8::MAX, 0, 0, 0, 0, 0, 0]);
        assert_eq!(huge.checked_mul(d), None);
        assert_eq!(d.checked_div(d), Some(Dimension::DIMENSIONLESS));
    }
}
