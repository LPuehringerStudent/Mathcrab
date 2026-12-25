//! Dimensional analysis and unit definitions for Mathcrab.
//!
//! Every quantity carries a [`struct@Dimension`]: the exponents of the seven SI base
//! dimensions. Values are always stored in SI base units internally; display
//! units are a presentation concern. [`lookup_unit`] resolves a unit symbol
//! (including SI-prefixed metric units) to its SI value and dimension, and
//! [`Quantity::to_unit`] / [`convert`] handle explicit unit conversion.
//! [`systems`] provides selectable worksheet unit systems (`SI`, `USCS`, `CGS`,
//! `None`, and [`CustomUnitSystem`]) via [`canonical_unit_for_dimension`].
//!
//! # Temperature units
//! [`Quantity`] is purely multiplicative (no offset), so absolute Celsius and
//! Fahrenheit symbols carry affine [`UnitScale`] metadata while
//! [`Quantity::from_unit`]/[`Quantity::to_unit`] remain scale-only factors for
//! temperature intervals. Mathcad's explicit delta symbols (`Δ°C`, `Δ°F`, and
//! their `℃`/`℉` spellings) are linear temperature units, as are Kelvin and
//! Rankine (including the Mathcad `R` alias). Converting an absolute
//! Celsius/Fahrenheit point uses [`UnitInfo::scale`]'s [`UnitScale`] affine
//! mapping (and is implemented by `mathcrab-core` for literals, `to_unit`, and
//! display).

use std::collections::HashMap;
use std::fmt;
use std::ops::{Div, Mul};
use std::sync::LazyLock;

mod compound;
pub mod systems;

pub use systems::{BaseUnitSystem, CustomUnitSystem, UnitSystem, canonical_unit_for_dimension};

/// Exponents of the SI base dimensions:
/// length, mass, time, electric current, temperature, amount of substance, luminous intensity.
///
/// Like Mathcad's dimension vectors, exponents are stored as exact multiples
/// of `1/60000`, so rational powers such as `(m^2)^0.5` or `(Pa·m^2)^0.5`
/// keep their fractional unit exponents instead of being rejected.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct Dimension {
    scaled: [i32; 7],
}

/// Resolution of dimension exponents, matching Mathcad's `Dim` vectors.
const SCALE: i32 = 60_000;
const MIN_SCALED: i32 = i8::MIN as i32 * SCALE;
const MAX_SCALED: i32 = i8::MAX as i32 * SCALE;

/// Constructs a dimension from integer base exponents.
///
/// This preserves the historical `Dimension([l, m, t, i, th, n, j])`
/// spelling while fractional exponents are created with
/// [`Dimension::checked_powf`] and [`Dimension::checked_pow_ratio`].
#[allow(non_snake_case)]
pub const fn Dimension(exponents: [i8; 7]) -> Dimension {
    let mut scaled = [0i32; 7];
    let mut index = 0;
    while index < 7 {
        scaled[index] = exponents[index] as i32 * SCALE;
        index += 1;
    }
    Dimension { scaled }
}

fn clamp_scaled(value: i64) -> i32 {
    value.clamp(i64::from(MIN_SCALED), i64::from(MAX_SCALED)) as i32
}

impl Dimension {
    pub const DIMENSIONLESS: Self = Dimension([0; 7]);
    pub const LENGTH: Self = Dimension([1, 0, 0, 0, 0, 0, 0]);
    pub const MASS: Self = Dimension([0, 1, 0, 0, 0, 0, 0]);
    pub const TIME: Self = Dimension([0, 0, 1, 0, 0, 0, 0]);
    pub const CURRENT: Self = Dimension([0, 0, 0, 1, 0, 0, 0]);
    pub const TEMPERATURE: Self = Dimension([0, 0, 0, 0, 1, 0, 0]);
    pub const AMOUNT: Self = Dimension([0, 0, 0, 0, 0, 1, 0]);
    pub const LUMINOSITY: Self = Dimension([0, 0, 0, 0, 0, 0, 1]);

    #[inline]
    pub fn is_dimensionless(self) -> bool {
        self.scaled.iter().all(|&exponent| exponent == 0)
    }

    /// Whether every base exponent is a whole number.
    pub fn is_integral(self) -> bool {
        self.integral_exponents().is_some()
    }

    /// Whole-number base exponents, or `None` when any exponent is fractional.
    pub fn integral_exponents(self) -> Option<[i8; 7]> {
        let mut out = [0i8; 7];
        for (slot, exponent) in out.iter_mut().zip(self.scaled) {
            if exponent % SCALE != 0 {
                return None;
            }
            *slot = i8::try_from(exponent / SCALE).ok()?;
        }
        Some(out)
    }

    /// Exponents in the internal Mathcad-compatible `1/60000` units.
    pub fn scaled_exponents(self) -> [i32; 7] {
        self.scaled
    }

    /// Multiplies every exponent by `n`, saturating at `i8` bounds.
    ///
    /// This infallible operator preserves the historical API for callers with
    /// known-safe exponents; use [`Self::checked_powi`] for untrusted values.
    pub fn powi(self, n: i8) -> Self {
        Self {
            scaled: self
                .scaled
                .map(|exponent| clamp_scaled(i64::from(exponent) * i64::from(n))),
        }
    }

    /// The exponents as the low seven bytes of a word, zero when dimensionless.
    ///
    /// Fractional exponents are rounded to the nearest whole value for this
    /// packed legacy representation; use [`Self::integral_exponents`] when
    /// exactness matters.
    #[inline]
    pub fn to_bits(self) -> u64 {
        let exponents = self.integral_exponents().unwrap_or_else(|| {
            self.scaled.map(|exponent| {
                let whole = (f64::from(exponent) / f64::from(SCALE)).round_ties_even();
                whole.clamp(f64::from(i8::MIN), f64::from(i8::MAX)) as i8
            })
        });
        let [a, b, c, d, e, f, g] = exponents.map(|exponent| exponent as u8);
        u64::from_le_bytes([a, b, c, d, e, f, g, 0])
    }

    /// The inverse of [`Self::to_bits`]; the highest byte is ignored.
    #[inline]
    pub fn from_bits(bits: u64) -> Self {
        let [a, b, c, d, e, f, g, _] = bits.to_le_bytes();
        Dimension([a, b, c, d, e, f, g].map(|byte| byte as i8))
    }

    /// Checked component-wise addition of dimension exponents.
    #[inline]
    pub fn checked_mul(self, rhs: Self) -> Option<Self> {
        let mut out = [0i32; 7];
        for (slot, (left, right)) in out.iter_mut().zip(self.scaled.into_iter().zip(rhs.scaled)) {
            let sum = i64::from(left) + i64::from(right);
            if sum < i64::from(MIN_SCALED) || sum > i64::from(MAX_SCALED) {
                return None;
            }
            *slot = sum as i32;
        }
        Some(Self { scaled: out })
    }

    /// Checked component-wise subtraction of dimension exponents.
    #[inline]
    pub fn checked_div(self, rhs: Self) -> Option<Self> {
        let mut out = [0i32; 7];
        for (slot, (left, right)) in out.iter_mut().zip(self.scaled.into_iter().zip(rhs.scaled)) {
            let difference = i64::from(left) - i64::from(right);
            if difference < i64::from(MIN_SCALED) || difference > i64::from(MAX_SCALED) {
                return None;
            }
            *slot = difference as i32;
        }
        Some(Self { scaled: out })
    }

    /// Checked multiplication of every exponent by an integer power.
    pub fn checked_powi(self, n: i8) -> Option<Self> {
        if n == 0 {
            return Some(Self::DIMENSIONLESS);
        }
        let mut out = [0i32; 7];
        for (slot, exponent) in out.iter_mut().zip(self.scaled) {
            let product = i64::from(exponent) * i64::from(n);
            if product < i64::from(MIN_SCALED) || product > i64::from(MAX_SCALED) {
                return None;
            }
            *slot = product as i32;
        }
        Some(Self { scaled: out })
    }

    /// Checked multiplication of every exponent by a real power.
    ///
    /// Mirrors Mathcad's `Dim.Pwr`, rounding each scaled exponent to the
    /// nearest representable `1/60000` step (ties to even).
    pub fn checked_powf(self, exponent: f64) -> Option<Self> {
        if !exponent.is_finite() {
            return None;
        }
        if exponent == 0.0 {
            return Some(Self::DIMENSIONLESS);
        }
        if exponent == 1.0 {
            return Some(self);
        }
        let mut out = [0i32; 7];
        for (slot, coordinate) in out.iter_mut().zip(self.scaled) {
            let product = f64::from(coordinate) * exponent;
            if !product.is_finite() {
                return None;
            }
            let rounded = product.round_ties_even();
            if rounded < f64::from(MIN_SCALED) || rounded > f64::from(MAX_SCALED) {
                return None;
            }
            *slot = rounded as i32;
        }
        Some(Self { scaled: out })
    }

