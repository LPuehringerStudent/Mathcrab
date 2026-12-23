//! Rational functions whose denominators have irreducible factors of degree
//! three and more, integrated through the roots of the denominator, and
//! rational functions of sines and cosines.

use super::patterns::dense_to_expr;
use super::{IntCtx, differentiate_expression};
use crate::error::{SymbolicError, checkpoint};
use crate::exact::ExactRational;
use crate::expr::{BuiltinFunction, Symbol, SymbolicExpr, SymbolicFunction};
use crate::poly::{RationalFunction, uni_div_rem, uni_trim};
use crate::roots::{self, QuarticSplit};
use crate::sampling;
use crate::util;

type Dense = Vec<ExactRational>;

impl IntCtx<'_> {
    fn tidy_formula(
        &self,
        source: &str,
        bindings: &[(&str, &SymbolicExpr)],
    ) -> Result<SymbolicExpr, SymbolicError> {
        util::tidy_or_keep(self.formula(source, bindings)?, self.budget, self.cancel)
    }

    fn combine(
        &self,
        a: &[ExactRational],
        b: &[ExactRational],
        factor: ExactRational,
    ) -> Result<Dense, SymbolicError> {
        let mut result = a.to_vec();
        result.resize(a.len().max(b.len()), ExactRational::zero());
        for (slot, value) in result.iter_mut().zip(b) {
            *slot = slot.add(value.mul(factor, self.budget)?, self.budget)?;
        }
        uni_trim(&mut result);
        Ok(result)
    }

    fn product(&self, a: &[ExactRational], b: &[ExactRational]) -> Result<Dense, SymbolicError> {
        let mut result = vec![ExactRational::zero(); (a.len() + b.len()).saturating_sub(1)];
        for (i, left) in a.iter().enumerate() {
            for (j, right) in b.iter().enumerate() {
                result[i + j] = result[i + j].add(left.mul(*right, self.budget)?, self.budget)?;
            }
        }
        uni_trim(&mut result);
        Ok(result)
    }

    fn derivative(&self, a: &[ExactRational]) -> Result<Dense, SymbolicError> {
        (1..)
            .zip(a.iter().skip(1))
            .map(|(power, value)| {
                value.mul(
                    ExactRational::integer_with_budget(power, self.budget)?,
                    self.budget,
                )
            })
            .collect()
    }

    /// `numerator / factor^multiplicity` for an irreducible monic `factor`.
    pub(super) fn integrate_irreducible_power(
        &mut self,
        numerator: &[ExactRational],
        factor: &[ExactRational],
        multiplicity: u32,
        variable: &Symbol,
    ) -> Result<SymbolicExpr, SymbolicError> {
        let (budget, cancel) = (self.budget, self.cancel);
        let slope = self.derivative(factor)?;
        // Bezout coefficients s*factor + t*slope = 1.
        let (mut old, mut new) = (factor.to_vec(), slope.clone());
        let (mut old_t, mut new_t): (Dense, Dense) = (Vec::new(), vec![ExactRational::one()]);
        while !new.is_empty() {
            checkpoint(cancel)?;
            let (quotient, mut remainder) = uni_div_rem(&old, &new, budget, cancel)?;
            uni_trim(&mut remainder);
            let minus = ExactRational::new(-1, 1)?;
            let next_t = self.combine(&old_t, &self.product(&quotient, &new_t)?, minus)?;
            (old, new) = (new, remainder);
            (old_t, new_t) = (new_t, next_t);
        }
        let unit = old[0].recip(budget)?;
        let inverse = self.combine(&[], &old_t, unit)?;
        // Hermite reduction lowers the power of the denominator one by one.
        let mut parts = Vec::new();
        let mut numerator = numerator.to_vec();
        for power in (2..=multiplicity).rev() {
            let (_, mut t) =
                uni_div_rem(&self.product(&numerator, &inverse)?, factor, budget, cancel)?;
            uni_trim(&mut t);
            let minus = ExactRational::new(-1, 1)?;
            let rest = self.combine(&numerator, &self.product(&t, &slope)?, minus)?;
            let (s, _) = uni_div_rem(&rest, factor, budget, cancel)?;
            let share = ExactRational::new(1, i128::from(power) - 1)?;
            let top = dense_to_expr(&t, variable, self)?;
            let base = dense_to_expr(factor, variable, self)?;
            let exponent = util::integer(i128::from(power) - 1, budget)?;
            parts.push(self.formula(
                "-$t/($n*$q^$n)",
                &[("t", &top), ("q", &base), ("n", &exponent)],
            )?);
            numerator = self.combine(&s, &self.derivative(&t)?, share)?;
        }
        if !numerator.is_empty() {
            parts.push(self.integrate_simple_poles(&numerator, factor, variable)?);
        }
        util::add(parts, budget, cancel)
    }

    /// `numerator / factor` with only simple poles.
    fn integrate_simple_poles(
        &mut self,
        numerator: &[ExactRational],
        factor: &[ExactRational],
        variable: &Symbol,
    ) -> Result<SymbolicExpr, SymbolicError> {
        let x = SymbolicExpr::Symbol(variable.clone());
        let degree = factor.len() - 1;
        let slope = self.derivative(factor)?;
        // The part of N that is a multiple of D' needs no roots. Exact roots
        // recombine by themselves, decimal ones would leave rounding noise.
        if numerator.len() == slope.len() {
            let ratio = numerator[degree - 1].div(slope[degree - 1], self.budget)?;
            let rest = self.combine(numerator, &slope, ratio.neg(self.budget)?)?;
            if !ratio.is_zero() && (rest.is_empty() || degree > 4) {
                let base = dense_to_expr(factor, variable, self)?;
                let ratio = SymbolicExpr::Exact(ratio);
                let log = self.formula("$c*ln(abs($q))", &[("c", &ratio), ("q", &base)])?;
                if rest.is_empty() {
                    return Ok(log);
                }
                let rest = self.integrate_by_residues(&rest, factor, &x)?;
                return util::add(vec![log, rest], self.budget, self.cancel);
            }
        }
        if degree == 4 {
            let lower = [0, 1, 2, 3].map(|power| SymbolicExpr::Exact(factor[power]));
            let split = roots::split_quartic(
                &lower,
                |cubic| {
                    let dense = cubic
                        .iter()
                        .map(|value| match value {
                            SymbolicExpr::Exact(value) => Ok(*value),
                            _ => Err(super::not_found()),
                        })
                        .collect::<Result<Dense, _>>()?;
                    let roots = crate::solve::polynomial_roots(&dense, self.budget, self.cancel)?;
                    Ok(roots.into_iter().map(|(root, _)| root).collect())
                },
                self.budget,
                self.cancel,
            )?;
            return self.integrate_quartic(numerator, &split, &x);
        }
        if degree == 3 {
            return self.integrate_cubic(numerator, factor, &x);
        }
        self.integrate_by_residues(numerator, factor, &x)
    }

    /// `(m*y + k) / (y^2 + b*y + c)` with constant real coefficients.
    fn integrate_real_quadratic(
        &self,
        (m, k): (&SymbolicExpr, &SymbolicExpr),
        (b, c): (&SymbolicExpr, &SymbolicExpr),
        discriminant: &SymbolicExpr,
        y: &SymbolicExpr,
    ) -> Result<SymbolicExpr, SymbolicError> {
        let sign = sampling::constant_real(discriminant).ok_or_else(super::not_found)?;
        let rest = self.tidy_formula("$k - $m*$b/2", &[("k", k), ("m", m), ("b", b)])?;
        let bindings = [("m", m), ("y", y), ("b", b), ("c", c)];
        if sign < 0.0 {
            let root = self.tidy_formula("sqrt(-($d))", &[("d", discriminant)])?;
            let scale = self.tidy_formula("2*$r/$s", &[("r", &rest), ("s", &root)])?;
            let inner = self.tidy_formula("2/$s", &[("s", &root)])?;
            let offset = self.tidy_formula("$b/$s", &[("b", b), ("s", &root)])?;
            let log = self.formula("$m/2*ln($y^2 + $b*$y + $c)", &bindings)?;
            let angle = self.formula(
                "$k*atan($i*$y + $o)",
                &[("k", &scale), ("i", &inner), ("y", y), ("o", &offset)],
            )?;
            return util::add(vec![log, angle], self.budget, self.cancel);
        }
        let root = self.tidy_formula("sqrt($d)", &[("d", discriminant)])?;
        let log = self.formula("$m/2*ln(abs($y^2 + $b*$y + $c))", &bindings)?;
        let scale = self.tidy_formula("$r/$s", &[("r", &rest), ("s", &root)])?;
        let ratio = self.formula(
            "$k*ln(abs((2*$y + $b - $s)/(2*$y + $b + $s)))",
            &[("k", &scale), ("y", y), ("b", b), ("s", &root)],
        )?;
        util::add(vec![log, ratio], self.budget, self.cancel)
    }

    fn integrate_quartic(
        &self,
        numerator: &[ExactRational],
        split: &QuarticSplit,
        x: &SymbolicExpr,
    ) -> Result<SymbolicExpr, SymbolicError> {
        let (budget, cancel) = (self.budget, self.cancel);
        let y = self.formula("$x + $s", &[("x", x), ("s", &split.shift)])?;
        // Numerator in y = x + shift.
        let shifted = Symbol::new("__mc_shifted");
        let position = self.formula(
            "$y - $s",
            &[
                ("y", &SymbolicExpr::Symbol(shifted.clone())),
                ("s", &split.shift),
            ],
        )?;
        let top = dense_to_expr(numerator, &shifted, self)?;
        let top = util::substitute_var(&top, &shifted, &position, budget, cancel)?;
        let mut coefficients = util::polynomial_coeffs(&top, &shifted, 3, budget, cancel)?
            .ok_or_else(super::not_found)?;
        let mut take = |power| coefficients.remove(&power).unwrap_or_else(util::zero);
        let (n0, n1, n2, n3) = (take(0), take(1), take(2), take(3));
        let mut known = vec![
            ("k", &n0),
            ("l", &n1),
            ("m", &n2),
            ("n", &n3),
            ("u", &split.u),
            ("v", &split.v),
            ("w", &split.w),
        ];
        // (a*y + b)/(y^2 + u*y + v) + (c*y + d)/(y^2 - u*y + w)
        let (a, b, c, d);
        if split.u.is_zero() {
            a = self.tidy_formula("($l - $v*$n)/($w - $v)", &known)?;
            b = self.tidy_formula("($k - $v*$m)/($w - $v)", &known)?;
            known.extend([("a", &a), ("b", &b)]);
            c = self.tidy_formula("$n - $a", &known)?;
            d = self.tidy_formula("$m - $b", &known)?;
        } else {
            let g = self.tidy_formula("$w - $v", &known)?;
            let h = self.tidy_formula("($w + $v)/2", &known)?;
            known.extend([("g", &g), ("h", &h)]);
            let bottom = self.tidy_formula("4*$h*$u^2 + $g^2", &known)?;
            known.push(("z", &bottom));
            a = self.tidy_formula(
                "(2*$u*($k - $h*$m + $h*$u*$n) + $g*($l - $v*$n))/$z",
                &known,
            )?;
            known.push(("a", &a));
            // b + d and d - b
            let sum = self.tidy_formula("$m + $u*(2*$a - $n)", &known)?;
            let gap = self.tidy_formula("($l - $v*$n - $g*$a)/$u", &known)?;
            known.extend([("s", &sum), ("t", &gap)]);
            b = self.tidy_formula("($s - $t)/2", &known)?;
            c = self.tidy_formula("$n - $a", &known)?;
            d = self.tidy_formula("($s + $t)/2", &known)?;
        }
        let minus_u = util::neg(split.u.clone(), budget, cancel)?;
        let first =
            self.integrate_real_quadratic((&a, &b), (&split.u, &split.v), &split.first, &y)?;
        let second =
            self.integrate_real_quadratic((&c, &d), (&minus_u, &split.w), &split.second, &y)?;
        util::add(vec![first, second], budget, cancel)
    }

    fn integrate_cubic(
        &self,
        numerator: &[ExactRational],
        factor: &[ExactRational],
        x: &SymbolicExpr,
    ) -> Result<SymbolicExpr, SymbolicError> {
        let real: Vec<SymbolicExpr> =
            crate::solve::polynomial_roots(factor, self.budget, self.cancel)?
                .into_iter()
                .map(|(root, _)| root)
                .filter(|root| sampling::constant_real(root).is_some())
                .collect();
        let term = |values: &[ExactRational], power: usize| {
            SymbolicExpr::Exact(values.get(power).copied().unwrap_or(ExactRational::zero()))
        };
        let coefficients = [
            term(numerator, 0),
            term(numerator, 1),
            term(numerator, 2),
            term(factor, 1),
            term(factor, 2),
        ];
        let [k, l, m, b, a] = &coefficients;
        let residue = |root: &SymbolicExpr| {
            self.tidy_formula(
                "($m*$r^2 + $l*$r + $k)/(3*$r^2 + 2*$a*$r + $b)",
                &[
                    ("m", m),
                    ("l", l),
                    ("k", k),
                    ("a", a),
                    ("b", b),
                    ("r", root),
                ],
            )
        };
        let mut parts = Vec::new();
        for root in &real {
            let residue = residue(root)?;
            parts.push(self.formula(
                "$c*ln(abs($x - $r))",
                &[("c", &residue), ("x", x), ("r", root)],
            )?);
        }
        if let [root] = real.as_slice() {
            // x^3 + a*x^2 + b*x + c = (x - r)*(x^2 + (a + r)*x + (b + r*(a + r)))
            let given = [("a", a), ("b", b), ("r", root)];
            let linear = self.tidy_formula("$a + $r", &given)?;
            let constant = self.tidy_formula("$b + $r*($a + $r)", &given)?;
            let residue = residue(root)?;
            let slope = self.tidy_formula("$m - $c", &[("m", m), ("c", &residue)])?;
            let offset = self.tidy_formula(
                "$l - $c*$p + $s*$r",
                &[
                    ("l", l),
                    ("c", &residue),
                    ("p", &linear),
                    ("s", &slope),
                    ("r", root),
                ],
            )?;
            let discriminant =
                self.tidy_formula("$p^2 - 4*$q", &[("p", &linear), ("q", &constant)])?;
            parts.push(self.integrate_real_quadratic(
                (&slope, &offset),
                (&linear, &constant),
                &discriminant,
                x,
            )?);
        }
        util::add(parts, self.budget, self.cancel)
    }

    /// Sum of `residue * ln(x - root)`, with decimal roots.
    fn integrate_by_residues(
        &self,
        numerator: &[ExactRational],
        factor: &[ExactRational],
        x: &SymbolicExpr,
    ) -> Result<SymbolicExpr, SymbolicError> {
        let derivative = self.derivative(factor)?;
        let mut parts = Vec::new();
        let found = roots::numeric_roots(factor).ok_or_else(super::not_found)?;
        for root in found.into_iter().filter(|root| root.im >= 0.0) {
            let top = roots::evaluate_dense(numerator, root).ok_or_else(super::not_found)?;
            let slope = roots::evaluate_dense(&derivative, root).ok_or_else(super::not_found)?;
            let residue = top.div(slope);
            let [re, im, a, b] = [root.re, root.im, residue.re, residue.im];
            let (re, im) = (roots::approximate(re)?, roots::approximate(im)?);
            let (a, b) = (roots::approximate(a)?, roots::approximate(b)?);
            let bindings = [("x", x), ("r", &re), ("s", &im), ("a", &a), ("b", &b)];
            parts.push(if root.im == 0.0 {
                self.formula("$a*ln(abs($x - $r))", &bindings)?
            } else {
                self.formula(
                    "$a*ln(($x - $r)^2 + $s^2) - 2*$b*atan(($x - $r)/$s)",
                    &bindings,
                )?
            });
        }
        util::add(parts, self.budget, self.cancel)
    }

    /// Rational functions of sines and cosines of one linear argument, through
    /// `t = tan(argument/2)`.
    pub(super) fn try_half_angle(
        &mut self,
        expr: &SymbolicExpr,
        variable: &Symbol,
        depth: usize,
    ) -> Result<Option<SymbolicExpr>, SymbolicError> {
        fn find<'e>(expr: &'e SymbolicExpr, variable: &Symbol) -> Option<&'e SymbolicExpr> {
            match expr {
                SymbolicExpr::Call {
                    function: SymbolicFunction::Builtin(builtin),
                    args,
                } if half_angle_form(*builtin).is_some()
                    && args.first()?.contains_symbol(variable) =>
                {
                    Some(&args[0])
                }
                SymbolicExpr::Add(children) | SymbolicExpr::Mul(children) => {
                    children.iter().find_map(|child| find(child, variable))
                }
                SymbolicExpr::Pow { base, .. } => find(base, variable),
                _ => None,
            }
        }
        let (budget, cancel) = (self.budget, self.cancel);
        let Some(argument) = find(expr, variable) else {
            return Ok(None);
        };
        let Some((slope, _)) = util::split_linear(argument, variable, budget, cancel)? else {
            return Ok(None);
        };
        if slope.is_zero() {
            return Ok(None);
        }
        let half = Symbol::new("__mc_half_angle");
        let t = SymbolicExpr::Symbol(half.clone());
        let mut rational = expr.clone();
        for builtin in [
            BuiltinFunction::Sin,
            BuiltinFunction::Cos,
            BuiltinFunction::Tan,
            BuiltinFunction::Cot,
            BuiltinFunction::Sec,
            BuiltinFunction::Csc,
        ] {
            let Some(source) = half_angle_form(builtin) else {
                continue;
            };
            let call = util::builtin(builtin, vec![argument.clone()], budget, cancel)?;
            let value = self.formula(source, &[("t", &t)])?;
            rational = util::replace_subexpr(&rational, &call, &value, budget, cancel)?;
        }
        if rational.contains_symbol(variable) {
            return Ok(None);
        }
        let integrand = self.formula(
            "$f*2/($a*(1 + $t^2))",
            &[("f", &rational), ("a", &slope), ("t", &t)],
        )?;
        let Some(reduced) = RationalFunction::from_expr(&integrand, budget, cancel)? else {
            return Ok(None);
        };
        let integrand = reduced.to_expr(budget, cancel)?;
        let integral = match self.integrate(&integrand, &half, depth + 1) {
            Ok(integral) => integral,
            Err(SymbolicError::Unsupported { .. }) => return Ok(None),
            Err(error) => return Err(error),
        };
        let tangent = self.formula("tan($u/2)", &[("u", argument)])?;
        util::substitute_var(&integral, &half, &tangent, budget, cancel).map(Some)
    }

    /// Products with a step or a delta: `g*Φ(u)` and `g*Δ(n, u)`.
    pub(super) fn try_step_or_delta(
        &mut self,
        expr: &SymbolicExpr,
        variable: &Symbol,
        depth: usize,
    ) -> Result<Option<SymbolicExpr>, SymbolicError> {
        let (budget, cancel) = (self.budget, self.cancel);
        let factors = match expr {
            SymbolicExpr::Mul(factors) => factors.as_slice(),
            single => std::slice::from_ref(single),
        };
        let found = factors.iter().enumerate().find_map(|(index, factor)| {
            let factor = match factor {
                // A power of a step is the step itself.
                SymbolicExpr::Pow { base, exponent }
                    if matches!(exponent.as_ref(), SymbolicExpr::Exact(power)
                        if power.is_integer() && power.is_positive())
                        && is_step(base) =>
                {
                    base.as_ref()
                }
                other => other,
            };
            let SymbolicExpr::Call {
                function: SymbolicFunction::Builtin(builtin),
                args,
            } = factor
            else {
                return None;
            };
            let relevant = matches!(builtin, BuiltinFunction::Heaviside | BuiltinFunction::Dirac);
            (relevant && args.last()?.contains_symbol(variable)).then_some((index, *builtin, args))
        });
        let Some((index, builtin, args)) = found else {
            return Ok(None);
        };
        let argument = &args[args.len() - 1];
        let Some((slope, offset)) = util::split_linear(argument, variable, budget, cancel)? else {
            return Ok(None);
        };
        let root = self.formula("-$b/$a", &[("a", &slope), ("b", &offset)])?;
        let mut rest = factors.to_vec();
        rest.remove(index);
        let rest = util::mul(rest, budget, cancel)?;
        let x = SymbolicExpr::Symbol(variable.clone());
        let at_root =
            |expr: &SymbolicExpr| util::substitute_var(expr, variable, &root, budget, cancel);
        if builtin == BuiltinFunction::Heaviside {
            let inner = self.integrate(&rest, variable, depth + 1)?;
            let start = at_root(&inner)?;
            return self
                .formula(
                    "($g - $s)*Φ($u)",
                    &[("g", &inner), ("s", &start), ("u", argument)],
                )
                .map(Some);
        }
        let order = match args.as_slice() {
            [SymbolicExpr::Exact(order), _] => match order.as_integer() {
                Some(order @ 1..=32) => order,
                _ => return Ok(None),
            },
            [_] => 0,
            _ => return Ok(None),
        };
        if order == 0 {
            let value = at_root(&rest)?;
            return self
                .formula(
                    "$g/abs($a)*Φ($x - $r)",
                    &[("g", &value), ("a", &slope), ("x", &x), ("r", &root)],
                )
                .map(Some);
        }
        // By parts, one derivative of the delta at a time.
        let lower = util::integer(order - 1, budget)?;
        let lower = self.formula(
            "Δ($n, $u)/$a",
            &[("n", &lower), ("u", argument), ("a", &slope)],
        )?;
        let boundary = util::mul(vec![rest.clone(), lower.clone()], budget, cancel)?;
        let derivative = differentiate_expression(&rest, variable, 1, budget, cancel)?.expr;
        let remaining = util::mul(vec![derivative, lower], budget, cancel)?;
        let remaining = if remaining.is_zero() {
            util::zero()
        } else {
            self.integrate(&remaining, variable, depth + 1)?
        };
        util::sub(boundary, remaining, budget, cancel).map(Some)
    }
}

