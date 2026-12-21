//! Golden tests for numeric calculus operators.

use std::f64::consts::{E, PI};

use mathcrab_core::{
    BinOp, CalculusBound, CompareOp, DEFAULT_TOLERANCE, Dimension, Environment, Expr,
    IntegrationAlgorithm, IterationDomain, LimitDirection, MAX_DERIVATIVE_ORDER, MAX_ITERATIONS,
    Number, QuantityValue, Statement, Value, ValueError,
};

fn real(value: f64) -> Value {
    Value::Number(Number::real(value).unwrap())
}

fn qty(value: f64, dim: Dimension, display: Option<&str>) -> Value {
    Value::quantity(
        Number::real(value).unwrap(),
        dim,
        display.map(str::to_string),
    )
    .unwrap()
}

fn as_f64(value: &Value) -> f64 {
    match value {
        Value::Number(Number::Real(x)) => *x,
        other => panic!("expected a real number, got {other:?}"),
    }
}

fn as_quantity(value: &Value) -> QuantityValue {
    match value {
        Value::Quantity(quantity) => quantity.clone(),
        other => panic!("expected a quantity, got {other:?}"),
    }
}

fn assert_rel(actual: f64, expected: f64, tolerance: f64) {
    let scale = expected.abs().max(1.0);
    let error = (actual - expected).abs();
    assert!(
        error <= tolerance * scale,
        "value {actual} differs from {expected} by {error} (tolerance {tolerance})"
    );
}

fn env_with_x(x: f64) -> Environment {
    let mut env = Environment::new();
    env.define("x", real(x));
    env
}

fn finite(value: f64) -> CalculusBound {
    CalculusBound::Finite(Expr::Number(value))
}

fn sin_x() -> Expr {
    Expr::Call {
        name: "sin".to_string(),
        args: vec![Expr::Ident("x".to_string())],
    }
}

fn exp_x() -> Expr {
    Expr::Call {
        name: "exp".to_string(),
        args: vec![Expr::Ident("x".to_string())],
    }
}

fn power(base: Expr, exponent: f64) -> Expr {
    Expr::Binary {
        op: BinOp::Pow,
        lhs: Box::new(base),
        rhs: Box::new(Expr::Number(exponent)),
    }
}

fn product(lhs: Expr, rhs: Expr) -> Expr {
    Expr::Binary {
        op: BinOp::Mul,
        lhs: Box::new(lhs),
        rhs: Box::new(rhs),
    }
}

fn sum(lhs: Expr, rhs: Expr) -> Expr {
    Expr::Binary {
        op: BinOp::Add,
        lhs: Box::new(lhs),
        rhs: Box::new(rhs),
    }
}

fn divide(lhs: Expr, rhs: Expr) -> Expr {
    Expr::Binary {
        op: BinOp::Div,
        lhs: Box::new(lhs),
        rhs: Box::new(rhs),
    }
}

fn ident(name: &str) -> Expr {
    Expr::Ident(name.to_string())
}

