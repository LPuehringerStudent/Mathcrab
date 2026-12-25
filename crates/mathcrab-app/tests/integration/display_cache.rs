//! An edited worksheet shows the same displays whether or not earlier results
//! were cached.

use std::path::Path;

use mathcrab_app::domain::evaluate_worksheet_with_engine;
use mathcrab_app::recalc::IncrementalEngine;
use mathcrab_app::session::EditorSession;
use mathcrab_core::{BinOp, Expr, Statement};
use mathcrab_document::mcrab::from_mcrab_str;
use mathcrab_document::{RegionKind, Worksheet};

const EDITS: usize = 5;

fn worksheet(path: &str) -> Worksheet {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(path);
    from_mcrab_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

fn displays(worksheet: &Worksheet, engine: &mut IncrementalEngine) -> String {
    let editor = EditorSession::from_worksheet(worksheet);
    format!(
        "{:#?}",
        evaluate_worksheet_with_engine(worksheet, &editor, engine)
    )
}

/// `worksheet` with its `index`-th definition scaled by 1.25.
fn scale_definition(worksheet: &Worksheet, index: usize) -> Option<Worksheet> {
    let mut edited = worksheet.clone();
    let id = edited
        .regions()
        .iter()
        .filter(|region| matches!(region.kind, RegionKind::Math(Statement::Define { .. })))
        .nth(index)?
        .id;
    if let RegionKind::Math(Statement::Define { expr, .. }) = &mut edited.region_mut(id)?.kind {
        let old = std::mem::replace(expr, Expr::Number(1.25));
        *expr = Expr::Binary {
            op: BinOp::Mul,
            lhs: Box::new(old),
            rhs: Box::new(Expr::Number(1.25)),
        };
    }
    Some(edited)
}

fn check(path: &str) {
    let original = worksheet(path);
    let mut engine = IncrementalEngine::new();
    let first = displays(&original, &mut engine);
    assert!(
        displays(&original, &mut engine) == first,
        "{path}: a refresh without edits changed the displays"
    );
    for index in 0..EDITS {
        let Some(edited) = scale_definition(&original, index) else {
            break;
        };
        let fresh = displays(&edited, &mut IncrementalEngine::new());
        assert!(
            displays(&edited, &mut engine) == fresh,
            "{path}: edit {index} shows outdated results"
        );
        assert!(
            displays(&original, &mut engine) == first,
            "{path}: undoing edit {index} does not restore the displays"
        );
    }
}

#[test]
fn beam_deflection() {
    check("../../examples/worksheets/beam_deflection.mcrab");
}

#[test]
fn ode_damped_oscillator() {
    check("../../examples/worksheets/ode_damped_oscillator.mcrab");
}

#[test]
fn symbolic_algebra() {
    check("../../examples/worksheets/symbolic_algebra.mcrab");
}

#[test]
fn statistics_fit() {
    check("../../examples/worksheets/statistics_fit.mcrab");
}

#[test]
fn every_plot_kind() {
    check("tests/fixtures/plots.mcrab");
}
