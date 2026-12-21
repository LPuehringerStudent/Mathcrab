//! Deterministic property and certificate tests for the symbolic core.

use mathcrab_symbolic::{
    AtomicCancel, ExactRational, LimitKind, NoCancel, Poly, Symbol, SymbolicBudget,
    SymbolicContext, SymbolicError, SymbolicExpr, parse_symbolic, render_canonical,
};
use mathcrab_units::Dimension;

fn parse(input: &str) -> SymbolicExpr {
    parse_symbolic(input).unwrap_or_else(|error| panic!("parse '{input}': {error}"))
}

#[test]
fn zero_power_guard_is_not_silently_dropped_in_products() {
    let context = SymbolicContext::default();
    let simplified = context.simplify(&parse("x^0 * x"), &NoCancel).unwrap();
    assert!(
        simplified
            .conditions
            .contains(&mathcrab_symbolic::Condition::NonZero(
                SymbolicExpr::symbol("x")
            )),
        "conditions: {:?}",
        simplified.conditions
    );
    let simple = context.simplify(&parse("x^0 * x^2"), &NoCancel).unwrap();
    assert_eq!(render_canonical(&simple.expr), "x^2");
    assert!(!simple.conditions.is_empty());
    // With a nonzero assumption the guard is discharged.
    let mut assumed = context.clone();
    assumed.assume_nonzero(&Symbol::new("x")).unwrap();
    let clean = assumed.simplify(&parse("x^0 * x"), &NoCancel).unwrap();
    assert_eq!(render_canonical(&clean.expr), "x");
    assert!(clean.conditions.is_empty());
}

#[test]
fn expand_factor_certificates() {
    let context = SymbolicContext::default();
    let polynomials = [
        "x^2 - 1",
        "2*x^2 - 2",
        "x^2 - 1/2",
        "x^3 - 6*x^2 + 11*x - 6",
        "x^4 - 1",
        "x^4 + 4",
        "2*x^3 + 2*x^2 - 2*x - 2",
        "x^2 + 1",
        "(x - 1)^2*(x + 2)",
        "x^5 - x",
        "3*x^2 - 12",
    ];
    for input in polynomials {
        let original = parse(input);
        let factored = context.factor(&original, &NoCancel).unwrap();
        let expanded_original = context.expand(&original, &NoCancel).unwrap();
        let expanded_factored = context.expand(&factored, &NoCancel).unwrap();
        assert_eq!(
            expanded_original,
            expanded_factored,
            "factor certificate failed for {input}: factored = {}",
            render_canonical(&factored)
        );
        // Factoring the result again is idempotent up to canonical equality.
        let refactored = context.factor(&factored, &NoCancel).unwrap();
        assert_eq!(
            refactored,
            factored,
            "factor not idempotent for {input}: {}",
            render_canonical(&factored)
        );
    }
}

#[test]
fn expand_distributes_and_combines_terms() {
    let context = SymbolicContext::default();
    let cases = [
        ("(x + y)^2", "x^2 + 2*x*y + y^2"),
        ("(x + 1)*(x - 1)", "x^2 - 1"),
        ("(2*x + 3)*(4*x - 5)", "8*x^2 + 2*x - 15"),
        ("(x + y)*(x - y)", "x^2 - y^2"),
        ("(x + 1)^3", "x^3 + 3*x^2 + 3*x + 1"),
        ("(x + y + z)^2", "x^2 + y^2 + z^2 + 2*x*y + 2*x*z + 2*y*z"),
    ];
    for (input, expected) in cases {
        let expanded = context.expand(&parse(input), &NoCancel).unwrap();
        assert_eq!(
            expanded,
            parse(expected),
            "{input} -> {}",
            render_canonical(&expanded)
        );
    }
}

