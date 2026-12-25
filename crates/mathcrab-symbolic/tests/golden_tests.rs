//! Golden algebra, keyword and round-trip vectors for RFC 0004 WP-S0/WP-S1.

use mathcrab_symbolic::{
    AtomicCancel, CombineKind, Condition, Domain, ExactRational, NoCancel, Sign, Symbol,
    SymbolicBudget, SymbolicContext, SymbolicError, SymbolicExpr, combine, expand, factor, float,
    normalize, parfrac, parse_command, parse_symbolic, render_canonical, render_command,
    substitute,
};
use mathcrab_units::Dimension;

fn parse(input: &str) -> SymbolicExpr {
    parse_symbolic(input).unwrap_or_else(|error| panic!("parse '{input}' failed: {error}"))
}

fn render(input: &str) -> String {
    render_canonical(&parse(input))
}

fn assert_canonical(actual: &SymbolicExpr, expected: &str) {
    let expected_expr = parse(expected);
    assert_eq!(
        actual,
        &expected_expr,
        "expected '{}' but got '{}'",
        render_canonical(&expected_expr),
        render_canonical(actual)
    );
}

#[test]
fn exact_decimal_parsing_and_simplification() {
    let expr = parse("0.1 + 0.2");
    assert_canonical(&expr, "3/10");
    assert_eq!(render_canonical(&expr), "3/10");
    assert_eq!(render("1.5e-3"), "3/2000");
    assert_eq!(render("0.1"), "1/10");
    let context = SymbolicContext::default();
    let simplified = context.simplify(&parse("0.1 + 0.2"), &NoCancel).unwrap();
    assert_canonical(&simplified.expr, "3/10");
    assert!(simplified.conditions.is_empty());
}

#[test]
fn approximate_values_never_become_exact() {
    let approx = parse("approx(0.1)");
    assert!(matches!(approx, SymbolicExpr::Approx(_)));
    let context = SymbolicContext::default();
    let sum = context
        .simplify(&parse("approx(0.1) + approx(0.2)"), &NoCancel)
        .unwrap();
    assert!(matches!(sum.expr, SymbolicExpr::Approx(_)));
    assert_ne!(sum.expr, parse("3/10"));
    let mixed = context
        .simplify(&parse("1 + approx(0.5)"), &NoCancel)
        .unwrap();
    assert!(matches!(mixed.expr, SymbolicExpr::Approx(_)));
    assert_eq!(render_canonical(&mixed.expr), "approx(1.5)");
    assert!(SymbolicExpr::approx(f64::NAN).is_err());
    assert!(SymbolicExpr::approx(f64::INFINITY).is_err());
}

#[test]
fn like_terms_and_identities() {
    let context = SymbolicContext::default();
    let simplified = context
        .simplify(&parse("2*x + 3*x - x"), &NoCancel)
        .unwrap();
    assert_canonical(&simplified.expr, "4*x");
    assert!(simplified.conditions.is_empty());
    for (input, expected) in [
        ("x + 0", "x"),
        ("x * 1", "x"),
        ("1 * x", "x"),
        ("0 * x", "0"),
        ("2*x + 3*x", "5*x"),
    ] {
        let result = context.simplify(&parse(input), &NoCancel).unwrap();
        assert_canonical(&result.expr, expected);
    }
}

#[test]
fn cancellation_and_zero_power_guards() {
    let context = SymbolicContext::default();
    let cancelled = context.simplify(&parse("x/x"), &NoCancel).unwrap();
    assert_eq!(cancelled.expr, SymbolicExpr::integer(1).unwrap());
    assert_eq!(
        cancelled.conditions,
        vec![Condition::NonZero(SymbolicExpr::symbol("x"))]
    );

    let mut with_assumption = context.clone();
    with_assumption.assume_nonzero(&Symbol::new("x")).unwrap();
    let cancelled_assumed = with_assumption.simplify(&parse("x/x"), &NoCancel).unwrap();
    assert_eq!(cancelled_assumed.expr, SymbolicExpr::integer(1).unwrap());
    assert!(cancelled_assumed.conditions.is_empty());

    let zero_power = context.simplify(&parse("x^0"), &NoCancel).unwrap();
    assert_eq!(zero_power.expr, SymbolicExpr::integer(1).unwrap());
    assert_eq!(
        zero_power.conditions,
        vec![Condition::NonZero(SymbolicExpr::symbol("x"))]
    );
    let zero_power_assumed = with_assumption.simplify(&parse("x^0"), &NoCancel).unwrap();
    assert_eq!(zero_power_assumed.expr, SymbolicExpr::integer(1).unwrap());
    assert!(zero_power_assumed.conditions.is_empty());

    let identical = context
        .simplify(&parse("(x - 1)/(x - 1)"), &NoCancel)
        .unwrap();
    assert_eq!(identical.expr, SymbolicExpr::integer(1).unwrap());
    assert_eq!(
        identical.conditions,
        vec![Condition::NonZero(parse("x - 1"))]
    );
    let identical_assumed = excluded_like(&context, "(x - 1)/(x - 1)", "x != 1");
    assert!(identical_assumed.conditions.is_empty());

    let rational = context
        .simplify(&parse("(x^2 - 1)/(x - 1)"), &NoCancel)
        .unwrap();
    assert_canonical(&rational.expr, "x + 1");
    assert_eq!(
        rational.conditions,
        vec![Condition::NotEqual {
            lhs: SymbolicExpr::symbol("x"),
            rhs: SymbolicExpr::integer(1).unwrap(),
        }]
    );

    let mut excluded = context.clone();
    excluded.assume_str("x != 1").unwrap();
    let discharged = excluded
        .simplify(&parse("(x^2 - 1)/(x - 1)"), &NoCancel)
        .unwrap();
    assert_canonical(&discharged.expr, "x + 1");
    assert!(discharged.conditions.is_empty());
}

