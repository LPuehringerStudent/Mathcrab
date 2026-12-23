//! Real expressions and loops with every name resolved ahead of time.
//!
//! Loops, sums, integrands and derivative functions evaluate one expression
//! many times while only a few names change. Compiling the expression once
//! turns those names into register numbers and everything else into constants,
//! so an evaluation is plain arithmetic.
//!
//! The rules match [`super::quick`]: only finite real numbers are handled and
//! every other outcome, including each error, is `None`. The caller then
//! repeats the work with the full evaluator, which stays the only place that
//! defines diagnostics. A loop iteration that cannot be completed is rolled
//! back first, so the retry starts from the state before that iteration.

use crate::ast::{BinOp, CompareOp, Expr, LogicalOp};
use crate::linalg::MAX_MATRIX_LEN;
use crate::numeric::{Number, checked_rem};
use crate::ops::compare_reals;
use crate::program::{ConditionalBranch, ConditionalBranchKind, ProgramStep};
use crate::value::{FunctionValue, MAX_CALL_DEPTH, Value};

use super::quick::{array_position, finite, real_binary, real_number};
use super::{
    Binding, CallFrame, Environment, EvalContext, LocalBinding, Operand, ProgramBudget,
    ProgramScope, UnaryBuiltin, captured_value, check_call, fast_real_builtin, fast_unary_builtin,
    lookup_binding, same_name,
};
use crate::error::ValueError;
use std::cell::Cell;
use std::sync::Arc;

/// What a name means inside the compiled region.
pub(super) enum Name<'k> {
    /// Real number held in a register.
    Register(usize),
    /// Array that can change while the compiled code runs.
    Array(usize),
    /// Value that cannot change while the compiled code runs.
    Fixed(&'k Value),
    /// Bound to something compiled code does not handle.
    Unsupported,
    /// The function being compiled.
    Itself,
    /// Not bound by the region or its surroundings: a setting, constant or
    /// unit.
    Free,
}

/// Array operand of an element access.
pub(super) enum Array<'k> {
    Slot(usize),
    Fixed(&'k Value),
}

/// Most parameters a compiled call can take.
const MAX_PARAMS: usize = 4;
/// Deepest nesting of helper functions compiled into their callers.
const MAX_INLINE_DEPTH: usize = 4;

/// Changing state that compiled code reads besides its registers.
pub(super) trait State {
    /// Element of the variable vector in `slot`.
    fn element(&self, _slot: usize, _position: usize) -> Option<f64> {
        None
    }

    /// Cell of the variable matrix in `slot`.
    fn cell(&self, _slot: usize, _row: usize, _col: usize) -> Option<f64> {
        None
    }

    /// Call the function whose body is running.
    fn recurse(&self, _args: &[f64; MAX_PARAMS]) -> Option<f64> {
        None
    }

    /// Account for one program step.
    fn consume(&self) -> Option<()> {
        None
    }
}

/// Code that only depends on its registers.
struct Stateless;

impl State for Stateless {}

/// Body of a self-recursive function together with the current call depth.
struct Recursion<'a, 'k> {
    body: &'a Real<'k>,
    depth: Cell<usize>,
    /// Program steps left in the budget.
    steps: Cell<usize>,
}

impl State for Recursion<'_, '_> {
    fn recurse(&self, args: &[f64; MAX_PARAMS]) -> Option<f64> {
        let depth = self.depth.get();
        if depth >= MAX_CALL_DEPTH {
            return None;
        }
        self.depth.set(depth + 1);
        let result = self.body.eval(args, self);
        self.depth.set(depth);
        result
    }

    fn consume(&self) -> Option<()> {
        self.steps.set(self.steps.get().checked_sub(1)?);
        Some(())
    }
}

/// A state vector of plain real numbers; it is the only variable array.
impl State for [f64] {
    fn element(&self, _: usize, position: usize) -> Option<f64> {
        self.get(position).map(|state| state + 0.0)
    }
}

impl State for ProgramScope<'_> {
    fn element(&self, slot: usize, position: usize) -> Option<f64> {
        real_element(&self.vars[slot].value, position)
    }

    fn cell(&self, slot: usize, row: usize, col: usize) -> Option<f64> {
        real_cell(&self.vars[slot].value, row, col)
    }
}

fn real_value(value: &Value) -> Option<f64> {
    match value {
        Value::Number(number) => real_number(*number),
        _ => None,
    }
}

fn real_element(array: &Value, position: usize) -> Option<f64> {
    match array {
        Value::Vector(items) => real_value(items.get(position)?),
        _ => None,
    }
}

