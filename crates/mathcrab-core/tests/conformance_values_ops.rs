//! TP-02 conformance test suite for `mathcrab-core` value model, checked numeric
//! operations, value arithmetic/comparisons/logical/sentinels, affine
//! temperatures, array/range boundaries, formatting options, and diagnostics.
//!
//! Spec: `docs/specs/core-value-eval.md` (authority: RFC 0001).

use std::collections::HashMap;
use std::error::Error;
use std::f64::consts::{E, FRAC_PI_2, FRAC_PI_4, PI};
use std::sync::Arc;

use mathcrab_core::{
    BinOp, CompareOp, Complex, ComplexForm, Dimension, Environment, EvalError, Expr, FormatOptions,
    FunctionValue, LogicalOp, MAX_CALL_DEPTH, MAX_RANGE_LEN, Matrix, Number, Quantity,
    QuantityValue, RangeValue, UnitError, Value, ValueError, ValueKind, format_value,
    is_affine_unit, is_reserved_name, is_valid_identifier, lookup_unit_info,
};

const TOL: f64 = 1e-12;

/// Assert two finite floats agree within relative/absolute tolerance `tol`.
fn assert_approx(actual: f64, expected: f64, tol: f64, context: &str) {
    assert!(
        actual.is_finite() && expected.is_finite(),
        "{context}: expected finite values, got actual={actual:?}, expected={expected:?}"
    );
    let diff = (actual - expected).abs();
    let scale = expected.abs().max(actual.abs());
    let limit = if scale > 0.0 { tol * scale } else { tol };
    assert!(
        diff <= limit.max(tol),
        "{context}: actual={actual:.17e}, expected={expected:.17e}, diff={diff:.3e}, limit={limit:.3e}"
    );
}

fn assert_complex_approx(actual: Number, expected_re: f64, expected_im: f64, tol: f64, ctx: &str) {
    assert_approx(actual.re(), expected_re, tol, &format!("{ctx} (re)"));
    assert_approx(actual.im(), expected_im, tol, &format!("{ctx} (im)"));
}

fn assert_no_negative_zero_number(n: Number, ctx: &str) {
    if n.re() == 0.0 {
        assert!(
            n.re().is_sign_positive(),
            "{ctx}: real component is negative zero: {n:?}"
        );
    }
    if n.im() == 0.0 {
        assert!(
            n.im().is_sign_positive(),
            "{ctx}: imaginary component is negative zero: {n:?}"
        );
    }
}

fn real(x: f64) -> Value {
    Value::Number(Number::real(x).unwrap())
}

fn cnum(re: f64, im: f64) -> Number {
    Number::complex(re, im).unwrap()
}

fn cval(re: f64, im: f64) -> Value {
    Value::Number(cnum(re, im))
}

fn qty(si: f64, dim: Dimension, display: Option<&str>) -> Value {
    Value::quantity(Number::real(si).unwrap(), dim, display.map(str::to_string)).unwrap()
}

fn cqty(re: f64, im: f64, dim: Dimension, display: Option<&str>) -> Value {
    Value::quantity(cnum(re, im), dim, display.map(str::to_string)).unwrap()
}

fn temp_point(value: f64, unit: &str) -> Value {
    let info = lookup_unit_info(unit).expect("known affine temperature unit");
    assert!(info.scale.is_affine(), "{unit} must be affine");
    let si = info.scale.to_si(value);
    Value::Quantity(
        QuantityValue::new(
            Number::real(si).unwrap(),
            Dimension::TEMPERATURE,
            Some(unit.to_string()),
        )
        .unwrap(),
    )
}

fn temp_interval(kelvin: f64, display: Option<&str>) -> Value {
    qty(kelvin, Dimension::TEMPERATURE, display)
}

fn binary(op: BinOp, lhs: Expr, rhs: Expr) -> Expr {
    Expr::Binary {
        op,
        lhs: Box::new(lhs),
        rhs: Box::new(rhs),
    }
}

fn compare(op: CompareOp, lhs: Expr, rhs: Expr) -> Expr {
    Expr::Compare {
        op,
        lhs: Box::new(lhs),
        rhs: Box::new(rhs),
    }
}

fn logical(op: LogicalOp, lhs: Expr, rhs: Expr) -> Expr {
    Expr::Logical {
        op,
        lhs: Box::new(lhs),
        rhs: Box::new(rhs),
    }
}

fn call(name: &str, args: Vec<Expr>) -> Expr {
    Expr::Call {
        name: name.to_string(),
        args,
    }
}

fn eval_with_env(env: &Environment, expr: Expr) -> Result<Value, ValueError> {
    env.eval(&expr)
}

fn eval_fresh(expr: Expr) -> Result<Value, ValueError> {
    Environment::new().eval(&expr)
}

// ============================================================================
// 1. Number & Complex constructors, canonicalisation, and helpers
// ============================================================================

#[test]
fn number_constructors_enforce_finite_and_canonicalisation_invariants() {
    for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        assert_eq!(Number::real(bad), Err(ValueError::NonFiniteResult));
        assert_eq!(Number::complex(bad, 0.0), Err(ValueError::NonFiniteResult));
        assert_eq!(Number::complex(bad, 1.0), Err(ValueError::NonFiniteResult));
        assert_eq!(Number::complex(0.0, bad), Err(ValueError::NonFiniteResult));
        assert_eq!(Number::complex(1.0, bad), Err(ValueError::NonFiniteResult));
        assert_eq!(Number::complex(bad, bad), Err(ValueError::NonFiniteResult));
        assert_eq!(
            Number::from_complex(Complex::new(bad, 1.0)),
            Err(ValueError::NonFiniteResult)
        );
        assert_eq!(
            Number::from_complex(Complex::new(1.0, bad)),
            Err(ValueError::NonFiniteResult)
        );
    }

    // Negative-zero canonicalisation and zero-imaginary folding.
    let rz = Number::real(-0.0).unwrap();
    assert_eq!(rz, Number::Real(0.0));
    assert_no_negative_zero_number(rz, "Number::real(-0.0)");
    assert!(rz.is_real());
    assert!(rz.is_zero());

    let cz_both = Number::complex(-0.0, -0.0).unwrap();
    assert_eq!(cz_both, Number::Real(0.0));
    assert_no_negative_zero_number(cz_both, "Number::complex(-0.0, -0.0)");
    assert!(cz_both.is_real());
    assert!(cz_both.is_zero());

    let cz_re = Number::complex(-0.0, 2.0).unwrap();
    assert_eq!(cz_re, Number::Complex(Complex { re: 0.0, im: 2.0 }));
    assert_no_negative_zero_number(cz_re, "Number::complex(-0.0, 2.0)");
    assert!(!cz_re.is_real());
    assert!(!cz_re.is_zero());

    let cz_im = Number::from_complex(Complex::new(-5.0, -0.0)).unwrap();
    assert_eq!(cz_im, Number::Real(-5.0));
    assert!(cz_im.is_real());

    // Real helpers: re, im, conj, abs, magnitude, to_complex.
    let neg = Number::real(-7.5).unwrap();
    assert_eq!(neg.re(), -7.5);
    assert_eq!(neg.im(), 0.0);
    assert!(neg.is_real());
    assert!(!neg.is_zero());
    assert_eq!(neg.conj(), Number::Real(-7.5));
    assert_eq!(neg.abs().unwrap(), Number::Real(7.5));
    assert_eq!(neg.magnitude().unwrap(), 7.5);
    assert_eq!(neg.to_complex(), Complex::new(-7.5, 0.0));

    // Conj on uncanonicalised raw variants also canonicalises negative zero and im == 0.
    let raw_neg_zero = Number::Real(-0.0).conj();
    assert_no_negative_zero_number(raw_neg_zero, "conj(Real(-0.0))");
    let raw_zero_im = Number::Complex(Complex { re: -0.0, im: -0.0 }).conj();
    assert_eq!(raw_zero_im, Number::Real(0.0));
    assert_no_negative_zero_number(raw_zero_im, "conj(Complex(-0.0, -0.0))");

    // Complex magnitude uses hypot: avoids avoidable overflow at 1e300, rejects true overflow above f64::MAX.
    let large = cnum(3e300, 4e300);
    assert_approx(large.magnitude().unwrap(), 5e300, TOL, "|3e300 + 4e300i|");
    assert_approx(large.abs().unwrap().re(), 5e300, TOL, "abs(3e300 + 4e300i)");
    let overflow_mag = cnum(1.5e308, 1.5e308);
    assert_eq!(overflow_mag.magnitude(), Err(ValueError::NonFiniteResult));
    assert_eq!(overflow_mag.abs(), Err(ValueError::NonFiniteResult));

    // Complex::is_zero and Complex::conjugate.
    assert!(Complex::new(0.0, 0.0).is_zero());
    assert!(Complex::new(-0.0, -0.0).is_zero());
    assert!(!Complex::new(0.0, 1e-300).is_zero());
    let cj = Complex::new(-0.0, 3.0).conjugate();
    assert!(cj.re.is_sign_positive() && cj.re == 0.0);
    assert_eq!(cj.im, -3.0);

    // Number Display covers real and complex canonical spellings.
    assert_eq!(Number::real(42.0).unwrap().to_string(), "42");
    assert_eq!(cnum(0.0, 1.0).to_string(), "i");
    assert_eq!(cnum(0.0, -1.0).to_string(), "-i");
    assert_eq!(cnum(0.0, 2.5).to_string(), "2.5i");
    assert_eq!(cnum(0.0, -2.5).to_string(), "-2.5i");
    assert_eq!(cnum(3.0, 1.0).to_string(), "3 + i");
    assert_eq!(cnum(3.0, -1.0).to_string(), "3 - i");
    assert_eq!(cnum(3.0, 4.0).to_string(), "3 + 4i");
    assert_eq!(cnum(3.0, -4.0).to_string(), "3 - 4i");
}

// ============================================================================
// 2. Checked numeric operations, powers, complex branches, and negative zero
// ============================================================================

#[test]
fn checked_numeric_ops_cover_complex_scaling_overflows_and_poles() {
    // Smith-scaled complex division avoids intermediate |b|^2 overflow at 1e300.
    let big_z = cnum(3e300, 4e300);
    assert_complex_approx(big_z.checked_div(big_z).unwrap(), 1.0, 0.0, TOL, "z/z");
    assert_complex_approx(
        cnum(4e300, 3e300).checked_div(cnum(1e300, 2e300)).unwrap(),
        2.0,
        -1.0,
        TOL,
        "(4+3i)/(1+2i) scaled",
    );

    // Complex division by zero (real or complex numerator).
    let zero = Number::real(0.0).unwrap();
    assert_eq!(zero.checked_div(zero), Err(ValueError::DivisionByZero));
    assert_eq!(
        cnum(1.0, 2.0).checked_div(zero),
        Err(ValueError::DivisionByZero)
    );
    assert_eq!(
        cnum(1.0, 2.0).checked_div(Number::Complex(Complex::new(0.0, 0.0))),
        Err(ValueError::DivisionByZero)
    );

    // Overflow to NonFiniteResult in add, sub, mul, div, complex mul, complex div.
    let huge = Number::real(1e308).unwrap();
    let tiny = Number::real(1e-308).unwrap();
    assert_eq!(
        huge.checked_sub(huge.checked_neg().unwrap()),
        Err(ValueError::NonFiniteResult)
    );
    assert_eq!(huge.checked_div(tiny), Err(ValueError::NonFiniteResult));
    assert_eq!(
        cnum(1e200, 1e200).checked_mul(cnum(1e200, 1e200)),
        Err(ValueError::NonFiniteResult)
    );
    assert_eq!(
        cnum(1e308, 0.0).checked_div(cnum(0.0, 1e-308)),
        Err(ValueError::NonFiniteResult)
    );

    // Real-axis result folding after complex arithmetic.
    let z = cnum(3.0, 4.0);
    let prod = z.checked_mul(z.conj()).unwrap();
    assert_eq!(prod, Number::Real(25.0));
    assert!(prod.is_real());
    let sum = z.checked_add(z.conj()).unwrap();
    assert_eq!(sum, Number::Real(6.0));
    assert!(sum.is_real());
    let diff = z.checked_sub(z).unwrap();
    assert_eq!(diff, Number::Real(0.0));
    assert_no_negative_zero_number(diff, "z - z");
    let quot = z.checked_div(z).unwrap();
    assert_eq!(quot, Number::Real(1.0));
    assert!(quot.is_real());
}

