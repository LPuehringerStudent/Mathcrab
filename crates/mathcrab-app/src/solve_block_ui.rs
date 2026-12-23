//! Pure solve-block UI model wired to `mathcrab-core::solvers`.
//!
//! A Mathcad solve block is a visual container with three sections (`Guess
//! Values`, `Constraints`, `Solver`). This module extracts those sections from
//! the persisted [`SolveBlock`] region and executes the solve with
//! [`mathcrab_core::solvers::solve_block()`] using the worksheet's `TOL` and
//! `CTOL` from the supplied [`Environment`].
//!
//! Reference:
//! `managed/Ptc.Controls.SolveBlock/Ptc.Controls/SolveBlockModel.cs` defines
//! the three fixed sections (`GuessValuesSectionIndex = 0`,
//! `ConstraintSectionIndex = 1`, `SolverSectionIndex = 2`) and their labels.

use std::sync::Arc;

use mathcrab_core::solvers::{
    SolveBlockSpec, SolveCall, SolveConstraint, SolveGuess, SolveResult, solve_block,
};
use mathcrab_core::{
    BinOp, CompareOp, Environment, Expr, FormatOptions, Statement, Value, format_value,
};
use mathcrab_document::{Region, RegionKind, SolveBlock, SolveBlockRole};
use mathcrab_render::to_text;

/// Human-readable label for a solve-block section.
pub const fn role_label(role: SolveBlockRole) -> &'static str {
    match role {
        SolveBlockRole::Guess => "Guess Values",
        SolveBlockRole::Constraint => "Constraints",
        SolveBlockRole::Solver => "Solver",
    }
}

/// Linear source strings of the three solve-block sections.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SolveBlockSections {
    /// Guess-value definition lines (`x := 2`).
    pub guesses: Vec<String>,
    /// Constraint equation/inequality lines (`x² = 4`).
    pub constraints: Vec<String>,
    /// Solver call line (`Find(x)`).
    pub solver: Option<String>,
}

/// Result of evaluating a solve block for display.
#[derive(Debug, Clone, PartialEq)]
pub struct SolveBlockEvaluation {
    /// Source lines grouped by section.
    pub sections: SolveBlockSections,
    /// Solved variables in solver variable order.
    pub solution: Vec<(String, Value)>,
    /// Formatted solution text (without leading `=`).
    pub result_text: String,
    /// Whether the solver met its convergence criteria.
    pub converged: bool,
    /// Solver iterations reported by the core.
    pub iterations: usize,
    /// Full core solve result.
    pub result: SolveResult,
}

impl SolveBlockEvaluation {
    /// Display line for the solver result (`= 2`).
    pub fn display_line(&self) -> String {
        format!("= {}", self.result_text)
    }
}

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

/// Constraint residual specification extracted from a child statement.
struct ParsedConstraint {
    kind: mathcrab_core::solvers::SolveConstraintKind,
    residual: Expr,
}

fn parse_constraint(region: &Region) -> Result<ParsedConstraint, String> {
    let RegionKind::Math(statement) = &region.kind else {
        return Err(format!(
            "constraint region {} must be a math region",
            region.id
        ));
    };
    let expr = match statement {
        Statement::Evaluate(expr) => expr,
        Statement::Define { .. }
        | Statement::GlobalDefine { .. }
        | Statement::DefineFunction { .. }
        | Statement::SymbolicEval { .. }
        | Statement::SymbolicChain { .. } => {
            return Err(format!(
                "constraint region {} must be an equation or inequality",
                region.id
            ));
        }
    };
    let wrap = |kind, lhs: &Expr, rhs: &Expr| ParsedConstraint {
        kind,
        residual: Expr::Binary {
            op: BinOp::Sub,
            lhs: Box::new(lhs.clone()),
            rhs: Box::new(rhs.clone()),
        },
    };
    match expr {
        Expr::Compare { op, lhs, rhs } => match op {
            CompareOp::Eq => Ok(wrap(
                mathcrab_core::solvers::SolveConstraintKind::Equal,
                lhs,
                rhs,
            )),
            CompareOp::Le | CompareOp::Lt => Ok(wrap(
                mathcrab_core::solvers::SolveConstraintKind::LessOrEqual,
                lhs,
                rhs,
            )),
            CompareOp::Ge | CompareOp::Gt => Ok(wrap(
                mathcrab_core::solvers::SolveConstraintKind::GreaterOrEqual,
                lhs,
                rhs,
            )),
            CompareOp::Ne => Err(format!(
                "constraint region {} uses unsupported `≠` comparison",
                region.id
            )),
        },
        other => Ok(ParsedConstraint {
            kind: mathcrab_core::solvers::SolveConstraintKind::Equal,
            residual: other.clone(),
        }),
    }
}

fn bind_guesses(env: &mut Environment, names: &[String], values: &[Value]) {
    for (name, value) in names.iter().zip(values) {
        env.define(name.clone(), value.clone());
    }
}

