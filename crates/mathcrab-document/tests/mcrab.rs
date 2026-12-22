use std::io::Cursor;

use mathcrab_core::{BinOp, CompareOp, Expr, LogicalOp, Statement};
use mathcrab_document::mcrab::{
    FORMAT_NAME, FORMAT_VERSION, MAX_AST_DEPTH, MAX_FILE_BYTES, MAX_JSON_DEPTH, MAX_METADATA_BYTES,
    MAX_PAGE_DIMENSION_PT, MAX_REGIONS, McrabError, from_mcrab_bytes, from_mcrab_str,
    read_mcrab_path, read_mcrab_reader, to_mcrab_bytes, to_mcrab_string, write_mcrab_path,
};
use mathcrab_document::{
    Metadata, Page, Position, RegionKind, Settings, Size, UnitSystem, Worksheet,
};
use serde_json::{Map, Value, json};

fn minimal_doc() -> Value {
    json!({
        "format": "mathcrab.worksheet",
        "version": 0,
        "title": "",
        "pages": [{"width": 612.0, "height": 792.0}],
        "regions": [],
        "settings": {"unit_system": "si", "show_units": true, "precision": 4}
    })
}

fn minimal_doc_string() -> String {
    serde_json::to_string(&minimal_doc()).unwrap()
}

fn parse_value(value: &Value) -> Result<Worksheet, McrabError> {
    from_mcrab_str(&serde_json::to_string(value).unwrap())
}

fn expect_validation_path(error: McrabError, expected: &str) -> McrabError {
    match error {
        McrabError::Validation { ref path, .. } => {
            assert_eq!(path, expected, "unexpected error: {error}");
        }
        other => panic!("expected Validation at {expected}, got {other:?}"),
    }
    error
}

fn expect_unsupported_feature(error: McrabError, expected_path: &str) -> McrabError {
    match error {
        McrabError::UnsupportedFeature { ref path, .. } => {
            assert_eq!(path, expected_path, "unexpected error: {error}");
        }
        other => panic!("expected UnsupportedFeature at {expected_path}, got {other:?}"),
    }
    error
}

fn sample_region_math_statement() -> Value {
    json!({
        "id": 0,
        "page": 0,
        "position": {"x": 72.0, "y": 72.0},
        "kind": "math",
        "statement": {"kind": "define", "name": "L", "expr": {"kind": "number", "value": 4.0}}
    })
}

#[test]
fn minimal_worksheet_canonical_bytes_and_round_trip() {
    let worksheet = Worksheet::new("");
    let expected = concat!(
        "{\n",
        "  \"format\": \"mathcrab.worksheet\",\n",
        "  \"version\": 0,\n",
        "  \"title\": \"\",\n",
        "  \"pages\": [\n",
        "    {\n",
        "      \"width\": 612.0,\n",
        "      \"height\": 792.0\n",
        "    }\n",
        "  ],\n",
        "  \"regions\": [],\n",
        "  \"settings\": {\n",
        "    \"unit_system\": \"si\",\n",
        "    \"show_units\": true,\n",
        "    \"precision\": 4\n",
        "  }\n",
        "}\n"
    );
    let text = to_mcrab_string(&worksheet).unwrap();
    assert_eq!(text, expected);
    assert_eq!(to_mcrab_bytes(&worksheet).unwrap(), expected.as_bytes());
    assert!(!text.starts_with('\u{feff}'));
    assert!(!text.contains('\r'));
    assert!(text.ends_with("}\n"));
    assert!(!text.ends_with("\n\n"));

    let loaded = from_mcrab_str(&text).unwrap();
    assert_eq!(loaded, worksheet);
    assert_eq!(to_mcrab_string(&loaded).unwrap(), expected);

    let loaded_bytes = from_mcrab_bytes(expected.as_bytes()).unwrap();
    assert_eq!(loaded_bytes, worksheet);
    assert_eq!(loaded.pages, vec![Page::default()]);
    assert_eq!(loaded.settings, Settings::default());
    assert!(loaded.metadata.is_empty());
    assert_eq!(loaded.regions().len(), 0);
}

#[test]
fn parses_rfc_v0_full_example_and_preserves_it() {
    let example = r#"{
  "format": "mathcrab.worksheet",
  "version": 0,
  "title": "Beam deflection check",
  "pages": [
    { "width": 612.0, "height": 792.0 }
  ],
  "regions": [
    {
      "id": 0,
      "page": 0,
      "position": { "x": 72.0, "y": 72.0 },
      "size": { "width": 240.0, "height": 28.0 },
      "kind": "math",
      "statement": {
        "kind": "define",
        "name": "L",
        "expr": { "kind": "number", "value": 4.0 }
      }
    },
    {
      "id": 1,
      "page": 0,
      "position": { "x": 72.0, "y": 116.0 },
      "kind": "math",
      "statement": {
        "kind": "evaluate",
        "expr": {
          "kind": "binary",
          "op": "mul",
          "lhs": { "kind": "ident", "name": "L" },
          "rhs": { "kind": "ident", "name": "m" }
        }
      }
    },
    {
      "id": 2,
      "page": 0,
      "position": { "x": 72.0, "y": 164.0 },
      "size": { "width": 360.0, "height": 48.0 },
      "kind": "text",
      "text": "Beam length in metres.\nEdit values above; results recalculate in reading order."
    }
  ],
  "settings": {
    "unit_system": "si",
    "show_units": true,
    "precision": 4
  },
  "metadata": {
    "author": "example",
    "description": "Synthetic v0 example for the format test suite"
  }
}"#;

    let worksheet = from_mcrab_str(example).unwrap();
    assert_eq!(worksheet.title, "Beam deflection check");
    assert_eq!(worksheet.pages, vec![Page::default()]);
    assert_eq!(worksheet.settings, Settings::default());
    assert_eq!(worksheet.regions().len(), 3);

    assert_eq!(worksheet.regions()[0].id, 0);
    assert_eq!(worksheet.regions()[0].pos, Position { x: 72.0, y: 72.0 });
    assert_eq!(
        worksheet.region_size(0),
        Some(Size {
            width: 240.0,
            height: 28.0
        })
    );
    assert_eq!(
        worksheet.regions()[0].kind,
        RegionKind::Math(Statement::Define {
            name: "L".to_string(),
            expr: Expr::Number(4.0),
        })
    );

    assert_eq!(worksheet.regions()[1].id, 1);
    assert_eq!(worksheet.region_size(1), None);
    assert_eq!(
        worksheet.regions()[1].kind,
        RegionKind::Math(Statement::Evaluate(Expr::Binary {
            op: BinOp::Mul,
            lhs: Box::new(Expr::Ident("L".to_string())),
            rhs: Box::new(Expr::Ident("m".to_string())),
        }))
    );

    assert_eq!(worksheet.regions()[2].id, 2);
    assert_eq!(
        worksheet.region_size(2),
        Some(Size {
            width: 360.0,
            height: 48.0
        })
    );
    assert_eq!(
        worksheet.regions()[2].kind,
        RegionKind::Text(
            "Beam length in metres.\nEdit values above; results recalculate in reading order."
                .to_string()
        )
    );

    assert_eq!(
        worksheet.metadata.get("author").and_then(Value::as_str),
        Some("example")
    );
    assert_eq!(
        worksheet
            .metadata
            .get("description")
            .and_then(Value::as_str),
        Some("Synthetic v0 example for the format test suite")
    );

    let canonical = to_mcrab_string(&worksheet).unwrap();
    assert!(canonical.contains("\"format\": \"mathcrab.worksheet\""));
    assert!(canonical.contains("      \"width\": 612.0"));
    assert!(canonical.contains("      \"size\": {"));
    assert!(canonical.contains("\"metadata\": {"));
    let reloaded = from_mcrab_str(&canonical).unwrap();
    assert_eq!(reloaded, worksheet);
    assert_eq!(to_mcrab_string(&reloaded).unwrap(), canonical);
}

fn complex_worksheet() -> Worksheet {
    let mut worksheet = Worksheet::new("Full — café \"quoted\"\nsecond line");
    worksheet.pages.push(Page {
        width: 595.28,
        height: 841.89,
    });
    worksheet.settings = Settings {
        unit_system: UnitSystem::Cgs,
        show_units: false,
        precision: 12,
    };
    worksheet
        .metadata
        .insert("z".to_string(), json!({"b": [1, 2.5, "x"], "a": true}));
    worksheet.metadata.insert("a".to_string(), Value::Null);

    let id0 = worksheet.add(
        Position { x: 72.0, y: 72.0 },
        RegionKind::Math(Statement::Define {
            name: "energy".to_string(),
            expr: Expr::Binary {
                op: BinOp::Mul,
                lhs: Box::new(Expr::Ident("m".to_string())),
                rhs: Box::new(Expr::Binary {
                    op: BinOp::Pow,
                    lhs: Box::new(Expr::Ident("c".to_string())),
                    rhs: Box::new(Expr::Number(2.0)),
                }),
            },
        }),
    );
    assert_eq!(id0, 0);
    assert!(worksheet.set_region_size(
        id0,
        Some(Size {
            width: 240.0,
            height: 28.0,
        })
    ));

    let id1 = worksheet.add(
        Position { x: -12.5, y: 0.0 },
        RegionKind::Math(Statement::Evaluate(Expr::Binary {
            op: BinOp::Add,
            lhs: Box::new(Expr::Number(0.1)),
            rhs: Box::new(Expr::Binary {
                op: BinOp::Sub,
                lhs: Box::new(Expr::Neg(Box::new(Expr::Number(1.0)))),
                rhs: Box::new(Expr::Binary {
                    op: BinOp::Div,
                    lhs: Box::new(Expr::Number(0.5)),
                    rhs: Box::new(Expr::Number(2.0)),
                }),
            }),
        })),
    );
    assert_eq!(id1, 1);
    assert!(worksheet.set_region_page(id1, 1));

    let id2 = worksheet.add(
        Position { x: 12.25, y: 200.5 },
        RegionKind::Text("café \"quoted\" \\ slash\nline2\r\nthird\t\u{0001} emoji 😀".to_string()),
    );
    assert_eq!(id2, 2);

    let id3 = worksheet.add(
        Position { x: 0.0, y: -4.0 },
        RegionKind::Math(Statement::Evaluate(Expr::Call {
            name: "atan2".to_string(),
            args: vec![
                Expr::Ident("y".to_string()),
                Expr::Ident("x".to_string()),
                Expr::Neg(Box::new(Expr::Call {
                    name: "sqrt".to_string(),
                    args: vec![Expr::Number(9.0)],
                })),
                Expr::Call {
                    name: "max".to_string(),
                    args: Vec::new(),
                },
            ],
        })),
    );
    assert_eq!(id3, 3);

    worksheet.add(Position { x: 1.0, y: 2.0 }, RegionKind::Text(String::new()));
    worksheet
}

#[test]
fn full_model_round_trip_including_calls_unicode_and_metadata() {
    let original = complex_worksheet();
    let canonical = to_mcrab_string(&original).unwrap();
    assert!(canonical.starts_with("{\n"));
    assert!(!canonical.contains('\r'));
    assert!(canonical.ends_with("}\n"));
    assert!(!canonical.ends_with("\n\n"));

    let loaded = from_mcrab_str(&canonical).unwrap();
    assert_eq!(loaded, original);
    assert_eq!(loaded.title, original.title);
    assert_eq!(loaded.pages, original.pages);
    assert_eq!(loaded.settings, original.settings);
    assert_eq!(loaded.metadata, original.metadata);
    assert_eq!(loaded.regions(), original.regions());
    assert_eq!(loaded.region_size(0), original.region_size(0));
    assert_eq!(loaded.region_page(1), Some(1));
    assert_eq!(loaded.region_size(1), None);
    assert_eq!(loaded.region_page(0), Some(0));

    let text = "café \"quoted\" \\ slash\nline2\r\nthird\t\u{0001} emoji 😀";
    match &loaded.regions()[2].kind {
        RegionKind::Text(loaded_text) => assert_eq!(loaded_text, text),
        other => panic!("expected text region, got {other:?}"),
    }
    assert_eq!(
        loaded.regions()[3].kind,
        RegionKind::Math(Statement::Evaluate(Expr::Call {
            name: "atan2".to_string(),
            args: vec![
                Expr::Ident("y".to_string()),
                Expr::Ident("x".to_string()),
                Expr::Neg(Box::new(Expr::Call {
                    name: "sqrt".to_string(),
                    args: vec![Expr::Number(9.0)],
                })),
                Expr::Call {
                    name: "max".to_string(),
                    args: Vec::new(),
                },
            ],
        }))
    );

    assert_eq!(to_mcrab_string(&loaded).unwrap(), canonical);
    let reloaded = from_mcrab_str(&canonical).unwrap();
    assert_eq!(reloaded, loaded);

    // Metadata keys and nested metadata object keys are lexicographically sorted.
    let a_pos = canonical.find("\n    \"a\": null").unwrap();
    let z_pos = canonical.find("\n    \"z\": ").unwrap();
    assert!(a_pos < z_pos, "metadata top-level keys not sorted");
    let nested_a = canonical.find("\n      \"a\": true").unwrap();
    let nested_b = canonical.find("\n      \"b\": ").unwrap();
    assert!(nested_a < nested_b, "nested metadata keys not sorted");
}

