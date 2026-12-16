//! Evaluation of expressions against an environment of definitions.

use std::collections::HashMap;
use std::fmt;

use mathcrab_units::{Dimension, Quantity, lookup_unit};

use crate::ast::{BinOp, Expr, Statement};

#[derive(Debug, Clone, PartialEq)]
pub enum EvalError {
    UndefinedVariable(String),
    DimensionMismatch,
    NonScalarExponent,
    UnknownFunction(String),
    WrongArity {
        name: String,
        expected: &'static str,
        got: usize,
    },
    InvalidArgument(String),
}

impl fmt::Display for EvalError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UndefinedVariable(n) => write!(f, "this variable is undefined: {n}"),
            Self::DimensionMismatch => f.write_str("the units in this expression do not match"),
            Self::NonScalarExponent => f.write_str("exponents must be dimensionless integers"),
            Self::UnknownFunction(n) => write!(f, "this function is undefined: {n}"),
            Self::WrongArity {
                name,
                expected,
                got,
            } => write!(
                f,
                "function {name} expects {expected} argument(s), got {got}"
            ),
            Self::InvalidArgument(msg) => write!(f, "invalid function argument: {msg}"),
        }
    }
}

impl std::error::Error for EvalError {}

/// Variables defined so far. Worksheets are evaluated top-to-bottom,
/// left-to-right, so a region only sees definitions above it.
#[derive(Debug, Default, Clone)]
pub struct Environment {
    vars: HashMap<String, Quantity>,
}

impl Environment {
    pub fn new() -> Self {
        Self::default()
    }

    /// Execute a statement. Definitions return the defined value.
    pub fn exec(&mut self, stmt: &Statement) -> Result<Quantity, EvalError> {
        match stmt {
            Statement::Define { name, expr } => {
                let v = self.eval(expr)?;
                self.vars.insert(name.clone(), v);
                Ok(v)
            }
            Statement::Evaluate(expr) => self.eval(expr),
        }
    }

    pub fn eval(&self, expr: &Expr) -> Result<Quantity, EvalError> {
        match expr {
            Expr::Number(n) => Ok(Quantity::scalar(*n)),
            Expr::Ident(name) => self
                .vars
                .get(name)
                .copied()
                .or_else(|| match name.as_str() {
                    "pi" | "π" => Some(Quantity::scalar(std::f64::consts::PI)),
                    "e" => Some(Quantity::scalar(std::f64::consts::E)),
                    _ => None,
                })
                .or_else(|| lookup_unit(name))
                .ok_or_else(|| EvalError::UndefinedVariable(name.clone())),
            Expr::Neg(e) => {
                let v = self.eval(e)?;
                Ok(Quantity::new(-v.value, v.dim))
            }
            Expr::Call { name, args } => self.eval_call(name, args),
            Expr::Binary { op, lhs, rhs } => {
                let a = self.eval(lhs)?;
                let b = self.eval(rhs)?;
                match op {
                    BinOp::Add | BinOp::Sub => {
                        if a.dim != b.dim {
                            return Err(EvalError::DimensionMismatch);
                        }
                        let v = if *op == BinOp::Add {
                            a.value + b.value
                        } else {
                            a.value - b.value
                        };
                        Ok(Quantity::new(v, a.dim))
                    }
                    BinOp::Mul => Ok(Quantity::new(a.value * b.value, a.dim * b.dim)),
                    BinOp::Div => Ok(Quantity::new(a.value / b.value, a.dim / b.dim)),
                    BinOp::Pow => {
                        if !b.dim.is_dimensionless() {
                            return Err(EvalError::NonScalarExponent);
                        }
                        if a.dim.is_dimensionless() {
                            return Ok(Quantity::scalar(a.value.powf(b.value)));
                        }
                        if b.value.fract() != 0.0 || b.value.abs() > i8::MAX as f64 {
                            return Err(EvalError::NonScalarExponent);
                        }
                        let n = b.value as i8;
                        Ok(Quantity::new(a.value.powi(n.into()), a.dim.powi(n)))
                    }
                }
            }
        }
    }

