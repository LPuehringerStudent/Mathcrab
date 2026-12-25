//! Solve blocks that end in `Odesolve` or `Pdesolve`.
//!
//! The equations and their conditions are written the way they are read, for
//! example `y''(x) + y(x) = 0`, `y(0) = 1`, `y'(0) = 0`. Every occurrence of
//! an unknown function is replaced by a parameter, which turns the equations
//! into ordinary functions of the state for the numerical solvers.

use std::collections::HashMap;
use std::sync::Arc;

use mathcrab_units::Dimension;

use crate::ast::{BinOp, Expr, IterationBounds, Statement};
use crate::error::ValueError;
use crate::label::NameLabel;
use crate::solvers::{
    self, Edge, LineProblem, MIN_SPACE_POINTS, OdeExtras, OdeMethod, ScalarMeta, shoot,
    solve_linear,
};
use crate::value::{FunctionValue, Value};

use super::equations::{method_by_name, positive_count};
use super::{Environment, EvalContext, wrong_arity};

/// Intervals `Odesolve` uses unless told otherwise.
const DEFAULT_INTERVALS: usize = 1000;
/// Points in space and in time `Pdesolve` uses unless told otherwise.
const DEFAULT_GRID_POINTS: usize = 61;
/// Highest derivative of an unknown function in an equation.
const MAX_ORDER: usize = 10;

/// An equation as its two sides.
pub type Equation = (Expr, Expr);

fn invalid(message: impl Into<String>) -> ValueError {
    ValueError::InvalidArgument(message.into())
}

/// Occurrence of an unknown function: `u_xx(x, t)` has `orders == [2, 0]`.
#[derive(Debug, Clone, PartialEq)]
struct Term {
    unknown: usize,
    /// Order of the derivative by every variable.
    orders: [usize; 2],
    args: Vec<Expr>,
}

/// The unknown functions and the variables they depend on.
struct Unknowns {
    names: Vec<String>,
    vars: Vec<String>,
}

impl Unknowns {
    /// Read a function name such as `u`, `y''` or `u_xt`.
    fn parse_name(&self, name: &str) -> Option<(usize, [usize; 2])> {
        let name = NameLabel::base(name);
        let base = name.trim_end_matches(['\'', '′', '″', '‴']);
        let primes: usize = name[base.len()..]
            .chars()
            .map(|mark| match mark {
                '″' => 2,
                '‴' => 3,
                _ => 1,
            })
            .sum();
        let find = |name: &str| self.names.iter().position(|unknown| unknown == name);
        if let Some(unknown) = find(base) {
            return (primes == 0 || self.vars.len() == 1).then_some((unknown, [primes, 0]));
        }
        let (stem, mut letters) = base.rsplit_once('_')?;
        let unknown = find(stem)?;
        let mut orders = [0; 2];
        while !letters.is_empty() {
            let (which, var) = self
                .vars
                .iter()
                .enumerate()
                .find(|(_, var)| letters.starts_with(var.as_str()))?;
            orders[which] += 1;
            letters = &letters[var.len()..];
        }
        (primes == 0).then_some((unknown, orders))
    }

    /// Read a call of an unknown function or a derivative of one.
    fn parse_term(&self, expr: &Expr) -> Result<Option<Term>, ValueError> {
        match expr {
            Expr::Call { name, args } => {
                let Some((unknown, orders)) = self.parse_name(name) else {
                    return Ok(None);
                };
                if args.len() != self.vars.len() {
                    return Err(invalid(format!(
                        "write {name} with its arguments ({})",
                        self.vars.join(", ")
                    )));
                }
                Ok(Some(Term {
                    unknown,
                    orders,
                    args: args.clone(),
                }))
            }
            Expr::Derivative { var, order, body }
            | Expr::PartialDerivative { var, order, body } => {
                let Some(mut term) = self.parse_term(body)? else {
                    return Ok(None);
                };
                let Some(which) = self.vars.iter().position(|name| name == var) else {
                    return Err(invalid(format!(
                        "the unknown functions do not depend on {var}"
                    )));
                };
                term.orders[which] += match order.as_deref() {
                    None => 1,
                    Some(Expr::Number(order)) if (0.0..=5.0).contains(order) => *order as usize,
                    Some(_) => {
                        return Err(invalid("the order of a derivative must be a whole number"));
                    }
                };
                Ok(Some(term))
            }
            _ => Ok(None),
        }
    }

    /// Replace every term in `expr` by what `replace` returns.
    fn rewrite(
        &self,
        expr: &Expr,
        replace: &mut dyn FnMut(Term) -> Result<Expr, ValueError>,
    ) -> Result<Expr, ValueError> {
        if let Some(term) = self.parse_term(expr)? {
            if term.orders.iter().sum::<usize>() > MAX_ORDER {
                return Err(invalid("the order of a derivative is too high"));
            }
            return replace(term);
        }
        let mut one = |expr: &Expr| self.rewrite(expr, replace);
        let mut result = expr.clone();
        match &mut result {
            Expr::Neg(inner) | Expr::Not(inner) => **inner = one(inner)?,
            Expr::Call { args: items, .. }
            | Expr::Vector(items)
            | Expr::Matrix { data: items, .. } => {
                for item in items {
                    *item = one(item)?;
                }
            }
            Expr::Binary { lhs, rhs, .. }
            | Expr::Compare { lhs, rhs, .. }
            | Expr::Logical { lhs, rhs, .. } => {
                **lhs = one(lhs)?;
                **rhs = one(rhs)?;
            }
            Expr::Index { target, indices } => {
                **target = one(target)?;
                for index in indices {
                    *index = one(index)?;
                }
            }
            Expr::Derivative { body, var, .. } | Expr::PartialDerivative { body, var, .. } => {
                let before = body.clone();
                **body = one(body)?;
                if *body != before {
                    return Err(invalid(format!(
                        "the derivative by {var} must be taken of an unknown function alone; \
                         write the derivative of the product or sum out"
                    )));
                }
            }
            Expr::Integral {
                lower, upper, body, ..
            } => {
                **lower = one(lower)?;
                **upper = one(upper)?;
                **body = one(body)?;
            }
            Expr::Summation { bounds, body, .. } | Expr::Product { bounds, body, .. } => {
                match bounds {
                    IterationBounds::Bounds { lower, upper } => {
                        **lower = one(lower)?;
                        **upper = one(upper)?;
                    }
                    IterationBounds::Range(range) => **range = one(range)?,
                }
                **body = one(body)?;
            }
            _ => {}
        }
        Ok(result)
    }
}