fn excluded_like(
    context: &SymbolicContext,
    input: &str,
    assumption: &str,
) -> mathcrab_symbolic::Simplification {
    let mut assumed = context.clone();
    assumed.assume_str(assumption).unwrap();
    assumed.simplify(&parse(input), &NoCancel).unwrap()
}

#[test]
fn expand_and_factor_vectors() {
    let context = SymbolicContext::default();
    let expanded = context.expand(&parse("(x + 1)^2"), &NoCancel).unwrap();
    assert_canonical(&expanded, "x^2 + 2*x + 1");
    let factored = context.factor(&parse("x^2 - 1"), &NoCancel).unwrap();
    assert_canonical(&factored, "(x - 1)*(x + 1)");
    let factored = context.factor(&parse("2*x^2 - 2"), &NoCancel).unwrap();
    assert_canonical(&factored, "2*(x - 1)*(x + 1)");
    let factored = context
        .factor(&parse("x^3 - 3*x^2 + 3*x - 1"), &NoCancel)
        .unwrap();
    assert_canonical(&factored, "(x - 1)^3");
    let factored = context.factor(&parse("x^2 + 1"), &NoCancel).unwrap();
    assert_canonical(&factored, "x^2 + 1");
    // Free-function conveniences.
    assert_eq!(expand(&parse("(x + 1)^2")).unwrap(), expanded);
    assert_eq!(
        factor(&parse("x^2 - 1")).unwrap(),
        factored_unwrap("x^2 - 1")
    );
}

fn factored_unwrap(input: &str) -> SymbolicExpr {
    factor(&parse(input)).unwrap()
}

#[test]
fn radicals_and_assumptions() {
    let context = SymbolicContext::default();
    let sqrt12 = context.simplify(&parse("sqrt(12)"), &NoCancel).unwrap();
    assert_canonical(&sqrt12.expr, "2*sqrt(3)");
    assert!(sqrt12.conditions.is_empty());

    let default_sqrt = context.simplify(&parse("sqrt(x^2)"), &NoCancel).unwrap();
    assert_canonical(&default_sqrt.expr, "sqrt(x^2)");

    let mut real_context = context.clone();
    real_context
        .assume_domain(&Symbol::new("x"), Domain::Real)
        .unwrap();
    let real_sqrt = real_context
        .simplify(&parse("sqrt(x^2)"), &NoCancel)
        .unwrap();
    assert_canonical(&real_sqrt.expr, "abs(x)");
    assert!(real_sqrt.conditions.is_empty());

    let mut positive_context = context.clone();
    positive_context
        .assume_sign(&Symbol::new("x"), Sign::Positive)
        .unwrap();
    let positive_sqrt = positive_context
        .simplify(&parse("sqrt(x^2)"), &NoCancel)
        .unwrap();
    assert_canonical(&positive_sqrt.expr, "x");
    assert!(positive_sqrt.conditions.is_empty());

    let max_sqrt = context
        .simplify_max(&parse("sqrt(x^2)"), &NoCancel)
        .unwrap();
    assert_canonical(&max_sqrt.expr, "abs(x)");
    assert_eq!(
        max_sqrt.conditions,
        vec![Condition::Real(SymbolicExpr::symbol("x"))]
    );

    let square = context.simplify(&parse("sqrt(x)^2"), &NoCancel).unwrap();
    assert_canonical(&square.expr, "x");
}

