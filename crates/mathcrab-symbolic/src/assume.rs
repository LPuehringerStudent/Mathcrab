//! Assumptions, domains, signs, conditions and assumption predicates.

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use mathcrab_units::Dimension;

use crate::assume::range::{Range, bound_value};
use crate::error::{DomainError, SymbolicBudget, SymbolicError};
use crate::exact::ExactRational;
use crate::expr::{BuiltinFunction, Constant, Symbol, SymbolicExpr, SymbolicFunction};

mod range;

pub use range::Relation;

/// Algebraic domain assumptions; defaults to the complex numbers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub enum Domain {
    /// Complex numbers (default; no optimistic real-only identities).
    #[default]
    Complex,
    /// Real numbers.
    Real,
    /// Integers (implies real).
    Integer,
}

impl Domain {
    /// True when the domain implies realness.
    pub const fn is_real(self) -> bool {
        !matches!(self, Self::Complex)
    }

    /// True when the domain implies integrality.
    pub const fn is_integer(self) -> bool {
        matches!(self, Self::Integer)
    }

    /// Merge two domains; returns the stronger compatible domain.
    pub const fn merge(self, other: Self) -> Self {
        match (self, other) {
            (Self::Integer, _) | (_, Self::Integer) => Self::Integer,
            (Self::Real, _) | (_, Self::Real) => Self::Real,
            _ => Self::Complex,
        }
    }

    /// Canonical text name.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Complex => "complex",
            Self::Real => "real",
            Self::Integer => "integer",
        }
    }
}

impl fmt::Display for Domain {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// Sign assumptions, separate from the algebraic domain.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub enum Sign {
    /// Unknown sign.
    #[default]
    Unknown,
    /// Strictly positive.
    Positive,
    /// Strictly negative.
    Negative,
    /// Exactly zero.
    Zero,
    /// Non-negative (zero or positive).
    NonNegative,
    /// Non-positive (zero or negative).
    NonPositive,
}

impl Sign {
    /// True when this sign assumption implies the value is real.
    pub const fn implies_real(self) -> bool {
        !matches!(self, Self::Unknown)
    }

    /// True when this sign assumption implies nonzero.
    pub const fn implies_nonzero(self) -> bool {
        matches!(self, Self::Positive | Self::Negative)
    }

    /// Merge two sign assumptions, detecting contradictions.
    pub const fn merge(self, other: Self) -> Result<Self, &'static str> {
        use Sign::{Negative, NonNegative, NonPositive, Positive, Unknown, Zero};
        match (self, other) {
            (Unknown, value) | (value, Unknown) => Ok(value),
            (Positive, Positive) | (Positive, NonNegative) | (NonNegative, Positive) => {
                Ok(Positive)
            }
            (Negative, Negative) | (Negative, NonPositive) | (NonPositive, Negative) => {
                Ok(Negative)
            }
            (Zero, Zero) | (Zero, NonNegative) | (NonNegative, Zero) => Ok(Zero),
            (Zero, NonPositive) | (NonPositive, Zero) => Ok(Zero),
            (NonNegative, NonNegative) => Ok(NonNegative),
            (NonPositive, NonPositive) => Ok(NonPositive),
            (NonNegative, NonPositive) | (NonPositive, NonNegative) => Ok(Zero),
            (Positive, Negative) | (Negative, Positive) => {
                Err("cannot be both positive and negative")
            }
            (Positive, Zero) | (Zero, Positive) => Err("cannot be both positive and zero"),
            (Negative, Zero) | (Zero, Negative) => Err("cannot be both negative and zero"),
            (Positive, NonPositive) | (NonPositive, Positive) => {
                Err("cannot be both positive and non-positive")
            }
            (Negative, NonNegative) | (NonNegative, Negative) => {
                Err("cannot be both negative and non-negative")
            }
        }
    }
}

impl fmt::Display for Sign {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let text = match self {
            Self::Unknown => "unknown",
            Self::Positive => "positive",
            Self::Negative => "negative",
            Self::Zero => "zero",
            Self::NonNegative => "non-negative",
            Self::NonPositive => "non-positive",
        };
        f.write_str(text)
    }
}

/// Whether an integer is even or odd.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Parity {
    /// A multiple of two.
    Even,
    /// One more than a multiple of two.
    Odd,
}

impl Parity {
    /// Parity of a known integer.
    pub const fn of(value: i128) -> Self {
        if value % 2 == 0 {
            Self::Even
        } else {
            Self::Odd
        }
    }

    /// Canonical text name.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Even => "even",
            Self::Odd => "odd",
        }
    }
}

/// Assumptions attached to one symbol in a [`crate::SymbolicContext`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SymbolAssumptions {
    /// Algebraic domain.
    pub domain: Domain,
    /// Sign constraint.
    pub sign: Sign,
    /// Nonzero constraint.
    pub nonzero: bool,
    /// Declared physical dimension; `None` means dimensionless.
    pub dimension: Option<Dimension>,
    /// Even or odd; implies an integer.
    pub parity: Option<Parity>,
}

impl SymbolAssumptions {
    /// Merge incoming assumptions, enforcing implication closure and detecting
    /// conflicts.
    pub fn merge(&self, incoming: &Self) -> Result<Self, String> {
        let mut domain = self.domain.merge(incoming.domain);
        let mut sign = self.sign.merge(incoming.sign).map_err(str::to_string)?;
        let mut nonzero = self.nonzero || incoming.nonzero;
        if sign.implies_nonzero() {
            nonzero = true;
        }
        if sign == Sign::Zero && nonzero {
            return Err("zero conflicts with nonzero".into());
        }
        if nonzero && sign == Sign::NonNegative {
            sign = Sign::Positive;
        }
        if nonzero && sign == Sign::NonPositive {
            sign = Sign::Negative;
        }
        if sign.implies_real() {
            domain = domain.merge(Domain::Real);
        }
        let dimension = match (self.dimension, incoming.dimension) {
            (None, other) | (other, None) => other,
            (Some(a), Some(b)) => {
                if a == b {
                    Some(a)
                } else {
                    return Err(format!("conflicting dimensions {a} and {b}"));
                }
            }
        };
        let parity = match (self.parity, incoming.parity) {
            (Some(a), Some(b)) if a != b => return Err("cannot be both even and odd".into()),
            (a, b) => a.or(b),
        };
        if parity.is_some() {
            domain = Domain::Integer;
        }
        if parity == Some(Parity::Odd) {
            if sign == Sign::Zero {
                return Err("zero is not odd".into());
            }
            nonzero = true;
        }
        if domain == Domain::Integer
            && let Some(dim) = dimension
            && !dim.is_dimensionless()
        {
            return Err(format!(
                "integer symbols cannot carry physical dimension {dim}"
            ));
        }
        Ok(Self {
            domain,
            sign,
            nonzero,
            dimension,
            parity,
        })
    }
}

