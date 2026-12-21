//! Deterministic canonical text rendering for expressions and commands.

use crate::command::{CombineKind, LimitDirection, SymbolicCommand};
use crate::exact::{ApproxF64, ExactRational};
use crate::expr::{Constant, SymbolicExpr, SymbolicFunction};
use crate::units_bridge::format_dimension_unit;

/// Render an expression in the canonical text grammar.
///
/// The output is deterministic, locale-independent and round-trips through
/// [`crate::parse::parse_symbolic`]. The printer never accesses hash-order
/// containers and never emits platform line endings.
pub fn render_canonical(expr: &SymbolicExpr) -> String {
    render_expr(expr, 0)
}

fn precedence(expr: &SymbolicExpr) -> u8 {
    match expr {
        SymbolicExpr::Add(_) => 1,
        SymbolicExpr::Mul(_) => 2,
        SymbolicExpr::Pow { .. } => 3,
        _ => 5,
    }
}

fn render_expr(expr: &SymbolicExpr, parent_precedence: u8) -> String {
    let own = precedence(expr);
    let text = match expr {
        SymbolicExpr::Exact(value) => value.to_string(),
        SymbolicExpr::Approx(value) => format!("approx({:?})", value.value()),
        SymbolicExpr::Symbol(symbol) => symbol.as_str().to_string(),
        SymbolicExpr::Constant(constant) => constant.name().to_string(),
        SymbolicExpr::Add(terms) => render_add(terms),
        SymbolicExpr::Mul(factors) => render_mul(factors),
        SymbolicExpr::Pow { base, exponent } => render_pow(base, exponent),
        SymbolicExpr::Call { function, args } => render_call(function, args),
        SymbolicExpr::Quantity {
            magnitude,
            dimension,
        } => render_quantity(magnitude, *dimension),
    };
    if own < parent_precedence {
        format!("({text})")
    } else {
        text
    }
}

fn render_add(terms: &[SymbolicExpr]) -> String {
    if terms.is_empty() {
        return "0".to_string();
    }
    let mut output = String::new();
    for (index, term) in terms.iter().enumerate() {
        let negative = negative_abs(term);
        if index == 0 {
            match negative {
                Some(abs) => {
                    output.push('-');
                    output.push_str(&render_expr(&abs, 2));
                }
                None => output.push_str(&render_expr(term, 2)),
            }
        } else if let Some(abs) = negative {
            output.push_str(" - ");
            output.push_str(&render_expr(&abs, 2));
        } else {
            output.push_str(" + ");
            output.push_str(&render_expr(term, 2));
        }
    }
    output
}

/// If `term` has a visible leading minus sign, return its absolute form.
fn negative_abs(term: &SymbolicExpr) -> Option<SymbolicExpr> {
    match term {
        SymbolicExpr::Exact(value) if value.is_negative() => {
            let absolute =
                ExactRational::new(-value.numerator_i128(), value.denominator_i128()).ok()?;
            Some(SymbolicExpr::Exact(absolute))
        }
        SymbolicExpr::Approx(value) if value.is_negative() => {
            Some(SymbolicExpr::Approx(ApproxF64::new(-value.value()).ok()?))
        }
        SymbolicExpr::Mul(factors) => {
            let first = factors.first()?;
            let mut updated = factors.clone();
            match first {
                SymbolicExpr::Exact(value) if value.is_negative() => {
                    let absolute =
                        ExactRational::new(-value.numerator_i128(), value.denominator_i128())
                            .ok()?;
                    if absolute == ExactRational::one() {
                        updated.remove(0);
                    } else {
                        updated[0] = SymbolicExpr::Exact(absolute);
                    }
                }
                SymbolicExpr::Approx(value) if value.is_negative() => {
                    updated[0] = SymbolicExpr::Approx(ApproxF64::new(-value.value()).ok()?);
                }
                _ => return None,
            }
            match updated.len() {
                0 => Some(SymbolicExpr::Exact(ExactRational::one())),
                1 => updated.into_iter().next(),
                _ => Some(SymbolicExpr::Mul(updated)),
            }
        }
        SymbolicExpr::Quantity {
            magnitude,
            dimension,
        } => {
            let abs = negative_abs(magnitude)?;
            Some(SymbolicExpr::Quantity {
                magnitude: Box::new(abs),
                dimension: *dimension,
            })
        }
        _ => None,
    }
}

