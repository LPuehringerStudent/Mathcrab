//! Conformance tests for WP-25 worksheet programming constructs
//! (`Expr::Program`, local assignment, conditionals, loops, control flow, and
//! `try`/`on error`).

use mathcrab_core::{
    BinOp, CompareOp, ConditionalBranch, Dimension, Environment, Expr, MAX_CALL_DEPTH,
    MAX_PROGRAM_STEPS, Number, ProgramStep, Statement, Value, ValueError,
};

fn num(value: f64) -> Expr {
    Expr::Number(value)
}

fn id(name: &str) -> Expr {
    Expr::Ident(name.to_string())
}

fn boolean(flag: bool) -> Expr {
    Expr::Bool(flag)
}

fn call(name: &str, args: Vec<Expr>) -> Expr {
    Expr::Call {
        name: name.to_string(),
        args,
    }
}

fn bin(op: BinOp, lhs: Expr, rhs: Expr) -> Expr {
    Expr::Binary {
        op,
        lhs: Box::new(lhs),
        rhs: Box::new(rhs),
    }
}

fn cmp(op: CompareOp, lhs: Expr, rhs: Expr) -> Expr {
    Expr::Compare {
        op,
        lhs: Box::new(lhs),
        rhs: Box::new(rhs),
    }
}

fn index(target: Expr, indices: Vec<Expr>) -> Expr {
    Expr::Index {
        target: Box::new(target),
        indices,
    }
}

fn vector(items: Vec<Expr>) -> Expr {
    Expr::Vector(items)
}

fn matrix(rows: usize, cols: usize, data: Vec<Expr>) -> Expr {
    Expr::Matrix { rows, cols, data }
}

fn range(start: Expr, end: Expr) -> Expr {
    Expr::Range {
        start: Box::new(start),
        next: None,
        end: Box::new(end),
    }
}

fn stepped_range(start: Expr, next: Expr, end: Expr) -> Expr {
    Expr::Range {
        start: Box::new(start),
        next: Some(Box::new(next)),
        end: Box::new(end),
    }
}

fn program(steps: Vec<ProgramStep>) -> Expr {
    Expr::Program(steps)
}

fn assign(name: &str, expr: Expr) -> ProgramStep {
    ProgramStep::LocalAssign {
        target: id(name),
        expr,
    }
}

fn assign_index(target: Expr, expr: Expr) -> ProgramStep {
    ProgramStep::LocalAssign { target, expr }
}

fn expr_step(expr: Expr) -> ProgramStep {
    ProgramStep::Expr(expr)
}

fn if_step(
    condition: Expr,
    then_body: Vec<ProgramStep>,
    branches: Vec<ConditionalBranch>,
    else_body: Option<Vec<ProgramStep>>,
) -> ProgramStep {
    ProgramStep::If {
        condition,
        then_body,
        branches,
        else_body,
    }
}

fn for_step(var: &str, iterable: Expr, body: Vec<ProgramStep>) -> ProgramStep {
    ProgramStep::For {
        var: var.to_string(),
        iterable,
        body,
    }
}

fn while_step(condition: Expr, body: Vec<ProgramStep>) -> ProgramStep {
    ProgramStep::While { condition, body }
}

fn try_step(body: Vec<ProgramStep>, on_error: Vec<ProgramStep>) -> ProgramStep {
    ProgramStep::Try { body, on_error }
}

fn define(env: &mut Environment, name: &str, expr: Expr) -> Value {
    env.exec(&Statement::Define {
        name: name.to_string(),
        expr,
    })
    .unwrap()
}

fn define_fn(env: &mut Environment, name: &str, params: &[&str], body: Expr) {
    env.exec(&Statement::DefineFunction {
        name: name.to_string(),
        params: params.iter().map(|param| (*param).to_string()).collect(),
        body,
    })
    .unwrap();
}

fn real(value: &Value) -> f64 {
    match value {
        Value::Number(Number::Real(x)) => *x,
        other => panic!("expected real scalar, got {other:?}"),
    }
}

fn real_vec(value: &Value) -> Vec<f64> {
    match value {
        Value::Vector(items) => items.iter().map(real).collect(),
        other => panic!("expected vector, got {other:?}"),
    }
}

fn real_matrix(value: &Value) -> (usize, usize, Vec<f64>) {
    match value {
        Value::Matrix(matrix) => (
            matrix.rows,
            matrix.cols,
            matrix.data.iter().map(real).collect(),
        ),
        other => panic!("expected matrix, got {other:?}"),
    }
}

#[test]
fn program_returns_last_step_value_and_explicit_return() {
    let env = Environment::new();

    let sequential = program(vec![
        assign("x", num(2.0)),
        expr_step(bin(BinOp::Add, id("x"), num(3.0))),
    ]);
    assert_eq!(real(&env.eval(&sequential).unwrap()), 5.0);

    let explicit_return = program(vec![
        assign("x", num(2.0)),
        ProgramStep::Return(bin(BinOp::Mul, id("x"), num(10.0))),
        expr_step(num(99.0)),
    ]);
    assert_eq!(real(&env.eval(&explicit_return).unwrap()), 20.0);

    let assignment_only = program(vec![assign("x", num(7.0))]);
    assert_eq!(real(&env.eval(&assignment_only).unwrap()), 7.0);

    let empty = program(Vec::new());
    assert_eq!(real(&env.eval(&empty).unwrap()), 0.0);
}

