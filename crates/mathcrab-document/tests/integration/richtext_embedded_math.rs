//! WP-38 rich text document model and inline embedded math tests.
//!
//! Covers the backward-compatible `.mcrab` v0 plain-text contract, rich text
//! round-trips (paragraph styles, runs, hyperlinks, embedded math), strict
//! validation of malformed URLs/sizes/colors/ASTs/ids, and reading-order
//! evaluation where inline math reads upstream variables, updates on recalc,
//! and exposes definitions to downstream regions.

use mathcrab_core::{BinOp, Environment, Expr, FormatOptions, Statement, format_value};
use mathcrab_document::mcrab::{MAX_AST_DEPTH, McrabError, from_mcrab_str, to_mcrab_string};
use mathcrab_document::{
    Area, InlineNode, ListKind, MAX_FONT_FAMILY_BYTES, MAX_FONT_SIZE_PT, MAX_HYPERLINK_URL_BYTES,
    MAX_INDENT_LEVEL, MAX_RICH_TEXT_HYPERLINK_RUNS, NamedTextStyle, Paragraph, ParagraphStyle,
    Position, ReadingOrderItem, Region, RegionKind, RichTextDocument, TextAlignment, TextRun,
    TextRunStyle, TextScript, Worksheet,
};
use serde_json::{Value as JsonValue, json};

fn parse_doc(value: &JsonValue) -> Result<Worksheet, McrabError> {
    from_mcrab_str(&serde_json::to_string(value).expect("serialize test document"))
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

fn expect_unsupported(error: McrabError, expected_path: &str) -> McrabError {
    match error {
        McrabError::UnsupportedFeature { ref path, .. } => {
            assert_eq!(path, expected_path, "unexpected error: {error}");
        }
        other => panic!("expected UnsupportedFeature at {expected_path}, got {other:?}"),
    }
    error
}

fn assert_round_trip(worksheet: &Worksheet) -> String {
    let canonical = to_mcrab_string(worksheet).expect("serialize canonical");
    assert!(canonical.ends_with('\n'));
    assert!(!canonical.ends_with("\n\n"));
    assert!(!canonical.contains('\r'));
    let loaded = from_mcrab_str(&canonical).expect("load canonical");
    assert_eq!(&loaded, worksheet, "semantic round-trip mismatch");
    let rewritten = to_mcrab_string(&loaded).expect("reserialize canonical");
    assert_eq!(rewritten, canonical, "byte idempotence mismatch");
    canonical
}

fn rich_document_json(rich_text: JsonValue) -> JsonValue {
    json!({
        "format": "mathcrab.worksheet",
        "version": 0,
        "title": "",
        "pages": [{"width": 612.0, "height": 792.0}],
        "regions": [{
            "id": 0,
            "page": 0,
            "position": {"x": 0.0, "y": 0.0},
            "kind": "rich_text",
            "rich_text": rich_text
        }],
        "settings": {"unit_system": "si", "show_units": true, "precision": 4}
    })
}

fn single_run_json(style: JsonValue) -> JsonValue {
    rich_document_json(json!({
        "paragraphs": [{
            "inlines": [{
                "kind": "run",
                "text": "hello",
                "style": style
            }]
        }]
    }))
}

fn num(value: f64) -> Expr {
    Expr::Number(value)
}

fn ident(name: &str) -> Expr {
    Expr::Ident(name.to_string())
}

fn binary(op: BinOp, lhs: Expr, rhs: Expr) -> Expr {
    Expr::Binary {
        op,
        lhs: Box::new(lhs),
        rhs: Box::new(rhs),
    }
}

// ---------------------------------------------------------------------------
// Backwards compatibility with `.mcrab` v0 plain text
// ---------------------------------------------------------------------------

#[test]
fn plain_text_v0_canonical_output_is_byte_identical() {
    let mut worksheet = Worksheet::new("");
    worksheet.add(
        Position { x: 1.0, y: 2.0 },
        RegionKind::Text("  plain\n\"text\" 😀  ".into()),
    );
    let expected = r#"{
  "format": "mathcrab.worksheet",
  "version": 0,
  "title": "",
  "pages": [
    {
      "width": 612.0,
      "height": 792.0
    }
  ],
  "regions": [
    {
      "id": 0,
      "page": 0,
      "position": {
        "x": 1.0,
        "y": 2.0
      },
      "kind": "text",
      "text": "  plain\n\"text\" 😀  "
    }
  ],
  "settings": {
    "unit_system": "si",
    "show_units": true,
    "precision": 4
  }
}
"#;
    assert_eq!(to_mcrab_string(&worksheet).unwrap(), expected);

    let loaded = from_mcrab_str(expected).unwrap();
    assert_eq!(loaded, worksheet);
    match &loaded.region(0).unwrap().kind {
        RegionKind::Text(text) => assert_eq!(text, "  plain\n\"text\" 😀  "),
        other => panic!("expected plain text region, got {other:?}"),
    }
}

#[test]
fn plain_text_kind_still_rejects_rich_text_fields() {
    let value = json!({
        "format": "mathcrab.worksheet",
        "version": 0,
        "title": "",
        "pages": [{"width": 612.0, "height": 792.0}],
        "regions": [{
            "id": 0,
            "page": 0,
            "position": {"x": 0.0, "y": 0.0},
            "kind": "text",
            "text": "plain",
            "rich_text": {"paragraphs": []}
        }],
        "settings": {"unit_system": "si", "show_units": true, "precision": 4}
    });
    let error = parse_doc(&value).unwrap_err();
    expect_validation(error, "regions[0].rich_text");
}