fn render_mul(factors: &[SymbolicExpr]) -> String {
    if factors.is_empty() {
        return "1".to_string();
    }
    if factors.len() > 1
        && matches!(factors.first(), Some(SymbolicExpr::Exact(value)) if *value == ExactRational::new(-1, 1).unwrap_or(ExactRational::zero()))
    {
        let mut parts = Vec::with_capacity(factors.len() - 1);
        for factor in &factors[1..] {
            parts.push(render_expr(factor, 3));
        }
        return format!("-{}", parts.join("*"));
    }
    let mut parts = Vec::with_capacity(factors.len());
    for factor in factors {
        let text = render_expr(factor, 3);
        parts.push(text);
    }
    parts.join("*")
}

fn render_pow(base: &SymbolicExpr, exponent: &SymbolicExpr) -> String {
    let base_needs_parens = match base {
        SymbolicExpr::Add(_) | SymbolicExpr::Mul(_) | SymbolicExpr::Pow { .. } => true,
        SymbolicExpr::Exact(value) => value.is_negative() || !value.is_integer(),
        SymbolicExpr::Approx(value) => value.is_negative(),
        SymbolicExpr::Quantity { .. } => true,
        _ => false,
    };
    let base_text = if base_needs_parens {
        format!("({})", render_expr(base, 0))
    } else {
        render_expr(base, 0)
    };
    let exponent_needs_parens = match exponent {
        SymbolicExpr::Add(_) | SymbolicExpr::Mul(_) | SymbolicExpr::Quantity { .. } => true,
        SymbolicExpr::Exact(value) => value.is_negative() || !value.is_integer(),
        SymbolicExpr::Approx(value) => value.is_negative(),
        _ => false,
    };
    let exponent_text = if exponent_needs_parens {
        format!("({})", render_expr(exponent, 0))
    } else {
        render_expr(exponent, 0)
    };
    format!("{base_text}^{exponent_text}")
}

fn render_call(function: &SymbolicFunction, args: &[SymbolicExpr]) -> String {
    let mut output = format!("{}(", function.name());
    for (index, arg) in args.iter().enumerate() {
        if index > 0 {
            output.push_str(", ");
        }
        output.push_str(&render_expr(arg, 0));
    }
    output.push(')');
    output
}

fn render_quantity(magnitude: &SymbolicExpr, dimension: mathcrab_units::Dimension) -> String {
    let unit = format_dimension_unit(dimension);
    if matches!(magnitude, SymbolicExpr::Exact(value) if *value == ExactRational::one()) {
        return format!("unit(\"{unit}\")");
    }
    let magnitude_text = match magnitude {
        SymbolicExpr::Add(_) => format!("({})", render_expr(magnitude, 0)),
        _ => render_expr(magnitude, 2),
    };
    format!("{magnitude_text}*unit(\"{unit}\")")
}

/// Render a canonical expression for debugging/display; identical to
/// [`render_canonical`].
pub fn render_expr_string(expr: &SymbolicExpr) -> String {
    render_canonical(expr)
}

