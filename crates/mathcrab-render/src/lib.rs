//! Math typesetting: turns expressions into laid-out boxes (fractions,
//! superscripts, subscripts, radicals, matrices) for a GUI backend to draw.
//!
//! The crate defines a toolkit- and font-independent layout tree in document
//! points. [`layout()`] walks a [`mathcrab_core::Expr`] and returns a
//! [`LayoutBox`]; backends inspect the public node types in [`tree`] or query
//! each box's [`Metrics`]. [`to_text`] remains the linear plain-text fallback
//! used by the CLI.
//!
//! See `docs/typesetting.md` for the complete geometry and precedence
//! conventions.
//!
//! # Example
//!
//! ```
//! use mathcrab_core::{BinOp, Expr};
//! use mathcrab_render::{LayoutBox, LayoutStyle, layout};
//!
//! let expr = Expr::Binary {
//!     op: BinOp::Div,
//!     lhs: std::boxed::Box::new(Expr::Number(1.0)),
//!     rhs: std::boxed::Box::new(Expr::Number(2.0)),
//! };
//! let laid_out: LayoutBox = layout(&expr, &LayoutStyle::default());
//! assert!(matches!(laid_out, LayoutBox::Fraction(_)));
//! assert!(laid_out.width().0 > 0.0);
//! ```

pub mod geometry;
pub mod layout;
pub mod shaper;
pub mod tree;

pub use geometry::{Baseline, Height, Metrics, Width};
pub use layout::{
    LayoutOptions, LayoutStyle, MAX_LAYOUT_DEPTH, compact_symbolic_arrow, is_builtin_function,
    layout, layout_fraction, layout_matrix, layout_placeholder, layout_radical, layout_statement,
    layout_statement_with_options, layout_subscript, layout_superscript, layout_symbolic_eval,
    layout_with_options, layout_with_shaper,
};
pub use shaper::{DeterministicShaper, TextShaper};
pub use tree::{
    Accent, AccentKind, BigOperatorBox, Box, DerivativeBox, Fraction, IntegralBox, Label,
    LayoutBox, LimitBox, Matrix, PLACEHOLDER_GLYPH, Placeholder, ProgramBox, ProgramLine, Radical,
    Row, Subscript, Superscript, SymbolicBox, Text, TextRole, TextStyle,
};

use mathcrab_core::{
    BinOp, CompareOp, ConditionalBranchKind, Expr, IterationBounds, LimitDirection, LogicalOp,
    NumericEval, ProgramStep, Statement, SymbolicKeyword, literal_identifier_text,
};

/// Linear text representation for AST nodes rendered by [`to_text`].
pub trait RenderText {
    /// Render this node as a single-line Mathcrab expression or statement.
    fn render_text(&self) -> String;
}

/// Render an expression or statement as linear text.
///
/// This preserves the original plain-text output shape used by the CLI:
/// binary expressions are always wrapped in parentheses, multiplication is
/// rendered as `·`, and unary negation is the ASCII `-`. It is independent of
/// the structured layout engine and does not consult [`LayoutStyle`].
pub fn to_text<T: RenderText + ?Sized>(node: &T) -> String {
    node.render_text()
}

impl RenderText for Expr {
    fn render_text(&self) -> String {
        render_expr(self)
    }
}

