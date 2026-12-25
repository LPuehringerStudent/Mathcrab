//! Defined names in symbolic evaluation: they stand for their values, decimal
//! numbers give decimal results, and `explicit` controls both.

use mathcrab_document::symbolic::SymbolicSeeds;
use mathcrab_parser::parse_statement;

/// Every symbolic result of a worksheet, in order.
#[track_caller]
fn check(lines: &[&str], expected: &[&str]) {
    let mut seeds = SymbolicSeeds::default();
    let mut shown = Vec::new();
    for line in lines {
        let statement = parse_statement(line).unwrap_or_else(|error| panic!("{line}: {error}"));
        let resolved = seeds.resolve(&statement);
        if let Some(value) = &resolved.symbolic {
            shown.push(match value {
                Ok(value) => value.worksheet_text(),
                Err(error) => format!("{line}: {error}"),
            });
        }
        seeds.define_resolved(&statement, &resolved);
    }
    assert_eq!(shown, expected);
}

#[test]
fn names_stand_for_their_values() {
    check(
        &[
            "x := 4",
            "x^2 + 2 ->",
            "x^2 - 7*x + 10 -> factor",
            "clear(x)",
            "x^2 - 7*x + 10 -> factor",
        ],
        &["18", "-2", "(x - 5)*(x - 2)"],
    );
}

#[test]
fn a_value_is_the_one_at_the_definition() {
    check(
        &[
            "a := 2",
            "b := a + 1",
            "f(t) := a*t^2",
            "a := 10",
            "b ->",
            "f(s) ->",
            "a := a + 1",
            "a ->",
        ],
        &["3", "2*s^2", "11"],
    );
}

#[test]
fn names_inside_operators_and_functions() {
    check(
        &[
            "a := 3",
            "diff(a*w^2, w) ->",
            "int(a*w, w, 0, a) ->",
            "w := 5",
            "int(w^2, w, 0, 1) ->",
            "g(q) := q + a",
            "g(z) ->",
            // The variable of an equation stays a variable.
            "w^2 == 9 -> solve, w",
        ],
        &["6*w", "27/2", "1/3", "z + 3", "[-3, 3]"],
    );
}

#[test]
fn a_name_without_a_symbolic_value_stays() {
    check(
        &["v := [1; 2; 3]", "n := rows(v)", "n*z ->", "v*z ->"],
        &["n*z", "v*z"],
    );
}

#[test]
fn decimals_give_decimals() {
    check(
        &[
            "0.5*z + 1/3 ->",
            "z^2 == 0.25 -> solve, z",
            "(z + 0.1)^2 -> expand",
            "z^0.5 ->",
            "1/2*z ->",
            "c := 0.25",
            "c*z ->",
            "h := 6.62607015e-34",
            "h*5.0e14 ->",
            "h*z ->",
        ],
        &[
            "0.5*z + 0.3333333333333333",
            "[-0.5, 0.5]",
            "z^2 + 0.2*z + 0.01",
            "z^0.5",
            "z/2",
            "0.25*z",
            "3.313035075e-19",
            "6.62607015e-34*z",
        ],
    );
}

#[test]
fn explicit_shows_values_without_calculating() {
    check(
        &[
            "a := 30.7",
            "b := 5.9",
            "d := 2.36",
            "a*b + d/13 -> explicit, a, b, d",
            "a*b + d/13 -> explicit, b, d",
            "a*b + d/13 -> explicit, ALL",
            "d := a - b",
            "d -> explicit, d",
            "2*d -> explicit, d",
            "d -> explicit, d, a, b",
            "a*z -> explicit, a, float, 2",
        ],
        &[
            "30.7*5.9 + 2.36/13",
            "a*5.9 + 2.36/13",
            "30.7*5.9 + 2.36/13",
            "a - b",
            "2*(a - b)",
            "30.7 - 5.9",
            "31*z",
        ],
    );
}

#[test]
fn explicit_puts_function_bodies_in_place() {
    check(
        &[
            "x := 2",
            "f(x, y) := x/y",
            "f(x, 3) -> explicit, f",
            "f(x, 3) -> explicit, f, x",
            "f(x, 3) -> explicit",
            "f(x, 3) ->",
        ],
        &["x/3", "2/3", "f(x, 3)", "2/3"],
    );
}

#[test]
fn factors_of_numbers() {
    check(
        &[
            "360 -> factor",
            "-12/35 -> factor",
            "97 -> factor",
            "0 -> factor",
            "1/4 -> factor",
        ],
        &["2^3*3^2*5", "-2^2*3/(5*7)", "97", "0", "1/2^2"],
    );
}

#[test]
fn explicit_alone_keeps_the_names() {
    check(
        &[
            "x := 5",
            "x^2 + 3*x + 2 -> factor",
            "x^2 + 3*x + 2 -> explicit -> factor",
        ],
        &["2*3*7", "(x + 1)*(x + 2)"],
    );
}
