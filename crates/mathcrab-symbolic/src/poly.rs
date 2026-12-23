//! Sparse multivariate polynomials and rational functions over exact rationals.

use std::cmp::Ordering;
use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet};

use crate::canonical::normalize_budgeted_cancel;
use crate::error::{CancelFlag, DomainError, LimitKind, SymbolicBudget, SymbolicError, checkpoint};
use crate::exact::{ExactRational, gcd_u128};
use crate::expr::{Symbol, SymbolicExpr};

/// A monomial key: a sorted map of symbols to non-negative integer exponents.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Monomial {
    factors: Vec<(Symbol, u32)>,
}

impl Monomial {
    /// Construct a canonical monomial, combining duplicate symbols.
    pub fn new(mut factors: Vec<(Symbol, u32)>) -> Result<Self, SymbolicError> {
        factors.sort_by(|a, b| a.0.cmp(&b.0));
        let mut combined: Vec<(Symbol, u32)> = Vec::new();
        for (symbol, exponent) in factors {
            if exponent == 0 {
                continue;
            }
            if let Some(last) = combined.last_mut()
                && last.0 == symbol
            {
                last.1 = last
                    .1
                    .checked_add(exponent)
                    .ok_or(SymbolicError::Overflow {
                        what: "monomial exponent",
                    })?;
                continue;
            }
            combined.push((symbol, exponent));
        }
        Ok(Self { factors: combined })
    }

    /// The unit monomial `1`.
    pub const fn one() -> Self {
        Self {
            factors: Vec::new(),
        }
    }

    /// Monomial `symbol`.
    pub fn symbol(symbol: &Symbol) -> Self {
        Self {
            factors: vec![(symbol.clone(), 1)],
        }
    }

    /// Monomial `symbol^exponent`.
    pub fn power(symbol: &Symbol, exponent: u32) -> Self {
        if exponent == 0 {
            Self::one()
        } else {
            Self {
                factors: vec![(symbol.clone(), exponent)],
            }
        }
    }

    /// Sorted `(symbol, exponent)` pairs.
    pub fn factors(&self) -> &[(Symbol, u32)] {
        &self.factors
    }

    /// Total degree.
    pub fn total_degree(&self) -> u64 {
        self.factors
            .iter()
            .map(|(_, exponent)| u64::from(*exponent))
            .sum()
    }

    /// Exponent of a symbol (`0` when absent).
    pub fn exponent(&self, symbol: &Symbol) -> u32 {
        self.factors
            .binary_search_by(|(candidate, _)| candidate.cmp(symbol))
            .ok()
            .map_or(0, |index| self.factors[index].1)
    }

    /// Symbols occurring in the monomial.
    pub fn variables(&self) -> BTreeSet<Symbol> {
        self.factors
            .iter()
            .map(|(symbol, _)| symbol.clone())
            .collect()
    }

    /// Product of two monomials.
    pub fn multiply(&self, rhs: &Self) -> Result<Self, SymbolicError> {
        if rhs.factors.is_empty() {
            return Ok(self.clone());
        }
        if self.factors.is_empty() {
            return Ok(rhs.clone());
        }
        // Merge the two sorted factor lists.
        let mut factors = Vec::with_capacity(self.factors.len() + rhs.factors.len());
        let (mut lhs, mut rhs) = (self.factors.as_slice(), rhs.factors.as_slice());
        while let ([a, lhs_rest @ ..], [b, rhs_rest @ ..]) = (lhs, rhs) {
            match a.0.cmp(&b.0) {
                Ordering::Less => {
                    factors.push(a.clone());
                    lhs = lhs_rest;
                }
                Ordering::Greater => {
                    factors.push(b.clone());
                    rhs = rhs_rest;
                }
                Ordering::Equal => {
                    let exponent = a.1.checked_add(b.1).ok_or(SymbolicError::Overflow {
                        what: "monomial exponent",
                    })?;
                    factors.push((a.0.clone(), exponent));
                    (lhs, rhs) = (lhs_rest, rhs_rest);
                }
            }
        }
        factors.extend_from_slice(lhs);
        factors.extend_from_slice(rhs);
        Ok(Self { factors })
    }

    /// Monomial power.
    pub fn pow(&self, exponent: u32) -> Result<Self, SymbolicError> {
        let mut factors = Vec::with_capacity(self.factors.len());
        for (symbol, power) in &self.factors {
            factors.push((
                symbol.clone(),
                power.checked_mul(exponent).ok_or(SymbolicError::Overflow {
                    what: "monomial power",
                })?,
            ));
        }
        Self::new(factors)
    }

    /// True when `self` divides `rhs`.
    pub fn divides(&self, rhs: &Self) -> bool {
        self.factors
            .iter()
            .all(|(symbol, exponent)| rhs.exponent(symbol) >= *exponent)
    }

    /// Exact monomial division, returning `None` when not divisible.
    pub fn divide(&self, rhs: &Self) -> Option<Self> {
        if !rhs.divides(self) {
            return None;
        }
        let mut factors = Vec::with_capacity(self.factors.len());
        for (symbol, exponent) in &self.factors {
            let remaining = exponent - rhs.exponent(symbol);
            if remaining > 0 {
                factors.push((symbol.clone(), remaining));
            }
        }
        Some(Self { factors })
    }

    /// Monomial gcd (component-wise minimum exponents).
    pub fn gcd(&self, rhs: &Self) -> Result<Self, SymbolicError> {
        let mut factors = Vec::new();
        for (symbol, exponent) in &self.factors {
            let other = rhs.exponent(symbol);
            let min = (*exponent).min(other);
            if min > 0 {
                factors.push((symbol.clone(), min));
            }
        }
        Ok(Self { factors })
    }
}

impl Ord for Monomial {
    /// Graded lexicographic: by total degree, then the higher exponent of the
    /// earliest differing (lexicographically smaller) symbol is *smaller*.
    fn cmp(&self, other: &Self) -> Ordering {
        let degree = self.total_degree().cmp(&other.total_degree());
        if degree != Ordering::Equal {
            return degree;
        }
        // Both factor lists are sorted by symbol, so the first position where
        // they differ holds the earliest symbol with different exponents.
        for ((lhs, lhs_exponent), (rhs, rhs_exponent)) in self.factors.iter().zip(&other.factors) {
            match lhs.cmp(rhs) {
                Ordering::Less => return Ordering::Less,
                Ordering::Greater => return Ordering::Greater,
                Ordering::Equal if lhs_exponent != rhs_exponent => {
                    return rhs_exponent.cmp(lhs_exponent);
                }
                Ordering::Equal => {}
            }
        }
        // Equal total degrees and equal common prefix leave nothing over.
        Ordering::Equal
    }
}

impl PartialOrd for Monomial {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// Sparse multivariate polynomial over exact rationals.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Poly {
    terms: BTreeMap<Monomial, ExactRational>,
}

fn check_coeff_bits(value: ExactRational, budget: &SymbolicBudget) -> Result<(), SymbolicError> {
    let bits = value
        .numerator()
        .bit_length()
        .max(value.denominator().bit_length());
    if bits > budget.max_integer_bits {
        Err(SymbolicError::LimitExceeded {
            kind: LimitKind::IntegerBits,
            observed: u64::from(bits),
            allowed: u64::from(budget.max_integer_bits),
        })
    } else {
        Ok(())
    }
}

fn insert_term(
    map: &mut BTreeMap<Monomial, ExactRational>,
    monomial: Monomial,
    coefficient: ExactRational,
    budget: &SymbolicBudget,
) -> Result<(), SymbolicError> {
    if coefficient.is_zero() {
        return Ok(());
    }
    check_coeff_bits(coefficient, budget)?;
    let len = map.len();
    match map.entry(monomial) {
        Entry::Occupied(mut entry) => {
            let sum = entry.get().add(coefficient, budget)?;
            if sum.is_zero() {
                entry.remove();
            } else {
                entry.insert(sum);
            }
        }
        Entry::Vacant(entry) => {
            if len >= budget.max_terms {
                return Err(SymbolicError::limit(
                    LimitKind::Terms,
                    len.saturating_add(1),
                    budget.max_terms,
                ));
            }
            entry.insert(coefficient);
        }
    }
    Ok(())
}

impl Poly {
    /// Zero polynomial.
    pub fn zero() -> Self {
        Self::default()
    }

    /// Constant polynomial one.
    pub fn one() -> Self {
        Self::constant(ExactRational::one())
    }

    /// Constant polynomial.
    pub fn constant(coefficient: ExactRational) -> Self {
        if coefficient.is_zero() {
            Self::zero()
        } else {
            Self {
                terms: BTreeMap::from([(Monomial::one(), coefficient)]),
            }
        }
    }