#[test]
fn plain_text_converts_losslessly_to_rich_text_document() {
    for text in [
        "",
        "plain",
        "first\nsecond",
        "trailing newline\n",
        "\n\n",
        "  leading and trailing \r\nsecond line \u{0000} 😀",
    ] {
        let document = RichTextDocument::from_plain_text(text);
        assert_eq!(document.plain_text(), text);
        let mut worksheet = Worksheet::new("conversion");
        let id = worksheet.add(
            Position::default(),
            RegionKind::RichText(RichTextDocument::from(text)),
        );
        let canonical = assert_round_trip(&worksheet);
        let loaded = from_mcrab_str(&canonical).unwrap();
        match &loaded.region(id).unwrap().kind {
            RegionKind::RichText(loaded_document) => {
                assert_eq!(loaded_document.plain_text(), text);
                assert_eq!(loaded_document, &document);
            }
            other => panic!("expected rich text region, got {other:?}"),
        }
    }
}

// ---------------------------------------------------------------------------
// Rich text round-trip and canonical schema
// ---------------------------------------------------------------------------

fn rich_worksheet() -> (Worksheet, u64) {
    let mut worksheet = Worksheet::new("WP-38 rich text");
    worksheet.add(
        Position { x: 0.0, y: 0.0 },
        RegionKind::Text("  plain text\nsecond line  ".into()),
    );

    let styled = TextRunStyle {
        font_family: Some("Tahoma".into()),
        font_size: Some(11.5),
        bold: true,
        italic: true,
        underline: true,
        strikethrough: true,
        script: TextScript::Subscript,
        color: Some("#FF112233".into()),
        highlight: Some("#0f0".into()),
    };
    let document = RichTextDocument::new(vec![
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
                InlineNode::run("Bold ", styled.clone()),
                InlineNode::embedded_math(
                    101,
                    Statement::Define {
                        name: "SF".into(),
                        expr: num(2.45),
                    },
                ),
                InlineNode::plain_run(" "),
                InlineNode::run(
                    "superscript",
                    TextRunStyle {
                        script: TextScript::Superscript,
                        font_family: Some("Consolas".into()),
                        font_size: Some(9.0),
                        ..TextRunStyle::default()
                    },
                ),
            ],
        ),
        Paragraph::new(
            ParagraphStyle {
                alignment: TextAlignment::Justify,
                list_kind: ListKind::Numbered,
                indent_level: 1,
                style_name: NamedTextStyle::Title,
                left_indent_pt: 0.0,
                text_indent_pt: 0.0,
            },
            vec![
                InlineNode::plain_run("See "),
                InlineNode::hyperlink(
                    "https://example.com/docs?a=1#top",
                    vec![
                        TextRun::new(
                            "the docs",
                            TextRunStyle {
                                underline: true,
                                color: Some("#0000FF".into()),
                                ..TextRunStyle::default()
                            },
                        ),
                        TextRun::plain(" (PDF)"),
                    ],
                ),
                InlineNode::embedded_math(
                    102,
                    Statement::Evaluate(binary(BinOp::Mul, ident("SF"), num(2.0))),
                ),
            ],
        ),
        Paragraph::new(
            ParagraphStyle {
                alignment: TextAlignment::Right,
                list_kind: ListKind::None,
                indent_level: 0,
                style_name: NamedTextStyle::Heading3,
                left_indent_pt: 0.0,
                text_indent_pt: 0.0,
            },
            vec![],
        ),
        Paragraph::default(),
    ]);
    let id = worksheet.add(
        Position { x: 40.0, y: 60.0 },
        RegionKind::RichText(document),
    );
    worksheet.region_mut(id).unwrap().disable_calc = true;
    (worksheet, id)
}

#[test]
fn rich_text_round_trips_and_omits_default_style_fields() {
    let (worksheet, rich_id) = rich_worksheet();
    let canonical = assert_round_trip(&worksheet);

    assert!(
        canonical.contains("\"kind\": \"text\",\n      \"text\": \"  plain text\\nsecond line  \"")
    );
    assert!(canonical.contains("\"kind\": \"rich_text\""));
    assert!(canonical.contains("\"rich_text\": {"));
    assert!(canonical.contains("\"paragraphs\": ["));
    assert!(canonical.contains("\"alignment\": \"center\""));
    assert!(canonical.contains("\"list_kind\": \"bullet\""));
    assert!(canonical.contains("\"indent_level\": 2"));
    assert!(canonical.contains("\"style_name\": \"heading1\""));
    assert!(canonical.contains("\"bold\": true"));
    assert!(canonical.contains("\"italic\": true"));
    assert!(canonical.contains("\"underline\": true"));
    assert!(canonical.contains("\"strikethrough\": true"));
    assert!(canonical.contains("\"script\": \"subscript\""));
    assert!(canonical.contains("\"font_family\": \"Tahoma\""));
    assert!(canonical.contains("\"font_size\": 11.5"));
    assert!(canonical.contains("\"color\": \"#FF112233\""));
    assert!(canonical.contains("\"highlight\": \"#0f0\""));
    assert!(canonical.contains("\"kind\": \"hyperlink\""));
    assert!(canonical.contains("\"url\": \"https://example.com/docs?a=1#top\""));
    assert!(canonical.contains("\"kind\": \"embedded_math\""));
    assert!(canonical.contains("\"id\": 101"));
    assert!(!canonical.contains("\"bold\": false"));
    assert!(!canonical.contains("\"script\": \"normal\""));
    assert!(!canonical.contains("\"alignment\": \"left\""));
    assert!(!canonical.contains("\"list_kind\": \"none\""));
    assert!(!canonical.contains("\"style_name\": \"normal\""));
    // The final two default paragraphs omit their default `style` objects.
    let parsed: JsonValue = serde_json::from_str(&canonical).unwrap();
    let paragraphs = parsed["regions"][1]["rich_text"]["paragraphs"]
        .as_array()
        .unwrap();
    assert_eq!(paragraphs.len(), 4);
    assert!(paragraphs[3].get("style").is_none());
    assert_eq!(paragraphs[3]["inlines"], json!([]));

    let loaded = from_mcrab_str(&canonical).unwrap();
    match &loaded.region(rich_id).unwrap().kind {
        RegionKind::RichText(document) => {
            assert_eq!(document.paragraphs.len(), 4);
            assert_eq!(
                document.paragraphs[0].style.style_name,
                NamedTextStyle::Heading1
            );
            assert!(!document.paragraphs[0].inlines[0].is_embedded_math());
            assert_eq!(document.embedded_math().count(), 2);
            assert_eq!(
                document.paragraphs[1].inlines[1],
                InlineNode::hyperlink(
                    "https://example.com/docs?a=1#top",
                    vec![
                        TextRun::new(
                            "the docs",
                            TextRunStyle {
                                underline: true,
                                color: Some("#0000FF".into()),
                                ..TextRunStyle::default()
                            },
                        ),
                        TextRun::plain(" (PDF)"),
                    ],
                )
            );
        }
        other => panic!("expected rich text region, got {other:?}"),
    }
}

