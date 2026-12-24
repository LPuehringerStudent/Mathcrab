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
    BuiltinFunction, CommandResult, Domain, Equation, ExactRational, LimitDirection, LimitResult,
    NoCancel, RewriteTarget, SolveModifier, SolveResult, SolveSystemResult, Symbol,
    SymbolicContext, SymbolicError, SymbolicExpr, format_dimension_unit, parse_command,
    parse_symbolic, render_canonical,
};

use crate::settings::CalculationSettings;

pub mod display;

use display::{TermOrder, render_worksheet_ordered};

/// Series order when the statement gives none.
const DEFAULT_SERIES_ORDER: u32 = 6;

/// Largest series order accepted from a worksheet.
const MAX_SERIES_ORDER: u32 = 64;

/// Name shown for a limit that does not exist.
const UNDEFINED: &str = "undefined";

/// Worksheet definitions visible to a symbolic evaluation.
///
/// Scalar definitions (`a := 2`, `b := a + 1`) are used by `explicit`; user
/// functions (`f(x) := x^2`) and names defined by a symbolic evaluation
/// (`a := (x + 1)^2 → expand`) are expanded wherever they are used.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SymbolicSeeds {
    /// Symbolic scalar definitions keyed by name in reading order.
    pub scalars: BTreeMap<Symbol, SymbolicExpr>,
    /// User-defined worksheet functions keyed by name with parameter names and
    /// the definition body.
    pub functions: BTreeMap<String, (Vec<String>, Expr)>,
    /// Scalars defined by a symbolic evaluation. They stand for their
    /// expression without `explicit`.
    pub expanded: BTreeSet<String>,
    /// Names of units and constants stand for their values, so that
    /// `1 km + 1 m` is `1001·m`. Otherwise they are names like any other.
    pub units_and_constants: bool,
    /// Names the worksheet defines. They hide units and constants.
    defined: BTreeSet<String>,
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
        self.scalars.remove(&symbol(name));
        self.functions.remove(name);
        self.expanded.remove(name);
    }

    /// Record the definition made by `statement`, resolved before by
    /// [`resolve`](Self::resolve).
    pub fn define_resolved(&mut self, statement: &Statement, resolved: &ResolvedStatement) {
        self.define(&resolved.statement);
        if let Statement::SymbolicChain { base, .. } = statement
            && let Statement::Define { name, .. } | Statement::GlobalDefine { name, .. } = &**base
            && matches!(resolved.symbolic, Some(Ok(_)))
        {
            self.expanded.insert(NameLabel::base(name).to_string());
        }
    }

    /// Record a definition for the symbolic evaluations after it. Statements
    /// that define nothing are ignored.
    pub fn define(&mut self, statement: &Statement) {
        if let Some(name) = statement.defined_name() {
            self.hide(name);
        }
        match statement {
            Statement::Define { name, expr } | Statement::GlobalDefine { name, expr } => {
                let name = NameLabel::base(name);
                self.expanded.remove(name);
                let symbol = Symbol::new(name);
                self.functions.remove(name);
                let definition = expr_to_symbolic_text(expr)
                    .ok()
                    .and_then(|text| parse_symbolic(&text).ok());
                match definition {
                    Some(definition) => {
                        self.scalars.insert(symbol, definition);
                    }
                    None => {
                        self.scalars.remove(&symbol);
                    }
                }
            }
            Statement::DefineFunction { name, params, body } => {
                let name = NameLabel::base(name);
                self.remove(name);
                let params = params
                    .iter()
                    .map(|param| NameLabel::base(param).to_string())
                    .collect();
                self.functions
                    .insert(name.to_string(), (params, body.clone()));
            }
            Statement::SymbolicChain { .. } => {
                let resolved = self.resolve(statement);
                self.define_resolved(statement, &resolved);
            }
            Statement::ShownDefinition { base, .. } => self.define(base),
            Statement::Evaluate(_) | Statement::SymbolicEval { .. } => {
                for name in statement.cleared_names() {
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
}

impl From<SymbolicExpr> for Item {
    fn from(lhs: SymbolicExpr) -> Self {
        Self {
            lhs,
            rhs: None,
            order: TermOrder::default(),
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
    let mut context = SymbolicContext::default();
    for (symbol, definition) in &seeds.scalars {
        // A definition beyond the engine's limits only disables `explicit`.
        let _ = context.define(symbol, definition.clone());
    }
    let steps = stack(keywords);
    // An operator inside the expression may need the assumptions, wherever
    // the statement gives them.
    for step in steps.iter().filter(|step| step.name == "assume") {
        assume(&mut context, step)?;
    }
    let mut lowering = Lowering::new(&context, seeds);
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
    let mut current = lowering.value(expr)?;
    let evaluated_operator = lowering.evaluated_operator;
    let raw = steps.iter().any(|step| step.has("raw"));
    if steps.iter().all(|step| step.name == "assume") {
        if evaluated_operator {
            return if raw {
                Ok(current)
            } else {
                present(&context, current)
            };
        }
        return current.try_map(|expr| Ok(context.simplify(&expr, &NoCancel).map_err(text)?.expr));
    }
    for step in &steps {
        if step.name == "assume" {
            continue;
        }
        current = apply(&mut context, current, step)?;
        current.set_order(match step.name {
            "series" => TermOrder::Series,
            "confrac" => TermOrder::ContinuedFraction,
            _ => TermOrder::Descending,
        });
        if !raw && step.presents_result() {
            current = present(&context, current)?;
        }
    }
    Ok(current)
}

/// Shorten computed results for display. An expression outside the limits of
/// that search is shown as it is.
fn present(context: &SymbolicContext, value: SymbolicValue) -> Result<SymbolicValue, String> {
    value.try_map(|expr| Ok(context.present(&expr, &NoCancel).unwrap_or(expr)))
}

/// A keyword with its arguments and the modifiers attached to it.
struct Step<'a> {
    name: &'a str,
    arguments: Vec<&'a Expr>,
    modifiers: Vec<&'a str>,
}

impl Step<'_> {
    fn has(&self, modifier: &str) -> bool {
        self.modifiers.contains(&modifier)
    }

    /// Whether the result is a computed value rather than a requested form.
    fn presents_result(&self) -> bool {
        matches!(
            self.name,
            "solve"
                | "limit"
                | "diff"
                | "integrate"
                | "laplace"
                | "invlaplace"
                | "fourier"
                | "invfourier"
                | "ztrans"
                | "invztrans"
        )
    }
}

fn is_modifier(name: &str) -> bool {
    matches!(
        name,
        "fully" | "all" | "raw" | "complex" | "real" | "domain"
    )
}

/// Group the keyword stack into steps. A modifier on its own belongs to the
/// keyword before it: `solve, x, fully` and `solve, x → fully` are the same.
fn stack(keywords: &[SymbolicKeyword]) -> Vec<Step<'_>> {
    let mut steps: Vec<Step<'_>> = Vec::new();
    for keyword in keywords {
        let name = keyword.name.trim();
        if matches!(name, "" | "hide_lhs" | "hide_keywords") {
            continue;
        }
        if is_modifier(name) && keyword.arguments.is_empty() {
            match steps.last_mut() {
                Some(step) => step.modifiers.push(name),
                // `→ complex` alone splits into real and imaginary parts.
                None => steps.push(Step {
                    name: if name == "complex" {
                        "rectangular"
                    } else {
                        "simplify"
                    },
                    arguments: Vec::new(),
                    modifiers: vec![name],
                }),
            }
            continue;
        }
        let mut step = Step {
            name: match name {
                "differentiate" => "diff",
                "int" => "integrate",
                other => other,
            },
            arguments: Vec::new(),
            modifiers: Vec::new(),
        };
        for argument in &keyword.arguments {
            match argument {
                Expr::Ident(modifier) if is_modifier(modifier) => step.modifiers.push(modifier),
                other => step.arguments.push(other),
            }
        }
        steps.push(step);
    }
    steps
}

fn assume(context: &mut SymbolicContext, step: &Step<'_>) -> Result<(), String> {
    let predicates = argument_texts(step)?.join(", ");
    context.assume_str(&predicates).map(|_| ()).map_err(text)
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
) -> Result<SymbolicValue, String> {
    match step.name {
        "solve" => return solve(context, &current, step),
        "coeffs" => {
            let SymbolicValue(Shape::Single(item)) = &current else {
                return Err("coeffs expects a single expression".into());
            };
            let result = run(context, &item.difference()?, step)?;
            return match result {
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
                SolveResult::Solutions { roots, .. } if !roots.is_empty() => Ok(
                    SymbolicValue::from_values(roots.into_iter().map(|root| root.value).collect()),
                ),
                SolveResult::Solutions { .. } | SolveResult::NoSolution => none(),
                SolveResult::Identity { .. } => every_value(),
            }
        }
        _ => {
            let equations: Vec<Equation> = items.iter().map(|item| item.equation()).collect();
            let result = context
                .solve_system(&equations, &unknowns, modifier, &NoCancel)
                .map_err(text)?;
            match result {
                SolveSystemResult::Solutions { solutions, .. } if !solutions.is_empty() => {
                    let mut rows: Vec<Vec<Item>> = solutions
                        .into_iter()
                        .map(|mut solution| {
                            unknowns
                                .iter()
                                .map(|unknown| {
                                    solution
                                        .remove(unknown)
                                        // An unknown left free stands for itself.
                                        .unwrap_or_else(|| SymbolicExpr::Symbol(unknown.clone()))
                                        .into()
                                })
                                .collect()
                        })
                        .collect();
                    Ok(SymbolicValue(if rows.len() == 1 {
                        Shape::List(rows.remove(0))
                    } else {
                        Shape::Table(rows)
                    }))
                }
                SolveSystemResult::Solutions { .. } | SolveSystemResult::NoSolution => none(),
                SolveSystemResult::Identity { .. } => every_value(),
            }
        }
    }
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
        }
    }

    fn value(&mut self, expr: &Expr) -> Result<SymbolicValue, String> {
        if let Expr::Call { name, args } = expr
            && let Some(value) = self.variables_call(name, args)?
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
                self.context
                    .integrate(&body, &symbol(var), Some(&lower), Some(&upper), &NoCancel)
                    .map_err(text)?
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
                    && self.seeds.expanded.contains(name)
                    && !self.bound.iter().any(|bound| bound == name) =>
            {
                return Ok(self.seeds.scalars.get(&symbol(name)).cloned());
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
        if params.len() != args.len() || self.expanding.iter().any(|active| active == name) {
            return Ok(None);
        }
        let arguments = args
            .iter()
            .map(|arg| self.expression(arg))
            .collect::<Result<Vec<_>, _>>()?;
        self.expanding.push(name.to_string());
        let expanded = self.expand_body(params, body, args, &arguments);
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
        Expr::Neg(inner) => Ok(format!("-({})", expr_to_symbolic_text(inner)?)),
        Expr::Not(_) => Err("logical not is not supported in symbolic evaluation".into()),
        Expr::Call { name, args } => {
            let args = args
                .iter()
                .map(expr_to_symbolic_text)
                .collect::<Result<Vec<_>, _>>()?;
            let name = match meaning(name) {
                "conjugate" => "conj",
                name => name,
            };
            Ok(format!("{name}({})", args.join(", ")))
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
    let symbol = match op {
        CompareOp::Eq => "=",
        CompareOp::Ne => "!=",
        CompareOp::Lt => "<",
        CompareOp::Le => "<=",
        CompareOp::Gt => ">",
        CompareOp::Ge => ">=",
    };
    Ok(format!(
        "{} {symbol} {}",
        expr_to_symbolic_text(lhs)?,
        expr_to_symbolic_text(rhs)?
    ))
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