    /// Checked multiplication of every exponent by an exact rational power.
    pub fn checked_pow_ratio(self, numerator: i128, denominator: i128) -> Option<Self> {
        if denominator == 0 {
            return None;
        }
        let exponent = numerator as f64 / denominator as f64;
        self.checked_powf(exponent)
    }
}

// Multiplying quantities adds their dimension exponents. The infallible
// operators saturate at `i8` bounds instead of panicking or wrapping; fallible
// paths use `checked_mul`/`checked_div`/`checked_powi`.
#[allow(clippy::suspicious_arithmetic_impl)]
impl Mul for Dimension {
    type Output = Self;
    fn mul(self, rhs: Self) -> Self {
        Self {
            scaled: std::array::from_fn(|i| {
                clamp_scaled(i64::from(self.scaled[i]) + i64::from(rhs.scaled[i]))
            }),
        }
    }
}

impl Div for Dimension {
    type Output = Self;
    fn div(self, rhs: Self) -> Self {
        Self {
            scaled: std::array::from_fn(|i| {
                clamp_scaled(i64::from(self.scaled[i]) - i64::from(rhs.scaled[i]))
            }),
        }
    }
}

fn format_exponent(scaled: i32) -> String {
    if scaled % SCALE == 0 {
        return (scaled / SCALE).to_string();
    }
    let text = format!("{:.6}", f64::from(scaled) / f64::from(SCALE));
    let trimmed = text.trim_end_matches('0').trim_end_matches('.');
    let trimmed = if trimmed == "-0" { "0" } else { trimmed };
    trimmed.to_string()
}

impl fmt::Display for Dimension {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        const SYMBOLS: [&str; 7] = ["m", "kg", "s", "A", "K", "mol", "cd"];
        let parts: Vec<String> = SYMBOLS
            .iter()
            .zip(self.scaled)
            .filter(|(_, e)| *e != 0)
            .map(|(s, e)| {
                if e == SCALE {
                    (*s).to_string()
                } else {
                    format!("{s}^{}", format_exponent(e))
                }
            })
            .collect();
        f.write_str(&parts.join("·"))
    }
}

/// A numeric value with a physical dimension, stored in SI base units.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Quantity {
    pub value: f64,
    pub dim: Dimension,
}

impl Quantity {
    pub fn new(value: f64, dim: Dimension) -> Self {
        Self { value, dim }
    }

    pub fn scalar(value: f64) -> Self {
        Self::new(value, Dimension::DIMENSIONLESS)
    }

    /// Build a quantity from a value expressed in `symbol` units.
    ///
    /// Returns [`UnitError::UnknownUnit`] if the symbol is unknown.
    pub fn from_unit(value: f64, symbol: &str) -> Result<Self, UnitError> {
        let unit = lookup_unit(symbol).ok_or_else(|| UnitError::UnknownUnit(symbol.into()))?;
        Ok(Self::new(value * unit.value, unit.dim))
    }

    /// Express this quantity as a number in `symbol` units.
    ///
    /// Returns [`UnitError::UnknownUnit`] for an unknown symbol or
    /// [`UnitError::IncompatibleDimensions`] when the dimensions do not match.
    pub fn to_unit(self, symbol: &str) -> Result<f64, UnitError> {
        let unit = lookup_unit(symbol).ok_or_else(|| UnitError::UnknownUnit(symbol.into()))?;
        if unit.dim != self.dim {
            return Err(UnitError::IncompatibleDimensions {
                expected: self.dim,
                found: unit.dim,
            });
        }
        Ok(self.value / unit.value)
    }
}

