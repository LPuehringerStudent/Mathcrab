//! TP-06 document model and native `.mcrab` conformance tests.
//!
//! This suite complements `tests/mcrab.rs` and the inline tests in `src/lib.rs`
//! and `src/mcrab.rs`. It focuses on model mutation/equality gaps, exact
//! canonical schema and number/string fidelity, strict error contracts, exact
//! limit boundaries, filesystem failure behavior, and deterministic hostile
//! input handling.

use std::fmt::Write as _;
use std::fs;
use std::io::{self, Cursor, Read};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use mathcrab_core::{BinOp, CompareOp, Expr, LogicalOp, Statement};
use mathcrab_document::mcrab::{
    FORMAT_NAME, FORMAT_VERSION, MAX_AST_DEPTH, MAX_FILE_BYTES, MAX_JSON_DEPTH, MAX_METADATA_BYTES,
    MAX_PAGE_DIMENSION_PT, MAX_REGIONS, MAX_SUPPORTED_VERSION, McrabError, from_mcrab_bytes,
    from_mcrab_str, read_mcrab_path, read_mcrab_reader, to_mcrab_bytes, to_mcrab_string,
    write_mcrab_path,
};
use mathcrab_document::{
    DEFAULT_PAGE_HEIGHT_PT, DEFAULT_PAGE_WIDTH_PT, Page, Position, RegionKind, Settings, Size,
    UnitSystem, Worksheet,
};
use serde_json::{Value, json};

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(tag: &str) -> Self {
        static COUNTER: AtomicUsize = AtomicUsize::new(0);
        let number = COUNTER.fetch_add(1, Ordering::SeqCst);
        let mut path = std::env::temp_dir();
        path.push(format!(
            "mathcrab-doc-{tag}-{}-{number}",
            std::process::id()
        ));
        if path.exists() {
            let _ = fs::remove_dir_all(&path);
        }
        fs::create_dir_all(&path).expect("create temp dir");
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }

    fn entries(&self) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(&self.path)
            .expect("read temp dir")
            .map(|entry| {
                entry
                    .expect("dir entry")
                    .file_name()
                    .to_string_lossy()
                    .into_owned()
            })
            .collect();
        names.sort();
        names
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

struct FailingReader;

impl Read for FailingReader {
    fn read(&mut self, _buf: &mut [u8]) -> io::Result<usize> {
        Err(io::Error::other("synthetic stream failure"))
    }
}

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

fn minimal_doc_json() -> String {
    serde_json::to_string(&minimal_doc()).expect("serialize minimal doc")
}

fn parse_doc(value: &Value) -> Result<Worksheet, McrabError> {
    from_mcrab_str(&serde_json::to_string(value).expect("serialize test doc"))
}

fn expect_validation(error: McrabError, expected_path: &str) -> McrabError {
    match error {
        McrabError::Validation { ref path, .. } => {
            assert_eq!(path, expected_path, "unexpected error: {error}");
        }
        other => panic!("expected Validation at {expected_path}, got {other:?}"),
    }
    error
}

fn expect_unsupported(error: McrabError, expected_path: &str, feature_part: &str) -> McrabError {
    match error {
        McrabError::UnsupportedFeature {
            ref path,
            ref feature,
        } => {
            assert_eq!(path, expected_path, "unexpected error: {error}");
            assert!(
                feature.contains(feature_part),
                "feature {feature:?} did not contain {feature_part:?}"
            );
        }
        other => panic!("expected UnsupportedFeature at {expected_path}, got {other:?}"),
    }
    error
}

fn text_region_value() -> Value {
    json!({
        "id": 0,
        "page": 0,
        "position": {"x": 0.0, "y": 0.0},
        "kind": "text",
        "text": ""
    })
}

fn math_region_value(expr: Value) -> Value {
    json!({
        "id": 0,
        "page": 0,
        "position": {"x": 0.0, "y": 0.0},
        "kind": "math",
        "statement": {"kind": "evaluate", "expr": expr}
    })
}

fn assert_round_trip_bytes(worksheet: &Worksheet) -> Vec<u8> {
    let text = to_mcrab_string(worksheet).expect("serialize canonical string");
    let bytes = to_mcrab_bytes(worksheet).expect("serialize canonical bytes");
    assert_eq!(bytes, text.as_bytes());
    let loaded = from_mcrab_bytes(&bytes).expect("load canonical bytes");
    assert_eq!(&loaded, worksheet, "semantic round-trip mismatch");
    assert_eq!(
        to_mcrab_bytes(&loaded).expect("reserialize loaded worksheet"),
        bytes,
        "byte idempotence mismatch"
    );
    assert!(!bytes.starts_with(&[0xEF, 0xBB, 0xBF]), "unexpected BOM");
    assert!(!bytes.contains(&b'\r'), "canonical output contains CR");
    assert_eq!(bytes.last(), Some(&b'\n'), "missing trailing newline");
    assert!(!bytes.ends_with(b"\n\n"), "multiple trailing newlines");
    bytes
}