impl RenderText for Statement {
    fn render_text(&self) -> String {
        match self {
            Statement::Define { name, expr } => {
                format!("{} := {}", literal_identifier_text(name), render_expr(expr))
            }
            Statement::GlobalDefine { name, expr } => {
                format!("{} ≡ {}", literal_identifier_text(name), render_expr(expr))
            }
            Statement::DefineElements { target, expr }
            | Statement::DefineDestructure { target, expr } => {
                format!("{} := {}", render_expr(target), render_expr(expr))
            }
            Statement::GlobalDefineDestructure { target, expr } => {
                format!("{} ≡ {}", render_expr(target), render_expr(expr))
            }
            Statement::DefineFunction { name, params, body } => {
                format!(
                    "{}({}) := {}",
                    literal_identifier_text(name),
                    params
                        .iter()
                        .map(|param| literal_identifier_text(param).into_owned())
                        .collect::<Vec<_>>()
                        .join(", "),
                    render_expr(body)
                )
            }
            Statement::SymbolicEval {
                expr,
                keywords,
                hide_lhs,
                hide_keywords,
            } => {
                let mut out = render_expr(expr);
                push_symbolic_tail(&mut out, keywords, *hide_lhs, *hide_keywords);
                out
            }
            Statement::SymbolicChain {
                base,
                symbolic,
                numeric,
            } => {
                let mut out = base.render_text();
                push_symbolic_tail(
                    &mut out,
                    &symbolic.keywords,
                    symbolic.hide_lhs,
                    symbolic.hide_keywords,
                );
                if let Some(numeric) = numeric {
                    push_numeric_tail(&mut out, numeric);
                }
                out
            }
            Statement::ShownDefinition { base, numeric } => {
                let mut out = base.render_text();
                push_numeric_tail(&mut out, numeric);
                out
            }
            Statement::Evaluate(expr) => render_expr(expr),
        }
    }
}

/// Append ` = unit` in linear syntax.
fn push_numeric_tail(out: &mut String, numeric: &NumericEval) {
    out.push_str(" =");
    if let Some(unit) = &numeric.unit {
        out.push(' ');
        out.push_str(&render_expr(unit));
    }
}

/// Append ` -> keywords` with its display flags in linear syntax.
fn push_symbolic_tail(
    out: &mut String,
    keywords: &[SymbolicKeyword],
    hide_lhs: bool,
    hide_keywords: bool,
) {
    out.push_str(" ->");
    for (index, keyword) in keywords.iter().enumerate() {
        out.push_str(if index == 0 { " " } else { " -> " });
        out.push_str(&render_symbolic_keyword(keyword));
    }
    if hide_lhs {
        out.push_str(" hide_lhs");
    }
    if hide_keywords {
        out.push_str(" hide_keywords");
    }
}

pub(crate) fn format_number(value: f64) -> String {
    if value == 0.0 {
        "0".to_string()
    } else if value.fract() == 0.0 && value.abs() < 1.0e15 {
        // Integers print the same way but much faster.
        (value as i64).to_string()
    } else {
        value.to_string()
    }
}

#[inline(never)]
fn render_expr(expr: &Expr) -> String {
    match expr {
        Expr::Number(n) => format_number(*n),
        Expr::Bool(flag) => if *flag { "true" } else { "false" }.to_string(),
        Expr::String(text) => format!("{text:?}"),
        Expr::AffineQuantity { value, unit } => format!("{} {unit}", format_number(*value)),
        Expr::Ident(s) => literal_identifier_text(s).into_owned(),
        Expr::Neg(e) => render_unary_expr("-", e),
        Expr::Not(e) => render_unary_expr("!", e),
        Expr::Call { name, args } => render_call_expr(name, args),
        Expr::Binary { op, lhs, rhs } => render_binary_expr(*op, lhs, rhs),
        Expr::Compare { op, lhs, rhs } => render_compare_expr(*op, lhs, rhs),
        Expr::Logical { op, lhs, rhs } => render_logical_expr(*op, lhs, rhs),
        Expr::Vector(items) => render_vector_expr(items),
        Expr::Matrix { rows, cols, data } => render_matrix_expr(*rows, *cols, data),
        Expr::Range { start, next, end } => render_range_expr(start, next.as_deref(), end),
        Expr::Index { target, indices } => render_index_expr(target, indices),
        Expr::Derivative { var, order, body } => {
            render_derivative_expr(false, var, order.as_deref(), body)
        }
        Expr::PartialDerivative { var, order, body } => {
            render_derivative_expr(true, var, order.as_deref(), body)
        }
        Expr::Integral {
            var,
            lower,
            upper,
            body,
            algorithm,
        } => render_integral_expr(var, lower, upper, body, *algorithm),
        Expr::Summation { var, bounds, body } => render_iteration_expr(false, var, bounds, body),
        Expr::Product { var, bounds, body } => render_iteration_expr(true, var, bounds, body),
        Expr::Gradient { vars, body } => render_gradient_expr(vars, body),
        Expr::Limit {
            var,
            target,
            direction,
            body,
        } => render_limit_expr(var, target, *direction, body),
        Expr::Program(steps) => render_program(steps),
    }
}