#[test]
fn minimal_rich_text_accepts_defaults_and_canonicalizes_omitted_styles() {
    let value = rich_document_json(json!({
        "paragraphs": [{
            "inlines": [
                {"kind": "run", "text": "plain"},
                {
                    "kind": "hyperlink",
                    "url": "#section",
                    "runs": [{"text": "jump"}]
                },
                {
                    "kind": "embedded_math",
                    "id": 7,
                    "statement": {"kind": "evaluate", "expr": {"kind": "number", "value": 1.0}}
                }
            ]
        }]
    }));
    let worksheet = parse_doc(&value).unwrap();
    let document = match &worksheet.region(0).unwrap().kind {
        RegionKind::RichText(document) => document.clone(),
        other => panic!("expected rich text region, got {other:?}"),
    };
    assert_eq!(document.paragraphs[0].style, ParagraphStyle::default());
    assert_eq!(
        document.paragraphs[0].inlines[0],
        InlineNode::plain_run("plain")
    );
    assert_eq!(
        document.paragraphs[0].inlines[1],
        InlineNode::hyperlink("#section", vec![TextRun::plain("jump")])
    );

    let canonical = to_mcrab_string(&worksheet).unwrap();
    assert!(!canonical.contains("\"style\""));
    assert_eq!(from_mcrab_str(&canonical).unwrap(), worksheet);
}

// ---------------------------------------------------------------------------
// Strict validation: URLs, sizes, colors, paragraph tokens, ASTs, ids
// ---------------------------------------------------------------------------

#[test]
fn rejects_malformed_hyperlink_urls_and_accepts_valid_ones() {
    let path = "regions[0].rich_text.paragraphs[0].inlines[0].url";
    for url in [
        "",
        "javascript:alert(1)",
        "http://",
        "https:/example.com",
        "mailto:",
        "#",
        "not a url",
        "://missing-scheme",
        "https://example.com/%zz",
        "https://example.com/a b",
    ] {
        let value = rich_document_json(json!({
            "paragraphs": [{
                "inlines": [{
                    "kind": "hyperlink",
                    "url": url,
                    "runs": [{"text": "link"}]
                }]
            }]
        }));
        let error = parse_doc(&value).unwrap_err();
        expect_validation(error, path);
    }

    for url in [
        "https://example.com/path?q=1#frag",
        "http://localhost:8000",
        "ftp://ftp.example.com/file.bin",
        "mailto:user@example.com",
        "#section-2",
        "../notes/spec.pdf",
        "file:///tmp/a.pdf",
        "C:/Users/example/spec.pdf",
    ] {
        let value = rich_document_json(json!({
            "paragraphs": [{
                "inlines": [{
                    "kind": "hyperlink",
                    "url": url,
                    "runs": [{"text": "link"}]
                }]
            }]
        }));
        let worksheet = parse_doc(&value).unwrap_or_else(|error| panic!("{url:?}: {error}"));
        assert!(matches!(
            &worksheet.region(0).unwrap().kind,
            RegionKind::RichText(_)
        ));
    }

    let too_long = format!(
        "https://example.com/{}",
        "a".repeat(MAX_HYPERLINK_URL_BYTES)
    );
    let value = rich_document_json(json!({
        "paragraphs": [{
            "inlines": [{
                "kind": "hyperlink",
                "url": too_long,
                "runs": [{"text": "link"}]
            }]
        }]
    }));
    let error = parse_doc(&value).unwrap_err();
    expect_validation(error, path);
}

#[test]
fn rejects_malformed_font_sizes_and_colors() {
    let size_path = "regions[0].rich_text.paragraphs[0].inlines[0].style.font_size";
    for bad_size in [
        json!(0.0),
        json!(-1.0),
        json!(MAX_FONT_SIZE_PT + 0.25),
        json!(1e9),
        json!("12"),
    ] {
        let error = parse_doc(&single_run_json(json!({"font_size": bad_size}))).unwrap_err();
        expect_validation(error, size_path);
    }
    for good_size in [json!(0.5), json!(11.0), json!(MAX_FONT_SIZE_PT)] {
        parse_doc(&single_run_json(json!({"font_size": good_size})))
            .unwrap_or_else(|error| panic!("{good_size}: {error}"));
    }

    for bad_color in ["red", "#12", "#12345", "#gggggg", ""] {
        let path = "regions[0].rich_text.paragraphs[0].inlines[0].style.color";
        let error = parse_doc(&single_run_json(json!({"color": bad_color}))).unwrap_err();
        expect_validation(error, path);

        let path = "regions[0].rich_text.paragraphs[0].inlines[0].style.highlight";
        let error = parse_doc(&single_run_json(json!({"highlight": bad_color}))).unwrap_err();
        expect_validation(error, path);
    }
    for good_color in ["#abc", "#ABCDEF", "#00ff00ff"] {
        parse_doc(&single_run_json(
            json!({"color": good_color, "highlight": good_color}),
        ))
        .unwrap_or_else(|error| panic!("{good_color}: {error}"));
    }
}

