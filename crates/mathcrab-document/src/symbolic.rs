//! Evaluation of symbolic statements (`expr → keyword`).
//!
//! The desktop app, the command line and document export share this bridge
//! between worksheet expressions and [`mathcrab_symbolic`]. Calculus operators
//! inside an expression are carried out exactly, calls of worksheet functions
//! are expanded, and the keyword stack is then applied from left to right.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

use mathcrab_core::{
    BinOp, CompareOp, Expr, LimitDirection as CoreDirection, NameLabel, Statement, SymbolicKeyword,
    is_valid_identifier, prime_derivative_bases,
};
use mathcrab_symbolic::{
    BuiltinFunction, CommandResult, DIVERGENT_INTEGRAL, Domain, Equation, ExactRational, Extremum,
    ExtremumScope, FourierFactors, LimitDirection, LimitResult, NoCancel, RewriteTarget,
    SolveModifier, SolveResult, SolveSystemResult, Symbol, SymbolicContext, SymbolicError,
    SymbolicExpr, format_dimension_unit, parse_command, parse_symbolic, render_canonical,
};

use crate::settings::CalculationSettings;

mod decomp;
pub mod display;
mod steps;

use display::{TermOrder, render_worksheet_ordered};
use steps::{Step, stack};

/// Series order when the statement gives none.
const DEFAULT_SERIES_ORDER: u32 = 6;

/// Largest series order accepted from a worksheet.
const MAX_SERIES_ORDER: u32 = 64;

/// Name shown for a limit that does not exist.
const UNDEFINED: &str = "undefined";

/// Worksheet definitions visible to a symbolic evaluation.
///
/// Defined names (`a := 2`, `b := a + 1`) and functions (`f(x) := x^2`) stand
/// for their values. With the keyword `explicit` a name stands for itself
/// unless it is listed, and then for the definition as it was entered.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SymbolicSeeds {
    /// User-defined worksheet functions keyed by name with parameter names and
    /// the definition body.
    pub functions: BTreeMap<String, (Vec<String>, Expr)>,
    /// Names of units and constants stand for their values, so that
    /// `1 km + 1 m` is `1001·m`. Otherwise they are names like any other.
    pub units_and_constants: bool,
    /// Definitions of the scalars as they were entered, for `explicit`.
    entered: BTreeMap<String, Expr>,
    /// Equations defined by `parts := … → decomp, parts`, for `substitute`.
    equations: BTreeMap<String, Vec<(SymbolicExpr, SymbolicExpr)>>,
    /// Values of the scalars, with the names inside replaced by theirs.
    values: BTreeMap<String, Known>,
    /// The values a function definition used, by the name of the function.
    /// Later definitions do not change the function.
    captured: BTreeMap<String, BTreeMap<String, Known>>,
    /// Names the worksheet defines. They hide units and constants.
    defined: BTreeSet<String>,
}

/// Value of a defined name.
#[derive(Debug, Clone, PartialEq)]
struct Known {
    expr: SymbolicExpr,
    /// Whether a decimal number went into it, which makes results decimal.
    decimal: bool,
}

/// A statement whose symbolic evaluation has been carried out.
#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedStatement {
    /// The statement to execute numerically, without a symbolic evaluation:
    /// `a := x^2 + 2·x + 1` for `a := (x + 1)^2 → expand`. It keeps the entered
    /// expression when the symbolic evaluation failed.
    pub statement: Statement,
    /// The symbolic value shown behind the arrow, if there is an arrow.
    pub symbolic: Option<Result<SymbolicValue, String>>,
}

impl ResolvedStatement {
    /// Worksheet text of the symbolic value.
    pub fn symbolic_text(&self) -> Option<Result<String, String>> {
        let value = self.symbolic.as_ref()?;
        Some(
            value
                .as_ref()
                .map(SymbolicValue::worksheet_text)
                .map_err(String::clone),
        )
    }
}

impl SymbolicSeeds {
    /// No definitions, with the options of a worksheet.
    pub fn for_settings(settings: &CalculationSettings) -> Self {
        Self {
            units_and_constants: settings.units_in_symbolics || settings.constants_in_symbolics,
            ..Self::default()
        }
    }

    /// Record a name that the worksheet defines in another way than by an
    /// equation.
    pub fn hide(&mut self, name: &str) {
        self.defined.insert(NameLabel::base(name).to_string());
    }

    /// Carry out the symbolic evaluation of `statement`, if it has one.
    pub fn resolve(&self, statement: &Statement) -> ResolvedStatement {
        let Some(parts) = statement.symbolic() else {
            return ResolvedStatement {
                statement: statement.clone(),
                symbolic: None,
            };
        };
        let seeds = self.visible_in(statement.base());
        let value = evaluate_symbolic(parts.expr, parts.keywords, &seeds);
        let result = match (statement, &value) {
            (Statement::SymbolicChain { .. }, Ok(value)) => {
                symbolic_result_expr(&value.worksheet_text())
            }
            _ => None,
        };
        ResolvedStatement {
            statement: match result {
                Some(result) => statement.base_with_expr(result),
                None => statement.base().clone(),
            },
            symbolic: Some(value),
        }
    }

    /// Definitions visible inside `statement`: the name and the parameters of
    /// a function hide outer definitions in its body.
    fn visible_in(&self, statement: &Statement) -> Cow<'_, Self> {
        let Statement::DefineFunction { name, params, .. } = statement else {
            return Cow::Borrowed(self);
        };
        let mut seeds = self.clone();
        for hidden in params.iter().chain([name]) {
            seeds.remove(NameLabel::base(hidden));
            seeds.hide(hidden);
        }
        Cow::Owned(seeds)
    }

    fn remove(&mut self, name: &str) {
        self.entered.remove(name);
        self.functions.remove(name);
        self.values.remove(name);
        self.captured.remove(name);
        self.equations.remove(name);
    }

    /// Value of a definition, or `None` when symbolic evaluation cannot carry
    /// it out. The name then stands for itself.
    fn value_of(&self, expr: &Expr) -> Option<Known> {
        let context = SymbolicContext::default();
        [false, true].into_iter().find_map(|approximate| {
            let mut lowering = Lowering::new(&context, self);
            lowering.approximate = approximate;
            let expr = lowering.expression(expr).ok()?;
            calls_only_known_functions(&expr).then_some(Known {
                expr,
                decimal: lowering.decimal,
            })
        })
    }

    /// Record the definition made by `statement`, resolved before by
    /// [`resolve`](Self::resolve).
    pub fn define_resolved(&mut self, statement: &Statement, resolved: &ResolvedStatement) {
        self.define(&resolved.statement);
        if let Statement::SymbolicChain { base, .. } = statement
            && let Statement::Define { name, .. } | Statement::GlobalDefine { name, .. } = &**base
            && let Some(Ok(value)) = &resolved.symbolic
        {
            let name = NameLabel::base(name).to_string();
            if let Some(equations) = value.equations() {
                self.equations.insert(name, equations);
            }
        }
    }

    /// Record a definition for the symbolic evaluations after it. Statements
    /// that define nothing are ignored.
    pub fn define(&mut self, statement: &Statement) {
        // `x := x + 1` uses the value before it.
        let value = match statement {
            Statement::Define { expr, .. } | Statement::GlobalDefine { expr, .. } => {
                self.value_of(expr)
            }
            _ => None,
        };
        if let Some(name) = statement.defined_name() {
            self.hide(name);
        }
        match statement {
            Statement::Define { name, expr } | Statement::GlobalDefine { name, expr } => {
                let name = NameLabel::base(name);
                self.remove(name);
                if let Some(value) = value {
                    self.values.insert(name.to_string(), value);
                }
                self.entered.insert(name.to_string(), expr.clone());
            }
            // Known only to the numeric evaluation.
            Statement::DefineElements { .. } => {
                if let Some(name) = statement.defined_name() {
                    self.remove(NameLabel::base(name));
                }
            }
            Statement::DefineFunction { name, params, body } => {
                let name = NameLabel::base(name);
                self.remove(name);
                let params = params
                    .iter()
                    .map(|param| NameLabel::base(param).to_string())
                    .collect::<Vec<_>>();
                let captured: BTreeMap<_, _> = self
                    .values
                    .iter()
                    .filter(|(name, _)| !params.contains(name) && mentions(body, name))
                    .map(|(name, value)| (name.clone(), value.clone()))
                    .collect();
                self.captured.insert(name.to_string(), captured);
                self.functions
                    .insert(name.to_string(), (params, body.clone()));
            }
            Statement::SymbolicChain { .. } => {
                let resolved = self.resolve(statement);
                self.define_resolved(statement, &resolved);
            }
            Statement::ShownDefinition { base, .. } => self.define(base),
            Statement::Evaluate(_) | Statement::SymbolicEval { .. } => {
                let cleared = statement.cleared_names().into_iter();
                for name in cleared.chain(statement.symbolically_cleared_names()) {
                    let name = NameLabel::base(name);
                    self.remove(name);
                    self.defined.remove(name);
                }
            }
        }
    }
}

/// Parse the worksheet text of a symbolic result back into an expression.
///
/// `None` when the text is a message rather than mathematics.
pub fn symbolic_result_expr(text: &str) -> Option<Expr> {
    match mathcrab_parser::parse_statement(text) {
        Ok(Statement::Evaluate(expr)) => Some(expr),
        _ => None,
    }
}

/// One symbolic value: an expression, or an equation when `rhs` is present.
#[derive(Debug, Clone, PartialEq)]
struct Item {
    lhs: SymbolicExpr,
    rhs: Option<SymbolicExpr>,
    /// How sums are written on the worksheet.
    order: TermOrder,
    /// Text that stands for the expression where it must not be reduced.
    entered: Option<String>,
}

impl From<SymbolicExpr> for Item {
    fn from(lhs: SymbolicExpr) -> Self {
        Self {
            lhs,
            rhs: None,
            order: TermOrder::default(),
            entered: None,
        }
    }
}

impl Item {
    fn try_map(
        self,
        mut f: impl FnMut(SymbolicExpr) -> Result<SymbolicExpr, String>,
    ) -> Result<Self, String> {
        Ok(Self {
            lhs: f(self.lhs)?,
            rhs: self.rhs.map(f).transpose()?,
            order: self.order,
            entered: None,
        })
    }

