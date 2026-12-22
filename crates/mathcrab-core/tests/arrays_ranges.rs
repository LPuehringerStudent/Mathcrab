use mathcrab_core::{
    BinOp, Dimension, Environment, Expr, FormatOptions, MAX_RANGE_LEN, Matrix, Number, RangeValue,
    Statement, Value, ValueError, ValueKind, format_value,
};

fn real(x: f64) -> Value {
    Value::Number(Number::real(x).unwrap())
}

fn qty(value: f64, dim: Dimension, display: Option<&str>) -> Value {
    Value::quantity(
        Number::real(value).unwrap(),
        dim,
        display.map(str::to_string),
    )
    .unwrap()
}

fn vec_num(items: &[f64]) -> Value {
    Value::vector(items.iter().map(|x| real(*x)).collect()).unwrap()
}

fn mat_num(rows: usize, cols: usize, items: &[f64]) -> Value {
    Value::matrix(rows, cols, items.iter().map(|x| real(*x)).collect()).unwrap()
}

fn call(name: &str, args: Vec<Expr>) -> Expr {
    Expr::Call {
        name: name.to_string(),
        args,
    }
}

fn eval(env: &Environment, expr: Expr) -> Result<Value, ValueError> {
    env.eval(&expr)
}

fn fmt(value: &Value) -> String {
    format_value(value, &FormatOptions::default())
}

#[test]
fn vector_and_matrix_constructors_validate_shapes_and_elements() {
    assert!(Value::vector(vec![real(1.0), Value::Bool(true)]).is_ok());
    assert!(Value::vector(vec![Value::Vector(vec![real(1.0)])]).is_err());
    assert!(Value::vector(vec![Value::Undefined]).is_err());
    assert!(Value::vector(vec![Value::Number(Number::Real(f64::NAN))]).is_err());

    let matrix = Value::matrix(2, 2, vec![real(1.0), real(2.0), real(3.0), real(4.0)]).unwrap();
    assert_eq!(fmt(&matrix), "[1, 2; 3, 4]");
    assert!(Matrix::new(2, 2, vec![real(1.0), real(2.0), real(3.0)]).is_err());
    assert!(Matrix::new(0, 2, vec![]).is_err());
    assert!(Matrix::new(2, 0, vec![]).is_err());
    assert!(Matrix::new(1, 2, vec![real(1.0), Value::Vector(vec![real(2.0)])]).is_err());
    assert_eq!(
        Value::Range(RangeValue::new(0.0, 1.0, 2.0, Dimension::DIMENSIONLESS, None).unwrap())
            .kind(),
        ValueKind::Range
    );
}

#[test]
fn indexing_vectors_matrices_and_ranges() {
    let mut env = Environment::new();
    env.define("v", vec_num(&[1.0, 2.0, 3.0]));
    env.define("a", mat_num(2, 2, &[1.0, 2.0, 3.0, 4.0]));
    env.define(
        "r",
        Value::range(0.0, 2.0, 10.0, Dimension::DIMENSIONLESS, None).unwrap(),
    );
    env.define(
        "u",
        Value::vector(vec![
            qty(1.0, Dimension::LENGTH, Some("m")),
            qty(0.25, Dimension::LENGTH, Some("cm")),
        ])
        .unwrap(),
    );

    let index = |target: &str, indices: Vec<Expr>| Expr::Index {
        target: Box::new(Expr::Ident(target.to_string())),
        indices,
    };
    assert_eq!(
        eval(&env, index("v", vec![Expr::Number(1.0)])),
        Ok(real(2.0))
    );
    assert_eq!(
        eval(&env, index("a", vec![Expr::Number(1.0), Expr::Number(0.0)])),
        Ok(real(3.0))
    );
    assert_eq!(
        eval(&env, index("r", vec![Expr::Number(3.0)])),
        Ok(real(6.0))
    );
    assert_eq!(
        fmt(&eval(&env, index("u", vec![Expr::Number(0.0)])).unwrap()),
        "1 m"
    );
    assert_eq!(
        fmt(&eval(&env, index("u", vec![Expr::Number(1.0)])).unwrap()),
        "25 cm"
    );

    // Out-of-bounds on each axis.
    assert_eq!(
        eval(&env, index("v", vec![Expr::Number(3.0)])),
        Err(ValueError::IndexOutOfBounds {
            axis: "index",
            index: 3,
            len: 3
        })
    );
    assert!(matches!(
        eval(&env, index("a", vec![Expr::Number(2.0), Expr::Number(0.0)])),
        Err(ValueError::IndexOutOfBounds {
            axis: "row",
            index: 2,
            len: 2
        })
    ));
    assert!(matches!(
        eval(&env, index("a", vec![Expr::Number(0.0), Expr::Number(2.0)])),
        Err(ValueError::IndexOutOfBounds {
            axis: "column",
            index: 2,
            len: 2
        })
    ));
    assert!(matches!(
        eval(&env, index("r", vec![Expr::Number(6.0)])),
        Err(ValueError::IndexOutOfBounds {
            axis: "index",
            index: 6,
            len: 6
        })
    ));

    // Negative indices are out of bounds, not Python-style wrapping.
    let neg = eval(
        &env,
        index("v", vec![Expr::Neg(Box::new(Expr::Number(1.0)))]),
    );
    assert!(matches!(
        neg,
        Err(ValueError::IndexOutOfBounds { axis: "index", .. })
    ));

    // Non-integer, complex, dimensionless-required, wrong arity and bad target.
    assert!(matches!(
        eval(&env, index("v", vec![Expr::Number(1.5)])),
        Err(ValueError::TypeMismatch {
            expected: "an integer index",
            found: ValueKind::Number
        })
    ));
    assert!(matches!(
        eval(&env, index("v", vec![Expr::Ident("i".into())])),
        Err(ValueError::TypeMismatch {
            expected: "a real number",
            found: ValueKind::Number
        })
    ));
    assert!(matches!(
        eval(&env, index("v", vec![Expr::Ident("m".into())])),
        Err(ValueError::DimensionMismatch)
    ));
    assert!(matches!(
        eval(&env, index("v", vec![Expr::Number(0.0), Expr::Number(0.0)])),
        Err(ValueError::InvalidArgument(_))
    ));
    assert!(matches!(
        eval(&env, index("a", vec![Expr::Number(0.0)])),
        Err(ValueError::InvalidArgument(_))
    ));
    assert!(matches!(
        eval(&env, index("r", vec![Expr::Number(0.0), Expr::Number(0.0)])),
        Err(ValueError::InvalidArgument(_))
    ));
    assert!(matches!(
        eval(&env, index("i", vec![Expr::Number(0.0)])),
        Err(ValueError::TypeMismatch {
            expected: "a vector, matrix or range",
            ..
        })
    ));
}

