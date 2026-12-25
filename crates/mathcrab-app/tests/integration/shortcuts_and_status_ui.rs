//! Headless coverage of the shortcuts window, the symbolic keyword list and
//! the status bar.

use egui::Key;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use mathcrab_app::app::MathcrabApp;
use mathcrab_app::render_bridge::Point;
use mathcrab_app::ribbon_model::InputControlTool;
use mathcrab_app::startup::StartupOptions;

type Ui = Harness<'static, MathcrabApp>;

fn harness() -> Ui {
    let app = MathcrabApp::with_paths(StartupOptions { open: None }, None, None);
    let mut harness = Harness::builder()
        .with_size(egui::vec2(1280.0, 950.0))
        .with_step_dt(1.0 / 60.0)
        .with_max_steps(16)
        .allow_missing_glyphs()
        .build_ui_state(|ui, app: &mut MathcrabApp| app.show(ui), app);
    harness.run();
    harness
}

fn click_page(harness: &mut Ui, x: f32, y: f32) {
    // Leave the double-click window of the previous click.
    for _ in 0..40 {
        harness.step();
    }
    let app = harness.state();
    let origin = app.sheet().page_origin(0);
    let at = app.view_model().view.doc_to_screen(Point {
        x: origin.x + x,
        y: origin.y + y,
    });
    let pos = harness.get_by_label("Worksheet canvas").rect().min + egui::vec2(at.x, at.y);
    harness.event(egui::Event::PointerMoved(pos));
    for pressed in [true, false] {
        harness.event(egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        });
    }
    harness.run();
}

fn type_text(harness: &mut Ui, text: &str) {
    for ch in text.chars() {
        harness.event(egui::Event::Text(ch.to_string()));
        harness.step();
    }
    harness.run();
}

fn press(harness: &mut Ui, key: Key) {
    harness.key_press(key);
    harness.run();
}

fn shows(harness: &Ui, label: &str) -> bool {
    harness.query_all_by_label(label).next().is_some()
}

/// Math with `→` and the caret in its keyword slot.
fn harness_with_arrow() -> Ui {
    let mut harness = harness();
    click_page(&mut harness, 150.0, 150.0);
    type_text(&mut harness, "(x+1)^2");
    harness.key_press_modifiers(egui::Modifiers::CTRL, Key::Period);
    harness.run();
    harness
}

fn source(harness: &Ui) -> String {
    let editor = harness.state().editor();
    editor.active_source().expect("math is edited").to_owned()
}

#[test]
fn shortcuts_window_searches_names_and_keys() {
    let mut harness = harness();
    press(&mut harness, Key::F1);
    assert!(shows(&harness, "Save: Ctrl+S"));
    assert!(shows(&harness, "Calculate: F5 or F9"));
    type_text(&mut harness, "new page");
    assert!(shows(&harness, "New page: Ctrl+Enter"));
    assert!(!shows(&harness, "Save: Ctrl+S"));
    // The search is empty again the next time.
    press(&mut harness, Key::Escape);
    assert!(!shows(&harness, "New page: Ctrl+Enter"));
    press(&mut harness, Key::F1);
    assert!(shows(&harness, "Save: Ctrl+S"));
}

#[test]
fn shortcuts_window_lists_math_editor_keyboard_parity_keys() {
    let mut harness = harness();
    press(&mut harness, Key::F1);
    assert!(shows(
        &harness,
        "Matrix row / program line / symbolic keyword below: Shift+Enter"
    ));
    assert!(shows(&harness, "Delete matrix column: Shift+Backspace"));
    assert!(shows(
        &harness,
        "Convert keyword to program operator: Ctrl+J"
    ));
}