/// Context-owned, explicitly passed assumption table.
///
/// Assumptions are never stored globally. Queries combine the optional global
/// (`ALL`) assumptions with per-symbol entries.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct AssumptionSet {
    entries: BTreeMap<Symbol, SymbolAssumptions>,
    global: SymbolAssumptions,
    exclusions: BTreeMap<Symbol, BTreeSet<ExactRational>>,
    global_exclusions: BTreeSet<ExactRational>,
    ranges: BTreeMap<Symbol, Range>,
    global_range: Range,
}

impl AssumptionSet {
    /// Create an empty assumption set.
    pub fn new() -> Self {
        Self::default()
    }

    /// Number of explicit per-symbol assumption entries.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// True when no assumptions or exclusions are present.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
            && self.exclusions.is_empty()
            && self.global == SymbolAssumptions::default()
            && self.global_exclusions.is_empty()
            && self.ranges.is_empty()
            && self.global_range == Range::default()
    }

    /// Explicit per-symbol entries in deterministic symbol order.
    pub fn entries(&self) -> impl Iterator<Item = (&Symbol, &SymbolAssumptions)> {
        self.entries.iter()
    }

    /// Effective assumptions for a symbol (global merged with per-symbol).
    pub fn assumptions_for(&self, symbol: &Symbol) -> SymbolAssumptions {
        let Some(entry) = self.entries.get(symbol) else {
            return self.global.clone();
        };
        self.global.merge(entry).unwrap_or_else(|_| entry.clone())
    }

    /// Merge assumptions for one symbol, leaving the set unchanged on conflict.
    pub fn add(
        &mut self,
        symbol: &Symbol,
        incoming: SymbolAssumptions,
    ) -> Result<(), SymbolicError> {
        let effective = self.assumptions_for(symbol);
        let merged =
            effective
                .merge(&incoming)
                .map_err(|reason| SymbolicError::AssumptionConflict {
                    symbol: symbol.clone(),
                    reason,
                })?;
        self.entries.insert(symbol.clone(), merged);
        Ok(())
    }

    /// Merge global (`ALL`) assumptions, validating compatibility with every
    /// existing symbol entry before committing.
    pub fn add_global(&mut self, incoming: SymbolAssumptions) -> Result<(), SymbolicError> {
        let new_global =
            self.global
                .merge(&incoming)
                .map_err(|reason| SymbolicError::AssumptionConflict {
                    symbol: Symbol::new("ALL"),
                    reason,
                })?;
        for (symbol, entry) in &self.entries {
            let effective =
                new_global
                    .merge(entry)
                    .map_err(|reason| SymbolicError::AssumptionConflict {
                        symbol: symbol.clone(),
                        reason,
                    })?;
            if effective.domain == Domain::Complex && new_global.domain != Domain::Complex {
                return Err(SymbolicError::AssumptionConflict {
                    symbol: symbol.clone(),
                    reason: "conflicting global assumptions".into(),
                });
            }
        }
        self.global = new_global;
        Ok(())
    }

    /// Record an inequality `symbol != value`.
    pub fn exclude(&mut self, symbol: &Symbol, value: ExactRational) -> Result<(), SymbolicError> {
        if value.is_zero() {
            return self.add(
                symbol,
                SymbolAssumptions {
                    nonzero: true,
                    ..SymbolAssumptions::default()
                },
            );
        }
        let effective = self.assumptions_for(symbol);
        if effective.sign == Sign::Zero {
            // Known zero is indeed not equal to any nonzero value.
            return Ok(());
        }
        self.exclusions
            .entry(symbol.clone())
            .or_default()
            .insert(value);
        Ok(())
    }

    /// Record a global inequality for all symbols.
    pub fn exclude_global(&mut self, value: ExactRational) -> Result<(), SymbolicError> {
        if value.is_zero() {
            return self.add_global(SymbolAssumptions {
                nonzero: true,
                ..SymbolAssumptions::default()
            });
        }
        self.global_exclusions.insert(value);
        Ok(())
    }

    /// Add a domain assumption for a symbol.
    pub fn add_domain(&mut self, symbol: &Symbol, domain: Domain) -> Result<(), SymbolicError> {
        self.add(
            symbol,
            SymbolAssumptions {
                domain,
                ..SymbolAssumptions::default()
            },
        )
    }

    /// Add a sign assumption for a symbol.
    pub fn add_sign(&mut self, symbol: &Symbol, sign: Sign) -> Result<(), SymbolicError> {
        self.add(
            symbol,
            SymbolAssumptions {
                sign,
                ..SymbolAssumptions::default()
            },
        )
    }

    /// Add a nonzero assumption for a symbol.
    pub fn add_nonzero(&mut self, symbol: &Symbol) -> Result<(), SymbolicError> {
        self.add(
            symbol,
            SymbolAssumptions {
                nonzero: true,
                ..SymbolAssumptions::default()
            },
        )
    }

    /// Add a dimension assumption for a symbol.
    pub fn add_dimension(
        &mut self,
        symbol: &Symbol,
        dimension: Dimension,
    ) -> Result<(), SymbolicError> {
        self.add(
            symbol,
            SymbolAssumptions {
                dimension: Some(dimension),
                ..SymbolAssumptions::default()
            },
        )
    }

    /// Apply one predicate atomically; on conflict the set is unchanged.
    pub fn add_predicate(&mut self, predicate: &AssumptionPredicate) -> Result<(), SymbolicError> {
        match predicate {
            AssumptionPredicate::Domain { symbol, domain } => match symbol {
                Some(symbol) => self.add_domain(symbol, *domain),
                None => self.add_global(SymbolAssumptions {
                    domain: *domain,
                    ..SymbolAssumptions::default()
                }),
            },
            AssumptionPredicate::Sign { symbol, sign } => match symbol {
                Some(symbol) => self.add_sign(symbol, *sign),
                None => self.add_global(SymbolAssumptions {
                    sign: *sign,
                    ..SymbolAssumptions::default()
                }),
            },
            AssumptionPredicate::NonZero { symbol } => match symbol {
                Some(symbol) => self.add_nonzero(symbol),
                None => self.add_global(SymbolAssumptions {
                    nonzero: true,
                    ..SymbolAssumptions::default()
                }),
            },
            AssumptionPredicate::NotEqual { symbol, value } => self.exclude(symbol, *value),
            AssumptionPredicate::Parity { symbol, parity } => {
                let incoming = SymbolAssumptions {
                    parity: Some(*parity),
                    ..SymbolAssumptions::default()
                };
                match symbol {
                    Some(symbol) => self.add(symbol, incoming),
                    None => self.add_global(incoming),
                }
            }
            AssumptionPredicate::Bound {
                symbol,
                relation,
                value,
            } => self.add_bound(symbol.as_ref(), *relation, value),
            AssumptionPredicate::Between {
                symbol,
                lower,
                upper,
            } => {
                let mut candidate = self.clone();
                candidate.add_bound(symbol.as_ref(), Relation::Greater, lower)?;
                candidate.add_bound(symbol.as_ref(), Relation::Less, upper)?;
                *self = candidate;
                Ok(())
            }
        }
    }

    /// True when `symbol != value` is derivable.
    pub fn is_excluded(&self, symbol: &Symbol, value: ExactRational) -> bool {
        if self.is_zero_symbol(symbol) && !value.is_zero() {
            return true;
        }
        if self.is_nonzero_symbol(symbol) && value.is_zero() {
            return true;
        }
        if self.global_exclusions.contains(&value) {
            return true;
        }
        self.exclusions
            .get(symbol)
            .is_some_and(|values| values.contains(&value))
    }

    /// Domain of a symbol.
    pub fn domain_of_symbol(&self, symbol: &Symbol) -> Domain {
        self.assumptions_for(symbol).domain
    }

    /// Effective sign of a symbol.
    pub fn sign_of_symbol(&self, symbol: &Symbol) -> Sign {
        let assumptions = self.assumptions_for(symbol);
        if assumptions.nonzero && assumptions.sign == Sign::Unknown {
            // Nonzero alone does not determine the sign.
            return Sign::Unknown;
        }
        assumptions.sign
    }

    /// True when a symbol is known real.
    pub fn is_real_symbol(&self, symbol: &Symbol) -> bool {
        let a = self.assumptions_for(symbol);
        a.domain.is_real() || a.sign.implies_real()
    }

    /// True when a symbol is known integer.
    pub fn is_integer_symbol(&self, symbol: &Symbol) -> bool {
        self.assumptions_for(symbol).domain.is_integer()
    }

    /// True when a symbol is known positive.
    pub fn is_positive_symbol(&self, symbol: &Symbol) -> bool {
        self.sign_of_symbol(symbol) == Sign::Positive
    }

    /// True when a symbol is known non-negative.
    pub fn is_nonnegative_symbol(&self, symbol: &Symbol) -> bool {
        matches!(
            self.sign_of_symbol(symbol),
            Sign::Positive | Sign::Zero | Sign::NonNegative
        )
    }

    /// True when a symbol is known negative.
    pub fn is_negative_symbol(&self, symbol: &Symbol) -> bool {
        self.sign_of_symbol(symbol) == Sign::Negative
    }

    /// True when a symbol is known non-positive.
    pub fn is_nonpositive_symbol(&self, symbol: &Symbol) -> bool {
        matches!(
            self.sign_of_symbol(symbol),
            Sign::Negative | Sign::Zero | Sign::NonPositive
        )
    }

    /// True when a symbol is known zero.
    pub fn is_zero_symbol(&self, symbol: &Symbol) -> bool {
        self.sign_of_symbol(symbol) == Sign::Zero
    }

    /// True when a symbol is known nonzero.
    pub fn is_nonzero_symbol(&self, symbol: &Symbol) -> bool {
        let a = self.assumptions_for(symbol);
        a.nonzero || a.sign.implies_nonzero()
    }

    /// Declared dimension of a symbol, if any.
    pub fn dimension_of_symbol(&self, symbol: &Symbol) -> Option<Dimension> {
        self.assumptions_for(symbol).dimension
    }

    /// Whether any symbol, or every symbol by default, has a physical
    /// dimension.
    pub(crate) fn declares_dimensions(&self) -> bool {
        self.global.dimension.is_some()
            || self.entries.values().any(|entry| entry.dimension.is_some())
    }

    /// True when an expression is provably real.
    pub fn is_real(&self, expr: &SymbolicExpr) -> bool {
        self.is_real_inner(expr, 0)
    }

    fn is_real_inner(&self, expr: &SymbolicExpr, depth: usize) -> bool {
        if depth > 256 {
            return false;
        }
        match expr {
            SymbolicExpr::Exact(_) | SymbolicExpr::Approx(_) => true,
            SymbolicExpr::Symbol(symbol) => self.is_real_symbol(symbol),
            SymbolicExpr::Constant(Constant::Pi | Constant::E) => true,
            SymbolicExpr::Constant(Constant::ImaginaryUnit) => false,
            SymbolicExpr::Quantity { magnitude, .. } => self.is_real_inner(magnitude, depth + 1),
            SymbolicExpr::Add(terms) => terms.iter().all(|t| self.is_real_inner(t, depth + 1)),
            SymbolicExpr::Mul(factors) => factors.iter().all(|f| self.is_real_inner(f, depth + 1)),
            SymbolicExpr::Pow { base, exponent } => {
                self.is_real_inner(base, depth + 1) && self.is_real_inner(exponent, depth + 1)
            }
            SymbolicExpr::Call { function, args } => {
                if !args.iter().all(|a| self.is_real_inner(a, depth + 1)) {
                    return false;
                }
                match function {
                    SymbolicFunction::Builtin(builtin) => builtin.is_real(),
                    SymbolicFunction::Named(_) => false,
                }
            }
        }
    }

    /// True when an expression is provably positive.
    pub fn is_positive(&self, expr: &SymbolicExpr) -> bool {
        self.sign_of(expr) == Sign::Positive
    }

    /// True when an expression is provably non-negative.
    pub fn is_nonnegative(&self, expr: &SymbolicExpr) -> bool {
        matches!(
            self.sign_of(expr),
            Sign::Positive | Sign::Zero | Sign::NonNegative
        )
    }

    /// True when an expression is provably negative.
    pub fn is_negative(&self, expr: &SymbolicExpr) -> bool {
        self.sign_of(expr) == Sign::Negative
    }

    /// True when an expression is provably zero.
    pub fn is_zero(&self, expr: &SymbolicExpr) -> bool {
        self.sign_of(expr) == Sign::Zero
    }

    /// True when an expression is provably nonzero.
    pub fn is_nonzero(&self, expr: &SymbolicExpr) -> bool {
        self.is_nonzero_inner(expr, 0)
    }

    fn is_nonzero_inner(&self, expr: &SymbolicExpr, depth: usize) -> bool {
        if depth > 256 {
            return false;
        }
        match expr {
            SymbolicExpr::Exact(value) => !value.is_zero(),
            SymbolicExpr::Approx(value) => !value.is_zero(),
            SymbolicExpr::Symbol(symbol) => self.is_nonzero_symbol(symbol),
            SymbolicExpr::Constant(_) => true,
            SymbolicExpr::Quantity { magnitude, .. } => self.is_nonzero_inner(magnitude, depth + 1),
            SymbolicExpr::Add(_) => {
                let sign = self.sign_of_inner(expr, depth);
                if matches!(sign, Sign::Positive | Sign::Negative) {
                    true
                } else {
                    linear_root(expr).is_some_and(|(symbol, root)| self.is_excluded(&symbol, root))
                }
            }
            SymbolicExpr::Mul(factors) => factors
                .iter()
                .all(|factor| self.is_nonzero_inner(factor, depth + 1)),
            SymbolicExpr::Pow { base, exponent } => {
                if self.is_nonzero_inner(base, depth + 1) {
                    // Integer powers of nonzero values are nonzero.
                    matches!(exponent.as_ref(), SymbolicExpr::Exact(value) if value.is_integer())
                        || self.sign_of_inner(exponent, depth + 1) == Sign::Positive
                } else {
                    false
                }
            }
            SymbolicExpr::Call { function, args } => match function {
                SymbolicFunction::Builtin(builtin) => match builtin {
                    BuiltinFunction::Exp => true,
                    BuiltinFunction::Abs => args
                        .first()
                        .is_some_and(|arg| self.is_nonzero_inner(arg, depth + 1)),
                    BuiltinFunction::Sqrt | BuiltinFunction::Cbrt => args
                        .first()
                        .is_some_and(|arg| self.is_nonzero_inner(arg, depth + 1)),
                    _ => false,
                },
                SymbolicFunction::Named(_) => false,
            },
        }
    }

    /// True when an expression is provably integer-valued.
    pub fn is_integer(&self, expr: &SymbolicExpr) -> bool {
        self.is_integer_inner(expr, 0)
    }

    fn is_integer_inner(&self, expr: &SymbolicExpr, depth: usize) -> bool {
        if depth > 256 {
            return false;
        }
        match expr {
            SymbolicExpr::Exact(value) => value.is_integer(),
            SymbolicExpr::Symbol(symbol) => self.is_integer_symbol(symbol),
            SymbolicExpr::Approx(_) | SymbolicExpr::Constant(_) | SymbolicExpr::Quantity { .. } => {
                false
            }
            SymbolicExpr::Add(terms) | SymbolicExpr::Mul(terms) => terms
                .iter()
                .all(|term| self.is_integer_inner(term, depth + 1)),
            SymbolicExpr::Pow { base, exponent } => {
                self.is_integer_inner(base, depth + 1)
                    && self.is_integer_inner(exponent, depth + 1)
                    && matches!(exponent.as_ref(), SymbolicExpr::Exact(value) if !value.is_negative())
            }
            SymbolicExpr::Call { function, args } => match function {
                SymbolicFunction::Builtin(
                    BuiltinFunction::Abs
                    | BuiltinFunction::Sign
                    | BuiltinFunction::Floor
                    | BuiltinFunction::Ceil,
                ) => args
                    .first()
                    .is_some_and(|arg| self.is_real_inner(arg, depth + 1)),
                _ => false,
            },
        }
    }

    /// Whether a provably integer expression is even or odd, where known.
    pub fn parity_of(&self, expr: &SymbolicExpr) -> Option<Parity> {
        match expr {
            SymbolicExpr::Exact(value) => value.as_integer().map(Parity::of),
            SymbolicExpr::Symbol(symbol) => self.assumptions_for(symbol).parity,
            SymbolicExpr::Add(terms) => {
                let odd = terms.iter().try_fold(0, |odd, term| {
                    Some(odd + i128::from(self.parity_of(term)? == Parity::Odd))
                })?;
                Some(Parity::of(odd))
            }
            SymbolicExpr::Mul(factors) => {
                if !self.is_integer(expr) {
                    return None;
                }
                let parities: Vec<_> = factors.iter().map(|f| self.parity_of(f)).collect();
                if parities.contains(&Some(Parity::Even)) {
                    Some(Parity::Even)
                } else if parities.contains(&None) {
                    None
                } else {
                    Some(Parity::Odd)
                }
            }
            SymbolicExpr::Pow { base, exponent } => match exponent.as_ref() {
                SymbolicExpr::Exact(power) if power.is_integer() && power.is_positive() => {
                    self.parity_of(base)
                }
                _ => None,
            },
            _ => None,
        }
    }

    /// Best-known sign of an expression.
    pub fn sign_of(&self, expr: &SymbolicExpr) -> Sign {
        self.sign_of_inner(expr, 0)
    }

    fn sign_of_inner(&self, expr: &SymbolicExpr, depth: usize) -> Sign {
        if depth > 256 {
            return Sign::Unknown;
        }
        match expr {
            SymbolicExpr::Exact(value) => {
                if value.is_zero() {
                    Sign::Zero
                } else if value.is_negative() {
                    Sign::Negative
                } else {
                    Sign::Positive
                }
            }
            SymbolicExpr::Approx(value) => {
                if value.is_zero() {
                    Sign::Zero
                } else if value.is_negative() {
                    Sign::Negative
                } else {
                    Sign::Positive
                }
            }
            SymbolicExpr::Symbol(symbol) => self.sign_of_symbol(symbol),
            SymbolicExpr::Constant(Constant::Pi | Constant::E) => Sign::Positive,
            SymbolicExpr::Constant(Constant::ImaginaryUnit) => Sign::Unknown,
            SymbolicExpr::Quantity { magnitude, .. } => self.sign_of_inner(magnitude, depth + 1),
            SymbolicExpr::Add(_) => self.sign_of_sum(expr, depth),
            SymbolicExpr::Mul(factors) => {
                let mut sign = Sign::Positive;
                for factor in factors {
                    let factor_sign = self.sign_of_inner(factor, depth + 1);
                    sign = multiply_signs(sign, factor_sign);
                }
                sign
            }
            SymbolicExpr::Pow { base, exponent } => {
                let base_sign = self.sign_of_inner(base, depth + 1);
                match exponent.as_ref() {
                    SymbolicExpr::Exact(value) if value.is_integer() => {
                        if value.is_zero() {
                            return if self.is_nonzero_inner(base, depth + 1) {
                                Sign::Positive
                            } else {
                                Sign::Unknown
                            };
                        }
                        if base_sign == Sign::Positive {
                            return Sign::Positive;
                        }
                        if base_sign == Sign::Negative
                            && let Some(integer) = value.as_integer()
                        {
                            if integer % 2 == 0 {
                                return Sign::Positive;
                            }
                            return Sign::Negative;
                        }
                        Sign::Unknown
                    }
                    _ => {
                        if base_sign == Sign::Positive {
                            Sign::Positive
                        } else {
                            Sign::Unknown
                        }
                    }
                }
            }
            SymbolicExpr::Call { function, args } => match function {
                SymbolicFunction::Builtin(builtin) => match builtin {
                    BuiltinFunction::Exp => Sign::Positive,
                    BuiltinFunction::Abs => {
                        if args
                            .first()
                            .is_some_and(|a| self.sign_of_inner(a, depth + 1) == Sign::Zero)
                        {
                            Sign::Zero
                        } else {
                            Sign::NonNegative
                        }
                    }
                    BuiltinFunction::Sqrt => {
                        let Some(arg) = args.first() else {
                            return Sign::Unknown;
                        };
                        let sign = self.sign_of_inner(arg, depth + 1);
                        if sign == Sign::Zero {
                            Sign::Zero
                        } else if sign == Sign::Positive {
                            Sign::Positive
                        } else if self.is_nonnegative(arg) {
                            Sign::NonNegative
                        } else {
                            Sign::Unknown
                        }
                    }
                    BuiltinFunction::Floor | BuiltinFunction::Ceil => Sign::Unknown,
                    _ => Sign::Unknown,
                },
                SymbolicFunction::Named(_) => Sign::Unknown,
            },
        }
    }

    fn sign_of_sum(&self, expr: &SymbolicExpr, depth: usize) -> Sign {
        let SymbolicExpr::Add(terms) = expr else {
            return Sign::Unknown;
        };
        let mut all_nonnegative = true;
        let mut all_nonpositive = true;
        let mut all_zero = true;
        let mut any_strict_positive = false;
        let mut any_strict_negative = false;
        for term in terms {
            match self.sign_of_inner(term, depth + 1) {
                Sign::Positive => {
                    all_nonpositive = false;
                    all_zero = false;
                    any_strict_positive = true;
                }
                Sign::Negative => {
                    all_nonnegative = false;
                    all_zero = false;
                    any_strict_negative = true;
                }
                Sign::Zero => {}
                Sign::NonNegative => {
                    all_nonpositive = false;
                    all_zero = false;
                }
                Sign::NonPositive => {
                    all_nonnegative = false;
                    all_zero = false;
                }
                Sign::Unknown => {
                    all_nonnegative = false;
                    all_nonpositive = false;
                    all_zero = false;
                }
            }
        }
        if all_zero {
            Sign::Zero
        } else if all_nonnegative && any_strict_positive {
            Sign::Positive
        } else if all_nonpositive && any_strict_negative {
            Sign::Negative
        } else if all_nonnegative {
            Sign::NonNegative
        } else if all_nonpositive {
            Sign::NonPositive
        } else {
            self.sign_from_ranges(terms)
        }
    }

    /// Dimension of an expression, checking consistency.
    pub fn dimension_of(&self, expr: &SymbolicExpr) -> Result<Dimension, SymbolicError> {
        self.dimension_of_inner(expr, 0)
    }

    fn dimension_of_inner(
        &self,
        expr: &SymbolicExpr,
        depth: usize,
    ) -> Result<Dimension, SymbolicError> {
        if depth > 256 {
            return Err(SymbolicError::LimitExceeded {
                kind: crate::error::LimitKind::Depth,
                observed: (depth + 1) as u64,
                allowed: 256,
            });
        }
        match expr {
            SymbolicExpr::Exact(_) | SymbolicExpr::Approx(_) | SymbolicExpr::Constant(_) => {
                Ok(Dimension::DIMENSIONLESS)
            }
            SymbolicExpr::Symbol(symbol) => Ok(self
                .dimension_of_symbol(symbol)
                .unwrap_or(Dimension::DIMENSIONLESS)),
            SymbolicExpr::Quantity {
                magnitude,
                dimension,
            } => {
                if let Some(nested_dimension) = nested_quantity_dimension(magnitude) {
                    let _ = nested_dimension;
                    return Err(SymbolicError::Domain(DomainError::NonScalarExponent));
                }
                let _ = depth;
                Ok(*dimension)
            }
            SymbolicExpr::Add(terms) => {
                let mut expected = Dimension::DIMENSIONLESS;
                let mut first = true;
                for term in terms {
                    let dim = self.dimension_of_inner(term, depth + 1)?;
                    if first {
                        expected = dim;
                        first = false;
                    } else if dim != expected && !term.is_zero() {
                        return Err(SymbolicError::Domain(DomainError::DimensionMismatch {
                            expected,
                            found: dim,
                        }));
                    }
                }
                Ok(expected)
            }
            SymbolicExpr::Mul(factors) => {
                let mut dimension = Dimension::DIMENSIONLESS;
                for factor in factors {
                    let dim = self.dimension_of_inner(factor, depth + 1)?;
                    dimension = dimension
                        .checked_mul(dim)
                        .ok_or(SymbolicError::Domain(DomainError::DimensionOverflow))?;
                }
                Ok(dimension)
            }
            SymbolicExpr::Pow { base, exponent } => {
                let base_dim = self.dimension_of_inner(base, depth + 1)?;
                if base_dim.is_dimensionless() {
                    return Ok(Dimension::DIMENSIONLESS);
                }
                let exponent_dim = self.dimension_of_inner(exponent, depth + 1)?;
                if !exponent_dim.is_dimensionless() {
                    return Err(SymbolicError::Domain(DomainError::NonScalarExponent));
                }
                let SymbolicExpr::Exact(value) = exponent.as_ref() else {
                    return Err(SymbolicError::Domain(DomainError::NonScalarExponent));
                };
                if let Some(integer) = value.as_integer() {
                    let exponent_i8 = i8::try_from(integer)
                        .map_err(|_| SymbolicError::Domain(DomainError::DimensionOverflow))?;
                    base_dim
                        .checked_powi(exponent_i8)
                        .ok_or(SymbolicError::Domain(DomainError::DimensionOverflow))
                } else {
                    let num = value.numerator_i128();
                    let den = value.denominator_i128();
                    let den_i8 = i8::try_from(den)
                        .map_err(|_| SymbolicError::Domain(DomainError::DimensionOverflow))?;
                    let num_i8 = i8::try_from(num)
                        .map_err(|_| SymbolicError::Domain(DomainError::DimensionOverflow))?;
                    let mut out = [0i8; 7];
                    for (slot, exponent_value) in out.iter_mut().zip(base_dim.0) {
                        let scaled = i32::from(exponent_value) * i32::from(num_i8);
                        if scaled % i32::from(den_i8) != 0 {
                            return Err(SymbolicError::Domain(DomainError::NonScalarExponent));
                        }
                        let divided = scaled / i32::from(den_i8);
                        *slot = i8::try_from(divided)
                            .map_err(|_| SymbolicError::Domain(DomainError::DimensionOverflow))?;
                    }
                    Ok(Dimension(out))
                }
            }
            SymbolicExpr::Call { function, args } => {
                let SymbolicFunction::Builtin(builtin) = function else {
                    // Named user functions are inert; treat their result as dimensionless.
                    return Ok(Dimension::DIMENSIONLESS);
                };
                match builtin {
                    BuiltinFunction::Abs => {
                        if let Some(arg) = args.first() {
                            self.dimension_of_inner(arg, depth + 1)
                        } else {
                            Ok(Dimension::DIMENSIONLESS)
                        }
                    }
                    BuiltinFunction::Sqrt | BuiltinFunction::Cbrt => {
                        let Some(arg) = args.first() else {
                            return Ok(Dimension::DIMENSIONLESS);
                        };
                        let dim = self.dimension_of_inner(arg, depth + 1)?;
                        let root = if *builtin == BuiltinFunction::Sqrt {
                            2
                        } else {
                            3
                        };
                        let mut out = [0i8; 7];
                        for (slot, exponent_value) in out.iter_mut().zip(dim.0) {
                            if i32::from(exponent_value) % root != 0 {
                                return Err(SymbolicError::Domain(DomainError::NonScalarExponent));
                            }
                            *slot = (i32::from(exponent_value) / root) as i8;
                        }
                        Ok(Dimension(out))
                    }
                    _ => {
                        for arg in args {
                            let dim = self.dimension_of_inner(arg, depth + 1)?;
                            if !dim.is_dimensionless() {
                                return Err(SymbolicError::Domain(
                                    DomainError::DimensionMismatch {
                                        expected: Dimension::DIMENSIONLESS,
                                        found: dim,
                                    },
                                ));
                            }
                        }
                        Ok(Dimension::DIMENSIONLESS)
                    }
                }
            }
        }
    }

    /// True when a side condition is discharged by the assumptions.
    pub fn discharges(&self, condition: &Condition) -> bool {
        match condition {
            Condition::NonZero(expr) => self.is_nonzero(expr),
            Condition::Positive(expr) => self.is_positive(expr),
            Condition::Real(expr) => self.is_real(expr),
            Condition::Integer(expr) => self.is_integer(expr),
            Condition::NotEqual { lhs, rhs } => {
                if let (SymbolicExpr::Symbol(symbol), SymbolicExpr::Exact(value)) = (lhs, rhs) {
                    self.is_excluded(symbol, *value)
                } else if let (SymbolicExpr::Exact(value), SymbolicExpr::Symbol(symbol)) =
                    (lhs, rhs)
                {
                    self.is_excluded(symbol, *value)
                } else {
                    let difference = SymbolicExpr::Add(vec![
                        lhs.clone(),
                        SymbolicExpr::Mul(vec![
                            SymbolicExpr::Exact(
                                ExactRational::new(-1, 1).unwrap_or(ExactRational::zero()),
                            ),
                            rhs.clone(),
                        ]),
                    ]);
                    if let Ok(normalized) = crate::canonical::normalize_with_budget(
                        &difference,
                        &SymbolicBudget::default(),
                    ) {
                        self.is_nonzero(&normalized)
                    } else {
                        false
                    }
                }
            }
        }
    }
}

