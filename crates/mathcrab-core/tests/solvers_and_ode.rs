//! WP-28 numerical solver, solve block, and ODE engine tests.

use std::f64::consts::PI;

use mathcrab_core::solvers::{self, OdeMethod, SolveBlockSpec, SolveConstraint, SolveGuess};
use mathcrab_core::{
    BinOp, DEFAULT_CTOL, Dimension, Environment, Expr, Number, Statement, Value, ValueError,
};

fn num(x: f64) -> Expr {
    Expr::Number(x)
}
fn id(name: &str) -> Expr {
    Expr::Ident(name.to_string())
}
fn call(name: &str, args: Vec<Expr>) -> Expr {
    Expr::Call {
        name: name.to_string(),
        args,
    }
}
fn bin(op: BinOp, lhs: Expr, rhs: Expr) -> Expr {
    Expr::Binary {
        op,
        lhs: Box::new(lhs),
        rhs: Box::new(rhs),
    }
}
fn vector(items: Vec<Expr>) -> Expr {
    Expr::Vector(items)
}
fn matrix(rows: usize, cols: usize, items: Vec<Expr>) -> Expr {
    Expr::Matrix {
        rows,
        cols,
        data: items,
    }
}
fn index(target: Expr, idx: f64) -> Expr {
    Expr::Index {
        target: Box::new(target),
        indices: vec![num(idx)],
    }
}
fn define_function(env: &mut Environment, name: &str, params: &[&str], body: Expr) {
    env.exec(&Statement::DefineFunction {
        name: name.to_string(),
        params: params.iter().map(|p| p.to_string()).collect(),
        body,
    })
    .unwrap();
}
fn real(value: &Value) -> f64 {
    match value {
        Value::Number(Number::Real(x)) => *x,
        other => panic!("expected real scalar, got {other:?}"),
    }
}
fn real_si_value(value: &Value) -> f64 {
    match value {
        Value::Number(Number::Real(x)) => *x,
        Value::Quantity(q) => match q.value {
            Number::Real(x) => x,
            other => panic!("expected real quantity, got {other:?}"),
        },
        other => panic!("expected scalar, got {other:?}"),
    }
}
fn complex_components(value: &Value) -> (f64, f64) {
    match value {
        Value::Number(n) => (n.re(), n.im()),
        Value::Quantity(q) => (q.value.re(), q.value.im()),
        other => panic!("expected complex scalar, got {other:?}"),
    }
}
fn vector_real(value: &Value) -> Vec<f64> {
    match value {
        Value::Vector(items) => items.iter().map(real).collect(),
        other => panic!("expected vector, got {other:?}"),
    }
}
fn assert_close(actual: f64, expected: f64, tol: f64, label: &str) {
    let scale = expected.abs().max(1.0);
    assert!(
        (actual - expected).abs() <= tol * scale,
        "{label}: actual={actual:.15e}, expected={expected:.15e}, tol={tol:.3e}"
    );
}
fn eval_real(env: &Environment, expr: Expr) -> f64 {
    real(&env.eval(&expr).unwrap())
}
fn f64_value(value: &[Value], idx: usize) -> Result<f64, ValueError> {
    match &value[idx] {
        Value::Number(Number::Real(x)) => Ok(*x),
        Value::Quantity(q) => match q.value {
            Number::Real(x) => Ok(x),
            _ => Err(ValueError::NonFiniteResult),
        },
        other => Err(ValueError::TypeMismatch {
            expected: "a real scalar",
            found: other.kind(),
        }),
    }
}
fn number_value(x: f64) -> Value {
    Value::Number(Number::real(x).unwrap())
}

#[test]
fn polyroots_finds_real_and_complex_roots_with_ordering_and_units() {
    let env = Environment::new();
    let roots = env
        .eval(&call(
            "polyroots",
            vec![vector(vec![num(-6.0), num(11.0), num(-6.0), num(1.0)])],
        ))
        .unwrap();
    let values = vector_real(&roots);
    assert_eq!(values.len(), 3);
    assert_close(values[0], 1.0, 1e-9, "root 1");
    assert_close(values[1], 2.0, 1e-9, "root 2");
    assert_close(values[2], 3.0, 1e-9, "root 3");

    // x^2 + 1 -> conjugate imaginary pair.
    let roots = env
        .eval(&call(
            "polyroots",
            vec![vector(vec![num(1.0), num(0.0), num(1.0)])],
        ))
        .unwrap();
    let Value::Vector(items) = roots else {
        panic!("expected vector");
    };
    assert_eq!(items.len(), 2);
    let pairs: Vec<(f64, f64)> = items.iter().map(complex_components).collect();
    assert!((pairs[0].0).abs() < 1e-9 && (pairs[1].0).abs() < 1e-9);
    assert!((pairs[0].1 + 1.0).abs() < 1e-9);
    assert!((pairs[1].1 - 1.0).abs() < 1e-9);

    // Quartic with real and imaginary roots: (x^2 + 1)(x^2 - 4).
    let roots = env
        .eval(&call(
            "polyroots",
            vec![vector(vec![
                num(-4.0),
                num(0.0),
                num(-3.0),
                num(0.0),
                num(1.0),
            ])],
        ))
        .unwrap();
    let Value::Vector(items) = roots else {
        panic!("expected vector");
    };
    let mut real_roots: Vec<(f64, f64)> = items.iter().map(complex_components).collect();
    real_roots.sort_by(|a, b| a.partial_cmp(b).unwrap());
    assert_close(real_roots[0].0, -2.0, 1e-8, "quartic -2");
    assert!(real_roots[0].1.abs() < 1e-8);
    assert!(real_roots[1].0.abs() < 1e-8 && (real_roots[1].1 + 1.0).abs() < 1e-8);
    assert!(real_roots[2].0.abs() < 1e-8 && (real_roots[2].1 - 1.0).abs() < 1e-8);
    assert_close(real_roots[3].0, 2.0, 1e-8, "quartic 2");
    assert!(real_roots[3].1.abs() < 1e-8);

    // Repeated root.
    let roots = env
        .eval(&call(
            "polyroots",
            vec![vector(vec![num(1.0), num(-2.0), num(1.0)])],
        ))
        .unwrap();
    let values = vector_real(&roots);
    assert_close(values[0], 1.0, 1e-6, "repeated root 1");
    assert_close(values[1], 1.0, 1e-6, "repeated root 2");

    // Dimensional geometric coefficients: x^2 - 4 m^2 -> roots +/- 2 m.
    let m2 = |c: f64| -> Expr { bin(BinOp::Mul, num(c), bin(BinOp::Pow, id("m"), num(2.0))) };
    let m1 = |c: f64| -> Expr { bin(BinOp::Mul, num(c), id("m")) };
    let roots = env
        .eval(&call(
            "polyroots",
            vec![vector(vec![m2(-4.0), m1(0.0), num(1.0)])],
        ))
        .unwrap();
    let Value::Vector(items) = roots else {
        panic!("expected vector of quantities");
    };
    assert!(items.iter().all(|item| matches!(
        item,
        Value::Quantity(q) if q.dim == Dimension::LENGTH
    )));
    let mut vals: Vec<f64> = items.iter().map(real_si_value).collect();
    vals.sort_by(|a, b| a.partial_cmp(b).unwrap());
    assert_close(vals[0], -2.0, 1e-9, "unit root -2");
    assert_close(vals[1], 2.0, 1e-9, "unit root 2");

    // Errors.
    assert!(
        env.eval(&call("polyroots", vec![vector(vec![num(1.0)])]))
            .is_err()
    );
    assert!(env.eval(&call("polyroots", vec![num(1.0)])).is_err());
}

