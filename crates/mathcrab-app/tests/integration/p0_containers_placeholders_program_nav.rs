//! Regression tests for the P0 blockers fixed in
//! `fix/p0-containers-placeholders-program-nav`:
//! - P0-2 incomplete placeholder expressions survive commit/reopen/undo
//! - P0-3 editable three-band solve blocks with live core evaluation
//! - P0-4 collapsible areas containing typed/dragged child regions
//! - P0-5 program keyboard flow after a loop body and Prime program styling

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use mathcrab_app::app::MathcrabApp;
use mathcrab_app::document_regions::{self, DocumentRegionKind};
use mathcrab_app::domain::{EvalOutcome, RegionDisplayKind};
use mathcrab_app::startup::StartupOptions;
use mathcrab_app::worksheet_authoring::RegionTool;
use mathcrab_core::{Expr, Statement};
use mathcrab_document::{Position, RegionKind, SolveBlockRole, Worksheet, to_mcrab_string};

static NEXT_DIR: AtomicUsize = AtomicUsize::new(0);

fn temp_dir(label: &str) -> PathBuf {
    let id = NEXT_DIR.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("mathcrab-p0-{}-{label}-{id}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn write_worksheet(dir: &Path, name: &str, worksheet: &Worksheet) -> PathBuf {
    let path = dir.join(name);
    fs::write(&path, to_mcrab_string(worksheet).unwrap()).unwrap();
    path
}

fn app_with_path(path: &Path) -> MathcrabApp {
    let app = MathcrabApp::with_paths(
        StartupOptions {
            open: Some(path.to_path_buf()),
        },
        None,
        None,
    );
    assert!(app.status_error().is_none(), "{:?}", app.status_error());
    app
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

fn drag_canvas(harness: &mut Harness<'static, MathcrabApp>, start: egui::Pos2, end: egui::Pos2) {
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

fn solve_band_center(
    harness: &Harness<'static, MathcrabApp>,
    block_id: u64,
    role: SolveBlockRole,
) -> egui::Pos2 {
    let region = harness
        .state()
        .sheet()
        .document_region(block_id)
        .expect("solve block display")
        .clone();
    let visual = harness
        .state()
        .sheet()
        .layout
        .solve_block(block_id)
        .expect("solve block visual")
        .clone();
    let band = visual
        .bands
        .iter()
        .find(|band| band.role == role)
        .expect("band");
    let rect = harness
        .get_by_label_contains(&format!("Solve block {block_id}"))
        .rect();
    let x = rect.min.x
        + ((band.content_rect.x + 28.0).max(4.0) / region.bounds.width.max(1.0)) * rect.width();
    let y = rect.min.y
        + ((band.rect.y + band.rect.height * 0.5) / region.bounds.height.max(1.0)) * rect.height();
    egui::pos2(x, y)
}

fn area_body_center(harness: &Harness<'static, MathcrabApp>, area_id: u64) -> egui::Pos2 {
    let visual = harness
        .state()
        .sheet()
        .layout
        .area(area_id)
        .expect("area visual")
        .clone();
    let rect = harness
        .get_by_label_contains(&format!("Collapsible area {area_id}"))
        .rect();
    let scale = rect.width() / visual.width.max(1.0);
    let y = rect.min.y + (visual.collapsed_height + 22.0) * scale;
    egui::pos2(rect.min.x + rect.width() * 0.68, y.min(rect.max.y - 4.0))
}

#[test]
fn incomplete_placeholder_expression_survives_commit_reopen_and_undo() {
    let dir = temp_dir("incomplete");
    let mut ws = Worksheet::new("incomplete");
    let id = ws.add(
        Position { x: 72.0, y: 72.0 },
        RegionKind::Math(Statement::Define {
            name: "Q".into(),
            expr: Expr::Number(7.0),
        }),
    );
    let path = write_worksheet(&dir, "incomplete.mcrab", &ws);
    let mut harness = build_harness(app_with_path(&path));

    harness.get_by_label_contains("Math region 0:").click();
    harness.run();
    // Clicking math edits it; Escape keeps it selected for keyboard entry.
    harness.key_press(egui::Key::Escape);
    harness.run();
    harness.key_press(egui::Key::Enter);
    harness.run();
    assert_eq!(harness.state().editing_region(), Some(id));
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    harness.run();
    harness.key_press(egui::Key::Backspace);
    harness.run();
    harness.event(egui::Event::Text("Q:7*".into()));
    harness.run();
    harness.key_press_modifiers(
        egui::Modifiers::COMMAND | egui::Modifiers::SHIFT,
        egui::Key::I,
    );
    harness.run();
    harness.event(egui::Event::Text("0".into()));
    harness.run();
    harness.key_press(egui::Key::Tab);
    harness.run();
    harness.event(egui::Event::Text("5".into()));
    harness.run();
    let before_escape = harness
        .state()
        .editor()
        .active_source()
        .unwrap_or_default()
        .to_string();
    assert!(before_escape.contains('∫'), "{before_escape}");
    assert!(before_escape.contains('▯'), "{before_escape}");
    harness.key_press(egui::Key::Escape);
    harness.run();
    assert_eq!(harness.state().editing_region(), None);

    // Committing keeps the incomplete integral and placeholders intact;
    // there is no stale `Q := 7` fallback or raw parse error.
    let committed = harness
        .state()
        .editor()
        .region_source(id)
        .unwrap_or_default()
        .to_string();
    assert_eq!(committed, before_escape);
    let RegionDisplayKind::Math {
        source,
        parse_error,
        outcome,
        ..
    } = &harness
        .state()
        .sheet()
        .regions
        .iter()
        .find(|region| region.id == id)
        .unwrap()
        .kind
    else {
        panic!("expected math region");
    };
    assert_eq!(source, &before_escape);
    assert!(parse_error.is_none(), "{parse_error:?}");
    assert!(outcome.is_none(), "{outcome:?}");
    assert_ne!(source, "Q := 7");

    // Re-opening edit mode restores the full structural tree instead of
    // falling back to the last valid statement.
    harness.key_press(egui::Key::Enter);
    harness.run();
    assert_eq!(harness.state().editing_region(), Some(id));
    let struct_editor = harness.state().struct_editor().expect("struct editor");
    assert!(struct_editor.has_placeholders());
    let reopened = struct_editor.to_canonical_source();
    assert!(reopened.contains('∫'), "{reopened}");
    assert!(reopened.contains('▯'), "{reopened}");
    assert_ne!(reopened, "Q := 7");
    harness.key_press(egui::Key::Escape);
    harness.run();

    // Undo/redo through app history retains the placeholder-bearing source.
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Z);
    harness.run();
    let after_undo = harness
        .state()
        .editor()
        .region_source(id)
        .unwrap_or_default()
        .to_string();
    assert_ne!(after_undo, "Q := 7");
    harness.key_press_modifiers(
        egui::Modifiers::COMMAND | egui::Modifiers::SHIFT,
        egui::Key::Z,
    );
    harness.run();
    let after_redo = harness
        .state()
        .editor()
        .region_source(id)
        .unwrap_or_default()
        .to_string();
    assert!(after_redo.contains('∫'), "{after_redo}");
    assert!(after_redo.contains('▯'), "{after_redo}");
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn solve_block_bands_create_edit_evaluate_and_persist_math_regions() {
    let dir = temp_dir("solve-block");
    let mut app = app_with_paths(&dir);
    let block_id = app.insert_solve_block().expect("solve block inserted");
    let mut harness = build_harness(app);
    harness.run();

    // Empty clean block: no hardcoded demo children or demo result.
    {
        let RegionKind::SolveBlock(block) = &harness
            .state()
            .document()
            .worksheet
            .region(block_id)
            .unwrap()
            .kind
        else {
            panic!("solve block expected");
        };
        assert!(block.children.is_empty());
    }

    // Guess Values band: click-to-type `x := 1`.
    let guess_point = solve_band_center(&harness, block_id, SolveBlockRole::Guess);
    click_canvas_at(&mut harness, guess_point);
    assert!(harness.state().editing_region().is_some());
    harness.event(egui::Event::Text("x:1".into()));
    harness.run();
    harness.key_press(egui::Key::Escape);
    harness.run();

    // Constraints band: click-to-type `x^2 = 9` (plain `=` in a constraint
    // band inserts the equality operator).
    let constraint_point = solve_band_center(&harness, block_id, SolveBlockRole::Constraint);
    click_canvas_at(&mut harness, constraint_point);
    assert!(harness.state().editing_region().is_some());
    harness.event(egui::Event::Text("x^2=9".into()));
    harness.run();
    let constraint_source = harness
        .state()
        .editor()
        .active_source()
        .unwrap_or_default()
        .to_string();
    assert!(constraint_source.contains("=="), "{constraint_source}");
    harness.key_press(egui::Key::Escape);
    harness.run();

    // Solver band: click-to-type `Find(x) =`.
    let solver_point = solve_band_center(&harness, block_id, SolveBlockRole::Solver);
    click_canvas_at(&mut harness, solver_point);
    assert!(harness.state().editing_region().is_some());
    harness.event(egui::Event::Text("Find(x)=".into()));
    harness.run();

    let RegionKind::SolveBlock(block) = &harness
        .state()
        .document()
        .worksheet
        .region(block_id)
        .unwrap()
        .kind
    else {
        panic!("solve block expected");
    };
    assert_eq!(block.children.len(), 3);
    assert_eq!(block.children[0].role, SolveBlockRole::Guess);
    assert_eq!(block.children[1].role, SolveBlockRole::Constraint);
    assert_eq!(block.children[2].role, SolveBlockRole::Solver);
    let solver_child_id = block.children[2].region.id;

    // Live solve-block evaluation renders `= 3` beside the solver child.
    let solver_outcome = outcome_for(harness.state(), solver_child_id)
        .expect("solver child result should be evaluated live");
    assert!(
        !solver_outcome.is_error(),
        "unexpected solver error: {solver_outcome:?}"
    );
    let value = solver_outcome
        .text()
        .parse::<f64>()
        .unwrap_or_else(|_| panic!("expected numeric solution, got {:?}", solver_outcome.text()));
    assert!(
        (value - 3.0).abs() < 1e-3 || (value + 3.0).abs() < 1e-3,
        "{value}"
    );
    let display = harness
        .state()
        .sheet()
        .document_region(block_id)
        .expect("solve block display");
    let DocumentRegionKind::SolveBlock {
        result: Some(Ok(eval)),
        ..
    } = &display.kind
    else {
        panic!("expected live solve result, got {:?}", display.kind);
    };
    assert!(
        eval.result_text == "3" || eval.result_text == "-3",
        "{}",
        eval.result_text
    );
    harness.key_press(egui::Key::Escape);
    harness.run();

    // Deleting a child region removes it from its band; undo restores it and
    // live evaluation resumes.
    assert!(harness.state_mut().select_region(solver_child_id));
    assert!(harness.state_mut().delete_selected_region());
    harness.run();
    {
        let RegionKind::SolveBlock(block) = &harness
            .state()
            .document()
            .worksheet
            .region(block_id)
            .unwrap()
            .kind
        else {
            panic!("solve block expected");
        };
        assert_eq!(block.children.len(), 2);
    }
    assert!(matches!(
        &harness
            .state()
            .sheet()
            .document_region(block_id)
            .unwrap()
            .kind,
        DocumentRegionKind::SolveBlock { result: None, .. }
    ));
    assert!(harness.state_mut().undo());
    harness.run();
    {
        let RegionKind::SolveBlock(block) = &harness
            .state()
            .document()
            .worksheet
            .region(block_id)
            .unwrap()
            .kind
        else {
            panic!("solve block expected");
        };
        assert_eq!(block.children.len(), 3);
    }
    assert!(matches!(
        &harness
            .state()
            .sheet()
            .document_region(block_id)
            .unwrap()
            .kind,
        DocumentRegionKind::SolveBlock {
            result: Some(Ok(_)),
            ..
        }
    ));

    // Save and reopen: solve block children and their math survive in .mcrab.
    let path = dir.join("solve-block.mcrab");
    assert!(harness.state_mut().save_to_path(&path));
    let reopened = app_with_path(&path);
    let RegionKind::SolveBlock(saved_block) =
        &reopened.document().worksheet.region(block_id).unwrap().kind
    else {
        panic!("saved solve block expected");
    };
    assert_eq!(saved_block.children.len(), 3);
    let RegionKind::Math(Statement::Define { name, .. }) = &saved_block.children[0].region.kind
    else {
        panic!("saved guess math expected");
    };
    assert_eq!(name, "x");
    let solver_display = reopened
        .sheet()
        .document_region(block_id)
        .expect("reopened solve block display");
    assert!(matches!(
        &solver_display.kind,
        DocumentRegionKind::SolveBlock {
            result: Some(Ok(_)),
            ..
        }
    ));
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn collapsible_area_contains_typed_and_dragged_regions_and_collapses_cleanly() {
    let dir = temp_dir("area-containers");
    let mut ws = Worksheet::new("areas");
    let wrapped_id = ws.add(
        Position { x: 72.0, y: 72.0 },
        RegionKind::Math(Statement::Define {
            name: "a".into(),
            expr: Expr::Number(1.0),
        }),
    );
    let path = write_worksheet(&dir, "areas.mcrab", &ws);
    let mut app = app_with_path(&path);
    assert!(app.select_region(wrapped_id));
    let area_id = app.insert_collapsible_area().expect("area inserted");
    // Selected regions are wrapped into the new area.
    {
        let RegionKind::Area(area) = &app.document().worksheet.region(area_id).unwrap().kind else {
            panic!("area expected");
        };
        assert_eq!(area.children.len(), 1);
        assert_eq!(area.children[0].id, wrapped_id);
    }
    // Add a downstream region below the area after wrapping.
    let downstream_id = app
        .create_region(RegionTool::Math, 0, Position { x: 72.0, y: 360.0 })
        .unwrap();
    app.editor_mut().insert_text("a*10 =");
    app.refresh_sheet();
    let mut harness = build_harness(app);
    harness.run();
    harness.key_press(egui::Key::Escape);
    harness.run();
    assert_eq!(
        outcome_for(harness.state(), downstream_id),
        Some(EvalOutcome::Value("10".into()))
    );

    // Click inside the expanded area body and type -> creates a real child.
    let body_center = area_body_center(&harness, area_id);
    click_canvas_at(&mut harness, body_center);
    harness.run();
    harness.event(egui::Event::Text("b:5".into()));
    harness.run();
    harness.key_press(egui::Key::Escape);
    harness.run();
    let child_ids: Vec<u64> = {
        let RegionKind::Area(area) = &harness
            .state()
            .document()
            .worksheet
            .region(area_id)
            .unwrap()
            .kind
        else {
            panic!("area expected");
        };
        assert_eq!(area.children.len(), 2);
        area.children.iter().map(|child| child.id).collect()
    };
    let typed_child = *child_ids.last().unwrap();
    assert_eq!(
        harness.state().editor().region_source(typed_child),
        Some("b := 5")
    );
    assert!(
        harness
            .state()
            .sheet()
            .regions
            .iter()
            .any(|region| region.id == typed_child),
        "new area child must render inside the expanded area"
    );
    let area_display = harness
        .state()
        .sheet()
        .document_region(area_id)
        .expect("area display")
        .accessible_label();
    assert!(area_display.contains("2 child region(s)"), "{area_display}");

    // Create a top-level region outside the area and drag it into the area.
    let outside_id = harness
        .state_mut()
        .create_region(RegionTool::Math, 0, Position { x: 320.0, y: 72.0 })
        .unwrap();
    harness.run();
    harness.event(egui::Event::Text("d:9".into()));
    harness.run();
    harness.key_press(egui::Key::Escape);
    harness.run();
    assert!(
        document_regions::parent_area_of(&harness.state().document().worksheet, outside_id)
            .is_none()
    );
    let outside_rect = harness
        .get_by_label_contains(&format!("Math region {outside_id}:"))
        .rect();
    let area_rect = harness
        .get_by_label_contains(&format!("Collapsible area {area_id}"))
        .rect();
    let drop_point = egui::pos2(area_rect.min.x + 60.0, area_rect.max.y - 10.0);
    drag_canvas(&mut harness, outside_rect.center(), drop_point);
    assert_eq!(
        document_regions::parent_area_of(&harness.state().document().worksheet, outside_id),
        Some(area_id),
        "dragging a top-level region into an expanded area adopts it"
    );
    {
        let RegionKind::Area(area) = &harness
            .state()
            .document()
            .worksheet
            .region(area_id)
            .unwrap()
            .kind
        else {
            panic!("area expected");
        };
        assert_eq!(area.children.len(), 3);
    }

    // Drag the adopted child back out of the area -> detaches to top level.
    let adopted_rect = harness
        .get_by_label_contains(&format!("Math region {outside_id}:"))
        .rect();
    let area_rect_after_adopt = harness
        .get_by_label_contains(&format!("Collapsible area {area_id}"))
        .rect();
    let drop_out = egui::pos2(
        area_rect_after_adopt.min.x + 20.0,
        area_rect_after_adopt.max.y + 80.0,
    );
    drag_canvas(&mut harness, adopted_rect.center(), drop_out);
    let detached_id = harness
        .state()
        .document()
        .worksheet
        .regions()
        .iter()
        .find(|region| harness.state().editor().region_source(region.id) == Some("d := 9"))
        .map(|region| region.id)
        .expect("detached region must become top-level");
    assert!(
        document_regions::parent_area_of(&harness.state().document().worksheet, detached_id)
            .is_none(),
        "dragging an area child outside detaches it"
    );
    {
        let RegionKind::Area(area) = &harness
            .state()
            .document()
            .worksheet
            .region(area_id)
            .unwrap()
            .kind
        else {
            panic!("area expected");
        };
        assert_eq!(area.children.len(), 2);
        assert!(!area.children.iter().any(|child| child.id == outside_id));
    }

    // Collapse: all children hide and the downstream region moves up cleanly.
    let expanded_y = harness
        .state()
        .sheet()
        .regions
        .iter()
        .find(|region| region.id == downstream_id)
        .unwrap()
        .pos
        .y;
    let collapsed = harness
        .state_mut()
        .toggle_area_collapsed(area_id)
        .expect("toggle");
    assert!(collapsed);
    harness.run();
    assert!(
        !harness
            .state()
            .sheet()
            .regions
            .iter()
            .any(|region| child_ids.contains(&region.id)),
        "collapsed area must hide every child region"
    );
    let collapsed_y = harness
        .state()
        .sheet()
        .regions
        .iter()
        .find(|region| region.id == downstream_id)
        .unwrap()
        .pos
        .y;
    assert!(
        collapsed_y < expanded_y - 20.0,
        "collapsed area must pull downstream regions up: {collapsed_y} vs {expanded_y}"
    );
    // Area children still evaluate in reading order while collapsed.
    assert_eq!(
        outcome_for(harness.state(), downstream_id),
        Some(EvalOutcome::Value("10".into()))
    );
    // Expand restores children and downstream position.
    assert_eq!(
        harness.state_mut().toggle_area_collapsed(area_id),
        Some(false)
    );
    harness.run();
    assert!(
        harness
            .state()
            .sheet()
            .regions
            .iter()
            .any(|region| region.id == typed_child)
    );
    let restored_y = harness
        .state()
        .sheet()
        .regions
        .iter()
        .find(|region| region.id == downstream_id)
        .unwrap()
        .pos
        .y;
    assert!((restored_y - expanded_y).abs() < 1e-3);

    // Persist area + children across save/reopen.
    let path2 = dir.join("areas-saved.mcrab");
    assert!(harness.state_mut().save_to_path(&path2));
    let reopened = app_with_path(&path2);
    let RegionKind::Area(saved_area) = &reopened.document().worksheet.region(area_id).unwrap().kind
    else {
        panic!("saved area expected");
    };
    assert_eq!(saved_area.children.len(), 2);
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn inserting_area_without_selection_places_it_below_existing_regions() {
    let dir = temp_dir("area-no-overlap");
    let mut ws = Worksheet::new("area placement");
    let top_id = ws.add(
        Position { x: 72.0, y: 72.0 },
        RegionKind::Math(Statement::Define {
            name: "x".into(),
            expr: Expr::Number(2.0),
        }),
    );
    let top_height = {
        let displays = mathcrab_app::domain::evaluate_worksheet(&ws);
        displays
            .iter()
            .find(|region| region.id == top_id)
            .map_or(24.0, |region| region.bounds.height)
    };
    let path = write_worksheet(&dir, "area-placement.mcrab", &ws);
    let mut app = app_with_path(&path);
    assert!(app.insert_collapsible_area().is_some());
    let area_id = app
        .sheet()
        .document_regions
        .iter()
        .find(|region| matches!(region.kind, DocumentRegionKind::Area { .. }))
        .map(|region| region.id)
        .expect("area exists");
    let area_pos = app.document().worksheet.region(area_id).unwrap().pos;
    assert!(
        area_pos.y >= 72.0 + top_height,
        "new area must not overlap existing region: area y={} existing bottom={}",
        area_pos.y,
        72.0 + top_height
    );
    assert!(
        document_regions::find_region(&app.document().worksheet, area_id)
            .is_some_and(|region| matches!(region.kind, RegionKind::Area(_)))
    );
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn program_keyboard_authoring_for_loop_and_outer_return_evaluates_55() {
    let dir = temp_dir("program-nav");
    let mut ws = Worksheet::new("program");
    ws.add(
        Position { x: 72.0, y: 72.0 },
        RegionKind::Math(Statement::Evaluate(Expr::Number(0.0))),
    );
    let path = write_worksheet(&dir, "program.mcrab", &ws);
    let mut harness = build_harness(app_with_path(&path));

    harness.get_by_label_contains("Math region 0:").click();
    harness.run();
    // Clicking math edits it; Escape keeps it selected for keyboard entry.
    harness.key_press(egui::Key::Escape);
    harness.run();
    harness.key_press(egui::Key::Enter);
    harness.run();
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    harness.run();
    harness.key_press(egui::Key::Backspace);
    harness.run();
    harness.event(egui::Event::Text("f(n):".into()));
    harness.run();
    harness.event(egui::Event::Text("]".into()));
    harness.run();
    harness.event(egui::Event::Text("s{0".into()));
    harness.run();
    harness.key_press(egui::Key::Enter);
    harness.run();

    // Insert `for` from the Math -> Programming ribbon menu on the new line.
    harness.get_by_label("Math").click();
    harness.run();
    harness.get_by_label("Programming").click();
    harness.run();
    harness.get_by_label("for").click();
    harness.run();
    harness.event(egui::Event::Text("i".into()));
    harness.run();
    harness.key_press(egui::Key::Tab);
    harness.run();
    harness.event(egui::Event::Text("1..n".into()));
    harness.run();
    harness.key_press(egui::Key::Tab);
    harness.run();
    harness.event(egui::Event::Text("s{".into()));
    harness.run();
    harness.event(egui::Event::Text("s+i^2".into()));
    harness.run();
    // Enter adds an empty inner line; a second Enter on that empty inner
    // line exits the loop body and creates the outer return line.
    harness.key_press(egui::Key::Enter);
    harness.run();
    harness.key_press(egui::Key::Enter);
    harness.run();
    harness.event(egui::Event::Text("s".into()));
    harness.run();
    let source = harness
        .state()
        .editor()
        .active_source()
        .unwrap_or_default()
        .to_string();
    assert_eq!(
        source,
        "f(n) := { s ← 0; for i in 1..n { s ← s + i^2 }; s }"
    );
    harness.key_press(egui::Key::Escape);
    harness.run();

    // Evaluate f(5) = 55 in a second region.
    let call_id = harness
        .state_mut()
        .create_region(RegionTool::Math, 0, Position { x: 72.0, y: 220.0 })
        .unwrap();
    harness.run();
    harness.event(egui::Event::Text("f(5)=".into()));
    harness.run();
    assert_eq!(
        outcome_for(harness.state(), call_id),
        Some(EvalOutcome::Value("55".into()))
    );
    let _ = fs::remove_dir_all(dir);
}

fn app_with_path_and_dirs(path: &Path, dir: &Path) -> MathcrabApp {
    let app = MathcrabApp::with_paths(
        StartupOptions {
            open: Some(path.to_path_buf()),
        },
        Some(dir.join("preferences.conf")),
        Some(dir.join("recovery")),
    );
    assert!(app.status_error().is_none(), "{:?}", app.status_error());
    app
}

fn solve_band_blank_point(
    harness: &Harness<'static, MathcrabApp>,
    block_id: u64,
    role: SolveBlockRole,
) -> egui::Pos2 {
    let region = harness
        .state()
        .sheet()
        .document_region(block_id)
        .expect("solve block display")
        .clone();
    let visual = harness
        .state()
        .sheet()
        .layout
        .solve_block(block_id)
        .expect("solve block visual")
        .clone();
    let band = visual
        .bands
        .iter()
        .find(|band| band.role == role)
        .expect("band");
    let rect = harness
        .get_by_label_contains(&format!("Solve block {block_id}"))
        .rect();
    let x = rect.min.x
        + ((band.content_rect.x + band.content_rect.width - 8.0).max(4.0)
            / region.bounds.width.max(1.0))
            * rect.width();
    let y = rect.min.y
        + ((band.rect.y + band.rect.height * 0.5) / region.bounds.height.max(1.0)) * rect.height();
    egui::pos2(x, y)
}

fn type_in_solve_band(
    harness: &mut Harness<'static, MathcrabApp>,
    block_id: u64,
    role: SolveBlockRole,
    text: &str,
) {
    let point = solve_band_blank_point(harness, block_id, role);
    click_canvas_at(harness, point);
    assert!(
        harness.state().editing_region().is_some(),
        "click in {role:?} band should start editing"
    );
    harness.event(egui::Event::Text(text.into()));
    harness.run();
    harness.key_press(egui::Key::Escape);
    harness.run();
}

#[test]
fn incomplete_placeholders_survive_click_away_and_save_cleanly() {
    let dir = temp_dir("incomplete-save");
    let mut ws = Worksheet::new("incomplete save");
    let id = ws.add(
        Position { x: 72.0, y: 72.0 },
        RegionKind::Math(Statement::Define {
            name: "Q".into(),
            expr: Expr::Number(7.0),
        }),
    );
    let path = write_worksheet(&dir, "incomplete-save.mcrab", &ws);
    let mut harness = build_harness(app_with_path_and_dirs(&path, &dir));

    harness.get_by_label_contains("Math region 0:").click();
    harness.run();
    // Clicking math edits it; Escape keeps it selected for keyboard entry.
    harness.key_press(egui::Key::Escape);
    harness.run();
    harness.key_press(egui::Key::Enter);
    harness.run();
    assert_eq!(harness.state().editing_region(), Some(id));
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    harness.run();
    harness.key_press(egui::Key::Backspace);
    harness.run();
    harness.event(egui::Event::Text("Q:7*".into()));
    harness.run();
    harness.key_press_modifiers(
        egui::Modifiers::COMMAND | egui::Modifiers::SHIFT,
        egui::Key::I,
    );
    harness.run();
    harness.event(egui::Event::Text("0".into()));
    harness.run();
    harness.key_press(egui::Key::Tab);
    harness.run();
    harness.event(egui::Event::Text("5".into()));
    harness.run();
    let expected = harness
        .state()
        .editor()
        .active_source()
        .unwrap_or_default()
        .to_string();
    assert!(expected.contains('∫'), "{expected}");
    assert!(expected.contains('▯'), "{expected}");

    // Click away on the empty page: edit mode closes but the placeholder
    // source and placeholder layout remain, without a parse error.
    let region_rect = harness.get_by_label_contains("Math region 0:").rect();
    click_canvas_at(
        &mut harness,
        egui::pos2(region_rect.max.x + 120.0, region_rect.max.y + 120.0),
    );
    assert_eq!(harness.state().editing_region(), None);
    let source = harness
        .state()
        .editor()
        .region_source(id)
        .unwrap_or_default()
        .to_string();
    assert_eq!(source, expected);
    let RegionDisplayKind::Math {
        parse_error,
        outcome,
        ..
    } = &harness
        .state()
        .sheet()
        .regions
        .iter()
        .find(|region| region.id == id)
        .unwrap()
        .kind
    else {
        panic!("expected math region");
    };
    assert!(parse_error.is_none(), "{parse_error:?}");
    assert!(outcome.is_none(), "{outcome:?}");

    // Re-open edit mode after clicking away: the structural tree still has
    // its integral and empty placeholder slots.
    harness.get_by_label_contains("Math region 0:").click();
    harness.run();
    // Clicking math edits it; Escape keeps it selected for keyboard entry.
    harness.key_press(egui::Key::Escape);
    harness.run();
    harness.key_press(egui::Key::Enter);
    harness.run();
    assert_eq!(harness.state().editing_region(), Some(id));
    let reopened_struct = harness.state().struct_editor().expect("struct editor");
    assert!(reopened_struct.has_placeholders());
    let reopened_source = reopened_struct.to_canonical_source();
    assert!(reopened_source.contains('∫'), "{reopened_source}");
    assert!(reopened_source.contains('▯'), "{reopened_source}");
    harness.key_press(egui::Key::Escape);
    harness.run();

    // Autosave and save must not fail or report errors with placeholders in
    // the live source.
    let snapshot = harness.state_mut().autosave_now();
    assert!(
        snapshot.is_some(),
        "autosave should write a recovery snapshot: {:?}",
        harness.state().status_error()
    );
    assert!(harness.state().status_error().is_none());
    let saved = dir.join("saved-incomplete.mcrab");
    assert!(harness.state_mut().save_to_path(&saved));
    assert!(harness.state().status_error().is_none());
    let reopened = app_with_path(&saved);
    assert!(reopened.status_error().is_none());
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn solve_block_typed_constraints_support_equality_inequalities_and_undo() {
    let dir = temp_dir("solve-block-constraints");
    let mut app = app_with_paths(&dir);
    let block_id = app.insert_solve_block().expect("solve block inserted");
    let mut harness = build_harness(app);
    harness.run();

    type_in_solve_band(&mut harness, block_id, SolveBlockRole::Guess, "x:2");
    type_in_solve_band(&mut harness, block_id, SolveBlockRole::Guess, "y:1");
    type_in_solve_band(&mut harness, block_id, SolveBlockRole::Constraint, "x^2==9");
    type_in_solve_band(&mut harness, block_id, SolveBlockRole::Constraint, "y=4");
    type_in_solve_band(&mut harness, block_id, SolveBlockRole::Constraint, "x>=0");
    type_in_solve_band(&mut harness, block_id, SolveBlockRole::Constraint, "x<=5");

    let constraint_sources: Vec<String> = {
        let RegionKind::SolveBlock(block) = &harness
            .state()
            .document()
            .worksheet
            .region(block_id)
            .unwrap()
            .kind
        else {
            panic!("solve block expected");
        };
        assert_eq!(block.children.len(), 6);
        assert_eq!(
            block
                .children
                .iter()
                .filter(|child| child.role == SolveBlockRole::Guess)
                .count(),
            2
        );
        let constraints: Vec<u64> = block
            .children
            .iter()
            .filter(|child| child.role == SolveBlockRole::Constraint)
            .map(|child| child.region.id)
            .collect();
        assert_eq!(constraints.len(), 4);
        constraints
            .iter()
            .map(|id| {
                harness
                    .state()
                    .editor()
                    .region_source(*id)
                    .unwrap_or_default()
                    .to_string()
            })
            .collect()
    };
    assert_eq!(
        constraint_sources,
        vec![
            "x^2 == 9".to_string(),
            "y == 4".to_string(),
            "x >= 0".to_string(),
            "x <= 5".to_string()
        ]
    );

    type_in_solve_band(&mut harness, block_id, SolveBlockRole::Solver, "Find(x,y)=");
    let solver_id = {
        let RegionKind::SolveBlock(block) = &harness
            .state()
            .document()
            .worksheet
            .region(block_id)
            .unwrap()
            .kind
        else {
            panic!("solve block expected");
        };
        assert_eq!(block.children.len(), 7);
        block
            .children
            .iter()
            .find(|child| child.role == SolveBlockRole::Solver)
            .unwrap()
            .region
            .id
    };
    let solver_outcome = outcome_for(harness.state(), solver_id).expect("solver outcome");
    assert!(!solver_outcome.is_error(), "{solver_outcome:?}");
    let text = solver_outcome.text();
    assert!(text.contains('3') && text.contains('4'), "{text}");

    // Edit an existing guess region (double-click/Enter path via selection).
    let guess_id = {
        let RegionKind::SolveBlock(block) = &harness
            .state()
            .document()
            .worksheet
            .region(block_id)
            .unwrap()
            .kind
        else {
            panic!("solve block expected");
        };
        block.children[0].region.id
    };
    assert!(harness.state_mut().select_region(guess_id));
    harness.run();
    harness.key_press(egui::Key::Enter);
    harness.run();
    assert_eq!(harness.state().editing_region(), Some(guess_id));
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    harness.run();
    harness.key_press(egui::Key::Backspace);
    harness.run();
    harness.event(egui::Event::Text("x:4".into()));
    harness.run();
    harness.key_press(egui::Key::Escape);
    harness.run();
    assert_eq!(
        harness.state().editor().region_source(guess_id),
        Some("x := 4")
    );
    let solver_outcome = outcome_for(harness.state(), solver_id).expect("solver outcome");
    assert!(!solver_outcome.is_error(), "{solver_outcome:?}");

    // Delete a constraint and undo/redo through app history.
    let y_constraint = {
        let RegionKind::SolveBlock(block) = &harness
            .state()
            .document()
            .worksheet
            .region(block_id)
            .unwrap()
            .kind
        else {
            panic!("solve block expected");
        };
        block.children[2].region.id
    };
    assert!(harness.state_mut().select_region(y_constraint));
    assert!(harness.state_mut().delete_selected_region());
    harness.run();
    let count_after_delete = {
        let RegionKind::SolveBlock(block) = &harness
            .state()
            .document()
            .worksheet
            .region(block_id)
            .unwrap()
            .kind
        else {
            panic!("solve block expected");
        };
        block.children.len()
    };
    assert_eq!(count_after_delete, 6);
    assert!(harness.state_mut().undo());
    harness.run();
    let RegionKind::SolveBlock(block) = &harness
        .state()
        .document()
        .worksheet
        .region(block_id)
        .unwrap()
        .kind
    else {
        panic!("solve block expected");
    };
    assert_eq!(block.children.len(), 7);
    let solver_outcome = outcome_for(harness.state(), solver_id).expect("solver outcome");
    assert!(!solver_outcome.is_error(), "{solver_outcome:?}");

    // Save and reopen all children, roles and the live solver result.
    let path = dir.join("solve-constraints.mcrab");
    assert!(harness.state_mut().save_to_path(&path));
    let reopened = app_with_path(&path);
    let RegionKind::SolveBlock(saved) =
        &reopened.document().worksheet.region(block_id).unwrap().kind
    else {
        panic!("saved solve block expected");
    };
    assert_eq!(saved.children.len(), 7);
    assert_eq!(
        saved
            .children
            .iter()
            .filter(|child| child.role == SolveBlockRole::Guess)
            .count(),
        2
    );
    assert_eq!(
        saved
            .children
            .iter()
            .filter(|child| child.role == SolveBlockRole::Constraint)
            .count(),
        4
    );
    assert_eq!(
        saved
            .children
            .iter()
            .filter(|child| child.role == SolveBlockRole::Solver)
            .count(),
        1
    );
    let display = reopened
        .sheet()
        .document_region(block_id)
        .expect("reopened solve block display");
    assert!(matches!(
        display.kind,
        DocumentRegionKind::SolveBlock {
            result: Some(Ok(_)),
            ..
        }
    ));
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn solve_block_odesolve_accepts_guess_function_and_solver_call() {
    let dir = temp_dir("solve-block-odesolve");
    let mut app = app_with_paths(&dir);
    let block_id = app.insert_solve_block().expect("solve block inserted");
    let mut harness = build_harness(app);
    harness.run();

    type_in_solve_band(&mut harness, block_id, SolveBlockRole::Guess, "D(x,y):=-y");
    type_in_solve_band(
        &mut harness,
        block_id,
        SolveBlockRole::Solver,
        "Odesolve(1,0,1,10,D)=",
    );
    let solver_id = {
        let RegionKind::SolveBlock(block) = &harness
            .state()
            .document()
            .worksheet
            .region(block_id)
            .unwrap()
            .kind
        else {
            panic!("solve block expected");
        };
        block.children.last().unwrap().region.id
    };
    let solver_outcome = outcome_for(harness.state(), solver_id).expect("odesolve outcome");
    assert!(!solver_outcome.is_error(), "{solver_outcome:?}");
    assert!(
        solver_outcome.text().contains("solution(t)"),
        "{}",
        solver_outcome.text()
    );
    let display = harness
        .state()
        .sheet()
        .document_region(block_id)
        .expect("solve block display");
    assert!(matches!(
        display.kind,
        DocumentRegionKind::SolveBlock {
            result: Some(Ok(_)),
            ..
        }
    ));

    let path = dir.join("odesolve.mcrab");
    assert!(harness.state_mut().save_to_path(&path));
    let reopened = app_with_path(&path);
    let display = reopened
        .sheet()
        .document_region(block_id)
        .expect("reopened solve block display");
    assert!(matches!(
        display.kind,
        DocumentRegionKind::SolveBlock {
            result: Some(Ok(_)),
            ..
        }
    ));
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn collapsed_area_persists_and_children_still_evaluate_after_reopen() {
    let dir = temp_dir("area-persist-collapsed");
    let mut ws = Worksheet::new("collapsed area persistence");
    let area_id =
        document_regions::insert_collapsible_area(&mut ws, 0, Position { x: 72.0, y: 72.0 })
            .unwrap();
    let child_id = document_regions::append_area_child(
        &mut ws,
        area_id,
        Position { x: 24.0, y: 26.0 },
        RegionKind::Math(Statement::Define {
            name: "a".into(),
            expr: Expr::Number(5.0),
        }),
    )
    .unwrap();
    let consumer_id = ws.add(
        Position { x: 72.0, y: 360.0 },
        RegionKind::Math(Statement::Evaluate(Expr::Binary {
            op: mathcrab_core::BinOp::Mul,
            lhs: Box::new(Expr::Ident("a".into())),
            rhs: Box::new(Expr::Number(2.0)),
        })),
    );
    let path = write_worksheet(&dir, "collapsed-area.mcrab", &ws);
    let mut app = app_with_path(&path);
    assert_eq!(app.toggle_area_collapsed(area_id), Some(true));
    let expanded_y = app
        .sheet()
        .regions
        .iter()
        .find(|region| region.id == consumer_id)
        .unwrap()
        .pos
        .y;
    assert!(
        !app.sheet()
            .regions
            .iter()
            .any(|region| region.id == child_id)
    );
    assert_eq!(
        outcome_for(&app, consumer_id),
        Some(EvalOutcome::Value("10".into()))
    );
    let saved = dir.join("collapsed-area-saved.mcrab");
    assert!(app.save_to_path(&saved));

    let reopened = app_with_path(&saved);
    assert!(reopened.status_error().is_none());
    let RegionKind::Area(saved_area) = &reopened.document().worksheet.region(area_id).unwrap().kind
    else {
        panic!("saved area expected");
    };
    assert!(saved_area.collapsed, "collapsed flag must round-trip");
    assert!(
        !reopened
            .sheet()
            .regions
            .iter()
            .any(|region| region.id == child_id),
        "collapsed area children stay hidden on reopen"
    );
    let reopened_y = reopened
        .sheet()
        .regions
        .iter()
        .find(|region| region.id == consumer_id)
        .unwrap()
        .pos
        .y;
    assert!(
        (reopened_y - expanded_y).abs() < 1e-3,
        "downstream position should match collapsed layout: {reopened_y} vs {expanded_y}"
    );
    let mut reopened = reopened;
    assert_eq!(reopened.toggle_area_collapsed(area_id), Some(false));
    assert!(
        reopened
            .sheet()
            .regions
            .iter()
            .any(|region| region.id == child_id),
        "expanding after reopen restores children"
    );
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn empty_solve_block_band_placeholders_do_not_error_or_persist_as_demo_math() {
    let dir = temp_dir("solve-empty-placeholder");
    let mut app = app_with_paths(&dir);
    let block_id = app.insert_solve_block().expect("solve block inserted");
    let mut harness = build_harness(app);
    harness.run();

    let point = solve_band_blank_point(&harness, block_id, SolveBlockRole::Guess);
    click_canvas_at(&mut harness, point);
    assert!(harness.state().editing_region().is_some());
    {
        let RegionKind::SolveBlock(block) = &harness
            .state()
            .document()
            .worksheet
            .region(block_id)
            .unwrap()
            .kind
        else {
            panic!("solve block expected");
        };
        assert_eq!(block.children.len(), 1);
    }
    harness.key_press(egui::Key::Escape);
    harness.run();
    assert_eq!(harness.state().editing_region(), None);
    {
        let RegionKind::SolveBlock(block) = &harness
            .state()
            .document()
            .worksheet
            .region(block_id)
            .unwrap()
            .kind
        else {
            panic!("solve block expected");
        };
        assert_eq!(
            block.children.len(),
            0,
            "Esc prunes the empty newly created placeholder child"
        );
    }
    assert!(matches!(
        &harness
            .state()
            .sheet()
            .document_region(block_id)
            .unwrap()
            .kind,
        DocumentRegionKind::SolveBlock { result: None, .. }
    ));

    let snapshot = harness.state_mut().autosave_now();
    assert!(snapshot.is_some(), "{:?}", harness.state().status_error());
    let path = dir.join("empty-placeholder.mcrab");
    assert!(harness.state_mut().save_to_path(&path));
    assert!(harness.state().status_error().is_none());
    let reopened = app_with_path(&path);
    assert!(reopened.status_error().is_none());
    let RegionKind::SolveBlock(block) =
        &reopened.document().worksheet.region(block_id).unwrap().kind
    else {
        panic!("saved solve block expected");
    };
    assert!(
        block.children.is_empty(),
        "empty placeholder child must not persist as demo math"
    );
    let _ = fs::remove_dir_all(dir);
}
