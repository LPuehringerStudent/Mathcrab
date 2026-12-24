//! Deterministic M5 vector PDF export tests.
//!
//! The tests parse page dictionaries, media boxes, content streams and embedded
//! font/license structures with a small structural PDF reader instead of
//! asserting brittle byte equality (the exporter itself is also checked for
//! repeatability in unit tests).

use std::collections::HashMap;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use flate2::read::ZlibDecoder;
use mathcrab_app::domain::{
    EvalOutcome, MathLayout, RegionDisplay, RegionDisplayKind, Size, evaluate_worksheet,
};
use mathcrab_app::export::{
    EMBEDDED_LICENSE_FILE_NAME, ExportError, FONT_LICENSE_TEXT, MAX_EXPORT_PAGES, PageSelection,
    export_pdf_from_regions, export_worksheet_pdf, export_worksheet_pdf_to_path,
};
use mathcrab_app::recalc::RegionState;
use mathcrab_core::{BinOp, Expr, Statement};
use mathcrab_document::{Page, Position, RegionKind, Worksheet, read_mcrab_path};
use mathcrab_render::{Baseline, Height, LayoutBox, Metrics, Text, TextStyle, Width};

static NEXT_FILE: AtomicUsize = AtomicUsize::new(0);

fn temp_path(label: &str, extension: &str) -> PathBuf {
    let id = NEXT_FILE.fetch_add(1, Ordering::Relaxed);
    std::env::temp_dir().join(format!(
        "mathcrab-m5-export-{}-{label}-{id}.{extension}",
        std::process::id()
    ))
}

fn fixture_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("sample.mcrab")
}

fn find_bytes(haystack: &[u8], needle: &[u8], start: usize) -> Option<usize> {
    if needle.is_empty() || start >= haystack.len() {
        return None;
    }
    haystack[start..]
        .windows(needle.len())
        .position(|window| window == needle)
        .map(|offset| offset + start)
}

fn parse_usize_after(haystack: &[u8], marker: &[u8]) -> Option<usize> {
    let pos = find_bytes(haystack, marker, 0)? + marker.len();
    let digits: Vec<u8> = haystack[pos..]
        .iter()
        .copied()
        .skip_while(|byte| byte.is_ascii_whitespace())
        .take_while(|byte| byte.is_ascii_digit())
        .collect();
    std::str::from_utf8(&digits).ok()?.parse().ok()
}

/// Minimal structural summary extracted from an exported PDF.
struct PdfSummary {
    raw: Vec<u8>,
    declared_page_count: Option<usize>,
    media_boxes: Vec<(f32, f32)>,
    page_content_streams: Vec<Vec<u8>>,
}

impl PdfSummary {
    fn parse(raw: Vec<u8>) -> Self {
        let declared_page_count = {
            let pages_pos = find_bytes(&raw, b"/Type/Pages", 0).expect("page tree");
            let dict_end = find_bytes(&raw, b">>", pages_pos).unwrap_or(raw.len());
            parse_usize_after(&raw[pages_pos..dict_end], b"/Count")
        };

        let mut media_boxes = Vec::new();
        let mut page_content_streams = Vec::new();
        let mut content_objects: HashMap<usize, Vec<u8>> = HashMap::new();
        let mut cursor = 0usize;
        while let Some(pos) = find_bytes(&raw, b"/Type/Page", cursor) {
            let after = pos + b"/Type/Page".len();
            if raw.get(after) == Some(&b's') {
                cursor = after;
                continue;
            }
            let dict_end = find_bytes(&raw, b">>", after).expect("page dict end");
            let dict = &raw[after..dict_end];
            let media_pos = find_bytes(dict, b"/MediaBox[", 0).expect("media box");
            let media_start = media_pos + b"/MediaBox[".len();
            let media_end = find_bytes(dict, b"]", media_start).expect("media box end");
            let numbers: Vec<f32> = std::str::from_utf8(&dict[media_start..media_end])
                .expect("media box utf8")
                .split_whitespace()
                .map(|value| value.parse::<f32>().expect("media box number"))
                .collect();
            assert_eq!(numbers.len(), 4, "MediaBox must have four numbers");
            media_boxes.push((numbers[2] - numbers[0], numbers[3] - numbers[1]));

            if let Some(contents) = parse_usize_after(dict, b"/Contents") {
                let stream = content_objects.entry(contents).or_insert_with(|| {
                    let object_marker = format!("\n{contents} 0 obj");
                    let object_pos =
                        find_bytes(&raw, object_marker.as_bytes(), 0).expect("page content object");
                    let stream_marker = find_bytes(&raw, b"stream\n", object_pos)
                        .expect("content stream start")
                        + b"stream\n".len();
                    let stream_end =
                        find_bytes(&raw, b"endstream", stream_marker).expect("content stream end");
                    let mut compressed = &raw[stream_marker..stream_end];
                    if compressed.ends_with(b"\n") {
                        compressed = &compressed[..compressed.len() - 1];
                    }
                    let mut decoded = Vec::new();
                    ZlibDecoder::new(compressed)
                        .read_to_end(&mut decoded)
                        .expect("content stream must be valid zlib");
                    decoded
                });
                page_content_streams.push(std::mem::take(stream));
            }
            cursor = dict_end + 2;
        }

        Self {
            raw,
            declared_page_count,
            media_boxes,
            page_content_streams,
        }
    }

