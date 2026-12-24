//! Reference-accuracy tests for WP-26 standard-library part 1.
//!
//! Expected values are tabulated from Mathcad Prime 12 / standard
//! mathematical tables and independent libm/Python references.

use std::f64::consts::{E, FRAC_PI_2, FRAC_PI_4, PI};

use mathcrab_core::{
    BinOp, Dimension, Environment, Expr, FunctionCategory, Number, Statement, Value, ValueError,
    all_function_docs, function_doc,
};

fn num(x: f64) -> Expr {
    Expr::Number(x)
}
fn ident(name: &str) -> Expr {
    Expr::Ident(name.to_string())
}
fn string(text: &str) -> Expr {
    Expr::String(text.to_string())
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
    if re == 0.0 {
        binary(BinOp::Mul, num(im), ident("i"))
    } else if im == 0.0 {
        num(re)
    } else {
        binary(BinOp::Add, num(re), binary(BinOp::Mul, num(im), ident("i")))
    }
}
fn qty_expr(value: f64, unit: &str) -> Expr {
    binary(BinOp::Mul, num(value), ident(unit))
}
fn eval(expr: Expr) -> Result<Value, ValueError> {
    Environment::new().eval(&expr)
}
fn real_value(value: &Value) -> f64 {
    match value {
        Value::Number(Number::Real(x)) => *x,
        other => panic!("expected real number, got {other:?}"),
    }
}
fn complex_value(value: &Value) -> (f64, f64) {
    match value {
        Value::Number(Number::Real(x)) => (*x, 0.0),
        Value::Number(Number::Complex(c)) => (c.re, c.im),
        other => panic!("expected number, got {other:?}"),
    }
}
fn eval_real(expr: Expr) -> f64 {
    real_value(&eval(expr).unwrap())
}
fn assert_close(actual: f64, expected: f64, tol: f64, label: &str) {
    let scale = expected.abs().max(1.0);
    assert!(
        (actual - expected).abs() <= tol * scale,
        "{label}: got {actual:.17e}, expected {expected:.17e}, diff {:.3e}",
        (actual - expected).abs()
    );
}
fn assert_rel_close(actual: f64, expected: f64, rel: f64, label: &str) {
    let scale = expected.abs().max(1e-300);
    assert!(
        (actual - expected).abs() <= rel * scale,
        "{label}: got {actual:.17e}, expected {expected:.17e}, rel {:.3e}",
        (actual - expected).abs() / scale
    );
}
fn assert_complex_close(actual: &Value, re: f64, im: f64, tol: f64, label: &str) {
    let (ar, ai) = complex_value(actual);
    assert!(
        (ar - re).abs() <= tol && (ai - im).abs() <= tol,
        "{label}: got {ar} + {ai}i, expected {re} + {im}i"
    );
}

