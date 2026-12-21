//! Conformance and accuracy tests for WP-24 numeric calculus operators
//! (`Derivative`, `PartialDerivative`, `Integral`, `Summation`, `Product`,
//! `Gradient`, `Limit`, `TOL`, and callable calculus builtins).

use std::f64::consts::PI;

use mathcrab_core::{
    BinOp, CompareOp, DEFAULT_TOL, Dimension, Environment, Expr, IntegralAlgorithm,
    IterationBounds, LimitDirection, Number, Statement, Value, ValueError,
};

fn num(x: f64) -> Expr {
    Expr::Number(x)
}

fn id(name: &str) -> Expr {
    Expr::Ident(name.to_string())
}

fn bin(op: BinOp, lhs: Expr, rhs: Expr) -> Expr {
    Expr::Binary {
        op,
        lhs: Box::new(lhs),
        rhs: Box::new(rhs),
    }
}

fn call(name: &str, args: Vec<Expr>) -> Expr {
    Expr::Call {
        name: name.to_string(),
        args,
    }
}

fn real_value(val: &Value) -> f64 {
    match val {
        Value::Number(Number::Real(x)) => *x,
        other => panic!("expected real scalar, got {other:?}"),
    }
}

fn quantity_parts(val: &Value) -> (f64, Dimension) {
    match val {
        Value::Quantity(q) => match q.value {
            Number::Real(x) => (x, q.dim),
            other => panic!("expected real quantity, got {other:?}"),
        },
        other => panic!("expected quantity, got {other:?}"),
    }
}

fn assert_rel_close(actual: f64, expected: f64, rel_tol: f64, label: &str) {
    let scale = expected.abs().max(1.0);
    let diff = (actual - expected).abs();
    assert!(
        diff <= rel_tol * scale,
        "{label}: actual={actual:.15e}, expected={expected:.15e}, diff={diff:.3e}, tol={:.3e}",
        rel_tol * scale
    );
}

#[test]
fn derivatives_orders_zero_through_five_match_analytical_values() {
    let mut env = Environment::new();
    env.exec(&Statement::Define {
        name: "x".into(),
        expr: num(2.0),
    })
    .unwrap();

    // f(x) = x^5 -> f=32, f'=80, f''=160, f'''=240, f''''=240, f'''''=120
    let x5 = bin(BinOp::Pow, id("x"), num(5.0));
    let expected = [32.0, 80.0, 160.0, 240.0, 240.0, 120.0];
    let tols = [1e-12, 1e-10, 1e-9, 1e-8, 1e-7, 1e-6];
    for (order, (&exp, &tol)) in expected.iter().zip(tols.iter()).enumerate() {
        let expr = Expr::Derivative {
            var: "x".into(),
            order: Some(Box::new(num(order as f64))),
            body: Box::new(x5.clone()),
        };
        let got = real_value(&env.eval(&expr).unwrap());
        assert_rel_close(got, exp, tol, &format!("d^{order}/dx^{order}(x^5)"));
    }

    // Trig and exp derivatives at x = 0.7
    env.exec(&Statement::Define {
        name: "x".into(),
        expr: num(0.7),
    })
    .unwrap();
    let sin_x = call("sin", vec![id("x")]);
    let d_sin = real_value(
        &env.eval(&Expr::Derivative {
            var: "x".into(),
            order: None,
            body: Box::new(sin_x.clone()),
        })
        .unwrap(),
    );
    assert_rel_close(d_sin, 0.7_f64.cos(), 1e-10, "d/dx sin(0.7)");

    let d2_sin = real_value(
        &env.eval(&Expr::Derivative {
            var: "x".into(),
            order: Some(Box::new(num(2.0))),
            body: Box::new(sin_x),
        })
        .unwrap(),
    );
    assert_rel_close(d2_sin, -(0.7_f64.sin()), 1e-9, "d^2/dx^2 sin(0.7)");

    let exp_2x = call("exp", vec![bin(BinOp::Mul, num(2.0), id("x"))]);
    let d_exp = real_value(
        &env.eval(&Expr::Derivative {
            var: "x".into(),
            order: None,
            body: Box::new(exp_2x),
        })
        .unwrap(),
    );
    assert_rel_close(d_exp, 2.0 * (1.4_f64).exp(), 1e-10, "d/dx exp(2x)");
}

