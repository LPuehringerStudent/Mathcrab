//! Partial evaluation of sampled expressions.
//!
//! A trace evaluates its expression hundreds of times while only the sampling
//! parameter changes. Factors such as `1 * kN`, and the values that functions
//! read from the scope they were defined in, stay the same: they are computed
//! once here and bound to private names. Operations are never reordered, so
//! every sample keeps its exact value.

use std::collections::HashMap;
use std::sync::Arc;

use mathcrab_core::{BinOp, Environment, Expr, FunctionValue, Value};

use crate::bindings::mentioned_names;

/// Expressions nested deeper than this are left alone.
const MAX_EXPR_DEPTH: usize = 64;

/// Functions calling each other through more levels than this are left alone.
const MAX_CALL_DEPTH: usize = 32;

/// Builtins that take plain values and return the same result every time.
const PURE_BUILTINS: [&str; 12] = [
    "sin", "cos", "tan", "asin", "acos", "atan", "atan2", "exp", "ln", "log", "sqrt", "abs",
];

/// Precompute the constant parts of `exprs` for evaluating them many times.
///
/// Returns the environment to evaluate the rewritten expressions in.
/// `parameters` are the names the caller binds before each evaluation.
pub(crate) fn specialize<const N: usize>(
    exprs: [&Expr; N],
    env: &Environment,
    parameters: &[&str],
) -> (Environment, [Expr; N]) {
    let mut specializer = Specializer {
        env,
        functions: HashMap::new(),
    };
    let mut local = env.clone();
    let mut folder = Folder::new(env, |name| env.get(name), parameters, "");
    let exprs = exprs.map(|expr| folder.fold_root(expr));
    for (name, value) in folder.constants {
        local.define(name, value);
    }
    for expr in &exprs {
        for name in mentioned_names(expr) {
            if let Some(Value::Function(function)) = env.get(name)
                && !parameters.contains(&name)
            {
                let function = specializer.function(function, 0);
                local.define(name, Value::Function(function));
            }
        }
    }
    (local, exprs)
}

struct Specializer<'a> {
    env: &'a Environment,
    /// Finished functions by the address of the original, which the borrowed
    /// environment keeps alive.
    functions: HashMap<*const FunctionValue, Arc<FunctionValue>>,
}

impl Specializer<'_> {
    fn function(&mut self, function: &Arc<FunctionValue>, depth: usize) -> Arc<FunctionValue> {
        if depth > MAX_CALL_DEPTH {
            return Arc::clone(function);
        }
        let address = Arc::as_ptr(function);
        if let Some(done) = self.functions.get(&address) {
            return Arc::clone(done);
        }
        let parameters: Vec<&str> = function.params.iter().map(String::as_str).collect();
        let own_name = function.name.as_deref().unwrap_or("");
        let captured = &function.captured;
        let mut folder = Folder::new(self.env, |name| captured.get(name), &parameters, own_name);
        let body = folder.fold_root(&function.body);
        let mut scope: HashMap<String, Value> = folder.constants.into_iter().collect();
        // Functions capture the whole worksheet; the few names they use are
        // found much faster on their own.
        for name in mentioned_names(&body) {
            let Some(value) = captured.get(name) else {
                continue;
            };
            let value = match value {
                Value::Function(inner) => Value::Function(self.function(inner, depth + 1)),
                value => value.clone(),
            };
            scope.insert(name.to_string(), value);
        }
        let specialized = Arc::new(FunctionValue::new(
            function.name.clone(),
            function.params.clone(),
            Arc::new(body),
            Arc::new(scope),
        ));
        self.functions.insert(address, Arc::clone(&specialized));
        specialized
    }
}

/// Replaces the constant parts of one function body or expression.
struct Folder<'a, L> {
    /// Value a name has in the scope of the expression.
    lookup: L,
    /// Names whose value changes between evaluations.
    parameters: &'a [&'a str],
    /// Name the surrounding function calls itself by, or empty.
    own_name: &'a str,
    /// Holds every name that constant parts read.
    scratch: Environment,
    constants: Vec<(String, Value)>,
}