#[test]
fn program_as_function_body_and_nested_expression() {
    let mut env = Environment::new();
    define_fn(
        &mut env,
        "f",
        &["x"],
        program(vec![
            assign("y", bin(BinOp::Pow, id("x"), num(2.0))),
            ProgramStep::Return(bin(BinOp::Add, id("y"), num(1.0))),
        ]),
    );
    assert_eq!(real(&env.eval(&call("f", vec![num(3.0)])).unwrap()), 10.0);
    assert!(env.get("y").is_none());

    let nested_in_expression = bin(
        BinOp::Add,
        num(1.0),
        program(vec![
            assign("z", num(2.0)),
            expr_step(bin(BinOp::Mul, id("z"), num(3.0))),
        ]),
    );
    assert_eq!(real(&env.eval(&nested_in_expression).unwrap()), 7.0);

    let reads_parent = program(vec![
        assign("a", num(5.0)),
        expr_step(program(vec![expr_step(bin(BinOp::Add, id("a"), num(1.0)))])),
    ]);
    assert_eq!(real(&env.eval(&reads_parent).unwrap()), 6.0);

    let inner_isolated = program(vec![
        assign("a", num(5.0)),
        expr_step(program(vec![assign("a", num(99.0)), expr_step(id("a"))])),
        expr_step(id("a")),
    ]);
    assert_eq!(real(&env.eval(&inner_isolated).unwrap()), 5.0);

    let inner_reads_parent_assigned = program(vec![
        assign("a", num(5.0)),
        assign(
            "b",
            bin(
                BinOp::Add,
                id("a"),
                program(vec![assign("a", num(99.0)), expr_step(id("a"))]),
            ),
        ),
        expr_step(id("b")),
    ]);
    assert_eq!(
        real(&env.eval(&inner_reads_parent_assigned).unwrap()),
        104.0
    );
}

#[test]
fn local_assignments_do_not_mutate_worksheet_globals() {
    let mut env = Environment::new();
    define(&mut env, "a", num(10.0));
    define(&mut env, "v", vector(vec![num(1.0), num(2.0), num(3.0)]));

    let script = program(vec![
        assign("a", bin(BinOp::Add, id("a"), num(5.0))),
        assign_index(index(id("v"), vec![num(1.0)]), num(99.0)),
        expr_step(bin(BinOp::Add, id("a"), index(id("v"), vec![num(1.0)]))),
    ]);
    assert_eq!(real(&env.eval(&script).unwrap()), 114.0);
    assert_eq!(real(&env.eval(&id("a")).unwrap()), 10.0);
    assert_eq!(real_vec(&env.eval(&id("v")).unwrap()), vec![1.0, 2.0, 3.0]);

    define_fn(
        &mut env,
        "g",
        &["x"],
        program(vec![
            assign("x", bin(BinOp::Add, id("x"), num(1.0))),
            assign("tmp", num(5.0)),
            ProgramStep::Return(bin(BinOp::Add, id("x"), id("tmp"))),
        ]),
    );
    assert_eq!(real(&env.eval(&call("g", vec![num(2.0)])).unwrap()), 8.0);
    assert!(env.get("tmp").is_none());
}

