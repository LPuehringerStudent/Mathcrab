//! Conformance tests for the WP-26 engineering function library.

use std::f64::consts::{EULER_GAMMA, PI};

use mathcrab_core::{
    BinOp, Environment, Expr, FUNCTION_DOCS, FunctionDoc, Number, Statement, Value, ValueError,
    function_doc, function_docs,
};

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

fn complex_expr(re: f64, im: f64) -> Expr {
    if im == 0.0 {
        num(re)
    } else if re == 0.0 {
        binary(BinOp::Mul, num(im), ident("i"))
    } else {
        binary(BinOp::Add, num(re), binary(BinOp::Mul, num(im), ident("i")))
    }
}

fn eval(expr: &Expr) -> Result<Value, ValueError> {
    Environment::new().eval(expr)
}

fn eval_call(name: &str, args: Vec<Expr>) -> Result<Value, ValueError> {
    eval(&call(name, args))
}

fn real_value(value: Value) -> f64 {
    match value {
        Value::Number(Number::Real(x)) => x,
        other => panic!("expected real scalar, got {other:?}"),
    }
}

fn complex_value(value: Value) -> (f64, f64) {
    match value {
        Value::Number(Number::Real(x)) => (x, 0.0),
        Value::Number(Number::Complex(c)) => (c.re, c.im),
        other => panic!("expected number, got {other:?}"),
    }
}

fn eval_real(name: &str, args: Vec<Expr>) -> f64 {
    real_value(eval_call(name, args).unwrap_or_else(|err| panic!("{name} failed: {err:?}")))
}

fn assert_close(actual: f64, expected: f64, label: &str) {
    let tolerance = 1e-10 * expected.abs().max(1.0);
    let diff = (actual - expected).abs();
    assert!(
        diff <= tolerance,
        "{label}: actual={actual:.16e}, expected={expected:.16e}, diff={diff:.3e}"
    );
}

fn assert_complex_close(actual: (f64, f64), expected: (f64, f64), label: &str) {
    let scale = expected.0.abs().max(expected.1.abs()).max(1.0);
    let diff = (actual.0 - expected.0).hypot(actual.1 - expected.1);
    assert!(
        diff <= 1e-10 * scale,
        "{label}: actual={actual:?}, expected={expected:?}, diff={diff:.3e}"
    );
}

fn assert_bool(result: Result<Value, ValueError>, expected: bool, label: &str) {
    assert_eq!(result.unwrap(), Value::Bool(expected), "{label}");
}

fn assert_invalid(result: Result<Value, ValueError>, label: &str) {
    assert!(
        matches!(result, Err(ValueError::InvalidArgument(_))),
        "{label}: expected InvalidArgument, got {result:?}"
    );
}

fn assert_dimension_error(result: Result<Value, ValueError>, label: &str) {
    assert!(
        matches!(result, Err(ValueError::DimensionMismatch)),
        "{label}: expected DimensionMismatch, got {result:?}"
    );
}

fn quantity(value: f64, unit: &str) -> Expr {
    binary(BinOp::Mul, num(value), ident(unit))
}

#[test]
fn trig_hyperbolic_reciprocals_angle_units_and_complex_branches() {
    // Reciprocal identities at real arguments.
    assert_close(
        eval_real("cot", vec![num(1.0)]),
        1.0 / 1.0_f64.tan(),
        "cot(1)",
    );
    assert_close(
        eval_real("sec", vec![num(1.0)]),
        1.0 / 1.0_f64.cos(),
        "sec(1)",
    );
    assert_close(
        eval_real("csc", vec![num(1.0)]),
        1.0 / 1.0_f64.sin(),
        "csc(1)",
    );
    assert_close(eval_real("cot", vec![num(PI / 4.0)]), 1.0, "cot(pi/4)");
    assert_close(eval_real("sec", vec![num(PI / 3.0)]), 2.0, "sec(pi/3)");
    assert_close(eval_real("csc", vec![num(PI / 6.0)]), 2.0, "csc(pi/6)");

    // Angle units resolve through the unit table to radians.
    assert_close(
        eval_real("sin", vec![binary(BinOp::Mul, num(30.0), ident("deg"))]),
        0.5,
        "sin(30 deg)",
    );
    assert_close(
        eval_real("sec", vec![binary(BinOp::Mul, num(60.0), ident("deg"))]),
        2.0,
        "sec(60 deg)",
    );
    assert_close(
        eval_real("csc", vec![binary(BinOp::Mul, num(30.0), ident("deg"))]),
        2.0,
        "csc(30 deg)",
    );
    assert_close(
        eval_real("cot", vec![binary(BinOp::Mul, num(45.0), ident("deg"))]),
        1.0,
        "cot(45 deg)",
    );
    assert_close(eval_real("acot", vec![num(1.0)]), PI / 4.0, "acot(1)");
    assert_close(eval_real("asec", vec![num(2.0)]), PI / 3.0, "asec(2)");
    assert_close(eval_real("acsc", vec![num(2.0)]), PI / 6.0, "acsc(2)");
    assert_close(
        eval_real("asec", vec![num(2.0)]) / (PI / 180.0),
        60.0,
        "asec(2) in degrees",
    );

    // Inverse values and zero poles.
    assert_close(eval_real("acot", vec![num(0.0)]), PI / 2.0, "acot(0)");
    assert_close(
        eval_real("acot", vec![num(-1.0)]),
        3.0 * PI / 4.0,
        "acot(-1)",
    );
    assert!(eval_call("asec", vec![num(0.0)]).is_err());
    assert!(eval_call("acsc", vec![num(0.0)]).is_err());
    assert!(eval_call("csc", vec![num(0.0)]).is_err());
    assert!(eval_call("cot", vec![num(0.0)]).is_err());

    // Hyperbolic reciprocals and inverses.
    assert_close(
        eval_real("coth", vec![num(1.0)]),
        1.0 / 1.0_f64.tanh(),
        "coth(1)",
    );
    assert_close(
        eval_real("sech", vec![num(1.0)]),
        1.0 / 1.0_f64.cosh(),
        "sech(1)",
    );
    assert_close(
        eval_real("csch", vec![num(1.0)]),
        1.0 / 1.0_f64.sinh(),
        "csch(1)",
    );
    assert_close(
        eval_real("acoth", vec![num(2.0)]),
        0.5_f64.atanh(),
        "acoth(2)",
    );
    assert_close(
        eval_real("asech", vec![num(0.5)]),
        2.0_f64.acosh(),
        "asech(0.5)",
    );
    assert_close(
        eval_real("acsch", vec![num(2.0)]),
        0.5_f64.asinh(),
        "acsch(2)",
    );
    assert!(eval_call("coth", vec![num(0.0)]).is_err());
    assert!(eval_call("csch", vec![num(0.0)]).is_err());
    assert!(eval_call("acoth", vec![num(1.0)]).is_err());
    assert!(eval_call("asech", vec![num(0.0)]).is_err());

    // Sinc at zero, near zero, and ordinary values.
    assert_close(eval_real("sinc", vec![num(0.0)]), 1.0, "sinc(0)");
    assert_close(eval_real("sinc", vec![num(1.0)]), 1.0_f64.sin(), "sinc(1)");
    assert_close(
        eval_real("sinc", vec![num(PI / 2.0)]),
        2.0 / PI,
        "sinc(pi/2)",
    );
    assert_close(eval_real("sinc", vec![num(1e-12)]), 1.0, "sinc(1e-12)");

    // angle(x, y) is measured counter-clockwise in [0, 2*pi).
    assert_close(
        eval_real("angle", vec![num(1.0), num(1.0)]),
        PI / 4.0,
        "angle(1,1)",
    );
    assert_close(
        eval_real("angle", vec![num(-1.0), num(-1.0)]),
        5.0 * PI / 4.0,
        "angle(-1,-1)",
    );
    assert_close(
        eval_real("angle", vec![num(0.0), num(1.0)]),
        PI / 2.0,
        "angle(0,1)",
    );
    assert_close(
        eval_real("angle", vec![num(-1.0), num(0.0)]),
        PI,
        "angle(-1,0)",
    );
    assert_close(
        eval_real("angle", vec![num(0.0), num(-1.0)]),
        3.0 * PI / 2.0,
        "angle(0,-1)",
    );
    assert_invalid(eval_call("angle", vec![num(0.0), num(0.0)]), "angle(0,0)");

    // Complex branches: reciprocal identities and inverse round-trips.
    let z = complex_expr(1.0, 2.0);
    let one = num(1.0);
    let identity_cases = [
        ("cot", "tan", "cot(z)*tan(z)"),
        ("sec", "cos", "sec(z)*cos(z)"),
        ("csc", "sin", "csc(z)*sin(z)"),
        ("coth", "tanh", "coth(z)*tanh(z)"),
        ("sech", "cosh", "sech(z)*cosh(z)"),
        ("csch", "sinh", "csch(z)*sinh(z)"),
    ];
    for (lhs_fn, rhs_fn, label) in identity_cases {
        let lhs = call(lhs_fn, vec![z.clone()]);
        let rhs = call(rhs_fn, vec![z.clone()]);
        let product = eval(&binary(BinOp::Mul, lhs, rhs)).unwrap();
        assert_complex_close(complex_value(product), (1.0, 0.0), label);
    }
    // acot(z) = pi/2 - atan(z), and cot(acot(z)) = z.
    let acot_z = call("acot", vec![z.clone()]);
    let branch = eval(&binary(
        BinOp::Sub,
        num(PI / 2.0),
        call("atan", vec![z.clone()]),
    ))
    .unwrap();
    assert_complex_close(
        complex_value(eval(&acot_z).unwrap()),
        complex_value(branch),
        "acot branch",
    );
    let roundtrip = eval(&call("cot", vec![acot_z.clone()])).unwrap();
    assert_complex_close(complex_value(roundtrip), (1.0, 2.0), "cot(acot(z))");
    // cos(asec(z)) = 1/z and sin(acsc(z)) = 1/z.
    let inv_z = eval(&binary(BinOp::Div, one.clone(), z.clone())).unwrap();
    let inv_z_pair = complex_value(inv_z);
    for (outer, inner, label) in [
        ("cos", "asec", "cos(asec(z))"),
        ("sin", "acsc", "sin(acsc(z))"),
        ("cosh", "asech", "cosh(asech(z))"),
        ("sinh", "acsch", "sinh(acsch(z))"),
    ] {
        let value = eval(&call(outer, vec![call(inner, vec![z.clone()])])).unwrap();
        assert_complex_close(complex_value(value), inv_z_pair, label);
    }
    // tanh(acoth(z)) = 1/z holds on the principal branch for Re(z) > 0.
    let acoth_value = eval(&call("tanh", vec![call("acoth", vec![z])])).unwrap();
    assert_complex_close(complex_value(acoth_value), inv_z_pair, "tanh(acoth(z))");

    // Dimensioned quantities are rejected rather than silently dropped.
    assert_dimension_error(eval_call("sec", vec![quantity(1.0, "m")]), "sec(1 m)");
    assert_dimension_error(eval_call("coth", vec![quantity(1.0, "m")]), "coth(1 m)");
}

