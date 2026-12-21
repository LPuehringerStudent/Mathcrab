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
    LayoutOptions, LayoutStyle, MAX_LAYOUT_DEPTH, layout, layout_fraction, layout_matrix,
    layout_placeholder, layout_radical, layout_statement, layout_statement_with_options,
    layout_subscript, layout_superscript, layout_symbolic_eval, layout_with_options,
    layout_with_shaper,
};
pub use shaper::{DeterministicShaper, TextShaper};
pub use tree::{
    Accent, AccentKind, BigOperatorBox, Box, DerivativeBox, Fraction, IntegralBox, LayoutBox,
    LimitBox, Matrix, PLACEHOLDER_GLYPH, Placeholder, ProgramBox, ProgramLine, Radical, Row,
    Subscript, Superscript, SymbolicBox, Text, TextRole, TextStyle,
};

use mathcrab_core::{
    BinOp, CompareOp, ConditionalBranchKind, Expr, IterationBounds, LimitDirection, LogicalOp,
    ProgramStep, Statement, SymbolicKeyword,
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
            Statement::Define { name, expr } => format!("{name} := {}", render_expr(expr)),
            Statement::GlobalDefine { name, expr } => format!("{name} ≡ {}", render_expr(expr)),
            Statement::DefineFunction { name, params, body } => {
                format!("{name}({}) := {}", params.join(", "), render_expr(body))
            }
            Statement::SymbolicEval {
                expr,
                keywords,
                hide_lhs,
                hide_keywords,
            } => {
                let mut out = format!("{} ->", render_expr(expr));
                for keyword in keywords {
                    out.push(' ');
                    out.push_str(&render_symbolic_keyword(keyword));
                }
                if *hide_lhs {
                    out.push_str(" hide_lhs");
                }
                if *hide_keywords {
                    out.push_str(" hide_keywords");
                }
                out
            }
            Statement::Evaluate(expr) => render_expr(expr),
        }
    }
}

pub(crate) fn format_number(value: f64) -> String {
    if value == 0.0 {
        "0".to_string()
    } else {
        value.to_string()
    }
}

fn render_expr(expr: &Expr) -> String {
    match expr {
        Expr::Number(n) => format_number(*n),
        Expr::Bool(flag) => if *flag { "true" } else { "false" }.to_string(),
        Expr::String(text) => format!("{text:?}"),
        Expr::AffineQuantity { value, unit } => format!("{} {unit}", format_number(*value)),
        Expr::Ident(s) => s.clone(),
        Expr::Neg(e) => format!("-{}", render_expr(e)),
        Expr::Not(e) => format!("!{}", render_expr(e)),
        Expr::Call { name, args } => {
            let args: Vec<String> = args.iter().map(render_expr).collect();
            format!("{name}({})", args.join(", "))
        }
        Expr::Binary { op, lhs, rhs } => {
            let op = match op {
                BinOp::Add => " + ",
                BinOp::Sub => " - ",
                BinOp::Mul => "·",
                BinOp::Div => "/",
                BinOp::Pow => "^",
            };
            format!("({}{op}{})", render_expr(lhs), render_expr(rhs))
        }
        Expr::Compare { op, lhs, rhs } => {
            let op = match op {
                CompareOp::Eq => " == ",
                CompareOp::Ne => " != ",
                CompareOp::Lt => " < ",
                CompareOp::Le => " <= ",
                CompareOp::Gt => " > ",
                CompareOp::Ge => " >= ",
            };
            format!("({}{op}{})", render_expr(lhs), render_expr(rhs))
        }
        Expr::Logical { op, lhs, rhs } => {
            let op = match op {
                LogicalOp::And => " && ",
                LogicalOp::Or => " || ",
            };
            format!("({}{op}{})", render_expr(lhs), render_expr(rhs))
        }
        Expr::Vector(items) => {
            let parts: Vec<String> = items.iter().map(render_expr).collect();
            format!("[{}]", parts.join(", "))
        }
        Expr::Matrix { rows, cols, data } => {
            let rendered: Vec<String> = data.iter().map(render_expr).collect();
            let expected = rows.checked_mul(*cols);
            if *rows == 0 || *cols == 0 || expected != Some(rendered.len()) {
                return format!("[{}]", rendered.join(", "));
            }
            let mut row_strings = Vec::with_capacity(*rows);
            for row in 0..*rows {
                let start = row * *cols;
                row_strings.push(rendered[start..start + *cols].join(", "));
            }
            format!("[{}]", row_strings.join("; "))
        }
        Expr::Range { start, next, end } => match next {
            Some(next) => format!(
                "{}, {} .. {}",
                render_expr(start),
                render_expr(next),
                render_expr(end)
            ),
            None => format!("{}..{}", render_expr(start), render_expr(end)),
        },
        Expr::Index { target, indices } => {
            let parts: Vec<String> = indices.iter().map(render_expr).collect();
            format!("{}[{}]", render_expr(target), parts.join(", "))
        }
        Expr::Derivative { var, order, body } => match order {
            Some(ord) => format!("diff({}, {var}, {})", render_expr(body), render_expr(ord)),
            None => format!("diff({}, {var})", render_expr(body)),
        },
        Expr::PartialDerivative { var, order, body } => match order {
            Some(ord) => format!("pdiff({}, {var}, {})", render_expr(body), render_expr(ord)),
            None => format!("pdiff({}, {var})", render_expr(body)),
        },
        Expr::Integral {
            var,
            lower,
            upper,
            body,
            algorithm,
        } => {
            let name = match algorithm {
                mathcrab_core::IntegralAlgorithm::Romberg => "romberg",
                _ => "int",
            };
            format!(
                "{name}({}, {var}, {}, {})",
                render_expr(body),
                render_expr(lower),
                render_expr(upper)
            )
        }
        Expr::Summation { var, bounds, body } => match bounds {
            IterationBounds::Bounds { lower, upper } => format!(
                "sum({}, {var}, {}, {})",
                render_expr(body),
                render_expr(lower),
                render_expr(upper)
            ),
            IterationBounds::Range(range) => {
                format!(
                    "sum({}, {var} in {})",
                    render_expr(body),
                    render_expr(range)
                )
            }
        },
        Expr::Product { var, bounds, body } => match bounds {
            IterationBounds::Bounds { lower, upper } => format!(
                "prod({}, {var}, {}, {})",
                render_expr(body),
                render_expr(lower),
                render_expr(upper)
            ),
            IterationBounds::Range(range) => {
                format!(
                    "prod({}, {var} in {})",
                    render_expr(body),
                    render_expr(range)
                )
            }
        },
        Expr::Gradient { vars, body } => {
            if vars.is_empty() {
                format!("grad({})", render_expr(body))
            } else {
                format!("grad({}, {})", render_expr(body), vars.join(", "))
            }
        }
        Expr::Limit {
            var,
            target,
            direction,
            body,
        } => {
            let suffix = match direction {
                LimitDirection::TwoSided => "",
                LimitDirection::Left => ", left",
                LimitDirection::Right => ", right",
            };
            format!(
                "lim({}, {var}, {}{suffix})",
                render_expr(body),
                render_expr(target)
            )
        }
        Expr::Program(steps) => {
            let rendered: Vec<String> = steps.iter().map(render_program_step).collect();
            format!("{{ {} }}", rendered.join("; "))
        }
    }
}