#[test]
fn trig_and_log_vectors() {
    let context = SymbolicContext::default();
    let sin = context.simplify(&parse("sin(pi/6)"), &NoCancel).unwrap();
    assert_canonical(&sin.expr, "1/2");
    let cos = context.simplify(&parse("cos(pi/3)"), &NoCancel).unwrap();
    assert_canonical(&cos.expr, "1/2");
    let tan = context.simplify(&parse("tan(pi/4)"), &NoCancel).unwrap();
    assert_canonical(&tan.expr, "1");
    let pythagorean = context
        .simplify(&parse("sin(x)^2 + cos(x)^2"), &NoCancel)
        .unwrap();
    assert_canonical(&pythagorean.expr, "1");

    // ln(exp(0)) = ln(1) = 0; ln(exp(1)) = ln(e) = 1.
    let log_zero = context.simplify(&parse("ln(exp(0))"), &NoCancel).unwrap();
    assert_canonical(&log_zero.expr, "0");
    let log_one = context.simplify(&parse("ln(exp(1))"), &NoCancel).unwrap();
    assert_canonical(&log_one.expr, "1");

    let default_exp_log = context.simplify(&parse("exp(ln(x))"), &NoCancel).unwrap();
    assert_canonical(&default_exp_log.expr, "x");
    assert_eq!(
        default_exp_log.conditions,
        vec![Condition::NonZero(SymbolicExpr::symbol("x"))]
    );
    let mut positive = context.clone();
    positive
        .assume_sign(&Symbol::new("x"), Sign::Positive)
        .unwrap();
    let positive_exp_log = positive.simplify(&parse("exp(ln(x))"), &NoCancel).unwrap();
    assert_canonical(&positive_exp_log.expr, "x");
    assert!(positive_exp_log.conditions.is_empty());
}

#[test]
fn units_preservation_and_errors() {
    let context = SymbolicContext::default();
    let sum = parse("2*unit(\"m\") + 3*unit(\"ft\")");
    match &sum {
        SymbolicExpr::Quantity {
            magnitude,
            dimension,
        } => {
            assert_eq!(*dimension, Dimension::LENGTH);
            assert!(matches!(magnitude.as_ref(), SymbolicExpr::Approx(_)));
        }
        other => panic!("expected quantity, got {other:?}"),
    }
    assert_eq!(context.dimension_of(&sum).unwrap(), Dimension::LENGTH);
    let rendered = render_canonical(&sum);
    assert!(rendered.contains("unit(\"m\")"), "rendered: {rendered}");
    assert_eq!(parse_symbolic(&rendered).unwrap(), sum);

    let mut dimensioned = context.clone();
    dimensioned
        .assume_dimension(&Symbol::new("x"), Dimension::LENGTH)
        .unwrap();
    let twice = dimensioned.canonicalize(&parse("2*x"), &NoCancel).unwrap();
    match &twice {
        SymbolicExpr::Quantity { dimension, .. } => {
            assert_eq!(*dimension, Dimension::LENGTH);
        }
        other => panic!("expected quantity, got {other:?}"),
    }
    assert_eq!(dimensioned.dimension_of(&twice).unwrap(), Dimension::LENGTH);
    let toggled = dimensioned.clone().with_units_in_symbolics(false);
    assert_eq!(
        toggled.canonicalize(&parse("2*x"), &NoCancel).unwrap(),
        parse("2*x")
    );

    let mismatch =
        parse_symbolic("x + 1*unit(\"m\")").and_then(|expr| context.canonicalize(&expr, &NoCancel));
    assert!(matches!(
        mismatch,
        Err(SymbolicError::Domain(
            mathcrab_symbolic::DomainError::DimensionMismatch { .. }
        ))
    ));
    let fractional_root = parse_symbolic("sqrt(unit(\"m\"))")
        .and_then(|expr| context.canonicalize(&expr, &NoCancel))
        .unwrap();
    match fractional_root {
        SymbolicExpr::Quantity { dimension, .. } => {
            assert_eq!(dimension, Dimension::LENGTH.checked_powf(0.5).unwrap());
        }
        other => panic!("expected fractional quantity, got {other:?}"),
    }
    let affine = parse_symbolic("unit(\"°C\")");
    assert!(matches!(
        affine,
        Err(SymbolicError::Domain(
            mathcrab_symbolic::DomainError::AffineQuantityNotSupported
        ))
    ));
    assert!(matches!(
        parse_symbolic("unit(\"degF\") + unit(\"degF\")"),
        Err(SymbolicError::Domain(
            mathcrab_symbolic::DomainError::AffineQuantityNotSupported
        ))
    ));
    // sqrt of an area is valid.
    let area_root = parse("sqrt(unit(\"m^2\"))");
    match area_root {
        SymbolicExpr::Quantity { dimension, .. } => {
            assert_eq!(dimension, Dimension::LENGTH);
        }
        other => panic!("expected quantity, got {other:?}"),
    }
}

