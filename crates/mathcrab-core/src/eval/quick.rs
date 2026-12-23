//! Allocation-free evaluation of side-effect-free scalar expressions.
//!
//! [`Environment::quick_real`] and [`Environment::quick_scalar`] handle the
//! expressions that dominate loops, sums, integrands and unit arithmetic:
//! real numbers and linear real quantities combined by operators, array
//! indexing and elementary functions. They return `None` for everything else,
//! including every error, and the caller then runs the full evaluator from
//! scratch. Nothing evaluated here has side effects, so the retry is
//! unobservable and the full evaluator stays the only place that defines
//! diagnostics.

use mathcrab_units::Dimension;

use crate::ast::{BinOp, Expr, LogicalOp};
use crate::numeric::{Number, checked_rem, is_integer};
use crate::ops::compare_reals;
use crate::value::Value;

use super::{
    Binding, Environment, EvalContext, fast_real_builtin, fast_unary_builtin, lookup_binding,
};

/// A real magnitude with a physical dimension, borrowing its display unit.
#[derive(Clone, Copy)]
struct Scalar<'v> {
    value: f64,
    dim: Dimension,
    display: Option<&'v str>,
}

/// Canonicalise negative zero and reject non-finite results.
#[inline]
pub(super) fn finite(x: f64) -> Option<f64> {
    x.is_finite().then_some(x + 0.0)
}

#[inline]
pub(super) fn real_number(number: Number) -> Option<f64> {
    match number {
        Number::Real(x) => Some(x),
        Number::Complex(_) => None,
    }
}

#[inline]
pub(super) fn real_binary(op: BinOp, a: f64, b: f64) -> Option<f64> {
    match op {
        BinOp::Add => finite(a + b),
        BinOp::Sub => finite(a - b),
        BinOp::Mul => finite(a * b),
        BinOp::Div if b == 0.0 => None,
        BinOp::Div => finite(a / b),
        BinOp::Pow => Number::Real(a)
            .checked_pow(Number::Real(b))
            .ok()
            .and_then(real_number),
    }
}

/// Zero-based position of an exact integer index.
pub(super) fn array_position(index: f64, origin: i64) -> Option<usize> {
    // These bounds keep every conversion exact; real arrays are smaller.
    const LIMIT: f64 = 4_294_967_296.0;
    if index.abs() >= LIMIT || !is_integer(index) {
        return None;
    }
    usize::try_from((index as i64).checked_sub(origin)?).ok()
}

impl Environment {
    /// Evaluate `expr` when the quick paths cover it completely.
    #[inline(never)]
    pub(super) fn quick_value(&self, expr: &Expr, ctx: &EvalContext<'_>) -> Option<Value> {
        match expr {
            Expr::Binary { .. } => self
                .quick_real(expr, ctx)
                .map(|x| Value::Number(Number::Real(x)))
                .or_else(|| self.quick_quantity(expr, ctx)),
            Expr::Compare { .. } | Expr::Logical { .. } | Expr::Not(_) => {
                self.quick_bool(expr, ctx).map(Value::Bool)
            }
            Expr::Index { .. } | Expr::Neg(_) | Expr::Call { .. } => self
                .quick_real(expr, ctx)
                .map(|x| Value::Number(Number::Real(x))),
            _ => None,
        }
    }

    #[inline(never)]
    fn quick_quantity(&self, expr: &Expr, ctx: &EvalContext<'_>) -> Option<Value> {
        let result = self.quick_scalar(expr, ctx)?;
        Some(Value::linear_quantity(
            Number::Real(result.value),
            result.dim,
            result.display.map(str::to_owned),
        ))
    }

    /// Resolve a name to a bound value, leaving worksheet settings, constants
    /// and units to the full evaluator.
    #[inline]
    fn quick_lookup<'v>(&'v self, name: &str, ctx: &EvalContext<'v>) -> Option<&'v Value> {
        match lookup_binding(name, ctx) {
            Some(Binding::Value(value)) => return Some(value),
            Some(Binding::Function(_)) => return None,
            None => {}
        }
        if ctx.frame.is_some() || matches!(name, "ORIGIN" | "TOL" | "CTOL") {
            return None;
        }
        self.vars.get(name)
    }

