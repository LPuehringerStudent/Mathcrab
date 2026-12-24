//! Modifiers and settings of the symbolic keywords.

use mathcrab_core::Statement;
use mathcrab_document::symbolic::{SymbolicSeeds, evaluate_symbolic};
use mathcrab_parser::parse_statement;

/// Evaluate the last line with the definitions before it.
fn try_worksheet(lines: &[&str]) -> Result<String, String> {
    let mut seeds = SymbolicSeeds::default();
    let (last, definitions) = lines.split_last().expect("a statement");
    for line in definitions {
        seeds.define(&parse_statement(line).unwrap());
    }
    let statement = parse_statement(last).unwrap_or_else(|error| panic!("{last}: {error}"));
    let Statement::SymbolicEval { expr, keywords, .. } = &statement else {
        panic!("{last} is not symbolic");
    };
    let text = evaluate_symbolic(expr, keywords, &seeds)?.worksheet_text();
    assert!(
        matches!(parse_statement(&text), Ok(Statement::Evaluate(_))),
        "the worksheet cannot typeset {text}"
    );
    Ok(text)
}

fn check(cases: &[(&str, &str)]) {
    for (source, expected) in cases {
        let shown = try_worksheet(&[source]).unwrap_or_else(|error| panic!("{source}: {error}"));
        assert_eq!(&shown, expected, "{source}");
    }
}

#[test]
fn assumptions_simplify_and_filter() {
    check(&[
        ("(-1)^(2*n) -> assume, n = integer", "1"),
        ("sin(π*n) -> assume, n = integer", "0"),
        ("cos(π*n) -> simplify, assume, n = integer", "(-1)^n"),
        ("cos(π*n) -> assume, n = odd", "-1"),
        ("sin(x + 2*π*n) -> assume, n = integer", "sin(x)"),
        (
            "(x^3-1)*(x^2-2) == 0 -> solve, assume, x = real",
            "[1, sqrt(2), -sqrt(2)]",
        ),
        (
            "(x^3-1)*(x^2-2) == 0 -> solve, x, assume, x = RealRange(0, 2)",
            "[1, sqrt(2)]",
        ),
        ("(x^3-1)*(x^2-2) == 0 -> solve, x, assume, x = integer", "1"),
        (
            "x^5-4*x^3-x^2+4 == 0 -> solve, x, assume, x = integer",
            "[-2, 1, 2]",
        ),
        (
            "x^5-4*x^3-x^2+4 == 0 -> solve, x, assume, x = even",
            "[-2, 2]",
        ),
        ("x^5-4*x^3-x^2+4 == 0 -> solve, x, assume, x = odd", "1"),
        ("x^2 == a -> solve, x, assume, x > 0", "sqrt(a)"),
        (
            "sin(x) == 0 -> solve, x, fully, assume, x = RealRange(-1, 10)",
            "[0, π, 2*π, 3*π]",
        ),
        ("sin(x) == 0 -> solve, x, fully, assume, x > 5", "π*_n"),
        ("sqrt((x-3)^2) -> simplify, assume, x > 3", "x - 3"),
        ("abs(x) -> simplify, assume, 0 < x < 5", "x"),
    ]);
}

#[test]
fn systems_with_free_variables() {
    check(&[
        (
            "[2*x+3*y==4, 2*x+z==8] -> solve, x, y, z, fully",
            "[-_z/2 + 4, _z/3 - 4/3, _z]",
        ),
        (
            "[2*x+3*y==4, 2*x+z==8] -> solve, x, y, z, generated < 4, fully, assume, ALL > 0",
            "undefined",
        ),
        (
            "[2*x+3*y==4, 2*x+z==8] -> solve, x, y, z, generated = 6, fully, assume, ALL > 0",
            "[-_z/2 + 4, _z/3 - 4/3, _z]",
        ),
        (
            "[2*x+3*y==4, 2*x+z==8] -> solve, x, y, z, generated = eval(6), fully, assume, ALL > 0",
            "[1, 2/3, 6]",
        ),
    ]);
}

