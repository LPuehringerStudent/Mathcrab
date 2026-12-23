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
struct Terms {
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
    fn pack(&self, terms: &[SymbolicExpr], budget: &SymbolicBudget) -> Option<Terms> {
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
        let count = (0..self.variables.len())
            .filter(|index| exponent(key, *index) > 0)
            .count();
        if count == 0 {
            return number;
        }
        let nested = in_sum && count > 1 && !coefficient.is_one();
        let mut factors = Vec::with_capacity(count + 1);
        if !nested && !coefficient.is_one() {
            factors.push(number.clone());
        }
        for (index, symbol) in self.variables.iter().enumerate() {
            if exponent(key, index) == 1 {
                factors.push(SymbolicExpr::Symbol(symbol.clone()));
            }
        }
        for (index, symbol) in self.variables.iter().enumerate() {
            let power = exponent(key, index);
            if power > 1 {
                factors.push(SymbolicExpr::Pow {
                    base: Box::new(SymbolicExpr::Symbol(symbol.clone())),
                    exponent: Box::new(SymbolicExpr::Exact(ExactRational::from_u16(power))),
                });
            }
        }
        if nested {
            SymbolicExpr::Mul(vec![number, SymbolicExpr::Mul(factors)])
        } else if factors.len() == 1 {
            factors.swap_remove(0)
        } else {
            SymbolicExpr::Mul(factors)
        }
    }

    /// Expanded product of two sums, in canonical order.
    pub(crate) fn product(
        &self,
        lhs: &[SymbolicExpr],
        rhs: &[SymbolicExpr],
        budget: &SymbolicBudget,
    ) -> Option<Vec<SymbolicExpr>> {
        let (lhs, rhs) = (self.pack(lhs, budget)?, self.pack(rhs, budget)?);
        if let (Some(lhs), Some(rhs)) = (self.compact(&lhs, budget), self.compact(&rhs, budget))
            && let Some(terms) = lhs
                .multiply(&rhs, budget)
                .and_then(|p| self.unpack_compact(p))
        {
            return Some(terms);
        }
        Some(self.unpack(&lhs.multiply(&rhs, budget)?))
    }

    /// Expanded power of a sum, in canonical order.
    pub(crate) fn power(
        &self,
        base: &[SymbolicExpr],
        exponent: u32,
        budget: &SymbolicBudget,
    ) -> Option<Vec<SymbolicExpr>> {
        let base = self.pack(base, budget)?;
        if let Some(compact) = self.compact(&base, budget)
            && let Some(terms) = compact
                .power(exponent, budget)
                .and_then(|power| self.unpack_compact(power))
        {
            return Some(terms);
        }
        Some(self.unpack(&base.power(exponent, budget)?))
    }

    fn compact(&self, terms: &Terms, budget: &SymbolicBudget) -> Option<CompactTerms> {
        if self.variables.len() > MAX_COMPACT_VARIABLES || budget.max_integer_bits < i64::BITS {
            return None;
        }
        let compact = terms.terms.iter().map(|(key, coefficient)| {
            let coefficient = i64::try_from(coefficient.as_integer()?).ok()?;
            Some((u64::try_from(*key).ok()?, coefficient))
        });
        Some(CompactTerms {
            terms: compact.collect::<Option<_>>()?,
        })
    }

    fn unpack_compact(&self, terms: CompactTerms) -> Option<Vec<SymbolicExpr>> {
        let in_sum = terms.terms.len() > 1;
        let mut order = Vec::with_capacity(terms.terms.len());
        for (key, coefficient) in terms.terms {
            order.push((compact_order(key, coefficient)?, key, coefficient));
        }
        order.sort_unstable_by_key(|(order, ..)| *order);
        let unpacked = order.into_iter().map(|(_, key, coefficient)| {
            self.unpack_term(
                u128::from(key),
                ExactRational::from_i64(coefficient),
                in_sum,
            )
        });
        Some(unpacked.collect())
    }

