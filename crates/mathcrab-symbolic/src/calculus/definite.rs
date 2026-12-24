//! Definite integrals by the fundamental theorem of calculus, with improper
//! end points taken as limits.
//!
//! An antiderivative from the table may jump inside the interval, and a pole
//! there makes the integral divergent while the end-point difference still
//! looks finite. Every result is therefore compared against the integrand
//! numerically; a mismatch is reported as unsupported.

use std::collections::BTreeSet;

use super::patterns::sign_hint;
use super::{CalculusResult, DIVERGENT_INTEGRAL, IntCtx};
use crate::assume::{AssumptionPredicate, AssumptionSet, Condition, Sign};
use crate::command::{LimitDirection, LimitResult, SolveResult};
use crate::error::{CancelFlag, SymbolicBudget, SymbolicError, checkpoint};
use crate::expr::{BuiltinFunction, Equation, Symbol, SymbolicExpr, SymbolicFunction};
use crate::sampling::{self, Complex};
use crate::solve::SolveModifier;
use crate::util;

/// Points scanned for interior poles.
const SCAN_POINTS: usize = 400;
/// Jumps of an antiderivative added up before giving up.
const MAX_JUMPS: f64 = 100.0;
/// Trial values for free parameters, as `(numerator step, offset)` over 10.
const PARAMETER_SETS: [(i128, i128); 2] = [(7, 13), (4, 6)];

pub(super) fn definite_integral(
    expr: &SymbolicExpr,
    variable: &Symbol,
    lower: &SymbolicExpr,
    upper: &SymbolicExpr,
    (assumptions, budget): (&AssumptionSet, &SymbolicBudget),
    cancel: &dyn CancelFlag,
) -> Result<CalculusResult, SymbolicError> {
    let definite = Definite {
        expr,
        variable,
        lower,
        upper,
        assumptions,
        budget,
        cancel,
    };
    let trials = definite.trials()?;
    if !trials.is_empty() && trials.iter().all(Trial::has_interior_pole) {
        return definite.divergent_at_poles();
    }
    if let Some(result) = definite.gaussian()? {
        return Ok(result);
    }
    if let Some(result) = definite.split_at_absolute_value()? {
        return Ok(result);
    }
    let mut ctx = IntCtx::new(budget, cancel);
    let antiderivative = ctx.integrate(expr, variable, 1)?;
    let jumps = definite.tangent_poles(&antiderivative)?;
    if !jumps.is_empty() {
        let value = definite.sum_between(&antiderivative, &jumps)?;
        if !trials.is_empty() && trials.iter().all(|trial| trial.contradicts(&value)) {
            return Err(unsupported(
                "the antiderivative is not continuous on the integration interval",
            ));
        }
        return Ok(CalculusResult {
            expr: value,
            conditions: ctx.conditions.into_iter().collect(),
        });
    }
    let at_upper = definite.endpoint(&antiderivative, upper, LimitDirection::Left)?;
    let at_lower = definite.endpoint(&antiderivative, lower, LimitDirection::Right)?;
    let value = match (at_upper, at_lower) {
        (LimitResult::Finite(at_upper), LimitResult::Finite(at_lower)) => {
            let value = util::sub(at_upper, at_lower, budget, cancel)?;
            let value = util::tidy(&value, budget, cancel)?;
            if !trials.is_empty() && trials.iter().all(|trial| trial.contradicts(&value)) {
                return Err(unsupported(
                    "the antiderivative is not continuous on the integration interval",
                ));
            }
            value
        }
        (LimitResult::PositiveInfinity, LimitResult::NegativeInfinity)
        | (LimitResult::PositiveInfinity, LimitResult::Finite(_))
        | (LimitResult::Finite(_), LimitResult::NegativeInfinity) => {
            SymbolicExpr::symbol("infinity")
        }
        (LimitResult::NegativeInfinity, LimitResult::PositiveInfinity)
        | (LimitResult::NegativeInfinity, LimitResult::Finite(_))
        | (LimitResult::Finite(_), LimitResult::PositiveInfinity) => {
            util::neg(SymbolicExpr::symbol("infinity"), budget, cancel)?
        }
        _ => return Err(unsupported(DIVERGENT_INTEGRAL)),
    };
    Ok(CalculusResult {
        expr: value,
        conditions: ctx.conditions.into_iter().collect(),
    })
}