/// Names given as `f`, `f(x)` or a vector of these, with the arguments of the
/// first one that has some.
fn parse_functions(expr: &Expr) -> Result<(Vec<String>, Option<Vec<String>>), ValueError> {
    let items = match expr {
        Expr::Vector(items) => items.as_slice(),
        Expr::Matrix { cols: 1, data, .. } => data.as_slice(),
        single => std::slice::from_ref(single),
    };
    let mut names: Vec<String> = Vec::with_capacity(items.len());
    let mut vars: Option<Vec<String>> = None;
    for item in items {
        let name = match item {
            Expr::Ident(name) => name,
            Expr::Call { name, args } => {
                let own: Option<Vec<String>> = args.iter().map(variable_name).collect();
                let own = own.ok_or_else(|| {
                    invalid(format!(
                        "the arguments of {name} must be names of variables"
                    ))
                })?;
                if vars.as_ref().is_some_and(|vars| *vars != own) {
                    return Err(invalid(
                        "all unknown functions must depend on the same variables",
                    ));
                }
                vars = Some(own);
                name
            }
            _ => {
                return Err(invalid(
                    "the first argument must be the unknown function, such as y(x), or a vector \
                     of functions",
                ));
            }
        };
        let name = NameLabel::base(name).to_string();
        if names.contains(&name) {
            return Err(invalid(format!("{name} is listed twice")));
        }
        names.push(name);
    }
    Ok((names, vars))
}

fn variable_name(expr: &Expr) -> Option<String> {
    match expr {
        Expr::Ident(name) => Some(NameLabel::base(name).to_string()),
        _ => None,
    }
}

fn is_variable(expr: &Expr, name: &str) -> bool {
    matches!(expr, Expr::Ident(ident) if NameLabel::base(ident) == name)
}

/// First plain variable that an unknown function is called with.
fn find_variable(names: &[String], expr: &Expr) -> Option<String> {
    let unknowns = Unknowns {
        names: names.to_vec(),
        vars: vec![String::new()],
    };
    let mut found = None;
    // The variable is not known yet, so read `d/dx y(x)` through its body.
    fn visit(unknowns: &Unknowns, expr: &Expr, found: &mut Option<String>) {
        match expr {
            Expr::Derivative { body, .. } | Expr::PartialDerivative { body, .. } => {
                visit(unknowns, body, found);
            }
            Expr::Call { name, args } => {
                if unknowns.parse_name(name).is_some()
                    && let [arg] = args.as_slice()
                    && let Some(name) = variable_name(arg)
                {
                    found.get_or_insert(name);
                }
                args.iter().for_each(|arg| visit(unknowns, arg, found));
            }
            Expr::Neg(inner) => visit(unknowns, inner, found),
            Expr::Binary { lhs, rhs, .. } => {
                visit(unknowns, lhs, found);
                visit(unknowns, rhs, found);
            }
            _ => {}
        }
    }
    visit(&unknowns, expr, &mut found);
    found
}

/// Magnitude of `left - right`; a plain zero fits every unit.
fn difference(left: &Value, right: &Value) -> Result<f64, ValueError> {
    let (left, left_meta) = ScalarMeta::from_value(left, "a real scalar")?;
    let (right, right_meta) = ScalarMeta::from_value(right, "a real scalar")?;
    if left_meta.dim != right_meta.dim && left != 0.0 && right != 0.0 {
        return Err(ValueError::DimensionMismatch);
    }
    Ok(left - right)
}

fn real(value: &Value, dim: Dimension) -> Result<f64, ValueError> {
    let (number, meta) = ScalarMeta::from_value(value, "a real scalar")?;
    if meta.dim != dim && number != 0.0 {
        return Err(ValueError::DimensionMismatch);
    }
    Ok(number)
}

/// Unit of a derivative of `order` by a variable with the unit `by`.
fn divided(mut dim: Dimension, by: Dimension, order: usize) -> Result<Dimension, ValueError> {
    for _ in 0..order {
        dim = dim.checked_div(by).ok_or(ValueError::DimensionMismatch)?;
    }
    Ok(dim)
}

fn multiplied(mut dim: Dimension, by: Dimension, order: usize) -> Result<Dimension, ValueError> {
    for _ in 0..order {
        dim = dim.checked_mul(by).ok_or(ValueError::DimensionMismatch)?;
    }
    Ok(dim)
}

fn plain(dim: Dimension) -> ScalarMeta {
    ScalarMeta { dim, display: None }
}

/// Evaluator of several expressions with shared parameters.
struct Functions<'a> {
    env: &'a Environment,
    ctx: &'a EvalContext<'a>,
    name: &'a str,
    functions: Vec<Arc<FunctionValue>>,
}

impl<'a> Functions<'a> {
    fn new(
        (env, ctx, name): (&'a Environment, &'a EvalContext<'a>, &'a str),
        params: &[String],
        bodies: impl IntoIterator<Item = Expr>,
    ) -> Result<Self, ValueError> {
        let mut definer = env.clone();
        let mut functions: Vec<Arc<FunctionValue>> = Vec::new();
        for body in bodies {
            let next = match functions.first() {
                // All of them share the values of the worksheet.
                Some(first) => FunctionValue::new(
                    first.name.clone(),
                    first.params.clone(),
                    Arc::new(body),
                    Arc::clone(&first.captured),
                ),
                None => {
                    let defined = definer.exec(&Statement::DefineFunction {
                        name: "__equation".to_string(),
                        params: params.to_vec(),
                        body,
                    })?;
                    let Value::Function(function) = defined else {
                        return Err(invalid("an equation could not be read"));
                    };
                    functions.push(function);
                    continue;
                }
            };
            functions.push(Arc::new(next));
        }
        Ok(Self {
            env,
            ctx,
            name,
            functions,
        })
    }

    fn call(&self, index: usize, args: &[Value]) -> Result<Value, ValueError> {
        self.env
            .call_function(self.name, &self.functions[index], args.to_vec(), self.ctx)
    }

    /// Mismatch of equation `index`, whose sides are functions `2 index` and
    /// `2 index + 1`.
    fn mismatch(&self, index: usize, args: &[Value]) -> Result<f64, ValueError> {
        difference(
            &self.call(2 * index, args)?,
            &self.call(2 * index + 1, args)?,
        )
    }
}

/// Equations solved for as many unknown values, the last parameters.
struct Solved<'a> {
    functions: Functions<'a>,
    /// Which value every equation states directly, as in `y'' = ...`.
    direct: Option<Vec<usize>>,
    count: usize,
}

impl<'a> Solved<'a> {
    /// `params` ends with the names of the values to solve for.
    fn new(
        scope: (&'a Environment, &'a EvalContext<'a>, &'a str),
        params: &[String],
        equations: &[Equation],
    ) -> Result<Self, ValueError> {
        let count = equations.len();
        let targets = &params[params.len() - count..];
        let mut order = Vec::with_capacity(count);
        let mut bodies = Vec::with_capacity(count);
        for (left, right) in equations {
            for (side, other) in [(left, right), (right, left)] {
                if let Expr::Ident(name) = side
                    && let Some(which) = targets.iter().position(|target| target == name)
                    && !order.contains(&which)
                    && !targets.iter().any(|target| mentions(other, target))
                {
                    order.push(which);
                    bodies.push(other.clone());
                    break;
                }
            }
        }
        let direct = (order.len() == count).then_some(order);
        if direct.is_none() {
            bodies = equations
                .iter()
                .flat_map(|(left, right)| [left.clone(), right.clone()])
                .collect();
        }
        Ok(Self {
            functions: Functions::new(scope, params, bodies)?,
            direct,
            count,
        })
    }