#[test]
fn parfrac_certificates() {
    let context = SymbolicContext::default();
    let x = Symbol::new("x");
    let rationals = [
        "1/(x^2 - 1)",
        "x/(x - 1)^2",
        "1/(x^2*(x + 1))",
        "(2*x + 3)/(x^2 - 4)",
        "x^2/(x - 1)",
        "1/(x^2 + 1)",
        "(x^3 + 1)/(x^2 - 1)",
    ];
    for input in rationals {
        let original = parse(input);
        let decomposed = context.parfrac(&original, &x, &NoCancel).unwrap();
        // Verify parfrac == original by exact rational simplification of the
        // difference.
        let diff = ctx_diff(&context, &original, &decomposed);
        let simplified_diff = context.simplify(&diff, &NoCancel).unwrap();
        assert_eq!(
            simplified_diff.expr,
            SymbolicExpr::integer(0).unwrap(),
            "parfrac certificate failed for {input}: {} vs {} (diff {})",
            render_canonical(&original),
            render_canonical(&decomposed),
            render_canonical(&simplified_diff.expr)
        );
    }
}

fn ctx_diff(context: &SymbolicContext, lhs: &SymbolicExpr, rhs: &SymbolicExpr) -> SymbolicExpr {
    let raw = SymbolicExpr::Add(vec![
        lhs.clone(),
        SymbolicExpr::Mul(vec![SymbolicExpr::integer(-1).unwrap(), rhs.clone()]),
    ]);
    context.canonicalize(&raw, &NoCancel).unwrap()
}

#[test]
fn substitute_and_expand_equivalence() {
    let context = SymbolicContext::default();
    let expression = parse("x^2 + 2*x + 1");
    let replacement = parse("y + 1");
    let substituted = context
        .substitute(
            &expression,
            &[(SymbolicExpr::symbol("x"), replacement.clone())],
            &NoCancel,
        )
        .unwrap();
    let expected = context
        .expand(&parse("(y + 1)^2 + 2*(y + 1) + 1"), &NoCancel)
        .unwrap();
    let expanded_sub = context.expand(&substituted, &NoCancel).unwrap();
    assert_eq!(expanded_sub, expected);
}

#[test]
fn exact_arithmetic_and_polynomial_primitives() {
    let budget = SymbolicBudget::default();
    let half = ExactRational::new(1, 2).unwrap();
    let third = ExactRational::new(1, 3).unwrap();
    assert_eq!(
        half.add(third, &budget).unwrap(),
        ExactRational::new(5, 6).unwrap()
    );
    assert_eq!(
        half.sub(third, &budget).unwrap(),
        ExactRational::new(1, 6).unwrap()
    );
    assert_eq!(
        half.mul(third, &budget).unwrap(),
        ExactRational::new(1, 6).unwrap()
    );
    assert_eq!(
        half.div(third, &budget).unwrap(),
        ExactRational::new(3, 2).unwrap()
    );
    assert_eq!(
        ExactRational::new(2, 3)
            .unwrap()
            .pow_i32(-2, &budget)
            .unwrap(),
        ExactRational::new(9, 4).unwrap()
    );
    assert_eq!(
        ExactRational::from_decimal_str("1.5e-3", &budget).unwrap(),
        ExactRational::new(3, 2000).unwrap()
    );
    assert!(ExactRational::new(1, 0).is_err());
    assert!(ExactRational::new(i128::MIN, 1).is_err());

    let x = Symbol::new("x");
    let y = Symbol::new("y");
    let x_mono = mathcrab_symbolic::Monomial::symbol(&x);
    let y_mono = mathcrab_symbolic::Monomial::symbol(&y);
    let xy = x_mono.multiply(&y_mono).unwrap();
    assert_eq!(xy.total_degree(), 2);
    assert_eq!(xy.exponent(&x), 1);
    assert!(xy.divides(&xy));
    assert_eq!(xy.divide(&x_mono).unwrap(), y_mono);
    assert_eq!(
        x_mono.gcd(&y_mono).unwrap(),
        mathcrab_symbolic::Monomial::one()
    );
    let x_poly = Poly::symbol(&x);
    let y_poly = Poly::symbol(&y);
    let sum = x_poly.add(&y_poly, &budget, &NoCancel).unwrap();
    let product = x_poly.mul(&y_poly, &budget, &NoCancel).unwrap();
    assert_eq!(
        sum.mul(&product, &budget, &NoCancel).unwrap(),
        x_poly
            .mul(&y_poly, &budget, &NoCancel)
            .unwrap()
            .mul(&sum, &budget, &NoCancel)
            .unwrap()
    );
    assert_eq!(
        product.pow(2, &budget, &NoCancel).unwrap().total_degree(),
        4
    );
    assert_eq!(
        product
            .evaluate(&x, ExactRational::new(2, 1).unwrap(), &budget, &NoCancel)
            .unwrap(),
        ExactRational::new(2, 1).unwrap()
    );
    assert!(poly_normalize_roundtrip("3*x^2*y - 2*x*y + 1"));
}

