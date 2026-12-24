//! P1/P2 Mathcad Prime 12 UX acceptance tests: blank-canvas shortcuts,
//! plain-drag marquee, pan gestures, region clipboard, selection sync,
//! compact failing-region display, symbolic seeds/keyword arguments, unit
//! system `None`, error-navigation notice clearing and the fixed-height
//! grouped Ribbon across all nine tabs.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use mathcrab_app::app::MathcrabApp;
use mathcrab_app::calculation::UnitSystemSetting;
use mathcrab_app::document_regions::DocumentRegionKind;
use mathcrab_app::domain::{EvalOutcome, RegionDisplayKind};
use mathcrab_app::error_tracing::ErrorNavigation;
use mathcrab_app::ribbon_model::RibbonTab;
use mathcrab_app::startup::StartupOptions;
use mathcrab_app::struct_editor::{MathEditNode, MathEditStmt};
use mathcrab_app::worksheet_authoring::RegionTool;
use mathcrab_core::Statement;
use mathcrab_document::{Position, RegionKind, Worksheet, to_mcrab_string};
use mathcrab_parser::parse_statement;

static NEXT_DIR: AtomicUsize = AtomicUsize::new(0);

fn temp_dir(label: &str) -> PathBuf {
    let id = NEXT_DIR.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "mathcrab-p1-ux-{}-{label}-{id}",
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

fn app_with_worksheet(dir: &Path, name: &str, worksheet: &Worksheet) -> MathcrabApp {
    let path = dir.join(name);
    fs::write(&path, to_mcrab_string(worksheet).unwrap()).unwrap();
    MathcrabApp::with_paths(
        StartupOptions { open: Some(path) },
        Some(dir.join("preferences.conf")),
        Some(dir.join("recovery")),
    )
}

fn build_harness_sized(app: MathcrabApp, width: f32, height: f32) -> Harness<'static, MathcrabApp> {
    let mut harness = Harness::builder()
        .with_size(egui::vec2(width, height))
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

fn build_harness(app: MathcrabApp) -> Harness<'static, MathcrabApp> {
    build_harness_sized(app, 1280.0, 950.0)
}

fn parse(source: &str) -> Statement {
    parse_statement(source).unwrap_or_else(|error| panic!("parse {source:?}: {error}"))
}