/// Errors from looking up or converting units.
#[derive(Debug, Clone, PartialEq)]
pub enum UnitError {
    /// The unit symbol is not in the library.
    UnknownUnit(String),
    /// The source and target units have different physical dimensions.
    IncompatibleDimensions {
        expected: Dimension,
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

/// Convert a value from one unit symbol to another.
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
    /// Human-readable name (scale-only temperature names carry a note).
    pub name: String,
    /// Value of one unit in SI base units.
    pub factor: f64,
    /// Physical dimension of the unit.
    pub dimension: Dimension,
    /// Alias of `dimension` used by the core value model.
    pub dim: Dimension,
    /// True when the unit is an affine temperature scale whose absolute
    /// conversion needs an offset (`°C`, `degC`, `°F`, `degF`); `factor` is
    /// then the scale factor per kelvin only.
    pub affine: bool,
    /// Linear or affine mapping between this unit and SI base units.
    pub scale: UnitScale,
    /// True when the unit accepts SI metric prefixes.
    pub prefixable: bool,
}

#[derive(Clone, Copy)]
struct UnitDef {
    symbol: &'static str,
    name: &'static str,
    factor: f64,
    dim: Dimension,
    prefixable: bool,
    affine: bool,
}

#[derive(Clone, Copy)]
struct PrefixDef {
    symbol: &'static str,
    name: &'static str,
    factor: f64,
}

const fn dim(l: i8, m: i8, t: i8, i: i8, th: i8, n: i8, j: i8) -> Dimension {
    Dimension([l, m, t, i, th, n, j])
}

const PREFIXES: &[PrefixDef] = &[
    PrefixDef {
        symbol: "da",
        name: "deca",
        factor: 1e1,
    },
    PrefixDef {
        symbol: "Y",
        name: "yotta",
        factor: 1e24,
    },
    PrefixDef {
        symbol: "Z",
        name: "zetta",
        factor: 1e21,
    },
    PrefixDef {
        symbol: "E",
        name: "exa",
        factor: 1e18,
    },
    PrefixDef {
        symbol: "P",
        name: "peta",
        factor: 1e15,
    },
    PrefixDef {
        symbol: "T",
        name: "tera",
        factor: 1e12,
    },
    PrefixDef {
        symbol: "G",
        name: "giga",
        factor: 1e9,
    },
    PrefixDef {
        symbol: "M",
        name: "mega",
        factor: 1e6,
    },
    PrefixDef {
        symbol: "k",
        name: "kilo",
        factor: 1e3,
    },
    PrefixDef {
        symbol: "h",
        name: "hecto",
        factor: 1e2,
    },
    PrefixDef {
        symbol: "d",
        name: "deci",
        factor: 1e-1,
    },
    PrefixDef {
        symbol: "c",
        name: "centi",
        factor: 1e-2,
    },
    PrefixDef {
        symbol: "m",
        name: "milli",
        factor: 1e-3,
    },
    PrefixDef {
        symbol: "µ",
        name: "micro",
        factor: 1e-6,
    },
    PrefixDef {
        symbol: "μ",
        name: "micro",
        factor: 1e-6,
    },
    PrefixDef {
        symbol: "u",
        name: "micro",
        factor: 1e-6,
    },
    PrefixDef {
        symbol: "n",
        name: "nano",
        factor: 1e-9,
    },
    PrefixDef {
        symbol: "p",
        name: "pico",
        factor: 1e-12,
    },
    PrefixDef {
        symbol: "f",
        name: "femto",
        factor: 1e-15,
    },
    PrefixDef {
        symbol: "a",
        name: "atto",
        factor: 1e-18,
    },
    PrefixDef {
        symbol: "z",
        name: "zepto",
        factor: 1e-21,
    },
    PrefixDef {
        symbol: "y",
        name: "yocto",
        factor: 1e-24,
    },
];

/// Standard gravity in m/s², exact.
const STANDARD_GRAVITY: f64 = 9.806_65;
/// One inch in metres, exact.
const INCH: f64 = 0.0254;
/// One foot in metres, exact.
const FOOT: f64 = 0.3048;
/// One avoirdupois ounce in kilograms, exact.
const OUNCE: f64 = 0.028_349_523_125;
/// One pound-force in newtons, exact.
const POUND_FORCE: f64 = 4.448_221_615_260_5;
/// One kip (1000 pound-force) in newtons, exact.
const KIP: f64 = 1000.0 * POUND_FORCE;
/// One US liquid gallon in cubic metres, exact.
const GALLON: f64 = 0.003_785_411_784;

const AREA: Dimension = dim(2, 0, 0, 0, 0, 0, 0);
const FREQUENCY: Dimension = dim(0, 0, -1, 0, 0, 0, 0);
const VOLUME_FLOW: Dimension = dim(3, 0, -1, 0, 0, 0, 0);
const SPEED: Dimension = dim(1, 0, -1, 0, 0, 0, 0);
const FORCE: Dimension = dim(1, 1, -2, 0, 0, 0, 0);
const FORCE_PER_LENGTH: Dimension = dim(0, 1, -2, 0, 0, 0, 0);
const FORCE_PER_VOLUME: Dimension = dim(-2, 1, -2, 0, 0, 0, 0);
const PRESSURE: Dimension = dim(-1, 1, -2, 0, 0, 0, 0);
const ENERGY: Dimension = dim(2, 1, -2, 0, 0, 0, 0);
const POWER: Dimension = dim(2, 1, -3, 0, 0, 0, 0);
const ACCELERATION: Dimension = dim(1, 0, -2, 0, 0, 0, 0);
const PERMEABILITY: Dimension = dim(1, 1, -2, -2, 0, 0, 0);
const PERMITTIVITY: Dimension = dim(-3, -1, 4, 2, 0, 0, 0);

/// A linear unit that takes no metric prefix.
const fn linear(symbol: &'static str, name: &'static str, factor: f64, dim: Dimension) -> UnitDef {
    UnitDef {
        symbol,
        name,
        factor,
        dim,
        prefixable: false,
        affine: false,
    }
}

/// The gram with a metric prefix (`mg`, `kg`). On its own, `g` is standard
/// gravity as in Mathcad and the gram is `gm`.
const PREFIXED_GRAM: UnitDef = UnitDef {
    symbol: "g",
    name: "gram",
    factor: 1e-3,
    dim: Dimension::MASS,
    prefixable: true,
    affine: false,
};

const UNITS: &[UnitDef] = &[
    // --- SI base units -------------------------------------------------
    UnitDef {
        symbol: "m",
        name: "metre",
        factor: 1.0,
        dim: Dimension::LENGTH,
        prefixable: true,
        affine: false,
    },
    UnitDef {
        symbol: "kg",
        name: "kilogram",
        factor: 1.0,
        dim: Dimension::MASS,
        prefixable: false,
        affine: false,
    },
    UnitDef {
        symbol: "s",
        name: "second",
        factor: 1.0,
        dim: Dimension::TIME,
        prefixable: true,
        affine: false,
    },
    UnitDef {
        symbol: "A",
        name: "ampere",
        factor: 1.0,
        dim: Dimension::CURRENT,
        prefixable: true,
        affine: false,
    },
    UnitDef {
        symbol: "K",
        name: "kelvin",
        factor: 1.0,
        dim: Dimension::TEMPERATURE,
        prefixable: true,
        affine: false,
    },
    UnitDef {
        symbol: "mol",
        name: "mole",
        factor: 1.0,
        dim: Dimension::AMOUNT,
        prefixable: true,
        affine: false,
    },
    UnitDef {
        symbol: "cd",
        name: "candela",
        factor: 1.0,
        dim: Dimension::LUMINOSITY,
        prefixable: true,
        affine: false,
    },
    // --- SI derived units ---------------------------------------------
    UnitDef {
        symbol: "Hz",
        name: "hertz",
        factor: 1.0,
        dim: dim(0, 0, -1, 0, 0, 0, 0),
        prefixable: true,
        affine: false,
    },
    UnitDef {
        symbol: "N",
        name: "newton",
        factor: 1.0,
        dim: dim(1, 1, -2, 0, 0, 0, 0),
        prefixable: true,
        affine: false,
    },
    UnitDef {
        symbol: "Pa",
        name: "pascal",
        factor: 1.0,
        dim: dim(-1, 1, -2, 0, 0, 0, 0),
        prefixable: true,
        affine: false,
    },
    UnitDef {
        symbol: "J",
        name: "joule",
        factor: 1.0,
        dim: dim(2, 1, -2, 0, 0, 0, 0),
        prefixable: true,
        affine: false,
    },
    UnitDef {
        symbol: "W",
        name: "watt",
        factor: 1.0,
        dim: dim(2, 1, -3, 0, 0, 0, 0),
        prefixable: true,
        affine: false,
    },
    UnitDef {
        symbol: "C",
        name: "coulomb",
        factor: 1.0,
        dim: dim(0, 0, 1, 1, 0, 0, 0),
        prefixable: true,
        affine: false,
    },
    UnitDef {
        symbol: "V",
        name: "volt",
        factor: 1.0,
        dim: dim(2, 1, -3, -1, 0, 0, 0),
        prefixable: true,
        affine: false,
    },
    UnitDef {
        symbol: "F",
        name: "farad",
        factor: 1.0,
        dim: dim(-2, -1, 4, 2, 0, 0, 0),
        prefixable: true,
        affine: false,
    },
    UnitDef {
        symbol: "Ω",
        name: "ohm",
        factor: 1.0,
        dim: dim(2, 1, -3, -2, 0, 0, 0),
        prefixable: true,
        affine: false,
    },
    UnitDef {
        symbol: "ohm",
        name: "ohm",
        factor: 1.0,
        dim: dim(2, 1, -3, -2, 0, 0, 0),
        prefixable: true,
        affine: false,
    },
    UnitDef {
        symbol: "S",
        name: "siemens",
        factor: 1.0,
        dim: dim(-2, -1, 3, 2, 0, 0, 0),
        prefixable: true,
        affine: false,
    },
    UnitDef {
        symbol: "Wb",
        name: "weber",
        factor: 1.0,
        dim: dim(2, 1, -2, -1, 0, 0, 0),
        prefixable: true,
        affine: false,
    },
    UnitDef {
        symbol: "T",
        name: "tesla",
        factor: 1.0,
        dim: dim(0, 1, -2, -1, 0, 0, 0),
        prefixable: true,
        affine: false,
    },
    UnitDef {
        symbol: "H",
        name: "henry",
        factor: 1.0,
        dim: dim(2, 1, -2, -2, 0, 0, 0),
        prefixable: true,
        affine: false,
    },
    UnitDef {
        symbol: "lm",
        name: "lumen",
        factor: 1.0,
        dim: Dimension::LUMINOSITY,
        prefixable: true,
        affine: false,
    },
    UnitDef {
        symbol: "lx",
        name: "lux",
        factor: 1.0,
        dim: dim(-2, 0, 0, 0, 0, 0, 1),
        prefixable: true,
        affine: false,
    },
    UnitDef {
        symbol: "Bq",
        name: "becquerel",
        factor: 1.0,
        dim: dim(0, 0, -1, 0, 0, 0, 0),
        prefixable: true,
        affine: false,
    },
    UnitDef {
        symbol: "Gy",
        name: "gray",
        factor: 1.0,
        dim: dim(2, 0, -2, 0, 0, 0, 0),
        prefixable: true,
        affine: false,
    },
    UnitDef {
        symbol: "Sv",
        name: "sievert",
        factor: 1.0,
        dim: dim(2, 0, -2, 0, 0, 0, 0),
        prefixable: true,
        affine: false,
    },
    UnitDef {
        symbol: "kat",
        name: "katal",
        factor: 1.0,
        dim: dim(0, 0, -1, 0, 0, 1, 0),
        prefixable: true,
        affine: false,
    },
    UnitDef {
        symbol: "L",
        name: "litre",
        factor: 1e-3,
        dim: dim(3, 0, 0, 0, 0, 0, 0),
        prefixable: true,
        affine: false,
    },
    UnitDef {
        symbol: "l",
        name: "litre",
        factor: 1e-3,
        dim: dim(3, 0, 0, 0, 0, 0, 0),
        prefixable: true,
        affine: false,
    },
    UnitDef {
        symbol: "bar",
        name: "bar",
        factor: 1e5,
        dim: dim(-1, 1, -2, 0, 0, 0, 0),
        prefixable: true,
        affine: false,
    },
    // --- time and angle ----------------------------------------------
    UnitDef {
        symbol: "min",
        name: "minute",
        factor: 60.0,
        dim: Dimension::TIME,
        prefixable: false,
        affine: false,
    },
    UnitDef {
        symbol: "hr",
        name: "hour",
        factor: 3600.0,
        dim: Dimension::TIME,
        prefixable: false,
        affine: false,
    },
    UnitDef {
        symbol: "rad",
        name: "radian",
        factor: 1.0,
        dim: Dimension::DIMENSIONLESS,
        prefixable: true,
        affine: false,
    },
    UnitDef {
        symbol: "sr",
        name: "steradian",
        factor: 1.0,
        dim: Dimension::DIMENSIONLESS,
        prefixable: true,
        affine: false,
    },
    UnitDef {
        symbol: "deg",
        name: "degree",
        factor: std::f64::consts::PI / 180.0,
        dim: Dimension::DIMENSIONLESS,
        prefixable: false,
        affine: false,
    },
    UnitDef {
        symbol: "°",
        name: "degree",
        factor: std::f64::consts::PI / 180.0,
        dim: Dimension::DIMENSIONLESS,
        prefixable: false,
        affine: false,
    },
    UnitDef {
        symbol: "grad",
        name: "gradian",
        factor: std::f64::consts::PI / 200.0,
        dim: Dimension::DIMENSIONLESS,
        prefixable: false,
        affine: false,
    },
    UnitDef {
        symbol: "rev",
        name: "revolution",
        factor: std::f64::consts::TAU,
        dim: Dimension::DIMENSIONLESS,
        prefixable: false,
        affine: false,
    },
    UnitDef {
        symbol: "%",
        name: "percent",
        factor: 0.01,
        dim: Dimension::DIMENSIONLESS,
        prefixable: false,
        affine: false,
    },
    // --- imperial / US customary -------------------------------------
    UnitDef {
        symbol: "in",
        name: "inch",
        factor: 0.0254,
        dim: Dimension::LENGTH,
        prefixable: false,
        affine: false,
    },
    UnitDef {
        symbol: "ft",
        name: "foot",
        factor: 0.3048,
        dim: Dimension::LENGTH,
        prefixable: false,
        affine: false,
    },
    UnitDef {
        symbol: "yd",
        name: "yard",
        factor: 0.9144,
        dim: Dimension::LENGTH,
        prefixable: false,
        affine: false,
    },
    UnitDef {
        symbol: "mi",
        name: "mile",
        factor: 1609.344,
        dim: Dimension::LENGTH,
        prefixable: false,
        affine: false,
    },
    UnitDef {
        symbol: "nmi",
        name: "nautical mile",
        factor: 1852.0,
        dim: Dimension::LENGTH,
        prefixable: false,
        affine: false,
    },
    UnitDef {
        symbol: "lb",
        name: "pound mass",
        factor: 0.45359237,
        dim: Dimension::MASS,
        prefixable: false,
        affine: false,
    },
    UnitDef {
        symbol: "lbm",
        name: "pound mass",
        factor: 0.45359237,
        dim: Dimension::MASS,
        prefixable: false,
        affine: false,
    },
    UnitDef {
        symbol: "oz",
        name: "ounce",
        factor: 0.45359237 / 16.0,
        dim: Dimension::MASS,
        prefixable: false,
        affine: false,
    },
    UnitDef {
        symbol: "slug",
        name: "slug",
        factor: 14.593_902_937_206_4,
        dim: Dimension::MASS,
        prefixable: false,
        affine: false,
    },
    UnitDef {
        symbol: "ton",
        name: "short ton",
        factor: 907.18474,
        dim: Dimension::MASS,
        prefixable: false,
        affine: false,
    },
    UnitDef {
        symbol: "tonne",
        name: "metric tonne",
        factor: 1000.0,
        dim: Dimension::MASS,
        prefixable: false,
        affine: false,
    },
    UnitDef {
        symbol: "lbf",
        name: "pound-force",
        factor: 4.448_221_615_260_5,
        dim: dim(1, 1, -2, 0, 0, 0, 0),
        prefixable: false,
        affine: false,
    },
    UnitDef {
        symbol: "psi",
        name: "pound per square inch",
        factor: 4.448_221_615_260_5 / (0.0254 * 0.0254),
        dim: dim(-1, 1, -2, 0, 0, 0, 0),
        prefixable: false,
        affine: false,
    },
    UnitDef {
        symbol: "psf",
        name: "pound per square foot",
        factor: 47.880_258_980_335_84,
        dim: dim(-1, 1, -2, 0, 0, 0, 0),
        prefixable: false,
        affine: false,
    },
    UnitDef {
        symbol: "BTU",
        name: "British thermal unit",
        factor: 1_055.055_852_62,
        dim: dim(2, 1, -2, 0, 0, 0, 0),
        prefixable: false,
        affine: false,
    },
    UnitDef {
        symbol: "hp",
        name: "horsepower",
        factor: 550.0 * 0.3048 * 4.448_221_615_260_5,
        dim: dim(2, 1, -3, 0, 0, 0, 0),
        prefixable: false,
        affine: false,
    },
    UnitDef {
        symbol: "gal",
        name: "US liquid gallon",
        factor: 0.003_785_411_784,
        dim: dim(3, 0, 0, 0, 0, 0, 0),
        prefixable: false,
        affine: false,
    },
    UnitDef {
        symbol: "fl_oz",
        name: "US fluid ounce",
        factor: 0.003_785_411_784 / 128.0,
        dim: dim(3, 0, 0, 0, 0, 0, 0),
        prefixable: false,
        affine: false,
    },
    // Absolute temperature scales carry affine metadata (Quantity helpers stay scale-only).
    UnitDef {
        symbol: "degC",
        name: "degree Celsius",
        factor: 1.0,
        dim: Dimension::TEMPERATURE,
        prefixable: false,
        affine: true,
    },
    UnitDef {
        symbol: "°C",
        name: "degree Celsius",
        factor: 1.0,
        dim: Dimension::TEMPERATURE,
        prefixable: false,
        affine: true,
    },
    UnitDef {
        symbol: "℃",
        name: "degree Celsius",
        factor: 1.0,
        dim: Dimension::TEMPERATURE,
        prefixable: false,
        affine: true,
    },
    UnitDef {
        symbol: "degF",
        name: "degree Fahrenheit",
        factor: 5.0 / 9.0,
        dim: Dimension::TEMPERATURE,
        prefixable: false,
        affine: true,
    },
    UnitDef {
        symbol: "°F",
        name: "degree Fahrenheit",
        factor: 5.0 / 9.0,
        dim: Dimension::TEMPERATURE,
        prefixable: false,
        affine: true,
    },
    UnitDef {
        symbol: "℉",
        name: "degree Fahrenheit",
        factor: 5.0 / 9.0,
        dim: Dimension::TEMPERATURE,
        prefixable: false,
        affine: true,
    },
    // Mathcad explicit temperature-interval symbols are linear scales.
    UnitDef {
        symbol: "Δ°C",
        name: "degree Celsius (temperature difference)",
        factor: 1.0,
        dim: Dimension::TEMPERATURE,
        prefixable: false,
        affine: false,
    },
    UnitDef {
        symbol: "Δ℃",
        name: "degree Celsius (temperature difference)",
        factor: 1.0,
        dim: Dimension::TEMPERATURE,
        prefixable: false,
        affine: false,
    },
    UnitDef {
        symbol: "Δ°F",
        name: "degree Fahrenheit (temperature difference)",
        factor: 5.0 / 9.0,
        dim: Dimension::TEMPERATURE,
        prefixable: false,
        affine: false,
    },
    UnitDef {
        symbol: "Δ℉",
        name: "degree Fahrenheit (temperature difference)",
        factor: 5.0 / 9.0,
        dim: Dimension::TEMPERATURE,
        prefixable: false,
        affine: false,
    },
    UnitDef {
        symbol: "degR",
        name: "degree Rankine",
        factor: 5.0 / 9.0,
        dim: Dimension::TEMPERATURE,
        prefixable: false,
        affine: false,
    },
    UnitDef {
        symbol: "°R",
        name: "degree Rankine",
        factor: 5.0 / 9.0,
        dim: Dimension::TEMPERATURE,
        prefixable: false,
        affine: false,
    },
    UnitDef {
        symbol: "R",
        name: "degree Rankine",
        factor: 5.0 / 9.0,
        dim: Dimension::TEMPERATURE,
        prefixable: false,
        affine: false,
    },
    // --- Additional reference catalogue units (mcdstaticunitsystem) ----
    UnitDef {
        symbol: "day",
        name: "day",
        factor: 86_400.0,
        dim: Dimension::TIME,
        prefixable: false,
        affine: false,
    },
    UnitDef {
        symbol: "yr",
        name: "year",
        factor: 31_556_925.974_7,
        dim: Dimension::TIME,
        prefixable: false,
        affine: false,
    },
    UnitDef {
        symbol: "atm",
        name: "standard atmosphere",
        factor: 101_325.0,
        dim: dim(-1, 1, -2, 0, 0, 0, 0),
        prefixable: false,
        affine: false,
    },
    UnitDef {
        symbol: "torr",
        name: "torr",
        factor: 101_325.0 / 760.0,
        dim: dim(-1, 1, -2, 0, 0, 0, 0),
        prefixable: false,
        affine: false,
    },
    UnitDef {
        symbol: "knot",
        name: "knot",
        factor: 1852.0 / 3600.0,
        dim: dim(1, 0, -1, 0, 0, 0, 0),
        prefixable: false,
        affine: false,
    },
    UnitDef {
        symbol: "acre",
        name: "acre",
        factor: 4_046.856_422_4,
        dim: dim(2, 0, 0, 0, 0, 0, 0),
        prefixable: false,
        affine: false,
    },
    UnitDef {
        symbol: "hectare",
        name: "hectare",
        factor: 10_000.0,
        dim: dim(2, 0, 0, 0, 0, 0, 0),
        prefixable: false,
        affine: false,
    },
    UnitDef {
        symbol: "cal",
        name: "calorie",
        factor: 4.1868,
        dim: dim(2, 1, -2, 0, 0, 0, 0),
        prefixable: false,
        affine: false,
    },
    UnitDef {
        symbol: "kcal",
        name: "kilocalorie",
        factor: 4_186.8,
        dim: dim(2, 1, -2, 0, 0, 0, 0),
        prefixable: false,
        affine: false,
    },
    UnitDef {
        symbol: "mil",
        name: "mil",
        factor: 0.001 * 0.0254,
        dim: Dimension::LENGTH,
        prefixable: false,
        affine: false,
    },
    UnitDef {
        symbol: "micron",
        name: "micron",
        factor: 1e-6,
        dim: Dimension::LENGTH,
        prefixable: false,
        affine: false,
    },
    UnitDef {
        symbol: "bohr",
        name: "bohr radius",
        factor: 5.291_772_108e-11,
        dim: Dimension::LENGTH,
        prefixable: false,
        affine: false,
    },
    UnitDef {
        symbol: "rpm",
        name: "revolutions per minute",
        factor: std::f64::consts::TAU / 60.0,
        dim: dim(0, 0, -1, 0, 0, 0, 0),
        prefixable: false,
        affine: false,
    },
    UnitDef {
        symbol: "mph",
        name: "mile per hour",
        factor: 1609.344 / 3600.0,
        dim: dim(1, 0, -1, 0, 0, 0, 0),
        prefixable: false,
        affine: false,
    },
    UnitDef {
        symbol: "kph",
        name: "kilometre per hour",
        factor: 1000.0 / 3600.0,
        dim: dim(1, 0, -1, 0, 0, 0, 0),
        prefixable: false,
        affine: false,
    },
    UnitDef {
        symbol: "ksi",
        name: "kip per square inch",
        factor: 1000.0 * 4.448_221_615_260_5 / (0.0254 * 0.0254),
        dim: dim(-1, 1, -2, 0, 0, 0, 0),
        prefixable: false,
        affine: false,
    },
    UnitDef {
        symbol: "galUK",
        name: "imperial gallon",
        factor: 4.546_09e-3,
        dim: dim(3, 0, 0, 0, 0, 0, 0),
        prefixable: false,
        affine: false,
    },
    UnitDef {
        symbol: "dpi",
        name: "dots per inch",
        factor: 1.0 / 0.0254,
        dim: dim(-1, 0, 0, 0, 0, 0, 0),
        prefixable: false,
        affine: false,
    },
    // --- CGS -----------------------------------------------------------
    UnitDef {
        symbol: "dyn",
        name: "dyne",
        factor: 1e-5,
        dim: dim(1, 1, -2, 0, 0, 0, 0),
        prefixable: false,
        affine: false,
    },
    UnitDef {
        symbol: "erg",
        name: "erg",
        factor: 1e-7,
        dim: dim(2, 1, -2, 0, 0, 0, 0),
        prefixable: false,
        affine: false,
    },
    UnitDef {
        symbol: "Gal",
        name: "galileo",
        factor: 0.01,
        dim: dim(1, 0, -2, 0, 0, 0, 0),
        prefixable: false,
        affine: false,
    },
    UnitDef {
        symbol: "Ba",
        name: "barye",
        factor: 0.1,
        dim: dim(-1, 1, -2, 0, 0, 0, 0),
        prefixable: false,
        affine: false,
    },
    UnitDef {
        symbol: "P",
        name: "poise",
        factor: 0.1,
        dim: dim(-1, 1, -1, 0, 0, 0, 0),
        prefixable: true,
        affine: false,
    },
    UnitDef {
        symbol: "St",
        name: "stokes",
        factor: 1e-4,
        dim: dim(2, 0, -1, 0, 0, 0, 0),
        prefixable: true,
        affine: false,
    },
    // --- Length and area -------------------------------------------------
    linear("Angstrom", "angstrom", 1e-10, Dimension::LENGTH),
    linear("a₀", "Bohr radius", 5.291_772_108e-11, Dimension::LENGTH),
    linear("cubit", "cubit", 18.0 * INCH, Dimension::LENGTH),
    linear("furlong", "furlong", 660.0 * FOOT, Dimension::LENGTH),
    linear("Smoot", "smoot", 67.0 * INCH, Dimension::LENGTH),
    linear("barn", "barn", 1e-28, AREA),
    // --- Angle and Mathcad's prefixes with a capital K -------------------
    linear(
        "arcmin",
        "minute of arc",
        std::f64::consts::PI / 10_800.0,
        Dimension::DIMENSIONLESS,
    ),
    linear(
        "arcsec",
        "second of arc",
        std::f64::consts::PI / 648_000.0,
        Dimension::DIMENSIONLESS,
    ),
    linear("KA", "kiloampere", 1e3, Dimension::CURRENT),
    linear("KHz", "kilohertz", 1e3, FREQUENCY),
    linear("KV", "kilovolt", 1e3, dim(2, 1, -3, -1, 0, 0, 0)),
    linear("KΩ", "kiloohm", 1e3, dim(2, 1, -3, -2, 0, 0, 0)),
    // --- Mass, time, frequency, amount and money -------------------------
    linear("gm", "gram", 1e-3, Dimension::MASS),
    linear("fortnight", "fortnight", 14.0 * 86_400.0, Dimension::TIME),
    linear("Hza", "angular hertz", std::f64::consts::TAU, FREQUENCY),
    linear("katal", "katal", 1.0, dim(0, 0, -1, 0, 0, 1, 0)),
    // `Dimension` has no money axis, so currency is a plain count, like `rad`.
    linear("¤", "base currency", 1.0, Dimension::DIMENSIONLESS),
    // --- Mixed formats: the scale of their leading field -----------------
    linear(
        "DMS",
        "degrees, minutes, seconds",
        std::f64::consts::PI / 180.0,
        Dimension::DIMENSIONLESS,
    ),
    linear("FIF", "feet, inches, fractions", FOOT, Dimension::LENGTH),
    linear("hhmmss", "hours, minutes, seconds", 3600.0, Dimension::TIME),
    // --- Force and force per length, area or volume ----------------------
    linear("dyne", "dyne", 1e-5, FORCE),
    linear("kgf", "kilogram-force", STANDARD_GRAVITY, FORCE),
    linear(
        "tonnef",
        "metric tonne-force",
        1000.0 * STANDARD_GRAVITY,
        FORCE,
    ),
    linear("kip", "kip", KIP, FORCE),
    linear("ozf", "ounce-force", STANDARD_GRAVITY * OUNCE, FORCE),
    linear("tonf", "short ton-force", 2000.0 * POUND_FORCE, FORCE),
    linear(
        "plf",
        "pound per linear foot",
        POUND_FORCE / FOOT,
        FORCE_PER_LENGTH,
    ),
    linear("klf", "kip per linear foot", KIP / FOOT, FORCE_PER_LENGTH),
    linear("kpi", "kip per linear inch", KIP / INCH, FORCE_PER_LENGTH),
    linear(
        "pcf",
        "pound per cubic foot",
        POUND_FORCE / (FOOT * FOOT * FOOT),
        FORCE_PER_VOLUME,
    ),
    linear(
        "pci",
        "pound per cubic inch",
        POUND_FORCE / (INCH * INCH * INCH),
        FORCE_PER_VOLUME,
    ),
    linear("ksf", "kip per square foot", KIP / (FOOT * FOOT), PRESSURE),
    linear("in_Hg", "inch of mercury", 3386.38, PRESSURE),
    // --- Energy and torque -----------------------------------------------
    linear("Btu", "British thermal unit", 1_055.055_852_62, ENERGY),
    linear("BTU15", "British thermal unit (15 °C)", 1054.8, ENERGY),
    linear("CBTU", "British thermal unit (Canadian)", 1054.615, ENERGY),
    linear("IBTU", "British thermal unit (ISO)", 1054.5, ENERGY),
    linear("mBTU", "British thermal unit (mean)", 1055.87, ENERGY),
    linear(
        "tBTU",
        "British thermal unit (thermochemical)",
        1054.35,
        ENERGY,
    ),
    linear("cal15", "calorie (15 °C)", 4.1858, ENERGY),
    linear("cal20", "calorie (20 °C)", 4.1819, ENERGY),
    linear("dcal", "dietary calorie", 4185.5, ENERGY),
    linear("mcal", "calorie (mean)", 4.190_02, ENERGY),
    linear("tcal", "calorie (thermochemical)", 4.184, ENERGY),
    linear("ft·kip", "foot kip", FOOT * KIP, ENERGY),
    linear("in·kip", "inch kip", INCH * KIP, ENERGY),
    linear("in·lbf", "inch pound-force", INCH * POUND_FORCE, ENERGY),
    linear(
        "in·ozf",
        "inch ounce-force",
        INCH * STANDARD_GRAVITY * OUNCE,
        ENERGY,
    ),
    // --- Power -------------------------------------------------------------
    linear("bhp", "boiler horsepower", 9809.5, POWER),
    linear("ehp", "electric horsepower", 746.0, POWER),
    linear("hhp", "water horsepower", 746.043, POWER),
    linear("hpUK", "UK horsepower", 745.7, POWER),
    linear("mhp", "metric horsepower", 735.498_75, POWER),
    // --- Volume flow ---------------------------------------------------------
    linear("gpm", "gallon per minute", GALLON / 60.0, VOLUME_FLOW),
    linear(
        "cfm",
        "cubic foot per minute",
        FOOT * FOOT * FOOT / 60.0,
        VOLUME_FLOW,
    ),
    linear(
        "mgd",
        "million gallons per day",
        1e6 * GALLON / 86_400.0,
        VOLUME_FLOW,
    ),
    // --- Viscosity -------------------------------------------------------------
    linear("poise", "poise", 0.1, dim(-1, 1, -1, 0, 0, 0, 0)),
    linear("stokes", "stokes", 1e-4, dim(2, 0, -1, 0, 0, 0, 0)),
    // --- Electromagnetic units and natural constants used as units ---------
    linear("G", "gauss", 1e-4, dim(0, 1, -2, -1, 0, 0, 0)),
    linear(
        "Oe",
        "oersted",
        1000.0 / (4.0 * std::f64::consts::PI),
        dim(-1, 0, 0, 1, 0, 0, 0),
    ),
    linear("g", "standard gravity", STANDARD_GRAVITY, ACCELERATION),
    linear("c", "speed of light", SPEED_OF_LIGHT, SPEED),
    linear(
        "μ₀",
        "vacuum permeability",
        VACUUM_PERMEABILITY,
        PERMEABILITY,
    ),
    linear(
        "ε₀",
        "vacuum permittivity",
        VACUUM_PERMITTIVITY,
        PERMITTIVITY,
    ),
];

/// Speed of light in vacuum in m/s, exact.
const SPEED_OF_LIGHT: f64 = 299_792_458.0;
/// Vacuum permeability in H/m (CODATA 2022).
const VACUUM_PERMEABILITY: f64 = 1.256_637_061_27e-6;
/// Vacuum permittivity in F/m (CODATA 2022).
const VACUUM_PERMITTIVITY: f64 = 8.854_187_818_8e-12;

/// A physical constant that evaluates to its SI value.
///
/// Constants are not units: results are never displayed in terms of them. The
/// speed of light, `μ₀` and `ε₀` are in both tables, so they can also be named
/// as a target unit.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PhysicalConstant {
    /// Name used in a worksheet, with `_` marking a literal subscript.
    pub symbol: &'static str,
    /// Human-readable name.
    pub name: &'static str,
    /// Value in SI base units.
    pub value: f64,
    /// Physical dimension.
    pub dim: Dimension,
}

