//! Equations above degree three, rational and trigonometric integrals,
//! assumptions, and transforms with step and impulse functions. Results are
//! checked against their definition rather than against a fixed spelling.

mod common;

use common::{Complex, eval_at, eval_complex, parse};
use mathcrab_symbolic::{
    CommandResult, LimitResult, NoCancel, SolveResult, SymbolicContext, SymbolicError,
    SymbolicExpr, parse_command,
};

fn run_with(input: &str, assumptions: &[&str]) -> Result<CommandResult, SymbolicError> {
    let command = parse_command(input).unwrap_or_else(|error| panic!("parse {input}: {error}"));
    let mut context = SymbolicContext::default();
    for assumption in assumptions {
        context.assume_str(assumption).unwrap();
    }
    context.execute(&command, &NoCancel)
}

fn value_with(input: &str, assumptions: &[&str]) -> SymbolicExpr {
    let result = run_with(input, assumptions).unwrap_or_else(|error| panic!("{input}: {error}"));
    let expr = match &result {
        CommandResult::Limit(LimitResult::Finite(value)) => value,
        other => other
            .as_expr()
            .unwrap_or_else(|| panic!("{input}: {other:?}")),
    };
    expr.clone()
}

fn value(input: &str) -> SymbolicExpr {
    value_with(input, &[])
}

/// Both sides in the form the worksheet shows.
fn assert_same(actual: &SymbolicExpr, expected: &str) {
    let present = |expr: &SymbolicExpr| {
        SymbolicContext::default()
            .present(expr, &NoCancel)
            .unwrap()
            .to_string()
    };
    assert_eq!(present(actual), present(&parse(expected)));
}

fn roots(input: &str) -> Vec<SymbolicExpr> {
    match run_with(input, &[]) {
        Ok(CommandResult::Solved(SolveResult::Solutions { roots, .. })) => {
            roots.into_iter().map(|root| root.value).collect()
        }
        other => panic!("{input}: {other:?}"),
    }
}

fn substitute(expr: &SymbolicExpr, values: &[(&str, &str)]) -> SymbolicExpr {
    let pairs: Vec<_> = values
        .iter()
        .map(|(name, value)| (SymbolicExpr::symbol(name), parse(value)))
        .collect();
    SymbolicContext::default()
        .substitute(expr, &pairs, &NoCancel)
        .unwrap()
}

/// All roots satisfy the polynomial, differ, and there are `degree` of them.
fn assert_roots(found: &[SymbolicExpr], coefficients: &[f64]) {
    let degree = coefficients.len() - 1;
    assert_eq!(found.len(), degree, "{coefficients:?}");
    let points: Vec<Complex> = found
        .iter()
        .map(|root| eval_complex(root, "unused", 0.0))
        .collect();
    for (index, point) in points.iter().enumerate() {
        let left = coefficients
            .iter()
            .rev()
            .fold(Complex::new(0.0, 0.0), |sum, c| {
                sum.mul(*point).add(Complex::new(*c, 0.0))
            });
        assert!(left.abs() < 1.0e-9, "{} leaves {left:?}", found[index]);
        for other in &points[..index] {
            assert!(
                point.sub(*other).abs() > 1.0e-6,
                "repeated {}",
                found[index]
            );
        }
    }
}

fn simpson(f: impl Fn(f64) -> f64, from: f64, to: f64) -> f64 {
    let steps = 4_000;
    let h = (to - from) / f64::from(steps);
    let inner: f64 = (1..steps)
        .map(|k| f(from + h * f64::from(k)) * if k % 2 == 0 { 2.0 } else { 4.0 })
        .sum();
    (f(from) + inner + f(to)) * h / 3.0
}