#[test]
fn keyword_list_is_alphabetical_and_narrows_down() {
    let mut harness = harness_with_arrow();
    let top = |harness: &Ui, name| harness.get_by_label(name).rect().top();
    assert!(top(&harness, "assume") < top(&harness, "coeffs"));
    assert!(top(&harness, "coeffs") < top(&harness, "collect"));
    type_text(&mut harness, "ex");
    assert!(shows(&harness, "expand") && shows(&harness, "explicit"));
    assert!(!shows(&harness, "assume"));
    press(&mut harness, Key::ArrowDown);
    press(&mut harness, Key::ArrowUp);
    press(&mut harness, Key::Enter);
    assert!(
        source(&harness).ends_with("→ expand"),
        "{}",
        source(&harness)
    );
    assert!(!shows(&harness, "explicit"));
}

#[test]
fn escape_closes_the_keyword_list_but_not_the_math() {
    let mut harness = harness_with_arrow();
    press(&mut harness, Key::Escape);
    assert!(!shows(&harness, "assume"));
    assert!(harness.state().editor().is_editing());
    // Typing opens it again.
    type_text(&mut harness, "f");
    assert!(shows(&harness, "factor"));
    // Without a choice, Enter finishes the arrow on its own.
    press(&mut harness, Key::Backspace);
    press(&mut harness, Key::Enter);
    assert!(!harness.state().editor().is_editing());
}

#[test]
fn one_click_closes_the_keyword_list_and_places_the_mark() {
    let mut harness = harness_with_arrow();
    assert!(shows(&harness, "assume"));
    click_page(&mut harness, 380.0, 500.0);
    assert!(!shows(&harness, "assume"));
    let state = harness.state();
    assert!(!state.editor().is_editing());
    let mark = state.insertion_point().expect("insertion mark");
    assert!((mark.pos.x - 380.0).abs() < 20.0 && (mark.pos.y - 500.0).abs() < 20.0);
}

#[test]
fn status_bar_counts_every_kind_of_block() {
    let mut harness = harness();
    assert!(shows(&harness, "0 blocks"));
    let app = harness.state_mut();
    app.insert_input_control(InputControlTool::Slider)
        .expect("slider");
    app.insert_input_table().expect("table");
    app.cancel_table_editor();
    harness.run();
    assert!(harness.query_by_label_contains("2 blocks").is_some());
    harness
        .state_mut()
        .insert_solve_block()
        .expect("solve block");
    press(&mut harness, Key::Escape);
    let inside = harness.state().document().worksheet.regions().iter();
    let inside: usize = inside
        .filter_map(|region| match &region.kind {
            mathcrab_document::RegionKind::SolveBlock(block) => Some(block.children.len()),
            _ => None,
        })
        .sum();
    let count = format!("{} blocks", 3 + inside);
    assert!(harness.query_by_label_contains(&count).is_some(), "{count}");
}

#[test]
fn status_bar_tells_when_results_are_out_of_date() {
    let mut harness = harness();
    click_page(&mut harness, 150.0, 150.0);
    type_text(&mut harness, "1+2=");
    press(&mut harness, Key::Escape);
    assert!(shows(&harness, "Calculated"));
    harness.state_mut().set_auto_calculation(false);
    for (row, key) in [(1.0, None), (2.0, Some(Key::F5)), (3.0, Some(Key::F9))] {
        click_page(&mut harness, 150.0, 150.0 + row * 80.0);
        type_text(&mut harness, "3+4=");
        press(&mut harness, Key::Escape);
        assert!(shows(&harness, "Not calculated"));
        match key {
            Some(key) => press(&mut harness, key),
            None => {
                harness.get_by_label("Not calculated").click();
                harness.run();
            }
        }
        assert!(shows(&harness, "Calculated"));
    }
}

#[test]
fn page_number_goes_to_any_page() {
    let mut harness = harness();
    for _ in 0..3 {
        harness.state_mut().add_page_current();
    }
    harness.run();
    harness.get_by_label("Page 4 of 4").click();
    harness.run();
    // The field has the keyboard as soon as the menu is open.
    harness.key_press_modifiers(egui::Modifiers::CTRL, Key::A);
    harness.run();
    type_text(&mut harness, "2");
    press(&mut harness, Key::Enter);
    assert_eq!(harness.state().current_page(), 1);
    assert!(shows(&harness, "Page 2 of 4"));
}
