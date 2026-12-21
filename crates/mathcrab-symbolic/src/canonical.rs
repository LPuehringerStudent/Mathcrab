//! Canonicalization: flattening, ordering, exact/approximate folding,
//! like-term collection, power normalization and dimension checks.

use std::cmp::Ordering;
use std::collections::BTreeMap;

use mathcrab_units::Dimension;

use crate::assume::AssumptionSet;
use crate::error::{
    CancelFlag, DomainError, LimitKind, NoCancel, SymbolicBudget, SymbolicError, checkpoint,
};
use crate::exact::{ApproxF64, ExactRational};
use crate::expr::{
    BuiltinFunction, Constant, SymbolicExpr, SymbolicFunction, validate_call, validate_limits,
};

/// Numeric coefficient used while canonicalizing sums and products.
#[derive(Debug, Clone, Copy)]
enum Num {
    Exact(ExactRational),
    Approx(ApproxF64),
}

impl Num {
    const fn one() -> Self {
        Self::Exact(ExactRational::one())
    }

    fn is_zero(self) -> bool {
        match self {
            Self::Exact(value) => value.is_zero(),
            Self::Approx(value) => value.is_zero(),
        }
    }

    fn is_one(self) -> bool {
        match self {
            Self::Exact(value) => value == ExactRational::one(),
            // Approx(1.0) must remain visible so approximate tagging is not
            // silently lost when simplifying products.
            Self::Approx(_) => false,
        }
    }

    fn to_expr(self) -> SymbolicExpr {
        match self {
            Self::Exact(value) => SymbolicExpr::Exact(value),
            Self::Approx(value) => SymbolicExpr::Approx(value),
        }
    }

    fn to_f64(self) -> Result<f64, SymbolicError> {
        match self {
            Self::Exact(value) => value.to_f64(),
            Self::Approx(value) => Ok(value.value()),
        }
    }

    fn add(self, rhs: Self, budget: &SymbolicBudget) -> Result<Self, SymbolicError> {
        match (self, rhs) {
            (Self::Exact(a), Self::Exact(b)) => Ok(Self::Exact(a.add(b, budget)?)),
            (a, b) => {
                let value = a.to_f64()? + b.to_f64()?;
                Ok(Self::Approx(ApproxF64::new(value)?))
            }
        }
    }

    fn mul(self, rhs: Self, budget: &SymbolicBudget) -> Result<Self, SymbolicError> {
        match (self, rhs) {
            (Self::Exact(a), Self::Exact(b)) => Ok(Self::Exact(a.mul(b, budget)?)),
            (a, b) => {
                let value = a.to_f64()? * b.to_f64()?;
                Ok(Self::Approx(ApproxF64::new(value)?))
            }
        }
    }

    fn from_expr(expr: &SymbolicExpr) -> Option<Self> {
        match expr {
            SymbolicExpr::Exact(value) => Some(Self::Exact(*value)),
            SymbolicExpr::Approx(value) => Some(Self::Approx(*value)),
            _ => None,
        }
    }
}

fn check_rational_bits(value: ExactRational, budget: &SymbolicBudget) -> Result<(), SymbolicError> {
    let num_bits = value.numerator().bit_length();
    let den_bits = value.denominator().bit_length();
    let observed = num_bits.max(den_bits);
    if observed > budget.max_integer_bits {
        Err(SymbolicError::LimitExceeded {
            kind: LimitKind::IntegerBits,
            observed: u64::from(observed),
            allowed: u64::from(budget.max_integer_bits),
        })
    } else {
        Ok(())
    }
}

/// Canonicalize an expression under the default budget.
pub fn normalize(expr: &SymbolicExpr) -> Result<SymbolicExpr, SymbolicError> {
    normalize_with_budget(expr, &SymbolicBudget::default())
}

/// Canonicalize an expression under an explicit budget.
pub fn normalize_with_budget(
    expr: &SymbolicExpr,
    budget: &SymbolicBudget,
) -> Result<SymbolicExpr, SymbolicError> {
    normalize_budgeted_cancel(expr, budget, &NoCancel)
}

/// Canonicalize an expression under an explicit budget with cancellation.
pub(crate) fn normalize_budgeted_cancel(
    expr: &SymbolicExpr,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
) -> Result<SymbolicExpr, SymbolicError> {
    validate_limits(expr, budget)?;
    let normalized = normalize_inner(expr, budget, cancel, 1)?;
    validate_limits(&normalized, budget)?;
    Ok(normalized)
}