fn linear_root(expr: &SymbolicExpr) -> Option<(Symbol, ExactRational)> {
    let SymbolicExpr::Add(terms) = expr else {
        return None;
    };
    if terms.len() != 2 {
        return None;
    }
    let mut constant: Option<ExactRational> = None;
    let mut linear: Option<(Symbol, ExactRational)> = None;
    for term in terms {
        match term {
            SymbolicExpr::Exact(value) => {
                if constant.is_some() {
                    return None;
                }
                constant = Some(*value);
            }
            SymbolicExpr::Symbol(symbol) => {
                if linear.is_some() {
                    return None;
                }
                linear = Some((symbol.clone(), ExactRational::one()));
            }
            SymbolicExpr::Mul(factors) if factors.len() == 2 => {
                let mut coefficient: Option<ExactRational> = None;
                let mut symbol: Option<Symbol> = None;
                for factor in factors {
                    match factor {
                        SymbolicExpr::Exact(value) if coefficient.is_none() => {
                            coefficient = Some(*value);
                        }
                        SymbolicExpr::Symbol(found) if symbol.is_none() => {
                            symbol = Some(found.clone());
                        }
                        _ => return None,
                    }
                }
                let (Some(coefficient), Some(symbol)) = (coefficient, symbol) else {
                    return None;
                };
                if linear.is_some() {
                    return None;
                }
                linear = Some((symbol, coefficient));
            }
            _ => return None,
        }
    }
    let (Some(constant), Some((symbol, coefficient))) = (constant, linear) else {
        return None;
    };
    let budget = SymbolicBudget::default();
    let root = constant.neg(&budget).ok()?.div(coefficient, &budget).ok()?;
    Some((symbol, root))
}