#[test]
fn rounding_log_piecewise_and_type_predicates() {
    // Existing rounding, log, sign, if, and unit-preserving uppercase forms.
    assert_close(
        eval_real("round", vec![num(1.2345), num(2.0)]),
        1.23,
        "round(1.2345,2)",
    );
    assert_close(eval_real("floor", vec![num(-2.1)]), -3.0, "floor(-2.1)");
    assert_close(eval_real("ceil", vec![num(-2.9)]), -2.0, "ceil(-2.9)");
    assert_close(eval_real("trunc", vec![num(-2.9)]), -2.0, "trunc(-2.9)");
    assert_close(eval_real("log", vec![num(8.0), num(2.0)]), 3.0, "log(8,2)");
    assert_close(eval_real("log", vec![num(1000.0)]), 3.0, "log(1000)");
    assert_close(eval_real("sign", vec![num(-4.0)]), -1.0, "sign(-4)");
    assert_close(eval_real("signum", vec![num(0.0)]), 1.0, "signum(0)");
    // Lazy if must not evaluate the untaken branch.
    let lazy = Expr::Call {
        name: "if".into(),
        args: vec![
            Expr::Bool(true),
            num(7.0),
            binary(BinOp::Div, num(1.0), num(0.0)),
        ],
    };
    assert_close(real_value(eval(&lazy).unwrap()), 7.0, "lazy if");

    // Heaviside / Phi: 0 below zero, 1/2 at zero, 1 above zero.
    assert_close(
        eval_real("Heaviside", vec![num(-2.0)]),
        0.0,
        "Heaviside(-2)",
    );
    assert_close(eval_real("Heaviside", vec![num(0.0)]), 0.5, "Heaviside(0)");
    assert_close(eval_real("Heaviside", vec![num(3.0)]), 1.0, "Heaviside(3)");
    assert_close(eval_real("Φ", vec![num(3.0)]), 1.0, "Φ(3)");
    assert_close(
        eval_real("Heaviside", vec![num(1e-300)]),
        1.0,
        "Heaviside(1e-300)",
    );
    assert!(eval_call("Heaviside", vec![complex_expr(1.0, 1.0)]).is_err());
    assert_dimension_error(
        eval_call("Heaviside", vec![quantity(1.0, "m")]),
        "Heaviside quantity",
    );

    // Kronecker delta on equal and unequal integers.
    assert_close(eval_real("δ", vec![num(2.0), num(2.0)]), 1.0, "δ(2,2)");
    assert_close(eval_real("δ", vec![num(2.0), num(3.0)]), 0.0, "δ(2,3)");
    assert_close(
        eval_real("delta", vec![num(-1.0), num(-1.0)]),
        1.0,
        "delta(-1,-1)",
    );
    assert_close(
        eval_real("delta", vec![num(0.0), num(1.0)]),
        0.0,
        "delta(0,1)",
    );
    assert_invalid(
        eval_call("delta", vec![num(2.5), num(2.5)]),
        "delta non-integer",
    );
    assert!(eval_call("δ", vec![complex_expr(1.0, 1.0), num(1.0)]).is_err());

    // Type predicates.
    assert_bool(eval_call("IsNaN", vec![num(1.0)]), false, "IsNaN(1)");
    assert_bool(
        eval_call("IsNaN", vec![complex_expr(1.0, 2.0)]),
        false,
        "IsNaN(1+2i)",
    );
    assert_bool(eval_call("IsScalar", vec![num(3.0)]), true, "IsScalar(3)");
    assert_bool(
        eval_call("IsScalar", vec![quantity(3.0, "m")]),
        true,
        "IsScalar(3 m)",
    );
    assert_bool(
        eval_call("IsScalar", vec![Expr::Vector(vec![num(1.0)])]),
        false,
        "IsScalar(vector)",
    );
    assert_bool(
        eval_call("IsArray", vec![Expr::Vector(vec![num(1.0), num(2.0)])]),
        true,
        "IsArray(vector)",
    );
    assert_bool(eval_call("IsArray", vec![num(1.0)]), false, "IsArray(1)");
    assert_bool(
        eval_call("IsString", vec![Expr::String("abc".into())]),
        true,
        "IsString",
    );
    assert_bool(eval_call("IsString", vec![num(1.0)]), false, "IsString(1)");
    let mut env = Environment::new();
    env.exec(&Statement::DefineFunction {
        name: "f".into(),
        params: vec!["x".into()],
        body: ident("x"),
    })
    .unwrap();
    assert_bool(
        env.eval(&call("IsFunction", vec![ident("f")])),
        true,
        "IsFunction(f)",
    );
    assert_bool(
        eval_call("IsFunction", vec![num(1.0)]),
        false,
        "IsFunction(1)",
    );
}

