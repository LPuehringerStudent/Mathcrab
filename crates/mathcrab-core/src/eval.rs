//! Evaluation of expressions against an environment of definitions.

mod compiled;
mod derivative;
mod differential_block;
mod elements;
mod equations;
mod lanes;
mod quick;
mod variables;
mod vm;

use std::borrow::Cow;
use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::f64::consts::{E, PI};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use mathcrab_io::{
    CellValue as IoCellValue, CsvReadOptions, CsvWriteOptions, ExcelSheet, IoPolicy,
    Matrix as IoMatrix,
};
use mathcrab_units::{
    Dimension, Quantity, UnitError, UnitScale, lookup_constant, lookup_unit_info, lookup_unit_scale,
};

use crate::ast::{
    BinOp, CompareOp, Expr, IntegralAlgorithm, IterationBounds, LimitDirection, LogicalOp,
    Statement, is_reserved_name, is_valid_identifier, prime_derivative_bases,
};
use crate::calculus::{
    self, DEFAULT_TOL, INFINITE_BOUND_THRESHOLD, MAX_SUM_PRODUCT_ITERATIONS, RealBound,
};
pub use crate::error::{EvalError, ValueError};
use crate::label::{self, NameLabel, binds_labelled};
use crate::linalg::{self, MAX_MATRIX_LEN, MatrixNorm};
use crate::numeric::{
    Number, RoundMode, checked_atan2, checked_rem, checked_round, is_integer, nearly_round,
    polar_components, real_sign,
};
use crate::ops::{
    compare_reals, compare_values, logical_not, matrix_transpose, sentinel_single, validate_matrix,
    vector_dot,
};
use crate::program::{ConditionalBranch, ConditionalBranchKind, MAX_PROGRAM_STEPS, ProgramStep};
use crate::solvers::{self, SolveBlockSpec, SolveResult};
use crate::stdlib::function_doc;
use crate::value::{
    FunctionValue, MAX_CALL_DEPTH, MAX_RANGE_LEN, Matrix, QuantityValue, RangeValue, RealWalk,
    Value, ValueKind, is_array_element, is_scalar_element,
};
use compiled::{CompiledLoop, LoopEnd, Sampler};
pub use differential_block::{Equation, is_differential_block_call};
use equations::is_equation_builtin;
use variables::Variables;

enum EvaluatedSequence {
    Values(Vec<Value>),
    Sentinel(Box<Value>),
}

/// Result of evaluating a sub-expression without materialising it.
///
/// Bound variables are borrowed and real scalars stay unboxed, so arithmetic
/// over them neither clones values nor allocates.
enum Operand<'v> {
    /// Finite real number with canonical zero.
    Real(f64),
    /// Value owned by a binding that outlives the evaluation.
    Ref(&'v Value),
    /// Freshly computed value.
    Owned(Value),
}

impl<'v> Operand<'v> {
    #[inline]
    fn borrowed(value: &'v Value) -> Self {
        match value {
            Value::Number(Number::Real(x)) => Self::Real(*x),
            other => Self::Ref(other),
        }
    }

    #[inline]
    fn number(number: Number) -> Self {
        match number {
            Number::Real(x) => Self::Real(x),
            complex => Self::Owned(Value::Number(complex)),
        }
    }

    #[inline]
    fn into_value(self) -> Value {
        match self {
            Self::Real(x) => Value::Number(Number::Real(x)),
            Self::Ref(value) => value.clone(),
            Self::Owned(value) => value,
        }
    }

    #[inline]
    fn into_cow(self) -> Cow<'v, Value> {
        match self {
            Self::Real(x) => Cow::Owned(Value::Number(Number::Real(x))),
            Self::Ref(value) => Cow::Borrowed(value),
            Self::Owned(value) => Cow::Owned(value),
        }
    }
}

/// Finite value of a number literal.
#[cfg_attr(debug_assertions, inline(never))]
fn literal_operand<'v>(x: f64) -> Result<Operand<'v>, ValueError> {
    Number::real(x).map(Operand::number)
}

/// Apply an operator to general operands. Kept apart from the recursive
/// evaluator so that its temporaries do not add to every nesting level.
#[inline(never)]
fn combine_operands<'v>(
    op: BinOp,
    left: Operand<'v>,
    right: Operand<'v>,
    rules: CalculationRules,
) -> Result<Operand<'v>, ValueError> {
    apply_binary_op(op, &left.into_cow(), &right.into_cow(), rules).map(Operand::Owned)
}

/// A name resolved to something other than a constant or unit.
enum Binding<'v> {
    Value(&'v Value),
    /// Implicit self-reference of the active user function.
    Function(&'v Arc<FunctionValue>),
}

/// Active user-function call frame: arguments in parameter order plus the
/// function whose lexical capture and self-binding are in effect.
struct CallFrame<'a> {
    function: &'a Arc<FunctionValue>,
    args: Vec<Value>,
    /// The call was made by the function itself.
    recursive: bool,
}

/// Stack-allocated lexical binding for bound calculus variables (`x` in
/// derivatives/integrals/limits, loop index in summations/products).
struct LocalBinding<'a> {
    name: &'a str,
    value: Value,
    parent: Option<&'a LocalBinding<'a>>,
}

/// One local variable of a program block.
struct ProgramLocal<'a> {
    name: &'a str,
    value: Value,
    /// Every element is known to be a scalar, so assigning another scalar
    /// element needs no revalidation of the whole array.
    scalar_elements: bool,
}

/// Plain variable names assigned directly inside a nested program block.
fn plain_program_targets<'a>(steps: &'a [ProgramStep], out: &mut Vec<&'a str>) {
    for step in steps {
        match step {
            ProgramStep::LocalAssign {
                target: Expr::Ident(name),
                ..
            } => {
                if !out.contains(&name.as_str()) {
                    out.push(name);
                }
            }
            ProgramStep::LocalDestructure { target, .. } => {
                if let Some(entries) = target.destructure_entries() {
                    for entry in entries {
                        if let Expr::Ident(name) = entry
                            && !out.contains(&name.as_str())
                        {
                            out.push(name);
                        }
                    }
                }
            }
            ProgramStep::If {
                then_body,
                branches,
                else_body,
                ..
            } => {
                plain_program_targets(then_body, out);
                for branch in branches {
                    plain_program_targets(&branch.body, out);
                }
                if let Some(body) = else_body {
                    plain_program_targets(body, out);
                }
            }
            ProgramStep::For { body, .. } | ProgramStep::While { body, .. } => {
                plain_program_targets(body, out);
            }
            ProgramStep::Try { body, on_error } => {
                plain_program_targets(body, out);
                plain_program_targets(on_error, out);
            }
            _ => {}
        }
    }
}

/// Mutable lexical scope owned by one program block.
///
/// Nested program blocks execute with a child scope that can read parent
/// locals, while local assignments write only to the innermost scope. Blocks
/// have few locals, so a linear scan beats hashing.
struct ProgramScope<'a> {
    vars: Vec<ProgramLocal<'a>>,
    parent: Option<&'a ProgramScope<'a>>,
}

impl<'a> ProgramScope<'a> {
    fn new(parent: Option<&'a ProgramScope<'a>>) -> Self {
        Self {
            vars: Vec::new(),
            parent,
        }
    }

    fn position(&self, name: &str) -> Option<usize> {
        self.vars
            .iter()
            .position(|local| same_name(local.name, name))
    }

    /// Bind `name` in this scope, returning its slot.
    fn set(&mut self, name: &'a str, value: Value) {
        match self.position(name) {
            Some(slot) => {
                self.vars[slot].value = value;
                self.vars[slot].scalar_elements = false;
            }
            None => self.vars.push(ProgramLocal {
                name,
                value,
                scalar_elements: false,
            }),
        }
    }

    /// Undo a temporary binding such as a loop variable.
    fn restore(&mut self, name: &'a str, previous: Option<Value>) {
        match previous {
            Some(value) => self.set(name, value),
            None => {
                if let Some(slot) = self.position(name) {
                    self.vars.swap_remove(slot);
                }
            }
        }
    }
}

/// Deterministic execution-step budget shared by one top-level evaluation.
struct ProgramBudget {
    remaining: Cell<usize>,
    limit: usize,
    stop: Option<Arc<AtomicBool>>,
}

impl ProgramBudget {
    /// Set when the calculation is to end early.
    fn stop_flag(&self) -> Option<&AtomicBool> {
        self.stop.as_deref()
    }

    fn consume(&self) -> Result<(), ValueError> {
        let remaining = self.remaining.get();
        if remaining == 0 {
            return Err(ValueError::ProgramStepLimitExceeded { limit: self.limit });
        }
        self.remaining.set(remaining - 1);
        if remaining.is_multiple_of(1024)
            && let Some(flag) = &self.stop
            && flag.load(Ordering::Relaxed)
        {
            return Err(ValueError::Stopped);
        }
        Ok(())
    }
}

/// Evaluation context carrying the active function frame, local bindings,
/// program scope, safety budget, and call depth.
#[derive(Clone, Copy, Default)]
struct EvalContext<'a> {
    frame: Option<&'a CallFrame<'a>>,
    local: Option<&'a LocalBinding<'a>>,
    program: Option<&'a ProgramScope<'a>>,
    budget: Option<&'a ProgramBudget>,
    depth: usize,
    program_depth: usize,
    vectorized: bool,
    /// Range-indexed array definitions may read beyond a partially built
    /// *other* array; missing elements then read as zero of its dimension.
    missing_reads_except: Option<&'a str>,
}

impl<'a> EvalContext<'a> {
    fn top_level(budget: &'a ProgramBudget) -> Self {
        Self {
            budget: Some(budget),
            ..Self::default()
        }
    }

    /// Context of a function body called from `caller`: only the frame and
    /// the worksheet are visible inside.
    fn call(frame: &'a CallFrame<'a>, caller: &EvalContext<'a>) -> Self {
        Self {
            frame: Some(frame),
            local: None,
            program: None,
            budget: caller.budget,
            depth: caller.depth + 1,
            program_depth: 0,
            vectorized: false,
            missing_reads_except: None,
        }
    }

    fn scalar(&self) -> Self {
        Self {
            frame: self.frame,
            local: self.local,
            program: self.program,
            budget: self.budget,
            depth: self.depth,
            program_depth: self.program_depth,
            vectorized: false,
            missing_reads_except: self.missing_reads_except,
        }
    }

    fn vectorized(&self) -> Self {
        Self {
            frame: self.frame,
            local: self.local,
            program: self.program,
            budget: self.budget,
            depth: self.depth,
            program_depth: self.program_depth,
            vectorized: true,
            missing_reads_except: self.missing_reads_except,
        }
    }

    fn with_local<'b>(&'b self, binding: &'b LocalBinding<'b>) -> EvalContext<'b> {
        EvalContext {
            frame: self.frame,
            local: Some(binding),
            program: self.program,
            budget: self.budget,
            depth: self.depth,
            program_depth: self.program_depth,
            vectorized: false,
            missing_reads_except: self.missing_reads_except,
        }
    }

    fn allows_missing_reads(&self, target: &Expr) -> bool {
        match self.missing_reads_except {
            Some(excluded) => !matches!(target, Expr::Ident(name) if name == excluded),
            None => false,
        }
    }

    fn with_program<'b>(&'b self, scope: &'b ProgramScope<'b>) -> EvalContext<'b> {
        EvalContext {
            frame: self.frame,
            local: self.local,
            program: Some(scope),
            budget: self.budget,
            depth: self.depth,
            program_depth: self.program_depth,
            vectorized: false,
            missing_reads_except: self.missing_reads_except,
        }
    }
}

/// Variables defined so far. Worksheets are evaluated top-to-bottom,
/// left-to-right, so a region only sees definitions above it.
#[derive(Debug)]
pub struct Environment {
    vars: Variables,
    origin: i64,
    tol: f64,
    ctol: f64,
    rules: CalculationRules,
    max_program_steps: usize,
    rng_state: AtomicU64,
    io_policy: Option<IoPolicy>,
    /// Some variable was defined with a label.
    has_labels: bool,
    /// Set from another thread to stop what is being evaluated.
    stop: Option<Arc<AtomicBool>>,
}

/// Choices that change results, with Mathcad's defaults.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CalculationRules {
    /// Comparisons, `floor`, `ceil` and `trunc` take numbers as they are,
    /// default `true`. Otherwise `0.1 + 0.2` equals `0.3`.
    pub exact_comparisons: bool,
    /// The first character of a text is at `ORIGIN` instead of `0`, default
    /// `false`.
    pub strings_from_origin: bool,
    /// Refuse to invert a matrix when rounding would spoil the result,
    /// default `false`.
    pub strict_singularity: bool,
    /// `0/0` is `0` instead of an error, default `false`.
    pub zero_over_zero_is_zero: bool,
}

impl Default for CalculationRules {
    fn default() -> Self {
        Self {
            exact_comparisons: true,
            strings_from_origin: false,
            strict_singularity: false,
            zero_over_zero_is_zero: false,
        }
    }
}

impl Clone for Environment {
    fn clone(&self) -> Self {
        Self {
            vars: self.vars.clone(),
            origin: self.origin,
            tol: self.tol,
            ctol: self.ctol,
            rules: self.rules,
            max_program_steps: self.max_program_steps,
            rng_state: AtomicU64::new(self.rng_state.load(Ordering::Relaxed)),
            io_policy: self.io_policy.clone(),
            has_labels: self.has_labels,
            stop: self.stop.clone(),
        }
    }
}

impl Default for Environment {
    fn default() -> Self {
        Self {
            vars: Variables::default(),
            origin: 0,
            tol: DEFAULT_TOL,
            ctol: solvers::DEFAULT_CTOL,
            rules: CalculationRules::default(),
            max_program_steps: MAX_PROGRAM_STEPS,
            rng_state: AtomicU64::new(1),
            io_policy: None,
            has_labels: false,
            stop: None,
        }
    }
}

impl Environment {
    /// Create an empty environment with Mathcad defaults (`ORIGIN = 0`, `TOL = 1e-3`, `CTOL = 1e-3`).
    pub fn new() -> Self {
        Self::default()
    }

    /// Array origin used by indexing, row/column selectors, `submatrix`,
    /// `csort`/`rsort`, `last`, and lookup functions (Mathcad `ORIGIN`,
    /// default `0`).
    pub fn origin(&self) -> i64 {
        self.origin
    }

    /// Set the array origin used for subsequent evaluations.
    pub fn set_origin(&mut self, origin: i64) {
        self.origin = origin;
        if let Some(slot) = self.vars.get_mut("ORIGIN") {
            *slot = Value::Number(Number::Real(self.origin as f64));
        }
    }

    /// Builder-style array origin configuration.
    pub fn with_origin(mut self, origin: i64) -> Self {
        self.set_origin(origin);
        self
    }

    /// Convergence tolerance used by numerical integration and limit solvers
    /// (Mathcad `TOL`, default `1e-3`).
    pub fn tol(&self) -> f64 {
        self.tol
    }

    /// Set the convergence tolerance used by subsequent numerical calculus evaluations.
    ///
    /// Returns [`ValueError::InvalidArgument`] when `tol` is not finite or outside `(0, 1]`.
    pub fn set_tol(&mut self, tol: f64) -> Result<(), ValueError> {
        let tol = calculus::validate_tol(tol)?;
        self.tol = tol;
        if let Some(slot) = self.vars.get_mut("TOL") {
            *slot = Value::Number(Number::Real(self.tol));
        }
        Ok(())
    }

    /// Builder-style convergence tolerance configuration.
    pub fn with_tol(mut self, tol: f64) -> Result<Self, ValueError> {
        self.set_tol(tol)?;
        Ok(self)
    }

    /// Constraint tolerance used by solve block solvers (Mathcad `CTOL`,
    /// default `1e-3`).
    pub fn ctol(&self) -> f64 {
        self.ctol
    }

    /// Set the solve block constraint tolerance used by subsequent
    /// evaluations.
    ///
    /// Returns [`ValueError::InvalidArgument`] when `ctol` is not finite or
    /// outside `(0, 1]`.
    pub fn set_ctol(&mut self, ctol: f64) -> Result<(), ValueError> {
        let ctol = calculus::validate_tol(ctol)?;
        self.ctol = ctol;
        if let Some(slot) = self.vars.get_mut("CTOL") {
            *slot = Value::Number(Number::Real(self.ctol));
        }
        Ok(())
    }

    /// Builder-style constraint tolerance configuration.
    pub fn with_ctol(mut self, ctol: f64) -> Result<Self, ValueError> {
        self.set_ctol(ctol)?;
        Ok(self)
    }

    /// How comparisons, text positions and matrices are treated.
    pub fn rules(&self) -> CalculationRules {
        self.rules
    }

    /// Change how comparisons, text positions and matrices are treated.
    pub fn set_rules(&mut self, rules: CalculationRules) {
        self.rules = rules;
    }

    /// Evaluate a solve block specification with the environment's current
    /// `TOL` and `CTOL` settings and return the scalar/vector solution value.
    pub fn solve_block(&self, spec: &SolveBlockSpec) -> Result<Value, ValueError> {
        self.solve_block_result(spec)?.into_value()
    }

    /// Evaluate a solve block specification and return detailed diagnostics.
    pub fn solve_block_result(&self, spec: &SolveBlockSpec) -> Result<SolveResult, ValueError> {
        solvers::solve_block(spec, self.tol, self.ctol)
    }

    /// Alias for [`Environment::solve_block`] matching the WP-28 solve-block
    /// engine naming.
    pub fn eval_solve_block(&self, spec: &SolveBlockSpec) -> Result<Value, ValueError> {
        self.solve_block(spec)
    }

    /// Maximum number of program-block steps allowed per top-level evaluation
    /// (default [`MAX_PROGRAM_STEPS`]).
    pub fn max_program_steps(&self) -> usize {
        self.max_program_steps
    }

    /// Set the deterministic execution-step budget used by program blocks.
    pub fn set_max_program_steps(&mut self, max_program_steps: usize) {
        self.max_program_steps = max_program_steps;
    }

    /// Builder-style program-block step budget configuration.
    pub fn with_max_program_steps(mut self, max_program_steps: usize) -> Self {
        self.max_program_steps = max_program_steps;
        self
    }

    /// Configured file-access policy used by `READCSV`, `WRITECSV`, `READPRN`,
    /// `WRITEPRN`, `READTEXT`, `READEXCEL`, `WRITEEXCEL`, and `READ_IMAGE`.
    ///
    /// When `None`, file-access builtins fail with a clean invalid-argument
    /// diagnostic so evaluation never gains implicit filesystem access.
    pub fn io_policy(&self) -> Option<&IoPolicy> {
        self.io_policy.as_ref()
    }

    /// Install or clear the sandboxed file-access policy.
    pub fn set_io_policy(&mut self, policy: Option<IoPolicy>) {
        self.io_policy = policy;
    }

    /// Builder-style file-access policy configuration.
    pub fn with_io_policy(mut self, policy: IoPolicy) -> Self {
        self.io_policy = Some(policy);
        self
    }

    /// Shared deterministic PRNG state used by `rnd`, `Seed`, and samplers.
    ///
    /// Atomic storage keeps [`Environment`] `Send + Sync` so solver closures
    /// capturing a cloned environment can run on parallel worker threads.
    pub(crate) fn rng_state(&self) -> &AtomicU64 {
        &self.rng_state
    }

    /// Execute a statement. Definitions insert eagerly and return the value.
    pub fn exec(&mut self, stmt: &Statement) -> Result<Value, ValueError> {
        match stmt {
            Statement::Define { name, expr } | Statement::GlobalDefine { name, expr } => {
                let value = self.eval(expr)?;
                let setting = NameLabel::base(name);
                if setting == "ORIGIN" {
                    let origin = origin_from_value(&value)?;
                    self.origin = origin;
                } else if setting == "TOL" {
                    let tol = tol_from_value(&value)?;
                    self.tol = tol;
                } else if setting == "CTOL" {
                    let ctol = tol_from_value(&value)?;
                    self.ctol = ctol;
                }
                self.bind(name.clone(), value.clone());
                Ok(value)
            }
            Statement::DefineElements { target, expr } => self.define_elements(target, expr),
            Statement::DefineDestructure { target, expr }
            | Statement::GlobalDefineDestructure { target, expr } => {
                self.define_destructure(target, expr)
            }
            Statement::DefineFunction { name, params, body } => {
                validate_function_signature(name, params)?;
                let own = NameLabel::base(name);
                let visible = self
                    .vars
                    .iter()
                    .filter(|(key, _)| *key != name && *key != own);
                let captured = visible.map(|(key, value)| (key.clone(), value.clone()));
                let captured: HashMap<String, Value> = captured.collect();
                let function = FunctionValue::new(
                    Some(own.to_string()),
                    params.clone(),
                    Arc::new(body.clone()),
                    Arc::new(captured),
                );
                let value = Value::Function(Arc::new(function));
                self.bind(name.clone(), value.clone());
                Ok(value)
            }
            // Symbolic evaluation is executed by callers with a symbolic engine
            // (for example the CLI); the numeric core keeps it inert so worksheet
            // layout and mixed numeric worksheets continue evaluating cleanly.
            Statement::SymbolicEval { .. } => Ok(Value::Bool(true)),
            // Those callers execute the result; without them the expression
            // left of the arrow stands for it.
            Statement::SymbolicChain { base, .. } | Statement::ShownDefinition { base, .. } => {
                self.exec(base)
            }
            Statement::Evaluate(expr) => {
                if !stmt.symbolically_cleared_names().is_empty() {
                    return Ok(Value::Undefined);
                }
                let cleared = stmt.cleared_names();
                if cleared.is_empty() || self.vars.get("clear").is_some() {
                    return self.eval_over_ranges(expr);
                }
                for name in cleared {
                    let name = NameLabel::base(name);
                    if matches!(name, "ORIGIN" | "TOL" | "CTOL") {
                        return Err(ValueError::InvalidArgument(format!(
                            "{name} is a setting and can't be cleared"
                        )));
                    }
                    self.vars.remove(name);
                }
                Ok(Value::Undefined)
            }
        }
    }

    /// Use `flag` to stop evaluations from another thread: once it is set,
    /// they end soon with [`ValueError::Stopped`].
    pub fn set_stop_flag(&mut self, flag: Option<Arc<AtomicBool>>) {
        self.stop = flag;
    }

    /// An error once the evaluation has been stopped.
    #[inline]
    fn check_stopped(&self) -> Result<(), ValueError> {
        match &self.stop {
            Some(flag) if flag.load(Ordering::Relaxed) => Err(ValueError::Stopped),
            _ => Ok(()),
        }
    }

    fn budget(&self) -> ProgramBudget {
        ProgramBudget {
            remaining: Cell::new(self.max_program_steps),
            limit: self.max_program_steps,
            stop: self.stop.clone(),
        }
    }

    /// Evaluate an expression without mutating the environment.
    pub fn eval(&self, expr: &Expr) -> Result<Value, ValueError> {
        let budget = self.budget();
        self.eval_in(expr, &EvalContext::top_level(&budget))
    }

    #[inline]
    fn eval_in(&self, expr: &Expr, ctx: &EvalContext<'_>) -> Result<Value, ValueError> {
        if !ctx.vectorized
            && let Some(value) = self.quick_value(expr, ctx)
        {
            return Ok(value);
        }
        self.eval_operand(expr, ctx).map(Operand::into_value)
    }

