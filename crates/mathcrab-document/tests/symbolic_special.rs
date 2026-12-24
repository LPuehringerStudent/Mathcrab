//! Special functions in symbolic evaluation: exact values, calculus, series,
//! equations and decimals.

use mathcrab_core::Statement;
use mathcrab_document::symbolic::SymbolicSeeds;
use mathcrab_parser::parse_statement;

fn worksheet(lines: &[&str]) -> Result<String, String> {
    let mut seeds = SymbolicSeeds::default();
    let mut last = Err("no symbolic statement".to_string());
    for line in lines {
        let statement = parse_statement(line).unwrap_or_else(|error| panic!("{line}: {error}"));
        let resolved = seeds.resolve(&statement);
        if let Some(value) = &resolved.symbolic {
            last = value
                .as_ref()
                .map(|value| value.worksheet_text())
                .map_err(ToString::to_string);
            if let Ok(text) = &last {
                assert!(
                    matches!(parse_statement(text), Ok(Statement::Evaluate(_))),
                    "the worksheet cannot typeset {text}"
                );
            }
        }
        seeds.define_resolved(&statement, &resolved);
    }
    last
}

#[track_caller]
fn check(cases: &[(&str, &str)]) {
    for (source, expected) in cases {
        let shown = worksheet(&[source]).unwrap_or_else(|error| panic!("{source}: {error}"));
        assert_eq!(&shown, expected, "{source}");
    }
}

#[test]
fn exact_values() {
    check(&[
        ("Γ(5) ->", "24"),
        ("Γ(1/2) ->", "sqrt(π)"),
        ("Γ(-3/2) ->", "4*sqrt(π)/3"),
        ("beta(1/2, 5/2) ->", "3*π/8"),
        ("fact2(7) ->", "105"),
        ("IsPrime(17) ->", "1"),
        ("numer(x/y + 1) ->", "y + x"),
        ("denom(x/y + 1) ->", "y"),
        ("numer(6/4) ->", "3"),
        ("denom(x/2 + 1/3) ->", "6"),
        ("Zeta(4) ->", "π^4/90"),
        ("Zeta(-3) ->", "1/120"),
        ("Psi(1, 1) ->", "π^2/6"),
        ("Psi(2, 1) ->", "-2*Zeta(3)"),
        ("dilog(2) ->", "-π^2/12"),
        ("polylog(1, x) ->", "-ln(-x + 1)"),
        ("polylog(3, -1) ->", "-3*Zeta(3)/4"),
        ("LambertW(e) ->", "1"),
        ("ellipticF(1, x) ->", "ellipticK(x)"),
        ("ellipticK(0) ->", "π/2"),
        ("Si(-x) ->", "-Si(x)"),
        ("erf(-∞) ->", "-1"),
        ("Jn(0, 0) ->", "1"),
        // Too large for an exact number.
        ("Γ(500) ->", "Γ(500)"),
        // Not a number of arguments the function has.
        ("Si(1, 2) ->", "Si(1, 2)"),
    ]);
}

#[test]
fn derivatives() {
    check(&[
        ("diff(J0(x), x) ->", "-J1(x)"),
        ("diff(Jn(n, x), x) ->", "n*Jn(n, x)/x - Jn(n + 1, x)"),
        ("diff(erf(x^2), x) ->", "4*x*exp(-x^4)/sqrt(π)"),
        ("diff(Si(x), x) ->", "sin(x)/x"),
        ("diff(Γ(x), x) ->", "Psi(x)*Γ(x)"),
        ("diff(polylog(2, x), x) ->", "-ln(-x + 1)/x"),
    ]);
    let error = worksheet(&["diff(Zeta(x), x) ->"]).unwrap_err();
    assert!(error.contains("Zeta"), "{error}");
}