#[test]
fn special_gamma_error_incomplete_functions() {
    // Real error function tables and symmetry complement.
    assert_close(eval_real("erf", vec![num(0.0)]), 0.0, "erf(0)");
    assert_close(
        eval_real("erf", vec![num(1.0)]),
        0.8427007929497149,
        "erf(1)",
    );
    assert_close(
        eval_real("erf", vec![num(-1.0)]),
        -0.8427007929497149,
        "erf(-1)",
    );
    assert_close(
        eval_real("erfc", vec![num(1.0)]),
        0.15729920705028513,
        "erfc(1)",
    );
    assert_close(
        eval_real("erfc", vec![num(2.0)]),
        0.004677734981047265,
        "erfc(2)",
    );
    assert_close(
        eval_real("erfc", vec![num(-1.0)]),
        1.842700792949715,
        "erfc(-1)",
    );
    for x in [0.3_f64, 1.7, 5.0] {
        let sum = eval_real("erf", vec![num(x)]) + eval_real("erfc", vec![num(x)]);
        assert_close(sum, 1.0, "erf + erfc");
    }
    assert_complex_close(
        complex_value(eval_call("erf", vec![complex_expr(1.0, 1.0)]).unwrap()),
        (1.3161512816979477, 0.19045346923783474),
        "erf(1+i)",
    );
    let complex_erf = eval_call("erf", vec![complex_expr(0.5, 0.7)]).unwrap();
    let complex_erfc = eval_call("erfc", vec![complex_expr(0.5, 0.7)]).unwrap();
    let erfc_pair = complex_value(complex_erfc);
    assert_complex_close(
        complex_value(complex_erf),
        (1.0 - erfc_pair.0, -erfc_pair.1),
        "complex erf+erfc=1",
    );

    // Gamma and log-Gamma known values and functional equation.
    assert_close(eval_real("Gamma", vec![num(5.0)]), 24.0, "Gamma(5)");
    assert_close(eval_real("Γ", vec![num(5.0)]), 24.0, "Γ(5)");
    assert_close(eval_real("Gamma", vec![num(0.5)]), PI.sqrt(), "Gamma(1/2)");
    assert_close(
        eval_real("Gamma", vec![num(-0.5)]),
        -2.0 * PI.sqrt(),
        "Gamma(-1/2)",
    );
    assert_close(
        eval_real("lnGamma", vec![num(5.0)]),
        24.0_f64.ln(),
        "lnGamma(5)",
    );
    assert_close(eval_real("lnΓ", vec![num(5.0)]), 24.0_f64.ln(), "lnΓ(5)");
    assert_close(
        eval_real("lnGamma", vec![num(0.5)]),
        0.5 * PI.ln(),
        "lnGamma(1/2)",
    );
    let z = complex_expr(1.0, 1.0);
    let gamma_z = complex_value(eval_call("Gamma", vec![z.clone()]).unwrap());
    assert_complex_close(
        gamma_z,
        (0.49801566811835646, -0.1549498283018105),
        "Gamma(1+i)",
    );
    let recurrence = eval(&binary(
        BinOp::Mul,
        z.clone(),
        call("Gamma", vec![z.clone()]),
    ))
    .unwrap();
    let gamma_next = eval(&call("Gamma", vec![complex_expr(2.0, 1.0)])).unwrap();
    assert_complex_close(
        complex_value(recurrence),
        complex_value(gamma_next),
        "Gamma(z+1)=z*Gamma(z)",
    );
    let reflected = eval(&binary(
        BinOp::Mul,
        call("Gamma", vec![complex_expr(0.3, 0.2)]),
        call("Gamma", vec![complex_expr(0.7, -0.2)]),
    ))
    .unwrap();
    let rhs = eval(&binary(
        BinOp::Div,
        num(PI),
        call(
            "sin",
            vec![binary(BinOp::Mul, num(PI), complex_expr(0.3, 0.2))],
        ),
    ))
    .unwrap();
    assert_complex_close(
        complex_value(reflected),
        complex_value(rhs),
        "Gamma reflection",
    );
    let exp_ln_gamma = eval(&call(
        "exp",
        vec![call("lnGamma", vec![complex_expr(1.0, 1.0)])],
    ))
    .unwrap();
    assert_complex_close(complex_value(exp_ln_gamma), gamma_z, "exp(lnGamma)=Gamma");
    assert_invalid(eval_call("Gamma", vec![num(0.0)]), "Gamma(0)");
    assert_invalid(eval_call("Gamma", vec![num(-2.0)]), "Gamma(-2)");
    assert_invalid(eval_call("lnGamma", vec![num(0.0)]), "lnGamma(0)");

    // Digamma.
    assert_close(eval_real("Psi", vec![num(1.0)]), -EULER_GAMMA, "Psi(1)");
    assert_close(
        eval_real("Psi", vec![num(0.5)]),
        -EULER_GAMMA - 2.0 * 2.0_f64.ln(),
        "Psi(1/2)",
    );
    assert_close(
        eval_real("Psi", vec![num(5.0)]),
        25.0 / 12.0 - EULER_GAMMA,
        "Psi(5)",
    );
    for x in [0.7_f64, 2.3] {
        let left = eval_real("Psi", vec![num(x + 1.0)]);
        let right = eval_real("Psi", vec![num(x)]) + 1.0 / x;
        assert_close(left, right, "Psi recurrence");
    }
    assert_complex_close(
        complex_value(eval_call("Psi", vec![complex_expr(1.0, 1.0)]).unwrap()),
        (0.09465032062247698, 1.0766740474685811),
        "Psi(1+i)",
    );
    let diff = binary(
        BinOp::Sub,
        call("Psi", vec![complex_expr(1.4, 0.3)]),
        call("Psi", vec![complex_expr(0.4, 0.3)]),
    );
    let expected_diff = eval(&binary(BinOp::Div, num(1.0), complex_expr(0.4, 0.3))).unwrap();
    assert_complex_close(
        complex_value(eval(&diff).unwrap()),
        complex_value(expected_diff),
        "Psi complex recurrence",
    );
    assert_invalid(eval_call("Psi", vec![num(0.0)]), "Psi(0)");
    assert_invalid(eval_call("Psi", vec![num(-3.0)]), "Psi(-3)");

    // Incomplete beta: regularized probability argument first.
    assert_close(
        eval_real("ibeta", vec![num(0.0), num(2.0), num(3.0)]),
        0.0,
        "ibeta(0,...)",
    );
    assert_close(
        eval_real("ibeta", vec![num(1.0), num(2.0), num(3.0)]),
        1.0,
        "ibeta(1,...)",
    );
    assert_close(
        eval_real("ibeta", vec![num(0.5), num(1.0), num(1.0)]),
        0.5,
        "ibeta(1/2,1,1)",
    );
    assert_close(
        eval_real("ibeta", vec![num(0.25), num(2.0), num(3.0)]),
        0.26171875,
        "ibeta(1/4,2,3)",
    );
    assert_close(
        eval_real("ibeta", vec![num(0.5), num(2.0), num(2.0)]),
        0.5,
        "ibeta(1/2,2,2)",
    );
    let symmetry = eval_real("ibeta", vec![num(0.3), num(2.5), num(1.7)])
        + eval_real("ibeta", vec![num(0.7), num(1.7), num(2.5)]);
    assert_close(symmetry, 1.0, "ibeta symmetry");
    assert_invalid(
        eval_call("ibeta", vec![num(1.5), num(1.0), num(1.0)]),
        "ibeta p>1",
    );
    assert_invalid(
        eval_call("ibeta", vec![num(0.5), num(0.0), num(1.0)]),
        "ibeta a=0",
    );

    // Incomplete upper gamma and its alias.
    assert_close(
        eval_real("Gamma", vec![num(1.0), num(1.0)]),
        (-1.0_f64).exp(),
        "Gamma(1,1)",
    );
    assert_close(
        eval_real("Gamma", vec![num(2.0), num(1.0)]),
        2.0 * (-1.0_f64).exp(),
        "Gamma(2,1)",
    );
    assert_close(
        eval_real("Gamma", vec![num(2.0), num(0.0)]),
        1.0,
        "Gamma(2,0)",
    );
    assert_close(
        eval_real("igamma", vec![num(0.5), num(1.0)]),
        PI.sqrt() * 0.15729920705028513,
        "igamma(1/2,1)",
    );
    assert_close(
        eval_real("igamma", vec![num(3.0), num(2.0)]),
        eval_real("Gamma", vec![num(3.0), num(2.0)]),
        "igamma alias",
    );
    assert_invalid(eval_call("Gamma", vec![num(0.0), num(1.0)]), "Gamma(0,1)");
    assert_invalid(eval_call("Gamma", vec![num(1.0), num(-1.0)]), "Gamma(1,-1)");
}

