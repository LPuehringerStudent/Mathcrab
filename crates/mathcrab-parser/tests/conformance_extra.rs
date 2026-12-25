//! TP-04 parser conformance tests.
//!
//! This suite complements `conformance.rs`, `arrays_ranges.rs`, `functions.rs`
//! and the inline unit tests in `src/lib.rs`. It focuses on structural AST
//! assertions, precedence/associativity details, lexical edge cases, error
//! contracts, determinism, and no-panic behaviour on hostile input.

use mathcrab_core::{BinOp, CompareOp, Environment, Expr, LogicalOp, Statement, Value};
use mathcrab_parser::{ParseError, parse_statement};

fn parse_error(src: &str) -> ParseError {
    match parse_statement(src) {
        Ok(statement) => panic!("expected parse error for {src:?}, got {statement:?}"),
        Err(error) => error,
    }
}

fn assert_eval(src: &str, expected: Expr) {
    let actual =
        parse_statement(src).unwrap_or_else(|error| panic!("parse failed for {src:?}: {error}"));
    assert_eq!(
        actual,
        Statement::Evaluate(expected),
        "AST mismatch for {src:?}"
    );
}

fn assert_define(src: &str, name: &str, expected: Expr) {
    let actual =
        parse_statement(src).unwrap_or_else(|error| panic!("parse failed for {src:?}: {error}"));
    assert_eq!(
        actual,
        Statement::Define {
            name: name.to_owned(),
            expr: expected,
        },
        "definition AST mismatch for {src:?}"
    );
}

fn assert_function(src: &str, name: &str, params: &[&str], body: Expr) {
    let actual =
        parse_statement(src).unwrap_or_else(|error| panic!("parse failed for {src:?}: {error}"));
    let expected = Statement::DefineFunction {
        name: name.to_owned(),
        params: params.iter().map(|param| String::from(*param)).collect(),
        body,
    };
    assert_eq!(actual, expected, "function AST mismatch for {src:?}");
}

fn assert_string_literal(src: &str, expected: &str) {
    match parse_statement(src) {
        Ok(Statement::Evaluate(Expr::String(actual))) => {
            assert_eq!(actual, expected, "string mismatch for source {src:?}");
        }
        Ok(other) => panic!("expected string literal for {src:?}, got {other:?}"),
        Err(error) => panic!("parse failed for {src:?}: {error}"),
    }
}

fn num(value: f64) -> Expr {
    Expr::Number(value)
}

fn ident(name: &str) -> Expr {
    Expr::Ident(name.to_owned())
}

fn string(text: &str) -> Expr {
    Expr::String(text.to_owned())
}

fn affine(value: f64, unit: &str) -> Expr {
    Expr::AffineQuantity {
        value,
        unit: unit.to_owned(),
    }
}

fn neg(inner: Expr) -> Expr {
    Expr::Neg(Box::new(inner))
}

fn not(inner: Expr) -> Expr {
    Expr::Not(Box::new(inner))
}

fn bin(op: BinOp, lhs: Expr, rhs: Expr) -> Expr {
    Expr::Binary {
        op,
        lhs: Box::new(lhs),
        rhs: Box::new(rhs),
    }
}

fn cmp(op: CompareOp, lhs: Expr, rhs: Expr) -> Expr {
    Expr::Compare {
        op,
        lhs: Box::new(lhs),
        rhs: Box::new(rhs),
    }
}

fn logic(op: LogicalOp, lhs: Expr, rhs: Expr) -> Expr {
    Expr::Logical {
        op,
        lhs: Box::new(lhs),
        rhs: Box::new(rhs),
    }
}

fn call_expr(name: &str, args: Vec<Expr>) -> Expr {
    Expr::Call {
        name: name.to_owned(),
        args,
    }
}

fn vector_expr(elements: Vec<Expr>) -> Expr {
    Expr::Vector(elements)
}

fn matrix_expr(rows: usize, cols: usize, data: Vec<Expr>) -> Expr {
    Expr::Matrix { rows, cols, data }
}

fn range_expr(start: Expr, next: Option<Expr>, end: Expr) -> Expr {
    Expr::Range {
        start: Box::new(start),
        next: next.map(Box::new),
        end: Box::new(end),
    }
}

fn index_expr(target: Expr, indices: Vec<Expr>) -> Expr {
    Expr::Index {
        target: Box::new(target),
        indices,
    }
}

// ---------------------------------------------------------------------------
// Precedence and associativity
// ---------------------------------------------------------------------------

#[test]
fn logical_or_and_are_left_associative_with_correct_precedence() {
    assert_eval(
        "a || b || c",
        logic(
            LogicalOp::Or,
            logic(LogicalOp::Or, ident("a"), ident("b")),
            ident("c"),
        ),
    );
    assert_eval(
        "a && b && c",
        logic(
            LogicalOp::And,
            logic(LogicalOp::And, ident("a"), ident("b")),
            ident("c"),
        ),
    );
    assert_eval(
        "a || b && c",
        logic(
            LogicalOp::Or,
            ident("a"),
            logic(LogicalOp::And, ident("b"), ident("c")),
        ),
    );
    assert_eval(
        "a && b || c",
        logic(
            LogicalOp::Or,
            logic(LogicalOp::And, ident("a"), ident("b")),
            ident("c"),
        ),
    );
    assert_eval(
        "a < b && c >= d || !e",
        logic(
            LogicalOp::Or,
            logic(
                LogicalOp::And,
                cmp(CompareOp::Lt, ident("a"), ident("b")),
                cmp(CompareOp::Ge, ident("c"), ident("d")),
            ),
            not(ident("e")),
        ),
    );
}

#[test]
fn all_comparison_operators_parse_and_chain_left_associatively() {
    for (source, op) in [
        ("a == b", CompareOp::Eq),
        ("a != b", CompareOp::Ne),
        ("a < b", CompareOp::Lt),
        ("a <= b", CompareOp::Le),
        ("a > b", CompareOp::Gt),
        ("a >= b", CompareOp::Ge),
    ] {
        assert_eval(source, cmp(op, ident("a"), ident("b")));
    }

    assert_eval(
        "a < b <= c",
        cmp(
            CompareOp::Le,
            cmp(CompareOp::Lt, ident("a"), ident("b")),
            ident("c"),
        ),
    );
    assert_eval(
        "a == b != c",
        cmp(
            CompareOp::Ne,
            cmp(CompareOp::Eq, ident("a"), ident("b")),
            ident("c"),
        ),
    );
}

#[test]
fn comparison_binds_looser_than_range_and_additive() {
    assert_eval(
        "1 + 2 .. 3 * 4 == x",
        cmp(
            CompareOp::Eq,
            range_expr(
                bin(BinOp::Add, num(1.0), num(2.0)),
                None,
                bin(BinOp::Mul, num(3.0), num(4.0)),
            ),
            ident("x"),
        ),
    );
    assert_eval(
        "x < 1..3",
        cmp(
            CompareOp::Lt,
            ident("x"),
            range_expr(num(1.0), None, num(3.0)),
        ),
    );
    assert_eval(
        "0..2 == 0..2",
        cmp(
            CompareOp::Eq,
            range_expr(num(0.0), None, num(2.0)),
            range_expr(num(0.0), None, num(2.0)),
        ),
    );
}

#[test]
fn range_forms_use_additive_operands() {
    assert_eval(
        "a + 1, b * 2 .. c - 3",
        range_expr(
            bin(BinOp::Add, ident("a"), num(1.0)),
            Some(bin(BinOp::Mul, ident("b"), num(2.0))),
            bin(BinOp::Sub, ident("c"), num(3.0)),
        ),
    );
    assert_eval(
        "1 .. 2 + 3",
        range_expr(num(1.0), None, bin(BinOp::Add, num(2.0), num(3.0))),
    );
    assert_eq!(
        parse_statement("a, b..c").unwrap(),
        parse_statement("a , b .. c").unwrap()
    );
}

