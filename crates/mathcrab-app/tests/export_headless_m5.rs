//! Headless `egui_kittest` tests for M5 export commands, toolbar/menu actions,
//! shortcut and status/error reporting.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use mathcrab_app::app::MathcrabApp;
use mathcrab_app::export::{FONT_LICENSE_TEXT, PageSelection};
use mathcrab_app::startup::StartupOptions;

static NEXT_DIR: AtomicUsize = AtomicUsize::new(0);

fn temp_dir(label: &str) -> PathBuf {
    let id = NEXT_DIR.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "mathcrab-app-m5-ui-{}-{label}-{id}",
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

fn count_pages(bytes: &[u8]) -> usize {
    let text = String::from_utf8_lossy(bytes).into_owned();
    let marker = "/Type/Page";
    let mut count = 0usize;
    let mut rest = text.as_str();
    while let Some(pos) = rest.find(marker) {
        rest = &rest[pos + marker.len()..];
        if !rest.starts_with('s') {
            count += 1;
        }
    }
    count
}

fn assert_valid_pdf(path: &Path, expected_pages: usize) {
    let bytes = fs::read(path).expect("exported PDF exists");
    assert!(bytes.starts_with(b"%PDF-"), "PDF header missing");
    assert!(
        String::from_utf8_lossy(&bytes)
            .trim_end()
            .ends_with("%%EOF"),
        "PDF trailer missing"
    );
    assert_eq!(count_pages(&bytes), expected_pages, "PDF page count");
    let text = String::from_utf8_lossy(&bytes);
    assert!(text.contains("/FontFile2"), "embedded/subset font expected");
    assert!(text.contains("/ToUnicode"), "ToUnicode CMap expected");
    assert!(text.contains("Mathcrab-Font-License-OFL-1.1.txt"));
    assert!(text.contains(&format!("/Size {}", FONT_LICENSE_TEXT.len())));
}

#[test]
fn toolbar_export_pdf_action_writes_file_and_shows_status_headless() {
    let dir = temp_dir("toolbar-export");
    let source = dir.join("sheet.mcrab");
    fs::copy(fixture_path(), &source).unwrap();
    let output = dir.join("exported.pdf");
    let mut app = MathcrabApp::with_paths(
        StartupOptions { open: Some(source) },
        Some(dir.join("preferences.conf")),
        Some(dir.join("recovery")),
    );
    assert!(app.status_error().is_none());
    app.set_export_path_override(Some(output.clone()));
    let mut harness = build_harness(app);

    harness.get_by_label("File").click();
    harness.run();
    harness.get_by_label("Export PDF…").click();
    harness.run();

    assert_valid_pdf(&output, 2);
    assert!(harness.state().status_error().is_none());
    let notice = harness
        .state()
        .status_notice()
        .expect("export success notice");
    assert!(notice.contains("Exported 2 page(s)"), "notice: {notice}");
    assert!(notice.contains("exported.pdf"), "notice: {notice}");
    // Status bar exposes the notice to AccessKit and the document stays clean.
    let status = harness.get_by_label_contains("Exported 2 page(s)");
    assert!(
        status
            .accesskit_node()
            .value()
            .unwrap()
            .contains("exported.pdf")
    );
    assert!(!harness.state().document().dirty);

    // Dismissing the notice clears it without touching the document.
    harness.get_by_label("Dismiss").click();
    harness.run();
    assert!(harness.state().status_notice().is_none());
    assert_valid_pdf(&output, 2);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn export_shortcut_and_current_page_selection_work_headless() {
    let dir = temp_dir("shortcut-export");
    let source = dir.join("sheet.mcrab");
    fs::copy(fixture_path(), &source).unwrap();
    let all_output = dir.join("shortcut-all.pdf");
    let mut app = MathcrabApp::with_paths(
        StartupOptions { open: Some(source) },
        Some(dir.join("preferences.conf")),
        Some(dir.join("recovery")),
    );
    app.set_export_path_override(Some(all_output.clone()));
    let mut harness = build_harness(app);

    // Ctrl/Cmd+Shift+E exports all pages through the injected target path.
    let export_modifiers = egui::Modifiers {
        shift: true,
        ..egui::Modifiers::COMMAND
    };
    harness.key_press_modifiers(export_modifiers, egui::Key::E);
    harness.run();
    assert_valid_pdf(&all_output, 2);
    assert!(
        harness
            .state()
            .status_notice()
            .is_some_and(|notice| notice.contains("Exported 2 page(s)"))
    );

    // Switching to page 2 and exporting the current page produces a 1-page PDF.
    harness.get_by_label("Document").click();
    harness.run();
    harness.get_by_label("Next page").click();
    harness.run();
    assert_eq!(harness.state().current_page(), 1);
    let current_output = dir.join("current-page.pdf");
    harness
        .state_mut()
        .set_export_path_override(Some(current_output.clone()));
    let mut harness = harness;
    harness.run();
    harness.get_by_label("File").click();
    harness.run();
    harness.get_by_label("Export current page…").click();
    harness.run();
    assert_valid_pdf(&current_output, 1);
    assert!(
        harness
            .state()
            .status_notice()
            .is_some_and(|notice| notice.contains("Exported 1 page(s)"))
    );
    // Direct headless command API agrees with the UI path.
    let direct_output = dir.join("direct-current.pdf");
    assert!(
        harness
            .state_mut()
            .export_pdf_to_path(&direct_output, PageSelection::SinglePage(1))
    );
    assert_valid_pdf(&direct_output, 1);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn export_failure_reports_status_error_and_leaves_no_partial_file() {
    let dir = temp_dir("export-error");
    let source = dir.join("sheet.mcrab");
    fs::copy(fixture_path(), &source).unwrap();
    let mut app = MathcrabApp::with_paths(
        StartupOptions { open: Some(source) },
        Some(dir.join("preferences.conf")),
        Some(dir.join("recovery")),
    );
    // A regular file as the parent directory makes the atomic write fail.
    let blocker = dir.join("not-a-directory");
    fs::write(&blocker, b"x").unwrap();
    let bad_target = blocker.join("cannot-write.pdf");
    app.set_export_path_override(Some(bad_target.clone()));
    let mut harness = build_harness(app);

    harness.get_by_label("File").click();
    harness.run();
    harness.get_by_label("Export PDF…").click();
    harness.run();

    assert!(!bad_target.exists());
    assert!(harness.state().status_notice().is_none());
    let error = harness
        .state()
        .status_error()
        .expect("export error shown in status bar");
    assert!(error.contains("Failed to export PDF"), "error: {error}");
    let banner = harness.get_by_label_contains("Failed to export PDF");
    assert!(banner.accesskit_node().value().unwrap().contains("Error:"));

    // Existing document and editing state remain intact after the error.
    assert_eq!(harness.state().sheet().regions.len(), 8);
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Z);
    harness.run();
    assert_eq!(harness.state().sheet().regions.len(), 8);

    let _ = fs::remove_dir_all(&dir);
}