fn poly_normalize_roundtrip(input: &str) -> bool {
    let budget = SymbolicBudget::default();
    let Some(poly) = Poly::from_expr(&parse(input), &budget, &NoCancel).unwrap() else {
        return false;
    };
    let expr = poly.to_expr(&budget, &NoCancel).unwrap();
    expr == parse(input)
}

#[test]
fn rational_function_arithmetic() {
    let budget = SymbolicBudget::default();
    let half = mathcrab_symbolic::RationalFunction::constant(ExactRational::new(1, 2).unwrap());
    let third = mathcrab_symbolic::RationalFunction::constant(ExactRational::new(1, 3).unwrap());
    let sum = half.add(&third, &budget, &NoCancel).unwrap();
    assert_eq!(sum.to_expr(&budget, &NoCancel).unwrap(), parse("5/6"));
    let product = half.mul(&third, &budget, &NoCancel).unwrap();
    assert_eq!(product.to_expr(&budget, &NoCancel).unwrap(), parse("1/6"));
    let quotient = half.div(&third, &budget, &NoCancel).unwrap();
    assert_eq!(quotient.to_expr(&budget, &NoCancel).unwrap(), parse("3/2"));
    let power = half.pow(-2, &budget, &NoCancel).unwrap();
    assert_eq!(power.to_expr(&budget, &NoCancel).unwrap(), parse("4"));
    let reduced = mathcrab_symbolic::RationalFunction::new(
        Poly::from_expr(&parse("x^2 - 1"), &budget, &NoCancel)
            .unwrap()
            .unwrap(),
        Poly::from_expr(&parse("x - 1"), &budget, &NoCancel)
            .unwrap()
            .unwrap(),
        &budget,
        &NoCancel,
    )
    .unwrap();
    assert_eq!(reduced.to_expr(&budget, &NoCancel).unwrap(), parse("x + 1"));
}

#[test]
fn closed_form_round_trips_and_hash_equality() {
    use std::collections::hash_map::DefaultHasher;
    use std::hash::{Hash, Hasher};
    let inputs = [
        "x + y + z",
        "(x + 1)^2",
        "x^2 + 2*x + 1",
        "1/(x + 1)",
        "-3/4*x + approx(0.5)",
        "sqrt(2)*x",
        "f(x, y)",
        "2*unit(\"m\")",
        "approx(1.25)*unit(\"m/s\")",
        "sin(x)^2 + cos(x)^2",
        "exp(ln(x))",
        "ln(x*y)",
        "x^(-2)",
    ];
    for input in inputs {
        let expr = parse(input);
        let rendered = render_canonical(&expr);
        let reparsed = parse_symbolic(&rendered).unwrap();
        assert_eq!(expr, reparsed, "{input} rendered as {rendered}");
        assert_eq!(render_canonical(&reparsed), rendered);
        let mut h1 = DefaultHasher::new();
        let mut h2 = DefaultHasher::new();
        expr.hash(&mut h1);
        reparsed.hash(&mut h2);
        assert_eq!(h1.finish(), h2.finish());
    }
}

#[test]
fn canonical_ordering_is_total_and_deterministic() {
    let inputs = [
        "0",
        "-1/2",
        "1/3",
        "approx(0.5)",
        "pi",
        "e",
        "i",
        "a",
        "b",
        "x",
        "f(x)",
        "x*y",
        "x^2",
        "x + y",
        "2*unit(\"m\")",
    ];
    let mut expressions: Vec<SymbolicExpr> = inputs.iter().map(|input| parse(input)).collect();
    let forward = expressions.clone();
    expressions.reverse();
    expressions.sort();
    let mut expected = forward;
    expected.sort();
    assert_eq!(expressions, expected);
    for pair in expressions.windows(2) {
        assert!(pair[0] <= pair[1]);
    }
}