fn comprehensive_worksheet() -> Worksheet {
    let mut worksheet = Worksheet::new("  Comprehensive café 😀  ");
    worksheet.pages.push(Page {
        width: 300.25,
        height: 400.75,
    });
    worksheet.settings = Settings {
        unit_system: UnitSystem::Cgs,
        show_units: false,
        precision: 15,
    };
    worksheet.metadata.insert(
        "source".to_string(),
        json!({"importer": "synthetic", "warnings": [null, true, 1, 2.5, "é"]}),
    );
    worksheet
        .metadata
        .insert("zeta".to_string(), json!([{"b": 2, "a": 1}]));

    let id0 = worksheet.add(
        Position { x: 12.5, y: -3.25 },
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
    assert!(worksheet.set_region_size(
        id0,
        Some(Size {
            width: 240.5,
            height: 28.0,
        })
    ));

    worksheet.add(
        Position { x: 0.0, y: 0.0 },
        RegionKind::Math(Statement::DefineFunction {
            name: "f".to_string(),
            params: vec!["x".to_string()],
            body: Expr::Call {
                name: "sin".to_string(),
                args: vec![Expr::Ident("x".to_string())],
            },
        }),
    );

    let id2 = worksheet.add(
        Position { x: 1.0, y: 2.0 },
        RegionKind::Math(Statement::Evaluate(Expr::Vector(vec![
            Expr::Number(0.1),
            Expr::Bool(true),
            Expr::Bool(false),
            Expr::String("line\n\"quoted\"\\".to_string()),
            Expr::AffineQuantity {
                value: 20.0,
                unit: "°C".to_string(),
            },
            Expr::Ident("m".to_string()),
            Expr::Neg(Box::new(Expr::Number(2.0))),
            Expr::Not(Box::new(Expr::Bool(false))),
            Expr::Binary {
                op: BinOp::Add,
                lhs: Box::new(Expr::Number(1.0)),
                rhs: Box::new(Expr::Number(2.0)),
            },
            Expr::Binary {
                op: BinOp::Sub,
                lhs: Box::new(Expr::Number(1.0)),
                rhs: Box::new(Expr::Number(2.0)),
            },
            Expr::Binary {
                op: BinOp::Mul,
                lhs: Box::new(Expr::Number(1.0)),
                rhs: Box::new(Expr::Number(2.0)),
            },
            Expr::Binary {
                op: BinOp::Div,
                lhs: Box::new(Expr::Number(1.0)),
                rhs: Box::new(Expr::Number(2.0)),
            },
            Expr::Binary {
                op: BinOp::Pow,
                lhs: Box::new(Expr::Number(1.0)),
                rhs: Box::new(Expr::Number(2.0)),
            },
            Expr::Compare {
                op: CompareOp::Eq,
                lhs: Box::new(Expr::Ident("a".to_string())),
                rhs: Box::new(Expr::Ident("b".to_string())),
            },
            Expr::Compare {
                op: CompareOp::Ne,
                lhs: Box::new(Expr::Ident("a".to_string())),
                rhs: Box::new(Expr::Ident("b".to_string())),
            },
            Expr::Compare {
                op: CompareOp::Lt,
                lhs: Box::new(Expr::Ident("a".to_string())),
                rhs: Box::new(Expr::Ident("b".to_string())),
            },
            Expr::Compare {
                op: CompareOp::Le,
                lhs: Box::new(Expr::Ident("a".to_string())),
                rhs: Box::new(Expr::Ident("b".to_string())),
            },
            Expr::Compare {
                op: CompareOp::Gt,
                lhs: Box::new(Expr::Ident("a".to_string())),
                rhs: Box::new(Expr::Ident("b".to_string())),
            },
            Expr::Compare {
                op: CompareOp::Ge,
                lhs: Box::new(Expr::Ident("a".to_string())),
                rhs: Box::new(Expr::Ident("b".to_string())),
            },
            Expr::Logical {
                op: LogicalOp::And,
                lhs: Box::new(Expr::Bool(true)),
                rhs: Box::new(Expr::Bool(false)),
            },
            Expr::Logical {
                op: LogicalOp::Or,
                lhs: Box::new(Expr::Bool(true)),
                rhs: Box::new(Expr::Bool(false)),
            },
            Expr::Call {
                name: "atan2".to_string(),
                args: vec![Expr::Number(1.0), Expr::Number(1.0)],
            },
            Expr::Call {
                name: "zero".to_string(),
                args: vec![],
            },
            Expr::Vector(vec![]),
            Expr::Matrix {
                rows: 2,
                cols: 1,
                data: vec![Expr::Number(1.0), Expr::Number(2.0)],
            },
            Expr::Range {
                start: Box::new(Expr::Number(0.0)),
                next: Some(Box::new(Expr::Number(2.0))),
                end: Box::new(Expr::Number(10.0)),
            },
            Expr::Range {
                start: Box::new(Expr::Number(0.0)),
                next: None,
                end: Box::new(Expr::Number(5.0)),
            },
            Expr::Index {
                target: Box::new(Expr::Ident("v".to_string())),
                indices: vec![Expr::Number(0.0), Expr::Number(1.0)],
            },
        ]))),
    );
    assert!(worksheet.set_region_page(id2, 1));

    let id3 = worksheet.add(
        Position { x: 4.0, y: 5.0 },
        RegionKind::Text("  text content\nsecond line  ".to_string()),
    );
    assert!(worksheet.set_region_size(
        id3,
        Some(Size {
            width: 120.0,
            height: 30.0,
        })
    ));

    worksheet.add(
        Position { x: 6.0, y: 7.0 },
        RegionKind::Math(Statement::DefineFunction {
            name: "answer".to_string(),
            params: vec![],
            body: Expr::Number(42.0),
        }),
    );
    worksheet
}

// ---------------------------------------------------------------------------
// Worksheet model
// ---------------------------------------------------------------------------

#[test]
fn worksheet_new_defaults_and_id_allocator() {
    let default = Worksheet::default();
    assert_eq!(default.title, "");
    assert_eq!(default.pages, vec![Page::default()]);
    assert_eq!(
        default.pages[0],
        Page {
            width: DEFAULT_PAGE_WIDTH_PT,
            height: DEFAULT_PAGE_HEIGHT_PT,
        }
    );
    assert_eq!(
        (DEFAULT_PAGE_WIDTH_PT, DEFAULT_PAGE_HEIGHT_PT),
        (612.0, 792.0)
    );
    assert_eq!(
        default.settings,
        Settings {
            unit_system: UnitSystem::Si,
            show_units: true,
            precision: 4,
        }
    );
    assert!(default.metadata.is_empty());
    assert!(default.regions().is_empty());

    let mut worksheet = Worksheet::new("  Keep title  ");
    assert_eq!(worksheet.title, "  Keep title  ");
    assert_eq!(worksheet.pages, default.pages);
    assert_eq!(worksheet.settings, default.settings);
    assert!(worksheet.metadata.is_empty());

    let first = worksheet.add(Position::default(), RegionKind::Text("first".into()));
    let second = worksheet.add(
        Position { x: 1.0, y: 2.0 },
        RegionKind::Math(Statement::Evaluate(Expr::Number(1.0))),
    );
    assert_eq!((first, second), (0, 1));
    assert_eq!(
        worksheet
            .regions()
            .iter()
            .map(|region| region.id)
            .collect::<Vec<_>>(),
        vec![0, 1]
    );
}

#[test]
fn equality_compares_all_content_and_ignores_allocator() {
    let make = || {
        let mut worksheet = Worksheet::new("eq");
        assert_eq!(
            worksheet.add_page(Page {
                width: 300.0,
                height: 400.0,
            }),
            Some(1)
        );
        let id = worksheet.add(Position { x: 1.0, y: 2.0 }, RegionKind::Text("text".into()));
        assert_eq!(id, 0);
        assert!(worksheet.set_region_size(
            id,
            Some(Size {
                width: 10.0,
                height: 20.0,
            })
        ));
        assert!(worksheet.set_region_page(id, 1));
        worksheet
            .metadata
            .insert("key".to_string(), json!({"a": 1}));
        worksheet
    };

    let base = make();
    assert_eq!(base, make());

    let mut other = make();
    other.title.push('x');
    assert_ne!(base, other);

    let mut other = make();
    other.pages[1].width = 301.0;
    assert_ne!(base, other);

    let mut other = make();
    other.settings.show_units = false;
    assert_ne!(base, other);

    let mut other = make();
    other.metadata.insert("extra".to_string(), json!(true));
    assert_ne!(base, other);

    let mut other = make();
    assert!(other.set_region_size(
        0,
        Some(Size {
            width: 11.0,
            height: 20.0,
        })
    ));
    assert_ne!(base, other);

    let mut other = make();
    assert!(other.set_region_page(0, 0));
    assert_ne!(base, other);

    let mut other = make();
    assert!(
        other
            .replace_region_kind(0, RegionKind::Text("changed".into()))
            .is_some()
    );
    assert_ne!(base, other);

    let mut other = make();
    assert!(other.set_region_position(0, Position { x: 9.0, y: 2.0 }));
    assert_ne!(base, other);

    let mut other = make();
    assert!(other.remove_region(0).is_some());
    assert_ne!(base, other);

    // Different next_id allocator values do not affect equality.
    let mut allocated = Worksheet::new("allocated");
    let id = allocated.add(Position::default(), RegionKind::Text("gone".into()));
    assert!(allocated.remove_region(id).is_some());
    assert_eq!(allocated, Worksheet::new("allocated"));
}

#[test]
fn reading_order_uses_geometry_and_is_stable_for_equal_positions() {
    let mut worksheet = Worksheet::new("order");
    let _a = worksheet.add(Position { x: 0.0, y: 10.0 }, RegionKind::Text("a".into()));
    let _b = worksheet.add(Position { x: 5.0, y: 0.0 }, RegionKind::Text("b".into()));
    let c = worksheet.add(Position { x: 0.0, y: 0.0 }, RegionKind::Text("c".into()));
    let d = worksheet.add(Position { x: 0.0, y: 0.0 }, RegionKind::Text("d".into()));
    let e = worksheet.add(Position { x: -2.0, y: 10.0 }, RegionKind::Text("e".into()));

    assert_eq!(
        worksheet
            .regions()
            .iter()
            .map(|region| region.id)
            .collect::<Vec<_>>(),
        vec![0, 1, 2, 3, 4],
        "insertion order must be preserved by regions()"
    );
    assert_eq!(
        worksheet
            .in_reading_order()
            .iter()
            .map(|region| region.id)
            .collect::<Vec<_>>(),
        vec![c, d, 1, e, 0],
        "reading order must sort by y then x and keep equal-position ties stable"
    );

    let canonical = assert_round_trip_bytes(&worksheet);
    assert!(!String::from_utf8_lossy(&canonical).contains("reading_order"));
    let loaded = from_mcrab_bytes(&canonical).unwrap();
    assert_eq!(
        loaded
            .in_reading_order()
            .iter()
            .map(|region| region.id)
            .collect::<Vec<_>>(),
        vec![c, d, 1, e, 0]
    );
}

#[test]
fn reading_order_orders_earlier_pages_before_later_pages() {
    // RFC 0002 section 9: "Page order (if multiple pages): page index first,
    // then geometry." document.md delegates reading order to the model/RFC.
    let mut worksheet = Worksheet::new("pages");
    assert_eq!(
        worksheet.add_page(Page {
            width: 612.0,
            height: 792.0,
        }),
        Some(1)
    );
    let page0 = worksheet.add(
        Position { x: 0.0, y: 500.0 },
        RegionKind::Text("page0".into()),
    );
    let page1 = worksheet.add(
        Position { x: 0.0, y: 0.0 },
        RegionKind::Text("page1".into()),
    );
    assert!(worksheet.set_region_page(page1, 1));

    assert_eq!(
        worksheet
            .in_reading_order()
            .iter()
            .map(|region| region.id)
            .collect::<Vec<_>>(),
        vec![page0, page1],
        "earlier page regions must precede later page regions before geometry is compared"
    );
}

#[test]
fn page_and_size_validation_boundaries() {
    let size = Size {
        width: 0.25,
        height: 1_000_000.0,
    };
    let mut worksheet = Worksheet::new("size");
    let id = worksheet.add(
        Position {
            x: -1.0e-30,
            y: f32::MAX,
        },
        RegionKind::Text(String::new()),
    );
    assert!(worksheet.set_region_size(id, Some(size)));
    assert_eq!(worksheet.region_size(id), Some(size));
    assert_round_trip_bytes(&worksheet);

    let tiny = Size {
        width: f32::from_bits(1),
        height: f32::MIN_POSITIVE,
    };
    let mut tiny_ws = Worksheet::new("tiny-size");
    let id = tiny_ws.add(Position::default(), RegionKind::Text(String::new()));
    assert!(tiny_ws.set_region_size(id, Some(tiny)));
    let tiny_bytes = assert_round_trip_bytes(&tiny_ws);
    let loaded_tiny = from_mcrab_bytes(&tiny_bytes).unwrap();
    let loaded_size = loaded_tiny.region_size(id).unwrap();
    assert_eq!(loaded_size.width.to_bits(), tiny.width.to_bits());
    assert_eq!(loaded_size.height.to_bits(), tiny.height.to_bits());

    for (bad_size, expected_path) in [
        (
            Size {
                width: -1.0,
                height: 10.0,
            },
            "regions[0].size.width",
        ),
        (
            Size {
                width: 10.0,
                height: 0.0,
            },
            "regions[0].size.height",
        ),
        (
            Size {
                width: f32::INFINITY,
                height: 10.0,
            },
            "regions[0].size.width",
        ),
        (
            Size {
                width: f32::NAN,
                height: 10.0,
            },
            "regions[0].size.width",
        ),
        (
            Size {
                width: 10.0,
                height: f32::NEG_INFINITY,
            },
            "regions[0].size.height",
        ),
    ] {
        let mut bad = Worksheet::new("bad-size");
        let id = bad.add(Position::default(), RegionKind::Text(String::new()));
        // set_region_size stores values for source compatibility; canonical
        // serialization is the validation boundary.
        assert!(bad.set_region_size(id, Some(bad_size)));
        let error = to_mcrab_string(&bad).unwrap_err();
        expect_validation(error, expected_path);
    }
}

#[test]
fn mutation_api_preserves_exact_strings_and_metadata() {
    let title = "  title \t\r\n café \u{00A0}  ";
    let text = " \t leading and trailing \r\n second line \u{0000} 😀 ";
    let math_string = "  spaced \"math\"\n ";
    let mut worksheet = Worksheet::new(title);
    let text_id = worksheet.add(Position::default(), RegionKind::Text(text.into()));
    let math_id = worksheet.add(
        Position::default(),
        RegionKind::Math(Statement::Evaluate(Expr::String(math_string.into()))),
    );
    let replace_id = worksheet.add(
        Position::default(),
        RegionKind::Math(Statement::Define {
            name: "L".to_string(),
            expr: Expr::Number(4.0),
        }),
    );
    assert_eq!(
        worksheet.replace_region_kind(replace_id, RegionKind::Text("  replaced text  ".into())),
        Some(RegionKind::Math(Statement::Define {
            name: "L".to_string(),
            expr: Expr::Number(4.0),
        }))
    );

    worksheet.metadata.insert(
        "z key".to_string(),
        json!({"list": [null, true, 123, 1.5, "é"], "nested": {"k": "v"}}),
    );
    worksheet
        .metadata
        .insert("a_key".to_string(), Value::String("  raw  ".into()));

    let bytes = assert_round_trip_bytes(&worksheet);
    let loaded = from_mcrab_bytes(&bytes).unwrap();
    assert_eq!(loaded.title, title);
    assert_eq!(loaded.metadata, worksheet.metadata);
    match &loaded.region(text_id).unwrap().kind {
        RegionKind::Text(actual) => assert_eq!(actual, text),
        other => panic!("expected text region, got {other:?}"),
    }
    match &loaded.region(math_id).unwrap().kind {
        RegionKind::Math(Statement::Evaluate(Expr::String(actual))) => {
            assert_eq!(actual, math_string);
        }
        other => panic!("expected math string region, got {other:?}"),
    }
    assert_eq!(
        loaded.region(replace_id).unwrap().kind,
        RegionKind::Text("  replaced text  ".into())
    );
}

// ---------------------------------------------------------------------------
// Canonical `.mcrab` schema and fidelity
// ---------------------------------------------------------------------------

#[test]
fn exact_canonical_schema_fixture_and_recursive_metadata_sorting() {
    let mut worksheet = Worksheet::new("  Schema \"demo\"  ");
    worksheet.pages.push(Page {
        width: 595.5,
        height: 842.0,
    });
    worksheet.settings = Settings {
        unit_system: UnitSystem::Us,
        show_units: false,
        precision: 15,
    };
    worksheet
        .metadata
        .insert("z".to_string(), json!({"b": [1, 2.5, "x"], "a": true}));
    worksheet.metadata.insert(
        "a".to_string(),
        json!({"empty_obj": {}, "empty_arr": [], "nested": [{"y": 2, "x": 1}]}),
    );
    let text_id = worksheet.add(
        Position { x: 12.5, y: -3.0 },
        RegionKind::Text("  hello \"world\"\n  ".into()),
    );
    assert!(worksheet.set_region_size(
        text_id,
        Some(Size {
            width: 200.0,
            height: 40.0,
        })
    ));
    worksheet.add(
        Position { x: 0.0, y: 0.0 },
        RegionKind::Math(Statement::DefineFunction {
            name: "f".into(),
            params: vec!["x".into(), "y".into()],
            body: Expr::Binary {
                op: BinOp::Add,
                lhs: Box::new(Expr::Ident("x".into())),
                rhs: Box::new(Expr::Ident("y".into())),
            },
        }),
    );
    worksheet.add(
        Position { x: 1.0, y: 2.0 },
        RegionKind::Math(Statement::Evaluate(Expr::Call {
            name: "sum".into(),
            args: vec![Expr::Range {
                start: Box::new(Expr::Number(0.0)),
                next: Some(Box::new(Expr::Number(2.0))),
                end: Box::new(Expr::Number(10.0)),
            }],
        })),
    );
    worksheet.add(
        Position { x: 3.0, y: 4.0 },
        RegionKind::Math(Statement::Define {
            name: "L".into(),
            expr: Expr::Number(4.0),
        }),
    );
    worksheet.add(
        Position { x: 5.0, y: 6.0 },
        RegionKind::Math(Statement::Evaluate(Expr::Vector(vec![]))),
    );

    let expected = r#"{
  "format": "mathcrab.worksheet",
  "version": 0,
  "title": "  Schema \"demo\"  ",
  "pages": [
    {
      "width": 612.0,
      "height": 792.0
    },
    {
      "width": 595.5,
      "height": 842.0
    }
  ],
  "regions": [
    {
      "id": 0,
      "page": 0,
      "position": {
        "x": 12.5,
        "y": -3.0
      },
      "size": {
        "width": 200.0,
        "height": 40.0
      },
      "kind": "text",
      "text": "  hello \"world\"\n  "
    },
    {
      "id": 1,
      "page": 0,
      "position": {
        "x": 0.0,
        "y": 0.0
      },
      "kind": "math",
      "statement": {
        "kind": "define_function",
        "name": "f",
        "params": [
          "x",
          "y"
        ],
        "body": {
          "kind": "binary",
          "op": "add",
          "lhs": {
            "kind": "ident",
            "name": "x"
          },
          "rhs": {
            "kind": "ident",
            "name": "y"
          }
        }
      }
    },
    {
      "id": 2,
      "page": 0,
      "position": {
        "x": 1.0,
        "y": 2.0
      },
      "kind": "math",
      "statement": {
        "kind": "evaluate",
        "expr": {
          "kind": "call",
          "name": "sum",
          "args": [
            {
              "kind": "range",
              "start": {
                "kind": "number",
                "value": 0.0
              },
              "next": {
                "kind": "number",
                "value": 2.0
              },
              "end": {
                "kind": "number",
                "value": 10.0
              }
            }
          ]
        }
      }
    },
    {
      "id": 3,
      "page": 0,
      "position": {
        "x": 3.0,
        "y": 4.0
      },
      "kind": "math",
      "statement": {
        "kind": "define",
        "name": "L",
        "expr": {
          "kind": "number",
          "value": 4.0
        }
      }
    },
    {
      "id": 4,
      "page": 0,
      "position": {
        "x": 5.0,
        "y": 6.0
      },
      "kind": "math",
      "statement": {
        "kind": "evaluate",
        "expr": {
          "kind": "vector",
          "items": []
        }
      }
    }
  ],
  "settings": {
    "unit_system": "us",
    "show_units": false,
    "precision": 15
  },
  "metadata": {
    "a": {
      "empty_arr": [],
      "empty_obj": {},
      "nested": [
        {
          "x": 1,
          "y": 2
        }
      ]
    },
    "z": {
      "a": true,
      "b": [
        1,
        2.5,
        "x"
      ]
    }
  }
}
"#;

    let text = to_mcrab_string(&worksheet).unwrap();
    assert_eq!(text, expected);
    let bytes = to_mcrab_bytes(&worksheet).unwrap();
    assert_eq!(bytes, expected.as_bytes());
    assert!(!text.contains("reading_order"));
    let loaded = from_mcrab_bytes(&bytes).unwrap();
    assert_eq!(loaded, worksheet);
    assert_eq!(to_mcrab_bytes(&loaded).unwrap(), bytes);
}

