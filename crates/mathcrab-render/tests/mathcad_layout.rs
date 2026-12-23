use mathcrab_core::{BinOp, CompareOp, Expr, LogicalOp, Statement};
use mathcrab_render::{
    DeterministicShaper, LayoutBox, LayoutOptions, LayoutStyle, PLACEHOLDER_GLYPH, Text, TextRole,
    TextStyle, layout, layout_placeholder, layout_statement, layout_statement_with_options,
    layout_with_options,
};

fn num(v: f64) -> Expr {
    Expr::Number(v)
}

fn ident(name: &str) -> Expr {
    Expr::Ident(name.to_string())
}

fn bin(op: BinOp, lhs: Expr, rhs: Expr) -> Expr {
    Expr::Binary {
        op,
        lhs: Box::new(lhs),
        rhs: Box::new(rhs),
    }
}

fn call(name: &str, args: Vec<Expr>) -> Expr {
    Expr::Call {
        name: name.to_string(),
        args,
    }
}

fn assert_close(actual: f32, expected: f32, tol: f32) {
    assert!(
        (actual - expected).abs() <= tol,
        "expected {expected} ± {tol}, got {actual}"
    );
}

fn assert_invariants(node: &LayoutBox) {
    let m = node.metrics();
    assert!(m.width.0.is_finite() && m.width.0 >= 0.0);
    assert!(m.height.0.is_finite() && m.height.0 >= 0.0);
    assert!(m.baseline.0.is_finite() && m.baseline.0 >= 0.0 && m.baseline.0 <= m.height.0 + 1e-4);

    match node {
        LayoutBox::Text(_) => {}
        LayoutBox::Row(row) => {
            for child in &row.children {
                assert_invariants(child);
            }
        }
        LayoutBox::Fraction(frac) => {
            assert_invariants(&frac.numerator);
            assert_invariants(&frac.denominator);
        }
        LayoutBox::Superscript(sup) => {
            assert_invariants(&sup.base);
            assert_invariants(&sup.script);
        }
        LayoutBox::Subscript(sub) => {
            assert_invariants(&sub.base);
            assert_invariants(&sub.script);
        }
        LayoutBox::Radical(rad) => {
            assert_invariants(&rad.radicand);
            if let Some(index) = &rad.index {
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

fn collect_texts(node: &LayoutBox, out: &mut Vec<Text>) {
    match node {
        LayoutBox::Text(t) => out.push(t.clone()),
        LayoutBox::Row(r) => {
            for child in &r.children {
                collect_texts(child, out);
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
        LayoutBox::Radical(r) => {
            if let Some(idx) = &r.index {
                collect_texts(idx, out);
            }
            collect_texts(&r.radicand, out);
        }
        LayoutBox::Matrix(m) => {
            for row in &m.rows {
                for cell in row {
                    collect_texts(cell, out);
                }
            }
        }
        _ => {}
    }
}

fn text_strings(node: &LayoutBox) -> Vec<String> {
    let mut runs = Vec::new();
    collect_texts(node, &mut runs);
    runs.into_iter().map(|t| t.text.into()).collect()
}

fn is_si_unit(name: &str) -> bool {
    matches!(name, "kg" | "m" | "s" | "N" | "Pa" | "J" | "W" | "°C" | "K")
}

#[test]
fn text_role_and_style_helpers_classify_semantics() {
    assert_eq!(TextRole::default(), TextRole::Operator);
    assert_eq!(
        TextStyle::BOLD,
        TextStyle {
            italic: false,
            bold: true
        }
    );
    assert_eq!(
        TextStyle::BOLD_ITALIC,
        TextStyle {
            italic: true,
            bold: true
        }
    );

    assert_eq!(
        TextStyle::for_role(TextRole::Variable, true),
        TextStyle::ITALIC
    );
    assert_eq!(
        TextStyle::for_role(TextRole::Variable, false),
        TextStyle::NORMAL
    );
    for upright_role in [
        TextRole::Number,
        TextRole::Operator,
        TextRole::Function,
        TextRole::StringLiteral,
        TextRole::Placeholder,
    ] {
        assert_eq!(TextStyle::for_role(upright_role, true), TextStyle::NORMAL);
    }
    // Mathcad Prime labels units bold italic and keywords bold upright.
    assert_eq!(
        TextStyle::for_role(TextRole::Unit, true),
        TextStyle::BOLD_ITALIC
    );
    assert_eq!(
        TextStyle::for_role(TextRole::Keyword, true),
        TextStyle::BOLD
    );

    let unit_pred = is_si_unit;
    assert_eq!(
        TextStyle::infer_role("x", TextStyle::ITALIC),
        TextRole::Variable
    );
    assert_eq!(
        TextStyle::infer_role("42.5", TextStyle::NORMAL),
        TextRole::Number
    );
    assert_eq!(
        TextStyle::infer_role("-7", TextStyle::NORMAL),
        TextRole::Number
    );
    assert_eq!(
        TextStyle::infer_role("true", TextStyle::NORMAL),
        TextRole::Keyword
    );
    assert_eq!(
        TextStyle::infer_role("\"hello\"", TextStyle::NORMAL),
        TextRole::StringLiteral
    );
    assert_eq!(
        TextStyle::infer_role("+", TextStyle::NORMAL),
        TextRole::Operator
    );
    assert_eq!(
        TextStyle::infer_role(":=", TextStyle::NORMAL),
        TextRole::Operator
    );
    assert_eq!(
        TextStyle::infer_role("sin", TextStyle::NORMAL),
        TextRole::Function
    );
    assert_eq!(
        TextStyle::infer_role("°C", TextStyle::NORMAL),
        TextRole::Unit
    );
    assert_eq!(
        TextStyle::infer_role_with("kg", TextStyle::BOLD_ITALIC, Some(&unit_pred)),
        TextRole::Unit
    );
    // Light runs spelled like a unit (`min(…)`, the `T` of `Aᵀ`) are not units.
    assert_eq!(
        TextStyle::infer_role_with("kg", TextStyle::NORMAL, Some(&unit_pred)),
        TextRole::Function
    );
    assert_eq!(
        TextStyle::infer_role_with("sin", TextStyle::NORMAL, Some(&unit_pred)),
        TextRole::Function
    );
    assert_eq!(
        TextStyle::infer_role(PLACEHOLDER_GLYPH, TextStyle::NORMAL),
        TextRole::Placeholder
    );
}

#[test]
fn placeholder_box_has_expected_metrics_and_slot_id() {
    let style = LayoutStyle::new(20.0);
    let slot = layout_placeholder(&style, Some(3));
    assert_invariants(&slot);
    assert!(slot.is_placeholder());
    assert_close(slot.width().0, 14.0, 1e-4); // 0.7 em
    assert_close(slot.height().0, 18.0, 1e-4); // 0.9 em
    assert_close(slot.baseline().0, 15.0, 1e-4); // 0.75 em

    match &slot {
        LayoutBox::Text(text) => {
            assert_eq!(text.text, PLACEHOLDER_GLYPH);
            assert_eq!(text.style, TextStyle::NORMAL);
            assert!(text.is_placeholder());
            assert_eq!(text.placeholder_slot_id(), Some(3));
            assert_eq!(text.role(), TextRole::Placeholder);
        }
        other => panic!("expected Text-backed placeholder, got {other:?}"),
    }

    let anon = layout_placeholder(&style, None);
    assert!(anon.is_placeholder());
    if let LayoutBox::Text(text) = &anon {
        assert_eq!(text.placeholder_slot_id(), None);
        assert_eq!(text.source, None);
    }

    // Non-finite font sizes clamp safely to zero.
    let bad = layout_placeholder(&LayoutStyle::new(f32::NAN), Some(1));
    assert_invariants(&bad);
    assert_eq!(bad.width().0, 0.0);
    assert_eq!(bad.height().0, 0.0);
}

#[test]
fn matrix_and_vector_layout_as_bracketed_2d_grids() {
    let style = LayoutStyle::default();
    let shaper = DeterministicShaper::default();

    let mat = Expr::Matrix {
        rows: 2,
        cols: 2,
        data: vec![num(1.0), num(2.0), num(3.0), num(4.0)],
    };
    let laid = layout_with_options(&mat, &style, &shaper, LayoutOptions::default());
    assert_invariants(&laid);
    match &laid {
        LayoutBox::Row(row) => {
            assert_eq!(row.children.len(), 3);
            assert_eq!(text_strings(&row.children[0]), vec!["["]);
            assert_eq!(text_strings(&row.children[2]), vec!["]"]);
            match &row.children[1] {
                LayoutBox::Matrix(grid) => {
                    assert_eq!(grid.rows.len(), 2);
                    assert_eq!(grid.rows[0].len(), 2);
                    assert_eq!(grid.rows[1].len(), 2);
                    assert_eq!(grid.column_widths.len(), 2);
                    assert_eq!(grid.row_heights.len(), 2);
                }
                other => panic!("expected inner Matrix, got {other:?}"),
            }
        }
        other => panic!("expected bracketed Row around Matrix, got {other:?}"),
    }
    assert_eq!(text_strings(&laid), vec!["[", "1", "2", "3", "4", "]"]);

    // Column vector: 3 rows x 1 column inside brackets.
    let vec_expr = Expr::Vector(vec![num(1.0), num(2.0), num(3.0)]);
    let laid_vec = layout_with_options(&vec_expr, &style, &shaper, LayoutOptions::default());
    assert_invariants(&laid_vec);
    match &laid_vec {
        LayoutBox::Row(row) => {
            assert_eq!(row.children.len(), 3);
            match &row.children[1] {
                LayoutBox::Matrix(grid) => {
                    assert_eq!(grid.rows.len(), 3);
                    assert!(grid.rows.iter().all(|r| r.len() == 1));
                }
                other => panic!("expected column Matrix for Vector, got {other:?}"),
            }
        }
        other => panic!("expected bracketed Row for Vector, got {other:?}"),
    }

    // Malformed and empty matrices never panic.
    for edge in [
        Expr::Vector(vec![]),
        Expr::Matrix {
            rows: 0,
            cols: 2,
            data: vec![],
        },
        Expr::Matrix {
            rows: usize::MAX,
            cols: 2,
            data: vec![num(1.0), num(2.0)],
        },
    ] {
        let laid_edge = layout_with_options(&edge, &style, &shaper, LayoutOptions::default());
        assert_invariants(&laid_edge);
    }
}

#[test]
fn index_layout_uses_subscript_in_script_scale() {
    let style = LayoutStyle::new(12.0);
    let shaper = DeterministicShaper::default();

    let single = Expr::Index {
        target: Box::new(ident("v")),
        indices: vec![num(0.0)],
    };
    let laid = layout_with_options(&single, &style, &shaper, LayoutOptions::default());
    assert_invariants(&laid);
    match &laid {
        LayoutBox::Subscript(sub) => {
            assert_eq!(text_strings(&sub.base), vec!["v"]);
            match sub.script.as_ref() {
                LayoutBox::Text(t) => {
                    assert_eq!(t.text, "0");
                    assert_close(t.font_size, 12.0 * 0.7, 1e-4);
                }
                other => panic!("expected script Text, got {other:?}"),
            }
        }
        other => panic!("expected Subscript, got {other:?}"),
    }

    let multi = Expr::Index {
        target: Box::new(ident("A")),
        indices: vec![ident("i"), ident("j")],
    };
    let laid_multi = layout_with_options(&multi, &style, &shaper, LayoutOptions::default());
    assert_invariants(&laid_multi);
    match &laid_multi {
        LayoutBox::Subscript(sub) => {
            assert_eq!(text_strings(&sub.base), vec!["A"]);
            assert_eq!(text_strings(&sub.script), vec!["i", ", ", "j"]);
            let mut runs = Vec::new();
            collect_texts(&sub.script, &mut runs);
            for run in runs {
                assert_close(run.font_size, 12.0 * 0.7, 1e-4);
            }
        }
        other => panic!("expected Subscript for multi-index, got {other:?}"),
    }

    // Compound target gets parenthesized.
    let compound = Expr::Index {
        target: Box::new(bin(BinOp::Add, ident("A"), ident("B"))),
        indices: vec![num(1.0)],
    };
    let laid_compound = layout_with_options(&compound, &style, &shaper, LayoutOptions::default());
    assert_invariants(&laid_compound);
    assert_eq!(
        text_strings(&laid_compound),
        vec!["(", "A", "+", "B", ")", "1"]
    );
}

#[test]
fn compare_logical_not_and_range_use_typographic_glyphs() {
    let style = LayoutStyle::default();
    let shaper = DeterministicShaper::default();
    let opts = LayoutOptions::default();

    let compare_cases = [
        (CompareOp::Eq, "="),
        (CompareOp::Ne, "≠"),
        (CompareOp::Lt, "<"),
        (CompareOp::Le, "≤"),
        (CompareOp::Gt, ">"),
        (CompareOp::Ge, "≥"),
    ];
    for (op, expected_glyph) in compare_cases {
        let expr = Expr::Compare {
            op,
            lhs: Box::new(ident("x")),
            rhs: Box::new(num(5.0)),
        };
        let laid = layout_with_options(&expr, &style, &shaper, opts);
        assert_invariants(&laid);
        assert_eq!(text_strings(&laid), vec!["x", expected_glyph, "5"]);
    }

    let and_expr = Expr::Logical {
        op: LogicalOp::And,
        lhs: Box::new(ident("p")),
        rhs: Box::new(Expr::Logical {
            op: LogicalOp::Or,
            lhs: Box::new(ident("q")),
            rhs: Box::new(ident("r")),
        }),
    };
    let laid_and = layout_with_options(&and_expr, &style, &shaper, opts);
    assert_invariants(&laid_and);
    assert_eq!(
        text_strings(&laid_and),
        vec!["p", "∧", "(", "q", "∨", "r", ")"]
    );

    let not_flag = Expr::Not(Box::new(ident("flag")));
    let laid_not = layout_with_options(&not_flag, &style, &shaper, opts);
    assert_invariants(&laid_not);
    assert_eq!(text_strings(&laid_not), vec!["¬", "flag"]);

    let not_and = Expr::Not(Box::new(Expr::Logical {
        op: LogicalOp::And,
        lhs: Box::new(ident("p")),
        rhs: Box::new(ident("q")),
    }));
    let laid_not_and = layout_with_options(&not_and, &style, &shaper, opts);
    assert_invariants(&laid_not_and);
    assert_eq!(
        text_strings(&laid_not_and),
        vec!["¬", "(", "p", "∧", "q", ")"]
    );

    let simple_range = Expr::Range {
        start: Box::new(num(0.0)),
        next: None,
        end: Box::new(num(10.0)),
    };
    assert_eq!(
        text_strings(&layout_with_options(&simple_range, &style, &shaper, opts)),
        vec!["0", "..", "10"]
    );

    let stepped_range = Expr::Range {
        start: Box::new(num(0.0)),
        next: Some(Box::new(num(2.0))),
        end: Box::new(num(10.0)),
    };
    assert_eq!(
        text_strings(&layout_with_options(&stepped_range, &style, &shaper, opts)),
        vec!["0", ", ", "2", "..", "10"]
    );
}

#[test]
fn affine_quantity_abs_nthroot_bool_and_string_layout() {
    let style = LayoutStyle::new(12.0);
    let shaper = DeterministicShaper::default();
    let opts = LayoutOptions::default();

    let temp = Expr::AffineQuantity {
        value: 20.0,
        unit: "°C".to_string(),
    };
    let laid_temp = layout_with_options(&temp, &style, &shaper, opts);
    assert_invariants(&laid_temp);
    let mut temp_runs = Vec::new();
    collect_texts(&laid_temp, &mut temp_runs);
    assert_eq!(temp_runs.len(), 3);
    assert_eq!(temp_runs[0].text, "20");
    assert_eq!(temp_runs[0].role(), TextRole::Number);
    assert_eq!(temp_runs[1].text, "\u{2009}");
    assert_eq!(temp_runs[2].text, "°C");
    assert_eq!(temp_runs[2].style, TextStyle::BOLD_ITALIC);
    assert_eq!(temp_runs[2].role(), TextRole::Unit);

    // abs(x) -> |x|
    let abs_expr = call("abs", vec![ident("x")]);
    let laid_abs = layout_with_options(&abs_expr, &style, &shaper, opts);
    assert_invariants(&laid_abs);
    assert_eq!(text_strings(&laid_abs), vec!["|", "x", "|"]);

    // Wrong arity abs stays ordinary call.
    let abs_two = call("abs", vec![ident("x"), num(2.0)]);
    assert_eq!(
        text_strings(&layout_with_options(&abs_two, &style, &shaper, opts)),
        vec!["abs", "(", "x", ", ", "2", ")"]
    );

    // nthroot(3, 8) -> indexed Radical with script-scaled index.
    let cube_root = call("nthroot", vec![num(3.0), num(8.0)]);
    let laid_root = layout_with_options(&cube_root, &style, &shaper, opts);
    assert_invariants(&laid_root);
    match &laid_root {
        LayoutBox::Radical(rad) => {
            let idx = rad.index.as_ref().expect("nthroot should have index");
            match idx.as_ref() {
                LayoutBox::Text(t) => {
                    assert_eq!(t.text, "3");
                    assert_close(t.font_size, 12.0 * 0.7, 1e-4);
                }
                other => panic!("expected Text index, got {other:?}"),
            }
            assert_eq!(text_strings(&rad.radicand), vec!["8"]);
        }
        other => panic!("expected Radical for nthroot, got {other:?}"),
    }

    // Bool and String runs.
    let b = layout_with_options(&Expr::Bool(true), &style, &shaper, opts);
    assert_invariants(&b);
    if let LayoutBox::Text(t) = b {
        assert_eq!(t.text, "true");
        assert_eq!(t.style, TextStyle::BOLD);
        assert_eq!(t.role(), TextRole::Keyword);
    } else {
        panic!("expected Text for Bool");
    }

    let s = layout_with_options(&Expr::String("load".to_string()), &style, &shaper, opts);
    assert_invariants(&s);
    if let LayoutBox::Text(t) = s {
        assert_eq!(t.text, "\"load\"");
        assert_eq!(t.style, TextStyle::NORMAL);
        assert_eq!(t.role(), TextRole::StringLiteral);
    } else {
        panic!("expected Text for String");
    }
}

#[test]
fn unit_predicate_styles_units_upright_and_uses_thin_space_for_number_unit_mul() {
    let style = LayoutStyle::default();
    let shaper = DeterministicShaper::default();
    let unit_pred = is_si_unit;
    let opts = LayoutOptions::with_unit_predicate(&unit_pred);

    // 75 * kg -> "75", "\u{2009}", "kg" (upright)
    let mass = bin(BinOp::Mul, num(75.0), ident("kg"));
    let laid_mass = layout_with_options(&mass, &style, &shaper, opts);
    assert_invariants(&laid_mass);
    let mut runs = Vec::new();
    collect_texts(&laid_mass, &mut runs);
    assert_eq!(runs.len(), 3);
    assert_eq!(runs[0].text, "75");
    assert_eq!(runs[0].style, TextStyle::NORMAL);
    assert_eq!(runs[1].text, "\u{2009}");
    assert_eq!(runs[2].text, "kg");
    assert_eq!(runs[2].style, TextStyle::BOLD_ITALIC);
    assert_eq!(runs[2].role_with(Some(&unit_pred)), TextRole::Unit);

    // 9.81 * (m / s^2) -> thin space before compound unit fraction, upright m and s.
    let accel = bin(
        BinOp::Mul,
        num(9.81),
        bin(
            BinOp::Div,
            ident("m"),
            bin(BinOp::Pow, ident("s"), num(2.0)),
        ),
    );
    let laid_accel = layout_with_options(&accel, &style, &shaper, opts);
    assert_invariants(&laid_accel);
    let mut accel_runs = Vec::new();
    collect_texts(&laid_accel, &mut accel_runs);
    assert_eq!(
        accel_runs
            .iter()
            .map(|r| r.text.as_str())
            .collect::<Vec<_>>(),
        vec!["9.81", "\u{2009}", "m", "s", "2"]
    );
    assert_eq!(accel_runs[2].style, TextStyle::BOLD_ITALIC);
    assert_eq!(accel_runs[3].style, TextStyle::BOLD_ITALIC);

    // Variable * variable and number * variable still use middle dot and italic variable.
    let var_mul = bin(BinOp::Mul, num(2.0), ident("x"));
    let laid_var = layout_with_options(&var_mul, &style, &shaper, opts);
    let mut var_runs = Vec::new();
    collect_texts(&laid_var, &mut var_runs);
    assert_eq!(
        var_runs.iter().map(|r| r.text.as_str()).collect::<Vec<_>>(),
        vec!["2", "·", "x"]
    );
    assert_eq!(var_runs[2].style, TextStyle::ITALIC);
    assert_eq!(var_runs[2].role_with(Some(&unit_pred)), TextRole::Variable);

    // Legacy layout() remains unchanged.
    assert_eq!(text_strings(&layout(&mass, &style)), vec!["75", "·", "kg"]);
}

#[test]
fn layout_statement_with_options_aligns_define_function_and_evaluate() {
    let style = LayoutStyle::new(12.0);
    let shaper = DeterministicShaper::default();
    let unit_pred = is_si_unit;
    let opts = LayoutOptions::with_unit_predicate(&unit_pred);

    // F := 3 / 4 -> single baseline-aligned Row with italic F, :=, and Fraction.
    let def_stmt = Statement::Define {
        name: "F".to_string(),
        expr: bin(BinOp::Div, num(3.0), num(4.0)),
    };
    let laid_def = layout_statement_with_options(&def_stmt, &style, &shaper, opts);
    assert_invariants(&laid_def);
    match &laid_def {
        LayoutBox::Row(row) => {
            assert_eq!(row.children.len(), 3);
            match &row.children[0] {
                LayoutBox::Text(t) => {
                    assert_eq!(t.text, "F");
                    assert_eq!(t.style, TextStyle::ITALIC);
                }
                other => panic!("expected italic variable Text, got {other:?}"),
            }
            assert_eq!(text_strings(&row.children[1]), vec![":="]);
            assert!(matches!(row.children[2], LayoutBox::Fraction(_)));
            // Row baseline is at least as tall as the fraction baseline.
            assert!(row.metrics.baseline.0 >= row.children[2].baseline().0 - 1e-4);
        }
        other => panic!("expected Row for Define statement, got {other:?}"),
    }

    // f(x, y) := x^2 + y
    let fn_stmt = Statement::DefineFunction {
        name: "f".to_string(),
        params: vec!["x".to_string(), "y".to_string()],
        body: bin(
            BinOp::Add,
            bin(BinOp::Pow, ident("x"), num(2.0)),
            ident("y"),
        ),
    };
    let laid_fn = layout_statement_with_options(&fn_stmt, &style, &shaper, opts);
    assert_invariants(&laid_fn);
    let mut fn_runs = Vec::new();
    collect_texts(&laid_fn, &mut fn_runs);
    assert_eq!(
        fn_runs.iter().map(|r| r.text.as_str()).collect::<Vec<_>>(),
        vec!["f", "(", "x", ", ", "y", ")", ":=", "x", "2", "+", "y"]
    );
    assert_eq!(fn_runs[0].style, TextStyle::ITALIC); // user functions look like variables
    assert_eq!(fn_runs[2].style, TextStyle::ITALIC); // italic param x
    assert_eq!(fn_runs[4].style, TextStyle::ITALIC); // italic param y

    // Evaluate delegates directly to expression layout.
    let eval_stmt = Statement::Evaluate(bin(BinOp::Mul, num(10.0), ident("N")));
    let laid_eval = layout_statement_with_options(&eval_stmt, &style, &shaper, opts);
    assert_invariants(&laid_eval);
    assert_eq!(text_strings(&laid_eval), vec!["10", "\u{2009}", "N"]);

    // Convenience layout_statement works with default options.
    let convenience = layout_statement(&def_stmt, &style);
    assert_invariants(&convenience);
    assert_eq!(text_strings(&convenience), vec!["F", ":=", "3", "4"]);
}
