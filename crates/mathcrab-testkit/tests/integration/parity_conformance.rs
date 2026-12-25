//! WP-44 parity conformance and property tests in the pure testkit crate.
//!
//! Covers:
//! - numeric calculus (`deriv`, `d/dx`, `integral`, `∫`, `root`) against
//!   analytical formulas and unit propagation across seeded property cases;
//! - canonical `.mcrab` round-trip of a document exercising calculus,
//!   programs, symbolic evaluation, plots, controls, rich text with embedded
//!   math, collapsible areas, solve blocks, tables and all settings;
//! - `ORIGIN=0` vs `ORIGIN=1` parity for origin-aware indexing and programs.

use std::collections::BTreeMap;

use mathcrab_core::{Environment, Statement, Value, ValueError, format_value};
use mathcrab_document::{
    Area, CalculationSettings, ChoiceStyle, ControlKind, ControlRegion, GridSize,
    HeaderFooterField, HeaderFooterItem, HeaderFooterSet, InlineNode, ListKind, NamedTextStyle,
    Page, PageMargins, PagePresentation, PageViewMode, Paragraph, ParagraphStyle, PlotRegion,
    Position, Region, RegionKind, RichTextDocument, Settings, Size, SliderOrientation, SolveBlock,
    SolveBlockChild, SolveBlockRole, TableColumn, TableData, TextAlignment, TextRun, TextRunStyle,
    TextScript, UnitSystem, Worksheet, ZeroOverZeroPolicy, from_mcrab_str, to_mcrab_bytes,
    to_mcrab_string,
};
use mathcrab_parser::parse_statement;
use mathcrab_units::Dimension;

fn parse(src: &str) -> Statement {
    parse_statement(src).unwrap_or_else(|error| panic!("parse `{src}`: {error}"))
}

fn eval_line(env: &mut Environment, src: &str) -> Result<Value, ValueError> {
    env.exec(&parse(src))
}

fn eval_real(env: &mut Environment, src: &str) -> f64 {
    let value = eval_line(env, src).unwrap_or_else(|error| panic!("eval `{src}`: {error}"));
    match value {
        Value::Number(number) => number.re(),
        Value::Quantity(quantity) => match quantity.value {
            mathcrab_core::Number::Real(value) => value,
            other => panic!("expected real quantity for `{src}`, got {other:?}"),
        },
        other => panic!("expected real scalar for `{src}`, got {other:?}"),
    }
}

fn close(actual: f64, expected: f64, tolerance: f64, label: &str) {
    assert!(
        (actual - expected).abs() <= tolerance * expected.abs().max(1.0),
        "{label}: actual={actual:.15e}, expected={expected:.15e}, tol={tolerance:e}"
    );
}

fn eval_real_at(env: &mut Environment, source: &str) -> f64 {
    let statement = parse(source);
    match env.exec(&statement).unwrap() {
        Value::Number(number) => number.re(),
        other => panic!("expected real value for {source}, got {other:?}"),
    }
}

fn quantity(value: Value, source: &str) -> (f64, Dimension) {
    match value {
        Value::Quantity(q) => match q.value {
            mathcrab_core::Number::Real(value) => (value, q.dim),
            other => panic!("expected real quantity for {source}, got {other:?}"),
        },
        other => panic!("expected quantity for {source}, got {other:?}"),
    }
}

