//! Headless `egui_kittest` tests for the M2 math editor workflow.

use std::path::PathBuf;

use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use mathcrab_app::app::MathcrabApp;
use mathcrab_app::domain::{EvalOutcome, RegionDisplayKind};
use mathcrab_app::editor::{Selection, Template};
use mathcrab_app::session::ParseState;
use mathcrab_app::startup::StartupOptions;

fn sample_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("sample.mcrab")
}

fn build_harness(app: MathcrabApp) -> Harness<'static, MathcrabApp> {
    let mut harness = Harness::builder()
        .with_size(egui::vec2(1100.0, 850.0))
        .with_pixels_per_point(2.0)
        .with_max_steps(12)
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

fn app_with_sample() -> MathcrabApp {
    let app = MathcrabApp::with_preferences_path(
        StartupOptions {
            open: Some(sample_path()),
        },
        None,
    );
    assert!(app.status_error().is_none(), "fixture should load");
    app
}

fn select_and_edit(harness: &mut Harness<'static, MathcrabApp>, region_label: &str) {
    harness.get_by_label_contains(region_label).click();
    harness.run();
    harness.key_press(egui::Key::Enter);
    harness.run();
    assert!(harness.state().editing_region().is_some());
}

fn math_region<'a>(harness: &'a Harness<'static, MathcrabApp>, id: u64) -> &'a RegionDisplayKind {
    &harness
        .state()
        .sheet()
        .regions
        .iter()
        .find(|region| region.id == id)
        .expect("region exists")
        .kind
}

#[test]
fn edits_math_region_with_live_result_undo_redo_and_escape() {
    let mut harness = build_harness(app_with_sample());
    select_and_edit(&mut harness, "Math region 1:");
    assert_eq!(harness.state().editing_region(), Some(1));
    assert_eq!(harness.state().editor().active_source(), Some("(F/2)"));
    let RegionDisplayKind::Math { editing, .. } = math_region(&harness, 1) else {
        panic!("expected math region");
    };
    assert!(*editing);

    let accessible = harness.get_by_label_contains("Math region 1:");
    assert!(
        accessible
            .accesskit_node()
            .label()
            .unwrap()
            .contains("(F/2)")
    );
    assert!(
        accessible
            .accesskit_node()
            .value()
            .unwrap_or_default()
            .contains("(F/2)")
    );

    // Select all, replace with a valid expression that evaluates live.
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    harness.run();
    assert_eq!(
        harness.state().editor().active_selection(),
        Some(Selection::range(0, 5))
    );
    harness.event(egui::Event::Text("F/4".into()));
    harness.run();
    assert_eq!(harness.state().editor().active_source(), Some("F/4"));
    let RegionDisplayKind::Math {
        layout,
        outcome,
        parse_error,
        ..
    } = math_region(&harness, 1)
    else {
        panic!("expected math region");
    };
    assert!(parse_error.is_none());
    assert_eq!(outcome, &Some(EvalOutcome::Value("1".into())));
    assert!(
        matches!(layout.body, mathcrab_render::LayoutBox::Fraction(_)),
        "structured fraction layout should update live"
    );
    let label = harness
        .get_by_label_contains("Math region 1:")
        .accesskit_node()
        .label()
        .unwrap()
        .to_string();
    assert!(label.contains("F/4"));
    assert!(label.contains("= 1"));
    assert!(harness.state().document().dirty);

    // Undo restores source, selection before the edit, and result.
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Z);
    harness.run();
    assert_eq!(harness.state().editor().active_source(), Some("(F/2)"));
    assert_eq!(
        harness.state().editor().active_selection(),
        Some(Selection::range(0, 5))
    );
    let RegionDisplayKind::Math { outcome, .. } = math_region(&harness, 1) else {
        panic!("expected math region");
    };
    assert_eq!(outcome, &Some(EvalOutcome::Value("2".into())));

    // Redo restores the edit and its caret selection.
    let redo_mods = egui::Modifiers {
        shift: true,
        ..egui::Modifiers::COMMAND
    };
    harness.key_press_modifiers(redo_mods, egui::Key::Z);
    harness.run();
    assert_eq!(harness.state().editor().active_source(), Some("F/4"));
    assert_eq!(
        harness.state().editor().active_selection(),
        Some(Selection::caret(3))
    );
    let RegionDisplayKind::Math { outcome, .. } = math_region(&harness, 1) else {
        panic!("expected math region");
    };
    assert_eq!(outcome, &Some(EvalOutcome::Value("1".into())));

    // Ctrl+Y also redoes after another undo.
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Z);
    harness.run();
    assert_eq!(harness.state().editor().active_source(), Some("(F/2)"));
    harness.key_press_modifiers(egui::Modifiers::CTRL, egui::Key::Y);
    harness.run();
    assert_eq!(harness.state().editor().active_source(), Some("F/4"));

    // Escape leaves edit mode while preserving the edited source/result.
    harness.key_press(egui::Key::Escape);
    harness.run();
    assert_eq!(harness.state().editing_region(), None);
    let RegionDisplayKind::Math {
        editing, source, ..
    } = math_region(&harness, 1)
    else {
        panic!("expected math region");
    };
    assert!(!*editing);
    assert_eq!(source, "F/4");
    // F2 starts editing the selected math region again.
    harness.key_press(egui::Key::F2);
    harness.run();
    assert_eq!(harness.state().editing_region(), Some(1));
    harness.key_press(egui::Key::Escape);
    harness.run();
    assert_eq!(harness.state().editing_region(), None);
    // M1 selection and zoom shortcuts stay intact.
    assert_eq!(harness.state().view_model().selected_region, Some(1));
    let zoom_before = harness.state().view_model().view.zoom();
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Plus);
    harness.run();
    assert!(harness.state().view_model().view.zoom() > zoom_before);
}

