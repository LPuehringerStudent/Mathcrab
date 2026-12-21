//! WP-30 calculus tests: differentiation, integration, series and limits.

mod common;

use common::{assert_canonical, assert_derivative_numeric, eval_at, parse, render, simpson};
use mathcrab_symbolic::{
    AtomicCancel, Condition, DomainError, LimitDirection, LimitResult, NoCancel, SymbolicBudget,
    SymbolicContext, SymbolicError, SymbolicExpr, parse_command,
};

fn x() -> mathcrab_symbolic::Symbol {
    mathcrab_symbolic::Symbol::new("x")
}

fn diff(expr: &str) -> SymbolicExpr {
    let context = SymbolicContext::default();
    context
        .differentiate(&parse(expr), &x(), 1, &NoCancel)
        .unwrap_or_else(|error| panic!("differentiate {expr}: {error}"))
}

fn integrate(expr: &str) -> SymbolicExpr {
    let context = SymbolicContext::default();
    context
        .integrate(&parse(expr), &x(), None, None, &NoCancel)
        .unwrap_or_else(|error| panic!("integrate {expr}: {error}"))
}

#[test]
fn differentiation_sums_products_quotients_and_powers() {
    assert_canonical(&diff("x^3"), "3*x^2");
    assert_canonical(&diff("x^2 + 5*x - 7"), "2*x + 5");
    assert_canonical(&diff("(x^2 + 1)*(x - 2)"), "3*x^2 - 4*x + 1");
    let simple_quotient = diff("x/(x + 1)");
    for sample in [0.2, 0.9, 2.1] {
        assert_derivative_numeric(&parse("x/(x + 1)"), &simple_quotient, "x", sample);
    }
    let quotient = diff("(x^2 + 1)/(x - 1)");
    for sample in [0.4, 0.7, 1.7, 2.3] {
        assert_derivative_numeric(&parse("(x^2 + 1)/(x - 1)"), &quotient, "x", sample);
    }
    assert_canonical(&diff("x^y"), "y*x^(-1 + y)");
    assert_canonical(&diff("2^x"), "ln(2)*2^x");
    assert_canonical(&diff("x^x"), "x^x*(ln(x) + 1)");
}

#[test]
fn differentiation_elementary_functions_and_chain_rule() {
    let table = [
        ("sin(x)", "cos(x)"),
        ("cos(x)", "-sin(x)"),
        ("tan(x)", "cos(x)^(-2)"),
        ("cot(x)", "-sin(x)^(-2)"),
        ("sec(x)", "sec(x)*tan(x)"),
        ("csc(x)", "-csc(x)*cot(x)"),
        ("asin(x)", "sqrt(1 - x^2)^(-1)"),
        ("acos(x)", "-sqrt(1 - x^2)^(-1)"),
        ("atan(x)", "(1 + x^2)^(-1)"),
        ("sinh(x)", "cosh(x)"),
        ("cosh(x)", "sinh(x)"),
        ("tanh(x)", "cosh(x)^(-2)"),
        ("asinh(x)", "sqrt(1 + x^2)^(-1)"),
        ("acosh(x)", "sqrt(-1 + x^2)^(-1)"),
        ("atanh(x)", "(1 - x^2)^(-1)"),
        ("exp(x)", "exp(x)"),
        ("ln(x)", "x^(-1)"),
        ("log10(x)", "(ln(10)*x)^(-1)"),
        ("log2(x)", "(ln(2)*x)^(-1)"),
        ("sqrt(x)", "(2*sqrt(x))^(-1)"),
        ("cbrt(x)", "(3*cbrt(x)^2)^(-1)"),
        ("abs(x)", "sign(x)"),
        ("x^y", "y*x^(-1 + y)"),
        ("e^x", "e^x"),
    ];
    for (input, expected) in table {
        assert_canonical(&diff(input), expected);
    }
    assert_canonical(&diff("exp(x^2)"), "2*x*exp(x^2)");
    assert_canonical(&diff("sin(x^2)"), "2*x*cos(x^2)");
    assert_canonical(&diff("ln(sin(x))"), "cos(x)*sin(x)^(-1)");
    assert_canonical(&diff("sin(x)^2 + cos(x)^2"), "0");
    assert_canonical(&diff("atan2(x, 1)"), "(1 + x^2)^(-1)");
}

