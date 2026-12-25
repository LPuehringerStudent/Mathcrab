//! Evaluation of Mathcad solve-block containers.
//!
//! A solve block contains guess-value definitions, constraint equations or
//! inequalities, and a solver call (`Find`, `Minerr`, `Minimize`, `Maximize`,
//! `Odesolve`, `Pdesolve`, including parameterized solver functions). This
//! module extracts those parts from a [`SolveBlock`] region and runs them with
//! the numerical kernels in `mathcrab-core`, preserving units and binding the
//! solved variables or functions for later worksheet regions.
//!
//! Reference: `managed/Ptc.Controls.SolveBlock/` (`SolveBlockModel.cs`,
//! `SolverAggregate.cs`, `SolveBlockCalculatable.cs`). Solver keywords are
//! matched case-insensitively and solver calls may be evaluated, assigned to a
//! name, destructured into several names, or define a solve-block function.

use std::sync::Arc;

use mathcrab_core::solvers::solve_block::SolveFunction;
use mathcrab_core::solvers::{
    SolveBlockSpec, SolveCall, SolveConstraint, SolveConstraintKind, SolveGuess, SolveResult,
    solve_block,
};
use mathcrab_core::{
    BinOp, CompareOp, Environment, Equation, Expr, FormatOptions, FunctionValue, NameLabel,
    Statement, Value, ValueError, format_value, is_differential_block_call,
};

use crate::{Region, RegionKind, SolveBlock, SolveBlockRole};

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

/// What a solver call shows as its result.
#[derive(Debug, Clone, PartialEq)]
pub enum Shown {
    /// Values of the variables, with their names if there are several.
    Values(Vec<(String, Value)>),
    /// Solutions that are functions, such as `y(x)`.
    Functions(Vec<String>),
    /// Any other value.
    Value(Value),
    /// Nothing: the call is assigned to a name.
    Nothing,
}

impl Shown {
    /// The result as text.
    pub fn text(&self, opts: &FormatOptions) -> String {
        match self {
            Self::Values(values) => match values.as_slice() {
                [(_, value)] => format_value(value, opts),
                values => values
                    .iter()
                    .map(|(name, value)| format!("{name} = {}", format_value(value, opts)))
                    .collect::<Vec<_>>()
                    .join(", "),
            },
            Self::Functions(functions) => functions.join(", "),
            Self::Value(value) => format_value(value, opts),
            Self::Nothing => String::new(),
        }
    }
}

/// Result of evaluating a solve block for display and downstream regions.
#[derive(Debug, Clone, PartialEq)]
pub struct SolveBlockEvaluation {
    /// Source lines grouped by section.
    pub sections: SolveBlockSections,
    /// Names defined for the rest of the worksheet: the solved variables in
    /// solver order, the assigned name or destructured targets, and any
    /// solve-block function name.
    pub solution: Vec<(String, Value)>,
    /// Result shown beside the solver call.
    pub shown: Shown,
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

/// Bind solved variables and functions into an environment for later regions.
pub fn bind_solution(env: &mut Environment, evaluation: &SolveBlockEvaluation) {
    for (name, value) in &evaluation.solution {
        env.define(name.clone(), value.clone());
    }
}

/// True when a region kind is a solve block.
pub fn is_solve_block_region(region: &Region) -> bool {
    matches!(region.kind, RegionKind::SolveBlock(_))
}

/// How a solver call's result is consumed.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Assignment {
    /// Bare evaluated call (`Find(x) =` or `Find(x)` without assignment).
    None,
    /// Single-name assignment (`root := Find(x)`).
    Single(String),
    /// Destructuring assignment (`[x, y] := Find(x, y)`).
    Destructure(Vec<String>),
    /// Parameterized solve-block function (`f(p) := Find(x, y)`).
    Function { name: String, params: Vec<String> },
}

struct SolverStatement {
    call: Expr,
    assignment: Assignment,
}

/// Constraint residual specification extracted from a child statement.
struct ParsedConstraint {
    kind: SolveConstraintKind,
    residual: Expr,
}

struct PreparedBlock<'a> {
    guess_env: Environment,
    guess_map: Vec<(String, Value)>,
    constraints: Vec<&'a Region>,
    solver: Option<SolverStatement>,
}

