//! Discontinuities and extrema of a function of one variable.
//!
//! Candidate points come from the solver. The function's own values next to
//! each candidate then decide what the point is, so a candidate too many does
//! no harm. A bounded interval without a closed form is searched numerically.

use std::collections::BTreeSet;

use crate::assume::AssumptionSet;
use crate::command::{LimitDirection, LimitResult, SolveResult};
use crate::context::SymbolicContext;
use crate::error::{CancelFlag, SymbolicBudget, SymbolicError, checkpoint};
use crate::exact::ExactRational;
use crate::expr::{BuiltinFunction, Equation, Symbol, SymbolicExpr, SymbolicFunction};
use crate::sampling::{self, Complex};
use crate::solve::{SolveModifier, family_parameter, solve_equation};
use crate::util;

/// Points of one function on a bounded interval before the list is no answer.
const MAX_POINTS: usize = 500;
/// Members of a periodic family looked at on each side when the range is open.
const REACH: i128 = 8;
/// Members whose neighbours are all known then.
const WINDOW: usize = 8;
/// Longest pattern of minima and maxima within one family.
const MAX_PATTERN: usize = 4;
/// Steps of the numeric search over a bounded interval.
const SCAN_STEPS: u32 = 4000;
/// Absolute values and signs replaced by their two cases.
const MAX_CASES: usize = 4;

/// Which extrema to look for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Extremum {
    /// Lowest values.
    Minimum,
    /// Highest values.
    Maximum,
}

/// Whether an extremum is compared with its surroundings or with every value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExtremumScope {
    /// Lower or higher than the values next to it.
    Local,
    /// Lowest or highest value on the whole interval.
    Global,
}

/// Where a function is looked at: every value of the variable, or an interval
/// with its two ends included.
pub type AnalysisInterval<'a> = Option<(&'a SymbolicExpr, &'a SymbolicExpr)>;

impl SymbolicContext {
    /// Points where `expr` has no value or jumps.
    ///
    /// Without an interval these are complex numbers. A periodic function then
    /// gives one point of each family, or with `fully` the whole family with
    /// the integer `_n`.
    pub fn discontinuities(
        &self,
        expr: &SymbolicExpr,
        variable: &Symbol,
        interval: AnalysisInterval<'_>,
        fully: bool,
        cancel: &dyn CancelFlag,
    ) -> Result<Vec<SymbolicExpr>, SymbolicError> {
        let analysis = Analysis::new(self, expr, variable, interval, cancel)?;
        let mut found: Vec<SymbolicExpr> = Vec::new();
        if interval.is_none() {
            if fully && analysis.has_half_family(&analysis.expr) {
                return Err(invalid(
                    "the discontinuities go on in one direction only; give an interval",
                ));
            }
            for value in analysis.breaks(if fully {
                SolveModifier::Fully
            } else {
                SolveModifier::Default
            })? {
                let value = if fully {
                    value
                } else {
                    analysis.put(&value, &family_parameter(), &util::zero())?
                };
                if !found.contains(&value) {
                    found.push(value);
                }
            }
            return Ok(found);
        }
        let points = analysis.break_points()?;
        if analysis.is_bounded() {
            return Ok(sorted(points.iter().flat_map(|point| &point.members))
                .into_iter()
                .map(|member| member.expr)
                .collect());
        }
        for point in &points {
            let whole = fully && point.is_family;
            let value = match point.base(|_| true) {
                Some(_) if whole => point.expr.clone(),
                Some(base) => base.expr.clone(),
                None => continue,
            };
            if !found.contains(&value) {
                found.push(value);
            }
        }
        Ok(found)
    }

    /// Extrema of a real function, as pairs of a point and the value there,
    /// in ascending order.
    ///
    /// A global extremum that is only approached has the limit as its value.
    /// A constant has the variable itself as the point.
    pub fn extrema(
        &self,
        expr: &SymbolicExpr,
        variable: &Symbol,
        interval: AnalysisInterval<'_>,
        (kind, scope): (Extremum, ExtremumScope),
        fully: bool,
        cancel: &dyn CancelFlag,
    ) -> Result<Vec<(SymbolicExpr, SymbolicExpr)>, SymbolicError> {
        let analysis = Analysis::new(self, expr, variable, interval, cancel)?;
        if util::is_free_of(&analysis.expr, variable) {
            return Ok(vec![(
                SymbolicExpr::Symbol(variable.clone()),
                analysis.expr.clone(),
            )]);
        }
        let mut others = analysis.expr.symbols();
        others.remove(variable);
        if let Some(other) = others.first() {
            return Err(invalid(format!(
                "the extrema need a value for {other}: only {variable} may be unknown"
            )));
        }
        let shape = analysis.shape()?;
        match scope {
            ExtremumScope::Local => analysis.local(&shape, kind, fully),
            ExtremumScope::Global => analysis.global(&shape, kind, fully),
        }
    }
}

fn invalid(message: impl Into<String>) -> SymbolicError {
    SymbolicError::InvalidInput {
        message: message.into(),
    }
}

/// One place on the real line.
#[derive(Debug, Clone)]
struct Member {
    index: i128,
    at: f64,
    expr: SymbolicExpr,
}

/// A solution of the solver with its real places in the interval.
#[derive(Debug, Clone)]
struct Point {
    expr: SymbolicExpr,
    is_family: bool,
    /// The function may jump or have no value here.
    is_break: bool,
    members: Vec<Member>,
}

impl Point {
    /// The first member from zero on, or else the one closest to it.
    fn base(&self, keep: impl Fn(&Member) -> bool) -> Option<&Member> {
        let kept = || self.members.iter().filter(|member| keep(member));
        kept()
            .filter(|member| member.at >= 0.0)
            .min_by(|a, b| a.at.total_cmp(&b.at))
            .or_else(|| kept().max_by(|a, b| a.at.total_cmp(&b.at)))
    }
}

fn sorted<'a>(members: impl Iterator<Item = &'a Member>) -> Vec<Member> {
    let mut members: Vec<Member> = members.cloned().collect();
    members.sort_by(|a, b| a.at.total_cmp(&b.at));
    members.dedup_by(|a, b| same_place(a.at, b.at));
    members
}

