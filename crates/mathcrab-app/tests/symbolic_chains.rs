//! `Ctrl+.` on definitions and evaluations, chained numeric results and the
//! `Ctrl+'` prime derivative, in the editor and in the running interface.

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use mathcrab_app::app::MathcrabApp;
use mathcrab_app::domain::{EvalOutcome, RegionDisplayKind, evaluate_worksheet};
use mathcrab_app::export::{PageSelection, export_pdf_from_regions};
use mathcrab_app::recalc::RegionState;
use mathcrab_app::startup::StartupOptions;
use mathcrab_app::struct_editor::{MathEditAction, MathEditOutcome, PathStep, StructEditor};
use mathcrab_core::Statement;
use mathcrab_document::{Position, RegionKind, Worksheet, to_mcrab_string};
use mathcrab_parser::parse_statement;
use mathcrab_render::to_text;

fn parse(source: &str) -> Statement {
    parse_statement(source).unwrap_or_else(|error| panic!("{source}: {error}"))
}

fn worksheet(lines: &[&str]) -> Worksheet {
    let mut worksheet = Worksheet::new("chains");
    for (index, line) in lines.iter().enumerate() {
        worksheet.add(
            Position {
                x: 72.0,
                y: 72.0 + 50.0 * index as f32,
            },
            RegionKind::Math(parse(line)),
        );
    }
    worksheet
}

#[test]
fn linear_text_round_trips() {
    for source in [
        "f(x) := x →",
        "a := (x+1)^2 → expand",
        "x ≡ 2 + 3 →",
        "x^2 → =",
        "a := (2+1)^2 → simplify → expand =",
        "2500*m → = km",
        "f′(x) →",
    ] {
        let statement = parse(source);
        assert_eq!(parse(&to_text(&statement)), statement, "{source}");
        let editor = StructEditor::from_statement(&statement);
        assert_eq!(editor.to_statement(), Some(statement.clone()), "{source}");
        assert_eq!(parse(&editor.to_canonical_source()), statement, "{source}");
    }
}

/// Editors with the caret at every position reachable from the end.
fn at_every_caret(source: &str) -> Vec<StructEditor> {
    let mut editor = StructEditor::from_source(source).unwrap();
    let mut carets = vec![editor.clone()];
    for _ in 0..100 {
        if editor.apply(MathEditAction::MoveLeft) == MathEditOutcome::NoOp {
            return carets;
        }
        if carets.iter().any(|known| known.cursor() == editor.cursor()) {
            return carets;
        }
        carets.push(editor.clone());
    }
    panic!("{source}: the caret never reaches the start");
}

fn in_keyword_slot(editor: &StructEditor) -> bool {
    matches!(
        editor.cursor().path.0.first(),
        Some(PathStep::StmtSymbolicKeyword(_))
    )
}

#[test]
fn ctrl_period_attaches_the_arrow_at_the_end_from_every_caret() {
    for (source, expected) in [
        ("f(x) := x", "f(x) := x →"),
        ("a := (x+1)^2", "a := (x+1)^2 →"),
        ("x ≡ 2 + 3", "x ≡ 2 + 3 →"),
        ("x/2 + 1", "x/2 + 1 →"),
        ("2 + 3 =", "2 + 3 → ="),
    ] {
        let carets = at_every_caret(source);
        assert!(carets.len() > 2, "{source}");
        for mut editor in carets {
            let before = editor.cursor().clone();
            assert_eq!(
                editor.apply(MathEditAction::InsertSymbolicEval),
                MathEditOutcome::Changed
            );
            assert!(in_keyword_slot(&editor), "{source} from {before:?}");
            assert_eq!(
                editor.to_statement(),
                Some(parse(expected)),
                "{source} from {before:?}"
            );
            // Pressing it again only returns to the keyword slot.
            editor.apply(MathEditAction::InsertSymbolicEval);
            assert_eq!(editor.to_statement(), Some(parse(expected)));

            // Backspace in the empty slot removes the arrow, nothing else.
            editor.apply(MathEditAction::Backspace);
            assert_eq!(
                editor.to_statement(),
                Some(parse(source)),
                "{source} from {before:?}"
            );
        }
    }
}