#[test]
fn partial_derivatives_higher_orders_and_conditions() {
    let context = SymbolicContext::default();
    let expression = parse("x^2*y + y^3");
    let dx = context
        .differentiate(
            &expression,
            &mathcrab_symbolic::Symbol::new("x"),
            1,
            &NoCancel,
        )
        .unwrap();
    let dy = context
        .differentiate(
            &expression,
            &mathcrab_symbolic::Symbol::new("y"),
            1,
            &NoCancel,
        )
        .unwrap();
    assert_canonical(&dx, "2*x*y");
    assert_canonical(&dy, "3*y^2 + x^2");
    let second = context
        .differentiate(&parse("x^4"), &x(), 2, &NoCancel)
        .unwrap();
    assert_canonical(&second, "12*x^2");
    let zeroth = context
        .differentiate(&parse("x^2 + 1"), &x(), 0, &NoCancel)
        .unwrap();
    assert_canonical(&zeroth, "x^2 + 1");
    let detailed = context
        .differentiate_detailed(&parse("ln(x)"), &x(), 1, &NoCancel)
        .unwrap();
    assert_canonical(&detailed.expr, "x^(-1)");
    assert!(
        detailed
            .conditions
            .contains(&Condition::NonZero(SymbolicExpr::symbol("x")))
    );
    let clean = context
        .differentiate_detailed(&parse("x^3"), &x(), 1, &NoCancel)
        .unwrap();
    assert!(clean.conditions.is_empty());
    let negative_power = context
        .differentiate_detailed(&parse("x^(-1)"), &x(), 1, &NoCancel)
        .unwrap();
    assert_canonical(&negative_power.expr, "-x^(-2)");
    assert!(
        negative_power
            .conditions
            .contains(&Condition::NonZero(SymbolicExpr::symbol("x")))
    );
}

#[test]
fn differentiation_numeric_cross_checks_and_errors() {
    let original = parse("sin(x)*exp(-x/2) + ln(1 + x^2)");
    let derivative = diff("sin(x)*exp(-x/2) + ln(1 + x^2)");
    for sample in [-1.2, -0.3, 0.5, 1.4, 2.2] {
        assert_derivative_numeric(&original, &derivative, "x", sample);
    }
    let context = SymbolicContext::default();
    assert!(matches!(
        context.differentiate(&parse("f(x)"), &x(), 1, &NoCancel),
        Err(SymbolicError::Unsupported {
            operation: "diff",
            ..
        })
    ));
    assert!(matches!(
        context.differentiate(&parse("floor(x)"), &x(), 1, &NoCancel),
        Err(SymbolicError::Unsupported {
            operation: "diff",
            ..
        })
    ));
    let budget = SymbolicBudget {
        max_derivative_order: 2,
        ..SymbolicBudget::default()
    };
    let limited = SymbolicContext::new(budget);
    assert!(matches!(
        limited.differentiate(&parse("x^4"), &x(), 3, &NoCancel),
        Err(SymbolicError::LimitExceeded {
            kind: mathcrab_symbolic::LimitKind::DerivativeOrder,
            ..
        })
    ));
    let cancel = AtomicCancel::new();
    cancel.cancel();
    assert_eq!(
        context.differentiate(&parse("x^2"), &x(), 1, &cancel),
        Err(SymbolicError::Cancelled)
    );
}

#[test]
fn integration_table_and_elementary_formulae() {
    let table = [
        ("x^2", "1/3*x^3"),
        ("x", "1/2*x^2"),
        ("1/x", "ln(abs(x))"),
        ("1/x^2", "-x^(-1)"),
        ("5", "5*x"),
        ("exp(2*x)", "1/2*exp(2*x)"),
        ("sin(3*x)", "-1/3*cos(3*x)"),
        ("cos(x/2)", "2*sin(1/2*x)"),
        ("tan(x)", "-ln(abs(cos(x)))"),
        ("sec(x)", "ln(abs(tan(x) + sec(x)))"),
        ("sec(x)^2", "tan(x)"),
        ("csc(x)^2", "-cot(x)"),
        ("sinh(x)", "cosh(x)"),
        ("cosh(x)", "sinh(x)"),
        ("tanh(x)", "ln(cosh(x))"),
        ("ln(x)", "x*ln(x) - x"),
        ("atan(x)", "x*atan(x) - 1/2*ln(1 + x^2)"),
        ("asin(x)", "x*asin(x) + sqrt(1 - x^2)"),
        ("sqrt(x)", "2/3*x^(3/2)"),
        ("e^x", "e^x"),
        ("2^x", "ln(2)^(-1)*2^x"),
        ("sin(x)^2", "1/2*x - 1/2*sin(x)*cos(x)"),
        ("cos(x)^2", "1/2*x + 1/2*sin(x)*cos(x)"),
        ("exp(x)*sin(x)", "1/2*exp(x)*(sin(x) - cos(x))"),
    ];
    for (input, expected) in table {
        assert_canonical(&integrate(input), expected);
    }
}

