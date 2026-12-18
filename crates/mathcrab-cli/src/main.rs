//! `mathcrab` — evaluate a plain-text worksheet line by line.
//!
//! ```text
//! mathcrab <file>       evaluate each non-empty line of <file>
//! mathcrab -e "<expr>"  evaluate a single expression
//! ```

use std::process::ExitCode;

use mathcrab_core::{Environment, FormatOptions, format_value};
use mathcrab_parser::parse_statement;

fn evaluate_line(env: &mut Environment, line: &str) -> Result<String, String> {
    let statement = parse_statement(line).map_err(|e| e.to_string())?;
    let value = env.exec(&statement).map_err(|e| e.to_string())?;
    Ok(format_value(&value, &FormatOptions::default()))
}

fn run(src: &str) -> bool {
    let mut env = Environment::new();
    let mut ok = true;
    for (n, line) in src.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        match evaluate_line(&mut env, line) {
            Ok(rendered) => println!("{line:<40} → {rendered}"),
            Err(error) => {
                eprintln!("line {}: {error}", n + 1);
                ok = false;
            }
        }
    }
    ok
}

fn main() -> ExitCode {
    // Deep user-function recursion at the RFC limit needs a larger stack in
    // debug builds; the Windows main thread defaults to a small stack.
    std::thread::Builder::new()
        .stack_size(16 * 1024 * 1024)
        .spawn(run_cli)
        .expect("spawn CLI thread")
        .join()
        .unwrap_or(ExitCode::FAILURE)
}