    /// The expression, or `lhs - rhs` for an equation.
    fn difference(&self) -> Result<SymbolicExpr, String> {
        let Some(rhs) = &self.rhs else {
            return Ok(self.lhs.clone());
        };
        let negated = SymbolicExpr::mul(vec![
            SymbolicExpr::Exact(ExactRational::integer(-1).map_err(text)?),
            rhs.clone(),
        ])
        .map_err(text)?;
        SymbolicExpr::add(vec![self.lhs.clone(), negated]).map_err(text)
    }

    fn equation(&self) -> Equation {
        Equation {
            lhs: self.lhs.clone(),
            rhs: self
                .rhs
                .clone()
                .unwrap_or_else(|| SymbolicExpr::Exact(ExactRational::zero())),
        }
    }

    fn contains_symbol(&self, symbol: &Symbol) -> bool {
        self.lhs.contains_symbol(symbol)
            || self
                .rhs
                .as_ref()
                .is_some_and(|rhs| rhs.contains_symbol(symbol))
    }

    fn render(&self, leaf: Leaf) -> String {
        if self.contains_symbol(&Symbol::new(UNDEFINED)) {
            return UNDEFINED.to_string();
        }
        if let Some(text) = &self.entered {
            return text.clone();
        }
        match &self.rhs {
            Some(rhs) => format!(
                "{} == {}",
                leaf(&self.lhs, self.order),
                leaf(rhs, self.order)
            ),
            None => leaf(&self.lhs, self.order),
        }
    }
}

/// Text of one expression.
type Leaf = fn(&SymbolicExpr, TermOrder) -> String;

/// Result of a symbolic evaluation.
#[derive(Debug, Clone, PartialEq)]
pub struct SymbolicValue(Shape);

#[derive(Debug, Clone, PartialEq)]
enum Shape {
    Single(Item),
    /// Solutions, coefficients or the elements of a vector.
    List(Vec<Item>),
    /// One row per solution of a system, one column per unknown.
    Table(Vec<Vec<Item>>),
}

impl SymbolicValue {
    /// Text in worksheet notation: descending powers, fractions, `π` and `∞`.
    pub fn worksheet_text(&self) -> String {
        self.render(|expr, order| worksheet_glyphs(&render_worksheet_ordered(expr, order)))
    }

    /// Stable machine-readable text used by the command line.
    pub fn canonical_text(&self) -> String {
        self.render(|expr, _| render_canonical(expr))
    }

    fn render(&self, leaf: Leaf) -> String {
        let row = |items: &[Item]| {
            items
                .iter()
                .map(|item| item.render(leaf))
                .collect::<Vec<_>>()
                .join(", ")
        };
        match &self.0 {
            Shape::Single(item) => item.render(leaf),
            Shape::List(items) => format!("[{}]", row(items)),
            Shape::Table(rows) => {
                let rows: Vec<String> = rows.iter().map(|items| row(items)).collect();
                format!("[{}]", rows.join("; "))
            }
        }
    }

    fn try_map(
        self,
        mut f: impl FnMut(SymbolicExpr) -> Result<SymbolicExpr, String>,
    ) -> Result<Self, String> {
        let mut each = |items: Vec<Item>| {
            items
                .into_iter()
                .map(|item| item.try_map(&mut f))
                .collect::<Result<Vec<_>, _>>()
        };
        Ok(Self(match self.0 {
            Shape::Single(item) => Shape::Single(item.try_map(f)?),
            Shape::List(items) => Shape::List(each(items)?),
            Shape::Table(rows) => {
                Shape::Table(rows.into_iter().map(each).collect::<Result<Vec<_>, _>>()?)
            }
        }))
    }

    fn set_order(&mut self, order: TermOrder) {
        let mark = |item: &mut Item| item.order = order;
        match &mut self.0 {
            Shape::Single(item) => mark(item),
            Shape::List(items) => items.iter_mut().for_each(mark),
            Shape::Table(rows) => rows.iter_mut().flatten().for_each(mark),
        }
    }

    fn items(&self) -> Vec<&Item> {
        match &self.0 {
            Shape::Single(item) => vec![item],
            Shape::List(items) => items.iter().collect(),
            Shape::Table(rows) => rows.iter().flatten().collect(),
        }
    }

    /// Both sides of a list that has nothing but equations.
    fn equations(&self) -> Option<Vec<(SymbolicExpr, SymbolicExpr)>> {
        let Shape::List(items) = &self.0 else {
            return None;
        };
        items
            .iter()
            .map(|item| Some((item.lhs.clone(), item.rhs.clone()?)))
            .collect()
    }

    /// One value on its own, several as a list.
    fn from_values(mut values: Vec<SymbolicExpr>) -> Self {
        if values.len() == 1 {
            Self(Shape::Single(values.remove(0).into()))
        } else {
            Self(Shape::List(values.into_iter().map(Item::from).collect()))
        }
    }
}

/// Name as the engine knows it. Units keep their label, so that they stay
/// apart from a variable of the same name; every other label only confirms
/// what the name means here.
fn meaning(name: &str) -> &str {
    match NameLabel::split(name) {
        (_, Some(NameLabel::Unit)) => name,
        (base, _) => base,
    }
}

/// Value of a unit or a physical constant in SI base units, such as
/// `1000*m` for `km`. `None` for a base unit, which stands for itself, and for
/// temperature scales with an offset.
fn unit_text(name: &str) -> Option<String> {
    let info = mathcrab_core::lookup_unit_info(name)?;
    if info.scale.is_affine() {
        return None;
    }
    let factor = info.scale.scale_factor();
    let unit = format_dimension_unit(info.dim);
    match (factor == 1.0, unit.as_str()) {
        (true, unit) if unit == name => None,
        (true, unit) => Some(unit.to_string()),
        (false, "1") => Some(factor.to_string()),
        (false, unit) => Some(format!("{factor}*{unit}")),
    }
}

fn symbol(name: &str) -> Symbol {
    Symbol::new(meaning(name))
}

/// Error text for the worksheet.
fn text(error: SymbolicError) -> String {
    error.to_string()
}

/// Evaluate `expr → keywords` with the worksheet definitions above it.
pub fn evaluate_symbolic(
    expr: &Expr,
    keywords: &[SymbolicKeyword],
    seeds: &SymbolicSeeds,
) -> Result<SymbolicValue, String> {
    let mut decimal = false;
    let exact = evaluate_with(expr, keywords, seeds, false, &mut decimal);
    if exact.is_err() && decimal {
        // Constants such as 6.626e-34 outgrow exact numbers.
        return evaluate_with(expr, keywords, seeds, true, &mut decimal).or(exact);
    }
    exact
}

/// `decimal` tells whether a decimal number is involved. With `approximate`
/// such numbers are not turned into fractions for the calculation.
fn evaluate_with(
    expr: &Expr,
    keywords: &[SymbolicKeyword],
    seeds: &SymbolicSeeds,
    approximate: bool,
    decimal: &mut bool,
) -> Result<SymbolicValue, String> {
    let mut context = SymbolicContext::default();
    let steps = stack(keywords)?;
    let listed = with_listed_definitions(expr, &steps, seeds);
    let expr = listed.as_ref().unwrap_or(expr);
    // An operator inside the expression may need the assumptions, wherever
    // the statement gives them.
    for step in steps.iter().filter(|step| step.name == "assume") {
        assume(&mut context, step)?;
    }
    let mut lowering = Lowering::new(&context, seeds);
    lowering.fully = steps.iter().any(|step| step.has("fully"));
    lowering.principal_value = steps
        .iter()
        .any(|step| step.name == "cauchy" || step.has("cauchy"));
    lowering.approximate = approximate;
    lowering.keeps_names = steps
        .iter()
        .any(|step| step.name == "explicit" || step.has("explicit"));
    // `solve, x` is about `x` itself, whatever it is defined as.
    for argument in steps.iter().flat_map(|step| &step.arguments) {
        match argument {
            Expr::Ident(name) => lowering.bound.push(meaning(name).to_string()),
            Expr::Compare { lhs, .. } => {
                if let Expr::Ident(name) = &**lhs {
                    lowering.bound.push(meaning(name).to_string());
                }
            }
            _ => {}
        }
    }
    let lowered = lowering.value(expr);
    let evaluated_operator = lowering.evaluated_operator;
    *decimal = lowering.decimal
        || steps
            .iter()
            .any(|step| step.name == "substitute" && step.arguments.iter().any(|a| has_decimal(a)));
    let mut current = lowered?;
    // A decimal number makes the whole result decimal, unless a keyword asks
    // for another form.
    let finish = |context: &SymbolicContext, value: SymbolicValue| {
        let formed = steps
            .iter()
            .any(|step| matches!(step.name, "float" | "confrac"));
        if !*decimal || formed {
            return Ok(value);
        }
        value.try_map(|expr| context.float(&expr, None, &NoCancel).map_err(text))
    };
    if lowering.principal_value && !lowering.evaluated_integral {
        return Err("cauchy needs an integral with limits".into());
    }
    let raw = steps.iter().any(|step| step.has("raw"));
    let changes_nothing = |step: &Step<'_>| matches!(step.name, "assume" | "cauchy" | "explicit");
    if let (
        [
            Step {
                name: "explicit", ..
            },
        ],
        Some(text),
    ) = (steps.as_slice(), entered_text(expr, 0))
    {
        // The values are shown in place, without calculating.
        if let Shape::Single(item) = &mut current.0 {
            item.entered = Some(text);
        }
        return Ok(current);
    }
    if steps.iter().all(changes_nothing) {
        if evaluated_operator {
            let shown = if raw {
                current
            } else {
                present(&context, current)?
            };
            return finish(&context, shown);
        }
        let simplified =
            current.try_map(|expr| Ok(context.simplify(&expr, &NoCancel).map_err(text)?.expr))?;
        return finish(&context, simplified);
    }
    for step in &steps {
        if changes_nothing(step) {
            continue;
        }
        current = apply(&mut context, current, step, seeds)?;
        current.set_order(match step.name {
            "series" => TermOrder::Series,
            "confrac" => TermOrder::ContinuedFraction,
            _ => TermOrder::Descending,
        });
        if !raw && step.presents_result() {
            current = present(&context, current)?;
        }
    }
    finish(&context, current)
}

/// Shorten computed results for display. An expression outside the limits of
/// that search is shown as it is.
fn present(context: &SymbolicContext, value: SymbolicValue) -> Result<SymbolicValue, String> {
    value.try_map(|expr| Ok(context.present(&expr, &NoCancel).unwrap_or(expr)))
}

