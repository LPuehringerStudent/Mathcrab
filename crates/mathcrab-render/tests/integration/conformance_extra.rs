//! TP-05 conformance test suite for `mathcrab-render`.
//!
//! Covers `docs/specs/render-layout.md` and `docs/typesetting.md` beyond the
//! baseline tests in `tests/layout.rs` and `src/lib.rs`:
//! - public geometry/style/shaper contracts and defaults;
//! - exhaustive `Expr` and `Statement` mapping and `to_text` shapes;
//! - full two-direction precedence and parenthesization matrix;
//! - geometry boundary formulas for every composite node;
//! - exact `MAX_LAYOUT_DEPTH` boundary checks across diverse deep AST shapes;
//! - custom shaper call inspection and per-component clamping;
//! - determinism and recursive uniform font-size scaling.

use std::cell::RefCell;

use mathcrab_core::{BinOp, CompareOp, Expr, LogicalOp, Statement};
use mathcrab_render::{
    Baseline, DeterministicShaper, Height, LayoutBox, LayoutStyle, MAX_LAYOUT_DEPTH, Metrics,
    RenderText, Row, Text, TextShaper, TextStyle, Width, layout, layout_fraction, layout_matrix,
    layout_radical, layout_subscript, layout_superscript, layout_with_shaper, to_text,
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

fn not(expr: Expr) -> Expr {
    Expr::Not(std::boxed::Box::new(expr))
}

fn bin(op: BinOp, lhs: Expr, rhs: Expr) -> Expr {
    Expr::Binary {
        op,
        lhs: std::boxed::Box::new(lhs),
        rhs: std::boxed::Box::new(rhs),
    }
}

fn cmp(op: CompareOp, lhs: Expr, rhs: Expr) -> Expr {
    Expr::Compare {
        op,
        lhs: std::boxed::Box::new(lhs),
        rhs: std::boxed::Box::new(rhs),
    }
}

fn logical(op: LogicalOp, lhs: Expr, rhs: Expr) -> Expr {
    Expr::Logical {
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

fn affine(value: f64, unit: &str) -> Expr {
    Expr::AffineQuantity {
        value,
        unit: unit.to_string(),
    }
}

fn range(start: Expr, next: Option<Expr>, end: Expr) -> Expr {
    Expr::Range {
        start: std::boxed::Box::new(start),
        next: next.map(std::boxed::Box::new),
        end: std::boxed::Box::new(end),
    }
}

fn index(target: Expr, indices: Vec<Expr>) -> Expr {
    Expr::Index {
        target: std::boxed::Box::new(target),
        indices,
    }
}

fn assert_close(actual: f32, expected: f32, tolerance: f32) {
    assert!(
        (actual - expected).abs() <= tolerance,
        "expected {expected}, got {actual} (diff {}, tol {tolerance})",
        (actual - expected).abs()
    );
}

fn assert_metrics(node: &LayoutBox, width: f32, height: f32, baseline: f32) {
    let m = node.metrics();
    assert_close(m.width.0, width, 1e-4);
    assert_close(m.height.0, height, 1e-4);
    assert_close(m.baseline.0, baseline, 1e-4);
}

fn assert_invariants(node: &LayoutBox) {
    let m = node.metrics();
    assert!(
        m.width.0.is_finite() && m.width.0 >= 0.0,
        "invalid width: {:?}",
        m.width
    );
    assert!(
        m.height.0.is_finite() && m.height.0 >= 0.0,
        "invalid height: {:?}",
        m.height
    );
    assert!(
        m.baseline.0.is_finite() && m.baseline.0 >= 0.0,
        "invalid baseline: {:?}",
        m.baseline
    );
    assert!(
        m.baseline.0 <= m.height.0 + 1e-4,
        "baseline {:?} exceeds height {:?}",
        m.baseline,
        m.height
    );
    assert_eq!(node.width(), m.width);
    assert_eq!(node.height(), m.height);
    assert_eq!(node.baseline(), m.baseline);

    match node {
        LayoutBox::Text(text) => {
            assert!(
                text.font_size.is_finite() && text.font_size >= 0.0,
                "invalid font_size: {}",
                text.font_size
            );
            assert_eq!(text.source, None);
        }
        LayoutBox::Row(row) => {
            assert!(row.gap.0.is_finite() && row.gap.0 >= 0.0);
            for child in &row.children {
                assert_invariants(child);
            }
        }
        LayoutBox::Fraction(frac) => {
            assert!(frac.gap.0.is_finite() && frac.gap.0 >= 0.0);
            assert!(frac.rule_thickness.0.is_finite() && frac.rule_thickness.0 >= 0.0);
            assert!(frac.padding.0.is_finite() && frac.padding.0 >= 0.0);
            assert_invariants(&frac.numerator);
            assert_invariants(&frac.denominator);
        }
        LayoutBox::Superscript(sup) => {
            assert!(sup.shift.0.is_finite() && sup.shift.0 >= 0.0);
            assert_invariants(&sup.base);
            assert_invariants(&sup.script);
        }
        LayoutBox::Subscript(sub) => {
            assert!(sub.shift.0.is_finite() && sub.shift.0 >= 0.0);
            assert_invariants(&sub.base);
            assert_invariants(&sub.script);
        }
        LayoutBox::Radical(rad) => {
            assert!(rad.rule_thickness.0.is_finite() && rad.rule_thickness.0 >= 0.0);
            assert!(rad.clearance.0.is_finite() && rad.clearance.0 >= 0.0);
            assert!(rad.sign_width.0.is_finite() && rad.sign_width.0 >= 0.0);
            assert!(rad.gap.0.is_finite() && rad.gap.0 >= 0.0);
            assert_invariants(&rad.radicand);
            if let Some(idx) = &rad.index {
                assert_invariants(idx);
            }
        }
        LayoutBox::Matrix(mat) => {
            assert!(mat.column_gap.0.is_finite() && mat.column_gap.0 >= 0.0);
            assert!(mat.row_gap.0.is_finite() && mat.row_gap.0 >= 0.0);
            assert_eq!(mat.row_heights.len(), mat.row_baselines.len());
            for w in &mat.column_widths {
                assert!(w.0.is_finite() && w.0 >= 0.0);
            }
            for h in &mat.row_heights {
                assert!(h.0.is_finite() && h.0 >= 0.0);
            }
            for b in &mat.row_baselines {
                assert!(b.0.is_finite() && b.0 >= 0.0);
            }
            for row in &mat.rows {
                for cell in row {
                    assert_invariants(cell);
                }
            }
        }
        _ => {}
    }
}

fn collect_texts(node: &LayoutBox, out: &mut Vec<String>) {
    match node {
        LayoutBox::Text(text) => out.push(text.text.to_string()),
        LayoutBox::Row(row) => {
            for child in &row.children {
                collect_texts(child, out);
            }
        }
        LayoutBox::Fraction(frac) => {
            collect_texts(&frac.numerator, out);
            collect_texts(&frac.denominator, out);
        }
        LayoutBox::Superscript(sup) => {
            collect_texts(&sup.base, out);
            collect_texts(&sup.script, out);
        }
        LayoutBox::Subscript(sub) => {
            collect_texts(&sub.base, out);
            collect_texts(&sub.script, out);
        }
        LayoutBox::Radical(rad) => {
            if let Some(idx) = &rad.index {
                collect_texts(idx, out);
            }
            collect_texts(&rad.radicand, out);
        }
        LayoutBox::Matrix(mat) => {
            for row in &mat.rows {
                for cell in row {
                    collect_texts(cell, out);
                }
            }
        }
        _ => {}
    }
}

fn texts(node: &LayoutBox) -> Vec<String> {
    let mut out = Vec::new();
    collect_texts(node, &mut out);
    out
}

fn is_paren_row(node: &LayoutBox) -> bool {
    let LayoutBox::Row(row) = node else {
        return false;
    };
    if row.gap != Width::ZERO || row.children.len() != 3 {
        return false;
    }
    matches!(
            (&row.children[0], &row.children[2]),
            (
                LayoutBox::Text(Text {
    label: None,
                    text: open,
                    style: TextStyle::NORMAL,
                    source: None,
                    ..
                }),
                LayoutBox::Text(Text {
    label: None,
                    text: close,
                    style: TextStyle::NORMAL,
                    source: None,
                    ..
                }),
            ) if open == "(" && close == ")"
        )
}

fn make_box(width: f32, height: f32, baseline: f32) -> LayoutBox {
    LayoutBox::Text(Text {
        label: None,
        metrics: Metrics::new(Width(width), Height(height), Baseline(baseline)),
        text: "box".into(),
        font_size: height.max(0.0),
        style: TextStyle::NORMAL,
        muted: false,
        rotation_deg: 0.0,
        source: None,
    })
}

fn assert_scaled_tree(base: &LayoutBox, scaled: &LayoutBox, factor: f32, tol: f32) {
    let bm = base.metrics();
    let sm = scaled.metrics();
    assert_close(sm.width.0, bm.width.0 * factor, tol);
    assert_close(sm.height.0, bm.height.0 * factor, tol);
    assert_close(sm.baseline.0, bm.baseline.0 * factor, tol);

    match (base, scaled) {
        (LayoutBox::Text(a), LayoutBox::Text(b)) => {
            assert_eq!(a.text, b.text);
            assert_eq!(a.style, b.style);
            assert_eq!(a.source, b.source);
            assert_close(b.font_size, a.font_size * factor, tol);
        }
        (LayoutBox::Row(a), LayoutBox::Row(b)) => {
            assert_close(b.gap.0, a.gap.0 * factor, tol);
            assert_eq!(a.children.len(), b.children.len());
            for (ca, cb) in a.children.iter().zip(&b.children) {
                assert_scaled_tree(ca, cb, factor, tol);
            }
        }
        (LayoutBox::Fraction(a), LayoutBox::Fraction(b)) => {
            assert_close(b.gap.0, a.gap.0 * factor, tol);
            assert_close(b.rule_thickness.0, a.rule_thickness.0 * factor, tol);
            assert_close(b.padding.0, a.padding.0 * factor, tol);
            assert_scaled_tree(&a.numerator, &b.numerator, factor, tol);
            assert_scaled_tree(&a.denominator, &b.denominator, factor, tol);
        }
        (LayoutBox::Superscript(a), LayoutBox::Superscript(b)) => {
            assert_close(b.shift.0, a.shift.0 * factor, tol);
            assert_scaled_tree(&a.base, &b.base, factor, tol);
            assert_scaled_tree(&a.script, &b.script, factor, tol);
        }
        (LayoutBox::Subscript(a), LayoutBox::Subscript(b)) => {
            assert_close(b.shift.0, a.shift.0 * factor, tol);
            assert_scaled_tree(&a.base, &b.base, factor, tol);
            assert_scaled_tree(&a.script, &b.script, factor, tol);
        }
        (LayoutBox::Radical(a), LayoutBox::Radical(b)) => {
            assert_close(b.rule_thickness.0, a.rule_thickness.0 * factor, tol);
            assert_close(b.clearance.0, a.clearance.0 * factor, tol);
            assert_close(b.sign_width.0, a.sign_width.0 * factor, tol);
            assert_close(b.gap.0, a.gap.0 * factor, tol);
            assert_scaled_tree(&a.radicand, &b.radicand, factor, tol);
            match (&a.index, &b.index) {
                (Some(ia), Some(ib)) => assert_scaled_tree(ia, ib, factor, tol),
                (None, None) => {}
                other => panic!("mismatched radical index: {other:?}"),
            }
        }
        (LayoutBox::Matrix(a), LayoutBox::Matrix(b)) => {
            assert_close(b.column_gap.0, a.column_gap.0 * factor, tol);
            assert_close(b.row_gap.0, a.row_gap.0 * factor, tol);
            assert_eq!(a.column_widths.len(), b.column_widths.len());
            for (wa, wb) in a.column_widths.iter().zip(&b.column_widths) {
                assert_close(wb.0, wa.0 * factor, tol);
            }
            assert_eq!(a.row_heights.len(), b.row_heights.len());
            for (ha, hb) in a.row_heights.iter().zip(&b.row_heights) {
                assert_close(hb.0, ha.0 * factor, tol);
            }
            assert_eq!(a.row_baselines.len(), b.row_baselines.len());
            for (ba, bb) in a.row_baselines.iter().zip(&b.row_baselines) {
                assert_close(bb.0, ba.0 * factor, tol);
            }
            assert_eq!(a.rows.len(), b.rows.len());
            for (ra, rb) in a.rows.iter().zip(&b.rows) {
                assert_eq!(ra.len(), rb.len());
                for (ca, cb) in ra.iter().zip(rb) {
                    assert_scaled_tree(ca, cb, factor, tol);
                }
            }
        }
        (a, b) => panic!("mismatched layout box variants: {a:?} vs {b:?}"),
    }
}

// ---------------------------------------------------------------------------
// 1. Public contracts, geometry newtypes, style defaults & DeterministicShaper
// ---------------------------------------------------------------------------

#[test]
fn geometry_newtypes_display_ordering_defaults_and_descent_clamp() {
    assert_eq!(Width::default(), Width::ZERO);
    assert_eq!(Height::default(), Height::ZERO);
    assert_eq!(Baseline::default(), Baseline::ZERO);
    assert_eq!(Metrics::default(), Metrics::ZERO);

    assert_eq!(format!("{}", Width::new(7.5)), "7.5pt");
    assert_eq!(format!("{}", Height::new(12.0)), "12pt");
    assert_eq!(format!("{}", Baseline::new(9.6)), "9.6pt");

    assert!(Width::new(1.0) < Width::new(2.0));
    assert!(Height::new(3.0) <= Height::new(3.0));
    assert!(Baseline::new(5.0) > Baseline::new(4.0));

    // When a manually constructed Metrics has baseline > height, descent clamps to 0.
    let inverted = Metrics::new(Width(4.0), Height(5.0), Baseline(9.0));
    assert_eq!(inverted.ascent(), 9.0);
    assert_eq!(inverted.descent(), 0.0);
}

#[test]
fn layout_style_defaults_and_with_font_size_preserve_contract() {
    let style = LayoutStyle::default();
    assert_eq!(style.font_size, 12.0);
    assert_eq!(style.script_scale, 0.7);
    assert_eq!(style.operator_gap, 0.25);
    assert_eq!(style.fraction_gap, 0.15);
    assert_eq!(style.fraction_padding, 0.1);
    assert_eq!(style.fraction_rule_thickness, 0.06);
    assert_eq!(style.script_shift, 0.4);
    assert_eq!(style.subscript_shift, 0.2);
    assert_eq!(style.radical_gap, 0.15);
    assert_eq!(style.radical_clearance, 0.15);
    assert_eq!(style.radical_sign_width, 0.7);
    assert_eq!(style.radical_rule_thickness, 0.06);
    assert_eq!(style.matrix_column_gap, 0.8);
    assert_eq!(style.matrix_row_gap, 0.0625);
    assert!(style.italic_identifiers);

    assert_eq!(LayoutStyle::new(12.0), style);
    assert_eq!(
        LayoutStyle::default().with_font_size(18.0),
        LayoutStyle::new(18.0)
    );

    let custom = LayoutStyle {
        font_size: 10.0,
        operator_gap: 0.5,
        italic_identifiers: false,
        ..LayoutStyle::default()
    };
    let resized = custom.clone().with_font_size(25.0);
    assert_eq!(resized.font_size, 25.0);
    assert_eq!(resized.operator_gap, 0.5);
    assert!(!resized.italic_identifiers);
}

#[test]
fn deterministic_shaper_defaults_unicode_empty_custom_ratios_and_sanitization() {
    let shaper = DeterministicShaper::default();
    assert_eq!(shaper.advance_ratio, 0.6);
    assert_eq!(shaper.ascent_ratio, 0.8);
    assert_eq!(shaper.descent_ratio, 0.2);

    // Empty string: zero width, full line height and baseline.
    let empty = shaper.measure("", 10.0, TextStyle::NORMAL);
    assert_close(empty.width.0, 0.0, 1e-6);
    assert_close(empty.height.0, 10.0, 1e-6);
    assert_close(empty.baseline.0, 8.0, 1e-6);

    // Multi-byte Unicode scalar values: count chars, not UTF-8 bytes.
    // "α°−·🦀" has 5 Unicode scalar values and 13 UTF-8 bytes.
    let unicode = "α°−·🦀";
    assert_eq!(unicode.chars().count(), 5);
    assert_eq!(unicode.len(), 13);
    let m = shaper.measure(unicode, 10.0, TextStyle::NORMAL);
    assert_close(m.width.0, 30.0, 1e-5);
    assert_close(m.height.0, 10.0, 1e-5);
    assert_close(m.baseline.0, 8.0, 1e-5);

    // Combining character sequence is two Unicode scalar values (`e` + U+0301).
    let combining = "e\u{0301}";
    assert_eq!(combining.chars().count(), 2);
    let cm = shaper.measure(combining, 10.0, TextStyle::NORMAL);
    assert_close(cm.width.0, 12.0, 1e-5);

    // Style flags do not affect DeterministicShaper metrics.
    let bold_italic = TextStyle {
        italic: true,
        bold: true,
    };
    assert_eq!(
        shaper.measure("xyz", 12.0, TextStyle::NORMAL),
        shaper.measure("xyz", 12.0, TextStyle::ITALIC)
    );
    assert_eq!(
        shaper.measure("xyz", 12.0, TextStyle::NORMAL),
        shaper.measure("xyz", 12.0, bold_italic)
    );

    // Custom positive ratios.
    let custom = DeterministicShaper {
        advance_ratio: 0.5,
        ascent_ratio: 0.75,
        descent_ratio: 0.25,
    };
    let custom_m = custom.measure("abcd", 20.0, TextStyle::NORMAL);
    assert_close(custom_m.width.0, 40.0, 1e-5);
    assert_close(custom_m.height.0, 20.0, 1e-5);
    assert_close(custom_m.baseline.0, 15.0, 1e-5);

    // Negative / non-finite font sizes collapse to zero metrics.
    for bad_size in [-5.0, f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        assert_eq!(
            shaper.measure("abc", bad_size, TextStyle::NORMAL),
            Metrics::ZERO
        );
    }

    // Negative / non-finite ratios sanitize individually to zero.
    let broken_ratios = DeterministicShaper {
        advance_ratio: -0.5,
        ascent_ratio: f32::NAN,
        descent_ratio: f32::INFINITY,
    };
    assert_eq!(
        broken_ratios.measure("abc", 12.0, TextStyle::NORMAL),
        Metrics::ZERO
    );

    let partial_ratios = DeterministicShaper {
        advance_ratio: f32::NAN,
        ascent_ratio: 0.5,
        descent_ratio: -0.2,
    };
    let pm = partial_ratios.measure("abc", 10.0, TextStyle::NORMAL);
    assert_close(pm.width.0, 0.0, 1e-6);
    assert_close(pm.height.0, 5.0, 1e-6);
    assert_close(pm.baseline.0, 5.0, 1e-6);
}

#[test]
fn layout_box_accessors_match_metrics_for_all_seven_variants() {
    let style = LayoutStyle::default();
    let text = layout(&ident("x"), &style);
    let row = layout(&bin(BinOp::Add, ident("a"), ident("b")), &style);
    let frac = layout(&bin(BinOp::Div, num(1.0), num(2.0)), &style);
    let sup = layout(&bin(BinOp::Pow, ident("x"), num(2.0)), &style);
    let sub = layout_subscript(
        layout(&ident("x"), &style),
        layout(&num(1.0), &style),
        &style,
    );
    let rad = layout(&call("sqrt", vec![ident("x")]), &style);
    let mat = layout_matrix(&[vec![layout(&num(1.0), &style)]], &style);

    assert!(matches!(text, LayoutBox::Text(_)));
    assert!(matches!(row, LayoutBox::Row(_)));
    assert!(matches!(frac, LayoutBox::Fraction(_)));
    assert!(matches!(sup, LayoutBox::Superscript(_)));
    assert!(matches!(sub, LayoutBox::Subscript(_)));
    assert!(matches!(rad, LayoutBox::Radical(_)));
    assert!(matches!(mat, LayoutBox::Matrix(_)));

    for node in [text, row, frac, sup, sub, rad, mat] {
        assert_invariants(&node);
    }
}

// ---------------------------------------------------------------------------
// 2. Exhaustive Expr variant mapping & edge combinations
// ---------------------------------------------------------------------------

#[test]
fn every_expr_variant_maps_to_documented_box_type_and_satisfies_invariants() {
    let style = LayoutStyle::default();

    // Number edge values (including decimal, negative, large, and non-finite manual AST values).
    for (value, expected) in [
        (0.0, "0"),
        (3.25, "3.25"),
        (-5.5, "-5.5"),
        (1e20, "100000000000000000000"),
        (f64::NAN, "NaN"),
        (f64::INFINITY, "inf"),
        (f64::NEG_INFINITY, "-inf"),
    ] {
        let b = layout(&num(value), &style);
        assert_invariants(&b);
        match b {
            LayoutBox::Text(t) => {
                assert_eq!(t.text, expected);
                assert_eq!(t.style, TextStyle::NORMAL);
                assert_eq!(t.source, None);
            }
            other => panic!("expected Text for Number({value}), got {other:?}"),
        }
    }

    // Ident edge values (including empty and Unicode).
    for name in ["", "x", "°C", "αβγ"] {
        let b = layout(&ident(name), &style);
        assert_invariants(&b);
        match b {
            LayoutBox::Text(t) => {
                assert_eq!(t.text, name);
                assert_eq!(t.style, TextStyle::ITALIC);
                assert_eq!(t.source, None);
            }
            other => panic!("expected Text for Ident({name:?}), got {other:?}"),
        }
    }
    // An identifier with an underscore suffix renders as a true subscript.
    let subscript = layout(&ident("θ_1"), &style);
    assert_invariants(&subscript);
    match subscript {
        LayoutBox::Subscript(sub) => {
            assert!(matches!(sub.base.as_ref(), LayoutBox::Text(t) if t.text == "θ"));
            assert!(matches!(sub.script.as_ref(), LayoutBox::Text(t) if t.text == "1"));
        }
        other => panic!("expected Subscript for Ident(\"θ_1\"), got {other:?}"),
    }

    // Neg -> Row(["−", operand]) with zero gap.
    let neg_box = layout(&neg(num(5.0)), &style);
    assert_invariants(&neg_box);
    match &neg_box {
        LayoutBox::Row(r) => {
            assert_eq!(r.gap, Width::ZERO);
            assert_eq!(r.children.len(), 2);
            match &r.children[0] {
                LayoutBox::Text(t) => {
                    assert_eq!(t.text, "−");
                    assert_eq!(t.style, TextStyle::NORMAL);
                }
                other => panic!("expected Text(\"−\"), got {other:?}"),
            }
        }
        other => panic!("expected Row for Neg, got {other:?}"),
    }

    // Binary Add/Sub/Mul -> Row with operator_gap and documented glyph.
    for (op, glyph) in [(BinOp::Add, "+"), (BinOp::Sub, "−"), (BinOp::Mul, "·")] {
        let b = layout(&bin(op, ident("a"), ident("b")), &style);
        assert_invariants(&b);
        match &b {
            LayoutBox::Row(r) => {
                assert_close(r.gap.0, 3.0, 1e-5);
                assert_eq!(r.children.len(), 3);
                match &r.children[1] {
                    LayoutBox::Text(t) => {
                        assert_eq!(t.text, glyph);
                        // The multiplication dot is heavy, as in Prime.
                        assert_eq!(t.style.bold, op == BinOp::Mul);
                        assert!(!t.style.italic);
                    }
                    other => panic!("expected operator Text({glyph:?}), got {other:?}"),
                }
            }
            other => panic!("expected Row for {op:?}, got {other:?}"),
        }
    }

    // Binary Div -> Fraction; Binary Pow -> Superscript; sqrt(x) -> Radical.
    let div_box = layout(&bin(BinOp::Div, ident("a"), ident("b")), &style);
    assert_invariants(&div_box);
    assert!(matches!(div_box, LayoutBox::Fraction(_)));

    let pow_box = layout(&bin(BinOp::Pow, ident("a"), ident("b")), &style);
    assert_invariants(&pow_box);
    assert!(matches!(pow_box, LayoutBox::Superscript(_)));

    let sqrt_box = layout(&call("sqrt", vec![ident("x")]), &style);
    assert_invariants(&sqrt_box);
    assert!(matches!(sqrt_box, LayoutBox::Radical(_)));

    // All newer AST variants fall back to a single upright Text(to_text(expr)) box.
    let fallback_cases: Vec<(Expr, &str)> = vec![
        (Expr::Bool(false), "false"),
        (Expr::Bool(true), "true"),
        (Expr::String(String::new()), "\"\""),
        (
            Expr::String("line1\n\t\"quote\"\\°C".to_string()),
            "\"line1\\n\\t\\\"quote\\\"\\\\°C\"",
        ),
        (affine(-40.0, "degF"), "-40 degF"),
        (affine(20.5, "°C"), "20.5 °C"),
        (not(ident("flag")), "!flag"),
        (not(not(Expr::Bool(true))), "!!true"),
        (cmp(CompareOp::Eq, ident("a"), ident("b")), "(a == b)"),
        (cmp(CompareOp::Ne, ident("a"), ident("b")), "(a != b)"),
        (cmp(CompareOp::Lt, ident("a"), ident("b")), "(a < b)"),
        (cmp(CompareOp::Le, ident("a"), ident("b")), "(a <= b)"),
        (cmp(CompareOp::Gt, ident("a"), ident("b")), "(a > b)"),
        (cmp(CompareOp::Ge, ident("a"), ident("b")), "(a >= b)"),
        (logical(LogicalOp::And, ident("p"), ident("q")), "(p && q)"),
        (logical(LogicalOp::Or, ident("p"), ident("q")), "(p || q)"),
        (Expr::Vector(vec![]), "[]"),
        (Expr::Vector(vec![num(1.0)]), "[1]"),
        (
            Expr::Matrix {
                rows: 1,
                cols: 1,
                data: vec![num(9.0)],
            },
            "[9]",
        ),
        (
            Expr::Matrix {
                rows: 2,
                cols: 3,
                data: vec![num(1.0), num(2.0), num(3.0), num(4.0), num(5.0), num(6.0)],
            },
            "[1, 2, 3; 4, 5, 6]",
        ),
        // Malformed manual AST matrices must never panic (zero dims, mismatch, overflow).
        (
            Expr::Matrix {
                rows: 0,
                cols: 2,
                data: vec![],
            },
            "[]",
        ),
        (
            Expr::Matrix {
                rows: 2,
                cols: 0,
                data: vec![num(1.0)],
            },
            "[1]",
        ),
        (
            Expr::Matrix {
                rows: usize::MAX,
                cols: 2,
                data: vec![num(1.0), num(2.0)],
            },
            "[1, 2]",
        ),
        (range(num(1.0), None, num(5.0)), "1..5"),
        (
            range(
                bin(BinOp::Add, ident("a"), num(1.0)),
                Some(bin(BinOp::Add, ident("a"), num(2.0))),
                ident("n"),
            ),
            "(a + 1), (a + 2) .. n",
        ),
        (index(ident("v"), vec![]), "v[]"),
        (index(ident("v"), vec![num(0.0)]), "v[0]"),
        (
            index(index(ident("A"), vec![num(0.0)]), vec![num(1.0)]),
            "A[0][1]",
        ),
    ];

    for (expr, expected) in fallback_cases {
        let b = layout(&expr, &style);
        assert_invariants(&b);
        match b {
            LayoutBox::Text(t) => {
                assert_eq!(t.text, expected, "fallback text mismatch for {expr:?}");
                assert_eq!(t.style, TextStyle::NORMAL);
                assert_eq!(t.font_size, style.font_size);
                assert_eq!(t.source, None);
            }
            other => panic!("expected Text fallback for {expr:?}, got {other:?}"),
        }
    }
}

#[test]
fn sqrt_special_case_requires_exact_lowercase_name_and_single_arg() {
    let style = LayoutStyle::default();

    assert!(matches!(
        layout(&call("sqrt", vec![ident("x")]), &style),
        LayoutBox::Radical(_)
    ));

    // Wrong case or wrong arity stays an ordinary Call Row; only the exact
    // built-in name is upright.
    for non_radical in [
        call("SQRT", vec![ident("x")]),
        call("Sqrt", vec![ident("x")]),
        call("sqrt", vec![]),
        call("sqrt", vec![ident("x"), num(2.0)]),
        call("sqrt", vec![ident("x"), num(2.0), num(3.0)]),
    ] {
        let laid = layout(&non_radical, &style);
        assert_invariants(&laid);
        match &laid {
            LayoutBox::Row(row) => {
                assert_eq!(row.gap, Width::ZERO);
                assert!(matches!(
                    &row.children[0],
                    LayoutBox::Text(Text { text, style, .. })
                        if style.italic == (text != "sqrt") && !style.bold
                ));
            }
            other => panic!("expected call Row for {non_radical:?}, got {other:?}"),
        }
    }
}

#[test]
fn italic_identifiers_affects_only_ident_nodes() {
    let expr = bin(
        BinOp::Add,
        call("sin", vec![ident("x"), num(2.0)]),
        Expr::Vector(vec![ident("y")]),
    );

    fn collect_styled(node: &LayoutBox, out: &mut Vec<(String, TextStyle)>) {
        match node {
            LayoutBox::Text(t) => out.push((t.text.to_string(), t.style)),
            LayoutBox::Row(r) => {
                for c in &r.children {
                    collect_styled(c, out);
                }
            }
            LayoutBox::Fraction(f) => {
                collect_styled(&f.numerator, out);
                collect_styled(&f.denominator, out);
            }
            LayoutBox::Superscript(s) => {
                collect_styled(&s.base, out);
                collect_styled(&s.script, out);
            }
            LayoutBox::Subscript(s) => {
                collect_styled(&s.base, out);
                collect_styled(&s.script, out);
            }
            LayoutBox::Radical(r) => {
                if let Some(i) = &r.index {
                    collect_styled(i, out);
                }
                collect_styled(&r.radicand, out);
            }
            LayoutBox::Matrix(m) => {
                for row in &m.rows {
                    for cell in row {
                        collect_styled(cell, out);
                    }
                }
            }
            _ => {}
        }
    }

    let mut italic_runs = Vec::new();
    collect_styled(&layout(&expr, &LayoutStyle::default()), &mut italic_runs);
    assert_eq!(
        italic_runs,
        vec![
            ("sin".into(), TextStyle::NORMAL),
            ("(".into(), TextStyle::NORMAL),
            ("x".into(), TextStyle::ITALIC),
            (", ".into(), TextStyle::NORMAL),
            ("2".into(), TextStyle::NORMAL),
            (")".into(), TextStyle::NORMAL),
            ("+".into(), TextStyle::NORMAL),
            ("[y]".into(), TextStyle::NORMAL),
        ]
    );

    let upright_style = LayoutStyle {
        italic_identifiers: false,
        ..LayoutStyle::default()
    };
    let mut upright_runs = Vec::new();
    collect_styled(&layout(&expr, &upright_style), &mut upright_runs);
    assert!(upright_runs.iter().all(|(_, s)| *s == TextStyle::NORMAL));
}

// ---------------------------------------------------------------------------
// 3. Full two-direction precedence and parenthesization matrix
// ---------------------------------------------------------------------------

#[test]
fn precedence_matrix_add_both_sides() {
    let style = LayoutStyle::default();
    let sample_cmp = cmp(CompareOp::Lt, ident("p"), ident("q"));
    let sample_log = logical(LogicalOp::And, ident("p"), ident("q"));
    let sample_rng = range(num(0.0), None, num(5.0));

    // Must parenthesize: right-hand unary negation only.
    let rhs_neg = layout(&bin(BinOp::Add, ident("a"), neg(ident("b"))), &style);
    assert_invariants(&rhs_neg);
    match &rhs_neg {
        LayoutBox::Row(r) => {
            assert!(!is_paren_row(&r.children[0]));
            assert!(is_paren_row(&r.children[2]));
        }
        other => panic!("expected Row, got {other:?}"),
    }
    assert_eq!(texts(&rhs_neg), vec!["a", "+", "(", "−", "b", ")"]);

    // Ranges bind looser than addition, so a range operand must be wrapped.
    for (label, expr, expect_lhs_paren, expect_rhs_paren) in [
        (
            "lhs range",
            bin(BinOp::Add, sample_rng.clone(), ident("a")),
            true,
            false,
        ),
        (
            "rhs range",
            bin(BinOp::Add, ident("a"), sample_rng.clone()),
            false,
            true,
        ),
    ] {
        let laid = layout(&expr, &style);
        assert_invariants(&laid);
        match &laid {
            LayoutBox::Row(r) => {
                assert_eq!(
                    is_paren_row(&r.children[0]),
                    expect_lhs_paren,
                    "{label} lhs"
                );
                assert_eq!(
                    is_paren_row(&r.children[2]),
                    expect_rhs_paren,
                    "{label} rhs"
                );
            }
            other => panic!("{label}: expected Row, got {other:?}"),
        }
    }

    // Must NOT parenthesize: left-hand negation, Add/Sub/Mul/Div/Pow/Call/sqrt/prec-1 fallbacks.
    let no_wrap_cases: Vec<(&str, Expr, bool, bool)> = vec![
        (
            "lhs neg",
            bin(BinOp::Add, neg(ident("a")), ident("b")),
            false,
            false,
        ),
        (
            "lhs add",
            bin(
                BinOp::Add,
                bin(BinOp::Add, ident("a"), ident("b")),
                ident("c"),
            ),
            false,
            false,
        ),
        (
            "rhs add",
            bin(
                BinOp::Add,
                ident("a"),
                bin(BinOp::Add, ident("b"), ident("c")),
            ),
            false,
            false,
        ),
        (
            "lhs sub",
            bin(
                BinOp::Add,
                bin(BinOp::Sub, ident("a"), ident("b")),
                ident("c"),
            ),
            false,
            false,
        ),
        (
            "rhs sub",
            bin(
                BinOp::Add,
                ident("a"),
                bin(BinOp::Sub, ident("b"), ident("c")),
            ),
            false,
            false,
        ),
        (
            "lhs div",
            bin(
                BinOp::Add,
                bin(BinOp::Div, ident("a"), ident("b")),
                ident("c"),
            ),
            false,
            false,
        ),
        (
            "rhs div",
            bin(
                BinOp::Add,
                ident("a"),
                bin(BinOp::Div, ident("b"), ident("c")),
            ),
            false,
            false,
        ),
        (
            "lhs pow",
            bin(
                BinOp::Add,
                bin(BinOp::Pow, ident("a"), num(2.0)),
                ident("c"),
            ),
            false,
            false,
        ),
        (
            "rhs pow",
            bin(
                BinOp::Add,
                ident("a"),
                bin(BinOp::Pow, ident("b"), num(2.0)),
            ),
            false,
            false,
        ),
        (
            "rhs sqrt",
            bin(BinOp::Add, ident("a"), call("sqrt", vec![ident("b")])),
            false,
            false,
        ),
        (
            "rhs compare",
            bin(BinOp::Add, ident("a"), sample_cmp),
            false,
            false,
        ),
        (
            "rhs logical",
            bin(BinOp::Add, ident("a"), sample_log),
            false,
            false,
        ),
    ];

    for (label, expr, expect_lhs_paren, expect_rhs_paren) in no_wrap_cases {
        let laid = layout(&expr, &style);
        assert_invariants(&laid);
        match &laid {
            LayoutBox::Row(r) => {
                assert_eq!(
                    is_paren_row(&r.children[0]),
                    expect_lhs_paren,
                    "{label} lhs"
                );
                assert_eq!(
                    is_paren_row(&r.children[2]),
                    expect_rhs_paren,
                    "{label} rhs"
                );
            }
            other => panic!("{label}: expected Row, got {other:?}"),
        }
    }
}

#[test]
fn precedence_matrix_sub_both_sides() {
    let style = LayoutStyle::default();
    let sample_cmp = cmp(CompareOp::Eq, ident("p"), ident("q"));
    let sample_log = logical(LogicalOp::Or, ident("p"), ident("q"));
    let sample_rng = range(num(0.0), None, num(5.0));

    // Cases: (label, expr, expect_lhs_paren, expect_rhs_paren)
    let cases: Vec<(&str, Expr, bool, bool)> = vec![
        // Must parenthesize right-hand Sub, Add, Neg, Compare, Logical, Range.
        (
            "rhs sub",
            bin(
                BinOp::Sub,
                ident("a"),
                bin(BinOp::Sub, ident("b"), ident("c")),
            ),
            false,
            true,
        ),
        (
            "rhs add",
            bin(
                BinOp::Sub,
                ident("a"),
                bin(BinOp::Add, ident("b"), ident("c")),
            ),
            false,
            true,
        ),
        (
            "rhs neg",
            bin(BinOp::Sub, ident("a"), neg(ident("b"))),
            false,
            true,
        ),
        (
            "rhs compare",
            bin(BinOp::Sub, ident("a"), sample_cmp.clone()),
            false,
            true,
        ),
        (
            "rhs logical",
            bin(BinOp::Sub, ident("a"), sample_log.clone()),
            false,
            true,
        ),
        (
            "rhs range",
            bin(BinOp::Sub, ident("a"), sample_rng.clone()),
            false,
            true,
        ),
        // Must NOT parenthesize left-hand Sub/Add/Neg/prec-1, nor Mul/Div/Pow/sqrt on either side.
        (
            "lhs sub",
            bin(
                BinOp::Sub,
                bin(BinOp::Sub, ident("a"), ident("b")),
                ident("c"),
            ),
            false,
            false,
        ),
        (
            "lhs neg",
            bin(BinOp::Sub, neg(ident("a")), ident("b")),
            false,
            false,
        ),
        (
            "lhs compare",
            bin(BinOp::Sub, sample_cmp, ident("a")),
            false,
            false,
        ),
        (
            "lhs logical",
            bin(BinOp::Sub, sample_log, ident("a")),
            false,
            false,
        ),
        (
            "lhs range",
            bin(BinOp::Sub, sample_rng.clone(), ident("a")),
            true,
            false,
        ),
        (
            "lhs mul",
            bin(
                BinOp::Sub,
                bin(BinOp::Mul, ident("a"), ident("b")),
                ident("c"),
            ),
            false,
            false,
        ),
        (
            "rhs mul",
            bin(
                BinOp::Sub,
                ident("a"),
                bin(BinOp::Mul, ident("b"), ident("c")),
            ),
            false,
            false,
        ),
        (
            "lhs div",
            bin(
                BinOp::Sub,
                bin(BinOp::Div, ident("a"), ident("b")),
                ident("c"),
            ),
            false,
            false,
        ),
        (
            "rhs div",
            bin(
                BinOp::Sub,
                ident("a"),
                bin(BinOp::Div, ident("b"), ident("c")),
            ),
            false,
            false,
        ),
        (
            "lhs pow",
            bin(
                BinOp::Sub,
                bin(BinOp::Pow, ident("a"), num(2.0)),
                ident("c"),
            ),
            false,
            false,
        ),
        (
            "rhs pow",
            bin(
                BinOp::Sub,
                ident("a"),
                bin(BinOp::Pow, ident("b"), num(2.0)),
            ),
            false,
            false,
        ),
        (
            "rhs sqrt",
            bin(BinOp::Sub, ident("a"), call("sqrt", vec![ident("b")])),
            false,
            false,
        ),
    ];

    for (label, expr, expect_lhs_paren, expect_rhs_paren) in cases {
        let laid = layout(&expr, &style);
        assert_invariants(&laid);
        match &laid {
            LayoutBox::Row(r) => {
                assert_eq!(
                    is_paren_row(&r.children[0]),
                    expect_lhs_paren,
                    "{label} lhs"
                );
                assert_eq!(
                    is_paren_row(&r.children[2]),
                    expect_rhs_paren,
                    "{label} rhs"
                );
            }
            other => panic!("{label}: expected Row, got {other:?}"),
        }
    }
}

#[test]
fn precedence_matrix_mul_both_sides() {
    let style = LayoutStyle::default();
    let sample_cmp = cmp(CompareOp::Gt, ident("p"), ident("q"));
    let sample_log = logical(LogicalOp::And, ident("p"), ident("q"));
    let sample_rng = range(num(1.0), None, num(4.0));

    let cases: Vec<(&str, Expr, bool, bool)> = vec![
        // Must parenthesize Add/Sub/Compare/Logical/Range on either side, and Neg on right only.
        (
            "lhs sub",
            bin(
                BinOp::Mul,
                bin(BinOp::Sub, ident("a"), ident("b")),
                ident("c"),
            ),
            true,
            false,
        ),
        (
            "lhs compare",
            bin(BinOp::Mul, sample_cmp.clone(), ident("c")),
            true,
            false,
        ),
        (
            "rhs compare",
            bin(BinOp::Mul, ident("c"), sample_cmp),
            false,
            true,
        ),
        (
            "lhs logical",
            bin(BinOp::Mul, sample_log.clone(), ident("c")),
            true,
            false,
        ),
        (
            "rhs logical",
            bin(BinOp::Mul, ident("c"), sample_log),
            false,
            true,
        ),
        (
            "lhs range",
            bin(BinOp::Mul, sample_rng.clone(), ident("c")),
            true,
            false,
        ),
        (
            "rhs range",
            bin(BinOp::Mul, ident("c"), sample_rng),
            false,
            true,
        ),
        (
            "rhs neg",
            bin(BinOp::Mul, ident("a"), neg(ident("b"))),
            false,
            true,
        ),
        // Must NOT parenthesize Mul, Div, Pow, lhs Neg, Call, sqrt, atom-level fallback.
        (
            "lhs neg",
            bin(BinOp::Mul, neg(ident("a")), ident("b")),
            false,
            false,
        ),
        (
            "lhs mul",
            bin(
                BinOp::Mul,
                bin(BinOp::Mul, ident("a"), ident("b")),
                ident("c"),
            ),
            false,
            false,
        ),
        (
            "rhs mul",
            bin(
                BinOp::Mul,
                ident("a"),
                bin(BinOp::Mul, ident("b"), ident("c")),
            ),
            false,
            false,
        ),
        (
            "lhs div",
            bin(
                BinOp::Mul,
                bin(BinOp::Div, ident("a"), ident("b")),
                ident("c"),
            ),
            false,
            false,
        ),
        (
            "rhs div",
            bin(
                BinOp::Mul,
                ident("a"),
                bin(BinOp::Div, ident("b"), ident("c")),
            ),
            false,
            false,
        ),
        (
            "lhs pow",
            bin(
                BinOp::Mul,
                bin(BinOp::Pow, ident("a"), num(2.0)),
                ident("c"),
            ),
            false,
            false,
        ),
        (
            "rhs pow",
            bin(
                BinOp::Mul,
                ident("a"),
                bin(BinOp::Pow, ident("b"), num(2.0)),
            ),
            false,
            false,
        ),
        (
            "lhs sqrt",
            bin(BinOp::Mul, call("sqrt", vec![ident("a")]), ident("b")),
            false,
            false,
        ),
        (
            "rhs sqrt",
            bin(BinOp::Mul, ident("a"), call("sqrt", vec![ident("b")])),
            false,
            false,
        ),
        (
            "rhs index",
            bin(BinOp::Mul, num(2.0), index(ident("v"), vec![num(0.0)])),
            false,
            false,
        ),
    ];

    for (label, expr, expect_lhs_paren, expect_rhs_paren) in cases {
        let laid = layout(&expr, &style);
        assert_invariants(&laid);
        match &laid {
            LayoutBox::Row(r) => {
                assert_eq!(
                    is_paren_row(&r.children[0]),
                    expect_lhs_paren,
                    "{label} lhs"
                );
                assert_eq!(
                    is_paren_row(&r.children[2]),
                    expect_rhs_paren,
                    "{label} rhs"
                );
            }
            other => panic!("{label}: expected Row, got {other:?}"),
        }
    }
}

#[test]
fn precedence_matrix_div_and_radical_group_structurally_without_parens() {
    let style = LayoutStyle::default();
    let operands = vec![
        bin(BinOp::Add, ident("a"), ident("b")),
        bin(BinOp::Sub, ident("a"), ident("b")),
        bin(BinOp::Mul, ident("a"), ident("b")),
        bin(BinOp::Div, ident("a"), ident("b")),
        bin(BinOp::Pow, ident("a"), num(2.0)),
        neg(ident("a")),
        cmp(CompareOp::Le, ident("a"), num(0.0)),
        logical(LogicalOp::And, Expr::Bool(true), Expr::Bool(false)),
        range(num(0.0), None, num(3.0)),
    ];

    for op in &operands {
        let frac = layout(&bin(BinOp::Div, op.clone(), op.clone()), &style);
        assert_invariants(&frac);
        match &frac {
            LayoutBox::Fraction(f) => {
                assert!(
                    !is_paren_row(&f.numerator),
                    "fraction num wrapped for {op:?}"
                );
                assert!(
                    !is_paren_row(&f.denominator),
                    "fraction den wrapped for {op:?}"
                );
            }
            other => panic!("expected Fraction, got {other:?}"),
        }

        let rad = layout(&call("sqrt", vec![op.clone()]), &style);
        assert_invariants(&rad);
        match &rad {
            LayoutBox::Radical(r) => {
                assert!(!is_paren_row(&r.radicand), "radical wrapped for {op:?}");
            }
            other => panic!("expected Radical, got {other:?}"),
        }
    }
}

#[test]
fn precedence_matrix_pow_base_and_exponent_both_directions() {
    let style = LayoutStyle::default();

    // Bases that MUST NOT be parenthesized (precedence 5: atoms, calls including sqrt, atom fallbacks).
    let unparenthesized_bases = vec![
        ("number", num(2.0)),
        ("ident", ident("x")),
        ("call", call("sin", vec![ident("x")])),
        ("sqrt", call("sqrt", vec![ident("x")])),
        ("bool", Expr::Bool(true)),
        ("string", Expr::String("s".into())),
        ("affine", affine(20.0, "°C")),
        ("vector", Expr::Vector(vec![num(1.0), num(2.0)])),
        (
            "matrix",
            Expr::Matrix {
                rows: 1,
                cols: 2,
                data: vec![num(1.0), num(2.0)],
            },
        ),
        ("index", index(ident("A"), vec![num(0.0)])),
    ];

    for (label, base) in unparenthesized_bases {
        let laid = layout(&bin(BinOp::Pow, base, num(2.0)), &style);
        assert_invariants(&laid);
        match &laid {
            LayoutBox::Superscript(s) => {
                assert!(!is_paren_row(&s.base), "base should not wrap for {label}");
                if label == "sqrt" {
                    assert!(matches!(*s.base, LayoutBox::Radical(_)));
                }
            }
            other => panic!("{label}: expected Superscript, got {other:?}"),
        }
    }

    // Bases that MUST be parenthesized (precedence < 5).
    let parenthesized_bases = vec![
        ("neg", neg(ident("x"))),
        ("not", not(ident("p"))),
        ("pow", bin(BinOp::Pow, ident("a"), ident("b"))),
        ("mul", bin(BinOp::Mul, ident("a"), ident("b"))),
        ("div", bin(BinOp::Div, ident("a"), ident("b"))),
        ("add", bin(BinOp::Add, ident("a"), ident("b"))),
        ("sub", bin(BinOp::Sub, ident("a"), ident("b"))),
        ("compare", cmp(CompareOp::Eq, ident("a"), ident("b"))),
        ("logical", logical(LogicalOp::Or, ident("a"), ident("b"))),
        ("range", range(num(0.0), None, num(3.0))),
    ];

    for (label, base) in parenthesized_bases {
        let laid = layout(&bin(BinOp::Pow, base, num(2.0)), &style);
        assert_invariants(&laid);
        match &laid {
            LayoutBox::Superscript(s) => {
                assert!(is_paren_row(&s.base), "base must wrap for {label}");
                if label == "div" {
                    let LayoutBox::Row(row) = &*s.base else {
                        unreachable!();
                    };
                    assert!(matches!(row.children[1], LayoutBox::Fraction(_)));
                }
            }
            other => panic!("{label}: expected Superscript, got {other:?}"),
        }
    }

    // Exponents are NEVER wrapped in literal parentheses, regardless of construct.
    let exponents = vec![
        ("add", bin(BinOp::Add, ident("b"), ident("c"))),
        ("sub", bin(BinOp::Sub, ident("b"), ident("c"))),
        ("mul", bin(BinOp::Mul, ident("b"), ident("c"))),
        ("div", bin(BinOp::Div, ident("b"), ident("c"))),
        ("pow", bin(BinOp::Pow, ident("b"), ident("c"))),
        ("neg", neg(ident("b"))),
        ("sqrt", call("sqrt", vec![ident("b")])),
        ("range", range(num(0.0), None, num(3.0))),
    ];

    for (label, exp) in exponents {
        let laid = layout(&bin(BinOp::Pow, ident("a"), exp), &style);
        assert_invariants(&laid);
        match &laid {
            LayoutBox::Superscript(s) => {
                assert!(
                    !is_paren_row(&s.script),
                    "exponent must not wrap for {label}"
                );
                if label == "pow" {
                    // Right-nested exponent a^(b^c) applies script_scale twice.
                    match &*s.script {
                        LayoutBox::Superscript(inner) => match &*inner.script {
                            LayoutBox::Text(t) => {
                                assert_close(t.font_size, 12.0 * 0.7 * 0.7, 1e-5);
                            }
                            other => panic!("expected Text in nested exponent, got {other:?}"),
                        },
                        other => panic!("expected nested Superscript, got {other:?}"),
                    }
                }
            }
            other => panic!("{label}: expected Superscript, got {other:?}"),
        }
    }
}

#[test]
fn precedence_matrix_unary_neg_both_directions() {
    let style = LayoutStyle::default();

    // Must NOT wrap under unary minus.
    let no_wrap = vec![
        ("number", num(3.0)),
        ("ident", ident("x")),
        ("call", call("cos", vec![ident("x")])),
        ("sqrt", call("sqrt", vec![ident("x")])),
        ("pow", bin(BinOp::Pow, ident("x"), num(2.0))),
        ("bool", Expr::Bool(false)),
        ("string", Expr::String("s".into())),
        ("affine", affine(0.0, "°C")),
        ("not", not(ident("p"))),
        ("vector", Expr::Vector(vec![num(1.0)])),
        (
            "matrix",
            Expr::Matrix {
                rows: 1,
                cols: 1,
                data: vec![num(1.0)],
            },
        ),
        ("index", index(ident("v"), vec![num(0.0)])),
    ];

    for (label, operand) in no_wrap {
        let laid = layout(&neg(operand), &style);
        assert_invariants(&laid);
        match &laid {
            LayoutBox::Row(r) => {
                assert_eq!(r.children.len(), 2);
                assert!(!is_paren_row(&r.children[1]), "neg should not wrap {label}");
                if label == "sqrt" {
                    assert!(matches!(r.children[1], LayoutBox::Radical(_)));
                }
            }
            other => panic!("{label}: expected Row, got {other:?}"),
        }
    }

    // Must wrap under unary minus.
    let must_wrap = vec![
        ("add", bin(BinOp::Add, ident("a"), ident("b"))),
        ("sub", bin(BinOp::Sub, ident("a"), ident("b"))),
        ("mul", bin(BinOp::Mul, ident("a"), ident("b"))),
        ("div", bin(BinOp::Div, ident("a"), ident("b"))),
        ("neg", neg(ident("x"))),
        ("compare", cmp(CompareOp::Ne, ident("a"), ident("b"))),
        ("logical", logical(LogicalOp::And, ident("a"), ident("b"))),
        ("range", range(num(0.0), None, num(5.0))),
    ];

    for (label, operand) in must_wrap {
        let laid = layout(&neg(operand), &style);
        assert_invariants(&laid);
        match &laid {
            LayoutBox::Row(r) => {
                assert_eq!(r.children.len(), 2);
                assert!(is_paren_row(&r.children[1]), "neg must wrap {label}");
                if label == "div" {
                    let LayoutBox::Row(inner) = &r.children[1] else {
                        unreachable!();
                    };
                    assert!(matches!(inner.children[1], LayoutBox::Fraction(_)));
                }
            }
            other => panic!("{label}: expected Row, got {other:?}"),
        }
    }
}

// ---------------------------------------------------------------------------
// 4. Geometry boundaries for every composite node & invalid inputs
// ---------------------------------------------------------------------------

#[test]
fn row_geometry_handles_asymmetric_ascent_descent_nested_rows_and_empty_row_child() {
    let style = LayoutStyle::default();

    // Custom shaper giving "A" high ascent/zero descent and "B" zero ascent/high descent.
    struct AsymmetricShaper;
    impl TextShaper for AsymmetricShaper {
        fn measure(&self, text: &str, _font_size: f32, _style: TextStyle) -> Metrics {
            match text {
                "A" => Metrics::new(Width(10.0), Height(15.0), Baseline(15.0)),
                "B" => Metrics::new(Width(8.0), Height(12.0), Baseline(0.0)),
                "+" => Metrics::new(Width(6.0), Height(10.0), Baseline(5.0)),
                _ => Metrics::new(Width(4.0), Height(4.0), Baseline(2.0)),
            }
        }
    }

    // A + B: width = 10 + 6 + 8 + 2 * 3.0 = 30.0
    // ascent = max(15, 5, 0) = 15, descent = max(0, 5, 12) = 12 => height = 27, baseline = 15.
    let row = layout_with_shaper(
        &bin(BinOp::Add, ident("A"), ident("B")),
        &style,
        &AsymmetricShaper,
    );
    assert_invariants(&row);
    assert_metrics(&row, 30.0, 27.0, 15.0);

    // Nested rows: (a + b) * c with default style (fs = 12, op gap = 3, char = 7.2).
    // Inner sum row: 3 * 7.2 + 2 * 3.0 = 27.6.
    // Paren row: 7.2 + 27.6 + 7.2 = 42.0 (gap 0).
    // Outer product row: 42.0 + 7.2 + 7.2 + 2 * 3.0 = 62.4.
    let nested = layout(
        &bin(
            BinOp::Mul,
            bin(BinOp::Add, ident("a"), ident("b")),
            ident("c"),
        ),
        &style,
    );
    assert_invariants(&nested);
    assert_metrics(&nested, 62.4, 12.0, 9.6);

    // An explicit empty Row (Metrics::ZERO) composes cleanly into every composite helper.
    let empty_row = LayoutBox::Row(Row {
        metrics: Metrics::ZERO,
        children: Vec::new(),
        gap: Width::ZERO,
    });
    assert_invariants(&empty_row);

    let empty_frac = layout_fraction(empty_row.clone(), empty_row.clone(), &style);
    assert_invariants(&empty_frac);
    // width = 0 + 2 * 1.2 = 2.4; height = 0 + 1.8 + 0.72 + 1.8 + 0 = 4.32; the
    // baseline (2.16 + 3.0) is clamped to the box height.
    assert_metrics(&empty_frac, 2.4, 4.32, 4.32);
}

#[test]
fn fraction_geometry_wide_denominator_nested_and_zero_spacing() {
    let style = LayoutStyle::default();

    // Wider denominator drives fraction width.
    let wide_den = layout(&bin(BinOp::Div, num(1.0), ident("abcd")), &style);
    assert_invariants(&wide_den);
    // 4 * 7.2 + 2 * 1.2 = 31.2; the bar centre is at 14.16 and the baseline a
    // quarter em (3.0) below it.
    assert_metrics(&wide_den, 31.2, 28.32, 17.16);

    // Nested fraction: (1/2) / (3/4).
    // Each sub-fraction has w=9.6, h=28.32.
    // Outer: w = 9.6 + 2.4 = 12.0; h = 28.32 + 1.8 + 0.72 + 1.8 + 28.32 = 60.96; b = 30.48 + 3.0.
    let nested = layout(
        &bin(
            BinOp::Div,
            bin(BinOp::Div, num(1.0), num(2.0)),
            bin(BinOp::Div, num(3.0), num(4.0)),
        ),
        &style,
    );
    assert_invariants(&nested);
    assert_metrics(&nested, 12.0, 60.96, 33.48);

    // Zero spacing ratios collapse fraction to stacked boxes only.
    let tight = LayoutStyle {
        font_size: 10.0,
        fraction_gap: 0.0,
        fraction_padding: 0.0,
        fraction_rule_thickness: 0.0,
        ..LayoutStyle::default()
    };
    let tight_frac = layout(&bin(BinOp::Div, num(1.0), num(2.0)), &tight);
    assert_invariants(&tight_frac);
    assert_metrics(&tight_frac, 6.0, 20.0, 12.5);
}

#[test]
fn superscript_and_subscript_tall_and_short_script_geometry_boundaries() {
    let style = LayoutStyle::new(10.0);
    // Default shifts at fs=10: script_shift = 4.0, subscript_shift = 2.0.

    // 1. Superscript with tall script whose descent exceeds base descent even after upward shift.
    // Base: w=6, h=10, b=8 (descent 2). Script: w=10, h=30, b=10 (descent 20).
    // shift = 4.0 -> ascent = max(8, 4 + 10) = 14;
    // descent = max(2, 20 - 4, 0) = 16; height = 30; baseline = 14; width = 16.
    let tall_sup = layout_superscript(make_box(6.0, 10.0, 8.0), make_box(10.0, 30.0, 10.0), &style);
    assert_invariants(&tall_sup);
    assert_metrics(&tall_sup, 16.6, 30.0, 14.0);

    // 2. Superscript with short script and zero-descent base: (sh - sb) - shift < 0 clamps to 0.
    // Base: w=6, h=10, b=10 (descent 0). Script: w=4, h=3, b=2 (descent 1).
    // shift = max(4, 10 - 5) = 5 -> ascent = max(10, 5 + 2) = 10;
    // descent = max(0, 1 - 5, 0) = 0; height = 10; baseline = 10; width = 10.
    let short_sup = layout_superscript(make_box(6.0, 10.0, 10.0), make_box(4.0, 3.0, 2.0), &style);
    assert_invariants(&short_sup);
    assert_metrics(&short_sup, 10.6, 10.0, 10.0);

    // 3. Subscript with tall script whose ascent exceeds base ascent even after downward shift.
    // Base: w=6, h=10, b=8 (descent 2). Script: w=10, h=20, b=15 (descent 5).
    // shift = 2.0 -> ascent = max(8, 15 - 2, 0) = 13;
    // descent = max(2, 2 + 5, 0) = 7; height = 20; baseline = 13; width = 16.
    let tall_sub = layout_subscript(make_box(6.0, 10.0, 8.0), make_box(10.0, 20.0, 15.0), &style);
    assert_invariants(&tall_sub);
    assert_metrics(&tall_sub, 16.4, 20.0, 13.0);

    // 4. Subscript with zero-ascent base and short script where sb - shift < 0 clamps to 0.
    // Base: w=6, h=4, b=0 (descent 4). Script: w=4, h=3, b=1 (descent 2).
    // shift = max(2, 4 - 1) = 3 keeps the script at the bottom corner;
    // ascent = max(0, 1 - 3, 0) = 0; descent = max(4, 3 + 2, 0) = 5.
    let zero_ascent_sub =
        layout_subscript(make_box(6.0, 4.0, 0.0), make_box(4.0, 3.0, 1.0), &style);
    assert_invariants(&zero_ascent_sub);
    assert_metrics(&zero_ascent_sub, 10.4, 5.0, 0.0);

    // A tall base such as `(a/b)²` carries its script at the top corner.
    let tall_base = layout_superscript(make_box(6.0, 30.0, 18.0), make_box(4.0, 7.0, 5.6), &style);
    assert_invariants(&tall_base);
    match &tall_base {
        LayoutBox::Superscript(s) => assert_close(s.shift.0, 13.0, 1e-5),
        other => panic!("expected Superscript, got {other:?}"),
    }
    assert_metrics(&tall_base, 10.6, 30.6, 18.6);

    // 5. AST power with a fraction exponent verifies tall script layout through `layout()`.
    let frac_exp = layout(
        &bin(BinOp::Pow, ident("x"), bin(BinOp::Div, num(1.0), num(2.0))),
        &style,
    );
    assert_invariants(&frac_exp);
    match &frac_exp {
        LayoutBox::Superscript(s) => assert!(matches!(*s.script, LayoutBox::Fraction(_))),
        other => panic!("expected Superscript, got {other:?}"),
    }

    // 6. script_scale = 0.0 produces zero-sized script with valid invariants.
    let zero_scale = LayoutStyle {
        script_scale: 0.0,
        ..LayoutStyle::default()
    };
    let collapsed = layout(&bin(BinOp::Pow, ident("x"), num(2.0)), &zero_scale);
    assert_invariants(&collapsed);
    assert_metrics(&collapsed, 7.92, 12.0, 9.6);
}

#[test]
fn radical_geometry_all_four_index_size_quadrants_and_nesting() {
    let style = LayoutStyle::new(10.0);
    // At fs = 10:
    // nominal_sign = 7.0, gap = 1.5, rule = 0.6, clearance = 1.5 => radicand_top = 2.1.
    // Mathcad places an nth-root index left of the radical sign: reserved left
    // width = index width + nominal sign width.
    let rad = make_box(10.0, 10.0, 8.0);

    // Quadrant 1: narrow (iw = 3.0) and short (ih = 2.0 <= 2.1) -> 10.0 left reservation, no top_extra.
    let q1 = layout_radical(rad.clone(), Some(make_box(3.0, 2.0, 1.5)), &style);
    assert_invariants(&q1);
    match &q1 {
        LayoutBox::Radical(r) => assert_close(r.sign_width.0, 10.0, 1e-5),
        other => panic!("expected Radical, got {other:?}"),
    }
    assert_metrics(&q1, 21.5, 12.1, 10.1);

    // Quadrant 2: wide (iw = 10.0) and short (ih = 1.8 <= 2.1) -> 17.0 left reservation, no top_extra.
    let q2 = layout_radical(rad.clone(), Some(make_box(10.0, 1.8, 1.0)), &style);
    assert_invariants(&q2);
    match &q2 {
        LayoutBox::Radical(r) => assert_close(r.sign_width.0, 17.0, 1e-5),
        other => panic!("expected Radical, got {other:?}"),
    }
    assert_metrics(&q2, 28.5, 12.1, 10.1);

    // Quadrant 3: narrow (iw = 4.0) and tall (ih = 6.1 > 2.1 -> top_extra = 4.0).
    let q3 = layout_radical(rad.clone(), Some(make_box(4.0, 6.1, 5.0)), &style);
    assert_invariants(&q3);
    match &q3 {
        LayoutBox::Radical(r) => assert_close(r.sign_width.0, 11.0, 1e-5),
        other => panic!("expected Radical, got {other:?}"),
    }
    assert_metrics(&q3, 22.5, 16.1, 14.1);

    // Quadrant 4: wide (iw = 9.0) and tall (ih = 5.1 > 2.1 -> top_extra = 3.0).
    let q4 = layout_radical(rad, Some(make_box(9.0, 5.1, 4.0)), &style);
    assert_invariants(&q4);
    match &q4 {
        LayoutBox::Radical(r) => assert_close(r.sign_width.0, 16.0, 1e-5),
        other => panic!("expected Radical, got {other:?}"),
    }
    assert_metrics(&q4, 27.5, 15.1, 13.1);

    // Nested radicals: sqrt(sqrt(x)) at fs=10.
    // Inner: w = 7.0 + 1.5 + 6.0 = 14.5; h = 2.1 + 10.0 = 12.1; b = 2.1 + 8.0 = 10.1.
    // Outer: w = 7.0 + 1.5 + 14.5 = 23.0; h = 2.1 + 12.1 = 14.2; b = 2.1 + 10.1 = 12.2.
    let nested = layout(&call("sqrt", vec![call("sqrt", vec![ident("x")])]), &style);
    assert_invariants(&nested);
    assert_metrics(&nested, 23.0, 14.2, 12.2);
}

#[test]
fn matrix_geometry_single_cell_vectors_growing_jagged_empty_middle_and_mixed_baselines() {
    let style = LayoutStyle::new(10.0);
    // At fs = 10: column_gap = 8.0, row_gap = 0.625.

    // 1x1 matrix: no column or row gaps added; keeps the cell baseline.
    let one = layout_matrix(&[vec![make_box(5.0, 10.0, 7.0)]], &style);
    assert_invariants(&one);
    assert_metrics(&one, 5.0, 10.0, 7.0);

    // 1x3 row matrix: two column gaps, zero row gaps.
    let row_vec = layout_matrix(
        &[vec![
            make_box(4.0, 10.0, 8.0),
            make_box(6.0, 10.0, 8.0),
            make_box(5.0, 10.0, 8.0),
        ]],
        &style,
    );
    assert_invariants(&row_vec);
    assert_metrics(&row_vec, 4.0 + 6.0 + 5.0 + 16.0, 10.0, 8.0);

    // 3x1 column matrix: zero column gaps, two row gaps.
    let col_vec = layout_matrix(
        &[
            vec![make_box(4.0, 10.0, 8.0)],
            vec![make_box(9.0, 6.0, 4.0)],
            vec![make_box(5.0, 8.0, 6.0)],
        ],
        &style,
    );
    assert_invariants(&col_vec);
    // Row baselines sit 3, 1 and 2 below their row centres: 16 + mean 2.
    assert_metrics(&col_vec, 9.0, 10.0 + 6.0 + 8.0 + 2.0 * 0.625, 12.625 + 2.0);

    // Jagged matrix where later row is wider AND middle row is empty.
    // Row 0: [w=4, h=10, b=8]
    // Row 1: [] -> row_height=0, row_baseline=0 (still separated by row_gap)
    // Row 2: [w=2, h=12, b=12 (desc 0)], [w=7, h=9, b=2 (desc 7)], [w=3, h=6, b=3 (desc 3)]
    //   Row 2 ascent = max(12, 2, 3) = 12, descent = max(0, 7, 3) = 7 => row_height = 19, baseline = 12.
    // Column widths: [4, 7, 3]; total_width = 14 + 2 * 8 = 30.
    // Row heights: [10, 0, 19]; total_height = 29 + 2 * 0.625 = 30.25;
    // baseline = 15.125 + mean(3, 0, 2.5).
    let jagged = layout_matrix(
        &[
            vec![make_box(4.0, 10.0, 8.0)],
            vec![],
            vec![
                make_box(2.0, 12.0, 12.0),
                make_box(7.0, 9.0, 2.0),
                make_box(3.0, 6.0, 3.0),
            ],
        ],
        &style,
    );
    assert_invariants(&jagged);
    match &jagged {
        LayoutBox::Matrix(m) => {
            assert_eq!(m.column_widths, vec![Width(4.0), Width(7.0), Width(3.0)]);
            assert_eq!(m.row_heights, vec![Height(10.0), Height(0.0), Height(19.0)]);
            assert_eq!(
                m.row_baselines,
                vec![Baseline(8.0), Baseline(0.0), Baseline(12.0)]
            );
        }
        other => panic!("expected Matrix, got {other:?}"),
    }
    assert_metrics(&jagged, 30.0, 30.25, 15.125 + 5.5 / 3.0);

    // Empty matrix keeps normalized gap metadata while reporting zero metrics and empty vectors.
    let empty = layout_matrix(&[], &style);
    match &empty {
        LayoutBox::Matrix(m) => {
            assert_eq!(m.metrics, Metrics::ZERO);
            assert!(m.column_widths.is_empty());
            assert!(m.row_heights.is_empty());
            assert!(m.row_baselines.is_empty());
            assert_close(m.column_gap.0, 8.0, 1e-5);
            assert_close(m.row_gap.0, 0.625, 1e-5);
        }
        other => panic!("expected Matrix, got {other:?}"),
    }
}

#[test]
fn extreme_negative_tiny_fractional_large_and_nonfinite_styles_never_panic() {
    let expr = bin(
        BinOp::Div,
        bin(
            BinOp::Add,
            ident("a"),
            bin(BinOp::Pow, ident("b"), num(2.0)),
        ),
        call("sqrt", vec![ident("c")]),
    );

    let font_sizes = [
        -12.0,
        -0.0,
        0.0,
        f32::MIN_POSITIVE,
        1e-4,
        7.35,
        13.75,
        1000.0,
        1e20,
        f32::MAX,
        f32::INFINITY,
        f32::NEG_INFINITY,
        f32::NAN,
    ];

    for fs in font_sizes {
        let style = LayoutStyle::new(fs);
        let tree = layout(&expr, &style);
        assert_invariants(&tree);

        if !fs.is_finite() || fs <= 0.0 {
            assert_eq!(tree.metrics(), Metrics::ZERO, "fs={fs}");
        }

        // Also test every public composite helper directly under the same extreme styles.
        let a = layout(&ident("x"), &style);
        let b = layout(&num(2.0), &style);
        assert_invariants(&layout_fraction(a.clone(), b.clone(), &style));
        assert_invariants(&layout_superscript(a.clone(), b.clone(), &style));
        assert_invariants(&layout_subscript(a.clone(), b.clone(), &style));
        assert_invariants(&layout_radical(a.clone(), Some(b.clone()), &style));
        assert_invariants(&layout_matrix(&[vec![a, b]], &style));
    }
}

#[test]
fn custom_shaper_sanitizes_each_invalid_metric_component_independently() {
    struct FixedShaper(Metrics);
    impl TextShaper for FixedShaper {
        fn measure(&self, _text: &str, _font_size: f32, _style: TextStyle) -> Metrics {
            self.0
        }
    }

    let style = LayoutStyle::default();
    let cases = [
        // Negative width only -> width=0, height & baseline preserved.
        (
            Metrics::new(Width(-3.0), Height(10.0), Baseline(7.0)),
            Metrics::new(Width(0.0), Height(10.0), Baseline(7.0)),
        ),
        // NaN width only -> width=0, height & baseline preserved.
        (
            Metrics::new(Width(f32::NAN), Height(10.0), Baseline(7.0)),
            Metrics::new(Width(0.0), Height(10.0), Baseline(7.0)),
        ),
        // +Inf width only -> width=0.
        (
            Metrics::new(Width(f32::INFINITY), Height(10.0), Baseline(7.0)),
            Metrics::new(Width(0.0), Height(10.0), Baseline(7.0)),
        ),
        // Negative height -> height=0 and baseline clamped to 0.
        (
            Metrics::new(Width(5.0), Height(-10.0), Baseline(4.0)),
            Metrics::new(Width(5.0), Height(0.0), Baseline(0.0)),
        ),
        // Baseline > height -> baseline clamped to height.
        (
            Metrics::new(Width(5.0), Height(8.0), Baseline(20.0)),
            Metrics::new(Width(5.0), Height(8.0), Baseline(8.0)),
        ),
        // Negative baseline -> baseline clamped to 0, height preserved.
        (
            Metrics::new(Width(5.0), Height(8.0), Baseline(-2.0)),
            Metrics::new(Width(5.0), Height(8.0), Baseline(0.0)),
        ),
        // NaN baseline -> baseline=0, width & height preserved.
        (
            Metrics::new(Width(5.0), Height(8.0), Baseline(f32::NAN)),
            Metrics::new(Width(5.0), Height(8.0), Baseline(0.0)),
        ),
        // -Inf baseline -> baseline=0, width & height preserved.
        (
            Metrics::new(Width(5.0), Height(8.0), Baseline(f32::NEG_INFINITY)),
            Metrics::new(Width(5.0), Height(8.0), Baseline(0.0)),
        ),
    ];

    for (raw, expected) in cases {
        let shaper = FixedShaper(raw);
        let b = layout_with_shaper(&ident("x"), &style, &shaper);
        assert_invariants(&b);
        assert_eq!(b.metrics(), expected, "raw={raw:?}");
    }
}

// ---------------------------------------------------------------------------
// 5. Recursion bound (MAX_LAYOUT_DEPTH) exact boundaries & diverse topologies
// ---------------------------------------------------------------------------

#[test]
fn recursion_depth_exact_boundaries_below_at_and_above_max_layout_depth() {
    assert_eq!(MAX_LAYOUT_DEPTH, 256);
    let style = LayoutStyle::default();

    let build_neg_chain = |depth: usize| {
        let mut e = ident("x");
        for _ in 0..depth {
            e = neg(e);
        }
        e
    };

    // Depth MAX_LAYOUT_DEPTH - 1 (255): leaf "x" reached at depth 255 -> no ellipsis.
    let below = layout(&build_neg_chain(MAX_LAYOUT_DEPTH - 1), &style);
    assert_invariants(&below);
    let below_texts = texts(&below);
    assert!(below_texts.iter().any(|t| t == "x"));
    assert!(!below_texts.iter().any(|t| t == "…"));

    // Depth MAX_LAYOUT_DEPTH (256): leaf "x" reached at depth 256 (not > 256) -> no ellipsis.
    let exact = layout(&build_neg_chain(MAX_LAYOUT_DEPTH), &style);
    assert_invariants(&exact);
    let exact_texts = texts(&exact);
    assert!(exact_texts.iter().any(|t| t == "x"));
    assert!(!exact_texts.iter().any(|t| t == "…"));

    // Depth MAX_LAYOUT_DEPTH + 1 (257): leaf "x" would be at depth 257 > 256 -> replaced by "…".
    let above = layout(&build_neg_chain(MAX_LAYOUT_DEPTH + 1), &style);
    assert_invariants(&above);
    let above_texts = texts(&above);
    assert!(!above_texts.iter().any(|t| t == "x"));
    assert_eq!(above_texts.iter().filter(|t| t.as_str() == "…").count(), 1);
}

#[test]
fn recursion_depth_diverse_deep_chains_never_overflow_or_produce_invalid_boxes() {
    let style = LayoutStyle::default();

    // Right-nested powers: a^(a^(...^leaf))
    let build_right_pow = |depth: usize| {
        let mut e = ident("leaf");
        for _ in 0..depth {
            e = bin(BinOp::Pow, ident("a"), e);
        }
        e
    };
    let pow_at = layout(&build_right_pow(MAX_LAYOUT_DEPTH), &style);
    assert_invariants(&pow_at);
    assert!(texts(&pow_at).iter().any(|t| t == "leaf"));
    assert!(!texts(&pow_at).iter().any(|t| t == "…"));

    let pow_over = layout(&build_right_pow(MAX_LAYOUT_DEPTH + 50), &style);
    assert_invariants(&pow_over);
    assert!(!texts(&pow_over).iter().any(|t| t == "leaf"));
    assert!(texts(&pow_over).iter().any(|t| t == "…"));

    // Left-nested powers: (((leaf^2)^2)^2)...
    let mut left_pow = ident("leaf");
    for _ in 0..(MAX_LAYOUT_DEPTH + 20) {
        left_pow = bin(BinOp::Pow, left_pow, num(2.0));
    }
    let left_pow_box = layout(&left_pow, &style);
    assert_invariants(&left_pow_box);
    assert!(!texts(&left_pow_box).iter().any(|t| t == "leaf"));
    assert!(texts(&left_pow_box).iter().any(|t| t == "…"));

    // Right-nested Add chain.
    let mut add_chain = ident("leaf");
    for _ in 0..(MAX_LAYOUT_DEPTH + 20) {
        add_chain = bin(BinOp::Add, num(1.0), add_chain);
    }
    let add_box = layout(&add_chain, &style);
    assert_invariants(&add_box);
    assert!(!texts(&add_box).iter().any(|t| t == "leaf"));
    assert!(texts(&add_box).iter().any(|t| t == "…"));

    // Nested Fraction chain: 1 / (1 / (1 / ... leaf))
    let mut frac_chain = ident("leaf");
    for _ in 0..(MAX_LAYOUT_DEPTH + 20) {
        frac_chain = bin(BinOp::Div, num(1.0), frac_chain);
    }
    let frac_box = layout(&frac_chain, &style);
    assert_invariants(&frac_box);
    assert!(!texts(&frac_box).iter().any(|t| t == "leaf"));
    assert!(texts(&frac_box).iter().any(|t| t == "…"));

    // Nested Call and Radical chains.
    let mut call_chain = ident("leaf");
    let mut sqrt_chain = ident("leaf");
    for _ in 0..(MAX_LAYOUT_DEPTH + 20) {
        call_chain = call("f", vec![call_chain]);
        sqrt_chain = call("sqrt", vec![sqrt_chain]);
    }
    let call_box = layout(&call_chain, &style);
    let sqrt_box = layout(&sqrt_chain, &style);
    assert_invariants(&call_box);
    assert_invariants(&sqrt_box);
    assert!(texts(&call_box).iter().any(|t| t == "…"));
    assert!(texts(&sqrt_box).iter().any(|t| t == "…"));
}

// ---------------------------------------------------------------------------
// 6. Custom shaper call inspection
// ---------------------------------------------------------------------------

#[derive(Default)]
struct RecordingShaper {
    calls: RefCell<Vec<(String, f32, TextStyle)>>,
}

impl TextShaper for RecordingShaper {
    fn measure(&self, text: &str, font_size: f32, style: TextStyle) -> Metrics {
        self.calls
            .borrow_mut()
            .push((text.to_string(), font_size, style));
        DeterministicShaper::default().measure(text, font_size, style)
    }
}

#[test]
fn custom_shaper_receives_raw_unicode_effective_scaled_font_sizes_and_styles() {
    let shaper = RecordingShaper::default();
    let style = LayoutStyle::new(10.0);
    // Expression: (α − β)^(γ^2) + sin(20 °C)
    // Base `(α − β)` at 10.0; exponent `γ^2` has `γ` at 7.0 and `2` at 4.9.
    let expr = bin(
        BinOp::Add,
        bin(
            BinOp::Pow,
            bin(BinOp::Sub, ident("α"), ident("β")),
            bin(BinOp::Pow, ident("γ"), num(2.0)),
        ),
        call("sin", vec![affine(20.0, "°C")]),
    );

    let tree = layout_with_shaper(&expr, &style, &shaper);
    assert_invariants(&tree);

    let calls = shaper.calls.borrow();
    // Helper to assert a call appears with expected raw text, font size and style.
    let find_call = |expected_text: &str| {
        calls
            .iter()
            .find(|(t, _, _)| t == expected_text)
            .unwrap_or_else(|| panic!("missing shaper call for {expected_text:?} in {calls:?}"))
    };

    let (_, fs_alpha, st_alpha) = find_call("α");
    assert_close(*fs_alpha, 10.0, 1e-5);
    assert_eq!(*st_alpha, TextStyle::ITALIC);

    let (_, fs_minus, st_minus) = find_call("−");
    assert_close(*fs_minus, 10.0, 1e-5);
    assert_eq!(*st_minus, TextStyle::NORMAL);

    let (_, fs_beta, st_beta) = find_call("β");
    assert_close(*fs_beta, 10.0, 1e-5);
    assert_eq!(*st_beta, TextStyle::ITALIC);

    let (_, fs_gamma, st_gamma) = find_call("γ");
    assert_close(*fs_gamma, 7.0, 1e-5);
    assert_eq!(*st_gamma, TextStyle::ITALIC);

    let (_, fs_two, st_two) = find_call("2");
    assert_close(*fs_two, 4.9, 1e-5);
    assert_eq!(*st_two, TextStyle::NORMAL);

    let (_, fs_sin, st_sin) = find_call("sin");
    assert_close(*fs_sin, 10.0, 1e-5);
    assert_eq!(*st_sin, TextStyle::NORMAL);

    let (_, fs_affine, st_affine) = find_call("20 °C");
    assert_close(*fs_affine, 10.0, 1e-5);
    assert_eq!(*st_affine, TextStyle::NORMAL);

    // Depth-cutoff ellipsis also flows through the custom shaper with TextStyle::NORMAL.
    let cutoff_shaper = RecordingShaper::default();
    let mut deep = ident("x");
    for _ in 0..(MAX_LAYOUT_DEPTH + 1) {
        deep = neg(deep);
    }
    let _ = layout_with_shaper(&deep, &style, &cutoff_shaper);
    let cutoff_calls = cutoff_shaper.calls.borrow();
    let ellipsis = cutoff_calls
        .iter()
        .find(|(t, _, _)| t == "…")
        .expect("expected shaper call for ellipsis");
    assert_close(ellipsis.1, 10.0, 1e-5);
    assert_eq!(ellipsis.2, TextStyle::NORMAL);

    // Parentheses inserted inside a superscript exponent receive the script-scaled font size.
    let exp_paren_shaper = RecordingShaper::default();
    let exp_paren_expr = bin(
        BinOp::Pow,
        ident("x"),
        bin(
            BinOp::Mul,
            bin(BinOp::Add, ident("a"), ident("b")),
            ident("c"),
        ),
    );
    let _ = layout_with_shaper(&exp_paren_expr, &style, &exp_paren_shaper);
    let exp_calls = exp_paren_shaper.calls.borrow();
    for paren in ["(", ")"] {
        let (_, fs, st) = exp_calls
            .iter()
            .find(|(t, _, _)| t == paren)
            .unwrap_or_else(|| panic!("missing shaper call for {paren:?}"));
        assert_close(*fs, 7.0, 1e-5);
        assert_eq!(*st, TextStyle::NORMAL);
    }
}

#[test]
fn custom_style_ratios_drive_subscript_radical_and_matrix_spacing() {
    let style = LayoutStyle {
        font_size: 10.0,
        subscript_shift: 0.5,
        radical_gap: 0.3,
        radical_clearance: 0.4,
        radical_sign_width: 1.2,
        radical_rule_thickness: 0.2,
        matrix_column_gap: 0.0,
        matrix_row_gap: 0.0,
        ..LayoutStyle::default()
    };

    // Subscript: shift = 5.0; base(6, 10, 8), script(6, 10, 8) -> ascent 8, descent 5+2=7, h=15.
    let sub = layout_subscript(
        layout(&ident("x"), &style),
        layout(&ident("i"), &style),
        &style,
    );
    assert_invariants(&sub);
    match &sub {
        LayoutBox::Subscript(s) => assert_close(s.shift.0, 5.0, 1e-5),
        other => panic!("expected Subscript, got {other:?}"),
    }
    assert_metrics(&sub, 12.4, 15.0, 8.0);

    // Radical: sign=12.0, gap=3.0, rule=2.0, clearance=4.0 -> radicand_top=6.0.
    // Radicand "x": w=6, h=10, b=8 -> total w=21, h=16, b=14.
    let rad = layout(&call("sqrt", vec![ident("x")]), &style);
    assert_invariants(&rad);
    match &rad {
        LayoutBox::Radical(r) => {
            assert_close(r.sign_width.0, 12.0, 1e-5);
            assert_close(r.gap.0, 3.0, 1e-5);
            assert_close(r.rule_thickness.0, 2.0, 1e-5);
            assert_close(r.clearance.0, 4.0, 1e-5);
        }
        other => panic!("expected Radical, got {other:?}"),
    }
    assert_metrics(&rad, 21.0, 16.0, 14.0);

    // Matrix with zero column and row gaps: 2x2 of 1-char cells (6x10) -> w=12, h=20,
    // b = 10 + (8 - 5) so the grid is centred on the math axis.
    let c = layout(&num(1.0), &style);
    let mat = layout_matrix(&[vec![c.clone(), c.clone()], vec![c.clone(), c]], &style);
    assert_invariants(&mat);
    assert_metrics(&mat, 12.0, 20.0, 13.0);
}

// ---------------------------------------------------------------------------
// 7. Exhaustive to_text and RenderText coverage
// ---------------------------------------------------------------------------

#[test]
fn to_text_covers_every_expr_and_operator_variant_with_exact_strings() {
    assert_eq!(to_text(&num(0.0)), "0");
    assert_eq!(to_text(&num(-3.25)), "-3.25");
    assert_eq!(to_text(&Expr::Bool(true)), "true");
    assert_eq!(to_text(&Expr::Bool(false)), "false");
    assert_eq!(to_text(&Expr::String(String::new())), "\"\"");
    assert_eq!(
        to_text(&Expr::String("a\nb\tc\\d\"e".into())),
        "\"a\\nb\\tc\\\\d\\\"e\""
    );
    assert_eq!(to_text(&affine(20.0, "°C")), "20 °C");
    assert_eq!(to_text(&affine(68.0, "degF")), "68 degF");
    assert_eq!(to_text(&ident("θ_0")), "θ_0");
    assert_eq!(to_text(&neg(neg(ident("x")))), "--x");
    assert_eq!(to_text(&neg(call("sin", vec![ident("x")]))), "-sin(x)");
    assert_eq!(to_text(&not(ident("ok"))), "!ok");
    assert_eq!(
        to_text(&not(cmp(CompareOp::Eq, ident("a"), num(1.0)))),
        "!(a == 1)"
    );

    // All 5 BinOps.
    assert_eq!(to_text(&bin(BinOp::Add, ident("a"), ident("b"))), "(a + b)");
    assert_eq!(to_text(&bin(BinOp::Sub, ident("a"), ident("b"))), "(a - b)");
    assert_eq!(to_text(&bin(BinOp::Mul, ident("a"), ident("b"))), "(a·b)");
    assert_eq!(to_text(&bin(BinOp::Div, ident("a"), ident("b"))), "(a/b)");
    assert_eq!(to_text(&bin(BinOp::Pow, ident("a"), ident("b"))), "(a^b)");

    // All 6 CompareOps.
    assert_eq!(
        to_text(&cmp(CompareOp::Eq, ident("a"), ident("b"))),
        "(a == b)"
    );
    assert_eq!(
        to_text(&cmp(CompareOp::Ne, ident("a"), ident("b"))),
        "(a != b)"
    );
    assert_eq!(
        to_text(&cmp(CompareOp::Lt, ident("a"), ident("b"))),
        "(a < b)"
    );
    assert_eq!(
        to_text(&cmp(CompareOp::Le, ident("a"), ident("b"))),
        "(a <= b)"
    );
    assert_eq!(
        to_text(&cmp(CompareOp::Gt, ident("a"), ident("b"))),
        "(a > b)"
    );
    assert_eq!(
        to_text(&cmp(CompareOp::Ge, ident("a"), ident("b"))),
        "(a >= b)"
    );

    // Both LogicalOps.
    assert_eq!(
        to_text(&logical(LogicalOp::And, ident("p"), ident("q"))),
        "(p && q)"
    );
    assert_eq!(
        to_text(&logical(LogicalOp::Or, ident("p"), ident("q"))),
        "(p || q)"
    );

    // Vectors, matrices (valid + malformed), ranges, indexing.
    assert_eq!(to_text(&Expr::Vector(vec![])), "[]");
    assert_eq!(to_text(&Expr::Vector(vec![num(7.0)])), "[7]");
    assert_eq!(
        to_text(&Expr::Matrix {
            rows: 1,
            cols: 3,
            data: vec![num(1.0), num(2.0), num(3.0)],
        }),
        "[1, 2, 3]"
    );
    assert_eq!(
        to_text(&Expr::Matrix {
            rows: 3,
            cols: 1,
            data: vec![num(1.0), num(2.0), num(3.0)],
        }),
        "[1; 2; 3]"
    );
    assert_eq!(
        to_text(&Expr::Matrix {
            rows: 0,
            cols: 0,
            data: vec![],
        }),
        "[]"
    );
    assert_eq!(
        to_text(&Expr::Matrix {
            rows: usize::MAX,
            cols: 2,
            data: vec![num(1.0), num(2.0)],
        }),
        "[1, 2]"
    );
    assert_eq!(to_text(&range(num(1.0), None, num(10.0))), "1..10");
    assert_eq!(
        to_text(&range(num(1.0), Some(num(3.0)), num(10.0))),
        "1, 3 .. 10"
    );
    assert_eq!(to_text(&index(ident("v"), vec![])), "v[]");
    assert_eq!(
        to_text(&index(
            ident("A"),
            vec![bin(BinOp::Add, ident("i"), num(1.0)), ident("j")],
        )),
        "A[(i + 1), j]"
    );
}

#[test]
fn to_text_and_render_text_trait_cover_every_statement_variant() {
    let def = Statement::Define {
        name: "F".into(),
        expr: bin(
            BinOp::Mul,
            bin(BinOp::Mul, num(3.0), ident("kg")),
            bin(BinOp::Div, num(9.81), bin(BinOp::Pow, ident("s"), num(2.0))),
        ),
    };
    assert_eq!(to_text(&def), "F := ((3·kg)·(9.81/(s^2)))");
    assert_eq!(def.render_text(), to_text(&def));

    let fn_multi = Statement::DefineFunction {
        name: "clamp".into(),
        params: vec!["x".into(), "lo".into(), "hi".into()],
        body: call(
            "min",
            vec![call("max", vec![ident("x"), ident("lo")]), ident("hi")],
        ),
    };
    assert_eq!(
        to_text(&fn_multi),
        "clamp(x, lo, hi) := min(max(x, lo), hi)"
    );
    assert_eq!(fn_multi.render_text(), to_text(&fn_multi));

    let fn_zero = Statement::DefineFunction {
        name: "pi_approx".into(),
        params: vec![],
        body: bin(BinOp::Div, num(22.0), num(7.0)),
    };
    assert_eq!(to_text(&fn_zero), "pi_approx() := (22/7)");

    let eval_stmt = Statement::Evaluate(logical(
        LogicalOp::Or,
        cmp(CompareOp::Lt, ident("x"), num(0.0)),
        cmp(CompareOp::Ge, ident("x"), num(10.0)),
    ));
    assert_eq!(to_text(&eval_stmt), "((x < 0) || (x >= 10))");
    assert_eq!(eval_stmt.render_text(), to_text(&eval_stmt));
}

// ---------------------------------------------------------------------------
// 8. Determinism and recursive uniform font-size scaling properties
// ---------------------------------------------------------------------------

#[test]
fn layout_and_composite_helpers_are_deterministic_across_repeated_calls() {
    let style = LayoutStyle::default();
    let expr = bin(
        BinOp::Add,
        bin(
            BinOp::Div,
            call("sqrt", vec![bin(BinOp::Sub, ident("a"), neg(ident("b")))]),
            bin(
                BinOp::Pow,
                bin(BinOp::Add, ident("c"), num(1.0)),
                ident("n"),
            ),
        ),
        Expr::Vector(vec![
            affine(20.0, "°C"),
            range(num(0.0), Some(num(2.0)), num(8.0)),
        ]),
    );

    let first = layout(&expr, &style);
    for _ in 0..5 {
        assert_eq!(layout(&expr, &style), first);
    }

    let cell_a = layout(&ident("x"), &style);
    let cell_b = layout(&bin(BinOp::Div, num(1.0), num(2.0)), &style);
    let mat_first = layout_matrix(
        &[vec![cell_a.clone(), cell_b.clone()], vec![cell_b.clone()]],
        &style,
    );
    let mat_second = layout_matrix(&[vec![cell_a, cell_b.clone()], vec![cell_b]], &style);
    assert_eq!(mat_first, mat_second);
}

#[test]
fn font_size_scaling_scales_entire_tree_and_all_composite_helpers_uniformly() {
    let base_fs = 12.0_f32;
    let base_style = LayoutStyle::new(base_fs);

    let expr = bin(
        BinOp::Div,
        bin(
            BinOp::Add,
            call("sqrt", vec![bin(BinOp::Mul, ident("a"), neg(ident("b")))]),
            call("sin", vec![ident("x"), num(3.0)]),
        ),
        bin(
            BinOp::Pow,
            bin(BinOp::Sub, ident("c"), ident("d")),
            bin(BinOp::Pow, ident("n"), num(2.0)),
        ),
    );
    let base_expr_box = layout(&expr, &base_style);

    let build_composite = |style: &LayoutStyle| {
        let sub = layout_subscript(
            layout(&ident("x"), style),
            layout(
                &ident("i"),
                &style
                    .clone()
                    .with_font_size(style.font_size * style.script_scale),
            ),
            style,
        );
        let rad = layout_radical(
            layout(&bin(BinOp::Add, ident("a"), ident("b")), style),
            Some(layout(
                &num(3.0),
                &style
                    .clone()
                    .with_font_size(style.font_size * style.script_scale),
            )),
            style,
        );
        let frac = layout_fraction(sub, rad, style);
        layout_matrix(
            &[
                vec![frac.clone(), layout(&ident("y"), style)],
                vec![layout(&bin(BinOp::Pow, ident("z"), num(2.0)), style)],
            ],
            style,
        )
    };
    let base_composite = build_composite(&base_style);

    for factor in [0.25_f32, 0.5, 1.5, 2.0, 3.5, 10.0] {
        let scaled_style = LayoutStyle::new(base_fs * factor);
        let tol = 1e-3 * factor.max(1.0);

        let scaled_expr_box = layout(&expr, &scaled_style);
        assert_invariants(&scaled_expr_box);
        assert_scaled_tree(&base_expr_box, &scaled_expr_box, factor, tol);

        let scaled_composite = build_composite(&scaled_style);
        assert_invariants(&scaled_composite);
        assert_scaled_tree(&base_composite, &scaled_composite, factor, tol);
    }
}