#[test]
fn integration_substitution_by_parts_and_rationals() {
    let cases = [
        "2*x*cos(x^2)",
        "sin(x)*cos(x)",
        "x*exp(x)",
        "x^2*sin(x)",
        "x*ln(x)",
        "1/(x*ln(x))",
        "1/(x^2 + 1)",
        "x/(x^2 + 1)",
        "1/(x + 1)^2",
        "1/((x - 1)*(x + 1))",
        "1/(x^2 + 1)^2",
        "x^2/(x + 1)",
        "1/(x^2 - 1)",
    ];
    let context = SymbolicContext::default();
    for input in cases {
        let original = parse(input);
        let antiderivative = context
            .integrate(&original, &x(), None, None, &NoCancel)
            .unwrap_or_else(|error| panic!("integrate {input}: {error}"));
        for sample in [0.3, 0.7, 1.4, 2.1] {
            let denominator_zero = input.contains("x - 1") && sample == 1.0;
            if denominator_zero {
                continue;
            }
            assert_derivative_numeric(&antiderivative, &original, "x", sample);
        }
    }
    assert_canonical(&integrate("2*x*cos(x^2)"), "sin(x^2)");
    assert_canonical(&integrate("x*exp(x)"), "x*exp(x) - exp(x)");
    assert_canonical(&integrate("1/(x^2 + 1)"), "atan(x)");
    let detailed = context
        .integrate_detailed(&parse("1/x"), &x(), None, None, &NoCancel)
        .unwrap();
    assert!(
        detailed
            .conditions
            .contains(&Condition::NonZero(SymbolicExpr::symbol("x")))
    );
}

#[test]
fn definite_integrals_ftc_and_discontinuity_checks() {
    let context = SymbolicContext::default();
    let cases = [
        ("x", "0", "1", 0.5),
        ("x^2", "0", "1", 1.0 / 3.0),
        ("sin(x)", "0", "pi", 2.0),
        ("1/x", "1", "2", 2.0_f64.ln()),
        ("1/(x^2 + 1)", "0", "1", std::f64::consts::FRAC_PI_4),
        ("exp(x)", "0", "1", std::f64::consts::E - 1.0),
    ];
    for (expr, lower, upper, expected) in cases {
        let result = context
            .integrate(
                &parse(expr),
                &x(),
                Some(&parse(lower)),
                Some(&parse(upper)),
                &NoCancel,
            )
            .unwrap_or_else(|error| panic!("definite integrate {expr}: {error}"));
        let actual = eval_at(&result, "x", 0.0);
        assert!(
            (actual - expected).abs() < 1.0e-10,
            "definite integral of {expr} = {actual}, expected {expected}"
        );
    }
    let numeric = context.integrate(&parse("exp(-x^2)"), &x(), None, None, &NoCancel);
    assert!(numeric.is_err());
    let symbolic_definite = context
        .integrate(
            &parse("x^2*sin(x)"),
            &x(),
            Some(&parse("0")),
            Some(&parse("1")),
            &NoCancel,
        )
        .unwrap();
    let symbolic_value = eval_at(&symbolic_definite, "x", 0.0);
    let reference = simpson(|value| value * value * value.sin(), 0.0, 1.0, 200);
    assert!((symbolic_value - reference).abs() < 1.0e-8);

    for (expr, lower, upper) in [
        ("1/x", "-1", "1"),
        ("1/(x - 1)", "0", "2"),
        ("1/x^2", "-1", "1"),
    ] {
        let result = context.integrate(
            &parse(expr),
            &x(),
            Some(&parse(lower)),
            Some(&parse(upper)),
            &NoCancel,
        );
        assert!(
            matches!(result, Err(SymbolicError::Unsupported { .. })),
            "expected discontinuity rejection for {expr}, got {result:?}"
        );
    }
    assert!(matches!(
        context.integrate(&parse("x"), &x(), Some(&parse("0")), None, &NoCancel),
        Err(SymbolicError::InvalidInput { .. })
    ));
    assert!(matches!(
        context.integrate(
            &parse("x"),
            &x(),
            Some(&parse("x")),
            Some(&parse("1")),
            &NoCancel
        ),
        Err(SymbolicError::InvalidInput { .. })
    ));
}