/// Storage offset of a matrix cell, checked against its shape.
fn cell_offset(array: &Value, row: usize, col: usize) -> Option<usize> {
    match array {
        Value::Matrix(matrix)
            if row < matrix.rows
                && col < matrix.cols
                && matrix.data.len() == matrix.rows.saturating_mul(matrix.cols) =>
        {
            Some(row * matrix.cols + col)
        }
        _ => None,
    }
}

fn real_cell(array: &Value, row: usize, col: usize) -> Option<f64> {
    let offset = cell_offset(array, row, col)?;
    match array {
        Value::Matrix(matrix) => real_value(matrix.data.get(offset)?),
        _ => None,
    }
}

/// Real-valued expression.
pub(super) enum Real<'k> {
    Constant(f64),
    Register(usize),
    Negate(Box<Real<'k>>),
    Binary(BinOp, Box<(Real<'k>, Real<'k>)>),
    Remainder(Box<(Real<'k>, Real<'k>)>),
    Elementary(UnaryBuiltin, Box<Real<'k>>),
    Special(fn(f64) -> Result<f64, ValueError>, Box<Real<'k>>),
    Element(Array<'k>, i64, Box<Real<'k>>),
    Cell(Array<'k>, i64, Box<(Real<'k>, Real<'k>)>),
    Select(Box<(Condition<'k>, Real<'k>, Real<'k>)>),
    /// Body of a helper function with its arguments.
    Invoke(Box<Real<'k>>, Vec<Real<'k>>),
    /// Call of the function being compiled.
    Recurse(Vec<Real<'k>>),
    /// Program block without local variables, inside a recursive function.
    Block(Vec<BlockStep<'k>>),
}

pub(super) enum BlockStep<'k> {
    If(Vec<Arm<'k, BlockStep<'k>>>, Vec<BlockStep<'k>>),
    Return(Real<'k>),
    Yield(Real<'k>),
}

/// Condition over real operands.
pub(super) enum Condition<'k> {
    Constant(bool),
    Compare(CompareOp, Real<'k>, Real<'k>),
    Logical(LogicalOp, Box<(Condition<'k>, Condition<'k>)>),
    Not(Box<Condition<'k>>),
}

impl Real<'_> {
    /// Evaluate, reading leaves in place of a call. Unoptimised builds keep
    /// it a call, since every inlined copy enlarges the recursive frames.
    #[cfg_attr(not(debug_assertions), inline(always))]
    pub(super) fn eval<S: State + ?Sized>(&self, registers: &[f64], state: &S) -> Option<f64> {
        match self {
            Self::Constant(x) => Some(*x),
            Self::Register(index) => registers.get(*index).copied(),
            _ => self.eval_node(registers, state),
        }
    }

    fn eval_node<S: State + ?Sized>(&self, registers: &[f64], state: &S) -> Option<f64> {
        match self {
            Self::Constant(x) => Some(*x),
            Self::Register(index) => registers.get(*index).copied(),
            Self::Negate(inner) => inner.eval(registers, state).map(|x| 0.0 - x),
            Self::Binary(op, operands) => {
                let a = operands.0.eval(registers, state)?;
                let b = operands.1.eval(registers, state)?;
                real_binary(*op, a, b)
            }
            Self::Invoke(..) | Self::Recurse(_) => self.eval_call(registers, state),
            Self::Block(steps) => {
                let result = run_block(steps, registers, state)?;
                Some(result.value.unwrap_or(0.0))
            }
            Self::Select(parts) => {
                let chosen = if parts.0.eval(registers, state)? {
                    &parts.1
                } else {
                    &parts.2
                };
                chosen.eval(registers, state)
            }
            _ => self.eval_kernel(registers, state),
        }
    }

    fn eval_call<S: State + ?Sized>(&self, registers: &[f64], state: &S) -> Option<f64> {
        match self {
            Self::Invoke(body, args) => body.eval(&eval_args(args, registers, state)?, &Stateless),
            Self::Recurse(args) => state.recurse(&eval_args(args, registers, state)?),
            _ => None,
        }
    }

    /// Array accesses and functions that do not call back into the compiled
    /// code. They are apart from [`Real::eval_node`] to keep its frame small.
    fn eval_kernel<S: State + ?Sized>(&self, registers: &[f64], state: &S) -> Option<f64> {
        match self {
            Self::Remainder(operands) => {
                let a = operands.0.eval(registers, state)?;
                let b = operands.1.eval(registers, state)?;
                checked_rem(a, b).ok().and_then(finite)
            }
            Self::Elementary(function, argument) => {
                let x = argument.eval(registers, state)?;
                function(Number::Real(x)).ok().and_then(real_number)
            }
            Self::Special(function, argument) => {
                let x = argument.eval(registers, state)?;
                function(x).ok().and_then(finite)
            }
            Self::Element(array, origin, index) => {
                let position = array_position(index.eval(registers, state)?, *origin)?;
                match array {
                    Array::Slot(slot) => state.element(*slot, position),
                    Array::Fixed(value) => real_element(value, position),
                }
            }
            Self::Cell(array, origin, indices) => {
                let row = array_position(indices.0.eval(registers, state)?, *origin)?;
                let col = array_position(indices.1.eval(registers, state)?, *origin)?;
                match array {
                    Array::Slot(slot) => state.cell(*slot, row, col),
                    Array::Fixed(value) => real_cell(value, row, col),
                }
            }
            _ => None,
        }
    }
}

/// Outcome of a list of block steps.
struct BlockResult {
    returned: bool,
    value: Option<f64>,
}

fn run_block<S: State + ?Sized>(
    steps: &[BlockStep<'_>],
    registers: &[f64],
    state: &S,
) -> Option<BlockResult> {
    let mut value = None;
    for step in steps {
        state.consume()?;
        match step {
            BlockStep::Return(result) => {
                let value = Some(result.eval(registers, state)?);
                return Some(BlockResult {
                    returned: true,
                    value,
                });
            }
            BlockStep::Yield(result) => value = Some(result.eval(registers, state)?),
            BlockStep::If(arms, otherwise) => {
                let mut matched = false;
                for arm in arms {
                    if matched && arm.only_if_unmatched {
                        continue;
                    }
                    if arm.condition.eval(registers, state)? {
                        matched = true;
                        let result = run_block(&arm.body, registers, state)?;
                        if result.returned {
                            return Some(result);
                        }
                        value = result.value.or(value);
                    }
                }
                if !matched {
                    let result = run_block(otherwise, registers, state)?;
                    if result.returned {
                        return Some(result);
                    }
                    value = result.value.or(value);
                }
            }
        }
    }
    Some(BlockResult {
        returned: false,
        value,
    })
}

fn eval_args<S: State + ?Sized>(
    args: &[Real<'_>],
    registers: &[f64],
    state: &S,
) -> Option<[f64; MAX_PARAMS]> {
    let mut values = [0.0; MAX_PARAMS];
    for (value, arg) in values.iter_mut().zip(args) {
        *value = arg.eval(registers, state)?;
    }
    Some(values)
}

impl Condition<'_> {
    fn eval<S: State + ?Sized>(&self, registers: &[f64], state: &S) -> Option<bool> {
        match self {
            Self::Constant(flag) => Some(*flag),
            Self::Compare(op, lhs, rhs) => {
                let a = lhs.eval(registers, state)?;
                let b = rhs.eval(registers, state)?;
                Some(compare_reals(*op, a, b))
            }
            Self::Logical(op, operands) => match (op, operands.0.eval(registers, state)?) {
                (LogicalOp::And, false) => Some(false),
                (LogicalOp::Or, true) => Some(true),
                _ => operands.1.eval(registers, state),
            },
            Self::Not(inner) => inner.eval(registers, state).map(|flag| !flag),
        }
    }
}

/// Compiles expressions under one interpretation of names.
struct Compiler<'c, 'k> {
    env: &'c Environment,
    ctx: &'c EvalContext<'c>,
    names: &'c dyn Fn(&str) -> Name<'k>,
    /// Parameter count of the function being compiled, if any.
    arity: usize,
    mode: Mode,
}

/// What a compiled expression may contain beyond arithmetic.
#[derive(Clone, Copy)]
enum Mode {
    /// Calls of helper functions, nested up to this many levels.
    Inline(usize),
    /// Calls of the function itself and local-free program blocks.
    Recursive,
}

impl<'k> Compiler<'_, 'k> {
    fn real(&self, expr: &Expr) -> Option<Real<'k>> {
        Some(match expr {
            Expr::Number(x) => Real::Constant(finite(*x)?),
            Expr::Ident(name) => match (self.names)(name) {
                Name::Register(index) => Real::Register(index),
                Name::Fixed(value) => Real::Constant(real_value(value)?),
                Name::Free => match self.env.lookup_operand(name, self.ctx).ok()? {
                    Operand::Real(x) => Real::Constant(x),
                    _ => return None,
                },
                Name::Array(_) | Name::Itself | Name::Unsupported => return None,
            },
            Expr::Binary { op, lhs, rhs } => {
                let (a, b) = (self.real(lhs)?, self.real(rhs)?);
                match (&a, &b) {
                    (Real::Constant(x), Real::Constant(y)) => {
                        Real::Constant(real_binary(*op, *x, *y)?)
                    }
                    _ => Real::Binary(*op, Box::new((a, b))),
                }
            }
            Expr::Neg(inner) => match self.real(inner)? {
                Real::Constant(x) => Real::Constant(0.0 - x),
                inner => Real::Negate(Box::new(inner)),
            },
            Expr::Index { target, indices } => self.element(target, indices)?,
            Expr::Call { name, args } => self.call(name, args)?,
            Expr::Program(steps) if matches!(self.mode, Mode::Recursive) => {
                Real::Block(self.block(steps)?)
            }
            _ => return None,
        })
    }

    fn array(&self, name: &str) -> Option<Array<'k>> {
        match (self.names)(name) {
            Name::Array(slot) => Some(Array::Slot(slot)),
            Name::Fixed(value @ (Value::Vector(_) | Value::Matrix(_))) => Some(Array::Fixed(value)),
            _ => None,
        }
    }

    fn element(&self, target: &Expr, indices: &[Expr]) -> Option<Real<'k>> {
        let Expr::Ident(name) = target else {
            return None;
        };
        let array = self.array(name)?;
        let origin = self.env.origin;
        match indices {
            [index] => Some(Real::Element(array, origin, Box::new(self.real(index)?))),
            [row, col] => {
                let indices = Box::new((self.real(row)?, self.real(col)?));
                Some(Real::Cell(array, origin, indices))
            }
            _ => None,
        }
    }

    fn call(&self, name: &str, args: &[Expr]) -> Option<Real<'k>> {
        if let ("if", [condition, then, otherwise]) = (name, args) {
            let parts = (
                self.condition(condition)?,
                self.real(then)?,
                self.real(otherwise)?,
            );
            return Some(Real::Select(Box::new(parts)));
        }
        match (self.names)(name) {
            Name::Free => {}
            Name::Fixed(Value::Function(function)) => return self.invoke(name, function, args),
            Name::Itself if matches!(self.mode, Mode::Recursive) => {
                return (args.len() == self.arity)
                    .then(|| self.args(args))
                    .flatten()
                    .map(Real::Recurse);
            }
            _ => return None,
        }
        match args {
            [arg] => {
                if let Some(function) = fast_unary_builtin(name) {
                    return Some(Real::Elementary(function, Box::new(self.real(arg)?)));
                }
                let function = fast_real_builtin(name)?;
                Some(Real::Special(function, Box::new(self.real(arg)?)))
            }
            [a, b] if name == "mod" => {
                Some(Real::Remainder(Box::new((self.real(a)?, self.real(b)?))))
            }
            _ => None,
        }
    }

    fn args(&self, args: &[Expr]) -> Option<Vec<Real<'k>>> {
        args.iter().map(|arg| self.real(arg)).collect()
    }

    /// Compile a call of another user function into the caller.
    fn invoke(
        &self,
        name: &str,
        function: &'k Arc<FunctionValue>,
        args: &[Expr],
    ) -> Option<Real<'k>> {
        let Mode::Inline(levels) = self.mode else {
            // Helpers would need the depth of the call they are made from.
            return None;
        };
        let mode = Mode::Inline(levels.checked_sub(1)?);
        check_call(function, name, args.len(), self.ctx.depth).ok()?;
        let params = scalar_params(function)?;
        let body = compile_body(self.env, function, self.ctx, &function.body, &params, mode)?;
        Some(Real::Invoke(Box::new(body), self.args(args)?))
    }

    fn condition(&self, expr: &Expr) -> Option<Condition<'k>> {
        Some(match expr {
            Expr::Bool(flag) => Condition::Constant(*flag),
            Expr::Compare { op, lhs, rhs } => {
                Condition::Compare(*op, self.real(lhs)?, self.real(rhs)?)
            }
            Expr::Logical { op, lhs, rhs } => {
                Condition::Logical(*op, Box::new((self.condition(lhs)?, self.condition(rhs)?)))
            }
            Expr::Not(inner) => Condition::Not(Box::new(self.condition(inner)?)),
            _ => return None,
        })
    }

    fn steps(&self, steps: &[ProgramStep]) -> Option<Vec<Step<'k>>> {
        steps.iter().map(|step| self.step(step)).collect()
    }

    fn step(&self, step: &ProgramStep) -> Option<Step<'k>> {
        Some(match step {
            ProgramStep::LocalAssign { target, expr } => {
                let value = self.real(expr)?;
                match target {
                    Expr::Ident(name) => match (self.names)(name) {
                        Name::Register(index) => Step::Set(index, value),
                        _ => return None,
                    },
                    Expr::Index { target, indices } => {
                        let Real::Element(Array::Slot(slot), _, index) =
                            self.element(target, indices)?
                        else {
                            return self.cell_step(target, indices, value);
                        };
                        Step::SetElement(slot, *index, value)
                    }
                    _ => return None,
                }
            }
            ProgramStep::If {
                condition,
                then_body,
                branches,
                else_body,
            } => {
                let first = (condition, then_body.as_slice());
                let compile = |body: &[ProgramStep]| self.steps(body);
                let arms = self.arms(first, branches, &compile)?;
                let otherwise = self.steps(else_body.as_deref().unwrap_or_default())?;
                Step::If(arms, otherwise)
            }
            ProgramStep::Break => Step::Break,
            ProgramStep::Continue => Step::Continue,
            ProgramStep::Expr(expr) => Step::Evaluate(self.real(expr)?),
            ProgramStep::For { .. }
            | ProgramStep::While { .. }
            | ProgramStep::Try { .. }
            | ProgramStep::Return(_) => return None,
        })
    }

    fn arms<S>(
        &self,
        (condition, then_body): (&Expr, &[ProgramStep]),
        branches: &[ConditionalBranch],
        compile: &dyn Fn(&[ProgramStep]) -> Option<Vec<S>>,
    ) -> Option<Vec<Arm<'k, S>>> {
        let mut arms = vec![Arm {
            only_if_unmatched: false,
            condition: self.condition(condition)?,
            body: compile(then_body)?,
        }];
        for branch in branches {
            arms.push(Arm {
                only_if_unmatched: branch.kind == ConditionalBranchKind::ElseIf,
                condition: self.condition(&branch.condition)?,
                body: compile(&branch.body)?,
            });
        }
        Some(arms)
    }

    fn block(&self, steps: &[ProgramStep]) -> Option<Vec<BlockStep<'k>>> {
        let step = |step: &ProgramStep| {
            Some(match step {
                ProgramStep::Return(expr) => BlockStep::Return(self.real(expr)?),
                ProgramStep::Expr(expr) => BlockStep::Yield(self.real(expr)?),
                ProgramStep::If {
                    condition,
                    then_body,
                    branches,
                    else_body,
                } => {
                    let first = (condition, then_body.as_slice());
                    let compile = |body: &[ProgramStep]| self.block(body);
                    let arms = self.arms(first, branches, &compile)?;
                    let otherwise = self.block(else_body.as_deref().unwrap_or_default())?;
                    BlockStep::If(arms, otherwise)
                }
                _ => return None,
            })
        };
        steps.iter().map(step).collect()
    }

    fn cell_step(&self, target: &Expr, indices: &[Expr], value: Real<'k>) -> Option<Step<'k>> {
        match self.element(target, indices)? {
            Real::Cell(Array::Slot(slot), _, indices) => Some(Step::SetCell(slot, *indices, value)),
            _ => None,
        }
    }
}