    fn eval_operand<'v>(
        &'v self,
        expr: &Expr,
        ctx: &EvalContext<'v>,
    ) -> Result<Operand<'v>, ValueError> {
        if ctx.vectorized {
            return self.eval_vectorized(expr, ctx).map(Operand::Owned);
        }
        match expr {
            Expr::Number(n) => literal_operand(*n),
            Expr::Ident(name) => self.lookup_operand(name, ctx),
            Expr::Call { name, args } => self.eval_call(name, args, ctx),
            Expr::Binary { op, lhs, rhs } => self.eval_binary(*op, lhs, rhs, ctx),
            Expr::Index { target, indices } => self.eval_index(target, indices, ctx),
            other => self.eval_owned_operand(other, ctx),
        }
    }

    #[cfg_attr(debug_assertions, inline(never))]
    fn eval_owned_operand<'v>(
        &self,
        expr: &Expr,
        ctx: &EvalContext<'_>,
    ) -> Result<Operand<'v>, ValueError> {
        self.eval_cold_expr(expr, ctx).map(Operand::Owned)
    }

    /// Evaluate less-frequently used expression kinds without inflating the
    /// stack frame of recursive [`Self::eval_in`] calls.
    #[inline(never)]
    fn eval_cold_expr(&self, expr: &Expr, ctx: &EvalContext<'_>) -> Result<Value, ValueError> {
        match expr {
            Expr::Compare { op, lhs, rhs } => self.eval_compare(*op, lhs, rhs, ctx),
            Expr::Program(steps) => match compiled::run_program(self, expr, ctx) {
                Some(value) => Ok(value),
                None => self.eval_program(steps, ctx),
            },
            Expr::Bool(flag) => Ok(Value::Bool(*flag)),
            Expr::String(text) => Ok(Value::String(text.clone())),
            Expr::Logical { op, lhs, rhs } => self.eval_logical(*op, lhs, rhs, ctx),
            Expr::AffineQuantity { value, unit } => eval_affine_literal(*value, unit),
            Expr::Neg(inner) => self.eval_neg(inner, ctx),
            Expr::Not(inner) => self.eval_not(inner, ctx),
            Expr::Vector(elements) => self.eval_vector(elements, ctx),
            Expr::Matrix { rows, cols, data } => self.eval_matrix(*rows, *cols, data, ctx),
            Expr::Range { start, next, end } => self.eval_range(start, next.as_deref(), end, ctx),
            Expr::Derivative { .. }
            | Expr::PartialDerivative { .. }
            | Expr::Integral { .. }
            | Expr::Summation { .. }
            | Expr::Product { .. }
            | Expr::Gradient { .. }
            | Expr::Limit { .. } => self.eval_calculus_expr(expr, ctx),
            _ => unreachable!("hot expression kind handled by eval_operand"),
        }
    }

    #[inline(never)]
    fn eval_calculus_expr(&self, expr: &Expr, ctx: &EvalContext<'_>) -> Result<Value, ValueError> {
        match expr {
            Expr::Derivative { var, order, body }
            | Expr::PartialDerivative { var, order, body } => {
                self.eval_derivative(var, order.as_deref(), body, ctx)
            }
            Expr::Integral {
                var,
                lower,
                upper,
                body,
                algorithm,
            } => self.eval_integral(var, lower, upper, body, *algorithm, ctx),
            Expr::Summation { var, bounds, body } => {
                self.eval_iteration(var, bounds, body, false, ctx)
            }
            Expr::Product { var, bounds, body } => {
                self.eval_iteration(var, bounds, body, true, ctx)
            }
            Expr::Gradient { vars, body } => self.eval_gradient(vars, body, ctx),
            Expr::Limit {
                var,
                target,
                direction,
                body,
            } => self.eval_limit(var, target, *direction, body, ctx),
            _ => unreachable!("eval_calculus_expr called with non-calculus expression"),
        }
    }

    #[inline(never)]
    fn eval_vectorized(&self, expr: &Expr, ctx: &EvalContext<'_>) -> Result<Value, ValueError> {
        match expr {
            Expr::Number(_)
            | Expr::Bool(_)
            | Expr::String(_)
            | Expr::AffineQuantity { .. }
            | Expr::Ident(_)
            | Expr::Derivative { .. }
            | Expr::PartialDerivative { .. }
            | Expr::Integral { .. }
            | Expr::Summation { .. }
            | Expr::Product { .. }
            | Expr::Gradient { .. }
            | Expr::Limit { .. }
            | Expr::Program(_) => self.eval_in(expr, &ctx.scalar()),
            Expr::Neg(inner) => self.eval_neg(inner, ctx),
            Expr::Not(inner) => {
                let value = self.eval_in(inner, ctx)?;
                map_unary_value(&value, logical_not)
            }
            Expr::Call { name, args } => self.eval_vectorized_call(name, args, ctx),
            Expr::Binary { op, lhs, rhs } => {
                let left = self.eval_in(lhs, ctx)?;
                let right = self.eval_in(rhs, ctx)?;
                vectorized_binary(*op, &left, &right, self.rules)
            }
            Expr::Compare { op, lhs, rhs } => {
                let left = self.eval_in(lhs, ctx)?;
                let right = self.eval_in(rhs, ctx)?;
                vectorized_binary_values(&left, &right, |a, b| {
                    compare_values(*op, a, b, self.rules.exact_comparisons)
                })
            }
            Expr::Logical { op, lhs, rhs } => {
                let left = self.eval_in(lhs, ctx)?;
                let right = self.eval_in(rhs, ctx)?;
                vectorized_binary_values(&left, &right, |a, b| match (a, b) {
                    (Value::Bool(x), Value::Bool(y)) => Ok(Value::Bool(match op {
                        LogicalOp::And => *x && *y,
                        LogicalOp::Or => *x || *y,
                    })),
                    (Value::Bool(_), other) => Err(ValueError::TypeMismatch {
                        expected: "a boolean",
                        found: other.kind(),
                    }),
                    (other, _) => Err(ValueError::TypeMismatch {
                        expected: "a boolean",
                        found: other.kind(),
                    }),
                })
            }
            Expr::Vector(elements) => match self.eval_elements(elements, ctx)? {
                EvaluatedSequence::Values(values) => Value::vector(values),
                EvaluatedSequence::Sentinel(sentinel) => Ok(*sentinel),
            },
            Expr::Matrix { rows, cols, data } => match self.eval_elements(data, ctx)? {
                EvaluatedSequence::Values(values) => Value::matrix(*rows, *cols, values),
                EvaluatedSequence::Sentinel(sentinel) => Ok(*sentinel),
            },
            Expr::Range { start, next, end } => self.eval_range(start, next.as_deref(), end, ctx),
            Expr::Index { target, indices } => self
                .eval_index(target, indices, ctx)
                .map(Operand::into_value),
        }
    }

    fn eval_vectorized_call(
        &self,
        name: &str,
        args: &[Expr],
        ctx: &EvalContext<'_>,
    ) -> Result<Value, ValueError> {
        let lowered = lowercase_name(name);
        if matches!(
            lowered.as_ref(),
            "vectorize" | "vectorise" | "→" | "op_vectorize"
        ) {
            if args.len() != 1 {
                return Err(wrong_arity("vectorize", "1", args.len()));
            }
            return self.eval_in(&args[0], ctx);
        }
        if lowered == "if" {
            return self.eval_if(args, ctx).map(Operand::into_value);
        }
        let values = match self.eval_sequence(args, ctx)? {
            EvaluatedSequence::Values(values) => values,
            EvaluatedSequence::Sentinel(sentinel) => return Ok(*sentinel),
        };
        let bound = self.callable(name, ctx);
        let (name, lowered) = match NameLabel::of(name) {
            None => (name, lowered),
            Some(_) if bound.is_some() => (NameLabel::base(name), lowered),
            Some(_) => {
                let name = builtin_name(name)?;
                (name, lowercase_name(name))
            }
        };
        if let Some(bound) = bound {
            return match bound_callable(bound)? {
                BoundCallable::Sentinel(sentinel) => Ok(*sentinel),
                BoundCallable::Function(function) => {
                    if values.iter().any(is_array_value) {
                        map_over_value_args(&values, |scalar_args| {
                            self.call_function(name, function, scalar_args, &ctx.scalar())
                        })
                    } else {
                        self.call_function(name, function, values, &ctx.scalar())
                    }
                }
            };
        }
        if let Some(derivative) = self.prime_derivative(name, ctx) {
            let function = derivative?;
            return map_over_value_args(&values, |scalar_args| {
                self.call_function(name, &function, scalar_args, &ctx.scalar())
            });
        }
        if values.iter().any(is_array_value) {
            map_over_value_args(&values, |scalar_args| {
                self.dispatch_builtin(name, &lowered, &scalar_args, ctx)
            })
        } else {
            self.dispatch_builtin(name, &lowered, &values, ctx)
        }
    }

    #[inline(never)]
    fn eval_neg(&self, inner: &Expr, ctx: &EvalContext<'_>) -> Result<Value, ValueError> {
        let value = self.eval_in(inner, ctx)?;
        if let Some(number) = boolean_as_number(&value) {
            return number.checked_neg();
        }
        value.checked_neg()
    }

    #[inline(never)]
    fn eval_not(&self, inner: &Expr, ctx: &EvalContext<'_>) -> Result<Value, ValueError> {
        let value = self.eval_in(inner, ctx)?;
        logical_not(&value)
    }

    #[inline(never)]
    fn eval_binary<'v>(
        &'v self,
        op: BinOp,
        lhs: &Expr,
        rhs: &Expr,
        ctx: &EvalContext<'v>,
    ) -> Result<Operand<'v>, ValueError> {
        let left = self.eval_operand(lhs, ctx)?;
        let right = self.eval_operand(rhs, ctx)?;
        if let (Operand::Real(a), Operand::Real(b)) = (&left, &right) {
            if op == BinOp::Div && *a == 0.0 && *b == 0.0 && self.rules.zero_over_zero_is_zero {
                return Ok(Operand::Real(0.0));
            }
            return real_binary_op(op, *a, *b).map(Operand::number);
        }
        combine_operands(op, left, right, self.rules)
    }

    #[inline(never)]
    fn eval_compare(
        &self,
        op: CompareOp,
        lhs: &Expr,
        rhs: &Expr,
        ctx: &EvalContext<'_>,
    ) -> Result<Value, ValueError> {
        // Mathcad represents a chained inequality `a <= b < c` as a nested
        // comparison on the left. Adjacent pairs all have to hold, rather
        // than the inner boolean being coerced to 0/1 here.
        if is_ordering(op)
            && matches!(lhs, Expr::Compare { .. })
            && !matches!(rhs, Expr::Compare { .. })
        {
            let mut ops = Vec::new();
            let mut operands = Vec::new();
            if flatten_ordering_chain(lhs, &mut ops, &mut operands) {
                ops.push(op);
                operands.push(rhs);
                let mut previous = self.eval_operand(operands[0], ctx)?.into_value();
                for (&link, operand) in ops.iter().zip(&operands[1..]) {
                    let next = self.eval_operand(operand, ctx)?.into_value();
                    if compare_values(link, &previous, &next, self.rules.exact_comparisons)?
                        != Value::Bool(true)
                    {
                        return Ok(Value::Bool(false));
                    }
                    previous = next;
                }
                return Ok(Value::Bool(true));
            }
        }
        let left = self.eval_operand(lhs, ctx)?;
        let right = self.eval_operand(rhs, ctx)?;
        let exact = self.rules.exact_comparisons;
        if let (Operand::Real(a), Operand::Real(b)) = (&left, &right) {
            return Ok(Value::Bool(compare_reals(op, *a, *b, exact)));
        }
        compare_values(op, &left.into_cow(), &right.into_cow(), exact)
    }

    /// Compatibility adapter: execute a statement and convert to a legacy
    /// linear real [`Quantity`].
    pub fn exec_quantity(&mut self, stmt: &Statement) -> Result<Quantity, ValueError> {
        let value = self.exec(stmt)?;
        value_to_quantity(&value)
    }

    /// Compatibility adapter: evaluate an expression and convert to a legacy
    /// linear real [`Quantity`].
    pub fn eval_quantity(&self, expr: &Expr) -> Result<Quantity, ValueError> {
        let value = self.eval(expr)?;
        value_to_quantity(&value)
    }

    /// Look up a top-level variable or function by name.
    pub fn get(&self, name: &str) -> Option<&Value> {
        self.vars.get(name)
    }

    /// Call a function value with already evaluated scalar or array arguments.
    ///
    /// This is the host entry point used by solve-block callbacks so they get
    /// the same argument checks, limits, and captured snapshot as a worksheet
    /// call.
    pub fn call_function_value(
        &self,
        call_name: &str,
        function: &Arc<FunctionValue>,
        args: Vec<Value>,
    ) -> Result<Value, ValueError> {
        let budget = self.budget();
        let ctx = EvalContext::top_level(&budget);
        self.call_function(call_name, function, args, &ctx)
    }

    /// Bind a value directly (used by hosts and worksheet adapters).
    pub fn define(&mut self, name: impl Into<String>, value: Value) {
        let name = name.into();
        let setting = NameLabel::base(&name);
        if setting == "ORIGIN"
            && let Ok(origin) = origin_from_value(&value)
        {
            self.origin = origin;
        } else if setting == "TOL"
            && let Ok(tol) = tol_from_value(&value)
        {
            self.tol = tol;
        } else if setting == "CTOL"
            && let Ok(ctol) = tol_from_value(&value)
        {
            self.ctol = ctol;
        }
        self.bind(name, value);
    }

    /// Store a definition so that names with and without a label find it.
    ///
    /// A name without a label means the latest definition, whatever its label.
    /// Once a name has labelled definitions, those without a label are also
    /// kept under the label they have by default.
    fn bind(&mut self, name: String, value: Value) {
        let (base, label) = NameLabel::split(&name);
        if label.is_some() {
            self.has_labels = true;
            let base = base.to_string();
            if !self.vars.has_label(&base)
                && let Some(earlier) = self.vars.get(&base).cloned()
            {
                self.vars
                    .insert(default_label(&earlier).apply(&base), earlier);
            }
            self.vars.insert(base, value.clone());
        } else if self.has_labels && self.vars.has_label(base) {
            self.vars
                .insert(default_label(&value).apply(base), value.clone());
        }
        self.vars.insert(name, value);
    }

    /// Definition without a label that a labelled name refers to, after no
    /// definition with that label was found.
    #[cold]
    #[inline(never)]
    fn lookup_unlabelled<'v>(
        &'v self,
        base: &str,
        label: NameLabel,
        ctx: &EvalContext<'v>,
    ) -> Option<Binding<'v>> {
        let (value, has_label) = match ctx.frame {
            Some(frame) => {
                let function = frame.function;
                if function.name.as_deref() == Some(base) {
                    let matches = label == NameLabel::Function;
                    return matches.then_some(Binding::Function(function));
                }
                let mut labels = NameLabel::ALL.iter();
                (
                    function.captured.get(base)?,
                    labels.any(|label| function.captured.contains_key(&label.apply(base))),
                )
            }
            None => (self.vars.get(base)?, self.vars.has_label(base)),
        };
        let matches = match value {
            Value::Function(_) => label.names_definition(),
            _ => label == NameLabel::Variable,
        };
        (matches && !has_label).then_some(Binding::Value(value))
    }

    /// Value of a labelled name that has no definition of its own.
    #[cold]
    #[inline(never)]
    fn lookup_labelled<'v>(
        &'v self,
        base: &str,
        label: NameLabel,
        ctx: &EvalContext<'v>,
    ) -> Result<Operand<'v>, ValueError> {
        match self.lookup_unlabelled(base, label, ctx) {
            Some(Binding::Value(value)) => return Ok(Operand::borrowed(value)),
            Some(Binding::Function(function)) => {
                return Ok(Operand::Owned(Value::Function(Arc::clone(function))));
            }
            None => {}
        }
        match (label, base) {
            (NameLabel::Variable | NameLabel::System, "ORIGIN") => {
                Ok(Operand::Real(self.origin as f64))
            }
            (NameLabel::Variable | NameLabel::System, "TOL") => Ok(Operand::Real(self.tol)),
            (NameLabel::Variable | NameLabel::System, "CTOL") => Ok(Operand::Real(self.ctol)),
            (NameLabel::Function, _) => match self.prime_derivative(base, ctx) {
                Some(derivative) => {
                    derivative.map(|function| Operand::Owned(Value::Function(function)))
                }
                None => Err(ValueError::UndefinedVariable(base.to_string())),
            },
            _ => lookup_labelled_builtin(base, label).map(Operand::Owned),
        }
    }

    /// Definition a called name refers to.
    fn callable<'v>(&'v self, name: &str, ctx: &EvalContext<'v>) -> Option<Binding<'v>> {
        lookup_callable(name, ctx, &self.vars).or_else(|| {
            let (base, label) = NameLabel::split(name);
            self.lookup_unlabelled(base, label?, ctx)
        })
    }

    #[inline(never)]
    fn lookup_ident(&self, name: &str, ctx: &EvalContext<'_>) -> Result<Value, ValueError> {
        self.lookup_operand(name, ctx).map(Operand::into_value)
    }

    #[inline(never)]
    fn lookup_operand<'v>(
        &'v self,
        name: &str,
        ctx: &EvalContext<'v>,
    ) -> Result<Operand<'v>, ValueError> {
        match self.lookup_variable(name, ctx) {
            Some(operand) => Ok(operand),
            None if let (base, Some(label)) = NameLabel::split(name) => {
                self.lookup_labelled(base, label, ctx)
            }
            None => match self.prime_derivative(name, ctx) {
                Some(derivative) => {
                    derivative.map(|function| Operand::Owned(Value::Function(function)))
                }
                None => match lookup_constant_or_unit(name) {
                    Err(ValueError::UndefinedVariable(_)) if function_doc(name).is_some() => {
                        Ok(Operand::Owned(builtin_as_value(name)))
                    }
                    found => found.map(Operand::Owned),
                },
            },
        }
    }

    /// Resolve a name to a binding or worksheet setting, in scope order:
    /// program locals, calculus bindings, the call frame, worksheet settings
    /// and finally (outside functions) worksheet globals.
    fn lookup_variable<'v>(&'v self, name: &str, ctx: &EvalContext<'v>) -> Option<Operand<'v>> {
        match lookup_binding(name, ctx) {
            Some(Binding::Value(value)) => return Some(Operand::borrowed(value)),
            Some(Binding::Function(function)) => {
                return Some(Operand::Owned(Value::Function(Arc::clone(function))));
            }
            None => {}
        }
        match name {
            "ORIGIN" => return Some(Operand::Real(self.origin as f64)),
            "TOL" => return Some(Operand::Real(self.tol)),
            "CTOL" => return Some(Operand::Real(self.ctol)),
            _ => {}
        }
        if ctx.frame.is_none() {
            return self.vars.get(name).map(Operand::borrowed);
        }
        None
    }

    fn eval_vector(&self, elements: &[Expr], ctx: &EvalContext<'_>) -> Result<Value, ValueError> {
        match self.eval_elements(elements, ctx)? {
            EvaluatedSequence::Values(values) => Value::vector(values),
            EvaluatedSequence::Sentinel(sentinel) => Ok(*sentinel),
        }
    }

    fn eval_matrix(
        &self,
        rows: usize,
        cols: usize,
        data: &[Expr],
        ctx: &EvalContext<'_>,
    ) -> Result<Value, ValueError> {
        match self.eval_elements(data, ctx)? {
            EvaluatedSequence::Values(values) => Value::matrix(rows, cols, values),
            EvaluatedSequence::Sentinel(sentinel) => Ok(*sentinel),
        }
    }

    /// Values of arguments that have to be there: a missing one makes the
    /// whole result missing.
    fn eval_sequence(
        &self,
        exprs: &[Expr],
        ctx: &EvalContext<'_>,
    ) -> Result<EvaluatedSequence, ValueError> {
        let sequence = self.eval_elements(exprs, ctx)?;
        if let EvaluatedSequence::Values(values) = &sequence
            && values.iter().any(|value| matches!(value, Value::Undefined))
        {
            return Ok(EvaluatedSequence::Sentinel(Box::new(Value::Undefined)));
        }
        Ok(sequence)
    }

    /// Values of array elements or arguments, which may be missing.
    fn eval_elements(
        &self,
        exprs: &[Expr],
        ctx: &EvalContext<'_>,
    ) -> Result<EvaluatedSequence, ValueError> {
        let mut values = Vec::with_capacity(exprs.len());
        let mut first_error: Option<Box<Value>> = None;
        for expr in exprs {
            match self.eval_in(expr, ctx)? {
                value @ Value::Error(_) => {
                    if first_error.is_none() {
                        first_error = Some(Box::new(value));
                    }
                }
                value => values.push(value),
            }
        }
        if let Some(error) = first_error {
            return Ok(EvaluatedSequence::Sentinel(error));
        }
        Ok(EvaluatedSequence::Values(values))
    }

    fn eval_range(
        &self,
        start: &Expr,
        next: Option<&Expr>,
        end: &Expr,
        ctx: &EvalContext<'_>,
    ) -> Result<Value, ValueError> {
        let start_value = self.eval_in(start, ctx)?;
        let next_value = match next {
            Some(expr) => Some(self.eval_in(expr, ctx)?),
            None => None,
        };
        let end_value = self.eval_in(end, ctx)?;
        let mut refs = vec![&start_value, &end_value];
        if let Some(value) = &next_value {
            refs.push(value);
        }
        if let Some(sentinel) = sentinel_many(refs) {
            return Ok(sentinel);
        }
        let start_ep = real_endpoint(&start_value)?;
        let next_ep = match &next_value {
            Some(value) => Some(real_endpoint(value)?),
            None => None,
        };
        let end_ep = real_endpoint(&end_value)?;
        if start_ep.dim != end_ep.dim {
            return Err(ValueError::DimensionMismatch);
        }
        if let Some(next_ep) = &next_ep
            && next_ep.dim != start_ep.dim
        {
            return Err(ValueError::DimensionMismatch);
        }
        let step = match &next_ep {
            Some(next_ep) => next_ep.si - start_ep.si,
            None => {
                // Reference Mathcad Help `range_operators.html`: a range with
                // units must provide an explicit second value; default step 1
                // applies only to plain dimensionless numbers.
                if !start_ep.dim.is_dimensionless() || start_ep.display.is_some() {
                    return Err(ValueError::InvalidRange(
                        "a range with units requires an explicit step".into(),
                    ));
                }
                // RngVal.mkRange2 chooses +1 or -1 from endpoint order.
                if end_ep.si >= start_ep.si { 1.0 } else { -1.0 }
            }
        };
        let display = start_ep
            .display
            .clone()
            .or_else(|| next_ep.as_ref().and_then(|ep| ep.display.clone()))
            .or_else(|| end_ep.display.clone());
        RangeValue::new(start_ep.si, step, end_ep.si, start_ep.dim, display).map(Value::Range)
    }

    #[inline(never)]
    fn eval_index<'v>(
        &'v self,
        target: &Expr,
        indices: &[Expr],
        ctx: &EvalContext<'v>,
    ) -> Result<Operand<'v>, ValueError> {
        let missing_reads = ctx.allows_missing_reads(target);
        let target = self.eval_operand(target, ctx)?;
        if !missing_reads && let ([index], Operand::Ref(Value::Vector(items))) = (indices, &target)
        {
            let index = self.eval_operand(index, ctx)?;
            if let Operand::Real(x) = index {
                let index = Value::Number(Number::Real(x));
                let index = checked_index(&index, "index", items.len(), self.origin)?;
                return Ok(Operand::borrowed(&items[index]));
            }
            return self
                .index_value(target.into_value(), &[index.into_value()], false)
                .map(Operand::Owned);
        }
        let mut index_values = Vec::with_capacity(indices.len());
        for index in indices {
            index_values.push(self.eval_in(index, ctx)?);
        }
        // A matrix of one column or row is a vector as well.
        if !missing_reads
            && let ([index @ Value::Number(_)], Operand::Ref(Value::Matrix(matrix))) =
                (&index_values[..], &target)
            && (matrix.cols == 1 || matrix.rows == 1)
        {
            validate_matrix(matrix)?;
            let index = checked_index(index, "index", matrix.data.len(), self.origin)?;
            return Ok(Operand::borrowed(&matrix.data[index]));
        }
        if !missing_reads
            && let ([row, col], Operand::Ref(Value::Matrix(matrix))) = (&index_values[..], &target)
            && matches!((row, col), (Value::Number(_), Value::Number(_)))
        {
            validate_matrix(matrix)?;
            let row = checked_index(row, "row", matrix.rows, self.origin)?;
            let col = checked_index(col, "column", matrix.cols, self.origin)?;
            return Ok(Operand::borrowed(&matrix.data[row * matrix.cols + col]));
        }
        self.index_value(target.into_value(), &index_values, missing_reads)
            .map(Operand::Owned)
    }

    #[inline(never)]
    fn index_value(
        &self,
        target_value: Value,
        index_values: &[Value],
        missing_reads: bool,
    ) -> Result<Value, ValueError> {
        if let Some(sentinel) =
            sentinel_many(std::iter::once(&target_value).chain(index_values.iter()))
        {
            return Ok(sentinel);
        }
        match target_value {
            Value::Vector(items) => {
                if index_values.len() != 1 {
                    return Err(ValueError::InvalidArgument(format!(
                        "vector indexing expects 1 index, got {}",
                        index_values.len()
                    )));
                }
                let index = match checked_index(&index_values[0], "index", items.len(), self.origin)
                {
                    Ok(index) => index,
                    Err(ValueError::IndexOutOfBounds { index, .. })
                        if missing_reads && index != usize::MAX =>
                    {
                        return Ok(zero_fill_for(items.first(), &zero_value()));
                    }
                    Err(error) => return Err(error),
                };
                items
                    .get(index)
                    .cloned()
                    .ok_or_else(|| ValueError::InvalidArgument("vector index out of range".into()))
            }
            Value::Matrix(matrix) => {
                validate_matrix(&matrix)?;
                if let [index] = index_values
                    && (matrix.cols == 1 || matrix.rows == 1)
                {
                    let index = match checked_index(index, "index", matrix.data.len(), self.origin)
                    {
                        Ok(index) => index,
                        Err(ValueError::IndexOutOfBounds { index, .. })
                            if missing_reads && index != usize::MAX =>
                        {
                            return Ok(zero_fill_for(matrix.data.first(), &zero_value()));
                        }
                        Err(error) => return Err(error),
                    };
                    return Ok(matrix.data[index].clone());
                }
                if index_values.len() != 2 {
                    return Err(ValueError::InvalidArgument(format!(
                        "matrix indexing expects 2 indices, got {}",
                        index_values.len()
                    )));
                }
                let row = match checked_index(&index_values[0], "row", matrix.rows, self.origin) {
                    Ok(row) => row,
                    Err(ValueError::IndexOutOfBounds { index, .. })
                        if missing_reads && index != usize::MAX =>
                    {
                        return Ok(zero_fill_for(matrix.data.first(), &zero_value()));
                    }
                    Err(error) => return Err(error),
                };
                let col = match checked_index(&index_values[1], "column", matrix.cols, self.origin)
                {
                    Ok(col) => col,
                    Err(ValueError::IndexOutOfBounds { index, .. })
                        if missing_reads && index != usize::MAX =>
                    {
                        return Ok(zero_fill_for(matrix.data.first(), &zero_value()));
                    }
                    Err(error) => return Err(error),
                };
                matrix
                    .data
                    .get(row * matrix.cols + col)
                    .cloned()
                    .ok_or_else(|| {
                        ValueError::InvalidArgument(
                            "matrix data length does not match its shape".into(),
                        )
                    })
            }
            Value::Range(range) => {
                if index_values.len() != 1 {
                    return Err(ValueError::InvalidArgument(format!(
                        "range indexing expects 1 index, got {}",
                        index_values.len()
                    )));
                }
                let index = checked_index(&index_values[0], "index", range.len(), self.origin)?;
                range.element(index)
            }
            other => Err(ValueError::TypeMismatch {
                expected: "a vector, matrix or range",
                found: other.kind(),
            }),
        }
    }

    fn eval_logical(
        &self,
        op: LogicalOp,
        lhs: &Expr,
        rhs: &Expr,
        ctx: &EvalContext<'_>,
    ) -> Result<Value, ValueError> {
        let left = self.eval_in(lhs, ctx)?;
        if let Some(sentinel) = sentinel_single(&left) {
            return Ok(sentinel);
        }
        let left_bool = match left {
            Value::Bool(flag) => flag,
            other => {
                return Err(ValueError::TypeMismatch {
                    expected: "a boolean",
                    found: other.kind(),
                });
            }
        };
        match op {
            LogicalOp::And if !left_bool => return Ok(Value::Bool(false)),
            LogicalOp::Or if left_bool => return Ok(Value::Bool(true)),
            _ => {}
        }
        let right = self.eval_in(rhs, ctx)?;
        if let Some(sentinel) = sentinel_single(&right) {
            return Ok(sentinel);
        }
        match right {
            Value::Bool(flag) => Ok(Value::Bool(flag)),
            other => Err(ValueError::TypeMismatch {
                expected: "a boolean",
                found: other.kind(),
            }),
        }
    }

    #[inline(never)]
    fn eval_call<'v>(
        &'v self,
        name: &str,
        args: &[Expr],
        ctx: &EvalContext<'v>,
    ) -> Result<Operand<'v>, ValueError> {
        if name.eq_ignore_ascii_case("if") {
            return self.eval_if(args, ctx);
        }
        if is_vectorize_name(name) {
            return self.eval_vectorize_call(args, ctx).map(Operand::Owned);
        }
        self.eval_regular_call(name, args, ctx)
    }

    #[inline(never)]
    fn eval_vectorize_call(
        &self,
        args: &[Expr],
        ctx: &EvalContext<'_>,
    ) -> Result<Value, ValueError> {
        if args.len() != 1 {
            return Err(wrong_arity("vectorize", "1", args.len()));
        }
        self.eval_in(&args[0], &ctx.vectorized())
    }

    #[inline(never)]
    fn eval_regular_call<'v>(
        &'v self,
        name: &str,
        args: &[Expr],
        ctx: &EvalContext<'v>,
    ) -> Result<Operand<'v>, ValueError> {
        let Some(bound) = self.callable(name, ctx) else {
            if is_symbolic_only(NameLabel::base(name)) {
                return Err(ValueError::InvalidArgument(format!(
                    "{name} works with → instead of ="
                )));
            }
            return self.eval_unbound_call(builtin_name(name)?, args, ctx);
        };
        let name = NameLabel::base(name);
        match self.prepare_bound_call(bound, args, ctx)? {
            PreparedBoundCall::Sentinel(sentinel) => Ok(Operand::Owned(*sentinel)),
            PreparedBoundCall::Function(function, values) => self
                .call_function(name, function, values, ctx)
                .map(Operand::Owned),
        }
    }

    /// Call a builtin, or report a name nothing defines.
    #[inline(never)]
    fn eval_unbound_call<'v>(
        &'v self,
        name: &str,
        args: &[Expr],
        ctx: &EvalContext<'v>,
    ) -> Result<Operand<'v>, ValueError> {
        if name.eq_ignore_ascii_case("root") {
            return self.eval_root_call(args, ctx).map(Operand::Owned);
        }
        if name.eq_ignore_ascii_case("Jacob") {
            return self.eval_jacobian(args, ctx).map(Operand::Owned);
        }
        if name == solvers::SOLUTION_LOOKUP {
            return self.eval_solution(name, args, ctx).map(Operand::Owned);
        }
        if let [arg] = args
            && let Some(function) = fast_unary_builtin(name)
        {
            return self.eval_unary_builtin(name, function, arg, ctx);
        }
        if let Some(derivative) = self.prime_derivative(name, ctx) {
            let derivative = derivative?;
            return match self.eval_call_args(args, ctx)? {
                EvaluatedSequence::Sentinel(sentinel) => Ok(Operand::Owned(*sentinel)),
                EvaluatedSequence::Values(values) => self
                    .call_function(name, &derivative, values, ctx)
                    .map(Operand::Owned),
            };
        }
        self.eval_builtin_call(name, args, ctx).map(Operand::Owned)
    }

    /// Function denoted by an undefined name with the prime operator: `f′′` is
    /// the second derivative of the one-argument function `f`.
    ///
    /// `None` without the operator or without a function before it.
    #[inline(never)]
    fn prime_derivative(
        &self,
        name: &str,
        ctx: &EvalContext<'_>,
    ) -> Option<Result<Arc<FunctionValue>, ValueError>> {
        let (base, order, function) = prime_derivative_bases(name).find_map(|(base, order)| {
            match lookup_callable(base, ctx, &self.vars) {
                Some(bound) => match bound_callable(bound) {
                    Ok(BoundCallable::Function(function)) => Some((base, order, Some(function))),
                    // A variable: `x′` is simply not defined.
                    _ => None,
                },
                None => (fast_unary_builtin(base).is_some() || function_doc(base).is_some())
                    .then_some((base, order, None)),
            }
        })?;
        let mut captured = HashMap::new();
        if let Some(function) = function {
            if function.params.len() != 1 {
                return Some(Err(ValueError::InvalidArgument(format!(
                    "{name} needs a function of one argument"
                ))));
            }
            captured.insert(base.to_string(), Value::Function(Arc::clone(function)));
        }
        // The body calls `base`, so the parameter needs another name.
        let param = if base == "x" { "t" } else { "x" }.to_string();
        let body = Expr::Derivative {
            var: param.clone(),
            order: Some(Box::new(Expr::Number(f64::from(order)))),
            body: Box::new(Expr::Call {
                name: base.to_string(),
                args: vec![Expr::Ident(param.clone())],
            }),
        };
        Some(Ok(Arc::new(FunctionValue::new(
            Some(name.to_string()),
            vec![param],
            Arc::new(body),
            Arc::new(captured),
        ))))
    }

    #[inline(never)]
    fn prepare_bound_call<'v>(
        &self,
        bound: Binding<'v>,
        args: &[Expr],
        ctx: &EvalContext<'_>,
    ) -> Result<PreparedBoundCall<'v>, ValueError> {
        let bound = bound_callable(bound)?;
        let args = self.eval_call_args(args, ctx)?;
        match bound {
            BoundCallable::Sentinel(bound_sentinel) => match args {
                EvaluatedSequence::Sentinel(arg_sentinel) => {
                    let combined = sentinel_many([bound_sentinel.as_ref(), arg_sentinel.as_ref()])
                        .unwrap_or_else(|| arg_sentinel.as_ref().clone());
                    Ok(PreparedBoundCall::Sentinel(Box::new(combined)))
                }
                EvaluatedSequence::Values(_) => Ok(PreparedBoundCall::Sentinel(bound_sentinel)),
            },
            BoundCallable::Function(function) => match args {
                EvaluatedSequence::Sentinel(arg_sentinel) => {
                    Ok(PreparedBoundCall::Sentinel(arg_sentinel))
                }
                EvaluatedSequence::Values(values) => {
                    Ok(PreparedBoundCall::Function(function, values))
                }
            },
        }
    }

    /// Call a one-argument numeric builtin without building an argument list.
    #[inline(never)]
    fn eval_unary_builtin<'v>(
        &self,
        name: &str,
        function: UnaryBuiltin,
        arg: &Expr,
        ctx: &EvalContext<'v>,
    ) -> Result<Operand<'v>, ValueError> {
        let value = match self.eval_operand(arg, ctx)? {
            Operand::Real(x) => return function(Number::Real(x)).map(Operand::number),
            other => other.into_value(),
        };
        if let Some(sentinel) = sentinel_single(&value) {
            return Ok(Operand::Owned(sentinel));
        }
        self.dispatch_builtin(name, name, &[value], ctx)
            .map(Operand::Owned)
    }

    #[inline(never)]
    fn eval_builtin_call(
        &self,
        name: &str,
        args: &[Expr],
        ctx: &EvalContext<'_>,
    ) -> Result<Value, ValueError> {
        let lowered = lowercase_name(name);
        if let [arg] = args {
            // Builtins only read their arguments, so a bound array can be
            // passed without copying it.
            let value = self.eval_operand(arg, ctx)?.into_cow();
            return match sentinel_single(&value) {
                Some(sentinel) if !accepts_missing_values(&lowered) => Ok(sentinel),
                _ => self.dispatch_builtin(name, &lowered, std::slice::from_ref(&*value), ctx),
            };
        }
        let values = match self.eval_call_args(args, ctx)? {
            EvaluatedSequence::Values(values) => values,
            EvaluatedSequence::Sentinel(sentinel) => return Ok(*sentinel),
        };
        if !accepts_missing_values(&lowered)
            && let Some(sentinel) = sentinel_many(&values)
        {
            return Ok(sentinel);
        }
        self.dispatch_builtin(name, &lowered, &values, ctx)
    }

    #[inline(never)]
    fn eval_call_args(
        &self,
        args: &[Expr],
        ctx: &EvalContext<'_>,
    ) -> Result<EvaluatedSequence, ValueError> {
        // Builtin and user calls both evaluate arguments eagerly left-to-right
        // and propagate errors.
        self.eval_elements(args, ctx)
    }

    #[inline(never)]
    fn call_function(
        &self,
        call_name: &str,
        function: &Arc<FunctionValue>,
        args: Vec<Value>,
        ctx: &EvalContext<'_>,
    ) -> Result<Value, ValueError> {
        self.check_stopped()?;
        check_call(function, call_name, args.len(), ctx.depth)?;
        if let Some(native) = function.native() {
            return native(&args);
        }
        let recursive = ctx
            .frame
            .is_some_and(|caller| Arc::ptr_eq(caller.function, function));
        // The outermost self-call shows that a function is recursive. If the
        // compiled form cannot finish it, everything below is interpreted.
        if recursive
            && ctx.frame.is_some_and(|caller| !caller.recursive)
            && let Some(result) = compiled::call_recursive(self, function, &args, ctx)
        {
            return Ok(result);
        }
        if let Some(result) = compiled::call_looping(self, function, &args, ctx) {
            return Ok(result);
        }
        let frame = CallFrame {
            function,
            args,
            recursive,
        };
        self.eval_in(&function.body, &EvalContext::call(&frame, ctx))
    }

    #[inline(never)]
    fn eval_real_bound(&self, expr: &Expr, ctx: &EvalContext<'_>) -> Result<RealBound, ValueError> {
        match expr {
            Expr::Number(x) if x.is_infinite() => {
                if x.is_sign_positive() {
                    return Ok(RealBound::PosInfinity);
                }
                return Ok(RealBound::NegInfinity);
            }
            Expr::Neg(inner) => match inner.as_ref() {
                Expr::Number(x) if x.is_infinite() => {
                    return Ok(if x.is_sign_positive() {
                        RealBound::NegInfinity
                    } else {
                        RealBound::PosInfinity
                    });
                }
                Expr::Ident(name) if matches!(name.as_str(), "∞" | "infinity") => {
                    return Ok(RealBound::NegInfinity);
                }
                _ => {}
            },
            Expr::Ident(name) if matches!(name.as_str(), "∞" | "infinity") => {
                return Ok(RealBound::PosInfinity);
            }
            _ => {}
        }
        let val = self.eval_in(expr, &ctx.scalar())?;
        RealBound::from_value(&val)
    }

    #[inline(never)]
    fn eval_derivative(
        &self,
        var: &str,
        order_expr: Option<&Expr>,
        body: &Expr,
        ctx: &EvalContext<'_>,
    ) -> Result<Value, ValueError> {
        let scalar_ctx = ctx.scalar();
        let order = match order_expr {
            Some(expr) => {
                let ord_val = self.eval_in(expr, &scalar_ctx)?;
                if let Some(sentinel) = sentinel_single(&ord_val) {
                    return Ok(sentinel);
                }
                calculus::validate_derivative_order(&ord_val)?
            }
            None => 1,
        };
        let point = self.lookup_ident(var, &scalar_ctx)?;
        if let Some(sentinel) = sentinel_single(&point) {
            return Ok(sentinel);
        }
        let sampler = Sampler::body(self, var, body, &scalar_ctx);
        calculus::numeric_derivative(&point, order, |sample| sampler.sample(sample))
    }

    #[inline(never)]
    fn eval_integral(
        &self,
        var: &str,
        lower_expr: &Expr,
        upper_expr: &Expr,
        body: &Expr,
        algorithm: IntegralAlgorithm,
        ctx: &EvalContext<'_>,
    ) -> Result<Value, ValueError> {
        let scalar_ctx = ctx.scalar();
        let lower = self.eval_real_bound(lower_expr, &scalar_ctx)?;
        let upper = self.eval_real_bound(upper_expr, &scalar_ctx)?;
        let sampler = Sampler::body(self, var, body, &scalar_ctx);
        calculus::numeric_integral(lower, upper, self.tol, algorithm, |sample| {
            sampler.sample(sample)
        })
    }

    #[inline(never)]
    fn eval_iteration(
        &self,
        var: &str,
        bounds: &IterationBounds,
        body: &Expr,
        is_product: bool,
        ctx: &EvalContext<'_>,
    ) -> Result<Value, ValueError> {
        let scalar_ctx = ctx.scalar();
        let mut acc: Option<Operand<'_>> = None;
        let op = if is_product { BinOp::Mul } else { BinOp::Add };

        let sampler = Sampler::body(self, var, body, &scalar_ctx);
        type Total<'v> = Option<Operand<'v>>;
        let step_value =
            |acc: &mut Total<'_>, iter_val: Value| -> Result<Option<Value>, ValueError> {
                let term = match sampler.sample(iter_val)? {
                    Value::Number(Number::Real(x)) => Operand::Real(x),
                    value => {
                        if let Some(sentinel) = sentinel_single(&value) {
                            return Ok(Some(sentinel));
                        }
                        Operand::Owned(value)
                    }
                };
                *acc = Some(match (acc.take(), term) {
                    (None, term) => term,
                    (Some(Operand::Real(a)), Operand::Real(b)) => {
                        real_binary_op(op, a, b).map(Operand::number)?
                    }
                    (Some(prev), term) => Operand::Owned(apply_binary_op(
                        op,
                        &prev.into_cow(),
                        &term.into_cow(),
                        self.rules,
                    )?),
                });
                Ok(None)
            };

        match bounds {
            IterationBounds::Bounds { lower, upper } => {
                let lo_val = self.eval_in(lower, &scalar_ctx)?;
                let hi_val = self.eval_in(upper, &scalar_ctx)?;
                if let Some(sentinel) = sentinel_many([&lo_val, &hi_val]) {
                    return Ok(sentinel);
                }
                let lo = integer_bound(&lo_val, "lower bound")?;
                let hi = integer_bound(&hi_val, "upper bound")?;
                if lo > hi {
                    return Ok(Value::Number(Number::Real(if is_product {
                        1.0
                    } else {
                        0.0
                    })));
                }
                let count = hi.checked_sub(lo).and_then(|d| d.checked_add(1)).ok_or(
                    ValueError::RangeTooLong {
                        limit: MAX_SUM_PRODUCT_ITERATIONS,
                    },
                )?;
                if count as usize > MAX_SUM_PRODUCT_ITERATIONS {
                    return Err(ValueError::RangeTooLong {
                        limit: MAX_SUM_PRODUCT_ITERATIONS,
                    });
                }
                let walk = RealWalk::integers(lo, count as usize);
                if let Some(total) = sampler.fold(is_product, walk) {
                    return Ok(total);
                }
                for item in walk {
                    let item = Value::Number(Number::Real(item));
                    if let Some(sentinel) = step_value(&mut acc, item)? {
                        return Ok(sentinel);
                    }
                }
            }
            IterationBounds::Range(range_expr) => {
                let source = self.eval_in(range_expr, &scalar_ctx)?;
                if let Some(sentinel) = sentinel_single(&source) {
                    return Ok(sentinel);
                }
                match source {
                    Value::Range(range) => {
                        if range.len() > MAX_SUM_PRODUCT_ITERATIONS {
                            return Err(ValueError::RangeTooLong {
                                limit: MAX_SUM_PRODUCT_ITERATIONS,
                            });
                        }
                        if let Some(walk) = range.real_elements()
                            && let Some(total) = sampler.fold(is_product, walk)
                        {
                            return Ok(total);
                        }
                        for idx in 0..range.len() {
                            let elem = range.element(idx)?;
                            if let Some(sentinel) = step_value(&mut acc, elem)? {
                                return Ok(sentinel);
                            }
                        }
                    }
                    Value::Vector(items) => {
                        if items.len() > MAX_SUM_PRODUCT_ITERATIONS {
                            return Err(ValueError::RangeTooLong {
                                limit: MAX_SUM_PRODUCT_ITERATIONS,
                            });
                        }
                        for item in items {
                            if let Some(sentinel) = step_value(&mut acc, item)? {
                                return Ok(sentinel);
                            }
                        }
                    }
                    other => {
                        return Err(ValueError::TypeMismatch {
                            expected: "a range or vector",
                            found: other.kind(),
                        });
                    }
                }
            }
        }

        Ok(acc
            .unwrap_or(Operand::Real(if is_product { 1.0 } else { 0.0 }))
            .into_value())
    }

    #[inline(never)]
    fn eval_gradient(
        &self,
        vars: &[String],
        body: &Expr,
        ctx: &EvalContext<'_>,
    ) -> Result<Value, ValueError> {
        if vars.is_empty() {
            return Err(ValueError::InvalidArgument(
                "gradient requires at least one variable".into(),
            ));
        }
        let mut components = Vec::with_capacity(vars.len());
        for var in vars {
            let partial = self.eval_derivative(var, None, body, ctx)?;
            if let Some(sentinel) = sentinel_single(&partial) {
                return Ok(sentinel);
            }
            components.push(partial);
        }
        Value::vector(components)
    }

    #[inline(never)]
    fn eval_limit(
        &self,
        var: &str,
        target_expr: &Expr,
        direction: LimitDirection,
        body: &Expr,
        ctx: &EvalContext<'_>,
    ) -> Result<Value, ValueError> {
        let scalar_ctx = ctx.scalar();
        let target = self.eval_real_bound(target_expr, &scalar_ctx)?;
        let sampler = Sampler::body(self, var, body, &scalar_ctx);
        calculus::numeric_limit(target, direction, self.tol, |sample| sampler.sample(sample))
    }

    #[inline(never)]
    fn eval_if<'v>(
        &'v self,
        args: &[Expr],
        ctx: &EvalContext<'v>,
    ) -> Result<Operand<'v>, ValueError> {
        if args.len() != 3 {
            return Err(wrong_arity("if", "3", args.len()));
        }
        match self.eval_if_condition(&args[0], ctx)? {
            IfDecision::Return(value) => Ok(Operand::Owned(*value)),
            IfDecision::Vectorized(shape, condition) => self
                .eval_vectorized_if(shape, &condition, &args[1], &args[2], ctx)
                .map(Operand::Owned),
            IfDecision::Select(flag) => {
                let branch = if flag { &args[1] } else { &args[2] };
                self.eval_operand(branch, ctx)
            }
        }
    }

    #[inline(never)]
    fn eval_if_condition(
        &self,
        cond_expr: &Expr,
        ctx: &EvalContext<'_>,
    ) -> Result<IfDecision, ValueError> {
        let condition = self.eval_in(cond_expr, ctx)?;
        if let Some(sentinel) = sentinel_single(&condition) {
            return Ok(IfDecision::Return(Box::new(sentinel)));
        }
        if ctx.vectorized
            && let Some(shape) = array_shape(&condition)
        {
            return Ok(IfDecision::Vectorized(shape, Box::new(condition)));
        }
        match condition {
            Value::Bool(flag) => Ok(IfDecision::Select(flag)),
            other => Err(ValueError::TypeMismatch {
                expected: "a boolean",
                found: other.kind(),
            }),
        }
    }

    #[inline(never)]
    fn eval_vectorized_if(
        &self,
        shape: ValueArrayShape,
        condition: &Value,
        then_expr: &Expr,
        else_expr: &Expr,
        ctx: &EvalContext<'_>,
    ) -> Result<Value, ValueError> {
        let then_value = self.eval_in(then_expr, ctx)?;
        let else_value = self.eval_in(else_expr, ctx)?;
        vectorized_select(shape, condition, &then_value, &else_value)
    }

    /// Calls a built-in function. A matrix of one column is a vector, and
    /// functions of numbers work on every element of vectors.
    fn dispatch_builtin(
        &self,
        original: &str,
        name: &str,
        args: &[Value],
        ctx: &EvalContext<'_>,
    ) -> Result<Value, ValueError> {
        let is_column = |value: &Value| matches!(value, Value::Matrix(matrix) if matrix.cols == 1);
        let is_list = |value: &Value| matches!(value, Value::Vector(_)) || is_column(value);
        let is_matrix = |value: &Value| matches!(value, Value::Matrix(matrix) if matrix.cols != 1);
        if args.iter().any(is_list)
            && !args.iter().any(is_matrix)
            && crate::stdlib::maps_over_vectors(name, args)
        {
            return map_over_value_args(args, |items| {
                self.dispatch_array_builtin(original, name, &items, ctx)
            });
        }
        match self.dispatch_array_builtin(original, name, args, ctx) {
            Err(mismatch @ ValueError::TypeMismatch { .. }) if args.iter().any(is_column) => {
                let columns = crate::stdlib::columns_as_vectors(args);
                match self.dispatch_array_builtin(original, name, &columns, ctx) {
                    // It wants a matrix after all.
                    Err(ValueError::TypeMismatch {
                        found: ValueKind::Vector,
                        ..
                    }) => Err(mismatch),
                    result => result,
                }
            }
            result => result,
        }
    }

    fn dispatch_array_builtin(
        &self,
        original: &str,
        name: &str,
        args: &[Value],
        ctx: &EvalContext<'_>,
    ) -> Result<Value, ValueError> {
        let exact = self.rules.exact_comparisons;
        let first_character = if self.rules.strings_from_origin {
            self.origin
        } else {
            0
        };
        // Mathcad's uppercase truncation functions take a second argument with
        // units (`Floor(z, y) = y * floor(z / y)`), distinct from lowercase.
        match original {
            "Floor" => return builtin_multiple_round("Floor", args, RoundMode::Floor, exact),
            "Ceil" => return builtin_multiple_round("Ceil", args, RoundMode::Ceil, exact),
            "Round" => return builtin_multiple_round("Round", args, RoundMode::Round, exact),
            "Rank" => {
                return crate::stdlib::data_analysis::dispatch(original, name, args, self.origin)
                    .unwrap_or_else(|| Err(ValueError::UnknownFunction(original.into())));
            }
            "Trunc" => return builtin_multiple_round("Trunc", args, RoundMode::Trunc, exact),
            _ => {}
        }
        match name {
            "polyroots" | "polyroots_0" | "polyroots_1" | "polyroots_2" => {
                self.eval_polyroots_builtin(args)
            }
            "sin" => unary_number(name, args, Number::sin),
            "cos" => unary_number(name, args, Number::cos),
            "tan" => unary_number(name, args, Number::tan),
            "asin" => unary_number(name, args, Number::asin),
            "acos" => unary_number(name, args, Number::acos),
            "atan" => unary_number(name, args, Number::atan),
            "sinh" => unary_number(name, args, Number::sinh),
            "cosh" => unary_number(name, args, Number::cosh),
            "tanh" => unary_number(name, args, Number::tanh),
            "asinh" => unary_number(name, args, Number::asinh),
            "acosh" => unary_number(name, args, Number::acosh),
            "atanh" => unary_number(name, args, Number::atanh),
            "exp" => unary_number(name, args, Number::exp),
            "ln" => unary_number(name, args, Number::ln),
            "ln0" => unary_number(name, args, Number::ln_or_floor),
            "log" => builtin_log(args),
            "log10" => unary_number(name, args, Number::log10),
            "log2" => unary_number(name, args, Number::log2),
            "sqrt" => builtin_sqrt(args),
            "cbrt" => builtin_cbrt(args),
            "abs" => builtin_abs(args),
            "re" => builtin_re(args),
            "im" => builtin_im(args),
            "conj" | "conjugate" | "op_conjugate" | "conj_op" | "x̄" => builtin_conj(args),
            "arg" => builtin_arg(args),
            "polar" | "∠" | "op_polar" => builtin_polar(args),
            "to_unit" => builtin_to_unit(args),
            "ceil" => builtin_round(name, args, RoundMode::Ceil, exact),
            "floor" => builtin_round(name, args, RoundMode::Floor, exact),
            "round" => builtin_round_places(args),
            "trunc" => builtin_round(name, args, RoundMode::Trunc, exact),
            "sign" => builtin_sign(name, args),
            "signum" => builtin_signum(args),
            "csgn" => builtin_csgn(args),
            "atan2" => builtin_atan2(args),
            "mod" | "modulo" => builtin_mod(args),
            "min" => builtin_minmax(name, args, false),
            "max" => builtin_minmax(name, args, true),
            "factor" | "factorial" | "fact" | "!" | "op_factorial" => builtin_factorial(args),
            "percent" | "%" | "op_percent" => builtin_percent(args),
            "xor" | "⊕" | "op_xor" => builtin_xor(args),
            "element_of" | "elementof" | "∈" | "is_element_of" => builtin_element_of(args),
            "rows" => builtin_rows(args),
            "cols" => builtin_cols(args),
            "length" => builtin_length(args),
            "last" => builtin_last(args, self.origin),
            "identity" => builtin_identity(args),
            "diag" => builtin_diag(args),
            "submatrix" => builtin_submatrix(args, self.origin),
            "augment" => builtin_augment(args),
            "stack" => builtin_stack(args),
            "reverse" => builtin_reverse(args),
            "matrix" => self.eval_matrix_builtin(args, ctx),
            "transpose" | "op_transpose" | "matrix_transpose" | "ᵀ" | "transpose_op" => {
                builtin_transpose(args)
            }
            "det" | "determinant" | "op_det" => builtin_determinant(args),
            "inverse" | "inv" | "matrix_inverse" | "op_inverse" | "m_inv" => {
                invert(one_arg("inverse", args)?, self.rules)
            }
            "matrow" | "matrixrow" | "matrix_row" | "row_selector" | "row" | "op_matrow" => {
                builtin_matrow(args, self.origin)
            }
            "matcol" | "matrixcol" | "matrix_column" | "column_selector" | "col" | "column"
            | "op_matcol" => builtin_matcol(args, self.origin),
            "tr" | "trace" => builtin_trace(args),
            "rank" => builtin_rank(args),
            "rref" => builtin_rref(args),
            "norm1" => builtin_norm(args, MatrixNorm::One),
            "norm2" => builtin_norm(args, MatrixNorm::Two),
            "norme" => builtin_norm(args, MatrixNorm::Euclidean),
            "normi" => builtin_norm(args, MatrixNorm::Infinity),
            "cond1" => builtin_cond(args, MatrixNorm::One),
            "cond2" => builtin_cond(args, MatrixNorm::Two),
            "conde" => builtin_cond(args, MatrixNorm::Euclidean),
            "condi" => builtin_cond(args, MatrixNorm::Infinity),
            "lsolve" => builtin_lsolve(args),
            "lu" => builtin_lu(args),
            "qr" => builtin_qr(args),
            "cholesky" => builtin_cholesky(args),
            "svd" => builtin_svd(args),
            "svds" => builtin_svds(args),
            "geninv" => builtin_geninv(args),
            "eigenvals" => builtin_eigenvals(args),
            "eigenvecs" => builtin_eigenvecs(args),
            "eigenvec" => builtin_eigenvec(args),
            "genvals" => {
                let (a, b) = crate::stdlib::util::two_args("genvals", args)?;
                linalg::genvals(a, b)
            }
            "genvecs" if (2..=3).contains(&args.len()) => linalg::genvecs(args),
            "genvecs" => Err(wrong_arity("genvecs", "2 or 3", args.len())),
            "kronecker" => {
                let (a, b) = crate::stdlib::util::two_args("kronecker", args)?;
                linalg::kronecker(a, b)
            }
            "norm" => linalg::vector_norm(one_arg("norm", args)?),
            "ε" => crate::stdlib::points::permutation_sign(args, self.origin),
            "sort" => builtin_sort(args),
            "csort" => builtin_csort(args, self.origin),
            "rsort" => builtin_rsort(args, self.origin),
            "match" => builtin_match(args, self.origin),
            "lookup" => builtin_lookup(args, self.origin),
            "vlookup" => builtin_vlookup(args, self.origin),
            "hlookup" => builtin_hlookup(args, self.origin),
            "vhlookup" => builtin_vhlookup(args, self.origin),
            "gcd" => builtin_gcd(args),
            "lcm" => builtin_lcm(args),
            "dot" => builtin_dot(args),
            "cross" | "cross_product" | "crossprod" | "×" | "op_cross" => builtin_cross(args),
            "values" => builtin_values(args),
            "sum" => builtin_sum_product(name, args, false),
            "product" => builtin_sum_product(name, args, true),
            "vector_sum" | "vectorsum" | "vsum" | "sigmasum" | "∑" | "op_sigmasum" => {
                builtin_sigma_sum_product(name, args, false)
            }
            "vector_product" | "vectorproduct" | "sigmaproduct" | "∏" | "op_sigmaproduct" => {
                builtin_sigma_sum_product(name, args, true)
            }
            "genfit" | "genfit2" | "linfit" | "leastsquaresfit" | "confidence" => {
                self.eval_callable_builtin(name, args, ctx)
            }
            "deriv" | "pderiv" | "derivative" => self.eval_deriv_builtin(name, args, ctx),
            "integral" | "integrate" => {
                self.eval_integral_builtin(name, args, IntegralAlgorithm::Auto, ctx)
            }
            "romberg" => self.eval_integral_builtin(name, args, IntegralAlgorithm::Romberg, ctx),
            "limit" => self.eval_limit_builtin(name, args, LimitDirection::TwoSided, ctx),
            "limitleft" => self.eval_limit_builtin(name, args, LimitDirection::Left, ctx),
            "limitright" => self.eval_limit_builtin(name, args, LimitDirection::Right, ctx),
            "gradient" | "grad" => self.eval_gradient_builtin(name, args, ctx),
            "readcsv" | "writecsv" | "readprn" | "writeprn" | "appendprn" | "readtext"
            | "writetext" | "readexcel" | "writeexcel" | "read_image" | "readimage"
            | "readfile" | "writefile" | "readbin" | "writebin" | "getwavinfo" | "readwav"
            | "writewav" | "readbmp" | "writebmp" | "readrgb" | "writergb" | "read_red"
            | "read_green" | "read_blue" | "read_hls" | "write_hls" | "read_hsv" | "write_hsv"
            | "read_hls_sat" | "read_hsv_sat" | "read_hue" | "read_light" | "read_value" => {
                self.eval_io_builtin(original, name, args)
            }
            "createmesh" | "create_mesh" | "createmesh3" | "mc_createmesh" => {
                self.eval_create_mesh_builtin(args, ctx)
            }
            "createspace" | "create_space" | "createspace3" | "mc_createspace" => {
                self.eval_create_space_builtin(args, ctx)
            }
            _ if is_equation_builtin(name) => self.eval_equation_builtin(name, args, ctx),
            _ => match self
                .eval_experiment_builtin(original, name, args, ctx)
                .or_else(|| {
                    crate::stdlib::data_analysis::dispatch(original, name, args, self.origin)
                })
                .or_else(|| crate::stdlib::interpolation::dispatch(name, args, self.tol))
                .or_else(|| {
                    crate::stdlib::dispatch(original, name, args, first_character, self.rng_state())
                }) {
                Some(result) => result,
                None => {
                    if let Some(kind) = constant_or_unit_kind(original) {
                        Err(ValueError::TypeMismatch {
                            expected: "a function",
                            found: kind,
                        })
                    } else {
                        Err(ValueError::UnknownFunction(original.to_string()))
                    }
                }
            },
        }
    }

    /// Call a function that is the argument of another one.
    fn call_argument(
        &self,
        function: &Value,
        params: Vec<Value>,
        ctx: &EvalContext<'_>,
    ) -> Result<Value, ValueError> {
        match function {
            Value::Function(function) => {
                self.call_function("function argument", function, params, ctx)
            }
            other => Err(ValueError::TypeMismatch {
                expected: "a function",
                found: other.kind(),
            }),
        }
    }

    /// Design of experiments and image processing. Some of their functions call
    /// one of the worksheet.
    #[inline(never)]
    fn eval_experiment_builtin(
        &self,
        original: &str,
        name: &str,
        args: &[Value],
        ctx: &EvalContext<'_>,
    ) -> Option<Result<Value, ValueError>> {
        let ctx = ctx.scalar();
        let call = |function: &Value, params| self.call_argument(function, params, &ctx);
        crate::stdlib::doe::dispatch(original, name, args, self.rng_state(), &call).or_else(|| {
            let rng = self.rng_state();
            crate::stdlib::image::dispatch(name, args, self.origin, rng, &call)
        })
    }

    #[inline(never)]
    fn eval_callable_builtin(
        &self,
        name: &str,
        args: &[Value],
        ctx: &EvalContext<'_>,
    ) -> Result<Value, ValueError> {
        let scalar_ctx = ctx.scalar();
        let call = |function: &Value, params| self.call_argument(function, params, &scalar_ctx);
        match name {
            "genfit" | "genfit2" => crate::stdlib::fitting::genfit_builtin(args, &call),
            "linfit" => crate::stdlib::fitting::linfit_builtin(args, &call),
            _ => crate::stdlib::least_squares::dispatch_callable(name, args, &call),
        }
    }

    #[inline(never)]
    fn eval_io_builtin(
        &self,
        original: &str,
        name: &str,
        args: &[Value],
    ) -> Result<Value, ValueError> {
        if let Some(sentinel) = sentinel_many(args.iter()) {
            return Ok(sentinel);
        }
        let policy = self.io_policy.as_ref().ok_or_else(|| {
            ValueError::InvalidArgument(format!(
                "{original} requires worksheet-relative file access; save the worksheet or configure an I/O policy"
            ))
        })?;
        let io_error = |error: mathcrab_io::IoError| {
            ValueError::InvalidArgument(format!("{original} failed: {error}"))
        };
        match name {
            "readcsv" => {
                if args.is_empty() || args.len() > 3 {
                    return Err(wrong_arity(original, "1 to 3", args.len()));
                }
                let path = io_string_arg(original, &args[0])?;
                let mut options = CsvReadOptions::default();
                let mut index = 1;
                if let Some(arg) = args.get(index) {
                    match arg {
                        Value::String(delimiter) => {
                            let delimiter = delimiter.chars().next().ok_or_else(|| {
                                ValueError::InvalidArgument(format!(
                                    "{original}: delimiter must be one character"
                                ))
                            })?;
                            options = options.with_delimiter(delimiter);
                            index += 1;
                        }
                        Value::Bool(flag) => {
                            options = options.with_skip_header(*flag);
                            index += 1;
                        }
                        _ => {}
                    }
                }
                if let Some(arg) = args.get(index) {
                    options = options.with_skip_header(io_bool_arg(original, arg)?);
                }
                let matrix = mathcrab_io::read_csv(policy, path, &options).map_err(io_error)?;
                io_matrix_to_value(&matrix)
            }
            "writecsv" => {
                if args.len() != 2 {
                    return Err(wrong_arity(original, "2", args.len()));
                }
                let path = io_string_arg(original, &args[0])?;
                let matrix = value_to_io_matrix(&args[1], original)?;
                mathcrab_io::write_csv(policy, path, &matrix, &CsvWriteOptions::default())
                    .map_err(io_error)?;
                Ok(args[1].clone())
            }
            "readprn" => {
                if args.len() != 1 {
                    return Err(wrong_arity(original, "1", args.len()));
                }
                let path = io_string_arg(original, &args[0])?;
                let matrix = mathcrab_io::read_prn(policy, path).map_err(io_error)?;
                io_matrix_to_value(&matrix)
            }
            "writeprn" => {
                if args.len() != 2 {
                    return Err(wrong_arity(original, "2", args.len()));
                }
                let path = io_string_arg(original, &args[0])?;
                let matrix = value_to_io_matrix(&args[1], original)?;
                mathcrab_io::write_prn(
                    policy,
                    path,
                    &matrix,
                    &mathcrab_io::PrnWriteOptions::default(),
                )
                .map_err(io_error)?;
                Ok(args[1].clone())
            }
            "appendprn" => {
                if args.len() != 2 {
                    return Err(wrong_arity(original, "2", args.len()));
                }
                let path = io_string_arg(original, &args[0])?;
                let matrix = value_to_io_matrix(&args[1], original)?;
                mathcrab_io::append_prn(
                    policy,
                    path,
                    &matrix,
                    &mathcrab_io::PrnWriteOptions::default(),
                )
                .map_err(io_error)?;
                Ok(args[1].clone())
            }
            "readtext" => {
                if args.len() != 1 {
                    return Err(wrong_arity(original, "1", args.len()));
                }
                let path = io_string_arg(original, &args[0])?;
                mathcrab_io::read_text(policy, path)
                    .map(Value::String)
                    .map_err(io_error)
            }
            "writetext" => {
                if args.len() != 2 {
                    return Err(wrong_arity(original, "2", args.len()));
                }
                let path = io_string_arg(original, &args[0])?;
                let Value::String(text) = &args[1] else {
                    return Err(ValueError::TypeMismatch {
                        expected: "a string",
                        found: args[1].kind(),
                    });
                };
                mathcrab_io::write_text(policy, path, text).map_err(io_error)?;
                Ok(args[1].clone())
            }
            "readexcel" => {
                if args.is_empty() || args.len() > 4 {
                    return Err(wrong_arity(original, "1 to 4", args.len()));
                }
                let path = io_string_arg(original, &args[0])?;
                let selection = match args.get(1) {
                    Some(value) => io_string_arg(original, value)?.to_string(),
                    None => "[1]".to_string(),
                };
                let mut matrix =
                    mathcrab_io::read_excel(policy, path, &selection).map_err(io_error)?;
                match args.get(3).map(|rows| io_string_arg(original, rows)) {
                    None => {}
                    Some(rows) => match rows?.to_ascii_lowercase().as_str() {
                        "read" => {}
                        "skip" => matrix = without_blank_rows(&matrix, false).map_err(io_error)?,
                        "stop" => matrix = without_blank_rows(&matrix, true).map_err(io_error)?,
                        _ => {
                            return Err(ValueError::InvalidArgument(format!(
                                "{original}: blank rows must be \"skip\", \"read\" or \"stop\""
                            )));
                        }
                    },
                }
                io_matrix_filled(&matrix, args.get(2).unwrap_or(&Value::Undefined))
            }
            "writeexcel" => {
                if args.len() < 2 || args.len() > 3 {
                    return Err(wrong_arity(original, "2 or 3", args.len()));
                }
                let path = io_string_arg(original, &args[0])?;
                let matrix = value_to_io_matrix(&args[1], original)?;
                let sheet_name = match args.get(2) {
                    Some(value) => io_string_arg(original, value)?.to_string(),
                    None => "Sheet1".to_string(),
                };
                let sheets = [ExcelSheet::new(sheet_name, matrix)];
                mathcrab_io::write_excel(policy, path, &sheets).map_err(io_error)?;
                Ok(args[1].clone())
            }
            _ => crate::files::dispatch(policy, name, &crate::stdlib::columns_as_vectors(args))
                .unwrap_or_else(|| Err(ValueError::UnknownFunction(original.to_string()))),
        }
    }

    fn eval_matrix_builtin(
        &self,
        args: &[Value],
        ctx: &EvalContext<'_>,
    ) -> Result<Value, ValueError> {
        if args.len() != 3 {
            return Err(wrong_arity("matrix", "3", args.len()));
        }
        if let Some(sentinel) = sentinel_many(args.iter()) {
            return Ok(sentinel);
        }
        let function = match &args[2] {
            Value::Function(function) => Arc::clone(function),
            other => {
                return Err(ValueError::TypeMismatch {
                    expected: "a function",
                    found: other.kind(),
                });
            }
        };
        let scalar_ctx = ctx.scalar();
        linalg::matrix_from_fn(&args[0], &args[1], |row, col| {
            self.call_function(
                "matrix",
                &function,
                vec![
                    Value::Number(Number::Real(row as f64)),
                    Value::Number(Number::Real(col as f64)),
                ],
                &scalar_ctx,
            )
        })
    }

    #[inline(never)]
    fn eval_deriv_builtin(
        &self,
        name: &str,
        args: &[Value],
        ctx: &EvalContext<'_>,
    ) -> Result<Value, ValueError> {
        if !(args.len() == 2 || args.len() == 3) {
            return Err(wrong_arity(name, "2 or 3", args.len()));
        }
        if let Some(sentinel) = sentinel_many(args.iter()) {
            return Ok(sentinel);
        }
        let function = match &args[0] {
            Value::Function(function) => Arc::clone(function),
            other => {
                return Err(ValueError::TypeMismatch {
                    expected: "a function",
                    found: other.kind(),
                });
            }
        };
        let order = if args.len() == 3 {
            calculus::validate_derivative_order(&args[2])?
        } else {
            1
        };
        let scalar_ctx = ctx.scalar();
        let sampler = Sampler::function(self, name, &function, &scalar_ctx);
        calculus::numeric_derivative(&args[1], order, |sample| sampler.sample(sample))
    }

    #[inline(never)]
    fn eval_integral_builtin(
        &self,
        name: &str,
        args: &[Value],
        algorithm: IntegralAlgorithm,
        ctx: &EvalContext<'_>,
    ) -> Result<Value, ValueError> {
        if args.len() != 3 {
            return Err(wrong_arity(name, "3", args.len()));
        }
        if let Some(sentinel) = sentinel_many(args.iter()) {
            return Ok(sentinel);
        }
        let function = match &args[0] {
            Value::Function(function) => Arc::clone(function),
            other => {
                return Err(ValueError::TypeMismatch {
                    expected: "a function",
                    found: other.kind(),
                });
            }
        };
        let lower = RealBound::from_value(&args[1])?;
        let upper = RealBound::from_value(&args[2])?;
        let scalar_ctx = ctx.scalar();
        let sampler = Sampler::function(self, name, &function, &scalar_ctx);
        calculus::numeric_integral(lower, upper, self.tol, algorithm, |sample| {
            sampler.sample(sample)
        })
    }

    #[inline(never)]
    fn eval_limit_builtin(
        &self,
        name: &str,
        args: &[Value],
        direction: LimitDirection,
        ctx: &EvalContext<'_>,
    ) -> Result<Value, ValueError> {
        if args.len() != 2 {
            return Err(wrong_arity(name, "2", args.len()));
        }
        if let Some(sentinel) = sentinel_many(args.iter()) {
            return Ok(sentinel);
        }
        let function = match &args[0] {
            Value::Function(function) => Arc::clone(function),
            other => {
                return Err(ValueError::TypeMismatch {
                    expected: "a function",
                    found: other.kind(),
                });
            }
        };
        let target = RealBound::from_value(&args[1])?;
        let scalar_ctx = ctx.scalar();
        let sampler = Sampler::function(self, name, &function, &scalar_ctx);
        calculus::numeric_limit(target, direction, self.tol, |sample| sampler.sample(sample))
    }

    #[inline(never)]
    fn eval_gradient_builtin(
        &self,
        name: &str,
        args: &[Value],
        ctx: &EvalContext<'_>,
    ) -> Result<Value, ValueError> {
        if args.len() < 2 {
            return Err(wrong_arity(name, "at least 2", args.len()));
        }
        if let Some(sentinel) = sentinel_many(args.iter()) {
            return Ok(sentinel);
        }
        let function = match &args[0] {
            Value::Function(function) => Arc::clone(function),
            other => {
                return Err(ValueError::TypeMismatch {
                    expected: "a function",
                    found: other.kind(),
                });
            }
        };
        let point = &args[1..];
        let scalar_ctx = ctx.scalar();
        let mut components = Vec::with_capacity(point.len());
        for idx in 0..point.len() {
            let partial = calculus::numeric_derivative(&point[idx], 1, |sample_val| {
                let mut call_args = point.to_vec();
                call_args[idx] = sample_val;
                self.call_function(name, &function, call_args, &scalar_ctx)
            })?;
            components.push(partial);
        }
        Value::vector(components)
    }

    #[inline(never)]
    fn eval_program(
        &self,
        steps: &[ProgramStep],
        ctx: &EvalContext<'_>,
    ) -> Result<Value, ValueError> {
        if ctx.program_depth >= MAX_CALL_DEPTH {
            return Err(ValueError::RecursionLimitExceeded {
                name: "program block".into(),
                limit: MAX_CALL_DEPTH,
            });
        }
        let mut scope = ProgramScope::new(ctx.program);
        let mut inner = ctx.scalar();
        inner.program_depth += 1;
        let flow = match self.exec_program_steps(steps, &mut scope, &inner, true) {
            Ok(flow) => flow,
            Err(error) => return Err(*error),
        };
        match flow {
            StepFlow::Normal(Some(value)) => Ok(*value),
            StepFlow::Normal(None) => Ok(Value::Number(Number::Real(0.0))),
            StepFlow::Return(value) => Ok(*value),
            StepFlow::Break => Err(ValueError::ControlFlowOutsideLoop { keyword: "break" }),
            StepFlow::Continue => Err(ValueError::ControlFlowOutsideLoop {
                keyword: "continue",
            }),
        }
    }

    // Program executors mutate `scope` between expression evaluations; every
    // expression sees it through `ctx.with_program(scope)`. `wanted` is false
    // when a later step always supersedes the value of the steps being run,
    // which saves materialising results nobody can observe.

    #[inline(never)]
    fn exec_program_steps<'p>(
        &self,
        steps: &'p [ProgramStep],
        scope: &mut ProgramScope<'p>,
        ctx: &EvalContext<'_>,
        wanted: bool,
    ) -> ProgramResult<StepFlow> {
        let superseded_before = if wanted {
            steps.iter().rposition(always_yields).unwrap_or(0)
        } else {
            steps.len()
        };
        let mut last: Option<Box<Value>> = None;
        for (index, step) in steps.iter().enumerate() {
            consume_program_budget(ctx)?;
            let wanted = index >= superseded_before;
            if let ProgramStep::LocalAssign { target, expr } = step
                && let Expr::Ident(name) = target
                && let Some(x) = self.quick_real(expr, &ctx.with_program(scope))
            {
                let value = Value::Number(Number::Real(x));
                if wanted {
                    last = Some(Box::new(value.clone()));
                }
                scope.set(name, value);
                continue;
            }
            match self.exec_program_step(step, scope, ctx, wanted)? {
                StepFlow::Normal(value) => {
                    if value.is_some() {
                        last = value;
                    }
                }
                signal => return Ok(signal),
            }
        }
        Ok(StepFlow::Normal(last))
    }

    #[inline(never)]
    fn exec_program_step<'p>(
        &self,
        step: &'p ProgramStep,
        scope: &mut ProgramScope<'p>,
        ctx: &EvalContext<'_>,
        wanted: bool,
    ) -> ProgramResult<StepFlow> {
        match step {
            ProgramStep::LocalAssign { target, expr } => {
                self.exec_program_local_assign(target, expr, scope, ctx, wanted)
            }
            ProgramStep::LocalDestructure { target, expr } => {
                self.exec_program_local_destructure(target, expr, scope, ctx, wanted)
            }
            ProgramStep::If {
                condition,
                then_body,
                branches,
                else_body,
            } => {
                let parts = (condition, then_body.as_slice());
                self.exec_program_if(parts, branches, else_body.as_deref(), scope, ctx, wanted)
            }
            ProgramStep::For {
                var,
                iterable,
                body,
            } => self.exec_program_for(var, iterable, body, scope, ctx, wanted),
            ProgramStep::While { condition, body } => {
                self.exec_program_while(condition, body, scope, ctx, wanted)
            }
            ProgramStep::Try { body, on_error } => {
                self.exec_program_try(body, on_error, scope, ctx, wanted)
            }
            ProgramStep::Break => Ok(StepFlow::Break),
            ProgramStep::Continue => Ok(StepFlow::Continue),
            ProgramStep::Return(expr) => self
                .eval_program_expr(expr, scope, ctx)
                .map(|value| StepFlow::Return(Box::new(value))),
            ProgramStep::Expr(expr) => {
                if let Expr::Program(steps) = expr {
                    // A nested program used as a statement is a command list
                    // from the same program: element assignments update the
                    // enclosing arrays in place, while plain local variables
                    // that the inner block assigns stay local to that block.
                    let mut plain_names = Vec::new();
                    plain_program_targets(steps, &mut plain_names);
                    let saved: Vec<(&str, Option<(Value, bool)>)> = plain_names
                        .into_iter()
                        .map(|name| {
                            let previous = scope.position(name).map(|slot| {
                                (
                                    scope.vars[slot].value.clone(),
                                    scope.vars[slot].scalar_elements,
                                )
                            });
                            (name, previous)
                        })
                        .collect();
                    let result = self.exec_program_steps(steps, scope, ctx, wanted);
                    for (name, previous) in saved {
                        match previous {
                            Some((value, scalar_elements)) => {
                                if let Some(slot) = scope.position(name) {
                                    scope.vars[slot].value = value;
                                    scope.vars[slot].scalar_elements = scalar_elements;
                                }
                            }
                            None => {
                                if let Some(slot) = scope.position(name) {
                                    scope.vars.remove(slot);
                                }
                            }
                        }
                    }
                    return result;
                }
                self.eval_program_expr(expr, scope, ctx)
                    .map(|value| StepFlow::Normal(wanted.then(|| Box::new(value))))
            }
        }
    }

    /// Evaluate an expression inside `scope`, raising inert error values.
    #[inline(never)]
    fn eval_program_expr(
        &self,
        expr: &Expr,
        scope: &ProgramScope<'_>,
        ctx: &EvalContext<'_>,
    ) -> ProgramResult<Value> {
        program_value(self.eval_in(expr, &ctx.with_program(scope))?)
    }

    #[inline(never)]
    fn exec_program_local_assign<'p>(
        &self,
        target: &'p Expr,
        expr: &Expr,
        scope: &mut ProgramScope<'p>,
        ctx: &EvalContext<'_>,
        wanted: bool,
    ) -> ProgramResult<StepFlow> {
        let value = self.eval_program_expr(expr, scope, ctx)?;
        let result = wanted.then(|| Box::new(value.clone()));
        self.assign_local_target(target, value, scope, ctx)?;
        Ok(StepFlow::Normal(result))
    }

    #[inline(never)]
    fn exec_program_local_destructure<'p>(
        &self,
        target: &'p Expr,
        expr: &Expr,
        scope: &mut ProgramScope<'p>,
        ctx: &EvalContext<'_>,
        wanted: bool,
    ) -> ProgramResult<StepFlow> {
        let value = self.eval_program_expr(expr, scope, ctx)?;
        let result = wanted.then(|| Box::new(value.clone()));
        let targets = elements::destructure_targets(target).map_err(Box::new)?;
        let values = elements::destructure_values(&value, target).map_err(Box::new)?;
        enum Planned<'a> {
            Variable(&'a str),
            Element(&'a str, Vec<Value>),
        }
        let mut plan = Vec::with_capacity(targets.len());
        for target in &targets {
            match target {
                elements::DestructureTarget::Variable(name) => {
                    plan.push(Planned::Variable(name));
                }
                elements::DestructureTarget::Element(name, indices) => {
                    let mut index_values = Vec::with_capacity(indices.len());
                    for index in *indices {
                        index_values.push(self.eval_program_expr(index, scope, ctx)?);
                    }
                    plan.push(Planned::Element(name, index_values));
                }
            }
        }
        for (planned, value) in plan.into_iter().zip(values) {
            match planned {
                Planned::Variable(name) => scope.set(name, value),
                Planned::Element(name, indices) => {
                    self.store_local_element(name, &indices, value, scope, ctx)?
                }
            }
        }
        Ok(StepFlow::Normal(result))
    }

    #[inline(never)]
    fn exec_program_if<'p>(
        &self,
        (condition, then_body): (&Expr, &'p [ProgramStep]),
        branches: &'p [ConditionalBranch],
        else_body: Option<&'p [ProgramStep]>,
        scope: &mut ProgramScope<'p>,
        ctx: &EvalContext<'_>,
        wanted: bool,
    ) -> ProgramResult<StepFlow> {
        let mut matched = false;
        let mut last: Option<Box<Value>> = None;
        if self.eval_program_condition(condition, scope, ctx)? {
            matched = true;
            let flow = self.exec_program_steps(then_body, scope, ctx, wanted)?;
            if let Some(signal) = record_program_flow(&mut last, flow) {
                return Ok(signal);
            }
        }
        for branch in branches {
            if matched && branch.kind == ConditionalBranchKind::ElseIf {
                continue;
            }
            if self.eval_program_condition(&branch.condition, scope, ctx)? {
                matched = true;
                let flow = self.exec_program_steps(&branch.body, scope, ctx, wanted)?;
                if let Some(signal) = record_program_flow(&mut last, flow) {
                    return Ok(signal);
                }
            }
        }
        if !matched && let Some(body) = else_body {
            let flow = self.exec_program_steps(body, scope, ctx, wanted)?;
            if let Some(signal) = record_program_flow(&mut last, flow) {
                return Ok(signal);
            }
        }
        Ok(StepFlow::Normal(last))
    }

    #[inline(never)]
    fn eval_program_condition(
        &self,
        condition: &Expr,
        scope: &ProgramScope<'_>,
        ctx: &EvalContext<'_>,
    ) -> ProgramResult<bool> {
        let inner = ctx.with_program(scope);
        if let Some(flag) = self.quick_bool(condition, &inner) {
            return Ok(flag);
        }
        program_bool(self.eval_operand(condition, &inner)?.into_value())
    }

    #[inline(never)]
    fn exec_program_for<'p>(
        &self,
        var: &'p str,
        iterable: &Expr,
        body: &'p [ProgramStep],
        scope: &mut ProgramScope<'p>,
        ctx: &EvalContext<'_>,
        wanted: bool,
    ) -> ProgramResult<StepFlow> {
        let source = self.eval_program_expr(iterable, scope, ctx)?;
        let previous = scope
            .position(var)
            .map(|slot| scope.vars[slot].value.clone());
        let outcome = self.run_for_source(var, source, body, scope, ctx, wanted);
        scope.restore(var, previous);
        outcome
    }

    #[inline(never)]
    fn run_for_source<'p>(
        &self,
        var: &'p str,
        source: Value,
        body: &'p [ProgramStep],
        scope: &mut ProgramScope<'p>,
        ctx: &EvalContext<'_>,
        wanted: bool,
    ) -> ProgramResult<StepFlow> {
        match source {
            Value::Range(range) => match range.real_elements() {
                Some(items) => self.run_for_items(var, items, body, scope, ctx, wanted),
                None => self.run_for_items(var, range.elements(), body, scope, ctx, wanted),
            },
            Value::Vector(items) => {
                self.run_for_items(var, items.into_iter().map(Ok), body, scope, ctx, wanted)
            }
            Value::Matrix(matrix) => {
                validate_matrix(&matrix)?;
                let items = matrix.data.into_iter().map(Ok);
                self.run_for_items(var, items, body, scope, ctx, wanted)
            }
            other => Err(Box::new(ValueError::TypeMismatch {
                expected: "a range, vector or matrix",
                found: other.kind(),
            })),
        }
    }

    #[inline(never)]
    fn run_for_items<'p>(
        &self,
        var: &'p str,
        mut items: impl Iterator<Item = impl LoopItem>,
        body: &'p [ProgramStep],
        scope: &mut ProgramScope<'p>,
        ctx: &EvalContext<'_>,
        wanted: bool,
    ) -> ProgramResult<StepFlow> {
        let mut last: Option<Box<Value>> = None;
        let mut fast = FastLoop::new(wanted);
        // Item loaded by compiled code that cannot use it.
        let mut pending = None;
        while let Some(mut item) = pending.take().or_else(|| items.next()) {
            if let Some(first) = item.real() {
                let next = || {
                    let candidate = items.next()?;
                    match candidate.real() {
                        Some(real) => {
                            item = candidate;
                            Some(real)
                        }
                        None => {
                            pending = Some(candidate);
                            None
                        }
                    }
                };
                match fast.run(self, (Some(var), first), next, None, body, scope, ctx) {
                    LoopEnd::Finished => continue,
                    LoopEnd::Left => break,
                    LoopEnd::Return(value) => return Ok(real_return(value)),
                    // The last item loaded has to be interpreted.
                    LoopEnd::Unfinished => {}
                }
            }
            consume_program_budget(ctx)?;
            scope.set(var, item.into_value()?);
            match self.exec_program_steps(body, scope, ctx, wanted)? {
                StepFlow::Continue => {}
                StepFlow::Break => break,
                StepFlow::Return(value) => return Ok(StepFlow::Return(value)),
                StepFlow::Normal(value) => {
                    if value.is_some() {
                        last = value;
                    }
                }
            }
        }
        Ok(StepFlow::Normal(last))
    }

    #[inline(never)]
    fn exec_program_while<'p>(
        &self,
        condition: &Expr,
        body: &'p [ProgramStep],
        scope: &mut ProgramScope<'p>,
        ctx: &EvalContext<'_>,
        wanted: bool,
    ) -> ProgramResult<StepFlow> {
        let mut last: Option<Box<Value>> = None;
        let mut fast = FastLoop::new(wanted);
        loop {
            let next = || Some(0.0);
            match fast.run(self, (None, 0.0), next, Some(condition), body, scope, ctx) {
                LoopEnd::Finished | LoopEnd::Left => break,
                LoopEnd::Return(value) => return Ok(real_return(value)),
                LoopEnd::Unfinished => {}
            }
            consume_program_budget(ctx)?;
            if !self.eval_program_condition(condition, scope, ctx)? {
                break;
            }
            match self.exec_program_steps(body, scope, ctx, wanted)? {
                StepFlow::Continue => {}
                StepFlow::Break => break,
                StepFlow::Return(value) => return Ok(StepFlow::Return(value)),
                StepFlow::Normal(value) => {
                    if value.is_some() {
                        last = value;
                    }
                }
            }
        }
        Ok(StepFlow::Normal(last))
    }

    #[inline(never)]
    fn exec_program_try<'p>(
        &self,
        body: &'p [ProgramStep],
        on_error: &'p [ProgramStep],
        scope: &mut ProgramScope<'p>,
        ctx: &EvalContext<'_>,
        wanted: bool,
    ) -> ProgramResult<StepFlow> {
        match self.exec_program_steps(body, scope, ctx, wanted) {
            Ok(flow) => Ok(flow),
            Err(error) if !is_fatal_program_error(&error) => {
                self.exec_program_steps(on_error, scope, ctx, wanted)
            }
            Err(error) => Err(error),
        }
    }

    #[inline(never)]
    fn assign_local_target<'p>(
        &self,
        target: &'p Expr,
        value: Value,
        scope: &mut ProgramScope<'p>,
        ctx: &EvalContext<'_>,
    ) -> ProgramResult<()> {
        match target {
            Expr::Ident(name) => {
                scope.set(name, value);
                Ok(())
            }
            Expr::Index {
                target: base,
                indices,
            } if let Expr::Ident(name) = base.as_ref() => {
                self.assign_local_element(name, indices, value, scope, ctx)
            }
            Expr::Call { name, args }
                if name == crate::ast::operator_names::MATRIX_COL && args.len() == 2 =>
            {
                let Expr::Ident(array_name) = &args[0] else {
                    return Err(Box::new(ValueError::InvalidArgument(
                        "local matrix column target must name an array".into(),
                    )));
                };
                let column = self.eval_program_expr(&args[1], scope, ctx)?;
                let items = match value {
                    Value::Vector(items) => items,
                    Value::Matrix(matrix) if matrix.cols == 1 => matrix.data,
                    other => {
                        return Err(Box::new(ValueError::TypeMismatch {
                            expected: "a vector for the column",
                            found: other.kind(),
                        }));
                    }
                };
                for (row, item) in items.into_iter().enumerate() {
                    let row_value = Value::Number(Number::Real(self.origin as f64 + row as f64));
                    self.store_local_element(
                        array_name,
                        &[row_value, column.clone()],
                        item,
                        scope,
                        ctx,
                    )?;
                }
                Ok(())
            }
            _ => Err(Box::new(ValueError::InvalidArgument(
                "local assignment target must be a variable or indexed variable".into(),
            ))),
        }
    }

    /// `name[indices] ← value`: update a local array in place, or copy an
    /// outer binding into the innermost scope before modifying it.
    #[inline(never)]
    fn assign_local_element<'p>(
        &self,
        name: &'p str,
        indices: &[Expr],
        value: Value,
        scope: &mut ProgramScope<'p>,
        ctx: &EvalContext<'_>,
    ) -> ProgramResult<()> {
        if let [index] = indices {
            let index = self.eval_program_expr(index, scope, ctx)?;
            return self.store_local_element(name, &[index], value, scope, ctx);
        }
        let mut values = Vec::with_capacity(indices.len());
        for index in indices {
            values.push(self.eval_program_expr(index, scope, ctx)?);
        }
        self.store_local_element(name, &values, value, scope, ctx)
    }

    #[inline(never)]
    fn store_local_element<'p>(
        &self,
        name: &'p str,
        indices: &[Value],
        value: Value,
        scope: &mut ProgramScope<'p>,
        ctx: &EvalContext<'_>,
    ) -> ProgramResult<()> {
        if let Some(slot) = scope.position(name) {
            let ProgramLocal {
                value: target,
                scalar_elements,
                ..
            } = &mut scope.vars[slot];
            assign_indexed_value(target, scalar_elements, indices, value, self.origin)?;
            return Ok(());
        }
        let outer = self
            .lookup_variable(name, &ctx.with_program(scope))
            .map(Operand::into_value);
        let updated = match outer {
            None => create_indexed_value(indices, value, self.origin)?,
            Some(mut existing) => {
                assign_indexed_value(&mut existing, &mut false, indices, value, self.origin)?;
                existing
            }
        };
        scope.vars.push(ProgramLocal {
            name,
            value: updated,
            scalar_elements: true,
        });
        Ok(())
    }

    #[inline(never)]
    fn eval_polyroots_builtin(&self, args: &[Value]) -> Result<Value, ValueError> {
        if args.len() != 1 {
            return Err(wrong_arity("polyroots", "1", args.len()));
        }
        if let Some(sentinel) = sentinel_single(&args[0]) {
            return Ok(sentinel);
        }
        solvers::polyroots(&args[0])
    }

    #[inline(never)]
    fn eval_root_call(&self, args: &[Expr], ctx: &EvalContext<'_>) -> Result<Value, ValueError> {
        if args.len() != 2 && args.len() != 4 {
            return Err(wrong_arity("root", "2 or 4", args.len()));
        }
        let scalar_ctx = ctx.scalar();
        let first = self.eval_in(&args[0], &scalar_ctx);
        if let Ok(Value::Function(function)) = &first {
            let sampler = Sampler::function(self, "root", function, &scalar_ctx);
            let eval_root = |sample: Value| sampler.sample(sample);
            if args.len() == 2 {
                let rest = match self.eval_sequence(&args[1..], &scalar_ctx)? {
                    EvaluatedSequence::Values(values) => values,
                    EvaluatedSequence::Sentinel(sentinel) => return Ok(*sentinel),
                };
                return solvers::root_unbracketed(&rest[0], eval_root, self.tol);
            }
            let bounds = match self.eval_sequence(&args[2..], &scalar_ctx)? {
                EvaluatedSequence::Values(values) => values,
                EvaluatedSequence::Sentinel(sentinel) => return Ok(*sentinel),
            };
            // A bracketed call accepts either a guess/bound variable, a guess
            // value, or an unbound variable name when only the bracket matters.
            let guess = match self.eval_in(&args[1], &scalar_ctx) {
                Ok(value) => {
                    if let Some(sentinel) = sentinel_single(&value) {
                        return Ok(sentinel);
                    }
                    Some(value)
                }
                Err(_) if matches!(&args[1], Expr::Ident(_)) => None,
                Err(err) => return Err(err),
            };
            if let Some(guess) = guess {
                return solvers::root_guess_or_bracket(
                    &guess, &bounds[0], &bounds[1], eval_root, self.tol,
                );
            }
            return solvers::root_bracketed(&bounds[0], &bounds[1], eval_root, self.tol);
        }
        // Builtin functions are not first-class values; accept a bare builtin
        // name such as `root(sin, 3)` or `root(sin, x, 0, 3)` as an implicit
        // call over the root argument.
        if matches!(&first, Err(ValueError::UndefinedVariable(_)))
            && let Expr::Ident(function_name) = &args[0]
        {
            let var_name = if let Expr::Ident(name) = &args[1] {
                name.clone()
            } else {
                "__root_arg".to_string()
            };
            let body = Expr::Call {
                name: function_name.clone(),
                args: vec![Expr::Ident(var_name.clone())],
            };
            let sampler = Sampler::body(self, &var_name, &body, &scalar_ctx);
            let evaluate = |sample: Value| sampler.sample(sample);
            if args.len() == 2 {
                let guess = match &args[1] {
                    Expr::Ident(var) => self.lookup_ident(var, &scalar_ctx)?,
                    _ => match self.eval_sequence(&args[1..], &scalar_ctx)? {
                        EvaluatedSequence::Values(values) => values.into_iter().next().unwrap(),
                        EvaluatedSequence::Sentinel(sentinel) => return Ok(*sentinel),
                    },
                };
                if let Some(sentinel) = sentinel_single(&guess) {
                    return Ok(sentinel);
                }
                return solvers::root_unbracketed(&guess, evaluate, self.tol);
            }
            let bounds = match self.eval_sequence(&args[2..], &scalar_ctx)? {
                EvaluatedSequence::Values(values) => values,
                EvaluatedSequence::Sentinel(sentinel) => return Ok(*sentinel),
            };
            let guess = match &args[1] {
                Expr::Ident(var) => self
                    .lookup_ident(var, &scalar_ctx)
                    .ok()
                    .filter(|value| matches!(value, Value::Number(_) | Value::Quantity(_))),
                _ => {
                    let value = self.eval_in(&args[1], &scalar_ctx)?;
                    if let Some(sentinel) = sentinel_single(&value) {
                        return Ok(sentinel);
                    }
                    Some(value)
                }
            };
            if let Some(guess) = guess {
                return solvers::root_guess_or_bracket(
                    &guess, &bounds[0], &bounds[1], evaluate, self.tol,
                );
            }
            return solvers::root_bracketed(&bounds[0], &bounds[1], evaluate, self.tol);
        }
        let Expr::Ident(var) = &args[1] else {
            if let Ok(value) = first {
                return match value {
                    Value::Error(_) | Value::Undefined => Ok(value),
                    other => Err(ValueError::TypeMismatch {
                        expected: "a function",
                        found: other.kind(),
                    }),
                };
            }
            return first;
        };
        let bounds = if args.len() == 4 {
            let values = match self.eval_sequence(&args[2..], &scalar_ctx)? {
                EvaluatedSequence::Values(values) => values,
                EvaluatedSequence::Sentinel(sentinel) => return Ok(*sentinel),
            };
            (Some(values[0].clone()), Some(values[1].clone()))
        } else {
            (None, None)
        };
        let body = &args[0];
        let sampler = Sampler::body(self, var, body, &scalar_ctx);
        let evaluate = |sample: Value| sampler.sample(sample);
        if let (Some(low), Some(high)) = (&bounds.0, &bounds.1) {
            if let Ok(guess) = self.lookup_ident(var, &scalar_ctx)
                && matches!(guess, Value::Number(_) | Value::Quantity(_))
            {
                return solvers::root_guess_or_bracket(&guess, low, high, evaluate, self.tol);
            }
            return solvers::root_bracketed(low, high, evaluate, self.tol);
        }
        let guess = self.lookup_ident(var, &scalar_ctx)?;
        if let Some(sentinel) = sentinel_single(&guess) {
            return Ok(sentinel);
        }
        solvers::root_unbracketed(&guess, evaluate, self.tol)
    }

    #[inline(never)]
    fn eval_create_mesh_builtin(
        &self,
        args: &[Value],
        ctx: &EvalContext<'_>,
    ) -> Result<Value, ValueError> {
        let func_count = args
            .iter()
            .take_while(|value| matches!(value, Value::Function(_)))
            .count();
        if func_count != 1 && func_count != 3 {
            return Err(ValueError::InvalidArgument(
                "CreateMesh expects one function or three coordinate functions".into(),
            ));
        }
        let mut functions = Vec::with_capacity(func_count);
        for value in &args[..func_count] {
            functions.push(require_function_arg(value, "CreateMesh")?);
        }
        for function in &functions {
            if function.params.len() != 2 {
                return Err(ValueError::InvalidArgument(
                    "CreateMesh functions must take exactly two parameters (u, v)".into(),
                ));
            }
        }
        let rest = &args[func_count..];
        let (u0, u1, v0, v1, n, m) = match rest.len() {
            0 => (-5.0, 5.0, -5.0, 5.0, 20usize, 20usize),
            1 => {
                let n = mesh_grid_count(&rest[0], "CreateMesh")?;
                (-5.0, 5.0, -5.0, 5.0, n, n)
            }
            2 => {
                let n = mesh_grid_count(&rest[0], "CreateMesh")?;
                let m = mesh_grid_count(&rest[1], "CreateMesh")?;
                (-5.0, 5.0, -5.0, 5.0, n, m)
            }
            4..=6 => {
                let u0 = mesh_real_arg(&rest[0], "CreateMesh")?;
                let u1 = mesh_real_arg(&rest[1], "CreateMesh")?;
                let v0 = mesh_real_arg(&rest[2], "CreateMesh")?;
                let v1 = mesh_real_arg(&rest[3], "CreateMesh")?;
                let (n, m) = match rest.len() {
                    4 => (20usize, 20usize),
                    5 => {
                        let n = mesh_grid_count(&rest[4], "CreateMesh")?;
                        (n, n)
                    }
                    _ => (
                        mesh_grid_count(&rest[4], "CreateMesh")?,
                        mesh_grid_count(&rest[5], "CreateMesh")?,
                    ),
                };
                (u0, u1, v0, v1, n, m)
            }
            _ => {
                return Err(ValueError::InvalidArgument(
                    "CreateMesh expects (F, n, m), (F, u0, u1, v0, v1[, n, m]) or three coordinate functions"
                        .into(),
                ));
            }
        };
        if !(u0.is_finite() && u1.is_finite() && v0.is_finite() && v1.is_finite()) {
            return Err(ValueError::InvalidArgument(
                "CreateMesh range bounds must be finite".into(),
            ));
        }
        if (u1 - u0).abs() <= f64::EPSILON || (v1 - v0).abs() <= f64::EPSILON {
            return Err(ValueError::InvalidArgument(
                "CreateMesh range bounds must be distinct".into(),
            ));
        }
        if n.saturating_mul(m) > MAX_CREATE_GRID_POINTS {
            return Err(ValueError::RangeTooLong {
                limit: MAX_CREATE_GRID_POINTS,
            });
        }
        let mut xs = Vec::with_capacity(n * m);
        let mut ys = Vec::with_capacity(n * m);
        let mut zs = Vec::with_capacity(n * m);
        let scalar_ctx = ctx.scalar();
        for iu in 0..n {
            let u = if iu + 1 == n {
                u1
            } else {
                u0 + (u1 - u0) * iu as f64 / (n - 1) as f64
            };
            for iv in 0..m {
                let v = if iv + 1 == m {
                    v1
                } else {
                    v0 + (v1 - v0) * iv as f64 / (m - 1) as f64
                };
                if func_count == 3 {
                    let uv = vec![
                        Value::Number(Number::Real(u)),
                        Value::Number(Number::Real(v)),
                    ];
                    let fx =
                        self.call_function("CreateMesh", &functions[0], uv.clone(), &scalar_ctx)?;
                    let fy =
                        self.call_function("CreateMesh", &functions[1], uv.clone(), &scalar_ctx)?;
                    let fz = self.call_function("CreateMesh", &functions[2], uv, &scalar_ctx)?;
                    xs.push(mesh_real_value(&fx, "CreateMesh x")?);
                    ys.push(mesh_real_value(&fy, "CreateMesh y")?);
                    zs.push(mesh_real_value(&fz, "CreateMesh z")?);
                } else {
                    let result = self.call_function(
                        "CreateMesh",
                        &functions[0],
                        vec![
                            Value::Number(Number::Real(u)),
                            Value::Number(Number::Real(v)),
                        ],
                        &scalar_ctx,
                    )?;
                    if let Some([item_x, item_y, item_z]) = three_component_values(&result) {
                        xs.push(mesh_real_value(item_x, "CreateMesh x")?);
                        ys.push(mesh_real_value(item_y, "CreateMesh y")?);
                        zs.push(mesh_real_value(item_z, "CreateMesh z")?);
                    } else if is_scalar_element(&result) {
                        xs.push(Value::Number(Number::Real(u)));
                        ys.push(Value::Number(Number::Real(v)));
                        zs.push(mesh_real_value(&result, "CreateMesh z")?);
                    } else {
                        return Err(ValueError::InvalidArgument(
                            "CreateMesh function must return a scalar or 3-element vector".into(),
                        ));
                    }
                }
            }
        }
        let x = Matrix::new(n, m, xs)?;
        let y = Matrix::new(n, m, ys)?;
        let z = Matrix::new(n, m, zs)?;
        Ok(Value::Vector(vec![
            Value::Matrix(x),
            Value::Matrix(y),
            Value::Matrix(z),
        ]))
    }

    #[inline(never)]
    fn eval_create_space_builtin(
        &self,
        args: &[Value],
        ctx: &EvalContext<'_>,
    ) -> Result<Value, ValueError> {
        let func_count = args
            .iter()
            .take_while(|value| matches!(value, Value::Function(_)))
            .count();
        if func_count != 1 && func_count != 3 {
            return Err(ValueError::InvalidArgument(
                "CreateSpace expects one function or three coordinate functions".into(),
            ));
        }
        let mut functions = Vec::with_capacity(func_count);
        for value in &args[..func_count] {
            functions.push(require_function_arg(value, "CreateSpace")?);
        }
        for function in &functions {
            if function.params.len() != 1 {
                return Err(ValueError::InvalidArgument(
                    "CreateSpace functions must take exactly one parameter (t)".into(),
                ));
            }
        }
        let rest = &args[func_count..];
        let (t0, t1, n) = match rest.len() {
            0 => (-5.0, 5.0, 20usize),
            1 => {
                let n = mesh_grid_count(&rest[0], "CreateSpace")?;
                (-5.0, 5.0, n)
            }
            2 => (
                mesh_real_arg(&rest[0], "CreateSpace")?,
                mesh_real_arg(&rest[1], "CreateSpace")?,
                20usize,
            ),
            3 => (
                mesh_real_arg(&rest[0], "CreateSpace")?,
                mesh_real_arg(&rest[1], "CreateSpace")?,
                mesh_grid_count(&rest[2], "CreateSpace")?,
            ),
            _ => {
                return Err(ValueError::InvalidArgument(
                    "CreateSpace expects (F, n), (F, t0, t1[, n]) or three coordinate functions"
                        .into(),
                ));
            }
        };
        if !(t0.is_finite() && t1.is_finite()) {
            return Err(ValueError::InvalidArgument(
                "CreateSpace range bounds must be finite".into(),
            ));
        }
        if (t1 - t0).abs() <= f64::EPSILON {
            return Err(ValueError::InvalidArgument(
                "CreateSpace range bounds must be distinct".into(),
            ));
        }
        if n > MAX_CREATE_GRID_POINTS {
            return Err(ValueError::RangeTooLong {
                limit: MAX_CREATE_GRID_POINTS,
            });
        }
        let mut xs = Vec::with_capacity(n);
        let mut ys = Vec::with_capacity(n);
        let mut zs = Vec::with_capacity(n);
        let scalar_ctx = ctx.scalar();
        for index in 0..n {
            let t = if index + 1 == n {
                t1
            } else {
                t0 + (t1 - t0) * index as f64 / (n - 1) as f64
            };
            let t_value = Value::Number(Number::Real(t));
            if func_count == 3 {
                let x = self.call_function(
                    "CreateSpace",
                    &functions[0],
                    vec![t_value.clone()],
                    &scalar_ctx,
                )?;
                let y = self.call_function(
                    "CreateSpace",
                    &functions[1],
                    vec![t_value.clone()],
                    &scalar_ctx,
                )?;
                let z =
                    self.call_function("CreateSpace", &functions[2], vec![t_value], &scalar_ctx)?;
                xs.push(mesh_real_value(&x, "CreateSpace x")?);
                ys.push(mesh_real_value(&y, "CreateSpace y")?);
                zs.push(mesh_real_value(&z, "CreateSpace z")?);
            } else {
                let result =
                    self.call_function("CreateSpace", &functions[0], vec![t_value], &scalar_ctx)?;
                if let Some([item_x, item_y, item_z]) = three_component_values(&result) {
                    xs.push(mesh_real_value(item_x, "CreateSpace x")?);
                    ys.push(mesh_real_value(item_y, "CreateSpace y")?);
                    zs.push(mesh_real_value(item_z, "CreateSpace z")?);
                } else if is_scalar_element(&result) {
                    xs.push(Value::Number(Number::Real(t)));
                    ys.push(Value::Number(Number::Real(t)));
                    zs.push(mesh_real_value(&result, "CreateSpace z")?);
                } else {
                    return Err(ValueError::InvalidArgument(
                        "CreateSpace function must return a scalar or 3-element vector".into(),
                    ));
                }
            }
        }
        Ok(Value::Vector(vec![
            Value::Vector(xs),
            Value::Vector(ys),
            Value::Vector(zs),
        ]))
    }
}

