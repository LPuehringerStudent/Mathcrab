use std::io::{Cursor, Write};

use mathcrab_core::{BinOp, Environment, Expr, Statement};
use mathcrab_document::mcdx::{McdxError, read_mcdx_bytes, read_mcdx_path, read_mcdx_reader};
use mathcrab_document::{Position, RegionKind, Worksheet};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

fn worksheet_xml(regions: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<worksheet xmlns="http://schemas.mathsoft.com/worksheet50"
           xmlns:ml="http://schemas.mathsoft.com/math50">
  <regions>{regions}</regions>
</worksheet>"#
    )
}

fn mcdx_zip(parts: &[(&str, &[u8])]) -> Vec<u8> {
    let mut cursor = Cursor::new(Vec::new());
    {
        let mut writer = ZipWriter::new(&mut cursor);
        let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        for (name, data) in parts {
            writer.start_file(*name, options).unwrap();
            writer.write_all(data).unwrap();
        }
        writer.finish().unwrap();
    }
    cursor.into_inner()
}

fn mcdx_with_xml(xml: &str) -> Vec<u8> {
    mcdx_zip(&[
        (
            "[Content_Types].xml",
            br#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"/>"#,
        ),
        ("mathcad/worksheet.xml", xml.as_bytes()),
    ])
}

#[test]
fn parses_math_positions_and_statements() {
    let xml = worksheet_xml(
        r#"
        <region region-id="0" top="72" left="36">
          <math>
            <ml:define>
              <ml:id>x</ml:id>
              <ml:apply>
                <ml:plus/>
                <ml:real>1</ml:real>
                <ml:apply>
                  <ml:mult/>
                  <ml:real>2</ml:real>
                  <ml:real>3</ml:real>
                </ml:apply>
              </ml:apply>
            </ml:define>
          </math>
        </region>
        <region region-id="1" top="150" left="10">
          <math>
            <ml:define>
              <ml:id>y</ml:id>
              <ml:apply>
                <ml:pow/>
                <ml:id>x</ml:id>
                <ml:real>2</ml:real>
              </ml:apply>
            </ml:define>
          </math>
        </region>
        <region region-id="2" top="200.5" left="12.25">
          <math>
            <ml:eval>
              <ml:apply>
                <ml:div/>
                <ml:apply>
                  <ml:minus/>
                  <ml:id>y</ml:id>
                  <ml:real>1</ml:real>
                </ml:apply>
                <ml:real>3</ml:real>
              </ml:apply>
              <ml:unitOverride><ml:placeholder/></ml:unitOverride>
              <ml:result><ml:real>99</ml:real></ml:result>
            </ml:eval>
          </math>
        </region>
        <region region-id="3" top="250">
          <math>
            <ml:apply>
              <ml:absval/>
              <ml:apply>
                <ml:neg/>
                <ml:apply>
                  <ml:sqrt/>
                  <ml:real>9</ml:real>
                </ml:apply>
              </ml:apply>
            </ml:apply>
          </math>
        </region>
        "#,
    );

    let worksheet = read_mcdx_bytes(&mcdx_with_xml(&xml)).unwrap();
    assert_eq!(worksheet.regions().len(), 4);

    let region = &worksheet.regions()[0];
    assert_eq!(region.pos, Position { x: 99.0, y: 126.0 });
    assert_eq!(
        region.kind,
        RegionKind::Math(Statement::Define {
            name: "x".to_string(),
            expr: Expr::Binary {
                op: BinOp::Add,
                lhs: Box::new(Expr::Number(1.0)),
                rhs: Box::new(Expr::Binary {
                    op: BinOp::Mul,
                    lhs: Box::new(Expr::Number(2.0)),
                    rhs: Box::new(Expr::Number(3.0)),
                }),
            },
        })
    );

    let region = &worksheet.regions()[1];
    assert_eq!(region.pos, Position { x: 79.5, y: 184.5 });
    assert_eq!(
        region.kind,
        RegionKind::Math(Statement::Define {
            name: "y".to_string(),
            expr: Expr::Binary {
                op: BinOp::Pow,
                lhs: Box::new(Expr::Ident("x".to_string())),
                rhs: Box::new(Expr::Number(2.0)),
            },
        })
    );

    let region = &worksheet.regions()[2];
    assert_eq!(
        region.pos,
        Position {
            x: 81.1875,
            y: 222.375
        }
    );
    assert_eq!(
        region.kind,
        RegionKind::Math(Statement::Evaluate(Expr::Binary {
            op: BinOp::Div,
            lhs: Box::new(Expr::Binary {
                op: BinOp::Sub,
                lhs: Box::new(Expr::Ident("y".to_string())),
                rhs: Box::new(Expr::Number(1.0)),
            }),
            rhs: Box::new(Expr::Number(3.0)),
        }))
    );

    let region = &worksheet.regions()[3];
    assert_eq!(region.pos, Position { x: 72.0, y: 259.5 });
    assert_eq!(
        region.kind,
        RegionKind::Math(Statement::Evaluate(Expr::Call {
            name: "abs".to_string(),
            args: vec![Expr::Neg(Box::new(Expr::Call {
                name: "sqrt".to_string(),
                args: vec![Expr::Number(9.0)],
            }))],
        }))
    );

    let mut env = Environment::new();
    let mut value = None;
    for region in worksheet.in_reading_order() {
        if let RegionKind::Math(statement) = &region.kind {
            value = Some(env.exec(statement).unwrap().as_quantity().unwrap().value);
        }
    }
    assert!((value.unwrap() - 3.0).abs() < 1e-12);
}