fn assume(context: &mut SymbolicContext, step: &Step<'_>) -> Result<(), String> {
    let mut predicates = Vec::new();
    for argument in &step.arguments {
        push_predicates(argument, &mut predicates)?;
    }
    for modifier in &step.modifiers {
        // `assume, real` on its own is about every name.
        predicates.push(format!("ALL = {}", modifier.name));
    }
    let predicates = predicates.join(", ");
    context.assume_str(&predicates).map(|_| ()).map_err(text)
}

/// `0 < x < 5` as `x > 0` and `x < 5`, with the name in front.
fn push_predicates(argument: &Expr, predicates: &mut Vec<String>) -> Result<(), String> {
    let Expr::Compare { op, lhs, rhs } = argument else {
        predicates.push(expr_to_symbolic_text(argument)?);
        return Ok(());
    };
    let mut lhs = &**lhs;
    if let Expr::Compare { rhs: middle, .. } = lhs {
        push_predicates(lhs, predicates)?;
        lhs = middle;
    }
    let is_name = |expr: &Expr| matches!(expr, Expr::Ident(name) if !matches!(meaning(name), "π" | "∞" | "e"));
    let (op, lhs, rhs) = if !is_name(lhs) && is_name(rhs) {
        let flipped = match op {
            CompareOp::Lt => CompareOp::Gt,
            CompareOp::Le => CompareOp::Ge,
            CompareOp::Gt => CompareOp::Lt,
            CompareOp::Ge => CompareOp::Le,
            CompareOp::Eq | CompareOp::Ne => *op,
        };
        (flipped, &**rhs, lhs)
    } else {
        (*op, lhs, &**rhs)
    };
    predicates.push(format!(
        "{} {} {}",
        expr_to_symbolic_text(lhs)?,
        comparison_text(op),
        expr_to_symbolic_text(rhs)?
    ));
    Ok(())
}

fn argument_texts(step: &Step<'_>) -> Result<Vec<String>, String> {
    step.arguments
        .iter()
        .map(|argument| expr_to_symbolic_argument(argument))
        .collect()
}

fn apply(
    context: &mut SymbolicContext,
    current: SymbolicValue,
    step: &Step<'_>,
    seeds: &SymbolicSeeds,
) -> Result<SymbolicValue, String> {
    match step.name {
        "solve" => return solve(context, &current, step),
        "decomp" => return decomp::decompose(current, step),
        "factor" if step.arguments.is_empty() => {
            if let SymbolicValue(Shape::Single(item)) = &current
                && let (SymbolicExpr::Exact(number), None) = (&item.lhs, &item.rhs)
                && let Some(text) = prime_factors(*number)
            {
                let mut item = item.clone();
                item.entered = Some(text);
                return Ok(SymbolicValue(Shape::Single(item)));
            }
        }
        "using" => return rename_generated(context, current, step),
        "substitute" => {
            if let Some(equations) = named_equations(step, seeds)? {
                return current.try_map(|expr| {
                    // A definition can use the ones before it.
                    equations.iter().rev().try_fold(expr, |expr, equation| {
                        context
                            .substitute(&expr, std::slice::from_ref(equation), &NoCancel)
                            .map_err(text)
                    })
                });
            }
        }
        "coeffs" => {
            let SymbolicValue(Shape::Single(item)) = &current else {
                return Err("coeffs expects a single expression".into());
            };
            let result = run(context, &item.difference()?, step)?;
            return match result {
                CommandResult::Coefficients(values) if step.has("degree") => {
                    let rows = (0..).zip(values).map(|(degree, value)| {
                        let degree = ExactRational::integer(degree).map_err(text)?;
                        Ok(vec![value.into(), SymbolicExpr::Exact(degree).into()])
                    });
                    rows.collect::<Result<_, String>>()
                        .map(|rows| SymbolicValue(Shape::Table(rows)))
                }
                CommandResult::Coefficients(values) => Ok(SymbolicValue(Shape::List(
                    values.into_iter().map(Item::from).collect(),
                ))),
                other => {
                    single_expression(&other).map(|expr| SymbolicValue::from_values(vec![expr]))
                }
            };
        }
        _ => {}
    }
    if step.has("real") {
        let mut scoped = context.clone();
        for item in current.items() {
            for expr in std::iter::once(&item.lhs).chain(item.rhs.as_ref()) {
                for symbol in expr.symbols() {
                    // Keep an assumption that already says otherwise.
                    let _ = scoped.assume_domain(&symbol, Domain::Real);
                }
            }
        }
        return current.try_map(|expr| apply_to_expression(&mut scoped, expr, step));
    }
    current.try_map(|expr| apply_to_expression(context, expr, step))
}

fn apply_to_expression(
    context: &mut SymbolicContext,
    expr: SymbolicExpr,
    step: &Step<'_>,
) -> Result<SymbolicExpr, String> {
    let arguments = &step.arguments;
    match step.name {
        "simplify_max" => Ok(context.simplify_max(&expr, &NoCancel).map_err(text)?.expr),
        "simplify" => {
            let max = match arguments.as_slice() {
                [] => false,
                [Expr::Ident(name)] if name == "max" => true,
                _ => return Err("simplify accepts only the modifier max".into()),
            };
            let simplified = if max {
                context.simplify_max(&expr, &NoCancel)
            } else {
                context.simplify(&expr, &NoCancel)
            };
            Ok(simplified.map_err(text)?.expr)
        }
        "rectangular" => context
            .rewrite(&expr, RewriteTarget::Rectangular, &NoCancel)
            .map_err(text),
        "parfrac" if arguments.is_empty() => {
            let variable = only_symbol("parfrac", &expr)?;
            context.parfrac(&expr, &variable, &NoCancel).map_err(text)
        }
        "rewrite" => rewrite(context, &expr, step),
        "fourier" | "invfourier" => fourier(context, &expr, step),
        "series" => series(context, &expr, arguments),
        "limit" => {
            let (variable, point, rest) = variable_and_point(context, "limit", &expr, arguments)?;
            let point = point.ok_or("limit expects a variable and a point")?;
            let direction = match rest {
                [] => LimitDirection::Both,
                [Expr::Ident(name)] => LimitDirection::from_name(name)
                    .ok_or("limit direction must be left, right or both")?,
                _ => return Err("limit expects a variable, a point and a direction".into()),
            };
            limit(context, &expr, &variable, &point, direction)
        }
        _ => single_expression(&run(context, &expr, step)?),
    }
}

/// Definitions meant by `substitute, parts` and `substitute, parts[2]`.
fn named_equations(
    step: &Step<'_>,
    seeds: &SymbolicSeeds,
) -> Result<Option<Vec<(SymbolicExpr, SymbolicExpr)>>, String> {
    let mut found = Vec::new();
    for argument in &step.arguments {
        let (name, index) = match argument {
            Expr::Ident(name) => (name, None),
            Expr::Index { target, indices } => match (&**target, indices.as_slice()) {
                (Expr::Ident(name), [index]) => (name, Some(index)),
                _ => return Ok(None),
            },
            _ => return Ok(None),
        };
        let Some(equations) = seeds.equations.get(meaning(name)) else {
            return Ok(None);
        };
        let Some(index) = index else {
            found.extend_from_slice(equations);
            continue;
        };
        let origin = match seeds.values.get("ORIGIN").map(|known| &known.expr) {
            Some(SymbolicExpr::Exact(origin)) => origin.as_integer().unwrap_or(0),
            _ => 0,
        };
        let equation = match index {
            Expr::Number(index) if index.fract() == 0.0 => usize::try_from(*index as i128 - origin)
                .ok()
                .and_then(|at| equations.get(at)),
            _ => None,
        };
        found.push(
            equation
                .cloned()
                .ok_or_else(|| format!("{name} has no such equation"))?,
        );
    }
    Ok((!found.is_empty()).then_some(found))
}

/// `using, _n = k` gives a generated variable another name or value.
fn rename_generated(
    context: &SymbolicContext,
    current: SymbolicValue,
    step: &Step<'_>,
) -> Result<SymbolicValue, String> {
    if step.arguments.is_empty() {
        return Err("using needs the new name: using, _n = k".into());
    }
    let mut current = current;
    for argument in &step.arguments {
        let Expr::Compare {
            op: CompareOp::Eq,
            lhs,
            rhs,
        } = argument
        else {
            return Err("using needs the new name: using, _n = k".into());
        };
        let from = variable("using", lhs)?;
        if !current
            .items()
            .iter()
            .any(|item| item.contains_symbol(&from))
        {
            return Err(format!("the result does not contain {from}"));
        }
        let to = Lowering::new(context, &SymbolicSeeds::default()).expression(rhs)?;
        let replacement = [(SymbolicExpr::Symbol(from), to)];
        current = current.try_map(|expr| {
            context
                .substitute(&expr, &replacement, &NoCancel)
                .map_err(text)
        })?;
    }
    Ok(current)
}

/// `rewrite, exp`: identities only, and then the shortest form unless `raw`.
fn rewrite(
    context: &SymbolicContext,
    expr: &SymbolicExpr,
    step: &Step<'_>,
) -> Result<SymbolicExpr, String> {
    let known = "exp, ln, log, sin, cos, tan, cot, sincos, sinh, cosh, tanh, coth, sinhcosh, \
                 asin, acos, atan, acot, atan2, arg, gamma, fact, sign or Φ";
    let [Expr::Ident(target)] = step.arguments.as_slice() else {
        return Err(format!("rewrite needs a function: {known}"));
    };
    let target = RewriteTarget::from_name(meaning(target))
        .ok_or_else(|| format!("rewrite does not know {target}; use {known}"))?;
    let rewritten = context.rewrite(expr, target, &NoCancel).map_err(text)?;
    let is_requested_form = matches!(target, RewriteTarget::Polar | RewriteTarget::Rectangular);
    if step.has("raw") || is_requested_form {
        return Ok(rewritten);
    }
    let short = simplify_around_calls(context, &rewritten).unwrap_or(rewritten);
    Ok(context.present(&short, &NoCancel).unwrap_or(short))
}