#[test]
fn checked_pow_covers_zero_negative_extreme_and_principal_complex_cases() {
    let zero = Number::real(0.0).unwrap();
    let one = Number::real(1.0).unwrap();
    let two = Number::real(2.0).unwrap();

    // 0^0, 0^positive, 0^negative, 0^complex.
    assert_eq!(zero.checked_pow(zero).unwrap(), Number::Real(1.0));
    assert_eq!(
        zero.checked_pow(Number::real(0.5).unwrap()).unwrap(),
        Number::Real(0.0)
    );
    assert_eq!(
        zero.checked_pow(Number::real(3.0).unwrap()).unwrap(),
        Number::Real(0.0)
    );
    assert_eq!(
        zero.checked_pow(Number::real(-0.5).unwrap()),
        Err(ValueError::DivisionByZero)
    );
    assert_eq!(
        zero.checked_pow(Number::real(-1.0).unwrap()),
        Err(ValueError::DivisionByZero)
    );
    assert_eq!(
        zero.checked_pow(cnum(0.0, 1.0)),
        Err(ValueError::DivisionByZero)
    );
    assert_eq!(
        zero.checked_pow(cnum(1.0, 1.0)),
        Err(ValueError::DivisionByZero)
    );

    // Negative real base with integer exponents (even/odd/negative).
    let neg_two = Number::real(-2.0).unwrap();
    assert_eq!(
        neg_two.checked_pow(Number::real(0.0).unwrap()).unwrap(),
        Number::Real(1.0)
    );
    assert_eq!(
        neg_two.checked_pow(Number::real(2.0).unwrap()).unwrap(),
        Number::Real(4.0)
    );
    assert_eq!(
        neg_two.checked_pow(Number::real(3.0).unwrap()).unwrap(),
        Number::Real(-8.0)
    );
    assert_eq!(
        neg_two.checked_pow(Number::real(-2.0).unwrap()).unwrap(),
        Number::Real(0.25)
    );
    assert_eq!(
        neg_two.checked_pow(Number::real(-3.0).unwrap()).unwrap(),
        Number::Real(-0.125)
    );

    // Extreme exponents above and below MAX_EXACT_INT_F64.
    assert_eq!(
        two.checked_pow(Number::real(1024.0).unwrap()),
        Err(ValueError::NonFiniteResult)
    );
    assert_eq!(
        two.checked_pow(Number::real(1e20).unwrap()),
        Err(ValueError::NonFiniteResult)
    );
    assert_eq!(
        Number::real(0.5)
            .unwrap()
            .checked_pow(Number::real(1e20).unwrap())
            .unwrap(),
        Number::Real(0.0)
    );
    assert_eq!(
        Number::real(-1.0)
            .unwrap()
            .checked_pow(Number::real(1e20).unwrap())
            .unwrap(),
        Number::Real(1.0)
    );
    assert_eq!(
        Number::real(0.5)
            .unwrap()
            .checked_pow(Number::real(-1e20).unwrap()),
        Err(ValueError::NonFiniteResult)
    );
    assert_eq!(
        Number::real(1e-308)
            .unwrap()
            .checked_pow(Number::real(-2.0).unwrap()),
        Err(ValueError::NonFiniteResult)
    );

    // Complex base with integer exponents (0, negative, overflow).
    let z = cnum(1.0, 1.0);
    assert_eq!(z.checked_pow(zero).unwrap(), one);
    assert_complex_approx(
        z.checked_pow(Number::real(-2.0).unwrap()).unwrap(),
        0.0,
        -0.5,
        TOL,
        "(1+i)^-2",
    );
    assert_eq!(
        z.checked_pow(Number::real(10_000.0).unwrap()),
        Err(ValueError::NonFiniteResult)
    );
    assert_eq!(
        cnum(0.0, 1.0)
            .checked_pow(Number::real(4.0).unwrap())
            .unwrap(),
        Number::Real(1.0)
    );

    // Principal complex powers: (-1)^0.5 = i, i^i = e^(-pi/2), 2^i = cos(ln 2) + i sin(ln 2).
    assert_complex_approx(
        Number::real(-1.0)
            .unwrap()
            .checked_pow(Number::real(0.5).unwrap())
            .unwrap(),
        0.0,
        1.0,
        TOL,
        "(-1)^0.5",
    );
    let i_to_i = cnum(0.0, 1.0).checked_pow(cnum(0.0, 1.0)).unwrap();
    assert_complex_approx(i_to_i, (-FRAC_PI_2).exp(), 0.0, TOL, "i^i");
    let two_to_i = two.checked_pow(cnum(0.0, 1.0)).unwrap();
    assert_complex_approx(two_to_i, 2.0_f64.ln().cos(), 2.0_f64.ln().sin(), TOL, "2^i");
}

#[test]
fn negative_zero_never_escapes_numeric_operations() {
    let nz = Number::real(-0.0).unwrap();
    let pz = Number::real(0.0).unwrap();
    let neg_one = Number::real(-1.0).unwrap();
    let i = cnum(0.0, 1.0);

    let results = [
        ("nz + nz", nz.checked_add(nz).unwrap()),
        ("pz - pz", pz.checked_sub(pz).unwrap()),
        ("neg_one * pz", neg_one.checked_mul(pz).unwrap()),
        ("pz / neg_one", pz.checked_div(neg_one).unwrap()),
        ("-pz", pz.checked_neg().unwrap()),
        ("-nz", nz.checked_neg().unwrap()),
        ("i * pz", i.checked_mul(pz).unwrap()),
        ("pz / i", pz.checked_div(i).unwrap()),
        (
            "(-0.0)^3",
            nz.checked_pow(Number::real(3.0).unwrap()).unwrap(),
        ),
        ("sqrt(0)", pz.sqrt().unwrap()),
        ("sin(0)", nz.sin().unwrap()),
        ("tan(0)", nz.tan().unwrap()),
        ("asin(0)", nz.asin().unwrap()),
        ("atan(0)", nz.atan().unwrap()),
        ("sinh(0)", nz.sinh().unwrap()),
        ("tanh(0)", nz.tanh().unwrap()),
        ("asinh(0)", nz.asinh().unwrap()),
        ("atanh(0)", nz.atanh().unwrap()),
        ("conj(0)", nz.conj()),
        ("abs(0)", nz.abs().unwrap()),
    ];
    for (label, num) in results {
        assert_no_negative_zero_number(num, label);
    }

    // Value-level arithmetic and negation also canonicalise negative zero.
    let m = qty(0.0, Dimension::LENGTH, Some("m"));
    let neg_m = m.checked_neg().unwrap();
    let Value::Quantity(q) = neg_m else {
        panic!("expected quantity");
    };
    assert_no_negative_zero_number(q.value, "-(0 m)");
    let sub_m = m.checked_sub(&m).unwrap();
    let Value::Quantity(q2) = sub_m else {
        panic!("expected quantity");
    };
    assert_no_negative_zero_number(q2.value, "0 m - 0 m");
}

#[test]
fn complex_arg_quadrants_and_branch_cut_limits() {
    // Axis and quadrant values on Complex::arg (excluding the -0.0 bug tested separately).
    assert_approx(Complex::new(1.0, 0.0).arg().unwrap(), 0.0, TOL, "arg(1)");
    assert_approx(
        Complex::new(0.0, 1.0).arg().unwrap(),
        FRAC_PI_2,
        TOL,
        "arg(i)",
    );
    assert_approx(Complex::new(-1.0, 0.0).arg().unwrap(), PI, TOL, "arg(-1)");
    assert_approx(
        Complex::new(0.0, -1.0).arg().unwrap(),
        -FRAC_PI_2,
        TOL,
        "arg(-i)",
    );
    assert_approx(
        Complex::new(1.0, 1.0).arg().unwrap(),
        FRAC_PI_4,
        TOL,
        "arg(1+i)",
    );
    assert_approx(
        Complex::new(-1.0, 1.0).arg().unwrap(),
        3.0 * FRAC_PI_4,
        TOL,
        "arg(-1+i)",
    );
    assert_approx(
        Complex::new(-1.0, -1.0).arg().unwrap(),
        -3.0 * FRAC_PI_4,
        TOL,
        "arg(-1-i)",
    );
    assert_approx(
        Complex::new(1.0, -1.0).arg().unwrap(),
        -FRAC_PI_4,
        TOL,
        "arg(1-i)",
    );

    // Approaching the branch cut on the negative real axis from above (+pi) vs below (-pi).
    let above = cnum(-1.0, 1e-12).arg().unwrap();
    let below = cnum(-1.0, -1e-12).arg().unwrap();
    assert!(above > 0.0 && above <= PI, "above cut arg={above}");
    assert!(below > -PI && below < 0.0, "below cut arg={below}");
    assert_approx(above, PI, 1e-11, "above cut approaches +pi");
    assert_approx(below, -PI, 1e-11, "below cut approaches -pi");

    // Non-finite complex arg rejected.
    assert_eq!(
        Complex::new(f64::NAN, 1.0).arg(),
        Err(ValueError::NonFiniteResult)
    );
}

/// DISCREPANCY REPRODUCER #1 (RFC 0001 §3 / `core-value-eval.md`):
/// Principal branch requires `arg(z) ∈ (-π, π]` with `arg(+1) = 0` and `arg(-1) = +π`.
/// `Number::arg` currently calls `x.atan2(0.0)` (swapped arguments) for `Number::Real(x)`,
/// returning `+π/2` for positive reals and `-π/2` for negative reals instead of `0` and `+π`.
#[test]
fn real_arg_matches_principal_branch() {
    assert_approx(
        Number::real(1.0).unwrap().arg().unwrap(),
        0.0,
        TOL,
        "Number::real(1.0).arg()",
    );
    assert_approx(
        Number::real(-1.0).unwrap().arg().unwrap(),
        PI,
        TOL,
        "Number::real(-1.0).arg()",
    );
    assert!(matches!(
        Number::real(0.0).unwrap().arg(),
        Err(ValueError::InvalidArgument(_))
    ));

    // Same contract through the `arg` builtin.
    let arg_pos = eval_fresh(call("arg", vec![Expr::Number(5.0)])).unwrap();
    let Value::Number(Number::Real(theta_pos)) = arg_pos else {
        panic!("expected real number, got {arg_pos:?}");
    };
    assert_approx(theta_pos, 0.0, TOL, "arg(5)");

    let arg_neg = eval_fresh(call("arg", vec![Expr::Number(-5.0)])).unwrap();
    let Value::Number(Number::Real(theta_neg)) = arg_neg else {
        panic!("expected real number, got {arg_neg:?}");
    };
    assert_approx(theta_neg, PI, TOL, "arg(-5)");
}

/// DISCREPANCY REPRODUCER #3 (RFC 0001 §1, §3 / `numeric.rs` doc comments):
/// `Complex::new` documents that it canonicalises `-0.0` and `Complex::arg` documents
/// principal range `(-π, π]`. `Complex::new(-1.0, -0.0)` preserves `-0.0`, causing
/// `arg()` to return `-π` (excluded by the open lower bound `-π`).
#[test]
fn complex_new_and_arg_respect_negative_zero_and_branch_cut() {
    let z = Complex::new(-1.0, -0.0);
    assert!(
        z.im.is_sign_positive(),
        "Complex::new should canonicalise -0.0 to +0.0, got {z:?}"
    );
    let theta = z.arg().unwrap();
    assert!(
        theta > -PI && theta <= PI,
        "Complex::arg must lie in (-pi, pi], got {theta}"
    );
    assert_approx(theta, PI, TOL, "Complex::new(-1.0, -0.0).arg()");
}

