//! Reference-accuracy tests for WP-27 standard-library part 2.

use std::f64::consts::PI;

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
fn vector(values: impl IntoIterator<Item = f64>) -> Expr {
    Expr::Vector(values.into_iter().map(num).collect())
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
fn vector_reals(value: &Value) -> Vec<f64> {
    let Value::Vector(items) = value else {
        panic!("expected vector, got {value:?}");
    };
    items.iter().map(real_value).collect()
}
fn vector_complex(value: &Value) -> Vec<(f64, f64)> {
    let Value::Vector(items) = value else {
        panic!("expected complex vector, got {value:?}");
    };
    items.iter().map(complex_value).collect()
}
fn assert_close(actual: f64, expected: f64, tol: f64, label: &str) {
    let scale = expected.abs().max(1.0);
    assert!(
        (actual - expected).abs() <= tol * scale,
        "{label}: got {actual:.17e}, expected {expected:.17e}, diff {:.3e}",
        (actual - expected).abs()
    );
}
fn assert_complex_close(actual: (f64, f64), expected: (f64, f64), tol: f64, label: &str) {
    assert!(
        (actual.0 - expected.0).abs() <= tol && (actual.1 - expected.1).abs() <= tol,
        "{label}: got ({}, {}), expected ({}, {})",
        actual.0,
        actual.1,
        expected.0,
        expected.1
    );
}

#[test]
fn descriptive_statistics_known_values() {
    assert_close(
        eval_real(call("mean", vec![num(1.0), num(2.0), num(3.0), num(4.0)])),
        2.5,
        1e-14,
        "mean",
    );
    assert_close(
        eval_real(call("mean", vec![vector([1.0, 2.0]), vector([3.0, 4.0])])),
        2.5,
        1e-14,
        "mean arrays",
    );
    assert_close(
        eval_real(call("gmean", vec![vector([1.0, 4.0, 16.0])])),
        4.0,
        1e-13,
        "gmean",
    );
    assert_close(
        eval_real(call("hmean", vec![vector([1.0, 4.0, 4.0])])),
        2.0,
        1e-13,
        "hmean",
    );
    assert_close(
        eval_real(call("median", vec![vector([1.0, 5.0, 3.0])])),
        3.0,
        1e-14,
        "median odd",
    );
    assert_close(
        eval_real(call("median", vec![vector([4.0, 1.0, 3.0, 2.0])])),
        2.5,
        1e-14,
        "median even",
    );
    assert_close(
        eval_real(call("mode", vec![vector([1.0, 2.0, 2.0, 3.0])])),
        2.0,
        1e-14,
        "mode",
    );
    // A single-element data set is its own mode.
    assert_close(
        eval_real(call("mode", vec![vector([7.0])])),
        7.0,
        1e-14,
        "mode single",
    );
    assert!(eval(call("mode", vec![vector([1.0, 2.0, 3.0])])).is_err());
    assert!(eval(call("mode", vec![vector([1.0, 1.0, 2.0, 2.0])])).is_err());

    let data = vector([1.0, 2.0, 3.0, 4.0]);
    assert_close(
        eval_real(call("var", vec![data.clone()])),
        1.25,
        1e-14,
        "var population",
    );
    assert_close(
        eval_real(call("Var", vec![data.clone()])),
        5.0 / 3.0,
        1e-14,
        "Var sample",
    );
    assert_close(
        eval_real(call("stdev", vec![data.clone()])),
        1.25_f64.sqrt(),
        1e-14,
        "stdev population",
    );
    assert_close(
        eval_real(call("Stdev", vec![data.clone()])),
        (5.0_f64 / 3.0).sqrt(),
        1e-14,
        "Stdev sample",
    );

    // Datasets with known sample skewness and excess kurtosis.
    let skew_data = vector([1.0, 2.0, 3.0, 4.0, 10.0]);
    let vals = [1.0, 2.0, 3.0, 4.0, 10.0];
    let n = vals.len() as f64;
    let mean = vals.iter().sum::<f64>() / n;
    let s2 = vals.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / (n - 1.0);
    let s = s2.sqrt();
    let expected_skew = n / ((n - 1.0) * (n - 2.0))
        * vals.iter().map(|x| (x - mean).powi(3)).sum::<f64>()
        / s.powi(3);
    let expected_kurt = n * (n + 1.0) / ((n - 1.0) * (n - 2.0) * (n - 3.0))
        * vals.iter().map(|x| (x - mean).powi(4)).sum::<f64>()
        / (s2 * s2)
        - 3.0 * (n - 1.0).powi(2) / ((n - 2.0) * (n - 3.0));
    assert_close(
        eval_real(call("skew", vec![skew_data.clone()])),
        expected_skew,
        1e-12,
        "skew",
    );
    assert_close(
        eval_real(call("kurt", vec![skew_data])),
        expected_kurt,
        1e-12,
        "kurt",
    );

    let a = vector([1.0, 2.0, 3.0, 4.0]);
    let b = vector([2.0, 4.0, 5.0, 9.0]);
    // cvar population covariance = 5.5/4? compute directly.
    let xs = [1.0, 2.0, 3.0, 4.0];
    let ys = [2.0, 4.0, 5.0, 9.0];
    let mx = xs.iter().sum::<f64>() / 4.0;
    let my = ys.iter().sum::<f64>() / 4.0;
    let cov = xs
        .iter()
        .zip(ys.iter())
        .map(|(x, y)| (x - mx) * (y - my))
        .sum::<f64>()
        / 4.0;
    let sx = (xs.iter().map(|x| (x - mx).powi(2)).sum::<f64>() / 4.0).sqrt();
    let sy = (ys.iter().map(|y| (y - my).powi(2)).sum::<f64>() / 4.0).sqrt();
    assert_close(
        eval_real(call("cvar", vec![a.clone(), b.clone()])),
        cov,
        1e-14,
        "cvar",
    );
    assert_close(
        eval_real(call("corr", vec![a, b])),
        cov / (sx * sy),
        1e-14,
        "corr",
    );

    // Linear regression standard error is zero for exact collinear data.
    let vx = vector([0.0, 1.0, 2.0, 3.0]);
    let vy = vector([1.0, 3.0, 5.0, 7.0]);
    assert_close(
        eval_real(call("stderr", vec![vx, vy])),
        0.0,
        1e-13,
        "stderr exact line",
    );

    // Mathcad percentile example: X = 0..10, percentile(X, 0.90) = 9.8.
    let x = vector((0..=10).map(|i| i as f64));
    assert_close(
        eval_real(call("percentile", vec![x.clone(), num(0.9)])),
        9.8,
        1e-13,
        "percentile 0.90",
    );
    assert_close(
        eval_real(call("percentile", vec![x.clone(), num(0.5)])),
        5.0,
        1e-13,
        "percentile 0.5",
    );
    assert_close(
        eval_real(call("quantile", vec![x.clone(), num(0.25)])),
        2.0,
        1e-13,
        "quantile 0.25",
    );
    // Mathcad quartiles example after the mean-section data adjustment.
    let data5 = vector([79.0, 85.0, 55.2, 86.0, 81.0]);
    assert_close(
        eval_real(call("percentile", vec![data5.clone(), num(0.25)])),
        67.1,
        1e-12,
        "quartile1",
    );
    assert_close(
        eval_real(call("percentile", vec![data5.clone(), num(0.75)])),
        85.5,
        1e-12,
        "quartile3",
    );

    let counts = vector_reals(
        &eval(call(
            "hist",
            vec![num(4.0), vector([0.0, 1.0, 2.0, 3.0, 4.0])],
        ))
        .unwrap(),
    );
    assert_eq!(counts, vec![1.0, 1.0, 1.0, 2.0]);
    let counts_edges = vector_reals(
        &eval(call(
            "hist",
            vec![vector([0.0, 2.0, 4.0]), vector([0.5, 1.5, 2.0, 3.9])],
        ))
        .unwrap(),
    );
    assert_eq!(counts_edges, vec![2.0, 2.0]);
    let histogram = eval(call("histogram", vec![num(2.0), vector([0.0, 1.0, 2.0])])).unwrap();
    let Value::Matrix(matrix) = histogram else {
        panic!("expected matrix");
    };
    assert_eq!((matrix.rows, matrix.cols), (2, 2));
    assert_close(real_value(&matrix.data[0]), 0.5, 1e-14, "midpoint 0");
    assert_close(real_value(&matrix.data[2]), 1.5, 1e-14, "midpoint 1");

    assert_close(
        eval_real(call("combin", vec![num(5.0), num(2.0)])),
        10.0,
        1e-14,
        "combin",
    );
    assert_close(
        eval_real(call("permut", vec![num(5.0), num(2.0)])),
        20.0,
        1e-14,
        "permut",
    );
}

#[test]
fn probability_continuous_roundtrips_and_values() {
    assert_close(
        eval_real(call("dnorm", vec![num(0.0), num(0.0), num(1.0)])),
        1.0 / (2.0 * PI).sqrt(),
        1e-14,
        "dnorm(0)",
    );
    assert_close(
        eval_real(call("pnorm", vec![num(0.0), num(0.0), num(1.0)])),
        0.5,
        1e-14,
        "pnorm(0)",
    );
    assert_close(
        eval_real(call("pnorm", vec![num(1.96), num(0.0), num(1.0)])),
        0.975_002_104_851_780_1,
        1e-12,
        "pnorm(1.96)",
    );
    assert_close(
        eval_real(call("qnorm", vec![num(0.975), num(0.0), num(1.0)])),
        1.959_963_984_540_054,
        1e-11,
        "qnorm(0.975)",
    );
    // Round-trips for every continuous distribution.
    for (u, p_name, q_name, params) in [
        (0.2, "pnorm", "qnorm", vec![0.0, 2.0]),
        (0.7, "pnorm", "qnorm", vec![3.0, 0.5]),
        (0.3, "punif", "qunif", vec![-1.0, 3.0]),
        (0.6, "pexp", "qexp", vec![1.5]),
        (0.4, "pgamma", "qgamma", vec![2.5]),
        (0.8, "pgamma", "qgamma", vec![0.7]),
        (0.35, "pbeta", "qbeta", vec![2.0, 3.0]),
        (0.65, "pchisq", "qchisq", vec![4.0]),
        (0.45, "pt", "qt", vec![7.0]),
        (0.55, "pF", "qF", vec![3.0, 6.0]),
        (0.3, "pweibull", "qweibull", vec![1.8]),
        (0.6, "plnorm", "qlnorm", vec![0.5, 0.8]),
        (0.25, "pcauchy", "qcauchy", vec![1.0, 2.0]),
        (0.75, "plogis", "qlogis", vec![-1.0, 0.5]),
    ] {
        let mut q_args = vec![num(u)];
        q_args.extend(params.iter().map(|p| num(*p)));
        let q = eval_real(call(q_name, q_args));
        let mut p_args = vec![num(q)];
        p_args.extend(params.iter().map(|p| num(*p)));
        let p = eval_real(call(p_name, p_args));
        assert_close(p, u, 1e-11, &format!("{p_name}({q_name}({u}))"));
    }
    // Known densities/CDFs.
    assert_close(
        eval_real(call("dexp", vec![num(0.0), num(2.0)])),
        2.0,
        1e-14,
        "dexp(0,2)",
    );
    assert_close(
        eval_real(call("dgamma", vec![num(2.0), num(3.0)])),
        2.0_f64.powi(2) * (-2.0_f64).exp() / 2.0,
        1e-14,
        "dgamma(2,3)",
    );
    assert_close(
        eval_real(call("dbeta", vec![num(0.5), num(2.0), num(2.0)])),
        1.5,
        1e-13,
        "dbeta(0.5,2,2)",
    );
    assert_close(
        eval_real(call("dchisq", vec![num(2.0), num(4.0)])),
        0.5 * (-1.0_f64).exp(),
        1e-13,
        "dchisq(2,4)",
    );
    assert_close(
        eval_real(call("dt", vec![num(0.0), num(5.0)])),
        gamma_ratio_t(5.0),
        1e-12,
        "dt(0,5)",
    );
    assert_close(
        eval_real(call("dF", vec![num(1.0), num(2.0), num(2.0)])),
        0.25,
        1e-12,
        "dF(1,2,2)",
    );
    assert_close(
        eval_real(call("dweibull", vec![num(1.0), num(2.0)])),
        2.0 * (-1.0_f64).exp(),
        1e-13,
        "dweibull",
    );
    assert_close(
        eval_real(call("dlnorm", vec![num(1.0), num(0.0), num(1.0)])),
        1.0 / (2.0 * PI).sqrt(),
        1e-13,
        "dlnorm",
    );
    assert_close(
        eval_real(call("dcauchy", vec![num(0.0), num(0.0), num(1.0)])),
        1.0 / PI,
        1e-14,
        "dcauchy",
    );
    assert_close(
        eval_real(call("dlogis", vec![num(0.0), num(0.0), num(1.0)])),
        0.25,
        1e-14,
        "dlogis",
    );
    assert_close(
        eval_real(call("cnorm", vec![num(0.0)])),
        0.5,
        1e-14,
        "cnorm",
    );
}

fn gamma_ratio_t(df: f64) -> f64 {
    // Γ((df+1)/2)/(sqrt(df*pi) Γ(df/2))
    let num = gamma_lanczos((df + 1.0) / 2.0);
    let den = gamma_lanczos(df / 2.0) * (df * PI).sqrt();
    num / den
}
fn gamma_lanczos(x: f64) -> f64 {
    // Simple Lanczos for test reference values only.
    const C: [f64; 9] = [
        0.999_999_999_999_809_9,
        676.520_368_121_885_1,
        -1_259.139_216_722_402_8,
        771.323_428_777_653_1,
        -176.615_029_162_140_6,
        12.507_343_278_686_905,
        -0.138_571_095_265_720_12,
        9.984_369_578_019_572e-6,
        1.505_632_735_149_311_6e-7,
    ];
    let shifted = x - 1.0;
    let mut sum = C[0];
    for (i, c) in C.iter().enumerate().skip(1) {
        sum += c / (shifted + i as f64);
    }
    let t = shifted + 7.5;
    (2.0 * PI).sqrt() * t.powf(shifted + 0.5) * (-t).exp() * sum
}

#[test]
fn probability_discrete_roundtrips_and_seeded_samplers() {
    let cases: Vec<(&str, &str, Vec<f64>, f64)> = vec![
        ("dbinom", "qbinom", vec![10.0, 0.3], 0.4),
        ("dpois", "qpois", vec![4.0], 0.5),
        ("dgeom", "qgeom", vec![0.25], 0.6),
        ("dhypergeom", "qhypergeom", vec![10.0, 10.0, 5.0], 0.5),
        ("dnbinom", "qnbinom", vec![4.0, 0.4], 0.5),
    ];
    for (_d, q_name, params, u) in cases {
        let mut q_args = vec![num(u)];
        q_args.extend(params.iter().map(|p| num(*p)));
        let q = eval_real(call(q_name, q_args));
        let p_name = match _d {
            "dbinom" => "pbinom",
            "dpois" => "ppois",
            "dgeom" => "pgeom",
            "dhypergeom" => "phypergeom",
            "dnbinom" => "pnbinom",
            _ => unreachable!(),
        };
        let mut p_args = vec![num(q)];
        p_args.extend(params.iter().map(|p| num(*p)));
        assert!(eval(call(p_name, p_args)).is_ok());
    }
    assert_close(
        eval_real(call("dbinom", vec![num(2.0), num(5.0), num(0.5)])),
        10.0 / 32.0,
        1e-13,
        "dbinom",
    );
    assert_close(
        eval_real(call("pbinom", vec![num(2.0), num(5.0), num(0.5)])),
        0.5,
        1e-13,
        "pbinom symmetry",
    );
    assert_close(
        eval_real(call("dpois", vec![num(2.0), num(3.0)])),
        4.5 * (-3.0_f64).exp(),
        1e-13,
        "dpois",
    );
    assert_close(
        eval_real(call("dgeom", vec![num(2.0), num(0.25)])),
        0.25 * 0.75,
        1e-14,
        "dgeom",
    );
    assert_close(
        eval_real(call(
            "dhypergeom",
            vec![num(1.0), num(5.0), num(5.0), num(2.0)],
        )),
        (5.0 * 5.0) / 45.0,
        1e-13,
        "dhypergeom",
    );
    assert_close(
        eval_real(call("dnbinom", vec![num(2.0), num(3.0), num(0.5)])),
        6.0 * 0.5_f64.powi(3) * 0.5_f64.powi(2),
        1e-13,
        "dnbinom",
    );

    // Deterministic seeding and sampling round-trip.
    let env = Environment::new();
    let _ = env.eval(&call("Seed", vec![num(12345.0)])).unwrap();
    let first = vector_reals(
        &env.eval(&call("rnorm", vec![num(500.0), num(0.0), num(1.0)]))
            .unwrap(),
    );
    let _ = env.eval(&call("Seed", vec![num(12345.0)])).unwrap();
    let second = vector_reals(
        &env.eval(&call("rnorm", vec![num(500.0), num(0.0), num(1.0)]))
            .unwrap(),
    );
    assert_eq!(first.len(), 500);
    assert_eq!(first, second);
    let mean = first.iter().sum::<f64>() / first.len() as f64;
    let variance = first.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / (first.len() - 1) as f64;
    assert_close(mean, 0.0, 0.25, "rnorm sample mean");
    assert!(
        (variance - 1.0).abs() < 0.3,
        "rnorm sample variance {variance}"
    );

    // Seeded sampler families all return requested lengths.
    for (name, args, len) in [
        ("runif", vec![num(8.0), num(-2.0), num(2.0)], 8),
        ("rexp", vec![num(8.0), num(2.0)], 8),
        ("rgamma", vec![num(8.0), num(2.0)], 8),
        ("rbeta", vec![num(8.0), num(2.0), num(3.0)], 8),
        ("rchisq", vec![num(8.0), num(4.0)], 8),
        ("rt", vec![num(8.0), num(5.0)], 8),
        ("rF", vec![num(8.0), num(3.0), num(5.0)], 8),
        ("rweibull", vec![num(8.0), num(1.5)], 8),
        ("rlnorm", vec![num(8.0), num(0.0), num(1.0)], 8),
        ("rcauchy", vec![num(8.0), num(0.0), num(1.0)], 8),
        ("rlogis", vec![num(8.0), num(0.0), num(1.0)], 8),
        ("rbinom", vec![num(8.0), num(10.0), num(0.4)], 8),
        ("rpois", vec![num(8.0), num(3.0)], 8),
        ("rgeom", vec![num(8.0), num(0.4)], 8),
        (
            "rhypergeom",
            vec![num(8.0), num(5.0), num(5.0), num(3.0)],
            8,
        ),
        ("rnbinom", vec![num(8.0), num(4.0), num(0.4)], 8),
    ] {
        let result = eval(call(name, args)).unwrap();
        assert_eq!(vector_reals(&result).len(), len, "{name} length");
    }

    // rnd(x) and Seed return previous seed.
    let rng_env = Environment::new();
    let s0 = real_value(&rng_env.eval(&call("Seed", vec![num(999.0)])).unwrap());
    let s1 = real_value(&rng_env.eval(&call("Seed", vec![num(777.0)])).unwrap());
    assert_eq!(s1, 999.0);
    assert!(s0 > 0.0);
    let u = real_value(&rng_env.eval(&call("rnd", vec![num(5.0)])).unwrap());
    assert!((0.0..=5.0).contains(&u), "rnd out of range: {u}");
    let _ = rng_env.eval(&call("Seed", vec![num(777.0)])).unwrap();
    let r1 = vector_reals(
        &rng_env
            .eval(&call("runif", vec![num(5.0), num(0.0), num(1.0)]))
            .unwrap(),
    );
    let _ = rng_env.eval(&call("Seed", vec![num(777.0)])).unwrap();
    let r2 = vector_reals(
        &rng_env
            .eval(&call("runif", vec![num(5.0), num(0.0), num(1.0)]))
            .unwrap(),
    );
    assert_eq!(r1, r2);
}

#[test]
fn interpolation_splines_and_regression() {
    // Linear interpolation + extrapolation.
    let vx = vector([0.0, 1.0, 2.0]);
    let vy = vector([0.0, 2.0, 4.0]);
    assert_close(
        eval_real(call("linterp", vec![vx.clone(), vy.clone(), num(1.5)])),
        3.0,
        1e-14,
        "linterp inside",
    );
    assert_close(
        eval_real(call("linterp", vec![vx.clone(), vy.clone(), num(-1.0)])),
        -2.0,
        1e-14,
        "linterp extrapolate low",
    );

    // Cubic spline recovers a cubic polynomial exactly; pspline recovers quadratic.
    let xs = [-2.0, -1.0, 0.0, 1.0, 2.0, 3.0];
    let cubic = |x: f64| 1.0 - 2.0 * x + 0.5 * x * x + 0.25 * x * x * x;
    let vx_c = vector(xs);
    let vy_c = vector(xs.iter().map(|x| cubic(*x)));
    let cs = eval(call("cspline", vec![vx_c.clone(), vy_c.clone()])).unwrap();
    // Evaluate using environment variables for the descriptor.
    let mut env = Environment::new();
    env.exec(&Statement::Define {
        name: "vx".into(),
        expr: vx_c.clone(),
    })
    .unwrap();
    env.exec(&Statement::Define {
        name: "vy".into(),
        expr: vy_c.clone(),
    })
    .unwrap();
    env.exec(&Statement::Define {
        name: "cs".into(),
        expr: call("cspline", vec![ident("vx"), ident("vy")]),
    })
    .unwrap();
    for x in [-1.5, -0.25, 0.7, 2.5] {
        let value = real_value(
            &env.eval(&call(
                "interp",
                vec![ident("cs"), ident("vx"), ident("vy"), num(x)],
            ))
            .unwrap(),
        );
        assert_close(value, cubic(x), 1e-9, "cspline cubic recovery");
    }
    // Mathcad spline descriptor layout: [0, 3, endpoint-kind, second derivatives...].
    let cs_desc = vector_reals(&cs);
    assert_eq!(cs_desc.len(), xs.len() + 3);
    assert_eq!(&cs_desc[..3], &[0.0, 3.0, 2.0]);

    let xs_q = [-2.0, -1.0, 0.0, 1.0, 2.0, 3.0];
    let quad = |x: f64| 3.0 + 2.0 * x - x * x;
    let vx_q = vector(xs_q);
    let vy_q = vector(xs_q.iter().map(|x| quad(*x)));
    for spline in ["pspline", "lspline"] {
        env.exec(&Statement::Define {
            name: "vxq".into(),
            expr: vx_q.clone(),
        })
        .unwrap();
        env.exec(&Statement::Define {
            name: "vyq".into(),
            expr: vy_q.clone(),
        })
        .unwrap();
        env.exec(&Statement::Define {
            name: "sp".into(),
            expr: call(spline, vec![ident("vxq"), ident("vyq")]),
        })
        .unwrap();
        let sp_desc = vector_reals(&env.eval(&ident("sp")).unwrap());
        assert_eq!(sp_desc.len(), xs_q.len() + 3);
        let expected_kind = if spline == "pspline" { 1.0 } else { 0.0 };
        assert_eq!(&sp_desc[..3], &[0.0, 3.0, expected_kind]);
        if spline == "pspline" {
            for x in [-1.5, -0.3, 0.6, 2.4] {
                let value = real_value(
                    &env.eval(&call(
                        "interp",
                        vec![ident("sp"), ident("vxq"), ident("vyq"), num(x)],
                    ))
                    .unwrap(),
                );
                assert_close(value, quad(x), 1e-9, "pspline quadratic recovery");
            }
        } else {
            // Natural spline still interpolates the data points exactly.
            for (x, y) in xs_q.iter().zip(xs_q.iter().map(|x| quad(*x))) {
                let value = real_value(
                    &env.eval(&call(
                        "interp",
                        vec![ident("sp"), ident("vxq"), ident("vyq"), num(*x)],
                    ))
                    .unwrap(),
                );
                assert_close(value, y, 1e-10, "lspline knot interpolation");
            }
        }
    }

    // B-spline with knots covering the data, quadratic interpolation.
    let xs_b = [0.0, 1.0, 2.0, 3.0];
    let quad = |x: f64| 2.0 + x + 0.5 * x * x;
    let vx_b = vector(xs_b);
    let vy_b = vector(xs_b.iter().map(|x| quad(*x)));
    let p = 2.0;
    let knots = vector([0.0, 1.5, 3.0]); // len = N - p + 1 = 3
    env.exec(&Statement::Define {
        name: "vxb".into(),
        expr: vx_b.clone(),
    })
    .unwrap();
    env.exec(&Statement::Define {
        name: "vyb".into(),
        expr: vy_b.clone(),
    })
    .unwrap();
    env.exec(&Statement::Define {
        name: "bs".into(),
        expr: call("bspline", vec![ident("vxb"), ident("vyb"), knots, num(p)]),
    })
    .unwrap();
    let bs_desc = vector_reals(&env.eval(&ident("bs")).unwrap());
    assert_eq!(bs_desc[0], 4.0);
    assert_eq!(bs_desc[1], 2.0);
    for x in [0.0, 0.5, 1.0, 2.2, 2.9, 3.0] {
        let value = real_value(
            &env.eval(&call(
                "interp",
                vec![ident("bs"), ident("vxb"), ident("vyb"), num(x)],
            ))
            .unwrap(),
        );
        assert_close(value, quad(x), 1e-8, "bspline quadratic recovery");
    }

    // line / slope / intercept.
    let vx_l = vector([0.0, 1.0, 2.0, 3.0]);
    let vy_l = vector([2.0, 5.0, 8.0, 11.0]);
    let line = vector_reals(&eval(call("line", vec![vx_l.clone(), vy_l.clone()])).unwrap());
    assert_eq!(line.len(), 2);
    assert_close(line[0], 2.0, 1e-12, "line intercept");
    assert_close(line[1], 3.0, 1e-12, "line slope");
    assert_close(
        eval_real(call("slope", vec![vx_l.clone(), vy_l.clone()])),
        3.0,
        1e-12,
        "slope",
    );
    assert_close(
        eval_real(call("intercept", vec![vx_l, vy_l])),
        2.0,
        1e-12,
        "intercept",
    );

    // Polynomial regression exact recovery through interp.
    let xs_r = [0.0, 1.0, 2.0, 3.0, 4.0, 5.0];
    let poly = |x: f64| 1.0 + 2.0 * x - 3.0 * x * x + 0.5 * x * x * x;
    env.exec(&Statement::Define {
        name: "vxr".into(),
        expr: vector(xs_r),
    })
    .unwrap();
    env.exec(&Statement::Define {
        name: "vyr".into(),
        expr: vector(xs_r.iter().map(|x| poly(*x))),
    })
    .unwrap();
    env.exec(&Statement::Define {
        name: "vsr".into(),
        expr: call("regress", vec![ident("vxr"), ident("vyr"), num(3.0)]),
    })
    .unwrap();
    let coeffs = vector_reals(&env.eval(&ident("vsr")).unwrap());
    // Mathcad regress descriptor: [3, 3, degree, c0, c1, ..., c_degree].
    assert_eq!(coeffs.len(), 7);
    assert_eq!(&coeffs[..3], &[3.0, 3.0, 3.0]);
    assert_close(coeffs[3], 1.0, 1e-9, "regress c0");
    assert_close(coeffs[4], 2.0, 1e-9, "regress c1");
    assert_close(coeffs[5], -3.0, 1e-9, "regress c2");
    assert_close(coeffs[6], 0.5, 1e-9, "regress c3");
    for x in [0.5, 1.5, 3.25, 4.75] {
        let value = real_value(
            &env.eval(&call(
                "interp",
                vec![ident("vsr"), ident("vxr"), ident("vyr"), num(x)],
            ))
            .unwrap(),
        );
        assert_close(value, poly(x), 1e-8, "regress interpolation");
    }

    // linfit on a vector-valued basis function.
    env.exec(&Statement::DefineFunction {
        name: "basis".into(),
        params: vec!["x".into()],
        body: Expr::Vector(vec![
            num(1.0),
            ident("x"),
            binary(BinOp::Pow, ident("x"), num(2.0)),
        ]),
    })
    .unwrap();
    env.exec(&Statement::Define {
        name: "vxl".into(),
        expr: vector([0.0, 1.0, 2.0, 3.0, 4.0]),
    })
    .unwrap();
    env.exec(&Statement::Define {
        name: "vyl".into(),
        expr: vector([1.0, 6.0, 17.0, 34.0, 57.0]),
    })
    .unwrap();
    let lin_coeffs = vector_reals(
        &env.eval(&call(
            "linfit",
            vec![ident("vxl"), ident("vyl"), ident("basis")],
        ))
        .unwrap(),
    );
    assert_eq!(lin_coeffs.len(), 3);
    assert_close(lin_coeffs[0], 1.0, 1e-8, "linfit c0");
    assert_close(lin_coeffs[1], 2.0, 1e-8, "linfit c1");
    assert_close(lin_coeffs[2], 3.0, 1e-8, "linfit c2");

    // genfit with individual parameter names: A*exp(c*x).
    env.exec(&Statement::DefineFunction {
        name: "model".into(),
        params: vec!["x".into(), "A".into(), "c".into()],
        body: binary(
            BinOp::Mul,
            ident("A"),
            call("exp", vec![binary(BinOp::Mul, ident("c"), ident("x"))]),
        ),
    })
    .unwrap();
    let xs_g = [0.0, 0.5, 1.0, 1.5, 2.0, 2.5, 3.0];
    env.exec(&Statement::Define {
        name: "vxg".into(),
        expr: vector(xs_g),
    })
    .unwrap();
    env.exec(&Statement::Define {
        name: "vyg".into(),
        expr: vector(xs_g.iter().map(|x| 2.0 * (0.5 * x).exp())),
    })
    .unwrap();
    let fitted = vector_reals(
        &env.eval(&call(
            "genfit",
            vec![
                ident("vxg"),
                ident("vyg"),
                vector([1.5, 0.3]),
                ident("model"),
            ],
        ))
        .unwrap(),
    );
    assert_close(fitted[0], 2.0, 1e-5, "genfit A");
    assert_close(fitted[1], 0.5, 1e-5, "genfit c");

    // genfit with a vector parameter argument.
    env.exec(&Statement::DefineFunction {
        name: "vmodel".into(),
        params: vec!["x".into(), "u".into()],
        body: binary(
            BinOp::Mul,
            Expr::Index {
                target: Box::new(ident("u")),
                indices: vec![num(0.0)],
            },
            call(
                "exp",
                vec![binary(
                    BinOp::Mul,
                    Expr::Index {
                        target: Box::new(ident("u")),
                        indices: vec![num(1.0)],
                    },
                    ident("x"),
                )],
            ),
        ),
    })
    .unwrap();
    let fitted_vec = vector_reals(
        &env.eval(&call(
            "genfit",
            vec![
                ident("vxg"),
                ident("vyg"),
                vector([1.5, 0.3]),
                ident("vmodel"),
            ],
        ))
        .unwrap(),
    );
    assert_close(fitted_vec[0], 2.0, 1e-5, "genfit vector A");
    assert_close(fitted_vec[1], 0.5, 1e-5, "genfit vector c");

    // expfit with automatic guess on shifted exponential data.
    let xs_default = [0.0_f64, 0.5, 1.0, 1.5, 2.0, 2.5, 3.0];
    let exp_default = vector_reals(
        &eval(call(
            "expfit",
            vec![
                vector(xs_default),
                vector(xs_default.iter().map(|x| 2.0 * (0.4 * x).exp() + 1.0)),
            ],
        ))
        .unwrap(),
    );
    assert_close(exp_default[0], 2.0, 1e-3, "expfit default A");
    assert_close(exp_default[1], 0.4, 1e-3, "expfit default b");
    assert_close(exp_default[2], 1.0, 1e-3, "expfit default C");

    // Specialized nonlinear fits with supplied/derived guesses.
    let xs_fit = [0.0_f64, 0.5, 1.0, 1.5, 2.0, 2.5, 3.0];
    let vx_f = vector(xs_fit);
    let vy_exp = vector(xs_fit.iter().map(|x| 2.0 * (0.4 * x).exp() + 1.0));
    let exp = vector_reals(
        &eval(call(
            "expfit",
            vec![vx_f.clone(), vy_exp, vector([1.5, 0.2, 0.5])],
        ))
        .unwrap(),
    );
    assert_close(exp[0], 2.0, 1e-4, "expfit A");
    assert_close(exp[1], 0.4, 1e-4, "expfit b");
    assert_close(exp[2], 1.0, 1e-4, "expfit C");

    let xpos_values = [0.5_f64, 1.0, 1.5, 2.0, 2.5, 3.0, 4.0];
    let xpos = vector(xpos_values);
    let ylog = vector(xpos_values.iter().map(|x| 2.0 * (x + 1.0).ln() + 3.0));
    let log = vector_reals(&eval(call("logfit", vec![xpos.clone(), ylog])).unwrap());
    assert_close(log[0], 2.0, 1e-4, "logfit a");
    assert_close(log[1], 1.0, 1e-4, "logfit b");
    assert_close(log[2], 3.0, 1e-4, "logfit c");

    let ypwr = vector(xpos_values.iter().map(|x| 2.0 * x.powf(1.5) + 1.0));
    let pwr = vector_reals(&eval(call("pwrfit", vec![xpos.clone(), ypwr])).unwrap());
    assert_close(pwr[0], 2.0, 1e-4, "pwrfit a");
    assert_close(pwr[1], 1.5, 1e-4, "pwrfit b");
    assert_close(pwr[2], 1.0, 1e-4, "pwrfit c");

    let xl_values = [0.0_f64, 0.5, 1.0, 1.5, 2.0, 2.5, 3.0, 3.5, 4.0];
    let xl = vector(xl_values);
    let yl = vector(
        xl_values
            .iter()
            .map(|x| 5.0 / (1.0 + 2.0 * (-1.2 * x).exp())),
    );
    let lgs = vector_reals(
        &eval(call(
            "lgsfit",
            vec![xl.clone(), yl, vector([4.0, 2.0, 1.0])],
        ))
        .unwrap(),
    );
    assert_close(lgs[0], 5.0, 1e-4, "lgsfit a");
    assert_close(lgs[1], 2.0, 1e-4, "lgsfit b");
    assert_close(lgs[2], 1.2, 1e-4, "lgsfit c");

    let xs_sin = [0.0_f64, 0.5, 1.0, 1.5, 2.0, 2.5, 3.0, 3.5];
    let ysin = vector(xs_sin.iter().map(|x| 2.0 * (x + 0.5).sin() + 1.0));
    let sinf = vector_reals(
        &eval(call(
            "sinfit",
            vec![vector(xs_sin), ysin, vector([2.0, 0.4, 1.0])],
        ))
        .unwrap(),
    );
    assert_close(sinf[0], 2.0, 1e-4, "sinfit a");
    assert_close(sinf[2], 1.0, 1e-4, "sinfit c");

    // Robust median-median line.
    let medfit = vector_reals(
        &eval(call(
            "medfit",
            vec![
                vector([0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0]),
                vector([1.0, 3.0, 5.0, 7.0, 9.0, 11.0, 13.0]),
            ],
        ))
        .unwrap(),
    );
    assert_close(medfit[0], 1.0, 1e-12, "medfit intercept");
    assert_close(medfit[1], 2.0, 1e-12, "medfit slope");

    // Smoothing functions on linear data preserve the line.
    let sx = vector([0.0, 1.0, 2.0, 3.0, 4.0]);
    let sy = vector([1.0, 3.0, 5.0, 7.0, 9.0]);
    let smooth =
        vector_reals(&eval(call("ksmooth", vec![sx.clone(), sy.clone(), num(0.8)])).unwrap());
    // The symmetric center is exact for a linear trend; boundaries have kernel bias.
    assert_close(smooth[2], 5.0, 1e-10, "ksmooth linear center");
    let sup = vector_reals(&eval(call("supsmooth", vec![sx.clone(), sy.clone()])).unwrap());
    for (value, expected) in sup.iter().zip([1.0, 3.0, 5.0, 7.0, 9.0]) {
        assert_close(*value, expected, 1e-9, "supsmooth linear");
    }
    let med = vector_reals(
        &eval(call(
            "medsmooth",
            vec![vector([1.0, 100.0, 1.0, 1.0, 1.0]), num(3.0)],
        ))
        .unwrap(),
    );
    // The window contracts at the ends; the two-element boundary window
    // averages its middle pair: median([1, 100]) = 50.5.
    assert_eq!(med, vec![50.5, 1.0, 1.0, 1.0, 1.0]);

    // Loess descriptor evaluated through interp on linear data.
    env.exec(&Statement::Define {
        name: "vxlo".into(),
        expr: sx,
    })
    .unwrap();
    env.exec(&Statement::Define {
        name: "vylo".into(),
        expr: vector([1.0, 3.0, 5.0, 7.0, 9.0]),
    })
    .unwrap();
    env.exec(&Statement::Define {
        name: "lo".into(),
        expr: call("loess", vec![ident("vxlo"), ident("vylo"), num(0.75)]),
    })
    .unwrap();
    for x in [0.5, 1.5, 2.5, 3.5] {
        let value = real_value(
            &env.eval(&call(
                "interp",
                vec![ident("lo"), ident("vxlo"), ident("vylo"), num(x)],
            ))
            .unwrap(),
        );
        assert_close(value, 2.0 * x + 1.0, 1e-8, "loess linear");
    }
}

#[test]
fn fourier_transforms_and_signal_processing() {
    // Mathcad cfft lowercase scaling/sign and cfft roundtrip for arbitrary lengths.
    let c = eval(call("cfft", vec![vector([1.0, 2.0, 3.0, 4.0])])).unwrap();
    let c_vals = vector_complex(&c);
    assert_eq!(c_vals.len(), 4);
    assert_complex_close(c_vals[0], (5.0, 0.0), 1e-12, "cfft bin0");
    assert_complex_close(c_vals[1], (-1.0, -1.0), 1e-12, "cfft bin1");
    assert_complex_close(c_vals[2], (-1.0, 0.0), 1e-12, "cfft bin2");
    assert_complex_close(c_vals[3], (-1.0, 1.0), 1e-12, "cfft bin3");

    let upper = vector_complex(&eval(call("CFFT", vec![vector([1.0, 2.0, 3.0, 4.0])])).unwrap());
    assert_complex_close(upper[0], (2.5, 0.0), 1e-12, "CFFT bin0");
    assert_complex_close(upper[1], (-0.5, 0.5), 1e-12, "CFFT bin1");
    assert_complex_close(upper[2], (-0.5, 0.0), 1e-12, "CFFT bin2");
    assert_complex_close(upper[3], (-0.5, -0.5), 1e-12, "CFFT bin3");

    for length in [4usize, 5, 6, 7, 8, 9, 10, 12, 13] {
        let values: Vec<f64> = (0..length)
            .map(|i| (i as f64 * 0.7).sin() + 0.2 * i as f64)
            .collect();
        let input = vector(values.clone());
        for (forward, inverse) in [("cfft", "icfft"), ("CFFT", "ICFFT")] {
            let back = vector_complex(
                &eval(call(inverse, vec![call(forward, vec![input.clone()])])).unwrap(),
            );
            assert_eq!(back.len(), length, "{forward} roundtrip length {length}");
            for (i, (re, im)) in back.iter().enumerate() {
                assert_close(
                    *re,
                    values[i],
                    1e-9,
                    &format!("{forward} roundtrip re {length}/{i}"),
                );
                assert!(
                    (*im).abs() < 1e-9,
                    "{forward} roundtrip im {length}/{i}: {im}"
                );
            }
        }
        // Parseval for lowercase cfft (unitary).
        let transformed = eval(call("cfft", vec![input.clone()])).unwrap();
        let energy_in: f64 = values.iter().map(|x| x * x).sum();
        let energy_out: f64 = vector_complex(&transformed)
            .iter()
            .map(|(re, im)| re * re + im * im)
            .sum();
        assert_close(
            energy_out,
            energy_in,
            1e-9,
            &format!("Parseval cfft {length}"),
        );
    }

    // Real fft/ifft half-spectrum convention and uppercase scaling.
    let half = vector_complex(&eval(call("fft", vec![vector([1.0, 2.0, 3.0, 4.0])])).unwrap());
    assert_eq!(half.len(), 3);
    assert_complex_close(half[0], (5.0, 0.0), 1e-12, "fft bin0");
    assert_complex_close(half[1], (-1.0, -1.0), 1e-12, "fft bin1");
    assert_complex_close(half[2], (-1.0, 0.0), 1e-12, "fft bin2");

    let half_upper =
        vector_complex(&eval(call("FFT", vec![vector([1.0, 2.0, 3.0, 4.0])])).unwrap());
    assert_eq!(half_upper.len(), 3);
    assert_complex_close(half_upper[0], (2.5, 0.0), 1e-12, "FFT bin0");
    assert_complex_close(half_upper[1], (-0.5, 0.5), 1e-12, "FFT bin1");
    assert_complex_close(half_upper[2], (-0.5, 0.0), 1e-12, "FFT bin2");

    for length in [4usize, 6, 8, 10, 16, 5, 7] {
        let values: Vec<f64> = (0..length)
            .map(|i| (i as f64 * 0.5).cos() + 0.1 * i as f64)
            .collect();
        let input = vector(values.clone());
        for (forward, inverse) in [("fft", "ifft"), ("FFT", "IFFT")] {
            let back = vector_reals(
                &eval(call(inverse, vec![call(forward, vec![input.clone()])])).unwrap(),
            );
            assert_eq!(back.len(), length, "{forward} roundtrip length {length}");
            for (i, value) in back.iter().enumerate() {
                assert_close(
                    *value,
                    values[i],
                    1e-9,
                    &format!("{forward} roundtrip {length}/{i}"),
                );
            }
        }
        // Parseval for half-spectrum when even.
        if length % 2 == 0 {
            let transformed = vector_complex(&eval(call("fft", vec![input.clone()])).unwrap());
            let energy_in: f64 = values.iter().map(|x| x * x).sum();
            let energy_out = transformed[0].0.powi(2)
                + 2.0
                    * transformed[1..length / 2]
                        .iter()
                        .map(|(re, im)| re * re + im * im)
                        .sum::<f64>()
                + transformed[length / 2].0.powi(2);
            assert_close(
                energy_out,
                energy_in,
                1e-9,
                &format!("Parseval fft {length}"),
            );
        }
    }

    // fftshift.
    let shifted =
        vector_reals(&eval(call("fftshift", vec![vector([1.0, 2.0, 3.0, 4.0, 5.0])])).unwrap());
    assert_eq!(shifted, vec![4.0, 5.0, 1.0, 2.0, 3.0]);
    let shifted4 =
        vector_reals(&eval(call("fftshift", vec![vector([1.0, 2.0, 3.0, 4.0])])).unwrap());
    // Mathcad shifts by floor((n - 1) / 2), so even lengths shift by one fewer.
    assert_eq!(shifted4, vec![4.0, 1.0, 2.0, 3.0]);

    // Windows exact symmetric formulas.
    let hanning = vector_reals(&eval(call("hanning", vec![num(4.0)])).unwrap());
    assert_close(hanning[0], 0.0, 1e-14, "hanning0");
    assert_close(hanning[1], 0.75, 1e-13, "hanning1");
    assert_close(hanning[2], 0.75, 1e-13, "hanning2");
    assert_close(hanning[3], 0.0, 1e-14, "hanning3");
    let hamming = vector_reals(&eval(call("hamming", vec![num(4.0)])).unwrap());
    assert_close(hamming[0], 0.08, 1e-13, "hamming0");
    assert_close(hamming[1], 0.77, 1e-13, "hamming1");
    let blackman = vector_reals(&eval(call("blackman", vec![num(4.0)])).unwrap());
    assert_close(
        blackman[1],
        0.42 - 0.5 * (-0.5) + 0.08 * (-0.5),
        1e-13,
        "blackman1",
    );
    let triangular = vector_reals(&eval(call("triangular", vec![num(5.0)])).unwrap());
    assert_eq!(triangular, vec![0.0, 0.5, 1.0, 0.5, 0.0]);
    let kaiser = vector_reals(&eval(call("kaiser", vec![num(5.0), num(7.0)])).unwrap());
    assert_close(kaiser[2], 1.0, 1e-13, "kaiser center");
    assert_close(kaiser[0], kaiser[4], 1e-13, "kaiser symmetry");
    let gauss = vector_reals(&eval(call("gaussian", vec![num(5.0), num(3.0)])).unwrap());
    assert_close(gauss[2], 1.0, 1e-13, "gaussian center");
    assert!(gauss[0] < gauss[1] && gauss[0] > 0.0);

    // Convolution and deconvolution.
    let conv = vector_reals(
        &eval(call(
            "convol",
            vec![vector([1.0, 2.0, 3.0]), vector([1.0, 1.0])],
        ))
        .unwrap(),
    );
    assert_eq!(conv, vec![1.0, 3.0, 5.0, 3.0]);
    let recovered = vector_reals(
        &eval(call(
            "deconvol",
            vec![vector([1.0, 4.0, 7.0, 6.0]), vector([1.0, 2.0, 3.0])],
        ))
        .unwrap(),
    );
    assert_close(recovered[0], 1.0, 1e-10, "deconvol 0");
    assert_close(recovered[1], 2.0, 1e-10, "deconvol 1");

    // Moving average is causal with contraction at the start.
    let ma =
        vector_reals(&eval(call("movavg", vec![vector([1.0, 2.0, 3.0, 4.0]), num(2.0)])).unwrap());
    assert_close(ma[0], 1.0, 1e-14, "movavg0");
    assert_close(ma[1], 1.5, 1e-14, "movavg1");
    assert_close(ma[2], 2.5, 1e-14, "movavg2");
    assert_close(ma[3], 3.5, 1e-14, "movavg3");

    // Detrending removes an exact linear trend.
    let detrended =
        vector_reals(&eval(call("detrend", vec![vector([1.0, 3.0, 5.0, 7.0, 9.0])])).unwrap());
    for value in detrended {
        assert_close(value, 0.0, 1e-12, "detrend linear");
    }

    // Hilbert transform of cosine is sine.
    let n = 16;
    let cos_signal: Vec<f64> = (0..n)
        .map(|i| (2.0 * PI * (i as f64) / n as f64).cos())
        .collect();
    let hilbert = vector_reals(&eval(call("hilbert", vec![vector(cos_signal)])).unwrap());
    for (i, value) in hilbert.iter().enumerate() {
        let expected = (2.0 * PI * (i as f64) / n as f64).sin();
        assert_close(*value, expected, 1e-9, &format!("hilbert {i}"));
    }

    // Welch power spectrum finds a 0.25 cycle/sample sine peak.
    let length = 64;
    let sine: Vec<f64> = (0..length)
        .map(|i| (2.0 * PI * 0.25 * i as f64).sin())
        .collect();
    let power = vector_reals(
        &eval(call(
            "pspectrum",
            vec![vector(sine.clone()), num(4.0), num(0.5), num(1.0)],
        ))
        .unwrap(),
    );
    assert!(!power.is_empty());
    // The DFT bins of a length-100-ish segment: peak near 0.25 * segment_len.
    let peak = power
        .iter()
        .enumerate()
        .max_by(|a, b| a.1.total_cmp(b.1))
        .map(|(i, _)| i)
        .unwrap();
    let peak_freq = peak as f64 / power.len() as f64;
    let folded = peak_freq.min(1.0 - peak_freq);
    assert!(
        (folded - 0.25).abs() <= 2.0 / power.len() as f64 + 1e-12,
        "pspectrum peak frequency {peak_freq}"
    );
    let coherence = vector_reals(
        &eval(call(
            "coherence",
            vec![
                vector(sine.clone()),
                vector(sine.clone()),
                num(4.0),
                num(0.5),
                num(1.0),
            ],
        ))
        .unwrap(),
    );
    for value in coherence {
        assert_close(value, 1.0, 1e-10, "coherence identical signals");
    }
    let snr = vector_reals(
        &eval(call(
            "snr",
            vec![
                vector(sine.clone()),
                vector(sine),
                num(4.0),
                num(0.5),
                num(1.0),
            ],
        ))
        .unwrap(),
    );
    assert!(snr.iter().all(|value| *value > 0.0));
}

#[test]
fn audited_part2_reference_edge_cases() {
    // linterp and ksmooth require ascending x values.
    assert!(
        eval(call(
            "linterp",
            vec![vector([0.0, 1.0, 0.5]), vector([0.0, 1.0, 2.0]), num(0.25),],
        ))
        .is_err()
    );
    assert!(
        eval(call(
            "ksmooth",
            vec![vector([2.0, 1.0, 0.0]), vector([0.0, 1.0, 2.0]), num(0.5),],
        ))
        .is_err()
    );

    // expfit rejects negative x values.
    assert!(
        eval(call(
            "expfit",
            vec![vector([-1.0, 0.0, 1.0]), vector([1.0, 2.0, 3.0])],
        ))
        .is_err()
    );

    // combin and permut raise a domain error when k > n, while k = 0 is one.
    assert!(eval(call("combin", vec![num(3.0), num(4.0)])).is_err());
    assert!(eval(call("permut", vec![num(3.0), num(4.0)])).is_err());
    assert_close(
        eval_real(call("combin", vec![num(3.0), num(0.0)])),
        1.0,
        1e-14,
        "combin k=0",
    );
    assert_close(
        eval_real(call("permut", vec![num(3.0), num(0.0)])),
        1.0,
        1e-14,
        "permut k=0",
    );

    // Univariate CDFs map over vectors, matrices, and ranges.
    let cnorm_scalar = |x: f64| eval_real(call("cnorm", vec![num(x)]));
    let cnorm_vector = vector_reals(&eval(call("cnorm", vec![vector([-1.0, 0.0, 1.0])])).unwrap());
    assert_eq!(cnorm_vector.len(), 3);
    for (i, x) in [-1.0, 0.0, 1.0].into_iter().enumerate() {
        assert_close(
            cnorm_vector[i],
            cnorm_scalar(x),
            1e-14,
            "cnorm vector mapping",
        );
    }
    let cnorm_matrix = eval(call(
        "cnorm",
        vec![Expr::Matrix {
            rows: 2,
            cols: 2,
            data: vec![num(-1.0), num(0.0), num(0.0), num(1.0)],
        }],
    ))
    .unwrap();
    let Value::Matrix(cnorm_matrix) = cnorm_matrix else {
        panic!("expected matrix from cnorm");
    };
    assert_eq!((cnorm_matrix.rows, cnorm_matrix.cols), (2, 2));
    assert_close(
        real_value(&cnorm_matrix.data[0]),
        cnorm_scalar(-1.0),
        1e-14,
        "cnorm matrix mapping",
    );
    assert_close(
        real_value(&cnorm_matrix.data[3]),
        cnorm_scalar(1.0),
        1e-14,
        "cnorm matrix mapping 3",
    );
    let cnorm_range = vector_reals(
        &eval(call(
            "cnorm",
            vec![Expr::Range {
                start: Box::new(num(0.0)),
                next: None,
                end: Box::new(num(1.0)),
            }],
        ))
        .unwrap(),
    );
    assert_eq!(cnorm_range.len(), 2);
    assert_close(cnorm_range[0], 0.5, 1e-14, "cnorm range 0");
    assert_close(cnorm_range[1], cnorm_scalar(1.0), 1e-14, "cnorm range 1");

    // rnd maps vectors and matrices element-wise and is seed-deterministic.
    let rng_env = Environment::new();
    let _ = rng_env.eval(&call("Seed", vec![num(424242.0)])).unwrap();
    let rnd_vector = vector_reals(
        &rng_env
            .eval(&call("rnd", vec![vector([1.0, 2.0, 0.0])]))
            .unwrap(),
    );
    assert_eq!(rnd_vector.len(), 3);
    assert!((0.0..=1.0).contains(&rnd_vector[0]));
    assert!((0.0..=2.0).contains(&rnd_vector[1]));
    assert_eq!(rnd_vector[2], 0.0);
    let _ = rng_env.eval(&call("Seed", vec![num(424242.0)])).unwrap();
    let rnd_vector_again = vector_reals(
        &rng_env
            .eval(&call("rnd", vec![vector([1.0, 2.0, 0.0])]))
            .unwrap(),
    );
    assert_eq!(rnd_vector, rnd_vector_again);
    let _ = rng_env.eval(&call("Seed", vec![num(555.0)])).unwrap();
    let rnd_matrix = rng_env
        .eval(&call(
            "rnd",
            vec![Expr::Matrix {
                rows: 2,
                cols: 2,
                data: vec![num(2.0), num(3.0), num(4.0), num(2.0)],
            }],
        ))
        .unwrap();
    let Value::Matrix(rnd_matrix) = rnd_matrix else {
        panic!("expected matrix from rnd");
    };
    assert_eq!((rnd_matrix.rows, rnd_matrix.cols), (2, 2));
    for (i, upper) in [2.0, 3.0, 4.0, 2.0].into_iter().enumerate() {
        let value = real_value(&rnd_matrix.data[i]);
        assert!((0.0..=upper).contains(&value), "rnd matrix {i}: {value}");
    }

    // Complex skewness and excess kurtosis follow Mathcad's formulas.
    let cnum =
        |re: f64, im: f64| binary(BinOp::Add, num(re), binary(BinOp::Mul, num(im), ident("i")));
    let real_skew = eval_real(call("skew", vec![vector([1.0, 2.0, 3.0, 4.0])]));
    let real_kurt = eval_real(call("kurt", vec![vector([1.0, 2.0, 3.0, 4.0])]));
    let shifted_complex = Expr::Vector(vec![
        cnum(1.0, 1.0),
        cnum(2.0, 1.0),
        cnum(3.0, 1.0),
        cnum(4.0, 1.0),
    ]);
    assert_close(
        eval_real(call("skew", vec![shifted_complex.clone()])),
        real_skew,
        1e-12,
        "complex skew translation invariant",
    );
    assert_close(
        eval_real(call("kurt", vec![shifted_complex])),
        real_kurt,
        1e-12,
        "complex kurt translation invariant",
    );
    let unit_circle = Expr::Vector(vec![
        cnum(1.0, 0.0),
        cnum(0.0, 1.0),
        cnum(-1.0, 0.0),
        cnum(0.0, -1.0),
    ]);
    assert_close(
        eval_real(call("skew", vec![unit_circle.clone()])),
        0.0,
        1e-12,
        "complex skew unit circle",
    );
    assert_close(
        eval_real(call("kurt", vec![unit_circle])),
        -6.0,
        1e-12,
        "complex kurt unit circle",
    );

    // Median smoothing validates odd window widths, contracts at the ends, and
    // clips rectangular matrix windows.
    assert!(
        eval(call(
            "medsmooth",
            vec![vector([1.0, 2.0, 3.0, 4.0]), num(4.0)],
        ))
        .is_err()
    );
    assert!(eval(call("medsmooth", vec![vector([1.0, 2.0, 3.0]), num(5.0)],)).is_err());
    let med_matrix = eval(call(
        "medsmooth",
        vec![
            Expr::Matrix {
                rows: 3,
                cols: 3,
                data: [1.0, 2.0, 3.0, 4.0, 100.0, 6.0, 7.0, 8.0, 9.0]
                    .into_iter()
                    .map(num)
                    .collect(),
            },
            num(3.0),
            num(3.0),
        ],
    ))
    .unwrap();
    let Value::Matrix(med_matrix) = med_matrix else {
        panic!("expected matrix from medsmooth");
    };
    let med_matrix_values: Vec<f64> = med_matrix.data.iter().map(real_value).collect();
    assert_eq!(
        med_matrix_values,
        vec![3.0, 3.5, 4.5, 5.5, 6.0, 7.0, 7.5, 7.5, 8.5]
    );
    let med_column = eval(call(
        "medsmooth",
        vec![
            Expr::Matrix {
                rows: 3,
                cols: 1,
                data: vec![num(1.0), num(100.0), num(1.0)],
            },
            num(3.0),
        ],
    ))
    .unwrap();
    let Value::Matrix(med_column) = med_column else {
        panic!("expected matrix from medsmooth column");
    };
    assert_eq!((med_column.rows, med_column.cols), (3, 1));
    let med_column_values: Vec<f64> = med_column.data.iter().map(real_value).collect();
    assert_eq!(med_column_values, vec![50.5, 1.0, 50.5]);

    // loess needs more than three observations and cannot extrapolate.
    assert!(
        eval(call(
            "loess",
            vec![vector([0.0, 1.0, 2.0]), vector([1.0, 3.0, 5.0]), num(0.75),],
        ))
        .is_err()
    );
    let mut loess_env = Environment::new();
    loess_env
        .exec(&Statement::Define {
            name: "vx".into(),
            expr: vector([0.0, 1.0, 2.0, 3.0]),
        })
        .unwrap();
    loess_env
        .exec(&Statement::Define {
            name: "vy".into(),
            expr: vector([1.0, 3.0, 5.0, 7.0]),
        })
        .unwrap();
    loess_env
        .exec(&Statement::Define {
            name: "lo".into(),
            expr: call("loess", vec![ident("vx"), ident("vy"), num(0.75)]),
        })
        .unwrap();
    let lo_desc = vector_reals(&loess_env.eval(&ident("lo")).unwrap());
    assert_eq!(lo_desc[0], 1.0);
    assert_eq!(lo_desc[1], 0.75);
    assert!(
        loess_env
            .eval(&call(
                "interp",
                vec![ident("lo"), ident("vx"), ident("vy"), num(-0.1)],
            ))
            .is_err()
    );
    assert!(
        loess_env
            .eval(&call(
                "interp",
                vec![ident("lo"), ident("vx"), ident("vy"), num(3.1)],
            ))
            .is_err()
    );
    assert_close(
        real_value(
            &loess_env
                .eval(&call(
                    "interp",
                    vec![ident("lo"), ident("vx"), ident("vy"), num(1.5)],
                ))
                .unwrap(),
        ),
        4.0,
        1e-9,
        "loess interior",
    );

    // regress rejects degree 0 and uses the Mathcad descriptor layout.
    let reg_env = Environment::new();
    assert!(
        reg_env
            .eval(&call(
                "regress",
                vec![vector([0.0, 1.0, 2.0]), vector([1.0, 3.0, 5.0]), num(0.0),],
            ))
            .is_err()
    );

    // stderr / std_err keep the dependent variable's dimension and display.
    let vx_err = vector([0.0, 1.0, 2.0, 3.0]);
    let vy_values = [1.0, 2.0, 4.0, 9.0];
    let dimensionless_stderr = eval_real(call("stderr", vec![vx_err.clone(), vector(vy_values)]));
    let vy_units = Expr::Vector(
        vy_values
            .iter()
            .map(|value| binary(BinOp::Mul, num(*value), ident("m")))
            .collect(),
    );
    for name in ["stderr", "std_err"] {
        let result = eval(call(name, vec![vx_err.clone(), vy_units.clone()])).unwrap();
        let Value::Quantity(quantity) = result else {
            panic!("expected quantity from {name}");
        };
        assert_eq!(quantity.dim, Dimension::LENGTH);
        assert_eq!(quantity.display.as_deref(), Some("m"));
        let Number::Real(value) = quantity.value else {
            panic!("expected real quantity from {name}");
        };
        assert_close(value, dimensionless_stderr, 1e-12, name);
    }
}

#[test]
fn function_registry_contains_all_wp27_functions() {
    let docs = all_function_docs();
    let required = [
        "mean",
        "median",
        "mode",
        "gmean",
        "hmean",
        "var",
        "Var",
        "stdev",
        "Stdev",
        "skew",
        "kurt",
        "corr",
        "cvar",
        "stderr",
        "std_err",
        "hist",
        "histogram",
        "percentile",
        "quantile",
        "combin",
        "permut",
        "dnorm",
        "pnorm",
        "qnorm",
        "rnorm",
        "dunif",
        "punif",
        "qunif",
        "runif",
        "dexp",
        "pexp",
        "qexp",
        "rexp",
        "dgamma",
        "pgamma",
        "qgamma",
        "rgamma",
        "dbeta",
        "pbeta",
        "qbeta",
        "rbeta",
        "dchisq",
        "pchisq",
        "qchisq",
        "rchisq",
        "dt",
        "pt",
        "qt",
        "rt",
        "dF",
        "pF",
        "qF",
        "rF",
        "dweibull",
        "pweibull",
        "qweibull",
        "rweibull",
        "dlnorm",
        "plnorm",
        "qlnorm",
        "rlnorm",
        "dcauchy",
        "pcauchy",
        "qcauchy",
        "rcauchy",
        "dlogis",
        "plogis",
        "qlogis",
        "rlogis",
        "dbinom",
        "pbinom",
        "qbinom",
        "rbinom",
        "dpois",
        "ppois",
        "qpois",
        "rpois",
        "dgeom",
        "pgeom",
        "qgeom",
        "rgeom",
        "dhypergeom",
        "phypergeom",
        "qhypergeom",
        "rhypergeom",
        "dnbinom",
        "pnbinom",
        "qnbinom",
        "rnbinom",
        "rnd",
        "Seed",
        "linterp",
        "cspline",
        "lspline",
        "pspline",
        "bspline",
        "interp",
        "line",
        "slope",
        "intercept",
        "regress",
        "linfit",
        "genfit",
        "expfit",
        "logfit",
        "lnfit",
        "pwrfit",
        "lgsfit",
        "sinfit",
        "medfit",
        "ksmooth",
        "medsmooth",
        "supsmooth",
        "loess",
        "fft",
        "ifft",
        "FFT",
        "IFFT",
        "cfft",
        "icfft",
        "CFFT",
        "ICFFT",
        "fftshift",
        "hamming",
        "hanning",
        "blackman",
        "kaiser",
        "triangular",
        "gaussian",
        "convol",
        "deconvol",
        "movavg",
        "detrend",
        "hilbert",
        "pspectrum",
        "snr",
    ];
    for name in required {
        assert!(
            docs.iter().any(|doc| doc.name == name),
            "registry is missing {name}"
        );
        assert!(function_doc(name).is_some(), "lookup failed for {name}");
    }
    assert_eq!(
        function_doc("mean").unwrap().category,
        FunctionCategory::Statistics
    );
    assert_eq!(
        function_doc("dnorm").unwrap().category,
        FunctionCategory::Probability
    );
    assert_eq!(
        function_doc("cspline").unwrap().category,
        FunctionCategory::Fitting
    );
    assert_eq!(
        function_doc("FFT").unwrap().category,
        FunctionCategory::Signal
    );
}
