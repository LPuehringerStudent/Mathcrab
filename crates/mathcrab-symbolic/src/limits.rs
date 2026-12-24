//! Symbolic limits.
//!
//! A two-sided limit at a finite point first tries a Laurent expansion. What
//! remains is mapped to a one-sided limit `y -> +infinity` and decided by
//! Gruntz's algorithm: find the most rapidly varying subexpressions, rewrite
//! them as powers of a single vanishing `w`, and read the answer off the
//! leading power of the expansion in `w`. Coefficients vary more slowly, so
//! repeating the step on the leading coefficient terminates.
//!
//! Sines and cosines of diverging arguments become bounded symbols, which is
//! enough for squeeze arguments such as `sin(x)/x`.

use std::cell::{Cell, RefCell};

use crate::assume::{AssumptionSet, Sign};
use crate::canonical::normalize_budgeted_cancel_ref;
use crate::command::{LimitDirection, LimitResult};
use crate::error::{CancelFlag, DomainError, SymbolicBudget, SymbolicError, checkpoint};
use crate::exact::ExactRational;
use crate::expr::{BuiltinFunction, Constant, Symbol, SymbolicExpr, SymbolicFunction};
use crate::sampling::{self, Complex};
use crate::series::{Expansion, laurent_around, leading_term};
use crate::util;

/// Prefix of the symbols standing for bounded oscillating subexpressions.
const OSCILLATION_PREFIX: &str = "__mc_osc";
/// Working orders tried before a vanishing expansion counts as undecided.
const WORKING_ORDERS: [i32; 4] = [1, 4, 9, 16];
/// Leading-term computations allowed for one limit.
const MAX_LEADING_TERMS: usize = 400;

/// Evaluate a symbolic limit.
pub(crate) fn limit_expression(
    expr: &SymbolicExpr,
    variable: &Symbol,
    point: &SymbolicExpr,
    direction: LimitDirection,
    (assumptions, budget): (&AssumptionSet, &SymbolicBudget),
    cancel: &dyn CancelFlag,
) -> Result<LimitResult, SymbolicError> {
    let expr = normalize_budgeted_cancel_ref(expr, budget, cancel)?;
    let point = normalize_budgeted_cancel_ref(point, budget, cancel)?;
    if crate::special::mentions_named_call(&expr)
        && let Some(result) = special_function_limit(
            &expr,
            variable,
            &point,
            direction,
            (assumptions, budget),
            cancel,
        )?
    {
        return Ok(result);
    }
    let solver = LimitCtx::new(assumptions, budget, cancel);
    let result = if let Some(sign) = util::infinity_symbol(&point) {
        solver.at_infinity(&expr, variable, sign)?
    } else {
        if point.contains_symbol(variable) {
            return Err(SymbolicError::InvalidInput {
                message: "limit point must not contain the limit variable".into(),
            });
        }
        match direction {
            LimitDirection::Both => solver.two_sided(&expr, variable, &point)?,
            LimitDirection::Right => solver.one_sided(&expr, variable, &point, true)?,
            LimitDirection::Left => solver.one_sided(&expr, variable, &point, false)?,
        }
    };
    Ok(match result {
        LimitResult::Finite(value) => LimitResult::Finite(util::tidy(&value, budget, cancel)?),
        other => other,
    })
}

