//! Regression tests for math-field keyboard navigation, focus isolation and
//! template unwrapping (issues #165, #166, #168, #170, #174).

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use mathcrab_app::app::MathcrabApp;
use mathcrab_app::domain::RegionDisplayKind;
use mathcrab_app::startup::StartupOptions;
use mathcrab_app::struct_editor::PathStep;
use mathcrab_core::Statement;
use mathcrab_document::{
    InlineNode, Paragraph, ParagraphStyle, Position, RegionKind, RichTextDocument, Worksheet,
    to_mcrab_string,
};
use mathcrab_parser::parse_statement;

static NEXT_DIR: AtomicUsize = AtomicUsize::new(0);

fn temp_dir(label: &str) -> PathBuf {
    let id = NEXT_DIR.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "mathcrab-math-keys-{}-{label}-{id}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn parse(source: &str) -> Statement {
    parse_statement(source).unwrap_or_else(|error| panic!("parse `{source}`: {error}"))
}

fn app_for_worksheet(dir: &Path, worksheet: &Worksheet) -> MathcrabApp {
    let path = dir.join("worksheet.mcrab");
    fs::write(&path, to_mcrab_string(worksheet).unwrap()).unwrap();
    let app = MathcrabApp::with_paths(
        StartupOptions { open: Some(path) },
        Some(dir.join("preferences.conf")),
        Some(dir.join("recovery")),
    );
    assert!(app.status_error().is_none(), "{:?}", app.status_error());
    app
}

fn build_harness(app: MathcrabApp) -> Harness<'static, MathcrabApp> {
    let mut harness = Harness::builder()
        .with_size(egui::vec2(1280.0, 950.0))
        .with_pixels_per_point(2.0)
        .with_step_dt(0.05)
        .with_max_steps(20)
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

fn two_regions_worksheet(first: Statement) -> (Worksheet, u64, u64) {
    let mut worksheet = Worksheet::new("math keys");
    let first_id = worksheet.add(Position { x: 72.0, y: 72.0 }, RegionKind::Math(first));
    let second_id = worksheet.add(
        Position { x: 72.0, y: 180.0 },
        RegionKind::Math(parse("z := 9")),
    );
    (worksheet, first_id, second_id)
}

fn enter_edit(harness: &mut Harness<'static, MathcrabApp>, region_id: u64) {
    harness
        .get_by_label_contains(&format!("Math region {region_id}:"))
        .click();
    harness.run();
    // Clicking math edits it; Escape keeps it selected for keyboard entry.
    harness.key_press(egui::Key::Escape);
    harness.run();
    harness.key_press(egui::Key::Enter);
    harness.run();
    assert_eq!(harness.state().editing_region(), Some(region_id));
}

fn assert_focus_stays(harness: &Harness<'static, MathcrabApp>, edited_id: u64, other_id: u64) {
    assert_eq!(harness.state().editing_region(), Some(edited_id));
    assert_eq!(
        harness.state().view_model().selected_region,
        Some(edited_id)
    );
    assert_eq!(
        harness.state().editor().region_source(other_id),
        Some("z := 9")
    );
}