fn same_place(a: f64, b: f64) -> bool {
    a == b
        || a.is_finite() && b.is_finite() && (a - b).abs() <= 1.0e-9 * a.abs().max(b.abs()).max(1.0)
}

/// Whether `a` is above `b` by more than rounding.
fn above(a: f64, b: f64) -> bool {
    a > b && (a - b).abs() > 1.0e-12 * a.abs().max(b.abs()).min(f64::MAX)
}

/// Everything about a function that its extrema follow from.
struct Shape {
    points: Vec<Point>,
    /// Places of all members, ascending, with whether one of them is a break.
    places: Vec<(f64, bool)>,
}

struct Analysis<'a> {
    context: &'a SymbolicContext,
    budget: &'a SymbolicBudget,
    cancel: &'a dyn CancelFlag,
    expr: SymbolicExpr,
    variable: &'a Symbol,
    /// Ends of the interval, infinite where it is open.
    low: f64,
    high: f64,
    ends: [Option<SymbolicExpr>; 2],
}

impl<'a> Analysis<'a> {
    fn new(
        context: &'a SymbolicContext,
        expr: &SymbolicExpr,
        variable: &'a Symbol,
        interval: AnalysisInterval<'_>,
        cancel: &'a dyn CancelFlag,
    ) -> Result<Self, SymbolicError> {
        let budget = context.limits();
        let mut analysis = Self {
            context,
            budget,
            cancel,
            expr: util::normalize(expr, budget, cancel)?,
            variable,
            low: f64::NEG_INFINITY,
            high: f64::INFINITY,
            ends: [None, None],
        };
        let Some((low, high)) = interval else {
            return Ok(analysis);
        };
        let place = |end: &SymbolicExpr| -> Result<(f64, Option<SymbolicExpr>), SymbolicError> {
            let end = util::normalize(end, budget, cancel)?;
            if let Some(sign) = util::infinity_symbol(&end) {
                return Ok((f64::INFINITY.copysign(f64::from(sign)), None));
            }
            let at = sampling::constant_real(&end)
                .ok_or_else(|| invalid("the ends of the interval must be real numbers"))?;
            Ok((at, Some(end)))
        };
        let (low, high) = (place(low)?, place(high)?);
        if low.0 >= high.0 {
            return Err(invalid("the interval must begin below its end"));
        }
        analysis.low = low.0;
        analysis.high = high.0;
        analysis.ends = [low.1, high.1];
        Ok(analysis)
    }

    fn is_bounded(&self) -> bool {
        self.low.is_finite() && self.high.is_finite()
    }

    /// Whether a place is in the interval; its ends are.
    fn contains(&self, at: f64) -> bool {
        (at >= self.low || same_place(at, self.low))
            && (at <= self.high || same_place(at, self.high))
    }

    fn put(
        &self,
        expr: &SymbolicExpr,
        name: &Symbol,
        value: &SymbolicExpr,
    ) -> Result<SymbolicExpr, SymbolicError> {
        if util::is_free_of(expr, name) {
            return Ok(expr.clone());
        }
        let value = util::substitute_var(expr, name, value, self.budget, self.cancel)?;
        util::tidy_or_keep(value, self.budget, self.cancel)
    }

    /// Real value of `expr` at a place.
    fn sample(&self, expr: &SymbolicExpr, at: f64) -> Option<f64> {
        let value = sampling::sample(expr, self.variable, Complex::real(at))?;
        (value.im.abs() <= 1.0e-9 * value.re.abs().max(1.0)).then_some(value.re)
    }

    fn value_at(&self, at: f64) -> Option<f64> {
        self.sample(&self.expr, at)
    }

    /// Value at a point. A pole at a place such as `π/2`, which is rounded,
    /// has a huge value instead of none.
    fn value_on(&self, at: f64, is_break: bool) -> Option<f64> {
        self.value_at(at)
            .filter(|value| !is_break || value.abs() < 1.0e12)
    }

    /// Solutions of `expr = target`.
    fn roots(
        &self,
        expr: &SymbolicExpr,
        target: SymbolicExpr,
        modifier: SolveModifier,
    ) -> Result<Vec<SymbolicExpr>, SymbolicError> {
        let equation = Equation {
            lhs: expr.clone(),
            rhs: target,
        };
        let solved =
            |modifier| solve_equation(&equation, self.variable, modifier, self.budget, self.cancel);
        let result = match solved(modifier) {
            Err(error) if modifier == SolveModifier::Fully && error != SymbolicError::Cancelled => {
                solved(SolveModifier::Default)?
            }
            other => other?,
        };
        match result {
            SolveResult::Solutions {
                residual: Some(_), ..
            } => Err(no_closed_form()),
            SolveResult::Solutions { roots, .. } => {
                Ok(roots.into_iter().map(|root| root.value).collect())
            }
            SolveResult::NoSolution => Ok(Vec::new()),
            SolveResult::Identity { .. } => Err(invalid("the function has no value anywhere")),
        }
    }

    /// Points where the function has no value or jumps.
    fn breaks(&self, modifier: SolveModifier) -> Result<Vec<SymbolicExpr>, SymbolicError> {
        let mut found = Vec::new();
        for (expr, target) in self.break_conditions(&self.expr)? {
            for root in self.roots(&expr, target, modifier)? {
                let root = util::tidy_or_keep(root, self.budget, self.cancel)?;
                if !found.contains(&root) {
                    found.push(root);
                }
            }
        }
        Ok(found)
    }

    /// [`breaks`](Self::breaks) for real numbers; numeric ones where a
    /// bounded interval has no closed form.
    fn breaks_in_interval(&self) -> Result<Vec<SymbolicExpr>, SymbolicError> {
        let mut found = Vec::new();
        for (expr, target) in self.break_conditions(&self.expr)? {
            for root in self.roots_in_interval(&expr, target)? {
                if !found.contains(&root) {
                    found.push(root);
                }
            }
        }
        Ok(found)
    }

    /// The real places of [`breaks_in_interval`](Self::breaks_in_interval).
    fn break_points(&self) -> Result<Vec<Point>, SymbolicError> {
        let mut points = self.points(self.breaks_in_interval()?)?;
        if self.has_half_family(&self.expr) {
            for point in &mut points {
                point.members.retain(|member| !self.is_smooth_at(member.at));
            }
        }
        Ok(points)
    }