#[test]
fn canonical_writer_sorts_regions_by_id_and_recomputes_sparse_next_id() {
    let input = json!({
        "format": "mathcrab.worksheet",
        "version": 0,
        "title": "sparse",
        "pages": [{"width": 612.0, "height": 792.0}],
        "regions": [
            {
                "id": 9,
                "page": 0,
                "position": {"x": 1.0, "y": 2.0},
                "kind": "text",
                "text": "nine"
            },
            {
                "id": 2,
                "page": 0,
                "position": {"x": 3.0, "y": 4.0},
                "kind": "text",
                "text": "two"
            },
            {
                "id": 5,
                "page": 0,
                "position": {"x": 5.0, "y": 6.0},
                "kind": "text",
                "text": "five"
            }
        ],
        "settings": {"unit_system": "si", "show_units": true, "precision": 4}
    });
    let mut worksheet = parse_value(&input).unwrap();
    assert_eq!(
        worksheet
            .regions()
            .iter()
            .map(|region| region.id)
            .collect::<Vec<_>>(),
        vec![9, 2, 5]
    );
    assert_eq!(
        worksheet.regions().iter().map(|r| r.id).collect::<Vec<_>>(),
        vec![9, 2, 5]
    );
    // next_id = max(id) + 1 = 10, despite file insertion order.
    assert_eq!(
        worksheet.add(Position::default(), RegionKind::Text("ten".to_string())),
        10
    );

    let canonical = to_mcrab_string(&worksheet).unwrap();
    let id2 = canonical.find("\"id\": 2").unwrap();
    let id5 = canonical.find("\"id\": 5").unwrap();
    let id9 = canonical.find("\"id\": 9").unwrap();
    let id10 = canonical.find("\"id\": 10").unwrap();
    assert!(id2 < id5 && id5 < id9 && id9 < id10);
    assert!(!canonical.contains("reading_order"));

    let loaded = from_mcrab_str(&canonical).unwrap();
    assert_eq!(
        loaded
            .regions()
            .iter()
            .map(|region| region.id)
            .collect::<Vec<_>>(),
        vec![2, 5, 9, 10]
    );
    assert_eq!(to_mcrab_string(&loaded).unwrap(), canonical);

    let empty = Worksheet::new("");
    let mut empty = from_mcrab_str(&to_mcrab_string(&empty).unwrap()).unwrap();
    assert_eq!(
        empty.add(Position::default(), RegionKind::Text(String::new())),
        0
    );
}

#[test]
fn float_fidelity_and_negative_zero_normalization() {
    let tricky = [
        0.1_f64,
        1e-300_f64,
        1.7976931348623157e308_f64,
        5e-324_f64,
        -0.0_f64,
    ];
    let mut worksheet = Worksheet::new("floats");
    for value in tricky {
        worksheet.add(
            Position { x: 0.0, y: 0.0 },
            RegionKind::Math(Statement::Evaluate(Expr::Number(value))),
        );
    }
    let canonical = to_mcrab_string(&worksheet).unwrap();
    assert!(!canonical.contains("-0.0"));
    assert!(canonical.contains("\"value\": 0.0"));
    let loaded = from_mcrab_str(&canonical).unwrap();
    for (index, expected) in tricky.iter().enumerate() {
        let RegionKind::Math(Statement::Evaluate(Expr::Number(actual))) =
            &loaded.regions()[index].kind
        else {
            panic!("expected number expression");
        };
        if *expected == 0.0 {
            assert_eq!(actual.to_bits(), 0.0_f64.to_bits());
        } else {
            assert_eq!(actual.to_bits(), expected.to_bits());
        }
    }
    assert_eq!(to_mcrab_string(&loaded).unwrap(), canonical);

    // Raw JSON -0.0 is accepted and canonicalized to 0.0 on write.
    let raw = json!({
        "format": "mathcrab.worksheet",
        "version": 0,
        "title": "neg zero",
        "pages": [{"width": 612.0, "height": 792.0}],
        "regions": [{
            "id": 0,
            "page": 0,
            "position": {"x": -0.0, "y": -0.0},
            "kind": "math",
            "statement": {"kind": "evaluate", "expr": {"kind": "number", "value": -0.0}}
        }],
        "settings": {"unit_system": "si", "show_units": true, "precision": 4}
    });
    let parsed = parse_value(&raw).unwrap();
    let canonical = to_mcrab_string(&parsed).unwrap();
    assert!(!canonical.contains("-0.0"));
    let reloaded = from_mcrab_str(&canonical).unwrap();
    let region = &reloaded.regions()[0];
    assert_eq!(region.pos.x.to_bits(), 0.0_f32.to_bits());
    assert_eq!(region.pos.y.to_bits(), 0.0_f32.to_bits());
    let RegionKind::Math(Statement::Evaluate(Expr::Number(value))) = region.kind else {
        panic!("expected number");
    };
    assert_eq!(value.to_bits(), 0.0_f64.to_bits());

    // f32 coordinates round-trip bit-exactly through shortest decimal output.
    let positions = [
        Position { x: 0.1, y: 12.25 },
        Position {
            x: -1.234_567e-30,
            y: 3.402_823_5e38,
        },
    ];
    let mut ws = Worksheet::new("f32");
    for pos in positions {
        ws.add(pos, RegionKind::Text(String::new()));
    }
    let canonical = to_mcrab_string(&ws).unwrap();
    let loaded = from_mcrab_str(&canonical).unwrap();
    for (index, expected) in positions.iter().enumerate() {
        let actual = loaded.regions()[index].pos;
        assert_eq!(actual.x.to_bits(), expected.x.to_bits());
        assert_eq!(actual.y.to_bits(), expected.y.to_bits());
    }
}

#[test]
fn loads_builtin_call_ast_and_all_operators_from_json() {
    let doc = json!({
        "format": "mathcrab.worksheet",
        "version": 0,
        "title": "ops",
        "pages": [{"width": 612.0, "height": 792.0}],
        "regions": [{
            "id": 0,
            "page": 0,
            "position": {"x": 0.0, "y": 0.0},
            "kind": "math",
            "statement": {
                "kind": "evaluate",
                "expr": {
                    "kind": "call",
                    "name": "sin",
                    "args": [
                        {"kind": "binary", "op": "add", "lhs": {"kind": "number", "value": 1.0}, "rhs": {"kind": "number", "value": 2.0}},
                        {"kind": "binary", "op": "sub", "lhs": {"kind": "ident", "name": "x"}, "rhs": {"kind": "neg", "expr": {"kind": "number", "value": 3.0}}},
                        {"kind": "binary", "op": "mul", "lhs": {"kind": "number", "value": 4.0}, "rhs": {"kind": "number", "value": 5.0}},
                        {"kind": "binary", "op": "div", "lhs": {"kind": "number", "value": 6.0}, "rhs": {"kind": "number", "value": 7.0}},
                        {"kind": "binary", "op": "pow", "lhs": {"kind": "number", "value": 8.0}, "rhs": {"kind": "number", "value": 9.0}}
                    ]
                }
            }
        }],
        "settings": {"unit_system": "si", "show_units": true, "precision": 4}
    });
    let worksheet = parse_value(&doc).unwrap();
    let RegionKind::Math(Statement::Evaluate(Expr::Call { name, args })) =
        &worksheet.regions()[0].kind
    else {
        panic!("expected call");
    };
    assert_eq!(name, "sin");
    assert_eq!(args.len(), 5);
    assert!(matches!(args[0], Expr::Binary { op: BinOp::Add, .. }));
    assert!(matches!(args[1], Expr::Binary { op: BinOp::Sub, .. }));
    assert!(matches!(args[2], Expr::Binary { op: BinOp::Mul, .. }));
    assert!(matches!(args[3], Expr::Binary { op: BinOp::Div, .. }));
    assert!(matches!(args[4], Expr::Binary { op: BinOp::Pow, .. }));
}

#[test]
fn rejects_invalid_utf8_bom_and_malformed_json() {
    let invalid = from_mcrab_bytes(&[0x7b, 0xFF, 0x7d]).unwrap_err();
    assert!(matches!(invalid, McrabError::InvalidUtf8(_)));
    assert!(std::error::Error::source(&invalid).is_some());

    let mut with_bom = vec![0xEF, 0xBB, 0xBF];
    with_bom.extend_from_slice(minimal_doc_string().as_bytes());
    let error = from_mcrab_bytes(&with_bom).unwrap_err();
    assert!(matches!(error, McrabError::BomRejected));
    assert!(error.to_string().contains("BOM"));

    let error = from_mcrab_str("\u{FEFF}{}").unwrap_err();
    assert!(matches!(error, McrabError::BomRejected));

    for malformed in [
        "",
        "{",
        "{\"format\": \"mathcrab.worksheet\",}",
        "{\"format\": \"mathcrab.worksheet\"} trailing",
        "NaN",
        "Infinity",
        "[1, 2,]",
        "// comment\n{}",
    ] {
        let error = from_mcrab_str(malformed).unwrap_err();
        assert!(
            matches!(error, McrabError::InvalidJson(_)),
            "malformed input {malformed:?} gave {error:?}"
        );
    }

    let overflow = minimal_doc_string().replace("\"precision\":4", "\"precision\":1e999");
    let error = from_mcrab_str(&overflow).unwrap_err();
    assert!(matches!(error, McrabError::InvalidJson(_)));

    // Duplicate keys at top level and nested inside metadata are strict errors.
    let duplicate_top =
        minimal_doc_string().replace("\"title\":\"\"", "\"title\":\"a\",\"title\":\"b\"");
    let error = from_mcrab_str(&duplicate_top).unwrap_err();
    assert!(matches!(error, McrabError::InvalidJson(_)));
    assert!(error.to_string().contains("duplicate"));

    let duplicate_metadata = minimal_doc_string().replacen(
        "\"settings\"",
        "\"metadata\": {\"k\": 1, \"k\": 2}, \"settings\"",
        1,
    );
    let error = from_mcrab_str(&duplicate_metadata).unwrap_err();
    assert!(matches!(error, McrabError::InvalidJson(_)));
    assert!(error.to_string().contains("duplicate"));
}

#[test]
fn header_format_and_version_errors_are_stable() {
    let mut doc = minimal_doc();
    doc.as_object_mut().unwrap().remove("format");
    let error = parse_value(&doc).unwrap_err();
    assert!(matches!(error, McrabError::UnsupportedFormat(_)));

    let mut doc = minimal_doc();
    doc["format"] = json!("not.mathcrab");
    let error = parse_value(&doc).unwrap_err();
    assert!(matches!(error, McrabError::UnsupportedFormat(_)));
    assert!(error.to_string().contains("not.mathcrab"));

    let mut doc = minimal_doc();
    doc["format"] = json!(42);
    let error = parse_value(&doc).unwrap_err();
    assert!(matches!(error, McrabError::UnsupportedFormat(_)));

    for version in [
        json!(1),
        json!(999),
        json!(-1),
        json!("0"),
        json!(0.5),
        json!(true),
        Value::Null,
    ] {
        let mut doc = minimal_doc();
        doc["version"] = version;
        let error = parse_value(&doc).unwrap_err();
        match error {
            McrabError::UnsupportedVersion { max_supported, .. } => {
                assert_eq!(max_supported, FORMAT_VERSION)
            }
            other => panic!("expected UnsupportedVersion, got {other:?}"),
        }
    }

    let mut doc = minimal_doc();
    doc.as_object_mut().unwrap().remove("version");
    let error = parse_value(&doc).unwrap_err();
    match error {
        McrabError::UnsupportedVersion { found, .. } => assert_eq!(found, "missing"),
        other => panic!("expected UnsupportedVersion, got {other:?}"),
    }

    // Version 0.0 has a fractional JSON representation and is not an integer.
    let fractional = minimal_doc_string().replace("\"version\":0", "\"version\":0.0");
    let error = from_mcrab_str(&fractional).unwrap_err();
    assert!(matches!(error, McrabError::UnsupportedVersion { .. }));
}