#[test]
fn root_bracketed_guess_expression_and_units() {
    let mut env = Environment::new();
    define_function(
        &mut env,
        "f",
        &["x"],
        bin(BinOp::Sub, bin(BinOp::Pow, id("x"), num(2.0)), num(2.0)),
    );
    let expected = 2.0_f64.sqrt();
    assert_close(
        eval_real(&env, call("root", vec![id("f"), num(1.0)])),
        expected,
        1e-10,
        "root(f, 1)",
    );
    assert_close(
        eval_real(
            &env,
            call("root", vec![id("f"), num(1.0), num(0.0), num(2.0)]),
        ),
        expected,
        1e-10,
        "root(f, 1, 0, 2)",
    );
    assert_close(
        eval_real(
            &env,
            call("root", vec![id("f"), num(1.0), num(2.0), num(0.0)]),
        ),
        expected,
        1e-10,
        "root(f, 1, 2, 0)",
    );

    // Expression form using the current value of the unknown as guess.
    env.exec(&Statement::Define {
        name: "x".into(),
        expr: num(1.5),
    })
    .unwrap();
    let poly = bin(BinOp::Sub, bin(BinOp::Pow, id("x"), num(2.0)), num(2.0));
    assert_close(
        eval_real(&env, call("root", vec![poly.clone(), id("x")])),
        expected,
        1e-10,
        "root(expr, x)",
    );
    assert_close(
        eval_real(
            &env,
            call("root", vec![poly.clone(), id("x"), num(0.0), num(2.0)]),
        ),
        expected,
        1e-10,
        "root(expr, x, a, b)",
    );

    // A root near a trigonometric zero.
    define_function(&mut env, "s", &["x"], call("sin", vec![id("x")]));
    assert_close(
        eval_real(&env, call("root", vec![id("s"), num(3.0)])),
        PI,
        1e-10,
        "root(sin, 3)",
    );

    // Unit-preserving bracket: t^2 - 4 m^2 = 0 -> 2 m.
    define_function(
        &mut env,
        "g",
        &["t"],
        bin(
            BinOp::Sub,
            bin(BinOp::Pow, id("t"), num(2.0)),
            bin(BinOp::Mul, num(4.0), bin(BinOp::Pow, id("m"), num(2.0))),
        ),
    );
    let root = env
        .eval(&call(
            "root",
            vec![
                id("g"),
                bin(BinOp::Mul, num(1.0), id("m")),
                bin(BinOp::Mul, num(0.0), id("m")),
                bin(BinOp::Mul, num(3.0), id("m")),
            ],
        ))
        .unwrap();
    match root {
        Value::Quantity(q) => {
            assert_eq!(q.dim, Dimension::LENGTH);
            assert_close(q.value.re(), 2.0, 1e-10, "root with units");
        }
        other => panic!("expected length quantity, got {other:?}"),
    }

    // No bracket sign change and unbracketed non-root must terminate with errors.
    let err = env.eval(&call("root", vec![id("f"), num(1.0), num(2.0), num(3.0)]));
    assert!(matches!(err, Err(ValueError::InvalidArgument(_))));
    define_function(
        &mut env,
        "no_root",
        &["x"],
        bin(BinOp::Add, bin(BinOp::Pow, id("x"), num(2.0)), num(1.0)),
    );
    assert!(
        env.eval(&call("root", vec![id("no_root"), num(0.0)]))
            .is_err()
    );
}

fn solve_guess(name: &str, value: f64) -> SolveGuess {
    SolveGuess::new(name, number_value(value))
}