fn nested_quantity_dimension(expr: &SymbolicExpr) -> Option<Dimension> {
    let mut stack = vec![expr];
    while let Some(current) = stack.pop() {
        match current {
            SymbolicExpr::Quantity { dimension, .. } => return Some(*dimension),
            SymbolicExpr::Add(children) | SymbolicExpr::Mul(children) => {
                stack.extend(children.iter());
            }
            SymbolicExpr::Pow { base, exponent } => {
                stack.push(base);
                stack.push(exponent);
            }
            SymbolicExpr::Call { args, .. } => stack.extend(args.iter()),
            _ => {}
        }
    }
    None
}

fn multiply_signs(lhs: Sign, rhs: Sign) -> Sign {
    match (lhs, rhs) {
        (Sign::Zero, _) | (_, Sign::Zero) => Sign::Zero,
        (Sign::Positive, Sign::Positive) | (Sign::Negative, Sign::Negative) => Sign::Positive,
        (Sign::Positive, Sign::Negative) | (Sign::Negative, Sign::Positive) => Sign::Negative,
        (Sign::Positive, Sign::NonNegative) | (Sign::NonNegative, Sign::Positive) => {
            Sign::NonNegative
        }
        (Sign::Negative, Sign::NonPositive) | (Sign::NonPositive, Sign::Negative) => {
            Sign::NonPositive
        }
        (Sign::NonNegative, Sign::NonNegative) => Sign::NonNegative,
        (Sign::NonPositive, Sign::NonPositive) => Sign::NonPositive,
        _ => Sign::Unknown,
    }
}

