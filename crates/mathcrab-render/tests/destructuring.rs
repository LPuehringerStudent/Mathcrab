//! Rendering and layout of destructuring definitions and program assignments.

use mathcrab_core::{Expr, ProgramStep, Statement};
use mathcrab_render::{
    DeterministicShaper, LayoutBox, LayoutOptions, LayoutStyle, layout_statement,
    layout_statement_with_options, to_text,
};

fn num(value: f64) -> Expr {
    Expr::Number(value)
}

fn id(name: &str) -> Expr {
    Expr::Ident(name.to_string())
}

fn matrix(rows: usize, cols: usize, data: Vec<Expr>) -> Expr {
    Expr::Matrix { rows, cols, data }
}

fn collect_texts(node: &LayoutBox, out: &mut Vec<String>) {
    match node {
        LayoutBox::Text(t) => out.push(t.text.to_string()),
        LayoutBox::Row(r) => {
            for child in &r.children {
                collect_texts(child, out);
            }
        }
        LayoutBox::Matrix(m) => {
            for row in &m.rows {
                for cell in row {
                    collect_texts(cell, out);
                }
            }
        }
        LayoutBox::Program(p) => {
            for line in &p.lines {
                collect_texts(&line.content, out);
            }
        }
        LayoutBox::Fraction(f) => {
            collect_texts(&f.numerator, out);
            collect_texts(&f.denominator, out);
        }
        LayoutBox::Superscript(s) => {
            collect_texts(&s.base, out);
            collect_texts(&s.script, out);
        }
        LayoutBox::Subscript(s) => {
            collect_texts(&s.base, out);
            collect_texts(&s.script, out);
        }
        LayoutBox::Radical(r) => collect_texts(&r.radicand, out),
        LayoutBox::Accent(a) => collect_texts(&a.child, out),
        LayoutBox::Derivative(d) => {
            collect_texts(&d.numerator, out);
            collect_texts(&d.denominator, out);
            collect_texts(&d.body, out);
        }
        LayoutBox::Integral(i) => {
            collect_texts(&i.symbol, out);
            collect_texts(&i.integrand, out);
            collect_texts(&i.differential, out);
        }
        LayoutBox::BigOperator(b) => {
            collect_texts(&b.symbol, out);
            collect_texts(&b.body, out);
        }
        LayoutBox::Limit(l) => {
            collect_texts(&l.label, out);
            collect_texts(&l.condition, out);
            collect_texts(&l.body, out);
        }
        LayoutBox::Symbolic(s) => {
            if let Some(lhs) = &s.lhs {
                collect_texts(lhs, out);
            }
            for keyword in &s.keywords {
                collect_texts(keyword, out);
            }
            collect_texts(&s.arrow, out);
            if let Some(result) = &s.result {
                collect_texts(result, out);
            }
        }
    }
}

fn texts(node: &LayoutBox) -> Vec<String> {
    let mut out = Vec::new();
    collect_texts(node, &mut out);
    out
}

fn destructure_target() -> Expr {
    matrix(2, 1, vec![id("a"), id("b")])
}

fn destructure_rhs() -> Expr {
    matrix(2, 1, vec![num(1.0), num(2.0)])
}

#[test]
fn linear_text_renders_matrix_targets_on_the_left() {
    let statement = Statement::DefineDestructure {
        target: destructure_target(),
        expr: destructure_rhs(),
    };
    assert_eq!(to_text(&statement), "[a; b] := [1; 2]");

    let global = Statement::GlobalDefineDestructure {
        target: destructure_target(),
        expr: destructure_rhs(),
    };
    assert_eq!(to_text(&global), "[a; b] ≡ [1; 2]");

    let row = Statement::DefineDestructure {
        target: Expr::Vector(vec![id("a"), id("b")]),
        expr: Expr::Vector(vec![num(1.0), num(2.0)]),
    };
    assert_eq!(to_text(&row), "[a, b] := [1, 2]");
}

#[test]
fn layout_places_the_bracketed_matrix_left_of_the_operator() {
    let style = LayoutStyle::new(12.0);
    let shaper = DeterministicShaper::default();
    for (statement, glyph) in [
        (
            Statement::DefineDestructure {
                target: destructure_target(),
                expr: destructure_rhs(),
            },
            ":=",
        ),
        (
            Statement::GlobalDefineDestructure {
                target: destructure_target(),
                expr: destructure_rhs(),
            },
            "≡",
        ),
    ] {
        let laid =
            layout_statement_with_options(&statement, &style, &shaper, LayoutOptions::default());
        let LayoutBox::Row(row) = &laid else {
            panic!("expected a row for {statement:?}, got {laid:?}");
        };
        assert_eq!(row.children.len(), 3);
        let left = texts(&row.children[0]);
        assert!(left.iter().any(|text| text == "a"), "{left:?}");
        assert!(left.iter().any(|text| text == "b"), "{left:?}");
        assert_eq!(texts(&row.children[1]), vec![glyph]);
        let right = texts(&row.children[2]);
        assert!(right.iter().any(|text| text == "1"), "{right:?}");
        assert!(right.iter().any(|text| text == "2"), "{right:?}");
        assert!(laid.metrics().width.0 > 0.0);
        assert!(laid.metrics().height.0 > 0.0);
    }
}

#[test]
fn program_local_destructuring_lays_out_with_a_left_arrow() {
    let style = LayoutStyle::new(12.0);
    let statement = Statement::Evaluate(Expr::Program(vec![
        ProgramStep::LocalDestructure {
            target: destructure_target(),
            expr: destructure_rhs(),
        },
        ProgramStep::Expr(id("a")),
    ]));
    let laid = layout_statement(&statement, &style);
    let rendered = texts(&laid);
    assert!(
        rendered.iter().any(|text| text == "[a; b]") || rendered.iter().any(|text| text == "a")
    );
    assert!(rendered.iter().any(|text| text == "←"), "{rendered:?}");
    assert!(rendered.iter().any(|text| text == "a"), "{rendered:?}");
    assert!(rendered.iter().any(|text| text == "b"), "{rendered:?}");
    assert!(laid.metrics().width.0 > 0.0);
}
