//! The allocation-free evaluation paths must be indistinguishable from the
//! general evaluator, including on the inputs they decline.

use mathcrab_core::{BinOp, Environment, Expr, ProgramStep, Statement, Value, ValueError};

fn num(x: f64) -> Expr {
    Expr::Number(x)
}

fn ident(name: &str) -> Expr {
    Expr::Ident(name.into())
}

fn binary(op: BinOp, lhs: Expr, rhs: Expr) -> Expr {
    Expr::Binary {
        op,
        lhs: Box::new(lhs),
        rhs: Box::new(rhs),
    }
}

fn element(name: &str, index: Expr) -> Expr {
    Expr::Index {
        target: Box::new(ident(name)),
        indices: vec![index],
    }
}

fn assign(target: Expr, expr: Expr) -> ProgramStep {
    ProgramStep::LocalAssign { target, expr }
}

fn define(env: &mut Environment, name: &str, expr: Expr) {
    env.exec(&Statement::Define {
        name: name.into(),
        expr,
    })
    .unwrap();
}

fn vector(values: &[f64]) -> Expr {
    Expr::Vector(values.iter().copied().map(num).collect())
}

fn eval(env: &Environment, expr: &Expr) -> Result<Value, ValueError> {
    env.eval(expr)
}

#[test]
fn local_element_assignment_leaves_the_global_untouched() {
    let mut env = Environment::new();
    define(&mut env, "v", vector(&[1.0, 2.0, 3.0]));
    let program = Expr::Program(vec![
        assign(element("v", num(1.0)), num(20.0)),
        assign(element("v", num(4.0)), num(5.0)),
        ProgramStep::Expr(ident("v")),
    ]);
    let local = eval(&env, &program).unwrap();
    assert_eq!(
        local,
        eval(&env, &vector(&[1.0, 20.0, 3.0, 0.0, 5.0])).unwrap()
    );
    assert_eq!(
        eval(&env, &ident("v")).unwrap(),
        eval(&env, &vector(&[1.0, 2.0, 3.0])).unwrap()
    );
}

#[test]
fn copied_arrays_do_not_alias() {
    let env = Environment::new();
    let program = Expr::Program(vec![
        assign(ident("a"), vector(&[1.0, 2.0])),
        assign(ident("b"), ident("a")),
        assign(element("b", num(0.0)), num(9.0)),
        ProgramStep::Expr(binary(
            BinOp::Add,
            binary(BinOp::Mul, num(10.0), element("a", num(0.0))),
            element("b", num(0.0)),
        )),
    ]);
    assert_eq!(eval(&env, &program), eval(&env, &num(19.0)));
}

#[test]
fn failed_element_assignment_keeps_the_array() {
    let env = Environment::new();
    let program = Expr::Program(vec![
        assign(ident("a"), vector(&[1.0, 2.0])),
        ProgramStep::Try {
            body: vec![assign(element("a", num(0.5)), num(9.0))],
            on_error: vec![],
        },
        ProgramStep::Try {
            body: vec![assign(
                element("a", num(3.0)),
                Expr::Range {
                    start: Box::new(num(0.0)),
                    next: None,
                    end: Box::new(num(2.0)),
                },
            )],
            on_error: vec![],
        },
        ProgramStep::Expr(ident("a")),
    ]);
    assert_eq!(eval(&env, &program), eval(&env, &vector(&[1.0, 2.0])));
}

#[test]
fn errors_come_from_the_general_evaluator() {
    let mut env = Environment::new();
    define(&mut env, "v", vector(&[1.0, 2.0]));
    let half = eval(
        &env,
        &element("v", binary(BinOp::Add, num(0.25), num(0.25))),
    );
    assert!(matches!(half, Err(ValueError::TypeMismatch { .. })));
    let outside = eval(&env, &element("v", binary(BinOp::Add, num(1.0), num(1.0))));
    assert_eq!(
        outside,
        Err(ValueError::IndexOutOfBounds {
            axis: "index",
            index: 2,
            len: 2
        })
    );
    assert_eq!(
        eval(&env, &binary(BinOp::Div, num(1.0), num(0.0))),
        Err(ValueError::DivisionByZero)
    );
    assert_eq!(
        eval(&env, &binary(BinOp::Mul, num(1e300), num(1e300))),
        Err(ValueError::NonFiniteResult)
    );
}

#[test]
fn bindings_shadow_builtins_in_every_path() {
    let mut env = Environment::new();
    env.exec(&Statement::DefineFunction {
        name: "sin".into(),
        params: vec!["x".into()],
        body: binary(BinOp::Mul, num(2.0), ident("x")),
    })
    .unwrap();
    let call = Expr::Call {
        name: "sin".into(),
        args: vec![num(4.0)],
    };
    assert_eq!(
        eval(&env, &binary(BinOp::Add, call, num(1.0))),
        eval(&env, &num(9.0))
    );
}

#[test]
fn quantity_arithmetic_keeps_the_display_unit_rules() {
    let mut env = Environment::new();
    define(&mut env, "kN", num(1000.0));
    define(
        &mut env,
        "F",
        Expr::Call {
            name: "to_unit".into(),
            args: vec![
                binary(BinOp::Mul, num(3.0), ident("N")),
                Expr::String("N".into()),
            ],
        },
    );
    let display = |expr: Expr| match eval(&env, &expr).unwrap() {
        Value::Quantity(quantity) => quantity.display,
        other => panic!("expected a quantity, got {other:?}"),
    };
    let unit = display(ident("F"));
    assert!(unit.is_some());
    // Scaling and adding keep the unit; products of quantities drop it.
    assert_eq!(display(binary(BinOp::Mul, num(2.0), ident("F"))), unit);
    assert_eq!(display(binary(BinOp::Div, ident("F"), num(2.0))), unit);
    assert_eq!(display(binary(BinOp::Add, ident("F"), ident("F"))), unit);
    assert_eq!(display(binary(BinOp::Mul, ident("F"), ident("F"))), None);
    assert_eq!(display(binary(BinOp::Div, num(2.0), ident("F"))), None);
    let ratio = eval(&env, &binary(BinOp::Div, ident("F"), ident("F")));
    assert_eq!(ratio, eval(&env, &num(1.0)));
}
