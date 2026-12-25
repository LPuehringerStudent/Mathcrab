use std::collections::HashMap;
use std::sync::Arc;

use mathcrab_core::{
    BinOp, ComplexForm, Environment, Expr, FormatOptions, FunctionValue, Statement, Value,
    ValueError, format_value,
};
use mathcrab_document::{
    Page, Position, RegionKind, Settings, Size, UnitSystem, Worksheet, from_mcrab_str,
    to_mcrab_bytes,
};
use mathcrab_parser::parse_statement;
use mathcrab_render::MAX_LAYOUT_DEPTH;
use mathcrab_testkit::generators::{GenConfig, Generator};
use mathcrab_testkit::harness::{
    Failure, assert_invalid_mcrab, assert_invalid_source, assert_mcrab_roundtrip, assert_source,
    assert_worksheet_eval, check_eval_error, check_invalid_mcrab, check_invalid_source,
    check_layout_expr, check_mcrab_bytes_roundtrip, check_mcrab_roundtrip,
    check_parser_roundtrip_expr, check_parser_roundtrip_statement, check_quantity_adapter,
    check_recursion_limit, check_source, check_value_format, check_worksheet_eval, expect_valid,
};
use mathcrab_testkit::source::expr_to_source;

fn eval_expr(source: &str) -> Value {
    let mut env = Environment::new();
    let statement = parse_statement(source).unwrap();
    env.exec(&statement).unwrap()
}

fn rich_worksheet() -> Worksheet {
    let mut worksheet = Worksheet::new("Rich worksheet café");
    worksheet.pages = vec![
        Page {
            width: 612.0,
            height: 792.0,
        },
        Page {
            width: 595.5,
            height: 842.0,
        },
    ];
    worksheet.settings = Settings {
        unit_system: UnitSystem::Us,
        show_units: false,
        precision: 12,
    };
    let metadata_source = r#"{
        "format": "mathcrab.worksheet",
        "version": 0,
        "title": "meta",
        "pages": [{"width": 612.0, "height": 792.0}],
        "regions": [],
        "settings": {"unit_system": "si", "show_units": true, "precision": 4},
        "metadata": {
            "author": "café \"quoted\" \\ slash",
            "nested": {"a": true, "b": [1, 2.5, null, "x"]},
            "control": "line1\nline2\t\u0001"
        }
    }"#;
    worksheet.metadata = from_mcrab_str(metadata_source).unwrap().metadata;

    let math_statements = vec![
        Statement::Define {
            name: "x".to_string(),
            expr: Expr::Number(4.0),
        },
        Statement::Define {
            name: "F".to_string(),
            expr: Expr::Binary {
                op: BinOp::Mul,
                lhs: Box::new(Expr::Number(75.0)),
                rhs: Box::new(Expr::Binary {
                    op: BinOp::Mul,
                    lhs: Box::new(Expr::Ident("kg".into())),
                    rhs: Box::new(Expr::Binary {
                        op: BinOp::Div,
                        lhs: Box::new(Expr::Ident("m".into())),
                        rhs: Box::new(Expr::Binary {
                            op: BinOp::Pow,
                            lhs: Box::new(Expr::Ident("s".into())),
                            rhs: Box::new(Expr::Number(2.0)),
                        }),
                    }),
                }),
            },
        },
        Statement::Evaluate(Expr::Call {
            name: "to_unit".into(),
            args: vec![Expr::Ident("F".into()), Expr::String("N".into())],
        }),
        Statement::Evaluate(Expr::AffineQuantity {
            value: -40.0,
            unit: "degF".into(),
        }),
        Statement::DefineFunction {
            name: "scale".into(),
            params: vec!["x".into()],
            body: Expr::Binary {
                op: BinOp::Mul,
                lhs: Box::new(Expr::Ident("x".into())),
                rhs: Box::new(Expr::Ident("k".into())),
            },
        },
        Statement::Evaluate(Expr::Call {
            name: "scale".into(),
            args: vec![Expr::Number(3.0)],
        }),
    ];
    let mut y = 72.0;
    for (index, statement) in math_statements.into_iter().enumerate() {
        let id = worksheet.add(
            Position {
                x: 36.0 + index as f32 * 12.0,
                y,
            },
            RegionKind::Math(statement),
        );
        y += 48.0;
        if index % 2 == 0 {
            worksheet.set_region_size(
                id,
                Some(Size {
                    width: 180.0,
                    height: 24.0,
                }),
            );
        }
        if index >= 3 {
            worksheet.set_region_page(id, 1);
        }
    }
    // k is defined after scale so the earlier call fails; this rich worksheet is
    // for canonical round-trip testing, not evaluation success.
    worksheet.add(
        Position { x: 20.0, y: 400.0 },
        RegionKind::Text("café \"quoted\" \\ slash\nline2\t\u{0001}".to_string()),
    );
    // Canonical serialization of this worksheet requires no runtime evaluation.
    worksheet
}

