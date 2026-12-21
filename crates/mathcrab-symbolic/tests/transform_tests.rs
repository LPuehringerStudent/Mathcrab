//! WP-30 rewrite, continued-fraction and integral-transform tests.

mod common;

use common::{
    Complex, assert_canonical, assert_complex_close, eval_at, eval_complex, parse, render,
};
use mathcrab_symbolic::{
    AtomicCancel, NoCancel, RewriteTarget, Symbol, SymbolicContext, SymbolicError, SymbolicExpr,
    TransformKind, evaluate_f64, parse_command, render_command,
};

fn x() -> Symbol {
    Symbol::new("x")
}

fn rewrite(input: &str, target: &str) -> SymbolicExpr {
    let context = SymbolicContext::default();
    context
        .rewrite(
            &parse(input),
            RewriteTarget::from_name(target).expect("valid target"),
            &NoCancel,
        )
        .unwrap_or_else(|error| panic!("rewrite {input} -> {target}: {error}"))
}

#[test]
fn rewrite_function_targets_are_numerically_equivalent() {
    let exponential_cases = [
        "sin(x)", "cos(x)", "tan(x)", "cot(x)", "sec(x)", "csc(x)", "sinh(x)", "cosh(x)", "tanh(x)",
    ];
    for input in exponential_cases {
        let original = parse(input);
        let rewritten = rewrite(input, "exp");
        for sample in [-0.6, 0.25, 0.7] {
            let expected = eval_complex(&original, "x", sample);
            let actual = eval_complex(&rewritten, "x", sample);
            assert_complex_close(actual, expected, 1.0e-9);
        }
    }
    for input in ["asin(x)", "acos(x)", "atan(x)", "asinh(x)", "atanh(x)"] {
        let original = parse(input);
        let rewritten = rewrite(input, "ln");
        for sample in [-0.4, 0.1, 0.35] {
            let expected = eval_complex(&original, "x", sample);
            let actual = eval_complex(&rewritten, "x", sample);
            assert_complex_close(actual, expected, 1.0e-9);
        }
    }
    let acosh_original = parse("acosh(x)");
    let acosh_rewritten = rewrite("acosh(x)", "ln");
    for sample in [1.3, 2.0, 3.5] {
        let expected = eval_complex(&acosh_original, "x", sample);
        let actual = eval_complex(&acosh_rewritten, "x", sample);
        assert_complex_close(actual, expected, 1.0e-9);
    }
    for target in ["sin", "cos", "tan"] {
        for input in ["sin(x)", "cos(x)", "tan(x)", "cot(x)", "sec(x)", "csc(x)"] {
            let original = parse(input);
            let rewritten = rewrite(input, target);
            for sample in [0.2, 0.55, 1.1] {
                let expected = eval_complex(&original, "x", sample);
                let actual = eval_complex(&rewritten, "x", sample);
                assert_complex_close(actual, expected, 1.0e-8);
            }
        }
    }
    for (target, inputs) in [
        ("sinh", ["sinh(x)", "cosh(x)", "tanh(x)", "exp(x)"]),
        ("cosh", ["sinh(x)", "cosh(x)", "tanh(x)", "exp(x)"]),
        ("tanh", ["sinh(x)", "cosh(x)", "tanh(x)", "exp(x)"]),
    ] {
        for input in inputs {
            let original = parse(input);
            let rewritten = rewrite(input, target);
            for sample in [-0.5, 0.2, 0.6] {
                let expected = eval_complex(&original, "x", sample);
                let actual = eval_complex(&rewritten, "x", sample);
                assert_complex_close(actual, expected, 1.0e-8);
            }
        }
    }
    assert_eq!(rewrite("sin(x)", "sin"), parse("sin(x)"));
    assert_eq!(rewrite("x^2 + 1", "exp"), parse("x^2 + 1"));
}