// ---------------------------------------------------------------------------
// Functions of one real variable
// ---------------------------------------------------------------------------

/// Evaluates an expression or function repeatedly for changing values of one
/// variable: integrands, limits, derivatives, root functions.
pub(super) struct Sampler<'a> {
    env: &'a Environment,
    ctx: &'a EvalContext<'a>,
    source: SampleSource<'a>,
    compiled: Option<Real<'a>>,
}

enum SampleSource<'a> {
    Body {
        var: &'a str,
        body: &'a Expr,
    },
    Function {
        call_name: &'a str,
        function: &'a Arc<FunctionValue>,
    },
}

impl<'a> Sampler<'a> {
    /// Sample `body` with `var` bound; `ctx` must be scalar.
    pub(super) fn body(
        env: &'a Environment,
        var: &'a str,
        body: &'a Expr,
        ctx: &'a EvalContext<'a>,
    ) -> Self {
        // Program locals hide calculus variables.
        let hidden = matches!(
            lookup_binding(
                var,
                &EvalContext {
                    program: ctx.program,
                    ..EvalContext::default()
                }
            ),
            Some(Binding::Value(_))
        );
        let names = |name: &str| {
            if !hidden && same_name(name, var) {
                Name::Register(0)
            } else {
                outer_name(env, name, ctx)
            }
        };
        let compiler = Compiler {
            env,
            ctx,
            names: &names,
            arity: 0,
            mode: Mode::Inline(MAX_INLINE_DEPTH),
        };
        Self {
            env,
            ctx,
            source: SampleSource::Body { var, body },
            compiled: compiler.real(body),
        }
    }

