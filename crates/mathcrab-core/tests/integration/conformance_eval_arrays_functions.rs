//! Conformance test suite for `mathcrab-core` evaluation, arrays, ranges, and
//! functions (TP-03 / `docs/specs/core-value-eval.md`, authority: RFC 0001).
//!
//! Audited existing tests before writing this suite:
//! - `crates/mathcrab-core/tests/arrays_ranges.rs`
//! - `crates/mathcrab-core/tests/functions.rs`
//! - `crates/mathcrab-core/src/eval.rs` (`mod tests`)
//! - `crates/mathcrab-core/tests/value_model.rs`
//!
//! Focuses on genuine TP-03 coverage gaps without duplicating existing tests:
//! 1. Environment lifecycle, eager `Define` failure isolation, adapters, and
//!    full identifier lookup order (params -> closure -> globals -> constants ->
//!    linear units -> affine unit error).
//! 2. `DefineFunction` validation across all reserved/invalid names, binding
//!    preservation on failure, self-name capture exclusion, closure isolation
//!    across variable/builtin redefinitions, non-function calls, and arity edge
//!    cases.
//! 3. Recursion depth exact boundaries (255 vs 256), depth reset after both
//!    recursion and runtime errors, indirect call chains, and builtin overrides.
//! 4. Lazy `if(cond, then, else)` special form, short-circuit `&&`/`||`, eager
//!    `!`, and comparison/ordering rules (real, complex, quantities, strings,
//!    booleans, and sentinels).
//! 5. Comprehensive builtin coverage across real/complex domains, units, domain
//!    errors, poles, non-finite results, arity, and sentinel propagation.
//! 6. Affine temperature operations through AST evaluation.
//! 7. Indexing, range construction/boundaries/huge denominators, and array/range
//!    builtins through AST/Environment evaluation.
//! 8. End-to-end parser-independent AST workflow, deterministic repeated
//!    evaluation, and hostile/extreme AST no-panic checks.

use std::collections::HashMap;
use std::f64::consts::{E, FRAC_1_SQRT_2, FRAC_PI_2, FRAC_PI_4, PI};
use std::sync::Arc;

use mathcrab_core::{
    BinOp, CompareOp, Complex, Dimension, Environment, Expr, FunctionValue, LogicalOp,
    MAX_CALL_DEPTH, MAX_RANGE_LEN, Matrix, Number, Quantity, QuantityValue, RangeValue, Statement,
    UnitError, Value, ValueError, ValueKind,
};

/// Default relative/absolute tolerance for computed floating-point results.
const TOL: f64 = 1e-12;

fn assert_f64_close(actual: f64, expected: f64, tol: f64, context: &str) {
    assert!(
        actual.is_finite() && expected.is_finite(),
        "{context}: non-finite values (actual={actual}, expected={expected})"
    );
    let scale = actual.abs().max(expected.abs()).max(1.0);
    let bound = tol * scale;
    assert!(
        (actual - expected).abs() <= bound,
        "{context}: actual={actual:.17e}, expected={expected:.17e}, diff={:.3e}, bound={bound:.3e}",
        (actual - expected).abs()
    );
}

fn assert_real_close(value: &Value, expected: f64, context: &str) {
    let Value::Number(Number::Real(actual)) = value else {
        panic!("{context}: expected real number, got {value:?}");
    };
    assert_f64_close(*actual, expected, TOL, context);
}

fn assert_complex_close(value: &Value, expected_re: f64, expected_im: f64, context: &str) {
    let Value::Number(number) = value else {
        panic!("{context}: expected number, got {value:?}");
    };
    assert_f64_close(number.re(), expected_re, TOL, &format!("{context} (re)"));
    assert_f64_close(number.im(), expected_im, TOL, &format!("{context} (im)"));
}

fn assert_qty_real_close(
    value: &Value,
    expected_si: f64,
    expected_dim: Dimension,
    expected_display: Option<&str>,
    context: &str,
) {
    let Value::Quantity(q) = value else {
        panic!("{context}: expected quantity, got {value:?}");
    };
    assert_eq!(q.dim, expected_dim, "{context}: dimension mismatch");
    assert_eq!(
        q.display.as_deref(),
        expected_display,
        "{context}: display mismatch"
    );
    let Number::Real(actual) = q.value else {
        panic!("{context}: expected real quantity, got {:?}", q.value);
    };
    assert_f64_close(actual, expected_si, TOL, context);
}

fn real(x: f64) -> Value {
    Value::Number(Number::real(x).unwrap())
}

fn cplx(re: f64, im: f64) -> Value {
    Value::Number(Number::complex(re, im).unwrap())
}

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

fn qty_expr(value: f64, unit: &str) -> Expr {
    binary(BinOp::Mul, num(value), ident(unit))
}

fn complex_expr(re: f64, im: f64) -> Expr {
    binary(BinOp::Add, num(re), binary(BinOp::Mul, num(im), ident("i")))
}

fn affine_expr(value: f64, unit: &str) -> Expr {
    Expr::AffineQuantity {
        value,
        unit: unit.to_string(),
    }
}

fn index_expr(target: Expr, indices: Vec<Expr>) -> Expr {
    Expr::Index {
        target: Box::new(target),
        indices,
    }
}

fn range_expr(start: Expr, next: Option<Expr>, end: Expr) -> Expr {
    Expr::Range {
        start: Box::new(start),
        next: next.map(Box::new),
        end: Box::new(end),
    }
}

fn div_by_zero_expr() -> Expr {
    binary(BinOp::Div, num(1.0), num(0.0))
}

fn define(env: &mut Environment, name: &str, expr: Expr) -> Result<Value, ValueError> {
    env.exec(&Statement::Define {
        name: name.to_string(),
        expr,
    })
}

fn define_fn(
    env: &mut Environment,
    name: &str,
    params: &[&str],
    body: Expr,
) -> Result<Value, ValueError> {
    env.exec(&Statement::DefineFunction {
        name: name.to_string(),
        params: params.iter().map(|p| (*p).to_string()).collect(),
        body,
    })
}

fn eval_top(expr: Expr) -> Result<Value, ValueError> {
    Environment::new().eval(&expr)
}

// ============================================================================
// 1. Environment lifecycle, Define/Evaluate semantics, adapters, lookup order
// ============================================================================

#[test]
fn environment_creation_clone_isolation_and_evaluate_purity() {
    let mut env = Environment::new();
    assert!(env.get("x").is_none());

    // Statement::Evaluate must not mutate the environment.
    let val = env.exec(&Statement::Evaluate(num(42.0))).unwrap();
    assert_eq!(val, real(42.0));
    assert!(env.get("x").is_none());

    // Environment::default() behaves identically to Environment::new().
    let default_env = Environment::default();
    assert_eq!(default_env.eval(&ident("pi")).unwrap(), real(PI));

    // Cloned environments have isolated bindings.
    define(&mut env, "x", num(10.0)).unwrap();
    let mut cloned = env.clone();
    define(&mut cloned, "x", num(99.0)).unwrap();
    define(&mut cloned, "y", num(1.0)).unwrap();
    assert_eq!(env.get("x"), Some(&real(10.0)));
    assert!(env.get("y").is_none());
    assert_eq!(cloned.get("x"), Some(&real(99.0)));
    assert_eq!(cloned.get("y"), Some(&real(1.0)));
}

#[test]
fn define_eager_evaluation_preserves_existing_binding_on_error() {
    let mut env = Environment::new();

    // Failed initial define inserts nothing.
    assert_eq!(
        define(&mut env, "bad", div_by_zero_expr()),
        Err(ValueError::DivisionByZero)
    );
    assert!(env.get("bad").is_none());
    assert_eq!(
        env.eval(&ident("bad")),
        Err(ValueError::UndefinedVariable("bad".into()))
    );

    // Existing binding stays intact if a redefinition fails.
    assert_eq!(define(&mut env, "x", num(7.0)), Ok(real(7.0)));
    assert_eq!(
        define(&mut env, "x", div_by_zero_expr()),
        Err(ValueError::DivisionByZero)
    );
    assert_eq!(env.get("x"), Some(&real(7.0)));
    assert_eq!(
        define(&mut env, "x", ident("no_such_var")),
        Err(ValueError::UndefinedVariable("no_such_var".into()))
    );
    assert_eq!(env.get("x"), Some(&real(7.0)));
    assert_eq!(
        define(&mut env, "x", binary(BinOp::Add, ident("m"), ident("s"))),
        Err(ValueError::DimensionMismatch)
    );
    assert_eq!(env.get("x"), Some(&real(7.0)));

    // Successful redefinition replaces the binding.
    assert_eq!(
        define(&mut env, "x", binary(BinOp::Add, ident("x"), num(3.0))),
        Ok(real(10.0))
    );
    assert_eq!(env.get("x"), Some(&real(10.0)));
}

#[test]
fn lookup_order_params_closure_globals_constants_units_and_affine_rejection() {
    let mut env = Environment::new();

    // Builtin constants when unshadowed.
    assert_eq!(env.eval(&ident("pi")).unwrap(), real(PI));
    assert_eq!(env.eval(&ident("π")).unwrap(), real(PI));
    assert_eq!(env.eval(&ident("e")).unwrap(), real(E));
    assert_eq!(env.eval(&ident("i")).unwrap(), cplx(0.0, 1.0));
    assert_eq!(env.eval(&ident("j")).unwrap(), cplx(0.0, 1.0));

    // Linear units resolve after constants; dimensionless linear units collapse to Number.
    assert_qty_real_close(
        &env.eval(&ident("m")).unwrap(),
        1.0,
        Dimension::LENGTH,
        Some("m"),
        "bare m",
    );
    assert_qty_real_close(
        &env.eval(&ident("cm")).unwrap(),
        0.01,
        Dimension::LENGTH,
        Some("cm"),
        "bare cm",
    );
    assert_qty_real_close(
        &env.eval(&ident("K")).unwrap(),
        1.0,
        Dimension::TEMPERATURE,
        Some("K"),
        "bare K",
    );
    assert_real_close(&env.eval(&ident("deg")).unwrap(), PI / 180.0, "bare deg");
    assert_real_close(&env.eval(&ident("rad")).unwrap(), 1.0, "bare rad");

    // Standalone affine temperature units are rejected with exact InvalidArgument message.
    for unit in ["°C", "°F", "degC", "degF", "℃", "℉"] {
        assert_eq!(
            env.eval(&ident(unit)),
            Err(ValueError::InvalidArgument(
                "affine unit requires a temperature value".into()
            )),
            "standalone affine unit {unit}"
        );
    }

    // Unknown identifier fails with UndefinedVariable.
    assert_eq!(
        env.eval(&ident("not_a_unit_or_var")),
        Err(ValueError::UndefinedVariable("not_a_unit_or_var".into()))
    );

    // Globals shadow builtin constants and linear units.
    define(&mut env, "e", num(100.0)).unwrap();
    define(&mut env, "π", num(3.0)).unwrap();
    define(&mut env, "m", num(50.0)).unwrap();
    assert_eq!(env.eval(&ident("e")).unwrap(), real(100.0));
    assert_eq!(env.eval(&ident("π")).unwrap(), real(3.0));
    assert_eq!(env.eval(&ident("m")).unwrap(), real(50.0));

    // Full precedence inside a function: param > captured > constant/unit.
    define_fn(
        &mut env,
        "precedence",
        &["e", "m"],
        Expr::Vector(vec![
            ident("e"),  // param wins over captured e=100 and constant E
            ident("π"),  // captured π=3 wins over later global redefinition and constant PI
            ident("m"),  // param wins over captured m=50 and unit m
            ident("pi"), // falls through to builtin constant PI
            ident("s"),  // falls through to linear unit s
        ]),
    )
    .unwrap();
    // Redefine π globally after function definition; closure keeps π=3.
    define(&mut env, "π", num(999.0)).unwrap();

    let result = env
        .eval(&call("precedence", vec![num(1.0), num(2.0)]))
        .unwrap();
    let Value::Vector(items) = result else {
        panic!("expected vector, got {result:?}");
    };
    assert_eq!(items.len(), 5);
    assert_eq!(items[0], real(1.0));
    assert_eq!(items[1], real(3.0));
    assert_eq!(items[2], real(2.0));
    assert_eq!(items[3], real(PI));
    assert_qty_real_close(&items[4], 1.0, Dimension::TIME, Some("s"), "unit fallback");
}

#[test]
fn quantity_compatibility_adapters_accept_linear_reals_and_reject_others() {
    let mut env = Environment::new();

    // Real scalar and real linear quantity succeed via exec_quantity and eval_quantity.
    let q_num = env
        .exec_quantity(&Statement::Define {
            name: "n".into(),
            expr: num(5.0),
        })
        .unwrap();
    assert_eq!(q_num, Quantity::scalar(5.0));

    let q_len = env
        .exec_quantity(&Statement::Define {
            name: "d".into(),
            expr: qty_expr(250.0, "cm"),
        })
        .unwrap();
    assert_eq!(q_len.dim, Dimension::LENGTH);
    assert_f64_close(q_len.value, 2.5, TOL, "250 cm in SI");
    assert_eq!(env.eval_quantity(&ident("d")).unwrap(), q_len);

    // Non-real, affine, composite, function, and sentinel values fail with TypeMismatch.
    define_fn(&mut env, "f", &["x"], ident("x")).unwrap();
    env.define(
        "err_cell",
        Value::Error(Box::new(ValueError::DivisionByZero)),
    );
    env.define("undef_cell", Value::Undefined);

    let rejected: [(&str, Expr, ValueKind); 10] = [
        ("complex number", complex_expr(1.0, 2.0), ValueKind::Number),
        (
            "complex quantity",
            binary(BinOp::Mul, complex_expr(1.0, 2.0), ident("m")),
            ValueKind::Quantity,
        ),
        (
            "affine temperature",
            affine_expr(20.0, "°C"),
            ValueKind::Quantity,
        ),
        ("bool", Expr::Bool(true), ValueKind::Bool),
        ("string", Expr::String("hi".into()), ValueKind::String),
        ("vector", Expr::Vector(vec![num(1.0)]), ValueKind::Vector),
        (
            "matrix",
            Expr::Matrix {
                rows: 1,
                cols: 1,
                data: vec![num(1.0)],
            },
            ValueKind::Matrix,
        ),
        (
            "range",
            range_expr(num(0.0), None, num(3.0)),
            ValueKind::Range,
        ),
        ("function", ident("f"), ValueKind::Function),
        (
            "undefined sentinel",
            ident("undef_cell"),
            ValueKind::Undefined,
        ),
    ];

    for (label, expr, expected_kind) in rejected {
        assert!(
            matches!(
                env.eval_quantity(&expr),
                Err(ValueError::TypeMismatch { found, .. }) if found == expected_kind
            ),
            "eval_quantity should reject {label} with {expected_kind:?}"
        );
    }
    assert!(matches!(
        env.eval_quantity(&ident("err_cell")),
        Err(ValueError::TypeMismatch {
            found: ValueKind::Error,
            ..
        })
    ));
}