    /// Element `target[index]` of a bound vector or `target[row, col]` of a
    /// bound matrix.
    fn quick_element<'v>(
        &'v self,
        target: &Expr,
        indices: &[Expr],
        ctx: &EvalContext<'v>,
    ) -> Option<&'v Value> {
        let Expr::Ident(name) = target else {
            return None;
        };
        match (self.quick_lookup(name, ctx)?, indices) {
            (Value::Vector(items), [index]) => items.get(self.quick_position(index, ctx)?),
            (Value::Matrix(matrix), [row, col]) => {
                let row = self.quick_position(row, ctx)?;
                let col = self.quick_position(col, ctx)?;
                let consistent = matrix.data.len() == matrix.rows.saturating_mul(matrix.cols);
                if !consistent || row >= matrix.rows || col >= matrix.cols {
                    return None;
                }
                matrix.data.get(row * matrix.cols + col)
            }
            _ => None,
        }
    }

    /// Zero-based position of an exact integer index.
    pub(super) fn quick_position(&self, index: &Expr, ctx: &EvalContext<'_>) -> Option<usize> {
        array_position(self.quick_real(index, ctx)?, self.origin)
    }

    /// Evaluate an expression whose every intermediate value is a finite real.
    pub(super) fn quick_real(&self, expr: &Expr, ctx: &EvalContext<'_>) -> Option<f64> {
        match expr {
            Expr::Number(x) => finite(*x),
            Expr::Ident(name) => match self.quick_lookup(name, ctx) {
                Some(Value::Number(number)) => real_number(*number),
                _ => None,
            },
            Expr::Binary { op, lhs, rhs } => {
                let a = self.quick_real(lhs, ctx)?;
                let b = self.quick_real(rhs, ctx)?;
                real_binary(*op, a, b)
            }
            Expr::Neg(inner) => self.quick_real(inner, ctx).map(|x| 0.0 - x),
            Expr::Index { target, indices } => match self.quick_element(target, indices, ctx)? {
                Value::Number(number) => real_number(*number),
                _ => None,
            },
            Expr::Call { name, args } => self.quick_call(name, args, ctx),
            _ => None,
        }
    }

    /// Real kernels of common builtins that no binding shadows.
    #[inline(never)]
    fn quick_call(&self, name: &str, args: &[Expr], ctx: &EvalContext<'_>) -> Option<f64> {
        let shadowed = lookup_binding(name, ctx).is_some()
            || (ctx.frame.is_none() && self.vars.contains_key(name));
        if shadowed {
            return None;
        }
        match args {
            [arg] => {
                if let Some(function) = fast_unary_builtin(name) {
                    let x = self.quick_real(arg, ctx)?;
                    return function(Number::Real(x)).ok().and_then(real_number);
                }
                let function = fast_real_builtin(name)?;
                let x = self.quick_real(arg, ctx)?;
                function(x).ok().and_then(finite)
            }
            [a, b] if name == "mod" => {
                let a = self.quick_real(a, ctx)?;
                let b = self.quick_real(b, ctx)?;
                checked_rem(a, b).ok().and_then(finite)
            }
            _ => None,
        }
    }

    /// Evaluate a condition over real operands.
    pub(super) fn quick_bool(&self, expr: &Expr, ctx: &EvalContext<'_>) -> Option<bool> {
        match expr {
            Expr::Bool(flag) => Some(*flag),
            Expr::Compare { op, lhs, rhs } => {
                let a = self.quick_real(lhs, ctx)?;
                let b = self.quick_real(rhs, ctx)?;
                Some(compare_reals(*op, a, b))
            }
            Expr::Logical { op, lhs, rhs } => match (op, self.quick_bool(lhs, ctx)?) {
                (LogicalOp::And, false) => Some(false),
                (LogicalOp::Or, true) => Some(true),
                _ => self.quick_bool(rhs, ctx),
            },
            Expr::Not(inner) => self.quick_bool(inner, ctx).map(|flag| !flag),
            _ => None,
        }
    }

    /// Evaluate an expression over real numbers and linear real quantities.
    fn quick_scalar<'v>(&'v self, expr: &Expr, ctx: &EvalContext<'v>) -> Option<Scalar<'v>> {
        let value = match expr {
            Expr::Number(x) => {
                return Some(Scalar {
                    value: finite(*x)?,
                    dim: Dimension::DIMENSIONLESS,
                    display: None,
                });
            }
            Expr::Binary { op, lhs, rhs } => {
                let a = self.quick_scalar(lhs, ctx)?;
                let b = self.quick_scalar(rhs, ctx)?;
                return combine_scalars(*op, a, b);
            }
            Expr::Ident(name) => self.quick_lookup(name, ctx)?,
            Expr::Index { target, indices } => self.quick_element(target, indices, ctx)?,
            _ => return None,
        };
        match value {
            Value::Number(number) => Some(Scalar {
                value: real_number(*number)?,
                dim: Dimension::DIMENSIONLESS,
                display: None,
            }),
            Value::Quantity(quantity) if !quantity.is_point() => Some(Scalar {
                value: real_number(quantity.value)?,
                dim: quantity.dim,
                display: quantity.display.as_deref(),
            }),
            _ => None,
        }
    }
}

/// The dimension and display-unit rules of [`Value`] arithmetic for linear
/// real operands.
#[inline]
fn combine_scalars<'v>(op: BinOp, a: Scalar<'v>, b: Scalar<'v>) -> Option<Scalar<'v>> {
    let (dim, display) = match op {
        BinOp::Add | BinOp::Sub => {
            if a.dim != b.dim {
                return None;
            }
            (a.dim, a.display.or(b.display))
        }
        BinOp::Mul => {
            // Only scaling by a plain number keeps the operand's unit.
            let display = match (a.dim.is_dimensionless(), b.dim.is_dimensionless()) {
                (true, _) => b.display,
                (_, true) => a.display,
                _ => None,
            };
            (a.dim.checked_mul(b.dim)?, display)
        }
        BinOp::Div => {
            let display = b.dim.is_dimensionless().then_some(a.display).flatten();
            (a.dim.checked_div(b.dim)?, display)
        }
        BinOp::Pow => {
            if !b.dim.is_dimensionless() {
                return None;
            }
            if a.dim.is_dimensionless() {
                (a.dim, None)
            } else {
                if !is_integer(b.value) || !(-128.0..=127.0).contains(&b.value) {
                    return None;
                }
                (a.dim.checked_powi(b.value as i8)?, None)
            }
        }
    };
    Some(Scalar {
        value: real_binary(op, a.value, b.value)?,
        dim,
        display,
    })
}
