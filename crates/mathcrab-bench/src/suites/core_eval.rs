//! Numeric evaluation: arithmetic, linear algebra, calculus, solvers, signal
//! processing and worksheet programs.

use mathcrab_app::solve_block_ui::evaluate_solve_block;
use mathcrab_core::{FormatOptions, Matrix, Number, Statement, Value};
use mathcrab_document::{Position, RegionKind, SolveBlock, SolveBlockChild, SolveBlockRole};

use super::{check, environment, parse, text};
use crate::runner::{Benchmark, timed};

/// Ten arithmetic operations; evaluated 1000 times per benchmark operation.
const ARITHMETIC_REPEATS: usize = 1000;

const OSCILLATOR: &str = "D(x, y) := [y[1], -y[0]]";

/// `(name, definitions, expression)` evaluated once per operation.
const EXPRESSIONS: &[(&str, &[&str], &str)] = &[
    (
        "calculus/integral",
        &["f(x) := x^2 * exp(-x) * sin(3 * x)"],
        "integral(f, 0, 5)",
    ),
    (
        "calculus/integral_operator",
        &[],
        "∫(x^2 * exp(-x) * sin(3 * x), x, 0, 5)",
    ),
    (
        "calculus/romberg",
        &["f(x) := x^2 * exp(-x) * sin(3 * x)"],
        "romberg(f, 0, 5)",
    ),
    (
        "calculus/deriv",
        &["f(x) := sin(x)^2 * exp(-x)"],
        "deriv(f, 1.3)",
    ),
    (
        "calculus/deriv_order2",
        &["f(x) := sin(x)^2 * exp(-x)"],
        "deriv(f, 1.3, 2)",
    ),
    ("calculus/sum_1000", &[], "sum(1 / k^2, k, 1, 1000)"),
    ("calculus/limit", &[], "lim(sin(x) / x, x, 0)"),
    (
        "solver/root",
        &["f(x) := cos(x) - x"],
        "root(f(x), x, 0, 1)",
    ),
    // (x-1)(x-2)...(x-12) is ill-conditioned; a scaled Chebyshev-like set of
    // coefficients keeps the degree-12 problem well posed.
    (
        "solver/polyroots_deg12",
        &[],
        "polyroots([1, -3, 2, 5, -7, 1, 4, -2, 6, -1, 3, -4, 2])",
    ),
    (
        "ode/rkfixed_500",
        &[OSCILLATOR],
        "rkfixed([1, 0], 0, 20, 500, D)",
    ),
    (
        "ode/rkadapt_500",
        &[OSCILLATOR],
        "Rkadapt([1, 0], 0, 20, 500, D)",
    ),
    (
        "ode/radau_500",
        &[OSCILLATOR],
        "Radau([1, 0], 0, 20, 500, D)",
    ),
    ("stdlib/j0_x1000", &[], "sum(J0(k / 25), k, 1, 1000)"),
    ("stdlib/gamma_x1000", &[], "sum(Gamma(k / 100), k, 1, 1000)"),
    ("stdlib/erf_x1000", &[], "sum(erf(k / 250), k, 1, 1000)"),
    (
        "program/for_10k",
        &["f(n) := { s <- 0; for k in 1..n { s <- s + k / (k + 1) }; s }"],
        "f(10000)",
    ),
    (
        "program/while_collatz",
        &[
            "f(n) := { i <- 0; while n > 1 { if mod(n, 2) == 0 { n <- n / 2 } else { n <- 3 * n + 1 }; i <- i + 1 }; i }",
        ],
        "f(6171)",
    ),
    (
        "program/recursion_fib18",
        &["fib(n) := { if n < 2 { return n }; fib(n - 1) + fib(n - 2) }"],
        "fib(18)",
    ),
    (
        "program/array_index_1000",
        &[
            "f(n) := { v[n - 1] <- 0; v[0] <- 1; for k in 1..(n - 1) { v[k] <- v[k - 1] * 0.5 + k }; v[n - 1] }",
        ],
        "f(1000)",
    ),
];

const LINEAR_ALGEBRA: &[&str] = &["det", "inv", "lu", "qr", "cholesky", "svd", "eigenvals"];