/// Canonicalize inside a context: optionally inject declared symbol
/// dimensions and check cancellation.
pub fn normalize_with_context(
    expr: &SymbolicExpr,
    assumptions: &AssumptionSet,
    units_in_symbolics: bool,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
) -> Result<SymbolicExpr, SymbolicError> {
    validate_limits(expr, budget)?;
    let mapped = if units_in_symbolics {
        inject_dimensions(expr, assumptions, budget, cancel, 1)?
    } else {
        expr.clone()
    };
    validate_limits(&mapped, budget)?;
    let normalized = normalize_inner(&mapped, budget, cancel, 1)?;
    validate_limits(&normalized, budget)?;
    Ok(normalized)
}

fn inject_dimensions(
    expr: &SymbolicExpr,
    assumptions: &AssumptionSet,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
    depth: usize,
) -> Result<SymbolicExpr, SymbolicError> {
    if depth > budget.max_depth {
        return Err(SymbolicError::LimitExceeded {
            kind: LimitKind::Depth,
            observed: depth as u64,
            allowed: budget.max_depth as u64,
        });
    }
    checkpoint(cancel)?;
    Ok(match expr {
        SymbolicExpr::Symbol(symbol) => {
            if let Some(dimension) = assumptions.dimension_of_symbol(symbol) {
                if !dimension.is_dimensionless() {
                    SymbolicExpr::Quantity {
                        magnitude: Box::new(SymbolicExpr::Symbol(symbol.clone())),
                        dimension,
                    }
                } else {
                    SymbolicExpr::Symbol(symbol.clone())
                }
            } else {
                SymbolicExpr::Symbol(symbol.clone())
            }
        }
        SymbolicExpr::Add(children) => {
            let mut mapped = Vec::with_capacity(children.len());
            for child in children {
                mapped.push(inject_dimensions(
                    child,
                    assumptions,
                    budget,
                    cancel,
                    depth + 1,
                )?);
            }
            SymbolicExpr::Add(mapped)
        }
        SymbolicExpr::Mul(children) => {
            let mut mapped = Vec::with_capacity(children.len());
            for child in children {
                mapped.push(inject_dimensions(
                    child,
                    assumptions,
                    budget,
                    cancel,
                    depth + 1,
                )?);
            }
            SymbolicExpr::Mul(mapped)
        }
        SymbolicExpr::Pow { base, exponent } => SymbolicExpr::Pow {
            base: Box::new(inject_dimensions(
                base,
                assumptions,
                budget,
                cancel,
                depth + 1,
            )?),
            exponent: Box::new(inject_dimensions(
                exponent,
                assumptions,
                budget,
                cancel,
                depth + 1,
            )?),
        },
        SymbolicExpr::Call { function, args } => {
            let mut mapped = Vec::with_capacity(args.len());
            for arg in args {
                mapped.push(inject_dimensions(
                    arg,
                    assumptions,
                    budget,
                    cancel,
                    depth + 1,
                )?);
            }
            SymbolicExpr::Call {
                function: function.clone(),
                args: mapped,
            }
        }
        SymbolicExpr::Quantity {
            magnitude,
            dimension,
        } => SymbolicExpr::Quantity {
            magnitude: Box::new(inject_dimensions(
                magnitude,
                assumptions,
                budget,
                cancel,
                depth + 1,
            )?),
            dimension: *dimension,
        },
        SymbolicExpr::Exact(_) | SymbolicExpr::Approx(_) | SymbolicExpr::Constant(_) => {
            expr.clone()
        }
    })
}

fn normalize_inner(
    expr: &SymbolicExpr,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
    depth: usize,
) -> Result<SymbolicExpr, SymbolicError> {
    if depth > budget.max_depth {
        return Err(SymbolicError::LimitExceeded {
            kind: LimitKind::Depth,
            observed: depth as u64,
            allowed: budget.max_depth as u64,
        });
    }
    checkpoint(cancel)?;
    match expr {
        SymbolicExpr::Exact(value) => {
            check_rational_bits(*value, budget)?;
            Ok(SymbolicExpr::Exact(*value))
        }
        SymbolicExpr::Approx(value) => Ok(SymbolicExpr::Approx(*value)),
        SymbolicExpr::Symbol(_) | SymbolicExpr::Constant(_) => Ok(expr.clone()),
        SymbolicExpr::Add(children) => {
            let mut normalized = Vec::with_capacity(children.len());
            for child in children {
                normalized.push(normalize_inner(child, budget, cancel, depth + 1)?);
            }
            normalize_add(normalized, budget, cancel, depth)
        }
        SymbolicExpr::Mul(children) => {
            let mut normalized = Vec::with_capacity(children.len());
            for child in children {
                normalized.push(normalize_inner(child, budget, cancel, depth + 1)?);
            }
            normalize_mul(normalized, budget, cancel, depth)
        }
        SymbolicExpr::Pow { base, exponent } => {
            let base = normalize_inner(base, budget, cancel, depth + 1)?;
            let exponent = normalize_inner(exponent, budget, cancel, depth + 1)?;
            normalize_pow(base, exponent, budget, cancel, depth)
        }
        SymbolicExpr::Call { function, args } => {
            let mut normalized = Vec::with_capacity(args.len());
            for arg in args {
                normalized.push(normalize_inner(arg, budget, cancel, depth + 1)?);
            }
            validate_call(function, &normalized)?;
            normalize_call(function, normalized, budget, cancel, depth)
        }
        SymbolicExpr::Quantity {
            magnitude,
            dimension,
        } => {
            let magnitude = normalize_inner(magnitude, budget, cancel, depth + 1)?;
            normalize_quantity(magnitude, *dimension, budget, cancel, depth)
        }
    }
}