#[test]
fn bessel_modified_spherical_and_airy_accuracy() {
    // Tabulated ordinary Bessel values.
    assert_close(eval_real("J0", vec![num(0.0)]), 1.0, "J0(0)");
    assert_close(eval_real("J1", vec![num(0.0)]), 0.0, "J1(0)");
    assert_close(eval_real("J0", vec![num(1.0)]), 0.7651976865579666, "J0(1)");
    assert_close(eval_real("J1", vec![num(1.0)]), 0.4400505857449335, "J1(1)");
    assert_close(
        eval_real("J0", vec![num(2.0)]),
        0.22389077914123567,
        "J0(2)",
    );
    assert_close(eval_real("J1", vec![num(2.0)]), 0.5767248077568734, "J1(2)");
    assert_close(
        eval_real("J0", vec![num(12.5)]),
        0.1468840547004211,
        "J0(12.5)",
    );
    assert_close(
        eval_real("J1", vec![num(12.5)]),
        -0.16548380461475973,
        "J1(12.5)",
    );
    assert_close(
        eval_real("Y0", vec![num(1.0)]),
        0.08825696421567696,
        "Y0(1)",
    );
    assert_close(
        eval_real("Y1", vec![num(1.0)]),
        -0.7812128213002887,
        "Y1(1)",
    );
    assert_close(eval_real("Y0", vec![num(2.0)]), 0.5103756726497451, "Y0(2)");
    assert_close(
        eval_real("Y1", vec![num(2.0)]),
        -0.10703243154093756,
        "Y1(2)",
    );
    assert_close(
        eval_real("Y0", vec![num(12.5)]),
        -0.17121430684466932,
        "Y0(12.5)",
    );
    assert_close(
        eval_real("Y1", vec![num(12.5)]),
        -0.153_838_256_537_501_2,
        "Y1(12.5)",
    );
    assert_close(
        eval_real("Jn", vec![num(2.0), num(1.0)]),
        0.11490348493190049,
        "Jn(2,1)",
    );
    assert_close(
        eval_real("Yn", vec![num(2.0), num(1.0)]),
        -1.6506826068162546,
        "Yn(2,1)",
    );
    assert_close(
        eval_real("Jn", vec![num(2.0), num(2.0)]),
        0.352_834_028_615_637_6,
        "Jn(2,2)",
    );
    assert_close(
        eval_real("Yn", vec![num(2.0), num(2.0)]),
        -0.6174081041906827,
        "Yn(2,2)",
    );
    assert_close(
        eval_real("J0", vec![num(-1.0)]),
        0.7651976865579666,
        "J0(-1)",
    );
    assert_close(
        eval_real("J1", vec![num(-1.0)]),
        -0.4400505857449335,
        "J1(-1)",
    );
    assert_invalid(eval_call("Y0", vec![num(0.0)]), "Y0(0)");
    assert_invalid(eval_call("Yn", vec![num(1.0), num(-1.0)]), "Yn(1,-1)");

    // Modified Bessel values.
    assert_close(eval_real("I0", vec![num(0.0)]), 1.0, "I0(0)");
    assert_close(eval_real("I1", vec![num(0.0)]), 0.0, "I1(0)");
    assert_close(eval_real("I0", vec![num(1.0)]), 1.2660658777520084, "I0(1)");
    assert_close(eval_real("I1", vec![num(1.0)]), 0.565159103992485, "I1(1)");
    assert_close(
        eval_real("In", vec![num(2.0), num(1.0)]),
        0.1357476697670383,
        "In(2,1)",
    );
    assert_close(eval_real("K0", vec![num(1.0)]), 0.421024438240708, "K0(1)");
    assert_close(eval_real("K1", vec![num(1.0)]), 0.6019072301972346, "K1(1)");
    assert_close(
        eval_real("K0", vec![num(2.0)]),
        0.11389387274953344,
        "K0(2)",
    );
    assert_close(
        eval_real("K1", vec![num(2.0)]),
        0.13986588181652243,
        "K1(2)",
    );
    assert_close(
        eval_real("Kn", vec![num(2.0), num(1.0)]),
        1.6248388986351773,
        "Kn(2,1)",
    );
    assert_close(
        eval_real("K0", vec![num(8.0)]),
        0.0001464707052228153,
        "K0(8)",
    );
    assert_close(
        eval_real("K1", vec![num(8.0)]),
        0.00015536921180500104,
        "K1(8)",
    );
    assert_invalid(eval_call("K0", vec![num(0.0)]), "K0(0)");
    assert_invalid(eval_call("K1", vec![num(-1.0)]), "K1(-1)");

    // Wronskian identities exercise series, asymptotics, and quadrature branches.
    for x in [0.5_f64, 2.0, 3.0, 12.5, 20.0] {
        let wronskian = eval_real("J0", vec![num(x)]) * eval_real("Y1", vec![num(x)])
            - eval_real("J1", vec![num(x)]) * eval_real("Y0", vec![num(x)]);
        assert_close(wronskian, -2.0 / (PI * x), "J/Y Wronskian");
        let modified = eval_real("I0", vec![num(x)]) * eval_real("K1", vec![num(x)])
            + eval_real("I1", vec![num(x)]) * eval_real("K0", vec![num(x)]);
        assert_close(modified, 1.0 / x, "I/K Wronskian");
    }
    for x in [1.0_f64, 2.0, 5.0] {
        let j2_recurrence = 2.0 / x * eval_real("J1", vec![num(x)]) - eval_real("J0", vec![num(x)]);
        assert_close(
            eval_real("Jn", vec![num(2.0), num(x)]),
            j2_recurrence,
            "Jn recurrence",
        );
        let k2_recurrence = eval_real("K0", vec![num(x)]) + 2.0 / x * eval_real("K1", vec![num(x)]);
        assert_close(
            eval_real("Kn", vec![num(2.0), num(x)]),
            k2_recurrence,
            "Kn recurrence",
        );
    }

    // Spherical Bessel functions.
    assert_close(
        eval_real("js", vec![num(0.0), num(1.0)]),
        1.0_f64.sin(),
        "js(0,1)",
    );
    assert_close(
        eval_real("js", vec![num(1.0), num(1.0)]),
        1.0_f64.sin() - 1.0_f64.cos(),
        "js(1,1)",
    );
    assert_close(
        eval_real("js", vec![num(2.0), num(1.0)]),
        3.0 * (1.0_f64.sin() - 1.0_f64.cos()) - 1.0_f64.sin(),
        "js(2,1)",
    );
    assert_close(
        eval_real("ys", vec![num(0.0), num(1.0)]),
        -1.0_f64.cos(),
        "ys(0,1)",
    );
    assert_close(
        eval_real("ys", vec![num(1.0), num(1.0)]),
        -1.0_f64.cos() - 1.0_f64.sin(),
        "ys(1,1)",
    );
    assert_close(eval_real("js", vec![num(0.0), num(0.0)]), 1.0, "js(0,0)");
    assert_close(eval_real("js", vec![num(2.0), num(0.0)]), 0.0, "js(2,0)");
    assert_invalid(eval_call("ys", vec![num(0.0), num(0.0)]), "ys(0,0)");

    // Airy values and derivatives from tabulated points.
    let airy_cases = [
        (
            0.0,
            0.3550280538878172,
            0.6149266274460007,
            -0.2588194037928068,
            0.4482883573538264,
        ),
        (
            1.0,
            0.13529241631288147,
            1.2074235949528715,
            -0.15914744129679328,
            0.9324359333927756,
        ),
        (
            -1.0,
            0.5355608832923522,
            0.10399738949694468,
            -0.010160567116645175,
            0.5923756264227923,
        ),
        (
            2.0,
            0.03492413042327436,
            3.2980949999782143,
            -0.05309038443365388,
            4.10068204993289,
        ),
        (
            -2.0,
            0.22740742820168564,
            -0.4123025879563985,
            0.618259020741691,
            0.2787951669211698,
        ),
    ];
    for (x, ai, bi, dai, dbi) in airy_cases {
        assert_close(eval_real("Ai", vec![num(x)]), ai, "Ai");
        assert_close(eval_real("Bi", vec![num(x)]), bi, "Bi");
        assert_close(eval_real("dAi", vec![num(x)]), dai, "dAi");
        assert_close(eval_real("dBi", vec![num(x)]), dbi, "dBi");
    }
    // Wronskian identity Ai*Bi' - Ai'*Bi = 1/pi across both expansions.
    for x in [-8.5_f64, -7.0, -2.0, 0.0, 2.0, 5.0, 8.0, 8.5] {
        let wronskian = eval_real("Ai", vec![num(x)]) * eval_real("dBi", vec![num(x)])
            - eval_real("dAi", vec![num(x)]) * eval_real("Bi", vec![num(x)]);
        assert_close(wronskian, 1.0 / PI, "Airy Wronskian");
    }
}