/// Simplify a fraction of function calls as if the calls were names.
fn simplify_around_calls(
    context: &SymbolicContext,
    expr: &SymbolicExpr,
) -> Result<SymbolicExpr, String> {
    fn collect(expr: &SymbolicExpr, calls: &mut BTreeSet<SymbolicExpr>) {
        match expr {
            SymbolicExpr::Call { .. } => {
                calls.insert(expr.clone());
            }
            SymbolicExpr::Add(children) | SymbolicExpr::Mul(children) => {
                children.iter().for_each(|child| collect(child, calls));
            }
            SymbolicExpr::Pow { base, .. } => collect(base, calls),
            _ => {}
        }
    }
    let mut calls = BTreeSet::new();
    collect(expr, &mut calls);
    let names: Vec<_> = calls
        .into_iter()
        .enumerate()
        .map(|(index, call)| (call, SymbolicExpr::symbol(format!("__mc_call{index}"))))
        .collect();
    let back: Vec<_> = names
        .iter()
        .map(|(call, name)| (name.clone(), call.clone()))
        .collect();
    if names.is_empty() {
        return Ok(expr.clone());
    }
    let named = context.substitute(expr, &names, &NoCancel).map_err(text)?;
    let simplified = context.simplify(&named, &NoCancel).map_err(text)?.expr;
    if simplified.node_count() >= named.node_count() {
        return Ok(expr.clone());
    }
    context
        .substitute(&simplified, &back, &NoCancel)
        .map_err(text)
}

/// Fourier transform or its inverse, by default between `t` and `ω`.
fn fourier(
    context: &SymbolicContext,
    expr: &SymbolicExpr,
    step: &Step<'_>,
) -> Result<SymbolicExpr, String> {
    let inverse = step.name == "invfourier";
    let uses = |name: &str| expr.contains_symbol(&Symbol::new(name));
    let (time, frequency) = (Symbol::new("t"), Symbol::new("ω"));
    let latin = Symbol::new("w");
    let mut names = step.arguments.iter();
    let source = match names.next() {
        Some(name) => variable(step.name, name)?,
        None if !inverse => time.clone(),
        None if uses("w") && !uses("ω") => latin.clone(),
        None => frequency.clone(),
    };
    let target = match names.next() {
        Some(name) => variable(step.name, name)?,
        None if inverse => time,
        None if source == frequency || uses("ω") => latin,
        None => frequency,
    };
    if names.next().is_some() {
        return Err(format!("{} accepts two variables", step.name));
    }
    let factor = |name: &str| -> Result<Option<SymbolicExpr>, String> {
        match step.setting(name)? {
            None => Ok(None),
            Some(Expr::Vector(_) | Expr::Matrix { .. }) => {
                Err(format!("{name} must be a single value"))
            }
            Some(value) => Lowering::new(context, &SymbolicSeeds::default())
                .expression(value)
                .map(Some),
        }
    };
    let factors = FourierFactors {
        normalization: factor("nfact")?,
        oscillation: factor("ofact")?,
    };
    context
        .fourier(expr, inverse, (&source, &target), &factors, &NoCancel)
        .map_err(text)
}

/// Execute a keyword that maps directly to an engine command.
fn run(
    context: &mut SymbolicContext,
    expr: &SymbolicExpr,
    step: &Step<'_>,
) -> Result<CommandResult, String> {
    let mut arguments = vec![render_canonical(expr)];
    arguments.extend(argument_texts(step)?);
    let command =
        parse_command(&format!("{}({})", step.name, arguments.join(", "))).map_err(text)?;
    context.execute(&command, &NoCancel).map_err(text)
}

fn single_expression(result: &CommandResult) -> Result<SymbolicExpr, String> {
    result
        .as_expr()
        .cloned()
        .ok_or_else(|| "symbolic command produced no expression result".to_string())
}

/// The free symbol of `expr` when there is exactly one.
fn only_symbol(keyword: &str, expr: &SymbolicExpr) -> Result<Symbol, String> {
    let mut symbols = expr
        .symbols()
        .into_iter()
        .filter(|symbol| symbol.as_str() != "infinity");
    match (symbols.next(), symbols.next()) {
        (Some(symbol), None) => Ok(symbol),
        _ => Err(format!("{keyword} expects a variable")),
    }
}

/// Leading `x`, `x, a` or `x = a` of an argument list.
fn variable_and_point<'a, 'b>(
    context: &SymbolicContext,
    keyword: &str,
    expr: &SymbolicExpr,
    arguments: &'b [&'a Expr],
) -> Result<(Symbol, Option<SymbolicExpr>, &'b [&'a Expr]), String> {
    let point = |expr: &Expr| {
        Lowering::new(context, &SymbolicSeeds::default())
            .expression(expr)
            .map(Some)
    };
    match arguments {
        [] => Ok((only_symbol(keyword, expr)?, None, arguments)),
        [
            Expr::Compare {
                op: CompareOp::Eq,
                lhs,
                rhs,
            },
            rest @ ..,
        ] => Ok((variable(keyword, lhs)?, point(rhs)?, rest)),
        [name, target, rest @ ..] => Ok((variable(keyword, name)?, point(target)?, rest)),
        [name] => Ok((variable(keyword, name)?, None, &[])),
    }
}

fn variable(keyword: &str, expr: &Expr) -> Result<Symbol, String> {
    match expr {
        Expr::Ident(name) if is_valid_identifier(name) => Ok(symbol(name)),
        _ => Err(format!("{keyword} expects a variable name")),
    }
}

fn series(
    context: &SymbolicContext,
    expr: &SymbolicExpr,
    arguments: &[&Expr],
) -> Result<SymbolicExpr, String> {
    let zero = || SymbolicExpr::Exact(ExactRational::zero());
    let (variable, point, order) = match arguments {
        // `series, x, 4` gives an order; a point needs `x = 4`.
        [name @ Expr::Ident(_), order @ Expr::Number(_)] => {
            (variable("series", name)?, zero(), Some(*order))
        }
        _ => {
            let (variable, point, rest) = variable_and_point(context, "series", expr, arguments)?;
            let order = match rest {
                [] => None,
                [order] => Some(*order),
                _ => return Err("series expects a variable, a point and an order".into()),
            };
            (variable, point.unwrap_or_else(zero), order)
        }
    };
    let order = match order {
        None => DEFAULT_SERIES_ORDER,
        Some(Expr::Number(value))
            if value.fract() == 0.0 && (0.0..=f64::from(MAX_SERIES_ORDER)).contains(value) =>
        {
            *value as u32
        }
        Some(_) => {
            return Err(format!(
                "series order must be an integer from 0 to {MAX_SERIES_ORDER}"
            ));
        }
    };
    context
        .series(expr, &variable, &point, order, &NoCancel)
        .map(|result| result.polynomial)
        .map_err(text)
}

fn limit(
    context: &SymbolicContext,
    expr: &SymbolicExpr,
    variable: &Symbol,
    point: &SymbolicExpr,
    direction: LimitDirection,
) -> Result<SymbolicExpr, String> {
    let infinity = || SymbolicExpr::symbol("infinity");
    let result = context
        .limit(expr, variable, point, direction, &NoCancel)
        .map_err(text)?;
    Ok(match result {
        LimitResult::Finite(value) => value,
        LimitResult::PositiveInfinity => infinity(),
        LimitResult::NegativeInfinity => SymbolicExpr::mul(vec![
            SymbolicExpr::Exact(ExactRational::integer(-1).map_err(text)?),
            infinity(),
        ])
        .map_err(text)?,
        LimitResult::ComplexInfinity | LimitResult::DoesNotExist => SymbolicExpr::symbol(UNDEFINED),
    })
}

fn solve(
    context: &SymbolicContext,
    current: &SymbolicValue,
    step: &Step<'_>,
) -> Result<SymbolicValue, String> {
    let modifier = ["fully", "all", "complex", "real"]
        .into_iter()
        .find(|name| step.has(name))
        .and_then(SolveModifier::from_name)
        .unwrap_or_default();
    let items = current.items();
    let mut unknowns = Vec::new();
    for argument in &step.arguments {
        match argument {
            Expr::Vector(names) => {
                for name in names {
                    unknowns.push(variable("solve", name)?);
                }
            }
            name => unknowns.push(variable("solve", name)?),
        }
    }
    if unknowns.is_empty() {
        // The first name of the equation, as Prime does without an argument.
        unknowns.extend(
            items.iter().find_map(|item| {
                first_symbol(&item.lhs).or_else(|| first_symbol(item.rhs.as_ref()?))
            }),
        );
    }
    let every_value = || Err("the equation holds for every value of the unknown".to_string());
    let none = || Err("no solution was found".to_string());
    let assumed = !context.assumptions().is_empty();
    let filtered = |values: Result<SymbolicValue, String>| match step.modifier("generated") {
        Some(modifier) => restrict_generated(context, values?, &unknowns, modifier.setting),
        None => values,
    };
    match (items.as_slice(), unknowns.as_slice()) {
        (_, []) => Err("equation has no free solution variable".into()),
        ([item], [unknown]) => {
            if !item.contains_symbol(unknown) {
                return Err(format!("the equation does not contain {unknown}"));
            }
            let result = context
                .solve_with_modifier(&item.equation(), unknown, modifier, &NoCancel)
                .map_err(text)?;
            match result {
                SolveResult::Solutions {
                    residual: Some(_), ..
                } => Err("only some of the solutions have a closed form".into()),
                SolveResult::Solutions { roots, .. } if !roots.is_empty() => {
                    let roots = roots.into_iter().map(|root| root.value).collect();
                    let roots = context
                        .admissible_solutions(unknown, roots, &NoCancel)
                        .map_err(text)?;
                    if roots.is_empty() {
                        return Err("no solution fits the assumptions".into());
                    }
                    filtered(Ok(SymbolicValue::from_values(roots)))
                }
                SolveResult::Solutions { .. } | SolveResult::NoSolution => none(),
                SolveResult::Identity { .. } => every_value(),
            }
        }
        _ => {
            let equations: Vec<Equation> = items.iter().map(|item| item.equation()).collect();
            let result = solve_system(context, &equations, &unknowns, modifier)?;
            match result {
                SolveSystemResult::Solutions { solutions, .. } if !solutions.is_empty() => {
                    let mut rows = Vec::with_capacity(solutions.len());
                    for solution in solutions {
                        let row = system_solution(context, solution, &unknowns, step.has("fully"))?;
                        let pairs: Vec<_> = unknowns.iter().cloned().zip(row.clone()).collect();
                        if !assumed || context.admits(&pairs, &NoCancel).map_err(text)? {
                            rows.push(row.into_iter().map(Item::from).collect::<Vec<_>>());
                        }
                    }
                    if rows.is_empty() {
                        return Err("no solution fits the assumptions".into());
                    }
                    filtered(Ok(SymbolicValue(if rows.len() == 1 {
                        Shape::List(rows.remove(0))
                    } else {
                        Shape::Table(rows)
                    })))
                }
                SolveSystemResult::Solutions { .. } | SolveSystemResult::NoSolution => none(),
                SolveSystemResult::Identity { .. } => every_value(),
            }
        }
    }
}