fn flatten_add(children: Vec<SymbolicExpr>, output: &mut Vec<SymbolicExpr>) {
    for child in children {
        match child {
            SymbolicExpr::Add(inner) => flatten_add(inner, output),
            other => output.push(other),
        }
    }
}

fn flatten_mul(children: Vec<SymbolicExpr>, output: &mut Vec<SymbolicExpr>) {
    for child in children {
        match child {
            SymbolicExpr::Mul(inner) => flatten_mul(inner, output),
            other => output.push(other),
        }
    }
}

fn normalize_add(
    children: Vec<SymbolicExpr>,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
    depth: usize,
) -> Result<SymbolicExpr, SymbolicError> {
    let mut flat = Vec::new();
    flatten_add(children, &mut flat);
    if flat.len() > budget.max_terms {
        return Err(SymbolicError::limit(
            LimitKind::Terms,
            flat.len(),
            budget.max_terms,
        ));
    }
    let mut dimension_groups: BTreeMap<[i8; 7], Vec<SymbolicExpr>> = BTreeMap::new();
    let mut dimensionless: Vec<SymbolicExpr> = Vec::new();
    for term in flat {
        checkpoint(cancel)?;
        match term {
            SymbolicExpr::Quantity {
                magnitude,
                dimension,
            } => {
                dimension_groups
                    .entry(dimension.0)
                    .or_default()
                    .push(*magnitude);
            }
            other => dimensionless.push(other),
        }
    }

    let mut terms_map: BTreeMap<Option<SymbolicExpr>, Num> = BTreeMap::new();
    for term in dimensionless {
        checkpoint(cancel)?;
        if term.is_zero() {
            continue;
        }
        let (coefficient, factor) = split_term_coefficient(&term, budget, cancel, depth)?;
        if coefficient.is_zero() {
            continue;
        }
        match factor {
            None => {
                let entry = terms_map
                    .entry(None)
                    .or_insert(Num::Exact(ExactRational::zero()));
                *entry = entry.add(coefficient, budget)?;
            }
            Some(factor) => {
                let entry = terms_map
                    .entry(Some(factor))
                    .or_insert(Num::Exact(ExactRational::zero()));
                *entry = entry.add(coefficient, budget)?;
            }
        }
    }
    let mut dimensionless_terms = Vec::new();
    for (factor, coefficient) in terms_map {
        if coefficient.is_zero() {
            continue;
        }
        match factor {
            None => dimensionless_terms.push(coefficient.to_expr()),
            Some(factor) => {
                if coefficient.is_one() {
                    dimensionless_terms.push(factor);
                } else {
                    let mut factors = vec![coefficient.to_expr(), factor];
                    factors.sort();
                    dimensionless_terms.push(make_product(factors, budget)?);
                }
            }
        }
    }
    let dimensionless_sum = if dimensionless_terms.is_empty() {
        SymbolicExpr::Exact(ExactRational::zero())
    } else {
        make_sum(dimensionless_terms, budget)?
    };

    if dimension_groups.is_empty() {
        return Ok(dimensionless_sum);
    }
    if dimension_groups.len() > 1 {
        let mut iter = dimension_groups.keys();
        let first = iter.next().copied().unwrap_or([0; 7]);
        let second = iter.next().copied().unwrap_or([0; 7]);
        return Err(SymbolicError::Domain(DomainError::DimensionMismatch {
            expected: Dimension(first),
            found: Dimension(second),
        }));
    }
    let (dimension_array, magnitudes) =
        dimension_groups
            .into_iter()
            .next()
            .ok_or_else(|| SymbolicError::InvalidInput {
                message: "missing dimension group".into(),
            })?;
    let dimension = Dimension(dimension_array);
    if !dimensionless_sum.is_zero() {
        return Err(SymbolicError::Domain(DomainError::DimensionMismatch {
            expected: dimension,
            found: Dimension::DIMENSIONLESS,
        }));
    }
    let magnitude = if magnitudes.len() == 1 {
        magnitudes
            .into_iter()
            .next()
            .unwrap_or(SymbolicExpr::Exact(ExactRational::zero()))
    } else {
        let raw = SymbolicExpr::Add(magnitudes);
        normalize_inner(&raw, budget, cancel, depth + 1)?
    };
    normalize_quantity(magnitude, dimension, budget, cancel, depth)
}