#[test]
fn trig_hyperbolic_reciprocal_and_inverse_functions() {
    // Real reciprocal trigonometric and hyperbolic values.
    for (name, x, expected) in [
        ("cot", 0.5, 1.0 / 0.5_f64.tan()),
        ("sec", 0.5, 1.0 / 0.5_f64.cos()),
        ("csc", 0.5, 1.0 / 0.5_f64.sin()),
        ("coth", 0.5, 1.0 / 0.5_f64.tanh()),
        ("sech", 0.5, 1.0 / 0.5_f64.cosh()),
        ("csch", 0.5, 1.0 / 0.5_f64.sinh()),
    ] {
        assert_close(eval_real(call(name, vec![num(x)])), expected, 1e-12, name);
    }
    // Angle units work through dimensionless radian factors.
    assert_close(
        eval_real(call("cot", vec![qty_expr(45.0, "deg")])),
        1.0,
        1e-12,
        "cot(45 deg)",
    );
    assert_close(
        eval_real(call("sec", vec![qty_expr(60.0, "deg")])),
        2.0,
        1e-12,
        "sec(60 deg)",
    );

    // Inverse reciprocal functions: principal real ranges.
    assert_close(
        eval_real(call("acot", vec![num(2.0)])),
        0.5_f64.atan(),
        1e-12,
        "acot(2)",
    );
    assert_close(
        eval_real(call("acot", vec![num(-2.0)])),
        PI - 0.5_f64.atan(),
        1e-12,
        "acot(-2)",
    );
    assert_close(
        eval_real(call("acot", vec![num(0.0)])),
        PI / 2.0,
        1e-12,
        "acot(0)",
    );
    assert_close(
        eval_real(call("asec", vec![num(2.0)])),
        PI / 3.0,
        1e-12,
        "asec(2)",
    );
    assert_close(
        eval_real(call("acsc", vec![num(2.0)])),
        PI / 6.0,
        1e-12,
        "acsc(2)",
    );
    assert_close(
        eval_real(call("acoth", vec![num(2.0)])),
        0.5_f64.atanh(),
        1e-12,
        "acoth(2)",
    );
    assert_close(
        eval_real(call("asech", vec![num(0.5)])),
        2.0_f64.acosh(),
        1e-12,
        "asech(0.5)",
    );
    assert_close(
        eval_real(call("acsch", vec![num(1.0)])),
        1.0_f64.asinh(),
        1e-12,
        "acsch(1)",
    );

    // Complex reciprocal identities.
    let z = complex_expr(0.7, -1.2);
    for (recip, base) in [
        ("cot", "tan"),
        ("sec", "cos"),
        ("csc", "sin"),
        ("coth", "tanh"),
        ("sech", "cosh"),
        ("csch", "sinh"),
    ] {
        let product = binary(
            BinOp::Mul,
            call(recip, vec![z.clone()]),
            call(base, vec![z.clone()]),
        );
        assert_complex_close(&eval(product).unwrap(), 1.0, 0.0, 1e-12, recip);
    }
    let acot_z = eval(call("acot", vec![z.clone()])).unwrap();
    assert_complex_close(
        &eval(call(
            "cot",
            vec![Expr::Call {
                name: "acot".into(),
                args: vec![z.clone()],
            }],
        ))
        .unwrap(),
        0.7,
        -1.2,
        1e-12,
        "cot(acot(z))",
    );
    let _ = acot_z;
    // Reference `mcacot` computes pi/2 - atan(z); this fixes the branch on
    // the left half-plane.
    assert_complex_close(
        &eval(call("acot", vec![complex_expr(-0.7, 1.2)])).unwrap(),
        2.649_370_710_206_788_7,
        -0.577_057_377_653_430_7,
        1e-12,
        "acot(-0.7+1.2i)",
    );
    assert_complex_close(
        &eval(binary(
            BinOp::Sub,
            num(FRAC_PI_2),
            call("atan", vec![complex_expr(-0.7, 1.2)]),
        ))
        .unwrap(),
        2.649_370_710_206_788_7,
        -0.577_057_377_653_430_7,
        1e-12,
        "pi/2 - atan(-0.7+1.2i)",
    );

    // sinc is unnormalised sin(z)/z and continuous at zero.
    assert_eq!(eval_real(call("sinc", vec![num(0.0)])), 1.0);
    assert_close(
        eval_real(call("sinc", vec![num(1.0)])),
        1.0_f64.sin(),
        1e-12,
        "sinc(1)",
    );
    let sinc_z = eval(call("sinc", vec![complex_expr(0.7, -1.2)])).unwrap();
    let sin_over_z = eval(binary(
        BinOp::Div,
        call("sin", vec![complex_expr(0.7, -1.2)]),
        complex_expr(0.7, -1.2),
    ))
    .unwrap();
    let (sr, si) = complex_value(&sinc_z);
    let (rr, ri) = complex_value(&sin_over_z);
    assert_close(sr, rr, 1e-12, "complex sinc re");
    assert_close(si, ri, 1e-12, "complex sinc im");

    // angle(x, y) returns [0, 2*pi), unlike atan2's (-pi, pi].
    assert_close(
        eval_real(call("angle", vec![num(1.0), num(1.0)])),
        FRAC_PI_4,
        1e-12,
        "angle(1,1)",
    );
    assert_close(
        eval_real(call("angle", vec![num(1.0), num(-1.0)])),
        2.0 * PI - FRAC_PI_4,
        1e-12,
        "angle(1,-1)",
    );
    assert_close(
        eval_real(call("angle", vec![num(-1.0), num(0.0)])),
        PI,
        1e-12,
        "angle(-1,0)",
    );
    assert_close(
        eval_real(call("angle", vec![num(0.0), num(-1.0)])),
        3.0 * FRAC_PI_2,
        1e-12,
        "angle(0,-1)",
    );
    assert_close(
        eval_real(call(
            "angle",
            vec![qty_expr(1.0, "m"), qty_expr(100.0, "cm")],
        )),
        FRAC_PI_4,
        1e-12,
        "angle(1 m, 100 cm)",
    );
    assert!(matches!(
        eval(call("angle", vec![num(1.0), qty_expr(1.0, "m")])),
        Err(ValueError::DimensionMismatch)
    ));
    assert!(matches!(
        eval(call("angle", vec![num(1.0)])),
        Err(ValueError::WrongArity { .. })
    ));
    assert!(matches!(
        eval(call("cot", vec![qty_expr(1.0, "m")])),
        Err(ValueError::DimensionMismatch)
    ));
    assert!(matches!(
        eval(call("sinc", vec![num(1.0), num(2.0)])),
        Err(ValueError::WrongArity { .. })
    ));
}