#[inline(never)]
fn render_unary_expr(prefix: &str, inner: &Expr) -> String {
    format!("{prefix}{}", render_expr(inner))
}

#[inline(never)]
fn render_call_expr(name: &str, args: &[Expr]) -> String {
    let mut parts = Vec::with_capacity(args.len());
    for arg in args {
        parts.push(render_expr(arg));
    }
    format!("{name}({})", parts.join(", "))
}

#[inline(never)]
fn render_binary_expr(op: BinOp, lhs: &Expr, rhs: &Expr) -> String {
    let left = render_expr(lhs);
    let right = render_expr(rhs);
    let op = match op {
        BinOp::Add => " + ",
        BinOp::Sub => " - ",
        BinOp::Mul => "·",
        BinOp::Div => "/",
        BinOp::Pow => "^",
    };
    format!("({left}{op}{right})")
}

#[inline(never)]
fn render_compare_expr(op: CompareOp, lhs: &Expr, rhs: &Expr) -> String {
    let left = render_expr(lhs);
    let right = render_expr(rhs);
    let op = match op {
        CompareOp::Eq => " == ",
        CompareOp::Ne => " != ",
        CompareOp::Lt => " < ",
        CompareOp::Le => " <= ",
        CompareOp::Gt => " > ",
        CompareOp::Ge => " >= ",
    };
    format!("({left}{op}{right})")
}

#[inline(never)]
fn render_logical_expr(op: LogicalOp, lhs: &Expr, rhs: &Expr) -> String {
    let left = render_expr(lhs);
    let right = render_expr(rhs);
    let op = match op {
        LogicalOp::And => " && ",
        LogicalOp::Or => " || ",
    };
    format!("({left}{op}{right})")
}

#[inline(never)]
fn render_vector_expr(items: &[Expr]) -> String {
    let mut parts = Vec::with_capacity(items.len());
    for item in items {
        parts.push(render_expr(item));
    }
    format!("[{}]", parts.join(", "))
}

#[inline(never)]
fn render_matrix_expr(rows: usize, cols: usize, data: &[Expr]) -> String {
    let mut rendered = Vec::with_capacity(data.len());
    for item in data {
        rendered.push(render_expr(item));
    }
    let expected = rows.checked_mul(cols);
    if rows == 0 || cols == 0 || expected != Some(rendered.len()) {
        return format!("[{}]", rendered.join(", "));
    }
    let mut row_strings = Vec::with_capacity(rows);
    for row in 0..rows {
        let start = row * cols;
        row_strings.push(rendered[start..start + cols].join(", "));
    }
    format!("[{}]", row_strings.join("; "))
}

#[inline(never)]
fn render_range_expr(start: &Expr, next: Option<&Expr>, end: &Expr) -> String {
    let start_text = render_expr(start);
    let end_text = render_expr(end);
    match next {
        Some(next) => {
            let next_text = render_expr(next);
            format!("{start_text}, {next_text} .. {end_text}")
        }
        None => format!("{start_text}..{end_text}"),
    }
}

#[inline(never)]
fn render_index_expr(target: &Expr, indices: &[Expr]) -> String {
    let target_text = render_expr(target);
    let mut parts = Vec::with_capacity(indices.len());
    for index in indices {
        parts.push(render_expr(index));
    }
    format!("{target_text}[{}]", parts.join(", "))
}

#[inline(never)]
fn render_derivative_expr(partial: bool, var: &str, order: Option<&Expr>, body: &Expr) -> String {
    let body_text = render_expr(body);
    let name = if partial { "pdiff" } else { "diff" };
    match order {
        Some(ord) => {
            let ord_text = render_expr(ord);
            format!("{name}({body_text}, {var}, {ord_text})")
        }
        None => format!("{name}({body_text}, {var})"),
    }
}

