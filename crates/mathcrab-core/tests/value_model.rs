use std::collections::HashMap;
use std::sync::Arc;

use mathcrab_core::{
    BinOp, CompareOp, Complex, ComplexForm, Dimension, Environment, Expr, FormatOptions,
    FunctionValue, MAX_CALL_DEPTH, MAX_RANGE_LEN, Matrix, Number, Quantity, QuantityValue,
    RangeValue, Statement, UnitError, UnitScale, Value, ValueError, ValueKind, format_value,
    lookup_unit_info,
};

fn real(x: f64) -> Value {
    Value::Number(Number::real(x).unwrap())
}

fn expr_eval(expr: Expr) -> Result<Value, ValueError> {
    Environment::new().eval(&expr)
}

#[test]
fn number_helpers_and_canonicalisation() {
    let neg_zero = Number::real(-0.0).unwrap();
    assert!(matches!(neg_zero, Number::Real(v) if v.is_sign_positive()));
    assert!(Number::real(f64::NAN).is_err());
    assert!(Number::complex(f64::INFINITY, 1.0).is_err());
    assert_eq!(Number::complex(2.0, -0.0).unwrap(), Number::Real(2.0));

    let z = Number::complex(3.0, 4.0).unwrap();
    assert_eq!((z.re(), z.im()), (3.0, 4.0));
    assert!(!z.is_real());
    assert!(!z.is_zero());
    assert_eq!(z.to_complex(), Complex::new(3.0, 4.0));
    assert_eq!(z.conj(), Number::complex(3.0, -4.0).unwrap());
    assert_eq!(z.abs().unwrap(), Number::Real(5.0));
    assert_eq!(z.magnitude().unwrap(), 5.0);
    assert!(Value::Bool(true).as_quantity().is_err());
}

#[test]
fn checked_number_arithmetic_errors() {
    let one = Number::real(1.0).unwrap();
    let zero = Number::real(0.0).unwrap();
    let big = Number::real(1e308).unwrap();
    assert_eq!(one.checked_div(zero), Err(ValueError::DivisionByZero));
    assert_eq!(
        one.checked_div(Number::complex(0.0, 0.0).unwrap()),
        Err(ValueError::DivisionByZero)
    );
    assert_eq!(
        big.checked_mul(Number::real(10.0).unwrap()),
        Err(ValueError::NonFiniteResult)
    );
    assert_eq!(big.checked_add(big), Err(ValueError::NonFiniteResult));
    assert_eq!(one.checked_neg().unwrap(), Number::Real(-1.0));
    assert_eq!(
        Number::real(2.0)
            .unwrap()
            .checked_pow(Number::real(3.0).unwrap())
            .unwrap(),
        Number::Real(8.0)
    );
    assert_eq!(
        Number::real(0.0)
            .unwrap()
            .checked_pow(Number::real(0.0).unwrap())
            .unwrap(),
        Number::Real(1.0)
    );
    assert_eq!(
        Number::real(0.0)
            .unwrap()
            .checked_pow(Number::real(-2.0).unwrap()),
        Err(ValueError::DivisionByZero)
    );
}

#[test]
fn complex_function_branch_behaviour() {
    let minus_one = Number::real(-1.0).unwrap();
    assert_eq!(
        minus_one.sqrt().unwrap(),
        Number::complex(0.0, 1.0).unwrap()
    );
    let ln = minus_one.ln().unwrap();
    assert_eq!(ln.re(), 0.0);
    assert!((ln.im() - std::f64::consts::PI).abs() < 1e-15);

    let two = Number::real(2.0).unwrap();
    let asin = two.asin().unwrap();
    assert!(!asin.is_real());
    let acos = two.acos().unwrap();
    assert!(!acos.is_real());
    let half = Number::real(0.5).unwrap();
    assert!(half.asin().unwrap().is_real());
    assert!(half.acos().unwrap().is_real());
    assert!((half.asin().unwrap().re() - 0.5_f64.asin()).abs() < 1e-15);
    assert!(Number::real(1.0).unwrap().atanh().is_err());
    assert_eq!(
        Number::real(4.0).unwrap().sqrt().unwrap(),
        Number::Real(2.0)
    );
    assert!(Number::real(1.0).unwrap().ln().is_ok());
    assert!(Number::real(0.0).unwrap().ln().is_err());
    assert_eq!(
        Number::real(1000.0).unwrap().exp(),
        Err(ValueError::NonFiniteResult)
    );
    let z = Number::complex(1.0, 2.0).unwrap();
    assert!(!z.exp().unwrap().is_real());
    assert!(z.ln().is_ok());
    assert!(z.sin().is_ok());
    assert!(z.cosh().is_ok());
    assert!(z.asinh().is_ok());
    assert!(z.acosh().is_ok());
    assert!(z.atanh().is_ok());
    assert!(z.log10().is_ok());
    assert!(z.log2().is_ok());
}

