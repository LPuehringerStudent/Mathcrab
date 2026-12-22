//! Symbolic algebra on pre-parsed commands.

use mathcrab_symbolic::{NoCancel, Symbol, SymbolicContext, parse_command, parse_symbolic};

use super::text;
use crate::runner::{Benchmark, timed};

const COMMANDS: &[(&str, &str)] = &[
    (
        "simplify",
        "simplify((x^2 - 1)/(x - 1) + 2*x + 3*x - x + sin(y)^2 + cos(y)^2)",
    ),
    ("expand_trinomial_pow6", "expand((x + y + 1)^6)"),
    ("factor_deg6", "factor(x^6 - 14*x^4 + 49*x^2 - 36)"),
    ("factor_deg6_repeated", "factor(x^6 - 3*x^4 + 3*x^2 - 1)"),
    ("parfrac", "parfrac((3*x + 5)/(x^3 - 6*x^2 + 11*x - 6), x)"),
    ("collect", "collect(x^2*y + x*y + x^2 + 3*x*z + x, x)"),
    ("substitute", "substitute(x^3 + 2*x^2*y + y^2, x = a + b)"),
    ("float", "float(sqrt(2) + pi/3 + 22/7, 10)"),
];

pub(super) fn benchmarks() -> Vec<Benchmark> {
    let mut benchmarks: Vec<_> = COMMANDS
        .iter()
        .map(|(name, source)| {
            Benchmark::new(format!("symbolic/{name}"), move || {
                let command =
                    parse_command(source).map_err(|error| format!("{source}: {error}"))?;
                let mut context = SymbolicContext::default();
                Ok(timed(move || context.execute(&command, &NoCancel)))
            })
        })
        .collect();
    benchmarks.push(Benchmark::new("symbolic/explicit", || {
        let mut context = SymbolicContext::default();
        for (name, value) in [("a", "2"), ("b", "a + 3"), ("c", "a*b")] {
            context
                .define(&Symbol::new(name), parse_symbolic(value).map_err(text)?)
                .map_err(text)?;
        }
        let expr = parse_symbolic("a*x^2 + b*x + c").map_err(text)?;
        Ok(timed(move || context.explicit(&expr, &[], &NoCancel)))
    }));
    benchmarks.push(Benchmark::new("symbolic/assume_simplify", || {
        let expr = parse_symbolic("sqrt(x^2) + abs(y)").map_err(text)?;
        Ok(timed(move || {
            let mut context = SymbolicContext::default();
            context.assume_str("x > 0, y > 0")?;
            context.simplify(&expr, &NoCancel)
        }))
    }));
    benchmarks
}
