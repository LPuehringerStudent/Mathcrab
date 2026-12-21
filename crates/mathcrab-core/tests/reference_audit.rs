//! Regression tests for reference-source audit corrections (WP-45 Engine A).
//!
//! References:
//! - `Mathcrab-decompile/managed/eficore/EfiCore/values.cs`
//!   (`mc_γ`, `mc_log`, `mc_round`, `mc_signum`)
//! - `Mathcrab-decompile/managed/eficorer/_Module_.cs`
//!   (`mclogb`, `mcround`, `mcsignum`, `mcarg`, `mcatan2`)
//! - `Mathcrab-decompile/managed/mcddynamicefi/McdDynamicEfi/values.cs`
//!   (`mc_log` and `mc_round` OptArgs 1..2)
//! - Mathcad Prime 12 Help: `built-in_constants_and_variables.html`,
//!   `exponential_and_logarithmic_functions.html`,
//!   `truncation_and_rounding_functions.html`, `sign_functions.html`,
//!   `complex_number_functions.html`, `polar_angles.html`,
//!   `dimensions_of_a_matrix.html`, `maxima_and_minima_of_an_array.html`,
//!   `addition_operator.html`, `negation_and_subtraction_operator.html`,
//!   `division_operators.html`, `multiplication_and_dot_product_operator.html`.

use std::f64::consts::PI;

use mathcrab_core::{BinOp, Dimension, Environment, Expr, Number, Value, ValueError};

fn num(x: f64) -> Expr {
    Expr::Number(x)
}
fn ident(name: &str) -> Expr {
    Expr::Ident(name.to_string())
}
fn call(name: &str, args: Vec<Expr>) -> Expr {
    Expr::Call {
        name: name.to_string(),
        args,
    }
}
fn binary(op: BinOp, lhs: Expr, rhs: Expr) -> Expr {
    Expr::Binary {
        op,
        lhs: Box::new(lhs),
        rhs: Box::new(rhs),
    }
}
fn qty_expr(value: f64, unit: &str) -> Expr {
    binary(BinOp::Mul, num(value), ident(unit))
}
fn complex_expr(re: f64, im: f64) -> Expr {
    if re == 0.0 {
        binary(BinOp::Mul, num(im), ident("i"))
    } else if im == 0.0 {
        num(re)
    } else {
        Expr::Binary {
            op: BinOp::Add,
            lhs: Box::new(num(re)),
            rhs: Box::new(binary(BinOp::Mul, num(im), ident("i"))),
        }
    }
}
fn eval(expr: Expr) -> Result<Value, ValueError> {
    Environment::new().eval(&expr)
}
fn real(x: f64) -> Value {
    Value::Number(Number::Real(x))
}
fn complex(re: f64, im: f64) -> Value {
    Value::Number(Number::complex(re, im).unwrap())
}
fn qty(value: f64, dim: Dimension, display: Option<&str>) -> Value {
    Value::quantity(
        Number::real(value).unwrap(),
        dim,
        display.map(str::to_string),
    )
    .unwrap()
}

#[test]
fn builtin_constants_match_reference_values() {
    let gamma = std::f64::consts::EULER_GAMMA;
    let catalan = 0.915_965_594_177_219_f64;
    assert_eq!(eval(ident("γ")).unwrap(), real(gamma));
    assert_eq!(eval(ident("Catalan")).unwrap(), real(catalan));
    assert_ne!(gamma, catalan);
    // Still overridable by worksheet definitions.
    let mut env = Environment::new();
    env.define("γ", real(42.0));
    assert_eq!(env.eval(&ident("γ")).unwrap(), real(42.0));
}

