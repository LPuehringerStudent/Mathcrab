//! Symbolic statements as the app and the command line evaluate them.

use mathcrab_core::Statement;
use mathcrab_document::symbolic::{SymbolicSeeds, evaluate_symbolic};
use mathcrab_parser::parse_statement;

/// Evaluate the last line with the definitions before it.
fn try_worksheet(lines: &[&str]) -> Result<String, String> {
    let mut seeds = SymbolicSeeds::default();
    let (last, definitions) = lines.split_last().expect("a statement");
    for line in definitions {
        seeds.define(&parse_statement(line).unwrap());
    }
    let statement = parse_statement(last).unwrap_or_else(|error| panic!("{last}: {error}"));
    let Statement::SymbolicEval { expr, keywords, .. } = &statement else {
        panic!("{last} is not symbolic");
    };
    let text = evaluate_symbolic(expr, keywords, &seeds)?.worksheet_text();
    assert!(
        matches!(parse_statement(&text), Ok(Statement::Evaluate(_))),
        "the worksheet cannot typeset {text}"
    );
    Ok(text)
}

fn check(cases: &[(&str, &str)]) {
    for (source, expected) in cases {
        let shown = try_worksheet(&[source]).unwrap_or_else(|error| panic!("{source}: {error}"));
        assert_eq!(&shown, expected, "{source}");
    }
}

#[test]
fn calculus_operators_evaluate_exactly() {
    check(&[
        ("diff(x^3, x) ->", "3*x^2"),
        ("diff(x^3*y^2, x, 2) ->", "6*x*y^2"),
        ("pdiff(x^3*y^2, y) ->", "2*x^3*y"),
        ("pdiff(sin(x*y), x, 2) ->", "-y^2*sin(x*y)"),
        ("int(x^2, x, 0, 3) ->", "9"),
        ("int(exp(-x^2), x, -∞, ∞) ->", "sqrt(π)"),
        ("integrate(x*exp(x), x) ->", "x*exp(x) - exp(x)"),
        ("lim(sin(x)/x, x, 0) ->", "1"),
        ("lim((1+1/n)^n, n, ∞) ->", "e"),
        ("lim(1/x, x, 0, right) ->", "∞"),
        ("lim(1/x, x, 0, left) ->", "-∞"),
        ("lim(1/x, x, 0) ->", "undefined"),
        // Operators nest, and combine with ordinary arithmetic.
        ("2*diff(x^3, x) + int(t, t, 0, 1) ->", "6*x^2 + 1/2"),
        ("diff(int(x*t, t, 0, 1), x) ->", "1/2"),
        ("diff((x+1)^4, x) -> expand", "4*x^3 + 12*x^2 + 12*x + 4"),
        ("diff(x^3 + x, x) -> factor", "3*x^2 + 1"),
    ]);
}

#[test]
fn worksheet_functions_expand_around_operators() {
    for (definition, source, expected) in [
        (
            "f(x) := x^2*sin(x)",
            "diff(f(x), x) ->",
            "2*x*sin(x) + x^2*cos(x)",
        ),
        // The derivative is taken before the argument is put in.
        ("g(x) := diff(sin(x), x)", "g(2) ->", "cos(2)"),
        ("F(t) := int(x^2, x, 0, t)", "F(3) ->", "9"),
        // The argument's `x` is not the integration variable.
        ("F(t) := int(x^2, x, 0, t)", "F(x) ->", "x^3/3"),
        // This integral converges only for a known sign of `a`.
        ("h(a) := int(exp(-a*x), x, 0, ∞)", "h(2) ->", "1/2"),
        ("swap(a, b) := a - 2*b", "swap(b, a) ->", "b - 2*a"),
    ] {
        assert_eq!(
            try_worksheet(&[definition, source]).as_deref(),
            Ok(expected),
            "{definition}; {source}"
        );
    }
    // A function defined through itself stays a call instead of looping.
    assert!(try_worksheet(&["r(n) := n*r(n-1)", "r(3) ->"]).is_ok());
}

