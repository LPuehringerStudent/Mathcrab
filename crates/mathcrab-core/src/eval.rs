//! Evaluation of expressions against an environment of definitions.

use std::collections::HashMap;
use std::fmt;

use mathcrab_units::{Quantity, lookup_unit};

use crate::ast::{BinOp, Expr, Statement};

#[derive(Debug, Clone, PartialEq)]
pub enum EvalError {
    UndefinedVariable(String),
    DimensionMismatch,
    NonScalarExponent,
}

impl fmt::Display for EvalError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UndefinedVariable(n) => write!(f, "this variable is undefined: {n}"),
            Self::DimensionMismatch => f.write_str("the units in this expression do not match"),
            Self::NonScalarExponent => f.write_str("exponents must be dimensionless integers"),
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
                .or_else(|| lookup_unit(name))
                .ok_or_else(|| EvalError::UndefinedVariable(name.clone())),
            Expr::Neg(e) => {
                let v = self.eval(e)?;
                Ok(Quantity::new(-v.value, v.dim))
            }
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
