//! Regression coverage for precision, limits, integrals, solving and
//! transforms. Exact answers are compared as canonical expressions; larger
//! ones are checked numerically against their definition.

mod common;

use common::{eval_at, parse};
use mathcrab_symbolic::{
    CommandResult, LimitResult, NoCancel, SolveResult, Symbol, SymbolicContext, SymbolicError,
    SymbolicExpr, evaluate_f64, parse_command,
};

fn run(input: &str) -> Result<CommandResult, SymbolicError> {
    let command = parse_command(input).unwrap_or_else(|error| panic!("parse {input}: {error}"));
    SymbolicContext::default().execute(&command, &NoCancel)
}

/// Displayed form of a command with an expression result.
fn shown(input: &str) -> SymbolicExpr {
    let result = run(input).unwrap_or_else(|error| panic!("{input}: {error}"));
    let expr = result
        .as_expr()
        .unwrap_or_else(|| panic!("{input}: no expression in {result:?}"));
    SymbolicContext::default()
        .present(expr, &NoCancel)
        .unwrap_or_else(|error| panic!("present {input}: {error}"))
}

fn assert_same(input: &str, expected: &str) {
    let context = SymbolicContext::default();
    let actual = shown(input);
    let expected_expr = context.present(&parse(expected), &NoCancel).unwrap();
    assert_eq!(
        actual.to_string(),
        expected_expr.to_string(),
        "{input} should be {expected}"
    );
}

fn assert_unsupported(input: &str) {
    let result = run(input);
    assert!(
        matches!(result, Err(SymbolicError::Unsupported { .. })),
        "{input} should be unsupported, got {result:?}"
    );
}

/// Composite Simpson rule.
fn simpson(f: impl Fn(f64) -> f64, from: f64, to: f64) -> f64 {
    let steps = 20_000;
    let h = (to - from) / f64::from(steps);
    let inner: f64 = (1..steps)
        .map(|k| f(from + h * f64::from(k)) * if k % 2 == 0 { 2.0 } else { 4.0 })
        .sum();
    (f(from) + inner + f(to)) * h / 3.0
}

#[test]
fn laurent_series_keep_every_requested_term() {
    for (input, expected) in [
        (
            "series(1/sin(x), x, 0, 5)",
            "1/x + x/6 + 7*x^3/360 + 31*x^5/15120",
        ),
        (
            "series(1/(exp(x)-1), x, 0, 5)",
            "1/x - 1/2 + x/12 - x^3/720 + x^5/30240",
        ),
        (
            "series(exp(x)/x^2, x, 0, 3)",
            "x^(-2) + 1/x + 1/2 + x/6 + x^2/24 + x^3/120",
        ),
        (
            "series(sin(x)/x, x, 0, 6)",
            "1 - x^2/6 + x^4/120 - x^6/5040",
        ),
        (
            "series(1/(sin(x)-x), x, 0, 1)",
            "-6*x^(-3) - 3/10*x^(-1) - 11/1400*x",
        ),
        ("series(1/(a+x), x, 0, 2)", "1/a - x/a^2 + x^2/a^3"),
    ] {
        assert_same(input, expected);
    }
}

#[test]
fn limits_have_exact_values() {
    for (input, expected) in [
        ("limit(sin(x)/x, x, infinity)", "0"),
        ("limit((a*x+b)/(c*x+d), x, infinity)", "a/c"),
        ("limit(x*ln(x), x, 0, right)", "0"),
        ("limit(ln(x)/x, x, infinity)", "0"),
        ("limit(x^x, x, 0, right)", "1"),
        ("limit(x^(1/x), x, infinity)", "1"),
        ("limit(sqrt(x^2+x)-x, x, infinity)", "1/2"),
        ("limit(sqrt(x+sqrt(x))-sqrt(x), x, infinity)", "1/2"),
        ("limit(x*sin(1/x), x, 0)", "0"),
        ("limit(x*sin(1/x), x, infinity)", "1"),
        ("limit(1/(1+exp(1/x)), x, 0, right)", "0"),
        ("limit(1/(1+exp(1/x)), x, 0, left)", "1"),
        ("limit((1+a/x)^x, x, infinity)", "exp(a)"),
        ("limit(atan(x), x, -infinity)", "-pi/2"),
        ("limit(tanh(x), x, -infinity)", "-1"),
        ("limit(floor(x), x, 2, left)", "1"),
        ("limit((tan(x)-sin(x))/x^3, x, 0)", "1/2"),
        ("limit(exp(x+exp(-x))-exp(x), x, infinity)", "1"),
        ("limit(1/(x-1)-1/ln(x), x, 1)", "-1/2"),
        ("limit(acos(x)/sqrt(1-x), x, 1, left)", "sqrt(2)"),
        ("limit((2^x-1)/x, x, 0)", "ln(2)"),
        ("limit((sin(x)-sin(a))/(x-a), x, a)", "cos(a)"),
        ("limit(x^2*(cos(1/x)-1), x, infinity)", "-1/2"),
    ] {
        assert_same(input, expected);
    }
}