#[test]
fn polynomials_of_any_degree_have_all_their_roots() {
    for (polynomial, coefficients) in [
        ("x^4 + 1", &[1.0, 0.0, 0.0, 0.0, 1.0][..]),
        ("x^4 - 10*x^2 + 1", &[1.0, 0.0, -10.0, 0.0, 1.0]),
        ("x^4 + x + 1", &[1.0, 1.0, 0.0, 0.0, 1.0]),
        ("x^4 - x - 1", &[-1.0, -1.0, 0.0, 0.0, 1.0]),
        ("x^4 + 2*x^3 + 3*x^2 + 4*x + 6", &[6.0, 4.0, 3.0, 2.0, 1.0]),
        ("x^4 - 4*x^3 + x + 1", &[1.0, 1.0, 0.0, -4.0, 1.0]),
        ("x^5 - x - 1", &[-1.0, -1.0, 0.0, 0.0, 0.0, 1.0]),
        ("x^5 - 2", &[-2.0, 0.0, 0.0, 0.0, 0.0, 1.0]),
        ("x^6 + x^3 + 3", &[3.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0]),
        (
            "x^6 + 3*x^5 + 2*x^4 + x^3 + 5*x^2 + 7*x + 11",
            &[11.0, 7.0, 5.0, 1.0, 2.0, 3.0, 1.0],
        ),
    ] {
        assert_roots(&roots(&format!("solve({polynomial} = 0, x)")), coefficients);
    }
    assert_eq!(roots("solve(x^7 - 3*x + 1 = 0, x, real)").len(), 3);
    // Quartics stay exact.
    let exact = roots("solve(x^4 + x + 1 = 0, x)");
    assert!(
        exact
            .iter()
            .all(|root| !root.to_string().contains("approx"))
    );
}

#[test]
fn symbolic_coefficients_give_general_formulas() {
    let cubic: Vec<_> = roots("solve(x^3 + a*x + b = 0, x)")
        .iter()
        .map(|root| substitute(root, &[("a", "2"), ("b", "5")]))
        .collect();
    assert_roots(&cubic, &[5.0, 2.0, 0.0, 1.0]);
    let quartic: Vec<_> = roots("solve(a*x^4 + b*x^3 + c*x^2 + d*x + k = 0, x)")
        .iter()
        .map(|root| {
            substitute(
                root,
                &[("a", "2"), ("b", "1"), ("c", "3"), ("d", "4"), ("k", "7")],
            )
        })
        .collect();
    assert_roots(&quartic, &[7.0, 4.0, 3.0, 1.0, 2.0]);
}

#[test]
fn factors_split_completely_over_the_rationals() {
    for (input, factors) in [
        ("x^4 + 4", 2),
        ("x^8 + x^4 + 1", 3),
        ("x^10 - 1", 4),
        ("(x^3 + x + 1)*(x^3 + 2*x + 5)", 2),
        ("x^4 + 1", 0),
    ] {
        let factored = value(&format!("factor({input})"));
        let found = match &factored {
            SymbolicExpr::Mul(children) => children.len(),
            _ => 0,
        };
        assert_eq!(found, factors, "{factored}");
        for at in [-1.3, 0.4, 2.1] {
            let (left, right) = (eval_at(&factored, "x", at), eval_at(&parse(input), "x", at));
            assert!((left - right).abs() < 1.0e-8 * right.abs().max(1.0));
        }
    }
}

#[test]
fn antiderivatives_differentiate_back() {
    for integrand in [
        "1/(x^4 + 1)",
        "x^2/(x^4 + 1)",
        "1/(x^4 + 4)",
        "1/(x^4 + x + 1)",
        "(x^3 + 2*x)/(x^4 - 10*x^2 + 1)",
        "1/(x^3 - 2)",
        "1/(x^4 + 1)^2",
        "1/(x^5 + x + 3)",
        "(5*x^4 + 1)/(x^5 + x + 3)",
        "(5*x^4 + 3)/(x^5 + x + 3)",
        "1/(2 + cos(x))",
        "1/(5 + 3*sin(2*x))",
        "1/(1 + sin(x) + cos(x))",
        "cos(x)/(3 + 2*cos(x))",
    ] {
        let primitive = value(&format!("integrate({integrand}, x)"));
        for at in [0.2, 0.9, 1.4] {
            let h = 1.0e-4;
            let slope =
                (eval_at(&primitive, "x", at + h) - eval_at(&primitive, "x", at - h)) / (2.0 * h);
            let expected = eval_at(&parse(integrand), "x", at);
            assert!(
                (slope - expected).abs() < 1.0e-6,
                "{integrand} at {at}: {slope} vs {expected} from {primitive}"
            );
        }
    }
    assert_same(
        &value("integrate((5*x^4 + 1)/(x^5 + x + 3), x)"),
        "ln(abs(x^5 + x + 3))",
    );
}

