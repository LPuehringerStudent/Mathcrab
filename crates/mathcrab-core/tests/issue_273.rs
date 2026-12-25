//! Issue 273: rational/fractional unit powers, affine temperatures, ranged units.

use mathcrab_core::{
    BinOp, Dimension, Environment, Expr, FormatOptions, Number, Statement, Value, format_value,
};

fn num(value: f64) -> Expr {
    Expr::Number(value)
}

fn ident(name: &str) -> Expr {
    Expr::Ident(name.into())
}

fn mul(lhs: Expr, rhs: Expr) -> Expr {
    Expr::Binary {
        op: BinOp::Mul,
        lhs: Box::new(lhs),
        rhs: Box::new(rhs),
    }
}

fn div(lhs: Expr, rhs: Expr) -> Expr {
    Expr::Binary {
        op: BinOp::Div,
        lhs: Box::new(lhs),
        rhs: Box::new(rhs),
    }
}

fn pow(lhs: Expr, rhs: Expr) -> Expr {
    Expr::Binary {
        op: BinOp::Pow,
        lhs: Box::new(lhs),
        rhs: Box::new(rhs),
    }
}

#[test]
fn fractional_powers_on_physical_quantities_use_mathcad_dimensions() {
    let env = Environment::new();

    let square_root = pow(
        mul(num(100.0), pow(ident("m"), num(2.0))),
        div(num(1.0), num(2.0)),
    );
    let Value::Quantity(value) = env.eval(&square_root).unwrap() else {
        panic!("expected quantity");
    };
    assert!((value.value.re() - 10.0).abs() < 1e-9);
    assert_eq!(value.value.im(), 0.0);
    assert_eq!(value.dim, Dimension::LENGTH);

    let cube_root = pow(
        mul(num(8.0), pow(ident("m"), num(3.0))),
        div(num(1.0), num(3.0)),
    );
    let Value::Quantity(value) = env.eval(&cube_root).unwrap() else {
        panic!("expected quantity");
    };
    assert!((value.value.re() - 2.0).abs() < 1e-9);
    assert_eq!(value.value.im(), 0.0);
    assert_eq!(value.dim, Dimension::LENGTH);

    let two_thirds = pow(
        mul(num(8.0), pow(ident("m"), num(3.0))),
        div(num(2.0), num(3.0)),
    );
    let Value::Quantity(value) = env.eval(&two_thirds).unwrap() else {
        panic!("expected quantity");
    };
    assert!((value.value.re() - 4.0).abs() < 1e-9);
    assert_eq!(value.value.im(), 0.0);
    assert_eq!(value.dim, Dimension::LENGTH.powi(2));

    let pressure_area_root = pow(mul(ident("Pa"), pow(ident("m"), num(2.0))), num(0.5));
    let Value::Quantity(value) = env.eval(&pressure_area_root).unwrap() else {
        panic!("expected quantity");
    };
    assert!((value.value.re() - 1.0).abs() < 1e-9);
    assert_eq!(value.dim.to_string(), "m^0.5·kg^0.5·s^-1");
    let squared = Value::Quantity(value.clone())
        .checked_pow(&Value::Number(Number::Real(2.0)))
        .unwrap();
    assert_eq!(
        squared,
        Value::quantity(Number::Real(1.0), lookup_unit_dim("N"), None).unwrap()
    );

    let sqrt_m = env
        .eval(&Expr::Call {
            name: "sqrt".into(),
            args: vec![mul(num(4.0), ident("m"))],
        })
        .unwrap();
    let Value::Quantity(value) = sqrt_m else {
        panic!("expected quantity");
    };
    assert!((value.value.re() - 2.0).abs() < 1e-9);
    assert_eq!(value.dim, Dimension::LENGTH.checked_powf(0.5).unwrap());
}

fn lookup_unit_dim(symbol: &str) -> Dimension {
    mathcrab_core::lookup_unit_info(symbol).unwrap().dim
}

#[test]
fn affine_temperatures_evaluate_and_display_in_celsius_and_fahrenheit() {
    let mut env = Environment::new();
    let point = Expr::AffineQuantity {
        value: 20.0,
        unit: "°C".into(),
    };
    let value = env
        .exec(&Statement::Define {
            name: "T".into(),
            expr: point.clone(),
        })
        .unwrap();
    let Value::Quantity(q) = &value else {
        panic!("expected quantity");
    };
    assert!((q.value.re() - 293.15).abs() < 1e-12);
    assert!(q.is_point());
    assert_eq!(format_value(&value, &FormatOptions::default()), "20 °C");

    let added = env
        .eval(&Expr::Binary {
            op: BinOp::Add,
            lhs: Box::new(ident("T")),
            rhs: Box::new(mul(num(5.0), ident("K"))),
        })
        .unwrap();
    let Value::Quantity(q) = added else {
        panic!("expected point");
    };
    assert!((q.value.re() - 298.15).abs() < 1e-12);
    assert!(q.is_point());

    let fahrenheit = env
        .eval(&Expr::AffineQuantity {
            value: 60.0,
            unit: "°F".into(),
        })
        .unwrap();
    let Value::Quantity(q) = &fahrenheit else {
        panic!("expected quantity");
    };
    assert!((q.value.re() - 288.705_555_555_555_5).abs() < 1e-10);
    assert_eq!(
        format_value(&fahrenheit, &FormatOptions::default()),
        "60 °F"
    );
}

#[test]
fn stepped_range_with_units_evaluates_without_losing_step_or_display() {
    let env = Environment::new();
    let range = Expr::Range {
        start: Box::new(mul(num(0.0), ident("V"))),
        next: Some(Box::new(mul(num(0.1), ident("V")))),
        end: Box::new(mul(num(16.0), ident("V"))),
    };
    let Value::Range(range) = env.eval(&range).unwrap() else {
        panic!("expected range");
    };
    assert_eq!(range.len(), 161);
    assert!((range.start).abs() < 1e-15);
    assert!((range.step - 0.1).abs() < 1e-15);
    assert!((range.end - 16.0).abs() < 1e-15);
    assert_eq!(range.display.as_deref(), Some("V"));
    assert_eq!(range.dim, lookup_unit_dim("V"));
    let last = range.element(160).unwrap();
    let Value::Quantity(last) = last else {
        panic!("expected quantity");
    };
    assert!((last.value.re() - 16.0).abs() < 1e-12);
}
