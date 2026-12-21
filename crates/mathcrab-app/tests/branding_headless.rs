//! Headless tests for the branding surfaces: toolbar icons, startup splash
//! and the About dialog.

use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use mathcrab_app::app::MathcrabApp;
use mathcrab_app::startup::StartupOptions;

fn harness(app: MathcrabApp) -> Harness<'static, MathcrabApp> {
    Harness::builder()
        .with_size(egui::vec2(1200.0, 800.0))
        .with_max_steps(40)
        // Frame-rate steps, so the splash timing is observable (animations take more steps).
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
fn splash_shows_on_start_and_a_click_dismisses_it() {
    let app = MathcrabApp::with_preferences_path(StartupOptions::default(), None).with_splash();
    let mut harness = harness(app);
    harness.step();
    assert!(harness.state().splash_visible());

    harness.get_by_label("File").click();
    harness.step();
    harness.step();
    assert!(!harness.state().splash_visible());
}

#[test]
fn splash_times_out_on_its_own() {
    let app = MathcrabApp::with_preferences_path(StartupOptions::default(), None).with_splash();
    let mut harness = harness(app);
    harness.step();
    assert!(harness.state().splash_visible());
    // Hold (1.4 s) plus fade (0.3 s) at 60 frames per second, with margin.
    for _ in 0..120 {
        harness.step();
    }
    assert!(!harness.state().splash_visible());
}

#[test]
fn splash_is_off_without_opt_in() {
    let mut harness = harness(MathcrabApp::with_preferences_path(
        StartupOptions::default(),
        None,
    ));
    harness.step();
    assert!(!harness.state().splash_visible());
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