pub(super) fn benchmarks() -> Vec<Benchmark> {
    let mut benchmarks = vec![
        arithmetic(
            "scalar",
            &["a := 1.25", "b := 3.5", "c := 0.75"],
            "((a + b) * c - a / b) * (a - c) + b * c - a / (b + c)",
        ),
        arithmetic(
            "units",
            &[
                "F := 12 * kN",
                "L := 6 * m",
                "A := 80 * cm^2",
                "W := 2 * kJ",
            ],
            "(F * L + W) / A - F / A * (L + L) + (F * L - W) / A + F * L / A",
        ),
    ];
    for size in [20, 60] {
        for function in LINEAR_ALGEBRA {
            let values = move || vec![("A", matrix(size, *function == "cholesky"))];
            benchmarks.push(expression(
                format!("linalg/{function}_{size}x{size}"),
                &[],
                values,
                format!("{function}(A)"),
            ));
        }
    }
    for (name, lines, source) in EXPRESSIONS {
        benchmarks.push(expression(
            (*name).into(),
            lines,
            Vec::new,
            (*source).into(),
        ));
    }
    for (name, source) in [
        ("regress_200", "regress(x, y, 3)"),
        ("cspline_200", "cspline(x, y)"),
    ] {
        let values = || vec![("x", samples(200, |k| k)), ("y", samples(200, signal))];
        benchmarks.push(expression(
            format!("stdlib/{name}"),
            &[],
            values,
            source.into(),
        ));
    }
    for size in [1024, 4096] {
        let values = move || vec![("v", samples(size, signal))];
        benchmarks.push(expression(
            format!("signal/cfft_{size}"),
            &[],
            values,
            "cfft(v)".into(),
        ));
    }
    benchmarks.push(solve_block(
        "find",
        &["x^2 + y^2 == 25", "x * y == 12"],
        "Find(x, y) =",
    ));
    benchmarks.push(solve_block(
        "minimize",
        &["x + y >= 1"],
        "Minimize(f(x, y), x, y) =",
    ));
    benchmarks
}

fn expression(
    name: String,
    lines: &'static [&'static str],
    values: impl FnOnce() -> Vec<(&'static str, Result<Value, String>)> + 'static,
    source: String,
) -> Benchmark {
    Benchmark::new(format!("core_eval/{name}"), move || {
        let mut env = environment(lines)?;
        for (name, value) in values() {
            env.define(name, value?);
        }
        let Statement::Evaluate(expr) = parse(&source)? else {
            return Err(format!("{source} is not an expression"));
        };
        Ok(timed(move || env.eval(&expr).map_err(text).and_then(check)))
    })
}

fn arithmetic(name: &str, lines: &'static [&'static str], source: &'static str) -> Benchmark {
    Benchmark::new(format!("core_eval/arithmetic/{name}_10k_ops"), move || {
        let env = environment(lines)?;
        let Statement::Evaluate(expr) = parse(source)? else {
            return Err(format!("{source} is not an expression"));
        };
        Ok(timed(move || {
            for _ in 0..ARITHMETIC_REPEATS {
                std::hint::black_box(env.eval(&expr).map_err(text).and_then(check)?);
            }
            Ok::<_, String>(())
        }))
    })
}

fn solve_block(
    name: &str,
    constraints: &'static [&'static str],
    solver: &'static str,
) -> Benchmark {
    Benchmark::new(format!("core_eval/solver/{name}"), move || {
        let env = environment(&["f(x, y) := (x - 2)^2 + (y + 1)^2 + x * y / 4"])?;
        let guesses = ["x := 3.5", "y := 2"].map(|source| (SolveBlockRole::Guess, source));
        let constraints = constraints
            .iter()
            .map(|source| (SolveBlockRole::Constraint, *source));
        let mut children = Vec::new();
        let mut worksheet = mathcrab_document::Worksheet::default();
        for (role, source) in guesses
            .into_iter()
            .chain(constraints)
            .chain([(SolveBlockRole::Solver, solver)])
        {
            let y = children.len() as f32 * 20.0;
            let id = worksheet.add(Position { x: 0.0, y }, RegionKind::Math(parse(source)?));
            let region = worksheet.remove_region(id).ok_or("region vanished")?;
            children.push(SolveBlockChild { role, region });
        }
        let block = SolveBlock { children };
        let options = FormatOptions::default();
        Ok(timed(move || evaluate_solve_block(&block, &env, &options)))
    })
}

/// Deterministic, diagonally dominant matrix; optionally symmetric.
fn matrix(size: usize, symmetric: bool) -> Result<Value, String> {
    let mut data = Vec::with_capacity(size * size);
    for row in 0..size {
        for col in 0..size {
            let (i, j) = if symmetric {
                (row.min(col), row.max(col))
            } else {
                (row, col)
            };
            let diagonal = if row == col { size as f64 } else { 0.0 };
            data.push(real(diagonal + (i as f64 * 7.0 + j as f64 * 13.0).sin())?);
        }
    }
    Matrix::new(size, size, data)
        .map(Value::Matrix)
        .map_err(text)
}

fn samples(count: usize, f: fn(f64) -> f64) -> Result<Value, String> {
    let values = (0..count).map(|k| real(f(k as f64)));
    Value::vector(values.collect::<Result<_, _>>()?).map_err(text)
}

fn signal(k: f64) -> f64 {
    (k * 0.1).sin() + 0.5 * (k * 0.37).cos()
}

fn real(value: f64) -> Result<Value, String> {
    Number::real(value).map(Value::Number).map_err(text)
}