    /// Single monomial term.
    pub fn monomial(monomial: Monomial, coefficient: ExactRational) -> Self {
        if coefficient.is_zero() {
            Self::zero()
        } else {
            Self {
                terms: BTreeMap::from([(monomial, coefficient)]),
            }
        }
    }

    /// Single variable polynomial `symbol`.
    pub fn symbol(symbol: &Symbol) -> Self {
        Self::monomial(Monomial::symbol(symbol), ExactRational::one())
    }

    /// Build a polynomial from a term list, combining like terms.
    pub fn from_terms(terms: Vec<(Monomial, ExactRational)>) -> Result<Self, SymbolicError> {
        let budget = SymbolicBudget::default();
        let mut map = BTreeMap::new();
        for (monomial, coefficient) in terms {
            insert_term(&mut map, monomial, coefficient, &budget)?;
        }
        Ok(Self { terms: map })
    }

    /// Term map in canonical monomial order.
    pub fn terms(&self) -> impl Iterator<Item = (&Monomial, &ExactRational)> {
        self.terms.iter()
    }

    /// Number of nonzero terms.
    pub fn len(&self) -> usize {
        self.terms.len()
    }

    /// True when the polynomial has no terms.
    pub fn is_empty(&self) -> bool {
        self.terms.is_empty()
    }

    /// True when the polynomial is zero.
    pub fn is_zero(&self) -> bool {
        self.terms.is_empty()
    }

    /// True when the polynomial is the constant one.
    pub fn is_one(&self) -> bool {
        self.terms.len() == 1
            && self
                .terms
                .get(&Monomial::one())
                .is_some_and(|value| *value == ExactRational::one())
    }

    /// True when the polynomial has degree zero (including zero).
    pub fn is_constant(&self) -> bool {
        self.terms
            .keys()
            .all(|monomial| monomial.total_degree() == 0)
    }

    /// Constant value when the polynomial is constant.
    pub fn as_constant(&self) -> Option<ExactRational> {
        if self.is_zero() {
            return Some(ExactRational::zero());
        }
        if self.is_constant() {
            self.terms.get(&Monomial::one()).copied()
        } else {
            None
        }
    }

    /// Total degree (`0` for constants and zero).
    pub fn total_degree(&self) -> u32 {
        self.terms
            .keys()
            .map(|monomial| monomial.total_degree())
            .max()
            .and_then(|degree| u32::try_from(degree).ok())
            .unwrap_or(0)
    }

    /// Degree in one variable.
    pub fn degree_in(&self, variable: &Symbol) -> u32 {
        self.terms
            .keys()
            .map(|monomial| monomial.exponent(variable))
            .max()
            .unwrap_or(0)
    }

    /// All variables occurring in the polynomial.
    pub fn variables(&self) -> BTreeSet<Symbol> {
        let mut set = BTreeSet::new();
        for monomial in self.terms.keys() {
            for (symbol, _) in monomial.factors() {
                set.insert(symbol.clone());
            }
        }
        set
    }

    /// Leading term under graded lexicographic order.
    pub fn leading_term(&self) -> Option<(&Monomial, ExactRational)> {
        self.terms
            .iter()
            .next_back()
            .map(|(monomial, coefficient)| (monomial, *coefficient))
    }

    /// Leading coefficient.
    pub fn leading_coefficient(&self) -> Option<ExactRational> {
        self.leading_term().map(|(_, coefficient)| coefficient)
    }

    /// Make the polynomial monic (divide by leading coefficient).
    pub fn monic(
        &self,
        budget: &SymbolicBudget,
        cancel: &dyn CancelFlag,
    ) -> Result<Self, SymbolicError> {
        let Some(leading) = self.leading_coefficient() else {
            return Ok(Self::zero());
        };
        if leading == ExactRational::one() {
            return Ok(self.clone());
        }
        let reciprocal = leading.recip(budget)?;
        self.scale(reciprocal, budget, cancel)
    }

    /// Multiply all coefficients by a rational scalar.
    pub fn scale(
        &self,
        factor: ExactRational,
        budget: &SymbolicBudget,
        cancel: &dyn CancelFlag,
    ) -> Result<Self, SymbolicError> {
        if factor.is_zero() || self.is_zero() {
            return Ok(Self::zero());
        }
        let mut map = BTreeMap::new();
        for (monomial, coefficient) in &self.terms {
            checkpoint(cancel)?;
            let scaled = coefficient.mul(factor, budget)?;
            insert_term(&mut map, monomial.clone(), scaled, budget)?;
        }
        Ok(Self { terms: map })
    }

    /// Negate all coefficients.
    pub fn neg(
        &self,
        budget: &SymbolicBudget,
        cancel: &dyn CancelFlag,
    ) -> Result<Self, SymbolicError> {
        self.scale(
            ExactRational::new_with_budget(-1, 1, budget)?,
            budget,
            cancel,
        )
    }

    /// Polynomial addition.
    pub fn add(
        &self,
        rhs: &Self,
        budget: &SymbolicBudget,
        cancel: &dyn CancelFlag,
    ) -> Result<Self, SymbolicError> {
        let mut sum = self.clone();
        sum.add_assign(rhs, budget, cancel)?;
        Ok(sum)
    }

    fn add_assign(
        &mut self,
        rhs: &Self,
        budget: &SymbolicBudget,
        cancel: &dyn CancelFlag,
    ) -> Result<(), SymbolicError> {
        for (monomial, coefficient) in &rhs.terms {
            checkpoint(cancel)?;
            insert_term(&mut self.terms, monomial.clone(), *coefficient, budget)?;
        }
        Ok(())
    }

    /// Polynomial subtraction.
    pub fn sub(
        &self,
        rhs: &Self,
        budget: &SymbolicBudget,
        cancel: &dyn CancelFlag,
    ) -> Result<Self, SymbolicError> {
        let negative = rhs.neg(budget, cancel)?;
        self.add(&negative, budget, cancel)
    }

    /// Polynomial multiplication.
    pub fn mul(
        &self,
        rhs: &Self,
        budget: &SymbolicBudget,
        cancel: &dyn CancelFlag,
    ) -> Result<Self, SymbolicError> {
        if self.is_zero() || rhs.is_zero() {
            return Ok(Self::zero());
        }
        if rhs.is_one() {
            return Ok(self.clone());
        }
        if self.is_one() {
            return Ok(rhs.clone());
        }
        let mut map = BTreeMap::new();
        for (lhs_monomial, lhs_coeff) in &self.terms {
            checkpoint(cancel)?;
            for (rhs_monomial, rhs_coeff) in &rhs.terms {
                let monomial = lhs_monomial.multiply(rhs_monomial)?;
                let coefficient = lhs_coeff.mul(*rhs_coeff, budget)?;
                insert_term(&mut map, monomial, coefficient, budget)?;
            }
        }
        Ok(Self { terms: map })
    }

    /// Polynomial integer power.
    pub fn pow(
        &self,
        exponent: u32,
        budget: &SymbolicBudget,
        cancel: &dyn CancelFlag,
    ) -> Result<Self, SymbolicError> {
        if exponent == 0 {
            return Ok(Self::one());
        }
        let mut result = Self::one();
        let mut base = self.clone();
        let mut power = exponent;
        while power > 0 {
            checkpoint(cancel)?;
            if power & 1 == 1 {
                result = result.mul(&base, budget, cancel)?;
            }
            power >>= 1;
            if power > 0 {
                base = base.mul(&base, budget, cancel)?;
            }
        }
        Ok(result)
    }

    /// Polynomial long division under the canonical monomial order.
    pub fn div_rem(
        &self,
        divisor: &Self,
        budget: &SymbolicBudget,
        cancel: &dyn CancelFlag,
    ) -> Result<(Self, Self), SymbolicError> {
        if divisor.is_zero() {
            return Err(SymbolicError::Domain(DomainError::DivisionByZero));
        }
        let mut remainder = self.terms.clone();
        let Some((divisor_monomial, divisor_coeff)) = divisor.leading_term() else {
            return Err(SymbolicError::Domain(DomainError::DivisionByZero));
        };
        let mut quotient = BTreeMap::new();
        let mut steps = 0usize;
        while let Some((rem_monomial, rem_coeff)) =
            remainder.iter().next_back().map(|(m, c)| (m.clone(), *c))
        {
            checkpoint(cancel)?;
            steps = steps.saturating_add(1);
            if steps > budget.max_rewrite_steps {
                return Err(SymbolicError::limit(
                    LimitKind::RewriteSteps,
                    steps,
                    budget.max_rewrite_steps,
                ));
            }
            let Some(quotient_monomial) = rem_monomial.divide(divisor_monomial) else {
                break;
            };
            let quotient_coeff = rem_coeff.div(divisor_coeff, budget)?;
            insert_term(
                &mut quotient,
                quotient_monomial.clone(),
                quotient_coeff,
                budget,
            )?;
            for (term_monomial, term_coeff) in &divisor.terms {
                let product_monomial = quotient_monomial.multiply(term_monomial)?;
                let product_coeff = quotient_coeff.mul(*term_coeff, budget)?;
                let negative = product_coeff.neg(budget)?;
                let current = remainder.get(&product_monomial).copied();
                match current {
                    Some(existing) => {
                        let next = existing.add(negative, budget)?;
                        if next.is_zero() {
                            remainder.remove(&product_monomial);
                        } else {
                            remainder.insert(product_monomial, next);
                        }
                    }
                    None => {
                        insert_term(&mut remainder, product_monomial, negative, budget)?;
                    }
                }
            }
            if remainder.len() > budget.max_terms {
                return Err(SymbolicError::limit(
                    LimitKind::Terms,
                    remainder.len(),
                    budget.max_terms,
                ));
            }
            if remainder.len() == self.terms.len().saturating_add(1) && steps > budget.max_terms {
                return Err(SymbolicError::limit(
                    LimitKind::RewriteSteps,
                    steps,
                    budget.max_rewrite_steps,
                ));
            }
        }
        Ok((Self { terms: quotient }, Self { terms: remainder }))
    }