#[test]
fn derivative_orders_cover_polynomials_trig_and_exp() {
    let polynomial = sum(
        sum(
            Expr::Binary {
                op: BinOp::Sub,
                lhs: Box::new(power(ident("x"), 5.0)),
                rhs: Box::new(product(Expr::Number(2.0), power(ident("x"), 3.0))),
            },
            product(Expr::Number(4.0), power(ident("x"), 2.0)),
        ),
        ident("x"),
    );
    let polynomial_derivatives = [
        (
            1,
            5.0 * 2.0_f64.powi(4) - 6.0 * 2.0_f64.powi(2) + 8.0 * 2.0 + 1.0,
        ),
        (2, 20.0 * 2.0_f64.powi(3) - 12.0 * 2.0 + 8.0),
        (3, 60.0 * 2.0_f64.powi(2) - 12.0),
        (4, 120.0 * 2.0),
        (5, 120.0),
    ];

    let env = env_with_x(2.0);
    for (order, expected) in polynomial_derivatives {
        let expr = Expr::derivative("x", order, polynomial.clone());
        let value = env.eval(&expr).unwrap();
        assert_rel(as_f64(&value), expected, 1e-9);
    }

    let trig_expectations = |order: u8, x: f64| match order {
        1 => x.cos(),
        2 => -x.sin(),
        3 => -x.cos(),
        4 => x.sin(),
        5 => x.cos(),
        _ => unreachable!(),
    };
    let env = env_with_x(0.7);
    for order in 1..=MAX_DERIVATIVE_ORDER {
        let value = env
            .eval(&Expr::derivative("x", order, sin_x()))
            .unwrap_or_else(|error| panic!("sin order {order} failed: {error}"));
        assert_rel(as_f64(&value), trig_expectations(order, 0.7), 1e-9);
    }

    let env = env_with_x(0.7);
    for order in 1..=MAX_DERIVATIVE_ORDER {
        let value = env
            .eval(&Expr::derivative("x", order, exp_x()))
            .unwrap_or_else(|error| panic!("exp order {order} failed: {error}"));
        assert_rel(as_f64(&value), 0.7_f64.exp(), 1e-9);
    }
}

#[test]
fn derivative_and_partial_derivative_hold_other_variables_constant() {
    let body = product(power(ident("x"), 2.0), power(ident("y"), 3.0));
    let mut env = Environment::new();
    env.define("x", real(2.0));
    env.define("y", real(4.0));

    let dx = Expr::derivative("x", 1, body.clone());
    let partial_y = Expr::PartialDerivative {
        var: "y".to_string(),
        order: 1,
        body: Box::new(body.clone()),
    };
    assert_rel(as_f64(&env.eval(&dx).unwrap()), 256.0, 1e-9);
    assert_rel(as_f64(&env.eval(&partial_y).unwrap()), 192.0, 1e-9);

    // A total derivative uses the current variable value and ignores the
    // partial marker at evaluation time while still holding y constant.
    let total_y = Expr::derivative("y", 1, body);
    assert_eq!(env.eval(&partial_y).unwrap(), env.eval(&total_y).unwrap());
}

#[test]
fn derivative_dimensions_propagate_position_to_velocity() {
    let mut env = Environment::new();
    env.define("t", qty(3.0, Dimension::TIME, Some("s")));
    env.define(
        "a",
        qty(2.0, Dimension::LENGTH / Dimension::TIME.powi(2), None),
    );
    let body = product(ident("a"), power(ident("t"), 2.0));
    let expr = Expr::derivative("t", 1, body);
    let result = as_quantity(&env.eval(&expr).unwrap());
    assert_eq!(result.dim, Dimension::LENGTH / Dimension::TIME);
    assert!(result.display.is_none());
    assert_rel(result.value.re(), 12.0, 1e-8);

    let second = Expr::derivative("t", 2, product(ident("a"), power(ident("t"), 2.0)));
    let result = as_quantity(&env.eval(&second).unwrap());
    assert_eq!(result.dim, Dimension::LENGTH / Dimension::TIME.powi(2));
    assert_rel(result.value.re(), 4.0, 1e-8);
}

#[test]
fn derivatives_reject_out_of_range_orders_and_undefined_variables() {
    let env = env_with_x(1.0);
    for order in [0_u8, MAX_DERIVATIVE_ORDER + 1, 255] {
        assert!(matches!(
            env.eval(&Expr::derivative("x", order, ident("x"))),
            Err(ValueError::InvalidArgument(_))
        ));
    }
    assert_eq!(
        env.eval(&Expr::derivative("missing", 1, ident("missing"))),
        Err(ValueError::UndefinedVariable("missing".to_string()))
    );
    assert!(matches!(
        env.eval(&Expr::derivative("bad name", 1, ident("x"))),
        Err(ValueError::InvalidArgument(_))
    ));
}