#[test]
fn solve_block_find_minerr_and_optimization() {
    let env = Environment::new();
    // Unique nonlinear system: xy = 6, x^2 + y^2 = 13 -> (3, 2) from guess (3.2, 1.8).
    let spec = SolveBlockSpec::find(
        vec![solve_guess("x", 3.2), solve_guess("y", 1.8)],
        vec![
            SolveConstraint::equal(|v| {
                let x = f64_value(v, 0)?;
                let y = f64_value(v, 1)?;
                Ok(number_value(x * y - 6.0))
            }),
            SolveConstraint::equal(|v| {
                let x = f64_value(v, 0)?;
                let y = f64_value(v, 1)?;
                Ok(number_value(x * x + y * y - 13.0))
            }),
        ],
    );
    let result = env.solve_block_result(&spec).unwrap();
    assert!(result.converged);
    assert!(result.constraint_violation < 1e-5);
    assert_close(real_si_value(&result.solution[0]), 3.0, 1e-5, "find x");
    assert_close(real_si_value(&result.solution[1]), 2.0, 1e-5, "find y");
    let value = env.solve_block(&spec).unwrap();
    let solution = vector_real(&value);
    assert_close(solution[0], 3.0, 1e-5, "find value x");
    assert_close(solution[1], 2.0, 1e-5, "find value y");

    // Damped Newton/LM for a larger nonlinear system (two-link geometry).
    let spec_geom = SolveBlockSpec::find(
        vec![solve_guess("x", 1.5), solve_guess("y", 1.5)],
        vec![
            SolveConstraint::equal(|v| {
                let x = f64_value(v, 0)?;
                let y = f64_value(v, 1)?;
                Ok(number_value(x * x + y * y - 5.0))
            }),
            SolveConstraint::equal(|v| {
                let x = f64_value(v, 0)?;
                let y = f64_value(v, 1)?;
                Ok(number_value(x - y * y + 1.0))
            }),
        ],
    );
    let geom = env.solve_block(&spec_geom).unwrap();
    let geom_vals = vector_real(&geom);
    assert!(geom_vals.iter().all(|v| v.is_finite()));
    let x = geom_vals[0];
    let y = geom_vals[1];
    assert!((x * x + y * y - 5.0).abs() < 1e-5);
    assert!((x - y * y + 1.0).abs() < 1e-5);

    // Least-squares Minerr for an inconsistent 3-equation, 2-unknown system.
    // x + 2y = 5, 2x + y = 5, x + y = 3 -> least squares x = y = 18/11.
    let spec_err = SolveBlockSpec::minerr(
        vec![solve_guess("x", 1.0), solve_guess("y", 1.0)],
        vec![
            SolveConstraint::equal(|v| {
                let x = f64_value(v, 0)?;
                let y = f64_value(v, 1)?;
                Ok(number_value(x + 2.0 * y - 5.0))
            }),
            SolveConstraint::equal(|v| {
                let x = f64_value(v, 0)?;
                let y = f64_value(v, 1)?;
                Ok(number_value(2.0 * x + y - 5.0))
            }),
            SolveConstraint::equal(|v| {
                let x = f64_value(v, 0)?;
                let y = f64_value(v, 1)?;
                Ok(number_value(x + y - 3.0))
            }),
        ],
    );
    let minerr = env.solve_block(&spec_err).unwrap();
    let minerr_vals = vector_real(&minerr);
    assert_close(minerr_vals[0], 18.0 / 11.0, 1e-5, "minerr x");
    assert_close(minerr_vals[1], 18.0 / 11.0, 1e-5, "minerr y");

    // Unconstrained Minimize and Maximize.
    let spec_min = SolveBlockSpec::minimize(
        |v| {
            let x = f64_value(v, 0)?;
            let y = f64_value(v, 1)?;
            Ok(number_value((x - 2.0).powi(2) + (y + 1.0).powi(2)))
        },
        vec![solve_guess("x", 0.0), solve_guess("y", 0.0)],
        Vec::new(),
    );
    let min_result = env.solve_block_result(&spec_min).unwrap();
    assert_close(real_si_value(&min_result.solution[0]), 2.0, 1e-4, "min x");
    assert_close(real_si_value(&min_result.solution[1]), -1.0, 1e-4, "min y");
    assert_close(
        real_si_value(min_result.objective.as_ref().unwrap()),
        0.0,
        1e-4,
        "min objective",
    );

    let spec_max = SolveBlockSpec::maximize(
        |v| {
            let x = f64_value(v, 0)?;
            let y = f64_value(v, 1)?;
            Ok(number_value(-((x - 1.0).powi(2) + (y - 2.0).powi(2))))
        },
        vec![solve_guess("x", 0.0), solve_guess("y", 0.0)],
        Vec::new(),
    );
    let max_result = env.solve_block_result(&spec_max).unwrap();
    assert_close(real_si_value(&max_result.solution[0]), 1.0, 1e-4, "max x");
    assert_close(real_si_value(&max_result.solution[1]), 2.0, 1e-4, "max y");

    // Constrained box optimization: minimize (x-2)^2 + (y+2)^2 with -1<=x<=1, -1<=y<=1.
    let box_constraints = || {
        vec![
            SolveConstraint::less_or_equal(|v| Ok(number_value(f64_value(v, 0)? - 1.0))),
            SolveConstraint::greater_or_equal(|v| Ok(number_value(f64_value(v, 0)? + 1.0))),
            SolveConstraint::less_or_equal(|v| Ok(number_value(f64_value(v, 1)? - 1.0))),
            SolveConstraint::greater_or_equal(|v| Ok(number_value(f64_value(v, 1)? + 1.0))),
        ]
    };
    let spec_box = SolveBlockSpec::minimize(
        |v| {
            let x = f64_value(v, 0)?;
            let y = f64_value(v, 1)?;
            Ok(number_value((x - 2.0).powi(2) + (y + 2.0).powi(2)))
        },
        vec![solve_guess("x", 0.0), solve_guess("y", 0.0)],
        box_constraints(),
    );
    let box_result = env.solve_block_result(&spec_box).unwrap();
    assert_close(
        real_si_value(&box_result.solution[0]),
        1.0,
        1e-3,
        "box min x",
    );
    assert_close(
        real_si_value(&box_result.solution[1]),
        -1.0,
        1e-3,
        "box min y",
    );
    assert!(box_result.constraint_violation <= 1e-3);

    let spec_max_box = SolveBlockSpec::maximize(
        |v| {
            let x = f64_value(v, 0)?;
            let y = f64_value(v, 1)?;
            Ok(number_value(-((x - 2.0).powi(2) + (y + 2.0).powi(2))))
        },
        vec![solve_guess("x", 0.0), solve_guess("y", 0.0)],
        box_constraints(),
    );
    let max_box_result = env.solve_block_result(&spec_max_box).unwrap();
    assert_close(
        real_si_value(&max_box_result.solution[0]),
        1.0,
        1e-3,
        "box max x",
    );
    assert_close(
        real_si_value(&max_box_result.solution[1]),
        -1.0,
        1e-3,
        "box max y",
    );

    // Infeasible Find must report non-convergence rather than hang.
    let infeasible = SolveBlockSpec::find(
        vec![solve_guess("x", 0.0)],
        vec![SolveConstraint::equal(|v| {
            let x = f64_value(v, 0)?;
            Ok(number_value(x * x + 1.0))
        })],
    );
    assert!(env.solve_block(&infeasible).is_err());
}