#[test]
fn round_trip_canonical_vectors() {
    let expressions = [
        "3/10",
        "-7/3",
        "approx(0.1)",
        "x + 1",
        "x^2 + 2*x + 1",
        "(x - 1)*(x + 1)",
        "2*sqrt(3)",
        "sin(x)^2 + cos(x)^2",
        "1/(x + 1)",
        "(x + 1)^(-2)",
        "f(x, y + 1)",
        "x^y^2",
        "2*x*unit(\"m\")",
        "sqrt(2)/2",
        "-x - 1",
    ];
    for input in expressions {
        let parsed = parse_symbolic(input).unwrap_or_else(|error| panic!("{input}: {error}"));
        let rendered = render_canonical(&parsed);
        let reparsed = parse_symbolic(&rendered)
            .unwrap_or_else(|error| panic!("round-trip '{rendered}' from '{input}': {error}"));
        assert_eq!(
            parsed, reparsed,
            "round-trip mismatch for '{input}' -> '{rendered}'"
        );
    }
}

#[test]
fn command_round_trip() {
    let commands = [
        "simplify(x + 1)",
        "simplify(x + 1, max)",
        "expand((x + 1)^2)",
        "factor(x^2 - 1)",
        "collect(x*y + x, x)",
        "coeffs(x^2 + 3*x + 2, x)",
        "substitute(x + 1, x = 2)",
        "parfrac(1/(x^2 - 1), x)",
        "combine(ln(x) + ln(y), ln)",
        "combine(exp(x)*exp(y), exp)",
        "combine(sin(x)*cos(y), trig)",
        "float(1/3, 5)",
        "explicit(x + y, x, y)",
        "assume(x > 0, x = integer)",
        "solve(2*x + 6 == 0, x)",
        "diff(x^3, x)",
        "diff(x^3, x, 2)",
        "integrate(x^2, x)",
        "integrate(x, x, 0, 1)",
        "series(exp(x), x, 0, 3)",
        "limit(sin(x)/x, x, 0)",
        "limit(1/x, x, 0, right)",
    ];
    for input in commands {
        let parsed = parse_command(input).unwrap_or_else(|error| panic!("{input}: {error}"));
        let rendered = render_command(&parsed);
        let reparsed = parse_command(&rendered)
            .unwrap_or_else(|error| panic!("round-trip '{rendered}' from '{input}': {error}"));
        assert_eq!(
            parsed, reparsed,
            "command round-trip mismatch for '{input}' -> '{rendered}'"
        );
    }
}

#[test]
fn collect_coeffs_substitute_keywords() {
    let context = SymbolicContext::default();
    let collected = context
        .collect(&parse("x*y + x"), Some(&Symbol::new("x")), &NoCancel)
        .unwrap();
    assert_canonical(&collected, "x*(y + 1)");

    let collected = context
        .collect(
            &parse("x^2*y + x*y^2 + x"),
            Some(&Symbol::new("x")),
            &NoCancel,
        )
        .unwrap();
    assert_canonical(&collected, "x*(1 + y^2) + y*x^2");

    let coefficients = context
        .coeffs(
            &parse("3*x^2 - 2*x + 5"),
            Some(&Symbol::new("x")),
            &NoCancel,
        )
        .unwrap();
    assert_eq!(coefficients.len(), 3);
    assert_eq!(coefficients[0], SymbolicExpr::integer(5).unwrap());
    assert_eq!(coefficients[1], SymbolicExpr::integer(-2).unwrap());
    assert_eq!(coefficients[2], SymbolicExpr::integer(3).unwrap());

    let substituted = context
        .substitute(
            &parse("x^2 + 1"),
            &[(SymbolicExpr::symbol("x"), SymbolicExpr::integer(3).unwrap())],
            &NoCancel,
        )
        .unwrap();
    assert_eq!(substituted, SymbolicExpr::integer(10).unwrap());

    let replaced = substitute(
        &parse("x + y"),
        &[(SymbolicExpr::symbol("x"), SymbolicExpr::integer(2).unwrap())],
    )
    .unwrap();
    assert_canonical(&replaced, "2 + y");
    let replacement_expr = parse("y + 1");
    let substituted = context
        .substitute(
            &parse("x^2"),
            &[(SymbolicExpr::symbol("x"), replacement_expr.clone())],
            &NoCancel,
        )
        .unwrap();
    assert_canonical(&substituted, "(y + 1)^2");
}