#[test]
fn integrals_finite_smooth_and_oscillatory_meet_golden_tolerance() {
    let polynomial = sum(
        sum(
            product(Expr::Number(3.0), power(ident("x"), 2.0)),
            product(Expr::Number(2.0), ident("x")),
        ),
        Expr::Number(1.0),
    );
    for algorithm in [
        IntegrationAlgorithm::AdaptiveGaussKronrod,
        IntegrationAlgorithm::Romberg,
    ] {
        let polynomial_integral =
            Expr::integral("x", finite(0.0), finite(2.0), polynomial.clone(), algorithm);
        let value = Environment::new()
            .eval(&polynomial_integral)
            .unwrap_or_else(|error| panic!("polynomial {algorithm:?}: {error}"));
        assert_rel(as_f64(&value), 14.0, 1e-8);

        let sin_integral = Expr::integral("x", finite(0.0), finite(PI), sin_x(), algorithm);
        let value = Environment::new()
            .eval(&sin_integral)
            .unwrap_or_else(|error| panic!("sin {algorithm:?}: {error}"));
        assert_rel(as_f64(&value), 2.0, 1e-8);

        let exp_integral = Expr::integral("x", finite(0.0), finite(1.0), exp_x(), algorithm);
        let value = Environment::new()
            .eval(&exp_integral)
            .unwrap_or_else(|error| panic!("exp {algorithm:?}: {error}"));
        assert_rel(as_f64(&value), E - 1.0, 1e-8);
    }

    let oscillation_100 = Expr::integral(
        "x",
        finite(0.0),
        finite(1.0),
        Expr::Call {
            name: "sin".to_string(),
            args: vec![product(Expr::Number(100.0), ident("x"))],
        },
        IntegrationAlgorithm::AdaptiveGaussKronrod,
    );
    assert_rel(
        as_f64(&Environment::new().eval(&oscillation_100).unwrap()),
        (1.0 - 100.0_f64.cos()) / 100.0,
        1e-8,
    );

    let romberg_improper = Expr::integral(
        "x",
        finite(1.0),
        CalculusBound::PosInfinity,
        divide(Expr::Number(1.0), power(ident("x"), 2.0)),
        IntegrationAlgorithm::Romberg,
    );
    assert_rel(
        as_f64(&Environment::new().eval(&romberg_improper).unwrap()),
        1.0,
        1e-8,
    );

    let oscillatory = Expr::integral(
        "x",
        finite(0.0),
        finite(1.0),
        Expr::Call {
            name: "sin".to_string(),
            args: vec![product(Expr::Number(20.0), ident("x"))],
        },
        IntegrationAlgorithm::AdaptiveGaussKronrod,
    );
    let value = Environment::new().eval(&oscillatory).unwrap();
    assert_rel(as_f64(&value), (1.0 - 20.0_f64.cos()) / 20.0, 1e-8);
}

#[test]
fn integrals_cover_infinite_bounds_and_endpoint_singularities() {
    let exp_decay = Expr::integral(
        "x",
        finite(0.0),
        CalculusBound::PosInfinity,
        Expr::Call {
            name: "exp".to_string(),
            args: vec![Expr::Neg(Box::new(ident("x")))],
        },
        IntegrationAlgorithm::AdaptiveGaussKronrod,
    );
    assert_rel(
        as_f64(&Environment::new().eval(&exp_decay).unwrap()),
        1.0,
        1e-8,
    );

    let inverse_square = Expr::integral(
        "x",
        finite(1.0),
        CalculusBound::PosInfinity,
        divide(Expr::Number(1.0), power(ident("x"), 2.0)),
        IntegrationAlgorithm::AdaptiveGaussKronrod,
    );
    assert_rel(
        as_f64(&Environment::new().eval(&inverse_square).unwrap()),
        1.0,
        1e-8,
    );

    let left_decay = Expr::integral(
        "x",
        CalculusBound::NegInfinity,
        finite(0.0),
        exp_x(),
        IntegrationAlgorithm::AdaptiveGaussKronrod,
    );
    assert_rel(
        as_f64(&Environment::new().eval(&left_decay).unwrap()),
        1.0,
        1e-8,
    );

    let gaussian = Expr::integral(
        "x",
        CalculusBound::NegInfinity,
        CalculusBound::PosInfinity,
        Expr::Call {
            name: "exp".to_string(),
            args: vec![Expr::Neg(Box::new(power(ident("x"), 2.0)))],
        },
        IntegrationAlgorithm::AdaptiveGaussKronrod,
    );
    assert_rel(
        as_f64(&Environment::new().eval(&gaussian).unwrap()),
        PI.sqrt(),
        1e-8,
    );

    let endpoint_singularity = Expr::integral(
        "x",
        finite(0.0),
        finite(1.0),
        divide(Expr::Number(1.0), power(ident("x"), 0.5)),
        IntegrationAlgorithm::AdaptiveGaussKronrod,
    );
    assert_rel(
        as_f64(&Environment::new().eval(&endpoint_singularity).unwrap()),
        2.0,
        1e-8,
    );
}