    fn roots_in_interval(
        &self,
        expr: &SymbolicExpr,
        target: SymbolicExpr,
    ) -> Result<Vec<SymbolicExpr>, SymbolicError> {
        let solved = self.roots(expr, target.clone(), SolveModifier::Fully);
        match solved {
            Err(SymbolicError::Cancelled) => Err(SymbolicError::Cancelled),
            Err(_) if self.is_bounded() && util::is_free_of(&target, &family_parameter()) => {
                let difference = util::sub(expr.clone(), target, self.budget, self.cancel)?;
                self.scan(&difference)
            }
            other => other,
        }
    }

    /// Equations whose solutions are the points where `expr` has no value or
    /// jumps. Functions of a complex number are taken as continuous across
    /// their branch cuts.
    fn break_conditions(
        &self,
        expr: &SymbolicExpr,
    ) -> Result<Vec<(SymbolicExpr, SymbolicExpr)>, SymbolicError> {
        let mut conditions = Vec::new();
        self.collect_breaks(expr, &mut conditions)?;
        Ok(conditions)
    }

    fn collect_breaks(
        &self,
        expr: &SymbolicExpr,
        conditions: &mut Vec<(SymbolicExpr, SymbolicExpr)>,
    ) -> Result<(), SymbolicError> {
        checkpoint(self.cancel)?;
        if util::is_free_of(expr, self.variable) {
            return Ok(());
        }
        let mut push = |expr: SymbolicExpr, target: SymbolicExpr| {
            let condition = (expr, target);
            if !util::is_free_of(&condition.0, self.variable) && !conditions.contains(&condition) {
                conditions.push(condition);
            }
        };
        let number = |value: i128| util::integer(value, self.budget);
        let family = || SymbolicExpr::Symbol(family_parameter());
        match expr {
            SymbolicExpr::Pow { base, exponent } => {
                let entire = matches!(&**exponent, SymbolicExpr::Exact(power) if !power.is_negative())
                    || util::is_free_of(base, self.variable);
                if !entire {
                    push((**base).clone(), util::zero());
                }
            }
            SymbolicExpr::Call { function, args } => {
                let argument = || args[0].clone();
                let of = |function, argument| {
                    util::builtin(function, vec![argument], self.budget, self.cancel)
                };
                use BuiltinFunction as F;
                match function {
                    SymbolicFunction::Builtin(builtin) => match builtin {
                        F::Tan | F::Sec => push(of(F::Cos, argument())?, util::zero()),
                        F::Cot | F::Csc => push(of(F::Sin, argument())?, util::zero()),
                        F::Tanh => push(of(F::Cosh, argument())?, util::zero()),
                        F::Ln | F::Log10 | F::Log2 | F::Sign | F::Heaviside | F::Dirac => {
                            push(args[args.len() - 1].clone(), util::zero());
                        }
                        F::Atanh => {
                            push(argument(), number(1)?);
                            push(argument(), number(-1)?);
                        }
                        F::Floor | F::Ceil => push(argument(), family()),
                        F::Atan2 | F::Kronecker => {
                            return Err(invalid(format!(
                                "the discontinuities of {} are not known",
                                builtin.name()
                            )));
                        }
                        _ => {}
                    },
                    SymbolicFunction::Named(name) => {
                        let last = || args[args.len() - 1].clone();
                        match name.as_str() {
                            // Poles at 0, -1, -2, …
                            "Γ" | "lnΓ" | "Psi" => push(last(), family()),
                            "factorial" => push(
                                util::add(vec![last(), util::one()], self.budget, self.cancel)?,
                                family(),
                            ),
                            "Zeta" => push(last(), number(1)?),
                            "li" | "Li" => {
                                push(last(), number(1)?);
                                push(last(), number(0)?);
                            }
                            "Ei" | "Ci" | "Chi" | "Y0" | "Y1" | "Yn" | "K0" | "K1" | "Kn"
                            | "H1" | "H2" => push(last(), number(0)?),
                            "ellipticK" => push(last(), number(1)?),
                            "erf" | "erfc" | "Si" | "Shi" | "FresnelC" | "FresnelS" | "J0"
                            | "J1" | "Jn" | "I0" | "I1" | "In" | "LambertW" => {}
                            other => {
                                return Err(invalid(format!(
                                    "the discontinuities of {other} are not known"
                                )));
                            }
                        }
                    }
                }
            }
            _ => {}
        }
        let children: &[SymbolicExpr] = match expr {
            SymbolicExpr::Add(children)
            | SymbolicExpr::Mul(children)
            | SymbolicExpr::Call { args: children, .. } => children,
            SymbolicExpr::Pow { base, exponent } => {
                self.collect_breaks(base, conditions)?;
                return self.collect_breaks(exponent, conditions);
            }
            SymbolicExpr::Quantity { magnitude, .. } => {
                return self.collect_breaks(magnitude, conditions);
            }
            _ => &[],
        };
        children
            .iter()
            .try_for_each(|child| self.collect_breaks(child, conditions))
    }

    /// Real places of the solutions in the interval. An open range gives the
    /// members of a family around zero, or from its end on.
    fn points(&self, solutions: Vec<SymbolicExpr>) -> Result<Vec<Point>, SymbolicError> {
        let family = family_parameter();
        let mut points = Vec::new();
        for expr in solutions {
            checkpoint(self.cancel)?;
            let is_family = expr.contains_symbol(&family);
            let indices = if is_family {
                self.indices(&expr)?
            } else {
                vec![0]
            };
            let mut members = Vec::new();
            for index in indices {
                let member = if is_family {
                    self.put(&expr, &family, &util::integer(index, self.budget)?)?
                } else {
                    expr.clone()
                };
                let at = match sampling::constant_real(&member) {
                    Some(at) => at,
                    None if member.symbols().is_empty() => continue,
                    None => {
                        return Err(invalid(
                            "the points in the interval depend on another variable",
                        ));
                    }
                };
                if self.contains(at) {
                    members.push(Member {
                        index,
                        at,
                        expr: member,
                    });
                }
            }
            if members.len() > MAX_POINTS {
                return Err(too_many());
            }
            points.push(Point {
                expr,
                is_family,
                is_break: false,
                members,
            });
        }
        Ok(points)
    }

