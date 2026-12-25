use std::collections::HashMap;
use std::sync::Arc;

use mathcrab_core::{
    BinOp, CompareOp, Dimension, Environment, Expr, FormatOptions, FunctionValue, MAX_CALL_DEPTH,
    Number, Statement, Value, ValueError, ValueKind, format_value,
};

fn real(x: f64) -> Value {
    Value::Number(Number::real(x).unwrap())
}

fn num(x: f64) -> Expr {
    Expr::Number(x)
}

fn ident(name: &str) -> Expr {
    Expr::Ident(name.to_string())
}

fn call(name: &str, args: Vec<Expr>) -> Expr {
    Expr::Call {
        name: name.to_string(),
        args,
    }
}

fn binary(op: BinOp, lhs: Expr, rhs: Expr) -> Expr {
    Expr::Binary {
        op,
        lhs: Box::new(lhs),
        rhs: Box::new(rhs),
    }
}

fn compare(op: CompareOp, lhs: Expr, rhs: Expr) -> Expr {
    Expr::Compare {
        op,
        lhs: Box::new(lhs),
        rhs: Box::new(rhs),
    }
}

fn define(env: &mut Environment, name: &str, expr: Expr) -> Result<Value, ValueError> {
    env.exec(&Statement::Define {
        name: name.to_string(),
        expr,
    })
}

fn define_fn(
    env: &mut Environment,
    name: &str,
    params: &[&str],
    body: Expr,
) -> Result<Value, ValueError> {
    env.exec(&Statement::DefineFunction {
        name: name.to_string(),
        params: params.iter().map(|p| (*p).to_string()).collect(),
        body,
    })
}

fn eval(env: &Environment, expr: Expr) -> Result<Value, ValueError> {
    env.eval(&expr)
}

fn fmt(value: &Value) -> String {
    format_value(value, &FormatOptions::default())
}

fn factorial_expr(name: &str) -> Expr {
    // if(n <= 1, 1, n * name(n - 1))
    call(
        "if",
        vec![
            compare(CompareOp::Le, ident("n"), num(1.0)),
            num(1.0),
            binary(
                BinOp::Mul,
                ident("n"),
                call(name, vec![binary(BinOp::Sub, ident("n"), num(1.0))]),
            ),
        ],
    )
}

fn fibonacci_expr(name: &str) -> Expr {
    // if(n <= 1, n, name(n - 1) + name(n - 2))
    call(
        "if",
        vec![
            compare(CompareOp::Le, ident("n"), num(1.0)),
            ident("n"),
            binary(
                BinOp::Add,
                call(name, vec![binary(BinOp::Sub, ident("n"), num(1.0))]),
                call(name, vec![binary(BinOp::Sub, ident("n"), num(2.0))]),
            ),
        ],
    )
}

#[test]
fn defines_calls_multiple_params_and_nested_calls() {
    let mut env = Environment::new();
    let defined = define_fn(
        &mut env,
        "f",
        &["x"],
        binary(
            BinOp::Add,
            binary(BinOp::Pow, ident("x"), num(2.0)),
            num(1.0),
        ),
    )
    .unwrap();
    assert_eq!(defined.kind(), ValueKind::Function);
    assert_eq!(fmt(&defined), "f(x)");
    assert_eq!(eval(&env, call("f", vec![num(3.0)])).unwrap(), real(10.0));
    assert_eq!(env.get("f"), Some(&defined));

    define_fn(
        &mut env,
        "combine",
        &["x", "y"],
        binary(
            BinOp::Add,
            binary(BinOp::Mul, ident("x"), ident("y")),
            num(1.0),
        ),
    )
    .unwrap();
    define_fn(
        &mut env,
        "nested",
        &["x"],
        binary(
            BinOp::Add,
            call("combine", vec![ident("x"), ident("x")]),
            ident("x"),
        ),
    )
    .unwrap();
    assert_eq!(
        eval(&env, call("combine", vec![num(2.0), num(5.0)])).unwrap(),
        real(11.0)
    );
    assert_eq!(
        eval(&env, call("nested", vec![num(3.0)])).unwrap(),
        real(13.0)
    );

    define_fn(&mut env, "answer", &[], num(42.0)).unwrap();
    assert_eq!(eval(&env, call("answer", vec![])).unwrap(), real(42.0));
    assert_eq!(fmt(&defined), "f(x)");
}

