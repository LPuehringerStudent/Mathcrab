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
    format_value(
        &run_lines(&lines).expect("evaluate"),
        &FormatOptions::default(),
    )
}

#[test]
fn vector_and_matrix_worked_examples() {
    assert_eq!(formatted("v := [1, 2, 3]"), "[1, 2, 3]");
    assert_eq!(formatted("v := [1, 2, 3]\nv[1] ="), "2");
    assert_eq!(formatted("A := [1, 2; 3, 4]"), "[1, 2; 3, 4]");
    assert_eq!(formatted("A := [1, 2, 3;]\ncols(A) ="), "3");
    assert_eq!(formatted("A := [1, 2, 3;]\nrows(A) ="), "1");
    assert_eq!(formatted("v := [1, 2, 3]\nvᵀ * v ="), "[14]");
    assert_eq!(formatted("v := [1, 2, 3]\nrows(vᵀ) ="), "1");
    assert_eq!(formatted("A := [1, 2; 3, 4]\nA[0, 1] ="), "2");
    assert_eq!(formatted("A := [1, 2; 3, 4]\nrows(A) ="), "2");
    assert_eq!(formatted("A := [1, 2; 3, 4]\ncols(A) ="), "2");
    assert_eq!(formatted("A := [1, 2; 3, 4]\nA * [5, 6] ="), "[17, 39]");
    assert_eq!(formatted("v := [1, 2, 3]\ndot(v, v) ="), "14");
    assert_eq!(formatted("v := [1, 2, 3]\nlength(v) ="), "3");
    assert_eq!(
        run_lines(&["v := [1, 2, 3]", "v[3] ="]),
        Err(ValueError::IndexOutOfBounds {
            axis: "index",
            index: 3,
            len: 3
        })
    );
    assert_eq!(formatted("u := [1 m, 25 cm]"), "[1 m, 25 cm]");
    assert_eq!(formatted("u := [1 m, 25 cm]\nu[0] ="), "1 m");
    assert_eq!(formatted("u := [1 m, 25 cm]\nu[1] ="), "25 cm");
}

#[test]
fn range_worked_examples() {
    assert_eq!(formatted("r := 0, 2 .. 10"), "0, 2 .. 10");
    assert_eq!(formatted("r := 0, 2 .. 10\nlength(r) ="), "6");
    assert_eq!(formatted("r := 0, 2 .. 10\nr[3] ="), "6");
    assert_eq!(
        formatted("r := 0, 2 .. 10\nvalues(r) ="),
        "[0, 2, 4, 6, 8, 10]"
    );
    assert_eq!(
        run_lines(&["q := 0 cm..10 cm"]),
        Err(ValueError::InvalidRange(
            "a range with units requires an explicit step".into()
        ))
    );
    assert_eq!(formatted("q := 0 cm, 1 cm .. 10 cm"), "0, 1 .. 10 cm");
    assert_eq!(formatted("q := 0 cm, 1 cm .. 10 cm\nlength(q) ="), "11");
    assert_eq!(
        formatted("q := 0 cm, 1 cm .. 10 cm\nvalues(q)[2] ="),
        "2 cm"
    );
    assert_eq!(
        run_lines(&["bad := 0, 0 .. 5"]),
        Err(ValueError::InvalidRange("step must be non-zero".into()))
    );
    assert_eq!(
        run_lines(&["too_long := 0..2000000"]),
        Err(ValueError::RangeTooLong {
            limit: mathcrab_core::MAX_RANGE_LEN
        })
    );
    assert_eq!(formatted("sum(0, 2..10) ="), "30");
    assert_eq!(formatted("product(1, 2..7) ="), "5040");
    assert_eq!(formatted("sum(0 cm, 1 cm..10 cm) ="), "55 cm");
}

