//! Bounds on a symbol, and values that an assumption rules out.

use super::{AssumptionSet, Domain, Parity, Sign, SymbolAssumptions};
use crate::error::{CancelFlag, SymbolicBudget, SymbolicError};
use crate::expr::{Symbol, SymbolicExpr};
use crate::sampling::{self, Complex};
use crate::util;

/// Rounding tolerated when a value is compared with an assumption.
const TOLERANCE: f64 = 1.0e-9;
/// Trial assignments for the parameters of a solution.
const TRIALS: usize = 240;
/// Members of a solution family listed one by one.
const MAX_MEMBERS: i128 = 200;

/// How a symbol compares with a constant.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Relation {
    /// `x > a`
    Greater,
    /// `x >= a`
    GreaterOrEqual,
    /// `x < a`
    Less,
    /// `x <= a`
    LessOrEqual,
}

impl Relation {
    /// The operator as typed.
    pub const fn text(self) -> &'static str {
        match self {
            Self::Greater => ">",
            Self::GreaterOrEqual => ">=",
            Self::Less => "<",
            Self::LessOrEqual => "<=",
        }
    }

    const fn is_lower_end(self) -> bool {
        matches!(self, Self::Greater | Self::GreaterOrEqual)
    }

    const fn is_strict(self) -> bool {
        matches!(self, Self::Greater | Self::Less)
    }
}

/// One end of a range.
#[derive(Debug, Clone, PartialEq, Eq)]
struct End {
    value: SymbolicExpr,
    strict: bool,
}

impl End {
    fn number(&self) -> f64 {
        bound_value(&self.value).unwrap_or(f64::NAN)
    }
}

/// Values a symbol can take.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(super) struct Range {
    lower: Option<End>,
    upper: Option<End>,
}

impl Range {
    fn narrow(&mut self, relation: Relation, value: &SymbolicExpr) {
        let end = End {
            value: value.clone(),
            strict: relation.is_strict(),
        };
        let slot = if relation.is_lower_end() {
            &mut self.lower
        } else {
            &mut self.upper
        };
        let tighter = slot.as_ref().is_none_or(|known| {
            let (new, old) = (end.number(), known.number());
            let inward = if relation.is_lower_end() {
                new > old
            } else {
                new < old
            };
            inward || (new == old && end.strict)
        });
        if tighter {
            *slot = Some(end);
        }
    }

    fn merge(&self, other: &Self) -> Self {
        let mut merged = self.clone();
        for (end, open, closed) in [
            (&other.lower, Relation::Greater, Relation::GreaterOrEqual),
            (&other.upper, Relation::Less, Relation::LessOrEqual),
        ] {
            if let Some(end) = end {
                merged.narrow(if end.strict { open } else { closed }, &end.value);
            }
        }
        merged
    }

    fn is_empty(&self) -> bool {
        match (&self.lower, &self.upper) {
            (Some(lower), Some(upper)) => {
                let (low, high) = (lower.number(), upper.number());
                low > high || (low == high && (lower.strict || upper.strict))
            }
            _ => false,
        }
    }

    fn contains(&self, value: f64) -> bool {
        let slack = |bound: f64| TOLERANCE * bound.abs().max(1.0);
        let above = self.lower.as_ref().is_none_or(|end| {
            let bound = end.number();
            if end.strict {
                value > bound + slack(bound)
            } else {
                value >= bound - slack(bound)
            }
        });
        let below = self.upper.as_ref().is_none_or(|end| {
            let bound = end.number();
            if end.strict {
                value < bound - slack(bound)
            } else {
                value <= bound + slack(bound)
            }
        });
        above && below
    }

    /// Both ends, when they are finite.
    fn finite_ends(&self) -> Option<(f64, f64)> {
        let ends = (self.lower.as_ref()?.number(), self.upper.as_ref()?.number());
        (ends.0.is_finite() && ends.1.is_finite()).then_some(ends)
    }
}

/// Value of a constant bound; infinities are allowed.
pub(super) fn bound_value(expr: &SymbolicExpr) -> Option<f64> {
    match util::infinity_symbol(expr) {
        Some(sign) => Some(f64::from(sign) * f64::INFINITY),
        None => sampling::constant_real(expr),
    }
}

