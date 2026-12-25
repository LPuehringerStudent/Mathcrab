//! Destructuring vector and matrix definitions and program assignments.

use mathcrab_core::program::ProgramStep;
use mathcrab_core::{
    Dimension, Environment, Expr, FormatOptions, RangeValue, Statement, Value, ValueError,
    format_value,
};

fn num(value: f64) -> Expr {
    Expr::Number(value)
}

fn id(name: &str) -> Expr {
    Expr::Ident(name.to_string())
}

fn index(target: &str, indices: &[Expr]) -> Expr {
    Expr::Index {
        target: Box::new(id(target)),
        indices: indices.to_vec(),
    }
}

fn matrix(rows: usize, cols: usize, data: Vec<Expr>) -> Expr {
    Expr::Matrix { rows, cols, data }
}

fn text(value: &Value) -> String {
    format_value(value, &FormatOptions::default())
}

fn exec(env: &mut Environment, statement: Statement) -> Result<Value, ValueError> {
    env.exec(&statement)
}

fn define(name: &str, expr: Expr) -> Statement {
    Statement::Define {
        name: name.to_string(),
        expr,
    }
}

#[test]
fn matrix_definition_assigns_each_target_in_row_major_order() {
    let mut env = Environment::new();
    let target = matrix(2, 2, vec![id("a"), id("b"), id("c"), id("d")]);
    let rhs = matrix(2, 2, vec![num(1.0), num(2.0), num(3.0), num(4.0)]);
    let value = exec(&mut env, Statement::DefineDestructure { target, expr: rhs }).unwrap();
    assert_eq!(text(&value), "[1, 2; 3, 4]");
    for (name, expected) in [("a", 1.0), ("b", 2.0), ("c", 3.0), ("d", 4.0)] {
        assert_eq!(
            text(&env.eval(&id(name)).unwrap()),
            format!("{}", expected as i64)
        );
    }
}

#[test]
fn vector_and_one_column_matrix_shapes_are_interchangeable() {
    // Matrix target from a vector right-hand side (vector is a column).
    let mut env = Environment::new();
    let target = matrix(2, 1, vec![id("a"), id("b")]);
    let rhs = Expr::Vector(vec![num(3.0), num(4.0)]);
    exec(&mut env, Statement::DefineDestructure { target, expr: rhs }).unwrap();
    assert_eq!(text(&env.eval(&id("a")).unwrap()), "3");
    assert_eq!(text(&env.eval(&id("b")).unwrap()), "4");

    // Vector target from a one-column matrix right-hand side.
    let target = Expr::Vector(vec![id("c"), id("d")]);
    let rhs = matrix(2, 1, vec![num(5.0), num(6.0)]);
    exec(&mut env, Statement::DefineDestructure { target, expr: rhs }).unwrap();
    assert_eq!(text(&env.eval(&id("c")).unwrap()), "5");
    assert_eq!(text(&env.eval(&id("d")).unwrap()), "6");
}

#[test]
fn right_hand_side_is_evaluated_before_any_target_is_written() {
    let mut env = Environment::new();
    exec(&mut env, define("a", num(1.0))).unwrap();
    exec(&mut env, define("b", num(2.0))).unwrap();
    let target = matrix(2, 1, vec![id("a"), id("b")]);
    let rhs = matrix(2, 1, vec![id("b"), id("a")]);
    exec(
        &mut env,
        Statement::DefineDestructure {
            target: target.clone(),
            expr: rhs,
        },
    )
    .unwrap();
    assert_eq!(text(&env.eval(&id("a")).unwrap()), "2");
    assert_eq!(text(&env.eval(&id("b")).unwrap()), "1");

    // Indexed targets swap elements of one matrix without clobbering either.
    exec(
        &mut env,
        define("v", matrix(2, 1, vec![num(10.0), num(20.0)])),
    )
    .unwrap();
    let target = matrix(2, 1, vec![index("v", &[num(0.0)]), index("v", &[num(1.0)])]);
    let rhs = matrix(2, 1, vec![index("v", &[num(1.0)]), index("v", &[num(0.0)])]);
    exec(&mut env, Statement::DefineDestructure { target, expr: rhs }).unwrap();
    assert_eq!(text(&env.eval(&id("v")).unwrap()), "[20; 10]");
}

#[test]
fn mismatched_shapes_and_bad_targets_are_rejected() {
    let mut env = Environment::new();
    let target = matrix(2, 1, vec![id("a"), id("b")]);
    let error = exec(
        &mut env,
        Statement::DefineDestructure {
            target: target.clone(),
            expr: matrix(3, 1, vec![num(1.0), num(2.0), num(3.0)]),
        },
    )
    .unwrap_err();
    assert_eq!(error, ValueError::DimensionMismatch);

    let error = exec(
        &mut env,
        Statement::DefineDestructure {
            target: target.clone(),
            expr: matrix(1, 2, vec![num(1.0), num(2.0)]),
        },
    )
    .unwrap_err();
    assert_eq!(error, ValueError::DimensionMismatch);

    let error = exec(
        &mut env,
        Statement::DefineDestructure {
            target: target.clone(),
            expr: num(1.0),
        },
    )
    .unwrap_err();
    assert!(matches!(error, ValueError::TypeMismatch { .. }));

    let error = exec(
        &mut env,
        Statement::DefineDestructure {
            target: matrix(2, 1, vec![num(1.0), id("b")]),
            expr: matrix(2, 1, vec![num(1.0), num(2.0)]),
        },
    )
    .unwrap_err();
    assert!(matches!(error, ValueError::InvalidArgument(_)));
}

