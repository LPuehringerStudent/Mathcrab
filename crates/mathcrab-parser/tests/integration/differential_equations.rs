//! Solvers for differential equations, written the way a worksheet calls them.

use mathcrab_core::{Environment, Statement, Value, ValueError};
use mathcrab_parser::parse_statement;

fn worksheet(lines: &[&str]) -> Environment {
    let mut env = Environment::new();
    for line in lines {
        let statement = parse_statement(line).unwrap_or_else(|error| panic!("{line}: {error}"));
        env.exec(&statement)
            .unwrap_or_else(|error| panic!("{line}: {error}"));
    }
    env
}

fn eval(env: &Environment, source: &str) -> Result<Value, ValueError> {
    match parse_statement(source) {
        Ok(Statement::Evaluate(expr)) => env.eval(&expr),
        other => panic!("{source}: {other:?}"),
    }
}

fn real(env: &Environment, source: &str) -> f64 {
    match eval(env, source) {
        Ok(Value::Number(number)) => number.re(),
        other => panic!("{source}: {other:?}"),
    }
}

fn close(env: &Environment, source: &str, wanted: f64, tolerance: f64) {
    let found = real(env, source);
    assert!(
        (found - wanted).abs() <= tolerance,
        "{source}: found {found:e}, wanted {wanted:e}"
    );
}

const STIFF: [&str; 3] = [
    // Press et al., "Numerical Recipes", equation 16.6.1. The solution is
    // 2 e^-x - e^-1000x and -e^-x + e^-1000x.
    "D(x, y) := [998*y[0] + 1998*y[1]; -999*y[0] - 1999*y[1]]",
    "J(x, y) := [998, 1998; -999, -1999]",
    "AJ(x, y) := [0, 998, 1998; 0, -999, -1999]",
];

#[test]
fn every_method_solves_an_oscillator() {
    let env = worksheet(&[
        "D(x, y) := [y[1]; -y[0]]",
        "AJ(x, y) := [0, 0, 1; 0, -1, 0]",
        "J(x, y) := [0, 1; -1, 0]",
    ]);
    for (call, tolerance) in [
        ("Rkadapt(y0, 0, 10, 20, D)", 1e-5),
        ("Bulstoer(y0, 0, 10, 20, D)", 1e-7),
        ("Adams(y0, 0, 10, 20, D)", 2e-5),
        ("Adams(y0, 0, 10, 20, D, 10^-9)", 2e-8),
        ("BDF(y0, 0, 10, 20, D)", 1e-4),
        ("BDF(y0, 0, 10, 20, D, J)", 1e-4),
        ("BDF(y0, 0, 10, 20, D, J, 10^-8)", 1e-6),
        ("AdamsBDF(y0, 0, 10, 20, D)", 2e-5),
        ("AdamsBDF(y0, 0, 10, 20, D, J)", 2e-5),
        ("Radau(y0, 0, 10, 20, D)", 1e-5),
        ("Radau(y0, 0, 10, 20, D, J, 10^-8)", 1e-6),
        ("Stiffb(y0, 0, 10, 20, D, AJ)", 1e-5),
        ("Stiffr(y0, 0, 10, 20, D, AJ)", 1e-4),
    ] {
        let call = call.replace("y0", "[1; 0]");
        close(&env, &format!("rows({call})"), 21.0, 0.0);
        close(&env, &format!("({call})[7, 0]"), 3.5, 1e-12);
        close(&env, &format!("({call})[7, 1]"), 3.5_f64.cos(), tolerance);
        close(
            &env,
            &format!("({call})[20, 2]"),
            -(10.0_f64.sin()),
            tolerance,
        );
    }
}

#[test]
fn integration_runs_backwards_and_reaches_the_end_of_the_domain() {
    let env = worksheet(&["D(x, y) := -y", "R(x, y) := -sqrt(4 - x)"]);
    for method in ["Adams", "BDF", "AdamsBDF", "Bulstoer", "Radau"] {
        close(
            &env,
            &format!("{method}(1, 2, 0, 4, D)[4, 1]"),
            2.0_f64.exp(),
            1e-3,
        );
        // The right-hand side has no real value beyond the end.
        close(
            &env,
            &format!("{method}(1, 0, 4, 4, R)[4, 1]"),
            1.0 - 16.0 / 3.0,
            1e-3,
        );
    }
}

