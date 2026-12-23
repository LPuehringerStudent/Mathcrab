//! Loops, integrands and recursive functions of real numbers run in compiled
//! form. These worksheets cross the boundary back to the general evaluator:
//! control flow, rollback, growth, units, limits and errors.

use mathcrab_core::{Environment, Expr, Statement, Value, ValueError};
use mathcrab_parser::{ParseError, parse_statement};

fn worksheet(definitions: &[&str]) -> Environment {
    let mut env = Environment::new();
    for definition in definitions {
        env.exec(&parse_statement(definition).unwrap()).unwrap();
    }
    env
}

fn parse_expression(source: &str) -> Result<Expr, ParseError> {
    parse_statement(source).map(|statement| match statement {
        Statement::Evaluate(expr) => expr,
        other => panic!("not an evaluation: {other:?}"),
    })
}

fn eval(env: &Environment, source: &str) -> Result<Value, ValueError> {
    env.eval(&parse_expression(source).unwrap())
}

/// Assert that both sources evaluate to the same value.
#[track_caller]
fn same(env: &Environment, source: &str, expected: &str) {
    assert_eq!(eval(env, source).unwrap(), eval(env, expected).unwrap());
}

#[test]
fn loops_honour_break_continue_and_return() {
    let env = Environment::new();
    same(
        &env,
        "{ s <- 0; for i in 1..100 { if mod(i, 2) == 0 { continue }; if i > 9 { break }; s <- s + i }; s }",
        "25",
    );
    same(
        &env,
        "{ for i in 1..100 { if i^2 > 200 { return i } }; 0 }",
        "15",
    );
}

#[test]
fn else_if_is_skipped_after_a_match_but_also_if_is_not() {
    let env = Environment::new();
    let count = |keyword: &str| {
        format!(
            "{{ a <- 0; b <- 0; c <- 0; for i in 1..9 {{ if i > 3 {{ a <- a + 1 }} {keyword} if i > 6 {{ b <- b + 1 }} else {{ c <- c + 1 }} }}; [a, b, c] }}"
        )
    };
    same(&env, &count("else"), "[6, 0, 3]");
    same(&env, &count("also"), "[6, 3, 3]");
}

#[test]
fn an_error_deep_in_a_loop_keeps_the_writes_made_before_it() {
    let env = Environment::new();
    same(
        &env,
        "{ v <- [0, 0]; n <- 0; try { for i in 0..20 { v[0] <- v[0] + 1; n <- i; v[1] <- 1 / (12 - i) } } on error { n <- -n }; [v[0], v[1], n] }",
        "[13, 1, -12]",
    );
}

#[test]
fn arrays_grow_and_cells_update_inside_loops() {
    let env = Environment::new();
    same(
        &env,
        "{ v <- [0]; for i in 1..40 { v[i] <- v[i - 1] + i }; [length(v), v[40]] }",
        "[41, 820]",
    );
    same(
        &env,
        "{ A <- [1, 0; 0, 1]; for i in 1..10 { A[0, 1] <- A[0, 1] + A[1, 1] * i }; A }",
        "[1, 55; 0, 1]",
    );
}

#[test]
fn values_that_stop_being_real_continue_in_the_general_evaluator() {
    let env = worksheet(&["h(x) := x^2 - 1"]);
    same(
        &env,
        "{ z <- 1; for k in 1..20 { if k == 11 { z <- z * 1i }; z <- z + 1 }; z }",
        "10 + 11i",
    );
    same(
        &env,
        "{ d <- 0 m; for i in 1..20 { d <- d + i * (1 m) }; d }",
        "210 m",
    );
    same(
        &env,
        "{ s <- 0; for i in 1..10 { s <- s + h(i) }; s }",
        "375",
    );
}

#[test]
fn compiled_programs_consume_the_step_budget() {
    let looping = "{ s <- 0; for i in 1..100 { s <- s + i }; s }";
    let recursive = "f(20)";
    let mut env = worksheet(&["f(n) := { if n < 1 { return 0 }; n + f(n - 1) }"]);
    // The smallest sufficient budget is exact: one step fewer must fail.
    for (source, steps) in [(looping, 203), (recursive, 42)] {
        env.set_max_program_steps(steps);
        assert!(eval(&env, source).is_ok(), "{source}");
        env.set_max_program_steps(steps - 1);
        assert_eq!(
            eval(&env, source),
            Err(ValueError::ProgramStepLimitExceeded { limit: steps - 1 }),
            "{source}"
        );
    }
}

#[test]
fn recursion_reports_errors_and_limits() {
    let env = worksheet(&[
        "fact(n) := if(n <= 1, 1, n * fact(n - 1))",
        "fib(n) := { if n < 2 { return n }; fib(n - 1) + fib(n - 2) }",
        "bad(n) := if(n < 1, 1 / n, bad(n - 1))",
        "endless(n) := endless(n + 1)",
    ]);
    same(&env, "fact(10)", "3628800");
    same(&env, "fib(15)", "610");
    assert_eq!(eval(&env, "bad(5)"), eval(&env, "1 / 0"));
    assert!(matches!(
        eval(&env, "endless(0)"),
        Err(ValueError::RecursionLimitExceeded { name, .. }) if name == "endless"
    ));
}

#[test]
fn nested_calls_parse_in_linear_time() {
    let mut source = String::from("1");
    for _ in 0..40 {
        source = format!("max({source}, 2)");
    }
    same(&Environment::new(), &source, "2");
}

#[test]
fn error_positions_count_characters_not_bytes() {
    let error = |source: &str| parse_expression(source).unwrap_err();
    assert_eq!(error("α + β * )"), error("a + b * )"));
}