fn evaluable_worksheet() -> Worksheet {
    let mut worksheet = Worksheet::new("Evaluable");
    worksheet.pages = vec![Page::default(), Page::default()];
    let id0 = worksheet.add(
        Position { x: 72.0, y: 72.0 },
        RegionKind::Math(Statement::Define {
            name: "x".into(),
            expr: Expr::Binary {
                op: BinOp::Mul,
                lhs: Box::new(Expr::Number(2.0)),
                rhs: Box::new(Expr::Ident("m".into())),
            },
        }),
    );
    worksheet.set_region_size(
        id0,
        Some(Size {
            width: 200.0,
            height: 30.0,
        }),
    );
    worksheet.add(
        Position { x: 72.0, y: 120.0 },
        RegionKind::Text("text between math regions".into()),
    );
    worksheet.add(
        Position { x: 72.0, y: 180.0 },
        RegionKind::Math(Statement::Evaluate(Expr::Call {
            name: "to_unit".into(),
            args: vec![Expr::Ident("x".into()), Expr::String("cm".into())],
        })),
    );
    worksheet
}

#[test]
fn source_checks_cover_eval_determinism_roundtrip_and_rich_failures() {
    let source = "a := 2\nb := a * 3\nb + 1 =\n";
    let values = assert_source(11, "simple script", source);
    assert_eq!(values.len(), 3);
    assert_eq!(format_value(&values[2], &FormatOptions::default()), "7");

    let error = check_source(11, "missing definition", "missing + 1").unwrap_err();
    assert_eq!(error.seed, 11);
    assert_eq!(error.context, "missing definition");
    assert!(error.detail.contains("failed to evaluate"));
    assert_eq!(error.source.as_deref(), Some("missing + 1"));

    let error = check_source(11, "parse failure", "1 +").unwrap_err();
    assert!(error.detail.contains("failed to parse"));
    assert!(error.detail.contains("line 1"));
    assert_eq!(error.source.as_deref(), Some("1 +"));

    let error = check_source(11, "empty script", "\n   \n").unwrap_err();
    assert!(error.detail.contains("no statements"));
    assert_eq!(error.seed, 11);
    assert_eq!(error.context, "empty script");
}