#[test]
fn delete_at_token_end_removes_next_token_in_app() {
    let dir = temp_dir("delete");
    let (worksheet, first, second) = two_regions_worksheet(parse("F := mass * g"));
    let mut harness = build_harness(app_for_worksheet(&dir, &worksheet));
    enter_edit(&mut harness, first);

    // Caret starts at the end of `g`; two Left presses move to the end of `mass`.
    harness.key_press(egui::Key::ArrowLeft);
    harness.run();
    harness.key_press(egui::Key::ArrowLeft);
    harness.run();
    harness.key_press(egui::Key::Delete);
    harness.run();

    assert_eq!(
        harness.state().editor().active_source(),
        Some("F := mass * ▯")
    );
    assert_eq!(
        harness.state().editor().region_source(second),
        Some("z := 9")
    );
    assert_focus_stays(&harness, first, second);
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn arrow_keys_do_not_move_focus_or_selection_away_from_math_region() {
    let dir = temp_dir("focus");
    let (worksheet, first, second) = two_regions_worksheet(parse("y := 1/2 + 3"));
    let mut harness = build_harness(app_for_worksheet(&dir, &worksheet));
    enter_edit(&mut harness, first);

    for key in [
        egui::Key::ArrowLeft,
        egui::Key::ArrowLeft,
        egui::Key::ArrowUp,
        egui::Key::ArrowDown,
        egui::Key::ArrowRight,
        egui::Key::ArrowDown,
        egui::Key::ArrowRight,
        egui::Key::ArrowUp,
    ] {
        harness.key_press(key);
        harness.run();
        assert_focus_stays(&harness, first, second);
    }
    assert_eq!(
        harness.state().editor().active_source(),
        Some("y := 1 / 2 + 3")
    );
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn right_arrow_leaves_fraction_without_selecting_wrapper_or_jumping_regions() {
    let dir = temp_dir("right-fraction");
    let (worksheet, first, second) = two_regions_worksheet(parse("y := 1/2"));
    let mut harness = build_harness(app_for_worksheet(&dir, &worksheet));
    enter_edit(&mut harness, first);

    harness.key_press(egui::Key::ArrowRight);
    harness.run();
    {
        let editor = harness.state().struct_editor().expect("struct editor");
        assert!(editor.cursor().after_structure);
        assert!(!editor.cursor().has_selection());
        assert_eq!(
            editor.cursor().path,
            mathcrab_app::struct_editor::NodePath(vec![PathStep::StmtDefineRhs])
        );
    }
    assert_focus_stays(&harness, first, second);

    // A further Right stays at the end of the field and still does not select
    // the fraction or another region.
    harness.key_press(egui::Key::ArrowRight);
    harness.run();
    {
        let editor = harness.state().struct_editor().expect("struct editor");
        assert!(editor.cursor().after_structure);
        assert!(!editor.cursor().has_selection());
    }
    assert_focus_stays(&harness, first, second);
    assert_eq!(harness.state().editor().active_source(), Some("y := 1 / 2"));
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn backspace_unwraps_derivative_inserted_with_ctrl_shift_d() {
    let dir = temp_dir("derivative");
    let (worksheet, first, second) = two_regions_worksheet(parse("d := 5"));
    let mut harness = build_harness(app_for_worksheet(&dir, &worksheet));
    enter_edit(&mut harness, first);

    harness.key_press_modifiers(
        egui::Modifiers::COMMAND | egui::Modifiers::SHIFT,
        egui::Key::D,
    );
    harness.run();
    let with_derivative = harness
        .state()
        .editor()
        .active_source()
        .unwrap_or_default()
        .to_string();
    assert!(
        with_derivative.contains("diff") || with_derivative.contains('▯'),
        "{with_derivative}"
    );

    harness.key_press(egui::Key::Backspace);
    harness.run();
    assert_eq!(harness.state().editor().active_source(), Some("d := 5"));
    assert!(!harness.state().struct_editor().unwrap().has_placeholders());
    assert_focus_stays(&harness, first, second);
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn inline_embedded_math_handles_up_down_and_ignores_focus_navigation() {
    let dir = temp_dir("embedded");
    let mut worksheet = Worksheet::new("embedded keys");
    let document = RichTextDocument::new(vec![Paragraph::new(
        ParagraphStyle::default(),
        vec![
            InlineNode::plain_run("inline "),
            InlineNode::embedded_math(50, parse("1 / 2")),
        ],
    )]);
    let rich_id = worksheet.add(
        Position { x: 72.0, y: 72.0 },
        RegionKind::RichText(document),
    );
    let other_id = worksheet.add(
        Position { x: 72.0, y: 180.0 },
        RegionKind::Math(parse("z := 9")),
    );
    let mut harness = build_harness(app_for_worksheet(&dir, &worksheet));
    harness.state_mut().select_region(rich_id);
    assert!(harness.state_mut().edit_selected());
    harness.run();
    {
        let editor = harness
            .state_mut()
            .editor_mut()
            .active_rich_text_editor_mut()
            .expect("rich text editor");
        assert!(editor.enter_embedded_math_edit_from_statement(50, false));
    }
    harness.run();

    // The embedded fraction starts with the caret in the denominator. Up moves
    // to the numerator and Down back to the denominator.
    harness.key_press(egui::Key::ArrowUp);
    harness.run();
    {
        let editor = harness.state().editor().active_rich_text_editor().unwrap();
        let embedded = editor.embedded_struct_editor().expect("embedded editor");
        assert_eq!(
            embedded.cursor().path,
            mathcrab_app::struct_editor::NodePath(vec![
                PathStep::StmtEvalExpr,
                PathStep::FractionNum,
            ])
        );
    }
    harness.key_press(egui::Key::ArrowDown);
    harness.run();
    {
        let editor = harness.state().editor().active_rich_text_editor().unwrap();
        let embedded = editor.embedded_struct_editor().expect("embedded editor");
        assert_eq!(
            embedded.cursor().path,
            mathcrab_app::struct_editor::NodePath(vec![
                PathStep::StmtEvalExpr,
                PathStep::FractionDen,
            ])
        );
    }
    // Arrow keys at the embedded field edge must not select the region below.
    for key in [
        egui::Key::ArrowRight,
        egui::Key::ArrowRight,
        egui::Key::ArrowDown,
        egui::Key::ArrowLeft,
        egui::Key::ArrowUp,
    ] {
        harness.key_press(key);
        harness.run();
        assert_eq!(harness.state().editing_region(), Some(rich_id));
        assert_eq!(harness.state().view_model().selected_region, Some(rich_id));
        assert_eq!(
            harness.state().editor().region_source(other_id),
            Some("z := 9")
        );
    }
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn math_region_arrow_up_down_does_not_alter_other_region_or_focus() {
    let dir = temp_dir("up-down");
    let (worksheet, first, second) = two_regions_worksheet(parse("F := mass * g"));
    let mut harness = build_harness(app_for_worksheet(&dir, &worksheet));
    enter_edit(&mut harness, first);
    let source_before = harness
        .state()
        .editor()
        .active_source()
        .unwrap_or_default()
        .to_string();
    // Single-line linear math: Up/Down are boundary no-ops and stay focused.
    harness.key_press(egui::Key::ArrowUp);
    harness.run();
    harness.key_press(egui::Key::ArrowDown);
    harness.run();
    assert_focus_stays(&harness, first, second);
    assert_eq!(
        harness.state().editor().active_source(),
        Some(source_before.as_str())
    );
    // Focused region remains the only displayed editing math region.
    let editing_ids: Vec<u64> = harness
        .state()
        .sheet()
        .regions
        .iter()
        .filter_map(|region| match &region.kind {
            RegionDisplayKind::Math { editing: true, .. } => Some(region.id),
            _ => None,
        })
        .collect();
    assert_eq!(editing_ids, vec![first]);
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn space_and_backspace_after_a_fraction_delete_the_selected_fraction() {
    let dir = temp_dir("space-fraction");
    let (worksheet, first, second) = two_regions_worksheet(parse("y := 3 + 1/2"));
    let mut harness = build_harness(app_for_worksheet(&dir, &worksheet));
    enter_edit(&mut harness, first);

    for key in [
        egui::Key::ArrowRight,
        egui::Key::Space,
        egui::Key::Backspace,
    ] {
        harness.key_press(key);
        harness.run();
    }
    assert_eq!(harness.state().editor().active_source(), Some("y := 3 + ▯"));
    // The empty operand goes next, then the caret deletes the `3`.
    for expected in ["y := 3", "y := ▯", "y"] {
        harness.key_press(egui::Key::Backspace);
        harness.run();
        assert_eq!(harness.state().editor().active_source(), Some(expected));
    }
    assert_focus_stays(&harness, first, second);
    let _ = fs::remove_dir_all(dir);
}
