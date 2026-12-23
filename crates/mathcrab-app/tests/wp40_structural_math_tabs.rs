//! WP-40 integration tests for the expanded 2D structural editor, calculus,
//! programming, live symbolic evaluation, Matrices/Tables and Math Formatting
//! Ribbon tabs, and per-region result formatting overrides.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use mathcrab_app::app::MathcrabApp;
use mathcrab_app::domain::{EvalOutcome, RegionDisplayKind};
use mathcrab_app::editor::Selection;
use mathcrab_app::formatting::{FormattedMatrix, ResultFormatEdit};
use mathcrab_app::startup::StartupOptions;
use mathcrab_app::struct_editor::{MathEditNode, MathEditStmt, PostfixKind};
use mathcrab_core::{Expr, Statement};
use mathcrab_document::{
    ComplexDisplay, NumberStyle, Radix, ResultFormatOverride, Worksheet, to_mcrab_string,
};
use mathcrab_render::LayoutBox;

static NEXT_DIR: AtomicUsize = AtomicUsize::new(0);

fn temp_dir(label: &str) -> PathBuf {
    let id = NEXT_DIR.fetch_add(1, Ordering::Relaxed);
    let dir =
        std::env::temp_dir().join(format!("mathcrab-wp40-{}-{label}-{id}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn build_harness(app: MathcrabApp) -> Harness<'static, MathcrabApp> {
    let mut harness = Harness::builder()
        .with_size(egui::vec2(1280.0, 900.0))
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

fn app_with_worksheet(dir: &Path, label: &str, worksheet: &Worksheet) -> MathcrabApp {
    let path = dir.join(format!("{label}.mcrab"));
    fs::write(&path, to_mcrab_string(worksheet).unwrap()).unwrap();
    let app = MathcrabApp::with_paths(
        StartupOptions { open: Some(path) },
        Some(dir.join("preferences.conf")),
        Some(dir.join("recovery")),
    );
    assert!(app.status_error().is_none(), "{:?}", app.status_error());
    app
}

fn math(source: &str) -> Statement {
    mathcrab_parser::parse_statement(source)
        .unwrap_or_else(|error| panic!("parse `{source}`: {error}"))
}

fn math_region(
    app_or_harness: &[mathcrab_app::domain::RegionDisplay],
    id: u64,
) -> &mathcrab_app::domain::RegionDisplay {
    app_or_harness
        .iter()
        .find(|region| region.id == id)
        .expect("region exists")
}

fn outcome_text(regions: &[mathcrab_app::domain::RegionDisplay], id: u64) -> String {
    match &math_region(regions, id).kind {
        RegionDisplayKind::Math {
            outcome: Some(outcome),
            ..
        } => outcome.text().to_string(),
        other => panic!("expected math outcome for region {id}, got {other:?}"),
    }
}

#[test]
fn calculus_program_and_symbolic_regions_evaluate_with_typeset_results() {
    let mut ws = Worksheet::new("WP-40 structural math");
    let x_id = ws.add(
        mathcrab_document::Position { x: 72.0, y: 48.0 },
        mathcrab_document::RegionKind::Math(math("x := 3")),
    );
    let integral_id = ws.add(
        mathcrab_document::Position { x: 72.0, y: 92.0 },
        mathcrab_document::RegionKind::Math(math("∫(x^2, x, 0, 1) =")),
    );
    let derivative_id = ws.add(
        mathcrab_document::Position { x: 72.0, y: 136.0 },
        mathcrab_document::RegionKind::Math(math("diff(x^2, x) =")),
    );
    let partial_id = ws.add(
        mathcrab_document::Position { x: 72.0, y: 180.0 },
        mathcrab_document::RegionKind::Math(math("pdiff(x^2, x) =")),
    );
    let sum_id = ws.add(
        mathcrab_document::Position { x: 72.0, y: 224.0 },
        mathcrab_document::RegionKind::Math(math("sum(i, i, 1, 4) =")),
    );
    let product_id = ws.add(
        mathcrab_document::Position { x: 72.0, y: 268.0 },
        mathcrab_document::RegionKind::Math(math("prod(i, i, 1, 4) =")),
    );
    let function_id = ws.add(
        mathcrab_document::Position { x: 72.0, y: 312.0 },
        mathcrab_document::RegionKind::Math(math(
            "f(n) := { s ← 0; for i in 1..n { s ← s + i }; s }",
        )),
    );
    let call_id = ws.add(
        mathcrab_document::Position { x: 72.0, y: 356.0 },
        mathcrab_document::RegionKind::Math(math("f(4) =")),
    );
    let expand_id = ws.add(
        mathcrab_document::Position { x: 72.0, y: 400.0 },
        mathcrab_document::RegionKind::Math(math("(x+1)^3 → expand")),
    );
    let factor_id = ws.add(
        mathcrab_document::Position { x: 72.0, y: 444.0 },
        mathcrab_document::RegionKind::Math(math("x^2 - 1 → factor")),
    );
    let solve_id = ws.add(
        mathcrab_document::Position { x: 72.0, y: 488.0 },
        mathcrab_document::RegionKind::Math(math("(x^2 - 1) → solve(x)")),
    );
    let series_id = ws.add(
        mathcrab_document::Position { x: 72.0, y: 532.0 },
        mathcrab_document::RegionKind::Math(math("exp(x) → series(x, 0, 3)")),
    );

    let regions = mathcrab_app::domain::evaluate_worksheet(&ws);
    let _ = x_id;

    let integral = outcome_text(&regions, integral_id);
    assert!(
        integral
            .parse::<f64>()
            .is_ok_and(|value| (value - 1.0 / 3.0).abs() < 1e-3),
        "integral result: {integral:?}"
    );
    assert_eq!(outcome_text(&regions, derivative_id), "6");
    assert_eq!(outcome_text(&regions, partial_id), "6");
    assert_eq!(outcome_text(&regions, sum_id), "10");
    assert_eq!(outcome_text(&regions, product_id), "24");
    let _ = function_id;
    assert_eq!(outcome_text(&regions, call_id), "10");

    let expand = outcome_text(&regions, expand_id);
    assert!(
        expand.contains("x^3") && expand.contains("3*x^2"),
        "{expand}"
    );
    let factor = outcome_text(&regions, factor_id);
    assert!(factor == "(x - 1)*(x + 1)", "{factor}");
    let solve = outcome_text(&regions, solve_id);
    assert!(solve.contains('1') && solve.contains("-1"), "{solve}");
    let series = outcome_text(&regions, series_id);
    assert!(series.contains("x^2") && series.contains("x^3"), "{series}");

    // Symbolic results are typeset inside the SymbolicBox next to the arrow.
    for id in [expand_id, factor_id, solve_id, series_id] {
        let RegionDisplayKind::Math {
            layout,
            result_embedded,
            ..
        } = &math_region(&regions, id).kind
        else {
            panic!("expected math region");
        };
        assert!(*result_embedded, "region {id} embeds its symbolic result");
        let LayoutBox::Symbolic(boxed) = &layout.body else {
            panic!("expected symbolic layout for region {id}");
        };
        assert!(
            boxed.result.is_some(),
            "symbolic result layout present for region {id}"
        );
        assert!(boxed.result.as_ref().unwrap().width().0 > 0.0);
    }

    // Symbolic errors are surfaced cleanly rather than panicking.
    let mut bad = Worksheet::new("bad symbolic");
    let bad_id = bad.add(
        mathcrab_document::Position::default(),
        mathcrab_document::RegionKind::Math(math("exp(x) + x → solve(x)")),
    );
    let bad_regions = mathcrab_app::domain::evaluate_worksheet(&bad);
    let RegionDisplayKind::Math {
        outcome: Some(EvalOutcome::Error(message)),
        ..
    } = &math_region(&bad_regions, bad_id).kind
    else {
        panic!("expected symbolic error");
    };
    assert!(message.contains("error"), "{message}");
}

#[test]
fn live_symbolic_and_calculus_keyboard_entry_in_desktop_app() {
    let dir = temp_dir("live-keyboard");
    let mut ws = Worksheet::new("live keyboard");
    let region_id = ws.add(
        mathcrab_document::Position { x: 72.0, y: 72.0 },
        mathcrab_document::RegionKind::Math(Statement::Evaluate(Expr::Number(0.0))),
    );
    let app = app_with_worksheet(&dir, "live", &ws);
    let mut harness = build_harness(app);

    // Enter edit mode on the region and replace its source with `(x+1)^3`.
    harness.get_by_label_contains("Math region 0:").click();
    harness.run();
    // Clicking math edits it; Escape keeps it selected for keyboard entry.
    harness.key_press(egui::Key::Escape);
    harness.run();
    harness.key_press(egui::Key::Enter);
    harness.run();
    assert_eq!(harness.state().editing_region(), Some(region_id));
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    harness.run();
    assert_eq!(
        harness.state().editor().active_selection(),
        Some(Selection::range(0, 1))
    );
    harness.event(egui::Event::Text("(x+1)^3".into()));
    harness.run();
    // Ctrl+. inserts the live symbolic arrow and places the cursor on the
    // keyword stack; typing fills the keyword placeholder.
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Period);
    harness.run();
    harness.event(egui::Event::Text("expand".into()));
    harness.run();

    let source = harness
        .state()
        .editor()
        .active_source()
        .unwrap_or_default()
        .to_string();
    assert!(source.contains("→ expand"), "source: {source}");
    let RegionDisplayKind::Math {
        layout,
        outcome,
        result_embedded,
        editing,
        ..
    } = &harness
        .state()
        .sheet()
        .regions
        .iter()
        .find(|region| region.id == region_id)
        .unwrap()
        .kind
    else {
        panic!("expected math region");
    };
    let outcome = outcome.as_ref().expect("symbolic outcome");
    assert!(!outcome.is_error());
    assert!(
        outcome.text().contains("x^3") && outcome.text().contains("3*x^2"),
        "live symbolic result: {}",
        outcome.text()
    );
    assert!(*editing);
    // The widget-level layout is replaced by the live StructEditor layout;
    // its statement carries the symbolic stack and live result text.
    let struct_editor = harness.state().struct_editor().expect("struct editor");
    assert!(matches!(
        struct_editor.stmt(),
        MathEditStmt::SymbolicEval { keywords, .. }
            if keywords.len() == 1
    ));
    let _ = layout;
    let _ = result_embedded;

    // Open the Symbolics menu on the Math tab and toggle Hide LHS.
    harness.get_by_label("Math").click();
    harness.run();
    harness.get_by_label("Symbolics").click();
    harness.run();
    harness.get_by_label("Hide LHS").click();
    harness.run();
    let struct_editor = harness.state().struct_editor().expect("struct editor");
    assert!(matches!(
        struct_editor.stmt(),
        MathEditStmt::SymbolicEval { hide_lhs: true, .. }
    ));

    // Escape and start a fresh calculus entry using Ctrl+Shift+I and Tab slots.
    harness.key_press(egui::Key::Escape);
    harness.run();
    harness.get_by_label_contains("Math region 0:").click();
    harness.run();
    // Clicking math edits it; Escape keeps it selected for keyboard entry.
    harness.key_press(egui::Key::Escape);
    harness.run();
    harness.key_press(egui::Key::Enter);
    harness.run();
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    harness.run();
    harness.key_press(egui::Key::Backspace);
    harness.run();
    harness.key_press_modifiers(
        egui::Modifiers::COMMAND | egui::Modifiers::SHIFT,
        egui::Key::I,
    );
    harness.run();
    harness.event(egui::Event::Text("0".into()));
    harness.run();
    harness.key_press(egui::Key::Tab);
    harness.run();
    harness.event(egui::Event::Text("1".into()));
    harness.run();
    harness.key_press(egui::Key::Tab);
    harness.run();
    harness.event(egui::Event::Text("x^2".into()));
    harness.run();
    harness.key_press(egui::Key::Tab);
    harness.run();
    harness.event(egui::Event::Text("x".into()));
    harness.run();
    harness.key_press(egui::Key::ArrowRight);
    harness.run();
    harness.event(egui::Event::Text("=".into()));
    harness.run();
    let RegionDisplayKind::Math { outcome, .. } = &harness
        .state()
        .sheet()
        .regions
        .iter()
        .find(|region| region.id == region_id)
        .unwrap()
        .kind
    else {
        panic!("expected math region");
    };
    let outcome = outcome.as_ref().expect("integral outcome");
    assert!(
        outcome
            .text()
            .parse::<f64>()
            .is_ok_and(|value| (value - 1.0 / 3.0).abs() < 1e-3),
        "live integral result: {}",
        outcome.text()
    );
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn keyboard_global_define_equation_break_and_symbolic_autocomplete() {
    let dir = temp_dir("shortcuts");
    let mut ws = Worksheet::new("WP-40 shortcuts");
    let region_id = ws.add(
        mathcrab_document::Position { x: 72.0, y: 72.0 },
        mathcrab_document::RegionKind::Math(Statement::Evaluate(Expr::Number(0.0))),
    );
    let app = app_with_worksheet(&dir, "shortcuts", &ws);
    let mut harness = build_harness(app);
    harness.get_by_label_contains("Math region 0:").click();
    harness.run();
    // Clicking math edits it; Escape keeps it selected for keyboard entry.
    harness.key_press(egui::Key::Escape);
    harness.run();
    harness.key_press(egui::Key::Enter);
    harness.run();
    assert_eq!(harness.state().editing_region(), Some(region_id));
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    harness.run();
    harness.event(egui::Event::Text("1+2".into()));
    harness.run();

    // Ctrl+Shift+Enter toggles the equation break on the active operator.
    harness.key_press_modifiers(
        egui::Modifiers::COMMAND | egui::Modifiers::SHIFT,
        egui::Key::Enter,
    );
    harness.run();
    let struct_editor = harness.state().struct_editor().expect("struct editor");
    assert!(matches!(
        struct_editor.stmt(),
        MathEditStmt::Bare(MathEditNode::Binary {
            line_break: true,
            ..
        })
    ));
    harness.key_press_modifiers(
        egui::Modifiers::COMMAND | egui::Modifiers::SHIFT,
        egui::Key::Enter,
    );
    harness.run();
    let struct_editor = harness.state().struct_editor().expect("struct editor");
    assert!(matches!(
        struct_editor.stmt(),
        MathEditStmt::Bare(MathEditNode::Binary {
            line_break: false,
            ..
        })
    ));

    // Ctrl+Shift+~ converts the expression into a global definition.
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    harness.run();
    harness.key_press(egui::Key::Backspace);
    harness.run();
    harness.event(egui::Event::Text("g".into()));
    harness.run();
    harness.key_press_modifiers(
        egui::Modifiers::COMMAND | egui::Modifiers::SHIFT,
        egui::Key::Backtick,
    );
    harness.run();
    harness.event(egui::Event::Text("5".into()));
    harness.run();
    let source = harness
        .state()
        .editor()
        .active_source()
        .unwrap_or_default()
        .to_string();
    assert_eq!(source, "g ≡ 5");

    // Ctrl+. opens live keyword suggestions; clicking `expand` replaces a
    // typed partial prefix without appending a second keyword.
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    harness.run();
    harness.key_press(egui::Key::Backspace);
    harness.run();
    harness.event(egui::Event::Text("(x+1)^3".into()));
    harness.run();
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Period);
    harness.run();
    harness.event(egui::Event::Text("ex".into()));
    harness.run();
    assert!(
        harness.query_by_label("expand").is_some(),
        "symbolic autocomplete should offer `expand` for prefix `ex`"
    );
    harness.get_by_label("expand").click();
    harness.run();
    let source = harness
        .state()
        .editor()
        .active_source()
        .unwrap_or_default()
        .to_string();
    assert_eq!(source, "(x + 1)^3 → expand");
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn matrices_tables_ribbon_edits_and_2d_matrix_results() {
    let dir = temp_dir("matrices");
    let mut ws = Worksheet::new("Matrices tab");
    let define_id = ws.add(
        mathcrab_document::Position { x: 72.0, y: 72.0 },
        mathcrab_document::RegionKind::Math(math("A := [1, 2; 3, 4]")),
    );
    let eval_id = ws.add(
        mathcrab_document::Position { x: 72.0, y: 132.0 },
        mathcrab_document::RegionKind::Math(math("A =")),
    );
    let vector_id = ws.add(
        mathcrab_document::Position { x: 72.0, y: 196.0 },
        mathcrab_document::RegionKind::Math(Statement::Evaluate(Expr::Vector(vec![
            Expr::Number(1.0),
            Expr::Number(2.0),
            Expr::Number(3.0),
        ]))),
    );
    let app = app_with_worksheet(&dir, "matrices", &ws);
    let mut harness = build_harness(app);

    // Evaluated matrices/vectors are structured 2D bracketed grids.
    let RegionDisplayKind::Math {
        result_matrix,
        result_embedded,
        layout,
        ..
    } = &harness
        .state()
        .sheet()
        .regions
        .iter()
        .find(|region| region.id == eval_id)
        .unwrap()
        .kind
    else {
        panic!("expected math region");
    };
    assert!(*result_embedded);
    let grid: &FormattedMatrix = result_matrix.as_ref().expect("formatted matrix");
    assert_eq!((grid.rows, grid.cols), (2, 2));
    assert_eq!(grid.cells, vec!["1", "2", "3", "4"]);
    // The body layout embeds the 2D grid (a Matrix box inside the result row).
    fn contains_matrix(layout: &LayoutBox) -> bool {
        match layout {
            LayoutBox::Matrix(_) => true,
            LayoutBox::Row(row) => row.children.iter().any(contains_matrix),
            _ => false,
        }
    }
    assert!(
        contains_matrix(&layout.body),
        "matrix result layout must contain a 2D Matrix box, got {:?}",
        layout.body
    );

    let RegionDisplayKind::Math {
        result_matrix: vector_grid,
        layout: vector_layout,
        ..
    } = &harness
        .state()
        .sheet()
        .regions
        .iter()
        .find(|region| region.id == vector_id)
        .unwrap()
        .kind
    else {
        panic!("expected math region");
    };
    let vector_grid = vector_grid.as_ref().expect("formatted vector grid");
    assert_eq!((vector_grid.rows, vector_grid.cols), (3, 1));
    assert!(contains_matrix(&vector_layout.body));

    // Open the Matrices/Tables tab and verify all controls.
    harness.get_by_label("Matrices/Tables").click();
    harness.run();
    // The fixed-height Ribbon and Matrix Operators controls are present.
    for label in [
        "Insert Above",
        "Insert Below",
        "Insert Left",
        "Insert Right",
        "Delete Row",
        "Delete Column",
        "Matrix Operators",
    ] {
        assert!(
            harness.query_by_label(label).is_some(),
            "missing Matrices/Tables control: {label}"
        );
    }
    // The visual M×N grid picker lives inside the Insert Matrix dropdown.
    harness.get_by_label("Insert Matrix ▾").click();
    harness.run();
    assert!(
        harness.query_all_by_label("■").count() == 4,
        "2×2 picker selection highlighted"
    );
    assert_eq!(harness.query_all_by_label("□").count(), 44);
    harness.key_press(egui::Key::Escape);
    harness.run();

    // Edit the defined matrix via the row/column buttons.
    harness.get_by_label_contains("Math region 0:").click();
    harness.run();
    // Clicking math edits it; Escape keeps it selected for keyboard entry.
    harness.key_press(egui::Key::Escape);
    harness.run();
    harness.key_press(egui::Key::Enter);
    harness.run();
    assert_eq!(harness.state().editing_region(), Some(define_id));

    harness.get_by_label("Insert Above").click();
    harness.run();
    let struct_editor = harness.state().struct_editor().unwrap();
    assert!(matches!(
        struct_editor.stmt(),
        MathEditStmt::Define {
            rhs: MathEditNode::Matrix {
                rows: 3,
                cols: 2,
                ..
            },
            ..
        }
    ));
    harness.get_by_label("Insert Left").click();
    harness.run();
    let struct_editor = harness.state().struct_editor().unwrap();
    assert!(matches!(
        struct_editor.stmt(),
        MathEditStmt::Define {
            rhs: MathEditNode::Matrix {
                rows: 3,
                cols: 3,
                ..
            },
            ..
        }
    ));
    harness.get_by_label("Delete Row").click();
    harness.run();
    let struct_editor = harness.state().struct_editor().unwrap();
    assert!(matches!(
        struct_editor.stmt(),
        MathEditStmt::Define {
            rhs: MathEditNode::Matrix {
                rows: 2,
                cols: 3,
                ..
            },
            ..
        }
    ));
    harness.get_by_label("Delete Column").click();
    harness.run();
    let struct_editor = harness.state().struct_editor().unwrap();
    assert!(matches!(
        struct_editor.stmt(),
        MathEditStmt::Define {
            rhs: MathEditNode::Matrix {
                rows: 2,
                cols: 2,
                ..
            },
            ..
        }
    ));

    // Matrix Operators gallery wraps the active matrix.
    harness.get_by_label("Matrix Operators").click();
    harness.run();
    harness.get_by_label_contains("Transpose").click();
    harness.run();
    let struct_editor = harness.state().struct_editor().unwrap();
    assert!(matches!(
        struct_editor.stmt(),
        MathEditStmt::Define {
            rhs: MathEditNode::Postfix {
                op: PostfixKind::Transpose,
                operand,
            },
            ..
        } if matches!(operand.as_ref(), MathEditNode::Matrix { rows: 2, cols: 2, .. })
    ));

    // The M×N picker inserts a 3×2 matrix into an expression region.
    harness.key_press(egui::Key::Escape);
    harness.run();
    harness.get_by_label_contains("Math region 1:").click();
    harness.run();
    // Clicking math edits it; Escape keeps it selected for keyboard entry.
    harness.key_press(egui::Key::Escape);
    harness.run();
    harness.key_press(egui::Key::Enter);
    harness.run();
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    harness.run();
    // The 14th unselected cell is row 3, column 2 of the 6×8 picker.
    harness.get_by_label("Insert Matrix ▾").click();
    harness.run();
    harness.query_all_by_label("□").nth(13).unwrap().click();
    harness.run();
    let struct_editor = harness.state().struct_editor().unwrap();
    assert!(matches!(
        struct_editor.stmt(),
        MathEditStmt::Evaluate {
            expr: MathEditNode::Matrix {
                rows: 3,
                cols: 2,
                ..
            },
            ..
        }
    ));
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn math_formatting_ribbon_applies_per_region_overrides() {
    let dir = temp_dir("formatting");
    let mut ws = Worksheet::new("Formatting tab");
    let hex_id = ws.add(
        mathcrab_document::Position { x: 72.0, y: 48.0 },
        mathcrab_document::RegionKind::Math(math("255 =")),
    );
    let fraction_id = ws.add(
        mathcrab_document::Position { x: 72.0, y: 88.0 },
        mathcrab_document::RegionKind::Math(math("1.25 =")),
    );
    let engineering_id = ws.add(
        mathcrab_document::Position { x: 72.0, y: 128.0 },
        mathcrab_document::RegionKind::Math(math("12345 =")),
    );
    let complex_id = ws.add(
        mathcrab_document::Position { x: 72.0, y: 168.0 },
        mathcrab_document::RegionKind::Math(math("3 + 4i =")),
    );
    let percent_id = ws.add(
        mathcrab_document::Position { x: 72.0, y: 208.0 },
        mathcrab_document::RegionKind::Math(math("0.125 =")),
    );
    let matrix_id = ws.add(
        mathcrab_document::Position { x: 72.0, y: 248.0 },
        mathcrab_document::RegionKind::Math(math("[1, 2; 3, 4] =")),
    );
    let app = app_with_worksheet(&dir, "formatting", &ws);
    let mut harness = build_harness(app);

    // Without a selected region, formatting applies to the worksheet default.
    harness.get_by_label("Math Formatting").click();
    harness.run();
    for label in [
        "Number: General",
        "Radix: Dec",
        "Complex: i",
        "Thresholds",
        "Matrix",
        "Labels: Auto",
    ] {
        assert!(
            harness.query_by_label(label).is_some(),
            "missing Math Formatting control: {label}"
        );
    }

    // Per-region Radix: Hex.
    harness.get_by_label_contains("Math region 0:").click();
    harness.run();
    harness.get_by_label("Radix: Dec").click();
    harness.run();
    harness.get_by_label("Hex").click();
    harness.run();
    assert_eq!(
        harness
            .state()
            .document()
            .worksheet
            .region(hex_id)
            .unwrap()
            .result_format,
        Some(ResultFormatOverride {
            radix: Some(Radix::Hexadecimal),
            ..ResultFormatOverride::default()
        })
    );
    let hex_outcome = harness
        .state()
        .sheet()
        .regions
        .iter()
        .find(|region| region.id == hex_id)
        .and_then(|region| match &region.kind {
            RegionDisplayKind::Math { outcome, .. } => outcome.clone(),
            _ => None,
        })
        .unwrap();
    assert_eq!(hex_outcome, EvalOutcome::Value("0ffh".into()));

    // Fraction + mixed numbers.
    harness.get_by_label_contains("Math region 1:").click();
    harness.run();
    harness.get_by_label("Number: General").click();
    harness.run();
    harness.get_by_label("Fraction").click();
    harness.run();
    harness.get_by_label("Mixed").click();
    harness.run();
    assert_eq!(
        harness
            .state()
            .document()
            .worksheet
            .region(fraction_id)
            .unwrap()
            .result_format
            .as_ref()
            .unwrap()
            .number_style,
        Some(NumberStyle::Fraction)
    );
    let fraction_outcome = harness
        .state()
        .sheet()
        .regions
        .iter()
        .find(|region| region.id == fraction_id)
        .and_then(|region| match &region.kind {
            RegionDisplayKind::Math { outcome, .. } => outcome.clone(),
            _ => None,
        })
        .unwrap();
    assert_eq!(fraction_outcome, EvalOutcome::Value("1 1/4".into()));

    // Engineering notation with trailing zeros and precision.
    harness.get_by_label_contains("Math region 2:").click();
    harness.run();
    harness.get_by_label("Number: General").click();
    harness.run();
    harness.get_by_label("Engineering").click();
    harness.run();
    harness.get_by_label("Trailing Zeros").click();
    harness.run();
    let engineering_outcome = harness
        .state()
        .sheet()
        .regions
        .iter()
        .find(|region| region.id == engineering_id)
        .and_then(|region| match &region.kind {
            RegionDisplayKind::Math { outcome, .. } => outcome.clone(),
            _ => None,
        })
        .unwrap();
    let engineering_text = engineering_outcome.text().to_string();
    assert!(
        engineering_text.contains("12.345") && engineering_text.contains("10³"),
        "engineering format: {engineering_text}"
    );

    // Complex j and polar degrees.
    harness.get_by_label_contains("Math region 3:").click();
    harness.run();
    harness.get_by_label("Complex: i").click();
    harness.run();
    harness.get_by_label("j").click();
    harness.run();
    let complex_outcome = harness
        .state()
        .sheet()
        .regions
        .iter()
        .find(|region| region.id == complex_id)
        .and_then(|region| match &region.kind {
            RegionDisplayKind::Math { outcome, .. } => outcome.clone(),
            _ => None,
        })
        .unwrap();
    assert_eq!(complex_outcome, EvalOutcome::Value("3 + 4j".into()));
    harness.get_by_label("Complex: j").click();
    harness.run();
    harness.get_by_label("Polar deg").click();
    harness.run();
    let polar_outcome = harness
        .state()
        .sheet()
        .regions
        .iter()
        .find(|region| region.id == complex_id)
        .and_then(|region| match &region.kind {
            RegionDisplayKind::Math { outcome, .. } => outcome.clone(),
            _ => None,
        })
        .unwrap();
    assert!(polar_outcome.text().contains('∠') && polar_outcome.text().contains('°'));
    assert_eq!(
        harness
            .state()
            .document()
            .worksheet
            .region(complex_id)
            .unwrap()
            .result_format
            .as_ref()
            .unwrap()
            .complex_display,
        Some(ComplexDisplay::PolarDegrees)
    );

    // Percent style.
    harness.get_by_label_contains("Math region 4:").click();
    harness.run();
    harness.get_by_label("Number: General").click();
    harness.run();
    harness.get_by_label("Percent").click();
    harness.run();
    let percent_outcome = harness
        .state()
        .sheet()
        .regions
        .iter()
        .find(|region| region.id == percent_id)
        .and_then(|region| match &region.kind {
            RegionDisplayKind::Math { outcome, .. } => outcome.clone(),
            _ => None,
        })
        .unwrap();
    assert_eq!(percent_outcome, EvalOutcome::Value("12.5%".into()));

    // Matrix display override: Show Indices updates the structured grid.
    harness.get_by_label_contains("Math region 5:").click();
    harness.run();
    harness.get_by_label("Matrix").click();
    harness.run();
    harness.get_by_label("Show Indices").click();
    harness.run();
    let region = harness
        .state()
        .document()
        .worksheet
        .region(matrix_id)
        .unwrap();
    assert_eq!(
        region
            .result_format
            .as_ref()
            .unwrap()
            .matrix
            .as_ref()
            .unwrap()
            .show_indices,
        Some(true)
    );
    let RegionDisplayKind::Math {
        result_matrix: Some(grid),
        result_embedded,
        ..
    } = &harness
        .state()
        .sheet()
        .regions
        .iter()
        .find(|region| region.id == matrix_id)
        .unwrap()
        .kind
    else {
        panic!("expected formatted matrix result");
    };
    assert!(*result_embedded);
    assert!(grid.show_indices);

    // Clear Override removes the selected region override and restores the
    // inherited worksheet formatting.
    harness.get_by_label("Clear Override").click();
    harness.run();
    assert!(
        harness
            .state()
            .document()
            .worksheet
            .region(matrix_id)
            .unwrap()
            .result_format
            .is_none()
    );
    let _ = percent_id;

    let _ = fs::remove_dir_all(dir);
}

#[test]
fn math_tab_exposes_calculus_programming_symbolics_constants_labels_and_unit_system() {
    let dir = temp_dir("math-tab");
    let mut ws = Worksheet::new("Math tab");
    ws.add(
        mathcrab_document::Position { x: 72.0, y: 72.0 },
        mathcrab_document::RegionKind::Math(math("x := 2")),
    );
    let app = app_with_worksheet(&dir, "math_tab", &ws);
    let mut harness = build_harness(app);
    harness.get_by_label("Math").click();
    harness.run();
    for label in [
        "Calculus",
        "Programming",
        "Symbolics",
        "Constants",
        "Labels",
        "Units",
    ] {
        assert!(
            harness.query_by_label(label).is_some(),
            "missing Math ribbon menu: {label}"
        );
    }

    harness.get_by_label("Calculus").click();
    harness.run();
    for item in [
        "∫  Integral (Ctrl+Shift+I)",
        "d/dx  Derivative (Ctrl+Shift+D)",
        "∂/∂x  Partial Derivative",
        "∑  Summation (Ctrl+Shift+4)",
        "∏  Product (Ctrl+Shift+3)",
        "lim  Limit",
        "∇  Gradient (Ctrl+Shift+G)",
        "→  Symbolic Evaluation (Ctrl+.)",
    ] {
        assert!(
            harness.query_by_label(item).is_some(),
            "missing Calculus menu item: {item}"
        );
    }
    harness.key_press(egui::Key::Escape);
    harness.run();

    harness.get_by_label("Programming").click();
    harness.run();
    assert!(harness.query_by_label("Program block").is_some());
    assert!(harness.query_by_label("if").is_some());
    assert!(harness.query_by_label("for").is_some());
    assert!(harness.query_by_label("while").is_some());
    assert!(harness.query_by_label("try / on error").is_some());
    harness.key_press(egui::Key::Escape);
    harness.run();

    harness.get_by_label("Symbolics").click();
    harness.run();
    for keyword in ["simplify", "expand", "factor", "solve", "series", "limit"] {
        assert!(
            harness.query_by_label(keyword).is_some(),
            "missing symbolic keyword: {keyword}"
        );
    }
    assert!(harness.query_by_label("max").is_some());
    harness.key_press(egui::Key::Escape);
    harness.run();

    harness.get_by_label("Constants").click();
    harness.run();
    assert!(harness.query_by_label("π  Pi").is_some());
    harness.key_press(egui::Key::Escape);
    harness.run();

    harness.get_by_label("Labels").click();
    harness.run();
    for label in [
        "Auto", "Variable", "Unit", "Constant", "Function", "System", "Keyword",
    ] {
        assert!(
            harness.query_by_label(label).is_some(),
            "missing identifier label: {label}"
        );
    }
    harness.key_press(egui::Key::Escape);
    harness.run();

    harness.get_by_label("Units").click();
    harness.run();
    for system in ["SI", "USCS", "CGS", "Custom"] {
        assert!(harness.query_by_label(system).is_some());
    }
    harness.get_by_label("USCS").click();
    harness.run();
    // Selecting USCS updates the worksheet unit-system setting.
    assert_eq!(
        harness.state().document().worksheet.settings.unit_system,
        mathcrab_document::UnitSystem::Us
    );

    // ResultFormatEdit application via Ribbon actions keeps the worksheet
    // default path independent from per-region overrides.
    let mut ws_default = Worksheet::new("default format");
    let id = ws_default.add(
        mathcrab_document::Position::default(),
        mathcrab_document::RegionKind::Math(math("3 =")),
    );
    mathcrab_app::formatting::apply_result_format_edit(
        &mut ws_default,
        None,
        ResultFormatEdit::SetNumberStyle(Some(NumberStyle::Decimal)),
    );
    assert_eq!(ws_default.result_format.number_style, NumberStyle::Decimal);
    assert!(ws_default.region(id).unwrap().result_format.is_none());
    let _ = fs::remove_dir_all(dir);
}
