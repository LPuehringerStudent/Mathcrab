//! Factors of polynomials beyond the rationals: over roots that the user
//! names, such as `sqrt(2)`, and over all real or complex numbers in decimals.

use crate::error::{CancelFlag, SymbolicBudget, SymbolicError, checkpoint};
use crate::exact::{ApproxF64, ExactRational};
use crate::expr::{BuiltinFunction, Constant, Symbol, SymbolicExpr, SymbolicFunction};
use crate::keywords::expand_expression;
use crate::numeric::round_significant;
use crate::poly::{Poly, RationalFunction, factor_univariate_dense};
use crate::roots::{evaluate_dense, numeric_roots, split_over_rationals};
use crate::sampling::{self, Complex};
use crate::util;

/// Largest number field, as the number of its coordinates over the rationals.
const MAX_FIELD: usize = 16;
/// Largest degree of a factor times the size of the field.
const MAX_NORM: usize = 32;
/// Multiples of the field generator tried to keep all roots apart.
const SHIFTS: [i128; 6] = [1, -1, 2, -2, 3, 5];

type Rational = ExactRational;

fn unsupported(reason: &str) -> SymbolicError {
    SymbolicError::Unsupported {
        operation: "factor",
        reason: reason.into(),
    }
}

/// `Q[g1, g2, ...]` where each generator is a root of a monic polynomial.
/// Elements are coordinate vectors over the products of generator powers.
struct Algebra<'a> {
    moduli: Vec<Vec<Rational>>,
    size: usize,
    budget: &'a SymbolicBudget,
    cancel: &'a dyn CancelFlag,
}

type Element = Vec<Rational>;

impl<'a> Algebra<'a> {
    fn new(
        moduli: Vec<Vec<Rational>>,
        budget: &'a SymbolicBudget,
        cancel: &'a dyn CancelFlag,
    ) -> Self {
        let size = moduli.iter().map(|modulus| modulus.len() - 1).product();
        Self {
            moduli,
            size,
            budget,
            cancel,
        }
    }

    fn constant(&self, value: Rational) -> Element {
        let mut element = vec![Rational::zero(); self.size];
        element[0] = value;
        element
    }

    fn generator(&self, index: usize) -> Result<Element, SymbolicError> {
        self.times_generator(&self.constant(Rational::one()), index)
    }

    /// Distance between neighbouring powers of a generator.
    fn stride(&self, index: usize) -> usize {
        self.moduli[..index]
            .iter()
            .map(|modulus| modulus.len() - 1)
            .product()
    }

    fn times_generator(&self, element: &Element, index: usize) -> Result<Element, SymbolicError> {
        let modulus = &self.moduli[index];
        let (degree, stride) = (modulus.len() - 1, self.stride(index));
        let mut result = vec![Rational::zero(); self.size];
        for (at, value) in element.iter().enumerate() {
            if value.is_zero() {
                continue;
            }
            let power = at / stride % degree;
            if power + 1 < degree {
                result[at + stride] = result[at + stride].add(*value, self.budget)?;
                continue;
            }
            let start = at - power * stride;
            for (low, coefficient) in modulus[..degree].iter().enumerate() {
                let slot = &mut result[start + low * stride];
                *slot = slot.sub(value.mul(*coefficient, self.budget)?, self.budget)?;
            }
        }
        Ok(result)
    }

    fn scale(&self, element: &Element, factor: Rational) -> Result<Element, SymbolicError> {
        element
            .iter()
            .map(|value| value.mul(factor, self.budget))
            .collect()
    }

    fn add(&self, a: &Element, b: &Element) -> Result<Element, SymbolicError> {
        a.iter()
            .zip(b)
            .map(|(a, b)| a.add(*b, self.budget))
            .collect()
    }

    fn sub(&self, a: &Element, b: &Element) -> Result<Element, SymbolicError> {
        a.iter()
            .zip(b)
            .map(|(a, b)| a.sub(*b, self.budget))
            .collect()
    }

