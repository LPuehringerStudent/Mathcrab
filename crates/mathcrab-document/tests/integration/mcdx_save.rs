use std::io::{Cursor, Write};

use mathcrab_core::{BinOp, Expr, Statement};
use mathcrab_document::mcdx::{read_mcdx_bytes, read_mcdx_bytes_with_report};
use mathcrab_document::{
    ImageContent, ImageFormat, ImageSource, Position, RegionKind, RichTextDocument, TextRunStyle,
    Worksheet, write_mcdx_preserving_archive,
};
use zip::ZipArchive;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

const PNG_1X1: &[u8] = b"\x89PNG\r\n\x1a\n\x00\x00\x00\x0dIHDR\x00\x00\x00\x01\x00\x00\x00\x01\x08\x06\x00\x00\x00\x1f\x15\xc4\x89\x00\x00\x00\x0dIDAT\x78\x9c\x63\x00\x01\x00\x00\x05\x00\x01\x0d\x0a\x2d\xb4\x00\x00\x00\x00IEND\xaeB`\x82";

fn stored_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut cursor = Cursor::new(Vec::new());
    {
        let mut writer = ZipWriter::new(&mut cursor);
        let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        for (name, data) in entries {
            writer.start_file(*name, options).unwrap();
            writer.write_all(data).unwrap();
        }
        writer.finish().unwrap();
    }
    cursor.into_inner()
}

fn sample_worksheet() -> Worksheet {
    let mut ws = Worksheet::new("Sample");
    ws.add(
        Position { x: 72.0, y: 72.0 },
        RegionKind::Math(Statement::Define {
            name: "x".into(),
            expr: Expr::Number(6.0),
        }),
    );
    ws.add(
        Position { x: 72.0, y: 120.0 },
        RegionKind::Math(Statement::Evaluate(Expr::Binary {
            op: BinOp::Mul,
            lhs: Box::new(Expr::Ident("x".into())),
            rhs: Box::new(Expr::Number(7.0)),
        })),
    );
    ws.add(
        Position { x: 72.0, y: 168.0 },
        RegionKind::Text("Hello, Mathcad".into()),
    );
    ws.add(
        Position { x: 72.0, y: 220.0 },
        RegionKind::RichText(RichTextDocument::new(vec![
            mathcrab_document::Paragraph::new(
                mathcrab_document::ParagraphStyle::default(),
                vec![mathcrab_document::InlineNode::Run {
                    text: "Bold word".into(),
                    style: TextRunStyle {
                        bold: true,
                        ..TextRunStyle::default()
                    },
                }],
            ),
        ])),
    );
    ws
}

#[test]
fn round_trips_math_text_and_rich_text_through_mcdx() {
    let ws = sample_worksheet();
    let bytes = write_mcdx_preserving_archive(&ws, None).expect("write mcdx");
    let reloaded = read_mcdx_bytes(&bytes).expect("read mcdx");
    assert_eq!(reloaded.regions().len(), ws.regions().len());
    assert_eq!(reloaded.regions()[0].kind, ws.regions()[0].kind);
    assert_eq!(reloaded.regions()[1].kind, ws.regions()[1].kind);
    assert_eq!(reloaded.regions()[2].kind, ws.regions()[2].kind);
    assert_eq!(reloaded.regions()[3].kind, ws.regions()[3].kind);
    let base_dir = std::env::temp_dir();
    let _ = base_dir;
    let report = read_mcdx_bytes_with_report(&bytes).unwrap();
    assert!(report.warnings.is_empty(), "{:?}", report.warnings);
}

#[test]
fn preserves_untouched_archive_entries_when_saving() {
    let original_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<worksheet xmlns="http://schemas.mathsoft.com/worksheet50" xmlns:ml="http://schemas.mathsoft.com/math50"><regions>
<region region-id="0" top="54" left="54"><math><ml:define><ml:id>x</ml:id><ml:real>1</ml:real></ml:define></math></region>
</regions></worksheet>"#;
    let original = stored_zip(&[
        (
            "[Content_Types].xml",
            br#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="png" ContentType="image/png"/><Override PartName="/custom/thing.xml" ContentType="application/x-custom"/></Types>"#,
        ),
        ("mathcad/worksheet.xml", original_xml.as_bytes()),
        ("mathcad/media/picture1.png", PNG_1X1),
        ("mathcad/excel/excel1.ole", b"excel payload"),
        ("docProps/core.xml", b"<coreProperties/>"),
        ("custom/thing.xml", b"<thing/>"),
    ]);
    let mut ws = read_mcdx_bytes(&original).unwrap();
    ws.add(
        Position { x: 72.0, y: 150.0 },
        RegionKind::Math(Statement::Evaluate(Expr::Number(42.0))),
    );

    let saved = write_mcdx_preserving_archive(&ws, Some(&original)).unwrap();
    let mut archive = ZipArchive::new(Cursor::new(&saved)).unwrap();
    let mut entries = std::collections::HashMap::new();
    for index in 0..archive.len() {
        let mut file = archive.by_index(index).unwrap();
        let mut data = Vec::new();
        std::io::Read::read_to_end(&mut file, &mut data).unwrap();
        entries.insert(file.name().unwrap().into_owned(), data);
    }
    assert_eq!(entries["mathcad/media/picture1.png"], PNG_1X1);
    assert_eq!(entries["mathcad/excel/excel1.ole"], b"excel payload");
    assert_eq!(entries["docProps/core.xml"], b"<coreProperties/>");
    assert_eq!(entries["custom/thing.xml"], b"<thing/>");
    let content_types = String::from_utf8(entries["[Content_Types].xml"].clone()).unwrap();
    assert!(content_types.contains("application/x-custom"));
    assert!(content_types.contains("image/png"));
    let reloaded = read_mcdx_bytes(&saved).unwrap();
    assert_eq!(reloaded.regions().len(), 2);
}

#[test]
fn embedded_picture_writes_media_and_relationship() {
    let mut ws = Worksheet::new("pic");
    ws.add(
        Position { x: 72.0, y: 72.0 },
        RegionKind::Image(ImageContent {
            source: ImageSource::Embedded {
                format: ImageFormat::Png,
                base64: "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=".into(),
            },
            display_width: 50.0,
            display_height: 50.0,
            preserve_aspect_ratio: true,
        }),
    );
    let bytes = write_mcdx_preserving_archive(&ws, None).unwrap();
    let reloaded = read_mcdx_bytes(&bytes).unwrap();
    assert_eq!(reloaded.regions().len(), 1);
    let RegionKind::Image(image) = &reloaded.regions()[0].kind else {
        panic!("expected image");
    };
    let RegionKind::Image(original) = &ws.regions()[0].kind else {
        panic!("expected image");
    };
    assert_eq!(image.source, original.source);
}

#[test]
fn write_mcdx_path_preserving_writes_file() {
    use mathcrab_document::write_mcdx_path_preserving;
    let dir = std::env::temp_dir().join(format!("mathcrab-mcdx-save-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let path = dir.join("out.mcdx");
    let ws = sample_worksheet();
    let bytes = write_mcdx_path_preserving(&path, &ws, None).unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), bytes);
    assert_eq!(read_mcdx_bytes(&bytes).unwrap().regions().len(), 4);
    let _ = std::fs::remove_dir_all(&dir);
}