/// Limit of a sum of terms, some of them a constant times a special function
/// with a known value where its argument goes. `None` for any other form.
fn special_function_limit(
    expr: &SymbolicExpr,
    variable: &Symbol,
    point: &SymbolicExpr,
    direction: LimitDirection,
    (assumptions, budget): (&AssumptionSet, &SymbolicBudget),
    cancel: &dyn CancelFlag,
) -> Result<Option<LimitResult>, SymbolicError> {
    let limit = |expr: &SymbolicExpr, direction| {
        limit_expression(
            expr,
            variable,
            point,
            direction,
            (assumptions, budget),
            cancel,
        )
    };
    let terms = match expr {
        SymbolicExpr::Add(terms) => terms.as_slice(),
        single => std::slice::from_ref(single),
    };
    let (mut finite, mut rest) = (Vec::new(), Vec::new());
    let mut infinite = None;
    for term in terms {
        let (varying, constant): (Vec<_>, Vec<_>) = util::flat_factors(term)
            .into_iter()
            .cloned()
            .partition(|factor| factor.contains_symbol(variable));
        let Some((name, args)) = (match varying.as_slice() {
            [factor] => crate::special::named_call(factor),
            _ => None,
        }) else {
            if crate::special::mentions_named_call(term) {
                return Ok(None);
            }
            rest.push(term.clone());
            continue;
        };
        let mut at = Vec::with_capacity(args.len());
        for arg in args {
            at.push(match limit(arg, direction)? {
                LimitResult::Finite(value) => value,
                LimitResult::PositiveInfinity => SymbolicExpr::symbol("infinity"),
                LimitResult::NegativeInfinity => {
                    util::neg(SymbolicExpr::symbol("infinity"), budget, cancel)?
                }
                _ => return Ok(None),
            });
        }
        let value = util::normalize(&SymbolicExpr::named_call(name, at.clone())?, budget, cancel)?;
        let Some(sign) = util::infinity_symbol(&value) else {
            // An argument at infinity without a known value stays in the call.
            let unknown = crate::special::named_call(&value)
                .is_some_and(|(_, args)| args.iter().any(|a| util::infinity_symbol(a).is_some()));
            if unknown || value.symbols().is_empty() && sampling::constant_value(&value).is_none() {
                return Ok(None);
            }
            finite.push(util::mul([constant, vec![value]].concat(), budget, cancel)?);
            continue;
        };
        // An even order or a pole can have another sign on the other side.
        if direction == LimitDirection::Both && util::infinity_symbol(point).is_none() {
            return Ok(None);
        }
        let Some(factor) = sampling::constant_real(&util::mul(constant, budget, cancel)?) else {
            return Ok(None);
        };
        let sign = if factor < 0.0 { -sign } else { sign };
        if *infinite.get_or_insert(sign) != sign {
            return Ok(None);
        }
    }
    if !rest.is_empty() {
        match limit(&util::add(rest, budget, cancel)?, direction)? {
            LimitResult::Finite(value) => finite.push(value),
            LimitResult::PositiveInfinity if infinite.is_none_or(|sign| sign > 0) => {
                infinite = Some(1);
            }
            LimitResult::NegativeInfinity if infinite.is_none_or(|sign| sign < 0) => {
                infinite = Some(-1);
            }
            _ => return Ok(None),
        }
    }
    Ok(Some(match infinite {
        Some(sign) if sign > 0 => LimitResult::PositiveInfinity,
        Some(_) => LimitResult::NegativeInfinity,
        None => {
            let value = util::add(finite, budget, cancel)?;
            LimitResult::Finite(util::tidy(&value, budget, cancel)?)
        }
    }))
}

/// Whether `expr` mentions a bounded oscillating symbol and, over the range of
/// that symbol, comes close to zero. Such a value has no usable reciprocal,
/// logarithm or fractional power.
pub(crate) fn may_vanish_by_oscillation(expr: &SymbolicExpr) -> bool {
    match oscillating_symbols(expr).as_slice() {
        [] => false,
        [symbol] => oscillation_sign(expr, symbol) == Some(0),
        _ => true,
    }
}

fn oscillating_symbols(expr: &SymbolicExpr) -> Vec<Symbol> {
    expr.symbols()
        .into_iter()
        .filter(|symbol| symbol.as_str().starts_with(OSCILLATION_PREFIX))
        .collect()
}

/// Constant sign of `expr` while `symbol` covers `[-1, 1]`; `Some(0)` when it
/// reaches zero, `None` when it cannot be sampled.
fn oscillation_sign(expr: &SymbolicExpr, symbol: &Symbol) -> Option<i8> {
    const STEPS: i32 = 40;
    let mut sign = None;
    for step in -STEPS..=STEPS {
        let at = Complex::real(f64::from(step) / f64::from(STEPS));
        let value = sampling::sample(expr, symbol, at)?;
        if value.im.abs() > 1.0e-9 {
            return None;
        }
        let here = if value.re > 1.0e-6 {
            1
        } else if value.re < -1.0e-6 {
            -1
        } else {
            0
        };
        if here == 0 || sign.is_some_and(|sign| sign != here) {
            return Some(0);
        }
        sign = Some(here);
    }
    sign
}

fn unsupported(reason: impl Into<String>) -> SymbolicError {
    SymbolicError::Unsupported {
        operation: "limit",
        reason: reason.into(),
    }
}

/// Most rapidly varying class: `y` itself and/or exponentials, by argument.
#[derive(Debug, Clone, Default)]
struct Fastest {
    variable: bool,
    exponents: Vec<SymbolicExpr>,
}

impl Fastest {
    fn is_empty(&self) -> bool {
        !self.variable && self.exponents.is_empty()
    }

    fn merge(mut self, other: Self) -> Self {
        self.variable |= other.variable;
        for exponent in other.exponents {
            if !self.exponents.contains(&exponent) {
                self.exponents.push(exponent);
            }
        }
        self
    }
}

struct LimitCtx<'a> {
    assumptions: &'a AssumptionSet,
    budget: &'a SymbolicBudget,
    cancel: &'a dyn CancelFlag,
    /// The variable tending to `+infinity`.
    y: Symbol,
    /// The vanishing expansion variable.
    w: Symbol,
    oscillations: RefCell<Vec<(SymbolicExpr, Symbol)>>,
    leading_terms: Cell<usize>,
}