#[test]
fn additive_and_multiplicative_are_left_associative() {
    assert_eval(
        "1 - 2 - 3",
        bin(BinOp::Sub, bin(BinOp::Sub, num(1.0), num(2.0)), num(3.0)),
    );
    assert_eval(
        "1 - 2 + 3",
        bin(BinOp::Add, bin(BinOp::Sub, num(1.0), num(2.0)), num(3.0)),
    );
    assert_eval(
        "1 + 2 + 3",
        bin(BinOp::Add, bin(BinOp::Add, num(1.0), num(2.0)), num(3.0)),
    );
    assert_eval(
        "8 / 4 / 2",
        bin(BinOp::Div, bin(BinOp::Div, num(8.0), num(4.0)), num(2.0)),
    );
    assert_eval(
        "8 / 4 * 2",
        bin(BinOp::Mul, bin(BinOp::Div, num(8.0), num(4.0)), num(2.0)),
    );
    assert_eval(
        "1 + 2 * 3 - 4 / 2",
        bin(
            BinOp::Sub,
            bin(BinOp::Add, num(1.0), bin(BinOp::Mul, num(2.0), num(3.0))),
            bin(BinOp::Div, num(4.0), num(2.0)),
        ),
    );
}

#[test]
fn unary_precedence_associativity_and_power_right_associativity() {
    assert_eval("--x", neg(neg(ident("x"))));
    assert_eval("---x", neg(neg(neg(ident("x")))));
    assert_eval("!!x", not(not(ident("x"))));
    assert_eval("-!x", neg(not(ident("x"))));
    assert_eval("!-x", not(neg(ident("x"))));
    assert_eval("!-!x", not(neg(not(ident("x")))));

    assert_eval("-2 ^ 2", neg(bin(BinOp::Pow, num(2.0), num(2.0))));
    assert_eval("-(2 ^ 2)", neg(bin(BinOp::Pow, num(2.0), num(2.0))));
    assert_eval("(-2) ^ 2", bin(BinOp::Pow, neg(num(2.0)), num(2.0)));
    assert_eval("2 ^ -2", bin(BinOp::Pow, num(2.0), neg(num(2.0))));
    assert_eval("-2 ^ -2", neg(bin(BinOp::Pow, num(2.0), neg(num(2.0)))));
    assert_eval(
        "2 ^ 3 ^ 2",
        bin(BinOp::Pow, num(2.0), bin(BinOp::Pow, num(3.0), num(2.0))),
    );
    assert_eval(
        "(2 ^ 3) ^ 2",
        bin(BinOp::Pow, bin(BinOp::Pow, num(2.0), num(3.0)), num(2.0)),
    );
    assert_eval(
        "2 ^ -3 ^ 2",
        bin(
            BinOp::Pow,
            num(2.0),
            neg(bin(BinOp::Pow, num(3.0), num(2.0))),
        ),
    );
    assert_eval("-2 * 3", bin(BinOp::Mul, neg(num(2.0)), num(3.0)));
    assert_eval("-(2 * 3)", neg(bin(BinOp::Mul, num(2.0), num(3.0))));
    assert_eval("-2 - -3", bin(BinOp::Sub, neg(num(2.0)), neg(num(3.0))));
}

#[test]
fn logical_not_interacts_with_comparisons_and_logicals() {
    assert_eval("!a == b", cmp(CompareOp::Eq, not(ident("a")), ident("b")));
    assert_eval("!(a == b)", not(cmp(CompareOp::Eq, ident("a"), ident("b"))));
    assert_eval("a == !b", cmp(CompareOp::Eq, ident("a"), not(ident("b"))));
    assert_eval(
        "!!a == b",
        cmp(CompareOp::Eq, not(not(ident("a"))), ident("b")),
    );
    assert_eval(
        "!a && b",
        logic(LogicalOp::And, not(ident("a")), ident("b")),
    );
    assert_eval(
        "!a || b && c",
        logic(
            LogicalOp::Or,
            not(ident("a")),
            logic(LogicalOp::And, ident("b"), ident("c")),
        ),
    );
}

#[test]
fn postfix_indexing_chains_left_to_right_and_binds_tightest() {
    assert_eval(
        "a[0][1][2]",
        index_expr(
            index_expr(index_expr(ident("a"), vec![num(0.0)]), vec![num(1.0)]),
            vec![num(2.0)],
        ),
    );
    assert_eval(
        "A[i, j][k]",
        index_expr(
            index_expr(ident("A"), vec![ident("i"), ident("j")]),
            vec![ident("k")],
        ),
    );
    assert_eval(
        "v[1 + 2]",
        index_expr(ident("v"), vec![bin(BinOp::Add, num(1.0), num(2.0))]),
    );
    assert_eval("v[-1]", index_expr(ident("v"), vec![neg(num(1.0))]));
    assert_eval(
        "v[0] ^ 2",
        bin(BinOp::Pow, index_expr(ident("v"), vec![num(0.0)]), num(2.0)),
    );
    assert_eval(
        "-v[0] ^ 2",
        neg(bin(
            BinOp::Pow,
            index_expr(ident("v"), vec![num(0.0)]),
            num(2.0),
        )),
    );
    assert_eval(
        "2 ^ v[0]",
        bin(BinOp::Pow, num(2.0), index_expr(ident("v"), vec![num(0.0)])),
    );
    assert_eval(
        "[1, 2; 3, 4][0, 1]",
        index_expr(
            matrix_expr(2, 2, vec![num(1.0), num(2.0), num(3.0), num(4.0)]),
            vec![num(0.0), num(1.0)],
        ),
    );
    assert_eval(
        "f(1)[0]",
        index_expr(call_expr("f", vec![num(1.0)]), vec![num(0.0)]),
    );
}

#[test]
fn implicit_multiplication_edge_cases() {
    assert_eval("3 kg", bin(BinOp::Mul, num(3.0), ident("kg")));
    assert_eval(
        "2(3 + 4)",
        bin(BinOp::Mul, num(2.0), bin(BinOp::Add, num(3.0), num(4.0))),
    );
    assert_eval("m s", bin(BinOp::Mul, ident("m"), ident("s")));
    assert_eval(
        "3i m",
        bin(
            BinOp::Mul,
            bin(BinOp::Mul, num(3.0), ident("i")),
            ident("m"),
        ),
    );
    assert_eval(
        "2 f(3)",
        bin(BinOp::Mul, num(2.0), call_expr("f", vec![num(3.0)])),
    );
    assert_eval(
        "m(s+1)",
        call_expr("m", vec![bin(BinOp::Add, ident("s"), num(1.0))]),
    );
    assert_eval(
        "m (s + 1)",
        call_expr("m", vec![bin(BinOp::Add, ident("s"), num(1.0))]),
    );
    assert_eval(
        "m * (s + 1)",
        bin(
            BinOp::Mul,
            ident("m"),
            bin(BinOp::Add, ident("s"), num(1.0)),
        ),
    );
    assert_eval(
        "3(4)(5)",
        bin(BinOp::Mul, bin(BinOp::Mul, num(3.0), num(4.0)), num(5.0)),
    );
    assert_eval(
        "3 m/s^2",
        bin(
            BinOp::Div,
            bin(BinOp::Mul, num(3.0), ident("m")),
            bin(BinOp::Pow, ident("s"), num(2.0)),
        ),
    );
    assert_eval("2(-3)", bin(BinOp::Mul, num(2.0), neg(num(3.0))));

    for unsupported in ["2 \"x\"", "2 true"] {
        let err = parse_error(unsupported);
        assert!(
            err.message.contains("unexpected input"),
            "{unsupported:?}: {err}"
        );
    }
}