    /// Find the values with the units `metas`. `args` holds all parameters;
    /// its end is the first guess and receives the values.
    fn solve(&self, args: &mut [Value], metas: &[ScalarMeta]) -> Result<Vec<f64>, ValueError> {
        let first = args.len() - self.count;
        if let Some(order) = &self.direct {
            let mut values = vec![0.0; self.count];
            for (index, which) in order.iter().enumerate() {
                values[*which] = real(&self.functions.call(index, args)?, metas[*which].dim)?;
            }
            return Ok(values);
        }
        let set = |args: &mut [Value], which: usize, value: f64| {
            args[first + which] = metas[which].to_value(value)?;
            Ok::<(), ValueError>(())
        };
        let mismatch = |args: &[Value]| {
            (0..self.count)
                .map(|index| self.functions.mismatch(index, args))
                .collect::<Result<Vec<_>, _>>()
        };
        let mut values = Vec::with_capacity(self.count);
        for (which, meta) in metas.iter().enumerate() {
            let guess = match &args[first + which] {
                Value::Undefined => 0.0,
                value => real(value, meta.dim)?,
            };
            values.push(guess);
            set(args, which, guess)?;
        }
        let mut current = mismatch(args)?;
        for _ in 0..50 {
            let mut jacobian = vec![vec![0.0; self.count]; self.count];
            for which in 0..self.count {
                // Whole steps are exact for the usual linear equations.
                let width = if values[which] == 0.0 {
                    1.0
                } else {
                    (values[which].abs() * 1e-3).max(1e-8)
                };
                set(args, which, values[which] + width)?;
                let moved = mismatch(args)?;
                set(args, which, values[which])?;
                for (row, (moved, current)) in moved.iter().zip(&current).enumerate() {
                    jacobian[row][which] = (moved - current) / width;
                }
            }
            let size = |values: &[f64]| values.iter().fold(0.0_f64, |a, b| a.max(b.abs()));
            let rows = jacobian.clone();
            let target: Vec<f64> = current.iter().map(|value| -value).collect();
            let change = solve_linear(jacobian, target).ok_or_else(|| {
                invalid(
                    "the equations cannot be solved for the highest derivatives; there must be \
                     one independent equation for every unknown function",
                )
            })?;
            for which in 0..self.count {
                values[which] += change[which];
                set(args, which, values[which])?;
            }
            current = mismatch(args)?;
            // Compare with the terms that cancel in the equations.
            let done = rows.iter().zip(&current).all(|(row, left)| {
                let terms = row.iter().zip(&values).map(|(a, b)| (a * b).abs());
                let changes = row.iter().zip(&change).map(|(a, b)| (a * b).abs());
                left.abs() <= 1e-10 * terms.chain(changes).sum::<f64>()
            });
            if done || size(&current) == 0.0 {
                return Ok(values);
            }
        }
        Err(invalid(
            "the equations could not be solved for the highest derivatives",
        ))
    }
}

/// Differentiate an expression along the independent variable `var` after
/// unknown functions were replaced by state identifiers.
fn differentiate_expr(
    expr: &Expr,
    var: &str,
    next_states: &HashMap<String, String>,
) -> Result<Expr, ValueError> {
    let d = |inner: &Expr| differentiate_expr(inner, var, next_states);
    let bin = |op, lhs, rhs| Expr::Binary {
        op,
        lhs: Box::new(lhs),
        rhs: Box::new(rhs),
    };
    let pow = |base, exp| bin(BinOp::Pow, base, exp);
    let mul = |lhs, rhs| bin(BinOp::Mul, lhs, rhs);
    let div = |lhs, rhs| bin(BinOp::Div, lhs, rhs);
    let add = |lhs, rhs| bin(BinOp::Add, lhs, rhs);
    let sub = |lhs, rhs| bin(BinOp::Sub, lhs, rhs);
    let neg = |inner| Expr::Neg(Box::new(inner));
    let num = |value: f64| Expr::Number(value);
    let call = |name: &str, arg: Expr| Expr::Call {
        name: name.to_string(),
        args: vec![arg],
    };
    match expr {
        Expr::Number(_) | Expr::Bool(_) | Expr::String(_) | Expr::AffineQuantity { .. } => {
            Ok(num(0.0))
        }
        Expr::Ident(name) => {
            if name == var {
                Ok(num(1.0))
            } else if let Some(next) = next_states.get(name) {
                Ok(Expr::Ident(next.clone()))
            } else {
                Ok(num(0.0))
            }
        }
        Expr::Neg(inner) | Expr::Not(inner) => Ok(neg(d(inner)?)),
        Expr::Binary { op, lhs, rhs } => match op {
            BinOp::Add => Ok(add(d(lhs)?, d(rhs)?)),
            BinOp::Sub => Ok(sub(d(lhs)?, d(rhs)?)),
            BinOp::Mul => Ok(add(
                mul(d(lhs)?, (**rhs).clone()),
                mul((**lhs).clone(), d(rhs)?),
            )),
            BinOp::Div => Ok(div(
                sub(mul(d(lhs)?, (**rhs).clone()), mul((**lhs).clone(), d(rhs)?)),
                pow((**rhs).clone(), num(2.0)),
            )),
            BinOp::Pow => match rhs.as_ref() {
                Expr::Number(value) => Ok(mul(
                    mul(num(*value), pow((**lhs).clone(), num(*value - 1.0))),
                    d(lhs)?,
                )),
                _ => {
                    let base = (**lhs).clone();
                    let exponent = (**rhs).clone();
                    let value = pow(base.clone(), exponent.clone());
                    let log_base = call("ln", base.clone());
                    let inner = add(mul(d(rhs)?, log_base), div(mul(exponent, d(lhs)?), base));
                    Ok(mul(value, inner))
                }
            },
        },
        Expr::Call { name, args } if args.len() == 1 => {
            let lower = NameLabel::base(name).to_ascii_lowercase();
            let arg = args[0].clone();
            let arg_derivative = d(&arg)?;
            let result = match lower.as_str() {
                "sin" => mul(call("cos", arg), arg_derivative),
                "cos" => neg(mul(call("sin", arg), arg_derivative)),
                "tan" => div(arg_derivative, pow(call("cos", arg), num(2.0))),
                "exp" => mul(call("exp", arg), arg_derivative),
                "ln" | "log" => div(arg_derivative, arg),
                "sqrt" => div(arg_derivative, mul(num(2.0), call("sqrt", arg))),
                "sinh" => mul(call("cosh", arg), arg_derivative),
                "cosh" => mul(call("sinh", arg), arg_derivative),
                "tanh" => div(arg_derivative, pow(call("cosh", arg), num(2.0))),
                "asin" => div(
                    arg_derivative,
                    call("sqrt", sub(num(1.0), pow(arg, num(2.0)))),
                ),
                "acos" => neg(div(
                    arg_derivative,
                    call("sqrt", sub(num(1.0), pow(arg, num(2.0)))),
                )),
                "atan" => div(arg_derivative, add(num(1.0), pow(arg, num(2.0)))),
                _ => {
                    return Err(invalid(format!(
                        "a solve block constraint cannot be differentiated for {name}"
                    )));
                }
            };
            Ok(result)
        }
        _ => Err(invalid(
            "a solve block constraint cannot be differentiated for this equation",
        )),
    }
}