#[test]
fn integrals_propagate_velocity_units_to_displacement() {
    let mut env = Environment::new();
    env.define("v", qty(3.0, Dimension::LENGTH / Dimension::TIME, None));
    env.define("t", qty(0.0, Dimension::TIME, None));
    let expr = Expr::integral(
        "t",
        finite(0.0),
        finite(5.0),
        ident("v"),
        IntegrationAlgorithm::AdaptiveGaussKronrod,
    );
    let result = as_quantity(&env.eval(&expr).unwrap());
    assert_eq!(result.dim, Dimension::LENGTH);
    assert_rel(result.value.re(), 15.0, 1e-8);

    // Quantity bounds with matching time units resolve the same variable.
    let bounded = Expr::integral(
        "tau",
        CalculusBound::Finite(product(Expr::Number(0.0), ident("s"))),
        CalculusBound::Finite(product(Expr::Number(5.0), ident("s"))),
        ident("v"),
        IntegrationAlgorithm::Romberg,
    );
    let result = as_quantity(&env.eval(&bounded).unwrap());
    assert_eq!(result.dim, Dimension::LENGTH);
    assert_rel(result.value.re(), 15.0, 1e-8);
}

#[test]
fn integral_with_zero_width_and_invalid_bounds() {
    let zero = Expr::integral(
        "x",
        finite(2.0),
        finite(2.0),
        power(ident("x"), 2.0),
        IntegrationAlgorithm::AdaptiveGaussKronrod,
    );
    assert_rel(as_f64(&Environment::new().eval(&zero).unwrap()), 0.0, 1e-12);

    let invalid = Expr::integral(
        "x",
        CalculusBound::PosInfinity,
        CalculusBound::NegInfinity,
        ident("x"),
        IntegrationAlgorithm::AdaptiveGaussKronrod,
    );
    assert!(matches!(
        Environment::new().eval(&invalid),
        Err(ValueError::InvalidArgument(_))
    ));
}