#[test]
fn numeric_calculus_matches_analytical_formulas_and_units() {
    let mut env = Environment::new();
    eval_line(&mut env, "f(x) := x^3 - 3*x^2 + 2*x").unwrap();
    close(
        eval_real(&mut env, "deriv(f, 1.5)"),
        -0.25,
        1e-8,
        "deriv(f, 1.5)",
    );
    close(
        eval_real(&mut env, "deriv(f, 1.5, 2)"),
        3.0,
        1e-7,
        "deriv(f, 1.5, 2)",
    );
    eval_line(&mut env, "x := 1.5").unwrap();
    close(
        eval_real(&mut env, "d/dx (x^3 - 3*x^2 + 2*x)"),
        -0.25,
        1e-8,
        "d/dx polynomial",
    );
    eval_line(&mut env, "x := 0.3").unwrap();
    close(
        eval_real(&mut env, "d/dx sin(2*x)"),
        2.0 * 0.6_f64.cos(),
        1e-8,
        "d/dx sin(2x)",
    );

    eval_line(&mut env, "g(x) := 3*x^2 + 2*x + 1").unwrap();
    close(eval_real(&mut env, "∫(x^2, x, 0, 3)"), 9.0, 1e-9, "∫ x^2");
    close(
        eval_real(&mut env, "integral(g, 0, 2)"),
        14.0,
        1e-8,
        "integral(g, 0, 2)",
    );
    close(
        eval_real(&mut env, "∫(sin(x), x, 0, pi)"),
        2.0,
        1e-7,
        "∫ sin(x) 0..pi",
    );

    // Unit-aware derivative and integral propagation.
    eval_line(&mut env, "t := 4 s").unwrap();
    let (velocity, velocity_dim) = quantity(
        eval_line(&mut env, "d/dt (0.5 * 9.81 m/s^2 * t^2)").unwrap(),
        "d/dt 0.5 a t^2",
    );
    close(velocity, 39.24, 1e-8, "unit derivative value");
    assert_eq!(velocity_dim, Dimension::LENGTH / Dimension::TIME);
    let (distance, distance_dim) = quantity(
        eval_line(&mut env, "∫(9.81 m/s^2 * t, t, 0 s, 4 s)").unwrap(),
        "∫ v(t) dt",
    );
    close(distance, 78.48, 1e-8, "unit integral value");
    assert_eq!(distance_dim, Dimension::LENGTH);

    // Roots agree with polynomial factoring.
    eval_line(&mut env, "sq(x) := x^2 - 2").unwrap();
    close(
        eval_real(&mut env, "root(sq, 1)"),
        2.0_f64.sqrt(),
        1e-8,
        "root(x^2 - 2, 1)",
    );
    let roots = eval_line(&mut env, "polyroots([-6, 11, -6, 1])").unwrap();
    let Value::Vector(items) = roots else {
        panic!("polyroots should return a vector");
    };
    let mut values: Vec<f64> = items
        .iter()
        .map(|item| match item {
            Value::Number(number) => number.re(),
            other => panic!("expected real root, got {other:?}"),
        })
        .collect();
    values.sort_by(f64::total_cmp);
    assert_eq!(values.len(), 3);
    close(values[0], 1.0, 1e-8, "root 1");
    close(values[1], 2.0, 1e-8, "root 2");
    close(values[2], 3.0, 1e-8, "root 3");

    // Invalid order is rejected cleanly.
    assert!(matches!(
        eval_line(&mut env, "deriv(f, 1.5, 6)"),
        Err(ValueError::InvalidArgument(_))
    ));
}