#[test]
fn limits_report_infinity_and_nonexistence() {
    for (input, expected) in [
        (
            "limit(exp(x)/x^10, x, infinity)",
            LimitResult::PositiveInfinity,
        ),
        (
            "limit((x^3+1)/(x^2-1), x, -infinity)",
            LimitResult::NegativeInfinity,
        ),
        (
            "limit(x+sin(x), x, infinity)",
            LimitResult::PositiveInfinity,
        ),
        (
            "limit(1/sqrt(x), x, 0, right)",
            LimitResult::PositiveInfinity,
        ),
        ("limit(x*sin(x), x, infinity)", LimitResult::DoesNotExist),
        (
            "limit(sin(x)+cos(x), x, infinity)",
            LimitResult::DoesNotExist,
        ),
        ("limit(1/(1+exp(1/x)), x, 0)", LimitResult::DoesNotExist),
        ("limit(atan(1/x), x, 0)", LimitResult::DoesNotExist),
    ] {
        assert_eq!(run(input), Ok(CommandResult::Limit(expected)), "{input}");
    }
    // The sign of a parameter decides, and nothing is known about it.
    assert_unsupported("limit(a/x, x, 0, right)");
    assert_unsupported("limit(1/(x*sin(x)), x, infinity)");
    assert_unsupported("limit(f(x), x, 0)");
}

#[test]
fn antiderivatives_differentiate_back() {
    let context = SymbolicContext::default();
    let x = Symbol::new("x");
    for input in [
        "abs(x)",
        "log10(x)",
        "log2(3*x + 1)",
        "sin(x)^3",
        "cos(x)^4",
        "sinh(x)^3",
        "tan(x)^3",
        "sec(x)^3",
        "tanh(x)^2",
        "1/cos(x)^2",
        "sin(x)^2*cos(x)^2",
        "sin(2*x)*cos(3*x)",
        "x*sin(x)^2",
        "ln(x)^3",
        "1/(x^2 - 2)",
        "(3*x + 1)/(x^2 + x - 3)",
        "1/(x^2 + 3)^2",
        "x/(x^2 + 1)^3",
        "1/sqrt(1 + x^2)",
        "1/sqrt(4*x^2 + 4*x + 5)",
        "sqrt(x^2 + 1)",
        "(2*x + 3)*sqrt(x^2 + x + 1)",
        "x*sqrt(x^2 + 1)",
        "exp(sqrt(x))",
        "1/sqrt(x)",
        "x/sqrt(x + 1)",
        "1/(x*sqrt(x))",
        "1/(sqrt(x)*(1 + x))",
        "x^2*sqrt(2*x + 1)",
        "ln(x)/sqrt(x)",
        "(x + 1)*exp(x^2 + 2*x)",
        "x*(x + 1)*exp(x)",
        "(exp(x) + 1)^2",
        "1/(x^3 + 1)",
    ] {
        let integrand = parse(input);
        let integral = context
            .integrate(&integrand, &x, None, None, &NoCancel)
            .unwrap_or_else(|error| panic!("integrate {input}: {error}"));
        let integral = context.present(&integral, &NoCancel).unwrap();
        for at in [0.31, 0.77, 1.9] {
            let h = 1.0e-5;
            let slope =
                (eval_at(&integral, "x", at + h) - eval_at(&integral, "x", at - h)) / (2.0 * h);
            let expected = eval_at(&integrand, "x", at);
            assert!(
                (slope - expected).abs() < 1.0e-5 * expected.abs().max(1.0),
                "d/dx {integral} = {slope}, expected {expected} for {input} at {at}"
            );
        }
    }
    // Symbolic parameters.
    for (input, expected) in [
        ("integrate(1/(x^2+a^2), x)", "atan(x/a)/a"),
        ("integrate(1/sqrt(a^2-x^2), x)", "asin(x/a)"),
        ("integrate(x^n, x)", "x^(n+1)/(n+1)"),
    ] {
        assert_same(input, expected);
    }
}