#[test]
fn sums_products_ranges_and_empty_domains() {
    let sum_expr = Expr::summation(
        "k",
        IterationDomain::bounds(Expr::Number(1.0), Expr::Number(10.0)),
        ident("k"),
    );
    assert_rel(
        as_f64(&Environment::new().eval(&sum_expr).unwrap()),
        55.0,
        1e-12,
    );

    let product_expr = Expr::product(
        "k",
        IterationDomain::bounds(Expr::Number(1.0), Expr::Number(6.0)),
        ident("k"),
    );
    assert_rel(
        as_f64(&Environment::new().eval(&product_expr).unwrap()),
        720.0,
        1e-12,
    );

    let squared_range = Expr::Range {
        start: Box::new(Expr::Number(1.0)),
        next: None,
        end: Box::new(Expr::Number(5.0)),
    };
    let range_sum = Expr::summation(
        "k",
        IterationDomain::range(squared_range.clone()),
        power(ident("k"), 2.0),
    );
    assert_rel(
        as_f64(&Environment::new().eval(&range_sum).unwrap()),
        55.0,
        1e-12,
    );

    let mut env = Environment::new();
    env.define(
        "r",
        Value::range(1.0, 1.0, 4.0, Dimension::DIMENSIONLESS, None).unwrap(),
    );
    let range_product = Expr::product("k", IterationDomain::range(ident("r")), ident("k"));
    assert_rel(as_f64(&env.eval(&range_product).unwrap()), 24.0, 1e-12);

    let empty_sum = Expr::summation(
        "k",
        IterationDomain::bounds(Expr::Number(5.0), Expr::Number(1.0)),
        ident("k"),
    );
    let empty_product = Expr::product(
        "k",
        IterationDomain::bounds(Expr::Number(5.0), Expr::Number(1.0)),
        ident("k"),
    );
    assert_rel(
        as_f64(&Environment::new().eval(&empty_sum).unwrap()),
        0.0,
        1e-12,
    );
    assert_rel(
        as_f64(&Environment::new().eval(&empty_product).unwrap()),
        1.0,
        1e-12,
    );

    let negative_sum = Expr::summation(
        "k",
        IterationDomain::bounds(Expr::Number(-2.0), Expr::Number(2.0)),
        ident("k"),
    );
    assert_rel(
        as_f64(&Environment::new().eval(&negative_sum).unwrap()),
        0.0,
        1e-12,
    );
}

#[test]
fn sums_products_preserve_units_and_reject_dimension_mixing() {
    let mut env = Environment::new();
    env.define(
        "v",
        Value::vector(vec![
            qty(1.0, Dimension::LENGTH, Some("m")),
            qty(2.0, Dimension::LENGTH, Some("m")),
        ])
        .unwrap(),
    );
    let range_sum = Expr::summation("item", IterationDomain::range(ident("v")), ident("item"));
    let value = as_quantity(&env.eval(&range_sum).unwrap());
    assert_eq!(value.dim, Dimension::LENGTH);
    assert_rel(value.value.re(), 3.0, 1e-12);

    env.define(
        "mixed",
        Value::vector(vec![
            qty(1.0, Dimension::LENGTH, None),
            qty(2.0, Dimension::TIME, None),
        ])
        .unwrap(),
    );
    let mismatch = Expr::summation(
        "item",
        IterationDomain::range(ident("mixed")),
        ident("item"),
    );
    assert_eq!(env.eval(&mismatch), Err(ValueError::DimensionMismatch));
}

#[test]
fn iteration_caps_and_bound_validation_are_deterministic() {
    let over_cap = Expr::summation(
        "k",
        IterationDomain::bounds(Expr::Number(1.0), Expr::Number((MAX_ITERATIONS + 1) as f64)),
        ident("k"),
    );
    assert_eq!(
        Environment::new().eval(&over_cap),
        Err(ValueError::IterationLimitExceeded {
            limit: MAX_ITERATIONS
        })
    );

    let fractional = Expr::product(
        "k",
        IterationDomain::bounds(Expr::Number(1.0), Expr::Number(2.5)),
        ident("k"),
    );
    assert!(matches!(
        Environment::new().eval(&fractional),
        Err(ValueError::InvalidArgument(_))
    ));

    let invalid_var = Expr::summation(
        "bad name",
        IterationDomain::bounds(Expr::Number(1.0), Expr::Number(2.0)),
        ident("k"),
    );
    assert!(matches!(
        Environment::new().eval(&invalid_var),
        Err(ValueError::InvalidArgument(_))
    ));
}