/// Deterministic property loop: generated polynomial derivatives and definite
/// integrals match their closed-form antiderivative formulas.
#[test]
fn polynomial_calculus_property_over_deterministic_cases() {
    let cases = [
        (1.0, 2.0, -3.0, 0.5),
        (2.5, -1.5, 0.25, 4.0),
        (-0.75, 3.0, 1.0, -2.0),
        (0.5, 0.5, 0.5, 0.5),
        (4.0, -4.0, 4.0, -4.0),
        (1.25, 0.0, -2.5, 1.0),
        (0.1, 0.2, 0.3, 0.4),
        (3.0, 1.0, -1.0, 0.0),
    ];
    for (case_index, &(a, b, c, d)) in cases.iter().enumerate() {
        let poly = format!("((({a})*x^3) + (({b})*x^2) + (({c})*x) + ({d}))");
        let mut env = Environment::new();
        eval_line(&mut env, &format!("p(x) := {poly}")).unwrap();
        for (point_index, x) in [0.0_f64, 0.5, 1.25, 2.0, -1.0].into_iter().enumerate() {
            env.exec(&parse(&format!("x := {x}"))).unwrap();
            let numeric = eval_real_at(&mut env, "d/dx p(x)");
            let analytic = 3.0 * a * x * x + 2.0 * b * x + c;
            close(
                numeric,
                analytic,
                1e-7,
                &format!("case {case_index} point {point_index} derivative"),
            );
        }
        // ∫_0^2 p(x) dx = 4a + 8b/3 + 2c + 2d
        let numeric_integral = eval_real_at(&mut env, "integral(p, 0, 2)");
        let analytic_integral = 4.0 * a + 8.0 * b / 3.0 + 2.0 * c + 2.0 * d;
        close(
            numeric_integral,
            analytic_integral,
            1e-7,
            &format!("case {case_index} definite integral"),
        );
        // ∫_0^1 p'(x) dx = p(1) - p(0) = a + b + c
        eval_line(&mut env, "dp(x) := deriv(p, x)").unwrap();
        let integral_of_derivative = eval_real_at(&mut env, "integral(dp, 0, 1)");
        close(
            integral_of_derivative,
            a + b + c,
            1e-7,
            &format!("case {case_index} integral of derivative"),
        );
        // ∫_0^1 p''(x) dx = p'(1) - p'(0) = 3a + 2b
        eval_line(&mut env, "ddp(x) := deriv(p, x, 2)").unwrap();
        let integral_of_second = eval_real_at(&mut env, "integral(ddp, 0, 1)");
        close(
            integral_of_second,
            3.0 * a + 2.0 * b,
            1e-7,
            &format!("case {case_index} integral of second derivative"),
        );
    }
}

