use mathcrab_core::{BinOp, CompareOp, Expr, LogicalOp};
use mathcrab_render::{
    Baseline, Height, LayoutBox, LayoutStyle, Metrics, TextShaper, TextStyle, Width, layout,
    layout_fraction, layout_matrix, layout_radical, layout_subscript, layout_superscript,
    layout_with_shaper, to_text,
};

fn num(value: f64) -> Expr {
    Expr::Number(value)
}

fn ident(name: &str) -> Expr {
    Expr::Ident(name.to_string())
}

fn neg(expr: Expr) -> Expr {
    Expr::Neg(std::boxed::Box::new(expr))
}

fn bin(op: BinOp, lhs: Expr, rhs: Expr) -> Expr {
    Expr::Binary {
        op,
        lhs: std::boxed::Box::new(lhs),
        rhs: std::boxed::Box::new(rhs),
    }
}

fn call(name: &str, args: Vec<Expr>) -> Expr {
    Expr::Call {
        name: name.to_string(),
        args,
    }
}

fn assert_close(actual: f32, expected: f32, tolerance: f32) {
    assert!(
        (actual - expected).abs() <= tolerance,
        "expected {expected}, got {actual}"
    );
}

fn assert_metrics(node: &LayoutBox, width: f32, height: f32, baseline: f32) {
    let metrics = node.metrics();
    assert_close(metrics.width.0, width, 1e-4);
    assert_close(metrics.height.0, height, 1e-4);
    assert_close(metrics.baseline.0, baseline, 1e-4);
}

fn assert_invariants(node: &LayoutBox) {
    let metrics = node.metrics();
    assert!(metrics.width.0.is_finite() && metrics.width.0 >= 0.0);
    assert!(metrics.height.0.is_finite() && metrics.height.0 >= 0.0);
    assert!(metrics.baseline.0.is_finite());
    assert!(metrics.baseline.0 >= 0.0);
    assert!(metrics.baseline.0 <= metrics.height.0 + 1e-4);

    match node {
        LayoutBox::Text(_) => {}
        LayoutBox::Row(row) => {
            for child in &row.children {
                assert_invariants(child);
            }
        }
        LayoutBox::Fraction(fraction) => {
            assert_invariants(&fraction.numerator);
            assert_invariants(&fraction.denominator);
        }
        LayoutBox::Superscript(script) => {
            assert_invariants(&script.base);
            assert_invariants(&script.script);
        }
        LayoutBox::Subscript(script) => {
            assert_invariants(&script.base);
            assert_invariants(&script.script);
        }
        LayoutBox::Radical(radical) => {
            assert_invariants(&radical.radicand);
            if let Some(index) = &radical.index {
                assert_invariants(index);
            }
        }
        LayoutBox::Matrix(matrix) => {
            for row in &matrix.rows {
                for cell in row {
                    assert_invariants(cell);
                }
            }
        }
        _ => {}
    }
}

fn collect_text(node: &LayoutBox, out: &mut Vec<String>) {
    match node {
        LayoutBox::Text(text) => out.push(text.text.to_string()),
        LayoutBox::Row(row) => {
            for child in &row.children {
                collect_text(child, out);
            }
        }
        LayoutBox::Fraction(fraction) => {
            collect_text(&fraction.numerator, out);
            collect_text(&fraction.denominator, out);
        }
        LayoutBox::Superscript(script) => {
            collect_text(&script.base, out);
            collect_text(&script.script, out);
        }
        LayoutBox::Subscript(script) => {
            collect_text(&script.base, out);
            collect_text(&script.script, out);
        }
        LayoutBox::Radical(radical) => {
            if let Some(index) = &radical.index {
                collect_text(index, out);
            }
            collect_text(&radical.radicand, out);
        }
        LayoutBox::Matrix(matrix) => {
            for row in &matrix.rows {
                for cell in row {
                    collect_text(cell, out);
                }
            }
        }
        _ => {}
    }
}

fn texts(node: &LayoutBox) -> Vec<String> {
    let mut out = Vec::new();
    collect_text(node, &mut out);
    out
}

fn strings(items: &[&str]) -> Vec<String> {
    items.iter().map(|item| (*item).to_string()).collect()
}