#[test]
fn complex_transcendental_identities_real_folding_and_poles() {
    // Branch-cut and lifted real inputs.
    assert_eq!(Number::real(-4.0).unwrap().sqrt().unwrap(), cnum(0.0, 2.0));
    assert_complex_approx(
        Number::real(-E).unwrap().ln().unwrap(),
        1.0,
        PI,
        TOL,
        "ln(-e)",
    );
    assert_complex_approx(
        Number::real(-100.0).unwrap().log10().unwrap(),
        2.0,
        PI / 10.0_f64.ln(),
        TOL,
        "log10(-100)",
    );
    assert_complex_approx(
        Number::real(-8.0).unwrap().log2().unwrap(),
        3.0,
        PI / 2.0_f64.ln(),
        TOL,
        "log2(-8)",
    );

    // asin(2), acos(2), acosh(0.5), atanh(2) lift to complex and invert cleanly.
    let asin2 = Number::real(2.0).unwrap().asin().unwrap();
    assert!(!asin2.is_real());
    assert_complex_approx(asin2.sin().unwrap(), 2.0, 0.0, TOL, "sin(asin(2))");

    let acos2 = Number::real(2.0).unwrap().acos().unwrap();
    assert!(!acos2.is_real());
    assert_complex_approx(acos2.cos().unwrap(), 2.0, 0.0, TOL, "cos(acos(2))");

    let acosh_half = Number::real(0.5).unwrap().acosh().unwrap();
    assert!(!acosh_half.is_real());
    assert_complex_approx(
        acosh_half.cosh().unwrap(),
        0.5,
        0.0,
        TOL,
        "cosh(acosh(0.5))",
    );

    let atanh2 = Number::real(2.0).unwrap().atanh().unwrap();
    assert!(!atanh2.is_real());
    assert_complex_approx(atanh2.tanh().unwrap(), 2.0, 0.0, TOL, "tanh(atanh(2))");

    // Complex round-trip identities on a generic complex point z = 0.4 + 0.7i.
    let z = cnum(0.4, 0.7);
    let r = z.sqrt().unwrap();
    assert_complex_approx(r.checked_mul(r).unwrap(), z.re(), z.im(), TOL, "sqrt(z)^2");
    assert_complex_approx(
        z.ln().unwrap().exp().unwrap(),
        z.re(),
        z.im(),
        TOL,
        "exp(ln(z))",
    );
    assert_complex_approx(
        Number::real(10.0)
            .unwrap()
            .checked_pow(z.log10().unwrap())
            .unwrap(),
        z.re(),
        z.im(),
        TOL,
        "10^log10(z)",
    );
    assert_complex_approx(
        Number::real(2.0)
            .unwrap()
            .checked_pow(z.log2().unwrap())
            .unwrap(),
        z.re(),
        z.im(),
        TOL,
        "2^log2(z)",
    );
    assert_complex_approx(
        z.asin().unwrap().sin().unwrap(),
        z.re(),
        z.im(),
        TOL,
        "sin(asin(z))",
    );
    assert_complex_approx(
        z.acos().unwrap().cos().unwrap(),
        z.re(),
        z.im(),
        TOL,
        "cos(acos(z))",
    );
    assert_complex_approx(
        z.atan().unwrap().tan().unwrap(),
        z.re(),
        z.im(),
        TOL,
        "tan(atan(z))",
    );
    assert_complex_approx(
        z.asinh().unwrap().sinh().unwrap(),
        z.re(),
        z.im(),
        TOL,
        "sinh(asinh(z))",
    );
    assert_complex_approx(
        z.acosh().unwrap().cosh().unwrap(),
        z.re(),
        z.im(),
        TOL,
        "cosh(acosh(z))",
    );
    assert_complex_approx(
        z.atanh().unwrap().tanh().unwrap(),
        z.re(),
        z.im(),
        TOL,
        "tanh(atanh(z))",
    );

    // Real-axis folding when imaginary part is exact zero.
    assert!(Number::real(9.0).unwrap().sqrt().unwrap().is_real());
    assert!(Number::real(1.0).unwrap().ln().unwrap().is_real());
    assert!(Number::real(100.0).unwrap().log10().unwrap().is_real());
    assert!(Number::real(8.0).unwrap().log2().unwrap().is_real());
    assert!(Number::real(0.0).unwrap().asin().unwrap().is_real());
    assert!(Number::real(1.0).unwrap().acos().unwrap().is_real());
    assert!(Number::real(1.0).unwrap().acosh().unwrap().is_real());
    assert!(Number::real(0.0).unwrap().atanh().unwrap().is_real());

    // Poles and non-finite overflows return typed errors.
    let zero = Number::real(0.0).unwrap();
    assert!(matches!(zero.ln(), Err(ValueError::InvalidArgument(_))));
    assert!(matches!(zero.log10(), Err(ValueError::InvalidArgument(_))));
    assert!(matches!(zero.log2(), Err(ValueError::InvalidArgument(_))));
    assert_eq!(
        Number::real(1.0).unwrap().atanh(),
        Err(ValueError::DivisionByZero)
    );
    assert_eq!(
        Number::real(-1.0).unwrap().atanh(),
        Err(ValueError::DivisionByZero)
    );
    assert!(cnum(0.0, 1.0).atan().is_err());
    assert_eq!(cnum(0.0, -1.0).atan(), Err(ValueError::DivisionByZero));
    assert_eq!(
        Number::real(1000.0).unwrap().sinh(),
        Err(ValueError::NonFiniteResult)
    );
    assert_eq!(
        Number::real(1000.0).unwrap().cosh(),
        Err(ValueError::NonFiniteResult)
    );
    assert_eq!(cnum(1000.0, 1.0).exp(), Err(ValueError::NonFiniteResult));
    assert_eq!(cnum(0.0, 1000.0).sin(), Err(ValueError::NonFiniteResult));
    assert_eq!(cnum(0.0, 1000.0).cos(), Err(ValueError::NonFiniteResult));
}

// ============================================================================
// 3. ValueKind, all Value variants, From<Quantity>, as_quantity, AST helpers
// ============================================================================

#[test]
fn value_kinds_variants_sentinels_and_legacy_quantity_conversions() {
    let func = Value::Function(Arc::new(FunctionValue::new(
        Some("f".into()),
        vec!["x".into()],
        Arc::new(Expr::Ident("x".into())),
        Arc::new(HashMap::new()),
    )));
    let cases: [(Value, ValueKind, &str); 10] = [
        (real(1.0), ValueKind::Number, "number"),
        (
            qty(2.0, Dimension::LENGTH, Some("m")),
            ValueKind::Quantity,
            "quantity",
        ),
        (Value::Bool(true), ValueKind::Bool, "boolean"),
        (Value::String("hi".into()), ValueKind::String, "string"),
        (
            Value::vector(vec![real(1.0)]).unwrap(),
            ValueKind::Vector,
            "vector",
        ),
        (
            Value::matrix(1, 1, vec![real(1.0)]).unwrap(),
            ValueKind::Matrix,
            "matrix",
        ),
        (
            Value::range(0.0, 1.0, 2.0, Dimension::DIMENSIONLESS, None).unwrap(),
            ValueKind::Range,
            "range",
        ),
        (func, ValueKind::Function, "function"),
        (
            Value::Error(Box::new(ValueError::DivisionByZero)),
            ValueKind::Error,
            "error",
        ),
        (Value::Undefined, ValueKind::Undefined, "undefined"),
    ];

    for (value, expected_kind, expected_display) in &cases {
        assert_eq!(value.kind(), *expected_kind);
        assert_eq!(expected_kind.to_string(), *expected_display);
        assert_eq!(value.is_error(), *expected_kind == ValueKind::Error);
        assert_eq!(value.is_undefined(), *expected_kind == ValueKind::Undefined);
    }

    // Value::as_quantity succeeds only for real numbers and real non-affine quantities.
    assert_eq!(real(3.5).as_quantity().unwrap(), Quantity::scalar(3.5));
    assert_eq!(
        qty(4.0, Dimension::MASS, Some("kg")).as_quantity().unwrap(),
        Quantity::new(4.0, Dimension::MASS)
    );
    assert_eq!(
        cval(1.0, 2.0).as_quantity(),
        Err(ValueError::TypeMismatch {
            expected: "a real scalar",
            found: ValueKind::Number
        })
    );
    assert_eq!(
        cqty(1.0, 2.0, Dimension::LENGTH, Some("m")).as_quantity(),
        Err(ValueError::TypeMismatch {
            expected: "a real quantity",
            found: ValueKind::Quantity
        })
    );
    assert_eq!(
        temp_point(20.0, "°C").as_quantity(),
        Err(ValueError::TypeMismatch {
            expected: "a real non-affine quantity",
            found: ValueKind::Quantity
        })
    );
    for (value, kind, _) in &cases[2..] {
        assert_eq!(
            value.as_quantity(),
            Err(ValueError::TypeMismatch {
                expected: "a real scalar or quantity",
                found: *kind
            })
        );
    }

    // From<Quantity> canonicalises -0.0, collapses dimensionless, and turns non-finite into Value::Error.
    let from_neg_zero = Value::from(Quantity::scalar(-0.0));
    let Value::Number(n) = from_neg_zero else {
        panic!("expected Number");
    };
    assert_no_negative_zero_number(n, "From<Quantity::scalar(-0.0)>");

    let from_dim_neg_zero = Value::from(Quantity::new(-0.0, Dimension::TIME));
    let Value::Quantity(q) = from_dim_neg_zero else {
        panic!("expected Quantity");
    };
    assert_no_negative_zero_number(q.value, "From<Quantity::new(-0.0, TIME)>");
    assert_eq!(q.display, None);

    for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        assert_eq!(
            Value::from(Quantity::scalar(bad)),
            Value::Error(Box::new(ValueError::NonFiniteResult))
        );
        assert_eq!(
            Value::from(Quantity::new(bad, Dimension::LENGTH)),
            Value::Error(Box::new(ValueError::NonFiniteResult))
        );
    }

    // Public core helper predicates.
    for affine in ["°C", "degC", "℃", "°F", "degF", "℉"] {
        assert!(is_affine_unit(affine), "{affine} should be affine");
    }
    for non_affine in ["K", "°R", "degR", "m", "kg", "deg", "", "unknown_unit"] {
        assert!(!is_affine_unit(non_affine), "{non_affine} is not affine");
    }
    assert!(is_valid_identifier("x"));
    assert!(is_valid_identifier("_a1"));
    assert!(is_valid_identifier("°C"));
    assert!(is_valid_identifier("α_2"));
    assert!(is_valid_identifier("f'"));
    assert!(is_valid_identifier("y''"));
    assert!(is_valid_identifier("x′"));
    assert!(!is_valid_identifier("'"));
    assert!(!is_valid_identifier("′x"));
    assert!(!is_valid_identifier(""));
    assert!(!is_valid_identifier("1x"));
    assert!(!is_valid_identifier("a-b"));
    assert!(!is_valid_identifier("a b"));

    for reserved in ["", "true", "false", "if", "+", ":=", "==", "..", "(", "]"] {
        assert!(is_reserved_name(reserved), "{reserved:?} must be reserved");
    }
    for normal in ["x", "sin", "pi", "degC", "foo_1"] {
        assert!(!is_reserved_name(normal), "{normal:?} is not reserved");
    }
}

// ============================================================================
// 4. Sentinel propagation across operators, arrays, ranges, and functions
// ============================================================================