    fn mul(&self, a: &Element, b: &Element) -> Result<Element, SymbolicError> {
        checkpoint(self.cancel)?;
        let mut result = vec![Rational::zero(); self.size];
        for (at, value) in b.iter().enumerate() {
            if value.is_zero() {
                continue;
            }
            let mut term = self.scale(a, *value)?;
            for (index, modulus) in self.moduli.iter().enumerate() {
                for _ in 0..at / self.stride(index) % (modulus.len() - 1) {
                    term = self.times_generator(&term, index)?;
                }
            }
            result = self.add(&result, &term)?;
        }
        Ok(result)
    }

    fn pow(&self, element: &Element, exponent: u32) -> Result<Element, SymbolicError> {
        let mut result = self.constant(Rational::one());
        for _ in 0..exponent {
            result = self.mul(&result, element)?;
        }
        Ok(result)
    }

    /// Sums of the powers of all roots of a monic polynomial, up to the power
    /// `count - 1` (Newton's identities).
    fn power_sums(&self, monic: &[Rational], count: usize) -> Result<Vec<Rational>, SymbolicError> {
        let degree = monic.len() - 1;
        let number = |value: usize| Rational::integer(value as i128);
        let mut sums = vec![number(degree)?];
        for power in 1..count {
            let mut sum = Rational::zero();
            for back in 1..=power.min(degree) {
                let weight = if back == power {
                    number(power)?
                } else {
                    sums[power - back]
                };
                let product = monic[degree - back].mul(weight, self.budget)?;
                sum = sum.sub(product, self.budget)?;
            }
            sums.push(sum);
        }
        Ok(sums)
    }

    /// Characteristic polynomial of the multiplication by `element`: its roots
    /// are all values that the element can take.
    fn polynomial_of(&self, element: &Element) -> Result<Vec<Rational>, SymbolicError> {
        // The trace of a product of generator powers is a product of sums.
        let mut traces = vec![Rational::one()];
        for modulus in &self.moduli {
            let sums = self.power_sums(modulus, modulus.len() - 1)?;
            traces = sums
                .iter()
                .flat_map(|sum| traces.iter().map(move |trace| (trace, sum)))
                .map(|(trace, sum)| trace.mul(*sum, self.budget))
                .collect::<Result<_, _>>()?;
        }
        let mut sums = Vec::with_capacity(self.size);
        let mut power = self.constant(Rational::one());
        for _ in 0..self.size {
            power = self.mul(&power, element)?;
            let mut trace = Rational::zero();
            for (value, weight) in power.iter().zip(&traces) {
                trace = trace.add(value.mul(*weight, self.budget)?, self.budget)?;
            }
            sums.push(trace);
        }
        // And back from the power sums to the coefficients.
        let mut polynomial = vec![Rational::zero(); self.size + 1];
        polynomial[self.size] = Rational::one();
        for step in 1..=self.size {
            let mut total = Rational::zero();
            for back in 1..=step {
                let product =
                    polynomial[self.size - step + back].mul(sums[back - 1], self.budget)?;
                total = total.sub(product, self.budget)?;
            }
            let count = Rational::integer(step as i128)?;
            polynomial[self.size - step] = total.div(count, self.budget)?;
        }
        Ok(polynomial)
    }

    /// `1/element`, from its characteristic polynomial.
    fn inverse(&self, element: &Element) -> Result<Element, SymbolicError> {
        let polynomial = self.polynomial_of(element)?;
        // c0 + c1 e + ... + e^n = 0, so 1/e = -(c1 + c2 e + ...)/c0.
        let mut result = self.constant(Rational::zero());
        for coefficient in polynomial[1..].iter().rev() {
            result = self.mul(&result, element)?;
            result[0] = result[0].add(*coefficient, self.budget)?;
        }
        let factor = polynomial[0].neg(self.budget)?.recip(self.budget)?;
        self.scale(&result, factor)
    }