#[test]
fn elementwise_addition_and_subtraction_matching_shapes() {
    let lhs = vec_num(&[1.0, 2.0, 3.0]);
    let rhs = vec_num(&[4.0, 5.0, 6.0]);
    assert_eq!(lhs.checked_add(&rhs).unwrap(), vec_num(&[5.0, 7.0, 9.0]));
    assert_eq!(rhs.checked_sub(&lhs).unwrap(), vec_num(&[3.0, 3.0, 3.0]));
    assert!(matches!(
        lhs.checked_add(&vec_num(&[1.0, 2.0])),
        Err(ValueError::InvalidArgument(_))
    ));

    let a = mat_num(2, 2, &[1.0, 2.0, 3.0, 4.0]);
    let b = mat_num(2, 2, &[10.0, 20.0, 30.0, 40.0]);
    assert_eq!(
        a.checked_add(&b).unwrap(),
        mat_num(2, 2, &[11.0, 22.0, 33.0, 44.0])
    );
    assert_eq!(
        b.checked_sub(&a).unwrap(),
        mat_num(2, 2, &[9.0, 18.0, 27.0, 36.0])
    );
    assert!(matches!(
        a.checked_add(&mat_num(1, 4, &[1.0, 2.0, 3.0, 4.0])),
        Err(ValueError::InvalidArgument(_))
    ));

    // Unit compatibility is enforced element by element.
    let unit_vec = Value::vector(vec![
        qty(1.0, Dimension::LENGTH, Some("m")),
        qty(2.0, Dimension::LENGTH, Some("m")),
    ])
    .unwrap();
    let cm_vec = Value::vector(vec![
        qty(0.25, Dimension::LENGTH, Some("cm")),
        qty(0.5, Dimension::LENGTH, Some("cm")),
    ])
    .unwrap();
    let sum = unit_vec.checked_add(&cm_vec).unwrap();
    assert_eq!(fmt(&sum), "[1.25 m, 2.5 m]");
    let time_vec = Value::vector(vec![
        qty(1.0, Dimension::TIME, Some("s")),
        qty(2.0, Dimension::TIME, Some("s")),
    ])
    .unwrap();
    assert_eq!(
        unit_vec.checked_add(&time_vec),
        Err(ValueError::DimensionMismatch)
    );

    // Mathcad broadcasts scalar operands over arrays (`addition_operator`
    // and `negation_and_subtraction_operator` reference help).
    assert_eq!(
        lhs.checked_add(&real(1.0)).unwrap(),
        vec_num(&[2.0, 3.0, 4.0])
    );
    assert_eq!(
        real(1.0).checked_add(&lhs).unwrap(),
        vec_num(&[2.0, 3.0, 4.0])
    );
    assert_eq!(
        lhs.checked_sub(&real(1.0)).unwrap(),
        vec_num(&[0.0, 1.0, 2.0])
    );
    assert_eq!(
        real(4.0).checked_sub(&lhs).unwrap(),
        vec_num(&[3.0, 2.0, 1.0])
    );
    assert_eq!(
        a.checked_add(&real(1.0)).unwrap(),
        mat_num(2, 2, &[2.0, 3.0, 4.0, 5.0])
    );
}

