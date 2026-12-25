//! Regression tests for math-field keyboard navigation, focus isolation and
//! template unwrapping (issues #165, #166, #168, #170, #174).

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use mathcrab_app::app::MathcrabApp;
use mathcrab_app::domain::RegionDisplayKind;
use mathcrab_app::startup::StartupOptions;
use mathcrab_app::struct_editor::PathStep;
use mathcrab_core::Statement;
use mathcrab_document::{
    InlineNode, Paragraph, ParagraphStyle, Position, RegionKind, RichTextDocument, Worksheet,
    to_mcrab_string,
};
use mathcrab_parser::parse_statement;

static NEXT_DIR: AtomicUsize = AtomicUsize::new(0);

fn temp_dir(label: &str) -> PathBuf {
    let id = NEXT_DIR.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "mathcrab-math-keys-{}-{label}-{id}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn parse(source: &str) -> Statement {
    parse_statement(source).unwrap_or_else(|error| panic!("parse `{source}`: {error}"))
}

fn app_for_worksheet(dir: &Path, worksheet: &Worksheet) -> MathcrabApp {
    let path = dir.join("worksheet.mcrab");
    fs::write(&path, to_mcrab_string(worksheet).unwrap()).unwrap();
    let app = MathcrabApp::with_paths(
        StartupOptions { open: Some(path) },
        Some(dir.join("preferences.conf")),
        Some(dir.join("recovery")),
    );
    assert!(app.status_error().is_none(), "{:?}", app.status_error());
    app
}

fn build_harness(app: MathcrabApp) -> Harness<'static, MathcrabApp> {
    let mut harness = Harness::builder()
        .with_size(egui::vec2(1280.0, 950.0))
        .with_pixels_per_point(2.0)
        .with_step_dt(0.05)
        .with_max_steps(20)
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

fn two_regions_worksheet(first: Statement) -> (Worksheet, u64, u64) {
    let mut worksheet = Worksheet::new("math keys");
    let first_id = worksheet.add(Position { x: 72.0, y: 72.0 }, RegionKind::Math(first));
    let second_id = worksheet.add(
        Position { x: 72.0, y: 180.0 },
        RegionKind::Math(parse("z := 9")),
    );
    (worksheet, first_id, second_id)
}

fn enter_edit(harness: &mut Harness<'static, MathcrabApp>, region_id: u64) {
    harness
        .get_by_label_contains(&format!("Math region {region_id}:"))
        .click();
    harness.run();
    // Clicking math edits it; Escape keeps it selected for keyboard entry.
    harness.key_press(egui::Key::Escape);
    harness.run();
    harness.key_press(egui::Key::Enter);
    harness.run();
    assert_eq!(harness.state().editing_region(), Some(region_id));
}

fn assert_focus_stays(harness: &Harness<'static, MathcrabApp>, edited_id: u64, other_id: u64) {
    assert_eq!(harness.state().editing_region(), Some(edited_id));
    assert_eq!(
        harness.state().view_model().selected_region,
        Some(edited_id)
    );
    assert_eq!(
        harness.state().editor().region_source(other_id),
        Some("z := 9")
    );
}