fn split_term_coefficient(
    term: &SymbolicExpr,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
    depth: usize,
) -> Result<(Num, Option<SymbolicExpr>), SymbolicError> {
    if let Some(number) = Num::from_expr(term) {
        return Ok((number, None));
    }
    if let SymbolicExpr::Mul(factors) = term {
        let mut coefficient = Num::one();
        let mut remaining = Vec::new();
        for factor in factors {
            if let Some(number) = Num::from_expr(factor) {
                coefficient = coefficient.mul(number, budget)?;
            } else {
                remaining.push(factor.clone());
            }
        }
        let factor = match remaining.len() {
            0 => None,
            1 => remaining.into_iter().next(),
            _ => {
                let raw = SymbolicExpr::Mul(remaining);
                Some(normalize_inner(&raw, budget, cancel, depth + 1)?)
            }
        };
        return Ok((coefficient, factor));
    }
    Ok((Num::one(), Some(term.clone())))
}

fn normalize_mul(
    children: Vec<SymbolicExpr>,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
    depth: usize,
) -> Result<SymbolicExpr, SymbolicError> {
    let mut flat = Vec::new();
    flatten_mul(children, &mut flat);
    if flat.len() > budget.max_terms {
        return Err(SymbolicError::limit(
            LimitKind::Terms,
            flat.len(),
            budget.max_terms,
        ));
    }
    let mut coefficient = Num::one();
    let mut dimension = Dimension::DIMENSIONLESS;
    let mut other_factors: Vec<SymbolicExpr> = Vec::new();
    for factor in flat {
        checkpoint(cancel)?;
        match factor {
            SymbolicExpr::Exact(value) => {
                coefficient = coefficient.mul(Num::Exact(value), budget)?;
            }
            SymbolicExpr::Approx(value) => {
                coefficient = coefficient.mul(Num::Approx(value), budget)?;
            }
            SymbolicExpr::Quantity {
                magnitude,
                dimension: factor_dimension,
            } => {
                dimension = dimension
                    .checked_mul(factor_dimension)
                    .ok_or(SymbolicError::Domain(DomainError::DimensionOverflow))?;
                if let Some(number) = Num::from_expr(&magnitude) {
                    coefficient = coefficient.mul(number, budget)?;
                } else {
                    other_factors.push(*magnitude);
                }
            }
            other => other_factors.push(other),
        }
    }
    if coefficient.is_zero() {
        let zero = coefficient.to_expr();
        if dimension.is_dimensionless() {
            return Ok(zero);
        }
        return normalize_quantity(zero, dimension, budget, cancel, depth);
    }

    #[derive(Debug)]
    struct FactorGroup {
        base: SymbolicExpr,
        integer_exponent: Option<ExactRational>,
        has_zero_exponent: bool,
        originals: Vec<SymbolicExpr>,
    }

    let mut groups: BTreeMap<SymbolicExpr, FactorGroup> = BTreeMap::new();
    for factor in other_factors {
        let (base, exponent, original) = match &factor {
            SymbolicExpr::Pow { base, exponent } => {
                ((**base).clone(), (**exponent).clone(), factor.clone())
            }
            _ => (
                factor.clone(),
                SymbolicExpr::Exact(ExactRational::one()),
                factor.clone(),
            ),
        };
        let integer = match &exponent {
            SymbolicExpr::Exact(value) if value.is_integer() => Some(*value),
            _ => None,
        };
        let zero_exponent = integer.is_some_and(|value| value.is_zero());
        let group = groups.entry(base.clone()).or_insert_with(|| FactorGroup {
            base,
            integer_exponent: Some(ExactRational::zero()),
            has_zero_exponent: false,
            originals: Vec::new(),
        });
        group.originals.push(original);
        group.has_zero_exponent |= zero_exponent;
        group.integer_exponent = match (group.integer_exponent, integer) {
            (Some(current), Some(value)) => Some(current.add(value, budget)?),
            _ => None,
        };
    }
    let mut combined: Vec<SymbolicExpr> = Vec::new();
    for group in groups.into_values() {
        if group.has_zero_exponent {
            combined.extend(group.originals);
            continue;
        }
        match group.integer_exponent {
            Some(exponent) if exponent.is_zero() => {
                combined.extend(group.originals);
            }
            Some(exponent) => {
                if exponent == ExactRational::one() {
                    combined.push(group.base);
                } else {
                    combined.push(SymbolicExpr::Pow {
                        base: Box::new(group.base),
                        exponent: Box::new(SymbolicExpr::Exact(exponent)),
                    });
                }
            }
            None => combined.extend(group.originals),
        }
    }
    if !coefficient.is_one() {
        combined.push(coefficient.to_expr());
    }
    combined.sort();
    if combined.is_empty() {
        let magnitude = coefficient.to_expr();
        if dimension.is_dimensionless() {
            return Ok(magnitude);
        }
        return normalize_quantity(magnitude, dimension, budget, cancel, depth);
    }
    if combined.len() > budget.max_terms {
        return Err(SymbolicError::limit(
            LimitKind::Terms,
            combined.len(),
            budget.max_terms,
        ));
    }
    let magnitude = make_product(combined, budget)?;
    if dimension.is_dimensionless() {
        Ok(magnitude)
    } else {
        normalize_quantity(magnitude, dimension, budget, cancel, depth)
    }
}