#[test]
fn rewrite_rectangular_and_polar_forms() {
    let rectangular = rewrite("exp(i*x)", "rectangular");
    for sample in [-0.7, 0.3, 1.2] {
        let expected = eval_complex(&parse("exp(i*x)"), "x", sample);
        let actual = eval_complex(&rectangular, "x", sample);
        assert_complex_close(actual, expected, 1.0e-10);
    }
    let polar = rewrite("3 + 4*i", "polar");
    let value = eval_complex(&polar, "x", 0.0);
    assert_complex_close(value, Complex::new(3.0, 4.0), 1.0e-10);
    let polar_symbolic = rewrite("x + i*y", "polar");
    let context = SymbolicContext::default();
    let substituted = context
        .substitute(
            &polar_symbolic,
            &[
                (
                    SymbolicExpr::symbol("x"),
                    SymbolicExpr::approx(1.0).unwrap(),
                ),
                (
                    SymbolicExpr::symbol("y"),
                    SymbolicExpr::approx(2.0).unwrap(),
                ),
            ],
            &NoCancel,
        )
        .unwrap();
    let value = eval_complex(&substituted, "unused", 0.0);
    assert_complex_close(value, Complex::new(1.0, 2.0), 1.0e-10);
    assert_eq!(render(&rewrite("-3", "polar")), "3*exp(pi*i)",);
    let context = SymbolicContext::default();
    let result = context.rewrite(&parse("sin(i*x)"), RewriteTarget::Polar, &NoCancel);
    assert!(matches!(
        result,
        Err(SymbolicError::Unsupported {
            operation: "rewrite",
            ..
        })
    ));
    assert!(parse_command("rewrite(sin(x), bogus)").is_err());
}

#[test]
fn continued_fraction_functions_and_rationals() {
    let context = SymbolicContext::default();
    let expression = parse("x^2/(x + 1)");
    let result = context
        .continued_fraction(&expression, Some(&x()), None, &NoCancel)
        .unwrap();
    for sample in [-2.3, -0.4, 0.8, 3.1] {
        let original = eval_at(&expression, "x", sample);
        let approximated = eval_at(&result, "x", sample);
        assert!((original - approximated).abs() < 1.0e-10);
    }
    let another = parse("(x^2 + 1)/(x + 1)");
    let continued = context
        .continued_fraction(&another, Some(&x()), None, &NoCancel)
        .unwrap();
    for sample in [-2.5, 0.7, 2.2] {
        let original = eval_at(&another, "x", sample);
        let approximated = eval_at(&continued, "x", sample);
        assert!((original - approximated).abs() < 1.0e-10);
    }
    let rational = context
        .continued_fraction(&parse("47/23"), None, None, &NoCancel)
        .unwrap();
    let value = evaluate_f64(&rational).unwrap();
    assert!((value - 47.0 / 23.0).abs() < 1.0e-12);
    assert!(matches!(
        context.continued_fraction(&parse("x^2/(x+1)"), Some(&x()), Some(1), &NoCancel),
        Err(SymbolicError::Unsupported {
            operation: "confrac",
            ..
        })
    ));
    assert!(matches!(
        context.continued_fraction(&parse("sin(x)"), Some(&x()), None, &NoCancel),
        Err(SymbolicError::Unsupported {
            operation: "confrac",
            ..
        })
    ));
    assert!(matches!(
        context.continued_fraction(&parse("x + y"), None, None, &NoCancel),
        Err(SymbolicError::Unsupported {
            operation: "confrac",
            ..
        })
    ));
    assert!(matches!(
        context.continued_fraction(&parse("1/x"), Some(&x()), Some(0), &NoCancel),
        Err(SymbolicError::InvalidInput { .. })
    ));
    let cancel = AtomicCancel::new();
    cancel.cancel();
    assert_eq!(
        context.continued_fraction(&expression, Some(&x()), None, &cancel),
        Err(SymbolicError::Cancelled)
    );
}

fn transform(input: &str, kind: TransformKind, source: &str, target: &str) -> SymbolicExpr {
    let context = SymbolicContext::default();
    context
        .transform(
            &parse(input),
            kind,
            &Symbol::new(source),
            &Symbol::new(target),
            &NoCancel,
        )
        .unwrap_or_else(|error| panic!("transform {kind:?} {input}: {error}"))
}

