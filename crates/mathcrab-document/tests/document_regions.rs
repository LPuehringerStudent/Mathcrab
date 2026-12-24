//! WP-33 document-region tests: headers/footers, areas, images,
//! input tables, solve blocks, includes, and page presentation flags.

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use mathcrab_core::{Expr, Statement};
use mathcrab_document::mcrab::{
    MAX_CONTAINER_DEPTH, MAX_IMAGE_ENCODED_BYTES, MAX_PAGE_NUMBER, MAX_PROTECTION_HASH_LEN,
    MAX_TABLE_COLUMNS, MAX_TOTAL_PAGES_OFFSET, McrabError, from_mcrab_bytes, from_mcrab_str,
    resolve_includes, resolve_includes_path, to_mcrab_bytes, to_mcrab_string, write_mcrab_path,
};
use mathcrab_document::{
    Area, GridSize, HeaderFooterField, HeaderFooterItem, HeaderFooterSet, ImageContent,
    ImageFormat, ImageSource, IncludeWorksheet, PagePresentation, PageViewMode, Position, Region,
    RegionKind, SolveBlock, SolveBlockChild, SolveBlockRole, TableColumn, TableData, Worksheet,
};
use serde_json::{Value, json};

const PNG_1X1: &str =
    "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=";
const JPEG_FAKE: &str = "/9j/4EpGSUZmYWtl";

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(tag: &str) -> Self {
        static COUNTER: AtomicUsize = AtomicUsize::new(0);
        let number = COUNTER.fetch_add(1, Ordering::SeqCst);
        let mut path = std::env::temp_dir();
        path.push(format!(
            "mathcrab-regions-{tag}-{}-{number}",
            std::process::id()
        ));
        if path.exists() {
            let _ = fs::remove_dir_all(&path);
        }
        fs::create_dir_all(&path).expect("create temp dir");
        Self { path }
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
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

fn text_region(id: u64, y: f32, text: &str) -> Region {
    Region {
        id,
        pos: Position { x: 10.0, y },
        kind: RegionKind::Text(text.to_string()),
        disable_calc: false,
        show_border: false,
        optimize: false,
        display_unit: None,
        result_format: None,
        math_format: mathcrab_document::MathFormat::default(),
        tag: None,
    }
}

fn math_region(id: u64, y: f32, statement: Statement) -> Region {
    Region {
        id,
        pos: Position { x: 10.0, y },
        kind: RegionKind::Math(statement),
        disable_calc: false,
        show_border: false,
        optimize: false,
        display_unit: None,
        result_format: None,
        math_format: mathcrab_document::MathFormat::default(),
        tag: None,
    }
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

fn full_region_worksheet() -> Worksheet {
    let mut worksheet = Worksheet::new("WP-33 regions");
    worksheet.header_footer = HeaderFooterSet {
        header: vec![
            HeaderFooterItem::text("Title: "),
            HeaderFooterItem::field(HeaderFooterField::FileName),
            HeaderFooterItem::math(Statement::Evaluate(Expr::Number(42.0))),
        ],
        footer: vec![
            HeaderFooterItem::text("Page "),
            HeaderFooterItem::field(HeaderFooterField::PageNumber),
            HeaderFooterItem::text(" of "),
            HeaderFooterItem::field(HeaderFooterField::TotalPages),
        ],
        first_page_header: vec![HeaderFooterItem::image(ImageContent {
            source: ImageSource::Embedded {
                format: ImageFormat::Png,
                base64: PNG_1X1.into(),
            },
            display_width: 16.0,
            display_height: 16.0,
            preserve_aspect_ratio: true,
        })],
        first_page_footer: vec![
            HeaderFooterItem::field(HeaderFooterField::FilePath),
            HeaderFooterItem::field(HeaderFooterField::SavedDate),
        ],
        different_first_page: true,
        starting_page_number: 3,
        total_pages_offset: -1,
    };
    worksheet.page_presentation = PagePresentation {
        view_mode: PageViewMode::Draft,
        grid_size: GridSize::Fine,
        show_page_frame: true,
        show_hf_grid: true,
        show_major_grid: false,
        background: Some([0xfd, 0xf8, 0xec]),
    };

    let first_child = worksheet.allocate_region_id().unwrap();
    let second_child = worksheet.allocate_region_id().unwrap();
    let area = Area {
        collapsed: true,
        show_border: true,
        height: 120.5,
        locked: true,
        protection_hash: Some("sha256:abc123".into()),
        children: vec![
            text_region(first_child, 90.0, "second"),
            text_region(second_child, 12.0, "first"),
        ],
    };
    worksheet.add(Position { x: 0.0, y: 20.0 }, RegionKind::Area(area));

    worksheet.add(
        Position { x: 40.0, y: 50.0 },
        RegionKind::Image(ImageContent {
            source: ImageSource::Embedded {
                format: ImageFormat::Png,
                base64: PNG_1X1.into(),
            },
            display_width: 72.0,
            display_height: 36.0,
            preserve_aspect_ratio: true,
        }),
    );
    worksheet.add(
        Position { x: 40.0, y: 110.0 },
        RegionKind::Image(ImageContent {
            source: ImageSource::Path("media/photo.jpg".into()),
            display_width: 100.0,
            display_height: 50.0,
            preserve_aspect_ratio: false,
        }),
    );

    let table = TableData {
        columns: vec![
            TableColumn {
                name: "x".into(),
                unit: Some("m".into()),
            },
            TableColumn {
                name: "force".into(),
                unit: Some("N".into()),
            },
        ],
        rows: vec![vec![1.0, 2.5], vec![3.0, -4.25], vec![0.0, 0.0]],
    };
    assert_eq!(table.column_values(1), Some(vec![2.5, -4.25, 0.0]));
    assert_eq!(table.column_values(2), None);
    worksheet.add(Position { x: 10.0, y: 400.0 }, RegionKind::Table(table));

    let guess_id = worksheet.allocate_region_id().unwrap();
    let constraint_id = worksheet.allocate_region_id().unwrap();
    let solver_id = worksheet.allocate_region_id().unwrap();
    let solve_block = SolveBlock {
        children: vec![
            SolveBlockChild {
                role: SolveBlockRole::Guess,
                region: math_region(
                    guess_id,
                    0.0,
                    Statement::Define {
                        name: "x".into(),
                        expr: Expr::Number(2.0),
                    },
                ),
            },
            SolveBlockChild {
                role: SolveBlockRole::Constraint,
                region: math_region(
                    constraint_id,
                    20.0,
                    Statement::Evaluate(Expr::Compare {
                        op: mathcrab_core::CompareOp::Eq,
                        lhs: Box::new(Expr::Ident("x".into())),
                        rhs: Box::new(Expr::Number(2.0)),
                    }),
                ),
            },
            SolveBlockChild {
                role: SolveBlockRole::Solver,
                region: math_region(
                    solver_id,
                    40.0,
                    Statement::Evaluate(Expr::Call {
                        name: "find".into(),
                        args: vec![Expr::Ident("x".into())],
                    }),
                ),
            },
        ],
    };
    worksheet.add(
        Position { x: 10.0, y: 500.0 },
        RegionKind::SolveBlock(solve_block),
    );

    worksheet.add(
        Position { x: 10.0, y: 600.0 },
        RegionKind::Include(IncludeWorksheet {
            path: "lib/defs.mcrab".into(),
            copy: None,
        }),
    );

    worksheet.add(
        Position { x: 10.0, y: 700.0 },
        RegionKind::Image(ImageContent {
            source: ImageSource::Embedded {
                format: ImageFormat::Jpeg,
                base64: JPEG_FAKE.into(),
            },
            display_width: 10.0,
            display_height: 10.0,
            preserve_aspect_ratio: true,
        }),
    );
    worksheet
}

#[test]
fn all_new_regions_and_flags_round_trip_canonically() {
    let worksheet = full_region_worksheet();
    let canonical = assert_round_trip(&worksheet);
    for needle in [
        "\"header_footer\": {",
        "\"page_presentation\": {",
        "\"view_mode\": \"draft\"",
        "\"grid_size\": \"fine\"",
        "\"show_page_frame\": true",
        "\"show_hf_grid\": true",
        "\"different_first_page\": true",
        "\"starting_page_number\": 3",
        "\"total_pages_offset\": -1",
        "\"field\": \"page_number\"",
        "\"field\": \"total_pages\"",
        "\"field\": \"file_name\"",
        "\"field\": \"file_path\"",
        "\"field\": \"saved_date\"",
        "\"kind\": \"area\"",
        "\"kind\": \"image\"",
        "\"kind\": \"table\"",
        "\"kind\": \"solve_block\"",
        "\"kind\": \"include\"",
        "\"kind\": \"embedded\"",
        "\"kind\": \"path\"",
        "\"path\": \"media/photo.jpg\"",
        "\"path\": \"lib/defs.mcrab\"",
        "\"preserve_aspect_ratio\": false",
        "\"protection_hash\": \"sha256:abc123\"",
        "\"role\": \"guess\"",
        "\"role\": \"constraint\"",
        "\"role\": \"solver\"",
    ] {
        assert!(canonical.contains(needle), "missing {needle:?} in output");
    }
    // Child insertion order is preserved in the model, while evaluation order
    // uses geometry even for a collapsed area.
    let loaded = from_mcrab_bytes(&to_mcrab_bytes(&worksheet).unwrap()).unwrap();
    let order: Vec<u64> = loaded
        .evaluation_order()
        .iter()
        .map(|region| region.id)
        .collect();
    let area_region = loaded
        .regions()
        .iter()
        .find(|region| matches!(region.kind, RegionKind::Area(_)))
        .expect("area region");
    let RegionKind::Area(area) = &area_region.kind else {
        unreachable!();
    };
    assert!(area.collapsed);
    assert_eq!(area.children.len(), 2);
    let later_child = area.children[0].id;
    let earlier_child = area.children[1].id;
    assert_ne!(later_child, earlier_child);
    let area_pos = order.iter().position(|id| *id == area_region.id).unwrap();
    assert_eq!(order[area_pos + 1], earlier_child);
    assert_eq!(order[area_pos + 2], later_child);

    let block = loaded
        .regions()
        .iter()
        .find_map(|region| match &region.kind {
            RegionKind::SolveBlock(block) => Some(block),
            _ => None,
        })
        .expect("solve block");
    let block_ids: Vec<u64> = block.children.iter().map(|child| child.region.id).collect();
    let first_block_pos = order.iter().position(|id| *id == block_ids[0]).unwrap();
    assert_eq!(
        &order[first_block_pos..first_block_pos + 3],
        block_ids.as_slice()
    );
}

#[test]
fn defaults_keep_v0_canonical_bytes_and_omit_new_fields() {
    let worksheet = Worksheet::new("");
    let canonical = to_mcrab_string(&worksheet).unwrap();
    assert!(!canonical.contains("header_footer"));
    assert!(!canonical.contains("page_presentation"));
    assert_eq!(worksheet.header_footer, HeaderFooterSet::default());
    assert_eq!(worksheet.page_presentation, PagePresentation::default());
    assert_eq!(worksheet.evaluation_order().len(), 0);

    // Explicit JSON representations parse with defaults.
    let loaded = parse_doc(&minimal_doc()).unwrap();
    assert_eq!(loaded, worksheet);
}

#[test]
fn header_footer_parsing_optional_fields_and_strict_errors() {
    let mut doc = minimal_doc();
    doc["header_footer"] = json!({
        "header": [
            {"kind": "text", "text": "hello"},
            {"kind": "field", "field": "page_number"},
            {"kind": "math", "statement": {
                "kind": "evaluate",
                "expr": {"kind": "number", "value": 1.0}
            }},
            {"kind": "image",
             "source": {"kind": "path", "path": "img/logo.png"},
             "display_width": 12.0,
             "display_height": 8.0,
             "preserve_aspect_ratio": true}
        ],
        "different_first_page": true,
        "starting_page_number": 2
    });
    let loaded = parse_doc(&doc).unwrap();
    assert_eq!(loaded.header_footer.header.len(), 4);
    assert_eq!(loaded.header_footer.footer, Vec::<HeaderFooterItem>::new());
    assert_eq!(loaded.header_footer.starting_page_number, 2);
    assert_eq!(loaded.header_footer.total_pages_offset, 0);
    assert!(loaded.header_footer.different_first_page);

    for (mutated, path) in [
        (
            {
                let mut d = minimal_doc();
                d["header_footer"] = json!({"extra": true});
                d
            },
            "header_footer.extra",
        ),
        (
            {
                let mut d = minimal_doc();
                d["header_footer"] = json!({"header": [{"kind": "text", "text": "x", "extra": 1}]});
                d
            },
            "header_footer.header[0].extra",
        ),
        (
            {
                let mut d = minimal_doc();
                d["header_footer"] = json!({"header": [{"kind": "field", "field": "nope"}]});
                d
            },
            "header_footer.header[0].field",
        ),
        (
            {
                let mut d = minimal_doc();
                d["header_footer"] = json!({"header": [{"kind": "bogus"}]});
                d
            },
            "header_footer.header[0].kind",
        ),
        (
            {
                let mut d = minimal_doc();
                d["header_footer"] = json!({"starting_page_number": -1});
                d
            },
            "header_footer.starting_page_number",
        ),
        (
            {
                let mut d = minimal_doc();
                d["header_footer"] = json!({"starting_page_number": MAX_PAGE_NUMBER + 1});
                d
            },
            "header_footer.starting_page_number",
        ),
        (
            {
                let mut d = minimal_doc();
                d["header_footer"] = json!({"total_pages_offset": MAX_TOTAL_PAGES_OFFSET + 1});
                d
            },
            "header_footer.total_pages_offset",
        ),
        (
            {
                let mut d = minimal_doc();
                d["header_footer"] = json!({"header": "not-array"});
                d
            },
            "header_footer.header",
        ),
    ] {
        let error = parse_doc(&mutated).unwrap_err();
        if path.ends_with(".kind") {
            assert!(
                matches!(error, McrabError::UnsupportedFeature { .. }),
                "{error:?}"
            );
        } else {
            expect_validation(error, path);
        }
    }

    // Model-level header/footer validation on serialization.
    let mut bad = Worksheet::new("bad hf");
    bad.header_footer.starting_page_number = MAX_PAGE_NUMBER + 1;
    expect_validation(
        to_mcrab_string(&bad).unwrap_err(),
        "header_footer.starting_page_number",
    );
    let mut bad = Worksheet::new("bad hf");
    bad.header_footer.total_pages_offset = MAX_TOTAL_PAGES_OFFSET + 1;
    expect_validation(
        to_mcrab_string(&bad).unwrap_err(),
        "header_footer.total_pages_offset",
    );
    let mut bad = Worksheet::new("bad hf");
    bad.header_footer
        .header
        .push(HeaderFooterItem::text("x".repeat(1024 * 1024 + 1)));
    expect_validation(
        to_mcrab_string(&bad).unwrap_err(),
        "header_footer.header[0].text",
    );
}

#[test]
fn page_presentation_parsing_and_strict_errors() {
    let mut doc = minimal_doc();
    doc["settings"]["page_presentation"] = json!({
        "view_mode": "draft",
        "grid_size": "fine",
        "show_page_frame": true
    });
    let loaded = parse_doc(&doc).unwrap();
    assert_eq!(
        loaded.page_presentation,
        PagePresentation {
            view_mode: PageViewMode::Draft,
            grid_size: GridSize::Fine,
            show_page_frame: true,
            ..PagePresentation::default()
        }
    );
    assert_eq!(PageViewMode::parse("page"), Some(PageViewMode::Page));
    assert_eq!(GridSize::parse("standard"), Some(GridSize::Standard));
    assert_eq!(PageViewMode::parse("bad"), None);
    assert_eq!(GridSize::parse("bad"), None);

    let mut doc = minimal_doc();
    doc["settings"]["page_presentation"] = json!({"view_mode": "bad"});
    expect_validation(
        parse_doc(&doc).unwrap_err(),
        "settings.page_presentation.view_mode",
    );
    let mut doc = minimal_doc();
    doc["settings"]["page_presentation"] = json!({"grid_size": "bad"});
    expect_validation(
        parse_doc(&doc).unwrap_err(),
        "settings.page_presentation.grid_size",
    );
    let mut doc = minimal_doc();
    doc["settings"]["page_presentation"] = json!({"extra": 1});
    expect_validation(
        parse_doc(&doc).unwrap_err(),
        "settings.page_presentation.extra",
    );
    let mut doc = minimal_doc();
    doc["settings"]["page_presentation"] = json!({"show_page_frame": "yes"});
    expect_validation(
        parse_doc(&doc).unwrap_err(),
        "settings.page_presentation.show_page_frame",
    );
}

#[test]
fn image_validation_rejects_bad_base64_signatures_paths_and_sizes() {
    let mut doc = minimal_doc();
    doc["regions"] = json!([{
        "id": 0,
        "page": 0,
        "position": {"x": 0.0, "y": 0.0},
        "kind": "image",
        "source": {"kind": "embedded", "format": "png", "data": "not base64!!!"},
        "display_width": 10.0,
        "display_height": 10.0,
        "preserve_aspect_ratio": true
    }]);
    expect_validation(parse_doc(&doc).unwrap_err(), "regions[0].source.data");

    let mut doc = minimal_doc();
    doc["regions"] = json!([{
        "id": 0,
        "page": 0,
        "position": {"x": 0.0, "y": 0.0},
        "kind": "image",
        "source": {"kind": "embedded", "format": "jpeg", "data": PNG_1X1},
        "display_width": 10.0,
        "display_height": 10.0,
        "preserve_aspect_ratio": true
    }]);
    expect_validation(parse_doc(&doc).unwrap_err(), "regions[0].source.data");

    let mut doc = minimal_doc();
    doc["regions"] = json!([{
        "id": 0,
        "page": 0,
        "position": {"x": 0.0, "y": 0.0},
        "kind": "image",
        "source": {"kind": "embedded", "format": "png", "data": "AAAA"},
        "display_width": 10.0,
        "display_height": 10.0,
        "preserve_aspect_ratio": true
    }]);
    expect_validation(parse_doc(&doc).unwrap_err(), "regions[0].source.data");

    // Oversized encoded payload is rejected before decoding.
    let oversized = "A".repeat(MAX_IMAGE_ENCODED_BYTES + 4);
    let mut doc = minimal_doc();
    doc["regions"] = json!([{
        "id": 0,
        "page": 0,
        "position": {"x": 0.0, "y": 0.0},
        "kind": "image",
        "source": {"kind": "embedded", "format": "png", "data": oversized},
        "display_width": 10.0,
        "display_height": 10.0,
        "preserve_aspect_ratio": true
    }]);
    let error = expect_validation(parse_doc(&doc).unwrap_err(), "regions[0].source.data");
    assert!(error.to_string().contains("exceeds maximum"));

    for bad_path in [
        "",
        "/abs/logo.png",
        "../logo.png",
        "a/../../logo.png",
        "a//logo.png",
        "C:\\logos\\a.png",
        "bad\\..\\escaped.png",
        "line\nbreak.png",
    ] {
        let mut doc = minimal_doc();
        doc["regions"] = json!([{
            "id": 0,
            "page": 0,
            "position": {"x": 0.0, "y": 0.0},
            "kind": "image",
            "source": {"kind": "path", "path": bad_path},
            "display_width": 10.0,
            "display_height": 10.0,
            "preserve_aspect_ratio": true
        }]);
        expect_validation(parse_doc(&doc).unwrap_err(), "regions[0].source.path");
    }

    let mut doc = minimal_doc();
    doc["regions"] = json!([{
        "id": 0,
        "page": 0,
        "position": {"x": 0.0, "y": 0.0},
        "kind": "image",
        "source": {"kind": "path", "path": "ok.png"},
        "display_width": 0.0,
        "display_height": 10.0,
        "preserve_aspect_ratio": true
    }]);
    expect_validation(parse_doc(&doc).unwrap_err(), "regions[0].display_width");

    let mut doc = minimal_doc();
    doc["regions"] = json!([{
        "id": 0,
        "page": 0,
        "position": {"x": 0.0, "y": 0.0},
        "kind": "image",
        "source": {"kind": "path", "path": "ok.png"},
        "display_width": 10.0,
        "display_height": 10.0,
        "preserve_aspect_ratio": true,
        "extra": 1
    }]);
    expect_validation(parse_doc(&doc).unwrap_err(), "regions[0].extra");

    // Model-level validation on serialization, including bad base64 and dims.
    let mut worksheet = Worksheet::new("bad image");
    worksheet.add(
        Position::default(),
        RegionKind::Image(ImageContent {
            source: ImageSource::Embedded {
                format: ImageFormat::Png,
                base64: "bad!!!".into(),
            },
            display_width: 10.0,
            display_height: 10.0,
            preserve_aspect_ratio: true,
        }),
    );
    expect_validation(
        to_mcrab_string(&worksheet).unwrap_err(),
        "regions[0].source.data",
    );

    let mut worksheet = Worksheet::new("bad dims");
    worksheet.add(
        Position::default(),
        RegionKind::Image(ImageContent {
            source: ImageSource::Path("ok.png".into()),
            display_width: f32::NAN,
            display_height: 10.0,
            preserve_aspect_ratio: true,
        }),
    );
    expect_validation(
        to_mcrab_string(&worksheet).unwrap_err(),
        "regions[0].display_width",
    );
}

#[test]
fn area_validation_children_order_and_depth_limits() {
    let mut worksheet = Worksheet::new("area");
    let c1 = worksheet.allocate_region_id().unwrap();
    let c2 = worksheet.allocate_region_id().unwrap();
    worksheet.add(
        Position { x: 0.0, y: 0.0 },
        RegionKind::Area(Area {
            collapsed: true,
            show_border: true,
            height: 40.0,
            locked: false,
            protection_hash: None,
            children: vec![
                text_region(c1, 30.0, "later"),
                text_region(c2, 10.0, "earlier"),
            ],
        }),
    );
    let canonical = assert_round_trip(&worksheet);
    assert!(canonical.contains("\"collapsed\": true"));
    assert!(canonical.contains("\"show_border\": true"));
    let area_id = worksheet.regions()[0].id;
    assert_eq!(
        worksheet
            .evaluation_order()
            .iter()
            .map(|region| region.id)
            .collect::<Vec<_>>(),
        vec![area_id, c2, c1]
    );

    // Invalid heights and protection metadata are rejected.
    let mut bad = Worksheet::new("area");
    bad.add(
        Position::default(),
        RegionKind::Area(Area {
            collapsed: false,
            show_border: false,
            height: -1.0,
            locked: false,
            protection_hash: None,
            children: vec![],
        }),
    );
    expect_validation(to_mcrab_string(&bad).unwrap_err(), "regions[0].height");

    let mut bad = Worksheet::new("area");
    bad.add(
        Position::default(),
        RegionKind::Area(Area {
            collapsed: false,
            show_border: false,
            height: 10.0,
            locked: false,
            protection_hash: Some("h".repeat(MAX_PROTECTION_HASH_LEN + 1)),
            children: vec![],
        }),
    );
    expect_validation(
        to_mcrab_string(&bad).unwrap_err(),
        "regions[0].protection_hash",
    );

    // Duplicate child ID against top-level region is rejected in JSON and model.
    let mut doc = minimal_doc();
    doc["regions"] = json!([{
        "id": 0,
        "page": 0,
        "position": {"x": 0.0, "y": 0.0},
        "kind": "area",
        "collapsed": true,
        "height": 10.0,
        "children": [{
            "id": 0,
            "position": {"x": 0.0, "y": 0.0},
            "kind": "text",
            "text": "dup"
        }]
    }]);
    expect_validation(parse_doc(&doc).unwrap_err(), "regions[0].children[0].id");

    // Nested regions cannot carry top-level page/size keys.
    let mut doc = minimal_doc();
    doc["regions"] = json!([{
        "id": 0,
        "page": 0,
        "position": {"x": 0.0, "y": 0.0},
        "kind": "area",
        "collapsed": false,
        "height": 10.0,
        "children": [{
            "id": 1,
            "page": 0,
            "position": {"x": 0.0, "y": 0.0},
            "kind": "text",
            "text": "nested page"
        }]
    }]);
    expect_validation(parse_doc(&doc).unwrap_err(), "regions[0].children[0].page");

    // Container depth cap is enforced on parse.
    let mut nested =
        json!({"id": 1, "position": {"x": 0.0, "y": 0.0}, "kind": "text", "text": "x"});
    for id in (2..=(MAX_CONTAINER_DEPTH as u64 + 2)).rev() {
        nested = json!({
            "id": id,
            "position": {"x": 0.0, "y": 0.0},
            "kind": "area",
            "collapsed": false,
            "height": 1.0,
            "children": [nested]
        });
    }
    let mut doc = minimal_doc();
    doc["regions"] = json!([{
        "id": 0,
        "page": 0,
        "position": {"x": 0.0, "y": 0.0},
        "kind": "area",
        "collapsed": false,
        "height": 1.0,
        "children": [nested]
    }]);
    let error = parse_doc(&doc).unwrap_err();
    assert!(matches!(error, McrabError::Validation { .. }), "{error:?}");
    assert!(error.to_string().contains("nesting exceeds maximum depth"));
}

#[test]
fn table_solve_block_and_include_validation() {
    let mut doc = minimal_doc();
    doc["regions"] = json!([{
        "id": 0,
        "page": 0,
        "position": {"x": 0.0, "y": 50.0},
        "kind": "page_break"
    }]);
    // Older files with page break markers open without them.
    assert!(parse_doc(&doc).unwrap().regions().is_empty());

    for (columns, rows, expected_path) in [
        (json!([]), json!([]), "regions[0].columns"),
        (
            json!([{"name": "x"}, {"name": "x"}]),
            json!([[1.0, 2.0]]),
            "regions[0].columns[1].name",
        ),
        (
            json!([{"name": "1bad"}]),
            json!([[1.0]]),
            "regions[0].columns[0].name",
        ),
        (
            json!([{"name": "x", "unit": ""}]),
            json!([[1.0]]),
            "regions[0].columns[0].unit",
        ),
        (
            json!([{"name": "x"}]),
            json!([[1.0], [1.0, 2.0]]),
            "regions[0].rows[1]",
        ),
    ] {
        let mut doc = minimal_doc();
        doc["regions"] = json!([{
            "id": 0,
            "page": 0,
            "position": {"x": 0.0, "y": 0.0},
            "kind": "table",
            "columns": columns,
            "rows": rows
        }]);
        let error = parse_doc(&doc).unwrap_err();
        only_assert_validation_path(&error, expected_path);
    }

    // Model-level table caps and non-finite values.
    let mut worksheet = Worksheet::new("bad table");
    worksheet.add(
        Position::default(),
        RegionKind::Table(TableData {
            columns: vec![TableColumn {
                name: "x".into(),
                unit: None,
            }],
            rows: vec![vec![f64::NAN]],
        }),
    );
    expect_validation(
        to_mcrab_string(&worksheet).unwrap_err(),
        "regions[0].rows[0][0]",
    );

    let mut worksheet = Worksheet::new("too many columns");
    worksheet.add(
        Position::default(),
        RegionKind::Table(TableData {
            columns: (0..=MAX_TABLE_COLUMNS)
                .map(|index| TableColumn {
                    name: format!("c{index}"),
                    unit: None,
                })
                .collect(),
            rows: vec![],
        }),
    );
    expect_validation(
        to_mcrab_string(&worksheet).unwrap_err(),
        "regions[0].columns",
    );

    // Solve block role/shape validation.
    let mut doc = minimal_doc();
    doc["regions"] = json!([{
        "id": 0,
        "page": 0,
        "position": {"x": 0.0, "y": 0.0},
        "kind": "solve_block",
        "children": [{
            "role": "bogus",
            "region": {
                "id": 1,
                "position": {"x": 0.0, "y": 0.0},
                "kind": "text",
                "text": "x"
            }
        }]
    }]);
    expect_validation(parse_doc(&doc).unwrap_err(), "regions[0].children[0].role");

    let mut doc = minimal_doc();
    doc["regions"] = json!([{
        "id": 0,
        "page": 0,
        "position": {"x": 0.0, "y": 0.0},
        "kind": "solve_block",
        "children": []
    }]);
    let loaded = parse_doc(&doc).unwrap();
    assert_eq!(
        loaded.regions()[0].kind,
        RegionKind::SolveBlock(SolveBlock { children: vec![] })
    );

    // Include paths must be safe relative `.mcrab` references.
    for bad_path in [
        "",
        "/tmp/lib.mcrab",
        "../lib.mcrab",
        "dir/../lib.mcrab",
        "lib.txt",
        "lib.mcrab\n",
        "C:\\lib.mcrab",
    ] {
        let mut doc = minimal_doc();
        doc["regions"] = json!([{
            "id": 0,
            "page": 0,
            "position": {"x": 0.0, "y": 0.0},
            "kind": "include",
            "path": bad_path
        }]);
        expect_validation(parse_doc(&doc).unwrap_err(), "regions[0].path");
    }

    // Unknown fields on each new kind fail closed.
    for (region, expected_path) in [
        (
            json!({"id":0,"page":0,"position":{"x":0.0,"y":0.0},"kind":"area",
                   "collapsed":false,"height":1.0,"children":[],"extra":1}),
            "regions[0].extra",
        ),
        (
            json!({"id":0,"page":0,"position":{"x":0.0,"y":0.0},"kind":"table",
                   "columns":[{"name":"x"}],"rows":[],"extra":1}),
            "regions[0].extra",
        ),
        (
            json!({"id":0,"page":0,"position":{"x":0.0,"y":0.0},"kind":"solve_block",
                   "children":[],"extra":1}),
            "regions[0].extra",
        ),
        (
            json!({"id":0,"page":0,"position":{"x":0.0,"y":0.0},"kind":"include",
                   "path":"a.mcrab","extra":1}),
            "regions[0].extra",
        ),
    ] {
        let mut doc = minimal_doc();
        doc["regions"] = json!([region]);
        expect_validation(parse_doc(&doc).unwrap_err(), expected_path);
    }
}

fn only_assert_validation_path(error: &McrabError, expected_path: &str) {
    match error {
        McrabError::Validation { path, .. } => {
            assert_eq!(path, expected_path, "unexpected error: {error}");
        }
        other => panic!("expected Validation at {expected_path}, got {other:?}"),
    }
}

#[test]
fn include_resolution_imports_in_order_and_detects_cycles() {
    let dir = TempDir::new("includes");
    let mut leaf = Worksheet::new("leaf");
    let def_id = leaf.add(
        Position { x: 0.0, y: 0.0 },
        RegionKind::Math(Statement::Define {
            name: "g".into(),
            expr: Expr::Number(9.81),
        }),
    );
    let leaf_path = dir.path.join("leaf.mcrab");
    write_mcrab_path(&leaf_path, &leaf).unwrap();

    let mut mid = Worksheet::new("mid");
    mid.add(
        Position { x: 0.0, y: 0.0 },
        RegionKind::Include(IncludeWorksheet {
            path: "leaf.mcrab".into(),
            copy: None,
        }),
    );
    let mid_path = dir.path.join("mid.mcrab");
    write_mcrab_path(&mid_path, &mid).unwrap();

    let mut root = Worksheet::new("root");
    root.add(
        Position { x: 0.0, y: 0.0 },
        RegionKind::Include(IncludeWorksheet {
            path: "mid.mcrab".into(),
            copy: None,
        }),
    );
    root.add(
        Position { x: 0.0, y: 50.0 },
        RegionKind::Math(Statement::Evaluate(Expr::Ident("g".into()))),
    );
    root.add(
        Position { x: 0.0, y: 100.0 },
        RegionKind::Include(IncludeWorksheet {
            path: "mid.mcrab".into(),
            copy: None,
        }),
    );
    root.region_mut(root.regions()[2].id).unwrap().disable_calc = true;

    let resolved = resolve_includes(&root, &dir.path).unwrap();
    assert_eq!(resolved.len(), 2);
    assert_eq!(resolved[0].region.id, def_id);
    assert_eq!(
        resolved[0].source_path.as_deref(),
        Some(fs::canonicalize(&leaf_path).unwrap().as_path())
    );
    assert!(resolved[1].source_path.is_none());
    assert!(matches!(
        resolved[1].region.kind,
        RegionKind::Math(Statement::Evaluate(Expr::Ident(_)))
    ));
    // The disabled include at y=100 was skipped.
    assert_eq!(resolved.len(), 2);

    // resolve_includes_path seeds the root file into cycle detection.
    let root_path = dir.path.join("root.mcrab");
    write_mcrab_path(&root_path, &root).unwrap();
    let from_path = resolve_includes_path(&root_path).unwrap();
    assert_eq!(from_path, resolved);

    // Direct self-include cycle.
    let mut self_cycle = Worksheet::new("self");
    self_cycle.add(
        Position::default(),
        RegionKind::Include(IncludeWorksheet {
            path: "self.mcrab".into(),
            copy: None,
        }),
    );
    let self_path = dir.path.join("self.mcrab");
    write_mcrab_path(&self_path, &self_cycle).unwrap();
    let error = resolve_includes_path(&self_path).unwrap_err();
    match &error {
        McrabError::IncludeCycle { chain } => {
            assert!(chain.len() >= 2);
            assert!(chain[0].ends_with("self.mcrab"));
        }
        other => panic!("expected IncludeCycle, got {other:?}"),
    }
    assert!(error.to_string().contains("circular .mcrab include"));

    // Indirect cycle A -> B -> A.
    let a_path = dir.path.join("a.mcrab");
    let b_path = dir.path.join("b.mcrab");
    let mut a = Worksheet::new("a");
    a.add(
        Position::default(),
        RegionKind::Include(IncludeWorksheet {
            path: "b.mcrab".into(),
            copy: None,
        }),
    );
    let mut b = Worksheet::new("b");
    b.add(
        Position::default(),
        RegionKind::Include(IncludeWorksheet {
            path: "a.mcrab".into(),
            copy: None,
        }),
    );
    write_mcrab_path(&a_path, &a).unwrap();
    write_mcrab_path(&b_path, &b).unwrap();
    let error = resolve_includes_path(&a_path).unwrap_err();
    match &error {
        McrabError::IncludeCycle { chain } => {
            assert_eq!(chain.len(), 3);
            assert!(chain[0].ends_with("a.mcrab"));
            assert!(chain[1].ends_with("b.mcrab"));
            assert!(chain[2].ends_with("a.mcrab"));
        }
        other => panic!("expected IncludeCycle, got {other:?}"),
    }

    // Missing include file maps to Io.
    let mut missing = Worksheet::new("missing");
    missing.add(
        Position::default(),
        RegionKind::Include(IncludeWorksheet {
            path: "nope.mcrab".into(),
            copy: None,
        }),
    );
    let error = resolve_includes(&missing, &dir.path).unwrap_err();
    assert!(matches!(error, McrabError::Io(_)), "{error:?}");
}

#[test]
fn duplicate_container_remaps_nested_child_ids() {
    let mut worksheet = Worksheet::new("duplicate area");
    let c1 = worksheet.allocate_region_id().unwrap();
    let c2 = worksheet.allocate_region_id().unwrap();
    let area_id = worksheet.add(
        Position::default(),
        RegionKind::Area(Area {
            collapsed: false,
            show_border: false,
            height: 20.0,
            locked: false,
            protection_hash: None,
            children: vec![
                text_region(c1, 0.0, "a"),
                math_region(c2, 10.0, Statement::Evaluate(Expr::Number(1.0))),
            ],
        }),
    );
    let copy_id = worksheet.duplicate_region(area_id).unwrap();
    let copy = worksheet.region(copy_id).unwrap();
    let RegionKind::Area(area) = &copy.kind else {
        panic!("expected area");
    };
    let original = match &worksheet.region(area_id).unwrap().kind {
        RegionKind::Area(area) => area,
        _ => unreachable!(),
    };
    assert_eq!(area.children.len(), 2);
    for (old, new) in original.children.iter().zip(&area.children) {
        assert_ne!(old.id, new.id);
    }
    assert_ne!(area.children[0].id, area.children[1].id);
    assert_ne!(area.children[0].id, area_id);
    assert_ne!(area.children[0].id, copy_id);
    assert_round_trip(&worksheet);
}

#[test]
fn included_worksheet_with_new_regions_resolves() {
    let dir = TempDir::new("includes-regions");
    let mut leaf = Worksheet::new("leaf");
    leaf.page_presentation.show_page_frame = true;
    leaf.add(
        Position::default(),
        RegionKind::Table(TableData {
            columns: vec![TableColumn {
                name: "v".into(),
                unit: Some("m/s".into()),
            }],
            rows: vec![vec![1.0], vec![2.0]],
        }),
    );
    let leaf_path = dir.path.join("leaf.mcrab");
    write_mcrab_path(&leaf_path, &leaf).unwrap();

    let mut root = Worksheet::new("root");
    root.add(
        Position::default(),
        RegionKind::Include(IncludeWorksheet {
            path: "leaf.mcrab".into(),
            copy: None,
        }),
    );
    let resolved = resolve_includes(&root, &dir.path).unwrap();
    assert_eq!(resolved.len(), 1);
    assert!(matches!(resolved[0].region.kind, RegionKind::Table(_)));
}
