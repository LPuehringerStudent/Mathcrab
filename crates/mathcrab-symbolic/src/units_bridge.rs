//! Read-only bridge to `mathcrab-units` for symbolic unit literals.

use mathcrab_units::{Dimension, lookup_unit_info};

use crate::error::{DomainError, LimitKind, SymbolicBudget, SymbolicError};
use crate::exact::{ApproxF64, ExactRational};
use crate::expr::SymbolicExpr;

const BASE_SYMBOLS: [&str; 7] = ["m", "kg", "s", "A", "K", "mol", "cd"];

/// Format a dimension as a canonical SI base-unit expression.
///
/// Examples: `m`, `m^2`, `m*kg*s^-2`.
pub fn format_dimension_unit(dimension: Dimension) -> String {
    let mut parts = Vec::new();
    for (symbol, scaled) in BASE_SYMBOLS.iter().zip(dimension.scaled_exponents()) {
        if scaled == 0 {
            continue;
        }
        if scaled == 60_000 {
            parts.push((*symbol).to_string());
        } else if scaled % 60_000 == 0 {
            parts.push(format!("{symbol}^{}", scaled / 60_000));
        } else {
            let value = f64::from(scaled) / 60_000.0;
            parts.push(format!("{symbol}^{value}"));
        }
    }
    if parts.is_empty() {
        "1".to_string()
    } else {
        parts.join("*")
    }
}

/// Parse a unit literal such as `m`, `ft`, `m^2` or `m*kg*s^-2` into a
/// canonical quantity in SI base units.
///
/// Affine temperature units are rejected with
/// [`DomainError::AffineQuantityNotSupported`]. Non-SI linear unit factors are
/// tagged approximate because `mathcrab-units` exposes their scale as `f64`.
pub fn parse_unit_literal(
    text: &str,
    budget: &SymbolicBudget,
) -> Result<SymbolicExpr, SymbolicError> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Err(SymbolicError::InvalidInput {
            message: "empty unit literal".into(),
        });
    }
    // Fast path for a simple unit symbol (this also handles metric prefixes).
    if !trimmed.contains('*') && !trimmed.contains('/') && !trimmed.contains('^') {
        let (factor, dimension) = unit_factor_and_dimension(trimmed, 1, budget)?;
        return quantity_from_parts(factor, dimension, budget);
    }
    let mut total_factor = UnitFactor::Exact(ExactRational::one());
    let mut total_dimension = Dimension::DIMENSIONLESS;
    let (numerator, denominator) = match trimmed.split_once('/') {
        Some((num, den)) => (num, Some(den)),
        None => (trimmed, None),
    };
    let mut sign = 1i32;
    for (index, part) in std::iter::once(numerator).chain(denominator).enumerate() {
        if index == 1 {
            sign = -1;
        }
        if part.trim().is_empty() {
            return Err(SymbolicError::InvalidInput {
                message: format!("malformed unit literal '{text}'"),
            });
        }
        for component in part.split('*') {
            let component = component.trim();
            if component.is_empty() {
                return Err(SymbolicError::InvalidInput {
                    message: format!("malformed unit literal '{text}'"),
                });
            }
            let (symbol, exponent) = match component.split_once('^') {
                Some((symbol, exponent_text)) => {
                    let exponent =
                        exponent_text
                            .parse::<i32>()
                            .map_err(|_| SymbolicError::InvalidInput {
                                message: format!(
                                    "invalid exponent '{exponent_text}' in unit literal '{text}'"
                                ),
                            })?;
                    (symbol.trim(), exponent)
                }
                None => (component, 1),
            };
            if symbol.is_empty() {
                return Err(SymbolicError::InvalidInput {
                    message: format!("missing unit symbol in '{text}'"),
                });
            }
            let (factor, dimension) = unit_factor_and_dimension(symbol, exponent * sign, budget)?;
            total_factor = total_factor.mul(factor, budget)?;
            total_dimension = total_dimension
                .checked_mul(dimension)
                .ok_or(SymbolicError::Domain(DomainError::DimensionOverflow))?;
        }
    }
    quantity_from_parts(total_factor, total_dimension, budget)
}