#[test]
fn gradient_returns_partial_derivative_vector_with_units() {
    let mut env = Environment::new();
    env.define("x", qty(2.0, Dimension::LENGTH, Some("m")));
    env.define("y", real(3.0));
    let body = product(power(ident("x"), 2.0), ident("y"));
    let gradient = Expr::gradient(["x", "y"], body);
    let value = env.eval(&gradient).unwrap();
    let items = match value {
        Value::Vector(items) => items,
        other => panic!("expected vector, got {other:?}"),
    };
    assert_eq!(items.len(), 2);
    let dx = as_quantity(&items[0]);
    assert_eq!(dx.dim, Dimension::LENGTH);
    assert_rel(dx.value.re(), 12.0, 1e-8);
    let dy = as_quantity(&items[1]);
    assert_eq!(dy.dim, Dimension::LENGTH.powi(2));
    assert_rel(dy.value.re(), 4.0, 1e-8);

    assert!(matches!(
        env.eval(&Expr::gradient(Vec::<String>::new(), ident("x"))),
        Err(ValueError::InvalidArgument(_))
    ));
    assert!(matches!(
        env.eval(&Expr::gradient(["x", "x"], ident("x"))),
        Err(ValueError::InvalidArgument(_))
    ));
    assert_eq!(
        env.eval(&Expr::gradient(["missing"], ident("missing"))),
        Err(ValueError::UndefinedVariable("missing".to_string()))
    );
}

#[test]
fn limits_cover_finite_one_two_sided_and_infinite_targets() {
    let sin_over_x = divide(sin_x(), ident("x"));
    for direction in [
        LimitDirection::Left,
        LimitDirection::Right,
        LimitDirection::TwoSided,
    ] {
        let expr = Expr::limit("x", finite(0.0), direction, sin_over_x.clone());
        let value = Environment::new().eval(&expr).unwrap();
        assert_rel(as_f64(&value), 1.0, 1e-8);
    }

    let rational = divide(
        Expr::Binary {
            op: BinOp::Sub,
            lhs: Box::new(power(ident("x"), 2.0)),
            rhs: Box::new(Expr::Number(1.0)),
        },
        Expr::Binary {
            op: BinOp::Sub,
            lhs: Box::new(ident("x")),
            rhs: Box::new(Expr::Number(1.0)),
        },
    );
    let expr = Expr::limit("x", finite(1.0), LimitDirection::TwoSided, rational);
    assert_rel(as_f64(&Environment::new().eval(&expr).unwrap()), 2.0, 1e-8);

    let zero_abs = Expr::limit(
        "x",
        finite(0.0),
        LimitDirection::TwoSided,
        Expr::Call {
            name: "abs".to_string(),
            args: vec![ident("x")],
        },
    );
    assert_rel(
        as_f64(&Environment::new().eval(&zero_abs).unwrap()),
        0.0,
        1e-10,
    );

    let inverse = divide(Expr::Number(1.0), ident("x"));
    let positive_infinity = Expr::limit(
        "x",
        CalculusBound::PosInfinity,
        LimitDirection::Right,
        inverse,
    );
    assert_rel(
        as_f64(&Environment::new().eval(&positive_infinity).unwrap()),
        0.0,
        1e-10,
    );

    let decaying_oscillation = Expr::limit(
        "x",
        CalculusBound::PosInfinity,
        LimitDirection::Right,
        divide(sin_x(), ident("x")),
    );
    assert_rel(
        as_f64(&Environment::new().eval(&decaying_oscillation).unwrap()),
        0.0,
        1e-8,
    );

    let negative_infinity = Expr::limit(
        "x",
        CalculusBound::NegInfinity,
        LimitDirection::Left,
        divide(Expr::Number(1.0), ident("x")),
    );
    assert_rel(
        as_f64(&Environment::new().eval(&negative_infinity).unwrap()),
        0.0,
        1e-10,
    );
}

