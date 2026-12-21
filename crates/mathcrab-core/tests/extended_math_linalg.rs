//! Extended operators, matrix builtins, and linear algebra tests (WP-23).

use std::f64::consts::PI;

use mathcrab_core::ast::{BinOp, CompareOp, Expr};
use mathcrab_core::eval::Environment;
use mathcrab_core::{Dimension, Matrix, Number, Value, ValueError, ValueKind};

fn real(x: f64) -> Value {
    Value::Number(Number::Real(x))
}

fn cplx(re: f64, im: f64) -> Value {
    Value::Number(Number::complex(re, im).unwrap())
}

fn num(x: f64) -> Expr {
    Expr::Number(x)
}

fn ident(name: &str) -> Expr {
    Expr::Ident(name.into())
}

fn call(name: &str, args: Vec<Expr>) -> Expr {
    Expr::Call {
        name: name.into(),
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

fn vector_expr(items: Vec<Expr>) -> Expr {
    Expr::Vector(items)
}

fn matrix_expr(rows: usize, cols: usize, items: Vec<Expr>) -> Expr {
    Expr::Matrix {
        rows,
        cols,
        data: items,
    }
}

fn matrix_num(rows: usize, cols: usize, items: &[f64]) -> Value {
    Value::matrix(rows, cols, items.iter().map(|x| real(*x)).collect()).unwrap()
}

fn matrix_from_f64(matrix_value: &Value, rows: usize, cols: usize) -> Vec<f64> {
    let Value::Matrix(m) = matrix_value else {
        panic!("expected matrix, got {matrix_value:?}");
    };
    assert_eq!((m.rows, m.cols), (rows, cols));
    m.data
        .iter()
        .map(|v| match v {
            Value::Number(Number::Real(x)) => *x,
            other => panic!("expected real matrix entry, got {other:?}"),
        })
        .collect()
}

fn value_approx(a: &Value, b: &Value, tol: f64, context: &str) {
    match (a, b) {
        (Value::Number(Number::Real(x)), Value::Number(Number::Real(y))) => {
            assert!((x - y).abs() <= tol, "{context}: {x} != {y}");
        }
        (Value::Number(x), Value::Number(y)) => {
            assert!(
                (x.re() - y.re()).abs() <= tol && (x.im() - y.im()).abs() <= tol,
                "{context}: {x:?} != {y:?}"
            );
        }
        (Value::Quantity(x), Value::Quantity(y)) => {
            assert_eq!(x.dim, y.dim, "{context}: dims");
            assert!(
                (x.value.re() - y.value.re()).abs() <= tol,
                "{context}: {} != {}",
                x.value.re(),
                y.value.re()
            );
            assert!(
                (x.value.im() - y.value.im()).abs() <= tol,
                "{context}: imag"
            );
        }
        (Value::Matrix(x), Value::Matrix(y)) => {
            assert_eq!((x.rows, x.cols), (y.rows, y.cols), "{context}: shape");
            for (i, (xv, yv)) in x.data.iter().zip(&y.data).enumerate() {
                value_approx(xv, yv, tol, &format!("{context}[{i}]"));
            }
        }
        (Value::Vector(x), Value::Vector(y)) => {
            assert_eq!(x.len(), y.len(), "{context}: len");
            for (i, (xv, yv)) in x.iter().zip(y).enumerate() {
                value_approx(xv, yv, tol, &format!("{context}[{i}]"));
            }
        }
        _ => panic!("{context}: incompatible values {a:?} and {b:?}"),
    }
}

fn eval(expr: &Expr) -> Result<Value, ValueError> {
    Environment::new().eval(expr)
}

fn eval_ok(expr: &Expr) -> Value {
    eval(expr).unwrap_or_else(|e| panic!("evaluation failed: {e} for {expr:?}"))
}

fn eval_matrix_approx(expr: &Expr, rows: usize, cols: usize, expected: &[f64], tol: f64) {
    let value = eval_ok(expr);
    let actual = matrix_from_f64(&value, rows, cols);
    assert_eq!(actual.len(), expected.len());
    for (i, (a, b)) in actual.iter().zip(expected).enumerate() {
        assert!((a - b).abs() <= tol, "entry {i}: {a} != {b}");
    }
}

// ---------------------------------------------------------------------------
// Extended operators
// ---------------------------------------------------------------------------

#[test]
fn factorial_percent_and_conjugate_operators() {
    assert_eq!(eval_ok(&call("factorial", vec![num(0.0)])), real(1.0));
    assert_eq!(eval_ok(&call("!", vec![num(5.0)])), real(120.0));
    assert_eq!(eval_ok(&call("fact", vec![num(10.0)])), real(3_628_800.0));
    let f170 = eval_ok(&call("factorial", vec![num(170.0)]));
    let Value::Number(Number::Real(f170)) = f170 else {
        panic!("expected real 170!");
    };
    assert!(f170.is_finite() && (f170 - 7.257415615307999e306).abs() / f170 < 1e-12);
    assert_eq!(
        eval(&call("factorial", vec![num(171.0)])),
        Err(ValueError::NonFiniteResult)
    );
    assert!(matches!(
        eval(&call("factorial", vec![num(-1.0)])),
        Err(ValueError::InvalidArgument(_))
    ));
    assert!(matches!(
        eval(&call("factorial", vec![num(2.5)])),
        Err(ValueError::InvalidArgument(_))
    ));
    assert_eq!(
        eval(&call("factorial", vec![cplx_expr(1.0, 1.0)])),
        Err(ValueError::TypeMismatch {
            expected: "a real number",
            found: ValueKind::Number,
        })
    );
    assert_eq!(
        eval(&call("factorial", vec![qty_expr(3.0, "m")])),
        Err(ValueError::DimensionMismatch)
    );
    assert_eq!(
        eval_ok(&call(
            "factorial",
            vec![vector_expr(vec![num(0.0), num(1.0), num(4.0)])],
        )),
        Value::vector(vec![real(1.0), real(1.0), real(24.0)]).unwrap()
    );

    // Percent.
    assert_eq!(eval_ok(&call("percent", vec![num(25.0)])), real(0.25));
    assert_eq!(eval_ok(&call("%", vec![num(-50.0)])), real(-0.5));
    let pct_qty = eval_ok(&call("percent", vec![qty_expr(200.0, "cm")]));
    assert_eq!(
        mathcrab_core::format_value(&pct_qty, &Default::default()),
        "2 cm"
    );
    assert_eq!(
        eval_ok(&call(
            "percent",
            vec![vector_expr(vec![num(100.0), num(50.0)])],
        )),
        Value::vector(vec![real(1.0), real(0.5)]).unwrap()
    );
    assert_eq!(
        eval(&call(
            "percent",
            vec![Expr::AffineQuantity {
                value: 20.0,
                unit: "°C".into()
            }],
        )),
        Err(ValueError::InvalidTemperatureOperation)
    );

    // Conjugate on scalars, quantities, arrays, affine points.
    assert_eq!(eval_ok(&call("conjugate", vec![num(3.0)])), real(3.0));
    assert_eq!(
        eval_ok(&call("conj", vec![cplx_expr(3.0, 4.0)])),
        cplx(3.0, -4.0)
    );
    let cqty = eval_ok(&call("conjugate", vec![qty_expr(2.0, "cm")]));
    assert_eq!(
        mathcrab_core::format_value(&cqty, &Default::default()),
        "2 cm"
    );
    let cvec = eval_ok(&call(
        "conjugate",
        vec![vector_expr(vec![cplx_expr(1.0, 2.0), num(3.0)])],
    ));
    assert_eq!(
        cvec,
        Value::vector(vec![cplx(1.0, -2.0), real(3.0)]).unwrap()
    );
    let cmat = eval_ok(&call(
        "conjugate",
        vec![matrix_expr(
            2,
            2,
            vec![
                cplx_expr(1.0, 1.0),
                num(2.0),
                cplx_expr(0.0, -3.0),
                num(4.0),
            ],
        )],
    ));
    assert_eq!(
        cmat,
        Value::matrix(
            2,
            2,
            vec![cplx(1.0, -1.0), real(2.0), cplx(0.0, 3.0), real(4.0)]
        )
        .unwrap()
    );
    assert_eq!(
        eval_ok(&call(
            "conjugate",
            vec![Expr::AffineQuantity {
                value: 20.0,
                unit: "°C".into()
            }],
        )),
        eval_ok(&Expr::AffineQuantity {
            value: 20.0,
            unit: "°C".into()
        })
    );
    assert_eq!(
        eval(&call("conjugate", vec![Expr::Bool(true)])),
        Err(ValueError::TypeMismatch {
            expected: "a number or quantity",
            found: ValueKind::Bool,
        })
    );
}

fn cplx_expr(re: f64, im: f64) -> Expr {
    Expr::Binary {
        op: BinOp::Add,
        lhs: Box::new(Expr::Number(re)),
        rhs: Box::new(Expr::Binary {
            op: BinOp::Mul,
            lhs: Box::new(Expr::Number(im)),
            rhs: Box::new(ident("i")),
        }),
    }
}

fn qty_expr(value: f64, unit: &str) -> Expr {
    binary(BinOp::Mul, num(value), ident(unit))
}

#[test]
fn transpose_determinant_inverse_polar_cross_and_selectors() {
    let m = matrix_expr(2, 3, (1..=6).map(|n| num(n as f64)).collect());
    let t = eval_ok(&call("transpose", vec![m.clone()]));
    assert_eq!(
        matrix_from_f64(&t, 3, 2),
        vec![1.0, 4.0, 2.0, 5.0, 3.0, 6.0]
    );
    assert_eq!(
        eval_ok(&call("matrix_transpose", vec![m])),
        eval_ok(&call(
            "transpose",
            vec![matrix_expr(2, 3, (1..=6).map(|n| num(n as f64)).collect())]
        ))
    );

    // Determinant and inverse, including operator M^-1.
    let m2 = matrix_expr(2, 2, vec![num(1.0), num(2.0), num(3.0), num(4.0)]);
    assert_eq!(eval_ok(&call("det", vec![m2.clone()])), real(-2.0));
    assert_eq!(eval_ok(&call("determinant", vec![m2.clone()])), real(-2.0));
    assert_eq!(eval_ok(&call("abs", vec![m2.clone()])), real(-2.0));
    eval_matrix_approx(
        &call("inverse", vec![m2.clone()]),
        2,
        2,
        &[-2.0, 1.0, 1.5, -0.5],
        1e-12,
    );
    eval_matrix_approx(
        &binary(BinOp::Pow, m2.clone(), num(-1.0)),
        2,
        2,
        &[-2.0, 1.0, 1.5, -0.5],
        1e-12,
    );
    assert_eq!(
        eval(&call(
            "inverse",
            vec![matrix_expr(
                2,
                2,
                vec![num(1.0), num(2.0), num(2.0), num(4.0)]
            )]
        )),
        Err(ValueError::InvalidArgument("matrix is singular".into()))
    );
    assert!(matches!(
        eval(&call(
            "inverse",
            vec![matrix_expr(2, 3, (1..=6).map(|n| num(n as f64)).collect())]
        )),
        Err(ValueError::InvalidArgument(_))
    ));
    assert!(matches!(
        eval(&call(
            "det",
            vec![matrix_expr(2, 3, (1..=6).map(|n| num(n as f64)).collect())]
        )),
        Err(ValueError::InvalidArgument(_))
    ));

    // Units on determinant, inverse, trace.
    let unit_m = matrix_expr(
        2,
        2,
        vec![
            qty_expr(1.0, "m"),
            qty_expr(2.0, "m"),
            qty_expr(3.0, "m"),
            qty_expr(4.0, "m"),
        ],
    );
    let det_unit = eval_ok(&call("det", vec![unit_m.clone()]));
    let Value::Quantity(q) = det_unit else {
        panic!("expected quantity determinant, got {det_unit:?}");
    };
    assert_eq!(
        q.dim,
        Dimension::LENGTH.checked_mul(Dimension::LENGTH).unwrap()
    );
    assert!((q.value.re() - -2.0).abs() < 1e-12);
    let inv_unit = eval_ok(&call("inverse", vec![unit_m]));
    let Value::Matrix(inv_m) = inv_unit else {
        panic!("expected matrix");
    };
    assert_eq!(inv_m.rows, 2);
    let Value::Quantity(first) = &inv_m.data[0] else {
        panic!("expected unit inverse entry, got {:?}", inv_m.data[0]);
    };
    assert_eq!(first.dim, Dimension::LENGTH.checked_powi(-1).unwrap());
    assert!((first.value.re() - -2.0).abs() < 1e-12);

    // Complex determinant/inverse.
    let cm = matrix_expr(
        2,
        2,
        vec![
            cplx_expr(1.0, 1.0),
            num(2.0),
            num(0.0),
            cplx_expr(1.0, -1.0),
        ],
    );
    let cm_val = eval_ok(&cm);
    let det_c = eval_ok(&call("det", vec![cm.clone()]));
    let Value::Number(n) = det_c else {
        panic!("expected number")
    };
    assert!((n.re() - 2.0).abs() < 1e-12 && n.im().abs() < 1e-12);
    let inv_c = eval_ok(&call("inverse", vec![cm]));
    let product = mul_values(&cm_val, &inv_c);
    value_approx(
        &product,
        &matrix_num(2, 2, &[1.0, 0.0, 0.0, 1.0]),
        1e-10,
        "complex M*M^-1 = I",
    );

    // Polar and cross aliases.
    let polar = eval_ok(&call("∠", vec![num(2.0), num(PI / 2.0)]));
    match polar {
        Value::Number(Number::Complex(c)) => {
            assert!(c.re.abs() < 1e-12 && (c.im - 2.0).abs() < 1e-12);
        }
        other => panic!("expected complex polar, got {other:?}"),
    }
    let deg = eval_ok(&call("polar", vec![num(2.0), qty_expr(90.0, "deg")]));
    match deg {
        Value::Number(Number::Complex(c)) => {
            assert!(c.re.abs() < 1e-12 && (c.im - 2.0).abs() < 1e-12);
        }
        other => panic!("expected complex polar, got {other:?}"),
    }
    assert_eq!(
        eval(&call("polar", vec![num(-1.0), num(0.0)])),
        Err(ValueError::InvalidArgument("must be non-negative".into()))
    );
    assert_eq!(
        eval(&call("polar", vec![qty_expr(-2.0, "m"), num(PI / 2.0)])),
        Err(ValueError::InvalidArgument("must be non-negative".into()))
    );
    assert!(matches!(
        eval(&call("polar", vec![num(1.0), num(0.0), num(0.0)])),
        Err(ValueError::WrongArity { .. })
    ));
    let cross = eval_ok(&call(
        "×",
        vec![
            vector_expr(vec![
                qty_expr(1.0, "m"),
                qty_expr(2.0, "m"),
                qty_expr(3.0, "m"),
            ]),
            vector_expr(vec![
                qty_expr(4.0, "m"),
                qty_expr(5.0, "m"),
                qty_expr(6.0, "m"),
            ]),
        ],
    ));
    let Value::Vector(cross_items) = cross else {
        panic!("expected vector cross");
    };
    for (index, expected) in [-3.0, 6.0, -3.0].iter().enumerate() {
        let Value::Quantity(q) = &cross_items[index] else {
            panic!("expected quantity cross component");
        };
        assert_eq!(
            q.dim,
            Dimension::LENGTH.checked_mul(Dimension::LENGTH).unwrap()
        );
        assert!((q.value.re() - expected).abs() < 1e-12);
    }

    // Row and column selectors with ORIGIN.
    let mat = matrix_expr(2, 3, (1..=6).map(|n| num(n as f64)).collect());
    let row0 = eval_ok(&call("matrow", vec![mat.clone(), num(0.0)]));
    assert_eq!(
        row0,
        Value::vector(vec![real(1.0), real(2.0), real(3.0)]).unwrap()
    );
    let col1 = eval_ok(&call("matcol", vec![mat.clone(), num(1.0)]));
    assert_eq!(col1, Value::vector(vec![real(2.0), real(5.0)]).unwrap());
    let mut env = Environment::new();
    env.set_origin(1);
    assert_eq!(env.origin(), 1);
    let row1 = env
        .eval(&call("matrow", vec![mat.clone(), num(1.0)]))
        .unwrap();
    assert_eq!(row1, row0);
    let col2 = env
        .eval(&call("matcol", vec![mat.clone(), num(2.0)]))
        .unwrap();
    assert_eq!(col2, col1);
    assert!(matches!(
        env.eval(&call("matrow", vec![mat.clone(), num(0.0)])),
        Err(ValueError::IndexOutOfBounds { axis: "row", .. })
    ));
    assert!(matches!(
        env.eval(&call("matcol", vec![mat, num(4.0)])),
        Err(ValueError::IndexOutOfBounds { axis: "column", .. })
    ));
}

#[test]
fn xor_membership_and_vectorize() {
    assert_eq!(
        eval_ok(&call("xor", vec![Expr::Bool(true), Expr::Bool(false)])),
        Value::Bool(true)
    );
    assert_eq!(
        eval_ok(&call("⊕", vec![Expr::Bool(true), Expr::Bool(true)])),
        Value::Bool(false)
    );
    assert_eq!(
        eval(&call("xor", vec![num(1.0), Expr::Bool(false)])),
        Err(ValueError::TypeMismatch {
            expected: "a boolean",
            found: ValueKind::Number,
        })
    );
    assert_eq!(
        eval(&call("xor", vec![Expr::Bool(true)])),
        Err(ValueError::WrongArity {
            name: "xor".into(),
            expected: "2",
            got: 1,
        })
    );

    assert_eq!(
        eval_ok(&call(
            "element_of",
            vec![num(3.0), Expr::String("the integers".into())]
        )),
        Value::Bool(true)
    );
    assert_eq!(
        eval_ok(&call(
            "element_of",
            vec![num(3.5), Expr::String("the integers".into())]
        )),
        Value::Bool(false)
    );
    assert_eq!(
        eval_ok(&call("∈", vec![num(3.5), ident("ℝ")])),
        Value::Bool(true)
    );
    assert_eq!(
        eval_ok(&call("element_of", vec![cplx_expr(1.0, 2.0), ident("ℂ")])),
        Value::Bool(true)
    );
    assert_eq!(
        eval_ok(&call(
            "element_of",
            vec![cplx_expr(1.0, 2.0), Expr::String("the real numbers".into())]
        )),
        Value::Bool(false)
    );
    assert_eq!(
        eval_ok(&call("element_of", vec![qty_expr(2.0, "m"), ident("ℝ")])),
        Value::Bool(false)
    );
    assert_eq!(
        eval_ok(&call("element_of", vec![Expr::Bool(true), ident("ℤ")])),
        Value::Bool(false)
    );
    assert!(matches!(
        eval(&call(
            "element_of",
            vec![num(1.0), Expr::String("unknown set".into())]
        )),
        Err(ValueError::InvalidArgument(_))
    ));

    // Vectorize arithmetic, functions, comparisons, and user functions.
    let v1 = vector_expr(vec![num(1.0), num(2.0), num(3.0)]);
    let v2 = vector_expr(vec![num(4.0), num(5.0), num(6.0)]);
    assert_eq!(
        eval_ok(&call(
            "vectorize",
            vec![binary(BinOp::Mul, v1.clone(), v2.clone())]
        )),
        Value::vector(vec![real(4.0), real(10.0), real(18.0)]).unwrap()
    );
    assert_eq!(
        eval_ok(&call(
            "vectorize",
            vec![binary(BinOp::Div, v2.clone(), v1.clone())]
        )),
        Value::vector(vec![real(4.0), real(2.5), real(2.0)]).unwrap()
    );
    assert_eq!(
        eval_ok(&call(
            "vectorize",
            vec![binary(BinOp::Add, v1.clone(), num(10.0))]
        )),
        Value::vector(vec![real(11.0), real(12.0), real(13.0)]).unwrap()
    );
    let squared = eval_ok(&call(
        "vectorize",
        vec![binary(BinOp::Pow, v1.clone(), num(2.0))],
    ));
    assert_eq!(
        squared,
        Value::vector(vec![real(1.0), real(4.0), real(9.0)]).unwrap()
    );
    let sines = eval_ok(&call("vectorize", vec![call("sin", vec![v1.clone()])]));
    let Value::Vector(items) = sines else {
        panic!("expected vector")
    };
    for (i, item) in items.iter().enumerate() {
        let Value::Number(Number::Real(x)) = item else {
            panic!("expected numeric sin")
        };
        assert!((x - ((i + 1) as f64).sin()).abs() < 1e-12);
    }
    let mask = eval_ok(&call(
        "vectorize",
        vec![compare(CompareOp::Gt, v1.clone(), num(1.5))],
    ));
    assert_eq!(
        mask,
        Value::vector(vec![
            Value::Bool(false),
            Value::Bool(true),
            Value::Bool(true)
        ])
        .unwrap()
    );
    let selected = eval_ok(&call(
        "vectorize",
        vec![call(
            "if",
            vec![
                compare(CompareOp::Gt, v1.clone(), num(1.5)),
                v1.clone(),
                num(0.0),
            ],
        )],
    ));
    assert_eq!(
        selected,
        Value::vector(vec![real(0.0), real(2.0), real(3.0)]).unwrap()
    );
    assert!(matches!(
        eval(&call(
            "vectorize",
            vec![call("if", vec![v1.clone(), num(1.0), num(0.0),],)],
        )),
        Err(ValueError::TypeMismatch { .. })
    ));
    let mut env = Environment::new();
    env.exec(&mathcrab_core::Statement::DefineFunction {
        name: "scale_add".into(),
        params: vec!["x".into(), "y".into()],
        body: Expr::Binary {
            op: BinOp::Add,
            lhs: Box::new(Expr::Binary {
                op: BinOp::Mul,
                lhs: Box::new(Expr::Ident("x".into())),
                rhs: Box::new(Expr::Number(2.0)),
            }),
            rhs: Box::new(Expr::Ident("y".into())),
        },
    })
    .unwrap();
    let user = env
        .eval(&call(
            "vectorize",
            vec![call("scale_add", vec![v1.clone(), v2.clone()])],
        ))
        .unwrap();
    assert_eq!(
        user,
        Value::vector(vec![real(6.0), real(9.0), real(12.0)]).unwrap()
    );
    let m1 = matrix_expr(2, 2, vec![num(1.0), num(2.0), num(3.0), num(4.0)]);
    let m2 = matrix_expr(2, 2, vec![num(10.0), num(20.0), num(30.0), num(40.0)]);
    assert_eq!(
        eval_ok(&call("vectorize", vec![binary(BinOp::Mul, m1.clone(), m2)])),
        Value::matrix(2, 2, vec![real(10.0), real(40.0), real(90.0), real(160.0)]).unwrap()
    );
    assert!(matches!(
        eval(&call(
            "vectorize",
            vec![binary(
                BinOp::Add,
                matrix_expr(2, 2, vec![num(1.0), num(2.0), num(3.0), num(4.0)]),
                v1,
            )]
        )),
        Err(ValueError::InvalidArgument(_))
    ));
    assert_eq!(
        eval(&call(
            "vectorize",
            vec![binary(
                BinOp::Div,
                v2,
                vector_expr(vec![num(1.0), num(0.0), num(2.0)])
            )],
        )),
        Err(ValueError::DivisionByZero)
    );
    assert!(matches!(
        eval(&call("vectorize", vec![num(1.0), num(2.0)])),
        Err(ValueError::WrongArity { .. })
    ));
}

// ---------------------------------------------------------------------------
// Matrix structure builtins
// ---------------------------------------------------------------------------

#[test]
fn matrix_structure_identity_diag_submatrix_augment_stack_reverse_matrix_fn() {
    let v = vector_expr(vec![num(1.0), num(2.0), num(3.0)]);
    assert_eq!(eval_ok(&call("length", vec![v.clone()])), real(3.0));
    assert_eq!(eval_ok(&call("last", vec![v.clone()])), real(2.0));
    let mut env = Environment::new();
    env.set_origin(1);
    assert_eq!(env.eval(&call("last", vec![v.clone()])).unwrap(), real(3.0));
    assert_eq!(
        env.eval(&call(
            "last",
            vec![Expr::Range {
                start: Box::new(Expr::Number(0.0)),
                next: None,
                end: Box::new(Expr::Number(4.0)),
            }]
        ))
        .unwrap(),
        real(5.0)
    );
    assert_eq!(
        env.eval(&Expr::Index {
            target: Box::new(ident("v")),
            indices: vec![num(1.0)],
        })
        .unwrap_err(),
        ValueError::UndefinedVariable("v".into())
    );
    env.exec(&mathcrab_core::Statement::Define {
        name: "v".into(),
        expr: v.clone(),
    })
    .unwrap();
    assert_eq!(
        env.eval(&Expr::Index {
            target: Box::new(ident("v")),
            indices: vec![num(1.0)],
        })
        .unwrap(),
        real(1.0)
    );
    assert!(matches!(
        env.eval(&Expr::Index {
            target: Box::new(ident("v")),
            indices: vec![num(0.0)],
        }),
        Err(ValueError::IndexOutOfBounds { axis: "index", .. })
    ));
    assert_eq!(
        env.eval(&call("last", vec![Expr::Vector(vec![])])).unwrap(),
        real(0.0)
    );

    let id = eval_ok(&call("identity", vec![num(3.0)]));
    eval_matrix_approx(
        &call("identity", vec![num(3.0)]),
        3,
        3,
        &[1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0],
        0.0,
    );
    assert!(matches!(id, Value::Matrix(_)));
    assert!(matches!(
        eval(&call("identity", vec![num(0.0)])),
        Err(ValueError::TypeMismatch { .. })
    ));
    assert!(matches!(
        eval(&call("identity", vec![num(-2.0)])),
        Err(ValueError::TypeMismatch { .. })
    ));
    assert!(matches!(
        eval(&call("identity", vec![num(1_500_000.0)])),
        Err(ValueError::InvalidArgument(_))
    ));

    // diag both directions and unitful diagonal.
    eval_matrix_approx(
        &call("diag", vec![vector_expr(vec![num(2.0), num(5.0)])]),
        2,
        2,
        &[2.0, 0.0, 0.0, 5.0],
        0.0,
    );
    let diag_vec = eval_ok(&call(
        "diag",
        vec![matrix_expr(
            2,
            2,
            vec![num(1.0), num(2.0), num(3.0), num(4.0)],
        )],
    ));
    assert_eq!(diag_vec, Value::vector(vec![real(1.0), real(4.0)]).unwrap());
    let diag_units = eval_ok(&call(
        "diag",
        vec![matrix_expr(
            2,
            2,
            vec![qty_expr(1.0, "m"), num(0.0), num(0.0), qty_expr(4.0, "m")],
        )],
    ));
    let Value::Vector(diag_items) = diag_units else {
        panic!("expected vector")
    };
    assert_eq!(
        mathcrab_core::format_value(&diag_items[0], &Default::default()),
        "1 m"
    );
    assert_eq!(
        mathcrab_core::format_value(&diag_items[1], &Default::default()),
        "4 m"
    );
    assert!(matches!(
        eval(&call(
            "diag",
            vec![matrix_expr(2, 3, (1..=6).map(|n| num(n as f64)).collect())]
        )),
        Err(ValueError::InvalidArgument(_))
    ));
    assert!(matches!(
        eval(&call("diag", vec![Expr::Vector(vec![])])),
        Err(ValueError::InvalidArgument(_))
    ));

    // submatrix with ORIGIN=0, reversed indices, and ORIGIN=1.
    let base = matrix_expr(3, 4, (1..=12).map(|n| num(n as f64)).collect());
    eval_matrix_approx(
        &call(
            "submatrix",
            vec![base.clone(), num(0.0), num(1.0), num(1.0), num(2.0)],
        ),
        2,
        2,
        &[2.0, 3.0, 6.0, 7.0],
        0.0,
    );
    eval_matrix_approx(
        &call(
            "submatrix",
            vec![base.clone(), num(1.0), num(0.0), num(3.0), num(1.0)],
        ),
        2,
        3,
        &[8.0, 7.0, 6.0, 4.0, 3.0, 2.0],
        0.0,
    );
    let mut origin_env = Environment::new();
    origin_env.set_origin(1);
    let sub = origin_env
        .eval(&call(
            "submatrix",
            vec![base.clone(), num(2.0), num(3.0), num(1.0), num(2.0)],
        ))
        .unwrap();
    assert_eq!(matrix_from_f64(&sub, 2, 2), vec![5.0, 6.0, 9.0, 10.0]);
    assert!(matches!(
        eval(&call(
            "submatrix",
            vec![base.clone(), num(-1.0), num(1.0), num(0.0), num(1.0)]
        )),
        Err(ValueError::IndexOutOfBounds { axis: "row", .. })
    ));
    assert!(matches!(
        eval(&call(
            "submatrix",
            vec![base.clone(), num(0.0), num(1.0), num(0.0), num(4.0)]
        )),
        Err(ValueError::IndexOutOfBounds { axis: "column", .. })
    ));
    assert!(matches!(
        eval(&call("submatrix", vec![base, num(0.0), num(1.0)])),
        Err(ValueError::WrongArity { .. })
    ));
    // Vectors are accepted as one-column matrices.
    eval_matrix_approx(
        &call(
            "submatrix",
            vec![v.clone(), num(2.0), num(1.0), num(0.0), num(0.0)],
        ),
        2,
        1,
        &[3.0, 2.0],
        0.0,
    );
    assert!(matches!(
        eval(&call(
            "submatrix",
            vec![v, num(0.0), num(0.0), num(0.0), num(1.0)]
        )),
        Err(ValueError::IndexOutOfBounds { axis: "column", .. })
    ));

    // augment and stack shapes/errors.
    let a = matrix_expr(2, 2, vec![num(1.0), num(2.0), num(3.0), num(4.0)]);
    let b = matrix_expr(2, 1, vec![num(5.0), num(6.0)]);
    eval_matrix_approx(
        &call("augment", vec![a.clone(), b.clone()]),
        2,
        3,
        &[1.0, 2.0, 5.0, 3.0, 4.0, 6.0],
        0.0,
    );
    let c = matrix_expr(1, 2, vec![num(7.0), num(8.0)]);
    eval_matrix_approx(
        &call("stack", vec![a.clone(), c]),
        3,
        2,
        &[1.0, 2.0, 3.0, 4.0, 7.0, 8.0],
        0.0,
    );
    eval_matrix_approx(
        &call("augment", vec![num(1.0), num(2.0), num(3.0)]),
        1,
        3,
        &[1.0, 2.0, 3.0],
        0.0,
    );
    eval_matrix_approx(
        &call("stack", vec![num(1.0), num(2.0)]),
        2,
        1,
        &[1.0, 2.0],
        0.0,
    );
    eval_matrix_approx(
        &call(
            "augment",
            vec![
                vector_expr(vec![num(1.0), num(2.0)]),
                vector_expr(vec![num(3.0), num(4.0)]),
            ],
        ),
        2,
        2,
        &[1.0, 3.0, 2.0, 4.0],
        0.0,
    );
    eval_matrix_approx(
        &call(
            "stack",
            vec![
                vector_expr(vec![num(1.0), num(2.0)]),
                vector_expr(vec![num(3.0), num(4.0)]),
            ],
        ),
        4,
        1,
        &[1.0, 2.0, 3.0, 4.0],
        0.0,
    );
    assert!(matches!(
        eval(&call(
            "augment",
            vec![matrix_expr(2, 1, vec![num(1.0), num(2.0)]), num(3.0)]
        )),
        Err(ValueError::InvalidArgument(_))
    ));
    assert!(matches!(
        eval(&call(
            "stack",
            vec![
                matrix_expr(2, 1, vec![num(1.0), num(2.0)]),
                matrix_expr(1, 2, vec![num(3.0), num(4.0)])
            ]
        )),
        Err(ValueError::InvalidArgument(_))
    ));
    assert!(matches!(
        eval(&call("augment", vec![])),
        Err(ValueError::WrongArity { .. })
    ));

    // reverse on vector and matrix.
    assert_eq!(
        eval_ok(&call("reverse", vec![v_exp()])),
        Value::vector(vec![real(3.0), real(2.0), real(1.0)]).unwrap()
    );
    eval_matrix_approx(
        &call(
            "reverse",
            vec![matrix_expr(
                2,
                2,
                vec![num(1.0), num(2.0), num(3.0), num(4.0)],
            )],
        ),
        2,
        2,
        &[3.0, 4.0, 1.0, 2.0],
        0.0,
    );

    // matrix(m, n, f) uses 0-based i,j passed to f.
    let mut func_env = Environment::new();
    func_env
        .exec(&mathcrab_core::Statement::DefineFunction {
            name: "cell".into(),
            params: vec!["i".into(), "j".into()],
            body: Expr::Binary {
                op: BinOp::Add,
                lhs: Box::new(Expr::Binary {
                    op: BinOp::Mul,
                    lhs: Box::new(Expr::Ident("i".into())),
                    rhs: Box::new(Expr::Number(10.0)),
                }),
                rhs: Box::new(Expr::Ident("j".into())),
            },
        })
        .unwrap();
    let built = func_env
        .eval(&call("matrix", vec![num(2.0), num(3.0), ident("cell")]))
        .unwrap();
    assert_eq!(
        matrix_from_f64(&built, 2, 3),
        vec![0.0, 1.0, 2.0, 10.0, 11.0, 12.0]
    );
    assert!(matches!(
        func_env.eval(&call("matrix", vec![num(2.0), num(3.0), num(1.0)])),
        Err(ValueError::TypeMismatch { .. })
    ));
    assert!(matches!(
        func_env.eval(&call(
            "matrix",
            vec![num(1000.0), num(2000.0), ident("cell")]
        )),
        Err(ValueError::InvalidArgument(_))
    ));
}

fn v_exp() -> Expr {
    vector_expr(vec![num(1.0), num(2.0), num(3.0)])
}

// ---------------------------------------------------------------------------
// Norms, conditioning, rank, rref
// ---------------------------------------------------------------------------

#[test]
fn norms_conditioning_rank_rref_and_trace() {
    let m = matrix_expr(2, 2, vec![num(1.0), num(-2.0), num(3.0), num(4.0)]);
    assert_eq!(eval_ok(&call("tr", vec![m.clone()])), real(5.0));
    assert_eq!(eval_ok(&call("trace", vec![m.clone()])), real(5.0));
    assert_eq!(eval_ok(&call("norm1", vec![m.clone()])), real(6.0));
    assert_eq!(eval_ok(&call("normi", vec![m.clone()])), real(7.0));
    let norme = eval_ok(&call("norme", vec![m.clone()]));
    let Value::Number(Number::Real(norme)) = norme else {
        panic!()
    };
    assert!((norme - 30.0_f64.sqrt()).abs() < 1e-12);
    let norm2 = eval_ok(&call("norm2", vec![m.clone()]));
    let Value::Number(Number::Real(norm2)) = norm2 else {
        panic!()
    };
    // Singular values of [[1,-2],[3,4]]: sqrt(15 +/- 5*sqrt(5)).
    let expected_sigma = (15.0 + 5.0 * 5.0_f64.sqrt()).sqrt();
    assert!(
        (norm2 - expected_sigma).abs() < 1e-10,
        "{norm2} vs {expected_sigma}"
    );
    let cond1 = eval_ok(&call("cond1", vec![m.clone()]));
    let Value::Number(Number::Real(cond1)) = cond1 else {
        panic!()
    };
    assert!(cond1 > 1.0 && cond1.is_finite());

    let unit_m = matrix_expr(
        2,
        2,
        vec![
            qty_expr(1.0, "m"),
            qty_expr(2.0, "m"),
            qty_expr(3.0, "m"),
            qty_expr(4.0, "m"),
        ],
    );
    let tr_unit = eval_ok(&call("tr", vec![unit_m.clone()]));
    assert_eq!(
        mathcrab_core::format_value(&tr_unit, &Default::default()),
        "5 m"
    );
    let norm1_unit = eval_ok(&call("norm1", vec![unit_m.clone()]));
    assert_eq!(
        mathcrab_core::format_value(&norm1_unit, &Default::default()),
        "6 m"
    );
    let cond_unit = eval_ok(&call("cond1", vec![unit_m]));
    assert!(matches!(cond_unit, Value::Number(Number::Real(_))));

    assert!(matches!(
        eval(&call(
            "norm1",
            vec![matrix_expr(2, 3, (1..=6).map(|n| num(n as f64)).collect())]
        )),
        Err(ValueError::InvalidArgument(_))
    ));
    assert!(matches!(
        eval(&call(
            "cond2",
            vec![matrix_expr(
                2,
                2,
                vec![num(1.0), num(2.0), num(2.0), num(4.0)]
            )]
        )),
        Err(ValueError::InvalidArgument(_))
    ));
    assert!(matches!(
        eval(&call("tr", vec![vector_expr(vec![num(1.0)])])),
        Err(ValueError::TypeMismatch { .. })
    ));

    // Trace validates diagonal scalar kinds even for 1x1 matrices.
    assert_eq!(
        eval(&call("tr", vec![matrix_expr(1, 1, vec![Expr::Bool(true)])])),
        Err(ValueError::TypeMismatch {
            expected: "a number or quantity",
            found: ValueKind::Bool,
        })
    );
    assert_eq!(
        eval(&call(
            "tr",
            vec![matrix_expr(
                1,
                1,
                vec![Expr::AffineQuantity {
                    value: 20.0,
                    unit: "°C".into()
                }]
            )]
        )),
        Err(ValueError::InvalidTemperatureOperation)
    );
    let tr_1x1 = eval_ok(&call(
        "tr",
        vec![matrix_expr(1, 1, vec![qty_expr(2.0, "m")])],
    ));
    assert_eq!(
        mathcrab_core::format_value(&tr_1x1, &Default::default()),
        "2 m"
    );

    // rank / rref.
    assert_eq!(
        eval_ok(&call(
            "rank",
            vec![matrix_expr(
                2,
                2,
                vec![num(1.0), num(2.0), num(2.0), num(4.0)]
            )],
        )),
        real(1.0)
    );
    assert_eq!(
        eval_ok(&call(
            "rank",
            vec![matrix_expr(
                2,
                2,
                vec![num(1.0), num(2.0), num(3.0), num(4.0)]
            )],
        )),
        real(2.0)
    );
    assert_eq!(
        eval_ok(&call(
            "rank",
            vec![matrix_expr(2, 3, (1..=6).map(|n| num(n as f64)).collect())],
        )),
        real(2.0)
    );
    eval_matrix_approx(
        &call(
            "rref",
            vec![matrix_expr(
                2,
                3,
                vec![num(1.0), num(2.0), num(3.0), num(2.0), num(4.0), num(7.0)],
            )],
        ),
        2,
        3,
        &[1.0, 2.0, 0.0, 0.0, 0.0, 1.0],
        1e-10,
    );
    assert_eq!(
        eval_ok(&call(
            "rank",
            vec![matrix_expr(
                2,
                2,
                vec![num(1.0), num(2.0), num(2.0), num(4.0)]
            )],
        )),
        real(1.0)
    );
    let rref_c = eval_ok(&call(
        "rref",
        vec![matrix_expr(
            2,
            2,
            vec![cplx_expr(1.0, 1.0), num(0.0), num(0.0), num(2.0)],
        )],
    ));
    let Value::Matrix(rref_m) = rref_c else {
        panic!()
    };
    assert_eq!(rref_m.rows, 2);
    let Value::Number(Number::Real(first)) = rref_m.data[0] else {
        panic!()
    };
    assert!((first - 1.0).abs() < 1e-12);
    assert_eq!(
        eval(&call(
            "rref",
            vec![matrix_expr(
                2,
                2,
                vec![qty_expr(1.0, "m"), num(0.0), num(0.0), qty_expr(1.0, "m")]
            )]
        )),
        Err(ValueError::DimensionMismatch)
    );
}

// ---------------------------------------------------------------------------
// Decompositions and solvers
// ---------------------------------------------------------------------------

#[test]
fn lu_qr_cholesky_svd_geninv_and_lsolve() {
    // LU on square and rectangular matrices.
    let a = matrix_expr(2, 2, vec![num(1.0), num(2.0), num(3.0), num(4.0)]);
    let a_val = eval_ok(&a);
    let lu_val = eval_ok(&call("lu", vec![a.clone()]));
    let Value::Vector(factors) = &lu_val else {
        panic!("expected nested vector")
    };
    assert_eq!(factors.len(), 3);
    let (p, l, u) = (&factors[0], &factors[1], &factors[2]);
    let pa = mul_values(p, &a_val);
    let luprod = mul_values(l, u);
    value_approx(&pa, &luprod, 1e-12, "P*A = L*U");
    let Value::Matrix(lm) = l else { panic!() };
    let Value::Matrix(um) = u else { panic!() };
    for i in 0..lm.rows {
        for j in (i + 1)..lm.cols {
            assert!(
                matches!(&lm.data[i * lm.cols + j], Value::Number(Number::Real(x)) if x.abs() < 1e-12)
            );
        }
        if i < lm.cols {
            assert!(
                matches!(&lm.data[i * lm.cols + i], Value::Number(Number::Real(x)) if (x - 1.0).abs() < 1e-12)
            );
        }
    }
    for i in 0..um.rows {
        for j in 0..i.min(um.cols) {
            assert!(
                matches!(&um.data[i * um.cols + j], Value::Number(Number::Real(x)) if x.abs() < 1e-12)
            );
        }
    }
    let rect = matrix_expr(
        3,
        2,
        vec![num(2.0), num(1.0), num(1.0), num(3.0), num(4.0), num(5.0)],
    );
    let rect_val = eval_ok(&rect);
    let lu_rect = eval_ok(&call("lu", vec![rect.clone()]));
    let Value::Vector(rf) = &lu_rect else {
        panic!()
    };
    assert_eq!(rf.len(), 3);
    let pa2 = mul_values(&rf[0], &rect_val);
    let lu2 = mul_values(&rf[1], &rf[2]);
    value_approx(&pa2, &lu2, 1e-10, "rectangular P*A = L*U");

    // QR reconstructs and produces orthonormal Q.
    let qr_val = eval_ok(&call("qr", vec![a.clone()]));
    let Value::Vector(qrf) = &qr_val else {
        panic!("expected nested vector")
    };
    assert_eq!(qrf.len(), 2);
    let (q, r) = (&qrf[0], &qrf[1]);
    let qrprod = mul_values(q, r);
    value_approx(&qrprod, &a_val, 1e-12, "Q*R = A");
    let q_t = eval_ok(&call("transpose", vec![v_expr(q)]));
    let qq_t = mul_values(&q_t, q);
    value_approx(
        &qq_t,
        &matrix_num(2, 2, &[1.0, 0.0, 0.0, 1.0]),
        1e-12,
        "Q^T*Q = I",
    );
    let Value::Matrix(rm) = r else { panic!() };
    for i in 0..rm.rows {
        for j in 0..i.min(rm.cols) {
            assert!(
                matches!(&rm.data[i * rm.cols + j], Value::Number(Number::Real(x)) if x.abs() < 1e-12)
            );
        }
    }
    let qr_rect = eval_ok(&call("qr", vec![rect.clone()]));
    let Value::Vector(rq) = &qr_rect else {
        panic!()
    };
    assert_eq!(rq.len(), 2);
    let qr_rect_prod = mul_values(&rq[0], &rq[1]);
    value_approx(&qr_rect_prod, &rect_val, 1e-10, "rect QR");

    // Cholesky: symmetric positive definite and error cases.
    let spd = matrix_expr(2, 2, vec![num(4.0), num(2.0), num(2.0), num(3.0)]);
    let spd_val = eval_ok(&spd);
    let chol = eval_ok(&call("cholesky", vec![spd.clone()]));
    let chol_t = eval_ok(&call("transpose", vec![v_expr(&chol)]));
    let recon = mul_values(&chol, &chol_t);
    value_approx(&recon, &spd_val, 1e-12, "L*L^T = M");
    let Value::Matrix(cm) = &chol else { panic!() };
    assert!(matches!(&cm.data[1], Value::Number(Number::Real(x)) if x.abs() < 1e-12));
    assert!(matches!(
        eval(&call(
            "cholesky",
            vec![matrix_expr(
                2,
                2,
                vec![num(1.0), num(2.0), num(2.0), num(1.0)]
            )]
        )),
        Err(ValueError::InvalidArgument(_))
    ));
    assert!(matches!(
        eval(&call(
            "cholesky",
            vec![matrix_expr(
                2,
                2,
                vec![num(1.0), num(2.0), num(3.0), num(4.0)]
            )]
        )),
        Err(ValueError::InvalidArgument(_))
    ));
    let complex_h = matrix_expr(
        2,
        2,
        vec![
            num(2.0),
            cplx_expr(0.0, 1.0),
            cplx_expr(0.0, -1.0),
            num(2.0),
        ],
    );
    let complex_h_val = eval_ok(&complex_h);
    let chol_c = eval_ok(&call("cholesky", vec![complex_h.clone()]));
    let chol_c_h = eval_ok(&call(
        "transpose",
        vec![call("conjugate", vec![v_expr(&chol_c)])],
    ));
    let recon_c = mul_values(&chol_c, &chol_c_h);
    value_approx(&recon_c, &complex_h_val, 1e-10, "complex L*L^H = M");

    // SVD returns [s, U, VH] and reconstructs.
    let tall = matrix_expr(
        3,
        2,
        vec![num(1.0), num(2.0), num(3.0), num(4.0), num(5.0), num(6.0)],
    );
    let tall_value = eval_ok(&tall);
    let svd_val = eval_ok(&call("svd", vec![tall.clone()]));
    let Value::Vector(svd_parts) = &svd_val else {
        panic!()
    };
    assert_eq!(svd_parts.len(), 3);
    let Value::Vector(s_vals) = &svd_parts[0] else {
        panic!("expected singular vector")
    };
    assert_eq!(s_vals.len(), 2);
    let Value::Matrix(u_m) = &svd_parts[1] else {
        panic!()
    };
    let Value::Matrix(vh_m) = &svd_parts[2] else {
        panic!()
    };
    assert_eq!((u_m.rows, u_m.cols), (3, 2));
    assert_eq!((vh_m.rows, vh_m.cols), (2, 2));
    // U^H U = I, VH VH^H = I.
    let u_h = eval_ok(&call(
        "transpose",
        vec![call("conjugate", vec![v_expr(&svd_parts[1])])],
    ));
    let utu = mul_values(&u_h, &svd_parts[1]);
    value_approx(
        &utu,
        &matrix_num(2, 2, &[1.0, 0.0, 0.0, 1.0]),
        1e-10,
        "U^H U = I",
    );
    let vh_h = eval_ok(&call(
        "transpose",
        vec![call("conjugate", vec![v_expr(&svd_parts[2])])],
    ));
    let vvh = mul_values(&svd_parts[2], &vh_h);
    value_approx(
        &vvh,
        &matrix_num(2, 2, &[1.0, 0.0, 0.0, 1.0]),
        1e-10,
        "VH VH^H = I",
    );
    // Reconstruct U * diag(s) * VH.
    let diag_s = eval_ok(&call("diag", vec![v_expr(&svd_parts[0])]));
    let us = mul_values(&svd_parts[1], &diag_s);
    let recon_s = mul_values(&us, &svd_parts[2]);
    value_approx(&recon_s, &tall_value, 1e-10, "U*diag(s)*VH = A");
    let svds_val = eval_ok(&call("svds", vec![complex_tall()]));
    let Value::Vector(sv_s) = svds_val else {
        panic!()
    };
    assert_eq!(sv_s.len(), 2);
    assert!(matches!(
        eval(&call(
            "svd",
            vec![matrix_expr(2, 3, (1..=6).map(|n| num(n as f64)).collect())]
        )),
        Err(ValueError::InvalidArgument(_))
    ));

    // geninv (pseudoinverse) on square, tall, and rank-deficient.
    let gen_value = eval_ok(&call("geninv", vec![tall.clone()]));
    let Value::Matrix(gen_m) = &gen_value else {
        panic!()
    };
    assert_eq!((gen_m.rows, gen_m.cols), (2, 3));
    let tall_value = eval_ok(&tall);
    let ag = mul_values(&tall_value, &gen_value);
    let aga = mul_values(&ag, &tall_value);
    value_approx(&aga, &tall_value, 1e-9, "A*P*A = A");
    let singular_tall = matrix_expr(
        3,
        2,
        vec![num(1.0), num(2.0), num(2.0), num(4.0), num(3.0), num(6.0)],
    );
    let singular_tall_value = eval_ok(&singular_tall);
    let sp_value = eval_ok(&call("geninv", vec![singular_tall.clone()]));
    let Value::Matrix(sp_m) = &sp_value else {
        panic!()
    };
    assert_eq!((sp_m.rows, sp_m.cols), (2, 3));
    assert!(
        sp_m.data
            .iter()
            .all(|v| matches!(v, Value::Number(Number::Real(_))))
    );
    let spa = mul_values(&singular_tall_value, &sp_value);
    let spap = mul_values(&spa, &singular_tall_value);
    value_approx(
        &spap,
        &singular_tall_value,
        1e-9,
        "A*P*A = A (singular tall)",
    );
    let p_a_p = mul_values(&mul_values(&sp_value, &singular_tall_value), &sp_value);
    value_approx(&p_a_p, &sp_value, 1e-9, "P*A*P = P (singular tall)");
    assert!(matches!(
        eval(&call(
            "geninv",
            vec![matrix_expr(2, 3, (1..=6).map(|n| num(n as f64)).collect())]
        )),
        Err(ValueError::InvalidArgument(_))
    ));

    // lsolve vector/matrix rhs, complex, units, singular, and least squares.
    let a2 = matrix_expr(2, 2, vec![num(2.0), num(1.0), num(1.0), num(3.0)]);
    let sol = eval_ok(&call(
        "lsolve",
        vec![a2.clone(), vector_expr(vec![num(5.0), num(10.0)])],
    ));
    assert_eq!(sol, Value::vector(vec![real(1.0), real(3.0)]).unwrap());
    let sol_m = eval_ok(&call(
        "lsolve",
        vec![
            a2.clone(),
            matrix_expr(2, 2, vec![num(5.0), num(1.0), num(10.0), num(2.0)]),
        ],
    ));
    assert_eq!(matrix_from_f64(&sol_m, 2, 2), vec![1.0, 0.2, 3.0, 0.6]);
    let ls_units = eval_ok(&call(
        "lsolve",
        vec![
            matrix_expr(
                2,
                2,
                vec![
                    qty_expr(2.0, "m"),
                    qty_expr(1.0, "m"),
                    qty_expr(1.0, "m"),
                    qty_expr(3.0, "m"),
                ],
            ),
            vector_expr(vec![
                binary(
                    BinOp::Mul,
                    num(5.0),
                    binary(BinOp::Pow, ident("m"), num(2.0)),
                ),
                binary(
                    BinOp::Mul,
                    num(10.0),
                    binary(BinOp::Pow, ident("m"), num(2.0)),
                ),
            ]),
        ],
    ));
    let Value::Vector(ls_items) = ls_units else {
        panic!()
    };
    let Value::Quantity(q0) = &ls_items[0] else {
        panic!("expected unit solution")
    };
    assert_eq!(q0.dim, Dimension::LENGTH);
    assert!((q0.value.re() - 1.0).abs() < 1e-12);
    let Value::Quantity(q1) = &ls_items[1] else {
        panic!()
    };
    assert!((q1.value.re() - 3.0).abs() < 1e-12);
    assert!(matches!(
        eval(&call(
            "lsolve",
            vec![
                matrix_expr(2, 2, vec![num(1.0), num(2.0), num(2.0), num(4.0)]),
                vector_expr(vec![num(1.0), num(2.0)]),
            ]
        )),
        Err(ValueError::InvalidArgument(_))
    ));
    let lsq = eval_ok(&call(
        "lsolve",
        vec![
            matrix_expr(
                3,
                2,
                vec![num(1.0), num(0.0), num(0.0), num(1.0), num(1.0), num(1.0)],
            ),
            vector_expr(vec![num(1.0), num(2.0), num(3.0)]),
        ],
    ));
    let Value::Vector(lsq_items) = lsq else {
        panic!()
    };
    let Value::Number(Number::Real(x0)) = lsq_items[0] else {
        panic!()
    };
    let Value::Number(Number::Real(x1)) = lsq_items[1] else {
        panic!()
    };
    assert!((x0 - 1.0).abs() < 1e-10 && (x1 - 2.0).abs() < 1e-10);
}

fn complex_tall() -> Expr {
    matrix_expr(
        3,
        2,
        vec![
            cplx_expr(1.0, 1.0),
            num(0.0),
            num(0.0),
            cplx_expr(2.0, -1.0),
            cplx_expr(1.0, 0.0),
            cplx_expr(0.0, 1.0),
        ],
    )
}

#[test]
fn eigenvalues_eigenvectors_and_left_eigenvectors() {
    let sym = matrix_expr(2, 2, vec![num(2.0), num(1.0), num(1.0), num(2.0)]);
    let vals = eval_ok(&call("eigenvals", vec![sym.clone()]));
    let Value::Vector(items) = vals else { panic!() };
    assert_eq!(items.len(), 2);
    let Value::Number(Number::Real(v0)) = items[0] else {
        panic!()
    };
    let Value::Number(Number::Real(v1)) = items[1] else {
        panic!()
    };
    assert!((v0 - 3.0).abs() < 1e-10 && (v1 - 1.0).abs() < 1e-10);

    let vecs = eval_ok(&call("eigenvecs", vec![sym.clone()]));
    let Value::Matrix(vm) = vecs else { panic!() };
    assert_eq!((vm.rows, vm.cols), (2, 2));
    let sym_val = Value::Matrix(
        mathcrab_core::Matrix::new(2, 2, vec![real(2.0), real(1.0), real(1.0), real(2.0)]).unwrap(),
    );
    // Columns are orthonormal and A v = lambda v.
    let vecs_val = v_expr(&Value::Matrix(vm.clone()));
    let vecs_t_val = eval_ok(&call("transpose", vec![vecs_val.clone()]));
    let vecs_val_value = eval_ok(&vecs_val);
    let gram = mul_values(&vecs_t_val, &vecs_val_value);
    value_approx(
        &gram,
        &matrix_num(2, 2, &[1.0, 0.0, 0.0, 1.0]),
        1e-10,
        "eigenvecs columns orthonormal",
    );

    for col in 0..2 {
        let mut v = Vec::new();
        for row in 0..2 {
            v.push(vm.data[row * 2 + col].clone());
        }
        let v_value = Value::vector(v).unwrap();
        let m_v = eval_value_mul(&sym_val, &v_value);
        let eig = match col {
            0 => v0,
            _ => v1,
        };
        let scaled = Value::vector(match &v_value {
            Value::Vector(vs) => vs
                .iter()
                .map(|item| item.checked_mul(&real(eig)).unwrap())
                .collect(),
            _ => unreachable!(),
        })
        .unwrap();
        value_approx(&m_v, &scaled, 1e-10, "M v = lambda v");
        let norm2 = match &v_value {
            Value::Vector(vs) => vs
                .iter()
                .map(|item| {
                    let x = item.as_number_or_panic();
                    x * x
                })
                .sum::<f64>()
                .sqrt(),
            _ => unreachable!(),
        };
        assert!((norm2 - 1.0).abs() < 1e-10);
    }

    // General real matrix with complex eigenvalue pair.
    let rotation = matrix_expr(2, 2, vec![num(0.0), num(-1.0), num(1.0), num(0.0)]);
    let rot_vals = eval_ok(&call("eigenvals", vec![rotation]));
    let Value::Vector(rot_items) = rot_vals else {
        panic!()
    };
    assert_eq!(rot_items.len(), 2);
    let has_i = rot_items.iter().any(|v| match v {
        Value::Number(Number::Complex(c)) => c.re.abs() < 1e-8 && (c.im - 1.0).abs() < 1e-8,
        _ => false,
    });
    let has_neg_i = rot_items.iter().any(|v| match v {
        Value::Number(Number::Complex(c)) => c.re.abs() < 1e-8 && (c.im + 1.0).abs() < 1e-8,
        _ => false,
    });
    assert!(has_i && has_neg_i, "got {rot_items:?}");

    // eigenvec(M, z) normalized and satisfies M v = z v.
    let eigvec = eval_ok(&call("eigenvec", vec![sym.clone(), num(3.0)]));
    let Value::Vector(ev_items) = eigvec else {
        panic!()
    };
    assert_eq!(ev_items.len(), 2);
    let ev_norm = ev_items
        .iter()
        .map(|item| {
            let x = item.as_number_or_panic();
            x * x
        })
        .sum::<f64>()
        .sqrt();
    assert!((ev_norm - 1.0).abs() < 1e-10);
    let m_val = sym_val;
    let mv = eval_value_mul(&m_val, &Value::vector(ev_items.clone()).unwrap());
    let scaled = Value::vector(
        ev_items
            .iter()
            .map(|x| x.checked_mul(&real(3.0)).unwrap())
            .collect(),
    )
    .unwrap();
    value_approx(&mv, &scaled, 1e-10, "eigenvec M v = 3 v");

    // Left eigenvectors for non-symmetric matrix.
    let nonsym = matrix_expr(2, 2, vec![num(4.0), num(1.0), num(2.0), num(3.0)]);
    let nvals = eval_ok(&call("eigenvals", vec![nonsym.clone()]));
    let Value::Vector(nitems) = nvals else {
        panic!()
    };
    let left = eval_ok(&call(
        "eigenvecs",
        vec![nonsym.clone(), Expr::String("L".into())],
    ));
    let Value::Matrix(lm) = left else { panic!() };
    let n_val = Value::Matrix(
        mathcrab_core::Matrix::new(2, 2, vec![real(4.0), real(1.0), real(2.0), real(3.0)]).unwrap(),
    );
    for col in 0..2 {
        let lambda = match &nitems[col] {
            Value::Number(n) => *n,
            _ => panic!("expected number eigenvalue"),
        };
        let mut v_items = Vec::new();
        for row in 0..2 {
            v_items.push(lm.data[row * 2 + col].clone());
        }
        let v = Value::vector(v_items).unwrap();
        // v^H M = lambda v^H.
        let v_h = Value::vector(match &v {
            Value::Vector(items) => items
                .iter()
                .map(|x| x.checked_conjugate().unwrap())
                .collect(),
            _ => unreachable!(),
        })
        .unwrap();
        let vh_m = eval_value_mul(&v_h, &n_val);
        let scaled = Value::vector(match &v_h {
            Value::Vector(items) => items
                .iter()
                .map(|x| x.checked_mul(&Value::Number(lambda)).unwrap())
                .collect(),
            _ => unreachable!(),
        })
        .unwrap();
        value_approx(&vh_m, &scaled, 1e-9, "left eigenvector");
    }

    // Unit-bearing eigenvals preserve dimension, eigenvec requires matching dim.
    let unit_m = matrix_expr(
        2,
        2,
        vec![
            qty_expr(2.0, "m"),
            qty_expr(1.0, "m"),
            qty_expr(1.0, "m"),
            qty_expr(2.0, "m"),
        ],
    );
    let unit_vals = eval_ok(&call("eigenvals", vec![unit_m.clone()]));
    let Value::Vector(unit_items) = unit_vals else {
        panic!()
    };
    let Value::Quantity(q) = &unit_items[0] else {
        panic!()
    };
    assert_eq!(q.dim, Dimension::LENGTH);
    assert!((q.value.re() - 3.0).abs() < 1e-10);
    assert!(matches!(
        eval(&call("eigenvec", vec![unit_m, num(3.0)])),
        Err(ValueError::DimensionMismatch)
    ));
    assert!(matches!(
        eval(&call(
            "eigenvecs",
            vec![matrix_expr(2, 3, (1..=6).map(|n| num(n as f64)).collect())]
        )),
        Err(ValueError::InvalidArgument(_))
    ));
}

trait ValueTestExt {
    fn into_expr_value(self) -> Expr;
    fn as_number_or_panic(&self) -> f64;
}

impl ValueTestExt for Value {
    fn into_expr_value(self) -> Expr {
        match self {
            Value::Number(Number::Real(x)) => Expr::Number(x),
            Value::Number(Number::Complex(c)) => Expr::Binary {
                op: BinOp::Add,
                lhs: Box::new(Expr::Number(c.re)),
                rhs: Box::new(Expr::Binary {
                    op: BinOp::Mul,
                    lhs: Box::new(Expr::Number(c.im)),
                    rhs: Box::new(Expr::Ident("i".into())),
                }),
            },
            Value::Matrix(m) => Expr::Matrix {
                rows: m.rows,
                cols: m.cols,
                data: m.data.into_iter().map(Value::into_expr_value).collect(),
            },
            Value::Vector(items) => {
                Expr::Vector(items.into_iter().map(Value::into_expr_value).collect())
            }
            other => panic!("cannot convert {other:?} to Expr"),
        }
    }

    fn as_number_or_panic(&self) -> f64 {
        match self {
            Value::Number(Number::Real(x)) => *x,
            other => panic!("expected real number, got {other:?}"),
        }
    }
}

fn eval_value_mul(lhs: &Value, rhs: &Value) -> Value {
    lhs.checked_mul(rhs).unwrap()
}

fn mul_values(lhs: &Value, rhs: &Value) -> Value {
    lhs.checked_mul(rhs).unwrap()
}

fn v_expr(value: &Value) -> Expr {
    value.clone().into_expr_value()
}

// ---------------------------------------------------------------------------
// Sorting and lookup
// ---------------------------------------------------------------------------

#[test]
fn sorting_and_lookup_functions_with_origin() {
    let unsorted = vector_expr(vec![num(3.0), num(1.0), num(2.0)]);
    assert_eq!(
        eval_ok(&call("sort", vec![unsorted])),
        Value::vector(vec![real(1.0), real(2.0), real(3.0)]).unwrap()
    );
    let strings = vector_expr(vec![
        Expr::String("b".into()),
        Expr::String("a".into()),
        Expr::String("c".into()),
    ]);
    assert_eq!(
        eval_ok(&call("sort", vec![strings])),
        Value::vector(vec![
            Value::String("a".into()),
            Value::String("b".into()),
            Value::String("c".into())
        ])
        .unwrap()
    );
    let mixed_units = vector_expr(vec![qty_expr(150.0, "cm"), qty_expr(1.0, "m")]);
    let sorted_units = eval_ok(&call("sort", vec![mixed_units]));
    let Value::Vector(sorted_units_items) = sorted_units else {
        panic!()
    };
    assert!((sorted_units_items[0].as_quantity_or_panic() - 1.0).abs() < 1e-12);
    assert!((sorted_units_items[1].as_quantity_or_panic() - 1.5).abs() < 1e-12);
    let complex_vec = vector_expr(vec![
        cplx_expr(3.0, 5.0),
        cplx_expr(1.0, -2.0),
        cplx_expr(2.0, 0.0),
    ]);
    let sorted_complex = eval_ok(&call("sort", vec![complex_vec]));
    let Value::Vector(sorted_complex_items) = sorted_complex else {
        panic!()
    };
    assert_eq!(sorted_complex_items[0].as_number_re(), 1.0);
    assert_eq!(sorted_complex_items[1].as_number_re(), 2.0);
    assert_eq!(sorted_complex_items[2].as_number_re(), 3.0);
    assert!(matches!(
        eval(&call("sort", vec![num(1.0)])),
        Err(ValueError::TypeMismatch { .. })
    ));

    let m = matrix_expr(
        3,
        2,
        vec![
            num(3.0),
            num(30.0),
            num(1.0),
            num(10.0),
            num(2.0),
            num(20.0),
        ],
    );
    eval_matrix_approx(
        &call("csort", vec![m.clone(), num(0.0)]),
        3,
        2,
        &[1.0, 10.0, 2.0, 20.0, 3.0, 30.0],
        0.0,
    );
    eval_matrix_approx(
        &call("rsort", vec![m.clone(), num(0.0)]),
        3,
        2,
        &[3.0, 30.0, 1.0, 10.0, 2.0, 20.0],
        0.0,
    );
    let mut origin_env = Environment::new();
    origin_env.set_origin(1);
    let shifted_csort = origin_env
        .eval(&call("csort", vec![m.clone(), num(2.0)]))
        .unwrap();
    let Value::Matrix(cm) = shifted_csort else {
        panic!()
    };
    // Column index 2 with ORIGIN=1 is internal column 1.
    assert_eq!(
        value_to_reals(&Value::Matrix(cm)),
        vec![1.0, 10.0, 2.0, 20.0, 3.0, 30.0]
    );
    assert!(matches!(
        origin_env.eval(&call("csort", vec![m.clone(), num(0.0)])),
        Err(ValueError::IndexOutOfBounds { axis: "column", .. })
    ));
    assert!(matches!(
        eval(&call("rsort", vec![m, num(5.0)])),
        Err(ValueError::IndexOutOfBounds { axis: "row", .. })
    ));
    assert!(matches!(
        eval(&call("csort", vec![num(1.0), num(0.0)])),
        Err(ValueError::TypeMismatch { .. })
    ));
    let _ = m_exp();

    // match / lookup / vlookup / hlookup with ORIGIN and modifiers.
    let vec = vector_expr(vec![num(10.0), num(20.0), num(20.0), num(30.0)]);
    let match_eq = eval_ok(&call("match", vec![num(20.0), vec.clone()]));
    assert_eq!(match_eq, Value::vector(vec![real(1.0), real(2.0)]).unwrap());
    let match_gt = eval_ok(&call(
        "match",
        vec![num(20.0), vec.clone(), Expr::String("gt".into())],
    ));
    assert_eq!(match_gt, Value::vector(vec![real(3.0)]).unwrap());
    let match_lt = eval_ok(&call(
        "match",
        vec![num(20.0), vec.clone(), Expr::String("lt".into())],
    ));
    assert_eq!(match_lt, Value::vector(vec![real(0.0)]).unwrap());
    let match_leq = eval_ok(&call(
        "match",
        vec![num(20.0), vec.clone(), Expr::String("leq".into())],
    ));
    assert_eq!(
        match_leq,
        Value::vector(vec![real(0.0), real(1.0), real(2.0)]).unwrap()
    );
    let match_geq = eval_ok(&call(
        "match",
        vec![num(20.0), vec.clone(), Expr::String("geq".into())],
    ));
    assert_eq!(
        match_geq,
        Value::vector(vec![real(1.0), real(2.0), real(3.0)]).unwrap()
    );
    let match_not = eval_ok(&call(
        "match",
        vec![num(20.0), vec.clone(), Expr::String("not".into())],
    ));
    assert_eq!(
        match_not,
        Value::vector(vec![real(0.0), real(3.0)]).unwrap()
    );
    let match_near = eval_ok(&call(
        "match",
        vec![num(21.0), vec.clone(), Expr::String("near".into())],
    ));
    assert_eq!(
        match_near,
        Value::vector(vec![real(1.0), real(2.0)]).unwrap()
    );
    let match_range = eval_ok(&call(
        "match",
        vec![
            vector_expr(vec![num(15.0), num(25.0)]),
            vec.clone(),
            Expr::String("range".into()),
        ],
    ));
    assert_eq!(
        match_range,
        Value::vector(vec![real(1.0), real(2.0)]).unwrap()
    );
    assert!(matches!(
        eval(&call("match", vec![num(99.0), vec.clone()])),
        Err(ValueError::InvalidArgument(_))
    ));
    assert!(matches!(
        eval(&call(
            "match",
            vec![num(1.0), vec.clone(), Expr::String("bogus".into())],
        )),
        Err(ValueError::InvalidArgument(_))
    ));
    assert!(matches!(
        eval(&call("match", vec![num(1.0)])),
        Err(ValueError::WrongArity { .. })
    ));

    let mut origin_env = Environment::new();
    origin_env.set_origin(1);
    let shifted_match = origin_env
        .eval(&call("match", vec![num(20.0), vec.clone()]))
        .unwrap();
    assert_eq!(
        shifted_match,
        Value::vector(vec![real(2.0), real(3.0)]).unwrap()
    );

    let matrix = matrix_expr(
        3,
        3,
        vec![
            num(1.0),
            num(2.0),
            num(3.0),
            num(4.0),
            num(5.0),
            num(6.0),
            num(7.0),
            num(8.0),
            num(9.0),
        ],
    );
    let match_pairs = eval_ok(&call("match", vec![num(5.0), matrix.clone()]));
    let Value::Vector(pairs) = match_pairs else {
        panic!()
    };
    assert_eq!(pairs.len(), 1);
    let Value::Vector(pair) = &pairs[0] else {
        panic!("expected pair")
    };
    assert_eq!(pair, &vec![real(1.0), real(1.0)]);

    let lookup_val = eval_ok(&call(
        "lookup",
        vec![
            num(20.0),
            vec.clone(),
            vector_expr(vec![num(200.0), num(300.0), num(400.0), num(500.0)]),
        ],
    ));
    assert_eq!(
        lookup_val,
        Value::vector(vec![real(300.0), real(400.0)]).unwrap()
    );
    let lookup_m = eval_ok(&call(
        "lookup",
        vec![num(5.0), matrix.clone(), matrix.clone()],
    ));
    assert_eq!(lookup_m, Value::vector(vec![real(5.0)]).unwrap());
    assert!(matches!(
        eval(&call(
            "lookup",
            vec![num(20.0), vec, vector_expr(vec![num(1.0), num(2.0)]),]
        )),
        Err(ValueError::InvalidArgument(_))
    ));

    let vlook = eval_ok(&call("vlookup", vec![num(4.0), matrix.clone(), num(2.0)]));
    assert_eq!(vlook, Value::vector(vec![real(6.0)]).unwrap());
    let hlook = eval_ok(&call("hlookup", vec![num(2.0), matrix.clone(), num(2.0)]));
    assert_eq!(hlook, Value::vector(vec![real(8.0)]).unwrap());
    let shifted_v = origin_env
        .eval(&call("vlookup", vec![num(4.0), matrix.clone(), num(3.0)]))
        .unwrap();
    assert_eq!(shifted_v, Value::vector(vec![real(6.0)]).unwrap());
    let shifted_h = origin_env
        .eval(&call("hlookup", vec![num(2.0), matrix.clone(), num(3.0)]))
        .unwrap();
    assert_eq!(shifted_h, Value::vector(vec![real(8.0)]).unwrap());
    assert!(matches!(
        origin_env.eval(&call("vlookup", vec![num(4.0), matrix.clone(), num(0.0)])),
        Err(ValueError::IndexOutOfBounds { axis: "column", .. })
    ));
    let vh = eval_ok(&call("vhlookup", vec![num(4.0), num(2.0), matrix.clone()]));
    let Value::Matrix(vh_m) = vh else { panic!() };
    assert_eq!((vh_m.rows, vh_m.cols), (1, 1));
    assert_eq!(vh_m.data[0], real(5.0));

    // "near" picks the closest header value for vlookup/hlookup/vhlookup.
    let near_v = eval_ok(&call(
        "vlookup",
        vec![
            num(4.1),
            matrix.clone(),
            num(2.0),
            Expr::String("near".into()),
        ],
    ));
    assert_eq!(near_v, Value::vector(vec![real(6.0)]).unwrap());
    let near_h = eval_ok(&call(
        "hlookup",
        vec![
            num(2.1),
            matrix.clone(),
            num(2.0),
            Expr::String("near".into()),
        ],
    ));
    assert_eq!(near_h, Value::vector(vec![real(8.0)]).unwrap());
    let near_vh = eval_ok(&call(
        "vhlookup",
        vec![
            num(4.1),
            num(2.1),
            matrix.clone(),
            Expr::String("near".into()),
        ],
    ));
    let Value::Matrix(near_vh_m) = near_vh else {
        panic!()
    };
    assert_eq!(near_vh_m.data, vec![real(5.0)]);
    let range_vh = eval_ok(&call(
        "vhlookup",
        vec![
            vector_expr(vec![num(0.5), num(1.5)]),
            vector_expr(vec![num(1.5), num(3.0)]),
            matrix.clone(),
            Expr::String("range".into()),
        ],
    ));
    let Value::Matrix(range_vh_m) = range_vh else {
        panic!()
    };
    assert_eq!((range_vh_m.rows, range_vh_m.cols), (1, 2));
    assert_eq!(range_vh_m.data, vec![real(2.0), real(3.0)]);

    // ORIGIN can be defined through statements and set_origin stays in sync.
    let mut origin_stmt_env = Environment::new();
    origin_stmt_env
        .exec(&mathcrab_core::Statement::Define {
            name: "ORIGIN".into(),
            expr: num(2.0),
        })
        .unwrap();
    assert_eq!(origin_stmt_env.origin(), 2);
    assert_eq!(origin_stmt_env.eval(&ident("ORIGIN")).unwrap(), real(2.0));
    origin_stmt_env.set_origin(3);
    assert_eq!(origin_stmt_env.eval(&ident("ORIGIN")).unwrap(), real(3.0));
    assert_eq!(origin_stmt_env.get("ORIGIN").cloned(), Some(real(3.0)));
    assert!(matches!(
        origin_stmt_env.exec(&mathcrab_core::Statement::Define {
            name: "ORIGIN".into(),
            expr: num(1.5),
        }),
        Err(ValueError::InvalidArgument(_))
    ));
    assert_eq!(origin_stmt_env.origin(), 3);
}

trait QuantityTestExt {
    fn as_quantity_or_panic(&self) -> f64;
    fn as_number_re(&self) -> f64;
}

impl QuantityTestExt for Value {
    fn as_quantity_or_panic(&self) -> f64 {
        match self {
            Value::Quantity(q) => q.value.re(),
            other => panic!("expected quantity, got {other:?}"),
        }
    }

    fn as_number_re(&self) -> f64 {
        match self {
            Value::Number(n) => n.re(),
            other => panic!("expected number, got {other:?}"),
        }
    }
}

fn m_exp() -> Expr {
    matrix_expr(2, 2, vec![num(1.0), num(2.0), num(3.0), num(4.0)])
}

fn value_to_reals(value: &Value) -> Vec<f64> {
    match value {
        Value::Matrix(m) => m
            .data
            .iter()
            .map(|v| match v {
                Value::Number(Number::Real(x)) => *x,
                other => panic!("expected real, got {other:?}"),
            })
            .collect(),
        other => panic!("expected matrix, got {other:?}"),
    }
}

// ---------------------------------------------------------------------------
// Number theory and error/bounds safety
// ---------------------------------------------------------------------------

#[test]
fn gcd_lcm_number_theory_and_bounded_errors() {
    assert_eq!(eval_ok(&call("gcd", vec![num(12.0), num(18.0)])), real(6.0));
    assert_eq!(
        eval_ok(&call("gcd", vec![num(12.0), num(18.0), num(30.0)])),
        real(6.0)
    );
    assert_eq!(
        eval_ok(&call("gcd", vec![num(-12.0), num(18.0)])),
        real(6.0)
    );
    assert_eq!(eval_ok(&call("gcd", vec![num(0.0), num(0.0)])), real(0.0));
    assert_eq!(
        eval_ok(&call(
            "gcd",
            vec![matrix_expr(
                2,
                2,
                vec![num(8.0), num(12.0), num(16.0), num(24.0)]
            )],
        )),
        real(4.0)
    );
    assert_eq!(eval_ok(&call("lcm", vec![num(4.0), num(6.0)])), real(12.0));
    assert_eq!(
        eval_ok(&call("lcm", vec![num(4.0), num(6.0), num(10.0)])),
        real(60.0)
    );
    assert_eq!(eval_ok(&call("lcm", vec![num(0.0), num(5.0)])), real(0.0));
    assert_eq!(
        eval_ok(&call("lcm", vec![vector_expr(vec![num(6.0), num(9.0)])],)),
        real(18.0)
    );
    assert!(matches!(
        eval(&call("gcd", vec![num(1.5), num(2.0)])),
        Err(ValueError::InvalidArgument(_))
    ));
    assert_eq!(
        eval(&call("gcd", vec![qty_expr(4.0, "m"), num(2.0)])),
        Err(ValueError::DimensionMismatch)
    );
    assert_eq!(
        eval(&call("gcd", vec![cplx_expr(1.0, 1.0), num(2.0)])),
        Err(ValueError::TypeMismatch {
            expected: "a real number",
            found: ValueKind::Number,
        })
    );
    assert!(matches!(
        eval(&call("lcm", vec![num(9_007_199_254_740_992.0), num(3.0)])),
        Err(ValueError::InvalidArgument(_))
    ));
    assert!(matches!(
        eval(&call("gcd", vec![])),
        Err(ValueError::WrongArity { .. })
    ));

    // Malformed public Matrix shapes reject cleanly through every builtin.
    let malformed = Value::Matrix(Matrix {
        rows: 2,
        cols: 2,
        data: vec![real(1.0)],
    });
    let bad = [
        call("tr", vec![ident("bad")]),
        call("det", vec![ident("bad")]),
        call("inverse", vec![ident("bad")]),
        call("rank", vec![ident("bad")]),
        call("rref", vec![ident("bad")]),
        call("norm1", vec![ident("bad")]),
        call("lu", vec![ident("bad")]),
        call("qr", vec![ident("bad")]),
        call("svd", vec![ident("bad")]),
        call("cholesky", vec![ident("bad")]),
    ];
    let mut env = Environment::new();
    env.define("bad", malformed);
    for expr in bad {
        let result = env.eval(&expr);
        assert!(result.is_err(), "{expr:?} should reject malformed matrix");
    }

    // Sentinel propagation through a new builtin.
    env.define("err", Value::Error(Box::new(ValueError::DivisionByZero)));
    env.define("undef", Value::Undefined);
    assert_eq!(
        env.eval(&call("det", vec![ident("err")])),
        Ok(Value::Error(Box::new(ValueError::DivisionByZero)))
    );
    assert_eq!(
        env.eval(&call("det", vec![ident("undef")])),
        Ok(Value::Undefined)
    );
}
