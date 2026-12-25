//! Tests for 3D plot data builtins `CreateMesh` and `CreateSpace`.

use mathcrab_core::{BinOp, Environment, Expr, Statement, Value, ValueError};

fn num(value: f64) -> Expr {
    Expr::Number(value)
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

fn define_fn(env: &mut Environment, name: &str, params: &[&str], body: Expr) {
    env.exec(&Statement::DefineFunction {
        name: name.to_string(),
        params: params.iter().map(|p| (*p).to_string()).collect(),
        body,
    })
    .expect("define function");
}

fn define(env: &mut Environment, name: &str, expr: Expr) -> Result<Value, ValueError> {
    env.exec(&Statement::Define {
        name: name.to_string(),
        expr,
    })
}

fn nested(env: &Environment, name: &str) -> Vec<Value> {
    match env.get(name) {
        Some(Value::Vector(items)) => items.clone(),
        other => panic!("expected vector for {name}, got {other:?}"),
    }
}

fn matrix_values(value: &Value) -> (usize, usize, Vec<Value>) {
    match value {
        Value::Matrix(matrix) => (matrix.rows, matrix.cols, matrix.data.clone()),
        other => panic!("expected matrix, got {other:?}"),
    }
}

fn real(value: &Value) -> f64 {
    match value {
        Value::Number(number) => number.re(),
        other => panic!("expected number, got {other:?}"),
    }
}

#[test]
fn create_mesh_scalar_function_and_grid_options() {
    let mut env = Environment::new();
    define_fn(
        &mut env,
        "z",
        &["u", "v"],
        binary(BinOp::Add, ident("u"), ident("v")),
    );
    define(
        &mut env,
        "mesh_default",
        call("CreateMesh", vec![ident("z")]),
    )
    .unwrap();
    define(
        &mut env,
        "mesh_grid",
        call("CreateMesh", vec![ident("z"), num(2.0), num(3.0)]),
    )
    .unwrap();
    define(
        &mut env,
        "mesh_ranges",
        call(
            "CreateMesh",
            vec![
                ident("z"),
                num(0.0),
                num(1.0),
                num(0.0),
                num(2.0),
                num(3.0),
                num(4.0),
            ],
        ),
    )
    .unwrap();

    let default = nested(&env, "mesh_default");
    assert_eq!(default.len(), 3);
    let (rows, cols, xs) = matrix_values(&default[0]);
    assert_eq!((rows, cols), (20, 20));
    assert_eq!(real(&xs[0]), -5.0);
    assert_eq!(real(&xs[(rows - 1) * cols]), 5.0);
    let (_, _, ys) = matrix_values(&default[1]);
    assert_eq!(real(&ys[0]), -5.0);
    assert_eq!(real(&ys[cols - 1]), 5.0);
    let (_, _, zs) = matrix_values(&default[2]);
    assert!((real(&zs[0]) - (-10.0)).abs() < 1e-12);
    assert!((real(&zs[zs.len() - 1]) - 10.0).abs() < 1e-12);

    let grid = nested(&env, "mesh_grid");
    let (rows, cols, _) = matrix_values(&grid[0]);
    assert_eq!((rows, cols), (2, 3));

    let ranges = nested(&env, "mesh_ranges");
    let (rows, cols, xs) = matrix_values(&ranges[0]);
    assert_eq!((rows, cols), (3, 4));
    assert_eq!(real(&xs[0]), 0.0);
    assert_eq!(real(&xs[(rows - 1) * cols]), 1.0);
    let (_, _, ys) = matrix_values(&ranges[1]);
    assert_eq!(real(&ys[0]), 0.0);
    assert_eq!(real(&ys[cols - 1]), 2.0);
    let (_, _, zs) = matrix_values(&ranges[2]);
    assert!((real(&zs[2 * 4 + 3]) - 3.0).abs() < 1e-12);
}

#[test]
fn create_mesh_vector_function_and_three_functions() {
    let mut env = Environment::new();
    define_fn(
        &mut env,
        "saddle",
        &["u", "v"],
        Expr::Vector(vec![
            ident("u"),
            ident("v"),
            binary(
                BinOp::Sub,
                binary(BinOp::Pow, ident("u"), num(2.0)),
                binary(BinOp::Pow, ident("v"), num(2.0)),
            ),
        ]),
    );
    define_fn(
        &mut env,
        "fx",
        &["u", "v"],
        binary(BinOp::Mul, ident("u"), num(2.0)),
    );
    define_fn(
        &mut env,
        "fy",
        &["u", "v"],
        binary(BinOp::Mul, ident("v"), num(3.0)),
    );
    define_fn(
        &mut env,
        "fz",
        &["u", "v"],
        binary(BinOp::Add, ident("u"), ident("v")),
    );
    define(
        &mut env,
        "vec_mesh",
        call(
            "CreateMesh",
            vec![
                ident("saddle"),
                num(0.0),
                num(1.0),
                num(0.0),
                num(1.0),
                num(2.0),
                num(2.0),
            ],
        ),
    )
    .unwrap();
    define(
        &mut env,
        "three_mesh",
        call(
            "CreateMesh",
            vec![
                ident("fx"),
                ident("fy"),
                ident("fz"),
                num(0.0),
                num(1.0),
                num(0.0),
                num(1.0),
                num(2.0),
                num(2.0),
            ],
        ),
    )
    .unwrap();

    let vec_mesh = nested(&env, "vec_mesh");
    let (_, _, xs) = matrix_values(&vec_mesh[0]);
    let (_, _, ys) = matrix_values(&vec_mesh[1]);
    let (_, _, zs) = matrix_values(&vec_mesh[2]);
    assert_eq!(real(&xs[3]), 1.0);
    assert_eq!(real(&ys[3]), 1.0);
    assert_eq!(real(&zs[3]), 0.0);
    assert_eq!(real(&zs[1]), -1.0);

    let three = nested(&env, "three_mesh");
    let (_, _, xs) = matrix_values(&three[0]);
    let (_, _, ys) = matrix_values(&three[1]);
    let (_, _, zs) = matrix_values(&three[2]);
    assert_eq!(real(&xs[3]), 2.0);
    assert_eq!(real(&ys[3]), 3.0);
    assert_eq!(real(&zs[3]), 2.0);
}

#[test]
fn create_space_scalar_vector_and_three_functions() {
    let mut env = Environment::new();
    define_fn(
        &mut env,
        "z",
        &["t"],
        binary(BinOp::Pow, ident("t"), num(2.0)),
    );
    define_fn(
        &mut env,
        "helix",
        &["t"],
        Expr::Vector(vec![
            call("cos", vec![ident("t")]),
            call("sin", vec![ident("t")]),
            ident("t"),
        ]),
    );
    define_fn(
        &mut env,
        "fx",
        &["t"],
        binary(BinOp::Mul, num(2.0), ident("t")),
    );
    define_fn(
        &mut env,
        "fy",
        &["t"],
        binary(BinOp::Mul, num(3.0), ident("t")),
    );
    define_fn(&mut env, "fz", &["t"], Expr::Neg(Box::new(ident("t"))));
    define(
        &mut env,
        "scalar_space",
        call(
            "CreateSpace",
            vec![ident("z"), num(0.0), num(2.0), num(3.0)],
        ),
    )
    .unwrap();
    define(
        &mut env,
        "vec_space",
        call(
            "CreateSpace",
            vec![
                ident("helix"),
                num(0.0),
                binary(BinOp::Mul, num(2.0), ident("pi")),
                num(5.0),
            ],
        ),
    )
    .unwrap();
    define(
        &mut env,
        "three_space",
        call(
            "CreateSpace",
            vec![
                ident("fx"),
                ident("fy"),
                ident("fz"),
                num(0.0),
                num(1.0),
                num(3.0),
            ],
        ),
    )
    .unwrap();

    let scalar = nested(&env, "scalar_space");
    assert_eq!(scalar.len(), 3);
    for series in &scalar {
        let Value::Vector(items) = series else {
            panic!("expected coordinate vector");
        };
        assert_eq!(items.len(), 3);
    }
    let Value::Vector(xs) = &scalar[0] else {
        unreachable!()
    };
    let Value::Vector(ys) = &scalar[1] else {
        unreachable!()
    };
    let Value::Vector(zs) = &scalar[2] else {
        unreachable!()
    };
    assert_eq!(real(&xs[0]), 0.0);
    assert_eq!(real(&xs[2]), 2.0);
    assert_eq!(real(&ys[1]), 1.0);
    assert_eq!(real(&zs[2]), 4.0);

    let helix = nested(&env, "vec_space");
    let Value::Vector(xs) = &helix[0] else {
        unreachable!()
    };
    assert_eq!(xs.len(), 5);
    assert!((real(&xs[4]) - 1.0).abs() < 1e-12);
    let Value::Vector(zs) = &helix[2] else {
        unreachable!()
    };
    assert!((real(&zs[4]) - std::f64::consts::TAU).abs() < 1e-12);

    let three = nested(&env, "three_space");
    let Value::Vector(xs) = &three[0] else {
        unreachable!()
    };
    let Value::Vector(ys) = &three[1] else {
        unreachable!()
    };
    let Value::Vector(zs) = &three[2] else {
        unreachable!()
    };
    assert_eq!(real(&xs[2]), 2.0);
    assert_eq!(real(&ys[2]), 3.0);
    assert_eq!(real(&zs[2]), -1.0);
}

#[test]
fn create_mesh_and_space_validate_arguments() {
    let mut env = Environment::new();
    define_fn(&mut env, "f", &["x"], ident("x"));
    define_fn(
        &mut env,
        "g",
        &["u", "v"],
        binary(BinOp::Add, ident("u"), ident("v")),
    );
    assert!(
        define(
            &mut env,
            "bad_space",
            call("CreateSpace", vec![ident("g"), num(1.0)])
        )
        .is_err()
    );
    assert!(
        define(
            &mut env,
            "bad_mesh",
            call("CreateMesh", vec![ident("f"), num(2.0)])
        )
        .is_err()
    );
    assert!(
        define(
            &mut env,
            "bad_count",
            call("CreateMesh", vec![ident("g"), num(1.0), num(2.0)])
        )
        .is_err()
    );
    assert!(
        define(
            &mut env,
            "bad_len",
            call("CreateMesh", vec![ident("g"), num(2.0), num(3.0), num(4.0)])
        )
        .is_err()
    );
    assert!(
        define(
            &mut env,
            "bad_range",
            call(
                "CreateMesh",
                vec![
                    ident("g"),
                    num(1.0),
                    num(1.0),
                    num(0.0),
                    num(1.0),
                    num(2.0),
                    num(2.0)
                ]
            )
        )
        .is_err()
    );
    assert!(
        define(
            &mut env,
            "bad_arity",
            call("CreateSpace", vec![ident("g"), num(2.0)])
        )
        .is_err()
    );
}

#[test]
fn create_mesh_and_space_accept_column_matrix_vectors() {
    let mut env = Environment::new();
    define_fn(
        &mut env,
        "mesh_col",
        &["u", "v"],
        Expr::Matrix {
            rows: 3,
            cols: 1,
            data: vec![
                ident("v"),
                ident("u"),
                binary(BinOp::Add, ident("u"), ident("v")),
            ],
        },
    );
    define_fn(
        &mut env,
        "space_col",
        &["t"],
        Expr::Matrix {
            rows: 3,
            cols: 1,
            data: vec![
                call("cos", vec![ident("t")]),
                call("sin", vec![ident("t")]),
                ident("t"),
            ],
        },
    );
    define(
        &mut env,
        "mesh",
        call(
            "CreateMesh",
            vec![
                ident("mesh_col"),
                num(0.0),
                num(1.0),
                num(0.0),
                num(1.0),
                num(2.0),
                num(2.0),
            ],
        ),
    )
    .unwrap();
    let mesh = nested(&env, "mesh");
    let (_, _, xs) = matrix_values(&mesh[0]);
    let (_, _, ys) = matrix_values(&mesh[1]);
    let (_, _, zs) = matrix_values(&mesh[2]);
    // Row-major (u, v): index 3 is (u=1, v=1) -> x=v=1, y=u=1, z=2.
    assert_eq!(real(&xs[3]), 1.0);
    assert_eq!(real(&ys[3]), 1.0);
    assert_eq!(real(&zs[3]), 2.0);

    define(
        &mut env,
        "space",
        call(
            "CreateSpace",
            vec![ident("space_col"), num(0.0), num(1.0), num(3.0)],
        ),
    )
    .unwrap();
    let space = nested(&env, "space");
    assert_eq!(space.len(), 3);
    let Value::Vector(xs) = &space[0] else {
        panic!("expected x coordinate vector");
    };
    let Value::Vector(ys) = &space[1] else {
        panic!("expected y coordinate vector");
    };
    let Value::Vector(zs) = &space[2] else {
        panic!("expected z coordinate vector");
    };
    assert_eq!((xs.len(), ys.len(), zs.len()), (3, 3, 3));
    assert!((real(&xs[2]) - 1.0_f64.cos()).abs() < 1e-12);
    assert!((real(&ys[2]) - 1.0_f64.sin()).abs() < 1e-12);
    assert_eq!(real(&zs[2]), 1.0);
}
