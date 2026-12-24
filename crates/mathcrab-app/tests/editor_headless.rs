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
    // Clicking math edits it; Escape keeps it selected for keyboard entry.
    harness.key_press(egui::Key::Escape);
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
    harness.event(egui::Event::Text("F/4 =".into()));
    harness.run();
    assert_eq!(harness.state().editor().active_source(), Some("F / 4 ="));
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
    let mathcrab_render::LayoutBox::Row(row) = &layout.body else {
        panic!("the result follows the fraction: {:?}", layout.body);
    };
    assert!(
        matches!(row.children[0], mathcrab_render::LayoutBox::Fraction(_)),
        "structured fraction layout should update live"
    );
    let label = harness
        .get_by_label_contains("Math region 1:")
        .accesskit_node()
        .label()
        .unwrap()
        .to_string();
    assert!(label.contains("F / 4 ="));
    assert!(label.contains("= 1"));
    assert!(harness.state().document().dirty);

    // Undo steps back through the structural edit and restores the previous expression.
    while harness.state().editor().active_source() != Some("(F/2)") {
        harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Z);
        harness.run();
    }
    assert_eq!(harness.state().editor().active_source(), Some("(F/2)"));
    let RegionDisplayKind::Math { outcome, .. } = math_region(&harness, 1) else {
        panic!("expected math region");
    };
    assert_eq!(outcome, &Some(EvalOutcome::Value("2".into())));

    // Redo restores the edit (Ctrl+Y; Ctrl+Shift+Z inserts ∞ in math edit).
    let redo_mods = egui::Modifiers::COMMAND;
    while harness.state().editor().active_source() != Some("F / 4 =") {
        harness.key_press_modifiers(redo_mods, egui::Key::Y);
        harness.run();
    }
    assert_eq!(harness.state().editor().active_source(), Some("F / 4 ="));
    let RegionDisplayKind::Math { outcome, .. } = math_region(&harness, 1) else {
        panic!("expected math region");
    };
    assert_eq!(outcome, &Some(EvalOutcome::Value("1".into())));

    // Ctrl+Y also redoes after another undo.
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Z);
    harness.run();
    let undone_source = harness
        .state()
        .editor()
        .active_source()
        .unwrap()
        .to_string();
    assert_ne!(undone_source, "F / 4 =");
    harness.key_press_modifiers(egui::Modifiers::CTRL, egui::Key::Y);
    harness.run();
    assert_eq!(harness.state().editor().active_source(), Some("F / 4 ="));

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
    assert_eq!(source, "F / 4 =");
    // Enter starts editing the selected math region again.
    harness.key_press(egui::Key::Enter);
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
    use mathcrab_app::struct_editor::PathStep;

    let mut harness = build_harness(app_with_sample());
    select_and_edit(&mut harness, "Math region 1:");
    assert_eq!(harness.state().editor().active_source(), Some("(F/2)"));
    let region_rect = harness.get_by_label_contains("Math region 1:").rect();

    // Click near the upper half (numerator F) and lower half (denominator 2)
    // of the unified 2D fraction layout.
    let click_at = |harness: &mut Harness<'static, MathcrabApp>, point: egui::Pos2| {
        harness.hover_at(point);
        harness.step();
        harness.drag_at(point);
        harness.step();
        harness.drop_at(point);
        harness.run();
    };

    let num_point = egui::pos2(
        region_rect.min.x + region_rect.width() * 0.15,
        region_rect.min.y + region_rect.height() * 0.25,
    );
    click_at(&mut harness, num_point);
    assert!(
        harness
            .state()
            .struct_editor()
            .expect("active struct editor")
            .cursor()
            .path
            .0
            .contains(&PathStep::FractionNum),
        "clicking the rendered numerator places the structural cursor in FractionNum"
    );

    let den_point = egui::pos2(
        region_rect.min.x + region_rect.width() * 0.15,
        region_rect.min.y + region_rect.height() * 0.78,
    );
    click_at(&mut harness, den_point);
    assert!(
        harness
            .state()
            .struct_editor()
            .expect("active struct editor")
            .cursor()
            .path
            .0
            .contains(&PathStep::FractionDen),
        "clicking the rendered denominator places the structural cursor in FractionDen"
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

    assert_eq!(harness.state().editor().active_source(), Some("1 + ▯"));
    assert!(
        harness
            .state()
            .struct_editor()
            .is_some_and(|se| se.has_placeholders())
    );
    // Incomplete structural expressions keep their placeholder tree without a
    // raw parse-error diagnostic or a stale fallback result.
    let RegionDisplayKind::Math {
        parse_error,
        outcome,
        ..
    } = math_region(&harness, 1)
    else {
        panic!("expected math region");
    };
    assert!(parse_error.is_none());
    assert!(outcome.is_none());

    // Complete the expression to recover live evaluation.
    harness.event(egui::Event::Text(" 1 =".into()));
    harness.run();
    assert_eq!(harness.state().editor().active_source(), Some("1 + 1 ="));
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

    // Structural Space expands selection, Backspace removes selected node, Undo restores it.
    harness.key_press(egui::Key::ArrowLeft);
    harness.run();
    harness.key_press(egui::Key::Space);
    harness.run();
    assert!(
        harness
            .state()
            .struct_editor()
            .is_some_and(|se| se.cursor().has_selection())
    );
    harness.key_press(egui::Key::Backspace);
    harness.run();
    assert_ne!(harness.state().editor().active_source(), Some("1 + 1 ="));
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Z);
    harness.run();
    assert_eq!(harness.state().editor().active_source(), Some("1 + 1 ="));

    // Enter commits math editing and places an insertion point directly below
    // (never inserts `\n` into a math expression).
    harness.key_press(egui::Key::Enter);
    harness.run();
    assert_eq!(harness.state().editing_region(), None);
    assert!(harness.state().insertion_point().is_some());
    assert_eq!(harness.state().editor().region_source(1), Some("1 + 1 ="));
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

    // Operators palette button wraps selection in a 2D sqrt radical and evaluates live.
    select_and_edit(&mut harness, "Math region 4:");
    assert_eq!(harness.state().editor().active_source(), Some("(x^2)"));
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    harness.run();
    harness.get_by_label("Math").click();
    harness.run();
    harness.get_by_label("Operators").click();
    harness.run();
    harness.get_by_label("Square root").click();
    harness.run();
    assert_eq!(
        harness.state().editor().active_source(),
        Some("sqrt(x^2) =")
    );
    let RegionDisplayKind::Math { outcome, .. } = math_region(&harness, 4) else {
        panic!("expected math region");
    };
    assert_eq!(outcome, &Some(EvalOutcome::Value("3".into())));
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Z);
    harness.run();
    assert_eq!(harness.state().editor().active_source(), Some("x^2 ="));
    let RegionDisplayKind::Math { outcome, .. } = math_region(&harness, 4) else {
        panic!("expected math region");
    };
    assert_eq!(outcome, &Some(EvalOutcome::Value("9".into())));

    // Also verify the keyboard template shortcut (Alt+1 fraction) produces a
    // clean structural fraction with placeholder denominator (never `()/()`).
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    harness.run();
    harness.key_press_modifiers(egui::Modifiers::ALT, egui::Key::Num1);
    harness.run();
    assert_eq!(harness.state().editor().active_source(), Some("x^2 / ▯ ="));
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Z);
    harness.run();
    assert_eq!(harness.state().editor().active_source(), Some("x^2 ="));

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

    harness.event(egui::Event::Paste("2 + 3 =".into()));
    harness.run();
    assert_eq!(harness.state().editor().active_source(), Some("2 + 3 ="));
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
                egui::OutputCommand::CopyText(text) if text == "2 + 3 ="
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
    assert_eq!(harness.state().editor().active_source(), Some("2 + 3 ="));
    let RegionDisplayKind::Math { outcome, .. } = math_region(&harness, 4) else {
        panic!("expected math region");
    };
    assert_eq!(outcome, &Some(EvalOutcome::Value("5".into())));

    // Keep Template import exercised via the public API type as well.
    assert_eq!(Template::ALL.len(), 4);
}

