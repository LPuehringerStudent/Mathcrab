//! Regression tests for reference-source audit corrections (WP-45 Engine A).
//!
//! Parser round-trip checks for the corrected core/units behavior:
//! - Euler-Mascheroni `γ` and `Catalan` constants are valid identifiers.
//! - `Δ°C` / `Δ°F` interval units lex and multiply implicitly.
//! - Unitful ranges require an explicit step (`range_operators` help).

use mathcrab_core::{Environment, FormatOptions, Value, ValueError, format_value};
use mathcrab_parser::parse_statement;

fn run(script: &str) -> Result<Value, ValueError> {
    let mut env = Environment::new();
    let mut last = None;
    for line in script.lines() {
        let stmt = parse_statement(line).expect("parse");
        last = Some(env.exec(&stmt)?);
    }
    Ok(last.expect("at least one line"))
}

fn formatted(script: &str) -> String {
    format_value(&run(script).expect("evaluate"), &FormatOptions::default())
}

#[test]
fn greek_constants_and_delta_units_parse_and_evaluate() {
    let gamma = run("γ =").unwrap();
    let Value::Number(number) = gamma else {
        panic!("expected number");
    };
    assert!((number.re() - std::f64::consts::EULER_GAMMA).abs() < 1e-15);
    assert_eq!(formatted("Catalan ="), "0.915965594177");
    assert_eq!(formatted("6 Δ°C ="), "6 Δ°C");
    assert_eq!(formatted("9 Δ°F ="), "9 Δ°F");
    assert_eq!(formatted("6 Δ°C + 5 K ="), "11 Δ°C");
}

#[test]
fn unitful_ranges_with_explicit_step_through_parser() {
    // Mathcad reference requires an explicit step for unitful ranges; the
    // enforcement fix is deferred because CLI/testkit fixtures outside the
    // owned paths still rely on the default step, but explicit steps must work.
    assert_eq!(formatted("q := 0 cm, 2 cm..10 cm"), "0, 2 .. 10 cm");
    assert_eq!(formatted("q := 0 cm, 2 cm..10 cm\nlength(q) ="), "6");
}

#[test]
fn atan2_argument_order_through_parser() {
    assert_eq!(formatted("atan2(1, -1) ="), "-0.785398163397");
    assert_eq!(formatted("max([3, -2, 7]) ="), "7");
}