#[test]
fn parfrac_golden_vectors() {
    let context = SymbolicContext::default();
    let x = Symbol::new("x");
    let one = context
        .parfrac(&parse("1/(x^2 - 1)"), &x, &NoCancel)
        .unwrap();
    let expected = parse("1/2/(x - 1) - 1/2/(x + 1)");
    assert_eq!(one, expected, "got {}", render_canonical(&one));
    let repeated = context
        .parfrac(&parse("x/(x - 1)^2"), &x, &NoCancel)
        .unwrap();
    assert_canonical(&repeated, "1/(x - 1) + 1/(x - 1)^2");
    let improper = context
        .parfrac(&parse("x^2/(x - 1)"), &x, &NoCancel)
        .unwrap();
    assert_canonical(&improper, "x + 1 + 1/(x - 1)");
    let irreducible = context
        .parfrac(&parse("1/(x^2 + 1)"), &x, &NoCancel)
        .unwrap();
    assert_canonical(&irreducible, "1/(x^2 + 1)");
    assert!(parfrac(&parse("1/(x*y - 1)"), &x).is_err());
}

#[test]
fn combine_golden_vectors() {
    let mut context = SymbolicContext::default();
    let ln = combine(&parse("ln(x) + ln(y)"), CombineKind::Ln).unwrap();
    assert_canonical(&ln.expr, "ln(x*y)");
    assert_eq!(
        ln.conditions,
        vec![
            Condition::Positive(SymbolicExpr::symbol("x")),
            Condition::Positive(SymbolicExpr::symbol("y")),
        ]
    );
    context.assume_str("x > 0, y > 0").unwrap();
    let ln = context
        .combine(&parse("ln(x) + ln(y)"), CombineKind::Ln, &NoCancel)
        .unwrap();
    assert_canonical(&ln.expr, "ln(x*y)");
    assert!(ln.conditions.is_empty());
    let ln_diff = context
        .combine(&parse("ln(x) - ln(y)"), CombineKind::Ln, &NoCancel)
        .unwrap();
    assert_canonical(&ln_diff.expr, "ln(x/y)");

    let exp = context
        .combine(&parse("exp(a)*exp(b)"), CombineKind::Exp, &NoCancel)
        .unwrap();
    assert_canonical(&exp.expr, "exp(a + b)");
    let exp_div = context
        .combine(&parse("exp(a)/exp(b)"), CombineKind::Exp, &NoCancel)
        .unwrap();
    assert_canonical(&exp_div.expr, "exp(a - b)");
    let exp_pow = context
        .combine(&parse("exp(a)^2"), CombineKind::Exp, &NoCancel)
        .unwrap();
    assert_canonical(&exp_pow.expr, "exp(2*a)");

    let trig = context
        .combine(&parse("sin(a)*cos(b)"), CombineKind::Trig, &NoCancel)
        .unwrap();
    assert_canonical(&trig.expr, "1/2*sin(a + b) + 1/2*sin(a - b)");
    let trig_cos = context
        .combine(&parse("cos(a)*cos(b)"), CombineKind::Trig, &NoCancel)
        .unwrap();
    assert_canonical(&trig_cos.expr, "1/2*cos(a - b) + 1/2*cos(a + b)");
    let trig_sin = context
        .combine(&parse("sin(a)*sin(b)"), CombineKind::Trig, &NoCancel)
        .unwrap();
    assert_canonical(&trig_sin.expr, "1/2*cos(a - b) - 1/2*cos(a + b)");
    let trig_same = context
        .combine(&parse("sin(a)*cos(a)"), CombineKind::Trig, &NoCancel)
        .unwrap();
    assert_canonical(&trig_same.expr, "1/2*sin(2*a)");
    let trig_square = context
        .combine(&parse("cos(a)^2"), CombineKind::Trig, &NoCancel)
        .unwrap();
    assert_canonical(&trig_square.expr, "1/2 + 1/2*cos(2*a)");
    let exp_cancel = context
        .combine(&parse("exp(a)*exp(-a)"), CombineKind::Exp, &NoCancel)
        .unwrap();
    assert_eq!(exp_cancel.expr, SymbolicExpr::integer(1).unwrap());
}

