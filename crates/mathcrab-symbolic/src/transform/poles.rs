//! Inversion of rational Laplace and Z transforms from their poles.
//!
//! The principal part of a Laurent expansion at a pole `p` lists the partial
//! fraction coefficients of `1/(s - p)^j`, whatever the multiplicity and also
//! for symbolic poles. Conjugate poles are handled once, as real sines and
//! cosines.

use crate::calculus::sign_hint;
use crate::error::{CancelFlag, SymbolicBudget, SymbolicError};
use crate::exact::ExactRational;
use crate::expr::{Symbol, SymbolicExpr};
use crate::series::{Expansion, laurent_around};
use crate::util;

/// Largest denominator degree inverted.
const MAX_DEGREE: u32 = 16;

/// A real pole or one of a conjugate pair.
struct Pole {
    real: SymbolicExpr,
    /// Imaginary part of the upper pole of a pair; `None` for a real pole.
    imaginary: Option<SymbolicExpr>,
    multiplicity: u32,
}

/// Coefficient `(re, im)` of `1/(s - pole)^order`.
type Residue = (u32, SymbolicExpr, SymbolicExpr);

struct Poles<'a> {
    operation: &'static str,
    variable: &'a Symbol,
    budget: &'a SymbolicBudget,
    cancel: &'a dyn CancelFlag,
}

