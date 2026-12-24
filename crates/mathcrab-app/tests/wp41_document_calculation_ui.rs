//! WP-41 acceptance tests: multi-document tabs, Document/Calculate tab
//! behavior, collapsible areas, Draft View, headers/footers, image/table/solve
//! block regions, multi-select arrangement, worksheet settings, error tracing
//! and presentation PDF export.

use std::fs;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use mathcrab_app::app::MathcrabApp;
use mathcrab_app::calculation::{CalculationOption, UnitSystemSetting};
use mathcrab_app::document_regions;
use mathcrab_app::domain::{EvalOutcome, RegionDisplayKind};
use mathcrab_app::error_tracing::ErrorNavigation;
use mathcrab_app::export::PageSelection;
use mathcrab_app::page_presentation::HeaderFooterBand;
use mathcrab_app::region_arrange::{AlignmentEdge, SeparationAxis};
use mathcrab_app::startup::StartupOptions;
use mathcrab_app::worksheet_authoring::RegionTool;
use mathcrab_core::{BinOp, Expr, Statement};
use mathcrab_document::{
    GridSize, HeaderFooterContent, HeaderFooterField, HeaderFooterItem, HeaderFooterSet,
    PageViewMode, Position, RegionKind, TableColumn, TableData, Worksheet, to_mcrab_string,
};

static NEXT_DIR: AtomicUsize = AtomicUsize::new(0);