/// Render a parsed command in canonical functional syntax.
pub fn render_command(command: &SymbolicCommand) -> String {
    match command {
        SymbolicCommand::Simplify(expr) => format!("simplify({})", render_canonical(expr)),
        SymbolicCommand::SimplifyMax(expr) => format!("simplify({}, max)", render_canonical(expr)),
        SymbolicCommand::Expand(expr) => format!("expand({})", render_canonical(expr)),
        SymbolicCommand::Factor(expr) => format!("factor({})", render_canonical(expr)),
        SymbolicCommand::Collect { expr, variable } => match variable {
            Some(variable) => format!("collect({}, {variable})", render_canonical(expr)),
            None => format!("collect({})", render_canonical(expr)),
        },
        SymbolicCommand::Coeffs { expr, variable } => match variable {
            Some(variable) => format!("coeffs({}, {variable})", render_canonical(expr)),
            None => format!("coeffs({})", render_canonical(expr)),
        },
        SymbolicCommand::Substitute { expr, replacements } => {
            let mut output = format!("substitute({}", render_canonical(expr));
            for (lhs, rhs) in replacements {
                output.push_str(&format!(
                    ", {} = {}",
                    render_canonical(lhs),
                    render_canonical(rhs)
                ));
            }
            output.push(')');
            output
        }
        SymbolicCommand::Parfrac { expr, variable } => {
            format!("parfrac({}, {variable})", render_canonical(expr))
        }
        SymbolicCommand::Combine { expr, kind } => match kind.modifier_name() {
            Some(modifier) => format!("combine({}, {modifier})", render_canonical(expr)),
            None => format!("combine({})", render_canonical(expr)),
        },
        SymbolicCommand::Float { expr, digits } => match digits {
            Some(digits) => format!("float({}, {digits})", render_canonical(expr)),
            None => format!("float({})", render_canonical(expr)),
        },
        SymbolicCommand::Explicit { expr, variables } => {
            let mut output = format!("explicit({}", render_canonical(expr));
            for variable in variables {
                output.push_str(&format!(", {variable}"));
            }
            output.push(')');
            output
        }
        SymbolicCommand::Assume { predicates } => {
            let parts: Vec<String> = predicates.iter().map(ToString::to_string).collect();
            format!("assume({})", parts.join(", "))
        }
        SymbolicCommand::Solve { equation, variable } => format!(
            "solve({} == {}, {})",
            render_canonical(&equation.lhs),
            render_canonical(&equation.rhs),
            variable
        ),
        SymbolicCommand::Differentiate {
            expr,
            variable,
            order,
        } => {
            if *order == 1 {
                format!("diff({}, {})", render_canonical(expr), variable)
            } else {
                format!("diff({}, {}, {})", render_canonical(expr), variable, order)
            }
        }
        SymbolicCommand::Integrate {
            expr,
            variable,
            lower,
            upper,
        } => match (lower, upper) {
            (Some(lower), Some(upper)) => format!(
                "integrate({}, {}, {}, {})",
                render_canonical(expr),
                variable,
                render_canonical(lower),
                render_canonical(upper)
            ),
            _ => format!("integrate({}, {})", render_canonical(expr), variable),
        },
        SymbolicCommand::Series {
            expr,
            variable,
            point,
            order,
        } => format!(
            "series({}, {}, {}, {order})",
            render_canonical(expr),
            variable,
            render_canonical(point)
        ),
        SymbolicCommand::Limit {
            expr,
            variable,
            point,
            direction,
        } => {
            if *direction == LimitDirection::Both {
                format!(
                    "limit({}, {}, {})",
                    render_canonical(expr),
                    variable,
                    render_canonical(point)
                )
            } else {
                format!(
                    "limit({}, {}, {}, {})",
                    render_canonical(expr),
                    variable,
                    render_canonical(point),
                    direction.name()
                )
            }
        }
        SymbolicCommand::SolveWithModifier {
            equation,
            variable,
            modifier,
        } => {
            if let Some(name) = modifier.name() {
                format!(
                    "solve({} == {}, {}, {name})",
                    render_canonical(&equation.lhs),
                    render_canonical(&equation.rhs),
                    variable
                )
            } else {
                format!(
                    "solve({} == {}, {})",
                    render_canonical(&equation.lhs),
                    render_canonical(&equation.rhs),
                    variable
                )
            }
        }
        SymbolicCommand::SolveSystem {
            equations,
            variables,
            modifier,
        } => {
            let eqs: Vec<String> = equations
                .iter()
                .map(|equation| {
                    format!(
                        "{} == {}",
                        render_canonical(&equation.lhs),
                        render_canonical(&equation.rhs)
                    )
                })
                .collect();
            let vars: Vec<String> = variables.iter().map(ToString::to_string).collect();
            match modifier.name() {
                Some(name) => format!("solve([{}], [{}], {name})", eqs.join(", "), vars.join(", ")),
                None => format!("solve([{}], [{}])", eqs.join(", "), vars.join(", ")),
            }
        }
        SymbolicCommand::Rewrite { expr, target } => {
            format!("rewrite({}, {})", render_canonical(expr), target.name())
        }
        SymbolicCommand::ContinuedFraction {
            expr,
            variable,
            terms,
        } => {
            let mut output = format!("confrac({}", render_canonical(expr));
            if let Some(variable) = variable {
                output.push_str(&format!(", {variable}"));
                if let Some(terms) = terms {
                    output.push_str(&format!(", {terms}"));
                }
            } else if let Some(terms) = terms {
                output.push_str(&format!(", {terms}"));
            }
            output.push(')');
            output
        }
        SymbolicCommand::Transform {
            kind,
            expr,
            source,
            target,
        } => format!(
            "{}({}, {}, {})",
            kind.name(),
            render_canonical(expr),
            source,
            target
        ),
    }
}

/// Default combine kind name helper.
pub fn combine_modifier_name(kind: CombineKind) -> Option<&'static str> {
    kind.modifier_name()
}

/// Constant name helper for callers that need literal names.
pub fn constant_name(constant: Constant) -> &'static str {
    constant.name()
}