    fn text(&self) -> String {
        String::from_utf8_lossy(&self.raw).into_owned()
    }
}

fn contains_line_token(content: &[u8], token: &str) -> bool {
    String::from_utf8_lossy(content)
        .lines()
        .any(|line| line.trim() == token)
}

fn complex_worksheet() -> Worksheet {
    let mut ws = Worksheet::new("Complex M5 fixture");
    let regions = vec![
        (
            Position { x: 48.0, y: 48.0 },
            RegionKind::Math(Statement::Define {
                name: "F".into(),
                expr: Expr::Number(4.0),
            }),
        ),
        (
            Position { x: 48.0, y: 88.0 },
            RegionKind::Math(Statement::Evaluate(Expr::Binary {
                op: BinOp::Div,
                lhs: Box::new(Expr::Number(1.0)),
                rhs: Box::new(Expr::Number(3.0)),
            })),
        ),
        (
            Position { x: 48.0, y: 144.0 },
            RegionKind::Math(Statement::Evaluate(Expr::Call {
                name: "sqrt".into(),
                args: vec![Expr::Binary {
                    op: BinOp::Mul,
                    lhs: Box::new(Expr::Ident("F".into())),
                    rhs: Box::new(Expr::Number(4.0)),
                }],
            })),
        ),
        (
            Position { x: 48.0, y: 204.0 },
            RegionKind::Math(Statement::Evaluate(Expr::Vector(vec![
                Expr::Number(1.0),
                Expr::Number(2.0),
                Expr::Number(3.0),
            ]))),
        ),
        (
            Position { x: 48.0, y: 244.0 },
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
        ),
        (
            Position { x: 48.0, y: 308.0 },
            RegionKind::Text("Complex fixture notes\nsecond line with symbols: π ≤ 2".into()),
        ),
    ];
    for (position, kind) in regions {
        ws.add(position, kind);
    }
    ws
}

#[test]
fn fixture_exports_valid_multipage_pdf_with_embedded_subset_fonts_and_license() {
    let fixture = read_mcrab_path(fixture_path()).expect("fixture parses");
    let bytes = export_worksheet_pdf(&fixture, PageSelection::AllPages).expect("export succeeds");
    assert!(bytes.starts_with(b"%PDF-"), "PDF header missing");
    assert!(
        String::from_utf8_lossy(&bytes)
            .trim_end()
            .ends_with("%%EOF"),
        "PDF trailer missing"
    );

    let pdf = PdfSummary::parse(bytes);
    assert_eq!(pdf.declared_page_count, Some(2));
    assert_eq!(pdf.media_boxes.len(), 2);
    assert_eq!(pdf.media_boxes, vec![(612.0, 792.0), (612.0, 792.0)]);
    assert_eq!(pdf.page_content_streams.len(), 2);

    // Page 1 has definitions, a fraction bar fill, a radical polyline stroke,
    // results and text runs; page 2 has the second-page text region.
    let page_one = &pdf.page_content_streams[0];
    assert!(String::from_utf8_lossy(page_one).contains("BT"));
    assert!(
        contains_line_token(page_one, "f"),
        "fraction/rule fill operator must be emitted"
    );
    assert!(
        contains_line_token(page_one, "S"),
        "radical stroke operator must be emitted"
    );
    let page_two = &pdf.page_content_streams[1];
    assert!(String::from_utf8_lossy(page_two).contains("BT"));

    let text = pdf.text();
    assert!(text.contains("/Type/FontDescriptor"));
    assert!(
        text.contains("/FontFile2"),
        "TrueType font must be embedded"
    );
    assert!(
        text.contains("/ToUnicode"),
        "ToUnicode CMap must be present"
    );
    assert!(text.contains("LiberationSans"));
    assert!(text.contains("/CIDFontType2"));
    assert!(
        text.contains(EMBEDDED_LICENSE_FILE_NAME),
        "embedded font license notice attachment"
    );
    assert!(text.contains("/Type/EmbeddedFile"));
    assert!(text.contains(&format!("/Size {}", FONT_LICENSE_TEXT.len())));
    assert!(text.contains("Synthetic M1 fixture"));
}