fn normalize_pow(
    base: SymbolicExpr,
    exponent: SymbolicExpr,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
    depth: usize,
) -> Result<SymbolicExpr, SymbolicError> {
    if exponent.is_one() {
        return Ok(base);
    }
    if matches!(&base, SymbolicExpr::Exact(value) if value == &ExactRational::one()) {
        return Ok(SymbolicExpr::Exact(ExactRational::one()));
    }
    let exponent_exact = match &exponent {
        SymbolicExpr::Exact(value) => Some(*value),
        _ => None,
    };
    if let Some(exponent_value) = exponent_exact
        && exponent_value.is_zero()
    {
        if base.is_known_nonzero() {
            return Ok(SymbolicExpr::Exact(ExactRational::one()));
        }
        return Ok(SymbolicExpr::Pow {
            base: Box::new(base),
            exponent: Box::new(exponent),
        });
    }
    if let SymbolicExpr::Exact(base_value) = &base {
        if base_value.is_zero() {
            if let Some(exponent_value) = exponent_exact
                && exponent_value.is_positive()
            {
                return Ok(SymbolicExpr::Exact(ExactRational::zero()));
            }
            return Ok(SymbolicExpr::Pow {
                base: Box::new(base),
                exponent: Box::new(exponent),
            });
        }
        if let Some(exponent_value) = exponent_exact
            && exponent_value.is_integer()
        {
            let Some(integer) = exponent_value.as_integer() else {
                return Err(SymbolicError::Overflow {
                    what: "integer exponent",
                });
            };
            let integer_i32 = i32::try_from(integer).map_err(|_| SymbolicError::LimitExceeded {
                kind: LimitKind::IntegerBits,
                observed: i64::BITS as u64,
                allowed: u64::from(budget.max_integer_bits),
            })?;
            let value = base_value.pow_i32(integer_i32, budget)?;
            check_rational_bits(value, budget)?;
            return Ok(SymbolicExpr::Exact(value));
        }
    }
    if let SymbolicExpr::Approx(base_value) = &base
        && let Some(exponent_value) = exponent_exact
        && exponent_value.is_integer()
    {
        let Some(integer) = exponent_value.as_integer() else {
            return Err(SymbolicError::Overflow {
                what: "integer exponent",
            });
        };
        let integer_i32 = i32::try_from(integer).map_err(|_| SymbolicError::LimitExceeded {
            kind: LimitKind::IntegerBits,
            observed: i64::BITS as u64,
            allowed: u64::from(budget.max_integer_bits),
        })?;
        let value = base_value.value().powi(integer_i32);
        return Ok(SymbolicExpr::Approx(ApproxF64::new(value)?));
    }
    if let SymbolicExpr::Constant(Constant::ImaginaryUnit) = &base
        && let Some(exponent_value) = exponent_exact
        && exponent_value.is_integer()
    {
        let Some(integer) = exponent_value.as_integer() else {
            return Err(SymbolicError::Overflow {
                what: "integer exponent",
            });
        };
        let reduced = integer.rem_euclid(4);
        return Ok(match reduced {
            0 => SymbolicExpr::Exact(ExactRational::one()),
            1 => SymbolicExpr::Constant(Constant::ImaginaryUnit),
            2 => SymbolicExpr::Exact(ExactRational::new(-1, 1)?),
            _ => {
                let mut factors = vec![
                    SymbolicExpr::Exact(ExactRational::new(-1, 1)?),
                    SymbolicExpr::Constant(Constant::ImaginaryUnit),
                ];
                factors.sort();
                make_product(factors, budget)?
            }
        });
    }
    if let SymbolicExpr::Pow {
        base: inner_base,
        exponent: inner_exponent,
    } = &base
    {
        let inner_exact = match inner_exponent.as_ref() {
            SymbolicExpr::Exact(value) => Some(*value),
            _ => None,
        };
        if let (Some(inner), Some(outer)) = (inner_exact, exponent_exact)
            && inner.is_integer()
            && outer.is_integer()
        {
            let product = inner.mul(outer, budget)?;
            if !product.is_zero() {
                return normalize_pow(
                    (**inner_base).clone(),
                    SymbolicExpr::Exact(product),
                    budget,
                    cancel,
                    depth + 1,
                );
            }
        }
    }
    if let SymbolicExpr::Quantity {
        magnitude,
        dimension,
    } = &base
    {
        let Some(exponent_value) = exponent_exact else {
            return Err(SymbolicError::Domain(DomainError::NonScalarExponent));
        };
        let new_dimension = if exponent_value.is_integer() {
            let Some(integer) = exponent_value.as_integer() else {
                return Err(SymbolicError::Overflow {
                    what: "dimension exponent",
                });
            };
            let exponent_i8 = i8::try_from(integer)
                .map_err(|_| SymbolicError::Domain(DomainError::DimensionOverflow))?;
            dimension
                .checked_powi(exponent_i8)
                .ok_or(SymbolicError::Domain(DomainError::DimensionOverflow))?
        } else {
            let num = exponent_value.numerator_i128();
            let den = exponent_value.denominator_i128();
            let num_i8 = i8::try_from(num)
                .map_err(|_| SymbolicError::Domain(DomainError::DimensionOverflow))?;
            let den_i8 = i8::try_from(den)
                .map_err(|_| SymbolicError::Domain(DomainError::DimensionOverflow))?;
            let mut out = [0i8; 7];
            for (slot, exponent_part) in out.iter_mut().zip(dimension.0) {
                let scaled = i32::from(exponent_part) * i32::from(num_i8);
                if scaled % i32::from(den_i8) != 0 {
                    return Err(SymbolicError::Domain(DomainError::NonScalarExponent));
                }
                *slot = i8::try_from(scaled / i32::from(den_i8))
                    .map_err(|_| SymbolicError::Domain(DomainError::DimensionOverflow))?;
            }
            Dimension(out)
        };
        let magnitude_expr =
            normalize_pow((**magnitude).clone(), exponent, budget, cancel, depth + 1)?;
        return normalize_quantity(magnitude_expr, new_dimension, budget, cancel, depth);
    }
    Ok(SymbolicExpr::Pow {
        base: Box::new(base),
        exponent: Box::new(exponent),
    })
}