impl AssumptionSet {
    /// Assume that a symbol, or every symbol, compares with a constant.
    pub(super) fn add_bound(
        &mut self,
        symbol: Option<&Symbol>,
        relation: Relation,
        value: &SymbolicExpr,
    ) -> Result<(), SymbolicError> {
        let number = bound_value(value).ok_or_else(|| SymbolicError::InvalidInput {
            message: "an assumption compares with a constant real number".into(),
        })?;
        let sign = match (relation, number) {
            (Relation::Greater, 0.0..) => Sign::Positive,
            (Relation::Less, ..=0.0) => Sign::Negative,
            (Relation::GreaterOrEqual, n) if n > 0.0 => Sign::Positive,
            (Relation::LessOrEqual, n) if n < 0.0 => Sign::Negative,
            (Relation::GreaterOrEqual, 0.0) => Sign::NonNegative,
            (Relation::LessOrEqual, 0.0) => Sign::NonPositive,
            _ => Sign::Unknown,
        };
        let incoming = SymbolAssumptions {
            domain: Domain::Real,
            sign,
            ..SymbolAssumptions::default()
        };
        let mut candidate = self.clone();
        match symbol {
            Some(symbol) => {
                candidate.add(symbol, incoming)?;
                let range = candidate.ranges.entry(symbol.clone()).or_default();
                range.narrow(relation, value);
            }
            None => {
                candidate.add_global(incoming)?;
                candidate.global_range.narrow(relation, value);
            }
        }
        let names = candidate.ranges.keys().chain(symbol);
        let empty = names
            .map(|name| (name.clone(), candidate.range_of(name)))
            .find(|(_, range)| range.is_empty())
            .map(|(name, _)| name)
            .or_else(|| {
                let empty = candidate.global_range.is_empty();
                empty.then(|| Symbol::new("ALL"))
            });
        if let Some(symbol) = empty {
            return Err(SymbolicError::AssumptionConflict {
                symbol,
                reason: "no number is in the assumed range".into(),
            });
        }
        *self = candidate;
        Ok(())
    }

    fn range_of(&self, symbol: &Symbol) -> Range {
        match self.ranges.get(symbol) {
            Some(range) => self.global_range.merge(range),
            None => self.global_range.clone(),
        }
    }

    /// Sign of a linear sum whose symbols are bounded, such as `x - 3` for
    /// `x > 3`.
    pub(super) fn sign_from_ranges(&self, terms: &[SymbolicExpr]) -> Sign {
        // Lower and upper end of the sum, and whether they are left out.
        let (mut low, mut high) = ((0.0, false), (0.0, false));
        for term in terms {
            let mut factor = 1.0;
            let mut name = None;
            for part in util::flat_factors(term) {
                match (part, sampling::constant_real(part)) {
                    (_, Some(value)) => factor *= value,
                    (SymbolicExpr::Symbol(symbol), None) if name.is_none() => name = Some(symbol),
                    _ => return Sign::Unknown,
                }
            }
            let (mut from, mut to) = match name {
                None => ((1.0, false), (1.0, false)),
                Some(name) => {
                    let range = self.range_of(name);
                    let sign = self.sign_of_symbol(name);
                    let end = |end: &Option<End>, open: f64, zero: bool, strict: bool| match end {
                        Some(end) => (end.number(), end.strict),
                        None if zero => (0.0, strict),
                        None => (open, true),
                    };
                    (
                        end(
                            &range.lower,
                            f64::NEG_INFINITY,
                            matches!(sign, Sign::Positive | Sign::NonNegative | Sign::Zero),
                            sign == Sign::Positive,
                        ),
                        end(
                            &range.upper,
                            f64::INFINITY,
                            matches!(sign, Sign::Negative | Sign::NonPositive | Sign::Zero),
                            sign == Sign::Negative,
                        ),
                    )
                }
            };
            if factor < 0.0 {
                std::mem::swap(&mut from, &mut to);
            }
            low = (low.0 + from.0 * factor, low.1 || from.1);
            high = (high.0 + to.0 * factor, high.1 || to.1);
        }
        match (low, high) {
            ((low, strict), _) if low > 0.0 || (low == 0.0 && strict) => Sign::Positive,
            (_, (high, strict)) if high < 0.0 || (high == 0.0 && strict) => Sign::Negative,
            ((0.0, _), _) => Sign::NonNegative,
            (_, (0.0, _)) => Sign::NonPositive,
            _ => Sign::Unknown,
        }
    }

