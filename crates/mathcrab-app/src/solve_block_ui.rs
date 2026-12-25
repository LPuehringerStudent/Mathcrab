//! Pure solve-block UI model wired to `mathcrab-core::solvers`.
//!
//! A Mathcad solve block is a visual container with three sections (`Guess
//! Values`, `Constraints`, `Solver`). This module extracts those sections from
//! the persisted [`SolveBlock`] region and executes the solve with the shared
//! evaluator in `mathcrab-document::solve_block`, using the worksheet's `TOL`
//! and `CTOL` from the supplied [`mathcrab_core::Environment`].
//!
//! Reference:
//! `managed/Ptc.Controls.SolveBlock/Ptc.Controls/SolveBlockModel.cs` defines
//! the three fixed sections (`GuessValuesSectionIndex = 0`,
//! `ConstraintSectionIndex = 1`, `SolverSectionIndex = 2`) and their labels.

use mathcrab_core::{Expr, FormatOptions, NameLabel, Statement};
use mathcrab_document::{RegionKind, SolveBlock, SolveBlockRole};
use mathcrab_render::to_text;

pub use mathcrab_document::solve_block::{
    Shown, SolveBlockEvaluation, SolveBlockSections, bind_solution, is_solve_block_region,
    role_label,
};

/// Extract display source lines for the three solve-block sections.
pub fn collect_sections(block: &SolveBlock) -> SolveBlockSections {
    let mut sections = SolveBlockSections::default();
    for child in &block.children {
        let source = match &child.region.kind {
            RegionKind::Math(statement) => to_text(statement),
            RegionKind::Text(text) => text.clone(),
            _ => String::new(),
        };
        match child.role {
            SolveBlockRole::Guess => sections.guesses.push(source),
            SolveBlockRole::Constraint => sections.constraints.push(source),
            SolveBlockRole::Solver => sections.solver = Some(source),
        }
    }
    sections
}

/// Statements that define and use the same names as the block does, for the
/// order of calculation.
pub fn dependency_statements(block: &SolveBlock) -> Vec<Statement> {
    let mut expressions = Vec::new();
    // Names that belong to the block: guesses and unknown functions.
    let mut own: Vec<String> = Vec::new();
    let mut defined: Vec<String> = Vec::new();
    for child in &block.children {
        let RegionKind::Math(statement) = &child.region.kind else {
            continue;
        };
        if child.region.disable_calc {
            continue;
        }
        let statement = statement.base();
        match (child.role, statement) {
            (SolveBlockRole::Guess, Statement::DefineFunction { name, params, body }) => {
                own.push(name.clone());
                own.extend(params.iter().cloned());
                expressions.push(body.clone());
            }
            (_, statement) => {
                for name in statement.defined_names() {
                    match child.role {
                        SolveBlockRole::Solver => defined.push(name.to_string()),
                        _ => own.push(name.to_string()),
                    }
                }
                expressions.push(statement.expr().clone());
            }
        }
        if child.role == SolveBlockRole::Solver
            && let Expr::Call { args, .. } = statement.expr()
        {
            let solved = solved_names(args);
            if mathcrab_core::is_differential_block_call(statement.expr()) {
                own.extend(differential_names(args));
            }
            defined.extend(solved);
        }
    }
    let base = |name: &str| NameLabel::base(name).to_string();
    // Everything that is not a name of the block is taken from outside. A
    // function without the block's names as parameters states just that.
    let mut params: Vec<String> = own.iter().chain(&defined).map(|name| base(name)).collect();
    let spelled: Vec<String> = crate::dependency::expression_names(&expressions)
        .into_iter()
        .filter(|name| {
            let name = NameLabel::base(name);
            let function = name.trim_end_matches(['\'', '′', '″', '‴']);
            let stem = function.rsplit_once('_').map_or(function, |(stem, _)| stem);
            [function, stem]
                .iter()
                .any(|name| defined.iter().any(|unknown| base(unknown) == *name))
        })
        .collect();
    params.extend(spelled);
    params.sort();
    params.dedup();
    let mut statements = vec![Statement::DefineFunction {
        name: "__solve_block".to_string(),
        params,
        body: Expr::Vector(expressions),
    }];
    defined.sort();
    defined.dedup();
    statements.extend(defined.into_iter().map(|name| Statement::Define {
        name,
        expr: Expr::Number(0.0),
    }));
    statements
}

/// Names of the variables or functions a solver call solves for.
fn solved_names(args: &[Expr]) -> Vec<String> {
    let mut names = Vec::new();
    for arg in args {
        match arg {
            Expr::Ident(name) | Expr::Call { name, .. } => names.push(name.clone()),
            Expr::Vector(items) | Expr::Matrix { data: items, .. } => {
                names.extend(solved_names(items));
            }
            _ => {}
        }
    }
    names
}

