//! Snapshot of every worksheet value a set of expressions can read.
//!
//! Two equal snapshots guarantee equal evaluation results, which lets the
//! trace cache skip sampling without trusting a dependency graph. Functions
//! capture the whole worksheet scope, so comparing them directly would
//! invalidate every trace on every edit; the snapshot follows only the names
//! their bodies mention.

use std::collections::HashMap;
use std::sync::Arc;

use mathcrab_core::{Environment, Expr, FunctionValue, IterationBounds, ProgramStep, Value};

use crate::eval::parse_expression;

/// Builtins that advance the environment's random state.
const RANDOM_BUILTINS: [&str; 19] = [
    "rnorm",
    "runif",
    "rexp",
    "rgamma",
    "rbeta",
    "rchisq",
    "rt",
    "rf",
    "rweibull",
    "rlnorm",
    "rcauchy",
    "rlogis",
    "rbinom",
    "rpois",
    "rgeom",
    "rhypergeom",
    "rnbinom",
    "rnd",
    "seed",
];

/// How one mentioned name resolves.
#[derive(Debug, Clone, PartialEq)]
enum Binding {
    /// Constant, unit, builtin, sampling parameter, or undefined name.
    Unbound,
    /// Plain data.
    Data(Value),
    /// User function; the names in its body follow in the snapshot.
    Function {
        params: Vec<String>,
        body: Arc<Expr>,
    },
    /// Same name in the same scope as the entry with this index.
    Seen(usize),
}

/// Everything outside the expressions themselves that decides their result.
///
/// Evaluating the same expression sources against two environments with equal
/// bindings gives the same result.
#[derive(Debug, Clone, PartialEq)]
pub struct Bindings {
    origin: i64,
    tol: f64,
    ctol: f64,
    names: Vec<(String, Binding)>,
}

/// Name lookup scope: the worksheet, or the snapshot a function captured.
#[derive(Clone, Copy)]
enum Scope<'a> {
    Worksheet(&'a Environment),
    Function(&'a Arc<FunctionValue>),
}

impl<'a> Scope<'a> {
    fn get(self, name: &str) -> Option<&'a Value> {
        match self {
            Self::Worksheet(env) => env.get(name),
            Self::Function(function) => function.captured.get(name),
        }
    }

    /// Address identifying the scope while the environment is borrowed.
    fn address(self) -> usize {
        match self {
            Self::Worksheet(_) => 0,
            Self::Function(function) => Arc::as_ptr(function) as usize,
        }
    }
}

enum Node<'a> {
    Expr(&'a Expr),
    Step(&'a ProgramStep),
}

impl Bindings {
    /// Collect the bindings the expression `sources` can read from `env`.
    ///
    /// Returns `None` for sources that do not parse or may draw random
    /// numbers; their results must not be reused.
    pub fn of_sources<'a>(
        sources: impl IntoIterator<Item = &'a str>,
        env: &Environment,
    ) -> Option<Self> {
        let exprs: Option<Vec<Expr>> = sources
            .into_iter()
            .map(|source| parse_expression(source).ok())
            .collect();
        Self::capture(&exprs?, env)
    }

    /// Collect the bindings `exprs` can read from `env`.
    ///
    /// Returns `None` when an expression may draw random numbers: its result
    /// then depends on the evaluation history and must not be reused.
    pub(crate) fn capture<'a>(
        exprs: impl IntoIterator<Item = &'a Expr>,
        env: &'a Environment,
    ) -> Option<Self> {
        let mut names: Vec<(String, Binding)> = Vec::new();
        let mut seen: HashMap<(usize, &str), usize> = HashMap::new();
        // Explicit stacks: function bodies may nest deeper than the thread
        // stack allows for recursion.
        let mut pending: Vec<(Node<'_>, Scope<'_>)> = exprs
            .into_iter()
            .map(|expr| (Node::Expr(expr), Scope::Worksheet(env)))
            .collect();
        let mut children = Vec::new();
        let mut mentioned = Vec::new();
        while let Some((node, scope)) = pending.pop() {
            match node {
                Node::Expr(expr) => visit_expr(expr, &mut children, &mut mentioned),
                Node::Step(step) => visit_step(step, &mut children, &mut mentioned),
            }
            pending.extend(children.drain(..).map(|child| (child, scope)));
            for name in mentioned.drain(..) {
                if let Some(&index) = seen.get(&(scope.address(), name)) {
                    names.push((name.to_string(), Binding::Seen(index)));
                    continue;
                }
                seen.insert((scope.address(), name), names.len());
                let binding = match scope.get(name) {
                    Some(Value::Function(function)) => {
                        pending.push((Node::Expr(&function.body), Scope::Function(function)));
                        Binding::Function {
                            params: function.params.clone(),
                            body: Arc::clone(&function.body),
                        }
                    }
                    Some(value) => Binding::Data(value.clone()),
                    None if is_random(name) => return None,
                    None => Binding::Unbound,
                };
                names.push((name.to_string(), binding));
            }
        }
        Some(Self {
            origin: env.origin(),
            tol: env.tol(),
            ctol: env.ctol(),
            names,
        })
    }
}

