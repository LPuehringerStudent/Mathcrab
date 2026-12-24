//! WP-43 audit regressions for self-contained HTML and RTF export.

use mathcrab_core::{BinOp, Expr, LimitDirection, Statement};
use mathcrab_document::export::{
    ExportContext, worksheet_to_html, worksheet_to_html_with_context, worksheet_to_rtf,
    worksheet_to_rtf_with_context,
};
use mathcrab_document::{
    Area, HeaderFooterField, HeaderFooterItem, HeaderFooterSet, PageMargins, Position, Region,
    RegionKind, SolveBlock, SolveBlockChild, SolveBlockRole, Worksheet,
};

fn region(id: u64, pos: Position, kind: RegionKind) -> Region {
    Region {
        id,
        pos,
        kind,
        disable_calc: false,
        show_border: false,
        optimize: false,
        display_unit: None,
        result_format: None,
        math_format: mathcrab_document::MathFormat::default(),
        tag: None,
    }
}

fn mathml_documents(html: &str) -> Vec<String> {
    html.split("<math xmlns=\"http://www.w3.org/1998/Math/MathML\"")
        .skip(1)
        .filter_map(|chunk| {
            chunk.find("</math>").map(|end| {
                format!(
                    "<math xmlns=\"http://www.w3.org/1998/Math/MathML\"{}",
                    &chunk[..end + 7]
                )
            })
        })
        .collect()
}

#[test]
fn html_mathml_parentheses_derivatives_and_matrix_operators() {
    let mut ws = Worksheet::new("Export math");
    ws.add(
        Position { x: 72.0, y: 72.0 },
        RegionKind::Math(Statement::Evaluate(Expr::Binary {
            op: BinOp::Mul,
            lhs: Box::new(Expr::Binary {
                op: BinOp::Add,
                lhs: Box::new(Expr::Number(2.0)),
                rhs: Box::new(Expr::Number(3.0)),
            }),
            rhs: Box::new(Expr::Number(4.0)),
        })),
    );
    ws.add(
        Position { x: 72.0, y: 100.0 },
        RegionKind::Math(Statement::Evaluate(Expr::Derivative {
            var: "x".into(),
            order: Some(Box::new(Expr::Number(2.0))),
            body: Box::new(Expr::Binary {
                op: BinOp::Pow,
                lhs: Box::new(Expr::Ident("x".into())),
                rhs: Box::new(Expr::Number(3.0)),
            }),
        })),
    );
    ws.add(
        Position { x: 72.0, y: 128.0 },
        RegionKind::Math(Statement::Evaluate(Expr::matrix_transpose(Expr::Ident(
            "M".into(),
        )))),
    );
    ws.add(
        Position { x: 72.0, y: 156.0 },
        RegionKind::Math(Statement::Evaluate(Expr::Call {
            name: "inverse".into(),
            args: vec![Expr::Ident("M".into())],
        })),
    );
    let html = worksheet_to_html(&ws);
    let docs = mathml_documents(&html);
    assert_eq!(docs.len(), 4, "docs: {docs:#?}");
    // Parentheses around (2 + 3) before multiplication.
    assert!(
        docs[0].contains("<mo>(</mo><mrow><mn>2</mn><mo>+</mo><mn>3</mn></mrow><mo>)</mo>"),
        "{}",
        docs[0]
    );
    // Second derivative has d^2 in numerator and d x^2 in denominator.
    assert!(
        docs[1].contains("<mfrac><msup><mi>d</mi><mn>2</mn></msup><mrow><mi>d</mi><msup><mi>x</mi><mn>2</mn></msup></mrow></mfrac>"),
        "{}",
        docs[1]
    );
    assert!(!docs[1].contains("<mn>1</mn>"), "{}", docs[1]);
    // Transpose and inverse are valid two-child <msup> elements.
    assert!(
        docs[2].contains("<msup><mi>M</mi><mi>T</mi></msup>"),
        "{}",
        docs[2]
    );
    assert!(
        docs[3].contains("<msup><mi>M</mi><mn>-1</mn></msup>"),
        "{}",
        docs[3]
    );
    for doc in &docs {
        assert!(
            roxmltree::Document::parse(doc).is_ok(),
            "invalid MathML: {doc}"
        );
    }

    // Linear RTF keeps the same precedence grouping.
    let rtf = worksheet_to_rtf(&ws);
    assert!(rtf.contains("(2 + 3) * 4 = 20"), "{rtf}");
    assert!(rtf.contains("diff(x ^ 3, x, 2)"), "{rtf}");
}