/// Unknown functions of `Odesolve` or `Pdesolve` and the names of their
/// variables.
fn differential_names(args: &[Expr]) -> Vec<String> {
    let mut names = Vec::new();
    let functions = match args.first() {
        Some(Expr::Vector(items) | Expr::Matrix { data: items, .. }) => items.as_slice(),
        Some(single) => std::slice::from_ref(single),
        None => &[],
    };
    names.extend(solved_names(functions));
    for function in functions {
        if let Expr::Call { args, .. } = function {
            names.extend(solved_names(args));
        }
    }
    names.extend(args.iter().skip(1).filter_map(|arg| match arg {
        Expr::Ident(name) => Some(name.clone()),
        _ => None,
    }));
    names
}

/// Evaluate a solve block against `env` using the shared document evaluator
/// and attach the section display sources.
///
/// `env` should carry the worksheet's `ORIGIN`, `TOL`, and `CTOL`; the
/// environment is not mutated.
pub fn evaluate_solve_block(
    block: &SolveBlock,
    env: &mathcrab_core::Environment,
    opts: &FormatOptions,
) -> Result<SolveBlockEvaluation, String> {
    let mut evaluation = mathcrab_document::solve_block::evaluate_solve_block(block, env, opts)?;
    evaluation.sections = collect_sections(block);
    Ok(evaluation)
}

#[cfg(test)]
mod tests {
    use super::*;
    use mathcrab_core::{BinOp, CompareOp, Environment, FormatOptions, format_value};
    use mathcrab_document::{Position, Region, SolveBlock, SolveBlockChild, Worksheet};

    fn math_child(id: u64, role: SolveBlockRole, statement: Statement) -> SolveBlockChild {
        SolveBlockChild {
            role,
            region: Region {
                id,
                pos: Position::default(),
                kind: RegionKind::Math(statement),
                disable_calc: false,
                show_border: false,
                optimize: false,
                display_unit: None,
                result_format: None,
                math_format: mathcrab_document::MathFormat::default(),
                tag: None,
            },
        }
    }

    fn quadratic_block() -> SolveBlock {
        SolveBlock {
            children: vec![
                math_child(
                    0,
                    SolveBlockRole::Guess,
                    Statement::Define {
                        name: "x".into(),
                        expr: Expr::Number(2.0),
                    },
                ),
                math_child(
                    1,
                    SolveBlockRole::Constraint,
                    Statement::Evaluate(Expr::Compare {
                        op: CompareOp::Eq,
                        lhs: Box::new(Expr::Binary {
                            op: BinOp::Pow,
                            lhs: Box::new(Expr::Ident("x".into())),
                            rhs: Box::new(Expr::Number(2.0)),
                        }),
                        rhs: Box::new(Expr::Number(4.0)),
                    }),
                ),
                math_child(
                    2,
                    SolveBlockRole::Solver,
                    Statement::Evaluate(Expr::Call {
                        name: "Find".into(),
                        args: vec![Expr::Ident("x".into())],
                    }),
                ),
            ],
        }
    }

    #[test]
    fn collects_three_sections_in_reference_order() {
        let sections = collect_sections(&quadratic_block());
        assert_eq!(sections.guesses.len(), 1);
        assert!(sections.guesses[0].contains("x :="));
        assert_eq!(sections.constraints.len(), 1);
        assert!(sections.constraints[0].contains("x"));
        assert_eq!(
            sections.solver.as_deref().map(|s| s.to_lowercase()),
            Some("find(x)".to_string())
        );
        assert_eq!(role_label(SolveBlockRole::Guess), "Guess Values");
        assert_eq!(role_label(SolveBlockRole::Constraint), "Constraints");
        assert_eq!(role_label(SolveBlockRole::Solver), "Solver");
    }

    #[test]
    fn finds_positive_root_with_core_solver() {
        let mut env = environment_for_solve_tests(0);
        let eval = evaluate_solve_block(&quadratic_block(), &env, &FormatOptions::default())
            .expect("solve block solves");
        assert!(eval.converged);
        assert_eq!(eval.solution.len(), 1);
        assert_eq!(eval.solution[0].0, "x");
        assert_eq!(
            format_value(&eval.solution[0].1, &FormatOptions::default()),
            "2"
        );
        assert_eq!(eval.result_text, "2");
        assert_eq!(eval.display_line(), "= 2");
        bind_solution(&mut env, &eval);
        assert!(env.get("x").is_some());
    }