#[test]
fn solve_accepts_equations_systems_and_modifiers() {
    check(&[
        ("x^2 - 5*x + 6 -> solve, x", "[2, 3]"),
        ("x^2 == 2 -> solve, x", "[sqrt(2), -sqrt(2)]"),
        ("2*x + 6 -> solve", "-3"),
        ("x^3 - 1 -> solve, x, real", "1"),
        (
            "x^3 - 1 -> solve, x",
            "[1, -1/2 - sqrt(3)*i/2, -1/2 + sqrt(3)*i/2]",
        ),
        ("cos(x) == 0 -> solve, x, fully", "π/2 + π*_n"),
        ("cos(x) == 0 -> solve x -> fully", "π/2 + π*_n"),
        ("[x + y == 3, x - y == 1] -> solve, x, y", "[2, 1]"),
        (
            "[x^2 + y^2 == 5, x + y == 3] -> solve, x, y",
            "[1, 2; 2, 1]",
        ),
        ("x^2 - 2 -> solve, x -> float, 5", "[1.4142, -1.4142]"),
    ]);
    for (source, reason) in [
        ("x^2 == -1 -> solve, x, real", "no solution"),
        ("x == x -> solve, x", "every value"),
        ("x^2 + x -> solve, y", "does not contain y"),
        ("sin(x) - x -> solve, x", "unsupported"),
    ] {
        let error = try_worksheet(&[source]).unwrap_err();
        assert!(error.contains(reason), "{source}: {error}");
    }
}

#[test]
fn series_limits_rewrites_and_fractions() {
    check(&[
        ("exp(x) -> series, x, 5", "1 + x + x^2/2 + x^3/6 + x^4/24"),
        (
            "exp(x) -> series, x = 1, 3",
            "e + e*(x - 1) + e*(x - 1)^2/2",
        ),
        ("exp(x) -> series(x, 0, 3)", "1 + x + x^2/2"),
        ("1/sin(x) -> series, x, 3", "1/x + x/6"),
        ("sin(x)/x -> limit, x, 0", "1"),
        ("1/x -> limit, x = 0, right", "∞"),
        ("cos(x) -> rewrite, exp", "(exp(-i*x) + exp(i*x))/2"),
        ("1+i -> rewrite, polar", "sqrt(2)*exp(π*i/4)"),
        ("(1+2i)/(3-4i) -> complex", "-1/5 + 2*i/5"),
        ("sqrt(2) -> confrac, 2, fraction", "1 + 1/(2 + 1/(2 + 1/2))"),
        ("x^2/(x+1) -> confrac, fraction", "x^2/(x + 1)"),
        ("(x+1)^2 == 4 -> expand", "x^2 + 2*x + 1 == 4"),
        ("1/(x^2-1) -> parfrac", "1/(2*(x - 1)) - 1/(2*(x + 1))"),
    ]);
}

#[test]
fn transforms_and_their_inverses() {
    check(&[
        ("exp(-a*t)*sin(w*t) -> laplace, t, s", "w/((s + a)^2 + w^2)"),
        ("1/(s^2+4) -> invlaplace", "sin(2*t)/2"),
        ("exp(-t^2) -> fourier", "sqrt(π)*exp(-ω^2/4)"),
        ("exp(-w^2/4) -> invfourier", "exp(-t^2)/sqrt(π)"),
        ("2^n -> ztrans", "z/(z - 2)"),
        ("z/(z-2) -> invztrans", "2^n"),
        ("laplace(t^2, t, s) ->", "2/s^3"),
        ("invlaplace(1/s^3, s, t) ->", "t^2/2"),
        ("invztrans(z/(z-1), z, n) ->", "1"),
    ]);
}

#[test]
fn malformed_keywords_are_errors() {
    for source in [
        "x + 1 -> foo",
        "exp(x) -> series, x, 1.5",
        "exp(x) -> series, x, 100000",
        "x + y -> limit, x",
        "x*y -> series",
        "x -> simplify, nonsense",
        "x^2 -> solve, 3",
    ] {
        assert!(try_worksheet(&[source]).is_err(), "{source}");
    }
}

#[test]
fn higher_degree_equations_and_factors() {
    check(&[
        (
            "x^4 - 10*x^2 + 1 -> solve, x, real",
            "[sqrt(5 - 2*sqrt(6)), sqrt(5 + 2*sqrt(6)), -sqrt(5 - 2*sqrt(6)), -sqrt(5 + 2*sqrt(6))]",
        ),
        ("x^4 + 4 -> factor", "(x^2 - 2*x + 2)*(x^2 + 2*x + 2)"),
        ("x^5 - x + 1 -> solve, x, real -> float, 6", "-1.1673"),
        ("int(1/(x^4 + 1), x, 0, ∞) ->", "π*sqrt(2)/4"),
        ("int(1/(2 + cos(x)), x, 0, 2*π) ->", "2*π*sqrt(3)/3"),
    ]);
}

#[test]
fn assumptions_reach_operators_inside_the_expression() {
    check(&[
        ("int(exp(-a*x), x, 0, ∞) -> assume, a > 0", "1/a"),
        ("lim(exp(a*x), x, ∞) -> assume, a < 0", "0"),
        // The order of the keywords does not matter.
        ("exp(a*x) -> limit, x, ∞ -> assume, a > 0", "∞"),
    ]);
    let error = try_worksheet(&["lim(exp(a*x), x, ∞) ->"]).unwrap_err();
    assert!(error.contains("assume"), "{error}");
}

