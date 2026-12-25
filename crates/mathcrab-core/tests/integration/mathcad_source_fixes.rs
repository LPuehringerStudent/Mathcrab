//! Focused regressions for Mathcad Prime 12 reference-source behavior.

use mathcrab_core::{
    BinOp, CompareOp, Dimension, Environment, Expr, Number, RangeValue, Value, ValueError,
};

fn real(value: f64) -> Value {
    Value::Number(Number::real(value).unwrap())
}

fn call(name: &str, args: Vec<Expr>) -> Expr {
    Expr::Call {
        name: name.into(),
        args,
    }
}

fn num(value: f64) -> Expr {
    Expr::Number(value)
}

fn eval(expr: Expr) -> Result<Value, ValueError> {
    Environment::new().eval(&expr)
}

fn compare(op: CompareOp, lhs: Expr, rhs: Expr) -> Expr {
    Expr::Compare {
        op,
        lhs: Box::new(lhs),
        rhs: Box::new(rhs),
    }
}

fn range(start: f64, next: Option<f64>, end: f64) -> Result<RangeValue, ValueError> {
    Environment::new()
        .eval(&Expr::Range {
            start: Box::new(num(start)),
            next: next.map(|value| Box::new(num(value))),
            end: Box::new(num(end)),
        })
        .map(|value| match value {
            Value::Range(range) => range,
            other => panic!("expected range, got {other:?}"),
        })
}

#[test]
fn robust_complex_sqrt_mul_and_div_near_limits() {
    // c_sqrt avoids (magnitude + re) overflow and cancellation at 1e308.
    let huge = Number::complex(1e308, 1e308).unwrap();
    let root = huge.sqrt().unwrap();
    let (re, im) = (root.re(), root.im());
    assert!(re.is_finite() && im.is_finite());
    assert!(re > 0.0 && im > 0.0);
    assert!((re * re - im * im - huge.re()).abs() < 1e160);
    assert!((2.0 * re * im - huge.im()).abs() < 1e160);

    let near_cut = Number::complex(-1e308, 1e-300).unwrap();
    let root = near_cut.sqrt().unwrap();
    assert_eq!(root.re(), 0.0);
    assert!((root.im() - 1e154).abs() < 1e140);

    // c_mul normalizes huge/tiny components instead of overflowing on a product
    // whose scaled result is representable.
    let product = Number::complex(1e308, 0.0)
        .unwrap()
        .checked_mul(Number::complex(1e-308, 0.0).unwrap())
        .unwrap();
    assert!((product.re() - 1.0).abs() < 1e-15);
    let product = Number::complex(1e308, 1e308)
        .unwrap()
        .checked_mul(Number::complex(1e-308, 1e-308).unwrap())
        .unwrap();
    assert!(product.re() == 0.0);
    assert!((product.im() - 2.0).abs() < 1e-15);
    assert_eq!(
        Number::complex(1e200, 1e200)
            .unwrap()
            .checked_mul(Number::complex(1e200, 1e200).unwrap()),
        Err(ValueError::NonFiniteResult)
    );

    // c_div normalizes the denominator so 1e308 + 1e308i does not overflow den.
    let quotient = Number::complex(1.0, 0.0)
        .unwrap()
        .checked_div(Number::complex(1e308, 1e308).unwrap())
        .unwrap();
    assert!((quotient.re() - 5e-309).abs() < 1e-320);
    assert!((quotient.im() + 5e-309).abs() < 1e-320);
    let self_quotient = Number::complex(1e308, 1e308)
        .unwrap()
        .checked_div(Number::complex(1e308, 1e308).unwrap())
        .unwrap();
    assert_eq!(self_quotient, Number::Real(1.0));
}

#[test]
fn negative_real_square_root_power_is_exact_imaginary() {
    let result = Number::real(-4.0)
        .unwrap()
        .checked_pow(Number::real(0.5).unwrap())
        .unwrap();
    assert_eq!(result, Number::complex(0.0, 2.0).unwrap());
    // Non-half fractional powers keep the principal complex branch.
    let quarter = Number::real(-16.0)
        .unwrap()
        .checked_pow(Number::real(0.25).unwrap())
        .unwrap();
    assert!(!quarter.is_real());
}

#[test]
fn power_results_follow_mathcad_overflow_guard() {
    let ten = Number::real(10.0).unwrap();
    assert_eq!(
        ten.checked_pow(Number::real(308.0).unwrap()),
        Err(ValueError::NonFiniteResult)
    );
    let allowed = ten.checked_pow(Number::real(307.0).unwrap()).unwrap();
    assert!((allowed.re() - 1e307).abs() < 1e295);
}