fn ident_name(expr: &Expr) -> Result<String, String> {
    match expr {
        Expr::Ident(name) => Ok(name.clone()),
        _ => Err("solver assignment targets must be variable names".to_string()),
    }
}

fn destructure_names(target: &Expr) -> Result<Vec<String>, String> {
    match target {
        Expr::Ident(name) => Ok(vec![name.clone()]),
        Expr::Vector(items) | Expr::Matrix { data: items, .. } => {
            items.iter().map(ident_name).collect()
        }
        _ => Err("solver assignment targets must be variable names".to_string()),
    }
}

fn parse_solver_statement(region: &Region) -> Result<SolverStatement, String> {
    let RegionKind::Math(statement) = &region.kind else {
        return Err(format!(
            "solver region {} must be a math statement such as Find(x) =",
            region.id
        ));
    };
    match statement {
        Statement::Evaluate(expr) => Ok(SolverStatement {
            call: expr.clone(),
            assignment: Assignment::None,
        }),
        Statement::Define { name, expr } | Statement::GlobalDefine { name, expr }
            if matches!(expr, Expr::Call { .. }) =>
        {
            Ok(SolverStatement {
                call: expr.clone(),
                assignment: Assignment::Single(name.clone()),
            })
        }
        Statement::DefineDestructure { target, expr }
        | Statement::GlobalDefineDestructure { target, expr }
            if matches!(expr, Expr::Call { .. }) =>
        {
            Ok(SolverStatement {
                call: expr.clone(),
                assignment: Assignment::Destructure(destructure_names(target)?),
            })
        }
        Statement::DefineFunction { name, params, body } if matches!(body, Expr::Call { .. }) => {
            Ok(SolverStatement {
                call: body.clone(),
                assignment: Assignment::Function {
                    name: name.clone(),
                    params: params.clone(),
                },
            })
        }
        _ => Err(format!(
            "solver region {} must be an evaluated call such as Find(x) =, \
             an assignment, or a solve-block function definition",
            region.id
        )),
    }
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
        | Statement::DefineElements { .. }
        | Statement::DefineDestructure { .. }
        | Statement::GlobalDefineDestructure { .. }
        | Statement::DefineFunction { .. }
        | Statement::SymbolicEval { .. }
        | Statement::SymbolicChain { .. }
        | Statement::ShownDefinition { .. } => {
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
            CompareOp::Eq => Ok(wrap(SolveConstraintKind::Equal, lhs, rhs)),
            CompareOp::Le | CompareOp::Lt => Ok(wrap(SolveConstraintKind::LessOrEqual, lhs, rhs)),
            CompareOp::Ge | CompareOp::Gt => {
                Ok(wrap(SolveConstraintKind::GreaterOrEqual, lhs, rhs))
            }
            CompareOp::Ne => Err(format!(
                "constraint region {} uses unsupported `≠` comparison",
                region.id
            )),
        },
        other => Ok(ParsedConstraint {
            kind: SolveConstraintKind::Equal,
            residual: other.clone(),
        }),
    }
}

/// Both sides of a constraint that belongs to a differential equation.
fn parse_equation(region: &Region) -> Result<Equation, String> {
    match &region.kind {
        RegionKind::Math(Statement::Evaluate(Expr::Compare {
            op: CompareOp::Eq,
            lhs,
            rhs,
        })) => Ok(((**lhs).clone(), (**rhs).clone())),
        _ => Err("the constraints of a differential equation must be equations".to_string()),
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
        env.eval(&residual_expr)
            .map_err(|error| ValueError::InvalidArgument(format!("constraint error: {error}")))
    };
    match parsed.kind {
        SolveConstraintKind::Equal => SolveConstraint::equal(closure),
        SolveConstraintKind::LessOrEqual => SolveConstraint::less_or_equal(closure),
        SolveConstraintKind::GreaterOrEqual => SolveConstraint::greater_or_equal(closure),
    }
}