#[test]
fn precedence_consistency_with_explicit_parentheses() {
    for (plain, parenthesized) in [
        ("a + b * c", "a + (b * c)"),
        ("1 - 2 - 3", "(1 - 2) - 3"),
        ("a || b && c", "a || (b && c)"),
        ("-2 ^ 2", "-(2 ^ 2)"),
        ("2 ^ 3 ^ 2", "2 ^ (3 ^ 2)"),
        ("!a == b", "(!a) == b"),
    ] {
        assert_eq!(
            parse_statement(plain).unwrap(),
            parse_statement(parenthesized).unwrap(),
            "{plain:?} should match {parenthesized:?}"
        );
    }

    for (left, right) in [
        ("1 - 2 - 3", "1 - (2 - 3)"),
        ("-2 ^ 2", "(-2) ^ 2"),
        ("2 ^ 3 ^ 2", "(2 ^ 3) ^ 2"),
        ("!a == b", "!(a == b)"),
        ("m(s+1)", "m * (s + 1)"),
    ] {
        assert_ne!(
            parse_statement(left).unwrap(),
            parse_statement(right).unwrap(),
            "{left:?} should differ from {right:?}"
        );
    }
}

// ---------------------------------------------------------------------------
// Numeric and string literals
// ---------------------------------------------------------------------------

#[test]
fn decimal_and_scientific_literals_and_sign_placement() {
    for (source, expected) in [
        (".5", 0.5),
        ("0.5", 0.5),
        ("123.456", 123.456),
        ("2e3", 2000.0),
        ("2E3", 2000.0),
        ("1E-3", 0.001),
        ("1e+2", 100.0),
        ("3.5e-2", 0.035),
        ("0.5E2", 50.0),
    ] {
        assert_eval(source, num(expected));
    }

    assert_eval("-5", neg(num(5.0)));
    assert_eval("-0.5", neg(num(0.5)));
    assert_eval("-1e-3", neg(num(0.001)));
    assert_eval("1 + -2", bin(BinOp::Add, num(1.0), neg(num(2.0))));
    assert_eval("1--2", bin(BinOp::Sub, num(1.0), neg(num(2.0))));
    assert_eval("1+-2", bin(BinOp::Add, num(1.0), neg(num(2.0))));
    parse_error("+5");
}

#[test]
fn overflowing_number_literals_are_parse_errors() {
    for (source, expected_pos) in [("1e999", 0), ("-1e999", 1), ("1e309", 0), ("1.8e308", 0)] {
        let err = parse_error(source);
        assert_eq!(err.pos, expected_pos, "{source:?}: {err}");
        assert!(
            err.message.contains("not finite"),
            "{source:?}: {}",
            err.message
        );
    }
}

#[test]
fn malformed_number_literals_are_parse_errors() {
    for bad in [".", ".e3", "1 . 2", "1e+", "1e-", "1e++2", "1e-+2", ".."] {
        let err = parse_error(bad);
        assert!(!err.message.is_empty(), "{bad:?}");
    }
}

#[test]
fn incomplete_exponent_literals_are_parse_errors() {
    let mut accepted = Vec::new();
    for bad in ["1e", "1E", "1.2e", "3.4E"] {
        match parse_statement(bad) {
            Ok(statement) => accepted.push(format!("{bad:?} -> {statement:?}")),
            Err(err) => assert!(!err.message.is_empty(), "{bad:?}"),
        }
    }
    assert!(
        accepted.is_empty(),
        "incomplete exponent literals must be parse errors: {accepted:?}"
    );
}

#[test]
fn malformed_decimal_literal_1_2_3_is_parse_error() {
    let mut accepted = Vec::new();
    for bad in ["1.2.3", "12.34.56"] {
        match parse_statement(bad) {
            Ok(statement) => accepted.push(format!("{bad:?} -> {statement:?}")),
            Err(err) => assert!(!err.message.is_empty(), "{bad:?}"),
        }
    }
    assert!(
        accepted.is_empty(),
        "malformed decimal literals must be parse errors: {accepted:?}"
    );
}

#[test]
fn scientific_underflow_literal_never_yields_nonfinite_or_empty_error() {
    // parser.md's lexical rules require parse errors for malformed/overflowing
    // literals and RFC 0001 rejects non-finite literals. The TP-04 coverage
    // text also mentions underflow errors without defining the required
    // behaviour, so this test only asserts the unambiguous invariant: never a
    // non-finite number and never an empty diagnostic.
    for source in ["1e-999", "1.0e-400", "1e-324"] {
        match parse_statement(source) {
            Ok(Statement::Evaluate(Expr::Number(value))) => {
                assert!(value.is_finite(), "{source:?}: {value:?}");
            }
            Ok(other) => panic!("unexpected AST for underflow literal {source:?}: {other:?}"),
            Err(err) => {
                assert!(!err.message.is_empty(), "{source:?}");
                assert_eq!(
                    err.to_string(),
                    format!("parse error at {}: {}", err.pos, err.message)
                );
            }
        }
    }
}