#[test]
fn atan2_zero_zero_origin_is_domain_error() {
    assert_eq!(
        eval(call("atan2", vec![num(0.0), num(0.0)])),
        Err(ValueError::InvalidArgument(
            "atan2(0, 0) is undefined".into()
        ))
    );
    // Mathcad atan2(x, y) = arg(x + yi), so (0, -1) is -pi/2 and (-1, 0) is pi.
    assert_eq!(
        eval(call("atan2", vec![num(0.0), num(-1.0)])),
        Ok(real(-std::f64::consts::FRAC_PI_2))
    );
    assert_eq!(
        eval(call("atan2", vec![num(-1.0), num(0.0)])),
        Ok(real(std::f64::consts::PI))
    );
}

#[test]
fn mod_matches_mcmod_sign_snapping_and_significance() {
    let mod_eval = |a: f64, b: f64| eval(call("mod", vec![num(a), num(b)]));
    assert_eq!(mod_eval(7.0, 3.0), Ok(real(1.0)));
    assert_eq!(mod_eval(-1.0, 3.0), Ok(real(-1.0)));
    assert_eq!(mod_eval(7.0, -3.0), Ok(real(1.0)));
    assert_eq!(mod_eval(-7.0, -3.0), Ok(real(-1.0)));
    assert_eq!(mod_eval(0.3, 0.1), Ok(real(0.0)));
    assert_eq!(mod_eval(-0.3, 0.1), Ok(real(0.0)));
    assert_eq!(mod_eval(1e-308, 1.0), Ok(real(0.0)));
    assert_eq!(mod_eval(5.0, 0.0), Err(ValueError::DivisionByZero));
    assert_eq!(mod_eval(1.0, 1e-308), Err(ValueError::DivisionByZero));
    assert!(matches!(
        mod_eval(1e20, 1e-20),
        Err(ValueError::InvalidArgument(_))
    ));
}

#[test]
fn approximate_comparisons_follow_the_tolerance_of_mathcad() {
    let approximate = |expr: Expr| {
        let mut env = mathcrab_core::Environment::new();
        env.set_rules(mathcrab_core::CalculationRules {
            exact_comparisons: false,
            ..Default::default()
        });
        env.eval(&expr)
    };
    // Exact comparisons are the default.
    assert_eq!(
        eval(compare(CompareOp::Eq, num(1.0), num(1.0 + 1e-14))),
        Ok(Value::Bool(false))
    );
    // NumVal.FuzzyEquals: |x-y| < 5e-13*|x+y| unless exactly equal.
    assert_eq!(
        approximate(compare(CompareOp::Eq, num(1.0), num(1.0 + 1e-14))),
        Ok(Value::Bool(true))
    );
    assert_eq!(
        approximate(compare(CompareOp::Eq, num(1.0), num(1.0 + 1e-10))),
        Ok(Value::Bool(false))
    );
    assert_eq!(
        approximate(compare(CompareOp::Eq, num(0.0), num(1e-300))),
        Ok(Value::Bool(false))
    );
    // Complex equality uses |re diff| + |im diff| < fuzz*(|re sum| + |im sum|).
    let near_real = Expr::Binary {
        op: BinOp::Add,
        lhs: Box::new(num(1.0)),
        rhs: Box::new(Expr::Binary {
            op: BinOp::Mul,
            lhs: Box::new(num(1e-14)),
            rhs: Box::new(Expr::Ident("i".into())),
        }),
    };
    assert_eq!(
        approximate(compare(CompareOp::Eq, near_real.clone(), num(1.0))),
        Ok(Value::Bool(true))
    );
    assert_eq!(
        approximate(compare(CompareOp::Eq, near_real, num(1.0 + 1e-10))),
        Ok(Value::Bool(false))
    );

    // Ordering suppresses differences inside the fuzz band.
    assert_eq!(
        approximate(compare(CompareOp::Lt, num(1.0), num(1.0 + 1e-14))),
        Ok(Value::Bool(false))
    );
    assert_eq!(
        approximate(compare(CompareOp::Le, num(1.0 + 1e-14), num(1.0))),
        Ok(Value::Bool(true))
    );
    assert_eq!(
        approximate(compare(CompareOp::Gt, num(1.0 + 1e-10), num(1.0))),
        Ok(Value::Bool(true))
    );
    // Quantities use the same tolerance in canonical SI.
    assert_eq!(
        approximate(compare(
            CompareOp::Eq,
            Expr::Binary {
                op: BinOp::Mul,
                lhs: Box::new(num(1.0)),
                rhs: Box::new(Expr::Ident("m".into())),
            },
            Expr::Binary {
                op: BinOp::Mul,
                lhs: Box::new(num(100.0 + 1e-12)),
                rhs: Box::new(Expr::Ident("cm".into())),
            },
        )),
        Ok(Value::Bool(true))
    );
    // Strings order ordinally, booleans remain unordered.
    assert_eq!(
        approximate(compare(
            CompareOp::Lt,
            Expr::String("a".into()),
            Expr::String("b".into())
        )),
        Ok(Value::Bool(true))
    );
    assert_eq!(
        approximate(compare(
            CompareOp::Ge,
            Expr::String("b".into()),
            Expr::String("a".into())
        )),
        Ok(Value::Bool(true))
    );
    assert_eq!(
        approximate(compare(CompareOp::Lt, Expr::Bool(false), Expr::Bool(true))),
        Err(ValueError::TypeMismatch {
            expected: "a number or quantity",
            found: mathcrab_core::ValueKind::Bool,
        })
    );
}