#[test]
fn canonical_inline_empty_collections_omitted_empty_metadata_and_settings() {
    let mut doc = minimal_doc();
    doc["metadata"] = json!({});
    let loaded = parse_doc(&doc).unwrap();
    assert!(loaded.metadata.is_empty());
    let canonical = to_mcrab_string(&loaded).unwrap();
    assert!(
        !canonical.contains("\"metadata\""),
        "empty metadata must be omitted"
    );

    let mut worksheet = Worksheet::new("empty collections");
    worksheet.settings = Settings {
        unit_system: UnitSystem::Us,
        show_units: false,
        precision: 1,
    };
    worksheet
        .metadata
        .insert("empties".to_string(), json!({"object": {}, "array": []}));
    worksheet.add(
        Position::default(),
        RegionKind::Math(Statement::DefineFunction {
            name: "f".to_string(),
            params: vec![],
            body: Expr::Call {
                name: "g".to_string(),
                args: vec![],
            },
        }),
    );
    worksheet.add(
        Position::default(),
        RegionKind::Math(Statement::Evaluate(Expr::Vector(vec![]))),
    );

    let canonical = to_mcrab_string(&worksheet).unwrap();
    let loaded = from_mcrab_str(&canonical).unwrap();
    assert_eq!(loaded, worksheet);
    for needle in [
        "\"params\": [],",
        "\"args\": []",
        "\"items\": []",
        "\"object\": {}",
        "\"array\": []",
        "\"unit_system\": \"us\",",
        "\"show_units\": false,",
        "\"precision\": 1\n",
    ] {
        assert!(
            canonical.contains(needle),
            "missing {needle:?} in {canonical}"
        );
    }
}

