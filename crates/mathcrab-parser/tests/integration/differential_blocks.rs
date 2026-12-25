//! Solve blocks with `Odesolve` and `Pdesolve`, written as in a worksheet and
//! checked against exact solutions.

use std::f64::consts::PI;

use mathcrab_core::{
    CompareOp, Environment, Equation, Expr, Statement, Value, ValueError, format_value,
};
use mathcrab_parser::parse_statement;

fn expression(source: &str) -> Expr {
    match parse_statement(source).unwrap_or_else(|error| panic!("{source}: {error:?}")) {
        Statement::Evaluate(expr) => expr,
        other => panic!("{source} is no expression: {other:?}"),
    }
}

fn equation(source: &str) -> Equation {
    match expression(source) {
        Expr::Compare {
            op: CompareOp::Eq,
            lhs,
            rhs,
        } => (*lhs, *rhs),
        other => panic!("{source} is no equation: {other:?}"),
    }
}

/// Worksheet with `definitions` in which a block of `constraints` is solved.
struct Block {
    env: Environment,
    result: Result<Vec<(String, Value)>, ValueError>,
}

fn solve(definitions: &[&str], constraints: &[&str], call: &str) -> Block {
    let mut env = Environment::new();
    for line in definitions {
        env.exec(&parse_statement(line).unwrap()).unwrap();
    }
    let equations: Vec<Equation> = constraints.iter().map(|line| equation(line)).collect();
    let result = env.solve_differential_block(&expression(call), &equations);
    Block { env, result }
}

impl Block {
    /// Worksheet in which the solutions are defined under their own names.
    fn solved(mut self) -> Environment {
        for (name, solution) in self.result.unwrap() {
            self.env.define(name, solution);
        }
        self.env
    }

    fn error(self) -> String {
        self.result.unwrap_err().to_string()
    }
}

#[track_caller]
fn assert_value(env: &Environment, source: &str, wanted: f64, tolerance: f64) {
    let value = env
        .eval(&expression(source))
        .unwrap_or_else(|error| panic!("{source}: {error}"));
    let Value::Number(number) = &value else {
        panic!("{source} = {value:?}");
    };
    let found = number.re();
    assert!(
        (found - wanted).abs() <= tolerance,
        "{source} = {found}, wanted {wanted}"
    );
}

#[test]
fn initial_value_problem_with_primes() {
    let env = solve(
        &[],
        &["y''(x) + y(x) == 0", "y(0) == 1", "y'(0) == 0"],
        "Odesolve(y(x), 10)",
    )
    .solved();
    for x in [0.0_f64, 1.234, 5.0, 9.999, 10.0] {
        assert_value(&env, &format!("y({x})"), x.cos(), 1e-5);
    }
}

#[test]
fn derivative_operator_and_coefficients_from_the_worksheet() {
    let env = solve(
        &["m := 2", "c := 4", "k := 10"],
        &[
            "m*d^2/dx^2 y(x) + c*d/dx y(x) + k*y(x) == 0",
            "y(0) == 1",
            "y'(0) == -1",
        ],
        "Odesolve(y(x), 5, 200)",
    )
    .solved();
    for x in [0.5_f64, 2.0, 5.0] {
        assert_value(&env, &format!("y({x})"), (-x).exp() * (2.0 * x).cos(), 1e-5);
    }
}

#[test]
fn boundary_value_problems() {
    let env = solve(
        &[],
        &["y''(x) == -y(x)", "y(0) == 1", "y(1) == 2"],
        "Odesolve(y(x), 1)",
    )
    .solved();
    let slope = (2.0 - 1.0_f64.cos()) / 1.0_f64.sin();
    assert_value(&env, "y(0.3)", 0.3_f64.cos() + slope * 0.3_f64.sin(), 1e-5);
    // Bratu's problem is not linear; its lower solution has this midpoint.
    let env = solve(
        &[],
        &["u''(x) + exp(u(x)) == 0", "u(0) == 0", "u(1) == 0"],
        "Odesolve(u(x), 1)",
    )
    .solved();
    assert_value(&env, "u(0.5)", 0.140_539_214_4, 1e-5);
    // Conditions that mix a value and a slope, and one inside the interval.
    let env = solve(
        &[],
        &["y''(x) == 6*x", "y'(0) + y(0) == 3", "y(0.5) == 2.125"],
        "Odesolve(y(x), 2)",
    )
    .solved();
    assert_value(&env, "y(2)", 8.0 + 2.0 * 2.0 + 1.0, 1e-5);
}