fn run_cli() -> ExitCode {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_real_complex_bool_string_and_temperature_values() {
        let mut env = Environment::new();
        assert_eq!(evaluate_line(&mut env, "1 / 4").unwrap(), "0.25");
        assert_eq!(evaluate_line(&mut env, "3 + 4i").unwrap(), "3 + 4i");
        assert_eq!(evaluate_line(&mut env, "3 > 2").unwrap(), "true");
        assert_eq!(
            evaluate_line(&mut env, "\"hello\" + \" world\"").unwrap(),
            "\"hello world\""
        );
        assert_eq!(evaluate_line(&mut env, "20 °C").unwrap(), "20 °C");
        assert_eq!(
            evaluate_line(&mut env, "to_unit(32 °F, \"°C\")").unwrap(),
            "0 °C"
        );
    }

    #[test]
    fn evaluates_user_functions_closures_recursion_and_reports_errors() {
        let mut env = Environment::new();
        assert_eq!(
            evaluate_line(&mut env, "f(x, y) := x^2 + y^2").unwrap(),
            "f(x, y)"
        );
        assert_eq!(evaluate_line(&mut env, "f(3, 4)").unwrap(), "25");
        assert_eq!(evaluate_line(&mut env, "f(3 m, 4 m)").unwrap(), "25 m^2");

        assert_eq!(evaluate_line(&mut env, "a := 2").unwrap(), "2");
        assert_eq!(evaluate_line(&mut env, "g(x) := a * x").unwrap(), "g(x)");
        assert_eq!(evaluate_line(&mut env, "a := 10").unwrap(), "10");
        assert_eq!(evaluate_line(&mut env, "g(3)").unwrap(), "6");

        assert_eq!(
            evaluate_line(&mut env, "fact(n) := if(n <= 1, 1, n * fact(n - 1))").unwrap(),
            "fact(n)"
        );
        assert_eq!(evaluate_line(&mut env, "fact(5)").unwrap(), "120");
        assert_eq!(
            evaluate_line(&mut env, "fact(100000)").unwrap_err(),
            "recursion limit of 256 exceeded while calling fact"
        );
        assert_eq!(
            evaluate_line(&mut env, "f(1)").unwrap_err(),
            "function f expects 2 argument(s), got 1"
        );
        assert_eq!(
            evaluate_line(&mut env, "f(1 m, 1 s)").unwrap_err(),
            "the units in this expression do not match"
        );
        assert_eq!(
            evaluate_line(&mut env, "missing(1)").unwrap_err(),
            "this function is undefined: missing"
        );
        assert_eq!(
            evaluate_line(&mut env, "f(1, 1, 1)").unwrap_err(),
            "function f expects 2 argument(s), got 3"
        );
        assert_eq!(
            evaluate_line(&mut env, "f(x, x) := x").unwrap_err(),
            "parse error at 5: duplicate parameter name: x"
        );
    }

    #[test]
    fn reports_new_error_variants() {
        let mut env = Environment::new();
        assert_eq!(
            evaluate_line(&mut env, "1 / 0").unwrap_err(),
            "division by zero"
        );
        assert_eq!(
            evaluate_line(&mut env, "20 °C * 2").unwrap_err(),
            "temperature points do not support this operation"
        );
        assert_eq!(
            evaluate_line(&mut env, "\"x\" + 1").unwrap_err(),
            "expected a number or quantity, found a string"
        );
    }

    #[test]
    fn formats_vectors_matrices_ranges_and_their_errors() {
        let mut env = Environment::new();
        assert_eq!(
            evaluate_line(&mut env, "v := [1, 2, 3]").unwrap(),
            "[1, 2, 3]"
        );
        assert_eq!(evaluate_line(&mut env, "v[1]").unwrap(), "2");
        assert_eq!(evaluate_line(&mut env, "v * 2").unwrap(), "[2, 4, 6]");
        assert_eq!(
            evaluate_line(&mut env, "A := [1, 2; 3, 4]").unwrap(),
            "[1, 2; 3, 4]"
        );
        assert_eq!(evaluate_line(&mut env, "A * [5, 6]").unwrap(), "[17, 39]");
        assert_eq!(evaluate_line(&mut env, "rows(A)").unwrap(), "2");
        assert_eq!(evaluate_line(&mut env, "cols(A)").unwrap(), "2");
        assert_eq!(
            evaluate_line(&mut env, "r := 0, 2 .. 10").unwrap(),
            "0, 2 .. 10"
        );
        assert_eq!(
            evaluate_line(&mut env, "values(r)").unwrap(),
            "[0, 2, 4, 6, 8, 10]"
        );
        assert_eq!(evaluate_line(&mut env, "length(r)").unwrap(), "6");
        assert_eq!(evaluate_line(&mut env, "sum(r)").unwrap(), "30");
        assert_eq!(
            evaluate_line(&mut env, "q := 0 cm..10 cm").unwrap(),
            "0, 1 .. 10 cm"
        );
        assert_eq!(evaluate_line(&mut env, "values(q)[2]").unwrap(), "2 cm");
        assert_eq!(
            evaluate_line(&mut env, "u := [1 m, 25 cm]").unwrap(),
            "[1 m, 25 cm]"
        );
        assert_eq!(evaluate_line(&mut env, "u[0]").unwrap(), "1 m");

        assert_eq!(
            evaluate_line(&mut env, "v[3]").unwrap_err(),
            "index 3 out of bounds for index (length 3)"
        );
        assert_eq!(
            evaluate_line(&mut env, "v[-1]").unwrap_err(),
            "negative index out of bounds for index (length 3)"
        );
        assert_eq!(
            evaluate_line(&mut env, "A[2, 0]").unwrap_err(),
            "index 2 out of bounds for row (length 2)"
        );
        assert_eq!(
            evaluate_line(&mut env, "A[0, 2]").unwrap_err(),
            "index 2 out of bounds for column (length 2)"
        );
        assert_eq!(
            evaluate_line(&mut env, "0, 0 .. 5").unwrap_err(),
            "invalid range: step must be non-zero"
        );
        assert_eq!(
            evaluate_line(&mut env, "0..2000000").unwrap_err(),
            "range exceeds maximum length of 1000000"
        );
        assert_eq!(
            evaluate_line(&mut env, "r[6]").unwrap_err(),
            "index 6 out of bounds for index (length 6)"
        );
        assert_eq!(
            evaluate_line(&mut env, "[1, 2] * [3, 4]").unwrap_err(),
            "expected a matrix or scalar for vector multiplication, found a vector"
        );
        assert_eq!(
            evaluate_line(&mut env, "[1, 2; 3]").unwrap_err(),
            "parse error at 9: matrix rows must have the same number of columns"
        );
    }
}