#[test]
fn float_keyword_vectors() {
    let context = SymbolicContext::default();
    let third = float(&parse("1/3"), None).unwrap();
    match &third {
        SymbolicExpr::Approx(value) => {
            assert!((value.value() - (1.0 / 3.0)).abs() < f64::EPSILON);
        }
        other => panic!("expected approx, got {other:?}"),
    }
    let rounded = context.float(&parse("1/3"), Some(4), &NoCancel).unwrap();
    assert_eq!(render_canonical(&rounded), "approx(0.3333)");
    let pi = context.float(&parse("pi"), Some(5), &NoCancel).unwrap();
    assert_eq!(render_canonical(&pi), "approx(3.1416)");
    let sqrt2 = context
        .float(&parse("sqrt(2)"), Some(5), &NoCancel)
        .unwrap();
    assert_eq!(render_canonical(&sqrt2), "approx(1.4142)");
    let mixed = context
        .float(&parse("x + 1/4"), Some(3), &NoCancel)
        .unwrap();
    assert_eq!(render_canonical(&mixed), "approx(0.25) + x");
    assert!(context.float(&parse("1/0"), None, &NoCancel).is_err());
}

#[test]
fn explicit_keyword_vectors() {
    let mut context = SymbolicContext::default();
    context
        .define(&Symbol::new("x"), SymbolicExpr::integer(2).unwrap())
        .unwrap();
    context.define(&Symbol::new("y"), parse("x + 1")).unwrap();
    let result = context.explicit(&parse("x + y"), &[], &NoCancel).unwrap();
    assert_eq!(result.result, SymbolicExpr::integer(5).unwrap());
    assert_eq!(result.steps.len(), 2);
    assert_eq!(result.steps[0].symbol, Symbol::new("x"));
    assert_eq!(result.steps[1].symbol, Symbol::new("y"));
    assert_eq!(result.original, parse("x + y"));

    let only_x = context
        .explicit(&parse("x + z"), &[Symbol::new("x")], &NoCancel)
        .unwrap();
    assert_canonical(&only_x.result, "2 + z");

    let mut cyclic = SymbolicContext::default();
    cyclic.define(&Symbol::new("a"), parse("b + 1")).unwrap();
    cyclic.define(&Symbol::new("b"), parse("a + 1")).unwrap();
    assert!(cyclic.explicit(&parse("a"), &[], &NoCancel).is_err());
}

#[test]
fn assume_predicates_and_conflicts() {
    let mut context = SymbolicContext::default();
    let predicates = context.assume_str("x > 0, y = real, z = integer").unwrap();
    assert_eq!(predicates.len(), 3);
    let x = SymbolicExpr::symbol("x");
    assert!(context.is_positive(&x));
    assert!(context.is_real(&x));
    assert!(context.is_nonzero(&x));
    let y = SymbolicExpr::symbol("y");
    assert!(context.is_real(&y));
    assert!(!context.is_positive(&y));
    let z = SymbolicExpr::symbol("z");
    assert!(context.is_integer(&z));

    let snapshot = context.clone();
    let conflict = context.assume_sign(&Symbol::new("x"), Sign::Negative);
    assert!(matches!(
        conflict,
        Err(SymbolicError::AssumptionConflict { .. })
    ));
    assert_eq!(context.assumptions(), snapshot.assumptions());

    let mut global = SymbolicContext::default();
    global.assume_str("ALL > 0").unwrap();
    assert!(global.is_positive(&SymbolicExpr::symbol("anything")));
    let all_domain = global.assume_str("ALL = integer").unwrap();
    assert_eq!(all_domain.len(), 1);
    assert!(global.is_integer(&SymbolicExpr::symbol("anything")));

    let conflict_global = {
        let mut c = SymbolicContext::default();
        c.assume_str("x = real, x = integer").unwrap();
        c.assume_str("x = complex").unwrap();
        c
    };
    assert!(conflict_global.is_integer(&x));

    assert!(parse_symbolic("x").is_ok());
    assert_eq!(
        render_canonical(&SymbolicExpr::Exact(ExactRational::new(1, 2).unwrap())),
        "1/2"
    );
}

#[test]
fn command_execution_and_assume_command() {
    let mut context = SymbolicContext::default();
    let command = parse_command("simplify(2*x + 3*x - x)").unwrap();
    let result = context.execute(&command, &NoCancel).unwrap();
    assert_eq!(
        result.as_expr().map(render_canonical),
        Some("4*x".to_string())
    );
    let assume = parse_command("assume(x > 0)").unwrap();
    context.execute(&assume, &NoCancel).unwrap();
    let positive = context.is_positive(&SymbolicExpr::symbol("x"));
    assert!(positive);
    let solve = parse_command("solve(x == 1, x)").unwrap();
    assert!(matches!(
        context.execute(&solve, &NoCancel),
        Ok(mathcrab_symbolic::CommandResult::Solved(
            mathcrab_symbolic::SolveResult::Solutions { .. }
        ))
    ));
}