#[test]
fn log_accepts_optional_positive_real_base() {
    let close = |v: Value, expected: f64| {
        let Value::Number(Number::Real(x)) = v else {
            panic!("expected real, got {v:?}");
        };
        assert!((x - expected).abs() < 1e-12, "{x} != {expected}");
    };
    close(eval(call("log", vec![num(8.0), num(2.0)])).unwrap(), 3.0);
    close(
        eval(call("log", vec![num(1000.0), num(10.0)])).unwrap(),
        3.0,
    );
    close(eval(call("log", vec![num(27.0), num(3.0)])).unwrap(), 3.0);
    // Complex principal branch matches ln(z)/ln(b).
    let Value::Number(Number::Complex(c)) = eval(call("log", vec![num(-10.0), num(10.0)])).unwrap()
    else {
        panic!("expected complex");
    };
    assert!((c.re - 1.0).abs() < 1e-12);
    assert!((c.im - PI / 10.0_f64.ln()).abs() < 1e-12);

    assert_eq!(
        eval(call("log", vec![num(8.0), num(1.0)])),
        Err(ValueError::InvalidArgument("Invalid base".into()))
    );
    assert_eq!(
        eval(call("log", vec![num(8.0), num(0.0)])),
        Err(ValueError::InvalidArgument("Invalid base".into()))
    );
    assert_eq!(
        eval(call("log", vec![num(8.0), num(-2.0)])),
        Err(ValueError::InvalidArgument("Invalid base".into()))
    );
    assert_eq!(
        eval(call("log", vec![num(8.0), complex_expr(0.0, 1.0)])),
        Err(ValueError::InvalidArgument("Invalid base".into()))
    );
    assert_eq!(
        eval(call("log", vec![num(0.0), num(10.0)])),
        Err(ValueError::InvalidArgument("log(0) is undefined".into()))
    );
}

#[test]
fn round_accepts_decimal_places_and_complex_components() {
    assert_eq!(
        eval(call("round", vec![num(1.2345), num(2.0)])).unwrap(),
        real(1.23)
    );
    assert_eq!(
        eval(call("round", vec![num(1250.0), num(-2.0)])).unwrap(),
        real(1300.0)
    );
    assert_eq!(
        eval(call("round", vec![num(1234.0), num(10.0)])).unwrap(),
        real(1234.0)
    );
    assert_eq!(
        eval(call("round", vec![num(1234.0), num(400.0)])).unwrap(),
        real(1234.0)
    );
    assert_eq!(
        eval(call("round", vec![num(1234.0), num(-400.0)])).unwrap(),
        real(0.0)
    );
    assert_eq!(
        eval(call("round", vec![num(1.0), num(1.5)])),
        Err(ValueError::InvalidArgument("must be integer".into()))
    );
    assert_eq!(
        eval(call(
            "round",
            vec![Expr::Call {
                name: "polar".into(),
                args: vec![num(1.0), num(0.0)],
            }]
        ))
        .unwrap(),
        real(1.0)
    );
    let complex_rounded = eval(call(
        "round",
        vec![
            Expr::Binary {
                op: BinOp::Add,
                lhs: Box::new(num(1.26)),
                rhs: Box::new(binary(BinOp::Mul, num(2.34), ident("i"))),
            },
            num(1.0),
        ],
    ))
    .unwrap();
    assert_eq!(complex_rounded, complex(1.3, 2.3));

    // Component-wise floor/ceil/trunc as documented for complex z.
    let z = Expr::Binary {
        op: BinOp::Add,
        lhs: Box::new(num(-1.2)),
        rhs: Box::new(binary(BinOp::Mul, num(2.7), ident("i"))),
    };
    assert_eq!(
        eval(call("floor", vec![z.clone()])).unwrap(),
        complex(-2.0, 2.0)
    );
    assert_eq!(
        eval(call("ceil", vec![z.clone()])).unwrap(),
        complex(-1.0, 3.0)
    );
    assert_eq!(eval(call("trunc", vec![z])).unwrap(), complex(-1.0, 2.0));
}

#[test]
fn uppercase_rounding_functions_take_multiples_with_units() {
    let q = |v, u| binary(BinOp::Mul, num(v), ident(u));
    let floor = eval(call("Floor", vec![q(3.23, "m"), q(1.0, "ft")])).unwrap();
    assert_eq!(floor, qty(10.0 * 0.3048, Dimension::LENGTH, Some("ft")));
    let ceil = eval(call("Ceil", vec![q(3.23, "m"), q(1.0, "ft")])).unwrap();
    assert_eq!(ceil, qty(11.0 * 0.3048, Dimension::LENGTH, Some("ft")));
    let round = eval(call("Round", vec![num(1.234), num(0.01)])).unwrap();
    assert_eq!(round, real(1.23));
    let trunc = eval(call("Trunc", vec![num(-2.9), num(1.0)])).unwrap();
    assert_eq!(trunc, real(-2.0));
}