/// Cauchy principal value of an integral between constant bounds.
pub(crate) fn principal_value(
    expr: &SymbolicExpr,
    variable: &Symbol,
    (lower, upper): (&SymbolicExpr, &SymbolicExpr),
    (assumptions, budget): (&AssumptionSet, &SymbolicBudget),
    cancel: &dyn CancelFlag,
) -> Result<SymbolicExpr, SymbolicError> {
    let definite = Definite {
        expr,
        variable,
        lower,
        upper,
        assumptions,
        budget,
        cancel,
    };
    let whole_line =
        util::infinity_symbol(lower) == Some(-1) && util::infinity_symbol(upper) == Some(1);
    let has_pole = definite.trials()?.iter().any(Trial::has_interior_pole);
    if !has_pole && !whole_line {
        return Ok(
            definite_integral(expr, variable, lower, upper, (assumptions, budget), cancel)?.expr,
        );
    }
    let (antiderivative, poles) = definite.around_poles()?;
    let mut parts = Vec::with_capacity(poles.len() + 1);
    // Both sides of a pole, and both ends of the real line, move together.
    for pole in &poles {
        let step = util::formula("$f", &[("f", &antiderivative)], budget, cancel)?;
        let side = |source: &str| {
            let at = util::formula(
                source,
                &[
                    ("p", pole),
                    ("e", &SymbolicExpr::Symbol(definite.step_symbol())),
                ],
                budget,
                cancel,
            )?;
            util::substitute_var(&step, variable, &at, budget, cancel)
        };
        let gap = util::sub(side("$p - $e")?, side("$p + $e")?, budget, cancel)?;
        parts.push(definite.approach(&gap, &util::zero(), LimitDirection::Right)?);
    }
    if whole_line {
        let at = |source: &str| {
            let end = util::formula(
                source,
                &[("e", &SymbolicExpr::Symbol(definite.step_symbol()))],
                budget,
                cancel,
            )?;
            util::substitute_var(&antiderivative, variable, &end, budget, cancel)
        };
        let ends = util::sub(at("$e")?, at("-$e")?, budget, cancel)?;
        let infinity = SymbolicExpr::symbol("infinity");
        parts.push(definite.approach(&ends, &infinity, LimitDirection::Left)?);
    } else {
        for (bound, inside, sign) in [
            (upper, LimitDirection::Left, 1),
            (lower, LimitDirection::Right, -1),
        ] {
            let LimitResult::Finite(value) = definite.endpoint(&antiderivative, bound, inside)?
            else {
                return Err(unsupported(DIVERGENT_INTEGRAL));
            };
            parts.push(if sign < 0 {
                util::neg(value, budget, cancel)?
            } else {
                value
            });
        }
    }
    util::tidy(&util::add(parts, budget, cancel)?, budget, cancel)
}

fn unsupported(reason: &str) -> SymbolicError {
    SymbolicError::Unsupported {
        operation: "integrate",
        reason: reason.into(),
    }
}

struct Definite<'a> {
    expr: &'a SymbolicExpr,
    variable: &'a Symbol,
    lower: &'a SymbolicExpr,
    upper: &'a SymbolicExpr,
    assumptions: &'a AssumptionSet,
    budget: &'a SymbolicBudget,
    cancel: &'a dyn CancelFlag,
}

