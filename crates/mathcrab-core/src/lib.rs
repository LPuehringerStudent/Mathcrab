//! Mathcrab core: expression AST, values and the evaluation engine.

pub mod ast;
pub mod eval;

pub use ast::{BinOp, Expr, Statement};
pub use eval::{Environment, EvalError};
pub use mathcrab_units::{Dimension, Quantity};