#[test]
fn integrals() {
    check(&[
        ("integrate(sin(x)/x, x) ->", "Si(x)"),
        (
            "integrate(cos(2*x + 1)/x, x) ->",
            "cos(1)*Ci(2*x) - sin(1)*Si(2*x)",
        ),
        ("integrate(exp(x)/x^2, x) ->", "Ei(x) - exp(x)/x"),
        ("integrate(1/ln(x), x) ->", "li(x)"),
        ("integrate(exp(-x^2), x) ->", "sqrt(π)*erf(x)/2"),
        (
            "integrate(sin(x^2), x) ->",
            "sqrt(π/2)*FresnelS(x*sqrt(2/π))",
        ),
        ("integrate(x*J0(x), x) ->", "x*J1(x)"),
        ("integrate(Si(x), x) ->", "cos(x) + x*Si(x)"),
        ("integrate(ln(x)/(1 - x), x) ->", "dilog(x)"),
        ("int(sin(x)/x, x, 0, 2) ->", "Si(2)"),
        ("int(sin(x)/x, x, 0, ∞) ->", "π/2"),
        ("int(exp(-x^2), x, 0, a) ->", "sqrt(π)*erf(a)/2"),
        ("int(exp(-x)/x, x, 1, ∞) ->", "-Ei(-1)"),
        ("int(ln(x)/(1 - x), x, 0, 1) ->", "-π^2/6"),
    ]);
}

#[test]
fn limits_and_series() {
    check(&[
        ("lim(Si(x), x, ∞) ->", "π/2"),
        ("lim(x*J0(x), x, 0) ->", "0"),
        ("lim((Si(x) - x)/x^3, x, 0) ->", "-1/18"),
        ("J0(x) -> series, x, 6", "1 - x^2/4 + x^4/64 - x^6/2304"),
        ("Si(x) -> series, x, 7", "x - x^3/18 + x^5/600 - x^7/35280"),
        (
            "LambertW(x) -> series, x, 6",
            "x - x^2 + 3*x^3/2 - 8*x^4/3 + 125*x^5/24 - 54*x^6/5",
        ),
    ]);
    assert!(worksheet(&["Ci(x) -> series, x, 3"]).is_err());
}

#[test]
fn equations_with_lambert_w() {
    check(&[
        ("u*exp(u) == 5 -> solve, u", "LambertW(5)"),
        ("x*exp(x) == 15/2 -> solve, x", "LambertW(15/2)"),
        ("exp(x) + x == 0 -> solve, x", "-LambertW(1)"),
        ("x*ln(x) == 2 -> solve, x", "exp(LambertW(2))"),
        ("x*2^x == 3 -> solve, x", "LambertW(3*ln(2))/ln(2)"),
        ("LambertW(x) == 2 -> solve, x", "2*exp(2)"),
        // Two real solutions.
        (
            "x*exp(x) == -1/5 -> solve, x",
            "[LambertW(-1, -1/5), LambertW(-1/5)]",
        ),
    ]);
}

#[test]
fn decimals() {
    check(&[
        ("Si(2) -> float, 10", "1.605412977"),
        ("Ei(2) -> float, 12", "4.954234356"),
        ("Si(x) + Ei(2) -> float, 5", "Si(x) + 4.9542"),
        ("Ci(-1) -> float, 5", "0.3374 + 3.1416*i"),
        ("J0.sc(2) -> float, 6", "0.223891"),
    ]);
}

#[test]
fn clear_sym_removes_only_the_symbolic_value() {
    assert_eq!(
        worksheet(&["x := 3", "x + 1 -> explicit, x"]).unwrap(),
        "3 + 1"
    );
    let cleared = worksheet(&["x := 3", "clear.sym(x)", "x + 1 -> explicit, x"]).unwrap();
    assert_eq!(cleared, "x + 1");
}

#[test]
fn a_definition_of_the_same_name_wins() {
    let shown = worksheet(&["beta(a, b) := a - b", "beta(5, 2) ->"]).unwrap();
    assert_eq!(shown, "3");
}