fn capture_constraint(
    base_env: &Environment,
    guess_names: &[String],
    parsed: ParsedConstraint,
) -> SolveConstraint {
    let base = base_env.clone();
    let names = guess_names.to_vec();
    let residual_expr = parsed.residual;
    let closure = move |values: &[Value]| {
        let mut env = base.clone();
        bind_guesses(&mut env, &names, values);
        env.eval(&residual_expr).map_err(|error| {
            mathcrab_core::ValueError::InvalidArgument(format!("constraint error: {error}"))
        })
    };
    match parsed.kind {
        mathcrab_core::solvers::SolveConstraintKind::Equal => SolveConstraint::equal(closure),
        mathcrab_core::solvers::SolveConstraintKind::LessOrEqual => {
            SolveConstraint::less_or_equal(closure)
        }
        mathcrab_core::solvers::SolveConstraintKind::GreaterOrEqual => {
            SolveConstraint::greater_or_equal(closure)
        }
    }
}

fn capture_objective(
    base_env: &Environment,
    guess_names: &[String],
    objective: Expr,
) -> mathcrab_core::solvers::solve_block::SolveFunction {
    let base = base_env.clone();
    let names = guess_names.to_vec();
    Arc::new(move |values: &[Value]| {
        let mut env = base.clone();
        bind_guesses(&mut env, &names, values);
        env.eval(&objective).map_err(|error| {
            mathcrab_core::ValueError::InvalidArgument(format!("objective error: {error}"))
        })
    })
}

fn call_variable_names(
    call: &Expr,
    all_guess_names: &[String],
) -> Result<(String, Vec<String>, Option<Expr>), String> {
    let Expr::Call { name, args } = call else {
        return Err("solver region must be a call such as Find(x)".to_string());
    };
    let lowered = name.to_ascii_lowercase();
    let (kind, rest): (&str, &[Expr]) = match lowered.as_str() {
        "find" => ("find", args.as_slice()),
        "minerr" => ("minerr", args.as_slice()),
        "minimize" => ("minimize", args.as_slice()),
        "maximize" => ("maximize", args.as_slice()),
        _ => {
            return Err(format!(
                "unsupported solver function `{name}` (expected Find, Minerr, Minimize or Maximize)"
            ));
        }
    };
    let (objective, variable_args): (Option<Expr>, &[Expr]) = match kind {
        "minimize" | "maximize" => {
            if args.is_empty() {
                return Err(format!("{name} requires an objective expression"));
            }
            (Some(args[0].clone()), &args[1..])
        }
        _ => (None, rest),
    };
    let mut names = Vec::new();
    for arg in variable_args {
        match arg {
            Expr::Ident(ident) => names.push(ident.clone()),
            _ => {
                return Err(format!(
                    "solver variable arguments must be identifiers in `{name}`"
                ));
            }
        }
    }
    if names.is_empty() && objective.is_none() {
        names = all_guess_names.to_vec();
    }
    if names.is_empty() {
        return Err(format!("{name} requires at least one solver variable"));
    }
    Ok((kind.to_string(), names, objective))
}