#[test]
fn integration_towards_smaller_values() {
    let env = solve(&[], &["y'(x) == y(x)", "y(1) == 1"], "Odesolve(y(x), -1)").solved();
    assert_value(&env, "y(-1)", (-2.0_f64).exp(), 1e-6);
}

#[test]
fn systems_return_a_vector_of_functions() {
    let env = solve(
        &[],
        &["x'(t) == y(t)", "y'(t) == -x(t)", "x(0) == 0", "y(0) == 1"],
        "Odesolve([x(t); y(t)], 2*pi)",
    )
    .solved();
    assert_value(&env, "x(2)", 2.0_f64.sin(), 1e-5);
    assert_value(&env, "y(2)", 2.0_f64.cos(), 1e-5);
    // Coupled highest derivatives.
    let env = solve(
        &[],
        &[
            "2*u'(t) + v'(t) == 3",
            "u'(t) - v'(t) == 0",
            "u(0) == 0",
            "v(0) == 5",
        ],
        "Odesolve([u(t); v(t)], 4)",
    )
    .solved();
    assert_value(&env, "u(4)", 4.0, 1e-6);
    assert_value(&env, "v(4)", 9.0, 1e-6);
}

#[test]
fn algebraic_equations_may_accompany_differential_ones() {
    let env = solve(
        &[],
        &[
            "y'(t) == -z(t)",
            "z(t)^3 == y(t)^3",
            "y(0) == 1",
            "z(0) == 1",
        ],
        "Odesolve([y(t); z(t)], 1)",
    )
    .solved();
    assert_value(&env, "z(1)", (-1.0_f64).exp(), 1e-5);
}

#[test]
fn older_forms_name_the_variable_on_its_own() {
    for call in [
        "Odesolve(y, 1)",
        "Odesolve(y, x, 1)",
        "Odesolve(y, x, 1, 50)",
    ] {
        let env = solve(&[], &["d/dx y(x) == y(x)", "y(0) == 1"], call).solved();
        assert_value(&env, "y(1)", 1.0_f64.exp(), 1e-5);
    }
}

#[test]
fn units_carry_through() {
    let env = solve(
        &["g0 := 9.81*m/s^2", "M := 2*kg"],
        &["M*h''(t) == -M*g0", "h(0*s) == 20*m", "h'(0*s) == 3*m/s"],
        "Odesolve(h(t), 2*s)",
    )
    .solved();
    assert_value(&env, "h(1*s)/m", 20.0 + 3.0 - 4.905, 1e-5);
    let text = format_value(
        &env.eval(&expression("h(0*s)")).unwrap(),
        &mathcrab_core::FormatOptions::default(),
    );
    assert!(text.contains('m'), "{text}");
}

#[test]
fn heat_equation() {
    let env = solve(
        &["a := 0.1"],
        &[
            "u_t(x, t) == a*u_xx(x, t)",
            "u(x, 0) == sin(pi*x)",
            "u(0, t) == 0",
            "u(1, t) == 0",
        ],
        "Pdesolve(u, x, [0; 1], t, [0; 2], 31, 21)",
    )
    .solved();
    for (x, t) in [(0.5, 0.0), (0.5, 1.0), (0.27, 1.33), (0.9, 2.0)] {
        let wanted = (-0.1 * PI * PI * t).exp() * (PI * x).sin();
        assert_value(&env, &format!("u({x}, {t})"), wanted, 2e-5);
    }
}

#[test]
fn slopes_and_mixed_boundary_conditions() {
    // u = exp(-t) cos(x) with u_x = 0 on the left and u_x = -tan(1) u on the
    // right.
    let env = solve(
        &[],
        &[
            "∂/∂t u(x, t) == ∂^2/∂x^2 u(x, t)",
            "u(x, 0) == cos(x)",
            "u_x(0, t) == 0",
            "u_x(1, t) + tan(1)*u(1, t) == 0",
        ],
        "Pdesolve(u(x, t), x, [0; 1], t, [0; 1], 21, 11)",
    )
    .solved();
    assert_value(&env, "u(0, 1)", (-1.0_f64).exp(), 2e-5);
    assert_value(&env, "u(1, 1)", (-1.0_f64).exp() * 1.0_f64.cos(), 2e-5);
}