/// True when evaluating `exprs` may draw random numbers.
pub(crate) fn draws_random(exprs: &[&Expr], env: &Environment) -> bool {
    Bindings::capture(exprs.iter().copied(), env).is_none()
}

/// Every name `expr` mentions, including those it binds itself.
pub(crate) fn mentioned_names(expr: &Expr) -> Vec<&str> {
    let mut names = Vec::new();
    let mut pending = vec![Node::Expr(expr)];
    while let Some(node) = pending.pop() {
        match node {
            Node::Expr(expr) => visit_expr(expr, &mut pending, &mut names),
            Node::Step(step) => visit_step(step, &mut pending, &mut names),
        }
    }
    names
}

fn is_random(name: &str) -> bool {
    RANDOM_BUILTINS
        .iter()
        .any(|builtin| name.eq_ignore_ascii_case(builtin))
}

fn visit_expr<'a>(expr: &'a Expr, children: &mut Vec<Node<'a>>, names: &mut Vec<&'a str>) {
    match expr {
        Expr::Number(_) | Expr::Bool(_) | Expr::String(_) | Expr::AffineQuantity { .. } => {}
        Expr::Ident(name) => names.push(name),
        Expr::Neg(inner) | Expr::Not(inner) => children.push(Node::Expr(inner)),
        Expr::Call { name, args } => {
            names.push(name);
            children.extend(args.iter().map(Node::Expr));
        }
        Expr::Binary { lhs, rhs, .. }
        | Expr::Compare { lhs, rhs, .. }
        | Expr::Logical { lhs, rhs, .. } => {
            children.extend([Node::Expr(lhs), Node::Expr(rhs)]);
        }
        Expr::Vector(items) | Expr::Matrix { data: items, .. } => {
            children.extend(items.iter().map(Node::Expr));
        }
        Expr::Range { start, next, end } => {
            children.extend([Node::Expr(start), Node::Expr(end)]);
            children.extend(next.as_deref().map(Node::Expr));
        }
        Expr::Index { target, indices } => {
            children.push(Node::Expr(target));
            children.extend(indices.iter().map(Node::Expr));
        }
        Expr::Derivative { var, order, body } | Expr::PartialDerivative { var, order, body } => {
            names.push(var);
            children.push(Node::Expr(body));
            children.extend(order.as_deref().map(Node::Expr));
        }
        Expr::Integral {
            var,
            lower,
            upper,
            body,
            ..
        } => {
            names.push(var);
            children.extend([Node::Expr(lower), Node::Expr(upper), Node::Expr(body)]);
        }
        Expr::Summation { var, bounds, body } | Expr::Product { var, bounds, body } => {
            names.push(var);
            children.push(Node::Expr(body));
            match bounds {
                IterationBounds::Bounds { lower, upper } => {
                    children.extend([Node::Expr(lower), Node::Expr(upper)]);
                }
                IterationBounds::Range(range) => children.push(Node::Expr(range)),
            }
        }
        Expr::Gradient { vars, body } => {
            names.extend(vars.iter().map(String::as_str));
            children.push(Node::Expr(body));
        }
        Expr::Limit {
            var, target, body, ..
        } => {
            names.push(var);
            children.extend([Node::Expr(target), Node::Expr(body)]);
        }
        Expr::Program(steps) => children.extend(steps.iter().map(Node::Step)),
    }
}