    #[test]
    fn two_variable_system_and_inequality_constraints() {
        let block = SolveBlock {
            children: vec![
                math_child(
                    0,
                    SolveBlockRole::Guess,
                    Statement::Define {
                        name: "x".into(),
                        expr: Expr::Number(1.0),
                    },
                ),
                math_child(
                    1,
                    SolveBlockRole::Guess,
                    Statement::Define {
                        name: "y".into(),
                        expr: Expr::Number(1.0),
                    },
                ),
                math_child(
                    2,
                    SolveBlockRole::Constraint,
                    Statement::Evaluate(Expr::Compare {
                        op: CompareOp::Eq,
                        lhs: Box::new(Expr::Binary {
                            op: BinOp::Add,
                            lhs: Box::new(Expr::Ident("x".into())),
                            rhs: Box::new(Expr::Ident("y".into())),
                        }),
                        rhs: Box::new(Expr::Number(5.0)),
                    }),
                ),
                math_child(
                    3,
                    SolveBlockRole::Constraint,
                    Statement::Evaluate(Expr::Compare {
                        op: CompareOp::Ge,
                        lhs: Box::new(Expr::Ident("x".into())),
                        rhs: Box::new(Expr::Number(2.0)),
                    }),
                ),
                math_child(
                    4,
                    SolveBlockRole::Solver,
                    Statement::Evaluate(Expr::Call {
                        name: "Find".into(),
                        args: vec![Expr::Ident("x".into()), Expr::Ident("y".into())],
                    }),
                ),
            ],
        };
        let env = environment_for_solve_tests(0);
        let eval =
            evaluate_solve_block(&block, &env, &FormatOptions::default()).expect("system solves");
        assert_eq!(eval.solution.len(), 2);
        let x = format_value(&eval.solution[0].1, &FormatOptions::default())
            .parse::<f64>()
            .unwrap();
        let y = format_value(&eval.solution[1].1, &FormatOptions::default())
            .parse::<f64>()
            .unwrap();
        assert!((x + y - 5.0).abs() < 1e-3, "x={x} y={y}");
        assert!(x >= 2.0 - 1e-3, "x={x}");
    }

    #[test]
    fn minimize_objective_uses_core_optimizer() {
        let block = SolveBlock {
            children: vec![
                math_child(
                    0,
                    SolveBlockRole::Guess,
                    Statement::Define {
                        name: "x".into(),
                        expr: Expr::Number(3.0),
                    },
                ),
                math_child(
                    1,
                    SolveBlockRole::Solver,
                    Statement::Evaluate(Expr::Call {
                        name: "Minimize".into(),
                        args: vec![
                            Expr::Binary {
                                op: BinOp::Pow,
                                lhs: Box::new(Expr::Binary {
                                    op: BinOp::Sub,
                                    lhs: Box::new(Expr::Ident("x".into())),
                                    rhs: Box::new(Expr::Number(2.0)),
                                }),
                                rhs: Box::new(Expr::Number(2.0)),
                            },
                            Expr::Ident("x".into()),
                        ],
                    }),
                ),
            ],
        };
        let env = environment_for_solve_tests(0);
        let eval = evaluate_solve_block(&block, &env, &FormatOptions::default()).unwrap();
        assert!(eval.converged);
        let x = format_value(&eval.solution[0].1, &FormatOptions::default())
            .parse::<f64>()
            .unwrap();
        assert!((x - 2.0).abs() < 1e-3, "x={x}");
    }

    #[test]
    fn missing_solver_or_guess_reports_clean_errors() {
        let block = SolveBlock { children: vec![] };
        let env = environment_for_solve_tests(0);
        let error = evaluate_solve_block(&block, &env, &FormatOptions::default()).unwrap_err();
        assert!(error.contains("no solver region"), "{error}");

        let no_guess = SolveBlock {
            children: vec![math_child(
                0,
                SolveBlockRole::Solver,
                Statement::Evaluate(Expr::Call {
                    name: "Find".into(),
                    args: vec![Expr::Ident("x".into())],
                }),
            )],
        };
        let error = evaluate_solve_block(&no_guess, &env, &FormatOptions::default()).unwrap_err();
        assert!(error.contains("no guess value"), "{error}");
    }

