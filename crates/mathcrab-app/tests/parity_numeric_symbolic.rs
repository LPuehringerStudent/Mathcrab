//! WP-44 cross-check between numeric calculus in `mathcrab-core` and symbolic
//! manipulation in `mathcrab-symbolic` (via the app symbolic bridge).

use std::f64::consts::PI;

use mathcrab_app::symbolic_bridge::evaluate_symbolic_statement;
use mathcrab_core::{Environment, Expr, Number, Statement, SymbolicKeyword, Value, format_value};
use mathcrab_parser::parse_statement;
use mathcrab_symbolic::{
    ApproxF64, NoCancel, Symbol, SymbolicContext, SymbolicExpr, evaluate_f64, parse_command,
    parse_symbolic, render_canonical,
};

fn symbolic_parts(source: &str) -> (Expr, Vec<SymbolicKeyword>) {
    match parse_statement(source).unwrap_or_else(|error| panic!("parse {source:?}: {error}")) {
        Statement::SymbolicEval { expr, keywords, .. } => (expr, keywords),
        other => panic!("expected symbolic statement for {source:?}, got {other:?}"),
    }
}

fn symbolic_result(source: &str) -> String {
    let (expr, keywords) = symbolic_parts(source);
    evaluate_symbolic_statement(&expr, &keywords)
        .unwrap_or_else(|error| panic!("symbolic eval {source:?}: {error}"))
}

fn eval_symbolic_at(canonical: &str, bindings: &[(&str, f64)]) -> f64 {
    let context = SymbolicContext::default();
    let expr = parse_symbolic(canonical)
        .unwrap_or_else(|error| panic!("parse symbolic result {canonical:?}: {error}"));
    let replacements: Vec<(SymbolicExpr, SymbolicExpr)> = bindings
        .iter()
        .map(|(name, value)| {
            (
                SymbolicExpr::symbol(*name),
                SymbolicExpr::Approx(ApproxF64::new(*value).unwrap()),
            )
        })
        .collect();
    let substituted = if replacements.is_empty() {
        expr
    } else {
        context
            .substitute(&expr, &replacements, &NoCancel)
            .unwrap_or_else(|error| panic!("substitute into {canonical:?}: {error}"))
    };
    evaluate_f64(&substituted)
        .unwrap_or_else(|error| panic!("evaluate {canonical:?} at {bindings:?}: {error}"))
}

fn eval_core_expr(expr: &Expr, bindings: &[(&str, f64)]) -> f64 {
    let mut env = Environment::new();
    for (name, value) in bindings {
        env.define(
            (*name).to_string(),
            Value::Number(Number::real(*value).unwrap()),
        );
    }
    match env.exec(&Statement::Evaluate(expr.clone())).unwrap() {
        Value::Number(number) => number.re(),
        other => panic!("expected real value, got {other:?}"),
    }
}

fn eval_source(source: &str, bindings: &[(&str, f64)]) -> f64 {
    let mut env = Environment::new();
    for (name, value) in bindings {
        env.define(
            (*name).to_string(),
            Value::Number(Number::real(*value).unwrap()),
        );
    }
    let statement = parse_statement(source).unwrap();
    match env.exec(&statement).unwrap() {
        Value::Number(number) => number.re(),
        other => panic!("expected real value for {source}, got {other:?}"),
    }
}

fn close(actual: f64, expected: f64, tolerance: f64, label: &str) {
    assert!(
        (actual - expected).abs() <= tolerance * expected.abs().max(1.0),
        "{label}: actual={actual:.15e}, expected={expected:.15e}, tol={tolerance:e}"
    );
}