#[test]
fn derivative_propagates_physical_units_and_rejects_bad_orders() {
    let mut env = Environment::new();
    // t := 3 s
    env.exec(&Statement::Define {
        name: "t".into(),
        expr: bin(BinOp::Mul, num(3.0), id("s")),
    })
    .unwrap();
    // a := 9.81 m / s^2
    let accel = bin(
        BinOp::Div,
        bin(BinOp::Mul, num(9.81), id("m")),
        bin(BinOp::Pow, id("s"), num(2.0)),
    );
    env.exec(&Statement::Define {
        name: "a".into(),
        expr: accel,
    })
    .unwrap();

    // position(t) = 0.5 * a * t^2  [m]
    let pos = bin(
        BinOp::Mul,
        bin(BinOp::Mul, num(0.5), id("a")),
        bin(BinOp::Pow, id("t"), num(2.0)),
    );

    // First derivative: velocity = a * t = 29.43 m/s
    let vel = env
        .eval(&Expr::Derivative {
            var: "t".into(),
            order: None,
            body: Box::new(pos.clone()),
        })
        .unwrap();
    let (v_val, v_dim) = quantity_parts(&vel);
    assert_rel_close(v_val, 29.43, 1e-9, "dx/dt");
    assert_eq!(
        v_dim,
        Dimension::LENGTH.checked_div(Dimension::TIME).unwrap()
    );

    // Second derivative: acceleration = 9.81 m/s^2
    let acc = env
        .eval(&Expr::Derivative {
            var: "t".into(),
            order: Some(Box::new(num(2.0))),
            body: Box::new(pos.clone()),
        })
        .unwrap();
    let (a_val, a_dim) = quantity_parts(&acc);
    assert_rel_close(a_val, 9.81, 1e-9, "d^2x/dt^2");
    assert_eq!(
        a_dim,
        Dimension::LENGTH
            .checked_div(Dimension::TIME.checked_powi(2).unwrap())
            .unwrap()
    );

    // Order > 5 or negative rejected
    assert!(matches!(
        env.eval(&Expr::Derivative {
            var: "t".into(),
            order: Some(Box::new(num(6.0))),
            body: Box::new(pos.clone()),
        }),
        Err(ValueError::InvalidArgument(_))
    ));
    assert!(matches!(
        env.eval(&Expr::Derivative {
            var: "t".into(),
            order: Some(Box::new(num(-1.0))),
            body: Box::new(pos),
        }),
        Err(ValueError::InvalidArgument(_))
    ));
}

#[test]
fn partial_derivatives_and_gradient_hold_other_variables_constant() {
    let mut env = Environment::new();
    env.exec(&Statement::Define {
        name: "x".into(),
        expr: num(2.0),
    })
    .unwrap();
    env.exec(&Statement::Define {
        name: "y".into(),
        expr: num(3.0),
    })
    .unwrap();
    env.exec(&Statement::Define {
        name: "z".into(),
        expr: num(0.0),
    })
    .unwrap();

    // f(x, y, z) = x^2 * y + sin(z)
    let body = bin(
        BinOp::Add,
        bin(BinOp::Mul, bin(BinOp::Pow, id("x"), num(2.0)), id("y")),
        call("sin", vec![id("z")]),
    );

    let df_dx = real_value(
        &env.eval(&Expr::PartialDerivative {
            var: "x".into(),
            order: None,
            body: Box::new(body.clone()),
        })
        .unwrap(),
    );
    assert_rel_close(df_dx, 12.0, 1e-9, "∂f/∂x");

    let grad = env
        .eval(&Expr::Gradient {
            vars: vec!["x".into(), "y".into(), "z".into()],
            body: Box::new(body),
        })
        .unwrap();
    let Value::Vector(items) = grad else {
        panic!("expected gradient vector, got {grad:?}");
    };
    assert_eq!(items.len(), 3);
    assert_rel_close(real_value(&items[0]), 12.0, 1e-9, "grad[0]");
    assert_rel_close(real_value(&items[1]), 4.0, 1e-9, "grad[1]");
    assert_rel_close(real_value(&items[2]), 1.0, 1e-9, "grad[2]");

    // Dimensional gradient: U(x, y) = 0.5 * k * (x^2 + y^2) with k = 10 N/m, x = 2 m, y = 3 m -> [20 N, 30 N]
    let mut env_dim = Environment::new();
    env_dim
        .exec(&Statement::Define {
            name: "k".into(),
            expr: bin(BinOp::Div, bin(BinOp::Mul, num(10.0), id("N")), id("m")),
        })
        .unwrap();
    env_dim
        .exec(&Statement::Define {
            name: "x".into(),
            expr: bin(BinOp::Mul, num(2.0), id("m")),
        })
        .unwrap();
    env_dim
        .exec(&Statement::Define {
            name: "y".into(),
            expr: bin(BinOp::Mul, num(3.0), id("m")),
        })
        .unwrap();
    let energy = bin(
        BinOp::Mul,
        bin(BinOp::Mul, num(0.5), id("k")),
        bin(
            BinOp::Add,
            bin(BinOp::Pow, id("x"), num(2.0)),
            bin(BinOp::Pow, id("y"), num(2.0)),
        ),
    );
    let Value::Vector(force) = env_dim
        .eval(&Expr::Gradient {
            vars: vec!["x".into(), "y".into()],
            body: Box::new(energy),
        })
        .unwrap()
    else {
        panic!("expected force vector");
    };
    let (fx, fx_dim) = quantity_parts(&force[0]);
    let (fy, fy_dim) = quantity_parts(&force[1]);
    let force_dim = Dimension::MASS
        .checked_mul(Dimension::LENGTH)
        .unwrap()
        .checked_div(Dimension::TIME.checked_powi(2).unwrap())
        .unwrap();
    assert_rel_close(fx, 20.0, 1e-9, "dU/dx");
    assert_rel_close(fy, 30.0, 1e-9, "dU/dy");
    assert_eq!(fx_dim, force_dim);
    assert_eq!(fy_dim, force_dim);
}

