//! Headless tests for the Mathcad-style worksheet layout: clicking empty page
//! space sets a grid-snapped insertion point, and typing there starts a region.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use mathcrab_app::app::{GRID_PT, MathcrabApp};
use mathcrab_app::domain::RegionDisplayKind;
use mathcrab_app::startup::StartupOptions;
use mathcrab_document::RegionKind;

static NEXT_DIR: AtomicUsize = AtomicUsize::new(0);

fn temp_dir(label: &str) -> PathBuf {
    let id = NEXT_DIR.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "mathcrab-app-layout-{}-{label}-{id}",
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

const EMPTY_PAGE_SPOT: egui::Pos2 = egui::pos2(350.0, 480.0);

/// Whether a coordinate is a whole number of squares from the grid's corner.
fn is_on_grid(value: f32, origin: f32) -> bool {
    let cells = (value - origin) / GRID_PT;
    (cells - cells.round()).abs() < 1e-4
}

#[test]
fn clicking_empty_page_sets_a_snapped_insertion_point_and_typing_starts_math() {
    let dir = temp_dir("type-math");
    let mut harness = build_harness(app_with_paths(&dir));
    assert_eq!(harness.state().insertion_point(), None);

    click_canvas_at(&mut harness, EMPTY_PAGE_SPOT);
    let point = harness
        .state()
        .insertion_point()
        .expect("click on empty page sets an insertion point");
    assert_eq!(point.page, 0);
    let origin = harness.state().page_grid(0).origin;
    assert!(
        is_on_grid(point.pos.x, origin.x) && is_on_grid(point.pos.y, origin.y),
        "{point:?}"
    );
    assert!(harness.state().sheet().regions.is_empty(), "no region yet");

    // Typing starts a math region right at the insertion point.
    harness.event(egui::Event::Text("x".into()));
    harness.run();
    harness.event(egui::Event::Text(" + 1".into()));
    harness.run();
    let regions = harness.state().document().worksheet.regions().to_vec();
    assert_eq!(regions.len(), 1);
    assert_eq!(regions[0].pos, point.pos);
    assert!(matches!(regions[0].kind, RegionKind::Math(_)));
    assert_eq!(harness.state().editing_region(), Some(regions[0].id));
    assert_eq!(harness.state().editor().active_source(), Some("x + 1"));
    assert_eq!(
        harness.state().insertion_point(),
        None,
        "insertion point is used up"
    );
}

#[test]
fn a_leading_quote_starts_a_text_region() {
    let dir = temp_dir("type-text");
    let mut harness = build_harness(app_with_paths(&dir));
    click_canvas_at(&mut harness, EMPTY_PAGE_SPOT);
    harness.event(egui::Event::Text("\"".into()));
    harness.run();
    harness.event(egui::Event::Text("Notes".into()));
    harness.run();
    harness.key_press(egui::Key::Escape);
    harness.run();
    let regions = harness.state().document().worksheet.regions().to_vec();
    assert_eq!(regions.len(), 1);
    // Prime text regions are rich text, so inline math can be added later.
    assert!(matches!(regions[0].kind, RegionKind::RichText(_)));
    match &harness.state().sheet().regions[0].kind {
        RegionDisplayKind::RichText { document, .. } => {
            assert_eq!(document.plain_text(), "Notes");
        }
        other => panic!("expected a rich text region, got {other:?}"),
    }
}

#[test]
fn enter_moves_the_insertion_point_down_and_escape_clears_it() {
    let dir = temp_dir("enter-escape");
    let mut harness = build_harness(app_with_paths(&dir));

    click_canvas_at(&mut harness, EMPTY_PAGE_SPOT);
    assert!(harness.state().insertion_point().is_some());
    harness.key_press(egui::Key::Escape);
    harness.run();
    assert_eq!(harness.state().insertion_point(), None);
    assert!(harness.state().sheet().regions.is_empty());

    click_canvas_at(&mut harness, EMPTY_PAGE_SPOT);
    let point = harness.state().insertion_point().unwrap();
    harness.key_press(egui::Key::Enter);
    harness.run();
    assert!(harness.state().sheet().regions.is_empty());
    let below = harness.state().insertion_point().unwrap();
    assert_eq!(below.pos.x, point.pos.x);
    assert!((below.pos.y - point.pos.y - GRID_PT).abs() < 0.01);
    harness.event(egui::Event::Text("1".into()));
    harness.run();
    let regions = harness.state().document().worksheet.regions().to_vec();
    assert_eq!(regions.len(), 1);
    assert_eq!(regions[0].pos, below.pos);
    assert_eq!(harness.state().editing_region(), Some(regions[0].id));
}

#[test]
fn clicking_a_region_selects_it_instead_of_setting_an_insertion_point() {
    let dir = temp_dir("click-region");
    let mut harness = build_harness(app_with_paths(&dir));
    click_canvas_at(&mut harness, EMPTY_PAGE_SPOT);
    harness.event(egui::Event::Text("2 + 3".into()));
    harness.run();
    harness.key_press(egui::Key::Escape);
    harness.run();
    assert_eq!(harness.state().editing_region(), None);

    // Click somewhere else on the page, then back on the region.
    click_canvas_at(&mut harness, EMPTY_PAGE_SPOT + egui::vec2(0.0, 200.0));
    assert!(harness.state().insertion_point().is_some());
    assert_eq!(harness.state().view_model().selected_region, None);
    click_canvas_at(&mut harness, EMPTY_PAGE_SPOT + egui::vec2(8.0, 8.0));
    assert_eq!(harness.state().view_model().selected_region, Some(0));
    assert_eq!(harness.state().insertion_point(), None);
}

#[test]
fn toolbar_region_buttons_use_the_insertion_point() {
    let dir = temp_dir("toolbar");
    let mut harness = build_harness(app_with_paths(&dir));
    click_canvas_at(&mut harness, EMPTY_PAGE_SPOT);
    let point = harness.state().insertion_point().unwrap();
    assert!(
        harness
            .state_mut()
            .create_region_on_current_page(mathcrab_app::worksheet_authoring::RegionTool::Text)
            .is_some()
    );
    harness.run();
    let regions = harness.state().document().worksheet.regions().to_vec();
    assert_eq!(regions[0].pos, point.pos);
}

#[test]
fn page_grid_is_on_by_default_and_persists_when_turned_off() {
    let dir = temp_dir("grid-pref");
    let mut app = app_with_paths(&dir);
    assert!(app.preferences().show_grid);
    app.open_display_dialog();
    let mut harness = build_harness(app);
    harness.get_by_label("Show page grid").click();
    harness.run();
    harness.get_by_label("Apply").click();
    harness.run();
    assert!(!harness.state().preferences().show_grid);
    let saved = fs::read_to_string(dir.join("preferences.conf")).unwrap();
    assert!(saved.contains("show_grid=false"), "{saved}");
}