#[test]
fn extracts_inline_text_and_handles_external_package_as_empty() {
    let xml = worksheet_xml(
        r#"
        <region region-id="0" top="10" left="20">
          <text>
            <FlowDocument xmlns="http://schemas.microsoft.com/winfx/2006/xaml/presentation">
              <Paragraph><Run>Hello </Run><Run>world</Run></Paragraph>
              <Paragraph><Run>Second</Run><LineBreak/><Run>line</Run></Paragraph>
            </FlowDocument>
          </text>
        </region>
        <region region-id="1" top="30" left="40">
          <text item-idref="rId1"/>
        </region>
        "#,
    );

    let worksheet = read_mcdx_bytes(&mcdx_with_xml(&xml)).unwrap();
    assert_eq!(worksheet.regions().len(), 2);
    assert_eq!(worksheet.regions()[0].pos, Position { x: 87.0, y: 79.5 });
    assert_eq!(
        worksheet.regions()[0].kind,
        RegionKind::Text("Hello world\nSecond\nline".to_string())
    );
    assert_eq!(worksheet.regions()[1].pos, Position { x: 102.0, y: 94.5 });
    assert_eq!(worksheet.regions()[1].kind, RegionKind::Text(String::new()));
}

#[test]
fn flattens_nested_regions_in_text_recursively() {
    let xml = worksheet_xml(
        r#"
        <region region-id="0" top="5" left="6">
          <text>
            <FlowDocument xmlns="http://schemas.microsoft.com/winfx/2006/xaml/presentation">
              <Paragraph><Run>before</Run></Paragraph>
            </FlowDocument>
            <regions>
              <region region-id="9" top="55" left="66">
                <math>
                  <ml:apply>
                    <ml:plus/>
                    <ml:real>4</ml:real>
                    <ml:real>5</ml:real>
                  </ml:apply>
                </math>
              </region>
            </regions>
          </text>
        </region>
        "#,
    );

    let worksheet = read_mcdx_bytes(&mcdx_with_xml(&xml)).unwrap();
    assert_eq!(worksheet.regions().len(), 2);
    assert_eq!(
        worksheet.regions()[0].kind,
        RegionKind::Text("before".into())
    );
    assert_eq!(
        worksheet.regions()[1].pos,
        Position {
            x: 121.5,
            y: 113.25
        }
    );
    assert_eq!(
        worksheet.regions()[1].kind,
        RegionKind::Math(Statement::Evaluate(Expr::Binary {
            op: BinOp::Add,
            lhs: Box::new(Expr::Number(4.0)),
            rhs: Box::new(Expr::Number(5.0)),
        }))
    );
    assert_eq!(worksheet.regions()[0].id, 0);
    assert_eq!(worksheet.regions()[1].id, 1);
}