fn require_function_arg(value: &Value, _name: &str) -> Result<Arc<FunctionValue>, ValueError> {
    match value {
        Value::Function(function) => Ok(Arc::clone(function)),
        other => Err(ValueError::TypeMismatch {
            expected: "a function",
            found: other.kind(),
        }),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ValueArrayShape {
    Vector(usize),
    Matrix(usize, usize),
}

enum PreparedBoundCall<'v> {
    Sentinel(Box<Value>),
    Function(&'v Arc<FunctionValue>, Vec<Value>),
}

/// One item of a `for` loop.
trait LoopItem {
    /// The item when it is a real number.
    fn real(&self) -> Option<f64>;
    fn into_value(self) -> Result<Value, ValueError>;
}

impl LoopItem for f64 {
    #[inline]
    fn real(&self) -> Option<f64> {
        Some(*self)
    }

    fn into_value(self) -> Result<Value, ValueError> {
        Ok(Value::Number(Number::Real(self)))
    }
}

impl LoopItem for Result<Value, ValueError> {
    #[inline]
    fn real(&self) -> Option<f64> {
        match self {
            Ok(Value::Number(Number::Real(x))) => Some(*x),
            _ => None,
        }
    }

    fn into_value(self) -> Result<Value, ValueError> {
        self
    }
}

/// Decides when a loop runs compiled.
///
/// The first iterations are interpreted, which gives every local its value and
/// keeps very short loops free of compilation. An iteration the compiled body
/// cannot finish is interpreted as well; after a few of those the loop stays
/// interpreted.
struct FastLoop {
    /// Iterations to interpret before the next attempt to compile.
    warm_up: usize,
    attempts_left: usize,
}

impl FastLoop {
    /// A loop whose value is `wanted` has to materialise it and is always
    /// interpreted.
    fn new(wanted: bool) -> Self {
        Self {
            warm_up: 2,
            attempts_left: if wanted { 0 } else { 4 },
        }
    }

    /// Run as many iterations as possible, beginning with the given loop
    /// variable and value; `next` loads the following values.
    #[inline]
    #[allow(clippy::too_many_arguments)]
    fn run(
        &mut self,
        env: &Environment,
        (variable, first): (Option<&str>, f64),
        next: impl FnMut() -> Option<f64>,
        condition: Option<&Expr>,
        body: &[ProgramStep],
        scope: &mut ProgramScope<'_>,
        ctx: &EvalContext<'_>,
    ) -> LoopEnd {
        if self.attempts_left == 0 {
            return LoopEnd::Unfinished;
        }
        if self.warm_up > 0 {
            self.warm_up -= 1;
            return LoopEnd::Unfinished;
        }
        self.attempts_left -= 1;
        self.warm_up = 1;
        match CompiledLoop::new(env, variable, condition, body, scope, ctx) {
            Some(mut compiled) => compiled.run(first, next, scope, ctx.budget),
            None => {
                self.attempts_left = 0;
                LoopEnd::Unfinished
            }
        }
    }
}

/// Outcome of a `return` with a plain number.
fn real_return(value: f64) -> StepFlow {
    StepFlow::Return(Box::new(Value::Number(Number::Real(value))))
}

enum IfDecision {
    Select(bool),
    Return(Box<Value>),
    Vectorized(ValueArrayShape, Box<Value>),
}

/// True for steps that either produce a value or leave the step list.
fn always_yields(step: &ProgramStep) -> bool {
    matches!(
        step,
        ProgramStep::LocalAssign { .. }
            | ProgramStep::LocalDestructure { .. }
            | ProgramStep::Expr(_)
            | ProgramStep::Return(_)
    )
}

/// Internal program-evaluation result with a boxed error so recursive
/// program helpers keep tiny stack frames in unoptimised builds.
type ProgramResult<T> = Result<T, Box<ValueError>>;

/// Control-flow result of executing one program step or body slice.
enum StepFlow {
    Normal(Option<Box<Value>>),
    Break,
    Continue,
    Return(Box<Value>),
}

#[inline(never)]
fn program_value(value: Value) -> ProgramResult<Value> {
    match value {
        Value::Error(error) => Err(error),
        other => Ok(other),
    }
}

#[inline(never)]
fn program_bool(value: Value) -> ProgramResult<bool> {
    match program_value(value)? {
        Value::Bool(flag) => Ok(flag),
        other => Err(Box::new(ValueError::TypeMismatch {
            expected: "a boolean",
            found: other.kind(),
        })),
    }
}

fn record_program_flow(last: &mut Option<Box<Value>>, flow: StepFlow) -> Option<StepFlow> {
    match flow {
        StepFlow::Normal(value) => {
            if value.is_some() {
                *last = value;
            }
            None
        }
        signal => Some(signal),
    }
}

fn consume_program_budget(ctx: &EvalContext<'_>) -> ProgramResult<()> {
    if let Some(budget) = ctx.budget {
        budget.consume()?;
    }
    Ok(())
}

fn is_fatal_program_error(error: &ValueError) -> bool {
    matches!(
        error,
        ValueError::ProgramStepLimitExceeded { .. }
            | ValueError::RecursionLimitExceeded { .. }
            | ValueError::Stopped
    )
}

/// Functions that need an expression with an unknown variable.
fn is_symbolic_only(name: &str) -> bool {
    matches!(
        name,
        "discontPoints"
            | "getVariables"
            | "globalExtrema"
            | "globalMaxima"
            | "globalMinima"
            | "hasVariables"
            | "isContinuous"
            | "localExtrema"
            | "localMaxima"
            | "localMinima"
    )
}

fn is_vectorize_name(name: &str) -> bool {
    name == "→"
        || name.eq_ignore_ascii_case("vectorize")
        || name.eq_ignore_ascii_case("vectorise")
        || name.eq_ignore_ascii_case("op_vectorize")
}

/// Arithmetic on finite reals.
#[inline]
fn real_binary_op(op: BinOp, a: f64, b: f64) -> Result<Number, ValueError> {
    match op {
        BinOp::Add => Number::real(a + b),
        BinOp::Sub => Number::real(a - b),
        BinOp::Mul => Number::real(a * b),
        BinOp::Div if b == 0.0 => Err(ValueError::DivisionByZero),
        BinOp::Div => Number::real(a / b),
        BinOp::Pow => Number::Real(a).checked_pow(Number::Real(b)),
    }
}

/// Whether a comparison is one of the ordering relations that Mathcad chains.
fn is_ordering(op: CompareOp) -> bool {
    matches!(
        op,
        CompareOp::Lt | CompareOp::Le | CompareOp::Gt | CompareOp::Ge
    )
}

/// Flatten the left-nested comparison nodes of a chain such as
/// `a <= b < c` into its operands and comparison operators.
fn flatten_ordering_chain<'e>(
    expr: &'e Expr,
    ops: &mut Vec<CompareOp>,
    operands: &mut Vec<&'e Expr>,
) -> bool {
    match expr {
        Expr::Compare { op, lhs, rhs }
            if is_ordering(*op) && !matches!(rhs.as_ref(), Expr::Compare { .. }) =>
        {
            if !flatten_ordering_chain(lhs, ops, operands) {
                return false;
            }
            ops.push(*op);
            operands.push(rhs);
            true
        }
        Expr::Compare { .. } => false,
        other => {
            operands.push(other);
            true
        }
    }
}

/// Mathcad comparisons yield numeric 0/1 values; boolean results used in
/// arithmetic or nested comparisons coerce the same way.
fn boolean_as_number(value: &Value) -> Option<Value> {
    match value {
        Value::Bool(flag) => Number::real(if *flag { 1.0 } else { 0.0 })
            .ok()
            .map(Value::Number),
        _ => None,
    }
}

#[inline(never)]
fn apply_binary_op(
    op: BinOp,
    left: &Value,
    right: &Value,
    rules: CalculationRules,
) -> Result<Value, ValueError> {
    let left_number = boolean_as_number(left);
    let right_number = boolean_as_number(right);
    let left = left_number.as_ref().unwrap_or(left);
    let right = right_number.as_ref().unwrap_or(right);
    match op {
        BinOp::Add => left.checked_add(right),
        BinOp::Sub => left.checked_sub(right),
        BinOp::Mul => left.checked_mul(right),
        BinOp::Div => divide(left, right, rules),
        BinOp::Pow => match (left, right) {
            (Value::Matrix(_), Value::Number(Number::Real(x))) if *x == -1.0 => invert(left, rules),
            _ => left.checked_pow(right),
        },
    }
}

impl ValueArrayShape {
    fn len(self) -> usize {
        match self {
            Self::Vector(len) => len,
            Self::Matrix(rows, cols) => rows * cols,
        }
    }
}

fn is_array_value(value: &Value) -> bool {
    matches!(value, Value::Vector(_) | Value::Matrix(_))
}

fn array_shape(value: &Value) -> Option<ValueArrayShape> {
    match value {
        Value::Vector(items) => Some(ValueArrayShape::Vector(items.len())),
        Value::Matrix(matrix) => Some(ValueArrayShape::Matrix(matrix.rows, matrix.cols)),
        _ => None,
    }
}

fn array_element_at(value: &Value, index: usize) -> Result<Value, ValueError> {
    match value {
        Value::Vector(items) => items
            .get(index)
            .cloned()
            .ok_or_else(|| ValueError::InvalidArgument("vector index out of range".into())),
        Value::Matrix(matrix) => {
            validate_matrix(matrix)?;
            matrix
                .data
                .get(index)
                .cloned()
                .ok_or_else(|| ValueError::InvalidArgument("matrix index out of range".into()))
        }
        other => Ok(other.clone()),
    }
}

fn build_array(shape: ValueArrayShape, data: Vec<Value>) -> Result<Value, ValueError> {
    match shape {
        ValueArrayShape::Vector(_) => Value::vector(data),
        ValueArrayShape::Matrix(rows, cols) => Value::matrix(rows, cols, data),
    }
}

fn broadcast_value_shape(lhs: &Value, rhs: &Value) -> Result<Option<ValueArrayShape>, ValueError> {
    let lhs_shape = array_shape(lhs);
    let rhs_shape = array_shape(rhs);
    match (lhs_shape, rhs_shape) {
        (None, None) => Ok(None),
        (Some(shape), None) | (None, Some(shape)) => Ok(Some(shape)),
        (Some(a), Some(b)) if a == b => Ok(Some(a)),
        // A matrix of one column is a vector as well.
        (Some(column @ ValueArrayShape::Vector(a)), Some(ValueArrayShape::Matrix(b, 1)))
        | (Some(ValueArrayShape::Matrix(b, 1)), Some(column @ ValueArrayShape::Vector(a)))
            if a == b =>
        {
            Ok(Some(column))
        }
        (Some(_), Some(_)) => Err(ValueError::InvalidArgument(
            "vectorized arguments must have conforming shapes".into(),
        )),
    }
}

fn vectorized_binary_values(
    lhs: &Value,
    rhs: &Value,
    mut op: impl FnMut(&Value, &Value) -> Result<Value, ValueError>,
) -> Result<Value, ValueError> {
    if let Some(sentinel) = sentinel_single(lhs) {
        return Ok(sentinel);
    }
    if let Some(sentinel) = sentinel_single(rhs) {
        return Ok(sentinel);
    }
    let Some(shape) = broadcast_value_shape(lhs, rhs)? else {
        return op(lhs, rhs);
    };
    let mut data = Vec::with_capacity(shape.len());
    for index in 0..shape.len() {
        let left = array_element_at(lhs, index)?;
        let right = array_element_at(rhs, index)?;
        data.push(op(&left, &right)?);
    }
    build_array(shape, data)
}

/// Quotient of two values, where `0/0` may count as `0`.
fn divide(left: &Value, right: &Value, rules: CalculationRules) -> Result<Value, ValueError> {
    let is_zero = |value: &Value| match value {
        Value::Number(number) => number.is_zero(),
        Value::Quantity(quantity) => quantity.value.is_zero(),
        _ => false,
    };
    if rules.zero_over_zero_is_zero && is_zero(left) && is_zero(right) {
        // Dividing by one of the same unit gives the zero its unit.
        let one = match right {
            Value::Quantity(quantity) => {
                Value::quantity(Number::Real(1.0), quantity.dim, quantity.display.clone())?
            }
            _ => Value::Number(Number::Real(1.0)),
        };
        return left.checked_div(&one);
    }
    left.checked_div(right)
}

fn invert(matrix: &Value, rules: CalculationRules) -> Result<Value, ValueError> {
    if rules.strict_singularity {
        matrix.checked_strict_inverse()
    } else {
        matrix.checked_inverse()
    }
}

fn vectorized_binary(
    op: BinOp,
    lhs: &Value,
    rhs: &Value,
    rules: CalculationRules,
) -> Result<Value, ValueError> {
    vectorized_binary_values(lhs, rhs, |a, b| apply_binary_op(op, a, b, rules))
}

fn vectorized_select(
    shape: ValueArrayShape,
    condition: &Value,
    then_value: &Value,
    else_value: &Value,
) -> Result<Value, ValueError> {
    for branch in [then_value, else_value] {
        if let Some(branch_shape) = array_shape(branch)
            && branch_shape != shape
        {
            return Err(ValueError::InvalidArgument(
                "vectorized arguments must have conforming shapes".into(),
            ));
        }
    }
    let mut data = Vec::with_capacity(shape.len());
    for index in 0..shape.len() {
        let cond = array_element_at(condition, index)?;
        let Value::Bool(flag) = cond else {
            return Err(ValueError::TypeMismatch {
                expected: "a boolean",
                found: cond.kind(),
            });
        };
        let chosen = if flag {
            array_element_at(then_value, index)?
        } else {
            array_element_at(else_value, index)?
        };
        if let Some(sentinel) = sentinel_single(&chosen) {
            return Ok(sentinel);
        }
        data.push(chosen);
    }
    build_array(shape, data)
}

fn map_unary_value(
    value: &Value,
    mut op: impl FnMut(&Value) -> Result<Value, ValueError>,
) -> Result<Value, ValueError> {
    if let Some(sentinel) = sentinel_single(value) {
        return Ok(sentinel);
    }
    let Some(shape) = array_shape(value) else {
        return op(value);
    };
    let mut data = Vec::with_capacity(shape.len());
    for index in 0..shape.len() {
        let item = array_element_at(value, index)?;
        data.push(op(&item)?);
    }
    build_array(shape, data)
}

fn map_over_value_args(
    values: &[Value],
    mut op: impl FnMut(Vec<Value>) -> Result<Value, ValueError>,
) -> Result<Value, ValueError> {
    let mut shape: Option<ValueArrayShape> = None;
    for value in values {
        if let Some(candidate) = array_shape(value) {
            match shape {
                Some(existing) if existing != candidate => {
                    return Err(ValueError::InvalidArgument(
                        "vectorized arguments must have conforming shapes".into(),
                    ));
                }
                Some(_) => {}
                None => shape = Some(candidate),
            }
        }
    }
    let Some(shape) = shape else {
        return op(values.to_vec());
    };
    let mut data = Vec::with_capacity(shape.len());
    for index in 0..shape.len() {
        let mut scalar_args = Vec::with_capacity(values.len());
        for value in values {
            scalar_args.push(if is_array_value(value) {
                array_element_at(value, index)?
            } else {
                value.clone()
            });
        }
        data.push(op(scalar_args)?);
    }
    build_array(shape, data)
}

fn builtin_factorial(args: &[Value]) -> Result<Value, ValueError> {
    let value = one_arg("factorial", args)?;
    value.checked_factorial()
}

fn builtin_percent(args: &[Value]) -> Result<Value, ValueError> {
    let value = one_arg("percent", args)?;
    value.checked_percent()
}

fn builtin_xor(args: &[Value]) -> Result<Value, ValueError> {
    if args.len() != 2 {
        return Err(wrong_arity("xor", "2", args.len()));
    }
    if let Some(sentinel) = sentinel_many(args.iter()) {
        return Ok(sentinel);
    }
    match (&args[0], &args[1]) {
        (Value::Bool(a), Value::Bool(b)) => Ok(Value::Bool(*a ^ *b)),
        (Value::Bool(_), other) => Err(ValueError::TypeMismatch {
            expected: "a boolean",
            found: other.kind(),
        }),
        (other, _) => Err(ValueError::TypeMismatch {
            expected: "a boolean",
            found: other.kind(),
        }),
    }
}

fn builtin_element_of(args: &[Value]) -> Result<Value, ValueError> {
    if args.len() != 2 {
        return Err(wrong_arity("element_of", "2", args.len()));
    }
    if let Some(sentinel) = sentinel_many(args.iter()) {
        return Ok(sentinel);
    }
    let Value::String(set) = &args[1] else {
        return Err(ValueError::TypeMismatch {
            expected: "a string",
            found: args[1].kind(),
        });
    };
    let set_key = set.trim().to_ascii_lowercase();
    let is_complex = matches!(args[0], Value::Number(Number::Complex(_)));
    let is_real = matches!(args[0], Value::Number(Number::Real(_)));
    let is_quantity = matches!(args[0], Value::Quantity(_));
    let result = match set_key.as_str() {
        "the integers" | "integers" | "z" | "ℤ" => {
            is_real && matches!(args[0], Value::Number(Number::Real(x)) if x.fract() == 0.0)
        }
        "the real numbers" | "real numbers" | "reals" | "real" | "r" | "ℝ" => is_real,
        "the rational numbers" | "rational numbers" | "rationals" | "q" | "ℚ" => {
            is_real && !is_complex
        }
        "the complex numbers" | "complex numbers" | "complex" | "c" | "ℂ" => {
            (is_real || is_complex) && !is_quantity
        }
        _ => return Err(ValueError::InvalidArgument("invalid argument".into())),
    };
    Ok(Value::Bool(result))
}

fn checked_origin_index(
    value: &Value,
    origin: i64,
    len: usize,
    axis: &'static str,
) -> Result<usize, ValueError> {
    match value {
        Value::Number(Number::Real(x)) => {
            if !is_integer(*x) {
                return Err(ValueError::TypeMismatch {
                    expected: "an integer index",
                    found: ValueKind::Number,
                });
            }
            if *x < i64::MIN as f64 || *x > i64::MAX as f64 {
                return Err(ValueError::IndexOutOfBounds {
                    axis,
                    index: usize::MAX,
                    len,
                });
            }
            let index = *x as i64;
            let max = origin + len as i64 - 1;
            if index < origin || index > max {
                let encoded = if index < 0 {
                    usize::MAX
                } else {
                    usize::try_from(index).unwrap_or(usize::MAX)
                };
                return Err(ValueError::IndexOutOfBounds {
                    axis,
                    index: encoded,
                    len,
                });
            }
            Ok((index - origin) as usize)
        }
        Value::Number(Number::Complex(_)) => Err(ValueError::TypeMismatch {
            expected: "a real number",
            found: ValueKind::Number,
        }),
        Value::Quantity(_) => Err(ValueError::DimensionMismatch),
        other => Err(ValueError::TypeMismatch {
            expected: "a real number",
            found: other.kind(),
        }),
    }
}

fn builtin_last(args: &[Value], origin: i64) -> Result<Value, ValueError> {
    let value = one_arg("last", args)?;
    linalg::last(value, origin)
}

fn builtin_identity(args: &[Value]) -> Result<Value, ValueError> {
    let value = one_arg("identity", args)?;
    linalg::identity(value)
}

fn builtin_diag(args: &[Value]) -> Result<Value, ValueError> {
    let value = one_arg("diag", args)?;
    linalg::diag(value)
}

fn builtin_submatrix(args: &[Value], origin: i64) -> Result<Value, ValueError> {
    if args.len() != 5 {
        return Err(wrong_arity("submatrix", "5", args.len()));
    }
    if let Some(sentinel) = sentinel_many(args.iter()) {
        return Ok(sentinel);
    }
    let column_matrix;
    let matrix = match &args[0] {
        Value::Matrix(matrix) => matrix,
        Value::Vector(items) => {
            column_matrix = crate::value::Matrix::new(items.len(), 1, items.clone())?;
            &column_matrix
        }
        other => {
            return Err(ValueError::TypeMismatch {
                expected: "a matrix",
                found: other.kind(),
            });
        }
    };
    linalg::submatrix(matrix, &args[1], &args[2], &args[3], &args[4], origin)
}

fn builtin_augment(args: &[Value]) -> Result<Value, ValueError> {
    if args.is_empty() {
        return Err(wrong_arity("augment", "at least 1", 0));
    }
    linalg::augment(args)
}

fn builtin_stack(args: &[Value]) -> Result<Value, ValueError> {
    if args.is_empty() {
        return Err(wrong_arity("stack", "at least 1", 0));
    }
    linalg::stack(args)
}

fn builtin_reverse(args: &[Value]) -> Result<Value, ValueError> {
    let value = one_arg("reverse", args)?;
    linalg::reverse(value)
}

fn builtin_determinant(args: &[Value]) -> Result<Value, ValueError> {
    let value = one_arg("det", args)?;
    linalg::determinant(value)
}

fn row_col_selector(args: &[Value], origin: i64, row: bool) -> Result<Value, ValueError> {
    let name = if row { "matrow" } else { "matcol" };
    if args.len() != 2 {
        return Err(wrong_arity(name, "2", args.len()));
    }
    if let Some(sentinel) = sentinel_many(args.iter()) {
        return Ok(sentinel);
    }
    let (array_arg, index_arg) = if is_array_value(&args[0]) && !is_array_value(&args[1]) {
        (&args[0], &args[1])
    } else if is_array_value(&args[1]) && !is_array_value(&args[0]) {
        (&args[1], &args[0])
    } else {
        (&args[0], &args[1])
    };
    match array_arg {
        Value::Matrix(matrix) => {
            validate_matrix(matrix)?;
            if row {
                let index = checked_origin_index(index_arg, origin, matrix.rows, "row")?;
                let start = index * matrix.cols;
                Value::vector(matrix.data[start..start + matrix.cols].to_vec())
            } else {
                let index = checked_origin_index(index_arg, origin, matrix.cols, "column")?;
                let mut data = Vec::with_capacity(matrix.rows);
                for r in 0..matrix.rows {
                    data.push(matrix.data[r * matrix.cols + index].clone());
                }
                Value::vector(data)
            }
        }
        Value::Vector(items) => {
            if row {
                let index = checked_origin_index(index_arg, origin, items.len(), "row")?;
                Ok(items[index].clone())
            } else {
                let _index = checked_origin_index(index_arg, origin, 1, "column")?;
                Value::vector(items.clone())
            }
        }
        other => Err(ValueError::TypeMismatch {
            expected: "a matrix or vector",
            found: other.kind(),
        }),
    }
}

fn builtin_matrow(args: &[Value], origin: i64) -> Result<Value, ValueError> {
    row_col_selector(args, origin, true)
}

fn builtin_matcol(args: &[Value], origin: i64) -> Result<Value, ValueError> {
    row_col_selector(args, origin, false)
}

fn builtin_trace(args: &[Value]) -> Result<Value, ValueError> {
    let value = one_arg("tr", args)?;
    linalg::trace(value)
}

fn builtin_rank(args: &[Value]) -> Result<Value, ValueError> {
    let value = one_arg("rank", args)?;
    linalg::rank(value)
}

fn builtin_rref(args: &[Value]) -> Result<Value, ValueError> {
    let value = one_arg("rref", args)?;
    linalg::rref(value)
}

fn builtin_norm(args: &[Value], kind: MatrixNorm) -> Result<Value, ValueError> {
    let value = one_arg("norm", args)?;
    linalg::norm_of(value, kind)
}

fn builtin_cond(args: &[Value], kind: MatrixNorm) -> Result<Value, ValueError> {
    let value = one_arg("cond", args)?;
    linalg::condition_number(value, kind)
}

fn builtin_lsolve(args: &[Value]) -> Result<Value, ValueError> {
    if args.len() != 2 {
        return Err(wrong_arity("lsolve", "2", args.len()));
    }
    if let Some(sentinel) = sentinel_many(args.iter()) {
        return Ok(sentinel);
    }
    linalg::lsolve(&args[0], &args[1])
}

fn builtin_lu(args: &[Value]) -> Result<Value, ValueError> {
    let value = one_arg("lu", args)?;
    linalg::lu(value)
}

fn builtin_qr(args: &[Value]) -> Result<Value, ValueError> {
    let value = one_arg("qr", args)?;
    linalg::qr(value)
}

fn builtin_cholesky(args: &[Value]) -> Result<Value, ValueError> {
    let value = one_arg("cholesky", args)?;
    linalg::cholesky(value)
}

fn builtin_svd(args: &[Value]) -> Result<Value, ValueError> {
    let value = one_arg("svd", args)?;
    linalg::svd(value)
}

fn builtin_svds(args: &[Value]) -> Result<Value, ValueError> {
    let value = one_arg("svds", args)?;
    linalg::svds(value)
}

fn builtin_geninv(args: &[Value]) -> Result<Value, ValueError> {
    let value = one_arg("geninv", args)?;
    linalg::geninv(value)
}

fn builtin_eigenvals(args: &[Value]) -> Result<Value, ValueError> {
    let value = one_arg("eigenvals", args)?;
    linalg::eigenvals(value)
}

fn builtin_eigenvecs(args: &[Value]) -> Result<Value, ValueError> {
    if args.is_empty() || args.len() > 2 {
        return Err(wrong_arity("eigenvecs", "1 or 2", args.len()));
    }
    if let Some(sentinel) = sentinel_many(args.iter()) {
        return Ok(sentinel);
    }
    linalg::eigenvecs(args)
}

fn builtin_eigenvec(args: &[Value]) -> Result<Value, ValueError> {
    if args.len() != 2 {
        return Err(wrong_arity("eigenvec", "2", args.len()));
    }
    if let Some(sentinel) = sentinel_many(args.iter()) {
        return Ok(sentinel);
    }
    linalg::eigenvec(args)
}

fn builtin_sort(args: &[Value]) -> Result<Value, ValueError> {
    let value = one_arg("sort", args)?;
    linalg::sort(value)
}

fn builtin_csort(args: &[Value], origin: i64) -> Result<Value, ValueError> {
    if args.len() != 2 {
        return Err(wrong_arity("csort", "2", args.len()));
    }
    if let Some(sentinel) = sentinel_many(args.iter()) {
        return Ok(sentinel);
    }
    linalg::csort(args, origin)
}

fn builtin_rsort(args: &[Value], origin: i64) -> Result<Value, ValueError> {
    if args.len() != 2 {
        return Err(wrong_arity("rsort", "2", args.len()));
    }
    if let Some(sentinel) = sentinel_many(args.iter()) {
        return Ok(sentinel);
    }
    linalg::rsort(args, origin)
}

fn builtin_match(args: &[Value], origin: i64) -> Result<Value, ValueError> {
    if args.len() != 2 && args.len() != 3 {
        return Err(wrong_arity("match", "2 or 3", args.len()));
    }
    if let Some(sentinel) = sentinel_many(args.iter()) {
        return Ok(sentinel);
    }
    linalg::match_values(args, origin)
}

fn builtin_lookup(args: &[Value], origin: i64) -> Result<Value, ValueError> {
    if args.len() != 3 && args.len() != 4 {
        return Err(wrong_arity("lookup", "3 or 4", args.len()));
    }
    if let Some(sentinel) = sentinel_many(args.iter()) {
        return Ok(sentinel);
    }
    linalg::lookup(args, origin)
}

fn builtin_vlookup(args: &[Value], origin: i64) -> Result<Value, ValueError> {
    if args.len() != 3 && args.len() != 4 {
        return Err(wrong_arity("vlookup", "3 or 4", args.len()));
    }
    if let Some(sentinel) = sentinel_many(args.iter()) {
        return Ok(sentinel);
    }
    linalg::vlookup(args, origin)
}

fn builtin_hlookup(args: &[Value], origin: i64) -> Result<Value, ValueError> {
    if args.len() != 3 && args.len() != 4 {
        return Err(wrong_arity("hlookup", "3 or 4", args.len()));
    }
    if let Some(sentinel) = sentinel_many(args.iter()) {
        return Ok(sentinel);
    }
    linalg::hlookup(args, origin)
}

fn builtin_vhlookup(args: &[Value], origin: i64) -> Result<Value, ValueError> {
    if args.len() != 3 && args.len() != 4 {
        return Err(wrong_arity("vhlookup", "3 or 4", args.len()));
    }
    if let Some(sentinel) = sentinel_many(args.iter()) {
        return Ok(sentinel);
    }
    linalg::vhlookup(args, origin)
}

fn builtin_gcd(args: &[Value]) -> Result<Value, ValueError> {
    if args.is_empty() {
        return Err(wrong_arity("gcd", "at least 1", 0));
    }
    if let Some(sentinel) = sentinel_many(args.iter()) {
        return Ok(sentinel);
    }
    linalg::gcd(args)
}

fn builtin_lcm(args: &[Value]) -> Result<Value, ValueError> {
    if args.is_empty() {
        return Err(wrong_arity("lcm", "at least 1", 0));
    }
    if let Some(sentinel) = sentinel_many(args.iter()) {
        return Ok(sentinel);
    }
    linalg::lcm(args)
}

fn builtin_sigma_sum_product(
    name: &str,
    args: &[Value],
    product: bool,
) -> Result<Value, ValueError> {
    let value = one_arg(name, args)?;
    if let Some(sentinel) = sentinel_single(value) {
        return Ok(sentinel);
    }
    match value {
        Value::Vector(items) => {
            for item in items {
                if !matches!(
                    item,
                    Value::Number(_) | Value::Quantity(_) | Value::Bool(_) | Value::Undefined
                ) {
                    return Err(ValueError::TypeMismatch {
                        expected: "a number or quantity",
                        found: item.kind(),
                    });
                }
            }
            fold_numeric(items.iter(), product)
        }
        Value::Range(range) => fold_range(range, product),
        Value::Matrix(matrix) => {
            validate_matrix(matrix)?;
            for item in &matrix.data {
                if !matches!(
                    item,
                    Value::Number(_) | Value::Quantity(_) | Value::Undefined
                ) {
                    return Err(ValueError::TypeMismatch {
                        expected: "a number or quantity",
                        found: item.kind(),
                    });
                }
            }
            fold_numeric(matrix.data.iter(), product)
        }
        other => Err(ValueError::TypeMismatch {
            expected: "a vector, range or matrix",
            found: other.kind(),
        }),
    }
}

fn validate_function_signature(name: &str, params: &[String]) -> Result<(), ValueError> {
    if !is_valid_identifier(name) || is_reserved_name(name) {
        return Err(ValueError::InvalidArgument(format!(
            "invalid function name: {name}"
        )));
    }
    let mut seen = HashSet::with_capacity(params.len());
    for param in params {
        if !is_valid_identifier(param) || is_reserved_name(param) {
            return Err(ValueError::InvalidArgument(format!(
                "invalid parameter name: {param}"
            )));
        }
        if !seen.insert(param.as_str()) {
            return Err(ValueError::InvalidArgument(format!(
                "duplicate parameter name: {param}"
            )));
        }
    }
    Ok(())
}

const ARITY_LABELS: [&str; 33] = [
    "0", "1", "2", "3", "4", "5", "6", "7", "8", "9", "10", "11", "12", "13", "14", "15", "16",
    "17", "18", "19", "20", "21", "22", "23", "24", "25", "26", "27", "28", "29", "30", "31", "32",
];

fn arity_label(count: usize) -> &'static str {
    ARITY_LABELS
        .get(count)
        .copied()
        .unwrap_or("a different number of")
}