#[test]
fn polynomial_core_properties() {
    let budget = SymbolicBudget::default();
    let x = Symbol::new("x");
    let p = mathcrab_symbolic::Poly::from_univariate(
        &x,
        &[
            ExactRational::integer(-1).unwrap(),
            ExactRational::integer(0).unwrap(),
            ExactRational::integer(1).unwrap(),
        ],
        &budget,
    )
    .unwrap();
    let y = Symbol::new("y");
    let q = mathcrab_symbolic::Poly::from_univariate(
        &y,
        &[
            ExactRational::integer(-1).unwrap(),
            ExactRational::integer(0).unwrap(),
            ExactRational::integer(1).unwrap(),
        ],
        &budget,
    )
    .unwrap();
    // Univariate gcd of x^2 - 1 with x - 1 equals x - 1.
    let linear = mathcrab_symbolic::Poly::from_univariate(
        &x,
        &[
            ExactRational::integer(-1).unwrap(),
            ExactRational::integer(1).unwrap(),
        ],
        &budget,
    )
    .unwrap();
    let gcd = p.gcd(&linear, &budget, &NoCancel).unwrap();
    assert_eq!(gcd, linear);
    let square_free = q.square_free_factors(&budget, &NoCancel).unwrap();
    assert_eq!(square_free.len(), 1);
    assert_eq!(square_free[0].1, 1);
    let cancelled = mathcrab_symbolic::RationalFunction::from_expr(
        &parse("(x^2 - 1)/(x - 1)"),
        &budget,
        &NoCancel,
    )
    .unwrap()
    .unwrap();
    let (reduced, canceled) = cancelled.reduce(&budget, &NoCancel).unwrap();
    assert!(canceled.is_some());
    assert_eq!(
        render_canonical(&reduced.to_expr(&budget, &NoCancel).unwrap()),
        "1 + x"
    );
}

#[test]
fn resource_budgets_and_cancellation() {
    // Input bytes.
    let budget = SymbolicBudget {
        max_input_bytes: 4,
        ..SymbolicBudget::default()
    };
    assert!(matches!(
        mathcrab_symbolic::parse_symbolic_with_budget("x + x + x", &budget, &NoCancel),
        Err(SymbolicError::LimitExceeded {
            kind: mathcrab_symbolic::LimitKind::InputBytes,
            ..
        })
    ));

    // Nodes.
    let budget = SymbolicBudget {
        max_nodes: 2,
        ..SymbolicBudget::default()
    };
    assert!(matches!(
        mathcrab_symbolic::parse_symbolic_with_budget("x + y + z", &budget, &NoCancel),
        Err(SymbolicError::LimitExceeded {
            kind: mathcrab_symbolic::LimitKind::Nodes,
            ..
        })
    ));

    // Depth.
    let budget = SymbolicBudget {
        max_depth: 2,
        ..SymbolicBudget::default()
    };
    assert!(matches!(
        mathcrab_symbolic::parse_symbolic_with_budget("((((x))))", &budget, &NoCancel),
        Err(SymbolicError::LimitExceeded {
            kind: mathcrab_symbolic::LimitKind::Depth,
            ..
        })
    ));

    // Integer bits.
    let budget = SymbolicBudget {
        max_integer_bits: 8,
        ..SymbolicBudget::default()
    };
    assert!(matches!(
        mathcrab_symbolic::parse_symbolic_with_budget("1000", &budget, &NoCancel),
        Err(SymbolicError::LimitExceeded {
            kind: mathcrab_symbolic::LimitKind::IntegerBits,
            ..
        })
    ));

    // Terms on expand.
    let budget = SymbolicBudget {
        max_terms: 4,
        ..SymbolicBudget::default()
    };
    let context = SymbolicContext::new(budget);
    assert!(matches!(
        context.expand(&parse("(x + y)^3"), &NoCancel),
        Err(SymbolicError::LimitExceeded {
            kind: mathcrab_symbolic::LimitKind::Terms,
            ..
        })
    ));

    // Rewrite steps.
    let budget = SymbolicBudget {
        max_rewrite_steps: 1,
        ..SymbolicBudget::default()
    };
    let context = SymbolicContext::new(budget);
    assert!(matches!(
        context.simplify(&parse("sqrt(12)"), &NoCancel),
        Err(SymbolicError::LimitExceeded {
            kind: mathcrab_symbolic::LimitKind::RewriteSteps,
            ..
        })
    ));

    // Cancellation.
    let cancel = AtomicCancel::new();
    cancel.cancel();
    let context = SymbolicContext::default();
    assert!(matches!(
        context.simplify(&parse("x + x"), &cancel),
        Err(SymbolicError::Cancelled)
    ));
    assert!(matches!(
        context.expand(&parse("(x + 1)^2"), &cancel),
        Err(SymbolicError::Cancelled)
    ));
}