#[test]
fn array_operators_and_builtins_through_parser() {
    assert_eq!(formatted("[1, 2, 3] + [4, 5, 6] ="), "[5, 7, 9]");
    assert_eq!(formatted("[4, 5, 6] - [1, 2, 3] ="), "[3, 3, 3]");
    assert_eq!(
        formatted("[1, 2; 3, 4] + [10, 20; 30, 40] ="),
        "[11, 22; 33, 44]"
    );
    assert_eq!(formatted("[1, 2, 3] * 2 ="), "[2, 4, 6]");
    assert_eq!(formatted("2 * [1, 2, 3] ="), "[2, 4, 6]");
    assert_eq!(formatted("3 m * [1, 2] ="), "[3 m, 6 m]");
    assert_eq!(formatted("[1, 2; 3, 4] / 2 ="), "[0.5, 1; 1.5, 2]");
    assert_eq!(formatted("-[1, 2] ="), "[-1, -2]");

    assert_eq!(
        formatted("[1, 2; 3, 4] * [5, 6; 7, 8] ="),
        "[19, 22; 43, 50]"
    );
    assert_eq!(formatted("[1, 2; 3, 4] * [5, 6] ="), "[17, 39]");
    assert_eq!(formatted("[1, 2] * [1, 2; 3, 4] ="), "[7, 10]");
    assert_eq!(formatted("[1, 2; 3, 4] ^ 2 ="), "[7, 10; 15, 22]");
    assert_eq!(formatted("[1, 2; 3, 4] ^ 0 ="), "[1, 0; 0, 1]");

    assert_eq!(
        formatted("A := [1, 2, 3; 4, 5, 6]\ntranspose(A) ="),
        "[1, 4; 2, 5; 3, 6]"
    );
    assert_eq!(formatted("dot([1, 2, 3], [4, 5, 6]) ="), "32");
    assert_eq!(formatted("cross([1, 2, 3], [4, 5, 6]) ="), "[-3, 6, -3]");
    assert_eq!(formatted("rows([1, 2; 3, 4]) ="), "2");
    assert_eq!(formatted("cols([1, 2; 3, 4]) ="), "2");
    assert_eq!(formatted("length([1, 2, 3, 4]) ="), "4");
    assert_eq!(formatted("values(0, 2..10) ="), "[0, 2, 4, 6, 8, 10]");
}

#[test]
fn arrays_with_units_and_temperatures() {
    assert_eq!(
        formatted("[1 m, 2 m] + [25 cm, 50 cm] ="),
        "[1.25 m, 2.5 m]"
    );
    assert_eq!(
        formatted("[1 m, 2 m; 3 m, 4 m] * 2 ="),
        "[2 m, 4 m; 6 m, 8 m]"
    );
    assert_eq!(
        formatted("[1 m, 2 m; 3 m, 4 m] * [1, 2; 3, 4] ="),
        "[7 m, 10 m; 15 m, 22 m]"
    );
    assert_eq!(formatted("[1 m, 2 m] * [3 s, 4 s] ="), "11 m·s");
    assert_eq!(formatted("dot([1 m, 2 m], [3 s, 4 s]) ="), "11 m·s");
    assert_eq!(formatted("[20 °C, 30 °C] ="), "[20 °C, 30 °C]");
    assert_eq!(formatted("[20 °C, 30 °C] + [5 K, 0 K] ="), "[25 °C, 30 °C]");
    assert_eq!(
        run_lines(&["[20 °C, 30 °C] * 2 ="]),
        Err(ValueError::InvalidTemperatureOperation)
    );
    assert_eq!(
        run_lines(&["[1 m, 2 s] + [1 s, 2 s] ="]),
        Err(ValueError::DimensionMismatch)
    );
    assert_eq!(formatted("[1, 2] * [3, 4] ="), "11");
    assert_eq!(
        run_lines(&["[1, 2] ^ 2 ="]),
        Err(ValueError::TypeMismatch {
            expected: "a number or quantity",
            found: mathcrab_core::ValueKind::Vector
        })
    );
}