#[test]
fn sentinel_propagation_across_operators_and_precedence_over_errors() {
    let err_a = Value::Error(Box::new(ValueError::DivisionByZero));
    let err_b = Value::Error(Box::new(ValueError::DimensionMismatch));
    let undef = Value::Undefined;

    // All binary Value ops: Error beats Undefined in both positions, left Error wins,
    // and both beat DivisionByZero / TypeMismatch / DimensionMismatch / InvalidTemperatureOperation.
    let poison_operands = [
        real(0.0),
        Value::Bool(true),
        Value::String("x".into()),
        qty(1.0, Dimension::LENGTH, Some("m")),
        temp_point(20.0, "°C"),
        Value::vector(vec![real(1.0)]).unwrap(),
    ];
    type BinaryValueOp = fn(&Value, &Value) -> Result<Value, ValueError>;
    let ops: [(&str, BinaryValueOp); 5] = [
        ("add", Value::checked_add),
        ("sub", Value::checked_sub),
        ("mul", Value::checked_mul),
        ("div", Value::checked_div),
        ("pow", Value::checked_pow),
    ];

    for (name, op) in ops {
        assert_eq!(
            op(&err_a, &err_b),
            Ok(err_a.clone()),
            "{name}(err_a, err_b)"
        );
        assert_eq!(
            op(&err_a, &undef),
            Ok(err_a.clone()),
            "{name}(err_a, undef)"
        );
        assert_eq!(
            op(&undef, &err_a),
            Ok(err_a.clone()),
            "{name}(undef, err_a)"
        );
        assert_eq!(
            op(&undef, &undef),
            Ok(undef.clone()),
            "{name}(undef, undef)"
        );
        for other in &poison_operands {
            assert_eq!(
                op(&err_a, other),
                Ok(err_a.clone()),
                "{name}(err, {other:?})"
            );
            assert_eq!(
                op(other, &err_a),
                Ok(err_a.clone()),
                "{name}({other:?}, err)"
            );
            assert_eq!(
                op(&undef, other),
                Ok(undef.clone()),
                "{name}(undef, {other:?})"
            );
            assert_eq!(
                op(other, &undef),
                Ok(undef.clone()),
                "{name}({other:?}, undef)"
            );
        }
    }

    // Unary negation and logical NOT.
    assert_eq!(err_a.checked_neg(), Ok(err_a.clone()));
    assert_eq!(undef.checked_neg(), Ok(undef.clone()));

    let mut env = Environment::new();
    env.define("err_a", err_a.clone());
    env.define("err_b", err_b.clone());
    env.define("undef", undef.clone());
    env.define("v", Value::vector(vec![real(10.0), real(20.0)]).unwrap());

    assert_eq!(
        eval_with_env(&env, Expr::Not(Box::new(Expr::Ident("err_a".into())))),
        Ok(err_a.clone())
    );
    assert_eq!(
        eval_with_env(&env, Expr::Not(Box::new(Expr::Ident("undef".into())))),
        Ok(undef.clone())
    );

    // Comparisons: all 6 CompareOps propagate Error before Undefined and before type/dim checks.
    let cmp_ops = [
        CompareOp::Eq,
        CompareOp::Ne,
        CompareOp::Lt,
        CompareOp::Le,
        CompareOp::Gt,
        CompareOp::Ge,
    ];
    for cop in cmp_ops {
        assert_eq!(
            eval_with_env(
                &env,
                compare(
                    cop,
                    Expr::Ident("undef".into()),
                    Expr::Ident("err_a".into())
                )
            ),
            Ok(err_a.clone())
        );
        assert_eq!(
            eval_with_env(
                &env,
                compare(
                    cop,
                    Expr::Ident("err_a".into()),
                    Expr::Ident("undef".into())
                )
            ),
            Ok(err_a.clone())
        );
        assert_eq!(
            eval_with_env(
                &env,
                compare(
                    cop,
                    Expr::Ident("err_a".into()),
                    Expr::Ident("err_b".into())
                )
            ),
            Ok(err_a.clone())
        );
        assert_eq!(
            eval_with_env(
                &env,
                compare(cop, Expr::Bool(true), Expr::Ident("undef".into()))
            ),
            Ok(undef.clone())
        );
    }

    // Logical && / || with sentinels (respecting short-circuit on lhs).
    assert_eq!(
        eval_with_env(
            &env,
            logical(
                LogicalOp::And,
                Expr::Ident("err_a".into()),
                Expr::Bool(true)
            )
        ),
        Ok(err_a.clone())
    );
    assert_eq!(
        eval_with_env(
            &env,
            logical(
                LogicalOp::And,
                Expr::Bool(true),
                Expr::Ident("err_a".into())
            )
        ),
        Ok(err_a.clone())
    );
    assert_eq!(
        eval_with_env(
            &env,
            logical(
                LogicalOp::And,
                Expr::Bool(true),
                Expr::Ident("undef".into())
            )
        ),
        Ok(undef.clone())
    );
    assert_eq!(
        eval_with_env(
            &env,
            logical(
                LogicalOp::Or,
                Expr::Bool(false),
                Expr::Ident("err_a".into())
            )
        ),
        Ok(err_a.clone())
    );
    assert_eq!(
        eval_with_env(
            &env,
            logical(
                LogicalOp::Or,
                Expr::Bool(false),
                Expr::Ident("undef".into())
            )
        ),
        Ok(undef.clone())
    );

    // Arrays (vector & matrix) and ranges: Error beats Undefined regardless of position.
    assert_eq!(
        eval_with_env(
            &env,
            Expr::Matrix {
                rows: 1,
                cols: 2,
                data: vec![Expr::Ident("undef".into()), Expr::Ident("err_a".into())],
            }
        ),
        Ok(err_a.clone())
    );
    assert_eq!(
        eval_with_env(
            &env,
            Expr::Matrix {
                rows: 1,
                cols: 2,
                data: vec![Expr::Number(1.0), Expr::Ident("undef".into())],
            }
        ),
        Value::matrix(1, 2, vec![real(1.0), undef.clone()])
    );
    assert_eq!(
        eval_with_env(
            &env,
            Expr::Range {
                start: Box::new(Expr::Ident("undef".into())),
                next: Some(Box::new(Expr::Ident("err_a".into()))),
                end: Box::new(Expr::Number(10.0)),
            }
        ),
        Ok(err_a.clone())
    );
    assert_eq!(
        eval_with_env(
            &env,
            Expr::Range {
                start: Box::new(Expr::Number(0.0)),
                next: None,
                end: Box::new(Expr::Ident("undef".into())),
            }
        ),
        Ok(undef.clone())
    );

    // Index with sentinel indices on valid vector.
    assert_eq!(
        eval_with_env(
            &env,
            Expr::Index {
                target: Box::new(Expr::Ident("v".into())),
                indices: vec![Expr::Ident("err_a".into())],
            }
        ),
        Ok(err_a.clone())
    );
    assert_eq!(
        eval_with_env(
            &env,
            Expr::Index {
                target: Box::new(Expr::Ident("v".into())),
                indices: vec![Expr::Ident("undef".into())],
            }
        ),
        Ok(undef.clone())
    );

    // Builtin and `if` sentinel propagation (Error before Undefined, before arity/type checks).
    assert_eq!(
        eval_with_env(
            &env,
            call(
                "max",
                vec![
                    Expr::Ident("undef".into()),
                    Expr::Bool(true),
                    Expr::Ident("err_a".into())
                ]
            )
        ),
        Ok(err_a.clone())
    );
    assert_eq!(
        eval_with_env(
            &env,
            call("sin", vec![Expr::Ident("undef".into()), Expr::Bool(true)])
        ),
        Ok(undef.clone())
    );
    assert_eq!(
        eval_with_env(
            &env,
            call(
                "if",
                vec![
                    Expr::Ident("err_a".into()),
                    Expr::Number(1.0),
                    Expr::Number(2.0)
                ]
            )
        ),
        Ok(err_a.clone())
    );
    assert_eq!(
        eval_with_env(
            &env,
            call(
                "if",
                vec![
                    Expr::Ident("undef".into()),
                    Expr::Number(1.0),
                    Expr::Number(2.0)
                ]
            )
        ),
        Ok(undef.clone())
    );
}

/// DISCREPANCY REPRODUCER #5 (`core-value-eval.md` sentinel precedence):
/// Indexing and function calls are eager, and `Error` must take precedence over
/// `Undefined` across all operand positions. Currently `eval_index` and
/// `eval_bound_call` return early on `Undefined` target/callee before inspecting
/// indices/arguments for `Error`.
#[test]
fn sentinel_error_beats_undefined_in_index_and_bound_call() {
    let err = Value::Error(Box::new(ValueError::DivisionByZero));
    let mut env = Environment::new();
    env.define("undef", Value::Undefined);
    env.define("bad", err.clone());

    let idx_res = eval_with_env(
        &env,
        Expr::Index {
            target: Box::new(Expr::Ident("undef".into())),
            indices: vec![Expr::Ident("bad".into())],
        },
    );
    assert_eq!(
        idx_res,
        Ok(err.clone()),
        "undef[bad] must propagate Error over Undefined"
    );

    let call_res = eval_with_env(&env, call("undef", vec![Expr::Ident("bad".into())]));
    assert_eq!(
        call_res,
        Ok(err),
        "undef(bad) must propagate Error over Undefined"
    );
}

// ============================================================================
// 5. QuantityValue canonicalisation, affine temperature rules, and to_unit
// ============================================================================

/// DISCREPANCY REPRODUCER #2 (RFC 0001 §1 Invariants 2 & 3 / `core-value-eval.md`):
/// `QuantityValue::new` calls `validate_number(value)?;` without rebinding `value`,
/// discarding `-0.0 -> +0.0` canonicalisation and `Complex(re, 0.0) -> Real(re)` folding.
#[test]
fn quantity_value_new_canonicalises_negative_zero_and_zero_imag() {
    let q_nz = QuantityValue::new(Number::Real(-0.0), Dimension::LENGTH, None).unwrap();
    assert_no_negative_zero_number(q_nz.value, "QuantityValue::new(Real(-0.0))");

    let q_zero_im = QuantityValue::new(
        Number::Complex(Complex::new(2.0, 0.0)),
        Dimension::LENGTH,
        Some("m".into()),
    )
    .unwrap();
    assert_eq!(
        q_zero_im.value,
        Number::Real(2.0),
        "QuantityValue::new must fold im == 0.0 to Number::Real"
    );
    assert!(q_zero_im.value.is_real());
    assert_eq!(
        q_zero_im.as_quantity().unwrap(),
        Quantity::new(2.0, Dimension::LENGTH)
    );
}

#[test]
fn quantity_display_preservation_dimension_collapse_and_exponent_limits() {
    // Left-biased display preservation for + / -, fallback to right when left is None.
    let m1 = qty(1.0, Dimension::LENGTH, Some("m"));
    let cm25 = qty(0.25, Dimension::LENGTH, Some("cm"));
    let bare_m = qty(2.0, Dimension::LENGTH, None);

    let sum_lr = m1.checked_add(&cm25).unwrap();
    assert_eq!(format_value(&sum_lr, &FormatOptions::default()), "1.25 m");
    let sum_rl = cm25.checked_add(&m1).unwrap();
    assert_eq!(format_value(&sum_rl, &FormatOptions::default()), "125 cm");
    let sum_fallback = bare_m.checked_add(&cm25).unwrap();
    assert_eq!(
        format_value(&sum_fallback, &FormatOptions::default()),
        "225 cm"
    );

    // Scalar * / preserves display; quantity * / clears display; dimensionless collapses to Number.
    assert_eq!(
        format_value(
            &cm25.checked_mul(&real(4.0)).unwrap(),
            &FormatOptions::default()
        ),
        "100 cm"
    );
    assert_eq!(
        format_value(
            &real(4.0).checked_mul(&cm25).unwrap(),
            &FormatOptions::default()
        ),
        "100 cm"
    );
    assert_eq!(
        format_value(
            &cm25.checked_div(&real(5.0)).unwrap(),
            &FormatOptions::default()
        ),
        "5 cm"
    );
    let ratio = m1.checked_div(&cm25).unwrap();
    assert_eq!(ratio, real(4.0));
    assert_eq!(ratio.kind(), ValueKind::Number);

    let reciprocal = real(1.0)
        .checked_div(&qty(2.0, Dimension::TIME, Some("s")))
        .unwrap();
    let Value::Quantity(rq) = reciprocal else {
        panic!("expected quantity");
    };
    assert_eq!(rq.value, Number::Real(0.5));
    assert_eq!(rq.dim, Dimension([0, 0, -1, 0, 0, 0, 0]));
    assert_eq!(rq.display, None);

    // Dimensioned powers: 0 collapses to Number(1), i8 extremes allowed, out-of-i8 / complex / fractional rejected.
    assert_eq!(m1.checked_pow(&real(0.0)).unwrap(), real(1.0));
    assert_eq!(
        qty(0.0, Dimension::LENGTH, Some("m"))
            .checked_pow(&real(0.0))
            .unwrap(),
        real(1.0)
    );
    assert_eq!(
        qty(0.0, Dimension::LENGTH, Some("m")).checked_pow(&real(-1.0)),
        Err(ValueError::DivisionByZero)
    );
    assert!(m1.checked_pow(&real(127.0)).is_ok());
    assert!(m1.checked_pow(&real(-128.0)).is_ok());
    assert_eq!(
        m1.checked_pow(&real(128.0)),
        Err(ValueError::NonScalarExponent)
    );
    assert_eq!(
        m1.checked_pow(&real(-129.0)),
        Err(ValueError::NonScalarExponent)
    );
    assert_eq!(
        m1.checked_pow(&real(200.0)),
        Err(ValueError::NonScalarExponent)
    );
    assert_eq!(
        m1.checked_pow(&cval(1.0, 1.0)),
        Err(ValueError::NonScalarExponent)
    );
    assert_eq!(m1.checked_pow(&m1), Err(ValueError::NonScalarExponent));
    assert_eq!(
        real(2.0).checked_pow(&m1),
        Err(ValueError::NonScalarExponent)
    );

    // Dimension overflow in pow, mul, and reciprocal div.
    let m100 = qty(1.0, Dimension([100, 0, 0, 0, 0, 0, 0]), None);
    assert_eq!(
        m100.checked_pow(&real(2.0)),
        Err(ValueError::DimensionOverflow)
    );
    assert_eq!(m100.checked_mul(&m100), Err(ValueError::DimensionOverflow));
    let m_neg128 = qty(1.0, Dimension([-128, 0, 0, 0, 0, 0, 0]), None);
    assert_eq!(
        real(1.0).checked_div(&m_neg128),
        Err(ValueError::DimensionOverflow)
    );
    assert_eq!(
        m1.checked_div(&m_neg128),
        Err(ValueError::DimensionOverflow)
    );
}