#[test]
fn closure_is_an_immutable_lexical_snapshot() {
    let mut env = Environment::new();
    define(&mut env, "a", num(2.0)).unwrap();
    define_fn(
        &mut env,
        "g",
        &["x"],
        binary(BinOp::Mul, ident("a"), ident("x")),
    )
    .unwrap();
    let Value::Function(function) = env.get("g").unwrap() else {
        panic!("expected function value");
    };
    assert_eq!(function.captured.get("a"), Some(&real(2.0)));
    assert!(!function.captured.contains_key("g"));
    assert!(!function.captured.contains_key("x"));

    define(&mut env, "a", num(10.0)).unwrap();
    assert_eq!(eval(&env, call("g", vec![num(3.0)])).unwrap(), real(6.0));
    let Value::Function(function) = env.get("g").unwrap() else {
        panic!("expected function value");
    };
    assert_eq!(function.captured.get("a"), Some(&real(2.0)));
}

#[test]
fn later_globals_are_not_visible_to_existing_functions() {
    let mut env = Environment::new();
    define_fn(
        &mut env,
        "later",
        &["x"],
        binary(BinOp::Mul, ident("b"), ident("x")),
    )
    .unwrap();
    define(&mut env, "b", num(5.0)).unwrap();
    assert_eq!(
        eval(&env, call("later", vec![num(2.0)])),
        Err(ValueError::UndefinedVariable("b".into()))
    );
}

#[test]
fn function_definitions_capture_earlier_function_values() {
    let mut env = Environment::new();
    define_fn(
        &mut env,
        "f",
        &["x"],
        binary(BinOp::Add, ident("x"), num(1.0)),
    )
    .unwrap();
    define_fn(
        &mut env,
        "g",
        &["x"],
        binary(BinOp::Mul, call("f", vec![ident("x")]), num(2.0)),
    )
    .unwrap();
    // Redefining f does not change g's captured f.
    define_fn(
        &mut env,
        "f",
        &["x"],
        binary(BinOp::Add, ident("x"), num(100.0)),
    )
    .unwrap();
    assert_eq!(eval(&env, call("g", vec![num(1.0)])).unwrap(), real(4.0));
    assert_eq!(eval(&env, call("f", vec![num(1.0)])).unwrap(), real(101.0));
}

#[test]
fn redefinition_shadowing_and_aliases_follow_worksheet_order() {
    let mut env = Environment::new();
    define_fn(
        &mut env,
        "f",
        &["x"],
        binary(BinOp::Add, ident("x"), num(1.0)),
    )
    .unwrap();
    assert_eq!(eval(&env, call("f", vec![num(1.0)])).unwrap(), real(2.0));
    // Store an alias to the old function value before redefining f.
    define(&mut env, "old", ident("f")).unwrap();
    define_fn(
        &mut env,
        "f",
        &["x"],
        binary(BinOp::Add, ident("x"), num(10.0)),
    )
    .unwrap();
    assert_eq!(eval(&env, call("f", vec![num(1.0)])).unwrap(), real(11.0));
    assert_eq!(eval(&env, call("old", vec![num(1.0)])).unwrap(), real(2.0));

    // A variable in the shared namespace shadows the function from then on.
    define(&mut env, "f", num(5.0)).unwrap();
    assert_eq!(eval(&env, ident("f")).unwrap(), real(5.0));
    assert_eq!(
        eval(&env, call("f", vec![num(1.0)])),
        Err(ValueError::TypeMismatch {
            expected: "a function",
            found: ValueKind::Number
        })
    );

    // Redefining the name as a function shadows the variable again.
    define_fn(
        &mut env,
        "f",
        &["x"],
        binary(BinOp::Mul, ident("x"), num(2.0)),
    )
    .unwrap();
    assert_eq!(eval(&env, call("f", vec![num(4.0)])).unwrap(), real(8.0));
}