const fn constant(
    symbol: &'static str,
    name: &'static str,
    value: f64,
    dim: Dimension,
) -> PhysicalConstant {
    PhysicalConstant {
        symbol,
        name,
        value,
        dim,
    }
}

const CONSTANTS: &[PhysicalConstant] = &[
    constant("g", "standard gravity", STANDARD_GRAVITY, ACCELERATION),
    constant("c", "speed of light", SPEED_OF_LIGHT, SPEED),
    constant(
        "h",
        "Planck constant",
        6.626_070_15e-34,
        dim(2, 1, -1, 0, 0, 0, 0),
    ),
    constant(
        "k",
        "Boltzmann constant",
        1.380_649e-23,
        dim(2, 1, -2, 0, -1, 0, 0),
    ),
    constant(
        "R_gas",
        "molar gas constant",
        8.314_462_618,
        dim(2, 1, -2, 0, -1, -1, 0),
    ),
    constant(
        "α",
        "fine-structure constant",
        0.007_297_352_564_3,
        Dimension::DIMENSIONLESS,
    ),
    constant(
        "ℏ",
        "reduced Planck constant",
        1.054_571_817e-34,
        dim(2, 1, -1, 0, 0, 0, 0),
    ),
    constant(
        "e_c",
        "elementary charge",
        1.602_176_634e-19,
        dim(0, 0, 1, 1, 0, 0, 0),
    ),
    constant(
        "μ_0",
        "vacuum permeability",
        VACUUM_PERMEABILITY,
        PERMEABILITY,
    ),
    constant(
        "ε_0",
        "vacuum permittivity",
        VACUUM_PERMITTIVITY,
        PERMITTIVITY,
    ),
    constant(
        "m_u",
        "atomic mass unit",
        1.660_539_068_92e-27,
        Dimension::MASS,
    ),
    constant(
        "N_A",
        "Avogadro constant",
        6.022_140_76e23,
        dim(0, 0, 0, 0, 0, -1, 0),
    ),
    constant(
        "σ",
        "Stefan–Boltzmann constant",
        5.670_374_419e-8,
        dim(0, 1, -3, 0, -4, 0, 0),
    ),
    constant(
        "R_∞",
        "Rydberg constant",
        10_973_731.568_157,
        dim(-1, 0, 0, 0, 0, 0, 0),
    ),
    constant(
        "Φ_0",
        "magnetic flux quantum",
        2.067_833_848e-15,
        dim(2, 1, -2, -1, 0, 0, 0),
    ),
];