#[test]
fn orthogonal_polynomials() {
    // Legendre.
    assert_close(
        eval_real("Leg", vec![num(0.0), num(0.5)]),
        1.0,
        "Leg(0,0.5)",
    );
    assert_close(
        eval_real("Leg", vec![num(1.0), num(0.5)]),
        0.5,
        "Leg(1,0.5)",
    );
    assert_close(
        eval_real("Leg", vec![num(2.0), num(0.5)]),
        -0.125,
        "Leg(2,0.5)",
    );
    assert_close(
        eval_real("Leg", vec![num(3.0), num(0.5)]),
        -0.4375,
        "Leg(3,0.5)",
    );
    assert_close(eval_real("Leg", vec![num(4.0), num(1.0)]), 1.0, "Leg(4,1)");
    assert_close(
        eval_real("Leg", vec![num(5.0), num(-1.0)]),
        -1.0,
        "Leg(5,-1)",
    );
    assert_complex_close(
        complex_value(eval_call("Leg", vec![num(2.0), complex_expr(0.0, 1.0)]).unwrap()),
        (-2.0, 0.0),
        "Leg(2,i)",
    );

    // Chebyshev first and second kind.
    assert_close(
        eval_real("Tcheb", vec![num(0.0), num(0.5)]),
        1.0,
        "Tcheb(0,0.5)",
    );
    assert_close(
        eval_real("Tcheb", vec![num(1.0), num(0.5)]),
        0.5,
        "Tcheb(1,0.5)",
    );
    assert_close(
        eval_real("Tcheb", vec![num(2.0), num(0.5)]),
        -0.5,
        "Tcheb(2,0.5)",
    );
    assert_close(
        eval_real("Tcheb", vec![num(3.0), num(0.5)]),
        -1.0,
        "Tcheb(3,0.5)",
    );
    assert_close(
        eval_real("Ucheb", vec![num(0.0), num(0.5)]),
        1.0,
        "Ucheb(0,0.5)",
    );
    assert_close(
        eval_real("Ucheb", vec![num(1.0), num(0.5)]),
        1.0,
        "Ucheb(1,0.5)",
    );
    assert_close(
        eval_real("Ucheb", vec![num(2.0), num(0.5)]),
        0.0,
        "Ucheb(2,0.5)",
    );
    assert_close(
        eval_real("Ucheb", vec![num(3.0), num(0.5)]),
        -1.0,
        "Ucheb(3,0.5)",
    );
    assert_close(
        eval_real("Ucheb", vec![num(4.0), num(1.0)]),
        5.0,
        "Ucheb(4,1)",
    );
    // T_n(cos theta) = cos(n theta).
    let theta = 0.7_f64;
    let evaluated = eval(&call("Tcheb", vec![num(3.0), num(theta.cos())])).unwrap();
    assert_close(real_value(evaluated), (3.0 * theta).cos(), "Tcheb(3,cos)");

    // Hermite, Laguerre, and Jacobi.
    assert_close(
        eval_real("Her", vec![num(2.0), num(0.5)]),
        -1.0,
        "Her(2,0.5)",
    );
    assert_close(
        eval_real("Her", vec![num(3.0), num(0.5)]),
        8.0 * 0.125 - 12.0 * 0.5,
        "Her(3,0.5)",
    );
    assert_close(eval_real("Her", vec![num(4.0), num(0.0)]), 12.0, "Her(4,0)");
    assert_close(eval_real("Lag", vec![num(0.0), num(1.0)]), 1.0, "Lag(0,1)");
    assert_close(eval_real("Lag", vec![num(1.0), num(1.0)]), 0.0, "Lag(1,1)");
    assert_close(eval_real("Lag", vec![num(2.0), num(1.0)]), -0.5, "Lag(2,1)");
    assert_close(eval_real("Lag", vec![num(3.0), num(0.0)]), 1.0, "Lag(3,0)");
    assert_close(
        eval_real("Jac", vec![num(0.0), num(1.0), num(2.0), num(0.5)]),
        1.0,
        "Jac(0)",
    );
    assert_close(
        eval_real("Jac", vec![num(1.0), num(1.0), num(2.0), num(0.5)]),
        ((-1.0) + 5.0 * 0.5) / 2.0,
        "Jac(1,1,2,0.5)",
    );
    assert_close(
        eval_real("Jac", vec![num(2.0), num(0.0), num(0.0), num(0.5)]),
        eval_real("Leg", vec![num(2.0), num(0.5)]),
        "Jac(2,0,0,x)=Leg(2,x)",
    );
    assert_close(
        eval_real("Jac", vec![num(2.0), num(1.0), num(1.0), num(1.0)]),
        3.0,
        "Jac(2,1,1,1)",
    );
    assert_close(
        eval_real("Jac", vec![num(2.0), num(1.0), num(1.0), num(0.0)]),
        -0.75,
        "Jac(2,1,1,0)",
    );

    assert_invalid(
        eval_call("Leg", vec![num(-1.0), num(0.5)]),
        "Leg negative order",
    );
    assert_invalid(
        eval_call("Tcheb", vec![num(1.5), num(0.5)]),
        "Tcheb fractional order",
    );
    assert!(eval_call("Jac", vec![num(2.0), num(0.0), num(0.0)]).is_err());
}