fn child_region(worksheet: &mut Worksheet, pos: Position, kind: RegionKind) -> Region {
    let id = worksheet.allocate_region_id().expect("fresh child id");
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

fn conformance_worksheet() -> Worksheet {
    let mut ws = Worksheet::new("WP-44 conformance café");
    ws.pages = vec![
        Page {
            width: 612.0,
            height: 792.0,
        },
        Page {
            width: 595.28,
            height: 841.89,
        },
    ];
    ws.settings = Settings {
        unit_system: UnitSystem::Cgs,
        show_units: false,
        precision: 9,
    };
    ws.calculation = CalculationSettings {
        origin: 1,
        tol: 1e-4,
        ctol: 1e-5,
        random_seed: 77,
        auto_recalculate: false,
        strict_singularity_check: true,
        exact_boolean: true,
        strings_use_origin: true,
        units_in_symbolics: true,
        constants_in_symbolics: true,
        zero_over_zero: ZeroOverZeroPolicy::Zero,
    };
    ws.page_presentation = PagePresentation {
        view_mode: PageViewMode::Draft,
        grid_size: GridSize::Fine,
        show_page_frame: true,
        show_hf_grid: true,
        show_major_grid: false,
        background: Some([0xec; 3]),
    };
    ws.page_margins = Some(PageMargins::uniform(42.0));
    ws.header_footer = HeaderFooterSet {
        header: vec![
            HeaderFooterItem::text("Header café "),
            HeaderFooterItem::field(HeaderFooterField::PageNumber),
            HeaderFooterItem::math(parse("2 m / 1 m")),
        ],
        footer: vec![
            HeaderFooterItem::field(HeaderFooterField::TotalPages),
            HeaderFooterItem::text(" footer"),
        ],
        first_page_header: vec![HeaderFooterItem::text("First header")],
        first_page_footer: vec![HeaderFooterItem::text("First footer")],
        different_first_page: true,
        starting_page_number: 2,
        total_pages_offset: -1,
    };
    let metadata_doc = from_mcrab_str(
        r#"{
            "format": "mathcrab.worksheet",
            "version": 0,
            "title": "meta",
            "pages": [{"width": 612.0, "height": 792.0}],
            "regions": [],
            "settings": {"unit_system": "si", "show_units": true, "precision": 4},
            "metadata": {
                "author": "conformance café",
                "nested": {"a": [1, 2.5, true, null, "x"]},
                "control": "line1\nline2\t\u0001"
            }
        }"#,
    )
    .unwrap();
    ws.metadata = metadata_doc.metadata;

    // Calculus and programs.
    let mut y = 36.0;
    for source in [
        "L := 6 m",
        "y(x) := x^3 - 3*x^2 + 2*x",
        "x0 := 1.5",
        "dy := d/dx y(x)",
        "area := ∫(y(x), x, 0, 2)",
        "total(n) := { s <- 0; for k in 1..n { s <- s + k }; s }",
        "tri := total(10)",
    ] {
        ws.add(Position { x: 36.0, y }, RegionKind::Math(parse(source)));
        y += 28.0;
    }

    // Symbolic evaluation keyword stacks (including flags).
    for source in [
        "(x + 1)^3 -> expand -> factor hide_lhs",
        "sqrt(x^2) -> assume(x > 0) -> simplify",
        "1/(x^2 - 1) -> parfrac(x)",
        "pi -> float(6)",
        "a^2 + 3 -> explicit, a",
    ] {
        ws.add(Position { x: 36.0, y }, RegionKind::Math(parse(source)));
        y += 28.0;
    }

    // Plot with an explicit trace and axis expressions.
    let mut xy = PlotRegion::xy();
    xy.plot.title = "Conformance XY plot".into();
    xy.plot.traces.push(Default::default());
    xy.plot.traces.push(Default::default());
    xy.x_expression = Some("x".into());
    xy.show_axis_expressions = false;
    xy.equal_scale = true;
    xy.axis_expressions.x_min = Some("0".into());
    xy.axis_expressions.x_max = Some("L".into());
    xy.axis_expressions.y_tick_step = Some("1".into());
    let plot_id = ws.add(Position { x: 340.0, y: 36.0 }, RegionKind::Plot(xy));
    ws.set_region_size(
        plot_id,
        Some(Size {
            width: 220.0,
            height: 180.0,
        }),
    );

    // Input table.
    let table_id = ws.add(
        Position { x: 340.0, y: 240.0 },
        RegionKind::Table(TableData {
            columns: vec![
                TableColumn {
                    name: "force".into(),
                    unit: Some("N".into()),
                },
                TableColumn {
                    name: "distance".into(),
                    unit: None,
                },
            ],
            rows: vec![vec![10.0, 2.5], vec![20.0, 4.5]],
        }),
    );
    ws.set_region_size(
        table_id,
        Some(Size {
            width: 144.0,
            height: 70.0,
        }),
    );

    // Controls covering all five kinds.
    let controls = [
        ControlRegion {
            variable: "load".into(),
            label: "Load".into(),
            hide_name: false,
            kind: ControlKind::Slider {
                min: 0.0,
                max: 10.0,
                step: 0.5,
                orientation: SliderOrientation::Vertical,
                value: 2.5,
                unit: Some("kN".into()),
            },
        },
        ControlRegion {
            variable: "enabled".into(),
            label: "Enabled".into(),
            hide_name: false,
            kind: ControlKind::CheckBox {
                checked: true,
                as_number: true,
                on: 1.0,
                off: 0.0,
                unit: None,
            },
        },
        ControlRegion {
            variable: "profile".into(),
            label: "Profile".into(),
            hide_name: false,
            kind: ControlKind::choice(
                ChoiceStyle::DropDown,
                Some("kg"),
                &[("Light", 1.0), ("Heavy", 3.5)],
                1,
            ),
        },
        ControlRegion {
            variable: "diameter".into(),
            label: "Diameter".into(),
            hide_name: false,
            kind: ControlKind::TextBox {
                text: "3.5".into(),
                as_text: false,
                unit: Some("mm".into()),
            },
        },
        ControlRegion {
            variable: "grade".into(),
            label: "Grade".into(),
            hide_name: false,
            kind: ControlKind::choice(
                ChoiceStyle::Radio,
                Some("MPa"),
                &[("S235", 235.0), ("S355", 355.0)],
                0,
            ),
        },
    ];
    for (index, control) in controls.into_iter().enumerate() {
        let id = ws.add(
            Position {
                x: 340.0,
                y: 330.0 + index as f32 * 46.0,
            },
            RegionKind::Control(control),
        );
        ws.set_region_size(
            id,
            Some(Size {
                width: 200.0,
                height: 36.0,
            }),
        );
    }

    // Rich text with styles, hyperlink, list metadata and embedded math.
    let embedded_id = ws.allocate_region_id().expect("embedded math id");
    let rich_document = RichTextDocument::new(vec![
        Paragraph::new(
            ParagraphStyle {
                alignment: TextAlignment::Center,
                list_kind: ListKind::Bullet,
                indent_level: 2,
                style_name: NamedTextStyle::Heading1,
                left_indent_pt: 0.0,
                text_indent_pt: 0.0,
            },
            vec![
                InlineNode::Run {
                    text: "Bold café ".to_string(),
                    style: TextRunStyle {
                        font_family: Some("Tahoma".to_string()),
                        font_size: Some(14.0),
                        bold: true,
                        italic: true,
                        underline: true,
                        strikethrough: true,
                        script: TextScript::Superscript,
                        color: Some("#112233".to_string()),
                        highlight: Some("#aabbcc".to_string()),
                    },
                },
                InlineNode::hyperlink(
                    "https://example.com/math",
                    vec![TextRun::new(
                        "link",
                        TextRunStyle {
                            underline: true,
                            ..TextRunStyle::default()
                        },
                    )],
                ),
                InlineNode::embedded_math(embedded_id, parse("2*x0 + 1")),
            ],
        ),
        Paragraph::new(
            ParagraphStyle {
                list_kind: ListKind::Numbered,
                ..ParagraphStyle::default()
            },
            vec![InlineNode::plain_run("second paragraph ✓")],
        ),
    ]);
    let rich_id = ws.add(
        Position { x: 36.0, y: 320.0 },
        RegionKind::RichText(rich_document),
    );
    ws.set_region_size(
        rich_id,
        Some(Size {
            width: 260.0,
            height: 60.0,
        }),
    );

    // Collapsible area with nested children (including RichText).
    let area_math = child_region(
        &mut ws,
        Position { x: 12.0, y: 10.0 },
        RegionKind::Math(parse("z := 4")),
    );
    let area_text = child_region(
        &mut ws,
        Position { x: 12.0, y: 40.0 },
        RegionKind::Text("area text café\nsecond line".to_string()),
    );
    let area_eval = child_region(
        &mut ws,
        Position { x: 12.0, y: 70.0 },
        RegionKind::Math(parse("z + 1")),
    );
    let area_id = ws.add(
        Position { x: 36.0, y: 410.0 },
        RegionKind::Area(Area {
            collapsed: true,
            show_border: true,
            height: 84.0,
            locked: true,
            protection_hash: Some("sha256:conformance".to_string()),
            children: vec![area_eval, area_text, area_math],
        }),
    );
    ws.set_region_size(
        area_id,
        Some(Size {
            width: 260.0,
            height: 84.0,
        }),
    );

    // Solve block with guess, constraint and solver child roles.
    let guess = child_region(
        &mut ws,
        Position { x: 12.0, y: 10.0 },
        RegionKind::Math(parse("x := 2")),
    );
    let constraint = child_region(
        &mut ws,
        Position { x: 12.0, y: 36.0 },
        RegionKind::Math(parse("x^2 == 4")),
    );
    let solver = child_region(
        &mut ws,
        Position { x: 12.0, y: 62.0 },
        RegionKind::Math(parse("Find(x)")),
    );
    let solve_id = ws.add(
        Position { x: 36.0, y: 520.0 },
        RegionKind::SolveBlock(SolveBlock {
            children: vec![
                SolveBlockChild {
                    role: SolveBlockRole::Guess,
                    region: guess,
                },
                SolveBlockChild {
                    role: SolveBlockRole::Constraint,
                    region: constraint,
                },
                SolveBlockChild {
                    role: SolveBlockRole::Solver,
                    region: solver,
                },
            ],
        }),
    );

    // Region-level flags and per-region presentation metadata.
    let flag_id = ws.add(
        Position { x: 36.0, y: 590.0 },
        RegionKind::Math(parse("flag_value := 7")),
    );
    if let Some(region) = ws.region_mut(flag_id) {
        region.disable_calc = true;
        region.show_border = true;
        region.optimize = true;
        region.display_unit = Some("mm".to_string());
    }

    // Page 2 regions: polar plot and rich text.
    let polar_id = ws.add(
        Position { x: 40.0, y: 60.0 },
        RegionKind::Plot({
            let mut polar = PlotRegion::polar();
            polar.plot.title = "Conformance polar plot".into();
            polar.plot.traces.push(Default::default());
            polar
        }),
    );
    ws.set_region_size(
        polar_id,
        Some(Size {
            width: 220.0,
            height: 200.0,
        }),
    );
    let page2_text = ws.add(
        Position { x: 40.0, y: 330.0 },
        RegionKind::Text("page two text".to_string()),
    );
    for id in [polar_id, page2_text, solve_id] {
        ws.set_region_page(id, 1);
    }

    ws
}

