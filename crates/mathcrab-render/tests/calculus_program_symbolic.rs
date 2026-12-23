//! WP-31 render tests for 2D calculus, programming, extended operator notation
//! and symbolic evaluation boxes.

use mathcrab_core::{
    BinOp, CompareOp, ConditionalBranchKind, Expr, IntegralAlgorithm, IterationBounds,
    LimitDirection, LogicalOp, ProgramStep, Statement, SymbolicKeyword,
};
use mathcrab_render::{
    AccentKind, DeterministicShaper, LayoutBox, LayoutOptions, LayoutStyle, Metrics, layout_matrix,
    layout_statement, layout_statement_with_options, layout_symbolic_eval, layout_with_options,
};

fn num(v: f64) -> Expr {
    Expr::Number(v)
}
fn id(name: &str) -> Expr {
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
fn assert_invariants(node: &LayoutBox) {
    let m = node.metrics();
    assert!(m.width.0.is_finite() && m.width.0 >= 0.0);
    assert!(m.height.0.is_finite() && m.height.0 >= 0.0);
    assert!(m.baseline.0.is_finite() && m.baseline.0 >= 0.0);
    assert!(m.baseline.0 <= m.height.0 + 1e-4, "{m:?}");
    match node {
        LayoutBox::Text(text) => {
            assert!(text.font_size.is_finite() && text.font_size >= 0.0);
        }
        LayoutBox::Row(row) => {
            for child in &row.children {
                assert_invariants(child);
            }
        }
        LayoutBox::Fraction(f) => {
            assert_invariants(&f.numerator);
            assert_invariants(&f.denominator);
        }
        LayoutBox::Superscript(s) => {
            assert_invariants(&s.base);
            assert_invariants(&s.script);
        }
        LayoutBox::Subscript(s) => {
            assert_invariants(&s.base);
            assert_invariants(&s.script);
        }
        LayoutBox::Radical(r) => {
            assert_invariants(&r.radicand);
            if let Some(index) = &r.index {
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
        LayoutBox::Accent(accent) => {
            assert_invariants(&accent.child);
            assert!(accent.clearance.0 >= 0.0);
            assert!(accent.rule_thickness.0 >= 0.0);
        }
        LayoutBox::Derivative(d) => {
            assert_invariants(&d.numerator);
            assert_invariants(&d.denominator);
            assert_invariants(&d.body);
            assert!(d.gap.0 >= 0.0 && d.rule_thickness.0 >= 0.0);
        }
        LayoutBox::Integral(i) => {
            assert_invariants(&i.symbol);
            if let Some(upper) = &i.upper {
                assert_invariants(upper);
            }
            if let Some(lower) = &i.lower {
                assert_invariants(lower);
            }
            assert_invariants(&i.integrand);
            assert_invariants(&i.differential);
        }
        LayoutBox::BigOperator(b) => {
            assert_invariants(&b.symbol);
            if let Some(upper) = &b.upper {
                assert_invariants(upper);
            }
            if let Some(lower) = &b.lower {
                assert_invariants(lower);
            }
            assert_invariants(&b.body);
        }
        LayoutBox::Limit(l) => {
            assert_invariants(&l.label);
            assert_invariants(&l.condition);
            assert_invariants(&l.body);
        }
        LayoutBox::Program(p) => {
            for line in &p.lines {
                assert_invariants(&line.content);
            }
        }
        LayoutBox::Symbolic(s) => {
            if let Some(lhs) = &s.lhs {
                assert_invariants(lhs);
            }
            for keyword in &s.keywords {
                assert_invariants(keyword);
            }
            assert_invariants(&s.arrow);
            if let Some(result) = &s.result {
                assert_invariants(result);
            }
        }
    }
}

fn collect_texts(node: &LayoutBox, out: &mut Vec<String>) {
    match node {
        LayoutBox::Text(t) => out.push(t.text.to_string()),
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
            if let Some(index) = &r.index {
                collect_texts(index, out);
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
        LayoutBox::Accent(a) => collect_texts(&a.child, out),
        LayoutBox::Derivative(d) => {
            collect_texts(&d.numerator, out);
            collect_texts(&d.denominator, out);
            collect_texts(&d.body, out);
        }
        LayoutBox::Integral(i) => {
            collect_texts(&i.symbol, out);
            if let Some(upper) = &i.upper {
                collect_texts(upper, out);
            }
            if let Some(lower) = &i.lower {
                collect_texts(lower, out);
            }
            collect_texts(&i.integrand, out);
            collect_texts(&i.differential, out);
        }
        LayoutBox::BigOperator(b) => {
            collect_texts(&b.symbol, out);
            if let Some(upper) = &b.upper {
                collect_texts(upper, out);
            }
            if let Some(lower) = &b.lower {
                collect_texts(lower, out);
            }
            collect_texts(&b.body, out);
        }
        LayoutBox::Limit(l) => {
            collect_texts(&l.label, out);
            collect_texts(&l.condition, out);
            collect_texts(&l.body, out);
        }
        LayoutBox::Program(p) => {
            for line in &p.lines {
                collect_texts(&line.content, out);
            }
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
fn layout_rich(expr: &Expr, style: &LayoutStyle) -> LayoutBox {
    let shaper = DeterministicShaper::default();
    layout_with_options(expr, style, &shaper, LayoutOptions::default())
}

#[test]
fn calculus_boxes_have_real_2d_geometry_and_glyphs() {
    let style = LayoutStyle::new(12.0);
    let integral_expr = Expr::Integral {
        var: "x".into(),
        lower: Box::new(num(0.0)),
        upper: Box::new(num(1.0)),
        body: Box::new(bin(BinOp::Pow, id("x"), num(2.0))),
        algorithm: IntegralAlgorithm::Auto,
    };
    let integral = layout_rich(&integral_expr, &style);
    assert_invariants(&integral);
    let LayoutBox::Integral(ref ibox) = integral else {
        panic!("expected Integral box, got {integral:?}");
    };
    assert!(ibox.symbol.metrics().height.0 > style.font_size * 2.0);
    let itexts = texts(&integral);
    assert!(itexts.iter().any(|t| t == "∫"));
    assert!(itexts.iter().any(|t| t == "d"));
    assert!(itexts.iter().any(|t| t == "x"));
    assert!(itexts.iter().any(|t| t == "0"));
    assert!(itexts.iter().any(|t| t == "1"));
    // Integral is visibly taller than ordinary single-line text.
    assert!(integral.height().0 > style.font_size * 2.0);

    let derivative_expr = Expr::Derivative {
        var: "x".into(),
        order: Some(Box::new(num(2.0))),
        body: Box::new(bin(BinOp::Pow, id("x"), num(3.0))),
    };
    let derivative = layout_rich(&derivative_expr, &style);
    assert_invariants(&derivative);
    assert!(matches!(derivative, LayoutBox::Derivative(_)));
    let dtexts = texts(&derivative);
    assert!(dtexts.iter().any(|t| t == "d"));
    assert!(dtexts.iter().any(|t| t == "x"));
    assert!(dtexts.iter().any(|t| t == "2"));
    assert!(dtexts.iter().any(|t| t == "3"));

    let partial_expr = Expr::PartialDerivative {
        var: "y".into(),
        order: None,
        body: Box::new(bin(BinOp::Mul, id("x"), id("y"))),
    };
    let partial = layout_rich(&partial_expr, &style);
    assert_invariants(&partial);
    assert!(texts(&partial).iter().any(|t| t == "∂"));
    assert!(texts(&partial).iter().any(|t| t == "y"));

    let sum_expr = Expr::Summation {
        var: "k".into(),
        bounds: IterationBounds::Bounds {
            lower: Box::new(num(1.0)),
            upper: Box::new(num(5.0)),
        },
        body: Box::new(bin(BinOp::Pow, id("k"), num(2.0))),
    };
    let sum_box = layout_rich(&sum_expr, &style);
    assert_invariants(&sum_box);
    assert!(matches!(sum_box, LayoutBox::BigOperator(_)));
    assert!(texts(&sum_box).iter().any(|t| t == "∑"));
    assert!(texts(&sum_box).iter().any(|t| t == "5"));
    assert!(texts(&sum_box).iter().any(|t| t == "k"));
    assert!(texts(&sum_box).iter().any(|t| t == "="));
    assert!(texts(&sum_box).iter().any(|t| t == "1"));
    assert!(sum_box.width().0 > style.font_size * 2.5);

    let product_expr = Expr::Product {
        var: "k".into(),
        bounds: IterationBounds::Range(Box::new(Expr::Range {
            start: Box::new(num(1.0)),
            next: None,
            end: Box::new(num(5.0)),
        })),
        body: Box::new(id("k")),
    };
    let product_box = layout_rich(&product_expr, &style);
    assert_invariants(&product_box);
    assert!(texts(&product_box).iter().any(|t| t == "∏"));
    assert!(texts(&product_box).iter().any(|t| t == "∈"));

    let limit_expr = Expr::Limit {
        var: "x".into(),
        target: Box::new(num(0.0)),
        direction: LimitDirection::TwoSided,
        body: Box::new(bin(BinOp::Div, call("sin", vec![id("x")]), id("x"))),
    };
    let limit = layout_rich(&limit_expr, &style);
    assert_invariants(&limit);
    assert!(matches!(limit, LayoutBox::Limit(_)));
    let ltexts = texts(&limit);
    assert!(ltexts.iter().any(|t| t == "lim"));
    assert!(ltexts.iter().any(|t| t == "→"));
    assert!(limit.height().0 > style.font_size * 1.5);

    let right_limit_expr = Expr::Limit {
        var: "x".into(),
        target: Box::new(num(0.0)),
        direction: LimitDirection::Right,
        body: Box::new(id("x")),
    };
    assert!(
        texts(&layout_rich(&right_limit_expr, &style))
            .iter()
            .any(|t| t == "⁺")
    );

    let gradient_expr = Expr::Gradient {
        vars: vec!["x".into(), "y".into()],
        body: Box::new(bin(
            BinOp::Add,
            bin(BinOp::Pow, id("x"), num(2.0)),
            bin(BinOp::Pow, id("y"), num(2.0)),
        )),
    };
    let gradient = layout_rich(&gradient_expr, &style);
    assert_invariants(&gradient);
    assert!(texts(&gradient).iter().any(|t| t == "∇"));
    assert!(texts(&gradient).iter().any(|t| t == "x"));
    assert!(texts(&gradient).iter().any(|t| t == "y"));

    // Geometry scales uniformly with style font size.
    let big = layout_rich(&integral_expr, &LayoutStyle::new(24.0));
    assert!((big.height().0 - integral.height().0 * 2.0).abs() < 1e-2);
    assert!((big.width().0 - integral.width().0 * 2.0).abs() < 1e-2);
    assert!((big.baseline().0 - integral.baseline().0 * 2.0).abs() < 1e-2);
}

#[test]
fn extended_operator_notation_renders_superscripts_accents_bars_and_bold_equality() {
    let style = LayoutStyle::new(12.0);
    for expr in [
        Expr::factorial(num(5.0)),
        Expr::percent(num(50.0)),
        Expr::matrix_transpose(id("M")),
        Expr::matrix_inverse(id("M")),
        Expr::conjugate(id("z")),
        Expr::vectorize(id("v")),
        Expr::cross(id("u"), id("v")),
        Expr::polar(id("r"), id("θ")),
        Expr::xor(Expr::Bool(true), Expr::Bool(false)),
        Expr::element_of(id("x"), id("s")),
        Expr::Call {
            name: "det".into(),
            args: vec![id("M")],
        },
        Expr::matrix_column(id("M"), num(2.0)),
        Expr::matrix_row(id("M"), num(1.0)),
        Expr::vector_sum(id("v")),
    ] {
        let laid = layout_rich(&expr, &style);
        assert_invariants(&laid);
        assert!(laid.width().0 > 0.0);
    }

    let factorial = layout_rich(&Expr::factorial(num(5.0)), &style);
    assert_eq!(texts(&factorial), vec!["5", "!"]);
    let percent = layout_rich(&Expr::percent(num(50.0)), &style);
    assert_eq!(texts(&percent), vec!["50", "%"]);
    let transpose = layout_rich(&Expr::matrix_transpose(id("M")), &style);
    assert!(matches!(transpose, LayoutBox::Superscript(_)));
    assert_eq!(texts(&transpose), vec!["M", "T"]);
    let conjugate = layout_rich(&Expr::conjugate(id("x")), &style);
    assert!(matches!(
        conjugate,
        LayoutBox::Accent(ref accent) if accent.kind == AccentKind::Conjugate
    ));
    let vectorize = layout_rich(&Expr::vectorize(id("x")), &style);
    assert!(matches!(
        vectorize,
        LayoutBox::Accent(ref accent) if accent.kind == AccentKind::Vectorize
    ));
    let column = layout_rich(&Expr::matrix_column(id("M"), num(2.0)), &style);
    let column_texts = texts(&column);
    assert!(column_texts.iter().any(|t| t == "⟨"));
    assert!(column_texts.iter().any(|t| t == "⟩"));
    let polar = layout_rich(&Expr::polar(id("r"), id("θ")), &style);
    assert!(texts(&polar).contains(&"∠".to_string()));
    let cross = layout_rich(&Expr::cross(id("u"), id("v")), &style);
    assert!(texts(&cross).contains(&"×".to_string()));
    let xor = layout_rich(&Expr::xor(Expr::Bool(true), Expr::Bool(false)), &style);
    assert!(texts(&xor).contains(&"⊕".to_string()));
    let element_of = layout_rich(&Expr::element_of(id("x"), id("s")), &style);
    assert!(texts(&element_of).contains(&"∈".to_string()));

    let equality = layout_rich(
        &Expr::Compare {
            op: CompareOp::Eq,
            lhs: Box::new(id("x")),
            rhs: Box::new(num(1.0)),
        },
        &style,
    );
    let eq_text = texts(&equality);
    assert_eq!(eq_text, vec!["x", "=", "1"]);
    // Equality operator carries the bold style requested for Mathcad boolean `=`.
    fn find_style(node: &LayoutBox, glyph: &str) -> Option<mathcrab_render::TextStyle> {
        match node {
            LayoutBox::Text(t) if t.text == glyph => Some(t.style),
            LayoutBox::Row(r) => r.children.iter().find_map(|child| find_style(child, glyph)),
            _ => None,
        }
    }
    assert_eq!(
        find_style(&equality, "="),
        Some(mathcrab_render::TextStyle::BOLD)
    );

    let global = layout_statement(
        &Statement::GlobalDefine {
            name: "g".into(),
            expr: num(9.81),
        },
        &style,
    );
    assert_invariants(&global);
    assert_eq!(texts(&global), vec!["g", "≡", "9.81"]);
}

#[test]
fn program_block_renders_vertical_bar_upright_keywords_indentation_and_arrow() {
    let style = LayoutStyle::new(12.0);
    let program = Expr::Program(vec![
        ProgramStep::LocalAssign {
            target: id("x"),
            expr: num(1.0),
        },
        ProgramStep::If {
            condition: Expr::Compare {
                op: CompareOp::Gt,
                lhs: Box::new(id("x")),
                rhs: Box::new(num(0.0)),
            },
            then_body: vec![ProgramStep::Return(id("x"))],
            branches: vec![
                mathcrab_core::ConditionalBranch::else_if(
                    Expr::Compare {
                        op: CompareOp::Eq,
                        lhs: Box::new(id("x")),
                        rhs: Box::new(num(0.0)),
                    },
                    vec![ProgramStep::Return(num(0.0))],
                ),
                mathcrab_core::ConditionalBranch::also_if(
                    Expr::Compare {
                        op: CompareOp::Gt,
                        lhs: Box::new(id("y")),
                        rhs: Box::new(num(0.0)),
                    },
                    vec![ProgramStep::LocalAssign {
                        target: id("x"),
                        expr: bin(BinOp::Add, id("x"), num(1.0)),
                    }],
                ),
            ],
            else_body: Some(vec![ProgramStep::Return(num(-1.0))]),
        },
        ProgramStep::For {
            var: "k".into(),
            iterable: Expr::Range {
                start: Box::new(num(1.0)),
                next: None,
                end: Box::new(id("n")),
            },
            body: vec![ProgramStep::Break],
        },
        ProgramStep::While {
            condition: id("ok"),
            body: vec![ProgramStep::Continue],
        },
        ProgramStep::Try {
            body: vec![ProgramStep::Expr(id("a"))],
            on_error: vec![ProgramStep::Expr(id("b"))],
        },
    ]);
    let laid = layout_rich(&program, &style);
    assert_invariants(&laid);
    let LayoutBox::Program(ref pbox) = laid else {
        panic!("expected Program box, got {laid:?}");
    };
    assert!(pbox.lines.len() >= 12);
    assert!(pbox.bar_width.0 > 0.0);
    assert!(pbox.indent_width.0 > 0.0);
    // Indented body steps are present.
    assert!(pbox.lines.iter().any(|line| line.indent == 1));
    assert!(pbox.lines.iter().any(|line| line.indent == 0));
    let texts = texts(&laid);
    for keyword in [
        "if", "else if", "also if", "else", "for", "while", "return", "break", "continue", "try",
        "on error", "←",
    ] {
        assert!(
            texts.iter().any(|t| t == keyword),
            "missing {keyword:?} in {texts:?}"
        );
    }
    // Keyword text runs are bold.
    fn collect_bold(node: &LayoutBox, out: &mut Vec<String>) {
        match node {
            LayoutBox::Text(t) if t.style.bold => out.push(t.text.to_string()),
            LayoutBox::Row(r) => {
                for c in &r.children {
                    collect_bold(c, out);
                }
            }
            LayoutBox::Program(p) => {
                for line in &p.lines {
                    collect_bold(&line.content, out);
                }
            }
            _ => {}
        }
    }
    let mut bold = Vec::new();
    collect_bold(&laid, &mut bold);
    let mut all = Vec::new();
    collect_texts(&laid, &mut all);
    for keyword in [
        "if", "else if", "also if", "else", "for", "while", "return", "break", "continue", "try",
        "on error",
    ] {
        // Prime sets program keywords upright in the regular weight.
        assert!(all.iter().any(|t| t == keyword), "missing: {keyword}");
        assert!(!bold.iter().any(|t| t == keyword), "bold: {keyword}");
    }
    let _ = ConditionalBranchKind::ElseIf;
}

#[test]
fn symbolic_evaluation_renders_keyword_stack_arrow_and_optional_result() {
    let style = LayoutStyle::new(12.0);
    let shaper = DeterministicShaper::default();
    let expr = bin(BinOp::Pow, bin(BinOp::Add, id("x"), num(1.0)), num(3.0));
    let keywords = vec![
        SymbolicKeyword {
            name: "expand".into(),
            arguments: vec![],
        },
        SymbolicKeyword {
            name: "simplify".into(),
            arguments: vec![id("max")],
        },
    ];
    let result = bin(BinOp::Add, bin(BinOp::Pow, id("x"), num(3.0)), num(1.0));
    let laid = layout_symbolic_eval(
        &expr,
        &keywords,
        Some(&result),
        false,
        false,
        &style,
        &shaper,
        LayoutOptions::default(),
    );
    assert_invariants(&laid);
    let LayoutBox::Symbolic(ref sbox) = laid else {
        panic!("expected Symbolic box, got {laid:?}");
    };
    assert_eq!(sbox.keywords.len(), 2);
    assert!(sbox.lhs.is_some());
    assert!(sbox.result.is_some());
    let all_texts = texts(&laid);
    assert!(all_texts.iter().any(|t| t == "expand"));
    assert!(all_texts.iter().any(|t| t == "simplify"));
    assert!(all_texts.iter().any(|t| t == "→"));
    assert!(all_texts.iter().any(|t| t == "max"));
    // Keyword stack sits above the arrow.
    let arrow_baseline = sbox.arrow.metrics().baseline.0;
    assert!(sbox.metrics.baseline.0 > arrow_baseline);

    let hidden = layout_symbolic_eval(
        &expr,
        &keywords,
        None,
        true,
        true,
        &style,
        &shaper,
        LayoutOptions::default(),
    );
    assert_invariants(&hidden);
    let LayoutBox::Symbolic(ref hbox) = hidden else {
        panic!("expected Symbolic box");
    };
    assert!(hbox.lhs.is_none());
    assert!(hbox.keywords.is_empty());
    assert!(hbox.result.is_none());
    assert_eq!(texts(&hidden), vec!["→"]);

    let statement = Statement::SymbolicEval {
        expr,
        keywords,
        hide_lhs: false,
        hide_keywords: false,
    };
    let laid_stmt =
        layout_statement_with_options(&statement, &style, &shaper, LayoutOptions::default());
    assert_invariants(&laid_stmt);
    assert!(matches!(laid_stmt, LayoutBox::Symbolic(_)));
}

#[test]
fn symbolic_to_text_emits_arrow_separated_keyword_stacks() {
    let statement = Statement::SymbolicEval {
        expr: bin(BinOp::Pow, bin(BinOp::Add, id("x"), num(1.0)), num(3.0)),
        keywords: vec![
            SymbolicKeyword {
                name: "expand".into(),
                arguments: vec![],
            },
            SymbolicKeyword {
                name: "factor".into(),
                arguments: vec![id("x")],
            },
        ],
        hide_lhs: true,
        hide_keywords: true,
    };
    let text = mathcrab_render::to_text(&statement);
    assert_eq!(
        text,
        "((x + 1)^3) -> expand -> factor(x) hide_lhs hide_keywords"
    );
}

#[test]
fn deep_bounded_layout_and_to_text_fit_in_one_megabyte_debug_stack() {
    let handle = std::thread::Builder::new()
        .stack_size(1024 * 1024)
        .spawn(|| {
            let mut expr = num(1.0);
            for _ in 0..(mathcrab_render::MAX_LAYOUT_DEPTH + 64) {
                expr = bin(BinOp::Add, expr, num(1.0));
            }
            let laid = layout_rich(&expr, &LayoutStyle::default());
            let metrics = laid.metrics();
            assert!(metrics.width.0.is_finite() && metrics.width.0 >= 0.0);
            assert!(metrics.height.0.is_finite() && metrics.height.0 >= 0.0);
            let text = mathcrab_render::to_text(&expr);
            assert!(!text.is_empty());
        })
        .expect("spawn deep-layout regression worker");
    handle.join().expect("deep layout must not overflow stack");
}

#[test]
fn bracketed_matrices_stretch_brackets_to_full_matrix_height() {
    let style = LayoutStyle::new(12.0);
    let shaper = DeterministicShaper::default();
    let rows = vec![
        vec![
            layout_rich(&num(1.0), &style),
            layout_rich(&num(2.0), &style),
        ],
        vec![
            layout_rich(&num(3.0), &style),
            layout_rich(&num(4.0), &style),
        ],
        vec![
            layout_rich(&num(5.0), &style),
            layout_rich(&num(6.0), &style),
        ],
    ];
    let grid = layout_matrix(&rows, &style);
    let laid = layout_with_options(
        &Expr::Matrix {
            rows: 3,
            cols: 2,
            data: (1..=6).map(|v| num(v as f64)).collect(),
        },
        &style,
        &shaper,
        LayoutOptions::default(),
    );
    assert_invariants(&laid);
    let LayoutBox::Row(row) = &laid else {
        panic!("expected bracketed Row");
    };
    assert_eq!(row.children.len(), 3);
    let LayoutBox::Text(open) = &row.children[0] else {
        panic!("expected open bracket text");
    };
    assert_eq!(open.text, "[");
    assert!(
        (open.metrics.height.0 - grid.metrics().height.0).abs() < 1e-4,
        "bracket height {} must match matrix height {}",
        open.metrics.height.0,
        grid.metrics().height.0
    );
    assert!(open.metrics.height.0 > style.font_size * 1.5);

    let vector = layout_with_options(
        &Expr::Vector(vec![num(1.0), num(2.0), num(3.0)]),
        &style,
        &shaper,
        LayoutOptions::default(),
    );
    assert_invariants(&vector);
    let LayoutBox::Row(vrow) = &vector else {
        panic!("expected column vector Row");
    };
    let LayoutBox::Text(vopen) = &vrow.children[0] else {
        panic!("expected vector open bracket");
    };
    assert!(vopen.metrics.height.0 > style.font_size * 2.0);
    let _ = (Metrics::ZERO, logical());
}

fn logical() -> Expr {
    Expr::Logical {
        op: LogicalOp::And,
        lhs: Box::new(id("a")),
        rhs: Box::new(id("b")),
    }
}