    /// Divide `rest` by the monic `divisor` and keep the remainder.
    fn reduce(&self, rest: &mut Vec<Element>, divisor: &[Element]) -> Result<(), SymbolicError> {
        let degree = divisor.len() - 1;
        while rest.len() > degree {
            let Some(leading) = rest.pop() else { break };
            if !is_zero(&leading) {
                let start = rest.len() - degree;
                for (offset, coefficient) in divisor[..degree].iter().enumerate() {
                    let product = self.mul(coefficient, &leading)?;
                    rest[start + offset] = self.sub(&rest[start + offset], &product)?;
                }
            }
        }
        while rest.last().is_some_and(is_zero) {
            rest.pop();
        }
        Ok(())
    }
}

fn is_zero(element: &Element) -> bool {
    element.iter().all(|value| value.is_zero())
}

/// `x^degree - value`.
fn binomial(
    degree: usize,
    value: Rational,
    budget: &SymbolicBudget,
) -> Result<Vec<Rational>, SymbolicError> {
    let mut modulus = vec![Rational::zero(); degree + 1];
    modulus[0] = value.neg(budget)?;
    modulus[degree] = Rational::one();
    Ok(modulus)
}

/// A root of a number inside a named expression: `value^(1/degree)`.
type Radical = (Rational, usize);

/// Exponent of a power as whole part and remainder over its denominator.
fn split_exponent(exponent: Rational) -> Option<(i32, u32, usize)> {
    let denominator = exponent.denominator_i128();
    let whole = exponent.numerator_i128().div_euclid(denominator);
    let rest = exponent.numerator_i128().rem_euclid(denominator);
    Some((
        i32::try_from(whole).ok()?,
        u32::try_from(rest).ok()?,
        usize::try_from(denominator).ok()?,
    ))
}

fn as_power(expr: &SymbolicExpr) -> Option<(&SymbolicExpr, Rational)> {
    match expr {
        SymbolicExpr::Pow { base, exponent } => match exponent.as_ref() {
            SymbolicExpr::Exact(exponent) => Some((base, *exponent)),
            _ => None,
        },
        SymbolicExpr::Call {
            function: SymbolicFunction::Builtin(BuiltinFunction::Sqrt),
            args,
        } => Some((args.first()?, Rational::new(1, 2).ok()?)),
        _ => None,
    }
}

fn collect_radicals(expr: &SymbolicExpr, found: &mut Vec<Radical>) -> Result<(), SymbolicError> {
    let mut push = |radical: Radical| {
        if !found.contains(&radical) {
            found.push(radical);
        }
    };
    match expr {
        SymbolicExpr::Exact(_) => Ok(()),
        SymbolicExpr::Constant(Constant::ImaginaryUnit) => {
            push((Rational::integer(-1)?, 2));
            Ok(())
        }
        SymbolicExpr::Add(children) | SymbolicExpr::Mul(children) => children
            .iter()
            .try_for_each(|child| collect_radicals(child, found)),
        _ => match as_power(expr) {
            Some((SymbolicExpr::Exact(base), exponent)) => {
                let (_, rest, degree) =
                    split_exponent(exponent).ok_or_else(|| unsupported("the root is too large"))?;
                if rest != 0 {
                    push((*base, degree));
                }
                Ok(())
            }
            Some((base, exponent)) if exponent.is_integer() => collect_radicals(base, found),
            _ => Err(unsupported(
                "factor works over roots of numbers, such as sqrt(2)",
            )),
        },
    }
}