#[test]
fn complex_worksheet_exports_fractions_radicals_definitions_text_and_arrays() {
    let ws = complex_worksheet();
    let bytes = export_worksheet_pdf(&ws, PageSelection::AllPages).expect("complex export");
    let pdf = PdfSummary::parse(bytes);
    assert_eq!(pdf.declared_page_count, Some(1));
    assert_eq!(pdf.media_boxes, vec![(612.0, 792.0)]);
    let content = &pdf.page_content_streams[0];
    let content_text = String::from_utf8_lossy(content);
    assert!(content_text.contains("BT"));
    assert!(contains_line_token(content, "f"));
    assert!(contains_line_token(content, "S"));

    let raw = pdf.text();
    assert!(raw.contains("LiberationSans"));
    assert!(raw.contains("LiberationSerif"));
    assert!(raw.contains("LiberationSerif-Italic"));
    assert!(raw.contains("/Type/FontDescriptor"));
    assert!(raw.contains("/FontFile2"));

    // The same complex worksheet also exports to a path atomically.
    let path = temp_path("complex", "pdf");
    let report = export_worksheet_pdf_to_path(&path, &ws, PageSelection::AllPages)
        .expect("path export succeeds");
    assert_eq!(report.page_count, 1);
    let disk = fs::read(&path).expect("written PDF");
    assert_eq!(report.bytes, disk.len());
    assert!(disk.starts_with(b"%PDF-"));
    let _ = fs::remove_file(path);
}

#[test]
fn bold_and_italic_runs_embed_the_bundled_font_faces() {
    let metrics = Metrics::new(Width(120.0), Height(16.0), Baseline(12.0));
    let regions = vec![
        RegionDisplay {
            id: 0,
            page: 0,
            pos: Position { x: 40.0, y: 40.0 },
            bounds: Size {
                width: 160.0,
                height: 28.0,
            },
            kind: RegionDisplayKind::Math {
                look: mathcrab_app::math_look::MathLook::default(),
                source: "Bold".into(),
                layout: MathLayout {
                    head: None,
                    body: LayoutBox::Text(Text {
                        label: None,
                        metrics,
                        text: "Bold heading".into(),
                        font_size: 12.0,
                        style: TextStyle {
                            italic: false,
                            bold: true,
                        },
                        muted: false,
                        rotation_deg: 0.0,
                        source: None,
                    }),
                },
                outcome: Some(EvalOutcome::Value("42".into())),
                parse_error: None,
                editing: false,
                eval_state: RegionState::Ok,
                result_matrix: None,
                result_embedded: false,
                symbolic_result: None,
                evaluating: false,
            },
        },
        RegionDisplay {
            id: 1,
            page: 0,
            pos: Position { x: 40.0, y: 88.0 },
            bounds: Size {
                width: 160.0,
                height: 28.0,
            },
            kind: RegionDisplayKind::Math {
                look: mathcrab_app::math_look::MathLook::default(),
                source: "x".into(),
                layout: MathLayout {
                    head: Some("f := ".into()),
                    body: LayoutBox::Text(Text {
                        label: None,
                        metrics,
                        text: "x".into(),
                        font_size: 12.0,
                        style: TextStyle {
                            italic: true,
                            bold: false,
                        },
                        muted: false,
                        rotation_deg: 0.0,
                        source: None,
                    }),
                },
                outcome: None,
                parse_error: None,
                editing: false,
                eval_state: RegionState::Empty,
                result_matrix: None,
                result_embedded: false,
                symbolic_result: None,
                evaluating: false,
            },
        },
    ];
    let bytes = export_pdf_from_regions(
        "Faces",
        &[Page::default()],
        &regions,
        PageSelection::AllPages,
    )
    .expect("face export");
    let pdf = PdfSummary::parse(bytes);
    assert_eq!(pdf.media_boxes, vec![(612.0, 792.0)]);
    let text = pdf.text();
    assert!(text.contains("LiberationSerif-Bold"));
    assert!(text.contains("LiberationSerif-Italic"));
    assert!(text.contains("LiberationSerif"));
}