#[test]
fn canonical_idempotence_and_determinism() {
    let inputs = [
        "x + y + z",
        "2*x + 3*x - x",
        "(x + 1)^2",
        "x/x",
        "sqrt(12)",
        "sin(pi/6)",
        "2*unit(\"m\") + 3*unit(\"ft\")",
    ];
    for input in inputs {
        let parsed = parse_symbolic(input).unwrap();
        let once = normalize(&parsed).unwrap();
        let twice = normalize(&once).unwrap();
        assert_eq!(once, twice);
        let context = SymbolicContext::default();
        let simplified = context.simplify(&parsed, &NoCancel).unwrap();
        let again = context.simplify(&simplified.expr, &NoCancel).unwrap();
        assert_eq!(simplified.expr, again.expr, "not idempotent: {input}");
    }
    // Parallel determinism.
    let handles: Vec<_> = (0..8)
        .map(|_| {
            std::thread::spawn(|| {
                let context = SymbolicContext::default();
                let result = context
                    .simplify(&parse("2*x + 3*x - x"), &NoCancel)
                    .unwrap();
                render_canonical(&result.expr)
            })
        })
        .collect();
    for handle in handles {
        assert_eq!(handle.join().unwrap(), "4*x");
    }
}

#[test]
fn structural_equality_hash_and_ordering() {
    use std::collections::hash_map::DefaultHasher;
    use std::hash::{Hash, Hasher};
    let a = parse("x + y");
    let b = parse("y + x");
    assert_eq!(a, b);
    let hash = |expr: &SymbolicExpr| {
        let mut hasher = DefaultHasher::new();
        expr.hash(&mut hasher);
        hasher.finish()
    };
    assert_eq!(hash(&a), hash(&b));
    assert!(parse("1 + x") < parse("2 + x"));
    let mut context = SymbolicContext::default();
    let input_order = ["x", "y"];
    for symbol in input_order.into_iter().rev() {
        context.assume_str(&format!("{symbol} = real")).unwrap();
    }
    let expr = parse("x + y");
    assert_eq!(render_canonical(&expr), "x + y");
}

#[test]
fn precedence_and_nesting_safety() {
    assert_eq!(render_canonical(&parse("2^3^2")), "512");
    assert_eq!(render_canonical(&parse("-2^2")), "-4");
    assert_eq!(render_canonical(&parse("2*3 + 4")), "10");
    assert_eq!(render_canonical(&parse("1 - 2*3")), "-5");
    assert_eq!(render_canonical(&parse("1 - x")), "1 - x");
    assert_eq!(render_canonical(&parse("-x^2")), "-x^2");
    assert_eq!(
        render_canonical(&parse("approx(-1.0)*x + y")),
        "y - approx(1.0)*x"
    );
    assert_eq!(
        parse_symbolic(&render_canonical(&parse("approx(-1.0)*x + y"))).unwrap(),
        parse("approx(-1.0)*x + y")
    );
    let nested = format!("{}x{}", "(".repeat(200), ")".repeat(200));
    assert_eq!(parse(&nested), SymbolicExpr::symbol("x"));
    let call_nested = format!("{}x{}", "sin(".repeat(60), ")".repeat(60));
    assert!(parse_symbolic(&call_nested).is_ok());
    let deep = format!("{}x{}", "(".repeat(300), ")".repeat(300));
    assert!(matches!(
        parse_symbolic(&deep),
        Err(SymbolicError::LimitExceeded {
            kind: mathcrab_symbolic::LimitKind::Depth,
            ..
        })
    ));
}

#[test]
fn parser_errors_never_panic() {
    let hostile = [
        "",
        "(",
        "x +",
        "1/",
        "approx(1/2)",
        "unit(\"bogus\")",
        "f(",
        "sin()",
        "sin(1, 2)",
        "x y",
        "\"unterminated",
        "x + @",
        "1e999999",
        "1..2",
    ];
    for input in hostile {
        let result = parse_symbolic(input);
        assert!(result.is_err(), "expected error for '{input}'");
    }
    let deep = "(".repeat(5000) + "x" + &")".repeat(5000);
    assert!(parse_symbolic(&deep).is_err());
}