#[test]
fn rounding_log_and_piecewise_helpers() {
    // Existing rounding/log behavior remains unchanged alongside the new hooks.
    assert_eq!(eval_real(call("ceil", vec![num(2.1)])), 3.0);
    assert_eq!(eval_real(call("floor", vec![num(-2.1)])), -3.0);
    assert_eq!(eval_real(call("trunc", vec![num(-2.9)])), -2.0);
    assert_eq!(eval_real(call("round", vec![num(1.2345), num(2.0)])), 1.23);
    assert_eq!(eval_real(call("Round", vec![num(1.234), num(0.01)])), 1.23);
    assert_eq!(eval_real(call("log", vec![num(100.0)])), 2.0);
    assert_close(
        eval_real(call("log", vec![num(8.0), num(2.0)])),
        3.0,
        1e-12,
        "log(8,2)",
    );
    assert_eq!(eval_real(call("sign", vec![num(-4.2)])), -1.0);
    assert_eq!(eval_real(call("signum", vec![num(0.0)])), 1.0);

    // Heaviside / Phi and Kronecker delta.
    assert_eq!(eval_real(call("Heaviside", vec![num(-1.0)])), 0.0);
    assert_eq!(eval_real(call("Φ", vec![num(0.0)])), 0.5);
    assert_eq!(eval_real(call("Heaviside", vec![num(2.5)])), 1.0);
    assert_eq!(eval_real(call("δ", vec![num(2.0), num(2.0)])), 1.0);
    assert_eq!(eval_real(call("δ", vec![num(2.0), num(3.0)])), 0.0);
    assert_eq!(eval_real(call("delta", vec![num(3.0), num(3.0)])), 1.0);
    assert!(matches!(
        eval(call("delta", vec![num(1.5), num(1.5)])),
        Err(ValueError::InvalidArgument(_))
    ));
    assert!(matches!(
        eval(call("delta", vec![num(2.0), num(2.5)])),
        Err(ValueError::InvalidArgument(_))
    ));
    assert_eq!(eval_real(call("Φ", vec![qty_expr(-2.0, "m")])), 0.0);

    // Reference `Efi.Core` log accepts any positive base other than 1.
    assert_close(
        eval_real(call("log", vec![num(100.0), num(1e-20)])),
        -0.1,
        1e-12,
        "log(100, 1e-20)",
    );
    assert!(matches!(
        eval(call("log", vec![num(100.0), num(1.0)])),
        Err(ValueError::InvalidArgument(_))
    ));
    assert!(matches!(
        eval(call("log", vec![num(100.0), num(0.0)])),
        Err(ValueError::InvalidArgument(_))
    ));

    // Uppercase rounding multiples use |y| per reference `Efi.Core`.
    assert_eq!(eval_real(call("Round", vec![num(1.234), num(-0.01)])), 1.23);
    assert_eq!(eval_real(call("Floor", vec![num(3.23), num(-1.0)])), 3.0);
    assert_eq!(eval_real(call("Ceil", vec![num(3.23), num(-1.0)])), 4.0);
    assert_eq!(eval_real(call("Trunc", vec![num(-2.9), num(-1.0)])), -2.0);
    assert!(matches!(
        eval(call("Round", vec![num(1.0), complex_expr(1.0, 1.0)])),
        Err(ValueError::TypeMismatch { .. })
    ));

    // Type predicates and their interoperability with if().
    assert_eq!(
        eval(call("IsScalar", vec![num(3.0)])).unwrap(),
        Value::Bool(true)
    );
    assert_eq!(
        eval(call("IsScalar", vec![qty_expr(3.0, "m")])).unwrap(),
        Value::Bool(true)
    );
    assert_eq!(
        eval(call("IsScalar", vec![string("x")])).unwrap(),
        Value::Bool(false)
    );
    assert_eq!(
        eval(call(
            "IsArray",
            vec![Expr::Vector(vec![num(1.0), num(2.0)])]
        ))
        .unwrap(),
        Value::Bool(true)
    );
    assert_eq!(
        eval(call("IsArray", vec![num(1.0)])).unwrap(),
        Value::Bool(false)
    );
    assert_eq!(
        eval(call("IsString", vec![string("abc")])).unwrap(),
        Value::Bool(true)
    );
    assert_eq!(
        eval(call("IsNaN", vec![num(1.0)])).unwrap(),
        Value::Bool(false)
    );
    assert_eq!(
        eval(call("IsRange", vec![num(1.0)])).unwrap(),
        Value::Bool(false)
    );

    let mut env = Environment::new();
    env.exec(&Statement::DefineFunction {
        name: "f".into(),
        params: vec!["x".into()],
        body: ident("x"),
    })
    .unwrap();
    assert_eq!(
        env.eval(&call("IsFunction", vec![ident("f")])).unwrap(),
        Value::Bool(true)
    );
    assert_eq!(
        env.eval(&call("IsFunction", vec![num(1.0)])).unwrap(),
        Value::Bool(false)
    );
    assert_eq!(
        eval(call(
            "if",
            vec![
                call("IsArray", vec![Expr::Vector(vec![num(1.0)])]),
                num(1.0),
                num(2.0)
            ]
        ))
        .unwrap(),
        Value::Number(Number::Real(1.0))
    );
}