#[test]
fn solve_block_preserves_units_and_ctol_environment_setting() {
    let mut env = Environment::new();
    assert_eq!(env.ctol(), DEFAULT_CTOL);
    assert_eq!(env.eval(&id("CTOL")).map(|v| real(&v)).unwrap(), 1e-3);
    env.set_ctol(1e-7).unwrap();
    assert_close(eval_real(&env, id("CTOL")), 1e-7, 1e-12, "CTOL");
    assert!(env.set_ctol(0.0).is_err());
    assert!(env.set_ctol(2.0).is_err());
    env.exec(&Statement::Define {
        name: "CTOL".into(),
        expr: num(1e-5),
    })
    .unwrap();
    assert_close(env.ctol(), 1e-5, 1e-12, "CTOL define");
    assert!(
        env.exec(&Statement::Define {
            name: "CTOL".into(),
            expr: num(5.0),
        })
        .is_err()
    );

    // Guess in metres and residual in m^2: x^2 - 4 m^2 = 0 -> 2 m.
    let dim_len2 = Dimension::LENGTH.checked_mul(Dimension::LENGTH).unwrap();
    let spec = SolveBlockSpec::find(
        vec![SolveGuess::new(
            "x",
            Value::quantity(
                Number::real(1.0).unwrap(),
                Dimension::LENGTH,
                Some("m".into()),
            )
            .unwrap(),
        )],
        vec![SolveConstraint::equal(move |v| {
            let x = f64_value(v, 0)?;
            Value::quantity(Number::real(x * x - 4.0).unwrap(), dim_len2, None)
        })],
    );
    let result = env.solve_block_result(&spec).unwrap();
    assert!(result.converged);
    match &result.solution[0] {
        Value::Quantity(q) => {
            assert_eq!(q.dim, Dimension::LENGTH);
            assert_close(q.value.re(), 2.0, 1e-5, "unit solve block");
        }
        other => panic!("expected length quantity, got {other:?}"),
    }
}

fn harmonic_oscillator_expr() -> Expr {
    // D(x, y) := [y[1], -y[0]]
    vector(vec![
        index(id("y"), 1.0),
        Expr::Neg(Box::new(index(id("y"), 0.0))),
    ])
}

fn matrix_column(matrix_value: &Value, col: usize) -> Vec<f64> {
    let Value::Matrix(m) = matrix_value else {
        panic!("expected matrix, got {matrix_value:?}");
    };
    let mut out = Vec::with_capacity(m.rows);
    for row in 0..m.rows {
        out.push(real_si_value(&m.data[row * m.cols + col]));
    }
    out
}

#[test]
fn rkfixed_rkadapt_adams_harmonic_oscillator_matrix_layout() {
    let mut env = Environment::new();
    define_function(&mut env, "D", &["x", "y"], harmonic_oscillator_expr());
    let span = 2.0 * PI;
    for (name, tol) in [("rkfixed", 2e-4), ("rkadapt", 1e-5), ("adams", 2e-4)] {
        let result = env
            .eval(&call(
                name,
                vec![
                    vector(vec![num(1.0), num(0.0)]),
                    num(0.0),
                    num(span),
                    num(100.0),
                    id("D"),
                ],
            ))
            .unwrap();
        let Value::Matrix(m) = &result else {
            panic!("{name} should return a matrix");
        };
        assert_eq!(m.rows, 101, "{name} rows");
        assert_eq!(m.cols, 3, "{name} cols");
        let xs = matrix_column(&result, 0);
        let ys = matrix_column(&result, 1);
        let dys = matrix_column(&result, 2);
        assert_close(xs[0], 0.0, 1e-12, &format!("{name} x0"));
        assert_close(xs[100], span, 1e-12, &format!("{name} x1"));
        for idx in [0usize, 25, 50, 75, 100] {
            let x = xs[idx];
            assert_close(ys[idx], x.cos(), tol, &format!("{name} y({x})"));
            assert_close(dys[idx], -x.sin(), tol, &format!("{name} y'({x})"));
        }
    }

    // Scalar initial value produces a two-column matrix.
    define_function(&mut env, "Decay", &["x", "y"], Expr::Neg(Box::new(id("y"))));
    let result = env
        .eval(&call(
            "rkfixed",
            vec![num(1.0), num(0.0), num(1.0), num(10.0), id("Decay")],
        ))
        .unwrap();
    let Value::Matrix(m) = &result else {
        panic!("expected matrix");
    };
    assert_eq!((m.rows, m.cols), (11, 2));
    let ys = matrix_column(&result, 1);
    assert_close(ys[10], (-1.0_f64).exp(), 1e-4, "rkfixed scalar decay");

    // Odesolve returns a callable function with cubic interpolation.
    env.exec(&Statement::Define {
        name: "y".into(),
        expr: call(
            "Odesolve",
            vec![num(1.0), num(0.0), num(1.0), num(100.0), id("Decay")],
        ),
    })
    .unwrap();
    assert_close(
        eval_real(&env, call("y", vec![num(0.5)])),
        (-0.5_f64).exp(),
        1e-4,
        "Odesolve y(0.5)",
    );
    assert!(matches!(
        env.eval(&call("y", vec![num(1.5)])),
        Err(ValueError::InvalidArgument(_))
    ));
}