fn render_symbolic_keyword(keyword: &SymbolicKeyword) -> String {
    if keyword.arguments.is_empty() {
        keyword.name.clone()
    } else {
        let args: Vec<String> = keyword.arguments.iter().map(render_expr).collect();
        format!("{}({})", keyword.name, args.join(", "))
    }
}

fn render_program_step(step: &ProgramStep) -> String {
    match step {
        ProgramStep::LocalAssign { target, expr } => {
            format!("{} <- {}", render_expr(target), render_expr(expr))
        }
        ProgramStep::If {
            condition,
            then_body,
            branches,
            else_body,
        } => {
            let mut out = format!(
                "if {} {{ {} }}",
                render_expr(condition),
                then_body
                    .iter()
                    .map(render_program_step)
                    .collect::<Vec<_>>()
                    .join("; ")
            );
            for branch in branches {
                let keyword = match branch.kind {
                    ConditionalBranchKind::ElseIf => "else if",
                    ConditionalBranchKind::AlsoIf => "also if",
                };
                out.push_str(&format!(
                    " {keyword} {} {{ {} }}",
                    render_expr(&branch.condition),
                    branch
                        .body
                        .iter()
                        .map(render_program_step)
                        .collect::<Vec<_>>()
                        .join("; ")
                ));
            }
            if let Some(else_body) = else_body {
                out.push_str(&format!(
                    " else {{ {} }}",
                    else_body
                        .iter()
                        .map(render_program_step)
                        .collect::<Vec<_>>()
                        .join("; ")
                ));
            }
            out
        }
        ProgramStep::For {
            var,
            iterable,
            body,
        } => format!(
            "for {var} in {} {{ {} }}",
            render_expr(iterable),
            body.iter()
                .map(render_program_step)
                .collect::<Vec<_>>()
                .join("; ")
        ),
        ProgramStep::While { condition, body } => format!(
            "while {} {{ {} }}",
            render_expr(condition),
            body.iter()
                .map(render_program_step)
                .collect::<Vec<_>>()
                .join("; ")
        ),
        ProgramStep::Try { body, on_error } => format!(
            "try {{ {} }} on error {{ {} }}",
            body.iter()
                .map(render_program_step)
                .collect::<Vec<_>>()
                .join("; "),
            on_error
                .iter()
                .map(render_program_step)
                .collect::<Vec<_>>()
                .join("; ")
        ),
        ProgramStep::Break => "break".to_string(),
        ProgramStep::Continue => "continue".to_string(),
        ProgramStep::Return(expr) => format!("return {}", render_expr(expr)),
        ProgramStep::Expr(expr) => render_expr(expr),
    }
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