// ============================================================================
// 2. DefineFunction validation, closures, namespace shadowing, arity
// ============================================================================

#[test]
fn define_function_validation_rejects_all_reserved_and_preserves_existing() {
    let mut env = Environment::new();
    define(&mut env, "keep", num(77.0)).unwrap();

    // Failed DefineFunction must not overwrite an existing binding.
    assert!(matches!(
        define_fn(&mut env, "keep", &["x", "y", "x"], ident("x")),
        Err(ValueError::InvalidArgument(_))
    ));
    assert_eq!(env.get("keep"), Some(&real(77.0)));

    let reserved = [
        "", "true", "false", "if", "+", "-", "*", "/", "^", "=", ":=", "==", "!=", "<", "<=", ">",
        ">=", "&&", "||", "!", ",", ";", ".", "..", "(", ")", "[", "]",
    ];
    for bad in reserved {
        assert!(
            matches!(
                define_fn(&mut env, bad, &["x"], ident("x")),
                Err(ValueError::InvalidArgument(_))
            ),
            "reserved function name {bad:?} must be rejected"
        );
        assert!(
            matches!(
                define_fn(&mut env, "valid_fn", &[bad], num(1.0)),
                Err(ValueError::InvalidArgument(_))
            ),
            "reserved parameter name {bad:?} must be rejected"
        );
    }

    // Invalid identifier spellings.
    for bad in ["1abc", "a-b", "a b", "x$y", "x.y"] {
        assert!(
            matches!(
                define_fn(&mut env, bad, &[], num(1.0)),
                Err(ValueError::InvalidArgument(_))
            ),
            "invalid function name {bad:?} must be rejected"
        );
        assert!(
            matches!(
                define_fn(&mut env, "ok_fn", &[bad], num(1.0)),
                Err(ValueError::InvalidArgument(_))
            ),
            "invalid param name {bad:?} must be rejected"
        );
    }
    assert!(env.get("valid_fn").is_none());
    assert!(env.get("ok_fn").is_none());

    // Valid Unicode and underscore identifiers are accepted.
    define_fn(
        &mut env,
        "α_fn",
        &["_x1", "θ"],
        binary(BinOp::Add, ident("_x1"), ident("θ")),
    )
    .unwrap();
    assert_eq!(
        env.eval(&call("α_fn", vec![num(2.0), num(5.0)])).unwrap(),
        real(7.0)
    );
}

#[test]
fn define_function_excludes_prior_self_name_and_isolates_builtin_overrides() {
    let mut env = Environment::new();

    // Prior global variable with the same name is excluded from captured snapshot.
    define(&mut env, "f", num(999.0)).unwrap();
    define_fn(
        &mut env,
        "f",
        &["n"],
        call(
            "if",
            vec![
                compare(CompareOp::Le, ident("n"), num(0.0)),
                num(0.0),
                binary(
                    BinOp::Add,
                    ident("n"),
                    call("f", vec![binary(BinOp::Sub, ident("n"), num(1.0))]),
                ),
            ],
        ),
    )
    .unwrap();
    let Value::Function(func) = env.get("f").unwrap() else {
        panic!("expected function");
    };
    assert!(!func.captured.contains_key("f"));
    assert_eq!(env.eval(&call("f", vec![num(4.0)])).unwrap(), real(10.0));

    // Lexical isolation of builtins: defining `sin` AFTER `uses_builtin_sin`
    // must not hijack the earlier function's call to builtin `sin`.
    define_fn(
        &mut env,
        "uses_builtin_sin",
        &["x"],
        call("sin", vec![ident("x")]),
    )
    .unwrap();
    define_fn(
        &mut env,
        "sin",
        &["x"],
        binary(BinOp::Add, ident("x"), num(100.0)),
    )
    .unwrap();
    assert_real_close(
        &env.eval(&call("uses_builtin_sin", vec![num(0.0)])).unwrap(),
        0.0,
        "closure keeps builtin sin",
    );
    assert_eq!(env.eval(&call("sin", vec![num(0.0)])).unwrap(), real(100.0));

    // Conversely, a function defined AFTER overriding `sin` captures that user `sin`.
    define_fn(
        &mut env,
        "uses_custom_sin",
        &["x"],
        call("sin", vec![ident("x")]),
    )
    .unwrap();
    // Later redefining `sin` as a variable does not break `uses_custom_sin`.
    define(&mut env, "sin", num(42.0)).unwrap();
    assert_eq!(
        env.eval(&call("uses_custom_sin", vec![num(5.0)])).unwrap(),
        real(105.0)
    );
}

#[test]
fn calling_non_functions_constants_units_and_sentinels() {
    let mut env = Environment::new();
    define(&mut env, "b", Expr::Bool(true)).unwrap();
    define(&mut env, "s", Expr::String("hello".into())).unwrap();
    define(&mut env, "v", Expr::Vector(vec![num(1.0)])).unwrap();
    define(
        &mut env,
        "mat",
        Expr::Matrix {
            rows: 1,
            cols: 1,
            data: vec![num(1.0)],
        },
    )
    .unwrap();
    define(&mut env, "r", range_expr(num(0.0), None, num(2.0))).unwrap();
    env.define(
        "err_fn",
        Value::Error(Box::new(ValueError::NonFiniteResult)),
    );
    env.define("undef_fn", Value::Undefined);

    // Constants and dimensionless units called as functions -> TypeMismatch(Number).
    for name in ["pi", "π", "e", "i", "j", "deg", "rad"] {
        assert_eq!(
            env.eval(&call(name, vec![num(1.0)])),
            Err(ValueError::TypeMismatch {
                expected: "a function",
                found: ValueKind::Number,
            }),
            "calling constant/dimensionless unit {name} as function"
        );
    }

    // Linear and affine dimensionful units called as functions -> TypeMismatch(Quantity).
    for name in ["m", "kg", "K", "°C", "degF"] {
        assert_eq!(
            env.eval(&call(name, vec![num(1.0)])),
            Err(ValueError::TypeMismatch {
                expected: "a function",
                found: ValueKind::Quantity,
            }),
            "calling unit {name} as function"
        );
    }

    // Non-function variables called as functions -> TypeMismatch with exact ValueKind.
    for (name, kind) in [
        ("b", ValueKind::Bool),
        ("s", ValueKind::String),
        ("v", ValueKind::Vector),
        ("mat", ValueKind::Matrix),
        ("r", ValueKind::Range),
    ] {
        assert_eq!(
            env.eval(&call(name, vec![num(1.0)])),
            Err(ValueError::TypeMismatch {
                expected: "a function",
                found: kind,
            })
        );
    }

    // Eager call-by-value: hard argument evaluation errors propagate even when
    // the bound callable is a worksheet sentinel.
    assert_eq!(
        env.eval(&call("err_fn", vec![div_by_zero_expr()])),
        Err(ValueError::DivisionByZero)
    );
    assert_eq!(
        env.eval(&call("undef_fn", vec![div_by_zero_expr()])),
        Err(ValueError::DivisionByZero)
    );
    assert_eq!(
        env.eval(&call("err_fn", vec![num(1.0)])).unwrap(),
        Value::Error(Box::new(ValueError::NonFiniteResult))
    );
    assert_eq!(
        env.eval(&call("undef_fn", vec![num(1.0)])).unwrap(),
        Value::Undefined
    );

    // Unknown function name returns UnknownFunction.
    assert_eq!(
        env.eval(&call("does_not_exist", vec![num(1.0)])),
        Err(ValueError::UnknownFunction("does_not_exist".into()))
    );
}

#[test]
fn eager_call_arguments_sentinels_and_anonymous_high_arity_payloads() {
    let mut env = Environment::new();
    define_fn(&mut env, "ignore_second", &["x", "y"], ident("x")).unwrap();

    // Call-by-value evaluates unused arguments eagerly left-to-right.
    assert_eq!(
        env.eval(&call("ignore_second", vec![num(1.0), div_by_zero_expr()])),
        Err(ValueError::DivisionByZero)
    );
    assert_eq!(
        env.eval(&call(
            "ignore_second",
            vec![ident("first_missing"), div_by_zero_expr()]
        )),
        Err(ValueError::UndefinedVariable("first_missing".into()))
    );

    // Error sentinel wins over Undefined regardless of argument order.
    let err = Value::Error(Box::new(ValueError::DivisionByZero));
    env.define("err_v", err.clone());
    env.define("undef_v", Value::Undefined);
    assert_eq!(
        env.eval(&call(
            "ignore_second",
            vec![ident("undef_v"), ident("err_v")]
        ))
        .unwrap(),
        err
    );
    assert_eq!(
        env.eval(&call(
            "ignore_second",
            vec![ident("err_v"), ident("undef_v")]
        ))
        .unwrap(),
        err
    );

    // Aliased function reports its original FunctionValue.name in WrongArity.
    define(&mut env, "alias_fn", ident("ignore_second")).unwrap();
    assert_eq!(
        env.eval(&call("alias_fn", vec![num(1.0)])),
        Err(ValueError::WrongArity {
            name: "ignore_second".into(),
            expected: "2",
            got: 1,
        })
    );

    // Anonymous FunctionValue (name: None) reports the call-site name and has no self-binding.
    let anon = FunctionValue::new(
        None,
        vec!["x".into()],
        Arc::new(call("anon", vec![ident("x")])),
        Arc::new(HashMap::new()),
    );
    env.define("anon", Value::Function(Arc::new(anon)));
    assert_eq!(
        env.eval(&call("anon", vec![])),
        Err(ValueError::WrongArity {
            name: "anon".into(),
            expected: "1",
            got: 0,
        })
    );
    assert_eq!(
        env.eval(&call("anon", vec![num(1.0)])),
        Err(ValueError::UnknownFunction("anon".into()))
    );

    // High-arity function (>32 params) uses the fallback expected arity label.
    let many_params: Vec<String> = (0..35).map(|k| format!("p{k}")).collect();
    let param_refs: Vec<&str> = many_params.iter().map(String::as_str).collect();
    define_fn(&mut env, "many", &param_refs, ident("p0")).unwrap();
    assert_eq!(
        env.eval(&call("many", vec![num(1.0)])),
        Err(ValueError::WrongArity {
            name: "many".into(),
            expected: "a different number of",
            got: 1,
        })
    );
}

// ============================================================================
// 3. Recursion boundaries, depth reset, indirect chains, builtin override
// ============================================================================

#[test]
fn recursion_depth_reset_after_errors_indirect_chains_and_builtin_override() {
    std::thread::Builder::new()
        .stack_size(8 * 1024 * 1024)
        .spawn(|| {
            let mut env = Environment::new();
            define_fn(
                &mut env,
                "countdown",
                &["n"],
                call(
                    "if",
                    vec![
                        compare(CompareOp::Le, ident("n"), num(0.0)),
                        num(0.0),
                        call("countdown", vec![binary(BinOp::Sub, ident("n"), num(1.0))]),
                    ],
                ),
            )
            .unwrap();

            // Exact boundary: 255 recursive steps = 256 total frames succeeds; 256 fails.
            assert_eq!(
                env.eval(&call("countdown", vec![num((MAX_CALL_DEPTH - 1) as f64)]))
                    .unwrap(),
                real(0.0)
            );
            assert_eq!(
                env.eval(&call("countdown", vec![num(MAX_CALL_DEPTH as f64)])),
                Err(ValueError::RecursionLimitExceeded {
                    name: "countdown".into(),
                    limit: MAX_CALL_DEPTH,
                })
            );
            // Depth resets completely after RecursionLimitExceeded (255 succeeds again).
            assert_eq!(
                env.eval(&call("countdown", vec![num((MAX_CALL_DEPTH - 1) as f64)]))
                    .unwrap(),
                real(0.0)
            );

            // Depth resets completely after a mid-recursion runtime error.
            define_fn(
                &mut env,
                "boom_at_zero",
                &["n"],
                call(
                    "if",
                    vec![
                        compare(CompareOp::Le, ident("n"), num(0.0)),
                        div_by_zero_expr(),
                        call(
                            "boom_at_zero",
                            vec![binary(BinOp::Sub, ident("n"), num(1.0))],
                        ),
                    ],
                ),
            )
            .unwrap();
            assert_eq!(
                env.eval(&call("boom_at_zero", vec![num(200.0)])),
                Err(ValueError::DivisionByZero)
            );
            assert_eq!(
                env.eval(&call("countdown", vec![num((MAX_CALL_DEPTH - 1) as f64)]))
                    .unwrap(),
                real(0.0)
            );

            // Indirect call chain consumes depth across frames: outer adds 1 frame.
            define_fn(
                &mut env,
                "outer",
                &["n"],
                call("countdown", vec![ident("n")]),
            )
            .unwrap();
            assert_eq!(
                env.eval(&call("outer", vec![num((MAX_CALL_DEPTH - 2) as f64)]))
                    .unwrap(),
                real(0.0)
            );
            assert_eq!(
                env.eval(&call("outer", vec![num((MAX_CALL_DEPTH - 1) as f64)])),
                Err(ValueError::RecursionLimitExceeded {
                    name: "countdown".into(),
                    limit: MAX_CALL_DEPTH,
                })
            );

            // Aliased recursive function reports its original name on overflow.
            define(&mut env, "cd_alias", ident("countdown")).unwrap();
            assert_eq!(
                env.eval(&call("cd_alias", vec![num(MAX_CALL_DEPTH as f64)])),
                Err(ValueError::RecursionLimitExceeded {
                    name: "countdown".into(),
                    limit: MAX_CALL_DEPTH,
                })
            );

            // User recursive function overriding a builtin name (`sqrt`).
            define_fn(
                &mut env,
                "sqrt",
                &["n"],
                call(
                    "if",
                    vec![
                        compare(CompareOp::Le, ident("n"), num(0.0)),
                        num(1.0),
                        binary(
                            BinOp::Add,
                            num(1.0),
                            call("sqrt", vec![binary(BinOp::Sub, ident("n"), num(1.0))]),
                        ),
                    ],
                ),
            )
            .unwrap();
            assert_eq!(env.eval(&call("sqrt", vec![num(4.0)])).unwrap(), real(5.0));
        })
        .unwrap()
        .join()
        .unwrap();
}

// ============================================================================
// 4. Lazy `if`, short-circuit `&&`/`||`, eager `!`, and comparisons
// ============================================================================

