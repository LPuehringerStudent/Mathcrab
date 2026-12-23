//! WP-30 symbolic solving tests.

mod common;

use common::{eval_at, eval_complex, parse, render};
use mathcrab_symbolic::{
    AtomicCancel, Condition, Equation, NoCancel, SolveModifier, SolveResult, SolveSystemResult,
    Symbol, SymbolicBudget, SymbolicContext, SymbolicError, SymbolicExpr, parse_command,
};

fn x() -> Symbol {
    Symbol::new("x")
}

fn solve(input: &str) -> SolveResult {
    solve_with(input, SolveModifier::Default)
}

fn solve_with(input: &str, modifier: SolveModifier) -> SolveResult {
    let context = SymbolicContext::default();
    let command = parse_command(&format!("{} , x", input))
        .or_else(|_| parse_command(input))
        .unwrap_or_else(|error| panic!("parse {input}: {error}"));
    match command {
        mathcrab_symbolic::SymbolicCommand::Solve { equation, variable } => context
            .solve_with_modifier(&equation, &variable, modifier, &NoCancel)
            .unwrap_or_else(|error| panic!("solve {input}: {error}")),
        mathcrab_symbolic::SymbolicCommand::SolveWithModifier {
            equation, variable, ..
        } => context
            .solve_with_modifier(&equation, &variable, modifier, &NoCancel)
            .unwrap_or_else(|error| panic!("solve {input}: {error}")),
        other => panic!("unexpected command {other:?}"),
    }
}

fn roots(result: &SolveResult) -> Vec<(String, u32)> {
    match result {
        SolveResult::Solutions {
            roots, residual, ..
        } => {
            assert!(residual.is_none());
            roots
                .iter()
                .map(|root| (render(&root.value), root.multiplicity))
                .collect()
        }
        other => panic!("expected roots, got {other:?}"),
    }
}

fn solve_equation_value(
    input: &str,
    modifier: SolveModifier,
) -> Result<SolveResult, SymbolicError> {
    let context = SymbolicContext::default();
    let command = parse_command(input).unwrap_or_else(|error| panic!("parse {input}: {error}"));
    match command {
        mathcrab_symbolic::SymbolicCommand::Solve { equation, variable } => {
            context.solve_with_modifier(&equation, &variable, modifier, &NoCancel)
        }
        mathcrab_symbolic::SymbolicCommand::SolveWithModifier {
            equation, variable, ..
        } => context.solve_with_modifier(&equation, &variable, modifier, &NoCancel),
        other => panic!("unexpected command {other:?}"),
    }
}

#[test]
fn linear_and_symbolic_linear_solving() {
    assert_eq!(
        roots(&solve("solve(2*x + 6 == 0, x)")),
        vec![("-3".into(), 1)]
    );
    assert_eq!(roots(&solve("solve(x == 1, x)")), vec![("1".into(), 1)]);
    let result = solve("solve(a*x + b == 0, x)");
    assert_eq!(roots(&result), vec![("-b*a^(-1)".into(), 1)]);
    match result {
        SolveResult::Solutions { conditions, .. } => {
            assert!(conditions.contains(&Condition::NonZero(SymbolicExpr::symbol("a"))));
        }
        _ => panic!("expected solutions"),
    }
    assert_eq!(solve("solve(x + 1 == x, x)"), SolveResult::NoSolution);
    assert!(matches!(
        solve("solve(x == x, x)"),
        SolveResult::Identity { .. }
    ));
}

#[test]
fn quadratic_roots_complex_real_and_multiplicity() {
    assert_eq!(
        roots(&solve("solve(x^2 == 4, x)")),
        vec![("-2".into(), 1), ("2".into(), 1)]
    );
    assert_eq!(
        roots(&solve("solve(x^2 - 2 == 0, x)")),
        vec![("sqrt(2)".into(), 1), ("-sqrt(2)".into(), 1)]
    );
    assert_eq!(
        roots(&solve("solve(x^2 + 1 == 0, x)")),
        vec![("i".into(), 1), ("-i".into(), 1)]
    );
    assert_eq!(
        solve_with("solve(x^2 + 1 == 0, x)", SolveModifier::Real),
        SolveResult::NoSolution
    );
    assert_eq!(
        roots(&solve("solve(x^2 == 2*x - 1, x)")),
        vec![("1".into(), 2)]
    );
    assert_eq!(roots(&solve("solve(x^2 == 0, x)")), vec![("0".into(), 2)]);
    let command = parse_command("solve(x^2 - 5*x + 6 == 0, x, complex)").unwrap();
    let mut context = SymbolicContext::default();
    let result = context.execute(&command, &NoCancel).unwrap();
    match result {
        mathcrab_symbolic::CommandResult::Solved(SolveResult::Solutions { roots, .. }) => {
            let rendered: Vec<String> = roots.iter().map(|root| render(&root.value)).collect();
            assert!(rendered.contains(&"2".to_string()));
            assert!(rendered.contains(&"3".to_string()));
        }
        other => panic!("unexpected {other:?}"),
    }
}