fn mentions_any(expr: &Expr, names: &[String]) -> bool {
    names.iter().any(|name| mentions(expr, name))
}

/// Whether the name occurs anywhere in `expr`.
fn mentions(expr: &Expr, name: &str) -> bool {
    match expr {
        Expr::Ident(ident) => ident == name,
        Expr::Neg(inner) | Expr::Not(inner) => mentions(inner, name),
        Expr::Call { args: items, .. } | Expr::Vector(items) | Expr::Matrix { data: items, .. } => {
            items.iter().any(|item| mentions(item, name))
        }
        Expr::Binary { lhs, rhs, .. }
        | Expr::Compare { lhs, rhs, .. }
        | Expr::Logical { lhs, rhs, .. } => mentions(lhs, name) || mentions(rhs, name),
        Expr::Number(_) | Expr::Bool(_) | Expr::String(_) => false,
        // Not looked into: solving for the name works in any case.
        _ => true,
    }
}

/// Place where a condition holds.
struct Place {
    x: f64,
}

/// Value of an unknown function that a condition mentions.
#[derive(PartialEq)]
struct Sample {
    place: usize,
    unknown: usize,
    order: usize,
}

impl Environment {
    /// Solve the differential equations of a solve block.
    ///
    /// `call` is `Odesolve(y(x), b, [intervals], ["method"])` or
    /// `Pdesolve(u, x, xrange, t, trange, [xpts], [tpts])` as written, and
    /// `equations` are the constraints of the block: the equations and their
    /// initial and boundary conditions. The result lists every unknown with
    /// its solution, a function.
    pub fn solve_differential_block(
        &self,
        call: &Expr,
        equations: &[Equation],
    ) -> Result<Vec<(String, Value)>, ValueError> {
        let Expr::Call { name, args } = call else {
            return Err(invalid("the solver must be Odesolve or Pdesolve"));
        };
        let budget = self.budget();
        let ctx = EvalContext::top_level(&budget);
        match NameLabel::base(name).to_ascii_lowercase().as_str() {
            "odesolve" => self.solve_ordinary(name, args, equations, &ctx),
            "pdesolve" => self.solve_partial(name, args, equations, &ctx),
            _ => Err(invalid("the solver must be Odesolve or Pdesolve")),
        }
    }