/// Other spellings of units and constants: `(alias, table symbol)`.
///
/// `μ` (Greek letter) and `µ` (micro sign) look the same, so both are accepted.
const ALIASES: &[(&str, &str)] = &[
    // Flat spellings of literal subscripts produced when rich text or
    // plain-text import drops a subscript marker (`N.A` -> `NA`).
    ("NA", "N_A"),
    ("ec", "e_c"),
    ("R_", "R_∞"),
    ("R∞", "R_∞"),
    ("a_0", "a₀"),
    ("μ_0", "μ₀"),
    ("µ_0", "μ₀"),
    ("µ₀", "μ₀"),
    ("ε_0", "ε₀"),
    ("μ₀", "μ_0"),
    ("µ₀", "μ_0"),
    ("µ_0", "μ_0"),
    ("ε₀", "ε_0"),
    ("Φ₀", "Φ_0"),
    // Units that Mathcad also writes out.
    ("mole", "mol"),
    ("weber", "Wb"),
    ("watt", "W"),
    ("volt", "V"),
    ("tesla", "T"),
    ("siemens", "S"),
    ("mho", "S"),
    ("sec", "s"),
    ("oersted", "Oe"),
    ("newton", "N"),
    ("mile", "mi"),
    ("liter", "L"),
    ("joule", "J"),
    ("henry", "H"),
    ("gauss", "G"),
    ("farad", "F"),
    ("coul", "C"),
    ("amp", "A"),
];