    /// Exact polynomial division, failing if the remainder is nonzero.
    pub fn exact_div(
        &self,
        divisor: &Self,
        budget: &SymbolicBudget,
        cancel: &dyn CancelFlag,
    ) -> Result<Self, SymbolicError> {
        let (quotient, remainder) = self.div_rem(divisor, budget, cancel)?;
        if remainder.is_zero() {
            Ok(quotient)
        } else {
            Err(SymbolicError::InvalidInput {
                message: "polynomial division is not exact".into(),
            })
        }
    }

    /// Evaluate the polynomial at a rational point.
    pub fn evaluate(
        &self,
        variable: &Symbol,
        value: ExactRational,
        budget: &SymbolicBudget,
        cancel: &dyn CancelFlag,
    ) -> Result<ExactRational, SymbolicError> {
        let mut result = ExactRational::zero();
        for (monomial, coefficient) in &self.terms {
            checkpoint(cancel)?;
            let exponent = monomial.exponent(variable);
            let power = value.pow_i32(
                i32::try_from(exponent).map_err(|_| SymbolicError::Overflow {
                    what: "evaluation exponent",
                })?,
                budget,
            )?;
            let term = coefficient.mul(power, budget)?;
            result = result.add(term, budget)?;
        }
        Ok(result)
    }

    /// Monomial gcd of all terms.
    pub fn monomial_gcd(&self) -> Option<Monomial> {
        let mut iter = self.terms.keys();
        let first = iter.next()?.clone();
        let mut current = first;
        for monomial in iter {
            current = current.gcd(monomial).ok()?;
        }
        Some(current)
    }

    fn divide_by_monomial(
        &self,
        monomial: &Monomial,
        budget: &SymbolicBudget,
        cancel: &dyn CancelFlag,
    ) -> Result<Self, SymbolicError> {
        let mut map = BTreeMap::new();
        for (term_monomial, coeff) in &self.terms {
            checkpoint(cancel)?;
            let divided = term_monomial
                .divide(monomial)
                .ok_or(SymbolicError::InvalidInput {
                    message: "monomial does not divide polynomial".into(),
                })?;
            insert_term(&mut map, divided, *coeff, budget)?;
        }
        Ok(Self { terms: map })
    }

    fn split_in_var(&self, variable: &Symbol) -> BTreeMap<u32, Poly> {
        let mut coefficients: BTreeMap<u32, Poly> = BTreeMap::new();
        for (monomial, coefficient) in &self.terms {
            let exponent = monomial.exponent(variable);
            let mut reduced = monomial.clone();
            reduced.factors.retain(|(symbol, _)| symbol != variable);
            // Terms of one power of `variable` are distinct monomials, so what
            // is left of them is distinct too.
            coefficients
                .entry(exponent)
                .or_insert_with(Poly::zero)
                .terms
                .insert(reduced, *coefficient);
        }
        coefficients.retain(|_, poly| !poly.is_zero());
        coefficients
    }

    fn from_coeffs_in_var(
        variable: &Symbol,
        coefficients: BTreeMap<u32, Poly>,
        budget: &SymbolicBudget,
        cancel: &dyn CancelFlag,
    ) -> Result<Self, SymbolicError> {
        let mut map = BTreeMap::new();
        for (exponent, poly) in coefficients {
            checkpoint(cancel)?;
            if poly.is_zero() {
                continue;
            }
            let var_monomial = Monomial::power(variable, exponent);
            for (monomial, coefficient) in &poly.terms {
                let product = monomial.multiply(&var_monomial)?;
                insert_term(&mut map, product, *coefficient, budget)?;
            }
        }
        Ok(Self { terms: map })
    }

    fn content_in_var(
        &self,
        variable: &Symbol,
        budget: &SymbolicBudget,
        cancel: &dyn CancelFlag,
    ) -> Result<Poly, SymbolicError> {
        let coefficients = self.split_in_var(variable);
        let mut gcd_poly: Option<Poly> = None;
        for (_, coefficient) in coefficients {
            checkpoint(cancel)?;
            if coefficient.is_zero() {
                continue;
            }
            gcd_poly = Some(match gcd_poly {
                None => coefficient.monic(budget, cancel)?,
                Some(current) => gcd_recursive(&current, &coefficient, budget, cancel)?,
            });
        }
        Ok(gcd_poly.unwrap_or_else(Poly::zero))
    }

    fn primitive_part_in_var(
        &self,
        variable: &Symbol,
        budget: &SymbolicBudget,
        cancel: &dyn CancelFlag,
    ) -> Result<(Poly, Poly), SymbolicError> {
        let content = self.content_in_var(variable, budget, cancel)?;
        if content.is_zero() || content.is_one() || content.is_constant() {
            return Ok((Poly::one(), self.clone()));
        }
        let coefficients = self.split_in_var(variable);
        let mut divided = BTreeMap::new();
        for (exponent, coefficient) in coefficients {
            checkpoint(cancel)?;
            let quotient = coefficient.exact_div(&content, budget, cancel)?;
            if !quotient.is_zero() {
                divided.insert(exponent, quotient);
            }
        }
        let primitive = Self::from_coeffs_in_var(variable, divided, budget, cancel)?;
        Ok((content, primitive))
    }

    fn pseudo_remainder_in_var(
        &self,
        divisor: &Poly,
        variable: &Symbol,
        budget: &SymbolicBudget,
        cancel: &dyn CancelFlag,
    ) -> Result<Poly, SymbolicError> {
        let mut remainder = self.split_in_var(variable);
        let divisor_coeffs = divisor.split_in_var(variable);
        let Some((&divisor_degree, divisor_leading)) = divisor_coeffs.iter().next_back() else {
            return Err(SymbolicError::Domain(DomainError::DivisionByZero));
        };
        let mut steps = 0usize;
        loop {
            checkpoint(cancel)?;
            let Some((&remainder_degree, _)) = remainder.iter().next_back() else {
                break;
            };
            if remainder_degree < divisor_degree {
                break;
            }
            steps = steps.saturating_add(1);
            if steps > budget.max_rewrite_steps {
                return Err(SymbolicError::limit(
                    LimitKind::RewriteSteps,
                    steps,
                    budget.max_rewrite_steps,
                ));
            }
            let remainder_leading = remainder
                .get(&remainder_degree)
                .cloned()
                .unwrap_or_else(Poly::zero);
            // remainder = divisor_leading * remainder - remainder_leading * x^shift * divisor
            let mut scaled = BTreeMap::new();
            for (exponent, coefficient) in &remainder {
                if coefficient.is_zero() {
                    continue;
                }
                let product = coefficient.mul(divisor_leading, budget, cancel)?;
                if !product.is_zero() {
                    scaled.insert(*exponent, product);
                }
            }
            let shift = remainder_degree - divisor_degree;
            for (divisor_exponent, divisor_coefficient) in &divisor_coeffs {
                let product = remainder_leading.mul(divisor_coefficient, budget, cancel)?;
                if product.is_zero() {
                    continue;
                }
                let target_exponent = shift + divisor_exponent;
                let existing = scaled
                    .get(&target_exponent)
                    .cloned()
                    .unwrap_or_else(Poly::zero);
                let next = existing.sub(&product, budget, cancel)?;
                if next.is_zero() {
                    scaled.remove(&target_exponent);
                } else {
                    scaled.insert(target_exponent, next);
                }
            }
            remainder = scaled;
        }
        Self::from_coeffs_in_var(variable, remainder, budget, cancel)
    }