    /// Sample a one-argument user function; `ctx` must be scalar.
    pub(super) fn function(
        env: &'a Environment,
        call_name: &'a str,
        function: &'a Arc<FunctionValue>,
        ctx: &'a EvalContext<'a>,
    ) -> Self {
        let callable = check_call(function, call_name, 1, ctx.depth).is_ok();
        let compiled = callable
            .then(|| compile_function(env, function, ctx, &function.body, &[Name::Register(0)]))
            .flatten();
        Self {
            env,
            ctx,
            source: SampleSource::Function {
                call_name,
                function,
            },
            compiled,
        }
    }

    /// Value at a real number when the compiled form covers it.
    pub(super) fn real(&self, x: f64) -> Option<f64> {
        self.compiled.as_ref()?.eval(&[x], &Stateless)
    }

    pub(super) fn sample(&self, sample: Value) -> Result<Value, ValueError> {
        if let Value::Number(Number::Real(x)) = sample
            && let Some(result) = self.real(x)
        {
            return Ok(Value::Number(Number::Real(result)));
        }
        match self.source {
            SampleSource::Body { var, body } => {
                let binding = LocalBinding {
                    name: var,
                    value: sample,
                    parent: self.ctx.local,
                };
                self.env.eval_in(body, &self.ctx.with_local(&binding))
            }
            SampleSource::Function {
                call_name,
                function,
            } => self
                .env
                .call_function(call_name, function, vec![sample], self.ctx),
        }
    }
}