#[test]
fn erf_erfc_gamma_digamma_and_incomplete_functions() {
    for (name, x, expected) in [
        ("erf", 0.5, 0.520_499_877_813_046_5),
        ("erf", 1.5, 0.966_105_146_475_310_8),
        ("erf", 3.0, 0.999_977_909_503_001_4),
        ("erfc", 0.5, 0.479_500_122_186_953_5),
        ("erfc", 2.5, 0.000_406_952_017_444_958_9),
        ("erfc", 4.0, 1.541_725_790_028_002e-8),
    ] {
        assert_rel_close(eval_real(call(name, vec![num(x)])), expected, 1e-12, name);
    }
    assert!(matches!(
        eval(call("erf", vec![complex_expr(1.0, 1.0)])),
        Ok(Value::Number(value))
            if (value.re() - 1.316_151_281_697_947_7).abs() < 1e-13
                && (value.im() - 0.190_453_469_237_834_7).abs() < 1e-13
    ));

    for (name, x, expected) in [
        ("Γ", 0.5, 1.772_453_850_905_515_9),
        ("Gamma", 5.0, 24.0),
        ("Gamma", -1.5, 2.363_271_801_207_354_4),
        ("lnGamma", 0.5, 0.572_364_942_924_700_4),
        ("lnGamma", 5.0, 3.178_053_830_347_945),
        ("lnΓ", 10.0, 12.801_827_480_081_467),
        ("Psi", 1.0, -std::f64::consts::EULER_GAMMA),
        ("Psi", 0.5, -1.963_510_026_021_423_5),
        ("Psi", 5.0, 1.506_117_668_431_800_7),
    ] {
        assert_rel_close(eval_real(call(name, vec![num(x)])), expected, 1e-11, name);
    }
    // Complex gamma satisfies the functional equation and conjugation.
    let z = complex_expr(1.0, 2.0);
    let gamma_z = eval(call("Gamma", vec![z.clone()])).unwrap();
    let gamma_z1 = eval(call("Gamma", vec![binary(BinOp::Add, z.clone(), num(1.0))])).unwrap();
    let ratio = gamma_z1.checked_div(&gamma_z).unwrap();
    assert_complex_close(&ratio, 1.0, 2.0, 1e-12, "Gamma(z+1)/Gamma(z)");
    let (gr, gi) = complex_value(&gamma_z);
    // |Gamma(1+2i)| = sqrt(2*pi / sinh(2*pi)).
    let expected_mag = (2.0 * PI / (2.0 * PI).sinh()).sqrt();
    assert_rel_close(
        (gr * gr + gi * gi).sqrt(),
        expected_mag,
        1e-12,
        "|Gamma(1+2i)|",
    );

    // Upper incomplete gamma Gamma(a, x) and regularized functions.
    for (name, args, expected) in [
        ("Gamma", vec![num(1.0), num(1.0)], 1.0 / E),
        ("Gamma", vec![num(2.0), num(1.0)], 2.0 / E),
        ("Gamma", vec![num(0.5), num(1.0)], 0.278_805_585_280_662),
        ("ibeta", vec![num(0.5), num(2.0), num(2.0)], 0.5),
        ("ibeta", vec![num(0.25), num(1.0), num(1.0)], 0.25),
        ("ibeta", vec![num(0.75), num(1.0), num(2.0)], 0.9375),
        ("ibeta", vec![num(1.0), num(2.0), num(2.0)], 1.0),
        ("igamma", vec![num(1.0), num(1.0)], 0.632_120_558_828_557_7),
        ("igamma", vec![num(2.0), num(1.0)], 0.264_241_117_657_115_3),
        ("igamma", vec![num(0.5), num(1.0)], 0.842_700_792_949_714_9),
        ("igamma", vec![num(3.0), num(2.0)], 0.323_323_583_816_936_6),
    ] {
        assert_rel_close(eval_real(call(name, args)), expected, 1e-10, name);
    }
    assert!(matches!(
        eval(call("Gamma", vec![num(0.0)])),
        Err(ValueError::InvalidArgument(_))
    ));
    assert!(matches!(
        eval(call("ibeta", vec![num(1.5), num(2.0), num(2.0)])),
        Err(ValueError::InvalidArgument(_))
    ));
}