#[test]
fn parameters_shadow_globals_captures_and_constants() {
    let mut env = Environment::new();
    define(&mut env, "x", num(100.0)).unwrap();
    define_fn(
        &mut env,
        "f",
        &["x"],
        binary(BinOp::Add, ident("x"), num(1.0)),
    )
    .unwrap();
    assert_eq!(eval(&env, call("f", vec![num(2.0)])).unwrap(), real(3.0));

    // Parameter named like a constant shadows pi inside the body.
    define_fn(&mut env, "circ", &["pi"], ident("pi")).unwrap();
    assert_eq!(eval(&env, call("circ", vec![num(7.0)])).unwrap(), real(7.0));

    // Parameter named like the function itself shadows self-recursion.
    define_fn(
        &mut env,
        "f",
        &["f"],
        binary(BinOp::Add, ident("f"), num(1.0)),
    )
    .unwrap();
    assert_eq!(eval(&env, call("f", vec![num(2.0)])).unwrap(), real(3.0));
}

#[test]
fn calling_before_definition_and_mutual_recursion_are_unavailable() {
    let env = Environment::new();
    assert_eq!(
        eval(&env, call("missing", vec![num(1.0)])),
        Err(ValueError::UnknownFunction("missing".into()))
    );

    let mut env = Environment::new();
    // even is defined before odd; it cannot see the later function.
    define_fn(
        &mut env,
        "even",
        &["n"],
        call(
            "if",
            vec![
                compare(CompareOp::Eq, ident("n"), num(0.0)),
                Expr::Bool(true),
                call("odd", vec![binary(BinOp::Sub, ident("n"), num(1.0))]),
            ],
        ),
    )
    .unwrap();
    define_fn(
        &mut env,
        "odd",
        &["n"],
        call(
            "if",
            vec![
                compare(CompareOp::Eq, ident("n"), num(0.0)),
                Expr::Bool(false),
                call("even", vec![binary(BinOp::Sub, ident("n"), num(1.0))]),
            ],
        ),
    )
    .unwrap();
    assert_eq!(
        eval(&env, call("even", vec![num(4.0)])),
        Err(ValueError::UnknownFunction("odd".into()))
    );
}

#[test]
fn builtin_shadowing_and_override_resolution() {
    let mut env = Environment::new();
    assert_eq!(eval(&env, call("sin", vec![num(0.0)])).unwrap(), real(0.0));
    define_fn(
        &mut env,
        "sin",
        &["x"],
        binary(BinOp::Add, ident("x"), num(1.0)),
    )
    .unwrap();
    assert_eq!(eval(&env, call("sin", vec![num(2.0)])).unwrap(), real(3.0));
    assert_eq!(eval(&env, call("cos", vec![num(0.0)])).unwrap(), real(1.0));

    define_fn(
        &mut env,
        "min",
        &["x", "y"],
        binary(BinOp::Sub, ident("x"), ident("y")),
    )
    .unwrap();
    assert_eq!(
        eval(&env, call("min", vec![num(5.0), num(2.0)])).unwrap(),
        real(3.0)
    );
}

#[test]
fn variable_shadowing_builtin_makes_call_a_type_error() {
    let mut env = Environment::new();
    define(&mut env, "sin", num(5.0)).unwrap();
    assert_eq!(
        eval(&env, call("sin", vec![num(2.0)])),
        Err(ValueError::TypeMismatch {
            expected: "a function",
            found: ValueKind::Number
        })
    );
}