#[test]
fn to_text_preserves_linear_fallback() {
    assert_eq!(to_text(&num(42.5)), "42.5");
    assert_eq!(to_text(&num(3.0)), "3");
    assert_eq!(to_text(&ident("x")), "x");
    assert_eq!(to_text(&neg(ident("x"))), "-x");
    assert_eq!(to_text(&call("sin", vec![ident("x")])), "sin(x)");
    assert_eq!(to_text(&call("max", vec![num(1.0), num(2.0)])), "max(1, 2)");
    assert_eq!(to_text(&call("f", vec![])), "f()");
    assert_eq!(to_text(&bin(BinOp::Add, num(1.0), num(2.0))), "(1 + 2)");
    assert_eq!(to_text(&bin(BinOp::Sub, num(1.0), num(2.0))), "(1 - 2)");
    assert_eq!(to_text(&bin(BinOp::Mul, num(1.0), num(2.0))), "(1·2)");
    assert_eq!(to_text(&bin(BinOp::Div, num(1.0), num(2.0))), "(1/2)");
    assert_eq!(to_text(&bin(BinOp::Pow, num(2.0), num(3.0))), "(2^3)");
    let nested = bin(BinOp::Add, num(1.0), bin(BinOp::Mul, num(2.0), num(3.0)));
    assert_eq!(to_text(&nested), "(1 + (2·3))");
    assert_eq!(
        to_text(&neg(bin(BinOp::Add, ident("a"), ident("b")))),
        "-(a + b)"
    );
}

#[test]
fn text_nodes_and_configurable_font_size() {
    let style = LayoutStyle::default();
    let number = layout(&num(7.0), &style);
    match &number {
        LayoutBox::Text(text) => {
            assert_eq!(text.text, "7");
            assert_eq!(text.font_size, 12.0);
            assert_eq!(text.style, TextStyle::NORMAL);
            assert_eq!(text.source, None);
        }
        other => panic!("expected Text, got {other:?}"),
    }
    assert_metrics(&number, 7.2, 12.0, 9.6);

    let identifier = layout(&ident("ab"), &style);
    match &identifier {
        LayoutBox::Text(text) => assert_eq!(text.style, TextStyle::ITALIC),
        other => panic!("expected Text, got {other:?}"),
    }
    assert_metrics(&identifier, 14.4, 12.0, 9.6);

    let large = LayoutStyle::new(20.0);
    let large_identifier = layout(&ident("ab"), &large);
    assert_metrics(&large_identifier, 24.0, 20.0, 16.0);
    match &large_identifier {
        LayoutBox::Text(text) => assert_eq!(text.font_size, 20.0),
        other => panic!("expected Text, got {other:?}"),
    }

    let upright = LayoutStyle {
        italic_identifiers: false,
        ..LayoutStyle::default()
    };
    match &layout(&ident("x"), &upright) {
        LayoutBox::Text(text) => assert_eq!(text.style, TextStyle::NORMAL),
        other => panic!("expected Text, got {other:?}"),
    }
}

#[test]
fn layout_is_deterministic_and_public_box_alias_works() {
    let style = LayoutStyle::default();
    let expr = bin(
        BinOp::Div,
        bin(BinOp::Add, ident("a"), num(1.0)),
        bin(BinOp::Pow, ident("b"), num(2.0)),
    );
    let first: mathcrab_render::Box = layout(&expr, &style);
    let second = layout(&expr, &style);
    assert_eq!(first, second);
    assert!(matches!(first, LayoutBox::Fraction(_)));
}

#[test]
fn unary_minus_rules() {
    let style = LayoutStyle::default();

    let plain = layout(&neg(ident("x")), &style);
    assert_eq!(texts(&plain), strings(&["−", "x"]));
    assert_metrics(&plain, 14.4, 12.0, 9.6);
    match &plain {
        LayoutBox::Row(row) => {
            assert_eq!(row.gap, Width::ZERO);
            assert_eq!(row.children.len(), 2);
        }
        other => panic!("expected Row, got {other:?}"),
    }

    let grouped = layout(&neg(bin(BinOp::Add, ident("a"), ident("b"))), &style);
    assert_eq!(texts(&grouped), strings(&["−", "(", "a", "+", "b", ")"]));
    // The sum row is (1 + 1 + 1) * 7.2 plus two 3-point operator gaps.
    // Parentheses add two 7.2-point glyphs and the leading minus adds one.
    assert_metrics(&grouped, 49.2, 12.0, 9.6);

    let power = layout(&neg(bin(BinOp::Pow, ident("x"), num(2.0))), &style);
    assert_eq!(texts(&power), strings(&["−", "x", "2"]));
    match &power {
        LayoutBox::Row(row) => {
            assert_eq!(row.children.len(), 2);
            assert!(matches!(row.children[1], LayoutBox::Superscript(_)));
        }
        other => panic!("expected Row, got {other:?}"),
    }

    let double = layout(&neg(neg(ident("x"))), &style);
    assert_eq!(texts(&double), strings(&["−", "(", "−", "x", ")"]));
}