    #[test]
    fn maximize_minerr_and_odesolve_solvers_work() {
        let env = environment_for_solve_tests(0);
        let opts = FormatOptions::default();

        let maximize = SolveBlock {
            children: vec![
                math_child(
                    0,
                    SolveBlockRole::Guess,
                    Statement::Define {
                        name: "x".into(),
                        expr: Expr::Number(0.0),
                    },
                ),
                math_child(
                    1,
                    SolveBlockRole::Solver,
                    Statement::Evaluate(Expr::Call {
                        name: "Maximize".into(),
                        args: vec![
                            Expr::Binary {
                                op: BinOp::Sub,
                                lhs: Box::new(Expr::Number(1.0)),
                                rhs: Box::new(Expr::Binary {
                                    op: BinOp::Pow,
                                    lhs: Box::new(Expr::Binary {
                                        op: BinOp::Sub,
                                        lhs: Box::new(Expr::Ident("x".into())),
                                        rhs: Box::new(Expr::Number(2.0)),
                                    }),
                                    rhs: Box::new(Expr::Number(2.0)),
                                }),
                            },
                            Expr::Ident("x".into()),
                        ],
                    }),
                ),
            ],
        };
        let eval = evaluate_solve_block(&maximize, &env, &opts).expect("maximize solves");
        let x = format_value(&eval.solution[0].1, &opts)
            .parse::<f64>()
            .unwrap();
        assert!((x - 2.0).abs() < 1e-3, "{x}");

        let minerr = SolveBlock {
            children: vec![
                math_child(
                    0,
                    SolveBlockRole::Guess,
                    Statement::Define {
                        name: "x".into(),
                        expr: Expr::Number(0.0),
                    },
                ),
                math_child(
                    1,
                    SolveBlockRole::Constraint,
                    Statement::Evaluate(Expr::Compare {
                        op: CompareOp::Eq,
                        lhs: Box::new(Expr::Ident("x".into())),
                        rhs: Box::new(Expr::Number(1.0)),
                    }),
                ),
                math_child(
                    2,
                    SolveBlockRole::Constraint,
                    Statement::Evaluate(Expr::Compare {
                        op: CompareOp::Eq,
                        lhs: Box::new(Expr::Ident("x".into())),
                        rhs: Box::new(Expr::Number(2.0)),
                    }),
                ),
                math_child(
                    3,
                    SolveBlockRole::Solver,
                    Statement::Evaluate(Expr::Call {
                        name: "Minerr".into(),
                        args: vec![Expr::Ident("x".into())],
                    }),
                ),
            ],
        };
        let eval = evaluate_solve_block(&minerr, &env, &opts).expect("minerr solves");
        assert!(eval.converged);
        let x = format_value(&eval.solution[0].1, &opts)
            .parse::<f64>()
            .unwrap();
        assert!((x - 1.5).abs() < 1e-2, "{x}");

        let ode_guess = math_child(
            0,
            SolveBlockRole::Guess,
            Statement::DefineFunction {
                name: "D".into(),
                params: vec!["x".into(), "y".into()],
                body: Expr::Neg(Box::new(Expr::Ident("y".into()))),
            },
        );
        let ode_call = Expr::Call {
            name: "Odesolve".into(),
            args: vec![
                Expr::Number(1.0),
                Expr::Number(0.0),
                Expr::Number(1.0),
                Expr::Number(10.0),
                Expr::Ident("D".into()),
            ],
        };
        let ode_eval = SolveBlock {
            children: vec![
                ode_guess.clone(),
                math_child(
                    1,
                    SolveBlockRole::Solver,
                    Statement::Evaluate(ode_call.clone()),
                ),
            ],
        };
        let eval = evaluate_solve_block(&ode_eval, &env, &opts).expect("odesolve evaluates");
        assert_eq!(eval.result_text, "solution(t)");
        assert!(eval.solution.is_empty());

        let ode_define = SolveBlock {
            children: vec![
                ode_guess,
                math_child(
                    1,
                    SolveBlockRole::Solver,
                    Statement::Define {
                        name: "y".into(),
                        expr: ode_call,
                    },
                ),
            ],
        };
        let eval = evaluate_solve_block(&ode_define, &env, &opts).expect("odesolve define");
        let mut downstream = env.clone();
        bind_solution(&mut downstream, &eval);
        let value = downstream
            .eval(&Expr::Call {
                name: "y".into(),
                args: vec![Expr::Number(0.5)],
            })
            .expect("bound Odesolve function");
        let numeric = format_value(&value, &opts).parse::<f64>().unwrap();
        assert!((numeric - (-0.5_f64).exp()).abs() < 1e-3, "{numeric}");
    }

    #[test]
    fn environment_is_send_and_sync_for_solver_closures() {
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<Environment>();
    }

    #[test]
    fn solve_block_region_is_detected() {
        let mut ws = Worksheet::new("sb");
        let id = ws.add(
            Position::default(),
            RegionKind::SolveBlock(SolveBlock { children: vec![] }),
        );
        assert!(is_solve_block_region(ws.region(id).unwrap()));
    }

    fn environment_for_solve_tests(origin: i32) -> Environment {
        let mut env = Environment::new();
        env.set_origin(i64::from(origin));
        env
    }
}
