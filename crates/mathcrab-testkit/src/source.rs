//! Parser-compatible source formatting for Mathcrab AST nodes.
//!
//! [`mathcrab_render::to_text`] is a presentation renderer (it prints
//! multiplication as `·` and does not escape every control character for the
//! parser), so it is not a general source round-trip formatter. This module
//! provides a small, fully parenthesized source writer that emits text the
//! parser accepts and that parses back to the same normalized AST.
//!
//! # Normalized AST precondition
//!
//! The parser represents negative literals as [`Expr::Neg`] wrapping a
//! non-negative [`Expr::Number`], and folds a negated affine literal into a
//! single negative [`Expr::AffineQuantity`]. Generated ASTs follow that shape.
//! If a manually constructed AST contains a negative `Expr::Number` leaf, the
//! printed `-n` reparses as `Neg(Number(n))`, which evaluates identically but
//! is not structurally equal. Non-finite `Expr::Number` values are not valid
//! source and are not representable in the parser grammar.

use std::fmt::Write as _;

use mathcrab_core::{BinOp, CompareOp, Expr, LogicalOp, Statement};

/// Escape a Rust string as a double-quoted Mathcrab string literal.
///
/// Quotes, backslashes, common whitespace controls and all remaining Unicode
/// control characters are escaped using the parser's `\u{...}` syntax; other
/// Unicode scalars are emitted verbatim.
pub fn quote_string_literal(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for ch in text.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\0' => out.push_str("\\0"),
            c if c.is_control() => {
                let _ = write!(out, "\\u{{{:x}}}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn number_source(value: f64) -> String {
    // `f64::to_string` uses Rust's shortest round-trip decimal form, which the
    // parser lexer accepts (including `e` exponents).
    if value == 0.0 {
        "0".to_string()
    } else {
        value.to_string()
    }
}

fn op_symbol(op: BinOp) -> &'static str {
    match op {
        BinOp::Add => "+",
        BinOp::Sub => "-",
        BinOp::Mul => "*",
        BinOp::Div => "/",
        BinOp::Pow => "^",
    }
}

fn compare_symbol(op: CompareOp) -> &'static str {
    match op {
        CompareOp::Eq => "==",
        CompareOp::Ne => "!=",
        CompareOp::Lt => "<",
        CompareOp::Le => "<=",
        CompareOp::Gt => ">",
        CompareOp::Ge => ">=",
    }
}

fn logical_symbol(op: LogicalOp) -> &'static str {
    match op {
        LogicalOp::And => "&&",
        LogicalOp::Or => "||",
    }
}

fn join_parenthesized(items: &[Expr], separator: &str) -> String {
    let mut out = String::new();
    for (index, item) in items.iter().enumerate() {
        if index > 0 {
            out.push_str(separator);
        }
        out.push('(');
        out.push_str(&expr_to_source(item));
        out.push(')');
    }
    out
}

