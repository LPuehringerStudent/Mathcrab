//! Fourier transforms with a normalization and an oscillatory factor.

use super::generalized;
use crate::assume::{AssumptionSet, Sign};
use crate::error::{CancelFlag, SymbolicBudget, SymbolicError};
use crate::expr::{BuiltinFunction, Symbol, SymbolicExpr, SymbolicFunction};
use crate::util;

/// Factors `a` and `b` of `a*∫ f(t)*exp(i*b*w*t) dt`.
///
/// A missing factor has the value of Mathcad: 1 and 1 for the transform,
/// `1/(2*π)` and -1 for the inverse.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FourierFactors {
    /// Normalization factor `a`.
    pub normalization: Option<SymbolicExpr>,
    /// Oscillatory factor `b`.
    pub oscillation: Option<SymbolicExpr>,
}

/// Prepare the input for [`with_factors`]: where the sign of the oscillation
/// differs from the table, mirroring `source` makes them agree. `None` when it
/// does not differ.
pub(crate) fn mirrored(
    expr: &SymbolicExpr,
    inverse: bool,
    source: &Symbol,
    factors: &FourierFactors,
    (signs, budget): (&AssumptionSet, &SymbolicBudget),
    cancel: &dyn CancelFlag,
) -> Result<Option<(SymbolicExpr, FourierFactors)>, SymbolicError> {
    let oscillation = match &factors.oscillation {
        None if inverse => util::one(),
        None => util::integer(-1, budget)?,
        Some(factor) if signs.is_negative(factor) == inverse => {
            util::neg(factor.clone(), budget, cancel)?
        }
        Some(_) => return Ok(None),
    };
    let mirror = util::neg(SymbolicExpr::Symbol(source.clone()), budget, cancel)?;
    let expr = util::substitute_var(expr, source, &mirror, budget, cancel)?;
    let expr = unit_slope_deltas(&expr, source, signs, budget, cancel)?;
    let expr =
        crate::rewrite::simplify_expression(&expr, signs, budget, false, false, cancel)?.expr;
    Ok(Some((
        expr,
        FourierFactors {
            oscillation: Some(oscillation),
            normalization: factors.normalization.clone(),
        },
    )))
}

/// Convert between the kernel `exp(∓i*w*t)` of the transform tables and the
/// one with `factors`. `variable` is the variable of `table`.
pub(crate) fn with_factors(
    table: &SymbolicExpr,
    inverse: bool,
    variable: &Symbol,
    factors: &FourierFactors,
    (signs, budget): (&AssumptionSet, &SymbolicBudget),
    cancel: &dyn CancelFlag,
) -> Result<SymbolicExpr, SymbolicError> {
    let operation = if inverse { "invfourier" } else { "fourier" };
    let given = [&factors.normalization, &factors.oscillation];
    for factor in given.into_iter().flatten() {
        if factor.is_zero() || factor.contains_symbol(variable) {
            return Err(SymbolicError::Unsupported {
                operation,
                reason: "nfact and ofact must be constants other than zero".into(),
            });
        }
    }
    let minus_one = util::integer(-1, budget)?;
    let table_oscillation = if inverse {
        factors.oscillation.clone().unwrap_or(minus_one)
    } else {
        match &factors.oscillation {
            Some(factor) => util::neg(factor.clone(), budget, cancel)?,
            None => minus_one,
        }
    };
    let scaled = if table_oscillation.is_one() {
        table.clone()
    } else {
        let argument = util::mul(
            vec![table_oscillation, SymbolicExpr::Symbol(variable.clone())],
            budget,
            cancel,
        )?;
        let scaled = util::substitute_var(table, variable, &argument, budget, cancel)?;
        unit_slope_deltas(&scaled, variable, signs, budget, cancel)?
    };
    let normalized = match (&factors.normalization, inverse) {
        (None, _) => scaled,
        (Some(factor), false) => util::mul(vec![factor.clone(), scaled], budget, cancel)?,
        (Some(factor), true) => util::formula(
            "2*pi*$a*$f",
            &[("a", factor), ("f", &scaled)],
            budget,
            cancel,
        )?,
    };
    let rules = generalized::Rules {
        operation,
        signs,
        budget,
        cancel,
        depth: 0,
    };
    rules.polish(normalized, variable)
}

/// `Δ(n, a*w + b)` as `Δ(n, w + b/a)/(|a|*a^n)`.
fn unit_slope_deltas(
    expr: &SymbolicExpr,
    variable: &Symbol,
    signs: &AssumptionSet,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
) -> Result<SymbolicExpr, SymbolicError> {
    let children = |children: &[SymbolicExpr]| {
        children
            .iter()
            .map(|child| unit_slope_deltas(child, variable, signs, budget, cancel))
            .collect::<Result<Vec<_>, _>>()
    };
    match expr {
        SymbolicExpr::Add(terms) => util::add(children(terms)?, budget, cancel),
        SymbolicExpr::Mul(factors) => util::mul(children(factors)?, budget, cancel),
        SymbolicExpr::Call {
            function: SymbolicFunction::Builtin(BuiltinFunction::Dirac),
            args,
        } => {
            let (order, argument) = match args.as_slice() {
                [argument] => (util::zero(), argument),
                [order, argument] => (order.clone(), argument),
                _ => return Ok(expr.clone()),
            };
            let Some((slope, offset)) = util::split_linear(argument, variable, budget, cancel)?
            else {
                return Ok(expr.clone());
            };
            if slope.is_zero() || slope.is_one() {
                return Ok(expr.clone());
            }
            let size = match signs.sign_of(&slope) {
                Sign::Positive => slope.clone(),
                Sign::Negative => util::neg(slope.clone(), budget, cancel)?,
                _ => {
                    let size = crate::rewrite::split_negative_argument(&slope, budget)?;
                    let size = size.unwrap_or_else(|| slope.clone());
                    util::builtin(BuiltinFunction::Abs, vec![size], budget, cancel)?
                }
            };
            let source = if args.len() == 1 {
                "Δ($w + $b/$a)/$s"
            } else {
                "Δ($n, $w + $b/$a)/($s*$a^$n)"
            };
            util::formula(
                source,
                &[
                    ("n", &order),
                    ("w", &SymbolicExpr::Symbol(variable.clone())),
                    ("a", &slope),
                    ("b", &offset),
                    ("s", &size),
                ],
                budget,
                cancel,
            )
        }
        _ => Ok(expr.clone()),
    }
}