#[test]
fn stiff_methods_solve_stiff_systems() {
    let env = worksheet(&STIFF);
    for call in [
        "BDF([1; 0], 0, 1, 5, D)",
        "BDF([1; 0], 0, 1, 5, D, J)",
        "AdamsBDF([1; 0], 0, 1, 5, D)",
        "AdamsBDF([1; 0], 0, 1, 5, D, J)",
        "Radau([1; 0], 0, 1, 5, D)",
        "Stiffb([1; 0], 0, 1, 5, D, AJ)",
        "Stiffr([1; 0], 0, 1, 5, D, AJ)",
    ] {
        close(
            &env,
            &format!("({call})[5, 1]"),
            2.0 * (-1.0_f64).exp(),
            1e-4,
        );
        close(&env, &format!("({call})[5, 2]"), -(-1.0_f64).exp(), 1e-4);
    }
}

/// Robertson's chemical kinetics problem. The values at t = 40 are those of
/// the LSODE demonstration problem (Hindmarsh 1983).
#[test]
fn stiff_methods_solve_the_robertson_problem() {
    let env = worksheet(&[
        "r1(y) := -0.04*y[0] + 10^4*y[1]*y[2]",
        "r3(y) := 3*10^7*y[1]^2",
        "D(t, y) := [r1(y); -r1(y) - r3(y); r3(y)]",
        "AJ(t, y) := [0, -0.04, 10^4*y[2], 10^4*y[1]; \
         0, 0.04, -10^4*y[2] - 6*10^7*y[1], -10^4*y[1]; 0, 0, 6*10^7*y[1], 0]",
        // The same problem with a conservation law as third equation.
        "A(t, y) := [r1(y); -r1(y) - r3(y); y[0] + y[1] + y[2] - 1]",
        "M := [1, 0, 0; 0, 1, 0; 0, 0, 0]",
    ]);
    for call in [
        "BDF(y0, 0, 40, 4, D)",
        "AdamsBDF(y0, 0, 40, 4, D)",
        "Radau(y0, 0, 40, 4, D)",
        "Radau(y0, 0, 40, 4, A, M)",
        "Radau(y0, 0, 40, 4, A, M, 10^-6)",
        "Stiffb(y0, 0, 40, 4, D, AJ)",
        "Stiffr(y0, 0, 40, 4, D, AJ)",
    ] {
        let call = call.replace("y0", "[1; 0; 0]");
        close(&env, &format!("({call})[4, 1]"), 0.715_827, 2e-5);
        close(&env, &format!("({call})[4, 2]"), 9.185_5e-6, 1e-9);
        close(&env, &format!("({call})[4, 3]"), 0.284_164, 2e-5);
    }
}

/// Reference value from the IVP test set (Mazzia & Magherini, 2008).
#[test]
fn stiff_methods_solve_the_van_der_pol_equation() {
    let env = worksheet(&["D(t, y) := [y[1]; 1000*(1 - y[0]^2)*y[1] - y[0]]"]);
    for method in ["BDF", "AdamsBDF", "Radau"] {
        let call = format!("({method}([2; 0], 0, 2000, 2, D, 10^-7))[2, 1]");
        close(&env, &call, 1.706_167_732, 1e-4);
    }
}

#[test]
fn states_keep_their_units() {
    let env = worksheet(&[
        "g := 9.81 m/s^2",
        "D(t, y) := [y[1]; -g]",
        "S := AdamsBDF([10 m; 2 m/s], 0 s, 2 s, 4, D)",
        "B := Bulstoer([10 m; 2 m/s], 0 s, 2 s, 4, D)",
    ]);
    for table in ["S", "B"] {
        close(&env, &format!("{table}[4, 0]/s"), 2.0, 1e-12);
        close(&env, &format!("{table}[4, 1]/m"), 10.0 + 4.0 - 19.62, 1e-4);
        close(&env, &format!("{table}[4, 2]/(m/s)"), 2.0 - 19.62, 1e-4);
    }
}

#[test]
fn statespace_solves_linear_systems() {
    let env = worksheet(&[
        "A(t) := [0, 1; -4, 0]",
        "B(t) := [0; 1]",
        "u(t) := 8",
        "a(t) := -2",
    ]);
    // Without input: cos(2 t). With a constant one: 2 - cos(2 t).
    close(
        &env,
        "statespace([1; 0], 0, 3, 6, A)[6, 1]",
        6.0_f64.cos(),
        1e-4,
    );
    close(
        &env,
        "statespace([1; 0], 0, 3, 6, A, B, u)[6, 1]",
        2.0 - 6.0_f64.cos(),
        1e-4,
    );
    close(
        &env,
        "statespace(1, 0, 1, 2, a)[2, 1]",
        (-2.0_f64).exp(),
        1e-5,
    );
    assert!(eval(&env, "statespace([1; 0], 0, 3, 6, A, B)").is_err());
    assert!(eval(&env, "statespace([1; 0; 0], 0, 3, 6, A)").is_err());
}