    /// Polynomial GCD over `Q` (monic under the canonical monomial order).
    ///
    /// Returns zero only when both inputs are zero. Multivariate GCD uses a
    /// recursive primitive pseudo-remainder sequence; all intermediate
    /// polynomials are bounded by the context budget.
    pub fn gcd(
        &self,
        rhs: &Self,
        budget: &SymbolicBudget,
        cancel: &dyn CancelFlag,
    ) -> Result<Self, SymbolicError> {
        gcd_recursive(self, rhs, budget, cancel)
    }

    /// Convert a univariate polynomial to dense ascending rational coefficients.
    pub fn to_univariate(
        &self,
        budget: &SymbolicBudget,
    ) -> Result<Option<(Symbol, Vec<ExactRational>)>, SymbolicError> {
        if self.is_zero() {
            return Ok(None);
        }
        let variables = self.variables();
        if variables.len() != 1 {
            return Ok(None);
        }
        let Some(variable) = variables.into_iter().next() else {
            return Ok(None);
        };
        let degree = self.degree_in(&variable) as usize;
        let length = degree.checked_add(1).ok_or(SymbolicError::Overflow {
            what: "polynomial degree",
        })?;
        if length > budget.max_terms {
            return Err(SymbolicError::limit(
                LimitKind::Terms,
                length,
                budget.max_terms,
            ));
        }
        let mut coefficients = vec![ExactRational::zero(); length];
        for (monomial, coefficient) in &self.terms {
            let exponent = monomial.exponent(&variable) as usize;
            coefficients[exponent] = *coefficient;
        }
        Ok(Some((variable, coefficients)))
    }

    /// Build a polynomial from dense univariate ascending coefficients.
    pub fn from_univariate(
        variable: &Symbol,
        coefficients: &[ExactRational],
        budget: &SymbolicBudget,
    ) -> Result<Self, SymbolicError> {
        if coefficients.len() > budget.max_terms {
            return Err(SymbolicError::limit(
                LimitKind::Terms,
                coefficients.len(),
                budget.max_terms,
            ));
        }
        let mut map = BTreeMap::new();
        for (exponent, coefficient) in coefficients.iter().enumerate() {
            if coefficient.is_zero() {
                continue;
            }
            let exponent = u32::try_from(exponent).map_err(|_| SymbolicError::Overflow {
                what: "polynomial degree",
            })?;
            insert_term(
                &mut map,
                Monomial::power(variable, exponent),
                *coefficient,
                budget,
            )?;
        }
        Ok(Self { terms: map })
    }

    /// Square-free factorization for a univariate polynomial.
    ///
    /// The returned factors are monic and pairwise coprime, each paired with
    /// its multiplicity. Constant content is omitted.
    pub fn square_free_factors(
        &self,
        budget: &SymbolicBudget,
        cancel: &dyn CancelFlag,
    ) -> Result<Vec<(Poly, u32)>, SymbolicError> {
        let Some((variable, coefficients)) = self.to_univariate(budget)? else {
            if self.is_zero() || self.is_constant() {
                return Ok(Vec::new());
            }
            return Err(SymbolicError::Unsupported {
                operation: "square_free_factors",
                reason: "square-free factorization requires a univariate polynomial".into(),
            });
        };
        let factors = uni_square_free(&coefficients, budget, cancel)?;
        let mut output = Vec::new();
        for (dense, multiplicity) in factors {
            output.push((
                Poly::from_univariate(&variable, &dense, budget)?,
                multiplicity,
            ));
        }
        Ok(output)
    }

    /// Factor a polynomial over `Q`.
    ///
    /// Univariate polynomials are factored by extracting rational content,
    /// square-free decomposition, rational roots and degree-two factors over
    /// `Q`; residual higher-degree factors are returned as valid factors.
    /// Multivariate requests support monomial/common-content extraction and
    /// univariate residuals, and return `Unsupported` for non-trivial
    /// multivariate factorization.
    pub fn factor(
        &self,
        budget: &SymbolicBudget,
        cancel: &dyn CancelFlag,
    ) -> Result<Vec<(Poly, u32)>, SymbolicError> {
        if self.is_zero() {
            return Ok(vec![(Poly::zero(), 1)]);
        }
        if self.is_constant() {
            return Ok(vec![(self.clone(), 1)]);
        }
        let variables = self.variables();
        if variables.len() == 1 {
            let Some((variable, coefficients)) = self.to_univariate(budget)? else {
                return Err(SymbolicError::InvalidInput {
                    message: "univariate conversion failed".into(),
                });
            };
            let (content, dense_factors) = factor_univariate_dense(&coefficients, budget, cancel)?;
            let mut output = Vec::new();
            if content != ExactRational::one() {
                output.push((Poly::constant(content), 1));
            }
            for (dense, multiplicity) in dense_factors {
                output.push((
                    Poly::from_univariate(&variable, &dense, budget)?,
                    multiplicity,
                ));
            }
            return Ok(output);
        }
        // Multivariate: extract common monomial factor first.
        let monomial = self
            .monomial_gcd()
            .ok_or_else(|| SymbolicError::InvalidInput {
                message: "zero polynomial has no monomial factor".into(),
            })?;
        let monomial_poly = if monomial == Monomial::one() {
            Poly::one()
        } else {
            Poly::monomial(monomial.clone(), ExactRational::one())
        };
        let residual = self.divide_by_monomial(&monomial, budget, cancel)?;
        let mut output = Vec::new();
        if !monomial_poly.is_one() {
            output.push((monomial_poly, 1));
        }
        if residual.is_constant() {
            let value = residual.as_constant().unwrap_or(ExactRational::zero());
            if value != ExactRational::one() {
                output.push((Poly::constant(value), 1));
            }
            return Ok(output);
        }
        if residual.variables().len() == 1 {
            let factors = residual.factor(budget, cancel)?;
            output.extend(factors);
            return Ok(output);
        }
        Err(SymbolicError::Unsupported {
            operation: "factor",
            reason: "non-trivial multivariate factorization is not supported".into(),
        })
    }

    /// Convert the polynomial back to a canonical expression.
    pub fn to_expr(
        &self,
        budget: &SymbolicBudget,
        cancel: &dyn CancelFlag,
    ) -> Result<SymbolicExpr, SymbolicError> {
        if self.is_zero() {
            return Ok(SymbolicExpr::Exact(ExactRational::zero()));
        }
        let mut terms = Vec::with_capacity(self.terms.len());
        for (monomial, coefficient) in &self.terms {
            checkpoint(cancel)?;
            let mut factors = Vec::with_capacity(monomial.factors().len());
            for (symbol, exponent) in monomial.factors() {
                let symbol = SymbolicExpr::Symbol(symbol.clone());
                factors.push(if *exponent == 1 {
                    symbol
                } else {
                    SymbolicExpr::Pow {
                        base: Box::new(symbol),
                        exponent: Box::new(SymbolicExpr::Exact(
                            ExactRational::integer_with_budget(i128::from(*exponent), budget)?,
                        )),
                    }
                });
            }
            factors.sort_unstable();
            let product = match factors.len() {
                0 | 1 => factors.pop(),
                _ => Some(SymbolicExpr::Mul(factors)),
            };
            let number = SymbolicExpr::Exact(*coefficient);
            terms.push(match product {
                None => number,
                Some(product) if *coefficient == ExactRational::one() => product,
                Some(product) => SymbolicExpr::Mul(vec![number, product]),
            });
        }
        // Already in canonical order, so that canonicalization recognises it.
        terms.sort_unstable();
        let raw = if terms.len() == 1 {
            terms.swap_remove(0)
        } else {
            SymbolicExpr::Add(terms)
        };
        normalize_budgeted_cancel(raw, budget, cancel)
    }

    /// Convert a canonical expression to an unreduced rational function when
    /// it is polynomial/rational over `Q`.
    pub fn from_expr(
        expr: &SymbolicExpr,
        budget: &SymbolicBudget,
        cancel: &dyn CancelFlag,
    ) -> Result<Option<Self>, SymbolicError> {
        let Some(rf) = RationalFunction::from_expr(expr, budget, cancel)? else {
            return Ok(None);
        };
        if rf.denominator.is_one() {
            Ok(Some(rf.numerator))
        } else {
            Ok(None)
        }
    }
}

fn univariate_gcd(
    lhs: &Poly,
    rhs: &Poly,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
) -> Option<Poly> {
    let (variable, lhs) = lhs.to_univariate(budget).ok()??;
    let (_, rhs) = rhs.to_univariate(budget).ok()??;
    let gcd = uni_gcd(&lhs, &rhs, budget, cancel).ok()?;
    Poly::from_univariate(&variable, &gcd, budget).ok()
}

