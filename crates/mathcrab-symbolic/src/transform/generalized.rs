//! Transforms that involve the Heaviside step `Φ` and the Dirac delta `Δ`.
//!
//! The delta is taken inside the integration range at its lower end, so the
//! Laplace transform of `Δ(t)` is 1.

use crate::assume::{AssumptionSet, Sign};
use crate::calculus::{differentiate_expression, sign_hint};
use crate::error::{CancelFlag, SymbolicBudget, SymbolicError};
use crate::expr::{BuiltinFunction, Constant, Symbol, SymbolicExpr, SymbolicFunction};
use crate::sampling;
use crate::util;

use super::{fourier_transform, inverse_laplace_transform, laplace_transform};

/// Largest order of a delta derivative.
const MAX_ORDER: i128 = 32;

/// Bounds and flags shared by the rules of one transform.
pub(super) struct Rules<'a> {
    pub operation: &'static str,
    pub signs: &'a AssumptionSet,
    pub budget: &'a SymbolicBudget,
    pub cancel: &'a dyn CancelFlag,
    pub depth: usize,
}

/// `Δ(order, slope*x + offset)` or `Φ(slope*x + offset)`, with
/// `root = -offset/slope`.
struct Jump {
    order: Option<u32>,
    slope: SymbolicExpr,
    root: SymbolicExpr,
    rest: SymbolicExpr,
}

fn factors_of(expr: &SymbolicExpr) -> Vec<SymbolicExpr> {
    match expr {
        SymbolicExpr::Mul(factors) => factors.clone(),
        single => vec![single.clone()],
    }
}

/// Whether `expr` calls one of `wanted` with an argument in `variable`.
pub(super) fn calls(expr: &SymbolicExpr, variable: &Symbol, wanted: &[BuiltinFunction]) -> bool {
    match expr {
        SymbolicExpr::Call { function, args } => {
            (matches!(function, SymbolicFunction::Builtin(builtin) if wanted.contains(builtin))
                && args.iter().any(|arg| arg.contains_symbol(variable)))
                || args.iter().any(|arg| calls(arg, variable, wanted))
        }
        SymbolicExpr::Add(children) | SymbolicExpr::Mul(children) => {
            children.iter().any(|child| calls(child, variable, wanted))
        }
        SymbolicExpr::Pow { base, exponent } => {
            calls(base, variable, wanted) || calls(exponent, variable, wanted)
        }
        _ => false,
    }
}

