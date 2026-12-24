//! Discontinuities and extrema: `discontPoints`, `localMinima` and the like.

use mathcrab_core::Statement;
use mathcrab_document::symbolic::SymbolicSeeds;
use mathcrab_parser::parse_statement;

fn resolve(source: &str) -> Result<String, String> {
    let mut seeds = SymbolicSeeds::default();
    let define = parse_statement("g(x) := x^3 + x^2 - 4*x - 2").unwrap();
    seeds.define(&define);
    let statement = parse_statement(source).unwrap_or_else(|error| panic!("{source}: {error}"));
    let value = seeds.resolve(&statement).symbolic.expect("symbolic")?;
    let text = value.worksheet_text();
    assert!(
        matches!(parse_statement(&text), Ok(Statement::Evaluate(_))),
        "the worksheet cannot typeset {text}"
    );
    Ok(text)
}

#[track_caller]
fn check(cases: &[(&str, &str)]) {
    for (source, expected) in cases {
        let shown = resolve(source).unwrap_or_else(|error| panic!("{source}: {error}"));
        assert_eq!(&shown, expected, "{source}");
    }
}

#[test]
fn points_without_a_value() {
    check(&[
        ("discontPoints(1/x, x) ->", "[0]"),
        ("discontPoints(x^2, x) ->", "[undefined]"),
        // Without an interval the points are complex numbers.
        ("discontPoints(1/(x^2 + 1), x) ->", "[i, -i]"),
        ("discontPoints(1/(x^2 + 1), x, 0, 2) ->", "[undefined]"),
        ("discontPoints(1/(x^2 - 3*x + 2), x) ->", "[1, 2]"),
        ("discontPoints(a/(x - a), x) ->", "[a]"),
        ("discontPoints(exp(1/x), x) ->", "[0]"),
        ("discontPoints(ln(x), x) ->", "[0]"),
        ("discontPoints(sign(x - 2), x) ->", "[2]"),
        ("discontPoints(floor(x), x, 0, 3) ->", "[0, 1, 2, 3]"),
        // The poles of the gamma function end at zero.
        ("discontPoints(Γ(x), x, -3, 3) ->", "[-3, -2, -1, 0]"),
    ]);
}

#[test]
fn periodic_points() {
    check(&[
        ("discontPoints(1/sin(x), x) ->", "[0]"),
        ("discontPoints(1/sin(x), x) -> fully", "[π*_n]"),
        ("discontPoints(tan(x), x, 0, 10) ->", "[π/2, 3*π/2, 5*π/2]"),
        ("isContinuous(1/sin(x), x) ->", "0"),
        ("isContinuous(1/sin(x), x, 1, 2) ->", "1"),
        ("isContinuous(abs(x)/x, x, -1, 1) ->", "0"),
    ]);
    assert!(resolve("discontPoints(Γ(x), x) -> fully").is_err());
}

#[test]
fn local_extrema() {
    check(&[
        (
            "localMaxima(g(x), x) ->",
            "[-1/3 - sqrt(13)/3, 26*sqrt(13)/27 - 16/27]",
        ),
        // The name of the function is enough.
        (
            "localMinima(g, x) ->",
            "[sqrt(13)/3 - 1/3, -16/27 - 26*sqrt(13)/27]",
        ),
        ("localExtrema(x + 1/x, x) ->", "[1, 2; -1, -2]"),
        ("localExtrema(abs(x^2 - 1), x) ->", "[-1, 0; 1, 0; 0, 1]"),
        ("localExtrema((x - 1)^3, x) ->", "[undefined]"),
        ("localExtrema(x*exp(-x), x) ->", "[1, exp(-1)]"),
        ("localExtrema(5, x) ->", "[x, 5]"),
        // An end of the interval counts where the slope is zero.
        ("localExtrema(x^2, x, 0, 2) ->", "[0, 0]"),
        ("localExtrema(x, x, 0, 2) ->", "[undefined]"),
    ]);
}

#[test]
fn extrema_of_periodic_functions() {
    check(&[
        ("localExtrema(sin(x), x) ->", "[3*π/2, -1; π/2, 1]"),
        (
            "localExtrema(sin(x), x) -> fully",
            "[3*π/2 + 2*π*_n, -1; π/2 + 2*π*_n, 1]",
        ),
        (
            "localMaxima(sin(x), x, 0, 20) ->",
            "[π/2, 1; 5*π/2, 1; 9*π/2, 1]",
        ),
        (
            "localExtrema(sin(x) + cos(x), x) ->",
            "[5*π/4, -sqrt(2); π/4, sqrt(2)]",
        ),
        ("globalMaxima(cos(x)^2, x) -> fully", "[π*_n, 1]"),
        (
            "localMaxima(x + 2*sin(x), x) -> fully",
            "[2*π/3 + 2*π*_n, sqrt(3) + 2*π/3 + 2*π*_n]",
        ),
        // Poles between the extrema are none themselves.
        (
            "localExtrema(1/cos(x), x) -> fully",
            "[2*π*_n, 1; π*(2*_n + 1), -1]",
        ),
    ]);
}

#[test]
fn global_extrema() {
    check(&[
        ("globalExtrema(g(x), x) ->", "[-∞, -∞; ∞, ∞]"),
        ("globalMaxima(g(x), x, 0, 2) ->", "[2, 2]"),
        (
            "globalExtrema(x^4 - 2*x^2, x, -1, 1) ->",
            "[-1, -1; 1, -1; 0, 0]",
        ),
        // Values that are only approached.
        ("globalExtrema(exp(-x^2), x) ->", "[-∞, 0; ∞, 0; 0, 1]"),
        ("globalExtrema(1/x, x, 0, 2) ->", "[2, 1/2; 0, ∞]"),
        ("globalExtrema(x*ln(x), x) ->", "[exp(-1), -exp(-1); ∞, ∞]"),
        ("globalExtrema(sqrt(4 - x^2), x) ->", "[-2, 0; 2, 0; 0, 2]"),
        ("globalExtrema(tan(x), x) ->", "[π/2, -∞; π/2, ∞]"),
        (
            "globalMaxima(exp(-x)*sin(x), x, 0, ∞) ->",
            "[π/4, sqrt(2)*exp(-π/4)/2]",
        ),
    ]);
}

#[test]
fn a_bounded_interval_has_decimal_points() {
    check(&[(
        "localMaxima(x^3/(exp(x) - 1), x, 0, 10) -> float, 6",
        "[2.82144, 1.42144]",
    )]);
    let open = resolve("localMaxima(x^3/(exp(x) - 1), x) ->").unwrap_err();
    assert!(open.contains("an interval with two finite ends"), "{open}");
}

#[test]
fn wrong_arguments() {
    for (source, expected) in [
        ("discontPoints(1/x) ->", "needs an expression, its variable"),
        ("discontPoints(1/x, 2) ->", "expects a variable name"),
        ("localMinima(a*x^2, x) ->", "need a value for a"),
        ("localMinima(x^2, x, 2, 0) ->", "begin below its end"),
        ("localMinima(x^2, x, 0, b) ->", "must be real numbers"),
    ] {
        let error = resolve(source).unwrap_err();
        assert!(error.contains(expected), "{source}: {error}");
    }
}

#[test]
fn equations_with_sine_and_cosine() {
    check(&[
        ("sin(x) + cos(x) -> solve, x", "3*π/4"),
        ("3*sin(x) + 4*cos(x) - 5 -> solve, x", "atan(3/4)"),
        ("x^2*exp(-x^2) - exp(-x^2) -> solve, x", "[-1, 1]"),
        ("sqrt(13)^3 ->", "13*sqrt(13)"),
    ]);
}