#[test]
fn stiff_radau_and_stiffb_solvers_handle_stiff_systems() {
    // Stiff linear equation: y' = -1000 (y - cos x) - sin x, y(0) = 1 -> y = cos x.
    let rhs = |x_val: Value, y_val: &[Value]| -> Result<Value, ValueError> {
        let x = real_si_value(&x_val);
        let y = y_val
            .first()
            .ok_or_else(|| ValueError::InvalidArgument("missing y".into()))?;
        let y = real_si_value(y);
        Ok(number_value(-1000.0 * (y - x.cos()) - x.sin()))
    };
    let y0 = number_value(1.0);
    let x0 = number_value(0.0);
    let x1 = number_value(1.0);
    let result = solvers::radau_value(&y0, &x0, &x1, 10, rhs, 1e-3).unwrap();
    let xs = matrix_column(&result, 0);
    let ys = matrix_column(&result, 1);
    for idx in 0..=10 {
        assert_close(ys[idx], xs[idx].cos(), 2e-4, "Radau stiff linear");
    }

    // Stiffb with an explicit Jacobian: J = [[0, 1], [-1, 0]] for oscillator.
    let mut env2 = Environment::new();
    define_function(&mut env2, "D", &["x", "y"], harmonic_oscillator_expr());
    define_function(
        &mut env2,
        "J",
        &["x", "y"],
        matrix(2, 2, vec![num(0.0), num(1.0), num(-1.0), num(0.0)]),
    );
    let result = env2
        .eval(&call(
            "Stiffb",
            vec![
                vector(vec![num(1.0), num(0.0)]),
                num(0.0),
                num(2.0),
                num(20.0),
                id("D"),
                id("J"),
            ],
        ))
        .unwrap();
    let ys = matrix_column(&result, 1);
    let xs = matrix_column(&result, 0);
    assert_close(ys[20], xs[20].cos(), 1e-4, "Stiffb oscillator");

    // Robertson stiff chemical kinetics over [0, 40]; mass is conserved.
    let y0 = Value::Vector(vec![
        number_value(1.0),
        number_value(0.0),
        number_value(0.0),
    ]);
    let result = solvers::radau_value(
        &y0,
        &number_value(0.0),
        &number_value(40.0),
        40,
        robertson_rhs,
        1e-3,
    )
    .unwrap();
    let Value::Matrix(m) = &result else {
        panic!("expected matrix");
    };
    assert_eq!((m.rows, m.cols), (41, 4));
    for row in 0..41 {
        let y1 = real_si_value(&m.data[row * 4 + 1]);
        let y2 = real_si_value(&m.data[row * 4 + 2]);
        let y3 = real_si_value(&m.data[row * 4 + 3]);
        assert!(
            (y1 + y2 + y3 - 1.0).abs() < 2e-4,
            "Robertson mass row {row}"
        );
        assert!(y1 >= -1e-6 && y2 >= -1e-9 && y3 >= -1e-6);
    }
    let last = 40 * 4;
    assert_close(
        real_si_value(&m.data[last + 1]),
        0.7158,
        2e-2,
        "Robertson y1(40)",
    );
    assert_close(
        real_si_value(&m.data[last + 3]),
        0.2841,
        2e-2,
        "Robertson y3(40)",
    );

    // Odesolve on the stiff Robertson system returns an interpolated callable.
    let function = solvers::odesolve_function(
        &y0,
        &number_value(0.0),
        &number_value(40.0),
        40,
        robertson_rhs,
        OdeMethod::Radau,
        1e-3,
    )
    .unwrap();
    let mut env_ode = Environment::new();
    env_ode.define("sol", function);
    let Value::Vector(values) = env_ode.eval(&call("sol", vec![num(20.0)])).unwrap() else {
        panic!("expected state vector from Odesolve callable");
    };
    assert_eq!(values.len(), 3);
    let mass: f64 = values.iter().map(real_si_value).sum();
    assert!((mass - 1.0).abs() < 2e-4, "Odesolve Robertson mass={mass}");
    assert!(values.iter().all(|v| real_si_value(v) >= -1e-6));

    // Van der Pol relaxation oscillator (mu = 100), stiff nonlinear two-state system.
    let vdp = |_x: Value, y: &[Value]| -> Result<Value, ValueError> {
        let y1 = f64_value(y, 0)?;
        let y2 = f64_value(y, 1)?;
        let dy1 = y2;
        let dy2 = 100.0 * (1.0 - y1 * y1) * y2 - y1;
        Ok(Value::Vector(vec![
            Value::Number(Number::real(dy1)?),
            Value::Number(Number::real(dy2)?),
        ]))
    };
    let vdp_result = solvers::radau_value(
        &Value::Vector(vec![number_value(2.0), number_value(0.0)]),
        &number_value(0.0),
        &number_value(20.0),
        20,
        vdp,
        1e-3,
    )
    .unwrap();
    let Value::Matrix(vdp_matrix) = &vdp_result else {
        panic!("expected matrix");
    };
    assert_eq!((vdp_matrix.rows, vdp_matrix.cols), (21, 3));
    for row in 0..21 {
        let y1 = real_si_value(&vdp_matrix.data[row * 3 + 1]);
        let y2 = real_si_value(&vdp_matrix.data[row * 3 + 2]);
        assert!(y1.is_finite() && y2.is_finite());
        assert!(y1.abs() <= 2.2 && y2.abs() <= 250.0);
    }
}

fn robertson_rhs(_x: Value, y: &[Value]) -> Result<Value, ValueError> {
    let y1 = f64_value(y, 0)?;
    let y2 = f64_value(y, 1)?;
    let y3 = f64_value(y, 2)?;
    let dy1 = -0.04 * y1 + 1.0e4 * y2 * y3;
    let dy2 = 0.04 * y1 - 1.0e4 * y2 * y3 - 3.0e7 * y2 * y2;
    let dy3 = 3.0e7 * y2 * y2;
    Ok(Value::Vector(vec![
        Value::Number(Number::real(dy1)?),
        Value::Number(Number::real(dy2)?),
        Value::Number(Number::real(dy3)?),
    ]))
}