fn capture_objective(
    base_env: &Environment,
    guess_names: &[String],
    objective: Expr,
) -> SolveFunction {
    let base = base_env.clone();
    let names = guess_names.to_vec();
    Arc::new(move |values: &[Value]| {
        let mut env = base.clone();
        bind_guesses(&mut env, &names, values);
        let result = env
            .eval(&objective)
            .map_err(|error| ValueError::InvalidArgument(format!("objective error: {error}")))?;
        match result {
            Value::Function(function) => {
                let mut args = Vec::with_capacity(function.params.len());
                for (index, param) in function.params.iter().enumerate() {
                    if let Some(position) = names.iter().position(|name| name == param) {
                        args.push(values[position].clone());
                    } else if function.params.len() == values.len() {
                        args.push(values[index].clone());
                    } else if let Some(value) = env.get(param) {
                        args.push(value.clone());
                    } else {
                        return Err(ValueError::InvalidArgument(format!(
                            "objective parameter `{param}` has no value"
                        )));
                    }
                }
                env.call_function_value("objective", &function, args)
                    .map_err(|error| {
                        ValueError::InvalidArgument(format!("objective error: {error}"))
                    })
            }
            other => Ok(other),
        }
    })
}

fn call_variable_names(
    call: &Expr,
    all_guess_names: &[String],
) -> Result<(String, Vec<String>, Option<Expr>), String> {
    let Expr::Call { name, args } = call else {
        return Err("solver region must be a call such as Find(x)".to_string());
    };
    let lowered = NameLabel::base(name).to_ascii_lowercase();
    let (kind, rest): (&str, &[Expr]) = match lowered.as_str() {
        "find" => ("find", args.as_slice()),
        "minerr" => ("minerr", args.as_slice()),
        "minimize" => ("minimize", args.as_slice()),
        "maximize" => ("maximize", args.as_slice()),
        _ => {
            return Err(format!(
                "unsupported solver function `{name}` \
                 (expected Find, Minerr, Minimize or Maximize)"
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

fn prepare_block<'a>(
    block: &'a SolveBlock,
    env: &Environment,
) -> Result<PreparedBlock<'a>, String> {
    // Guesses may use the ones before them.
    let mut guess_env = env.clone();
    let mut guess_map: Vec<(String, Value)> = Vec::new();
    let mut constraints: Vec<&Region> = Vec::new();
    let mut solver: Option<SolverStatement> = None;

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
                        guess_env
                            .exec(base)
                            .map_err(|error| format!("guess function error: {error}"))?;
                    }
                    Statement::Define { name, expr } | Statement::GlobalDefine { name, expr } => {
                        let value = guess_env
                            .eval(expr)
                            .map_err(|error| format!("guess `{name}` error: {error}"))?;
                        guess_env.define(name.clone(), value.clone());
                        if let Some(existing) = guess_map.iter_mut().find(|(n, _)| n == name) {
                            existing.1 = value;
                        } else {
                            guess_map.push((name.clone(), value));
                        }
                    }
                    base @ Statement::DefineElements { .. } => {
                        let name = base.defined_name().unwrap_or_default().to_string();
                        let value = guess_env
                            .exec(base)
                            .map_err(|error| format!("guess `{name}` error: {error}"))?;
                        if let Some(existing) = guess_map.iter_mut().find(|(n, _)| *n == name) {
                            existing.1 = value;
                        } else {
                            guess_map.push((name, value));
                        }
                    }
                    base @ (Statement::DefineDestructure { .. }
                    | Statement::GlobalDefineDestructure { .. }) => {
                        let names: Vec<String> = base
                            .defined_names()
                            .into_iter()
                            .map(str::to_string)
                            .collect();
                        guess_env.exec(base).map_err(|error| {
                            format!("guess region {} error: {error}", child.region.id)
                        })?;
                        for name in names {
                            let value = guess_env.get(&name).cloned().unwrap_or(Value::Undefined);
                            if let Some(existing) = guess_map.iter_mut().find(|(n, _)| *n == name) {
                                existing.1 = value;
                            } else {
                                guess_map.push((name, value));
                            }
                        }
                    }
                    Statement::Evaluate(_)
                    | Statement::SymbolicEval { .. }
                    | Statement::SymbolicChain { .. }
                    | Statement::ShownDefinition { .. } => {
                        return Err(format!(
                            "guess region {} must define a variable (`x := value`)",
                            child.region.id
                        ));
                    }
                }
            }
            SolveBlockRole::Constraint => {
                if matches!(child.region.kind, RegionKind::Math(_)) {
                    constraints.push(&child.region);
                }
            }
            SolveBlockRole::Solver => {
                solver = Some(parse_solver_statement(&child.region)?);
            }
        }
    }
    Ok(PreparedBlock {
        guess_env,
        guess_map,
        constraints,
        solver,
    })
}