    /// Canonical expression terms in canonical order.
    fn unpack(&self, terms: &Terms) -> Vec<SymbolicExpr> {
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
    fn multiply(&self, rhs: &Self, budget: &SymbolicBudget) -> Option<Self> {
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
    fn power(mut self, mut exponent: u32, budget: &SymbolicBudget) -> Option<Self> {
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

/// Variables whose exponents fit in a 64-bit monomial.
const MAX_COMPACT_VARIABLES: usize = 64 / EXPONENT_BITS;

/// [`Terms`] with at most four variables and 64-bit integer coefficients,
/// which covers nearly every expansion done by hand. `None` results are retried
/// with [`Terms`].
struct CompactTerms {
    terms: Vec<(u64, i64)>,
}

impl CompactTerms {
    fn multiply(&self, rhs: &Self, budget: &SymbolicBudget) -> Option<Self> {
        const TOP_BITS: u64 = 0x8000_8000_8000_8000;
        const TERM_NODES: usize = 2 * (3 + 3 * MAX_COMPACT_VARIABLES) + 1;
        let count = self.terms.len().checked_mul(rhs.terms.len())?;
        if count > budget.max_terms || count.checked_mul(TERM_NODES)? >= budget.max_nodes {
            return None;
        }
        let mut products = Vec::with_capacity(count);
        for (rhs_key, rhs) in &rhs.terms {
            for (lhs_key, lhs) in &self.terms {
                if (lhs_key | rhs_key) & TOP_BITS != 0 {
                    return None;
                }
                products.push((lhs_key + rhs_key, lhs.checked_mul(*rhs)?));
            }
        }
        if rhs.terms.len() > 1 {
            products.sort_unstable_by_key(|(key, _)| *key);
        }
        let mut overflow = false;
        products.dedup_by(|next, kept| {
            let same = next.0 == kept.0;
            if same {
                let (sum, carried) = kept.1.overflowing_add(next.1);
                kept.1 = sum;
                overflow |= carried;
            }
            same
        });
        products.retain(|(_, coefficient)| *coefficient != 0);
        (!overflow && !products.is_empty()).then_some(Self { terms: products })
    }

    /// Integer power by repeated squaring.
    fn power(mut self, mut exponent: u32, budget: &SymbolicBudget) -> Option<Self> {
        let mut result: Option<Self> = None;
        loop {
            if exponent & 1 == 1 {
                result = Some(match result {
                    Some(result) => result.multiply(&self, budget)?,
                    None if exponent == 1 => return Some(self),
                    None => Self {
                        terms: self.terms.clone(),
                    },
                });
            }
            exponent >>= 1;
            if exponent == 0 {
                return result;
            }
            self = self.multiply(&self, budget)?;
        }
    }
}

/// [`TermOrder`] in one integer, or `None` for exponents above 1023.
fn compact_order(key: u64, coefficient: i64) -> Option<u128> {
    const POWER: u128 = 1 << 13;
    let powers = |index: usize| (key >> (index * EXPONENT_BITS)) as u16;
    let mut factors = 0_u128;
    let mut slots = MAX_COMPACT_VARIABLES;
    let mut single = Shape::Number;
    for index in 0..MAX_COMPACT_VARIABLES {
        if powers(index) == 1 {
            slots -= 1;
            factors |= (index as u128 + 1) << 10 << (14 * slots);
            single = Shape::Symbol;
        }
    }
    for index in 0..MAX_COMPACT_VARIABLES {
        let power = powers(index);
        if power > 1 {
            if power >= 1 << 10 {
                return None;
            }
            slots -= 1;
            let factor = POWER | (index as u128 + 1) << 10 | u128::from(power);
            factors |= factor << (14 * slots);
            single = Shape::Power;
        }
    }
    let shape = if MAX_COMPACT_VARIABLES - slots > 1 {
        Shape::Product
    } else {
        single
    };
    let weighted = coefficient != 1 && shape != Shape::Number;
    let outer = if weighted { Shape::Product } else { shape };
    // Flipping the sign bit maps the signed order to the unsigned one.
    let coefficient = (coefficient as u64) ^ (1 << 63);
    Some(
        (outer as u128) << 125
            | u128::from(!weighted) << 124
            | u128::from(coefficient) << 60
            | (shape as u128) << 58
            | factors,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn terms(source: &str) -> Vec<SymbolicExpr> {
        match crate::parse_symbolic(source).unwrap() {
            SymbolicExpr::Add(terms) => terms,
            other => vec![other],
        }
    }

    #[test]
    fn packed_terms_come_out_in_expression_order() {
        let budget = SymbolicBudget::default();
        // Integer, fractional and many-variable sums take different paths.
        for (source, power) in [
            ("x + y + 1", 6),
            ("2*x - 3*y^2 + z*x - 1", 4),
            ("x/2 + y - 3", 5),
            ("a + b + c + d + g + h - 2", 2),
            ("x^600 + y", 2),
            ("9000000000*x + 1", 3),
        ] {
            let base = terms(source);
            let packing = Packing::new(&[&base], &budget).unwrap();
            let expanded = packing.power(&base, power, &budget).unwrap();
            assert!(expanded.is_sorted(), "{source}");
            let packed = packing.pack(&base, &budget).unwrap();
            let general = packing.unpack(&packed.power(power, &budget).unwrap());
            assert_eq!(expanded, general, "{source}");
        }
    }
}
