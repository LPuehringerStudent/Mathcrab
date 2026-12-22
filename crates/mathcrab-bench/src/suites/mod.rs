//! Benchmark suites, one module per subsystem.

mod core_eval;
mod document_io;
mod parser;
mod render_plot;
mod startup;
mod symbolic;
mod worksheet_e2e;

use std::fmt::Display;
use std::path::PathBuf;

use mathcrab_core::{Environment, Statement, Value};
use mathcrab_document::{Worksheet, from_mcrab_str};

use crate::runner::Benchmark;
use crate::system::workspace_root;

/// Showcase worksheets under `examples/worksheets`.
const SHOWCASES: [&str; 4] = [
    "beam_deflection",
    "ode_damped_oscillator",
    "symbolic_algebra",
    "statistics_fit",
];

/// Every benchmark in execution order.
pub fn all() -> Vec<Benchmark> {
    [
        startup::benchmarks(),
        parser::benchmarks(),
        core_eval::benchmarks(),
        symbolic::benchmarks(),
        document_io::benchmarks(),
        render_plot::benchmarks(),
        worksheet_e2e::benchmarks(),
    ]
    .into_iter()
    .flatten()
    .collect()
}

fn text(error: impl Display) -> String {
    error.to_string()
}

fn showcase_path(name: &str) -> PathBuf {
    workspace_root().join(format!("examples/worksheets/{name}.mcrab"))
}

fn showcase_source(name: &str) -> Result<String, String> {
    let path = showcase_path(name);
    std::fs::read_to_string(&path).map_err(|error| format!("{}: {error}", path.display()))
}

fn showcase(name: &str) -> Result<Worksheet, String> {
    from_mcrab_str(&showcase_source(name)?).map_err(text)
}

fn parse(source: &str) -> Result<Statement, String> {
    mathcrab_parser::parse_statement(source).map_err(|error| format!("{source}: {error}"))
}

/// Environment after executing `lines`.
fn environment(lines: &[&str]) -> Result<Environment, String> {
    let mut env = Environment::new();
    for line in lines {
        env.exec(&parse(line)?)
            .map_err(|error| format!("{line}: {error}"))?;
    }
    Ok(env)
}

/// Treat inert error values as failures: they would be misleadingly fast.
fn check(value: Value) -> Result<Value, String> {
    match value {
        Value::Error(error) => Err(text(error)),
        Value::Undefined => Err("undefined result".into()),
        value => Ok(value),
    }
}