#[test]
fn step_and_impulse_functions() {
    check(&[
        ("Φ(t - 2) -> laplace", "exp(-2*s)/s"),
        ("exp(-3*s)/s -> invlaplace", "Φ(t - 3)"),
        ("1 -> invlaplace, s", "Δ(t)"),
        ("Δ(t) -> fourier", "1"),
        ("int(Δ(t - 3)*t^2, t, -∞, ∞) ->", "9"),
        ("diff(Φ(t), t) ->", "Δ(t)"),
        ("δ(n, 3) -> ztrans", "1/z^3"),
    ]);
}

#[test]
fn worksheet_definitions_replace_step_and_impulse_functions() {
    for (definition, source, expected) in [
        ("Δ(a, b) := b - a", "Δ(p, q) ->", "q - p"),
        ("Φ(x) := x^2", "diff(Φ(x), x) ->", "2*x"),
    ] {
        assert_eq!(try_worksheet(&[definition, source]).unwrap(), expected);
    }
}

/// Results of Mathcad's own engine for the same statements.
#[test]
fn series_count_terms_from_the_first_power() {
    check(&[
        ("sin(x) -> series", "x - x^3/6 + x^5/120"),
        ("sin(x) -> series, 8", "x - x^3/6 + x^5/120 - x^7/5040"),
        ("cos(x) -> series, 8", "1 - x^2/2 + x^4/24 - x^6/720"),
        ("sin(x)^2 -> series, 4", "x^2 - x^4/3"),
        ("1/sin(x) -> series, 4", "1/x + x/6"),
        ("sqrt(sin(x)) -> series, 3", "sqrt(x) - x^(5/2)/12"),
        ("x^3 + x -> series, 2", "x"),
        ("exp(x*y) -> series, x, y, 5", "1 + x*y + x^2*y^2/2"),
    ]);
    assert!(try_worksheet(&["exp(x) -> series, x, 0"]).is_err());
    assert!(try_worksheet(&["abs(x) -> series, 3"]).is_err());
}

#[test]
fn continued_fractions_are_vectors_matrices_or_nested() {
    check(&[
        ("π -> confrac", "[3, 7, 15, 1, 292, 1, 1, 1]"),
        ("π -> confrac, 4", "[3, 7, 15]"),
        ("π -> confrac, 4, matrix", "[3, 1; 7, 1; 15, 0]"),
        ("π -> confrac, 4, fraction", "3 + 1/(7 + 1/15)"),
        ("-π -> confrac, 6", "[-4, 1, 6, 15, 1]"),
        ("22/7 -> confrac", "[3, 7]"),
        ("12345/67891 -> confrac, 5", "[0, 5, 2, 474]"),
        ("exp(x) -> confrac, 5", "[1, x; 1, x; -2, x; -3, x; 2, 0]"),
        ("sin(x) -> confrac, 6", "[0, x; 1, x^2; 6, x^2; -10/7, 0]"),
        ("tan(x) -> confrac, 4, fraction", "x/(1 - x^2/3)"),
    ]);
}

#[test]
fn factor_uses_named_roots_and_domains() {
    check(&[
        ("x^2 - 2 -> factor", "x^2 - 2"),
        (
            "x^4 - 4 -> factor, sqrt(2)",
            "(x^2 + 2)*(x + sqrt(2))*(x - sqrt(2))",
        ),
        (
            "x^2 - 2*y^2 -> factor, sqrt(2)",
            "(-sqrt(2)*y + x)*(sqrt(2)*y + x)",
        ),
        ("x^2 + 1 -> factor, sqrt(-1)", "(x + i)*(x - i)"),
        (
            "x^2 + 2*x + 5 -> factor, complex",
            "(x + 1 - 2*i)*(x + 1 + 2*i)",
        ),
        ("x^2 + 2*x + 5 -> factor, real", "x^2 + 2*x + 5"),
        ("x^2 - y^2 -> factor", "(y + x)*(-y + x)"),
        ("a*x + b*x + a*y + b*y -> factor", "(b + a)*(y + x)"),
    ]);
    let product = try_worksheet(&["x^4 - 10*x^2 + 1 -> factor, sqrt(2), sqrt(3)"]).unwrap();
    assert_eq!(product.matches(")*(").count(), 3, "{product}");
    let decimal = try_worksheet(&["x^2 - 2 -> factor, domain = real"]).unwrap();
    assert!(decimal.contains("1.414"), "{decimal}");
    assert!(try_worksheet(&["x^2 - 2 -> factor, y"]).is_err());
}