fn math_outcome(harness: &Harness<'static, MathcrabApp>, id: u64) -> Option<EvalOutcome> {
    let region = harness
        .state()
        .sheet()
        .regions
        .iter()
        .find(|region| region.id == id)?;
    match &region.kind {
        RegionDisplayKind::Math { outcome, .. } => outcome.clone(),
        RegionDisplayKind::Text { .. }
        | RegionDisplayKind::RichText { .. }
        | RegionDisplayKind::Plot { .. } => None,
    }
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

fn set_ctrl(harness: &Harness<'static, MathcrabApp>) -> egui::Modifiers {
    let _ = harness;
    egui::Modifiers {
        ctrl: true,
        ..egui::Modifiers::NONE
    }
}

fn ctrl_shift() -> egui::Modifiers {
    egui::Modifiers {
        ctrl: true,
        shift: true,
        ..egui::Modifiers::NONE
    }
}

#[test]
fn same_frame_click_and_typing_creates_one_region_at_the_click() {
    let dir = temp_dir("same-frame");
    let mut harness = build_harness(app_with_paths(&dir));
    let pos = egui::pos2(420.0, 460.0);

    harness.hover_at(pos);
    harness.event(egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed: true,
        modifiers: egui::Modifiers::NONE,
    });
    harness.event(egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed: false,
        modifiers: egui::Modifiers::NONE,
    });
    harness.event(egui::Event::Text("2+3=".into()));
    harness.step();
    harness.run();

    assert_eq!(harness.state().sheet().regions.len(), 1);
    assert_eq!(harness.state().editing_region(), Some(0));
    assert_eq!(harness.state().view_model().selection_ids(), vec![0]);
    assert_eq!(harness.state().editor().active_source(), Some("2 + 3 ="));
    assert_eq!(
        math_outcome(&harness, 0),
        Some(EvalOutcome::Value("5".into()))
    );
    // One click must not leave a duplicate region behind on subsequent frames.
    harness.run();
    assert_eq!(harness.state().sheet().regions.len(), 1);
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn blank_canvas_math_shortcuts_create_and_focus_regions() {
    let dir = temp_dir("blank-shortcuts");

    // Ctrl+M inserts a 1×1 matrix into a fresh math region.
    {
        let mut harness = build_harness(app_with_paths(&dir));
        harness.key_press_modifiers(set_ctrl(&harness), egui::Key::M);
        harness.run();
        assert_eq!(harness.state().sheet().regions.len(), 1);
        assert_eq!(harness.state().editing_region(), Some(0));
        assert!(matches!(
            harness
                .state()
                .struct_editor()
                .expect("struct editor")
                .stmt(),
            MathEditStmt::Bare(MathEditNode::Matrix {
                rows: 1,
                cols: 1,
                ..
            })
        ));
    }

    // Ctrl+\ inserts an nth-root template.
    {
        let mut harness = build_harness(app_with_paths(&dir));
        harness.key_press_modifiers(set_ctrl(&harness), egui::Key::Backslash);
        harness.run();
        assert_eq!(harness.state().sheet().regions.len(), 1);
        assert!(matches!(
            harness
                .state()
                .struct_editor()
                .expect("struct editor")
                .stmt(),
            MathEditStmt::Bare(MathEditNode::NthRoot { .. })
        ));
    }

    // Ctrl+Shift+I inserts an integral template.
    {
        let mut harness = build_harness(app_with_paths(&dir));
        harness.key_press_modifiers(ctrl_shift(), egui::Key::I);
        harness.run();
        assert_eq!(harness.state().sheet().regions.len(), 1);
        assert!(matches!(
            harness
                .state()
                .struct_editor()
                .expect("struct editor")
                .stmt(),
            MathEditStmt::Bare(MathEditNode::Integral { .. })
        ));
    }

    // Ctrl+Shift+4 inserts a summation template.
    {
        let mut harness = build_harness(app_with_paths(&dir));
        harness.key_press_modifiers(ctrl_shift(), egui::Key::Num4);
        harness.run();
        assert_eq!(harness.state().sheet().regions.len(), 1);
        assert!(matches!(
            harness
                .state()
                .struct_editor()
                .expect("struct editor")
                .stmt(),
            MathEditStmt::Bare(MathEditNode::BigOperator { .. })
        ));
    }

    // Ctrl+. inserts a symbolic-evaluation arrow on a fresh math region.
    {
        let mut harness = build_harness(app_with_paths(&dir));
        harness.key_press_modifiers(set_ctrl(&harness), egui::Key::Period);
        harness.run();
        assert_eq!(harness.state().sheet().regions.len(), 1);
        assert!(matches!(
            harness
                .state()
                .struct_editor()
                .expect("struct editor")
                .stmt(),
            MathEditStmt::SymbolicEval { .. }
        ));
    }

    // Ctrl+Shift+P behaves as π when an insertion point exists, otherwise as
    // Page Setup on the empty canvas.
    {
        let mut harness = build_harness(app_with_paths(&dir));
        harness.key_press_modifiers(ctrl_shift(), egui::Key::P);
        harness.run();
        assert!(harness.state().page_setup_dialog_open());
        assert!(harness.state().sheet().regions.is_empty());
        harness.key_press(egui::Key::Escape);
        harness.run();
        assert!(!harness.state().page_setup_dialog_open());

        click_canvas_at(&mut harness, egui::pos2(420.0, 460.0));
        harness.key_press_modifiers(ctrl_shift(), egui::Key::P);
        harness.run();
        assert!(!harness.state().page_setup_dialog_open());
        assert_eq!(harness.state().sheet().regions.len(), 1);
        assert_eq!(harness.state().editor().active_source(), Some("π"));
    }

    let _ = fs::remove_dir_all(dir);
}

