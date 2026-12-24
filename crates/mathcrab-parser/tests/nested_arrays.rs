//! Arrays inside arrays, missing values and vectors written as one-column
//! matrices.

use mathcrab_core::{Environment, format_value};
use mathcrab_parser::parse_statement;

/// Result of the last of `lines`, which run one after another.
fn result(lines: &[&str]) -> String {
    let mut env = Environment::new();
    let mut last = String::new();
    for line in lines {
        let statement = parse_statement(line).unwrap_or_else(|error| panic!("{line}: {error}"));
        last = match env.exec(&statement) {
            Ok(value) => format_value(&value, &Default::default()),
            Err(error) => format!("error: {error}"),
        };
    }
    last
}

#[test]
fn arrays_hold_arrays() {
    assert_eq!(result(&["[[1; 2]; 3]"]), "[[1; 2]; 3]");
    assert_eq!(result(&["n := [[1; 2]; 3]", "n[0]"]), "[1; 2]");
    assert_eq!(result(&["n := [[1; 2]; 3]", "n[0][1]"]), "2");
    assert_eq!(result(&["n := [[1; 2]; 3]", "2*n + 1"]), "[[3; 5]; 7]");
    assert_eq!(result(&["length([[1; 2]; 3])"]), "2");
    assert_eq!(result(&["IsArray([[1; 2]; 3][0])"]), "true");
    let program = "{ for i in 0..2 { q[i] ← identity(i + 1) }; q }";
    assert_eq!(
        result(&[program]),
        "[[1], [1, 0; 0, 1], [1, 0, 0; 0, 1, 0; 0, 0, 1]]"
    );
    let mixed = "{ q[1] ← [1; 2]; q[0] ← 5; s ← 0; for i in 0..3 { q[i] ← i }; q }";
    assert_eq!(result(&[mixed]), "[0, 1, 2, 3]");
}

#[test]
fn missing_values_make_results_missing() {
    for (line, expected) in [
        ("NaN", "NaN"),
        ("undefined", "NaN"),
        ("NaN + 1", "NaN"),
        ("sin(NaN)", "NaN"),
        ("[1; NaN; 3] + 1", "[2; NaN; 4]"),
        ("sum([1; NaN; 3])", "NaN"),
        ("transpose([1, NaN; 3, 4])", "[1, 3; NaN, 4]"),
        ("stack(1, NaN)", "[1; NaN]"),
        ("IsNaN(NaN)", "true"),
        ("IsNaN(3)", "false"),
        ("IsNaN([1; NaN][1])", "true"),
    ] {
        assert_eq!(result(&[line]), expected, "{line}");
    }
    let error = result(&["mean([1; NaN])"]);
    assert!(error.contains("missing value (NaN)"), "{error}");
}

#[test]
fn functions_can_handle_missing_values() {
    let f = "f(x) := if(IsNaN(x), 0, x)";
    assert_eq!(result(&[f, "f(NaN)"]), "0");
    assert_eq!(result(&[f, "f(3)"]), "3");
    assert_eq!(result(&["g(x) := x + 1", "g(NaN)"]), "NaN");
    let total = "{ a ← [1; NaN; 3]; s ← 0; for i in 0..2 { if IsNaN(a[i]) { s ← s } else { s ← s + a[i] } }; s }";
    assert_eq!(result(&[total]), "4");
    // A name that is defined is no longer the constant.
    assert_eq!(result(&["NaN := 5", "NaN + 1"]), "6");
}

#[test]
fn one_column_matrices_take_one_index() {
    assert_eq!(result(&["v := [4; 5; 6]", "v[1]"]), "5");
    assert_eq!(result(&["v := [4; 5; 6]", "v[1, 0]"]), "5");
    assert_eq!(result(&["ORIGIN := 1", "v := [4; 5; 6]", "v[1]"]), "4");
    assert!(result(&["v := [4; 5; 6]", "v[3]"]).starts_with("error"));
    assert_eq!(
        result(&["{ a ← [1; 2]; a[0] ← 9; a[3] ← 7; a }"]),
        "[9; 2; 0; 7]"
    );
    assert!(result(&["[1, 2; 3, 4][1]"]).starts_with("error"));
}

#[test]
fn columns_and_vectors_calculate_together() {
    // `sort` gives a vector, and `[1; 2]` is written as a matrix.
    for (line, expected) in [
        ("sort([2; 1]) - [1; 1]", "[0, 1]"),
        ("[1; 2] + sort([2; 1])", "[2, 4]"),
        ("[1; 2]*sort([2; 1])", "5"),
        ("sort([2; 1])*[1; 2]", "5"),
        ("[1; 2]*[3; 4]", "11"),
        ("[1; 2]*[3, 4; 5, 6]", "error"),
        ("transpose([1; 2])*[3; 4]", "[11]"),
        ("[3; 4]*transpose([1; 2])", "[3, 6; 4, 8]"),
        ("[1; 2] + sort([3; 2; 1])", "error"),
    ] {
        let found = result(&[line]);
        assert!(
            found == expected || expected == "error" && found.starts_with("error"),
            "{line}: {found}"
        );
    }
    assert_eq!(result(&["v := sort([2; 1])", "→([1; 2]*v)"]), "[1, 4]");
}