#[test]
fn rejects_malformed_font_family_and_paragraph_tokens() {
    let family_path = "regions[0].rich_text.paragraphs[0].inlines[0].style.font_family";
    for bad_family in [
        json!(""),
        json!("   "),
        json!("\u{0001}Tahoma"),
        json!("a".repeat(MAX_FONT_FAMILY_BYTES + 1)),
    ] {
        let error = parse_doc(&single_run_json(json!({"font_family": bad_family}))).unwrap_err();
        expect_validation(error, family_path);
    }

    let style_path = "regions[0].rich_text.paragraphs[0].style";
    let bad_tokens = [
        (
            json!({"alignment": "middle"}),
            format!("{style_path}.alignment"),
        ),
        (
            json!({"list_kind": "roman"}),
            format!("{style_path}.list_kind"),
        ),
        (
            json!({"style_name": "heading4"}),
            format!("{style_path}.style_name"),
        ),
        (
            json!({"indent_level": MAX_INDENT_LEVEL + 1}),
            format!("{style_path}.indent_level"),
        ),
        (
            json!({"indent_level": -1}),
            format!("{style_path}.indent_level"),
        ),
        (
            json!({"indent_level": "two"}),
            format!("{style_path}.indent_level"),
        ),
    ];
    for (style, path) in bad_tokens {
        let value = rich_document_json(json!({
            "paragraphs": [{
                "style": style,
                "inlines": []
            }]
        }));
        let error = parse_doc(&value).unwrap_err();
        expect_validation(error, &path);
    }

    let value = rich_document_json(json!({
        "paragraphs": [{
            "style": {
                "alignment": "justify",
                "list_kind": "numbered",
                "indent_level": MAX_INDENT_LEVEL,
                "style_name": "heading2"
            },
            "inlines": []
        }]
    }));
    let worksheet = parse_doc(&value).unwrap();
    match &worksheet.region(0).unwrap().kind {
        RegionKind::RichText(document) => {
            assert_eq!(
                document.paragraphs[0].style,
                ParagraphStyle {
                    alignment: TextAlignment::Justify,
                    list_kind: ListKind::Numbered,
                    indent_level: MAX_INDENT_LEVEL,
                    style_name: NamedTextStyle::Heading2,
                    left_indent_pt: 0.0,
                    text_indent_pt: 0.0,
                }
            );
        }
        other => panic!("expected rich text region, got {other:?}"),
    }

    let error = parse_doc(&single_run_json(json!({"script": "baseline"}))).unwrap_err();
    expect_validation(
        error,
        "regions[0].rich_text.paragraphs[0].inlines[0].style.script",
    );
}

#[test]
fn rejects_missing_unknown_and_malformed_rich_text_fields() {
    let error = parse_doc(&rich_document_json(json!({}))).unwrap_err();
    expect_validation(error, "regions[0].rich_text.paragraphs");

    let value = rich_document_json(json!({
        "paragraphs": [{
            "style": {"unknown": true},
            "inlines": []
        }]
    }));
    let error = parse_doc(&value).unwrap_err();
    expect_validation(error, "regions[0].rich_text.paragraphs[0].style.unknown");

    let value = rich_document_json(json!({
        "paragraphs": [{}]
    }));
    let error = parse_doc(&value).unwrap_err();
    expect_validation(error, "regions[0].rich_text.paragraphs[0].inlines");

    let value = rich_document_json(json!({
        "paragraphs": [{
            "inlines": [{"kind": "bogus"}]
        }]
    }));
    let error = parse_doc(&value).unwrap_err();
    expect_unsupported(error, "regions[0].rich_text.paragraphs[0].inlines[0].kind");

    let value = rich_document_json(json!({
        "paragraphs": [{
            "inlines": [{"kind": "hyperlink", "url": "https://example.com", "runs": []}]
        }]
    }));
    let error = parse_doc(&value).unwrap_err();
    expect_validation(error, "regions[0].rich_text.paragraphs[0].inlines[0].runs");

    let many_runs: Vec<JsonValue> = (0..=MAX_RICH_TEXT_HYPERLINK_RUNS)
        .map(|_| json!({"text": "x"}))
        .collect();
    let value = rich_document_json(json!({
        "paragraphs": [{
            "inlines": [{
                "kind": "hyperlink",
                "url": "https://example.com",
                "runs": many_runs
            }]
        }]
    }));
    let error = parse_doc(&value).unwrap_err();
    expect_validation(error, "regions[0].rich_text.paragraphs[0].inlines[0].runs");

    let value = rich_document_json(json!({
        "paragraphs": [{
            "inlines": [{"kind": "run"}]
        }]
    }));
    let error = parse_doc(&value).unwrap_err();
    expect_validation(error, "regions[0].rich_text.paragraphs[0].inlines[0].text");

    let value = rich_document_json(json!({
        "paragraphs": [{
            "inlines": [{"kind": "run", "text": "hello", "extra": 1}]
        }]
    }));
    let error = parse_doc(&value).unwrap_err();
    expect_validation(error, "regions[0].rich_text.paragraphs[0].inlines[0].extra");
}