#[test]
fn value_format_checks_all_shapes_and_sanitizes_controls() {
    let values = vec![
        eval_expr("1 / 3"),
        eval_expr("3 + 4i"),
        eval_expr("1 m"),
        eval_expr("20 °C"),
        eval_expr("true"),
        Value::String("line1\nline2\t\0\"\\".to_string()),
        eval_expr("[1, 2, 3]"),
        eval_expr("[1, 2; 3, 4]"),
        eval_expr("0, 2 .. 10"),
        eval_expr("f(x) := x + 1"),
        Value::Error(Box::new(ValueError::DivisionByZero)),
        Value::Undefined,
    ];
    for (index, value) in values.iter().enumerate() {
        let display = expect_valid(check_value_format(index as u64, "format value", value));
        assert!(!display.is_empty());
        assert!(!display.chars().any(|ch| ch.is_control()));
        assert_eq!(format_value(value, &FormatOptions::default()), display);
    }

    // Every option variant is presentation-only and sanitized.
    let options = [
        FormatOptions {
            complex_form: ComplexForm::Polar,
            ..FormatOptions::default()
        },
        FormatOptions {
            fixed_decimals: Some(2),
            ..FormatOptions::default()
        },
        FormatOptions {
            scientific: Some(true),
            ..FormatOptions::default()
        },
        FormatOptions {
            show_units: false,
            use_display_unit: false,
            ..FormatOptions::default()
        },
    ];
    for value in &values {
        for option in &options {
            let display = format_value(value, option);
            assert!(!display.chars().any(|ch| ch.is_control()));
            assert_eq!(display, format_value(value, option));
        }
    }

    // Manually malformed function parameter carries a raw control character;
    // the sanitizer must reject the presentation output with rich context.
    let function = FunctionValue::new(
        Some("f".to_string()),
        vec!["bad\nparam".to_string()],
        Arc::new(Expr::Number(1.0)),
        Arc::new(HashMap::new()),
    );
    let bad = Value::Function(Arc::new(function));
    let failure = check_value_format(3, "control param", &bad).unwrap_err();
    assert_eq!(failure.seed, 3);
    assert!(failure.detail.contains("control character"));
}

#[test]
fn parser_roundtrip_helpers_detect_normalization_and_non_finite_inputs() {
    let neg = Expr::Neg(Box::new(Expr::Number(2.0)));
    expect_valid(check_parser_roundtrip_expr(0, "neg literal", &neg));
    assert_eq!(expr_to_source(&neg), "-(2)");

    // Negative Number leaf normalizes to Neg(Number) on reparse, so structural
    // equality fails with a rich diagnostic.
    let non_normalized = Expr::Number(-2.0);
    let failure = check_parser_roundtrip_expr(1, "non-normalized", &non_normalized).unwrap_err();
    assert!(failure.detail.contains("roundtrip mismatch"));
    assert_eq!(failure.source.as_deref(), Some("-2"));

    let non_finite = Expr::Number(f64::NAN);
    let failure = check_parser_roundtrip_expr(2, "nan", &non_finite).unwrap_err();
    assert!(
        failure.detail.contains("roundtrip mismatch") || failure.detail.contains("failed to parse"),
        "unexpected detail: {}",
        failure.detail
    );
    assert_eq!(failure.source.as_deref(), Some("NaN"));

    let statement = Statement::DefineFunction {
        name: "f".to_string(),
        params: vec!["x".to_string()],
        body: Expr::Binary {
            op: BinOp::Pow,
            lhs: Box::new(Expr::Ident("x".into())),
            rhs: Box::new(Expr::Number(2.0)),
        },
    };
    expect_valid(check_parser_roundtrip_statement(1, "statement", &statement));
}

#[test]
fn layout_checks_cover_deep_bounded_expressions() {
    let mut expr = Expr::Number(1.0);
    for _ in 0..(MAX_LAYOUT_DEPTH + 64) {
        expr = Expr::Binary {
            op: BinOp::Add,
            lhs: Box::new(expr),
            rhs: Box::new(Expr::Number(1.0)),
        };
    }
    let layout = expect_valid(check_layout_expr(9, "deep expr", &expr));
    let metrics = layout.metrics();
    assert!(metrics.width.0.is_finite() && metrics.width.0 >= 0.0);
    assert!(metrics.height.0.is_finite() && metrics.height.0 >= 0.0);
    assert!(metrics.baseline.0.is_finite() && metrics.baseline.0 >= 0.0);
    assert!(metrics.baseline.0 <= metrics.height.0 + 1e-4);
}