#[inline(never)]
fn render_integral_expr(
    var: &str,
    lower: &Expr,
    upper: &Expr,
    body: &Expr,
    algorithm: mathcrab_core::IntegralAlgorithm,
) -> String {
    let body_text = render_expr(body);
    let lower_text = render_expr(lower);
    let upper_text = render_expr(upper);
    let name = match algorithm {
        mathcrab_core::IntegralAlgorithm::Romberg => "romberg",
        _ => "int",
    };
    format!("{name}({body_text}, {var}, {lower_text}, {upper_text})")
}

#[inline(never)]
fn render_iteration_expr(
    product: bool,
    var: &str,
    bounds: &IterationBounds,
    body: &Expr,
) -> String {
    let body_text = render_expr(body);
    let name = if product { "prod" } else { "sum" };
    match bounds {
        IterationBounds::Bounds { lower, upper } => {
            let lower_text = render_expr(lower);
            let upper_text = render_expr(upper);
            format!("{name}({body_text}, {var}, {lower_text}, {upper_text})")
        }
        IterationBounds::Range(range) => {
            let range_text = render_expr(range);
            format!("{name}({body_text}, {var} in {range_text})")
        }
    }
}

#[inline(never)]
fn render_gradient_expr(vars: &[String], body: &Expr) -> String {
    let body_text = render_expr(body);
    if vars.is_empty() {
        format!("grad({body_text})")
    } else {
        format!("grad({body_text}, {})", vars.join(", "))
    }
}

#[inline(never)]
fn render_limit_expr(var: &str, target: &Expr, direction: LimitDirection, body: &Expr) -> String {
    let body_text = render_expr(body);
    let target_text = render_expr(target);
    let suffix = match direction {
        LimitDirection::TwoSided => "",
        LimitDirection::Left => ", left",
        LimitDirection::Right => ", right",
    };
    format!("lim({body_text}, {var}, {target_text}{suffix})")
}

#[inline(never)]
fn render_program(steps: &[ProgramStep]) -> String {
    let mut rendered = Vec::with_capacity(steps.len());
    for step in steps {
        rendered.push(render_program_step(step));
    }
    format!("{{ {} }}", rendered.join("; "))
}

fn render_symbolic_keyword(keyword: &SymbolicKeyword) -> String {
    if keyword.arguments.is_empty() {
        keyword.name.clone()
    } else {
        let args: Vec<String> = keyword.arguments.iter().map(render_expr).collect();
        format!("{}({})", keyword.name, args.join(", "))
    }
}

#[inline(never)]
fn render_program_steps_body(steps: &[ProgramStep]) -> String {
    let mut rendered = Vec::with_capacity(steps.len());
    for step in steps {
        rendered.push(render_program_step(step));
    }
    rendered.join("; ")
}

#[inline(never)]
fn render_program_step(step: &ProgramStep) -> String {
    match step {
        ProgramStep::LocalAssign { target, expr }
        | ProgramStep::LocalDestructure { target, expr } => render_local_assign_step(target, expr),
        ProgramStep::If {
            condition,
            then_body,
            branches,
            else_body,
        } => render_if_step(condition, then_body, branches, else_body.as_deref()),
        ProgramStep::For {
            var,
            iterable,
            body,
        } => render_for_step(var, iterable, body),
        ProgramStep::While { condition, body } => render_while_step(condition, body),
        ProgramStep::Try { body, on_error } => render_try_step(body, on_error),
        ProgramStep::Break => "break".to_string(),
        ProgramStep::Continue => "continue".to_string(),
        ProgramStep::Return(expr) => format!("return {}", render_expr(expr)),
        ProgramStep::Expr(expr) => render_expr(expr),
    }
}

#[inline(never)]
fn render_local_assign_step(target: &Expr, expr: &Expr) -> String {
    let target_text = render_expr(target);
    let expr_text = render_expr(expr);
    format!("{target_text} <- {expr_text}")
}