#[test]
fn local_element_assignment_respects_origin_and_auto_grows() {
    let env = Environment::new();

    let update_vector = program(vec![
        assign("v", vector(vec![num(1.0), num(2.0), num(3.0)])),
        assign_index(index(id("v"), vec![num(1.0)]), num(20.0)),
        expr_step(id("v")),
    ]);
    assert_eq!(
        real_vec(&env.eval(&update_vector).unwrap()),
        vec![1.0, 20.0, 3.0]
    );

    let grow_vector = program(vec![
        assign("v", vector(vec![num(1.0), num(2.0)])),
        assign_index(index(id("v"), vec![num(4.0)]), num(9.0)),
        expr_step(id("v")),
    ]);
    assert_eq!(
        real_vec(&env.eval(&grow_vector).unwrap()),
        vec![1.0, 2.0, 0.0, 0.0, 9.0]
    );

    let create_vector = program(vec![
        assign_index(index(id("v"), vec![num(2.0)]), num(7.0)),
        expr_step(id("v")),
    ]);
    assert_eq!(
        real_vec(&env.eval(&create_vector).unwrap()),
        vec![0.0, 0.0, 7.0]
    );

    let update_matrix = program(vec![
        assign(
            "A",
            matrix(2, 2, vec![num(1.0), num(2.0), num(3.0), num(4.0)]),
        ),
        assign_index(index(id("A"), vec![num(1.0), num(0.0)]), num(7.0)),
        expr_step(id("A")),
    ]);
    assert_eq!(
        real_matrix(&env.eval(&update_matrix).unwrap()),
        (2, 2, vec![1.0, 2.0, 7.0, 4.0])
    );

    let grow_matrix = program(vec![
        assign(
            "A",
            matrix(2, 2, vec![num(1.0), num(2.0), num(3.0), num(4.0)]),
        ),
        assign_index(index(id("A"), vec![num(3.0), num(3.0)]), num(5.0)),
        expr_step(id("A")),
    ]);
    assert_eq!(
        real_matrix(&env.eval(&grow_matrix).unwrap()),
        (
            4,
            4,
            vec![
                1.0, 2.0, 0.0, 0.0, //
                3.0, 4.0, 0.0, 0.0, //
                0.0, 0.0, 0.0, 0.0, //
                0.0, 0.0, 0.0, 5.0,
            ]
        )
    );

    let origin_one = Environment::new().with_origin(1);
    let origin_vector = program(vec![
        assign("v", vector(vec![num(10.0), num(20.0)])),
        assign_index(index(id("v"), vec![num(1.0)]), num(11.0)),
        assign_index(index(id("v"), vec![num(4.0)]), num(40.0)),
        expr_step(id("v")),
    ]);
    assert_eq!(
        real_vec(&origin_one.eval(&origin_vector).unwrap()),
        vec![11.0, 20.0, 0.0, 40.0]
    );

    let origin_matrix = program(vec![
        assign(
            "A",
            matrix(2, 2, vec![num(10.0), num(20.0), num(30.0), num(40.0)]),
        ),
        assign_index(index(id("A"), vec![num(1.0), num(2.0)]), num(9.0)),
        assign_index(index(id("A"), vec![num(3.0), num(2.0)]), num(8.0)),
        expr_step(id("A")),
    ]);
    assert_eq!(
        real_matrix(&origin_one.eval(&origin_matrix).unwrap()),
        (3, 2, vec![10.0, 9.0, 30.0, 40.0, 0.0, 8.0])
    );

    let below_origin = program(vec![
        assign("v", vector(vec![num(1.0)])),
        assign_index(index(id("v"), vec![num(0.0)]), num(2.0)),
        expr_step(id("v")),
    ]);
    assert!(matches!(
        origin_one.eval(&below_origin),
        Err(ValueError::IndexOutOfBounds {
            axis: "index",
            index: 0,
            ..
        })
    ));
}

#[test]
fn program_function_body_uses_lexical_capture_snapshot() {
    let mut env = Environment::new();
    define(&mut env, "a", num(2.0));
    define_fn(
        &mut env,
        "scale",
        &["x"],
        program(vec![
            assign("y", bin(BinOp::Mul, id("a"), id("x"))),
            ProgramStep::Return(id("y")),
        ]),
    );
    define(&mut env, "a", num(10.0));
    assert_eq!(
        real(&env.eval(&call("scale", vec![num(3.0)])).unwrap()),
        6.0
    );
    assert!(env.get("y").is_none());
}

#[test]
fn programs_iterate_unit_ranges_and_accumulate_units() {
    let env = Environment::new();
    let meters = |value: f64| bin(BinOp::Mul, num(value), id("m"));
    let script = program(vec![
        assign("s", meters(0.0)),
        for_step(
            "d",
            stepped_range(meters(0.0), meters(1.0), meters(5.0)),
            vec![assign("s", bin(BinOp::Add, id("s"), id("d")))],
        ),
        expr_step(id("s")),
    ]);
    let result = env.eval(&script).unwrap();
    let Value::Quantity(quantity) = result else {
        panic!("expected quantity, got {result:?}");
    };
    assert_eq!(real(&Value::Number(quantity.value)), 15.0);
}

#[test]
fn local_element_assignment_preserves_units_when_growing() {
    let env = Environment::new();
    let meters = |value: f64| bin(BinOp::Mul, num(value), id("m"));
    let script = program(vec![
        assign("v", vector(vec![meters(1.0), meters(2.0)])),
        assign_index(index(id("v"), vec![num(3.0)]), meters(3.0)),
        expr_step(call("sum", vec![id("v")])),
    ]);
    let result = env.eval(&script).unwrap();
    let Value::Quantity(quantity) = result else {
        panic!("expected quantity, got {result:?}");
    };
    assert_eq!(real(&Value::Number(quantity.value)), 6.0);
}