#[test]
fn integration_unsupported_and_bounded() {
    let context = SymbolicContext::default();
    for input in [
        "exp(x^2)",
        "sin(x)/x",
        "ln(ln(x))",
        "exp(x)/x",
        "sin(x)^3",
        "sin(x)/(1 + x^2)",
    ] {
        let result = context.integrate(&parse(input), &x(), None, None, &NoCancel);
        assert!(
            matches!(
                result,
                Err(SymbolicError::Unsupported {
                    operation: "integrate",
                    ..
                })
            ),
            "expected Unsupported for {input}, got {result:?}"
        );
    }
    assert!(matches!(
        context.integrate(&parse("f(x)"), &x(), None, None, &NoCancel),
        Err(SymbolicError::Unsupported {
            operation: "integrate",
            ..
        })
    ));
    let cancel = AtomicCancel::new();
    cancel.cancel();
    assert_eq!(
        context.integrate(&parse("x^2"), &x(), None, None, &cancel),
        Err(SymbolicError::Cancelled)
    );
}

#[test]
fn series_taylor_maclaurin_laurent_and_metadata() {
    let context = SymbolicContext::default();
    let series = |input: &str, point: &str, order: u32| {
        let result = context
            .series(&parse(input), &x(), &parse(point), order, &NoCancel)
            .unwrap_or_else(|error| panic!("series {input}: {error}"));
        (result.polynomial, result.order)
    };
    let (polynomial, order) = series("exp(x)", "0", 3);
    assert_canonical(&polynomial, "1 + x + 1/2*x^2 + 1/6*x^3");
    assert_eq!(order, 4);
    let (polynomial, order) = series("sin(x)", "0", 5);
    assert_canonical(&polynomial, "x - 1/6*x^3 + 1/120*x^5");
    assert_eq!(order, 6);
    let (polynomial, _) = series("cos(x)", "0", 4);
    assert_canonical(&polynomial, "1 - 1/2*x^2 + 1/24*x^4");
    let (polynomial, _) = series("ln(1 + x)", "0", 4);
    assert_canonical(&polynomial, "x - 1/2*x^2 + 1/3*x^3 - 1/4*x^4");
    let (polynomial, _) = series("1/(1 - x)", "0", 4);
    assert_canonical(&polynomial, "1 + x + x^2 + x^3 + x^4");
    let (polynomial, _) = series("1/(x^2 + 1)", "0", 4);
    assert_canonical(&polynomial, "1 - x^2 + x^4");
    let (polynomial, _) = series("sqrt(1 + x)", "0", 3);
    assert_canonical(&polynomial, "1 + 1/2*x - 1/8*x^2 + 1/16*x^3");
    let (polynomial, _) = series("1/x", "0", 2);
    assert_canonical(&polynomial, "1/x");
    let (polynomial, _) = series("1/x^2 + x", "0", 2);
    assert_canonical(&polynomial, "x + 1/x^2");
    let (polynomial, order) = series("x^2 + 3*x + 1", "2", 2);
    assert_canonical(&polynomial, "11 + 7*(x - 2) + (x - 2)^2");
    assert_eq!(order, 3);
    let (polynomial, _) = series("exp(x)", "1", 2);
    for sample in [-0.2, 0.0, 0.2] {
        let left = eval_at(&parse("exp(x)"), "x", 1.0 + sample);
        let right = eval_at(&polynomial, "x", 1.0 + sample);
        assert!((left - right).abs() < 0.03);
    }
    let (polynomial, _) = series("e^x", "0", 3);
    assert_canonical(&polynomial, "1 + x + 1/2*x^2 + 1/6*x^3");
    let (polynomial, _) = series("tan(x)", "0", 5);
    for sample in [-0.2, 0.2] {
        let original = eval_at(&parse("tan(x)"), "x", sample);
        let approximated = eval_at(&polynomial, "x", sample);
        assert!((original - approximated).abs() < 1.0e-4);
    }
}