#[test]
fn complex_ordering_supports_pure_imaginaries_and_rejects_mixed() {
    let i = Expr::Ident("i".into());
    let two_i = Expr::Binary {
        op: BinOp::Mul,
        lhs: Box::new(num(2.0)),
        rhs: Box::new(Expr::Ident("i".into())),
    };
    assert_eq!(
        eval(compare(CompareOp::Lt, i.clone(), two_i.clone())),
        Ok(Value::Bool(true))
    );
    assert_eq!(
        eval(compare(CompareOp::Gt, two_i.clone(), i.clone())),
        Ok(Value::Bool(true))
    );
    assert_eq!(
        eval(compare(CompareOp::Le, i.clone(), two_i)),
        Ok(Value::Bool(true))
    );
    let z = Expr::Binary {
        op: BinOp::Add,
        lhs: Box::new(num(3.0)),
        rhs: Box::new(Expr::Binary {
            op: BinOp::Mul,
            lhs: Box::new(num(4.0)),
            rhs: Box::new(Expr::Ident("i".into())),
        }),
    };
    assert_eq!(
        eval(compare(CompareOp::Eq, z.clone(), z)),
        Ok(Value::Bool(true))
    );
    let mixed = Expr::Binary {
        op: BinOp::Add,
        lhs: Box::new(num(1.0)),
        rhs: Box::new(Expr::Ident("i".into())),
    };
    assert_eq!(
        eval(compare(CompareOp::Lt, mixed.clone(), num(2.0))),
        Err(ValueError::TypeMismatch {
            expected: "a real number",
            found: mathcrab_core::ValueKind::Number,
        })
    );
    assert_eq!(
        eval(compare(CompareOp::Eq, mixed, num(1.0))),
        Ok(Value::Bool(false))
    );
}

#[test]
fn descending_default_ranges_and_interpolated_endpoints() {
    let descending = range(5.0, None, 0.0).unwrap();
    assert_eq!(descending.len(), 6);
    assert_eq!(descending.step, -1.0);
    for (i, expected) in [5.0, 4.0, 3.0, 2.0, 1.0, 0.0].into_iter().enumerate() {
        assert_eq!(descending.element(i).unwrap(), real(expected));
    }

    // Mathcad RngValInterpolate reproduces exact decimal endpoints without drift.
    for (start, step, end, expected_last) in [
        (0.0, 0.1, 0.3, 0.3),
        (0.0, 0.1, 1.0, 1.0),
        (0.0, 0.2, 1.0, 1.0),
    ] {
        let value = range(start, Some(start + step), end).unwrap();
        let Value::Number(Number::Real(last)) = value.element(value.len() - 1).unwrap() else {
            panic!("expected real endpoint");
        };
        assert_eq!(last, expected_last, "range {start}, {step} .. {end}");
    }
    let tenths = range(0.0, Some(0.1), 1.0).unwrap();
    assert_eq!(tenths.len(), 11);
    let Value::Number(Number::Real(one)) = tenths.element(10).unwrap() else {
        panic!("expected real endpoint");
    };
    assert_eq!(one, 1.0);

    // Wrong-direction explicit steps remain rejected even when truncation
    // would yield negative zero for the step count.
    assert!(matches!(
        range(5.0, Some(6.0), 0.0),
        Err(ValueError::InvalidRange(_))
    ));
    assert!(matches!(
        RangeValue::new(1.0, -1e14, 2.0, Dimension::DIMENSIONLESS, None),
        Err(ValueError::InvalidRange(_))
    ));
}

#[test]
fn dimensions_saturate_in_infallible_operators() {
    let max = Dimension([i8::MAX; 7]);
    assert_eq!(max * Dimension::LENGTH, max);
    assert_eq!(max.powi(2), max);
    assert_eq!(Dimension::DIMENSIONLESS / Dimension([i8::MIN; 7]), max);
}