/// Mathcad's dotted literal subscripts and the names they stand for here.
const DOTTED_NAMES: &[(&str, &str)] = &[
    ("N.A", "N_A"),
    ("R.gas", "R_gas"),
    ("a.0", "a_0"),
    ("e.c", "e_c"),
    ("m.u", "m_u"),
    ("ε.0", "ε_0"),
    ("μ.0", "μ_0"),
    ("µ.0", "μ_0"),
    ("Φ.0", "Φ_0"),
    ("R.∞", "R_∞"),
];

/// Constant definitions keyed by symbol and alias.
static CONSTANT_INDEX: LazyLock<HashMap<&'static str, &'static PhysicalConstant>> =
    LazyLock::new(|| {
        let mut index: HashMap<_, _> = CONSTANTS.iter().map(|c| (c.symbol, c)).collect();
        for (alias, symbol) in ALIASES {
            if let Some(&constant) = index.get(symbol) {
                index.entry(alias).or_insert(constant);
            }
        }
        index
    });

/// Look up a physical constant by symbol, for example `N_A` or `ℏ`.
pub fn lookup_constant(symbol: &str) -> Option<&'static PhysicalConstant> {
    CONSTANT_INDEX.get(symbol).copied()
}

/// All built-in physical constants.
pub fn physical_constants() -> &'static [PhysicalConstant] {
    CONSTANTS
}