#[test]
fn text_table_area_plot_shortcuts_follow_mathcad_prime_12_mapping() {
    let dir = temp_dir("remapped-shortcuts");

    // Ctrl+T creates a rich-text box and Enter/F2 no longer starts editing.
    {
        let mut harness = build_harness(app_with_paths(&dir));
        harness.key_press_modifiers(set_ctrl(&harness), egui::Key::T);
        harness.run();
        assert_eq!(harness.state().sheet().regions.len(), 1);
        assert!(matches!(
            harness.state().sheet().regions[0].kind,
            RegionDisplayKind::RichText { .. }
        ));

        // F2 opens the All Functions side panel rather than editing a region.
        harness.key_press(egui::Key::Escape);
        harness.run();
        harness.key_press(egui::Key::F2);
        harness.run();
        assert!(harness.state().functions_browser_open());
        assert_eq!(harness.state().editing_region(), None);
    }

    // Ctrl+Shift+T creates a wide text block.
    {
        let mut harness = build_harness(app_with_paths(&dir));
        harness.key_press_modifiers(ctrl_shift(), egui::Key::T);
        harness.run();
        assert_eq!(harness.state().sheet().regions.len(), 1);
        let region = &harness.state().sheet().regions[0];
        assert!(matches!(region.kind, RegionDisplayKind::RichText { .. }));
        assert!(
            region.bounds.width > 400.0,
            "text block spans content width: {:?}",
            region.bounds
        );
    }

    // Ctrl+6 inserts an input table, Ctrl+7 a solve block, Ctrl+Shift+A an area.
    {
        let mut harness = build_harness(app_with_paths(&dir));
        harness.key_press_modifiers(set_ctrl(&harness), egui::Key::Num6);
        harness.run();
        assert_eq!(harness.state().sheet().document_regions.len(), 1);
        assert!(matches!(
            harness.state().sheet().document_regions[0].kind,
            DocumentRegionKind::Table { .. }
        ));
        harness.key_press_modifiers(set_ctrl(&harness), egui::Key::Num7);
        harness.run();
        assert!(
            harness
                .state()
                .sheet()
                .document_regions
                .iter()
                .any(|region| matches!(region.kind, DocumentRegionKind::SolveBlock { .. }))
        );
        harness.key_press_modifiers(ctrl_shift(), egui::Key::A);
        harness.run();
        assert!(
            harness
                .state()
                .sheet()
                .document_regions
                .iter()
                .any(|region| matches!(region.kind, DocumentRegionKind::Area { .. }))
        );
    }

    // Ctrl+4 creates a polar plot, Ctrl+Shift+N a new tab, F9 recalculates.
    {
        let mut harness = build_harness(app_with_paths(&dir));
        harness.key_press_modifiers(set_ctrl(&harness), egui::Key::Num4);
        harness.run();
        assert_eq!(harness.state().sheet().regions.len(), 1);
        assert!(matches!(
            harness.state().sheet().regions[0].kind,
            RegionDisplayKind::Plot {
                plot: ref region,
                ..
            } if region.plot.kind == mathcrab_plot::PlotKind::Polar
        ));
        harness.key_press(egui::Key::Escape);
        harness.run();
        harness.key_press_modifiers(ctrl_shift(), egui::Key::N);
        harness.run();
        assert_eq!(harness.state().tab_count(), 2);
        assert_eq!(harness.state().active_tab_index(), 1);
    }

    let _ = fs::remove_dir_all(dir);
}