/// Side condition emitted by simplification or related operations.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Condition {
    /// Expression must be nonzero.
    NonZero(SymbolicExpr),
    /// Expression must be positive.
    Positive(SymbolicExpr),
    /// Expression must be real.
    Real(SymbolicExpr),
    /// Expression must be integer-valued.
    Integer(SymbolicExpr),
    /// `lhs` must not equal `rhs`.
    NotEqual {
        /// Left side.
        lhs: SymbolicExpr,
        /// Right side.
        rhs: SymbolicExpr,
    },
}

fn condition_rank(condition: &Condition) -> u8 {
    match condition {
        Condition::NonZero(_) => 0,
        Condition::Positive(_) => 1,
        Condition::Real(_) => 2,
        Condition::Integer(_) => 3,
        Condition::NotEqual { .. } => 4,
    }
}

impl Ord for Condition {
    fn cmp(&self, other: &Self) -> Ordering {
        let rank = condition_rank(self).cmp(&condition_rank(other));
        if rank != Ordering::Equal {
            return rank;
        }
        match (self, other) {
            (Condition::NonZero(a), Condition::NonZero(b))
            | (Condition::Positive(a), Condition::Positive(b))
            | (Condition::Real(a), Condition::Real(b))
            | (Condition::Integer(a), Condition::Integer(b)) => a.cmp(b),
            (
                Condition::NotEqual { lhs: l1, rhs: r1 },
                Condition::NotEqual { lhs: l2, rhs: r2 },
            ) => l1.cmp(l2).then_with(|| r1.cmp(r2)),
            _ => Ordering::Equal,
        }
    }
}

