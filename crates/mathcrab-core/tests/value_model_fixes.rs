//! Regression tests for value/numeric/evaluation discrepancies found by TP-02/TP-03.

use std::f64::consts::PI;

use mathcrab_core::{
    BinOp, CompareOp, Complex, Dimension, Environment, Expr, Number, QuantityValue, Value,
    ValueError, ValueKind,
};

#[test]
fn real_and_complex_arg_respect_principal_branch_and_negative_zero() {
    assert_eq!(Number::real(1.0).unwrap().arg().unwrap(), 0.0);
    assert_eq!(Number::real(-1.0).unwrap().arg().unwrap(), PI);
    assert!(matches!(
        Number::real(0.0).unwrap().arg(),
        Err(ValueError::InvalidArgument(_))
    ));
    assert_eq!(Complex::new(-1.0, -0.0).im.to_bits(), 0_u64);
    assert_eq!(Complex::new(-0.0, -0.0).re.to_bits(), 0_u64);
    assert_eq!(Complex::new(-1.0, -0.0).arg().unwrap(), PI);
    assert_eq!(Complex::new(-1.0, 0.0).arg().unwrap(), PI);
}

#[test]
fn quantity_value_new_keeps_canonicalised_number() {
    let real = QuantityValue::new(Number::Real(-0.0), Dimension::LENGTH, None).unwrap();
    assert_eq!(real.value.re().to_bits(), 0_u64);

    let folded = QuantityValue::new(
        Number::Complex(Complex::new(2.0, 0.0)),
        Dimension::LENGTH,
        Some("m".into()),
    )
    .unwrap();
    assert_eq!(folded.value, Number::Real(2.0));
}

#[test]
fn compare_eq_non_scalar_lhs_reports_lhs_kind() {
    let expr = Expr::Compare {
        op: CompareOp::Eq,
        lhs: Box::new(Expr::Vector(vec![Expr::Number(1.0)])),
        rhs: Box::new(Expr::Number(1.0)),
    };
    assert_eq!(
        Environment::new().eval(&expr),
        Err(ValueError::TypeMismatch {
            expected: "a scalar value",
            found: ValueKind::Vector,
        })
    );
}

#[test]
fn index_and_bound_call_propagate_error_before_undefined() {
    let error = Value::Error(Box::new(ValueError::DivisionByZero));
    let mut env = Environment::new();
    env.define("undef", Value::Undefined);
    env.define("bad", error.clone());

    let index = Expr::Index {
        target: Box::new(Expr::Ident("undef".into())),
        indices: vec![Expr::Ident("bad".into())],
    };
    assert_eq!(env.eval(&index), Ok(error.clone()));

    let call = Expr::Call {
        name: "undef".into(),
        args: vec![Expr::Ident("bad".into())],
    };
    assert_eq!(env.eval(&call), Ok(error));

    for name in ["undef", "bad"] {
        let hard_error_call = Expr::Call {
            name: name.into(),
            args: vec![Expr::Binary {
                op: BinOp::Div,
                lhs: Box::new(Expr::Number(1.0)),
                rhs: Box::new(Expr::Number(0.0)),
            }],
        };
        assert_eq!(
            env.eval(&hard_error_call),
            Err(ValueError::DivisionByZero),
            "hard argument error must propagate for sentinel callable {name}"
        );
    }
}

#[test]
fn cbrt_returns_real_roots_and_principal_complex_root() {
    assert_eq!(
        Number::real(8.0).unwrap().cbrt().unwrap(),
        Number::real(2.0).unwrap()
    );
    assert_eq!(
        Number::real(-8.0).unwrap().cbrt().unwrap(),
        Number::real(-2.0).unwrap()
    );
    let complex_root = Number::complex(0.0, 8.0).unwrap().cbrt().unwrap();
    assert!((complex_root.re() - 3f64.sqrt()).abs() < 1e-12);
    assert!((complex_root.im() - 1.0).abs() < 1e-12);

    let call = Expr::Call {
        name: "cbrt".into(),
        args: vec![Expr::Number(8.0)],
    };
    assert_eq!(
        Environment::new().eval(&call),
        Ok(Value::Number(Number::Real(2.0)))
    );
}

#[test]
fn index_and_bound_call_keep_undefined_when_no_error_exists() {
    let mut env = Environment::new();
    env.define("undef", Value::Undefined);
    let index = Expr::Index {
        target: Box::new(Expr::Ident("undef".into())),
        indices: vec![Expr::Number(0.0)],
    };
    assert_eq!(env.eval(&index), Ok(Value::Undefined));
    let call = Expr::Call {
        name: "undef".into(),
        args: vec![Expr::Number(0.0)],
    };
    assert_eq!(env.eval(&call), Ok(Value::Undefined));
}