#[test]
fn scalar_scaling_and_division() {
    let v = vec_num(&[1.0, 2.0, 3.0]);
    assert_eq!(
        v.checked_mul(&real(2.0)).unwrap(),
        vec_num(&[2.0, 4.0, 6.0])
    );
    assert_eq!(
        real(2.0).checked_mul(&v).unwrap(),
        vec_num(&[2.0, 4.0, 6.0])
    );
    assert_eq!(
        v.checked_div(&real(2.0)).unwrap(),
        vec_num(&[0.5, 1.0, 1.5])
    );
    assert_eq!(v.checked_div(&real(0.0)), Err(ValueError::DivisionByZero));
    assert_eq!(
        real(2.0).checked_div(&v).unwrap(),
        vec_num(&[2.0, 1.0, 2.0 / 3.0])
    );
    assert_eq!(
        vec_num(&[2.0, 4.0, 6.0]).checked_div(&v).unwrap(),
        vec_num(&[2.0, 2.0, 2.0])
    );

    let m = mat_num(2, 2, &[1.0, 2.0, 3.0, 4.0]);
    assert_eq!(
        m.checked_mul(&real(3.0)).unwrap(),
        mat_num(2, 2, &[3.0, 6.0, 9.0, 12.0])
    );
    assert_eq!(
        real(3.0).checked_mul(&m).unwrap(),
        mat_num(2, 2, &[3.0, 6.0, 9.0, 12.0])
    );
    assert_eq!(
        m.checked_div(&real(2.0)).unwrap(),
        mat_num(2, 2, &[0.5, 1.0, 1.5, 2.0])
    );

    // Complex and dimensioned scalar scaling preserve element units.
    let z = Value::Number(Number::complex(0.0, 1.0).unwrap());
    assert_eq!(
        v.checked_mul(&z).unwrap(),
        Value::vector(vec![
            Value::Number(Number::complex(0.0, 1.0).unwrap()),
            Value::Number(Number::complex(0.0, 2.0).unwrap()),
            Value::Number(Number::complex(0.0, 3.0).unwrap()),
        ])
        .unwrap()
    );
    let meters = Value::vector(vec![
        qty(1.0, Dimension::LENGTH, Some("m")),
        qty(2.0, Dimension::LENGTH, Some("m")),
    ])
    .unwrap();
    assert_eq!(fmt(&meters.checked_mul(&real(2.0)).unwrap()), "[2 m, 4 m]");
    assert_eq!(
        fmt(&meters.checked_div(&real(2.0)).unwrap()),
        "[0.5 m, 1 m]"
    );
    assert_eq!(
        fmt(&meters
            .checked_mul(&qty(2.0, Dimension::TIME, Some("s")))
            .unwrap()),
        "[2 m·s, 4 m·s]"
    );
}

#[test]
fn matrix_multiplication_shapes_and_units() {
    let a = mat_num(2, 2, &[1.0, 2.0, 3.0, 4.0]);
    let b = mat_num(2, 2, &[5.0, 6.0, 7.0, 8.0]);
    assert_eq!(
        a.checked_mul(&b).unwrap(),
        mat_num(2, 2, &[19.0, 22.0, 43.0, 50.0])
    );

    let rect = mat_num(2, 3, &[1.0, 2.0, 3.0, 4.0, 5.0, 6.0]);
    let col = vec_num(&[1.0, 2.0, 3.0]);
    assert_eq!(rect.checked_mul(&col).unwrap(), vec_num(&[14.0, 32.0]));
    let row = vec_num(&[1.0, 2.0]);
    assert_eq!(row.checked_mul(&rect).unwrap(), vec_num(&[9.0, 12.0, 15.0]));

    assert!(matches!(
        a.checked_mul(&vec_num(&[1.0, 2.0, 3.0])),
        Err(ValueError::InvalidArgument(_))
    ));
    assert!(matches!(
        vec_num(&[1.0, 2.0, 3.0]).checked_mul(&a),
        Err(ValueError::InvalidArgument(_))
    ));
    assert!(matches!(
        a.checked_mul(&mat_num(3, 1, &[1.0, 2.0, 3.0])),
        Err(ValueError::InvalidArgument(_))
    ));
    assert_eq!(col.checked_mul(&col).unwrap(), real(14.0));
    assert!(matches!(
        a.checked_div(&b),
        Err(ValueError::TypeMismatch {
            found: ValueKind::Matrix,
            ..
        })
    ));

    // Units flow through products and sums term by term.
    let m = Value::matrix(
        2,
        2,
        vec![
            qty(1.0, Dimension::LENGTH, Some("m")),
            qty(2.0, Dimension::LENGTH, Some("m")),
            qty(3.0, Dimension::LENGTH, Some("m")),
            qty(4.0, Dimension::LENGTH, Some("m")),
        ],
    )
    .unwrap();
    assert_eq!(fmt(&m.checked_mul(&a).unwrap()), "[7 m, 10 m; 15 m, 22 m]");
    let mixed = Value::matrix(
        1,
        2,
        vec![
            qty(1.0, Dimension::LENGTH, Some("m")),
            qty(2.0, Dimension::TIME, Some("s")),
        ],
    )
    .unwrap();
    let ones = mat_num(2, 1, &[1.0, 1.0]);
    assert_eq!(mixed.checked_mul(&ones), Err(ValueError::DimensionMismatch));
}