impl Definite<'_> {
    fn step_symbol(&self) -> Symbol {
        Symbol::new("__mc_step")
    }

    /// Finite limit of an expression in [`Self::step_symbol`].
    fn approach(
        &self,
        expr: &SymbolicExpr,
        point: &SymbolicExpr,
        direction: LimitDirection,
    ) -> Result<SymbolicExpr, SymbolicError> {
        let step = self.step_symbol();
        let mut assumptions = self.assumptions.clone();
        assumptions.add_sign(&step, Sign::Positive)?;
        let expr = crate::rewrite::simplify_expression(
            expr,
            &assumptions,
            self.budget,
            false,
            false,
            self.cancel,
        )?
        .expr;
        if !expr.contains_symbol(&step) {
            return Ok(expr);
        }
        match crate::limits::limit_expression(
            &expr,
            &step,
            point,
            direction,
            (&assumptions, self.budget),
            self.cancel,
        )? {
            LimitResult::Finite(value) => Ok(value),
            _ => Err(unsupported(DIVERGENT_INTEGRAL)),
        }
    }

    /// An antiderivative that is real on both sides of every pole, and the
    /// poles of the integrand between the bounds.
    fn around_poles(&self) -> Result<(SymbolicExpr, Vec<SymbolicExpr>), SymbolicError> {
        let (budget, cancel) = (self.budget, self.cancel);
        let mut ctx = IntCtx::new(budget, cancel);
        let antiderivative = real_logarithms(&ctx.integrate(self.expr, self.variable, 1)?);
        let trigonometric = crate::transform::rewrite_expression(
            self.expr,
            crate::transform::RewriteTarget::SinCos,
            budget,
            cancel,
        )?;
        let mut divisors = Vec::new();
        collect_divisors(&trigonometric, self.variable, &mut divisors);
        let mut inside = AssumptionSet::default();
        inside.add_predicate(&AssumptionPredicate::Between {
            symbol: Some(self.variable.clone()),
            lower: self.lower.clone(),
            upper: self.upper.clone(),
        })?;
        let mut context = crate::SymbolicContext::with_assumptions(inside, *budget);
        context.set_units_in_symbolics(false);
        let mut poles = Vec::new();
        for divisor in divisors {
            let equation = Equation {
                lhs: divisor.clone(),
                rhs: util::zero(),
            };
            let result = context.solve_with_modifier(
                &equation,
                self.variable,
                SolveModifier::Fully,
                cancel,
            )?;
            let SolveResult::Solutions { roots, .. } = result else {
                continue;
            };
            let roots = roots.into_iter().map(|root| root.value).collect();
            for pole in context.admissible_solutions(self.variable, roots, cancel)? {
                if sampling::constant_real(&pole).is_none() {
                    return Err(unsupported("the poles depend on a parameter"));
                }
                if !poles.contains(&pole) {
                    poles.push(pole);
                }
            }
        }
        Ok((antiderivative, poles))
    }

    /// An integral over a pole: infinite when the integrand has one sign
    /// there, otherwise without a value.
    fn divergent_at_poles(&self) -> Result<CalculusResult, SymbolicError> {
        let none = || Err(unsupported(DIVERGENT_INTEGRAL));
        let (antiderivative, poles) = match self.around_poles() {
            Ok(found) => found,
            Err(SymbolicError::Cancelled) => return Err(SymbolicError::Cancelled),
            Err(_) => return none(),
        };
        let mut sign = None;
        for pole in &poles {
            for (direction, side) in [(LimitDirection::Left, 1), (LimitDirection::Right, -1)] {
                let limit = crate::limits::limit_expression(
                    &antiderivative,
                    self.variable,
                    pole,
                    direction,
                    (self.assumptions, self.budget),
                    self.cancel,
                );
                let grows = match limit {
                    Ok(LimitResult::PositiveInfinity) => side,
                    Ok(LimitResult::NegativeInfinity) => -side,
                    Ok(LimitResult::Finite(_)) => continue,
                    Err(SymbolicError::Cancelled) => return Err(SymbolicError::Cancelled),
                    _ => return none(),
                };
                if *sign.get_or_insert(grows) != grows {
                    return none();
                }
            }
        }
        let infinity = SymbolicExpr::symbol("infinity");
        let expr = match sign {
            None => return none(),
            Some(1) => infinity,
            Some(_) => util::neg(infinity, self.budget, self.cancel)?,
        };
        Ok(CalculusResult {
            expr,
            conditions: Vec::new(),
        })
    }

    /// Antiderivative at one end, from inside the interval.
    fn endpoint(
        &self,
        antiderivative: &SymbolicExpr,
        bound: &SymbolicExpr,
        inside: LimitDirection,
    ) -> Result<LimitResult, SymbolicError> {
        if util::infinity_symbol(bound).is_none() {
            let direct = util::substitute_var(
                antiderivative,
                self.variable,
                bound,
                self.budget,
                self.cancel,
            );
            match direct {
                // A bound with parameters is taken at face value.
                Ok(value)
                    if !value.symbols().is_empty()
                        || sampling::constant_value(&value).is_some() =>
                {
                    return Ok(LimitResult::Finite(value));
                }
                Err(SymbolicError::Cancelled) => return Err(SymbolicError::Cancelled),
                _ => {}
            }
        }
        // Reversed bounds approach their ends from the other side.
        let reversed = matches!(
            (bound_value(self.lower), bound_value(self.upper)),
            (Some(lower), Some(upper)) if lower > upper
        );
        let direction = match (inside, reversed) {
            (LimitDirection::Left, false) | (LimitDirection::Right, true) => LimitDirection::Left,
            _ => LimitDirection::Right,
        };
        crate::limits::limit_expression(
            antiderivative,
            self.variable,
            bound,
            direction,
            (self.assumptions, self.budget),
            self.cancel,
        )
    }

    /// Poles of the tangents of an antiderivative between the bounds, both
    /// included, in ascending order. An antiderivative in `tan(x/2)` jumps
    /// there although the integrand is smooth.
    fn tangent_poles(
        &self,
        antiderivative: &SymbolicExpr,
    ) -> Result<Vec<SymbolicExpr>, SymbolicError> {
        fn collect<'e>(
            expr: &'e SymbolicExpr,
            variable: &Symbol,
            found: &mut Vec<&'e SymbolicExpr>,
        ) {
            match expr {
                SymbolicExpr::Add(children)
                | SymbolicExpr::Mul(children)
                | SymbolicExpr::Call { args: children, .. } => {
                    if let SymbolicExpr::Call {
                        function: SymbolicFunction::Builtin(BuiltinFunction::Tan),
                        args,
                    } = expr
                        && let [arg] = args.as_slice()
                        && arg.contains_symbol(variable)
                        && !found.contains(&arg)
                    {
                        found.push(arg);
                    }
                    for child in children {
                        collect(child, variable, found);
                    }
                }
                SymbolicExpr::Pow { base, exponent } => {
                    collect(base, variable, found);
                    collect(exponent, variable, found);
                }
                _ => {}
            }
        }
        let (budget, cancel) = (self.budget, self.cancel);
        let (Some(lower), Some(upper)) = (bound_value(self.lower), bound_value(self.upper)) else {
            return Ok(Vec::new());
        };
        let (low, high) = (lower.min(upper), lower.max(upper));
        let mut arguments = Vec::new();
        collect(antiderivative, self.variable, &mut arguments);
        let mut poles: Vec<(f64, SymbolicExpr)> = Vec::new();
        for argument in arguments {
            let Some((slope, offset)) =
                util::split_linear(argument, self.variable, budget, cancel)?
            else {
                continue;
            };
            let (Some(a), Some(b)) = (
                sampling::constant_real(&slope),
                sampling::constant_real(&offset),
            ) else {
                continue;
            };
            // a*x + b = pi*(k + 1/2)
            let turn = |x: f64| (a * x + b) / std::f64::consts::PI - 0.5;
            let (first, last) = (turn(low).min(turn(high)), turn(low).max(turn(high)));
            if last - first > MAX_JUMPS {
                return Err(unsupported("the interval spans too many periods"));
            }
            for k in (first - 1.0e-9).ceil() as i128..=(last + 1.0e-9).floor() as i128 {
                let half_turns = util::rational(2 * k + 1, 2, budget)?;
                let pole = util::formula(
                    "($k*pi - $b)/$a",
                    &[("k", &half_turns), ("a", &slope), ("b", &offset)],
                    budget,
                    cancel,
                )?;
                let pole = util::tidy(&pole, budget, cancel)?;
                let at = (std::f64::consts::PI * (k as f64 + 0.5) - b) / a;
                if poles.iter().all(|(seen, _)| (seen - at).abs() > 1.0e-9) {
                    poles.push((at, pole));
                }
            }
        }
        poles.sort_by(|left, right| left.0.total_cmp(&right.0));
        Ok(poles.into_iter().map(|(_, pole)| pole).collect())
    }

    /// Sum of the differences of `antiderivative` over the pieces between its
    /// jumps.
    fn sum_between(
        &self,
        antiderivative: &SymbolicExpr,
        jumps: &[SymbolicExpr],
    ) -> Result<SymbolicExpr, SymbolicError> {
        let (budget, cancel) = (self.budget, self.cancel);
        let at = |bound: &SymbolicExpr| bound_value(bound).unwrap_or(0.0);
        let reversed = at(self.lower) > at(self.upper);
        let (low, high) = if reversed {
            (self.upper, self.lower)
        } else {
            (self.lower, self.upper)
        };
        let strictly_inside =
            |jump: &&SymbolicExpr| at(jump) - at(low) > 1.0e-9 && at(high) - at(jump) > 1.0e-9;
        let inside: Vec<_> = jumps.iter().filter(strictly_inside).collect();
        let ends = |bounds: Vec<&SymbolicExpr>, direction: LimitDirection| {
            bounds
                .into_iter()
                .map(|bound| {
                    let on_jump = jumps
                        .iter()
                        .any(|jump| (at(jump) - at(bound)).abs() <= 1.0e-9);
                    let value = if on_jump {
                        crate::limits::limit_expression(
                            antiderivative,
                            self.variable,
                            bound,
                            direction,
                            (self.assumptions, budget),
                            cancel,
                        )?
                    } else {
                        LimitResult::Finite(util::substitute_var(
                            antiderivative,
                            self.variable,
                            bound,
                            budget,
                            cancel,
                        )?)
                    };
                    match value {
                        LimitResult::Finite(value) => Ok(value),
                        _ => Err(unsupported(DIVERGENT_INTEGRAL)),
                    }
                })
                .collect::<Result<Vec<_>, _>>()
        };
        let starts = ends(
            std::iter::once(low).chain(inside.iter().copied()).collect(),
            LimitDirection::Right,
        )?;
        let stops = ends(
            inside
                .iter()
                .copied()
                .chain(std::iter::once(high))
                .collect(),
            LimitDirection::Left,
        )?;
        let sum = util::sub(
            util::add(stops, budget, cancel)?,
            util::add(starts, budget, cancel)?,
            budget,
            cancel,
        )?;
        let sum = if reversed {
            util::neg(sum, budget, cancel)?
        } else {
            sum
        };
        util::tidy(&sum, budget, cancel)
    }

    /// Integrate `|a*x + b|` piecewise when its zero is inside the interval.
    fn split_at_absolute_value(&self) -> Result<Option<CalculusResult>, SymbolicError> {
        fn find<'e>(expr: &'e SymbolicExpr, variable: &Symbol) -> Option<&'e SymbolicExpr> {
            match expr {
                SymbolicExpr::Call {
                    function: SymbolicFunction::Builtin(BuiltinFunction::Abs),
                    args,
                } if args.first()?.contains_symbol(variable) => Some(expr),
                SymbolicExpr::Add(children)
                | SymbolicExpr::Mul(children)
                | SymbolicExpr::Call { args: children, .. } => {
                    children.iter().find_map(|child| find(child, variable))
                }
                SymbolicExpr::Pow { base, exponent } => {
                    find(base, variable).or_else(|| find(exponent, variable))
                }
                _ => None,
            }
        }
        let (budget, cancel) = (self.budget, self.cancel);
        let Some(call) = find(self.expr, self.variable) else {
            return Ok(None);
        };
        let SymbolicExpr::Call { args, .. } = call else {
            return Ok(None);
        };
        let Some((slope, offset)) = util::split_linear(&args[0], self.variable, budget, cancel)?
        else {
            return Ok(None);
        };
        let root = util::neg(
            util::div(offset, slope.clone(), budget, cancel)?,
            budget,
            cancel,
        )?;
        let (Some(rising), Some(at), Some(lower), Some(upper)) = (
            sign_hint(&slope),
            sampling::constant_real(&root),
            bound_value(self.lower),
            bound_value(self.upper),
        ) else {
            return Ok(None);
        };
        if lower > upper {
            return Ok(None);
        }
        let piece = |sign: i8, from: &SymbolicExpr, to: &SymbolicExpr| {
            let sign = util::integer(i128::from(sign), budget)?;
            let branch = util::mul(vec![sign, args[0].clone()], budget, cancel)?;
            let expr = util::replace_subexpr(self.expr, call, &branch, budget, cancel)?;
            definite_integral(
                &expr,
                self.variable,
                from,
                to,
                (self.assumptions, budget),
                cancel,
            )
        };
        if at <= lower {
            return piece(rising, self.lower, self.upper).map(Some);
        }
        if at >= upper {
            return piece(-rising, self.lower, self.upper).map(Some);
        }
        let mut result = piece(-rising, self.lower, &root)?;
        let right = piece(rising, &root, self.upper)?;
        let diverges = |expr: &SymbolicExpr| util::infinity_symbol(expr).is_some();
        if diverges(&result.expr) || diverges(&right.expr) {
            return Err(unsupported(DIVERGENT_INTEGRAL));
        }
        result.expr = util::add(vec![result.expr, right.expr], budget, cancel)?;
        result.expr = util::tidy(&result.expr, budget, cancel)?;
        for condition in right.conditions {
            if !result.conditions.contains(&condition) {
                result.conditions.push(condition);
            }
        }
        Ok(Some(result))
    }

    /// `x^m*exp(-a*x^2 + b*x + c)` over the real line or a half line.
    fn gaussian(&self) -> Result<Option<CalculusResult>, SymbolicError> {
        let (budget, cancel) = (self.budget, self.cancel);
        let half_line = match (
            util::infinity_symbol(self.lower),
            util::infinity_symbol(self.upper),
        ) {
            (Some(-1), Some(1)) => false,
            (Some(-1), None) if self.upper.is_zero() => true,
            (None, Some(1)) if self.lower.is_zero() => true,
            _ => return Ok(None),
        };
        let factors = match self.expr {
            SymbolicExpr::Mul(factors) => factors.as_slice(),
            single => std::slice::from_ref(single),
        };
        let mut constants = Vec::new();
        let mut power = 0_i128;
        let mut exponent = None;
        for factor in factors {
            match factor {
                factor if !factor.contains_symbol(self.variable) => constants.push(factor.clone()),
                SymbolicExpr::Symbol(_) => power += 1,
                SymbolicExpr::Pow { base, exponent }
                    if **base == SymbolicExpr::Symbol(self.variable.clone()) =>
                {
                    match exponent.as_ref() {
                        SymbolicExpr::Exact(value) => match value.as_integer() {
                            Some(value @ 1..=16) => power += value,
                            _ => return Ok(None),
                        },
                        _ => return Ok(None),
                    }
                }
                SymbolicExpr::Call {
                    function: SymbolicFunction::Builtin(BuiltinFunction::Exp),
                    args,
                } if args.len() == 1 && exponent.is_none() => exponent = Some(&args[0]),
                _ => return Ok(None),
            }
        }
        let Some(exponent) = exponent else {
            return Ok(None);
        };
        let Some(mut coeffs) = util::polynomial_coeffs(exponent, self.variable, 2, budget, cancel)?
        else {
            return Ok(None);
        };
        let Some(square) = coeffs.remove(&2) else {
            return Ok(None);
        };
        let linear = coeffs.remove(&1).unwrap_or_else(util::zero);
        let offset = coeffs.remove(&0).unwrap_or_else(util::zero);
        if power % 2 != 0 || (!linear.is_zero() && (half_line || power != 0)) {
            return Ok(None);
        }
        let rate = util::neg(square, budget, cancel)?;
        let conditions = match sign_hint(&rate) {
            Some(1) => Vec::new(),
            Some(_) => return Ok(None),
            None => vec![Condition::Positive(rate.clone())],
        };
        // Moments: (m-1)!! / (2 a)^(m/2).
        let double_factorial = (1..power).step_by(2).product::<i128>();
        let double_factorial = util::integer(double_factorial, budget)?;
        let half_power = util::integer(power / 2, budget)?;
        let share = util::rational(1, if half_line { 2 } else { 1 }, budget)?;
        let constant = util::mul(constants, budget, cancel)?;
        let bindings = [
            ("k", &constant),
            ("s", &share),
            ("f", &double_factorial),
            ("m", &half_power),
            ("a", &rate),
            ("b", &linear),
            ("c", &offset),
        ];
        let value = util::formula(
            "$k*$s*$f*sqrt(pi)/(sqrt($a)*(2*$a)^$m)*exp($b^2/(4*$a) + $c)",
            &bindings,
            budget,
            cancel,
        )?;
        Ok(Some(CalculusResult {
            expr: util::tidy(&value, budget, cancel)?,
            conditions,
        }))
    }

    /// Numeric instances of the problem, one per parameter set.
    fn trials(&self) -> Result<Vec<Trial>, SymbolicError> {
        let mut parameters: BTreeSet<Symbol> = self.expr.symbols();
        parameters.remove(self.variable);
        for bound in [self.lower, self.upper] {
            if util::infinity_symbol(bound).is_none() {
                parameters.extend(bound.symbols());
            }
        }
        if parameters.len() > 8 {
            return Ok(Vec::new());
        }
        let sets = if parameters.is_empty() { 1 } else { 2 };
        let mut trials = Vec::new();
        for (step, start) in PARAMETER_SETS.into_iter().take(sets) {
            checkpoint(self.cancel)?;
            let values = parameters
                .iter()
                .enumerate()
                .map(|(index, symbol)| {
                    Ok((
                        symbol.clone(),
                        util::rational(start + step * index as i128, 10, self.budget)?,
                    ))
                })
                .collect::<Result<Vec<_>, SymbolicError>>()?;
            let fix = |expr: &SymbolicExpr| {
                values
                    .iter()
                    .try_fold(expr.clone(), |expr, (symbol, value)| {
                        util::substitute_var(&expr, symbol, value, self.budget, self.cancel)
                    })
            };
            let bounds = (
                bound_value(&fix(self.lower)?),
                bound_value(&fix(self.upper)?),
            );
            let (Some(lower), Some(upper)) = bounds else {
                continue;
            };
            trials.push(Trial {
                expr: match fix(self.expr) {
                    Ok(expr) => expr,
                    Err(SymbolicError::Cancelled) => return Err(SymbolicError::Cancelled),
                    Err(_) => continue,
                },
                variable: self.variable.clone(),
                lower,
                upper,
                parameters: values,
            });
        }
        Ok(trials)
    }
}