#[test]
fn rejects_unknown_fields_and_reserved_tags_with_paths() {
    let mut doc = minimal_doc();
    doc["extra"] = json!(1);
    let error = parse_value(&doc).unwrap_err();
    expect_validation_path(error, "extra");

    let mut doc = minimal_doc();
    doc["regions"] = json!([{
        "id": 0,
        "page": 0,
        "position": {"x": 1.0, "y": 2.0},
        "kind": "text",
        "text": "ok",
        "extra": true
    }]);
    let error = parse_value(&doc).unwrap_err();
    expect_validation_path(error, "regions[0].extra");

    let mut doc = minimal_doc();
    doc["settings"]["extra"] = json!(1);
    let error = parse_value(&doc).unwrap_err();
    expect_validation_path(error, "settings.extra");

    let mut doc = minimal_doc();
    doc["regions"] = json!([{
        "id": 0,
        "page": 0,
        "position": {"x": 1.0, "y": 2.0},
        "kind": "math",
        "statement": {"kind": "define", "name": "x", "expr": {"kind": "number", "value": 1.0}, "extra": 1}
    }]);
    let error = parse_value(&doc).unwrap_err();
    expect_validation_path(error, "regions[0].statement.extra");

    let mut doc = minimal_doc();
    doc["regions"] = json!([{
        "id": 0,
        "page": 0,
        "position": {"x": 1.0, "y": 2.0},
        "kind": "math",
        "statement": {"kind": "evaluate", "expr": {"kind": "number", "value": 1.0, "extra": 1}}
    }]);
    let error = parse_value(&doc).unwrap_err();
    expect_validation_path(error, "regions[0].statement.expr.extra");

    // Reserved or unknown region kinds fail closed.
    for kind in ["container", "chart", "unknown"] {
        let mut doc = minimal_doc();
        doc["regions"] = json!([{
            "id": 0,
            "page": 0,
            "position": {"x": 1.0, "y": 2.0},
            "kind": kind
        }]);
        let error = parse_value(&doc).unwrap_err();
        expect_unsupported_feature(error, "regions[0].kind");
    }

    let mut doc = minimal_doc();
    doc["regions"] = json!([{
        "id": 0,
        "page": 0,
        "position": {"x": 1.0, "y": 2.0},
        "kind": "math",
        "statement": {"kind": "solve", "expr": {"kind": "number", "value": 1.0}}
    }]);
    expect_unsupported_feature(parse_value(&doc).unwrap_err(), "regions[0].statement.kind");

    let mut doc = minimal_doc();
    doc["regions"] = json!([{
        "id": 0,
        "page": 0,
        "position": {"x": 1.0, "y": 2.0},
        "kind": "math",
        "statement": {"kind": "evaluate", "expr": {"kind": "tensor", "items": []}}
    }]);
    expect_unsupported_feature(
        parse_value(&doc).unwrap_err(),
        "regions[0].statement.expr.kind",
    );

    let mut doc = minimal_doc();
    doc["regions"] = json!([{
        "id": 0,
        "page": 0,
        "position": {"x": 1.0, "y": 2.0},
        "kind": "math",
        "statement": {
            "kind": "evaluate",
            "expr": {
                "kind": "binary",
                "op": "mod",
                "lhs": {"kind": "number", "value": 1.0},
                "rhs": {"kind": "number", "value": 2.0}
            }
        }
    }]);
    expect_validation_path(
        parse_value(&doc).unwrap_err(),
        "regions[0].statement.expr.op",
    );
}

#[test]
fn validates_identifiers_and_ast_shapes() {
    for invalid_name in ["", "1x", "a-b", "a b", "$x", "x.y", "α β"] {
        let mut doc = minimal_doc();
        doc["regions"] = json!([{
            "id": 0,
            "page": 0,
            "position": {"x": 1.0, "y": 2.0},
            "kind": "math",
            "statement": {
                "kind": "define",
                "name": invalid_name,
                "expr": {"kind": "number", "value": 1.0}
            }
        }]);
        let error = parse_value(&doc).unwrap_err();
        expect_validation_path(error, "regions[0].statement.name");
    }

    let mut doc = minimal_doc();
    doc["regions"] = json!([{
        "id": 0,
        "page": 0,
        "position": {"x": 1.0, "y": 2.0},
        "kind": "math",
        "statement": {
            "kind": "evaluate",
            "expr": {"kind": "ident", "name": "bad-name"}
        }
    }]);
    expect_validation_path(
        parse_value(&doc).unwrap_err(),
        "regions[0].statement.expr.name",
    );

    let mut doc = minimal_doc();
    doc["regions"] = json!([{
        "id": 0,
        "page": 0,
        "position": {"x": 1.0, "y": 2.0},
        "kind": "math",
        "statement": {
            "kind": "evaluate",
            "expr": {"kind": "call", "name": "bad name", "args": []}
        }
    }]);
    expect_validation_path(
        parse_value(&doc).unwrap_err(),
        "regions[0].statement.expr.name",
    );

    // Missing/wrongly typed AST fields.
    let mut doc = minimal_doc();
    doc["regions"] = json!([{
        "id": 0,
        "page": 0,
        "position": {"x": 1.0, "y": 2.0},
        "kind": "math",
        "statement": {"kind": "define", "name": "x"}
    }]);
    expect_validation_path(parse_value(&doc).unwrap_err(), "regions[0].statement.expr");

    let mut doc = minimal_doc();
    doc["regions"] = json!([{
        "id": 0,
        "page": 0,
        "position": {"x": 1.0, "y": 2.0},
        "kind": "math",
        "statement": {"kind": "evaluate", "expr": {"kind": "number", "value": "4"}}
    }]);
    expect_validation_path(
        parse_value(&doc).unwrap_err(),
        "regions[0].statement.expr.value",
    );

    let mut doc = minimal_doc();
    doc["regions"] = json!([{
        "id": 0,
        "page": 0,
        "position": {"x": 1.0, "y": 2.0},
        "kind": "math",
        "statement": {"kind": "evaluate", "expr": {"kind": "call", "name": "sqrt", "args": {}}}
    }]);
    expect_validation_path(
        parse_value(&doc).unwrap_err(),
        "regions[0].statement.expr.args",
    );

    let mut doc = minimal_doc();
    doc["regions"] = json!([{
        "id": 0,
        "page": 0,
        "position": {"x": 1.0, "y": 2.0},
        "kind": "math",
        "statement": {"kind": "evaluate", "expr": {"kind": "number", "value": 1.0}}
    }]);
    doc["regions"][0].as_object_mut().unwrap().remove("kind");
    expect_validation_path(parse_value(&doc).unwrap_err(), "regions[0].kind");
}

#[test]
fn validates_regions_positions_sizes_pages_and_ids() {
    // Invalid position fields.
    let cases = [
        (
            json!({"id": 0, "page": 0, "position": {"x": "1", "y": 2.0}, "kind": "text", "text": "x"}),
            "regions[0].position.x",
        ),
        (
            json!({"id": 0, "page": 0, "position": {"x": 1.0}, "kind": "text", "text": "x"}),
            "regions[0].position.y",
        ),
        (
            json!({"id": 0, "page": 0, "position": {"x": 1e40, "y": 2.0}, "kind": "text", "text": "x"}),
            "regions[0].position.x",
        ),
        (
            json!({"id": 0, "page": 0, "position": {"x": 1.0, "y": 2.0, "z": 3.0}, "kind": "text", "text": "x"}),
            "regions[0].position.z",
        ),
        (
            json!({"id": 0, "page": 0, "position": {"x": 1.0, "y": 2.0}, "size": {"width": 0.0, "height": 1.0}, "kind": "text", "text": "x"}),
            "regions[0].size.width",
        ),
        (
            json!({"id": 0, "page": 0, "position": {"x": 1.0, "y": 2.0}, "size": {"width": 1.0, "height": -1.0}, "kind": "text", "text": "x"}),
            "regions[0].size.height",
        ),
        (
            json!({"id": 0, "page": 0, "position": {"x": 1.0, "y": 2.0}, "size": {"width": 1e40, "height": 1.0}, "kind": "text", "text": "x"}),
            "regions[0].size.width",
        ),
        (
            json!({"id": 0, "page": 0, "position": {"x": 1.0, "y": 2.0}, "kind": "text", "text": 4}),
            "regions[0].text",
        ),
        (
            json!({"id": 0, "page": 0, "position": {"x": 1.0, "y": 2.0}, "kind": "math", "statement": null}),
            "regions[0].statement",
        ),
        (
            json!({"id": 0, "page": 0, "position": {"x": 1.0, "y": 2.0}, "kind": "math", "statement": {"kind": "evaluate", "expr": {"kind": "number", "value": 1.0}}, "text": "nope"}),
            "regions[0].text",
        ),
    ];
    for (region, expected_path) in cases {
        let mut doc = minimal_doc();
        doc["regions"] = json!([region]);
        expect_validation_path(parse_value(&doc).unwrap_err(), expected_path);
    }

    // Duplicate IDs.
    let mut doc = minimal_doc();
    let region = sample_region_math_statement();
    doc["regions"] = json!([region.clone(), {
        "id": 0,
        "page": 0,
        "position": {"x": 2.0, "y": 2.0},
        "kind": "text",
        "text": "dup"
    }]);
    expect_validation_path(parse_value(&doc).unwrap_err(), "regions[1].id");

    // Page ranges and integer shape.
    for page in [json!(1), json!(-1), json!(0.0), json!("0")] {
        let mut doc = minimal_doc();
        let mut region = sample_region_math_statement();
        region["page"] = page;
        doc["regions"] = json!([region]);
        expect_validation_path(parse_value(&doc).unwrap_err(), "regions[0].page");
    }

    // Region ID shape.
    for id in [json!(-1), json!(1.0), json!("0"), json!(null)] {
        let mut doc = minimal_doc();
        let mut region = sample_region_math_statement();
        region["id"] = id;
        doc["regions"] = json!([region]);
        expect_validation_path(parse_value(&doc).unwrap_err(), "regions[0].id");
    }

    // Invalid pages.
    let page_cases = [
        (json!([]), "pages"),
        (json!([{"width": 0.0, "height": 792.0}]), "pages[0].width"),
        (json!([{"width": -1.0, "height": 792.0}]), "pages[0].width"),
        (
            json!([{"width": 1000000.5, "height": 792.0}]),
            "pages[0].width",
        ),
        (json!([{"width": 612.0, "height": 0.0}]), "pages[0].height"),
        (json!([{"width": 612.0}]), "pages[0].height"),
        (
            json!([{"width": 612.0, "height": 792.0, "extra": 1}]),
            "pages[0].extra",
        ),
        (json!([{"width": "612", "height": 792.0}]), "pages[0].width"),
    ];
    for (pages, expected_path) in page_cases {
        let mut doc = minimal_doc();
        doc["pages"] = pages;
        expect_validation_path(parse_value(&doc).unwrap_err(), expected_path);
    }

    // Unknown fields / malformed regions arrays and titles.
    let mut doc = minimal_doc();
    doc["regions"] = json!({});
    expect_validation_path(parse_value(&doc).unwrap_err(), "regions");
    let mut doc = minimal_doc();
    doc["title"] = json!(4);
    expect_validation_path(parse_value(&doc).unwrap_err(), "title");
}

