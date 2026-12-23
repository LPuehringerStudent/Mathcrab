//! Packed sparse polynomials used to expand products and powers.
//!
//! Expanding `(x + y + z)^6` through general expressions builds and sorts
//! hundreds of temporary trees. Here a monomial is one `u128` holding up to
//! eight 16-bit exponents, so multiplying two terms is an integer addition and
//! collecting like terms is an integer sort. Anything that does not fit
//! (functions, approximate numbers, negative or symbolic powers, large
//! exponents, or a result close to a resource limit) is reported as `None` and
//! handled by the general algorithm, which also produces every diagnostic.

use crate::error::SymbolicBudget;
use crate::exact::ExactRational;
use crate::expr::{Symbol, SymbolicExpr};

const EXPONENT_BITS: usize = 16;
const MAX_VARIABLES: usize = 128 / EXPONENT_BITS;
/// Deepest tree this module builds or replaces, counting the raw
/// sum-of-products form.
const MAX_TREE_DEPTH: usize = 8;

/// Sum of `coefficient * monomial` terms with distinct packed exponents in
/// ascending order and nonzero coefficients.
#[derive(Clone)]
pub(crate) struct Terms {
    terms: Vec<(u128, ExactRational)>,
}

/// Variables shared by the operands of one expansion.
pub(crate) struct Packing {
    variables: Vec<Symbol>,
}

impl Packing {
    /// Variables of `lists`, or `None` when some term is not an exact
    /// coefficient times non-negative integer powers of symbols.
    pub(crate) fn new(lists: &[&[SymbolicExpr]], budget: &SymbolicBudget) -> Option<Self> {
        if budget.max_depth < MAX_TREE_DEPTH || budget.max_terms < 2 * MAX_VARIABLES + 2 {
            return None;
        }
        let mut packing = Self {
            variables: Vec::new(),
        };
        for term in lists.iter().copied().flatten() {
            packing.collect(term)?;
        }
        Some(packing)
    }

    fn collect(&mut self, term: &SymbolicExpr) -> Option<()> {
        match term {
            SymbolicExpr::Exact(_) => Some(()),
            SymbolicExpr::Symbol(symbol) => {
                if !self.variables.contains(symbol) {
                    if self.variables.len() == MAX_VARIABLES {
                        return None;
                    }
                    self.variables.push(symbol.clone());
                }
                Some(())
            }
            SymbolicExpr::Pow { base, .. } if matches!(**base, SymbolicExpr::Symbol(_)) => {
                self.collect(base)
            }
            SymbolicExpr::Mul(factors) => factors.iter().try_for_each(|f| self.collect(f)),
            _ => None,
        }
    }

    fn unit(&self, symbol: &Symbol) -> Option<u128> {
        let index = self.variables.iter().position(|v| v == symbol)?;
        Some(1 << (index * EXPONENT_BITS))
    }

    fn pack_factor(
        &self,
        factor: &SymbolicExpr,
        key: &mut u128,
        coefficient: &mut ExactRational,
        budget: &SymbolicBudget,
    ) -> Option<()> {
        match factor {
            SymbolicExpr::Exact(value) => *coefficient = coefficient.mul(*value, budget).ok()?,
            SymbolicExpr::Symbol(symbol) => *key = add_exponents(*key, self.unit(symbol)?)?,
            SymbolicExpr::Pow { base, exponent } => {
                let (SymbolicExpr::Symbol(symbol), SymbolicExpr::Exact(power)) =
                    (base.as_ref(), exponent.as_ref())
                else {
                    return None;
                };
                let power = u16::try_from(power.as_integer()?).ok().filter(|p| *p > 0)?;
                *key = add_exponents(*key, self.unit(symbol)? * u128::from(power))?;
            }
            SymbolicExpr::Mul(factors) => {
                for factor in factors {
                    self.pack_factor(factor, key, coefficient, budget)?;
                }
            }
            _ => return None,
        }
        Some(())
    }

    /// Pack the terms of a sum, collecting equal monomials.
    pub(crate) fn pack(&self, terms: &[SymbolicExpr], budget: &SymbolicBudget) -> Option<Terms> {
        let mut packed = Vec::with_capacity(terms.len());
        for term in terms {
            let (mut key, mut coefficient) = (0, ExactRational::one());
            self.pack_factor(term, &mut key, &mut coefficient, budget)?;
            packed.push((key, coefficient));
        }
        collect_terms(packed, budget)
    }