#[test]
fn crlf_input_loads_and_canonicalizes_to_lf() {
    let worksheet = comprehensive_worksheet();
    let canonical = to_mcrab_string(&worksheet).unwrap();
    let crlf = canonical.replace('\n', "\r\n");
    let padded = format!(" \r\n\t{crlf}\r\n ");
    let loaded = from_mcrab_str(&padded).unwrap();
    assert_eq!(loaded, worksheet);
    let recanonical = to_mcrab_string(&loaded).unwrap();
    assert_eq!(recanonical, canonical);
    assert!(!recanonical.contains('\r'));
    assert_eq!(from_mcrab_bytes(crlf.as_bytes()).unwrap(), worksheet);
}

#[test]
fn all_statement_and_expr_variants_round_trip_canonically() {
    let worksheet = comprehensive_worksheet();
    let canonical = to_mcrab_string(&worksheet).unwrap();
    for needle in [
        "\"kind\": \"define\",",
        "\"kind\": \"define_function\",",
        "\"kind\": \"evaluate\",",
        "\"kind\": \"bool\",",
        "\"kind\": \"string\",",
        "\"kind\": \"affine_quantity\",",
        "\"kind\": \"ident\",",
        "\"kind\": \"neg\",",
        "\"kind\": \"not\",",
        "\"kind\": \"binary\",",
        "\"kind\": \"compare\",",
        "\"kind\": \"logical\",",
        "\"kind\": \"call\",",
        "\"kind\": \"vector\",",
        "\"kind\": \"matrix\",",
        "\"kind\": \"range\",",
        "\"kind\": \"index\",",
        "\"op\": \"add\",",
        "\"op\": \"sub\",",
        "\"op\": \"mul\",",
        "\"op\": \"div\",",
        "\"op\": \"pow\",",
        "\"op\": \"eq\",",
        "\"op\": \"ne\",",
        "\"op\": \"lt\",",
        "\"op\": \"le\",",
        "\"op\": \"gt\",",
        "\"op\": \"ge\",",
        "\"op\": \"and\",",
        "\"op\": \"or\",",
        "\"name\": \"zero\"",
        "\"args\": []",
    ] {
        assert!(canonical.contains(needle), "missing {needle:?}");
    }
    let bytes = assert_round_trip_bytes(&worksheet);
    assert_eq!(bytes, canonical.as_bytes());
}

#[test]
fn f32_positions_pages_and_sizes_round_trip_bit_exact() {
    let pages = [
        Page {
            width: f32::from_bits(1),
            height: MAX_PAGE_DIMENSION_PT,
        },
        Page {
            width: f32::MIN_POSITIVE,
            height: 1.0 / 3.0,
        },
        Page {
            width: 0.1,
            height: 1.0e-40,
        },
    ];
    let positions = [
        Position {
            x: -0.0,
            y: f32::from_bits(1),
        },
        Position {
            x: -f32::MAX,
            y: f32::MIN_POSITIVE,
        },
        Position {
            x: -1.0e-40,
            y: f32::from_bits(0x007f_ffff),
        },
    ];
    let sizes = [
        Size {
            width: f32::from_bits(1),
            height: f32::MAX,
        },
        Size {
            width: f32::MIN_POSITIVE,
            height: 0.1,
        },
        Size {
            width: 1.0e-40,
            height: 1.0 / 3.0,
        },
    ];

    let mut worksheet = Worksheet::new("f32");
    worksheet.pages = pages.to_vec();
    for (index, (position, size)) in positions.iter().zip(sizes.iter()).enumerate() {
        let id = worksheet.add(*position, RegionKind::Text(String::new()));
        assert!(worksheet.set_region_size(id, Some(*size)));
        assert!(worksheet.set_region_page(id, index));
    }

    let bytes = assert_round_trip_bytes(&worksheet);
    let canonical = String::from_utf8(bytes.clone()).unwrap();
    assert!(canonical.contains("\"width\": 1e-45,"));
    assert!(!canonical.contains("-0.0"));
    let loaded = from_mcrab_bytes(&bytes).unwrap();
    for (actual, expected) in loaded.pages.iter().zip(pages.iter()) {
        assert_eq!(actual.width.to_bits(), expected.width.to_bits());
        assert_eq!(actual.height.to_bits(), expected.height.to_bits());
    }
    for (index, (expected_pos, expected_size)) in positions.iter().zip(sizes.iter()).enumerate() {
        let region = loaded.region(index as u64).unwrap();
        let expected_x_bits = if expected_pos.x == 0.0 {
            0.0_f32.to_bits()
        } else {
            expected_pos.x.to_bits()
        };
        assert_eq!(region.pos.x.to_bits(), expected_x_bits);
        assert_eq!(region.pos.y.to_bits(), expected_pos.y.to_bits());
        let actual_size = loaded.region_size(index as u64).unwrap();
        assert_eq!(actual_size.width.to_bits(), expected_size.width.to_bits());
        assert_eq!(actual_size.height.to_bits(), expected_size.height.to_bits());
        assert_eq!(loaded.region_page(index as u64), Some(index));
    }
}

#[test]
fn f64_extreme_literals_round_trip_bit_exact() {
    let values = [
        2.2250738585072014e-308_f64,
        2.225073858507201e-308_f64,
        1.0e300_f64,
        -1.0e-300_f64,
        -1.7976931348623157e308_f64,
    ];
    let mut worksheet = Worksheet::new("f64");
    for value in values {
        worksheet.add(
            Position::default(),
            RegionKind::Math(Statement::Evaluate(Expr::Number(value))),
        );
    }
    let bytes = assert_round_trip_bytes(&worksheet);
    let loaded = from_mcrab_bytes(&bytes).unwrap();
    for (index, expected) in values.iter().enumerate() {
        let RegionKind::Math(Statement::Evaluate(Expr::Number(actual))) =
            &loaded.regions()[index].kind
        else {
            panic!("expected number expression");
        };
        assert_eq!(actual.to_bits(), expected.to_bits());
    }
}