#[test]
fn bvalfit_matches_solutions_at_an_inner_point() {
    // y'' = y before 0.5 and -y after it, with y(0) = 1 and y(1) = 2.
    let env = worksheet(&[
        "D(x, y) := [y[1]; if(x < 0.5, y[0], -y[0])]",
        "load1(x, v) := [1; v]",
        "load2(x, v) := [2; v]",
        "score(x, y) := y",
        "S := bvalfit([1], [1], 0, 1, 0.5, D, load1, load2, score)",
    ]);
    close(&env, "rows(S)", 1.0, 0.0);
    close(&env, "cols(S)", 2.0, 0.0);
    // Closed form: match y and y' of cosh/sinh and of cos/sin at 0.5.
    let (c, s) = (0.5_f64.cosh(), 0.5_f64.sinh());
    let (k, l) = (0.5_f64.cos(), 0.5_f64.sin());
    // c + a s = 2 k - b l and s + a c = 2 l + b k.
    let a = (2.0 * k * k + 2.0 * l * l - c * k - s * l) / (s * k + c * l);
    let b = (s + a * c - 2.0 * l) / k;
    close(&env, "S[0, 0]", a, 1e-6);
    close(&env, "S[0, 1]", b, 1e-6);
    let outside = "bvalfit([1], [1], 0, 1, 2, D, load1, load2, score)";
    assert!(eval(&env, outside).is_err());
}

#[test]
fn jacob_returns_partial_derivatives() {
    let env = worksheet(&[
        "F(x) := [x[0]^2*x[1]; sin(x[0]); x[1]]",
        "x := [2; 3]",
        "J := Jacob(F(x), x)",
        "t := 2",
    ]);
    let rows = [[12.0, 4.0], [2.0_f64.cos(), 0.0], [0.0, 1.0]];
    for (row, wanted) in rows.iter().enumerate() {
        for (col, wanted) in wanted.iter().enumerate() {
            close(&env, &format!("J[{row}, {col}]"), *wanted, 1e-8);
        }
    }
    close(&env, "cols(Jacob(F(x), x, 4))", 4.0, 0.0);
    close(&env, "Jacob(F(x), x, 4)[0, 3]", 0.0, 0.0);
    close(&env, "cols(Jacob(F(x), x, 1))", 1.0, 0.0);
    close(&env, "Jacob([t^2; t^3], t)[1, 0]", 12.0, 1e-7);
    assert!(eval(&env, "Jacob(F(x), 2)").is_err());
}

#[test]
fn poisson_solvers_agree() {
    let mut env = worksheet(
        &[
            "M := matrix(17, 17, m)",
            "ones := matrix(17, 17, one)",
            "zeros := 0*ones",
            "U := multigrid(M, 12)",
            "h := 1/16",
            "R := relax(ones, ones, ones, ones, -4*ones, h^2*M, zeros, 0.98)",
        ]
        .iter()
        .fold(
            vec![
                "one(i, j) := 1",
                "m(i, j) := -2*pi^2*sin(pi*i/16)*sin(pi*j/16)",
            ],
            |mut lines, line| {
                lines.push(line);
                lines
            },
        ),
    );
    // The five-point formula scales sin(pi x) sin(pi y) by a known factor.
    let h = 1.0 / 16.0;
    let pi = std::f64::consts::PI;
    let factor = 2.0 * pi * pi * h * h / (4.0 * (1.0 - (pi * h).cos()));
    for (row, col) in [(8, 8), (4, 8), (3, 13), (0, 5)] {
        let wanted = factor * (pi * f64::from(row) * h).sin() * (pi * f64::from(col) * h).sin();
        close(&env, &format!("U[{row}, {col}]"), wanted, 1e-9);
        close(&env, &format!("R[{row}, {col}]"), wanted, 1e-9);
    }
    // Boundary values: a linear function solves Laplace's equation.
    env = worksheet(&[
        "one(i, j) := 1",
        "f(i, j) := if(i*j*(i - 8)*(j - 8) == 0, i + 2*j, 0)",
        "a := matrix(9, 9, one)",
        "R := relax(a, a, a, a, -4*a, 0*a, matrix(9, 9, f), 0.95)",
    ]);
    close(&env, "R[3, 5]", 13.0, 1e-9);
    assert!(eval(&env, "multigrid(matrix(8, 8, one), 2)").is_err());
    assert!(eval(&env, "relax(a, a, a, a, -4*a, 0*a, a, 1.5)").is_err());
}