#[test]
fn conditionals_distinguish_else_if_from_also_if() {
    let env = Environment::new();

    let first_matches = program(vec![
        assign("r", num(0.0)),
        if_step(
            boolean(true),
            vec![assign("r", bin(BinOp::Add, id("r"), num(1.0)))],
            vec![
                ConditionalBranch::else_if(
                    boolean(true),
                    vec![assign("r", bin(BinOp::Add, id("r"), num(2.0)))],
                ),
                ConditionalBranch::else_if(
                    boolean(true),
                    vec![assign("r", bin(BinOp::Add, id("r"), num(4.0)))],
                ),
            ],
            Some(vec![assign("r", bin(BinOp::Add, id("r"), num(100.0)))]),
        ),
        expr_step(id("r")),
    ]);
    assert_eq!(real(&env.eval(&first_matches).unwrap()), 1.0);

    let second_matches = program(vec![
        assign("r", num(0.0)),
        if_step(
            boolean(false),
            vec![assign("r", bin(BinOp::Add, id("r"), num(1.0)))],
            vec![
                ConditionalBranch::else_if(
                    boolean(false),
                    vec![assign("r", bin(BinOp::Add, id("r"), num(2.0)))],
                ),
                ConditionalBranch::else_if(
                    boolean(true),
                    vec![assign("r", bin(BinOp::Add, id("r"), num(4.0)))],
                ),
            ],
            Some(vec![assign("r", bin(BinOp::Add, id("r"), num(100.0)))]),
        ),
        expr_step(id("r")),
    ]);
    assert_eq!(real(&env.eval(&second_matches).unwrap()), 4.0);

    let else_runs = program(vec![
        assign("r", num(0.0)),
        if_step(
            boolean(false),
            vec![assign("r", bin(BinOp::Add, id("r"), num(1.0)))],
            vec![ConditionalBranch::else_if(
                boolean(false),
                vec![assign("r", bin(BinOp::Add, id("r"), num(2.0)))],
            )],
            Some(vec![assign("r", bin(BinOp::Add, id("r"), num(100.0)))]),
        ),
        expr_step(id("r")),
    ]);
    assert_eq!(real(&env.eval(&else_runs).unwrap()), 100.0);

    let branch_value = program(vec![if_step(
        boolean(false),
        vec![expr_step(num(1.0))],
        vec![ConditionalBranch::else_if(
            boolean(true),
            vec![expr_step(num(2.0))],
        )],
        Some(vec![expr_step(num(3.0))]),
    )]);
    assert_eq!(real(&env.eval(&branch_value).unwrap()), 2.0);

    let also_if_runs_every_matching_branch = program(vec![
        assign("r", num(0.0)),
        if_step(
            boolean(true),
            vec![assign("r", bin(BinOp::Add, id("r"), num(1.0)))],
            vec![
                ConditionalBranch::also_if(
                    boolean(true),
                    vec![assign("r", bin(BinOp::Add, id("r"), num(10.0)))],
                ),
                ConditionalBranch::also_if(
                    boolean(false),
                    vec![assign("r", bin(BinOp::Add, id("r"), num(100.0)))],
                ),
                ConditionalBranch::also_if(
                    boolean(true),
                    vec![assign("r", bin(BinOp::Add, id("r"), num(1_000.0)))],
                ),
            ],
            Some(vec![assign("r", bin(BinOp::Add, id("r"), num(10_000.0)))]),
        ),
        expr_step(id("r")),
    ]);
    assert_eq!(
        real(&env.eval(&also_if_runs_every_matching_branch).unwrap()),
        1_011.0
    );

    let also_if_only_false_falls_back_to_else = program(vec![
        assign("r", num(0.0)),
        if_step(
            boolean(false),
            vec![assign("r", bin(BinOp::Add, id("r"), num(1.0)))],
            vec![ConditionalBranch::also_if(
                boolean(false),
                vec![assign("r", bin(BinOp::Add, id("r"), num(10.0)))],
            )],
            Some(vec![assign("r", bin(BinOp::Add, id("r"), num(100.0)))]),
        ),
        expr_step(id("r")),
    ]);
    assert_eq!(
        real(&env.eval(&also_if_only_false_falls_back_to_else).unwrap()),
        100.0
    );

    let also_if_suppresses_else = program(vec![
        assign("r", num(0.0)),
        if_step(
            boolean(false),
            vec![assign("r", bin(BinOp::Add, id("r"), num(1.0)))],
            vec![ConditionalBranch::also_if(
                boolean(true),
                vec![assign("r", bin(BinOp::Add, id("r"), num(10.0)))],
            )],
            Some(vec![assign("r", bin(BinOp::Add, id("r"), num(100.0)))]),
        ),
        expr_step(id("r")),
    ]);
    assert_eq!(real(&env.eval(&also_if_suppresses_else).unwrap()), 10.0);

    let return_stops_branches = program(vec![
        if_step(
            boolean(true),
            vec![ProgramStep::Return(num(7.0))],
            vec![ConditionalBranch::also_if(
                boolean(true),
                vec![ProgramStep::Return(num(9.0))],
            )],
            None,
        ),
        expr_step(num(0.0)),
    ]);
    assert_eq!(real(&env.eval(&return_stops_branches).unwrap()), 7.0);
}