fn gcd_recursive(
    lhs: &Poly,
    rhs: &Poly,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
) -> Result<Poly, SymbolicError> {
    checkpoint(cancel)?;
    if lhs.is_zero() && rhs.is_zero() {
        return Ok(Poly::zero());
    }
    if lhs.is_zero() {
        return rhs.monic(budget, cancel);
    }
    if rhs.is_zero() {
        return lhs.monic(budget, cancel);
    }
    if lhs.is_constant() || rhs.is_constant() {
        return Ok(Poly::one());
    }
    let lhs_vars = lhs.variables();
    let rhs_vars = rhs.variables();
    let common: BTreeSet<Symbol> = lhs_vars.intersection(&rhs_vars).cloned().collect();
    if common.is_empty() {
        return Ok(Poly::one());
    }
    // Two polynomials in one variable: the monic gcd is unique, so Euclid's
    // algorithm on dense coefficients gives the same answer as the general
    // pseudo-remainder sequence. A limit hit on the way falls through to it.
    if lhs_vars.len() == 1
        && rhs_vars.len() == 1
        && let Some(gcd) = univariate_gcd(lhs, rhs, budget, cancel)
    {
        return Ok(gcd);
    }
    // Extract a common monomial factor first.
    let monomial = lhs
        .monomial_gcd()
        .zip(rhs.monomial_gcd())
        .and_then(|(a, b)| a.gcd(&b).ok())
        .unwrap_or_else(Monomial::one);
    let monomial_poly = if monomial == Monomial::one() {
        Poly::one()
    } else {
        Poly::monomial(monomial.clone(), ExactRational::one())
    };
    if !monomial_poly.is_one() {
        let lhs_reduced = lhs.divide_by_monomial(&monomial, budget, cancel)?;
        let rhs_reduced = rhs.divide_by_monomial(&monomial, budget, cancel)?;
        if lhs_reduced.is_constant() || rhs_reduced.is_constant() {
            return monomial_poly.monic(budget, cancel);
        }
        let gcd_reduced = gcd_recursive(&lhs_reduced, &rhs_reduced, budget, cancel)?;
        let product = gcd_reduced.mul(&monomial_poly, budget, cancel)?;
        return product.monic(budget, cancel);
    }
    // Both polynomials have positive degree in this variable.
    let variable =
        common
            .iter()
            .next_back()
            .cloned()
            .ok_or_else(|| SymbolicError::InvalidInput {
                message: "missing gcd variable".into(),
            })?;
    let content_lhs = lhs.content_in_var(&variable, budget, cancel)?;
    let (_, primitive_lhs) = lhs.primitive_part_in_var(&variable, budget, cancel)?;
    let content_rhs = rhs.content_in_var(&variable, budget, cancel)?;
    let (_, primitive_rhs) = rhs.primitive_part_in_var(&variable, budget, cancel)?;
    let content_gcd = gcd_recursive(&content_lhs, &content_rhs, budget, cancel)?;

    let mut a = primitive_lhs;
    let mut b = primitive_rhs;
    let mut steps = 0usize;
    loop {
        checkpoint(cancel)?;
        steps = steps.saturating_add(1);
        if steps > budget.max_rewrite_steps {
            return Err(SymbolicError::limit(
                LimitKind::RewriteSteps,
                steps,
                budget.max_rewrite_steps,
            ));
        }
        if b.is_zero() {
            break;
        }
        if b.is_one() || b.is_constant() {
            a = Poly::one();
            break;
        }
        let remainder = a.pseudo_remainder_in_var(&b, &variable, budget, cancel)?;
        if remainder.is_zero() {
            a = b;
            break;
        }
        let (_, primitive_remainder) =
            remainder.primitive_part_in_var(&variable, budget, cancel)?;
        a = b;
        b = primitive_remainder;
    }
    let primitive_gcd = a.monic(budget, cancel)?;
    let combined = content_gcd.mul(&primitive_gcd, budget, cancel)?;
    combined.monic(budget, cancel)
}

// ---------------------------------------------------------------------------
// Dense univariate helpers over Q
// ---------------------------------------------------------------------------

pub(crate) fn uni_trim(coefficients: &mut Vec<ExactRational>) {
    while coefficients.last().is_some_and(|value| value.is_zero()) {
        coefficients.pop();
    }
}

fn uni_degree(coefficients: &[ExactRational]) -> Option<usize> {
    coefficients.iter().rposition(|value| !value.is_zero())
}

fn uni_is_zero(coefficients: &[ExactRational]) -> bool {
    coefficients.iter().all(|value| value.is_zero())
}

fn uni_is_one(coefficients: &[ExactRational]) -> bool {
    coefficients.len() == 1 && coefficients[0] == ExactRational::one()
}

fn uni_scale(
    coefficients: &[ExactRational],
    factor: ExactRational,
    budget: &SymbolicBudget,
) -> Result<Vec<ExactRational>, SymbolicError> {
    let mut result = Vec::with_capacity(coefficients.len());
    for value in coefficients {
        result.push(value.mul(factor, budget)?);
    }
    uni_trim(&mut result);
    Ok(result)
}

fn uni_monic(
    coefficients: &[ExactRational],
    budget: &SymbolicBudget,
) -> Result<Vec<ExactRational>, SymbolicError> {
    let Some(degree) = uni_degree(coefficients) else {
        return Ok(Vec::new());
    };
    let leading = coefficients[degree];
    if leading == ExactRational::one() {
        let mut result = coefficients[..=degree].to_vec();
        uni_trim(&mut result);
        return Ok(result);
    }
    let reciprocal = leading.recip(budget)?;
    let mut result = coefficients[..=degree].to_vec();
    for value in &mut result {
        *value = value.mul(reciprocal, budget)?;
    }
    uni_trim(&mut result);
    Ok(result)
}

pub(crate) fn uni_div_rem(
    dividend: &[ExactRational],
    divisor: &[ExactRational],
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
) -> Result<(Vec<ExactRational>, Vec<ExactRational>), SymbolicError> {
    let Some(divisor_degree) = uni_degree(divisor) else {
        return Err(SymbolicError::Domain(DomainError::DivisionByZero));
    };
    let mut remainder = dividend.to_vec();
    uni_trim(&mut remainder);
    let Some(dividend_degree) = uni_degree(&remainder) else {
        return Ok((Vec::new(), Vec::new()));
    };
    if dividend_degree < divisor_degree {
        return Ok((Vec::new(), remainder));
    }
    let divisor_leading = divisor[divisor_degree];
    let mut quotient = vec![ExactRational::zero(); dividend_degree - divisor_degree + 1];
    let mut steps = 0usize;
    while let Some(current_degree) = uni_degree(&remainder) {
        checkpoint(cancel)?;
        if current_degree < divisor_degree {
            break;
        }
        steps = steps.saturating_add(1);
        if steps > budget.max_rewrite_steps {
            return Err(SymbolicError::limit(
                LimitKind::RewriteSteps,
                steps,
                budget.max_rewrite_steps,
            ));
        }
        let shift = current_degree - divisor_degree;
        let factor = remainder[current_degree].div(divisor_leading, budget)?;
        quotient[shift] = factor;
        for (index, value) in divisor.iter().enumerate() {
            if value.is_zero() {
                continue;
            }
            let product = factor.mul(*value, budget)?;
            let target = shift + index;
            remainder[target] = remainder[target].sub(product, budget)?;
        }
        uni_trim(&mut remainder);
    }
    uni_trim(&mut quotient);
    if quotient.len() > budget.max_terms {
        return Err(SymbolicError::limit(
            LimitKind::Terms,
            quotient.len(),
            budget.max_terms,
        ));
    }
    Ok((quotient, remainder))
}

pub(crate) fn uni_div_exact(
    dividend: &[ExactRational],
    divisor: &[ExactRational],
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
) -> Result<Vec<ExactRational>, SymbolicError> {
    let (quotient, remainder) = uni_div_rem(dividend, divisor, budget, cancel)?;
    if uni_is_zero(&remainder) {
        Ok(quotient)
    } else {
        Err(SymbolicError::InvalidInput {
            message: "univariate polynomial division is not exact".into(),
        })
    }
}

fn uni_derivative(
    coefficients: &[ExactRational],
    budget: &SymbolicBudget,
) -> Result<Vec<ExactRational>, SymbolicError> {
    if coefficients.len() <= 1 {
        return Ok(Vec::new());
    }
    let mut result = Vec::with_capacity(coefficients.len() - 1);
    for (index, value) in coefficients.iter().enumerate().skip(1) {
        let factor = ExactRational::integer_with_budget(index as i128, budget)?;
        result.push(value.mul(factor, budget)?);
    }
    uni_trim(&mut result);
    Ok(result)
}