fn bound_value(bound: &SymbolicExpr) -> Option<f64> {
    match util::infinity_symbol(bound) {
        Some(sign) => Some(f64::from(sign) * f64::INFINITY),
        None => sampling::constant_real(bound),
    }
}

/// `ln(u)` as `ln(|u|)`, which has the same derivative on both sides of zero.
fn real_logarithms(expr: &SymbolicExpr) -> SymbolicExpr {
    let all = |children: &[SymbolicExpr]| children.iter().map(real_logarithms).collect();
    match expr {
        SymbolicExpr::Add(terms) => SymbolicExpr::Add(all(terms)),
        SymbolicExpr::Mul(factors) => SymbolicExpr::Mul(all(factors)),
        SymbolicExpr::Call {
            function: SymbolicFunction::Builtin(BuiltinFunction::Ln),
            args,
        } if !matches!(
            args.as_slice(),
            [SymbolicExpr::Call {
                function: SymbolicFunction::Builtin(BuiltinFunction::Abs),
                ..
            }]
        ) =>
        {
            SymbolicExpr::Call {
                function: SymbolicFunction::Builtin(BuiltinFunction::Ln),
                args: vec![SymbolicExpr::Call {
                    function: SymbolicFunction::Builtin(BuiltinFunction::Abs),
                    args: args.clone(),
                }],
            }
        }
        _ => expr.clone(),
    }
}

