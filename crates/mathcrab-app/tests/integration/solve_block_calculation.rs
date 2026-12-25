//! Solve blocks as part of the calculation of the whole worksheet, and long
//! calculations in the background.

use std::time::{Duration, Instant};

use mathcrab_app::domain::{EvalOutcome, RegionDisplayKind, evaluate_worksheet};
use mathcrab_app::recalc::{IncrementalEngine, RegionSpec, RegionState};
use mathcrab_document::{
    MathFormat, Position, Region, RegionKind, SolveBlock, SolveBlockChild, SolveBlockRole,
    Worksheet,
};
use mathcrab_parser::parse_statement;

fn block(lines: &[(SolveBlockRole, &str)]) -> SolveBlock {
    let children = lines.iter().enumerate().map(|(index, (role, source))| {
        let statement =
            parse_statement(source).unwrap_or_else(|error| panic!("{source}: {error:?}"));
        SolveBlockChild {
            role: *role,
            region: Region {
                id: 100 + index as u64,
                pos: Position::default(),
                kind: RegionKind::Math(statement),
                disable_calc: false,
                show_border: false,
                optimize: false,
                display_unit: None,
                result_format: None,
                math_format: MathFormat::default(),
                tag: None,
            },
        }
    });
    SolveBlock {
        children: children.collect(),
    }
}

fn math(id: u64, source: &str) -> RegionSpec {
    RegionSpec::math(id, source, parse_statement(source).unwrap())
}

fn shown(engine: &IncrementalEngine, id: u64) -> String {
    let options = mathcrab_core::FormatOptions::default();
    engine.evaluation(id).unwrap().outcome_signature(&options)
}

#[test]
fn later_regions_use_what_a_block_solved() {
    let find = block(&[
        (SolveBlockRole::Guess, "x := 1"),
        (SolveBlockRole::Constraint, "x^2 == c"),
        (SolveBlockRole::Solver, "root := Find(x)"),
    ]);
    let mut engine = IncrementalEngine::new();
    let mut specs = vec![
        math(1, "c := 9"),
        RegionSpec::solve_block(2, find),
        math(3, "round(10*root, 6)"),
        math(4, "7"),
    ];
    engine.sync(&specs);
    assert!(
        shown(&engine, 3).contains("value:30"),
        "{}",
        shown(&engine, 3)
    );
    // A change above solves again and reaches what depends on the block.
    specs[0] = math(1, "c := 16");
    let report = engine.sync(&specs);
    assert_eq!(report.evaluated, vec![1, 2, 3]);
    assert!(
        shown(&engine, 3).contains("value:40"),
        "{}",
        shown(&engine, 3)
    );
    // Anything else leaves the block alone.
    specs[3] = math(4, "8");
    assert_eq!(engine.sync(&specs).evaluated, vec![4]);
    assert!(shown(&engine, 3).contains("value:40"));
}

#[test]
fn a_worksheet_shows_and_uses_solutions_of_differential_equations() {
    let mut worksheet = Worksheet::new("ode");
    let at = |y: f32| Position { x: 20.0, y };
    worksheet.add(
        at(10.0),
        RegionKind::Math(parse_statement("k := 4").unwrap()),
    );
    let solve = worksheet.add(
        at(40.0),
        RegionKind::SolveBlock(block(&[
            (SolveBlockRole::Constraint, "y''(x) + k*y(x) == 0"),
            (SolveBlockRole::Constraint, "y(0) == 1"),
            (SolveBlockRole::Constraint, "y'(0) == 0"),
            (SolveBlockRole::Solver, "Odesolve(y(x), 5)"),
        ])),
    );
    let value = worksheet.add(
        at(300.0),
        RegionKind::Math(parse_statement("y(pi)").unwrap()),
    );
    let displays = evaluate_worksheet(&worksheet);
    let outcome = |id: u64| {
        let display = displays.iter().find(|display| display.id == id).unwrap();
        match &display.kind {
            RegionDisplayKind::Math { outcome, .. } => outcome.clone(),
            other => panic!("{other:?}"),
        }
    };
    assert!(worksheet.region(solve).is_some());
    let Some(EvalOutcome::Value(result)) = outcome(103) else {
        panic!("{:?}", outcome(103));
    };
    assert_eq!(result, "y(x)");
    let Some(EvalOutcome::Value(result)) = outcome(value) else {
        panic!("{:?}", outcome(value));
    };
    assert_eq!(result, "1");
}