#[test]
fn unsupported_math_elements_return_explicit_error() {
    let cases = [
        (
            r#"<region region-id="0"><math><ml:placeholder/></math></region>"#,
            "placeholder",
        ),
        (
            r#"<region region-id="0"><math><ml:chem><ml:real>1</ml:real></ml:chem></math></region>"#,
            "chem",
        ),
        (
            r#"<region region-id="0"><math><ml:apply><ml:unknownOp/><ml:real>3</ml:real></ml:apply></math></region>"#,
            "unknownOp",
        ),
    ];

    for (body, expected_element) in cases {
        let xml = worksheet_xml(body);
        let error = read_mcdx_bytes(&mcdx_with_xml(&xml)).unwrap_err();
        match error {
            McdxError::Unsupported { element } => assert_eq!(element, expected_element),
            other => panic!("expected Unsupported for {expected_element}, got {other:?}"),
        }
    }
}

#[test]
fn malformed_archive_and_missing_part_are_reported() {
    let error = read_mcdx_bytes(b"this is not a zip archive").unwrap_err();
    assert!(matches!(error, McdxError::Zip(_)));
    assert!(error.to_string().contains("zip error"));

    let archive = mcdx_zip(&[("mathcad/header.xml", b"<header/>")]);
    let error = read_mcdx_bytes(&archive).unwrap_err();
    match error {
        McdxError::MissingPart(part) => assert_eq!(part, "mathcad/worksheet.xml"),
        other => panic!("expected MissingPart, got {other:?}"),
    }
}

#[test]
fn malformed_xml_and_invalid_values_are_reported() {
    let broken_xml = "<worksheet><regions><region></regions></worksheet>";
    let error = read_mcdx_bytes(&mcdx_with_xml(broken_xml)).unwrap_err();
    assert!(matches!(error, McdxError::Xml(_)));

    let bad_real = worksheet_xml("<region><math><ml:real>not-a-number</ml:real></math></region>");
    let error = read_mcdx_bytes(&mcdx_with_xml(&bad_real)).unwrap_err();
    assert!(matches!(error, McdxError::Invalid(_)));

    let bad_top =
        worksheet_xml(r#"<region top="north" left="0"><math><ml:real>1</ml:real></math></region>"#);
    let error = read_mcdx_bytes(&mcdx_with_xml(&bad_top)).unwrap_err();
    assert!(matches!(error, McdxError::Invalid(_)));
}

#[test]
fn reads_from_path_and_generic_reader_with_leading_slash_part_name() {
    let xml = worksheet_xml(
        r#"
        <region region-id="0" top="12" left="34">
          <math><ml:real>2.5</ml:real></math>
        </region>
        "#,
    );
    let archive = mcdx_zip(&[
        ("/mathcad/worksheet.xml", xml.as_bytes()),
        ("docProps/core.xml", b"<coreProperties/>"),
    ]);

    let from_bytes = read_mcdx_bytes(&archive).unwrap();
    assert_eq!(from_bytes.regions().len(), 1);
    assert_eq!(from_bytes.regions()[0].pos, Position { x: 97.5, y: 81.0 });
    assert_eq!(
        from_bytes.regions()[0].kind,
        RegionKind::Math(Statement::Evaluate(Expr::Number(2.5)))
    );

    let from_reader: Worksheet = read_mcdx_reader(Cursor::new(archive.clone())).unwrap();
    assert_eq!(from_reader.regions(), from_bytes.regions());

    let path = std::env::temp_dir().join(format!(
        "mathcrab-document-mcdx-{}.mcdx",
        std::process::id()
    ));
    std::fs::write(&path, &archive).unwrap();
    let from_path = read_mcdx_path(&path);
    let _ = std::fs::remove_file(&path);
    let from_path = from_path.unwrap();
    assert_eq!(from_path.regions(), from_bytes.regions());
}

#[test]
fn hex_real_literals_and_error_sources_work() {
    let xml = worksheet_xml(r#"<region><math><ml:real base="16">FF</ml:real></math></region>"#);
    let worksheet = read_mcdx_bytes(&mcdx_with_xml(&xml)).unwrap();
    assert_eq!(
        worksheet.regions()[0].kind,
        RegionKind::Math(Statement::Evaluate(Expr::Number(255.0)))
    );

    let error = read_mcdx_bytes(b"not a zip").unwrap_err();
    assert!(std::error::Error::source(&error).is_some());
}