/// Solve a system. When the equations leave unknowns open, the last ones that
/// can be are free.
fn solve_system(
    context: &SymbolicContext,
    equations: &[Equation],
    unknowns: &[Symbol],
    modifier: SolveModifier,
) -> Result<SolveSystemResult, String> {
    let failure = match context.solve_system(equations, unknowns, modifier, &NoCancel) {
        Err(SymbolicError::Unsupported { reason, .. }) if reason.contains("underdetermined") => {
            reason
        }
        other => return other.map_err(text),
    };
    let last = unknowns.len();
    let singles = (0..last).rev().map(|at| at..at + 1);
    let tails = (1..last.saturating_sub(1)).rev().map(|at| at..last);
    for free in singles.chain(tails) {
        let kept: Vec<_> = unknowns
            .iter()
            .enumerate()
            .filter(|(at, _)| !free.contains(at))
            .map(|(_, unknown)| unknown.clone())
            .collect();
        if kept.is_empty() {
            continue;
        }
        if let Ok(found @ SolveSystemResult::Solutions { .. }) =
            context.solve_system(equations, &kept, modifier, &NoCancel)
        {
            return Ok(found);
        }
    }
    Err(failure)
}

/// Values of all unknowns. An unknown that can have any value stands for
/// itself, or for a generated variable such as `_z` in the full solution.
fn system_solution(
    context: &SymbolicContext,
    mut solution: BTreeMap<Symbol, SymbolicExpr>,
    unknowns: &[Symbol],
    fully: bool,
) -> Result<Vec<SymbolicExpr>, String> {
    let generated = |unknown: &Symbol| SymbolicExpr::symbol(format!("_{unknown}"));
    let free: Vec<_> = unknowns
        .iter()
        .filter(|unknown| fully && !solution.contains_key(unknown))
        .map(|unknown| (SymbolicExpr::Symbol(unknown.clone()), generated(unknown)))
        .collect();
    unknowns
        .iter()
        .map(|unknown| {
            let value = solution
                .remove(unknown)
                .unwrap_or_else(|| SymbolicExpr::Symbol(unknown.clone()));
            if free.is_empty() {
                return Ok(value);
            }
            context.substitute(&value, &free, &NoCancel).map_err(text)
        })
        .collect()
}

/// `generated = eval(6)` puts a value into the solutions; a comparison keeps
/// the solutions that still fit the assumptions with it.
fn restrict_generated(
    context: &SymbolicContext,
    solutions: SymbolicValue,
    unknowns: &[Symbol],
    setting: Option<(CompareOp, &Expr)>,
) -> Result<SymbolicValue, String> {
    let Some((op, value)) = setting else {
        return Err("generated needs a condition: generated > 0".into());
    };
    let mut names = BTreeSet::new();
    for item in solutions.items() {
        names.extend(item.lhs.symbols());
    }
    names.retain(|name| name.as_str().starts_with('_'));
    if names.is_empty() {
        return Err("the solution has no generated variable".into());
    }
    let put = |value: &Expr| -> Result<Vec<(SymbolicExpr, SymbolicExpr)>, String> {
        let value = Lowering::new(context, &SymbolicSeeds::default()).expression(value)?;
        Ok(names
            .iter()
            .map(|name| (SymbolicExpr::Symbol(name.clone()), value.clone()))
            .collect())
    };
    let substituted = |values: SymbolicValue, put: &[(SymbolicExpr, SymbolicExpr)]| {
        values.try_map(|expr| context.substitute(&expr, put, &NoCancel).map_err(text))
    };
    let mut scoped = context.clone();
    let mut checked = solutions.clone();
    let mut result = solutions;
    match (op, value) {
        (CompareOp::Eq, Expr::Call { name, args }) if name == "eval" && args.len() == 1 => {
            result = substituted(result, &put(&args[0])?)?;
            checked = result.clone();
        }
        (CompareOp::Eq, Expr::Ident(domain))
            if matches!(domain.as_str(), "real" | "complex" | "integer") =>
        {
            for name in &names {
                scoped
                    .assume_str(&format!("{name} = {domain}"))
                    .map_err(text)?;
            }
        }
        (CompareOp::Eq, value) => checked = substituted(checked, &put(value)?)?,
        (op, value) => {
            let value = expr_to_symbolic_text(value)?;
            for name in &names {
                scoped
                    .assume_str(&format!("{name} {} {value}", comparison_text(op)))
                    .map_err(text)?;
            }
        }
    }
    // One row holds a value for each unknown of a system.
    let width = if unknowns.len() == 1 {
        1
    } else {
        unknowns.len()
    };
    let checked: Vec<SymbolicExpr> = checked
        .items()
        .into_iter()
        .map(|item| item.lhs.clone())
        .collect();
    let mut kept = Vec::new();
    let values: Vec<Item> = result.items().into_iter().cloned().collect();
    for (row, values) in checked.chunks(width).zip(values.chunks(width)) {
        let pairs: Vec<_> = unknowns.iter().cloned().zip(row.iter().cloned()).collect();
        if scoped.admits(&pairs, &NoCancel).map_err(text)? {
            kept.push(values.to_vec());
        }
    }
    Ok(SymbolicValue(match (kept.len(), width) {
        (0, _) => Shape::Single(SymbolicExpr::symbol(UNDEFINED).into()),
        (1, 1) => Shape::Single(kept.remove(0).remove(0)),
        (1, _) => Shape::List(kept.remove(0)),
        (_, 1) => Shape::List(kept.into_iter().flatten().collect()),
        _ => Shape::Table(kept),
    }))
}

fn first_symbol(expr: &SymbolicExpr) -> Option<Symbol> {
    match expr {
        SymbolicExpr::Symbol(symbol) => Some(symbol.clone()),
        SymbolicExpr::Add(terms) | SymbolicExpr::Mul(terms) => terms.iter().find_map(first_symbol),
        SymbolicExpr::Pow { base, exponent } => {
            first_symbol(base).or_else(|| first_symbol(exponent))
        }
        SymbolicExpr::Call { args, .. } => args.iter().find_map(first_symbol),
        SymbolicExpr::Quantity { magnitude, .. } => first_symbol(magnitude),
        SymbolicExpr::Exact(_) | SymbolicExpr::Approx(_) | SymbolicExpr::Constant(_) => None,
    }
}

/// Translation of worksheet expressions into engine expressions.
///
/// Calculus operators and calls of worksheet functions are evaluated first and
/// stand in the remaining expression as placeholder names.
struct Lowering<'a> {
    context: &'a SymbolicContext,
    seeds: &'a SymbolicSeeds,
    /// Functions being expanded; a recursive call stays unevaluated.
    expanding: Vec<String>,
    /// Names that stand for themselves here: operator variables and function
    /// parameters.
    bound: Vec<String>,
    placeholders: usize,
    evaluated_operator: bool,
    evaluated_integral: bool,
    /// Integrals over a pole have their Cauchy principal value.
    principal_value: bool,
    /// Periodic results are whole families (`fully`).
    fully: bool,
    /// Defined names stand for themselves (`explicit`).
    keeps_names: bool,
    /// Values for the body of the function being expanded.
    scopes: Vec<&'a BTreeMap<String, Known>>,
    /// Whether a decimal number was met.
    decimal: bool,
    /// Decimal numbers stay floating-point numbers.
    approximate: bool,
}

impl<'a> Lowering<'a> {
    fn new(context: &'a SymbolicContext, seeds: &'a SymbolicSeeds) -> Self {
        Self {
            context,
            seeds,
            expanding: Vec::new(),
            bound: Vec::new(),
            placeholders: 0,
            evaluated_operator: false,
            evaluated_integral: false,
            principal_value: false,
            fully: false,
            keeps_names: false,
            scopes: Vec::new(),
            decimal: false,
            approximate: false,
        }
    }

    fn value(&mut self, expr: &Expr) -> Result<SymbolicValue, String> {
        if let Expr::Call { name, args } = expr
            && let Some(value) = match self.variables_call(name, args)? {
                Some(value) => Some(value),
                None => self.analysis_call(name, args)?,
            }
        {
            return Ok(value);
        }
        Ok(SymbolicValue(match expr {
            Expr::Vector(items) => Shape::List(
                items
                    .iter()
                    .map(|item| self.item(item))
                    .collect::<Result<Vec<_>, _>>()?,
            ),
            Expr::Matrix { cols, data, .. } if *cols > 0 => Shape::Table(
                data.chunks(*cols)
                    .map(|row| row.iter().map(|item| self.item(item)).collect())
                    .collect::<Result<Vec<_>, _>>()?,
            ),
            other => Shape::Single(self.item(other)?),
        }))
    }

    /// Value of `getVariables(F)` or `hasVariables(F, x, y)`.
    fn variables_call(
        &mut self,
        name: &str,
        args: &[Expr],
    ) -> Result<Option<SymbolicValue>, String> {
        let name = meaning(name);
        let is_list = match name {
            "getVariables" => true,
            "hasVariables" => false,
            _ => return Ok(None),
        };
        if self.seeds.functions.contains_key(name) {
            return Ok(None);
        }
        let (expr, wanted) = match args {
            [expr, wanted @ ..] if !is_list || wanted.is_empty() => (expr, wanted),
            _ => return Err(format!("{name} needs an expression")),
        };
        let wanted = wanted.iter().map(|wanted| variable(name, wanted));
        let wanted = wanted.collect::<Result<Vec<_>, _>>()?;
        let found = self.variables(expr)?;
        if is_list {
            let found = found.into_iter().map(SymbolicExpr::Symbol);
            return Ok(Some(SymbolicValue(Shape::List(
                found.map(Item::from).collect(),
            ))));
        }
        let has = if wanted.is_empty() {
            !found.is_empty()
        } else {
            wanted.iter().all(|symbol| found.contains(symbol))
        };
        let answer = ExactRational::integer(i128::from(has)).map_err(text)?;
        Ok(Some(SymbolicValue::from_values(vec![SymbolicExpr::Exact(
            answer,
        )])))
    }

