//! Empty lines at the insertion mark, and the look of the paper, driven with
//! the keyboard and pointer.

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use mathcrab_app::app::MathcrabApp;
use mathcrab_app::startup::StartupOptions;
use mathcrab_document::{Position, RegionKind, Worksheet, to_mcrab_string};
use mathcrab_parser::parse_statement;

type Ui = Harness<'static, MathcrabApp>;

static NEXT_DIR: AtomicUsize = AtomicUsize::new(0);

fn open(ws: &Worksheet) -> (Ui, PathBuf) {
    let id = NEXT_DIR.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("mathcrab-page-space-{}-{id}", std::process::id()));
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

fn math(ws: &mut Worksheet, page: usize, x: f32, y: f32, source: &str) -> u64 {
    let id = ws.add(
        Position { x, y },
        RegionKind::Math(parse_statement(source).unwrap()),
    );
    ws.set_region_page(id, page);
    id
}

fn press(ui: &mut Ui, key: Key) {
    ui.key_press(key);
    ui.run();
}

fn press_command(ui: &mut Ui, key: Key) {
    ui.key_press_modifiers(Modifiers::COMMAND, key);
    ui.run();
}

/// Click an empty spot of the first page, found from a region on it.
fn click(ui: &mut Ui, region: u64, x: f32, y: f32) {
    let anchor = place(ui, region).1;
    let label = format!("Math region {region}:");
    let corner = ui.get_by_label_contains(&label).rect().min;
    let zoom = ui.state().view_model().view.zoom();
    click_at(ui, corner + egui::vec2(x - anchor.x, y - anchor.y) * zoom);
}

fn click_at(ui: &mut Ui, pos: egui::Pos2) {
    ui.hover_at(pos);
    ui.step();
    for pressed in [true, false] {
        ui.event(egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        });
        ui.step();
    }
    ui.run();
}

fn sheet(ui: &Ui) -> &Worksheet {
    &ui.state().document().worksheet
}

fn place(ui: &Ui, id: u64) -> (usize, Position) {
    let ws = sheet(ui);
    (ws.region_page(id).unwrap(), ws.region(id).unwrap().pos)
}

fn mark(ui: &Ui) -> (usize, Position) {
    let point = ui.state().insertion_point().expect("insertion mark");
    (point.page, point.pos)
}

fn near(a: Position, b: Position) -> bool {
    (a.x - b.x).abs() < 0.05 && (a.y - b.y).abs() < 0.05
}

const TOP: f32 = 86.4;

/// Three blocks with room between them; the mark is in the empty rows between
/// the first and the second.
fn spaced() -> (Ui, [u64; 3]) {
    let mut ws = Worksheet::new("Space");
    let first = math(&mut ws, 0, 72.0, TOP, "a := 1");
    let second = math(&mut ws, 0, 72.0, 288.0, "b := 2");
    let third = math(&mut ws, 0, 216.0, 374.4, "c := 3");
    let (mut ui, _dir) = open(&ws);
    click(&mut ui, first, 220.0, 200.0);
    (ui, [first, second, third])
}

fn tops(ui: &Ui, ids: [u64; 3]) -> [f32; 3] {
    ids.map(|id| place(ui, id).1.y)
}

fn assert_tops(ui: &Ui, ids: [u64; 3], expected: [f32; 3]) {
    let actual = tops(ui, ids);
    for (at, want) in actual.iter().zip(expected) {
        assert!(
            (at - want).abs() < 0.05,
            "{actual:?} instead of {expected:?}"
        );
    }
}

fn open_page_tab(ui: &mut Ui) {
    ui.get_by_label("Page").click();
    ui.run();
}

fn choose(ui: &mut Ui, label: &str) {
    ui.get_by_label(label).click();
    ui.run();
}