    fn eval_call(&self, name: &str, args: &[Expr]) -> Result<Quantity, EvalError> {
        let vals: Vec<Quantity> = args
            .iter()
            .map(|arg| self.eval(arg))
            .collect::<Result<_, _>>()?;
        let lowered = name.to_ascii_lowercase();
        let result = match lowered.as_str() {
            "sin" => unary_dimensionless(&lowered, &vals, f64::sin)?,
            "cos" => unary_dimensionless(&lowered, &vals, f64::cos)?,
            "tan" => unary_dimensionless(&lowered, &vals, f64::tan)?,
            "asin" => unary_dimensionless(&lowered, &vals, f64::asin)?,
            "acos" => unary_dimensionless(&lowered, &vals, f64::acos)?,
            "atan" => unary_dimensionless(&lowered, &vals, f64::atan)?,
            "sinh" => unary_dimensionless(&lowered, &vals, f64::sinh)?,
            "cosh" => unary_dimensionless(&lowered, &vals, f64::cosh)?,
            "tanh" => unary_dimensionless(&lowered, &vals, f64::tanh)?,
            "asinh" => unary_dimensionless(&lowered, &vals, f64::asinh)?,
            "acosh" => unary_dimensionless(&lowered, &vals, f64::acosh)?,
            "atanh" => unary_dimensionless(&lowered, &vals, f64::atanh)?,
            "exp" => unary_dimensionless(&lowered, &vals, f64::exp)?,
            "ln" => unary_dimensionless(&lowered, &vals, f64::ln)?,
            "log" | "log10" => unary_dimensionless(&lowered, &vals, f64::log10)?,
            "log2" => unary_dimensionless(&lowered, &vals, f64::log2)?,
            "abs" => {
                let x = one_arg(&lowered, &vals)?;
                Quantity::new(x.value.abs(), x.dim)
            }
            "sqrt" => {
                let x = one_arg(&lowered, &vals)?;
                sqrt_quantity(x)?
            }
            "ceil" => unary_dimensionless(&lowered, &vals, f64::ceil)?,
            "floor" => unary_dimensionless(&lowered, &vals, f64::floor)?,
            "round" => unary_dimensionless(&lowered, &vals, f64::round)?,
            "trunc" => unary_dimensionless(&lowered, &vals, f64::trunc)?,
            "sign" | "signum" => {
                let x = one_arg(&lowered, &vals)?;
                let sign = if x.value > 0.0 {
                    1.0
                } else if x.value < 0.0 {
                    -1.0
                } else {
                    0.0
                };
                Quantity::scalar(sign)
            }
            "atan2" => {
                if vals.len() != 2 {
                    return Err(wrong_arity(&lowered, "2", vals.len()));
                }
                if vals[0].dim != vals[1].dim {
                    return Err(EvalError::DimensionMismatch);
                }
                Quantity::scalar(vals[0].value.atan2(vals[1].value))
            }
            "mod" => {
                if vals.len() != 2 {
                    return Err(wrong_arity(&lowered, "2", vals.len()));
                }
                if vals[0].dim != vals[1].dim {
                    return Err(EvalError::DimensionMismatch);
                }
                let q = (vals[0].value / vals[1].value).floor();
                Quantity::new(vals[0].value - vals[1].value * q, vals[0].dim)
            }
            "min" | "max" => {
                if vals.len() < 2 {
                    return Err(wrong_arity(&lowered, "at least 2", vals.len()));
                }
                let dim = vals[0].dim;
                if vals.iter().any(|v| v.dim != dim) {
                    return Err(EvalError::DimensionMismatch);
                }
                let value = vals
                    .iter()
                    .map(|v| v.value)
                    .reduce(|a, b| if lowered == "min" { a.min(b) } else { a.max(b) })
                    .expect("arity checked above");
                Quantity::new(value, dim)
            }
            _ => return Err(EvalError::UnknownFunction(name.to_string())),
        };
        Ok(result)
    }
}

fn wrong_arity(name: &str, expected: &'static str, got: usize) -> EvalError {
    EvalError::WrongArity {
        name: name.to_string(),
        expected,
        got,
    }
}

fn one_arg<'a>(name: &str, args: &'a [Quantity]) -> Result<&'a Quantity, EvalError> {
    match args {
        [arg] => Ok(arg),
        _ => Err(wrong_arity(name, "1", args.len())),
    }
}

fn unary_dimensionless(
    name: &str,
    args: &[Quantity],
    f: fn(f64) -> f64,
) -> Result<Quantity, EvalError> {
    let x = one_arg(name, args)?;
    if !x.dim.is_dimensionless() {
        return Err(EvalError::DimensionMismatch);
    }
    Ok(Quantity::scalar(f(x.value)))
}

fn sqrt_quantity(x: &Quantity) -> Result<Quantity, EvalError> {
    let mut out = [0i8; 7];
    for (i, e) in x.dim.0.iter().enumerate() {
        if e % 2 != 0 {
            return Err(EvalError::InvalidArgument(
                "square root needs even unit exponents".into(),
            ));
        }
        out[i] = e / 2;
    }
    Ok(Quantity::new(x.value.sqrt(), Dimension(out)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn num(n: f64) -> Box<Expr> {
        Box::new(Expr::Number(n))
    }

    #[test]
    fn define_then_use() {
        let mut env = Environment::new();
        env.exec(&Statement::Define {
            name: "x".into(),
            expr: Expr::Number(3.0),
        })
        .unwrap();
        let r = env
            .eval(&Expr::Binary {
                op: BinOp::Pow,
                lhs: Box::new(Expr::Ident("x".into())),
                rhs: num(2.0),
            })
            .unwrap();
        assert_eq!(r.value, 9.0);
    }

    #[test]
    fn adding_length_to_time_fails() {
        let env = Environment::new();
        let e = Expr::Binary {
            op: BinOp::Add,
            lhs: Box::new(Expr::Ident("m".into())),
            rhs: Box::new(Expr::Ident("s".into())),
        };
        assert_eq!(env.eval(&e), Err(EvalError::DimensionMismatch));
    }
}
