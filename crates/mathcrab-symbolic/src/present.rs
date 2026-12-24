//! Presentation pass for computed results.
//!
//! Calculus and transforms assemble answers from many small pieces, so raw
//! output reads like `exp(x)^2*4^(3/2)*asin(1/2)`. [`tidy`] folds the exact
//! special values, collects exponentials and roots, and keeps whichever of
//! the factored and expanded forms is shorter. It is separate from `simplify`,
//! whose canonical output is a documented contract.

use crate::assume::AssumptionSet;
use crate::error::{CancelFlag, SymbolicBudget, SymbolicError, checkpoint};
use crate::exact::ExactRational;
use crate::expr::{BuiltinFunction, Constant, SymbolicExpr, SymbolicFunction};
use crate::sampling;
use crate::util;

/// Passes before giving up on reaching a fixed point.
const MAX_PASSES: usize = 6;
/// Largest expression that is also tried in expanded form.
const MAX_EXPAND_NODES: usize = 160;

/// Shorten a computed result without changing its value.
pub(crate) fn tidy(
    expr: &SymbolicExpr,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
) -> Result<SymbolicExpr, SymbolicError> {
    if is_leaf(expr) {
        return Ok(expr.clone());
    }
    let presenter = Presenter { budget, cancel };
    // Rational cancellation multiplies denominators out, so keep the form it
    // started from as a candidate: `(s + a)^(-2)` beats its expansion.
    let light = presenter.node(expr)?;
    let settled = presenter.settle(&light)?;
    let factored = if size(&light) < size(&settled) {
        light
    } else {
        settled
    };
    if is_leaf(&factored) || size(&factored) > MAX_EXPAND_NODES {
        return Ok(factored);
    }
    // Expansion is only a candidate form, so a budget overrun keeps the
    // factored one.
    let expanded = crate::keywords::expand_expression(&factored, budget, cancel)
        .and_then(|expanded| presenter.settle(&expanded));
    match expanded {
        // Numbers read best as real plus imaginary part.
        Ok(expanded)
            if size(&expanded) < size(&factored)
                || (size(&expanded) <= size(&factored) + 1 && expanded.symbols().is_empty()) =>
        {
            Ok(expanded)
        }
        Err(SymbolicError::Cancelled) => Err(SymbolicError::Cancelled),
        _ => Ok(factored),
    }
}

fn is_leaf(expr: &SymbolicExpr) -> bool {
    matches!(
        expr,
        SymbolicExpr::Exact(_)
            | SymbolicExpr::Approx(_)
            | SymbolicExpr::Symbol(_)
            | SymbolicExpr::Constant(_)
    )
}

/// Number of nodes, counting negative powers as an extra one.
pub(crate) fn size(expr: &SymbolicExpr) -> usize {
    match expr {
        SymbolicExpr::Exact(_)
        | SymbolicExpr::Approx(_)
        | SymbolicExpr::Symbol(_)
        | SymbolicExpr::Constant(_) => 1,
        SymbolicExpr::Add(children)
        | SymbolicExpr::Mul(children)
        | SymbolicExpr::Call { args: children, .. } => 1 + children.iter().map(size).sum::<usize>(),
        SymbolicExpr::Pow { base, exponent } => 1 + size(base) + size(exponent),
        SymbolicExpr::Quantity { magnitude, .. } => 1 + size(magnitude),
    }
}

struct Presenter<'a> {
    budget: &'a SymbolicBudget,
    cancel: &'a dyn CancelFlag,
}