fn element_of(
    expr: &SymbolicExpr,
    radicals: &[Radical],
    algebra: &Algebra<'_>,
) -> Result<Element, SymbolicError> {
    let budget = algebra.budget;
    let radical = |wanted: &Radical| {
        let index = radicals
            .iter()
            .position(|known| known == wanted)
            .ok_or_else(|| unsupported("unknown root"))?;
        algebra.generator(index)
    };
    match expr {
        SymbolicExpr::Exact(value) => Ok(algebra.constant(*value)),
        SymbolicExpr::Constant(Constant::ImaginaryUnit) => radical(&(Rational::integer(-1)?, 2)),
        SymbolicExpr::Add(children) => children
            .iter()
            .try_fold(algebra.constant(Rational::zero()), |sum, child| {
                algebra.add(&sum, &element_of(child, radicals, algebra)?)
            }),
        SymbolicExpr::Mul(children) => children
            .iter()
            .try_fold(algebra.constant(Rational::one()), |product, child| {
                algebra.mul(&product, &element_of(child, radicals, algebra)?)
            }),
        _ => {
            let (base, exponent) =
                as_power(expr).ok_or_else(|| unsupported("the root is not a number"))?;
            let (whole, rest, degree) =
                split_exponent(exponent).ok_or_else(|| unsupported("the root is too large"))?;
            if let (SymbolicExpr::Exact(base), true) = (base, rest != 0) {
                let root = algebra.pow(&radical(&(*base, degree))?, rest)?;
                return algebra.scale(&root, base.pow_i32(whole, budget)?);
            }
            let base = element_of(base, radicals, algebra)?;
            let power = algebra.pow(&base, whole.unsigned_abs())?;
            if whole < 0 {
                algebra.inverse(&power)
            } else {
                Ok(power)
            }
        }
    }
}

/// The number field that some roots generate, as `Q(a)` for a single number.
struct Field {
    /// Sum of multiples of the named roots, whose powers span the field.
    generator: SymbolicExpr,
    modulus: Vec<Rational>,
}

impl Field {
    fn new(
        roots: &[SymbolicExpr],
        budget: &SymbolicBudget,
        cancel: &dyn CancelFlag,
    ) -> Result<Self, SymbolicError> {
        let mut radicals = Vec::new();
        for root in roots {
            collect_radicals(root, &mut radicals)?;
        }
        let size = radicals
            .iter()
            .try_fold(1usize, |size, (_, degree)| size.checked_mul(*degree))
            .filter(|size| *size <= MAX_FIELD)
            .ok_or_else(|| unsupported("too many roots to factor over"))?;
        let moduli = radicals
            .iter()
            .map(|(value, degree)| binomial(*degree, *value, budget))
            .collect::<Result<Vec<_>, _>>()?;
        let algebra = Algebra::new(moduli, budget, cancel);
        debug_assert_eq!(algebra.size, size);
        // The sum of the largest degree spans the field.
        let mut best: Option<Self> = None;
        for step in [1i128, 2, 3] {
            let mut terms = Vec::with_capacity(roots.len());
            let mut weight = 1i128;
            for root in roots {
                terms.push(util::mul(
                    vec![util::integer(weight, budget)?, root.clone()],
                    budget,
                    cancel,
                )?);
                weight *= step;
            }
            let generator = util::add(terms, budget, cancel)?;
            let element = element_of(&generator, &radicals, &algebra)?;
            let modulus = irreducible(
                &algebra.polynomial_of(&element)?,
                &generator,
                budget,
                cancel,
            )?;
            if best
                .as_ref()
                .is_none_or(|known| modulus.len() > known.modulus.len())
            {
                best = Some(Self { generator, modulus });
            }
            if roots.len() == 1 {
                break;
            }
        }
        best.ok_or_else(|| unsupported("there is no root to factor over"))
    }

    fn degree(&self) -> usize {
        self.modulus.len() - 1
    }
}

/// The factor of `polynomial` that has `root` as a root.
fn irreducible(
    polynomial: &[Rational],
    root: &SymbolicExpr,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
) -> Result<Vec<Rational>, SymbolicError> {
    let at = sampling::constant_value(root).ok_or_else(|| unsupported("the root has no value"))?;
    let (_, factors) = factor_univariate_dense(polynomial, budget, cancel)?;
    let distance =
        |factor: &[Rational]| evaluate_dense(factor, at).map_or(f64::INFINITY, |value| value.abs());
    factors
        .into_iter()
        .map(|(factor, _)| factor)
        .min_by(|a, b| distance(a).total_cmp(&distance(b)))
        .ok_or_else(|| unsupported("the root has no polynomial"))
}