    /// Whether a function in `expr` has poles at `0, -1, -2, …` only.
    fn has_half_family(&self, expr: &SymbolicExpr) -> bool {
        if util::is_free_of(expr, self.variable) {
            return false;
        }
        match expr {
            SymbolicExpr::Add(children) | SymbolicExpr::Mul(children) => {
                children.iter().any(|child| self.has_half_family(child))
            }
            SymbolicExpr::Pow { base, exponent } => {
                self.has_half_family(base) || self.has_half_family(exponent)
            }
            SymbolicExpr::Call { function, args } => {
                matches!(function, SymbolicFunction::Named(name)
                    if matches!(name.as_str(), "Γ" | "lnΓ" | "Psi" | "factorial"))
                    || args.iter().any(|arg| self.has_half_family(arg))
            }
            _ => false,
        }
    }

    /// Whether the function runs smoothly through a place, which happens to
    /// members of a family such as the positive integers for `Γ`.
    fn is_smooth_at(&self, at: f64) -> bool {
        let step = 1.0e-6 * at.abs().max(1.0);
        let (Some(before), Some(value), Some(after)) = (
            self.value_at(at - step),
            self.value_at(at),
            self.value_at(at + step),
        ) else {
            return false;
        };
        let slack = 1.0e-3 * value.abs().max(1.0);
        (before - value).abs() <= slack && (after - value).abs() <= slack
    }

    /// Values of `_n` that can lie in the interval.
    fn indices(&self, expr: &SymbolicExpr) -> Result<Vec<i128>, SymbolicError> {
        let linear = util::split_linear(expr, &family_parameter(), self.budget, self.cancel)?
            .and_then(|(step, start)| {
                Some((
                    sampling::constant_real(&step)?,
                    sampling::constant_real(&start)?,
                ))
            });
        let Some((step, start)) = linear else {
            return Ok((-REACH..=REACH).collect());
        };
        let turns = [(self.low - start) / step, (self.high - start) / step];
        let (first, last) = (
            (turns[0].min(turns[1]) - 1.0e-9).ceil(),
            (turns[0].max(turns[1]) + 1.0e-9).floor(),
        );
        let (first, last) = match (first.is_finite(), last.is_finite()) {
            (true, true) => (first as i128, last as i128),
            (true, false) => (first as i128, first as i128 + 2 * REACH),
            (false, true) => (last as i128 - 2 * REACH, last as i128),
            (false, false) => (-REACH, REACH),
        };
        if last - first >= MAX_POINTS as i128 {
            return Err(too_many());
        }
        Ok((first..=last).collect())
    }

    /// Zeros of a real function on a bounded interval, found numerically.
    fn scan(&self, expr: &SymbolicExpr) -> Result<Vec<SymbolicExpr>, SymbolicError> {
        if expr.symbols().iter().any(|name| name != self.variable) {
            return Err(no_closed_form());
        }
        let step = (self.high - self.low) / f64::from(SCAN_STEPS);
        let mut zeros = Vec::new();
        let mut last: Option<(f64, f64)> = None;
        for index in 0..=SCAN_STEPS {
            if index % 256 == 0 {
                checkpoint(self.cancel)?;
            }
            let at = self.low + step * f64::from(index);
            let Some(value) = self.sample(expr, at) else {
                last = None;
                continue;
            };
            if value == 0.0 {
                zeros.push(at);
                last = None;
                continue;
            }
            if let Some((from, before)) = last
                && before.signum() != value.signum()
                && let Some(zero) = self.bisect(expr, (from, before), at)
            {
                zeros.push(zero);
            }
            last = Some((at, value));
        }
        if zeros.len() > MAX_POINTS {
            return Err(too_many());
        }
        zeros
            .into_iter()
            .map(|zero| SymbolicExpr::approx(if zero == 0.0 { 0.0 } else { zero }))
            .collect()
    }

    /// The zero between two places with values of different sign, or `None`
    /// at a pole.
    fn bisect(&self, expr: &SymbolicExpr, from: (f64, f64), to: f64) -> Option<f64> {
        let (mut low, value) = from;
        let mut high = to;
        let largest = value.abs().max(self.sample(expr, to)?.abs());
        for _ in 0..100 {
            let middle = low + (high - low) / 2.0;
            if middle <= low || middle >= high {
                break;
            }
            let at = self.sample(expr, middle)?;
            if at == 0.0 {
                return Some(middle);
            }
            if at.signum() == value.signum() {
                low = middle;
            } else {
                high = middle;
            }
        }
        (self.sample(expr, low)?.abs() <= largest).then_some(low)
    }

    /// Absolute values, signs and steps in `expr`.
    fn case_atoms(&self, expr: &SymbolicExpr, atoms: &mut BTreeSet<SymbolicExpr>) {
        if util::is_free_of(expr, self.variable) {
            return;
        }
        match expr {
            SymbolicExpr::Add(children) | SymbolicExpr::Mul(children) => {
                children
                    .iter()
                    .for_each(|child| self.case_atoms(child, atoms));
            }
            SymbolicExpr::Pow { base, exponent } => {
                self.case_atoms(base, atoms);
                self.case_atoms(exponent, atoms);
            }
            SymbolicExpr::Call { function, args } => {
                args.iter().for_each(|arg| self.case_atoms(arg, atoms));
                if let SymbolicFunction::Builtin(
                    BuiltinFunction::Abs | BuiltinFunction::Sign | BuiltinFunction::Heaviside,
                ) = function
                {
                    atoms.insert(expr.clone());
                }
            }
            _ => {}
        }
    }

    /// `expr` with an absolute value, sign or step for one sign of its
    /// argument.
    fn with_case(
        &self,
        expr: &SymbolicExpr,
        atom: &SymbolicExpr,
        positive: bool,
    ) -> Result<SymbolicExpr, SymbolicError> {
        let SymbolicExpr::Call { function, args } = atom else {
            return Ok(expr.clone());
        };
        let value = match function {
            SymbolicFunction::Builtin(BuiltinFunction::Abs) if positive => args[0].clone(),
            SymbolicFunction::Builtin(BuiltinFunction::Abs) => {
                util::neg(args[0].clone(), self.budget, self.cancel)?
            }
            SymbolicFunction::Builtin(BuiltinFunction::Heaviside) if !positive => util::zero(),
            _ if positive => util::one(),
            _ => util::integer(-1, self.budget)?,
        };
        util::replace_subexpr(expr, atom, &value, self.budget, self.cancel)
    }

