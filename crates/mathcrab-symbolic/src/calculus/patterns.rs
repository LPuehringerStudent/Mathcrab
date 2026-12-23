//! Closed-form antiderivatives beyond the basic table: quadratic
//! denominators and radicands with symbolic coefficients, distinct linear
//! factors, and powers and products of trigonometric functions.

use super::IntCtx;
use crate::assume::Condition;
use crate::error::SymbolicError;
use crate::exact::ExactRational;
use crate::expr::{BuiltinFunction, Symbol, SymbolicExpr, SymbolicFunction};
use crate::sampling;
use crate::util;

/// Largest power handled by reduction formulas and product-to-sum expansion.
const MAX_POWER: i32 = 12;

/// `a*x^2 + b*x + c`.
struct Quadratic {
    a: SymbolicExpr,
    b: SymbolicExpr,
    c: SymbolicExpr,
}

/// Sign that holds for all real values of the free symbols, or `None`.
pub(crate) fn sign_hint(expr: &SymbolicExpr) -> Option<i8> {
    if let Some(value) = sampling::constant_real(expr) {
        return if value > 1.0e-12 {
            Some(1)
        } else if value < -1.0e-12 {
            Some(-1)
        } else {
            None
        };
    }
    match expr {
        SymbolicExpr::Pow { exponent, .. }
            if matches!(exponent.as_ref(), SymbolicExpr::Exact(value)
                if value.as_integer().is_some_and(|power| power % 2 == 0)) =>
        {
            Some(1)
        }
        SymbolicExpr::Call {
            function: SymbolicFunction::Builtin(BuiltinFunction::Exp | BuiltinFunction::Cosh),
            ..
        } => Some(1),
        SymbolicExpr::Mul(factors) => factors
            .iter()
            .try_fold(1, |sign, factor| Some(sign * sign_hint(factor)?)),
        SymbolicExpr::Add(terms) => {
            let first = sign_hint(terms.first()?)?;
            terms
                .iter()
                .all(|term| sign_hint(term) == Some(first))
                .then_some(first)
        }
        _ => None,
    }
}

/// Polynomial in the variable of degree at most one, as `(slope, offset)`.
type Linear = (SymbolicExpr, SymbolicExpr);