#[test]
fn validates_settings_and_metadata() {
    let setting_cases = [
        (json!("imperial"), "settings.unit_system"),
        (json!(1), "settings.unit_system"),
        (json!("yes"), "settings.show_units"),
        (json!(0), "settings.precision"),
        (json!(16), "settings.precision"),
        (json!(-1), "settings.precision"),
        (json!(4.0), "settings.precision"),
        (json!("4"), "settings.precision"),
    ];
    for (value, expected_path) in setting_cases {
        let mut doc = minimal_doc();
        if expected_path == "settings.unit_system" {
            doc["settings"]["unit_system"] = value;
        } else if expected_path == "settings.show_units" {
            doc["settings"]["show_units"] = value;
        } else {
            doc["settings"]["precision"] = value;
        }
        expect_validation_path(parse_value(&doc).unwrap_err(), expected_path);
    }

    let mut doc = minimal_doc();
    doc["settings"]
        .as_object_mut()
        .unwrap()
        .remove("show_units");
    expect_validation_path(parse_value(&doc).unwrap_err(), "settings.show_units");

    // Metadata accepts arbitrary JSON values and is preserved.
    let mut doc = minimal_doc();
    doc["metadata"] = json!({
        "provenance": {"source": "synthetic", "checksum": 1234567890123u64},
        "flags": [true, false, null, 1.5, {"nested": ["é"]}]
    });
    let worksheet = parse_value(&doc).unwrap();
    assert_eq!(worksheet.metadata.len(), 2);
    let canonical = to_mcrab_string(&worksheet).unwrap();
    assert_eq!(from_mcrab_str(&canonical).unwrap(), worksheet);

    // Metadata must be an object and stay under its byte cap.
    let mut doc = minimal_doc();
    doc["metadata"] = json!([1, 2]);
    expect_validation_path(parse_value(&doc).unwrap_err(), "metadata");

    let mut doc = minimal_doc();
    doc["metadata"] = json!({"blob": "x".repeat(MAX_METADATA_BYTES + 1)});
    let error = parse_value(&doc).unwrap_err();
    expect_validation_path(error, "metadata");
}

#[test]
fn enforces_json_ast_file_metadata_and_region_limits() {
    // JSON recursion depth cap (root container counts as 1).
    let mut deep_json = minimal_doc_string();
    // Build a deeply nested metadata value by inserting arrays around a number.
    let nested = format!(
        "{}{}{}",
        "[".repeat(MAX_JSON_DEPTH + 2),
        "0",
        "]".repeat(MAX_JSON_DEPTH + 2)
    );
    deep_json = deep_json.replacen(
        "\"settings\"",
        &format!("\"metadata\": {{\"deep\": {nested}}}, \"settings\""),
        1,
    );
    let error = from_mcrab_str(&deep_json).unwrap_err();
    assert!(
        matches!(error, McrabError::Validation { .. }),
        "expected depth rejection, got {error:?}"
    );

    // Deep AST via JSON is rejected by the JSON depth cap.
    let mut expr = json!({"kind": "number", "value": 1.0});
    for _ in 0..(MAX_JSON_DEPTH + 5) {
        expr = json!({"kind": "neg", "expr": expr});
    }
    let mut doc = minimal_doc();
    doc["regions"] = json!([{
        "id": 0,
        "page": 0,
        "position": {"x": 0.0, "y": 0.0},
        "kind": "math",
        "statement": {"kind": "evaluate", "expr": expr}
    }]);
    let serialized = serde_json::to_string(&doc).unwrap();
    let error = from_mcrab_str(&serialized).unwrap_err();
    assert!(
        matches!(error, McrabError::Validation { .. }),
        "expected depth rejection, got {error:?}"
    );

    // Moderate AST depth round-trips (well under both caps).
    let mut expr = Expr::Number(1.0);
    for _ in 0..MAX_AST_DEPTH.min(80) {
        expr = Expr::Neg(Box::new(expr));
    }
    let mut ws = Worksheet::new("deep");
    ws.add(
        Position::default(),
        RegionKind::Math(Statement::Evaluate(expr)),
    );
    let text = to_mcrab_string(&ws).unwrap();
    let loaded = from_mcrab_str(&text).unwrap();
    assert_eq!(loaded, ws);

    // Writer rejects ASTs whose JSON encoding would exceed the JSON depth cap.
    let mut too_deep_expr = Expr::Number(1.0);
    for _ in 0..(MAX_JSON_DEPTH + 10) {
        too_deep_expr = Expr::Neg(Box::new(too_deep_expr));
    }
    let mut deep_ws = Worksheet::new("too deep");
    deep_ws.add(
        Position::default(),
        RegionKind::Math(Statement::Evaluate(too_deep_expr)),
    );
    let error = to_mcrab_string(&deep_ws).unwrap_err();
    assert!(matches!(error, McrabError::Validation { .. }));

    // File byte cap is enforced before parsing.
    let huge = vec![b' '; MAX_FILE_BYTES + 1];
    let error = from_mcrab_bytes(&huge).unwrap_err();
    assert!(matches!(error, McrabError::Validation { .. }));
    let error = read_mcrab_reader(Cursor::new(huge)).unwrap_err();
    assert!(matches!(error, McrabError::Validation { .. }));

    // Region count cap is enforced by the writer before producing partial bytes.
    let mut many = Worksheet::new("many");
    for _ in 0..=MAX_REGIONS {
        many.add(Position::default(), RegionKind::Text(String::new()));
    }
    let error = to_mcrab_string(&many).unwrap_err();
    assert!(matches!(error, McrabError::Validation { ref path, .. } if path == "regions"));

    // Metadata depth and byte caps are enforced by the writer.
    let mut deep_meta = Worksheet::new("meta");
    let mut value = Value::Number(1.into());
    for _ in 0..MAX_JSON_DEPTH {
        value = Value::Array(vec![value]);
    }
    for _ in 0..MAX_JSON_DEPTH {
        let mut map = Map::new();
        map.insert("a".to_string(), value);
        value = Value::Object(map);
    }
    deep_meta.metadata.insert("deep".to_string(), value);
    let error = to_mcrab_string(&deep_meta).unwrap_err();
    assert!(matches!(error, McrabError::Validation { .. }));

    let mut huge_meta = Worksheet::new("meta");
    huge_meta.metadata.insert(
        "blob".to_string(),
        Value::String("x".repeat(MAX_METADATA_BYTES + 1)),
    );
    let error = to_mcrab_string(&huge_meta).unwrap_err();
    assert!(matches!(error, McrabError::Validation { ref path, .. } if path == "metadata"));
}

#[test]
fn canonical_writer_rejects_invalid_model_values() {
    let mut bad_pos = Worksheet::new("nan");
    bad_pos.add(
        Position {
            x: f32::NAN,
            y: 0.0,
        },
        RegionKind::Text(String::new()),
    );
    let error = to_mcrab_string(&bad_pos).unwrap_err();
    expect_validation_path(error, "regions[0].position.x");

    let mut bad_y = Worksheet::new("inf");
    bad_y.add(
        Position {
            x: 0.0,
            y: f32::INFINITY,
        },
        RegionKind::Text(String::new()),
    );
    let error = to_mcrab_string(&bad_y).unwrap_err();
    expect_validation_path(error, "regions[0].position.y");

    let mut bad_number = Worksheet::new("ast-nan");
    bad_number.add(
        Position::default(),
        RegionKind::Math(Statement::Evaluate(Expr::Number(f64::NAN))),
    );
    let error = to_mcrab_string(&bad_number).unwrap_err();
    expect_validation_path(error, "regions[0].statement.expr.value");

    let mut bad_inf = Worksheet::new("ast-inf");
    bad_inf.add(
        Position::default(),
        RegionKind::Math(Statement::Evaluate(Expr::Number(f64::INFINITY))),
    );
    assert!(matches!(
        to_mcrab_string(&bad_inf).unwrap_err(),
        McrabError::Validation { .. }
    ));

    let mut bad_define = Worksheet::new("ident");
    bad_define.add(
        Position::default(),
        RegionKind::Math(Statement::Define {
            name: "not valid".to_string(),
            expr: Expr::Number(1.0),
        }),
    );
    let error = to_mcrab_string(&bad_define).unwrap_err();
    expect_validation_path(error, "regions[0].statement.name");

    let mut bad_ident = Worksheet::new("ident");
    bad_ident.add(
        Position::default(),
        RegionKind::Math(Statement::Evaluate(Expr::Ident("x-1".to_string()))),
    );
    let error = to_mcrab_string(&bad_ident).unwrap_err();
    expect_validation_path(error, "regions[0].statement.expr.name");

    let mut bad_call = Worksheet::new("call");
    bad_call.add(
        Position::default(),
        RegionKind::Math(Statement::Evaluate(Expr::Call {
            name: "sqrt!".to_string(),
            args: Vec::new(),
        })),
    );
    let error = to_mcrab_string(&bad_call).unwrap_err();
    expect_validation_path(error, "regions[0].statement.expr.name");

    let mut no_pages = Worksheet::new("pages");
    no_pages.pages.clear();
    let error = to_mcrab_string(&no_pages).unwrap_err();
    expect_validation_path(error, "pages");

    let mut bad_page = Worksheet::new("page");
    bad_page.pages[0].width = 0.0;
    let error = to_mcrab_string(&bad_page).unwrap_err();
    expect_validation_path(error, "pages[0].width");

    let mut huge_page = Worksheet::new("page");
    huge_page.pages[0].height = MAX_PAGE_DIMENSION_PT + 1.0;
    let error = to_mcrab_string(&huge_page).unwrap_err();
    expect_validation_path(error, "pages[0].height");

    let mut bad_precision = Worksheet::new("precision");
    bad_precision.settings.precision = 0;
    let error = to_mcrab_string(&bad_precision).unwrap_err();
    expect_validation_path(error, "settings.precision");
    bad_precision.settings.precision = 16;
    expect_validation_path(
        to_mcrab_string(&bad_precision).unwrap_err(),
        "settings.precision",
    );

    let mut bad_size = Worksheet::new("size");
    let id = bad_size.add(Position::default(), RegionKind::Text(String::new()));
    assert!(bad_size.set_region_size(
        id,
        Some(Size {
            width: 0.0,
            height: 1.0,
        })
    ));
    let error = to_mcrab_string(&bad_size).unwrap_err();
    expect_validation_path(error, "regions[0].size.width");

    assert!(bad_size.set_region_size(
        id,
        Some(Size {
            width: 1.0,
            height: f32::NAN,
        })
    ));
    let error = to_mcrab_string(&bad_size).unwrap_err();
    expect_validation_path(error, "regions[0].size.height");

    // Out-of-range page stored on a region is rejected by the writer.
    let mut bad_region_page = Worksheet::new("page ref");
    let id = bad_region_page.add(Position::default(), RegionKind::Text(String::new()));
    assert!(bad_region_page.set_region_page(id, 4));
    let error = to_mcrab_string(&bad_region_page).unwrap_err();
    expect_validation_path(error, "regions[0].page");
}

#[test]
fn reads_and_writes_paths_and_readers_with_fail_closed_writes() {
    let worksheet = complex_worksheet();
    let bytes = to_mcrab_bytes(&worksheet).unwrap();
    let from_reader = read_mcrab_reader(Cursor::new(bytes.clone())).unwrap();
    assert_eq!(from_reader, worksheet);

    let path = std::env::temp_dir().join(format!(
        "mathcrab-document-mcrab-{}.mcrab",
        std::process::id()
    ));
    write_mcrab_path(&path, &worksheet).unwrap();
    let written = std::fs::read(&path).unwrap();
    assert_eq!(written, bytes);
    let from_path = read_mcrab_path(&path).unwrap();
    assert_eq!(from_path, worksheet);

    // A failed serialize must not truncate or replace an existing file.
    let sentinel = b"keep me";
    std::fs::write(&path, sentinel).unwrap();
    let mut invalid = Worksheet::new("invalid");
    invalid.add(
        Position {
            x: f32::NAN,
            y: 0.0,
        },
        RegionKind::Text(String::new()),
    );
    let error = write_mcrab_path(&path, &invalid).unwrap_err();
    assert!(matches!(error, McrabError::Validation { .. }));
    assert_eq!(std::fs::read(&path).unwrap(), sentinel);
    let _ = std::fs::remove_file(&path);

    let missing = std::env::temp_dir().join(format!(
        "mathcrab-document-mcrab-missing-{}.mcrab",
        std::process::id()
    ));
    let error = read_mcrab_path(&missing).unwrap_err();
    assert!(matches!(error, McrabError::Io(_)));
    assert!(std::error::Error::source(&error).is_some());
    assert!(error.to_string().contains("i/o error"));
}