#[test]
fn lazy_if_special_form_branches_case_insensitivity_and_errors() {
    let mut env = Environment::new();
    let err = Value::Error(Box::new(ValueError::DimensionOverflow));
    env.define("err_v", err.clone());
    env.define("undef_v", Value::Undefined);

    // Only selected branch is evaluated; unselected branch errors/sentinels are skipped.
    assert_eq!(
        env.eval(&call(
            "if",
            vec![Expr::Bool(true), num(10.0), div_by_zero_expr()]
        ))
        .unwrap(),
        real(10.0)
    );
    assert_eq!(
        env.eval(&call(
            "if",
            vec![Expr::Bool(false), div_by_zero_expr(), num(20.0)]
        ))
        .unwrap(),
        real(20.0)
    );
    assert_eq!(
        env.eval(&call(
            "if",
            vec![Expr::Bool(true), num(1.0), ident("err_v")]
        ))
        .unwrap(),
        real(1.0)
    );
    assert_eq!(
        env.eval(&call(
            "if",
            vec![Expr::Bool(false), ident("undef_v"), ident("err_v")]
        ))
        .unwrap(),
        err
    );
    assert_eq!(
        env.eval(&call(
            "IF",
            vec![Expr::Bool(true), num(7.0), div_by_zero_expr()]
        ))
        .unwrap(),
        real(7.0)
    );

    // Wrong arity is rejected without evaluating any argument.
    for (args, got) in [
        (vec![], 0usize),
        (vec![div_by_zero_expr()], 1),
        (vec![Expr::Bool(true), div_by_zero_expr()], 2),
        (
            vec![Expr::Bool(true), num(1.0), num(2.0), div_by_zero_expr()],
            4,
        ),
    ] {
        assert_eq!(
            env.eval(&call("if", args)),
            Err(ValueError::WrongArity {
                name: "if".into(),
                expected: "3",
                got,
            })
        );
    }

    // Non-boolean condition rejects without evaluating branches.
    for (cond, found) in [
        (num(1.0), ValueKind::Number),
        (complex_expr(1.0, 1.0), ValueKind::Number),
        (qty_expr(1.0, "m"), ValueKind::Quantity),
        (Expr::String("true".into()), ValueKind::String),
        (Expr::Vector(vec![Expr::Bool(true)]), ValueKind::Vector),
        (range_expr(num(0.0), None, num(1.0)), ValueKind::Range),
    ] {
        assert_eq!(
            env.eval(&call(
                "if",
                vec![cond, div_by_zero_expr(), div_by_zero_expr()]
            )),
            Err(ValueError::TypeMismatch {
                expected: "a boolean",
                found,
            })
        );
    }

    // Sentinel condition propagates without evaluating branches.
    assert_eq!(
        env.eval(&call(
            "if",
            vec![ident("err_v"), div_by_zero_expr(), div_by_zero_expr()]
        ))
        .unwrap(),
        err
    );
    assert_eq!(
        env.eval(&call(
            "if",
            vec![ident("undef_v"), div_by_zero_expr(), div_by_zero_expr()]
        ))
        .unwrap(),
        Value::Undefined
    );
}

#[test]
fn logical_and_or_short_circuit_and_eager_not() {
    let mut env = Environment::new();
    let err = Value::Error(Box::new(ValueError::DivisionByZero));
    env.define("err_v", err.clone());
    env.define("undef_v", Value::Undefined);

    // Truth table for && and ||.
    for (a, b) in [(false, false), (false, true), (true, false), (true, true)] {
        assert_eq!(
            env.eval(&logical(LogicalOp::And, Expr::Bool(a), Expr::Bool(b)))
                .unwrap(),
            Value::Bool(a && b)
        );
        assert_eq!(
            env.eval(&logical(LogicalOp::Or, Expr::Bool(a), Expr::Bool(b)))
                .unwrap(),
            Value::Bool(a || b)
        );
    }

    // Short-circuiting skips erroring, non-boolean, and sentinel RHS expressions.
    for rhs in [
        div_by_zero_expr(),
        ident("no_such_var"),
        num(42.0),
        ident("err_v"),
        ident("undef_v"),
    ] {
        assert_eq!(
            env.eval(&logical(LogicalOp::And, Expr::Bool(false), rhs.clone()))
                .unwrap(),
            Value::Bool(false)
        );
        assert_eq!(
            env.eval(&logical(LogicalOp::Or, Expr::Bool(true), rhs))
                .unwrap(),
            Value::Bool(true)
        );
    }

    // Non-short-circuited RHS is evaluated.
    assert_eq!(
        env.eval(&logical(
            LogicalOp::And,
            Expr::Bool(true),
            div_by_zero_expr()
        )),
        Err(ValueError::DivisionByZero)
    );
    assert_eq!(
        env.eval(&logical(LogicalOp::Or, Expr::Bool(false), num(1.0))),
        Err(ValueError::TypeMismatch {
            expected: "a boolean",
            found: ValueKind::Number,
        })
    );
    assert_eq!(
        env.eval(&logical(LogicalOp::And, Expr::Bool(true), ident("err_v")))
            .unwrap(),
        err
    );
    assert_eq!(
        env.eval(&logical(LogicalOp::Or, Expr::Bool(false), ident("undef_v")))
            .unwrap(),
        Value::Undefined
    );

    // Non-boolean or sentinel LHS returns before evaluating RHS.
    assert_eq!(
        env.eval(&logical(LogicalOp::And, num(1.0), div_by_zero_expr())),
        Err(ValueError::TypeMismatch {
            expected: "a boolean",
            found: ValueKind::Number,
        })
    );
    assert_eq!(
        env.eval(&logical(LogicalOp::Or, ident("err_v"), div_by_zero_expr()))
            .unwrap(),
        err
    );
    assert_eq!(
        env.eval(&logical(
            LogicalOp::And,
            ident("undef_v"),
            div_by_zero_expr()
        ))
        .unwrap(),
        Value::Undefined
    );

    // Eager `!` (Not).
    assert_eq!(
        env.eval(&Expr::Not(Box::new(Expr::Bool(true)))).unwrap(),
        Value::Bool(false)
    );
    assert_eq!(
        env.eval(&Expr::Not(Box::new(Expr::Bool(false)))).unwrap(),
        Value::Bool(true)
    );
    assert_eq!(
        env.eval(&Expr::Not(Box::new(Expr::Not(Box::new(Expr::Bool(true))))))
            .unwrap(),
        Value::Bool(true)
    );
    assert_eq!(
        env.eval(&Expr::Not(Box::new(num(0.0)))),
        Err(ValueError::TypeMismatch {
            expected: "a boolean",
            found: ValueKind::Number,
        })
    );
    assert_eq!(
        env.eval(&Expr::Not(Box::new(div_by_zero_expr()))),
        Err(ValueError::DivisionByZero)
    );
    assert_eq!(env.eval(&Expr::Not(Box::new(ident("err_v")))).unwrap(), err);
    assert_eq!(
        env.eval(&Expr::Not(Box::new(ident("undef_v")))).unwrap(),
        Value::Undefined
    );
}

#[test]
fn comparisons_real_complex_quantities_strings_bools_and_sentinels() {
    let mut env = Environment::new();
    let err = Value::Error(Box::new(ValueError::DivisionByZero));
    env.define("err_v", err.clone());
    env.define("undef_v", Value::Undefined);

    // Real numbers including -0.0 == +0.0.
    assert_eq!(
        env.eval(&compare(CompareOp::Eq, num(-0.0), num(0.0)))
            .unwrap(),
        Value::Bool(true)
    );
    assert_eq!(
        env.eval(&compare(CompareOp::Lt, num(2.0), num(3.0)))
            .unwrap(),
        Value::Bool(true)
    );
    assert_eq!(
        env.eval(&compare(CompareOp::Le, num(3.0), num(3.0)))
            .unwrap(),
        Value::Bool(true)
    );
    assert_eq!(
        env.eval(&compare(CompareOp::Gt, num(3.0), num(2.0)))
            .unwrap(),
        Value::Bool(true)
    );
    assert_eq!(
        env.eval(&compare(CompareOp::Ge, num(2.0), num(3.0)))
            .unwrap(),
        Value::Bool(false)
    );

    // Same-dimension linear and affine quantities compare in canonical SI.
    assert_eq!(
        env.eval(&compare(
            CompareOp::Eq,
            qty_expr(1.0, "m"),
            qty_expr(100.0, "cm")
        ))
        .unwrap(),
        Value::Bool(true)
    );
    assert_eq!(
        env.eval(&compare(
            CompareOp::Lt,
            qty_expr(50.0, "cm"),
            qty_expr(1.0, "m")
        ))
        .unwrap(),
        Value::Bool(true)
    );
    assert_eq!(
        env.eval(&compare(
            CompareOp::Eq,
            affine_expr(20.0, "°C"),
            qty_expr(293.15, "K")
        ))
        .unwrap(),
        Value::Bool(true)
    );
    assert_eq!(
        env.eval(&compare(
            CompareOp::Lt,
            affine_expr(20.0, "°C"),
            affine_expr(25.0, "°C")
        ))
        .unwrap(),
        Value::Bool(true)
    );

    // Complex equality works; complex ordering returns TypeMismatch.
    assert_eq!(
        env.eval(&compare(
            CompareOp::Eq,
            complex_expr(3.0, 4.0),
            complex_expr(3.0, 4.0)
        ))
        .unwrap(),
        Value::Bool(true)
    );
    assert_eq!(
        env.eval(&compare(
            CompareOp::Ne,
            complex_expr(3.0, 4.0),
            complex_expr(3.0, -4.0)
        ))
        .unwrap(),
        Value::Bool(true)
    );
    for op in [CompareOp::Lt, CompareOp::Le, CompareOp::Gt, CompareOp::Ge] {
        assert_eq!(
            env.eval(&compare(op, complex_expr(1.0, 1.0), num(2.0))),
            Err(ValueError::TypeMismatch {
                expected: "a real number",
                found: ValueKind::Number,
            })
        );
        assert_eq!(
            env.eval(&compare(
                op,
                binary(BinOp::Mul, complex_expr(1.0, 1.0), ident("m")),
                qty_expr(2.0, "m"),
            )),
            Err(ValueError::TypeMismatch {
                expected: "a real quantity",
                found: ValueKind::Quantity,
            })
        );
    }

    // Booleans support Eq/Ne and reject ordering; strings order ordinally.
    assert_eq!(
        env.eval(&compare(CompareOp::Ne, Expr::Bool(true), Expr::Bool(false)))
            .unwrap(),
        Value::Bool(true)
    );
    assert_eq!(
        env.eval(&compare(
            CompareOp::Eq,
            Expr::String("abc".into()),
            Expr::String("abc".into())
        ))
        .unwrap(),
        Value::Bool(true)
    );
    assert_eq!(
        env.eval(&compare(
            CompareOp::Lt,
            Expr::String("a".into()),
            Expr::String("b".into())
        ))
        .unwrap(),
        Value::Bool(true)
    );
    assert_eq!(
        env.eval(&compare(
            CompareOp::Ge,
            Expr::String("b".into()),
            Expr::String("a".into())
        ))
        .unwrap(),
        Value::Bool(true)
    );
    assert!(matches!(
        env.eval(&compare(CompareOp::Eq, Expr::Bool(true), num(1.0))),
        Err(ValueError::TypeMismatch {
            expected: "a boolean",
            found: ValueKind::Number,
        })
    ));
    assert_eq!(
        env.eval(&compare(CompareOp::Eq, num(1.0), qty_expr(1.0, "m"))),
        Err(ValueError::DimensionMismatch)
    );

    // Sentinel propagation: Error wins over Undefined.
    assert_eq!(
        env.eval(&compare(CompareOp::Lt, ident("undef_v"), ident("err_v")))
            .unwrap(),
        err
    );
    assert_eq!(
        env.eval(&compare(CompareOp::Eq, ident("undef_v"), num(1.0)))
            .unwrap(),
        Value::Undefined
    );
}

// ============================================================================
// 5. Builtins across real/complex domains, units, and errors
// ============================================================================

#[test]
fn builtins_trig_and_inverse_trig_real_complex_and_errors() {
    // Real values + degree conversions + case-insensitive dispatch.
    assert_real_close(
        &eval_top(call("sin", vec![num(0.0)])).unwrap(),
        0.0,
        "sin(0)",
    );
    assert_real_close(
        &eval_top(call("SIN", vec![qty_expr(90.0, "deg")])).unwrap(),
        1.0,
        "SIN(90 deg)",
    );
    assert_real_close(
        &eval_top(call("cos", vec![ident("pi")])).unwrap(),
        -1.0,
        "cos(pi)",
    );
    assert_real_close(
        &eval_top(call("tan", vec![qty_expr(45.0, "deg")])).unwrap(),
        1.0,
        "tan(45 deg)",
    );
    assert_real_close(
        &eval_top(call("asin", vec![num(1.0)])).unwrap(),
        FRAC_PI_2,
        "asin(1)",
    );
    assert_real_close(
        &eval_top(call("acos", vec![num(0.0)])).unwrap(),
        FRAC_PI_2,
        "acos(0)",
    );
    assert_real_close(
        &eval_top(call("atan", vec![num(1.0)])).unwrap(),
        FRAC_PI_4,
        "atan(1)",
    );

    // Complex trig identity: sin(z)^2 + cos(z)^2 == 1, tan(z) == sin(z)/cos(z).
    let z = complex_expr(0.7, -1.2);
    let pythag = eval_top(binary(
        BinOp::Add,
        binary(BinOp::Pow, call("sin", vec![z.clone()]), num(2.0)),
        binary(BinOp::Pow, call("cos", vec![z.clone()]), num(2.0)),
    ))
    .unwrap();
    assert_complex_close(&pythag, 1.0, 0.0, "sin(z)^2 + cos(z)^2");

    let tan_z = eval_top(call("tan", vec![z.clone()])).unwrap();
    let ratio = eval_top(binary(
        BinOp::Div,
        call("sin", vec![z.clone()]),
        call("cos", vec![z.clone()]),
    ))
    .unwrap();
    let Value::Number(ratio_n) = ratio else {
        panic!("expected number");
    };
    assert_complex_close(&tan_z, ratio_n.re(), ratio_n.im(), "tan(z) == sin/cos");

    // Complex inverse trig round-trips: sin(asin(2)) == 2, cos(acos(2)) == 2, tan(atan(z)) == z.
    let asin_2 = eval_top(call("asin", vec![num(2.0)])).unwrap();
    assert!(matches!(asin_2, Value::Number(Number::Complex(_))));
    assert_complex_close(
        &eval_top(call("sin", vec![call("asin", vec![num(2.0)])])).unwrap(),
        2.0,
        0.0,
        "sin(asin(2))",
    );
    assert_complex_close(
        &eval_top(call("cos", vec![call("acos", vec![num(2.0)])])).unwrap(),
        2.0,
        0.0,
        "cos(acos(2))",
    );
    assert_complex_close(
        &eval_top(call("tan", vec![call("atan", vec![z.clone()])])).unwrap(),
        0.7,
        -1.2,
        "tan(atan(z))",
    );

    // Poles and overflow.
    assert!(matches!(
        eval_top(call("atan", vec![ident("i")])),
        Err(ValueError::InvalidArgument(_))
    ));
    assert_eq!(
        eval_top(call("atan", vec![Expr::Neg(Box::new(ident("i")))])),
        Err(ValueError::DivisionByZero)
    );
    assert_eq!(
        eval_top(call("sin", vec![complex_expr(0.0, 1000.0)])),
        Err(ValueError::NonFiniteResult)
    );

    // Dimension, type, and arity errors across all 6 trig builtins.
    for name in ["sin", "cos", "tan", "asin", "acos", "atan"] {
        assert_eq!(
            eval_top(call(name, vec![qty_expr(1.0, "m")])),
            Err(ValueError::DimensionMismatch),
            "{name}(1 m)"
        );
        assert_eq!(
            eval_top(call(name, vec![Expr::Bool(true)])),
            Err(ValueError::TypeMismatch {
                expected: "a number",
                found: ValueKind::Bool,
            }),
            "{name}(true)"
        );
        assert_eq!(
            eval_top(call(name, vec![num(1.0), num(2.0)])),
            Err(ValueError::WrongArity {
                name: name.into(),
                expected: "1",
                got: 2,
            }),
            "{name} wrong arity"
        );
    }
}