impl Poles<'_> {
    fn formula(
        &self,
        source: &str,
        bindings: &[(&str, &SymbolicExpr)],
    ) -> Result<SymbolicExpr, SymbolicError> {
        util::formula(source, bindings, self.budget, self.cancel)
    }

    fn unsupported(&self, reason: &str) -> SymbolicError {
        SymbolicError::Unsupported {
            operation: self.operation,
            reason: reason.into(),
        }
    }

    /// Poles of `1/denominator`, where the denominator is given in factors.
    fn find(&self, factors: &[(SymbolicExpr, u32)]) -> Result<Vec<Pole>, SymbolicError> {
        let mut poles: Vec<Pole> = Vec::new();
        for (factor, multiplicity) in factors {
            let coeffs = util::polynomial_coeffs(
                factor,
                self.variable,
                MAX_DEGREE,
                self.budget,
                self.cancel,
            )?
            .ok_or_else(|| self.unsupported("the denominator is not a polynomial"))?;
            let degree = coeffs.keys().next_back().copied().unwrap_or(0);
            let dense: Vec<SymbolicExpr> = (0..=degree)
                .map(|power| coeffs.get(&power).cloned().unwrap_or_else(util::zero))
                .collect();
            let exact: Option<Vec<ExactRational>> = dense
                .iter()
                .map(|value| match value {
                    SymbolicExpr::Exact(value) => Some(*value),
                    _ => None,
                })
                .collect();
            let Some(exact) = exact else {
                self.push_factor(&dense, *multiplicity, &mut poles)?;
                continue;
            };
            let (_, parts) =
                crate::poly::factor_univariate_dense(&exact, self.budget, self.cancel)?;
            for (part, power) in parts {
                let part: Vec<_> = part.into_iter().map(SymbolicExpr::Exact).collect();
                self.push_factor(&part, power * multiplicity, &mut poles)?;
            }
        }
        Ok(poles)
    }

    fn push_factor(
        &self,
        dense: &[SymbolicExpr],
        multiplicity: u32,
        poles: &mut Vec<Pole>,
    ) -> Result<(), SymbolicError> {
        let push = |poles: &mut Vec<Pole>, real: SymbolicExpr, imaginary: Option<SymbolicExpr>| {
            let real = util::tidy(&real, self.budget, self.cancel)?;
            match poles
                .iter_mut()
                .find(|pole| pole.real == real && pole.imaginary == imaginary)
            {
                Some(pole) => pole.multiplicity += multiplicity,
                None => poles.push(Pole {
                    real,
                    imaginary,
                    multiplicity,
                }),
            }
            Ok::<_, SymbolicError>(())
        };
        match dense {
            [_] => Ok(()),
            [b, a] => push(poles, self.formula("-$b/$a", &[("a", a), ("b", b)])?, None),
            [c, b, a] => {
                let bindings = [("a", a), ("b", b), ("c", c)];
                let discriminant = util::tidy(
                    &self.formula("4*$a*$c - $b^2", &bindings)?,
                    self.budget,
                    self.cancel,
                )?;
                let center = self.formula("-$b/(2*$a)", &bindings)?;
                if discriminant.is_zero() {
                    push(poles, center.clone(), None)?;
                    return push(poles, center, None);
                }
                if sign_hint(&discriminant) == Some(-1) {
                    let negated = util::neg(discriminant, self.budget, self.cancel)?;
                    let root = util::even_root(&negated, self.budget, self.cancel)?;
                    for source in ["$m - $r/(2*$a)", "$m + $r/(2*$a)"] {
                        push(
                            poles,
                            self.formula(source, &[("m", &center), ("r", &root), ("a", a)])?,
                            None,
                        )?;
                    }
                    return Ok(());
                }
                let root = util::even_root(&discriminant, self.budget, self.cancel)?;
                let imaginary = util::tidy(
                    &self.formula("$r/(2*$a)", &[("r", &root), ("a", a)])?,
                    self.budget,
                    self.cancel,
                )?;
                push(poles, center, Some(imaginary))
            }
            _ => {
                let exact: Option<Vec<ExactRational>> = dense
                    .iter()
                    .map(|value| match value {
                        SymbolicExpr::Exact(value) => Some(*value),
                        _ => None,
                    })
                    .collect();
                let exact = exact.ok_or_else(|| {
                    self.unsupported("the poles of this denominator have no closed form")
                })?;
                if let [d, c, b, a, leading] = dense
                    && leading.is_one()
                {
                    let split = crate::roots::split_quartic(
                        &[d.clone(), c.clone(), b.clone(), a.clone()],
                        |_| Err(self.unsupported("the resolvent is not needed")),
                        self.budget,
                        self.cancel,
                    );
                    // Without the resolvent the coefficients stay short.
                    if let Ok(split) = split {
                        for (sign, constant) in [("+", &split.v), ("-", &split.w)] {
                            let bindings = [("h", &split.shift), ("u", &split.u), ("v", constant)];
                            let linear = self.formula(&format!("2*$h {sign} $u"), &bindings)?;
                            let constant =
                                self.formula(&format!("$h^2 {sign} $u*$h + $v"), &bindings)?;
                            self.push_factor(
                                &[constant, linear, util::one()],
                                multiplicity,
                                poles,
                            )?;
                        }
                        return Ok(());
                    }
                }
                let roots = crate::roots::numeric_roots(&exact)
                    .ok_or_else(|| self.unsupported("the poles could not be located"))?;
                for root in roots.into_iter().filter(|root| root.im >= 0.0) {
                    let imaginary = (root.im > 0.0)
                        .then(|| crate::roots::approximate(root.im))
                        .transpose()?;
                    push(poles, crate::roots::approximate(root.re)?, imaginary)?;
                }
                Ok(())
            }
        }
    }

    /// `numerator / prod(s - pole)^k` with conjugate pairs written as
    /// `(s - re)^2 + im^2`, so each pole cancels exactly when expanded there.
    fn factored(
        &self,
        numerator: &SymbolicExpr,
        denominator: &SymbolicExpr,
        poles: &[Pole],
    ) -> Result<SymbolicExpr, SymbolicError> {
        let coeffs = util::polynomial_coeffs(
            denominator,
            self.variable,
            MAX_DEGREE,
            self.budget,
            self.cancel,
        )?;
        let Some((_, leading)) = coeffs.as_ref().and_then(|coeffs| coeffs.last_key_value()) else {
            return Err(self.unsupported("the denominator is not a polynomial"));
        };
        let variable = SymbolicExpr::Symbol(self.variable.clone());
        let mut factors = vec![util::div(
            numerator.clone(),
            leading.clone(),
            self.budget,
            self.cancel,
        )?];
        for pole in poles {
            let order = util::integer(i128::from(pole.multiplicity), self.budget)?;
            let zero = util::zero();
            let bindings = [
                ("s", &variable),
                ("p", &pole.real),
                ("w", pole.imaginary.as_ref().unwrap_or(&zero)),
                ("k", &order),
            ];
            factors.push(if pole.imaginary.is_some() {
                self.formula("(($s - $p)^2 + $w^2)^(-$k)", &bindings)?
            } else {
                self.formula("($s - $p)^(-$k)", &bindings)?
            });
        }
        util::mul(factors, self.budget, self.cancel)
    }

    fn residues(&self, expr: &SymbolicExpr, pole: &Pole) -> Result<Vec<Residue>, SymbolicError> {
        let point = match &pole.imaginary {
            None => pole.real.clone(),
            Some(imaginary) => self.formula("$a + i*$b", &[("a", &pole.real), ("b", imaginary)])?,
        };
        let mut working = 0;
        let series = loop {
            let series = laurent_around(
                expr,
                self.variable,
                &point,
                working,
                &Expansion::TwoSided,
                self.budget,
                self.cancel,
            );
            match series {
                Ok(series) if series.max_degree >= -1 => break series,
                Ok(_) | Err(SymbolicError::Domain(_)) if working < 40 => working += 4,
                Ok(_) => return Err(self.unsupported("the poles could not be separated")),
                Err(error) => return Err(error),
            }
        };
        let order = series.coeffs.keys().next().map_or(0, |power| -power);
        if order < 0 || order.unsigned_abs() > pole.multiplicity {
            return Err(self.unsupported("the poles could not be separated"));
        }
        let mut result = Vec::new();
        for (exponent, coefficient) in series.coeffs.range(..0) {
            let coefficient = util::tidy(coefficient, self.budget, self.cancel)?;
            if coefficient.is_zero() {
                continue;
            }
            let order = exponent.unsigned_abs();
            let (real, imaginary) = if pole.imaginary.is_some() {
                super::split_complex_parts(&coefficient)
                    .ok_or_else(|| self.unsupported("a residue is not in rectangular form"))?
            } else {
                (coefficient, util::zero())
            };
            let tidy = |part: &SymbolicExpr| util::tidy(part, self.budget, self.cancel);
            result.push((order, tidy(&real)?, tidy(&imaginary)?));
        }
        Ok(result)
    }
}

