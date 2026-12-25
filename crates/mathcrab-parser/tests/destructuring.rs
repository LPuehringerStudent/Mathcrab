//! Parsing and evaluation of destructuring definitions and local assignments.

use mathcrab_core::{Environment, Expr, Statement, Value, format_value};
use mathcrab_parser::parse_statement;

fn eval_lines(lines: &[&str]) -> String {
    let mut env = Environment::new();
    let mut last = String::new();
    for line in lines {
        let statement = parse_statement(line).unwrap_or_else(|error| panic!("{line}: {error}"));
        let value = env
            .exec(&statement)
            .unwrap_or_else(|error| panic!("{line}: {error}"));
        last = format_value(&value, &Default::default());
    }
    last
}

#[test]
fn parses_matrix_and_vector_destructuring_definitions() {
    let statement = parse_statement("[a; b] := [1; 2]").unwrap();
    assert!(matches!(statement, Statement::DefineDestructure { .. }));
    assert_eq!(statement.defined_names(), vec!["a", "b"]);

    let statement = parse_statement("[a, b] := [3, 4]").unwrap();
    let Statement::DefineDestructure { target, .. } = &statement else {
        panic!("expected destructuring definition, got {statement:?}");
    };
    assert!(matches!(target, Expr::Vector(items) if items.len() == 2));
    assert_eq!(statement.defined_names(), vec!["a", "b"]);

    let statement = parse_statement("[x[i+1]; y[i+1]] := [i; i^2]").unwrap();
    let Statement::DefineDestructure { target, .. } = &statement else {
        panic!("expected destructuring definition");
    };
    assert_eq!(target.destructure_shape(), Some((2, 1)));
    assert_eq!(
        target.destructure_entries().unwrap()[0],
        Expr::Index {
            target: Box::new(Expr::Ident("x".into())),
            indices: vec![Expr::Binary {
                op: mathcrab_core::BinOp::Add,
                lhs: Box::new(Expr::Ident("i".into())),
                rhs: Box::new(Expr::Number(1.0)),
            }],
        }
    );
}

#[test]
fn evaluates_vector_matrix_and_global_destructuring() {
    assert_eq!(eval_lines(&["[a; b] := [1; 2]", "a + b"]), "3");
    assert_eq!(eval_lines(&["[a, b] := [3, 4]", "a * b"]), "12");
    assert_eq!(eval_lines(&["[a; b] ≡ [5; 6]", "a - b"]), "-1");
    assert_eq!(
        eval_lines(&["a := 1", "b := 2", "[a; b] := [b; a]", "[a; b]"]),
        "[2; 1]"
    );
    assert_eq!(
        eval_lines(&["M := [1, 2; 3, 4]", "[p, q; r, s] := M", "p + q + r + s"]),
        "10"
    );
}

#[test]
fn indexed_destructuring_iterates_over_ranges() {
    assert_eq!(
        eval_lines(&[
            "x[0] := 1",
            "y[0] := 2",
            "n := 0..2",
            "[x[n+1]; y[n+1]] := [x[n] + 1; y[n] + 2]",
            "x",
        ]),
        "[1, 2, 3, 4]"
    );
    assert_eq!(
        eval_lines(&[
            "x[0] := 1",
            "y[0] := 2",
            "n := 0..2",
            "[x[n+1]; y[n+1]] := [x[n] + 1; y[n] + 2]",
            "y",
        ]),
        "[2, 4, 6, 8]"
    );
}

#[test]
fn destructuring_definition_can_show_its_value() {
    let statement = parse_statement("[a; b] := [1; 2] =").unwrap();
    assert!(matches!(statement, Statement::ShownDefinition { .. }));
    assert_eq!(statement.defined_name(), Some("a"));
    assert_eq!(statement.defined_names(), vec!["a", "b"]);
}

#[test]
fn dimension_mismatch_is_reported_when_evaluating() {
    let mut env = Environment::new();
    let statement = parse_statement("[a; b] := [1; 2; 3]").unwrap();
    assert!(env.exec(&statement).is_err());
    let statement = parse_statement("[a; b] := [1, 2]").unwrap();
    // A vector is equivalent to one column, so `[1, 2]` matches `[a; b]`.
    assert!(env.exec(&statement).is_ok());
}

#[test]
fn parses_and_evaluates_program_local_destructuring() {
    for source in [
        "{ [a; b] <- [1; 2]; a + b }",
        "{ [a; b] ← [1; 2]; a + b }",
        "{ [a, b] <- [1; 2]; a + b }",
    ] {
        let statement = parse_statement(source).unwrap();
        let Statement::Evaluate(Expr::Program(steps)) = &statement else {
            panic!("expected program for {source}: {statement:?}");
        };
        assert!(
            matches!(
                &steps[0],
                mathcrab_core::ProgramStep::LocalDestructure { .. }
            ),
            "{source}: {:?}",
            steps[0]
        );
        let mut env = Environment::new();
        assert_eq!(
            format_value(&env.exec(&statement).unwrap(), &Default::default()),
            "3",
            "{source}"
        );
    }

    assert_eq!(eval_lines(&["{ [a; b] <- [1; 2]; [b; a] }"]), "[2; 1]");
    assert_eq!(eval_lines(&["{ [x[0]; x[1]] <- [4; 5]; x }"]), "[4, 5]");
    let mut env = Environment::new();
    let bad = parse_statement("{ [a; b] <- [1]; a }").unwrap();
    assert!(matches!(
        env.exec(&bad).unwrap_err(),
        mathcrab_core::ValueError::DimensionMismatch
    ));
}

#[test]
fn destructuring_result_value_is_the_right_hand_side() {
    let mut env = Environment::new();
    let statement = parse_statement("[a; b] := [7; 8]").unwrap();
    let value = env.exec(&statement).unwrap();
    assert_eq!(format_value(&value, &Default::default()), "[7; 8]");
    assert!(matches!(env.get("a"), Some(Value::Number(_))));
}