    /// Whether `expr` is certainly between -1 and 1, both not included.
    pub(crate) fn within_one(&self, expr: &SymbolicExpr) -> bool {
        match expr {
            SymbolicExpr::Symbol(symbol) => {
                let range = self.range_of(symbol);
                let inside = |end: &End| end.number().abs() < 1.0 || end.strict;
                matches!(range.finite_ends(), Some((low, high)) if low >= -1.0 && high <= 1.0)
                    && [&range.lower, &range.upper].into_iter().flatten().all(inside)
            }
            SymbolicExpr::Mul(factors) => factors.iter().all(|factor| self.within_one(factor) || matches!(factor, SymbolicExpr::Exact(value) if value.as_integer() == Some(-1))),
            constant => sampling::constant_real(constant).is_some_and(|value| value.abs() < 1.0),
        }
    }

    /// Whether `symbol` can have this value.
    fn allows(&self, symbol: &Symbol, value: Complex) -> bool {
        let assumed = self.assumptions_for(symbol);
        let scale = value.abs().max(1.0);
        let zero = value.abs() <= TOLERANCE;
        if assumed.nonzero && zero {
            return false;
        }
        let range = self.range_of(symbol);
        let real =
            assumed.domain.is_real() || assumed.sign.implies_real() || range != Range::default();
        if real && value.im.abs() > TOLERANCE * scale {
            return false;
        }
        let x = value.re;
        let sign = match assumed.sign {
            Sign::Unknown => true,
            Sign::Positive => x > 0.0 && !zero,
            Sign::Negative => x < 0.0 && !zero,
            Sign::Zero => zero,
            Sign::NonNegative => x > 0.0 || zero,
            Sign::NonPositive => x < 0.0 || zero,
        };
        let whole = (x - x.round()).abs() <= TOLERANCE * scale;
        let parity = match assumed.parity {
            None => true,
            Some(parity) => (x.round().rem_euclid(2.0) == 0.0) == (parity == Parity::Even),
        };
        let excluded = || {
            let own = self.exclusions.get(symbol).into_iter().flatten();
            own.chain(&self.global_exclusions).any(|excluded| {
                excluded
                    .to_f64()
                    .is_ok_and(|excluded| (x - excluded).abs() <= TOLERANCE * scale)
            })
        };
        sign && (!assumed.domain.is_integer() || (whole && parity))
            && (!real || range.contains(x))
            && !excluded()
    }

    /// Trial values that `symbol` can have.
    fn trial_values(&self, symbol: &Symbol, family: &Symbol) -> Vec<f64> {
        let mut values: Vec<f64> = [0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 8.0, 41.0, 1.0e3, 1.0e6]
            .into_iter()
            .chain([0.01, 0.3, 0.7, 1.5, 2.5, 7.5, 33.3, 1234.5])
            .flat_map(|value: f64| [value, -value])
            .collect();
        let range = self.range_of(symbol);
        if let Some((low, high)) = range.finite_ends() {
            values.extend((1..12).map(|step| low + (high - low) * f64::from(step) / 12.0));
        }
        for end in [&range.lower, &range.upper].into_iter().flatten() {
            let bound = end.number();
            if bound.is_finite() {
                values.extend([0.0, 0.1, 1.0, 10.0].map(|step| bound + step));
                values.extend([0.1, 1.0, 10.0].map(|step| bound - step));
            }
        }
        values.retain(|value| {
            (symbol != family || value.fract() == 0.0) && self.allows(symbol, Complex::real(*value))
        });
        values
    }