#[test]
fn precedence_aware_parenthesization() {
    let style = LayoutStyle::default();

    let product_in_sum = layout(
        &bin(
            BinOp::Add,
            ident("a"),
            bin(BinOp::Mul, ident("b"), ident("c")),
        ),
        &style,
    );
    assert_eq!(texts(&product_in_sum), strings(&["a", "+", "b", "·", "c"]));

    let sum_in_product = layout(
        &bin(
            BinOp::Mul,
            bin(BinOp::Add, ident("a"), ident("b")),
            ident("c"),
        ),
        &style,
    );
    assert_eq!(
        texts(&sum_in_product),
        strings(&["(", "a", "+", "b", ")", "·", "c"])
    );

    let sum_right_of_product = layout(
        &bin(
            BinOp::Mul,
            ident("a"),
            bin(BinOp::Add, ident("b"), ident("c")),
        ),
        &style,
    );
    assert_eq!(
        texts(&sum_right_of_product),
        strings(&["a", "·", "(", "b", "+", "c", ")"])
    );

    let sum_right_of_difference = layout(
        &bin(
            BinOp::Sub,
            ident("a"),
            bin(BinOp::Add, ident("b"), ident("c")),
        ),
        &style,
    );
    assert_eq!(
        texts(&sum_right_of_difference),
        strings(&["a", "−", "(", "b", "+", "c", ")"])
    );

    let left_assoc_difference = layout(
        &bin(
            BinOp::Sub,
            bin(BinOp::Add, ident("a"), ident("b")),
            ident("c"),
        ),
        &style,
    );
    assert_eq!(
        texts(&left_assoc_difference),
        strings(&["a", "+", "b", "−", "c"])
    );

    let difference_in_sum = layout(
        &bin(
            BinOp::Add,
            ident("a"),
            bin(BinOp::Sub, ident("b"), ident("c")),
        ),
        &style,
    );
    assert_eq!(
        texts(&difference_in_sum),
        strings(&["a", "+", "b", "−", "c"])
    );

    let difference_in_product = layout(
        &bin(
            BinOp::Mul,
            ident("a"),
            bin(BinOp::Sub, ident("b"), ident("c")),
        ),
        &style,
    );
    assert_eq!(
        texts(&difference_in_product),
        strings(&["a", "·", "(", "b", "−", "c", ")"])
    );

    let negative_rhs = layout(&bin(BinOp::Sub, ident("a"), neg(ident("b"))), &style);
    assert_eq!(
        texts(&negative_rhs),
        strings(&["a", "−", "(", "−", "b", ")"])
    );

    let negative_lhs_product = layout(&bin(BinOp::Mul, neg(ident("a")), ident("b")), &style);
    assert_eq!(texts(&negative_lhs_product), strings(&["−", "a", "·", "b"]));

    let negative_rhs_product = layout(&bin(BinOp::Mul, ident("a"), neg(ident("b"))), &style);
    assert_eq!(
        texts(&negative_rhs_product),
        strings(&["a", "·", "(", "−", "b", ")"])
    );

    let sum_base = layout(
        &bin(
            BinOp::Pow,
            bin(BinOp::Add, ident("a"), ident("b")),
            num(2.0),
        ),
        &style,
    );
    assert_eq!(texts(&sum_base), strings(&["(", "a", "+", "b", ")", "2"]));
    match &sum_base {
        LayoutBox::Superscript(script) => {
            assert!(matches!(*script.base, LayoutBox::Row(_)));
        }
        other => panic!("expected Superscript, got {other:?}"),
    }

    let sum_exponent = layout(
        &bin(
            BinOp::Pow,
            ident("a"),
            bin(BinOp::Add, ident("b"), ident("c")),
        ),
        &style,
    );
    assert_eq!(texts(&sum_exponent), strings(&["a", "b", "+", "c"]));
    match &sum_exponent {
        LayoutBox::Superscript(script) => {
            assert!(matches!(*script.script, LayoutBox::Row(_)));
        }
        other => panic!("expected Superscript, got {other:?}"),
    }

    let nested_power_base = layout(
        &bin(
            BinOp::Pow,
            bin(BinOp::Pow, ident("a"), ident("b")),
            ident("c"),
        ),
        &style,
    );
    assert_eq!(
        texts(&nested_power_base),
        strings(&["(", "a", "b", ")", "c"])
    );

    let fraction_base = layout(
        &bin(
            BinOp::Pow,
            bin(BinOp::Div, ident("a"), ident("b")),
            num(2.0),
        ),
        &style,
    );
    assert_eq!(texts(&fraction_base), strings(&["(", "a", "b", ")", "2"]));

    // Fraction bars structurally group numerator and denominator.
    let fraction_in_sum = layout(
        &bin(
            BinOp::Add,
            bin(BinOp::Div, ident("a"), ident("b")),
            ident("c"),
        ),
        &style,
    );
    assert_eq!(texts(&fraction_in_sum), strings(&["a", "b", "+", "c"]));
    match &fraction_in_sum {
        LayoutBox::Row(row) => {
            assert!(matches!(row.children[0], LayoutBox::Fraction(_)));
            assert_eq!(row.gap, Width(3.0));
        }
        other => panic!("expected Row, got {other:?}"),
    }
}