#[test]
fn generated_names_can_be_chosen() {
    check(&[("sin(x) == 0 -> solve, x, fully, using, _n = k", "π*k")]);
}

#[test]
fn improper_integrals_and_principal_values() {
    check(&[
        ("∫(1/x^3, x, -1, 1) ->", "undefined"),
        ("∫(1/x^3, x, -1, 1) -> cauchy", "0"),
        ("∫(1/x, x, -1, 2) -> cauchy", "ln(2)"),
        ("∫(tan(x), x, 0, π) -> cauchy", "0"),
        ("∫(x, x, -∞, ∞) ->", "undefined"),
        ("∫(x, x, -∞, ∞) -> cauchy", "0"),
        ("∫(1/x^2, x, -1, 1) -> cauchy", "undefined"),
        ("∫(1/x^2, x, -1, 1) ->", "∞"),
        ("∫(1/(x^2-1), x, 0, 3) -> cauchy", "ln(2)/2 - ln(4)/2"),
    ]);
}

#[test]
fn fourier_factors() {
    check(&[
        ("Φ(t) -> fourier", "π*Δ(ω) + i/ω"),
        ("π*Δ(ω)+1i/ω -> invfourier, simplify", "Φ(t)"),
        ("Δ(t) -> fourier", "1"),
        ("Δ(ω) -> invfourier", "1/(2*π)"),
        (
            "Δ(t) -> fourier, nfact = 1/sqrt(2*π), ofact = -1",
            "1/sqrt(2*π)",
        ),
        ("t -> fourier, nfact = 1/(2*π)", "-i*Δ(1, ω)"),
        ("t -> fourier, ofact = -1", "2*π*i*Δ(1, ω)"),
        (
            "t -> fourier, ofact = 1/(2*π), nfact = 1",
            "-8*i*π^3*Δ(1, ω)",
        ),
        (
            "ω -> invfourier, ofact = 1/(2*π), nfact = 1",
            "-8*i*π^3*Δ(1, t)",
        ),
        ("1 -> fourier, nfact = a, ofact = b", "2*π*a*Δ(ω)/abs(b)"),
        ("exp(-2*t)*Φ(t) -> fourier", "1/(2 - i*ω)"),
        ("1/(2-1i*ω) -> invfourier", "Φ(t)*exp(-2*t)"),
        ("exp(-t^2) -> fourier", "sqrt(π)*exp(-ω^2/4)"),
        ("cos(3*t) -> fourier", "π*Δ(ω - 3) + π*Δ(ω + 3)"),
        ("i*Δ(1, ω) -> invfourier", "-t/(2*π)"),
        ("2*sin(ω)/ω -> invfourier", "Φ(t + 1) - Φ(t - 1)"),
        ("Φ(t) -> fourier -> invfourier", "Φ(t)"),
        ("1/(2+1i*ω) -> invfourier", "Φ(-t)*exp(2*t)"),
        ("exp(2*t)*Φ(-t) -> fourier", "1/(2 + i*ω)"),
        ("exp(-2*t)*Φ(t) -> fourier, ofact = -1", "1/(2 + i*ω)"),
    ]);
}

#[test]
fn combine_kinds() {
    check(&[
        ("2*sin(x)*cos(x) -> combine", "sin(2*x)"),
        ("2*sin(x)*cos(x) -> combine, sincos", "sin(2*x)"),
        (
            "sinh(x)*sinh(y) -> combine, sinhcosh",
            "cosh(y + x)/2 - cosh(-y + x)/2",
        ),
        ("2*log(3,b)-3*log(2,b) -> combine, log", "log(9/8)/log(b)"),
        ("2*ln(3)-3*ln(2) -> combine, ln", "ln(9/8)"),
        ("atan(1/2)+atan(1/3) -> combine, atan", "π/4"),
        ("atan(2)+atan(3) -> combine, atan", "3*π/4"),
        ("2*log(3)-3*log(2) -> combine, log", "log(9/8)"),
    ]);
}

