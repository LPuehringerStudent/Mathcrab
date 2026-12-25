//! Headless regression tests: the status-bar error/notice banner keeps its
//! Dismiss button on screen and pointer-clickable however long the message is.

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use mathcrab_app::app::MathcrabApp;
use mathcrab_app::export::PageSelection;
use mathcrab_app::startup::StartupOptions;

const WIDTH: f32 = 1200.0;
const HEIGHT: f32 = 950.0;

static NEXT_DIR: AtomicUsize = AtomicUsize::new(0);

fn temp_dir(label: &str) -> PathBuf {
    let id = NEXT_DIR.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "mathcrab-app-banner-{}-{label}-{id}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn fixture_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("sample.mcrab")
}

fn build_harness(app: MathcrabApp) -> Harness<'static, MathcrabApp> {
    let mut harness = Harness::builder()
        .with_size(egui::vec2(WIDTH, HEIGHT))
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

/// A path several times wider than the window: long spaced words plus one
/// unbroken token, so wrapping has to break inside a word as well.
fn long_missing_path(dir: &std::path::Path) -> PathBuf {
    let mut path = dir.to_path_buf();
    for index in 0..20 {
        path.push(format!("a rather long folder name number {index}"));
    }
    path.push(format!("{}.mcrab", "x".repeat(400)));
    path
}

fn assert_on_screen(rect: egui::Rect, what: &str) {
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(WIDTH, HEIGHT));
    assert!(
        screen.contains_rect(rect),
        "{what} must stay inside the {WIDTH}x{HEIGHT} window, got {rect:?}"
    );
}

#[test]
fn long_error_keeps_dismiss_on_screen_and_pointer_clickable() {
    let dir = temp_dir("error");
    let missing = long_missing_path(&dir);
    let app = MathcrabApp::with_preferences_path(
        StartupOptions {
            open: Some(missing.clone()),
        },
        None,
    );
    let mut harness = build_harness(app);
    let error = harness.state().status_error().unwrap().to_owned();
    assert!(error.len() > 1000, "fixture message must be long: {error}");

    // The full message stays available to assistive technology even when the
    // visible text is wrapped and capped.
    let banner = harness.get_by_label_contains("Error: Failed to open");
    let text = banner.accesskit_node().value().unwrap_or_default();
    assert_eq!(text, format!("Error: {error}"));
    assert!(
        text.contains(&"x".repeat(400)),
        "accessible label must carry the full error"
    );
    assert_on_screen(banner.rect(), "error text");
    assert!(
        banner.rect().height() < HEIGHT / 4.0,
        "banner must not swallow the window: {:?}",
        banner.rect()
    );

    let dismiss = harness.get_by_label("Dismiss");
    assert_on_screen(dismiss.rect(), "Dismiss button");
    // A real pointer click (not an AccessKit action) clears the error.
    dismiss.click();
    harness.run();
    assert!(harness.state().status_error().is_none());
    assert!(harness.query_by_label("Dismiss").is_none());

    // The same long error shown again lays out on screen straight away.
    assert!(!harness.state_mut().open_path(&missing));
    harness.run();
    assert_eq!(harness.state().status_error(), Some(error.as_str()));
    assert_on_screen(
        harness
            .get_by_label_contains("Error: Failed to open")
            .rect(),
        "repeated error text",
    );
    let dismiss = harness.get_by_label("Dismiss");
    assert_on_screen(dismiss.rect(), "repeated Dismiss button");
    dismiss.click();
    harness.run();
    assert!(harness.state().status_error().is_none());
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn long_notice_keeps_dismiss_on_screen_and_pointer_clickable() {
    let dir = temp_dir("notice");
    let mut target = dir.clone();
    for index in 0..8 {
        target.push(format!("export destination folder level {index}"));
    }
    fs::create_dir_all(&target).unwrap();
    target.push(format!("{}.pdf", "y".repeat(200)));

    let app = MathcrabApp::with_preferences_path(
        StartupOptions {
            open: Some(fixture_path()),
        },
        None,
    );
    let mut harness = build_harness(app);
    assert!(
        harness
            .state_mut()
            .export_pdf_to_path(&target, PageSelection::AllPages)
    );
    harness.run();
    assert!(target.is_file());
    let notice = harness.state().status_notice().unwrap().to_owned();
    assert!(notice.contains(&"y".repeat(200)), "{notice}");

    let dismiss = harness.get_by_label("Dismiss");
    assert_on_screen(dismiss.rect(), "Dismiss button");
    let banner = harness.get_by_label_contains("Exported ");
    assert_on_screen(banner.rect(), "notice text");
    dismiss.click();
    harness.run();
    assert!(harness.state().status_notice().is_none());
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn short_error_layout_is_unchanged_and_dismissable() {
    let app = MathcrabApp::with_preferences_path(
        StartupOptions {
            open: Some(PathBuf::from("/nonexistent/m.mcrab")),
        },
        None,
    );
    let mut harness = build_harness(app);
    let banner = harness.get_by_label_contains("Error: Failed to open");
    let dismiss = harness.get_by_label("Dismiss");
    assert_on_screen(banner.rect(), "error text");
    assert_on_screen(dismiss.rect(), "Dismiss button");
    let error = harness.state().status_error().unwrap();
    assert_eq!(error.matches("m.mcrab").count(), 1, "{error}");
    // Text and button share the single status-bar row.
    assert!(banner.rect().height() <= dismiss.rect().height() + 1.0);
    dismiss.click();
    harness.run();
    assert!(harness.state().status_error().is_none());
}