#[test]
fn mcrab_roundtrip_covers_all_feature_regions_and_settings() {
    let worksheet = conformance_worksheet();
    let bytes = to_mcrab_bytes(&worksheet).unwrap();
    assert!(bytes.starts_with(b"{\n"));
    assert!(bytes.ends_with(b"}\n"));
    assert!(!bytes.contains(&b'\r'));
    assert!(!bytes.windows(3).any(|window| window == [0xEF, 0xBB, 0xBF]));
    let text = std::str::from_utf8(&bytes).unwrap();
    for needle in [
        "\"kind\": \"plot\"",
        "\"kind\": \"control\"",
        "\"kind\": \"rich_text\"",
        "\"kind\": \"embedded_math\"",
        "\"kind\": \"area\"",
        "\"kind\": \"solve_block\"",
        "\"kind\": \"table\"",
        "\"kind\": \"program\"",
        "\"kind\": \"symbolic_eval\"",
        "\"kind\": \"integral\"",
        "\"kind\": \"derivative\"",
        "\"header_footer\"",
        "\"page_presentation\"",
        "\"page_margins\"",
        "\"unit_system\": \"cgs\"",
        "\"zero_over_zero\": \"zero\"",
        "\"collapsed\": true",
    ] {
        assert!(text.contains(needle), "canonical .mcrab missing {needle}");
    }
    assert!(text.contains("\"protection_hash\": \"sha256:conformance\""));

    let loaded = from_mcrab_str(text).unwrap();
    assert_eq!(loaded, worksheet, "load(to_mcrab_string) must equal model");
    assert_eq!(
        to_mcrab_bytes(&loaded).unwrap(),
        bytes,
        "canonical bytes must be idempotent"
    );
    assert_eq!(to_mcrab_string(&loaded).unwrap(), text);
    assert_eq!(loaded.settings, worksheet.settings);
    assert_eq!(loaded.calculation, worksheet.calculation);
    assert_eq!(loaded.page_presentation, worksheet.page_presentation);
    assert_eq!(loaded.page_margins, worksheet.page_margins);
    assert_eq!(loaded.header_footer, worksheet.header_footer);
    assert_eq!(loaded.metadata, worksheet.metadata);
    assert_eq!(loaded.regions().len(), worksheet.regions().len());
    assert_eq!(loaded.pages, worksheet.pages);
    // Embedded math IDs survive without renumbering.
    fn rich_region(worksheet: &Worksheet) -> &Region {
        worksheet
            .regions()
            .iter()
            .find(|region| matches!(region.kind, RegionKind::RichText(_)))
            .expect("rich text region")
    }
    let original_embedded: Vec<u64> = match &rich_region(&worksheet).kind {
        RegionKind::RichText(document) => document.embedded_math().map(|item| item.id).collect(),
        _ => unreachable!(),
    };
    let loaded_embedded: Vec<u64> = match &rich_region(&loaded).kind {
        RegionKind::RichText(document) => document.embedded_math().map(|item| item.id).collect(),
        _ => unreachable!(),
    };
    assert_eq!(original_embedded.len(), 1);
    assert_eq!(loaded_embedded, original_embedded);
    assert!(
        !worksheet
            .regions()
            .iter()
            .any(|region| region.id == original_embedded[0])
    );
    // Sanity: the round-trip contains both derivative and integral AST nodes.
    let mut has_derivative = false;
    let mut has_integral = false;
    let mut has_program = false;
    let mut has_symbolic = false;
    for region in loaded.regions() {
        if let RegionKind::Math(statement) = &region.kind {
            if format!("{statement:?}").contains("Derivative") {
                has_derivative = true;
            }
            if format!("{statement:?}").contains("Integral") {
                has_integral = true;
            }
            if format!("{statement:?}").contains("Program") {
                has_program = true;
            }
            if matches!(statement, Statement::SymbolicEval { .. }) {
                has_symbolic = true;
            }
        }
    }
    assert!(has_derivative && has_integral && has_program && has_symbolic);
}