#[test]
fn affine_temperature_point_and_interval_rules_and_to_unit() {
    let opts = FormatOptions::default();

    // All 4 affine symbols are points; K, °R, degR are linear intervals.
    for sym in ["°C", "degC", "℃", "°F", "degF", "℉"] {
        let p = temp_point(20.0, sym);
        let Value::Quantity(pq) = &p else {
            panic!("expected quantity");
        };
        assert!(pq.is_point(), "{sym} must be a temperature point");
    }
    for lin in ["K", "°R", "degR", "R", "Δ°C", "Δ°F"] {
        let interval = temp_interval(10.0, Some(lin));
        let Value::Quantity(iq) = &interval else {
            panic!("expected quantity");
        };
        assert!(!iq.is_point(), "{lin} must be a linear interval");
    }

    // Exact absolute zero (0 K) is valid; anything below 0 K is rejected.
    let abs_zero_c =
        QuantityValue::new(Number::Real(0.0), Dimension::TEMPERATURE, Some("°C".into())).unwrap();
    assert_eq!(
        format_value(&Value::Quantity(abs_zero_c), &opts),
        "-273.15 °C"
    );
    assert_eq!(
        QuantityValue::new(
            Number::Real(-1e-12),
            Dimension::TEMPERATURE,
            Some("°F".into()),
        ),
        Err(ValueError::TemperatureBelowAbsoluteZero)
    );

    let p20c = temp_point(20.0, "°C"); // 293.15 K
    let p68f = temp_point(68.0, "°F"); // 293.15 K
    let p10c = temp_point(10.0, "°C"); // 283.15 K
    let d5k = temp_interval(5.0, Some("K"));
    let d_neg500k = temp_interval(-500.0, Some("K"));
    let d_exact_drop = temp_interval(293.15, Some("K"));

    // Forbidden point operations.
    assert_eq!(
        p20c.checked_add(&p10c),
        Err(ValueError::InvalidTemperatureOperation)
    );
    assert_eq!(
        p20c.checked_add(&p68f),
        Err(ValueError::InvalidTemperatureOperation)
    );
    assert_eq!(
        d5k.checked_sub(&p20c),
        Err(ValueError::InvalidTemperatureOperation)
    );
    assert_eq!(
        p20c.checked_mul(&real(2.0)),
        Err(ValueError::InvalidTemperatureOperation)
    );
    assert_eq!(
        real(2.0).checked_mul(&p20c),
        Err(ValueError::InvalidTemperatureOperation)
    );
    assert_eq!(
        p20c.checked_mul(&qty(2.0, Dimension::TIME, Some("s"))),
        Err(ValueError::InvalidTemperatureOperation)
    );
    assert_eq!(
        p20c.checked_div(&real(2.0)),
        Err(ValueError::InvalidTemperatureOperation)
    );
    assert_eq!(
        real(2.0).checked_div(&p20c),
        Err(ValueError::InvalidTemperatureOperation)
    );
    assert_eq!(
        p20c.checked_div(&d5k),
        Err(ValueError::InvalidTemperatureOperation)
    );
    assert_eq!(
        p20c.checked_pow(&real(2.0)),
        Err(ValueError::InvalidTemperatureOperation)
    );
    assert_eq!(
        real(2.0).checked_pow(&p20c),
        Err(ValueError::InvalidTemperatureOperation)
    );
    assert_eq!(
        p20c.checked_neg(),
        Err(ValueError::InvalidTemperatureOperation)
    );

    // Allowed point/interval operations.
    // point - point -> linear interval (display cleared, negative delta allowed).
    let diff_neg = p10c.checked_sub(&p20c).unwrap();
    let Value::Quantity(dq) = &diff_neg else {
        panic!("expected quantity");
    };
    assert!(!dq.is_point());
    assert_eq!(dq.display, None);
    assert_approx(dq.value.re(), -10.0, TOL, "10°C - 20°C = -10 K");

    // interval + point and point + interval preserve point display.
    let warmed_lr = p68f.checked_add(&d5k).unwrap();
    let warmed_rl = d5k.checked_add(&p68f).unwrap();
    for res in [&warmed_lr, &warmed_rl] {
        let Value::Quantity(wq) = res else {
            panic!("expected quantity");
        };
        assert!(wq.is_point());
        assert_eq!(wq.display.as_deref(), Some("°F"));
        assert_approx(wq.value.re(), 298.15, TOL, "68°F + 5K");
        assert_eq!(format_value(res, &opts), "77 °F");
    }

    // point - interval preserves point display; exact 0 K allowed; below 0 K rejected.
    let cooled = p20c.checked_sub(&d5k).unwrap();
    assert_eq!(format_value(&cooled, &opts), "15 °C");
    let to_abs_zero = p20c.checked_sub(&d_exact_drop).unwrap();
    assert_eq!(format_value(&to_abs_zero, &opts), "-273.15 °C");
    assert_eq!(
        p20c.checked_add(&d_neg500k),
        Err(ValueError::TemperatureBelowAbsoluteZero)
    );
    assert_eq!(
        d_neg500k.checked_add(&p20c),
        Err(ValueError::TemperatureBelowAbsoluteZero)
    );
    assert_eq!(
        p20c.checked_sub(&temp_interval(300.0, Some("K"))),
        Err(ValueError::TemperatureBelowAbsoluteZero)
    );

    // Point/delta interaction with vectors, matrices, and builtins.
    let mat_pt = Value::matrix(1, 2, vec![p20c.clone(), p10c.clone()]).unwrap();
    let mat_delta = Value::matrix(1, 2, vec![d5k.clone(), d5k.clone()]).unwrap();
    assert_eq!(
        format_value(&mat_pt.checked_add(&mat_delta).unwrap(), &opts),
        "[25 °C, 15 °C]"
    );
    assert_eq!(
        format_value(&mat_pt.checked_sub(&mat_pt).unwrap(), &opts),
        "[0 K, 0 K]"
    );
    assert_eq!(
        mat_pt.checked_mul(&real(2.0)),
        Err(ValueError::InvalidTemperatureOperation)
    );
    assert_eq!(
        mat_pt.checked_neg(),
        Err(ValueError::InvalidTemperatureOperation)
    );

    let mut env = Environment::new();
    env.define("t", p20c.clone());
    env.define("k0", temp_interval(0.0, Some("K")));
    env.define("kneg", temp_interval(-1.0, Some("K")));
    env.define("k293", temp_interval(293.15, Some("K")));
    env.define("cz", cqty(1.0, 2.0, Dimension::TEMPERATURE, Some("K")));
    env.define(
        "imp",
        cqty(3.0, 4.0, lookup_unit_info("Ω").unwrap().dim, Some("Ω")),
    );

    for bad_fn in ["abs", "sqrt", "im"] {
        assert_eq!(
            eval_with_env(&env, call(bad_fn, vec![Expr::Ident("t".into())])),
            Err(ValueError::InvalidTemperatureOperation),
            "{bad_fn}(20 °C) must reject temperature points"
        );
    }
    assert_eq!(
        eval_with_env(
            &env,
            call("polar", vec![Expr::Ident("t".into()), Expr::Number(0.0)])
        ),
        Err(ValueError::InvalidTemperatureOperation)
    );

    // to_unit: affine targets, linear targets, dimensionless, and errors.
    let c_to_f = eval_with_env(
        &env,
        call(
            "to_unit",
            vec![Expr::Ident("t".into()), Expr::String("°F".into())],
        ),
    )
    .unwrap();
    assert_eq!(format_value(&c_to_f, &opts), "68 °F");
    let Value::Quantity(cfq) = &c_to_f else {
        panic!("expected quantity");
    };
    assert!(cfq.is_point());

    // Converting an affine point to a linear unit ("K") clears point status.
    let c_to_k = eval_with_env(
        &env,
        call(
            "to_unit",
            vec![Expr::Ident("t".into()), Expr::String("K".into())],
        ),
    )
    .unwrap();
    let Value::Quantity(ckq) = &c_to_k else {
        panic!("expected quantity");
    };
    assert!(!ckq.is_point());
    assert_eq!(ckq.display.as_deref(), Some("K"));
    assert_approx(ckq.value.re(), 293.15, TOL, "to_unit(20°C, K)");

    // Converting linear K to affine °C produces a point (0 K allowed, < 0 K rejected).
    let k0_to_c = eval_with_env(
        &env,
        call(
            "to_unit",
            vec![Expr::Ident("k0".into()), Expr::String("°C".into())],
        ),
    )
    .unwrap();
    assert_eq!(format_value(&k0_to_c, &opts), "-273.15 °C");
    assert_eq!(
        eval_with_env(
            &env,
            call(
                "to_unit",
                vec![Expr::Ident("kneg".into()), Expr::String("°C".into())],
            )
        ),
        Err(ValueError::TemperatureBelowAbsoluteZero)
    );
    assert_eq!(
        eval_with_env(
            &env,
            call(
                "to_unit",
                vec![Expr::Ident("cz".into()), Expr::String("°C".into())],
            )
        ),
        Err(ValueError::TypeMismatch {
            expected: "a real quantity",
            found: ValueKind::Quantity
        })
    );

    // Complex linear quantity converts cleanly via to_unit.
    let imp_kohm = eval_with_env(
        &env,
        call(
            "to_unit",
            vec![Expr::Ident("imp".into()), Expr::String("kΩ".into())],
        ),
    )
    .unwrap();
    assert_eq!(format_value(&imp_kohm, &opts), "(0.003 + 0.004i) kΩ");

    // Dimensionless number to dimensionless unit vs dimensioned unit, plus invalid target.
    assert_eq!(
        eval_with_env(
            &env,
            call(
                "to_unit",
                vec![Expr::Number(5.0), Expr::String("deg".into())]
            )
        ),
        Ok(real(5.0))
    );
    assert_eq!(
        eval_with_env(
            &env,
            call("to_unit", vec![Expr::Number(5.0), Expr::String("m".into())])
        ),
        Err(ValueError::DimensionMismatch)
    );
    assert_eq!(
        eval_with_env(
            &env,
            call(
                "to_unit",
                vec![Expr::Ident("t".into()), Expr::String("m".into())]
            )
        ),
        Err(ValueError::DimensionMismatch)
    );
    assert_eq!(
        eval_with_env(
            &env,
            call(
                "to_unit",
                vec![Expr::Ident("t".into()), Expr::String("no_such_unit".into())]
            )
        ),
        Err(ValueError::Unit(UnitError::UnknownUnit(
            "no_such_unit".into()
        )))
    );
    assert_eq!(
        eval_with_env(
            &env,
            call("to_unit", vec![Expr::Ident("t".into()), Expr::Number(1.0)])
        ),
        Err(ValueError::TypeMismatch {
            expected: "a string",
            found: ValueKind::Number
        })
    );
}

// ============================================================================
// 6. Matrices, vectors, shapes, powers, and indexing boundaries
// ============================================================================

