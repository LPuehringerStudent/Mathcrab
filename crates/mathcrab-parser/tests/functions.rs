use mathcrab_core::{
    BinOp, Environment, Expr, FormatOptions, Number, Statement, Value, ValueError, format_value,
};
use mathcrab_parser::parse_statement;

fn run_lines(lines: &[&str]) -> Result<Value, ValueError> {
    let mut env = Environment::new();
    let mut last = None;
    for line in lines {
        let stmt = parse_statement(line).expect("parse");
        last = Some(env.exec(&stmt)?);
    }
    Ok(last.expect("at least one line"))
}

fn formatted(script: &str) -> String {
    let lines: Vec<&str> = script.lines().collect();
    let value = run_lines(&lines).expect("evaluate");
    format_value(&value, &FormatOptions::default())
}

fn assert_approx(actual: &Value, expected: f64) {
    let Value::Number(number) = actual else {
        panic!("expected number, got {actual:?}");
    };
    assert!(
        (number.re() - expected).abs() < 1e-12,
        "expected {expected}, got {number:?}"
    );
    assert!(number.im().abs() < 1e-12);
}

#[test]
fn parses_function_definition_headers() {
    assert_eq!(
        parse_statement("f(x, y) := x + y").unwrap(),
        Statement::DefineFunction {
            name: "f".into(),
            params: vec!["x".into(), "y".into()],
            body: Expr::Binary {
                op: BinOp::Add,
                lhs: Box::new(Expr::Ident("x".into())),
                rhs: Box::new(Expr::Ident("y".into())),
            },
        }
    );
    assert_eq!(
        parse_statement("answer() := 42").unwrap(),
        Statement::DefineFunction {
            name: "answer".into(),
            params: vec![],
            body: Expr::Number(42.0),
        }
    );
    // A call followed by `=` remains an evaluation, not a definition.
    assert_eq!(
        parse_statement("f(x) =").unwrap(),
        Statement::Evaluate(Expr::Call {
            name: "f".into(),
            args: vec![Expr::Ident("x".into())],
        })
    );
    assert_eq!(
        parse_statement("f(x)").unwrap(),
        Statement::Evaluate(Expr::Call {
            name: "f".into(),
            args: vec![Expr::Ident("x".into())],
        })
    );
    // Full expression precedence is available in the body.
    let Statement::DefineFunction { body, .. } = parse_statement("g(x) := 2 * x^2 + 1").unwrap()
    else {
        panic!("expected function definition");
    };
    assert_eq!(
        body,
        Expr::Binary {
            op: BinOp::Add,
            lhs: Box::new(Expr::Binary {
                op: BinOp::Mul,
                lhs: Box::new(Expr::Number(2.0)),
                rhs: Box::new(Expr::Binary {
                    op: BinOp::Pow,
                    lhs: Box::new(Expr::Ident("x".into())),
                    rhs: Box::new(Expr::Number(2.0)),
                }),
            }),
            rhs: Box::new(Expr::Number(1.0)),
        }
    );
}

#[test]
fn calls_defined_functions_with_params_nesting_and_units() {
    assert_eq!(formatted("f(x) := x^2 + 1\nf(3) ="), "10");
    assert_eq!(formatted("add(x, y) := x + y\nadd(2, 5) ="), "7");
    assert_eq!(formatted("area(w, h) := w * h\narea(2 m, 3 m) ="), "6 m^2");
    assert_eq!(formatted("scale(x, k) := x * k\nscale(1 m, 3) ="), "3 m");
    assert_eq!(formatted("f(x) := x + 1\ng(x) := 2 * f(x)\ng(3) ="), "8");
    assert_eq!(formatted("answer() := 42\nanswer() ="), "42");
    assert_eq!(
        run_lines(&["f(x) := x + 1", "f(3 m) ="]),
        Err(ValueError::DimensionMismatch)
    );
}

#[test]
fn lexical_snapshot_redefinition_and_shadowing_through_parser() {
    assert_eq!(formatted("a := 2\ng(x) := a * x\na := 10\ng(3) ="), "6");
    assert_eq!(
        formatted("f(x) := x + 1\nf(1) =\nf(x) := x + 10\nf(1) ="),
        "11"
    );
    assert_eq!(formatted("x := 100\nf(x) := x + 1\nf(2) ="), "3");
    // Variable shadows function, and function shadows builtin.
    let err = run_lines(&["f(x) := x + 1", "f := 5", "f(2) ="]).unwrap_err();
    assert_eq!(
        err,
        ValueError::TypeMismatch {
            expected: "a function",
            found: mathcrab_core::ValueKind::Number
        }
    );
    assert_eq!(formatted("sin(x) := x + 1\nsin(2) ="), "3");
    assert_eq!(
        run_lines(&["f(1) =", "f(x) := x + 1"]),
        Err(ValueError::UnknownFunction("f".into()))
    );
    // Later function is not captured by an earlier definition.
    assert_eq!(
        run_lines(&[
            "even(n) := if(n == 0, true, odd(n - 1))",
            "odd(n) := if(n == 0, false, even(n - 1))",
            "even(4) ="
        ]),
        Err(ValueError::UnknownFunction("odd".into()))
    );
}