impl<'a, L: Fn(&str) -> Option<&'a Value>> Folder<'a, L> {
    fn new(env: &Environment, lookup: L, parameters: &'a [&'a str], own_name: &'a str) -> Self {
        let mut scratch = Environment::new();
        scratch.set_origin(env.origin());
        // Both tolerances come from an environment that validated them.
        let _ = scratch.set_tol(env.tol());
        let _ = scratch.set_ctol(env.ctol());
        Self {
            lookup,
            parameters,
            own_name,
            scratch,
            constants: Vec::new(),
        }
    }

    fn fold_root(&mut self, expr: &Expr) -> Expr {
        self.fold_child(expr, 0)
    }

    /// Fold `expr` and, when all of it is constant, replace it by its value.
    fn fold_child(&mut self, expr: &Expr, depth: usize) -> Expr {
        match self.fold(expr, depth) {
            Folded::Varying(expr) => expr,
            Folded::Constant => self.constant(expr),
        }
    }

    /// Bind the value of the constant `expr` to a private name.
    fn constant(&mut self, expr: &Expr) -> Expr {
        let is_cheap = match expr {
            Expr::Number(_) => true,
            Expr::Ident(name) => (self.lookup)(name).is_some(),
            _ => false,
        };
        if is_cheap {
            return expr.clone();
        }
        match self.scratch.eval(expr) {
            Ok(value @ (Value::Number(_) | Value::Quantity(_))) => {
                // No worksheet identifier contains a space.
                let name = format!(" {}", self.constants.len());
                self.constants.push((name.clone(), value));
                Expr::Ident(name)
            }
            // Let each sample report the problem.
            _ => expr.clone(),
        }
    }

    fn is_unbound(&self, name: &str) -> bool {
        !self.parameters.contains(&name) && name != self.own_name && (self.lookup)(name).is_none()
    }

    fn fold(&mut self, expr: &Expr, depth: usize) -> Folded {
        if depth > MAX_EXPR_DEPTH {
            return Folded::Varying(expr.clone());
        }
        let depth = depth + 1;
        match expr {
            Expr::Number(_) => Folded::Constant,
            Expr::Ident(name) => {
                if self.parameters.contains(&name.as_str()) {
                    return Folded::Varying(expr.clone());
                }
                match (self.lookup)(name) {
                    // Arrays stay: vectorization decides how they combine.
                    Some(value @ (Value::Number(_) | Value::Quantity(_))) => {
                        self.scratch.define(name.as_str(), value.clone());
                        Folded::Constant
                    }
                    None if name != self.own_name => Folded::Constant,
                    _ => Folded::Varying(expr.clone()),
                }
            }
            Expr::Neg(inner) => match self.fold(inner, depth) {
                Folded::Constant => Folded::Constant,
                Folded::Varying(inner) => Folded::Varying(Expr::Neg(Box::new(inner))),
            },
            Expr::Binary { op, lhs, rhs } => self.fold_binary(*op, lhs, rhs, depth),
            Expr::Call { name, args } => self.fold_call(name, args, depth),
            Expr::Compare { op, lhs, rhs } => Folded::Varying(Expr::Compare {
                op: *op,
                lhs: Box::new(self.fold_child(lhs, depth)),
                rhs: Box::new(self.fold_child(rhs, depth)),
            }),
            Expr::Logical { op, lhs, rhs } => Folded::Varying(Expr::Logical {
                op: *op,
                lhs: Box::new(self.fold_child(lhs, depth)),
                rhs: Box::new(self.fold_child(rhs, depth)),
            }),
            // Programs and calculus operators bind names of their own.
            other => Folded::Varying(other.clone()),
        }
    }

    fn fold_binary(&mut self, op: BinOp, lhs: &Expr, rhs: &Expr, depth: usize) -> Folded {
        let (lhs, rhs) = match (self.fold(lhs, depth), self.fold(rhs, depth)) {
            (Folded::Constant, Folded::Constant) => return Folded::Constant,
            (Folded::Constant, Folded::Varying(rhs)) => (self.constant(lhs), rhs),
            (Folded::Varying(lhs), Folded::Constant) => (lhs, self.constant(rhs)),
            (Folded::Varying(lhs), Folded::Varying(rhs)) => (lhs, rhs),
        };
        Folded::Varying(Expr::Binary {
            op,
            lhs: Box::new(lhs),
            rhs: Box::new(rhs),
        })
    }

    fn fold_call(&mut self, name: &str, args: &[Expr], depth: usize) -> Folded {
        let is_builtin = self.is_unbound(name);
        let is_pure = PURE_BUILTINS.contains(&name);
        if is_builtin && !is_pure && !name.eq_ignore_ascii_case("if") {
            // Some builtins treat an argument as a formula with its own
            // variable, such as `root(x^2 - 2, x)`.
            return Folded::Varying(Expr::Call {
                name: name.to_string(),
                args: args.to_vec(),
            });
        }
        let folded: Vec<Folded> = args.iter().map(|arg| self.fold(arg, depth)).collect();
        if is_builtin && is_pure && folded.iter().all(|arg| matches!(arg, Folded::Constant)) {
            return Folded::Constant;
        }
        let args = folded
            .into_iter()
            .zip(args)
            .map(|(folded, arg)| match folded {
                Folded::Varying(arg) => arg,
                Folded::Constant => self.constant(arg),
            })
            .collect();
        Folded::Varying(Expr::Call {
            name: name.to_string(),
            args,
        })
    }
}