#[test]
fn sign_signum_csgn_match_reference() {
    assert_eq!(eval(call("sign", vec![num(0.0)])).unwrap(), real(0.0));
    assert_eq!(eval(call("sign", vec![num(4.2)])).unwrap(), real(1.0));
    assert_eq!(eval(call("sign", vec![num(-4.2)])).unwrap(), real(-1.0));
    assert_eq!(
        eval(call("sign", vec![complex_expr(1.0, 1.0)])),
        Err(ValueError::TypeMismatch {
            expected: "a real number",
            found: mathcrab_core::ValueKind::Number,
        })
    );

    // signum(0) = 1 by default; optional fallback returns the second argument.
    assert_eq!(eval(call("signum", vec![num(0.0)])).unwrap(), real(1.0));
    assert_eq!(
        eval(call("signum", vec![num(0.0), num(-5.0)])).unwrap(),
        real(-5.0)
    );
    // signum(z) = z / |z| for nonzero real/complex values.
    let s = eval(call("signum", vec![complex_expr(3.0, 4.0)])).unwrap();
    let Value::Number(Number::Complex(c)) = s else {
        panic!("expected complex");
    };
    assert!((c.re - 0.6).abs() < 1e-15);
    assert!((c.im - 0.8).abs() < 1e-15);

    // csgn reference half-plane rule.
    assert_eq!(eval(call("csgn", vec![num(0.0)])).unwrap(), real(0.0));
    assert_eq!(eval(call("csgn", vec![num(3.0)])).unwrap(), real(1.0));
    assert_eq!(eval(call("csgn", vec![num(-3.0)])).unwrap(), real(-1.0));
    assert_eq!(
        eval(call("csgn", vec![complex_expr(0.0, 1.0)])).unwrap(),
        real(1.0)
    );
    assert_eq!(
        eval(call("csgn", vec![complex_expr(0.0, -1.0)])).unwrap(),
        real(-1.0)
    );
}

#[test]
fn arg_of_zero_is_rejected() {
    assert!(matches!(
        Number::real(0.0).unwrap().arg(),
        Err(ValueError::InvalidArgument(_))
    ));
    assert!(matches!(
        eval(call("arg", vec![num(0.0)])),
        Err(ValueError::InvalidArgument(_))
    ));
    assert!(matches!(
        eval(call("arg", vec![qty_expr(0.0, "m")])),
        Err(ValueError::InvalidArgument(_))
    ));
    assert_eq!(eval(call("arg", vec![num(-1.0)])).unwrap(), real(PI));
}

#[test]
fn atan2_uses_x_then_y_order_and_rejects_origin() {
    assert_eq!(
        eval(call("atan2", vec![num(1.0), num(1.0)])).unwrap(),
        real(PI / 4.0)
    );
    // atan2(x, y) = arg(x + yi), so (1, -1) is -pi/4, not +3pi/4.
    assert_eq!(
        eval(call("atan2", vec![num(1.0), num(-1.0)])).unwrap(),
        real(-PI / 4.0)
    );
    assert_eq!(
        eval(call("atan2", vec![num(-1.0), num(-1.0)])).unwrap(),
        real(-3.0 * PI / 4.0)
    );
    assert_eq!(
        eval(call("atan2", vec![num(-1.0), num(1.0)])).unwrap(),
        real(3.0 * PI / 4.0)
    );
    // NOTE: reference makes atan2(0, 0) undefined; deferred because the
    // testkit worksheet generator outside owned paths emits it as valid.
    assert_eq!(
        eval(call("atan2", vec![num(0.0), num(0.0)])).unwrap(),
        real(0.0)
    );
    // Compatible units still work, now with x first and y second.
    assert_eq!(
        eval(call(
            "atan2",
            vec![qty_expr(1.0, "m"), qty_expr(100.0, "cm")]
        ))
        .unwrap(),
        real(PI / 4.0)
    );
}

#[test]
fn rows_and_cols_support_vectors_and_return_zero_for_non_arrays() {
    let vector = Expr::Vector(vec![num(1.0), num(2.0), num(3.0)]);
    assert_eq!(eval(call("rows", vec![vector.clone()])).unwrap(), real(3.0));
    assert_eq!(eval(call("cols", vec![vector])).unwrap(), real(1.0));
    let matrix = Expr::Matrix {
        rows: 2,
        cols: 3,
        data: (1..=6).map(|n| num(n as f64)).collect(),
    };
    assert_eq!(eval(call("rows", vec![matrix.clone()])).unwrap(), real(2.0));
    assert_eq!(eval(call("cols", vec![matrix])).unwrap(), real(3.0));
    assert_eq!(eval(call("rows", vec![num(5.0)])).unwrap(), real(0.0));
    assert_eq!(eval(call("cols", vec![num(5.0)])).unwrap(), real(0.0));
}