#[test]
fn sbval_shooting_solves_bvp_and_ode_errors_are_reported() {
    let mut env = Environment::new();
    define_function(&mut env, "D", &["x", "y"], harmonic_oscillator_expr());
    define_function(&mut env, "L", &["x", "v"], vector(vec![num(0.0), id("v")]));
    define_function(
        &mut env,
        "S",
        &["x", "y"],
        bin(BinOp::Sub, index(id("y"), 0.0), num(1.0)),
    );
    // y'' + y = 0, y(0)=0, y(pi/2)=1 -> y'(0) = 1.
    let result = env
        .eval(&call(
            "sbval",
            vec![
                vector(vec![num(1.2)]),
                num(0.0),
                num(PI / 2.0),
                id("D"),
                id("L"),
                id("S"),
            ],
        ))
        .unwrap();
    let values = vector_real(&result);
    assert_eq!(values.len(), 1);
    assert_close(values[0], 1.0, 1e-4, "sbval initial slope");

    // Odesolve with explicit method and units.
    define_function(&mut env, "Decay", &["x", "y"], Expr::Neg(Box::new(id("y"))));
    env.exec(&Statement::Define {
        name: "z".into(),
        expr: call(
            "Odesolve",
            vec![
                num(1.0),
                num(0.0),
                num(1.0),
                num(50.0),
                id("Decay"),
                Expr::String("rkadapt".into()),
            ],
        ),
    })
    .unwrap();
    assert_close(
        eval_real(&env, call("z", vec![num(0.25)])),
        (-0.25_f64).exp(),
        1e-5,
        "Odesolve rkadapt",
    );

    // Unit-aware ODE: y' = -1 m/s, y(0 s) = 2 m -> y(1 s) = 1 m.
    define_function(
        &mut env,
        "ConstRhs",
        &["t", "y"],
        Expr::Neg(Box::new(bin(BinOp::Div, id("m"), id("s")))),
    );
    let y0_m = bin(BinOp::Mul, num(2.0), id("m"));
    let t0_s = bin(BinOp::Mul, num(0.0), id("s"));
    let t1_s = bin(BinOp::Mul, num(1.0), id("s"));
    let result = env
        .eval(&call(
            "rkfixed",
            vec![
                y0_m.clone(),
                t0_s.clone(),
                t1_s.clone(),
                num(4.0),
                id("ConstRhs"),
            ],
        ))
        .unwrap();
    let Value::Matrix(m) = &result else {
        panic!("expected matrix");
    };
    assert_eq!((m.rows, m.cols), (5, 2));
    match &m.data[4 * 2 + 1] {
        Value::Quantity(q) => {
            assert_eq!(q.dim, Dimension::LENGTH);
            assert_close(q.value.re(), 1.0, 1e-9, "unit ODE y(1 s)");
        }
        other => panic!("expected length quantity, got {other:?}"),
    }

    // Error diagnostics for invalid ODE arguments.
    assert!(
        env.eval(&call(
            "rkfixed",
            vec![num(1.0), num(0.0), num(0.0), num(4.0), id("Decay")],
        ))
        .is_err()
    );
    assert!(
        env.eval(&call(
            "rkfixed",
            vec![num(1.0), num(0.0), num(1.0), num(0.0), id("Decay")],
        ))
        .is_err()
    );
    assert!(
        env.eval(&call(
            "Odesolve",
            vec![num(1.0), num(0.0), num(1.0), num(10.0), id("missing")],
        ))
        .is_err()
    );
}

#[test]
fn solve_block_equality_constraints_circuit_and_tol_settings() {
    let env = Environment::new();

    // Nonlinear equality-constrained minimization: nearest point of the unit
    // circle to (2, 2) is (1/sqrt(2), 1/sqrt(2)).
    let spec_eq = SolveBlockSpec::minimize(
        |v| {
            let x = f64_value(v, 0)?;
            let y = f64_value(v, 1)?;
            Ok(number_value((x - 2.0).powi(2) + (y - 2.0).powi(2)))
        },
        vec![solve_guess("x", 0.2), solve_guess("y", 0.3)],
        vec![SolveConstraint::equal(|v| {
            let x = f64_value(v, 0)?;
            let y = f64_value(v, 1)?;
            Ok(number_value(x * x + y * y - 1.0))
        })],
    );
    let eq = env.solve_block_result(&spec_eq).unwrap();
    let expected = std::f64::consts::FRAC_1_SQRT_2;
    assert_close(
        real_si_value(&eq.solution[0]),
        expected,
        5e-3,
        "equality min x",
    );
    assert_close(
        real_si_value(&eq.solution[1]),
        expected,
        5e-3,
        "equality min y",
    );
    assert!(
        eq.constraint_violation <= 1e-5,
        "violation={}",
        eq.constraint_violation
    );

    // Equality + inequality constrained maximization: maximize x*y subject to
    // x + y = 1, x >= 0, y >= 0 -> (1/2, 1/2), objective 1/4.
    let spec_mixed = SolveBlockSpec::maximize(
        |v| {
            let x = f64_value(v, 0)?;
            let y = f64_value(v, 1)?;
            Ok(number_value(x * y))
        },
        vec![solve_guess("x", 0.2), solve_guess("y", 0.7)],
        vec![
            SolveConstraint::equal(|v| {
                let x = f64_value(v, 0)?;
                let y = f64_value(v, 1)?;
                Ok(number_value(x + y - 1.0))
            }),
            SolveConstraint::greater_or_equal(|v| {
                let x = f64_value(v, 0)?;
                Ok(number_value(x))
            }),
            SolveConstraint::greater_or_equal(|v| {
                let y = f64_value(v, 1)?;
                Ok(number_value(y))
            }),
        ],
    );
    let mixed = env.solve_block_result(&spec_mixed).unwrap();
    assert_close(real_si_value(&mixed.solution[0]), 0.5, 5e-3, "mixed max x");
    assert_close(real_si_value(&mixed.solution[1]), 0.5, 5e-3, "mixed max y");
    assert_close(
        real_si_value(mixed.objective.as_ref().unwrap()),
        0.25,
        5e-3,
        "mixed max objective",
    );

    // Nonlinear circuit node equations via Find:
    // (v1 - 5) + (v1 - v2)/2 + 0.1*v1^3 = 0
    // (v2 - v1)/2 + v2 + 0.1*v2^3 = 0
    let spec_circuit = SolveBlockSpec::find(
        vec![solve_guess("v1", 1.0), solve_guess("v2", 1.0)],
        vec![
            SolveConstraint::equal(|v| {
                let v1 = f64_value(v, 0)?;
                let v2 = f64_value(v, 1)?;
                Ok(number_value(
                    (v1 - 5.0) + (v1 - v2) / 2.0 + 0.1 * v1.powi(3),
                ))
            }),
            SolveConstraint::equal(|v| {
                let v1 = f64_value(v, 0)?;
                let v2 = f64_value(v, 1)?;
                Ok(number_value((v2 - v1) / 2.0 + v2 + 0.1 * v2.powi(3)))
            }),
        ],
    );
    let circuit = env.solve_block_result(&spec_circuit).unwrap();
    let v1 = real_si_value(&circuit.solution[0]);
    let v2 = real_si_value(&circuit.solution[1]);
    assert!(circuit.converged);
    assert!(circuit.constraint_violation < 1e-5);
    assert!((v1 - 5.0) + (v1 - v2) / 2.0 + 0.1 * v1.powi(3) < 1e-4);
    assert!((v2 - v1) / 2.0 + v2 + 0.1 * v2.powi(3) < 1e-4);
    assert!(
        v1 > v2 && v2 > 0.0,
        "unexpected circuit solution {v1}, {v2}"
    );

    // Tight CTOL reduces the accepted constraint violation for Find.
    let mut tight = Environment::new();
    tight.set_ctol(1e-7).unwrap();
    let spec_tight = SolveBlockSpec::find(
        vec![solve_guess("x", 1.2)],
        vec![SolveConstraint::equal(|v| {
            let x = f64_value(v, 0)?;
            Ok(number_value(x * x - 2.0))
        })],
    );
    let tight_result = tight.solve_block_result(&spec_tight).unwrap();
    assert_close(
        real_si_value(&tight_result.solution[0]),
        2.0_f64.sqrt(),
        1e-5,
        "tight ctol root",
    );
    assert!(tight_result.constraint_violation <= 1e-7);

    // Dimensioned objective in Minimize preserves guess/solution units.
    let area_dim = Dimension::LENGTH.checked_mul(Dimension::LENGTH).unwrap();
    let gauge_m = Value::quantity(
        Number::real(0.5).unwrap(),
        Dimension::LENGTH,
        Some("m".into()),
    )
    .unwrap();
    let spec_units = SolveBlockSpec::minimize(
        move |v| {
            let x = f64_value(v, 0)?;
            Value::quantity(Number::real((x - 2.0).powi(2)).unwrap(), area_dim, None)
        },
        vec![SolveGuess::new("x", gauge_m)],
        Vec::new(),
    );
    let unit_result = env.solve_block_result(&spec_units).unwrap();
    match &unit_result.solution[0] {
        Value::Quantity(q) => {
            assert_eq!(q.dim, Dimension::LENGTH);
            assert_close(q.value.re(), 2.0, 1e-4, "unit minimize x");
        }
        other => panic!("expected length quantity, got {other:?}"),
    }
    match unit_result.objective.as_ref().unwrap() {
        Value::Quantity(q) => {
            assert_eq!(q.dim, area_dim);
            assert_close(q.value.re(), 0.0, 1e-7, "unit minimize objective");
        }
        other => panic!("expected area quantity, got {other:?}"),
    }
}

