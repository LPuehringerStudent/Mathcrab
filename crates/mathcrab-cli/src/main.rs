//! `mathcrab` — evaluate a plain-text worksheet line by line.
//!
//! ```text
//! mathcrab <file>       evaluate each non-empty line of <file>
//! mathcrab -e "<expr>"  evaluate a single expression
//! ```

use std::process::ExitCode;

use mathcrab_core::{Environment, Quantity};
use mathcrab_parser::parse_statement;

fn format_quantity(q: Quantity) -> String {
    if q.dim.is_dimensionless() {
        q.value.to_string()
    } else {
        format!("{} {}", q.value, q.dim)
    }
}

fn run(src: &str) -> bool {
    let mut env = Environment::new();
    let mut ok = true;
    for (n, line) in src.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        match parse_statement(line)
            .map_err(|e| e.to_string())
            .and_then(|s| env.exec(&s).map_err(|e| e.to_string()))
        {
            Ok(v) => println!("{line:<40} → {}", format_quantity(v)),
            Err(e) => {
                eprintln!("line {}: {e}", n + 1);
                ok = false;
            }
        }
    }
    ok
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let src = match args.as_slice() {
        [flag, expr] if flag == "-e" => expr.clone(),
        [path] => match std::fs::read_to_string(path) {
            Ok(s) => s,
            Err(e) => {
                eprintln!("cannot read {path}: {e}");
                return ExitCode::FAILURE;
            }
        },
        _ => {
            eprintln!("usage: mathcrab <file> | mathcrab -e \"<expr>\"");
            return ExitCode::from(2);
        }
    };
    if run(&src) {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
