//! Programs, sums and ODE systems that run on the register machine have to
//! give exactly what the plain sequence of `f64` operations gives.

use mathcrab_core::{Environment, Number, Statement, Value, ValueError};
use mathcrab_parser::parse_statement;

fn environment(lines: &[&str]) -> Environment {
    let mut env = Environment::new();
    for line in lines {
        env.exec(&parse_statement(line).unwrap()).unwrap();
    }
    env
}

fn eval(env: &Environment, source: &str) -> Result<Value, ValueError> {
    match parse_statement(source).unwrap() {
        Statement::Evaluate(expr) => env.eval(&expr),
        other => panic!("{source}: {other:?}"),
    }
}

fn real(env: &Environment, source: &str) -> f64 {
    match eval(env, source) {
        Ok(Value::Number(Number::Real(x))) => x,
        other => panic!("{source}: {other:?}"),
    }
}

/// Loop lengths around the 64 iterations of a batch.
const LENGTHS: [u32; 8] = [1, 2, 63, 64, 65, 127, 128, 200];

#[test]
fn batched_loops_match_iteration_by_iteration_arithmetic() {
    let env = environment(&[
        "f(n) := { s <- 0.1; p <- 1; for k in 1..n { p <- p * (1 + 1 / k^2); s <- s + p / (k + 1) - k * 0.3 }; s + p }",
    ]);
    for n in LENGTHS {
        let (mut s, mut p) = (0.1_f64, 1.0_f64);
        for k in (1..=n).map(f64::from) {
            p *= 1.0 + 1.0 / (k * k);
            s = s + p / (k + 1.0) - k * 0.3;
        }
        assert_eq!(real(&env, &format!("f({n})")), s + p, "{n}");
        let sum = (1..=n).fold(0.0, |sum, k| sum + 1.0 / f64::from(k * k));
        assert_eq!(real(&env, &format!("sum(1 / k^2, k, 1, {n})")), sum, "{n}");
    }
}

#[test]
fn loops_with_jumps_and_arrays_match() {
    let env = environment(&[
        "f(n) := { v[n] <- 0; s <- 0; for k in 0..n { if mod(k, 3) == 0 { continue }; if k > 150 { break }; v[k] <- v[k - 1] * 0.5 + k; for j in 1..3 { s <- s + v[k] / j } }; s }",
    ]);
    for n in LENGTHS {
        let mut v = vec![0.0; n as usize + 1];
        let mut s = 0.0;
        for k in (0..=n as usize)
            .filter(|k| k % 3 != 0)
            .take_while(|k| *k <= 150)
        {
            v[k] = v[k - 1] * 0.5 + k as f64;
            for j in 1..=3 {
                s += v[k] / f64::from(j);
            }
        }
        assert_eq!(real(&env, &format!("f({n})")), s, "{n}");
    }
}

#[test]
fn a_failing_iteration_reports_the_error_of_the_full_evaluator() {
    let env = environment(&[
        "f(n) := { s <- 0; for k in 1..n { s <- s + 1 / (k - 100) }; s }",
        "g(n) := { s <- 1; for k in 1..n { s <- s * 1e10 }; s }",
        "h(n) := { v <- [1, 2, 3]; s <- 0; for k in 0..n { s <- s + v[k] }; s }",
    ]);
    assert!(real(&env, "f(99)").is_finite());
    assert_eq!(eval(&env, "f(120)"), Err(ValueError::DivisionByZero));
    assert!(real(&env, "g(30)").is_finite());
    assert!(eval(&env, "g(64)").is_err());
    assert_eq!(real(&env, "h(2)"), 6.0);
    assert!(eval(&env, "h(3)").is_err());
}

#[test]
fn units_follow_loops() {
    let env = environment(&[
        "F := 3 * kN",
        "f(n) := { s <- 0 * J; for k in 1..n { s <- s + F * k * m }; s }",
        "g(n) := { s <- 0 * J; for k in 1..n { s <- s + F * k }; s }",
    ]);
    for n in LENGTHS {
        let Value::Quantity(total) = eval(&env, &format!("f({n})")).unwrap() else {
            panic!("f({n}) has no unit");
        };
        let expected = (1..=n).fold(0.0, |s, k| s + 3000.0 * f64::from(k));
        assert_eq!(total.value, Number::Real(expected), "{n}");
    }
    assert_eq!(eval(&env, "g(70)"), Err(ValueError::DimensionMismatch));
}

#[test]
fn memoised_recursion_keeps_values_and_limits() {
    let env = environment(&["fib(n) := { if n < 2 { return n }; fib(n - 1) + fib(n - 2) }"]);
    let (mut a, mut b) = (0.0, 1.0);
    for n in 0..=24 {
        assert_eq!(real(&env, &format!("fib({n})")), a, "{n}");
        (a, b) = (b, a + b);
    }
    // The answers follow the definition in force, not an earlier one.
    let env = environment(&[
        "d := 1",
        "f(n) := { if n < 1 { return d }; f(n - 1) + f(n - 1) }",
    ]);
    assert_eq!(real(&env, "f(10)"), 1024.0);
    let env = environment(&["endless(n) := { if n < 0 { return n }; endless(n + 1) }"]);
    assert!(eval(&env, "endless(1)").is_err());
}

#[test]
fn stiff_and_explicit_solvers_agree_on_an_oscillator() {
    let env = environment(&["D(x, y) := [y[1], -y[0]]"]);
    for solver in ["rkfixed", "Rkadapt", "Radau"] {
        let Value::Matrix(table) = eval(&env, &format!("{solver}([1, 0], 0, 5, 200, D)")).unwrap()
        else {
            panic!("{solver} returned no table");
        };
        for row in table.data.chunks(3) {
            let [
                Value::Number(Number::Real(x)),
                Value::Number(Number::Real(y)),
                _,
            ] = row
            else {
                panic!("{solver}: {row:?}");
            };
            assert!((y - x.cos()).abs() < 1e-3, "{solver} at {x}: {y}");
        }
    }
}