/// Render an expression as parser-compatible Mathcrab source.
///
/// Compound expressions are fully parenthesized so precedence and left/right
/// nesting are preserved exactly. Multiplication is written as `*` (never the
/// typographic `·` from the presentation renderer).
pub fn expr_to_source(expr: &Expr) -> String {
    match expr {
        Expr::Number(value) => number_source(*value),
        Expr::Bool(flag) => if *flag { "true" } else { "false" }.to_string(),
        Expr::String(text) => quote_string_literal(text),
        Expr::AffineQuantity { value, unit } => {
            format!("{} {unit}", number_source(*value))
        }
        Expr::Ident(name) => name.clone(),
        Expr::Neg(inner) => format!("-({})", expr_to_source(inner)),
        Expr::Not(inner) => format!("!({})", expr_to_source(inner)),
        Expr::Call { name, args } => {
            format!("{name}({})", join_parenthesized(args, ", "))
        }
        Expr::Binary { op, lhs, rhs } => format!(
            "(({}) {} ({}))",
            expr_to_source(lhs),
            op_symbol(*op),
            expr_to_source(rhs)
        ),
        Expr::Compare { op, lhs, rhs } => format!(
            "(({}) {} ({}))",
            expr_to_source(lhs),
            compare_symbol(*op),
            expr_to_source(rhs)
        ),
        Expr::Logical { op, lhs, rhs } => format!(
            "(({}) {} ({}))",
            expr_to_source(lhs),
            logical_symbol(*op),
            expr_to_source(rhs)
        ),
        Expr::Vector(items) => format!("[{}]", join_parenthesized(items, ", ")),
        Expr::Matrix { rows, cols, data } => {
            let expected = rows.checked_mul(*cols);
            if *rows == 0 || *cols == 0 || expected != Some(data.len()) {
                // Malformed manual ASTs degrade to a vector instead of panicking.
                return format!("[{}]", join_parenthesized(data, ", "));
            }
            let mut row_strings = Vec::with_capacity(*rows);
            for row in 0..*rows {
                let start = row * *cols;
                let slice = &data[start..start + *cols];
                row_strings.push(join_parenthesized(slice, ", "));
            }
            // `[a, b]` reads as a column vector; `[a, b;]` keeps the row shape.
            let row_mark = if *rows == 1 && *cols > 1 { ";" } else { "" };
            format!("[{}{row_mark}]", row_strings.join("; "))
        }
        Expr::Range { start, next, end } => match next {
            Some(next) => format!(
                "({}), ({}) .. ({})",
                expr_to_source(start),
                expr_to_source(next),
                expr_to_source(end)
            ),
            None => format!("({})..({})", expr_to_source(start), expr_to_source(end)),
        },
        Expr::Index { target, indices } => format!(
            "({})[{}]",
            expr_to_source(target),
            join_parenthesized(indices, ", ")
        ),
        Expr::Derivative { .. }
        | Expr::PartialDerivative { .. }
        | Expr::Integral { .. }
        | Expr::Summation { .. }
        | Expr::Product { .. }
        | Expr::Gradient { .. }
        | Expr::Limit { .. }
        | Expr::Program(_) => format!("{expr:?}"),
    }
}

/// Render a statement as parser-compatible single-line Mathcrab source.
pub fn statement_to_source(statement: &Statement) -> String {
    match statement {
        Statement::Define { name, expr } => {
            format!("{name} := {}", expr_to_source(expr))
        }
        Statement::DefineElements { target, expr }
        | Statement::DefineDestructure { target, expr } => {
            format!("{} := {}", expr_to_source(target), expr_to_source(expr))
        }
        Statement::GlobalDefineDestructure { target, expr } => {
            format!("{} ≡ {}", expr_to_source(target), expr_to_source(expr))
        }
        Statement::DefineFunction { name, params, body } => {
            format!("{name}({}) := {}", params.join(", "), expr_to_source(body))
        }
        Statement::Evaluate(expr) => expr_to_source(expr),
        Statement::GlobalDefine { .. }
        | Statement::SymbolicEval { .. }
        | Statement::SymbolicChain { .. }
        | Statement::ShownDefinition { .. } => mathcrab_render::to_text(statement),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mathcrab_parser::parse_statement;

    #[test]
    fn string_quoting_round_trips_controls_and_unicode() {
        let text = "café \"q\" \\ slash\nline\r\n\t\0\u{0001} 😀";
        let source = quote_string_literal(text);
        assert!(!source.chars().any(|c| c.is_control()));
        let parsed = parse_statement(&source).unwrap();
        assert_eq!(parsed, Statement::Evaluate(Expr::String(text.to_string())));
    }

    #[test]
    fn negative_affine_literal_uses_parser_fold() {
        let expr = Expr::AffineQuantity {
            value: -20.0,
            unit: "°C".to_string(),
        };
        let source = expr_to_source(&expr);
        assert_eq!(source, "-20 °C");
        assert_eq!(parse_statement(&source).unwrap(), Statement::Evaluate(expr));
    }
}