#[test]
fn for_loops_iterate_ranges_vectors_and_matrices() {
    let env = Environment::new();

    let range_sum = program(vec![
        assign("s", num(0.0)),
        for_step(
            "i",
            range(num(1.0), num(5.0)),
            vec![assign("s", bin(BinOp::Add, id("s"), id("i")))],
        ),
        expr_step(id("s")),
    ]);
    assert_eq!(real(&env.eval(&range_sum).unwrap()), 15.0);

    let stepped_sum = program(vec![
        assign("s", num(0.0)),
        for_step(
            "i",
            stepped_range(num(0.0), num(2.0), num(10.0)),
            vec![assign("s", bin(BinOp::Add, id("s"), id("i")))],
        ),
        expr_step(id("s")),
    ]);
    assert_eq!(real(&env.eval(&stepped_sum).unwrap()), 30.0);

    let descending_sum = program(vec![
        assign("s", num(0.0)),
        for_step(
            "i",
            stepped_range(num(5.0), num(4.0), num(1.0)),
            vec![assign("s", bin(BinOp::Add, id("s"), id("i")))],
        ),
        expr_step(id("s")),
    ]);
    assert_eq!(real(&env.eval(&descending_sum).unwrap()), 15.0);

    let vector_sum = program(vec![
        assign("s", num(0.0)),
        for_step(
            "x",
            vector(vec![num(10.0), num(20.0), num(30.0)]),
            vec![assign("s", bin(BinOp::Add, id("s"), id("x")))],
        ),
        expr_step(id("s")),
    ]);
    assert_eq!(real(&env.eval(&vector_sum).unwrap()), 60.0);

    let matrix_sum = program(vec![
        assign("s", num(0.0)),
        for_step(
            "x",
            matrix(2, 2, vec![num(1.0), num(2.0), num(3.0), num(4.0)]),
            vec![assign("s", bin(BinOp::Add, id("s"), id("x")))],
        ),
        expr_step(id("s")),
    ]);
    assert_eq!(real(&env.eval(&matrix_sum).unwrap()), 10.0);
}

#[test]
fn loops_support_break_continue_and_scoped_loop_variables() {
    let env = Environment::new();

    let break_sum = program(vec![
        assign("s", num(0.0)),
        for_step(
            "i",
            range(num(1.0), num(10.0)),
            vec![
                if_step(
                    cmp(CompareOp::Eq, id("i"), num(4.0)),
                    vec![ProgramStep::Break],
                    Vec::new(),
                    None,
                ),
                assign("s", bin(BinOp::Add, id("s"), id("i"))),
            ],
        ),
        expr_step(id("s")),
    ]);
    assert_eq!(real(&env.eval(&break_sum).unwrap()), 6.0);

    let continue_sum = program(vec![
        assign("s", num(0.0)),
        for_step(
            "i",
            range(num(1.0), num(5.0)),
            vec![
                if_step(
                    cmp(CompareOp::Eq, id("i"), num(3.0)),
                    vec![ProgramStep::Continue],
                    Vec::new(),
                    None,
                ),
                assign("s", bin(BinOp::Add, id("s"), id("i"))),
            ],
        ),
        expr_step(id("s")),
    ]);
    assert_eq!(real(&env.eval(&continue_sum).unwrap()), 12.0);

    let loop_var_restored = program(vec![
        assign("i", num(100.0)),
        assign("s", num(0.0)),
        for_step(
            "i",
            range(num(1.0), num(3.0)),
            vec![assign("s", bin(BinOp::Add, id("s"), id("i")))],
        ),
        expr_step(id("i")),
    ]);
    assert_eq!(real(&env.eval(&loop_var_restored).unwrap()), 100.0);

    let loop_var_not_leaked = program(vec![
        for_step("idx", range(num(1.0), num(2.0)), Vec::new()),
        expr_step(id("idx")),
    ]);
    assert_eq!(
        env.eval(&loop_var_not_leaked),
        Err(ValueError::UndefinedVariable("idx".into()))
    );

    let break_outside_loop = program(vec![ProgramStep::Break]);
    assert_eq!(
        env.eval(&break_outside_loop),
        Err(ValueError::ControlFlowOutsideLoop { keyword: "break" })
    );

    let continue_outside_loop = program(vec![ProgramStep::Continue]);
    assert_eq!(
        env.eval(&continue_outside_loop),
        Err(ValueError::ControlFlowOutsideLoop {
            keyword: "continue"
        })
    );

    let break_in_if_outside_loop = program(vec![if_step(
        boolean(true),
        vec![ProgramStep::Break],
        Vec::new(),
        None,
    )]);
    assert_eq!(
        env.eval(&break_in_if_outside_loop),
        Err(ValueError::ControlFlowOutsideLoop { keyword: "break" })
    );
}

#[test]
fn while_loops_support_break_continue_return_and_validate_condition() {
    let env = Environment::new();

    let while_continue = program(vec![
        assign("i", num(0.0)),
        assign("s", num(0.0)),
        while_step(
            cmp(CompareOp::Lt, id("i"), num(5.0)),
            vec![
                assign("i", bin(BinOp::Add, id("i"), num(1.0))),
                if_step(
                    cmp(CompareOp::Eq, id("i"), num(3.0)),
                    vec![ProgramStep::Continue],
                    Vec::new(),
                    None,
                ),
                assign("s", bin(BinOp::Add, id("s"), id("i"))),
            ],
        ),
        expr_step(id("s")),
    ]);
    assert_eq!(real(&env.eval(&while_continue).unwrap()), 12.0);

    let while_break = program(vec![
        assign("i", num(0.0)),
        assign("s", num(0.0)),
        while_step(
            cmp(CompareOp::Lt, id("i"), num(10.0)),
            vec![
                assign("i", bin(BinOp::Add, id("i"), num(1.0))),
                if_step(
                    cmp(CompareOp::Eq, id("i"), num(4.0)),
                    vec![ProgramStep::Break],
                    Vec::new(),
                    None,
                ),
                assign("s", bin(BinOp::Add, id("s"), id("i"))),
            ],
        ),
        expr_step(id("s")),
    ]);
    assert_eq!(real(&env.eval(&while_break).unwrap()), 6.0);

    let while_return = program(vec![
        assign("i", num(0.0)),
        while_step(
            boolean(true),
            vec![
                assign("i", bin(BinOp::Add, id("i"), num(1.0))),
                if_step(
                    cmp(CompareOp::Eq, id("i"), num(5.0)),
                    vec![ProgramStep::Return(bin(BinOp::Mul, id("i"), num(2.0)))],
                    Vec::new(),
                    None,
                ),
            ],
        ),
        expr_step(num(0.0)),
    ]);
    assert_eq!(real(&env.eval(&while_return).unwrap()), 10.0);

    let non_boolean_condition = program(vec![while_step(num(1.0), Vec::new())]);
    assert!(matches!(
        env.eval(&non_boolean_condition),
        Err(ValueError::TypeMismatch {
            expected: "a boolean",
            ..
        })
    ));
}