#[test]
fn orthogonal_polynomials_reference_values() {
    let x = 0.5;
    assert_close(
        eval_real(call("Leg", vec![num(3.0), num(x)])),
        -0.4375,
        1e-12,
        "Leg3",
    );
    assert_close(
        eval_real(call("Tcheb", vec![num(3.0), num(x)])),
        -1.0,
        1e-12,
        "Tcheb3",
    );
    assert_close(
        eval_real(call("Ucheb", vec![num(3.0), num(x)])),
        -1.0,
        1e-12,
        "Ucheb3",
    );
    assert_close(
        eval_real(call("Her", vec![num(3.0), num(x)])),
        -5.0,
        1e-12,
        "Her3",
    );
    assert_close(
        eval_real(call("Lag", vec![num(3.0), num(x)])),
        -7.0 / 48.0,
        1e-12,
        "Lag3",
    );
    assert_close(
        eval_real(call("Jac", vec![num(2.0), num(1.0), num(2.0), num(x)])),
        -3.0 / 16.0,
        1e-12,
        "Jac(2,1,2,0.5)",
    );
    // Jacobi with a=b=0 is Legendre.
    for n in 0..=6 {
        let leg = eval_real(call("Leg", vec![num(n as f64), num(0.3)]));
        let jac = eval_real(call(
            "Jac",
            vec![num(n as f64), num(0.0), num(0.0), num(0.3)],
        ));
        assert_close(jac, leg, 1e-11, "Jac(alpha=beta=0) == Leg");
    }
    // Chebyshev identities T_n(1)=1, U_n(1)=n+1, Hermite H_0=1, Laguerre L_0=1.
    assert_close(
        eval_real(call("Tcheb", vec![num(5.0), num(1.0)])),
        1.0,
        1e-12,
        "T5(1)",
    );
    assert_close(
        eval_real(call("Ucheb", vec![num(5.0), num(1.0)])),
        6.0,
        1e-12,
        "U5(1)",
    );
    assert_close(
        eval_real(call("Leg", vec![num(7.0), num(1.0)])),
        1.0,
        1e-12,
        "P7(1)",
    );
    assert_close(
        eval_real(call("Leg", vec![num(7.0), num(-1.0)])),
        -1.0,
        1e-12,
        "P7(-1)",
    );
    assert_close(
        eval_real(call("Jac", vec![num(1.0), num(1.0), num(2.0), num(0.5)])),
        0.75,
        1e-12,
        "Jac(1,1,2,0.5)",
    );
    assert!(matches!(
        eval(call("Leg", vec![num(-1.0), num(0.5)])),
        Err(ValueError::InvalidArgument(_))
    ));
    assert!(matches!(
        eval(call("Jac", vec![num(1.0), num(-1.0), num(0.0), num(0.5)])),
        Err(ValueError::InvalidArgument(_))
    ));
}

#[test]
fn bessel_reference_values() {
    for (name, x, expected) in [
        ("J0", 1.0, 0.765_197_686_557_966_6),
        ("J0", 5.0, -0.177_596_771_314_338_3),
        ("J0", 20.0, 0.167_024_664_340_583_1),
        ("J1", 1.0, 0.440_050_585_744_933_5),
        ("J1", 10.0, 0.043_472_746_168_861_44),
        ("Y0", 1.0, 0.088_256_964_215_676_98),
        ("Y0", 5.0, -0.308_517_625_249_033_8),
        ("Y0", 10.0, 0.055_671_167_283_599_4),
        ("Y1", 1.0, -0.781_212_821_300_288_7),
        ("Y1", 10.0, 0.249_015_424_206_953_8),
        ("I0", 1.0, 1.266_065_877_752_008_4),
        ("I0", 15.0, 339_649.373_297_915_5),
        ("I1", 1.0, 0.565_159_103_992_485),
        ("K0", 0.5, 0.924_419_071_227_665_9),
        ("K0", 1.0, 0.421_024_438_240_708_3),
        ("K0", 10.0, 1.778_006_231_616_765_2e-5),
        ("K1", 0.5, 1.656_441_120_003_301),
        ("K1", 1.0, 0.601_907_230_197_234_6),
        ("K1", 10.0, 1.864_877_345_382_558_5e-5),
    ] {
        assert_rel_close(eval_real(call(name, vec![num(x)])), expected, 1e-10, name);
    }
    for (name, order, x, expected) in [
        ("Jn", 2.0, 5.0, 0.046_565_116_277_752_2),
        ("Jn", 20.0, 16.0, 0.017_328_746_227_592),
        ("Yn", 2.0, 5.0, 0.367_662_882_605_524_5),
        ("Yn", 2.0, 1.0, -1.650_682_606_816_254_3),
        ("In", 2.0, 5.0, 17.505_614_966_624_236),
        ("Kn", 2.0, 5.0, 0.005_308_943_712_223_46),
        ("Jn", 0.5, 2.0, 0.513_016_136_561_828),
        ("Kn", 0.5, 1.0, 0.461_068_504_447_896),
        ("Jn", 1.5, 14.0, -0.014_069_717_985_152_164),
        ("Yn", 0.75, 14.5, -0.004_006_313_742_126_098_5),
        ("Kn", 2.5, 10.0, 2.393_132_586_462_789e-5),
        ("Kn", 0.5, 11.9, 2.467_073_697_799_281e-6),
    ] {
        assert_rel_close(
            eval_real(call(name, vec![num(order), num(x)])),
            expected,
            1e-9,
            name,
        );
    }
    // Spherical Bessel functions.
    assert_close(
        eval_real(call("js", vec![num(0.0), num(1.0)])),
        1.0_f64.sin(),
        1e-12,
        "js(0,1)",
    );
    assert_close(
        eval_real(call("js", vec![num(1.0), num(1.0)])),
        1.0_f64.sin() - 1.0_f64.cos(),
        1e-12,
        "js(1,1)",
    );
    assert_close(
        eval_real(call("ys", vec![num(0.0), num(1.0)])),
        -1.0_f64.cos(),
        1e-12,
        "ys(0,1)",
    );
    assert_close(
        eval_real(call("ys", vec![num(1.0), num(1.0)])),
        -1.0_f64.sin() - 1.0_f64.cos(),
        1e-12,
        "ys(1,1)",
    );
    // Negative argument symmetries and errors.
    assert_close(
        eval_real(call("J0", vec![num(-1.0)])),
        eval_real(call("J0", vec![num(1.0)])),
        1e-13,
        "J0(-1)",
    );
    assert!(matches!(
        eval(call("Y0", vec![num(0.0)])),
        Err(ValueError::DivisionByZero)
    ));
    assert!(matches!(
        eval(call("K0", vec![num(0.0)])),
        Err(ValueError::DivisionByZero)
    ));
}