#[test]
fn builtins_hyperbolic_and_inverse_hyperbolic_real_complex_and_errors() {
    assert_real_close(
        &eval_top(call("sinh", vec![num(0.0)])).unwrap(),
        0.0,
        "sinh(0)",
    );
    assert_real_close(
        &eval_top(call("cosh", vec![num(0.0)])).unwrap(),
        1.0,
        "cosh(0)",
    );
    assert_real_close(
        &eval_top(call("tanh", vec![num(0.0)])).unwrap(),
        0.0,
        "tanh(0)",
    );
    assert_real_close(
        &eval_top(call("asinh", vec![num(0.0)])).unwrap(),
        0.0,
        "asinh(0)",
    );
    assert_real_close(
        &eval_top(call("acosh", vec![num(1.0)])).unwrap(),
        0.0,
        "acosh(1)",
    );
    assert_real_close(
        &eval_top(call("atanh", vec![num(0.0)])).unwrap(),
        0.0,
        "atanh(0)",
    );

    // Complex hyperbolic identity: cosh(z)^2 - sinh(z)^2 == 1.
    let z = complex_expr(0.5, 0.9);
    let diff = eval_top(binary(
        BinOp::Sub,
        binary(BinOp::Pow, call("cosh", vec![z.clone()]), num(2.0)),
        binary(BinOp::Pow, call("sinh", vec![z.clone()]), num(2.0)),
    ))
    .unwrap();
    assert_complex_close(&diff, 1.0, 0.0, "cosh(z)^2 - sinh(z)^2");

    // Complex lifting & round-trips for inverse hyperbolics.
    assert_complex_close(
        &eval_top(call("acosh", vec![num(0.0)])).unwrap(),
        0.0,
        FRAC_PI_2,
        "acosh(0)",
    );
    assert_complex_close(
        &eval_top(call("acosh", vec![num(-1.0)])).unwrap(),
        0.0,
        PI,
        "acosh(-1)",
    );
    assert_complex_close(
        &eval_top(call("sinh", vec![call("asinh", vec![z.clone()])])).unwrap(),
        0.5,
        0.9,
        "sinh(asinh(z))",
    );
    assert_complex_close(
        &eval_top(call("cosh", vec![call("acosh", vec![z.clone()])])).unwrap(),
        0.5,
        0.9,
        "cosh(acosh(z))",
    );
    assert_complex_close(
        &eval_top(call("tanh", vec![call("atanh", vec![num(2.0)])])).unwrap(),
        2.0,
        0.0,
        "tanh(atanh(2))",
    );

    // Poles and overflow.
    assert_eq!(
        eval_top(call("atanh", vec![num(1.0)])),
        Err(ValueError::DivisionByZero)
    );
    assert_eq!(
        eval_top(call("atanh", vec![num(-1.0)])),
        Err(ValueError::DivisionByZero)
    );
    assert_eq!(
        eval_top(call("sinh", vec![num(1000.0)])),
        Err(ValueError::NonFiniteResult)
    );
    assert_eq!(
        eval_top(call("cosh", vec![num(1000.0)])),
        Err(ValueError::NonFiniteResult)
    );

    for name in ["sinh", "cosh", "tanh", "asinh", "acosh", "atanh"] {
        assert_eq!(
            eval_top(call(name, vec![qty_expr(1.0, "s")])),
            Err(ValueError::DimensionMismatch)
        );
        assert_eq!(
            eval_top(call(name, vec![])),
            Err(ValueError::WrongArity {
                name: name.into(),
                expected: "1",
                got: 0,
            })
        );
    }
}

#[test]
fn builtins_exp_ln_log_log2_log10_real_complex_and_errors() {
    assert_real_close(
        &eval_top(call("exp", vec![num(0.0)])).unwrap(),
        1.0,
        "exp(0)",
    );
    assert_real_close(&eval_top(call("exp", vec![num(1.0)])).unwrap(), E, "exp(1)");
    assert_real_close(&eval_top(call("ln", vec![num(1.0)])).unwrap(), 0.0, "ln(1)");
    assert_real_close(
        &eval_top(call("ln", vec![ident("e")])).unwrap(),
        1.0,
        "ln(e)",
    );
    assert_real_close(
        &eval_top(call("log", vec![num(100.0)])).unwrap(),
        2.0,
        "log(100)",
    );
    assert_real_close(
        &eval_top(call("log10", vec![num(1000.0)])).unwrap(),
        3.0,
        "log10(1000)",
    );
    assert_real_close(
        &eval_top(call("log2", vec![num(8.0)])).unwrap(),
        3.0,
        "log2(8)",
    );

    // Complex branch behavior: exp(i*pi) == -1, ln(-1) == i*pi, log/log10/log2 lift to complex.
    assert_complex_close(
        &eval_top(call(
            "exp",
            vec![binary(BinOp::Mul, ident("i"), ident("pi"))],
        ))
        .unwrap(),
        -1.0,
        0.0,
        "exp(i*pi)",
    );
    assert_complex_close(
        &eval_top(call("ln", vec![num(-1.0)])).unwrap(),
        0.0,
        PI,
        "ln(-1)",
    );
    assert_complex_close(
        &eval_top(call("log10", vec![num(-10.0)])).unwrap(),
        1.0,
        PI / 10.0_f64.ln(),
        "log10(-10)",
    );
    assert_eq!(
        eval_top(call("log", vec![num(-10.0)])).unwrap(),
        eval_top(call("log10", vec![num(-10.0)])).unwrap()
    );
    assert_complex_close(
        &eval_top(call("log2", vec![num(-2.0)])).unwrap(),
        1.0,
        PI / 2.0_f64.ln(),
        "log2(-2)",
    );

    // Zero poles and overflow.
    assert_eq!(
        eval_top(call("exp", vec![num(1000.0)])),
        Err(ValueError::NonFiniteResult)
    );
    for name in ["ln", "log", "log10", "log2"] {
        assert!(
            matches!(
                eval_top(call(name, vec![num(0.0)])),
                Err(ValueError::InvalidArgument(_))
            ),
            "{name}(0) must fail"
        );
    }

    for name in ["exp", "ln", "log10", "log2"] {
        assert_eq!(
            eval_top(call(name, vec![qty_expr(2.0, "m")])),
            Err(ValueError::DimensionMismatch)
        );
        assert_eq!(
            eval_top(call(name, vec![])),
            Err(ValueError::WrongArity {
                name: name.into(),
                expected: "1",
                got: 0,
            })
        );
    }
    // Reference `log(z, [b])`: optional positive real base (default 10).
    assert_eq!(
        eval_top(call("log", vec![qty_expr(2.0, "m")])),
        Err(ValueError::DimensionMismatch)
    );
    assert_eq!(
        eval_top(call("log", vec![])),
        Err(ValueError::WrongArity {
            name: "log".into(),
            expected: "1 or 2",
            got: 0,
        })
    );
    assert_real_close(
        &eval_top(call("log", vec![num(8.0), num(2.0)])).unwrap(),
        3.0,
        "log(8, 2)",
    );
    assert_complex_close(
        &eval_top(call("log", vec![num(-10.0), num(10.0)])).unwrap(),
        1.0,
        PI / 10.0_f64.ln(),
        "log(-10, 10)",
    );
    assert_eq!(
        eval_top(call("log", vec![num(8.0), num(1.0)])),
        Err(ValueError::InvalidArgument("Invalid base".into()))
    );
    assert_eq!(
        eval_top(call("log", vec![num(8.0), num(-2.0)])),
        Err(ValueError::InvalidArgument("Invalid base".into()))
    );
}

#[test]
fn builtins_sqrt_real_complex_units_and_errors() {
    assert_eq!(eval_top(call("sqrt", vec![num(0.0)])).unwrap(), real(0.0));
    assert_eq!(eval_top(call("sqrt", vec![num(9.0)])).unwrap(), real(3.0));
    assert_eq!(
        eval_top(call("sqrt", vec![num(-1.0)])).unwrap(),
        cplx(0.0, 1.0)
    );
    assert_complex_close(
        &eval_top(call("sqrt", vec![complex_expr(3.0, 4.0)])).unwrap(),
        2.0,
        1.0,
        "sqrt(3+4i)",
    );

    // Even-exponent unitful sqrt halves exponents and clears display; negative lifts to complex.
    let area = binary(BinOp::Pow, qty_expr(10.0, "cm"), num(2.0));
    assert_qty_real_close(
        &eval_top(call("sqrt", vec![area])).unwrap(),
        0.1,
        Dimension::LENGTH,
        None,
        "sqrt((10 cm)^2)",
    );
    let neg_area = binary(
        BinOp::Mul,
        num(-1.0),
        binary(BinOp::Pow, ident("m"), num(2.0)),
    );
    let root_neg_area = eval_top(call("sqrt", vec![neg_area])).unwrap();
    let Value::Quantity(q) = root_neg_area else {
        panic!("expected quantity, got {root_neg_area:?}");
    };
    assert_eq!(q.dim, Dimension::LENGTH);
    assert_eq!(q.display, None);
    assert_eq!(q.value, Number::complex(0.0, 1.0).unwrap());

    // Fractional unit exponents follow Mathcad's rational dimension grid.
    let odd_root = eval_top(call("sqrt", vec![qty_expr(4.0, "m")])).unwrap();
    let Value::Quantity(odd_q) = odd_root else {
        panic!("expected fractional quantity");
    };
    assert_eq!(odd_q.value, Number::Real(2.0));
    assert_eq!(odd_q.dim, Dimension::LENGTH.checked_powf(0.5).unwrap());
    assert_eq!(odd_q.display, None);
    assert_eq!(
        eval_top(call("cbrt", vec![qty_expr(8.0, "m").clone()])).unwrap(),
        Value::quantity(
            Number::Real(2.0),
            Dimension::LENGTH.checked_pow_ratio(1, 3).unwrap(),
            None,
        )
        .unwrap()
    );
    assert_eq!(
        eval_top(call("sqrt", vec![affine_expr(20.0, "°C")])),
        Err(ValueError::InvalidTemperatureOperation)
    );
    assert_eq!(
        eval_top(call("sqrt", vec![Expr::String("9".into())])),
        Err(ValueError::TypeMismatch {
            expected: "a number or quantity",
            found: ValueKind::String,
        })
    );
    assert_eq!(
        eval_top(call("sqrt", vec![])),
        Err(ValueError::WrongArity {
            name: "sqrt".into(),
            expected: "1",
            got: 0,
        })
    );
}

/// Regression coverage for `cbrt`, which `docs/specs/core-value-eval.md` lists
/// among the required builtins.
#[test]
fn builtin_cbrt_spec_discrepancy_reproducer() {
    let result = eval_top(call("cbrt", vec![num(8.0)]));
    assert_real_close(
        &result.expect("cbrt(8) should evaluate to 2"),
        2.0,
        "cbrt(8)",
    );
}