#[test]
fn recursion_through_parser_and_recursion_limit() {
    std::thread::Builder::new()
        .stack_size(8 * 1024 * 1024)
        .spawn(|| {
            assert_eq!(
                formatted("fact(n) := if(n <= 1, 1, n * fact(n - 1))\nfact(5) ="),
                "120"
            );
            assert_eq!(
                formatted("fib(n) := if(n <= 1, n, fib(n - 1) + fib(n - 2))\nfib(10) ="),
                "55"
            );
            assert_eq!(
                run_lines(&[
                    "fact(n) := if(n <= 1, 1, n * fact(n - 1))",
                    "fact(100000) ="
                ]),
                Err(ValueError::RecursionLimitExceeded {
                    name: "fact".into(),
                    limit: mathcrab_core::MAX_CALL_DEPTH
                })
            );
        })
        .unwrap()
        .join()
        .unwrap();
}

#[test]
fn arity_type_unit_and_array_calls_through_parser() {
    assert_eq!(
        run_lines(&["add(x, y) := x + y", "add(1) ="]),
        Err(ValueError::WrongArity {
            name: "add".into(),
            expected: "2",
            got: 1
        })
    );
    assert_eq!(
        run_lines(&["add(x, y) := x + y", "add(1, 1 m) ="]),
        Err(ValueError::DimensionMismatch)
    );
    assert_eq!(
        run_lines(&["f(x) := x^2 + 1", "f(3 m) ="]),
        Err(ValueError::DimensionMismatch)
    );
    assert_eq!(
        formatted("norm_sq(v) := dot(v, v)\nnorm_sq([3, 4]) ="),
        "25"
    );
    assert_eq!(
        formatted("sum_range(r) := sum(r)\nsum_range(0, 2..10) ="),
        "30"
    );
    assert_eq!(
        formatted("conjugate(z) := conj(z)\nconjugate(3 + 4i) ="),
        "3 - 4i"
    );
    let value = run_lines(&["f(x, y) := x + y", "f(1, 2) ="]).unwrap();
    assert_approx(&value, 3.0);
    assert_eq!(
        run_lines(&["f(x) := x / 0", "f(1) ="]),
        Err(ValueError::DivisionByZero)
    );
}

#[test]
fn parser_rejects_duplicate_and_reserved_parameters() {
    let duplicate = parse_statement("f(x, x) := x + 1").unwrap_err();
    assert!(
        duplicate.message.contains("duplicate parameter"),
        "{duplicate}"
    );
    let reserved = parse_statement("f(if) := if").unwrap_err();
    assert!(reserved.message.contains("reserved"), "{reserved}");
    let reserved_name = parse_statement("if(x) := x").unwrap_err();
    assert!(
        reserved_name.message.contains("reserved"),
        "{reserved_name}"
    );
    let keyword_param = parse_statement("f(true) := 1").unwrap_err();
    assert!(
        keyword_param.message.contains("identifier"),
        "{keyword_param}"
    );
}

#[test]
fn parser_rejects_malformed_function_definitions() {
    for bad in [
        "f(1) := 1",
        "f(x,) := x",
        "f(,x) := x",
        "f(x y) := x",
        "f(x := x",
        "f(x) := ",
        "f() := ",
        "f(x) := x := 1",
        "f(x) := x =",
        "f(x) := x +",
        "f(x)(y) := x",
        "f(x) := x, y",
        "f(x) := := 1",
        ":= 1",
    ] {
        assert!(
            parse_statement(bad).is_err(),
            "expected parse error for {bad:?}"
        );
    }
}

#[test]
fn numeric_values_from_function_parser_examples() {
    let value = run_lines(&["f(x) := x^2 + 1", "f(3) ="]).unwrap();
    assert_eq!(value, Value::Number(Number::Real(10.0)));
    let bool_value = run_lines(&["is_zero(x) := x == 0", "is_zero(0) ="]).unwrap();
    assert_eq!(bool_value, Value::Bool(true));
}