#[test]
fn rewrite_targets() {
    check(&[
        ("sin(x) -> rewrite, exp", "-i*(exp(i*x) - exp(-i*x))/2"),
        ("sin(x)^2 -> rewrite, cos", "-cos(x)^2 + 1"),
        ("asinh(x) -> rewrite, ln", "ln(sqrt(x^2 + 1) + x)"),
        ("ln(7) -> rewrite, log", "log(7)/log(e)"),
        (
            "-exp(x*1i)*1i/2 + exp(-x*1i)*1i/2 -> rewrite, sincos",
            "sin(x)",
        ),
        ("e^x -> rewrite, sinh", "sinh(x) + 2*sinh(x/2)^2 + 1"),
        ("factorial(n) -> rewrite, gamma", "Γ(n + 1)"),
        (
            "combin(p,q) -> rewrite, gamma",
            "Γ(p + 1)/(Γ(-q + p + 1)*Γ(q + 1))",
        ),
        ("tanh(x) -> rewrite, exp", "(exp(2*x) - 1)/(exp(2*x) + 1)"),
        ("tanh(x) -> rewrite, exp -> rewrite, tanh", "tanh(x)"),
        (
            "tanh(x) -> rewrite, exp, raw",
            "(exp(2*x) - 1)/(exp(2*x) + 1)",
        ),
        ("Φ(x) -> rewrite, sign", "sign(x)/2 + 1/2"),
        ("(tanh(x)+1)/(tanh(x)-1) -> rewrite, exp", "-exp(2*x)"),
        ("1+1i -> rewrite, polar", "sqrt(2)*exp(π*i/4)"),
        ("exp(1i*x) -> rewrite, rectangular", "cos(x) + i*sin(x)"),
    ]);
}

#[test]
fn decomposition() {
    check(&[
        (
            "sin(x)/(cos(x)+1) -> series, x, 20, decomp, coeff, 6",
            "[_C1 == 221930581, _C2 == 486580401635328000, _C3 == 3202291, _C4 == 711374856192000, _C5 == 929569, _C6 == 20922789888000, _C7 == 12454041600, _C8 == 159667200, _C9 == 725760, _C1*x^19/_C2 + _C3*x^17/_C4 + _C5*x^15/_C6 + 5461*x^13/_C7 + 691*x^11/_C8 + 31*x^9/_C9 + 17*x^7/40320 + x^5/240 + x^3/24 + x/2]",
        ),
        (
            "sin(x)/(cos(x)+1) -> series, x, 20, decomp, power, 1",
            "[_P1 == 19, _P2 == 17, _P3 == 15, _P4 == 13, _P5 == 11, _P6 == 9, _P7 == 7, _P8 == 5, _P9 == 3, 221930581*x^_P1/486580401635328000 + 3202291*x^_P2/711374856192000 + 929569*x^_P3/20922789888000 + 5461*x^_P4/12454041600 + 691*x^_P5/159667200 + 31*x^_P6/725760 + 17*x^_P7/40320 + x^_P8/240 + x^_P9/24 + x/2]",
        ),
        (
            "sin(x)/(cos(x)+1) -> series, x, 20, decomp, coeff = c, 6",
            "[_c1 == 221930581, _c2 == 486580401635328000, _c3 == 3202291, _c4 == 711374856192000, _c5 == 929569, _c6 == 20922789888000, _c7 == 12454041600, _c8 == 159667200, _c9 == 725760, _c1*x^19/_c2 + _c3*x^17/_c4 + _c5*x^15/_c6 + 5461*x^13/_c7 + 691*x^11/_c8 + 31*x^9/_c9 + 17*x^7/40320 + x^5/240 + x^3/24 + x/2]",
        ),
        ("x^2+1 -> decomp", "x^2 + 1"),
        (
            "sqrt(a+b)*sin(a+b)+1/(sqrt(a+b)+1) -> decomp",
            "[_F1 == b + a, _F2 == sqrt(b + a), _F2*sin(_F1) + 1/(_F2 + 1)]",
        ),
        (
            "sqrt(a+b)*sin(a+b)+1/(sqrt(a+b)+1) -> decomp, func = f, max",
            "[_f1 == b + a, _f2 == sqrt(_f1), _f2*sin(_f1) + 1/(_f2 + 1)]",
        ),
        (
            "sqrt(a+b)*sin(a+b)+1/(sqrt(a+b)+1) -> decomp, expr",
            "_F2*sin(_F1) + 1/(_F2 + 1)",
        ),
        (
            "5.1*10^4/((s^3+5.2)*(s^4-4.2*s^3+5*s+1)) -> parfrac -> float, 6 -> decomp",
            "[_C1 == 9378.29, _C2 == -0.171214, _C3 == -18.8336, _C4 == -2150.8, _C5 == 2232.92, _C6 == 0.171214, _C7 == 19.5527, (_C1 + _C2*s^3 + _C3*s^2 + _C4*s)/(s^4 - 4.2*s^3 + 5*s + 1) + (_C5 + _C6*s^2 + _C7*s)/(s^3 + 5.2)]",
        ),
    ]);
}