#[test]
fn laplace_table_linearity_shift_and_derivative_properties() {
    let t = Symbol::new("t");
    let s = Symbol::new("s");
    let laplace = |input: &str| transform(input, TransformKind::Laplace, "t", "s");
    assert_canonical(&laplace("1"), "s^(-1)");
    assert_canonical(&laplace("t"), "s^(-2)");
    assert_canonical(&laplace("t^2"), "2*s^(-3)");
    assert_canonical(&laplace("3*t^2 + 2*t + 1"), "6*s^(-3) + 2*s^(-2) + s^(-1)");
    assert_canonical(&laplace("exp(2*t)"), "(s - 2)^(-1)");
    assert_canonical(&laplace("sin(3*t)"), "3*(s^2 + 9)^(-1)");
    assert_canonical(&laplace("cos(2*t)"), "s*(s^2 + 4)^(-1)");
    assert_canonical(&laplace("sinh(2*t)"), "2*(s^2 - 4)^(-1)");
    assert_canonical(&laplace("cosh(2*t)"), "s*(s^2 - 4)^(-1)");
    assert_canonical(&laplace("sqrt(t)"), "sqrt(pi)*(2*s^(3/2))^(-1)");
    assert_canonical(&laplace("exp(-2*t)*t^2"), "2*(s + 2)^(-3)");
    assert_canonical(&laplace("t*sin(t)"), "2*s*(s^2 + 1)^(-2)");
    let shifted_sine = laplace("sin(2*t + 1)");
    let expected = parse("(2*cos(1) + s*sin(1))/(s^2 + 4)");
    for sample in [0.5, 1.5, 3.0] {
        let actual_value = eval_at(&shifted_sine, "s", sample);
        let expected_value = eval_at(&expected, "s", sample);
        assert!((actual_value - expected_value).abs() < 1.0e-10);
    }
    for (input, expected_at_three) in [
        ("t^2", 2.0 / 27.0),
        ("exp(2*t)", 1.0),
        ("sin(3*t)", 3.0 / 18.0),
        ("exp(-t)*cos(t)", 4.0 / 17.0),
    ] {
        let result = laplace(input);
        let value = eval_at(&result, "s", 3.0);
        assert!(
            (value - expected_at_three).abs() < 1.0e-10,
            "laplace {input} at s=3 = {value}, expected {expected_at_three}"
        );
    }
    let context = SymbolicContext::default();
    for input in ["ln(t)", "tan(t)", "f(t)", "t^(-1)"] {
        let result = context.transform(&parse(input), TransformKind::Laplace, &t, &s, &NoCancel);
        assert!(
            matches!(
                result,
                Err(SymbolicError::Unsupported {
                    operation: "laplace",
                    ..
                })
            ),
            "expected Unsupported for laplace {input}, got {result:?}"
        );
    }
    assert!(matches!(
        context.transform(&parse("t"), TransformKind::Laplace, &t, &t, &NoCancel),
        Err(SymbolicError::InvalidInput { .. })
    ));
}

#[test]
fn inverse_laplace_table_and_quadratic_denominators() {
    let inv = |input: &str| transform(input, TransformKind::InverseLaplace, "s", "t");
    assert_canonical(&inv("1/(s - 2)"), "exp(2*t)");
    assert_canonical(&inv("s/(s^2 + 1)"), "cos(t)");
    assert_canonical(&inv("1/s^2"), "t");
    assert_canonical(&inv("1/(s - 1)^2"), "t*exp(t)");
    assert_canonical(&inv("1/(s^2 + 2*s + 5)"), "1/2*sin(2*t)*exp(-t)");
    assert_canonical(&inv("(s + 1)/(s^2 + 2*s + 5)"), "cos(2*t)*exp(-t)");
    assert_canonical(&inv("1/(s^2 - 4)"), "1/2*sinh(2*t)");
    let combined = inv("1/(s - 1) + 1/(s + 1)");
    for sample in [0.3, 0.9, 1.5] {
        let expected = eval_at(&parse("exp(t) + exp(-t)"), "t", sample);
        let actual = eval_at(&combined, "t", sample);
        assert!((actual - expected).abs() < 1.0e-10);
    }
    let context = SymbolicContext::default();
    assert!(matches!(
        context.transform(
            &parse("1"),
            TransformKind::InverseLaplace,
            &Symbol::new("s"),
            &Symbol::new("t"),
            &NoCancel,
        ),
        Err(SymbolicError::Unsupported {
            operation: "invlaplace",
            ..
        })
    ));
    assert!(matches!(
        context.transform(
            &parse("(s^3)/(s^2 + 1)"),
            TransformKind::InverseLaplace,
            &Symbol::new("s"),
            &Symbol::new("t"),
            &NoCancel,
        ),
        Err(SymbolicError::Unsupported {
            operation: "invlaplace",
            ..
        })
    ));
}

