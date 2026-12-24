//! New pages and moving the insertion mark across pages, driven with the
//! keyboard and pointer.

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
    let dir = std::env::temp_dir().join(format!("mathcrab-new-page-{}-{id}", std::process::id()));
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

fn at_start_of(ui: &Ui, page: usize) -> bool {
    let (at, pos) = mark(ui);
    at == page && near(pos, ui.state().page_grid(page).origin)
}

#[test]
fn ctrl_enter_adds_a_page_between_two_pages() {
    let mut ws = Worksheet::new("Between");
    ws.add_page(ws.pages[0]);
    let above = math(&mut ws, 0, 72.0, 86.4, "a := 1");
    let below = math(&mut ws, 0, 100.8, 288.0, "b := 2");
    let later = math(&mut ws, 1, 72.0, 144.0, "c := 3");
    let (mut ui, _dir) = open(&ws);
    let before = [above, below, later].map(|id| place(&ui, id));

    click(&mut ui, above, 220.0, 200.0);
    press_command(&mut ui, Key::Enter);
    assert_eq!(sheet(&ui).pages.len(), 3);
    // Nothing moves on the page, and the old second page is now the third.
    assert_eq!(place(&ui, above), before[0]);
    assert_eq!(place(&ui, below), before[1]);
    assert_eq!(place(&ui, later), (2, before[2].1));
    assert!(at_start_of(&ui, 1));
    assert_eq!(ui.state().current_page(), 1);

    // It is one undo step.
    press_command(&mut ui, Key::Z);
    assert_eq!(sheet(&ui).pages.len(), 2);
    assert_eq!([above, below, later].map(|id| place(&ui, id)), before);
}

#[test]
fn every_new_page_command_does_the_same() {
    let mut ws = Worksheet::new("Commands");
    let block = math(&mut ws, 0, 72.0, 86.4, "a := 1");
    ws.add_page(ws.pages[0]);
    let later = math(&mut ws, 1, 72.0, 144.0, "b := 1");
    let (mut ui, _dir) = open(&ws);
    // With a block selected.
    assert!(ui.state_mut().select_region(block));
    ui.run();
    ui.get_by_label("New page").click();
    ui.run();
    assert!(at_start_of(&ui, 1));
    assert_eq!(place(&ui, later).0, 2);
    // From the new page, with the keyboard.
    press_command(&mut ui, Key::Enter);
    assert!(at_start_of(&ui, 2));
    assert_eq!(place(&ui, later).0, 3);
    // On the Page tab.
    ui.get_by_label("Page").click();
    ui.run();
    ui.get_by_label("New page").click();
    ui.run();
    assert!(at_start_of(&ui, 3));
    assert_eq!(place(&ui, later).0, 4);
    assert_eq!(sheet(&ui).pages.len(), 5);
}

#[test]
fn ctrl_enter_leaves_a_block_being_edited_alone() {
    let mut ws = Worksheet::new("Editing");
    let id = math(&mut ws, 0, 72.0, 86.4, "a := 1");
    let (mut ui, _dir) = open(&ws);
    assert!(ui.state_mut().select_region(id));
    assert!(ui.state_mut().edit_selected());
    ui.run();
    assert_eq!(ui.state().editing_region(), Some(id));
    press_command(&mut ui, Key::Enter);
    assert_eq!(sheet(&ui).pages.len(), 1);
}

#[test]
fn enter_and_down_on_the_last_row_continue_on_the_next_page() {
    for key in [Key::Enter, Key::ArrowDown] {
        let mut ws = Worksheet::new("Last row");
        ws.add_page(ws.pages[0]);
        let first = math(&mut ws, 0, 72.0, 86.4, "a := 1");
        math(&mut ws, 1, 72.0, 288.0, "b := 1");
        let (mut ui, _dir) = open(&ws);
        click(&mut ui, first, 220.0, 300.0);
        let column = mark(&ui).1.x;
        let mut steps = 0;
        while mark(&ui).0 == 0 {
            press(&mut ui, key);
            steps += 1;
            assert!(steps < 60, "{key:?} never leaves the page");
        }
        let origin = ui.state().page_grid(1).origin;
        assert!(near(
            mark(&ui).1,
            Position {
                x: column,
                y: origin.y
            }
        ));
        assert_eq!(sheet(&ui).pages.len(), 2, "the existing page is used");

        press(&mut ui, Key::ArrowUp);
        assert_eq!(mark(&ui).0, 0);
        press(&mut ui, key);
        assert_eq!(mark(&ui).0, 1);
        while mark(&ui).0 == 1 {
            press(&mut ui, key);
        }
        assert_eq!(sheet(&ui).pages.len(), 3, "{key:?} adds a page at the end");
        assert_eq!(ui.state().current_page(), 2);
        // The new page is in view.
        let zoom = ui.state().view_model().view.zoom();
        let top = ui.state().sheet().page_origin(2).y;
        let screen = ui
            .state()
            .view_model()
            .view
            .doc_to_screen(mathcrab_app::render_bridge::Point { x: 0.0, y: top });
        assert!(screen.y >= -1.0 && screen.y < 400.0 * zoom, "{screen:?}");
    }
}

#[test]
fn holding_down_on_an_empty_last_page_does_not_add_more_pages() {
    let mut ws = Worksheet::new("Empty");
    let first = math(&mut ws, 0, 72.0, 86.4, "a := 1");
    let (mut ui, _dir) = open(&ws);
    click(&mut ui, first, 220.0, 300.0);
    for _ in 0..80 {
        press(&mut ui, Key::ArrowDown);
    }
    assert_eq!(sheet(&ui).pages.len(), 2);
    assert_eq!(mark(&ui).0, 1);
}