impl Presenter<'_> {
    fn settle(&self, expr: &SymbolicExpr) -> Result<SymbolicExpr, SymbolicError> {
        let mut current = expr.clone();
        for _ in 0..MAX_PASSES {
            let next = self.simplify(&self.node(&current)?)?;
            if next == current {
                break;
            }
            current = next;
        }
        Ok(current)
    }

    fn simplify(&self, expr: &SymbolicExpr) -> Result<SymbolicExpr, SymbolicError> {
        Ok(crate::rewrite::simplify_expression(
            expr,
            &AssumptionSet::default(),
            self.budget,
            false,
            false,
            self.cancel,
        )?
        .expr)
    }

    fn rational(&self, numerator: i128, denominator: i128) -> Result<SymbolicExpr, SymbolicError> {
        util::rational(numerator, denominator, self.budget)
    }

    fn mul(&self, factors: Vec<SymbolicExpr>) -> Result<SymbolicExpr, SymbolicError> {
        util::mul(factors, self.budget, self.cancel)
    }

    fn pow(
        &self,
        base: SymbolicExpr,
        exponent: ExactRational,
    ) -> Result<SymbolicExpr, SymbolicError> {
        util::pow(
            base,
            SymbolicExpr::Exact(exponent),
            self.budget,
            self.cancel,
        )
    }

    fn call(
        &self,
        builtin: BuiltinFunction,
        arg: SymbolicExpr,
    ) -> Result<SymbolicExpr, SymbolicError> {
        util::builtin(builtin, vec![arg], self.budget, self.cancel)
    }

    fn node(&self, expr: &SymbolicExpr) -> Result<SymbolicExpr, SymbolicError> {
        checkpoint(self.cancel)?;
        match expr {
            SymbolicExpr::Exact(_)
            | SymbolicExpr::Approx(_)
            | SymbolicExpr::Symbol(_)
            | SymbolicExpr::Constant(_)
            | SymbolicExpr::Quantity { .. } => Ok(expr.clone()),
            SymbolicExpr::Add(terms) => util::add(
                terms
                    .iter()
                    .map(|term| self.node(term))
                    .collect::<Result<_, _>>()?,
                self.budget,
                self.cancel,
            ),
            SymbolicExpr::Mul(factors) => {
                let factors = factors
                    .iter()
                    .map(|factor| self.node(factor))
                    .collect::<Result<Vec<_>, _>>()?;
                self.product(factors)
            }
            SymbolicExpr::Pow { base, exponent } => {
                let base = self.node(base)?;
                let exponent = self.node(exponent)?;
                match self.integral_base(&base, &exponent)? {
                    Some(cleared) => Ok(cleared),
                    None => self.power(base, exponent),
                }
            }
            SymbolicExpr::Call { function, args } => {
                let args = args
                    .iter()
                    .map(|arg| self.node(arg))
                    .collect::<Result<Vec<_>, _>>()?;
                if let (SymbolicFunction::Builtin(builtin), [arg]) = (function, args.as_slice())
                    && let Some(value) = self.special_value(*builtin, arg)?
                {
                    return Ok(value);
                }
                if let (SymbolicFunction::Builtin(BuiltinFunction::Atan2), [y, x]) =
                    (function, args.as_slice())
                    && let Some(angle) = self.quadrant_angle(y, x)?
                {
                    return Ok(angle);
                }
                util::normalize(
                    &SymbolicExpr::Call {
                        function: function.clone(),
                        args,
                    },
                    self.budget,
                    self.cancel,
                )
            }
        }
    }

    /// `(z/2 - 1)^(-2)` as `4*(z - 2)^(-2)`.
    fn integral_base(
        &self,
        base: &SymbolicExpr,
        exponent: &SymbolicExpr,
    ) -> Result<Option<SymbolicExpr>, SymbolicError> {
        let (SymbolicExpr::Add(terms), SymbolicExpr::Exact(power)) = (base, exponent) else {
            return Ok(None);
        };
        if !power.is_integer() {
            return Ok(None);
        }
        let mut scale = 1i128;
        for term in terms {
            let coefficient = match term {
                SymbolicExpr::Exact(value) => Some(value),
                SymbolicExpr::Mul(factors) => factors.iter().find_map(|factor| match factor {
                    SymbolicExpr::Exact(value) => Some(value),
                    _ => None,
                }),
                _ => None,
            };
            let denominator = coefficient.map_or(1, |value| value.denominator_i128());
            // Larger factors would not make the result shorter.
            if scale % denominator != 0 {
                scale *= denominator;
            }
            if scale > 1_000 {
                return Ok(None);
            }
        }
        if scale == 1 {
            return Ok(None);
        }
        let scale = util::integer(scale, self.budget)?;
        let terms = terms
            .iter()
            .map(|term| self.mul(vec![scale.clone(), term.clone()]))
            .collect::<Result<Vec<_>, _>>()?;
        let cleared = util::add(terms, self.budget, self.cancel)?;
        let inverse = util::div(util::one(), scale, self.budget, self.cancel)?;
        Ok(Some(self.mul(vec![
            self.power(inverse, exponent.clone())?,
            self.power(cleared, exponent.clone())?,
        ])?))
    }

    /// Merge `exp(a)*exp(b)` into `exp(a + b)`.
    fn product(&self, factors: Vec<SymbolicExpr>) -> Result<SymbolicExpr, SymbolicError> {
        let mut exponents = Vec::new();
        let mut others = Vec::with_capacity(factors.len());
        for factor in factors {
            match factor {
                SymbolicExpr::Call {
                    function: SymbolicFunction::Builtin(BuiltinFunction::Exp),
                    mut args,
                } if args.len() == 1 => exponents.append(&mut args),
                other => others.push(other),
            }
        }
        if !exponents.is_empty() {
            let sum = util::add(exponents, self.budget, self.cancel)?;
            others.push(self.call(BuiltinFunction::Exp, sum)?);
        }
        self.mul(self.merge_powers(others)?)
    }

    /// Collect `m*m^(-1)` and `sqrt(2)*sqrt(2)`, which canonical form keeps
    /// apart because cancelling assumes a nonzero base.
    fn merge_powers(&self, factors: Vec<SymbolicExpr>) -> Result<Vec<SymbolicExpr>, SymbolicError> {
        let mut merged: Vec<(SymbolicExpr, ExactRational)> = Vec::new();
        let mut rest = Vec::new();
        let mut collided = false;
        for factor in &factors {
            let (base, exponent) = match factor {
                SymbolicExpr::Exact(_) | SymbolicExpr::Approx(_) => {
                    rest.push(factor.clone());
                    continue;
                }
                SymbolicExpr::Pow { base, exponent } => match exponent.as_ref() {
                    SymbolicExpr::Exact(power) => ((**base).clone(), *power),
                    _ => (factor.clone(), ExactRational::one()),
                },
                other => (other.clone(), ExactRational::one()),
            };
            match merged.iter_mut().find(|(seen, _)| *seen == base) {
                Some((_, power)) => {
                    *power = power.add(exponent, self.budget)?;
                    collided = true;
                }
                None => merged.push((base, exponent)),
            }
        }
        if !collided {
            return Ok(factors);
        }
        for (base, power) in merged {
            if !power.is_zero() {
                rest.push(self.pow(base, power)?);
            }
        }
        Ok(rest)
    }

    fn power(
        &self,
        base: SymbolicExpr,
        exponent: SymbolicExpr,
    ) -> Result<SymbolicExpr, SymbolicError> {
        if let SymbolicExpr::Call {
            function: SymbolicFunction::Builtin(builtin),
            args,
        } = &base
            && let [arg] = args.as_slice()
            && let SymbolicExpr::Exact(power) = &exponent
            && power.is_integer()
        {
            if *builtin == BuiltinFunction::Exp {
                return self.call(
                    BuiltinFunction::Exp,
                    self.mul(vec![exponent.clone(), arg.clone()])?,
                );
            }
            // sqrt(q)^3 = q*sqrt(q), and 1/sqrt(q) = sqrt(q)/q keeps numeric
            // denominators rational.
            if *builtin == BuiltinFunction::Sqrt
                && !power.is_one()
                && matches!(arg, SymbolicExpr::Exact(value) if value.is_positive())
                && let Some(count) = power.as_integer()
                && count % 2 != 0
            {
                return self.mul(vec![
                    base.clone(),
                    self.pow(arg.clone(), ExactRational::new((count - 1) / 2, 1)?)?,
                ]);
            }
        }
        if let SymbolicExpr::Exact(power) = &exponent {
            match &base {
                // (a b)^n = a^n b^n for integer n.
                SymbolicExpr::Mul(factors) if power.is_integer() => {
                    let powers = factors
                        .iter()
                        .map(|factor| self.power(factor.clone(), exponent.clone()))
                        .collect::<Result<Vec<_>, _>>()?;
                    return self.product(powers);
                }
                // q^(n + 1/2) = q^n sqrt(q).
                SymbolicExpr::Exact(value)
                    if value.is_positive() && power.denominator_i128() == 2 =>
                {
                    let whole = (power.numerator_i128() - 1).div_euclid(2);
                    let root = self.call(BuiltinFunction::Sqrt, base.clone())?;
                    return self.mul(vec![
                        self.pow(base.clone(), ExactRational::new(whole, 1)?)?,
                        root,
                    ]);
                }
                _ => {}
            }
        }
        util::pow(base, exponent, self.budget, self.cancel)
    }

    fn special_value(
        &self,
        builtin: BuiltinFunction,
        arg: &SymbolicExpr,
    ) -> Result<Option<SymbolicExpr>, SymbolicError> {
        match builtin {
            BuiltinFunction::Sqrt if matches!(arg, SymbolicExpr::Exact(_)) => {
                Ok(Some(self.simplify(&self.call(builtin, arg.clone())?)?))
            }
            BuiltinFunction::Sqrt => self.root_of_product(arg),
            BuiltinFunction::Exp => self.unit_exponential(arg),
            BuiltinFunction::Ln => self.logarithm(arg),
            BuiltinFunction::Asin | BuiltinFunction::Acos | BuiltinFunction::Atan => {
                self.inverse_trig(builtin, arg)
            }
            BuiltinFunction::Abs => {
                let Some(value) = sampling::constant_real(arg) else {
                    return Ok(None);
                };
                Ok(if value > 1.0e-9 {
                    Some(arg.clone())
                } else if value < -1.0e-9 {
                    Some(util::neg(arg.clone(), self.budget, self.cancel)?)
                } else {
                    None
                })
            }
            _ => Ok(None),
        }
    }

    /// `sqrt(4*y) = 2*sqrt(y)`: move a positive rational factor out.
    fn root_of_product(&self, arg: &SymbolicExpr) -> Result<Option<SymbolicExpr>, SymbolicError> {
        let SymbolicExpr::Mul(factors) = arg else {
            return Ok(None);
        };
        let Some(position) = factors.iter().position(
            |factor| matches!(factor, SymbolicExpr::Exact(value) if value.is_positive() && !value.is_one()),
        ) else {
            return Ok(None);
        };
        let root = self.simplify(&self.call(BuiltinFunction::Sqrt, factors[position].clone())?)?;
        if !matches!(root, SymbolicExpr::Exact(_)) {
            return Ok(None);
        }
        let mut rest = factors.clone();
        rest.remove(position);
        let rest = self.call(BuiltinFunction::Sqrt, self.mul(rest)?)?;
        Ok(Some(self.mul(vec![root, rest])?))
    }

    /// `exp(i*pi*q)` where the cosine and sine have closed forms.
    fn unit_exponential(&self, arg: &SymbolicExpr) -> Result<Option<SymbolicExpr>, SymbolicError> {
        let SymbolicExpr::Mul(factors) = arg else {
            return Ok(None);
        };
        let i = SymbolicExpr::Constant(Constant::ImaginaryUnit);
        let pi = SymbolicExpr::Constant(Constant::Pi);
        let angle: Vec<_> = factors.iter().filter(|f| **f != i).cloned().collect();
        let is_angle = angle.len() + 1 == factors.len()
            && angle.contains(&pi)
            && angle
                .iter()
                .all(|factor| *factor == pi || matches!(factor, SymbolicExpr::Exact(_)));
        if !is_angle {
            return Ok(None);
        }
        let angle = self.mul(angle)?;
        let cos = self.simplify(&self.call(BuiltinFunction::Cos, angle.clone())?)?;
        let sin = self.simplify(&self.call(BuiltinFunction::Sin, angle)?)?;
        let closed = |value: &SymbolicExpr| {
            !value.contains_call(BuiltinFunction::Cos) && !value.contains_call(BuiltinFunction::Sin)
        };
        if !closed(&cos) || !closed(&sin) {
            return Ok(None);
        }
        Ok(Some(util::add(
            vec![cos, self.mul(vec![i, sin])?],
            self.budget,
            self.cancel,
        )?))
    }

    /// Principal logarithm of a unit fraction, a negative number or `i`.
    fn logarithm(&self, arg: &SymbolicExpr) -> Result<Option<SymbolicExpr>, SymbolicError> {
        let i_pi = || {
            self.mul(vec![
                SymbolicExpr::Constant(Constant::ImaginaryUnit),
                SymbolicExpr::Constant(Constant::Pi),
            ])
        };
        match arg {
            SymbolicExpr::Constant(Constant::ImaginaryUnit) => {
                Ok(Some(self.mul(vec![self.rational(1, 2)?, i_pi()?])?))
            }
            SymbolicExpr::Exact(value)
                if value.numerator_i128() == 1 && value.denominator_i128() > 1 =>
            {
                let ln = self.call(
                    BuiltinFunction::Ln,
                    self.rational(value.denominator_i128(), 1)?,
                )?;
                Ok(Some(util::neg(ln, self.budget, self.cancel)?))
            }
            // ln(-i) = -i*pi/2
            SymbolicExpr::Mul(factors)
                if sampling::constant_value(arg)
                    .is_some_and(|value| value.re == 0.0 && value.im == -1.0)
                    && factors.contains(&SymbolicExpr::Constant(Constant::ImaginaryUnit)) =>
            {
                Ok(Some(self.mul(vec![self.rational(-1, 2)?, i_pi()?])?))
            }
            _ => {
                let negative = sampling::constant_real(arg).is_some_and(|value| value < -1.0e-9);
                if !negative {
                    return Ok(None);
                }
                let magnitude = util::neg(arg.clone(), self.budget, self.cancel)?;
                let ln = self.call(BuiltinFunction::Ln, magnitude)?;
                Ok(Some(util::add(
                    vec![ln, i_pi()?],
                    self.budget,
                    self.cancel,
                )?))
            }
        }
    }

    /// `atan2(y, x)` for constant coordinates on a special angle.
    fn quadrant_angle(
        &self,
        y: &SymbolicExpr,
        x: &SymbolicExpr,
    ) -> Result<Option<SymbolicExpr>, SymbolicError> {
        let (Some(height), Some(width)) = (sampling::constant_real(y), sampling::constant_real(x))
        else {
            return Ok(None);
        };
        let turn = |numerator, denominator| {
            self.mul(vec![
                self.rational(numerator, denominator)?,
                SymbolicExpr::Constant(Constant::Pi),
            ])
        };
        if width.abs() < 1.0e-12 {
            return Ok(if height.abs() < 1.0e-12 {
                None
            } else {
                Some(turn(if height > 0.0 { 1 } else { -1 }, 2)?)
            });
        }
        let slope = util::div(y.clone(), x.clone(), self.budget, self.cancel)?;
        let Some(angle) = self.inverse_trig(BuiltinFunction::Atan, &slope)? else {
            return Ok(None);
        };
        Ok(Some(if width > 0.0 {
            angle
        } else {
            let half_turn = turn(if height >= 0.0 { 1 } else { -1 }, 1)?;
            util::add(vec![angle, half_turn], self.budget, self.cancel)?
        }))
    }

    /// Angles that are multiples of `pi/12` with a square-root argument.
    fn inverse_trig(
        &self,
        builtin: BuiltinFunction,
        arg: &SymbolicExpr,
    ) -> Result<Option<SymbolicExpr>, SymbolicError> {
        let Some(value) = sampling::constant_real(arg) else {
            return Ok(None);
        };
        let square = self.simplify(&self.pow(arg.clone(), ExactRational::new(2, 1)?)?)?;
        let SymbolicExpr::Exact(square) = square else {
            return Ok(None);
        };
        let square = (square.numerator_i128(), square.denominator_i128());
        // First-quadrant angle as a fraction of pi.
        let angle = if builtin == BuiltinFunction::Atan {
            match square {
                (0, 1) => (0, 1),
                (1, 3) => (1, 6),
                (1, 1) => (1, 4),
                (3, 1) => (1, 3),
                _ => return Ok(None),
            }
        } else {
            match square {
                (0, 1) => (0, 1),
                (1, 4) => (1, 6),
                (1, 2) => (1, 4),
                (3, 4) => (1, 3),
                (1, 1) => (1, 2),
                _ => return Ok(None),
            }
        };
        let signed = if value < 0.0 { -angle.0 } else { angle.0 };
        let (numerator, denominator) = if builtin == BuiltinFunction::Acos {
            (angle.1 - 2 * signed, 2 * angle.1)
        } else {
            (signed, angle.1)
        };
        Ok(Some(self.mul(vec![
            self.rational(numerator, denominator)?,
            SymbolicExpr::Constant(Constant::Pi),
        ])?))
    }
}