impl<'a> LimitCtx<'a> {
    fn new(
        assumptions: &'a AssumptionSet,
        budget: &'a SymbolicBudget,
        cancel: &'a dyn CancelFlag,
    ) -> Self {
        Self {
            assumptions,
            budget,
            cancel,
            y: Symbol::new("__mc_lim_y"),
            w: Symbol::new("__mc_lim_w"),
            oscillations: RefCell::new(Vec::new()),
            leading_terms: Cell::new(0),
        }
    }

    fn two_sided(
        &self,
        expr: &SymbolicExpr,
        variable: &Symbol,
        point: &SymbolicExpr,
    ) -> Result<LimitResult, SymbolicError> {
        match self.laurent_limit(expr, variable, point) {
            Ok(Some(result)) => return Ok(result),
            Err(SymbolicError::Cancelled) => return Err(SymbolicError::Cancelled),
            Ok(None) | Err(_) => {}
        }
        let right = self.one_sided(expr, variable, point, true);
        let left = self.one_sided(expr, variable, point, false);
        match (left, right) {
            // The function is not real on one side only.
            (Ok(_), Err(SymbolicError::Domain(_))) | (Err(SymbolicError::Domain(_)), Ok(_)) => {
                Ok(LimitResult::DoesNotExist)
            }
            (Err(error), _) | (_, Err(error)) => Err(error),
            (Ok(LimitResult::Finite(left)), Ok(LimitResult::Finite(right))) => {
                let difference = util::tidy(
                    &util::sub(left.clone(), right, self.budget, self.cancel)?,
                    self.budget,
                    self.cancel,
                )?;
                if difference.is_zero() {
                    return Ok(LimitResult::Finite(left));
                }
                match sampling::constant_value(&difference) {
                    Some(value) if value.abs() > 1.0e-9 => Ok(LimitResult::DoesNotExist),
                    _ => Err(unsupported(
                        "cannot decide whether the one-sided limits agree",
                    )),
                }
            }
            (Ok(left), Ok(right)) if left == right => Ok(left),
            _ => Ok(LimitResult::DoesNotExist),
        }
    }

    /// Two-sided limit from the leading Laurent term. `None` when undecided.
    fn laurent_limit(
        &self,
        expr: &SymbolicExpr,
        variable: &Symbol,
        point: &SymbolicExpr,
    ) -> Result<Option<LimitResult>, SymbolicError> {
        for order in WORKING_ORDERS {
            let series = match laurent_around(
                expr,
                variable,
                point,
                order,
                &Expansion::TwoSided,
                self.budget,
                self.cancel,
            ) {
                Ok(series) => series,
                Err(SymbolicError::Domain(DomainError::DivisionByZero)) => continue,
                Err(error) => return Err(error),
            };
            let Some((exponent, coefficient)) =
                leading_term(&series.trimmed(self.budget, self.cancel)?)
            else {
                continue;
            };
            return Ok(match exponent {
                1.. => Some(LimitResult::Finite(util::zero())),
                0 => Some(LimitResult::Finite(coefficient)),
                _ if exponent % 2 != 0 => Some(LimitResult::DoesNotExist),
                _ => Some(infinite(self.constant_sign(&coefficient)?)),
            });
        }
        Ok(None)
    }

    fn one_sided(
        &self,
        expr: &SymbolicExpr,
        variable: &Symbol,
        point: &SymbolicExpr,
        from_right: bool,
    ) -> Result<LimitResult, SymbolicError> {
        let offset = util::div(
            util::integer(if from_right { 1 } else { -1 }, self.budget)?,
            self.variable(),
            self.budget,
            self.cancel,
        )?;
        let position = util::add(vec![point.clone(), offset], self.budget, self.cancel)?;
        self.approach(expr, variable, &position)
    }

    fn at_infinity(
        &self,
        expr: &SymbolicExpr,
        variable: &Symbol,
        sign: i8,
    ) -> Result<LimitResult, SymbolicError> {
        let position = util::mul(
            vec![
                util::integer(i128::from(sign), self.budget)?,
                self.variable(),
            ],
            self.budget,
            self.cancel,
        )?;
        self.approach(expr, variable, &position)
    }