#[test]
fn definite_integrals_handle_improper_and_singular_ranges() {
    for (input, expected) in [
        ("integrate(abs(x), x, -1, 2)", "5/2"),
        ("integrate(exp(-x), x, 0, infinity)", "1"),
        ("integrate(1/x^2, x, 1, infinity)", "1"),
        ("integrate(1/(1+x^2), x, -infinity, infinity)", "pi"),
        ("integrate(exp(-x^2), x, -infinity, infinity)", "sqrt(pi)"),
        (
            "integrate(x^2*exp(-x^2/2), x, -infinity, infinity)",
            "sqrt(2)*sqrt(pi)",
        ),
        ("integrate(exp(-abs(x)), x, -infinity, infinity)", "2"),
        ("integrate(ln(x), x, 0, 1)", "-1"),
        ("integrate(1/sqrt(x), x, 0, 1)", "2"),
        ("integrate(sqrt(1-x^2), x, -1, 1)", "pi/2"),
        ("integrate(1/x, x, 1, infinity)", "infinity"),
        ("integrate(sin(x), x, pi, 0)", "-2"),
        ("integrate(x^2, x, a, b)", "b^3/3 - a^3/3"),
    ] {
        assert_same(input, expected);
    }
    // The end-point difference is finite, the integral is not.
    assert_unsupported("integrate(tan(x), x, 0, pi)");
    assert_same("integrate(1/(x-1)^2, x, 0, 3)", "infinity");
    assert_unsupported("integrate(1/(x^2+x-1), x, 0, 1)");
}

fn roots(input: &str) -> Vec<String> {
    match run(input) {
        Ok(CommandResult::Solved(SolveResult::Solutions { roots, .. })) => roots
            .iter()
            .map(|root| {
                SymbolicContext::default()
                    .present(&root.value, &NoCancel)
                    .unwrap()
                    .to_string()
            })
            .collect(),
        Ok(CommandResult::Solved(SolveResult::NoSolution)) => Vec::new(),
        other => panic!("{input}: {other:?}"),
    }
}

#[test]
fn solve_transcendental_equations_and_families() {
    for (input, expected) in [
        ("solve(x == x+1, x)", &[][..]),
        ("solve(exp(x)+1 == 0, x)", &["pi*i"]),
        ("solve(exp(2*x)-3*exp(x)+2 == 0, x)", &["0", "ln(2)"]),
        ("solve(2^x == 8, x)", &["3"]),
        ("solve(4^x - 2^x - 2 == 0, x, real)", &["1"]),
        ("solve(abs(x-1) == 3, x)", &["-2", "4"]),
        ("solve(abs(x) == -2, x)", &[]),
        ("solve(ln(x)+ln(x-1) == ln(2), x)", &["2"]),
        ("solve(x*ln(x) == 0, x)", &["1"]),
        ("solve(x^(3/2) == 8, x)", &["4"]),
        ("solve(sqrt(x+5)-sqrt(x) == 1, x)", &["4"]),
        ("solve(x^2 == a^2, x)", &["a", "-a"]),
        ("solve(x/(x-1) == 1/(x-1), x)", &[]),
        (
            "solve(2*cos(x)^2 - sin(x) - 1 == 0, x)",
            &["1/6*pi", "-1/2*pi"],
        ),
        ("solve(cos(x) == 0, x, fully)", &["1/2*pi + pi*_n"]),
        (
            "solve(sin(x) == 1/2, x, fully)",
            &["5/6*pi + 2*(pi*_n)", "1/6*pi + 2*(pi*_n)"],
        ),
    ] {
        assert_eq!(roots(input), expected, "{input}");
    }
}

#[test]
fn solve_linear_system_with_symbolic_coefficients() {
    let result = run("solve([a*x+b*y == c, d*x+f*y == g], [x, y])").unwrap();
    let CommandResult::SolvedSystem(mathcrab_symbolic::SolveSystemResult::Solutions {
        solutions,
        conditions,
    }) = result
    else {
        panic!("unexpected {result:?}");
    };
    // Only the determinant has to be nonzero.
    assert_eq!(conditions.len(), 1);
    let context = SymbolicContext::default();
    let assignment = &solutions[0];
    for (row, right) in [("a*x + b*y", "c"), ("d*x + f*y", "g")] {
        let mut value = parse(row);
        for (variable, solved) in assignment {
            value = context
                .substitute(
                    &value,
                    &[(SymbolicExpr::Symbol(variable.clone()), solved.clone())],
                    &NoCancel,
                )
                .unwrap();
        }
        let value = context.simplify(&value, &NoCancel).unwrap();
        assert_eq!(value.expr.to_string(), right);
    }
}