#[test]
fn matrix_power_rules() {
    let a = mat_num(2, 2, &[1.0, 2.0, 3.0, 4.0]);
    assert_eq!(
        a.checked_pow(&real(0.0)).unwrap(),
        mat_num(2, 2, &[1.0, 0.0, 0.0, 1.0])
    );
    assert_eq!(a.checked_pow(&real(1.0)).unwrap(), a);
    assert_eq!(
        a.checked_pow(&real(2.0)).unwrap(),
        mat_num(2, 2, &[7.0, 10.0, 15.0, 22.0])
    );
    assert_eq!(
        a.checked_pow(&real(3.0)).unwrap(),
        mat_num(2, 2, &[37.0, 54.0, 81.0, 118.0])
    );
    assert!(matches!(
        a.checked_pow(&real(-1.0)),
        Err(ValueError::TypeMismatch {
            expected: "a non-negative integer exponent",
            found: ValueKind::Number
        })
    ));
    assert!(matches!(
        a.checked_pow(&real(1.5)),
        Err(ValueError::TypeMismatch {
            expected: "a non-negative integer exponent",
            found: ValueKind::Number
        })
    ));
    assert!(matches!(
        a.checked_pow(&Value::Number(Number::complex(1.0, 1.0).unwrap())),
        Err(ValueError::TypeMismatch { .. })
    ));
    let rect = mat_num(2, 3, &[1.0, 2.0, 3.0, 4.0, 5.0, 6.0]);
    assert!(matches!(
        rect.checked_pow(&real(2.0)),
        Err(ValueError::TypeMismatch {
            expected: "a square matrix for matrix exponentiation",
            found: ValueKind::Matrix
        })
    ));
    assert!(matches!(
        vec_num(&[1.0, 2.0]).checked_pow(&real(2.0)),
        Err(ValueError::TypeMismatch { .. })
    ));
}

#[test]
fn unary_negation_and_sentinel_propagation_on_arrays() {
    let v = vec_num(&[1.0, -2.0]);
    assert_eq!(v.checked_neg().unwrap(), vec_num(&[-1.0, 2.0]));
    let m = mat_num(1, 2, &[1.0, -2.0]);
    assert_eq!(m.checked_neg().unwrap(), mat_num(1, 2, &[-1.0, 2.0]));

    let mut env = Environment::new();
    env.define("bad", Value::Error(Box::new(ValueError::DivisionByZero)));
    env.define("missing", Value::Undefined);
    let err = eval(
        &env,
        Expr::Vector(vec![
            Expr::Ident("missing".into()),
            Expr::Ident("bad".into()),
        ]),
    );
    assert_eq!(err, Ok(Value::Error(Box::new(ValueError::DivisionByZero))));
    let undef = eval(&env, Expr::Vector(vec![Expr::Ident("missing".into())]));
    assert_eq!(undef, Ok(Value::Undefined));
    let index_err = eval(
        &env,
        Expr::Index {
            target: Box::new(Expr::Ident("bad".into())),
            indices: vec![Expr::Number(0.0)],
        },
    );
    assert_eq!(
        index_err,
        Ok(Value::Error(Box::new(ValueError::DivisionByZero)))
    );
}