    fn approach(
        &self,
        expr: &SymbolicExpr,
        variable: &Symbol,
        position: &SymbolicExpr,
    ) -> Result<LimitResult, SymbolicError> {
        let expr = util::substitute_var(expr, variable, position, self.budget, self.cancel)?;
        let expr = self.prepare(&util::tidy(&expr, self.budget, self.cancel)?)?;
        let result = self.limit(&expr)?;
        let LimitResult::Finite(value) = &result else {
            return Ok(result);
        };
        match oscillating_symbols(value).as_slice() {
            [] => Ok(result),
            // A continuous argument sweeps the whole range again and again.
            [symbol] => {
                let at = |t| sampling::sample(value, symbol, Complex::real(t));
                let spread = [-1.0, -0.5, 0.3, 1.0]
                    .into_iter()
                    .filter_map(|t| Some((at(t)?.re - at(0.0)?.re).abs()))
                    .fold(0.0, f64::max);
                if spread > 1.0e-9 {
                    Ok(LimitResult::DoesNotExist)
                } else {
                    Err(unsupported("cannot bound an oscillating term"))
                }
            }
            // Several oscillations can cancel, so look at actual values.
            _ => {
                let mut value = expr;
                for (source, symbol) in self.oscillations.borrow().iter().rev() {
                    value = util::substitute_var(&value, symbol, source, self.budget, self.cancel)?;
                }
                let samples: Vec<f64> = (0..60)
                    .filter_map(|k| {
                        let at = Complex::real(1000.0 + f64::from(k) * 0.37);
                        sampling::sample(&value, &self.y, at).map(|value| value.re)
                    })
                    .collect();
                let low = samples.iter().copied().fold(f64::INFINITY, f64::min);
                let high = samples.iter().copied().fold(f64::NEG_INFINITY, f64::max);
                if samples.len() == 60 && high - low > 1.0e-2 {
                    Ok(LimitResult::DoesNotExist)
                } else {
                    Err(unsupported("cannot bound several oscillating terms"))
                }
            }
        }
    }

    fn variable(&self) -> SymbolicExpr {
        SymbolicExpr::Symbol(self.y.clone())
    }

    fn call(
        &self,
        builtin: BuiltinFunction,
        arg: SymbolicExpr,
    ) -> Result<SymbolicExpr, SymbolicError> {
        util::builtin(builtin, vec![arg], self.budget, self.cancel)
    }

    /// Rewrite functions the expansion cannot follow to infinity. Children are
    /// prepared first, so their limits are available.
    fn prepare(&self, expr: &SymbolicExpr) -> Result<SymbolicExpr, SymbolicError> {
        checkpoint(self.cancel)?;
        if !expr.contains_symbol(&self.y) {
            return Ok(expr.clone());
        }
        let (budget, cancel) = (self.budget, self.cancel);
        let all = |children: &[SymbolicExpr]| {
            children
                .iter()
                .map(|child| self.prepare(child))
                .collect::<Result<Vec<_>, _>>()
        };
        match expr {
            SymbolicExpr::Add(terms) => util::add(all(terms)?, budget, cancel),
            SymbolicExpr::Mul(factors) => util::mul(all(factors)?, budget, cancel),
            SymbolicExpr::Pow { base, exponent } => {
                let base = self.prepare(base)?;
                let exponent = self.prepare(exponent)?;
                if exponent.contains_symbol(&self.y) {
                    let log = self.call(BuiltinFunction::Ln, base)?;
                    let product = util::mul(vec![exponent, log], budget, cancel)?;
                    return self.call(BuiltinFunction::Exp, product);
                }
                let polynomial = matches!(&exponent, SymbolicExpr::Exact(value)
                    if value.is_integer() && value.is_positive());
                if !polynomial {
                    self.require_steady(&base)?;
                }
                util::pow(base, exponent, budget, cancel)
            }
            SymbolicExpr::Call { function, args } => {
                if let (SymbolicFunction::Builtin(BuiltinFunction::Dirac), [_, arg]) =
                    (function, args.as_slice())
                {
                    // Derivatives of the delta vanish where the delta does.
                    return self.prepare_call(BuiltinFunction::Dirac, self.prepare(arg)?);
                }
                let (SymbolicFunction::Builtin(builtin), [arg]) = (function, args.as_slice())
                else {
                    return Err(unsupported(format!("no asymptotics known for {function}")));
                };
                let arg = self.prepare(arg)?;
                self.prepare_call(*builtin, arg)
            }
            _ => Ok(expr.clone()),
        }
    }

    /// Reject a divisor, radicand or logarithm that oscillates through zero.
    fn require_steady(&self, expr: &SymbolicExpr) -> Result<(), SymbolicError> {
        if !expr.contains_symbol(&self.y) && may_vanish_by_oscillation(expr) {
            return Err(unsupported(
                "an oscillating term passes through zero in a denominator",
            ));
        }
        Ok(())
    }