fn uni_gcd(
    lhs: &[ExactRational],
    rhs: &[ExactRational],
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
) -> Result<Vec<ExactRational>, SymbolicError> {
    let mut a = lhs.to_vec();
    let mut b = rhs.to_vec();
    uni_trim(&mut a);
    uni_trim(&mut b);
    let mut steps = 0usize;
    while !uni_is_zero(&b) {
        checkpoint(cancel)?;
        steps = steps.saturating_add(1);
        if steps > budget.max_rewrite_steps {
            return Err(SymbolicError::limit(
                LimitKind::RewriteSteps,
                steps,
                budget.max_rewrite_steps,
            ));
        }
        let (_, remainder) = uni_div_rem(&a, &b, budget, cancel)?;
        a = b;
        b = remainder;
    }
    if uni_is_zero(&a) {
        return Ok(Vec::new());
    }
    uni_monic(&a, budget)
}

fn uni_evaluate(
    coefficients: &[ExactRational],
    value: ExactRational,
    budget: &SymbolicBudget,
) -> Result<ExactRational, SymbolicError> {
    let mut result = ExactRational::zero();
    for coefficient in coefficients.iter().rev() {
        result = result.mul(value, budget)?;
        result = result.add(*coefficient, budget)?;
    }
    Ok(result)
}

/// Whether `value` is a root of the polynomial.
fn is_root(
    coefficients: &[ExactRational],
    value: ExactRational,
    budget: &SymbolicBudget,
) -> Result<bool, SymbolicError> {
    if let Some(remainder) = scaled_value(coefficients, value) {
        return Ok(remainder == 0);
    }
    Ok(uni_evaluate(coefficients, value, budget)?.is_zero())
}

/// Integer multiple of the polynomial's value at `p/q`: Horner's rule on
/// `sum(c_k p^k q^(n-k))` needs no reduction to lowest terms. `None` when a
/// coefficient is fractional or an intermediate does not fit.
fn scaled_value(coefficients: &[ExactRational], value: ExactRational) -> Option<i64> {
    let p = i64::try_from(value.numerator_i128()).ok()?;
    let q = i64::try_from(value.denominator_i128()).ok()?;
    let mut scale = 1_i64;
    let mut total = 0_i64;
    for coefficient in coefficients.iter().rev() {
        let coefficient = i64::try_from(coefficient.as_integer()?).ok()?;
        total = total
            .checked_mul(p)?
            .checked_add(coefficient.checked_mul(scale)?)?;
        scale = scale.checked_mul(q)?;
    }
    Some(total)
}

fn uni_square_free(
    coefficients: &[ExactRational],
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
) -> Result<Vec<(Vec<ExactRational>, u32)>, SymbolicError> {
    let mut f = coefficients.to_vec();
    uni_trim(&mut f);
    if uni_is_zero(&f) || uni_degree(&f) == Some(0) {
        return Ok(Vec::new());
    }
    let f = uni_monic(&f, budget)?;
    let derivative = uni_derivative(&f, budget)?;
    let c = uni_gcd(&f, &derivative, budget, cancel)?;
    let mut w = uni_div_exact(&f, &c, budget, cancel)?;
    let mut c = c;
    let mut multiplicity = 1u32;
    let mut output = Vec::new();
    while !uni_is_one(&w) && !uni_is_zero(&w) {
        checkpoint(cancel)?;
        let y = uni_gcd(&w, &c, budget, cancel)?;
        let z = uni_div_exact(&w, &y, budget, cancel)?;
        if !uni_is_one(&z) && !uni_is_zero(&z) {
            output.push((z, multiplicity));
        }
        w = y;
        c = uni_div_exact(&c, &w, budget, cancel)?;
        multiplicity = multiplicity.checked_add(1).ok_or(SymbolicError::Overflow {
            what: "square-free multiplicity",
        })?;
        if multiplicity > budget.max_terms as u32 {
            return Err(SymbolicError::limit(
                LimitKind::RewriteSteps,
                multiplicity as usize,
                budget.max_terms,
            ));
        }
    }
    Ok(output)
}