#[test]
fn mcrab_roundtrip_covers_full_model_and_rejects_invalid_models() {
    let worksheet = rich_worksheet();
    let bytes = assert_mcrab_roundtrip(17, "rich worksheet", &worksheet);
    assert!(bytes.starts_with(b"{\n"));
    assert!(bytes.ends_with(b"}\n"));
    assert!(!bytes.contains(&b'\r'));
    assert!(!bytes.windows(3).any(|window| window == [0xEF, 0xBB, 0xBF]));

    let error = check_mcrab_roundtrip(17, "invalid pages", &{
        let mut invalid = Worksheet::new("no pages");
        invalid.pages.clear();
        invalid
    })
    .unwrap_err();
    assert_eq!(error.seed, 17);
    assert_eq!(error.context, "invalid pages");
    assert!(error.detail.contains("to_mcrab_string failed"));

    let mut bad_size = Worksheet::new("bad size");
    let id = bad_size.add(Position::default(), RegionKind::Text("x".into()));
    bad_size.set_region_size(
        id,
        Some(Size {
            width: 0.0,
            height: 10.0,
        }),
    );
    assert!(check_mcrab_roundtrip(18, "bad size", &bad_size).is_err());

    // Always check the model against direct canonical string equality too.
    let canonical = mathcrab_document::to_mcrab_string(&worksheet).unwrap();
    assert_eq!(bytes, canonical.as_bytes());
}

#[test]
fn mcrab_bytes_roundtrip_canonicalizes_sparse_ids_idempotently() {
    let raw = r#"{
        "format": "mathcrab.worksheet",
        "version": 0,
        "title": "sparse",
        "pages": [{"width": 612.0, "height": 792.0}],
        "regions": [
            {"id": 9, "page": 0, "position": {"x": 1.0, "y": 2.0}, "kind": "text", "text": "nine"},
            {"id": 2, "page": 0, "position": {"x": 3.0, "y": 4.0}, "kind": "text", "text": "two"},
            {"id": 5, "page": 0, "position": {"x": 5.0, "y": 6.0}, "kind": "text", "text": "five"}
        ],
        "settings": {"unit_system": "si", "show_units": true, "precision": 4}
    }"#;
    let canonical_model = expect_valid(check_mcrab_bytes_roundtrip(
        19,
        "sparse mcrab",
        raw.as_bytes(),
    ));
    let ids: Vec<u64> = canonical_model
        .regions()
        .iter()
        .map(|region| region.id)
        .collect();
    assert_eq!(ids, vec![2, 5, 9]);
    let bytes = to_mcrab_bytes(&canonical_model).unwrap();
    let reloaded = expect_valid(check_mcrab_bytes_roundtrip(19, "canonical sparse", &bytes));
    assert_eq!(reloaded, canonical_model);
}

#[test]
fn worksheet_eval_checks_reading_order_determinism_and_failures() {
    let worksheet = evaluable_worksheet();
    let values = assert_worksheet_eval(21, "evaluable", &worksheet);
    assert_eq!(values.len(), 2);
    assert_eq!(
        format_value(&values[1], &FormatOptions::default()),
        "200 cm"
    );

    let mut broken = evaluable_worksheet();
    broken.add(
        Position { x: 72.0, y: 240.0 },
        RegionKind::Math(Statement::Evaluate(Expr::Binary {
            op: BinOp::Div,
            lhs: Box::new(Expr::Number(1.0)),
            rhs: Box::new(Expr::Number(0.0)),
        })),
    );
    let failure = check_worksheet_eval(22, "broken region", &broken).unwrap_err();
    assert_eq!(failure.seed, 22);
    assert!(
        failure
            .detail
            .contains("failed to evaluate in reading order")
    );
    assert!(failure.detail.contains("region 3"));
}