#[test]
fn numol_solves_the_heat_equation() {
    let env = worksheet(&[
        "pde(x, t, u, ux, uxx) := 0.1*uxx",
        "init(x) := sin(pi*x)",
        "edges(t) := [0, 0, \"D\"]",
        "S := numol([0; 1], 21, [0; 2], 5, 1, 0, pde, init, edges)",
    ]);
    close(&env, "rows(S)", 21.0, 0.0);
    close(&env, "cols(S)", 5.0, 0.0);
    let decay = |t: f64| (-0.1 * std::f64::consts::PI.powi(2) * t).exp();
    close(&env, "S[10, 0]", 1.0, 1e-12);
    close(&env, "S[10, 2]", decay(1.0), 2e-5);
    close(&env, "S[10, 4]", decay(2.0), 2e-5);
    close(&env, "S[5, 4]", decay(2.0) * 0.5_f64.sqrt(), 2e-5);
    close(&env, "S[0, 4]", 0.0, 1e-9);
}

#[test]
fn numol_accepts_slopes_moving_edges_and_units() {
    // u = cos(pi x) e^(-pi^2 t) has no slope at the ends.
    let env = worksheet(&[
        "pde(x, t, u, ux, uxx) := uxx",
        "init(x) := cos(pi*x)",
        "edges(t) := [0, 0, \"N\"]",
        "S := numol([0; 1], 21, [0; 0.2], 3, 1, 0, pde, init, edges)",
        // u = x^2 + 2 t with the matching values at the ends.
        "square(x) := x^2",
        "moving(t) := [2*t, 1 + 2*t, \"D\"]",
        "Q := numol([0; 1], 11, [0; 1], 3, 1, 0, pde, square, moving)",
        // A metal rod in units.
        "a := 10^-4 m^2/s",
        "rod(x, t, u, ux, uxx) := a*uxx",
        "warm(x) := 20 K*sin(pi*x/(0.1 m))",
        "cold(t) := [0 K, 0 K, \"D\"]",
        "W := numol([0 m; 0.1 m], 21, [0 s; 10 s], 3, 1, 0, rod, warm, cold)",
    ]);
    let pi = std::f64::consts::PI;
    close(&env, "S[0, 2]", (-0.2 * pi * pi).exp(), 2e-4);
    close(&env, "S[20, 2]", -(-0.2 * pi * pi).exp(), 2e-4);
    close(&env, "Q[5, 2]", 2.25, 1e-6);
    close(&env, "Q[10, 1]", 2.0, 1e-6);
    close(&env, "W[10, 2]/K", 20.0 * (-pi * pi * 0.1).exp(), 1e-3);
}

#[test]
fn numol_solves_systems_with_algebraic_equations() {
    // The wave equation u_tt = u_xx as u_t = v, v_t = w, w = u_xx.
    let env = worksheet(&[
        "pde(x, t, u, ux, uxx) := [u[1]; u[2]; u[2] - uxx[0]]",
        "init(x) := [sin(pi*x); 0; -pi^2*sin(pi*x)]",
        "edges(t) := [0, 0, \"D\"; 0, 0, \"D\"; \"NA\", \"NA\", \"NA\"]",
        "S := numol([0; 1], 21, [0; 2], 9, 2, 1, pde, init, edges)",
        "plain(x, t, u, ux, uxx) := [u[1]; uxx[0]]",
        "start(x) := [sin(pi*x); 0]",
        "ends(t) := [0, 0, \"D\"; 0, 0, \"D\"]",
        "P := numol([0; 1], 21, [0; 2], 9, 2, 0, plain, start, ends)",
    ]);
    close(&env, "cols(S)", 27.0, 0.0);
    for table in ["S", "P"] {
        close(&env, &format!("{table}[10, 4]"), -1.0, 5e-4);
        close(&env, &format!("{table}[10, 8]"), 1.0, 5e-4);
        close(
            &env,
            &format!("{table}[10, 9 + 2]"),
            -std::f64::consts::PI,
            2e-3,
        );
    }
}

#[test]
fn mistakes_are_explained() {
    let env = worksheet(&[
        "D(x, y) := [y[1]; -y[0]]",
        "J(x, y) := [0, 1; -1, 0]",
        "pde(x, t, u, ux, uxx) := uxx",
        "init(x) := x",
        "wrong(t) := [0, 0, \"X\"]",
        "blow(x, y) := y^2",
    ]);
    for (call, message) in [
        ("Stiffr([1; 0], 0, 1, 5, D, J)", "partial derivatives by x"),
        ("AdamsBDF(1, 0, 2, 5, blow)", "singularity"),
        ("BDF([1; 0], 1, 1, 5, D)", "cannot be the same"),
        (
            "numol([0; 1], 5, [0; 1], 3, 1, 0, pde, init, wrong)",
            "at least 6 points",
        ),
        (
            "numol([0; 1], 9, [0; 1], 3, 1, 0, pde, init, wrong)",
            "bc_func",
        ),
        (
            "numol([1; 0], 9, [0; 1], 3, 1, 0, pde, init, wrong)",
            "must be smaller",
        ),
    ] {
        let error = eval(&env, call).expect_err(call).to_string();
        assert!(error.contains(message), "{call}: {error}");
    }
}