#[test]
fn origin_zero_and_one_indexing_parity() {
    let script = [
        "v := [10, 20, 30]",
        "A := [1, 2; 3, 4]",
        "first_v := v[ORIGIN]",
        "second_v := v[ORIGIN + 1]",
        "diag_A := A[ORIGIN + 1, ORIGIN + 1]",
        "last_index := last(v)",
        "last_v := v[last(v)]",
        "rows_A := rows(A)",
        "cols_A := cols(A)",
        "len_v := length(v)",
        "sum_v := sum(v)",
        "sub_A := submatrix(A, ORIGIN, ORIGIN + 1, ORIGIN, ORIGIN + 1)",
        "first_sum(vec) := { s <- 0; for k in ORIGIN..ORIGIN+1 { s <- s + vec[k] }; s }",
        "prog_sum := first_sum(v)",
        "match_twenty := match(20, v)",
    ];
    let run = |origin: i64| -> BTreeMap<&'static str, Value> {
        let mut env = Environment::new();
        env.set_origin(origin);
        let mut values = BTreeMap::new();
        for source in script {
            let value = env
                .exec(&parse(source))
                .unwrap_or_else(|error| panic!("origin {origin} `{source}`: {error}"));
            values.insert(source, value);
        }
        values
    };
    let zero = run(0);
    let one = run(1);
    let display = |value: &Value| format_value(value, &Default::default());
    for key in [
        "v := [10, 20, 30]",
        "A := [1, 2; 3, 4]",
        "first_v := v[ORIGIN]",
        "second_v := v[ORIGIN + 1]",
        "diag_A := A[ORIGIN + 1, ORIGIN + 1]",
        "last_v := v[last(v)]",
        "rows_A := rows(A)",
        "cols_A := cols(A)",
        "len_v := length(v)",
        "sum_v := sum(v)",
        "sub_A := submatrix(A, ORIGIN, ORIGIN + 1, ORIGIN, ORIGIN + 1)",
        "prog_sum := first_sum(v)",
    ] {
        assert_eq!(
            display(&zero[key]),
            display(&one[key]),
            "origin parity mismatch for {key}"
        );
    }
    assert_eq!(display(&zero["first_v := v[ORIGIN]"]), "10");
    assert_eq!(display(&zero["second_v := v[ORIGIN + 1]"]), "20");
    assert_eq!(display(&one["first_v := v[ORIGIN]"]), "10");
    assert_eq!(display(&one["second_v := v[ORIGIN + 1]"]), "20");
    assert_eq!(display(&zero["diag_A := A[ORIGIN + 1, ORIGIN + 1]"]), "4");
    assert_eq!(display(&one["diag_A := A[ORIGIN + 1, ORIGIN + 1]"]), "4");
    assert_eq!(display(&zero["prog_sum := first_sum(v)"]), "30");
    assert_eq!(display(&one["prog_sum := first_sum(v)"]), "30");
    assert_eq!(display(&zero["last_index := last(v)"]), "2");
    assert_eq!(display(&one["last_index := last(v)"]), "3");
    assert_eq!(display(&zero["last_v := v[last(v)]"]), "30");
    assert_eq!(display(&one["last_v := v[last(v)]"]), "30");
    assert_eq!(display(&zero["match_twenty := match(20, v)"]), "[1]");
    assert_eq!(display(&one["match_twenty := match(20, v)"]), "[2]");
}