#[test]
fn array_and_range_builtins() {
    let env = Environment::new();
    let v = Expr::Vector(vec![
        Expr::Number(1.0),
        Expr::Number(2.0),
        Expr::Number(3.0),
    ]);
    let matrix_expr = Expr::Matrix {
        rows: 2,
        cols: 3,
        data: (1..=6).map(|n| Expr::Number(n as f64)).collect(),
    };

    assert_eq!(
        eval(&env, call("rows", vec![matrix_expr.clone()])),
        Ok(real(2.0))
    );
    assert_eq!(
        eval(&env, call("cols", vec![matrix_expr.clone()])),
        Ok(real(3.0))
    );
    assert_eq!(eval(&env, call("length", vec![v.clone()])), Ok(real(3.0)));
    assert_eq!(
        eval(&env, call("transpose", vec![matrix_expr.clone()])),
        Ok(mat_num(3, 2, &[1.0, 4.0, 2.0, 5.0, 3.0, 6.0]))
    );
    assert_eq!(
        eval(
            &env,
            call("dot", vec![v.clone(), vec_num_expr(&[4.0, 5.0, 6.0])])
        ),
        Ok(real(32.0))
    );
    assert_eq!(
        eval(
            &env,
            call(
                "cross",
                vec![
                    vec_num_expr(&[1.0, 2.0, 3.0]),
                    vec_num_expr(&[4.0, 5.0, 6.0]),
                ],
            )
        ),
        Ok(vec_num(&[-3.0, 6.0, -3.0]))
    );
    let unit_vector = |values: &[f64], unit: &str| {
        Expr::Vector(
            values
                .iter()
                .map(|x| Expr::Binary {
                    op: BinOp::Mul,
                    lhs: Box::new(Expr::Number(*x)),
                    rhs: Box::new(Expr::Ident(unit.to_string())),
                })
                .collect(),
        )
    };
    let unit_cross = eval(
        &env,
        call(
            "cross",
            vec![
                unit_vector(&[1.0, 2.0, 3.0], "m"),
                unit_vector(&[4.0, 5.0, 6.0], "s"),
            ],
        ),
    )
    .unwrap();
    assert_eq!(fmt(&unit_cross), "[-3 m·s, 6 m·s, -3 m·s]");

    // Unitful dot keeps dimensions; mismatch errors.
    let unit_dot = eval(
        &env,
        call(
            "dot",
            vec![
                Expr::Vector(vec![
                    Expr::Binary {
                        op: BinOp::Mul,
                        lhs: Box::new(Expr::Number(1.0)),
                        rhs: Box::new(Expr::Ident("m".into())),
                    },
                    Expr::Binary {
                        op: BinOp::Mul,
                        lhs: Box::new(Expr::Number(2.0)),
                        rhs: Box::new(Expr::Ident("m".into())),
                    },
                ]),
                Expr::Vector(vec![
                    Expr::Binary {
                        op: BinOp::Mul,
                        lhs: Box::new(Expr::Number(3.0)),
                        rhs: Box::new(Expr::Ident("m".into())),
                    },
                    Expr::Binary {
                        op: BinOp::Mul,
                        lhs: Box::new(Expr::Number(4.0)),
                        rhs: Box::new(Expr::Ident("m".into())),
                    },
                ]),
            ],
        ),
    )
    .unwrap();
    assert_eq!(fmt(&unit_dot), "11 m^2");

    // Error cases: arity, wrong kinds, shape mismatch, non-numeric cross.
    assert_eq!(
        eval(&env, call("rows", vec![])),
        Err(ValueError::WrongArity {
            name: "rows".into(),
            expected: "1",
            got: 0
        })
    );
    assert_eq!(eval(&env, call("rows", vec![v.clone()])), Ok(real(3.0)));
    assert_eq!(eval(&env, call("cols", vec![v.clone()])), Ok(real(1.0)));
    assert_eq!(
        eval(&env, call("rows", vec![Expr::Number(1.0)])),
        Ok(real(0.0))
    );
    assert_eq!(
        eval(&env, call("cols", vec![Expr::Number(1.0)])),
        Ok(real(0.0))
    );
    assert!(matches!(
        eval(
            &env,
            call("cols", vec![matrix_expr.clone(), matrix_expr.clone()])
        ),
        Err(ValueError::WrongArity { .. })
    ));
    assert!(matches!(
        eval(&env, call("length", vec![Expr::Number(1.0)])),
        Err(ValueError::TypeMismatch {
            expected: "a vector or range",
            ..
        })
    ));
    // A vector is one column: its transpose is a row, and back again.
    let row = eval(&env, call("transpose", vec![v.clone()])).unwrap();
    assert!(matches!(&row, Value::Matrix(m) if m.rows == 1 && m.cols > 1));
    assert_eq!(
        eval(
            &env,
            call("transpose", vec![call("transpose", vec![v.clone()])])
        )
        .unwrap(),
        eval(&env, v.clone()).unwrap()
    );
    assert!(matches!(
        eval(&env, call("transpose", vec![Expr::Number(1.0)])),
        Err(ValueError::TypeMismatch {
            expected: "a vector or matrix",
            ..
        })
    ));
    assert!(matches!(
        eval(
            &env,
            call("dot", vec![v.clone(), vec_num_expr(&[1.0, 2.0])])
        ),
        Err(ValueError::InvalidArgument(_))
    ));
    assert!(matches!(
        eval(
            &env,
            call(
                "dot",
                vec![
                    Expr::Vector(vec![Expr::Bool(true), Expr::Number(0.0)]),
                    vec_num_expr(&[1.0, 2.0]),
                ],
            )
        ),
        Err(ValueError::TypeMismatch {
            expected: "a number or quantity",
            ..
        })
    ));
    assert!(matches!(
        eval(&env, call("dot", vec![v.clone(), Expr::Number(1.0)])),
        Err(ValueError::TypeMismatch {
            expected: "a vector",
            ..
        })
    ));
    assert!(matches!(
        eval(
            &env,
            call("cross", vec![v.clone(), vec_num_expr(&[1.0, 2.0])])
        ),
        Err(ValueError::InvalidArgument(_))
    ));
    assert!(matches!(
        eval(
            &env,
            call(
                "cross",
                vec![
                    Expr::Vector(vec![Expr::Bool(true), Expr::Number(0.0), Expr::Number(1.0)]),
                    vec_num_expr(&[1.0, 2.0, 3.0]),
                ],
            )
        ),
        Err(ValueError::TypeMismatch {
            expected: "a number or quantity",
            ..
        })
    ));
}