    fn prepare_call(
        &self,
        builtin: BuiltinFunction,
        arg: SymbolicExpr,
    ) -> Result<SymbolicExpr, SymbolicError> {
        let (budget, cancel) = (self.budget, self.cancel);
        let half = || util::rational(1, 2, budget);
        let neg = |value: SymbolicExpr| util::neg(value, budget, cancel);
        let mul = |factors| util::mul(factors, budget, cancel);
        let add = |terms| util::add(terms, budget, cancel);
        if matches!(
            builtin,
            BuiltinFunction::Ln
                | BuiltinFunction::Log10
                | BuiltinFunction::Log2
                | BuiltinFunction::Sqrt
                | BuiltinFunction::Cbrt
        ) {
            self.require_steady(&arg)?;
            return self.call(builtin, arg);
        }
        if builtin == BuiltinFunction::Exp || !arg.contains_symbol(&self.y) {
            return self.call(builtin, arg);
        }
        match builtin {
            BuiltinFunction::Abs => {
                return if self.sign(&arg)? < 0 {
                    neg(arg)
                } else {
                    Ok(arg)
                };
            }
            BuiltinFunction::Sign => {
                return util::integer(i128::from(self.sign(&arg)?), budget);
            }
            BuiltinFunction::Heaviside => {
                return util::rational(1 + i128::from(self.sign(&arg)?), 2, budget);
            }
            // Zero away from its peak.
            BuiltinFunction::Dirac if self.sign(&arg)? != 0 => return Ok(util::zero()),
            _ => {}
        }
        let diverges = match self.limit(&arg)? {
            LimitResult::PositiveInfinity => 1,
            LimitResult::NegativeInfinity => -1,
            LimitResult::Finite(value) => {
                if matches!(builtin, BuiltinFunction::Floor | BuiltinFunction::Ceil) {
                    return self.step_function(builtin, &arg, &value);
                }
                return self.call(builtin, arg);
            }
            LimitResult::DoesNotExist | LimitResult::ComplexInfinity => {
                return Err(unsupported("an inner function has no limit"));
            }
        };
        match builtin {
            BuiltinFunction::Sin | BuiltinFunction::Cos => {
                let source = self.call(builtin, arg)?;
                let mut known = self.oscillations.borrow_mut();
                if let Some((_, symbol)) = known.iter().find(|(seen, _)| *seen == source) {
                    return Ok(SymbolicExpr::Symbol(symbol.clone()));
                }
                let symbol = Symbol::new(format!("{OSCILLATION_PREFIX}{}", known.len()));
                known.push((source, symbol.clone()));
                Ok(SymbolicExpr::Symbol(symbol))
            }
            BuiltinFunction::Atan => {
                let quarter = mul(vec![
                    util::rational(i128::from(diverges), 2, budget)?,
                    SymbolicExpr::Constant(Constant::Pi),
                ])?;
                let inverse = util::div(util::one(), arg, budget, cancel)?;
                add(vec![
                    quarter,
                    neg(self.call(BuiltinFunction::Atan, inverse)?)?,
                ])
            }
            BuiltinFunction::Sinh | BuiltinFunction::Cosh | BuiltinFunction::Tanh => {
                let grows = self.call(BuiltinFunction::Exp, arg.clone())?;
                let decays = self.call(BuiltinFunction::Exp, neg(arg)?)?;
                let sum = add(vec![grows.clone(), decays.clone()])?;
                let difference = add(vec![grows, neg(decays)?])?;
                match builtin {
                    BuiltinFunction::Sinh => mul(vec![half()?, difference]),
                    BuiltinFunction::Cosh => mul(vec![half()?, sum]),
                    _ => util::div(difference, sum, budget, cancel),
                }
            }
            BuiltinFunction::Asinh | BuiltinFunction::Acosh
                if diverges > 0 || builtin == BuiltinFunction::Asinh =>
            {
                let sign = util::integer(i128::from(diverges), budget)?;
                let arg = mul(vec![sign.clone(), arg])?;
                let shift = if builtin == BuiltinFunction::Asinh {
                    1
                } else {
                    -1
                };
                let square = util::pow(arg.clone(), util::integer(2, budget)?, budget, cancel)?;
                let root = util::sqrt(
                    add(vec![square, util::integer(shift, budget)?])?,
                    budget,
                    cancel,
                )?;
                let log = self.call(BuiltinFunction::Ln, add(vec![arg, root])?)?;
                mul(vec![sign, log])
            }
            _ => Err(unsupported(format!(
                "{builtin} of an unbounded argument has no asymptotic form here"
            ))),
        }
    }

    /// `floor`/`ceil` of an argument with a finite limit is eventually constant.
    fn step_function(
        &self,
        builtin: BuiltinFunction,
        arg: &SymbolicExpr,
        value: &SymbolicExpr,
    ) -> Result<SymbolicExpr, SymbolicError> {
        let Some(number) = sampling::constant_real(value) else {
            return Err(unsupported(format!("cannot evaluate {builtin} here")));
        };
        let nearest = number.round();
        let floor = if (number - nearest).abs() > 1.0e-9 {
            number.floor()
        } else {
            let gap = util::sub(arg.clone(), value.clone(), self.budget, self.cancel)?;
            nearest - if self.sign(&gap)? < 0 { 1.0 } else { 0.0 }
        };
        if floor.abs() > 1.0e15 {
            return Err(unsupported(format!("cannot evaluate {builtin} here")));
        }
        let ceil_offset = i128::from(builtin == BuiltinFunction::Ceil);
        util::integer(floor as i128 + ceil_offset, self.budget)
    }

    /// Limit of a prepared expression as `y -> +infinity`.
    fn limit(&self, expr: &SymbolicExpr) -> Result<LimitResult, SymbolicError> {
        let mut current = util::tidy(expr, self.budget, self.cancel)?;
        while current.contains_symbol(&self.y) {
            match self.leading(&current)? {
                None | Some((1.., _)) => return Ok(LimitResult::Finite(util::zero())),
                Some((0, coefficient)) => current = coefficient,
                Some((_, coefficient)) => {
                    return Ok(infinite(self.sign(&coefficient)?));
                }
            }
        }
        Ok(LimitResult::Finite(current))
    }

