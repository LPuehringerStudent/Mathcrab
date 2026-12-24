//! Canonicalization: flattening, ordering, exact/approximate folding,
//! like-term collection, power normalization and dimension checks.

use std::cmp::Ordering;
use std::collections::BTreeMap;

use mathcrab_units::Dimension;

use crate::assume::AssumptionSet;
use crate::error::{
    CancelFlag, DomainError, LimitKind, NoCancel, SymbolicBudget, SymbolicError, checkpoint,
};
use crate::exact::{ApproxF64, ExactRational, check_rational_bits};
use crate::expr::{
    BuiltinFunction, Constant, Symbol, SymbolicExpr, SymbolicFunction, validate_call,
    validate_limits,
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

/// Canonicalize an expression under the default budget.
pub fn normalize(expr: &SymbolicExpr) -> Result<SymbolicExpr, SymbolicError> {
    normalize_with_budget(expr, &SymbolicBudget::default())
}

/// Canonicalize an expression under an explicit budget.
pub fn normalize_with_budget(
    expr: &SymbolicExpr,
    budget: &SymbolicBudget,
) -> Result<SymbolicExpr, SymbolicError> {
    normalize_budgeted_cancel(expr.clone(), budget, &NoCancel)
}

/// Canonicalize an owned expression under an explicit budget with
/// cancellation, reusing its storage.
pub(crate) fn normalize_budgeted_cancel(
    expr: SymbolicExpr,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
) -> Result<SymbolicExpr, SymbolicError> {
    // Recognised polynomials are small and shallow by construction.
    if budget.max_nodes >= MAX_CANONICAL_NODES && is_canonical(&expr, budget) {
        checkpoint(cancel)?;
        return Ok(expr);
    }
    validate_limits(&expr, budget)?;
    normalize_validated(expr, budget, cancel)
}

/// Canonicalize an expression that is already known to be within the limits.
fn normalize_validated(
    expr: SymbolicExpr,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
) -> Result<SymbolicExpr, SymbolicError> {
    let normalized = normalize_inner(expr, budget, cancel, 1)?;
    validate_limits(&normalized, budget)?;
    Ok(normalized)
}

/// Borrowed-input adapter for the owned canonicalizer.
pub(crate) fn normalize_budgeted_cancel_ref(
    expr: &SymbolicExpr,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
) -> Result<SymbolicExpr, SymbolicError> {
    normalize_budgeted_cancel(expr.clone(), budget, cancel)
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
    if units_in_symbolics && assumptions.declares_dimensions() {
        let mapped = inject_dimensions(expr, assumptions, budget, cancel, 1)?;
        return normalize_budgeted_cancel(mapped, budget, cancel);
    }
    normalize_validated(expr.clone(), budget, cancel)
}

// ---------------------------------------------------------------------------
// Recognising expressions that are already canonical
// ---------------------------------------------------------------------------

/// Levels a canonical polynomial can occupy (`Add`, `Mul`, `Mul`, `Pow`,
/// leaf), plus the extra level used while rebuilding coefficients.
const POLYNOMIAL_DEPTH: usize = 6;
/// Longest monomial whose bases are compared pairwise.
const MAX_MONOMIAL_FACTORS: usize = 8;
/// More nodes than any expression accepted by [`is_canonical`] has.
const MAX_CANONICAL_NODES: usize = 1 + MAX_INLINE_TERMS * (3 + 3 * MAX_MONOMIAL_FACTORS);
/// Terms of a sum whose monomial fingerprints are kept on the stack.
const MAX_INLINE_TERMS: usize = 64;

/// Whether `expr` is a number, symbol or polynomial that
/// [`normalize_inner`] is known to return unchanged.
///
/// Results are re-canonicalized at every engine boundary, and most of them are
/// polynomials that are canonical already. Recognising those costs one
/// traversal instead of a full rebuild. The check is conservative: `false`
/// only means that the general path has to run.
fn is_canonical(expr: &SymbolicExpr, budget: &SymbolicBudget) -> bool {
    if budget.max_depth < POLYNOMIAL_DEPTH || budget.max_terms < MAX_INLINE_TERMS {
        return false;
    }
    match expr {
        SymbolicExpr::Exact(value) => check_rational_bits(*value, budget).is_ok(),
        SymbolicExpr::Approx(_) | SymbolicExpr::Symbol(_) | SymbolicExpr::Constant(_) => true,
        SymbolicExpr::Pow { .. } => factor_fingerprint(expr).is_some(),
        SymbolicExpr::Mul(factors) => {
            let factors = match factors.split_first() {
                Some((SymbolicExpr::Exact(value), rest)) => {
                    if !is_proper_coefficient(*value, budget) || rest.is_empty() {
                        return false;
                    }
                    rest
                }
                _ if factors.len() < 2 => return false,
                _ => factors,
            };
            monomial_fingerprint(factors).is_some()
        }
        SymbolicExpr::Add(terms) => is_canonical_sum(terms, budget),
        SymbolicExpr::Call { .. } | SymbolicExpr::Quantity { .. } => false,
    }
}

fn is_proper_coefficient(value: ExactRational, budget: &SymbolicBudget) -> bool {
    !value.is_zero() && value != ExactRational::one() && check_rational_bits(value, budget).is_ok()
}

fn is_canonical_sum(terms: &[SymbolicExpr], budget: &SymbolicBudget) -> bool {
    if !(2..=MAX_INLINE_TERMS).contains(&terms.len())
        || !terms.is_sorted_by(|a, b| a.cmp(b) == Ordering::Less)
    {
        return false;
    }
    let mut fingerprints = [0_u64; MAX_INLINE_TERMS];
    for (slot, term) in fingerprints.iter_mut().zip(terms) {
        let fingerprint = match term {
            SymbolicExpr::Exact(value) if !value.is_zero() => {
                check_rational_bits(*value, budget).ok().map(|()| 0)
            }
            SymbolicExpr::Symbol(_) | SymbolicExpr::Pow { .. } => factor_fingerprint(term),
            SymbolicExpr::Mul(factors) => match factors.as_slice() {
                // Sums keep a coefficient beside its monomial as one factor.
                [SymbolicExpr::Exact(value), monomial] => {
                    if !is_proper_coefficient(*value, budget) {
                        return false;
                    }
                    match monomial {
                        SymbolicExpr::Mul(factors) if factors.len() >= 2 => {
                            monomial_fingerprint(factors)
                        }
                        SymbolicExpr::Symbol(_) | SymbolicExpr::Pow { .. } => {
                            factor_fingerprint(monomial)
                        }
                        _ => None,
                    }
                }
                [_, _, ..] => monomial_fingerprint(factors),
                _ => None,
            },
            _ => None,
        };
        match fingerprint {
            Some(fingerprint) => *slot = fingerprint,
            None => return false,
        }
    }
    // Two terms with the same monomial still have to be collected. A hash
    // collision only sends a canonical sum down the general path.
    let fingerprints = &mut fingerprints[..terms.len()];
    fingerprints.sort_unstable();
    fingerprints.windows(2).all(|pair| pair[0] != pair[1])
}

/// Symbol and exponent of `symbol` or `symbol^n` with an integer `n` outside
/// `{0, 1}`.
fn symbol_power(factor: &SymbolicExpr) -> Option<(&Symbol, i128)> {
    match factor {
        SymbolicExpr::Symbol(symbol) => Some((symbol, 1)),
        SymbolicExpr::Pow { base, exponent } => match (base.as_ref(), exponent.as_ref()) {
            (SymbolicExpr::Symbol(symbol), SymbolicExpr::Exact(value)) => value
                .as_integer()
                .filter(|power| !matches!(power, 0 | 1) && i32::try_from(*power).is_ok())
                .map(|power| (symbol, power)),
            _ => None,
        },
        _ => None,
    }
}

fn factor_fingerprint(factor: &SymbolicExpr) -> Option<u64> {
    let (symbol, power) = symbol_power(factor)?;
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    for byte in symbol.as_str().bytes() {
        hash = (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3);
    }
    // Zero is the fingerprint of the constant term.
    let mixed = (hash ^ (hash >> 29)).wrapping_add((power as u64) << 32 | 1);
    let mixed = mixed.wrapping_mul(0x9e37_79b9_7f4a_7c15);
    Some((mixed ^ (mixed >> 31)) | 1)
}

/// Fingerprint of a canonical coefficient-free monomial: strictly ascending
/// powers of distinct symbols.
fn monomial_fingerprint(factors: &[SymbolicExpr]) -> Option<u64> {
    if factors.len() > MAX_MONOMIAL_FACTORS {
        return None;
    }
    let mut hash = 0_u64;
    for (index, factor) in factors.iter().enumerate() {
        let (symbol, _) = symbol_power(factor)?;
        if index > 0 && factors[index - 1].cmp(factor) != Ordering::Less {
            return None;
        }
        let repeated = factors[..index]
            .iter()
            .any(|earlier| symbol_power(earlier).is_some_and(|(other, _)| other == symbol));
        if repeated {
            return None;
        }
        hash = hash
            .rotate_left(9)
            .wrapping_add(factor_fingerprint(factor)?);
    }
    Some(hash | 1)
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
    expr: SymbolicExpr,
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
    if depth + POLYNOMIAL_DEPTH <= budget.max_depth && is_canonical(&expr, budget) {
        return Ok(expr);
    }
    match expr {
        SymbolicExpr::Exact(value) => {
            check_rational_bits(value, budget)?;
            Ok(expr)
        }
        SymbolicExpr::Approx(_) | SymbolicExpr::Symbol(_) | SymbolicExpr::Constant(_) => Ok(expr),
        SymbolicExpr::Add(children) => {
            let children = normalize_children(children, budget, cancel, depth)?;
            normalize_add(children, budget, cancel, depth)
        }
        SymbolicExpr::Mul(children) => {
            let children = normalize_children(children, budget, cancel, depth)?;
            normalize_mul(children, budget, cancel, depth)
        }
        SymbolicExpr::Pow { base, exponent } => {
            let base = normalize_inner(*base, budget, cancel, depth + 1)?;
            let exponent = normalize_inner(*exponent, budget, cancel, depth + 1)?;
            normalize_pow(base, exponent, budget, cancel, depth)
        }
        SymbolicExpr::Call { function, args } => {
            let args = normalize_children(args, budget, cancel, depth)?;
            validate_call(&function, &args)?;
            normalize_call(&function, args, budget, cancel, depth)
        }
        SymbolicExpr::Quantity {
            magnitude,
            dimension,
        } => {
            let magnitude = normalize_inner(*magnitude, budget, cancel, depth + 1)?;
            normalize_quantity(magnitude, dimension, budget, cancel, depth)
        }
    }
}

/// Restore the canonical form of `expr` after canonical children replaced some
/// of its own. Limits on the whole tree are left to the caller.
pub(crate) fn normalize_root(
    expr: &mut SymbolicExpr,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
    depth: usize,
) -> Result<(), SymbolicError> {
    let owned = std::mem::replace(expr, SymbolicExpr::Constant(Constant::Pi));
    *expr = match owned {
        SymbolicExpr::Add(children) => normalize_add(children, budget, cancel, depth)?,
        SymbolicExpr::Mul(children) => normalize_mul(children, budget, cancel, depth)?,
        SymbolicExpr::Pow { base, exponent } => {
            normalize_pow(*base, *exponent, budget, cancel, depth)?
        }
        SymbolicExpr::Call { function, args } => {
            validate_call(&function, &args)?;
            normalize_call(&function, args, budget, cancel, depth)?
        }
        SymbolicExpr::Quantity {
            magnitude,
            dimension,
        } => normalize_quantity(*magnitude, dimension, budget, cancel, depth)?,
        leaf => leaf,
    };
    Ok(())
}

/// Canonicalize every child in place.
fn normalize_children(
    mut children: Vec<SymbolicExpr>,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
    depth: usize,
) -> Result<Vec<SymbolicExpr>, SymbolicError> {
    for child in &mut children {
        let owned = std::mem::replace(child, SymbolicExpr::Constant(Constant::Pi));
        *child = normalize_inner(owned, budget, cancel, depth + 1)?;
    }
    Ok(children)
}

fn flatten_add(children: Vec<SymbolicExpr>) -> Vec<SymbolicExpr> {
    fn append(children: Vec<SymbolicExpr>, output: &mut Vec<SymbolicExpr>) {
        for child in children {
            match child {
                SymbolicExpr::Add(inner) => append(inner, output),
                other => output.push(other),
            }
        }
    }
    if !children
        .iter()
        .any(|child| matches!(child, SymbolicExpr::Add(_)))
    {
        return children;
    }
    let mut output = Vec::with_capacity(children.len() * 2);
    append(children, &mut output);
    output
}

fn flatten_mul(children: Vec<SymbolicExpr>) -> Vec<SymbolicExpr> {
    fn append(children: Vec<SymbolicExpr>, output: &mut Vec<SymbolicExpr>) {
        for child in children {
            match child {
                SymbolicExpr::Mul(inner) => append(inner, output),
                other => output.push(other),
            }
        }
    }
    if !children
        .iter()
        .any(|child| matches!(child, SymbolicExpr::Mul(_)))
    {
        return children;
    }
    let mut output = Vec::with_capacity(children.len() * 2);
    append(children, &mut output);
    output
}

fn normalize_add(
    children: Vec<SymbolicExpr>,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
    depth: usize,
) -> Result<SymbolicExpr, SymbolicError> {
    let flat = flatten_add(children);
    if flat.len() > budget.max_terms {
        return Err(SymbolicError::limit(
            LimitKind::Terms,
            flat.len(),
            budget.max_terms,
        ));
    }
    let mut dimension_groups: BTreeMap<[i8; 7], Vec<SymbolicExpr>> = BTreeMap::new();
    let mut terms: Vec<(Option<SymbolicExpr>, Num)> = Vec::with_capacity(flat.len());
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
            term if term.is_zero() => {}
            term => {
                let (coefficient, factor) = split_term_coefficient(term, budget, cancel, depth)?;
                if !coefficient.is_zero() {
                    terms.push((factor, coefficient));
                }
            }
        }
    }

    // Collect like terms. The sort is stable, so coefficients of equal factors
    // are still added in source order.
    terms.sort_by(|a, b| a.0.cmp(&b.0));
    let mut dimensionless_terms = Vec::with_capacity(terms.len());
    let mut terms = terms.into_iter().peekable();
    while let Some((factor, first)) = terms.next() {
        let mut coefficient = Num::Exact(ExactRational::zero()).add(first, budget)?;
        while let Some((_, next)) = terms.next_if(|(other, _)| *other == factor) {
            coefficient = coefficient.add(next, budget)?;
        }
        if coefficient.is_zero() {
            continue;
        }
        match factor {
            None => dimensionless_terms.push(coefficient.to_expr()),
            Some(factor) if coefficient.is_one() => dimensionless_terms.push(factor),
            Some(factor) => {
                dimensionless_terms.push(make_product(vec![coefficient.to_expr(), factor], budget)?)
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
        normalize_inner(SymbolicExpr::Add(magnitudes), budget, cancel, depth + 1)?
    };
    normalize_quantity(magnitude, dimension, budget, cancel, depth)
}

/// Split a canonical term into its numeric coefficient and remaining factor.
fn split_term_coefficient(
    term: SymbolicExpr,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
    depth: usize,
) -> Result<(Num, Option<SymbolicExpr>), SymbolicError> {
    if let Some(number) = Num::from_expr(&term) {
        return Ok((number, None));
    }
    let SymbolicExpr::Mul(mut factors) = term else {
        return Ok((Num::one(), Some(term)));
    };
    let mut coefficient = Num::one();
    for number in factors.iter().filter_map(Num::from_expr) {
        coefficient = coefficient.mul(number, budget)?;
    }
    factors.retain(|factor| !factor.is_number());
    let factor = match factors.len() {
        0 | 1 => factors.pop(),
        _ if depth + POLYNOMIAL_DEPTH <= budget.max_depth
            && monomial_fingerprint(&factors).is_some() =>
        {
            Some(SymbolicExpr::Mul(factors))
        }
        _ => Some(normalize_inner(
            SymbolicExpr::Mul(factors),
            budget,
            cancel,
            depth + 1,
        )?),
    };
    Ok((coefficient, factor))
}

/// Base that identifies the power group of a product factor.
fn factor_base(factor: &SymbolicExpr) -> &SymbolicExpr {
    match factor {
        SymbolicExpr::Pow { base, .. } => base,
        _ => factor,
    }
}

/// Exponent of a product factor when it is an exact integer.
fn factor_exponent(factor: &SymbolicExpr) -> Option<ExactRational> {
    match factor {
        SymbolicExpr::Pow { exponent, .. } => match exponent.as_ref() {
            SymbolicExpr::Exact(value) if value.is_integer() => Some(*value),
            _ => None,
        },
        _ => Some(ExactRational::one()),
    }
}

/// Combined exponent of a run of factors with one base, or `None` when the
/// factors have to stay as written (a symbolic or zero exponent, or a total of
/// zero, whose value depends on the base being nonzero).
fn combined_exponent(
    group: &[SymbolicExpr],
    budget: &SymbolicBudget,
) -> Result<Option<ExactRational>, SymbolicError> {
    let mut total = ExactRational::zero();
    for factor in group {
        match factor_exponent(factor) {
            Some(exponent) if !exponent.is_zero() => total = total.add(exponent, budget)?,
            _ => return Ok(None),
        }
    }
    Ok(Some(total).filter(|total| !total.is_zero()))
}

fn normalize_mul(
    children: Vec<SymbolicExpr>,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
    depth: usize,
) -> Result<SymbolicExpr, SymbolicError> {
    let flat = flatten_mul(children);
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

    // Bring powers of one base together; the sort keeps their source order.
    other_factors.sort_by(|a, b| factor_base(a).cmp(factor_base(b)));
    let mut combined: Vec<SymbolicExpr> = Vec::with_capacity(other_factors.len() + 1);
    let mut rest = other_factors.into_iter().peekable();
    while let Some(first) = rest.next() {
        let start = combined.len();
        combined.push(first);
        while let Some(next) =
            rest.next_if(|next| factor_base(next) == factor_base(&combined[start]))
        {
            combined.push(next);
        }
        let single = combined.len() == start + 1;
        if single && !matches!(combined[start], SymbolicExpr::Pow { .. }) {
            continue;
        }
        let Some(exponent) = combined_exponent(&combined[start..], budget)? else {
            continue;
        };
        combined.truncate(start + 1);
        let base = match combined.pop() {
            Some(SymbolicExpr::Pow { base, .. }) => base,
            Some(base) => Box::new(base),
            None => continue,
        };
        combined.push(if exponent == ExactRational::one() {
            *base
        } else {
            SymbolicExpr::Pow {
                base,
                exponent: Box::new(SymbolicExpr::Exact(exponent)),
            }
        });
    }
    if !coefficient.is_one() {
        combined.push(coefficient.to_expr());
    }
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
                let factors = vec![
                    SymbolicExpr::Exact(ExactRational::new(-1, 1)?),
                    SymbolicExpr::Constant(Constant::ImaginaryUnit),
                ];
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
    mut args: Vec<SymbolicExpr>,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
    depth: usize,
) -> Result<SymbolicExpr, SymbolicError> {
    let builtin = match function {
        SymbolicFunction::Builtin(builtin) => builtin,
        SymbolicFunction::Named(name) => {
            let value = crate::special::exact_value(name.as_str(), &args, (budget, cancel))?;
            return Ok(value.unwrap_or_else(|| SymbolicExpr::Call {
                function: function.clone(),
                args,
            }));
        }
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
    if *builtin == BuiltinFunction::Dirac
        && matches!(args.last(), Some(SymbolicExpr::Exact(value)) if !value.is_zero())
    {
        return Ok(SymbolicExpr::Exact(ExactRational::zero()));
    }
    if *builtin == BuiltinFunction::Dirac
        && args.len() == 2
        && matches!(&args[0], SymbolicExpr::Exact(order) if order.is_zero())
    {
        args.remove(0);
    }
    if let (BuiltinFunction::Kronecker, [SymbolicExpr::Exact(m), SymbolicExpr::Exact(n)]) =
        (builtin, args.as_slice())
    {
        return Ok(SymbolicExpr::Exact(ExactRational::integer(i128::from(
            m == n,
        ))?));
    }
    if args.len() == 1 && !has_quantity {
        if let SymbolicExpr::Exact(value) = args[0] {
            match builtin {
                BuiltinFunction::Heaviside => {
                    return Ok(SymbolicExpr::Exact(ExactRational::new(
                        1 + i128::from(value.signum()),
                        2,
                    )?));
                }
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
                        let factors = vec![
                            SymbolicExpr::Exact(root),
                            SymbolicExpr::Constant(Constant::ImaginaryUnit),
                        ];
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::context::SymbolicContext;

    fn parsed(text: &str) -> SymbolicExpr {
        let context = SymbolicContext::default();
        context.parse_expr(text).expect(text)
    }

    #[test]
    fn canonical_polynomials_are_recognised_and_left_alone() {
        let budget = SymbolicBudget::default();
        let context = SymbolicContext::default();
        for text in [
            "x",
            "7/3",
            "x^2",
            "3*x*y^2",
            "x + y + 1",
            "x*y + 2*x*y^2 + 3/4",
            "x^-2 + x^-1 + 5",
        ] {
            let expr = parsed(text);
            assert!(is_canonical(&expr, &budget), "{text}: {expr:?}");
            assert_eq!(
                normalize_inner(expr.clone(), &budget, &NoCancel, 1),
                Ok(expr)
            );
        }
        let power = parsed("(x + y + z + 1)^4");
        let expanded = context.expand(&power, &NoCancel).expect("expand");
        assert!(is_canonical(&expanded, &budget));
        assert_eq!(
            normalize_inner(expanded.clone(), &budget, &NoCancel, 1),
            Ok(expanded)
        );
    }

    #[test]
    fn expressions_that_still_need_work_are_not_called_canonical() {
        let budget = SymbolicBudget::default();
        let (x, y) = (SymbolicExpr::symbol("x"), SymbolicExpr::symbol("y"));
        let number = |value| SymbolicExpr::integer(value).expect("integer");
        let product = |factors: &[&SymbolicExpr]| {
            SymbolicExpr::Mul(factors.iter().copied().cloned().collect())
        };
        for expr in [
            SymbolicExpr::Add(vec![y.clone(), x.clone()]),
            SymbolicExpr::Add(vec![x.clone(), x.clone()]),
            SymbolicExpr::Add(vec![number(1), number(2)]),
            SymbolicExpr::Add(vec![number(0), x.clone()]),
            SymbolicExpr::Add(vec![product(&[&number(2), &x]), product(&[&number(3), &x])]),
            product(&[&number(1), &x]),
            product(&[&y, &x]),
            product(&[&x, &product(&[&x, &y])]),
            SymbolicExpr::Pow {
                base: Box::new(x.clone()),
                exponent: Box::new(number(1)),
            },
        ] {
            assert!(!is_canonical(&expr, &budget), "{expr:?}");
        }
    }
}