#[test]
fn string_escape_sequences_decode_to_exact_scalars() {
    assert_string_literal(r#""a\nb\rc\td\0e\\f\"g""#, "a\nb\rc\td\0e\\f\"g");
    assert_string_literal(r#""plain text""#, "plain text");
    assert_string_literal(r#""\u{41}\u{00E9}\u{1F600}""#, "Aé😀");
}

#[test]
fn unicode_scalar_escapes_edge_cases() {
    for (source, expected) in [
        (r#""\u{0}""#, "\0"),
        (r#""\u{41}""#, "A"),
        (r#""\u{00E9}""#, "é"),
        (r#""\u{00e9}""#, "é"),
        (r#""\u{1F600}""#, "😀"),
        (r#""\u{1f600}""#, "😀"),
        (r#""\u{10FFFF}""#, "\u{10FFFF}"),
        (r#""\u{0}\u{7F}\u{00A0}""#, "\0\u{7F}\u{00A0}"),
    ] {
        assert_string_literal(source, expected);
    }

    let empty = parse_error(r#""\u{}""#);
    assert_eq!(empty.pos, 4, "{empty}");
    assert!(empty.message.contains("bad unicode escape"), "{empty}");

    let missing_brace = parse_error(r#""\u41""#);
    assert_eq!(missing_brace.pos, 3, "{missing_brace}");
    assert!(
        missing_brace.message.contains("expected '{'"),
        "{missing_brace}"
    );

    for surrogate in [r#""\u{D800}""#, r#""\u{DFFF}""#] {
        let err = parse_error(surrogate);
        assert_eq!(err.pos, 4, "{surrogate:?}: {err}");
        assert!(
            err.message.contains("invalid unicode scalar"),
            "{surrogate:?}: {err}"
        );
    }

    for out_of_range in [r#""\u{110000}""#, r#""\u{FFFFFFFF}""#, r#""\u{100000000}""#] {
        let err = parse_error(out_of_range);
        assert!(!err.message.is_empty(), "{out_of_range:?}");
        assert!(
            err.message.contains("unicode escape") || err.message.contains("unicode scalar"),
            "{out_of_range:?}: {err}"
        );
    }

    let unterminated = parse_error(r#""\u{41""#);
    assert_eq!(unterminated.pos, 0, "{unterminated}");
    assert!(
        unterminated.message.contains("unterminated string literal"),
        "{unterminated}"
    );
}

#[test]
fn unknown_and_incomplete_string_escapes_are_parse_errors() {
    for bad in [r#""\q""#, r#""\a""#, r#""\x41""#, r#""\U0041""#] {
        let err = parse_error(bad);
        assert!(
            err.message.contains("unknown escape sequence"),
            "{bad:?}: {err}"
        );
    }

    let unicode_unknown = parse_error(r#""é\q""#);
    assert_eq!(unicode_unknown.pos, 3, "{unicode_unknown}");
    assert!(
        unicode_unknown
            .message
            .contains("unknown escape sequence \\q"),
        "{unicode_unknown}"
    );

    for unterminated in ["\"", "\"abc", "\"abc\\", "\"abc\\\""] {
        let err = parse_error(unterminated);
        assert_eq!(err.pos, 0, "{unterminated:?}: {err}");
        assert!(
            err.message.contains("unterminated string literal"),
            "{unterminated:?}: {err}"
        );
    }
}

#[test]
fn embedded_controls_and_nul_in_strings_are_preserved() {
    assert_string_literal("\"a\0b\"", "a\0b");
    assert_string_literal("\"line1\nline2\"", "line1\nline2");
    assert_string_literal("\"a\tb\rc\"", "a\tb\rc");
}

// ---------------------------------------------------------------------------
// Identifiers and Unicode lexing
// ---------------------------------------------------------------------------

#[test]
fn identifier_lexing_ascii_underscore_and_unicode() {
    for (source, name) in [
        ("_", "_"),
        ("_x1", "_x1"),
        ("x_2", "x_2"),
        ("αβγ", "αβγ"),
        ("π", "π"),
        ("Ω", "Ω"),
        ("µ", "µ"),
        ("μ", "μ"),
        ("°", "°"),
        ("a°b", "a°b"),
    ] {
        assert_eval(source, ident(name));
    }

    assert_eval("true", Expr::Bool(true));
    assert_eval("false", Expr::Bool(false));

    assert_eval(
        "true_x + false1",
        bin(BinOp::Add, ident("true_x"), ident("false1")),
    );
    assert_eval("iffy", ident("iffy"));
    assert_eval("if_", ident("if_"));
    assert_eval("truefalse", ident("truefalse"));
    assert_eval("False", ident("False"));
    assert_eval(
        "if(1, 2, 3)",
        call_expr("if", vec![num(1.0), num(2.0), num(3.0)]),
    );

    assert_eval("3 Ω", bin(BinOp::Mul, num(3.0), ident("Ω")));
    assert_eval("5 µs", bin(BinOp::Mul, num(5.0), ident("µs")));
    assert_eval("5 μs", bin(BinOp::Mul, num(5.0), ident("μs")));

    let invalid = parse_error("α$");
    assert_eq!(invalid.pos, 1, "{invalid}");
    assert!(
        invalid.message.contains("unexpected character: $"),
        "{invalid}"
    );
}

// ---------------------------------------------------------------------------
// Arrays, ranges, indexing, and calls
// ---------------------------------------------------------------------------

#[test]
fn matrix_ast_is_row_major_with_dimensions() {
    assert_eval(
        "[1, 2, 3; 4, 5, 6]",
        matrix_expr(
            2,
            3,
            vec![num(1.0), num(2.0), num(3.0), num(4.0), num(5.0), num(6.0)],
        ),
    );
    assert_eval(
        "[1, 2; 3, 4; 5, 6]",
        matrix_expr(
            3,
            2,
            vec![num(1.0), num(2.0), num(3.0), num(4.0), num(5.0), num(6.0)],
        ),
    );
    assert_eval("[1; 2]", matrix_expr(2, 1, vec![num(1.0), num(2.0)]));
}

#[test]
fn nested_arrays_and_empty_vector_literals() {
    assert_eval("[]", vector_expr(vec![]));
    assert_eval("[ ]", vector_expr(vec![]));
    assert_eval(
        "[[1, 2], [3, 4]]",
        vector_expr(vec![
            vector_expr(vec![num(1.0), num(2.0)]),
            vector_expr(vec![num(3.0), num(4.0)]),
        ]),
    );
    assert_eval(
        "[[1, 2]; [3, 4]]",
        matrix_expr(
            2,
            1,
            vec![
                vector_expr(vec![num(1.0), num(2.0)]),
                vector_expr(vec![num(3.0), num(4.0)]),
            ],
        ),
    );
    assert_eval(
        "nested[[1, 2]]",
        index_expr(ident("nested"), vec![vector_expr(vec![num(1.0), num(2.0)])]),
    );
}

#[test]
fn malformed_array_literals_are_parse_errors() {
    for bad in [
        "[1, 2,]",
        "[,1]",
        "[1,,2]",
        "[1;]",
        "[;]",
        "[true false]",
        "[1, 2; true false]",
        "[1, 2; 3, 4]]",
        "[[1, 2]",
        "[1, 2)]",
    ] {
        let err = parse_error(bad);
        assert!(!err.message.is_empty(), "{bad:?}");
    }
}

#[test]
fn matrix_ragged_rows_report_error_at_detected_position() {
    for bad in ["[1, 2; 3, 4; 5]", "[1; 2, 3]"] {
        let err = parse_error(bad);
        assert_eq!(err.pos, bad.chars().count(), "{bad:?}: {err}");
        assert!(
            err.message.contains("same number of columns"),
            "{bad:?}: {err}"
        );
    }

    let with_trailing = "[1, 2; 3, 4; 5] + 1";
    let err = parse_error(with_trailing);
    assert_eq!(
        err.pos,
        with_trailing.find('+').unwrap(),
        "{with_trailing:?}: {err}"
    );
    assert!(
        err.message.contains("same number of columns"),
        "{with_trailing:?}: {err}"
    );
}

#[test]
fn strings_bools_and_affine_elements_in_arrays_and_indexing() {
    assert_eval(
        r#"["x", true, false]"#,
        vector_expr(vec![string("x"), Expr::Bool(true), Expr::Bool(false)]),
    );
    assert_eval(
        r#"["a", "b"; true, false]"#,
        matrix_expr(
            2,
            2,
            vec![
                string("a"),
                string("b"),
                Expr::Bool(true),
                Expr::Bool(false),
            ],
        ),
    );
    assert_eval(
        "[20 °C, -5 degC, 32 °F]",
        vector_expr(vec![
            affine(20.0, "°C"),
            affine(-5.0, "degC"),
            affine(32.0, "°F"),
        ]),
    );
    assert_eval(
        r#"["x", "y"][1]"#,
        index_expr(vector_expr(vec![string("x"), string("y")]), vec![num(1.0)]),
    );

    let mut env = Environment::new();
    for (source, expected) in [
        (r#"["x", true][1]"#, Value::Bool(true)),
        ("[false, true][0]", Value::Bool(false)),
        (r#"["a", "b"][1]"#, Value::String("b".into())),
    ] {
        let statement = parse_statement(source).unwrap();
        assert_eq!(
            env.exec(&statement).unwrap(),
            expected,
            "evaluation mismatch for {source:?}"
        );
    }
}

#[test]
fn malformed_index_expressions_are_parse_errors() {
    for bad in [
        "v[ ]",
        "A[]",
        "v[0,,1]",
        "v[,0]",
        "v[0 true]",
        "A[0,1",
        "v[0]]",
        "[1, 2][]",
        "v[0][ ]",
    ] {
        let err = parse_error(bad);
        assert!(!err.message.is_empty(), "{bad:?}");
    }

    let empty = parse_error("v[ ]");
    assert!(empty.message.contains("empty index"), "{empty}");
}

#[test]
fn malformed_range_forms_are_parse_errors() {
    for bad in [
        "1, .. 3",
        "1, 2 ..",
        "1,, 2..3",
        "1, 2, 3..4",
        "1..2..3..4",
        "1 .. +",
        "1, 2..3..4",
    ] {
        let err = parse_error(bad);
        assert!(!err.message.is_empty(), "{bad:?}");
    }
}

#[test]
fn nested_ranges_and_matrices_parse_structurally() {
    assert_eval(
        "(0..2)..(4..6)",
        range_expr(
            range_expr(num(0.0), None, num(2.0)),
            None,
            range_expr(num(4.0), None, num(6.0)),
        ),
    );
    assert_eval(
        "[0..2; 3..5]",
        matrix_expr(
            2,
            1,
            vec![
                range_expr(num(0.0), None, num(2.0)),
                range_expr(num(3.0), None, num(5.0)),
            ],
        ),
    );
    assert_eval(
        "[1, 2; 3, 4][0, 1][0]",
        index_expr(
            index_expr(
                matrix_expr(2, 2, vec![num(1.0), num(2.0), num(3.0), num(4.0)]),
                vec![num(0.0), num(1.0)],
            ),
            vec![num(0.0)],
        ),
    );
    assert_eval(
        "v[0..2]",
        index_expr(ident("v"), vec![range_expr(num(0.0), None, num(2.0))]),
    );
}

#[test]
fn call_ast_shapes_nested_calls_arrays_ranges_and_indexes() {
    assert_eval("f()", call_expr("f", vec![]));
    assert_eval(
        "f(a, b, c)",
        call_expr("f", vec![ident("a"), ident("b"), ident("c")]),
    );
    assert_eval(
        "f(g(1), h())",
        call_expr(
            "f",
            vec![call_expr("g", vec![num(1.0)]), call_expr("h", vec![])],
        ),
    );
    assert_eval(
        "[f(1), g(2)]",
        vector_expr(vec![
            call_expr("f", vec![num(1.0)]),
            call_expr("g", vec![num(2.0)]),
        ]),
    );
    assert_eval(
        "v[f(1)]",
        index_expr(ident("v"), vec![call_expr("f", vec![num(1.0)])]),
    );
    assert_eval(
        "0..len(v)",
        range_expr(num(0.0), None, call_expr("len", vec![ident("v")])),
    );
    assert_eval(
        "sum(0, 2..10)",
        call_expr("sum", vec![range_expr(num(0.0), Some(num(2.0)), num(10.0))]),
    );
    assert_eval(
        "f(0, 2..10, 5)",
        call_expr(
            "f",
            vec![range_expr(num(0.0), Some(num(2.0)), num(10.0)), num(5.0)],
        ),
    );
    assert_eval(
        "f(0, 2, 4..10)",
        call_expr(
            "f",
            vec![num(0.0), range_expr(num(2.0), Some(num(4.0)), num(10.0))],
        ),
    );
    assert_eval(
        "f(1, (2..10))",
        call_expr("f", vec![num(1.0), range_expr(num(2.0), None, num(10.0))]),
    );
}

#[test]
fn malformed_call_syntax_is_rejected() {
    for bad in [
        "f(,)",
        "f(1,)",
        "f(,1)",
        "f(true false)",
        "f(1; 2)",
        "f(1",
        "f)",
        "f((1)",
        "f(1))",
        "f(1, 2,)",
        "f(1..2..3)",
    ] {
        let err = parse_error(bad);
        assert!(!err.message.is_empty(), "{bad:?}");
    }
}

// ---------------------------------------------------------------------------
// Function definitions and signatures
// ---------------------------------------------------------------------------

#[test]
fn function_definition_bodies_with_arrays_ranges_affine_and_calls() {
    assert_function(
        "sum_to(n) := sum(0, 1..n)",
        "sum_to",
        &["n"],
        call_expr(
            "sum",
            vec![range_expr(num(0.0), Some(num(1.0)), ident("n"))],
        ),
    );
    assert_function(
        "vec(x) := [x, x^2]",
        "vec",
        &["x"],
        vector_expr(vec![ident("x"), bin(BinOp::Pow, ident("x"), num(2.0))]),
    );
    assert_function(
        "mat(x) := [x, 0; 0, x]",
        "mat",
        &["x"],
        matrix_expr(2, 2, vec![ident("x"), num(0.0), num(0.0), ident("x")]),
    );
    assert_function(
        "temp(c) := 20 °C + c",
        "temp",
        &["c"],
        bin(BinOp::Add, affine(20.0, "°C"), ident("c")),
    );
    assert_function(
        "is_pos(x) := x > 0",
        "is_pos",
        &["x"],
        cmp(CompareOp::Gt, ident("x"), num(0.0)),
    );
    assert_function(
        "compose(x) := f(g(x), [1, 2][0])",
        "compose",
        &["x"],
        call_expr(
            "f",
            vec![
                call_expr("g", vec![ident("x")]),
                index_expr(vector_expr(vec![num(1.0), num(2.0)]), vec![num(0.0)]),
            ],
        ),
    );
    assert_function(
        "three(x, y, z) := x + y + z",
        "three",
        &["x", "y", "z"],
        bin(
            BinOp::Add,
            bin(BinOp::Add, ident("x"), ident("y")),
            ident("z"),
        ),
    );
    assert_function(
        "fläche(α, _β) := α * _β",
        "fläche",
        &["α", "_β"],
        bin(BinOp::Mul, ident("α"), ident("_β")),
    );
    assert_function(
        "f() := [1, 2]",
        "f",
        &[],
        vector_expr(vec![num(1.0), num(2.0)]),
    );
    assert_function("f (x) := x", "f", &["x"], ident("x"));
    assert_function(
        "f(x) := x == 1",
        "f",
        &["x"],
        cmp(CompareOp::Eq, ident("x"), num(1.0)),
    );
}

#[test]
fn function_parameter_validation_positions_and_messages() {
    let duplicate = parse_error("f(x, y, x) := x");
    assert_eq!(duplicate.pos, 8, "{duplicate}");
    assert!(
        duplicate.message.contains("duplicate parameter name: x"),
        "{duplicate}"
    );

    let reserved_param = parse_error("f(x, if) := x");
    assert_eq!(reserved_param.pos, 5, "{reserved_param}");
    assert!(
        reserved_param
            .message
            .contains("reserved name cannot be used as a parameter"),
        "{reserved_param}"
    );

    let invalid_param = parse_error("f(x, true) := x");
    assert_eq!(invalid_param.pos, 5, "{invalid_param}");
    assert!(
        invalid_param
            .message
            .contains("function parameters must be identifiers"),
        "{invalid_param}"
    );

    let false_param = parse_error("f(false) := 1");
    assert!(
        false_param
            .message
            .contains("function parameters must be identifiers"),
        "{false_param}"
    );

    for bad in [
        "f(x, y,) := x",
        "f(x y, z) := x",
        "f(x; y) := x",
        "f(x, y := x",
        "f((x)) := x",
        "f(x]) := x",
        "f(+) := 1",
        "f(..) := 1",
        "f(=) := 1",
        "true(x) := x",
        "false(x) := x",
    ] {
        let err = parse_error(bad);
        assert!(!err.message.is_empty(), "{bad:?}");
    }
}

#[test]
fn non_identifier_definition_headers_are_parse_errors() {
    for bad in [
        "1 := 2",
        "(x) := 2",
        "[1] := 2",
        "x + y := 2",
        "\"s\" := \"t\"",
        "true := 1",
        "x(1.5) := 2",
        "f(x y) := x",
        "f(1) := 1",
    ] {
        let err = parse_error(bad);
        assert!(!err.message.is_empty(), "{bad:?}");
    }
}

#[test]
fn function_definition_trailing_and_extra_equals_errors() {
    for bad in [
        "x = = 1",
        "f(x) := x = 1",
        "f(x) := x]",
        "f(x) := x)",
        "f(x) := x;",
        "f(x) := x; 1",
        "f() := 1 := 2",
    ] {
        let err = parse_error(bad);
        assert!(
            err.message.contains("unexpected input after expression"),
            "{bad:?}: {err}"
        );
    }
}

#[test]
fn keyword_like_function_and_parameter_names_are_allowed() {
    assert_function(
        "iffy(true_x, false1) := true_x + false1",
        "iffy",
        &["true_x", "false1"],
        bin(BinOp::Add, ident("true_x"), ident("false1")),
    );
    assert_define("true_x := 5", "true_x", num(5.0));
}

// ---------------------------------------------------------------------------
// Affine temperature literals
// ---------------------------------------------------------------------------

#[test]
fn affine_literals_all_symbols_and_atom_level_ast() {
    for (source, value, unit) in [
        ("20 °C", 20.0, "°C"),
        ("20 degC", 20.0, "degC"),
        ("68 °F", 68.0, "°F"),
        ("68 degF", 68.0, "degF"),
        ("20°C", 20.0, "°C"),
    ] {
        assert_eval(source, affine(value, unit));
    }

    assert_eval("20 °C * 2", bin(BinOp::Mul, affine(20.0, "°C"), num(2.0)));
    assert_eval("2 20 °C", bin(BinOp::Mul, num(2.0), affine(20.0, "°C")));
    assert_eval("2 + 20 °C", bin(BinOp::Add, num(2.0), affine(20.0, "°C")));
    assert_eval(
        "20 °C + 5 K",
        bin(
            BinOp::Add,
            affine(20.0, "°C"),
            bin(BinOp::Mul, num(5.0), ident("K")),
        ),
    );
    assert_eval("2 ^ 20 °C", bin(BinOp::Pow, num(2.0), affine(20.0, "°C")));
    assert_eval("(20 °C)", affine(20.0, "°C"));
    assert_eval("20 °C ^ 2", bin(BinOp::Pow, affine(20.0, "°C"), num(2.0)));
    assert_eval(
        "-20 °C ^ 2",
        neg(bin(BinOp::Pow, affine(20.0, "°C"), num(2.0))),
    );
}

#[test]
fn affine_unary_minus_folding_and_negative_values() {
    assert_eval("-20 °C", affine(-20.0, "°C"));
    assert_eval("- 20 degF", affine(-20.0, "degF"));
    assert_eval("-(20 °C)", affine(-20.0, "°C"));
    assert_eval("--20 °C", affine(20.0, "°C"));
    assert_eval(
        "-2 * 20 °C",
        bin(BinOp::Mul, neg(num(2.0)), affine(20.0, "°C")),
    );
    assert_eval("2 * -20 °C", bin(BinOp::Mul, num(2.0), affine(-20.0, "°C")));
}

#[test]
fn standalone_affine_symbols_parse_as_ident_and_non_affine_units_multiply() {
    for unit in ["°C", "degC", "℃", "°F", "degF", "℉"] {
        assert_eval(unit, ident(unit));
    }

    assert_eval("20 degc", bin(BinOp::Mul, num(20.0), ident("degc")));
    assert_eval("20 DEGC", bin(BinOp::Mul, num(20.0), ident("DEGC")));
    assert_eval("20 °c", bin(BinOp::Mul, num(20.0), ident("°c")));
    assert_eval("20 kg", bin(BinOp::Mul, num(20.0), ident("kg")));
    assert_eval("20 K", bin(BinOp::Mul, num(20.0), ident("K")));
    assert_eval("20 * °C", bin(BinOp::Mul, num(20.0), ident("°C")));
}

// ---------------------------------------------------------------------------
// Error contract, hostile inputs, determinism, and round-trip consistency
// ---------------------------------------------------------------------------

#[test]
fn parse_error_display_and_error_trait_format() {
    for source in ["1 +", "$", "\"unterminated", "f(x, x) := x"] {
        let err = parse_error(source);
        assert!(!err.message.is_empty(), "{source:?}");
        assert_eq!(
            err.to_string(),
            format!("parse error at {}: {}", err.pos, err.message),
            "{source:?}"
        );
        let _: &dyn std::error::Error = &err;
    }
}

#[test]
fn parse_error_character_positions_with_multibyte_prefix() {
    let unexpected = parse_error("α + $");
    assert_eq!(unexpected.pos, 4, "{unexpected}");
    assert!(
        unexpected.message.contains("unexpected character: $"),
        "{unexpected}"
    );

    let unexpected_emoji = parse_error("😀");
    assert_eq!(unexpected_emoji.pos, 0, "{unexpected_emoji}");
    assert!(
        unexpected_emoji
            .message
            .contains("unexpected character: 😀"),
        "{unexpected_emoji}"
    );

    let missing_operand = parse_error("é + + 1");
    assert_eq!(missing_operand.pos, 4, "{missing_operand}");

    let escape = parse_error(r#""é\u{}""#);
    assert_eq!(escape.pos, 5, "{escape}");
    assert!(escape.message.contains("bad unicode escape"), "{escape}");
}

#[test]
fn prime_marks_continue_identifiers_but_do_not_start_them() {
    for name in ["f'", "x'", "y''", "x′", "f'_1"] {
        assert_eq!(
            parse_statement(name).expect(name),
            Statement::Evaluate(Expr::Ident(name.into()))
        );
        assert!(matches!(
            parse_statement(&format!("{name} := 2")).expect(name),
            Statement::Define { name: parsed, .. } if parsed == name
        ));
        assert!(matches!(
            parse_statement(&format!("{name}(x) := x^2")).expect(name),
            Statement::DefineFunction { name: parsed, .. } if parsed == name
        ));
        assert!(matches!(
            parse_statement(&format!("{name}(3) =")).expect(name),
            Statement::Evaluate(Expr::Call { name: parsed, .. }) if parsed == name
        ));
    }
    for (source, pos, message) in [
        ("'", 0, "unexpected character: '"),
        ("'x", 0, "unexpected character: '"),
        ("3'", 1, "unexpected character: '"),
        ("(x)'", 3, "unexpected character: '"),
        ("′x", 0, "unexpected character: ′"),
        ("f'@", 2, "unexpected character: @"),
    ] {
        let error = parse_error(source);
        assert_eq!((error.pos, error.message.as_str()), (pos, message));
    }
}

#[test]
fn parse_error_character_messages_are_plain_and_escape_only_nonprintable() {
    let apostrophe = parse_error("1 + '");
    assert_eq!(apostrophe.pos, 4, "{apostrophe}");
    assert_eq!(
        apostrophe.to_string(),
        "parse error at 4: unexpected character: '"
    );
    assert!(
        !apostrophe.message.contains('\\') && !apostrophe.message.contains('"'),
        "printable apostrophe must not be debug-escaped: {}",
        apostrophe.message
    );

    let emoji = parse_error("😀");
    assert_eq!(emoji.message, "unexpected character: 😀");

    for (source, expected) in [
        ("\u{0}", "\\u{0}"),
        ("\u{7}", "\\u{7}"),
        ("\u{1b}", "\\u{1b}"),
        ("\u{200B}", "\\u{200b}"),
    ] {
        let error = parse_error(source);
        assert_eq!(
            error.message,
            format!("unexpected character: {expected}"),
            "source {source:?}"
        );
        assert!(
            !error.message.chars().any(char::is_control),
            "raw control character leaked into {source:?}: {:?}",
            error.message
        );
    }
}

#[test]
fn parse_error_at_eof_uses_unicode_scalar_positions() {
    let mut mismatches = Vec::new();
    for source in ["α +", "α := ", "α + (1", "α + v[0", "αβ + (1", "\u{00A0}"] {
        let err = parse_error(source);
        let expected = source.chars().count();
        if err.pos != expected {
            mismatches.push(format!(
                "{source:?}: expected char pos {expected}, got {} ({err})",
                err.pos
            ));
        }
    }
    assert!(
        mismatches.is_empty(),
        "ParseError.pos must count Unicode scalar values, not UTF-8 bytes: {mismatches:?}"
    );
}

#[test]
fn all_error_categories_return_nonempty_messages_and_positions() {
    let cases = [
        ("malformed number", "1e999"),
        ("malformed number", "1e+"),
        ("malformed string", "\"unterminated"),
        ("malformed escape", r#""\q""#),
        ("malformed unicode escape", r#""\u{}""#),
        ("unexpected character", "1 & 2"),
        ("unexpected character", "1 # c"),
        ("unexpected character", "@"),
        ("missing operand", "1 +"),
        ("missing operand", "* 2"),
        ("missing operand", "()"),
        ("missing )", "(1 + 2"),
        ("missing )", "sin(1"),
        ("missing ]", "[1, 2"),
        ("missing ]", "v[0"),
        ("bad separator", "[true false]"),
        ("bad separator", "f(true false)"),
        ("bad separator", "[1, 2,]"),
        ("bad separator", "f(1,)"),
        ("duplicate parameter", "f(x, x) := x"),
        ("invalid parameter", "f(1) := 1"),
        ("reserved parameter", "f(if) := 1"),
        ("malformed signature", "f(x := x"),
        ("malformed signature", "f(x y) := x"),
        ("ragged matrix", "[1, 2; 3]"),
        ("malformed range", "1.."),
        ("malformed range", "..2"),
        ("empty index", "v[]"),
        ("trailing input", "1 )"),
        ("trailing input", "1; 2"),
        ("trailing input", "x = 1"),
        ("no unit", "x := 1 = 2"),
        ("no unit", "x := 1 = 2*m"),
        ("extra =", "f(x) := x ="),
        ("empty input", ""),
        ("empty input", "   "),
    ];

    for (category, source) in cases {
        let err = parse_error(source);
        assert!(!err.message.is_empty(), "{category}: {source:?}");
        assert_eq!(
            err.to_string(),
            format!("parse error at {}: {}", err.pos, err.message),
            "{category}: {source:?}"
        );
        assert!(
            err.pos <= source.chars().count(),
            "{category}: {source:?} pos {} exceeds {} chars",
            err.pos,
            source.chars().count()
        );
    }
}

#[test]
fn deterministic_parse_is_repeatable_and_whitespace_insensitive() {
    for source in [
        "1 + 2 * 3 ^ 2",
        "a || !b && c == d",
        "-20 °C",
        "f(x, y) := x^2 + y^2",
        "[1, 2; 3, 4]",
        "values(r)[2]",
        r#""a\n\u{41}""#,
        "sum(0, 2..10)",
    ] {
        let first = parse_statement(source).unwrap_or_else(|error| panic!("{source:?}: {error}"));
        for _ in 0..4 {
            assert_eq!(
                parse_statement(source).unwrap_or_else(|error| panic!("{source:?}: {error}")),
                first,
                "non-deterministic parse for {source:?}"
            );
        }
    }

    for (compact, spaced) in [
        ("1+2*3", "  1 +\t2 *\n3 "),
        ("f(x,y):=x+y", "f ( x , y ) := x + y"),
        ("A[0,1]", "A [ 0 , 1 ]"),
        ("[1,2;3,4]", "[ 1 , 2 ; 3 , 4 ]"),
        ("0,2..10", "0 , 2 .. 10"),
        ("20 °C", "20\u{00A0}°C"),
        ("sin(pi/2)", "sin ( pi / 2 )"),
    ] {
        assert_eq!(
            parse_statement(compact).unwrap_or_else(|error| panic!("{compact:?}: {error}")),
            parse_statement(spaced).unwrap_or_else(|error| panic!("{spaced:?}: {error}")),
            "whitespace changed AST: {compact:?} vs {spaced:?}"
        );
    }
}

fn format_expr(expr: &Expr) -> String {
    match expr {
        Expr::Number(value) => format!("{value:?}"),
        Expr::Bool(value) => value.to_string(),
        Expr::String(value) => {
            let mut out = String::from("\"");
            for ch in value.chars() {
                match ch {
                    '\n' => out.push_str("\\n"),
                    '\r' => out.push_str("\\r"),
                    '\t' => out.push_str("\\t"),
                    '\0' => out.push_str("\\0"),
                    '\\' => out.push_str("\\\\"),
                    '"' => out.push_str("\\\""),
                    other if other.is_control() => {
                        out.push_str(&format!("\\u{{{:X}}}", other as u32));
                    }
                    other => out.push(other),
                }
            }
            out.push('"');
            out
        }
        Expr::AffineQuantity { value, unit } => format!("({value:?} {unit})"),
        Expr::Ident(name) => name.clone(),
        Expr::Neg(inner) => format!("(-({}))", format_expr(inner)),
        Expr::Not(inner) => format!("(!({}))", format_expr(inner)),
        Expr::Call { name, args } => {
            let args = args.iter().map(format_expr).collect::<Vec<_>>().join(", ");
            format!("{name}({args})")
        }
        Expr::Binary { op, lhs, rhs } => {
            let symbol = match op {
                BinOp::Add => "+",
                BinOp::Sub => "-",
                BinOp::Mul => "*",
                BinOp::Div => "/",
                BinOp::Pow => "^",
            };
            format!("({} {symbol} {})", format_expr(lhs), format_expr(rhs))
        }
        Expr::Compare { op, lhs, rhs } => {
            let symbol = match op {
                CompareOp::Eq => "==",
                CompareOp::Ne => "!=",
                CompareOp::Lt => "<",
                CompareOp::Le => "<=",
                CompareOp::Gt => ">",
                CompareOp::Ge => ">=",
            };
            format!("({} {symbol} {})", format_expr(lhs), format_expr(rhs))
        }
        Expr::Logical { op, lhs, rhs } => {
            let symbol = match op {
                LogicalOp::And => "&&",
                LogicalOp::Or => "||",
            };
            format!("({} {symbol} {})", format_expr(lhs), format_expr(rhs))
        }
        Expr::Vector(elements) => {
            let elements = elements
                .iter()
                .map(format_expr)
                .collect::<Vec<_>>()
                .join(", ");
            format!("[{elements}]")
        }
        Expr::Matrix { rows, cols, data } => {
            debug_assert_eq!(data.len(), rows * cols);
            let rows_text = data
                .chunks(*cols)
                .map(|row| row.iter().map(format_expr).collect::<Vec<_>>().join(", "))
                .collect::<Vec<_>>()
                .join("; ");
            format!("[{rows_text}]")
        }
        Expr::Range { start, next, end } => match next {
            Some(next) => format!(
                "({}, {} .. {})",
                format_expr(start),
                format_expr(next),
                format_expr(end)
            ),
            None => format!("({} .. {})", format_expr(start), format_expr(end)),
        },
        Expr::Index { target, indices } => {
            let indices = indices
                .iter()
                .map(format_expr)
                .collect::<Vec<_>>()
                .join(", ");
            format!("({})[{indices}]", format_expr(target))
        }
        Expr::Derivative { .. }
        | Expr::PartialDerivative { .. }
        | Expr::Integral { .. }
        | Expr::Summation { .. }
        | Expr::Product { .. }
        | Expr::Gradient { .. }
        | Expr::Limit { .. }
        | Expr::Program(_) => format!("{expr:?}"),
    }
}

fn format_statement(statement: &Statement) -> String {
    match statement {
        Statement::Define { name, expr } => format!("{name} := {}", format_expr(expr)),
        Statement::DefineElements { target, expr }
        | Statement::DefineDestructure { target, expr } => {
            format!("{} := {}", format_expr(target), format_expr(expr))
        }
        Statement::GlobalDefineDestructure { target, expr } => {
            format!("{} ≡ {}", format_expr(target), format_expr(expr))
        }
        Statement::DefineFunction { name, params, body } => {
            format!("{name}({}) := {}", params.join(", "), format_expr(body))
        }
        Statement::GlobalDefine { name, expr } => format!("{name} ≡ {}", format_expr(expr)),
        Statement::SymbolicChain { .. } | Statement::ShownDefinition { .. } => {
            format!("{statement:?}")
        }
        Statement::SymbolicEval {
            expr,
            keywords,
            hide_lhs,
            hide_keywords,
        } => {
            let mut out = format_expr(expr);
            out.push_str(" ->");
            for (index, keyword) in keywords.iter().enumerate() {
                if index == 0 {
                    out.push(' ');
                } else {
                    out.push_str(" -> ");
                }
                out.push_str(&keyword.name);
                if !keyword.arguments.is_empty() {
                    let args = keyword
                        .arguments
                        .iter()
                        .map(format_expr)
                        .collect::<Vec<_>>()
                        .join(", ");
                    out.push_str(&format!("({args})"));
                }
            }
            if *hide_lhs {
                out.push_str(" hide_lhs");
            }
            if *hide_keywords {
                out.push_str(" hide_keywords");
            }
            out
        }
        Statement::Evaluate(expr) => format_expr(expr),
    }
}

#[test]
fn ast_round_trip_through_canonical_source_formatter() {
    for source in [
        "x := 1 + 2 * 3 ^ 2",
        "f(x, y) := x^2 + y^2",
        "answer() := 42",
        "a != b || (c <= 3 && !d)",
        "[1, 2, 3]",
        "[1, 2, 3; 4, 5, 6]",
        "[[1, 2], [3, 4]]",
        "[]",
        "0, 2 .. 10",
        "1 + 2..3 * 4",
        "values(r)[2][0]",
        "f(g(1), h(2, 3))",
        r#"["a\n", true, 20 °C, -5 degC]"#,
        r#""line1\nline2\u{1F600}""#,
        r#""\u{0}\u{7F}""#,
        "20 degF",
        "-20 °C",
        "f(x) := [x, 20 °C; 0, -1 degC]",
        "sum_to(n) := sum(0, 1..n)",
        "x := \"hello\\tworld\"",
        "true && false || !true",
        "[1, 2][0]",
        "A[0, 1] ^ 2",
        "2 ^ 3 ^ 2",
        "-2 ^ 2",
        "2 ^ -2",
        "f() := 20 °C",
        "[1, 2; 3, 4][0, 1][0]",
        "(0..2)..(4..6)",
        "[0..2; 3..5]",
    ] {
        let statement =
            parse_statement(source).unwrap_or_else(|error| panic!("{source:?}: {error}"));
        let rendered = format_statement(&statement);
        let reparsed = parse_statement(&rendered)
            .unwrap_or_else(|error| panic!("round-trip parse failed for {rendered:?}: {error}"));
        assert_eq!(
            reparsed, statement,
            "round-trip mismatch for {source:?} via {rendered:?}"
        );
    }
}

fn assert_hostile_result(source: &str) {
    match parse_statement(source) {
        Ok(_) => {}
        Err(err) => {
            assert!(
                !err.message.is_empty(),
                "empty error message for {source:?}"
            );
            assert_eq!(
                err.to_string(),
                format!("parse error at {}: {}", err.pos, err.message),
                "{source:?}"
            );
            assert!(
                err.pos <= source.len(),
                "{source:?}: pos {} exceeds byte length {}",
                err.pos,
                source.len()
            );
        }
    }
}

#[test]
fn hostile_inputs_never_panic_and_yield_ast_or_parse_error() {
    let fixed = [
        "", " ", "\t\r\n", "\u{00A0}", "[[[[", "))))", "++++", "----", "****", "////", "^^^^",
        "!!!!", "&&&&", "||||", "..", "...", ",", ";", ":", ":=", "=", "==", "!=", "<=", ">=", "[",
        "]", "(", ")", "()", "[]", "{", "}", "$", "@", "#", "\"", "'", "\\", "あ", "Ω", "°", "😀",
        "\0", "f(", "f()", "[1;", "v[]", "1e",
    ];
    for source in fixed {
        assert_hostile_result(source);
    }

    const ALPHABET: &[char] = &[
        '0', '1', '2', '9', '.', 'e', 'E', '+', '-', '*', '/', '^', '(', ')', '[', ']', ',', ';',
        ':', '=', '!', '<', '>', '&', '|', '_', '°', 'a', 'x', 'Ω', 'µ', 'μ', 'α', 'π', '😀', 'é',
        '"', '\\', ' ', '\t', '\n', '\0', '#', '@', '$', '{', '}',
    ];
    let mut state: u64 = 0x9E37_79B9_7F4A_7C15;
    for _ in 0..2_500 {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        let len = ((state >> 33) % 32) as usize;
        let mut source = String::new();
        for _ in 0..len {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            let index = ((state >> 33) as usize) % ALPHABET.len();
            source.push(ALPHABET[index]);
        }
        assert_hostile_result(&source);
    }

    let ascii_alphabet: Vec<char> = ALPHABET.iter().copied().filter(char::is_ascii).collect();
    let mut ascii_state: u64 = 0x1234_5678_9ABC_DEF0;
    for _ in 0..1_000 {
        ascii_state = ascii_state
            .wrapping_mul(2_862_933_555_777_941_757)
            .wrapping_add(3_037_000_493);
        let len = ((ascii_state >> 33) % 24) as usize;
        let mut source = String::new();
        for _ in 0..len {
            ascii_state = ascii_state
                .wrapping_mul(2_862_933_555_777_941_757)
                .wrapping_add(3_037_000_493);
            let index = ((ascii_state >> 33) as usize) % ascii_alphabet.len();
            source.push(ascii_alphabet[index]);
        }
        match parse_statement(&source) {
            Ok(_) => {}
            Err(err) => {
                assert!(!err.message.is_empty(), "{source:?}");
                assert!(
                    err.pos <= source.chars().count(),
                    "ASCII hostile input {source:?} pos {} > {}",
                    err.pos,
                    source.chars().count()
                );
            }
        }
    }
}

#[test]
fn deep_nesting_never_panics_and_stays_bounded() {
    std::thread::Builder::new()
        .stack_size(8 * 1024 * 1024)
        .spawn(|| {
            let depth = 512;
            let balanced = format!("{}1{}", "(".repeat(depth), ")".repeat(depth));
            assert_eq!(
                parse_statement(&balanced)
                    .unwrap_or_else(|error| panic!("balanced nesting: {error}")),
                Statement::Evaluate(num(1.0))
            );

            let unbalanced = format!("{}1", "(".repeat(depth));
            let err = parse_error(&unbalanced);
            assert!(!err.message.is_empty());

            let negated = format!("{}x", "-".repeat(depth));
            match parse_statement(&negated).unwrap_or_else(|error| panic!("unary chain: {error}")) {
                Statement::Evaluate(_) => {}
                other => panic!("expected evaluation for unary chain, got {other:?}"),
            }

            let inverted = format!("{}x", "!".repeat(depth));
            match parse_statement(&inverted).unwrap_or_else(|error| panic!("not chain: {error}")) {
                Statement::Evaluate(_) => {}
                other => panic!("expected evaluation for not chain, got {other:?}"),
            }

            let indexed = format!("v{}", "[0]".repeat(depth));
            match parse_statement(&indexed).unwrap_or_else(|error| panic!("index chain: {error}")) {
                Statement::Evaluate(_) => {}
                other => panic!("expected evaluation for index chain, got {other:?}"),
            }

            let call_depth = 128;
            let nested_calls = format!("{}1{}", "f(".repeat(call_depth), ")".repeat(call_depth));
            match parse_statement(&nested_calls)
                .unwrap_or_else(|error| panic!("nested calls: {error}"))
            {
                Statement::Evaluate(_) => {}
                other => panic!("expected evaluation for nested calls, got {other:?}"),
            }

            let array_depth = 64;
            let nested_arrays = format!("{}1{}", "[".repeat(array_depth), "]".repeat(array_depth));
            match parse_statement(&nested_arrays)
                .unwrap_or_else(|error| panic!("nested arrays: {error}"))
            {
                Statement::Evaluate(_) => {}
                other => panic!("expected evaluation for nested arrays, got {other:?}"),
            }

            for hostile in [
                "[".repeat(512),
                ")".repeat(512),
                format!("{}1", "f(".repeat(256)),
            ] {
                assert_hostile_result(&hostile);
            }
        })
        .expect("spawn parser stack thread")
        .join()
        .expect("parser thread must not panic");
}