#[test]
fn definite_integrals_finite_oscillatory_singular_and_romberg() {
    let env = Environment::new();
    assert_eq!(env.tol(), DEFAULT_TOL);

    // Smooth finite: ∫_0^π sin(x) dx = 2 (both Adaptive and Romberg)
    for algo in [
        IntegralAlgorithm::Auto,
        IntegralAlgorithm::Adaptive,
        IntegralAlgorithm::Romberg,
    ] {
        let got = real_value(
            &env.eval(&Expr::Integral {
                var: "x".into(),
                lower: Box::new(num(0.0)),
                upper: Box::new(id("pi")),
                body: Box::new(call("sin", vec![id("x")])),
                algorithm: algo,
            })
            .unwrap(),
        );
        assert_rel_close(got, 2.0, 1e-9, &format!("∫_0^π sin(x) dx ({algo:?})"));
    }

    // Oscillatory: ∫_0^10 sin(20*x) dx = (1 - cos(200)) / 20
    let osc = real_value(
        &env.eval(&Expr::Integral {
            var: "x".into(),
            lower: Box::new(num(0.0)),
            upper: Box::new(num(10.0)),
            body: Box::new(call("sin", vec![bin(BinOp::Mul, num(20.0), id("x"))])),
            algorithm: IntegralAlgorithm::Adaptive,
        })
        .unwrap(),
    );
    assert_rel_close(osc, (1.0 - 200.0_f64.cos()) / 20.0, 1e-8, "oscillatory");

    // Endpoint removable singularity under Romberg (triggers open shifted Romberg): ∫_0^1 sin(x)/x dx
    let si1_expected = 0.946_083_070_367_183_1;
    let si1_romberg = real_value(
        &env.eval(&Expr::Integral {
            var: "x".into(),
            lower: Box::new(num(0.0)),
            upper: Box::new(num(1.0)),
            body: Box::new(bin(BinOp::Div, call("sin", vec![id("x")]), id("x"))),
            algorithm: IntegralAlgorithm::Romberg,
        })
        .unwrap(),
    );
    assert_rel_close(si1_romberg, si1_expected, 1e-8, "Romberg sin(x)/x");

    // Integrable endpoint singularity: ∫_0^1 1/sqrt(x) dx = 2
    let sing = real_value(
        &env.eval(&Expr::Integral {
            var: "x".into(),
            lower: Box::new(num(0.0)),
            upper: Box::new(num(1.0)),
            body: Box::new(bin(BinOp::Div, num(1.0), call("sqrt", vec![id("x")]))),
            algorithm: IntegralAlgorithm::Adaptive,
        })
        .unwrap(),
    );
    assert_rel_close(sing, 2.0, 1e-8, "∫_0^1 1/sqrt(x) dx");

    // Reversed bounds negate the integral: ∫_2^0 x^2 dx = -8/3
    let rev = real_value(
        &env.eval(&Expr::Integral {
            var: "x".into(),
            lower: Box::new(num(2.0)),
            upper: Box::new(num(0.0)),
            body: Box::new(bin(BinOp::Pow, id("x"), num(2.0))),
            algorithm: IntegralAlgorithm::Auto,
        })
        .unwrap(),
    );
    assert_rel_close(rev, -8.0 / 3.0, 1e-10, "reversed ∫_2^0 x^2 dx");

    // Divergent singular integral must terminate cleanly with an error (never hang)
    let div = env.eval(&Expr::Integral {
        var: "x".into(),
        lower: Box::new(num(0.0)),
        upper: Box::new(num(1.0)),
        body: Box::new(bin(
            BinOp::Div,
            num(1.0),
            bin(BinOp::Pow, id("x"), num(2.0)),
        )),
        algorithm: IntegralAlgorithm::Adaptive,
    });
    assert!(div.is_err(), "divergent ∫_0^1 1/x^2 dx must error");
}