#[test]
fn airy_reference_values() {
    let cases = [
        ("Ai", 0.0, 0.355_028_053_887_817_2),
        ("Bi", 0.0, 0.614_926_627_446_000_7),
        ("dAi", 0.0, -0.258_819_403_792_806_8),
        ("dBi", 0.0, 0.448_288_357_353_826_4),
        ("Ai", 1.0, 0.135_292_416_312_881_4),
        ("Ai", 5.0, 0.000_108_344_428_136_074_4),
        ("Ai", 10.0, 1.104_753_255_289_868_6e-10),
        ("Ai", -5.0, 0.350_761_009_024_114_3),
        ("Ai", -15.0, 0.278_217_490_870_828_9),
        ("Bi", 1.0, 1.207_423_594_952_871_3),
        ("Bi", 5.0, 657.792_044_171_171_2),
        ("Bi", 12.0, 329_807_225_829.074_2),
        ("Bi", -5.0, -0.138_369_134_901_600_6),
        ("dAi", 1.0, -0.159_147_441_296_793_2),
        ("dAi", -15.0, 0.272_374_204_308_642),
        ("dBi", 1.0, 0.932_435_933_392_775_6),
        ("dBi", 15.0, 7.319_749_203_407_01e16),
    ];
    for (name, x, expected) in cases {
        assert_rel_close(eval_real(call(name, vec![num(x)])), expected, 1e-9, name);
    }
    // dAi/dBi are derivatives of Ai/Bi via finite difference sanity.
    let h = 1e-6;
    let ai_diff = (eval_real(call("Ai", vec![num(1.0 + h)]))
        - eval_real(call("Ai", vec![num(1.0 - h)])))
        / (2.0 * h);
    assert_close(
        eval_real(call("dAi", vec![num(1.0)])),
        ai_diff,
        1e-6,
        "dAi finite difference",
    );
    let bi_diff = (eval_real(call("Bi", vec![num(1.0 + h)]))
        - eval_real(call("Bi", vec![num(1.0 - h)])))
        / (2.0 * h);
    assert_close(
        eval_real(call("dBi", vec![num(1.0)])),
        bi_diff,
        1e-6,
        "dBi finite difference",
    );
}