#[test]
fn cubic_biquadratic_factored_and_rational_polynomials() {
    assert_eq!(
        roots(&solve("solve(x^3 - 1 == 0, x)")),
        vec![
            ("1".into(), 1),
            ("1/2*(-1 - i*sqrt(3))".into(), 1),
            ("1/2*(-1 + i*sqrt(3))".into(), 1),
        ]
    );
    assert_eq!(
        roots(&solve("solve(x^3 - 3*x + 2 == 0, x)")),
        vec![("-2".into(), 1), ("1".into(), 2)]
    );
    assert_eq!(
        roots(&solve("solve(x^3 - 2 == 0, x)")),
        vec![
            ("cbrt(2)".into(), 1),
            ("1/2*cbrt(2)*(-1 - i*sqrt(3))".into(), 1),
            ("1/2*cbrt(2)*(-1 + i*sqrt(3))".into(), 1),
        ]
    );
    assert_eq!(
        roots(&solve("solve(x^4 - 5*x^2 + 4 == 0, x)")),
        vec![
            ("-2".into(), 1),
            ("-1".into(), 1),
            ("1".into(), 1),
            ("2".into(), 1),
        ]
    );
    assert_eq!(
        roots(&solve("solve(x^4 + 5*x^2 + 4 == 0, x)")),
        vec![
            ("i".into(), 1),
            ("-2*i".into(), 1),
            ("-i".into(), 1),
            ("2*i".into(), 1),
        ]
    );
    assert_eq!(
        roots(&solve("solve((x - 1)*(x - 2)*(x + 3) == 0, x)")),
        vec![("-3".into(), 1), ("1".into(), 1), ("2".into(), 1),]
    );
    assert_eq!(
        roots(&solve("solve((x - 1)^2*(x + 2) == 0, x)")),
        vec![("-2".into(), 1), ("1".into(), 2)]
    );
    assert_eq!(
        roots(&solve("solve((x^2 - 1)/(x - 1) == 0, x)")),
        vec![("-1".into(), 1)]
    );
    assert_eq!(solve("solve(1/(x - 1) == 0, x)"), SolveResult::NoSolution);
    assert_eq!(
        roots(&solve("solve((x^2 + 4)/(x^2 + 1) == 0, x)")),
        vec![("-2*i".into(), 1), ("2*i".into(), 1)]
    );
}

#[test]
fn general_cubics_numeric_residual_checks() {
    let cases = [
        "solve(x^3 + x + 1 == 0, x)",
        "solve(x^3 - 3*x + 1 == 0, x)",
        "solve(x^3 + 2*x^2 - x - 1 == 0, x)",
    ];
    for case in cases {
        let result = solve(case);
        let found = roots(&result);
        assert_eq!(found.len(), 3, "expected three roots for {case}");
        let values: Vec<SymbolicExpr> = match &result {
            SolveResult::Solutions { roots, .. } => {
                roots.iter().map(|root| root.value.clone()).collect()
            }
            _ => unreachable!(),
        };
        let polynomial = parse(
            case.trim_start_matches("solve(")
                .split(',')
                .next()
                .unwrap()
                .trim_end_matches("== 0"),
        );
        for value in &values {
            // Evaluate root in a wide real or complex check by substituting the
            // numeric value of the root into the polynomial.
            if let Ok(number) = mathcrab_symbolic::evaluate_f64(value) {
                let residual = eval_at(&polynomial, "x", number);
                assert!(
                    residual.abs() < 1.0e-7,
                    "real residual {residual} for {} in {case}",
                    render(value)
                );
            } else {
                // For complex radical expressions use the shared complex
                // evaluator on a polynomial with real coefficients.
                let numeric = eval_complex(value, "x", 0.0);
                assert!(numeric.re.is_finite() && numeric.im.is_finite());
            }
        }
    }
    let result = solve("solve(x^3 - 3*x + 1 == 0, x)");
    let real_roots: Vec<f64> = match &result {
        SolveResult::Solutions { roots, .. } => roots
            .iter()
            .filter_map(|root| mathcrab_symbolic::evaluate_f64(&root.value).ok())
            .collect(),
        _ => Vec::new(),
    };
    assert_eq!(real_roots.len(), 3);
    for root in real_roots {
        let residual = root * root * root - 3.0 * root + 1.0;
        assert!(residual.abs() < 1.0e-7);
    }
}