#[inline(never)]
fn render_if_step(
    condition: &Expr,
    then_body: &[ProgramStep],
    branches: &[mathcrab_core::ConditionalBranch],
    else_body: Option<&[ProgramStep]>,
) -> String {
    let condition_text = render_expr(condition);
    let then_text = render_program_steps_body(then_body);
    let mut out = format!("if {condition_text} {{ {then_text} }}");
    for branch in branches {
        let keyword = match branch.kind {
            ConditionalBranchKind::ElseIf => "else if",
            ConditionalBranchKind::AlsoIf => "also if",
        };
        let branch_condition = render_expr(&branch.condition);
        let branch_body = render_program_steps_body(&branch.body);
        out.push_str(&format!(
            " {keyword} {branch_condition} {{ {branch_body} }}"
        ));
    }
    if let Some(else_body) = else_body {
        let else_text = render_program_steps_body(else_body);
        out.push_str(&format!(" else {{ {else_text} }}"));
    }
    out
}

#[inline(never)]
fn render_for_step(var: &str, iterable: &Expr, body: &[ProgramStep]) -> String {
    let iterable_text = render_expr(iterable);
    let body_text = render_program_steps_body(body);
    format!("for {var} in {iterable_text} {{ {body_text} }}")
}

#[inline(never)]
fn render_while_step(condition: &Expr, body: &[ProgramStep]) -> String {
    let condition_text = render_expr(condition);
    let body_text = render_program_steps_body(body);
    format!("while {condition_text} {{ {body_text} }}")
}