enum Folded {
    /// The whole expression has the same value in every evaluation.
    Constant,
    /// Rewritten expression that depends on a parameter.
    Varying(Expr),
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::eval::parse_expression as parse_expr;
    use mathcrab_core::Number;
    use mathcrab_parser::parse_statement;

    fn worksheet(sources: &[&str]) -> Environment {
        let mut env = Environment::new();
        for source in sources {
            env.exec(&parse_statement(source).unwrap()).unwrap();
        }
        env
    }

    fn assert_same(source: &str, env: &Environment) -> Expr {
        let expr = parse_expr(source).unwrap();
        let (mut local, [special]) = specialize([&expr], env, &["x"]);
        let mut plain = env.clone();
        for x in [-2.5, 0.0, 0.1, 1.0, 3.75] {
            let x = Value::Number(Number::Real(x));
            plain.define("x", x.clone());
            local.define("x", x);
            assert_eq!(
                format!("{:?}", plain.eval(&expr)),
                format!("{:?}", local.eval(&special)),
                "{source}"
            );
        }
        special
    }

    #[test]
    fn samples_keep_their_exact_value() {
        let env = worksheet(&[
            "w := 12 * kN / m",
            "L := 6 * m",
            "v := [1, 2, 3]",
            "V(x) := w * (L / 2 - x)",
            "V_kN(x) := V(x * 1 * m) / (1 * kN)",
            "fact(n) := if(n <= 0, 1, n * fact(n - 1))",
            "slope(x) := d/dx V_kN(x)",
            "w := 1 * kN / m",
        ]);
        for source in [
            "V_kN(x)",
            "V_kN(2) + x",
            "slope(x)",
            "fact(3) * x",
            "x * w / (1 * kN / m) + 0.1 * 3 * sqrt(2) * x",
            "exp(-0.3 * 1.7 * x) * L",
            "if(x < 1 - 0.9, 1 / 0, x^(1 + 1))",
            "v[1] * x + v * v",
            "root(m^2 - 2, m, 0, 5) * x",
            "1 / 0 * x",
            "missing * 2 * x",
            "x + L",
            "sum(k * x, k, 1, 3)",
        ] {
            assert_same(source, &env);
        }
    }

    #[test]
    fn constant_factors_are_computed_once() {
        let env = worksheet(&["a := 3"]);
        let special = assert_same("x * (2 * a) / (1 * kN)", &env);
        let expected = parse_expr("x * p / q").unwrap();
        let rename = |text: String| text.replace("\" 0\"", "\"p\"").replace("\" 1\"", "\"q\"");
        assert_eq!(rename(format!("{special:?}")), format!("{expected:?}"));
    }
}