#[test]
fn parser_ast_for_arrays_ranges_and_indexing() {
    assert_eq!(
        parse_statement("[1, 2, 3]").unwrap(),
        Statement::Evaluate(Expr::Vector(vec![
            Expr::Number(1.0),
            Expr::Number(2.0),
            Expr::Number(3.0),
        ]))
    );
    assert_eq!(
        parse_statement("[1, 2; 3, 4]").unwrap(),
        Statement::Evaluate(Expr::Matrix {
            rows: 2,
            cols: 2,
            data: vec![
                Expr::Number(1.0),
                Expr::Number(2.0),
                Expr::Number(3.0),
                Expr::Number(4.0),
            ],
        })
    );
    assert_eq!(
        parse_statement("v[0]").unwrap(),
        Statement::Evaluate(Expr::Index {
            target: Box::new(Expr::Ident("v".into())),
            indices: vec![Expr::Number(0.0)],
        })
    );
    assert_eq!(
        parse_statement("A[0, 1]").unwrap(),
        Statement::Evaluate(Expr::Index {
            target: Box::new(Expr::Ident("A".into())),
            indices: vec![Expr::Number(0.0), Expr::Number(1.0)],
        })
    );
    assert_eq!(
        parse_statement("0..10").unwrap(),
        Statement::Evaluate(Expr::Range {
            start: Box::new(Expr::Number(0.0)),
            next: None,
            end: Box::new(Expr::Number(10.0)),
        })
    );
    assert_eq!(
        parse_statement("0, 2 .. 10").unwrap(),
        Statement::Evaluate(Expr::Range {
            start: Box::new(Expr::Number(0.0)),
            next: Some(Box::new(Expr::Number(2.0))),
            end: Box::new(Expr::Number(10.0)),
        })
    );
    // Range operands are additive expressions.
    assert_eq!(
        parse_statement("1 + 2 .. 3 * 4").unwrap(),
        Statement::Evaluate(Expr::Range {
            start: Box::new(Expr::Binary {
                op: BinOp::Add,
                lhs: Box::new(Expr::Number(1.0)),
                rhs: Box::new(Expr::Number(2.0)),
            }),
            next: None,
            end: Box::new(Expr::Binary {
                op: BinOp::Mul,
                lhs: Box::new(Expr::Number(3.0)),
                rhs: Box::new(Expr::Number(4.0)),
            }),
        })
    );
    // Postfix indexing binds tighter than power and unary negation.
    assert_eq!(
        parse_statement("-A[0, 1]^2").unwrap(),
        Statement::Evaluate(Expr::Neg(Box::new(Expr::Binary {
            op: BinOp::Pow,
            lhs: Box::new(Expr::Index {
                target: Box::new(Expr::Ident("A".into())),
                indices: vec![Expr::Number(0.0), Expr::Number(1.0)],
            }),
            rhs: Box::new(Expr::Number(2.0)),
        })))
    );
    // Chained indexing and indexing a call result.
    assert_eq!(
        parse_statement("values(r)[2]").unwrap(),
        Statement::Evaluate(Expr::Index {
            target: Box::new(Expr::Call {
                name: "values".into(),
                args: vec![Expr::Ident("r".into())],
            }),
            indices: vec![Expr::Number(2.0)],
        })
    );
}

#[test]
fn call_argument_commas_remain_unambiguous() {
    assert_eq!(formatted("max(1, 5, 3) ="), "5");
    assert_eq!(formatted("atan2(1, 1) ="), "0.785398163397");
    assert_eq!(formatted("sum(0, 2..10) ="), "30");
    assert_eq!(formatted("dot([1, 2], [3, 4]) ="), "11");
    // A comma not followed by a completed range stays an argument separator.
    assert_eq!(
        parse_statement("f(1, 2, 3)").unwrap(),
        Statement::Evaluate(Expr::Call {
            name: "f".into(),
            args: vec![Expr::Number(1.0), Expr::Number(2.0), Expr::Number(3.0),],
        })
    );
}

#[test]
fn decimal_and_range_lexer_edge_cases() {
    assert_eq!(formatted("0.5 ="), "0.5");
    assert_eq!(formatted(".5 ="), "0.5");
    assert_eq!(formatted("1.25 ="), "1.25");
    assert_eq!(formatted("r := 1.5..3.5\nlength(r) ="), "3");
    assert_eq!(formatted("r := 1.5..3.5\nvalues(r) ="), "[1.5, 2.5, 3.5]");
    assert_eq!(formatted("r := 0.5..1.5\nlength(r) ="), "2");
    assert_eq!(formatted("r := 0.2, 0.4 .. 1.0\nlength(r) ="), "5");
    assert_eq!(formatted("r := 1e0..3e0\nlength(r) ="), "3");
    assert_eq!(formatted("r := 1..1\nlength(r) ="), "1");
}

#[test]
fn complex_i_and_j_still_parse_inside_arrays() {
    assert_eq!(formatted("3 + 4i ="), "3 + 4i");
    assert_eq!(formatted("-j ="), "-i");
    assert_eq!(formatted("[i, 2i] ="), "[i, 2i]");
    assert_eq!(formatted("v := [i, 2i]\nv[0] ="), "i");
    assert_eq!(formatted("[3 + 4i, 1] * 2 ="), "[6 + 8i, 2]");
    let z = run_lines(&["z := 3 + 4i", "z ="]).unwrap();
    assert_eq!(z, Value::Number(Number::complex(3.0, 4.0).unwrap()));
    assert_eq!(formatted("i := 5\n[i, 2] ="), "[5, 2]");
}

#[test]
fn parser_rejects_malformed_arrays_and_ranges() {
    for bad in [
        "[1, 2",
        "[1, 2; 3]",
        "[1; 2; ]",
        "v[]",
        "v[0",
        "v[0,]",
        "1..2..3",
        "1, 2",
        "[]]",
        "1..",
        "..2",
    ] {
        assert!(
            parse_statement(bad).is_err(),
            "expected parse error for {bad:?}"
        );
    }
    assert_eq!(formatted("[] ="), "[]");
    assert!(run_lines(&["[] * 2 ="]).is_ok());
}