#[test]
fn invalid_input_helpers_are_fail_closed_and_report_errors() {
    for invalid in [
        "",
        "1 +",
        "(1",
        "1e999",
        "\"unterminated",
        "[1, 2; 3]",
        "f(x, x) := x",
        "v[]",
        "1, 2",
        "@",
        "1 & 2",
    ] {
        assert_invalid_source(31, "curated invalid", invalid);
    }

    let failure = check_invalid_source(31, "valid input", "1 + 1").unwrap_err();
    assert!(failure.detail.contains("expected parse error"));

    let invalid_mcrab: Vec<Vec<u8>> = vec![
        vec![],
        vec![0xFF, 0x00],
        b"\xEF\xBB\xBF{}".to_vec(),
        b"{}".to_vec(),
        b"{".to_vec(),
        b"{\"format\":\"mathcrab.worksheet\",\"version\":99}".to_vec(),
        b"{\"format\":\"mathcrab.worksheet\",\"version\":0,\"title\":\"\",\"pages\":[],\"regions\":[],\"settings\":{\"unit_system\":\"si\",\"show_units\":true,\"precision\":4}}".to_vec(),
        b"{\"format\":\"mathcrab.worksheet\",\"version\":0,\"title\":\"\",\"pages\":[{\"width\":612.0,\"height\":792.0}],\"regions\":[],\"settings\":{\"unit_system\":\"si\",\"show_units\":true,\"precision\":99}}".to_vec(),
        {
            let depth = mathcrab_document::MAX_JSON_DEPTH + 8;
            let nested = format!(
                "{{\"format\":\"mathcrab.worksheet\",\"version\":0,\"title\":\"\",\"pages\":[{{\"width\":612.0,\"height\":792.0}}],\"regions\":[],\"settings\":{{\"unit_system\":\"si\",\"show_units\":true,\"precision\":4}},\"metadata\":{{\"deep\":{}0{}}}}}",
                "[".repeat(depth),
                "]".repeat(depth)
            );
            nested.into_bytes()
        },
        b"{\"format\":\"mathcrab.worksheet\",\"version\":0,\"format\":\"mathcrab.worksheet\"}".to_vec(),
    ];
    for (index, bytes) in invalid_mcrab.iter().enumerate() {
        assert_invalid_mcrab(32, &format!("curated invalid mcrab {index}"), bytes);
    }

    let minimal = Generator::from_seed(3).worksheet();
    let valid_bytes = to_mcrab_bytes(&minimal).unwrap();
    let failure = check_invalid_mcrab(32, "valid mcrab", &valid_bytes).unwrap_err();
    assert!(failure.detail.contains("expected mcrab rejection"));
}