/// Meaning of a name bound outside the compiled region.
fn outer_name<'k>(env: &'k Environment, name: &str, ctx: &EvalContext<'k>) -> Name<'k> {
    match lookup_binding(name, ctx) {
        Some(Binding::Value(value)) => return Name::Fixed(value),
        Some(Binding::Function(_)) => return Name::Unsupported,
        None => {}
    }
    if ctx.frame.is_some() || matches!(name, "ORIGIN" | "TOL" | "CTOL") {
        return Name::Free;
    }
    env.vars.get(name).map_or(Name::Free, Name::Fixed)
}

/// Every parameter in the register of its position.
fn scalar_params<'k>(function: &FunctionValue) -> Option<Vec<Name<'k>>> {
    let count = function.params.len();
    (count <= MAX_PARAMS).then(|| (0..count).map(Name::Register).collect())
}

/// Compile an expression of a user function's body, with `params` giving the
/// meaning of each parameter. The function must not call itself.
pub(super) fn compile_function<'k>(
    env: &Environment,
    function: &'k Arc<FunctionValue>,
    caller: &EvalContext<'_>,
    expr: &Expr,
    params: &[Name<'k>],
) -> Option<Real<'k>> {
    let mode = Mode::Inline(MAX_INLINE_DEPTH);
    compile_body(env, function, caller, expr, params, mode)
}