#[test]
fn failed_destructuring_leaves_existing_values_alone() {
    let mut env = Environment::new();
    exec(&mut env, define("a", num(7.0))).unwrap();
    exec(&mut env, define("b", num(8.0))).unwrap();
    let target = matrix(2, 1, vec![id("a"), id("b")]);
    let result = exec(
        &mut env,
        Statement::DefineDestructure {
            target,
            expr: matrix(2, 1, vec![num(1.0), id("missing")]),
        },
    );
    assert!(result.is_err());
    assert_eq!(text(&env.eval(&id("a")).unwrap()), "7");
    assert_eq!(text(&env.eval(&id("b")).unwrap()), "8");
}

#[test]
fn indexed_targets_iterate_over_range_variables() {
    let mut env = Environment::new();
    let range =
        Value::Range(RangeValue::new(0.0, 1.0, 2.0, Dimension::DIMENSIONLESS, None).unwrap());
    env.define("n", range);
    exec(
        &mut env,
        Statement::DefineElements {
            target: index("x", &[num(0.0)]),
            expr: num(1.0),
        },
    )
    .unwrap();
    exec(
        &mut env,
        Statement::DefineElements {
            target: index("y", &[num(0.0)]),
            expr: num(2.0),
        },
    )
    .unwrap();
    let target = matrix(
        2,
        1,
        vec![
            index(
                "x",
                &[Expr::Binary {
                    op: mathcrab_core::BinOp::Add,
                    lhs: Box::new(id("n")),
                    rhs: Box::new(num(1.0)),
                }],
            ),
            index(
                "y",
                &[Expr::Binary {
                    op: mathcrab_core::BinOp::Add,
                    lhs: Box::new(id("n")),
                    rhs: Box::new(num(1.0)),
                }],
            ),
        ],
    );
    let rhs = matrix(
        2,
        1,
        vec![
            Expr::Binary {
                op: mathcrab_core::BinOp::Add,
                lhs: Box::new(index("x", &[id("n")])),
                rhs: Box::new(num(1.0)),
            },
            Expr::Binary {
                op: mathcrab_core::BinOp::Add,
                lhs: Box::new(index("y", &[id("n")])),
                rhs: Box::new(num(2.0)),
            },
        ],
    );
    exec(&mut env, Statement::DefineDestructure { target, expr: rhs }).unwrap();
    assert_eq!(text(&env.eval(&id("x")).unwrap()), "[1, 2, 3, 4]");
    assert_eq!(text(&env.eval(&id("y")).unwrap()), "[2, 4, 6, 8]");
    // Range variables are restored after the definition ran.
    assert!(matches!(env.get("n"), Some(Value::Range(_))));
}

#[test]
fn global_destructuring_defines_the_same_targets() {
    let mut env = Environment::new();
    exec(
        &mut env,
        Statement::GlobalDefineDestructure {
            target: Expr::Vector(vec![id("a"), id("b")]),
            expr: Expr::Vector(vec![num(4.0), num(5.0)]),
        },
    )
    .unwrap();
    assert_eq!(text(&env.eval(&id("a")).unwrap()), "4");
    assert_eq!(text(&env.eval(&id("b")).unwrap()), "5");
}

#[test]
fn program_destructuring_swaps_locals() {
    let program = Expr::Program(vec![
        ProgramStep::LocalAssign {
            target: id("a"),
            expr: num(1.0),
        },
        ProgramStep::LocalAssign {
            target: id("b"),
            expr: num(2.0),
        },
        ProgramStep::LocalDestructure {
            target: matrix(2, 1, vec![id("a"), id("b")]),
            expr: matrix(2, 1, vec![id("b"), id("a")]),
        },
        ProgramStep::Expr(matrix(2, 1, vec![id("a"), id("b")])),
    ]);
    let env = Environment::new();
    assert_eq!(text(&env.eval(&program).unwrap()), "[2; 1]");
}

#[test]
fn program_destructuring_can_create_and_update_local_indexed_arrays() {
    let program = Expr::Program(vec![
        ProgramStep::LocalDestructure {
            target: matrix(2, 1, vec![index("x", &[num(0.0)]), index("x", &[num(1.0)])]),
            expr: Expr::Vector(vec![num(10.0), num(20.0)]),
        },
        ProgramStep::Expr(id("x")),
    ]);
    let env = Environment::new();
    assert_eq!(text(&env.eval(&program).unwrap()), "[10, 20]");
}

#[test]
fn program_destructuring_checks_shapes_and_reports_errors() {
    let program = Expr::Program(vec![ProgramStep::LocalDestructure {
        target: matrix(2, 1, vec![id("a"), id("b")]),
        expr: Expr::Vector(vec![num(1.0)]),
    }]);
    let env = Environment::new();
    assert_eq!(
        env.eval(&program).unwrap_err(),
        ValueError::DimensionMismatch
    );
}

#[test]
fn destructuring_helpers_report_names_and_shapes() {
    let target = Expr::Vector(vec![id("a"), id("b")]);
    assert_eq!(target.destructure_shape(), Some((2, 1)));
    assert_eq!(target.destructure_entries().map(<[Expr]>::len), Some(2));
    let statement = Statement::DefineDestructure {
        target,
        expr: Expr::Vector(vec![num(1.0), num(2.0)]),
    };
    assert_eq!(statement.defined_names(), vec!["a", "b"]);
    assert_eq!(statement.defined_name(), Some("a"));
    assert!(matches!(
        statement.with_shown_value(mathcrab_core::NumericEval { unit: None }),
        Statement::ShownDefinition { .. }
    ));
}