#[test]
fn html_and_rtf_use_export_context_for_header_footer_fields() {
    let mut ws = Worksheet::new("Context worksheet");
    ws.header_footer = HeaderFooterSet {
        header: vec![
            HeaderFooterItem::text("Page "),
            HeaderFooterItem::field(HeaderFooterField::PageNumber),
            HeaderFooterItem::text(" of "),
            HeaderFooterItem::field(HeaderFooterField::TotalPages),
            HeaderFooterItem::text(" · "),
            HeaderFooterItem::field(HeaderFooterField::FileName),
        ],
        footer: vec![
            HeaderFooterItem::text("Saved: "),
            HeaderFooterItem::field(HeaderFooterField::SavedDate),
        ],
        starting_page_number: 3,
        total_pages_offset: 2,
        ..HeaderFooterSet::default()
    };
    ws.add(
        Position { x: 72.0, y: 72.0 },
        RegionKind::Math(Statement::Evaluate(Expr::Number(42.0))),
    );
    ws.page_margins = Some(PageMargins {
        left: 72.0,
        top: 72.0,
        right: 72.0,
        bottom: 72.0,
    });
    let context = ExportContext {
        file_name: "beam.mcrab".into(),
        file_path: "/tmp/beam.mcrab".into(),
        saved_date: "2026-12-22".into(),
    };
    let html = worksheet_to_html_with_context(&ws, &context);
    assert!(
        html.contains("<header class=\"page-header\">Page 3 of 5 · beam.mcrab</header>"),
        "{}",
        &html[..html.len().min(900)]
    );
    assert!(
        html.contains("<footer class=\"page-footer\">Saved: 2026-12-22</footer>"),
        "{}",
        &html[..html.len().min(900)]
    );
    assert!(!html.contains("worksheet.mcrab"));
    assert!(html.contains("= 42"));

    let rtf = worksheet_to_rtf_with_context(&ws, &context);
    assert!(rtf.starts_with("{\\rtf1"), "{rtf}");
    // Brace balance proves a structurally intact RTF group tree.
    let mut depth = 0i32;
    let mut escaped = false;
    for ch in rtf.chars() {
        if escaped {
            escaped = false;
            continue;
        }
        match ch {
            '\\' => escaped = true,
            '{' => depth += 1,
            '}' => depth -= 1,
            _ => {}
        }
        assert!(depth >= 0, "unbalanced closing brace in {rtf}");
    }
    assert_eq!(depth, 0, "unbalanced RTF in {rtf}");
    let header_pos = rtf.find("{\\header").expect("header group");
    let footer_pos = rtf.find("{\\footer").expect("footer group");
    let body_pos = rtf.find("42 = 42").expect("body math");
    assert!(header_pos < footer_pos && footer_pos < body_pos, "{rtf}");
    assert!(rtf.contains("Page {\\field{\\*\\fldinst PAGE}{\\fldrslt 3}} of {\\field{\\*\\fldinst NUMPAGES}{\\fldrslt 5}}"), "{rtf}");
    assert!(rtf.contains("beam.mcrab"), "{rtf}");
    assert!(rtf.contains("Saved: 2026-12-22"), "{rtf}");
    // Header/footer content appears inside groups rather than body paragraphs.
    let before_body = &rtf[..body_pos];
    assert_eq!(before_body.matches("beam.mcrab").count(), 1, "{rtf}");
    assert_eq!(before_body.matches("2026-12-22").count(), 1, "{rtf}");
    let default_rtf = worksheet_to_rtf(&ws);
    assert!(default_rtf.contains("Context worksheet"));
    let default_html = worksheet_to_html(&ws);
    assert!(default_html.contains("Context worksheet"));
}

