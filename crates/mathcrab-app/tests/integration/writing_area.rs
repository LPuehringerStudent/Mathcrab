//! Only headers and footers are in the page margins. Blocks stay between them
//! however they are moved, resized, pasted or typed, and a file that has blocks
//! in its margins is opened with smaller margins.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use mathcrab_app::app::MathcrabApp;
use mathcrab_app::page_setup::{MarginPreset, Margins, PageSetup};
use mathcrab_app::startup::StartupOptions;
use mathcrab_app::worksheet_authoring::RegionTool;
use mathcrab_document::{
    Area, ControlKind, ControlRegion, ImageContent, ImageFormat, ImageSource, IncludeWorksheet,
    MathFormat, PageMargins, PlotRegion, Position, Region, RegionKind, RichTextDocument, Size,
    SolveBlock, SolveBlockChild, SolveBlockRole, TableColumn, TableData, Worksheet,
    read_mcrab_path, to_mcrab_string,
};
use mathcrab_parser::parse_statement;

static NEXT_DIR: AtomicUsize = AtomicUsize::new(0);

struct Sheet {
    app: MathcrabApp,
    dir: PathBuf,
}

impl Drop for Sheet {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

fn app_in(dir: &Path, open: Option<PathBuf>) -> MathcrabApp {
    let app = MathcrabApp::with_paths(
        StartupOptions { open },
        Some(dir.join("preferences.conf")),
        Some(dir.join("recovery")),
    );
    assert!(app.status_error().is_none(), "{:?}", app.status_error());
    app
}

fn open(ws: &Worksheet) -> Sheet {
    let id = NEXT_DIR.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("mathcrab-margins-{}-{id}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join("sheet.mcrab");
    fs::write(&path, to_mcrab_string(ws).unwrap()).unwrap();
    Sheet {
        app: app_in(&dir, Some(path)),
        dir,
    }
}

/// A worksheet whose margins have been checked, as saved by the app.
fn blank() -> Worksheet {
    let mut ws = Worksheet::new("Margins");
    ws.page_margins = Some(PageMargins::uniform(72.0));
    ws.margins_fitted = true;
    ws
}

fn region(id: u64, x: f32, y: f32, kind: RegionKind) -> Region {
    Region {
        id,
        pos: Position { x, y },
        kind,
        disable_calc: false,
        show_border: false,
        optimize: false,
        display_unit: None,
        result_format: None,
        math_format: MathFormat::default(),
        tag: None,
    }
}

fn equation(source: &str) -> RegionKind {
    RegionKind::Math(parse_statement(source).unwrap())
}

fn long_sum(terms: usize) -> String {
    let terms: Vec<String> = (0..terms).map(|n| format!("alpha{n}")).collect();
    format!("total := {}", terms.join(" + "))
}

fn every_kind() -> Vec<(&'static str, RegionKind)> {
    let png = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";
    let column = |name: String| TableColumn { name, unit: None };
    let child = |id, role, source: &str| SolveBlockChild {
        role,
        region: region(id, 0.0, 0.0, equation(source)),
    };
    let text = "Some words that go on for a while, so that they need several lines. ".repeat(4);
    vec![
        ("math", equation("k := 3")),
        ("wide math", equation(&long_sum(40))),
        ("text", RegionKind::Text(text.clone())),
        (
            "rich text",
            RegionKind::RichText(RichTextDocument::from_plain_text(&text)),
        ),
        (
            "area",
            RegionKind::Area(Area {
                collapsed: false,
                show_border: true,
                height: 200.0,
                locked: false,
                protection_hash: None,
                children: vec![
                    region(60, 40.0, 60.0, equation("a := 5")),
                    region(61, 400.0, 90.0, equation(&long_sum(30))),
                ],
            }),
        ),
        (
            "image",
            RegionKind::Image(ImageContent {
                source: ImageSource::Embedded {
                    format: ImageFormat::Png,
                    base64: png.into(),
                },
                display_width: 900.0,
                display_height: 300.0,
                preserve_aspect_ratio: true,
            }),
        ),
        (
            "table",
            RegionKind::Table(TableData {
                columns: (0..9).map(|n| column(format!("p{n}"))).collect(),
                rows: vec![vec![1.0; 9]; 3],
            }),
        ),
        (
            "solve block",
            RegionKind::SolveBlock(SolveBlock {
                children: vec![
                    child(50, SolveBlockRole::Guess, "x := 1"),
                    child(
                        51,
                        SolveBlockRole::Constraint,
                        &format!("x == {}", &long_sum(30)[9..]),
                    ),
                    child(52, SolveBlockRole::Solver, "Find(x)"),
                ],
            }),
        ),
        (
            "include",
            RegionKind::Include(IncludeWorksheet {
                path: "other.mcrab".into(),
                copy: None,
            }),
        ),
        (
            "control",
            RegionKind::Control(ControlRegion {
                variable: "c".into(),
                label: "Choice".into(),
                hide_name: false,
                kind: ControlKind::CheckBox {
                    checked: true,
                    as_number: false,
                    on: 1.0,
                    off: 0.0,
                    unit: None,
                },
            }),
        ),
        ("plot", RegionKind::Plot(PlotRegion::xy())),
    ]
}

/// Blocks that reach into a margin, as `(id, side, by how much)`.
fn outside(app: &MathcrabApp) -> Vec<(u64, &'static str, f32)> {
    let ws = &app.document().worksheet;
    let margins = ws.page_margins.unwrap();
    let mut found = Vec::new();
    for at in app.sheet().layout.placements.values() {
        let page = ws.pages[at.page];
        for (side, over) in [
            ("left", margins.left - at.pos.x),
            ("top", margins.top - at.pos.y),
            (
                "right",
                at.pos.x + at.bounds.width - (page.width - margins.right),
            ),
            (
                "bottom",
                at.pos.y + at.bounds.height - (page.height - margins.bottom),
            ),
        ] {
            if over > 0.1 && !at.hidden {
                found.push((at.id, side, over));
            }
        }
    }
    found
}

#[test]
fn no_block_can_be_moved_into_a_margin() {
    for (name, kind) in every_kind() {
        let mut ws = blank();
        ws.add_page(ws.pages[0]);
        let id = ws.add(Position { x: 100.0, y: 100.0 }, kind);
        let mut sheet = open(&ws);
        let app = &mut sheet.app;
        assert_eq!(outside(app), [], "{name} on opening");
        for (dx, dy) in [
            (5000.0, 0.0),
            (0.0, 5000.0),
            (0.0, 5000.0),
            (0.0, 5000.0),
            (-5000.0, 0.0),
            (0.0, -5000.0),
            (0.0, -5000.0),
            (0.0, -5000.0),
            (300.0, 300.0),
        ] {
            assert!(app.select_region(id));
            app.move_selected_by(dx, dy);
            assert_eq!(outside(app), [], "{name} moved by {dx}, {dy}");
        }
    }
}

#[test]
fn no_block_can_be_resized_into_a_margin() {
    for (name, kind) in every_kind() {
        let mut ws = blank();
        let id = ws.add(Position { x: 200.0, y: 200.0 }, kind);
        let mut sheet = open(&ws);
        let app = &mut sheet.app;
        let before = app.sheet().layout.placement(id).unwrap().pos;
        assert!(app.select_region(id));
        for (dw, dh) in [(5000.0, 0.0), (0.0, 5000.0), (10.0, 10.0)] {
            app.resize_selected_by(dw, dh);
            assert_eq!(outside(app), [], "{name} resized by {dw}, {dh}");
            // The corner stops at the margin; the block does not slide away.
            let now = app.sheet().layout.placement(id).unwrap().pos;
            assert_eq!(now, before, "{name}");
        }
    }
}

#[test]
fn sizes_and_positions_from_a_file_are_kept_between_the_margins() {
    for (name, kind) in every_kind() {
        let mut ws = blank();
        let id = ws.add(Position { x: 560.0, y: 770.0 }, kind);
        ws.set_region_size(
            id,
            Some(Size {
                width: 2000.0,
                height: 2000.0,
            }),
        );
        let sheet = open(&ws);
        let left: Vec<_> = outside(&sheet.app)
            .into_iter()
            .filter(|(_, side, _)| *side != "bottom" || name == "image" || name == "plot")
            .collect();
        assert_eq!(left, [], "{name}");
        assert_eq!(
            sheet.app.document().worksheet.page_margins,
            Some(PageMargins::uniform(72.0)),
            "checked margins are not touched"
        );
    }
}

#[test]
fn math_that_grows_while_typing_stays_inside() {
    let mut sheet = open(&blank());
    let app = &mut sheet.app;
    let id = app
        .create_region(RegionTool::Math, 0, Position { x: 300.0, y: 100.0 })
        .unwrap();
    assert!(app.edit_selected());
    assert!(app.editor_mut().insert_text("beta"));
    for _ in 0..40 {
        assert!(app.editor_mut().insert_text("+gamma"));
        app.refresh_sheet();
        assert_eq!(outside(app), []);
    }
    let layout = &app.sheet().layout;
    assert!(layout.placement(id).unwrap().pos.x < 74.0);
    let look = (app.sheet().regions.iter())
        .find(|region| region.id == id)
        .unwrap()
        .math_look();
    assert!(look.font_size() < 12.0, "{}", look.font_size());
}

#[test]
fn wide_math_does_not_slide_over_the_block_beside_it() {
    let mut ws = blank();
    let label = ws.add(Position { x: 72.0, y: 100.0 }, equation("width := 3"));
    let wide = ws.add(Position { x: 200.0, y: 100.0 }, equation(&long_sum(7)));
    let sheet = open(&ws);
    assert_eq!(outside(&sheet.app), []);
    let layout = &sheet.app.sheet().layout;
    let (label, wide) = (
        layout.placement(label).unwrap(),
        layout.placement(wide).unwrap(),
    );
    assert!(label.pos.x + label.bounds.width <= wide.pos.x);
}

#[test]
fn larger_margins_push_blocks_in_and_undo_brings_them_back() {
    let mut ws = blank();
    let id = ws.add(Position { x: 72.0, y: 72.0 }, equation("k := 3"));
    let mut sheet = open(&ws);
    let app = &mut sheet.app;
    let setup = PageSetup {
        margins: MarginPreset::Wide.margins(PageSetup::default().size),
        ..PageSetup::default()
    };
    assert!(app.update_page_setup(setup, true));
    assert_eq!(outside(app), []);
    assert!(app.sheet().layout.placement(id).unwrap().pos.x > 130.0);
    assert!(app.undo());
    assert_eq!(app.sheet().layout.placement(id).unwrap().pos.x, 72.0);
}

#[test]
fn a_file_with_blocks_in_its_margins_opens_with_smaller_ones() {
    let mut ws = Worksheet::new("Old file");
    ws.page_margins = Some(PageMargins::uniform(72.0));
    let corner = ws.add(Position { x: 50.4, y: 30.0 }, equation("a := 1"));
    let right = ws.add(Position { x: 500.0, y: 200.0 }, equation("b := 1"));
    let mut sheet = open(&ws);
    let app = &mut sheet.app;
    let stored = |app: &MathcrabApp, id| app.sheet().layout.placement(id).unwrap().pos;
    // Everything moved along with the quarter square of the side margins.
    for (id, x, y) in [(corner, 46.8, 30.0), (right, 496.4, 200.0)] {
        let at = stored(app, id);
        assert!((at.x - x).abs() < 0.01 && at.y == y, "{at:?}");
    }
    assert_eq!(outside(app), []);
    assert!(!app.document().dirty, "opening is no change");
    let margins = app.document().worksheet.page_margins.unwrap();
    // Two squares less, and the half square that is left over is split.
    assert!((margins.left - (72.0 - 2.0 * 14.4 - 3.6)).abs() < 0.01);
    assert_eq!(margins.right, margins.left);
    assert!((margins.top - (72.0 - 3.0 * 14.4)).abs() < 0.01);
    assert_eq!(margins.bottom, 72.0);

    // The next time nothing is adjusted any more, not even for a long result.
    let path = sheet.dir.join("saved.mcrab");
    assert!(sheet.app.save_to_path(&path));
    let mut saved = read_mcrab_path(&path).unwrap();
    assert!(saved.margins_fitted);
    saved.add(Position { x: 72.0, y: 300.0 }, equation(&long_sum(40)));
    fs::write(&path, to_mcrab_string(&saved).unwrap()).unwrap();
    let again = app_in(&sheet.dir, Some(path));
    assert_eq!(again.document().worksheet.page_margins, Some(margins));
    assert_eq!(outside(&again), []);
}

#[test]
fn a_block_that_hangs_over_the_edge_does_not_cost_the_margin() {
    let mut ws = Worksheet::new("Old file");
    ws.page_margins = Some(PageMargins::uniform(72.0));
    ws.add(Position { x: 72.0, y: 72.0 }, equation(&long_sum(40)));
    let sheet = open(&ws);
    let margins = sheet.app.document().worksheet.page_margins.unwrap();
    assert_eq!(margins.top, 72.0);
    // Only the half square that is left over.
    assert!((margins.left - 68.4).abs() < 0.01);
    assert_eq!(margins.right, margins.left);
    assert_eq!(outside(&sheet.app), []);
}

#[test]
fn side_margins_open_equal_and_top_and_bottom_separate() {
    let own = PageMargins {
        top: 72.0,
        right: 40.0,
        bottom: 100.0,
        left: 90.0,
    };
    let blocks: [&[(f32, f32)]; 5] = [
        &[],
        &[(200.0, 200.0)],
        &[(20.0, 200.0)],
        &[(560.0, 200.0)],
        &[(200.0, 10.0), (3.0, 300.0)],
    ];
    for places in blocks {
        let mut ws = Worksheet::new("Old file");
        ws.page_margins = Some(own);
        for &(x, y) in places {
            ws.add(Position { x, y }, equation("a := 1"));
        }
        let sheet = open(&ws);
        let margins = sheet.app.document().worksheet.page_margins.unwrap();
        assert_eq!(margins.left, margins.right, "{places:?}");
        assert!(margins.left <= 47.2, "{places:?}: {margins:?}");
        let top_is_used = places.iter().any(|&(_, y)| y < 72.0);
        assert_eq!(margins.top < 60.0, top_is_used, "{places:?}");
        assert!(margins.bottom > 90.0, "{places:?}: {margins:?}");
        assert_eq!(outside(&sheet.app), [], "{places:?}");
    }
}

#[test]
fn a_block_that_grows_over_the_end_of_the_page_goes_on_the_next_one() {
    let mut ws = blank();
    ws.add(Position { x: 72.0, y: 640.0 }, equation("a := 1/2"));
    let mut sheet = open(&ws);
    let app = &mut sheet.app;
    let id = app
        .create_region(RegionTool::Math, 0, Position { x: 72.0, y: 685.0 })
        .unwrap();
    assert!(app.edit_selected());
    assert!(app.editor_mut().insert_text("b := 1/(2+1/(3+1/4))"));
    app.refresh_sheet();
    assert_eq!(outside(app), []);
    assert_eq!(app.document().worksheet.region_page(id), Some(0));
    // Selecting something ends the editing.
    assert!(app.select_region(id));
    app.move_selected_by(0.0, 0.0);
    assert_eq!(app.document().worksheet.region_page(id), Some(1));
    assert_eq!(outside(app), []);
    assert!(app.undo());
    assert_eq!(app.document().worksheet.pages.len(), 1);
}

#[test]
fn margins_of_a_worksheet_win_over_the_default() {
    let ws = blank();
    let own = Margins::of_worksheet(&ws, Margins::uniform(10.0));
    assert_eq!(own, Margins::uniform(72.0));
    let none = Worksheet::new("None");
    let fallback = Margins::of_worksheet(&none, Margins::uniform(10.0));
    assert_eq!(fallback, Margins::uniform(10.0));
}