fn temp_dir(label: &str) -> PathBuf {
    let id = NEXT_DIR.fetch_add(1, Ordering::Relaxed);
    let dir =
        std::env::temp_dir().join(format!("mathcrab-wp41-{}-{label}-{id}", std::process::id()));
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
    MathcrabApp::with_paths(
        StartupOptions {
            open: Some(path.to_path_buf()),
        },
        None,
        None,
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

fn outcome_for(app: &MathcrabApp, id: u64) -> Option<EvalOutcome> {
    let region = app.sheet().regions.iter().find(|region| region.id == id)?;
    match &region.kind {
        RegionDisplayKind::Math { outcome, .. } => outcome.clone(),
        RegionDisplayKind::Text { .. }
        | RegionDisplayKind::RichText { .. }
        | RegionDisplayKind::Plot { .. } => None,
    }
}

fn tiny_png_bytes() -> Vec<u8> {
    let image = image::RgbaImage::from_pixel(4, 4, image::Rgba([220, 80, 20, 255]));
    let mut bytes = Vec::new();
    image::DynamicImage::ImageRgba8(image)
        .write_to(&mut Cursor::new(&mut bytes), image::ImageFormat::Png)
        .unwrap();
    bytes
}

fn tiny_jpeg_bytes() -> Vec<u8> {
    let image = image::RgbaImage::from_pixel(4, 4, image::Rgba([30, 120, 220, 255]));
    let mut bytes = Vec::new();
    let mut encoder = image::codecs::jpeg::JpegEncoder::new(&mut bytes);
    encoder
        .encode_image(&image::DynamicImage::ImageRgba8(image))
        .unwrap();
    bytes
}

fn eval(expr: Expr) -> Statement {
    Statement::Evaluate(expr)
}

#[test]
fn multi_document_tabs_keep_independent_document_undo_and_eval_state() {
    let dir = temp_dir("multi-tabs");
    let mut ws_a = Worksheet::new("A");
    ws_a.add(
        Position { x: 72.0, y: 72.0 },
        RegionKind::Math(eval(Expr::Number(1.0))),
    );
    let mut ws_b = Worksheet::new("B");
    ws_b.add(
        Position { x: 72.0, y: 72.0 },
        RegionKind::Math(eval(Expr::Number(2.0))),
    );
    let path_a = write_worksheet(&dir, "a.mcrab", &ws_a);
    let path_b = write_worksheet(&dir, "b.mcrab", &ws_b);

    let mut app = app_with_path(&path_a);
    assert_eq!(app.tab_count(), 1);
    assert_eq!(app.tab_title(0).as_deref(), Some("a.mcrab"));
    assert_eq!(
        outcome_for(&app, 0),
        Some(EvalOutcome::Value("1".to_string()))
    );

    // Structural edit in tab A (add page) records undo history for A.
    assert_eq!(app.add_page_current(), Some(1));
    assert_eq!(app.page_count(), 2);
    assert!(app.can_undo());

    // Open a second document in its own tab: independent document + evaluation.
    assert!(app.open_path(&path_b));
    assert_eq!(app.tab_count(), 2);
    assert_eq!(app.active_tab_index(), 1);
    assert_eq!(app.tab_title(1).as_deref(), Some("b.mcrab"));
    assert_eq!(
        outcome_for(&app, 0),
        Some(EvalOutcome::Value("2".to_string()))
    );
    assert_eq!(app.page_count(), 1);
    assert!(
        !app.can_undo(),
        "new tab must not inherit tab A undo history"
    );

    // New blank tab via Ctrl+T-style API, edit it independently.
    app.new_tab();
    assert_eq!(app.tab_count(), 3);
    assert_eq!(app.document().display_name(), "Untitled");
    let text_id = app.create_region_on_current_page(RegionTool::Text).unwrap();
    app.editor_mut().select_all();
    app.editor_mut().insert_text("scratch note");
    app.refresh_sheet();
    assert!(
        app.sheet()
            .regions
            .iter()
            .any(|region| region.id == text_id)
    );
    assert!(app.document().dirty);

    // Switch back to A: two pages, result 1, undo history restored.
    assert!(app.switch_to_tab(0));
    assert_eq!(app.active_tab_index(), 0);
    assert_eq!(app.document().display_name(), "a.mcrab");
    assert_eq!(app.page_count(), 2);
    assert_eq!(
        outcome_for(&app, 0),
        Some(EvalOutcome::Value("1".to_string()))
    );
    assert!(app.undo());
    assert_eq!(app.page_count(), 1);

    // Switch to B: its result and single page are unchanged.
    assert!(app.switch_to_tab(1));
    assert_eq!(app.page_count(), 1);
    assert_eq!(
        outcome_for(&app, 0),
        Some(EvalOutcome::Value("2".to_string()))
    );

    // Switch to scratch tab: text content survived switching.
    assert!(app.switch_to_tab(2));
    assert!(
        app.sheet()
            .regions
            .iter()
            .any(|region| region.id == text_id)
    );
    assert!(app.document().dirty);

    // Closing a dirty tab requires confirmation; cancel keeps it.
    assert!(!app.request_close_active_tab());
    assert!(app.close_tab_dialog_open());
    assert!(app.cancel_close_pending());
    assert_eq!(app.tab_count(), 3);
    assert!(!app.close_tab_dialog_open());

    // Discard closes the dirty tab and activates another existing tab.
    assert!(!app.request_close_active_tab());
    assert!(app.confirm_close_pending_discard());
    assert_eq!(app.tab_count(), 2);
    assert!(!app.close_tab_dialog_open());

    // Next/previous tab cycling wraps.
    let before = app.active_tab_index();
    assert!(app.next_tab());
    assert_ne!(app.active_tab_index(), before);
    assert!(app.previous_tab());
    assert_eq!(app.active_tab_index(), before);
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn headless_tab_shortcuts_and_close_confirmation_work() {
    let dir = temp_dir("tab-shortcuts");
    let mut ws = Worksheet::new("shortcut");
    ws.add(
        Position { x: 72.0, y: 72.0 },
        RegionKind::Math(eval(Expr::Number(7.0))),
    );
    let path = write_worksheet(&dir, "sheet.mcrab", &ws);
    let mut harness = build_harness(app_with_path(&path));

    // Ctrl+Shift+N opens a new blank tab.
    harness.key_press_modifiers(
        egui::Modifiers::COMMAND | egui::Modifiers::SHIFT,
        egui::Key::N,
    );
    harness.run();
    assert_eq!(harness.state().tab_count(), 2);
    assert_eq!(harness.state().active_tab_index(), 1);
    assert_eq!(harness.state().document().display_name(), "Untitled");

    // Ctrl+Tab switches to the next tab (wrapping to tab 0).
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Tab);
    harness.run();
    assert_eq!(harness.state().active_tab_index(), 0);
    assert_eq!(
        outcome_for(harness.state(), 0),
        Some(EvalOutcome::Value("7".to_string()))
    );

    // Ctrl+W closes the clean active tab immediately.
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::W);
    harness.run();
    assert_eq!(harness.state().tab_count(), 1);

    // Make the remaining tab dirty, then Ctrl+W prompts with Save/Don't Save/Cancel.
    harness.state_mut().add_page_current();
    harness.run();
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::W);
    harness.run();
    assert!(harness.state().close_tab_dialog_open());
    harness.get_by_label("Don't save").click();
    harness.run();
    assert!(!harness.state().close_tab_dialog_open());
    assert_eq!(harness.state().tab_count(), 1);
    assert!(!harness.state().document().dirty);
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn collapsible_area_collapse_shifts_regions_but_still_evaluates_children() {
    let dir = temp_dir("area-eval");
    let mut ws = Worksheet::new("Area eval");
    let area = document_regions::insert_collapsible_area(&mut ws, 0, Position { x: 72.0, y: 72.0 })
        .unwrap();
    let child_def = document_regions::append_area_child(
        &mut ws,
        area,
        Position { x: 16.0, y: 28.0 },
        RegionKind::Math(Statement::Define {
            name: "hidden_x".into(),
            expr: Expr::Number(6.0),
        }),
    )
    .unwrap();
    let downstream = ws.add(
        Position { x: 72.0, y: 260.0 },
        RegionKind::Math(eval(Expr::Binary {
            op: BinOp::Mul,
            lhs: Box::new(Expr::Ident("hidden_x".into())),
            rhs: Box::new(Expr::Number(7.0)),
        })),
    );
    let path = write_worksheet(&dir, "area.mcrab", &ws);
    let mut app = app_with_path(&path);

    // Expanded: child display visible, downstream y remains stored, result 42.
    assert!(
        app.sheet()
            .regions
            .iter()
            .any(|region| region.id == child_def)
    );
    assert_eq!(
        outcome_for(&app, downstream),
        Some(EvalOutcome::Value("42".to_string()))
    );
    let expanded_y = app
        .sheet()
        .regions
        .iter()
        .find(|region| region.id == downstream)
        .unwrap()
        .pos
        .y;
    assert!((expanded_y - 260.0).abs() < 1e-3);

    // Collapse: child hidden, downstream pulled upward, evaluation unchanged.
    let collapsed = app.toggle_area_collapsed(area).unwrap();
    assert!(collapsed);
    assert!(
        !app.sheet()
            .regions
            .iter()
            .any(|region| region.id == child_def)
    );
    let collapsed_y = app
        .sheet()
        .regions
        .iter()
        .find(|region| region.id == downstream)
        .unwrap()
        .pos
        .y;
    assert!(
        collapsed_y < expanded_y - 20.0,
        "collapsed area must pull downstream region upward: {collapsed_y} vs {expanded_y}"
    );
    assert_eq!(
        outcome_for(&app, downstream),
        Some(EvalOutcome::Value("42".to_string()))
    );
    assert_eq!(
        app.evaluator().state(child_def),
        Some(mathcrab_app::recalc::RegionState::Ok)
    );

    // Border + lock toggles work and persist in the model.
    assert_eq!(app.toggle_area_border(area), Some(false));
    let area_region = app.document().worksheet.region(area).unwrap();
    assert!(!area_region.show_border);
    assert_eq!(app.toggle_area_locked(area), Some(true));
    let RegionKind::Area(area_data) = &app.document().worksheet.region(area).unwrap().kind else {
        panic!("area expected");
    };
    assert!(area_data.locked);

    // Expand restores downstream position and child visibility.
    assert_eq!(app.toggle_area_collapsed(area), Some(false));
    assert!(
        app.sheet()
            .regions
            .iter()
            .any(|region| region.id == child_def)
    );
    let restored_y = app
        .sheet()
        .regions
        .iter()
        .find(|region| region.id == downstream)
        .unwrap()
        .pos
        .y;
    assert!((restored_y - expanded_y).abs() < 1e-3);
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn document_regions_evaluate_tables_solve_blocks_and_export_presentation_pdf() {
    let dir = temp_dir("doc-regions");
    let mut ws = Worksheet::new("Beam Analysis");
    ws.header_footer = HeaderFooterSet {
        header: vec![
            HeaderFooterItem::text("Beam"),
            HeaderFooterItem::field(HeaderFooterField::FileName),
            HeaderFooterItem::field(HeaderFooterField::PageNumber),
        ],
        footer: vec![
            HeaderFooterItem::text("of"),
            HeaderFooterItem::field(HeaderFooterField::TotalPages),
            HeaderFooterItem::field(HeaderFooterField::SavedDate),
        ],
        ..HeaderFooterSet::default()
    };

    let area = document_regions::insert_collapsible_area(&mut ws, 0, Position { x: 72.0, y: 72.0 })
        .unwrap();
    document_regions::append_area_child(
        &mut ws,
        area,
        Position { x: 16.0, y: 28.0 },
        RegionKind::Math(Statement::Define {
            name: "area_load".into(),
            expr: Expr::Number(3.0),
        }),
    )
    .unwrap();

    let png = tiny_png_bytes();
    let image = document_regions::image_content_from_bytes(&png, 64.0).unwrap();
    let image_id =
        document_regions::insert_image(&mut ws, 0, Position { x: 350.0, y: 90.0 }, image).unwrap();

    let table_id =
        document_regions::insert_input_table(&mut ws, 0, Position { x: 72.0, y: 190.0 }).unwrap();
    assert!(document_regions::set_table_column_name(
        &mut ws, table_id, 0, "a"
    ));
    assert!(document_regions::set_table_column_unit(
        &mut ws,
        table_id,
        0,
        Some("m")
    ));
    for (row, value) in [10.0, 20.0, 30.0].into_iter().enumerate() {
        assert!(document_regions::set_table_cell(
            &mut ws, table_id, row, 0, value
        ));
    }
    let table_use = ws.add(
        Position { x: 300.0, y: 200.0 },
        RegionKind::Math(eval(Expr::Index {
            target: Box::new(Expr::Ident("a".into())),
            indices: vec![Expr::Number(1.0)],
        })),
    );

    let solve_id =
        document_regions::insert_solve_block(&mut ws, 0, Position { x: 72.0, y: 340.0 }).unwrap();
    use mathcrab_document::SolveBlockRole;
    document_regions::append_solve_block_child(
        &mut ws,
        solve_id,
        SolveBlockRole::Guess,
        RegionKind::Math(Statement::Define {
            name: "x".into(),
            expr: Expr::Number(2.0),
        }),
    )
    .unwrap();
    document_regions::append_solve_block_child(
        &mut ws,
        solve_id,
        SolveBlockRole::Constraint,
        RegionKind::Math(eval(Expr::Compare {
            op: mathcrab_core::CompareOp::Eq,
            lhs: Box::new(Expr::Binary {
                op: BinOp::Pow,
                lhs: Box::new(Expr::Ident("x".into())),
                rhs: Box::new(Expr::Number(2.0)),
            }),
            rhs: Box::new(Expr::Number(4.0)),
        })),
    )
    .unwrap();
    document_regions::append_solve_block_child(
        &mut ws,
        solve_id,
        SolveBlockRole::Solver,
        RegionKind::Math(eval(Expr::Call {
            name: "Find".into(),
            args: vec![Expr::Ident("x".into())],
        })),
    )
    .unwrap();

    let path = write_worksheet(&dir, "beam.mcrab", &ws);
    let mut app = app_with_path(&path);
    assert!(app.status_error().is_none());

    // Table columns define vectors (with unit conversion) used downstream.
    assert_eq!(
        outcome_for(&app, table_use),
        Some(EvalOutcome::Value("20 m".to_string()))
    );

    // Solve block container result comes from mathcrab-core::solvers.
    let solve_region = app
        .sheet()
        .document_region(solve_id)
        .expect("solve block display");
    let mathcrab_app::document_regions::DocumentRegionKind::SolveBlock {
        sections,
        result: Some(Ok(result)),
    } = &solve_region.kind
    else {
        panic!("solve block result expected: {:?}", solve_region.kind);
    };
    assert_eq!(
        sections.solver.as_deref().map(str::to_lowercase),
        Some("find(x)".to_string())
    );
    assert_eq!(result.result_text, "2");
    assert!(result.converged);
    let label = solve_region.accessible_label();
    assert!(
        label.contains("Guess Values") || label.contains("x :="),
        "{label}"
    );
    assert!(label.contains("Solve block"), "{label}");

    // Document region displays include area, image, table, solve block.
    assert!(app.sheet().document_region(area).is_some());
    assert!(app.sheet().document_region(image_id).is_some());
    assert!(app.sheet().document_region(table_id).is_some());

    // Presentation PDF export includes images and resolved headers/footers.
    let pdf = app.export_pdf_bytes(PageSelection::AllPages).unwrap();
    assert!(pdf.starts_with(b"%PDF-"));
    let text = String::from_utf8_lossy(&pdf);
    assert!(
        text.contains("/Subtype /Image") || text.contains("/Image"),
        "image XObject expected in exported PDF"
    );
    assert!(pdf.len() > 2000);

    // Editing in place through the API updates footer items with undo.
    assert!(app.begin_header_footer_edit(HeaderFooterBand::Footer));
    assert!(app.insert_header_footer_text("Page "));
    assert!(app.insert_header_footer_field(HeaderFooterField::PageNumber));
    assert!(app.close_header_footer_edit());
    let last = app.document().worksheet.header_footer.footer.last();
    assert_eq!(
        last.map(|item| &item.content),
        Some(&HeaderFooterContent::Field(HeaderFooterField::PageNumber))
    );
    assert!(last.is_some_and(|item| item.position.is_some()));
    assert!(app.undo());
    assert!(app.undo());
    assert_eq!(
        app.document().worksheet.header_footer.footer.last(),
        Some(&HeaderFooterItem::field(HeaderFooterField::SavedDate))
    );
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn images_support_png_jpeg_aspect_resize_and_table_editor() {
    let dir = temp_dir("image-table");
    let png_path = dir.join("pixel.png");
    fs::write(&png_path, tiny_png_bytes()).unwrap();
    let jpeg_path = dir.join("pixel.jpg");
    fs::write(&jpeg_path, tiny_jpeg_bytes()).unwrap();

    let mut app = MathcrabApp::with_paths(StartupOptions::default(), None, None);
    let png_id = app.insert_image_from_path(&png_path).unwrap();
    let png_region = app.sheet().document_region(png_id).unwrap();
    let document_regions::DocumentRegionKind::Image { content } = &png_region.kind else {
        panic!("image expected");
    };
    let initial_width = content.display_width;
    let initial_height = content.display_height;
    assert!((initial_width - initial_height).abs() < 1e-3);
    assert!(app.resize_image_region(png_id, 50.0, 0.0));
    let png_region = app.sheet().document_region(png_id).unwrap();
    let document_regions::DocumentRegionKind::Image { content } = &png_region.kind else {
        panic!("image expected");
    };
    assert!(content.display_width > initial_width);
    let ratio_before = initial_width / initial_height;
    let ratio_after = content.display_width / content.display_height;
    assert!((ratio_before - ratio_after).abs() < 1e-3);

    // Vertical-only drags also scale while preserving the aspect ratio.
    let width_before_vertical = content.display_width;
    let height_before_vertical = content.display_height;
    assert!(app.resize_image_region(png_id, 0.0, 30.0));
    let png_region = app.sheet().document_region(png_id).unwrap();
    let document_regions::DocumentRegionKind::Image { content } = &png_region.kind else {
        panic!("image expected");
    };
    assert!(content.display_height > height_before_vertical + 20.0);
    assert!(content.display_width > width_before_vertical);
    assert!(
        (content.display_width / content.display_height - ratio_before).abs() < 1e-3,
        "vertical drag must preserve aspect ratio: {}x{}",
        content.display_width,
        content.display_height
    );

    let jpeg_id = app.insert_image_from_path(&jpeg_path).unwrap();
    let jpeg_region = app.sheet().document_region(jpeg_id).unwrap();
    let document_regions::DocumentRegionKind::Image { content } = &jpeg_region.kind else {
        panic!("jpeg image expected");
    };
    let mathcrab_document::ImageSource::Embedded { format, .. } = &content.source else {
        panic!("embedded image expected");
    };
    assert_eq!(*format, mathcrab_document::ImageFormat::Jpeg);
    let bytes = document_regions::image_content_bytes(content, None).unwrap();
    assert!(document_regions::decode_image_bytes(&bytes).is_ok());

    // Input table editor: valid edits apply as one undoable transaction.
    let table_id = app.insert_input_table().unwrap();
    assert!(app.open_table_editor(table_id));
    assert!(app.table_editor_open());
    let draft = TableData {
        columns: vec![
            TableColumn {
                name: "force".into(),
                unit: Some("N".into()),
            },
            TableColumn {
                name: "area".into(),
                unit: Some("m".into()),
            },
        ],
        rows: vec![vec![10.0, 2.0], vec![20.0, 4.0]],
    };
    assert!(app.update_table_editor_draft(draft.clone()));
    assert!(app.apply_table_editor());
    assert!(!app.table_editor_open());
    assert_eq!(
        document_regions::table_clone_for_edit(&app.document().worksheet, table_id),
        Some(draft.clone())
    );

    // Invalid draft (duplicate column names) is rejected and keeps the editor open.
    assert!(app.open_table_editor(table_id));
    let mut invalid = draft.clone();
    invalid.columns[1].name = "force".into();
    assert!(app.update_table_editor_draft(invalid));
    assert!(!app.apply_table_editor());
    assert!(app.table_editor_open());
    assert!(app.status_error().is_some());
    assert!(app.cancel_table_editor());
    assert!(!app.table_editor_open());

    // Undo restores the pre-edit table data.
    assert!(app.undo());
    let restored =
        document_regions::table_clone_for_edit(&app.document().worksheet, table_id).unwrap();
    assert_eq!(restored.columns[0].name, "x");
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn alignment_and_separation_arrange_multi_selected_regions() {
    let dir = temp_dir("arrange");
    let mut ws = Worksheet::new("Arrange");
    let a = ws.add(Position { x: 40.0, y: 80.0 }, RegionKind::Text("a".into()));
    let b = ws.add(Position { x: 10.0, y: 120.0 }, RegionKind::Text("b".into()));
    let c = ws.add(Position { x: 60.0, y: 100.0 }, RegionKind::Text("c".into()));
    let path = write_worksheet(&dir, "arrange.mcrab", &ws);
    let mut app = app_with_path(&path);
    let leftmost = app.document().worksheet.region(b).unwrap().pos.x;
    assert!(app.select_regions([a, b, c]));
    let report = app.align_selected(AlignmentEdge::Left);
    assert!(report.changed());
    for id in [a, b, c] {
        assert_eq!(app.document().worksheet.region(id).unwrap().pos.x, leftmost);
    }
    assert!(app.select_regions([a, b, c]));
    let report = app.align_selected(AlignmentEdge::Top);
    assert!(report.changed());
    assert!(
        [a, b, c]
            .iter()
            .all(|id| app.document().worksheet.region(*id).unwrap().pos.y == 80.0)
    );

    // Reset positions so all three overlap, then separate horizontally.
    let mut ws2 = Worksheet::new("Overlap");
    let a = ws2.add(Position { x: 40.0, y: 60.0 }, RegionKind::Text("a".into()));
    let b = ws2.add(Position { x: 45.0, y: 65.0 }, RegionKind::Text("b".into()));
    let c = ws2.add(Position { x: 50.0, y: 70.0 }, RegionKind::Text("c".into()));
    let path2 = write_worksheet(&dir, "overlap.mcrab", &ws2);
    let mut app2 = app_with_path(&path2);
    assert!(app2.select_regions([a, b, c]));
    let report = app2.separate_selected(SeparationAxis::Horizontal);
    assert!(report.moved >= 2);
    let bounds = app2.sheet().bounds_map();
    let positions: Vec<(f32, f32, f32, f32)> = [a, b, c]
        .iter()
        .map(|id| {
            let pos = app2.document().worksheet.region(*id).unwrap().pos;
            let size = bounds[id];
            (pos.x, pos.x + size.width, pos.y, pos.y + size.height)
        })
        .collect();
    for i in 0..positions.len() {
        for j in (i + 1)..positions.len() {
            let (ax0, ax1, ay0, ay1) = positions[i];
            let (bx0, bx1, by0, by1) = positions[j];
            let overlap_y = ay0 < by1 && ay1 > by0;
            if overlap_y {
                assert!(
                    ax1 + 1.0 <= bx0 || bx1 + 1.0 <= ax0,
                    "separated regions still overlap horizontally: {positions:?}"
                );
            }
        }
    }
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn origin_disable_region_auto_calculation_and_unit_systems_drive_live_eval() {
    let dir = temp_dir("calculation");
    let mut ws = Worksheet::new("Calc");
    ws.add(
        Position { x: 72.0, y: 60.0 },
        RegionKind::Math(Statement::Define {
            name: "base".into(),
            expr: Expr::Number(4.0),
        }),
    );
    let use_id = ws.add(
        Position { x: 72.0, y: 100.0 },
        RegionKind::Math(eval(Expr::Binary {
            op: BinOp::Mul,
            lhs: Box::new(Expr::Ident("base".into())),
            rhs: Box::new(Expr::Number(2.0)),
        })),
    );
    ws.add(
        Position { x: 72.0, y: 140.0 },
        RegionKind::Math(Statement::Define {
            name: "v".into(),
            expr: Expr::Vector(vec![Expr::Number(4.0), Expr::Number(5.0)]),
        }),
    );
    let index_id = ws.add(
        Position { x: 72.0, y: 180.0 },
        RegionKind::Math(eval(Expr::Index {
            target: Box::new(Expr::Ident("v".into())),
            indices: vec![Expr::Number(1.0)],
        })),
    );
    ws.add(
        Position { x: 72.0, y: 240.0 },
        RegionKind::Math(eval(Expr::Binary {
            op: BinOp::Mul,
            lhs: Box::new(Expr::Number(2.0)),
            rhs: Box::new(Expr::Ident("m".into())),
        })),
    );
    let path = write_worksheet(&dir, "calc.mcrab", &ws);
    let mut app = app_with_path(&path);

    assert_eq!(
        outcome_for(&app, use_id),
        Some(EvalOutcome::Value("8".to_string()))
    );
    assert_eq!(
        outcome_for(&app, index_id),
        Some(EvalOutcome::Value("5".to_string()))
    );

    // ORIGIN=1 switching immediately changes indexing results.
    assert!(app.set_origin(1));
    app.refresh_sheet();
    assert_eq!(app.document().worksheet.calculation.origin, 1);
    assert_eq!(
        outcome_for(&app, index_id),
        Some(EvalOutcome::Value("4".to_string()))
    );
    assert!(app.set_origin(0));
    app.refresh_sheet();
    assert_eq!(
        outcome_for(&app, index_id),
        Some(EvalOutcome::Value("5".to_string()))
    );

    // Disable Region dims/skips the selected region and removes its definition.
    assert!(app.select_region(0));
    assert!(app.toggle_disable_selected_region());
    assert!(app.sheet().disabled.contains(&0));
    assert!(app.document().worksheet.region(0).unwrap().disable_calc);
    assert!(outcome_for(&app, 0).is_none());
    assert!(
        outcome_for(&app, use_id)
            .as_ref()
            .is_some_and(EvalOutcome::is_error)
    );
    assert!(app.toggle_disable_selected_region());
    assert!(!app.sheet().disabled.contains(&0));
    assert_eq!(
        outcome_for(&app, use_id),
        Some(EvalOutcome::Value("8".to_string()))
    );

    // Auto Calculation off defers evaluation until Calculate Now without
    // invalidating already-current results.
    assert!(app.set_auto_calculation(false));
    assert_eq!(
        outcome_for(&app, use_id),
        Some(EvalOutcome::Value("8".to_string()))
    );
    assert!(app.select_region(use_id));
    assert!(app.edit_selected());
    assert!(app.editor_mut().select_all());
    assert!(app.editor_mut().insert_text("base * 3 ="));
    app.refresh_sheet();
    assert!(!app.document().worksheet.calculation.auto_recalculate);
    assert!(
        outcome_for(&app, use_id)
            .as_ref()
            .is_some_and(EvalOutcome::is_stale)
    );
    app.calculate_now();
    assert_eq!(
        outcome_for(&app, use_id),
        Some(EvalOutcome::Value("12".to_string()))
    );
    assert!(app.set_auto_calculation(true));

    // Worksheet settings persist and stay in valid bounds.
    assert!(app.set_tol(0.0001));
    assert!(app.set_ctol(0.00001));
    assert!(app.set_random_seed(42));
    assert!(app.set_calculation_option(CalculationOption::StrictSingularity, true));
    assert!(app.set_calculation_option(CalculationOption::SymbolicUnits, true));
    let calc = app.document().worksheet.calculation;
    assert!((calc.tol - 0.0001).abs() < 1e-12);
    assert!((calc.ctol - 0.00001).abs() < 1e-12);
    assert_eq!(calc.random_seed, 42);
    assert!(calc.strict_singularity_check);
    assert!(calc.units_in_symbolics && calc.constants_in_symbolics);
    assert_eq!(calc.origin, 0);
    assert!(calc.auto_recalculate);

    // Unit system conversion drives displayed results live.
    let unit_id = 4;
    assert_eq!(
        outcome_for(&app, unit_id),
        Some(EvalOutcome::Value("2 m".to_string()))
    );
    assert!(app.set_unit_system(UnitSystemSetting::Us));
    app.refresh_sheet();
    let us = outcome_for(&app, unit_id).unwrap();
    assert!(us.text().ends_with("ft"), "{us:?}");
    assert!(us.text().starts_with("6.56"), "{us:?}");
    assert!(app.set_unit_system(UnitSystemSetting::Cgs));
    app.refresh_sheet();
    let cgs = outcome_for(&app, unit_id).unwrap();
    assert_eq!(cgs, EvalOutcome::Value("200 cm".to_string()));
    assert!(app.set_unit_system(UnitSystemSetting::Custom));
    assert_eq!(app.unit_system(), UnitSystemSetting::Custom);
    assert!(app.set_unit_system(UnitSystemSetting::Si));

    // Save/reload preserves calculation settings, unit system and presentation.
    assert!(app.set_page_view_mode(PageViewMode::Draft));
    assert!(app.set_grid_size(GridSize::Fine));
    assert!(app.set_page_frame(true));
    assert!(app.set_unit_system(UnitSystemSetting::Us));
    let saved = dir.join("saved-calc.mcrab");
    assert!(app.save_to_path(&saved));
    let reopened = app_with_path(&saved);
    assert_eq!(reopened.unit_system(), UnitSystemSetting::Us);
    assert_eq!(reopened.page_view_mode(), PageViewMode::Draft);
    assert_eq!(reopened.grid_size(), GridSize::Fine);
    assert!(
        reopened
            .document()
            .worksheet
            .page_presentation
            .show_page_frame
    );
    let reopened_calc = reopened.document().worksheet.calculation;
    assert_eq!(reopened_calc.random_seed, 42);
    assert!(reopened_calc.strict_singularity_check);
    assert!(reopened_calc.units_in_symbolics);
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn error_tracing_jumps_to_failing_regions_and_expands_collapsed_areas() {
    let dir = temp_dir("errors");
    let mut ws = Worksheet::new("Errors");
    let first = ws.add(
        Position { x: 72.0, y: 60.0 },
        RegionKind::Math(eval(Expr::Ident("missing_first".into()))),
    );
    let second = ws.add(
        Position { x: 72.0, y: 120.0 },
        RegionKind::Math(eval(Expr::Ident("missing_second".into()))),
    );
    let area =
        document_regions::insert_collapsible_area(&mut ws, 0, Position { x: 72.0, y: 180.0 })
            .unwrap();
    let hidden_error = document_regions::append_area_child(
        &mut ws,
        area,
        Position { x: 16.0, y: 28.0 },
        RegionKind::Math(eval(Expr::Ident("missing_hidden".into()))),
    )
    .unwrap();
    assert!(document_regions::set_area_collapsed(&mut ws, area, true));
    let path = write_worksheet(&dir, "errors.mcrab", &ws);
    let mut app = app_with_path(&path);

    assert_eq!(app.error_region_ids(), vec![first, second, hidden_error]);
    assert_eq!(app.navigate_error(ErrorNavigation::First), Some(first));
    assert_eq!(app.view_model().selected_region, Some(first));
    assert_eq!(app.navigate_error(ErrorNavigation::Next), Some(second));
    assert_eq!(app.view_model().selected_region, Some(second));
    assert_eq!(
        app.navigate_error(ErrorNavigation::Next),
        Some(hidden_error)
    );
    // Jumping into a collapsed area expands its ancestor automatically.
    let RegionKind::Area(area_data) = &app.document().worksheet.region(area).unwrap().kind else {
        panic!("area");
    };
    assert!(!area_data.collapsed);
    assert!(
        app.sheet()
            .regions
            .iter()
            .any(|region| region.id == hidden_error)
    );
    assert_eq!(
        app.navigate_error(ErrorNavigation::Last),
        Some(hidden_error)
    );
    assert_eq!(app.navigate_error(ErrorNavigation::Previous), Some(second));
    assert_eq!(app.navigate_error(ErrorNavigation::First), Some(first));

    // Stop All Calculations reports a notice and leaves cached results intact.
    app.stop_all_calculations();
    assert!(
        app.status_notice()
            .is_some_and(|notice| notice.contains("stopped"))
    );
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn headless_document_and_calculation_ribbon_controls_are_wired() {
    let dir = temp_dir("ribbon-ui");
    let mut ws = Worksheet::new("Ribbon");
    ws.add(
        Position { x: 72.0, y: 72.0 },
        RegionKind::Math(eval(Expr::Binary {
            op: BinOp::Mul,
            lhs: Box::new(Expr::Number(2.0)),
            rhs: Box::new(Expr::Ident("m".into())),
        })),
    );
    ws.add(
        Position { x: 72.0, y: 130.0 },
        RegionKind::Math(eval(Expr::Ident("bad_name".into()))),
    );
    let path = write_worksheet(&dir, "ribbon.mcrab", &ws);
    let mut harness = build_harness(app_with_path(&path));

    // The Insert tab offers the blocks, the Page tab paper, view and arrangement.
    for label in [
        "Collapsible area",
        "New page",
        "Image…",
        "Input table",
        "Solve block",
    ] {
        assert!(harness.query_by_label(label).is_some(), "missing {label}");
    }
    harness.get_by_label("Page").click();
    harness.run();
    for label in [
        "Page view",
        "Draft view",
        "Fine grid",
        "Page frame",
        "Header",
        "Footer",
        "Show border",
        "Align Left",
        "Align Right",
        "Align Top",
        "Align Bottom",
        "Separate Horizontally",
        "Separate Vertically",
    ] {
        assert!(
            harness.query_by_label(label).is_some(),
            "Page tab missing control {label}"
        );
    }
    harness.get_by_label("Draft view").click();
    harness.run();
    assert_eq!(harness.state().page_view_mode(), PageViewMode::Draft);
    harness.get_by_label("Fine grid").click();
    harness.run();
    assert_eq!(harness.state().grid_size(), GridSize::Fine);
    let page_frame = harness.get_by_label("Page frame");
    assert_eq!(
        page_frame.accesskit_node().role(),
        egui::accesskit::Role::CheckBox
    );
    harness.get_by_label("Insert").click();
    harness.run();
    harness.get_by_label("Collapsible area").click();
    harness.run();
    assert!(
        harness
            .state()
            .sheet()
            .document_regions
            .iter()
            .any(|region| matches!(
                region.kind,
                mathcrab_app::document_regions::DocumentRegionKind::Area { .. }
            ))
    );
    harness.get_by_label("Solve block").click();
    harness.run();
    assert!(
        harness
            .state()
            .sheet()
            .document_regions
            .iter()
            .any(|region| matches!(
                region.kind,
                mathcrab_app::document_regions::DocumentRegionKind::SolveBlock { .. }
            ))
    );

    // The header is edited in place; its toolbar inserts dynamic fields.
    harness.get_by_label("Page").click();
    harness.run();
    harness.get_by_label("Header").click();
    harness.run();
    assert!(harness.state().header_footer_editor_open());
    harness.get_by_label("Page number").click();
    harness.run();
    harness.get_by_label("Close header and footer").click();
    harness.run();
    assert!(!harness.state().header_footer_editor_open());
    assert!(
        harness
            .state()
            .document()
            .worksheet
            .header_footer
            .header
            .iter()
            .any(|item| item.content == HeaderFooterContent::Field(HeaderFooterField::PageNumber))
    );

    // Calculate tab tab exposes settings + error tracing and wires them.
    harness.get_by_label("Calculate").click();
    harness.run();
    for label in [
        "Auto calculation",
        "Disable region",
        "Stop all calculations",
        "ORIGIN",
        "TOL",
        "CTOL",
        "Random seed",
        "Strict singularity",
        "Unit values in symbolics",
        "Approximate equality",
        "Text positions from ORIGIN",
        "Redefinition warnings",
        "Calculate everything again",
        "Unit system group",
        "SI",
        "USCS",
        "CGS",
        "Custom",
        "1 error group",
        "First Error",
        "Previous Error",
        "Next Error",
        "Last Error",
    ] {
        assert!(
            harness.query_by_label(label).is_some(),
            "Calculate tab missing control {label}"
        );
    }
    harness.get_by_label("USCS").click();
    harness.run();
    assert_eq!(harness.state().unit_system(), UnitSystemSetting::Us);
    harness.get_by_label("Auto calculation").click();
    harness.run();
    assert!(
        !harness
            .state()
            .document()
            .worksheet
            .calculation
            .auto_recalculate
    );
    harness.get_by_label("Auto calculation").click();
    harness.run();
    assert!(
        harness
            .state()
            .document()
            .worksheet
            .calculation
            .auto_recalculate
    );

    // Error Tracing buttons jump focus between failing regions.
    harness.get_by_label("Next Error").click();
    harness.run();
    assert_eq!(
        harness.state().view_model().selected_region,
        Some(1),
        "first failing region (id 1) should be selected"
    );
    harness.get_by_label("Next Error").click();
    harness.run();
    assert_eq!(harness.state().view_model().selected_region, Some(1));
    harness.get_by_label("First Error").click();
    harness.run();
    assert_eq!(harness.state().view_model().selected_region, Some(1));

    // Step ORIGIN from 0 to 1 and verify the setting is applied.
    harness.get_by_label("Increase ORIGIN").click();
    harness.run();
    assert_eq!(harness.state().document().worksheet.calculation.origin, 1);
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn area_children_can_be_edited_disabled_and_saved() {
    let dir = temp_dir("area-child-edit");
    let mut ws = Worksheet::new("Area child");
    let area = document_regions::insert_collapsible_area(&mut ws, 0, Position { x: 72.0, y: 72.0 })
        .unwrap();
    let child = document_regions::append_area_child(
        &mut ws,
        area,
        Position { x: 16.0, y: 28.0 },
        RegionKind::Math(Statement::Define {
            name: "inside".into(),
            expr: Expr::Number(1.0),
        }),
    )
    .unwrap();
    let downstream = ws.add(
        Position { x: 72.0, y: 260.0 },
        RegionKind::Math(eval(Expr::Binary {
            op: BinOp::Mul,
            lhs: Box::new(Expr::Ident("inside".into())),
            rhs: Box::new(Expr::Number(3.0)),
        })),
    );
    let path = write_worksheet(&dir, "area-child.mcrab", &ws);
    let mut app = app_with_path(&path);
    assert_eq!(
        outcome_for(&app, downstream),
        Some(EvalOutcome::Value("3".to_string()))
    );

    // Double-click/Enter editing works for math regions nested inside areas.
    assert!(app.select_region(child));
    assert!(app.edit_selected());
    assert_eq!(app.editing_region(), Some(child));
    app.editor_mut().select_all();
    app.editor_mut().insert_text("inside := 5");
    app.refresh_sheet();
    assert_eq!(
        outcome_for(&app, downstream),
        Some(EvalOutcome::Value("15".to_string()))
    );

    // Saving materializes nested area child edits.
    assert!(app.save_to_path(&path));
    let reopened = app_with_path(&path);
    let saved = document_regions::find_region(&reopened.document().worksheet, child).unwrap();
    assert_eq!(
        saved.kind,
        RegionKind::Math(Statement::Define {
            name: "inside".into(),
            expr: Expr::Number(5.0),
        })
    );

    // Disabling the selected child dims/skips only that child while keeping it
    // visible inside its expanded area.
    let mut app = reopened;
    assert!(app.select_region(child));
    assert!(app.toggle_disable_selected_region());
    assert!(
        app.sheet().regions.iter().any(|region| region.id == child),
        "disabled area child must remain visible/dimmed"
    );
    assert!(app.sheet().disabled.contains(&child));
    let area_region = document_regions::find_region(&app.document().worksheet, area).unwrap();
    assert!(!area_region.disable_calc);
    let child_region = document_regions::find_region(&app.document().worksheet, child).unwrap();
    assert!(child_region.disable_calc);
    assert_eq!(outcome_for(&app, child), None);
    assert!(
        outcome_for(&app, downstream)
            .as_ref()
            .is_some_and(EvalOutcome::is_error)
    );
    let _ = fs::remove_dir_all(dir);
}