#[test]
fn multipage_and_single_page_selection_keep_page_dimensions_and_order() {
    let mut ws = Worksheet::new("Multi page");
    ws.pages = vec![
        Page {
            width: 612.0,
            height: 792.0,
        },
        Page {
            width: 842.0,
            height: 595.0,
        },
    ];
    let second = ws.add(
        Position { x: 36.0, y: 36.0 },
        RegionKind::Text("second page landscape".into()),
    );
    assert!(ws.set_region_page(second, 1));
    ws.add(
        Position { x: 36.0, y: 36.0 },
        RegionKind::Text("first page portrait".into()),
    );

    let all = export_worksheet_pdf(&ws, PageSelection::AllPages).expect("all pages");
    let all_pdf = PdfSummary::parse(all);
    assert_eq!(all_pdf.declared_page_count, Some(2));
    assert_eq!(
        all_pdf.media_boxes,
        vec![(612.0, 792.0), (842.0, 595.0)],
        "pages follow document order with their own sizes"
    );

    let second_only =
        export_worksheet_pdf(&ws, PageSelection::SinglePage(1)).expect("second page only");
    let second_pdf = PdfSummary::parse(second_only);
    assert_eq!(second_pdf.declared_page_count, Some(1));
    assert_eq!(second_pdf.media_boxes, vec![(842.0, 595.0)]);
    let content = String::from_utf8_lossy(&second_pdf.page_content_streams[0]).into_owned();
    assert!(content.contains("BT"));

    let first_only =
        export_worksheet_pdf(&ws, PageSelection::current_page(0)).expect("first page only");
    let first_pdf = PdfSummary::parse(first_only);
    assert_eq!(first_pdf.declared_page_count, Some(1));
    assert_eq!(first_pdf.media_boxes, vec![(612.0, 792.0)]);

    assert!(matches!(
        export_worksheet_pdf(&ws, PageSelection::SinglePage(2)),
        Err(ExportError::PageOutOfRange {
            requested: 2,
            available: 2
        })
    ));
}

#[test]
fn missing_glyphs_and_blank_regions_export_without_panicking() {
    let mut ws = Worksheet::new("Glyphs");
    ws.add(
        Position { x: 48.0, y: 48.0 },
        RegionKind::Text("Greek π ≤ θ, emoji 🙂🚀, CJK 漢字\n\tTabbed line".into()),
    );
    ws.add(
        Position { x: 48.0, y: 140.0 },
        RegionKind::Math(Statement::Evaluate(Expr::String("symbols → ∫ ≈".into()))),
    );
    ws.add(
        Position { x: 48.0, y: 200.0 },
        RegionKind::Text(String::new()),
    );
    let bytes = export_worksheet_pdf(&ws, PageSelection::AllPages).expect("glyph export");
    let pdf = PdfSummary::parse(bytes);
    assert_eq!(pdf.declared_page_count, Some(1));
    assert_eq!(pdf.media_boxes, vec![(612.0, 792.0)]);
    assert!(String::from_utf8_lossy(&pdf.page_content_streams[0]).contains("BT"));
}

