//! Headless M5b tests: page setup, accessibility/AccessKit roles and focus,
//! keyboard-only worksheet flow, theme and reduce-motion preferences.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use mathcrab_app::app::MathcrabApp;
use mathcrab_app::document_io::write_recovery_snapshot_at;
use mathcrab_app::export::PageSelection;
use mathcrab_app::page_setup::{
    A4_HEIGHT_PT, A4_WIDTH_PT, Margins, PageOrientation, PageSetup, PageSize,
};
use mathcrab_app::prefs::{
    PREFERENCES_FILE, Preferences, ThemePreference, load_preferences, save_preferences,
};
use mathcrab_app::startup::StartupOptions;
use mathcrab_app::worksheet_authoring::RegionTool;
use mathcrab_document::{Worksheet, read_mcrab_path, to_mcrab_string};

static NEXT_DIR: AtomicUsize = AtomicUsize::new(0);

fn temp_dir(label: &str) -> PathBuf {
    let id = NEXT_DIR.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "mathcrab-app-m5b-{}-{label}-{id}",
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

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || haystack.len() < needle.len() {
        return None;
    }
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

fn media_boxes(bytes: &[u8]) -> Vec<(f32, f32)> {
    let mut boxes = Vec::new();
    let mut cursor = 0usize;
    while let Some(relative) = find_subslice(&bytes[cursor..], b"/MediaBox") {
        let marker = cursor + relative;
        let open = marker + find_subslice(&bytes[marker..], b"[").expect("media box array start");
        let close = open + find_subslice(&bytes[open..], b"]").expect("media box array end");
        let text = std::str::from_utf8(&bytes[open + 1..close]).expect("ascii media box");
        let numbers: Vec<f32> = text
            .split_whitespace()
            .map(|value| value.parse::<f32>().expect("media box number"))
            .collect();
        assert_eq!(numbers.len(), 4, "MediaBox must have four numbers");
        boxes.push((numbers[2] - numbers[0], numbers[3] - numbers[1]));
        cursor = close + 1;
    }
    boxes
}

fn assert_a4_landscape_boxes(boxes: &[(f32, f32)]) {
    assert!(!boxes.is_empty());
    for &(width, height) in boxes {
        assert!(
            (width - A4_HEIGHT_PT).abs() < 0.05 && (height - A4_WIDTH_PT).abs() < 0.05,
            "expected A4 landscape {A4_HEIGHT_PT}x{A4_WIDTH_PT}, got {width}x{height}"
        );
    }
}

fn a4_landscape_setup() -> PageSetup {
    PageSetup {
        size: PageSize::A4,
        orientation: PageOrientation::Landscape,
        margins: Margins {
            top: 24.0,
            right: 30.0,
            bottom: 42.0,
            left: 48.0,
        },
    }
}

fn outcome_for(app: &MathcrabApp, id: u64) -> Option<mathcrab_app::domain::EvalOutcome> {
    use mathcrab_app::domain::RegionDisplayKind;
    let region = app.sheet().regions.iter().find(|region| region.id == id)?;
    match &region.kind {
        RegionDisplayKind::Math { outcome, .. } => outcome.clone(),
        RegionDisplayKind::Text { .. }
        | RegionDisplayKind::RichText { .. }
        | RegionDisplayKind::Plot { .. } => None,
    }
}

#[test]
fn page_setup_preferences_drive_blank_added_pages_and_pdf_export() {
    let dir = temp_dir("page-setup-prefs");
    let prefs_path = dir.join(PREFERENCES_FILE);
    let setup = a4_landscape_setup();
    let prefs = Preferences {
        theme: ThemePreference::Light,
        reduce_motion: true,
        page_setup: setup,
        ..Preferences::default()
    };
    save_preferences(&prefs_path, &prefs).unwrap();

    let app = MathcrabApp::with_paths(
        StartupOptions::default(),
        Some(prefs_path.clone()),
        Some(dir.join("recovery")),
    );
    assert_eq!(app.preferences().page_setup, setup);
    assert_eq!(app.document().worksheet.pages[0], setup.page());

    let mut harness = build_harness(app);
    harness.get_by_label("Page").click();
    harness.run();
    let button = harness.get_by_label("Page setup…");
    assert_eq!(
        button.accesskit_node().role(),
        egui::accesskit::Role::Button
    );
    assert!(
        button
            .accesskit_node()
            .description()
            .unwrap()
            .contains("A4 landscape")
    );

    harness.get_by_label("New page").click();
    harness.run();
    assert_eq!(harness.state().page_count(), 2);
    assert_eq!(
        harness.state().document().worksheet.pages[1],
        setup.page(),
        "added page uses persisted page setup"
    );

    let output = dir.join("setup.pdf");
    harness
        .state_mut()
        .set_export_path_override(Some(output.clone()));
    harness.get_by_label("File").click();
    harness.run();
    harness.get_by_label("Export PDF…").click();
    harness.run();
    let bytes = fs::read(&output).expect("exported PDF");
    assert!(bytes.starts_with(b"%PDF-"));
    let boxes = media_boxes(&bytes);
    assert_eq!(boxes.len(), 2);
    assert_a4_landscape_boxes(&boxes);
    assert!(
        harness
            .state()
            .status_notice()
            .is_some_and(|notice| notice.contains("Exported 2 page(s)"))
    );

    // Reloading from disk preserves page setup, theme and reduce-motion.
    let loaded = load_preferences(&prefs_path);
    assert_eq!(loaded.page_setup, setup);
    assert_eq!(loaded.theme, ThemePreference::Light);
    assert!(loaded.reduce_motion);

    let _ = fs::remove_dir_all(&dir);
}

/// Type a value into one of the fields of the Page setup window.
fn type_margin(harness: &mut Harness<'_, MathcrabApp>, name: &str, value: &str) {
    harness
        .get_by_role_and_label(egui::accesskit::Role::TextInput, name)
        .click();
    harness.run();
    harness.event(egui::Event::Text(value.to_owned()));
    harness.run();
    harness.key_press(egui::Key::Enter);
    harness.run();
}

#[test]
fn page_setup_window_changes_the_worksheet_and_its_pdf_and_is_undoable() {
    let dir = temp_dir("page-setup-dialog");
    let source = dir.join("sheet.mcrab");
    fs::copy(fixture_path(), &source).unwrap();
    let prefs_path = dir.join(PREFERENCES_FILE);
    let app = MathcrabApp::with_paths(
        StartupOptions { open: Some(source) },
        Some(prefs_path.clone()),
        Some(dir.join("recovery")),
    );
    assert_eq!(
        app.document().worksheet.pages[0],
        mathcrab_document::Page::default()
    );
    let mut harness = build_harness(app);

    // Ctrl/Cmd+Shift+P opens the page setup dialog.
    harness.key_press_modifiers(
        egui::Modifiers {
            shift: true,
            ..egui::Modifiers::COMMAND
        },
        egui::Key::P,
    );
    harness.run();
    assert!(harness.query_by_label("Page setup").is_some());
    assert!(harness.query_by_label_contains("Letter portrait").is_some());

    let a4 = harness.get_by_label("A4");
    assert_eq!(
        a4.accesskit_node().role(),
        egui::accesskit::Role::RadioButton
    );
    a4.click();
    harness.run();
    harness.get_by_label("Landscape").click();
    harness.run();
    type_margin(&mut harness, "Top margin", "18");
    assert!(
        harness.state().page_setup_dialog_open(),
        "dialog stays open until applied"
    );

    harness.get_by_label("Apply").click();
    harness.run();
    assert!(
        harness.query_by_label("A4").is_none(),
        "dialog closes after Apply"
    );
    // The file was changed as one undo step; the own default was not.
    assert_eq!(
        load_preferences(&prefs_path).page_setup,
        PageSetup::default()
    );
    let worksheet = harness.state().document().worksheet.clone();
    let setup = PageSetup {
        size: PageSize::A4,
        orientation: PageOrientation::Landscape,
        ..PageSetup::default()
    };
    assert_eq!(worksheet.pages, vec![setup.page(); 2]);
    let millimetre = 72.0 / 25.4;
    let top = worksheet.page_margins.unwrap().top;
    assert!((top - 18.0 * millimetre).abs() < 2.5 * millimetre, "{top}");
    assert!(harness.state().document().dirty);
    let exported = harness
        .state_mut()
        .export_pdf_bytes(PageSelection::AllPages)
        .unwrap();
    let boxes = media_boxes(&exported);
    assert_eq!(boxes.len(), 2);
    assert_a4_landscape_boxes(&boxes);
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Z);
    harness.run();
    let worksheet = &harness.state().document().worksheet;
    assert_eq!(worksheet.pages, vec![mathcrab_document::Page::default(); 2]);
    let margins = worksheet.page_margins.unwrap();
    assert_eq!((margins.top, margins.bottom), (72.0, 72.0));
    assert!((margins.left - 68.4).abs() < 0.01, "{margins:?}");
    assert_eq!(margins.left, margins.right);

    // The PDF follows the worksheet, not the default for new ones.
    assert!(!harness.state_mut().update_page_setup(setup, false));
    let exported = harness
        .state_mut()
        .export_pdf_bytes(PageSelection::AllPages)
        .unwrap();
    assert_eq!(media_boxes(&exported)[0], (612.0, 792.0));

    // "Use for new worksheets too" also stores it as the default.
    harness.get_by_label("Page").click();
    harness.run();
    harness.get_by_label("Page setup…").click();
    harness.run();
    harness.get_by_label("Legal").click();
    harness.run();
    harness.get_by_label("Use for new worksheets too").click();
    harness.run();
    harness.get_by_label("Apply").click();
    harness.run();
    let saved = load_preferences(&prefs_path);
    assert_eq!(saved.page_setup.size, PageSize::Legal);
    assert_eq!(
        harness.state().document().worksheet.pages,
        vec![saved.page_setup.page(); 2]
    );

    // Esc cancels a dialog without applying changes.
    harness.get_by_label("Page setup…").click();
    harness.run();
    harness.get_by_label("A4").click();
    harness.run();
    harness.key_press(egui::Key::Escape);
    harness.run();
    assert!(harness.query_by_label("A4").is_none());
    assert_eq!(load_preferences(&prefs_path).page_setup, saved.page_setup);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn display_dialog_theme_and_reduce_motion_apply_and_persist() {
    let dir = temp_dir("display-prefs");
    let prefs_path = dir.join(PREFERENCES_FILE);
    let prefs = Preferences {
        theme: ThemePreference::Dark,
        reduce_motion: true,
        ..Preferences::default()
    };
    save_preferences(&prefs_path, &prefs).unwrap();
    let app = MathcrabApp::with_paths(
        StartupOptions::default(),
        Some(prefs_path.clone()),
        Some(dir.join("recovery")),
    );
    let mut harness = build_harness(app);
    assert_eq!(harness.ctx.theme(), egui::Theme::Dark);
    assert_eq!(harness.ctx.global_style().animation_time, 0.0);
    assert_eq!(
        harness.ctx.global_style().scroll_animation,
        egui::style::ScrollAnimation::none()
    );

    harness.get_by_label("Page").click();
    harness.run();
    harness.get_by_label("Display…").click();
    harness.run();
    assert!(harness.query_by_label("Display settings").is_some());
    let light = harness.get_by_label("Light");
    assert_eq!(
        light.accesskit_node().role(),
        egui::accesskit::Role::RadioButton
    );
    light.click();
    harness.run();
    let reduce = harness.get_by_label("Reduce motion");
    assert_eq!(
        reduce.accesskit_node().role(),
        egui::accesskit::Role::CheckBox
    );
    assert_eq!(
        reduce.accesskit_node().toggled(),
        Some(egui::accesskit::Toggled::True)
    );
    reduce.click();
    harness.run();
    harness.get_by_label("Apply").click();
    harness.run();

    let saved = load_preferences(&prefs_path);
    assert_eq!(saved.theme, ThemePreference::Light);
    assert!(!saved.reduce_motion);
    assert_eq!(harness.ctx.theme(), egui::Theme::Light);
    assert!(harness.ctx.global_style().animation_time > 0.1);
    assert_ne!(
        harness.ctx.global_style().scroll_animation,
        egui::style::ScrollAnimation::none()
    );

    // Ctrl/Cmd+, opens display preferences; Esc cancels without applying.
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Comma);
    harness.run();
    assert!(harness.query_by_label("Display settings").is_some());
    harness.get_by_label("Dark").click();
    harness.run();
    harness.key_press(egui::Key::Escape);
    harness.run();
    assert!(harness.query_by_label("Dark").is_none());
    assert_eq!(harness.ctx.theme(), egui::Theme::Light);
    assert_eq!(load_preferences(&prefs_path).theme, ThemePreference::Light);

    // Existing toolbar theme cycle still works and persists.
    harness.get_by_label("Theme: light").click();
    harness.run();
    assert_eq!(harness.ctx.theme(), egui::Theme::Dark);
    assert_eq!(load_preferences(&prefs_path).theme, ThemePreference::Dark);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn accessibility_roles_descriptions_focus_order_and_region_keyboard_navigation() {
    let dir = temp_dir("a11y-tree");
    let source = dir.join("sheet.mcrab");
    fs::copy(fixture_path(), &source).unwrap();
    let app = MathcrabApp::with_paths(
        StartupOptions { open: Some(source) },
        Some(dir.join(PREFERENCES_FILE)),
        Some(dir.join("recovery")),
    );
    let mut harness = build_harness(app);

    // Canvas and region nodes expose names, roles, values and descriptions.
    let canvas = harness.get_by_label("Worksheet canvas");
    assert_eq!(
        canvas.accesskit_node().role(),
        egui::accesskit::Role::Canvas
    );
    assert!(
        canvas
            .accesskit_node()
            .description()
            .unwrap()
            .contains("Tab and Shift+Tab")
    );
    assert!(
        canvas
            .accesskit_node()
            .value()
            .unwrap()
            .contains("page 1 of 2")
    );
    let fraction = harness.get_by_label_contains("Math region 1:");
    assert_eq!(
        fraction.accesskit_node().role(),
        egui::accesskit::Role::Button
    );
    assert!(
        fraction
            .accesskit_node()
            .description()
            .unwrap()
            .contains("Math region 1 on page 1")
    );
    assert!(fraction.accesskit_node().value().unwrap().contains("(F/2)"));
    assert!(fraction.accesskit_node().value().unwrap().contains("= 2"));

    // Toolbar controls have shortcut descriptions across Ribbon surfaces.
    {
        let node = harness.get_by_label("Math region");
        let description = node.accesskit_node().description().unwrap_or_default();
        assert!(
            description.contains("Ctrl+Shift+M"),
            "Math region description missing Ctrl+Shift+M: {description}"
        );
    }
    harness.get_by_label("File").click();
    harness.run();
    for (label, description_fragment) in [
        ("Save", "Save the worksheet"),
        ("Export PDF…", "vector PDF"),
    ] {
        let node = harness.get_by_label(label);
        let description = node.accesskit_node().description().unwrap_or_default();
        assert!(
            description.contains(description_fragment),
            "{label} description missing {description_fragment}: {description}"
        );
    }
    harness.get_by_label("Page").click();
    harness.run();
    for (label, description_fragment) in [
        ("Page setup…", "Page size"),
        ("Display…", "reduce-motion"),
        ("New page", "after the current one"),
    ] {
        let node = harness.get_by_label(label);
        let description = node.accesskit_node().description().unwrap_or_default();
        assert!(
            description.contains(description_fragment),
            "{label} description missing {description_fragment}: {description}"
        );
    }
    harness.get_by_label("Math").click();
    harness.run();

    // Deterministic Tab focus order traverses the Ribbon controls cleanly.
    harness.get_by_label("File").focus();
    harness.run();
    assert!(harness.get_by_label("File").is_focused());
    harness.key_press(egui::Key::Tab);
    harness.run();
    assert!(harness.get_by_label("Edit").is_focused());
    for label in ["Insert", "Math", "Text", "Results", "Calculate", "Page"] {
        harness.key_press(egui::Key::Tab);
        harness.run();
        assert!(
            harness.get_by_label(label).is_focused(),
            "expected focus on Ribbon tab {label}"
        );
    }

    // Focusing a region via keyboard/accessibility selects it and shows the
    // editor role while editing; arrow keys are locked to region movement.
    harness.get_by_label_contains("Math region 1:").focus();
    harness.run();
    assert_eq!(harness.state().view_model().selected_region, Some(1));
    let focused_fraction = harness.get_by_label_contains("Math region 1:");
    assert!(focused_fraction.is_focused());
    assert!(
        focused_fraction
            .accesskit_node()
            .description()
            .unwrap()
            .contains("selected")
    );
    let before = harness.state().document().worksheet.region(1).unwrap().pos;
    harness.key_press(egui::Key::ArrowRight);
    harness.run();
    let after = harness.state().document().worksheet.region(1).unwrap().pos;
    assert!((after.x - before.x - 10.0).abs() < 1e-3);
    assert!((after.y - before.y).abs() < 1e-3);
    assert!(
        harness.get_by_label_contains("Math region 1:").is_focused(),
        "region keeps focus while arrow-moving"
    );
    harness.key_press_modifiers(egui::Modifiers::SHIFT, egui::Key::ArrowDown);
    harness.run();
    assert!(
        harness
            .state()
            .document()
            .worksheet
            .region_size(1)
            .is_some()
    );

    harness.key_press(egui::Key::Enter);
    harness.run();
    assert_eq!(harness.state().editing_region(), Some(1));
    let editor = harness.get_by_label_contains("Math region 1:");
    assert_eq!(
        editor.accesskit_node().role(),
        egui::accesskit::Role::MultilineTextInput
    );
    assert!(editor.is_focused());
    assert!(editor.accesskit_node().value().unwrap().contains("(F/2)"));
    harness.key_press(egui::Key::Escape);
    harness.run();
    assert_eq!(harness.state().editing_region(), None);
    assert_eq!(
        harness
            .get_by_label_contains("Math region 1:")
            .accesskit_node()
            .role(),
        egui::accesskit::Role::Button
    );

    // Tab moves focus to the next region node and selects it; Delete removes
    // it and undo restores it.
    assert!(harness.get_by_label_contains("Math region 1:").is_focused());
    harness.key_press(egui::Key::Tab);
    harness.run();
    assert_eq!(harness.state().view_model().selected_region, Some(2));
    assert!(harness.get_by_label_contains("Math region 2:").is_focused());
    harness.key_press(egui::Key::Delete);
    harness.run();
    assert_eq!(harness.state().sheet().regions.len(), 7);
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Z);
    harness.run();
    assert_eq!(harness.state().sheet().regions.len(), 8);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn system_theme_preference_follows_os_theme_changes() {
    let dir = temp_dir("system-theme");
    let prefs_path = dir.join(PREFERENCES_FILE);
    let prefs = Preferences {
        theme: ThemePreference::System,
        reduce_motion: true,
        ..Preferences::default()
    };
    save_preferences(&prefs_path, &prefs).unwrap();
    let app = MathcrabApp::with_paths(
        StartupOptions::default(),
        Some(prefs_path.clone()),
        Some(dir.join("recovery")),
    );
    let mut harness = build_harness(app);
    assert_eq!(
        harness.ctx.options(|options| options.theme_preference),
        egui::ThemePreference::System
    );

    harness.input_mut().system_theme = Some(egui::Theme::Light);
    harness.run();
    assert_eq!(harness.ctx.theme(), egui::Theme::Light);
    harness.input_mut().system_theme = Some(egui::Theme::Dark);
    harness.run();
    assert_eq!(harness.ctx.theme(), egui::Theme::Dark);

    // Display dialog can switch back to System and persists it.
    harness.get_by_label("Page").click();
    harness.run();
    harness.get_by_label("Display…").click();
    harness.run();
    harness.get_by_label("System").click();
    harness.run();
    harness.get_by_label("Apply").click();
    harness.run();
    assert_eq!(load_preferences(&prefs_path).theme, ThemePreference::System);
    assert_eq!(
        harness.ctx.options(|options| options.theme_preference),
        egui::ThemePreference::System
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn keyboard_only_walkthrough_creates_edits_moves_resizes_pages_saves_and_exports() {
    let dir = temp_dir("keyboard-walkthrough");
    let setup = a4_landscape_setup();
    let prefs_path = dir.join(PREFERENCES_FILE);
    let prefs = Preferences {
        theme: ThemePreference::Light,
        reduce_motion: true,
        page_setup: setup,
        ..Preferences::default()
    };
    save_preferences(&prefs_path, &prefs).unwrap();

    let source = dir.join("walkthrough.mcrab");
    let mut worksheet = Worksheet::new("Keyboard walkthrough");
    worksheet.pages = vec![setup.page()];
    fs::write(&source, to_mcrab_string(&worksheet).unwrap()).unwrap();

    let app = MathcrabApp::with_paths(
        StartupOptions {
            open: Some(source.clone()),
        },
        Some(prefs_path),
        Some(dir.join("recovery")),
    );
    let mut harness = build_harness(app);

    // Focus the Math region toolbar control with the keyboard and activate it.
    harness.get_by_label("Math region").focus();
    harness.run();
    assert!(harness.get_by_label("Math region").is_focused());
    harness.key_press(egui::Key::Enter);
    harness.run();
    assert_eq!(harness.state().placement_tool(), Some(RegionTool::Math));

    // Enter confirms placement from the keyboard and begins editing.
    harness.key_press(egui::Key::Enter);
    harness.run();
    assert_eq!(harness.state().placement_tool(), None);
    assert_eq!(harness.state().sheet().regions.len(), 1);
    assert_eq!(harness.state().editing_region(), Some(0));
    assert_eq!(harness.state().view_model().selected_region, Some(0));

    harness.event(egui::Event::Text("2 + 3 =".into()));
    harness.run();
    assert_eq!(harness.state().editor().active_source(), Some("2 + 3 ="));
    assert_eq!(
        outcome_for(harness.state(), 0),
        Some(mathcrab_app::domain::EvalOutcome::Value("5".into()))
    );
    harness.key_press(egui::Key::Escape);
    harness.run();
    assert_eq!(harness.state().editing_region(), None);

    // Arrow move and Shift+Arrow resize work from region keyboard focus.
    let pos0 = harness.state().document().worksheet.region(0).unwrap().pos;
    harness.key_press(egui::Key::ArrowRight);
    harness.run();
    let pos1 = harness.state().document().worksheet.region(0).unwrap().pos;
    assert!((pos1.x - (pos0.x + 10.0)).abs() < 1e-3);
    harness.key_press_modifiers(egui::Modifiers::SHIFT, egui::Key::ArrowDown);
    harness.run();
    assert!(
        harness
            .state()
            .document()
            .worksheet
            .region_size(0)
            .is_some()
    );

    // Duplicate, delete and undo via keyboard keep exactly one region.
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::D);
    harness.run();
    assert_eq!(harness.state().sheet().regions.len(), 2);
    harness.key_press(egui::Key::Delete);
    harness.run();
    assert_eq!(harness.state().sheet().regions.len(), 1);
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Z);
    harness.run();
    assert_eq!(harness.state().sheet().regions.len(), 2);
    harness.key_press(egui::Key::Delete);
    harness.run();
    assert_eq!(harness.state().sheet().regions.len(), 1);

    // Add a page through the focused Document-tab toolbar button.
    harness.get_by_label("Page").click();
    harness.run();
    harness.get_by_label("New page").focus();
    harness.run();
    assert!(harness.get_by_label("New page").is_focused());
    harness.key_press(egui::Key::Enter);
    harness.run();
    assert_eq!(harness.state().page_count(), 2);
    assert_eq!(harness.state().current_page(), 1);
    assert_eq!(
        harness.state().document().worksheet.pages[1],
        setup.page(),
        "new page uses configured setup"
    );

    // PageUp/PageDown work from the keyboard regardless of toolbar focus.
    harness.key_press(egui::Key::PageUp);
    harness.run();
    assert_eq!(harness.state().current_page(), 0);
    harness.key_press(egui::Key::PageDown);
    harness.run();
    assert_eq!(harness.state().current_page(), 1);
    harness.key_press(egui::Key::PageUp);
    harness.run();
    assert_eq!(harness.state().current_page(), 0);

    // Save and export through global keyboard shortcuts only.
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::S);
    harness.run();
    assert!(harness.state().status_error().is_none());
    assert!(!harness.state().document().dirty);
    let saved = read_mcrab_path(&source).expect("keyboard-saved worksheet");
    assert_eq!(saved.pages.len(), 2);
    assert_eq!(saved.pages[0], setup.page());
    assert_eq!(saved.pages[1], setup.page());
    assert_eq!(saved.regions().len(), 1);

    let output = dir.join("walkthrough.pdf");
    harness
        .state_mut()
        .set_export_path_override(Some(output.clone()));
    harness.key_press_modifiers(
        egui::Modifiers {
            alt: true,
            ..egui::Modifiers::COMMAND
        },
        egui::Key::E,
    );
    harness.run();
    assert!(harness.state().status_error().is_none());
    assert!(
        harness
            .state()
            .status_notice()
            .is_some_and(|notice| notice.contains("Exported 2 page(s)"))
    );
    let bytes = fs::read(&output).expect("keyboard-exported PDF");
    assert!(bytes.starts_with(b"%PDF-"));
    let boxes = media_boxes(&bytes);
    assert_eq!(boxes.len(), 2);
    assert_a4_landscape_boxes(&boxes);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn status_errors_recovery_shortcuts_dialog_are_accessible() {
    let dir = temp_dir("status-recovery");
    let error_app = MathcrabApp::with_preferences_path(
        StartupOptions {
            open: Some(PathBuf::from("/nonexistent/mathcrab-missing.mcrab")),
        },
        None,
    );
    let mut harness = build_harness(error_app);
    let banner = harness.get_by_label_contains("Error: Failed to open");
    assert_eq!(
        banner.accesskit_node().live(),
        egui::accesskit::Live::Assertive
    );
    assert!(
        banner
            .accesskit_node()
            .description()
            .unwrap()
            .contains("Error notification")
    );
    let dismiss = harness.get_by_label("Dismiss");
    assert!(
        dismiss
            .accesskit_node()
            .description()
            .unwrap()
            .contains("Dismiss")
    );
    dismiss.click();
    harness.run();
    assert!(harness.state().status_error().is_none());

    // F1 opens the discoverable shortcuts dialog, Esc closes it.
    harness.key_press(egui::Key::F1);
    harness.run();
    assert!(harness.query_by_label("Keyboard shortcuts").is_some());
    assert!(
        harness
            .query_by_label_contains("Page setup: Ctrl+Shift+P")
            .is_some()
    );
    harness.key_press(egui::Key::Escape);
    harness.run();
    assert!(harness.query_by_label("Keyboard shortcuts").is_none());

    // Recovery banner buttons and status live region are exposed.
    let recovery = dir.join("recovery");
    let mut worksheet = Worksheet::new("Recovered");
    worksheet.add(
        mathcrab_document::Position { x: 48.0, y: 64.0 },
        mathcrab_document::RegionKind::Text("recovered text".into()),
    );
    let snapshot = write_recovery_snapshot_at(&recovery, &worksheet, None, 1_700_000_123).unwrap();
    let recovered_app = MathcrabApp::with_paths(
        StartupOptions::default(),
        Some(dir.join(PREFERENCES_FILE)),
        Some(recovery),
    );
    let mut harness = build_harness(recovered_app);
    let banner = harness.get_by_label_contains("Unsaved recovery snapshot:");
    let banner_text = banner
        .accesskit_node()
        .value()
        .or_else(|| banner.accesskit_node().label())
        .unwrap_or_default();
    assert!(banner_text.contains("Untitled"), "banner: {banner_text}");
    let restore = harness.get_by_label("Restore snapshot");
    assert!(
        restore
            .accesskit_node()
            .description()
            .unwrap()
            .contains("Recover")
    );
    let discard = harness.get_by_label("Discard snapshot");
    assert!(
        discard
            .accesskit_node()
            .description()
            .unwrap()
            .contains("Delete")
    );
    restore.click();
    // Two frames, long before the next autosave writes a new snapshot.
    harness.step();
    harness.step();
    assert!(harness.state().pending_recovery().is_empty());
    assert!(!Path::new(&snapshot.snapshot_path).exists());
    assert!(harness.state().document().dirty);
    harness.run();
    let mut summary = harness.query_all_by_label_contains("block");
    let polite = egui::accesskit::Live::Polite;
    assert!(summary.any(|node| node.accesskit_node().live() == polite));
    drop(summary);

    let _ = fs::remove_dir_all(&dir);
}