fn normalize_quantity(
    magnitude: SymbolicExpr,
    dimension: Dimension,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
    depth: usize,
) -> Result<SymbolicExpr, SymbolicError> {
    if dimension.is_dimensionless() {
        return Ok(magnitude);
    }
    if let SymbolicExpr::Quantity {
        dimension: inner_dimension,
        ..
    } = &magnitude
    {
        return Err(SymbolicError::Domain(DomainError::DimensionMismatch {
            expected: Dimension::DIMENSIONLESS,
            found: *inner_dimension,
        }));
    }
    let _ = (budget, cancel, depth);
    Ok(SymbolicExpr::Quantity {
        magnitude: Box::new(magnitude),
        dimension,
    })
}

fn normalize_call(
    function: &SymbolicFunction,
    args: Vec<SymbolicExpr>,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
    depth: usize,
) -> Result<SymbolicExpr, SymbolicError> {
    let SymbolicFunction::Builtin(builtin) = function else {
        return Ok(SymbolicExpr::Call {
            function: function.clone(),
            args,
        });
    };
    validate_call(function, &args)?;
    let has_quantity = args
        .iter()
        .any(|arg| matches!(arg, SymbolicExpr::Quantity { .. }));
    match builtin {
        BuiltinFunction::Abs => {
            if let Some(SymbolicExpr::Quantity {
                magnitude,
                dimension,
            }) = args.first()
            {
                let abs_magnitude = normalize_call(
                    &SymbolicFunction::Builtin(BuiltinFunction::Abs),
                    vec![(**magnitude).clone()],
                    budget,
                    cancel,
                    depth + 1,
                )?;
                return normalize_quantity(abs_magnitude, *dimension, budget, cancel, depth);
            }
        }
        BuiltinFunction::Sqrt | BuiltinFunction::Cbrt => {
            if let Some(SymbolicExpr::Quantity {
                magnitude,
                dimension,
            }) = args.first()
            {
                let root = if *builtin == BuiltinFunction::Sqrt {
                    2
                } else {
                    3
                };
                let mut out = [0i8; 7];
                for (slot, exponent) in out.iter_mut().zip(dimension.0) {
                    if i32::from(exponent) % root != 0 {
                        return Err(SymbolicError::Domain(DomainError::NonScalarExponent));
                    }
                    *slot = (i32::from(exponent) / root) as i8;
                }
                let root_magnitude = normalize_call(
                    &SymbolicFunction::Builtin(*builtin),
                    vec![(**magnitude).clone()],
                    budget,
                    cancel,
                    depth + 1,
                )?;
                return normalize_quantity(root_magnitude, Dimension(out), budget, cancel, depth);
            }
        }
        _ if builtin.requires_dimensionless() && has_quantity => {
            for arg in &args {
                if let SymbolicExpr::Quantity { dimension, .. } = arg {
                    return Err(SymbolicError::Domain(DomainError::DimensionMismatch {
                        expected: Dimension::DIMENSIONLESS,
                        found: *dimension,
                    }));
                }
            }
        }
        _ => {}
    }
    if args.len() == 1 && !has_quantity {
        if let SymbolicExpr::Exact(value) = args[0] {
            match builtin {
                BuiltinFunction::Abs => {
                    return Ok(SymbolicExpr::Exact(value.abs(budget)?));
                }
                BuiltinFunction::Sign => {
                    return Ok(SymbolicExpr::Exact(ExactRational::new(
                        i128::from(value.signum()),
                        1,
                    )?));
                }
                BuiltinFunction::Floor | BuiltinFunction::Ceil => {
                    let numerator = value.numerator_i128();
                    let denominator = value.denominator_i128();
                    let quotient = numerator.div_euclid(denominator);
                    let remainder = numerator.rem_euclid(denominator);
                    let result = match builtin {
                        BuiltinFunction::Floor => quotient,
                        BuiltinFunction::Ceil => {
                            if remainder == 0 {
                                quotient
                            } else {
                                quotient
                                    .checked_add(1)
                                    .ok_or(SymbolicError::Overflow { what: "ceil" })?
                            }
                        }
                        _ => quotient,
                    };
                    return Ok(SymbolicExpr::Exact(ExactRational::integer_with_budget(
                        result, budget,
                    )?));
                }
                BuiltinFunction::Sqrt => {
                    if let Some(root) = exact_square_root(value) {
                        return Ok(SymbolicExpr::Exact(root));
                    }
                    if value.is_negative()
                        && let Some(root) = exact_square_root(value.abs(budget)?)
                    {
                        if root == ExactRational::one() {
                            return Ok(SymbolicExpr::Constant(Constant::ImaginaryUnit));
                        }
                        let mut factors = vec![
                            SymbolicExpr::Exact(root),
                            SymbolicExpr::Constant(Constant::ImaginaryUnit),
                        ];
                        factors.sort();
                        return make_product(factors, budget);
                    }
                }
                BuiltinFunction::Cbrt => {
                    if let Some(root) = exact_cube_root(value) {
                        return Ok(SymbolicExpr::Exact(root));
                    }
                }
                BuiltinFunction::Exp if value.is_zero() => {
                    return Ok(SymbolicExpr::Exact(ExactRational::one()));
                }
                BuiltinFunction::Ln | BuiltinFunction::Log10 | BuiltinFunction::Log2
                    if value == ExactRational::one() =>
                {
                    return Ok(SymbolicExpr::Exact(ExactRational::zero()));
                }
                BuiltinFunction::Sin
                | BuiltinFunction::Tan
                | BuiltinFunction::Sinh
                | BuiltinFunction::Tanh
                | BuiltinFunction::Asin
                | BuiltinFunction::Atan
                | BuiltinFunction::Asinh
                    if value.is_zero() =>
                {
                    return Ok(SymbolicExpr::Exact(ExactRational::zero()));
                }
                BuiltinFunction::Cos | BuiltinFunction::Cosh if value.is_zero() => {
                    return Ok(SymbolicExpr::Exact(ExactRational::one()));
                }
                _ => {}
            }
        }
        if let SymbolicExpr::Approx(value) = args[0] {
            match builtin {
                BuiltinFunction::Abs => {
                    return Ok(SymbolicExpr::Approx(ApproxF64::new(value.value().abs())?));
                }
                BuiltinFunction::Sign => {
                    let sign = if value.is_zero() {
                        0.0
                    } else if value.is_negative() {
                        -1.0
                    } else {
                        1.0
                    };
                    return Ok(SymbolicExpr::Approx(ApproxF64::new(sign)?));
                }
                _ => {}
            }
        }
    }
    Ok(SymbolicExpr::Call {
        function: function.clone(),
        args,
    })
}