    /// Value of `discontPoints(F, x)`, `localMinima(F, x, a, b)` and the other
    /// functions that analyse a function of one variable.
    fn analysis_call(
        &mut self,
        name: &str,
        args: &[Expr],
    ) -> Result<Option<SymbolicValue>, String> {
        use Extremum::{Maximum, Minimum};
        use ExtremumScope::{Global, Local};
        let name = meaning(name);
        let extrema: &[(Extremum, ExtremumScope)] = match name {
            "discontPoints" | "isContinuous" => &[],
            "localExtrema" => &[(Minimum, Local), (Maximum, Local)],
            "localMinima" => &[(Minimum, Local)],
            "localMaxima" => &[(Maximum, Local)],
            "globalExtrema" => &[(Minimum, Global), (Maximum, Global)],
            "globalMinima" => &[(Minimum, Global)],
            "globalMaxima" => &[(Maximum, Global)],
            _ => return Ok(None),
        };
        if self.seeds.functions.contains_key(name) {
            return Ok(None);
        }
        let (function, unknown, ends) = match args {
            [function, unknown] => (function, unknown, None),
            [function, unknown, low, high] => (function, unknown, Some((low, high))),
            _ => {
                return Err(format!(
                    "{name} needs an expression, its variable and maybe an interval: \
                     {name}(F, x, a, b)"
                ));
            }
        };
        let symbol = variable(name, unknown)?;
        // The name of a function stands for its value at the variable.
        let called = match function {
            Expr::Ident(function) if self.seeds.functions.contains_key(meaning(function)) => {
                Some(Expr::Call {
                    name: function.clone(),
                    args: vec![unknown.clone()],
                })
            }
            _ => None,
        };
        let function = called.as_ref().unwrap_or(function);
        let function = self.expression_over(symbol.as_str(), function)?;
        let ends = match ends {
            Some((low, high)) => Some((self.expression(low)?, self.expression(high)?)),
            None => None,
        };
        let interval = ends.as_ref().map(|(low, high)| (low, high));
        self.evaluated_operator = true;
        let none = || SymbolicExpr::symbol(UNDEFINED);
        if extrema.is_empty() {
            let points = self
                .context
                .discontinuities(&function, &symbol, interval, self.fully, &NoCancel)
                .map_err(text)?;
            if name == "isContinuous" {
                let is_continuous = i128::from(points.is_empty());
                let answer = ExactRational::integer(is_continuous).map_err(text)?;
                return Ok(Some(SymbolicValue::from_values(vec![SymbolicExpr::Exact(
                    answer,
                )])));
            }
            let points = if points.is_empty() {
                vec![none()]
            } else {
                points
            };
            return Ok(Some(SymbolicValue(Shape::List(
                points.into_iter().map(Item::from).collect(),
            ))));
        }
        let mut rows: Vec<Vec<Item>> = Vec::new();
        for kind in extrema {
            let found = self
                .context
                .extrema(&function, &symbol, interval, *kind, self.fully, &NoCancel)
                .map_err(text)?;
            for (point, value) in found {
                let row = vec![Item::from(point), Item::from(value)];
                // A constant is its own minimum and maximum.
                if !rows.contains(&row) {
                    rows.push(row);
                }
            }
        }
        Ok(Some(SymbolicValue(if rows.is_empty() {
            Shape::List(vec![Item::from(none())])
        } else {
            Shape::Table(rows)
        })))
    }

    /// Variables in the value of `expr`, or in the body of a function given by
    /// its name.
    fn variables(&mut self, expr: &Expr) -> Result<BTreeSet<Symbol>, String> {
        let seeds = self.seeds;
        let outer = self.bound.len();
        let value = match expr {
            Expr::Ident(name) if let Some((params, body)) = seeds.functions.get(meaning(name)) => {
                self.bound.extend_from_slice(params);
                self.value(body)
            }
            expr => self.value(expr),
        };
        let bound = self.bound.split_off(outer);
        let value = value?;
        let sides = value.items().into_iter().flat_map(|item| {
            let rhs = item.rhs.iter().flat_map(SymbolicExpr::symbols);
            item.lhs.symbols().into_iter().chain(rhs)
        });
        let is_unit = |symbol: &Symbol| {
            let (base, label) = NameLabel::split(symbol.as_str());
            label == Some(NameLabel::Unit)
                || seeds.units_and_constants
                    && !seeds.defined.contains(base)
                    && !bound.iter().any(|name| name == base)
                    && mathcrab_core::lookup_unit_info(base).is_some()
        };
        Ok(sides.filter(|symbol| !is_unit(symbol)).collect())
    }

    fn item(&mut self, expr: &Expr) -> Result<Item, String> {
        match expr {
            Expr::Compare {
                op: CompareOp::Eq,
                lhs,
                rhs,
            } => Ok(Item {
                lhs: self.expression(lhs)?,
                rhs: Some(self.expression(rhs)?),
                order: TermOrder::default(),
                entered: None,
            }),
            other => self.expression(other).map(Item::from),
        }
    }

    fn expression(&mut self, expr: &Expr) -> Result<SymbolicExpr, String> {
        if let Some(value) = self.evaluate_operator(expr)? {
            return Ok(value);
        }
        let mut operands = Vec::new();
        let skeleton = self.skeleton(expr, &mut operands)?;
        let source = expr_to_symbolic_text(skeleton.as_ref().unwrap_or(expr))?;
        let parsed = parse_symbolic(&source).map_err(text)?;
        self.substitute(&parsed, &operands)
    }

    /// [`expression`](Self::expression) where `var` stands for itself.
    fn expression_over(&mut self, var: &str, expr: &Expr) -> Result<SymbolicExpr, String> {
        self.bound.push(meaning(var).to_string());
        let value = self.expression(expr);
        self.bound.pop();
        value
    }

    fn substitute(
        &self,
        expr: &SymbolicExpr,
        replacements: &[(SymbolicExpr, SymbolicExpr)],
    ) -> Result<SymbolicExpr, String> {
        if replacements.is_empty() {
            return Ok(expr.clone());
        }
        self.context
            .substitute(expr, replacements, &NoCancel)
            .map_err(text)
    }

    fn placeholder(&mut self) -> String {
        self.placeholders += 1;
        format!("__mc_operand{}", self.placeholders)
    }

    /// Copy of `expr` with evaluated operators replaced by placeholders, or
    /// `None` when it contains none.
    fn skeleton(
        &mut self,
        expr: &Expr,
        operands: &mut Vec<(SymbolicExpr, SymbolicExpr)>,
    ) -> Result<Option<Expr>, String> {
        if let Expr::Number(number) = expr
            && number.fract() != 0.0
        {
            self.decimal = true;
            if self.approximate {
                let name = self.placeholder();
                let value = SymbolicExpr::approx(*number).map_err(text)?;
                operands.push((SymbolicExpr::symbol(name.as_str()), value));
                return Ok(Some(Expr::Ident(name)));
            }
        }
        if let Some(value) = self.evaluate_operator(expr)? {
            let name = self.placeholder();
            operands.push((SymbolicExpr::symbol(name.as_str()), value));
            return Ok(Some(Expr::Ident(name)));
        }
        let mut pair = |lhs: &Expr, rhs: &Expr| -> Result<Option<[Box<Expr>; 2]>, String> {
            let left = self.skeleton(lhs, operands)?;
            let right = self.skeleton(rhs, operands)?;
            Ok((left.is_some() || right.is_some()).then(|| {
                [
                    Box::new(left.unwrap_or_else(|| lhs.clone())),
                    Box::new(right.unwrap_or_else(|| rhs.clone())),
                ]
            }))
        };
        Ok(match expr {
            Expr::Binary { op, lhs, rhs } => {
                pair(lhs, rhs)?.map(|[lhs, rhs]| Expr::Binary { op: *op, lhs, rhs })
            }
            Expr::Compare { op, lhs, rhs } => {
                pair(lhs, rhs)?.map(|[lhs, rhs]| Expr::Compare { op: *op, lhs, rhs })
            }
            Expr::Neg(inner) => self
                .skeleton(inner, operands)?
                .map(|inner| Expr::Neg(Box::new(inner))),
            Expr::Call { name, args } => {
                let mut changed = false;
                let mut rebuilt = Vec::with_capacity(args.len());
                for arg in args {
                    let skeleton = self.skeleton(arg, operands)?;
                    changed |= skeleton.is_some();
                    rebuilt.push(skeleton.unwrap_or_else(|| arg.clone()));
                }
                changed.then(|| Expr::Call {
                    name: name.clone(),
                    args: rebuilt,
                })
            }
            _ => None,
        })
    }