#[test]
fn delete_in_the_empty_keyword_slot_removes_only_the_arrow() {
    let mut editor = StructEditor::from_source("f(x) := x^2").unwrap();
    editor.apply(MathEditAction::InsertSymbolicEval);
    editor.apply(MathEditAction::Delete);
    assert_eq!(editor.to_statement(), Some(parse("f(x) := x^2")));
    editor.apply(MathEditAction::Undo);
    assert_eq!(editor.to_statement(), Some(parse("f(x) := x^2 →")));
}

#[test]
fn ctrl_period_returns_to_an_existing_arrow_from_every_caret() {
    for source in ["f(x) := x^2 → expand", "a := x^2 → expand =", "x → expand"] {
        for mut editor in at_every_caret(source) {
            editor.apply(MathEditAction::InsertSymbolicEval);
            assert!(in_keyword_slot(&editor), "{source}");
            assert_eq!(editor.to_statement(), Some(parse(source)));
        }
    }
}

#[test]
fn equals_chains_a_numeric_evaluation() {
    for source in ["x^2 → expand", "x^2 →", "a := 2 + 3 → expand", "a := 2 →"] {
        let mut editor = StructEditor::from_source(source).unwrap();
        editor.apply(MathEditAction::InsertSymbolicEval);
        assert_eq!(
            editor.apply(MathEditAction::InsertChar('=')),
            MathEditOutcome::Changed,
            "{source}"
        );
        assert_eq!(
            editor.to_statement(),
            Some(parse(&format!("{source} ="))),
            "{source}"
        );
        // The caret waits for a unit.
        editor.apply(MathEditAction::InsertChar('k'));
        editor.apply(MathEditAction::InsertChar('m'));
        assert_eq!(
            editor.to_statement(),
            Some(parse(&format!("{source} = km"))),
            "{source}"
        );
    }
}

#[test]
fn definitions_with_an_arrow_stay_editable() {
    // Caret behind the `x` of the right-hand side.
    let mut editor = StructEditor::from_source("f(x) := x →").unwrap();
    editor.apply(MathEditAction::InsertSymbolicEval);
    editor.apply(MathEditAction::MoveLeft);
    editor.apply(MathEditAction::InsertChar('^'));
    editor.apply(MathEditAction::InsertChar('3'));
    assert_eq!(editor.to_statement(), Some(parse("f(x) := x^3 →")));
    editor.apply(MathEditAction::Undo);
    editor.apply(MathEditAction::Undo);
    assert_eq!(editor.to_statement(), Some(parse("f(x) := x →")));
}

#[test]
fn ctrl_quote_primes_the_function_name() {
    let mut editor = StructEditor::new_empty();
    editor.apply(MathEditAction::InsertChar('f'));
    editor.apply(MathEditAction::InsertPrime);
    editor.apply(MathEditAction::InsertChar('('));
    editor.apply(MathEditAction::InsertChar('2'));
    assert_eq!(editor.to_statement(), Some(parse("f′(2)")));
    // From an argument that is a number the call is meant.
    editor.apply(MathEditAction::InsertPrime);
    assert_eq!(editor.to_statement(), Some(parse("f′′(2)")));

    // A typed apostrophe stays part of the name.
    let mut editor = StructEditor::new_empty();
    for ch in "x'".chars() {
        editor.apply(MathEditAction::InsertChar(ch));
    }
    assert_eq!(editor.to_statement(), Some(parse("x'")));
}

struct Shown {
    outcome: Option<EvalOutcome>,
    symbolic: Option<String>,
    embedded: bool,
    state: RegionState,
}

fn shown(kind: &RegionDisplayKind) -> Shown {
    let RegionDisplayKind::Math {
        outcome,
        symbolic_result,
        result_embedded,
        eval_state,
        ..
    } = kind
    else {
        panic!("a math region");
    };
    Shown {
        outcome: outcome.clone(),
        symbolic: symbolic_result.clone(),
        embedded: *result_embedded,
        state: *eval_state,
    }
}

fn evaluated(lines: &[&str]) -> Vec<Shown> {
    evaluate_worksheet(&worksheet(lines))
        .iter()
        .map(|region| shown(&region.kind))
        .collect()
}