#[test]
fn string_functions_utf8_and_origin() {
    assert_eq!(eval_real(call("strlen", vec![string("héllo")])), 5.0);
    assert_eq!(eval_real(call("strlen", vec![string("")])), 0.0);
    assert_eq!(eval_real(call("strlen", vec![string("😀x")])), 2.0);
    assert_eq!(
        eval(call("substr", vec![string("😀x"), num(0.0), num(1.0)])).unwrap(),
        Value::String("😀".into())
    );
    assert_eq!(
        eval(call("search", vec![string("😀x"), string("x"), num(0.0)])).unwrap(),
        Value::Number(Number::Real(1.0))
    );
    assert_eq!(
        eval(call("substr", vec![string("héllo"), num(1.0), num(3.0)])).unwrap(),
        Value::String("éll".into())
    );
    assert_eq!(
        eval(call("substr", vec![string("hello"), num(3.0), num(99.0)])).unwrap(),
        Value::String("lo".into())
    );
    assert_eq!(
        eval(call("substr", vec![string("hello"), num(5.0), num(1.0)])).unwrap(),
        Value::String("".into())
    );
    assert_eq!(
        eval(call("concat", vec![string("a"), string("b"), string("c")])).unwrap(),
        Value::String("abc".into())
    );
    assert_eq!(
        eval(call(
            "search",
            vec![string("hello"), string("ll"), num(0.0)]
        ))
        .unwrap(),
        Value::Number(Number::Real(2.0))
    );
    assert_eq!(
        eval(call("search", vec![string("hello"), string("z"), num(0.0)])).unwrap(),
        Value::Number(Number::Real(-1.0))
    );
    assert_eq!(
        eval(call("search", vec![string("hello"), string("z"), num(0.0)])).unwrap(),
        Value::Number(Number::Real(-1.0))
    );
    // Substring longer than the source must be reported cleanly, not panic.
    assert_eq!(
        eval(call(
            "search",
            vec![string("hi"), string("longer"), num(0.0)]
        ))
        .unwrap(),
        Value::Number(Number::Real(-1.0))
    );
    // num2str / str2num round-trip and complex parsing.
    assert_eq!(
        eval(call("num2str", vec![num(42.0)])).unwrap(),
        Value::String("42".into())
    );
    assert_eq!(
        eval(call("num2str", vec![complex_expr(3.0, 4.0)])).unwrap(),
        Value::String("3 + 4i".into())
    );
    assert_eq!(
        eval(call("str2num", vec![string("1.5e-3")])).unwrap(),
        Value::Number(Number::Real(0.0015))
    );
    assert_eq!(
        eval(call("str2num", vec![string("3 - 4i")])).unwrap(),
        Value::Number(Number::complex(3.0, -4.0).unwrap())
    );
    assert!(matches!(
        eval(call("str2num", vec![string("not a number")])),
        Err(ValueError::InvalidArgument(_))
    ));
    // str2vec / vec2str including empty-string sentinel semantics.
    let codes = eval(call("str2vec", vec![string("Aé")])).unwrap();
    let Value::Vector(items) = codes else {
        panic!("expected vector");
    };
    assert_eq!(items.len(), 2);
    assert_eq!(real_value(&items[0]), 65.0);
    assert_eq!(real_value(&items[1]), 233.0);
    assert_eq!(
        eval(call("str2vec", vec![string("")])).unwrap(),
        Value::Number(Number::Real(0.0))
    );
    assert_eq!(
        eval(call("vec2str", vec![num(0.0)])).unwrap(),
        Value::String("".into())
    );
    assert_eq!(
        eval(call(
            "vec2str",
            vec![Expr::Vector(vec![num(65.0), num(66.0)])]
        ))
        .unwrap(),
        Value::String("AB".into())
    );
    assert!(matches!(
        eval(call("vec2str", vec![Expr::Vector(vec![num(0.0)])])),
        Err(ValueError::InvalidArgument(_))
    ));
    assert_eq!(
        eval(call("vec2str", vec![Expr::Vector(vec![num(65.9)])])).unwrap(),
        Value::String("A".into())
    );
    // User error function.
    match eval(call("error", vec![string("boom")])) {
        Err(ValueError::InvalidArgument(msg)) => assert_eq!(msg, "boom"),
        other => panic!("unexpected error result: {other:?}"),
    }

    // ORIGIN-indexed substr and search.
    let mut env = Environment::new();
    env.set_origin(1);
    assert_eq!(
        env.eval(&call("substr", vec![string("hello"), num(1.0), num(2.0)]))
            .unwrap(),
        Value::String("el".into()),
        "positions start at 0 unless asked otherwise"
    );
    env.set_rules(mathcrab_core::CalculationRules {
        strings_from_origin: true,
        ..Default::default()
    });
    assert_eq!(
        env.eval(&call("substr", vec![string("hello"), num(1.0), num(2.0)]))
            .unwrap(),
        Value::String("he".into())
    );
    assert_eq!(
        env.eval(&call(
            "search",
            vec![string("hello"), string("ll"), num(1.0)]
        ))
        .unwrap(),
        Value::Number(Number::Real(3.0))
    );
    assert_eq!(
        env.eval(&call(
            "search",
            vec![string("hello"), string("z"), num(1.0)]
        ))
        .unwrap(),
        Value::Number(Number::Real(0.0))
    );
}