fn int_sqrt(value: u128) -> Option<u128> {
    if value == 0 {
        return Some(0);
    }
    let mut low = 1u128;
    let mut high = 1u128 << (128 - value.leading_zeros()).div_ceil(2);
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

fn rational_square_root(
    value: ExactRational,
    budget: &SymbolicBudget,
) -> Result<Option<ExactRational>, SymbolicError> {
    if value.is_negative() {
        return Ok(None);
    }
    if value.is_zero() {
        return Ok(Some(ExactRational::zero()));
    }
    let Ok(numerator) = u128::try_from(value.numerator_i128()) else {
        return Ok(None);
    };
    let Ok(denominator) = u128::try_from(value.denominator_i128()) else {
        return Ok(None);
    };
    let (Some(num_root), Some(den_root)) = (int_sqrt(numerator), int_sqrt(denominator)) else {
        return Ok(None);
    };
    let Ok(num_i128) = i128::try_from(num_root) else {
        return Ok(None);
    };
    let Ok(den_i128) = i128::try_from(den_root) else {
        return Ok(None);
    };
    Ok(Some(ExactRational::new_with_budget(
        num_i128, den_i128, budget,
    )?))
}

/// Convert rational coefficients to `(content, primitive integer coefficients)`.
fn primitive_integer_form(
    coefficients: &[ExactRational],
    budget: &SymbolicBudget,
) -> Result<(ExactRational, Vec<i128>), SymbolicError> {
    let mut coeffs = coefficients.to_vec();
    uni_trim(&mut coeffs);
    if coeffs.is_empty() {
        return Ok((ExactRational::zero(), vec![0]));
    }
    let mut lcm = 1u128;
    for value in &coeffs {
        let denominator = value.denominator_i128().unsigned_abs();
        let gcd = gcd_u128(lcm, denominator);
        lcm = (lcm / gcd)
            .checked_mul(denominator)
            .ok_or(SymbolicError::Overflow {
                what: "polynomial denominator lcm",
            })?;
        let bits = 128 - lcm.leading_zeros();
        if bits > budget.max_integer_bits {
            return Err(SymbolicError::limit(
                LimitKind::IntegerBits,
                bits as usize,
                budget.max_integer_bits as usize,
            ));
        }
    }
    let lcm_i128 = i128::try_from(lcm).map_err(|_| SymbolicError::Overflow {
        what: "polynomial denominator lcm",
    })?;
    let mut integers = Vec::with_capacity(coeffs.len());
    for value in &coeffs {
        let scale = lcm_i128 / value.denominator_i128();
        let integer = value
            .numerator_i128()
            .checked_mul(scale)
            .ok_or(SymbolicError::Overflow {
                what: "primitive polynomial coefficient",
            })?;
        integers.push(integer);
    }
    let mut gcd = 0u128;
    for integer in &integers {
        gcd = gcd_u128(gcd, integer.unsigned_abs());
    }
    if gcd == 0 {
        return Ok((ExactRational::zero(), vec![0]));
    }
    let gcd_i128 = i128::try_from(gcd).map_err(|_| SymbolicError::Overflow {
        what: "polynomial content",
    })?;
    let sign = if integers.last().is_some_and(|value| *value < 0) {
        -1i128
    } else {
        1i128
    };
    let mut primitive = Vec::with_capacity(integers.len());
    for integer in integers {
        let value = integer / gcd_i128;
        primitive.push(if sign < 0 {
            value.checked_neg().ok_or(SymbolicError::Overflow {
                what: "primitive polynomial sign",
            })?
        } else {
            value
        });
    }
    let content_numerator = if sign < 0 { -gcd_i128 } else { gcd_i128 };
    let content = ExactRational::new_with_budget(content_numerator, lcm_i128, budget)?;
    Ok((content, primitive))
}

/// Enumerate all positive divisors of `value`, or `None` when the bounded
/// trial-division factorization cannot complete within the budget.
fn bounded_divisors(
    value: u128,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
) -> Result<Option<Vec<u128>>, SymbolicError> {
    let mut remaining = value;
    let mut factors: Vec<(u128, u32)> = Vec::new();
    let trial_limit = (budget.max_rewrite_steps as u64).min(200_000);
    let mut attempts = 0u64;
    let mut candidate = 2u128;
    while candidate <= remaining / candidate {
        checkpoint(cancel)?;
        if attempts >= trial_limit {
            return Ok(None);
        }
        attempts += 1;
        if remaining.is_multiple_of(candidate) {
            let mut exponent = 0u32;
            while remaining.is_multiple_of(candidate) {
                remaining /= candidate;
                exponent += 1;
            }
            factors.push((candidate, exponent));
        }
        candidate = if candidate == 2 { 3 } else { candidate + 2 };
    }
    if remaining > 1 {
        factors.push((remaining, 1));
    }
    let mut divisors = vec![1u128];
    for (prime, exponent) in factors {
        let mut next = Vec::new();
        let mut power = 1u128;
        for _ in 0..=exponent {
            for divisor in &divisors {
                let value = divisor.checked_mul(power).ok_or(SymbolicError::Overflow {
                    what: "divisor enumeration",
                })?;
                next.push(value);
            }
            power = match power.checked_mul(prime) {
                Some(value) => value,
                None => break,
            };
        }
        if next.len() > budget.max_terms {
            return Ok(None);
        }
        next.sort_unstable();
        next.dedup();
        divisors = next;
    }
    divisors.sort_unstable();
    Ok(Some(divisors))
}

fn rational_root_candidates(
    constant: i128,
    leading: i128,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
) -> Result<Option<Vec<ExactRational>>, SymbolicError> {
    let Some(constant_divisors) = bounded_divisors(constant.unsigned_abs(), budget, cancel)? else {
        return Ok(None);
    };
    let Some(leading_divisors) = bounded_divisors(leading.unsigned_abs(), budget, cancel)? else {
        return Ok(None);
    };
    let mut candidates = BTreeSet::new();
    for numerator in &constant_divisors {
        let Ok(numerator_i128) = i128::try_from(*numerator) else {
            return Ok(None);
        };
        for denominator in &leading_divisors {
            let Ok(denominator_i128) = i128::try_from(*denominator) else {
                return Ok(None);
            };
            let positive =
                ExactRational::new_with_budget(numerator_i128, denominator_i128, budget)?;
            candidates.insert(positive);
            candidates.insert(positive.neg(budget)?);
            if candidates.len() > budget.max_terms {
                return Ok(None);
            }
        }
    }
    Ok(Some(candidates.into_iter().collect()))
}

fn factor_squarefree_part(
    sparse: &[ExactRational],
    multiplicity: u32,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
    output: &mut Vec<(Vec<ExactRational>, u32)>,
) -> Result<(), SymbolicError> {
    let mut current = sparse.to_vec();
    uni_trim(&mut current);
    if uni_degree(&current).is_none() || uni_degree(&current) == Some(0) {
        return Ok(());
    }
    // Extract rational roots when the primitive integer coefficients are
    // available and divisor enumeration completes.
    let (_, primitive) = primitive_integer_form(&current, budget)?;
    if primitive.len() >= 2 && primitive[0] != 0 {
        let constant = primitive[0];
        let leading = *primitive
            .last()
            .ok_or_else(|| SymbolicError::InvalidInput {
                message: "missing leading coefficient".into(),
            })?;
        if let Some(candidates) = rational_root_candidates(constant, leading, budget, cancel)? {
            for root in candidates {
                checkpoint(cancel)?;
                if uni_degree(&current).is_none() || uni_degree(&current) == Some(0) {
                    break;
                }
                if is_root(&current, root, budget)? {
                    let negative = root.neg(budget)?;
                    let linear = vec![negative, ExactRational::one()];
                    current = uni_div_exact(&current, &linear, budget, cancel)?;
                    output.push((linear, multiplicity));
                }
            }
        }
    }
    let Some(degree) = uni_degree(&current) else {
        return Ok(());
    };
    match degree {
        0 => Ok(()),
        1 => {
            let leading = current[1];
            let root = current[0].neg(budget)?.div(leading, budget)?;
            output.push((vec![root.neg(budget)?, ExactRational::one()], multiplicity));
            Ok(())
        }
        2 => {
            let c = current[0];
            let b = current[1];
            let a = current[2];
            let discriminant = b.mul(b, budget)?.sub(
                ExactRational::integer_with_budget(4, budget)?
                    .mul(a, budget)?
                    .mul(c, budget)?,
                budget,
            )?;
            if let Some(root_disc) = rational_square_root(discriminant, budget)? {
                let denominator = ExactRational::integer_with_budget(2, budget)?.mul(a, budget)?;
                let root_one = b
                    .neg(budget)?
                    .sub(root_disc, budget)?
                    .div(denominator, budget)?;
                let root_two = b
                    .neg(budget)?
                    .add(root_disc, budget)?
                    .div(denominator, budget)?;
                if root_one == root_two {
                    output.push((
                        vec![root_one.neg(budget)?, ExactRational::one()],
                        multiplicity,
                    ));
                } else {
                    output.push((
                        vec![root_one.neg(budget)?, ExactRational::one()],
                        multiplicity,
                    ));
                    output.push((
                        vec![root_two.neg(budget)?, ExactRational::one()],
                        multiplicity,
                    ));
                }
            } else {
                output.push((current, multiplicity));
            }
            Ok(())
        }
        _ => {
            output.push((current, multiplicity));
            Ok(())
        }
    }
}

pub(crate) type DenseFactorization = Vec<(Vec<ExactRational>, u32)>;

pub(crate) fn factor_univariate_dense(
    coefficients: &[ExactRational],
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
) -> Result<(ExactRational, DenseFactorization), SymbolicError> {
    let mut coeffs = coefficients.to_vec();
    uni_trim(&mut coeffs);
    if coeffs.is_empty() {
        return Ok((ExactRational::zero(), Vec::new()));
    }
    let (mut content, primitive) = primitive_integer_form(&coeffs, budget)?;
    if primitive.len() <= 1 {
        return Ok((content, Vec::new()));
    }
    let mut dense: Vec<ExactRational> = primitive
        .into_iter()
        .map(|value| ExactRational::integer_with_budget(value, budget))
        .collect::<Result<_, _>>()?;
    let leading = dense
        .last()
        .copied()
        .ok_or_else(|| SymbolicError::InvalidInput {
            message: "missing leading coefficient".into(),
        })?;
    if leading != ExactRational::one() {
        content = content.mul(leading, budget)?;
        let reciprocal = leading.recip(budget)?;
        dense = uni_scale(&dense, reciprocal, budget)?;
    }
    let mut output = Vec::new();
    // Strip powers of x (root 0).
    let mut zero_multiplicity = 0u32;
    while dense.first().is_some_and(|value| value.is_zero()) {
        dense.remove(0);
        zero_multiplicity = zero_multiplicity.saturating_add(1);
    }
    if zero_multiplicity > 0 {
        output.push((
            vec![ExactRational::zero(), ExactRational::one()],
            zero_multiplicity,
        ));
    }
    if dense.len() <= 1 {
        // Constant after stripping x powers.
        return Ok((content, output));
    }
    let square_free = uni_square_free(&dense, budget, cancel)?;
    for (part, multiplicity) in square_free {
        factor_squarefree_part(&part, multiplicity, budget, cancel, &mut output)?;
    }
    // Merge equal factors by adding multiplicities.
    let mut merged: Vec<(Vec<ExactRational>, u32)> = Vec::new();
    for (factor, multiplicity) in output {
        if let Some(existing) = merged.iter_mut().find(|(other, _)| *other == factor) {
            existing.1 = existing.1.saturating_add(multiplicity);
        } else {
            merged.push((factor, multiplicity));
        }
    }
    Ok((content, merged))
}

// ---------------------------------------------------------------------------
// Rational functions
// ---------------------------------------------------------------------------

/// Rational function `numerator / denominator` over `Poly`.
///
/// `new` returns a canonical reduced rational function (nonzero denominator
/// normalized to leading coefficient 1, gcd cancelled). Use
/// `from_parts_unreduced` / `reduce` when cancelled factors must be reported
/// as symbolic side conditions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RationalFunction {
    /// Numerator polynomial.
    pub numerator: Poly,
    /// Nonzero denominator polynomial.
    pub denominator: Poly,
}

impl RationalFunction {
    /// Zero rational function.
    pub fn zero() -> Self {
        Self {
            numerator: Poly::zero(),
            denominator: Poly::one(),
        }
    }

    /// Constant rational function.
    pub fn constant(value: ExactRational) -> Self {
        Self::from_parts_unreduced(
            Poly::constant(value),
            Poly::one(),
            &SymbolicBudget::default(),
        )
        .unwrap_or_else(|_| Self::zero())
    }

    /// Build an unreduced rational function with canonical denominator sign
    /// and leading coefficient 1.
    pub fn from_parts_unreduced(
        numerator: Poly,
        denominator: Poly,
        budget: &SymbolicBudget,
    ) -> Result<Self, SymbolicError> {
        if denominator.is_zero() {
            return Err(SymbolicError::Domain(DomainError::DivisionByZero));
        }
        if numerator.is_zero() {
            return Ok(Self::zero());
        }
        let leading = denominator
            .leading_coefficient()
            .ok_or(SymbolicError::Domain(DomainError::DivisionByZero))?;
        if leading == ExactRational::one() {
            return Ok(Self {
                numerator,
                denominator,
            });
        }
        let reciprocal = leading.recip(budget)?;
        let no_cancel = crate::error::NoCancel;
        let numerator = numerator.scale(reciprocal, budget, &no_cancel)?;
        let denominator = denominator.scale(reciprocal, budget, &no_cancel)?;
        Ok(Self {
            numerator,
            denominator,
        })
    }