#[test]
fn matrix_and_vector_invariants_row_major_arithmetic_powers_and_indexing() {
    // Reject ranges and errors as elements and invalid shapes in Matrix::new and Value::vector.
    let func_val = Value::Function(Arc::new(FunctionValue::new(
        None,
        vec![],
        Arc::new(Expr::Number(0.0)),
        Arc::new(HashMap::new()),
    )));
    // Functions may be elements, as the distributions of `montecarlo`.
    assert!(Value::vector(vec![func_val]).is_ok());
    let bad_elements = [
        Value::range(0.0, 1.0, 1.0, Dimension::DIMENSIONLESS, None).unwrap(),
        Value::Error(Box::new(ValueError::DivisionByZero)),
        Value::Number(Number::Real(f64::INFINITY)),
        Value::Number(Number::Complex(Complex::new(1.0, f64::NAN))),
        Value::Quantity(QuantityValue {
            value: Number::Real(1.0),
            dim: Dimension::DIMENSIONLESS,
            display: None,
        }),
        Value::Quantity(QuantityValue {
            value: Number::Real(f64::NAN),
            dim: Dimension::LENGTH,
            display: None,
        }),
    ];
    for bad in bad_elements {
        assert!(
            matches!(
                Value::vector(vec![bad.clone()]),
                Err(ValueError::InvalidArgument(_))
            ),
            "vector must reject {bad:?}"
        );
        assert!(
            matches!(
                Matrix::new(1, 1, vec![bad.clone()]),
                Err(ValueError::InvalidArgument(_))
            ),
            "matrix must reject {bad:?}"
        );
    }

    // Overflowing matrix shape does not panic.
    assert!(matches!(
        Matrix::new(usize::MAX, 2, vec![]),
        Err(ValueError::InvalidArgument(_))
    ));

    // Row-major ordering on a rectangular 2x3 matrix.
    let rect = Value::matrix(
        2,
        3,
        vec![
            real(10.0),
            real(20.0),
            real(30.0),
            real(40.0),
            real(50.0),
            real(60.0),
        ],
    )
    .unwrap();
    let mut env = Environment::new();
    env.define("R", rect.clone());
    env.define("V", Value::vector(vec![real(7.0), real(8.0)]).unwrap());
    env.define(
        "RG",
        Value::range(10.0, 5.0, 20.0, Dimension::DIMENSIONLESS, None).unwrap(),
    );

    let expected_rm = [[10.0, 20.0, 30.0], [40.0, 50.0, 60.0]];
    for (r, row) in expected_rm.iter().enumerate() {
        for (c, val) in row.iter().enumerate() {
            let got = eval_with_env(
                &env,
                Expr::Index {
                    target: Box::new(Expr::Ident("R".into())),
                    indices: vec![Expr::Number(r as f64), Expr::Number(c as f64)],
                },
            );
            assert_eq!(got, Ok(real(*val)), "R[{r}, {c}]");
        }
    }

    // Negative index produces IndexOutOfBounds { axis, index: usize::MAX, len } on all 3 axes.
    let neg_vec = eval_with_env(
        &env,
        Expr::Index {
            target: Box::new(Expr::Ident("V".into())),
            indices: vec![Expr::Number(-1.0)],
        },
    )
    .unwrap_err();
    assert_eq!(
        neg_vec,
        ValueError::IndexOutOfBounds {
            axis: "index",
            index: usize::MAX,
            len: 2
        }
    );
    assert!(neg_vec.to_string().contains("negative index"));

    let neg_row = eval_with_env(
        &env,
        Expr::Index {
            target: Box::new(Expr::Ident("R".into())),
            indices: vec![Expr::Number(-2.0), Expr::Number(0.0)],
        },
    )
    .unwrap_err();
    assert_eq!(
        neg_row,
        ValueError::IndexOutOfBounds {
            axis: "row",
            index: usize::MAX,
            len: 2
        }
    );
    assert!(neg_row.to_string().contains("negative index"));

    let neg_col = eval_with_env(
        &env,
        Expr::Index {
            target: Box::new(Expr::Ident("R".into())),
            indices: vec![Expr::Number(0.0), Expr::Number(-1.0)],
        },
    )
    .unwrap_err();
    assert_eq!(
        neg_col,
        ValueError::IndexOutOfBounds {
            axis: "column",
            index: usize::MAX,
            len: 3
        }
    );
    assert!(neg_col.to_string().contains("negative index"));

    let neg_range = eval_with_env(
        &env,
        Expr::Index {
            target: Box::new(Expr::Ident("RG".into())),
            indices: vec![Expr::Number(-1.0)],
        },
    )
    .unwrap_err();
    assert_eq!(
        neg_range,
        ValueError::IndexOutOfBounds {
            axis: "index",
            index: usize::MAX,
            len: 3
        }
    );

    // String concatenation vs forbidden string arithmetic.
    assert_eq!(
        Value::String("foo".into()).checked_add(&Value::String("bar".into())),
        Ok(Value::String("foobar".into()))
    );
    assert!(matches!(
        Value::String("a".into()).checked_sub(&Value::String("b".into())),
        Err(ValueError::TypeMismatch { .. })
    ));
    assert!(matches!(
        Value::String("a".into()).checked_mul(&real(2.0)),
        Err(ValueError::TypeMismatch { .. })
    ));

    // Additional matrix power boundaries: 0 on unitful square matrix yields dimensionless identity,
    // 0 on non-square rejected, huge exponent > MAX_MATRIX_EXPONENT rejected, quantity exponent rejected.
    let unit_sq = Value::matrix(
        2,
        2,
        vec![
            qty(2.0, Dimension::LENGTH, Some("m")),
            qty(0.0, Dimension::LENGTH, Some("m")),
            qty(0.0, Dimension::LENGTH, Some("m")),
            qty(3.0, Dimension::LENGTH, Some("m")),
        ],
    )
    .unwrap();
    assert_eq!(
        unit_sq.checked_pow(&real(0.0)).unwrap(),
        Value::matrix(2, 2, vec![real(1.0), real(0.0), real(0.0), real(1.0)]).unwrap()
    );
    assert_eq!(
        rect.checked_pow(&real(0.0)),
        Err(ValueError::TypeMismatch {
            expected: "a square matrix for matrix exponentiation",
            found: ValueKind::Matrix
        })
    );
    assert_eq!(
        unit_sq.checked_pow(&real(1e20)),
        Err(ValueError::TypeMismatch {
            expected: "a non-negative integer exponent",
            found: ValueKind::Number
        })
    );
    assert_eq!(
        unit_sq.checked_pow(&qty(2.0, Dimension::LENGTH, Some("m"))),
        Err(ValueError::TypeMismatch {
            expected: "a non-negative integer exponent",
            found: ValueKind::Quantity
        })
    );
    assert_eq!(
        real(2.0).checked_div(&rect).unwrap(),
        Value::matrix(
            2,
            3,
            vec![
                real(0.2),
                real(0.1),
                real(2.0 / 30.0),
                real(0.05),
                real(0.04),
                real(2.0 / 60.0),
            ]
        )
        .unwrap()
    );
    assert_eq!(
        Value::vector(vec![real(2.0), real(4.0)])
            .unwrap()
            .checked_div(&Value::vector(vec![real(1.0), real(2.0)]).unwrap())
            .unwrap(),
        Value::vector(vec![real(2.0), real(2.0)]).unwrap()
    );
}

// ============================================================================
// 7. RangeValue boundaries, huge denominators, and error cases
// ============================================================================

#[test]
fn range_exact_cap_huge_denominators_negative_zero_and_errors() {
    // Exact MAX_RANGE_LEN cap boundary for ascending and descending ranges.
    let max_asc = RangeValue::new(
        0.0,
        1.0,
        (MAX_RANGE_LEN - 1) as f64,
        Dimension::DIMENSIONLESS,
        None,
    )
    .unwrap();
    assert_eq!(max_asc.len(), MAX_RANGE_LEN);
    assert!(!max_asc.is_empty());
    assert_eq!(max_asc.element(0).unwrap(), real(0.0));
    assert_eq!(
        max_asc.element(MAX_RANGE_LEN - 1).unwrap(),
        real((MAX_RANGE_LEN - 1) as f64)
    );
    assert_eq!(
        max_asc.element(MAX_RANGE_LEN),
        Err(ValueError::IndexOutOfBounds {
            axis: "index",
            index: MAX_RANGE_LEN,
            len: MAX_RANGE_LEN
        })
    );
    assert_eq!(
        RangeValue::new(
            0.0,
            1.0,
            MAX_RANGE_LEN as f64,
            Dimension::DIMENSIONLESS,
            None
        ),
        Err(ValueError::RangeTooLong {
            limit: MAX_RANGE_LEN
        })
    );

    let max_desc = RangeValue::new(
        (MAX_RANGE_LEN - 1) as f64,
        -1.0,
        0.0,
        Dimension::DIMENSIONLESS,
        None,
    )
    .unwrap();
    assert_eq!(max_desc.len(), MAX_RANGE_LEN);
    assert_eq!(max_desc.element(MAX_RANGE_LEN - 1).unwrap(), real(0.0));
    assert_eq!(
        RangeValue::new(
            MAX_RANGE_LEN as f64,
            -1.0,
            0.0,
            Dimension::DIMENSIONLESS,
            None
        ),
        Err(ValueError::RangeTooLong {
            limit: MAX_RANGE_LEN
        })
    );

    // Huge denominators / tiny steps / extreme endpoints.
    assert_eq!(
        RangeValue::new(-1e308, 1.0, 1e308, Dimension::DIMENSIONLESS, None),
        Err(ValueError::NonFiniteResult)
    );
    assert_eq!(
        RangeValue::new(0.0, 1e-308, 1e308, Dimension::DIMENSIONLESS, None),
        Err(ValueError::NonFiniteResult)
    );
    assert_eq!(
        RangeValue::new(0.0, 1e-308, 1.0, Dimension::DIMENSIONLESS, None),
        Err(ValueError::RangeTooLong {
            limit: MAX_RANGE_LEN
        })
    );
    let huge_step_two = RangeValue::new(0.0, 1e308, 1e308, Dimension::DIMENSIONLESS, None).unwrap();
    assert_eq!(huge_step_two.len(), 2);
    assert_eq!(huge_step_two.element(1).unwrap(), real(1e308));
    let huge_step_one = RangeValue::new(0.0, 1e308, 1.0, Dimension::DIMENSIONLESS, None).unwrap();
    assert_eq!(huge_step_one.len(), 1);
    assert_eq!(huge_step_one.element(0).unwrap(), real(0.0));

    // Non-finite inputs rejected.
    for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        assert_eq!(
            RangeValue::new(bad, 1.0, 2.0, Dimension::DIMENSIONLESS, None),
            Err(ValueError::NonFiniteResult)
        );
        assert_eq!(
            RangeValue::new(0.0, bad, 2.0, Dimension::DIMENSIONLESS, None),
            Err(ValueError::NonFiniteResult)
        );
        assert_eq!(
            RangeValue::new(0.0, 1.0, bad, Dimension::DIMENSIONLESS, None),
            Err(ValueError::NonFiniteResult)
        );
    }

    // Zero step (-0.0 too) and wrong-direction negative step rejected.
    assert!(matches!(
        RangeValue::new(0.0, -0.0, 5.0, Dimension::DIMENSIONLESS, None),
        Err(ValueError::InvalidRange(_))
    ));
    assert!(matches!(
        RangeValue::new(0.0, -1.0, 5.0, Dimension::DIMENSIONLESS, None),
        Err(ValueError::InvalidRange(_))
    ));

    // start == end works with negative step as well, and canonicalises -0.0.
    let single_neg = RangeValue::new(-0.0, -1.0, -0.0, Dimension::DIMENSIONLESS, None).unwrap();
    assert_eq!(single_neg.len(), 1);
    assert!(single_neg.start.is_sign_positive());
    assert!(single_neg.end.is_sign_positive());
    let Value::Number(el0) = single_neg.element(0).unwrap() else {
        panic!("expected number");
    };
    assert_no_negative_zero_number(el0, "range element(0)");

    // Decimal tolerance includes exact endpoint 0.3 for step 0.1 without drift.
    let tenths = RangeValue::new(0.0, 0.1, 0.3, Dimension::DIMENSIONLESS, None).unwrap();
    assert_eq!(tenths.len(), 4);
    let Value::Number(Number::Real(last)) = tenths.element(3).unwrap() else {
        panic!("expected real");
    };
    assert_approx(last, 0.3, TOL, "0, 0.1 .. 0.3 element(3)");

    // Display validation on RangeValue::new.
    assert_eq!(
        RangeValue::new(0.0, 1.0, 2.0, Dimension::LENGTH, Some("nope".into())),
        Err(ValueError::Unit(UnitError::UnknownUnit("nope".into())))
    );
    assert_eq!(
        RangeValue::new(0.0, 1.0, 2.0, Dimension::LENGTH, Some("s".into())),
        Err(ValueError::DimensionMismatch)
    );
    assert_eq!(
        RangeValue::new(0.0, 1.0, 2.0, Dimension::TEMPERATURE, Some("degF".into())),
        Err(ValueError::InvalidTemperatureOperation)
    );
    let len_range = RangeValue::new(0.0, 0.5, 1.0, Dimension::LENGTH, Some("cm".into())).unwrap();
    assert_eq!(
        len_range.element(1).unwrap(),
        qty(0.5, Dimension::LENGTH, Some("cm"))
    );

    // Expr::Range rejects complex end/next and mixed dimensions.
    assert!(matches!(
        eval_fresh(Expr::Range {
            start: Box::new(Expr::Number(0.0)),
            next: Some(Box::new(Expr::Ident("i".into()))),
            end: Box::new(Expr::Number(2.0)),
        }),
        Err(ValueError::TypeMismatch {
            expected: "a real number",
            found: ValueKind::Number
        })
    ));
    assert!(matches!(
        eval_fresh(Expr::Range {
            start: Box::new(Expr::Number(0.0)),
            next: None,
            end: Box::new(Expr::Ident("m".into())),
        }),
        Err(ValueError::DimensionMismatch)
    ));
}

// ============================================================================
// 8. Value comparisons and logical operators
// ============================================================================