fn vec_num_expr(items: &[f64]) -> Expr {
    Expr::Vector(items.iter().map(|x| Expr::Number(*x)).collect())
}

#[test]
fn ranges_construct_iterate_cap_and_reject_invalid() {
    // Default step: 1 for dimensionless numbers.
    let env = Environment::new();
    let range_expr = Expr::Range {
        start: Box::new(Expr::Number(0.0)),
        next: None,
        end: Box::new(Expr::Number(10.0)),
    };
    let range = eval(&env, range_expr.clone()).unwrap();
    let Value::Range(r) = &range else {
        panic!("expected range");
    };
    assert_eq!(r.len(), 11);
    assert_eq!(fmt(&range), "0..10");
    assert_eq!(eval(&env, call("length", vec![range_expr])), Ok(real(11.0)));
    assert_eq!(
        eval(
            &env,
            call(
                "values",
                vec![Expr::Range {
                    start: Box::new(Expr::Number(0.0)),
                    next: Some(Box::new(Expr::Number(2.0))),
                    end: Box::new(Expr::Number(10.0)),
                }],
            )
        ),
        Ok(vec_num(&[0.0, 2.0, 4.0, 6.0, 8.0, 10.0]))
    );
    assert_eq!(
        eval(
            &env,
            call(
                "sum",
                vec![Expr::Range {
                    start: Box::new(Expr::Number(0.0)),
                    next: Some(Box::new(Expr::Number(2.0))),
                    end: Box::new(Expr::Number(10.0)),
                }],
            )
        ),
        Ok(real(30.0))
    );
    assert_eq!(
        eval(
            &env,
            call(
                "product",
                vec![Expr::Range {
                    start: Box::new(Expr::Number(1.0)),
                    next: Some(Box::new(Expr::Number(2.0))),
                    end: Box::new(Expr::Number(7.0)),
                }],
            )
        ),
        Ok(real(5040.0))
    );

    // Unitful range without an explicit second value is rejected (Mathcad
    // Help `range_operators.html`: "If a range has units associated with it,
    // you must specify the step size by providing a second value").
    let cm = Expr::Ident("cm".into());
    let cm_expr = |value: f64| Expr::Binary {
        op: BinOp::Mul,
        lhs: Box::new(Expr::Number(value)),
        rhs: Box::new(cm.clone()),
    };
    assert!(matches!(
        eval(
            &env,
            Expr::Range {
                start: Box::new(cm_expr(0.0)),
                next: None,
                end: Box::new(cm_expr(10.0)),
            }
        ),
        Err(ValueError::InvalidRange(_))
    ));
    let quantity_range = eval(
        &env,
        Expr::Range {
            start: Box::new(cm_expr(0.0)),
            next: Some(Box::new(cm_expr(1.0))),
            end: Box::new(cm_expr(10.0)),
        },
    )
    .unwrap();
    let Value::Range(qr) = &quantity_range else {
        panic!("expected quantity range");
    };
    assert_eq!(qr.len(), 11);
    assert!((qr.step - 0.01).abs() < 1e-15);
    assert_eq!(fmt(&quantity_range), "0, 1 .. 10 cm");
    assert_eq!(
        eval(
            &env,
            call(
                "values",
                vec![Expr::Range {
                    start: Box::new(cm_expr(0.0)),
                    next: Some(Box::new(cm_expr(1.0))),
                    end: Box::new(cm_expr(10.0)),
                }],
            )
        )
        .map(|value| match value {
            Value::Vector(items) => items.len(),
            other => panic!("expected vector, got {other:?}"),
        }),
        Ok(11)
    );
    let qsum = eval(
        &env,
        call(
            "sum",
            vec![Expr::Range {
                start: Box::new(cm_expr(0.0)),
                next: Some(Box::new(cm_expr(1.0))),
                end: Box::new(cm_expr(10.0)),
            }],
        ),
    )
    .unwrap();
    assert_eq!(fmt(&qsum), "55 cm");

    // Negative step and decreasing range.
    let countdown = eval(
        &env,
        Expr::Range {
            start: Box::new(Expr::Number(10.0)),
            next: Some(Box::new(Expr::Number(8.0))),
            end: Box::new(Expr::Number(0.0)),
        },
    )
    .unwrap();
    let Value::Range(cd) = countdown else {
        panic!("expected range");
    };
    assert_eq!(cd.len(), 6);
    assert_eq!(cd.element(1).unwrap(), real(8.0));
    assert_eq!(cd.element(5).unwrap(), real(0.0));

    // start == end yields one element; decimal tolerance keeps endpoint.
    let single = eval(
        &env,
        Expr::Range {
            start: Box::new(Expr::Number(2.0)),
            next: None,
            end: Box::new(Expr::Number(2.0)),
        },
    )
    .unwrap();
    let Value::Range(single) = single else {
        panic!("expected range");
    };
    assert_eq!(single.len(), 1);
    let decimals = eval(
        &env,
        Expr::Range {
            start: Box::new(Expr::Number(0.0)),
            next: Some(Box::new(Expr::Number(0.2))),
            end: Box::new(Expr::Number(1.0)),
        },
    )
    .unwrap();
    let Value::Range(decimals) = decimals else {
        panic!("expected range");
    };
    assert_eq!(decimals.len(), 6);

    // Cap boundary: MAX_RANGE_LEN elements allowed, one more rejected.
    assert_eq!(
        RangeValue::new(
            0.0,
            1.0,
            (MAX_RANGE_LEN - 1) as f64,
            Dimension::DIMENSIONLESS,
            None
        )
        .unwrap()
        .len(),
        MAX_RANGE_LEN
    );
    assert!(matches!(
        RangeValue::new(0.0, 1.0, MAX_RANGE_LEN as f64, Dimension::DIMENSIONLESS, None),
        Err(ValueError::RangeTooLong { limit }) if limit == MAX_RANGE_LEN
    ));

    // Invalid ranges: zero step, wrong direction, mixed dimensions, bad endpoints.
    assert!(matches!(
        eval(
            &env,
            Expr::Range {
                start: Box::new(Expr::Number(0.0)),
                next: Some(Box::new(Expr::Number(0.0))),
                end: Box::new(Expr::Number(5.0)),
            }
        ),
        Err(ValueError::InvalidRange(_))
    ));
    assert!(matches!(
        eval(
            &env,
            Expr::Range {
                start: Box::new(Expr::Number(5.0)),
                next: Some(Box::new(Expr::Number(6.0))),
                end: Box::new(Expr::Number(0.0)),
            }
        ),
        Err(ValueError::InvalidRange(_))
    ));
    assert!(matches!(
        eval(
            &env,
            Expr::Range {
                start: Box::new(Expr::Number(0.0)),
                next: Some(Box::new(Expr::Binary {
                    op: BinOp::Mul,
                    lhs: Box::new(Expr::Number(2.0)),
                    rhs: Box::new(Expr::Ident("m".into())),
                })),
                end: Box::new(Expr::Number(10.0)),
            }
        ),
        Err(ValueError::DimensionMismatch)
    ));
    assert!(matches!(
        eval(
            &env,
            Expr::Range {
                start: Box::new(Expr::Ident("i".into())),
                next: None,
                end: Box::new(Expr::Number(5.0)),
            }
        ),
        Err(ValueError::TypeMismatch {
            expected: "a real number",
            ..
        })
    ));
    assert!(matches!(
        eval(
            &env,
            Expr::Range {
                start: Box::new(Expr::String("a".into())),
                next: None,
                end: Box::new(Expr::String("b".into())),
            }
        ),
        Err(ValueError::TypeMismatch {
            expected: "a number or quantity",
            ..
        })
    ));
    assert!(matches!(
        eval(
            &env,
            Expr::Range {
                start: Box::new(Expr::Number(0.0)),
                next: None,
                end: Box::new(Expr::Number(2_000_000.0)),
            }
        ),
        Err(ValueError::RangeTooLong { limit }) if limit == MAX_RANGE_LEN
    ));
    // Affine points are not valid range endpoints.
    assert!(matches!(
        eval(
            &env,
            Expr::Range {
                start: Box::new(Expr::AffineQuantity {
                    value: 20.0,
                    unit: "°C".into()
                }),
                next: None,
                end: Box::new(Expr::AffineQuantity {
                    value: 30.0,
                    unit: "°C".into()
                }),
            }
        ),
        Err(ValueError::InvalidTemperatureOperation)
    ));
}