    fn solve_ordinary(
        &self,
        name: &str,
        args: &[Expr],
        equations: &[Equation],
        ctx: &EvalContext<'_>,
    ) -> Result<Vec<(String, Value)>, ValueError> {
        let (args, method) = match args {
            [args @ .., Expr::String(method)] => (args, method_by_name(method)?),
            _ => (args, OdeMethod::AdamsBdf),
        };
        // Older worksheets write `Odesolve(x, b)` or `Odesolve(y, x, b)`.
        let (functions, var, rest) = match args {
            [functions, Expr::Ident(var), rest @ ..] if !rest.is_empty() => {
                (functions, Some(NameLabel::base(var).to_string()), rest)
            }
            [functions, rest @ ..] => (functions, None, rest),
            [] => return Err(wrong_arity(name, "2 or 3", 0)),
        };
        let (end, intervals) = match rest {
            [end] => (end, DEFAULT_INTERVALS),
            [end, intervals] => (end, positive_count(&self.eval_in(intervals, ctx)?, name)?),
            _ => return Err(wrong_arity(name, "2 or 3", args.len())),
        };
        let (names, vars) = parse_functions(functions)?;
        let var = match vars.as_deref() {
            Some([var]) => var.clone(),
            Some(_) => return Err(invalid("the unknown functions must have one argument")),
            None => var
                .or_else(|| {
                    equations.iter().find_map(|(left, right)| {
                        find_variable(&names, left).or_else(|| find_variable(&names, right))
                    })
                })
                .ok_or_else(|| {
                    invalid(format!(
                        "write the unknown function with its argument: {}(x)",
                        names[0]
                    ))
                })?,
        };
        let unknowns = Unknowns {
            names,
            vars: vec![var.clone()],
        };
        let count = unknowns.names.len();
        let (end, end_meta) = ScalarMeta::from_value(&self.eval_in(end, ctx)?, "a real end point")?;

        // Tell equations from conditions, and find the order of every unknown.
        let mut orders = vec![0; count];
        let mut differential: Vec<Equation> = Vec::new();
        let mut conditions: Vec<Equation> = Vec::new();
        let mut places: Vec<Place> = Vec::new();
        let mut samples: Vec<Sample> = Vec::new();
        let mut x_meta = end_meta;
        for (left, right) in equations {
            let (mut inner, mut outer) = (false, false);
            let mut replace = |term: Term| {
                let (unknown, order) = (term.unknown, term.orders[0]);
                if is_variable(&term.args[0], &var) {
                    inner = true;
                    orders[unknown] = orders[unknown].max(order);
                    return Ok(Expr::Ident(state_name(unknown, order)));
                }
                outer = true;
                let (x, meta) =
                    ScalarMeta::from_value(&self.eval_in(&term.args[0], ctx)?, "a real point")
                        .map_err(|_| {
                            invalid(format!(
                                "{} must be used with {var} in the equations and with a number \
                                 in the conditions",
                                unknowns.names[unknown]
                            ))
                        })?;
                if x != 0.0 && meta.dim != x_meta.dim {
                    if end != 0.0 {
                        return Err(ValueError::DimensionMismatch);
                    }
                    x_meta = meta;
                }
                let place = places
                    .iter()
                    .position(|place| (place.x - x).abs() <= 1e-12 * (x.abs() + end.abs()))
                    .unwrap_or_else(|| {
                        places.push(Place { x });
                        places.len() - 1
                    });
                let sample = Sample {
                    place,
                    unknown,
                    order,
                };
                let index = samples
                    .iter()
                    .position(|other| *other == sample)
                    .unwrap_or_else(|| {
                        samples.push(sample);
                        samples.len() - 1
                    });
                Ok(Expr::Ident(sample_name(index)))
            };
            let pair = (
                unknowns.rewrite(left, &mut replace)?,
                unknowns.rewrite(right, &mut replace)?,
            );
            match (inner, outer) {
                (true, false) => differential.push(pair),
                (false, true) => conditions.push(pair),
                (true, true) => {
                    return Err(invalid(format!(
                        "an equation uses an unknown function both at {var} and at a point"
                    )));
                }
                (false, false) => {
                    return Err(invalid(
                        "every constraint must contain one of the unknown functions",
                    ));
                }
            }
        }
        // Algebraic constraints that do not mention any highest derivative
        // are differentiated along the independent variable until they relate
        // the highest derivatives or algebraic unknowns (index reduction).
        let top_names: Vec<String> = (0..count)
            .map(|unknown| state_name(unknown, orders[unknown]))
            .collect();
        let mut next_states = HashMap::new();
        for (unknown, &order) in orders.iter().enumerate() {
            for order in 0..order {
                next_states.insert(state_name(unknown, order), state_name(unknown, order + 1));
            }
        }
        for pair in &mut differential {
            let mut rounds = 0;
            while !mentions_any(&pair.0, &top_names) && !mentions_any(&pair.1, &top_names) {
                if rounds >= 6 {
                    return Err(invalid(
                        "an algebraic constraint cannot be related to the derivative terms",
                    ));
                }
                let left = differentiate_expr(&pair.0, &var, &next_states)?;
                let right = differentiate_expr(&pair.1, &var, &next_states)?;
                if left == pair.0 && right == pair.1 {
                    return Err(invalid(
                        "an algebraic constraint does not depend on the independent variable",
                    ));
                }
                pair.0 = left;
                pair.1 = right;
                rounds += 1;
            }
        }
        if differential.len() != count {
            return Err(invalid(format!(
                "{count} unknown function(s) need as many differential equations, found {}",
                differential.len()
            )));
        }
        let states: usize = orders.iter().sum();
        if states == 0 {
            return Err(invalid("the equations contain no derivative"));
        }
        // Conditions for values that follow from the equations only tell
        // where to start looking for them.
        let decides = |sample: &Sample| sample.order < orders[sample.unknown];
        if let Some(sample) = samples
            .iter()
            .find(|sample| !decides(sample) && orders[sample.unknown] > 0)
        {
            return Err(invalid(format!(
                "a condition for {} must use a lower derivative than its equation",
                unknowns.names[sample.unknown]
            )));
        }
        conditions.retain(|(left, right)| {
            samples.iter().enumerate().any(|(index, sample)| {
                let name = sample_name(index);
                decides(sample) && (mentions(left, &name) || mentions(right, &name))
            })
        });
        if conditions.len() != states {
            return Err(invalid(format!(
                "the equations need {states} initial or boundary condition(s), found {}",
                conditions.len()
            )));
        }

        let scope = (self, ctx, name);
        let sample_names: Vec<String> = (0..samples.len()).map(sample_name).collect();
        let sides = Functions::new(
            scope,
            &sample_names,
            conditions
                .iter()
                .flat_map(|(left, right)| [left.clone(), right.clone()]),
        )?;
        // Units and first guesses from conditions such as `y(0) = 2 m`.
        let mut metas = vec![plain(Dimension::DIMENSIONLESS); count];
        let mut known = vec![false; count];
        let blank = vec![Value::Undefined; samples.len()];
        let mut given: Vec<Option<f64>> = vec![None; samples.len()];
        for (index, (left, right)) in conditions.iter().enumerate() {
            for (side, other, function) in [(left, right, 2 * index + 1), (right, left, 2 * index)]
            {
                let Expr::Ident(ident) = side else { continue };
                let Some(which) = sample_names.iter().position(|name| name == ident) else {
                    continue;
                };
                if sample_names.iter().any(|name| mentions(other, name)) {
                    continue;
                }
                let value = sides.call(function, &blank)?;
                let (number, meta) = ScalarMeta::from_value(&value, "a real scalar")?;
                given[which] = Some(number);
                let sample = &samples[which];
                if meta.dim != Dimension::DIMENSIONLESS || number != 0.0 {
                    let dim = multiplied(meta.dim, x_meta.dim, sample.order)?;
                    if known[sample.unknown] && metas[sample.unknown].dim != dim {
                        return Err(ValueError::DimensionMismatch);
                    }
                    if !known[sample.unknown] || sample.order == 0 {
                        let display = meta.display.filter(|_| sample.order == 0);
                        metas[sample.unknown] = ScalarMeta { dim, display };
                    }
                    known[sample.unknown] = true;
                }
            }
        }
        let mut state_metas = Vec::with_capacity(states);
        let mut top_metas = Vec::with_capacity(count);
        let mut offsets = Vec::with_capacity(count);
        for (unknown, order) in orders.iter().enumerate() {
            offsets.push(state_metas.len());
            state_metas.push(metas[unknown].clone());
            for order in 1..*order {
                state_metas.push(plain(divided(metas[unknown].dim, x_meta.dim, order)?));
            }
            state_metas.truncate(offsets[unknown] + order);
            top_metas.push(match order {
                0 => metas[unknown].clone(),
                _ => plain(divided(metas[unknown].dim, x_meta.dim, *order)?),
            });
        }

        // Parameters: the variable, the state, then the highest derivatives.
        let mut params = vec![var.clone()];
        for (unknown, order) in orders.iter().enumerate() {
            params.extend((0..*order).map(|order| state_name(unknown, order)));
        }
        params.extend((0..count).map(|unknown| state_name(unknown, orders[unknown])));
        let solved = Solved::new(scope, &params, &differential)?;
        let mut arguments = vec![Value::Undefined; params.len()];
        let mut highest = |x: Value, state: &[Value]| {
            arguments[0] = x;
            arguments[1..=states].clone_from_slice(state);
            solved.solve(&mut arguments, &top_metas)
        };
        let mut derivative = |x: Value, state: &[Value]| {
            let top = highest(x, state)?;
            let mut result = Vec::with_capacity(states);
            for (unknown, order) in orders.iter().enumerate() {
                let first = offsets[unknown];
                for index in 1..*order {
                    result.push(state[first + index].clone());
                }
                if *order > 0 {
                    result.push(top_metas[unknown].to_value(top[unknown])?);
                }
            }
            Value::vector(result)
        };

        // Integrate away from the condition that is farthest from the end.
        let start = places.iter().map(|place| place.x).fold(end, |far, x| {
            if (x - end).abs() > (far - end).abs() {
                x
            } else {
                far
            }
        });
        if start == end {
            return Err(invalid(
                "the end point must differ from the point where the conditions hold",
            ));
        }
        let to_state = |numbers: &[f64]| {
            let items = numbers.iter().zip(&state_metas);
            Value::vector(
                items
                    .map(|(number, meta)| meta.to_value(*number))
                    .collect::<Result<Vec<_>, _>>()?,
            )
        };
        let mut integrate = |state: &[f64],
                             (from, to): (f64, f64),
                             intervals: usize,
                             method: OdeMethod,
                             tol: f64| {
            solvers::solve_ode_with(
                (
                    &to_state(state)?,
                    &x_meta.to_value(from)?,
                    &x_meta.to_value(to)?,
                ),
                intervals,
                &mut derivative,
                method,
                OdeExtras::default(),
                tol,
            )
        };
        let last_state = |table: &Value| -> Result<Vec<f64>, ValueError> {
            let Value::Matrix(matrix) = table else {
                return Err(invalid("the equations have no solution"));
            };
            let row = &matrix.data[matrix.data.len() - states..];
            row.iter()
                .map(|value| Ok(ScalarMeta::from_value(value, "a real scalar")?.0))
                .collect()
        };
        let mut route: Vec<usize> = (0..places.len()).collect();
        route.sort_by(|a, b| {
            let distance = |place: &usize| (places[*place].x - start).abs();
            distance(a).total_cmp(&distance(b))
        });
        let mut guess = vec![0.0; states];
        for (sample, value) in samples.iter().zip(&given) {
            if let Some(value) = value
                && decides(sample)
                && places[sample.place].x == start
            {
                guess[offsets[sample.unknown] + sample.order] = *value;
            }
        }
        let mut mismatch = |guess: &[f64], method: OdeMethod| {
            let mut state = guess.to_vec();
            let mut x = start;
            let mut values = vec![Value::Undefined; samples.len()];
            for place in &route {
                let next = places[*place].x;
                if next != x {
                    let tol = self.tol.min(1e-3) * 1e-4;
                    state = last_state(&integrate(&state, (x, next), 1, method, tol)?)?;
                    x = next;
                }
                for (slot, sample) in values.iter_mut().zip(&samples) {
                    if sample.place == *place && decides(sample) {
                        let index = offsets[sample.unknown] + sample.order;
                        *slot = state_metas[index].to_value(state[index])?;
                    }
                }
            }
            (0..states)
                .map(|index| sides.mismatch(index, &values))
                .collect::<Result<Vec<_>, _>>()
        };
        let found = shoot(guess.clone(), self.tol, |guess| {
            mismatch(guess, OdeMethod::RkAdapt)
        });
        let initial = match found {
            Ok(initial) => initial,
            // The equations may be stiff.
            Err(error) if places.len() > 1 => {
                shoot(guess, self.tol, |guess| mismatch(guess, OdeMethod::Radau))
                    .map_err(|_| error)?
            }
            Err(error) => return Err(error),
        };
        let table = integrate(&initial, (start, end), intervals, method, self.tol)?;
        let Value::Matrix(table) = table else {
            return Err(invalid("the equations have no solution"));
        };
        let mut columns: Vec<Vec<Value>> = vec![Vec::with_capacity(2 * (intervals + 1)); count];
        for row in table.data.chunks_exact(states + 1) {
            let follows = if orders.contains(&0) {
                highest(row[0].clone(), &row[1..])?
            } else {
                Vec::new()
            };
            for (unknown, column) in columns.iter_mut().enumerate() {
                column.push(row[0].clone());
                column.push(match orders[unknown] {
                    0 => top_metas[unknown].to_value(follows[unknown])?,
                    _ => row[1 + offsets[unknown]].clone(),
                });
            }
        }
        unknowns
            .names
            .iter()
            .zip(columns)
            .map(|(name, cells)| {
                let table = Value::matrix(intervals + 1, 2, cells)?;
                Ok((name.clone(), solvers::solution_function(name, &var, table)))
            })
            .collect()
    }

