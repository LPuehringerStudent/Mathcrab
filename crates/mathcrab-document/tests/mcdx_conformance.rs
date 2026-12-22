use std::error::Error;
use std::io::{Cursor, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use mathcrab_core::{BinOp, Environment, Expr, Statement};
use mathcrab_document::mcdx::{McdxError, read_mcdx_bytes, read_mcdx_path, read_mcdx_reader};
use mathcrab_document::mcrab::{
    from_mcrab_bytes, read_mcrab_path, to_mcrab_bytes, to_mcrab_string, write_mcrab_path,
};
use mathcrab_document::{Page, Position, RegionKind, Settings, Worksheet};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

const WORKSHEET_PART: &str = "mathcad/worksheet.xml";
const MAX_WORKSHEET_XML_BYTES: usize = 64 * 1024 * 1024;
const MAX_REGION_DEPTH: usize = 64;
const MAX_EXPR_DEPTH: usize = 256;

static TEMP_DIR_COUNTER: AtomicU64 = AtomicU64::new(0);

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(label: &str) -> Self {
        let id = TEMP_DIR_COUNTER.fetch_add(1, Ordering::Relaxed);
        let path =
            std::env::temp_dir().join(format!("mathcrab-tp07-{label}-{}-{id}", std::process::id()));
        std::fs::create_dir_all(&path).expect("create temp dir");
        Self { path }
    }

    fn path(&self) -> &std::path::Path {
        &self.path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

fn worksheet_xml(regions: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<worksheet xmlns="http://schemas.mathsoft.com/worksheet50"
           xmlns:ml="http://schemas.mathsoft.com/math50">
  <regions>{regions}</regions>
</worksheet>"#
    )
}

fn build_zip(parts: &[(&str, &[u8])], method: CompressionMethod) -> Vec<u8> {
    let mut cursor = Cursor::new(Vec::new());
    {
        let mut writer = ZipWriter::new(&mut cursor);
        let options = SimpleFileOptions::default().compression_method(method);
        for (name, data) in parts {
            writer.start_file(*name, options).expect("start zip entry");
            writer.write_all(data).expect("write zip entry");
        }
        writer.finish().expect("finish zip");
    }
    cursor.into_inner()
}

fn mcdx_with_xml(xml: &str) -> Vec<u8> {
    build_zip(
        &[
            (
                "[Content_Types].xml",
                br#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"/>"#,
            ),
            (WORKSHEET_PART, xml.as_bytes()),
        ],
        CompressionMethod::Deflated,
    )
}

fn eval_worksheet_values(ws: &Worksheet) -> Vec<f64> {
    let mut env = Environment::new();
    let mut results = Vec::new();
    for region in ws.in_reading_order() {
        if let RegionKind::Math(stmt) = &region.kind {
            let val = env
                .exec(stmt)
                .expect("math statement should evaluate")
                .as_quantity()
                .expect("expected scalar quantity")
                .value;
            results.push(val);
        }
    }
    results
}

fn assert_close(actual: f64, expected: f64, context: &str) {
    let scale = expected.abs().max(1.0);
    let diff = (actual - expected).abs();
    assert!(
        diff <= 1e-12 * scale,
        "{context}: expected {expected:?}, got {actual:?} (diff={diff:?})"
    );
}

// ---------------------------------------------------------------------------
// 1. Worksheet part resolution & namespace tolerance
// ---------------------------------------------------------------------------

#[test]
fn part_resolution_handles_leading_slashes_backslashes_stored_and_extra_parts() {
    let xml =
        worksheet_xml(r#"<region top="15" left="25"><math><ml:real>42</ml:real></math></region>"#);

    let variants = [
        ("///mathcad/worksheet.xml", CompressionMethod::Deflated),
        (r"mathcad\worksheet.xml", CompressionMethod::Deflated),
        (r"\mathcad\worksheet.xml", CompressionMethod::Deflated),
        (r"\\mathcad\worksheet.xml", CompressionMethod::Stored),
        ("mathcad/worksheet.xml", CompressionMethod::Stored),
    ];

    for (part_name, method) in variants {
        let archive = build_zip(
            &[
                ("[Content_Types].xml", b"<Types/>"),
                ("_rels/.rels", b"<Relationships/>"),
                ("docProps/core.xml", b"<coreProperties/>"),
                ("mathcad/header.xml", b"<header/>"),
                (part_name, xml.as_bytes()),
                ("mathcad/result.xml", b"<results/>"),
            ],
            method,
        );
        let ws = read_mcdx_bytes(&archive)
            .unwrap_or_else(|err| panic!("part '{part_name}' ({method:?}) failed: {err}"));
        assert_eq!(ws.regions().len(), 1, "part '{part_name}'");
        assert_eq!(ws.regions()[0].pos, Position { x: 90.75, y: 83.25 });
        assert_eq!(
            ws.regions()[0].kind,
            RegionKind::Math(Statement::Evaluate(Expr::Number(42.0)))
        );
    }
}

#[test]
fn part_resolution_rejects_empty_archive_and_non_matching_part_paths() {
    let empty_zip = build_zip(&[], CompressionMethod::Deflated);
    match read_mcdx_bytes(&empty_zip).unwrap_err() {
        McdxError::MissingPart(part) => assert_eq!(part, WORKSHEET_PART),
        other => panic!("expected MissingPart for empty archive, got {other:?}"),
    }

    let xml = worksheet_xml("");
    let wrong_paths = [
        "worksheet.xml",
        "Mathcad/worksheet.xml",
        "MATHCAD/WORKSHEET.XML",
        "mathcad/Worksheet.xml",
        "other/mathcad/worksheet.xml",
        "mathcad/worksheet.xml.bak",
        "mathcad/worksheet.xml/extra",
    ];

    for path in wrong_paths {
        let archive = build_zip(&[(path, xml.as_bytes())], CompressionMethod::Deflated);
        match read_mcdx_bytes(&archive).unwrap_err() {
            McdxError::MissingPart(part) => {
                assert_eq!(part, WORKSHEET_PART, "wrong path '{path}'");
            }
            other => panic!("expected MissingPart for '{path}', got {other:?}"),
        }
    }

    // Directory entry named `mathcad/worksheet.xml/` must not satisfy the file lookup.
    let mut cursor = Cursor::new(Vec::new());
    {
        let mut writer = ZipWriter::new(&mut cursor);
        writer
            .add_directory("mathcad/worksheet.xml/", SimpleFileOptions::default())
            .expect("add directory");
        writer.finish().expect("finish zip");
    }
    match read_mcdx_bytes(&cursor.into_inner()).unwrap_err() {
        McdxError::MissingPart(part) => assert_eq!(part, WORKSHEET_PART),
        other => panic!("expected MissingPart for directory-only part, got {other:?}"),
    }
}

#[test]
fn namespace_tolerance_supports_unqualified_custom_prefixes_and_multiple_regions_blocks() {
    // 1. Completely unqualified XML (no namespaces at all).
    let no_ns = r#"<?xml version="1.0" encoding="UTF-8"?>
<worksheet>
  <settings/>
  <pageModel/>
  <regions>
    <region top="10" left="20">
      <math>
        <define>
          <id>k</id>
          <apply><plus/><real>2</real><real>3</real></apply>
        </define>
      </math>
    </region>
  </regions>
  <regions>
    <region top="30" left="40">
      <text><FlowDocument><Paragraph><Run>plain</Run></Paragraph></FlowDocument></text>
    </region>
  </regions>
</worksheet>"#;
    let ws = read_mcdx_bytes(&mcdx_with_xml(no_ns)).expect("unqualified XML should parse");
    assert_eq!(ws.regions().len(), 2);
    assert_eq!(ws.regions()[0].pos, Position { x: 87.0, y: 79.5 });
    assert_eq!(ws.regions()[1].pos, Position { x: 102.0, y: 94.5 });
    assert_eq!(ws.regions()[1].kind, RegionKind::Text("plain".to_string()));

    // 2. Arbitrary custom prefixes including prefixed attributes and re-declared default namespace.
    let custom_ns = r#"<?xml version="1.0" encoding="UTF-8"?>
<ws:worksheet xmlns:ws="urn:example:ws" xmlns:m="urn:example:math" xmlns:x="urn:example:xaml">
  <ws:regions>
    <ws:region ws:top="14.5" ws:left="28.25">
      <ws:math>
        <m:eval>
          <apply xmlns="urn:example:math-default">
            <mult/>
            <real m:base="16">10</real>
            <id>k</id>
          </apply>
        </m:eval>
      </ws:math>
    </ws:region>
    <ws:region ws:top="50" ws:left="60">
      <ws:text>
        <x:FlowDocument>
          <x:Paragraph><x:Run>prefixed</x:Run><x:LineBreak/><x:Run>text</x:Run></x:Paragraph>
        </x:FlowDocument>
      </ws:text>
    </ws:region>
  </ws:regions>
</ws:worksheet>"#;
    let ws = read_mcdx_bytes(&mcdx_with_xml(custom_ns)).expect("custom-prefix XML should parse");
    assert_eq!(ws.regions().len(), 2);
    assert_eq!(
        ws.regions()[0].pos,
        Position {
            x: 93.1875,
            y: 82.875
        }
    );
    assert_eq!(
        ws.regions()[0].kind,
        RegionKind::Math(Statement::Evaluate(Expr::Binary {
            op: BinOp::Mul,
            lhs: Box::new(Expr::Number(16.0)),
            rhs: Box::new(Expr::Ident("k".to_string())),
        }))
    );
    assert_eq!(
        ws.regions()[1].kind,
        RegionKind::Text("prefixed\ntext".to_string())
    );
}

// ---------------------------------------------------------------------------
// 2. Error variants, I/O, malformed archives, non-UTF-8, structural XML errors
// ---------------------------------------------------------------------------

#[test]
fn error_variants_display_and_source_contracts() {
    // Io
    let tmp = TempDir::new("missing-file");
    let missing = tmp.path().join("does-not-exist.mcdx");
    let io_err = read_mcdx_path(&missing).unwrap_err();
    assert!(matches!(io_err, McdxError::Io(_)));
    assert!(io_err.source().is_some());
    assert!(io_err.to_string().contains("i/o error"));

    // Zip
    let zip_err = read_mcdx_bytes(b"").unwrap_err();
    assert!(matches!(zip_err, McdxError::Zip(_)));
    assert!(zip_err.source().is_some());
    assert!(zip_err.to_string().contains("zip error"));

    // Xml
    let xml_err = read_mcdx_bytes(&mcdx_with_xml("")).unwrap_err();
    assert!(matches!(xml_err, McdxError::Xml(_)));
    assert!(xml_err.source().is_some());
    assert!(xml_err.to_string().contains("XML error"));

    // MissingPart
    let missing_part_err =
        read_mcdx_bytes(&build_zip(&[], CompressionMethod::Deflated)).unwrap_err();
    assert!(matches!(missing_part_err, McdxError::MissingPart(_)));
    assert!(missing_part_err.source().is_none());
    assert!(missing_part_err.to_string().contains(WORKSHEET_PART));

    // Unsupported
    let unsupported_xml = worksheet_xml("<region><math><ml:placeholder/></math></region>");
    let unsupported_err = read_mcdx_bytes(&mcdx_with_xml(&unsupported_xml)).unwrap_err();
    assert!(matches!(
        unsupported_err,
        McdxError::Unsupported { ref element } if element == "placeholder"
    ));
    assert!(unsupported_err.source().is_none());
    assert!(unsupported_err.to_string().contains("placeholder"));

    // Invalid
    let invalid_xml = "<notWorksheet><regions/></notWorksheet>";
    let invalid_err = read_mcdx_bytes(&mcdx_with_xml(invalid_xml)).unwrap_err();
    assert!(matches!(invalid_err, McdxError::Invalid(_)));
    assert!(invalid_err.source().is_none());
    assert!(invalid_err.to_string().contains("invalid mcdx worksheet"));
}

#[test]
fn truncated_corrupt_archives_and_non_utf8_xml_fail_cleanly() {
    let valid = mcdx_with_xml(&worksheet_xml(
        "<region><math><ml:real>1</ml:real></math></region>",
    ));

    // Truncated prefixes of a valid archive must return Zip errors without panicking.
    for cut in [0, 1, 4, 16, valid.len() / 2, valid.len() - 1] {
        let err = read_mcdx_bytes(&valid[..cut]).unwrap_err();
        assert!(
            matches!(err, McdxError::Zip(_)),
            "cut={cut} expected Zip error, got {err:?}"
        );
    }

    // Corrupt compressed stream bytes inside the worksheet entry.
    let xml = worksheet_xml("<region><math><ml:real>123456789</ml:real></math></region>");
    let mut stored_archive = build_zip(
        &[(WORKSHEET_PART, xml.as_bytes())],
        CompressionMethod::Stored,
    );
    if let Some(pos) = stored_archive
        .windows(b"123456789".len())
        .position(|w| w == b"123456789")
    {
        stored_archive[pos] ^= 0xFF;
    }
    let err = read_mcdx_bytes(&stored_archive).unwrap_err();
    assert!(
        matches!(
            err,
            McdxError::Io(_) | McdxError::Zip(_) | McdxError::Invalid(_)
        ),
        "expected error on corrupted CRC/payload, got {err:?}"
    );

    // Non-UTF-8 bytes in mathcad/worksheet.xml -> Invalid mentioning UTF-8.
    let invalid_utf8_payloads: &[&[u8]] = &[
        &[0xFF, 0xFE, 0x3C, 0x00],
        b"<worksheet><regions><region><text>\x80\x81</text></region></regions></worksheet>",
    ];
    for payload in invalid_utf8_payloads {
        let archive = build_zip(&[(WORKSHEET_PART, payload)], CompressionMethod::Deflated);
        let err = read_mcdx_bytes(&archive).unwrap_err();
        match err {
            McdxError::Invalid(msg) => assert!(
                msg.contains("UTF-8"),
                "expected UTF-8 diagnostic, got '{msg}'"
            ),
            other => panic!("expected Invalid for non-UTF-8 XML, got {other:?}"),
        }
    }
}

#[test]
fn empty_regions_element_produces_default_empty_worksheet() {
    let xml = worksheet_xml("");
    let ws = read_mcdx_bytes(&mcdx_with_xml(&xml)).expect("empty <regions/> should succeed");
    assert_eq!(ws.title, "");
    assert_eq!(ws.pages, vec![Page::default()]);
    assert_eq!(ws.settings, Settings::default());
    assert!(ws.metadata.is_empty());
    assert!(ws.regions().is_empty());
}

#[test]
fn structural_xml_errors_and_ignored_metadata_nodes() {
    // Ignored metadata elements alongside valid content succeed.
    let with_ignored = worksheet_xml(
        r#"
        <region top="1" left="2">
          <mc14-conversion-loss-annotations/>
          <metadata><author>synthetic</author></metadata>
          <indexes/>
          <rendering/>
          <math>
            <ml:resultFormat/>
            <ml:formattingOverride/>
            <ml:real>5</ml:real>
          </math>
        </region>
        "#,
    );
    let ws = read_mcdx_bytes(&mcdx_with_xml(&with_ignored))
        .expect("ignored metadata elements should be skipped");
    assert_eq!(ws.regions().len(), 1);
    assert_eq!(
        ws.regions()[0].kind,
        RegionKind::Math(Statement::Evaluate(Expr::Number(5.0)))
    );

    let invalid_cases = [
        (
            "wrong root element",
            "<document><regions/></document>".to_string(),
        ),
        (
            "missing <regions>",
            "<worksheet><settings/></worksheet>".to_string(),
        ),
        (
            "unexpected child inside <regions>",
            worksheet_xml("<math><ml:real>1</ml:real></math>"),
        ),
        ("empty <region>", worksheet_xml("<region/>")),
        (
            "region with only ignored metadata",
            worksheet_xml(
                "<region><metadata/><indexes/><rendering/><mc14-conversion-loss-annotations/></region>",
            ),
        ),
        ("empty <math>", worksheet_xml("<region><math/></region>")),
        (
            "math with only formatting nodes",
            worksheet_xml(
                "<region><math><ml:resultFormat/><ml:formattingOverride/></math></region>",
            ),
        ),
        (
            "math with two expressions",
            worksheet_xml("<region><math><ml:real>1</ml:real><ml:real>2</ml:real></math></region>"),
        ),
        (
            "empty <eval>",
            worksheet_xml("<region><math><ml:eval/></math></region>"),
        ),
        (
            "eval with only result/unitOverride",
            worksheet_xml(
                "<region><math><ml:eval><ml:unitOverride/><ml:result><ml:real>1</ml:real></ml:result></ml:eval></math></region>",
            ),
        ),
        (
            "eval with two expressions",
            worksheet_xml(
                "<region><math><ml:eval><ml:real>1</ml:real><ml:real>2</ml:real></ml:eval></math></region>",
            ),
        ),
        (
            "define with 0 children",
            worksheet_xml("<region><math><ml:define/></math></region>"),
        ),
        (
            "define with 1 child",
            worksheet_xml("<region><math><ml:define><ml:id>x</ml:id></ml:define></math></region>"),
        ),
        (
            "define with 3 children",
            worksheet_xml(
                "<region><math><ml:define><ml:id>x</ml:id><ml:real>1</ml:real><ml:real>2</ml:real></ml:define></math></region>",
            ),
        ),
        (
            "apply with no operator",
            worksheet_xml("<region><math><ml:apply/></math></region>"),
        ),
        (
            "empty <id>",
            worksheet_xml("<region><math><ml:id/></math></region>"),
        ),
        (
            "whitespace <id>",
            worksheet_xml("<region><math><ml:id>   \t\n </ml:id></math></region>"),
        ),
    ];

    for (label, xml) in invalid_cases {
        let err = read_mcdx_bytes(&mcdx_with_xml(&xml)).unwrap_err();
        assert!(
            matches!(err, McdxError::Invalid(_)),
            "{label}: expected Invalid, got {err:?}"
        );
    }

    // Operator arity checks for every binary and unary operator.
    for bin_op in ["plus", "minus", "mult", "div", "pow"] {
        for (arity_label, operands) in [
            ("0 operands", ""),
            ("1 operand", "<ml:real>1</ml:real>"),
            (
                "3 operands",
                "<ml:real>1</ml:real><ml:real>2</ml:real><ml:real>3</ml:real>",
            ),
        ] {
            let xml = worksheet_xml(&format!(
                "<region><math><ml:apply><ml:{bin_op}/>{operands}</ml:apply></math></region>"
            ));
            let err = read_mcdx_bytes(&mcdx_with_xml(&xml)).unwrap_err();
            assert!(
                matches!(err, McdxError::Invalid(_)),
                "binary {bin_op} with {arity_label}: expected Invalid, got {err:?}"
            );
        }
    }

    for unary_op in ["neg", "sqrt", "absval"] {
        for (arity_label, operands) in [
            ("0 operands", ""),
            ("2 operands", "<ml:real>1</ml:real><ml:real>2</ml:real>"),
        ] {
            let xml = worksheet_xml(&format!(
                "<region><math><ml:apply><ml:{unary_op}/>{operands}</ml:apply></math></region>"
            ));
            let err = read_mcdx_bytes(&mcdx_with_xml(&xml)).unwrap_err();
            assert!(
                matches!(err, McdxError::Invalid(_)),
                "unary {unary_op} with {arity_label}: expected Invalid, got {err:?}"
            );
        }
    }
}

// ---------------------------------------------------------------------------
// 3. Supported math50 subset & explicit Unsupported errors
// ---------------------------------------------------------------------------

#[test]
fn supported_math50_nodes_preserve_operand_order_id_text_and_eval_metadata_order() {
    let xml = worksheet_xml(
        r#"
        <region top="10" left="0">
          <math><ml:define><ml:id>  alpha_1  </ml:id><ml:real>10</ml:real></ml:define></math>
        </region>
        <region top="20" left="0">
          <math><ml:id>alpha<!-- split -->_1</ml:id></math>
        </region>
        <region top="30" left="0">
          <math><ml:id><![CDATA[α]]></ml:id></math>
        </region>
        <region top="40" left="0">
          <math>
            <ml:eval>
              <ml:result><ml:real>999</ml:real></ml:result>
              <ml:apply><ml:minus/><ml:id>alpha_1</ml:id><ml:real>3</ml:real></ml:apply>
              <ml:unitOverride><ml:placeholder/></ml:unitOverride>
            </ml:eval>
          </math>
        </region>
        <region top="50" left="0">
          <math><ml:apply><ml:div/><ml:real>12</ml:real><ml:real>4</ml:real></ml:apply></math>
        </region>
        <region top="60" left="0">
          <math><ml:apply><ml:pow/><ml:real>2</ml:real><ml:real>5</ml:real></ml:apply></math>
        </region>
        <region top="70" left="0">
          <math><ml:apply><ml:plus/><ml:real>3</ml:real><ml:real>4</ml:real></ml:apply></math>
        </region>
        <region top="80" left="0">
          <math><ml:apply><ml:mult/><ml:real>6</ml:real><ml:real>7</ml:real></ml:apply></math>
        </region>
        <region top="90" left="0">
          <math><ml:apply><ml:neg/><ml:real>8</ml:real></ml:apply></math>
        </region>
        <region top="100" left="0">
          <math><ml:apply><ml:sqrt/><ml:real>16</ml:real></ml:apply></math>
        </region>
        <region top="110" left="0">
          <math><ml:apply><ml:absval/><ml:real>-11</ml:real></ml:apply></math>
        </region>
        "#,
    );

    let ws =
        read_mcdx_bytes(&mcdx_with_xml(&xml)).expect("all supported math50 nodes should parse");
    let regions = ws.regions();
    assert_eq!(regions.len(), 11);

    assert_eq!(
        regions[0].kind,
        RegionKind::Math(Statement::Define {
            name: "alpha_1".to_string(),
            expr: Expr::Number(10.0),
        })
    );
    assert_eq!(
        regions[1].kind,
        RegionKind::Math(Statement::Evaluate(Expr::Ident("alpha_1".to_string())))
    );
    assert_eq!(
        regions[2].kind,
        RegionKind::Math(Statement::Evaluate(Expr::Ident("α".to_string())))
    );
    assert_eq!(
        regions[3].kind,
        RegionKind::Math(Statement::Evaluate(Expr::Binary {
            op: BinOp::Sub,
            lhs: Box::new(Expr::Ident("alpha_1".to_string())),
            rhs: Box::new(Expr::Number(3.0)),
        }))
    );
    assert_eq!(
        regions[4].kind,
        RegionKind::Math(Statement::Evaluate(Expr::Binary {
            op: BinOp::Div,
            lhs: Box::new(Expr::Number(12.0)),
            rhs: Box::new(Expr::Number(4.0)),
        }))
    );
    assert_eq!(
        regions[5].kind,
        RegionKind::Math(Statement::Evaluate(Expr::Binary {
            op: BinOp::Pow,
            lhs: Box::new(Expr::Number(2.0)),
            rhs: Box::new(Expr::Number(5.0)),
        }))
    );
    assert_eq!(
        regions[6].kind,
        RegionKind::Math(Statement::Evaluate(Expr::Binary {
            op: BinOp::Add,
            lhs: Box::new(Expr::Number(3.0)),
            rhs: Box::new(Expr::Number(4.0)),
        }))
    );
    assert_eq!(
        regions[7].kind,
        RegionKind::Math(Statement::Evaluate(Expr::Binary {
            op: BinOp::Mul,
            lhs: Box::new(Expr::Number(6.0)),
            rhs: Box::new(Expr::Number(7.0)),
        }))
    );
    assert_eq!(
        regions[8].kind,
        RegionKind::Math(Statement::Evaluate(Expr::Neg(Box::new(Expr::Number(8.0)))))
    );
    assert_eq!(
        regions[9].kind,
        RegionKind::Math(Statement::Evaluate(Expr::Call {
            name: "sqrt".to_string(),
            args: vec![Expr::Number(16.0)],
        }))
    );
    assert_eq!(
        regions[10].kind,
        RegionKind::Math(Statement::Evaluate(Expr::Call {
            name: "abs".to_string(),
            args: vec![Expr::Number(-11.0)],
        }))
    );

    // Evaluate non-commutative and unary statements (skipping undefined `α` at index 2).
    let mut env = Environment::new();
    let expected = [
        (0, 10.0),
        (1, 10.0),
        (3, 7.0),
        (4, 3.0),
        (5, 32.0),
        (6, 7.0),
        (7, 42.0),
        (8, -8.0),
        (9, 4.0),
        (10, 11.0),
    ];
    for (idx, exp) in expected {
        if let RegionKind::Math(stmt) = &regions[idx].kind {
            let val = env.exec(stmt).unwrap().as_quantity().unwrap().value;
            assert_close(val, exp, &format!("region {idx}"));
        }
    }
}

#[test]
fn parens_function_calls_and_function_definitions_map_to_ast() {
    let xml = worksheet_xml(
        r#"
        <region region-id="0" top="0" left="0">
          <math>
            <ml:define>
              <ml:id>x</ml:id>
              <ml:real>2</ml:real>
            </ml:define>
          </math>
        </region>
        <region region-id="1" top="0" left="100">
          <math>
            <ml:define>
              <ml:apply><ml:id>f</ml:id><ml:id>x</ml:id></ml:apply>
              <ml:apply>
                <ml:plus/>
                <ml:parens>
                  <ml:apply><ml:mult/><ml:id>x</ml:id><ml:real>3</ml:real></ml:apply>
                </ml:parens>
                <ml:apply><ml:id>sin</ml:id><ml:real>0</ml:real></ml:apply>
              </ml:apply>
            </ml:define>
          </math>
        </region>
        <region region-id="2" top="0" left="200">
          <math>
            <ml:apply>
              <ml:id>f</ml:id>
              <ml:real>4</ml:real>
            </ml:apply>
          </math>
        </region>
        "#,
    );
    let ws = read_mcdx_bytes(&mcdx_with_xml(&xml)).expect("supported nodes should parse");
    assert_eq!(
        ws.regions()[1].kind,
        RegionKind::Math(Statement::DefineFunction {
            name: "f".to_string(),
            params: vec!["x".to_string()],
            body: Expr::Binary {
                op: BinOp::Add,
                lhs: Box::new(Expr::Binary {
                    op: BinOp::Mul,
                    lhs: Box::new(Expr::Ident("x".to_string())),
                    rhs: Box::new(Expr::Number(3.0)),
                }),
                rhs: Box::new(Expr::Call {
                    name: "sin".to_string(),
                    args: vec![Expr::Number(0.0)],
                }),
            },
        })
    );
    assert_eq!(
        ws.regions()[2].kind,
        RegionKind::Math(Statement::Evaluate(Expr::Call {
            name: "f".to_string(),
            args: vec![Expr::Number(4.0)],
        }))
    );
    let mut env = Environment::new();
    let mut last = 0.0;
    for region in ws.in_reading_order() {
        if let RegionKind::Math(statement) = &region.kind {
            let value = env.exec(statement).expect("statement evaluates");
            if let Ok(quantity) = value.as_quantity() {
                last = quantity.value;
            }
        }
    }
    assert_close(last, 12.0, "f(4)");
}

#[test]
fn unsupported_elements_operators_function_calls_and_region_families_return_explicit_error() {
    // Unsupported expression elements
    let expr_elements = [
        "placeholder",
        "sequence",
        "indexer",
        "lambda",
        "function",
        "boundVars",
    ];
    for elem in expr_elements {
        let xml = worksheet_xml(&format!("<region><math><ml:{elem}/></math></region>"));
        match read_mcdx_bytes(&mcdx_with_xml(&xml)).unwrap_err() {
            McdxError::Unsupported { element } => assert_eq!(element, elem),
            other => panic!("expr <{elem}>: expected Unsupported, got {other:?}"),
        }
    }

    // Nested `define` inside expressions is outside the supported subset;
    // nested `eval` is unwrapped as evaluation metadata.
    let xml = worksheet_xml(
        "<region><math><ml:apply><ml:plus/><ml:define><ml:id>x</ml:id><ml:real>1</ml:real></ml:define><ml:real>2</ml:real></ml:apply></math></region>",
    );
    match read_mcdx_bytes(&mcdx_with_xml(&xml)).unwrap_err() {
        McdxError::Unsupported { element } => assert_eq!(element, "define"),
        other => panic!("nested <define>: expected Unsupported, got {other:?}"),
    }
    let xml = worksheet_xml(
        "<region><math><ml:apply><ml:plus/><ml:eval><ml:real>1</ml:real></ml:eval><ml:real>2</ml:real></ml:apply></math></region>",
    );
    let ws = read_mcdx_bytes(&mcdx_with_xml(&xml)).expect("nested eval should unwrap");
    assert_eq!(
        ws.regions()[0].kind,
        RegionKind::Math(Statement::Evaluate(Expr::Binary {
            op: BinOp::Add,
            lhs: Box::new(Expr::Number(1.0)),
            rhs: Box::new(Expr::Number(2.0)),
        }))
    );

    // Unsupported operators in <apply>
    let operators = ["sin", "cos", "tan", "ln", "exp"];
    for op in operators {
        let xml = worksheet_xml(&format!(
            "<region><math><ml:apply><ml:{op}/><ml:real>1</ml:real></ml:apply></math></region>"
        ));
        match read_mcdx_bytes(&mcdx_with_xml(&xml)).unwrap_err() {
            McdxError::Unsupported { element } => assert_eq!(element, op),
            other => panic!("operator <{op}>: expected Unsupported, got {other:?}"),
        }
    }

    // Function application in <apply> where first child is not a plain id
    // reports the offending callee element.
    let call_forms = [
        (
            "<ml:apply><ml:real>2</ml:real><ml:real>3</ml:real></ml:apply>",
            "real",
        ),
        (
            "<ml:apply><ml:apply><ml:id>f</ml:id><ml:real>1</ml:real></ml:apply><ml:real>2</ml:real></ml:apply>",
            "apply",
        ),
        (
            "<ml:apply><ml:define><ml:id>x</ml:id><ml:real>1</ml:real></ml:define><ml:real>2</ml:real></ml:apply>",
            "define",
        ),
        (
            "<ml:apply><ml:eval><ml:real>1</ml:real></ml:eval><ml:real>2</ml:real></ml:apply>",
            "eval",
        ),
    ];
    for (form, expected) in call_forms {
        let xml = worksheet_xml(&format!("<region><math>{form}</math></region>"));
        match read_mcdx_bytes(&mcdx_with_xml(&xml)).unwrap_err() {
            McdxError::Unsupported { element } => assert_eq!(element, expected, "form: {form}"),
            other => panic!("apply form '{form}': expected Unsupported({expected}), got {other:?}"),
        }
    }

    // Unsupported <define> target (real target, matrix target, and apply with a
    // non-id parameter entry).
    let define_targets = [
        ("<ml:real>1</ml:real>", "real"),
        ("<ml:matrix><ml:real>1</ml:real></ml:matrix>", "matrix"),
    ];
    for (target_xml, expected_elem) in define_targets {
        let xml = worksheet_xml(&format!(
            "<region><math><ml:define>{target_xml}<ml:real>1</ml:real></ml:define></math></region>"
        ));
        match read_mcdx_bytes(&mcdx_with_xml(&xml)).unwrap_err() {
            McdxError::Unsupported { element } => assert_eq!(element, expected_elem),
            other => panic!("define target {expected_elem}: expected Unsupported, got {other:?}"),
        }
    }

    // Unsupported proprietary controls are reported as structured warnings
    // instead of aborting the whole worksheet import.
    let mixed = worksheet_xml(
        r#"
        <region top="10" left="10"><math><ml:real>1</ml:real></math></region>
        <region region-id="99" top="20" left="10"><excelComponent/></region>
        <region region-id="100" top="30" left="10"><chartComponent/></region>
        <region region-id="101" top="40" left="10"><oleObject/></region>
        <region region-id="102" top="50" left="10"><math><ml:apply><ml:plus/><ml:ComboBoxControl rows="1" cols="1"/><ml:real>2</ml:real></ml:apply></math></region>
        "#,
    );
    let report = mathcrab_document::mcdx::read_mcdx_bytes_with_report(&mcdx_with_xml(&mixed))
        .expect("proprietary controls should not abort import");
    assert_eq!(report.worksheet.regions().len(), 1);
    assert_eq!(
        report.worksheet.regions()[0].kind,
        RegionKind::Math(Statement::Evaluate(Expr::Number(1.0)))
    );
    assert_eq!(report.warnings.len(), 4);
    assert!(
        report
            .warnings
            .iter()
            .any(|warning| warning.element == "excelComponent"
                && warning.region_id.as_deref() == Some("99"))
    );
    assert!(
        report
            .warnings
            .iter()
            .any(|warning| warning.element == "chartComponent")
    );
    assert!(
        report
            .warnings
            .iter()
            .any(|warning| warning.element == "oleObject")
    );
    assert!(
        report
            .warnings
            .iter()
            .any(|warning| warning.element == "ComboBoxControl")
    );
}

// ---------------------------------------------------------------------------
// 4. Nested region flattening order, coordinates, and missing-coordinate defaults
// ---------------------------------------------------------------------------

#[test]
fn nested_regions_flatten_in_preorder_with_fresh_ids_and_reading_order() {
    let xml = worksheet_xml(
        r#"
        <region region-id="99" top="200" left="10">
          <regions>
            <region region-id="42" top="100" left="50">
              <text>
                <FlowDocument><Paragraph><Run>outer-text</Run></Paragraph></FlowDocument>
                <regions>
                  <region region-id="42" top="30" left="40">
                    <math><ml:define><ml:id>a</ml:id><ml:real>5</ml:real></ml:define></math>
                  </region>
                </regions>
                <regions>
                  <region region-id="1" top="30" left="120">
                    <regions>
                      <region region-id="7" top="15" left="25">
                        <text><Run>deep-leaf</Run></text>
                      </region>
                    </regions>
                  </region>
                </regions>
              </text>
            </region>
            <region region-id="0" top="100" left="5">
              <text><Run>sibling-text</Run></text>
              <math><ml:apply><ml:plus/><ml:id>a</ml:id><ml:real>2</ml:real></ml:apply></math>
            </region>
          </regions>
        </region>
        "#,
    );

    let ws = read_mcdx_bytes(&mcdx_with_xml(&xml)).expect("nested regions should flatten");
    let regions = ws.regions();
    assert_eq!(regions.len(), 5);

    // Flattened order is depth-first pre-order, with fresh monotonic ids 0..5.
    let ids: Vec<u64> = regions.iter().map(|r| r.id).collect();
    assert_eq!(ids, vec![0, 1, 2, 3, 4]);

    assert_eq!(regions[0].pos, Position { x: 109.5, y: 147.0 });
    assert_eq!(regions[0].kind, RegionKind::Text("outer-text".to_string()));

    // Nested region coordinates come directly from the nested <region>, not summed with parent.
    assert_eq!(regions[1].pos, Position { x: 102.0, y: 94.5 });
    assert_eq!(
        regions[1].kind,
        RegionKind::Math(Statement::Define {
            name: "a".to_string(),
            expr: Expr::Number(5.0),
        })
    );

    assert_eq!(regions[2].pos, Position { x: 90.75, y: 83.25 });
    assert_eq!(regions[2].kind, RegionKind::Text("deep-leaf".to_string()));

    // A region with both <text> and <math> children emits both at that region's position.
    assert_eq!(regions[3].pos, Position { x: 75.75, y: 147.0 });
    assert_eq!(
        regions[3].kind,
        RegionKind::Text("sibling-text".to_string())
    );
    assert_eq!(regions[4].pos, Position { x: 75.75, y: 147.0 });
    assert_eq!(
        regions[4].kind,
        RegionKind::Math(Statement::Evaluate(Expr::Binary {
            op: BinOp::Add,
            lhs: Box::new(Expr::Ident("a".to_string())),
            rhs: Box::new(Expr::Number(2.0)),
        }))
    );

    // Reading order sorts by (y, x): (25,15)=id2, (40,30)=id1, (5,100)=id3, (5,100)=id4, (50,100)=id0.
    let reading_ids: Vec<u64> = ws.in_reading_order().iter().map(|r| r.id).collect();
    assert_eq!(reading_ids, vec![2, 1, 3, 4, 0]);
    assert_eq!(eval_worksheet_values(&ws), vec![5.0, 7.0]);
}

#[test]
fn embedded_text_regions_without_coordinates_inherit_text_region_position() {
    let xml = worksheet_xml(
        r#"
        <region region-id="0" top="80" left="120">
          <text>
            <FlowDocument>
              <Paragraph><Run>value: </Run></Paragraph>
            </FlowDocument>
            <regions>
              <region region-id="1">
                <math><ml:real>7</ml:real></math>
              </region>
            </regions>
          </text>
        </region>
        "#,
    );
    let ws = read_mcdx_bytes(&mcdx_with_xml(&xml)).expect("embedded region should flatten");
    assert_eq!(ws.regions().len(), 2);
    assert_eq!(ws.regions()[0].pos, Position { x: 162.0, y: 132.0 });
    assert_eq!(ws.regions()[1].pos, Position { x: 162.0, y: 132.0 });
    assert_eq!(
        ws.regions()[1].kind,
        RegionKind::Math(Statement::Evaluate(Expr::Number(7.0)))
    );
}

#[test]
fn region_coordinates_defaults_valid_formats_and_invalid_values() {
    let valid = worksheet_xml(
        r#"
        <region><math><ml:real>0</ml:real></math></region>
        <region left="44.5"><math><ml:real>1</ml:real></math></region>
        <region top="88.25"><math><ml:real>2</ml:real></math></region>
        <region top="-12.5" left="-3.25"><math><ml:real>3</ml:real></math></region>
        <region top="  1.5e2  " left="  2.5e-1 "><math><ml:real>4</ml:real></math></region>
        "#,
    );
    let ws = read_mcdx_bytes(&mcdx_with_xml(&valid)).expect("valid coordinates should parse");
    let positions: Vec<Position> = ws.regions().iter().map(|r| r.pos).collect();
    assert_eq!(
        positions,
        vec![
            Position { x: 72.0, y: 72.0 },
            Position {
                x: 105.375,
                y: 72.0
            },
            Position {
                x: 72.0,
                y: 138.1875
            },
            Position {
                x: 69.5625,
                y: 62.625
            },
            Position {
                x: 72.1875,
                y: 184.5
            },
        ]
    );

    let invalid_coords = [
        r#"top="" left="0""#,
        r#"top="0" left="   ""#,
        r#"top="0" left="west""#,
        r#"top="NaN" left="0""#,
        r#"top="0" left="inf""#,
        r#"top="-inf" left="0""#,
        r#"top="Infinity" left="0""#,
        r#"top="0" left="-Infinity""#,
        r#"top="1e39" left="0""#,
        r#"top="0" left="-1e39""#,
    ];
    for attrs in invalid_coords {
        let xml = worksheet_xml(&format!(
            "<region {attrs}><math><ml:real>1</ml:real></math></region>"
        ));
        let err = read_mcdx_bytes(&mcdx_with_xml(&xml)).unwrap_err();
        assert!(
            matches!(err, McdxError::Invalid(_)),
            "attrs '{attrs}': expected Invalid, got {err:?}"
        );
    }
}

// ---------------------------------------------------------------------------
// 5. Text XAML inline extraction and external XamlPackage behavior
// ---------------------------------------------------------------------------

#[test]
fn text_xaml_extracts_nested_inlines_blocks_direct_runs_entities_and_unicode() {
    let xml = worksheet_xml(
        r#"
        <region top="0" left="0">
          <text>
            <Run>direct </Run>
            <Run>run &amp; &lt;entities&gt; &#945;</Run>
          </text>
        </region>
        <region top="10" left="0">
          <text>
            <FlowDocument xmlns="http://schemas.microsoft.com/winfx/2006/xaml/presentation">
              <Paragraph>
                <Bold><Run>Bold</Run></Bold>
                <Italic><Underline><Span><Run> nested </Run></Span></Underline></Italic>
                <Hyperlink>link-text</Hyperlink>
              </Paragraph>
              <Paragraph/>
              <Section>
                <Paragraph><Run>Section line</Run><LineBreak/><LineBreak/><Run>After break</Run></Paragraph>
              </Section>
              <List>
                <ListItem><Paragraph><Run>Item 1</Run></Paragraph></ListItem>
                <ListItem><Paragraph><Run>Item 2</Run></Paragraph></ListItem>
              </List>
              <Table>
                <TableRowGroup>
                  <TableRow>
                    <TableCell><Paragraph><Run>Cell A</Run></Paragraph></TableCell>
                    <TableCell><Paragraph><Run>Cell B</Run></Paragraph></TableCell>
                  </TableRow>
                </TableRowGroup>
              </Table>
              <BlockUIContainer><Run>UI</Run></BlockUIContainer>
              <Figure><Paragraph><Run>Fig</Run></Paragraph></Figure>
              <Floater><Paragraph><Run><![CDATA[Café 日本語 🚀 "quote" \slash]]></Run></Paragraph></Floater>
            </FlowDocument>
          </text>
        </region>
        <region top="20" left="0"><text/></region>
        <region top="30" left="0"><text><FlowDocument/></text></region>
        <region top="40" left="0"><text><formatting/></text></region>
        "#,
    );

    let ws = read_mcdx_bytes(&mcdx_with_xml(&xml)).expect("XAML text should extract");
    assert_eq!(ws.regions().len(), 5);
    assert_eq!(
        ws.regions()[0].kind,
        RegionKind::Text("direct run & <entities> α".to_string())
    );
    match &ws.regions()[1].kind {
        RegionKind::RichText(document) => {
            assert_eq!(
                document.plain_text(),
                "Bold nested link-text\nSection line\nAfter break\nItem 1\nItem 2\nCell A\nCell B\nUI\nFig\nCafé 日本語 🚀 \"quote\" \\slash"
            );
            assert!(
                document
                    .paragraphs
                    .iter()
                    .flat_map(|paragraph| &paragraph.inlines)
                    .any(|inline| matches!(inline, mathcrab_document::InlineNode::Run { style, text, .. } if style.bold && text.starts_with("Bold")))
            );
        }
        other => panic!("expected rich text region, got {other:?}"),
    }
    assert_eq!(ws.regions()[2].kind, RegionKind::Text(String::new()));
    assert_eq!(ws.regions()[3].kind, RegionKind::Text(String::new()));
    assert_eq!(ws.regions()[4].kind, RegionKind::Text(String::new()));
}

#[test]
fn external_xaml_package_part_is_not_decoded_and_nested_regions_survive() {
    let xml = worksheet_xml(
        r#"
        <region top="10" left="20">
          <text item-idref="rIdText1"/>
        </region>
        <region top="30" left="40">
          <text item-idref="rIdText2">
            <regions>
              <region top="35" left="45">
                <math><ml:real>7</ml:real></math>
              </region>
            </regions>
          </text>
        </region>
        "#,
    );

    // Include synthetic *.XamlPackage binary blobs (non-UTF-8 + fake ZIP bytes) in the archive;
    // the importer must never attempt to decode them.
    let fake_xaml_package: &[u8] = &[0x50, 0x4B, 0x03, 0x04, 0xFF, 0xFE, 0x00, 0xDE, 0xAD];
    let archive = build_zip(
        &[
            ("[Content_Types].xml", b"<Types/>"),
            (WORKSHEET_PART, xml.as_bytes()),
            ("mathcad/text1.XamlPackage", fake_xaml_package),
            ("mathcad/text2.XamlPackage", fake_xaml_package),
        ],
        CompressionMethod::Deflated,
    );

    let ws = read_mcdx_bytes(&archive).expect("external XamlPackage should import cleanly");
    assert_eq!(ws.regions().len(), 3);
    assert_eq!(ws.regions()[0].pos, Position { x: 87.0, y: 79.5 });
    assert_eq!(ws.regions()[0].kind, RegionKind::Text(String::new()));
    assert_eq!(ws.regions()[1].pos, Position { x: 102.0, y: 94.5 });
    assert_eq!(ws.regions()[1].kind, RegionKind::Text(String::new()));
    assert_eq!(
        ws.regions()[2].pos,
        Position {
            x: 105.75,
            y: 98.25
        }
    );
    assert_eq!(
        ws.regions()[2].kind,
        RegionKind::Math(Statement::Evaluate(Expr::Number(7.0)))
    );
}

#[test]
fn external_xaml_package_text_decodes_and_horizontal_inline_space_is_preserved() {
    let xaml_package = |xaml: &str| -> Vec<u8> {
        let mut cursor = Cursor::new(Vec::new());
        {
            let mut writer = ZipWriter::new(&mut cursor);
            let options =
                SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
            writer
                .start_file("Xaml/Document.xaml", options)
                .expect("start xaml document");
            writer.write_all(xaml.as_bytes()).expect("write xaml");
            writer.finish().expect("finish xaml package");
        }
        cursor.into_inner()
    };

    let xml = worksheet_xml(
        r#"
        <region region-id="0" top="40" left="80">
          <text item-idref="rIdFlow1"><FlowDocument/></text>
        </region>
        <region region-id="1" top="80" left="120">
          <text>
            <FlowDocument>
              <Paragraph><Run>alpha</Run> <Run>beta</Run></Paragraph>
            </FlowDocument>
          </text>
        </region>
        "#,
    );
    let package = xaml_package(
        r#"<Section xmlns="http://schemas.microsoft.com/winfx/2006/xaml/presentation" xml:space="preserve"><Paragraph><Run style="Normal">Hello</Run> <Run>world</Run></Paragraph><Paragraph><Run>Second</Run></Paragraph></Section>"#,
    );
    let rels = b"\xEF\xBB\xBF<?xml version=\"1.0\" encoding=\"utf-8\"?><Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/flowDocument\" Target=\"/mathcad/xaml/FlowDocument0.XamlPackage\" Id=\"rIdFlow1\" /></Relationships>";
    let archive = build_zip(
        &[
            ("[Content_Types].xml", b"<Types/>"),
            (WORKSHEET_PART, xml.as_bytes()),
            ("mathcad/_rels/worksheet.xml.rels", rels.as_slice()),
            ("mathcad/xaml/FlowDocument0.XamlPackage", &package),
        ],
        CompressionMethod::Deflated,
    );
    let ws = read_mcdx_bytes(&archive).expect("external xaml package should decode");
    assert_eq!(ws.regions().len(), 2);
    assert_eq!(ws.regions()[0].pos, Position { x: 132.0, y: 102.0 });
    assert_eq!(
        ws.regions()[0].kind,
        RegionKind::Text("Hello world\nSecond".to_string())
    );
    assert_eq!(ws.regions()[1].pos, Position { x: 162.0, y: 132.0 });
    assert_eq!(
        ws.regions()[1].kind,
        RegionKind::Text("alpha beta".to_string())
    );

    // A relationship that points at a malformed package fails closed.
    let corrupt_archive = build_zip(
        &[
            ("[Content_Types].xml", b"<Types/>"),
            (WORKSHEET_PART, xml.as_bytes()),
            ("mathcad/_rels/worksheet.xml.rels", rels.as_slice()),
            (
                "mathcad/xaml/FlowDocument0.XamlPackage",
                b"\x00\xFFnot-a-zip",
            ),
        ],
        CompressionMethod::Deflated,
    );
    assert!(matches!(
        read_mcdx_bytes(&corrupt_archive).unwrap_err(),
        McdxError::Invalid(_)
    ));

    // Dangling relationship target also fails closed.
    let missing_target = build_zip(
        &[
            ("[Content_Types].xml", b"<Types/>"),
            (WORKSHEET_PART, xml.as_bytes()),
            ("mathcad/_rels/worksheet.xml.rels", rels.as_slice()),
        ],
        CompressionMethod::Deflated,
    );
    assert!(matches!(
        read_mcdx_bytes(&missing_target).unwrap_err(),
        McdxError::Invalid(_)
    ));
}

#[test]
fn region_dimensions_convert_dips_to_points_and_feed_optional_size() {
    let xml = worksheet_xml(
        r#"
        <region region-id="0" top="100" left="200" width="320" height="160">
          <math><ml:real>1</ml:real></math>
        </region>
        <region region-id="1" top="20" left="40" width="80">
          <math><ml:real>2</ml:real></math>
        </region>
        "#,
    );
    let ws = read_mcdx_bytes(&mcdx_with_xml(&xml)).expect("dimensions should map");
    assert_eq!(ws.regions()[0].pos, Position { x: 222.0, y: 147.0 });
    assert_eq!(
        ws.region_size(ws.regions()[0].id),
        Some(mathcrab_document::Size {
            width: 240.0,
            height: 120.0,
        })
    );
    assert_eq!(ws.regions()[1].pos, Position { x: 102.0, y: 87.0 });
    assert_eq!(ws.region_size(ws.regions()[1].id), None);

    for bad_size in [
        (r#"width="0" height="10""#, "non-positive"),
        (r#"width="10" height="-5""#, "non-positive"),
        (r#"width="NaN" height="10""#, "non-finite"),
        (r#"width="10" height="abc""#, "invalid"),
    ] {
        let xml = worksheet_xml(&format!(
            "<region top=\"0\" left=\"0\" {}><math><ml:real>1</ml:real></math></region>",
            bad_size.0
        ));
        let error = read_mcdx_bytes(&mcdx_with_xml(&xml)).unwrap_err();
        assert!(
            matches!(error, McdxError::Invalid(ref message) if message.contains(bad_size.1)),
            "size {bad_size:?}: unexpected error {error:?}"
        );
    }
}

// ---------------------------------------------------------------------------
// 6. Hex, binary, octal, and decimal real literals & invalid values
// ---------------------------------------------------------------------------

#[test]
fn hex_binary_octal_and_decimal_real_literals_parse_accurately() {
    let cases: &[(&str, f64)] = &[
        (r#"<ml:real base="16">ff</ml:real>"#, 255.0),
        (r#"<ml:real base="16">1a2B</ml:real>"#, 0x1a2b as f64),
        (r#"<ml:real base="16">-FF</ml:real>"#, -255.0),
        (r#"<ml:real base="16">+10</ml:real>"#, 16.0),
        (r#"<ml:real base="16">0</ml:real>"#, 0.0),
        (r#"<ml:real base="16">-0</ml:real>"#, -0.0),
        (
            r#"<ml:real base="16">  DeAdBeEf  </ml:real>"#,
            0xdead_beef_u64 as f64,
        ),
        (
            r#"<ml:real base="16">FFFFFFFFFFFFFFFF</ml:real>"#,
            u64::MAX as f64,
        ),
        (r#"<ml:real base="2">101010</ml:real>"#, 42.0),
        (r#"<ml:real base="2">-1111</ml:real>"#, -15.0),
        (r#"<ml:real base="2">+0</ml:real>"#, 0.0),
        (r#"<ml:real base="8">755</ml:real>"#, 493.0),
        (r#"<ml:real base="8">-17</ml:real>"#, -15.0),
        (r#"<ml:real base="8">+0</ml:real>"#, 0.0),
        (r#"<ml:real base="10">3.25</ml:real>"#, 3.25),
        (r#"<ml:real base="">-4.5</ml:real>"#, -4.5),
        (r#"<ml:real>+2.25</ml:real>"#, 2.25),
        (r#"<ml:real>  1.5e-10  </ml:real>"#, 1.5e-10),
        (r#"<ml:real>2E+12</ml:real>"#, 2e12),
        (r#"<ml:real>5e-324</ml:real>"#, 5e-324),
        (r#"<ml:real>1.7976931348623157e308</ml:real>"#, f64::MAX),
        (r#"<ml:real>12<!-- comment -->3.5</ml:real>"#, 123.5),
    ];

    for (real_xml, expected) in cases {
        let xml = worksheet_xml(&format!("<region><math>{real_xml}</math></region>"));
        let ws = read_mcdx_bytes(&mcdx_with_xml(&xml))
            .unwrap_or_else(|err| panic!("literal {real_xml} failed: {err}"));
        match &ws.regions()[0].kind {
            RegionKind::Math(Statement::Evaluate(Expr::Number(actual))) => {
                assert_eq!(
                    actual.to_bits(),
                    expected.to_bits(),
                    "literal {real_xml}: expected {expected:?}, got {actual:?}"
                );
            }
            other => panic!("literal {real_xml}: unexpected region {other:?}"),
        }
    }
}

#[test]
fn invalid_real_literals_and_bases_return_invalid_error() {
    let invalid_reals = [
        r#"<ml:real/>"#,
        r#"<ml:real>   </ml:real>"#,
        r#"<ml:real>NaN</ml:real>"#,
        r#"<ml:real>nan</ml:real>"#,
        r#"<ml:real>inf</ml:real>"#,
        r#"<ml:real>-inf</ml:real>"#,
        r#"<ml:real>Infinity</ml:real>"#,
        r#"<ml:real>-Infinity</ml:real>"#,
        r#"<ml:real>1e309</ml:real>"#,
        r#"<ml:real>-1e309</ml:real>"#,
        r#"<ml:real base="16">GG</ml:real>"#,
        r#"<ml:real base="16">0x10</ml:real>"#,
        r#"<ml:real base="16">1.5</ml:real>"#,
        r#"<ml:real base="16">-</ml:real>"#,
        r#"<ml:real base="16">+</ml:real>"#,
        r#"<ml:real base="16">100000000000000000000000000000000</ml:real>"#,
        r#"<ml:real base="2">102</ml:real>"#,
        r#"<ml:real base="2">1.0</ml:real>"#,
        r#"<ml:real base="8">89</ml:real>"#,
        r#"<ml:real base="8">0o7</ml:real>"#,
        r#"<ml:real base="3">12</ml:real>"#,
        r#"<ml:real base="36">ZZ</ml:real>"#,
        r#"<ml:real base="hex">FF</ml:real>"#,
        r#"<ml:real base="0">0</ml:real>"#,
        r#"<ml:real base="-10">5</ml:real>"#,
    ];

    for real_xml in invalid_reals {
        let xml = worksheet_xml(&format!("<region><math>{real_xml}</math></region>"));
        let err = read_mcdx_bytes(&mcdx_with_xml(&xml)).unwrap_err();
        assert!(
            matches!(err, McdxError::Invalid(_)),
            "literal {real_xml}: expected Invalid, got {err:?}"
        );
    }
}

// ---------------------------------------------------------------------------
// 7. Exact container depth, expression depth, and decompressed XML size limits
// ---------------------------------------------------------------------------

fn build_nested_regions_xml(depth: usize, via_text: bool) -> String {
    let mut inner =
        String::from("<region top=\"1\" left=\"2\"><math><ml:real>9</ml:real></math></region>");
    for _ in 0..depth {
        inner = if via_text {
            format!("<region><text><regions>{inner}</regions></text></region>")
        } else {
            format!("<region><regions>{inner}</regions></region>")
        };
    }
    worksheet_xml(&inner)
}

#[test]
fn region_container_depth_enforces_exact_64_boundary() {
    // Direct <region><regions> nesting: depth 64 accepted, depth 65 rejected.
    let ok_direct = build_nested_regions_xml(MAX_REGION_DEPTH, false);
    let ws = read_mcdx_bytes(&mcdx_with_xml(&ok_direct))
        .expect("direct region nesting at depth 64 should succeed");
    assert_eq!(ws.regions().len(), 1);
    assert_eq!(
        ws.regions()[0].kind,
        RegionKind::Math(Statement::Evaluate(Expr::Number(9.0)))
    );

    let err_direct = build_nested_regions_xml(MAX_REGION_DEPTH + 1, false);
    match read_mcdx_bytes(&mcdx_with_xml(&err_direct)).unwrap_err() {
        McdxError::Invalid(msg) => assert!(msg.contains("too deep"), "got '{msg}'"),
        other => panic!("expected Invalid for region depth 65, got {other:?}"),
    }

    // <text><regions> nesting: depth 64 accepted (64 empty text regions + 1 leaf math), depth 65 rejected.
    let ok_text = build_nested_regions_xml(MAX_REGION_DEPTH, true);
    let ws_text = read_mcdx_bytes(&mcdx_with_xml(&ok_text))
        .expect("text region nesting at depth 64 should succeed");
    assert_eq!(ws_text.regions().len(), MAX_REGION_DEPTH + 1);
    assert_eq!(
        ws_text.regions().last().unwrap().kind,
        RegionKind::Math(Statement::Evaluate(Expr::Number(9.0)))
    );

    let err_text = build_nested_regions_xml(MAX_REGION_DEPTH + 1, true);
    match read_mcdx_bytes(&mcdx_with_xml(&err_text)).unwrap_err() {
        McdxError::Invalid(msg) => assert!(msg.contains("too deep"), "got '{msg}'"),
        other => panic!("expected Invalid for text-region depth 65, got {other:?}"),
    }
}

fn build_nested_neg_expr(levels: usize) -> String {
    let mut xml = String::with_capacity(levels * 36 + 32);
    for _ in 0..levels {
        xml.push_str("<ml:apply><ml:neg/>");
    }
    xml.push_str("<ml:real>1</ml:real>");
    for _ in 0..levels {
        xml.push_str("</ml:apply>");
    }
    xml
}

#[test]
fn expression_depth_enforces_exact_256_boundary_for_bare_eval_and_define() {
    // Bare expression: 256 nested <neg> puts <ml:real> at depth 256 (accepted); 257 is rejected.
    let ok_bare = worksheet_xml(&format!(
        "<region><math>{}</math></region>",
        build_nested_neg_expr(MAX_EXPR_DEPTH)
    ));
    let ws = read_mcdx_bytes(&mcdx_with_xml(&ok_bare))
        .expect("bare expression depth 256 should succeed");
    assert_eq!(ws.regions().len(), 1);

    let err_bare = worksheet_xml(&format!(
        "<region><math>{}</math></region>",
        build_nested_neg_expr(MAX_EXPR_DEPTH + 1)
    ));
    match read_mcdx_bytes(&mcdx_with_xml(&err_bare)).unwrap_err() {
        McdxError::Invalid(msg) => assert!(msg.contains("too deep"), "got '{msg}'"),
        other => panic!("expected Invalid for bare expr depth 257, got {other:?}"),
    }

    // <eval> increments depth by 1 before parse_expr: 255 nested <neg> accepted, 256 rejected.
    let ok_eval = worksheet_xml(&format!(
        "<region><math><ml:eval>{}</ml:eval></math></region>",
        build_nested_neg_expr(MAX_EXPR_DEPTH - 1)
    ));
    assert!(read_mcdx_bytes(&mcdx_with_xml(&ok_eval)).is_ok());

    let err_eval = worksheet_xml(&format!(
        "<region><math><ml:eval>{}</ml:eval></math></region>",
        build_nested_neg_expr(MAX_EXPR_DEPTH)
    ));
    match read_mcdx_bytes(&mcdx_with_xml(&err_eval)).unwrap_err() {
        McdxError::Invalid(msg) => assert!(msg.contains("too deep"), "got '{msg}'"),
        other => panic!("expected Invalid for eval expr depth 257, got {other:?}"),
    }

    // <define> increments depth by 1 before parse_expr: 255 nested <neg> accepted, 256 rejected.
    let ok_define = worksheet_xml(&format!(
        "<region><math><ml:define><ml:id>x</ml:id>{}</ml:define></math></region>",
        build_nested_neg_expr(MAX_EXPR_DEPTH - 1)
    ));
    assert!(read_mcdx_bytes(&mcdx_with_xml(&ok_define)).is_ok());

    let err_define = worksheet_xml(&format!(
        "<region><math><ml:define><ml:id>x</ml:id>{}</ml:define></math></region>",
        build_nested_neg_expr(MAX_EXPR_DEPTH)
    ));
    match read_mcdx_bytes(&mcdx_with_xml(&err_define)).unwrap_err() {
        McdxError::Invalid(msg) => assert!(msg.contains("too deep"), "got '{msg}'"),
        other => panic!("expected Invalid for define expr depth 257, got {other:?}"),
    }
}

fn build_sized_xml_probe_zip(exact_bytes: usize) -> Vec<u8> {
    let mut cursor = Cursor::new(Vec::new());
    {
        let mut writer = ZipWriter::new(&mut cursor);
        let options = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
        writer
            .start_file(WORKSHEET_PART, options)
            .expect("start xml entry");
        // Starts with non-XML ASCII so passing the 64 MiB size + UTF-8 checks fails immediately
        // at byte 0 in the XML parser (`McdxError::Xml`) rather than scanning 64 MiB of XML in
        // unoptimized test builds.
        writer.write_all(b"!").expect("write marker");
        let chunk = [b' '; 64 * 1024];
        let mut remaining = exact_bytes - 1;
        while remaining > 0 {
            let n = remaining.min(chunk.len());
            writer.write_all(&chunk[..n]).expect("write padding");
            remaining -= n;
        }
        writer.finish().expect("finish zip");
    }
    cursor.into_inner()
}

#[test]
fn decompressed_xml_size_enforces_exact_64_mib_boundary() {
    // At exactly 64 MiB, the size limit and UTF-8 validation pass and parsing reaches XML.
    let at_limit = build_sized_xml_probe_zip(MAX_WORKSHEET_XML_BYTES);
    let err = read_mcdx_bytes(&at_limit).unwrap_err();
    assert!(
        matches!(err, McdxError::Xml(_)),
        "64 MiB exact should pass size limit and reach XML parser, got {err:?}"
    );

    // At 64 MiB + 1 byte, the size limit rejects before XML parsing.
    let over_limit = build_sized_xml_probe_zip(MAX_WORKSHEET_XML_BYTES + 1);
    match read_mcdx_bytes(&over_limit).unwrap_err() {
        McdxError::Invalid(msg) => {
            assert!(
                msg.contains("exceeds") && msg.contains(&MAX_WORKSHEET_XML_BYTES.to_string()),
                "unexpected size-limit error: '{msg}'"
            );
        }
        other => panic!("expected Invalid for 64 MiB + 1 XML, got {other:?}"),
    }
}

// ---------------------------------------------------------------------------
// 8. Hostile/malformed inputs never panic & canonical `.mcrab` round-trip
// ---------------------------------------------------------------------------

#[test]
fn hostile_and_malformed_inputs_never_panic() {
    // Deterministic raw binary payloads (no RNG, no wall clock).
    let mut lcg_blob = vec![0u8; 4096];
    let mut state: u64 = 0x5EED_CAFE_1234_5678;
    for byte in &mut lcg_blob {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1);
        *byte = (state >> 56) as u8;
    }

    let raw_blobs: Vec<&[u8]> = vec![
        b"",
        b"\x00\x00\x00\x00",
        b"\xFF\xFF\xFF\xFF\xFF\xFF",
        b"PK\x03\x04",
        b"PK\x03\x04\x14\x00\x00\x00\x08\x00",
        b"PK\x05\x06\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00",
        &lcg_blob,
    ];
    for blob in raw_blobs {
        assert!(read_mcdx_bytes(blob).is_err());
    }

    // Hostile XML payloads wrapped in a valid ZIP.
    let billion_laughs = r#"<?xml version="1.0"?>
<!DOCTYPE lolz [
  <!ENTITY lol "lol">
  <!ENTITY lol2 "&lol;&lol;&lol;&lol;&lol;&lol;&lol;&lol;&lol;&lol;">
]>
<worksheet><regions><region><text><Run>&lol2;</Run></text></region></regions></worksheet>"#;

    let mut deep_xaml = String::from("<worksheet><regions><region><text><FlowDocument>");
    for _ in 0..32 {
        deep_xaml.push_str("<Span>");
    }
    deep_xaml.push_str("<Run>ok</Run>");
    for _ in 0..32 {
        deep_xaml.push_str("</Span>");
    }
    deep_xaml.push_str("</FlowDocument></text></region></regions></worksheet>");

    let invalid_xml_cases = [
        billion_laughs.to_string(),
        "<worksheet><regions><region><text>\0</text></region></regions></worksheet>".to_string(),
        "<worksheet><regions><region><math><undeclared:real>1</undeclared:real></math></region></regions></worksheet>".to_string(),
        worksheet_xml("<region><math><ml:apply><ml:plus/><ml:real>1</ml:real></ml:apply></math></region>"),
        worksheet_xml("<region><math><ml:unknown/></math></region>"),
    ];
    for xml in &invalid_xml_cases {
        assert!(
            read_mcdx_bytes(&mcdx_with_xml(xml)).is_err(),
            "hostile XML should return Err: {xml}"
        );
    }

    // Deeply nested valid XAML inline elements and UTF-8 BOM + PIs/comments must not panic.
    let ws = read_mcdx_bytes(&mcdx_with_xml(&deep_xaml)).expect("32-deep XAML should parse");
    assert_eq!(ws.regions()[0].kind, RegionKind::Text("ok".to_string()));

    let bom_and_pis = "\u{FEFF}<?xml version=\"1.0\" encoding=\"UTF-8\"?>\
<?pi ignored?>\
<!-- header comment -->\
<worksheet xmlns=\"http://schemas.mathsoft.com/worksheet50\" xmlns:ml=\"http://schemas.mathsoft.com/math50\"><!-- c --><regions><region top=\"1\" left=\"2\"><!-- c --><math><ml:real>3</ml:real></math></region></regions></worksheet>";
    let ws_bom = read_mcdx_bytes(&mcdx_with_xml(bom_and_pis))
        .expect("XML with UTF-8 BOM, PIs, and comments should parse cleanly");
    assert_eq!(ws_bom.regions().len(), 1);
}

#[test]
fn imported_mcdx_round_trips_canonically_through_mcrab_and_preserves_evaluation() {
    let xml = worksheet_xml(
        r#"
        <region region-id="10" top="12.5" left="24.25">
          <text>
            <FlowDocument xmlns="http://schemas.microsoft.com/winfx/2006/xaml/presentation">
              <Paragraph><Run>Beam check: café &amp; "quotes" \path</Run></Paragraph>
              <Paragraph><Run>Line 2</Run></Paragraph>
            </FlowDocument>
            <regions>
              <region region-id="20" top="40" left="0">
                <math>
                  <ml:define>
                    <ml:id>base_val</ml:id>
                    <ml:apply>
                      <ml:plus/>
                      <ml:real base="16">10</ml:real>
                      <ml:real base="2">100</ml:real>
                    </ml:apply>
                  </ml:define>
                </math>
              </region>
            </regions>
          </text>
        </region>
        <region region-id="30" top="70" left="-5.5">
          <math>
            <ml:eval>
              <ml:apply>
                <ml:div/>
                <ml:apply>
                  <ml:minus/>
                  <ml:apply>
                    <ml:pow/>
                    <ml:id>base_val</ml:id>
                    <ml:real>2</ml:real>
                  </ml:apply>
                  <ml:apply>
                    <ml:mult/>
                    <ml:real base="8">10</ml:real>
                    <ml:real>5</ml:real>
                  </ml:apply>
                </ml:apply>
                <ml:apply>
                  <ml:absval/>
                  <ml:apply>
                    <ml:neg/>
                    <ml:apply>
                      <ml:sqrt/>
                      <ml:real>16</ml:real>
                    </ml:apply>
                  </ml:apply>
                </ml:apply>
              </ml:apply>
              <ml:result><ml:real>0</ml:real></ml:result>
            </ml:eval>
          </math>
        </region>
        <region region-id="40">
          <text item-idref="rIdExternal"/>
        </region>
        "#,
    );

    let fake_package: &[u8] = b"\x00\xFFBINARY_XAML_PACKAGE_SENTINEL";
    let archive = build_zip(
        &[
            ("[Content_Types].xml", b"<Types/>"),
            (WORKSHEET_PART, xml.as_bytes()),
            ("mathcad/external.XamlPackage", fake_package),
        ],
        CompressionMethod::Deflated,
    );

    // Determinism across all three public read entry points.
    let tmp = TempDir::new("roundtrip");
    let mcdx_path = tmp.path().join("synthetic.mcdx");
    std::fs::write(&mcdx_path, &archive).expect("write synthetic mcdx");

    let from_bytes = read_mcdx_bytes(&archive).expect("read_mcdx_bytes");
    let from_reader = read_mcdx_reader(Cursor::new(archive.as_slice())).expect("read_mcdx_reader");
    let from_path = read_mcdx_path(&mcdx_path).expect("read_mcdx_path");
    assert_eq!(from_bytes, from_reader);
    assert_eq!(from_bytes, from_path);

    // Canonical .mcrab bytes & string guarantees.
    let mcrab_text = to_mcrab_string(&from_bytes).expect("to_mcrab_string");
    let mcrab_bytes = to_mcrab_bytes(&from_bytes).expect("to_mcrab_bytes");
    assert_eq!(mcrab_text.as_bytes(), mcrab_bytes.as_slice());
    assert!(
        !mcrab_bytes.starts_with(&[0xEF, 0xBB, 0xBF]),
        "must not emit UTF-8 BOM"
    );
    assert!(
        !mcrab_text.contains('\r'),
        "canonical .mcrab must use LF only"
    );
    assert!(mcrab_text.ends_with('\n'));
    assert!(!mcrab_text.ends_with("\n\n"));
    assert!(!mcrab_text.contains("BINARY_XAML_PACKAGE_SENTINEL"));

    // Round-trip equality and byte-level idempotence.
    let reloaded = from_mcrab_bytes(&mcrab_bytes).expect("from_mcrab_bytes");
    assert_eq!(reloaded, from_bytes);
    assert_eq!(
        to_mcrab_bytes(&reloaded).expect("re-serialize"),
        mcrab_bytes
    );

    // Evaluation equivalence: base_val = 16 + 4 = 20; (20^2 - 8*5) / |-sqrt(16)| = (400 - 40) / 4 = 90.
    let imported_vals = eval_worksheet_values(&from_bytes);
    let reloaded_vals = eval_worksheet_values(&reloaded);
    assert_eq!(imported_vals.len(), 2);
    assert_close(imported_vals[0], 20.0, "base_val");
    assert_close(imported_vals[1], 90.0, "eval result");
    assert_eq!(imported_vals, reloaded_vals);

    // Caller-supplied provenance metadata survives filesystem write_mcrab_path / read_mcrab_path.
    let mut with_provenance = from_bytes;
    with_provenance.metadata.insert(
        "source".to_string(),
        serde_json::json!({
            "kind": "mcdx",
            "importer": "mathcrab-document",
        }),
    );
    let mcrab_path = tmp.path().join("imported.mcrab");
    write_mcrab_path(&mcrab_path, &with_provenance).expect("write_mcrab_path");
    let disk_reloaded = read_mcrab_path(&mcrab_path).expect("read_mcrab_path");
    assert_eq!(disk_reloaded, with_provenance);
}