#[test]
fn region_clipboard_select_all_copy_cut_paste_and_undo() {
    let dir = temp_dir("region-clipboard");
    let mut ws = Worksheet::new("Clipboard");
    let first = ws.add(
        Position { x: 72.0, y: 72.0 },
        RegionKind::Math(parse("2 + 3 =")),
    );
    let second = ws.add(
        Position { x: 72.0, y: 140.0 },
        RegionKind::Math(parse("10 / 2 =")),
    );
    let mut harness = build_harness(app_with_worksheet(&dir, "clip.mcrab", &ws));

    harness.key_press_modifiers(set_ctrl(&harness), egui::Key::A);
    harness.run();
    assert_eq!(
        harness.state().view_model().selection_ids(),
        vec![first, second]
    );
    assert_eq!(harness.state().view_model().selected_region, Some(second));

    harness.key_press_modifiers(set_ctrl(&harness), egui::Key::C);
    harness.run();

    // Click empty page space below the regions and paste with Ctrl+V.
    click_canvas_at(&mut harness, egui::pos2(420.0, 600.0));
    assert!(harness.state().view_model().selection_ids().is_empty());
    harness.key_press_modifiers(set_ctrl(&harness), egui::Key::V);
    harness.run();
    let pasted_ids = harness.state().view_model().selection_ids();
    assert_eq!(pasted_ids.len(), 2);
    assert!(pasted_ids.iter().all(|id| *id != first && *id != second));
    assert_eq!(harness.state().document().worksheet.regions().len(), 4);
    for id in &pasted_ids {
        assert_eq!(
            math_outcome(&harness, *id),
            Some(EvalOutcome::Value("5".into()))
        );
    }

    // Paste is one undoable structural transaction.
    harness.key_press_modifiers(set_ctrl(&harness), egui::Key::Z);
    harness.run();
    assert_eq!(harness.state().document().worksheet.regions().len(), 2);

    // Select one region, cut it with Ctrl+X, then paste it back with Ctrl+V.
    harness.get_by_label_contains("Math region 0:").click();
    harness.run();
    harness.key_press(egui::Key::Escape);
    harness.run();
    assert_eq!(harness.state().view_model().selection_ids(), vec![first]);
    harness.key_press_modifiers(set_ctrl(&harness), egui::Key::X);
    harness.run();
    assert_eq!(harness.state().document().worksheet.regions().len(), 1);
    assert!(harness.state().view_model().selection_ids().is_empty());
    harness.key_press_modifiers(set_ctrl(&harness), egui::Key::V);
    harness.run();
    assert_eq!(harness.state().document().worksheet.regions().len(), 2);
    let pasted = harness.state().view_model().selection_ids();
    assert_eq!(pasted.len(), 1);
    assert_ne!(pasted[0], first);
    assert_eq!(
        math_outcome(&harness, pasted[0]),
        Some(EvalOutcome::Value("5".into()))
    );
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn plain_drag_marquee_selects_regions_and_space_or_middle_drag_pans() {
    let dir = temp_dir("marquee-pan");
    let mut ws = Worksheet::new("Marquee");
    let first = ws.add(
        Position { x: 72.0, y: 96.0 },
        RegionKind::Math(parse("1 + 1 =")),
    );
    let second = ws.add(
        Position { x: 72.0, y: 150.0 },
        RegionKind::Math(parse("2 + 2 =")),
    );
    let mut harness = build_harness(app_with_worksheet(&dir, "marquee.mcrab", &ws));

    let first_rect = harness.get_by_label_contains("Math region 0:").rect();
    let second_rect = harness.get_by_label_contains("Math region 1:").rect();
    let start = egui::pos2(
        first_rect.min.x.min(second_rect.min.x) - 10.0,
        first_rect.min.y - 10.0,
    );
    let end = egui::pos2(
        first_rect.max.x.max(second_rect.max.x) + 10.0,
        second_rect.max.y + 10.0,
    );

    let pan_before = harness.state().view_model().view.pan();
    harness.hover_at(start);
    harness.step();
    harness.event(egui::Event::PointerButton {
        pos: start,
        button: egui::PointerButton::Primary,
        pressed: true,
        modifiers: egui::Modifiers::NONE,
    });
    harness.step();
    let selection =
        |harness: &Harness<'_, MathcrabApp>| harness.state().view_model().selection_ids();
    // The selection follows the rubber band both ways while it is dragged.
    harness.hover_at(first_rect.max);
    harness.step();
    assert_eq!(selection(&harness), vec![first]);
    harness.hover_at(end);
    harness.step();
    assert_eq!(selection(&harness), vec![first, second]);
    harness.hover_at(start);
    harness.step();
    assert!(selection(&harness).is_empty());
    harness.hover_at(end);
    harness.step();
    // Esc gives the selection up, and letting go afterwards changes nothing.
    harness.key_press(egui::Key::Escape);
    harness.step();
    assert!(selection(&harness).is_empty());
    let button = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    harness.event(button(end, false));
    harness.step();
    assert!(selection(&harness).is_empty());
    harness.hover_at(start);
    harness.step();
    harness.event(button(start, true));
    harness.step();
    harness.hover_at(end);
    harness.step();
    harness.event(egui::Event::PointerButton {
        pos: end,
        button: egui::PointerButton::Primary,
        pressed: false,
        modifiers: egui::Modifiers::NONE,
    });
    harness.step();
    harness.run();
    assert_eq!(
        harness.state().view_model().selection_ids(),
        vec![first, second],
        "plain primary drag on page space should marquee-select enclosed regions"
    );
    let pan_after_marquee = harness.state().view_model().view.pan();
    assert_eq!(
        pan_after_marquee, pan_before,
        "plain drag marquee must not pan the canvas"
    );

    // Middle-button drag pans the canvas.
    let middle_start = egui::pos2(980.0, 620.0);
    let middle_end = egui::pos2(1040.0, 670.0);
    harness.hover_at(middle_start);
    harness.step();
    harness.event(egui::Event::PointerButton {
        pos: middle_start,
        button: egui::PointerButton::Middle,
        pressed: true,
        modifiers: egui::Modifiers::NONE,
    });
    harness.step();
    harness.hover_at(middle_end);
    harness.step();
    harness.event(egui::Event::PointerButton {
        pos: middle_end,
        button: egui::PointerButton::Middle,
        pressed: false,
        modifiers: egui::Modifiers::NONE,
    });
    harness.step();
    harness.run();
    let pan_after_middle = harness.state().view_model().view.pan();
    assert!(
        (pan_after_middle.x - pan_after_marquee.x).abs() > 1.0
            || (pan_after_middle.y - pan_after_marquee.y).abs() > 1.0,
        "middle-button drag should pan: before={pan_after_marquee:?} after={pan_after_middle:?}"
    );

    // Space + primary drag also pans.
    let space_start = egui::pos2(900.0, 560.0);
    let space_end = egui::pos2(840.0, 520.0);
    harness.key_down(egui::Key::Space);
    harness.step();
    harness.hover_at(space_start);
    harness.step();
    harness.event(egui::Event::PointerButton {
        pos: space_start,
        button: egui::PointerButton::Primary,
        pressed: true,
        modifiers: egui::Modifiers::NONE,
    });
    harness.step();
    harness.hover_at(space_end);
    harness.step();
    harness.event(egui::Event::PointerButton {
        pos: space_end,
        button: egui::PointerButton::Primary,
        pressed: false,
        modifiers: egui::Modifiers::NONE,
    });
    harness.step();
    harness.key_up(egui::Key::Space);
    harness.run();
    let pan_after_space = harness.state().view_model().view.pan();
    assert!(
        (pan_after_space.x - pan_after_middle.x).abs() > 1.0
            || (pan_after_space.y - pan_after_middle.y).abs() > 1.0,
        "Space + primary drag should pan: before={pan_after_middle:?} after={pan_after_space:?}"
    );
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn enter_clears_selection_and_sets_insertion_while_esc_prunes_empty_regions() {
    let dir = temp_dir("selection-prune");
    let mut ws = Worksheet::new("Selection");
    let id = ws.add(
        Position { x: 72.0, y: 72.0 },
        RegionKind::Math(parse("1 + 1 =")),
    );
    let mut harness = build_harness(app_with_worksheet(&dir, "sel.mcrab", &ws));
    harness.get_by_label_contains("Math region 0:").click();
    harness.run();
    assert_eq!(harness.state().view_model().selection_ids(), vec![id]);
    // Clicking math edits it; Escape keeps it selected for keyboard entry.
    harness.key_press(egui::Key::Escape);
    harness.run();
    harness.key_press(egui::Key::Enter);
    harness.run();
    assert_eq!(harness.state().editing_region(), Some(id));
    assert_eq!(harness.state().view_model().selection_ids(), vec![id]);

    harness.key_press(egui::Key::Enter);
    harness.run();
    assert_eq!(harness.state().editing_region(), None);
    assert!(
        harness.state().view_model().selection_ids().is_empty(),
        "committing with Enter clears the entire selection"
    );
    assert_eq!(harness.state().view_model().selected_region, None);
    assert!(
        harness.state().insertion_point().is_some(),
        "committing advances to an insertion point below the region"
    );
    let old_y = harness.state().sheet().regions[0].pos.y;

    // Surrender of region focus lets typing immediately start the next math
    // region at the advanced insertion point.
    harness.event(egui::Event::Text("2+2=".into()));
    harness.run();
    assert_eq!(harness.state().sheet().regions.len(), 2);
    let new_region = harness
        .state()
        .sheet()
        .regions
        .iter()
        .find(|region| region.id != id)
        .expect("new region below");
    assert!(
        new_region.pos.y > old_y,
        "new region should appear below: old_y={old_y} new={:?}",
        new_region.pos
    );

    // An empty math region created through placement is pruned on Esc.
    let empty_dir = temp_dir("empty-esc");
    let mut blank = build_harness(app_with_paths(&empty_dir));
    blank.get_by_label("Math region").click();
    blank.run();
    assert_eq!(blank.state().placement_tool(), Some(RegionTool::Math));
    click_canvas_at(&mut blank, egui::pos2(420.0, 460.0));
    assert_eq!(blank.state().sheet().regions.len(), 1);
    let first_empty = blank.state().editing_region().expect("editing first empty");
    assert_eq!(
        blank.state().view_model().selected_region,
        Some(first_empty)
    );
    blank.key_press(egui::Key::Escape);
    blank.run();
    assert!(
        blank.state().sheet().regions.is_empty(),
        "Esc on an empty new math region should remove it"
    );
    assert_eq!(blank.state().editing_region(), None);
    assert!(blank.state().view_model().selection_ids().is_empty());

    // Clicking away from an empty math region also prunes it.
    blank.get_by_label("Math region").click();
    blank.run();
    click_canvas_at(&mut blank, egui::pos2(420.0, 500.0));
    assert_eq!(blank.state().sheet().regions.len(), 1);
    let second_empty = blank
        .state()
        .editing_region()
        .expect("editing second empty");
    assert!(second_empty > first_empty);
    let away = egui::pos2(760.0, 700.0);
    blank.hover_at(away);
    blank.step();
    for pressed in [true, false] {
        blank.event(egui::Event::PointerButton {
            pos: away,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        });
        blank.step();
    }
    blank.run();
    assert!(
        blank.state().sheet().regions.is_empty(),
        "clicking away from an empty new math region should remove it"
    );
    let _ = fs::remove_dir_all(empty_dir);
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn committed_failing_evaluation_keeps_trailing_equals_compact_error_and_full_tooltip() {
    let dir = temp_dir("failing-eval");
    let mut ws = Worksheet::new("Failing");
    let id = ws.add(
        Position { x: 72.0, y: 72.0 },
        RegionKind::Math(parse("q * 2")),
    );
    let mut harness = build_harness(app_with_worksheet(&dir, "fail.mcrab", &ws));

    harness.get_by_label_contains("Math region 0:").click();
    harness.run();
    // Clicking math edits it; Escape keeps it selected for keyboard entry.
    harness.key_press(egui::Key::Escape);
    harness.run();
    harness.key_press(egui::Key::Enter);
    harness.run();
    assert_eq!(harness.state().editing_region(), Some(id));
    // Append `=` to turn the bare expression into an explicit evaluation.
    harness.event(egui::Event::Text("=".into()));
    harness.run();
    harness.key_press(egui::Key::Enter);
    harness.run();
    assert_eq!(harness.state().editing_region(), None);
    assert!(harness.state().view_model().selection_ids().is_empty());

    let display = harness
        .state()
        .sheet()
        .regions
        .iter()
        .find(|region| region.id == id)
        .expect("math region display")
        .clone();
    let RegionDisplayKind::Math {
        evaluating,
        outcome,
        editing,
        ..
    } = &display.kind
    else {
        panic!("expected math region");
    };
    assert!(
        *evaluating,
        "the committed region is an explicit evaluation"
    );
    assert!(!*editing);
    assert!(
        outcome.as_ref().is_some_and(EvalOutcome::is_error),
        "undefined q should be an error: {outcome:?}"
    );
    assert!(
        display.bounds.width < 240.0,
        "failing region stays compact instead of stretching across the page: {:?}",
        display.bounds
    );
    let node = harness.get_by_label_contains("Math region 0:");
    let description = node.accesskit_node().description().unwrap_or_default();
    assert!(
        description.contains("Error:"),
        "failing region description should carry the full error: {description:?}"
    );
    let value = node.accesskit_node().value().unwrap_or_default();
    assert!(
        value.to_ascii_lowercase().contains("error"),
        "failing region value should expose the error: {value:?}"
    );
    assert!(harness.state().error_region_ids().contains(&id));

    // Fixing the expression recovers on Enter.
    harness.get_by_label_contains("Math region 0:").click();
    harness.run();
    // Clicking math edits it; Escape keeps it selected for keyboard entry.
    harness.key_press(egui::Key::Escape);
    harness.run();
    harness.key_press(egui::Key::Enter);
    harness.run();
    harness.key_press_modifiers(set_ctrl(&harness), egui::Key::A);
    harness.run();
    harness.event(egui::Event::Text("2*3=".into()));
    harness.run();
    harness.key_press(egui::Key::Enter);
    harness.run();
    assert_eq!(
        math_outcome(&harness, id),
        Some(EvalOutcome::Value("6".into()))
    );
    assert!(harness.state().error_region_ids().is_empty());
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn symbolic_menu_keyword_takes_typed_argument_and_math_shortcuts_remap() {
    let dir = temp_dir("symbolic-arg");
    let mut ws = Worksheet::new("Symbolic typing");
    let id = ws.add(
        Position { x: 72.0, y: 72.0 },
        RegionKind::Math(parse("1 / (x^2 - 1)")),
    );
    let mut harness = build_harness(app_with_worksheet(&dir, "sym.mcrab", &ws));
    harness.get_by_label_contains("Math region 0:").click();
    harness.run();
    // Clicking math edits it; Escape keeps it selected for keyboard entry.
    harness.key_press(egui::Key::Escape);
    harness.run();
    harness.key_press(egui::Key::Enter);
    harness.run();
    assert_eq!(harness.state().editing_region(), Some(id));

    // Ctrl+. opens the keyword list; choosing `parfrac` from it must
    // let the next token typed become its argument (`parfrac(x)`), not
    // `parfracx`.
    harness.key_press_modifiers(set_ctrl(&harness), egui::Key::Period);
    harness.run();
    harness.event(egui::Event::Text("p".into()));
    harness.run();
    harness.get_by_label("parfrac").click();
    harness.run();
    harness.event(egui::Event::Text("x".into()));
    harness.run();
    let source = harness
        .state()
        .editor()
        .active_source()
        .unwrap_or_default()
        .to_string();
    assert!(
        source.contains("parfrac(x)"),
        "typed variable should become the keyword argument: {source:?}"
    );
    assert!(
        !source.contains("parfracx"),
        "keyword and variable must not glue together: {source:?}"
    );

    // Ctrl+Minus toggles a literal subscript on the active token.
    harness.key_press_modifiers(set_ctrl(&harness), egui::Key::A);
    harness.run();
    harness.key_press(egui::Key::Backspace);
    harness.run();
    harness.event(egui::Event::Text("a".into()));
    harness.run();
    harness.key_press_modifiers(set_ctrl(&harness), egui::Key::Minus);
    harness.run();
    harness.event(egui::Event::Text("b".into()));
    harness.run();
    assert_eq!(harness.state().editor().active_source(), Some("a_b"));

    // Ctrl+Shift+Z inserts ∞ in math edit instead of redoing.
    harness.key_press_modifiers(set_ctrl(&harness), egui::Key::A);
    harness.run();
    harness.key_press(egui::Key::Backspace);
    harness.run();
    harness.event(egui::Event::Text("2".into()));
    harness.run();
    harness.key_press_modifiers(ctrl_shift(), egui::Key::Z);
    harness.run();
    let source = harness
        .state()
        .editor()
        .active_source()
        .unwrap_or_default()
        .to_string();
    assert!(
        source.contains('∞'),
        "Ctrl+Shift+Z must insert ∞ in math edit: {source:?}"
    );

    // Ctrl+Shift+P inserts π in math edit (not Page Setup).
    harness.key_press_modifiers(set_ctrl(&harness), egui::Key::A);
    harness.run();
    harness.key_press(egui::Key::Backspace);
    harness.run();
    harness.key_press_modifiers(ctrl_shift(), egui::Key::P);
    harness.run();
    assert!(!harness.state().page_setup_dialog_open());
    assert_eq!(harness.state().editor().active_source(), Some("π"));
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn symbolic_evaluation_seeds_upstream_scalars_and_user_functions() {
    let dir = temp_dir("symbolic-seeds");
    let mut ws = Worksheet::new("Symbolic seeds");
    let scalar = ws.add(
        Position { x: 72.0, y: 60.0 },
        RegionKind::Math(parse("a := 2")),
    );
    let function = ws.add(
        Position { x: 72.0, y: 100.0 },
        RegionKind::Math(parse("f(t) := t^2 + 1")),
    );
    let explicit_scalar = ws.add(
        Position { x: 72.0, y: 150.0 },
        RegionKind::Math(parse("a^2 + 3 -> explicit, a")),
    );
    let call = ws.add(
        Position { x: 72.0, y: 200.0 },
        RegionKind::Math(parse("f(r) + 3 -> explicit, f")),
    );
    let harness = build_harness(app_with_worksheet(&dir, "seeds.mcrab", &ws));
    assert_eq!(
        math_outcome(&harness, scalar),
        None,
        "definitions have no inline outcome"
    );
    assert_eq!(math_outcome(&harness, function), None);
    assert_eq!(
        math_outcome(&harness, explicit_scalar),
        Some(EvalOutcome::Value("2^2 + 3".into())),
        "upstream a := 2 should feed explicit, a"
    );
    assert_eq!(
        math_outcome(&harness, call),
        Some(EvalOutcome::Value("r^2 + 1 + 3".into())),
        "upstream f(t) := t^2 + 1 should put its body in place of f(r)"
    );
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn error_navigation_selects_failing_region() {
    let dir = temp_dir("error-nav");
    let mut ws = Worksheet::new("Error nav");
    let failing = ws.add(
        Position { x: 72.0, y: 72.0 },
        RegionKind::Math(parse("undefined_name + 1")),
    );
    let mut harness = build_harness(app_with_worksheet(&dir, "errnav.mcrab", &ws));

    harness.get_by_label("Calculate").click();
    harness.run();
    harness.get_by_label("Next Error").click();
    harness.run();
    assert_eq!(harness.state().view_model().selected_region, Some(failing));
    assert!(
        harness.state().status_notice().is_none(),
        "jumping to an error clears stale status notices"
    );
    // The API path also selects and clears any notice.
    assert!(
        harness
            .state_mut()
            .navigate_error(ErrorNavigation::First)
            .is_some()
    );
    assert_eq!(harness.state().view_model().selected_region, Some(failing));
    assert!(harness.state().status_notice().is_none());
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn unit_system_none_can_be_chosen_and_is_saved() {
    let dir = temp_dir("unit-none");
    let mut ws = Worksheet::new("Units none");
    ws.add(
        Position { x: 72.0, y: 72.0 },
        RegionKind::Math(parse("2 m")),
    );
    let path = dir.join("units-none.mcrab");
    fs::write(&path, to_mcrab_string(&ws).unwrap()).unwrap();
    let app = MathcrabApp::with_paths(
        StartupOptions { open: Some(path) },
        Some(dir.join("preferences.conf")),
        Some(dir.join("recovery")),
    );
    let mut harness = build_harness(app);

    harness.get_by_label("Calculate").click();
    harness.run();
    harness.get_by_label("None").click();
    harness.run();
    assert_eq!(harness.state().unit_system(), UnitSystemSetting::None);
    assert_eq!(
        harness
            .state()
            .document()
            .worksheet
            .metadata
            .get("mathcrab.unit_system")
            .and_then(serde_json::Value::as_str),
        Some("none")
    );

    harness.get_by_label("Calculate").click();
    harness.run();
    assert!(harness.query_by_label("Unit system group").is_some());
    for label in ["SI", "USCS", "CGS", "None", "Custom"] {
        assert!(
            harness.query_by_label(label).is_some(),
            "Unit System group is missing {label}"
        );
    }
    harness.get_by_label("SI").click();
    harness.run();
    assert_eq!(harness.state().unit_system(), UnitSystemSetting::Si);
    harness.get_by_label("None").click();
    harness.run();
    assert_eq!(harness.state().unit_system(), UnitSystemSetting::None);

    // Save and reopen keeps the `None` selection.
    let saved = dir.join("saved-none.mcrab");
    assert!(harness.state_mut().save_to_path(&saved));
    let reopened = MathcrabApp::with_paths(
        StartupOptions { open: Some(saved) },
        Some(dir.join("preferences.conf")),
        Some(dir.join("recovery")),
    );
    assert_eq!(reopened.unit_system(), UnitSystemSetting::None);
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn chrome_keeps_primary_actions_reachable_in_narrow_windows() {
    let dir = temp_dir("ribbon-narrow");
    let ws = Worksheet::new("Narrow");
    let mut canvas_tops = Vec::new();
    for width in [720.0_f32, 1000.0, 1280.0] {
        let mut harness = build_harness_sized(
            app_with_worksheet(&dir, &format!("narrow-{width}.mcrab"), &ws),
            width,
            950.0,
        );
        for &tab in RibbonTab::ALL {
            harness.state_mut().set_ribbon_tab(tab);
            harness.run();
            canvas_tops.push(harness.get_by_label("Worksheet canvas").rect().min.y);
        }
        let calculate = harness.get_by_label("F5 Calculate").rect();
        let shortcuts = harness.get_by_label("? Shortcuts (F1)").rect();
        assert!(calculate.max.x <= shortcuts.min.x && shortcuts.max.x <= width);
        // Every tab fits from 1200 px on; narrower windows scroll sideways.
        let last_control = harness.get_by_label("Show border").rect();
        assert!(
            width < 1200.0 || last_control.max.x <= width,
            "Page tab clips at {width}px: {last_control:?}"
        );
    }
    assert!(
        canvas_tops
            .iter()
            .all(|top| (top - canvas_tops[0]).abs() < 0.5),
        "chrome height varies with tab or width: {canvas_tops:?}"
    );
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn ribbon_keeps_fixed_grouped_height_and_fits_all_tabs_at_1280_and_1440() {
    let dir = temp_dir("ribbon-height");
    let mut ws = Worksheet::new("Ribbon");
    ws.add(
        Position { x: 72.0, y: 72.0 },
        RegionKind::Math(parse("1 + 1 =")),
    );

    for width in [1280.0_f32, 1440.0_f32] {
        let mut harness = build_harness_sized(
            app_with_worksheet(&dir, &format!("ribbon-{width}.mcrab"), &ws),
            width,
            950.0,
        );
        let baseline_region_top = harness.get_by_label_contains("Math region 0:").rect().min.y;
        let canvas_top = harness.get_by_label("Worksheet canvas").rect().min.y;
        for &tab in RibbonTab::ALL {
            harness.get_by_label(tab.label()).click();
            harness.run();
            assert_eq!(harness.state().ribbon_tab(), tab);
            let region_top = harness.get_by_label_contains("Math region 0:").rect().min.y;
            assert!(
                (region_top - baseline_region_top).abs() <= 0.5,
                "Ribbon height changed on tab {} at width {width}: region top {region_top} vs {baseline_region_top}",
                tab.label()
            );

            let mut max_right = 0.0_f32;
            for node in harness.root().children_recursive() {
                if node.accesskit_node().bounding_box().is_none() {
                    continue;
                }
                let rect = node.rect();
                if rect.min.y >= canvas_top - 0.5 {
                    continue;
                }
                let label = node.accesskit_node().label().unwrap_or_default();
                if label.trim().is_empty() {
                    continue;
                }
                max_right = max_right.max(rect.max.x);
                assert!(
                    rect.max.x <= width + 0.5,
                    "Ribbon control {label:?} on tab {} overflows {width}px: {rect:?}",
                    tab.label()
                );
                assert!(
                    rect.max.y <= canvas_top + 0.5,
                    "Ribbon control {label:?} on tab {} overlaps the worksheet: {rect:?} (canvas top {canvas_top})",
                    tab.label()
                );
            }
            assert!(
                max_right <= width - 8.0,
                "Ribbon tab {} did not leave a right margin at width {width}: max_right={max_right}",
                tab.label()
            );
        }
    }
    let _ = fs::remove_dir_all(dir);
}