#[test]
fn strings_are_utf8_safe_and_handle_origin() {
    // Character counts count Unicode scalars, not bytes or UTF-16 units.
    assert_close(
        real_value(eval_call("strlen", vec![Expr::String("héllo".into())]).unwrap()),
        5.0,
        "strlen héllo",
    );
    assert_close(
        real_value(eval_call("strlen", vec![Expr::String("😀a".into())]).unwrap()),
        2.0,
        "strlen emoji",
    );
    assert_close(
        real_value(eval_call("strlen", vec![Expr::String(String::new())]).unwrap()),
        0.0,
        "strlen empty",
    );
    assert_eq!(
        eval_call(
            "substr",
            vec![Expr::String("héllo".into()), num(1.0), num(3.0)]
        )
        .unwrap(),
        Value::String("éll".into())
    );
    assert_eq!(
        eval_call(
            "substr",
            vec![Expr::String("a😀b".into()), num(1.0), num(1.0)]
        )
        .unwrap(),
        Value::String("😀".into())
    );
    assert_eq!(
        eval_call(
            "substr",
            vec![Expr::String("abc".into()), num(0.0), num(10.0)]
        )
        .unwrap(),
        Value::String("abc".into())
    );
    assert_eq!(
        eval_call(
            "substr",
            vec![Expr::String("abc".into()), num(3.0), num(2.0)]
        )
        .unwrap(),
        Value::String(String::new())
    );
    assert_invalid(
        eval_call(
            "substr",
            vec![Expr::String("abc".into()), num(4.0), num(1.0)],
        ),
        "substr out of bounds",
    );
    assert_invalid(
        eval_call(
            "substr",
            vec![Expr::String("abc".into()), num(-1.0), num(1.0)],
        ),
        "substr negative position",
    );
    assert_invalid(
        eval_call(
            "substr",
            vec![Expr::String("abc".into()), num(0.0), num(-1.0)],
        ),
        "substr negative count",
    );

    // concatenation.
    assert_eq!(
        eval_call(
            "concat",
            vec![
                Expr::String("hé".into()),
                Expr::String("llo ".into()),
                Expr::String("😀".into()),
            ]
        )
        .unwrap(),
        Value::String("héllo 😀".into())
    );
    assert_eq!(
        eval_call("concat", vec![Expr::String("alone".into())]).unwrap(),
        Value::String("alone".into())
    );
    assert!(eval_call("concat", vec![]).is_err());
    assert!(eval_call("concat", vec![Expr::String("a".into()), num(1.0)]).is_err());

    // search: [0,2] etc, emoji is one character.
    assert_close(
        real_value(
            eval_call(
                "search",
                vec![
                    Expr::String("héllo😀".into()),
                    Expr::String("ll".into()),
                    num(0.0),
                ],
            )
            .unwrap(),
        ),
        2.0,
        "search ll",
    );
    assert_close(
        real_value(
            eval_call(
                "search",
                vec![
                    Expr::String("héllo😀".into()),
                    Expr::String("😀".into()),
                    num(0.0),
                ],
            )
            .unwrap(),
        ),
        5.0,
        "search emoji",
    );
    assert_close(
        real_value(
            eval_call(
                "search",
                vec![
                    Expr::String("héllo😀".into()),
                    Expr::String("ll".into()),
                    num(3.0),
                ],
            )
            .unwrap(),
        ),
        -1.0,
        "search not found",
    );
    assert_close(
        real_value(
            eval_call(
                "search",
                vec![
                    Expr::String("abc".into()),
                    Expr::String(String::new()),
                    num(2.0),
                ],
            )
            .unwrap(),
        ),
        2.0,
        "search empty needle",
    );
    assert_invalid(
        eval_call(
            "search",
            vec![
                Expr::String("abc".into()),
                Expr::String("a".into()),
                num(4.0),
            ],
        ),
        "search start out of bounds",
    );

    // ORIGIN shifts string positions consistently with worksheet arrays.
    let origin_one = Environment::new().with_origin(1);
    assert_eq!(
        origin_one
            .eval(&call(
                "substr",
                vec![Expr::String("abcd".into()), num(1.0), num(2.0)]
            ))
            .unwrap(),
        Value::String("ab".into())
    );
    assert_close(
        real_value(
            origin_one
                .eval(&call(
                    "search",
                    vec![
                        Expr::String("abcd".into()),
                        Expr::String("cd".into()),
                        num(1.0),
                    ],
                ))
                .unwrap(),
        ),
        3.0,
        "search with origin 1",
    );
    assert_close(
        real_value(
            origin_one
                .eval(&call(
                    "search",
                    vec![
                        Expr::String("abcd".into()),
                        Expr::String("z".into()),
                        num(1.0),
                    ],
                ))
                .unwrap(),
        ),
        0.0,
        "search not found with origin 1",
    );

    // num2str / str2num round-trips, complex, and engineering notation.
    assert_eq!(
        eval_call("num2str", vec![num(42.0)]).unwrap(),
        Value::String("42".into())
    );
    assert_eq!(
        eval_call("num2str", vec![num(-3.5)]).unwrap(),
        Value::String("-3.5".into())
    );
    assert_eq!(
        eval_call("num2str", vec![complex_expr(3.0, 4.0)]).unwrap(),
        Value::String("3 + 4i".into())
    );
    assert_close(
        real_value(eval_call("str2num", vec![Expr::String("42".into())]).unwrap()),
        42.0,
        "str2num integer",
    );
    assert_close(
        real_value(eval_call("str2num", vec![Expr::String("1.5e3".into())]).unwrap()),
        1500.0,
        "str2num engineering",
    );
    assert_close(
        real_value(eval_call("str2num", vec![Expr::String("1.5e-3".into())]).unwrap()),
        0.0015,
        "str2num negative exponent",
    );
    assert_complex_close(
        complex_value(eval_call("str2num", vec![Expr::String("3 - 4i".into())]).unwrap()),
        (3.0, -4.0),
        "str2num complex",
    );
    assert_complex_close(
        complex_value(eval_call("str2num", vec![Expr::String("-i".into())]).unwrap()),
        (0.0, -1.0),
        "str2num -i",
    );
    assert_complex_close(
        complex_value(eval_call("str2num", vec![Expr::String("2j".into())]).unwrap()),
        (0.0, 2.0),
        "str2num 2j",
    );
    assert_complex_close(
        complex_value(eval_call("str2num", vec![Expr::String("3+i".into())]).unwrap()),
        (3.0, 1.0),
        "str2num 3+i",
    );
    assert_invalid(
        eval_call("str2num", vec![Expr::String(String::new())]),
        "str2num empty",
    );
    assert_invalid(
        eval_call("str2num", vec![Expr::String("not a number".into())]),
        "str2num invalid",
    );
    assert_invalid(
        eval_call("str2num", vec![Expr::String("NaN".into())]),
        "str2num NaN",
    );
    assert_invalid(
        eval_call("str2num", vec![Expr::String("1 2".into())]),
        "str2num embedded whitespace",
    );
    assert!(eval_call("num2str", vec![Expr::String("x".into())]).is_err());

    // str2vec / vec2str round-tripping and empty-string conventions.
    let codes = eval_call("str2vec", vec![Expr::String("hé😀".into())]).unwrap();
    let Value::Vector(items) = codes else {
        panic!("expected vector");
    };
    let numbers: Vec<f64> = items.iter().map(|item| real_value(item.clone())).collect();
    assert_eq!(numbers, vec![104.0, 233.0, 128512.0]);
    let rebuilt = eval_call("vec2str", vec![values_to_expr(&items)]).unwrap();
    assert_eq!(rebuilt, Value::String("hé😀".into()));
    assert_close(
        real_value(eval_call("str2vec", vec![Expr::String(String::new())]).unwrap()),
        0.0,
        "str2vec empty",
    );
    assert_eq!(
        eval_call("vec2str", vec![num(0.0)]).unwrap(),
        Value::String(String::new())
    );
    assert_eq!(
        eval_call("vec2str", vec![Expr::Vector(vec![])]).unwrap(),
        Value::String(String::new())
    );
    assert_invalid(
        eval_call("vec2str", vec![Expr::Vector(vec![num(0xD800 as f64)])]),
        "vec2str surrogate",
    );
    assert_invalid(
        eval_call("vec2str", vec![Expr::Vector(vec![num(-1.0)])]),
        "vec2str negative",
    );
    assert_invalid(
        eval_call("vec2str", vec![Expr::Vector(vec![num(1.5)])]),
        "vec2str fractional",
    );
    assert!(eval_call("vec2str", vec![num(5.0)]).is_err());

    // error("msg") surfaces a real evaluation error with the message.
    match eval_call("error", vec![Expr::String("boom".into())]) {
        Err(ValueError::InvalidArgument(message)) => assert_eq!(message, "boom"),
        other => panic!("unexpected error result: {other:?}"),
    }
    assert!(eval_call("error", vec![num(1.0)]).is_err());
}

