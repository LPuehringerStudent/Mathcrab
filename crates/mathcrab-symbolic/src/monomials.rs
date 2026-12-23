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
        // Ascending names let every monomial be written out in order.
        packing.variables.sort_unstable();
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

    /// Position of a term in the canonical order of a sum.
    fn order(key: u128, coefficient: ExactRational) -> TermOrder {
        // Plain symbols come before powers, both by name; a power also carries
        // its exponent. Absent factors are zero, so a prefix sorts first.
        let mut factors = [0_u32; MAX_VARIABLES];
        let mut count = 0;
        for powers in [false, true] {
            for index in 0..MAX_VARIABLES {
                let power = exponent(key, index);
                if power != 0 && (power > 1) == powers {
                    let kind = if powers { 1 << 24 } else { 0 };
                    let exponent = if powers { u32::from(power) } else { 0 };
                    factors[count] = kind | (index as u32 + 1) << 16 | exponent;
                    count += 1;
                }
            }
        }
        let shape = match count {
            0 => Shape::Number,
            1 if factors[0] < 1 << 24 => Shape::Symbol,
            1 => Shape::Power,
            _ => Shape::Product,
        };
        let weighted = !coefficient.is_one() && shape != Shape::Number;
        TermOrder {
            outer: if weighted { Shape::Product } else { shape },
            // A product that starts with a number precedes one that does not.
            unweighted: !weighted,
            coefficient,
            inner: shape,
            factors,
        }
    }

    /// Canonical expression for a term. Inside a sum, the canonical form keeps
    /// the coefficient beside a product as `[coefficient, [factors]]`; on its
    /// own, a product is flat.
    fn unpack_term(&self, key: u128, coefficient: ExactRational, in_sum: bool) -> SymbolicExpr {
        let number = SymbolicExpr::Exact(coefficient);
        let powers = || {
            let variables = self.variables.iter().enumerate();
            variables.map(|(index, symbol)| (symbol, exponent(key, index)))
        };
        let plain = powers().filter(|(_, power)| *power == 1);
        let raised = powers().filter(|(_, power)| *power > 1);
        let count = powers().filter(|(_, power)| *power > 0).count();
        let mut factors = plain
            .map(|(symbol, _)| SymbolicExpr::Symbol(symbol.clone()))
            .chain(raised.map(|(symbol, power)| SymbolicExpr::Pow {
                base: Box::new(SymbolicExpr::Symbol(symbol.clone())),
                exponent: Box::new(SymbolicExpr::Exact(ExactRational::from_u16(power))),
            }));
        let mut product = Vec::with_capacity(count + 1);
        match (count, coefficient.is_one()) {
            (0, _) => return number,
            (1, true) => return factors.next().unwrap_or(number),
            (1, false) => product.push(number),
            (_, false) if in_sum => {
                product.extend(factors);
                return SymbolicExpr::Mul(vec![number, SymbolicExpr::Mul(product)]);
            }
            (_, false) => product.push(number),
            (_, true) => {}
        }
        product.extend(factors);
        SymbolicExpr::Mul(product)
    }

    /// Canonical expression terms in canonical order.
    pub(crate) fn unpack(&self, terms: &Terms) -> Vec<SymbolicExpr> {
        let in_sum = terms.terms.len() > 1;
        let mut order: Vec<(TermOrder, u128)> = terms
            .terms
            .iter()
            .map(|(key, coefficient)| (Self::order(*key, *coefficient), *key))
            .collect();
        order.sort_unstable();
        order
            .into_iter()
            .map(|(term, key)| self.unpack_term(key, term.coefficient, in_sum))
            .collect()
    }
}

/// Rank of a term's expression kind in the canonical order.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Shape {
    Number,
    Symbol,
    Product,
    Power,
}

/// Sort key that orders packed terms like the expressions they stand for.
#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct TermOrder {
    outer: Shape,
    unweighted: bool,
    coefficient: ExactRational,
    inner: Shape,
    factors: [u32; MAX_VARIABLES],
}

impl Terms {
    fn is_one(&self) -> bool {
        matches!(self.terms.as_slice(), [(0, value)] if value.is_one())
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