#[test]
fn finance_functions_reference_values() {
    for (label, expr, expected, tol) in [
        (
            "fv(0.05,10,-100)",
            call("fv", vec![num(0.05), num(10.0), num(-100.0)]),
            1_257.789_253_554_884,
            1e-9,
        ),
        (
            "fv with pv",
            call("fv", vec![num(0.05), num(10.0), num(-100.0), num(-500.0)]),
            2_072.236_566_943_605,
            1e-9,
        ),
        (
            "fv type 1",
            call(
                "fv",
                vec![num(0.05), num(10.0), num(-100.0), num(-500.0), num(1.0)],
            ),
            2_135.126_029_621_349,
            1e-9,
        ),
        (
            "pv(0.05,10,-100)",
            call("pv", vec![num(0.05), num(10.0), num(-100.0)]),
            772.173_492_918_481_7,
            1e-9,
        ),
        (
            "pmt(0.005,60,10000)",
            call("pmt", vec![num(0.005), num(60.0), num(10000.0)]),
            -193.328_015_294_282_7,
            1e-9,
        ),
        (
            "pmt type 1",
            call(
                "pmt",
                vec![num(0.005), num(60.0), num(10000.0), num(0.0), num(1.0)],
            ),
            -192.366_184_372_420_63,
            1e-9,
        ),
        (
            "ipmt(0.005,36,60,10000)",
            call("ipmt", vec![num(0.005), num(36.0), num(60.0), num(10000.0)]),
            -22.663_493_339_794_485,
            1e-9,
        ),
        (
            "ipmt type 1 first",
            call(
                "ipmt",
                vec![
                    num(0.005),
                    num(1.0),
                    num(60.0),
                    num(10000.0),
                    num(0.0),
                    num(1.0),
                ],
            ),
            0.0,
            1e-12,
        ),
        (
            "ipmt type 1 period 36",
            call(
                "ipmt",
                vec![
                    num(0.005),
                    num(36.0),
                    num(60.0),
                    num(10000.0),
                    num(0.0),
                    num(1.0),
                ],
            ),
            -22.550_739_641_586_553,
            1e-9,
        ),
        (
            "ppmt(0.005,36,60,10000)",
            call("ppmt", vec![num(0.005), num(36.0), num(60.0), num(10000.0)]),
            -170.664_521_954_488_2,
            1e-9,
        ),
        (
            "nper",
            call(
                "nper",
                vec![num(0.005), num(-193.328_015_294_282_7), num(10000.0)],
            ),
            60.0,
            1e-8,
        ),
        (
            "rate",
            call(
                "rate",
                vec![num(60.0), num(-193.328_015_294_282_7), num(10000.0)],
            ),
            0.005,
            1e-8,
        ),
        (
            "npv",
            call(
                "npv",
                vec![
                    num(0.1),
                    Expr::Vector(vec![num(-1000.0), num(500.0), num(600.0)]),
                ],
            ),
            -45.078_888_054_094_76,
            1e-9,
        ),
        (
            "irr",
            call(
                "irr",
                vec![Expr::Vector(vec![num(-1000.0), num(500.0), num(600.0)])],
            ),
            0.063_941_029_804_985_28,
            1e-9,
        ),
        (
            "mirr",
            call(
                "mirr",
                vec![
                    Expr::Vector(vec![num(-1000.0), num(500.0), num(600.0)]),
                    num(0.1),
                    num(0.12),
                ],
            ),
            0.077_032_961_426_900_75,
            1e-9,
        ),
        (
            "eff(0.06,12)",
            call("eff", vec![num(0.06), num(12.0)]),
            0.061_677_811_864_498_28,
            1e-12,
        ),
        (
            "cumint",
            call(
                "cumint",
                vec![num(0.005), num(60.0), num(10000.0), num(1.0), num(60.0)],
            ),
            -1_599.680_917_656_749_7,
            1e-8,
        ),
        (
            "cumprn",
            call(
                "cumprn",
                vec![num(0.005), num(60.0), num(10000.0), num(1.0), num(60.0)],
            ),
            -10000.0,
            1e-8,
        ),
    ] {
        assert_close(eval_real(expr), expected, tol, label);
    }
    let nom = eval_real(call("nom", vec![num(0.061_677_811_864_498_28), num(12.0)]));
    assert_close(nom, 0.06, 1e-10, "nom");
    // pmt = ipmt + ppmt identity.
    let pmt = eval_real(call("pmt", vec![num(0.005), num(60.0), num(10000.0)]));
    let ipmt = eval_real(call(
        "ipmt",
        vec![num(0.005), num(36.0), num(60.0), num(10000.0)],
    ));
    let ppmt = eval_real(call(
        "ppmt",
        vec![num(0.005), num(36.0), num(60.0), num(10000.0)],
    ));
    assert_close(ipmt + ppmt, pmt, 1e-12, "ipmt+ppmt=pmt");
    // Unit-preserving amount functions.
    let loan = qty_expr(10000.0, "m");
    let payment = eval(call("pmt", vec![num(0.005), num(60.0), loan])).unwrap();
    let Value::Quantity(q) = payment else {
        panic!("expected quantity");
    };
    assert_eq!(q.dim, Dimension::LENGTH);
    assert_close(q.value.re(), -193.328_015_294_282_7, 1e-9, "pmt units");
    assert!(matches!(
        eval(call("irr", vec![Expr::Vector(vec![num(1.0), num(2.0)])])),
        Err(ValueError::InvalidArgument(_))
    ));
}

#[test]
fn function_doc_registry_covers_builtins() {
    let docs = all_function_docs();
    assert!(docs.len() > 100);
    let mut names = std::collections::HashSet::new();
    for doc in docs {
        assert!(
            names.insert(doc.name),
            "duplicate FunctionDoc name {}",
            doc.name
        );
        assert!(
            !doc.signature.is_empty(),
            "empty signature for {}",
            doc.name
        );
        assert!(!doc.summary.is_empty(), "empty summary for {}", doc.name);
        assert!(!doc.category.as_str().is_empty());
    }
    let required = [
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
        "strlen",
        "substr",
        "concat",
        "search",
        "num2str",
        "str2num",
        "str2vec",
        "vec2str",
        "error",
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
        "sin",
        "cos",
        "lsolve",
        "svd",
        "det",
        "deriv",
        "pderiv",
        "integral",
        "integrate",
        "romberg",
        "limit",
        "limitleft",
        "limitright",
        "gradient",
        "grad",
        "phi",
        "lnγ",
        "matrix_transpose",
        "row_selector",
        "column_selector",
        "matrix_inverse",
    ];
    for name in required {
        assert!(
            docs.iter().any(|doc| doc.name == name),
            "registry is missing {name}"
        );
    }
    let doc = function_doc("erf").expect("erf doc");
    assert_eq!(doc.category, FunctionCategory::Special);
    assert_eq!(function_doc("ERF"), Some(doc));
    assert_eq!(
        function_doc("J0").unwrap().category,
        FunctionCategory::Bessel
    );
    assert_eq!(
        function_doc("fv").unwrap().category,
        FunctionCategory::Finance
    );
    assert!(function_doc("ceiling_not_a_function").is_none());
}