#[test]
fn builtins_abs_sign_and_rounding_family() {
    // abs: real, negative, complex, linear quantities (preserving display), overflow, affine.
    assert_eq!(eval_top(call("abs", vec![num(-7.5)])).unwrap(), real(7.5));
    assert_eq!(eval_top(call("abs", vec![num(-0.0)])).unwrap(), real(0.0));
    assert_eq!(
        eval_top(call("abs", vec![complex_expr(3.0, 4.0)])).unwrap(),
        real(5.0)
    );
    assert_qty_real_close(
        &eval_top(call("abs", vec![qty_expr(-5.0, "cm")])).unwrap(),
        0.05,
        Dimension::LENGTH,
        Some("cm"),
        "abs(-5 cm)",
    );
    let complex_ohm = binary(BinOp::Mul, complex_expr(3.0, 4.0), ident("Ω"));
    assert_qty_real_close(
        &eval_top(call("abs", vec![complex_ohm])).unwrap(),
        5.0,
        Dimension([2, 1, -3, -2, 0, 0, 0]),
        Some("Ω"),
        "abs((3+4i) Ω)",
    );
    assert_eq!(
        eval_top(call("abs", vec![complex_expr(1.5e308, 1.5e308)])),
        Err(ValueError::NonFiniteResult)
    );
    assert_eq!(
        eval_top(call("abs", vec![affine_expr(20.0, "°C")])),
        Err(ValueError::InvalidTemperatureOperation)
    );

    // sign (real only, zero -> 0) and signum (complex sign, zero -> optional fallback).
    for (input, expected) in [(4.2, 1.0), (-4.2, -1.0), (0.0, 0.0), (-0.0, 0.0)] {
        assert_eq!(
            eval_top(call("sign", vec![num(input)])).unwrap(),
            real(expected)
        );
    }
    assert_eq!(
        eval_top(call("sign", vec![qty_expr(-3.0, "m")])).unwrap(),
        real(-1.0)
    );
    assert_eq!(
        eval_top(call("sign", vec![complex_expr(1.0, 1.0)])),
        Err(ValueError::TypeMismatch {
            expected: "a real number",
            found: ValueKind::Number,
        })
    );
    assert_eq!(
        eval_top(call(
            "sign",
            vec![binary(BinOp::Mul, complex_expr(1.0, 1.0), ident("m"))]
        )),
        Err(ValueError::TypeMismatch {
            expected: "a real quantity",
            found: ValueKind::Quantity,
        })
    );
    assert_eq!(eval_top(call("signum", vec![num(4.2)])).unwrap(), real(1.0));
    assert_eq!(
        eval_top(call("signum", vec![num(-4.2)])).unwrap(),
        real(-1.0)
    );
    assert_eq!(eval_top(call("signum", vec![num(0.0)])).unwrap(), real(1.0));
    assert_eq!(
        eval_top(call("signum", vec![num(0.0), num(5.0)])).unwrap(),
        real(5.0)
    );
    assert_eq!(
        eval_top(call("signum", vec![num(0.0), num(-2.0), num(3.0)])),
        Err(ValueError::WrongArity {
            name: "signum".into(),
            expected: "1 or 2",
            got: 3,
        })
    );
    let root_half = FRAC_1_SQRT_2;
    assert_complex_close(
        &eval_top(call("signum", vec![complex_expr(1.0, 1.0)])).unwrap(),
        root_half,
        root_half,
        "signum(1+i)",
    );
    assert_eq!(
        eval_top(call("signum", vec![qty_expr(-3.0, "m")])).unwrap(),
        real(-1.0)
    );

    // Rounding family: floor, ceil, round (half away from zero), trunc.
    assert_eq!(eval_top(call("floor", vec![num(2.9)])).unwrap(), real(2.0));
    assert_eq!(
        eval_top(call("floor", vec![num(-2.1)])).unwrap(),
        real(-3.0)
    );
    assert_eq!(eval_top(call("ceil", vec![num(2.1)])).unwrap(), real(3.0));
    assert_eq!(eval_top(call("ceil", vec![num(-2.9)])).unwrap(), real(-2.0));
    assert_eq!(eval_top(call("round", vec![num(2.5)])).unwrap(), real(3.0));
    assert_eq!(
        eval_top(call("round", vec![num(-2.5)])).unwrap(),
        real(-3.0)
    );
    assert_eq!(eval_top(call("round", vec![num(1.5)])).unwrap(), real(2.0));
    assert_eq!(
        eval_top(call("round", vec![num(-1.5)])).unwrap(),
        real(-2.0)
    );
    assert_eq!(eval_top(call("trunc", vec![num(2.9)])).unwrap(), real(2.0));
    assert_eq!(
        eval_top(call("trunc", vec![num(-2.9)])).unwrap(),
        real(-2.0)
    );

    // Reference `round(z, [n])` optional decimal places and uppercase multiples.
    assert_eq!(
        eval_top(call("round", vec![num(1.2345), num(2.0)])).unwrap(),
        real(1.23)
    );
    assert_eq!(
        eval_top(call("round", vec![num(1250.0), num(-2.0)])).unwrap(),
        real(1300.0)
    );
    assert_eq!(
        eval_top(call("round", vec![num(1.26), num(1.0)])).unwrap(),
        real(1.3)
    );
    assert_eq!(
        eval_top(call("round", vec![num(1.0), num(1.5)])),
        Err(ValueError::InvalidArgument("must be integer".into()))
    );
    assert_eq!(
        eval_top(call("Round", vec![num(1.234), num(0.01)])).unwrap(),
        real(1.23)
    );
    assert_qty_real_close(
        &eval_top(call(
            "Floor",
            vec![qty_expr(3.23, "m"), qty_expr(1.0, "ft")],
        ))
        .unwrap(),
        10.0 * 0.3048,
        Dimension::LENGTH,
        Some("ft"),
        "Floor(3.23 m, 1 ft)",
    );

    // Complex values round each component independently.
    assert_complex_close(
        &eval_top(call("floor", vec![complex_expr(-1.2, 2.7)])).unwrap(),
        -2.0,
        2.0,
        "floor(-1.2+2.7i)",
    );
    assert_complex_close(
        &eval_top(call("ceil", vec![complex_expr(-1.2, 2.7)])).unwrap(),
        -1.0,
        3.0,
        "ceil(-1.2+2.7i)",
    );
    assert_complex_close(
        &eval_top(call("round", vec![complex_expr(1.26, 2.34), num(1.0)])).unwrap(),
        1.3,
        2.3,
        "round(1.26+2.34i, 1)",
    );
    assert_complex_close(
        &eval_top(call("trunc", vec![complex_expr(-1.2, 2.7)])).unwrap(),
        -1.0,
        2.0,
        "trunc(-1.2+2.7i)",
    );

    // Negative zero canonicalisation on rounding to zero.
    for (name, input) in [("round", -0.4), ("trunc", -0.5), ("ceil", -0.5)] {
        let val = eval_top(call(name, vec![num(input)])).unwrap();
        assert!(
            matches!(val, Value::Number(Number::Real(x)) if x == 0.0 && x.is_sign_positive()),
            "{name}({input}) must canonicalise -0.0 to +0.0, got {val:?}"
        );
    }

    for name in ["floor", "ceil", "round", "trunc"] {
        assert_eq!(
            eval_top(call(name, vec![qty_expr(1.5, "m")])),
            Err(ValueError::DimensionMismatch)
        );
        let expected = if name == "round" { "1 or 2" } else { "1" };
        assert_eq!(
            eval_top(call(name, vec![])),
            Err(ValueError::WrongArity {
                name: name.into(),
                expected,
                got: 0,
            })
        );
    }
}

#[test]
fn builtins_atan2_mod_min_max_real_units_and_errors() {
    // atan2(x, y) = arg(x + yi) per Mathcad polar_angles reference help.
    assert_real_close(
        &eval_top(call("atan2", vec![num(1.0), num(1.0)])).unwrap(),
        FRAC_PI_4,
        "atan2(1, 1)",
    );
    assert_real_close(
        &eval_top(call("atan2", vec![num(1.0), num(-1.0)])).unwrap(),
        -FRAC_PI_4,
        "atan2(1, -1)",
    );
    assert_real_close(
        &eval_top(call("atan2", vec![num(-1.0), num(-1.0)])).unwrap(),
        -3.0 * FRAC_PI_4,
        "atan2(-1, -1)",
    );
    assert_real_close(
        &eval_top(call("atan2", vec![num(-1.0), num(1.0)])).unwrap(),
        3.0 * FRAC_PI_4,
        "atan2(-1, 1)",
    );
    assert_eq!(
        eval_top(call("atan2", vec![num(0.0), num(0.0)])),
        Err(ValueError::InvalidArgument(
            "atan2(0, 0) is undefined".into()
        ))
    );
    assert_real_close(
        &eval_top(call(
            "atan2",
            vec![qty_expr(1.0, "m"), qty_expr(100.0, "cm")],
        ))
        .unwrap(),
        FRAC_PI_4,
        "atan2(1 m, 100 cm)",
    );
    assert_eq!(
        eval_top(call("atan2", vec![qty_expr(1.0, "m"), qty_expr(1.0, "s")])),
        Err(ValueError::DimensionMismatch)
    );
    assert_eq!(
        eval_top(call("atan2", vec![num(1.0), qty_expr(1.0, "m")])),
        Err(ValueError::DimensionMismatch)
    );
    assert_eq!(
        eval_top(call("atan2", vec![complex_expr(1.0, 1.0), num(1.0)])),
        Err(ValueError::TypeMismatch {
            expected: "a real number",
            found: ValueKind::Number,
        })
    );
    assert_eq!(
        eval_top(call("atan2", vec![num(1.0)])),
        Err(ValueError::WrongArity {
            name: "atan2".into(),
            expected: "2",
            got: 1,
        })
    );

    // mod: Mathcad mcmod uses the dividend sign and absorbs quotient roundoff.
    assert_eq!(
        eval_top(call("mod", vec![num(7.0), num(3.0)])).unwrap(),
        real(1.0)
    );
    assert_eq!(
        eval_top(call("mod", vec![num(-1.0), num(3.0)])).unwrap(),
        real(-1.0)
    );
    assert_eq!(
        eval_top(call("mod", vec![num(7.0), num(-3.0)])).unwrap(),
        real(1.0)
    );
    assert_eq!(
        eval_top(call("mod", vec![num(-7.0), num(-3.0)])).unwrap(),
        real(-1.0)
    );
    assert_eq!(
        eval_top(call("mod", vec![num(6.0), num(3.0)])).unwrap(),
        real(0.0)
    );
    assert_eq!(
        eval_top(call("mod", vec![num(0.3), num(0.1)])).unwrap(),
        real(0.0)
    );
    assert_eq!(
        eval_top(call("mod", vec![num(-0.3), num(0.1)])).unwrap(),
        real(0.0)
    );
    assert_qty_real_close(
        &eval_top(call("mod", vec![qty_expr(150.0, "cm"), qty_expr(1.0, "m")])).unwrap(),
        0.5,
        Dimension::LENGTH,
        Some("cm"),
        "mod(150 cm, 1 m)",
    );
    assert_eq!(
        eval_top(call("mod", vec![num(5.0), num(0.0)])),
        Err(ValueError::DivisionByZero)
    );
    assert_eq!(
        eval_top(call("mod", vec![num(1e308), num(1e-308)])),
        Err(ValueError::DivisionByZero)
    );
    assert_eq!(
        eval_top(call("mod", vec![qty_expr(1.0, "m"), qty_expr(1.0, "s")])),
        Err(ValueError::DimensionMismatch)
    );
    assert_eq!(
        eval_top(call("mod", vec![complex_expr(1.0, 1.0), num(2.0)])),
        Err(ValueError::TypeMismatch {
            expected: "a real number",
            found: ValueKind::Number,
        })
    );
    assert_eq!(
        eval_top(call("mod", vec![num(1.0)])),
        Err(ValueError::WrongArity {
            name: "mod".into(),
            expected: "2",
            got: 1,
        })
    );

    // min / max: 2+ args, unit conversions, affine temperatures, errors.
    assert_eq!(
        eval_top(call("min", vec![num(5.0), num(-2.0), num(3.0), num(-2.0)])).unwrap(),
        real(-2.0)
    );
    assert_eq!(
        eval_top(call("max", vec![num(-10.0), num(0.0), num(4.5), num(2.0)])).unwrap(),
        real(4.5)
    );
    assert_qty_real_close(
        &eval_top(call("min", vec![qty_expr(1.0, "m"), qty_expr(50.0, "cm")])).unwrap(),
        0.5,
        Dimension::LENGTH,
        Some("cm"),
        "min(1 m, 50 cm)",
    );
    assert_qty_real_close(
        &eval_top(call("max", vec![qty_expr(50.0, "cm"), qty_expr(1.0, "m")])).unwrap(),
        1.0,
        Dimension::LENGTH,
        Some("m"),
        "max(50 cm, 1 m)",
    );
    assert_qty_real_close(
        &eval_top(call(
            "min",
            vec![affine_expr(20.0, "°C"), affine_expr(30.0, "°C")],
        ))
        .unwrap(),
        293.15,
        Dimension::TEMPERATURE,
        Some("°C"),
        "min(20 °C, 30 °C)",
    );
    assert_qty_real_close(
        &eval_top(call(
            "max",
            vec![affine_expr(20.0, "°C"), affine_expr(100.0, "°F")],
        ))
        .unwrap(),
        (100.0 - 32.0) * 5.0 / 9.0 + 273.15,
        Dimension::TEMPERATURE,
        Some("°F"),
        "max(20 °C, 100 °F)",
    );

    for name in ["min", "max"] {
        assert_eq!(
            eval_top(call(name, vec![])),
            Err(ValueError::WrongArity {
                name: name.into(),
                expected: "at least 1",
                got: 0,
            })
        );
        assert_eq!(eval_top(call(name, vec![num(1.0)])).unwrap(), real(1.0));
        assert_eq!(
            eval_top(call(name, vec![qty_expr(1.0, "m"), qty_expr(1.0, "s")])),
            Err(ValueError::DimensionMismatch)
        );
        assert_eq!(
            eval_top(call(name, vec![num(1.0), qty_expr(1.0, "m")])),
            Err(ValueError::DimensionMismatch)
        );
        assert_eq!(
            eval_top(call(name, vec![Expr::Bool(true), Expr::Bool(false)])),
            Err(ValueError::TypeMismatch {
                expected: "numbers or quantities",
                found: ValueKind::Bool,
            })
        );
    }
    // Arrays, strings, and independent real/imaginary complex extrema.
    assert_eq!(
        eval_top(call(
            "min",
            vec![Expr::Vector(vec![num(3.0), num(-2.0), num(7.0)])]
        ))
        .unwrap(),
        real(-2.0)
    );
    assert_eq!(
        eval_top(call(
            "max",
            vec![Expr::Matrix {
                rows: 2,
                cols: 2,
                data: vec![num(1.0), num(8.0), num(5.0), num(2.0)],
            }]
        ))
        .unwrap(),
        real(8.0)
    );
    assert_eq!(
        eval_top(call(
            "min",
            vec![Expr::Vector(vec![
                complex_expr(3.0, 4.0),
                complex_expr(2.0, 1.0),
                complex_expr(-5.0, 7.0),
            ])]
        ))
        .unwrap(),
        cplx(-5.0, 1.0)
    );
    assert_eq!(
        eval_top(call(
            "max",
            vec![Expr::Vector(vec![
                complex_expr(3.0, 4.0),
                complex_expr(2.0, 1.0),
            ])]
        ))
        .unwrap(),
        cplx(3.0, 4.0)
    );
    assert_eq!(
        eval_top(call(
            "min",
            vec![Expr::String("pear".into()), Expr::String("apple".into())]
        ))
        .unwrap(),
        Value::String("apple".into())
    );
}