#[test]
fn quantity_validation_and_conversions() {
    let length = Dimension::LENGTH;
    assert!(QuantityValue::new(Number::Real(1.0), Dimension::DIMENSIONLESS, None).is_err());
    assert!(matches!(
        QuantityValue::new(Number::Real(1.0), length, Some("mystery".into())),
        Err(ValueError::Unit(UnitError::UnknownUnit(_)))
    ));
    assert!(matches!(
        QuantityValue::new(Number::Real(1.0), length, Some("s".into())),
        Err(ValueError::DimensionMismatch)
    ));
    assert!(matches!(
        QuantityValue::new(
            Number::Real(-1.0),
            Dimension::TEMPERATURE,
            Some("°C".into())
        ),
        Err(ValueError::TemperatureBelowAbsoluteZero)
    ));
    assert!(matches!(
        QuantityValue::new(
            Number::complex(1.0, 1.0).unwrap(),
            Dimension::TEMPERATURE,
            Some("°C".into())
        ),
        Err(ValueError::InvalidTemperatureOperation)
    ));

    let q = Value::from(Quantity::new(2.0, length));
    let Value::Quantity(q) = q else {
        panic!("expected quantity");
    };
    assert_eq!(q.as_quantity().unwrap(), Quantity::new(2.0, length));
    assert_eq!(Value::from(Quantity::scalar(3.0)), real(3.0));
    assert!(Value::from(Quantity::new(f64::NAN, length)).is_error());

    let complex_q =
        QuantityValue::new(Number::complex(1.0, 2.0).unwrap(), length, Some("m".into())).unwrap();
    assert!(complex_q.as_quantity().is_err());
    let point = QuantityValue::new(
        Number::Real(293.15),
        Dimension::TEMPERATURE,
        Some("°C".into()),
    )
    .unwrap();
    assert!(point.is_point());
    assert!(point.as_quantity().is_err());
    assert_eq!(
        format_value(&Value::Quantity(point), &FormatOptions::default()),
        "20 °C"
    );
    assert_eq!(
        Value::quantity(Number::real(4.0).unwrap(), Dimension::DIMENSIONLESS, None).unwrap(),
        real(4.0)
    );
}

#[test]
fn affine_unit_metadata_facade() {
    let info = lookup_unit_info("degC").unwrap();
    assert_eq!(info.symbol, "degC");
    assert_eq!(info.dim, Dimension::TEMPERATURE);
    assert!(info.scale.is_affine());
    assert!((info.scale.to_si(20.0) - 293.15).abs() < 1e-12);
    assert!((info.scale.from_si(293.15) - 20.0).abs() < 1e-12);
    assert!(matches!(info.scale, UnitScale::Affine { .. }));
    assert!(lookup_unit_info("m").unwrap().scale == UnitScale::Linear(1.0));
}