#[test]
fn improper_infinite_integrals_and_unit_propagation() {
    let env = Environment::new();

    // ∫_0^∞ e^(-x) dx = 1 (using Mathcad `∞` identifier)
    let exp_half = real_value(
        &env.eval(&Expr::Integral {
            var: "x".into(),
            lower: Box::new(num(0.0)),
            upper: Box::new(id("∞")),
            body: Box::new(call("exp", vec![Expr::Neg(Box::new(id("x")))])),
            algorithm: IntegralAlgorithm::Auto,
        })
        .unwrap(),
    );
    assert_rel_close(exp_half, 1.0, 1e-8, "∫_0^∞ e^(-x) dx");

    // ∫_{-∞}^∞ e^(-x^2) dx = sqrt(π) (using IEEE infinity literals)
    let gauss = real_value(
        &env.eval(&Expr::Integral {
            var: "x".into(),
            lower: Box::new(num(f64::NEG_INFINITY)),
            upper: Box::new(num(f64::INFINITY)),
            body: Box::new(call(
                "exp",
                vec![Expr::Neg(Box::new(bin(BinOp::Pow, id("x"), num(2.0))))],
            )),
            algorithm: IntegralAlgorithm::Infinite,
        })
        .unwrap(),
    );
    assert_rel_close(gauss, PI.sqrt(), 1e-8, "∫_{-∞}^∞ e^(-x^2) dx");

    // ∫_{-∞}^0 e^x dx = 1
    let neg_inf = real_value(
        &env.eval(&Expr::Integral {
            var: "x".into(),
            lower: Box::new(Expr::Neg(Box::new(id("∞")))),
            upper: Box::new(num(0.0)),
            body: Box::new(call("exp", vec![id("x")])),
            algorithm: IntegralAlgorithm::Auto,
        })
        .unwrap(),
    );
    assert_rel_close(neg_inf, 1.0, 1e-8, "∫_{-∞}^0 e^x dx");

    // Dimensional propagation: ∫_{0 s}^{4 s} (9.81 m/s^2 * t) dt = 78.48 m
    let velocity_body = bin(
        BinOp::Mul,
        bin(
            BinOp::Div,
            bin(BinOp::Mul, num(9.81), id("m")),
            bin(BinOp::Pow, id("s"), num(2.0)),
        ),
        id("t"),
    );
    let disp = env
        .eval(&Expr::Integral {
            var: "t".into(),
            lower: Box::new(bin(BinOp::Mul, num(0.0), id("s"))),
            upper: Box::new(bin(BinOp::Mul, num(4.0), id("s"))),
            body: Box::new(velocity_body.clone()),
            algorithm: IntegralAlgorithm::Auto,
        })
        .unwrap();
    let (d_val, d_dim) = quantity_parts(&disp);
    assert_rel_close(d_val, 78.48, 1e-9, "∫ v(t) dt");
    assert_eq!(d_dim, Dimension::LENGTH);

    // Mismatched bound units rejected
    let bad = env.eval(&Expr::Integral {
        var: "t".into(),
        lower: Box::new(bin(BinOp::Mul, num(0.0), id("s"))),
        upper: Box::new(bin(BinOp::Mul, num(4.0), id("m"))),
        body: Box::new(velocity_body),
        algorithm: IntegralAlgorithm::Auto,
    });
    assert_eq!(bad, Err(ValueError::DimensionMismatch));
}