#[test]
fn comparisons_cover_real_complex_quantity_bool_string_and_errors() {
    let mut env = Environment::new();
    env.define("m1", qty(1.0, Dimension::LENGTH, Some("m")));
    env.define("cm100", qty(1.0, Dimension::LENGTH, Some("cm")));
    env.define("cm50", qty(0.5, Dimension::LENGTH, Some("cm")));
    env.define("s1", qty(1.0, Dimension::TIME, Some("s")));
    env.define("z1", cval(3.0, 4.0));
    env.define("z2", cval(3.0, -4.0));
    env.define("zq1", cqty(3.0, 4.0, Dimension::LENGTH, Some("m")));
    env.define("zq2", cqty(3.0, 4.0, Dimension::LENGTH, Some("cm")));
    env.define("t20", temp_point(20.0, "°C"));
    env.define("t30", temp_point(30.0, "°C"));

    // Real ordering and equality (including -0.0 == +0.0).
    assert_eq!(
        eval_with_env(
            &env,
            compare(CompareOp::Eq, Expr::Number(-0.0), Expr::Number(0.0))
        ),
        Ok(Value::Bool(true))
    );
    assert_eq!(
        eval_with_env(
            &env,
            compare(CompareOp::Ne, Expr::Number(1.0), Expr::Number(2.0))
        ),
        Ok(Value::Bool(true))
    );
    assert_eq!(
        eval_with_env(
            &env,
            compare(CompareOp::Lt, Expr::Number(1.0), Expr::Number(2.0))
        ),
        Ok(Value::Bool(true))
    );
    assert_eq!(
        eval_with_env(
            &env,
            compare(CompareOp::Le, Expr::Number(2.0), Expr::Number(2.0))
        ),
        Ok(Value::Bool(true))
    );
    assert_eq!(
        eval_with_env(
            &env,
            compare(CompareOp::Gt, Expr::Number(3.0), Expr::Number(2.0))
        ),
        Ok(Value::Bool(true))
    );
    assert_eq!(
        eval_with_env(
            &env,
            compare(CompareOp::Ge, Expr::Number(2.0), Expr::Number(3.0))
        ),
        Ok(Value::Bool(false))
    );

    // Same-dimension quantities compare in SI regardless of display unit.
    assert_eq!(
        eval_with_env(
            &env,
            compare(
                CompareOp::Eq,
                Expr::Ident("m1".into()),
                Expr::Ident("cm100".into())
            )
        ),
        Ok(Value::Bool(true))
    );
    assert_eq!(
        eval_with_env(
            &env,
            compare(
                CompareOp::Gt,
                Expr::Ident("m1".into()),
                Expr::Ident("cm50".into())
            )
        ),
        Ok(Value::Bool(true))
    );
    assert_eq!(
        eval_with_env(
            &env,
            compare(
                CompareOp::Lt,
                Expr::Ident("t20".into()),
                Expr::Ident("t30".into())
            )
        ),
        Ok(Value::Bool(true))
    );

    // Mismatched dimensions fail with DimensionMismatch on both equality and ordering.
    for op in [
        CompareOp::Eq,
        CompareOp::Ne,
        CompareOp::Lt,
        CompareOp::Le,
        CompareOp::Gt,
        CompareOp::Ge,
    ] {
        assert_eq!(
            eval_with_env(
                &env,
                compare(op, Expr::Ident("m1".into()), Expr::Ident("s1".into()))
            ),
            Err(ValueError::DimensionMismatch)
        );
        assert_eq!(
            eval_with_env(
                &env,
                compare(op, Expr::Ident("m1".into()), Expr::Number(1.0))
            ),
            Err(ValueError::DimensionMismatch)
        );
    }

    // Complex equality/inequality works; complex ordering is rejected with TypeMismatch.
    assert_eq!(
        eval_with_env(
            &env,
            compare(
                CompareOp::Eq,
                Expr::Ident("z1".into()),
                Expr::Ident("z1".into())
            )
        ),
        Ok(Value::Bool(true))
    );
    assert_eq!(
        eval_with_env(
            &env,
            compare(
                CompareOp::Ne,
                Expr::Ident("z1".into()),
                Expr::Ident("z2".into())
            )
        ),
        Ok(Value::Bool(true))
    );
    assert_eq!(
        eval_with_env(
            &env,
            compare(
                CompareOp::Eq,
                Expr::Ident("zq1".into()),
                Expr::Ident("zq2".into())
            )
        ),
        Ok(Value::Bool(true))
    );
    for ord in [CompareOp::Lt, CompareOp::Le, CompareOp::Gt, CompareOp::Ge] {
        assert_eq!(
            eval_with_env(
                &env,
                compare(ord, Expr::Ident("z1".into()), Expr::Number(1.0))
            ),
            Err(ValueError::TypeMismatch {
                expected: "a real number",
                found: ValueKind::Number
            })
        );
        assert_eq!(
            eval_with_env(
                &env,
                compare(ord, Expr::Ident("zq1".into()), Expr::Ident("m1".into()))
            ),
            Err(ValueError::TypeMismatch {
                expected: "a real quantity",
                found: ValueKind::Quantity
            })
        );
    }

    // Bool supports Eq/Ne and rejects ordering; strings order ordinally.
    assert_eq!(
        eval_with_env(
            &env,
            compare(CompareOp::Eq, Expr::Bool(true), Expr::Bool(true))
        ),
        Ok(Value::Bool(true))
    );
    assert_eq!(
        eval_with_env(
            &env,
            compare(CompareOp::Ne, Expr::Bool(true), Expr::Bool(false))
        ),
        Ok(Value::Bool(true))
    );
    assert_eq!(
        eval_with_env(
            &env,
            compare(
                CompareOp::Eq,
                Expr::String("abc".into()),
                Expr::String("abc".into())
            )
        ),
        Ok(Value::Bool(true))
    );
    assert_eq!(
        eval_with_env(
            &env,
            compare(
                CompareOp::Ne,
                Expr::String("a".into()),
                Expr::String("b".into())
            )
        ),
        Ok(Value::Bool(true))
    );
    assert_eq!(
        eval_with_env(
            &env,
            compare(CompareOp::Lt, Expr::Bool(false), Expr::Bool(true))
        ),
        Err(ValueError::TypeMismatch {
            expected: "a number or quantity",
            found: ValueKind::Bool
        })
    );
    assert_eq!(
        eval_with_env(
            &env,
            compare(
                CompareOp::Lt,
                Expr::String("a".into()),
                Expr::String("b".into())
            )
        ),
        Ok(Value::Bool(true))
    );
    assert_eq!(
        eval_with_env(
            &env,
            compare(
                CompareOp::Gt,
                Expr::String("a".into()),
                Expr::String("b".into())
            )
        ),
        Ok(Value::Bool(false))
    );
    assert_eq!(
        eval_with_env(
            &env,
            compare(CompareOp::Eq, Expr::Bool(true), Expr::Number(1.0))
        ),
        Err(ValueError::TypeMismatch {
            expected: "a boolean",
            found: ValueKind::Number
        })
    );
    assert_eq!(
        eval_with_env(
            &env,
            compare(CompareOp::Eq, Expr::String("1".into()), Expr::Number(1.0))
        ),
        Err(ValueError::TypeMismatch {
            expected: "a string",
            found: ValueKind::Number
        })
    );
    assert_eq!(
        eval_with_env(
            &env,
            compare(CompareOp::Eq, Expr::Number(1.0), Expr::Bool(true))
        ),
        Err(ValueError::TypeMismatch {
            expected: "a number or quantity",
            found: ValueKind::Bool
        })
    );
}

/// DISCREPANCY REPRODUCER #4 (`crates/mathcrab-core/src/ops.rs:581`):
/// In `compare_values` for `Eq`/`Ne`, `(a, b) if !is_numeric(a)` reports `b.kind()`
/// instead of `a.kind()`. Comparing `Vector([1]) == 1` therefore returns
/// `TypeMismatch { expected: "a scalar value", found: ValueKind::Number }` instead of
/// `found: ValueKind::Vector`.
#[test]
fn compare_eq_non_scalar_lhs_reports_lhs_kind() {
    let expr = compare(
        CompareOp::Eq,
        Expr::Vector(vec![Expr::Number(1.0)]),
        Expr::Number(1.0),
    );
    assert_eq!(
        eval_fresh(expr),
        Err(ValueError::TypeMismatch {
            expected: "a scalar value",
            found: ValueKind::Vector
        })
    );
}

#[test]
fn logical_truth_tables_short_circuit_and_type_checks() {
    // Full truth tables for &&, ||, !.
    for a in [false, true] {
        assert_eq!(
            eval_fresh(Expr::Not(Box::new(Expr::Bool(a)))),
            Ok(Value::Bool(!a))
        );
        for b in [false, true] {
            assert_eq!(
                eval_fresh(logical(LogicalOp::And, Expr::Bool(a), Expr::Bool(b))),
                Ok(Value::Bool(a && b))
            );
            assert_eq!(
                eval_fresh(logical(LogicalOp::Or, Expr::Bool(a), Expr::Bool(b))),
                Ok(Value::Bool(a || b))
            );
        }
    }

    // Short-circuit avoids evaluating invalid rhs when lhs determines the result.
    let div_zero = binary(BinOp::Div, Expr::Number(1.0), Expr::Number(0.0));
    assert_eq!(
        eval_fresh(logical(LogicalOp::And, Expr::Bool(false), div_zero.clone())),
        Ok(Value::Bool(false))
    );
    assert_eq!(
        eval_fresh(logical(LogicalOp::Or, Expr::Bool(true), div_zero.clone())),
        Ok(Value::Bool(true))
    );
    assert_eq!(
        eval_fresh(logical(LogicalOp::And, Expr::Bool(true), div_zero.clone())),
        Err(ValueError::DivisionByZero)
    );
    assert_eq!(
        eval_fresh(logical(LogicalOp::Or, Expr::Bool(false), div_zero)),
        Err(ValueError::DivisionByZero)
    );

    // Non-boolean rejection on !, lhs, and evaluated rhs.
    assert_eq!(
        eval_fresh(Expr::Not(Box::new(Expr::Number(0.0)))),
        Err(ValueError::TypeMismatch {
            expected: "a boolean",
            found: ValueKind::Number
        })
    );
    assert_eq!(
        eval_fresh(logical(LogicalOp::And, Expr::Number(1.0), Expr::Bool(true))),
        Err(ValueError::TypeMismatch {
            expected: "a boolean",
            found: ValueKind::Number
        })
    );
    assert_eq!(
        eval_fresh(logical(
            LogicalOp::And,
            Expr::Bool(true),
            Expr::String("x".into())
        )),
        Err(ValueError::TypeMismatch {
            expected: "a boolean",
            found: ValueKind::String
        })
    );
    assert_eq!(
        eval_fresh(logical(LogicalOp::Or, Expr::Bool(false), Expr::Number(1.0))),
        Err(ValueError::TypeMismatch {
            expected: "a boolean",
            found: ValueKind::Number
        })
    );
}

// ============================================================================
// 9. FormatOptions defaults, combinations, quoting, and control sanitisation
// ============================================================================