#[test]
fn eval_error_and_recursion_helpers_enforce_deterministic_safety() {
    type ErrorCase = (&'static str, fn(&ValueError) -> bool);
    let cases: [ErrorCase; 10] = [
        ("1 / 0", |error| matches!(error, ValueError::DivisionByZero)),
        (
            "missing + 1",
            |error| matches!(error, ValueError::UndefinedVariable(name) if name == "missing"),
        ),
        ("1 m + 1 s", |error| {
            matches!(error, ValueError::DimensionMismatch)
        }),
        ("v := [1, 2, 3]\nv[9]", |error| {
            matches!(error, ValueError::IndexOutOfBounds { .. })
        }),
        ("-300 °C", |error| {
            matches!(error, ValueError::TemperatureBelowAbsoluteZero)
        }),
        ("r := 0..2000000", |error| {
            matches!(error, ValueError::RangeTooLong { .. })
        }),
        ("f(x) := x + 1\nf(1, 2)", |error| {
            matches!(error, ValueError::WrongArity { .. })
        }),
        ("20 °C * 2", |error| {
            matches!(error, ValueError::InvalidTemperatureOperation)
        }),
        ("bad := 0, 0 .. 5", |error| {
            matches!(error, ValueError::InvalidRange(_))
        }),
        ("v := [1, 2]\nv + [1, 2, 3]", |error| {
            matches!(error, ValueError::InvalidArgument(_))
        }),
    ];
    for (index, (source, predicate)) in cases.iter().enumerate() {
        let error = expect_valid(check_eval_error(index as u64, "runtime error", source));
        assert!(predicate(&error), "unexpected error {error:?} for {source}");
        assert!(!error.to_string().chars().any(|ch| ch.is_control()));
    }

    assert!(check_eval_error(1, "valid source", "1 + 1").is_err());
    assert!(check_eval_error(1, "parse error", "1 +").is_err());

    let recursion = "loop(n) := if(n == 0, 0, loop(n - 1))\nloop(1000)";
    expect_valid(check_recursion_limit(0, "bounded recursion", recursion));
    let error = check_eval_error(0, "recursion direct", recursion).unwrap();
    assert!(matches!(error, ValueError::RecursionLimitExceeded { .. }));

    assert!(check_recursion_limit(0, "non-recursive", "1 + 1").is_err());
    let failure = check_recursion_limit(0, "wrong error", "1 / 0").unwrap_err();
    assert!(failure.detail.contains("RecursionLimitExceeded"));
}

#[test]
fn quantity_adapter_differential_matches_core() {
    let expressions = [
        "1 + 2 * 3",
        "1 m + 25 cm",
        "20 °C",
        "3 + 4i",
        "[1, 2, 3]",
        "true",
        "0, 2 .. 10",
    ];
    for (index, source) in expressions.iter().enumerate() {
        let statement = parse_statement(source).unwrap();
        let Statement::Evaluate(expr) = statement else {
            panic!("expected evaluate");
        };
        expect_valid(check_quantity_adapter(
            index as u64,
            &format!("adapter {source}"),
            &expr,
        ));
    }
    // Explicit sanity for the two conversion branches.
    assert_eq!(
        Environment::new()
            .eval_quantity(&parse_expr("1 m + 25 cm"))
            .unwrap(),
        mathcrab_units::Quantity::new(1.25, mathcrab_units::Dimension::LENGTH)
    );
    let complex_error = Environment::new()
        .eval_quantity(&parse_expr("3 + 4i"))
        .unwrap_err();
    assert!(matches!(
        complex_error,
        ValueError::TypeMismatch {
            found: mathcrab_core::ValueKind::Number,
            ..
        }
    ));
}

fn parse_expr(source: &str) -> Expr {
    let Statement::Evaluate(expr) = parse_statement(source).unwrap() else {
        panic!("expected evaluate");
    };
    expr
}

#[test]
fn failure_display_and_construction_are_stable() {
    let failure = Failure::with_source(5, "ctx", "1 +", "parse error");
    let displayed = failure.to_string();
    assert!(displayed.contains("seed=5"));
    assert!(displayed.contains("context=ctx"));
    assert!(displayed.contains("source: 1 +"));
    assert!(displayed.contains("parse error"));
    let plain = Failure::new(6, "plain", "detail");
    assert_eq!(plain.source, None);
    assert!(plain.to_string().contains("detail"));
}

#[test]
fn combined_generated_harness_differential_smoke() {
    // A short deterministic smoke pass combining generators with all harness
    // helpers, complementing the deeper per-helper tests.
    for seed in [0u64, 4, 9, 64] {
        let mut generator = Generator::new(seed, GenConfig::default());
        let expr = generator.expr();
        expect_valid(check_parser_roundtrip_expr(seed, "smoke expr", &expr));
        expect_valid(check_layout_expr(seed, "smoke layout", &expr));
        let value = Environment::new().eval(&expr).unwrap();
        expect_valid(check_value_format(seed, "smoke display", &value));
        expect_valid(check_quantity_adapter(seed, "smoke adapter", &expr));
        let script = generator.source();
        expect_valid(check_source(seed, "smoke script", &script));
        let worksheet = generator.worksheet();
        expect_valid(check_mcrab_roundtrip(seed, "smoke sheet", &worksheet));
        expect_valid(check_worksheet_eval(seed, "smoke sheet eval", &worksheet));
    }
}