#[test]
fn recursion_factorial_fibonacci_and_depth_cap() {
    std::thread::Builder::new()
        .stack_size(8 * 1024 * 1024)
        .spawn(|| {
            let mut env = Environment::new();
            define_fn(&mut env, "fact", &["n"], factorial_expr("fact")).unwrap();
            assert_eq!(
                eval(&env, call("fact", vec![num(5.0)])).unwrap(),
                real(120.0)
            );
            assert_eq!(eval(&env, call("fact", vec![num(0.0)])).unwrap(), real(1.0));

            define_fn(&mut env, "fib", &["n"], fibonacci_expr("fib")).unwrap();
            assert_eq!(
                eval(&env, call("fib", vec![num(10.0)])).unwrap(),
                real(55.0)
            );

            // Recursive self-binding keeps working through an alias after redefinition.
            define(&mut env, "old_fact", ident("fact")).unwrap();
            define_fn(&mut env, "fact", &["n"], num(999.0)).unwrap();
            assert_eq!(
                eval(&env, call("fact", vec![num(3.0)])).unwrap(),
                real(999.0)
            );
            assert_eq!(
                eval(&env, call("old_fact", vec![num(5.0)])).unwrap(),
                real(120.0)
            );

            let mut env = Environment::new();
            define_fn(
                &mut env,
                "depth",
                &["n"],
                call(
                    "if",
                    vec![
                        compare(CompareOp::Le, ident("n"), num(0.0)),
                        num(0.0),
                        call("depth", vec![binary(BinOp::Sub, ident("n"), num(1.0))]),
                    ],
                ),
            )
            .unwrap();
            // depth(255) makes 256 nested calls, the maximum allowed.
            assert_eq!(
                eval(&env, call("depth", vec![num(255.0)])).unwrap(),
                real(0.0)
            );
            assert_eq!(
                eval(&env, call("depth", vec![num(256.0)])),
                Err(ValueError::RecursionLimitExceeded {
                    name: "depth".into(),
                    limit: MAX_CALL_DEPTH
                })
            );
            // A failed deep call does not leak depth into following computations.
            assert_eq!(
                eval(&env, call("depth", vec![num(1.0)])).unwrap(),
                real(0.0)
            );

            // Nested recursive calls used as arguments stay under the depth cap.
            define_fn(
                &mut env,
                "nested_arg",
                &["n"],
                call(
                    "if",
                    vec![
                        compare(CompareOp::Le, ident("n"), num(0.0)),
                        num(0.0),
                        call(
                            "nested_arg",
                            vec![call(
                                "nested_arg",
                                vec![binary(BinOp::Sub, ident("n"), num(1.0))],
                            )],
                        ),
                    ],
                ),
            )
            .unwrap();
            assert_eq!(
                eval(&env, call("nested_arg", vec![num(255.0)])).unwrap(),
                real(0.0)
            );
            assert_eq!(
                eval(&env, call("nested_arg", vec![num(256.0)])),
                Err(ValueError::RecursionLimitExceeded {
                    name: "nested_arg".into(),
                    limit: MAX_CALL_DEPTH
                })
            );
        })
        .unwrap()
        .join()
        .unwrap();
}

#[test]
fn recursion_limit_reports_function_name() {
    std::thread::Builder::new()
        .stack_size(8 * 1024 * 1024)
        .spawn(|| {
            let mut env = Environment::new();
            define_fn(&mut env, "fact", &["n"], factorial_expr("fact")).unwrap();
            assert_eq!(
                eval(&env, call("fact", vec![num(100_000.0)])),
                Err(ValueError::RecursionLimitExceeded {
                    name: "fact".into(),
                    limit: MAX_CALL_DEPTH
                })
            );
        })
        .unwrap()
        .join()
        .unwrap();
}