/// Bases of negative powers that contain `variable`.
fn collect_divisors<'e>(
    expr: &'e SymbolicExpr,
    variable: &Symbol,
    found: &mut Vec<&'e SymbolicExpr>,
) {
    match expr {
        SymbolicExpr::Add(children)
        | SymbolicExpr::Mul(children)
        | SymbolicExpr::Call { args: children, .. } => {
            for child in children {
                collect_divisors(child, variable, found);
            }
        }
        SymbolicExpr::Pow { base, exponent } => {
            let divides =
                matches!(exponent.as_ref(), SymbolicExpr::Exact(power) if power.is_negative());
            if divides && base.contains_symbol(variable) && !found.contains(&base.as_ref()) {
                found.push(base);
            }
            collect_divisors(base, variable, found);
        }
        _ => {}
    }
}

struct Trial {
    expr: SymbolicExpr,
    variable: Symbol,
    lower: f64,
    upper: f64,
    parameters: Vec<(Symbol, SymbolicExpr)>,
}

impl Trial {
    fn magnitude(&self, at: f64) -> f64 {
        sampling::sample(&self.expr, &self.variable, Complex::real(at))
            .map_or(f64::INFINITY, Complex::abs)
    }

    /// Map `(0, 1)` onto the interval.
    fn position(&self, t: f64) -> f64 {
        let (low, high) = (self.lower.min(self.upper), self.lower.max(self.upper));
        match (low.is_finite(), high.is_finite()) {
            (true, true) => low + (high - low) * t,
            (true, false) => low + t / (1.0 - t),
            (false, true) => high - (1.0 - t) / t,
            (false, false) => (2.0 * t - 1.0) / (t * (1.0 - t)),
        }
    }

