//! `in` as the inch, and the names of physical constants (issue #212).

use mathcrab_core::{
    BinOp, Environment, Expr, IterationBounds, ProgramStep, Statement, format_value,
};
use mathcrab_parser::parse_statement;

fn expr(source: &str) -> Expr {
    match parse_statement(source) {
        Ok(Statement::Evaluate(expr)) => expr,
        other => panic!("{source}: {other:?}"),
    }
}

fn shown(lines: &[&str]) -> String {
    let mut env = Environment::new();
    let mut last = String::new();
    for line in lines {
        let statement = parse_statement(line).unwrap_or_else(|e| panic!("{line}: {e:?}"));
        let value = env
            .exec(&statement)
            .unwrap_or_else(|e| panic!("{line}: {e}"));
        last = format_value(&value, &Default::default());
    }
    last
}

fn si(source: &str) -> f64 {
    Environment::new()
        .exec_quantity(&parse_statement(source).unwrap())
        .unwrap_or_else(|e| panic!("{source}: {e}"))
        .value
}

#[test]
fn in_is_the_inch_after_an_operand() {
    assert_eq!(
        expr("1 in"),
        Expr::Binary {
            op: BinOp::Mul,
            lhs: Box::new(Expr::Number(1.0)),
            rhs: Box::new(Expr::Ident("in".into())),
        }
    );
    assert_eq!(expr("3 in"), expr("3*in"));
    assert_eq!(expr("3in"), expr("3*in"));
    assert_eq!(expr("2 in^2"), expr("2*in^2"));
    assert_eq!(expr("(a + b) in"), expr("(a + b)*in"));
    assert_eq!(shown(&["1 in"]), "1 in");
    assert_eq!(shown(&["x := 3", "x in"]), "3 in");
    assert_eq!(shown(&["[1 in, 2 in]"]), "[1 in, 2 in]");
}

#[test]
fn compound_lengths_add_up() {
    for source in ["12 in + 1 ft", "1 ft + 12 in", "(12 in + 1 ft)", "2 ft"] {
        assert!((si(source) - 0.6096).abs() < 1e-15, "{source}");
    }
    assert_eq!(shown(&["1 ft + 12 in"]), "2 ft");
    assert_eq!(shown(&["1 ft + 1 ft == 2 ft"]), "true");
    assert!((si("5 lbf/in^2") - si("5 psi")).abs() < 1e-9);
    assert!((si("1 in/in") - 1.0).abs() < 1e-15);
}

#[test]
fn for_loops_still_read_in_as_a_keyword() {
    let program = |source: &str| match expr(source) {
        Expr::Program(steps) => steps,
        other => panic!("{source}: {other:?}"),
    };
    let steps = program("{ for i in 1..3 { i } }");
    assert!(
        matches!(&steps[0], ProgramStep::For { var, iterable, .. }
            if var == "i" && *iterable == expr("1..3")),
        "{steps:?}"
    );
    // The keyword and the unit in one loop header, and in its body.
    let steps = program("{ for i in [1 in, 2 in] { i } }");
    assert!(
        matches!(&steps[0], ProgramStep::For { var, iterable, .. }
            if var == "i" && *iterable == expr("[1*in, 2*in]")),
        "{steps:?}"
    );
    assert_eq!(
        shown(&[
            "f(n) := { s ← 0 ft; for i in 1..n { s ← s + i in }; s }",
            "f(3)"
        ]),
        "0.5 ft"
    );
    assert!(parse_statement("{ for i 1..3 { i } }").is_err());
    assert!(parse_statement("{ for i in { i } }").is_err());
}

#[test]
fn sums_and_products_still_read_in_as_a_keyword() {
    for (source, expected) in [
        ("sum(i^2, i in 1..3)", "14"),
        ("product(i, i in 1..4)", "24"),
    ] {
        assert_eq!(shown(&[source]), expected, "{source}");
    }
    match expr("sum(i in, i in 1..3)") {
        Expr::Summation {
            var,
            bounds: IterationBounds::Range(range),
            body,
        } => {
            assert_eq!(var, "i");
            assert_eq!(*range, expr("1..3"));
            assert_eq!(*body, expr("i*in"));
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn dotted_and_subscripted_constant_names() {
    for (dotted, name) in [
        ("N.A", "N_A"),
        ("e.c", "e_c"),
        ("m.u", "m_u"),
        ("μ.0", "μ_0"),
        ("ε.0", "ε_0"),
        ("Φ.0", "Φ_0"),
        ("R.∞", "R_∞"),
        ("a.0", "a_0"),
    ] {
        assert_eq!(expr(dotted), Expr::Ident(name.into()), "{dotted}");
        assert_eq!(expr(&format!("2*{dotted}+1")), expr(&format!("2*{name}+1")));
    }
    assert_eq!(shown(&["N.A"]), "6.02214076e23 mol^-1");
    assert_eq!(shown(&["c"]), "299792458 m·s^-1");
    assert!((si("c^2*μ.0*ε.0") - 1.0).abs() < 1e-10);
    assert!((si("μ₀") - si("μ.0")).abs() == 0.0);
    assert_eq!(shown(&["5*¤"]), "5");
}

#[test]
fn other_dots_are_unchanged() {
    // A dot between letters is a literal subscript, not one of the constants.
    assert_eq!(expr("x.y"), Expr::Ident("x.y".into()));
    assert_eq!(expr("N.Ab"), Expr::Ident("N.Ab".into()));
    assert!(matches!(expr("a..b"), Expr::Range { .. }));
    assert!(matches!(expr("N..A"), Expr::Range { .. }));
    assert_eq!(expr("a.05"), expr("a*0.05"));
    // Without the subscript mark, infinity is not part of a name.
    assert_eq!(expr("R∞"), expr("R*∞"));
}

#[test]
fn definitions_shadow_new_units_and_constants() {
    assert_eq!(shown(&["c := 3", "c + 1"]), "4");
    assert_eq!(shown(&["G := 2", "G*G"]), "4");
    assert_eq!(shown(&["N.A := 4", "N_A + N.A"]), "8");
    assert_eq!(shown(&["f(c, σ) := c - σ", "f(5, 2)"]), "3");
}