/// Factors of the denominator of `expr` in `variable`, with multiplicities.
fn denominator_factors(expr: &SymbolicExpr, variable: &Symbol) -> Vec<(SymbolicExpr, u32)> {
    let factors = match expr {
        SymbolicExpr::Mul(factors) => factors.as_slice(),
        single => std::slice::from_ref(single),
    };
    let mut result: Vec<(SymbolicExpr, u32)> = Vec::new();
    for factor in factors {
        if let SymbolicExpr::Pow { base, exponent } = factor
            && base.contains_symbol(variable)
            && let SymbolicExpr::Exact(power) = exponent.as_ref()
            && let Some(power) = power
                .as_integer()
                .and_then(|power| u32::try_from(-power).ok())
        {
            // (a b)^(-n) hides its factors in one base.
            match base.as_ref() {
                SymbolicExpr::Mul(parts) => {
                    for part in parts {
                        match part {
                            SymbolicExpr::Pow { base, exponent }
                                if matches!(exponent.as_ref(), SymbolicExpr::Exact(_)) =>
                            {
                                let SymbolicExpr::Exact(inner) = exponent.as_ref() else {
                                    continue;
                                };
                                let inner = inner.as_integer().and_then(|p| u32::try_from(p).ok());
                                result.push(((**base).clone(), power * inner.unwrap_or(1)));
                            }
                            other => result.push((other.clone(), power)),
                        }
                    }
                }
                other => result.push((other.clone(), power)),
            }
        }
    }
    result
}

/// Real parts of the poles of a rational function, or `None` when `expr` is
/// not one or its poles are out of reach.
pub(super) fn real_parts(
    expr: &SymbolicExpr,
    variable: &Symbol,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
) -> Result<Option<Vec<SymbolicExpr>>, SymbolicError> {
    if crate::solve::split_rational_expression(expr, variable, budget, cancel)?.is_none() {
        return Ok(None);
    }
    let poles = Poles {
        operation: "invfourier",
        variable,
        budget,
        cancel,
    };
    match poles.find(&denominator_factors(expr, variable)) {
        Ok(found) => Ok(Some(found.into_iter().map(|pole| pole.real).collect())),
        Err(SymbolicError::Unsupported { .. }) => Ok(None),
        Err(error) => Err(error),
    }
}