#[test]
fn summation_product_and_tol_settings() {
    let mut env = Environment::new();
    // ∑_{k=1}^{100} k = 5050
    let sum_100 = real_value(
        &env.eval(&Expr::Summation {
            var: "k".into(),
            bounds: IterationBounds::Bounds {
                lower: Box::new(num(1.0)),
                upper: Box::new(num(100.0)),
            },
            body: Box::new(id("k")),
        })
        .unwrap(),
    );
    assert_eq!(sum_100, 5050.0);

    // ∏_{k=1}^{6} k = 720
    let prod_6 = real_value(
        &env.eval(&Expr::Product {
            var: "k".into(),
            bounds: IterationBounds::Bounds {
                lower: Box::new(num(1.0)),
                upper: Box::new(num(6.0)),
            },
            body: Box::new(id("k")),
        })
        .unwrap(),
    );
    assert_eq!(prod_6, 720.0);

    // Empty bounds -> 0 for sum, 1 for product
    assert_eq!(
        real_value(
            &env.eval(&Expr::Summation {
                var: "k".into(),
                bounds: IterationBounds::Bounds {
                    lower: Box::new(num(5.0)),
                    upper: Box::new(num(2.0)),
                },
                body: Box::new(id("k")),
            })
            .unwrap()
        ),
        0.0
    );
    assert_eq!(
        real_value(
            &env.eval(&Expr::Product {
                var: "k".into(),
                bounds: IterationBounds::Bounds {
                    lower: Box::new(num(5.0)),
                    upper: Box::new(num(2.0)),
                },
                body: Box::new(id("k")),
            })
            .unwrap()
        ),
        1.0
    );

    // Range-variable summation with units: ∑_{x ∈ (1 m, 2 m .. 4 m)} x = 10 m
    let range_sum = env
        .eval(&Expr::Summation {
            var: "x".into(),
            bounds: IterationBounds::Range(Box::new(Expr::Range {
                start: Box::new(bin(BinOp::Mul, num(1.0), id("m"))),
                next: Some(Box::new(bin(BinOp::Mul, num(2.0), id("m")))),
                end: Box::new(bin(BinOp::Mul, num(4.0), id("m"))),
            })),
            body: Box::new(id("x")),
        })
        .unwrap();
    let (rs_val, rs_dim) = quantity_parts(&range_sum);
    assert_rel_close(rs_val, 10.0, 1e-12, "range sum with units");
    assert_eq!(rs_dim, Dimension::LENGTH);

    // Product with units: ∏_{k=1}^3 (k * 1 m) = 6 m^3
    let unit_prod = env
        .eval(&Expr::Product {
            var: "k".into(),
            bounds: IterationBounds::Bounds {
                lower: Box::new(num(1.0)),
                upper: Box::new(num(3.0)),
            },
            body: Box::new(bin(BinOp::Mul, id("k"), id("m"))),
        })
        .unwrap();
    let (up_val, up_dim) = quantity_parts(&unit_prod);
    assert_rel_close(up_val, 6.0, 1e-12, "product with units");
    assert_eq!(up_dim, Dimension::LENGTH.checked_powi(3).unwrap());

    // Iteration cap prevents infinite loops
    let too_many = env.eval(&Expr::Summation {
        var: "k".into(),
        bounds: IterationBounds::Bounds {
            lower: Box::new(num(1.0)),
            upper: Box::new(num(2_000_000.0)),
        },
        body: Box::new(id("k")),
    });
    assert!(matches!(too_many, Err(ValueError::RangeTooLong { .. })));

    // TOL setting updates environment and rejects out-of-range values
    env.exec(&Statement::Define {
        name: "TOL".into(),
        expr: num(1e-6),
    })
    .unwrap();
    assert_eq!(env.tol(), 1e-6);
    assert_eq!(real_value(&env.eval(&id("TOL")).unwrap()), 1e-6);
    assert!(
        env.exec(&Statement::Define {
            name: "TOL".into(),
            expr: num(0.0),
        })
        .is_err()
    );
    assert!(
        env.exec(&Statement::Define {
            name: "TOL".into(),
            expr: num(2.0),
        })
        .is_err()
    );
}