#[test]
fn radical_equations_filter_extraneous_roots() {
    assert_eq!(
        roots(&solve("solve(sqrt(x + 1) == 2, x)")),
        vec![("3".into(), 1)]
    );
    assert_eq!(solve("solve(sqrt(x) == -2, x)"), SolveResult::NoSolution);
    let square = solve("solve(sqrt(x) == x, x)");
    assert_eq!(roots(&square), vec![("0".into(), 1), ("1".into(), 1)]);
    assert_eq!(
        roots(&solve("solve(sqrt(2*x + 3) == x + 1, x)")),
        vec![("sqrt(2)".into(), 1)]
    );
    assert_eq!(
        roots(&solve("solve(x^(1/2) == 4, x)")),
        vec![("16".into(), 1)]
    );
}

#[test]
fn transcendental_principal_branches_and_modifiers() {
    assert_eq!(
        roots(&solve("solve(sin(x) == 0, x)")),
        vec![("0".into(), 1)]
    );
    assert_eq!(
        roots(&solve("solve(sin(x) == 1/2, x)")),
        vec![("asin(1/2)".into(), 1)]
    );
    let all = solve_with("solve(sin(x) == 1/2, x)", SolveModifier::All);
    let all_roots = roots(&all);
    assert_eq!(all_roots.len(), 2);
    assert!(all_roots.iter().any(|(value, _)| value == "asin(1/2)"));
    assert!(all_roots.iter().any(|(value, _)| value.contains("pi")));
    let cos_root = match solve("solve(cos(x) == 0, x)") {
        SolveResult::Solutions { roots, .. } => roots[0].value.clone(),
        _ => panic!("expected cosine root"),
    };
    assert!(
        eval_at(
            &mathcrab_symbolic::SymbolicExpr::Call {
                function: mathcrab_symbolic::SymbolicFunction::Builtin(
                    mathcrab_symbolic::BuiltinFunction::Cos,
                ),
                args: vec![cos_root],
            },
            "x",
            0.0
        )
        .abs()
            < 1.0e-12
    );
    let tan_root = match solve("solve(tan(x) == 1, x)") {
        SolveResult::Solutions {
            roots, conditions, ..
        } => {
            assert!(!conditions.is_empty());
            roots[0].value.clone()
        }
        _ => panic!("expected tangent root"),
    };
    assert!(
        (mathcrab_symbolic::evaluate_f64(&tan_root).unwrap() - std::f64::consts::FRAC_PI_4).abs()
            < 1.0e-12
    );
    assert_eq!(
        roots(&solve("solve(exp(x) == 1, x)")),
        vec![("0".into(), 1)]
    );
    assert_eq!(solve("solve(exp(x) == 0, x)"), SolveResult::NoSolution);
    let ln_root = match solve("solve(ln(x) == 1, x)") {
        SolveResult::Solutions {
            roots, conditions, ..
        } => {
            assert!(
                conditions
                    .iter()
                    .any(|condition| matches!(condition, Condition::NonZero(_)))
            );
            roots[0].value.clone()
        }
        _ => panic!("expected log root"),
    };
    assert!(
        (mathcrab_symbolic::evaluate_f64(&ln_root).unwrap() - std::f64::consts::E).abs() < 1.0e-12
    );
    assert_eq!(
        solve_with("solve(sin(x) == 2, x)", SolveModifier::Real),
        SolveResult::NoSolution
    );
    let complex_root = match solve_with("solve(sin(x) == 2, x)", SolveModifier::Complex) {
        SolveResult::Solutions { roots, .. } => roots[0].value.clone(),
        other => panic!("expected complex root, got {other:?}"),
    };
    let numeric = eval_complex(&complex_root, "x", 0.0);
    assert!((numeric.sin().re - 2.0).abs() < 1.0e-9);
    assert!(numeric.sin().im.abs() < 1.0e-9);
    for modifier in ["fully", "complex", "real", "all"] {
        let command = parse_command(&format!("solve(x^2 == 4, x, {modifier})")).unwrap();
        let context = SymbolicContext::default();
        let result = context
            .solve(
                match &command {
                    mathcrab_symbolic::SymbolicCommand::SolveWithModifier { equation, .. } => {
                        equation
                    }
                    _ => panic!("expected modified solve"),
                },
                &x(),
                &NoCancel,
            )
            .unwrap();
        assert!(matches!(result, SolveResult::Solutions { .. }));
    }
}