#[test]
fn pointer_clicks_map_through_fraction_layout_to_source_spans() {
    use mathcrab_app::domain::MATH_FONT_SIZE;
    use mathcrab_app::layout_map::MathGeometry;
    use mathcrab_render::LayoutStyle;

    let mut harness = build_harness(app_with_sample());
    select_and_edit(&mut harness, "Math region 1:");
    assert_eq!(harness.state().editor().active_source(), Some("(F/2)"));
    let zoom = harness.state().view_model().view.zoom();
    let region_rect = harness.get_by_label_contains("Math region 1:").rect();
    let content_origin = egui::pos2(
        region_rect.min.x + mathcrab_app::domain::REGION_PADDING * zoom,
        region_rect.min.y + mathcrab_app::domain::REGION_PADDING * zoom,
    );
    let RegionDisplayKind::Math { source, layout, .. } = math_region(&harness, 1) else {
        panic!("expected math region");
    };
    let style = LayoutStyle::new(MATH_FONT_SIZE);
    let geometry = MathGeometry::from_math_layout(source, layout, &style);
    assert_eq!(geometry.spans.len(), 2);
    assert_eq!(geometry.spans[0].source, 1..2, "numerator F");
    assert_eq!(geometry.spans[1].source, 3..4, "denominator 2");

    let click_span = |harness: &mut Harness<'static, MathcrabApp>, span_index: usize| {
        let rect = geometry.spans[span_index].rect();
        let point = egui::pos2(
            content_origin.x + (rect.x + 0.1) * zoom,
            content_origin.y + (rect.y + rect.height / 2.0) * zoom,
        );
        harness.hover_at(point);
        harness.step();
        harness.drag_at(point);
        harness.step();
        harness.drop_at(point);
        harness.run();
    };

    click_span(&mut harness, 0);
    assert_eq!(
        harness.state().editor().active_selection(),
        Some(Selection::caret(1)),
        "clicking the rendered numerator places the caret in its source range"
    );
    click_span(&mut harness, 1);
    assert_eq!(
        harness.state().editor().active_selection(),
        Some(Selection::caret(3)),
        "clicking the rendered denominator places the caret in its source range"
    );
}