#[test]
fn constant_metadata_matches_schema_header() {
    assert_eq!(FORMAT_NAME, "mathcrab.worksheet");
    assert_eq!(FORMAT_VERSION, 0);
    assert_eq!(
        FORMAT_VERSION,
        mathcrab_document::mcrab::MAX_SUPPORTED_VERSION
    );

    // Defaults documented by RFC 0002.
    assert_eq!(
        Page::default(),
        Page {
            width: 612.0,
            height: 792.0
        }
    );
    assert_eq!(
        Settings::default(),
        Settings {
            unit_system: UnitSystem::Si,
            show_units: true,
            precision: 4
        }
    );
    let _empty_metadata: Metadata = Metadata::new();
}

#[test]
fn round_trips_bool_string_affine_not_compare_and_logical_ast_nodes() {
    let mut worksheet = Worksheet::new("WP-09 AST variants");
    let statements = vec![
        Statement::Evaluate(Expr::Bool(true)),
        Statement::Evaluate(Expr::String("café \"quoted\" \\ slash\nline".to_string())),
        Statement::Evaluate(Expr::AffineQuantity {
            value: 20.0,
            unit: "°C".to_string(),
        }),
        Statement::Evaluate(Expr::Not(Box::new(Expr::Compare {
            op: CompareOp::Eq,
            lhs: Box::new(Expr::Ident("x".to_string())),
            rhs: Box::new(Expr::Number(1.0)),
        }))),
        Statement::Define {
            name: "flag".to_string(),
            expr: Expr::Logical {
                op: LogicalOp::And,
                lhs: Box::new(Expr::Bool(true)),
                rhs: Box::new(Expr::Logical {
                    op: LogicalOp::Or,
                    lhs: Box::new(Expr::Bool(false)),
                    rhs: Box::new(Expr::Compare {
                        op: CompareOp::Ge,
                        lhs: Box::new(Expr::AffineQuantity {
                            value: 68.0,
                            unit: "°F".to_string(),
                        }),
                        rhs: Box::new(Expr::Number(273.15)),
                    }),
                }),
            },
        },
        Statement::Evaluate(Expr::Compare {
            op: CompareOp::Ne,
            lhs: Box::new(Expr::Ident("a".to_string())),
            rhs: Box::new(Expr::Ident("b".to_string())),
        }),
    ];
    for statement in statements {
        worksheet.add(Position::default(), RegionKind::Math(statement));
    }

    let canonical = to_mcrab_string(&worksheet).unwrap();
    assert!(canonical.contains("\"kind\": \"bool\""));
    assert!(canonical.contains("\"kind\": \"string\""));
    assert!(canonical.contains("\"kind\": \"affine_quantity\""));
    assert!(canonical.contains("\"kind\": \"not\""));
    assert!(canonical.contains("\"kind\": \"compare\""));
    assert!(canonical.contains("\"kind\": \"logical\""));
    let loaded = from_mcrab_str(&canonical).unwrap();
    assert_eq!(loaded, worksheet);
    assert_eq!(to_mcrab_string(&loaded).unwrap(), canonical);
}

#[test]
fn rejects_malformed_wp09_expression_nodes() {
    let mut doc = minimal_doc();
    doc["regions"] = json!([{
        "id": 0,
        "page": 0,
        "position": {"x": 1.0, "y": 2.0},
        "kind": "math",
        "statement": {"kind": "evaluate", "expr": {"kind": "bool", "value": 1}}
    }]);
    expect_validation_path(
        parse_value(&doc).unwrap_err(),
        "regions[0].statement.expr.value",
    );

    let mut doc = minimal_doc();
    doc["regions"] = json!([{
        "id": 0,
        "page": 0,
        "position": {"x": 1.0, "y": 2.0},
        "kind": "math",
        "statement": {
            "kind": "evaluate",
            "expr": {"kind": "affine_quantity", "value": 20.0, "unit": ""}
        }
    }]);
    expect_validation_path(
        parse_value(&doc).unwrap_err(),
        "regions[0].statement.expr.unit",
    );

    let mut doc = minimal_doc();
    doc["regions"] = json!([{
        "id": 0,
        "page": 0,
        "position": {"x": 1.0, "y": 2.0},
        "kind": "math",
        "statement": {
            "kind": "evaluate",
            "expr": {
                "kind": "compare",
                "op": "approx",
                "lhs": {"kind": "number", "value": 1.0},
                "rhs": {"kind": "number", "value": 2.0}
            }
        }
    }]);
    expect_validation_path(
        parse_value(&doc).unwrap_err(),
        "regions[0].statement.expr.op",
    );

    let mut doc = minimal_doc();
    doc["regions"] = json!([{
        "id": 0,
        "page": 0,
        "position": {"x": 1.0, "y": 2.0},
        "kind": "math",
        "statement": {
            "kind": "evaluate",
            "expr": {
                "kind": "logical",
                "op": "xor",
                "lhs": {"kind": "bool", "value": true},
                "rhs": {"kind": "bool", "value": false}
            }
        }
    }]);
    expect_validation_path(
        parse_value(&doc).unwrap_err(),
        "regions[0].statement.expr.op",
    );
}

#[test]
fn round_trips_vectors_matrices_ranges_and_index_ast_nodes() {
    let mut worksheet = Worksheet::new("WP-10 AST variants");
    let vector = Expr::Vector(vec![
        Expr::Number(1.0),
        Expr::Ident("m".to_string()),
        Expr::Number(25.0),
    ]);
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
    let range = Expr::Range {
        start: Box::new(Expr::Number(0.0)),
        next: None,
        end: Box::new(Expr::Number(10.0)),
    };
    let stepped = Expr::Range {
        start: Box::new(Expr::Number(0.0)),
        next: Some(Box::new(Expr::Number(2.0))),
        end: Box::new(Expr::Number(10.0)),
    };
    let index = Expr::Index {
        target: Box::new(Expr::Ident("A".to_string())),
        indices: vec![Expr::Number(0.0), Expr::Number(1.0)],
    };
    let range_index = Expr::Index {
        target: Box::new(Expr::Ident("r".to_string())),
        indices: vec![Expr::Number(3.0)],
    };
    let statements = vec![
        Statement::Define {
            name: "v".to_string(),
            expr: vector.clone(),
        },
        Statement::Evaluate(matrix.clone()),
        Statement::Define {
            name: "r".to_string(),
            expr: range.clone(),
        },
        Statement::Evaluate(stepped),
        Statement::Evaluate(index),
        Statement::Evaluate(range_index),
        Statement::Evaluate(Expr::Vector(vec![])),
        Statement::Evaluate(Expr::Matrix {
            rows: 1,
            cols: 1,
            data: vec![vector],
        }),
        Statement::Evaluate(matrix),
    ];
    for statement in statements {
        worksheet.add(Position::default(), RegionKind::Math(statement));
    }

    let canonical = to_mcrab_string(&worksheet).unwrap();
    assert!(canonical.contains("\"kind\": \"vector\""));
    assert!(canonical.contains("\"kind\": \"matrix\""));
    assert!(canonical.contains("\"kind\": \"range\""));
    assert!(canonical.contains("\"kind\": \"index\""));
    let loaded = from_mcrab_str(&canonical).unwrap();
    assert_eq!(loaded, worksheet);
    assert_eq!(to_mcrab_string(&loaded).unwrap(), canonical);
    assert_eq!(
        loaded.regions()[3].kind,
        RegionKind::Math(Statement::Evaluate(Expr::Range {
            start: Box::new(Expr::Number(0.0)),
            next: Some(Box::new(Expr::Number(2.0))),
            end: Box::new(Expr::Number(10.0)),
        }))
    );
}

#[test]
fn rejects_malformed_wp10_expression_nodes() {
    let mut doc = minimal_doc();
    doc["regions"] = json!([{
        "id": 0,
        "page": 0,
        "position": {"x": 1.0, "y": 2.0},
        "kind": "math",
        "statement": {
            "kind": "evaluate",
            "expr": {"kind": "matrix", "rows": 0, "cols": 2, "data": []}
        }
    }]);
    expect_validation_path(
        parse_value(&doc).unwrap_err(),
        "regions[0].statement.expr.rows",
    );

    let mut doc = minimal_doc();
    doc["regions"] = json!([{
        "id": 0,
        "page": 0,
        "position": {"x": 1.0, "y": 2.0},
        "kind": "math",
        "statement": {
            "kind": "evaluate",
            "expr": {
                "kind": "matrix",
                "rows": 2,
                "cols": 2,
                "data": [{"kind": "number", "value": 1.0}]
            }
        }
    }]);
    expect_validation_path(
        parse_value(&doc).unwrap_err(),
        "regions[0].statement.expr.data",
    );

    let mut doc = minimal_doc();
    doc["regions"] = json!([{
        "id": 0,
        "page": 0,
        "position": {"x": 1.0, "y": 2.0},
        "kind": "math",
        "statement": {
            "kind": "evaluate",
            "expr": {"kind": "vector", "items": "not an array"}
        }
    }]);
    expect_validation_path(
        parse_value(&doc).unwrap_err(),
        "regions[0].statement.expr.items",
    );

    let mut doc = minimal_doc();
    doc["regions"] = json!([{
        "id": 0,
        "page": 0,
        "position": {"x": 1.0, "y": 2.0},
        "kind": "math",
        "statement": {
            "kind": "evaluate",
            "expr": {
                "kind": "index",
                "target": {"kind": "ident", "name": "v"},
                "indices": []
            }
        }
    }]);
    expect_validation_path(
        parse_value(&doc).unwrap_err(),
        "regions[0].statement.expr.indices",
    );

    let mut doc = minimal_doc();
    doc["regions"] = json!([{
        "id": 0,
        "page": 0,
        "position": {"x": 1.0, "y": 2.0},
        "kind": "math",
        "statement": {
            "kind": "evaluate",
            "expr": {"kind": "range", "start": {"kind": "number", "value": 0.0}}
        }
    }]);
    expect_validation_path(
        parse_value(&doc).unwrap_err(),
        "regions[0].statement.expr.end",
    );

    // The writer fails closed on malformed manually constructed ASTs.
    let mut worksheet = Worksheet::new("bad matrix");
    worksheet.add(
        Position::default(),
        RegionKind::Math(Statement::Evaluate(Expr::Matrix {
            rows: 2,
            cols: 2,
            data: vec![Expr::Number(1.0)],
        })),
    );
    let error = to_mcrab_string(&worksheet).unwrap_err();
    match error {
        McrabError::Validation { path, .. } => {
            assert_eq!(path, "regions[0].statement.expr.data");
        }
        other => panic!("expected Validation, got {other:?}"),
    }
}

#[test]
fn round_trips_define_function_statements_and_nested_calls() {
    let mut worksheet = Worksheet::new("WP-11 functions");
    worksheet.add(
        Position::default(),
        RegionKind::Math(Statement::DefineFunction {
            name: "f".to_string(),
            params: vec!["x".to_string(), "y".to_string()],
            body: Expr::Binary {
                op: BinOp::Add,
                lhs: Box::new(Expr::Call {
                    name: "sin".to_string(),
                    args: vec![Expr::Ident("x".to_string())],
                }),
                rhs: Box::new(Expr::Call {
                    name: "g".to_string(),
                    args: vec![Expr::Ident("y".to_string())],
                }),
            },
        }),
    );
    worksheet.add(
        Position::default(),
        RegionKind::Math(Statement::DefineFunction {
            name: "answer".to_string(),
            params: vec![],
            body: Expr::Number(42.0),
        }),
    );
    worksheet.add(
        Position::default(),
        RegionKind::Math(Statement::Evaluate(Expr::Call {
            name: "f".to_string(),
            args: vec![Expr::Number(1.0), Expr::Number(2.0)],
        })),
    );

    let canonical = to_mcrab_string(&worksheet).unwrap();
    assert!(canonical.contains("\"kind\": \"define_function\""));
    assert!(canonical.contains("\"params\""));
    let loaded = from_mcrab_str(&canonical).unwrap();
    assert_eq!(loaded, worksheet);
    assert_eq!(to_mcrab_string(&loaded).unwrap(), canonical);
    assert_eq!(
        loaded.regions()[0].kind,
        RegionKind::Math(Statement::DefineFunction {
            name: "f".to_string(),
            params: vec!["x".to_string(), "y".to_string()],
            body: Expr::Binary {
                op: BinOp::Add,
                lhs: Box::new(Expr::Call {
                    name: "sin".to_string(),
                    args: vec![Expr::Ident("x".to_string())],
                }),
                rhs: Box::new(Expr::Call {
                    name: "g".to_string(),
                    args: vec![Expr::Ident("y".to_string())],
                }),
            },
        })
    );
}