enum BoundCallable<'v> {
    Sentinel(Box<Value>),
    Function(&'v Arc<FunctionValue>),
}

fn bound_callable(bound: Binding<'_>) -> Result<BoundCallable<'_>, ValueError> {
    let value = match bound {
        Binding::Function(function) | Binding::Value(Value::Function(function)) => {
            return Ok(BoundCallable::Function(function));
        }
        Binding::Value(value) => value,
    };
    match sentinel_single(value) {
        Some(sentinel) => Ok(BoundCallable::Sentinel(Box::new(sentinel))),
        None => Err(ValueError::TypeMismatch {
            expected: "a function",
            found: value.kind(),
        }),
    }
}

fn function_display_name(function: &FunctionValue, call_name: &str) -> String {
    function
        .name
        .clone()
        .unwrap_or_else(|| call_name.to_string())
}

#[inline(never)]
fn check_call(
    function: &FunctionValue,
    call_name: &str,
    got: usize,
    depth: usize,
) -> Result<(), ValueError> {
    if got != function.params.len() {
        return Err(ValueError::WrongArity {
            name: function_display_name(function, call_name),
            expected: arity_label(function.params.len()),
            got,
        });
    }
    if depth >= MAX_CALL_DEPTH {
        return Err(ValueError::RecursionLimitExceeded {
            name: function_display_name(function, call_name),
            limit: MAX_CALL_DEPTH,
        });
    }
    Ok(())
}

/// Look up a bound name in local calculus bindings, the active call frame
/// (parameters, captured snapshot, implicit self-binding), or at top level
/// the global map.
fn lookup_callable<'v>(
    name: &str,
    ctx: &EvalContext<'v>,
    globals: &'v Variables,
) -> Option<Binding<'v>> {
    lookup_binding(name, ctx).or_else(|| {
        if ctx.frame.is_some() {
            return None;
        }
        globals.get(name).map(Binding::Value)
    })
}

