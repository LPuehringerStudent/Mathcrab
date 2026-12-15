//! Dimensional analysis for Mathcrab.
//!
//! Every quantity carries a [`Dimension`]: the exponents of the seven SI base
//! dimensions. Values are always stored in SI base units internally; display
//! units are a presentation concern handled elsewhere.

use std::fmt;
use std::ops::{Div, Mul};

/// Exponents of the SI base dimensions:
/// length, mass, time, electric current, temperature, amount of substance, luminous intensity.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Dimension(pub [i8; 7]);

impl Dimension {
    pub const DIMENSIONLESS: Self = Self([0; 7]);
    pub const LENGTH: Self = Self([1, 0, 0, 0, 0, 0, 0]);
    pub const MASS: Self = Self([0, 1, 0, 0, 0, 0, 0]);
    pub const TIME: Self = Self([0, 0, 1, 0, 0, 0, 0]);
    pub const CURRENT: Self = Self([0, 0, 0, 1, 0, 0, 0]);
    pub const TEMPERATURE: Self = Self([0, 0, 0, 0, 1, 0, 0]);
    pub const AMOUNT: Self = Self([0, 0, 0, 0, 0, 1, 0]);
    pub const LUMINOSITY: Self = Self([0, 0, 0, 0, 0, 0, 1]);

    pub fn is_dimensionless(self) -> bool {
        self == Self::DIMENSIONLESS
    }

    pub fn powi(self, n: i8) -> Self {
        Self(self.0.map(|e| e * n))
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
}

/// Look up a built-in unit symbol, returning its value in SI base units.
pub fn lookup_unit(symbol: &str) -> Option<Quantity> {
    use Dimension as D;
    let q = |v, d| Some(Quantity::new(v, d));
    match symbol {
        "m" => q(1.0, D::LENGTH),
        "cm" => q(0.01, D::LENGTH),
        "mm" => q(0.001, D::LENGTH),
        "km" => q(1000.0, D::LENGTH),
        "kg" => q(1.0, D::MASS),
        "g" => q(0.001, D::MASS),
        "s" => q(1.0, D::TIME),
        "min" => q(60.0, D::TIME),
        "hr" => q(3600.0, D::TIME),
        "A" => q(1.0, D::CURRENT),
        "K" => q(1.0, D::TEMPERATURE),
        "mol" => q(1.0, D::AMOUNT),
        "cd" => q(1.0, D::LUMINOSITY),
        "N" => q(1.0, D::MASS * D::LENGTH / D::TIME.powi(2)),
        "Pa" => q(1.0, D::MASS / D::LENGTH / D::TIME.powi(2)),
        "J" => q(1.0, D::MASS * D::LENGTH.powi(2) / D::TIME.powi(2)),
        "W" => q(1.0, D::MASS * D::LENGTH.powi(2) / D::TIME.powi(3)),
        _ => None,
    }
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
}