#[test]
fn rejects_malformed_define_function_statements() {
    let mut doc = minimal_doc();
    doc["regions"] = json!([{
        "id": 0,
        "page": 0,
        "position": {"x": 1.0, "y": 2.0},
        "kind": "math",
        "statement": {
            "kind": "define_function",
            "name": "f",
            "params": ["x", "x"],
            "body": {"kind": "ident", "name": "x"}
        }
    }]);
    expect_validation_path(
        parse_value(&doc).unwrap_err(),
        "regions[0].statement.params[1]",
    );

    let mut doc = minimal_doc();
    doc["regions"] = json!([{
        "id": 0,
        "page": 0,
        "position": {"x": 1.0, "y": 2.0},
        "kind": "math",
        "statement": {
            "kind": "define_function",
            "name": "bad name",
            "params": [],
            "body": {"kind": "number", "value": 1.0}
        }
    }]);
    expect_validation_path(parse_value(&doc).unwrap_err(), "regions[0].statement.name");

    let mut doc = minimal_doc();
    doc["regions"] = json!([{
        "id": 0,
        "page": 0,
        "position": {"x": 1.0, "y": 2.0},
        "kind": "math",
        "statement": {
            "kind": "define_function",
            "name": "f",
            "params": ["x", "1bad"],
            "body": {"kind": "number", "value": 1.0}
        }
    }]);
    expect_validation_path(
        parse_value(&doc).unwrap_err(),
        "regions[0].statement.params[1]",
    );

    let mut doc = minimal_doc();
    doc["regions"] = json!([{
        "id": 0,
        "page": 0,
        "position": {"x": 1.0, "y": 2.0},
        "kind": "math",
        "statement": {
            "kind": "define_function",
            "name": "f",
            "params": [],
            "body": {"kind": "number", "value": 1.0},
            "extra": true
        }
    }]);
    expect_validation_path(parse_value(&doc).unwrap_err(), "regions[0].statement.extra");

    // The writer fails closed on malformed manually constructed definitions.
    let mut worksheet = Worksheet::new("bad function");
    worksheet.add(
        Position::default(),
        RegionKind::Math(Statement::DefineFunction {
            name: "f".to_string(),
            params: vec!["x".to_string(), "x".to_string()],
            body: Expr::Number(1.0),
        }),
    );
    let error = to_mcrab_string(&worksheet).unwrap_err();
    match error {
        McrabError::Validation { path, .. } => {
            assert_eq!(path, "regions[0].statement.params[1]");
        }
        other => panic!("expected Validation, got {other:?}"),
    }
}

fn assert_canonical_round_trip(worksheet: &Worksheet) -> String {
    let canonical = to_mcrab_string(worksheet).unwrap();
    let loaded = from_mcrab_str(&canonical).unwrap();
    assert_eq!(&loaded, worksheet);
    assert_eq!(to_mcrab_string(&loaded).unwrap(), canonical);
    canonical
}

#[test]
fn mutated_worksheet_round_trips_canonically() {
    let mut worksheet = Worksheet::new("Authoring — mutated \"worksheet\"");
    worksheet
        .metadata
        .insert("edited".to_string(), json!({"revision": 2}));
    assert_eq!(
        worksheet.add_page(Page {
            width: 595.28,
            height: 841.89,
        }),
        Some(1)
    );

    let text_id = worksheet.add(
        Position { x: 0.0, y: 0.0 },
        RegionKind::Text("café \"note\"\nline two".to_string()),
    );
    let eval_id = worksheet.add(
        Position { x: 0.0, y: 100.0 },
        RegionKind::Math(Statement::Evaluate(Expr::Vector(vec![
            Expr::Number(1.0),
            Expr::Ident("m".to_string()),
            Expr::Number(25.0),
        ]))),
    );
    let fn_id = worksheet.add(
        Position { x: 50.0, y: 50.0 },
        RegionKind::Math(Statement::DefineFunction {
            name: "f".to_string(),
            params: vec!["x".to_string()],
            body: Expr::Binary {
                op: BinOp::Pow,
                lhs: Box::new(Expr::Ident("x".to_string())),
                rhs: Box::new(Expr::Number(2.0)),
            },
        }),
    );
    assert_eq!((text_id, eval_id, fn_id), (0, 1, 2));
    assert!(worksheet.set_region_size(
        text_id,
        Some(Size {
            width: 100.0,
            height: 20.0,
        })
    ));
    assert!(worksheet.set_region_size(
        eval_id,
        Some(Size {
            width: 240.0,
            height: 30.0,
        })
    ));
    assert!(worksheet.set_region_page(eval_id, 1));
    assert_canonical_round_trip(&worksheet);

    // Move and replace AST content; reading order follows page then geometry.
    assert!(worksheet.move_region(text_id, 10.5, -20.0));
    assert!(worksheet.set_region_position(eval_id, Position { x: 0.0, y: -5.0 }));
    let old_kind = worksheet
        .replace_region_kind(
            fn_id,
            RegionKind::Math(Statement::Evaluate(Expr::Matrix {
                rows: 2,
                cols: 2,
                data: vec![
                    Expr::Number(1.0),
                    Expr::Number(2.0),
                    Expr::Number(3.0),
                    Expr::Number(4.0),
                ],
            })),
        )
        .unwrap();
    assert!(matches!(
        old_kind,
        RegionKind::Math(Statement::DefineFunction { .. })
    ));
    assert_eq!(
        worksheet
            .in_reading_order()
            .iter()
            .map(|region| region.id)
            .collect::<Vec<_>>(),
        vec![text_id, fn_id, eval_id]
    );
    assert_canonical_round_trip(&worksheet);

    // Duplicate copies kind, position, size, and page with a fresh id.
    let dup_id = worksheet.duplicate_region(eval_id).unwrap();
    assert_eq!(dup_id, 3);
    let source = worksheet.region(eval_id).unwrap().clone();
    let dup = worksheet.region(dup_id).unwrap();
    assert_eq!(dup.pos, source.pos);
    assert_eq!(dup.kind, source.kind);
    assert_eq!(
        worksheet.region_size(dup_id),
        worksheet.region_size(eval_id)
    );
    assert_eq!(worksheet.region_page(dup_id), Some(1));
    assert_eq!(worksheet.region_page(eval_id), Some(1));
    let canonical = assert_canonical_round_trip(&worksheet);
    assert!(!canonical.contains("reading_order"));

    // Removing a region cleans its size/page entries and omits it from output.
    let extra_id = worksheet.add(
        Position { x: 1.0, y: 1.0 },
        RegionKind::Text("temporary".to_string()),
    );
    assert_eq!(extra_id, 4);
    assert!(worksheet.set_region_size(
        extra_id,
        Some(Size {
            width: 5.0,
            height: 6.0,
        })
    ));
    assert!(worksheet.set_region_page(extra_id, 1));
    let removed = worksheet.remove_region(extra_id).unwrap();
    assert_eq!(removed.id, extra_id);
    assert_eq!(worksheet.region_size(extra_id), None);
    assert_eq!(worksheet.region_page(extra_id), None);
    assert_eq!(worksheet.region(extra_id), None);
    let canonical = assert_canonical_round_trip(&worksheet);
    assert!(!canonical.contains("temporary"));
    assert!(!canonical.contains("\"id\": 4"));
    // Ids are monotonic even after removal.
    assert_eq!(
        worksheet.add(
            Position { x: 2.0, y: 2.0 },
            RegionKind::Text("fresh".to_string())
        ),
        5
    );
    assert_canonical_round_trip(&worksheet);

    // Page management: add a page, relocate, and reject removing the last page.
    assert_eq!(
        worksheet.add_page(Page {
            width: 800.0,
            height: 600.0,
        }),
        Some(2)
    );
    assert!(worksheet.set_region_page(dup_id, 2));
    assert_canonical_round_trip(&worksheet);
    assert!(worksheet.remove_page(1));
    assert_eq!(worksheet.pages.len(), 2);
    assert_eq!(worksheet.region_page(eval_id), Some(0));
    assert_eq!(worksheet.region_page(dup_id), Some(1));
    assert_eq!(worksheet.region_page(fn_id), Some(0));
    assert_eq!(worksheet.regions().len(), 5);
    let canonical = assert_canonical_round_trip(&worksheet);

    // Canonical output sorts regions by ascending unique id.
    let mut cursor = 0;
    for id in [0_u64, 1, 2, 3, 5] {
        let needle = format!("\"id\": {id}");
        let found = canonical[cursor..].find(&needle).unwrap_or_else(|| {
            panic!("region id {id} missing or out of order in canonical output")
        });
        cursor += found + needle.len();
    }
    let unique_ids: std::collections::BTreeSet<u64> =
        worksheet.regions().iter().map(|region| region.id).collect();
    assert_eq!(unique_ids.len(), worksheet.regions().len());

    // Keeping the last page is enforced, and the remaining page still saves.
    assert_eq!(worksheet.pages.len(), 2);
    assert!(worksheet.remove_page(1));
    assert_eq!(worksheet.pages.len(), 1);
    assert_eq!(worksheet.region_page(dup_id), Some(0));
    assert!(!worksheet.remove_page(0));
    assert_eq!(worksheet.pages.len(), 1);
    assert_eq!(worksheet.regions().len(), 5);
    assert_canonical_round_trip(&worksheet);
}

#[test]
fn round_trips_unicode_and_greek_identifiers() {
    let mut worksheet = Worksheet::new("Greek identifiers");
    worksheet.add(
        Position { x: 24.0, y: 24.0 },
        RegionKind::Math(Statement::Define {
            name: "α".to_string(),
            expr: Expr::Ident("π".to_string()),
        }),
    );
    worksheet.add(
        Position { x: 24.0, y: 60.0 },
        RegionKind::Math(Statement::Define {
            name: "R".to_string(),
            expr: Expr::Binary {
                op: BinOp::Mul,
                lhs: Box::new(Expr::Number(100.0)),
                rhs: Box::new(Expr::Ident("Ω".to_string())),
            },
        }),
    );
    worksheet.add(
        Position { x: 24.0, y: 96.0 },
        RegionKind::Math(Statement::Evaluate(Expr::Ident("α".to_string()))),
    );

    let serialized = to_mcrab_string(&worksheet).expect("Greek identifiers must serialize cleanly");
    let decoded = from_mcrab_str(&serialized).expect("Greek identifiers must deserialize cleanly");
    assert_eq!(decoded, worksheet);
}

#[test]
fn unicode_identifiers_round_trip_like_parser_and_core() {
    let mut worksheet = Worksheet::new("unicode");
    worksheet.add(
        Position { x: 1.0, y: 2.0 },
        RegionKind::Math(Statement::Define {
            name: "π₂".into(),
            expr: Expr::Ident("α_1".into()),
        }),
    );
    worksheet.add(
        Position { x: 3.0, y: 4.0 },
        RegionKind::Math(Statement::DefineFunction {
            name: "φ".into(),
            params: vec!["β".into()],
            body: Expr::Call {
                name: "sin".into(),
                args: vec![Expr::Ident("β".into())],
            },
        }),
    );
    worksheet.add(
        Position { x: 5.0, y: 6.0 },
        RegionKind::Math(Statement::Define {
            name: "t℃".into(),
            expr: Expr::Ident("t℉".into()),
        }),
    );
    let text = to_mcrab_string(&worksheet).unwrap();
    let loaded = from_mcrab_str(&text).unwrap();
    assert_eq!(loaded, worksheet);
    let reparsed = from_mcrab_str(&to_mcrab_string(&loaded).unwrap()).unwrap();
    assert_eq!(reparsed, worksheet);
}

