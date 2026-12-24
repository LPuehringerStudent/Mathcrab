//! Headless `egui_kittest` smoke tests for M4 authoring, text editing,
//! drag/resize, pages, save actions and undo/redo.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use mathcrab_app::app::{GRID_PT, MathcrabApp};
use mathcrab_app::document_io::{list_recovery_snapshots, write_recovery_snapshot_at};
use mathcrab_app::domain::{EvalOutcome, RegionDisplayKind};
use mathcrab_app::startup::StartupOptions;
use mathcrab_app::worksheet_authoring::RegionTool;
use mathcrab_document::{Position, RegionKind, Worksheet, read_mcrab_path};
use mathcrab_parser::parse_statement;

static NEXT_DIR: AtomicUsize = AtomicUsize::new(0);

fn temp_dir(label: &str) -> PathBuf {
    let id = NEXT_DIR.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "mathcrab-app-m4-ui-{}-{label}-{id}",
        std::process::id()
    ));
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
        .with_size(egui::vec2(1200.0, 950.0))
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
    harness.event(egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed: true,
        modifiers: egui::Modifiers::NONE,
    });
    harness.step();
    harness.event(egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed: false,
        modifiers: egui::Modifiers::NONE,
    });
    harness.step();
    harness.run();
}

fn drag_pointer(harness: &mut Harness<'static, MathcrabApp>, start: egui::Pos2, end: egui::Pos2) {
    harness.hover_at(start);
    harness.step();
    harness.drag_at(start);
    harness.step();
    harness.hover_at(end);
    harness.step();
    harness.drop_at(end);
    harness.step();
    harness.run();
}

fn outcome_for(app: &MathcrabApp, id: u64) -> Option<EvalOutcome> {
    let region = app.sheet().regions.iter().find(|region| region.id == id)?;
    match &region.kind {
        RegionDisplayKind::Math { outcome, .. } => outcome.clone(),
        RegionDisplayKind::Text { .. }
        | RegionDisplayKind::RichText { .. }
        | RegionDisplayKind::Plot { .. } => None,
    }
}