    /// Points where the slope is zero or not defined.
    fn critical_points(&self) -> Result<Vec<SymbolicExpr>, SymbolicError> {
        let mut atoms = BTreeSet::new();
        self.case_atoms(&self.expr, &mut atoms);
        if atoms.len() > MAX_CASES {
            return Err(no_closed_form());
        }
        let mut cases = vec![self.expr.clone()];
        let mut found = Vec::new();
        for atom in &atoms {
            if let SymbolicExpr::Call { args, .. } = atom {
                found.extend(self.roots_in_interval(&args[0], util::zero())?);
            }
            let mut split = Vec::with_capacity(2 * cases.len());
            for case in &cases {
                split.push(self.with_case(case, atom, true)?);
                split.push(self.with_case(case, atom, false)?);
            }
            cases = split;
        }
        for case in cases {
            if util::is_free_of(&case, self.variable) {
                continue;
            }
            for bound in self.domain_bounds(&case)? {
                found.extend(self.roots_in_interval(&bound.0, bound.1)?);
            }
            let slope = self
                .context
                .differentiate(&case, self.variable, 1, self.cancel)?;
            let slope = util::tidy_or_keep(slope, self.budget, self.cancel)?;
            if !util::is_free_of(&slope, self.variable) {
                found.extend(self.roots_in_interval(&slope, util::zero())?);
            }
        }
        Ok(found)
    }

    /// Equations for the places where a root or an inverse function begins or
    /// has a corner.
    fn domain_bounds(
        &self,
        expr: &SymbolicExpr,
    ) -> Result<Vec<(SymbolicExpr, SymbolicExpr)>, SymbolicError> {
        let mut bounds = Vec::new();
        let mut open = vec![expr];
        while let Some(expr) = open.pop() {
            if util::is_free_of(expr, self.variable) {
                continue;
            }
            match expr {
                SymbolicExpr::Add(children) | SymbolicExpr::Mul(children) => open.extend(children),
                SymbolicExpr::Pow { base, exponent } => {
                    let whole =
                        matches!(&**exponent, SymbolicExpr::Exact(power) if power.is_integer());
                    if !whole && !util::is_free_of(base, self.variable) {
                        bounds.push(((**base).clone(), util::zero()));
                    }
                    open.extend([&**base, &**exponent]);
                }
                SymbolicExpr::Call { function, args } => {
                    let mut at = |value: i128| -> Result<(), SymbolicError> {
                        bounds.push((args[0].clone(), util::integer(value, self.budget)?));
                        Ok(())
                    };
                    match function {
                        SymbolicFunction::Builtin(
                            BuiltinFunction::Asin | BuiltinFunction::Acos,
                        ) => {
                            at(1)?;
                            at(-1)?;
                        }
                        SymbolicFunction::Builtin(BuiltinFunction::Acosh) => at(1)?,
                        SymbolicFunction::Builtin(
                            BuiltinFunction::Sqrt | BuiltinFunction::Cbrt,
                        ) => {
                            at(0)?;
                        }
                        _ => {}
                    }
                    open.extend(args);
                }
                _ => {}
            }
        }
        Ok(bounds)
    }

    fn shape(&self) -> Result<Shape, SymbolicError> {
        let breaks = self.break_points()?;
        let solved = self
            .critical_points()
            .and_then(|critical| self.points(critical));
        let shape = match solved {
            Err(SymbolicError::Cancelled) => return Err(SymbolicError::Cancelled),
            Err(SymbolicError::Unsupported { .. }) if !self.is_bounded() => {
                return Err(no_closed_form());
            }
            Err(error) if !self.is_bounded() => return Err(error),
            Err(_) => None,
            Ok(points) => Some(self.assemble(breaks.clone(), points)),
        };
        if let Some(shape) = shape
            && self.is_complete(&shape)
        {
            return Ok(shape);
        }
        if !self.is_bounded() {
            return Err(no_closed_form());
        }
        let slope = self
            .context
            .differentiate(&self.expr, self.variable, 1, self.cancel)?;
        let mut zeros = self.scan(&slope)?;
        let mut atoms = BTreeSet::new();
        self.case_atoms(&self.expr, &mut atoms);
        for atom in &atoms {
            if let SymbolicExpr::Call { args, .. } = atom {
                zeros.extend(self.roots_in_interval(&args[0], util::zero())?);
            }
        }
        for (expr, target) in self.domain_bounds(&self.expr)? {
            zeros.extend(self.roots_in_interval(&expr, target)?);
        }
        Ok(self.assemble(breaks, self.points(zeros)?))
    }

    fn assemble(&self, breaks: Vec<Point>, critical: Vec<Point>) -> Shape {
        let breaks = breaks.into_iter().map(|point| Point {
            is_break: true,
            ..point
        });
        let mut points: Vec<Point> = Vec::new();
        for mut point in breaks.chain(critical) {
            // A place found twice belongs to its first point.
            let known: Vec<f64> = points
                .iter()
                .flat_map(|point| point.members.iter().map(|member| member.at))
                .collect();
            point
                .members
                .retain(|member| !known.iter().any(|at| same_place(*at, member.at)));
            if !point.members.is_empty() {
                points.push(point);
            }
        }
        let mut places: Vec<(f64, bool)> = points
            .iter()
            .flat_map(|point| {
                point
                    .members
                    .iter()
                    .map(|member| (member.at, point.is_break))
            })
            .collect();
        places.sort_by(|a, b| a.0.total_cmp(&b.0));
        Shape { points, places }
    }