#[test]
fn rejects_malformed_or_oversized_embedded_math_ast() {
    let value = rich_document_json(json!({
        "paragraphs": [{
            "inlines": [{
                "kind": "embedded_math",
                "id": 1,
                "statement": {"kind": "bogus"}
            }]
        }]
    }));
    let error = parse_doc(&value).unwrap_err();
    expect_unsupported(
        error,
        "regions[0].rich_text.paragraphs[0].inlines[0].statement.kind",
    );

    let value = rich_document_json(json!({
        "paragraphs": [{
            "inlines": [{
                "kind": "embedded_math",
                "id": 1,
                "statement": {"kind": "define", "name": "SF"}
            }]
        }]
    }));
    let error = parse_doc(&value).unwrap_err();
    expect_validation(
        error,
        "regions[0].rich_text.paragraphs[0].inlines[0].statement.expr",
    );

    let value = rich_document_json(json!({
        "paragraphs": [{
            "inlines": [{
                "kind": "embedded_math",
                "id": 1,
                "statement": {
                    "kind": "define",
                    "name": "1bad",
                    "expr": {"kind": "number", "value": 1.0}
                }
            }]
        }]
    }));
    let error = parse_doc(&value).unwrap_err();
    expect_validation(
        error,
        "regions[0].rich_text.paragraphs[0].inlines[0].statement.name",
    );

    // Excessive AST depth is rejected when embedded in rich text as well.
    let mut expr = json!({"kind": "number", "value": 1.0});
    for _ in 0..MAX_AST_DEPTH {
        expr = json!({"kind": "neg", "operand": expr});
    }
    let value = rich_document_json(json!({
        "paragraphs": [{
            "inlines": [{
                "kind": "embedded_math",
                "id": 1,
                "statement": {"kind": "evaluate", "expr": expr}
            }]
        }]
    }));
    let error = parse_doc(&value).unwrap_err();
    match error {
        McrabError::InvalidJson(_) | McrabError::Validation { .. } => {}
        other => panic!("expected depth rejection, got {other:?}"),
    }
}

fn embedded_region_json(id: u64, page: u64, x: f64, y: f64, embedded_ids: &[u64]) -> JsonValue {
    let inlines: Vec<JsonValue> = embedded_ids
        .iter()
        .map(|embedded_id| {
            json!({
                "kind": "embedded_math",
                "id": embedded_id,
                "statement": {
                    "kind": "evaluate",
                    "expr": {"kind": "number", "value": 1.0}
                }
            })
        })
        .collect();
    json!({
        "id": id,
        "page": page,
        "position": {"x": x, "y": y},
        "kind": "rich_text",
        "rich_text": {"paragraphs": [{"inlines": inlines}]}
    })
}

#[test]
fn rejects_duplicate_embedded_ids_across_regions_and_region_id_collisions() {
    // Two rich text regions reusing embedded math id 7.
    let duplicate = json!({
        "format": "mathcrab.worksheet",
        "version": 0,
        "title": "",
        "pages": [{"width": 612.0, "height": 792.0}],
        "regions": [
            embedded_region_json(0, 0, 0.0, 0.0, &[7]),
            embedded_region_json(1, 0, 0.0, 20.0, &[7])
        ],
        "settings": {"unit_system": "si", "show_units": true, "precision": 4}
    });
    let error = parse_doc(&duplicate).unwrap_err();
    expect_validation(error, "regions[1].rich_text.paragraphs[0].inlines[0].id");

    // Embedded math id colliding with an earlier top-level region id.
    let collision_with_region = json!({
        "format": "mathcrab.worksheet",
        "version": 0,
        "title": "",
        "pages": [{"width": 612.0, "height": 792.0}],
        "regions": [
            {
                "id": 0,
                "page": 0,
                "position": {"x": 0.0, "y": 0.0},
                "kind": "math",
                "statement": {"kind": "evaluate", "expr": {"kind": "number", "value": 1.0}}
            },
            embedded_region_json(1, 0, 0.0, 20.0, &[0])
        ],
        "settings": {"unit_system": "si", "show_units": true, "precision": 4}
    });
    let error = parse_doc(&collision_with_region).unwrap_err();
    expect_validation(error, "regions[1].rich_text.paragraphs[0].inlines[0].id");

    // A later top-level region id colliding with an earlier embedded math id.
    let collision_with_embedded = json!({
        "format": "mathcrab.worksheet",
        "version": 0,
        "title": "",
        "pages": [{"width": 612.0, "height": 792.0}],
        "regions": [
            embedded_region_json(0, 0, 0.0, 0.0, &[1]),
            {
                "id": 1,
                "page": 0,
                "position": {"x": 0.0, "y": 20.0},
                "kind": "math",
                "statement": {"kind": "evaluate", "expr": {"kind": "number", "value": 1.0}}
            }
        ],
        "settings": {"unit_system": "si", "show_units": true, "precision": 4}
    });
    let error = parse_doc(&collision_with_embedded).unwrap_err();
    expect_validation(error, "regions[1].id");

    // Model serialization enforces the same worksheet-wide uniqueness.
    let mut duplicate_model = Worksheet::new("duplicate across regions");
    for embedded_id in [5, 5] {
        let document = RichTextDocument::new(vec![Paragraph::new(
            ParagraphStyle::default(),
            vec![InlineNode::embedded_math(
                embedded_id,
                Statement::Evaluate(num(1.0)),
            )],
        )]);
        duplicate_model.add(Position::default(), RegionKind::RichText(document));
    }
    let error = to_mcrab_string(&duplicate_model).unwrap_err();
    expect_validation(error, "regions[1].rich_text.paragraphs[0].inlines[0].id");

    let mut collision_model = Worksheet::new("region collision");
    collision_model.add(
        Position::default(),
        RegionKind::Math(Statement::Evaluate(num(1.0))),
    );
    let colliding_document = RichTextDocument::new(vec![Paragraph::new(
        ParagraphStyle::default(),
        vec![InlineNode::embedded_math(0, Statement::Evaluate(num(2.0)))],
    )]);
    collision_model.add(
        Position { x: 0.0, y: 20.0 },
        RegionKind::RichText(colliding_document),
    );
    let error = to_mcrab_string(&collision_model).unwrap_err();
    expect_validation(error, "regions[1].rich_text.paragraphs[0].inlines[0].id");
}