#[test]
fn arity_errors_are_exact() {
    let mut env = Environment::new();
    define_fn(
        &mut env,
        "add",
        &["x", "y"],
        binary(BinOp::Add, ident("x"), ident("y")),
    )
    .unwrap();
    assert_eq!(
        eval(&env, call("add", vec![num(1.0)])),
        Err(ValueError::WrongArity {
            name: "add".into(),
            expected: "2",
            got: 1
        })
    );
    assert_eq!(
        eval(&env, call("add", vec![num(1.0), num(2.0), num(3.0)])),
        Err(ValueError::WrongArity {
            name: "add".into(),
            expected: "2",
            got: 3
        })
    );

    define_fn(&mut env, "zero", &[], num(1.0)).unwrap();
    assert_eq!(
        eval(&env, call("zero", vec![num(1.0)])),
        Err(ValueError::WrongArity {
            name: "zero".into(),
            expected: "0",
            got: 1
        })
    );
}

#[test]
fn type_and_unit_errors_propagate_through_calls() {
    let mut env = Environment::new();
    define_fn(
        &mut env,
        "add",
        &["x", "y"],
        binary(BinOp::Add, ident("x"), ident("y")),
    )
    .unwrap();
    assert_eq!(
        eval(
            &env,
            call(
                "add",
                vec![
                    binary(BinOp::Mul, num(1.0), ident("m")),
                    binary(BinOp::Mul, num(1.0), ident("s"))
                ]
            )
        ),
        Err(ValueError::DimensionMismatch)
    );
    assert_eq!(
        eval(&env, call("add", vec![Expr::Bool(true), num(1.0)])),
        Err(ValueError::TypeMismatch {
            expected: "a number or quantity",
            found: ValueKind::Bool
        })
    );

    define_fn(
        &mut env,
        "f",
        &["x"],
        binary(
            BinOp::Add,
            binary(BinOp::Pow, ident("x"), num(2.0)),
            num(1.0),
        ),
    )
    .unwrap();
    assert_eq!(
        eval(
            &env,
            call("f", vec![binary(BinOp::Mul, num(3.0), ident("m"))])
        ),
        Err(ValueError::DimensionMismatch)
    );

    define_fn(
        &mut env,
        "inverse",
        &["x"],
        binary(BinOp::Div, num(1.0), ident("x")),
    )
    .unwrap();
    assert_eq!(
        eval(&env, call("inverse", vec![num(0.0)])),
        Err(ValueError::DivisionByZero)
    );
}

#[test]
fn units_in_arguments_and_returns() {
    let mut env = Environment::new();
    define_fn(
        &mut env,
        "square",
        &["x"],
        binary(BinOp::Pow, ident("x"), num(2.0)),
    )
    .unwrap();
    let area = eval(
        &env,
        call("square", vec![binary(BinOp::Mul, num(3.0), ident("m"))]),
    )
    .unwrap();
    let Value::Quantity(quantity) = &area else {
        panic!("expected quantity");
    };
    assert_eq!(quantity.value, Number::Real(9.0));
    let expected_area = Dimension::LENGTH.checked_mul(Dimension::LENGTH).unwrap();
    assert_eq!(quantity.dim, expected_area);
    assert_eq!(fmt(&area), "9 m^2");

    define_fn(
        &mut env,
        "scale",
        &["x", "k"],
        binary(BinOp::Mul, ident("x"), ident("k")),
    )
    .unwrap();
    let scaled = eval(
        &env,
        call(
            "scale",
            vec![binary(BinOp::Mul, num(1.0), ident("m")), num(3.0)],
        ),
    )
    .unwrap();
    assert_eq!(fmt(&scaled), "3 m");

    define_fn(
        &mut env,
        "hypot",
        &["a", "b"],
        call(
            "sqrt",
            vec![binary(
                BinOp::Add,
                binary(BinOp::Pow, ident("a"), num(2.0)),
                binary(BinOp::Pow, ident("b"), num(2.0)),
            )],
        ),
    )
    .unwrap();
    let hyp = eval(
        &env,
        call(
            "hypot",
            vec![
                binary(BinOp::Mul, num(3.0), ident("m")),
                binary(BinOp::Mul, num(4.0), ident("m")),
            ],
        ),
    )
    .unwrap();
    let Value::Quantity(quantity) = &hyp else {
        panic!("expected quantity");
    };
    assert_eq!(quantity.value, Number::Real(5.0));
    assert_eq!(quantity.dim, Dimension::LENGTH);
    assert_eq!(fmt(&hyp), "5 m");
}