#[test]
fn wave_equation_and_the_same_as_a_system() {
    let exact = |x: f64, t: f64| (PI * x).sin() * (PI * t).cos();
    let env = solve(
        &[],
        &[
            "u_tt(x, t) == u_xx(x, t)",
            "u(x, 0) == sin(pi*x)",
            "u_t(x, 0) == 0",
            "u(0, t) == 0",
            "u(1, t) == 0",
        ],
        "Pdesolve(u, x, [0; 1], t, [0; 2], 31, 41)",
    )
    .solved();
    let system = solve(
        &[],
        &[
            "u_t(x, t) == v(x, t)",
            "v_t(x, t) == u_xx(x, t)",
            "u(x, 0) == sin(pi*x)",
            "v(x, 0) == 0",
            "u(0, t) == 0",
            "u(1, t) == 0",
        ],
        "Pdesolve([u; v], x, [0; 1], t, [0; 2], 31, 41)",
    )
    .solved();
    for (x, t) in [(0.5, 1.0), (0.3, 0.7), (0.5, 2.0)] {
        let source = format!("u({x}, {t})");
        assert_value(&env, &source, exact(x, t), 2e-4);
        assert_value(&system, &source, exact(x, t), 2e-4);
    }
}

#[test]
fn field_with_units() {
    let env = solve(
        &["D0 := 0.1*m^2/s", "L := 1*m"],
        &[
            "T_t(x, t) == D0*T_xx(x, t)",
            "T(x, 0*s) == 5*K*sin(pi*x/L)",
            "T(0*m, t) == 0*K",
            "T(L, t) == 0*K",
        ],
        "Pdesolve(T, x, [0*m; L], t, [0*s; 1*s], 21, 11)",
    )
    .solved();
    let wanted = 5.0 * (-0.1 * PI * PI).exp();
    assert_value(&env, "T(0.5*m, 1*s)/K", wanted, 1e-4);
}

#[test]
fn mistakes_are_explained() {
    let missing = solve(&[], &["y''(x) == 0", "y(0) == 1"], "Odesolve(y(x), 1)").error();
    assert!(missing.contains("need 2 initial"), "{missing}");
    // A common slip: `y'(x) = 0` instead of `y'(0) = 0`.
    let slip = solve(
        &[],
        &["y''(x) == -y(x)", "y(0) == 1", "y'(x) == 0"],
        "Odesolve(y(x), 1)",
    )
    .error();
    assert!(slip.contains("found 2"), "{slip}");
    let steady = solve(
        &[],
        &["u_xx(x, t) == 0", "u(x, 0) == 0"],
        "Pdesolve(u, x, [0; 1], t, [0; 1])",
    )
    .error();
    assert!(steady.contains("relax"), "{steady}");
    let start = solve(
        &[],
        &["u_t(x, t) == u_xx(x, t)", "u(0, t) == 0"],
        "Pdesolve(u, x, [0; 1], t, [0; 1])",
    )
    .error();
    assert!(start.contains("initial condition for u"), "{start}");
    let outside = solve(&[], &["y'(x) == 1", "y(0) == 0"], "Odesolve(y(x), 1)").solved();
    let error = outside.eval(&expression("y(2)")).unwrap_err().to_string();
    assert!(error.contains("inside its interval"), "{error}");
}

#[test]
fn a_text_as_the_last_argument_chooses_the_method() {
    let block = |call: &str| {
        let constraints = ["y'(x) == -y(x)", "y(0) == 1"];
        solve(&[], &constraints, call)
    };
    for method in ["adams/bdf", "Fixed", "adaptive", "Radau"] {
        for call in ["Odesolve(y(x), 2", "Odesolve(y(x), 2, 500"] {
            let call = format!("{call}, \"{method}\")");
            assert_value(&block(&call).solved(), "y(2)", (-2.0_f64).exp(), 1e-3);
        }
    }
    let error = block("Odesolve(y(x), 2, \"euler\")").error();
    assert!(
        error.contains("euler") && error.contains("\"radau\""),
        "{error}"
    );
    // The fixed method takes the steps it is told to.
    let coarse = |method: &str| {
        let env = block(&format!("Odesolve(y(x), 2, 2, \"{method}\")")).solved();
        let error = expression(&format!("abs(y(2) - {})", (-2.0_f64).exp()));
        match env.eval(&error) {
            Ok(Value::Number(error)) => error.re(),
            other => panic!("{other:?}"),
        }
    };
    assert!(coarse("fixed") > 10.0 * coarse("adaptive"));
}