#[test]
fn toolbar_placement_keyboard_authoring_move_resize_pages_and_undo() {
    let dir = temp_dir("toolbar");
    let app = app_with_paths(&dir);
    let mut harness = build_harness(app);
    let canvas_pos = egui::pos2(350.0, 480.0);

    // Toolbar placement: click "Math region" then click inside page 0.
    harness.get_by_label("Math region").click();
    harness.run();
    assert_eq!(
        harness.state().placement_tool(),
        Some(RegionTool::Math),
        "toolbar enters placement mode"
    );
    click_canvas_at(&mut harness, canvas_pos);
    assert_eq!(harness.state().sheet().regions.len(), 1);
    assert_eq!(harness.state().editing_region(), Some(0));
    assert_eq!(harness.state().placement_tool(), None);
    assert_eq!(harness.state().view_model().selected_region, Some(0));
    assert!(harness.state().document().dirty);
    assert!(harness.state().document().window_title().contains(" *"));

    // Type a math source in the focused new region.
    harness.event(egui::Event::Text("2 + 3 =".into()));
    harness.run();
    assert_eq!(harness.state().editor().active_source(), Some("2 + 3 ="));
    assert_eq!(
        outcome_for(harness.state(), 0),
        Some(EvalOutcome::Value("5".into()))
    );

    // Escape leaves edit mode; arrow keys move the selection by 10 pt.
    harness.key_press(egui::Key::Escape);
    harness.run();
    assert_eq!(harness.state().editing_region(), None);
    let original_pos = harness.state().document().worksheet.region(0).unwrap().pos;
    harness.key_press(egui::Key::ArrowRight);
    harness.run();
    let moved_pos = harness.state().document().worksheet.region(0).unwrap().pos;
    assert!(
        (moved_pos.x - (original_pos.x + 10.0)).abs() < 1e-3,
        "ArrowRight moves 10 pt: {original_pos:?} -> {moved_pos:?}"
    );
    assert!((moved_pos.y - original_pos.y).abs() < 1e-3);

    // Shift+ArrowDown resizes through the explicit region size.
    let width_before = harness.state().sheet().regions[0].bounds.width;
    let height_before = harness.state().sheet().regions[0].bounds.height;
    harness.key_press_modifiers(egui::Modifiers::SHIFT, egui::Key::ArrowDown);
    harness.run();
    let resize = harness
        .state()
        .document()
        .worksheet
        .region_size(0)
        .expect("explicit size set");
    assert!(resize.height > 0.0);
    assert_eq!(resize.width, width_before - 8.0);
    assert!(harness.state().sheet().regions[0].bounds.height > height_before);

    // Undo resize and move, then redo both through the global shortcuts.
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Z);
    harness.run();
    assert_eq!(harness.state().document().worksheet.region_size(0), None);
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Z);
    harness.run();
    let undone_pos = harness.state().document().worksheet.region(0).unwrap().pos;
    assert!((undone_pos.x - original_pos.x).abs() < 1e-3);

    let redo_mods = egui::Modifiers {
        shift: true,
        ..egui::Modifiers::COMMAND
    };
    harness.key_press_modifiers(redo_mods, egui::Key::Z);
    harness.run();
    assert!(
        (harness
            .state()
            .document()
            .worksheet
            .region(0)
            .unwrap()
            .pos
            .x
            - moved_pos.x)
            .abs()
            < 1e-3
    );
    harness.key_press_modifiers(egui::Modifiers::CTRL, egui::Key::Y);
    harness.run();
    assert!(
        harness
            .state()
            .document()
            .worksheet
            .region_size(0)
            .is_some()
    );

    // Duplicate and delete via keyboard keep unique ids and undo cleanly.
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::D);
    harness.run();
    assert_eq!(harness.state().sheet().regions.len(), 2);
    assert_eq!(harness.state().view_model().selected_region, Some(1));
    harness.key_press(egui::Key::Delete);
    harness.run();
    assert_eq!(harness.state().sheet().regions.len(), 1);
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Z);
    harness.run();
    assert_eq!(harness.state().sheet().regions.len(), 2);
    assert!(
        harness.state().document().worksheet.region(1).is_some(),
        "undo delete restores the duplicated id"
    );

    // Page controls live on the Page Ribbon tab.
    harness.get_by_label("Page").click();
    harness.run();
    harness.get_by_label("New page").click();
    harness.run();
    assert_eq!(harness.state().page_count(), 2);
    assert_eq!(harness.state().current_page(), 1);
    harness.get_by_label("Prev page").click();
    harness.run();
    assert_eq!(harness.state().current_page(), 0);
    harness.get_by_label("Next page").click();
    harness.run();
    assert_eq!(harness.state().current_page(), 1);
    harness.key_press(egui::Key::PageUp);
    harness.run();
    assert_eq!(harness.state().current_page(), 0);
    harness.key_press(egui::Key::PageDown);
    harness.run();
    assert_eq!(harness.state().current_page(), 1);
    harness.get_by_label("Remove page").click();
    harness.run();
    assert_eq!(harness.state().page_count(), 1);
    assert_eq!(harness.state().current_page(), 0);
    // Undo page removal restores page count/current page.
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Z);
    harness.run();
    assert_eq!(harness.state().page_count(), 2);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn text_region_edit_and_save_button_and_shortcut_write_canonical_mcrab() {
    let dir = temp_dir("text-save");
    let path = dir.join("sheet.mcrab");
    let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("sample.mcrab");
    fs::copy(&fixture, &path).unwrap();
    let prefs = dir.join("preferences.conf");
    let recovery = dir.join("recovery");
    let app = MathcrabApp::with_paths(
        StartupOptions {
            open: Some(path.clone()),
        },
        Some(prefs.clone()),
        Some(recovery.clone()),
    );
    assert!(app.status_error().is_none());
    let mut harness = build_harness(app);

    // Select text region 5 and enter edit mode with Enter.
    harness.get_by_label_contains("Text region 5:").click();
    harness.run();
    assert_eq!(harness.state().view_model().selected_region, Some(5));
    harness.key_press(egui::Key::Enter);
    harness.run();
    assert_eq!(harness.state().editing_region(), Some(5));
    let RegionDisplayKind::Text { editing, .. } = &harness.state().sheet().regions[5].kind else {
        panic!("expected text region");
    };
    assert!(*editing);

    // Select all and replace with multiline plain text.
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    harness.run();
    harness.event(egui::Event::Text("Updated notes\nSecond line".into()));
    harness.run();
    assert_eq!(
        harness.state().editor().active_source(),
        Some("Updated notes\nSecond line")
    );
    let RegionDisplayKind::Text { text, .. } = &harness.state().sheet().regions[5].kind else {
        panic!("expected text region");
    };
    assert_eq!(text, "Updated notes\nSecond line");
    assert!(
        harness
            .get_by_label_contains("Text region 5:")
            .accesskit_node()
            .label()
            .unwrap()
            .contains("Updated notes")
    );
    harness.key_press(egui::Key::Escape);
    harness.run();
    assert_eq!(harness.state().editing_region(), None);

    // Ctrl/Cmd+S saves through the active document path.
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::S);
    harness.run();
    assert!(harness.state().status_error().is_none());
    assert!(!harness.state().document().dirty);
    let saved = read_mcrab_path(&path).unwrap();
    assert_eq!(
        saved.region(5).unwrap().kind,
        RegionKind::Text("Updated notes\nSecond line".into())
    );

    // Edit again and click the toolbar Save button.
    harness.get_by_label_contains("Text region 5:").click();
    harness.run();
    harness.key_press(egui::Key::Enter);
    harness.run();
    assert_eq!(harness.state().editing_region(), Some(5));
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    harness.run();
    harness.event(egui::Event::Text("Saved via button".into()));
    harness.run();
    harness.key_press(egui::Key::Escape);
    harness.run();
    assert!(harness.state().document().dirty);
    harness.get_by_label("File").click();
    harness.run();
    harness.get_by_label("Save").click();
    harness.run();
    assert!(!harness.state().document().dirty);
    let saved = read_mcrab_path(&path).unwrap();
    assert_eq!(
        saved.region(5).unwrap().kind,
        RegionKind::Text("Saved via button".into())
    );
    // Canonical bytes rewrite cleanly.
    assert_eq!(
        fs::read_to_string(&path).unwrap(),
        mathcrab_document::to_mcrab_string(&saved).unwrap()
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn dragging_region_and_resize_handle_move_resize_with_undo_redo() {
    let dir = temp_dir("drag-resize");
    let mut app = app_with_paths(&dir);
    let id = app
        .create_region(RegionTool::Text, 0, Position { x: 100.0, y: 100.0 })
        .unwrap();
    assert_eq!(id, 0);
    let mut harness = build_harness(app);
    // Leave the initial edit mode so drag starts a region move. The block needs
    // content, because leaving an empty one removes it.
    harness.event(egui::Event::Text("note".into()));
    harness.run();
    harness.key_press(egui::Key::Escape);
    harness.run();
    assert_eq!(harness.state().editing_region(), None);

    let rect = harness.get_by_label_contains("Text region 0:").rect();
    let start = rect.center();
    let end = start + egui::vec2(80.0, 60.0);
    drag_pointer(&mut harness, start, end);
    let moved = harness.state().document().worksheet.region(0).unwrap().pos;
    let zoom = harness.state().view_model().view.zoom();
    // Dropped regions land on the nearest grid point.
    let origin = harness.state().page_grid(0).origin;
    let snap = |value: f32, origin: f32| origin + ((value - origin) / GRID_PT).round() * GRID_PT;
    let expected_x = snap(100.0 + 80.0 / zoom, origin.x);
    let expected_y = snap(100.0 + 60.0 / zoom, origin.y);
    assert!(
        (moved.x - expected_x).abs() < 0.01 && (moved.y - expected_y).abs() < 0.01,
        "drag moves region by pointer delta in document points: {moved:?}"
    );
    assert_eq!(harness.state().view_model().selected_region, Some(0));
    // Undo/redo via keyboard restores the drag transaction.
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Z);
    harness.run();
    let undone = harness.state().document().worksheet.region(0).unwrap().pos;
    assert!((undone.x - 100.0).abs() < 1e-3 && (undone.y - 100.0).abs() < 1e-3);
    let redo_mods = egui::Modifiers {
        shift: true,
        ..egui::Modifiers::COMMAND
    };
    harness.key_press_modifiers(redo_mods, egui::Key::Z);
    harness.run();
    let redone = harness.state().document().worksheet.region(0).unwrap().pos;
    assert!((redone.x - moved.x).abs() < 1e-3 && (redone.y - moved.y).abs() < 1e-3);

    // Drag the bottom-right resize handle.
    let rect = harness.get_by_label_contains("Text region 0:").rect();
    let width_before = harness.state().sheet().regions[0].bounds.width;
    let height_before = harness.state().sheet().regions[0].bounds.height;
    let handle_start = egui::pos2(rect.max.x + 4.0, rect.max.y + 4.0);
    let handle_end = handle_start + egui::vec2(60.0, 40.0);
    drag_pointer(&mut harness, handle_start, handle_end);
    let resized = harness
        .state()
        .document()
        .worksheet
        .region_size(0)
        .expect("explicit size after handle drag");
    assert!(resized.width > 0.0 && resized.height > 0.0);
    let width_after = harness.state().sheet().regions[0].bounds.width;
    let height_after = harness.state().sheet().regions[0].bounds.height;
    assert!(
        width_after > width_before + 40.0 && height_after > height_before + 20.0,
        "resize handle grows bounds: {width_before}x{height_before} -> {width_after}x{height_after}"
    );
    // Undo restores the absence of explicit size; redo restores it.
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Z);
    harness.run();
    assert_eq!(harness.state().document().worksheet.region_size(0), None);
    harness.key_press_modifiers(redo_mods, egui::Key::Z);
    harness.run();
    assert!(
        harness
            .state()
            .document()
            .worksheet
            .region_size(0)
            .is_some()
    );

    // Save/reopen roundtrip includes the moved/resized metadata.
    let path = dir.join("drag.mcrab");
    assert!(harness.state_mut().save_to_path(&path));
    let saved = read_mcrab_path(&path).unwrap();
    assert_eq!(saved.region(0).unwrap().pos, redone);
    assert!(saved.region_size(0).is_some());
    assert_eq!(
        saved.region(0).unwrap().kind,
        RegionKind::Text("note".into())
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn parsing_reference_keeps_statement_import_used() {
    // Guard that fixture statements parse identically to materialised ASTs.
    let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("sample.mcrab");
    let ws = read_mcrab_path(&fixture).unwrap();
    assert_eq!(
        ws.region(0).unwrap().kind,
        RegionKind::Math(parse_statement("F := 4").unwrap())
    );
}

#[test]
fn recovery_prompt_banner_restores_snapshot_headless() {
    let dir = temp_dir("recovery-prompt");
    let prefs = dir.join("preferences.conf");
    let recovery = dir.join("recovery");
    let mut ws = Worksheet::new("Recovered");
    ws.add(
        Position { x: 48.0, y: 64.0 },
        RegionKind::Text("recovered text".into()),
    );
    let snapshot = write_recovery_snapshot_at(&recovery, &ws, None, 1_700_000_123).unwrap();
    assert!(snapshot.snapshot_path.exists());
    let app = MathcrabApp::with_paths(
        StartupOptions::default(),
        Some(prefs),
        Some(recovery.clone()),
    );
    assert_eq!(app.pending_recovery().len(), 1);
    let mut harness = build_harness(app);
    // The banner row and buttons are present in the toolbar accessibility tree.
    let _ = harness.get_by_label_contains("Unsaved recovery snapshot:");
    harness.get_by_label("Restore snapshot").click();
    harness.run();
    assert!(harness.state().pending_recovery().is_empty());
    assert!(harness.state().document().dirty);
    assert_eq!(harness.state().sheet().regions.len(), 1);
    let RegionDisplayKind::Text { text, .. } = &harness.state().sheet().regions[0].kind else {
        panic!("expected text region");
    };
    assert_eq!(text, "recovered text");
    assert!(!snapshot.snapshot_path.exists());

    // A discarded snapshot is removed and the prompt disappears.
    let _ = write_recovery_snapshot_at(&recovery, &ws, None, 1_700_000_200).unwrap();
    let restarted = MathcrabApp::with_paths(
        StartupOptions::default(),
        Some(dir.join("preferences.conf")),
        Some(recovery.clone()),
    );
    assert_eq!(restarted.pending_recovery().len(), 1);
    let mut harness = build_harness(restarted);
    harness.get_by_label("Discard snapshot").click();
    harness.run();
    assert!(harness.state().pending_recovery().is_empty());
    assert!(list_recovery_snapshots(&recovery).is_empty());

    let _ = fs::remove_dir_all(&dir);
}
