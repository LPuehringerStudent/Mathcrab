//! Regression tests for parser discrepancies found by TP-04.

use mathcrab_parser::parse_statement;

#[test]
fn eof_errors_use_unicode_scalar_positions() {
    for source in ["α +", "α := ", "α + (1", "α + v[0", "αβ + (1", "\u{00A0}"] {
        let err = parse_statement(source).expect_err(source);
        assert_eq!(err.pos, source.chars().count(), "{source:?}: {err}");
    }
}

#[test]
fn malformed_multi_dot_decimals_are_rejected() {
    for source in ["1.2.3", "12.34.56", ".5.6", "1.2e3.4"] {
        assert!(parse_statement(source).is_err(), "{source:?} should fail");
    }
}

#[test]
fn incomplete_exponents_are_rejected() {
    for source in ["1e", "1E", "1.2e", "3.4E", "1e+", "1e-"] {
        assert!(parse_statement(source).is_err(), "{source:?} should fail");
    }
}

#[test]
fn range_dots_and_valid_scientific_literals_still_parse() {
    parse_statement("1..3").expect("range with adjacent dots");
    parse_statement("1, 2..5").expect("range with explicit step");
    parse_statement("0.5..1.5").expect("decimal range bounds");
    parse_statement("2e3").expect("valid scientific literal");
    parse_statement("2 e").expect("spaced implicit multiplication by e");
}