    /// Whether the function only rises or only falls between two neighbouring
    /// places, which it does unless the solver missed a point.
    fn is_complete(&self, shape: &Shape) -> bool {
        let has_family = shape.points.iter().any(|point| point.is_family);
        let mut edges = vec![self.low];
        edges.extend(shape.places.iter().map(|place| place.0));
        edges.push(self.high);
        edges.windows(2).all(|edge| {
            let places: Vec<f64> = match (edge[0].is_finite(), edge[1].is_finite()) {
                (true, true) => (1..16)
                    .map(|part| edge[0] + (edge[1] - edge[0]) * f64::from(part) / 16.0)
                    .collect(),
                _ if has_family => return true,
                (true, false) => (-4..8).map(|power| edge[0] + 2_f64.powi(power)).collect(),
                (false, true) => (-4..8)
                    .rev()
                    .map(|power| edge[1] - 2_f64.powi(power))
                    .collect(),
                (false, false) => (-40..=40)
                    .map(|part| (f64::from(part) / 10.0).sinh())
                    .collect(),
            };
            let values: Vec<f64> = places
                .into_iter()
                .filter_map(|place| self.value_at(place))
                .collect();
            let steps = || values.windows(2);
            let largest = values
                .iter()
                .fold(0.0_f64, |most, value| most.max(value.abs()));
            let slack = 1.0e-10 * largest.max(f64::MIN_POSITIVE);
            steps().all(|pair| pair[1] >= pair[0] - slack)
                || steps().all(|pair| pair[1] <= pair[0] + slack)
        })
    }

    /// What the function does at a place, compared with the values beside it.
    fn kind_at(&self, shape: &Shape, at: f64) -> Option<Extremum> {
        let index = shape
            .places
            .iter()
            .position(|place| same_place(place.0, at))?;
        let is_break = shape.places[index].1;
        let value = self.value_on(at, is_break)?;
        let reach = |edge: f64| {
            let width = if edge.is_finite() {
                (edge - at).abs() / 2.0
            } else {
                at.abs().max(1.0) / 2.0
            };
            if is_break { width * 1.0e-7 } else { width }
        };
        let before = index
            .checked_sub(1)
            .map_or(self.low, |index| shape.places[index].0);
        let after = shape
            .places
            .get(index + 1)
            .map_or(self.high, |place| place.0);
        let left = (!same_place(at, self.low))
            .then(|| self.value_at(at - reach(before)))
            .flatten();
        let right = (!same_place(at, self.high))
            .then(|| self.value_at(at + reach(after)))
            .flatten();
        let mut beside = [left, right].into_iter().flatten().peekable();
        beside.peek()?;
        let beside: Vec<f64> = beside.collect();
        if beside.iter().all(|next| above(*next, value)) {
            Some(Extremum::Minimum)
        } else if beside.iter().all(|next| above(value, *next)) {
            Some(Extremum::Maximum)
        } else {
            None
        }
    }

    /// A row for the function at a point.
    fn row(&self, at: SymbolicExpr) -> Result<(SymbolicExpr, SymbolicExpr), SymbolicError> {
        let value = self.put(&self.expr, self.variable, &at)?;
        let value = match self.context.simplify(&value, self.cancel) {
            Ok(simplified) => simplified.expr,
            Err(SymbolicError::Cancelled) => return Err(SymbolicError::Cancelled),
            Err(_) => value,
        };
        // A decimal point has a decimal value.
        let value = if has_decimal(&at) {
            self.context.float(&value, None, self.cancel)?
        } else {
            value
        };
        Ok((at, value))
    }