#[test]
fn enter_and_backspace_undo_each_other() {
    let (mut ui, ids) = spaced();
    let cell = ui.state().page_grid(0).cell;
    let start = tops(&ui, ids);
    let at = mark(&ui).1;
    for _ in 0..3 {
        press(&mut ui, Key::Enter);
    }
    let down = 3.0 * cell;
    assert_tops(&ui, ids, [start[0], start[1] + down, start[2] + down]);
    for _ in 0..3 {
        press(&mut ui, Key::Backspace);
    }
    assert_tops(&ui, ids, start);
    assert!(near(mark(&ui).1, at));
}

#[test]
fn add_and_remove_line_undo_each_other_and_leave_the_mark() {
    let (mut ui, ids) = spaced();
    let cell = ui.state().page_grid(0).cell;
    let start = tops(&ui, ids);
    let at = mark(&ui).1;
    open_page_tab(&mut ui);
    choose(&mut ui, "Add line");
    assert_tops(&ui, ids, [start[0], start[1] + cell, start[2] + cell]);
    choose(&mut ui, "Remove line");
    assert_tops(&ui, ids, start);
    assert!(near(mark(&ui).1, at));
}

#[test]
fn removing_space_stops_before_blocks_touch() {
    let (mut ui, ids) = spaced();
    let start = tops(&ui, ids);
    let cell = ui.state().page_grid(0).cell;
    let at = mark(&ui).1.y;
    open_page_tab(&mut ui);
    choose(&mut ui, "Close gap");
    let after = tops(&ui, ids);
    let moved = start[1] - after[1];
    assert!(moved >= cell);
    assert!(after[1] >= at - 0.05 && after[1] < at + cell);
    assert_tops(&ui, ids, [start[0], after[1], start[2] - moved]);
    // Asked for again, the third block follows, but never beside the second.
    for _ in 0..4 {
        press(&mut ui, Key::Delete);
        choose(&mut ui, "Close gap");
    }
    let last = tops(&ui, ids);
    assert_eq!(last[..2], after[..2]);
    assert!(last[2] > last[1] + cell - 0.05);
    while tops(&ui, ids) != start {
        press_command(&mut ui, Key::Z);
    }
}

#[test]
fn a_tall_block_beside_the_mark_is_not_run_into() {
    let mut ws = Worksheet::new("Tall");
    let tall = math(&mut ws, 0, 72.0, TOP, "M := [1; 2; 3; 4; 5; 6]");
    let under = math(&mut ws, 0, 72.0, 432.0, "b := 2");
    let (mut ui, _dir) = open(&ws);
    // The mark is beside the first row of the matrix.
    click(&mut ui, tall, 300.0, TOP + 4.0);
    assert!(mark(&ui).1.y >= TOP - 0.05);
    open_page_tab(&mut ui);
    choose(&mut ui, "Close gap");
    let height = ui
        .state()
        .sheet()
        .regions
        .iter()
        .find(|region| region.id == tall)
        .unwrap()
        .bounds
        .height;
    let top = place(&ui, under).1.y;
    let cell = ui.state().page_grid(0).cell;
    assert!(top >= TOP + height - 0.1, "{top} runs into {height}");
    assert!(top < TOP + height + cell);
}

#[test]
fn page_look_survives_saving() {
    let (mut ui, _) = spaced();
    open_page_tab(&mut ui);
    choose(&mut ui, "Major lines");
    choose(&mut ui, "Page color");
    choose(&mut ui, "Cream");
    let look = sheet(&ui).page_presentation;
    assert!(!look.show_major_grid);
    assert_eq!(look.background, Some([0xfd, 0xf8, 0xec]));
    let text = to_mcrab_string(sheet(&ui)).unwrap();
    let again = mathcrab_document::from_mcrab_str(&text).unwrap();
    assert_eq!(again.page_presentation, look);
    choose(&mut ui, "Page color");
    choose(&mut ui, "No color");
    assert_eq!(sheet(&ui).page_presentation.background, None);
}