#[test]
fn round_trips_calculus_global_definitions_symbolics_and_extended_operators() {
    use mathcrab_core::{IntegralAlgorithm, IterationBounds, LimitDirection, SymbolicKeyword};

    let square = Expr::Binary {
        op: BinOp::Pow,
        lhs: Box::new(Expr::Ident("x".into())),
        rhs: Box::new(Expr::Number(2.0)),
    };
    let statements = vec![
        Statement::GlobalDefine {
            name: "g".into(),
            expr: Expr::Binary {
                op: BinOp::Mul,
                lhs: Box::new(Expr::Number(9.81)),
                rhs: Box::new(Expr::Ident("m".into())),
            },
        },
        Statement::Define {
            name: "area".into(),
            expr: Expr::Integral {
                var: "x".into(),
                lower: Box::new(Expr::Number(0.0)),
                upper: Box::new(Expr::Number(1.0)),
                body: Box::new(square.clone()),
                algorithm: IntegralAlgorithm::Adaptive,
            },
        },
        Statement::Evaluate(Expr::Derivative {
            var: "x".into(),
            order: None,
            body: Box::new(square.clone()),
        }),
        Statement::Evaluate(Expr::PartialDerivative {
            var: "x".into(),
            order: Some(Box::new(Expr::Number(2.0))),
            body: Box::new(Expr::Ident("f".into())),
        }),
        Statement::Evaluate(Expr::Integral {
            var: "t".into(),
            lower: Box::new(Expr::Number(0.0)),
            upper: Box::new(Expr::Ident("∞".into())),
            body: Box::new(Expr::Ident("t".into())),
            algorithm: IntegralAlgorithm::Infinite,
        }),
        Statement::Evaluate(Expr::Integral {
            var: "t".into(),
            lower: Box::new(Expr::Number(0.0)),
            upper: Box::new(Expr::Number(1.0)),
            body: Box::new(Expr::Ident("t".into())),
            algorithm: IntegralAlgorithm::Romberg,
        }),
        Statement::Evaluate(Expr::Integral {
            var: "t".into(),
            lower: Box::new(Expr::Number(0.0)),
            upper: Box::new(Expr::Number(1.0)),
            body: Box::new(Expr::Ident("t".into())),
            algorithm: IntegralAlgorithm::Auto,
        }),
        Statement::Evaluate(Expr::Summation {
            var: "i".into(),
            bounds: IterationBounds::Bounds {
                lower: Box::new(Expr::Number(1.0)),
                upper: Box::new(Expr::Number(5.0)),
            },
            body: Box::new(Expr::Ident("i".into())),
        }),
        Statement::Evaluate(Expr::Summation {
            var: "v".into(),
            bounds: IterationBounds::Range(Box::new(Expr::Ident("r".into()))),
            body: Box::new(Expr::Ident("v".into())),
        }),
        Statement::Evaluate(Expr::Product {
            var: "k".into(),
            bounds: IterationBounds::Bounds {
                lower: Box::new(Expr::Number(1.0)),
                upper: Box::new(Expr::Number(4.0)),
            },
            body: Box::new(Expr::Ident("k".into())),
        }),
        Statement::Evaluate(Expr::Product {
            var: "w".into(),
            bounds: IterationBounds::Range(Box::new(Expr::Ident("r".into()))),
            body: Box::new(Expr::Ident("w".into())),
        }),
        Statement::Evaluate(Expr::Gradient {
            vars: vec!["x".into(), "y".into()],
            body: Box::new(Expr::Ident("f".into())),
        }),
        Statement::Evaluate(Expr::Limit {
            var: "x".into(),
            target: Box::new(Expr::Number(0.0)),
            direction: LimitDirection::TwoSided,
            body: Box::new(square.clone()),
        }),
        Statement::Evaluate(Expr::Limit {
            var: "x".into(),
            target: Box::new(Expr::Number(0.0)),
            direction: LimitDirection::Left,
            body: Box::new(square.clone()),
        }),
        Statement::Evaluate(Expr::Limit {
            var: "x".into(),
            target: Box::new(Expr::Number(0.0)),
            direction: LimitDirection::Right,
            body: Box::new(square.clone()),
        }),
        Statement::SymbolicEval {
            expr: square.clone(),
            keywords: vec![
                SymbolicKeyword {
                    name: "expand".into(),
                    arguments: vec![],
                },
                SymbolicKeyword {
                    name: "substitute".into(),
                    arguments: vec![Expr::Compare {
                        op: CompareOp::Eq,
                        lhs: Box::new(Expr::Ident("x".into())),
                        rhs: Box::new(Expr::Number(2.0)),
                    }],
                },
            ],
            hide_lhs: true,
            hide_keywords: true,
        },
        Statement::SymbolicEval {
            expr: Expr::Ident("a".into()),
            keywords: vec![SymbolicKeyword {
                name: "simplify".into(),
                arguments: vec![],
            }],
            hide_lhs: false,
            hide_keywords: false,
        },
        Statement::Evaluate(Expr::factorial(Expr::Ident("n".into()))),
        Statement::Evaluate(Expr::percent(Expr::Number(0.25))),
        Statement::Evaluate(Expr::conjugate(Expr::Ident("z".into()))),
        Statement::Evaluate(Expr::matrix_transpose(Expr::Ident("M".into()))),
        Statement::Evaluate(Expr::determinant(Expr::Ident("M".into()))),
        Statement::Evaluate(Expr::vector_sum(Expr::Ident("v".into()))),
        Statement::Evaluate(Expr::vectorize(Expr::Ident("v".into()))),
        Statement::Evaluate(Expr::polar(Expr::Number(2.0), Expr::Number(3.0))),
        Statement::Evaluate(Expr::cross(
            Expr::Ident("u".into()),
            Expr::Ident("v".into()),
        )),
        Statement::Evaluate(Expr::matrix_inverse(Expr::Ident("M".into()))),
        Statement::Evaluate(Expr::matrix_row(Expr::Ident("M".into()), Expr::Number(0.0))),
        Statement::Evaluate(Expr::matrix_column(
            Expr::Ident("M".into()),
            Expr::Number(1.0),
        )),
        Statement::Evaluate(Expr::xor(Expr::Bool(true), Expr::Bool(false))),
        Statement::Evaluate(Expr::element_of(Expr::Number(1.0), Expr::Ident("S".into()))),
    ];
    let mut worksheet = Worksheet::new("calculus, symbolics and programs");
    for statement in statements {
        worksheet.add(Position::default(), RegionKind::Math(statement));
    }
    let canonical = assert_canonical_round_trip(&worksheet);
    for kind in [
        "global_define",
        "symbolic_eval",
        "derivative",
        "partial_derivative",
        "integral",
        "summation",
        "product",
        "gradient",
        "limit",
        "call",
    ] {
        assert!(
            canonical.contains(&format!("\"kind\": \"{kind}\"")),
            "canonical output should contain {kind}: {canonical}"
        );
    }
    for token in [
        "\"algorithm\": \"adaptive\"",
        "\"direction\": \"two_sided\"",
    ] {
        assert!(
            canonical.contains(token),
            "canonical output missing {token}"
        );
    }
    // Default symbolic flags are omitted from canonical output.
    let simple_symbolic = to_mcrab_string(&{
        let mut only = Worksheet::new("flags");
        only.add(
            Position::default(),
            RegionKind::Math(Statement::SymbolicEval {
                expr: Expr::Ident("x".into()),
                keywords: vec![SymbolicKeyword {
                    name: "expand".into(),
                    arguments: vec![],
                }],
                hide_lhs: false,
                hide_keywords: false,
            }),
        );
        only
    })
    .unwrap();
    assert!(!simple_symbolic.contains("hide_lhs"));
    assert!(!simple_symbolic.contains("hide_keywords"));
}

#[test]
fn round_trips_program_blocks_and_all_program_steps() {
    use mathcrab_core::{ConditionalBranch, ConditionalBranchKind, ProgramStep};

    let condition = Expr::Compare {
        op: CompareOp::Gt,
        lhs: Box::new(Expr::Ident("n".into())),
        rhs: Box::new(Expr::Number(0.0)),
    };
    let program = Expr::Program(vec![
        ProgramStep::LocalAssign {
            target: Expr::Ident("s".into()),
            expr: Expr::Number(0.0),
        },
        ProgramStep::LocalAssign {
            target: Expr::Index {
                target: Box::new(Expr::Ident("v".into())),
                indices: vec![Expr::Number(0.0)],
            },
            expr: Expr::Ident("s".into()),
        },
        ProgramStep::If {
            condition: condition.clone(),
            then_body: vec![ProgramStep::LocalAssign {
                target: Expr::Ident("s".into()),
                expr: Expr::Binary {
                    op: BinOp::Add,
                    lhs: Box::new(Expr::Ident("s".into())),
                    rhs: Box::new(Expr::Number(1.0)),
                },
            }],
            branches: vec![
                ConditionalBranch {
                    kind: ConditionalBranchKind::ElseIf,
                    condition: Expr::Compare {
                        op: CompareOp::Eq,
                        lhs: Box::new(Expr::Ident("n".into())),
                        rhs: Box::new(Expr::Number(0.0)),
                    },
                    body: vec![ProgramStep::Break],
                },
                ConditionalBranch {
                    kind: ConditionalBranchKind::AlsoIf,
                    condition: Expr::Bool(true),
                    body: vec![ProgramStep::Continue],
                },
            ],
            else_body: Some(vec![ProgramStep::Return(Expr::Ident("s".into()))]),
        },
        ProgramStep::For {
            var: "i".into(),
            iterable: Expr::Range {
                start: Box::new(Expr::Number(0.0)),
                next: None,
                end: Box::new(Expr::Number(5.0)),
            },
            body: vec![
                ProgramStep::Expr(Expr::Ident("i".into())),
                ProgramStep::Continue,
            ],
        },
        ProgramStep::While {
            condition: condition.clone(),
            body: vec![
                ProgramStep::LocalAssign {
                    target: Expr::Ident("n".into()),
                    expr: Expr::Binary {
                        op: BinOp::Sub,
                        lhs: Box::new(Expr::Ident("n".into())),
                        rhs: Box::new(Expr::Number(1.0)),
                    },
                },
                ProgramStep::Break,
            ],
        },
        ProgramStep::Try {
            body: vec![ProgramStep::Return(Expr::Ident("s".into()))],
            on_error: vec![ProgramStep::Expr(Expr::String("failed".into()))],
        },
        ProgramStep::Break,
        ProgramStep::Continue,
        ProgramStep::Return(Expr::Ident("s".into())),
        ProgramStep::Expr(Expr::Call {
            name: "sin".into(),
            args: vec![Expr::Number(1.0)],
        }),
    ]);
    let mut worksheet = Worksheet::new("programs");
    worksheet.add(
        Position::default(),
        RegionKind::Math(Statement::DefineFunction {
            name: "f".into(),
            params: vec!["n".into()],
            body: program,
        }),
    );
    worksheet.add(
        Position { x: 1.0, y: 2.0 },
        RegionKind::Math(Statement::Evaluate(Expr::Program(vec![]))),
    );
    let canonical = assert_canonical_round_trip(&worksheet);
    for kind in [
        "program",
        "local_assign",
        "if",
        "else_if",
        "also_if",
        "for",
        "while",
        "try",
        "break",
        "continue",
        "return",
        "expr",
    ] {
        assert!(
            canonical.contains(&format!("\"kind\": \"{kind}\"")),
            "canonical output should contain {kind}: {canonical}"
        );
    }
    assert!(canonical.contains("\"else_body\""));
    assert!(canonical.contains("\"steps\": []"));
}

fn math_doc_with_statement(statement: Value) -> Value {
    let mut doc = minimal_doc();
    doc["regions"] = json!([{
        "id": 0,
        "page": 0,
        "position": {"x": 0.0, "y": 0.0},
        "kind": "math",
        "statement": statement
    }]);
    doc
}