struct CallResult {
    variables: Vec<String>,
    values: Vec<Value>,
    outcome: CallKind,
    result: SolveResult,
}

enum CallKind {
    Regular,
    Differential,
    Direct,
}

impl CallResult {
    fn call_value(&self) -> Result<Value, String> {
        match self.values.as_slice() {
            [value] => Ok(value.clone()),
            [] => Err("solve block produced no solution".to_string()),
            values => Value::vector(values.to_vec()).map_err(|error| error.to_string()),
        }
    }

    fn variable_pairs(&self) -> Vec<(String, Value)> {
        self.variables
            .iter()
            .cloned()
            .zip(self.values.iter().cloned())
            .collect()
    }

    fn unassigned_shown(&self) -> Shown {
        match self.outcome {
            CallKind::Differential => {
                let functions = self
                    .variables
                    .iter()
                    .zip(&self.values)
                    .map(|(name, value)| match value {
                        Value::Function(function) => {
                            format!("{name}({})", function.params.join(", "))
                        }
                        _ => name.clone(),
                    })
                    .collect();
                Shown::Functions(functions)
            }
            CallKind::Direct => match self.values.first() {
                Some(Value::Function(function)) => {
                    Shown::Functions(vec![format!("solution({})", function.params.join(", "))])
                }
                Some(value) => Shown::Value(value.clone()),
                None => Shown::Nothing,
            },
            CallKind::Regular => Shown::Values(self.variable_pairs()),
        }
    }
}

fn direct_result() -> SolveResult {
    SolveResult {
        solution: Vec::new(),
        objective: None,
        residual_norm: 0.0,
        constraint_violation: 0.0,
        converged: true,
        iterations: 0,
    }
}

fn evaluate_call(
    block: &SolveBlock,
    env: &Environment,
    opts: &FormatOptions,
    call: &Expr,
) -> Result<CallResult, String> {
    let prepared = prepare_block(block, env)?;
    let _ = opts;
    evaluate_prepared(&prepared, call)
}

fn evaluate_prepared(prepared: &PreparedBlock<'_>, call: &Expr) -> Result<CallResult, String> {
    let guess_env = &prepared.guess_env;
    if is_differential_block_call(call) {
        let equations = prepared
            .constraints
            .iter()
            .map(|region| parse_equation(region))
            .collect::<Result<Vec<_>, _>>()?;
        let solutions = guess_env
            .solve_differential_block(call, &equations)
            .map_err(|error| error.to_string())?;
        let variables = solutions.iter().map(|(name, _)| name.clone()).collect();
        let values = solutions.into_iter().map(|(_, value)| value).collect();
        return Ok(CallResult {
            variables,
            values,
            outcome: CallKind::Differential,
            result: direct_result(),
        });
    }
    if matches!(call, Expr::Call { name, .. } if NameLabel::base(name).eq_ignore_ascii_case("odesolve"))
    {
        let value = guess_env
            .eval(call)
            .map_err(|error| format!("odesolve error: {error}"))?;
        return Ok(CallResult {
            variables: Vec::new(),
            values: vec![value],
            outcome: CallKind::Direct,
            result: direct_result(),
        });
    }

    let all_guess_names: Vec<String> = prepared
        .guess_map
        .iter()
        .map(|(name, _)| name.clone())
        .collect();
    let (solver_kind, variable_names, objective) = call_variable_names(call, &all_guess_names)?;

    let mut ordered_guesses: Vec<SolveGuess> = Vec::with_capacity(variable_names.len());
    for name in &variable_names {
        let value =
            if let Some((_, value)) = prepared.guess_map.iter().find(|(guess, _)| guess == name) {
                value.clone()
            } else if let Some(value) = guess_env.get(name) {
                value.clone()
            } else {
                return Err(format!("solver variable `{name}` has no guess value"));
            };
        ordered_guesses.push(SolveGuess::new(name.clone(), value));
    }

    let solve_constraints = prepared
        .constraints
        .iter()
        .map(|region| {
            let parsed = parse_constraint(region)?;
            Ok(capture_constraint(guess_env, &variable_names, parsed))
        })
        .collect::<Result<Vec<SolveConstraint>, String>>()?;

    let call_kind = match solver_kind.as_str() {
        "find" => SolveCall::Find,
        "minerr" => SolveCall::Minerr,
        "minimize" => SolveCall::Minimize(capture_objective(
            guess_env,
            &variable_names,
            objective.ok_or_else(|| "Minimize requires an objective expression".to_string())?,
        )),
        "maximize" => SolveCall::Maximize(capture_objective(
            guess_env,
            &variable_names,
            objective.ok_or_else(|| "Maximize requires an objective expression".to_string())?,
        )),
        other => return Err(format!("unknown solver call `{other}`")),
    };
    let spec = SolveBlockSpec::new(ordered_guesses, solve_constraints, call_kind);
    let result =
        solve_block(&spec, guess_env.tol(), guess_env.ctol()).map_err(|error| error.to_string())?;
    Ok(CallResult {
        variables: variable_names,
        values: result.solution.clone(),
        outcome: CallKind::Regular,
        result,
    })
}