#[test]
fn invalid_syntax_reports_parse_error_stale_result_and_recovers() {
    let mut harness = build_harness(app_with_sample());
    select_and_edit(&mut harness, "Math region 1:");
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    harness.run();
    harness.event(egui::Event::Text("1 +".into()));
    harness.run();

    assert_eq!(harness.state().editor().active_source(), Some("1 +"));
    assert!(matches!(
        harness.state().editor().active_parse_state(),
        Some(ParseState::Invalid(_))
    ));
    let RegionDisplayKind::Math {
        parse_error,
        outcome,
        ..
    } = math_region(&harness, 1)
    else {
        panic!("expected math region");
    };
    let diagnostic = parse_error.as_ref().expect("inline parse diagnostic");
    assert!(diagnostic.char_pos >= 3);
    assert!(!diagnostic.message.is_empty());
    assert!(
        outcome.as_ref().is_some_and(EvalOutcome::is_stale),
        "previous result should be marked stale"
    );
    let label = harness
        .get_by_label_contains("Math region 1:")
        .accesskit_node()
        .label()
        .unwrap()
        .to_string();
    assert!(label.contains("parse error"));
    assert!(label.contains("stale: 2"));

    // Complete the expression to recover live evaluation.
    harness.event(egui::Event::Text(" 1".into()));
    harness.run();
    assert_eq!(harness.state().editor().active_source(), Some("1 + 1"));
    let RegionDisplayKind::Math {
        parse_error,
        outcome,
        ..
    } = math_region(&harness, 1)
    else {
        panic!("expected math region");
    };
    assert!(parse_error.is_none());
    assert_eq!(outcome, &Some(EvalOutcome::Value("2".into())));

    // Keyboard navigation and Shift selection.
    harness.key_press(egui::Key::Home);
    harness.run();
    assert_eq!(
        harness.state().editor().active_selection(),
        Some(Selection::caret(0))
    );
    harness.key_press(egui::Key::ArrowRight);
    harness.run();
    harness.key_press(egui::Key::ArrowRight);
    harness.run();
    assert_eq!(
        harness.state().editor().active_selection(),
        Some(Selection::caret(2))
    );
    harness.key_press_modifiers(egui::Modifiers::SHIFT, egui::Key::ArrowRight);
    harness.run();
    assert_eq!(
        harness.state().editor().active_selection(),
        Some(Selection::range(2, 3))
    );
    // Backspace deletes the selection and undo restores caret/selection.
    harness.key_press(egui::Key::Backspace);
    harness.run();
    assert_eq!(harness.state().editor().active_source(), Some("1  1"));
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Z);
    harness.run();
    assert_eq!(harness.state().editor().active_source(), Some("1 + 1"));
    assert_eq!(
        harness.state().editor().active_selection(),
        Some(Selection::range(2, 3))
    );
    // End collapses the selection to its end first, then End goes to line end.
    harness.key_press(egui::Key::End);
    harness.run();
    assert_eq!(
        harness.state().editor().active_selection(),
        Some(Selection::caret(3))
    );
    harness.key_press(egui::Key::End);
    harness.run();
    assert_eq!(
        harness.state().editor().active_selection(),
        Some(Selection::caret(5))
    );
    harness.key_press(egui::Key::Enter);
    harness.run();
    assert_eq!(harness.state().editor().active_source(), Some("1 + 1\n"));
    assert!(
        harness
            .state()
            .editor()
            .active_parse_state()
            .is_some_and(ParseState::is_valid)
    );
}