/// Whether a factor is a negative power of a sum with sines or cosines.
pub(super) fn divides_by_trigonometric_sum(expr: &SymbolicExpr, variable: &Symbol) -> bool {
    let factors = match expr {
        SymbolicExpr::Mul(factors) => factors.as_slice(),
        single => std::slice::from_ref(single),
    };
    factors.iter().any(|factor| {
        matches!(factor, SymbolicExpr::Pow { base, exponent }
            if matches!(exponent.as_ref(), SymbolicExpr::Exact(power) if power.is_negative())
                && matches!(base.as_ref(), SymbolicExpr::Add(_))
                && !crate::util::is_free_of(base, variable))
    })
}

fn is_step(expr: &SymbolicExpr) -> bool {
    matches!(
        expr,
        SymbolicExpr::Call {
            function: SymbolicFunction::Builtin(BuiltinFunction::Heaviside),
            ..
        }
    )
}

/// Trigonometric functions in terms of the tangent `$t` of the half angle.
fn half_angle_form(builtin: BuiltinFunction) -> Option<&'static str> {
    Some(match builtin {
        BuiltinFunction::Sin => "2*$t/(1 + $t^2)",
        BuiltinFunction::Cos => "(1 - $t^2)/(1 + $t^2)",
        BuiltinFunction::Tan => "2*$t/(1 - $t^2)",
        BuiltinFunction::Cot => "(1 - $t^2)/(2*$t)",
        BuiltinFunction::Sec => "(1 + $t^2)/(1 - $t^2)",
        BuiltinFunction::Csc => "(1 + $t^2)/(2*$t)",
        _ => return None,
    })
}