fn visit_step<'a>(step: &'a ProgramStep, children: &mut Vec<Node<'a>>, names: &mut Vec<&'a str>) {
    match step {
        ProgramStep::LocalAssign { target, expr } => {
            children.extend([Node::Expr(target), Node::Expr(expr)]);
        }
        ProgramStep::If {
            condition,
            then_body,
            branches,
            else_body,
        } => {
            children.push(Node::Expr(condition));
            children.extend(then_body.iter().map(Node::Step));
            for branch in branches {
                children.push(Node::Expr(&branch.condition));
                children.extend(branch.body.iter().map(Node::Step));
            }
            children.extend(else_body.iter().flatten().map(Node::Step));
        }
        ProgramStep::For {
            var,
            iterable,
            body,
        } => {
            names.push(var);
            children.push(Node::Expr(iterable));
            children.extend(body.iter().map(Node::Step));
        }
        ProgramStep::While { condition, body } => {
            children.push(Node::Expr(condition));
            children.extend(body.iter().map(Node::Step));
        }
        ProgramStep::Try { body, on_error } => {
            children.extend(body.iter().chain(on_error).map(Node::Step));
        }
        ProgramStep::Break | ProgramStep::Continue => {}
        ProgramStep::Return(expr) | ProgramStep::Expr(expr) => children.push(Node::Expr(expr)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mathcrab_parser::parse_statement;

    fn worksheet(sources: &[&str]) -> Environment {
        let mut env = Environment::new();
        for source in sources {
            env.exec(&parse_statement(source).unwrap()).unwrap();
        }
        env
    }

    fn capture(source: &str, env: &Environment) -> Option<Bindings> {
        Bindings::capture(&[parse_expression(source).unwrap()], env)
    }

    #[test]
    fn only_reachable_values_matter() {
        let base = worksheet(&["a := 1", "b := 2", "f(x) := a * x", "g(x) := f(x) + 1"]);
        let unrelated = worksheet(&["a := 1", "b := 3", "f(x) := a * x", "g(x) := f(x) + 1"]);
        let upstream = worksheet(&["a := 9", "b := 2", "f(x) := a * x", "g(x) := f(x) + 1"]);
        let body = worksheet(&["a := 1", "b := 2", "f(x) := a + x", "g(x) := f(x) + 1"]);
        assert_eq!(capture("g(x)", &base), capture("g(x)", &unrelated));
        assert_ne!(capture("g(x)", &base), capture("g(x)", &upstream));
        assert_ne!(capture("g(x)", &base), capture("g(x)", &body));
        assert_ne!(capture("b * x", &base), capture("b * x", &unrelated));
    }

    #[test]
    fn functions_keep_the_value_captured_at_their_definition() {
        let before = worksheet(&["a := 1", "f(x) := a * x", "a := 2"]);
        let after = worksheet(&["a := 2", "f(x) := a * x", "a := 2"]);
        assert_ne!(capture("f(x)", &before), capture("f(x)", &after));
    }

    #[test]
    fn tolerances_matter_and_random_draws_are_never_captured() {
        let env = worksheet(&["f(x) := x + Rnd(1)", "ok(x) := x"]);
        let mut loose = env.clone();
        loose.set_tol(0.1).unwrap();
        assert_ne!(capture("ok(x)", &env), capture("ok(x)", &loose));
        assert!(capture("f(x)", &env).is_none());
        assert!(capture("ok(x)", &env).is_some());
    }

    #[test]
    fn recursive_functions_terminate() {
        let env = worksheet(&["f(n) := if(n <= 0, 0, f(n - 1))"]);
        assert!(capture("f(3)", &env).is_some());
    }
}