#[test]
fn fraction_geometry() {
    let style = LayoutStyle::default();
    let fraction = layout(&bin(BinOp::Div, num(1.0), num(2.0)), &style);
    match &fraction {
        LayoutBox::Fraction(node) => {
            assert_close(node.gap.0, 1.8, 1e-5);
            assert_close(node.rule_thickness.0, 0.72, 1e-5);
            assert_close(node.padding.0, 1.2, 1e-5);
        }
        other => panic!("expected Fraction, got {other:?}"),
    }
    assert_metrics(&fraction, 9.6, 28.32, 17.16);

    let wider_numerator = layout(&bin(BinOp::Div, ident("abc"), num(2.0)), &style);
    // 3 chars * 7.2 = 21.6 content width, plus 2 * 1.2 padding.
    assert_metrics(&wider_numerator, 24.0, 28.32, 17.16);

    let frac_in_sum = layout(
        &bin(
            BinOp::Add,
            bin(
                BinOp::Div,
                bin(BinOp::Add, ident("a"), ident("b")),
                ident("c"),
            ),
            num(1.0),
        ),
        &style,
    );
    assert_eq!(
        texts(&frac_in_sum),
        strings(&["a", "+", "b", "c", "+", "1"])
    );
    assert_invariants(&frac_in_sum);
}

#[test]
fn public_fraction_helper_matches_ast_layout() {
    let style = LayoutStyle::default();
    let numerator = layout(&num(1.0), &style);
    let denominator = layout(&num(2.0), &style);
    assert_eq!(
        layout_fraction(numerator, denominator, &style),
        layout(&bin(BinOp::Div, num(1.0), num(2.0)), &style)
    );
}

#[test]
fn power_and_script_geometry() {
    let style = LayoutStyle::default();
    let power = layout(&bin(BinOp::Pow, ident("x"), num(2.0)), &style);
    match &power {
        LayoutBox::Superscript(node) => {
            assert_close(node.shift.0, 4.8, 1e-5);
            let script_metrics = node.script.metrics();
            assert_close(script_metrics.width.0, 5.04, 1e-4);
            assert_close(script_metrics.height.0, 8.4, 1e-4);
            assert_close(script_metrics.baseline.0, 6.72, 1e-4);
            match &*node.script {
                LayoutBox::Text(text) => assert_eq!(text.font_size, 8.4),
                other => panic!("expected Text, got {other:?}"),
            }
        }
        other => panic!("expected Superscript, got {other:?}"),
    }
    assert_metrics(&power, 12.96, 13.92, 11.52);

    let script_style = LayoutStyle {
        font_size: style.font_size * style.script_scale,
        ..style.clone()
    };
    let base = layout(&ident("x"), &style);
    let script = layout(&num(2.0), &script_style);
    assert_eq!(layout_superscript(base, script, &style), power);

    let base = layout(&ident("x"), &style);
    let script = layout(&ident("i"), &style);
    let subscript = layout_subscript(base, script, &style);
    match &subscript {
        LayoutBox::Subscript(node) => {
            assert_close(node.shift.0, 2.4, 1e-5);
        }
        other => panic!("expected Subscript, got {other:?}"),
    }
    // Base ascent 9.6, descent 2.4; lowered script (shift 2.4) extends
    // descent to 2.4 + 2.4 = 4.8 while ascent stays 9.6.
    assert_metrics(&subscript, 14.88, 14.4, 9.6);

    let custom = LayoutStyle {
        font_size: 10.0,
        script_scale: 0.5,
        script_shift: 0.5,
        ..LayoutStyle::default()
    };
    let custom_power = layout(&bin(BinOp::Pow, ident("x"), num(2.0)), &custom);
    match &custom_power {
        LayoutBox::Superscript(node) => {
            assert_close(node.shift.0, 5.0, 1e-5);
            let script_metrics = node.script.metrics();
            assert_close(script_metrics.height.0, 5.0, 1e-4);
            match &*node.script {
                LayoutBox::Text(text) => assert_eq!(text.font_size, 5.0),
                other => panic!("expected Text, got {other:?}"),
            }
        }
        other => panic!("expected Superscript, got {other:?}"),
    }
}