#[test]
fn definite_integrals_match_quadrature() {
    for (integrand, from, to) in [
        ("1/(x^4 + 1)", "0", "1"),
        ("1/(x^4 + x + 1)", "0", "1"),
        ("1/(x^3 - 3*x + 1)", "2", "3"),
        ("1/(x^5 + 1)", "0", "1"),
        ("1/(x^5 + x + 3)", "0", "1"),
        ("1/(2 + cos(x))", "0", "2*pi"),
        // The half-angle tangent has several poles inside.
        ("1/(2 + cos(x))", "-10", "10"),
        ("1/(2 + cos(x))", "10", "-10"),
        ("1/(3 + sin(x))", "-pi", "pi"),
        ("1/(2 + cos(x))^2", "0", "pi"),
        ("cos(x)/(3 + 2*cos(x))", "0", "2*pi"),
    ] {
        let input = format!("integrate({integrand}, x, {from}, {to})");
        let exact = eval_at(&value(&input), "x", 0.0);
        let bound = |text: &str| eval_at(&parse(text), "x", 0.0);
        let f = parse(integrand);
        let expected = simpson(|x| eval_at(&f, "x", x), bound(from), bound(to));
        assert!(
            (exact - expected).abs() < 1.0e-7,
            "{input}: {exact} vs {expected}"
        );
    }
    for (input, expected) in [
        ("integrate(1/(x^4 + 1), x, 0, infinity)", "pi*sqrt(2)/4"),
        (
            "integrate(1/(x^4 + 1)^2, x, 0, infinity)",
            "3*pi*sqrt(2)/16",
        ),
        ("integrate(1/(x^6 + 1), x, 0, infinity)", "pi/3"),
    ] {
        assert_same(&value(input), expected);
    }
}

#[test]
fn signs_come_from_assumptions() {
    let limit = |input: &str, assumption: &str| match run_with(input, &[assumption]) {
        Ok(CommandResult::Limit(result)) => result,
        other => panic!("{input}: {other:?}"),
    };
    let growth = "limit(exp(a*x), x, infinity)";
    assert_eq!(limit(growth, "a > 0"), LimitResult::PositiveInfinity);
    assert_eq!(limit(growth, "a < 0"), LimitResult::Finite(parse("0")));
    assert_eq!(
        limit("limit(a*x^2 + x, x, infinity)", "a < 0"),
        LimitResult::NegativeInfinity
    );
    assert_eq!(
        limit("limit(a/x, x, 0, right)", "a > 0"),
        LimitResult::PositiveInfinity
    );
    assert_eq!(
        limit("limit(atan(a*x), x, infinity)", "a < 0"),
        LimitResult::Finite(parse("-pi/2"))
    );
    for (input, expected) in [
        ("integrate(exp(-a*x), x, 0, infinity)", "1/a"),
        ("integrate(x^2*exp(-a*x), x, 0, infinity)", "2/a^3"),
        ("integrate(1/(x^2 + a^2), x, 0, infinity)", "pi/(2*a)"),
    ] {
        assert_same(&value_with(input, &["a > 0"]), expected);
    }
    // Without the assumption the message says what to state.
    for input in [growth, "integrate(exp(-a*x), x, 0, infinity)"] {
        let error = run_with(input, &[]).unwrap_err().to_string();
        assert!(error.contains("assume"), "{input}: {error}");
    }
}

#[test]
fn steps_and_impulses_in_calculus() {
    for (input, expected) in [
        ("integrate(Δ(t-3)*t^2, t, -infinity, infinity)", "9"),
        ("integrate(Δ(2*t-6)*t^2, t, 0, 10)", "9/2"),
        ("integrate(Δ(1, t-2)*t^3, t, -infinity, infinity)", "-12"),
        ("integrate(Δ(t-3)*t^2, t, 4, 10)", "0"),
        ("integrate(Φ(t-1)*exp(-t), t, 0, infinity)", "exp(-1)"),
        ("integrate(Φ(t-1)*Φ(3-t)*t, t, 0, 5)", "4"),
        ("diff(Φ(t), t)", "Δ(t)"),
        ("diff(Δ(t), t, 2)", "Δ(2, t)"),
        ("limit(Φ(x-1), x, 1, left)", "0"),
        ("limit(Φ(x-1), x, 1, right)", "1"),
    ] {
        assert_same(&value(input), expected);
    }
}

