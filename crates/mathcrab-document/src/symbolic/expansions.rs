//! The keywords `series`, `confrac` and `factor` with its arguments.

use mathcrab_core::{CompareOp, Expr};
use mathcrab_symbolic::{NoCancel, Symbol, SymbolicContext, SymbolicExpr};

use super::steps::Step;
use super::{Item, Lowering, Shape, SymbolicSeeds, SymbolicValue, only_symbol, text, variable};

/// Terms of a series that names no number of them.
const DEFAULT_TERMS: u32 = 6;
/// Digits or order of a continued fraction that names none.
const DEFAULT_PRECISION: u32 = 10;
const MAX_TERMS: u32 = 64;

fn lower(context: &SymbolicContext, expr: &Expr) -> Result<SymbolicExpr, String> {
    Lowering::new(context, &SymbolicSeeds::default()).expression(expr)
}

fn count(keyword: &str, value: f64) -> Result<u32, String> {
    if value.fract() == 0.0 && (1.0..=f64::from(MAX_TERMS)).contains(&value) {
        Ok(value as u32)
    } else {
        Err(format!(
            "{keyword} expects a whole number from 1 to {MAX_TERMS}"
        ))
    }
}

/// `series, x, y = 1, 4`: variables with their points and, at the end, the
/// number of terms. It counts from the first power that occurs; several
/// variables share a total degree below it.
pub(super) fn series(
    context: &SymbolicContext,
    expr: &SymbolicExpr,
    arguments: &[&Expr],
) -> Result<SymbolicExpr, String> {
    let (terms, places) = match arguments {
        [places @ .., Expr::Number(terms)] => (count("series", *terms)?, places),
        places => (DEFAULT_TERMS, places),
    };
    let zero = || SymbolicExpr::integer(0).map_err(text);
    let mut at = Vec::with_capacity(places.len().max(1));
    for (index, place) in places.iter().enumerate() {
        // `series, x, 0, 4` gives the point behind the variable.
        if let (Expr::Number(_), true) = (place, index > 0) {
            if let Some((_, point)) = at.last_mut() {
                *point = lower(context, place)?;
            }
            continue;
        }
        at.push(match place {
            Expr::Compare {
                op: CompareOp::Eq,
                lhs,
                rhs,
            } => (variable("series", lhs)?, lower(context, rhs)?),
            name => (variable("series", name)?, zero()?),
        });
    }
    if at.is_empty() {
        at.push((only_symbol("series", expr)?, zero()?));
    }
    match at.as_slice() {
        [(variable, point)] => context.series_terms(expr, variable, point, terms, &NoCancel),
        several => context.series_in_several(expr, several, terms - 1, &NoCancel),
    }
    .map_err(text)
}

/// `factor, sqrt(2)` over named roots; `factor, real` and `factor, complex` by
/// roots in decimals.
pub(super) fn factor(
    context: &SymbolicContext,
    expr: &SymbolicExpr,
    step: &Step<'_>,
) -> Result<SymbolicExpr, String> {
    if step.arguments.is_empty() {
        return context
            .factor_in_decimals(expr, step.has("complex"), &NoCancel)
            .map_err(text);
    }
    let roots = step
        .arguments
        .iter()
        .map(|root| lower(context, root))
        .collect::<Result<Vec<_>, _>>()?;
    context.factor_over(expr, &roots, &NoCancel).map_err(text)
}

/// Form in which a continued fraction is shown.
#[derive(Clone, Copy, PartialEq)]
enum Form {
    /// A vector of the partial quotients of a number, a matrix for a function.
    Short,
    Matrix,
    Fraction,
}

/// `confrac, x, 8, fraction`: the partial quotients of a number to so many
/// digits, or the continued fraction of a function to that order.
pub(super) fn continued_fraction(
    context: &SymbolicContext,
    current: &SymbolicValue,
    step: &Step<'_>,
) -> Result<SymbolicValue, String> {
    let SymbolicValue(Shape::Single(item)) = current else {
        return Err("confrac expects a single expression".into());
    };
    let expr = item.difference()?;
    let (mut form, mut precision, mut name) = (Form::Short, DEFAULT_PRECISION, None);
    for argument in &step.arguments {
        match argument {
            Expr::Ident(word) if word == "fraction" => form = Form::Fraction,
            Expr::Ident(word) if word == "matrix" => form = Form::Matrix,
            Expr::Number(value) => precision = count("confrac", *value)?,
            other => name = Some(variable("confrac", other)?),
        }
    }
    let number = context
        .number_fraction(&expr, precision, &NoCancel)
        .map_err(text)?;
    if let Some((quotients, nested)) = number {
        if form == Form::Fraction {
            return Ok(fraction(nested));
        }
        let last = quotients.len().saturating_sub(1);
        let whole = |value| SymbolicExpr::integer(value).map(Item::from).map_err(text);
        if form == Form::Short {
            let items = quotients.into_iter().map(whole);
            return items
                .collect::<Result<_, _>>()
                .map(|items| SymbolicValue(Shape::List(items)));
        }
        let rows = quotients
            .into_iter()
            .enumerate()
            .map(|(index, quotient)| Ok(vec![whole(quotient)?, whole(i128::from(index < last))?]));
        return rows
            .collect::<Result<_, String>>()
            .map(|rows| SymbolicValue(Shape::Table(rows)));
    }
    let name = match name {
        Some(name) => name,
        None => only_symbol("confrac", &expr)?,
    };
    let (rows, nested) = context
        .function_fraction(&expr, &name, precision, &NoCancel)
        .map_err(text)?;
    if form == Form::Fraction {
        return Ok(fraction(nested));
    }
    let rows = rows
        .into_iter()
        .map(|(part, power)| Ok(vec![part.into(), power_of(&name, power)?.into()]));
    rows.collect::<Result<_, String>>()
        .map(|rows| SymbolicValue(Shape::Table(rows)))
}

/// `x^power`, or zero for the end of the fraction.
fn power_of(variable: &Symbol, power: Option<i32>) -> Result<SymbolicExpr, String> {
    let Some(power) = power else {
        return SymbolicExpr::integer(0).map_err(text);
    };
    let exponent = SymbolicExpr::integer(i128::from(power)).map_err(text)?;
    SymbolicExpr::pow(SymbolicExpr::Symbol(variable.clone()), exponent).map_err(text)
}

fn fraction(nested: SymbolicExpr) -> SymbolicValue {
    SymbolicValue(Shape::Single(nested.into()))
}