#[test]
fn html_and_rtf_render_area_and_solve_block_children_in_flow() {
    let mut ws = Worksheet::new("Containers");
    let child_area = region(
        10,
        Position { x: 0.0, y: 12.0 },
        RegionKind::Math(Statement::Evaluate(Expr::Number(3.0))),
    );
    let solve_child = SolveBlockChild {
        role: SolveBlockRole::Constraint,
        region: region(
            12,
            Position { x: 0.0, y: 8.0 },
            RegionKind::Math(Statement::Evaluate(Expr::Number(4.0))),
        ),
    };
    ws.add(
        Position { x: 72.0, y: 72.0 },
        RegionKind::Area(Area {
            collapsed: false,
            show_border: true,
            height: 60.0,
            locked: false,
            protection_hash: None,
            children: vec![child_area],
        }),
    );
    ws.add(
        Position { x: 72.0, y: 160.0 },
        RegionKind::SolveBlock(SolveBlock {
            children: vec![solve_child],
        }),
    );
    let html = worksheet_to_html(&ws);
    assert_eq!(
        html.matches("class=\"region math-region contained\"")
            .count(),
        2,
        "{html}"
    );
    assert!(
        html.contains("class=\"solve-child role-constraint\""),
        "{html}"
    );
    let rtf = worksheet_to_rtf(&ws);
    assert!(rtf.contains("Area"), "{rtf}");
    assert!(rtf.contains("Solve block"), "{rtf}");
    assert!(rtf.contains("= 3"), "{rtf}");
    assert!(rtf.contains("= 4"), "{rtf}");
}

#[test]
fn export_environment_honors_calculation_settings() {
    let mut ws = Worksheet::new("Settings export");
    ws.calculation.origin = 1;
    ws.calculation.random_seed = 9;
    ws.add(
        Position { x: 72.0, y: 72.0 },
        RegionKind::Math(Statement::Evaluate(Expr::Binary {
            op: BinOp::Mul,
            lhs: Box::new(Expr::Ident("ORIGIN".into())),
            rhs: Box::new(Expr::Ident("rand_seed".into())),
        })),
    );
    // ORIGIN is 1 and rand_seed is 9, so the result must be 9 (not the
    // default ORIGIN=0 which would yield 0).
    let html = worksheet_to_html(&ws);
    assert!(html.contains("= 9"), "{html}");
    let rtf = worksheet_to_rtf(&ws);
    assert!(rtf.contains("ORIGIN * rand_seed = 9"), "{rtf}");
    // Linear limit/derivative rendering remains readable.
    let mut limits = Worksheet::new("Limits");
    limits.add(
        Position { x: 72.0, y: 72.0 },
        RegionKind::Math(Statement::Evaluate(Expr::Limit {
            var: "t".into(),
            target: Box::new(Expr::Number(0.0)),
            direction: LimitDirection::Left,
            body: Box::new(Expr::Ident("t".into())),
        })),
    );
    let html = worksheet_to_html(&limits);
    assert!(html.contains("lim"), "{html}");
}

#[test]
fn exports_show_symbolic_results() {
    let mut ws = Worksheet::new("Symbolics");
    for (index, source) in [
        "f(x) := x^2*sin(x)",
        "diff(f(x), x) ->",
        "x^2 - 2 -> solve, x",
        "sin(x) - x -> solve, x",
    ]
    .into_iter()
    .enumerate()
    {
        ws.add(
            Position {
                x: 72.0,
                y: 72.0 + 30.0 * index as f32,
            },
            RegionKind::Math(mathcrab_parser::parse_statement(source).unwrap()),
        );
    }
    let html = worksheet_to_html(&ws);
    assert!(html.contains("sqrt"), "{html}");
    assert!(html.contains("class=\"result error\""), "{html}");

    let rtf = worksheet_to_rtf(&ws);
    assert!(rtf.contains("2*x*sin(x) + x^2*cos(x)"), "{rtf}");
    assert!(rtf.contains("[sqrt(2), -sqrt(2)]"), "{rtf}");
    assert!(
        rtf.contains("error: unsupported operation 'solve'"),
        "{rtf}"
    );
}