#[test]
fn duplicate_region_reassigns_embedded_math_ids() {
    let mut worksheet = Worksheet::new("duplicate rich text");
    let document = RichTextDocument::new(vec![Paragraph::new(
        ParagraphStyle::default(),
        vec![
            InlineNode::plain_run("value "),
            InlineNode::embedded_math(5, Statement::Evaluate(num(5.0))),
        ],
    )]);
    let original_id = worksheet.add(Position::default(), RegionKind::RichText(document));
    let copy_id = worksheet
        .duplicate_region(original_id)
        .expect("duplicate region");
    assert_eq!(copy_id, 1);
    let canonical = assert_round_trip(&worksheet);
    let loaded = from_mcrab_str(&canonical).unwrap();
    let mut embedded_ids = Vec::new();
    for region in loaded.regions() {
        if let RegionKind::RichText(document) = &region.kind {
            embedded_ids.extend(document.embedded_math().map(|embedded| embedded.id));
        }
    }
    embedded_ids.sort_unstable();
    assert_eq!(embedded_ids, vec![2, 5]);
    assert_ne!(embedded_ids[0], copy_id);
    assert_ne!(embedded_ids[0], original_id);
}

#[test]
fn rejects_invalid_and_duplicate_embedded_math_ids() {
    let mut worksheet = Worksheet::new("ids");
    let document = RichTextDocument::new(vec![Paragraph::new(
        ParagraphStyle::default(),
        vec![
            InlineNode::embedded_math(5, Statement::Evaluate(num(1.0))),
            InlineNode::embedded_math(6, Statement::Evaluate(num(2.0))),
        ],
    )]);
    worksheet.add(Position::default(), RegionKind::RichText(document));
    assert!(to_mcrab_string(&worksheet).is_ok());

    let duplicate = rich_document_json(json!({
        "paragraphs": [{
            "inlines": [
                {
                    "kind": "embedded_math",
                    "id": 5,
                    "statement": {"kind": "evaluate", "expr": {"kind": "number", "value": 1.0}}
                },
                {
                    "kind": "embedded_math",
                    "id": 5,
                    "statement": {"kind": "evaluate", "expr": {"kind": "number", "value": 2.0}}
                }
            ]
        }]
    }));
    let error = parse_doc(&duplicate).unwrap_err();
    expect_validation(error, "regions[0].rich_text.paragraphs[0].inlines[1].id");

    let duplicate_model = RichTextDocument::new(vec![Paragraph::new(
        ParagraphStyle::default(),
        vec![
            InlineNode::embedded_math(5, Statement::Evaluate(num(1.0))),
            InlineNode::embedded_math(5, Statement::Evaluate(num(2.0))),
        ],
    )]);
    let mut bad = Worksheet::new("duplicate model");
    bad.add(Position::default(), RegionKind::RichText(duplicate_model));
    let error = to_mcrab_string(&bad).unwrap_err();
    expect_validation(error, "regions[0].rich_text.paragraphs[0].inlines[1].id");

    let max_id = rich_document_json(json!({
        "paragraphs": [{
            "inlines": [{
                "kind": "embedded_math",
                "id": u64::MAX,
                "statement": {"kind": "evaluate", "expr": {"kind": "number", "value": 1.0}}
            }]
        }]
    }));
    let error = parse_doc(&max_id).unwrap_err();
    expect_validation(error, "regions[0].rich_text.paragraphs[0].inlines[0].id");
}

#[test]
fn serialization_validates_rich_text_and_embedded_ast() {
    let mut worksheet = Worksheet::new("save validation");

    let invalid_url = RichTextDocument::new(vec![Paragraph::new(
        ParagraphStyle::default(),
        vec![InlineNode::hyperlink(
            "http://",
            vec![TextRun::plain("broken")],
        )],
    )]);
    worksheet.add(Position::default(), RegionKind::RichText(invalid_url));
    let error = to_mcrab_string(&worksheet).unwrap_err();
    expect_validation(error, "regions[0].rich_text.paragraphs[0].inlines[0].url");

    let mut worksheet = Worksheet::new("save validation size");
    let invalid_size = RichTextDocument::new(vec![Paragraph::new(
        ParagraphStyle::default(),
        vec![InlineNode::run(
            "text",
            TextRunStyle {
                font_size: Some(f32::NAN),
                ..TextRunStyle::default()
            },
        )],
    )]);
    worksheet.add(Position::default(), RegionKind::RichText(invalid_size));
    let error = to_mcrab_string(&worksheet).unwrap_err();
    expect_validation(
        error,
        "regions[0].rich_text.paragraphs[0].inlines[0].style.font_size",
    );

    let mut worksheet = Worksheet::new("save validation ast");
    let invalid_ast = RichTextDocument::new(vec![Paragraph::new(
        ParagraphStyle::default(),
        vec![InlineNode::embedded_math(
            1,
            Statement::Define {
                name: "1bad".into(),
                expr: num(1.0),
            },
        )],
    )]);
    worksheet.add(Position::default(), RegionKind::RichText(invalid_ast));
    let error = to_mcrab_string(&worksheet).unwrap_err();
    expect_validation(
        error,
        "regions[0].rich_text.paragraphs[0].inlines[0].statement.name",
    );
}

// ---------------------------------------------------------------------------
// Reading order and evaluation of inline embedded math
// ---------------------------------------------------------------------------