#[test]
fn series_errors_and_bounds() {
    let context = SymbolicContext::default();
    assert!(matches!(
        context.series(&parse("sqrt(x)"), &x(), &parse("0"), 3, &NoCancel),
        Err(SymbolicError::Unsupported {
            operation: "series",
            ..
        })
    ));
    let budget = SymbolicBudget {
        max_series_order: 2,
        ..SymbolicBudget::default()
    };
    let limited = SymbolicContext::new(budget);
    assert!(matches!(
        limited.series(&parse("exp(x)"), &x(), &parse("0"), 3, &NoCancel),
        Err(SymbolicError::LimitExceeded {
            kind: mathcrab_symbolic::LimitKind::SeriesOrder,
            ..
        })
    ));
    assert!(matches!(
        context.series(&parse("x^2"), &x(), &parse("x"), 2, &NoCancel),
        Err(SymbolicError::InvalidInput { .. })
    ));
    let cancel = AtomicCancel::new();
    cancel.cancel();
    assert_eq!(
        context.series(&parse("exp(x)"), &x(), &parse("0"), 3, &cancel),
        Err(SymbolicError::Cancelled)
    );
}

#[test]
fn limits_finite_removable_and_continuous() {
    let context = SymbolicContext::default();
    let limit = |input: &str, point: &str, direction: LimitDirection| {
        context
            .limit(&parse(input), &x(), &parse(point), direction, &NoCancel)
            .unwrap_or_else(|error| panic!("limit {input}: {error}"))
    };
    assert_eq!(
        limit("x^2 + 1", "2", LimitDirection::Both),
        LimitResult::Finite(parse("5"))
    );
    assert_eq!(
        limit("sin(x)/x", "0", LimitDirection::Both),
        LimitResult::Finite(parse("1"))
    );
    assert_eq!(
        limit("(1 - cos(x))/x^2", "0", LimitDirection::Both),
        LimitResult::Finite(parse("1/2"))
    );
    assert_eq!(
        limit("(x^2 - 1)/(x - 1)", "1", LimitDirection::Both),
        LimitResult::Finite(parse("2"))
    );
    assert_eq!(
        limit("(1 + 1/x)^x", "infinity", LimitDirection::Both),
        LimitResult::Finite(parse("e"))
    );
    assert_eq!(
        limit("sin(x)/x", "0", LimitDirection::Right),
        LimitResult::Finite(parse("1"))
    );
    assert_eq!(
        limit("sin(x)/x", "0", LimitDirection::Left),
        LimitResult::Finite(parse("1"))
    );
    assert_eq!(
        limit("abs(x)/x", "0", LimitDirection::Right),
        LimitResult::Finite(parse("1"))
    );
    assert_eq!(
        limit("abs(x)/x", "0", LimitDirection::Left),
        LimitResult::Finite(parse("-1"))
    );
    assert_eq!(
        limit("abs(x)/x", "0", LimitDirection::Both),
        LimitResult::DoesNotExist
    );
    assert_eq!(
        limit("ln(x)", "0", LimitDirection::Right),
        LimitResult::NegativeInfinity
    );
    assert_eq!(
        limit("ln(x)", "0", LimitDirection::Both),
        LimitResult::DoesNotExist
    );
}