#[test]
fn fourier_and_inverse_fourier_table_and_symmetry() {
    let fourier = |input: &str| transform(input, TransformKind::Fourier, "t", "w");
    let inverse = |input: &str| transform(input, TransformKind::InverseFourier, "w", "t");
    let gaussian = fourier("3*exp(-t^2)");
    for sample in [-1.2_f64, 0.0, 0.8] {
        let expected = 3.0 * std::f64::consts::PI.sqrt() * (-sample * sample / 4.0).exp();
        let actual = eval_at(&gaussian, "w", sample);
        assert!((actual - expected).abs() < 1.0e-10);
    }
    let exponential = fourier("exp(-2*abs(t))");
    for sample in [-1.5_f64, 0.0, 2.0] {
        let expected = 4.0 / (4.0 + sample * sample);
        let actual = eval_at(&exponential, "w", sample);
        assert!((actual - expected).abs() < 1.0e-10);
    }
    let lorentzian = fourier("1/(t^2 + 4)");
    for sample in [-1.0_f64, 0.0, 1.5] {
        let expected = std::f64::consts::FRAC_PI_2 * (-2.0 * sample.abs()).exp();
        let actual = eval_at(&lorentzian, "w", sample);
        assert!((actual - expected).abs() < 1.0e-10);
    }
    let linearity = fourier("2*exp(-t^2) + 1/(t^2 + 1)");
    let expected_linear = parse("2*sqrt(pi)*exp(-w^2/4) + pi*exp(-abs(w))");
    for sample in [0.0, 0.7, 2.0] {
        let actual = eval_at(&linearity, "w", sample);
        let expected = eval_at(&expected_linear, "w", sample);
        assert!((actual - expected).abs() < 1.0e-10);
    }
    let inverse_gaussian = inverse("exp(-w^2)");
    for sample in [-1.0_f64, 0.0, 0.6] {
        let expected = (-sample * sample / 4.0).exp() / (4.0 * std::f64::consts::PI).sqrt();
        let actual = eval_at(&inverse_gaussian, "t", sample);
        assert!((actual - expected).abs() < 1.0e-10);
    }
    let inverse_lorentzian = inverse("2/(4 + w^2)");
    for sample in [-1.0_f64, 0.0, 1.5] {
        let expected = 0.5 * (-2.0 * sample.abs()).exp();
        let actual = eval_at(&inverse_lorentzian, "t", sample);
        assert!((actual - expected).abs() < 1.0e-10);
    }
    assert_canonical(&inverse("sqrt(pi)*exp(-w^2/4)"), "exp(-t^2)");
    let context = SymbolicContext::default();
    for input in ["1", "exp(t^2)", "t", "cos(t)"] {
        let result = context.transform(
            &parse(input),
            TransformKind::Fourier,
            &Symbol::new("t"),
            &Symbol::new("w"),
            &NoCancel,
        );
        assert!(
            matches!(
                result,
                Err(SymbolicError::Unsupported {
                    operation: "fourier",
                    ..
                })
            ),
            "expected Unsupported for fourier {input}, got {result:?}"
        );
    }
    assert!(matches!(
        context.transform(
            &parse("1"),
            TransformKind::InverseFourier,
            &Symbol::new("w"),
            &Symbol::new("t"),
            &NoCancel,
        ),
        Err(SymbolicError::Unsupported {
            operation: "invfourier",
            ..
        })
    ));
}