fn compile_body<'k>(
    env: &Environment,
    function: &'k Arc<FunctionValue>,
    caller: &EvalContext<'_>,
    expr: &Expr,
    params: &[Name<'k>],
    mode: Mode,
) -> Option<Real<'k>> {
    let names = |name: &str| {
        let param = (function.params.iter()).rposition(|param| same_name(param, name));
        if let Some(index) = param {
            return match params.get(index) {
                Some(Name::Register(register)) => Name::Register(*register),
                Some(Name::Array(slot)) => Name::Array(*slot),
                _ => Name::Unsupported,
            };
        }
        if let Some(value) = captured_value(&function.captured, name) {
            return Name::Fixed(value);
        }
        if function.name.as_deref() == Some(name) {
            return Name::Itself;
        }
        Name::Free
    };
    // Only settings, constants and units are looked up through this frame.
    let frame = CallFrame {
        function,
        args: Vec::new(),
        recursive: false,
    };
    let ctx = EvalContext::call(&frame, caller);
    let compiler = Compiler {
        env,
        ctx: &ctx,
        names: &names,
        arity: function.params.len(),
        mode,
    };
    compiler.real(expr)
}

/// Run a self-recursive function of real numbers, called from `caller`.
#[inline(never)]
pub(super) fn call_recursive(
    env: &Environment,
    function: &Arc<FunctionValue>,
    args: &[Value],
    caller: &EvalContext<'_>,
) -> Option<f64> {
    let mut registers = [0.0; MAX_PARAMS];
    for (register, value) in registers.iter_mut().zip(args) {
        *register = real_value(value)?;
    }
    let params = scalar_params(function)?;
    let body = &function.body;
    let body = compile_body(env, function, caller, body, &params, Mode::Recursive)?;
    let recursion = Recursion {
        body: &body,
        depth: Cell::new(caller.depth),
        steps: Cell::new(
            caller
                .budget
                .map_or(usize::MAX, |budget| budget.remaining.get()),
        ),
    };
    let result = recursion.recurse(&registers)?;
    if let Some(budget) = caller.budget {
        budget.remaining.set(recursion.steps.get());
    }
    Some(result)
}

// ---------------------------------------------------------------------------
// Loops
// ---------------------------------------------------------------------------

pub(super) struct Arm<'k, S> {
    /// `else if` arms are skipped once an earlier arm matched.
    only_if_unmatched: bool,
    condition: Condition<'k>,
    body: Vec<S>,
}