#[test]
fn limits_poles_and_infinity_asymptotics() {
    let context = SymbolicContext::default();
    let limit = |input: &str, point: &str, direction: LimitDirection| {
        context
            .limit(&parse(input), &x(), &parse(point), direction, &NoCancel)
            .unwrap_or_else(|error| panic!("limit {input}: {error}"))
    };
    assert_eq!(
        limit("1/x", "0", LimitDirection::Right),
        LimitResult::PositiveInfinity
    );
    assert_eq!(
        limit("1/x", "0", LimitDirection::Left),
        LimitResult::NegativeInfinity
    );
    assert_eq!(
        limit("1/x", "0", LimitDirection::Both),
        LimitResult::DoesNotExist
    );
    assert_eq!(
        limit("1/x^2", "0", LimitDirection::Both),
        LimitResult::PositiveInfinity
    );
    assert_eq!(
        limit("-1/x^2", "0", LimitDirection::Both),
        LimitResult::NegativeInfinity
    );
    assert_eq!(
        limit("(x + 1)/(x - 1)", "1", LimitDirection::Right),
        LimitResult::PositiveInfinity
    );
    assert_eq!(
        limit("(x + 1)/(x - 1)", "1", LimitDirection::Left),
        LimitResult::NegativeInfinity
    );
    assert_eq!(
        limit("tan(x)", "pi/2", LimitDirection::Left),
        LimitResult::PositiveInfinity
    );
    assert_eq!(
        limit("tan(x)", "pi/2", LimitDirection::Right),
        LimitResult::NegativeInfinity
    );
    assert_eq!(
        limit("(x^2 + 1)/(x^2 - 1)", "infinity", LimitDirection::Both),
        LimitResult::Finite(parse("1"))
    );
    assert_eq!(
        limit("(x^3 + 1)/(x^2 - 1)", "infinity", LimitDirection::Both),
        LimitResult::PositiveInfinity
    );
    assert_eq!(
        limit("x", "infinity", LimitDirection::Both),
        LimitResult::PositiveInfinity
    );
    assert_eq!(
        limit("x", "-infinity", LimitDirection::Both),
        LimitResult::NegativeInfinity
    );
    assert_eq!(
        limit("1/x", "infinity", LimitDirection::Both),
        LimitResult::Finite(parse("0"))
    );
    assert_eq!(
        limit("exp(x)", "infinity", LimitDirection::Both),
        LimitResult::PositiveInfinity
    );
    assert_eq!(
        limit("exp(-x)", "infinity", LimitDirection::Both),
        LimitResult::Finite(parse("0"))
    );
    assert_eq!(
        limit("ln(x)", "infinity", LimitDirection::Both),
        LimitResult::PositiveInfinity
    );
    assert_eq!(
        limit("x*exp(-x)", "infinity", LimitDirection::Both),
        LimitResult::Finite(parse("0"))
    );
    assert_eq!(
        limit("sqrt(x^2 + 1) - x", "infinity", LimitDirection::Both),
        LimitResult::Finite(parse("0"))
    );
    assert_eq!(
        limit("sin(x)", "infinity", LimitDirection::Both),
        LimitResult::DoesNotExist
    );
    assert_eq!(
        limit("exp(1/x)", "0", LimitDirection::Right),
        LimitResult::PositiveInfinity
    );
    assert_eq!(
        limit("exp(1/x)", "0", LimitDirection::Left),
        LimitResult::Finite(parse("0"))
    );
    assert_eq!(
        limit("exp(1/x)", "0", LimitDirection::Both),
        LimitResult::DoesNotExist
    );
}

#[test]
fn limit_errors_unsupported_and_command_path() {
    let context = SymbolicContext::default();
    assert!(matches!(
        context.limit(
            &parse("x"),
            &x(),
            &parse("x + 1"),
            LimitDirection::Both,
            &NoCancel
        ),
        Err(SymbolicError::InvalidInput { .. })
    ));
    let mut context = SymbolicContext::default();
    let command = parse_command("limit(sin(x)/x, x, 0)").unwrap();
    let result = context.execute(&command, &NoCancel).unwrap();
    assert_eq!(result.as_expr().map(render), Some("1".to_string()));
    let command = parse_command("limit(1/x, x, 0, right)").unwrap();
    let result = context.execute(&command, &NoCancel).unwrap();
    assert!(matches!(
        result,
        mathcrab_symbolic::CommandResult::Limit(LimitResult::PositiveInfinity)
    ));
    let constant = context
        .limit(
            &parse("1/x"),
            &x(),
            &parse("0"),
            LimitDirection::Both,
            &NoCancel,
        )
        .unwrap();
    assert!(!matches!(constant, LimitResult::Finite(_)));
    let _ = DomainError::DivisionByZero;
}