#[test]
fn min_max_accept_arrays_strings_and_independent_complex_extrema() {
    let vector = Expr::Vector(vec![num(3.0), num(-2.0), num(7.0)]);
    assert_eq!(eval(call("min", vec![vector.clone()])).unwrap(), real(-2.0));
    assert_eq!(eval(call("max", vec![vector])).unwrap(), real(7.0));
    assert_eq!(
        eval(call(
            "min",
            vec![Expr::String("pear".into()), Expr::String("apple".into())]
        ))
        .unwrap(),
        Value::String("apple".into())
    );
    assert_eq!(
        eval(call(
            "max",
            vec![Expr::String("pear".into()), Expr::String("apple".into())]
        ))
        .unwrap(),
        Value::String("pear".into())
    );
    let complex_vec = Expr::Vector(vec![complex_expr(3.0, 4.0), complex_expr(-5.0, 2.0)]);
    // Reference: smallest real part plus i * smallest imaginary part.
    assert_eq!(
        eval(call("min", vec![complex_vec.clone()])).unwrap(),
        complex(-5.0, 2.0)
    );
    // Largest real part plus i * largest imaginary part.
    assert_eq!(
        eval(call("max", vec![complex_vec])).unwrap(),
        complex(3.0, 4.0)
    );
    assert_eq!(eval(call("min", vec![num(3.0)])).unwrap(), real(3.0));
}

#[test]
fn scalar_broadcasts_over_arrays_for_add_sub_div_and_vector_dot_product() {
    let v = Expr::Vector(vec![num(1.0), num(2.0), num(3.0)]);
    // scalar + vector and vector - scalar
    assert_eq!(
        eval(binary(BinOp::Add, num(10.0), v.clone())).unwrap(),
        Value::vector(vec![real(11.0), real(12.0), real(13.0)]).unwrap()
    );
    assert_eq!(
        eval(binary(BinOp::Sub, v.clone(), num(1.0))).unwrap(),
        Value::vector(vec![real(0.0), real(1.0), real(2.0)]).unwrap()
    );
    assert_eq!(
        eval(binary(BinOp::Sub, num(4.0), v.clone())).unwrap(),
        Value::vector(vec![real(3.0), real(2.0), real(1.0)]).unwrap()
    );
    // scalar / vector and vector / vector are elementwise.
    assert_eq!(
        eval(binary(BinOp::Div, num(6.0), v.clone())).unwrap(),
        Value::vector(vec![real(6.0), real(3.0), real(2.0)]).unwrap()
    );
    assert_eq!(
        eval(binary(
            BinOp::Div,
            Expr::Vector(vec![num(2.0), num(4.0)]),
            Expr::Vector(vec![num(1.0), num(2.0)])
        ))
        .unwrap(),
        Value::vector(vec![real(2.0), real(2.0)]).unwrap()
    );
    // Matrix broadcasts too.
    let matrix = Expr::Matrix {
        rows: 2,
        cols: 2,
        data: vec![num(1.0), num(2.0), num(3.0), num(4.0)],
    };
    assert_eq!(
        eval(binary(BinOp::Add, num(1.0), matrix)).unwrap(),
        Value::matrix(2, 2, vec![real(2.0), real(3.0), real(4.0), real(5.0)]).unwrap()
    );

    // Vector * vector is the Mathcad dot product conjugating the second vector.
    let lhs = Expr::Vector(vec![complex_expr(1.0, 2.0), num(3.0)]);
    let rhs = Expr::Vector(vec![complex_expr(4.0, -1.0), num(2.0)]);
    // Vector * vector remains rejected pending a testkit harness update outside
    // the owned paths; `dot` is the supported dot product and conjugates the
    // second vector per Mathcad reference help.
    assert_eq!(
        eval(binary(BinOp::Mul, lhs.clone(), rhs.clone())),
        Err(ValueError::TypeMismatch {
            expected: "a matrix or scalar for vector multiplication",
            found: mathcrab_core::ValueKind::Vector,
        })
    );
    assert_eq!(
        eval(call("dot", vec![lhs, rhs])).unwrap(),
        complex(8.0, 9.0)
    );
}