    fn solve_partial(
        &self,
        name: &str,
        args: &[Expr],
        equations: &[Equation],
        ctx: &EvalContext<'_>,
    ) -> Result<Vec<(String, Value)>, ValueError> {
        let ([functions, x_var, space, t_var, time], points) = match args {
            [functions, x_var, space, t_var, time, points @ ..] if points.len() <= 2 => {
                ([functions, x_var, space, t_var, time], points)
            }
            _ => return Err(wrong_arity(name, "5 to 7", args.len())),
        };
        let (Some(x_var), Some(t_var)) = (variable_name(x_var), variable_name(t_var)) else {
            return Err(invalid(format!(
                "{name} expects the names of the variables: {name}(u, x, xrange, t, trange)"
            )));
        };
        let vars = vec![x_var.clone(), t_var.clone()];
        let (names, own) = parse_functions(functions)?;
        if own.is_some_and(|own| own != vars) {
            return Err(invalid(format!(
                "the unknown functions must depend on ({x_var}, {t_var})"
            )));
        }
        let points = points
            .iter()
            .map(|points| positive_count(&self.eval_in(points, ctx)?, name))
            .collect::<Result<Vec<_>, _>>()?;
        let space_points = points.first().copied().unwrap_or(DEFAULT_GRID_POINTS);
        let time_points = points.get(1).copied().unwrap_or(DEFAULT_GRID_POINTS);
        if space_points < MIN_SPACE_POINTS || time_points < 2 {
            return Err(invalid(format!(
                "{name} needs at least {MIN_SPACE_POINTS} points in space and 2 in time"
            )));
        }
        let (space, x_meta) = solvers::parse_interval(&self.eval_in(space, ctx)?, "space")?;
        let (time, t_meta) = solvers::parse_interval(&self.eval_in(time, ctx)?, "time")?;
        let unknowns = Unknowns { names, vars };
        let count = unknowns.names.len();

        // Sort the constraints by where they hold.
        let mut inner: Vec<Equation> = Vec::new();
        let mut initial: Vec<Equation> = Vec::new();
        let mut edges: [Vec<Equation>; 2] = [Vec::new(), Vec::new()];
        let mut time_orders = vec![0; count];
        let place_error = || {
            invalid(format!(
                "conditions must hold at the first value of {t_var} or at one of the ends of {x_var}"
            ))
        };
        for (left, right) in equations {
            // 0: everywhere, 1: at the start, 2 and 3: at the ends.
            let mut place: Option<usize> = None;
            let mut replace = |term: Term| {
                let [x_order, t_order] = term.orders;
                let at = |expr: &Expr, (from, to): (f64, f64), meta: &ScalarMeta| {
                    let number = real(&self.eval_in(expr, ctx)?, meta.dim)?;
                    let near = |end: f64| (number - end).abs() <= 1e-9 * (to - from);
                    Ok::<_, ValueError>((near(from), near(to)))
                };
                let everywhere = [
                    is_variable(&term.args[0], &x_var),
                    is_variable(&term.args[1], &t_var),
                ];
                let here = match everywhere {
                    [true, true] => 0,
                    [true, false] if at(&term.args[1], time, &t_meta)?.0 => 1,
                    [false, true] => match at(&term.args[0], space, &x_meta)? {
                        (true, _) => 2,
                        (_, true) => 3,
                        _ => return Err(place_error()),
                    },
                    _ => return Err(place_error()),
                };
                if place.is_some_and(|place| place != here) {
                    return Err(invalid(
                        "a constraint uses the unknown functions at different places",
                    ));
                }
                place = Some(here);
                let allowed = match here {
                    0 => x_order <= 2 && t_order <= 2 && (t_order == 0 || x_order == 0),
                    1 => x_order == 0 && t_order <= 1,
                    _ => x_order <= 1 && t_order == 0,
                };
                if !allowed {
                    return Err(invalid(match here {
                        0 => format!(
                            "{name} solves equations with derivatives up to the second order by \
                             {x_var} and by {t_var}; write higher ones as a system"
                        ),
                        1 => format!(
                            "an initial condition must give {0} or {0}_{t_var}",
                            unknowns.names[term.unknown]
                        ),
                        _ => format!(
                            "a boundary condition must use {0} or {0}_{x_var}",
                            unknowns.names[term.unknown]
                        ),
                    }));
                }
                if here == 0 {
                    let order = &mut time_orders[term.unknown];
                    *order = t_order.max(*order);
                }
                Ok(Expr::Ident(field_name(term.unknown, term.orders)))
            };
            let pair = (
                unknowns.rewrite(left, &mut replace)?,
                unknowns.rewrite(right, &mut replace)?,
            );
            match place {
                Some(0) => inner.push(pair),
                Some(1) => initial.push(pair),
                Some(side) => edges[side - 2].push(pair),
                None => {
                    return Err(invalid(
                        "every constraint must contain one of the unknown functions",
                    ));
                }
            }
        }
        if inner.len() != count {
            return Err(invalid(format!(
                "{count} unknown function(s) need as many equations, found {}",
                inner.len()
            )));
        }
        // An unknown with a second derivative by time gets its first one as a
        // further unknown.
        let speeds: Vec<usize> = (0..count).filter(|i| time_orders[*i] == 2).collect();
        let total = count + speeds.len();
        let moving: Vec<usize> = (0..count).filter(|i| time_orders[*i] > 0).collect();
        let resting: Vec<usize> = (0..count).filter(|i| time_orders[*i] == 0).collect();
        if moving.is_empty() {
            return Err(invalid(format!(
                "the equations contain no derivative by {t_var}; use relax or multigrid"
            )));
        }
        let top = |unknown: usize| field_name(unknown, [0, time_orders[unknown]]);
        let (dynamic, algebraic): (Vec<Equation>, Vec<Equation>) =
            inner.into_iter().partition(|(left, right)| {
                moving
                    .iter()
                    .any(|i| mentions(left, &top(*i)) || mentions(right, &top(*i)))
            });
        if dynamic.len() != moving.len() {
            return Err(invalid(format!(
                "every unknown function with a derivative by {t_var} needs its own equation"
            )));
        }

        let scope = (self, ctx, name);
        // Values at the start, first as given to learn the units.
        let starts: Vec<(usize, usize)> = (0..count)
            .map(|unknown| (unknown, 0))
            .chain(speeds.iter().map(|unknown| (*unknown, 1)))
            .collect();
        let mut metas: Vec<ScalarMeta> = Vec::new();
        let mut state = vec![0.0; space_points * total];
        let mut stated: Vec<(usize, Expr)> = Vec::new();
        for (left, right) in &initial {
            let found = [(left, right), (right, left)].into_iter().find_map(|(side, other)| {
                let index = starts.iter().position(|(unknown, order)| {
                    matches!(side, Expr::Ident(ident) if *ident == field_name(*unknown, [0, *order]))
                })?;
                Some((index, other.clone()))
            });
            let Some((index, value)) = found else {
                return Err(invalid(format!(
                    "write the initial conditions as {}({x_var}, {}) = ...",
                    unknowns.names[0],
                    t_meta
                        .to_value(time.0)
                        .map_or_else(|_| "0".to_string(), |_| time.0.to_string())
                )));
            };
            if stated.iter().any(|(other, _)| *other == index) {
                return Err(invalid(
                    "there are two initial conditions for the same function",
                ));
            }
            stated.push((index, value));
        }
        if let Some((unknown, order)) = starts
            .iter()
            .enumerate()
            .find(|(index, (unknown, _))| {
                time_orders[*unknown] > 0 && !stated.iter().any(|(other, _)| other == index)
            })
            .map(|(_, start)| start)
        {
            let suffix = if *order == 1 {
                format!("_{t_var}")
            } else {
                String::new()
            };
            return Err(invalid(format!(
                "an initial condition for {}{suffix} is missing",
                unknowns.names[*unknown]
            )));
        }
        let at_start = Functions::new(
            scope,
            std::slice::from_ref(&x_var),
            stated.iter().map(|(_, value)| value.clone()),
        )?;
        let position =
            |point: usize| space.0 + (space.1 - space.0) * point as f64 / (space_points - 1) as f64;
        let mut start_metas: Vec<Option<ScalarMeta>> = vec![None; total];
        for (function, (index, _)) in stated.iter().enumerate() {
            for point in 0..space_points {
                let value = at_start.call(function, &[x_meta.to_value(position(point))?])?;
                let (number, meta) = ScalarMeta::from_value(&value, "a real initial value")?;
                state[point * total + index] = number;
                let slot = &mut start_metas[*index];
                match slot {
                    Some(known) if number != 0.0 && known.dim != meta.dim => {
                        return Err(ValueError::DimensionMismatch);
                    }
                    None if number != 0.0 || meta.dim != Dimension::DIMENSIONLESS => {
                        *slot = Some(meta);
                    }
                    _ => {}
                }
            }
        }
        for (index, (unknown, order)) in starts.iter().enumerate() {
            let speed = speeds
                .iter()
                .position(|other| other == unknown)
                .and_then(|speed| start_metas[count + speed].clone());
            let meta = match (order, &start_metas[index], speed) {
                (0, Some(meta), _) => meta.clone(),
                (0, None, Some(speed)) => plain(multiplied(speed.dim, t_meta.dim, 1)?),
                (0, None, None) => plain(Dimension::DIMENSIONLESS),
                _ => {
                    let dim = divided(metas[*unknown].dim, t_meta.dim, 1)?;
                    if start_metas[index]
                        .as_ref()
                        .is_some_and(|meta| meta.dim != dim)
                    {
                        return Err(ValueError::DimensionMismatch);
                    }
                    plain(dim)
                }
            };
            metas.push(meta);
        }

        // Parameters: position, time, the fields with their derivatives by
        // position, then the highest derivatives by time.
        let mut field_metas = Vec::with_capacity(3 * total);
        let mut fields = Vec::with_capacity(3 * total);
        for (index, (unknown, order)) in starts.iter().enumerate() {
            for x_order in 0..3 {
                fields.push(field_name(*unknown, [x_order, *order]));
                field_metas.push(plain(divided(metas[index].dim, x_meta.dim, x_order)?));
            }
        }
        let mut params = vec![x_var.clone(), t_var.clone()];
        params.extend(fields);
        let resting_equations = Functions::new(
            scope,
            &params,
            algebraic
                .iter()
                .flat_map(|(left, right)| [left.clone(), right.clone()]),
        )?;
        params.extend(moving.iter().map(|unknown| top(*unknown)));
        let solved = Solved::new(scope, &params, &dynamic)?;
        let top_metas = moving
            .iter()
            .map(|i| Ok(plain(divided(metas[*i].dim, t_meta.dim, time_orders[*i])?)))
            .collect::<Result<Vec<_>, ValueError>>()?;

        // Boundary conditions give a value or a slope at an end, which may
        // depend on the values there.
        let mut kinds = vec![[Edge::Free; 2]; total];
        let mut sides = Vec::with_capacity(2);
        for (side, conditions) in edges.iter().enumerate() {
            let mut targets: Vec<(usize, usize)> = Vec::new();
            for wanted in [1, 0] {
                for (left, right) in conditions {
                    let has = |unknown: usize, order: usize| {
                        let name = field_name(unknown, [order, 0]);
                        mentions(left, &name) || mentions(right, &name)
                    };
                    let slope = (0..count).any(|unknown| has(unknown, 1));
                    if slope != (wanted == 1) {
                        continue;
                    }
                    let target = (0..count).find(|unknown| {
                        has(*unknown, wanted) && !targets.iter().any(|(other, _)| other == unknown)
                    });
                    let Some(target) = target else {
                        return Err(invalid(format!(
                            "there are too many boundary conditions at one end of {x_var}"
                        )));
                    };
                    targets.push((target, wanted));
                    kinds[target][side] = if wanted == 1 {
                        Edge::Slope
                    } else {
                        Edge::Value
                    };
                }
            }
            let mut ordered: Vec<Equation> = Vec::with_capacity(conditions.len());
            for wanted in [true, false] {
                ordered.extend(
                    conditions
                        .iter()
                        .filter(|(left, right)| {
                            let slope = (0..count).any(|unknown| {
                                let name = field_name(unknown, [1, 0]);
                                mentions(left, &name) || mentions(right, &name)
                            });
                            slope == wanted
                        })
                        .cloned(),
                );
            }
            let mut params = vec![t_var.clone()];
            params.extend(
                (0..count).map(|unknown| match targets.contains(&(unknown, 0)) {
                    // Given by the conditions, so not a parameter of its own.
                    true => format!("__unused{unknown}"),
                    false => field_name(unknown, [0, 0]),
                }),
            );
            params.extend(
                targets
                    .iter()
                    .map(|(unknown, order)| field_name(*unknown, [*order, 0])),
            );
            let metas = targets
                .iter()
                .map(|(unknown, order)| {
                    Ok(plain(divided(metas[*unknown].dim, x_meta.dim, *order)?))
                })
                .collect::<Result<Vec<_>, ValueError>>()?;
            sides.push((Solved::new(scope, &params, &ordered)?, targets, metas));
        }

        let mut arguments = vec![Value::Undefined; params.len()];
        let problem = LineProblem {
            space,
            points: space_points,
            time,
            times: time_points,
            dynamic: (0..total)
                .map(|index| index >= count || time_orders[index] > 0)
                .collect(),
            edges: kinds,
            initial: state,
            rhs: Box::new(|point, out| {
                arguments[0] = x_meta.to_value(point.x)?;
                arguments[1] = t_meta.to_value(point.t)?;
                for index in 0..total {
                    let numbers = [point.u[index], point.ux[index], point.uxx[index]];
                    for (order, number) in numbers.into_iter().enumerate() {
                        let slot = 3 * index + order;
                        arguments[2 + slot] = field_metas[slot].to_value(number)?;
                    }
                }
                let rates = solved.solve(&mut arguments, &top_metas)?;
                for (unknown, rate) in moving.iter().zip(rates) {
                    match speeds.iter().position(|other| other == unknown) {
                        Some(speed) => {
                            out[*unknown] = point.u[count + speed];
                            out[count + speed] = rate;
                        }
                        None => out[*unknown] = rate,
                    }
                }
                let known = &arguments[..2 + 3 * total];
                for (index, unknown) in resting.iter().enumerate() {
                    out[*unknown] = resting_equations.mismatch(index, known)?;
                }
                Ok(())
            }),
            edge_values: Box::new(|t, ends, out| {
                for (side, (solved, targets, target_metas)) in sides.iter().enumerate() {
                    if targets.is_empty() {
                        continue;
                    }
                    let mut arguments = vec![t_meta.to_value(t)?];
                    for (unknown, meta) in metas.iter().enumerate().take(count) {
                        arguments.push(meta.to_value(ends[side][unknown])?);
                    }
                    arguments.resize(1 + count + targets.len(), Value::Undefined);
                    let values = solved.solve(&mut arguments, target_metas)?;
                    for ((unknown, _), value) in targets.iter().zip(values) {
                        out[*unknown][side] = value;
                    }
                }
                Ok(())
            }),
            tol: self.tol,
        };
        let results = problem.solve()?;
        (0..count)
            .map(|unknown| {
                let mut cells = Vec::with_capacity(space_points * time_points);
                for point in 0..space_points {
                    for state in &results {
                        cells.push(metas[unknown].to_value(state[point * total + unknown])?);
                    }
                }
                let table = Value::matrix(space_points, time_points, cells)?;
                let grid = Value::vector(vec![
                    x_meta.to_value(space.0)?,
                    x_meta.to_value(space.1)?,
                    t_meta.to_value(time.0)?,
                    t_meta.to_value(time.1)?,
                ])?;
                let name = &unknowns.names[unknown];
                Ok((
                    name.clone(),
                    solvers::solution_field(name, [&x_var, &t_var], table, grid),
                ))
            })
            .collect()
    }