#[test]
fn builtins_polar_re_im_conj_conjugate_and_complex_arg() {
    // polar: real folding at theta=0, deg units, real linear quantity preserves dim/display.
    assert_eq!(
        eval_top(call("polar", vec![num(5.0), num(0.0)])).unwrap(),
        real(5.0)
    );
    assert_complex_close(
        &eval_top(call("polar", vec![num(5.0), qty_expr(90.0, "deg")])).unwrap(),
        0.0,
        5.0,
        "polar(5, 90 deg)",
    );
    let polar_ohm = eval_top(call(
        "polar",
        vec![
            qty_expr(5.0, "Ω"),
            binary(BinOp::Div, ident("pi"), num(2.0)),
        ],
    ))
    .unwrap();
    let Value::Quantity(q) = polar_ohm else {
        panic!("expected quantity, got {polar_ohm:?}");
    };
    assert_eq!(q.display.as_deref(), Some("Ω"));
    assert_f64_close(q.value.re(), 0.0, TOL, "polar ohm re");
    assert_f64_close(q.value.im(), 5.0, TOL, "polar ohm im");

    assert_eq!(
        eval_top(call("polar", vec![num(5.0), qty_expr(1.0, "m")])),
        Err(ValueError::DimensionMismatch)
    );
    assert_eq!(
        eval_top(call("polar", vec![complex_expr(1.0, 1.0), num(0.0)])),
        Err(ValueError::TypeMismatch {
            expected: "a real number",
            found: ValueKind::Number,
        })
    );
    assert_eq!(
        eval_top(call("polar", vec![num(5.0), complex_expr(0.0, 1.0)])),
        Err(ValueError::TypeMismatch {
            expected: "a real number",
            found: ValueKind::Number,
        })
    );
    assert_eq!(
        eval_top(call("polar", vec![affine_expr(20.0, "°C"), num(0.0)])),
        Err(ValueError::InvalidTemperatureOperation)
    );
    assert_eq!(
        eval_top(call("polar", vec![num(5.0)])),
        Err(ValueError::WrongArity {
            name: "polar".into(),
            expected: "2",
            got: 1,
        })
    );

    // re, im, conj, conjugate on real, complex, quantities, and affine temperature points.
    let zq = binary(BinOp::Mul, complex_expr(3.0, -4.0), ident("cm"));
    assert_qty_real_close(
        &eval_top(call("re", vec![zq.clone()])).unwrap(),
        0.03,
        Dimension::LENGTH,
        Some("cm"),
        "re((3-4i) cm)",
    );
    assert_qty_real_close(
        &eval_top(call("im", vec![zq.clone()])).unwrap(),
        -0.04,
        Dimension::LENGTH,
        Some("cm"),
        "im((3-4i) cm)",
    );
    assert_eq!(eval_top(call("im", vec![num(7.0)])).unwrap(), real(0.0));
    let conj_zq = eval_top(call("conj", vec![zq.clone()])).unwrap();
    let conjugate_zq = eval_top(call("conjugate", vec![zq])).unwrap();
    assert_eq!(conj_zq, conjugate_zq);
    let Value::Quantity(cq) = conj_zq else {
        panic!("expected quantity");
    };
    assert_eq!(cq.display.as_deref(), Some("cm"));
    assert_f64_close(cq.value.re(), 0.03, TOL, "conj re");
    assert_f64_close(cq.value.im(), 0.04, TOL, "conj im");

    assert_qty_real_close(
        &eval_top(call("re", vec![affine_expr(20.0, "°C")])).unwrap(),
        293.15,
        Dimension::TEMPERATURE,
        Some("°C"),
        "re(20 °C)",
    );
    assert_qty_real_close(
        &eval_top(call("conj", vec![affine_expr(20.0, "°C")])).unwrap(),
        293.15,
        Dimension::TEMPERATURE,
        Some("°C"),
        "conj(20 °C)",
    );
    assert_eq!(
        eval_top(call("im", vec![affine_expr(20.0, "°C")])),
        Err(ValueError::InvalidTemperatureOperation)
    );

    // arg on complex numbers in all four quadrants, ±i, and complex quantities.
    assert_real_close(
        &eval_top(call("arg", vec![ident("i")])).unwrap(),
        FRAC_PI_2,
        "arg(i)",
    );
    assert_real_close(
        &eval_top(call("arg", vec![Expr::Neg(Box::new(ident("i")))])).unwrap(),
        -FRAC_PI_2,
        "arg(-i)",
    );
    assert_real_close(
        &eval_top(call("arg", vec![complex_expr(1.0, 1.0)])).unwrap(),
        FRAC_PI_4,
        "arg(1+i)",
    );
    assert_real_close(
        &eval_top(call("arg", vec![complex_expr(-1.0, 1.0)])).unwrap(),
        3.0 * FRAC_PI_4,
        "arg(-1+i)",
    );
    assert_real_close(
        &eval_top(call("arg", vec![complex_expr(-1.0, -1.0)])).unwrap(),
        -3.0 * FRAC_PI_4,
        "arg(-1-i)",
    );
    assert_real_close(
        &eval_top(call("arg", vec![complex_expr(1.0, -1.0)])).unwrap(),
        -FRAC_PI_4,
        "arg(1-i)",
    );
    assert_real_close(
        &eval_top(call(
            "arg",
            vec![binary(BinOp::Mul, complex_expr(1.0, 1.0), ident("Ω"))],
        ))
        .unwrap(),
        FRAC_PI_4,
        "arg((1+i) Ω)",
    );
    assert_eq!(
        eval_top(call("arg", vec![Expr::Bool(false)])),
        Err(ValueError::TypeMismatch {
            expected: "a number or quantity",
            found: ValueKind::Bool,
        })
    );
    assert_eq!(
        eval_top(call("arg", vec![])),
        Err(ValueError::WrongArity {
            name: "arg".into(),
            expected: "1",
            got: 0,
        })
    );
}

/// Regression coverage for RFC 0001 §3 & `core-value-eval.md`: principal branch
/// requires `arg(z) ∈ (-π, π]` with cut on negative real axis, so
/// `arg(1) == 0`, `arg(-1) == π`, `arg(5 m) == 0`, and `arg(-5 m) == π`.
#[test]
fn builtin_arg_real_axis_principal_branch_bug_reproducer() {
    assert_real_close(
        &eval_top(call("arg", vec![num(1.0)])).unwrap(),
        0.0,
        "arg(1)",
    );
    assert_real_close(
        &eval_top(call("arg", vec![num(-1.0)])).unwrap(),
        PI,
        "arg(-1)",
    );
    assert_real_close(
        &eval_top(call("arg", vec![qty_expr(5.0, "m")])).unwrap(),
        0.0,
        "arg(5 m)",
    );
    assert_real_close(
        &eval_top(call("arg", vec![qty_expr(-5.0, "m")])).unwrap(),
        PI,
        "arg(-5 m)",
    );
}

#[test]
fn builtin_to_unit_linear_affine_complex_and_errors() {
    // Linear -> linear.
    assert_qty_real_close(
        &eval_top(call(
            "to_unit",
            vec![qty_expr(1.5, "m"), Expr::String("cm".into())],
        ))
        .unwrap(),
        1.5,
        Dimension::LENGTH,
        Some("cm"),
        "to_unit(1.5 m, cm)",
    );

    // Complex linear -> linear.
    let c_converted = eval_top(call(
        "to_unit",
        vec![
            binary(BinOp::Mul, complex_expr(3.0, 4.0), ident("m")),
            Expr::String("cm".into()),
        ],
    ))
    .unwrap();
    let Value::Quantity(cq) = c_converted else {
        panic!("expected quantity");
    };
    assert_eq!(cq.display.as_deref(), Some("cm"));
    assert_eq!(cq.value, Number::complex(3.0, 4.0).unwrap());

    // Affine -> affine and affine -> linear (clears point status).
    let to_f = eval_top(call(
        "to_unit",
        vec![affine_expr(20.0, "°C"), Expr::String("°F".into())],
    ))
    .unwrap();
    assert_qty_real_close(
        &to_f,
        293.15,
        Dimension::TEMPERATURE,
        Some("°F"),
        "to_unit(20 °C, °F)",
    );
    assert!(matches!(&to_f, Value::Quantity(q) if q.is_point()));

    let to_k = eval_top(call(
        "to_unit",
        vec![affine_expr(20.0, "°C"), Expr::String("K".into())],
    ))
    .unwrap();
    assert_qty_real_close(
        &to_k,
        293.15,
        Dimension::TEMPERATURE,
        Some("K"),
        "to_unit(20 °C, K)",
    );
    assert!(matches!(&to_k, Value::Quantity(q) if !q.is_point()));

    // Linear -> affine below absolute zero is rejected; 0 K succeeds.
    assert_qty_real_close(
        &eval_top(call(
            "to_unit",
            vec![qty_expr(0.0, "K"), Expr::String("°C".into())],
        ))
        .unwrap(),
        0.0,
        Dimension::TEMPERATURE,
        Some("°C"),
        "to_unit(0 K, °C)",
    );
    assert_eq!(
        eval_top(call(
            "to_unit",
            vec![qty_expr(-0.01, "K"), Expr::String("°C".into())]
        )),
        Err(ValueError::TemperatureBelowAbsoluteZero)
    );

    // Dimensionless number -> dimensionless unit succeeds; dimensionful target fails.
    assert_eq!(
        eval_top(call("to_unit", vec![num(1.0), Expr::String("rad".into())])).unwrap(),
        real(1.0)
    );
    assert_eq!(
        eval_top(call("to_unit", vec![num(1.0), Expr::String("m".into())])),
        Err(ValueError::DimensionMismatch)
    );

    // Complex temperature -> affine target fails with TypeMismatch.
    assert_eq!(
        eval_top(call(
            "to_unit",
            vec![
                binary(BinOp::Mul, complex_expr(300.0, 1.0), ident("K")),
                Expr::String("°C".into())
            ]
        )),
        Err(ValueError::TypeMismatch {
            expected: "a real quantity",
            found: ValueKind::Quantity,
        })
    );

    // Unknown unit, mismatched dimension, non-string unit, non-numeric value, wrong arity.
    assert_eq!(
        eval_top(call(
            "to_unit",
            vec![qty_expr(1.0, "m"), Expr::String("nope_unit".into())]
        )),
        Err(ValueError::Unit(UnitError::UnknownUnit("nope_unit".into())))
    );
    assert_eq!(
        eval_top(call(
            "to_unit",
            vec![qty_expr(1.0, "m"), Expr::String("s".into())]
        )),
        Err(ValueError::DimensionMismatch)
    );
    assert_eq!(
        eval_top(call("to_unit", vec![qty_expr(1.0, "m"), num(1.0)])),
        Err(ValueError::TypeMismatch {
            expected: "a string",
            found: ValueKind::Number,
        })
    );
    assert_eq!(
        eval_top(call(
            "to_unit",
            vec![Expr::Bool(true), Expr::String("m".into())]
        )),
        Err(ValueError::TypeMismatch {
            expected: "a number or quantity",
            found: ValueKind::Bool,
        })
    );
    assert_eq!(
        eval_top(call("to_unit", vec![qty_expr(1.0, "m")])),
        Err(ValueError::WrongArity {
            name: "to_unit".into(),
            expected: "2",
            got: 1,
        })
    );
}

#[test]
fn builtins_sentinel_propagation_error_beats_undefined() {
    let mut env = Environment::new();
    let err = Value::Error(Box::new(ValueError::NonFiniteResult));
    env.define("err_v", err.clone());
    env.define("undef_v", Value::Undefined);

    // Unary builtins propagate Error and Undefined.
    for name in [
        "sin",
        "sqrt",
        "abs",
        "sign",
        "floor",
        "re",
        "im",
        "arg",
        "conj",
        "rows",
        "cols",
        "length",
        "transpose",
        "values",
        "sum",
        "product",
    ] {
        assert_eq!(
            env.eval(&call(name, vec![ident("err_v")])).unwrap(),
            err,
            "{name}(err)"
        );
        assert_eq!(
            env.eval(&call(name, vec![ident("undef_v")])).unwrap(),
            Value::Undefined,
            "{name}(undef)"
        );
    }

    // Multi-arg builtins propagate Error before Undefined in either argument position.
    for name in [
        "atan2", "mod", "polar", "to_unit", "min", "max", "dot", "cross",
    ] {
        assert_eq!(
            env.eval(&call(name, vec![ident("undef_v"), ident("err_v")]))
                .unwrap(),
            err,
            "{name}(undef, err)"
        );
        assert_eq!(
            env.eval(&call(name, vec![ident("err_v"), ident("undef_v")]))
                .unwrap(),
            err,
            "{name}(err, undef)"
        );
        assert_eq!(
            env.eval(&call(name, vec![ident("undef_v"), num(1.0)]))
                .unwrap(),
            Value::Undefined,
            "{name}(undef, 1)"
        );
    }
}

// ============================================================================
// 6. Affine temperature operations through AST evaluation
// ============================================================================

#[test]
fn affine_temperature_literals_and_invalid_ast_construction() {
    // All four affine symbols resolve to canonical SI K with is_point() == true.
    for (val, unit, expected_k) in [
        (0.0, "°C", 273.15),
        (100.0, "degC", 373.15),
        (32.0, "°F", 273.15),
        (212.0, "degF", 373.15),
        (-273.15, "°C", 0.0),
    ] {
        let out = eval_top(affine_expr(val, unit)).unwrap();
        assert_qty_real_close(
            &out,
            expected_k,
            Dimension::TEMPERATURE,
            Some(unit),
            &format!("{val} {unit}"),
        );
        assert!(matches!(&out, Value::Quantity(q) if q.is_point()));
    }

    // Below absolute zero is rejected.
    assert_eq!(
        eval_top(affine_expr(-273.16, "°C")),
        Err(ValueError::TemperatureBelowAbsoluteZero)
    );
    assert_eq!(
        eval_top(affine_expr(-460.0, "°F")),
        Err(ValueError::TemperatureBelowAbsoluteZero)
    );

    // Invalid manually constructed AffineQuantity AST nodes.
    assert_eq!(
        eval_top(affine_expr(20.0, "unknown_temp")),
        Err(ValueError::Unit(UnitError::UnknownUnit(
            "unknown_temp".into()
        )))
    );
    assert!(matches!(
        eval_top(affine_expr(20.0, "K")),
        Err(ValueError::InvalidArgument(_))
    ));
    assert!(matches!(
        eval_top(affine_expr(20.0, "m")),
        Err(ValueError::InvalidArgument(_))
    ));
    assert_eq!(
        eval_top(affine_expr(f64::NAN, "°C")),
        Err(ValueError::NonFiniteResult)
    );
    assert_eq!(
        eval_top(affine_expr(f64::INFINITY, "°C")),
        Err(ValueError::NonFiniteResult)
    );
}