#[test]
fn delete_at_token_end_removes_next_token_in_app() {
    let dir = temp_dir("delete");
    let (worksheet, first, second) = two_regions_worksheet(parse("F := mass * g"));
    let mut harness = build_harness(app_for_worksheet(&dir, &worksheet));
    enter_edit(&mut harness, first);

    // Caret starts at the end of `g`; two Left presses move to the end of `mass`.
    harness.key_press(egui::Key::ArrowLeft);
    harness.run();
    harness.key_press(egui::Key::ArrowLeft);
    harness.run();
    harness.key_press(egui::Key::Delete);
    harness.run();

    assert_eq!(
        harness.state().editor().active_source(),
        Some("F := mass * ▯")
    );
    assert_eq!(
        harness.state().editor().region_source(second),
        Some("z := 9")
    );
    assert_focus_stays(&harness, first, second);
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn arrow_keys_do_not_move_focus_or_selection_away_from_math_region() {
    let dir = temp_dir("focus");
    let (worksheet, first, second) = two_regions_worksheet(parse("y := 1/2 + 3"));
    let mut harness = build_harness(app_for_worksheet(&dir, &worksheet));
    enter_edit(&mut harness, first);

    for key in [
        egui::Key::ArrowLeft,
        egui::Key::ArrowLeft,
        egui::Key::ArrowUp,
        egui::Key::ArrowDown,
        egui::Key::ArrowRight,
        egui::Key::ArrowDown,
        egui::Key::ArrowRight,
        egui::Key::ArrowUp,
    ] {
        harness.key_press(key);
        harness.run();
        assert_focus_stays(&harness, first, second);
    }
    assert_eq!(
        harness.state().editor().active_source(),
        Some("y := 1 / 2 + 3")
    );
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn right_arrow_leaves_fraction_without_selecting_wrapper_or_jumping_regions() {
    let dir = temp_dir("right-fraction");
    let (worksheet, first, second) = two_regions_worksheet(parse("y := 1/2"));
    let mut harness = build_harness(app_for_worksheet(&dir, &worksheet));
    enter_edit(&mut harness, first);

    harness.key_press(egui::Key::ArrowRight);
    harness.run();
    {
        let editor = harness.state().struct_editor().expect("struct editor");
        assert!(editor.cursor().after_structure);
        assert!(!editor.cursor().has_selection());
        assert_eq!(
            editor.cursor().path,
            mathcrab_app::struct_editor::NodePath(vec![PathStep::StmtDefineRhs])
        );
    }
    assert_focus_stays(&harness, first, second);

    // A further Right stays at the end of the field and still does not select
    // the fraction or another region.
    harness.key_press(egui::Key::ArrowRight);
    harness.run();
    {
        let editor = harness.state().struct_editor().expect("struct editor");
        assert!(editor.cursor().after_structure);
        assert!(!editor.cursor().has_selection());
    }
    assert_focus_stays(&harness, first, second);
    assert_eq!(harness.state().editor().active_source(), Some("y := 1 / 2"));
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn backspace_unwraps_derivative_inserted_with_ctrl_shift_d() {
    let dir = temp_dir("derivative");
    let (worksheet, first, second) = two_regions_worksheet(parse("d := 5"));
    let mut harness = build_harness(app_for_worksheet(&dir, &worksheet));
    enter_edit(&mut harness, first);

    harness.key_press_modifiers(
        egui::Modifiers::COMMAND | egui::Modifiers::SHIFT,
        egui::Key::D,
    );
    harness.run();
    let with_derivative = harness
        .state()
        .editor()
        .active_source()
        .unwrap_or_default()
        .to_string();
    assert!(
        with_derivative.contains("diff") || with_derivative.contains('▯'),
        "{with_derivative}"
    );

    harness.key_press(egui::Key::Backspace);
    harness.run();
    assert_eq!(harness.state().editor().active_source(), Some("d := 5"));
    assert!(!harness.state().struct_editor().unwrap().has_placeholders());
    assert_focus_stays(&harness, first, second);
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn inline_embedded_math_handles_up_down_and_ignores_focus_navigation() {
    let dir = temp_dir("embedded");
    let mut worksheet = Worksheet::new("embedded keys");
    let document = RichTextDocument::new(vec![Paragraph::new(
        ParagraphStyle::default(),
        vec![
            InlineNode::plain_run("inline "),
            InlineNode::embedded_math(50, parse("1 / 2")),
        ],
    )]);
    let rich_id = worksheet.add(
        Position { x: 72.0, y: 72.0 },
        RegionKind::RichText(document),
    );
    let other_id = worksheet.add(
        Position { x: 72.0, y: 180.0 },
        RegionKind::Math(parse("z := 9")),
    );
    let mut harness = build_harness(app_for_worksheet(&dir, &worksheet));
    harness.state_mut().select_region(rich_id);
    assert!(harness.state_mut().edit_selected());
    harness.run();
    {
        let editor = harness
            .state_mut()
            .editor_mut()
            .active_rich_text_editor_mut()
            .expect("rich text editor");
        assert!(editor.enter_embedded_math_edit_from_statement(50, false));
    }
    harness.run();

    // The embedded fraction starts with the caret in the denominator. Up moves
    // to the numerator and Down back to the denominator.
    harness.key_press(egui::Key::ArrowUp);
    harness.run();
    {
        let editor = harness.state().editor().active_rich_text_editor().unwrap();
        let embedded = editor.embedded_struct_editor().expect("embedded editor");
        assert_eq!(
            embedded.cursor().path,
            mathcrab_app::struct_editor::NodePath(vec![
                PathStep::StmtEvalExpr,
                PathStep::FractionNum,
            ])
        );
    }
    harness.key_press(egui::Key::ArrowDown);
    harness.run();
    {
        let editor = harness.state().editor().active_rich_text_editor().unwrap();
        let embedded = editor.embedded_struct_editor().expect("embedded editor");
        assert_eq!(
            embedded.cursor().path,
            mathcrab_app::struct_editor::NodePath(vec![
                PathStep::StmtEvalExpr,
                PathStep::FractionDen,
            ])
        );
    }
    // Arrow keys at the embedded field edge must not select the region below.
    for key in [
        egui::Key::ArrowRight,
        egui::Key::ArrowRight,
        egui::Key::ArrowDown,
        egui::Key::ArrowLeft,
        egui::Key::ArrowUp,
    ] {
        harness.key_press(key);
        harness.run();
        assert_eq!(harness.state().editing_region(), Some(rich_id));
        assert_eq!(harness.state().view_model().selected_region, Some(rich_id));
        assert_eq!(
            harness.state().editor().region_source(other_id),
            Some("z := 9")
        );
    }
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn math_region_arrow_up_down_does_not_alter_other_region_or_focus() {
    let dir = temp_dir("up-down");
    let (worksheet, first, second) = two_regions_worksheet(parse("F := mass * g"));
    let mut harness = build_harness(app_for_worksheet(&dir, &worksheet));
    enter_edit(&mut harness, first);
    let source_before = harness
        .state()
        .editor()
        .active_source()
        .unwrap_or_default()
        .to_string();
    // Single-line linear math: Up/Down are boundary no-ops and stay focused.
    harness.key_press(egui::Key::ArrowUp);
    harness.run();
    harness.key_press(egui::Key::ArrowDown);
    harness.run();
    assert_focus_stays(&harness, first, second);
    assert_eq!(
        harness.state().editor().active_source(),
        Some(source_before.as_str())
    );
    // Focused region remains the only displayed editing math region.
    let editing_ids: Vec<u64> = harness
        .state()
        .sheet()
        .regions
        .iter()
        .filter_map(|region| match &region.kind {
            RegionDisplayKind::Math { editing: true, .. } => Some(region.id),
            _ => None,
        })
        .collect();
    assert_eq!(editing_ids, vec![first]);
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn space_and_backspace_after_a_fraction_delete_the_selected_fraction() {
    let dir = temp_dir("space-fraction");
    let (worksheet, first, second) = two_regions_worksheet(parse("y := 3 + 1/2"));
    let mut harness = build_harness(app_for_worksheet(&dir, &worksheet));
    enter_edit(&mut harness, first);

    for key in [
        egui::Key::ArrowRight,
        egui::Key::Space,
        egui::Key::Backspace,
    ] {
        harness.key_press(key);
        harness.run();
    }
    assert_eq!(harness.state().editor().active_source(), Some("y := 3 + ▯"));
    // The empty operand goes next, then the caret deletes the `3`.
    for expected in ["y := 3", "y := ▯", "y"] {
        harness.key_press(egui::Key::Backspace);
        harness.run();
        assert_eq!(harness.state().editor().active_source(), Some(expected));
    }
    assert_focus_stays(&harness, first, second);
    let _ = fs::remove_dir_all(dir);
}

/// A press of one key, or typed characters.
#[derive(Debug, Clone, Copy)]
enum Input {
    /// Characters typed one by one; a blank is a real Space press.
    Type(&'static str),
    Press(egui::Key),
    Ctrl(egui::Key),
    Shift(egui::Key),
    Paste(&'static str),
}

use Input::{Ctrl, Paste, Press, Shift, Type};
use egui::Key;

fn send(harness: &mut Harness<'static, MathcrabApp>, inputs: &[Input]) {
    for input in inputs {
        match *input {
            Type(text) => {
                for ch in text.chars() {
                    // Keyboards report Space as a key and as text in one frame.
                    let events = &mut harness.input_mut().events;
                    if ch == ' ' {
                        events.push(egui::Event::Key {
                            key: Key::Space,
                            physical_key: None,
                            pressed: true,
                            repeat: false,
                            modifiers: egui::Modifiers::NONE,
                        });
                    }
                    events.push(egui::Event::Text(ch.to_string()));
                    harness.run();
                }
            }
            Press(key) => harness.key_press(key),
            Ctrl(key) => harness.key_press_modifiers(egui::Modifiers::COMMAND, key),
            Shift(key) => harness.key_press_modifiers(egui::Modifiers::SHIFT, key),
            Paste(text) => harness.event(egui::Event::Paste(text.to_string())),
        }
        harness.run();
    }
}

/// App with one empty math region being edited.
fn new_math_region(dir: &Path) -> (Harness<'static, MathcrabApp>, u64) {
    let app = app_for_worksheet(dir, &Worksheet::new("typing"));
    let mut harness = build_harness(app);
    let id = harness
        .state_mut()
        .create_region_on_current_page(mathcrab_app::worksheet_authoring::RegionTool::Math)
        .expect("math region");
    harness.run();
    (harness, id)
}

fn source(harness: &Harness<'static, MathcrabApp>) -> String {
    harness
        .state()
        .editor()
        .active_source()
        .unwrap_or_default()
        .to_string()
}

fn assert_sequences(label: &str, cases: &[(&[Input], &str)]) {
    let dir = temp_dir(label);
    let (mut harness, _) = new_math_region(&dir);
    for (inputs, expected) in cases {
        send(&mut harness, &[Ctrl(Key::A), Press(Key::Backspace)]);
        assert_eq!(source(&harness), "", "region is cleared before {inputs:?}");
        send(&mut harness, inputs);
        assert_eq!(source(&harness), *expected, "{inputs:?}");
    }
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn typed_sequences_build_the_expected_expression() {
    assert_sequences(
        "typing-table",
        &[
            // Implicit multiplication and calls.
            (&[Type("(a+b)c")], "(a + b) * c"),
            (&[Type("f(x)y")], "f(x) * y"),
            (&[Type("2(x+1)")], "2 * (x + 1)"),
            (&[Type("3.14(r)")], "3.14 * (r)"),
            (&[Type("(a+b)(c+d)")], "(a + b) * (c + d)"),
            (&[Type("f(x)(y)")], "f(x) * (y)"),
            (&[Type("x+2(y)")], "x + 2 * (y)"),
            (&[Type("sin(x)")], "sin(x)"),
            (&[Type("f'(x)")], "f'(x)"),
            (&[Type("a+b  (")], "(a + b)"),
            // Each implicit product is one undo step.
            (&[Type("2("), Ctrl(Key::Z)], "2"),
            (&[Type("(a)("), Ctrl(Key::Z)], "(a)"),
            (&[Type("3m"), Ctrl(Key::Z)], "3"),
            // Numbers and units.
            (&[Type("3 m")], "3 * m"),
            (&[Type("3m")], "3 * m"),
            (&[Type("75 kg")], "75 * kg"),
            (&[Type("3 eV")], "3 * eV"),
            (&[Type("3eV")], "3 * eV"),
            (&[Type("2e3")], "2e3"),
            (&[Type("3m^2")], "3 * m^2"),
            (&[Type("3 /4")], "3 / 4"),
            (&[Type("3 +4")], "3 + 4"),
            (&[Type("3 4")], "4"),
            // Space still widens anything but a lone name.
            (&[Type("a+b  /c")], "(a + b) / c"),
            // Absolute values.
            (&[Type("|x|+1")], "abs(x) + 1"),
            (&[Type("|1/2|+1")], "abs(1 / 2) + 1"),
            (&[Type("|a+|b||*c")], "abs(a + abs(b)) * c"),
            // Strings.
            (&[Type("a+\"hi\"")], "a + \"hi\""),
            (&[Type("a+\"hi you\"+b")], "a + \"hi you\" + b"),
            (&[Type("f(\"a\",\"b\")")], "f(\"a\", \"b\")"),
        ],
    );
}

#[test]
fn operators_split_the_token_at_the_caret() {
    let left = Press(Key::ArrowLeft);
    assert_sequences(
        "split-table",
        &[
            (&[Type("abcd"), left, left, Type("+")], "ab + cd"),
            (&[Type("abcd"), left, left, Type("+x")], "ab + xcd"),
            (&[Type("abcd"), left, left, Type("-")], "ab - cd"),
            (&[Type("abcd"), left, left, Type("*")], "ab * cd"),
            (&[Type("abcd"), left, left, Type("/")], "ab / cd"),
            (&[Type("abcd"), left, left, Type("^")], "ab^cd"),
            (&[Type("abcd"), left, left, Type(":")], "ab := cd"),
            (&[Type("abcd"), left, left, Type(":=")], "ab := cd"),
            (&[Type("abcd"), left, left, Type("<")], "ab < cd"),
            (&[Type("abcd"), left, left, Type("<=")], "ab <= cd"),
            (&[Type("x*1234"), left, left, Type("+")], "x * 12 + 34"),
            (&[Type("b"), left, Type("-")], "-b"),
            (&[Type("b"), left, Type("-a")], "-ab"),
            (&[Type("b^2"), Press(Key::Home), Type("-")], "-b^2"),
            (&[Type("b"), left, Type("+")], "▯ + b"),
            (&[Type("b"), left, Type("+a")], "a + b"),
            (&[Type("b"), left, Type("/a")], "a / b"),
            (&[Type("abcd"), left, left, Type("+"), Ctrl(Key::Z)], "abcd"),
        ],
    );
}

#[test]
fn equals_inside_a_name_moves_the_rest_to_the_unit_slot() {
    let dir = temp_dir("split-equals");
    let (mut harness, _) = new_math_region(&dir);
    let left = Press(Key::ArrowLeft);
    send(&mut harness, &[Type("abcd"), left, left, Type("=")]);
    let editor = harness.state().struct_editor().unwrap();
    assert_eq!(editor.to_canonical_source(), "ab = cd");
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn pasted_expressions_keep_their_structure() {
    assert_sequences(
        "paste-table",
        &[
            (&[Type("1+"), Paste("a/b + c")], "1 + a / b + c"),
            (
                &[Type("1+"), Paste("a/b + c"), Type("+d")],
                "1 + a / b + c + d",
            ),
            (&[Type("1+"), Paste("a/b + c"), Ctrl(Key::Z)], "1 + ▯"),
            (&[Type("x+y"), Paste("- a/b + c")], "x + y - a / b + c"),
            (&[Type("2"), Paste("(a/b + c)")], "2 * (a / b + c)"),
            (&[Type("sin"), Paste("(a/b + c)")], "sin(a / b + c)"),
            (&[Type("a+bc "), Paste("x/y")], "a + x / y"),
            (&[Type("ab"), Paste("c")], "abc"),
            (&[Type("x:3 "), Paste("a+b")], "x := a + b"),
            (&[Type("a+\""), Paste("p/q r")], "a + \"p/q r\""),
            (&[Paste("9.81*m*s⁻²")], "9.81 * m * s^-2"),
            (&[Type("x²+y³")], "x^2 + y^3"),
            (&[Type("x²"), Press(Key::Backspace), Type("4")], "x^4"),
            // Fragments that do not parse are still typed.
            (&[Type("a"), Paste("*2")], "a * 2"),
        ],
    );
}

#[test]
fn home_end_and_term_navigation_place_the_caret() {
    let home = Press(Key::Home);
    let end = Press(Key::End);
    let ctrl_left = Ctrl(Key::ArrowLeft);
    let ctrl_right = Ctrl(Key::ArrowRight);
    assert_sequences(
        "nav-table",
        &[
            (&[Type("ab+cd"), home, Type("x")], "xab + cd"),
            (&[Type("ab+cd"), home, end, Type("x")], "ab + cdx"),
            (&[Type("y:1/2"), home, Type("x")], "xy := 1 / 2"),
            (&[Type("1/2"), home, end, Type("+3")], "1 / 2 + 3"),
            (&[Type("ab+cd"), ctrl_left, Type("x")], "ab + xcd"),
            (
                &[Type("ab+cd"), ctrl_left, ctrl_left, Type("x")],
                "xab + cd",
            ),
            (
                &[Type("(a+b)+cd"), ctrl_left, ctrl_left, Type("x")],
                "(xa + b) + cd",
            ),
            (&[Type("ab+cd"), home, ctrl_right, Type("x")], "abx + cd"),
            (
                &[Type("ab+cd"), home, ctrl_right, ctrl_right, Type("x")],
                "ab + cdx",
            ),
            (
                &[Type("a+sin(x)"), home, ctrl_right, ctrl_right, Type("*b")],
                "a + sin(x) * b",
            ),
        ],
    );
}

#[test]
fn shift_keys_select_and_never_just_move() {
    let shift = |key| Shift(key);
    let del = Press(Key::Delete);
    assert_sequences(
        "select-table",
        &[
            (&[Type("a+bc"), shift(Key::ArrowLeft), del], "a + ▯"),
            (
                &[
                    Type("a+bc"),
                    shift(Key::ArrowLeft),
                    shift(Key::ArrowLeft),
                    Type("/2"),
                ],
                "(a + bc) / 2",
            ),
            (
                &[Type("a+bc"), Press(Key::Home), shift(Key::ArrowRight), del],
                "▯ + bc",
            ),
            (
                &[
                    Type("a+bc"),
                    Press(Key::Home),
                    shift(Key::ArrowRight),
                    shift(Key::ArrowRight),
                    Type("^2"),
                ],
                "(a + bc)^2",
            ),
            (
                &[Type("(a+b)"), shift(Key::ArrowLeft), Type("/2")],
                "((a + b)) / 2",
            ),
            (
                &[Type("y:a+b*c"), shift(Key::Home), Type("/2")],
                "y := (a + b * c) / 2",
            ),
            (
                &[Type("a+b*c"), Press(Key::Home), shift(Key::End), Type("/2")],
                "(a + b * c) / 2",
            ),
            (
                &[
                    Type("a+bc"),
                    shift(Key::ArrowUp),
                    shift(Key::ArrowUp),
                    shift(Key::ArrowDown),
                    del,
                ],
                "a + ▯",
            ),
            (
                &[
                    Type("a+bc"),
                    shift(Key::ArrowUp),
                    shift(Key::ArrowUp),
                    Ctrl(Key::Space),
                    del,
                ],
                "a + ▯",
            ),
        ],
    );
}

#[test]
fn space_after_a_lone_name_turns_the_region_into_text() {
    let dir = temp_dir("space-text");
    let (mut harness, id) = new_math_region(&dir);
    let position = harness.state().document().worksheet.region(id).unwrap().pos;
    send(&mut harness, &[Type("hello world")]);
    let app = harness.state();
    assert_eq!(app.editing_region(), Some(id));
    assert!(app.struct_editor().is_none());
    let region = app.document().worksheet.region(id).unwrap();
    assert_eq!(region.pos, position);
    assert!(matches!(region.kind, RegionKind::RichText(_)));
    let text = |harness: &Harness<'static, MathcrabApp>| {
        harness
            .state()
            .editor()
            .region_rich_text_document(id)
            .map(RichTextDocument::plain_text)
    };
    assert_eq!(text(&harness).as_deref(), Some("hello world"));

    // Undo removes the typed text, then restores the math region.
    for _ in 0..5 {
        send(&mut harness, &[Ctrl(Key::Z)]);
    }
    assert_eq!(text(&harness).as_deref(), Some("hello "));
    send(&mut harness, &[Ctrl(Key::Z)]);
    assert!(matches!(
        harness
            .state()
            .document()
            .worksheet
            .region(id)
            .unwrap()
            .kind,
        RegionKind::Math(_)
    ));
    assert_eq!(source(&harness), "hello");
    send(&mut harness, &[Type("2")]);
    assert_eq!(source(&harness), "hello2");

    // Anything but a lone name keeps selecting.
    send(&mut harness, &[Type("+b ")]);
    let editor = harness.state().struct_editor().expect("still math");
    assert!(editor.cursor().has_selection());
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn escape_drops_the_selection_before_leaving_the_region() {
    let dir = temp_dir("escape");
    let (mut harness, id) = new_math_region(&dir);
    let shift_up = Shift(Key::ArrowUp);
    for select in [
        &[Type(" ")][..],
        &[shift_up, shift_up][..],
        &[Ctrl(Key::A)][..],
    ] {
        send(&mut harness, &[Ctrl(Key::A), Type("a+b")]);
        send(&mut harness, select);
        assert!(
            harness
                .state()
                .struct_editor()
                .unwrap()
                .cursor()
                .has_selection()
        );
        send(&mut harness, &[Press(Key::Escape)]);
        assert_eq!(harness.state().editing_region(), Some(id));
        assert!(
            !harness
                .state()
                .struct_editor()
                .unwrap()
                .cursor()
                .has_selection()
        );
        // The caret is still at the end and typing goes on.
        send(&mut harness, &[Type("c")]);
        assert_eq!(source(&harness), "a + bc");
    }
    send(&mut harness, &[Press(Key::Escape)]);
    assert_eq!(harness.state().editing_region(), None);
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn home_and_end_stay_in_the_program_line() {
    let dir = temp_dir("program-line");
    let mut worksheet = Worksheet::new("program");
    let id = worksheet.add(
        Position { x: 72.0, y: 72.0 },
        RegionKind::Math(parse("f(x) := { a + b; c + d }")),
    );
    let mut harness = build_harness(app_for_worksheet(&dir, &worksheet));
    enter_edit(&mut harness, id);
    send(&mut harness, &[Press(Key::Home), Type("y")]);
    assert!(source(&harness).contains("yc + d"), "{}", source(&harness));
    send(&mut harness, &[Press(Key::End), Type("z")]);
    assert!(source(&harness).contains("yc + dz"), "{}", source(&harness));
    send(
        &mut harness,
        &[Press(Key::ArrowUp), Press(Key::Home), Type("w")],
    );
    assert!(source(&harness).contains("wa + b"), "{}", source(&harness));
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn shift_enter_stacks_symbolic_keywords_and_enter_commits() {
    let dir = temp_dir("symbolic-stack");
    let (mut harness, first) = new_math_region(&dir);
    send(
        &mut harness,
        &[
            Paste("x^2 - 4"),
            Ctrl(Key::Period),
            Type("assume,x>0"),
            Shift(Key::Enter),
            Type("solve,x"),
        ],
    );
    assert_eq!(source(&harness), "x^2 - 4 → assume(x > 0) → solve(x)");
    let editor = harness.state().struct_editor().expect("struct editor");
    assert_eq!(
        editor
            .stmt()
            .symbolic_keywords()
            .expect("symbolic keywords")
            .len(),
        2
    );
    send(&mut harness, &[Press(Key::Enter)]);
    assert_eq!(harness.state().editing_region(), None);
    assert_eq!(
        harness.state().editor().region_source(first),
        Some("x^2 - 4 → assume(x > 0) → solve(x)")
    );
    let region = harness
        .state()
        .sheet()
        .regions
        .iter()
        .find(|region| region.id == first)
        .expect("first region");
    let RegionDisplayKind::Math {
        symbolic_result, ..
    } = &region.kind
    else {
        panic!("expected a math region, got {:?}", region.kind);
    };
    assert!(
        symbolic_result
            .as_deref()
            .is_some_and(|text| !text.is_empty()),
        "stacked keywords should evaluate: {symbolic_result:?}"
    );
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn shift_backspace_deletes_a_matrix_column_in_the_editor() {
    let dir = temp_dir("matrix-delete-column");
    let (mut harness, _) = new_math_region(&dir);
    send(&mut harness, &[Paste("[1, 2; 3, 4]")]);
    assert_eq!(source(&harness), "[1, 2; 3, 4]");
    send(&mut harness, &[Shift(Key::Backspace)]);
    assert_eq!(source(&harness), "[1; 3]");
    // Plain Backspace still deletes text, not a column.
    send(&mut harness, &[Press(Key::Backspace)]);
    assert_ne!(source(&harness), "[1; 3]");
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn ctrl_j_converts_keywords_to_program_operators() {
    let dir = temp_dir("convert-operator");
    let (mut harness, _) = new_math_region(&dir);
    for (keyword, expected) in [
        ("if", "{ if ▯ { ▯ } }"),
        ("for", "{ for ▯ in ▯ { ▯ } }"),
        ("while", "{ while ▯ { ▯ } }"),
        ("return", "{ return ▯ }"),
    ] {
        send(&mut harness, &[Ctrl(Key::A), Press(Key::Backspace)]);
        send(&mut harness, &[Type(keyword), Ctrl(Key::J)]);
        assert_eq!(source(&harness), expected, "{keyword}");
    }
    let _ = fs::remove_dir_all(dir);
}
