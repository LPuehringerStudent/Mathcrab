//! Mathcad Prime feel, round two: where Enter puts the crosshair, results that
//! stay visible while editing, text fields that keep their keystrokes, and
//! worksheet shortcuts that must not rescale the window.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use egui_kittest::Harness;
use mathcrab_app::app::{GRID_PT, MathcrabApp};
use mathcrab_app::domain::{EvalOutcome, RegionDisplayKind};
use mathcrab_app::startup::StartupOptions;
use mathcrab_document::{RegionKind, SolveBlockRole};

static NEXT_DIR: AtomicUsize = AtomicUsize::new(0);

fn temp_dir(label: &str) -> PathBuf {
    let id = NEXT_DIR.fetch_add(1, Ordering::Relaxed);
    let dir =
        std::env::temp_dir().join(format!("mathcrab-feel-{}-{label}-{id}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn app_with_paths(dir: &Path) -> MathcrabApp {
    MathcrabApp::with_paths(
        StartupOptions::default(),
        Some(dir.join("preferences.conf")),
        Some(dir.join("recovery")),
    )
}

fn build_harness(app: MathcrabApp) -> Harness<'static, MathcrabApp> {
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
    harness
}

fn click_canvas_at(harness: &mut Harness<'static, MathcrabApp>, pos: egui::Pos2) {
    harness.hover_at(pos);
    harness.step();
    for pressed in [true, false] {
        harness.event(egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        });
        harness.step();
    }
    harness.run();
}

const SPOT: egui::Pos2 = egui::pos2(420.0, 320.0);

fn type_text(harness: &mut Harness<'static, MathcrabApp>, text: &str) {
    for ch in text.chars() {
        harness.event(egui::Event::Text(ch.to_string()));
        harness.run();
    }
}

fn press(harness: &mut Harness<'static, MathcrabApp>, modifiers: egui::Modifiers, key: egui::Key) {
    harness.key_press_modifiers(modifiers, key);
    harness.run();
}

fn command() -> egui::Modifiers {
    egui::Modifiers {
        ctrl: true,
        command: true,
        ..Default::default()
    }
}

#[test]
fn enter_moves_the_crosshair_to_the_next_free_grid_row() {
    let dir = temp_dir("enter-row");
    let mut harness = build_harness(app_with_paths(&dir));
    click_canvas_at(&mut harness, SPOT);
    type_text(&mut harness, "a:2");
    press(&mut harness, egui::Modifiers::NONE, egui::Key::Enter);
    let first = harness.state().document().worksheet.regions()[0].pos;
    let next = harness.state().insertion_point().expect("crosshair");
    let step = next.pos.y - first.y;
    assert!((next.pos.x - first.x).abs() < 1e-3);
    assert!(
        (GRID_PT..=3.0 * GRID_PT).contains(&step),
        "one line of math advances {step} pt"
    );
}

#[test]
fn enter_stays_inside_the_solve_block_band() {
    let dir = temp_dir("enter-band");
    let mut harness = build_harness(app_with_paths(&dir));
    click_canvas_at(&mut harness, SPOT);
    press(&mut harness, command(), egui::Key::Num7);
    let band = |harness: &Harness<'static, MathcrabApp>| {
        harness
            .state()
            .insertion_point()
            .and_then(|point| point.parent_band)
            .map(|(_, role)| role)
    };
    assert_eq!(band(&harness), Some(SolveBlockRole::Guess));
    for source in ["x:1", "y:2"] {
        type_text(&mut harness, source);
        press(&mut harness, egui::Modifiers::NONE, egui::Key::Enter);
        assert_eq!(
            band(&harness),
            Some(SolveBlockRole::Guess),
            "after {source}"
        );
    }
    let regions = harness.state().document().worksheet.regions().to_vec();
    assert_eq!(regions.len(), 1, "both guesses belong to the block");
    let RegionKind::SolveBlock(block) = &regions[0].kind else {
        panic!("expected a solve block, got {:?}", regions[0].kind);
    };
    assert_eq!(block.children.len(), 2);
}

#[test]
fn matrix_result_is_available_while_the_equation_is_still_being_edited() {
    let dir = temp_dir("matrix-live");
    let mut harness = build_harness(app_with_paths(&dir));
    click_canvas_at(&mut harness, SPOT);
    type_text(&mut harness, "A:");
    press(&mut harness, command(), egui::Key::M);
    type_text(&mut harness, "1");
    press(&mut harness, egui::Modifiers::NONE, egui::Key::Tab);
    type_text(&mut harness, "2");
    press(&mut harness, egui::Modifiers::NONE, egui::Key::Enter);
    type_text(&mut harness, "A=");
    assert!(harness.state().editing_region().is_some());
    let outcome = match &harness.state().sheet().regions[1].kind {
        RegionDisplayKind::Math { outcome, .. } => outcome.clone(),
        other => panic!("expected math, got {other:?}"),
    };
    assert_eq!(outcome, Some(EvalOutcome::Value("[1; 2]".into())));
}

#[test]
fn function_search_keeps_its_keystrokes_and_enter_inserts_the_match() {
    let dir = temp_dir("f2");
    let mut harness = build_harness(app_with_paths(&dir));
    click_canvas_at(&mut harness, SPOT);
    press(&mut harness, egui::Modifiers::NONE, egui::Key::F2);
    type_text(&mut harness, "linterp");
    assert!(
        harness.state().document().worksheet.regions().is_empty(),
        "typing in the search field must not reach the worksheet"
    );
    press(&mut harness, egui::Modifiers::NONE, egui::Key::Enter);
    let source = harness.state().editor().active_source().unwrap_or_default();
    assert!(source.starts_with("linterp("), "{source:?}");
}

#[test]
fn worksheet_shortcuts_do_not_rescale_the_window() {
    let dir = temp_dir("no-zoom");
    let mut harness = build_harness(app_with_paths(&dir));
    click_canvas_at(&mut harness, SPOT);
    type_text(&mut harness, "a");
    press(&mut harness, command(), egui::Key::Equals);
    type_text(&mut harness, "2");
    assert!((harness.ctx.zoom_factor() - 1.0).abs() < f32::EPSILON);
    assert_eq!(harness.state().editor().active_source(), Some("a == 2"));
}