    /// Eventual sign; zero for the zero function and for oscillation.
    fn sign(&self, expr: &SymbolicExpr) -> Result<i8, SymbolicError> {
        let mut current = util::tidy(expr, self.budget, self.cancel)?;
        while current.contains_symbol(&self.y) {
            match self.leading(&current)? {
                None => return Ok(0),
                Some((_, coefficient)) => current = coefficient,
            }
        }
        self.constant_sign(&current)
    }

    fn constant_sign(&self, expr: &SymbolicExpr) -> Result<i8, SymbolicError> {
        if expr.is_zero() {
            return Ok(0);
        }
        if let [symbol] = oscillating_symbols(expr).as_slice()
            && let Some(sign) = oscillation_sign(expr, symbol)
        {
            return Ok(sign);
        }
        match sampling::constant_real(expr) {
            Some(value) if value > 1.0e-12 => Ok(1),
            Some(value) if value < -1.0e-12 => Ok(-1),
            _ => match self.assumptions.sign_of(expr) {
                Sign::Positive => Ok(1),
                Sign::Negative => Ok(-1),
                Sign::Zero => Ok(0),
                _ => Err(unsupported(format!(
                    "the result depends on the sign of `{expr}`; state it with assume"
                ))),
            },
        }
    }

    /// Leading `(exponent, coefficient)` in the vanishing variable, or `None`
    /// for an expression that is identically zero.
    fn leading(&self, expr: &SymbolicExpr) -> Result<Option<(i32, SymbolicExpr)>, SymbolicError> {
        checkpoint(self.cancel)?;
        let count = self.leading_terms.get() + 1;
        self.leading_terms.set(count);
        if count > MAX_LEADING_TERMS {
            return Err(unsupported("the expression is too deeply nested"));
        }
        let (budget, cancel) = (self.budget, self.cancel);
        let fastest = self.fastest(expr)?;
        if fastest.is_empty() {
            return Ok(Some((0, expr.clone())));
        }
        let log_y = self.call(BuiltinFunction::Ln, self.variable())?;
        // The class is measured against one logarithm, `scale`.
        let (scale, growth) = if fastest.variable {
            (log_y.clone(), 1)
        } else {
            let scale = fastest
                .exponents
                .iter()
                .min_by_key(|exponent| crate::present::size(exponent))
                .cloned()
                .unwrap_or_else(util::zero);
            let growth = self.sign(&scale)?;
            (scale, growth)
        };
        let mut ratios = Vec::new();
        let mut common = 1_i128;
        for exponent in &fastest.exponents {
            let ratio = if *exponent == scale {
                ExactRational::one()
            } else {
                let quotient = util::div(exponent.clone(), scale.clone(), budget, cancel)?;
                match self.limit(&quotient)? {
                    LimitResult::Finite(SymbolicExpr::Exact(ratio)) => ratio,
                    _ => return Err(unsupported("exponentials with incommensurable rates")),
                }
            };
            common = lcm(common, ratio.denominator_i128());
            ratios.push((exponent.clone(), ratio));
        }
        let mut last = unsupported("fractional powers do not combine");
        for refinement in refinements(expr) {
            let unit = common * refinement;
            let rewriter = Rewriter {
                ctx: self,
                fastest: &fastest,
                scale: &scale,
                ratios: &ratios,
                exponent_unit: unit * i128::from(-growth),
                unit,
            };
            let rewritten = rewriter.rewrite(expr)?;
            let log_w = util::mul(
                vec![
                    util::rational(i128::from(-growth), unit, budget)?,
                    scale.clone(),
                ],
                budget,
                cancel,
            )?;
            match self.expand(expr, &rewritten, log_w) {
                Ok(Some((exponent, coefficient))) => {
                    let coefficient = if fastest.variable {
                        self.move_up(&coefficient, &log_y)?
                    } else {
                        coefficient
                    };
                    return Ok(Some((exponent, coefficient)));
                }
                Ok(None) => return Ok(None),
                Err(error @ SymbolicError::Unsupported { .. }) => last = error,
                Err(error) => return Err(error),
            }
        }
        Err(last)
    }