fn finalize_evaluation(
    call: CallResult,
    assignment: Assignment,
    opts: &FormatOptions,
    sections: SolveBlockSections,
) -> Result<SolveBlockEvaluation, String> {
    let variable_pairs = call.variable_pairs();
    let mut solution = variable_pairs;
    let shown = match assignment {
        Assignment::None => call.unassigned_shown(),
        Assignment::Single(name) => {
            let value = call.call_value()?;
            if let Some(existing) = solution.iter_mut().find(|(n, _)| *n == name) {
                existing.1 = value;
            } else {
                solution.push((name, value));
            }
            Shown::Nothing
        }
        Assignment::Destructure(names) => {
            if names.len() != call.values.len() {
                return Err(format!(
                    "solver returned {} value(s), cannot assign to {} name(s)",
                    call.values.len(),
                    names.len()
                ));
            }
            for (name, value) in names.into_iter().zip(call.values.iter().cloned()) {
                if let Some(existing) = solution.iter_mut().find(|(n, _)| *n == name) {
                    existing.1 = value;
                } else {
                    solution.push((name, value));
                }
            }
            Shown::Nothing
        }
        Assignment::Function { .. } => {
            return Err("solve-block function must be defined before invoking".to_string());
        }
    };
    let result_text = shown.text(opts);
    Ok(SolveBlockEvaluation {
        sections,
        solution,
        result_text,
        shown,
        converged: call.result.converged,
        iterations: call.result.iterations,
        result: call.result,
    })
}

/// Evaluate a solve block against `env` using the core numerical solvers.
///
/// `env` should carry the worksheet's `ORIGIN`, `TOL`, and `CTOL`; the
/// environment is not mutated. The returned solution lists the names and
/// values to bind into the worksheet for later regions, including solve-block
/// functions defined with `f(parameters) := Find(...)`.
pub fn evaluate_solve_block(
    block: &SolveBlock,
    env: &Environment,
    opts: &FormatOptions,
) -> Result<SolveBlockEvaluation, String> {
    let prepared = prepare_block(block, env)?;
    let solver = prepared
        .solver
        .as_ref()
        .ok_or_else(|| "solve block has no solver region".to_string())?;
    if let Assignment::Function { name, params } = &solver.assignment {
        let block_clone = block.clone();
        let base_env = env.clone();
        let opts_clone = *opts;
        let call_expr = solver.call.clone();
        let param_names = params.clone();
        let function_name = name.clone();
        let native = FunctionValue::from_native(
            Some(function_name.clone()),
            param_names.clone(),
            move |args| {
                let mut call_env = base_env.clone();
                for (param, value) in param_names.iter().zip(args) {
                    call_env.define(param.clone(), value.clone());
                }
                let result = evaluate_call(&block_clone, &call_env, &opts_clone, &call_expr)
                    .map_err(ValueError::InvalidArgument)?;
                result.call_value().map_err(ValueError::InvalidArgument)
            },
        );
        let solution = vec![(name.clone(), Value::Function(Arc::new(native)))];
        let shown = Shown::Functions(vec![format!("{name}({})", params.join(", "))]);
        let result_text = shown.text(opts);
        return Ok(SolveBlockEvaluation {
            sections: SolveBlockSections::default(),
            solution,
            result_text,
            shown,
            converged: true,
            iterations: 0,
            result: direct_result(),
        });
    }
    let call = evaluate_prepared(&prepared, &solver.call)?;
    finalize_evaluation(
        call,
        solver.assignment.clone(),
        opts,
        SolveBlockSections::default(),
    )
}
