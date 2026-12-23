//! WP-30 command parsing, rendering and execution round-trips.

mod common;

use common::{parse, render};
use mathcrab_symbolic::{
    CommandResult, LimitResult, NoCancel, SeriesResult, SolveResult, SolveSystemResult,
    SymbolicContext, parse_command, parse_symbolic, render_canonical, render_command,
};

#[test]
fn new_commands_round_trip_through_render_and_parse() {
    let commands = [
        "solve(2*x + 6 == 0, x)",
        "solve(x^2 == 4, x, real)",
        "solve(x^2 == 4, x, complex)",
        "solve(x^2 == 4, x, fully)",
        "solve(sin(x) == 1/2, x, all)",
        "solve([x + y == 3, x - y == 1], [x, y])",
        "solve([x + y == 3, x - y == 1], [x, y], real)",
        "solve(x - 1, x)",
        "diff(x^3, x)",
        "diff(x^3, x, 2)",
        "integrate(x^2, x)",
        "integrate(x, x, 0, 1)",
        "series(exp(x), x, 0, 3)",
        "series(exp(x), x)",
        "series(exp(x), x, 3)",
        "limit(sin(x)/x, x, 0)",
        "limit(1/x, x, 0, right)",
        "limit(1/x, x, 0, left)",
        "limit(1/x, x, -infinity)",
        "rewrite(sin(x), exp)",
        "rewrite(cos(x), sin)",
        "rewrite(3 + 4*i, polar)",
        "rewrite(exp(i*x), rectangular)",
        "confrac(x^2/(x + 1), x)",
        "confrac(x^2/(x + 1), x, 4)",
        "confrac(47/23)",
        "confrac(47/23, 4)",
        "laplace(exp(2*t), t, s)",
        "laplace(t^2)",
        "invlaplace(1/(s - 2), s, t)",
        "fourier(exp(-t^2), t, w)",
        "invfourier(exp(-w^2), w, t)",
        "ztrans(n^2, n, z)",
        "invztrans(z/(z - 2), z, n)",
    ];
    for input in commands {
        let parsed = parse_command(input).unwrap_or_else(|error| panic!("parse {input}: {error}"));
        let rendered = render_command(&parsed);
        let reparsed = parse_command(&rendered)
            .unwrap_or_else(|error| panic!("reparse '{rendered}' from '{input}': {error}"));
        assert_eq!(
            parsed, reparsed,
            "round-trip mismatch for {input} -> {rendered}"
        );
    }
    for invalid in [
        "solve(x == 1, x, bogus)",
        "solve([x == 1], [])",
        "rewrite(sin(x), bogus)",
        "series(exp(x), x, 0, x)",
        "limit(1/x, x, 0, sideways)",
    ] {
        assert!(
            parse_command(invalid).is_err(),
            "expected parse error for {invalid}"
        );
    }
}

#[test]
fn command_execution_returns_structured_results() {
    let mut context = SymbolicContext::default();
    let solve = parse_command("solve(x^2 == 4, x)").unwrap();
    match context.execute(&solve, &NoCancel).unwrap() {
        CommandResult::Solved(SolveResult::Solutions { roots, .. }) => {
            assert_eq!(roots.len(), 2);
        }
        other => panic!("unexpected solve result {other:?}"),
    }
    let system = parse_command("solve([x + y == 3, x - y == 1], [x, y])").unwrap();
    match context.execute(&system, &NoCancel).unwrap() {
        CommandResult::SolvedSystem(SolveSystemResult::Solutions { solutions, .. }) => {
            assert_eq!(solutions.len(), 1);
        }
        other => panic!("unexpected system result {other:?}"),
    }
    let diff = parse_command("diff(x^3, x)").unwrap();
    let result = context.execute(&diff, &NoCancel).unwrap();
    assert_eq!(result.as_expr().map(render), Some("3*x^2".to_string()));
    let integrate = parse_command("integrate(x, x, 0, 1)").unwrap();
    let result = context.execute(&integrate, &NoCancel).unwrap();
    assert_eq!(result.as_expr().map(render), Some("1/2".to_string()));
    let series = parse_command("series(exp(x), x, 0, 3)").unwrap();
    match context.execute(&series, &NoCancel).unwrap() {
        CommandResult::Series(SeriesResult {
            polynomial,
            variable,
            order,
        }) => {
            assert_eq!(
                render_canonical(&polynomial),
                render_canonical(&parse("1 + x + 1/2*x^2 + 1/6*x^3"))
            );
            assert_eq!(variable.as_str(), "x");
            assert_eq!(order, 4);
        }
        other => panic!("unexpected series result {other:?}"),
    }
    let limit = parse_command("limit(1/x, x, 0, right)").unwrap();
    match context.execute(&limit, &NoCancel).unwrap() {
        CommandResult::Limit(LimitResult::PositiveInfinity) => {}
        other => panic!("unexpected limit result {other:?}"),
    }
    let rewrite = parse_command("rewrite(exp(i*x), rectangular)").unwrap();
    let result = context.execute(&rewrite, &NoCancel).unwrap();
    assert_eq!(
        result.as_expr().map(render_canonical),
        Some(render_canonical(&parse("cos(x) + i*sin(x)")))
    );
    let confrac = parse_command("confrac(x^2/(x + 1), x)").unwrap();
    let result = context.execute(&confrac, &NoCancel).unwrap();
    assert!(result.as_expr().is_some());
    let laplace = parse_command("laplace(t, t, s)").unwrap();
    let result = context.execute(&laplace, &NoCancel).unwrap();
    assert_eq!(result.as_expr().map(render), Some("s^(-2)".to_string()));
    let zero_terms = parse_command("confrac(x, 0)").unwrap();
    assert!(matches!(
        context.execute(&zero_terms, &NoCancel),
        Err(mathcrab_symbolic::SymbolicError::InvalidInput { .. })
    ));
}

#[test]
fn solve_without_equation_equals_zero_and_default_transform_variables() {
    let command = parse_command("solve(x - 1, x)").unwrap();
    let mut context = SymbolicContext::default();
    match context.execute(&command, &NoCancel).unwrap() {
        CommandResult::Solved(SolveResult::Solutions { roots, .. }) => {
            assert_eq!(render(&roots[0].value), "1");
        }
        other => panic!("unexpected {other:?}"),
    }
    let command = parse_command("laplace(t^2)").unwrap();
    let rendered = render_command(&command);
    assert_eq!(rendered, "laplace(t^2, t, s)");
    assert_eq!(parse_command(&rendered).unwrap(), command);
    assert_eq!(parse_symbolic("x^2 + 1").unwrap(), parse("x^2 + 1"));
}

#[test]
fn prime_marks_belong_to_symbol_names() {
    for name in ["x'", "y''", "z′"] {
        let source = format!("{name} + {name}");
        let expr = mathcrab_symbolic::parse_symbolic(&source).expect(name);
        assert!(expr.to_string().contains(name), "{expr}");
    }
    assert!(mathcrab_symbolic::parse_symbolic("'x").is_err());
}