impl IntCtx<'_> {
    pub(super) fn formula(
        &self,
        source: &str,
        bindings: &[(&str, &SymbolicExpr)],
    ) -> Result<SymbolicExpr, SymbolicError> {
        util::formula(source, bindings, self.budget, self.cancel)
    }

    fn int(&self, value: i32) -> Result<SymbolicExpr, SymbolicError> {
        util::integer(i128::from(value), self.budget)
    }

    fn quadratic(
        &self,
        expr: &SymbolicExpr,
        variable: &Symbol,
    ) -> Result<Option<Quadratic>, SymbolicError> {
        let Some(mut coeffs) =
            util::polynomial_coeffs(expr, variable, 2, self.budget, self.cancel)?
        else {
            return Ok(None);
        };
        let Some(a) = coeffs.remove(&2) else {
            return Ok(None);
        };
        Ok(Some(Quadratic {
            a,
            b: coeffs.remove(&1).unwrap_or_else(util::zero),
            c: coeffs.remove(&0).unwrap_or_else(util::zero),
        }))
    }

    /// Split a product into one factor accepted by `pick` and a linear
    /// polynomial made of the rest.
    fn split_linear_numerator<T>(
        &self,
        expr: &SymbolicExpr,
        variable: &Symbol,
        pick: impl Fn(&SymbolicExpr) -> Option<T>,
    ) -> Result<Option<(T, Linear)>, SymbolicError> {
        let factors = match expr {
            SymbolicExpr::Mul(factors) => factors.as_slice(),
            single => std::slice::from_ref(single),
        };
        let mut picked = None;
        let mut rest = Vec::new();
        for factor in factors {
            match pick(factor).filter(|_| factor.contains_symbol(variable)) {
                Some(_) if picked.is_some() => return Ok(None),
                Some(found) => picked = Some(found),
                None => rest.push(factor.clone()),
            }
        }
        let Some(picked) = picked else {
            return Ok(None);
        };
        let numerator = util::mul(rest, self.budget, self.cancel)?;
        Ok(
            util::split_linear(&numerator, variable, self.budget, self.cancel)?
                .map(|linear| (picked, linear)),
        )
    }

    /// `(p*x + r) / (a*x^2 + b*x + c)^n`.
    pub(super) fn try_quadratic_denominator(
        &mut self,
        expr: &SymbolicExpr,
        variable: &Symbol,
    ) -> Result<Option<SymbolicExpr>, SymbolicError> {
        let Some(((base, power), (p, r))) =
            self.split_linear_numerator(expr, variable, |factor| match factor {
                SymbolicExpr::Pow { base, exponent } => match exponent.as_ref() {
                    SymbolicExpr::Exact(value) if value.is_negative() => value
                        .as_integer()
                        .and_then(|power| i32::try_from(-power).ok())
                        .filter(|power| *power <= MAX_POWER)
                        .map(|power| ((**base).clone(), power)),
                    _ => None,
                },
                _ => None,
            })?
        else {
            return Ok(None);
        };
        let Some(quadratic) = self.quadratic(&base, variable)? else {
            return Ok(None);
        };
        let Quadratic { a, b, c } = &quadratic;
        let (budget, cancel) = (self.budget, self.cancel);
        let x = SymbolicExpr::Symbol(variable.clone());
        let discriminant = util::tidy(
            &self.formula("4*$a*$c - $b^2", &[("a", a), ("b", b), ("c", c)])?,
            budget,
            cancel,
        )?;
        if discriminant.is_zero() {
            return Ok(None);
        }
        let shift = self.formula("$b/(2*$a)", &[("a", a), ("b", b)])?;
        let mut integral = if sign_hint(&discriminant) == Some(-1) {
            let root = util::even_root(
                &util::neg(discriminant.clone(), budget, cancel)?,
                budget,
                cancel,
            )?;
            let root = self.formula("$s/(2*$a)", &[("s", &root), ("a", a)])?;
            let bindings = [("a", a), ("t", &root), ("x", &x), ("h", &shift)];
            self.formula(
                "ln(abs(($x + $h - $t)/($x + $h + $t)))/(2*$a*$t)",
                &bindings,
            )?
        } else {
            if sign_hint(&discriminant).is_none() {
                self.add_condition(Condition::Positive(discriminant.clone()))?;
            }
            let root = if b.is_zero() {
                let product = self.formula("$a*$c", &[("a", a), ("c", c)])?;
                let root = util::even_root(&util::tidy(&product, budget, cancel)?, budget, cancel)?;
                self.formula("$s/$a", &[("s", &root), ("a", a)])?
            } else {
                let root = util::even_root(&discriminant, budget, cancel)?;
                self.formula("$s/(2*$a)", &[("s", &root), ("a", a)])?
            };
            let root = util::tidy(&root, budget, cancel)?;
            let bindings = [("a", a), ("t", &root), ("x", &x), ("h", &shift)];
            self.formula("atan(($x + $h)/$t)/($a*$t)", &bindings)?
        };
        for n in 2..=power {
            let n = self.int(n)?;
            let bindings = [
                ("a", a),
                ("b", b),
                ("d", &discriminant),
                ("q", &base),
                ("n", &n),
                ("x", &x),
                ("i", &integral),
            ];
            integral = self.formula(
                "(2*$a*$x + $b)/(($n - 1)*$d*$q^($n - 1)) \
                 + (2*$n - 3)*2*$a/(($n - 1)*$d)*$i",
                &bindings,
            )?;
        }
        let logarithmic = if power == 1 {
            self.formula("ln(abs($q))", &[("q", &base)])?
        } else {
            let n = self.int(power)?;
            self.formula("-1/(($n - 1)*$q^($n - 1))", &[("q", &base), ("n", &n)])?
        };
        let bindings = [
            ("p", &p),
            ("r", &r),
            ("a", a),
            ("h", &shift),
            ("l", &logarithmic),
            ("i", &integral),
        ];
        Ok(Some(
            self.formula("$p/(2*$a)*$l + ($r - $p*$h)*$i", &bindings)?,
        ))
    }

    /// Substitutes `u = sqrt(a*x + b)` when that is the only radical.
    pub(super) fn try_linear_radical(
        &mut self,
        expr: &SymbolicExpr,
        variable: &Symbol,
        depth: usize,
    ) -> Result<Option<SymbolicExpr>, SymbolicError> {
        let mut radicand = None;
        if !shared_radicand(expr, variable, &mut radicand) {
            return Ok(None);
        }
        let Some(radicand) = radicand else {
            return Ok(None);
        };
        let (budget, cancel) = (self.budget, self.cancel);
        let Some(mut linear) = util::polynomial_coeffs(&radicand, variable, 1, budget, cancel)?
        else {
            return Ok(None);
        };
        let Some(b) = linear.remove(&1).filter(|slope| !slope.is_zero()) else {
            return Ok(None);
        };
        let c = linear.remove(&0).unwrap_or_else(util::zero);
        if let Some((_, power)) = half_power(expr) {
            let next = util::rational(i128::from(power) + 2, 2, budget)?;
            return Ok(Some(self.formula(
                "$q^$m/($m*$b)",
                &[("q", &radicand), ("m", &next), ("b", &b)],
            )?));
        }
        let root = Symbol::new(format!("__mc_r{depth}"));
        let u = SymbolicExpr::Symbol(root.clone());
        let bindings = [("u", &u), ("b", &b), ("c", &c)];
        let position = self.formula("($u^2 - $c)/$b", &bindings)?;
        let replaced = replace_half_powers(expr, variable, &u)?;
        let replaced = util::substitute_var(&replaced, variable, &position, budget, cancel)?;
        let integrand = self.formula("$f*2*$u/$b", &[("f", &replaced), ("u", &u), ("b", &b)])?;
        let integrand = util::tidy(&integrand, budget, cancel)?;
        let integral = match self.integrate(&integrand, &root, depth + 1) {
            Ok(integral) => integral,
            Err(SymbolicError::Unsupported { .. } | SymbolicError::Overflow { .. }) => {
                return Ok(None);
            }
            Err(error) => return Err(error),
        };
        let back = self.formula("sqrt($q)", &[("q", &radicand)])?;
        let integral = util::substitute_var(&integral, &root, &back, budget, cancel)?;
        Ok(Some(util::tidy(&integral, budget, cancel)?))
    }

    /// `(p*x + r) * (a*x^2 + b*x + c)^(n/2)` for `n` in `{-3, -1, 1}`.
    pub(super) fn try_quadratic_radical(
        &mut self,
        expr: &SymbolicExpr,
        variable: &Symbol,
    ) -> Result<Option<SymbolicExpr>, SymbolicError> {
        let Some(((base, power), (p, r))) =
            self.split_linear_numerator(expr, variable, half_power)?
        else {
            return Ok(None);
        };
        let Some(Quadratic { a, b, c }) = self.quadratic(&base, variable)? else {
            return Ok(None);
        };
        let (budget, cancel) = (self.budget, self.cancel);
        let x = SymbolicExpr::Symbol(variable.clone());
        let discriminant = util::tidy(
            &self.formula("4*$a*$c - $b^2", &[("a", &a), ("b", &b), ("c", &c)])?,
            budget,
            cancel,
        )?;
        let Some(sign) = sign_hint(&a) else {
            return Ok(None);
        };
        if discriminant.is_zero() || !matches!(power, -3 | -1 | 1) {
            return Ok(None);
        }
        let base_bindings = [("a", &a), ("b", &b), ("c", &c), ("q", &base), ("x", &x)];
        let mut inverse_root = if sign > 0 {
            if b.is_zero() && sign_hint(&c) == Some(1) {
                self.formula("asinh($x*sqrt($a/$c))/sqrt($a)", &base_bindings)?
            } else {
                self.formula(
                    "ln(abs(2*sqrt($a)*sqrt($q) + 2*$a*$x + $b))/sqrt($a)",
                    &base_bindings,
                )?
            }
        } else {
            let negated = util::neg(discriminant.clone(), budget, cancel)?;
            if sign_hint(&negated) == Some(-1) {
                // The radicand is negative everywhere.
                return Ok(None);
            }
            let root = util::even_root(&negated, budget, cancel)?;
            if sign_hint(&root).is_none() {
                self.add_condition(Condition::Positive(root.clone()))?;
            }
            let argument = util::tidy(
                &self.formula(
                    "-(2*$a*$x + $b)/$t",
                    &[("a", &a), ("b", &b), ("x", &x), ("t", &root)],
                )?,
                budget,
                cancel,
            )?;
            self.formula("asin($u)/sqrt(-$a)", &[("u", &argument), ("a", &a)])?
        };
        if power == -3 {
            inverse_root = self.formula(
                "2*(2*$a*$x + $b)/($d*sqrt($q))",
                &[
                    ("a", &a),
                    ("b", &b),
                    ("x", &x),
                    ("d", &discriminant),
                    ("q", &base),
                ],
            )?;
        }
        let integral = if power == 1 {
            self.formula(
                "(2*$a*$x + $b)/(4*$a)*sqrt($q) + $d/(8*$a)*$i",
                &[
                    ("a", &a),
                    ("b", &b),
                    ("x", &x),
                    ("q", &base),
                    ("d", &discriminant),
                    ("i", &inverse_root),
                ],
            )?
        } else {
            inverse_root
        };
        // d(q^(n/2 + 1)) = (n/2 + 1) (2 a x + b) q^(n/2) dx
        let next = util::rational(i128::from(power) + 2, 2, budget)?;
        let bindings = [
            ("p", &p),
            ("r", &r),
            ("a", &a),
            ("b", &b),
            ("q", &base),
            ("m", &next),
            ("i", &integral),
        ];
        Ok(Some(self.formula(
            "$p/(2*$a*$m)*$q^$m + ($r - $p*$b/(2*$a))*$i",
            &bindings,
        )?))
    }

    /// Partial fractions over distinct linear factors with symbolic roots.
    pub(super) fn try_linear_factors(
        &mut self,
        expr: &SymbolicExpr,
        variable: &Symbol,
    ) -> Result<Option<SymbolicExpr>, SymbolicError> {
        let SymbolicExpr::Mul(factors) = expr else {
            return Ok(None);
        };
        let (budget, cancel) = (self.budget, self.cancel);
        let mut linear = Vec::new();
        let mut numerator = Vec::new();
        for factor in factors {
            if let SymbolicExpr::Pow { base, exponent } = factor
                && matches!(exponent.as_ref(), SymbolicExpr::Exact(value) if value.as_integer() == Some(-1))
                && factor.contains_symbol(variable)
            {
                let Some((slope, offset)) = util::split_linear(base, variable, budget, cancel)?
                else {
                    return Ok(None);
                };
                linear.push(((**base).clone(), slope, offset));
            } else {
                numerator.push(factor.clone());
            }
        }
        if linear.len() < 2 || linear.len() > 6 {
            return Ok(None);
        }
        let numerator = util::mul(numerator, budget, cancel)?;
        let degree = linear.len() as u32 - 1;
        if util::polynomial_coeffs(&numerator, variable, degree, budget, cancel)?.is_none() {
            return Ok(None);
        }
        let mut terms = Vec::new();
        for (index, (base, slope, offset)) in linear.iter().enumerate() {
            let root = self.formula("-$t/$s", &[("t", offset), ("s", slope)])?;
            let mut denominator = vec![slope.clone()];
            for (other, (factor, _, _)) in linear.iter().enumerate() {
                if other != index {
                    let value = util::tidy(
                        &util::substitute_var(factor, variable, &root, budget, cancel)?,
                        budget,
                        cancel,
                    )?;
                    if value.is_zero() {
                        return Ok(None);
                    }
                    if !value.is_known_nonzero() {
                        self.add_condition(Condition::NonZero(value.clone()))?;
                    }
                    denominator.push(value);
                }
            }
            let residue = util::div(
                util::substitute_var(&numerator, variable, &root, budget, cancel)?,
                util::mul(denominator, budget, cancel)?,
                budget,
                cancel,
            )?;
            terms.push(self.formula("$c*ln(abs($q))", &[("c", &residue), ("q", base)])?);
        }
        Ok(Some(util::add(terms, budget, cancel)?))
    }

    /// `f(u)^power` integrated over `u`, by reduction formulas.
    pub(super) fn function_power(
        &mut self,
        builtin: BuiltinFunction,
        power: i32,
        u: &SymbolicExpr,
    ) -> Result<Option<SymbolicExpr>, SymbolicError> {
        use BuiltinFunction as F;
        if power < 0 {
            let reciprocal = match (builtin, power) {
                (F::Cosh, -2) => return Ok(Some(self.formula("tanh($u)", &[("u", u)])?)),
                (F::Sinh, -2) => {
                    return Ok(Some(self.formula("-cosh($u)/sinh($u)", &[("u", u)])?));
                }
                (F::Sin, _) => F::Csc,
                (F::Cos, _) => F::Sec,
                (F::Tan, _) => F::Cot,
                (F::Cot, _) => F::Tan,
                (F::Sec, _) => F::Cos,
                (F::Csc, _) => F::Sin,
                _ => return Ok(None),
            };
            return self.function_power(reciprocal, -power, u);
        }
        if power > MAX_POWER {
            return Ok(None);
        }
        if power == 0 {
            return Ok(Some(u.clone()));
        }
        if power == 1 {
            let t = Symbol::new("__mc_power_t");
            let call = util::builtin(
                builtin,
                vec![SymbolicExpr::Symbol(t.clone())],
                self.budget,
                self.cancel,
            )?;
            let Some(integral) = self.try_table(&call, &t)? else {
                return Ok(None);
            };
            return Ok(Some(util::substitute_var(
                &integral,
                &t,
                u,
                self.budget,
                self.cancel,
            )?));
        }
        match (builtin, power) {
            (F::Sec, 2) => return Ok(Some(self.formula("tan($u)", &[("u", u)])?)),
            (F::Csc, 2) => return Ok(Some(self.formula("-cot($u)", &[("u", u)])?)),
            _ => {}
        }
        let (source, step) = match builtin {
            F::Sin => ("-sin($u)^($n-1)*cos($u)/$n + ($n-1)/$n*$i", 2),
            F::Cos => ("cos($u)^($n-1)*sin($u)/$n + ($n-1)/$n*$i", 2),
            F::Sinh => ("sinh($u)^($n-1)*cosh($u)/$n - ($n-1)/$n*$i", 2),
            F::Cosh => ("cosh($u)^($n-1)*sinh($u)/$n + ($n-1)/$n*$i", 2),
            F::Tan => ("tan($u)^($n-1)/($n-1) - $i", 2),
            F::Cot => ("-cot($u)^($n-1)/($n-1) - $i", 2),
            F::Tanh => ("-tanh($u)^($n-1)/($n-1) + $i", 2),
            F::Sec => ("sec($u)^($n-2)*tan($u)/($n-1) + ($n-2)/($n-1)*$i", 2),
            F::Csc => ("-csc($u)^($n-2)*cot($u)/($n-1) + ($n-2)/($n-1)*$i", 2),
            F::Ln => ("$u*ln($u)^$n - $n*$i", 1),
            _ => return Ok(None),
        };
        let Some(previous) = self.function_power(builtin, power - step, u)? else {
            return Ok(None);
        };
        let n = self.int(power)?;
        Ok(Some(self.formula(
            source,
            &[("u", u), ("n", &n), ("i", &previous)],
        )?))
    }

    /// Rewrite products of sines and cosines of linear arguments as a sum of
    /// single ones.
    pub(super) fn trig_product_to_sum(
        &self,
        expr: &SymbolicExpr,
        variable: &Symbol,
    ) -> Result<Option<SymbolicExpr>, SymbolicError> {
        let factors = match expr {
            SymbolicExpr::Mul(factors) => factors.as_slice(),
            single => std::slice::from_ref(single),
        };
        let (budget, cancel) = (self.budget, self.cancel);
        let mut rest = Vec::new();
        let mut waves: Vec<(bool, SymbolicExpr)> = Vec::new();
        for factor in factors {
            let (base, power) = match factor {
                SymbolicExpr::Pow { base, exponent } => match exponent.as_ref() {
                    SymbolicExpr::Exact(value) => match value.as_integer() {
                        Some(power @ 1..=8) => (base.as_ref(), power as usize),
                        _ => (factor, 1),
                    },
                    _ => (factor, 1),
                },
                _ => (factor, 1),
            };
            match base {
                SymbolicExpr::Call {
                    function:
                        SymbolicFunction::Builtin(kind @ (BuiltinFunction::Sin | BuiltinFunction::Cos)),
                    args,
                } if args.len() == 1
                    && args[0].contains_symbol(variable)
                    && util::split_linear(&args[0], variable, budget, cancel)?.is_some() =>
                {
                    let wave = (*kind == BuiltinFunction::Sin, args[0].clone());
                    waves.extend(std::iter::repeat_n(wave, power));
                }
                _ => rest.push(factor.clone()),
            }
        }
        if waves.len() < 2 || waves.len() > MAX_POWER as usize {
            return Ok(None);
        }
        // Terms `coefficient * sin/cos(argument)`; a constant is cos(0).
        let mut sum = vec![(util::one(), false, util::zero())];
        let half = util::rational(1, 2, budget)?;
        for (sine, argument) in waves {
            let mut next = Vec::with_capacity(sum.len() * 2);
            for (coefficient, left_sine, left) in sum {
                let plus = util::add(vec![left.clone(), argument.clone()], budget, cancel)?;
                let minus = util::sub(left, argument.clone(), budget, cancel)?;
                let halved = util::mul(vec![coefficient, half.clone()], budget, cancel)?;
                let negated = util::neg(halved.clone(), budget, cancel)?;
                // sin a sin b = (cos(a-b) - cos(a+b))/2 and so on.
                let (first, second, result_sine) = match (left_sine, sine) {
                    (true, true) => (halved, negated, false),
                    (false, false) => (halved.clone(), halved, false),
                    (true, false) => (halved.clone(), halved, true),
                    (false, true) => (negated, halved, true),
                };
                next.push((first, result_sine, minus));
                next.push((second, result_sine, plus));
            }
            sum = next;
        }
        let rest = util::mul(rest, budget, cancel)?;
        let terms = sum
            .into_iter()
            .map(|(coefficient, sine, argument)| {
                let kind = if sine {
                    BuiltinFunction::Sin
                } else {
                    BuiltinFunction::Cos
                };
                let wave = util::builtin(kind, vec![argument], budget, cancel)?;
                util::mul(vec![coefficient, wave, rest.clone()], budget, cancel)
            })
            .collect::<Result<Vec<_>, _>>()?;
        let sum = util::add(terms, budget, cancel)?;
        Ok(Some(util::tidy(&sum, budget, cancel)?))
    }
}

