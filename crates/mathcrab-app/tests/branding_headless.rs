//! Headless tests for the branding surfaces: toolbar icons, startup and
//! the About dialog.

use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use mathcrab_app::app::MathcrabApp;
use mathcrab_app::startup::StartupOptions;

fn harness(app: MathcrabApp) -> Harness<'static, MathcrabApp> {
    Harness::builder()
        .with_size(egui::vec2(1200.0, 800.0))
        .with_max_steps(40)
        .with_step_dt(1.0 / 60.0)
        .build_ui_state(|ui, app: &mut MathcrabApp| app.show(ui), app)
}

#[test]
fn toolbar_buttons_keep_their_labels_with_icons() {
    let mut harness = harness(MathcrabApp::with_preferences_path(
        StartupOptions::default(),
        None,
    ));
    harness.run();
    harness.get_by_label("Undo");
    harness.get_by_label("File").click();
    harness.run();
    for label in ["Open…", "New", "Save"] {
        harness.get_by_label(label);
    }
    harness.get_by_label("Document").click();
    harness.run();
    for label in ["Add page", "Display…"] {
        harness.get_by_label(label);
    }
}

#[test]
fn first_frame_is_the_interactive_worksheet() {
    let mut harness = harness(MathcrabApp::with_preferences_path(
        StartupOptions::default(),
        None,
    ));
    // One frame, no settling: nothing may cover or delay the worksheet.
    harness.step();
    harness.get_by_label("Worksheet canvas");
    harness.get_by_label("File").click();
    harness.step();
    harness.step();
    harness.get_by_label("Open…");
}

#[test]
fn about_dialog_opens_from_help_menu_and_closes() {
    let mut harness = harness(MathcrabApp::with_preferences_path(
        StartupOptions::default(),
        None,
    ));
    harness.run();
    harness.get_by_label("File").click();
    harness.run();
    harness.get_by_label("About Mathcrab…").click();
    harness.run();
    assert!(harness.state().about_dialog_open());
    harness.get_by_label_contains("Version ");

    harness.get_by_label("Close").click();
    harness.run();
    assert!(!harness.state().about_dialog_open());
}