/// A calculation that takes far longer than anybody waits.
const LONG: &str = "sum(sum(sin(i*j), j, 1, 100000), i, 1, 100000)";

fn long_spec(id: u64) -> RegionSpec {
    let call = parse_statement(LONG).unwrap_or_else(|error| panic!("{error:?}"));
    RegionSpec::math(id, LONG, call)
}

#[test]
fn long_calculations_go_on_in_the_background() {
    let mut engine = IncrementalEngine::new();
    engine.set_patience(Some(Duration::from_millis(20)));
    let specs = vec![math(1, "a := 2"), long_spec(2)];
    let before = Instant::now();
    engine.sync(&specs);
    assert!(before.elapsed() < Duration::from_secs(2));
    assert!(engine.is_running());
    assert!(!engine.poll());
    assert_eq!(engine.state(2), Some(RegionState::Pending));
    // Building the page again does not start over.
    engine.prepare_snapshot(&specs);
    engine.sync(&specs);
    assert!(engine.is_running());
    // Replacing the slow line ends its calculation.
    engine.sync(&[math(1, "a := 2"), math(2, "a + 1")]);
    let deadline = Instant::now() + Duration::from_secs(20);
    while engine.is_running() {
        assert!(Instant::now() < deadline);
        engine.poll();
        std::thread::sleep(Duration::from_millis(1));
    }
    assert!(
        shown(&engine, 2).contains("value:3"),
        "{}",
        shown(&engine, 2)
    );
    // So does stopping it; the result is then out of date.
    engine.sync(&specs);
    assert!(engine.is_running());
    engine.cancel_pending();
    assert!(!engine.is_running());
    assert!(engine.needs_calculation());
}

#[test]
fn quick_results_do_not_wait_for_slow_ones() {
    let mut engine = IncrementalEngine::new();
    engine.set_patience(Some(Duration::ZERO));
    let specs = [math(1, "a := 2"), math(2, "a + 1"), long_spec(3)];
    engine.sync(&specs);
    let deadline = Instant::now() + Duration::from_secs(20);
    while engine.state(2) != Some(RegionState::Ok) {
        assert!(Instant::now() < deadline);
        engine.poll();
        std::thread::sleep(Duration::from_millis(1));
    }
    assert!(shown(&engine, 2).contains("value:3"));
    assert!(engine.is_running());
    assert_eq!(engine.state(3), Some(RegionState::Pending));
}

#[test]
fn a_stopped_calculation_waits_until_it_is_wanted() {
    let mut engine = IncrementalEngine::new();
    engine.set_patience(Some(Duration::from_millis(20)));
    let mut slow = long_spec(2);
    slow.statement = Some(parse_statement(&format!("s := {LONG}")).unwrap());
    let mut specs = vec![math(1, "a := 2"), slow, math(3, "a + 1")];
    engine.sync(&specs);
    assert!(engine.is_running());
    engine.stop();
    // Neither drawing the page nor work elsewhere starts it again.
    engine.prepare_snapshot(&specs);
    assert!(!engine.has_pending());
    assert!(engine.needs_calculation());
    specs.push(math(4, "a + 2"));
    engine.sync(&specs);
    engine.finish();
    assert!(shown(&engine, 4).contains("value:4"));
    assert_eq!(engine.state(2), Some(RegionState::Pending));
    // Using its result does, and so does asking for a calculation.
    specs.push(math(5, "s + 1"));
    engine.sync(&specs);
    assert!(engine.is_running());
    engine.stop();
    engine.sync(&specs);
    assert!(!engine.is_running());
    engine.resume();
    engine.sync(&specs);
    assert!(engine.is_running());
}

#[test]
fn waiting_for_a_background_calculation_gives_its_results() {
    let mut engine = IncrementalEngine::new();
    engine.set_patience(Some(Duration::ZERO));
    let specs = vec![math(1, "a := 2"), math(2, "sum(a, i, 1, 20000)")];
    engine.sync(&specs);
    engine.finish();
    assert!(
        shown(&engine, 2).contains("value:40000"),
        "{}",
        shown(&engine, 2)
    );
}