#[test]
fn root_tol_bracket_variable_forms_and_builtin_functions() {
    let mut env = Environment::new();
    define_function(
        &mut env,
        "f",
        &["x"],
        bin(BinOp::Sub, bin(BinOp::Pow, id("x"), num(2.0)), num(2.0)),
    );
    let expected = 2.0_f64.sqrt();

    // Function value with an unbound variable name and bracket.
    assert_close(
        eval_real(
            &env,
            call("root", vec![id("f"), id("x"), num(0.0), num(2.0)]),
        ),
        expected,
        1e-10,
        "root(f, x, 0, 2) with unbound x",
    );

    // Expression form with unbound variable name and bracket.
    let poly = bin(BinOp::Sub, bin(BinOp::Pow, id("x"), num(2.0)), num(2.0));
    assert_close(
        eval_real(
            &env,
            call("root", vec![poly.clone(), id("x"), num(0.0), num(2.0)]),
        ),
        expected,
        1e-10,
        "root(expr, x, 0, 2) with unbound x",
    );

    // Bare builtin function names are accepted.
    assert_close(
        eval_real(&env, call("root", vec![id("sin"), num(3.0)])),
        PI,
        1e-10,
        "root(sin, 3)",
    );
    assert_close(
        eval_real(
            &env,
            call("root", vec![id("sin"), id("x"), num(2.0), num(4.0)]),
        ),
        PI,
        1e-10,
        "root(sin, x, 2, 4)",
    );

    // Zero guess still finds a root via the safeguarded fallbacks.
    let zero_guess = eval_real(&env, call("root", vec![id("f"), num(0.0)]));
    assert_close(zero_guess.abs(), expected, 1e-9, "root(f, 0) magnitude");

    // Lowering TOL tightens the returned root.
    env.set_tol(1e-9).unwrap();
    let tight = eval_real(&env, call("root", vec![id("f"), num(1.0)]));
    assert_close(tight, expected, 1e-10, "root with tight TOL");
    assert!((tight * tight - 2.0).abs() <= 1e-10);

    // Bare unknown function name reports a function error, not a hang.
    assert!(
        env.eval(&call("root", vec![id("not_a_function"), num(1.0)]))
            .is_err()
    );
}