    /// Value of a solution returned by `Odesolve` or `Pdesolve`. The tables
    /// are read where they are; as arguments they would be copied.
    #[inline(never)]
    pub(super) fn eval_solution(
        &self,
        name: &str,
        args: &[Expr],
        ctx: &EvalContext<'_>,
    ) -> Result<Value, ValueError> {
        let table = |arg: &Expr| match (arg, ctx.frame) {
            (Expr::Ident(name), Some(frame)) => frame
                .function
                .captured
                .get(name)
                .ok_or_else(|| invalid("the solution of the differential equation is missing")),
            _ => Err(ValueError::UnknownFunction(name.to_string())),
        };
        match args {
            [solution, x] => {
                solvers::interpolate_solution(table(solution)?, &self.eval_in(x, ctx)?)
            }
            [solution, grid, x, t] => solvers::interpolate_field(
                table(solution)?,
                table(grid)?,
                [&self.eval_in(x, ctx)?, &self.eval_in(t, ctx)?],
            ),
            _ => Err(ValueError::UnknownFunction(name.to_string())),
        }
    }
}

fn state_name(unknown: usize, order: usize) -> String {
    format!("__y{unknown}_{order}")
}

fn sample_name(index: usize) -> String {
    format!("__at{index}")
}

fn field_name(unknown: usize, [x, t]: [usize; 2]) -> String {
    format!("__u{unknown}_{x}_{t}")
}

/// Whether a solver call names unknown functions, as in `Odesolve(y(x), b)`,
/// and is not the integrator `Odesolve(y0, x1, x2, n, D)`.
pub fn is_differential_block_call(call: &Expr) -> bool {
    let Expr::Call { name, args } = call else {
        return false;
    };
    match NameLabel::base(name).to_ascii_lowercase().as_str() {
        "pdesolve" => true,
        "odesolve" => {
            let args = match args.as_slice() {
                [args @ .., Expr::String(_)] if args.len() <= 4 => args,
                args => args,
            };
            args.len() <= 3 || matches!(args, [_, Expr::Ident(_), _, Expr::Number(_)])
        }
        _ => false,
    }
}