/// Evaluate a solve block against `env` using the core numerical solvers.
///
/// `env` should carry the worksheet's `ORIGIN`, `TOL`, and `CTOL`; the
/// environment is not mutated.
pub fn evaluate_solve_block(
    block: &SolveBlock,
    env: &Environment,
    opts: &FormatOptions,
) -> Result<SolveBlockEvaluation, String> {
    let sections = collect_sections(block);
    let mut guess_map: Vec<(String, Value)> = Vec::new();
    let mut guess_functions: Vec<Statement> = Vec::new();
    let mut constraints: Vec<ParsedConstraint> = Vec::new();
    let mut solver_expr: Option<Expr> = None;
    let mut ode_solution_name: Option<String> = None;

    for child in &block.children {
        if child.region.disable_calc {
            continue;
        }
        match child.role {
            SolveBlockRole::Guess => {
                let RegionKind::Math(statement) = &child.region.kind else {
                    return Err(format!(
                        "guess region {} must be a math definition",
                        child.region.id
                    ));
                };
                match statement.base() {
                    base @ Statement::DefineFunction { .. } => {
                        // Function definitions are accepted in the guess band
                        // (for example an ODE state definition); they are
                        // bound when evaluating ODE solver calls.
                        guess_functions.push(base.clone());
                    }
                    Statement::Define { name, expr } | Statement::GlobalDefine { name, expr } => {
                        let value = env
                            .eval(expr)
                            .map_err(|error| format!("guess `{name}` error: {error}"))?;
                        if let Some(existing) = guess_map.iter_mut().find(|(n, _)| n == name) {
                            existing.1 = value;
                        } else {
                            guess_map.push((name.clone(), value));
                        }
                    }
                    Statement::Evaluate(_)
                    | Statement::SymbolicEval { .. }
                    | Statement::SymbolicChain { .. } => {
                        return Err(format!(
                            "guess region {} must define a variable (`x := value`)",
                            child.region.id
                        ));
                    }
                }
            }
            SolveBlockRole::Constraint => {
                constraints.push(parse_constraint(&child.region)?);
            }
            SolveBlockRole::Solver => {
                let RegionKind::Math(statement) = &child.region.kind else {
                    return Err(format!(
                        "solver region {} must be a math statement such as Find(x) =",
                        child.region.id
                    ));
                };
                match statement {
                    Statement::Evaluate(expr) => {
                        solver_expr = Some(expr.clone());
                        ode_solution_name = None;
                    }
                    Statement::Define { name, expr }
                        if matches!(
                            expr,
                            Expr::Call { name, .. } if name.eq_ignore_ascii_case("odesolve")
                        ) =>
                    {
                        solver_expr = Some(expr.clone());
                        ode_solution_name = Some(name.clone());
                    }
                    Statement::Define { expr, .. } if matches!(expr, Expr::Call { .. }) => {
                        solver_expr = Some(expr.clone());
                        ode_solution_name = None;
                    }
                    _ => {
                        return Err(format!(
                            "solver region {} must be an evaluated call such as Find(x) =",
                            child.region.id
                        ));
                    }
                }
            }
        }
    }

    let solver_expr = solver_expr.ok_or_else(|| "solve block has no solver region".to_string())?;
    if let Expr::Call { name, .. } = &solver_expr
        && name.eq_ignore_ascii_case("odesolve")
    {
        let mut ode_env = env.clone();
        for (name, value) in &guess_map {
            ode_env.define(name.clone(), value.clone());
        }
        for statement in &guess_functions {
            ode_env
                .exec(statement)
                .map_err(|error| format!("guess function error: {error}"))?;
        }
        let _ = &constraints;
        let value = ode_env
            .eval(&solver_expr)
            .map_err(|error| format!("odesolve error: {error}"))?;
        let result_text = match &value {
            Value::Function(function) => {
                format!("solution({})", function.params.join(", "))
            }
            other => format_value(other, opts),
        };
        let solution: Vec<(String, Value)> = ode_solution_name
            .into_iter()
            .map(|name| (name, value.clone()))
            .collect();
        return Ok(SolveBlockEvaluation {
            sections,
            solution,
            result_text,
            converged: true,
            iterations: 0,
            result: SolveResult {
                solution: Vec::new(),
                objective: None,
                residual_norm: 0.0,
                constraint_violation: 0.0,
                converged: true,
                iterations: 0,
            },
        });
    }
    let all_guess_names: Vec<String> = guess_map.iter().map(|(name, _)| name.clone()).collect();
    let (solver_kind, variable_names, objective) =
        call_variable_names(&solver_expr, &all_guess_names)?;

    let mut ordered_guesses: Vec<SolveGuess> = Vec::with_capacity(variable_names.len());
    for name in &variable_names {
        let Some((_, value)) = guess_map.iter().find(|(guess, _)| guess == name) else {
            return Err(format!("solver variable `{name}` has no guess value"));
        };
        ordered_guesses.push(SolveGuess::new(name.clone(), value.clone()));
    }

    let solve_constraints: Vec<SolveConstraint> = constraints
        .into_iter()
        .map(|parsed| capture_constraint(env, &variable_names, parsed))
        .collect();

    let call = match solver_kind.as_str() {
        "find" => SolveCall::Find,
        "minerr" => SolveCall::Minerr,
        "minimize" => SolveCall::Minimize(capture_objective(
            env,
            &variable_names,
            objective.ok_or_else(|| "Minimize requires an objective expression".to_string())?,
        )),
        "maximize" => SolveCall::Maximize(capture_objective(
            env,
            &variable_names,
            objective.ok_or_else(|| "Maximize requires an objective expression".to_string())?,
        )),
        other => return Err(format!("unknown solver call `{other}`")),
    };
    let spec = SolveBlockSpec::new(ordered_guesses, solve_constraints, call);
    let result = solve_block(&spec, env.tol(), env.ctol()).map_err(|error| error.to_string())?;
    let solution: Vec<(String, Value)> = variable_names
        .iter()
        .cloned()
        .zip(result.solution.iter().cloned())
        .collect();
    let result_text = if solution.len() == 1 {
        format_value(&solution[0].1, opts)
    } else {
        solution
            .iter()
            .map(|(name, value)| format!("{name} = {}", format_value(value, opts)))
            .collect::<Vec<_>>()
            .join(", ")
    };
    let converged = result.converged;
    let iterations = result.iterations;
    Ok(SolveBlockEvaluation {
        sections,
        solution,
        result_text,
        converged,
        iterations,
        result,
    })
}

/// Bind solved guess variables into an environment for downstream regions.
pub fn bind_solution(env: &mut Environment, evaluation: &SolveBlockEvaluation) {
    for (name, value) in &evaluation.solution {
        env.define(name.clone(), value.clone());
    }
}

/// True when a region kind is a solve block.
pub fn is_solve_block_region(region: &Region) -> bool {
    matches!(region.kind, RegionKind::SolveBlock(_))
}

#[cfg(test)]
mod tests {
    use super::*;
    use mathcrab_core::CompareOp;
    use mathcrab_document::{Position, SolveBlock, SolveBlockChild, Worksheet};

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