#[test]
fn polyroots_leading_zeros_degree_one_and_repeated_complex_pairs() {
    let env = Environment::new();

    // Padded leading zero coefficients are trimmed: x - 2.
    let roots = env
        .eval(&call(
            "polyroots",
            vec![vector(vec![num(-2.0), num(1.0), num(0.0), num(0.0)])],
        ))
        .unwrap();
    let values = vector_real(&roots);
    assert_eq!(values.len(), 1);
    assert_close(values[0], 2.0, 1e-10, "trimmed linear root");

    // Degree-one polynomial 3 - 0.5 x = 0 -> x = 6.
    let roots = env
        .eval(&call("polyroots", vec![vector(vec![num(3.0), num(-0.5)])]))
        .unwrap();
    let values = vector_real(&roots);
    assert_eq!(values.len(), 1);
    assert_close(values[0], 6.0, 1e-10, "linear root");

    // x^3 = 0 -> three zero roots.
    let roots = env
        .eval(&call(
            "polyroots",
            vec![vector(vec![num(0.0), num(0.0), num(0.0), num(1.0)])],
        ))
        .unwrap();
    let values = vector_real(&roots);
    assert_eq!(values.len(), 3);
    assert!(values.iter().all(|v| v.abs() < 1e-4), "roots={values:?}");

    // (x^2 + 1)^2 = x^4 + 2 x^2 + 1 -> two conjugate pairs of +/- i.
    let roots = env
        .eval(&call(
            "polyroots",
            vec![vector(vec![
                num(1.0),
                num(0.0),
                num(2.0),
                num(0.0),
                num(1.0),
            ])],
        ))
        .unwrap();
    let Value::Vector(items) = roots else {
        panic!("expected vector");
    };
    assert_eq!(items.len(), 4);
    let mut pairs: Vec<(f64, f64)> = items.iter().map(complex_components).collect();
    pairs.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let mut positive = 0usize;
    let mut negative = 0usize;
    for (re, im) in &pairs {
        assert!(re.abs() < 1e-5, "unexpected real part {re} in {pairs:?}");
        if (*im - 1.0).abs() < 1e-5 {
            positive += 1;
        } else if (*im + 1.0).abs() < 1e-5 {
            negative += 1;
        } else {
            panic!("unexpected repeated complex root ({re}, {im}) in {pairs:?}");
        }
    }
    assert_eq!((positive, negative), (2, 2), "pairs={pairs:?}");

    // Column matrix coefficient input is accepted.
    let roots = env
        .eval(&call(
            "polyroots",
            vec![matrix(
                4,
                1,
                vec![num(-6.0), num(11.0), num(-6.0), num(1.0)],
            )],
        ))
        .unwrap();
    let values = vector_real(&roots);
    assert_eq!(values.len(), 3);
    assert_close(values[0], 1.0, 1e-8, "matrix coeff root 1");
    assert_close(values[1], 2.0, 1e-8, "matrix coeff root 2");
    assert_close(values[2], 3.0, 1e-8, "matrix coeff root 3");

    // All-zero coefficient vector has no defined degree.
    assert!(
        env.eval(&call("polyroots", vec![vector(vec![num(0.0), num(0.0)])],))
            .is_err()
    );
}

#[test]
fn ode_backwards_odesolve_units_stiffb_fallback_and_iteration_caps() {
    let mut env = Environment::new();
    define_function(&mut env, "D", &["x", "y"], harmonic_oscillator_expr());

    // Backwards integration over [-1, 0] gives y(-1) = cos(1), y'(-1) = sin(1).
    let result = env
        .eval(&call(
            "rkfixed",
            vec![
                vector(vec![num(1.0), num(0.0)]),
                num(0.0),
                num(-1.0),
                num(10.0),
                id("D"),
            ],
        ))
        .unwrap();
    let xs = matrix_column(&result, 0);
    let ys = matrix_column(&result, 1);
    let dys = matrix_column(&result, 2);
    assert_close(xs[0], 0.0, 1e-12, "backward x0");
    assert_close(xs[10], -1.0, 1e-12, "backward x1");
    assert_close(ys[10], 1.0_f64.cos(), 1e-4, "backward y(-1)");
    assert_close(dys[10], 1.0_f64.sin(), 1e-4, "backward y'(-1)");

    for name in ["Rkadapt", "Radau"] {
        let result = env
            .eval(&call(
                name,
                vec![
                    vector(vec![num(1.0), num(0.0)]),
                    num(0.0),
                    num(-1.0),
                    num(10.0),
                    id("D"),
                ],
            ))
            .unwrap();
        let xs = matrix_column(&result, 0);
        let ys = matrix_column(&result, 1);
        assert_close(xs[10], -1.0, 1e-12, &format!("{name} backward x1"));
        assert_close(
            ys[10],
            1.0_f64.cos(),
            1e-4,
            &format!("{name} backward y(-1)"),
        );
    }

    // Stiffb without an explicit Jacobian falls back to finite differences.
    let result = env
        .eval(&call(
            "Stiffb",
            vec![
                vector(vec![num(1.0), num(0.0)]),
                num(0.0),
                num(2.0),
                num(20.0),
                id("D"),
            ],
        ))
        .unwrap();
    let xs = matrix_column(&result, 0);
    let ys = matrix_column(&result, 1);
    assert_close(ys[20], 2.0_f64.cos(), 1e-4, "Stiffb fallback y(2)");
    assert_close(xs[20], 2.0, 1e-12, "Stiffb fallback x1");

    // Odesolve vector callable returns the full state vector.
    env.exec(&Statement::Define {
        name: "osc".into(),
        expr: call(
            "Odesolve",
            vec![
                vector(vec![num(1.0), num(0.0)]),
                num(0.0),
                num(2.0 * PI),
                num(100.0),
                id("D"),
            ],
        ),
    })
    .unwrap();
    let Value::Vector(state) = env.eval(&call("osc", vec![num(PI / 2.0)])).unwrap() else {
        panic!("expected state vector");
    };
    assert_eq!(state.len(), 2);
    assert_close(real_si_value(&state[0]), 0.0, 1e-4, "Odesolve osc y");
    assert_close(real_si_value(&state[1]), -1.0, 1e-4, "Odesolve osc y'");

    // Odesolve preserves units through both integration and interpolation.
    define_function(
        &mut env,
        "ConstRhs",
        &["t", "y"],
        Expr::Neg(Box::new(bin(BinOp::Div, id("m"), id("s")))),
    );
    let y0_m = bin(BinOp::Mul, num(2.0), id("m"));
    let t0_s = bin(BinOp::Mul, num(0.0), id("s"));
    let t1_s = bin(BinOp::Mul, num(1.0), id("s"));
    env.exec(&Statement::Define {
        name: "ramp".into(),
        expr: call(
            "Odesolve",
            vec![y0_m, t0_s, t1_s, num(10.0), id("ConstRhs")],
        ),
    })
    .unwrap();
    let half_s = bin(BinOp::Mul, num(0.5), id("s"));
    match env.eval(&call("ramp", vec![half_s])).unwrap() {
        Value::Quantity(q) => {
            assert_eq!(q.dim, Dimension::LENGTH);
            assert_close(q.value.re(), 1.5, 1e-9, "Odesolve unit y(0.5 s)");
        }
        other => panic!("expected length quantity, got {other:?}"),
    }

    // Deterministic step cap rejects excessive requested steps immediately.
    assert!(
        env.eval(&call(
            "rkfixed",
            vec![num(1.0), num(0.0), num(1.0), num(100_001.0), id("D"),],
        ))
        .is_err()
    );
}