/// Monic factors over the field of a monic polynomial that is irreducible
/// over the rationals (Trager's method).
fn split_over(
    dense: &[Rational],
    field: &Field,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
) -> Result<Vec<Vec<Element>>, SymbolicError> {
    let degree = dense.len() - 1;
    let base = Algebra::new(vec![field.modulus.clone()], budget, cancel);
    let lifted: Vec<Element> = dense.iter().map(|value| base.constant(*value)).collect();
    if degree < 2 {
        return Ok(vec![lifted]);
    }
    if degree * field.degree() > MAX_NORM {
        return Err(unsupported("the polynomial is too large for these roots"));
    }
    // Numbers `r + shift*a` for all roots r and conjugates of a.
    let both = Algebra::new(vec![dense.to_vec(), field.modulus.clone()], budget, cancel);
    for shift in SHIFTS {
        let shift = Rational::integer(shift)?;
        let moved = both.scale(&both.generator(1)?, shift)?;
        let element = both.add(&both.generator(0)?, &moved)?;
        let norm = both.polynomial_of(&element)?;
        let Some(parts) = parts_of_norm(&norm, budget, cancel)? else {
            continue;
        };
        if parts.len() < 2 {
            return Ok(vec![lifted]);
        }
        let Some(factors) = factors_of_norm(dense, field, shift, &parts, budget) else {
            continue;
        };
        for factor in &factors {
            let mut rest = lifted.clone();
            base.reduce(&mut rest, factor)?;
            if !rest.is_empty() {
                return Err(unsupported("no factors over these roots were found"));
            }
        }
        // The factors have to account for the whole polynomial.
        let total: usize = factors.iter().map(|factor| factor.len() - 1).sum();
        if total == degree {
            return Ok(factors);
        }
    }
    Err(unsupported("no factors over these roots were found"))
}

/// Factors over the rationals of a norm, or `None` when some of its roots
/// coincide.
fn parts_of_norm(
    norm: &[Rational],
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
) -> Result<Option<Vec<Vec<Rational>>>, SymbolicError> {
    match factor_univariate_dense(norm, budget, cancel) {
        Ok((_, parts)) => {
            let simple = parts.iter().all(|(_, multiplicity)| *multiplicity == 1);
            return Ok(simple.then(|| parts.into_iter().map(|(part, _)| part).collect()));
        }
        Err(SymbolicError::Overflow { .. } | SymbolicError::LimitExceeded { .. }) => {}
        Err(error) => return Err(error),
    }
    // The exact search for repeated roots needs very large numbers; computed
    // roots tell as well whether they are apart.
    let Some(roots) = numeric_roots(norm) else {
        return Ok(None);
    };
    let apart = |(index, root): (usize, &Complex)| {
        root.abs() > 1.0e-6
            && roots[..index]
                .iter()
                .all(|other| root.sub(*other).abs() > 1.0e-6)
    };
    if !roots.iter().enumerate().all(apart) {
        return Ok(None);
    }
    split_over_rationals(norm, budget, cancel).map(Some)
}