fn exact_square_root(value: ExactRational) -> Option<ExactRational> {
    if value.is_negative() {
        return None;
    }
    if value.is_zero() {
        return Some(ExactRational::zero());
    }
    let numerator = value.numerator_i128().unsigned_abs();
    let denominator = value.denominator_i128().unsigned_abs();
    let num_root = integer_square_root(numerator)?;
    let den_root = integer_square_root(denominator)?;
    let num_root = i128::try_from(num_root).ok()?;
    let den_root = i128::try_from(den_root).ok()?;
    ExactRational::new(num_root, den_root).ok()
}

fn exact_cube_root(value: ExactRational) -> Option<ExactRational> {
    let negative = value.is_negative();
    let numerator = value.numerator_i128().unsigned_abs();
    let denominator = value.denominator_i128().unsigned_abs();
    let num_root = integer_cube_root(numerator)?;
    let den_root = integer_cube_root(denominator)?;
    let num_root = i128::try_from(num_root).ok()?;
    let den_root = i128::try_from(den_root).ok()?;
    let signed = if negative {
        num_root.checked_neg()?
    } else {
        num_root
    };
    ExactRational::new(signed, den_root).ok()
}

fn integer_square_root(value: u128) -> Option<u128> {
    if value == 0 {
        return Some(0);
    }
    let mut low = 1u128;
    let mut high = 1u128 << ((128 - value.leading_zeros()).div_ceil(2));
    while low <= high {
        let mid = low + (high - low) / 2;
        let square = mid.checked_mul(mid)?;
        match square.cmp(&value) {
            Ordering::Equal => return Some(mid),
            Ordering::Less => low = mid + 1,
            Ordering::Greater => {
                if mid == 0 {
                    break;
                }
                high = mid - 1;
            }
        }
    }
    None
}