#[test]
fn symbolic_keyword_stack_matches_numeric_evaluation_at_multiple_points() {
    let cases: [(&str, &[(&str, f64)]); 6] = [
        (
            "(x + 1)^3 -> expand",
            &[("x", -1.0), ("x", 0.0), ("x", 1.5), ("x", 2.0)],
        ),
        (
            "x^3 - 3*x^2 + 2*x -> factor",
            &[("x", -1.0), ("x", 0.5), ("x", 2.0), ("x", 3.5)],
        ),
        (
            "x^2 + 2*x + 1 -> simplify",
            &[("x", -2.0), ("x", 0.0), ("x", 1.25)],
        ),
        (
            "(x^2 + 3*x) -> collect(x)",
            &[("x", -1.5), ("x", 0.0), ("x", 2.0)],
        ),
        (
            "1/(x^2 - 1) -> parfrac(x)",
            &[("x", 0.0), ("x", 0.5), ("x", 2.0), ("x", 3.0)],
        ),
        (
            "sqrt(x^2) -> assume(x > 0) -> simplify",
            &[("x", 0.25), ("x", 1.0), ("x", 4.0)],
        ),
    ];
    for (source, points) in cases {
        let (expr, _) = symbolic_parts(source);
        let result = symbolic_result(source);
        let canonical = parse_symbolic(&result).unwrap();
        for &(name, value) in points {
            let numeric = eval_core_expr(&expr, &[(name, value)]);
            let symbolic = eval_symbolic_at(&result, &[(name, value)]);
            close(
                symbolic,
                numeric,
                1e-10,
                &format!("{source} at {name}={value} -> {canonical} ({result})"),
            );
        }
    }

    // Multi-variable substitution: (x^2 + 1) with x = y + 1 compares to the
    // original expression evaluated at x = y + 1.
    let (expr, _) = symbolic_parts("(x^2 + 1) -> substitute(x = y + 1)");
    let result = symbolic_result("(x^2 + 1) -> substitute(x = y + 1)");
    for y in [-2.0_f64, 0.0, 0.75, 2.5] {
        let symbolic = eval_symbolic_at(&result, &[("y", y)]);
        let numeric = eval_core_expr(&expr, &[("x", y + 1.0)]);
        close(symbolic, numeric, 1e-10, "substitute x = y + 1");
    }

    // combine(ln(x) + ln(y)) -> ln(x*y) for positive domain.
    let (expr, _) = symbolic_parts("ln(x) + ln(y) -> combine");
    let result = symbolic_result("ln(x) + ln(y) -> combine");
    for (x, y) in [(0.5, 4.0), (2.0, 3.0), (1.25, 8.0)] {
        let symbolic = eval_symbolic_at(&result, &[("x", x), ("y", y)]);
        let numeric = eval_core_expr(&expr, &[("x", x), ("y", y)]);
        close(symbolic, numeric, 1e-10, "combine ln(x)+ln(y)");
    }

    // float(6) approximates pi.
    let (expr, _) = symbolic_parts("pi -> float(6)");
    let result = symbolic_result("pi -> float(6)");
    let numeric = eval_core_expr(&expr, &[]);
    let symbolic = eval_symbolic_at(&result, &[]);
    close(symbolic, numeric, 1e-5, "pi -> float(6)");

    // explicit preserves equivalence for a symbolic definition expression and
    // accepts the named variable argument (`explicit, a`).
    let (expr, keywords) = symbolic_parts("a^2 + 3 -> explicit, a");
    assert_eq!(keywords.len(), 1);
    assert_eq!(keywords[0].name, "explicit");
    assert!(
        matches!(keywords[0].arguments.as_slice(), [Expr::Ident(name)] if name == "a"),
        "explicit arguments: {:?}",
        keywords[0].arguments
    );
    let result = symbolic_result("a^2 + 3 -> explicit, a");
    for a in [-3.0, 0.5, 2.0] {
        let symbolic = eval_symbolic_at(&result, &[("a", a)]);
        let numeric = eval_core_expr(&expr, &[("a", a)]);
        close(symbolic, numeric, 1e-12, "explicit, a a^2 + 3");
    }
}