#[test]
fn arrays_ranges_complex_values_and_function_arguments() {
    let mut env = Environment::new();
    define_fn(
        &mut env,
        "norm_sq",
        &["v"],
        call("dot", vec![ident("v"), ident("v")]),
    )
    .unwrap();
    let vector = Expr::Vector(vec![num(3.0), num(4.0)]);
    assert_eq!(
        eval(&env, call("norm_sq", vec![vector])).unwrap(),
        real(25.0)
    );

    define_fn(
        &mut env,
        "first",
        &["v"],
        Expr::Index {
            target: Box::new(ident("v")),
            indices: vec![num(0.0)],
        },
    )
    .unwrap();
    let vector = Expr::Vector(vec![num(5.0), num(6.0)]);
    assert_eq!(eval(&env, call("first", vec![vector])).unwrap(), real(5.0));

    define_fn(&mut env, "range_sum", &["r"], call("sum", vec![ident("r")])).unwrap();
    let range = Expr::Range {
        start: Box::new(num(0.0)),
        next: Some(Box::new(num(2.0))),
        end: Box::new(num(10.0)),
    };
    assert_eq!(
        eval(&env, call("range_sum", vec![range])).unwrap(),
        real(30.0)
    );

    define_fn(
        &mut env,
        "conjugate",
        &["z"],
        call("conj", vec![ident("z")]),
    )
    .unwrap();
    let complex = binary(
        BinOp::Add,
        num(3.0),
        binary(BinOp::Mul, num(4.0), ident("i")),
    );
    assert_eq!(
        eval(&env, call("conjugate", vec![complex])).unwrap(),
        Value::Number(Number::complex(3.0, -4.0).unwrap())
    );

    define_fn(
        &mut env,
        "trace",
        &["a"],
        binary(
            BinOp::Add,
            Expr::Index {
                target: Box::new(ident("a")),
                indices: vec![num(0.0), num(0.0)],
            },
            Expr::Index {
                target: Box::new(ident("a")),
                indices: vec![num(1.0), num(1.0)],
            },
        ),
    )
    .unwrap();
    let matrix = Expr::Matrix {
        rows: 2,
        cols: 2,
        data: vec![num(1.0), num(2.0), num(3.0), num(4.0)],
    };
    assert_eq!(eval(&env, call("trace", vec![matrix])).unwrap(), real(5.0));

    // Functions are values that can be passed and called through parameters.
    define_fn(
        &mut env,
        "f",
        &["x"],
        binary(BinOp::Add, ident("x"), num(1.0)),
    )
    .unwrap();
    define_fn(
        &mut env,
        "apply",
        &["fn", "x"],
        call("fn", vec![ident("x")]),
    )
    .unwrap();
    assert_eq!(
        eval(&env, call("apply", vec![ident("f"), num(4.0)])).unwrap(),
        real(5.0)
    );
    define_fn(
        &mut env,
        "double_apply",
        &["fn", "x"],
        call("fn", vec![call("fn", vec![ident("x")])]),
    )
    .unwrap();
    assert_eq!(
        eval(&env, call("double_apply", vec![ident("f"), num(4.0)])).unwrap(),
        real(6.0)
    );
}