#[inline(never)]
fn render_try_step(body: &[ProgramStep], on_error: &[ProgramStep]) -> String {
    let body_text = render_program_steps_body(body);
    let error_text = render_program_steps_body(on_error);
    format!("try {{ {body_text} }} on error {{ {error_text} }}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_existing_arithmetic_shape() {
        let expr = Expr::Binary {
            op: BinOp::Mul,
            lhs: std::boxed::Box::new(Expr::Number(3.0)),
            rhs: std::boxed::Box::new(Expr::Ident("kg".into())),
        };
        assert_eq!(to_text(&expr), "(3·kg)");
    }

    #[test]
    fn renders_new_literal_and_operator_variants() {
        assert_eq!(to_text(&Expr::Bool(true)), "true");
        assert_eq!(
            to_text(&Expr::String("hi \"there\"".into())),
            "\"hi \\\"there\\\"\""
        );
        assert_eq!(
            to_text(&Expr::AffineQuantity {
                value: 20.0,
                unit: "°C".into()
            }),
            "20 °C"
        );
        let cmp = Expr::Compare {
            op: CompareOp::Ge,
            lhs: std::boxed::Box::new(Expr::Ident("x".into())),
            rhs: std::boxed::Box::new(Expr::Number(2.0)),
        };
        assert_eq!(to_text(&cmp), "(x >= 2)");
        let logical = Expr::Logical {
            op: LogicalOp::And,
            lhs: std::boxed::Box::new(Expr::Bool(true)),
            rhs: std::boxed::Box::new(Expr::Not(std::boxed::Box::new(Expr::Bool(false)))),
        };
        assert_eq!(to_text(&logical), "(true && !false)");
    }

    #[test]
    fn renders_arrays_ranges_and_indexing() {
        let vector = Expr::Vector(vec![
            Expr::Number(1.0),
            Expr::Number(2.0),
            Expr::Number(3.0),
        ]);
        assert_eq!(to_text(&vector), "[1, 2, 3]");

        let matrix = Expr::Matrix {
            rows: 2,
            cols: 2,
            data: vec![
                Expr::Number(1.0),
                Expr::Number(2.0),
                Expr::Number(3.0),
                Expr::Number(4.0),
            ],
        };
        assert_eq!(to_text(&matrix), "[1, 2; 3, 4]");

        let range = Expr::Range {
            start: std::boxed::Box::new(Expr::Number(0.0)),
            next: None,
            end: std::boxed::Box::new(Expr::Number(10.0)),
        };
        assert_eq!(to_text(&range), "0..10");
        let stepped = Expr::Range {
            start: std::boxed::Box::new(Expr::Number(0.0)),
            next: Some(std::boxed::Box::new(Expr::Number(2.0))),
            end: std::boxed::Box::new(Expr::Number(10.0)),
        };
        assert_eq!(to_text(&stepped), "0, 2 .. 10");

        let index = Expr::Index {
            target: std::boxed::Box::new(Expr::Ident("A".into())),
            indices: vec![Expr::Number(0.0), Expr::Number(1.0)],
        };
        assert_eq!(to_text(&index), "A[0, 1]");
        let range_index = Expr::Index {
            target: std::boxed::Box::new(Expr::Ident("r".into())),
            indices: vec![Expr::Number(3.0)],
        };
        assert_eq!(to_text(&range_index), "r[3]");

        // Malformed manual AST does not panic on matrix rendering.
        let malformed = Expr::Matrix {
            rows: 2,
            cols: 2,
            data: vec![Expr::Number(1.0)],
        };
        assert_eq!(to_text(&malformed), "[1]");
    }

    #[test]
    fn negative_zero_numbers_render_without_minus_sign() {
        assert_eq!(to_text(&Expr::Number(-0.0)), "0");
        assert_eq!(
            to_text(&Expr::AffineQuantity {
                value: -0.0,
                unit: "°C".into(),
            }),
            "0 °C"
        );
        let laid = layout(&Expr::Number(-0.0), &LayoutStyle::default());
        match laid {
            LayoutBox::Text(text) => assert_eq!(text.text, "0"),
            other => panic!("expected Text, got {other:?}"),
        }
        let affine = layout(
            &Expr::AffineQuantity {
                value: -0.0,
                unit: "°C".into(),
            },
            &LayoutStyle::default(),
        );
        match affine {
            LayoutBox::Text(text) => assert_eq!(text.text, "0 °C"),
            other => panic!("expected Text, got {other:?}"),
        }

        // Rich 2-D app layout path must canonicalize negative zero too.
        let rich = layout_with_options(
            &Expr::AffineQuantity {
                value: -0.0,
                unit: "°C".into(),
            },
            &LayoutStyle::default(),
            &DeterministicShaper::default(),
            layout::LayoutOptions::default(),
        );
        match rich {
            LayoutBox::Row(row) => {
                let LayoutBox::Text(number) = &row.children[0] else {
                    panic!("expected number text, got {:?}", row.children[0]);
                };
                assert_eq!(number.text, "0");
                let LayoutBox::Text(unit) = &row.children[2] else {
                    panic!("expected unit text, got {:?}", row.children[2]);
                };
                assert_eq!(unit.text, "°C");
            }
            other => panic!("expected Rich Row for affine, got {other:?}"),
        }
    }

    #[test]
    fn renders_function_definitions_and_calls() {
        let body = Expr::Binary {
            op: BinOp::Add,
            lhs: std::boxed::Box::new(Expr::Binary {
                op: BinOp::Pow,
                lhs: std::boxed::Box::new(Expr::Ident("x".into())),
                rhs: std::boxed::Box::new(Expr::Number(2.0)),
            }),
            rhs: std::boxed::Box::new(Expr::Number(1.0)),
        };
        let definition = Statement::DefineFunction {
            name: "f".into(),
            params: vec!["x".into()],
            body: body.clone(),
        };
        assert_eq!(to_text(&definition), "f(x) := ((x^2) + 1)");
        let empty = Statement::DefineFunction {
            name: "answer".into(),
            params: vec![],
            body: Expr::Number(42.0),
        };
        assert_eq!(to_text(&empty), "answer() := 42");
        assert_eq!(
            to_text(&Statement::Define {
                name: "a".into(),
                expr: Expr::Number(2.0),
            }),
            "a := 2"
        );
        let call_expr = Expr::Call {
            name: "f".into(),
            args: vec![Expr::Ident("x".into()), Expr::Number(3.0)],
        };
        assert_eq!(to_text(&call_expr), "f(x, 3)");
        assert_eq!(to_text(&Statement::Evaluate(call_expr)), "f(x, 3)");
    }
}