fn integer_cube_root(value: u128) -> Option<u128> {
    if value == 0 {
        return Some(0);
    }
    let bits = 128 - value.leading_zeros();
    let mut low = 1u128;
    let mut high = 1u128 << bits.div_ceil(3);
    while low <= high {
        let mid = low + (high - low) / 2;
        let Some(cube) = mid
            .checked_mul(mid)
            .and_then(|square| square.checked_mul(mid))
        else {
            high = mid.saturating_sub(1);
            continue;
        };
        match cube.cmp(&value) {
            Ordering::Equal => return Some(mid),
            Ordering::Less => low = mid + 1,
            Ordering::Greater => {
                if mid == 0 {
                    break;
                }
                high = mid - 1;
            }
        }
    }
    None
}

fn make_sum(
    mut terms: Vec<SymbolicExpr>,
    budget: &SymbolicBudget,
) -> Result<SymbolicExpr, SymbolicError> {
    terms.retain(|term| !term.is_zero());
    terms.sort();
    if terms.len() > budget.max_terms {
        return Err(SymbolicError::limit(
            LimitKind::Terms,
            terms.len(),
            budget.max_terms,
        ));
    }
    match terms.len() {
        0 => Ok(SymbolicExpr::Exact(ExactRational::zero())),
        1 => Ok(terms
            .into_iter()
            .next()
            .unwrap_or(SymbolicExpr::Exact(ExactRational::zero()))),
        _ => Ok(SymbolicExpr::Add(terms)),
    }
}

fn make_product(
    mut factors: Vec<SymbolicExpr>,
    budget: &SymbolicBudget,
) -> Result<SymbolicExpr, SymbolicError> {
    factors.retain(|factor| !factor.is_zero());
    factors.sort();
    if factors.len() > budget.max_terms {
        return Err(SymbolicError::limit(
            LimitKind::Terms,
            factors.len(),
            budget.max_terms,
        ));
    }
    match factors.len() {
        0 => Ok(SymbolicExpr::Exact(ExactRational::one())),
        1 => Ok(factors
            .into_iter()
            .next()
            .unwrap_or(SymbolicExpr::Exact(ExactRational::one()))),
        _ => Ok(SymbolicExpr::Mul(factors)),
    }
}