impl PartialOrd for Condition {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// One predicate accepted by `assume` or [`crate::SymbolicCommand::Assume`].
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum AssumptionPredicate {
    /// Domain predicate (`x = real`, `x = integer`, `x = complex`); `None`
    /// applies to all variables (`ALL`).
    Domain {
        /// Subject symbol, or `None` for `ALL`.
        symbol: Option<Symbol>,
        /// Assumed domain.
        domain: Domain,
    },
    /// Sign predicate (`x > 0`, `x < 0`, `x >= 0`, `x <= 0`, `x = 0`).
    Sign {
        /// Subject symbol, or `None` for `ALL`.
        symbol: Option<Symbol>,
        /// Assumed sign.
        sign: Sign,
    },
    /// Nonzero predicate (`x != 0`).
    NonZero {
        /// Subject symbol, or `None` for `ALL`.
        symbol: Option<Symbol>,
    },
    /// Even or odd integers (`n = even`).
    Parity {
        /// Subject symbol, or `None` for `ALL`.
        symbol: Option<Symbol>,
        /// Assumed parity.
        parity: Parity,
    },
    /// Comparison with a constant other than zero (`x > 3`).
    Bound {
        /// Subject symbol, or `None` for `ALL`.
        symbol: Option<Symbol>,
        /// How the symbol compares with `value`.
        relation: Relation,
        /// Constant real bound.
        value: SymbolicExpr,
    },
    /// Strictly between two constants (`x = RealRange(0, 2)`).
    Between {
        /// Subject symbol, or `None` for `ALL`.
        symbol: Option<Symbol>,
        /// Lower end, not included.
        lower: SymbolicExpr,
        /// Upper end, not included.
        upper: SymbolicExpr,
    },
    /// Inequality with a specific rational value (`x != 1`).
    NotEqual {
        /// Subject symbol.
        symbol: Symbol,
        /// Excluded rational value.
        value: ExactRational,
    },
}

impl fmt::Display for AssumptionPredicate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let subject = |symbol: &Option<Symbol>| {
            symbol
                .as_ref()
                .map_or_else(|| "ALL".to_string(), ToString::to_string)
        };
        match self {
            Self::Domain { symbol, domain } => {
                write!(f, "{} = {}", subject(symbol), domain)
            }
            Self::Sign { symbol, sign } => {
                let name = subject(symbol);
                match sign {
                    Sign::Positive => write!(f, "{name} > 0"),
                    Sign::Negative => write!(f, "{name} < 0"),
                    Sign::Zero => write!(f, "{name} = 0"),
                    Sign::NonNegative => write!(f, "{name} >= 0"),
                    Sign::NonPositive => write!(f, "{name} <= 0"),
                    Sign::Unknown => write!(f, "{name} = unknown"),
                }
            }
            Self::NonZero { symbol } => write!(f, "{} != 0", subject(symbol)),
            Self::NotEqual { symbol, value } => write!(f, "{symbol} != {value}"),
            Self::Parity { symbol, parity } => {
                write!(f, "{} = {}", subject(symbol), parity.name())
            }
            Self::Bound {
                symbol,
                relation,
                value,
            } => write!(
                f,
                "{} {} {}",
                subject(symbol),
                relation.text(),
                crate::render::render_canonical(value)
            ),
            Self::Between {
                symbol,
                lower,
                upper,
            } => write!(
                f,
                "{} = RealRange({}, {})",
                subject(symbol),
                crate::render::render_canonical(lower),
                crate::render::render_canonical(upper)
            ),
        }
    }
}