#[test]
fn matrix_range_and_function_shapes() {
    assert_eq!(MAX_RANGE_LEN, 1_000_000);
    assert_eq!(MAX_CALL_DEPTH, 256);
    let matrix = Matrix::new(2, 2, vec![real(1.0), real(2.0), real(3.0), real(4.0)]).unwrap();
    assert_eq!(matrix.rows, 2);
    assert_eq!(matrix.cols, 2);
    assert!(Matrix::new(2, 2, vec![real(1.0)]).is_err());
    assert!(Matrix::new(0, 2, vec![]).is_err());
    assert!(Value::vector(vec![Value::Undefined]).is_ok());
    assert!(Value::vector(vec![real(1.0), Value::Bool(true)]).is_ok());

    let range = RangeValue::new(0.0, 2.0, 10.0, Dimension::DIMENSIONLESS, None).unwrap();
    assert_eq!(range.len(), 6);
    assert_eq!(range.element(3).unwrap(), real(6.0));
    assert!(matches!(
        range.element(6),
        Err(ValueError::IndexOutOfBounds { .. })
    ));
    assert!(matches!(
        RangeValue::new(0.0, 0.0, 5.0, Dimension::DIMENSIONLESS, None),
        Err(ValueError::InvalidRange(_))
    ));
    assert!(matches!(
        RangeValue::new(5.0, 1.0, 0.0, Dimension::DIMENSIONLESS, None),
        Err(ValueError::InvalidRange(_))
    ));
    assert!(matches!(
        RangeValue::new(0.0, 1.0, 2.0, Dimension::TEMPERATURE, Some("°C".into())),
        Err(ValueError::InvalidTemperatureOperation)
    ));
    assert!(matches!(
        RangeValue::new(0.0, 1.0, 2_000_000.0, Dimension::DIMENSIONLESS, None),
        Err(ValueError::RangeTooLong { .. })
    ));

    let body = Arc::new(Expr::Ident("x".into()));
    let captured = Arc::new(HashMap::new());
    let f1 = FunctionValue::new(
        Some("f".into()),
        vec!["x".into()],
        body.clone(),
        captured.clone(),
    );
    let f2 = FunctionValue::new(Some("f".into()), vec!["x".into()], body, captured);
    assert_eq!(f1, f2);
    assert_eq!(Value::Function(Arc::new(f1)).kind(), ValueKind::Function);
    assert_eq!(Value::Undefined.kind(), ValueKind::Undefined);
}

#[test]
fn sentinel_propagation_error_before_undefined() {
    let error = Value::Error(Box::new(ValueError::DivisionByZero));
    let undefined = Value::Undefined;
    for lhs in [error.clone(), Value::Undefined] {
        for rhs in [error.clone(), Value::Undefined] {
            let sum = lhs.checked_add(&rhs).unwrap();
            if lhs.is_error() || rhs.is_error() {
                assert_eq!(sum, error);
            } else {
                assert_eq!(sum, undefined);
            }
        }
    }
    let undefined = Value::Undefined;
    assert_eq!(undefined.checked_mul(&real(2.0)).unwrap(), Value::Undefined);
    assert_eq!(
        Value::Number(Number::real(2.0).unwrap())
            .checked_neg()
            .unwrap(),
        real(-2.0)
    );

    let mut env = Environment::new();
    env.define("bad", error.clone());
    env.define("missing", Value::Undefined);
    let expr = Expr::Binary {
        op: BinOp::Add,
        lhs: Box::new(Expr::Ident("bad".into())),
        rhs: Box::new(Expr::Ident("missing".into())),
    };
    assert_eq!(env.eval(&expr).unwrap(), error);
    let call = Expr::Call {
        name: "sin".into(),
        args: vec![Expr::Ident("bad".into())],
    };
    assert_eq!(env.eval(&call).unwrap(), error);
    let compare = Expr::Compare {
        op: CompareOp::Eq,
        lhs: Box::new(Expr::Ident("missing".into())),
        rhs: Box::new(Expr::Number(1.0)),
    };
    assert_eq!(env.eval(&compare).unwrap(), Value::Undefined);
}

#[test]
fn format_options_cover_all_value_kinds() {
    let default = FormatOptions::default();
    assert_eq!(format_value(&Value::Bool(false), &default), "false");
    assert_eq!(
        format_value(&Value::String("a\nb".into()), &default),
        "\"a\\nb\""
    );
    assert_eq!(
        format_value(
            &Value::Vector(vec![real(1.0), Value::String("x".into())]),
            &default
        ),
        "[1, \"x\"]"
    );
    let matrix = Value::matrix(2, 2, vec![real(1.0), real(2.0), real(3.0), real(4.0)]).unwrap();
    assert_eq!(format_value(&matrix, &default), "[1, 2; 3, 4]");
    let range = Value::range(0.0, 0.01, 0.05, Dimension::LENGTH, Some("m".into())).unwrap();
    assert_eq!(format_value(&range, &default), "0, 0.01 .. 0.05 m");
    assert_eq!(
        format_value(
            &Value::Error(Box::new(ValueError::DivisionByZero)),
            &default
        ),
        "error: division by zero"
    );
    assert_eq!(format_value(&Value::Undefined, &default), "NaN");

    let complex = Value::Number(Number::complex(3.0, 4.0).unwrap());
    let mut opts = default;
    opts.significant_digits = 3;
    assert_eq!(format_value(&complex, &opts), "3 + 4i");
    opts.complex_form = ComplexForm::Polar;
    assert_eq!(format_value(&complex, &opts), "5 ∠ 53.1°");

    let q = Value::quantity(
        Number::real(1.5).unwrap(),
        Dimension::LENGTH,
        Some("cm".into()),
    )
    .unwrap();
    assert_eq!(format_value(&q, &default), "150 cm");
    opts = default;
    opts.use_display_unit = false;
    assert_eq!(format_value(&q, &opts), "1.5 m");
    opts.show_units = false;
    assert_eq!(format_value(&q, &opts), "1.5");
    assert_eq!(
        format_value(
            &Value::quantity(
                Number::real(0.000_000_1).unwrap(),
                Dimension::DIMENSIONLESS,
                None
            )
            .unwrap(),
            &default
        ),
        "1e-7"
    );
    let mut sci = default;
    sci.scientific = Some(true);
    assert_eq!(format_value(&real(1234.0), &sci), "1.234e3");
    let mut fixed = default;
    fixed.fixed_decimals = Some(4);
    assert_eq!(format_value(&real(1.5), &fixed), "1.5000");
    assert_eq!(
        format_value(&Value::Number(Number::real(2.0).unwrap()), &default),
        real(2.0).to_string()
    );
}