#[test]
fn z_transform_and_inverse_z_table_properties() {
    let ztrans = |input: &str| transform(input, TransformKind::Z, "n", "z");
    let invz = |input: &str| transform(input, TransformKind::InverseZ, "z", "n");
    assert_canonical(&ztrans("1"), "z*(z - 1)^(-1)");
    assert_canonical(&ztrans("2^n"), "z*(z - 2)^(-1)");
    assert_canonical(&ztrans("n^2"), "z*(z + 1)*(z - 1)^(-3)");
    assert_canonical(&ztrans("exp(2*n)"), "z*(z - exp(2))^(-1)");
    assert_canonical(&ztrans("sin(pi/2*n)"), "z*(z^2 + 1)^(-1)");
    assert_canonical(&ztrans("cos(pi/2*n)"), "z^2*(z^2 + 1)^(-1)");
    // Numeric cross-check against direct definition sums at z = 5 and z = 4.
    type ZSample = (&'static str, fn(f64) -> f64, f64);
    let samples: [ZSample; 5] = [
        ("1", |_| 1.0, 4.0),
        ("n^2", |n| n * n, 4.0),
        ("2^n", |n| 2.0_f64.powf(n), 5.0),
        ("n*2^n", |n| n * 2.0_f64.powf(n), 5.0),
        (
            "sin(pi/2*n)",
            |n| (std::f64::consts::FRAC_PI_2 * n).sin(),
            4.0,
        ),
    ];
    for (input, sequence, sample_z) in samples {
        let transformed = ztrans(input);
        let actual = eval_at(&transformed, "z", sample_z);
        let mut expected = 0.0;
        let mut weight = 1.0;
        for n in 0..80u32 {
            expected += sequence(f64::from(n)) * weight;
            weight /= sample_z;
        }
        assert!(
            (actual - expected).abs() < 1.0e-7,
            "ztransform {input} at z={sample_z}: {actual} vs {expected}"
        );
    }
    assert_canonical(&invz("z/(z - 2)"), "2^n");
    assert_canonical(&invz("z/(z - 1)^2"), "n");
    let cube = invz("z/(z - 3)^3");
    for n in [2u32, 3, 4, 5] {
        let expected = ((n as f64) * (n as f64 - 1.0) / 2.0) * 3.0_f64.powi(n as i32 - 2);
        let actual = eval_at(&cube, "n", f64::from(n));
        assert!((actual - expected).abs() < 1.0e-9);
    }
    let linear = invz("z/(z - 2) + z/(z - 1)^2");
    for n in [1u32, 2, 3] {
        let expected = 2.0_f64.powi(n as i32) + n as f64;
        let actual = eval_at(&linear, "n", f64::from(n));
        assert!((actual - expected).abs() < 1.0e-9);
    }
    let context = SymbolicContext::default();
    for input in ["1/n", "tan(n)", "f(n)"] {
        let result = context.transform(
            &parse(input),
            TransformKind::Z,
            &Symbol::new("n"),
            &Symbol::new("z"),
            &NoCancel,
        );
        assert!(
            matches!(
                result,
                Err(SymbolicError::Unsupported {
                    operation: "ztrans",
                    ..
                })
            ),
            "expected Unsupported for ztrans {input}, got {result:?}"
        );
    }
    assert!(matches!(
        context.transform(
            &parse("1/(z^2 + 1)"),
            TransformKind::InverseZ,
            &Symbol::new("z"),
            &Symbol::new("n"),
            &NoCancel,
        ),
        Err(SymbolicError::Unsupported {
            operation: "invztrans",
            ..
        })
    ));
}

#[test]
fn transform_commands_and_cancellation() {
    let context = SymbolicContext::default();
    let cancel = AtomicCancel::new();
    cancel.cancel();
    assert_eq!(
        context.transform(
            &parse("t^2"),
            TransformKind::Laplace,
            &Symbol::new("t"),
            &Symbol::new("s"),
            &cancel,
        ),
        Err(SymbolicError::Cancelled)
    );
    let mut context = SymbolicContext::default();
    for command in [
        "laplace(t^2, t, s)",
        "invlaplace(1/(s - 2), s, t)",
        "fourier(exp(-t^2), t, w)",
        "invfourier(exp(-w^2), w, t)",
        "ztrans(n^2, n, z)",
        "invztrans(z/(z - 2), z, n)",
    ] {
        let parsed = parse_command(command).unwrap();
        let rendered = render_command(&parsed);
        let reparsed = parse_command(&rendered).unwrap();
        assert_eq!(parsed, reparsed, "round-trip {command} -> {rendered}");
        let result = context.execute(&parsed, &NoCancel).unwrap();
        assert!(result.as_expr().is_some(), "result for {command}");
    }
}