    /// Value of a calculus operator or worksheet function call.
    fn evaluate_operator(&mut self, expr: &Expr) -> Result<Option<SymbolicExpr>, String> {
        let value = match expr {
            Expr::Derivative { var, order, body }
            | Expr::PartialDerivative { var, order, body } => {
                let order = match order {
                    Some(order) => self.derivative_order(order)?,
                    None => 1,
                };
                let body = self.expression_over(var, body)?;
                self.context
                    .differentiate(&body, &symbol(var), order, &NoCancel)
                    .map_err(text)?
            }
            Expr::Integral {
                var,
                lower,
                upper,
                body,
                ..
            } => {
                let body = self.expression_over(var, body)?;
                let lower = self.expression(lower)?;
                let upper = self.expression(upper)?;
                self.evaluated_integral = true;
                let var = symbol(var);
                let value = if self.principal_value {
                    self.context
                        .principal_value(&body, &var, (&lower, &upper), &NoCancel)
                } else {
                    self.context
                        .integrate(&body, &var, Some(&lower), Some(&upper), &NoCancel)
                };
                match value {
                    Err(SymbolicError::Unsupported { reason, .. })
                        if reason == DIVERGENT_INTEGRAL =>
                    {
                        SymbolicExpr::symbol(UNDEFINED)
                    }
                    value => value.map_err(text)?,
                }
            }
            Expr::Limit {
                var,
                target,
                direction,
                body,
            } => {
                let body = self.expression_over(var, body)?;
                let target = self.expression(target)?;
                let direction = match direction {
                    CoreDirection::TwoSided => LimitDirection::Both,
                    CoreDirection::Left => LimitDirection::Left,
                    CoreDirection::Right => LimitDirection::Right,
                };
                limit(self.context, &body, &symbol(var), &target, direction)?
            }
            // The antiderivative has no operator of its own in the worksheet.
            Expr::Call { name, args }
                if matches!(name.as_str(), "integrate" | "integral")
                    && !self.seeds.functions.contains_key(name) =>
            {
                let [body, Expr::Ident(var)] = args.as_slice() else {
                    return Ok(None);
                };
                let body = self.expression_over(var, body)?;
                self.context
                    .integrate(&body, &symbol(var), None, None, &NoCancel)
                    .map_err(text)?
            }
            Expr::Call { name, args } => {
                let name = meaning(name);
                if let Some(value) = self.expand_function(name, args)? {
                    return Ok(Some(value));
                }
                match self.prime_derivative(name, args)? {
                    Some(value) => value,
                    None => return Ok(None),
                }
            }
            Expr::Ident(name)
                if let name = meaning(name)
                    && !self.keeps_names
                    && !self.bound.iter().any(|bound| bound == name)
                    && let Some(known) = self.known(name) =>
            {
                self.decimal |= known.decimal;
                if known.decimal && self.approximate {
                    let value = self.context.float(&known.expr, None, &NoCancel);
                    return value.map(Some).map_err(text);
                }
                return Ok(Some(known.expr.clone()));
            }
            Expr::Ident(name) => {
                let base = NameLabel::base(name);
                let hidden = !self.seeds.units_and_constants
                    || self.seeds.defined.contains(base)
                    || self.bound.iter().any(|bound| bound == meaning(name));
                return match unit_text(base) {
                    Some(unit) if !hidden => parse_symbolic(&unit).map(Some).map_err(text),
                    _ => Ok(None),
                };
            }
            _ => return Ok(None),
        };
        self.evaluated_operator = true;
        Ok(Some(value))
    }

    /// Value of a name here.
    fn known(&self, name: &str) -> Option<&'a Known> {
        let values = self.scopes.last().copied().unwrap_or(&self.seeds.values);
        values.get(name)
    }

    fn derivative_order(&mut self, order: &Expr) -> Result<u32, String> {
        match self.expression(order)? {
            SymbolicExpr::Exact(value) => value
                .as_integer()
                .and_then(|order| u32::try_from(order).ok())
                .ok_or_else(|| "the derivative order must be a nonnegative integer".to_string()),
            _ => Err("the derivative order must be a nonnegative integer".into()),
        }
    }

    /// Value of `f′(argument)` for a function `f` and an undefined `f′`.
    fn prime_derivative(
        &mut self,
        name: &str,
        args: &[Expr],
    ) -> Result<Option<SymbolicExpr>, String> {
        let functions = &self.seeds.functions;
        if functions.contains_key(name) {
            return Ok(None);
        }
        let Some((base, order)) = prime_derivative_bases(name).find(|(base, _)| {
            functions.contains_key(*base) || BuiltinFunction::from_name(base).is_some()
        }) else {
            return Ok(None);
        };
        let arity = functions.get(base).map_or(1, |(params, _)| params.len());
        let ([argument], 1) = (args, arity) else {
            return Err(format!("{name} needs a function of one argument"));
        };
        let slot = self.placeholder();
        let body = self.expression(&Expr::Call {
            name: base.to_string(),
            args: vec![Expr::Ident(slot.clone())],
        })?;
        let derivative = self
            .context
            .differentiate(&body, &symbol(&slot), order, &NoCancel)
            .map_err(text)?;
        let argument = self.expression(argument)?;
        self.substitute(
            &derivative,
            &[(SymbolicExpr::symbol(slot.as_str()), argument)],
        )
        .map(Some)
    }

    fn expand_function(
        &mut self,
        name: &str,
        args: &[Expr],
    ) -> Result<Option<SymbolicExpr>, String> {
        let seeds = self.seeds;
        let Some((params, body)) = seeds.functions.get(name) else {
            return Ok(None);
        };
        // `explicit` has put the listed functions in place already.
        if self.keeps_names {
            return Ok(None);
        }
        if params.len() != args.len() || self.expanding.iter().any(|active| active == name) {
            return Ok(None);
        }
        let arguments = args
            .iter()
            .map(|arg| self.expression(arg))
            .collect::<Result<Vec<_>, _>>()?;
        self.expanding.push(name.to_string());
        let scope = seeds.captured.get(name);
        self.scopes.extend(scope);
        let expanded = self.expand_body(params, body, args, &arguments);
        if scope.is_some() {
            self.scopes.pop();
        }
        self.expanding.pop();
        expanded.map(Some)
    }

    fn expand_body(
        &mut self,
        params: &[String],
        body: &Expr,
        args: &[Expr],
        arguments: &[SymbolicExpr],
    ) -> Result<SymbolicExpr, String> {
        // Evaluating the body first gives `g(2)` its meaning for
        // `g(x) := d/dx sin(x)`, and leaves no bound variable to capture.
        let outer = self.bound.len();
        self.bound.extend_from_slice(params);
        let value = self.expression(body);
        self.bound.truncate(outer);
        match value {
            Ok(value) => {
                let mut inward = Vec::with_capacity(params.len());
                let mut outward = Vec::with_capacity(params.len());
                for (param, argument) in params.iter().zip(arguments) {
                    let slot = SymbolicExpr::symbol(self.placeholder().as_str());
                    inward.push((SymbolicExpr::symbol(param.as_str()), slot.clone()));
                    outward.push((slot, argument.clone()));
                }
                inward.extend(outward);
                self.substitute(&value, &inward)
            }
            // Some operators need the values of the arguments.
            Err(error) => {
                let bindings = params.iter().map(String::as_str).zip(args).collect();
                match bind(body, &bindings) {
                    Some(bound) => self.expression(&bound).map_err(|_| error),
                    None => Err(error),
                }
            }
        }
    }
}

/// Replace parameters by argument expressions, or `None` where that would
/// change the meaning of a bound variable.
fn bind(expr: &Expr, bindings: &BTreeMap<&str, &Expr>) -> Option<Expr> {
    let boxed = |inner: &Expr| bind(inner, bindings).map(Box::new);
    // Inside an operator its variable hides a parameter of the same name.
    let scoped = |var: &str, body: &Expr| {
        let mut inner = bindings.clone();
        inner.remove(meaning(var));
        let captured = inner.values().any(|value| mentions(value, var));
        (!captured).then(|| bind(body, &inner).map(Box::new))?
    };
    Some(match expr {
        Expr::Ident(name) => bindings
            .get(meaning(name))
            .map_or_else(|| expr.clone(), |value| (*value).clone()),
        Expr::Neg(inner) => Expr::Neg(boxed(inner)?),
        Expr::Binary { op, lhs, rhs } => Expr::Binary {
            op: *op,
            lhs: boxed(lhs)?,
            rhs: boxed(rhs)?,
        },
        Expr::Compare { op, lhs, rhs } => Expr::Compare {
            op: *op,
            lhs: boxed(lhs)?,
            rhs: boxed(rhs)?,
        },
        Expr::Call { name, args } => Expr::Call {
            name: name.clone(),
            args: args
                .iter()
                .map(|arg| bind(arg, bindings))
                .collect::<Option<Vec<_>>>()?,
        },
        Expr::Derivative { var, .. } | Expr::PartialDerivative { var, .. }
            if bindings.contains_key(meaning(var)) =>
        {
            return None;
        }
        Expr::Derivative { var, order, body } => Expr::Derivative {
            var: var.clone(),
            order: match order {
                Some(order) => Some(boxed(order)?),
                None => None,
            },
            body: scoped(var, body)?,
        },
        Expr::PartialDerivative { var, order, body } => Expr::PartialDerivative {
            var: var.clone(),
            order: match order {
                Some(order) => Some(boxed(order)?),
                None => None,
            },
            body: scoped(var, body)?,
        },
        Expr::Integral {
            var,
            lower,
            upper,
            body,
            algorithm,
        } => Expr::Integral {
            var: var.clone(),
            lower: boxed(lower)?,
            upper: boxed(upper)?,
            body: scoped(var, body)?,
            algorithm: *algorithm,
        },
        Expr::Limit {
            var,
            target,
            direction,
            body,
        } => Expr::Limit {
            var: var.clone(),
            target: boxed(target)?,
            direction: *direction,
            body: scoped(var, body)?,
        },
        Expr::Number(_) | Expr::Bool(_) => expr.clone(),
        _ => return None,
    })
}

/// Prime factors of a number, such as `2^2*3/5`. `None` when it has a factor
/// too large to find.
fn prime_factors(number: ExactRational) -> Option<String> {
    let product = |value: i128| {
        let mut rest = value.unsigned_abs();
        let mut factors = Vec::new();
        let mut divisor = 2_u128;
        while divisor * divisor <= rest {
            if divisor > 1_000_000 {
                return None;
            }
            let mut power = 0;
            while rest.is_multiple_of(divisor) {
                rest /= divisor;
                power += 1;
            }
            match power {
                0 => {}
                1 => factors.push(divisor.to_string()),
                power => factors.push(format!("{divisor}^{power}")),
            }
            divisor += if divisor == 2 { 1 } else { 2 };
        }
        if rest != 1 || factors.is_empty() {
            factors.push(rest.to_string());
        }
        Some(factors)
    };
    let above = product(number.numerator_i128())?;
    let sign = if number.is_negative() { "-" } else { "" };
    let above = format!("{sign}{}", above.join("*"));
    if number.is_integer() {
        return Some(above);
    }
    let below = product(number.denominator_i128())?;
    Some(match below.as_slice() {
        [one] => format!("{above}/{one}"),
        many => format!("{above}/({})", many.join("*")),
    })
}