    fn expand(
        &self,
        original: &SymbolicExpr,
        rewritten: &SymbolicExpr,
        log_w: SymbolicExpr,
    ) -> Result<Option<(i32, SymbolicExpr)>, SymbolicError> {
        let mode = Expansion::Right { log: log_w };
        for order in WORKING_ORDERS {
            let series = match laurent_around(
                rewritten,
                &self.w,
                &util::zero(),
                order,
                &mode,
                self.budget,
                self.cancel,
            ) {
                Ok(series) => series,
                Err(SymbolicError::Domain(DomainError::DivisionByZero)) => continue,
                Err(error) => return Err(error),
            };
            if let Some(term) = leading_term(&series.trimmed(self.budget, self.cancel)?) {
                if !term.1.contains_symbol(&self.y)
                    && sampling::constant_value(&term.1).is_some_and(|v| v.abs() < 1.0e-12)
                {
                    return Err(unsupported("cannot decide whether a coefficient vanishes"));
                }
                return Ok(Some(term));
            }
        }
        let vanishes = [3.7, 11.3, 29.0].into_iter().all(|at| {
            sampling::sample(original, &self.y, Complex::real(at))
                .is_some_and(|value| value.abs() < 1.0e-12)
        });
        if vanishes {
            Ok(None)
        } else {
            Err(unsupported("too many leading terms cancel"))
        }
    }

    /// Substitute `y -> exp(y)` in a coefficient, where `y` only occurs as
    /// `ln(y)`. The limit at infinity is the same.
    fn move_up(
        &self,
        coefficient: &SymbolicExpr,
        log_y: &SymbolicExpr,
    ) -> Result<SymbolicExpr, SymbolicError> {
        if !coefficient.contains_symbol(&self.y) {
            return Ok(coefficient.clone());
        }
        let (budget, cancel) = (self.budget, self.cancel);
        let up = Symbol::new("__mc_lim_up");
        let up_expr = SymbolicExpr::Symbol(up.clone());
        let replaced = util::replace_subexpr(coefficient, log_y, &up_expr, budget, cancel)?;
        let exp = self.call(BuiltinFunction::Exp, up_expr)?;
        let replaced = util::substitute_var(&replaced, &self.y, &exp, budget, cancel)?;
        let replaced = util::substitute_var(&replaced, &up, &self.variable(), budget, cancel)?;
        util::tidy(&replaced, budget, cancel)
    }

    /// Gruntz's `mrv` set of a prepared expression.
    fn fastest(&self, expr: &SymbolicExpr) -> Result<Fastest, SymbolicError> {
        checkpoint(self.cancel)?;
        if !expr.contains_symbol(&self.y) {
            return Ok(Fastest::default());
        }
        match expr {
            SymbolicExpr::Symbol(_) => Ok(Fastest {
                variable: true,
                exponents: Vec::new(),
            }),
            SymbolicExpr::Add(children)
            | SymbolicExpr::Mul(children)
            | SymbolicExpr::Call {
                function: SymbolicFunction::Named(_),
                args: children,
            } => {
                let mut result = Fastest::default();
                for child in children {
                    result = self.faster(result, self.fastest(child)?)?;
                }
                Ok(result)
            }
            SymbolicExpr::Pow { base, .. } => self.fastest(base),
            SymbolicExpr::Call { function, args } => {
                let mut result = Fastest::default();
                for arg in args {
                    result = self.faster(result, self.fastest(arg)?)?;
                }
                if *function == SymbolicFunction::Builtin(BuiltinFunction::Exp)
                    && let [arg] = args.as_slice()
                    && matches!(
                        self.limit(arg)?,
                        LimitResult::PositiveInfinity | LimitResult::NegativeInfinity
                    )
                {
                    let own = Fastest {
                        variable: false,
                        exponents: vec![arg.clone()],
                    };
                    result = self.faster(result, own)?;
                }
                Ok(result)
            }
            _ => Err(unsupported("a unit or opaque value varies without bound")),
        }
    }

    fn faster(&self, left: Fastest, right: Fastest) -> Result<Fastest, SymbolicError> {
        if left.is_empty() || (left.variable && right.variable) {
            return Ok(left.merge(right));
        }
        if right.is_empty() {
            return Ok(left);
        }
        let log = |class: &Fastest| {
            if class.variable {
                self.call(BuiltinFunction::Ln, self.variable())
            } else {
                Ok(class.exponents[0].clone())
            }
        };
        let (left_log, right_log) = (log(&left)?, log(&right)?);
        if left_log == right_log {
            return Ok(left.merge(right));
        }
        let quotient = util::div(left_log, right_log, self.budget, self.cancel)?;
        match self.limit(&quotient)? {
            LimitResult::Finite(value) if value.is_zero() => Ok(right),
            LimitResult::Finite(_) => Ok(left.merge(right)),
            LimitResult::PositiveInfinity | LimitResult::NegativeInfinity => Ok(left),
            LimitResult::DoesNotExist | LimitResult::ComplexInfinity => {
                Err(unsupported("growth rates cannot be compared"))
            }
        }
    }
}

fn infinite(sign: i8) -> LimitResult {
    match sign {
        1.. => LimitResult::PositiveInfinity,
        0 => LimitResult::DoesNotExist,
        _ => LimitResult::NegativeInfinity,
    }
}

fn lcm(a: i128, b: i128) -> i128 {
    let (mut x, mut y) = (a, b);
    while y != 0 {
        (x, y) = (y, x % y);
    }
    a / x.max(1) * b
}

