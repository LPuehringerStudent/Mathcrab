//! Definitions that show their value: `a := 2 + 3 = 5`.

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use mathcrab_app::app::MathcrabApp;
use mathcrab_app::domain::{EvalOutcome, RegionDisplayKind};
use mathcrab_app::startup::StartupOptions;
use mathcrab_app::struct_editor::{MathEditAction, StructEditor};
use mathcrab_core::Statement;
use mathcrab_document::{Position, RegionKind, Worksheet, to_mcrab_string};
use mathcrab_parser::parse_statement;

fn typed(text: &str) -> StructEditor {
    let mut editor = StructEditor::new_empty();
    type_into(&mut editor, text);
    editor
}

fn type_into(editor: &mut StructEditor, text: &str) {
    for ch in text.chars() {
        editor.apply(MathEditAction::InsertChar(ch));
    }
}

#[test]
fn an_equals_sign_behind_a_definition_shows_its_value() {
    for (text, source) in [
        ("a:=2+3=", "a := 2 + 3 ="),
        ("a:=2+3=mm", "a := 2 + 3 = mm"),
    ] {
        let editor = typed(text);
        assert_eq!(
            editor.to_statement(),
            Some(parse_statement(source).unwrap())
        );
        assert!(matches!(
            editor.to_statement(),
            Some(Statement::ShownDefinition { .. })
        ));
        let again = StructEditor::from_source(&editor.to_canonical_source()).unwrap();
        assert_eq!(again.to_statement(), editor.to_statement());
    }
    // A function has no value to show, and neither has an unfinished definition.
    for text in ["f(x):=x^2=", "a:="] {
        assert!(!typed(text).stmt().shows_value(), "{text}");
    }
}

#[test]
fn the_equals_sign_can_be_removed_and_undone() {
    let mut editor = typed("a:=2+3=");
    editor.apply(MathEditAction::Backspace);
    assert_eq!(editor.to_canonical_source(), "a := 2 + 3");
    editor.apply(MathEditAction::Undo);
    assert_eq!(editor.to_statement(), parse_statement("a := 2 + 3 =").ok());
    // An operator goes on with the expression.
    type_into(&mut editor, "+4");
    assert_eq!(
        editor.to_statement(),
        parse_statement("a := 2 + 3 + 4 =").ok()
    );
}

#[test]
fn the_parts_of_the_definition_stay_editable() {
    let shown = || StructEditor::from_source("a := 2 + 3 =").unwrap();
    let mut editor = shown();
    editor.apply(MathEditAction::MoveToStart);
    type_into(&mut editor, "b");
    assert_eq!(editor.to_statement(), parse_statement("ba := 2 + 3 =").ok());

    // `→` goes between the definition and its value, and comes off again.
    let mut editor = shown();
    editor.apply(MathEditAction::InsertSymbolicEval);
    assert_eq!(
        editor.to_statement(),
        parse_statement("a := 2 + 3 → =").ok()
    );
    editor.apply(MathEditAction::Backspace);
    assert_eq!(editor.to_statement(), parse_statement("a := 2 + 3 =").ok());

    let mut editor = shown();
    editor.apply(MathEditAction::InsertGlobalDefine);
    assert_eq!(editor.to_statement(), parse_statement("a ≡ 2 + 3 =").ok());
}

static NEXT_DIR: AtomicUsize = AtomicUsize::new(0);

struct Ui {
    harness: Harness<'static, MathcrabApp>,
    dir: PathBuf,
}

impl Drop for Ui {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

impl Ui {
    fn open(lines: &[&str]) -> Self {
        let id = NEXT_DIR.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("mathcrab-shown-{}-{id}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let mut worksheet = Worksheet::new("shown");
        for (index, line) in lines.iter().enumerate() {
            let y = 72.0 + 50.0 * index as f32;
            let statement = parse_statement(line).unwrap();
            worksheet.add(Position { x: 72.0, y }, RegionKind::Math(statement));
        }
        let path = dir.join("worksheet.mcrab");
        fs::write(&path, to_mcrab_string(&worksheet).unwrap()).unwrap();
        let app = MathcrabApp::with_paths(
            StartupOptions { open: Some(path) },
            Some(dir.join("preferences.conf")),
            Some(dir.join("recovery")),
        );
        let mut harness = Harness::builder()
            .with_size(egui::vec2(1280.0, 950.0))
            .with_step_dt(0.05)
            .with_max_steps(20)
            .allow_missing_glyphs()
            .build_ui_state(|ui, app: &mut MathcrabApp| app.show(ui), app);
        harness.run();
        Self { harness, dir }
    }

    fn shown(&self, index: usize) -> String {
        match &self.harness.state().sheet().regions[index].kind {
            RegionDisplayKind::Math {
                outcome: Some(EvalOutcome::Value(text)),
                ..
            } => text.clone(),
            other => panic!("no value: {other:?}"),
        }
    }
}

#[test]
fn a_definition_and_its_value_follow_the_worksheet() {
    let mut ui = Ui::open(&["m := 3", "F := m * 7 * N = kN", "2 * F ="]);
    assert_eq!(ui.shown(1), "0.021 kN");
    assert_eq!(ui.shown(2), "42 N");
    ui.harness.get_by_label_contains("Math region 0:").click();
    ui.harness.run();
    ui.harness.key_press(egui::Key::End);
    ui.harness.run();
    ui.harness.event(egui::Event::Text("0".into()));
    ui.harness.run();
    assert_eq!(ui.shown(1), "0.21 kN");
    assert_eq!(ui.shown(2), "420 N");
}