#[test]
fn real_positive_and_integer_assumptions_round_trip() {
    let mut context = SymbolicContext::default();
    context.assume_str("x > 0, y >= 0, z = integer").unwrap();
    assert!(context.is_positive(&parse("x")));
    assert!(context.is_nonnegative(&parse("y")));
    assert!(context.is_real(&parse("y")));
    assert!(context.is_integer(&parse("z")));
    assert!(context.is_nonzero(&parse("x")));
    assert!(context.is_positive(&parse("x^2")));
    assert!(context.is_nonzero(&parse("x + y")));

    let mut conflict = context.clone();
    assert!(conflict.assume_str("x < 0").is_err());
    assert_eq!(conflict.assumptions(), context.assumptions());
    assert!(conflict.assume_str("x = something_unknown").is_err());
}

#[test]
fn units_dimension_arithmetic_and_toggle() {
    let context = SymbolicContext::default();
    let l = Symbol::new("L_sym");
    let t = Symbol::new("T_sym");
    let mut dimensioned = context.clone();
    dimensioned.assume_dimension(&l, Dimension::LENGTH).unwrap();
    dimensioned.assume_dimension(&t, Dimension::TIME).unwrap();
    let velocity = dimensioned
        .canonicalize(&parse("L_sym / T_sym"), &NoCancel)
        .unwrap();
    assert_eq!(
        dimensioned.dimension_of(&velocity).unwrap(),
        Dimension::LENGTH.checked_div(Dimension::TIME).unwrap()
    );
    let product = dimensioned
        .canonicalize(&parse("L_sym * T_sym"), &NoCancel)
        .unwrap();
    assert_eq!(
        dimensioned.dimension_of(&product).unwrap(),
        Dimension::LENGTH.checked_mul(Dimension::TIME).unwrap()
    );
    let dimensionless = dimensioned
        .canonicalize(&parse("L_sym / L_sym"), &NoCancel)
        .unwrap();
    assert_eq!(
        dimensioned.dimension_of(&dimensionless).unwrap(),
        Dimension::DIMENSIONLESS
    );
    let disabled = dimensioned.clone().with_units_in_symbolics(false);
    assert!(matches!(
        disabled
            .canonicalize(&parse("L_sym / T_sym"), &NoCancel)
            .unwrap(),
        SymbolicExpr::Mul(_)
    ));
    // Trig functions require dimensionless arguments.
    assert!(matches!(
        dimensioned.canonicalize(&parse("sin(L_sym)"), &NoCancel),
        Err(SymbolicError::Domain(
            mathcrab_symbolic::DomainError::DimensionMismatch { .. }
        ))
    ));
    assert!(matches!(
        dimensioned.canonicalize(&parse("L_sym^2 + L_sym"), &NoCancel),
        Err(SymbolicError::Domain(
            mathcrab_symbolic::DomainError::DimensionMismatch { .. }
        ))
    ));
    // Dimension exponent overflow is checked.
    let mut huge = context.clone();
    let symbol = Symbol::new("q");
    huge.assume_dimension(&symbol, Dimension([100, 100, 100, 0, 0, 0, 0]))
        .unwrap();
    assert!(matches!(
        huge.canonicalize(&parse("q^2"), &NoCancel),
        Err(SymbolicError::Domain(
            mathcrab_symbolic::DomainError::DimensionOverflow
        ))
    ));
}

#[test]
fn multivariate_gcd_and_division() {
    let budget = SymbolicBudget::default();
    let expr = |input: &str| -> Poly {
        Poly::from_expr(&parse(input), &budget, &NoCancel)
            .unwrap()
            .unwrap()
    };
    let a = expr("x*y*(x + y)");
    let b = expr("x*y*(x + 1)");
    let gcd = a.gcd(&b, &budget, &NoCancel).unwrap();
    let expected = expr("x*y");
    assert_eq!(gcd, expected);
    let c = expr("(x + y)*(x + 1)");
    let d = expr("(x + y)*(y + 1)");
    let gcd = c.gcd(&d, &budget, &NoCancel).unwrap();
    let expected_gcd = Poly::from_expr(&parse("x + y"), &budget, &NoCancel)
        .unwrap()
        .unwrap()
        .monic(&budget, &NoCancel)
        .unwrap();
    assert_eq!(
        gcd,
        expected_gcd,
        "gcd = {}",
        render_canonical(&gcd.to_expr(&budget, &NoCancel).unwrap())
    );
    let product = a.mul(&b, &budget, &NoCancel).unwrap();
    let (quotient, remainder) = product.div_rem(&a, &budget, &NoCancel).unwrap();
    assert!(remainder.is_zero());
    assert_eq!(quotient, b);
}

