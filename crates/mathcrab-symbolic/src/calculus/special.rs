//! Antiderivatives that need a special function: `sin(x)/x`, `exp(-x^2)`,
//! `1/ln(x)` and their relatives.

use super::IntCtx;
use super::patterns::sign_hint;
use crate::error::SymbolicError;
use crate::expr::{BuiltinFunction, Symbol, SymbolicExpr, SymbolicFunction};
use crate::util;

/// Antiderivatives of a single special function of `$t`, or of `$t` times it.
const DIRECT: &[(&str, &str)] = &[
    ("J1($t)", "-J0($t)"),
    ("I1($t)", "I0($t)"),
    ("Y1($t)", "-Y0($t)"),
    ("K1($t)", "-K0($t)"),
    ("$t*J0($t)", "$t*J1($t)"),
    ("$t*I0($t)", "$t*I1($t)"),
    ("$t*Y0($t)", "$t*Y1($t)"),
    ("$t*K0($t)", "-$t*K1($t)"),
    ("DAi($t)", "Ai($t)"),
    ("DBi($t)", "Bi($t)"),
    ("$t*Ai($t)", "DAi($t)"),
    ("$t*Bi($t)", "DBi($t)"),
    ("Psi($t)", "lnΓ($t)"),
    ("LambertW($t)", "$t*(LambertW($t) - 1 + 1/LambertW($t))"),
];