#[test]
fn radical_geometry() {
    let style = LayoutStyle::default();
    let root = layout(&call("sqrt", vec![ident("x")]), &style);
    match &root {
        LayoutBox::Radical(node) => {
            assert!(node.index.is_none());
            assert_close(node.rule_thickness.0, 0.72, 1e-5);
            assert_close(node.clearance.0, 1.8, 1e-5);
            assert_close(node.sign_width.0, 8.4, 1e-5);
            assert_close(node.gap.0, 1.8, 1e-5);
        }
        other => panic!("expected Radical, got {other:?}"),
    }
    assert_metrics(&root, 17.4, 14.52, 12.12);
    assert_eq!(texts(&root), strings(&["x"]));

    let radicand = layout(&ident("x"), &style);
    assert_eq!(layout_radical(radicand, None, &style), root);

    let sum_root = layout(
        &call("sqrt", vec![bin(BinOp::Add, ident("a"), ident("b"))]),
        &style,
    );
    // Sign 8.4 + gap 1.8 + sum row 27.6 = 37.8.
    assert_metrics(&sum_root, 37.8, 14.52, 12.12);
    assert_eq!(texts(&sum_root), strings(&["a", "+", "b"]));

    let indexed = layout_radical(
        layout(&ident("x"), &style),
        Some(layout(&ident("10"), &style)),
        &style,
    );
    match &indexed {
        LayoutBox::Radical(node) => {
            assert!(node.index.is_some());
            assert_close(node.sign_width.0, 22.8, 1e-5);
        }
        other => panic!("expected Radical, got {other:?}"),
    }
    // Index width 14.4 + nominal sign 8.4 = 22.8. Total width is
    // 22.8 + 1.8 + 7.2 = 31.8; height grows from 14.52 to 24.0 to keep the
    // 12-point index inside the top edge.
    assert_metrics(&indexed, 31.8, 24.0, 21.6);
}

#[test]
fn calls_and_nested_calls() {
    let style = LayoutStyle::default();
    let sin_x = layout(&call("sin", vec![ident("x")]), &style);
    assert_eq!(texts(&sin_x), strings(&["sin", "(", "x", ")"]));
    // "sin" 21.6 + "(" 7.2 + "x" 7.2 + ")" 7.2 = 43.2.
    assert_metrics(&sin_x, 43.2, 12.0, 9.6);
    match &sin_x {
        LayoutBox::Row(row) => {
            assert_eq!(row.gap, Width::ZERO);
            assert_eq!(row.children.len(), 2);
            match &row.children[0] {
                LayoutBox::Text(text) => assert_eq!(text.style, TextStyle::NORMAL),
                other => panic!("expected Text, got {other:?}"),
            }
            match &row.children[1] {
                LayoutBox::Row(args) => {
                    assert_eq!(args.children.len(), 3);
                    let inner = match &args.children[1] {
                        LayoutBox::Row(inner) if inner.children.len() == 1 => &inner.children[0],
                        other => other,
                    };
                    match inner {
                        LayoutBox::Text(text) => assert_eq!(text.style, TextStyle::ITALIC),
                        other => panic!("expected Text, got {other:?}"),
                    }
                }
                other => panic!("expected delimited args Row, got {other:?}"),
            }
        }
        other => panic!("expected Row, got {other:?}"),
    }

    let nested = layout(
        &call(
            "sin",
            vec![call("sqrt", vec![call("cos", vec![ident("x")])])],
        ),
        &style,
    );
    assert_eq!(
        texts(&nested),
        strings(&["sin", "(", "cos", "(", "x", ")", ")"])
    );
    match &nested {
        LayoutBox::Row(row) => match &row.children[1] {
            LayoutBox::Row(args) => {
                let inner = match &args.children[1] {
                    LayoutBox::Row(inner) if inner.children.len() == 1 => &inner.children[0],
                    other => other,
                };
                assert!(matches!(inner, LayoutBox::Radical(_)));
            }
            other => panic!("expected delimited args Row, got {other:?}"),
        },
        other => panic!("expected Row, got {other:?}"),
    }
    assert_invariants(&nested);

    let multi = layout(&call("max", vec![num(1.0), num(2.0), num(3.0)]), &style);
    assert_eq!(
        texts(&multi),
        strings(&["max", "(", "1", ", ", "2", ", ", "3", ")"])
    );
    assert_invariants(&multi);

    let empty_call = layout(&call("f", vec![]), &style);
    assert_eq!(texts(&empty_call), strings(&["f", "(", ")"]));
    assert_metrics(&empty_call, 21.6, 12.0, 9.6);

    let malformed_sqrt = layout(&call("sqrt", vec![num(1.0), num(2.0)]), &style);
    assert_eq!(
        texts(&malformed_sqrt),
        strings(&["sqrt", "(", "1", ", ", "2", ")"])
    );
    let empty_sqrt = layout(&call("sqrt", vec![]), &style);
    assert_eq!(texts(&empty_sqrt), strings(&["sqrt", "(", ")"]));
}