/// The factor of `dense` behind each factor of its norm. A root `r` belongs to
/// the part that vanishes at `r + shift*a`. Doing so for every conjugate of
/// `a` gives all images of a coefficient, and with them its coordinates.
/// Exact division has to confirm the result.
fn factors_of_norm(
    dense: &[Rational],
    field: &Field,
    shift: Rational,
    parts: &[Vec<Rational>],
    budget: &SymbolicBudget,
) -> Option<Vec<Vec<Element>>> {
    let roots = numeric_roots(dense)?;
    let conjugates = numeric_roots(&field.modulus)?;
    let shift = Complex::real(shift.to_f64().ok()?);
    let one = Complex::real(1.0);
    // Numeric coefficients by part, conjugate and power.
    let mut images = vec![Vec::with_capacity(conjugates.len()); parts.len()];
    for conjugate in &conjugates {
        let mut products = vec![vec![one]; parts.len()];
        for root in &roots {
            let at = root.add(shift.mul(*conjugate));
            let mut nearest = (f64::INFINITY, 0);
            for (index, part) in parts.iter().enumerate() {
                let size: f64 = part.iter().rev().try_fold(0.0, |sum, value| {
                    Some(sum * at.abs() + value.to_f64().ok()?.abs())
                })?;
                let value = evaluate_dense(part, at)?.abs() / size;
                if value < nearest.0 {
                    nearest = (value, index);
                }
            }
            let product = &mut products[nearest.1];
            let mut next = vec![Complex::real(0.0); product.len() + 1];
            for (power, value) in product.iter().enumerate() {
                next[power + 1] = next[power + 1].add(*value);
                next[power] = next[power].sub(value.mul(*root));
            }
            *product = next;
        }
        for (image, product) in images.iter_mut().zip(products) {
            image.push(product);
        }
    }
    let powers: Vec<Vec<Complex>> = conjugates
        .iter()
        .map(|conjugate| {
            std::iter::successors(Some(one), |last| Some(last.mul(*conjugate)))
                .take(conjugates.len())
                .collect()
        })
        .collect();
    images
        .into_iter()
        .map(|image| {
            let length = image[0].len();
            if image.iter().any(|product| product.len() != length) {
                return None;
            }
            (0..length)
                .map(|power| {
                    let values = image.iter().map(|product| product[power]).collect();
                    solve_linear(powers.clone(), values)?
                        .into_iter()
                        .map(|value| nearby_fraction(value, budget))
                        .collect()
                })
                .collect()
        })
        .collect()
}

/// Solution of a small linear system, by elimination with pivoting.
fn solve_linear(mut rows: Vec<Vec<Complex>>, mut values: Vec<Complex>) -> Option<Vec<Complex>> {
    let size = rows.len();
    for column in 0..size {
        let pivot = (column..size)
            .max_by(|a, b| rows[*a][column].abs().total_cmp(&rows[*b][column].abs()))?;
        rows.swap(column, pivot);
        values.swap(column, pivot);
        if rows[column][column].abs() < 1.0e-12 {
            return None;
        }
        let leading = rows[column].clone();
        for row in 0..size {
            if row == column {
                continue;
            }
            let factor = rows[row][column].div(leading[column]);
            for (value, above) in rows[row].iter_mut().zip(&leading) {
                *value = value.sub(factor.mul(*above));
            }
            values[row] = values[row].sub(factor.mul(values[column]));
        }
    }
    Some(
        (0..size)
            .map(|index| values[index].div(rows[index][index]))
            .collect(),
    )
}

/// The simplest fraction within the accuracy of a computed coordinate.
fn nearby_fraction(value: Complex, budget: &SymbolicBudget) -> Option<Rational> {
    let tolerance = 1.0e-8 * value.re.abs().max(1.0);
    if value.im.abs() > tolerance || value.re.abs() > 1.0e12 {
        return None;
    }
    let (mut before, mut last) = ((0i128, 1i128), (1i128, 0i128));
    let mut rest = value.re;
    for _ in 0..12 {
        let whole = rest.floor();
        let next = (
            (whole as i128).checked_mul(last.0)?.checked_add(before.0)?,
            (whole as i128).checked_mul(last.1)?.checked_add(before.1)?,
        );
        (before, last) = (last, next);
        if (last.0 as f64 / last.1 as f64 - value.re).abs() <= tolerance {
            return (last.1 <= 100_000)
                .then(|| Rational::new_with_budget(last.0, last.1, budget).ok())?;
        }
        rest = 1.0 / (rest - whole);
    }
    None
}

/// Coefficients of a polynomial in one variable, or in two when all its terms
/// have the same degree, as in `x^2 - 2*y^2`.
struct Dense {
    variable: Symbol,
    second: Option<Symbol>,
    coefficients: Vec<Rational>,
}

