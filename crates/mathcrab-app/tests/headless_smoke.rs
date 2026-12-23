//! Headless smoke tests for the Mathcrab desktop shell.
//!
//! Uses `egui_kittest`'s software-only harness; no display or GPU is required.

use std::path::PathBuf;

use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use mathcrab_app::app::MathcrabApp;
use mathcrab_app::startup::StartupOptions;

fn fixture_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("sample.mcrab")
}

#[test]
fn opens_fixture_renders_regions_and_interacts_headless() {
    let app = MathcrabApp::with_preferences_path(
        StartupOptions {
            open: Some(fixture_path()),
        },
        None,
    );
    assert!(app.status_error().is_none(), "fixture should load cleanly");

    let mut harness = Harness::builder()
        .with_size(egui::vec2(1000.0, 800.0))
        .with_pixels_per_point(2.0)
        .with_max_steps(8)
        .build_ui_state(
            |ui, app: &mut MathcrabApp| {
                app.show(ui);
            },
            app,
        );
    harness.run();

    assert_eq!(harness.state().sheet().regions.len(), 8);
    assert_eq!(harness.state().sheet().pages.len(), 2);

    // Math and text region labels carry linear source, results and errors.
    let define = harness.get_by_label_contains("Math region 0:");
    assert!(define.accesskit_node().label().unwrap().contains("F := 4"));

    let fraction = harness.get_by_label_contains("Math region 1:");
    let fraction_label = fraction.accesskit_node().label().unwrap().to_string();
    assert!(fraction_label.contains("(F/2)"));
    assert!(fraction_label.contains("= 2"));

    let radical = harness.get_by_label_contains("Math region 2:");
    assert!(radical.accesskit_node().label().unwrap().contains("= 4"));

    let power = harness.get_by_label_contains("Math region 4:");
    assert!(power.accesskit_node().label().unwrap().contains("= 9"));

    let text = harness.get_by_label_contains("Text region 5:");
    assert!(
        text.accesskit_node()
            .label()
            .unwrap()
            .contains("Synthetic Mathcrab worksheet")
    );

    let error = harness.get_by_label_contains("Math region 6:");
    assert!(error.accesskit_node().label().unwrap().contains("error"));

    let page_two = harness.get_by_label_contains("Text region 7:");
    assert!(
        page_two
            .accesskit_node()
            .label()
            .unwrap()
            .contains("Page two notes")
    );

    // Selection: click a region's accessible rect, selecting it via canvas hit test.
    fraction.click();
    harness.run();
    assert_eq!(harness.state().view_model().selected_region, Some(1));

    // The click also opened the equation; Escape keeps it selected.
    assert_eq!(harness.state().editing_region(), Some(1));
    harness.key_press(egui::Key::Escape);
    harness.run();
    assert_eq!(harness.state().view_model().selected_region, Some(1));

    // Keyboard zoom in (Cmd/Ctrl + '+') and reset (Cmd/Ctrl + 0).
    let zoom_before = harness.state().view_model().view.zoom();
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Plus);
    harness.run();
    let zoom_after = harness.state().view_model().view.zoom();
    assert!(zoom_after > zoom_before);
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Num0);
    harness.run();
    assert!(
        (harness.state().view_model().view.zoom() - mathcrab_app::view_model::DEFAULT_ZOOM).abs()
            < 1e-4
    );

    // Middle-button drag (or Space + primary drag) pans the page; plain
    // primary drag on page space is reserved for marquee selection.
    let pan_before = harness.state().view_model().view.pan();
    let start = egui::pos2(850.0, 650.0);
    let end = egui::pos2(900.0, 700.0);
    harness.hover_at(start);
    harness.step();
    harness.event(egui::Event::PointerButton {
        pos: start,
        button: egui::PointerButton::Middle,
        pressed: true,
        modifiers: egui::Modifiers::NONE,
    });
    harness.step();
    harness.hover_at(end);
    harness.step();
    harness.event(egui::Event::PointerButton {
        pos: end,
        button: egui::PointerButton::Middle,
        pressed: false,
        modifiers: egui::Modifiers::NONE,
    });
    harness.step();
    let pan_after = harness.state().view_model().view.pan();
    assert!(
        (pan_after.x - pan_before.x).abs() > 1.0 || (pan_after.y - pan_before.y).abs() > 1.0,
        "drag should pan canvas: before={pan_before:?} after={pan_after:?}"
    );

    // Selection persists across pan and can be cleared by clicking empty canvas.
    assert_eq!(harness.state().view_model().selected_region, Some(1));
    harness.hover_at(egui::pos2(850.0, 650.0));
    harness.step();
    harness.drag_at(egui::pos2(850.0, 650.0));
    harness.step();
    harness.drop_at(egui::pos2(850.0, 650.0));
    harness.step();
    harness.run();
    assert_eq!(harness.state().view_model().selected_region, None);
}

#[test]
fn malformed_document_shows_error_banner_without_panicking() {
    let app = MathcrabApp::with_preferences_path(
        StartupOptions {
            open: Some(PathBuf::from("/nonexistent/mathcrab-missing.mcrab")),
        },
        None,
    );
    assert!(app.status_error().is_some());
    let mut harness = Harness::builder()
        .with_size(egui::vec2(900.0, 600.0))
        .with_max_steps(8)
        .build_ui_state(
            |ui, app: &mut MathcrabApp| {
                app.show(ui);
            },
            app,
        );
    harness.run();
    let banner = harness.get_by_label_contains("Failed to open");
    assert!(banner.accesskit_node().value().unwrap().contains("Error:"));
    // Blank worksheet still present.
    assert_eq!(harness.state().sheet().regions.len(), 0);
}