#[test]
fn try_on_error_catches_runtime_errors_and_preserves_control_flow() {
    let mut env = Environment::new();

    let divide_by_zero = program(vec![try_step(
        vec![expr_step(bin(BinOp::Div, num(1.0), num(0.0)))],
        vec![expr_step(num(42.0))],
    )]);
    assert_eq!(real(&env.eval(&divide_by_zero).unwrap()), 42.0);

    let undefined_variable = program(vec![try_step(
        vec![expr_step(id("missing"))],
        vec![expr_step(num(-1.0))],
    )]);
    assert_eq!(real(&env.eval(&undefined_variable).unwrap()), -1.0);

    let singular_matrix = program(vec![try_step(
        vec![expr_step(call(
            "inverse",
            vec![matrix(2, 2, vec![num(1.0), num(2.0), num(2.0), num(4.0)])],
        ))],
        vec![expr_step(num(7.0))],
    )]);
    assert_eq!(real(&env.eval(&singular_matrix).unwrap()), 7.0);

    let success_skips_handler = program(vec![
        assign("flag", num(1.0)),
        try_step(
            vec![assign("flag", num(2.0)), expr_step(num(7.0))],
            vec![assign("flag", num(99.0)), expr_step(num(0.0))],
        ),
        expr_step(id("flag")),
    ]);
    assert_eq!(real(&env.eval(&success_skips_handler).unwrap()), 2.0);

    let success_value = program(vec![try_step(
        vec![expr_step(num(7.0))],
        vec![expr_step(num(0.0))],
    )]);
    assert_eq!(real(&env.eval(&success_value).unwrap()), 7.0);

    let handler_sees_partial_mutation = program(vec![
        assign("x", num(1.0)),
        try_step(
            vec![
                assign("x", num(2.0)),
                expr_step(bin(BinOp::Div, num(1.0), num(0.0))),
            ],
            vec![expr_step(id("x"))],
        ),
    ]);
    assert_eq!(
        real(&env.eval(&handler_sees_partial_mutation).unwrap()),
        2.0
    );

    let handler_error_propagates = program(vec![try_step(
        vec![expr_step(id("missing"))],
        vec![expr_step(bin(BinOp::Div, num(1.0), num(0.0)))],
    )]);
    assert_eq!(
        env.eval(&handler_error_propagates),
        Err(ValueError::DivisionByZero)
    );

    let return_not_caught = program(vec![
        try_step(
            vec![ProgramStep::Return(num(7.0))],
            vec![ProgramStep::Return(num(9.0))],
        ),
        expr_step(num(0.0)),
    ]);
    assert_eq!(real(&env.eval(&return_not_caught).unwrap()), 7.0);

    let break_through_try = program(vec![
        assign("s", num(0.0)),
        for_step(
            "i",
            range(num(1.0), num(5.0)),
            vec![try_step(
                vec![
                    if_step(
                        cmp(CompareOp::Eq, id("i"), num(3.0)),
                        vec![ProgramStep::Break],
                        Vec::new(),
                        None,
                    ),
                    assign("s", bin(BinOp::Add, id("s"), id("i"))),
                ],
                vec![assign("s", num(999.0))],
            )],
        ),
        expr_step(id("s")),
    ]);
    assert_eq!(real(&env.eval(&break_through_try).unwrap()), 3.0);

    env.define("bad", Value::Error(Box::new(ValueError::DivisionByZero)));
    let error_sentinel = program(vec![try_step(
        vec![expr_step(id("bad"))],
        vec![expr_step(num(55.0))],
    )]);
    assert_eq!(real(&env.eval(&error_sentinel).unwrap()), 55.0);
}