#[test]
fn small_corrections() {
    check(&[
        ("(-x)^2 ->", "x^2"),
        ("x^2+3*x+5 -> coeffs, x, degree", "[5, 0; 3, 1; 1, 2]"),
        ("atan2(x, y) -> float", "atan2(x, y)"),
        ("(2*x)^2 ->", "4*x^2"),
        ("sign(-t) -> simplify", "-sign(t)"),
    ]);
}

#[test]
fn mistakes_are_explained() {
    for (source, message) in [
        (
            "sin(x) == 0 -> solve, x, fully -> using, _k = 3",
            "the result does not contain _k",
        ),
        (
            "x -> assume, x > 3, x < 2",
            "assumption conflict for x: no number is in the assumed range",
        ),
        ("x^2 -> cauchy", "cauchy needs an integral with limits"),
        (
            "t -> fourier, nfact = [1, 2]",
            "nfact must be a single value",
        ),
        (
            "sin(x) -> rewrite",
            "rewrite needs a function: exp, ln, log, sin, cos, tan, cot,",
        ),
        (
            "x^2 -> simplify, coeff",
            "coeff belongs to decomp, not to simplify",
        ),
        (
            "x^2 -> solve, nfact = 1",
            "nfact belongs to fourier and invfourier, not to solve",
        ),
        (
            "x^2+3 -> decomp -> parts",
            "decomp found nothing to replace",
        ),
        (
            "x^2 -> rewrite, foo",
            "rewrite does not know foo; use exp, ln, log, sin, cos, tan,",
        ),
        (
            "1/(x^2+a) -> fourier, x",
            "unsupported operation 'fourier': expression is outside the",
        ),
    ] {
        let error = try_worksheet(&[source]).unwrap_err();
        assert!(error.contains(message), "{source}: {error}");
    }
}

#[test]
fn a_setting_may_stand_on_a_line_of_its_own() {
    use mathcrab_core::{Expr, SymbolicKeyword};
    let Ok(Statement::SymbolicEval { expr, .. }) = parse_statement("Δ(t) ->") else {
        panic!("a symbolic statement");
    };
    let keywords =
        [("fourier", vec![]), ("nfact", vec![Expr::Number(2.0)])].map(|(name, arguments)| {
            SymbolicKeyword {
                name: name.to_owned(),
                arguments,
            }
        });
    let result = evaluate_symbolic(&expr, &keywords, &SymbolicSeeds::default()).unwrap();
    assert_eq!(result.worksheet_text(), "2");
}

#[test]
fn replaced_parts_can_be_put_back() {
    let lines = [
        "parts := sin(x)/(cos(x)+1) -> series, x, 8, decomp, coeff, parts",
        "short := sin(x)/(cos(x)+1) -> series, x, 8, decomp, coeff, expr",
        "short -> substitute, parts",
    ];
    assert_eq!(
        try_worksheet(&lines).unwrap(),
        "17*x^7/40320 + x^5/240 + x^3/24 + x/2"
    );
}