/// `expr` with the names listed behind `explicit` replaced by their
/// definitions as entered, or `None` when there is nothing to replace.
fn with_listed_definitions(expr: &Expr, steps: &[Step<'_>], seeds: &SymbolicSeeds) -> Option<Expr> {
    let mut listed = BTreeSet::new();
    for argument in steps
        .iter()
        .filter(|step| step.name == "explicit")
        .flat_map(|step| &step.arguments)
    {
        match argument {
            Expr::Ident(name) if name == "ALL" => {
                let names = seeds.entered.keys().chain(seeds.functions.keys());
                listed.extend(names.map(String::as_str));
            }
            Expr::Ident(name) => {
                listed.insert(meaning(name));
            }
            _ => {}
        }
    }
    let mut result: Option<Expr> = None;
    // A definition can use other listed names, but a name is replaced once.
    while !listed.is_empty() {
        let current = result.as_ref().unwrap_or(expr);
        let round: Vec<_> = listed
            .iter()
            .copied()
            .filter(|name| mentions(current, name) || calls(current, name))
            .collect();
        let bindings: BTreeMap<_, _> = round
            .iter()
            .filter_map(|name| Some((*name, seeds.entered.get(*name)?)))
            .collect();
        if round.is_empty() {
            break;
        }
        let mut next = bind(current, &bindings)?;
        for name in &round {
            if let Some((params, body)) = seeds.functions.get(*name) {
                next = with_function_body(&next, name, params, body)?;
            }
        }
        result = Some(next);
        for name in round {
            listed.remove(name);
        }
    }
    result
}

/// Whether `expr` calls the function `name` outside of an operator.
fn calls(expr: &Expr, name: &str) -> bool {
    match expr {
        Expr::Call { name: found, args } => {
            meaning(found) == name || args.iter().any(|arg| calls(arg, name))
        }
        Expr::Neg(inner) => calls(inner, name),
        Expr::Binary { lhs, rhs, .. } | Expr::Compare { lhs, rhs, .. } => {
            calls(lhs, name) || calls(rhs, name)
        }
        _ => false,
    }
}

/// `expr` with every call of `name` replaced by the body of the function.
fn with_function_body(expr: &Expr, name: &str, params: &[String], body: &Expr) -> Option<Expr> {
    let inside = |expr: &Expr| with_function_body(expr, name, params, body);
    let boxed = |expr: &Expr| inside(expr).map(Box::new);
    Some(match expr {
        Expr::Call { name: found, args } => {
            let args = args.iter().map(inside).collect::<Option<Vec<_>>>()?;
            if meaning(found) == name && args.len() == params.len() {
                bind(
                    body,
                    &params.iter().map(String::as_str).zip(&args).collect(),
                )?
            } else {
                Expr::Call {
                    name: found.clone(),
                    args,
                }
            }
        }
        Expr::Neg(inner) => Expr::Neg(boxed(inner)?),
        Expr::Binary { op, lhs, rhs } => Expr::Binary {
            op: *op,
            lhs: boxed(lhs)?,
            rhs: boxed(rhs)?,
        },
        Expr::Compare { op, lhs, rhs } => Expr::Compare {
            op: *op,
            lhs: boxed(lhs)?,
            rhs: boxed(rhs)?,
        },
        other => other.clone(),
    })
}

/// Worksheet text of an expression exactly as entered, or `None` for forms
/// that are not written on one line. `outside` is the binding strength of the
/// operator around it.
fn entered_text(expr: &Expr, outside: u8) -> Option<String> {
    let (text, strength) = match expr {
        // The debug form writes small and large numbers with an exponent.
        Expr::Number(value) => (format!("{value:?}").trim_end_matches(".0").to_string(), 5),
        Expr::Ident(name) => (name.clone(), 5),
        Expr::Neg(inner) => (format!("-{}", entered_text(inner, 2)?), 1),
        Expr::Binary { op, lhs, rhs } => {
            // Strength, and what each side needs to go without parentheses.
            let (symbol, strength, left, right) = match op {
                BinOp::Add => (" + ", 1, 1, 1),
                BinOp::Sub => (" - ", 1, 1, 2),
                BinOp::Mul => ("*", 2, 2, 2),
                BinOp::Div => ("/", 2, 2, 3),
                BinOp::Pow => ("^", 4, 5, 4),
            };
            let (lhs, rhs) = (entered_text(lhs, left)?, entered_text(rhs, right)?);
            (format!("{lhs}{symbol}{rhs}"), strength)
        }
        Expr::Compare {
            op: CompareOp::Eq,
            lhs,
            rhs,
        } => (
            format!("{} == {}", entered_text(lhs, 1)?, entered_text(rhs, 1)?),
            0,
        ),
        Expr::Call { name, args } => {
            let args: Option<Vec<_>> = args.iter().map(|arg| entered_text(arg, 0)).collect();
            (format!("{name}({})", args?.join(", ")), 5)
        }
        _ => return None,
    };
    Some(if strength < outside {
        format!("({text})")
    } else {
        text
    })
}

/// Whether every call in `expr` is of a function the engine works with.
fn calls_only_known_functions(expr: &SymbolicExpr) -> bool {
    match expr {
        SymbolicExpr::Call { function, args } => {
            mathcrab_symbolic::is_known_function(&function.name())
                && args.iter().all(calls_only_known_functions)
        }
        SymbolicExpr::Add(children) | SymbolicExpr::Mul(children) => {
            children.iter().all(calls_only_known_functions)
        }
        SymbolicExpr::Pow { base, exponent } => {
            calls_only_known_functions(base) && calls_only_known_functions(exponent)
        }
        SymbolicExpr::Quantity { magnitude, .. } => calls_only_known_functions(magnitude),
        _ => true,
    }
}

/// Whether a keyword argument contains a decimal number.
fn has_decimal(expr: &Expr) -> bool {
    match expr {
        Expr::Number(value) => value.fract() != 0.0,
        Expr::Neg(inner) => has_decimal(inner),
        Expr::Binary { lhs, rhs, .. } | Expr::Compare { lhs, rhs, .. } => {
            has_decimal(lhs) || has_decimal(rhs)
        }
        Expr::Call { args, .. } => args.iter().any(has_decimal),
        _ => false,
    }
}

/// Whether `name` may occur in `expr`; unknown forms count as mentioning it.
fn mentions(expr: &Expr, name: &str) -> bool {
    match expr {
        Expr::Ident(found) => meaning(found) == meaning(name),
        Expr::Number(_) | Expr::Bool(_) => false,
        Expr::Neg(inner) => mentions(inner, name),
        Expr::Binary { lhs, rhs, .. } => mentions(lhs, name) || mentions(rhs, name),
        Expr::Call { args, .. } => args.iter().any(|arg| mentions(arg, name)),
        _ => true,
    }
}

/// Convert a worksheet expression without calculus operators into engine
/// source text.
pub fn expr_to_symbolic_text(expr: &Expr) -> Result<String, String> {
    match expr {
        Expr::Number(value) => {
            if !value.is_finite() {
                return Err("symbolic expressions require finite numbers".into());
            }
            Ok(value.to_string())
        }
        Expr::Bool(flag) => Ok(if *flag { "true" } else { "false" }.into()),
        Expr::String(_) => Err("strings are not supported in symbolic evaluation".into()),
        Expr::AffineQuantity { .. } => {
            Err("affine temperatures are not supported in symbolic evaluation".into())
        }
        Expr::Ident(name) => Ok(match meaning(name) {
            "π" => "pi".into(),
            "∞" => "infinity".into(),
            other => other.into(),
        }),
        Expr::Neg(inner) => Ok(format!("(-({}))", expr_to_symbolic_text(inner)?)),
        Expr::Not(_) => Err("logical not is not supported in symbolic evaluation".into()),
        Expr::Call { name, args } => {
            let args = args
                .iter()
                .map(expr_to_symbolic_text)
                .collect::<Result<Vec<_>, _>>()?;
            Ok(match (meaning(name), args.as_slice()) {
                ("conjugate", _) => format!("conj({})", args.join(", ")),
                // The engine takes the ordinate first.
                ("atan2", [x, y]) => format!("atan2({y}, {x})"),
                ("log", [x, base]) => format!("(log({x})/log({base}))"),
                (name, _) => format!("{name}({})", args.join(", ")),
            })
        }
        Expr::Binary { op, lhs, rhs } => {
            let symbol = match op {
                BinOp::Add => "+",
                BinOp::Sub => "-",
                BinOp::Mul => "*",
                BinOp::Div => "/",
                BinOp::Pow => "^",
            };
            Ok(format!(
                "({} {symbol} {})",
                expr_to_symbolic_text(lhs)?,
                expr_to_symbolic_text(rhs)?
            ))
        }
        Expr::Compare {
            op: CompareOp::Eq,
            lhs,
            rhs,
        } => Ok(format!(
            "({} == {})",
            expr_to_symbolic_text(lhs)?,
            expr_to_symbolic_text(rhs)?
        )),
        Expr::Compare { .. } | Expr::Logical { .. } => {
            Err("comparisons other than equality are not supported in symbolic evaluation".into())
        }
        Expr::Vector(_)
        | Expr::Matrix { .. }
        | Expr::Range { .. }
        | Expr::Index { .. }
        | Expr::Derivative { .. }
        | Expr::PartialDerivative { .. }
        | Expr::Integral { .. }
        | Expr::Summation { .. }
        | Expr::Product { .. }
        | Expr::Gradient { .. }
        | Expr::Limit { .. }
        | Expr::Program(_) => {
            Err("this expression form is not supported in symbolic evaluation".into())
        }
    }
}

fn expr_to_symbolic_argument(expr: &Expr) -> Result<String, String> {
    let Expr::Compare { op, lhs, rhs } = expr else {
        return expr_to_symbolic_text(expr);
    };
    Ok(format!(
        "{} {} {}",
        expr_to_symbolic_text(lhs)?,
        comparison_text(*op),
        expr_to_symbolic_text(rhs)?
    ))
}

const fn comparison_text(op: CompareOp) -> &'static str {
    match op {
        CompareOp::Eq => "=",
        CompareOp::Ne => "!=",
        CompareOp::Lt => "<",
        CompareOp::Le => "<=",
        CompareOp::Gt => ">",
        CompareOp::Ge => ">=",
    }
}

/// Replace the engine names of `π` and `∞` by their symbols.
fn worksheet_glyphs(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find(|c: char| c.is_alphabetic() || c == '_') {
        out.push_str(&rest[..start]);
        let word = &rest[start..];
        let end = word
            .find(|c: char| !(c.is_alphanumeric() || matches!(c, '_' | '\'' | '′')))
            .unwrap_or(word.len());
        out.push_str(match &word[..end] {
            "pi" => "π",
            "infinity" => "∞",
            other => other,
        });
        rest = &word[end..];
    }
    out.push_str(rest);
    out
}