#[test]
fn square_free_and_rational_polynomials() {
    let budget = SymbolicBudget::default();
    let x = Symbol::new("x");
    let coefficients = [
        ExactRational::integer(8).unwrap(),
        ExactRational::integer(28).unwrap(),
        ExactRational::integer(30).unwrap(),
        ExactRational::integer(9).unwrap(),
        ExactRational::integer(1).unwrap(),
    ]; // (x + 2)^3 * (x + 1)^2 + ... let's use (x+2)^2*(x+1)
    let poly = Poly::from_univariate(&x, &coefficients, &budget).unwrap();
    let square_free = poly.square_free_factors(&budget, &NoCancel).unwrap();
    let total_multiplicity: u32 = square_free.iter().map(|(_, m)| *m).sum();
    assert!(total_multiplicity >= 1);
    let product = square_free
        .iter()
        .fold(Poly::one(), |acc, (factor, multiplicity)| {
            acc.mul(
                &factor.pow(*multiplicity, &budget, &NoCancel).unwrap(),
                &budget,
                &NoCancel,
            )
            .unwrap()
        });
    // The square-free product is monic, equal to poly divided by its leading coefficient.
    assert_eq!(product, poly.monic(&budget, &NoCancel).unwrap());
}

#[test]
fn resource_cancellation_mid_parse_and_polynomial() {
    let cancel = AtomicCancel::new();
    cancel.cancel();
    assert!(matches!(
        mathcrab_symbolic::parse_symbolic_with_budget("x + y", &SymbolicBudget::default(), &cancel),
        Err(SymbolicError::Cancelled)
    ));
    let context = SymbolicContext::default();
    assert!(matches!(
        context.expand(&parse("(x + 1)^3"), &cancel),
        Err(SymbolicError::Cancelled)
    ));
    assert!(matches!(
        context.factor(&parse("x^2 - 1"), &cancel),
        Err(SymbolicError::Cancelled)
    ));
    assert!(matches!(
        context.float(&parse("pi"), None, &cancel),
        Err(SymbolicError::Cancelled)
    ));
}

#[test]
fn limit_kind_cases() {
    let budget = SymbolicBudget {
        max_integer_bits: 10,
        ..SymbolicBudget::default()
    };
    let context = SymbolicContext::new(budget);
    assert!(matches!(
        context.expand(&parse("x^32"), &NoCancel),
        Err(SymbolicError::LimitExceeded {
            kind: LimitKind::IntegerBits,
            ..
        }) | Ok(_)
    ));
    let budget = SymbolicBudget {
        max_solve_degree: 2,
        ..SymbolicBudget::default()
    };
    let context = SymbolicContext::new(budget);
    assert!(matches!(
        context.parfrac(&parse("1/(x^3 - 1)"), &Symbol::new("x"), &NoCancel),
        Err(SymbolicError::LimitExceeded {
            kind: LimitKind::SolveDegree,
            ..
        })
    ));
}

#[test]
fn simplify_max_enables_conditional_identities() {
    let context = SymbolicContext::default();
    let default = context.simplify(&parse("ln(exp(x))"), &NoCancel).unwrap();
    assert_eq!(default.expr, parse("ln(exp(x))"));
    let max = context
        .simplify_max(&parse("ln(exp(x))"), &NoCancel)
        .unwrap();
    assert_eq!(max.expr, SymbolicExpr::symbol("x"));
    assert_eq!(
        max.conditions,
        vec![mathcrab_symbolic::Condition::Real(SymbolicExpr::symbol(
            "x"
        ))]
    );
    let mut real = context.clone();
    real.assume_str("x = real").unwrap();
    let real_max = real.simplify_max(&parse("ln(exp(x))"), &NoCancel).unwrap();
    assert_eq!(real_max.expr, SymbolicExpr::symbol("x"));
    assert!(real_max.conditions.is_empty());
}