/// Resolve a name against program locals, calculus bindings and the active
/// call frame, innermost first.
fn lookup_binding<'v>(name: &str, ctx: &EvalContext<'v>) -> Option<Binding<'v>> {
    let mut scope = ctx.program;
    while let Some(current) = scope {
        if let Some(local) = current
            .vars
            .iter()
            .find(|local| same_name(local.name, name))
        {
            return Some(Binding::Value(&local.value));
        }
        scope = current.parent;
    }
    let mut binding = ctx.local;
    while let Some(current) = binding {
        if same_name(current.name, name) {
            return Some(Binding::Value(&current.value));
        }
        binding = current.parent;
    }
    let frame = ctx.frame?;
    let function = frame.function;
    if let Some(index) = function
        .params
        .iter()
        .rposition(|param| same_name(param, name))
    {
        return frame.args.get(index).map(Binding::Value);
    }
    if let Some(value) = captured_value(&function.captured, name) {
        return Some(Binding::Value(value));
    }
    (function.name.as_deref() == Some(name)).then_some(Binding::Function(function))
}

/// Look up a captured definition. Scanning a few names beats hashing one.
fn captured_value<'v>(captured: &'v HashMap<String, Value>, name: &str) -> Option<&'v Value> {
    if captured.len() > 6 {
        return captured.get(name);
    }
    captured
        .iter()
        .find_map(|(key, value)| same_text(key, name).then_some(value))
}