#[test]
fn inverse_laplace_transforms_back() {
    for input in [
        "1/s^3",
        "1/(s*(s+1)^2)",
        "1/(s^2+1)^2",
        "1/(s^3+1)",
        "s^2/((s^2+1)*(s^2+4))",
        "(2*s+1)/(3*s*(2*s+4)^2)",
        "1/((s+1)*(s^2+2*s+5)^2)",
        "(s+3)/(s^2+3*s+2)",
        "1/(s^2+3*s+1)",
    ] {
        let f = shown(&format!("invlaplace({input}, s, t)"));
        let s = 2.5;
        let actual = simpson(|t| eval_at(&f, "t", t) * (-s * t).exp(), 0.0, 25.0);
        let expected = eval_at(&parse(input), "s", s);
        assert!(
            (actual - expected).abs() < 1.0e-7,
            "{input} -> {f}: transforms back to {actual}, expected {expected}"
        );
    }
    for (input, expected) in [
        ("invlaplace(1/(s^2+w^2), s, t)", "sin(w*t)/w"),
        ("invlaplace(1/(s*(s^2+w^2)), s, t)", "1/w^2 - cos(w*t)/w^2"),
        (
            "invlaplace((s+a)/((s+a)^2+w^2), s, t)",
            "exp(-a*t)*cos(w*t)",
        ),
        ("laplace(1/sqrt(t), t, s)", "sqrt(pi)/sqrt(s)"),
    ] {
        assert_same(input, expected);
    }
}

#[test]
fn laplace_transforms_match_the_integral() {
    for input in [
        "sin(t)^2",
        "sin(t)*cos(2*t)",
        "sinh(t)^2",
        "t^2*sin(t)",
        "(t+1)^2*exp(-t)",
    ] {
        let transformed = shown(&format!("laplace({input}, t, s)"));
        let source = parse(input);
        let s = 3.5;
        let expected = simpson(|t| eval_at(&source, "t", t) * (-s * t).exp(), 0.0, 25.0);
        let actual = eval_at(&transformed, "s", s);
        assert!(
            (actual - expected).abs() < 1.0e-7,
            "{input}: {actual} vs {expected}"
        );
    }
}

#[test]
fn inverse_z_transform_reproduces_the_series() {
    for input in [
        "z/(z^2-3*z+2)",
        "z*(z+1)/(z-1)^3",
        "z^2/(z^2+1)",
        "z/(z^2-z+1)",
        "z/((z-1/2)*(z-1/3))",
        "z^2/((z-1)^2*(z-2))",
        // The first terms need an impulse.
        "1/(z-2)",
        "(z+1)/(z*(z-1))",
        "1/(z^2*(z-1))",
        "1/(z^2+1)",
    ] {
        let sequence = shown(&format!("invztrans({input}, z, n)"));
        let z = 5.0;
        let actual: f64 = (0..120)
            .map(|n| eval_at(&sequence, "n", f64::from(n)) * z_power(z, n))
            .sum();
        let expected = eval_at(&parse(input), "z", z);
        assert!(
            (actual - expected).abs() < 1.0e-9,
            "{input} -> {sequence}: {actual} vs {expected}"
        );
    }
}

fn z_power(z: f64, n: i32) -> f64 {
    z.powi(-n)
}

#[test]
fn rewrites_and_continued_fractions() {
    for (input, expected) in [
        ("rewrite(cos(x)^2, sin)", "1 - sin(x)^2"),
        ("rewrite((1+2*i)/(3-4*i), rectangular)", "-1/5 + 2/5*i"),
        ("rewrite((a+i*b)^2, rectangular)", "a^2 - b^2 + 2*i*a*b"),
        ("rewrite(sqrt(3+4*i), rectangular)", "2 + i"),
        ("rewrite(2^x, exp)", "exp(x*ln(2))"),
    ] {
        assert_same(input, expected);
    }
    let printed = |input: &str| run(input).unwrap().as_expr().unwrap().to_string();
    assert_eq!(printed("rewrite(1+i, polar)"), "exp(1/4*pi*i)*sqrt(2)");
    assert_eq!(
        printed("confrac(sqrt(2), 4)"),
        "1 + (2 + (2 + 2^(-1))^(-1))^(-1)"
    );
    let pi = run("confrac(pi)").unwrap();
    let pi = pi.as_expr().unwrap();
    assert!((evaluate_f64(pi).unwrap() - std::f64::consts::PI).abs() < 1.0e-8);
    let exp = run("confrac(exp(x), x, 6)").unwrap();
    let exp = exp.as_expr().unwrap();
    assert!((eval_at(exp, "x", 0.3) - 0.3_f64.exp()).abs() < 1.0e-6);
    // Double precision cannot vouch for this many terms.
    assert_unsupported("confrac(pi, 40)");
}
