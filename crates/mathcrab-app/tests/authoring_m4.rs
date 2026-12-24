//! Headless M4 worksheet authoring, page, save/reopen, autosave/recovery and
//! unified undo/redo integration tests using synthetic documents and tempdirs.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use mathcrab_app::app::MathcrabApp;
use mathcrab_app::document_io::{
    list_recovery_snapshots, remove_all_recovery, write_recovery_snapshot_at,
};
use mathcrab_app::domain::{EvalOutcome, RegionDisplayKind};
use mathcrab_app::prefs::load_preferences;
use mathcrab_app::startup::StartupOptions;
use mathcrab_app::worksheet_authoring::{MOVE_STEP_PT, RESIZE_STEP_PT, RegionTool};
use mathcrab_document::{Position, RegionKind, read_mcrab_path, to_mcrab_string};
use mathcrab_parser::parse_statement;

static NEXT_DIR: AtomicUsize = AtomicUsize::new(0);

fn temp_dir(label: &str) -> PathBuf {
    let id = NEXT_DIR.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "mathcrab-app-m4-{}-{label}-{id}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn app_with_paths(dir: &Path) -> MathcrabApp {
    let prefs = dir.join("preferences.conf");
    let recovery = dir.join("recovery");
    MathcrabApp::with_paths(StartupOptions::default(), Some(prefs), Some(recovery))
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

fn type_active(app: &mut MathcrabApp, now_ms: u64, text: &str) {
    app.editor_mut().set_now_ms(now_ms);
    assert!(app.editor_mut().insert_text(text));
    app.refresh_sheet();
}

#[test]
fn structural_authoring_undo_redo_preserves_ids_sizes_and_pages() {
    let dir = temp_dir("structural");
    let mut app = app_with_paths(&dir);
    assert_eq!(app.page_count(), 1);
    assert_eq!(app.current_page(), 0);
    assert!(!app.document().dirty);
    assert_eq!(app.document().window_title(), "Untitled - Mathcrab");

    // Create a math region on page 0 and type a live source.
    let id = app
        .create_region(RegionTool::Math, 0, Position { x: 90.0, y: 90.0 })
        .unwrap();
    assert_eq!(id, 0);
    assert_eq!(app.editing_region(), Some(id));
    assert!(app.document().dirty);
    assert!(app.document().window_title().contains(" *"));
    type_active(&mut app, 100, "2 + 3 =");
    assert_eq!(app.editor().active_source(), Some("2 + 3 ="));

    // Moving flushes the text transaction first, then records one structural
    // transaction; live evaluation survives and ids stay stable.
    assert!(app.move_selected_by(MOVE_STEP_PT, 20.0));
    assert_eq!(
        app.document().worksheet.region(id).unwrap().pos,
        Position { x: 100.0, y: 110.0 }
    );
    assert_eq!(app.editing_region(), None);
    assert_eq!(outcome_for(&app, id), Some(EvalOutcome::Value("5".into())));

    // Undo structural move, then text edit, then structural create.
    assert!(app.undo());
    assert_eq!(
        app.document().worksheet.region(id).unwrap().pos,
        Position { x: 90.0, y: 90.0 }
    );
    assert_eq!(app.editor().region_source(id), Some("2 + 3 ="));
    assert!(app.undo());
    assert_eq!(app.editor().region_source(id), Some(""));
    assert_eq!(outcome_for(&app, id), None);
    assert!(app.undo());
    assert!(app.document().worksheet.regions().is_empty());
    assert!(!app.can_undo());
    assert!(app.can_redo());
    assert!(app.document().dirty);

    // Redo all three in order restores create, text and move.
    assert!(app.redo());
    assert_eq!(app.document().worksheet.regions().len(), 1);
    assert_eq!(app.document().worksheet.regions()[0].id, id);
    assert!(app.redo());
    assert_eq!(app.editor().region_source(id), Some("2 + 3 ="));
    assert!(app.redo());
    assert_eq!(
        app.document().worksheet.region(id).unwrap().pos,
        Position { x: 100.0, y: 110.0 }
    );
    assert_eq!(outcome_for(&app, id), Some(EvalOutcome::Value("5".into())));
    assert!(!app.can_redo());

    // Resize via explicit size and undo/redo.
    assert!(app.select_region(id));
    let before_width = app
        .sheet()
        .regions
        .iter()
        .find(|region| region.id == id)
        .unwrap()
        .bounds
        .width;
    assert!(app.resize_selected_by(RESIZE_STEP_PT * 3.0, RESIZE_STEP_PT * 2.0));
    let resized = app.document().worksheet.region_size(id).unwrap();
    assert!(resized.width > 0.0 && resized.height > 0.0);
    let after_width = app
        .sheet()
        .regions
        .iter()
        .find(|region| region.id == id)
        .unwrap()
        .bounds
        .width;
    assert!(
        after_width > before_width,
        "explicit size grows display bounds: {before_width} -> {after_width}"
    );
    assert!(app.undo());
    assert_eq!(app.document().worksheet.region_size(id), None);
    assert!(app.redo());
    assert_eq!(app.document().worksheet.region_size(id), Some(resized));

    // Duplicate preserves kind and explicit size with a fresh unique id.
    let copy = app.duplicate_selected_region().unwrap();
    assert_ne!(copy, id);
    assert_eq!(app.document().worksheet.region_size(copy), Some(resized));
    assert_eq!(
        app.document().worksheet.region_size(id),
        Some(resized),
        "duplicate does not disturb source metadata"
    );
    assert_eq!(
        app.editor().region_source(copy),
        app.editor().region_source(id),
        "live source is duplicated"
    );
    let copy_pos = app.document().worksheet.region(copy).unwrap().pos;
    assert_eq!(
        copy_pos,
        Position {
            x: 100.0 + 16.0,
            y: 110.0 + 16.0
        }
    );

    // Delete/re-undo restores the exact id and its metadata.
    assert_eq!(app.view_model().selected_region, Some(copy));
    assert!(app.delete_selected_region());
    assert!(app.document().worksheet.region(copy).is_none());
    assert_eq!(app.document().worksheet.region_size(copy), None);
    assert!(app.undo());
    assert!(app.document().worksheet.region(copy).is_some());
    assert_eq!(app.document().worksheet.region_size(copy), Some(resized));
    assert_eq!(
        app.editor().region_source(copy),
        app.editor().region_source(id)
    );
    let ids: std::collections::BTreeSet<u64> = app
        .document()
        .worksheet
        .regions()
        .iter()
        .map(|region| region.id)
        .collect();
    assert_eq!(ids.len(), app.document().worksheet.regions().len());

    // Pages: add, create on page 1, cross-page arrow move, remove, undo.
    assert_eq!(app.add_page_current(), Some(1));
    assert_eq!(app.page_count(), 2);
    assert_eq!(app.current_page(), 1);
    let text_id = app
        .create_region(RegionTool::Text, 1, Position { x: 80.0, y: 80.0 })
        .unwrap();
    assert_eq!(app.document().worksheet.region_page(text_id), Some(1));
    assert!(app.edit_selected());
    type_active(&mut app, 200, "notes\nsecond line");
    assert_eq!(app.editor().active_source(), Some("notes\nsecond line"));
    // Moving above the top edge of page 1 crosses to page 0's bottom.
    assert!(app.move_selected_by(0.0, -20.0));
    assert_eq!(app.document().worksheet.region_page(text_id), Some(0));
    assert!(app.document().worksheet.region(text_id).unwrap().pos.y > 650.0);
    assert_eq!(app.current_page(), 0);

    // Undo the move, then remove page 1 (after redoing move page 0 current
    // removes page 0 and keeps one page).
    assert!(app.undo());
    assert_eq!(app.document().worksheet.region_page(text_id), Some(1));
    assert_eq!(
        app.document().worksheet.region(text_id).unwrap().pos,
        Position { x: 80.0, y: 80.0 }
    );
    app.go_to_page(1);
    assert!(app.remove_current_page());
    assert_eq!(app.page_count(), 1);
    // Region on the removed page is relocated, never dropped.
    assert_eq!(app.document().worksheet.region_page(text_id), Some(0));
    assert!(app.undo());
    assert_eq!(app.page_count(), 2);
    assert_eq!(app.current_page(), 1);
    assert_eq!(app.document().worksheet.region_page(text_id), Some(1));

    // Removing the only page is rejected cleanly.
    assert!(app.remove_current_page());
    assert_eq!(app.page_count(), 1);
    assert!(!app.remove_current_page());
    assert!(app.status_error().is_some());

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn moving_region_changes_reading_order_dependencies_and_stale_markers() {
    let dir = temp_dir("reading-order");
    let mut app = app_with_paths(&dir);
    // Region 0 defines x := 2, region 1 evaluates 10 + x (value 12).
    let def = app
        .create_region(RegionTool::Math, 0, Position { x: 72.0, y: 110.0 })
        .unwrap();
    assert!(app.edit_selected());
    type_active(&mut app, 1, "x := 2");
    let eval = app
        .create_region(RegionTool::Math, 0, Position { x: 72.0, y: 140.0 })
        .unwrap();
    assert!(app.edit_selected());
    type_active(&mut app, 2, "10 + x =");
    assert_eq!(
        outcome_for(&app, eval),
        Some(EvalOutcome::Value("12".into()))
    );

    // Move the evaluation above the definition: x is now undefined there.
    assert!(app.select_region(eval));
    assert!(app.move_selected_by(0.0, -200.0));
    let top = app.document().worksheet.page_margins.unwrap().top;
    assert_eq!(app.document().worksheet.region(eval).unwrap().pos.y, top);
    let outcome = outcome_for(&app, eval).expect("evaluation outcome");
    assert!(
        outcome.is_error(),
        "forward reference becomes an error after reorder: {outcome:?}"
    );
    assert_eq!(outcome_for(&app, def), None);

    // Undo restores reading order and the dependent value.
    assert!(app.undo());
    assert_eq!(
        outcome_for(&app, eval),
        Some(EvalOutcome::Value("12".into()))
    );

    // Deleting the definition marks the evaluation as an error; undo restores.
    assert!(app.select_region(def));
    assert!(app.delete_selected_region());
    let after_delete = outcome_for(&app, eval).expect("outcome after delete");
    assert!(after_delete.is_error(), "{after_delete:?}");
    assert!(app.undo());
    assert_eq!(
        outcome_for(&app, eval),
        Some(EvalOutcome::Value("12".into()))
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn save_reopen_canonical_roundtrip_recent_files_and_source_lossiness() {
    let dir = temp_dir("save-roundtrip");
    let mut app = app_with_paths(&dir);
    let math_id = app
        .create_region(RegionTool::Math, 0, Position { x: 72.0, y: 72.0 })
        .unwrap();
    assert!(app.edit_selected());
    type_active(&mut app, 10, "F := 4");
    let text_id = app
        .create_region(RegionTool::Text, 0, Position { x: 72.0, y: 140.0 })
        .unwrap();
    assert!(app.edit_selected());
    type_active(&mut app, 20, "Worksheet notes\nSecond line");
    let eval_id = app
        .create_region(RegionTool::Math, 0, Position { x: 72.0, y: 220.0 })
        .unwrap();
    assert!(app.edit_selected());
    type_active(&mut app, 30, "F * 2 =");
    assert_eq!(
        outcome_for(&app, eval_id),
        Some(EvalOutcome::Value("8".into()))
    );

    // Add page 1 and a text region there; resize eval region on page 0.
    assert!(app.select_region(eval_id));
    assert!(app.resize_selected_by(24.0, 16.0));
    let resized = app.document().worksheet.region_size(eval_id).unwrap();
    let page_one = app.add_page_current().unwrap();
    let page_two_text = app
        .create_region(RegionTool::Text, page_one, Position { x: 48.0, y: 60.0 })
        .unwrap();
    assert!(app.edit_selected());
    type_active(&mut app, 40, "Page two content");

    let path = dir.join("saved.mcrab");
    assert!(
        app.save_to_path(&path),
        "save failed: {:?}",
        app.status_error()
    );
    assert!(!app.document().dirty);
    assert_eq!(app.document().window_title(), "saved.mcrab - Mathcrab");
    let saved_text = fs::read_to_string(&path).unwrap();
    assert!(saved_text.ends_with('\n'));
    // Canonical bytes come from mathcrab-document and parse strictly.
    let parsed_ws = read_mcrab_path(&path).unwrap();
    assert_eq!(parsed_ws.pages.len(), 2);
    assert_eq!(
        saved_text,
        to_mcrab_string(&parsed_ws).unwrap(),
        "saved bytes are canonical .mcrab"
    );
    // Materialised ASTs and exact text are in the document.
    assert_eq!(
        parsed_ws.region(math_id).unwrap().kind,
        RegionKind::Math(parse_statement("F := 4").unwrap())
    );
    assert_eq!(
        parsed_ws.region(eval_id).unwrap().kind,
        RegionKind::Math(parse_statement("F * 2").unwrap())
    );
    assert_eq!(
        parsed_ws.region(text_id).unwrap().kind,
        RegionKind::Text("Worksheet notes\nSecond line".into())
    );
    assert_eq!(
        parsed_ws.region(page_two_text).unwrap().kind,
        RegionKind::Text("Page two content".into())
    );
    assert_eq!(parsed_ws.region_size(eval_id), Some(resized));
    assert_eq!(parsed_ws.region_page(page_two_text), Some(1));

    // Recent files were persisted in preferences with the saved path first.
    let prefs = load_preferences(&dir.join("preferences.conf"));
    assert_eq!(prefs.recent_files.first(), Some(&path));

    // Reopen in a fresh app and verify ids, pages, text, sizes and evaluation.
    let reopened = MathcrabApp::with_paths(
        StartupOptions {
            open: Some(path.clone()),
        },
        Some(dir.join("preferences.conf")),
        Some(dir.join("recovery")),
    );
    assert!(reopened.status_error().is_none());
    assert_eq!(reopened.page_count(), 2);
    assert_eq!(reopened.document().worksheet.regions().len(), 4);
    assert_eq!(
        reopened.document().worksheet.region_size(eval_id),
        Some(resized)
    );
    assert_eq!(
        reopened.document().worksheet.region(text_id).unwrap().kind,
        RegionKind::Text("Worksheet notes\nSecond line".into())
    );
    assert_eq!(
        outcome_for(&reopened, eval_id),
        Some(EvalOutcome::Value("8".into()))
    );
    let RegionDisplayKind::Text { text, .. } = &reopened
        .sheet()
        .regions
        .iter()
        .find(|region| region.id == page_two_text)
        .unwrap()
        .kind
    else {
        panic!("expected text region");
    };
    assert_eq!(text, "Page two content");

    // Source-vs-AST lossiness: an invalid draft keeps the last valid AST;
    // formatting/parentheses normalise through the AST on reopen.
    let mut app2 = app_with_paths(&dir);
    let id = app2
        .create_region(RegionTool::Math, 0, Position { x: 30.0, y: 30.0 })
        .unwrap();
    assert!(app2.edit_selected());
    type_active(&mut app2, 50, "x := 2");
    assert!(app2.select_region(id));
    assert!(app2.edit_selected());
    app2.editor_mut().select_all();
    type_active(&mut app2, 60, "x :=");
    assert!(!app2.editor().region_parse_state(id).unwrap().is_valid());
    // Flush the invalid draft with a harmless structural operation.
    let empty_math = app2
        .create_region(RegionTool::Math, 0, Position { x: 30.0, y: 120.0 })
        .unwrap();
    let lossy_path = dir.join("lossy.mcrab");
    assert!(app2.save_to_path(&lossy_path));
    let lossy_ws = read_mcrab_path(&lossy_path).unwrap();
    assert_eq!(
        lossy_ws.region(id).unwrap().kind,
        RegionKind::Math(parse_statement("x := 2").unwrap()),
        "invalid draft is not persisted; last valid AST is written"
    );
    assert!(
        lossy_ws.region(empty_math).is_none(),
        "an empty math block is not part of the file"
    );
    assert!(app2.document().worksheet.region(empty_math).is_some());

    // Failed save reports an error, leaves the target intact and stays dirty.
    assert!(app2.select_region(empty_math));
    assert!(app2.edit_selected());
    type_active(&mut app2, 70, "5 + 5");
    let blocker = dir.join("not-a-directory");
    fs::write(&blocker, b"file").unwrap();
    let bad_target = blocker.join("nested.mcrab");
    assert!(app2.document().dirty);
    assert!(!app2.save_to_path(&bad_target));
    assert!(app2.status_error().is_some());
    assert!(app2.document().dirty);
    assert_eq!(fs::read(&blocker).unwrap(), b"file");

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn autosave_recovery_prompt_cleanup_and_discard() {
    let dir = temp_dir("recovery-flow");
    let prefs = dir.join("preferences.conf");
    let recovery = dir.join("recovery");
    let mut app = MathcrabApp::with_paths(
        StartupOptions::default(),
        Some(prefs.clone()),
        Some(recovery.clone()),
    );
    let text_id = app
        .create_region(RegionTool::Text, 0, Position { x: 60.0, y: 80.0 })
        .unwrap();
    assert!(app.edit_selected());
    type_active(&mut app, 10, "unsaved recovered text");
    let math_id = app
        .create_region(RegionTool::Math, 0, Position { x: 60.0, y: 160.0 })
        .unwrap();
    assert!(app.edit_selected());
    type_active(&mut app, 20, "21 * 2 =");
    assert!(app.document().dirty);

    let snapshot_path = app.autosave_now().expect("autosave writes snapshot");
    assert!(snapshot_path.exists());
    let listed = list_recovery_snapshots(&recovery);
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].original_path, None);
    assert_eq!(listed[0].display_name(), "Untitled");

    // Simulate a new process: recovery prompt appears and restores dirty doc.
    let mut restarted = MathcrabApp::with_paths(
        StartupOptions::default(),
        Some(prefs.clone()),
        Some(recovery.clone()),
    );
    assert_eq!(restarted.pending_recovery().len(), 1);
    assert_eq!(restarted.pending_recovery()[0].display_name(), "Untitled");
    assert!(restarted.restore_recovery());
    assert!(restarted.pending_recovery().is_empty());
    assert!(restarted.document().dirty);
    assert!(restarted.document().window_title().contains(" *"));
    assert_eq!(restarted.document().worksheet.regions().len(), 2);
    assert_eq!(
        outcome_for(&restarted, math_id),
        Some(EvalOutcome::Value("42".into()))
    );
    let RegionDisplayKind::Text { text, .. } = &restarted
        .sheet()
        .regions
        .iter()
        .find(|region| region.id == text_id)
        .unwrap()
        .kind
    else {
        panic!("expected text region");
    };
    assert_eq!(text, "unsaved recovered text");
    assert!(list_recovery_snapshots(&recovery).is_empty());
    assert!(!restarted.restore_recovery());

    // Autosave then successful save cleans the snapshot; discard cleans too.
    let _ = restarted
        .autosave_now()
        .expect("dirty document autosaves again");
    assert_eq!(list_recovery_snapshots(&recovery).len(), 1);
    let saved_path = dir.join("restored.mcrab");
    assert!(restarted.save_to_path(&saved_path));
    assert!(list_recovery_snapshots(&recovery).is_empty());
    assert!(!restarted.document().dirty);

    // Discard removes a pending snapshot without touching the current doc.
    let doc = {
        let ws = read_mcrab_path(&saved_path).unwrap();
        to_mcrab_string(&ws).unwrap()
    };
    assert!(doc.contains("unsaved recovered text"));
    let extra = write_recovery_snapshot_at(
        &recovery,
        &read_mcrab_path(&saved_path).unwrap(),
        Some(Path::new("/tmp/other.mcrab")),
        1_700_000_000,
    )
    .unwrap();
    assert!(extra.snapshot_path.exists());
    let mut blank = MathcrabApp::with_paths(
        StartupOptions::default(),
        Some(prefs.clone()),
        Some(recovery.clone()),
    );
    assert_eq!(blank.pending_recovery().len(), 1);
    assert!(blank.discard_recovery());
    assert!(blank.pending_recovery().is_empty());
    assert!(!extra.snapshot_path.exists());
    assert_eq!(blank.sheet().regions.len(), 0);

    // Recent list persists across app instances.
    let reopened = MathcrabApp::with_paths(
        StartupOptions {
            open: Some(saved_path.clone()),
        },
        Some(prefs.clone()),
        Some(recovery.clone()),
    );
    assert!(reopened.status_error().is_none());
    let prefs_loaded = load_preferences(&prefs);
    assert_eq!(prefs_loaded.recent_files.first(), Some(&saved_path));
    assert!(remove_all_recovery(&recovery).is_ok());

    let _ = fs::remove_dir_all(&dir);
}