#[test]
fn sum_and_product_cover_vectors_and_errors() {
    let env = Environment::new();
    assert_eq!(
        eval(&env, call("sum", vec![vec_num_expr(&[1.0, 2.0, 3.0])])),
        Ok(real(6.0))
    );
    assert_eq!(
        eval(&env, call("product", vec![vec_num_expr(&[2.0, 3.0, 4.0])])),
        Ok(real(24.0))
    );
    assert_eq!(
        eval(&env, call("sum", vec![vec_num_expr(&[])])),
        Ok(real(0.0))
    );
    assert_eq!(
        eval(&env, call("product", vec![vec_num_expr(&[])])),
        Ok(real(1.0))
    );
    assert!(matches!(
        eval(
            &env,
            call("sum", vec![Expr::Vector(vec![Expr::Bool(true)])])
        ),
        Err(ValueError::TypeMismatch {
            expected: "a number or quantity",
            ..
        })
    ));
    assert!(matches!(
        eval(&env, call("sum", vec![Expr::Number(1.0)])),
        Err(ValueError::TypeMismatch {
            expected: "a range or vector",
            ..
        })
    ));
    let quantities = Expr::Vector(vec![
        Expr::AffineQuantity {
            value: 20.0,
            unit: "°C".into(),
        },
        Expr::AffineQuantity {
            value: 30.0,
            unit: "°C".into(),
        },
    ]);
    assert_eq!(
        eval(&env, call("sum", vec![quantities])),
        Err(ValueError::InvalidTemperatureOperation)
    );
}