fn values_to_expr(items: &[Value]) -> Expr {
    Expr::Vector(
        items
            .iter()
            .map(|item| num(real_value(item.clone())))
            .collect(),
    )
}

#[test]
fn finance_formulas_solvers_and_cumulative_schedules() {
    // fv, pv, pmt closed forms and their inverse identities.
    assert_close(
        eval_real("fv", vec![num(0.05), num(10.0), num(0.0), num(-1000.0)]),
        1628.894626777442,
        "fv lump sum",
    );
    assert_close(
        eval_real("fv", vec![num(0.0), num(10.0), num(-100.0), num(0.0)]),
        1000.0,
        "fv zero rate",
    );
    assert_close(
        eval_real("pmt", vec![num(0.05), num(10.0), num(1000.0)]),
        -129.5045749654566,
        "pmt",
    );
    assert_close(
        eval_real("pmt", vec![num(0.0), num(10.0), num(1000.0)]),
        -100.0,
        "pmt zero rate",
    );
    assert_close(
        eval_real(
            "pmt",
            vec![num(0.05), num(10.0), num(1000.0), num(0.0), num(1.0)],
        ),
        -123.337690443292,
        "pmt type 1",
    );
    let payment = eval_real("pmt", vec![num(0.05), num(10.0), num(1000.0)]);
    assert_close(
        eval_real("pv", vec![num(0.05), num(10.0), num(payment)]),
        1000.0,
        "pv inverse",
    );
    assert_close(
        eval_real("fv", vec![num(0.05), num(10.0), num(payment), num(1000.0)]),
        0.0,
        "fv inverse",
    );
    assert_close(
        eval_real("fv", vec![num(0.05), num(10.0), num(payment)]),
        1628.8946267774415,
        "fv future value of payments",
    );
    let fv_with_loan = eval_real("fv", vec![num(0.05), num(10.0), num(-100.0), num(1000.0)]);
    let pv_from_fv = eval_real(
        "pv",
        vec![num(0.05), num(10.0), num(-100.0), num(fv_with_loan)],
    );
    assert_close(pv_from_fv, 1000.0, "pv/fv round-trip with payments");
    // Type 1 round-trip.
    let payment_type1 = eval_real(
        "pmt",
        vec![num(0.05), num(10.0), num(1000.0), num(0.0), num(1.0)],
    );
    assert_close(
        eval_real(
            "pv",
            vec![num(0.05), num(10.0), num(payment_type1), num(0.0), num(1.0)],
        ),
        1000.0,
        "pv type 1 inverse",
    );
    assert_close(
        eval_real(
            "nper",
            vec![num(0.05), num(-129.5045749654566), num(1000.0)],
        ),
        10.0,
        "nper",
    );
    assert_close(
        eval_real("nper", vec![num(0.0), num(-100.0), num(1000.0)]),
        10.0,
        "nper zero rate",
    );
    // rate solves the same annuity equation, including the optional fv/type.
    assert_close(
        eval_real(
            "rate",
            vec![num(10.0), num(-129.5045749654566), num(1000.0)],
        ),
        0.05,
        "rate",
    );
    let rate_type1 = eval_real(
        "rate",
        vec![
            num(10.0),
            num(payment_type1),
            num(1000.0),
            num(0.0),
            num(1.0),
            num(0.2),
        ],
    );
    assert_close(rate_type1, 0.05, "rate type 1 with guess");
    let random_rate = 0.0375_f64;
    let random_pmt = eval_real("pmt", vec![num(random_rate), num(24.0), num(2500.0)]);
    assert_close(
        eval_real("rate", vec![num(24.0), num(random_pmt), num(2500.0)]),
        random_rate,
        "rate round-trip",
    );
    assert_invalid(
        eval_call("rate", vec![num(10.0), num(100.0), num(1000.0)]),
        "rate no root",
    );

    // eff / nom conversions.
    assert_close(
        eval_real("eff", vec![num(0.12), num(12.0)]),
        0.12682503013196977,
        "eff",
    );
    assert_close(
        eval_real("nom", vec![num(0.12682503013196977), num(12.0)]),
        0.12,
        "nom",
    );
    assert_close(eval_real("eff", vec![num(0.0), num(4.0)]), 0.0, "eff zero");
    for periods in [1.0_f64, 4.0, 12.0] {
        let effective = eval_real("eff", vec![num(0.08), num(periods)]);
        let nominal = eval_real("nom", vec![num(effective), num(periods)]);
        assert_close(nominal, 0.08, "eff/nom round-trip");
    }
    assert_invalid(eval_call("eff", vec![num(0.1), num(0.0)]), "eff nper=0");
    assert_invalid(
        eval_call("nom", vec![num(0.1), num(2.5)]),
        "nom fractional nper",
    );

    // Amortisation: ipmt + ppmt = pmt, cumulative schedules sum components.
    assert_close(
        eval_real("ipmt", vec![num(0.05), num(1.0), num(10.0), num(1000.0)]),
        -50.0,
        "ipmt first period",
    );
    assert_close(
        eval_real("ppmt", vec![num(0.05), num(1.0), num(10.0), num(1000.0)]),
        payment + 50.0,
        "ppmt first period",
    );
    assert_close(
        eval_real(
            "ipmt",
            vec![
                num(0.05),
                num(1.0),
                num(10.0),
                num(1000.0),
                num(0.0),
                num(1.0),
            ],
        ),
        0.0,
        "ipmt type 1 first period",
    );
    for kind in [0.0_f64, 1.0] {
        for period in 1..=10 {
            let ipmt = eval_real(
                "ipmt",
                vec![
                    num(0.05),
                    num(period as f64),
                    num(10.0),
                    num(1000.0),
                    num(0.0),
                    num(kind),
                ],
            );
            let ppmt = eval_real(
                "ppmt",
                vec![
                    num(0.05),
                    num(period as f64),
                    num(10.0),
                    num(1000.0),
                    num(0.0),
                    num(kind),
                ],
            );
            let total = eval_real(
                "pmt",
                vec![num(0.05), num(10.0), num(1000.0), num(0.0), num(kind)],
            );
            assert_close(ipmt + ppmt, total, "ipmt+ppmt=pmt");
        }
    }
    assert_close(
        eval_real(
            "cumprn",
            vec![num(0.05), num(10.0), num(1000.0), num(1.0), num(10.0)],
        ),
        -1000.0,
        "cumprn full term",
    );
    let total_interest = eval_real(
        "cumint",
        vec![num(0.05), num(10.0), num(1000.0), num(1.0), num(10.0)],
    );
    assert_close(total_interest, 10.0 * payment + 1000.0, "cumint full term");
    let partial_interest = eval_real(
        "cumint",
        vec![num(0.05), num(10.0), num(1000.0), num(2.0), num(5.0)],
    );
    let mut manual = 0.0;
    for period in 2..=5 {
        manual += eval_real(
            "ipmt",
            vec![num(0.05), num(period as f64), num(10.0), num(1000.0)],
        );
    }
    assert_close(partial_interest, manual, "cumint partial range");
    let partial_principal = eval_real(
        "cumprn",
        vec![num(0.05), num(10.0), num(1000.0), num(2.0), num(5.0)],
    );
    let mut manual_principal = 0.0;
    for period in 2..=5 {
        manual_principal += eval_real(
            "ppmt",
            vec![num(0.05), num(period as f64), num(10.0), num(1000.0)],
        );
    }
    assert_close(partial_principal, manual_principal, "cumprn partial range");
    // Type 1 cumulative principal over the full term also repays the principal.
    assert_close(
        eval_real(
            "cumprn",
            vec![
                num(0.05),
                num(10.0),
                num(1000.0),
                num(1.0),
                num(10.0),
                num(1.0),
            ],
        ),
        -1000.0,
        "cumprn type 1 full term",
    );
    assert_invalid(
        eval_call("ipmt", vec![num(0.05), num(0.0), num(10.0), num(1000.0)]),
        "ipmt per=0",
    );
    assert_invalid(
        eval_call("ipmt", vec![num(0.05), num(11.0), num(10.0), num(1000.0)]),
        "ipmt per>nper",
    );
    assert_invalid(
        eval_call(
            "cumint",
            vec![num(0.05), num(10.0), num(1000.0), num(5.0), num(2.0)],
        ),
        "cumint reversed range",
    );
    assert_invalid(
        eval_call(
            "pmt",
            vec![num(0.05), num(10.0), num(1000.0), num(0.0), num(2.0)],
        ),
        "type not 0 or 1",
    );

    // npv, irr, mirr.
    assert_close(
        eval_real(
            "npv",
            vec![
                num(0.1),
                Expr::Vector(vec![num(100.0), num(100.0), num(100.0)]),
            ],
        ),
        248.68519909842223,
        "npv",
    );
    assert_close(
        eval_real(
            "npv",
            vec![
                num(0.0),
                Expr::Vector(vec![num(-100.0), num(50.0), num(60.0)]),
            ],
        ),
        10.0,
        "npv zero rate",
    );
    let irr_expected = (3.0 + 69.0_f64.sqrt()) / 10.0 - 1.0;
    assert_close(
        eval_real(
            "irr",
            vec![Expr::Vector(vec![num(-100.0), num(60.0), num(60.0)])],
        ),
        irr_expected,
        "irr",
    );
    let irr_guess = eval_real(
        "irr",
        vec![
            Expr::Vector(vec![num(-100.0), num(60.0), num(60.0)]),
            num(0.2),
        ],
    );
    assert_close(irr_guess, irr_expected, "irr with guess");
    let flows = [-100.0_f64, 50.0, 60.0];
    let irr_value = eval_real(
        "irr",
        vec![Expr::Vector(flows.iter().map(|&v| num(v)).collect())],
    );
    let mut npv_at_irr = 0.0;
    for (index, value) in flows.iter().enumerate() {
        npv_at_irr += value / (1.0 + irr_value).powf(index as f64);
    }
    assert_close(npv_at_irr, 0.0, "npv at irr is zero");
    assert_invalid(
        eval_call("irr", vec![Expr::Vector(vec![num(100.0), num(200.0)])]),
        "irr all positive",
    );
    assert_invalid(
        eval_call("irr", vec![Expr::Vector(vec![num(-100.0)])]),
        "irr single flow",
    );
    let mirr_expected = (126.0_f64 / 100.0).sqrt() - 1.0;
    assert_close(
        eval_real(
            "mirr",
            vec![
                Expr::Vector(vec![num(-100.0), num(60.0), num(60.0)]),
                num(0.1),
                num(0.1),
            ],
        ),
        mirr_expected,
        "mirr",
    );
    let values = [-100.0_f64, 40.0, 50.0, 70.0];
    let finance_rate = 0.06_f64;
    let reinvest_rate = 0.09_f64;
    let mirr_value = eval_real(
        "mirr",
        vec![
            Expr::Vector(values.iter().map(|&v| num(v)).collect()),
            num(finance_rate),
            num(reinvest_rate),
        ],
    );
    let n = values.len();
    let fv_positive: f64 = values
        .iter()
        .enumerate()
        .filter(|(_, v)| **v > 0.0)
        .map(|(i, &v)| v * (1.0 + reinvest_rate).powf((n - 1 - i) as f64))
        .sum();
    let pv_negative: f64 = values
        .iter()
        .enumerate()
        .filter(|(_, v)| **v < 0.0)
        .map(|(i, &v)| v / (1.0 + finance_rate).powf(i as f64))
        .sum();
    let expected_mirr = (fv_positive / -pv_negative).powf(1.0 / (n - 1) as f64) - 1.0;
    assert_close(mirr_value, expected_mirr, "mirr general");
    assert_invalid(
        eval_call(
            "mirr",
            vec![
                Expr::Vector(vec![num(-100.0), num(-20.0)]),
                num(0.1),
                num(0.1),
            ],
        ),
        "mirr no positive flows",
    );
}