/// Parse a single assumption predicate such as `x > 0`, `x = real`,
/// `x = integer`, `x != 1`, or `ALL = real`.
pub fn parse_assumption_predicate(text: &str) -> Result<AssumptionPredicate, SymbolicError> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Err(SymbolicError::InvalidInput {
            message: "empty assumption predicate".into(),
        });
    }
    if trimmed.eq_ignore_ascii_case("ALL") {
        return Ok(AssumptionPredicate::Domain {
            symbol: None,
            domain: Domain::Real,
        });
    }
    let operators = ["==", ">=", "<=", "!=", "=", ">", "<"];
    let Some((index, operator)) = operators
        .iter()
        .filter_map(|op| trimmed.find(op).map(|index| (index, *op)))
        .min_by_key(|(index, op)| (*index, usize::MAX - op.len()))
    else {
        return Err(SymbolicError::InvalidInput {
            message: format!("missing relation in assumption predicate '{trimmed}'"),
        });
    };
    let lhs = trimmed[..index].trim();
    let rhs = trimmed[index + operator.len()..].trim();
    if lhs.is_empty() || rhs.is_empty() {
        return Err(SymbolicError::InvalidInput {
            message: format!("incomplete assumption predicate '{trimmed}'"),
        });
    }
    let symbol = if lhs.eq_ignore_ascii_case("ALL") {
        None
    } else {
        if !is_valid_symbol_name(lhs) {
            return Err(SymbolicError::InvalidInput {
                message: format!("invalid symbol name '{lhs}' in assumption"),
            });
        }
        Some(Symbol::new(lhs))
    };
    let normalized_op = match operator {
        "==" => "=",
        other => other,
    };
    if normalized_op == "=" {
        let lower = rhs.to_ascii_lowercase();
        match lower.as_str() {
            "real" => {
                return Ok(AssumptionPredicate::Domain {
                    symbol,
                    domain: Domain::Real,
                });
            }
            "integer" => {
                return Ok(AssumptionPredicate::Domain {
                    symbol,
                    domain: Domain::Integer,
                });
            }
            "complex" => {
                return Ok(AssumptionPredicate::Domain {
                    symbol,
                    domain: Domain::Complex,
                });
            }
            "even" | "odd" => {
                let parity = if lower == "even" {
                    Parity::Even
                } else {
                    Parity::Odd
                };
                return Ok(AssumptionPredicate::Parity { symbol, parity });
            }
            "positive" => {
                return Ok(AssumptionPredicate::Sign {
                    symbol,
                    sign: Sign::Positive,
                });
            }
            "negative" => {
                return Ok(AssumptionPredicate::Sign {
                    symbol,
                    sign: Sign::Negative,
                });
            }
            "nonzero" | "non-zero" => return Ok(AssumptionPredicate::NonZero { symbol }),
            "zero" => {
                return Ok(AssumptionPredicate::Sign {
                    symbol,
                    sign: Sign::Zero,
                });
            }
            _ => {}
        }
        if let Some(arguments) = lower
            .starts_with("realrange")
            .then(|| rhs["realrange".len()..].trim())
            .and_then(|rest| rest.strip_prefix('(')?.strip_suffix(')'))
        {
            let [from, to] = split_arguments(arguments)[..] else {
                return Err(SymbolicError::InvalidInput {
                    message: "RealRange needs a lower and an upper end".into(),
                });
            };
            return Ok(AssumptionPredicate::Between {
                symbol,
                lower: parse_bound(from)?,
                upper: parse_bound(to)?,
            });
        }
        let zero = ExactRational::from_decimal_str(rhs, &SymbolicBudget::default())
            .is_ok_and(|value| value.is_zero());
        if zero {
            return Ok(AssumptionPredicate::Sign {
                symbol,
                sign: Sign::Zero,
            });
        }
        return Err(SymbolicError::Unsupported {
            operation: "assume",
            reason: format!(
                "'{rhs}' is not a set; use real, integer, even, odd, complex or RealRange(a, b)"
            ),
        });
    }
    let exact = ExactRational::from_decimal_str(rhs, &SymbolicBudget::default());
    if normalized_op == "!=" {
        let value = exact.map_err(|_| SymbolicError::InvalidInput {
            message: format!("invalid comparison value '{rhs}' in assumption"),
        })?;
        if value.is_zero() {
            return Ok(AssumptionPredicate::NonZero { symbol });
        }
        let Some(symbol) = symbol else {
            return Err(SymbolicError::InvalidInput {
                message: "ALL != value is not supported".into(),
            });
        };
        return Ok(AssumptionPredicate::NotEqual { symbol, value });
    }
    if !exact.is_ok_and(|value| value.is_zero()) {
        let relation = match normalized_op {
            ">" => Relation::Greater,
            "<" => Relation::Less,
            ">=" => Relation::GreaterOrEqual,
            _ => Relation::LessOrEqual,
        };
        return Ok(AssumptionPredicate::Bound {
            symbol,
            relation,
            value: parse_bound(rhs)?,
        });
    }
    let sign = match normalized_op {
        ">" => Sign::Positive,
        "<" => Sign::Negative,
        ">=" => Sign::NonNegative,
        "<=" => Sign::NonPositive,
        _ => {
            return Err(SymbolicError::InvalidInput {
                message: format!("unknown relation '{operator}' in assumption"),
            });
        }
    };
    Ok(AssumptionPredicate::Sign { symbol, sign })
}