#[test]
fn array_constructors_evaluate_affine_elements_and_reject_nesting() {
    let env = Environment::new();
    let points = eval(
        &env,
        Expr::Vector(vec![
            Expr::AffineQuantity {
                value: 20.0,
                unit: "°C".into(),
            },
            Expr::AffineQuantity {
                value: 30.0,
                unit: "°C".into(),
            },
        ]),
    )
    .unwrap();
    assert_eq!(fmt(&points), "[20 °C, 30 °C]");
    let warmed = points
        .checked_add(
            &Value::vector(vec![
                qty(5.0, Dimension::TEMPERATURE, Some("K")),
                qty(0.0, Dimension::TEMPERATURE, Some("K")),
            ])
            .unwrap(),
        )
        .unwrap();
    assert_eq!(fmt(&warmed), "[25 °C, 30 °C]");
    assert_eq!(
        points.checked_mul(&real(2.0)),
        Err(ValueError::InvalidTemperatureOperation)
    );
    assert!(matches!(
        points.checked_pow(&real(2.0)),
        Err(ValueError::TypeMismatch { .. })
    ));

    let nested = eval(
        &env,
        Expr::Vector(vec![Expr::Vector(vec![Expr::Number(1.0)])]),
    );
    assert!(matches!(nested, Err(ValueError::InvalidArgument(_))));
    let range_in_vector = eval(
        &env,
        Expr::Vector(vec![Expr::Range {
            start: Box::new(Expr::Number(0.0)),
            next: None,
            end: Box::new(Expr::Number(2.0)),
        }]),
    );
    assert!(matches!(
        range_in_vector,
        Err(ValueError::InvalidArgument(_))
    ));

    // Scalar quantity checks stay intact.
    let q = qty(2.0, Dimension::LENGTH, Some("m"));
    assert_eq!(
        fmt(&q
            .checked_add(&qty(0.25, Dimension::LENGTH, Some("cm")))
            .unwrap()),
        "2.25 m"
    );
    assert_eq!(
        q.checked_pow(&real(2.0)).map(|value| fmt(&value)),
        Ok("4 m^2".to_string())
    );
}

#[test]
fn matrix_operations_through_environment_define_exec_unchanged() {
    let mut env = Environment::new();
    let value = env
        .exec(&Statement::Define {
            name: "A".into(),
            expr: Expr::Matrix {
                rows: 2,
                cols: 2,
                data: vec![
                    Expr::Number(1.0),
                    Expr::Number(2.0),
                    Expr::Number(3.0),
                    Expr::Number(4.0),
                ],
            },
        })
        .unwrap();
    assert_eq!(fmt(&value), "[1, 2; 3, 4]");
    assert_eq!(env.get("A"), Some(&value));
    let product = env
        .eval(&Expr::Binary {
            op: BinOp::Mul,
            lhs: Box::new(Expr::Ident("A".into())),
            rhs: Box::new(Expr::Vector(vec![Expr::Number(5.0), Expr::Number(6.0)])),
        })
        .unwrap();
    assert_eq!(fmt(&product), "[17, 39]");
    // Legacy quantity adapters reject array results.
    assert!(
        env.eval_quantity(&Expr::Vector(vec![Expr::Number(1.0)]))
            .is_err()
    );
}