fn value(text: &str) -> Option<EvalOutcome> {
    Some(EvalOutcome::Value(text.to_string()))
}

#[test]
fn worksheets_show_and_reuse_symbolic_definitions() {
    let regions = evaluated(&[
        "a := (x+1)^2 → expand",
        "a - x^2 →",
        "f(x) := diff(x^3, x) →",
        "f(2) =",
        "1/2 + 1/4 → =",
        "2500*m → = km",
        "z ≡ 2 + 3 →",
        "z*2 =",
    ]);
    assert_eq!(regions[0].symbolic.as_deref(), Some("x^2 + 2*x + 1"));
    assert!(regions[0].embedded);
    assert_eq!(regions[0].state, RegionState::Ok, "x needs no value");
    assert_eq!(regions[1].outcome, value("2*x + 1"));
    assert_eq!(regions[2].symbolic.as_deref(), Some("3*x^2"));
    assert_eq!(regions[3].outcome, value("12"));
    assert_eq!(regions[4].symbolic.as_deref(), Some("3/4"));
    assert_eq!(regions[4].outcome, value("0.75"));
    assert_eq!(regions[5].outcome, value("2.5 km"));
    assert_eq!(regions[6].symbolic.as_deref(), Some("5"));
    assert_eq!(regions[7].outcome, value("10"));
}

#[test]
fn errors_of_either_part_are_shown() {
    let regions = evaluated(&["a := 2 + 3 → nonsense", "a =", "y^2 → ="]);
    assert!(matches!(regions[0].outcome, Some(EvalOutcome::Error(_))));
    assert_eq!(regions[1].outcome, value("5"));
    assert_eq!(regions[2].symbolic.as_deref(), Some("y^2"));
    assert!(matches!(regions[2].outcome, Some(EvalOutcome::Error(_))));
    assert!(!regions[2].embedded);
}

#[test]
fn prime_derivative_follows_the_worksheet() {
    let regions = evaluated(&["f(x) := x^3", "f′(2) =", "f′(x) →", "f′′(2) =", "f′(2) → ="]);
    assert_eq!(regions[1].outcome, value("12"));
    assert_eq!(regions[2].outcome, value("3*x^2"));
    assert_eq!(regions[3].outcome, value("12"));
    assert_eq!(regions[4].outcome, value("12"));
    assert_eq!(evaluated(&["f' := 5", "f' ="])[1].outcome, value("5"));
    let undefined = evaluated(&["f(x) := x^3", "f'(2) ="]);
    assert!(matches!(undefined[1].outcome, Some(EvalOutcome::Error(_))));
    let explicit = evaluated(&["f(x) := x^3", "f'(x) := x^2", "f'(3) ="]);
    assert_eq!(explicit[2].outcome, value("9"));
}

#[test]
fn pdf_export_accepts_chains() {
    let worksheet = worksheet(&["a := (x+1)^2 → expand", "1/2 → =", "y → ="]);
    let regions = evaluate_worksheet(&worksheet);
    assert!(regions.len() == 3);
    let pdf = export_pdf_from_regions(
        "chains",
        &worksheet.pages,
        &regions,
        PageSelection::AllPages,
    );
    assert!(pdf.unwrap().starts_with(b"%PDF-"));
}

static NEXT_DIR: AtomicUsize = AtomicUsize::new(0);