    /// Members of a family that share what the function does there: the first
    /// one and how often the pattern repeats.
    fn classes<'p>(
        &self,
        shape: &Shape,
        point: &'p Point,
        wanted: Option<Extremum>,
    ) -> Vec<(&'p Member, usize)> {
        let members = &point.members;
        let around = members.len().saturating_sub(WINDOW) / 2;
        let from = if self.low.is_finite() {
            // Members come in the order of `_n`, which may run downwards.
            let rising = members.first().map(|m| m.at) <= members.last().map(|m| m.at);
            if rising {
                0
            } else {
                members.len().saturating_sub(WINDOW)
            }
        } else if self.high.is_finite() {
            let rising = members.first().map(|m| m.at) <= members.last().map(|m| m.at);
            if rising {
                members.len().saturating_sub(WINDOW)
            } else {
                0
            }
        } else {
            around
        };
        let window = &members[from..members.len().min(from + WINDOW)];
        let kinds: Vec<_> = window
            .iter()
            .map(|member| self.kind_at(shape, member.at))
            .collect();
        let pattern = (1..=MAX_PATTERN)
            .find(|length| {
                kinds
                    .iter()
                    .zip(&kinds[(*length).min(kinds.len())..])
                    .all(|(a, b)| a == b)
            })
            .unwrap_or(1);
        (0..pattern.min(window.len()))
            .filter(|index| wanted.is_none() || kinds[*index] == wanted)
            .filter_map(|index| {
                let class = Point {
                    members: window
                        .iter()
                        .skip(index)
                        .step_by(pattern)
                        .cloned()
                        .collect(),
                    ..point.clone()
                };
                let base = class.base(|_| true)?.index;
                let base = members.iter().find(|member| member.index == base)?;
                Some((base, pattern))
            })
            .collect()
    }

    /// The members `pattern` apart, starting with `base`, as a family.
    fn sub_family(
        &self,
        point: &Point,
        base: &Member,
        pattern: usize,
    ) -> Result<SymbolicExpr, SymbolicError> {
        let family = SymbolicExpr::Symbol(family_parameter());
        let index = util::add(
            vec![
                util::mul(
                    vec![util::integer(pattern as i128, self.budget)?, family],
                    self.budget,
                    self.cancel,
                )?,
                util::integer(base.index, self.budget)?,
            ],
            self.budget,
            self.cancel,
        )?;
        self.put(&point.expr, &family_parameter(), &index)
    }

    fn local(
        &self,
        shape: &Shape,
        wanted: Extremum,
        fully: bool,
    ) -> Result<Vec<(SymbolicExpr, SymbolicExpr)>, SymbolicError> {
        let mut rows: Vec<(f64, (SymbolicExpr, SymbolicExpr))> = Vec::new();
        for point in &shape.points {
            if self.is_bounded() || !point.is_family {
                for member in &point.members {
                    if self.kind_at(shape, member.at) == Some(wanted) {
                        rows.push((member.at, self.row(member.expr.clone())?));
                    }
                }
                continue;
            }
            for (base, pattern) in self.classes(shape, point, Some(wanted)) {
                rows.push((base.at, self.class_row(point, base, pattern, fully)?));
            }
        }
        rows.sort_by(|a, b| a.0.total_cmp(&b.0));
        Ok(rows.into_iter().map(|row| row.1).collect())
    }

    fn class_row(
        &self,
        point: &Point,
        base: &Member,
        pattern: usize,
        fully: bool,
    ) -> Result<(SymbolicExpr, SymbolicExpr), SymbolicError> {
        if !fully {
            return self.row(base.expr.clone());
        }
        let family = self.sub_family(point, base, pattern)?;
        if self.repeats(point, base, pattern) {
            return Ok((family, self.row(base.expr.clone())?.1));
        }
        let (at, value) = self.row(family)?;
        let value = self.without_whole_turns(&value)?;
        Ok((at, util::tidy_or_keep(value, self.budget, self.cancel)?))
    }

    /// `sin(π/3)` for `sin(π/3 + 2*π*_n)`.
    fn without_whole_turns(&self, expr: &SymbolicExpr) -> Result<SymbolicExpr, SymbolicError> {
        let family = family_parameter();
        if util::is_free_of(expr, &family) {
            return Ok(expr.clone());
        }
        let each = |children: &[SymbolicExpr]| {
            children
                .iter()
                .map(|child| self.without_whole_turns(child))
                .collect::<Result<Vec<_>, _>>()
        };
        match expr {
            SymbolicExpr::Add(terms) => util::add(each(terms)?, self.budget, self.cancel),
            SymbolicExpr::Mul(factors) => util::mul(each(factors)?, self.budget, self.cancel),
            SymbolicExpr::Pow { base, exponent } => util::pow(
                self.without_whole_turns(base)?,
                self.without_whole_turns(exponent)?,
                self.budget,
                self.cancel,
            ),
            SymbolicExpr::Call {
                function:
                    SymbolicFunction::Builtin(kind @ (BuiltinFunction::Sin | BuiltinFunction::Cos)),
                args,
            } => {
                let split = util::split_linear(&args[0], &family, self.budget, self.cancel)?;
                if let Some((step, start)) = split
                    && let Some(step) = sampling::constant_real(&step)
                    && let turns = step / std::f64::consts::TAU
                    && (turns - turns.round()).abs() < 1.0e-9
                {
                    return util::builtin(*kind, vec![start], self.budget, self.cancel);
                }
                Ok(expr.clone())
            }
            _ => Ok(expr.clone()),
        }
    }

    /// Whether the function has the same value at all members of a class.
    fn repeats(&self, point: &Point, base: &Member, pattern: usize) -> bool {
        let Some(value) = self.value_at(base.at) else {
            return true;
        };
        point
            .members
            .iter()
            .filter(|member| (member.index - base.index) % pattern as i128 == 0)
            .filter_map(|member| self.value_at(member.at))
            .all(|other| (other - value).abs() <= 1.0e-9 * value.abs().max(1.0))
    }

    fn global(
        &self,
        shape: &Shape,
        wanted: Extremum,
        fully: bool,
    ) -> Result<Vec<(SymbolicExpr, SymbolicExpr)>, SymbolicError> {
        let better = |a: f64, b: f64| match wanted {
            Extremum::Minimum => above(b, a),
            Extremum::Maximum => above(a, b),
        };
        // Limits first: an infinite one settles it.
        let mut limits = Vec::new();
        let has_family = shape.points.iter().any(|point| point.is_family);
        let mut undecided = false;
        for (index, end) in [self.low, self.high].into_iter().enumerate() {
            let expr = self.ends[index].clone();
            if expr.is_some() && self.value_at(end).is_some() {
                continue;
            }
            let expr = match expr {
                Some(expr) => expr,
                None => infinity(end > 0.0, self.budget, self.cancel)?,
            };
            match self.side_limit(shape, (end, &expr), index == 0)? {
                Side::Value(at, value) => limits.push((end, at, (expr, value))),
                Side::Nothing => {}
                Side::Unknown if has_family && end.is_infinite() => undecided = true,
                Side::Unknown => return Err(no_closed_form()),
            }
        }
        for point in shape.points.iter().filter(|point| point.is_break) {
            // One member shows what a family does.
            let one = (!self.is_bounded() && point.is_family).then(|| point.base(|_| true));
            let members = match one {
                Some(base) => base.map(std::slice::from_ref).unwrap_or_default(),
                None => &point.members,
            };
            for member in members {
                for from_right in [false, true] {
                    let outside = if from_right { self.high } else { self.low };
                    if same_place(member.at, outside) {
                        continue;
                    }
                    match self.side_limit(shape, (member.at, &member.expr), from_right)? {
                        Side::Value(at, value) => {
                            limits.push((member.at, at, (member.expr.clone(), value)));
                        }
                        Side::Nothing => {}
                        Side::Unknown => return Err(no_closed_form()),
                    }
                }
            }
        }
        // Each candidate: place, value there, and what to show for it.
        let mut candidates: Vec<(f64, f64, Candidate<'_>)> = Vec::new();
        for (index, end) in [self.low, self.high].into_iter().enumerate() {
            if let (Some(expr), Some(value)) = (&self.ends[index], self.value_at(end)) {
                candidates.push((end, value, Candidate::Single(expr)));
            }
        }
        let mut varies = false;
        for point in &shape.points {
            if self.is_bounded() || !point.is_family {
                for member in &point.members {
                    if let Some(value) = self.value_on(member.at, point.is_break) {
                        candidates.push((member.at, value, Candidate::Single(&member.expr)));
                    }
                }
                continue;
            }
            for (base, pattern) in self.classes(shape, point, None) {
                if !self.repeats(point, base, pattern) {
                    varies = true;
                    for member in &point.members {
                        if let Some(value) = self.value_on(member.at, point.is_break) {
                            let single = Candidate::Single(&member.expr);
                            candidates.push((member.at, value, single));
                        }
                    }
                } else if let Some(value) = self.value_on(base.at, point.is_break) {
                    let candidate = Candidate::Class(point, base, pattern);
                    candidates.push((base.at, value, candidate));
                }
            }
        }
        let best = candidates
            .iter()
            .map(|candidate| candidate.1)
            .chain(limits.iter().map(|limit| limit.1))
            .reduce(|best, value| if better(value, best) { value } else { best });
        let Some(best) = best else {
            return Ok(Vec::new());
        };
        if undecided && best.is_finite() && (varies || candidates.is_empty()) {
            return Err(no_closed_form());
        }
        let is_best = |value: f64| {
            value == best
                || best.is_finite()
                    && (value - best).abs() <= 1.0e-10 * value.abs().max(best.abs()).max(1.0e-300)
        };
        // Values that change from one member to the next must turn away from
        // the best one before the last member looked at.
        if varies && best.is_finite() {
            let places = || candidates.iter().map(|candidate| candidate.0);
            let first = places().fold(f64::INFINITY, f64::min);
            let last = places().fold(f64::NEG_INFINITY, f64::max);
            let is_outermost = |at: f64| {
                self.low.is_infinite() && at <= first || self.high.is_infinite() && at >= last
            };
            if candidates
                .iter()
                .any(|candidate| is_best(candidate.1) && is_outermost(candidate.0))
            {
                return Err(no_closed_form());
            }
        }
        let mut rows: Vec<(f64, (SymbolicExpr, SymbolicExpr))> = Vec::new();
        for (at, _, candidate) in candidates.iter().filter(|candidate| is_best(candidate.1)) {
            if rows.iter().any(|row| same_place(row.0, *at)) {
                continue;
            }
            rows.push((
                *at,
                match candidate {
                    Candidate::Single(expr) => self.row((*expr).clone())?,
                    Candidate::Class(point, base, pattern) => {
                        self.class_row(point, base, *pattern, fully)?
                    }
                },
            ));
        }
        if rows.is_empty() {
            for (at, value, row) in limits {
                if is_best(value) && !rows.iter().any(|row| same_place(row.0, at)) {
                    rows.push((at, row));
                }
            }
        }
        rows.sort_by(|a, b| a.0.total_cmp(&b.0));
        Ok(rows.into_iter().map(|row| row.1).collect())
    }

    /// Where the function goes on one side of a place.
    fn side_limit(
        &self,
        shape: &Shape,
        (at, expr): (f64, &SymbolicExpr),
        from_right: bool,
    ) -> Result<Side, SymbolicError> {
        let next = shape.places.iter().map(|place| place.0);
        let next = if from_right {
            next.filter(|place| *place > at && !same_place(*place, at))
                .fold(self.high, f64::min)
        } else {
            next.filter(|place| *place < at && !same_place(*place, at))
                .fold(self.low, f64::max)
        };
        // Places closer and closer to the limit point.
        let near = |part: f64| match (at.is_finite(), next.is_finite()) {
            (true, true) => at + (next - at) * part,
            (true, false) => at + part.copysign(next) * at.abs().max(1.0),
            (false, true) => next + (next.abs().max(1.0) / part).copysign(at),
            (false, false) => (1.0 / part).copysign(at),
        };
        let samples = [1.0e-1, 1.0e-2, 1.0e-3, 1.0e-5].map(|part| self.value_at(near(part)));
        if samples.iter().all(Option::is_none) {
            // A value that only overflows is still a limit.
            let complex = sampling::sample(&self.expr, self.variable, Complex::real(near(1.0e-1)));
            if complex.is_some() || at.is_finite() && self.value_at(near(0.5)).is_none() {
                return Ok(Side::Nothing);
            }
        }
        // One case of each absolute value holds on this side.
        let mut atoms = BTreeSet::new();
        self.case_atoms(&self.expr, &mut atoms);
        let mut here = self.expr.clone();
        for atom in &atoms {
            if let SymbolicExpr::Call { args, .. } = atom
                && let Some(sign) = self.sample(&args[0], near(1.0e-5))
                && sign != 0.0
            {
                here = self.with_case(&here, atom, sign > 0.0)?;
            }
        }
        let direction = match (at.is_finite(), from_right) {
            (false, _) => LimitDirection::Both,
            (true, true) => LimitDirection::Right,
            (true, false) => LimitDirection::Left,
        };
        let limit = if util::is_free_of(&here, self.variable) {
            Ok(LimitResult::Finite(here))
        } else {
            crate::limits::limit_expression(
                &here,
                self.variable,
                expr,
                direction,
                (&AssumptionSet::default(), self.budget),
                self.cancel,
            )
        };
        Ok(match limit {
            Err(SymbolicError::Cancelled) => return Err(SymbolicError::Cancelled),
            Ok(LimitResult::Finite(value)) => match sampling::constant_real(&value) {
                Some(number) => Side::Value(number, value),
                None => Side::Unknown,
            },
            Ok(LimitResult::PositiveInfinity) => {
                Side::Value(f64::INFINITY, infinity(true, self.budget, self.cancel)?)
            }
            Ok(LimitResult::NegativeInfinity) => Side::Value(
                f64::NEG_INFINITY,
                infinity(false, self.budget, self.cancel)?,
            ),
            Ok(LimitResult::ComplexInfinity | LimitResult::DoesNotExist) | Err(_) => Side::Unknown,
        })
    }
}