#[test]
fn multi_step_function_algorithms_work_with_loops_and_conditionals() {
    let mut env = Environment::new();
    define_fn(
        &mut env,
        "sum_to",
        &["n"],
        program(vec![
            assign("s", num(0.0)),
            for_step(
                "i",
                range(num(1.0), id("n")),
                vec![assign("s", bin(BinOp::Add, id("s"), id("i")))],
            ),
            ProgramStep::Return(id("s")),
        ]),
    );
    assert_eq!(
        real(&env.eval(&call("sum_to", vec![num(10.0)])).unwrap()),
        55.0
    );

    define_fn(
        &mut env,
        "gcd",
        &["a", "b"],
        program(vec![
            while_step(
                cmp(CompareOp::Ne, id("b"), num(0.0)),
                vec![
                    assign("t", id("b")),
                    assign("b", call("mod", vec![id("a"), id("b")])),
                    assign("a", id("t")),
                ],
            ),
            ProgramStep::Return(id("a")),
        ]),
    );
    assert_eq!(
        real(&env.eval(&call("gcd", vec![num(48.0), num(18.0)])).unwrap()),
        6.0
    );

    define_fn(
        &mut env,
        "sign_step",
        &["x"],
        program(vec![if_step(
            cmp(CompareOp::Lt, id("x"), num(0.0)),
            vec![ProgramStep::Return(num(-1.0))],
            vec![ConditionalBranch::else_if(
                cmp(CompareOp::Eq, id("x"), num(0.0)),
                vec![ProgramStep::Return(num(0.0))],
            )],
            Some(vec![ProgramStep::Return(num(1.0))]),
        )]),
    );
    assert_eq!(
        real(&env.eval(&call("sign_step", vec![num(-3.0)])).unwrap()),
        -1.0
    );
    assert_eq!(
        real(&env.eval(&call("sign_step", vec![num(0.0)])).unwrap()),
        0.0
    );
    assert_eq!(
        real(&env.eval(&call("sign_step", vec![num(4.0)])).unwrap()),
        1.0
    );
}

#[test]
fn infinite_loops_terminate_with_deterministic_step_budget_and_recursion_limit() {
    assert_eq!(MAX_PROGRAM_STEPS, 1_000_000);
    let mut env = Environment::new();
    assert_eq!(env.max_program_steps(), MAX_PROGRAM_STEPS);
    env.set_max_program_steps(250);
    assert_eq!(env.max_program_steps(), 250);
    assert_eq!(
        Environment::new()
            .with_max_program_steps(12)
            .max_program_steps(),
        12
    );

    let infinite_while = program(vec![while_step(boolean(true), Vec::new())]);
    assert_eq!(
        env.eval(&infinite_while),
        Err(ValueError::ProgramStepLimitExceeded { limit: 250 })
    );

    let infinite_while_continue =
        program(vec![while_step(boolean(true), vec![ProgramStep::Continue])]);
    assert_eq!(
        env.eval(&infinite_while_continue),
        Err(ValueError::ProgramStepLimitExceeded { limit: 250 })
    );

    let budget_not_swallowed_by_try = program(vec![try_step(
        vec![while_step(boolean(true), Vec::new())],
        vec![expr_step(num(0.0))],
    )]);
    assert_eq!(
        env.eval(&budget_not_swallowed_by_try),
        Err(ValueError::ProgramStepLimitExceeded { limit: 250 })
    );

    let mut recursion_env = Environment::new();
    define_fn(
        &mut recursion_env,
        "down",
        &["n"],
        program(vec![
            if_step(
                cmp(CompareOp::Le, id("n"), num(0.0)),
                vec![ProgramStep::Return(num(0.0))],
                Vec::new(),
                None,
            ),
            ProgramStep::Return(call("down", vec![bin(BinOp::Sub, id("n"), num(1.0))])),
        ]),
    );
    assert_eq!(
        recursion_env.eval(&call("down", vec![num(300.0)])),
        Err(ValueError::RecursionLimitExceeded {
            name: "down".into(),
            limit: MAX_CALL_DEPTH,
        })
    );

    let recursion_not_swallowed_by_try = program(vec![try_step(
        vec![expr_step(call("down", vec![num(300.0)]))],
        vec![expr_step(num(0.0))],
    )]);
    assert_eq!(
        recursion_env.eval(&recursion_not_swallowed_by_try),
        Err(ValueError::RecursionLimitExceeded {
            name: "down".into(),
            limit: MAX_CALL_DEPTH,
        })
    );

    let break_not_swallowed_by_try = program(vec![try_step(
        vec![ProgramStep::Break],
        vec![expr_step(num(1.0))],
    )]);
    assert_eq!(
        env.eval(&break_not_swallowed_by_try),
        Err(ValueError::ControlFlowOutsideLoop { keyword: "break" })
    );
}