/// Inverse Laplace transform of the proper rational function `expr`, equal to
/// `numerator/denominator`.
pub(super) fn inverse_laplace(
    expr: &SymbolicExpr,
    (numerator, denominator): (&SymbolicExpr, &SymbolicExpr),
    s: &Symbol,
    t: &Symbol,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
) -> Result<SymbolicExpr, SymbolicError> {
    let poles = Poles {
        operation: "invlaplace",
        variable: s,
        budget,
        cancel,
    };
    let time = SymbolicExpr::Symbol(t.clone());
    let mut terms = Vec::new();
    let found = poles.find(&denominator_factors(expr, s))?;
    let factored = poles.factored(numerator, denominator, &found)?;
    for pole in &found {
        for (order, real, imaginary) in poles.residues(&factored, pole)? {
            let degree = util::integer(i128::from(order) - 1, budget)?;
            let factorial = (1..i128::from(order)).product();
            let factorial = util::integer(factorial, budget)?;
            let zero = util::zero();
            let bindings = [
                ("a", &real),
                ("b", &imaginary),
                ("p", &pole.real),
                ("w", pole.imaginary.as_ref().unwrap_or(&zero)),
                ("n", &degree),
                ("f", &factorial),
                ("t", &time),
            ];
            let source = if pole.imaginary.is_some() {
                "2*$t^$n/$f*exp($p*$t)*($a*cos($w*$t) - $b*sin($w*$t))"
            } else {
                "$a*$t^$n/$f*exp($p*$t)"
            };
            terms.push(poles.formula(source, &bindings)?);
        }
    }
    let sum = util::add(terms, budget, cancel)?;
    util::tidy(&sum, budget, cancel)
}

/// Inverse Z transform of a rational function, for causal sequences.
pub(super) fn inverse_z(
    expr: &SymbolicExpr,
    (numerator, denominator): (&SymbolicExpr, &SymbolicExpr),
    z: &Symbol,
    n: &Symbol,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
) -> Result<SymbolicExpr, SymbolicError> {
    let poles = Poles {
        operation: "invztrans",
        variable: z,
        budget,
        cancel,
    };
    // z/(z - p)^j is the table entry, so expand F(z)/z.
    let index = SymbolicExpr::Symbol(n.clone());
    let variable = SymbolicExpr::Symbol(z.clone());
    let mut found = poles.find(&denominator_factors(expr, z))?;
    match found
        .iter_mut()
        .find(|pole| pole.real.is_zero() && pole.imaginary.is_none())
    {
        Some(origin) => origin.multiplicity += 1,
        None => found.push(Pole {
            real: util::zero(),
            imaginary: None,
            multiplicity: 1,
        }),
    }
    let denominator = util::mul(vec![denominator.clone(), variable], budget, cancel)?;
    let factored = poles.factored(numerator, &denominator, &found)?;
    let mut terms = Vec::new();
    for pole in &found {
        for (order, real, imaginary) in poles.residues(&factored, pole)? {
            if pole.real.is_zero() && pole.imaginary.is_none() {
                // c*z^(-k) is an impulse at n = k.
                let position = util::integer(i128::from(order) - 1, budget)?;
                terms.push(poles.formula(
                    "$a*δ($n, $k)",
                    &[("a", &real), ("n", &index), ("k", &position)],
                )?);
                continue;
            }
            // C(n, j - 1) * p^(n - j + 1)
            let mut binomial = vec![util::one()];
            for k in 0..order - 1 {
                let k = util::integer(i128::from(k), budget)?;
                let next = poles.formula("($n - $k)/($k + 1)", &[("n", &index), ("k", &k)])?;
                binomial.push(next);
            }
            let binomial = util::mul(binomial, budget, cancel)?;
            let shift = util::integer(i128::from(order) - 1, budget)?;
            let exponent = poles.formula("$n - $k", &[("n", &index), ("k", &shift)])?;
            let term = match &pole.imaginary {
                None => {
                    let power = if pole.real.is_one() {
                        util::one()
                    } else {
                        poles.formula(
                            "$p^$n/$p^$k",
                            &[("p", &pole.real), ("n", &index), ("k", &shift)],
                        )?
                    };
                    util::mul(vec![real, binomial, power], budget, cancel)?
                }
                Some(height) => {
                    let radius =
                        poles.formula("sqrt($x^2 + $y^2)", &[("x", &pole.real), ("y", height)])?;
                    let radius = util::tidy(&radius, budget, cancel)?;
                    let angle =
                        poles.formula("acos($x/$r)", &[("x", &pole.real), ("r", &radius)])?;
                    let angle = util::tidy(&angle, budget, cancel)?;
                    poles.formula(
                        "2*$c*$r^$m*($a*cos($m*$q) - $b*sin($m*$q))",
                        &[
                            ("c", &binomial),
                            ("r", &radius),
                            ("m", &exponent),
                            ("a", &real),
                            ("b", &imaginary),
                            ("q", &angle),
                        ],
                    )?
                }
            };
            terms.push(term);
        }
    }
    let sum = util::add(terms, budget, cancel)?;
    util::tidy(&sum, budget, cancel)
}