#[test]
fn ime_preedit_commit_template_clipboard_and_text_regions_are_safe() {
    let mut harness = build_harness(app_with_sample());

    // M4: text regions are editable as plain multiline text.
    harness.get_by_label_contains("Text region 5:").click();
    harness.run();
    assert_eq!(harness.state().view_model().selected_region, Some(5));
    harness.key_press(egui::Key::Enter);
    harness.run();
    assert_eq!(harness.state().editing_region(), Some(5));
    assert_eq!(
        harness.state().editor().active_source(),
        Some("Synthetic Mathcrab worksheet\nSecond line of notes")
    );
    harness.key_press(egui::Key::Escape);
    harness.run();
    assert_eq!(harness.state().editing_region(), None);

    // Template button inserts one transaction around selection and parses live.
    select_and_edit(&mut harness, "Math region 4:");
    assert_eq!(harness.state().editor().active_source(), Some("(x^2)"));
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    harness.run();
    harness.get_by_label_contains("Sqrt").click();
    harness.run();
    assert_eq!(
        harness.state().editor().active_source(),
        Some("sqrt((x^2))")
    );
    let RegionDisplayKind::Math { outcome, .. } = math_region(&harness, 4) else {
        panic!("expected math region");
    };
    assert_eq!(outcome, &Some(EvalOutcome::Value("3".into())));
    assert_eq!(harness.state().editor().undo_len(), 1);
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Z);
    harness.run();
    assert_eq!(harness.state().editor().active_source(), Some("(x^2)"));
    let RegionDisplayKind::Math { outcome, .. } = math_region(&harness, 4) else {
        panic!("expected math region");
    };
    assert_eq!(outcome, &Some(EvalOutcome::Value("9".into())));

    // Also verify the keyboard template shortcut (Alt+1 fraction).
    harness.key_press_modifiers(egui::Modifiers::ALT, egui::Key::Num1);
    harness.run();
    assert_eq!(harness.state().editor().active_source(), Some("((x^2))/()"));
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Z);
    harness.run();
    assert_eq!(harness.state().editor().active_source(), Some("(x^2)"));

    // IME preedit does not mutate source; commit is UTF-8 safe and one edit.
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    harness.run();
    let source_before = harness
        .state()
        .editor()
        .active_source()
        .unwrap()
        .to_string();
    harness.event(egui::Event::Ime(egui::ImeEvent::Preedit {
        text: "にほ".into(),
        active_range_chars: None,
    }));
    harness.run();
    assert_eq!(harness.state().editor().ime_preedit(), "にほ");
    assert_eq!(
        harness.state().editor().active_source(),
        Some(source_before.as_str())
    );
    harness.event(egui::Event::Ime(egui::ImeEvent::Commit("日本".into())));
    harness.run();
    assert_eq!(harness.state().editor().ime_preedit(), "");
    assert_eq!(harness.state().editor().active_source(), Some("日本"));
    assert!(matches!(
        harness.state().editor().active_parse_state(),
        Some(ParseState::Valid(_))
    ));

    // Copy emits a plain-text clipboard command; paste replaces with UTF-8 text.
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    harness.run();
    harness.event(egui::Event::Copy);
    harness.step();
    let copied = harness
        .output()
        .platform_output
        .commands
        .iter()
        .any(|command| {
            matches!(
                command,
                egui::OutputCommand::CopyText(text) if text == "日本"
            )
        });
    assert!(copied, "copy command should carry selected linear source");

    harness.event(egui::Event::Paste("2 + 3".into()));
    harness.run();
    assert_eq!(harness.state().editor().active_source(), Some("2 + 3"));
    let RegionDisplayKind::Math { outcome, .. } = math_region(&harness, 4) else {
        panic!("expected math region");
    };
    assert_eq!(outcome, &Some(EvalOutcome::Value("5".into())));

    // Cut copies and removes the selection; undo restores it.
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    harness.run();
    harness.event(egui::Event::Cut);
    harness.step();
    let cut_copied = harness
        .output()
        .platform_output
        .commands
        .iter()
        .any(|command| {
            matches!(
                command,
                egui::OutputCommand::CopyText(text) if text == "2 + 3"
            )
        });
    assert!(cut_copied, "cut should copy before deleting");
    harness.run();
    assert_eq!(harness.state().editor().active_source(), Some(""));
    assert!(matches!(
        harness.state().editor().active_parse_state(),
        Some(ParseState::Empty)
    ));
    let RegionDisplayKind::Math {
        parse_error,
        outcome,
        ..
    } = math_region(&harness, 4)
    else {
        panic!("expected math region");
    };
    assert!(parse_error.is_none(), "empty math region is not an error");
    assert!(outcome.is_none());
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Z);
    harness.run();
    assert_eq!(harness.state().editor().active_source(), Some("2 + 3"));
    let RegionDisplayKind::Math { outcome, .. } = math_region(&harness, 4) else {
        panic!("expected math region");
    };
    assert_eq!(outcome, &Some(EvalOutcome::Value("5".into())));

    // Keep Template import exercised via the public API type as well.
    assert_eq!(Template::ALL.len(), 4);
}