impl Dense {
    fn new(poly: &Poly, budget: &SymbolicBudget) -> Result<Option<Self>, SymbolicError> {
        if let Some((variable, coefficients)) = poly.to_univariate(budget)? {
            return Ok(Some(Self {
                variable,
                second: None,
                coefficients,
            }));
        }
        Ok(poly
            .homogeneous_pair()
            .map(|(variable, second, coefficients)| Self {
                variable,
                second: Some(second),
                coefficients,
            }))
    }

    /// Coefficients divided by the leading one.
    fn monic(&self, budget: &SymbolicBudget) -> Result<(Rational, Vec<Rational>), SymbolicError> {
        let leading = self
            .coefficients
            .last()
            .copied()
            .ok_or_else(|| unsupported("the polynomial is zero"))?;
        let monic = self
            .coefficients
            .iter()
            .map(|value| value.div(leading, budget))
            .collect::<Result<_, _>>()?;
        Ok((leading, monic))
    }

    /// `c0 + c1*x + ...`, filled up with powers of the second variable.
    fn polynomial(
        &self,
        coefficients: Vec<SymbolicExpr>,
        budget: &SymbolicBudget,
        cancel: &dyn CancelFlag,
    ) -> Result<SymbolicExpr, SymbolicError> {
        let degree = coefficients.len() - 1;
        let power = |symbol: &Symbol, exponent: usize| {
            if exponent == 0 {
                return Ok(util::one());
            }
            util::pow(
                SymbolicExpr::Symbol(symbol.clone()),
                util::integer(exponent as i128, budget)?,
                budget,
                cancel,
            )
        };
        let mut terms = Vec::with_capacity(coefficients.len());
        for (exponent, coefficient) in coefficients.into_iter().enumerate() {
            let mut factors = vec![coefficient, power(&self.variable, exponent)?];
            if let Some(second) = &self.second {
                factors.push(power(second, degree - exponent)?);
            }
            terms.push(expand_expression(
                &util::mul(factors, budget, cancel)?,
                budget,
                cancel,
            )?);
        }
        util::add(terms, budget, cancel)
    }
}

/// Apply `split` to every factor over the rationals of a polynomial or
/// rational function. `split` returns a constant and the factors.
fn factor_with(
    expr: &SymbolicExpr,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
    mut split: impl FnMut(&Dense) -> Result<(Rational, Vec<SymbolicExpr>), SymbolicError>,
) -> Result<SymbolicExpr, SymbolicError> {
    let rational = RationalFunction::from_expr(expr, budget, cancel)?
        .ok_or_else(|| unsupported("expression is not a polynomial or rational function over Q"))?;
    if rational.numerator.is_zero() {
        return Ok(util::zero());
    }
    let mut constant = Rational::one();
    let mut factors = Vec::new();
    for (poly, sign) in [(&rational.numerator, 1), (&rational.denominator, -1)] {
        for (factor, multiplicity) in poly.factor(budget, cancel)? {
            let power = i32::try_from(multiplicity)
                .map_err(|_| unsupported("the power is too large"))?
                * sign;
            let mut push = |factor: SymbolicExpr| {
                let exponent = util::integer(i128::from(power), budget)?;
                factors.push(util::pow(factor, exponent, budget, cancel)?);
                Ok::<_, SymbolicError>(())
            };
            let leading = if let Some(value) = factor.as_constant() {
                value
            } else if let Some(dense) = Dense::new(&factor, budget)? {
                let (leading, parts) = split(&dense)?;
                parts.into_iter().try_for_each(&mut push)?;
                leading
            } else {
                push(factor.to_expr(budget, cancel)?)?;
                continue;
            };
            constant = constant.mul(leading.pow_i32(power, budget)?, budget)?;
        }
    }
    if constant != Rational::one() || factors.is_empty() {
        factors.push(SymbolicExpr::Exact(constant));
    }
    util::mul(factors, budget, cancel)
}