#[test]
fn limit_diagnostics_report_discontinuities_and_non_convergence() {
    let step = Expr::Call {
        name: "if".to_string(),
        args: vec![
            Expr::Compare {
                op: CompareOp::Lt,
                lhs: Box::new(ident("x")),
                rhs: Box::new(Expr::Number(0.0)),
            },
            Expr::Number(-1.0),
            Expr::Number(1.0),
        ],
    };
    let right = Expr::limit("x", finite(0.0), LimitDirection::Right, step.clone());
    assert_rel(
        as_f64(&Environment::new().eval(&right).unwrap()),
        1.0,
        1e-10,
    );
    let left = Expr::limit("x", finite(0.0), LimitDirection::Left, step.clone());
    assert_rel(
        as_f64(&Environment::new().eval(&left).unwrap()),
        -1.0,
        1e-10,
    );
    let both = Expr::limit("x", finite(0.0), LimitDirection::TwoSided, step);
    assert!(matches!(
        Environment::new().eval(&both),
        Err(ValueError::ConvergenceFailure(_))
    ));

    let oscillating = Expr::Call {
        name: "sin".to_string(),
        args: vec![divide(Expr::Number(1.0), ident("x"))],
    };
    let limit = Expr::limit("x", finite(0.0), LimitDirection::TwoSided, oscillating);
    assert!(matches!(
        Environment::new().eval(&limit),
        Err(ValueError::ConvergenceFailure(_))
    ));

    let divergent = Expr::limit(
        "x",
        finite(0.0),
        LimitDirection::Right,
        divide(Expr::Number(1.0), ident("x")),
    );
    assert!(matches!(
        Environment::new().eval(&divergent),
        Err(ValueError::ConvergenceFailure(_))
    ));
}

#[test]
fn divergent_and_singular_integrals_hit_caps_with_diagnostics() {
    let divergent = Expr::integral(
        "x",
        finite(0.0),
        finite(1.0),
        power(ident("x"), -2.0),
        IntegrationAlgorithm::AdaptiveGaussKronrod,
    );
    assert!(matches!(
        Environment::new().eval(&divergent),
        Err(ValueError::ConvergenceFailure(_))
    ));

    let romberg_divergent = Expr::integral(
        "x",
        finite(0.0),
        finite(1.0),
        power(ident("x"), -1.0),
        IntegrationAlgorithm::Romberg,
    );
    assert!(matches!(
        Environment::new().eval(&romberg_divergent),
        Err(ValueError::ConvergenceFailure(_))
    ));
}

#[test]
fn tolerance_sentinels_and_error_paths_propagate_honestly() {
    let mut env = Environment::new();
    env.define("x", real(1.0));
    env.define("TOL", real(DEFAULT_TOLERANCE));
    let derivative = Expr::derivative("x", 1, power(ident("x"), 3.0));
    assert_rel(as_f64(&env.eval(&derivative).unwrap()), 3.0, 1e-9);

    env.define("TOL", real(0.0));
    assert!(matches!(
        env.eval(&derivative),
        Err(ValueError::InvalidArgument(_))
    ));
    env.define("TOL", real(DEFAULT_TOLERANCE));

    let zero_division = Expr::derivative("x", 1, divide(Expr::Number(1.0), Expr::Number(0.0)));
    assert_eq!(env.eval(&zero_division), Err(ValueError::DivisionByZero));

    let mut sentinel_env = Environment::new();
    sentinel_env.define("x", Value::Undefined);
    assert_eq!(
        sentinel_env.eval(&Expr::derivative("x", 1, ident("x"))),
        Ok(Value::Undefined)
    );

    let mut error_env = Environment::new();
    error_env.define("x", real(1.0));
    error_env.define("bad", Value::Error(Box::new(ValueError::DivisionByZero)));
    let integral = Expr::integral(
        "x",
        finite(0.0),
        finite(1.0),
        ident("bad"),
        IntegrationAlgorithm::AdaptiveGaussKronrod,
    );
    assert_eq!(
        error_env.eval(&integral),
        Ok(Value::Error(Box::new(ValueError::DivisionByZero)))
    );
}

#[test]
fn calculus_ast_nodes_are_cloneable_and_statement_evaluable() {
    let expr = Expr::derivative("x", 2, power(ident("x"), 3.0));
    assert_eq!(expr.clone(), expr);
    let mut env = env_with_x(2.0);
    let value = env.exec(&Statement::Evaluate(expr.clone())).unwrap();
    assert_rel(as_f64(&value), 12.0, 1e-9);
    assert_eq!(
        expr,
        Expr::Derivative {
            var: "x".to_string(),
            order: 2,
            body: Box::new(power(ident("x"), 3.0)),
        }
    );
}