#[test]
fn laplace_transforms_of_steps_match_their_integral() {
    for signal in [
        "Φ(t-2)",
        "t^2*Φ(t-2)",
        "Φ(t-1)-Φ(t-2)",
        "(t-1)*Φ(t-1)*exp(-t)",
        "sin(t)*Φ(t-pi)",
        "Φ(3-t)",
        "Φ(t-1)*Φ(3-t)",
    ] {
        let image = value(&format!("laplace({signal}, t, s)"));
        let f = parse(signal);
        for s in [1.0, 2.5] {
            // The pieces are integrated separately because of the jumps.
            let edges = [0.0, 1.0, 2.0, 3.0, std::f64::consts::PI, 45.0];
            let expected: f64 = edges
                .windows(2)
                .map(|edge| {
                    simpson(
                        |t| eval_at(&f, "t", t) * (-s * t).exp(),
                        edge[0] + 1.0e-10,
                        edge[1] - 1.0e-10,
                    )
                })
                .sum();
            let actual = eval_at(&image, "s", s);
            assert!(
                (actual - expected).abs() < 1.0e-6,
                "{signal} at {s}: {actual} vs {expected}"
            );
        }
    }
}

#[test]
fn inverse_laplace_transforms_return_to_the_image() {
    for image in [
        "1",
        "s",
        "s/(s+1)",
        "(s^3+2*s+1)/(s^2+1)",
        "exp(-3*s)/s",
        "exp(-2*s)",
        "(1-exp(-s))/s^2",
        "exp(-2*s)*s/(s+1)",
        "1/(s^4+1)",
        "1/(s^4+4)",
        "1/(s^4+s+1)",
        "1/(s^3+s+1)",
    ] {
        let signal = value(&format!("invlaplace({image}, s, t)"));
        let back = value(&format!("laplace({signal}, t, s)"));
        for s in [1.5, 3.0] {
            let (left, right) = (eval_at(&back, "s", s), eval_at(&parse(image), "s", s));
            assert!(
                (left - right).abs() < 1.0e-9,
                "{image} -> {signal} -> {back}: {left} vs {right}"
            );
        }
    }
}

#[test]
fn fourier_transforms_with_steps_and_impulses() {
    for (input, expected) in [
        ("fourier(1, t, w)", "2*pi*Δ(w)"),
        ("fourier(Δ(t), t, w)", "1"),
        ("fourier(Δ(t-a), t, w)", "exp(-i*a*w)"),
        ("fourier(Φ(t), t, w)", "pi*Δ(w) - i/w"),
        ("fourier(Φ(t+1)-Φ(t-1), t, w)", "2*sin(w)/w"),
        ("fourier(exp(-2*t)*Φ(t), t, w)", "1/(2+i*w)"),
        ("fourier(cos(3*t), t, w)", "pi*Δ(w-3) + pi*Δ(w+3)"),
        ("fourier(t^2, t, w)", "-2*pi*Δ(2, w)"),
        ("fourier(sign(t), t, w)", "-2*i/w"),
        ("invfourier(Δ(w), w, t)", "1/(2*pi)"),
        ("invfourier(1, w, t)", "Δ(t)"),
        ("invfourier(1/(2+i*w), w, t)", "exp(-2*t)*Φ(t)"),
        ("invfourier(pi*Δ(w) - i/w, w, t)", "Φ(t)"),
        ("invfourier(2*sin(w)/w, w, t)", "Φ(t+1) - Φ(t-1)"),
    ] {
        assert_same(&value(input), expected);
    }
}

#[test]
fn z_transforms_with_steps_and_impulses() {
    for (input, expected) in [
        ("ztrans(δ(n,0), n, z)", "1"),
        ("ztrans(δ(n,3), n, z)", "z^(-3)"),
        ("invztrans(1, z, n)", "δ(n,0)"),
        ("invztrans(z^(-2), z, n)", "δ(n,2)"),
        ("invztrans(1/(z-2), z, n)", "2^n/2 - δ(n,0)/2"),
    ] {
        assert_same(&value(input), expected);
    }
    for sequence in ["Φ(n-3)", "Φ(n)", "2^n*Φ(n-2)", "n*Φ(n-1/2)", "sin(n+1)"] {
        let image = value(&format!("ztrans({sequence}, n, z)"));
        let term = parse(sequence);
        let expected: f64 = (0..80)
            .map(|n| eval_at(&term, "n", f64::from(n)) * 5.0_f64.powi(-n))
            .sum();
        let actual = eval_at(&image, "z", 5.0);
        assert!(
            (actual - expected).abs() < 1.0e-9,
            "{sequence}: {actual} vs {expected}"
        );
    }
}
