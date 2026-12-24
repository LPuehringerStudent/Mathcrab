//! Every kind of block can be dragged and nudged, lands where the crosshair is
//! and keeps its size and content on the way.

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use mathcrab_app::app::{GRID_PT, MathcrabApp};
use mathcrab_app::document_regions::{find_region, parent_area_of};
use mathcrab_app::domain::RegionDisplayKind;
use mathcrab_app::render_bridge::Point;
use mathcrab_app::startup::StartupOptions;
use mathcrab_app::worksheet_authoring::MOVE_STEP_PT;
use mathcrab_document::{
    Area, ControlKind, ControlRegion, ImageContent, ImageFormat, ImageSource, IncludeWorksheet,
    MathFormat, PlotRegion, Position, Region, RegionKind, RichTextDocument, Size, SolveBlock,
    SolveBlockChild, SolveBlockRole, TableColumn, TableData, Worksheet, from_mcrab_str,
    to_mcrab_string,
};
use mathcrab_parser::parse_statement;
use mathcrab_plot::PlotKind;

type Ui = Harness<'static, MathcrabApp>;

static NEXT_DIR: AtomicUsize = AtomicUsize::new(0);

fn open(ws: &Worksheet) -> (Ui, PathBuf) {
    let id = NEXT_DIR.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("mathcrab-drag-{}-{id}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join("sheet.mcrab");
    fs::write(&path, to_mcrab_string(ws).unwrap()).unwrap();
    let app = MathcrabApp::with_paths(
        StartupOptions { open: Some(path) },
        Some(dir.join("preferences.conf")),
        Some(dir.join("recovery")),
    );
    assert!(app.status_error().is_none(), "{:?}", app.status_error());
    let mut harness = Harness::builder()
        .with_size(egui::vec2(1280.0, 950.0))
        .with_max_steps(16)
        .allow_missing_glyphs()
        .build_ui_state(
            |ui, app: &mut MathcrabApp| {
                app.show(ui);
            },
            app,
        );
    harness.run();
    (harness, dir)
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

fn solve_block() -> RegionKind {
    let child = |id, role, source| SolveBlockChild {
        role,
        region: region(id, 0.0, 0.0, equation(source)),
    };
    RegionKind::SolveBlock(SolveBlock {
        children: vec![
            child(50, SolveBlockRole::Guess, "x := 1"),
            child(51, SolveBlockRole::Constraint, "x^2 == 4"),
            child(52, SolveBlockRole::Solver, "Find(x)"),
        ],
    })
}

fn area(locked: bool) -> RegionKind {
    RegionKind::Area(Area {
        collapsed: false,
        show_border: true,
        height: 260.0,
        locked,
        protection_hash: None,
        children: vec![region(60, 40.0, 60.0, equation("a := 5"))],
    })
}

fn every_kind() -> Vec<(&'static str, RegionKind)> {
    let png = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";
    let column = |name: &str| TableColumn {
        name: name.into(),
        unit: None,
    };
    vec![
        ("math", equation("k := 3")),
        ("text", RegionKind::Text("Some words".into())),
        (
            "rich text",
            RegionKind::RichText(RichTextDocument::from_plain_text("More words")),
        ),
        ("area", area(false)),
        (
            "image",
            RegionKind::Image(ImageContent {
                source: ImageSource::Embedded {
                    format: ImageFormat::Png,
                    base64: png.into(),
                },
                display_width: 80.0,
                display_height: 60.0,
                preserve_aspect_ratio: true,
            }),
        ),
        (
            "table",
            RegionKind::Table(TableData {
                columns: vec![column("p"), column("q")],
                rows: vec![vec![1.0, 2.0]],
            }),
        ),
        ("solve block", solve_block()),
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
                label: String::new(),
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

/// Compile-time reminder to extend [`every_kind`].
#[allow(dead_code)]
fn is_listed(kind: &RegionKind) {
    match kind {
        RegionKind::Math(_)
        | RegionKind::Text(_)
        | RegionKind::RichText(_)
        | RegionKind::Area(_)
        | RegionKind::Image(_)
        | RegionKind::Table(_)
        | RegionKind::SolveBlock(_)
        | RegionKind::Include(_)
        | RegionKind::Control(_)
        | RegionKind::Plot(_) => {}
    }
}

fn rect(harness: &Ui, id: u64) -> egui::Rect {
    let sheet = harness.state().sheet();
    let label = match sheet.regions.iter().find(|region| region.id == id) {
        Some(region) => region.accessible_label(),
        None => sheet.document_region(id).unwrap().accessible_label(),
    };
    harness.get_by_label(&label).rect()
}

fn selection(harness: &Ui) -> Vec<u64> {
    harness.state().view_model().selection_ids()
}

fn pos(harness: &Ui, id: u64) -> Position {
    let worksheet = &harness.state().document().worksheet;
    find_region(worksheet, id).unwrap().pos
}

fn button(harness: &mut Ui, pos: egui::Pos2, pressed: bool) {
    harness.event(egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    });
    harness.step();
}

fn drag(harness: &mut Ui, start: egui::Pos2, delta: egui::Vec2) {
    harness.hover_at(start);
    harness.step();
    button(harness, start, true);
    for part in [0.3, 0.7, 1.0] {
        harness.hover_at(start + delta * part);
        harness.step();
    }
    button(harness, start + delta, false);
    harness.run();
}

fn press(harness: &mut Ui, key: egui::Key) {
    harness.key_press(key);
    harness.run();
}

fn on_grid(harness: &Ui, at: Position) -> bool {
    let grid = harness.state().page_grid(0);
    let cells = (at.y - grid.origin.y) / grid.cell;
    (cells - cells.round()).abs() < 1e-2
}

/// A point on the edge of a block, where it is taken hold of.
fn edge(rect: egui::Rect) -> egui::Pos2 {
    egui::pos2(rect.left() + 12.0, rect.top())
}

#[test]
fn every_block_is_dragged_and_nudged() {
    for (name, kind) in every_kind() {
        let mut ws = Worksheet::new(name);
        let id = ws.add(Position { x: 100.0, y: 150.0 }, kind.clone());
        let (mut harness, dir) = open(&ws);
        let start = pos(&harness, id);
        let before = harness.state().document().worksheet.clone();
        let from = edge(rect(&harness, id));
        drag(&mut harness, from, egui::vec2(47.0, 91.0));
        let moved = pos(&harness, id);
        assert!(moved.y > start.y + 40.0, "{name}: {moved:?}");
        assert!(on_grid(&harness, moved), "{name}: {moved:?}");
        // Areas span the page.
        let sideways = !matches!(kind, RegionKind::Area(_));
        assert_eq!(moved.x > start.x + 10.0, sideways, "{name}: {moved:?}");
        // Its content came along unchanged.
        let worksheet = &harness.state().document().worksheet;
        assert_eq!(worksheet.region(id).unwrap().kind, before.regions()[0].kind);
        // The arrow keys move it on.
        press(&mut harness, egui::Key::ArrowDown);
        assert_eq!(pos(&harness, id).y, moved.y + MOVE_STEP_PT, "{name}");
        press(&mut harness, egui::Key::ArrowRight);
        assert_eq!(pos(&harness, id).x > moved.x, sideways, "{name}");
        // Everything is undone step by step.
        for _ in 0..if sideways { 3 } else { 2 } {
            harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Z);
            harness.run();
        }
        assert_eq!(pos(&harness, id), start, "{name}");
        fs::remove_dir_all(dir).unwrap();
    }
}

#[test]
fn an_equation_takes_its_solve_block_along() {
    let mut ws = Worksheet::new("block");
    let id = ws.add(Position { x: 100.0, y: 150.0 }, solve_block());
    let child = match &ws.region(id).unwrap().kind {
        RegionKind::SolveBlock(block) => block.children[1].region.id,
        _ => unreachable!(),
    };
    let (mut harness, dir) = open(&ws);
    let (block, equation) = (rect(&harness, id), rect(&harness, child));
    drag(&mut harness, equation.center(), egui::vec2(47.0, 91.0));
    let moved = rect(&harness, id).min - block.min;
    assert!(moved.x > 10.0 && moved.y > 40.0, "{moved:?}");
    let along = rect(&harness, child).min - equation.min;
    assert!((along - moved).length() < 0.1, "{along:?} {moved:?}");
    assert_eq!(selection(&harness), vec![id]);
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_solve_block_has_room_for_its_result() {
    let mut ws = Worksheet::new("result");
    ws.add(Position { x: 100.0, y: 150.0 }, solve_block());
    let (harness, dir) = open(&ws);
    let solver = harness.state().sheet().regions.last().unwrap().clone();
    let RegionDisplayKind::Math { layout, .. } = &solver.kind else {
        panic!("{:?}", solver.kind);
    };
    let mathcrab_render::LayoutBox::Row(row) = &layout.body else {
        panic!("the result follows the solver: {:?}", layout.body);
    };
    assert_eq!(row.children.len(), 3, "solver, equals sign and result");
    assert!(
        solver.bounds.width >= layout.body.width().0,
        "{:?}",
        solver.bounds
    );
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn an_area_goes_over_another_one_but_not_into_it() {
    let mut ws = Worksheet::new("areas");
    let empty = |height| {
        RegionKind::Area(Area {
            collapsed: false,
            show_border: true,
            height,
            locked: false,
            protection_hash: None,
            children: Vec::new(),
        })
    };
    let first = ws.add(Position { x: 72.0, y: 90.0 }, empty(80.0));
    let second = ws.add(Position { x: 72.0, y: 200.0 }, empty(200.0));
    let (mut harness, dir) = open(&ws);
    let from = edge(rect(&harness, first));
    drag(&mut harness, from, egui::vec2(0.0, 200.0));
    let worksheet = &harness.state().document().worksheet;
    assert_eq!(worksheet.regions().len(), 2);
    assert!(worksheet.region(first).unwrap().pos.y > 200.0);
    assert!(worksheet.region(second).is_some());
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn the_inside_of_an_area_selects_and_a_locked_one_stays_as_it_is() {
    for locked in [false, true] {
        let mut ws = Worksheet::new("area");
        let id = ws.add(Position { x: 72.0, y: 100.0 }, area(locked));
        let (mut harness, dir) = open(&ws);
        let start = pos(&harness, id);
        let child = pos(&harness, 60);
        // From the free space around the equation: a rubber band.
        let inner = rect(&harness, 60);
        let from = inner.right_bottom() + egui::vec2(60.0, 50.0);
        drag(&mut harness, from, inner.min - from - egui::vec2(8.0, 8.0));
        assert_eq!(pos(&harness, id), start);
        assert_eq!(selection(&harness), vec![60]);
        // What is inside a locked area cannot be moved.
        press(&mut harness, egui::Key::Escape);
        let from = edge(rect(&harness, 60));
        drag(&mut harness, from, egui::vec2(50.0, 40.0));
        assert_eq!(pos(&harness, 60) == child, locked);
        fs::remove_dir_all(dir).unwrap();
    }
}

#[test]
fn a_plot_keeps_its_size_when_it_goes_into_an_area_and_out_again() {
    let mut ws = Worksheet::new("size");
    let size = Size {
        width: 210.0,
        height: 130.0,
    };
    let area_id = ws.add(Position { x: 72.0, y: 90.0 }, area(false));
    let plot = ws.add(
        Position { x: 72.0, y: 420.0 },
        RegionKind::Plot(PlotRegion::xy()),
    );
    ws.set_region_size(plot, Some(size));
    let (mut harness, dir) = open(&ws);
    let from = edge(rect(&harness, plot));
    let inside = rect(&harness, area_id).min + egui::vec2(200.0, 100.0);
    drag(&mut harness, from, inside - from);
    let worksheet = harness.state().document().worksheet.clone();
    assert_eq!(parent_area_of(&worksheet, plot), Some(area_id));
    assert_eq!(worksheet.region_size(plot), Some(size));
    // The file keeps the size of what is inside an area, too.
    let saved = from_mcrab_str(&to_mcrab_string(&worksheet).unwrap()).unwrap();
    assert_eq!(saved.region_size(plot), Some(size));
    // It can be nudged inside, and leaves with its size.
    let start = pos(&harness, plot);
    press(&mut harness, egui::Key::ArrowRight);
    assert_eq!(pos(&harness, plot).x, start.x + MOVE_STEP_PT);
    let from = edge(rect(&harness, plot));
    let below = rect(&harness, area_id).left_bottom() + egui::vec2(100.0, 60.0);
    drag(&mut harness, from, below - from);
    let worksheet = &harness.state().document().worksheet;
    let outside = worksheet
        .regions()
        .iter()
        .find(|region| matches!(region.kind, RegionKind::Plot(_)))
        .unwrap();
    assert_eq!(worksheet.region_size(outside.id), Some(size));
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn new_blocks_land_at_the_crosshair() {
    let mut ws = Worksheet::new("insert");
    ws.add(Position { x: 72.0, y: 500.0 }, equation("last := 1"));
    let at = |harness: &mut Ui, x: f32, y: f32| {
        let app = harness.state_mut();
        let origin = app.sheet().page_origin(0);
        let point = Point {
            x: origin.x + x,
            y: origin.y + y,
        };
        app.set_insertion_at_doc_point(point).unwrap().pos
    };
    type Insert = fn(&mut MathcrabApp) -> Option<u64>;
    let inserts: [(&str, Insert); 3] = [
        ("solve block", MathcrabApp::insert_solve_block),
        ("table", MathcrabApp::insert_input_table),
        ("plot", |app| app.create_plot_on_current_page(PlotKind::Xy)),
    ];
    for (name, insert) in inserts {
        let (mut harness, dir) = open(&ws);
        let mark = at(&mut harness, 180.0, 160.0);
        let id = insert(harness.state_mut()).unwrap();
        harness.run();
        assert_eq!(pos(&harness, id), mark, "{name}");
        press(&mut harness, egui::Key::Escape);
        press(&mut harness, egui::Key::Escape);
        // At the end of the page there is still room above the mark.
        at(&mut harness, 330.0, 700.0);
        let id = insert(harness.state_mut()).unwrap();
        harness.run();
        let app = harness.state();
        assert_eq!(app.document().worksheet.region_page(id), Some(0), "{name}");
        let grid = app.page_grid(0);
        assert!((pos(&harness, id).x - grid.origin.x) > GRID_PT, "{name}");
        fs::remove_dir_all(dir).unwrap();
    }
    // An area only takes the height.
    let (mut harness, dir) = open(&ws);
    let mark = at(&mut harness, 180.0, 160.0);
    let id = harness.state_mut().insert_collapsible_area().unwrap();
    assert_eq!(pos(&harness, id).y, mark.y);
    fs::remove_dir_all(dir).unwrap();
}