#[test]
fn matrix_geometry_and_edge_cases() {
    let style = LayoutStyle::default();
    let cell = |value| layout(&num(value), &style);
    let rows = vec![vec![cell(1.0), cell(22.0)], vec![cell(333.0), cell(4.0)]];
    let matrix = layout_matrix(&rows, &style);
    match &matrix {
        LayoutBox::Matrix(node) => {
            assert_eq!(node.rows.len(), 2);
            assert_eq!(node.column_widths.len(), 2);
            assert_close(node.column_widths[0].0, 21.6, 1e-4);
            assert_close(node.column_widths[1].0, 14.4, 1e-4);
            assert_eq!(node.row_heights.len(), 2);
            assert_close(node.row_heights[0].0, 12.0, 1e-4);
            assert_close(node.row_heights[1].0, 12.0, 1e-4);
            assert_close(node.row_baselines[0].0, 9.6, 1e-4);
            assert_close(node.column_gap.0, 9.6, 1e-5);
            assert_close(node.row_gap.0, 0.75, 1e-5);
        }
        other => panic!("expected Matrix, got {other:?}"),
    }
    // Width: 21.6 + 14.4 + 9.6 = 45.6. Height: 12 + 12 + 0.75 = 24.75.
    // Baseline: 12.375 + (9.6 - 6), centring the grid on the math axis.
    assert_metrics(&matrix, 45.6, 24.75, 15.975);
    assert_invariants(&matrix);

    let jagged = vec![vec![cell(1.0), cell(22.0)], vec![cell(333.0)]];
    let jagged_matrix = layout_matrix(&jagged, &style);
    assert_metrics(&jagged_matrix, 45.6, 24.75, 15.975);
    match &jagged_matrix {
        LayoutBox::Matrix(node) => {
            assert_eq!(node.rows.len(), 2);
            assert_eq!(node.rows[1].len(), 1);
            assert_eq!(node.column_widths.len(), 2);
        }
        other => panic!("expected Matrix, got {other:?}"),
    }

    let empty = layout_matrix(&[], &style);
    match &empty {
        LayoutBox::Matrix(node) => {
            assert_eq!(node.metrics, Metrics::ZERO);
            assert!(node.rows.is_empty());
            assert!(node.column_widths.is_empty());
            assert!(node.row_heights.is_empty());
        }
        other => panic!("expected Matrix, got {other:?}"),
    }
    let empty_rows = layout_matrix(&[vec![], vec![]], &style);
    match &empty_rows {
        LayoutBox::Matrix(node) => {
            assert_eq!(node.metrics, Metrics::ZERO);
            assert!(node.column_widths.is_empty());
            assert!(node.row_heights.is_empty());
        }
        other => panic!("expected Matrix, got {other:?}"),
    }
    assert_invariants(&empty);
    assert_invariants(&empty_rows);

    let fraction_cell = layout(&bin(BinOp::Div, num(1.0), num(2.0)), &style);
    let tall = layout_matrix(&[vec![fraction_cell, cell(1.0)]], &style);
    match &tall {
        LayoutBox::Matrix(node) => {
            assert_close(node.row_heights[0].0, 28.32, 1e-4);
            assert_close(node.row_baselines[0].0, 17.16, 1e-4);
        }
        other => panic!("expected Matrix, got {other:?}"),
    }
    assert_metrics(&tall, 9.6 + 9.6 + 7.2, 28.32, 17.16);
    assert_invariants(&tall);
}