/// Identifier equality tuned for short names, which a byte loop settles
/// faster than a library comparison call.
#[inline]
fn same_text(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).all(|(x, y)| x == y)
}

/// Whether a name used in an expression refers to the local name `binder`.
#[inline]
fn same_name(binder: &str, used: &str) -> bool {
    same_text(binder, used)
        || binder.len().abs_diff(used.len()) == label::MARK_LEN && binds_labelled(binder, used)
}

/// Label of a definition that was written without one.
fn default_label(value: &Value) -> NameLabel {
    match value {
        Value::Function(_) => NameLabel::Function,
        _ => NameLabel::Variable,
    }
}

/// Name of the builtin function a called name without a definition refers to.
fn builtin_name(name: &str) -> Result<&str, ValueError> {
    match NameLabel::split(name) {
        (base, None | Some(NameLabel::Function | NameLabel::Keyword)) => Ok(base),
        (base, Some(_)) => Err(ValueError::UndefinedVariable(base.to_string())),
    }
}

/// Whether a builtin, given by its lowercase name, works with a missing value
/// (`NaN`) as an argument. All others then have a missing result.
pub(crate) fn accepts_missing_values(name: &str) -> bool {
    matches!(
        name,
        "isnan"
            | "isscalar"
            | "isarray"
            | "isstring"
            | "isrange"
            | "isfunction"
            | "augment"
            | "stack"
            | "quickscreen"
            | "effects"
            | "anova"
            | "polyfit"
            | "polyfitc"
            | "polyfitstat"
            | "multidfit"
            | "montecarlo"
            | "boxplot"
            | "boxplotgraph"
            | "doelabel"
            | "readfile"
            | "readexcel"
    )
}

/// Lowercase spelling used for builtin dispatch.
fn lowercase_name(name: &str) -> Cow<'_, str> {
    if name.ends_with("_sc") {
        return Cow::Owned(crate::stdlib::scaled_name(name).to_ascii_lowercase());
    }
    if name.bytes().any(|byte| byte.is_ascii_uppercase()) {
        Cow::Owned(name.to_ascii_lowercase())
    } else {
        Cow::Borrowed(name)
    }
}

/// Builtin mapping one dimensionless number to another.
type UnaryBuiltin = fn(Number) -> Result<Number, ValueError>;

/// Elementary functions whose behaviour on a real number is exactly the
/// [`Number`] kernel; every other argument goes through `dispatch_builtin`.
fn fast_unary_builtin(name: &str) -> Option<UnaryBuiltin> {
    Some(match name.as_bytes() {
        [b's', b'i', b'n'] => Number::sin,
        [b'c', b'o', b's'] => Number::cos,
        [b't', b'a', b'n'] => Number::tan,
        [b'e', b'x', b'p'] => Number::exp,
        [b'l', b'n'] => Number::ln,
        [b's', b'q', b'r', b't'] => Number::sqrt,
        [b'a', b'b', b's'] => Number::abs,
        [b'a', b's', b'i', b'n'] => Number::asin,
        [b'a', b'c', b'o', b's'] => Number::acos,
        [b'a', b't', b'a', b'n'] => Number::atan,
        [b's', b'i', b'n', b'h'] => Number::sinh,
        [b'c', b'o', b's', b'h'] => Number::cosh,
        [b't', b'a', b'n', b'h'] => Number::tanh,
        _ => return None,
    })
}

fn tol_from_value(value: &Value) -> Result<f64, ValueError> {
    match value {
        Value::Number(Number::Real(x)) => calculus::validate_tol(*x),
        other => Err(ValueError::TypeMismatch {
            expected: "a real scalar",
            found: other.kind(),
        }),
    }
}

fn integer_bound(value: &Value, label: &str) -> Result<i64, ValueError> {
    let raw = match value {
        Value::Number(Number::Real(x)) => *x,
        other => {
            return Err(ValueError::TypeMismatch {
                expected: "an integer",
                found: other.kind(),
            });
        }
    };
    if !raw.is_finite() || raw.fract() != 0.0 || raw < (i64::MIN as f64) || raw >= (i64::MAX as f64)
    {
        return Err(ValueError::InvalidArgument(format!(
            "{label} must be a finite integer"
        )));
    }
    Ok(raw as i64)
}

/// Value of a unit or constant whose label says which of them it is.
fn lookup_labelled_builtin(base: &str, label: NameLabel) -> Result<Value, ValueError> {
    match label {
        NameLabel::Constant => lookup_constant_or_unit(base),
        NameLabel::Unit => match lookup_unit(base) {
            Some(value) => value,
            None => Err(ValueError::UndefinedVariable(base.to_string())),
        },
        _ => Err(ValueError::UndefinedVariable(base.to_string())),
    }
}

/// A built-in function to be the argument of another one or an element of an
/// array. It takes the arguments that can't be left out.
#[inline(never)]
fn builtin_as_value(name: &str) -> Value {
    let count = function_doc(name).map_or(1, |doc| doc.required_arguments().max(1));
    let params: Vec<String> = (1..=count).map(|place| format!("x{place}")).collect();
    let body = Expr::Call {
        name: name.to_owned(),
        args: params.iter().cloned().map(Expr::Ident).collect(),
    };
    // A name would make the call in the body one of this function itself.
    Value::Function(Arc::new(FunctionValue::new(
        None,
        params,
        Arc::new(body),
        Arc::default(),
    )))
}

fn lookup_constant_or_unit(name: &str) -> Result<Value, ValueError> {
    if let (base, Some(label)) = NameLabel::split(name) {
        return lookup_labelled_builtin(base, label);
    }
    match name {
        "pi" | "π" => return Number::real(PI).map(Value::Number),
        "e" => return Number::real(E).map(Value::Number),
        "γ" => return Number::real(std::f64::consts::EULER_GAMMA).map(Value::Number),
        "Catalan" => return Number::real(0.915_965_594_177_219).map(Value::Number),
        "∞" | "infinity" => return Number::real(INFINITE_BOUND_THRESHOLD).map(Value::Number),
        "NaN" | "undefined" => return Ok(Value::Undefined),
        "i" | "j" => return Number::complex(0.0, 1.0).map(Value::Number),
        "ℤ" => return Ok(Value::String("the integers".into())),
        "ℝ" => return Ok(Value::String("the real numbers".into())),
        "ℚ" => return Ok(Value::String("the rational numbers".into())),
        "ℂ" => return Ok(Value::String("the complex numbers".into())),
        _ => {}
    }
    if let Some(constant) = lookup_constant(name) {
        return Ok(Value::linear_quantity(
            Number::real(constant.value)?,
            constant.dim,
            None,
        ));
    }
    lookup_unit(name).unwrap_or_else(|| Err(ValueError::UndefinedVariable(name.to_string())))
}

/// Value of a unit symbol, or `None` when there is no such unit.
fn lookup_unit(name: &str) -> Option<Result<Value, ValueError>> {
    let (scale, dim) = lookup_unit_scale(name)?;
    if scale.is_affine() {
        return Some(Err(ValueError::InvalidArgument(
            "affine unit requires a temperature value".into(),
        )));
    }
    let factor = Number::real(scale.scale_factor());
    Some(factor.map(|factor| {
        if dim.is_dimensionless() {
            Value::Number(factor)
        } else {
            Value::linear_quantity(factor, dim, Some(name.to_string()))
        }
    }))
}

fn constant_or_unit_kind(name: &str) -> Option<ValueKind> {
    match name {
        "pi" | "π" | "e" | "γ" | "Catalan" | "∞" | "infinity" | "i" | "j" => {
            Some(ValueKind::Number)
        }
        "NaN" | "undefined" => Some(ValueKind::Undefined),
        "ℤ" | "ℝ" | "ℚ" | "ℂ" => Some(ValueKind::String),
        _ if lookup_constant(name).is_some() => Some(ValueKind::Quantity),
        _ => lookup_unit_scale(name).map(|(_, dim)| {
            if dim.is_dimensionless() {
                ValueKind::Number
            } else {
                ValueKind::Quantity
            }
        }),
    }
}

fn value_to_quantity(value: &Value) -> Result<Quantity, ValueError> {
    match value {
        Value::Number(Number::Real(x)) => Ok(Quantity::scalar(*x)),
        Value::Quantity(q) => q.as_quantity(),
        other => Err(ValueError::TypeMismatch {
            expected: "a real scalar or quantity",
            found: other.kind(),
        }),
    }
}

fn eval_affine_literal(value: f64, unit: &str) -> Result<Value, ValueError> {
    let info = lookup_unit_info(unit)
        .ok_or_else(|| ValueError::Unit(UnitError::UnknownUnit(unit.to_string())))?;
    let UnitScale::Affine { .. } = info.scale else {
        return Err(ValueError::InvalidArgument(format!(
            "unit {unit} is not an affine temperature scale"
        )));
    };
    if info.dim != Dimension::TEMPERATURE {
        return Err(ValueError::InvalidArgument(
            "affine units are only defined for temperature".into(),
        ));
    }
    let input = Number::real(value)?;
    let Number::Real(raw) = input else {
        return Err(ValueError::InvalidTemperatureOperation);
    };
    let si = Number::real(info.scale.to_si(raw))?;
    QuantityValue::new(si, info.dim, Some(unit.to_string())).map(Value::Quantity)
}

fn origin_from_value(value: &Value) -> Result<i64, ValueError> {
    match value {
        Value::Number(Number::Real(x)) => {
            if !x.is_finite() || x.fract() != 0.0 || *x < i64::MIN as f64 || *x > i64::MAX as f64 {
                return Err(ValueError::InvalidArgument(
                    "ORIGIN must be an integer".into(),
                ));
            }
            Ok(*x as i64)
        }
        Value::Number(Number::Complex(_)) => Err(ValueError::TypeMismatch {
            expected: "a real integer",
            found: ValueKind::Number,
        }),
        Value::Quantity(_) => Err(ValueError::DimensionMismatch),
        other => Err(ValueError::TypeMismatch {
            expected: "a real integer",
            found: other.kind(),
        }),
    }
}

const MAX_CREATE_GRID_POINTS: usize = 1_000_000;

fn mesh_real_arg(value: &Value, name: &str) -> Result<f64, ValueError> {
    match value {
        Value::Number(Number::Real(x)) if x.is_finite() => Ok(*x),
        Value::Quantity(quantity) => match quantity.value {
            Number::Real(x) if x.is_finite() => Ok(x),
            _ => Err(ValueError::InvalidArgument(format!(
                "{name} range bounds must be real"
            ))),
        },
        _ => Err(ValueError::InvalidArgument(format!(
            "{name} range bounds must be real"
        ))),
    }
}

fn mesh_grid_count(value: &Value, name: &str) -> Result<usize, ValueError> {
    let raw = match value {
        Value::Number(Number::Real(x)) if x.is_finite() && x.fract() == 0.0 => *x,
        _ => {
            return Err(ValueError::InvalidArgument(format!(
                "{name} grid size must be a dimensionless integer greater than 1"
            )));
        }
    };
    if raw < 2.0 || raw > 65_536.0 {
        return Err(ValueError::InvalidArgument(format!(
            "{name} grid size must be an integer greater than 1"
        )));
    }
    Ok(raw as usize)
}

fn three_component_values(value: &Value) -> Option<[&Value; 3]> {
    match value {
        Value::Vector(items) if items.len() == 3 => Some([&items[0], &items[1], &items[2]]),
        Value::Matrix(matrix)
            if (matrix.rows == 3 && matrix.cols == 1) || (matrix.rows == 1 && matrix.cols == 3) =>
        {
            Some([&matrix.data[0], &matrix.data[1], &matrix.data[2]])
        }
        _ => None,
    }
}

fn mesh_real_value(value: &Value, context: &str) -> Result<Value, ValueError> {
    match value {
        Value::Number(Number::Real(x)) if x.is_finite() => Number::real(*x).map(Value::Number),
        Value::Quantity(quantity) => match quantity.value {
            Number::Real(x) if x.is_finite() => Ok(Value::Quantity(quantity.clone())),
            _ => Err(ValueError::InvalidArgument(format!(
                "{context} must be a real value"
            ))),
        },
        _ => Err(ValueError::InvalidArgument(format!(
            "{context} must be a real value"
        ))),
    }
}

fn wrong_arity(name: &str, expected: &'static str, got: usize) -> ValueError {
    ValueError::WrongArity {
        name: name.to_string(),
        expected,
        got,
    }
}

fn one_arg<'a>(name: &str, args: &'a [Value]) -> Result<&'a Value, ValueError> {
    match args {
        [arg] => Ok(arg),
        _ => Err(wrong_arity(name, "1", args.len())),
    }
}

fn require_dimensionless_number(value: &Value) -> Result<Number, ValueError> {
    match value {
        Value::Number(number) => Ok(*number),
        Value::Quantity(_) => Err(ValueError::DimensionMismatch),
        other => Err(ValueError::TypeMismatch {
            expected: "a number",
            found: other.kind(),
        }),
    }
}

fn unary_number(
    name: &str,
    args: &[Value],
    operation: fn(Number) -> Result<Number, ValueError>,
) -> Result<Value, ValueError> {
    let value = one_arg(name, args)?;
    let number = require_dimensionless_number(value)?;
    operation(number).map(Value::Number)
}

fn builtin_log(args: &[Value]) -> Result<Value, ValueError> {
    if args.is_empty() || args.len() > 2 {
        return Err(wrong_arity("log", "1 or 2", args.len()));
    }
    let value = &args[0];
    let number = require_dimensionless_number(value)?;
    let base = if let Some(base_arg) = args.get(1) {
        match base_arg {
            Value::Number(Number::Real(b)) => {
                if !b.is_finite() || *b <= 0.0 || *b == 1.0 {
                    return Err(ValueError::InvalidArgument("Invalid base".into()));
                }
                Some(*b)
            }
            Value::Number(Number::Complex(_)) => {
                return Err(ValueError::InvalidArgument("Invalid base".into()));
            }
            Value::Quantity(_) => return Err(ValueError::DimensionMismatch),
            other => {
                return Err(ValueError::TypeMismatch {
                    expected: "a real number",
                    found: other.kind(),
                });
            }
        }
    } else {
        None
    };
    if number.is_zero() {
        return Err(ValueError::InvalidArgument("log(0) is undefined".into()));
    }
    match base {
        None => number.log10().map(Value::Number),
        Some(b) => {
            if b == 10.0 {
                return number.log10().map(Value::Number);
            }
            let ln_value = number.ln()?;
            let ln_base = Number::real(b)?.ln()?;
            ln_value.checked_div(ln_base).map(Value::Number)
        }
    }
}