struct Ui {
    harness: Harness<'static, MathcrabApp>,
    ids: Vec<u64>,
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
        let dir = std::env::temp_dir().join(format!("mathcrab-chains-{}-{id}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let worksheet = worksheet(lines);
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
        Self {
            harness,
            ids: worksheet.regions().iter().map(|region| region.id).collect(),
            dir,
        }
    }

    fn edit(&mut self, index: usize) {
        let id = self.ids[index];
        self.harness
            .get_by_label_contains(&format!("Math region {id}:"))
            .click();
        self.harness.run();
        self.press(egui::Key::Enter);
        assert_eq!(self.harness.state().editing_region(), Some(id));
    }

    fn press(&mut self, key: egui::Key) {
        self.harness.key_press(key);
        self.harness.run();
    }

    fn command(&mut self, key: egui::Key) {
        self.harness
            .key_press_modifiers(egui::Modifiers::COMMAND, key);
        self.harness.run();
    }

    fn text(&mut self, text: &str) {
        self.harness.event(egui::Event::Text(text.into()));
        self.harness.run();
    }

    fn source(&self) -> String {
        self.harness
            .state()
            .editor()
            .active_source()
            .unwrap_or_default()
            .to_string()
    }

    fn shown(&self, index: usize) -> Shown {
        let id = self.ids[index];
        let sheet = self.harness.state().sheet();
        shown(
            &sheet
                .regions
                .iter()
                .find(|region| region.id == id)
                .unwrap()
                .kind,
        )
    }
}

#[test]
fn typing_an_arrow_on_a_function_updates_the_regions_below() {
    let mut ui = Ui::open(&["f(x) := diff(x^3, x)", "f(y) →", "f(2) ="]);
    ui.edit(0);
    // Leave the right-hand side for the function name.
    for _ in 0..30 {
        ui.press(egui::Key::ArrowLeft);
    }
    ui.command(egui::Key::Period);
    assert_eq!(ui.shown(0).symbolic.as_deref(), Some("3*x^2"));
    assert_eq!(ui.shown(1).outcome, value("3*y^2"));
    assert_eq!(ui.shown(2).outcome, value("12"));
    assert!(matches!(
        parse(&ui.source()),
        Statement::SymbolicChain { .. }
    ));
    ui.press(egui::Key::Backspace);
    assert_eq!(parse(&ui.source()), parse("f(x) := diff(x^3, x)"));
}

#[test]
fn a_chain_shows_both_results_while_it_is_edited() {
    let mut ui = Ui::open(&["1/2 + 1/4 ="]);
    ui.edit(0);
    ui.command(egui::Key::Period);
    assert_eq!(ui.shown(0).symbolic.as_deref(), Some("3/4"));
    assert_eq!(ui.shown(0).outcome, value("0.75"));
    ui.press(egui::Key::Escape);
    assert_eq!(ui.shown(0).symbolic.as_deref(), Some("3/4"));
    assert_eq!(ui.shown(0).outcome, value("0.75"));
}

#[test]
fn equals_behind_an_arrow_adds_the_number() {
    let mut ui = Ui::open(&["1/2 + 1/4 →"]);
    ui.edit(0);
    ui.command(egui::Key::Period);
    ui.text("=");
    assert_eq!(parse(&ui.source()), parse("1/2 + 1/4 → ="));
    assert_eq!(ui.shown(0).symbolic.as_deref(), Some("3/4"));
    assert_eq!(ui.shown(0).outcome, value("0.75"));
}

#[test]
fn ctrl_quote_differentiates_in_the_app() {
    let mut ui = Ui::open(&["f(x) := x^3", "f(2) ="]);
    ui.edit(1);
    // From the unit slot to the argument `2`.
    for _ in 0..5 {
        if parse(&ui.source()) != parse("f(2) =") {
            break;
        }
        ui.press(egui::Key::ArrowLeft);
        ui.command(egui::Key::Quote);
    }
    assert_eq!(parse(&ui.source()), parse("f′(2) ="));
    assert_eq!(ui.shown(1).outcome, value("12"));
    ui.command(egui::Key::Quote);
    assert_eq!(parse(&ui.source()), parse("f′′(2) ="));
    assert_eq!(ui.shown(1).outcome, value("12"));
}

#[test]
fn editing_a_function_updates_its_derivative_and_symbolic_uses() {
    let mut ui = Ui::open(&["f(x) := x^3", "f′(2) =", "g(x) := f′(x) →", "g(1) ="]);
    assert_eq!(ui.shown(1).outcome, value("12"));
    assert_eq!(ui.shown(3).outcome, value("3"));
    ui.edit(0);
    ui.press(egui::Key::Backspace);
    ui.text("4");
    assert_eq!(parse(&ui.source()), parse("f(x) := x^4"));
    assert_eq!(ui.shown(1).outcome, value("32"));
    assert_eq!(ui.shown(2).symbolic.as_deref(), Some("4*x^3"));
    assert_eq!(ui.shown(3).outcome, value("4"));
}