#[test]
fn format_options_defaults_thresholds_and_option_combinations() {
    let def = FormatOptions::default();
    assert_eq!(def.significant_digits, 12);
    assert_eq!(def.fixed_decimals, None);
    assert_eq!(def.scientific, None);
    assert!(def.show_units);
    assert!(def.use_display_unit);
    assert_eq!(def.complex_form, ComplexForm::Rectangular);
    assert_eq!(ComplexForm::default(), ComplexForm::Rectangular);

    // Threshold boundaries: 999_999_999_999 vs 1e12, 1e-6 vs 9.99e-7.
    assert_eq!(format_value(&real(999_999_999_999.0), &def), "999999999999");
    assert_eq!(format_value(&real(1e12), &def), "1e12");
    assert_eq!(format_value(&real(-1e12), &def), "-1e12");
    assert_eq!(format_value(&real(1e-6), &def), "0.000001");
    assert_eq!(format_value(&real(9.99e-7), &def), "9.99e-7");
    assert_eq!(format_value(&real(-1e-7), &def), "-1e-7");
    assert_eq!(format_value(&real(0.0), &def), "0");

    // Forced and avoided scientific notation.
    let force_sci = FormatOptions {
        scientific: Some(true),
        ..def
    };
    assert_eq!(format_value(&real(42.0), &force_sci), "4.2e1");
    assert_eq!(format_value(&real(-0.05), &force_sci), "-5e-2");
    assert_eq!(format_value(&real(0.0), &force_sci), "0");

    let no_sci = FormatOptions {
        scientific: Some(false),
        ..def
    };
    assert_eq!(format_value(&real(1e12), &no_sci), "1000000000000");
    assert_eq!(format_value(&real(1e-7), &no_sci), "0.0000001");

    // Fixed decimals (including 0, negative tiny -> "0.00", ties-to-even).
    let fixed0 = FormatOptions {
        fixed_decimals: Some(0),
        ..def
    };
    assert_eq!(format_value(&real(0.5), &fixed0), "0");
    assert_eq!(format_value(&real(1.5), &fixed0), "2");
    assert_eq!(format_value(&real(2.5), &fixed0), "2");
    assert_eq!(format_value(&real(3.5), &fixed0), "4");

    let fixed2 = FormatOptions {
        fixed_decimals: Some(2),
        scientific: Some(true), // fixed_decimals takes precedence
        ..def
    };
    assert_eq!(format_value(&real(-0.0001), &fixed2), "0.00");
    assert_eq!(format_value(&real(12.345), &fixed2), "12.35");

    // Significant digits clamping (0 -> 1, 255 -> 17).
    let sig0 = FormatOptions {
        significant_digits: 0,
        ..def
    };
    assert_eq!(format_value(&real(1.2345), &sig0), "1");
    let sig255 = FormatOptions {
        significant_digits: 255,
        ..def
    };
    assert_eq!(format_value(&real(0.25), &sig255), "0.25");

    // Complex rectangular and polar forms + complex quantity parentheses rules.
    assert_eq!(format_value(&cval(3.0, 1.0), &def), "3 + i");
    assert_eq!(format_value(&cval(3.0, -1.0), &def), "3 - i");
    assert_eq!(format_value(&cval(-3.0, -2.0), &def), "-3 - 2i");
    assert_eq!(format_value(&cval(0.0, -2.0), &def), "-2i");

    let polar = FormatOptions {
        complex_form: ComplexForm::Polar,
        ..def
    };
    assert_eq!(format_value(&cval(0.0, 1.0), &polar), "1 ∠ 90°");
    assert_eq!(format_value(&cval(0.0, -1.0), &polar), "1 ∠ -90°");

    let ohm = lookup_unit_info("Ω").unwrap().dim;
    let z_full = cqty(3.0, 4.0, ohm, Some("Ω"));
    let z_pure_im = cqty(0.0, 4.0, ohm, Some("Ω"));
    assert_eq!(format_value(&z_full, &def), "(3 + 4i) Ω");
    assert_eq!(format_value(&z_pure_im, &def), "4i Ω");
    assert_eq!(format_value(&z_full, &polar), "(5 ∠ 53.1301°) Ω");
    assert_eq!(format_value(&z_pure_im, &polar), "(4 ∠ 90°) Ω");
    let no_units = FormatOptions {
        show_units: false,
        ..def
    };
    assert_eq!(format_value(&z_full, &no_units), "3 + 4i");

    // Affine temperature formatting with show_units / use_display_unit combinations.
    let t20 = temp_point(20.0, "°C");
    assert_eq!(format_value(&t20, &def), "20 °C");
    assert_eq!(format_value(&t20, &no_units), "20");
    assert_eq!(
        format_value(
            &t20,
            &FormatOptions {
                use_display_unit: false,
                show_units: true,
                ..def
            }
        ),
        "293.15 K"
    );
    assert_eq!(
        format_value(
            &t20,
            &FormatOptions {
                use_display_unit: false,
                show_units: false,
                ..def
            }
        ),
        "293.15"
    );

    // Quantity with display = None falls back to dimension string.
    assert_eq!(
        format_value(&qty(7.5, Dimension::LENGTH, None), &def),
        "7.5 m"
    );

    // Range formatting: step==1 vs step!=1, display unit, use_display_unit=false, show_units=false.
    let r_cm = Value::range(0.0, 0.02, 0.1, Dimension::LENGTH, Some("cm".into())).unwrap();
    assert_eq!(format_value(&r_cm, &def), "0, 2 .. 10 cm");
    assert_eq!(
        format_value(
            &r_cm,
            &FormatOptions {
                use_display_unit: false,
                ..def
            }
        ),
        "0, 0.02 .. 0.1 m"
    );
    assert_eq!(format_value(&r_cm, &no_units), "0, 2 .. 10");

    // Function formatting: named, zero-arg, and anonymous.
    let named = Value::Function(Arc::new(FunctionValue::new(
        Some("add".into()),
        vec!["x".into(), "y".into()],
        Arc::new(Expr::Number(0.0)),
        Arc::new(HashMap::new()),
    )));
    let anon = Value::Function(Arc::new(FunctionValue::new(
        None,
        vec!["x".into()],
        Arc::new(Expr::Number(0.0)),
        Arc::new(HashMap::new()),
    )));
    let zero_arg = Value::Function(Arc::new(FunctionValue::new(
        Some("const0".into()),
        vec![],
        Arc::new(Expr::Number(0.0)),
        Arc::new(HashMap::new()),
    )));
    assert_eq!(format_value(&named, &def), "add(x, y)");
    assert_eq!(format_value(&anon, &def), "function(x)");
    assert_eq!(format_value(&zero_arg, &def), "const0()");
    assert_eq!(named.to_string(), format_value(&named, &def));
}

#[test]
fn string_quoting_escaping_and_control_character_sanitisation() {
    let def = FormatOptions::default();

    assert_eq!(format_value(&Value::String(String::new()), &def), "\"\"");
    assert_eq!(
        format_value(
            &Value::String("quote\"slash\\nl\ncr\rtab\tnul\0".into()),
            &def
        ),
        "\"quote\\\"slash\\\\nl\\ncr\\rtab\\tnul\\0\""
    );
    assert_eq!(
        format_value(
            &Value::String("esc\x1bbell\x07del\x7fc1\u{0085}".into()),
            &def
        ),
        "\"esc\\u{1b}bell\\u{7}del\\u{7f}c1\\u{85}\""
    );
    assert_eq!(
        format_value(&Value::String("αβγ °C 🦀".into()), &def),
        "\"αβγ °C 🦀\""
    );

    // Exhaustive check: every C0 (0x00..=0x1F), DEL (0x7F), and C1 (0x80..=0x9F) control character
    // produces formatted output containing zero raw control characters.
    let all_controls: String = (0x00u32..=0x1F)
        .chain(std::iter::once(0x7F))
        .chain(0x80..=0x9F)
        .filter_map(char::from_u32)
        .collect();
    let rendered = format_value(&Value::String(all_controls), &def);
    assert!(rendered.starts_with('"') && rendered.ends_with('"'));
    assert!(
        !rendered.chars().any(char::is_control),
        "formatted string must not contain raw control chars: {rendered:?}"
    );
}

// ============================================================================
// 10. ValueError / EvalError exhaustive checks, determinism, and no-panic sweep
// ============================================================================

#[test]
fn value_error_all_variants_display_error_trait_and_alias() {
    let variants: Vec<ValueError> = vec![
        ValueError::UndefinedVariable("foo".into()),
        ValueError::DimensionMismatch,
        ValueError::NonScalarExponent,
        ValueError::UnknownFunction("bar".into()),
        ValueError::WrongArity {
            name: "f".into(),
            expected: "2",
            got: 1,
        },
        ValueError::InvalidArgument("bad".into()),
        ValueError::TypeMismatch {
            expected: "integer",
            found: ValueKind::Bool,
        },
        ValueError::TypeMismatch {
            expected: "matrix",
            found: ValueKind::String,
        },
        ValueError::TypeMismatch {
            expected: "a number",
            found: ValueKind::Range,
        },
        ValueError::TypeMismatch {
            expected: "an array",
            found: ValueKind::Function,
        },
        ValueError::TypeMismatch {
            expected: "the target",
            found: ValueKind::Error,
        },
        ValueError::TypeMismatch {
            expected: "value",
            found: ValueKind::Undefined,
        },
        ValueError::DivisionByZero,
        ValueError::NonFiniteResult,
        ValueError::DimensionOverflow,
        ValueError::IndexOutOfBounds {
            axis: "index",
            index: 5,
            len: 3,
        },
        ValueError::IndexOutOfBounds {
            axis: "row",
            index: usize::MAX,
            len: 2,
        },
        ValueError::IndexOutOfBounds {
            axis: "column",
            index: 4,
            len: 4,
        },
        ValueError::InvalidRange("zero step".into()),
        ValueError::RangeTooLong {
            limit: MAX_RANGE_LEN,
        },
        ValueError::RecursionLimitExceeded {
            name: "fact".into(),
            limit: MAX_CALL_DEPTH,
        },
        ValueError::InvalidTemperatureOperation,
        ValueError::TemperatureBelowAbsoluteZero,
        ValueError::Unit(UnitError::UnknownUnit("xyz".into())),
        ValueError::Unit(UnitError::IncompatibleDimensions {
            expected: Dimension::LENGTH,
            found: Dimension::TIME,
        }),
    ];

    for err in &variants {
        let cloned: EvalError = err.clone();
        assert_eq!(err, &cloned);
        assert!(err.source().is_none());
        let text = err.to_string();
        assert!(!text.is_empty(), "empty Display for {err:?}");
        assert!(!format!("{err:?}").is_empty());
    }

    // Check article rules and negative-index wording explicitly.
    assert_eq!(
        ValueError::TypeMismatch {
            expected: "integer",
            found: ValueKind::Bool
        }
        .to_string(),
        "expected an integer, found a boolean"
    );
    assert_eq!(
        ValueError::TypeMismatch {
            expected: "matrix",
            found: ValueKind::Undefined
        }
        .to_string(),
        "expected a matrix, found a missing value (NaN)"
    );
    assert_eq!(
        ValueError::TypeMismatch {
            expected: "a number",
            found: ValueKind::Error
        }
        .to_string(),
        "expected a number, found an error"
    );
    assert_eq!(
        ValueError::IndexOutOfBounds {
            axis: "row",
            index: usize::MAX,
            len: 2
        }
        .to_string(),
        "negative index out of bounds for row (length 2)"
    );
    assert_eq!(
        ValueError::IndexOutOfBounds {
            axis: "column",
            index: 3,
            len: 2
        }
        .to_string(),
        "index 3 out of bounds for column (length 2)"
    );
}

#[test]
fn deterministic_repeated_operations_and_hostile_inputs_never_panic() {
    let opts = FormatOptions::default();

    // Repeated numeric & value evaluations produce bit-identical results.
    let z = cnum(1.25, -2.5);
    let baseline_sin = z.sin().unwrap();
    let baseline_pow = z.checked_pow(cnum(0.3, -0.7)).unwrap();
    let baseline_fmt = format_value(&Value::Number(baseline_pow), &opts);
    for _ in 0..32 {
        let s = z.sin().unwrap();
        let p = z.checked_pow(cnum(0.3, -0.7)).unwrap();
        assert_eq!(s.re().to_bits(), baseline_sin.re().to_bits());
        assert_eq!(s.im().to_bits(), baseline_sin.im().to_bits());
        assert_eq!(p.re().to_bits(), baseline_pow.re().to_bits());
        assert_eq!(p.im().to_bits(), baseline_pow.im().to_bits());
        assert_eq!(format_value(&Value::Number(p), &opts), baseline_fmt);
    }

    // Hostile manually-constructed Values never panic in format_value or checked ops.
    let hostile_values = [
        Value::Number(Number::Real(f64::NAN)),
        Value::Number(Number::Real(f64::INFINITY)),
        Value::Number(Number::Real(f64::NEG_INFINITY)),
        Value::Number(Number::Complex(Complex::new(f64::NAN, f64::INFINITY))),
        Value::Matrix(Matrix {
            rows: 0,
            cols: 0,
            data: vec![],
        }),
        Value::Matrix(Matrix {
            rows: usize::MAX,
            cols: usize::MAX,
            data: vec![real(1.0)],
        }),
        Value::Quantity(QuantityValue {
            value: Number::Real(f64::NAN),
            dim: Dimension::LENGTH,
            display: Some("bad_unit\0\x1b".into()),
        }),
        Value::Range(RangeValue {
            start: f64::NAN,
            step: 0.0,
            end: f64::INFINITY,
            dim: Dimension::LENGTH,
            display: Some("bad_unit".into()),
        }),
    ];
    for hv in &hostile_values {
        let _ = format_value(hv, &opts);
        let _ = format_value(
            hv,
            &FormatOptions {
                complex_form: ComplexForm::Polar,
                scientific: Some(false),
                ..opts
            },
        );
        let _ = hv.checked_neg();
        let _ = hv.checked_add(&real(1.0));
        let _ = hv.checked_mul(&real(2.0));
        let _ = hv.checked_div(&real(2.0));
        let _ = hv.checked_pow(&real(2.0));
    }

    // Hostile strings/symbols never panic in core lookup/validation/formatting APIs.
    let long_str = "x".repeat(16_384);
    let hostile_strings = [
        "",
        " ",
        "\0",
        "\n\r\t",
        "\x1b[31mred\x1b[0m",
        "°",
        "°°C",
        "µm",
        "μm",
        "🔥🚀\u{202E}rtl",
        long_str.as_str(),
    ];
    for s in hostile_strings {
        let _ = is_affine_unit(s);
        let _ = is_valid_identifier(s);
        let _ = is_reserved_name(s);
        let _ = lookup_unit_info(s);
        let _ = QuantityValue::new(Number::Real(1.0), Dimension::LENGTH, Some(s.to_string()));
        let _ = RangeValue::new(0.0, 1.0, 2.0, Dimension::LENGTH, Some(s.to_string()));
        let rendered = format_value(&Value::String(s.to_string()), &opts);
        assert!(
            !rendered.chars().any(char::is_control),
            "raw control char leaked for {s:?}: {rendered:?}"
        );
    }
}