fn builtin_sqrt(args: &[Value]) -> Result<Value, ValueError> {
    let value = one_arg("sqrt", args)?;
    match value {
        Value::Number(number) => number.sqrt().map(Value::Number),
        Value::Quantity(q) => {
            if q.is_point() {
                return Err(ValueError::InvalidTemperatureOperation);
            }
            let dim = q
                .dim
                .checked_powf(0.5)
                .ok_or(ValueError::DimensionOverflow)?;
            let result = q.value.sqrt()?;
            Value::quantity(result, dim, None)
        }
        other => Err(ValueError::TypeMismatch {
            expected: "a number or quantity",
            found: other.kind(),
        }),
    }
}

fn builtin_cbrt(args: &[Value]) -> Result<Value, ValueError> {
    let value = one_arg("cbrt", args)?;
    match value {
        Value::Number(number) => number.cbrt().map(Value::Number),
        Value::Quantity(q) => {
            if q.is_point() {
                return Err(ValueError::InvalidTemperatureOperation);
            }
            let dim = q
                .dim
                .checked_pow_ratio(1, 3)
                .ok_or(ValueError::DimensionOverflow)?;
            let result = q.value.cbrt()?;
            Value::quantity(result, dim, None)
        }
        other => Err(ValueError::TypeMismatch {
            expected: "a number or quantity",
            found: other.kind(),
        }),
    }
}

fn builtin_abs(args: &[Value]) -> Result<Value, ValueError> {
    let value = one_arg("abs", args)?;
    match value {
        Value::Number(number) => number.abs().map(Value::Number),
        Value::Quantity(q) => {
            if q.is_point() {
                return Err(ValueError::InvalidTemperatureOperation);
            }
            let magnitude = q.value.abs()?;
            Value::quantity(magnitude, q.dim, q.display.clone())
        }
        Value::Vector(_) => {
            let extracted = extract_vector_for_linalg(value)?;
            vector_norm_value(&extracted)
        }
        Value::Matrix(matrix) => {
            validate_matrix(matrix)?;
            if matrix.cols == 1 && matrix.rows > 1 {
                let items = matrix.data.clone();
                let vector = Value::Vector(items);
                let extracted = extract_vector_for_linalg(&vector)?;
                vector_norm_value(&extracted)
            } else if matrix.rows == matrix.cols {
                linalg::determinant(value)
            } else {
                Err(ValueError::InvalidArgument("must be square".into()))
            }
        }
        other => Err(ValueError::TypeMismatch {
            expected: "a number or quantity",
            found: other.kind(),
        }),
    }
}

fn extract_vector_for_linalg(value: &Value) -> Result<Vec<Value>, ValueError> {
    let Value::Vector(items) = value else {
        return Err(ValueError::InvalidArgument("expected a vector".into()));
    };
    Ok(items.clone())
}

fn vector_norm_value(items: &[Value]) -> Result<Value, ValueError> {
    if items.is_empty() {
        return Number::real(0.0).map(Value::Number);
    }
    let mut dimension: Option<Dimension> = None;
    let mut display: Option<String> = None;
    let mut display_consistent = true;
    let mut sum = 0.0_f64;
    for (index, item) in items.iter().enumerate() {
        let (magnitude, item_dim) = match item {
            Value::Number(number) => (number.magnitude()?, Dimension::DIMENSIONLESS),
            Value::Quantity(q) => {
                if q.is_point() {
                    return Err(ValueError::InvalidTemperatureOperation);
                }
                let magnitude = q.value.magnitude()?;
                if index == 0 {
                    display = q.display.clone();
                } else if display != q.display {
                    display_consistent = false;
                }
                (magnitude, q.dim)
            }
            other => {
                return Err(ValueError::TypeMismatch {
                    expected: "a number or quantity",
                    found: other.kind(),
                });
            }
        };
        match dimension {
            None => dimension = Some(item_dim),
            Some(existing) if existing != item_dim => return Err(ValueError::DimensionMismatch),
            Some(_) => {}
        }
        if matches!(item, Value::Number(_)) && dimension != Some(Dimension::DIMENSIONLESS) {
            return Err(ValueError::DimensionMismatch);
        }
        sum += magnitude * magnitude;
    }
    let norm = sum.sqrt();
    if !norm.is_finite() {
        return Err(ValueError::NonFiniteResult);
    }
    let dim = dimension.unwrap_or(Dimension::DIMENSIONLESS);
    let display = if display_consistent { display } else { None };
    if dim.is_dimensionless() {
        Number::real(norm).map(Value::Number)
    } else {
        QuantityValue::new(Number::real(norm)?, dim, display).map(Value::Quantity)
    }
}

fn builtin_re(args: &[Value]) -> Result<Value, ValueError> {
    let value = one_arg("re", args)?;
    match value {
        Value::Number(number) => Number::real(number.re()).map(Value::Number),
        Value::Quantity(q) => {
            let real = Number::real(q.value.re())?;
            QuantityValue::new(real, q.dim, q.display.clone()).map(Value::Quantity)
        }
        other => Err(ValueError::TypeMismatch {
            expected: "a number or quantity",
            found: other.kind(),
        }),
    }
}

fn builtin_im(args: &[Value]) -> Result<Value, ValueError> {
    let value = one_arg("im", args)?;
    match value {
        Value::Number(number) => Number::real(number.im()).map(Value::Number),
        Value::Quantity(q) => {
            if q.is_point() {
                return Err(ValueError::InvalidTemperatureOperation);
            }
            let imag = Number::real(q.value.im())?;
            Value::quantity(imag, q.dim, q.display.clone())
        }
        other => Err(ValueError::TypeMismatch {
            expected: "a number or quantity",
            found: other.kind(),
        }),
    }
}

fn builtin_conj(args: &[Value]) -> Result<Value, ValueError> {
    let value = one_arg("conj", args)?;
    value.checked_conjugate()
}

fn builtin_arg(args: &[Value]) -> Result<Value, ValueError> {
    let value = one_arg("arg", args)?;
    match value {
        Value::Number(number) => Number::real(number.arg()?).map(Value::Number),
        Value::Quantity(q) => Number::real(q.value.arg()?).map(Value::Number),
        other => Err(ValueError::TypeMismatch {
            expected: "a number or quantity",
            found: other.kind(),
        }),
    }
}

fn check_non_negative_radius(radius: f64) -> Result<(), ValueError> {
    if radius < 0.0 {
        return Err(ValueError::InvalidArgument("must be non-negative".into()));
    }
    Ok(())
}

fn builtin_polar(args: &[Value]) -> Result<Value, ValueError> {
    if args.len() != 2 {
        return Err(wrong_arity("polar", "2", args.len()));
    }
    if let Some(sentinel) = sentinel_many(args.iter()) {
        return Ok(sentinel);
    }
    let theta = match &args[1] {
        Value::Number(Number::Real(theta)) => *theta,
        Value::Number(Number::Complex(_)) => {
            return Err(ValueError::TypeMismatch {
                expected: "a real number",
                found: ValueKind::Number,
            });
        }
        Value::Quantity(_) => return Err(ValueError::DimensionMismatch),
        other => {
            return Err(ValueError::TypeMismatch {
                expected: "a real number",
                found: other.kind(),
            });
        }
    };
    match &args[0] {
        Value::Number(Number::Real(radius)) => {
            check_non_negative_radius(*radius)?;
            let (re, im) = polar_components(*radius, theta)?;
            Number::complex(re, im).map(Value::Number)
        }
        Value::Number(Number::Complex(_)) => Err(ValueError::TypeMismatch {
            expected: "a real number",
            found: ValueKind::Number,
        }),
        Value::Quantity(q) => {
            if q.is_point() {
                return Err(ValueError::InvalidTemperatureOperation);
            }
            let Number::Real(radius) = q.value else {
                return Err(ValueError::TypeMismatch {
                    expected: "a real quantity",
                    found: ValueKind::Quantity,
                });
            };
            check_non_negative_radius(radius)?;
            let (re, im) = polar_components(radius, theta)?;
            let value = Number::complex(re, im)?;
            Value::quantity(value, q.dim, q.display.clone())
        }
        other => Err(ValueError::TypeMismatch {
            expected: "a real number or quantity",
            found: other.kind(),
        }),
    }
}

fn builtin_to_unit(args: &[Value]) -> Result<Value, ValueError> {
    if args.len() != 2 {
        return Err(wrong_arity("to_unit", "2", args.len()));
    }
    let symbol = match &args[1] {
        Value::String(symbol) => symbol.clone(),
        other => {
            return Err(ValueError::TypeMismatch {
                expected: "a string",
                found: other.kind(),
            });
        }
    };
    let info = lookup_unit_info(&symbol)
        .ok_or_else(|| ValueError::Unit(UnitError::UnknownUnit(symbol.clone())))?;
    match &args[0] {
        Value::Quantity(q) => {
            if info.dim != q.dim {
                return Err(ValueError::DimensionMismatch);
            }
            if info.scale.is_affine() {
                if q.dim != Dimension::TEMPERATURE {
                    return Err(ValueError::InvalidArgument(
                        "affine units are only defined for temperature".into(),
                    ));
                }
                let Number::Real(si) = q.value else {
                    return Err(ValueError::TypeMismatch {
                        expected: "a real quantity",
                        found: ValueKind::Quantity,
                    });
                };
                let value = Number::real(si)?;
                QuantityValue::new(value, q.dim, Some(symbol)).map(Value::Quantity)
            } else {
                Value::quantity(q.value, q.dim, Some(symbol))
            }
        }
        Value::Number(number) => {
            if info.dim.is_dimensionless() {
                Ok(Value::Number(*number))
            } else {
                Err(ValueError::DimensionMismatch)
            }
        }
        other => Err(ValueError::TypeMismatch {
            expected: "a number or quantity",
            found: other.kind(),
        }),
    }
}

fn apply_round_mode(number: Number, mode: RoundMode, exact: bool) -> Result<Number, ValueError> {
    let checked_round = |x, mode| {
        if exact {
            checked_round(x, mode)
        } else {
            nearly_round(x, mode)
        }
    };
    match number {
        Number::Real(x) => Number::real(checked_round(x, mode)?),
        Number::Complex(c) => {
            let re = checked_round(c.re, mode)?;
            let im = checked_round(c.im, mode)?;
            Number::complex(re, im)
        }
    }
}

fn builtin_round(
    name: &str,
    args: &[Value],
    mode: RoundMode,
    exact: bool,
) -> Result<Value, ValueError> {
    let value = one_arg(name, args)?;
    let number = require_dimensionless_number(value)?;
    apply_round_mode(number, mode, exact).map(Value::Number)
}

fn round_places_component(x: f64, places: i32) -> Result<f64, ValueError> {
    if places == 0 {
        return checked_round(x, RoundMode::Round);
    }
    let sign = if x < 0.0 { -1.0 } else { 1.0 };
    let magnitude = x.abs();
    if magnitude > 4_503_599_627_370_495.0 {
        return Number::real(x).map(|n| n.re());
    }
    let out = if places > 0 {
        let scale = 10f64.powi(places);
        let scaled = scale * magnitude;
        if !scaled.is_finite() {
            return Err(ValueError::NonFiniteResult);
        }
        checked_round(scaled, RoundMode::Round)? / scale
    } else {
        let scale = 10f64.powi(-places);
        checked_round(magnitude / scale, RoundMode::Round)? * scale
    };
    Number::real(sign * out).map(|n| n.re())
}

fn apply_round_places(number: Number, places: i32) -> Result<Number, ValueError> {
    match number {
        Number::Real(x) => Number::real(round_places_component(x, places)?),
        Number::Complex(c) => {
            let re = round_places_component(c.re, places)?;
            let im = round_places_component(c.im, places)?;
            Number::complex(re, im)
        }
    }
}

fn builtin_round_places(args: &[Value]) -> Result<Value, ValueError> {
    if args.is_empty() || args.len() > 2 {
        return Err(wrong_arity("round", "1 or 2", args.len()));
    }
    let number = require_dimensionless_number(&args[0])?;
    let places = if let Some(place_arg) = args.get(1) {
        match place_arg {
            Value::Number(Number::Real(x)) => {
                if x.fract() != 0.0 {
                    return Err(ValueError::InvalidArgument("must be integer".into()));
                }
                if *x < -307.0 {
                    return Ok(Value::Number(Number::Real(0.0)));
                }
                if *x > 307.0 {
                    return Ok(Value::Number(number));
                }
                *x as i32
            }
            Value::Number(Number::Complex(_)) => {
                return Err(ValueError::InvalidArgument("must be real".into()));
            }
            Value::Quantity(_) => return Err(ValueError::DimensionMismatch),
            other => {
                return Err(ValueError::TypeMismatch {
                    expected: "a real number",
                    found: other.kind(),
                });
            }
        }
    } else {
        0
    };
    apply_round_places(number, places).map(Value::Number)
}

fn round_multiple_magnitude(value: &Value) -> Result<Value, ValueError> {
    match value {
        Value::Number(Number::Real(x)) => {
            if *x == 0.0 {
                return Err(ValueError::DivisionByZero);
            }
            Number::real(x.abs()).map(Value::Number)
        }
        Value::Number(Number::Complex(_)) => Err(ValueError::TypeMismatch {
            expected: "a real number",
            found: ValueKind::Number,
        }),
        Value::Quantity(q) => match q.value {
            Number::Real(x) => {
                if x == 0.0 {
                    return Err(ValueError::DivisionByZero);
                }
                Value::quantity(Number::real(x.abs())?, q.dim, q.display.clone())
            }
            Number::Complex(_) => Err(ValueError::TypeMismatch {
                expected: "a real quantity",
                found: ValueKind::Quantity,
            }),
        },
        other => Err(ValueError::TypeMismatch {
            expected: "a real number or quantity",
            found: other.kind(),
        }),
    }
}

fn builtin_multiple_round(
    name: &str,
    args: &[Value],
    mode: RoundMode,
    exact: bool,
) -> Result<Value, ValueError> {
    if args.len() != 2 {
        return Err(wrong_arity(name, "2", args.len()));
    }
    // Reference `Efi.Core::{Ceil,Floor,Round,Trunc}` validate that the second
    // argument is real and apply it through its absolute magnitude.
    let multiple = round_multiple_magnitude(&args[1])?;
    let quotient = args[0].checked_div(&multiple)?;
    let rounded = match quotient {
        Value::Number(number) => Value::Number(apply_round_mode(number, mode, exact)?),
        Value::Quantity(q) => {
            let rounded = apply_round_mode(q.value, mode, exact)?;
            Value::quantity(rounded, q.dim, q.display)?
        }
        other => {
            return Err(ValueError::TypeMismatch {
                expected: "a number or quantity",
                found: other.kind(),
            });
        }
    };
    rounded.checked_mul(&multiple)
}

fn builtin_sign(name: &str, args: &[Value]) -> Result<Value, ValueError> {
    let value = one_arg(name, args)?;
    match value {
        Value::Number(Number::Real(x)) => Number::real(real_sign(*x)?).map(Value::Number),
        Value::Number(Number::Complex(_)) => Err(ValueError::TypeMismatch {
            expected: "a real number",
            found: ValueKind::Number,
        }),
        Value::Quantity(q) => match q.value {
            Number::Real(x) => Number::real(real_sign(x)?).map(Value::Number),
            Number::Complex(_) => Err(ValueError::TypeMismatch {
                expected: "a real quantity",
                found: ValueKind::Quantity,
            }),
        },
        other => Err(ValueError::TypeMismatch {
            expected: "a number or quantity",
            found: other.kind(),
        }),
    }
}

fn builtin_signum(args: &[Value]) -> Result<Value, ValueError> {
    if args.is_empty() || args.len() > 2 {
        return Err(wrong_arity("signum", "1 or 2", args.len()));
    }
    let fallback = if let Some(arg) = args.get(1) {
        match arg {
            Value::Number(_) | Value::Quantity(_) => arg.clone(),
            other => {
                return Err(ValueError::TypeMismatch {
                    expected: "a number or quantity",
                    found: other.kind(),
                });
            }
        }
    } else {
        Number::real(1.0).map(Value::Number)?
    };
    let sign_unit = |number: Number| -> Result<Value, ValueError> {
        if number.is_zero() {
            return Ok(fallback.clone());
        }
        match number {
            Number::Real(x) => Number::real(real_sign(x)?).map(Value::Number),
            Number::Complex(c) => {
                let magnitude = c.magnitude()?;
                Number::complex(c.re / magnitude, c.im / magnitude).map(Value::Number)
            }
        }
    };
    match &args[0] {
        Value::Number(number) => sign_unit(*number),
        Value::Quantity(q) => match q.value {
            Number::Real(x) if q.is_point() => {
                if x == 0.0 {
                    Ok(fallback)
                } else {
                    Number::real(real_sign(x)?).map(Value::Number)
                }
            }
            Number::Real(x) => Number::real(real_sign(x)?).map(Value::Number),
            Number::Complex(c) => {
                let magnitude = c.magnitude()?;
                Number::complex(c.re / magnitude, c.im / magnitude).map(Value::Number)
            }
        },
        other => Err(ValueError::TypeMismatch {
            expected: "a number or quantity",
            found: other.kind(),
        }),
    }
}

fn builtin_csgn(args: &[Value]) -> Result<Value, ValueError> {
    let value = one_arg("csgn", args)?;
    let number = require_dimensionless_number(value)?;
    if number.is_zero() {
        return Number::real(0.0).map(Value::Number);
    }
    let sign = if number.re() > 0.0 || (number.re() == 0.0 && number.im() > 0.0) {
        1.0
    } else {
        -1.0
    };
    Number::real(sign).map(Value::Number)
}

fn builtin_atan2(args: &[Value]) -> Result<Value, ValueError> {
    if args.len() != 2 {
        return Err(wrong_arity("atan2", "2", args.len()));
    }
    let (x, y) = match (&args[0], &args[1]) {
        (Value::Number(Number::Real(x)), Value::Number(Number::Real(y))) => (*x, *y),
        (Value::Quantity(x), Value::Quantity(y)) => {
            if x.dim != y.dim {
                return Err(ValueError::DimensionMismatch);
            }
            let (Number::Real(xv), Number::Real(yv)) = (&x.value, &y.value) else {
                return Err(ValueError::TypeMismatch {
                    expected: "a real quantity",
                    found: ValueKind::Quantity,
                });
            };
            (*xv, *yv)
        }
        (Value::Number(Number::Complex(_)), _) | (_, Value::Number(Number::Complex(_))) => {
            return Err(ValueError::TypeMismatch {
                expected: "a real number",
                found: ValueKind::Number,
            });
        }
        (Value::Quantity(q), _) if matches!(q.value, Number::Complex(_)) => {
            return Err(ValueError::TypeMismatch {
                expected: "a real quantity",
                found: ValueKind::Quantity,
            });
        }
        (_, Value::Quantity(q)) if matches!(q.value, Number::Complex(_)) => {
            return Err(ValueError::TypeMismatch {
                expected: "a real quantity",
                found: ValueKind::Quantity,
            });
        }
        (a, b)
            if matches!(a, Value::Number(_) | Value::Quantity(_))
                && matches!(b, Value::Number(_) | Value::Quantity(_)) =>
        {
            return Err(ValueError::DimensionMismatch);
        }
        (Value::Number(_) | Value::Quantity(_), b) => {
            return Err(ValueError::TypeMismatch {
                expected: "a number or quantity",
                found: b.kind(),
            });
        }
        (a, _) => {
            return Err(ValueError::TypeMismatch {
                expected: "a number or quantity",
                found: a.kind(),
            });
        }
    };
    if x == 0.0 && y == 0.0 {
        return Err(ValueError::InvalidArgument(
            "atan2(0, 0) is undefined".into(),
        ));
    }
    // Mathcad `atan2(x, y)` = arg(x + yi): first argument is x, second is y.
    let angle = checked_atan2(y, x)?;
    Number::real(angle).map(Value::Number)
}

fn builtin_mod(args: &[Value]) -> Result<Value, ValueError> {
    if args.len() != 2 {
        return Err(wrong_arity("mod", "2", args.len()));
    }
    match (&args[0], &args[1]) {
        (Value::Number(Number::Real(a)), Value::Number(Number::Real(b))) => {
            Number::real(checked_rem(*a, *b)?).map(Value::Number)
        }
        (Value::Quantity(a), Value::Quantity(b)) => {
            if a.dim != b.dim {
                return Err(ValueError::DimensionMismatch);
            }
            let (Number::Real(av), Number::Real(bv)) = (&a.value, &b.value) else {
                return Err(ValueError::TypeMismatch {
                    expected: "a real quantity",
                    found: ValueKind::Quantity,
                });
            };
            let remainder = Number::real(checked_rem(*av, *bv)?)?;
            Value::quantity(remainder, a.dim, a.display.clone())
        }
        (Value::Number(Number::Complex(_)), _) | (_, Value::Number(Number::Complex(_))) => {
            Err(ValueError::TypeMismatch {
                expected: "a real number",
                found: ValueKind::Number,
            })
        }
        (Value::Quantity(a), _) if matches!(a.value, Number::Complex(_)) => {
            Err(ValueError::TypeMismatch {
                expected: "a real quantity",
                found: ValueKind::Quantity,
            })
        }
        (_, Value::Quantity(b)) if matches!(b.value, Number::Complex(_)) => {
            Err(ValueError::TypeMismatch {
                expected: "a real quantity",
                found: ValueKind::Quantity,
            })
        }
        (a, b)
            if matches!(a, Value::Number(_) | Value::Quantity(_))
                && matches!(b, Value::Number(_) | Value::Quantity(_)) =>
        {
            Err(ValueError::DimensionMismatch)
        }
        (Value::Number(_) | Value::Quantity(_), b) => Err(ValueError::TypeMismatch {
            expected: "a number or quantity",
            found: b.kind(),
        }),
        (a, _) => Err(ValueError::TypeMismatch {
            expected: "a number or quantity",
            found: a.kind(),
        }),
    }
}

fn builtin_minmax(name: &str, args: &[Value], maximum: bool) -> Result<Value, ValueError> {
    if args.is_empty() {
        return Err(wrong_arity(name, "at least 1", 0));
    }
    let mut items: Vec<&Value> = Vec::new();
    for arg in args {
        match arg {
            Value::Vector(items_vec) => items.extend(items_vec.iter()),
            Value::Matrix(matrix) => {
                validate_matrix(matrix)?;
                items.extend(matrix.data.iter());
            }
            other => items.push(other),
        }
    }
    if items.is_empty() {
        return Err(ValueError::InvalidArgument(
            "cannot take the minimum or maximum of an empty array".into(),
        ));
    }
    if items.iter().all(|v| matches!(v, Value::String(_))) {
        let mut best: Option<&str> = None;
        for item in &items {
            let Value::String(text) = item else {
                continue;
            };
            best = Some(match best {
                None => text.as_str(),
                Some(current) => {
                    if maximum {
                        if text.as_str() > current {
                            text
                        } else {
                            current
                        }
                    } else if text.as_str() < current {
                        text
                    } else {
                        current
                    }
                }
            });
        }
        return Ok(Value::String(best.unwrap_or("").to_string()));
    }
    let all_numeric = items
        .iter()
        .all(|v| matches!(v, Value::Number(_) | Value::Quantity(_)));
    if !all_numeric {
        let bad = items
            .iter()
            .find(|v| !matches!(v, Value::Number(_) | Value::Quantity(_)))
            .map(|v| v.kind())
            .unwrap_or(ValueKind::Number);
        return Err(ValueError::TypeMismatch {
            expected: "numbers or quantities",
            found: bad,
        });
    }
    let has_quantity = items.iter().any(|v| matches!(v, Value::Quantity(_)));
    let has_number = items.iter().any(|v| matches!(v, Value::Number(_)));
    if has_quantity && has_number {
        return Err(ValueError::DimensionMismatch);
    }
    let mut dimension = Dimension::DIMENSIONLESS;
    if has_quantity {
        for item in &items {
            if let Value::Quantity(q) = item {
                if dimension.is_dimensionless() {
                    dimension = q.dim;
                } else if dimension != q.dim {
                    return Err(ValueError::DimensionMismatch);
                }
            }
        }
        if let Some(Value::Quantity(q)) = items.first()
            && !q.dim.is_dimensionless()
        {
            dimension = q.dim;
        }
    }
    let mut best_re: Option<f64> = None;
    let mut best_im: Option<f64> = None;
    let mut display: Option<String> = None;
    let mut any_imaginary = false;
    for item in &items {
        let (number, item_display) = match item {
            Value::Number(number) => (*number, None),
            Value::Quantity(q) => (q.value, q.display.clone()),
            _ => unreachable!("validated numeric items above"),
        };
        let re = number.re();
        let replace = match best_re {
            None => true,
            Some(current) => {
                if maximum {
                    re > current
                } else {
                    re < current
                }
            }
        };
        if replace {
            best_re = Some(re);
            display = item_display;
        }
        let im = number.im();
        if im != 0.0 {
            any_imaginary = true;
            best_im = Some(match best_im {
                None => im,
                Some(current) => choose(current, im, maximum),
            });
        }
    }
    let real_part = best_re.unwrap_or(0.0);
    let imag_part = if any_imaginary {
        best_im.unwrap_or(0.0)
    } else {
        0.0
    };
    if has_quantity {
        Value::quantity(Number::complex(real_part, imag_part)?, dimension, display)
    } else {
        Number::complex(real_part, imag_part).map(Value::Number)
    }
}

fn choose(a: f64, b: f64, maximum: bool) -> f64 {
    if maximum {
        if b > a { b } else { a }
    } else if b < a {
        b
    } else {
        a
    }
}

fn sentinel_many<'a>(values: impl IntoIterator<Item = &'a Value>) -> Option<Value> {
    let mut undefined = false;
    for value in values {
        match value {
            Value::Error(_) => return Some(value.clone()),
            Value::Undefined => undefined = true,
            _ => {}
        }
    }
    undefined.then_some(Value::Undefined)
}

struct RealEndpoint {
    si: f64,
    dim: Dimension,
    display: Option<String>,
}

fn real_endpoint(value: &Value) -> Result<RealEndpoint, ValueError> {
    match value {
        Value::Number(Number::Real(x)) => Ok(RealEndpoint {
            si: *x,
            dim: Dimension::DIMENSIONLESS,
            display: None,
        }),
        Value::Number(Number::Complex(_)) => Err(ValueError::TypeMismatch {
            expected: "a real number",
            found: ValueKind::Number,
        }),
        Value::Quantity(q) => {
            if q.is_point() {
                return Err(ValueError::InvalidTemperatureOperation);
            }
            let Number::Real(x) = q.value else {
                return Err(ValueError::TypeMismatch {
                    expected: "a real quantity",
                    found: ValueKind::Quantity,
                });
            };
            Ok(RealEndpoint {
                si: x,
                dim: q.dim,
                display: q.display.clone(),
            })
        }
        other => Err(ValueError::TypeMismatch {
            expected: "a number or quantity",
            found: other.kind(),
        }),
    }
}

fn zero_value() -> Value {
    Value::Number(Number::Real(0.0))
}

fn zero_fill_for(reference: Option<&Value>, assigned: &Value) -> Value {
    let source = reference.unwrap_or(assigned);
    if let Value::Quantity(quantity) = source
        && let Ok(zero) = Value::quantity(Number::Real(0.0), quantity.dim, quantity.display.clone())
    {
        return zero;
    }
    zero_value()
}

/// A literal or computed dimensionless `0` stored into a dimensioned array
/// takes the array's dimension, just as Mathcad's zero carries a wildcard
/// dimension. This keeps later sums of the array dimensionally consistent.
fn adopt_array_unit(reference: Option<&Value>, value: Value) -> Value {
    if !matches!(value, Value::Number(Number::Real(x)) if x == 0.0) {
        return value;
    }
    if let Some(Value::Quantity(quantity)) = reference
        && !quantity.is_point()
        && let Ok(zero) = Value::quantity(Number::Real(0.0), quantity.dim, quantity.display.clone())
    {
        return zero;
    }
    value
}

fn array_unit_reference(elements: &[Value]) -> Option<&Value> {
    elements
        .iter()
        .find(|value| matches!(value, Value::Quantity(q) if !q.is_point()))
}

fn array_limit_error() -> ValueError {
    ValueError::InvalidArgument(format!(
        "array exceeds maximum of {MAX_MATRIX_LEN} elements"
    ))
}

fn assignment_index(value: &Value, axis: &'static str) -> Result<i64, ValueError> {
    match value {
        Value::Number(Number::Real(x)) => {
            if !is_integer(*x) {
                return Err(ValueError::TypeMismatch {
                    expected: "an integer index",
                    found: ValueKind::Number,
                });
            }
            if !x.is_finite() || *x < i64::MIN as f64 || *x > i64::MAX as f64 {
                return Err(ValueError::IndexOutOfBounds {
                    axis,
                    index: usize::MAX,
                    len: 0,
                });
            }
            Ok(*x as i64)
        }
        Value::Number(Number::Complex(_)) => Err(ValueError::TypeMismatch {
            expected: "a real number",
            found: ValueKind::Number,
        }),
        Value::Quantity(_) => Err(ValueError::DimensionMismatch),
        other => Err(ValueError::TypeMismatch {
            expected: "a real number",
            found: other.kind(),
        }),
    }
}