    /// Canonical reduced rational function (gcd cancelled as field elements).
    pub fn new(
        numerator: Poly,
        denominator: Poly,
        budget: &SymbolicBudget,
        cancel: &dyn CancelFlag,
    ) -> Result<Self, SymbolicError> {
        let unreduced = Self::from_parts_unreduced(numerator, denominator, budget)?;
        let (reduced, _) = unreduced.reduce(budget, cancel)?;
        Ok(reduced)
    }

    /// Reduce by polynomial gcd, returning the canceled nonconstant gcd (if
    /// any) so callers can attach side conditions.
    pub fn reduce(
        &self,
        budget: &SymbolicBudget,
        cancel: &dyn CancelFlag,
    ) -> Result<(Self, Option<Poly>), SymbolicError> {
        if self.numerator.is_zero() {
            return Ok((Self::zero(), None));
        }
        let gcd = self.numerator.gcd(&self.denominator, budget, cancel)?;
        if gcd.is_constant() || gcd.is_zero() {
            return Ok((self.clone(), None));
        }
        let numerator = self.numerator.exact_div(&gcd, budget, cancel)?;
        let denominator = self.denominator.exact_div(&gcd, budget, cancel)?;
        let reduced = Self::from_parts_unreduced(numerator, denominator, budget)?;
        Ok((reduced, Some(gcd.monic(budget, cancel)?)))
    }

    /// Addition.
    pub fn add(
        &self,
        rhs: &Self,
        budget: &SymbolicBudget,
        cancel: &dyn CancelFlag,
    ) -> Result<Self, SymbolicError> {
        if self.denominator.is_one() && rhs.denominator.is_one() {
            return Ok(Self {
                numerator: self.numerator.add(&rhs.numerator, budget, cancel)?,
                denominator: Poly::one(),
            });
        }
        let lhs_num = self.numerator.mul(&rhs.denominator, budget, cancel)?;
        let rhs_num = rhs.numerator.mul(&self.denominator, budget, cancel)?;
        let numerator = lhs_num.add(&rhs_num, budget, cancel)?;
        let denominator = self.denominator.mul(&rhs.denominator, budget, cancel)?;
        Self::from_parts_unreduced(numerator, denominator, budget)
    }

    /// Subtraction.
    pub fn sub(
        &self,
        rhs: &Self,
        budget: &SymbolicBudget,
        cancel: &dyn CancelFlag,
    ) -> Result<Self, SymbolicError> {
        let negative = Self::from_parts_unreduced(
            rhs.numerator.neg(budget, cancel)?,
            rhs.denominator.clone(),
            budget,
        )?;
        self.add(&negative, budget, cancel)
    }

    /// Multiplication.
    pub fn mul(
        &self,
        rhs: &Self,
        budget: &SymbolicBudget,
        cancel: &dyn CancelFlag,
    ) -> Result<Self, SymbolicError> {
        let numerator = self.numerator.mul(&rhs.numerator, budget, cancel)?;
        let denominator = self.denominator.mul(&rhs.denominator, budget, cancel)?;
        Self::from_parts_unreduced(numerator, denominator, budget)
    }

    /// Division.
    pub fn div(
        &self,
        rhs: &Self,
        budget: &SymbolicBudget,
        cancel: &dyn CancelFlag,
    ) -> Result<Self, SymbolicError> {
        if rhs.numerator.is_zero() {
            return Err(SymbolicError::Domain(DomainError::DivisionByZero));
        }
        let numerator = self.numerator.mul(&rhs.denominator, budget, cancel)?;
        let denominator = self.denominator.mul(&rhs.numerator, budget, cancel)?;
        Self::from_parts_unreduced(numerator, denominator, budget)
    }

    /// Integer power.
    pub fn pow(
        &self,
        exponent: i32,
        budget: &SymbolicBudget,
        cancel: &dyn CancelFlag,
    ) -> Result<Self, SymbolicError> {
        if exponent == 0 {
            if self.numerator.is_zero() {
                return Err(SymbolicError::Domain(DomainError::DivisionByZero));
            }
            return Ok(Self::constant(ExactRational::one()));
        }
        if exponent < 0 {
            if self.numerator.is_zero() {
                return Err(SymbolicError::Domain(DomainError::DivisionByZero));
            }
            let inverted = Self::from_parts_unreduced(
                self.denominator.clone(),
                self.numerator.clone(),
                budget,
            )?;
            return inverted.pow_unsigned(exponent.unsigned_abs(), budget, cancel);
        }
        self.pow_unsigned(exponent.unsigned_abs(), budget, cancel)
    }

    fn pow_unsigned(
        &self,
        power: u32,
        budget: &SymbolicBudget,
        cancel: &dyn CancelFlag,
    ) -> Result<Self, SymbolicError> {
        let numerator = self.numerator.pow(power, budget, cancel)?;
        let denominator = self.denominator.pow(power, budget, cancel)?;
        Self::from_parts_unreduced(numerator, denominator, budget)
    }

    /// Convert back to a canonical expression.
    pub fn to_expr(
        &self,
        budget: &SymbolicBudget,
        cancel: &dyn CancelFlag,
    ) -> Result<SymbolicExpr, SymbolicError> {
        let numerator = self.numerator.to_expr(budget, cancel)?;
        if self.denominator.is_one() {
            return Ok(numerator);
        }
        let denominator = self.denominator.to_expr(budget, cancel)?;
        let inverse = SymbolicExpr::Pow {
            base: Box::new(denominator),
            exponent: Box::new(SymbolicExpr::Exact(ExactRational::new_with_budget(
                -1, 1, budget,
            )?)),
        };
        let raw = if numerator.is_one() {
            inverse
        } else {
            SymbolicExpr::Mul(vec![numerator, inverse])
        };
        normalize_budgeted_cancel(raw, budget, cancel)
    }

    /// Convert a canonical expression to an unreduced rational function.
    pub fn from_expr(
        expr: &SymbolicExpr,
        budget: &SymbolicBudget,
        cancel: &dyn CancelFlag,
    ) -> Result<Option<Self>, SymbolicError> {
        match expr {
            SymbolicExpr::Exact(value) => Ok(Some(Self::from_parts_unreduced(
                Poly::constant(*value),
                Poly::one(),
                budget,
            )?)),
            SymbolicExpr::Symbol(symbol) => Ok(Some(Self::from_parts_unreduced(
                Poly::symbol(symbol),
                Poly::one(),
                budget,
            )?)),
            SymbolicExpr::Add(terms) => {
                let mut accumulator = Self::zero();
                for term in terms {
                    checkpoint(cancel)?;
                    let Some(term_rf) = Self::from_expr(term, budget, cancel)? else {
                        return Ok(None);
                    };
                    if accumulator.denominator.is_one() && term_rf.denominator.is_one() {
                        let sum = &mut accumulator.numerator;
                        sum.add_assign(&term_rf.numerator, budget, cancel)?;
                    } else {
                        accumulator = accumulator.add(&term_rf, budget, cancel)?;
                    }
                }
                Ok(Some(accumulator))
            }
            SymbolicExpr::Mul(factors) => {
                let mut accumulator = Self::constant(ExactRational::one());
                for factor in factors {
                    checkpoint(cancel)?;
                    let Some(factor_rf) = Self::from_expr(factor, budget, cancel)? else {
                        return Ok(None);
                    };
                    accumulator = accumulator.mul(&factor_rf, budget, cancel)?;
                }
                Ok(Some(accumulator))
            }
            SymbolicExpr::Pow { base, exponent } => {
                let SymbolicExpr::Exact(exponent_value) = exponent.as_ref() else {
                    return Ok(None);
                };
                if !exponent_value.is_integer() || exponent_value.is_zero() {
                    return Ok(None);
                }
                let Some(integer) = exponent_value.as_integer() else {
                    return Ok(None);
                };
                let Ok(exponent_i32) = i32::try_from(integer) else {
                    return Err(SymbolicError::limit(
                        LimitKind::IntegerBits,
                        i64::BITS as usize,
                        budget.max_integer_bits as usize,
                    ));
                };
                let Some(base_rf) = Self::from_expr(base, budget, cancel)? else {
                    return Ok(None);
                };
                Ok(Some(base_rf.pow(exponent_i32, budget, cancel)?))
            }
            SymbolicExpr::Approx(_)
            | SymbolicExpr::Constant(_)
            | SymbolicExpr::Call { .. }
            | SymbolicExpr::Quantity { .. } => Ok(None),
        }
    }
}