#[test]
fn worksheet_input_controls_export_as_labelled_pdf_cards() {
    use mathcrab_app::controls::{
        DEFAULT_CHOICES, checkbox_control, choice_control, slider_control, textbox_control,
    };

    let mut ws = Worksheet::new("Control export");
    ws.add(
        Position { x: 48.0, y: 48.0 },
        RegionKind::Control(slider_control(
            "load",
            "Load",
            0.0,
            100.0,
            5.0,
            25.0,
            Some("kN"),
        )),
    );
    ws.add(
        Position { x: 370.0, y: 48.0 },
        RegionKind::Control(checkbox_control("enabled", "Enabled", true, false)),
    );
    ws.add(
        Position { x: 48.0, y: 116.0 },
        RegionKind::Control(choice_control(
            "profile",
            "Beam profile",
            mathcrab_document::ChoiceStyle::List,
            None,
            &DEFAULT_CHOICES,
            2,
        )),
    );
    ws.add(
        Position { x: 370.0, y: 116.0 },
        RegionKind::Control(textbox_control("factor", "Factor", "2", None)),
    );
    ws.add(
        Position { x: 48.0, y: 196.0 },
        RegionKind::Control(choice_control(
            "material",
            "Material",
            mathcrab_document::ChoiceStyle::Radio,
            None,
            &DEFAULT_CHOICES,
            1,
        )),
    );

    let displays = mathcrab_app::domain::worksheet_displays(
        &ws,
        mathcrab_app::page_setup::Margins::uniform(mathcrab_app::page_setup::DEFAULT_MARGIN_PT),
    );
    assert_eq!(displays.document_regions.len(), 5);
    assert!(displays.document_regions.iter().all(|region| matches!(
        region.kind,
        mathcrab_app::document_regions::DocumentRegionKind::Control { .. }
    )));

    let bytes = export_worksheet_pdf(&ws, PageSelection::AllPages)
        .expect("control worksheet should export");
    let pdf = PdfSummary::parse(bytes);
    assert_eq!(pdf.declared_page_count, Some(1));
    let content = String::from_utf8_lossy(&pdf.page_content_streams[0]);
    assert!(
        content.matches("BT").count() >= 5,
        "each input control should draw a visible text run in the PDF"
    );
    assert!(contains_line_token(
        pdf.page_content_streams[0].as_slice(),
        "f"
    ));
    assert!(String::from_utf8_lossy(&pdf.raw).contains("/Type/FontDescriptor"));
}

#[test]
fn empty_and_invalid_worksheets_return_clean_errors_without_partial_files() {
    // Blank worksheet still exports a valid one-page PDF.
    let blank = Worksheet::new("Blank");
    let bytes = export_worksheet_pdf(&blank, PageSelection::AllPages).expect("blank export");
    let pdf = PdfSummary::parse(bytes);
    assert_eq!(pdf.declared_page_count, Some(1));
    assert_eq!(pdf.media_boxes, vec![(612.0, 792.0)]);

    // No pages at all.
    assert!(matches!(
        export_pdf_from_regions("none", &[], &[], PageSelection::AllPages),
        Err(ExportError::NoPages)
    ));

    // Invalid page dimensions fail before writing.
    let regions = evaluate_worksheet(&blank);
    for bad in [
        Page {
            width: f32::NAN,
            height: 792.0,
        },
        Page {
            width: 612.0,
            height: 0.0,
        },
        Page {
            width: -1.0,
            height: 792.0,
        },
        Page {
            width: f32::INFINITY,
            height: 792.0,
        },
    ] {
        assert!(matches!(
            export_pdf_from_regions("bad", &[bad], &regions, PageSelection::AllPages),
            Err(ExportError::InvalidPage { page: 0, .. })
        ));
    }

    // Too many pages are rejected by the bounded-work limit.
    let too_many_pages = vec![Page::default(); MAX_EXPORT_PAGES + 1];
    assert!(matches!(
        export_pdf_from_regions("huge", &too_many_pages, &[], PageSelection::AllPages),
        Err(ExportError::TooManyPages { .. })
    ));

    // A failed export leaves an existing target byte-for-byte intact.
    let path = temp_path("atomic", "pdf");
    fs::write(&path, b"previous content").unwrap();
    let err = export_worksheet_pdf_to_path(&path, &blank, PageSelection::SinglePage(4))
        .expect_err("out-of-range selection fails");
    assert!(matches!(err, ExportError::PageOutOfRange { .. }));
    assert_eq!(fs::read(&path).unwrap(), b"previous content");

    // Writing over a directory path reports an I/O error and leaves no temp file.
    let dir = temp_path("directory", "pdf");
    fs::create_dir_all(&dir).unwrap();
    let err = export_worksheet_pdf_to_path(&dir, &blank, PageSelection::AllPages)
        .expect_err("directory target fails");
    assert!(matches!(err, ExportError::Io(_)));
    assert!(Path::new(&dir).is_dir());
    let _ = fs::remove_file(&path);
    let _ = fs::remove_dir_all(&dir);
}