#[test]
fn nested_loops_propagate_break_continue_and_return() {
    let env = Environment::new();

    let nested_break = program(vec![
        assign("s", num(0.0)),
        for_step(
            "i",
            range(num(1.0), num(3.0)),
            vec![for_step(
                "j",
                range(num(1.0), num(3.0)),
                vec![
                    if_step(
                        cmp(CompareOp::Eq, id("j"), num(2.0)),
                        vec![ProgramStep::Break],
                        Vec::new(),
                        None,
                    ),
                    assign(
                        "s",
                        bin(BinOp::Add, id("s"), bin(BinOp::Mul, id("i"), id("j"))),
                    ),
                ],
            )],
        ),
        expr_step(id("s")),
    ]);
    assert_eq!(real(&env.eval(&nested_break).unwrap()), 6.0);

    let nested_continue = program(vec![
        assign("s", num(0.0)),
        for_step(
            "i",
            range(num(1.0), num(2.0)),
            vec![for_step(
                "j",
                range(num(1.0), num(3.0)),
                vec![
                    if_step(
                        cmp(CompareOp::Eq, id("i"), num(2.0)),
                        vec![ProgramStep::Continue],
                        Vec::new(),
                        None,
                    ),
                    assign("s", bin(BinOp::Add, id("s"), id("j"))),
                ],
            )],
        ),
        expr_step(id("s")),
    ]);
    assert_eq!(real(&env.eval(&nested_continue).unwrap()), 6.0);

    let nested_return = program(vec![
        for_step(
            "i",
            range(num(1.0), num(3.0)),
            vec![for_step(
                "j",
                range(num(1.0), num(3.0)),
                vec![if_step(
                    cmp(CompareOp::Eq, bin(BinOp::Mul, id("i"), id("j")), num(4.0)),
                    vec![ProgramStep::Return(bin(
                        BinOp::Add,
                        bin(BinOp::Mul, id("i"), num(10.0)),
                        id("j"),
                    ))],
                    Vec::new(),
                    None,
                )],
            )],
        ),
        ProgramStep::Return(num(0.0)),
    ]);
    assert_eq!(real(&env.eval(&nested_return).unwrap()), 22.0);
}

#[test]
fn recursive_program_functions_and_nested_program_returns_are_scoped() {
    let mut env = Environment::new();
    define_fn(
        &mut env,
        "fact_prog",
        &["n"],
        program(vec![
            if_step(
                cmp(CompareOp::Le, id("n"), num(1.0)),
                vec![ProgramStep::Return(num(1.0))],
                Vec::new(),
                None,
            ),
            assign(
                "r",
                call("fact_prog", vec![bin(BinOp::Sub, id("n"), num(1.0))]),
            ),
            ProgramStep::Return(bin(BinOp::Mul, id("r"), id("n"))),
        ]),
    );
    assert_eq!(
        real(&env.eval(&call("fact_prog", vec![num(5.0)])).unwrap()),
        120.0
    );
    assert_eq!(
        real(&env.eval(&call("fact_prog", vec![num(0.0)])).unwrap()),
        1.0
    );

    let nested_return_value = program(vec![
        assign("x", program(vec![ProgramStep::Return(num(7.0))])),
        expr_step(id("x")),
        expr_step(num(9.0)),
    ]);
    assert_eq!(real(&env.eval(&nested_return_value).unwrap()), 9.0);
}

#[test]
fn local_element_assignment_creates_and_grows_arrays_with_units() {
    let env = Environment::new();
    let meters = |value: f64| bin(BinOp::Mul, num(value), id("m"));

    let create_unit_vector = program(vec![
        assign_index(index(id("v"), vec![num(2.0)]), meters(3.0)),
        expr_step(call("sum", vec![id("v")])),
    ]);
    let result = env.eval(&create_unit_vector).unwrap();
    let Value::Quantity(quantity) = result else {
        panic!("expected quantity, got {result:?}");
    };
    assert_eq!(real(&Value::Number(quantity.value)), 3.0);
    assert_eq!(quantity.dim, Dimension::LENGTH);

    let create_unit_matrix = program(vec![
        assign_index(index(id("A"), vec![num(1.0), num(1.0)]), meters(2.0)),
        expr_step(id("A")),
    ]);
    let result = env.eval(&create_unit_matrix).unwrap();
    let Value::Matrix(matrix) = result else {
        panic!("expected matrix, got {result:?}");
    };
    assert_eq!((matrix.rows, matrix.cols), (2, 2));
    let magnitudes: Vec<f64> = matrix
        .data
        .iter()
        .map(|element| match element {
            Value::Quantity(quantity) => {
                assert_eq!(quantity.dim, Dimension::LENGTH);
                real(&Value::Number(quantity.value))
            }
            other => panic!("expected quantity element, got {other:?}"),
        })
        .collect();
    assert_eq!(magnitudes, vec![0.0, 0.0, 0.0, 2.0]);

    let mut env = Environment::new();
    define(&mut env, "v", vector(vec![meters(1.0), meters(2.0)]));
    let grow_global_copy = program(vec![
        assign_index(index(id("v"), vec![num(3.0)]), meters(4.0)),
        expr_step(call("sum", vec![id("v")])),
    ]);
    let result = env.eval(&grow_global_copy).unwrap();
    let Value::Quantity(quantity) = result else {
        panic!("expected quantity, got {result:?}");
    };
    assert_eq!(real(&Value::Number(quantity.value)), 7.0);
    let global = match env.eval(&id("v")).unwrap() {
        Value::Vector(items) => items,
        other => panic!("expected global vector, got {other:?}"),
    };
    assert_eq!(global.len(), 2);
    for (element, expected) in global.iter().zip([1.0, 2.0]) {
        let Value::Quantity(quantity) = element else {
            panic!("expected global quantity, got {element:?}");
        };
        assert_eq!(real(&Value::Number(quantity.value)), expected);
    }
}