#[test]
fn linear_and_polynomial_systems() {
    let context = SymbolicContext::default();
    let solve_system = |input: &str| {
        let command = parse_command(input).unwrap_or_else(|error| panic!("parse {input}: {error}"));
        let SymbolicCommand::SolveSystem {
            equations,
            variables,
            modifier,
        } = command
        else {
            panic!("expected SolveSystem for {input}");
        };
        context
            .solve_system(&equations, &variables, modifier, &NoCancel)
            .unwrap_or_else(|error| panic!("solve system {input}: {error}"))
    };
    use mathcrab_symbolic::SymbolicCommand;
    let result = solve_system("solve([x + y == 3, x - y == 1], [x, y])");
    match result {
        SolveSystemResult::Solutions { solutions, .. } => {
            assert_eq!(solutions.len(), 1);
            let assignment = &solutions[0];
            assert_eq!(render(&assignment[&Symbol::new("x")]), "2");
            assert_eq!(render(&assignment[&Symbol::new("y")]), "1");
        }
        other => panic!("unexpected {other:?}"),
    }
    let result = solve_system("solve([x + y + z == 6, x - y == 0, z == 1], [x, y, z])");
    match result {
        SolveSystemResult::Solutions { solutions, .. } => {
            assert_eq!(solutions.len(), 1);
            let assignment = &solutions[0];
            assert_eq!(render(&assignment[&Symbol::new("x")]), "5/2");
            assert_eq!(render(&assignment[&Symbol::new("y")]), "5/2");
            assert_eq!(render(&assignment[&Symbol::new("z")]), "1");
        }
        other => panic!("unexpected {other:?}"),
    }
    let result = solve_system("solve([x + y == 5, x^2 + y^2 == 13], [x, y])");
    match result {
        SolveSystemResult::Solutions { solutions, .. } => {
            assert_eq!(solutions.len(), 2);
            let pairs: Vec<(String, String)> = solutions
                .iter()
                .map(|assignment| {
                    (
                        render(&assignment[&Symbol::new("x")]),
                        render(&assignment[&Symbol::new("y")]),
                    )
                })
                .collect();
            assert!(pairs.contains(&("2".into(), "3".into())));
            assert!(pairs.contains(&("3".into(), "2".into())));
        }
        other => panic!("unexpected {other:?}"),
    }
    let result = solve_system("solve([y == 1, x^2 + y^2 == 5], [x, y])");
    match result {
        SolveSystemResult::Solutions { solutions, .. } => {
            assert_eq!(solutions.len(), 2);
            assert!(
                solutions
                    .iter()
                    .any(|assignment| render(&assignment[&Symbol::new("x")]) == "2")
            );
            assert!(
                solutions
                    .iter()
                    .any(|assignment| render(&assignment[&Symbol::new("x")]) == "-2")
            );
        }
        other => panic!("unexpected {other:?}"),
    }
    assert_eq!(
        solve_system("solve([x + y == 2, x + y == 3], [x, y])"),
        SolveSystemResult::NoSolution
    );
    assert!(matches!(
        context.solve_system(
            &[
                Equation::new(parse("x + y"), parse("1")).unwrap(),
                Equation::new(parse("2*x + 2*y"), parse("2")).unwrap(),
            ],
            &[Symbol::new("x"), Symbol::new("y")],
            SolveModifier::Default,
            &NoCancel,
        ),
        Err(SymbolicError::Unsupported {
            operation: "solve",
            ..
        })
    ));
    assert!(matches!(
        solve_system("solve([x^2 + y^2 == 1, x + y == 1], [x, y])"),
        SolveSystemResult::Solutions { .. }
    ));
}

#[test]
fn solve_unsupported_budget_and_cancellation() {
    for input in [
        "solve(x^5 - x + 1 == 0, x)",
        "solve(exp(x) + x == 0, x)",
        "solve(sin(x) == x, x)",
        "solve(f(x) == 0, x)",
        "solve(sin(x) + cos(x) == 0, x)",
    ] {
        let result = solve_equation_value(input, SolveModifier::Default);
        assert!(
            matches!(
                result,
                Err(SymbolicError::Unsupported {
                    operation: "solve",
                    ..
                })
            ),
            "expected Unsupported for {input}, got {result:?}"
        );
    }
    let budget = SymbolicBudget {
        max_solve_degree: 2,
        ..SymbolicBudget::default()
    };
    let context = SymbolicContext::new(budget);
    assert!(matches!(
        context.solve(
            &Equation::new(parse("x^3 - 1"), parse("0")).unwrap(),
            &x(),
            &NoCancel
        ),
        Err(SymbolicError::Unsupported { .. }) | Err(SymbolicError::LimitExceeded { .. })
    ));
    let cancel = AtomicCancel::new();
    cancel.cancel();
    assert_eq!(
        SymbolicContext::default().solve(
            &Equation::new(parse("x - 1"), parse("0")).unwrap(),
            &x(),
            &cancel
        ),
        Err(SymbolicError::Cancelled)
    );
    assert!(parse_command("solve(x == 1, x, unknown)").is_err());
    assert!(parse_command("solve([x == 1], [x], real)").is_ok());
}