/// Factor over the rationals extended by `roots`.
pub(crate) fn factor_over_roots(
    expr: &SymbolicExpr,
    roots: &[SymbolicExpr],
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
) -> Result<SymbolicExpr, SymbolicError> {
    let field = Field::new(roots, budget, cancel)?;
    // Powers of the generator in terms of the roots.
    let mut powers = vec![util::one()];
    for _ in 1..field.degree() {
        let last = powers[powers.len() - 1].clone();
        let next = util::mul(vec![last, field.generator.clone()], budget, cancel)?;
        let next = expand_expression(&next, budget, cancel)?;
        powers.push(util::tidy_or_keep(next, budget, cancel)?);
    }
    factor_with(expr, budget, cancel, |dense| {
        let (leading, monic) = dense.monic(budget)?;
        let parts = split_over(&monic, &field, budget, cancel)?;
        if parts.len() == 1 {
            // Whole numbers where the polynomial stays as it was.
            let same = dense.coefficients.iter().copied();
            let same = same.map(SymbolicExpr::Exact).collect();
            return Ok((
                Rational::one(),
                vec![dense.polynomial(same, budget, cancel)?],
            ));
        }
        let mut factors = Vec::with_capacity(parts.len());
        for part in parts {
            let mut coefficients = Vec::with_capacity(part.len());
            for element in part {
                let mut terms = Vec::new();
                for (value, power) in element.into_iter().zip(&powers) {
                    if !value.is_zero() {
                        let factors = vec![SymbolicExpr::Exact(value), power.clone()];
                        terms.push(util::mul(factors, budget, cancel)?);
                    }
                }
                let sum = util::add(terms, budget, cancel)?;
                coefficients.push(util::tidy_or_keep(sum, budget, cancel)?);
            }
            factors.push(dense.polynomial(coefficients, budget, cancel)?);
        }
        Ok((leading, factors))
    })
}

/// Factor by all real roots, or by all complex ones, in decimals. Factors with
/// a rational root stay exact.
pub(crate) fn factor_in_decimals(
    expr: &SymbolicExpr,
    complex: bool,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
) -> Result<SymbolicExpr, SymbolicError> {
    factor_with(expr, budget, cancel, |dense| {
        let whole = |dense: &Dense| {
            let same = dense.coefficients.iter().copied();
            let same = same.map(SymbolicExpr::Exact).collect();
            Ok((
                Rational::one(),
                vec![dense.polynomial(same, budget, cancel)?],
            ))
        };
        if dense.coefficients.len() < 3 {
            return whole(dense);
        }
        let (leading, monic) = dense.monic(budget)?;
        let roots = numeric_roots(&monic).ok_or_else(|| unsupported("the roots were not found"))?;
        if !complex && roots.len() == 2 && roots[0].im != 0.0 {
            return whole(dense);
        }
        // Rounding noise of the search is not worth showing.
        let scale = roots.iter().map(|root| root.abs()).fold(0.0, f64::max);
        let decimal = |value: f64| -> Result<SymbolicExpr, SymbolicError> {
            let rounded = value.round();
            if (value - rounded).abs() <= 1.0e-13 * scale.max(1.0) && rounded.abs() < 1.0e9 {
                return util::integer(rounded as i128, budget);
            }
            Ok(SymbolicExpr::Approx(ApproxF64::new(round_significant(
                value, 14,
            )?)?))
        };
        let mut factors = Vec::with_capacity(roots.len());
        for root in roots {
            let coefficients = if root.im == 0.0 {
                vec![decimal(-root.re)?, util::one()]
            } else if complex {
                let imaginary = util::mul(
                    vec![
                        decimal(-root.im)?,
                        SymbolicExpr::Constant(Constant::ImaginaryUnit),
                    ],
                    budget,
                    cancel,
                )?;
                let constant = util::add(vec![decimal(-root.re)?, imaginary], budget, cancel)?;
                vec![constant, util::one()]
            } else if root.im > 0.0 {
                let modulus = root.re * root.re + root.im * root.im;
                vec![decimal(modulus)?, decimal(-2.0 * root.re)?, util::one()]
            } else {
                continue;
            };
            factors.push(dense.polynomial(coefficients, budget, cancel)?);
        }
        Ok((leading, factors))
    })
}
