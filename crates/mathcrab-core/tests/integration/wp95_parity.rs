//! Regressions for WP-95 Mathcad evaluator compatibility batch 2.

use mathcrab_core::{
    BinOp, CompareOp, Dimension, Environment, Expr, Number, ProgramStep, Statement, Value,
    ValueError, lookup_unit,
};

fn num(value: f64) -> Expr {
    Expr::Number(value)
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

fn index(name: &str, indices: Vec<Expr>) -> Expr {
    Expr::Index {
        target: Box::new(ident(name)),
        indices,
    }
}

fn real_vector(values: impl IntoIterator<Item = f64>) -> Expr {
    Expr::Vector(values.into_iter().map(num).collect())
}

fn real(value: f64) -> Value {
    Value::Number(Number::real(value).unwrap())
}

fn quantity(value: f64, dim: Dimension, display: &str) -> Value {
    Value::quantity(Number::real(value).unwrap(), dim, Some(display.into())).unwrap()
}

fn eval(env: &Environment, expr: &Expr) -> Result<Value, ValueError> {
    env.eval(expr)
}

fn define(env: &mut Environment, name: &str, expr: Expr) {
    env.exec(&Statement::Define {
        name: name.into(),
        expr,
    })
    .unwrap();
}

#[test]
fn boolean_comparison_results_are_numeric_zero_or_one() {
    let env = Environment::new();
    // `(x > 0) * y` and summation over boolean indicators.
    assert_eq!(
        eval(
            &env,
            &binary(
                BinOp::Mul,
                compare(CompareOp::Gt, num(2.0), num(0.0)),
                num(7.0)
            )
        ),
        Ok(real(7.0))
    );
    assert_eq!(
        eval(
            &env,
            &binary(
                BinOp::Mul,
                compare(CompareOp::Lt, num(2.0), num(0.0)),
                num(7.0)
            )
        ),
        Ok(real(0.0))
    );
    // Chained inequalities compare each adjacent pair.
    assert_eq!(
        eval(
            &env,
            &compare(
                CompareOp::Lt,
                compare(CompareOp::Le, num(1.0), num(2.0)),
                num(3.0)
            )
        ),
        Ok(Value::Bool(true))
    );
    assert_eq!(
        eval(
            &env,
            &compare(
                CompareOp::Lt,
                compare(CompareOp::Le, num(1.0), num(4.0)),
                num(3.0)
            )
        ),
        Ok(Value::Bool(false))
    );
    assert_eq!(
        eval(
            &env,
            &compare(
                CompareOp::Lt,
                compare(CompareOp::Le, num(3.0), num(2.0)),
                num(3.0)
            )
        ),
        Ok(Value::Bool(false))
    );
    // Nested comparisons of booleans still coerce to 0/1.
    assert_eq!(
        eval(
            &env,
            &compare(
                CompareOp::Gt,
                compare(CompareOp::Le, num(1.0), num(2.0)),
                compare(CompareOp::Le, num(2.0), num(2.0)),
            )
        ),
        Ok(Value::Bool(false))
    );
    assert_eq!(
        eval(
            &env,
            &compare(
                CompareOp::Gt,
                compare(CompareOp::Le, num(1.0), num(2.0)),
                compare(CompareOp::Gt, num(2.0), num(2.0)),
            )
        ),
        Ok(Value::Bool(true))
    );
    assert_eq!(
        eval(
            &env,
            &call(
                "sum",
                vec![Expr::Vector(vec![
                    compare(CompareOp::Gt, num(2.0), num(0.0)),
                    compare(CompareOp::Gt, num(0.0), num(2.0)),
                ])]
            )
        ),
        Ok(real(1.0))
    );
}

#[test]
fn array_element_zero_adopts_the_array_dimension() {
    let mut env = Environment::new();
    define(
        &mut env,
        "P",
        binary(BinOp::Mul, real_vector([2.0, 1.0, 3.0]), ident("cm")),
    );
    env.exec(&Statement::DefineElements {
        target: index("P", vec![num(1.0)]),
        expr: num(0.0),
    })
    .unwrap();
    let Some(Value::Vector(items)) = env.get("P") else {
        panic!("expected P vector");
    };
    assert_eq!(items[1], quantity(0.0, Dimension::LENGTH, "cm"));
}

#[test]
fn nested_program_element_assignment_updates_enclosing_array() {
    let env = Environment::new();
    let script = Expr::Program(vec![
        ProgramStep::LocalAssign {
            target: ident("D"),
            expr: Expr::Matrix {
                rows: 1,
                cols: 1,
                data: vec![num(1.0)],
            },
        },
        ProgramStep::Expr(Expr::Program(vec![ProgramStep::LocalAssign {
            target: index("D", vec![num(0.0), num(1.0)]),
            expr: num(5.0),
        }])),
        ProgramStep::Expr(ident("D")),
    ]);
    assert_eq!(
        eval(&env, &script),
        Ok(Value::matrix(1, 2, vec![real(1.0), real(5.0)]).unwrap())
    );
}

#[test]
fn range_indexed_definition_reads_unfilled_elements_as_zero() {
    let mut env = Environment::new();
    env.exec(&Statement::DefineElements {
        target: index("a", vec![num(0.0)]),
        expr: num(1.0),
    })
    .unwrap();
    env.exec(&Statement::DefineElements {
        target: index("b", vec![num(0.0)]),
        expr: num(2.0),
    })
    .unwrap();
    define(
        &mut env,
        "n",
        Expr::Range {
            start: Box::new(num(0.0)),
            next: None,
            end: Box::new(num(2.0)),
        },
    );
    env.exec(&Statement::DefineElements {
        target: index("a", vec![binary(BinOp::Add, ident("n"), num(1.0))]),
        expr: binary(
            BinOp::Sub,
            binary(BinOp::Sub, num(1.0), index("b", vec![ident("n")])),
            call("abs", vec![index("a", vec![ident("n")])]),
        ),
    })
    .unwrap();
    // a[0] = 1, a[1] = (1-2)-1 = -2, a[2] = 1-|a[1]| = -1, a[3] = 1-|a[2]| = 0.
    assert_eq!(
        eval(&env, &ident("a")),
        Ok(Value::Vector(vec![
            real(1.0),
            real(-2.0),
            real(-1.0),
            real(0.0)
        ]))
    );
}

#[test]
fn splines_and_interpolation_keep_units() {
    let mut env = Environment::new();
    define(&mut env, "vx", real_vector([0.0, 0.2, 0.4, 0.6]));
    let y = vec![
        quantity(0.0, Dimension::LENGTH, "cm"),
        quantity(1.0, Dimension::LENGTH, "cm"),
        quantity(2.0, Dimension::LENGTH, "cm"),
        quantity(3.0, Dimension::LENGTH, "cm"),
    ];
    env.define("vy", Value::vector(y).unwrap());
    define(
        &mut env,
        "s",
        call("lspline", vec![ident("vx"), ident("vy")]),
    );
    assert!(matches!(eval(&env, &ident("s")).unwrap(), Value::Vector(_)));
    let value = eval(
        &env,
        &call(
            "interp",
            vec![ident("s"), ident("vx"), ident("vy"), num(0.3)],
        ),
    )
    .unwrap();
    let Value::Quantity(q) = value else {
        panic!("expected quantity, got {value:?}");
    };
    assert_eq!(q.dim, Dimension::LENGTH);
    assert_eq!(q.display.as_deref(), Some("cm"));
    assert!((q.value.re() - 1.5).abs() < 1e-9, "{:?}", q.value);
    // linterp also carries the dependent dimension.
    let linear = eval(
        &env,
        &call("linterp", vec![ident("vx"), ident("vy"), num(0.3)]),
    )
    .unwrap();
    let Value::Quantity(q) = linear else {
        panic!("expected quantity, got {linear:?}");
    };
    assert_eq!(q.dim, Dimension::LENGTH);
    assert!((q.value.re() - 1.5).abs() < 1e-9, "{:?}", q.value);
}

#[test]
fn logspace_returns_a_dimensionless_grid_that_can_be_scaled_again() {
    let mut env = Environment::new();
    define(
        &mut env,
        "fmin",
        binary(BinOp::Mul, num(200.0), ident("Hz")),
    );
    define(
        &mut env,
        "fmax",
        binary(BinOp::Mul, num(40.0), ident("kHz")),
    );
    let grid = eval(
        &env,
        &call("logspace", vec![ident("fmin"), ident("fmax"), num(3.0)]),
    )
    .unwrap();
    let Value::Vector(items) = &grid else {
        panic!("expected vector");
    };
    assert_eq!(items[0], real(200.0));
    assert_eq!(items[2], real(40000.0));
    let Value::Number(Number::Real(mid)) = items[1] else {
        panic!("expected real middle point");
    };
    assert!((mid - (200.0 * 40000.0_f64).sqrt()).abs() < 1e-9, "{mid}");
    let hz = eval(&env, &ident("Hz")).unwrap();
    let scaled = grid.checked_mul(&hz).unwrap();
    let Value::Vector(items) = scaled else {
        panic!("expected vector");
    };
    let hz_dim = lookup_unit("Hz").unwrap().dim;
    assert_eq!(items[0], quantity(200.0, hz_dim, "Hz"));
}

#[test]
fn multivariate_regress_matches_the_plane_descriptor_layout() {
    let mut env = Environment::new();
    let points = [
        (0.0, 0.0),
        (1.0, 0.0),
        (2.0, 0.0),
        (0.0, 1.0),
        (1.0, 1.0),
        (2.0, 1.0),
    ];
    let mut x = Vec::new();
    let mut y = Vec::new();
    let mut z = Vec::new();
    for (px, py) in points {
        x.push(num(px));
        y.push(num(py));
        z.push(real(2.0 + 3.0 * px - 4.0 * py));
    }
    let mut xy_data = Vec::new();
    for (px, py) in x.into_iter().zip(y) {
        xy_data.push(px);
        xy_data.push(py);
    }
    let xy = Expr::Matrix {
        rows: points.len(),
        cols: 2,
        data: xy_data,
    };
    define(&mut env, "XY", xy);
    env.define("z", Value::vector(z).unwrap());
    let descriptor = eval(
        &env,
        &call("regress", vec![ident("XY"), ident("z"), num(1.0)]),
    )
    .unwrap();
    let Value::Vector(coeffs) = descriptor else {
        panic!("expected descriptor");
    };
    let values: Vec<f64> = coeffs
        .iter()
        .map(|v| match v {
            Value::Number(Number::Real(x)) => *x,
            other => panic!("expected real, got {other:?}"),
        })
        .collect();
    assert_eq!(values.len(), 6);
    assert_eq!(&values[..3], &[3.0, 3.0, 1.0]);
    assert!((values[3] - 3.0).abs() < 1e-9);
    assert!((values[4] + 4.0).abs() < 1e-9);
    assert!((values[5] - 2.0).abs() < 1e-9);
}

#[test]
fn multivariate_grid_cspline_interpolates_through_interp() {
    let mut env = Environment::new();
    let axis = [0.0, 1.0, 2.0, 3.0];
    let mut mxy = Vec::new();
    for &v in &axis {
        mxy.push(num(v));
        mxy.push(num(v));
    }
    let mut mz = Vec::new();
    for &x in &axis {
        for &y in &axis {
            mz.push(num(1.0 + 2.0 * x + 3.0 * y));
        }
    }
    define(
        &mut env,
        "Mxy",
        Expr::Matrix {
            rows: axis.len(),
            cols: 2,
            data: mxy,
        },
    );
    define(
        &mut env,
        "Mz",
        Expr::Matrix {
            rows: axis.len(),
            cols: axis.len(),
            data: mz,
        },
    );
    define(
        &mut env,
        "Ms",
        call("cspline", vec![ident("Mxy"), ident("Mz")]),
    );
    let query = Expr::Matrix {
        rows: 2,
        cols: 1,
        data: vec![num(1.5), num(2.25)],
    };
    let value = eval(
        &env,
        &call(
            "interp",
            vec![ident("Ms"), ident("Mxy"), ident("Mz"), query],
        ),
    )
    .unwrap();
    let Value::Number(Number::Real(v)) = value else {
        panic!("expected real, got {value:?}");
    };
    let expected = 1.0 + 2.0 * 1.5 + 3.0 * 2.25;
    assert!((v - expected).abs() < 1e-8, "{v} != {expected}");
}