#[test]
fn affine_temperature_arithmetic_display_preservation_and_clearing() {
    // point + interval and interval + point preserve point display.
    let p_plus_i = eval_top(binary(
        BinOp::Add,
        affine_expr(20.0, "°C"),
        qty_expr(10.0, "K"),
    ))
    .unwrap();
    assert_qty_real_close(
        &p_plus_i,
        303.15,
        Dimension::TEMPERATURE,
        Some("°C"),
        "20 °C + 10 K",
    );
    assert!(matches!(&p_plus_i, Value::Quantity(q) if q.is_point()));

    let i_plus_p = eval_top(binary(
        BinOp::Add,
        qty_expr(5.0, "K"),
        affine_expr(68.0, "°F"),
    ))
    .unwrap();
    assert_qty_real_close(
        &i_plus_p,
        298.15,
        Dimension::TEMPERATURE,
        Some("°F"),
        "5 K + 68 °F",
    );
    assert!(matches!(&i_plus_p, Value::Quantity(q) if q.is_point()));

    // point - interval preserves display; crossing below 0 K fails.
    let p_minus_i = eval_top(binary(
        BinOp::Sub,
        affine_expr(20.0, "°C"),
        qty_expr(5.0, "K"),
    ))
    .unwrap();
    assert_qty_real_close(
        &p_minus_i,
        288.15,
        Dimension::TEMPERATURE,
        Some("°C"),
        "20 °C - 5 K",
    );
    assert_eq!(
        eval_top(binary(
            BinOp::Sub,
            affine_expr(20.0, "°C"),
            qty_expr(300.0, "K"),
        )),
        Err(ValueError::TemperatureBelowAbsoluteZero)
    );
    assert_eq!(
        eval_top(binary(
            BinOp::Add,
            affine_expr(20.0, "°C"),
            qty_expr(-300.0, "K"),
        )),
        Err(ValueError::TemperatureBelowAbsoluteZero)
    );

    // point - point clears display and returns linear K interval (even across °C and °F).
    let cross_diff = eval_top(binary(
        BinOp::Sub,
        affine_expr(100.0, "°C"),
        affine_expr(32.0, "°F"),
    ))
    .unwrap();
    assert_qty_real_close(
        &cross_diff,
        100.0,
        Dimension::TEMPERATURE,
        None,
        "100 °C - 32 °F",
    );
    assert!(matches!(&cross_diff, Value::Quantity(q) if !q.is_point()));

    // Forbidden point operations return InvalidTemperatureOperation.
    let c20 = affine_expr(20.0, "°C");
    let forbidden = [
        binary(BinOp::Add, c20.clone(), affine_expr(10.0, "°C")),
        binary(BinOp::Sub, qty_expr(10.0, "K"), c20.clone()),
        binary(BinOp::Mul, c20.clone(), num(2.0)),
        binary(BinOp::Mul, num(2.0), c20.clone()),
        binary(BinOp::Div, c20.clone(), num(2.0)),
        binary(BinOp::Div, num(2.0), c20.clone()),
        binary(BinOp::Pow, c20.clone(), num(2.0)),
        binary(BinOp::Pow, num(2.0), c20.clone()),
        Expr::Neg(Box::new(c20)),
    ];
    for expr in forbidden {
        assert_eq!(
            eval_top(expr.clone()),
            Err(ValueError::InvalidTemperatureOperation),
            "expected InvalidTemperatureOperation for {expr:?}"
        );
    }
}

// ============================================================================
// 7. Indexing, ranges, and array/range builtins through AST/Environment
// ============================================================================

#[test]
fn indexing_negative_indices_all_axes_and_sentinel_propagation() {
    let mut env = Environment::new();
    define(&mut env, "v", Expr::Vector(vec![num(10.0), num(20.0)])).unwrap();
    define(&mut env, "empty_v", Expr::Vector(vec![])).unwrap();
    define(
        &mut env,
        "m",
        Expr::Matrix {
            rows: 2,
            cols: 3,
            data: (1..=6).map(|k| num(k as f64)).collect(),
        },
    )
    .unwrap();
    define(
        &mut env,
        "r",
        range_expr(num(0.0), Some(num(2.0)), num(6.0)),
    )
    .unwrap();
    let err = Value::Error(Box::new(ValueError::DivisionByZero));
    env.define("err_v", err.clone());
    env.define("undef_v", Value::Undefined);

    // -0.0 index canonicalises to 0 and succeeds.
    assert_eq!(
        env.eval(&index_expr(ident("v"), vec![num(-0.0)])).unwrap(),
        real(10.0)
    );

    // Negative indices on vector, matrix row, matrix column, and range report usize::MAX
    // and Display mentions "negative index".
    let neg_cases = [
        (index_expr(ident("v"), vec![num(-1.0)]), "index", 2usize),
        (
            index_expr(ident("m"), vec![num(-1.0), num(0.0)]),
            "row",
            2usize,
        ),
        (
            index_expr(ident("m"), vec![num(0.0), num(-2.0)]),
            "column",
            3usize,
        ),
        (index_expr(ident("r"), vec![num(-1.0)]), "index", 4usize),
    ];
    for (expr, axis, len) in neg_cases {
        let error = env.eval(&expr).unwrap_err();
        assert_eq!(
            error,
            ValueError::IndexOutOfBounds {
                axis,
                index: usize::MAX,
                len,
            }
        );
        assert!(
            error.to_string().contains("negative index"),
            "display should mention negative index: {error}"
        );
    }

    // Empty vector out-of-bounds and wrong index counts (0 indices, 3 indices).
    assert_eq!(
        env.eval(&index_expr(ident("empty_v"), vec![num(0.0)])),
        Err(ValueError::IndexOutOfBounds {
            axis: "index",
            index: 0,
            len: 0,
        })
    );
    assert!(matches!(
        env.eval(&index_expr(ident("v"), vec![])),
        Err(ValueError::InvalidArgument(_))
    ));
    assert!(matches!(
        env.eval(&index_expr(ident("m"), vec![num(0.0), num(0.0), num(0.0)])),
        Err(ValueError::InvalidArgument(_))
    ));
    assert!(matches!(
        env.eval(&index_expr(ident("r"), vec![])),
        Err(ValueError::InvalidArgument(_))
    ));

    // Sentinel propagation in target and indices (Error wins over Undefined).
    assert_eq!(
        env.eval(&index_expr(ident("undef_v"), vec![num(0.0)]))
            .unwrap(),
        Value::Undefined
    );
    assert_eq!(
        env.eval(&index_expr(ident("v"), vec![ident("err_v")]))
            .unwrap(),
        err
    );
    assert_eq!(
        env.eval(&index_expr(
            ident("m"),
            vec![ident("undef_v"), ident("err_v")]
        ))
        .unwrap(),
        err
    );
}

#[test]
fn ranges_default_vs_explicit_step_units_display_and_direction() {
    let mut env = Environment::new();
    let err = Value::Error(Box::new(ValueError::DivisionByZero));
    env.define("err_v", err.clone());
    env.define("undef_v", Value::Undefined);

    // Default step follows Mathcad's RngVal.mkRange2 sign: descending endpoints step -1.
    let descending = env.eval(&range_expr(num(5.0), None, num(0.0))).unwrap();
    let Value::Range(descending_range) = descending else {
        panic!("expected range");
    };
    assert_eq!(descending_range.len(), 6);
    assert_eq!(descending_range.element(1).unwrap(), real(4.0));
    assert_eq!(descending_range.element(5).unwrap(), real(0.0));

    // start == end with non-zero positive or negative step yields 1 element; step == 0 fails.
    for next in [None, Some(num(7.0)), Some(num(3.0))] {
        let r = env.eval(&range_expr(num(5.0), next, num(5.0))).unwrap();
        let Value::Range(rv) = r else {
            panic!("expected range");
        };
        assert_eq!(rv.len(), 1);
        assert_eq!(rv.element(0).unwrap(), real(5.0));
    }
    assert!(matches!(
        env.eval(&range_expr(num(5.0), Some(num(5.0)), num(5.0))),
        Err(ValueError::InvalidRange(_))
    ));

    // Non-dividing explicit step stops before overshooting end.
    assert_eq!(
        env.eval(&call(
            "values",
            vec![range_expr(num(0.0), Some(num(3.0)), num(10.0))]
        ))
        .unwrap(),
        Value::vector(vec![real(0.0), real(3.0), real(6.0), real(9.0)]).unwrap()
    );
    assert_eq!(
        env.eval(&call(
            "values",
            vec![range_expr(num(10.0), Some(num(7.0)), num(0.0))]
        ))
        .unwrap(),
        Value::vector(vec![real(10.0), real(7.0), real(4.0), real(1.0)]).unwrap()
    );

    // Unitful range without an explicit step is rejected (Mathcad reference
    // range_operators help), whether or not a display unit is present.
    assert!(matches!(
        env.eval(&range_expr(qty_expr(0.0, "km"), None, qty_expr(3.0, "km"))),
        Err(ValueError::InvalidRange(_))
    ));
    let km_range = env
        .eval(&range_expr(
            qty_expr(0.0, "km"),
            Some(qty_expr(1.0, "km")),
            qty_expr(3.0, "km"),
        ))
        .unwrap();
    let Value::Range(kr) = &km_range else {
        panic!("expected range");
    };
    assert_eq!(kr.len(), 4);
    assert_f64_close(kr.step, 1000.0, TOL, "1 km explicit step");
    assert_eq!(kr.display.as_deref(), Some("km"));
    assert_qty_real_close(
        &kr.element(2).unwrap(),
        2000.0,
        Dimension::LENGTH,
        Some("km"),
        "km range element 2",
    );

    // Unitful range WITHOUT display likewise requires an explicit step.
    let area_0 = binary(BinOp::Mul, qty_expr(0.0, "m"), qty_expr(1.0, "s"));
    let area_1 = binary(BinOp::Mul, qty_expr(1.0, "m"), qty_expr(1.0, "s"));
    let area_3 = binary(BinOp::Mul, qty_expr(3.0, "m"), qty_expr(1.0, "s"));
    assert!(matches!(
        env.eval(&range_expr(area_0.clone(), None, area_3.clone())),
        Err(ValueError::InvalidRange(_))
    ));
    let si_range = env.eval(&range_expr(area_0, Some(area_1), area_3)).unwrap();
    let Value::Range(sr) = &si_range else {
        panic!("expected range");
    };
    assert_eq!(sr.len(), 4);
    assert_f64_close(sr.step, 1.0, TOL, "SI explicit step");
    assert_eq!(sr.display, None);

    // Linear Kelvin range needs an explicit step; affine °C in any endpoint is rejected.
    assert!(matches!(
        env.eval(&range_expr(
            qty_expr(273.15, "K"),
            None,
            qty_expr(275.15, "K")
        )),
        Err(ValueError::InvalidRange(_))
    ));
    let k_range = env
        .eval(&range_expr(
            qty_expr(273.15, "K"),
            Some(qty_expr(274.15, "K")),
            qty_expr(275.15, "K"),
        ))
        .unwrap();
    assert_eq!(
        env.eval(&call(
            "length",
            vec![range_expr(
                qty_expr(273.15, "K"),
                Some(qty_expr(274.15, "K")),
                qty_expr(275.15, "K")
            )]
        ))
        .unwrap(),
        real(3.0)
    );
    assert!(matches!(k_range, Value::Range(_)));
    assert_eq!(
        env.eval(&range_expr(
            qty_expr(273.15, "K"),
            Some(affine_expr(1.0, "°C")),
            qty_expr(300.0, "K")
        )),
        Err(ValueError::InvalidTemperatureOperation)
    );
    assert_eq!(
        env.eval(&range_expr(
            qty_expr(273.15, "K"),
            None,
            affine_expr(20.0, "°C")
        )),
        Err(ValueError::InvalidTemperatureOperation)
    );

    // Complex and mixed-dimension rejection across all endpoint slots.
    assert!(matches!(
        env.eval(&range_expr(num(0.0), Some(ident("i")), num(5.0))),
        Err(ValueError::TypeMismatch {
            expected: "a real number",
            found: ValueKind::Number,
        })
    ));
    assert!(matches!(
        env.eval(&range_expr(
            binary(BinOp::Mul, complex_expr(1.0, 1.0), ident("m")),
            None,
            qty_expr(5.0, "m")
        )),
        Err(ValueError::TypeMismatch {
            expected: "a real quantity",
            found: ValueKind::Quantity,
        })
    ));
    assert_eq!(
        env.eval(&range_expr(qty_expr(0.0, "m"), None, qty_expr(5.0, "s"))),
        Err(ValueError::DimensionMismatch)
    );

    // Sentinels in range endpoints propagate Error-before-Undefined.
    assert_eq!(
        env.eval(&range_expr(ident("undef_v"), None, ident("err_v")))
            .unwrap(),
        err
    );
    assert_eq!(
        env.eval(&range_expr(num(0.0), Some(ident("undef_v")), num(5.0)))
            .unwrap(),
        Value::Undefined
    );
}

#[test]
fn ranges_cap_exact_boundary_and_huge_denominators_via_ast() {
    let env = Environment::new();

    // Ascending exact boundary through Expr::Range: MAX_RANGE_LEN elements allowed, +1 rejected.
    let max_asc = range_expr(num(0.0), None, num((MAX_RANGE_LEN - 1) as f64));
    let val = env.eval(&max_asc).unwrap();
    let Value::Range(r) = &val else {
        panic!("expected range");
    };
    assert_eq!(r.len(), MAX_RANGE_LEN);
    assert_eq!(
        env.eval(&call("length", vec![max_asc.clone()])).unwrap(),
        real(MAX_RANGE_LEN as f64)
    );
    assert_eq!(
        env.eval(&index_expr(max_asc.clone(), vec![num(0.0)]))
            .unwrap(),
        real(0.0)
    );
    assert_eq!(
        env.eval(&index_expr(max_asc, vec![num((MAX_RANGE_LEN - 1) as f64)]))
            .unwrap(),
        real((MAX_RANGE_LEN - 1) as f64)
    );
    assert_eq!(
        env.eval(&range_expr(num(0.0), None, num(MAX_RANGE_LEN as f64))),
        Err(ValueError::RangeTooLong {
            limit: MAX_RANGE_LEN,
        })
    );

    // Descending exact boundary through Expr::Range.
    let max_desc = range_expr(
        num((MAX_RANGE_LEN - 1) as f64),
        Some(num((MAX_RANGE_LEN - 2) as f64)),
        num(0.0),
    );
    assert_eq!(
        env.eval(&call("length", vec![max_desc.clone()])).unwrap(),
        real(MAX_RANGE_LEN as f64)
    );
    assert_eq!(
        env.eval(&index_expr(max_desc, vec![num((MAX_RANGE_LEN - 1) as f64)]))
            .unwrap(),
        real(0.0)
    );
    assert_eq!(
        env.eval(&range_expr(
            num(MAX_RANGE_LEN as f64),
            Some(num((MAX_RANGE_LEN - 1) as f64)),
            num(0.0),
        )),
        Err(ValueError::RangeTooLong {
            limit: MAX_RANGE_LEN,
        })
    );

    // Huge denominators / tiny steps / overflowing spans never panic or overflow.
    assert_eq!(
        env.eval(&range_expr(num(0.0), Some(num(1e-300)), num(1.0))),
        Err(ValueError::RangeTooLong {
            limit: MAX_RANGE_LEN,
        })
    );
    assert_eq!(
        env.eval(&range_expr(num(0.0), Some(num(1e-200)), num(1e200))),
        Err(ValueError::NonFiniteResult)
    );
    assert_eq!(
        env.eval(&range_expr(num(-1e308), None, num(1e308))),
        Err(ValueError::NonFiniteResult)
    );
    assert_eq!(
        env.eval(&range_expr(
            num(0.0),
            Some(num(f64::MIN_POSITIVE)),
            num(1.0)
        )),
        Err(ValueError::RangeTooLong {
            limit: MAX_RANGE_LEN,
        })
    );
    assert_eq!(
        env.eval(&range_expr(
            num(0.0),
            Some(num(f64::from_bits(1))),
            num(1.0)
        )),
        Err(ValueError::NonFiniteResult)
    );
    assert_eq!(
        env.eval(&range_expr(num(f64::NAN), None, num(1.0))),
        Err(ValueError::NonFiniteResult)
    );
}