fn evaluation_worksheet(x_value: f64) -> Worksheet {
    let mut worksheet = Worksheet::new("embedded math evaluation");

    // Upstream top-level definition: x := <x_value>.
    worksheet.add(
        Position { x: 0.0, y: 0.0 },
        RegionKind::Math(Statement::Define {
            name: "x".into(),
            expr: num(x_value),
        }),
    );

    // Rich text at y = 10 with inline math that reads x and defines y.
    let text = RichTextDocument::new(vec![
        Paragraph::new(
            ParagraphStyle::default(),
            vec![
                InlineNode::plain_run("The safety factor is "),
                InlineNode::embedded_math(
                    100,
                    Statement::Evaluate(binary(BinOp::Mul, ident("x"), num(2.0))),
                ),
                InlineNode::plain_run(" which exceeds the minimum."),
            ],
        ),
        Paragraph::new(
            ParagraphStyle::default(),
            vec![
                InlineNode::embedded_math(
                    101,
                    Statement::Define {
                        name: "y".into(),
                        expr: binary(BinOp::Add, ident("x"), num(5.0)),
                    },
                ),
                InlineNode::plain_run(" and "),
                InlineNode::embedded_math(
                    102,
                    Statement::Evaluate(binary(BinOp::Mul, ident("y"), num(3.0))),
                ),
            ],
        ),
    ]);
    worksheet.add(Position { x: 0.0, y: 10.0 }, RegionKind::RichText(text));

    // Downstream top-level region consumes the definition from the text.
    worksheet.add(
        Position { x: 0.0, y: 20.0 },
        RegionKind::Math(Statement::Evaluate(binary(
            BinOp::Add,
            ident("y"),
            ident("x"),
        ))),
    );
    worksheet.add(
        Position { x: 0.0, y: 30.0 },
        RegionKind::Text("plain notes".into()),
    );
    worksheet
}

#[test]
fn reading_order_math_interleaves_embedded_math_at_document_position() {
    let mut worksheet = evaluation_worksheet(10.0);
    // Same y as the first rich text region but further right.
    let right_text = RichTextDocument::new(vec![Paragraph::new(
        ParagraphStyle::default(),
        vec![InlineNode::embedded_math(
            300,
            Statement::Define {
                name: "z".into(),
                expr: num(1.0),
            },
        )],
    )]);
    worksheet.add(
        Position { x: 100.0, y: 10.0 },
        RegionKind::RichText(right_text),
    );
    // A second embedded math region lower on the page.
    let lower_text = RichTextDocument::new(vec![Paragraph::new(
        ParagraphStyle::default(),
        vec![InlineNode::embedded_math(
            200,
            Statement::Evaluate(binary(BinOp::Mul, ident("y"), num(4.0))),
        )],
    )]);
    worksheet.add(
        Position { x: 0.0, y: 30.0 },
        RegionKind::RichText(lower_text),
    );

    let items = worksheet.reading_order_math();
    let ids: Vec<u64> = items.iter().map(ReadingOrderItem::id).collect();
    assert_eq!(ids, vec![0, 100, 101, 102, 300, 2, 200]);

    assert!(matches!(
        &items[0],
        ReadingOrderItem::MathRegion { region, .. } if region.id == 0
    ));
    assert!(matches!(
        &items[1],
        ReadingOrderItem::EmbeddedMath {
            region,
            paragraph: 0,
            inline: 1,
            id: 100,
            ..
        } if region.id == 1
    ));
    assert_eq!(items[1].region().id, 1);
    assert_eq!(items[1].embedded_math_id(), Some(100));
    assert_eq!(items[1].paragraph(), Some(0));
    assert_eq!(items[1].inline(), Some(1));
    assert!(items[1].is_embedded_math());
    assert_eq!(items[2].paragraph(), Some(1));
    assert_eq!(items[2].inline(), Some(0));
    assert_eq!(items[3].paragraph(), Some(1));
    assert_eq!(items[3].inline(), Some(2));
    assert_eq!(items[4].embedded_math_id(), Some(300));
    assert_eq!(items[4].region().id, 4);
    assert!(matches!(
        &items[5],
        ReadingOrderItem::MathRegion { region, .. } if region.id == 2
    ));
    assert_eq!(items[6].embedded_math_id(), Some(200));
    assert_eq!(items[6].region().id, 5);

    // Plain text region at y = 30 with no math yields no items.
    assert_eq!(items.len(), 7);
    assert_eq!(items[0].embedded_math_id(), None);
    assert_eq!(items[0].paragraph(), None);
    assert_eq!(items[0].inline(), None);
    assert!(!items[0].is_embedded_math());
}

#[test]
fn evaluation_order_math_includes_rich_text_inside_containers() {
    let mut worksheet = Worksheet::new("container rich text");
    let child_id = worksheet.allocate_region_id().unwrap();
    let child = mathcrab_document::Region {
        id: child_id,
        pos: Position { x: 5.0, y: 5.0 },
        kind: RegionKind::RichText(RichTextDocument::new(vec![Paragraph::new(
            ParagraphStyle::default(),
            vec![InlineNode::embedded_math(77, Statement::Evaluate(num(7.0)))],
        )])),
        disable_calc: false,
        show_border: false,
        optimize: false,
        display_unit: None,
        result_format: None,
        math_format: mathcrab_document::MathFormat::default(),
        tag: None,
    };
    let area = mathcrab_document::Area {
        collapsed: false,
        show_border: false,
        height: 50.0,
        locked: false,
        protection_hash: None,
        children: vec![child],
    };
    let area_id = worksheet.add(Position { x: 0.0, y: 0.0 }, RegionKind::Area(area));
    assert_eq!(area_id, 1);
    worksheet.add(
        Position { x: 0.0, y: 100.0 },
        RegionKind::Math(Statement::Evaluate(num(9.0))),
    );

    assert!(
        worksheet
            .reading_order_math()
            .iter()
            .all(|item| !item.is_embedded_math())
    );
    let items = worksheet.evaluation_order_math();
    let ids: Vec<u64> = items.iter().map(ReadingOrderItem::id).collect();
    assert_eq!(ids, vec![77, 2]);
    assert_eq!(items[0].region().id, child_id);
    assert_eq!(items[0].paragraph(), Some(0));
    assert_eq!(items[0].inline(), Some(0));
}

