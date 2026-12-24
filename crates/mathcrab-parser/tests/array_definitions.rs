//! Definitions of array elements over range variables: `v[k] := k^2`.

use mathcrab_core::{Environment, Statement, Value, format_value};
use mathcrab_parser::parse_statement;

fn text(value: &Value) -> String {
    format_value(value, &Default::default())
}

/// Text of the last value, or of the first error behind `error: `.
fn last(lines: &[&str]) -> String {
    let mut env = Environment::new();
    let mut last = String::new();
    for line in lines {
        let statement = parse_statement(line).unwrap_or_else(|error| panic!("{line}: {error}"));
        match env.exec(&statement) {
            Ok(value) => last = text(&value),
            Err(error) => return format!("error: {error}"),
        }
    }
    last
}

/// The value of `shown` below the other lines, both written as expressions.
fn same(lines: &[&str], expected: &str) {
    // One column can be a vector or a matrix.
    let column = |text: String| match text.contains(',') {
        true => text,
        false => text.replace(';', ","),
    };
    assert_eq!(column(last(lines)), column(last(&[expected])), "{lines:?}");
}

#[test]
fn elements_are_statements_of_their_own() {
    for (line, name) in [
        ("v[k] := k^2", "v"),
        ("M[i, j] := i + j", "M"),
        ("matcol(M, 1) := [1; 2]", "M"),
    ] {
        let statement = parse_statement(line).unwrap();
        assert!(
            matches!(statement, Statement::DefineElements { .. }),
            "{line}"
        );
        assert_eq!(statement.defined_name(), Some(name), "{line}");
    }
    for line in ["v[1][2] := 3", "(a + b) := 3", "[1; 2][0] := 3"] {
        assert!(parse_statement(line).is_err(), "{line}");
    }
}

#[test]
fn one_element_for_each_value_of_the_range() {
    same(&["k := 0..3", "v[k] := k^2", "v"], "[0; 1; 4; 9]");
    // What is left out is 0.
    same(&["k := 1, 3..5", "v[k] := k", "v"], "[0; 1; 0; 3; 0; 5]");
    same(&["v[2] := 7", "v"], "[0; 0; 7]");
    // The range is a range again behind it.
    same(
        &["k := 0..2", "v[k] := k", "w[k] := v[k] + 1", "w"],
        "[1; 2; 3]",
    );
    same(
        &["ORIGIN := 1", "k := 1..3", "v[k] := 10*k", "v"],
        "[10; 20; 30]",
    );
}

#[test]
fn matrices_and_columns() {
    let ranges = ["i := 0..1", "j := 0..2"];
    let with = |rest: &[&'static str]| [&ranges[..], rest].concat();
    same(
        &with(&["M[i, j] := 10*i + j", "M"]),
        "[0, 1, 2; 10, 11, 12]",
    );
    same(
        &with(&["matcol(M, j) := [j; j^2]", "M"]),
        "[0, 1, 2; 0, 1, 4]",
    );
    same(&["matcol(M, 1) := [5; 6]", "M"], "[0, 5; 0, 6]");
}

#[test]
fn arrays_keep_their_other_elements() {
    same(&["v := [1; 2; 3]", "v[1] := 9", "v"], "[1; 9; 3]");
    same(&["v := [1; 2]", "v[3] := 9", "v"], "[1; 2; 0; 9]");
    same(
        &[
            "M := [1, 2, 3; 4, 5, 6]",
            "r := submatrix(M, 0, 0, 0, 2)",
            "r[1] := 9",
            "r[1]",
        ],
        "9",
    );
    same(&["M := [1, 2; 3, 4]", "M[1, 0] := 9", "M"], "[1, 2; 9, 4]");
}

#[test]
fn later_elements_use_the_earlier_ones() {
    same(
        &["k := 0..3", "x[0] := 16", "x[k+1] := x[k]/2", "x"],
        "[16; 8; 4; 2; 1]",
    );
    same(
        &[
            "n := 2..7",
            "F[0] := 0",
            "F[1] := 1",
            "F[n] := F[n-1] + F[n-2]",
            "F",
        ],
        "[0; 1; 1; 2; 3; 5; 8; 13]",
    );
}

#[test]
fn elements_keep_units() {
    same(&["k := 0..2", "s[k] := k*2*m", "s"], "[0*m; 2*m; 4*m]");
}

#[test]
fn evaluations_run_over_ranges() {
    same(&["k := 0..3", "k^2"], "[0; 1; 4; 9]");
    same(&["k := 0..2", "v := [5; 6; 7]", "v[k]"], "[5; 6; 7]");
    same(
        &["i := 0..1", "j := 0..2", "10*i + j"],
        "[0, 1, 2; 10, 11, 12]",
    );
}

#[test]
fn errors_leave_the_array_alone() {
    assert!(last(&["v := 3", "v[1] := 2"]).starts_with("error: "));
    assert!(last(&["v[-1] := 2"]).starts_with("error: "));
    assert!(last(&["v[0.5] := 2"]).starts_with("error: "));
    assert!(last(&["k := 0..2", "v[k] := missing_name"]).starts_with("error: "));
    let mut env = Environment::new();
    for line in ["v := [1; 2]", "k := 0..3"] {
        env.exec(&parse_statement(line).unwrap()).unwrap();
    }
    // Fails at the third element.
    let failing = parse_statement("v[k] := v[k] + 1").unwrap();
    assert!(env.exec(&failing).is_err());
    assert_eq!(text(env.get("v").unwrap()), last(&["[1; 2]"]));
    assert!(matches!(env.get("k"), Some(Value::Range(_))));
}