#[test]
fn metadata_registry_is_complete_and_well_formed() {
    let docs = function_docs();
    assert_eq!(docs.len(), FUNCTION_DOCS.len());
    assert!(docs.len() > 100);
    let mut names = std::collections::HashSet::new();
    for FunctionDoc {
        name,
        category,
        signature,
        summary,
    } in docs
    {
        assert!(names.insert(name), "duplicate doc name {name}");
        assert!(!name.is_empty(), "empty function name");
        assert!(!category.is_empty(), "empty category for {name}");
        assert!(!signature.is_empty(), "empty signature for {name}");
        assert!(!summary.is_empty(), "empty summary for {name}");
        assert!(function_doc(name).is_some(), "lookup failed for {name}");
    }

    let required = [
        // Family 1
        "cot",
        "sec",
        "csc",
        "acot",
        "asec",
        "acsc",
        "sinh",
        "cosh",
        "tanh",
        "coth",
        "sech",
        "csch",
        "asinh",
        "acosh",
        "atanh",
        "acoth",
        "asech",
        "acsch",
        "sinc",
        "angle",
        "arg",
        "Re",
        "Im",
        "csgn",
        // Family 2
        "ceil",
        "floor",
        "trunc",
        "round",
        "Ceil",
        "Floor",
        "Trunc",
        "Round",
        "log",
        "sign",
        "signum",
        "Φ",
        "Heaviside",
        "δ",
        "if",
        "IsNaN",
        "IsScalar",
        "IsArray",
        "IsString",
        "IsFunction",
        // Family 3
        "erf",
        "erfc",
        "Γ",
        "Gamma",
        "lnGamma",
        "ibeta",
        "igamma",
        "Psi",
        "J0",
        "J1",
        "Jn",
        "Y0",
        "Y1",
        "Yn",
        "I0",
        "I1",
        "In",
        "K0",
        "K1",
        "Kn",
        "js",
        "ys",
        "Ai",
        "Bi",
        "dAi",
        "dBi",
        "Leg",
        "Tcheb",
        "Ucheb",
        "Her",
        "Lag",
        "Jac",
        // Family 4
        "strlen",
        "substr",
        "concat",
        "search",
        "num2str",
        "str2num",
        "str2vec",
        "vec2str",
        "error",
        // Family 5
        "fv",
        "pv",
        "pmt",
        "ipmt",
        "ppmt",
        "rate",
        "nper",
        "npv",
        "irr",
        "mirr",
        "eff",
        "nom",
        "cumint",
        "cumprn",
        // Existing core built-ins
        "sin",
        "cos",
        "tan",
        "asin",
        "acos",
        "atan",
        "exp",
        "ln",
        "sqrt",
        "abs",
        "matrix",
        "transpose",
        "det",
        "inverse",
        "eigenvals",
        "lsolve",
        "sum",
        "product",
        "derivative",
        "integral",
        "limit",
        "gradient",
        "vectorize",
    ];
    for name in required {
        assert!(
            function_doc(name).is_some(),
            "missing registry doc for {name}"
        );
        let doc = function_doc(name).unwrap();
        assert!(!doc.category.is_empty());
    }
    assert_eq!(function_doc("SIN").unwrap().name, "sin");
    assert_eq!(function_doc("gamma").unwrap().name, "Gamma");
    assert!(function_doc("definitely_not_a_function").is_none());
}
