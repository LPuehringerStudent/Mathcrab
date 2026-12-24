//! Headless tests for region chrome, pointer moves, multi-region operations and
//! the blank-canvas crosshair.

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use mathcrab_app::app::{GRID_PT, MathcrabApp};
use mathcrab_app::page_setup::{PageOrientation, PageSetup, PageSize};
use mathcrab_app::startup::StartupOptions;
use mathcrab_document::{PageMargins, Position, RegionKind, Worksheet, to_mcrab_string};
use mathcrab_parser::parse_statement;

type Ui = Harness<'static, MathcrabApp>;

static NEXT_DIR: AtomicUsize = AtomicUsize::new(0);

/// Open a worksheet whose margins are settled, so that nothing is adjusted.
/// Its grid lines are at multiples of a square.
fn open(ws: &Worksheet) -> (Ui, PathBuf) {
    let mut ws = ws.clone();
    if !ws.regions().is_empty() {
        ws.margins_fitted = true;
        ws.page_margins = Some(PageMargins {
            right: 79.2,
            ..PageMargins::uniform(72.0)
        });
    }
    open_file(&ws)
}

fn open_file(ws: &Worksheet) -> (Ui, PathBuf) {
    let id = NEXT_DIR.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("mathcrab-canvas-{}-{id}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join("sheet.mcrab");
    fs::write(&path, to_mcrab_string(ws).unwrap()).unwrap();
    let app = MathcrabApp::with_paths(
        StartupOptions { open: Some(path) },
        Some(dir.join("preferences.conf")),
        Some(dir.join("recovery")),
    );
    assert!(app.status_error().is_none());
    let mut harness = Harness::builder()
        .with_size(egui::vec2(1280.0, 950.0))
        .with_pixels_per_point(2.0)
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

fn math(ws: &mut Worksheet, x: f32, y: f32, source: &str) -> u64 {
    ws.add(
        Position { x, y },
        RegionKind::Math(parse_statement(source).unwrap()),
    )
}

fn button(harness: &mut Ui, pos: egui::Pos2, pressed: bool, modifiers: egui::Modifiers) {
    harness.event(egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers,
    });
    harness.step();
}

fn hover(harness: &mut Ui, pos: egui::Pos2) {
    harness.hover_at(pos);
    harness.step();
}

fn click(harness: &mut Ui, pos: egui::Pos2) {
    click_with(harness, pos, egui::Modifiers::NONE);
}

fn click_with(harness: &mut Ui, pos: egui::Pos2, modifiers: egui::Modifiers) {
    hover(harness, pos);
    button(harness, pos, true, modifiers);
    button(harness, pos, false, modifiers);
    harness.run();
}

/// Press at `start` and move by `delta`, leaving the button down.
fn begin_drag(harness: &mut Ui, start: egui::Pos2, delta: egui::Vec2) {
    hover(harness, start);
    button(harness, start, true, egui::Modifiers::NONE);
    hover(harness, start + delta * 0.5);
    hover(harness, start + delta);
}

fn drag(harness: &mut Ui, start: egui::Pos2, delta: egui::Vec2) {
    begin_drag(harness, start, delta);
    button(harness, start + delta, false, egui::Modifiers::NONE);
    harness.run();
}

fn press(harness: &mut Ui, key: egui::Key) {
    harness.key_press(key);
    harness.run();
}

fn undo(harness: &mut Ui) {
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Z);
    harness.run();
}

fn pos(harness: &Ui, id: u64) -> Position {
    harness.state().document().worksheet.region(id).unwrap().pos
}

fn rect(harness: &Ui, id: u64) -> egui::Rect {
    harness
        .get_by_label_contains(&format!("Math region {id}:"))
        .rect()
}

fn count(harness: &Ui) -> usize {
    harness.state().document().worksheet.regions().len()
}

fn select(harness: &mut Ui, ids: &[u64]) {
    assert!(harness.state_mut().select_regions(ids.iter().copied()));
    harness.run();
}