    /// Look for a non-integrable singularity strictly inside the interval by
    /// climbing every local maximum of the magnitude.
    fn has_interior_pole(&self) -> bool {
        let grid: Vec<f64> = (0..SCAN_POINTS)
            .map(|k| (k as f64 + 0.5) / SCAN_POINTS as f64)
            .collect();
        let values: Vec<f64> = grid
            .iter()
            .map(|t| self.magnitude(self.position(*t)))
            .collect();
        for k in 1..SCAN_POINTS - 1 {
            if values[k] < values[k - 1] || values[k] < values[k + 1] {
                continue;
            }
            let (mut low, mut high) = (grid[k - 1], grid[k + 1]);
            for _ in 0..80 {
                let third = (high - low) / 3.0;
                let (left, right) = (low + third, high - third);
                if self.magnitude(self.position(left)) < self.magnitude(self.position(right)) {
                    low = left;
                } else {
                    high = right;
                }
            }
            let peak = self.position(0.5 * (low + high));
            let scale = peak.abs().max(1.0);
            // |x - p|^(-1) grows a hundredfold between these distances.
            for side in [-1.0, 1.0] {
                let near = self.magnitude(peak + side * 1.0e-9 * scale);
                let far = self.magnitude(peak + side * 1.0e-7 * scale);
                if near.is_finite() && near > 1.0e4 && near > 30.0 * far {
                    return true;
                }
            }
        }
        false
    }

    /// Whether quadrature reliably disagrees with `value`.
    fn contradicts(&self, value: &SymbolicExpr) -> bool {
        let budget = SymbolicBudget::default();
        let fixed = self
            .parameters
            .iter()
            .try_fold(value.clone(), |expr, (symbol, at)| {
                util::substitute_var(&expr, symbol, at, &budget, &crate::error::NoCancel)
            });
        let Some(expected) = fixed.ok().as_ref().and_then(sampling::constant_value) else {
            return false;
        };
        let (low, high) = (self.lower.min(self.upper), self.lower.max(self.upper));
        let Some((estimate, error)) = sampling::quadrature(&self.expr, &self.variable, low, high)
        else {
            return false;
        };
        let sign = if self.lower <= self.upper { 1.0 } else { -1.0 };
        let scale = estimate.abs().max(1.0);
        let difference = (estimate.re * sign - expected.re).hypot(estimate.im * sign - expected.im);
        error < 1.0e-6 * scale && difference > 1.0e-4 * scale
    }
}