#[test]
fn evaluation_order_math_includes_embedded_math_in_collapsed_areas() {
    let mut worksheet = Worksheet::new("collapsed area rich text");
    let child_id = worksheet.allocate_region_id().unwrap();
    let child = Region {
        id: child_id,
        pos: Position { x: 0.0, y: 5.0 },
        kind: RegionKind::RichText(RichTextDocument::new(vec![Paragraph::new(
            ParagraphStyle::default(),
            vec![
                InlineNode::plain_run("collapsed area inline "),
                InlineNode::embedded_math(77, Statement::Evaluate(num(7.0))),
            ],
        )])),
        disable_calc: false,
        show_border: false,
        optimize: false,
        display_unit: None,
        result_format: None,
        math_format: mathcrab_document::MathFormat::default(),
        tag: None,
    };
    let area = Area {
        collapsed: true,
        show_border: false,
        height: 40.0,
        locked: false,
        protection_hash: None,
        children: vec![child],
    };
    let area_id = worksheet.add(Position { x: 0.0, y: 0.0 }, RegionKind::Area(area));
    let math_id = worksheet.add(
        Position { x: 0.0, y: 100.0 },
        RegionKind::Math(Statement::Evaluate(num(9.0))),
    );

    let items = worksheet.evaluation_order_math();
    let ids: Vec<u64> = items.iter().map(ReadingOrderItem::id).collect();
    assert_eq!(ids, vec![77, math_id]);
    assert_ne!(area_id, child_id);
    assert_eq!(items[0].region().id, child_id);
    assert!(items[0].is_embedded_math());
    assert_eq!(items[0].paragraph(), Some(0));
    assert_eq!(items[0].inline(), Some(1));
    assert!(matches!(
        &items[1],
        ReadingOrderItem::MathRegion { region, .. } if region.id == math_id
    ));

    // Evaluation of the ordered stream honours the inline definition even when
    // the enclosing area is collapsed.
    let mut defined_area = Worksheet::new("collapsed area definitions");
    let child_id = defined_area.allocate_region_id().unwrap();
    let child = Region {
        id: child_id,
        pos: Position { x: 0.0, y: 5.0 },
        kind: RegionKind::RichText(RichTextDocument::new(vec![Paragraph::new(
            ParagraphStyle::default(),
            vec![InlineNode::embedded_math(
                77,
                Statement::Define {
                    name: "z".into(),
                    expr: num(4.0),
                },
            )],
        )])),
        disable_calc: false,
        show_border: false,
        optimize: false,
        display_unit: None,
        result_format: None,
        math_format: mathcrab_document::MathFormat::default(),
        tag: None,
    };
    defined_area.add(
        Position { x: 0.0, y: 0.0 },
        RegionKind::Area(Area {
            collapsed: true,
            show_border: false,
            height: 40.0,
            locked: false,
            protection_hash: None,
            children: vec![child],
        }),
    );
    defined_area.add(
        Position { x: 0.0, y: 100.0 },
        RegionKind::Math(Statement::Evaluate(binary(
            BinOp::Mul,
            ident("z"),
            num(3.0),
        ))),
    );
    let mut environment = Environment::new();
    let values: Vec<String> = defined_area
        .evaluation_order_math()
        .iter()
        .map(|item| {
            let value = environment.exec(item.statement()).unwrap();
            format_value(&value, &FormatOptions::default())
        })
        .collect();
    assert_eq!(values, vec!["4", "12"]);
}

#[test]
fn embedded_math_reads_upstream_updates_on_recalc_and_defines_downstream() {
    let mut environment = Environment::new();
    let worksheet = evaluation_worksheet(10.0);
    let items = worksheet.reading_order_math();
    let mut values = Vec::new();
    for item in &items {
        let value = environment
            .exec(item.statement())
            .unwrap_or_else(|error| panic!("item {} failed: {error}", item.id()));
        values.push((item.id(), format_value(&value, &FormatOptions::default())));
    }
    // Region 0 defines x = 10; embedded 100 evaluates x * 2 = 20;
    // embedded 101 defines y = x + 5 = 15; embedded 102 evaluates y * 3 = 45;
    // downstream region 2 evaluates y + x = 25.
    assert_eq!(values[0], (0, "10".into()));
    assert_eq!(values[1], (100, "20".into()));
    assert_eq!(values[2], (101, "15".into()));
    assert_eq!(values[3], (102, "45".into()));
    assert_eq!(values[4], (2, "25".into()));
    assert_eq!(
        environment
            .get("y")
            .map(|value| format_value(value, &FormatOptions::default()))
            .as_deref(),
        Some("15")
    );

    // Recalculate after changing the upstream region: inline math reads the
    // new value and downstream regions observe the updated definition.
    let mut recalculated = Environment::new();
    let updated = evaluation_worksheet(20.0);
    let values: Vec<(u64, String)> = updated
        .reading_order_math()
        .iter()
        .map(|item| {
            let value = recalculated.exec(item.statement()).unwrap();
            (item.id(), format_value(&value, &FormatOptions::default()))
        })
        .collect();
    assert_eq!(values[0], (0, "20".into()));
    assert_eq!(values[1], (100, "40".into()));
    assert_eq!(values[2], (101, "25".into()));
    assert_eq!(values[3], (102, "75".into()));
    assert_eq!(values[4], (2, "45".into()));
    assert_eq!(
        recalculated
            .get("y")
            .map(|value| format_value(value, &FormatOptions::default()))
            .as_deref(),
        Some("25")
    );
}