/// Subdivisions of the expansion variable worth trying, so fractional powers
/// become integral ones.
fn refinements(expr: &SymbolicExpr) -> Vec<i128> {
    fn visit(expr: &SymbolicExpr, two: &mut bool, three: &mut bool, other: &mut i128) {
        match expr {
            SymbolicExpr::Add(children) | SymbolicExpr::Mul(children) => {
                for child in children {
                    visit(child, two, three, other);
                }
            }
            SymbolicExpr::Pow { base, exponent } => {
                if let SymbolicExpr::Exact(value) = exponent.as_ref() {
                    match value.denominator_i128() {
                        1 => {}
                        2 => *two = true,
                        3 => *three = true,
                        denominator => *other = lcm(*other, denominator).min(24),
                    }
                }
                visit(base, two, three, other);
                visit(exponent, two, three, other);
            }
            SymbolicExpr::Call { function, args } => {
                match function {
                    SymbolicFunction::Builtin(BuiltinFunction::Cbrt) => *three = true,
                    // Inverse sines and cosines have square-root end points.
                    SymbolicFunction::Builtin(
                        BuiltinFunction::Sqrt
                        | BuiltinFunction::Asin
                        | BuiltinFunction::Acos
                        | BuiltinFunction::Acosh,
                    ) => *two = true,
                    _ => {}
                }
                for arg in args {
                    visit(arg, two, three, other);
                }
            }
            _ => {}
        }
    }
    let (mut two, mut three, mut other) = (false, false, 1);
    visit(expr, &mut two, &mut three, &mut other);
    let mut result = vec![1];
    if two {
        result.extend([2, 4]);
    }
    if three {
        result.push(3);
    }
    if two && three {
        result.push(6);
    }
    if other > 1 {
        result.push(other);
    }
    result
}

/// Rewrites the fastest class of an expression as powers of `w`.
struct Rewriter<'a, 'b> {
    ctx: &'a LimitCtx<'b>,
    fastest: &'a Fastest,
    scale: &'a SymbolicExpr,
    ratios: &'a [(SymbolicExpr, ExactRational)],
    /// `exp(scale) = w^exponent_unit`.
    exponent_unit: i128,
    /// `y = w^(-unit)` when `y` belongs to the class.
    unit: i128,
}

impl Rewriter<'_, '_> {
    fn w_power(&self, exponent: SymbolicExpr) -> Result<SymbolicExpr, SymbolicError> {
        util::pow(
            SymbolicExpr::Symbol(self.ctx.w.clone()),
            exponent,
            self.ctx.budget,
            self.ctx.cancel,
        )
    }

    fn rewrite(&self, expr: &SymbolicExpr) -> Result<SymbolicExpr, SymbolicError> {
        let (budget, cancel) = (self.ctx.budget, self.ctx.cancel);
        if !expr.contains_symbol(&self.ctx.y) {
            return Ok(expr.clone());
        }
        let all = |children: &[SymbolicExpr]| {
            children
                .iter()
                .map(|child| self.rewrite(child))
                .collect::<Result<Vec<_>, _>>()
        };
        match expr {
            SymbolicExpr::Symbol(_) if self.fastest.variable => {
                self.w_power(util::integer(-self.unit, budget)?)
            }
            SymbolicExpr::Add(children) => util::add(all(children)?, budget, cancel),
            SymbolicExpr::Mul(children) => util::mul(all(children)?, budget, cancel),
            SymbolicExpr::Pow { base, exponent } => {
                util::pow(self.rewrite(base)?, self.rewrite(exponent)?, budget, cancel)
            }
            SymbolicExpr::Call { function, args } => {
                if *function == SymbolicFunction::Builtin(BuiltinFunction::Exp)
                    && let [arg] = args.as_slice()
                    && let Some((_, ratio)) = self.ratios.iter().find(|(seen, _)| seen == arg)
                {
                    // exp(s) = exp(s - c*scale) * exp(scale)^c
                    let ratio_expr = SymbolicExpr::Exact(*ratio);
                    let part =
                        util::mul(vec![ratio_expr.clone(), self.scale.clone()], budget, cancel)?;
                    let rest = util::tidy(
                        &util::sub(arg.clone(), part, budget, cancel)?,
                        budget,
                        cancel,
                    )?;
                    let rest = self.ctx.call(BuiltinFunction::Exp, self.rewrite(&rest)?)?;
                    let exponent = util::mul(
                        vec![ratio_expr, util::integer(self.exponent_unit, budget)?],
                        budget,
                        cancel,
                    )?;
                    return util::mul(vec![rest, self.w_power(exponent)?], budget, cancel);
                }
                util::normalize(
                    &SymbolicExpr::Call {
                        function: function.clone(),
                        args: all(args)?,
                    },
                    budget,
                    cancel,
                )
            }
            _ => Ok(expr.clone()),
        }
    }
}