fn assignment_offset(
    raw: i64,
    origin: i64,
    axis: &'static str,
    len: usize,
) -> Result<usize, ValueError> {
    let delta = raw as i128 - origin as i128;
    if delta < 0 {
        let encoded = if raw < 0 {
            usize::MAX
        } else {
            usize::try_from(raw).unwrap_or(usize::MAX)
        };
        return Err(ValueError::IndexOutOfBounds {
            axis,
            index: encoded,
            len,
        });
    }
    usize::try_from(delta).map_err(|_| array_limit_error())
}

/// Assign one element of an existing array, growing it with zeros on demand.
///
/// `scalar_elements` states that every current element is a valid scalar and is
/// updated for the new element. Nothing is modified on error.
fn assign_indexed_value(
    target: &mut Value,
    scalar_elements: &mut bool,
    indices: &[Value],
    value: Value,
    origin: i64,
) -> Result<(), ValueError> {
    match target {
        Value::Vector(items) => {
            if indices.len() != 1 {
                return Err(ValueError::InvalidArgument(format!(
                    "vector indexing expects 1 index, got {}",
                    indices.len()
                )));
            }
            let raw = assignment_index(&indices[0], "index")?;
            let offset = assignment_offset(raw, origin, "index", items.len())?;
            let required = offset.checked_add(1).ok_or_else(array_limit_error)?;
            if items.len().max(required) > MAX_MATRIX_LEN {
                return Err(array_limit_error());
            }
            let value = adopt_array_unit(array_unit_reference(items), value);
            *scalar_elements = check_elements(items, offset, &value, *scalar_elements, "vector")?;
            if required > items.len() {
                let fill = zero_fill_for(items.first(), &value);
                items.resize(required, fill);
            }
            items[offset] = value;
            Ok(())
        }
        Value::Matrix(matrix) => {
            let (raw_row, raw_col) = match indices {
                [row, col] => (
                    assignment_index(row, "row")?,
                    assignment_index(col, "column")?,
                ),
                // A matrix of one column or row is a vector as well.
                [index] if matrix.cols == 1 => (assignment_index(index, "index")?, origin),
                [index] if matrix.rows == 1 => (origin, assignment_index(index, "index")?),
                _ => {
                    return Err(ValueError::InvalidArgument(format!(
                        "matrix indexing expects 2 indices, got {}",
                        indices.len()
                    )));
                }
            };
            validate_matrix(matrix)?;
            let row = assignment_offset(raw_row, origin, "row", matrix.rows)?;
            let col = assignment_offset(raw_col, origin, "column", matrix.cols)?;
            let required_rows = row.checked_add(1).ok_or_else(array_limit_error)?;
            let required_cols = col.checked_add(1).ok_or_else(array_limit_error)?;
            let rows = matrix.rows.max(required_rows);
            let cols = matrix.cols.max(required_cols);
            let total = rows
                .checked_mul(cols)
                .filter(|&count| count <= MAX_MATRIX_LEN)
                .ok_or_else(array_limit_error)?;
            let replaced = if row < matrix.rows && col < matrix.cols {
                row * matrix.cols + col
            } else {
                usize::MAX
            };
            let value = adopt_array_unit(array_unit_reference(&matrix.data), value);
            *scalar_elements =
                check_elements(&matrix.data, replaced, &value, *scalar_elements, "matrix")?;
            if total != matrix.data.len() {
                let fill = zero_fill_for(matrix.data.first(), &value);
                let mut data = Vec::with_capacity(total);
                let mut old = std::mem::take(&mut matrix.data).into_iter();
                for _ in 0..matrix.rows {
                    data.extend(old.by_ref().take(matrix.cols));
                    data.resize(data.len() + cols - matrix.cols, fill.clone());
                }
                data.resize(total, fill);
                *matrix = Matrix { rows, cols, data };
            }
            matrix.data[row * cols + col] = value;
            Ok(())
        }
        other => Err(ValueError::TypeMismatch {
            expected: "a vector or matrix",
            found: other.kind(),
        }),
    }
}

/// Check the assigned element and, unless all are known to be scalars, every
/// element that is not being replaced. Returns whether all are scalars.
fn check_elements(
    items: &[Value],
    replaced: usize,
    value: &Value,
    scalars: bool,
    kind: &str,
) -> Result<bool, ValueError> {
    let others_are = |is_valid: fn(&Value) -> bool| {
        scalars
            || items
                .iter()
                .enumerate()
                .all(|(index, item)| index == replaced || is_valid(item))
    };
    if is_scalar_element(value) && others_are(is_scalar_element) {
        return Ok(true);
    }
    if is_array_element(value) && others_are(is_array_element) {
        return Ok(false);
    }
    Err(ValueError::InvalidArgument(format!(
        "{kind} elements must be numbers, quantities, booleans, strings or arrays"
    )))
}

fn create_indexed_value(indices: &[Value], value: Value, origin: i64) -> Result<Value, ValueError> {
    match indices.len() {
        1 => {
            let raw = assignment_index(&indices[0], "index")?;
            let offset = assignment_offset(raw, origin, "index", 0)?;
            let len = offset.checked_add(1).ok_or_else(array_limit_error)?;
            if len > MAX_MATRIX_LEN {
                return Err(array_limit_error());
            }
            let fill = zero_fill_for(None, &value);
            let mut items = vec![fill; len];
            items[offset] = value;
            Value::vector(items)
        }
        2 => {
            let raw_row = assignment_index(&indices[0], "row")?;
            let raw_col = assignment_index(&indices[1], "column")?;
            let row = assignment_offset(raw_row, origin, "row", 0)?;
            let col = assignment_offset(raw_col, origin, "column", 0)?;
            let rows = row.checked_add(1).ok_or_else(array_limit_error)?;
            let cols = col.checked_add(1).ok_or_else(array_limit_error)?;
            let total = rows
                .checked_mul(cols)
                .filter(|&count| count <= MAX_MATRIX_LEN)
                .ok_or_else(array_limit_error)?;
            let fill = zero_fill_for(None, &value);
            let mut data = vec![fill; total];
            data[row * cols + col] = value;
            Value::matrix(rows, cols, data)
        }
        count => Err(ValueError::InvalidArgument(format!(
            "local element assignment expects 1 or 2 indices, got {count}"
        ))),
    }
}

fn checked_index(
    value: &Value,
    axis: &'static str,
    len: usize,
    origin: i64,
) -> Result<usize, ValueError> {
    match value {
        Value::Number(Number::Real(x)) => {
            if !is_integer(*x) {
                return Err(ValueError::TypeMismatch {
                    expected: "an integer index",
                    found: ValueKind::Number,
                });
            }
            if !x.is_finite() || *x < i64::MIN as f64 || *x > i64::MAX as f64 {
                return Err(ValueError::IndexOutOfBounds {
                    axis,
                    index: usize::MAX,
                    len,
                });
            }
            let raw = *x as i64;
            let min = origin as i128;
            let max = origin as i128 + len as i128 - 1;
            if (raw as i128) < min || (raw as i128) > max {
                let encoded = if raw < 0 {
                    usize::MAX
                } else {
                    usize::try_from(raw).unwrap_or(usize::MAX)
                };
                return Err(ValueError::IndexOutOfBounds {
                    axis,
                    index: encoded,
                    len,
                });
            }
            Ok((raw - origin) as usize)
        }
        Value::Number(Number::Complex(_)) => Err(ValueError::TypeMismatch {
            expected: "a real number",
            found: ValueKind::Number,
        }),
        Value::Quantity(_) => Err(ValueError::DimensionMismatch),
        other => Err(ValueError::TypeMismatch {
            expected: "a real number",
            found: other.kind(),
        }),
    }
}

fn builtin_rows(args: &[Value]) -> Result<Value, ValueError> {
    let value = one_arg("rows", args)?;
    let rows = match value {
        Value::Vector(items) => items.len(),
        Value::Matrix(matrix) => {
            validate_matrix(matrix)?;
            matrix.rows
        }
        // Reference `dimensions_of_a_matrix`: non-array values return zero.
        _ => 0,
    };
    Number::real(rows as f64).map(Value::Number)
}

fn builtin_cols(args: &[Value]) -> Result<Value, ValueError> {
    let value = one_arg("cols", args)?;
    let cols = match value {
        Value::Vector(_) => 1,
        Value::Matrix(matrix) => {
            validate_matrix(matrix)?;
            matrix.cols
        }
        _ => 0,
    };
    Number::real(cols as f64).map(Value::Number)
}

fn builtin_length(args: &[Value]) -> Result<Value, ValueError> {
    let value = one_arg("length", args)?;
    let len = match value {
        Value::Vector(items) => items.len(),
        Value::Range(range) => range.len(),
        other => {
            return Err(ValueError::TypeMismatch {
                expected: "a vector or range",
                found: other.kind(),
            });
        }
    };
    Number::real(len as f64).map(Value::Number)
}

fn builtin_transpose(args: &[Value]) -> Result<Value, ValueError> {
    let value = one_arg("transpose", args)?;
    match value {
        // Prime treats a vector as a single column, so its transpose is a
        // one-row matrix and transposing that row restores the vector.
        Value::Vector(items) if !items.is_empty() => {
            Matrix::new(1, items.len(), items.clone()).map(Value::Matrix)
        }
        Value::Matrix(matrix) if matrix.rows == 1 => Value::vector(matrix.data.clone()),
        Value::Matrix(matrix) => matrix_transpose(matrix).map(Value::Matrix),
        other => Err(ValueError::TypeMismatch {
            expected: "a vector or matrix",
            found: other.kind(),
        }),
    }
}

fn vector_arg(value: &Value) -> Result<&[Value], ValueError> {
    match value {
        Value::Vector(items) => Ok(items),
        other => Err(ValueError::TypeMismatch {
            expected: "a vector",
            found: other.kind(),
        }),
    }
}

fn builtin_dot(args: &[Value]) -> Result<Value, ValueError> {
    if args.len() != 2 {
        return Err(wrong_arity("dot", "2", args.len()));
    }
    let lhs = vector_arg(&args[0])?;
    let rhs = vector_arg(&args[1])?;
    vector_dot(lhs, rhs)
}

fn builtin_cross(args: &[Value]) -> Result<Value, ValueError> {
    if args.len() != 2 {
        return Err(wrong_arity("cross", "2", args.len()));
    }
    let lhs = vector_arg(&args[0])?;
    let rhs = vector_arg(&args[1])?;
    if lhs.len() != 3 || rhs.len() != 3 {
        return Err(ValueError::InvalidArgument(
            "cross product requires two 3-dimensional vectors".into(),
        ));
    }
    let c0 = cross_component(&lhs[1], &rhs[2], &lhs[2], &rhs[1])?;
    let c1 = cross_component(&lhs[2], &rhs[0], &lhs[0], &rhs[2])?;
    let c2 = cross_component(&lhs[0], &rhs[1], &lhs[1], &rhs[0])?;
    Value::vector(vec![c0, c1, c2])
}

fn cross_component(a: &Value, b: &Value, c: &Value, d: &Value) -> Result<Value, ValueError> {
    let first = a.checked_mul(b)?;
    let second = c.checked_mul(d)?;
    first.checked_sub(&second)
}

fn builtin_values(args: &[Value]) -> Result<Value, ValueError> {
    let value = one_arg("values", args)?;
    match value {
        Value::Range(range) => materialise_range(range),
        other => Err(ValueError::TypeMismatch {
            expected: "a range",
            found: other.kind(),
        }),
    }
}

fn materialise_range(range: &RangeValue) -> Result<Value, ValueError> {
    let len = range.len();
    if len > MAX_RANGE_LEN {
        return Err(ValueError::RangeTooLong {
            limit: MAX_RANGE_LEN,
        });
    }
    let mut data = Vec::with_capacity(len);
    for index in 0..len {
        data.push(range.element(index)?);
    }
    Value::vector(data)
}

fn builtin_sum_product(name: &str, args: &[Value], product: bool) -> Result<Value, ValueError> {
    let value = one_arg(name, args)?;
    match value {
        Value::Vector(items) => {
            for item in items {
                if !matches!(
                    item,
                    Value::Number(_) | Value::Quantity(_) | Value::Bool(_) | Value::Undefined
                ) {
                    return Err(ValueError::TypeMismatch {
                        expected: "a number or quantity",
                        found: item.kind(),
                    });
                }
            }
            fold_numeric(items.iter(), product)
        }
        Value::Range(range) => fold_range(range, product),
        other => Err(ValueError::TypeMismatch {
            expected: "a range or vector",
            found: other.kind(),
        }),
    }
}

fn numeric_value(value: &Value) -> Value {
    match value {
        Value::Bool(flag) => Value::Number(Number::Real(f64::from(u8::from(*flag)))),
        other => other.clone(),
    }
}

fn fold_numeric<'a>(
    mut iter: impl Iterator<Item = &'a Value>,
    product: bool,
) -> Result<Value, ValueError> {
    match iter.next() {
        None => {
            let identity = if product { 1.0 } else { 0.0 };
            Number::real(identity).map(Value::Number)
        }
        Some(first) => {
            let mut acc = numeric_value(first);
            for item in iter {
                let item = numeric_value(item);
                acc = if product {
                    acc.checked_mul(&item)?
                } else {
                    acc.checked_add(&item)?
                };
            }
            Ok(acc)
        }
    }
}

fn fold_range(range: &RangeValue, product: bool) -> Result<Value, ValueError> {
    let len = range.len();
    if len > MAX_RANGE_LEN {
        return Err(ValueError::RangeTooLong {
            limit: MAX_RANGE_LEN,
        });
    }
    if len == 0 {
        let identity = if product { 1.0 } else { 0.0 };
        return Number::real(identity).map(Value::Number);
    }
    let mut acc = range.element(0)?;
    for index in 1..len {
        let element = range.element(index)?;
        acc = if product {
            acc.checked_mul(&element)?
        } else {
            acc.checked_add(&element)?
        };
    }
    Ok(acc)
}

fn io_string_arg<'a>(name: &str, value: &'a Value) -> Result<&'a str, ValueError> {
    match value {
        Value::String(text) => Ok(text.as_str()),
        other => Err(ValueError::TypeMismatch {
            expected: "a file path string",
            found: other.kind(),
        }),
    }
    .map_err(|error| match error {
        ValueError::TypeMismatch { found, .. } => {
            ValueError::InvalidArgument(format!("{name} expects a string argument, found {found}"))
        }
        other => other,
    })
}

fn io_bool_arg(name: &str, value: &Value) -> Result<bool, ValueError> {
    match value {
        Value::Bool(flag) => Ok(*flag),
        Value::Number(Number::Real(x)) if *x == 0.0 => Ok(false),
        Value::Number(Number::Real(x)) if *x == 1.0 => Ok(true),
        _ => Err(ValueError::InvalidArgument(format!(
            "{name} expects a boolean (true/false or 1/0) option"
        ))),
    }
}

fn value_to_io_cell(value: &Value, name: &str) -> Result<IoCellValue, ValueError> {
    match value {
        Value::Number(Number::Real(x)) => {
            if x.is_finite() {
                Ok(IoCellValue::Number(if *x == 0.0 { 0.0 } else { *x }))
            } else {
                Err(ValueError::NonFiniteResult)
            }
        }
        Value::Number(Number::Complex(_)) => Err(ValueError::InvalidArgument(format!(
            "{name} cannot write complex matrix elements to numeric files"
        ))),
        Value::Quantity(quantity) => match quantity.value {
            Number::Real(x) if x.is_finite() => {
                Ok(IoCellValue::Number(if x == 0.0 { 0.0 } else { x }))
            }
            Number::Real(_) => Err(ValueError::NonFiniteResult),
            Number::Complex(_) => Err(ValueError::InvalidArgument(format!(
                "{name} cannot write complex quantities to data files"
            ))),
        },
        Value::Bool(flag) => Ok(IoCellValue::Bool(*flag)),
        Value::String(text) => Ok(IoCellValue::Text(text.clone())),
        Value::Undefined => Ok(IoCellValue::Empty),
        Value::Error(error) => Err((**error).clone()),
        other => Err(ValueError::InvalidArgument(format!(
            "{name} cannot write {} values",
            other.kind()
        ))),
    }
}

pub(crate) fn value_to_io_matrix(value: &Value, name: &str) -> Result<IoMatrix, ValueError> {
    let rows: Vec<Vec<IoCellValue>> = match value {
        Value::Matrix(matrix) => {
            if matrix.rows == 0 || matrix.cols == 0 {
                Vec::new()
            } else if matrix.data.len() != matrix.rows.saturating_mul(matrix.cols) {
                return Err(ValueError::InvalidArgument(format!(
                    "{name}: matrix data length does not match its shape"
                )));
            } else {
                let mut rows = Vec::with_capacity(matrix.rows);
                for row in 0..matrix.rows {
                    let mut cells = Vec::with_capacity(matrix.cols);
                    for col in 0..matrix.cols {
                        let index = row * matrix.cols + col;
                        cells.push(value_to_io_cell(&matrix.data[index], name)?);
                    }
                    rows.push(cells);
                }
                rows
            }
        }
        Value::Vector(items) => items
            .iter()
            .map(|item| Ok(vec![value_to_io_cell(item, name)?]))
            .collect::<Result<Vec<_>, ValueError>>()?,
        Value::Error(error) => return Err((**error).clone()),
        Value::Undefined => Vec::new(),
        scalar => vec![vec![value_to_io_cell(scalar, name)?]],
    };
    IoMatrix::from_rows(rows)
        .map_err(|error| ValueError::InvalidArgument(format!("{name} failed: {error}")))
}

pub(crate) fn io_matrix_to_value(matrix: &IoMatrix) -> Result<Value, ValueError> {
    io_matrix_filled(matrix, &Value::Number(Number::Real(0.0)))
}

/// The rows with something in them: all, or only those before the first blank
/// one.
fn without_blank_rows(matrix: &IoMatrix, stop: bool) -> Result<IoMatrix, mathcrab_io::IoError> {
    let blank = |row: &usize| {
        (0..matrix.cols()).all(|col| matrix.get(*row, col).is_none_or(IoCellValue::is_empty))
    };
    let rows: Vec<usize> = if stop {
        (0..matrix.rows()).take_while(|row| !blank(row)).collect()
    } else {
        (0..matrix.rows()).filter(|row| !blank(row)).collect()
    };
    let mut kept = IoMatrix::new(rows.len(), matrix.cols())?;
    for (to, from) in rows.into_iter().enumerate() {
        for col in 0..matrix.cols() {
            if let Some(cell) = matrix.get(from, col) {
                kept.set(to, col, cell.clone())?;
            }
        }
    }
    Ok(kept)
}

/// The cells as a value, with `empty` in place of empty ones.
fn io_matrix_filled(matrix: &IoMatrix, empty: &Value) -> Result<Value, ValueError> {
    if matrix.rows() == 0 || matrix.cols() == 0 {
        return Value::vector(Vec::new());
    }
    let mut data = Vec::with_capacity(matrix.rows().saturating_mul(matrix.cols()));
    for row in 0..matrix.rows() {
        for col in 0..matrix.cols() {
            let cell = match matrix.get(row, col) {
                Some(IoCellValue::Empty) | None => empty.clone(),
                Some(IoCellValue::Number(x)) => Number::real(*x).map(Value::Number)?,
                Some(IoCellValue::Text(text)) => Value::String(text.clone()),
                Some(IoCellValue::Bool(flag)) => Value::Bool(*flag),
            };
            data.push(cell);
        }
    }
    Value::matrix(matrix.rows(), matrix.cols(), data)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ast::BinOp;

    fn define(env: &mut Environment, name: &str, expr: Expr) -> Value {
        env.exec(&Statement::Define {
            name: name.to_string(),
            expr,
        })
        .unwrap()
    }

    #[test]
    fn define_then_use_legacy_adapter() {
        let mut env = Environment::new();
        define(&mut env, "x", Expr::Number(3.0));
        let r = env
            .eval_quantity(&Expr::Binary {
                op: BinOp::Pow,
                lhs: Box::new(Expr::Ident("x".into())),
                rhs: Box::new(Expr::Number(2.0)),
            })
            .unwrap();
        assert_eq!(r.value, 9.0);
    }

    #[test]
    fn adding_length_to_time_fails() {
        let env = Environment::new();
        let e = Expr::Binary {
            op: BinOp::Add,
            lhs: Box::new(Expr::Ident("m".into())),
            rhs: Box::new(Expr::Ident("s".into())),
        };
        assert_eq!(env.eval(&e), Err(ValueError::DimensionMismatch));
    }

    #[test]
    fn complex_constants_and_builtins() {
        let env = Environment::new();
        let z = Expr::Binary {
            op: BinOp::Add,
            lhs: Box::new(Expr::Number(3.0)),
            rhs: Box::new(Expr::Binary {
                op: BinOp::Mul,
                lhs: Box::new(Expr::Number(4.0)),
                rhs: Box::new(Expr::Ident("i".into())),
            }),
        };
        let value = env.eval(&z).unwrap();
        assert_eq!(value, Value::Number(Number::complex(3.0, 4.0).unwrap()));
        let abs = env
            .eval(&Expr::Call {
                name: "abs".into(),
                args: vec![z.clone()],
            })
            .unwrap();
        assert_eq!(abs, Value::Number(Number::Real(5.0)));
        let conj = env
            .eval(&Expr::Call {
                name: "conj".into(),
                args: vec![z],
            })
            .unwrap();
        assert_eq!(conj, Value::Number(Number::complex(3.0, -4.0).unwrap()));
    }

    fn temp_io_dir(label: &str) -> std::path::PathBuf {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "mathcrab-core-eval-io-{}-{label}-{id}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn matrix_expr(rows: usize, cols: usize, data: &[f64]) -> Expr {
        Expr::Matrix {
            rows,
            cols,
            data: data.iter().copied().map(Expr::Number).collect(),
        }
    }

    #[test]
    fn io_builtins_round_trip_csv_and_sandbox_paths() {
        let dir = temp_io_dir("csv");
        let env = Environment::new().with_io_policy(IoPolicy::new(&dir));

        // WRITECSV returns the written matrix; READCSV reads it back exactly.
        let write = Expr::Call {
            name: "WRITECSV".into(),
            args: vec![
                Expr::String("out.csv".into()),
                matrix_expr(2, 2, &[1.5, 2.0, 3.0, 4.5]),
            ],
        };
        let written = env.eval(&write).unwrap();
        let Value::Matrix(matrix) = &written else {
            panic!("expected matrix result from WRITECSV");
        };
        assert_eq!((matrix.rows, matrix.cols), (2, 2));
        assert_eq!(matrix.data[0], Value::Number(Number::Real(1.5)));

        let read = Expr::Call {
            name: "READCSV".into(),
            args: vec![Expr::String("out.csv".into())],
        };
        let loaded = env.eval(&read).unwrap();
        let Value::Matrix(matrix) = &loaded else {
            panic!("expected matrix result from READCSV");
        };
        assert_eq!((matrix.rows, matrix.cols), (2, 2));
        let values: Vec<f64> = matrix
            .data
            .iter()
            .map(|value| match value {
                Value::Number(Number::Real(x)) => *x,
                other => panic!("unexpected matrix cell {other:?}"),
            })
            .collect();
        assert_eq!(values, vec![1.5, 2.0, 3.0, 4.5]);

        // Delimiter + skip_header options.
        std::fs::write(dir.join("semi.csv"), b"a;b\n5;6\n7;8\n").unwrap();
        let semi = Expr::Call {
            name: "READCSV".into(),
            args: vec![
                Expr::String("semi.csv".into()),
                Expr::String(";".into()),
                Expr::Bool(true),
            ],
        };
        let loaded = env.eval(&semi).unwrap();
        let Value::Matrix(matrix) = &loaded else {
            panic!("expected matrix");
        };
        assert_eq!((matrix.rows, matrix.cols), (2, 2));
        assert_eq!(matrix.data[3], Value::Number(Number::Real(8.0)));

        // Text round-trip and Excel round-trip via the sandboxed policy.
        let write_text = Expr::Call {
            name: "WRITETEXT".into(),
            args: vec![
                Expr::String("note.txt".into()),
                Expr::String("hello Ω".into()),
            ],
        };
        assert_eq!(
            env.eval(&write_text).unwrap(),
            Value::String("hello Ω".into())
        );
        let read_text = Expr::Call {
            name: "READTEXT".into(),
            args: vec![Expr::String("note.txt".into())],
        };
        assert_eq!(
            env.eval(&read_text).unwrap(),
            Value::String("hello Ω".into())
        );

        let write_xlsx = Expr::Call {
            name: "WRITEEXCEL".into(),
            args: vec![
                Expr::String("book.xlsx".into()),
                matrix_expr(1, 2, &[10.0, 20.0]),
                Expr::String("Data".into()),
            ],
        };
        env.eval(&write_xlsx).unwrap();
        let read_xlsx = Expr::Call {
            name: "READEXCEL".into(),
            args: vec![
                Expr::String("book.xlsx".into()),
                Expr::String("Data".into()),
            ],
        };
        let loaded = env.eval(&read_xlsx).unwrap();
        let Value::Matrix(matrix) = &loaded else {
            panic!("expected matrix from READEXCEL");
        };
        assert_eq!((matrix.rows, matrix.cols), (1, 2));
        assert_eq!(matrix.data[1], Value::Number(Number::Real(20.0)));

        // Traversal and absolute paths are rejected by the sandbox.
        for bad_path in ["../escape.csv", "/etc/passwd"] {
            let bad = Expr::Call {
                name: "READCSV".into(),
                args: vec![Expr::String(bad_path.into())],
            };
            assert!(
                matches!(env.eval(&bad), Err(ValueError::InvalidArgument(_))),
                "expected sandbox rejection for {bad_path}"
            );
        }

        // PRN write/append/read round-trip.
        let prn_write = Expr::Call {
            name: "WRITEPRN".into(),
            args: vec![
                Expr::String("out.prn".into()),
                matrix_expr(1, 2, &[1.0, 2.0]),
            ],
        };
        assert!(env.eval(&prn_write).is_ok());
        let prn_append = Expr::Call {
            name: "APPENDPRN".into(),
            args: vec![
                Expr::String("out.prn".into()),
                matrix_expr(1, 2, &[3.0, 4.0]),
            ],
        };
        assert!(env.eval(&prn_append).is_ok());
        let prn_read = Expr::Call {
            name: "READPRN".into(),
            args: vec![Expr::String("out.prn".into())],
        };
        let Value::Matrix(prn) = env.eval(&prn_read).unwrap() else {
            panic!("expected matrix from READPRN");
        };
        assert_eq!((prn.rows, prn.cols), (2, 2));
        assert_eq!(prn.data[3], Value::Number(Number::Real(4.0)));

        // Small grayscale BMP reads as a 0..=255 matrix via READ_IMAGE.
        let image_policy = IoPolicy::new(&dir);
        let gray = mathcrab_io::GrayImage::new(2, 2, vec![10, 20, 30, 40]).unwrap();
        mathcrab_io::write_gray(&image_policy, "dot.bmp", &gray).unwrap();
        let read_image = Expr::Call {
            name: "READ_IMAGE".into(),
            args: vec![Expr::String("dot.bmp".into())],
        };
        let Value::Matrix(image_matrix) = env.eval(&read_image).unwrap() else {
            panic!("expected matrix from READ_IMAGE");
        };
        assert_eq!((image_matrix.rows, image_matrix.cols), (2, 2));
        assert_eq!(image_matrix.data[0], Value::Number(Number::Real(10.0)));

        // Without an IoPolicy, file access fails cleanly.
        let unconfigured = Environment::new();
        assert!(matches!(
            unconfigured.eval(&read),
            Err(ValueError::InvalidArgument(_))
        ));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn affine_temperature_rules() {
        let env = Environment::new();
        let c20 = Expr::AffineQuantity {
            value: 20.0,
            unit: "°C".into(),
        };
        let value = env.eval(&c20).unwrap();
        let Value::Quantity(q) = &value else {
            panic!("expected quantity");
        };
        assert!((q.value.re() - 293.15).abs() < 1e-12);
        assert_eq!(q.display.as_deref(), Some("°C"));

        let add_interval = Expr::Binary {
            op: BinOp::Add,
            lhs: Box::new(c20.clone()),
            rhs: Box::new(Expr::Binary {
                op: BinOp::Mul,
                lhs: Box::new(Expr::Number(5.0)),
                rhs: Box::new(Expr::Ident("K".into())),
            }),
        };
        let added = env.eval(&add_interval).unwrap();
        let Value::Quantity(added_q) = &added else {
            panic!("expected quantity");
        };
        assert!(added_q.is_point());
        assert!((added_q.value.re() - 298.15).abs() < 1e-12);

        let point_times_number = Expr::Binary {
            op: BinOp::Mul,
            lhs: Box::new(c20.clone()),
            rhs: Box::new(Expr::Number(2.0)),
        };
        assert_eq!(
            env.eval(&point_times_number),
            Err(ValueError::InvalidTemperatureOperation)
        );

        let diff = Expr::Binary {
            op: BinOp::Sub,
            lhs: Box::new(c20),
            rhs: Box::new(Expr::AffineQuantity {
                value: 10.0,
                unit: "°C".into(),
            }),
        };
        let delta = env.eval(&diff).unwrap();
        let Value::Quantity(q) = delta else {
            panic!("expected quantity");
        };
        assert!((q.value.re() - 10.0).abs() < 1e-12);
        assert_eq!(q.display, None);
    }
}