#[test]
fn invalid_apostrophe_preserves_math_source_on_reopen_and_history() {
    let mut harness = build_harness(app_with_sample());
    select_and_edit(&mut harness, "Math region 1:");
    assert_eq!(harness.state().editing_region(), Some(1));

    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    harness.run();
    harness.event(egui::Event::Text("u := 1/2 + 3".into()));
    harness.run();
    let valid_source = harness
        .state()
        .editor()
        .active_source()
        .expect("valid math source")
        .to_string();
    assert!(valid_source.contains("u :="), "{valid_source}");
    assert!(matches!(
        harness.state().editor().active_parse_state(),
        Some(mathcrab_app::session::ParseState::Valid(_))
    ));

    // A trailing apostrophe is rejected by the parser but must stay stored
    // alongside the last valid expression.
    harness.event(egui::Event::Text("'".into()));
    harness.run();
    let invalid_source = harness
        .state()
        .editor()
        .active_source()
        .expect("invalid math source")
        .to_string();
    assert!(invalid_source.contains("3'"), "{invalid_source}");
    assert!(invalid_source.contains("u :="), "{invalid_source}");
    assert_ne!(invalid_source, valid_source);
    assert_ne!(invalid_source, "'");
    assert!(matches!(
        harness.state().editor().active_parse_state(),
        Some(mathcrab_app::session::ParseState::Invalid(_))
    ));
    assert_eq!(
        harness.state().editor().region_last_valid_source(1),
        Some(valid_source.as_str())
    );
    let RegionDisplayKind::Math { parse_error, .. } = math_region(&harness, 1) else {
        panic!("expected math region");
    };
    assert!(parse_error.is_some());

    // Leaving and re-opening edit mode restores the stored invalid source
    // verbatim rather than an empty placeholder editor.
    harness.key_press(egui::Key::Escape);
    harness.run();
    assert_eq!(harness.state().editing_region(), None);
    assert_eq!(
        harness.state().editor().region_source(1),
        Some(invalid_source.as_str())
    );
    assert_eq!(
        harness.state().editor().region_last_valid_source(1),
        Some(valid_source.as_str())
    );
    assert!(
        harness
            .state()
            .editor()
            .region_selection(1)
            .is_some_and(|s| s.is_empty()),
        "leaving edit mode must not keep a hidden selection"
    );

    harness.key_press(egui::Key::Enter);
    harness.run();
    assert_eq!(harness.state().editing_region(), Some(1));
    let reopened = harness.state().struct_editor().expect("struct editor");
    assert_eq!(reopened.to_canonical_source(), invalid_source);
    assert!(!reopened.has_placeholders());
    assert_eq!(reopened.cursor().caret, invalid_source.chars().count());

    // Typing the apostrophe again appends to the stored expression instead of
    // replacing the region with just that character.
    harness.event(egui::Event::Text("'".into()));
    harness.run();
    let appended = format!("{invalid_source}'");
    assert_eq!(
        harness.state().editor().active_source(),
        Some(appended.as_str())
    );
    assert!(appended.contains("u :="), "{appended}");
    assert_eq!(
        harness.state().editor().region_last_valid_source(1),
        Some(valid_source.as_str())
    );

    // Structural undo restores the reopened invalid source, not an empty field.
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Z);
    harness.run();
    assert_eq!(
        harness.state().editor().active_source(),
        Some(invalid_source.as_str())
    );
    let undone = harness.state().struct_editor().expect("struct editor");
    assert_eq!(undone.to_canonical_source(), invalid_source);
    assert!(
        harness
            .state()
            .editor()
            .region_last_valid_source(1)
            .is_some_and(|source| source == valid_source)
    );
}