#[test]
fn style_scales_all_geometry() {
    let expr = bin(
        BinOp::Div,
        bin(
            BinOp::Add,
            ident("a"),
            bin(BinOp::Mul, ident("b"), ident("c")),
        ),
        bin(BinOp::Pow, ident("d"), num(2.0)),
    );
    let twelve = layout(&expr, &LayoutStyle::new(12.0));
    let twenty_four = layout(&expr, &LayoutStyle::new(24.0));
    assert_close(twenty_four.width().0, twelve.width().0 * 2.0, 1e-3);
    assert_close(twenty_four.height().0, twelve.height().0 * 2.0, 1e-3);
    assert_close(twenty_four.baseline().0, twelve.baseline().0 * 2.0, 1e-3);
    assert_invariants(&twelve);
    assert_invariants(&twenty_four);
}

#[test]
fn custom_style_ratios_drive_spacing() {
    let style = LayoutStyle {
        font_size: 10.0,
        operator_gap: 0.5,
        fraction_gap: 0.2,
        fraction_padding: 0.0,
        fraction_rule_thickness: 0.1,
        ..LayoutStyle::default()
    };
    let fraction = layout(&bin(BinOp::Div, num(1.0), num(2.0)), &style);
    // Num/den: 6 points wide, 10 tall, 8 baseline. Gap 2, rule 1, padding 0;
    // baseline a quarter em below the bar centre.
    assert_metrics(&fraction, 6.0, 25.0, 15.0);

    let sum = layout(&bin(BinOp::Add, ident("a"), ident("b")), &style);
    // Three 6-point runs plus two 5-point gaps; 10-point font height.
    assert_metrics(&sum, 28.0, 10.0, 8.0);
}

#[test]
fn invalid_or_extreme_style_values_never_panic() {
    let style = LayoutStyle {
        font_size: f32::NAN,
        script_scale: f32::INFINITY,
        operator_gap: -1.0,
        fraction_gap: f32::NAN,
        fraction_padding: f32::INFINITY,
        fraction_rule_thickness: -0.5,
        script_shift: f32::NAN,
        subscript_shift: -2.0,
        radical_gap: f32::NAN,
        radical_clearance: f32::INFINITY,
        radical_sign_width: -1.0,
        radical_rule_thickness: f32::NAN,
        matrix_column_gap: f32::NAN,
        matrix_row_gap: f32::INFINITY,
        italic_identifiers: true,
    };
    let expr = bin(
        BinOp::Div,
        bin(
            BinOp::Add,
            ident("a"),
            bin(BinOp::Pow, ident("b"), num(2.0)),
        ),
        call("sqrt", vec![num(4.0)]),
    );
    let result = layout(&expr, &style);
    assert_invariants(&result);
    assert_eq!(result.metrics(), Metrics::ZERO);

    let zero = LayoutStyle::new(0.0);
    let shaped = layout(&expr, &zero);
    assert_invariants(&shaped);
}

#[test]
fn deep_expressions_are_bounded() {
    let style = LayoutStyle::default();
    let mut expr = ident("x");
    for _ in 0..300 {
        expr = neg(expr);
    }
    let result = layout(&expr, &style);
    assert_invariants(&result);
    assert!(texts(&result).iter().any(|text| text == "…"));
}

struct WideShaper;

impl TextShaper for WideShaper {
    fn measure(&self, text: &str, font_size: f32, _style: TextStyle) -> Metrics {
        let chars = text.chars().count() as f32;
        Metrics::new(
            Width(chars * font_size),
            Height(font_size * 1.5),
            Baseline(font_size),
        )
    }
}

struct BrokenShaper;

impl TextShaper for BrokenShaper {
    fn measure(&self, _text: &str, _font_size: f32, _style: TextStyle) -> Metrics {
        Metrics::new(Width(f32::NAN), Height(-5.0), Baseline(f32::INFINITY))
    }
}

#[test]
fn custom_shaper_metrics_are_used_and_sanitized() {
    let style = LayoutStyle::default();
    let shaped = layout_with_shaper(&ident("ab"), &style, &WideShaper);
    assert_metrics(&shaped, 24.0, 18.0, 12.0);
    assert_invariants(&shaped);

    let broken = layout_with_shaper(&bin(BinOp::Div, num(1.0), num(2.0)), &style, &BrokenShaper);
    // Text metrics collapse to zero, but fraction padding, clearances and the
    // rule still contribute geometry.
    assert_metrics(&broken, 2.4, 4.32, 4.32);
    assert_invariants(&broken);
}