impl IntCtx<'_> {
    pub(super) fn try_special_functions(
        &mut self,
        expr: &SymbolicExpr,
        variable: &Symbol,
        depth: usize,
    ) -> Result<Option<SymbolicExpr>, SymbolicError> {
        if let Some(result) = self.special_function_itself(expr, variable, depth)? {
            return Ok(Some(result));
        }
        // One call, and at most one power of a linear divisor.
        let (mut call, mut power) = (None, None);
        for factor in util::flat_factors(expr) {
            match factor {
                SymbolicExpr::Call {
                    function: SymbolicFunction::Builtin(builtin),
                    args,
                } if call.is_none() && args.len() == 1 => call = Some((*builtin, &args[0], 1)),
                SymbolicExpr::Pow { base, exponent } => match (&**base, &**exponent) {
                    (
                        SymbolicExpr::Call {
                            function: SymbolicFunction::Builtin(BuiltinFunction::Ln),
                            args,
                        },
                        SymbolicExpr::Exact(value),
                    ) if call.is_none() && value.as_integer() == Some(-1) => {
                        call = Some((BuiltinFunction::Ln, &args[0], -1));
                    }
                    (base, SymbolicExpr::Exact(value)) if power.is_none() && value.is_integer() => {
                        power = Some((base, value.as_integer().unwrap_or(0)));
                    }
                    _ => return Ok(None),
                },
                SymbolicExpr::Symbol(_) if power.is_none() => power = Some((factor, 1)),
                SymbolicExpr::Add(_) if power.is_none() => power = Some((factor, 1)),
                _ => return Ok(None),
            }
        }
        let Some((builtin, argument, sign)) = call else {
            return Ok(None);
        };
        match (builtin, sign, power) {
            (BuiltinFunction::Ln, -1, power) => self.inverse_logarithm(argument, power, variable),
            (BuiltinFunction::Ln, _, Some((divisor, -1))) => {
                self.dilogarithm(argument, divisor, variable)
            }
            (BuiltinFunction::Exp | BuiltinFunction::Sin | BuiltinFunction::Cos, 1, None) => {
                self.quadratic_argument(builtin, argument, variable)
            }
            (
                BuiltinFunction::Exp
                | BuiltinFunction::Sin
                | BuiltinFunction::Cos
                | BuiltinFunction::Sinh
                | BuiltinFunction::Cosh,
                1,
                Some((divisor, exponent @ -20..=-1)),
            ) => self.over_power(builtin, argument, (divisor, -exponent), variable, depth),
            _ => Ok(None),
        }
    }

    /// `a·x + b` as `(a, b)`, for a nonzero `a`.
    fn linear(
        &self,
        expr: &SymbolicExpr,
        variable: &Symbol,
    ) -> Result<Option<(SymbolicExpr, SymbolicExpr)>, SymbolicError> {
        let split = util::split_linear(expr, variable, self.budget, self.cancel)?;
        Ok(split.filter(|(slope, _)| !slope.is_zero()))
    }

    fn fill(
        &self,
        source: &str,
        bindings: &[(&str, &SymbolicExpr)],
    ) -> Result<SymbolicExpr, SymbolicError> {
        util::formula(source, bindings, self.budget, self.cancel)
    }

    /// The integral of a special function of a linear argument.
    fn special_function_itself(
        &mut self,
        expr: &SymbolicExpr,
        variable: &Symbol,
        depth: usize,
    ) -> Result<Option<SymbolicExpr>, SymbolicError> {
        let factors = util::flat_factors(expr);
        let mut calls = factors.iter().filter_map(|f| crate::special::named_call(f));
        let (Some((name, args)), None) = (calls.next(), calls.next()) else {
            return Ok(None);
        };
        let [argument] = args else {
            return Ok(None);
        };
        let Some((slope, _)) = self.linear(argument, variable)? else {
            return Ok(None);
        };
        let bindings = [("t", argument)];
        let call_first = format!("{name}($t)");
        let with_factor = format!("$t*{name}($t)");
        for (integrand, antiderivative) in DIRECT {
            if *integrand != call_first && *integrand != with_factor {
                continue;
            }
            // The factor may be any constant times the argument.
            let ratio = util::div(
                expr.clone(),
                self.fill(integrand, &bindings)?,
                self.budget,
                self.cancel,
            )?;
            let ratio = util::tidy(&ratio, self.budget, self.cancel)?;
            if util::is_free_of(&ratio, variable) {
                let value = self.fill(antiderivative, &bindings)?;
                let bindings = [("r", &ratio), ("v", &value), ("a", &slope)];
                return self.fill("$r*$v/$a", &bindings).map(Some);
            }
        }
        // By parts: t·f(t) − ∫ t·f′(t), when the derivative is elementary.
        let limits = (self.budget, self.cancel);
        let [_] = factors.as_slice() else {
            return Ok(None);
        };
        let Some(derivative) = crate::special::partial_derivative(name, args, 0, limits)? else {
            return Ok(None);
        };
        if crate::special::mentions_named_call(&derivative) {
            return Ok(None);
        }
        let rest = self.fill("$t*$d", &[("t", argument), ("d", &derivative)])?;
        let rest = self.integrate(&rest, variable, depth + 1)?;
        let bindings = [("t", argument), ("f", expr), ("a", &slope), ("r", &rest)];
        self.fill("$t*$f/$a - $r", &bindings).map(Some)
    }

    /// `x^m/ln(k·x)` and `1/ln(a·x + b)`.
    fn inverse_logarithm(
        &self,
        argument: &SymbolicExpr,
        power: Option<(&SymbolicExpr, i128)>,
        variable: &Symbol,
    ) -> Result<Option<SymbolicExpr>, SymbolicError> {
        let Some((slope, offset)) = self.linear(argument, variable)? else {
            return Ok(None);
        };
        let Some((base, exponent)) = power else {
            return self
                .fill("li($u)/$a", &[("u", argument), ("a", &slope)])
                .map(Some);
        };
        if *base != SymbolicExpr::Symbol(variable.clone()) || !offset.is_zero() || exponent == -1 {
            return Ok(None);
        }
        let next = util::integer(exponent + 1, self.budget)?;
        let bindings = [("u", argument), ("a", &slope), ("n", &next)];
        self.fill("Ei($n*ln($u))/$a^$n", &bindings).map(Some)
    }

    /// `ln(1 + k·x)/x` and `ln(x)/(x − 1)`.
    fn dilogarithm(
        &self,
        argument: &SymbolicExpr,
        divisor: &SymbolicExpr,
        variable: &Symbol,
    ) -> Result<Option<SymbolicExpr>, SymbolicError> {
        let (Some((a, b)), Some((p, q))) = (
            self.linear(argument, variable)?,
            self.linear(divisor, variable)?,
        ) else {
            return Ok(None);
        };
        // At the zero of the divisor the logarithm has to vanish.
        let bindings = [("a", &a), ("b", &b), ("p", &p), ("q", &q)];
        let there = self.fill("$b - $a*$q/$p - 1", &bindings)?;
        if !util::tidy(&there, self.budget, self.cancel)?.is_zero() {
            return Ok(None);
        }
        self.fill("-dilog($u)/$p", &[("u", argument), ("p", &p)])
            .map(Some)
    }

    /// `exp`, `sin` and `cos` of a quadratic polynomial.
    fn quadratic_argument(
        &self,
        builtin: BuiltinFunction,
        argument: &SymbolicExpr,
        variable: &Symbol,
    ) -> Result<Option<SymbolicExpr>, SymbolicError> {
        let (budget, cancel) = (self.budget, self.cancel);
        let Some(coefficients) = util::polynomial_coeffs(argument, variable, 2, budget, cancel)?
        else {
            return Ok(None);
        };
        let Some(leading) = coefficients.get(&2) else {
            return Ok(None);
        };
        let zero = util::zero();
        let (b, c) = (
            coefficients.get(&1).unwrap_or(&zero),
            coefficients.get(&0).unwrap_or(&zero),
        );
        // A name without a known sign counts as positive.
        let negative = sign_hint(leading).map_or_else(
            || {
                crate::rewrite::split_negative_argument(leading, budget)
                    .is_ok_and(|positive| positive.is_some())
            },
            |sign| sign < 0,
        );
        let size = if negative {
            util::neg(leading.clone(), budget, cancel)?
        } else {
            leading.clone()
        };
        let x = SymbolicExpr::Symbol(variable.clone());
        let shift = self.fill("$x + $b/(2*$a)", &[("x", &x), ("b", b), ("a", leading)])?;
        let rest = self.fill("$c - $b^2/(4*$a)", &[("c", c), ("b", b), ("a", leading)])?;
        let bindings = [("t", &shift), ("g", &rest), ("s", &size)];
        let sine = "FresnelS($t*sqrt(2*$s/pi))";
        let cosine = "FresnelC($t*sqrt(2*$s/pi))";
        let scale = "sqrt(pi/(2*$s))";
        let sign = if negative { "-" } else { "" };
        let source = match builtin {
            BuiltinFunction::Exp if negative => {
                "exp($g)*sqrt(pi)/(2*sqrt($s))*erf(sqrt($s)*$t)".to_string()
            }
            BuiltinFunction::Exp => {
                "-i*exp($g)*sqrt(pi)/(2*sqrt($s))*erf(i*sqrt($s)*$t)".to_string()
            }
            BuiltinFunction::Sin => {
                format!("{scale}*({sign}cos($g)*{sine} + sin($g)*{cosine})")
            }
            _ => format!("{scale}*(cos($g)*{cosine} - ({sign}sin($g)*{sine}))"),
        };
        self.fill(&source, &bindings).map(Some)
    }

    /// `f(a·x + b)/(p·x + q)^n` for an exponential, sine or cosine `f`.
    fn over_power(
        &mut self,
        builtin: BuiltinFunction,
        argument: &SymbolicExpr,
        (divisor, power): (&SymbolicExpr, i128),
        variable: &Symbol,
        depth: usize,
    ) -> Result<Option<SymbolicExpr>, SymbolicError> {
        let (Some((a, b)), Some((p, q))) = (
            self.linear(argument, variable)?,
            self.linear(divisor, variable)?,
        ) else {
            return Ok(None);
        };
        if power > 1 {
            // By parts, towards the first power.
            let f = util::builtin(builtin, vec![argument.clone()], self.budget, self.cancel)?;
            let slope = self.diff_once(&f, variable)?;
            let before = util::integer(power - 1, self.budget)?;
            let bindings = [("d", &slope), ("t", divisor), ("n", &before)];
            let next = self.fill("$d/$t^$n", &bindings)?;
            let next = self.integrate(&next, variable, depth + 1)?;
            let bindings = [
                ("f", &f),
                ("t", divisor),
                ("n", &before),
                ("p", &p),
                ("r", &next),
            ];
            return self.fill("($r - $f/$t^$n)/($n*$p)", &bindings).map(Some);
        }
        // With t the divisor, the argument is k·t + d.
        let bindings = [("a", &a), ("b", &b), ("p", &p), ("q", &q)];
        let k = self.fill("$a/$p", &bindings)?;
        let d = self.fill("$b - $a*$q/$p", &bindings)?;
        let d = util::tidy(&d, self.budget, self.cancel)?;
        let u = self.fill("$k*$t", &[("k", &k), ("t", divisor)])?;
        let source = match builtin {
            BuiltinFunction::Exp => "exp($d)*Ei($u)/$p",
            BuiltinFunction::Sin => "(cos($d)*Si($u) + sin($d)*Ci($u))/$p",
            BuiltinFunction::Cos => "(cos($d)*Ci($u) - sin($d)*Si($u))/$p",
            BuiltinFunction::Sinh => "(cosh($d)*Shi($u) + sinh($d)*Chi($u))/$p",
            _ => "(cosh($d)*Chi($u) + sinh($d)*Shi($u))/$p",
        };
        self.fill(source, &[("d", &d), ("u", &u), ("p", &p)])
            .map(Some)
    }
}