/// `q^(n/2)` for odd `n`, as `(q, n)`.
fn half_power(expr: &SymbolicExpr) -> Option<(SymbolicExpr, i32)> {
    fn radicand(expr: &SymbolicExpr) -> Option<&SymbolicExpr> {
        match expr {
            SymbolicExpr::Call {
                function: SymbolicFunction::Builtin(BuiltinFunction::Sqrt),
                args,
            } => args.first(),
            _ => None,
        }
    }
    if let Some(inner) = radicand(expr) {
        return Some((inner.clone(), 1));
    }
    let SymbolicExpr::Pow { base, exponent } = expr else {
        return None;
    };
    let SymbolicExpr::Exact(value) = exponent.as_ref() else {
        return None;
    };
    let odd = |power: i128| i32::try_from(power).ok().filter(|power| power % 2 != 0);
    if let Some(inner) = radicand(base) {
        return Some((inner.clone(), odd(value.as_integer()?)?));
    }
    (value.denominator_i128() == 2)
        .then(|| odd(value.numerator_i128()))
        .flatten()
        .map(|power| ((**base).clone(), power))
}

/// Finds the one radicand containing `variable`; `false` if there are several.
fn shared_radicand(
    expr: &SymbolicExpr,
    variable: &Symbol,
    found: &mut Option<SymbolicExpr>,
) -> bool {
    if let Some((base, _)) = half_power(expr)
        && base.contains_symbol(variable)
    {
        return *found.get_or_insert_with(|| base.clone()) == base;
    }
    match expr {
        SymbolicExpr::Add(items)
        | SymbolicExpr::Mul(items)
        | SymbolicExpr::Call { args: items, .. } => items
            .iter()
            .all(|item| shared_radicand(item, variable, found)),
        SymbolicExpr::Pow { base, exponent } => {
            shared_radicand(base, variable, found) && shared_radicand(exponent, variable, found)
        }
        _ => true,
    }
}