#[derive(Debug, Clone, Copy)]
enum UnitFactor {
    Exact(ExactRational),
    Approx(ApproxF64),
}

impl UnitFactor {
    fn mul(self, rhs: Self, budget: &SymbolicBudget) -> Result<Self, SymbolicError> {
        match (self, rhs) {
            (Self::Exact(a), Self::Exact(b)) => Ok(Self::Exact(a.mul(b, budget)?)),
            (a, b) => {
                let av = match a {
                    Self::Exact(value) => value.to_f64()?,
                    Self::Approx(value) => value.value(),
                };
                let bv = match b {
                    Self::Exact(value) => value.to_f64()?,
                    Self::Approx(value) => value.value(),
                };
                Ok(Self::Approx(ApproxF64::new(av * bv)?))
            }
        }
    }
}

fn unit_factor_and_dimension(
    symbol: &str,
    power: i32,
    budget: &SymbolicBudget,
) -> Result<(UnitFactor, Dimension), SymbolicError> {
    let Some(info) = lookup_unit_info(symbol) else {
        return Err(SymbolicError::InvalidInput {
            message: format!("unknown unit '{symbol}'"),
        });
    };
    if info.affine {
        return Err(SymbolicError::Domain(
            DomainError::AffineQuantityNotSupported,
        ));
    }
    let power_i8 =
        i8::try_from(power).map_err(|_| SymbolicError::Domain(DomainError::DimensionOverflow))?;
    let dimension = info
        .dimension
        .checked_powi(power_i8)
        .ok_or(SymbolicError::Domain(DomainError::DimensionOverflow))?;
    if info.factor == 1.0 {
        return Ok((UnitFactor::Exact(ExactRational::one()), dimension));
    }
    let magnitude = info.factor.abs().powi(power);
    if !magnitude.is_finite() {
        return Err(SymbolicError::Domain(DomainError::NonFiniteApprox));
    }
    let signed = if power % 2 != 0 && info.factor < 0.0 {
        -magnitude
    } else {
        magnitude
    };
    if !signed.is_finite() {
        return Err(SymbolicError::Domain(DomainError::NonFiniteApprox));
    }
    let _ = budget;
    Ok((UnitFactor::Approx(ApproxF64::new(signed)?), dimension))
}

fn quantity_from_parts(
    factor: UnitFactor,
    dimension: Dimension,
    budget: &SymbolicBudget,
) -> Result<SymbolicExpr, SymbolicError> {
    let _ = budget;
    let magnitude = match factor {
        UnitFactor::Exact(value) => SymbolicExpr::Exact(value),
        UnitFactor::Approx(value) => SymbolicExpr::Approx(value),
    };
    if dimension.is_dimensionless() {
        Ok(magnitude)
    } else {
        Ok(SymbolicExpr::Quantity {
            magnitude: Box::new(magnitude),
            dimension,
        })
    }
}

/// Validate that a unit literal exists and has the expected dimension.
pub fn unit_dimension(text: &str, budget: &SymbolicBudget) -> Result<Dimension, SymbolicError> {
    let expr = parse_unit_literal(text, budget)?;
    match expr {
        SymbolicExpr::Quantity { dimension, .. } => Ok(dimension),
        _ => Ok(Dimension::DIMENSIONLESS),
    }
}

/// Check that a dimension exponent operation does not exceed `i8`.
pub fn checked_dimension_power(
    dimension: Dimension,
    exponent: i8,
) -> Result<Dimension, SymbolicError> {
    dimension
        .checked_powi(exponent)
        .ok_or(SymbolicError::Domain(DomainError::DimensionOverflow))
}

/// Helper to report an integer-bit limit from unit scaling.
pub fn unit_limit_observed(bits: u64, budget: &SymbolicBudget) -> SymbolicError {
    SymbolicError::LimitExceeded {
        kind: LimitKind::IntegerBits,
        observed: bits,
        allowed: u64::from(budget.max_integer_bits),
    }
}