enum Candidate<'p> {
    Single(&'p SymbolicExpr),
    Class(&'p Point, &'p Member, usize),
}

/// Result of a limit from one side.
enum Side {
    Value(f64, SymbolicExpr),
    /// The function has no real values there.
    Nothing,
    Unknown,
}

fn has_decimal(expr: &SymbolicExpr) -> bool {
    match expr {
        SymbolicExpr::Approx(_) => true,
        SymbolicExpr::Add(children)
        | SymbolicExpr::Mul(children)
        | SymbolicExpr::Call { args: children, .. } => children.iter().any(has_decimal),
        SymbolicExpr::Pow { base, exponent } => has_decimal(base) || has_decimal(exponent),
        _ => false,
    }
}

fn infinity(
    positive: bool,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
) -> Result<SymbolicExpr, SymbolicError> {
    let infinity = SymbolicExpr::symbol("infinity");
    if positive {
        return Ok(infinity);
    }
    util::mul(
        vec![SymbolicExpr::Exact(ExactRational::integer(-1)?), infinity],
        budget,
        cancel,
    )
}

fn no_closed_form() -> SymbolicError {
    invalid("the points have no closed form; an interval with two finite ends gives decimal ones")
}

fn too_many() -> SymbolicError {
    invalid(format!("the interval has more than {MAX_POINTS} points"))
}