#[test]
fn explicit_named_variable_substitutes_stored_definition_in_symbolic_context() {
    let mut context = SymbolicContext::default();
    context
        .define(&Symbol::new("a"), parse_symbolic("2").unwrap())
        .unwrap();
    context
        .define(&Symbol::new("b"), parse_symbolic("a + 1").unwrap())
        .unwrap();
    let command = parse_command("explicit(b^2 + 3, b)").unwrap();
    let result = context.execute(&command, &NoCancel).unwrap();
    assert_eq!(
        render_canonical(result.as_expr().expect("explicit result")),
        "12",
        "explicit, b should substitute b := a + 1 then a := 2"
    );
    // Naming `a` substitutes only `a`; other stored definitions stay symbolic.
    let only_a = parse_command("explicit(a + b, a)").unwrap();
    let result = context.execute(&only_a, &NoCancel).unwrap();
    assert_eq!(
        render_canonical(result.as_expr().expect("explicit result")),
        "2 + b",
        "explicit, a should only expand the named symbol"
    );
}

#[test]
fn numeric_derivatives_and_integrals_match_symbolic_antiderivatives() {
    let mut env = Environment::new();
    env.exec(&parse_statement("p(x) := 3*x^2 + 2*x + 1").unwrap())
        .unwrap();
    let numeric_derivative = match env
        .exec(&parse_statement("deriv(p, 1.25)").unwrap())
        .unwrap()
    {
        Value::Number(number) => number.re(),
        other => panic!("expected number, got {other:?}"),
    };
    let symbolic_derivative = eval_symbolic_at("6*x + 2", &[("x", 1.25)]);
    close(
        numeric_derivative,
        symbolic_derivative,
        1e-9,
        "deriv vs symbolic d/dx",
    );

    let numeric_integral = match env
        .exec(&parse_statement("integral(p, 0, 2)").unwrap())
        .unwrap()
    {
        Value::Number(number) => number.re(),
        other => panic!("expected number, got {other:?}"),
    };
    let symbolic_antiderivative = eval_symbolic_at("x^3 + x^2 + x", &[("x", 2.0)])
        - eval_symbolic_at("x^3 + x^2 + x", &[("x", 0.0)]);
    close(
        numeric_integral,
        symbolic_antiderivative,
        1e-9,
        "integral vs antiderivative",
    );

    // Symmetric derivative and integral of sin(x) using the symbolic -cos(x)
    // antiderivative and core calculus operators.
    let x0 = 0.7_f64;
    let d_sin = eval_source("d/dx sin(x)", &[("x", x0)]);
    let symbolic_cos = eval_symbolic_at("cos(x)", &[("x", x0)]);
    close(d_sin, symbolic_cos, 1e-9, "d/dx sin(x) vs cos(x)");

    let integral_sin = match env
        .exec(&parse_statement("∫(sin(x), x, 0, pi)").unwrap())
        .unwrap()
    {
        Value::Number(number) => number.re(),
        other => panic!("expected number, got {other:?}"),
    };
    let symbolic_two =
        eval_symbolic_at("-cos(x)", &[("x", PI)]) - eval_symbolic_at("-cos(x)", &[("x", 0.0)]);
    close(integral_sin, symbolic_two, 1e-8, "∫ sin(x) vs -cos(x)");
    close(integral_sin, 2.0, 1e-8, "∫ sin(x) = 2");

    // Symbolic expansion/factorization identities are exact.
    let expanded = symbolic_result("(x + 1)^3 -> expand");
    let diff = format!("({expanded}) - (x^3 + 3*x^2 + 3*x + 1)");
    let simplified = symbolic_result(&format!("({diff}) -> simplify"));
    close(
        eval_symbolic_at(&simplified, &[("x", 7.0)]),
        0.0,
        1e-12,
        "expand identity",
    );

    // Formatting sanity for a numeric result from the symbolic bridge.
    let statement = parse_statement("(x + 1)^3 -> expand").unwrap();
    let Statement::SymbolicEval { expr, keywords, .. } = statement else {
        panic!("symbolic statement");
    };
    let rendered = evaluate_symbolic_statement(&expr, &keywords).unwrap();
    assert!(rendered.contains("x^3"), "{rendered}");
    assert_eq!(
        format_value(&Value::Bool(true), &Default::default()),
        "true"
    );
}