/// Replaces every `q^(n/2)` containing `variable` with `root^n`.
fn replace_half_powers(
    expr: &SymbolicExpr,
    variable: &Symbol,
    root: &SymbolicExpr,
) -> Result<SymbolicExpr, SymbolicError> {
    if let Some((base, power)) = half_power(expr)
        && base.contains_symbol(variable)
    {
        return Ok(SymbolicExpr::Pow {
            base: Box::new(root.clone()),
            exponent: Box::new(SymbolicExpr::Exact(ExactRational::new(
                i128::from(power),
                1,
            )?)),
        });
    }
    let all = |items: &[SymbolicExpr]| {
        items
            .iter()
            .map(|item| replace_half_powers(item, variable, root))
            .collect::<Result<Vec<_>, _>>()
    };
    Ok(match expr {
        SymbolicExpr::Add(items) => SymbolicExpr::Add(all(items)?),
        SymbolicExpr::Mul(items) => SymbolicExpr::Mul(all(items)?),
        SymbolicExpr::Call { function, args } => SymbolicExpr::Call {
            function: function.clone(),
            args: all(args)?,
        },
        SymbolicExpr::Pow { base, exponent } => SymbolicExpr::Pow {
            base: Box::new(replace_half_powers(base, variable, root)?),
            exponent: Box::new(replace_half_powers(exponent, variable, root)?),
        },
        other => other.clone(),
    })
}

/// Exact dense coefficients as an expression in `variable`.
pub(super) fn dense_to_expr(
    dense: &[ExactRational],
    variable: &Symbol,
    ctx: &IntCtx<'_>,
) -> Result<SymbolicExpr, SymbolicError> {
    let x = SymbolicExpr::Symbol(variable.clone());
    let terms = dense
        .iter()
        .enumerate()
        .map(|(power, value)| {
            let power = util::integer(power as i128, ctx.budget)?;
            ctx.formula(
                "$c*$x^$n",
                &[
                    ("c", &SymbolicExpr::Exact(*value)),
                    ("x", &x),
                    ("n", &power),
                ],
            )
        })
        .collect::<Result<Vec<_>, _>>()?;
    util::add(terms, ctx.budget, ctx.cancel)
}