#[test]
fn array_and_range_builtins_gaps_units_complex_and_overflow() {
    let env = Environment::new();

    // transpose(transpose(A)) == A on rectangular complex/unitful matrix.
    let rect = Expr::Matrix {
        rows: 2,
        cols: 3,
        data: vec![
            complex_expr(1.0, 1.0),
            qty_expr(2.0, "m"),
            num(3.0),
            num(4.0),
            qty_expr(5.0, "s"),
            complex_expr(0.0, -2.0),
        ],
    };
    let original = env.eval(&rect).unwrap();
    let double_t = env
        .eval(&call(
            "transpose",
            vec![call("transpose", vec![rect.clone()])],
        ))
        .unwrap();
    assert_eq!(double_t, original);
    assert_eq!(
        env.eval(&call("rows", vec![call("transpose", vec![rect.clone()])]))
            .unwrap(),
        real(3.0)
    );
    assert_eq!(
        env.eval(&call("cols", vec![call("transpose", vec![rect.clone()])]))
            .unwrap(),
        real(2.0)
    );
    assert_eq!(
        env.eval(&call("length", vec![rect])),
        Err(ValueError::TypeMismatch {
            expected: "a vector or range",
            found: ValueKind::Matrix,
        })
    );
    assert_eq!(
        env.eval(&call("length", vec![Expr::Vector(vec![])]))
            .unwrap(),
        real(0.0)
    );

    // dot on empty vectors, complex vectors, and incompatible units.
    assert_eq!(
        env.eval(&call(
            "dot",
            vec![Expr::Vector(vec![]), Expr::Vector(vec![])]
        ))
        .unwrap(),
        real(0.0)
    );
    assert_eq!(
        env.eval(&call(
            "dot",
            vec![
                Expr::Vector(vec![complex_expr(1.0, 2.0), num(3.0)]),
                Expr::Vector(vec![complex_expr(4.0, -1.0), num(2.0)]),
            ]
        ))
        .unwrap(),
        cplx(8.0, 9.0)
    );
    assert_eq!(
        env.eval(&call(
            "dot",
            vec![
                Expr::Vector(vec![qty_expr(1.0, "m"), qty_expr(2.0, "s")]),
                Expr::Vector(vec![qty_expr(1.0, "m"), qty_expr(2.0, "s")]),
            ]
        )),
        Err(ValueError::DimensionMismatch)
    );
    assert_eq!(
        env.eval(&call("dot", vec![Expr::Vector(vec![num(1.0)])])),
        Err(ValueError::WrongArity {
            name: "dot".into(),
            expected: "2",
            got: 1,
        })
    );

    // cross anti-commutativity, self-cross == zero, complex 3D, arity.
    let u = Expr::Vector(vec![num(2.0), num(-3.0), num(5.0)]);
    let v = Expr::Vector(vec![num(7.0), num(1.0), num(-4.0)]);
    let uv = env
        .eval(&call("cross", vec![u.clone(), v.clone()]))
        .unwrap();
    let vu = env.eval(&call("cross", vec![v, u.clone()])).unwrap();
    assert_eq!(uv, vu.checked_neg().unwrap());
    assert_eq!(
        env.eval(&call("cross", vec![u.clone(), u])).unwrap(),
        Value::vector(vec![real(0.0), real(0.0), real(0.0)]).unwrap()
    );
    assert_eq!(
        env.eval(&call("cross", vec![Expr::Vector(vec![num(1.0)])])),
        Err(ValueError::WrongArity {
            name: "cross".into(),
            expected: "2",
            got: 1,
        })
    );

    // values rejects non-range and wrong arity.
    assert_eq!(
        env.eval(&call("values", vec![Expr::Vector(vec![num(1.0)])])),
        Err(ValueError::TypeMismatch {
            expected: "a range",
            found: ValueKind::Vector,
        })
    );
    assert_eq!(
        env.eval(&call("values", vec![])),
        Err(ValueError::WrongArity {
            name: "values".into(),
            expected: "1",
            got: 0,
        })
    );

    // sum and product on unitful vectors/ranges, complex vectors, and dimension overflow.
    assert_qty_real_close(
        &env.eval(&call(
            "sum",
            vec![Expr::Vector(vec![qty_expr(1.0, "m"), qty_expr(25.0, "cm")])],
        ))
        .unwrap(),
        1.25,
        Dimension::LENGTH,
        Some("m"),
        "sum([1 m, 25 cm])",
    );
    assert_qty_real_close(
        &env.eval(&call(
            "product",
            vec![range_expr(
                qty_expr(1.0, "m"),
                Some(qty_expr(2.0, "m")),
                qty_expr(3.0, "m"),
            )],
        ))
        .unwrap(),
        6.0,
        Dimension([3, 0, 0, 0, 0, 0, 0]),
        None,
        "product(1 m, 2 m..3 m)",
    );
    assert_eq!(
        env.eval(&call(
            "sum",
            vec![Expr::Vector(vec![
                complex_expr(1.0, 2.0),
                complex_expr(3.0, -5.0)
            ])]
        ))
        .unwrap(),
        cplx(4.0, -3.0)
    );
    assert_eq!(
        env.eval(&call(
            "product",
            vec![range_expr(
                qty_expr(1.0, "m"),
                Some(qty_expr(2.0, "m")),
                qty_expr(200.0, "m")
            )]
        )),
        Err(ValueError::DimensionOverflow)
    );
    assert_eq!(
        env.eval(&call("product", vec![])),
        Err(ValueError::WrongArity {
            name: "product".into(),
            expected: "1",
            got: 0,
        })
    );
}

// ============================================================================
// 8. End-to-end parser-independent AST, determinism, and no-panic checks
// ============================================================================

fn run_end_to_end_script() -> Vec<Value> {
    let mut env = Environment::new();
    let mut outputs = Vec::new();

    // 1. Unitful constant + affine temperature conversion + closure capture.
    outputs.push(define(&mut env, "g", qty_expr(9.81, "m")).unwrap());
    outputs.push(
        define(
            &mut env,
            "t_room",
            call(
                "to_unit",
                vec![affine_expr(68.0, "°F"), Expr::String("°C".into())],
            ),
        )
        .unwrap(),
    );
    define_fn(
        &mut env,
        "scale_g",
        &["k"],
        binary(BinOp::Mul, ident("k"), ident("g")),
    )
    .unwrap();
    // Redefine g; scale_g keeps its captured 9.81 m.
    define(&mut env, "g", num(0.0)).unwrap();
    outputs.push(env.eval(&call("scale_g", vec![num(2.0)])).unwrap());

    // 2. Recursive sum of a range using lazy `if` and short-circuit `||`.
    define_fn(
        &mut env,
        "sum_up_to",
        &["r", "idx"],
        call(
            "if",
            vec![
                logical(
                    LogicalOp::Or,
                    compare(CompareOp::Lt, ident("idx"), num(0.0)),
                    compare(
                        CompareOp::Ge,
                        ident("idx"),
                        call("length", vec![ident("r")]),
                    ),
                ),
                num(0.0),
                binary(
                    BinOp::Add,
                    index_expr(ident("r"), vec![ident("idx")]),
                    call(
                        "sum_up_to",
                        vec![ident("r"), binary(BinOp::Sub, ident("idx"), num(1.0))],
                    ),
                ),
            ],
        ),
    )
    .unwrap();
    outputs.push(
        define(
            &mut env,
            "seq",
            range_expr(num(1.0), Some(num(3.0)), num(9.0)),
        )
        .unwrap(),
    );
    outputs.push(
        env.eval(&call("sum_up_to", vec![ident("seq"), num(4.0)]))
            .unwrap(),
    );

    // 3. Matrix transform + transpose + dot product.
    let mat = Expr::Matrix {
        rows: 2,
        cols: 2,
        data: vec![num(1.0), num(2.0), num(3.0), num(4.0)],
    };
    let vec_in = Expr::Vector(vec![num(5.0), num(6.0)]);
    let transformed = binary(BinOp::Mul, call("transpose", vec![mat]), vec_in);
    outputs.push(
        env.eval(&call("dot", vec![transformed.clone(), transformed]))
            .unwrap(),
    );

    // 4. Sentinel propagation inside a composite expression.
    let err = Value::Error(Box::new(ValueError::DimensionMismatch));
    env.define("cell_err", err);
    env.define("cell_undef", Value::Undefined);
    outputs.push(
        env.eval(&Expr::Matrix {
            rows: 1,
            cols: 2,
            data: vec![ident("cell_undef"), ident("cell_err")],
        })
        .unwrap(),
    );

    outputs
}

#[test]
fn end_to_end_parser_independent_ast_workflow() {
    let outputs = run_end_to_end_script();
    assert_qty_real_close(&outputs[0], 9.81, Dimension::LENGTH, Some("m"), "g");
    assert_qty_real_close(
        &outputs[1],
        293.15,
        Dimension::TEMPERATURE,
        Some("°C"),
        "t_room",
    );
    assert_qty_real_close(
        &outputs[2],
        19.62,
        Dimension::LENGTH,
        Some("m"),
        "scale_g(2)",
    );
    assert_eq!(outputs[4], real(25.0)); // 1 + 3 + 5 + 7 + 9
    // transpose([1,2;3,4]) * [5,6] = [23, 34]; dot = 23^2 + 34^2 = 1685.
    assert_eq!(outputs[5], real(1685.0));
    assert_eq!(
        outputs[6],
        Value::Error(Box::new(ValueError::DimensionMismatch))
    );
}

#[test]
fn deterministic_repeated_evaluation() {
    let baseline = run_end_to_end_script();
    for run in 0..5 {
        let current = run_end_to_end_script();
        assert_eq!(current, baseline, "run {run} diverged from baseline");
    }
}

#[test]
fn hostile_and_extreme_asts_never_panic() {
    let mut env = Environment::new();

    // Non-finite numbers and extreme exponents.
    for expr in [
        num(f64::NAN),
        num(f64::INFINITY),
        num(f64::NEG_INFINITY),
        binary(BinOp::Add, num(f64::MAX), num(f64::MAX)),
        binary(BinOp::Mul, num(f64::MAX), num(2.0)),
        binary(BinOp::Div, num(1.0), num(f64::MIN_POSITIVE)),
        binary(BinOp::Pow, num(2.0), num(1e300)),
        binary(BinOp::Pow, num(0.5), num(1e300)),
        binary(BinOp::Pow, num(-1.0), num(1e300)),
        Expr::Matrix {
            rows: 0,
            cols: 0,
            data: vec![],
        },
        Expr::Matrix {
            rows: usize::MAX,
            cols: usize::MAX,
            data: vec![],
        },
        Expr::Matrix {
            rows: 2,
            cols: 2,
            data: vec![num(1.0)],
        },
        binary(
            BinOp::Pow,
            Expr::Matrix {
                rows: 1,
                cols: 1,
                data: vec![num(1e200)],
            },
            num(2.0),
        ),
        binary(
            BinOp::Pow,
            Expr::Matrix {
                rows: 1,
                cols: 1,
                data: vec![num(2.0)],
            },
            num(1e20),
        ),
        index_expr(Expr::Vector(vec![num(1.0)]), vec![num(1e300)]),
        index_expr(Expr::Vector(vec![num(1.0)]), vec![num(f64::NAN)]),
        ident(""),
        ident("\0\n\r\t🦀"),
        call("", vec![]),
        call("\0\n🦀", vec![num(1.0)]),
    ] {
        let _ = env.eval(&expr);
    }

    // Manually corrupted public struct values injected via env.define never panic.
    let bad_matrix = Value::Matrix(Matrix {
        rows: 0,
        cols: 2,
        data: vec![],
    });
    let mismatched_matrix = Value::Matrix(Matrix {
        rows: 2,
        cols: 2,
        data: vec![real(1.0)],
    });
    let oversized_range = Value::Range(RangeValue {
        start: 0.0,
        step: 1.0,
        end: (MAX_RANGE_LEN + 50) as f64,
        dim: Dimension::DIMENSIONLESS,
        display: None,
    });
    let broken_complex = Value::Number(Number::Complex(Complex::new(f64::NAN, f64::INFINITY)));
    let bad_qty = Value::Quantity(QuantityValue {
        value: Number::Real(f64::NAN),
        dim: Dimension::LENGTH,
        display: Some("m".into()),
    });
    env.define("bad_m", bad_matrix);
    env.define("mis_m", mismatched_matrix);
    env.define("big_r", oversized_range);
    env.define("bad_c", broken_complex);
    env.define("bad_q", bad_qty);

    for expr in [
        call("rows", vec![ident("bad_m")]),
        call("cols", vec![ident("mis_m")]),
        call("transpose", vec![ident("mis_m")]),
        index_expr(ident("mis_m"), vec![num(1.0), num(1.0)]),
        binary(BinOp::Add, ident("mis_m"), ident("mis_m")),
        call("length", vec![ident("big_r")]),
        call("values", vec![ident("big_r")]),
        call("sum", vec![ident("big_r")]),
        call("product", vec![ident("big_r")]),
        call("sin", vec![ident("bad_c")]),
        call("abs", vec![ident("bad_q")]),
    ] {
        let _ = env.eval(&expr);
    }

    // Deeply nested AST expressions evaluate cleanly without panicking.
    std::thread::Builder::new()
        .stack_size(8 * 1024 * 1024)
        .spawn(|| {
            let env = Environment::new();
            let mut neg_chain = num(1.0);
            let mut not_chain = Expr::Bool(true);
            let mut add_chain = num(0.0);
            for _ in 0..200 {
                neg_chain = Expr::Neg(Box::new(neg_chain));
                not_chain = Expr::Not(Box::new(not_chain));
                add_chain = binary(BinOp::Add, add_chain, num(1.0));
            }
            assert_eq!(env.eval(&neg_chain).unwrap(), real(1.0));
            assert_eq!(env.eval(&not_chain).unwrap(), Value::Bool(true));
            assert_eq!(env.eval(&add_chain).unwrap(), real(200.0));
        })
        .unwrap()
        .join()
        .unwrap();
}