impl Rules<'_> {
    fn formula(
        &self,
        source: &str,
        bindings: &[(&str, &SymbolicExpr)],
    ) -> Result<SymbolicExpr, SymbolicError> {
        util::formula(source, bindings, self.budget, self.cancel)
    }

    fn tidy(&self, expr: SymbolicExpr) -> Result<SymbolicExpr, SymbolicError> {
        util::tidy_or_keep(expr, self.budget, self.cancel)
    }

    fn substitute(
        &self,
        expr: &SymbolicExpr,
        variable: &Symbol,
        value: &SymbolicExpr,
    ) -> Result<SymbolicExpr, SymbolicError> {
        util::substitute_var(expr, variable, value, self.budget, self.cancel)
    }

    fn unsupported(&self, reason: impl Into<String>) -> SymbolicError {
        SymbolicError::Unsupported {
            operation: self.operation,
            reason: reason.into(),
        }
    }

    /// Sign of a constant, from its value or the assumptions about it.
    pub(super) fn sign(&self, expr: &SymbolicExpr) -> Result<i8, SymbolicError> {
        if expr.is_zero() {
            return Ok(0);
        }
        if let Some(sign) = sign_hint(expr) {
            return Ok(sign);
        }
        match self.signs.sign_of(expr) {
            Sign::Positive => Ok(1),
            Sign::Negative => Ok(-1),
            Sign::Zero => Ok(0),
            _ => Err(self.unsupported(format!(
                "the result depends on the sign of `{expr}`; state it with assume"
            ))),
        }
    }

    /// First step or delta among the factors of `expr`.
    fn jump(
        &self,
        expr: &SymbolicExpr,
        variable: &Symbol,
        wanted: BuiltinFunction,
    ) -> Result<Option<Jump>, SymbolicError> {
        let mut factors = factors_of(expr);
        for index in 0..factors.len() {
            let factor = match &factors[index] {
                // Φ^n = Φ except in single points.
                SymbolicExpr::Pow { base, exponent }
                    if wanted == BuiltinFunction::Heaviside
                        && matches!(exponent.as_ref(), SymbolicExpr::Exact(power)
                            if power.is_integer() && power.is_positive()) =>
                {
                    base.as_ref()
                }
                other => other,
            };
            let SymbolicExpr::Call { function, args } = factor else {
                continue;
            };
            let Some(argument) = args.last().filter(|arg| arg.contains_symbol(variable)) else {
                continue;
            };
            if *function != SymbolicFunction::Builtin(wanted) {
                continue;
            }
            let Some((slope, offset)) =
                util::split_linear(argument, variable, self.budget, self.cancel)?
            else {
                return Err(self.unsupported(format!("{wanted} of a nonlinear argument")));
            };
            let order = match (wanted, args.as_slice()) {
                (BuiltinFunction::Dirac, [SymbolicExpr::Exact(order), _]) => Some(
                    order
                        .as_integer()
                        .filter(|order| (0..=MAX_ORDER).contains(order))
                        .and_then(|order| u32::try_from(order).ok())
                        .ok_or_else(|| {
                            self.unsupported("the order of a delta must be a small whole number")
                        })?,
                ),
                (BuiltinFunction::Dirac, [_, _]) => {
                    return Err(self.unsupported("the order of a delta must be a number"));
                }
                (BuiltinFunction::Dirac, _) => Some(0),
                _ => None,
            };
            let root = self.tidy(self.formula("-$b/$a", &[("a", &slope), ("b", &offset)])?)?;
            factors.remove(index);
            let rest = util::mul(factors, self.budget, self.cancel)?;
            return Ok(Some(Jump {
                order,
                slope,
                root,
                rest,
            }));
        }
        Ok(None)
    }

    /// `∫ rest(x) * Δ(order, slope*(x - root)) * kernel(x) dx` over an
    /// interval around the root.
    fn sift(
        &self,
        jump: &Jump,
        kernel: &SymbolicExpr,
        variable: &Symbol,
    ) -> Result<SymbolicExpr, SymbolicError> {
        let order = jump.order.unwrap_or(0);
        let mut value = util::mul(
            vec![jump.rest.clone(), kernel.clone()],
            self.budget,
            self.cancel,
        )?;
        if order > 0 {
            value =
                differentiate_expression(&value, variable, order, self.budget, self.cancel)?.expr;
        }
        let value = self.substitute(&value, variable, &jump.root)?;
        let power = util::integer(i128::from(order), self.budget)?;
        self.tidy(self.formula(
            "$v*(-1)^$n/($a^$n*abs($a))",
            &[("v", &value), ("n", &power), ("a", &jump.slope)],
        )?)
    }

    /// Multiply out once; `None` when that changes nothing.
    fn expanded(&self, expr: &SymbolicExpr) -> Result<Option<SymbolicExpr>, SymbolicError> {
        let expanded = crate::keywords::expand_expression(expr, self.budget, self.cancel)?;
        Ok((expanded != *expr).then_some(expanded))
    }

    /// Laplace transform of a term with a step or a delta.
    pub(super) fn laplace(
        &self,
        expr: &SymbolicExpr,
        t: &Symbol,
        s: &Symbol,
    ) -> Result<SymbolicExpr, SymbolicError> {
        let next = |expr: &SymbolicExpr| {
            laplace_transform(
                expr,
                t,
                s,
                self.signs,
                self.budget,
                self.cancel,
                self.depth + 1,
            )
        };
        let time = SymbolicExpr::Symbol(t.clone());
        let frequency = SymbolicExpr::Symbol(s.clone());
        if let Some(jump) = self.jump(expr, t, BuiltinFunction::Dirac)? {
            if self.sign(&jump.root)? < 0 {
                return Ok(util::zero());
            }
            let kernel = self.formula("exp(-$s*$t)", &[("s", &frequency), ("t", &time)])?;
            return self.sift(&jump, &kernel, t);
        }
        if let Some(jump) = self.jump(expr, t, BuiltinFunction::Heaviside)? {
            let delay = if self.sign(&jump.root)? > 0 {
                let later = self.formula("$t + $r", &[("t", &time), ("r", &jump.root)])?;
                let shifted = self.substitute(&jump.rest, t, &later)?;
                let transformed = next(&shifted)?;
                self.formula(
                    "exp(-$r*$s)*$f",
                    &[("r", &jump.root), ("s", &frequency), ("f", &transformed)],
                )?
            } else {
                next(&jump.rest)?
            };
            if self.sign(&jump.slope)? > 0 {
                return Ok(delay);
            }
            // Φ(-u) = 1 - Φ(u)
            return util::sub(next(&jump.rest)?, delay, self.budget, self.cancel);
        }
        match self.expanded(expr)? {
            Some(expanded) => next(&expanded),
            None => Err(self.unsupported("a step or delta occurs inside another function")),
        }
    }

    /// Inverse Laplace transform of `exp(-a*s)` factors, polynomials and
    /// improper fractions. `None` leaves the term to the other rules.
    pub(super) fn inverse_laplace(
        &self,
        expr: &SymbolicExpr,
        s: &Symbol,
        t: &Symbol,
    ) -> Result<Option<SymbolicExpr>, SymbolicError> {
        let (budget, cancel) = (self.budget, self.cancel);
        let next = |expr: &SymbolicExpr| {
            inverse_laplace_transform(expr, s, t, self.signs, budget, cancel, self.depth + 1)
        };
        let time = SymbolicExpr::Symbol(t.clone());
        // Polynomials become derivatives of the delta.
        let deltas = |coefficients: std::collections::BTreeMap<u32, SymbolicExpr>| {
            let terms = coefficients
                .iter()
                .map(|(order, value)| {
                    let order = util::integer(i128::from(*order), budget)?;
                    self.formula("$c*Δ($n, $t)", &[("c", value), ("n", &order), ("t", &time)])
                })
                .collect::<Result<Vec<_>, _>>()?;
            util::add(terms, budget, cancel)
        };
        if let Some(coefficients) =
            util::polynomial_coeffs(expr, s, MAX_ORDER as u32, budget, cancel)?
        {
            return deltas(coefficients).map(Some);
        }
        if calls(expr, s, &[BuiltinFunction::Exp]) {
            let factors = factors_of(expr);
            if let Some((exponent, rest)) =
                super::extract_exponential_factor(&factors, s, budget, cancel)?
                && let Some((rate, offset)) = util::split_linear(&exponent, s, budget, cancel)?
            {
                let scale = util::builtin(BuiltinFunction::Exp, vec![offset], budget, cancel)?;
                let rest = next(&util::mul(rest, budget, cancel)?)?;
                match self.sign(&rate)? {
                    0 => return util::mul(vec![scale, rest], budget, cancel).map(Some),
                    1 => {
                        return Err(self.unsupported(
                            "a growing exponential is not the transform of a causal function",
                        ));
                    }
                    _ => {}
                }
                // f(t - a)*Φ(t - a); a delta needs no step of its own.
                let earlier = self.formula("$t + $k", &[("t", &time), ("k", &rate)])?;
                let terms = match rest {
                    SymbolicExpr::Add(terms) => terms,
                    single => vec![single],
                };
                let mut shifted = Vec::with_capacity(terms.len());
                for term in terms {
                    let moved = self.substitute(&term, t, &earlier)?;
                    let stepped = calls(
                        &term,
                        t,
                        &[BuiltinFunction::Dirac, BuiltinFunction::Heaviside],
                    );
                    shifted.push(if stepped {
                        self.formula("$c*$f", &[("c", &scale), ("f", &moved)])?
                    } else {
                        self.formula(
                            "$c*$f*Φ($u)",
                            &[("c", &scale), ("f", &moved), ("u", &earlier)],
                        )?
                    });
                }
                return util::add(shifted, budget, cancel).map(Some);
            }
            return match self.expanded(expr)? {
                Some(expanded) => next(&expanded).map(Some),
                None => Err(self.unsupported("expression is outside the inverse Laplace table")),
            };
        }
        // Improper fraction: polynomial plus proper remainder.
        let Some((numerator, denominator)) =
            crate::solve::split_rational_expression(expr, s, budget, cancel)?
        else {
            return Ok(None);
        };
        let coefficients =
            |expr: &SymbolicExpr| util::polynomial_coeffs(expr, s, 32, budget, cancel);
        let (Some(mut top), Some(bottom)) =
            (coefficients(&numerator)?, coefficients(&denominator)?)
        else {
            return Ok(None);
        };
        let Some((&degree, leading)) = bottom.last_key_value() else {
            return Ok(None);
        };
        if degree == 0
            || top
                .last_key_value()
                .is_none_or(|(power, _)| *power < degree)
        {
            return Ok(None);
        }
        let mut quotient = std::collections::BTreeMap::new();
        while let Some((&power, _)) = top.last_key_value() {
            if power < degree {
                break;
            }
            let Some(value) = top.remove(&power) else {
                break;
            };
            let share = self.tidy(self.formula("$v/$l", &[("v", &value), ("l", leading)])?)?;
            for (below, coefficient) in bottom.range(..degree) {
                let slot = power - degree + below;
                let current = top.remove(&slot).unwrap_or_else(util::zero);
                let reduced = self.tidy(self.formula(
                    "$x - $q*$c",
                    &[("x", &current), ("q", &share), ("c", coefficient)],
                )?)?;
                if !reduced.is_zero() {
                    top.insert(slot, reduced);
                }
            }
            quotient.insert(power - degree, share);
        }
        let variable = SymbolicExpr::Symbol(s.clone());
        let mut remainder = Vec::with_capacity(top.len());
        for (power, value) in &top {
            let power = util::integer(i128::from(*power), budget)?;
            remainder
                .push(self.formula("$c*$s^$n", &[("c", value), ("s", &variable), ("n", &power)])?);
        }
        let singular = deltas(quotient)?;
        let remainder = util::div(
            util::add(remainder, budget, cancel)?,
            denominator,
            budget,
            cancel,
        )?;
        let regular = if remainder.is_zero() {
            util::zero()
        } else {
            next(&remainder)?
        };
        util::add(vec![singular, regular], budget, cancel).map(Some)
    }

    /// Z transform of a sequence with a step or a Kronecker delta.
    pub(super) fn z(
        &self,
        expr: &SymbolicExpr,
        n: &Symbol,
        z: &Symbol,
    ) -> Result<SymbolicExpr, SymbolicError> {
        let (budget, cancel) = (self.budget, self.cancel);
        let next = |expr: &SymbolicExpr| {
            super::z_transform(expr, n, z, self.signs, budget, cancel, self.depth + 1)
        };
        let index = SymbolicExpr::Symbol(n.clone());
        let target = SymbolicExpr::Symbol(z.clone());
        let factors = factors_of(expr);
        for (position, factor) in factors.iter().enumerate() {
            let SymbolicExpr::Call {
                function: SymbolicFunction::Builtin(BuiltinFunction::Kronecker),
                args,
            } = factor
            else {
                continue;
            };
            // δ(n, k) picks one element.
            let [left, right] = args.as_slice() else {
                continue;
            };
            let gap = util::sub(left.clone(), right.clone(), budget, cancel)?;
            let Some((slope, offset)) = util::split_linear(&gap, n, budget, cancel)? else {
                return Err(self.unsupported("a Kronecker delta of a nonlinear index"));
            };
            if slope.is_zero() {
                continue;
            }
            let at = self.tidy(self.formula("-$b/$a", &[("a", &slope), ("b", &offset)])?)?;
            if matches!(&at, SymbolicExpr::Exact(at) if !at.is_integer()) || self.sign(&at)? < 0 {
                return Ok(util::zero());
            }
            let mut rest = factors.clone();
            rest.remove(position);
            let value = self.substitute(&util::mul(rest, budget, cancel)?, n, &at)?;
            return self.formula("$v*$z^(-$k)", &[("v", &value), ("z", &target), ("k", &at)]);
        }
        let Some(jump) = self.jump(expr, n, BuiltinFunction::Heaviside)? else {
            return match self.expanded(expr)? {
                Some(expanded) => next(&expanded),
                None => Err(self.unsupported("a step or delta occurs inside another function")),
            };
        };
        if self.sign(&jump.slope)? < 0 {
            // Φ(-u) = 1 - Φ(u)
            let rising = self.formula(
                "$g*Φ($n - $r)",
                &[("g", &jump.rest), ("n", &index), ("r", &jump.root)],
            )?;
            return util::sub(next(&jump.rest)?, next(&rising)?, budget, cancel);
        }
        let SymbolicExpr::Exact(root) = &jump.root else {
            return Err(self.unsupported("the step of a sequence must be at a number"));
        };
        if root.is_negative() {
            return next(&jump.rest);
        }
        // The first element that counts fully, and half of the one on the step.
        let on_step = root.is_integer();
        let first = if on_step {
            root.numerator_i128() + 1
        } else {
            root.numerator_i128().div_euclid(root.denominator_i128()) + 1
        };
        let first = util::integer(first, budget)?;
        let later = self.formula("$n + $k", &[("n", &index), ("k", &first)])?;
        let shifted = next(&self.substitute(&jump.rest, n, &later)?)?;
        let tail = self.formula(
            "$f*$z^(-$k)",
            &[("f", &shifted), ("z", &target), ("k", &first)],
        )?;
        if !on_step {
            return Ok(tail);
        }
        let half = self.substitute(&jump.rest, n, &jump.root)?;
        let half = self.formula(
            "$v/2*$z^(-$k)",
            &[("v", &half), ("z", &target), ("k", &jump.root)],
        )?;
        self.tidy(util::add(vec![tail, half], budget, cancel)?)
    }

    /// Fourier transform `∫ f(t)*exp(-i*w*t) dt` of a term outside the table
    /// of ordinary functions. `None` when no rule applies.
    pub(super) fn fourier(
        &self,
        expr: &SymbolicExpr,
        t: &Symbol,
        w: &Symbol,
    ) -> Result<Option<SymbolicExpr>, SymbolicError> {
        let (budget, cancel) = (self.budget, self.cancel);
        let next = |expr: &SymbolicExpr| {
            fourier_transform(expr, t, w, self.signs, budget, cancel, self.depth + 1)
        };
        let time = SymbolicExpr::Symbol(t.clone());
        let frequency = SymbolicExpr::Symbol(w.clone());
        let i = SymbolicExpr::Constant(Constant::ImaginaryUnit);
        if util::is_free_of(expr, t) {
            return self
                .formula("2*pi*$c*Δ($w)", &[("c", expr), ("w", &frequency)])
                .map(Some);
        }
        if let Some(jump) = self.jump(expr, t, BuiltinFunction::Dirac)? {
            let kernel = self.formula("exp(-i*$w*$t)", &[("w", &frequency), ("t", &time)])?;
            return self.sift(&jump, &kernel, t).map(Some);
        }
        // Signs and absolute values of linear arguments are steps.
        if let Some(stepped) = self.signs_as_steps(expr, t)? {
            return next(&stepped).map(Some);
        }
        let factors = factors_of(expr);
        // exp(i*k*t + c)*g(t) -> exp(c)*G(w - k)
        for (index, factor) in factors.iter().enumerate() {
            let SymbolicExpr::Call {
                function: SymbolicFunction::Builtin(builtin),
                args,
            } = factor
            else {
                continue;
            };
            let [argument] = args.as_slice() else {
                continue;
            };
            let Some((slope, offset)) = util::split_linear(argument, t, budget, cancel)? else {
                continue;
            };
            if slope.is_zero() {
                continue;
            }
            let rest = || {
                let mut rest = factors.clone();
                rest.remove(index);
                util::mul(rest, budget, cancel)
            };
            match builtin {
                BuiltinFunction::Exp => {
                    let Some((real, turn)) = super::split_complex_parts(&slope) else {
                        continue;
                    };
                    if self.tidy(turn.clone())?.is_zero() {
                        continue;
                    }
                    let rest = self.formula(
                        "exp($r*$t + $c)*$g",
                        &[("r", &real), ("t", &time), ("c", &offset), ("g", &rest()?)],
                    )?;
                    let lower = self.formula("$w - $k", &[("w", &frequency), ("k", &turn)])?;
                    return self.substitute(&next(&rest)?, w, &lower).map(Some);
                }
                BuiltinFunction::Sin | BuiltinFunction::Cos if !self.decays(&rest()?, t)? => {
                    let base = next(&rest()?)?;
                    let below = self.formula("$w - $k", &[("w", &frequency), ("k", &slope)])?;
                    let above = self.formula("$w + $k", &[("w", &frequency), ("k", &slope)])?;
                    let below = self.substitute(&base, w, &below)?;
                    let above = self.substitute(&base, w, &above)?;
                    let source = if *builtin == BuiltinFunction::Cos {
                        "(exp(i*$c)*$l + exp(-i*$c)*$u)/2"
                    } else {
                        "(exp(i*$c)*$l - exp(-i*$c)*$u)/(2*i)"
                    };
                    let value =
                        self.formula(source, &[("c", &offset), ("l", &below), ("u", &above)])?;
                    return self.collect_deltas(&value, w).map(Some);
                }
                _ => {}
            }
        }
        if let Some(jump) = self.jump(expr, t, BuiltinFunction::Heaviside)? {
            if self.sign(&jump.slope)? < 0 {
                // f(-t) -> F(-w)
                let mirrored = util::neg(time.clone(), budget, cancel)?;
                let mirrored = self.substitute(expr, t, &mirrored)?;
                let back = util::neg(frequency, budget, cancel)?;
                return self.substitute(&next(&mirrored)?, w, &back).map(Some);
            }
            if !jump.root.is_zero() {
                let later = self.formula("$t + $r", &[("t", &time), ("r", &jump.root)])?;
                let shifted = self.formula(
                    "$g*Φ($t)",
                    &[
                        ("g", &self.substitute(&jump.rest, t, &later)?),
                        ("t", &time),
                    ],
                )?;
                let transformed = next(&shifted)?;
                let value = self.formula(
                    "exp(-i*$r*$w)*$f",
                    &[("r", &jump.root), ("w", &frequency), ("f", &transformed)],
                )?;
                return self.collect_deltas(&value, w).map(Some);
            }
            if util::is_free_of(&jump.rest, t) {
                return self
                    .formula(
                        "$c*(pi*Δ($w) - i/$w)",
                        &[("c", &jump.rest), ("w", &frequency)],
                    )
                    .map(Some);
            }
            if calls(&jump.rest, t, &[BuiltinFunction::Heaviside]) {
                return match self.merge_steps(&jump, t)? {
                    Some(merged) => next(&merged).map(Some),
                    None => Err(self.unsupported("these steps do not combine")),
                };
            }
            // A decaying causal function: its Laplace transform at i*w.
            if self.decays(&jump.rest, t)? {
                let s = Symbol::new("__mc_fourier_s");
                let transformed =
                    laplace_transform(&jump.rest, t, &s, self.signs, budget, cancel, 0)?;
                let turned = self.formula("i*$w", &[("w", &frequency)])?;
                return self.substitute(&transformed, &s, &turned).map(Some);
            }
        }
        // t^n*f(t) -> i^n*F^(n)(w), and its counterpart for t^(-n).
        for (index, factor) in factors.iter().enumerate() {
            let Some(power) = super::power_of(factor, t).and_then(|power| power.as_integer())
            else {
                continue;
            };
            let mut rest = factors.clone();
            rest.remove(index);
            let rest = util::mul(rest, budget, cancel)?;
            if (1..=8).contains(&power) {
                let transformed = next(&rest)?;
                let order = power as u32;
                let derivative =
                    differentiate_expression(&transformed, w, order, budget, cancel)?.expr;
                let order = util::integer(power, budget)?;
                return self
                    .formula("$i^$n*$d", &[("i", &i), ("n", &order), ("d", &derivative)])
                    .map(Some);
            }
            if (-8..=-1).contains(&power) && util::is_free_of(&rest, t) {
                let factorial = util::integer((1..-power).product(), budget)?;
                let order = util::integer(-power - 1, budget)?;
                return self
                    .formula(
                        "-i*pi*$c*(-i*$w)^$n/$f*sign($w)",
                        &[
                            ("c", &rest),
                            ("w", &frequency),
                            ("n", &order),
                            ("f", &factorial),
                        ],
                    )
                    .map(Some);
            }
        }
        if let Some(sum) = crate::calculus::linearize_trigonometric(expr, t, budget, cancel)?
            .filter(|sum| sum != expr)
        {
            return next(&sum).map(Some);
        }
        match self.expanded(expr)? {
            Some(expanded) => next(&expanded).map(Some),
            None => Ok(None),
        }
    }

    /// Whether a causal function is a decaying exponential times polynomials
    /// and oscillations.
    fn decays(&self, expr: &SymbolicExpr, t: &Symbol) -> Result<bool, SymbolicError> {
        let mut rate = Vec::new();
        for factor in factors_of(expr) {
            if util::is_free_of(&factor, t) {
                continue;
            }
            if let SymbolicExpr::Call {
                function: SymbolicFunction::Builtin(builtin),
                args,
            } = &factor
                && let [argument] = args.as_slice()
            {
                match builtin {
                    BuiltinFunction::Exp => {
                        let Some((slope, _)) =
                            util::split_linear(argument, t, self.budget, self.cancel)?
                        else {
                            return Ok(false);
                        };
                        rate.push(slope);
                        continue;
                    }
                    BuiltinFunction::Sin | BuiltinFunction::Cos => continue,
                    BuiltinFunction::Heaviside => continue,
                    _ => return Ok(false),
                }
            }
            if util::polynomial_coeffs(&factor, t, 8, self.budget, self.cancel)?.is_none() {
                return Ok(false);
            }
        }
        if rate.is_empty() {
            return Ok(false);
        }
        let rate = self.tidy(util::add(rate, self.budget, self.cancel)?)?;
        if self.sign(&rate)? < 0 {
            Ok(true)
        } else {
            Err(self.unsupported("a growing exponential has no Fourier transform"))
        }
    }

    /// `rest*Φ(t)` with another step in `rest`: a product of two steps is a
    /// step or a difference of steps.
    fn merge_steps(&self, first: &Jump, t: &Symbol) -> Result<Option<SymbolicExpr>, SymbolicError> {
        let Some(second) = self.jump(&first.rest, t, BuiltinFunction::Heaviside)? else {
            return Ok(None);
        };
        // The first step rises at zero.
        let after = self.sign(&second.root)?;
        let time = SymbolicExpr::Symbol(t.clone());
        let bindings = [("g", &second.rest), ("t", &time), ("r", &second.root)];
        let source = match (self.sign(&second.slope)? > 0, after > 0) {
            (true, true) => "$g*Φ($t - $r)",
            (true, false) => "$g*Φ($t)",
            (false, true) => "$g*Φ($t) - $g*Φ($t - $r)",
            (false, false) => return Ok(Some(util::zero())),
        };
        self.formula(source, &bindings).map(Some)
    }

    /// Replace the first `sign(u)` or `abs(u)` by steps.
    fn signs_as_steps(
        &self,
        expr: &SymbolicExpr,
        t: &Symbol,
    ) -> Result<Option<SymbolicExpr>, SymbolicError> {
        for factor in factors_of(expr) {
            if let SymbolicExpr::Call {
                function: SymbolicFunction::Builtin(builtin),
                args,
            } = &factor
                && let [argument] = args.as_slice()
                && util::split_linear(argument, t, self.budget, self.cancel)?
                    .is_some_and(|(slope, _)| !slope.is_zero())
            {
                let source = match builtin {
                    BuiltinFunction::Sign => "2*Φ($u) - 1",
                    BuiltinFunction::Abs => "2*$u*Φ($u) - $u",
                    _ => continue,
                };
                let stepped = self.formula(source, &[("u", argument)])?;
                let replaced =
                    util::replace_subexpr(expr, &factor, &stepped, self.budget, self.cancel)?;
                return self.expanded(&replaced).map(|sum| sum.or(Some(replaced)));
            }
        }
        Ok(None)
    }

    /// `g(w)*Δ(w - c)` is `g(c)*Δ(w - c)`, wherever `g` has a value there.
    /// Sums of the two forms then cancel.
    pub(super) fn collect_deltas(
        &self,
        expr: &SymbolicExpr,
        w: &Symbol,
    ) -> Result<SymbolicExpr, SymbolicError> {
        if !calls(expr, w, &[BuiltinFunction::Dirac]) {
            return Ok(expr.clone());
        }
        let expanded = self.expanded(expr)?.unwrap_or_else(|| expr.clone());
        let terms = match expanded {
            SymbolicExpr::Add(terms) => terms,
            single => vec![single],
        };
        let variable = SymbolicExpr::Symbol(w.clone());
        let mut result = Vec::with_capacity(terms.len());
        for term in terms {
            let Some(jump) = self.jump(&term, w, BuiltinFunction::Dirac)? else {
                result.push(term);
                continue;
            };
            let order = jump.order.unwrap_or(0);
            // g*Δ(n, u) = Σ (-1)^k*C(n, k)*g^(k)(c)*Δ(n - k, u)
            let mut binomial = 1_i128;
            for k in 0..=order {
                let derivative = if k == 0 {
                    jump.rest.clone()
                } else {
                    differentiate_expression(&jump.rest, w, k, self.budget, self.cancel)?.expr
                };
                let value = self.tidy(self.substitute(&derivative, w, &jump.root)?)?;
                let left = util::integer(i128::from(order - k), self.budget)?;
                let total = util::integer(i128::from(order), self.budget)?;
                let sign = if k % 2 == 0 { binomial } else { -binomial };
                let weight = util::integer(sign, self.budget)?;
                // Δ(n, a*(w - c)) = Δ(n, w - c)/(a^n*|a|)
                result.push(self.formula(
                    "$b*$v/($a^$m*abs($a))*Δ($n, $w - $c)",
                    &[
                        ("b", &weight),
                        ("v", &value),
                        ("a", &jump.slope),
                        ("m", &total),
                        ("n", &left),
                        ("w", &variable),
                        ("c", &jump.root),
                    ],
                )?);
                binomial = binomial * i128::from(order - k) / i128::from(k + 1);
            }
        }
        util::add(result, self.budget, self.cancel)
    }

    /// Inverse Fourier transform of what the table does not cover.
    pub(super) fn inverse_fourier(
        &self,
        expr: &SymbolicExpr,
        w: &Symbol,
        t: &Symbol,
    ) -> Result<SymbolicExpr, SymbolicError> {
        let (budget, cancel) = (self.budget, self.cancel);
        let next = |expr: &SymbolicExpr| {
            super::inverse_fourier_transform(expr, w, t, self.signs, budget, cancel, self.depth + 1)
        };
        let time = SymbolicExpr::Symbol(t.clone());
        // exp(i*k*w)*F(w) -> f(t + k)
        if let Some((exponent, rest)) =
            super::extract_exponential_factor(&factors_of(expr), w, budget, cancel)?
            && let Some((slope, offset)) = util::split_linear(&exponent, w, budget, cancel)?
            && let Some((real, turn)) = super::split_complex_parts(&slope)
            && self.tidy(real)?.is_zero()
        {
            let base = next(&util::mul(rest, budget, cancel)?)?;
            let later = self.formula("$t + $k", &[("t", &time), ("k", &turn)])?;
            let shifted = self.substitute(&base, t, &later)?;
            return self.formula("exp($c)*$f", &[("c", &offset), ("f", &shifted)]);
        }
        // Poles in the left half plane of s = i*w belong to a causal function.
        let s = Symbol::new("__mc_fourier_s");
        let turned = self.formula("-i*$s", &[("s", &SymbolicExpr::Symbol(s.clone()))])?;
        let laplace = self.substitute(expr, w, &turned)?;
        let mut laplace = self.tidy(laplace)?;
        // A constant factor i has moved into the numerator.
        let mut factor = util::one();
        if super::contains_imaginary(&laplace) {
            let turned = self.tidy(self.formula("i*$f", &[("f", &laplace)])?)?;
            if !super::contains_imaginary(&turned) {
                laplace = turned;
                factor = self.formula("-i", &[])?;
            }
        }
        if !super::contains_imaginary(&laplace)
            && let Some(poles) = super::poles::real_parts(&laplace, &s, budget, cancel)?
            && !poles.is_empty()
            && poles.iter().all(|pole| !pole.is_zero())
        {
            let mut causal = true;
            for pole in &poles {
                causal &= self.sign(pole)? < 0;
            }
            if causal {
                let value =
                    inverse_laplace_transform(&laplace, &s, t, self.signs, budget, cancel, 0)?;
                let terms = match value {
                    SymbolicExpr::Add(terms) => terms,
                    single => vec![single],
                };
                // The whole regular part shares one step.
                let (singular, regular): (Vec<_>, Vec<_>) = terms
                    .into_iter()
                    .partition(|term| calls(term, t, &[BuiltinFunction::Dirac]));
                let regular = util::add(regular, budget, cancel)?;
                let regular = self.formula("$f*Φ($t)", &[("f", &regular), ("t", &time)])?;
                let singular = util::add(singular, budget, cancel)?;
                return self.formula(
                    "$k*($d + $f)",
                    &[("k", &factor), ("d", &singular), ("f", &regular)],
                );
            }
        }
        // f(t) = F{F}(-t)/(2*pi)
        let mirror = Symbol::new("__mc_fourier_t");
        let forward = Rules {
            depth: self.depth + 1,
            ..*self
        };
        let transformed =
            match fourier_transform(expr, w, &mirror, self.signs, budget, cancel, forward.depth) {
                Err(SymbolicError::Unsupported { reason, .. }) if !reason.contains("assume") => {
                    return match self.expanded(expr)? {
                        Some(expanded) => next(&expanded),
                        None => Err(self.unsupported(
                            "expression is outside the supported inverse Fourier table",
                        )),
                    };
                }
                other => other?,
            };
        let back = util::neg(time, budget, cancel)?;
        let value = self.substitute(&transformed, &mirror, &back)?;
        let value = self.even_deltas(&value, t)?;
        self.formula("$f/(2*pi)", &[("f", &value)])
    }

    /// Shorter of a Fourier result and its form with sines and cosines for
    /// complex exponentials and steps for signs.
    pub(super) fn polish(
        &self,
        expr: SymbolicExpr,
        variable: &Symbol,
    ) -> Result<SymbolicExpr, SymbolicError> {
        if !calls(
            &expr,
            variable,
            &[BuiltinFunction::Exp, BuiltinFunction::Sign],
        ) {
            return Ok(expr);
        }
        let real = self.without_phases(&expr, variable)?;
        let real = self.tidy(self.expanded(&real)?.unwrap_or(real))?;
        let shown = self.tidy(expr.clone())?;
        Ok(
            if crate::present::size(&real) < crate::present::size(&shown) {
                real
            } else {
                expr
            },
        )
    }

    fn without_phases(
        &self,
        expr: &SymbolicExpr,
        variable: &Symbol,
    ) -> Result<SymbolicExpr, SymbolicError> {
        let all = |children: &[SymbolicExpr]| {
            children
                .iter()
                .map(|child| self.without_phases(child, variable))
                .collect::<Result<Vec<_>, _>>()
        };
        match expr {
            SymbolicExpr::Add(terms) => util::add(all(terms)?, self.budget, self.cancel),
            SymbolicExpr::Mul(factors) => util::mul(all(factors)?, self.budget, self.cancel),
            SymbolicExpr::Call {
                function: SymbolicFunction::Builtin(BuiltinFunction::Sign),
                args,
            } => self.formula("2*Φ($u) - 1", &[("u", &args[0])]),
            SymbolicExpr::Call {
                function: SymbolicFunction::Builtin(BuiltinFunction::Exp),
                args,
            } => {
                let Some((slope, offset)) =
                    util::split_linear(&args[0], variable, self.budget, self.cancel)?
                else {
                    return Ok(expr.clone());
                };
                let Some((real, turn)) = super::split_complex_parts(&slope) else {
                    return Ok(expr.clone());
                };
                if !self.tidy(real)?.is_zero() || super::contains_imaginary(&offset) {
                    return Ok(expr.clone());
                }
                // cos(-x) and sin(-x) in terms of x, so terms can cancel.
                let turn = self.tidy(turn)?;
                let negative = sign_hint(&turn) == Some(-1);
                let rate = if negative {
                    util::neg(turn, self.budget, self.cancel)?
                } else {
                    turn
                };
                let at = SymbolicExpr::Symbol(variable.clone());
                self.formula(
                    if negative {
                        "exp($c)*(cos($k*$x) - i*sin($k*$x))"
                    } else {
                        "exp($c)*(cos($k*$x) + i*sin($k*$x))"
                    },
                    &[("c", &offset), ("k", &rate), ("x", &at)],
                )
            }
            _ => Ok(expr.clone()),
        }
    }

    /// Write `Δ(n, -t + c)` as `(-1)^n*Δ(n, t - c)`, and `sign(-t)`, `Φ(-t)`
    /// through `sign(t)` and `Φ(t)`.
    fn even_deltas(&self, expr: &SymbolicExpr, t: &Symbol) -> Result<SymbolicExpr, SymbolicError> {
        let all = |children: &[SymbolicExpr]| {
            children
                .iter()
                .map(|child| self.even_deltas(child, t))
                .collect::<Result<Vec<_>, _>>()
        };
        match expr {
            SymbolicExpr::Add(terms) => util::add(all(terms)?, self.budget, self.cancel),
            SymbolicExpr::Mul(factors) => util::mul(all(factors)?, self.budget, self.cancel),
            SymbolicExpr::Call {
                function: SymbolicFunction::Builtin(builtin),
                args,
            } if matches!(
                builtin,
                BuiltinFunction::Dirac | BuiltinFunction::Sign | BuiltinFunction::Heaviside
            ) =>
            {
                let Some(argument) = args.last() else {
                    return Ok(expr.clone());
                };
                let Some((slope, _)) = util::split_linear(argument, t, self.budget, self.cancel)?
                else {
                    return Ok(expr.clone());
                };
                if sampling::constant_real(&slope).is_none_or(|slope| slope >= 0.0) {
                    return Ok(expr.clone());
                }
                let flipped = self.formula("-($u)", &[("u", argument)])?;
                let flipped = self.expanded(&flipped)?.unwrap_or(flipped);
                match (builtin, args.as_slice()) {
                    (BuiltinFunction::Sign, _) => self.formula("-sign($u)", &[("u", &flipped)]),
                    (BuiltinFunction::Heaviside, _) => {
                        self.formula("1 - Φ($u)", &[("u", &flipped)])
                    }
                    (_, [order, _]) => {
                        self.formula("(-1)^$n*Δ($n, $u)", &[("n", order), ("u", &flipped)])
                    }
                    _ => self.formula("Δ($u)", &[("u", &flipped)]),
                }
            }
            _ => Ok(expr.clone()),
        }
    }
}