/// Resolve Mathcad's dotted spelling of a built-in constant (`N.A`, `μ.0`) to
/// the identifier used here (`N_A`, `μ_0`).
pub fn dotted_constant_name(name: &str) -> Option<&'static str> {
    DOTTED_NAMES
        .iter()
        .find_map(|&(dotted, symbol)| (dotted == name).then_some(symbol))
}

/// Unit definitions keyed by exact symbol; earlier table entries win.
static UNIT_INDEX: LazyLock<HashMap<&'static str, &'static UnitDef>> = LazyLock::new(|| {
    let mut index = HashMap::with_capacity(UNITS.len());
    for unit in UNITS {
        index.entry(unit.symbol).or_insert(unit);
    }
    for (alias, symbol) in ALIASES {
        if let Some(&unit) = index.get(symbol) {
            index.entry(alias).or_insert(unit);
        }
    }
    index
});

fn find_base(symbol: &str) -> Option<&'static UnitDef> {
    UNIT_INDEX.get(symbol).copied()
}

fn affine_scale(unit: &UnitDef, symbol: &str) -> UnitScale {
    if !unit.affine {
        return UnitScale::Linear(unit.factor);
    }
    let offset = if symbol == "degC" || symbol == "°C" || symbol == "℃" {
        273.15
    } else {
        273.15 - 32.0 * 5.0 / 9.0
    };
    UnitScale::Affine {
        scale: unit.factor,
        offset,
    }
}

/// Resolve a symbol to its unit definition and optional metric prefix.
///
/// Exact symbols take precedence over prefix splits (`m` is metre, `min` is
/// minute, `Pa` is pascal, `T` is tesla, `cd` is candela). Prefixes are tried
/// longest-first and apply only to prefixable units.
fn resolve(symbol: &str) -> Option<(&'static UnitDef, Option<&'static PrefixDef>)> {
    if let Some(unit) = find_base(symbol) {
        return Some((unit, None));
    }
    PREFIXES.iter().find_map(|prefix| {
        let rest = symbol.strip_prefix(prefix.symbol)?;
        let unit = if rest == PREFIXED_GRAM.symbol {
            &PREFIXED_GRAM
        } else {
            find_base(rest).filter(|unit| unit.prefixable)?
        };
        Some((unit, Some(prefix)))
    })
}

/// Scale and dimension of a unit symbol, without the descriptive metadata of
/// [`lookup_unit_info`]. Never allocates, so evaluators can call it per
/// operation.
pub fn lookup_unit_scale(symbol: &str) -> Option<(UnitScale, Dimension)> {
    let (unit, prefix) = resolve(symbol)?;
    let scale = match prefix {
        None => affine_scale(unit, symbol),
        Some(prefix) => UnitScale::Linear(prefix.factor * unit.factor),
    };
    Some((scale, unit.dim))
}

/// Scale and dimension of the unit a result is shown in: a unit symbol, or a
/// product, quotient or power of units such as `kN·m`, `km/hr` or `m^2`.
pub fn lookup_unit_text(text: &str) -> Option<(UnitScale, Dimension)> {
    lookup_unit_scale(text).or_else(|| compound::parse(text))
}

/// True when `symbol` names an absolute (affine) temperature scale such as
/// `°C` or `degF`.
pub fn is_affine_symbol(symbol: &str) -> bool {
    // Only degree-style spellings can be affine; reject the rest on one byte.
    matches!(symbol.as_bytes().first(), Some(b'd' | 0xC2 | 0xE2))
        && matches!(symbol, "degC" | "°C" | "℃" | "degF" | "°F" | "℉")
}

/// Invisible character behind a name that is a unit even where a variable of
/// the same name exists.
pub const UNIT_MARK: char = '\u{FE09}';

/// Return metadata for a unit symbol or a metric-prefixed unit symbol.
///
/// Exact symbols take precedence over prefix splits (`m` is metre, `min` is
/// minute, `Pa` is pascal, `T` is tesla, `cd` is candela). Prefixes are tried
/// longest-first and apply only to prefixable units.
///
/// The symbol may end with [`UNIT_MARK`].
pub fn lookup_unit_info(symbol: &str) -> Option<UnitInfo> {
    let symbol = symbol.strip_suffix(UNIT_MARK).unwrap_or(symbol);
    let (unit, prefix) = resolve(symbol)?;
    let (name, factor, scale) = match prefix {
        None => (
            unit.name.to_string(),
            unit.factor,
            affine_scale(unit, symbol),
        ),
        Some(prefix) => {
            let factor = prefix.factor * unit.factor;
            let name = format!("{}{}", prefix.name, unit.name);
            (name, factor, UnitScale::Linear(factor))
        }
    };
    Some(UnitInfo {
        symbol: symbol.to_string(),
        name,
        factor,
        dimension: unit.dim,
        dim: unit.dim,
        affine: prefix.is_none() && unit.affine,
        scale,
        prefixable: unit.prefixable,
    })
}

/// Look up a unit symbol (including metric prefixes), returning its SI value.
pub fn lookup_unit(symbol: &str) -> Option<Quantity> {
    lookup_unit_scale(symbol).map(|(scale, dim)| Quantity::new(scale.scale_factor(), dim))
}

/// List all canonical, unprefixed unit symbols.
pub fn unit_symbols() -> Vec<&'static str> {
    UNITS.iter().map(|u| u.symbol).collect()
}