enum Step<'k> {
    Set(usize, Real<'k>),
    SetElement(usize, Real<'k>, Real<'k>),
    SetCell(usize, (Real<'k>, Real<'k>), Real<'k>),
    If(Vec<Arm<'k, Step<'k>>>, Vec<Step<'k>>),
    Evaluate(Real<'k>),
    Break,
    Continue,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Flow {
    Next,
    Continue,
    Break,
}

/// How to take back one array assignment.
enum Undo {
    Element {
        slot: usize,
        offset: usize,
        previous: f64,
    },
    Appended {
        slot: usize,
    },
}

/// Loop body running on registers instead of scope variables.
///
/// While iterations succeed, the scope's real variables are stale; `store`
/// writes them back.
pub(super) struct CompiledLoop<'k> {
    condition: Option<Condition<'k>>,
    body: Vec<Step<'k>>,
    /// Register of the loop variable.
    variable: Option<usize>,
    /// One register per scope variable; only the listed ones are in use.
    registers: Vec<f64>,
    in_use: Vec<usize>,
    origin: i64,
    /// Registers an iteration can change, with their values before it.
    checkpoint: Vec<(usize, f64)>,
    undo: Vec<Undo>,
}

impl<'k> CompiledLoop<'k> {
    /// Compile a loop whose variables all have their first value already.
    pub(super) fn new(
        env: &'k Environment,
        variable: Option<&str>,
        condition: Option<&Expr>,
        body: &[ProgramStep],
        scope: &ProgramScope<'_>,
        ctx: &EvalContext<'k>,
    ) -> Option<Self> {
        let names = |name: &str| match scope.position(name) {
            Some(slot) => match &scope.vars[slot] {
                local if real_value(&local.value).is_some() => Name::Register(slot),
                local if matches!(local.value, Value::Vector(_) | Value::Matrix(_)) => {
                    Name::Array(slot)
                }
                _ => Name::Unsupported,
            },
            // Assigning a new local compiles only for existing slots, so a
            // name that is absent here stays bound to its outer value.
            None => outer_name(env, name, ctx),
        };
        let compiler = Compiler {
            env,
            ctx,
            names: &names,
            arity: 0,
            mode: Mode::Inline(MAX_INLINE_DEPTH),
        };
        let condition = match condition {
            Some(condition) => Some(compiler.condition(condition)?),
            None => None,
        };
        let body = compiler.steps(body)?;
        let variable = match variable {
            Some(name) => match names(name) {
                Name::Register(slot) => Some(slot),
                _ => return None,
            },
            None => None,
        };
        let mut written: Vec<usize> = variable.into_iter().collect();
        written_registers(&body, &mut written);
        let values = scope.vars.iter().map(|local| real_value(&local.value));
        let registers: Vec<f64> = values.clone().map(|x| x.unwrap_or(0.0)).collect();
        Some(Self {
            condition,
            body,
            variable,
            checkpoint: written.into_iter().map(|slot| (slot, 0.0)).collect(),
            registers,
            in_use: values
                .enumerate()
                .filter_map(|(slot, value)| value.map(|_| slot))
                .collect(),
            origin: env.origin,
            undo: Vec::new(),
        })
    }

    /// Run one iteration including its budget step and loop condition. On
    /// `None` nothing has changed and the interpreter has to run it.
    pub(super) fn iterate(
        &mut self,
        item: Option<f64>,
        scope: &mut ProgramScope<'_>,
        budget: Option<&ProgramBudget>,
    ) -> Option<Flow> {
        for (slot, value) in &mut self.checkpoint {
            *value = self.registers[*slot];
        }
        self.undo.clear();
        let mut run = Run {
            registers: &mut self.registers,
            scope,
            undo: &mut self.undo,
            origin: self.origin,
            remaining: budget.map_or(usize::MAX, |budget| budget.remaining.get()),
        };
        let flow = run.iteration(self.variable.zip(item), self.condition.as_ref(), &self.body);
        let remaining = run.remaining;
        if flow.is_none() {
            for (slot, value) in &self.checkpoint {
                self.registers[*slot] = *value;
            }
            for undo in self.undo.drain(..).rev() {
                undo.apply(scope);
            }
            return None;
        }
        if let Some(budget) = budget {
            budget.remaining.set(remaining);
        }
        flow
    }

    /// Write the registers back to the scope.
    pub(super) fn store(&self, scope: &mut ProgramScope<'_>) {
        for slot in &self.in_use {
            scope.vars[*slot].value = Value::Number(Number::Real(self.registers[*slot]));
        }
    }
}

/// Collect every register assigned in `steps`.
fn written_registers(steps: &[Step<'_>], written: &mut Vec<usize>) {
    for step in steps {
        match step {
            Step::Set(slot, _) if !written.contains(slot) => written.push(*slot),
            Step::If(arms, otherwise) => {
                for arm in arms {
                    written_registers(&arm.body, written);
                }
                written_registers(otherwise, written);
            }
            _ => {}
        }
    }
}

impl Undo {
    fn apply(self, scope: &mut ProgramScope<'_>) {
        let (slot, offset, previous) = match self {
            Self::Element {
                slot,
                offset,
                previous,
            } => (slot, offset, previous),
            Self::Appended { slot } => {
                if let Value::Vector(items) = &mut scope.vars[slot].value {
                    items.pop();
                }
                return;
            }
        };
        let data = match &mut scope.vars[slot].value {
            Value::Vector(items) => items,
            Value::Matrix(matrix) => &mut matrix.data,
            _ => return,
        };
        data[offset] = Value::Number(Number::Real(previous));
    }
}

/// State of one running iteration.
struct Run<'r, 's> {
    registers: &'r mut [f64],
    scope: &'r mut ProgramScope<'s>,
    undo: &'r mut Vec<Undo>,
    origin: i64,
    remaining: usize,
}

impl Run<'_, '_> {
    fn consume(&mut self) -> Option<()> {
        self.remaining = self.remaining.checked_sub(1)?;
        Some(())
    }

    fn iteration(
        &mut self,
        item: Option<(usize, f64)>,
        condition: Option<&Condition<'_>>,
        body: &[Step<'_>],
    ) -> Option<Flow> {
        self.consume()?;
        if let Some((register, value)) = item {
            self.registers[register] = value;
        }
        if let Some(condition) = condition
            && !condition.eval(self.registers, self.scope)?
        {
            return Some(Flow::Break);
        }
        self.steps(body)
    }

    fn steps(&mut self, steps: &[Step<'_>]) -> Option<Flow> {
        for step in steps {
            self.consume()?;
            match step {
                Step::Set(register, value) => {
                    self.registers[*register] = value.eval(self.registers, self.scope)?;
                }
                Step::SetElement(slot, index, value) => {
                    let value = value.eval(self.registers, self.scope)?;
                    let index = index.eval(self.registers, self.scope)?;
                    self.set_element(*slot, array_position(index, self.origin)?, value)?;
                }
                Step::SetCell(slot, (row, col), value) => {
                    let value = value.eval(self.registers, self.scope)?;
                    let row = row.eval(self.registers, self.scope)?;
                    let col = col.eval(self.registers, self.scope)?;
                    let row = array_position(row, self.origin)?;
                    let col = array_position(col, self.origin)?;
                    let offset = cell_offset(&self.scope.vars[*slot].value, row, col)?;
                    self.set_element(*slot, offset, value)?;
                }
                Step::If(arms, otherwise) => match self.choose(arms, otherwise)? {
                    Flow::Next => {}
                    signal => return Some(signal),
                },
                Step::Evaluate(value) => {
                    value.eval(self.registers, self.scope)?;
                }
                Step::Break => return Some(Flow::Break),
                Step::Continue => return Some(Flow::Continue),
            }
        }
        Some(Flow::Next)
    }

    fn choose(&mut self, arms: &[Arm<'_, Step<'_>>], otherwise: &[Step<'_>]) -> Option<Flow> {
        let mut matched = false;
        for arm in arms {
            if matched && arm.only_if_unmatched {
                continue;
            }
            if arm.condition.eval(self.registers, self.scope)? {
                matched = true;
                match self.steps(&arm.body)? {
                    Flow::Next => {}
                    signal => return Some(signal),
                }
            }
        }
        if matched {
            Some(Flow::Next)
        } else {
            self.steps(otherwise)
        }
    }

    /// Overwrite a real array element, or append one directly after the end of
    /// a vector. Other growth is left to the interpreter.
    fn set_element(&mut self, slot: usize, offset: usize, value: f64) -> Option<()> {
        let local = &mut self.scope.vars[slot];
        if !local.scalar_elements {
            return None;
        }
        let value = Value::Number(Number::Real(value));
        let data = match &mut local.value {
            Value::Vector(items) => {
                if offset == items.len() && offset < MAX_MATRIX_LEN {
                    items.push(value);
                    self.undo.push(Undo::Appended { slot });
                    return Some(());
                }
                items
            }
            Value::Matrix(matrix) => &mut matrix.data,
            _ => return None,
        };
        let element = data.get_mut(offset)?;
        self.undo.push(Undo::Element {
            slot,
            offset,
            previous: real_value(element)?,
        });
        *element = value;
        Some(())
    }
}