#[test]
fn environment_lookup_shadowing_and_adapters() {
    let mut env = Environment::new();
    assert_eq!(
        env.eval(&Expr::Ident("j".into())).unwrap(),
        Value::Number(Number::complex(0.0, 1.0).unwrap())
    );
    env.exec(&Statement::Define {
        name: "i".into(),
        expr: Expr::Number(5.0),
    })
    .unwrap();
    assert_eq!(env.eval(&Expr::Ident("i".into())).unwrap(), real(5.0));
    assert_eq!(env.get("i"), Some(&real(5.0)));
    assert_eq!(env.get("missing"), None);
    assert_eq!(
        env.eval_quantity(&Expr::Ident("i".into())).unwrap(),
        Quantity::scalar(5.0)
    );
    assert!(env.eval_quantity(&Expr::Ident("j".into())).is_err());
    assert!(matches!(
        env.eval_quantity(&Expr::Bool(true)),
        Err(ValueError::TypeMismatch { .. })
    ));
}

#[test]
fn value_arithmetic_errors_for_bad_kinds() {
    assert!(matches!(
        real(1.0).checked_add(&Value::Bool(true)),
        Err(ValueError::TypeMismatch { .. })
    ));
    assert_eq!(
        real(1.0).checked_add(&Value::from(Quantity::new(1.0, Dimension::LENGTH))),
        Err(ValueError::DimensionMismatch)
    );
    assert_eq!(
        Value::Bool(true).checked_mul(&real(2.0)),
        Err(ValueError::TypeMismatch {
            expected: "a number or quantity",
            found: ValueKind::Bool
        })
    );
    let q = Value::from(Quantity::new(2.0, Dimension::LENGTH));
    let p = Value::quantity(
        Number::real(293.15).unwrap(),
        Dimension::TEMPERATURE,
        Some("°C".into()),
    )
    .unwrap();
    assert_eq!(
        p.checked_mul(&real(2.0)),
        Err(ValueError::InvalidTemperatureOperation)
    );
    assert_eq!(
        p.checked_pow(&real(2.0)),
        Err(ValueError::InvalidTemperatureOperation)
    );
    assert_eq!(
        Value::from(Quantity::new(2.0, Dimension::LENGTH))
            .checked_mul(&Value::from(Quantity::new(3.0, Dimension::LENGTH)))
            .unwrap(),
        Value::from(Quantity {
            value: 6.0,
            dim: Dimension::LENGTH.checked_mul(Dimension::LENGTH).unwrap(),
        })
    );
    let _ = q;
    let overflow_base = Value::from(Quantity::new(1.0, Dimension([10, 0, 0, 0, 0, 0, 0])));
    assert_eq!(
        overflow_base.checked_pow(&real(20.0)),
        Err(ValueError::DimensionOverflow)
    );
    assert_eq!(
        overflow_base.checked_pow(&real(1.5)).unwrap(),
        Value::quantity(Number::Real(1.0), Dimension([15, 0, 0, 0, 0, 0, 0]), None,).unwrap()
    );
    assert_eq!(
        expr_eval(Expr::Binary {
            op: BinOp::Div,
            lhs: Box::new(Expr::Number(1.0)),
            rhs: Box::new(Expr::Number(0.0)),
        }),
        Err(ValueError::DivisionByZero)
    );
}