    /// Whether some assignment of the parameters lets every `(symbol, value)`
    /// pair hold. Only values that certainly break an assumption are refused.
    pub(crate) fn admits(
        &self,
        values: &[(Symbol, SymbolicExpr)],
        family: &Symbol,
        budget: &SymbolicBudget,
        cancel: &dyn CancelFlag,
    ) -> Result<bool, SymbolicError> {
        let mut parameters = std::collections::BTreeSet::new();
        for (_, value) in values {
            parameters.extend(value.symbols());
        }
        let trials: Vec<_> = parameters
            .into_iter()
            .map(|parameter| {
                let values = self.trial_values(&parameter, family);
                (parameter, values)
            })
            .collect();
        if trials.iter().any(|(_, values)| values.is_empty()) {
            return Ok(trials.iter().all(|(symbol, _)| {
                // No trial value fits, which says nothing about a narrow
                // range; a generated parameter without one has no value.
                !symbol.as_str().starts_with('_')
            }));
        }
        let count = if trials.is_empty() { 1 } else { TRIALS };
        let mut refused = false;
        for trial in 0..count {
            let mut holds = true;
            let mut index = trial;
            let mut assignment = Vec::with_capacity(trials.len());
            for (parameter, values) in &trials {
                // Every combination of a few parameters comes up in turn.
                assignment.push((parameter, values[index % values.len()]));
                index = index / values.len() + trial * 7;
            }
            for (symbol, value) in values {
                let mut value = value.clone();
                for (parameter, at) in &assignment {
                    let at = SymbolicExpr::approx(*at)?;
                    value = match util::substitute_var(&value, parameter, &at, budget, cancel) {
                        Ok(value) => value,
                        Err(SymbolicError::Cancelled) => return Err(SymbolicError::Cancelled),
                        Err(_) => return Ok(true),
                    };
                }
                let Some(number) = sampling::constant_value(&value) else {
                    // Outside of what can be evaluated here.
                    return Ok(true);
                };
                holds &= self.allows(symbol, number);
            }
            if holds {
                return Ok(true);
            }
            refused = true;
        }
        Ok(!refused)
    }

    /// The members of a periodic family inside the assumed range of `symbol`:
    /// `0, π` for `π*_n` when `symbol` is between -1 and 4. `None` when the
    /// value is no such family or the range is open.
    pub(crate) fn members(
        &self,
        symbol: &Symbol,
        value: &SymbolicExpr,
        family: &Symbol,
        budget: &SymbolicBudget,
        cancel: &dyn CancelFlag,
    ) -> Result<Option<Vec<SymbolicExpr>>, SymbolicError> {
        if value.symbols().iter().any(|name| name != family) {
            return Ok(None);
        }
        let Some((step, start)) = util::split_linear(value, family, budget, cancel)? else {
            return Ok(None);
        };
        let (Some(step), Some(start)) = (
            sampling::constant_value(&step),
            sampling::constant_value(&start),
        ) else {
            return Ok(None);
        };
        let assumed = self.assumptions_for(symbol);
        let turns = if step.im.abs() > TOLERANCE {
            if !assumed.domain.is_real() && !assumed.sign.implies_real() {
                return Ok(None);
            }
            // Only one member can be real.
            let turn = -start.im / step.im;
            (turn, turn)
        } else {
            let Some((low, high)) = self.range_of(symbol).finite_ends() else {
                return Ok(None);
            };
            let turn = |end: f64| (end - start.re) / step.re;
            (turn(low).min(turn(high)), turn(low).max(turn(high)))
        };
        let first = (turns.0 - TOLERANCE).ceil() as i128;
        let last = (turns.1 + TOLERANCE).floor() as i128;
        if last - first >= MAX_MEMBERS {
            return Ok(None);
        }
        let mut members = Vec::new();
        for turn in first..=last {
            let turn = util::integer(turn, budget)?;
            let member = util::substitute_var(value, family, &turn, budget, cancel)?;
            if sampling::constant_value(&member).is_none_or(|at| self.allows(symbol, at)) {
                members.push(util::tidy(&member, budget, cancel)?);
            }
        }
        Ok(Some(members))
    }
}