#[test]
fn prime_names_define_and_evaluate_in_the_app() {
    for (typed, source) in [
        ("f' := 2", "f' := 2"),
        ("f'(x):=2*x", "f'(x) := 2 * x"),
        ("y'' := 4", "y'' := 4"),
    ] {
        let mut harness = build_harness(app_with_sample());
        select_and_edit(&mut harness, "Math region 1:");
        harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
        harness.run();
        for ch in typed.chars().filter(|ch| *ch != ' ') {
            harness.event(egui::Event::Text(ch.to_string()));
            harness.run();
        }
        assert_eq!(harness.state().editor().active_source(), Some(source));
        assert!(matches!(
            harness.state().editor().active_parse_state(),
            Some(mathcrab_app::session::ParseState::Valid(_))
        ));
    }
}

#[test]
fn removing_the_invalid_character_after_reopen_restores_structure() {
    // Typing `+` behind a fraction continues its denominator, so there the
    // stored source closes a group after the invalid character.
    for (typed, invalid, steps_left, repaired_and_extended) in [
        ("u := 2 + 3@", "u := 2 + 3@", 0, "u := 2 + 3 + 1"),
        (
            "u := 1/2 + 3@",
            "u := 1 / (2 + 3@)",
            1,
            "u := 1/(2 + 3 + 1)",
        ),
    ] {
        let mut harness = build_harness(app_with_sample());
        select_and_edit(&mut harness, "Math region 1:");
        harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
        harness.run();
        harness.event(egui::Event::Text(typed.into()));
        harness.run();
        let RegionDisplayKind::Math { parse_error, .. } = math_region(&harness, 1) else {
            panic!("expected math region");
        };
        let parse_error = parse_error.as_ref().expect("parse error").to_string();
        assert!(
            parse_error.contains("unexpected character: @"),
            "{parse_error}"
        );

        harness.key_press(egui::Key::Escape);
        harness.run();
        harness.key_press(egui::Key::Enter);
        harness.run();
        let reopened = harness.state().struct_editor().expect("struct editor");
        assert_eq!(reopened.to_canonical_source(), invalid);
        assert!(reopened.to_statement().is_none());

        for _ in 0..steps_left {
            harness.key_press(egui::Key::ArrowLeft);
            harness.run();
        }
        harness.key_press(egui::Key::Backspace);
        harness.run();
        let repaired = harness.state().struct_editor().expect("struct editor");
        assert!(repaired.to_statement().is_some());
        assert!(matches!(
            harness.state().editor().active_parse_state(),
            Some(mathcrab_app::session::ParseState::Valid(_))
        ));

        harness.event(egui::Event::Text("+ 1".into()));
        harness.run();
        let extended = harness.state().struct_editor().expect("struct editor");
        assert_eq!(
            extended.to_statement(),
            mathcrab_parser::parse_statement(repaired_and_extended).ok()
        );
    }
}