fn math_doc_with_expr(expr: Value) -> Value {
    math_doc_with_statement(json!({"kind": "evaluate", "expr": expr}))
}

#[test]
fn rejects_malformed_calculus_symbolic_and_program_ast_nodes() {
    // Global definition field validation.
    let mut doc = math_doc_with_statement(json!({
        "kind": "global_define",
        "name": "bad-name",
        "expr": {"kind": "number", "value": 1.0}
    }));
    expect_validation_path(parse_value(&doc).unwrap_err(), "regions[0].statement.name");
    doc = math_doc_with_statement(json!({
        "kind": "global_define",
        "name": "g",
        "expr": {"kind": "number", "value": 1.0},
        "extra": true
    }));
    expect_validation_path(parse_value(&doc).unwrap_err(), "regions[0].statement.extra");

    // Symbolic evaluation and keyword stack validation.
    let doc = math_doc_with_statement(json!({
        "kind": "symbolic_eval",
        "expr": {"kind": "ident", "name": "x"}
    }));
    expect_validation_path(
        parse_value(&doc).unwrap_err(),
        "regions[0].statement.keywords",
    );
    let doc = math_doc_with_statement(json!({
        "kind": "symbolic_eval",
        "expr": {"kind": "ident", "name": "x"},
        "keywords": "expand"
    }));
    expect_validation_path(
        parse_value(&doc).unwrap_err(),
        "regions[0].statement.keywords",
    );
    let doc = math_doc_with_statement(json!({
        "kind": "symbolic_eval",
        "expr": {"kind": "ident", "name": "x"},
        "keywords": [{"name": "bad name", "arguments": []}]
    }));
    expect_validation_path(
        parse_value(&doc).unwrap_err(),
        "regions[0].statement.keywords[0].name",
    );
    let doc = math_doc_with_statement(json!({
        "kind": "symbolic_eval",
        "expr": {"kind": "ident", "name": "x"},
        "keywords": [{"name": "expand"}]
    }));
    expect_validation_path(
        parse_value(&doc).unwrap_err(),
        "regions[0].statement.keywords[0].arguments",
    );
    let doc = math_doc_with_statement(json!({
        "kind": "symbolic_eval",
        "expr": {"kind": "ident", "name": "x"},
        "keywords": [],
        "hide_lhs": "yes"
    }));
    expect_validation_path(
        parse_value(&doc).unwrap_err(),
        "regions[0].statement.hide_lhs",
    );

    // Derivative and partial derivative validation.
    let doc = math_doc_with_expr(json!({
        "kind": "derivative",
        "var": "",
        "body": {"kind": "ident", "name": "x"}
    }));
    expect_validation_path(
        parse_value(&doc).unwrap_err(),
        "regions[0].statement.expr.var",
    );
    let doc = math_doc_with_expr(json!({
        "kind": "derivative",
        "var": "x",
        "order": {"kind": "number", "value": 1.0}
    }));
    expect_validation_path(
        parse_value(&doc).unwrap_err(),
        "regions[0].statement.expr.body",
    );
    let doc = math_doc_with_expr(json!({
        "kind": "partial_derivative",
        "var": "x",
        "order": 2,
        "body": {"kind": "ident", "name": "x"}
    }));
    expect_validation_path(
        parse_value(&doc).unwrap_err(),
        "regions[0].statement.expr.order",
    );

    // Integral algorithm validation.
    let doc = math_doc_with_expr(json!({
        "kind": "integral",
        "var": "x",
        "lower": {"kind": "number", "value": 0.0},
        "upper": {"kind": "number", "value": 1.0},
        "body": {"kind": "ident", "name": "x"},
        "algorithm": "simpson"
    }));
    expect_validation_path(
        parse_value(&doc).unwrap_err(),
        "regions[0].statement.expr.algorithm",
    );
    let doc = math_doc_with_expr(json!({
        "kind": "integral",
        "var": "x",
        "lower": {"kind": "number", "value": 0.0},
        "upper": {"kind": "number", "value": 1.0},
        "body": {"kind": "ident", "name": "x"},
        "algorithm": 3
    }));
    expect_validation_path(
        parse_value(&doc).unwrap_err(),
        "regions[0].statement.expr.algorithm",
    );
    let doc = math_doc_with_expr(json!({
        "kind": "integral",
        "var": "x",
        "upper": {"kind": "number", "value": 1.0},
        "body": {"kind": "ident", "name": "x"}
    }));
    expect_validation_path(
        parse_value(&doc).unwrap_err(),
        "regions[0].statement.expr.lower",
    );

    // Summation / product iteration bounds validation.
    let doc = math_doc_with_expr(json!({
        "kind": "summation",
        "var": "i",
        "bounds": {"kind": "weird", "lower": 1.0},
        "body": {"kind": "ident", "name": "i"}
    }));
    expect_unsupported_feature(
        parse_value(&doc).unwrap_err(),
        "regions[0].statement.expr.bounds.kind",
    );
    let doc = math_doc_with_expr(json!({
        "kind": "summation",
        "var": "i",
        "bounds": {"kind": "bounds", "lower": {"kind": "number", "value": 1.0}},
        "body": {"kind": "ident", "name": "i"}
    }));
    expect_validation_path(
        parse_value(&doc).unwrap_err(),
        "regions[0].statement.expr.bounds.upper",
    );
    let doc = math_doc_with_expr(json!({
        "kind": "product",
        "var": "i",
        "bounds": {"kind": "range", "expr": {"kind": "ident", "name": "r"}}
    }));
    expect_validation_path(
        parse_value(&doc).unwrap_err(),
        "regions[0].statement.expr.body",
    );

    // Gradient validation.
    let doc = math_doc_with_expr(json!({
        "kind": "gradient",
        "vars": [],
        "body": {"kind": "ident", "name": "f"}
    }));
    expect_validation_path(
        parse_value(&doc).unwrap_err(),
        "regions[0].statement.expr.vars",
    );
    let doc = math_doc_with_expr(json!({
        "kind": "gradient",
        "vars": ["x", "bad-y"],
        "body": {"kind": "ident", "name": "f"}
    }));
    expect_validation_path(
        parse_value(&doc).unwrap_err(),
        "regions[0].statement.expr.vars[1]",
    );
    let doc = math_doc_with_expr(json!({
        "kind": "gradient",
        "vars": "x",
        "body": {"kind": "ident", "name": "f"}
    }));
    expect_validation_path(
        parse_value(&doc).unwrap_err(),
        "regions[0].statement.expr.vars",
    );

    // Limit direction and required fields.
    let doc = math_doc_with_expr(json!({
        "kind": "limit",
        "var": "x",
        "target": {"kind": "number", "value": 0.0},
        "direction": "both",
        "body": {"kind": "ident", "name": "x"}
    }));
    expect_validation_path(
        parse_value(&doc).unwrap_err(),
        "regions[0].statement.expr.direction",
    );
    let doc = math_doc_with_expr(json!({
        "kind": "limit",
        "var": "x",
        "target": {"kind": "number", "value": 0.0},
        "direction": false,
        "body": {"kind": "ident", "name": "x"}
    }));
    expect_validation_path(
        parse_value(&doc).unwrap_err(),
        "regions[0].statement.expr.direction",
    );
    let doc = math_doc_with_expr(json!({
        "kind": "limit",
        "var": "x",
        "body": {"kind": "ident", "name": "x"}
    }));
    expect_validation_path(
        parse_value(&doc).unwrap_err(),
        "regions[0].statement.expr.target",
    );

    // Program step shapes, tags and assignment-target validation.
    let doc = math_doc_with_expr(json!({
        "kind": "program",
        "steps": {}
    }));
    expect_validation_path(
        parse_value(&doc).unwrap_err(),
        "regions[0].statement.expr.steps",
    );
    let doc = math_doc_with_expr(json!({
        "kind": "program",
        "steps": [{"kind": "loop"}]
    }));
    expect_unsupported_feature(
        parse_value(&doc).unwrap_err(),
        "regions[0].statement.expr.steps[0].kind",
    );
    let doc = math_doc_with_expr(json!({
        "kind": "program",
        "steps": [{
            "kind": "local_assign",
            "target": {"kind": "number", "value": 1.0},
            "expr": {"kind": "number", "value": 2.0}
        }]
    }));
    expect_validation_path(
        parse_value(&doc).unwrap_err(),
        "regions[0].statement.expr.steps[0].target",
    );
    let doc = math_doc_with_expr(json!({
        "kind": "program",
        "steps": [{
            "kind": "if",
            "condition": {"kind": "bool", "value": true},
            "then_body": [],
            "branches": [{
                "kind": "otherwise",
                "condition": {"kind": "bool", "value": true},
                "body": []
            }]
        }]
    }));
    expect_validation_path(
        parse_value(&doc).unwrap_err(),
        "regions[0].statement.expr.steps[0].branches[0].kind",
    );
    let doc = math_doc_with_expr(json!({
        "kind": "program",
        "steps": [{
            "kind": "if",
            "then_body": [],
            "branches": []
        }]
    }));
    expect_validation_path(
        parse_value(&doc).unwrap_err(),
        "regions[0].statement.expr.steps[0].condition",
    );
    let doc = math_doc_with_expr(json!({
        "kind": "program",
        "steps": [{
            "kind": "for",
            "var": "1bad",
            "iterable": {"kind": "ident", "name": "r"},
            "body": []
        }]
    }));
    expect_validation_path(
        parse_value(&doc).unwrap_err(),
        "regions[0].statement.expr.steps[0].var",
    );
    let doc = math_doc_with_expr(json!({
        "kind": "program",
        "steps": [{
            "kind": "try",
            "body": []
        }]
    }));
    expect_validation_path(
        parse_value(&doc).unwrap_err(),
        "regions[0].statement.expr.steps[0].on_error",
    );
    let doc = math_doc_with_expr(json!({
        "kind": "program",
        "steps": [{"kind": "break", "extra": true}]
    }));
    expect_validation_path(
        parse_value(&doc).unwrap_err(),
        "regions[0].statement.expr.steps[0].extra",
    );
    let doc = math_doc_with_expr(json!({
        "kind": "program",
        "steps": [{"kind": "return"}]
    }));
    expect_validation_path(
        parse_value(&doc).unwrap_err(),
        "regions[0].statement.expr.steps[0].expr",
    );

    // Canonical writer fails closed on malformed manually constructed ASTs.
    let mut worksheet = Worksheet::new("bad program");
    worksheet.add(
        Position::default(),
        RegionKind::Math(Statement::Evaluate(Expr::Program(vec![
            mathcrab_core::ProgramStep::LocalAssign {
                target: Expr::Number(1.0),
                expr: Expr::Number(2.0),
            },
        ]))),
    );
    match to_mcrab_string(&worksheet).unwrap_err() {
        McrabError::Validation { path, .. } => {
            assert_eq!(path, "regions[0].statement.expr.steps[0].target");
        }
        other => panic!("expected Validation, got {other:?}"),
    }

    let mut worksheet = Worksheet::new("bad gradient");
    worksheet.add(
        Position::default(),
        RegionKind::Math(Statement::Evaluate(Expr::Gradient {
            vars: vec![],
            body: Box::new(Expr::Ident("f".into())),
        })),
    );
    match to_mcrab_string(&worksheet).unwrap_err() {
        McrabError::Validation { path, .. } => {
            assert_eq!(path, "regions[0].statement.expr.vars");
        }
        other => panic!("expected Validation, got {other:?}"),
    }

    let mut worksheet = Worksheet::new("bad keyword");
    worksheet.add(
        Position::default(),
        RegionKind::Math(Statement::SymbolicEval {
            expr: Expr::Ident("x".into()),
            keywords: vec![mathcrab_core::SymbolicKeyword {
                name: "bad keyword".into(),
                arguments: vec![],
            }],
            hide_lhs: false,
            hide_keywords: false,
        }),
    );
    match to_mcrab_string(&worksheet).unwrap_err() {
        McrabError::Validation { path, .. } => {
            assert_eq!(path, "regions[0].statement.keywords[0].name");
        }
        other => panic!("expected Validation, got {other:?}"),
    }
}