    /// Canonical expression for a term. Inside a sum, the canonical form keeps
    /// the coefficient beside a product as `[coefficient, [factors]]`; on its
    /// own, a product is flat.
    fn unpack_term(&self, key: u128, coefficient: ExactRational, in_sum: bool) -> SymbolicExpr {
        let mut factors = Vec::with_capacity(self.variables.len() + 1);
        for (index, symbol) in self.variables.iter().enumerate() {
            let power = exponent(key, index);
            let symbol = SymbolicExpr::Symbol(symbol.clone());
            match power {
                0 => {}
                1 => factors.push(symbol),
                _ => factors.push(SymbolicExpr::Pow {
                    base: Box::new(symbol),
                    exponent: Box::new(SymbolicExpr::Exact(ExactRational::from_u16(power))),
                }),
            }
        }
        factors.sort_unstable();
        let number = SymbolicExpr::Exact(coefficient);
        match (factors.len(), coefficient == ExactRational::one()) {
            (0, _) => number,
            (1, true) => factors.swap_remove(0),
            (_, true) => SymbolicExpr::Mul(factors),
            (1, false) => SymbolicExpr::Mul(vec![number, factors.swap_remove(0)]),
            (_, false) if in_sum => SymbolicExpr::Mul(vec![number, SymbolicExpr::Mul(factors)]),
            (_, false) => {
                factors.insert(0, number);
                SymbolicExpr::Mul(factors)
            }
        }
    }

    /// Canonical expression terms in canonical order.
    pub(crate) fn unpack(&self, terms: &Terms) -> Vec<SymbolicExpr> {
        let in_sum = terms.terms.len() > 1;
        let mut unpacked: Vec<SymbolicExpr> = terms
            .terms
            .iter()
            .map(|(key, coefficient)| self.unpack_term(*key, *coefficient, in_sum))
            .collect();
        unpacked.sort_unstable();
        unpacked
    }
}

impl Terms {
    fn is_one(&self) -> bool {
        matches!(self.terms.as_slice(), [(0, value)] if *value == ExactRational::one())
    }

    /// Upper bound of the expression nodes taken by all terms.
    fn nodes(&self) -> usize {
        let powers = |key: u128| {
            (0..MAX_VARIABLES)
                .filter(|index| exponent(key, *index) != 0)
                .count()
        };
        // Up to three nodes per power, two products and a coefficient.
        self.terms.iter().map(|(key, _)| 3 + 3 * powers(*key)).sum()
    }

    /// Product, or `None` when the general algorithm might hit a limit.
    pub(crate) fn multiply(&self, rhs: &Self, budget: &SymbolicBudget) -> Option<Self> {
        let count = self.terms.len().checked_mul(rhs.terms.len())?;
        if count > budget.max_terms {
            return None;
        }
        if self.is_one() {
            return Some(rhs.clone());
        }
        if rhs.is_one() {
            return Some(self.clone());
        }
        let nodes = (self.nodes().checked_mul(rhs.terms.len())?)
            .checked_add(rhs.nodes().checked_mul(self.terms.len())?)?
            .checked_add(count + 1)?;
        if nodes > budget.max_nodes {
            return None;
        }
        let mut products = Vec::with_capacity(count);
        for (lhs_key, lhs) in &self.terms {
            for (rhs_key, rhs) in &rhs.terms {
                products.push((
                    add_exponents(*lhs_key, *rhs_key)?,
                    lhs.mul(*rhs, budget).ok()?,
                ));
            }
        }
        collect_terms(products, budget)
    }

    /// Integer power by repeated squaring.
    pub(crate) fn power(mut self, mut exponent: u32, budget: &SymbolicBudget) -> Option<Self> {
        let mut result = Self {
            terms: vec![(0, ExactRational::one())],
        };
        while exponent > 0 {
            if exponent & 1 == 1 {
                result = result.multiply(&self, budget)?;
            }
            exponent >>= 1;
            if exponent > 0 {
                self = self.multiply(&self, budget)?;
            }
        }
        Some(result)
    }
}

fn exponent(key: u128, index: usize) -> u16 {
    (key >> (index * EXPONENT_BITS)) as u16
}

/// Add packed exponents lane by lane, or `None` when one could carry into its
/// neighbour.
fn add_exponents(a: u128, b: u128) -> Option<u128> {
    const TOP_BITS: u128 = 0x8000_8000_8000_8000_8000_8000_8000_8000;
    ((a | b) & TOP_BITS == 0).then(|| a + b)
}

/// Sort by monomial and add the coefficients of equal ones. An empty sum has
/// no term list, so it is left to the general algorithm.
fn collect_terms(mut terms: Vec<(u128, ExactRational)>, budget: &SymbolicBudget) -> Option<Terms> {
    terms.sort_by_key(|(key, _)| *key);
    let mut collected: Vec<(u128, ExactRational)> = Vec::with_capacity(terms.len());
    for (key, coefficient) in terms {
        match collected.last_mut() {
            Some((last, total)) if *last == key => {
                *total = total.add(coefficient, budget).ok()?;
            }
            _ => collected.push((key, coefficient)),
        }
    }
    collected.retain(|(_, coefficient)| !coefficient.is_zero());
    (!collected.is_empty()).then_some(Terms { terms: collected })
}
