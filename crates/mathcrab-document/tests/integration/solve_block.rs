//! Solve-block evaluation shared by the desktop application and CLI.

use mathcrab_core::{Dimension, Environment, FormatOptions, Number, Value, format_value};
use mathcrab_document::solve_block::{bind_solution, evaluate_solve_block};
use mathcrab_document::{
    MathFormat, Position, Region, RegionKind, SolveBlock, SolveBlockChild, SolveBlockRole,
};
use mathcrab_parser::parse_statement;

fn child(id: u64, role: SolveBlockRole, source: &str) -> SolveBlockChild {
    let statement = parse_statement(source).unwrap_or_else(|error| panic!("{source}: {error}"));
    SolveBlockChild {
        role,
        region: Region {
            id,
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
}

fn block(children: Vec<SolveBlockChild>) -> SolveBlock {
    SolveBlock { children }
}

fn eval_statement(env: &mut Environment, source: &str) -> Value {
    let statement = parse_statement(source).unwrap_or_else(|error| panic!("{source}: {error}"));
    env.exec(&statement)
        .unwrap_or_else(|error| panic!("{source}: {error}"))
}

fn solve(block: &SolveBlock, env: &Environment) -> Vec<(String, Value)> {
    let evaluation = evaluate_solve_block(block, env, &FormatOptions::default())
        .unwrap_or_else(|error| panic!("solve failed: {error}"));
    evaluation.solution
}

fn approx(value: &Value) -> f64 {
    match value {
        Value::Number(Number::Real(x)) => *x,
        Value::Quantity(quantity) => quantity.value.re(),
        other => panic!("expected numeric scalar, got {other:?}"),
    }
}

#[test]
fn solver_names_are_case_insensitive() {
    let env = Environment::new();
    let lower = block(vec![
        child(0, SolveBlockRole::Guess, "x := 1"),
        child(1, SolveBlockRole::Constraint, "x^2 == 4"),
        child(2, SolveBlockRole::Solver, "find(x)"),
    ]);
    let solution = solve(&lower, &env);
    assert_eq!(solution[0].0, "x");
    assert!((approx(&solution[0].1) - 2.0).abs() < 1e-6);

    let upper = block(vec![
        child(0, SolveBlockRole::Guess, "x := 1"),
        child(1, SolveBlockRole::Constraint, "x^2 == 4"),
        child(2, SolveBlockRole::Solver, "FIND(x)"),
    ]);
    assert!((approx(&solve(&upper, &env)[0].1) - 2.0).abs() < 1e-6);

    let maximize = block(vec![
        child(0, SolveBlockRole::Guess, "x := 0"),
        child(1, SolveBlockRole::Guess, "y := 0"),
        child(
            2,
            SolveBlockRole::Guess,
            "Lf(x, y) := 1 - (x - 2)^2 - (y - 3)^2",
        ),
        child(3, SolveBlockRole::Solver, "maximize(Lf, x, y)"),
    ]);
    let solution = solve(&maximize, &env);
    assert!((approx(&solution[0].1) - 2.0).abs() < 1e-3);
    assert!((approx(&solution[1].1) - 3.0).abs() < 1e-3);

    let minerr = block(vec![
        child(0, SolveBlockRole::Guess, "x := 0"),
        child(1, SolveBlockRole::Constraint, "x == 1"),
        child(2, SolveBlockRole::Constraint, "x == 2"),
        child(3, SolveBlockRole::Solver, "minerr(x)"),
    ]);
    assert!((approx(&solve(&minerr, &env)[0].1) - 1.5).abs() < 1e-5);
}

#[test]
fn top_level_guess_values_and_units_are_preserved() {
    let mut env = Environment::new();
    env.define(
        "x",
        Value::Quantity(
            mathcrab_core::QuantityValue::new(
                Number::real(1.0).unwrap(),
                Dimension::LENGTH,
                Some("m".into()),
            )
            .unwrap(),
        ),
    );
    let length_block = block(vec![
        child(0, SolveBlockRole::Constraint, "x^2 == 4 m^2"),
        child(1, SolveBlockRole::Solver, "Find(x)"),
    ]);
    let solution = solve(&length_block, &env);
    match &solution[0].1 {
        Value::Quantity(quantity) => {
            assert_eq!(quantity.dim, Dimension::LENGTH);
            assert!((quantity.value.re() - 2.0).abs() < 1e-6);
        }
        other => panic!("expected length quantity, got {other:?}"),
    }

    let mut result_env = env.clone();
    let evaluation = evaluate_solve_block(&length_block, &env, &FormatOptions::default()).unwrap();
    bind_solution(&mut result_env, &evaluation);
    let value = eval_statement(&mut result_env, "x");
    assert_eq!(
        format_value(
            &value,
            &FormatOptions {
                show_units: true,
                ..FormatOptions::default()
            }
        ),
        "2 m"
    );
}

#[test]
fn parameterized_solve_block_functions_solve_when_called() {
    let env = Environment::new();
    let parameterized = block(vec![
        child(0, SolveBlockRole::Guess, "x := 1"),
        child(1, SolveBlockRole::Guess, "y := 1"),
        child(2, SolveBlockRole::Constraint, "x + y == p"),
        child(3, SolveBlockRole::Constraint, "x - y == 2"),
        child(4, SolveBlockRole::Solver, "f(p) := Find(x, y)"),
    ]);
    let evaluation = evaluate_solve_block(&parameterized, &env, &FormatOptions::default()).unwrap();
    let mut call_env = env.clone();
    bind_solution(&mut call_env, &evaluation);
    let result = eval_statement(&mut call_env, "f(5)");
    let Value::Vector(values) = result else {
        panic!("expected solution vector, got {result:?}");
    };
    assert!((approx(&values[0]) - 3.5).abs() < 1e-5);
    assert!((approx(&values[1]) - 1.5).abs() < 1e-5);

    // A guess-point function uses its parameters as the initial guesses.
    let guess_point = block(vec![
        child(0, SolveBlockRole::Constraint, "x^2 + y^2 == 13"),
        child(1, SolveBlockRole::Constraint, "x + y == 5"),
        child(2, SolveBlockRole::Solver, "Pt(x, y) := Find(x, y)"),
    ]);
    let evaluation = evaluate_solve_block(&guess_point, &env, &FormatOptions::default()).unwrap();
    let mut point_env = env.clone();
    bind_solution(&mut point_env, &evaluation);
    let result = eval_statement(&mut point_env, "Pt(3, 1)");
    let Value::Vector(values) = result else {
        panic!("expected solution vector, got {result:?}");
    };
    assert!((approx(&values[0]) - 3.0).abs() < 1e-5);
    assert!((approx(&values[1]) - 2.0).abs() < 1e-5);
}

#[test]
fn real_guess_falls_back_to_complex_root() {
    let env = Environment::new();
    let complex_block = block(vec![
        child(0, SolveBlockRole::Guess, "z := 1"),
        child(1, SolveBlockRole::Constraint, "sin(z) == z^2 + 1"),
        child(2, SolveBlockRole::Solver, "Find(z)"),
    ]);
    let evaluation = evaluate_solve_block(&complex_block, &env, &FormatOptions::default()).unwrap();
    let mut solution_env = env.clone();
    bind_solution(&mut solution_env, &evaluation);
    let z = eval_statement(&mut solution_env, "z");
    match &z {
        Value::Number(Number::Complex(c)) => assert!(c.im.abs() > 1e-3, "{z:?}"),
        other => panic!("expected complex root, got {other:?}"),
    }
    let residual = eval_statement(&mut solution_env, "abs(sin(z) - (z^2 + 1))");
    assert!(approx(&residual) < 1e-4, "residual={}", approx(&residual));
}

#[test]
fn odesolve_algebraic_constraint_solves_and_binds_functions() {
    let env = Environment::new();
    let ode = block(vec![
        child(0, SolveBlockRole::Constraint, "y(t) == x(t)"),
        child(1, SolveBlockRole::Constraint, "x''(t) == -x(t)"),
        child(2, SolveBlockRole::Constraint, "x(0) == 1"),
        child(3, SolveBlockRole::Constraint, "x'(0) == 0"),
        child(4, SolveBlockRole::Solver, "Odesolve([x(t); y(t)], 1, 50)"),
    ]);
    let evaluation = evaluate_solve_block(&ode, &env, &FormatOptions::default())
        .unwrap_or_else(|error| panic!("odesolve failed: {error}"));
    let mut ode_env = env.clone();
    bind_solution(&mut ode_env, &evaluation);
    let x = approx(&eval_statement(&mut ode_env, "x(0.5)"));
    let y = approx(&eval_statement(&mut ode_env, "y(0.5)"));
    assert!((x - 0.5_f64.cos()).abs() < 1e-3, "x(0.5)={x}");
    assert!((y - 0.5_f64.cos()).abs() < 1e-3, "y(0.5)={y}");
}