/// Return the canonical coherent derived SI unit symbol for `dim`, if one exists.
///
/// Maps exact coherent derived SI dimensions (force, energy, power, pressure,
/// frequency, electric charge, voltage, resistance, capacitance, conductance,
/// magnetic flux, magnetic flux density, and inductance) to their standard
/// symbols.
pub fn canonical_si_unit_for_dimension(dim: Dimension) -> Option<&'static str> {
    match dim.integral_exponents()? {
        [1, 1, -2, 0, 0, 0, 0] => Some("N"),
        [2, 1, -2, 0, 0, 0, 0] => Some("J"),
        [2, 1, -3, 0, 0, 0, 0] => Some("W"),
        [-1, 1, -2, 0, 0, 0, 0] => Some("Pa"),
        [0, 0, -1, 0, 0, 0, 0] => Some("Hz"),
        [0, 0, 1, 1, 0, 0, 0] => Some("C"),
        [2, 1, -3, -1, 0, 0, 0] => Some("V"),
        [2, 1, -3, -2, 0, 0, 0] => Some("Ω"),
        [-2, -1, 4, 2, 0, 0, 0] => Some("F"),
        [-2, -1, 3, 2, 0, 0, 0] => Some("S"),
        [2, 1, -2, -1, 0, 0, 0] => Some("Wb"),
        [0, 1, -2, -1, 0, 0, 0] => Some("T"),
        [2, 1, -2, -2, 0, 0, 0] => Some("H"),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::{PI, TAU};

    fn assert_close(a: f64, b: f64, rel: f64) {
        let tol = rel * a.abs().max(b.abs()).max(1.0);
        assert!((a - b).abs() <= tol, "{a} != {b}");
    }

    #[test]
    fn newton_is_kg_m_per_s2() {
        let n = lookup_unit("N").unwrap();
        assert_eq!(n.dim, Dimension([1, 1, -2, 0, 0, 0, 0]));
    }

    #[test]
    fn compact_lookups_match_full_metadata() {
        let prefixed = PREFIXES.iter().flat_map(|p| {
            UNITS
                .iter()
                .map(move |u| format!("{}{}", p.symbol, u.symbol))
        });
        let plain = UNITS.iter().map(|u| u.symbol.to_string());
        for symbol in plain.chain(prefixed) {
            let info = lookup_unit_info(&symbol);
            let compact = lookup_unit_scale(&symbol);
            assert_eq!(compact, info.as_ref().map(|i| (i.scale, i.dim)), "{symbol}");
            assert_eq!(
                is_affine_symbol(&symbol),
                info.is_some_and(|i| i.affine),
                "{symbol}"
            );
        }
        assert_eq!(lookup_unit_scale("bogus"), None);
    }

    #[test]
    fn packed_exponent_arithmetic_matches_each_lane() {
        for a in i8::MIN..=i8::MAX {
            for b in i8::MIN..=i8::MAX {
                // Neighbouring lanes at the extremes expose stray carries.
                let left = Dimension([0, a, -1, 0, 0, 1, a]);
                let right = Dimension([0, b, 1, 0, 0, -1, b]);
                let product = a
                    .checked_add(b)
                    .map(|sum| Dimension([0, sum, 0, 0, 0, 0, sum]));
                let quotient = a
                    .checked_sub(b)
                    .map(|diff| Dimension([0, diff, -2, 0, 0, 2, diff]));
                assert_eq!(left.checked_mul(right), product, "{a} + {b}");
                assert_eq!(left.checked_div(right), quotient, "{a} - {b}");
            }
        }
    }

    #[test]
    fn dimension_display() {
        assert_eq!(lookup_unit("N").unwrap().dim.to_string(), "m·kg·s^-2");
    }

    #[test]
    fn si_derived_units() {
        let hz = lookup_unit("Hz").unwrap();
        assert_eq!(hz.dim, Dimension([0, 0, -1, 0, 0, 0, 0]));
        let volt = lookup_unit("V").unwrap();
        assert_eq!(volt.dim, Dimension([2, 1, -3, -1, 0, 0, 0]));
        let ohm = lookup_unit("Ω").unwrap();
        assert_eq!(ohm.dim, volt.dim / lookup_unit("A").unwrap().dim);
        assert_eq!(ohm, lookup_unit("ohm").unwrap());
        assert_eq!(
            lookup_unit("F").unwrap().dim * volt.dim,
            lookup_unit("C").unwrap().dim
        );
        assert_eq!(lookup_unit("Wb").unwrap().dim, volt.dim * Dimension::TIME);
        assert_eq!(
            lookup_unit("T").unwrap().dim,
            lookup_unit("Wb").unwrap().dim / Dimension::LENGTH.powi(2)
        );
        assert_eq!(
            lookup_unit("H").unwrap().dim,
            lookup_unit("Wb").unwrap().dim / Dimension::CURRENT
        );
        assert_eq!(
            lookup_unit("J").unwrap().dim,
            lookup_unit("N").unwrap().dim * Dimension::LENGTH
        );
        assert_eq!(lookup_unit("L").unwrap().value, 1e-3);
        assert_eq!(
            lookup_unit("bar").unwrap().dim,
            lookup_unit("Pa").unwrap().dim
        );
        assert_eq!(lookup_unit("bar").unwrap().value, 1e5);
    }

    #[test]
    fn metric_prefixes() {
        assert_close(lookup_unit("km").unwrap().value, 1000.0, 1e-15);
        assert_close(lookup_unit("mm").unwrap().value, 1e-3, 1e-15);
        assert_close(lookup_unit("kPa").unwrap().value, 1000.0, 1e-15);
        assert_close(lookup_unit("MHz").unwrap().value, 1e6, 1e-15);
        assert_close(lookup_unit("µs").unwrap().value, 1e-6, 1e-15);
        assert_close(lookup_unit("us").unwrap().value, 1e-6, 1e-15);
        assert_close(lookup_unit("daN").unwrap().value, 10.0, 1e-15);
        assert_eq!(lookup_unit("km").unwrap().dim, Dimension::LENGTH);
        assert_eq!(lookup_unit("kg").unwrap().value, 1.0);
        assert!(lookup_unit("kmin").is_none());
        assert!(lookup_unit("kkg").is_none());
        // Exact symbols win over prefix splits.
        assert_eq!(lookup_unit("m").unwrap().value, 1.0);
        assert_eq!(lookup_unit("min").unwrap().value, 60.0);
        assert_eq!(
            lookup_unit("Pa").unwrap().dim,
            lookup_unit("N").unwrap().dim / Dimension::LENGTH.powi(2)
        );
        assert_eq!(
            lookup_unit("T").unwrap().dim,
            lookup_unit("Wb").unwrap().dim / Dimension::LENGTH.powi(2)
        );
    }

    #[test]
    fn angles_are_dimensionless_scale() {
        assert_eq!(lookup_unit("rad").unwrap().dim, Dimension::DIMENSIONLESS);
        assert_close(lookup_unit("deg").unwrap().value, PI / 180.0, 1e-15);
        assert_eq!(lookup_unit("°").unwrap(), lookup_unit("deg").unwrap());
        assert_close(lookup_unit("grad").unwrap().value, PI / 200.0, 1e-15);
        assert_close(lookup_unit("rev").unwrap().value, TAU, 1e-15);
    }

    #[test]
    fn imperial_and_cgs_units() {
        assert_close(convert(1.0, "in", "cm").unwrap(), 2.54, 1e-12);
        assert_close(convert(1.0, "ft", "in").unwrap(), 12.0, 1e-12);
        assert_close(convert(1.0, "yd", "ft").unwrap(), 3.0, 1e-12);
        assert_close(convert(1.0, "mi", "ft").unwrap(), 5280.0, 1e-12);
        assert_close(convert(1.0, "nmi", "m").unwrap(), 1852.0, 1e-12);
        assert_close(convert(1.0, "lb", "kg").unwrap(), 0.45359237, 1e-15);
        assert_close(convert(16.0, "oz", "lb").unwrap(), 1.0, 1e-15);
        assert_close(convert(1.0, "lbf", "N").unwrap(), 4.4482216152605, 1e-12);
        assert_close(convert(1.0, "psi", "Pa").unwrap(), 6894.757293168, 1e-12);
        assert_close(convert(1.0, "BTU", "J").unwrap(), 1055.05585262, 1e-12);
        assert_close(convert(1.0, "gal", "fl_oz").unwrap(), 128.0, 1e-12);
        assert_close(convert(1.0, "dyn", "N").unwrap(), 1e-5, 1e-15);
        assert_close(convert(1.0, "erg", "J").unwrap(), 1e-7, 1e-15);
        let gal = lookup_unit("Gal").unwrap();
        assert_close(gal.value, 0.01, 1e-15);
        assert_eq!(gal.dim, Dimension::LENGTH / Dimension::TIME.powi(2));
    }

    #[test]
    fn quantity_conversion_helpers() {
        let q = Quantity::from_unit(1.0, "km").unwrap();
        assert_close(q.to_unit("m").unwrap(), 1000.0, 1e-15);
        assert_close(q.to_unit("in").unwrap(), 1000.0 / 0.0254, 1e-12);
        let err = q.to_unit("s").unwrap_err();
        assert!(matches!(err, UnitError::IncompatibleDimensions { .. }));
        assert!(matches!(
            Quantity::from_unit(1.0, "bogus").unwrap_err(),
            UnitError::UnknownUnit(_)
        ));
        assert!(matches!(
            convert(1.0, "m", "bogus").unwrap_err(),
            UnitError::UnknownUnit(_)
        ));
        let temp = lookup_unit_info("degF").unwrap();
        assert!(temp.affine);
        assert_close(temp.factor, 5.0 / 9.0, 1e-15);
        let rankine = lookup_unit_info("°R").unwrap();
        assert!(!rankine.affine);
        assert_close(rankine.factor, 5.0 / 9.0, 1e-15);
    }

    #[test]
    fn canonical_si_derived_units_lookup() {
        let expected = [
            ("N", Dimension([1, 1, -2, 0, 0, 0, 0])),
            ("J", Dimension([2, 1, -2, 0, 0, 0, 0])),
            ("W", Dimension([2, 1, -3, 0, 0, 0, 0])),
            ("Pa", Dimension([-1, 1, -2, 0, 0, 0, 0])),
            ("Hz", Dimension([0, 0, -1, 0, 0, 0, 0])),
            ("C", Dimension([0, 0, 1, 1, 0, 0, 0])),
            ("V", Dimension([2, 1, -3, -1, 0, 0, 0])),
            ("Ω", Dimension([2, 1, -3, -2, 0, 0, 0])),
            ("F", Dimension([-2, -1, 4, 2, 0, 0, 0])),
            ("S", Dimension([-2, -1, 3, 2, 0, 0, 0])),
            ("Wb", Dimension([2, 1, -2, -1, 0, 0, 0])),
            ("T", Dimension([0, 1, -2, -1, 0, 0, 0])),
            ("H", Dimension([2, 1, -2, -2, 0, 0, 0])),
        ];
        for (sym, dim) in expected {
            let unit = lookup_unit(sym).expect("unit must exist");
            assert_eq!(unit.dim, dim, "dimension mismatch for {sym}");
            assert_eq!(unit.value, 1.0, "unit {sym} must be coherent SI");
            assert_eq!(canonical_si_unit_for_dimension(dim), Some(sym));
        }

        // Base and non-derived dimensions return None.
        assert_eq!(
            canonical_si_unit_for_dimension(Dimension::DIMENSIONLESS),
            None
        );
        assert_eq!(canonical_si_unit_for_dimension(Dimension::LENGTH), None);
        assert_eq!(canonical_si_unit_for_dimension(Dimension::MASS), None);
        assert_eq!(canonical_si_unit_for_dimension(Dimension::TIME), None);
        assert_eq!(
            canonical_si_unit_for_dimension(Dimension::LENGTH / Dimension::TIME),
            None
        );
        assert_eq!(
            canonical_si_unit_for_dimension(Dimension::LENGTH / Dimension::TIME.powi(2)),
            None
        );
    }
}