fn cursor(harness: &Ui) -> egui::CursorIcon {
    harness.output().platform_output.cursor_icon
}

fn on_grid(value: f32) -> bool {
    let cells = value / GRID_PT;
    (cells - cells.round()).abs() < 1e-3
}

fn near(a: Position, b: Position) -> bool {
    (a.x - b.x).abs() < 0.05 && (a.y - b.y).abs() < 0.05
}

#[test]
fn dragging_just_outside_a_tiny_region_moves_it_onto_the_grid() {
    let mut ws = Worksheet::new("Tiny");
    let id = math(&mut ws, 144.0, 144.0, "x");
    let (mut harness, dir) = open(&ws);
    let start = rect(&harness, id).left_center() - egui::vec2(6.0, 0.0);
    drag(&mut harness, start, egui::vec2(83.0, 47.0));
    let moved = pos(&harness, id);
    let zoom = harness.state().view_model().view.zoom();
    assert!(on_grid(moved.x) && on_grid(moved.y), "{moved:?}");
    assert!((moved.x - 144.0 - 83.0 / zoom).abs() <= GRID_PT * 0.5 + 0.01);
    assert!((moved.y - 144.0 - 47.0 / zoom).abs() <= GRID_PT * 0.5 + 0.01);
    assert_eq!(harness.state().editing_region(), None);
    undo(&mut harness);
    assert_eq!(pos(&harness, id), Position { x: 144.0, y: 144.0 });
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn alt_drops_a_region_without_snapping() {
    let mut ws = Worksheet::new("Alt");
    let id = math(&mut ws, 144.0, 144.0, "x");
    let (mut harness, dir) = open(&ws);
    let start = rect(&harness, id).left_center() - egui::vec2(6.0, 0.0);
    let delta = egui::vec2(83.0, 47.0);
    begin_drag(&mut harness, start, delta);
    button(&mut harness, start + delta, false, egui::Modifiers::ALT);
    harness.run();
    let zoom = harness.state().view_model().view.zoom();
    let expected = Position {
        x: 144.0 + 83.0 / zoom,
        y: 144.0 + 47.0 / zoom,
    };
    assert!(near(pos(&harness, id), expected), "{:?}", pos(&harness, id));
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn dragging_the_band_while_editing_commits_the_edit_and_moves() {
    let mut ws = Worksheet::new("Editing");
    let id = math(&mut ws, 144.0, 144.0, "x");
    let (mut harness, dir) = open(&ws);
    let center = rect(&harness, id).center();
    click(&mut harness, center);
    assert_eq!(harness.state().editing_region(), Some(id));
    harness.key_press(egui::Key::End);
    harness.run();
    harness.event(egui::Event::Text("+1".into()));
    harness.run();
    let source = harness
        .state()
        .editor()
        .active_source()
        .unwrap()
        .to_string();
    assert_ne!(source, "x");

    let start = rect(&harness, id).center_top() - egui::vec2(0.0, 6.0);
    drag(&mut harness, start, egui::vec2(60.0, 60.0));
    assert_eq!(harness.state().editing_region(), None);
    assert_eq!(harness.state().editor().region_source(id), Some(&*source));
    assert!(pos(&harness, id).x > 160.0);
    // The move is one undo step and leaves the typed text alone.
    undo(&mut harness);
    assert_eq!(pos(&harness, id), Position { x: 144.0, y: 144.0 });
    assert_eq!(harness.state().editor().region_source(id), Some(&*source));
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn dragging_a_new_empty_region_keeps_it_and_returns_to_editing() {
    let (mut harness, dir) = open(&Worksheet::new("Empty"));
    let id = harness
        .state_mut()
        .create_region(
            mathcrab_app::worksheet_authoring::RegionTool::Math,
            0,
            Position { x: 144.0, y: 144.0 },
        )
        .unwrap();
    harness.run();
    let start = rect(&harness, id).left_center() - egui::vec2(6.0, 0.0);
    drag(&mut harness, start, egui::vec2(75.0, 0.0));
    assert!(pos(&harness, id).x > 160.0);
    assert_eq!(harness.state().editing_region(), Some(id));
    press(&mut harness, egui::Key::Escape);
    assert_eq!(count(&harness), 0, "an abandoned empty region is removed");
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn escape_cancels_a_drag_and_restores_every_region() {
    let mut ws = Worksheet::new("Cancel");
    let a = math(&mut ws, 100.0, 144.0, "x");
    let b = math(&mut ws, 200.0, 190.0, "y");
    let (mut harness, dir) = open(&ws);
    select(&mut harness, &[a, b]);
    let start = rect(&harness, a).left_center() - egui::vec2(6.0, 0.0);
    let delta = egui::vec2(90.0, 70.0);
    begin_drag(&mut harness, start, delta);
    assert_ne!(pos(&harness, a).x, 100.0);
    assert_ne!(pos(&harness, b).x, 200.0);
    harness.key_press(egui::Key::Escape);
    harness.step();
    hover(&mut harness, start + delta * 1.5);
    button(
        &mut harness,
        start + delta * 1.5,
        false,
        egui::Modifiers::NONE,
    );
    harness.run();
    assert_eq!(pos(&harness, a), Position { x: 100.0, y: 144.0 });
    assert_eq!(pos(&harness, b), Position { x: 200.0, y: 190.0 });
    assert_eq!(harness.state().view_model().selection_ids(), vec![a, b]);
    assert!(!harness.state().document().dirty);
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn clicking_the_band_never_moves_the_region() {
    let mut ws = Worksheet::new("Band click");
    let id = math(&mut ws, 100.0, 100.0, "x");
    let (mut harness, dir) = open(&ws);
    let band = |harness: &Ui| rect(harness, id).left_center() - egui::vec2(6.0, 0.0);
    let at = band(&harness);
    click(&mut harness, at);
    assert_eq!(harness.state().view_model().selection_ids(), vec![id]);
    assert_eq!(harness.state().editing_region(), None);
    // Let the double-click window pass.
    harness.input_mut().time = Some(harness.ctx.input(|input| input.time) + 2.0);
    harness.run();
    click(&mut harness, at);
    assert_eq!(harness.state().editing_region(), Some(id));
    let at = band(&harness);
    click(&mut harness, at);
    assert_eq!(harness.state().editing_region(), Some(id));
    assert_eq!(pos(&harness, id), Position { x: 100.0, y: 100.0 });
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn single_click_places_the_caret_and_double_click_selects() {
    let mut ws = Worksheet::new("Caret");
    let id = math(&mut ws, 144.0, 144.0, "alpha + beta");
    let (mut harness, dir) = open(&ws);
    let area = rect(&harness, id);
    let left = egui::pos2(area.min.x + 9.0, area.center().y);
    click(&mut harness, left);
    assert_eq!(harness.state().editing_region(), Some(id));
    let first = harness.state().struct_editor().unwrap().cursor().clone();
    assert!(!first.has_selection());

    let area = rect(&harness, id);
    let right = egui::pos2(area.max.x - 9.0, area.center().y);
    click(&mut harness, right);
    let second = harness.state().struct_editor().unwrap().cursor().clone();
    assert_ne!(first.path, second.path, "the caret follows the click");
    assert!(!second.has_selection());

    press(&mut harness, egui::Key::Escape);
    harness.input_mut().time = Some(harness.ctx.input(|input| input.time) + 2.0);
    harness.run();
    let area = rect(&harness, id);
    let left = egui::pos2(area.min.x + 12.0, area.center().y);
    hover(&mut harness, left);
    for _ in 0..2 {
        button(&mut harness, left, true, egui::Modifiers::NONE);
        button(&mut harness, left, false, egui::Modifiers::NONE);
    }
    assert_eq!(harness.state().editing_region(), Some(id));
    assert!(
        harness
            .state()
            .struct_editor()
            .unwrap()
            .cursor()
            .has_selection()
    );
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn dragging_inside_edited_math_selects_instead_of_moving() {
    let mut ws = Worksheet::new("Drag select");
    let id = math(&mut ws, 144.0, 144.0, "alpha + beta");
    let (mut harness, dir) = open(&ws);
    let center = rect(&harness, id).center();
    click(&mut harness, center);
    let area = rect(&harness, id);
    let start = egui::pos2(area.min.x + 9.0, area.center().y);
    drag(&mut harness, start, egui::vec2(area.width() - 18.0, 0.0));
    assert_eq!(harness.state().editing_region(), Some(id));
    assert_eq!(pos(&harness, id), Position { x: 144.0, y: 144.0 });
    let cursor = harness.state().struct_editor().unwrap().cursor().clone();
    assert!(cursor.has_selection());
    assert_eq!(cursor.selected_path().len(), 1, "the whole sum is selected");
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn dragging_one_selected_region_moves_the_whole_selection_in_one_step() {
    let mut ws = Worksheet::new("Group");
    let a = math(&mut ws, 100.0, 144.0, "x");
    let b = math(&mut ws, 217.0, 191.0, "y");
    let other = math(&mut ws, 72.0, 400.0, "z");
    let (mut harness, dir) = open(&ws);
    select(&mut harness, &[a, b]);
    let start = rect(&harness, a).center();
    drag(&mut harness, start, egui::vec2(80.0, 40.0));
    let (moved_a, moved_b) = (pos(&harness, a), pos(&harness, b));
    assert!(on_grid(moved_a.x) && on_grid(moved_a.y), "{moved_a:?}");
    assert!((moved_b.x - moved_a.x - 117.0).abs() < 0.01);
    assert!((moved_b.y - moved_a.y - 47.0).abs() < 0.01);
    assert_eq!(pos(&harness, other), Position { x: 72.0, y: 400.0 });
    assert_eq!(harness.state().view_model().selection_ids(), vec![a, b]);
    undo(&mut harness);
    assert_eq!(pos(&harness, a), Position { x: 100.0, y: 144.0 });
    assert_eq!(pos(&harness, b), Position { x: 217.0, y: 191.0 });
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn arrows_and_delete_act_on_the_whole_selection_in_one_step() {
    let mut ws = Worksheet::new("Keys");
    let a = math(&mut ws, 100.0, 144.0, "x");
    let b = math(&mut ws, 200.0, 190.0, "y");
    let kept = math(&mut ws, 72.0, 400.0, "z");
    let (mut harness, dir) = open(&ws);
    select(&mut harness, &[a, b]);
    press(&mut harness, egui::Key::ArrowRight);
    assert_eq!(pos(&harness, a), Position { x: 110.0, y: 144.0 });
    assert_eq!(pos(&harness, b), Position { x: 210.0, y: 190.0 });
    undo(&mut harness);
    assert_eq!(pos(&harness, a), Position { x: 100.0, y: 144.0 });
    assert_eq!(pos(&harness, b), Position { x: 200.0, y: 190.0 });

    for key in [egui::Key::Delete, egui::Key::Backspace] {
        select(&mut harness, &[a, b]);
        press(&mut harness, key);
        assert_eq!(count(&harness), 1, "{key:?}");
        assert!(harness.state().document().worksheet.region(kept).is_some());
        undo(&mut harness);
        assert_eq!(count(&harness), 3, "{key:?}");
    }
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn shift_click_extends_the_selection() {
    let mut ws = Worksheet::new("Shift");
    let a = math(&mut ws, 100.0, 144.0, "x");
    let b = math(&mut ws, 200.0, 190.0, "y");
    let (mut harness, dir) = open(&ws);
    for id in [a, b] {
        let center = rect(&harness, id).center();
        click_with(&mut harness, center, egui::Modifiers::SHIFT);
    }
    assert_eq!(harness.state().view_model().selection_ids(), vec![a, b]);
    assert_eq!(harness.state().editing_region(), None);
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn arrows_walk_the_crosshair_and_enter_the_region_they_reach() {
    let mut ws = Worksheet::new("Crosshair");
    let id = math(&mut ws, 288.0, 144.0, "abc");
    let (mut harness, dir) = open(&ws);
    // Two cells left of the region, one row down so the box covers the row.
    let area = rect(&harness, id);
    let zoom = harness.state().view_model().view.zoom();
    let start = area.left_top() + egui::vec2(-2.0, 1.0) * GRID_PT * zoom;
    click(&mut harness, start);
    let first = harness.state().insertion_point().unwrap().pos;
    press(&mut harness, egui::Key::ArrowRight);
    let next = harness.state().insertion_point().unwrap().pos;
    assert!((next.x - first.x - GRID_PT).abs() < 0.01 && next.y == first.y);
    assert_eq!(count(&harness), 1, "arrows never create or move regions");
    press(&mut harness, egui::Key::ArrowRight);
    assert_eq!(harness.state().editing_region(), Some(id));
    let caret = harness.state().struct_editor().unwrap().cursor().caret;
    assert_eq!(caret, 0, "entering from the left starts at the left end");
    assert_eq!(pos(&harness, id), Position { x: 288.0, y: 144.0 });
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn enter_on_the_canvas_inserts_a_row() {
    let mut ws = Worksheet::new("Enter");
    let above = math(&mut ws, 72.0, 72.0, "x");
    let below = math(&mut ws, 72.0, 432.0, "y");
    let (mut harness, dir) = open(&ws);
    let start = rect(&harness, above).center() + egui::vec2(60.0, 120.0);
    click(&mut harness, start);
    let first = harness.state().insertion_point().unwrap().pos;
    press(&mut harness, egui::Key::Enter);
    let next = harness.state().insertion_point().unwrap().pos;
    assert!((next.y - first.y - GRID_PT).abs() < 0.01 && next.x == first.x);
    assert_eq!(count(&harness), 2, "Enter creates no region");
    assert_eq!(pos(&harness, above).y, 72.0);
    assert!((pos(&harness, below).y - 432.0 - GRID_PT).abs() < 0.01);
    undo(&mut harness);
    assert_eq!(pos(&harness, below).y, 432.0);
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn pasting_text_on_the_canvas_creates_a_text_region_at_the_crosshair() {
    let (mut harness, dir) = open(&Worksheet::new("Paste"));
    click(&mut harness, egui::pos2(500.0, 500.0));
    let at = harness.state().insertion_point().unwrap().pos;
    harness.event(egui::Event::Paste("first line\r\nsecond".into()));
    harness.run();
    let regions = harness.state().document().worksheet.regions().to_vec();
    assert_eq!(regions.len(), 1);
    assert_eq!(regions[0].pos, at);
    let text = harness
        .state()
        .editor()
        .region_rich_text_document(regions[0].id)
        .unwrap()
        .plain_text();
    assert_eq!(text, "first line\nsecond");
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn pointer_shape_tells_what_a_press_would_do() {
    let mut ws = Worksheet::new("Cursors");
    let id = math(&mut ws, 144.0, 144.0, "alpha + beta");
    let (mut harness, dir) = open(&ws);
    let area = rect(&harness, id);
    hover(&mut harness, area.center());
    assert_eq!(cursor(&harness), egui::CursorIcon::Text);
    let band = area.center_top() - egui::vec2(0.0, 6.0);
    hover(&mut harness, band);
    assert_eq!(cursor(&harness), egui::CursorIcon::Grab);
    hover(&mut harness, area.center() + egui::vec2(0.0, 200.0));
    assert_eq!(cursor(&harness), egui::CursorIcon::Crosshair);
    select(&mut harness, &[id]);
    hover(&mut harness, area.right_bottom() + egui::vec2(4.0, 4.0));
    assert_eq!(cursor(&harness), egui::CursorIcon::ResizeNwSe);
    begin_drag(&mut harness, band, egui::vec2(40.0, 0.0));
    assert_eq!(cursor(&harness), egui::CursorIcon::Grabbing);
    let _ = fs::remove_dir_all(dir);
}

/// Whether a position is a corner of the squares drawn on its page.
fn on_drawn_grid(harness: &Ui, at: Position) -> bool {
    let grid = harness.state().page_grid(0);
    let whole = |cells: f32| (cells - cells.round()).abs() < 2e-3;
    whole((at.x - grid.origin.x) / grid.cell) && whole((at.y - grid.origin.y) / grid.cell)
}

#[test]
fn clicks_steps_and_drags_share_the_squares_of_every_paper() {
    for size in [PageSize::Letter, PageSize::A4] {
        for orientation in [PageOrientation::Portrait, PageOrientation::Landscape] {
            let (mut harness, dir) = open(&Worksheet::new("Paper"));
            harness.state_mut().update_page_setup(
                PageSetup {
                    size,
                    orientation,
                    ..PageSetup::default()
                },
                true,
            );
            harness.run();
            let grid = harness.state().page_grid(0);
            let page = harness.state().document().worksheet.pages[0];
            let margins = harness.state().document().worksheet.page_margins.unwrap();
            let area = grid.rect();
            assert!((area.right() + margins.right - page.width).abs() < 0.01);
            assert!((area.bottom() + margins.bottom - page.height).abs() < 0.01);

            click(&mut harness, egui::pos2(500.0, 500.0));
            let first = harness.state().insertion_point().unwrap().pos;
            assert!(on_drawn_grid(&harness, first), "{size:?} {first:?}");
            press(&mut harness, egui::Key::ArrowRight);
            press(&mut harness, egui::Key::ArrowDown);
            let next = harness.state().insertion_point().unwrap().pos;
            assert!((next.x - first.x - grid.cell).abs() < 0.01, "{size:?}");
            assert!((next.y - first.y - grid.cell).abs() < 0.01, "{size:?}");

            harness.event(egui::Event::Text("x".into()));
            harness.run();
            press(&mut harness, egui::Key::Escape);
            let id = harness.state().document().worksheet.regions()[0].id;
            let start = rect(&harness, id).left_center() - egui::vec2(6.0, 0.0);
            drag(&mut harness, start, egui::vec2(-83.0, -47.0));
            let moved = pos(&harness, id);
            assert_ne!(moved, next);
            assert!(on_drawn_grid(&harness, moved), "{size:?} {moved:?}");
            let _ = fs::remove_dir_all(dir);
        }
    }
}

#[test]
fn opening_a_file_gives_equal_side_margins_and_keeps_blocks_on_the_lines() {
    let mut ws = Worksheet::new("Old file");
    let id = math(&mut ws, 100.8, 86.4, "x");
    let beside = math(&mut ws, 217.0, 86.4, "y");
    let (harness, dir) = open_file(&ws);
    // One-inch margins hold 32.5 squares. The half one is split between both
    // sides, and all blocks move along, so they still sit on the lines.
    let margins = harness.state().document().worksheet.page_margins.unwrap();
    assert_eq!(margins.left, margins.right);
    assert!((margins.left - 68.4).abs() < 0.01, "{margins:?}");
    assert_eq!((margins.top, margins.bottom), (72.0, 72.0));
    assert!(near(pos(&harness, id), Position { x: 97.2, y: 86.4 }));
    assert!(near(pos(&harness, beside), Position { x: 213.4, y: 86.4 }));
    assert!(!harness.state().document().dirty);
    let grid = harness.state().page_grid(0);
    assert_eq!((grid.columns, grid.rows), (33, 45));
    assert!(on_drawn_grid(&harness, pos(&harness, id)));
    let _ = fs::remove_dir_all(dir);
}