#[test]
fn string_escaping_is_minimal_and_controls_round_trip() {
    let original = "a\"b\\c/d\n\r\t\u{8}\u{c}\u{1}\u{0}é😀";
    let mut worksheet = Worksheet::new("escapes");
    worksheet.add(Position::default(), RegionKind::Text(original.to_string()));
    worksheet.add(
        Position::default(),
        RegionKind::Math(Statement::Evaluate(Expr::String(original.to_string()))),
    );
    let bytes = assert_round_trip_bytes(&worksheet);
    let canonical = String::from_utf8(bytes.clone()).unwrap();
    assert!(canonical.contains(r#""text": "a\"b\\c/d\n\r\t\b\f\u0001\u0000é😀""#));
    assert!(canonical.contains(r#""value": "a\"b\\c/d\n\r\t\b\f\u0001\u0000é😀""#));
    assert!(!canonical.contains(r"\u00e9"));
    assert!(!canonical.contains(r"\ud83d"));
    assert!(!canonical.contains(r"\/"));
    let loaded = from_mcrab_bytes(&bytes).unwrap();
    match &loaded.regions()[0].kind {
        RegionKind::Text(actual) => assert_eq!(actual, original),
        other => panic!("expected text region, got {other:?}"),
    }
}

#[test]
fn bytes_and_model_round_trip_idempotence() {
    let worksheet = comprehensive_worksheet();
    let bytes = to_mcrab_bytes(&worksheet).unwrap();
    let loaded = from_mcrab_bytes(&bytes).unwrap();
    assert_eq!(loaded, worksheet);
    assert_eq!(to_mcrab_bytes(&loaded).unwrap(), bytes);
    for _ in 0..3 {
        assert_eq!(from_mcrab_bytes(&bytes).unwrap(), worksheet);
    }
    let text = std::str::from_utf8(&bytes).unwrap();
    assert_eq!(from_mcrab_str(text).unwrap(), worksheet);
}

// ---------------------------------------------------------------------------
// Error contract
// ---------------------------------------------------------------------------

#[test]
fn mcrab_error_display_and_source_for_all_variants() {
    let io_error = McrabError::Io(io::Error::new(io::ErrorKind::NotFound, "synthetic"));
    assert!(io_error.to_string().contains("i/o error"));
    assert!(std::error::Error::source(&io_error).is_some());

    let utf8_error = from_mcrab_bytes(&[0xFF]).unwrap_err();
    assert!(matches!(utf8_error, McrabError::InvalidUtf8(_)));
    assert!(utf8_error.to_string().contains("invalid UTF-8"));
    assert!(std::error::Error::source(&utf8_error).is_some());

    let mut bom = vec![0xEF, 0xBB, 0xBF];
    bom.extend_from_slice(minimal_doc_json().as_bytes());
    let bom_error = from_mcrab_bytes(&bom).unwrap_err();
    assert!(matches!(bom_error, McrabError::BomRejected));
    assert!(bom_error.to_string().contains("BOM"));
    assert!(std::error::Error::source(&bom_error).is_none());

    let json_error = from_mcrab_str("{").unwrap_err();
    assert!(matches!(json_error, McrabError::InvalidJson(_)));
    assert!(json_error.to_string().contains("invalid JSON"));
    assert!(std::error::Error::source(&json_error).is_none());

    let format_error = from_mcrab_str("{}").unwrap_err();
    match &format_error {
        McrabError::UnsupportedFormat(found) => assert_eq!(found, "missing"),
        other => panic!("expected UnsupportedFormat, got {other:?}"),
    }
    assert!(format_error.to_string().contains(FORMAT_NAME));
    assert!(std::error::Error::source(&format_error).is_none());

    let mut doc = minimal_doc();
    doc["version"] = json!(9);
    let version_error = parse_doc(&doc).unwrap_err();
    match &version_error {
        McrabError::UnsupportedVersion {
            found,
            max_supported,
        } => {
            assert_eq!(found, "9");
            assert_eq!(*max_supported, FORMAT_VERSION);
        }
        other => panic!("expected UnsupportedVersion, got {other:?}"),
    }
    assert!(version_error.to_string().contains("maximum supported is 0"));
    assert!(std::error::Error::source(&version_error).is_none());

    let mut doc = minimal_doc();
    doc["title"] = json!(5);
    let validation_error = parse_doc(&doc).unwrap_err();
    match &validation_error {
        McrabError::Validation { path, message } => {
            assert_eq!(path, "title");
            assert!(!message.is_empty());
        }
        other => panic!("expected Validation, got {other:?}"),
    }
    assert!(validation_error.to_string().contains("title"));
    assert!(std::error::Error::source(&validation_error).is_none());

    let mut doc = minimal_doc();
    doc["regions"] = json!([{
        "id": 0,
        "page": 0,
        "position": {"x": 0.0, "y": 0.0},
        "kind": "chart"
    }]);
    let feature_error = parse_doc(&doc).unwrap_err();
    match &feature_error {
        McrabError::UnsupportedFeature { path, feature } => {
            assert_eq!(path, "regions[0].kind");
            assert!(feature.contains("chart"));
        }
        other => panic!("expected UnsupportedFeature, got {other:?}"),
    }
    assert!(feature_error.to_string().contains("chart"));
    assert!(std::error::Error::source(&feature_error).is_none());
}

#[test]
fn strict_json_rejects_comments_trailing_commas_nonfinite_and_nested_duplicates() {
    for bad in [
        "/* block comment */ {}",
        "{\"format\":\"mathcrab.worksheet\",\"version\":0,}",
        "{\"format\":\"mathcrab.worksheet\",\"version\":0,\"title\":\"\",\"pages\":[],\"regions\":[],\"settings\":{\"unit_system\":\"si\",\"show_units\":true,\"precision\":4,}}",
        "NaN",
        "Infinity",
        "-Infinity",
        "{\"format\":\"mathcrab.worksheet\",\"version\":0,\"title\":\"\",\"pages\":[{\"width\":612.0,\"height\":792.0}],\"regions\":[],\"settings\":{\"unit_system\":\"si\",\"show_units\":true,\"precision\":4},\"metadata\":{\"k\":[1,2,]}}",
        "{\"format\":\"mathcrab.worksheet\",\"version\":0,\"title\":\"\",\"pages\":[{\"width\":612.0,\"height\":792.0}],\"regions\":[],\"settings\":{\"unit_system\":\"si\",\"show_units\":true,\"precision\":4}} trailing",
    ] {
        let error = from_mcrab_str(bad).unwrap_err();
        assert!(
            matches!(error, McrabError::InvalidJson(_)),
            "expected InvalidJson for {bad:?}, got {error:?}"
        );
    }

    let duplicate_cases = [
        r#"{"format":"mathcrab.worksheet","version":0,"title":"","pages":[{"width":612.0,"height":792.0}],"regions":[{"id":0,"id":1,"page":0,"position":{"x":0.0,"y":0.0},"kind":"text","text":""}],"settings":{"unit_system":"si","show_units":true,"precision":4}}"#,
        r#"{"format":"mathcrab.worksheet","version":0,"title":"","pages":[{"width":612.0,"height":792.0}],"regions":[{"id":0,"page":0,"position":{"x":0.0,"x":1.0},"kind":"text","text":""}],"settings":{"unit_system":"si","show_units":true,"precision":4}}"#,
        r#"{"format":"mathcrab.worksheet","version":0,"title":"","pages":[{"width":612.0,"height":792.0}],"regions":[{"id":0,"page":0,"position":{"x":0.0,"y":0.0},"kind":"math","statement":{"kind":"evaluate","kind":"define","expr":{"kind":"number","value":1.0}}}],"settings":{"unit_system":"si","show_units":true,"precision":4}}"#,
    ];
    for bad in duplicate_cases {
        let error = from_mcrab_str(bad).unwrap_err();
        assert!(
            matches!(error, McrabError::InvalidJson(_)),
            "expected InvalidJson for duplicate keys, got {error:?}"
        );
        assert!(error.to_string().contains("duplicate"), "{error}");
    }

    let metadata_duplicate = minimal_doc_json().replacen(
        "\"settings\"",
        r#""metadata":{"outer":{"k":1,"k":2}},"settings""#,
        1,
    );
    let error = from_mcrab_str(&metadata_duplicate).unwrap_err();
    assert!(matches!(error, McrabError::InvalidJson(_)));
    assert!(error.to_string().contains("duplicate"));
}

#[test]
fn non_object_roots_and_missing_fields_report_path_qualified_errors() {
    for root in ["[]", "null", "true", "1", "\"text\""] {
        let error = from_mcrab_str(root).unwrap_err();
        expect_validation(error, "$");
    }

    for field in ["title", "pages", "regions", "settings"] {
        let mut doc = minimal_doc();
        doc.as_object_mut().unwrap().remove(field);
        let error = parse_doc(&doc).unwrap_err();
        expect_validation(error, field);
    }

    for setting_field in ["unit_system", "precision"] {
        let mut doc = minimal_doc();
        doc["settings"]
            .as_object_mut()
            .unwrap()
            .remove(setting_field);
        let error = parse_doc(&doc).unwrap_err();
        expect_validation(error, &format!("settings.{setting_field}"));
    }

    let region_cases: Vec<(Value, &str)> = vec![
        {
            let mut region = text_region_value();
            region.as_object_mut().unwrap().remove("page");
            (region, "regions[0].page")
        },
        {
            let mut region = text_region_value();
            region.as_object_mut().unwrap().remove("position");
            (region, "regions[0].position")
        },
        {
            let mut region = text_region_value();
            region.as_object_mut().unwrap().remove("text");
            (region, "regions[0].text")
        },
        {
            let mut region = text_region_value();
            region["size"] = json!({"height": 10.0});
            (region, "regions[0].size.width")
        },
        {
            let mut region = text_region_value();
            region["size"] = json!({"width": 10.0, "height": 10.0, "extra": true});
            (region, "regions[0].size.extra")
        },
        (
            math_region_value(json!({
                "kind": "range",
                "start": {"kind": "number", "value": 0.0},
                "end": {"kind": "number", "value": 1.0},
                "extra": true
            })),
            "regions[0].statement.expr.extra",
        ),
        (
            math_region_value(json!({
                "kind": "call",
                "name": "f",
                "args": [],
                "extra": true
            })),
            "regions[0].statement.expr.extra",
        ),
    ];
    for (region, expected_path) in region_cases {
        let mut doc = minimal_doc();
        doc["regions"] = json!([region]);
        let error = parse_doc(&doc).unwrap_err();
        expect_validation(error, expected_path);
    }

    let ast_cases: Vec<(Value, &str)> = vec![
        (
            json!({
                "kind": "vector",
                "items": [
                    {"kind": "number", "value": 1.0},
                    {"kind": "ident", "name": "bad-name"}
                ]
            }),
            "regions[0].statement.expr.items[1].name",
        ),
        (
            json!({
                "kind": "call",
                "name": "f",
                "args": [{"kind": "number", "value": "4"}]
            }),
            "regions[0].statement.expr.args[0].value",
        ),
        (
            json!({
                "kind": "range",
                "start": {},
                "end": {"kind": "number", "value": 1.0}
            }),
            "regions[0].statement.expr.start.kind",
        ),
        (
            json!({
                "kind": "index",
                "indices": [{"kind": "number", "value": 0.0}]
            }),
            "regions[0].statement.expr.target",
        ),
    ];
    for (expr, expected_path) in ast_cases {
        let mut doc = minimal_doc();
        doc["regions"] = json!([math_region_value(expr)]);
        let error = parse_doc(&doc).unwrap_err();
        expect_validation(error, expected_path);
    }
}

#[test]
fn reserved_tags_and_unknown_operators_fail_closed() {
    let mut doc = minimal_doc();
    doc["regions"] = json!([{
        "id": 0,
        "page": 0,
        "position": {"x": 0.0, "y": 0.0},
        "kind": "gallery"
    }]);
    expect_unsupported(parse_doc(&doc).unwrap_err(), "regions[0].kind", "gallery");

    let mut doc = minimal_doc();
    doc["regions"] = json!([{
        "id": 0,
        "page": 0,
        "position": {"x": 0.0, "y": 0.0},
        "kind": "math",
        "statement": {"kind": "let", "name": "x", "expr": {"kind": "number", "value": 1.0}}
    }]);
    expect_unsupported(
        parse_doc(&doc).unwrap_err(),
        "regions[0].statement.kind",
        "let",
    );

    for (expr, op, op_part) in [
        (
            json!({
                "kind": "lambda",
                "params": ["x"],
                "body": {"kind": "ident", "name": "x"}
            }),
            None,
            "lambda",
        ),
        (
            json!({
                "kind": "binary",
                "op": "rem",
                "lhs": {"kind": "number", "value": 1.0},
                "rhs": {"kind": "number", "value": 2.0}
            }),
            Some("rem"),
            "rem",
        ),
        (
            json!({
                "kind": "compare",
                "op": "between",
                "lhs": {"kind": "number", "value": 1.0},
                "rhs": {"kind": "number", "value": 2.0}
            }),
            Some("between"),
            "between",
        ),
        (
            json!({
                "kind": "logical",
                "op": "nand",
                "lhs": {"kind": "bool", "value": true},
                "rhs": {"kind": "bool", "value": false}
            }),
            Some("nand"),
            "nand",
        ),
    ] {
        let mut doc = minimal_doc();
        doc["regions"] = json!([math_region_value(expr)]);
        let error = parse_doc(&doc).unwrap_err();
        if let Some(op) = op {
            let error = expect_validation(error, "regions[0].statement.expr.op");
            assert!(error.to_string().contains(op), "{error}");
        } else {
            expect_unsupported(error, "regions[0].statement.expr.kind", op_part);
        }
    }
}

// ---------------------------------------------------------------------------
// Exact limit boundaries
// ---------------------------------------------------------------------------

#[test]
fn limit_constants_match_spec_values() {
    assert_eq!(FORMAT_NAME, "mathcrab.worksheet");
    assert_eq!(FORMAT_VERSION, 0);
    assert_eq!(MAX_SUPPORTED_VERSION, 0);
    assert_eq!(MAX_FILE_BYTES, 32 * 1024 * 1024);
    assert_eq!(MAX_REGIONS, 100_000);
    assert_eq!(MAX_JSON_DEPTH, 128);
    assert_eq!(MAX_AST_DEPTH, 1024);
    assert_eq!(MAX_METADATA_BYTES, 1024 * 1024);
    assert_eq!(MAX_PAGE_DIMENSION_PT, 1_000_000.0);
    assert_eq!(DEFAULT_PAGE_WIDTH_PT, 612.0);
    assert_eq!(DEFAULT_PAGE_HEIGHT_PT, 792.0);
}

#[test]
fn max_file_bytes_boundary_accepted_and_over_rejected() {
    let minimal = to_mcrab_bytes(&Worksheet::new("")).unwrap();
    let mut bytes = Vec::with_capacity(MAX_FILE_BYTES + 1);
    bytes.extend_from_slice(&minimal);
    bytes.resize(MAX_FILE_BYTES, b' ');
    assert_eq!(bytes.len(), MAX_FILE_BYTES);

    let loaded = from_mcrab_bytes(&bytes).unwrap();
    assert_eq!(loaded, Worksheet::new(""));

    bytes.push(b' ');
    let error = from_mcrab_bytes(&bytes).unwrap_err();
    let error = expect_validation(error, "$");
    assert!(error.to_string().contains("file size"), "{error}");
}

#[test]
fn max_regions_boundary_loader_accepts_exact_and_rejects_over_efficiently() {
    let mut doc = String::with_capacity(8 * 1024 * 1024);
    doc.push_str(
        r#"{"format":"mathcrab.worksheet","version":0,"title":"","pages":[{"width":612.0,"height":792.0}],"regions":["#,
    );
    for id in 0..MAX_REGIONS {
        if id > 0 {
            doc.push(',');
        }
        write!(
            &mut doc,
            r#"{{"id":{id},"page":0,"position":{{"x":0.0,"y":0.0}},"kind":"text","text":""}}"#
        )
        .expect("write region json");
    }
    doc.push_str(r#"],"settings":{"unit_system":"si","show_units":true,"precision":4}}"#);
    let loaded = from_mcrab_str(&doc).unwrap();
    assert_eq!(loaded.regions().len(), MAX_REGIONS);
    assert_eq!(loaded.regions()[0].id, 0);
    assert_eq!(
        loaded.regions()[MAX_REGIONS - 1].id,
        (MAX_REGIONS as u64) - 1
    );

    // Over-limit rejection must happen before validating individual regions.
    let mut over_doc = minimal_doc();
    over_doc["regions"] = Value::Array(vec![json!({}); MAX_REGIONS + 1]);
    let error = parse_doc(&over_doc).unwrap_err();
    let error = expect_validation(error, "regions");
    assert!(
        error
            .to_string()
            .contains("region count 100001 exceeds maximum 100000"),
        "{error}"
    );
}

#[test]
fn max_json_depth_boundary_at_128_and_over() {
    let make_doc = |array_count: usize| {
        let nested = format!("{}0{}", "[".repeat(array_count), "]".repeat(array_count));
        minimal_doc_json().replacen(
            "\"settings\"",
            &format!("\"metadata\": {{\"deep\": {nested}}}, \"settings\""),
            1,
        )
    };

    let at_boundary = make_doc(MAX_JSON_DEPTH - 2);
    let loaded = from_mcrab_str(&at_boundary).unwrap();
    assert!(loaded.metadata.contains_key("deep"));
    assert_eq!(
        to_mcrab_string(&loaded).unwrap(),
        to_mcrab_string(&from_mcrab_str(&to_mcrab_string(&loaded).unwrap()).unwrap()).unwrap()
    );

    let over = make_doc(MAX_JSON_DEPTH - 1);
    let error = from_mcrab_str(&over).unwrap_err();
    let error = expect_validation(error, "$");
    assert!(
        error
            .to_string()
            .contains("JSON nesting exceeds maximum depth 128"),
        "{error}"
    );

    let make_value = |array_count: usize| {
        let mut value = Value::Number(1.into());
        for _ in 0..array_count {
            value = Value::Array(vec![value]);
        }
        value
    };

    let mut worksheet = Worksheet::new("meta-depth");
    worksheet
        .metadata
        .insert("deep".to_string(), make_value(MAX_JSON_DEPTH - 2));
    let canonical = to_mcrab_string(&worksheet).unwrap();
    assert_eq!(from_mcrab_str(&canonical).unwrap(), worksheet);

    let mut over_worksheet = Worksheet::new("meta-depth-over");
    over_worksheet
        .metadata
        .insert("deep".to_string(), make_value(MAX_JSON_DEPTH - 1));
    let error = to_mcrab_string(&over_worksheet).unwrap_err();
    match &error {
        McrabError::Validation { path, message } => {
            assert!(path.starts_with("metadata"), "{error}");
            assert!(
                message.contains("JSON nesting exceeds maximum depth 128"),
                "{error}"
            );
        }
        other => panic!("expected Validation, got {other:?}"),
    }
}

#[test]
fn max_ast_depth_boundary_rejects_without_stack_overflow() {
    std::thread::Builder::new()
        .stack_size(8 * 1024 * 1024)
        .spawn(|| {
            let mut safe_expr = Expr::Number(1.0);
            for _ in 0..100 {
                safe_expr = Expr::Neg(Box::new(safe_expr));
            }
            let mut safe = Worksheet::new("safe-depth");
            safe.add(
                Position::default(),
                RegionKind::Math(Statement::Evaluate(safe_expr)),
            );
            let safe_bytes = to_mcrab_bytes(&safe).unwrap();
            assert_eq!(from_mcrab_bytes(&safe_bytes).unwrap(), safe);

            for depth in [MAX_AST_DEPTH, MAX_AST_DEPTH + 1] {
                let mut expr = Expr::Number(1.0);
                for _ in 0..depth {
                    expr = Expr::Neg(Box::new(expr));
                }
                let mut worksheet = Worksheet::new("deep-ast");
                worksheet.add(
                    Position::default(),
                    RegionKind::Math(Statement::Evaluate(expr)),
                );
                let error = to_mcrab_string(&worksheet).unwrap_err();
                match &error {
                    McrabError::Validation { path, message } => {
                        assert!(path.starts_with("regions[0].statement.expr"), "{error}");
                        assert!(
                            message.contains("JSON nesting exceeds maximum depth 128")
                                || message.contains("math AST nesting exceeds"),
                            "{error}"
                        );
                    }
                    other => panic!("expected Validation, got {other:?}"),
                }
            }

            for depth in [MAX_AST_DEPTH, MAX_AST_DEPTH + 1] {
                let mut doc = String::from(
                    r#"{"format":"mathcrab.worksheet","version":0,"title":"","pages":[{"width":612.0,"height":792.0}],"regions":[{"id":0,"page":0,"position":{"x":0.0,"y":0.0},"kind":"math","statement":{"kind":"evaluate","expr":"#,
                );
                for _ in 0..depth {
                    doc.push_str(r#"{"kind":"neg","expr":"#);
                }
                doc.push_str(r#"{"kind":"number","value":1.0}"#);
                for _ in 0..depth {
                    doc.push('}');
                }
                doc.push_str(
                    r#"}}],"settings":{"unit_system":"si","show_units":true,"precision":4}}"#,
                );
                let error = from_mcrab_str(&doc).unwrap_err();
                match &error {
                    McrabError::Validation { path, message } => {
                        assert_eq!(path, "$", "{error}");
                        assert!(
                            message.contains("JSON nesting exceeds maximum depth 128"),
                            "{error}"
                        );
                    }
                    other => panic!("expected Validation, got {other:?}"),
                }
            }
        })
        .expect("spawn parser stack thread")
        .join()
        .expect("parser thread must not panic");
}

#[test]
fn max_metadata_bytes_boundary_at_and_over() {
    let exact_value_chars = MAX_METADATA_BYTES - 11;
    let compact = serde_json::to_vec(&json!({"blob": "x".repeat(exact_value_chars)})).unwrap();
    assert_eq!(compact.len(), MAX_METADATA_BYTES);

    let mut worksheet = Worksheet::new("metadata-exact");
    worksheet.metadata.insert(
        "blob".to_string(),
        Value::String("x".repeat(exact_value_chars)),
    );
    let bytes = to_mcrab_bytes(&worksheet).unwrap();
    assert_eq!(from_mcrab_bytes(&bytes).unwrap(), worksheet);

    let mut over_worksheet = Worksheet::new("metadata-over");
    over_worksheet.metadata.insert(
        "blob".to_string(),
        Value::String("x".repeat(exact_value_chars + 1)),
    );
    let error = to_mcrab_string(&over_worksheet).unwrap_err();
    let error = expect_validation(error, "metadata");
    assert!(
        error
            .to_string()
            .contains("exceeding maximum 1048576 bytes"),
        "{error}"
    );

    let metadata_json = format!("{{\"blob\":\"{}\"}}", "x".repeat(exact_value_chars));
    let exact_doc = minimal_doc_json().replacen(
        "\"settings\"",
        &format!("\"metadata\":{metadata_json},\"settings\""),
        1,
    );
    let loaded = from_mcrab_str(&exact_doc).unwrap();
    assert_eq!(loaded.metadata, worksheet.metadata);

    let over_json = format!("{{\"blob\":\"{}\"}}", "x".repeat(exact_value_chars + 1));
    let over_doc = minimal_doc_json().replacen(
        "\"settings\"",
        &format!("\"metadata\":{over_json},\"settings\""),
        1,
    );
    let error = from_mcrab_str(&over_doc).unwrap_err();
    let error = expect_validation(error, "metadata");
    assert!(
        error
            .to_string()
            .contains("exceeding maximum 1048576 bytes"),
        "{error}"
    );
}

#[test]
fn max_page_dimension_and_precision_boundaries() {
    let max_page = Page {
        width: MAX_PAGE_DIMENSION_PT,
        height: MAX_PAGE_DIMENSION_PT,
    };
    let mut worksheet = Worksheet::new("page-boundary");
    assert_eq!(worksheet.add_page(max_page), Some(1));
    assert_eq!(
        worksheet.add_page(Page {
            width: MAX_PAGE_DIMENSION_PT + 1.0,
            height: 10.0,
        }),
        None
    );
    assert_eq!(
        worksheet.add_page(Page {
            width: 10.0,
            height: MAX_PAGE_DIMENSION_PT + 1.0,
        }),
        None
    );
    let bytes = assert_round_trip_bytes(&worksheet);
    assert_eq!(from_mcrab_bytes(&bytes).unwrap().pages[1], max_page);

    let mut bad_width = Worksheet::new("bad-page-width");
    bad_width.pages[0].width = MAX_PAGE_DIMENSION_PT + 1.0;
    let error = to_mcrab_string(&bad_width).unwrap_err();
    expect_validation(error, "pages[0].width");

    let mut bad_height = Worksheet::new("bad-page-height");
    bad_height.pages[0].height = MAX_PAGE_DIMENSION_PT + 1.0;
    let error = to_mcrab_string(&bad_height).unwrap_err();
    expect_validation(error, "pages[0].height");

    let mut doc = minimal_doc();
    doc["pages"] = json!([{
        "width": f64::from(MAX_PAGE_DIMENSION_PT),
        "height": f64::from(MAX_PAGE_DIMENSION_PT)
    }]);
    let loaded = parse_doc(&doc).unwrap();
    assert_eq!(loaded.pages[0], max_page);
    assert_eq!(
        to_mcrab_string(&loaded).unwrap(),
        to_mcrab_string(&parse_doc(&doc).unwrap()).unwrap()
    );

    let mut over_doc = minimal_doc();
    over_doc["pages"] = json!([{
        "width": f64::from(MAX_PAGE_DIMENSION_PT) + 0.5,
        "height": 792.0
    }]);
    let error = parse_doc(&over_doc).unwrap_err();
    let error = expect_validation(error, "pages[0].width");
    assert!(error.to_string().contains("exceeds maximum"), "{error}");

    for (precision, valid) in [(0_u8, false), (1, true), (15, true), (16, false)] {
        let mut model = Worksheet::new("precision");
        model.settings.precision = precision;
        if valid {
            let canonical = to_mcrab_string(&model).unwrap();
            assert!(canonical.contains(&format!("\"precision\": {precision}\n")));
            let loaded = from_mcrab_str(&canonical).unwrap();
            assert_eq!(loaded.settings.precision, precision);
        } else {
            let error = to_mcrab_string(&model).unwrap_err();
            expect_validation(error, "settings.precision");
        }

        let mut doc = minimal_doc();
        doc["settings"]["precision"] = json!(precision);
        if valid {
            let loaded = parse_doc(&doc).unwrap();
            assert_eq!(loaded.settings.precision, precision);
        } else {
            let error = parse_doc(&doc).unwrap_err();
            expect_validation(error, "settings.precision");
        }
    }
}

// ---------------------------------------------------------------------------
// Filesystem helpers and hostile inputs
// ---------------------------------------------------------------------------

#[test]
fn filesystem_path_helpers_map_failures_to_io_and_leave_no_partial_files() {
    let dir = TempDir::new("fs");
    let worksheet = comprehensive_worksheet();
    let bytes = to_mcrab_bytes(&worksheet).unwrap();

    let ok_path = dir.path().join("ok.mcrab");
    write_mcrab_path(&ok_path, &worksheet).unwrap();
    assert_eq!(fs::read(&ok_path).unwrap(), bytes);
    assert_eq!(read_mcrab_path(&ok_path).unwrap(), worksheet);
    assert_eq!(
        read_mcrab_reader(Cursor::new(bytes.as_slice())).unwrap(),
        worksheet
    );
    let baseline = dir.entries();
    assert_eq!(baseline, vec!["ok.mcrab"]);

    let mut invalid = Worksheet::new("invalid");
    invalid.add(
        Position {
            x: f32::NAN,
            y: 0.0,
        },
        RegionKind::Text(String::new()),
    );
    let new_target = dir.path().join("never.mcrab");
    let error = write_mcrab_path(&new_target, &invalid).unwrap_err();
    expect_validation(error, "regions[0].position.x");
    assert!(!new_target.exists());
    assert_eq!(dir.entries(), baseline);

    let sentinel_path = dir.path().join("sentinel.mcrab");
    fs::write(&sentinel_path, b"keep me").unwrap();
    let with_sentinel = dir.entries();
    let error = write_mcrab_path(&sentinel_path, &invalid).unwrap_err();
    expect_validation(error, "regions[0].position.x");
    assert_eq!(fs::read(&sentinel_path).unwrap(), b"keep me");
    assert_eq!(dir.entries(), with_sentinel);

    let missing_path = dir.path().join("missing.mcrab");
    let error = read_mcrab_path(&missing_path).unwrap_err();
    assert!(matches!(error, McrabError::Io(_)), "{error:?}");
    assert!(error.to_string().contains("i/o error"));
    assert!(std::error::Error::source(&error).is_some());
    assert_eq!(dir.entries(), with_sentinel);

    let subdir = dir.path().join("as_dir");
    fs::create_dir(&subdir).unwrap();
    let with_dir = dir.entries();
    let error = read_mcrab_path(&subdir).unwrap_err();
    assert!(matches!(error, McrabError::Io(_)), "{error:?}");
    let error = write_mcrab_path(&subdir, &worksheet).unwrap_err();
    assert!(matches!(error, McrabError::Io(_)), "{error:?}");
    assert!(subdir.is_dir());
    assert_eq!(dir.entries(), with_dir);

    let absent_parent = dir.path().join("absent-parent");
    let missing_parent_target = absent_parent.join("child.mcrab");
    let error = read_mcrab_path(&missing_parent_target).unwrap_err();
    assert!(matches!(error, McrabError::Io(_)), "{error:?}");
    let error = write_mcrab_path(&missing_parent_target, &worksheet).unwrap_err();
    assert!(matches!(error, McrabError::Io(_)), "{error:?}");
    assert!(!absent_parent.exists());
    assert_eq!(dir.entries(), with_dir);

    let error = read_mcrab_reader(FailingReader).unwrap_err();
    assert!(matches!(error, McrabError::Io(_)), "{error:?}");
    assert!(std::error::Error::source(&error).is_some());

    let bad_utf8_path = dir.path().join("bad-utf8.mcrab");
    fs::write(&bad_utf8_path, [0x7B, 0xFF, 0x7D]).unwrap();
    let error = read_mcrab_path(&bad_utf8_path).unwrap_err();
    assert!(matches!(error, McrabError::InvalidUtf8(_)), "{error:?}");

    let cleanup_path = {
        let cleanup = TempDir::new("cleanup");
        let path = cleanup.path().to_path_buf();
        assert!(path.is_dir());
        path
    };
    assert!(!cleanup_path.exists());
}

#[test]
fn atomic_write_replaces_existing_file_and_cleans_temp_on_failure() {
    let dir = TempDir::new("atomic");
    let mut first = Worksheet::new("first");
    first.add(Position { x: 1.0, y: 2.0 }, RegionKind::Text("one".into()));
    let mut second = Worksheet::new("second");
    second.add(Position { x: 3.0, y: 4.0 }, RegionKind::Text("two".into()));

    let target = dir.path().join("doc.mcrab");
    write_mcrab_path(&target, &first).unwrap();
    assert_eq!(dir.entries(), vec!["doc.mcrab"]);
    write_mcrab_path(&target, &second).unwrap();
    assert_eq!(read_mcrab_path(&target).unwrap(), second);
    assert_eq!(dir.entries(), vec!["doc.mcrab"]);

    let blocked = dir.path().join("blocked.mcrab");
    fs::create_dir(&blocked).unwrap();
    let before = dir.entries();
    let error = write_mcrab_path(&blocked, &first).unwrap_err();
    assert!(matches!(error, McrabError::Io(_)), "{error:?}");
    assert!(blocked.is_dir());
    assert_eq!(dir.entries(), before);
}

fn next_state(state: &mut u64) -> u64 {
    *state = state
        .wrapping_mul(6_364_136_223_846_793_005)
        .wrapping_add(1_442_695_040_888_963_407);
    *state
}

fn check_hostile_result(result: Result<Worksheet, McrabError>, label: &str) {
    match result {
        Ok(worksheet) => {
            let bytes = to_mcrab_bytes(&worksheet).unwrap_or_else(|error| {
                panic!("valid hostile result failed to serialize ({label}): {error}")
            });
            let reloaded = from_mcrab_bytes(&bytes).unwrap_or_else(|error| {
                panic!("valid hostile result failed to reload ({label}): {error}")
            });
            assert_eq!(
                reloaded, worksheet,
                "hostile result round-trip mismatch ({label})"
            );
        }
        Err(error) => {
            let display = error.to_string();
            assert!(!display.is_empty(), "empty error display for {label}");
            let _ = std::error::Error::source(&error);
        }
    }
}

fn assert_hostile_bytes(input: &[u8]) {
    check_hostile_result(from_mcrab_bytes(input), &format!("{} bytes", input.len()));
}

fn assert_hostile_str(input: &str) {
    check_hostile_result(from_mcrab_str(input), "str input");
}

#[test]
fn hostile_inputs_never_panic_and_valid_results_round_trip() {
    let minimal_bytes = to_mcrab_bytes(&Worksheet::new("")).unwrap();
    let mut bom_minimal = vec![0xEF, 0xBB, 0xBF];
    bom_minimal.extend_from_slice(&minimal_bytes);
    let mut truncated = minimal_bytes.clone();
    truncated.truncate(truncated.len().saturating_sub(4));
    let deep_metadata = format!(
        r#"{{"format":"mathcrab.worksheet","version":0,"title":"","pages":[{{"width":612.0,"height":792.0}}],"regions":[],"settings":{{"unit_system":"si","show_units":true,"precision":4}},"metadata":{{"x":{}0{}}}}}"#,
        "[".repeat(200),
        "]".repeat(200)
    );
    let fixed_bytes: Vec<Vec<u8>> = vec![
        Vec::new(),
        vec![b' '; 16],
        vec![0xEF, 0xBB, 0xBF],
        bom_minimal,
        vec![0xFF],
        vec![0x80, 0x80, 0x80],
        truncated,
        minimal_bytes,
        deep_metadata.into_bytes(),
        b"{}".to_vec(),
        b"[]".to_vec(),
        b"null".to_vec(),
        b"{\"format\":\"mathcrab.worksheet\",}".to_vec(),
        b"{\"format\":\"mathcrab.worksheet\",\"version\":0,\"title\":\"\\ud800\"}".to_vec(),
        b"{\"format\":\"mathcrab.worksheet\",\"version\":0,\"title\":\"\0\"}".to_vec(),
    ];
    for input in &fixed_bytes {
        assert_hostile_bytes(input);
    }

    for text in [
        "",
        " ",
        "{}",
        "[]",
        "null",
        "true",
        "123",
        "\"x\"",
        "{",
        "{\"format\":\"mathcrab.worksheet\",}",
        "{\"format\":\"mathcrab.worksheet\",\"version\":0,\"title\":\"\\ud800\"}",
        "{\"format\":\"mathcrab.worksheet\",\"version\":0,\"title\":\"\0\"}",
        "\u{FEFF}{}",
        "\u{0}\u{1}\u{7F}",
        "{\"metadata\":{\"x\":[[[[1]]]]}}",
    ] {
        assert_hostile_str(text);
    }

    const BYTE_ALPHABET: &[u8] = b"{}[]\":,0123456789.eE+-truefalsnul \t\r\n\\/ux#@$';";
    let mut state: u64 = 0x0123_4567_89AB_CDEF;
    for _ in 0..1_500 {
        let state_value = next_state(&mut state);
        let len = (state_value as usize) % 65;
        let mut input = Vec::with_capacity(len);
        for _ in 0..len {
            let value = next_state(&mut state);
            let byte = if value & 7 == 0 {
                (value >> 8) as u8
            } else {
                BYTE_ALPHABET[((value >> 8) as usize) % BYTE_ALPHABET.len()]
            };
            input.push(byte);
        }
        assert_hostile_bytes(&input);
    }

    const CHAR_ALPHABET: &[char] = &[
        '{', '}', '[', ']', '"', ':', ',', '0', '1', '.', 'e', 'E', '+', '-', 't', 'r', 'u', 'f',
        'a', 'l', 's', 'n', ' ', '\t', '\n', '\\', '/', '\0', 'é', '😀', 'Ω', '°',
    ];
    let mut char_state: u64 = 0xFEDC_BA98_7654_3210;
    for _ in 0..1_000 {
        let state_value = next_state(&mut char_state);
        let len = (state_value as usize) % 48;
        let mut input = String::new();
        for _ in 0..len {
            let value = next_state(&mut char_state);
            let index = ((value >> 8) as usize) % CHAR_ALPHABET.len();
            input.push(CHAR_ALPHABET[index]);
        }
        assert_hostile_str(&input);
    }
}