/// Parse a comma-separated predicate list.
pub fn parse_assumption_predicates(text: &str) -> Result<Vec<AssumptionPredicate>, SymbolicError> {
    let mut predicates = Vec::new();
    for part in split_arguments(text) {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        predicates.push(parse_assumption_predicate(part)?);
    }
    if predicates.is_empty() {
        return Err(SymbolicError::InvalidInput {
            message: "assume requires at least one predicate".into(),
        });
    }
    Ok(predicates)
}

/// Split at the commas outside parentheses.
fn split_arguments(text: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut depth = 0_i32;
    let mut start = 0;
    for (index, c) in text.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => depth -= 1,
            ',' if depth == 0 => {
                parts.push(text[start..index].trim());
                start = index + 1;
            }
            _ => {}
        }
    }
    parts.push(text[start..].trim());
    parts
}

/// A constant real number or an infinity.
fn parse_bound(text: &str) -> Result<SymbolicExpr, SymbolicError> {
    let invalid = || SymbolicError::InvalidInput {
        message: format!("'{text}' is not a constant real number"),
    };
    let value = crate::parse::parse_symbolic(text).map_err(|_| invalid())?;
    bound_value(&value).map(|_| value).ok_or_else(invalid)
}

fn is_valid_symbol_name(name: &str) -> bool {
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !(matches!(first, '_' | '¤') || first.is_alphabetic()) {
        return false;
    }
    let mut previous = first;
    chars.all(|ch| {
        let valid = matches!(ch, '_' | '\'' | '′' | '¤')
            || ch.is_alphanumeric()
            || (ch == '∞' && previous == '_');
        previous = ch;
        valid
    })
}

impl BuiltinFunction {
    /// True when the function always maps real arguments to real results.
    pub(crate) const fn is_real(self) -> bool {
        !matches!(self, Self::Asin | Self::Acos | Self::Acosh | Self::Atanh)
    }
}