#[test]
fn numeric_limits_and_callable_calculus_builtins() {
    let mut env = Environment::new();

    // Removable singularity: lim_{x->0} sin(x)/x = 1
    let sinc_lim = real_value(
        &env.eval(&Expr::Limit {
            var: "x".into(),
            target: Box::new(num(0.0)),
            direction: LimitDirection::TwoSided,
            body: Box::new(bin(BinOp::Div, call("sin", vec![id("x")]), id("x"))),
        })
        .unwrap(),
    );
    assert_rel_close(sinc_lim, 1.0, 1e-8, "lim_{x->0} sin(x)/x");

    // One-sided vs two-sided jump discontinuity: if(x < 0, -1, 1)
    let step = call(
        "if",
        vec![
            Expr::Compare {
                op: CompareOp::Lt,
                lhs: Box::new(id("x")),
                rhs: Box::new(num(0.0)),
            },
            num(-1.0),
            num(1.0),
        ],
    );
    let left = real_value(
        &env.eval(&Expr::Limit {
            var: "x".into(),
            target: Box::new(num(0.0)),
            direction: LimitDirection::Left,
            body: Box::new(step.clone()),
        })
        .unwrap(),
    );
    let right = real_value(
        &env.eval(&Expr::Limit {
            var: "x".into(),
            target: Box::new(num(0.0)),
            direction: LimitDirection::Right,
            body: Box::new(step.clone()),
        })
        .unwrap(),
    );
    assert_rel_close(left, -1.0, 1e-9, "left limit");
    assert_rel_close(right, 1.0, 1e-9, "right limit");
    assert!(
        env.eval(&Expr::Limit {
            var: "x".into(),
            target: Box::new(num(0.0)),
            direction: LimitDirection::TwoSided,
            body: Box::new(step),
        })
        .is_err()
    );

    // Limit at +infinity: (3*x^2 + 1) / (x^2 + 5) -> 3
    let inf_lim = real_value(
        &env.eval(&Expr::Limit {
            var: "x".into(),
            target: Box::new(id("∞")),
            direction: LimitDirection::TwoSided,
            body: Box::new(bin(
                BinOp::Div,
                bin(
                    BinOp::Add,
                    bin(BinOp::Mul, num(3.0), bin(BinOp::Pow, id("x"), num(2.0))),
                    num(1.0),
                ),
                bin(BinOp::Add, bin(BinOp::Pow, id("x"), num(2.0)), num(5.0)),
            )),
        })
        .unwrap(),
    );
    assert_rel_close(inf_lim, 3.0, 1e-7, "lim_{x->∞} (3x^2+1)/(x^2+5)");

    // Non-convergent oscillatory limit sin(1/x) as x->0 fails honestly
    assert!(
        env.eval(&Expr::Limit {
            var: "x".into(),
            target: Box::new(num(0.0)),
            direction: LimitDirection::Right,
            body: Box::new(call("sin", vec![bin(BinOp::Div, num(1.0), id("x"))])),
        })
        .is_err()
    );

    // Callable calculus builtins (directly usable from parser, CLI, and GUI)
    env.exec(&Statement::DefineFunction {
        name: "f".into(),
        params: vec!["x".into()],
        body: bin(BinOp::Pow, id("x"), num(3.0)),
    })
    .unwrap();
    assert_rel_close(
        real_value(&env.eval(&call("deriv", vec![id("f"), num(2.0)])).unwrap()),
        12.0,
        1e-9,
        "deriv(f, 2)",
    );
    assert_rel_close(
        real_value(
            &env.eval(&call("deriv", vec![id("f"), num(2.0), num(2.0)]))
                .unwrap(),
        ),
        12.0,
        1e-9,
        "deriv(f, 2, 2)",
    );
    assert_rel_close(
        real_value(
            &env.eval(&call("integral", vec![id("f"), num(0.0), num(2.0)]))
                .unwrap(),
        ),
        4.0,
        1e-9,
        "integral(f, 0, 2)",
    );
    assert_rel_close(
        real_value(
            &env.eval(&call("romberg", vec![id("f"), num(0.0), num(2.0)]))
                .unwrap(),
        ),
        4.0,
        1e-9,
        "romberg(f, 0, 2)",
    );
}