#[test]
fn function_values_have_structural_equality_and_storage() {
    let mut env = Environment::new();
    let first = define_fn(
        &mut env,
        "f",
        &["x"],
        binary(BinOp::Add, ident("x"), num(1.0)),
    )
    .unwrap();
    let second = define_fn(
        &mut env,
        "f",
        &["x"],
        binary(BinOp::Add, ident("x"), num(1.0)),
    )
    .unwrap();
    assert_eq!(first, second);

    define(&mut env, "a", num(2.0)).unwrap();
    define_fn(
        &mut env,
        "f",
        &["x"],
        binary(BinOp::Add, ident("x"), num(1.0)),
    )
    .unwrap();
    let third = env.get("f").unwrap().clone();
    assert_ne!(first, third);

    let stored = define(&mut env, "alias", ident("f")).unwrap();
    assert_eq!(stored, third);
    assert_eq!(
        eval(&env, call("alias", vec![num(2.0)])).unwrap(),
        real(3.0)
    );

    let body = Arc::new(ident("x"));
    let constrained = FunctionValue::new(
        Some("h".into()),
        vec!["x".into()],
        body,
        Arc::new(HashMap::new()),
    );
    assert_eq!(
        Value::Function(Arc::new(constrained.clone())).kind(),
        ValueKind::Function
    );
    assert_eq!(constrained, constrained.clone());
}

#[test]
fn malformed_definitions_are_rejected_without_binding() {
    let mut env = Environment::new();
    let duplicate = env.exec(&Statement::DefineFunction {
        name: "f".into(),
        params: vec!["x".into(), "x".into()],
        body: ident("x"),
    });
    assert!(matches!(duplicate, Err(ValueError::InvalidArgument(_))));
    assert!(env.get("f").is_none());

    let reserved_param = env.exec(&Statement::DefineFunction {
        name: "g".into(),
        params: vec!["if".into()],
        body: ident("if"),
    });
    assert!(matches!(
        reserved_param,
        Err(ValueError::InvalidArgument(_))
    ));
    assert!(env.get("g").is_none());

    let operator_param = env.exec(&Statement::DefineFunction {
        name: "g".into(),
        params: vec!["+".into()],
        body: num(1.0),
    });
    assert!(matches!(
        operator_param,
        Err(ValueError::InvalidArgument(_))
    ));

    let reserved_name = env.exec(&Statement::DefineFunction {
        name: "if".into(),
        params: vec!["x".into()],
        body: ident("x"),
    });
    assert!(matches!(reserved_name, Err(ValueError::InvalidArgument(_))));
    assert!(env.get("if").is_none());

    let empty_name = env.exec(&Statement::DefineFunction {
        name: String::new(),
        params: Vec::new(),
        body: num(1.0),
    });
    assert!(matches!(empty_name, Err(ValueError::InvalidArgument(_))));

    let spaced_name = env.exec(&Statement::DefineFunction {
        name: "a b".into(),
        params: Vec::new(),
        body: num(1.0),
    });
    assert!(matches!(spaced_name, Err(ValueError::InvalidArgument(_))));
    let bad_param = env.exec(&Statement::DefineFunction {
        name: "h".into(),
        params: vec!["a-b".into()],
        body: num(1.0),
    });
    assert!(matches!(bad_param, Err(ValueError::InvalidArgument(_))));
    assert!(env.get("h").is_none());
}

#[test]
fn worksheet_sentinels_propagate_through_function_calls() {
    let mut env = Environment::new();
    define_fn(
        &mut env,
        "f",
        &["x"],
        binary(BinOp::Add, ident("x"), num(1.0)),
    )
    .unwrap();
    let error = Value::Error(Box::new(ValueError::DivisionByZero));
    assert_eq!(
        eval(&env, call("f", vec![Expr::Ident("__never__".into())])),
        Err(ValueError::UndefinedVariable("__never__".into()))
    );
    env.define("bad", error.clone());
    assert_eq!(eval(&env, call("f", vec![ident("bad")])).unwrap(), error);
    env.define("missing", Value::Undefined);
    assert_eq!(
        eval(&env, call("f", vec![ident("missing")])).unwrap(),
        Value::Undefined
    );
}