#[test]
fn matrix_with_mixed_metrics_has_consistent_baseline() {
    let style = LayoutStyle::default();
    let number = layout(&num(1.0), &style);
    let fraction = layout(&bin(BinOp::Div, num(1.0), num(2.0)), &style);
    let matrix = layout_matrix(&[vec![number, fraction.clone()], vec![fraction]], &style);
    let metrics = matrix.metrics();
    let LayoutBox::Matrix(node) = &matrix else {
        panic!("expected Matrix, got {matrix:?}");
    };
    let drop = (0..2)
        .map(|row| node.row_baselines[row].0 - node.row_heights[row].0 / 2.0)
        .sum::<f32>()
        / 2.0;
    assert!(drop > 0.0);
    assert_close(metrics.baseline.0, metrics.height.0 / 2.0 + drop, 1e-4);
    assert_invariants(&matrix);
}

// Compile-time checks that the public metric newtypes expose their point values.
#[test]
fn metric_newtypes_are_public_points() {
    let width = Width::new(1.5);
    let height = Height::new(2.5);
    let baseline = Baseline::new(1.25);
    assert_eq!(width.as_f32(), 1.5);
    assert_eq!(height.as_f32(), 2.5);
    assert_eq!(baseline.as_f32(), 1.25);
    let metrics = Metrics::new(width, height, baseline);
    assert_eq!(metrics.ascent(), 1.25);
    assert_eq!(metrics.descent(), 1.25);
    assert_eq!(Width::ZERO.as_f32(), 0.0);
    assert_eq!(Height::ZERO.as_f32(), 0.0);
    assert_eq!(Baseline::ZERO.as_f32(), 0.0);
}

#[test]
fn new_ast_variants_fall_back_to_linear_text_boxes() {
    let style = LayoutStyle::default();
    let cases = [
        (Expr::Bool(true), "true"),
        (Expr::String("hi".to_string()), "\"hi\""),
        (
            Expr::AffineQuantity {
                value: 20.0,
                unit: "°C".to_string(),
            },
            "20 °C",
        ),
        (Expr::Not(std::boxed::Box::new(Expr::Bool(false))), "!false"),
        (
            Expr::Compare {
                op: CompareOp::Le,
                lhs: std::boxed::Box::new(ident("x")),
                rhs: std::boxed::Box::new(num(2.0)),
            },
            "(x <= 2)",
        ),
        (
            Expr::Logical {
                op: LogicalOp::Or,
                lhs: std::boxed::Box::new(Expr::Bool(true)),
                rhs: std::boxed::Box::new(Expr::Bool(false)),
            },
            "(true || false)",
        ),
        (Expr::Vector(vec![num(1.0), num(2.0)]), "[1, 2]"),
        (
            Expr::Matrix {
                rows: 2,
                cols: 2,
                data: vec![num(1.0), num(2.0), num(3.0), num(4.0)],
            },
            "[1, 2; 3, 4]",
        ),
        (
            Expr::Range {
                start: std::boxed::Box::new(num(0.0)),
                next: Some(std::boxed::Box::new(num(2.0))),
                end: std::boxed::Box::new(num(10.0)),
            },
            "0, 2 .. 10",
        ),
        (
            Expr::Index {
                target: std::boxed::Box::new(ident("A")),
                indices: vec![num(0.0), num(1.0)],
            },
            "A[0, 1]",
        ),
    ];
    for (expr, expected) in cases {
        let laid_out = layout(&expr, &style);
        assert_invariants(&laid_out);
        assert!(
            matches!(laid_out, LayoutBox::Text(_)),
            "expected text fallback for {expected}"
        );
        assert_eq!(texts(&laid_out), vec![expected.to_string()]);
        assert_eq!(to_text(&expr), expected);
    }

    // Fallback nodes inside arithmetic still parenthesize correctly.
    let neg_range = neg(Expr::Range {
        start: std::boxed::Box::new(num(0.0)),
        next: None,
        end: std::boxed::Box::new(num(10.0)),
    });
    let laid_out = layout(&neg_range, &style);
    assert_invariants(&laid_out);
    assert_eq!(
        texts(&laid_out),
        vec![
            "−".to_string(),
            "(".to_string(),
            "0..10".to_string(),
            ")".to_string()
        ]
    );

    let scaled_vector = bin(BinOp::Mul, Expr::Vector(vec![num(1.0), num(2.0)]), num(3.0));
    let laid_out = layout(&scaled_vector, &style);
    assert_invariants(&laid_out);
    assert_eq!(
        texts(&laid_out),
        vec!["[1, 2]".to_string(), "·".to_string(), "3".to_string()]
    );
}
