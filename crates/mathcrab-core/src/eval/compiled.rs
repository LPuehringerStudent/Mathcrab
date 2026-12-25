//! Translation of expressions and program steps into register code.
//!
//! Loops, sums, integrands and derivative functions evaluate one expression
//! many times while only a few names change. Compiling it once turns those
//! names into registers, everything else into constants, and evaluation into a
//! run of the [`super::vm`] register machine.
//!
//! Only finite real magnitudes are compiled. Units take no part in the run:
//! the unit of every value follows from the units of the operands, so the
//! compiler derives it and rejects code whose units would change. For all
//! other cases, including every error, the code yields nothing and the caller
//! repeats the work with the full evaluator, which stays the only place that
//! defines diagnostics. A loop iteration that cannot be completed is rolled
//! back first, so the retry starts from the state before that iteration.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use mathcrab_units::Dimension;

use crate::ast::{BinOp, CompareOp, Expr, LogicalOp};
use crate::error::ValueError;
use crate::numeric::{Number, is_integer};
use crate::program::{ConditionalBranch, ConditionalBranchKind, ProgramStep};
use crate::solvers::ScalarMeta;
use crate::value::{FunctionValue, QuantityValue, RealWalk, Value, is_scalar_element};

use super::lanes::Batch;
use super::quick::real_binary;
use super::vm::{
    CellData, Cells, Code, Exit, Kernel, MAX_PARAMS, Machine, Op, REGISTERS, Reg, Target,
    constant_register,
};
use super::{
    Binding, Environment, EvalContext, LocalBinding, ProgramBudget, ProgramScope, always_yields,
    captured_value, check_call, lookup_binding, lookup_constant_or_unit, same_name,
};

/// Deepest nesting of helper functions compiled into their callers.
const MAX_INLINE_DEPTH: usize = 4;
/// Scopes with more variables are left to the interpreter.
const MAX_VARIABLES: usize = 100;

/// Physical dimension and display unit of a real magnitude.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Unit {
    dim: Dimension,
    display: Option<Rc<str>>,
}

impl Unit {
    fn is_plain(&self) -> bool {
        self.dim.is_dimensionless()
    }

    fn of_quantity(quantity: &QuantityValue) -> Option<(f64, Self)> {
        match quantity.value {
            Number::Real(x) if !quantity.is_point() => Some((
                x,
                Self {
                    dim: quantity.dim,
                    display: quantity.display.as_deref().map(Rc::from),
                },
            )),
            _ => None,
        }
    }

    fn of_meta(meta: &ScalarMeta) -> Self {
        Self {
            dim: meta.dim,
            display: meta.display.as_deref().map(Rc::from),
        }
    }

    /// Unit of `a op b`. The rules are those of [`Value`] arithmetic for
    /// linear real operands.
    fn combine(op: BinOp, a: &Self, b: &Self, exponent: Option<f64>) -> Option<Self> {
        if a.is_plain() && b.is_plain() {
            return Some(Self::default());
        }
        let (dim, display) = match op {
            BinOp::Add | BinOp::Sub => {
                if a.dim != b.dim {
                    return None;
                }
                (a.dim, a.display.as_ref().or(b.display.as_ref()))
            }
            BinOp::Mul => {
                // Only scaling by a plain number keeps the operand's unit.
                let display = match (a.is_plain(), b.is_plain()) {
                    (true, _) => b.display.as_ref(),
                    (_, true) => a.display.as_ref(),
                    _ => None,
                };
                (a.dim.checked_mul(b.dim)?, display)
            }
            BinOp::Div => {
                let display = b.is_plain().then_some(a.display.as_ref()).flatten();
                (a.dim.checked_div(b.dim)?, display)
            }
            BinOp::Pow => {
                // The unit of the result depends on the exponent's value.
                let exponent = exponent.filter(|_| b.is_plain())?;
                if !is_integer(exponent) || !(-128.0..=127.0).contains(&exponent) {
                    return None;
                }
                (a.dim.checked_powi(exponent as i8)?, None)
            }
        };
        Some(Self {
            dim,
            display: display.filter(|_| !dim.is_dimensionless()).cloned(),
        })
    }

    fn value(&self, x: f64) -> Value {
        let display = self.display.as_deref().map(str::to_owned);
        Value::linear_quantity(Number::Real(x), self.dim, display)
    }
}

/// Magnitude and unit of a real scalar.
fn real_scalar(value: &Value) -> Option<(f64, Unit)> {
    match value {
        Value::Number(Number::Real(x)) => Some((*x, Unit::default())),
        Value::Quantity(quantity) => Unit::of_quantity(quantity),
        _ => None,
    }
}

/// Where a compiled value is.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Place {
    Constant(f64),
    Register(Reg),
}

#[derive(Clone, Debug)]
struct Operand {
    place: Place,
    unit: Unit,
}

impl Operand {
    fn register(register: Reg, unit: Unit) -> Self {
        Self {
            place: Place::Register(register),
            unit,
        }
    }

    fn constant(value: f64, unit: Unit) -> Self {
        Self {
            place: Place::Constant(value),
            unit,
        }
    }
}

/// What a name means inside the compiled region.
#[derive(Clone, Debug)]
enum Name<'k> {
    Scalar(Operand),
    /// Index of an array operand.
    Array(u8),
    /// Vector held in consecutive registers.
    Registers(Reg, Rc<[Unit]>),
    Function(&'k Arc<FunctionValue>),
    /// The function being compiled.
    Itself,
    /// Not bound by the region or its surroundings: a setting, constant, unit
    /// or builtin.
    Free,
}

/// Source of names that the compiled code does not define itself.
enum Surroundings<'a, 'k> {
    /// Expression with one name bound to register 0.
    Body {
        var: Option<&'a str>,
        unit: Unit,
        ctx: &'a EvalContext<'k>,
    },
    /// Body of a function whose parameters have the given meaning.
    Function {
        function: &'k Arc<FunctionValue>,
        params: Vec<Name<'k>>,
        /// Calls of the function itself can be compiled.
        recursive: bool,
    },
    /// Loop working on the variables of a program scope, which have the
    /// registers from 0 on.
    Loop {
        scope: &'a ProgramScope<'a>,
        variables: Vec<Option<Unit>>,
        ctx: &'a EvalContext<'k>,
    },
}

/// Variable of a compiled program block, or loop variable.
struct Local<'a> {
    name: &'a str,
    register: Reg,
    unit: Option<Unit>,
    /// Whether every path to the current step has assigned it.
    defined: bool,
}

/// Program block being compiled.
struct Block {
    /// Register of the block's value, and its unit once a step yields one.
    result: Reg,
    unit: Option<Unit>,
    /// The block's value is what the code returns.
    tail: bool,
    /// Jumps to the end of the block.
    returns: Vec<usize>,
}

/// Loop being compiled inside a block or another loop.
#[derive(Default)]
struct LoopExits {
    breaks: Vec<usize>,
    continues: Vec<usize>,
}

/// Array operand of the compiled code.
#[derive(Clone, Copy, Debug)]
enum ArraySource<'k> {
    Fixed(&'k Value),
    /// Variable of the program scope the loop runs in.
    Variable(usize),
}

struct Compiler<'a, 'k> {
    env: &'k Environment,
    surroundings: Surroundings<'a, 'k>,
    code: Code,
    arrays: Vec<ArraySource<'k>>,
    walks: usize,
    /// First register that is free, and the most ever in use.
    next: usize,
    high: usize,
    locals: Vec<Local<'a>>,
    /// Locals from here on belong to the function being compiled.
    function_base: usize,
    /// Locals from here on belong to the block being compiled.
    block_base: usize,
    block: Option<Block>,
    loops: Vec<LoopExits>,
    /// Call depth at which the code runs.
    depth: usize,
    inlined: usize,
    /// Steps that no instruction accounts for yet.
    steps: u32,
    recursive_calls: usize,
    /// Position of the last jump target.
    last_label: usize,
}

impl<'a, 'k: 'a> Compiler<'a, 'k> {
    fn new(env: &'k Environment, surroundings: Surroundings<'a, 'k>, registers: usize) -> Self {
        Self {
            env,
            surroundings,
            code: Code {
                origin: env.origin,
                ..Code::default()
            },
            arrays: Vec::new(),
            walks: 0,
            next: registers,
            high: registers,
            locals: Vec::new(),
            function_base: 0,
            block_base: 0,
            block: None,
            loops: Vec::new(),
            depth: 0,
            inlined: 0,
            steps: 0,
            recursive_calls: 0,
            last_label: 0,
        }
    }

    // -- Code emission ------------------------------------------------------

    fn emit(&mut self, op: Op) {
        self.code.ops.push(op);
    }

    /// Account for pending steps before control flow divides or joins.
    fn flush(&mut self) {
        if self.steps > 0 {
            let steps = std::mem::take(&mut self.steps);
            self.emit(Op::Steps(steps));
        }
    }

    /// Emit an instruction that may leave the straight line, returning its
    /// position for [`Self::bind`].
    fn emit_jump(&mut self, op: Op) -> usize {
        self.flush();
        self.emit(op);
        self.code.ops.len() - 1
    }

    /// Current position as a jump target.
    fn label(&mut self) -> Option<Target> {
        self.flush();
        self.last_label = self.code.ops.len();
        Target::try_from(self.last_label).ok()
    }

    /// The previous operation if it always runs right before the next one.
    fn last_op(&self) -> Option<Op> {
        let ops = &self.code.ops;
        ops.last().copied().filter(|_| ops.len() > self.last_label)
    }

    /// Let jumps continue at the current position.
    fn bind(&mut self, jumps: Vec<usize>) -> Option<()> {
        if jumps.is_empty() {
            return Some(());
        }
        let position = self.label()?;
        self.redirect(jumps, position)
    }

    fn redirect(&mut self, jumps: Vec<usize>, position: Target) -> Option<()> {
        for jump in jumps {
            match &mut self.code.ops[jump] {
                Op::Jump(target)
                | Op::Branch { target, .. }
                | Op::Next { done: target, .. }
                | Op::NextBatch { done: target, .. } => *target = position,
                _ => return None,
            }
        }
        Some(())
    }

    fn allocate(&mut self) -> Option<Reg> {
        let register = self.next;
        if register + 1 + self.code.constants.len() > REGISTERS {
            return None;
        }
        self.next += 1;
        self.high = self.high.max(self.next);
        Some(register as Reg)
    }

    /// Register holding an operand.
    fn load(&mut self, operand: &Operand) -> Option<Reg> {
        let value = match operand.place {
            Place::Register(register) => return Some(register),
            Place::Constant(value) => value,
        };
        let constants = &mut self.code.constants;
        let known = constants
            .iter()
            .position(|other| other.to_bits() == value.to_bits());
        let index = known.unwrap_or(constants.len());
        if known.is_none() {
            if self.high + constants.len() + 1 > REGISTERS {
                return None;
            }
            constants.push(value);
        }
        Some(constant_register(index))
    }

    // -- Names --------------------------------------------------------------

    fn array(&mut self, source: ArraySource<'k>) -> Option<Name<'k>> {
        let same = |other: &ArraySource<'k>| match (other, &source) {
            (ArraySource::Fixed(a), ArraySource::Fixed(b)) => std::ptr::eq(*a, *b),
            (ArraySource::Variable(a), ArraySource::Variable(b)) => a == b,
            _ => false,
        };
        let index = self.arrays.iter().position(same).unwrap_or_else(|| {
            self.arrays.push(source);
            self.arrays.len() - 1
        });
        u8::try_from(index).ok().map(Name::Array)
    }

    fn fixed(&mut self, value: &'k Value) -> Option<Name<'k>> {
        match value {
            Value::Vector(_) | Value::Matrix(_) => self.array(ArraySource::Fixed(value)),
            Value::Function(function) => Some(Name::Function(function)),
            _ => real_scalar(value).map(|(x, unit)| Name::Scalar(Operand::constant(x, unit))),
        }
    }

    /// Meaning of a name bound outside the compiled region.
    fn outer(&mut self, name: &str, ctx: &EvalContext<'k>) -> Option<Name<'k>> {
        match lookup_binding(name, ctx) {
            Some(Binding::Value(value)) => return self.fixed(value),
            Some(Binding::Function(_)) => return None,
            None => {}
        }
        if ctx.frame.is_some() || matches!(name, "ORIGIN" | "TOL" | "CTOL") {
            return Some(Name::Free);
        }
        let env = self.env;
        match env.vars.get(name) {
            Some(value) => self.fixed(value),
            None => Some(Name::Free),
        }
    }

    /// Meaning of a name, or `None` when compiled code cannot use it.
    fn lookup(&mut self, name: &str) -> Option<Name<'k>> {
        let locals = &self.locals[self.function_base..];
        if let Some(local) = locals.iter().rfind(|local| same_name(local.name, name)) {
            // A variable that only some paths assign would need its outer
            // meaning on the others.
            let unit = local.unit.clone().filter(|_| local.defined)?;
            return Some(Name::Scalar(Operand::register(local.register, unit)));
        }
        match &self.surroundings {
            Surroundings::Body { var, unit, ctx } => {
                if var.is_some_and(|var| same_name(var, name)) {
                    return Some(Name::Scalar(Operand::register(0, unit.clone())));
                }
                let ctx = *ctx;
                self.outer(name, ctx)
            }
            Surroundings::Function {
                function,
                params,
                recursive,
            } => {
                let names = function.params.iter();
                if let Some(index) = names.rev().position(|param| same_name(param, name)) {
                    return params.get(params.len().checked_sub(index + 1)?).cloned();
                }
                let function: &'k FunctionValue = function;
                if let Some(value) = captured_value(&function.captured, name) {
                    return self.fixed(value);
                }
                if function.name.as_deref() == Some(name) {
                    return recursive.then_some(Name::Itself);
                }
                Some(Name::Free)
            }
            Surroundings::Loop {
                scope,
                variables,
                ctx,
            } => match scope.position(name) {
                Some(slot) => match &variables[slot] {
                    Some(unit) => {
                        let register = slot as Reg;
                        Some(Name::Scalar(Operand::register(register, unit.clone())))
                    }
                    None => match &scope.vars[slot].value {
                        Value::Vector(_) | Value::Matrix(_) => {
                            self.array(ArraySource::Variable(slot))
                        }
                        _ => None,
                    },
                },
                // Loops only assign variables that already exist, so a name
                // absent here stays bound to its outer value.
                None => {
                    let ctx = *ctx;
                    self.outer(name, ctx)
                }
            },
        }
    }

    fn free_scalar(&self, name: &str) -> Option<Operand> {
        let setting = match name {
            "ORIGIN" => self.env.origin as f64,
            "TOL" => self.env.tol,
            "CTOL" => self.env.ctol,
            _ => {
                let value = lookup_constant_or_unit(name).ok()?;
                return real_scalar(&value).map(|(x, unit)| Operand::constant(x, unit));
            }
        };
        Some(Operand::constant(setting, Unit::default()))
    }

    // -- Expressions --------------------------------------------------------

    /// Compile an expression. A result that needs a register of its own is in
    /// the first register that was free, which stays allocated.
    fn real(&mut self, expr: &'a Expr) -> Option<Operand> {
        match expr {
            Expr::Number(x) => x
                .is_finite()
                .then(|| Operand::constant(*x + 0.0, Unit::default())),
            Expr::Ident(name) => match self.lookup(name)? {
                Name::Scalar(operand) => Some(operand),
                Name::Free => self.free_scalar(name),
                _ => None,
            },
            Expr::Binary { op, lhs, rhs } => {
                let mark = self.next;
                let a = self.real(lhs)?;
                let b = self.real(rhs)?;
                self.binary(*op, &a, &b, mark)
            }
            Expr::Neg(inner) => {
                let mark = self.next;
                let operand = self.real(inner)?;
                if let Place::Constant(x) = operand.place {
                    return Some(Operand::constant(0.0 - x, operand.unit));
                }
                let a = self.load(&operand)?;
                let d = self.result(mark)?;
                self.emit(Op::Neg(d, a));
                Some(Operand::register(d, operand.unit))
            }
            Expr::Index { target, indices } => self.element(target, indices),
            Expr::Call { name, args } => self.call(name, args),
            Expr::Program(steps) => self.program(steps, false),
            _ => None,
        }
    }

    /// Release the registers from `mark` on and allocate the first of them.
    fn result(&mut self, mark: usize) -> Option<Reg> {
        self.next = mark;
        self.allocate()
    }

    fn binary(&mut self, op: BinOp, a: &Operand, b: &Operand, mark: usize) -> Option<Operand> {
        let exponent = match b.place {
            Place::Constant(y) => Some(y),
            Place::Register(_) => None,
        };
        let unit = Unit::combine(op, &a.unit, &b.unit, exponent)?;
        if let (Place::Constant(x), Place::Constant(y)) = (a.place, b.place) {
            return Some(Operand::constant(real_binary(op, x, y)?, unit));
        }
        let (ra, rb) = (self.load(a)?, self.load(b)?);
        let d = self.result(mark)?;
        let op = match op {
            BinOp::Add => match self.last_op() {
                // Join a product with the sum it is a term of.
                Some(Op::Mul(product, x, y)) if (product == ra) != (product == rb) => {
                    self.code.ops.pop();
                    Op::MulAdd(d, x, y, if product == ra { rb } else { ra })
                }
                _ => Op::Add(d, ra, rb),
            },
            BinOp::Sub => Op::Sub(d, ra, rb),
            BinOp::Mul => Op::Mul(d, ra, rb),
            BinOp::Div => Op::Div(d, ra, rb),
            BinOp::Pow if exponent == Some(2.0) => Op::Square(d, ra),
            BinOp::Pow => Op::Pow(d, ra, rb),
        };
        self.emit(op);
        Some(Operand::register(d, unit))
    }

    /// Compile an expression that must be a plain number.
    fn plain(&mut self, expr: &'a Expr) -> Option<Operand> {
        self.real(expr).filter(|operand| operand.unit.is_plain())
    }

    fn plain_register(&mut self, expr: &'a Expr) -> Option<Reg> {
        let operand = self.plain(expr)?;
        self.load(&operand)
    }

    /// Compile an index, splitting off a constant added to it.
    fn position(&mut self, index: &'a Expr) -> Option<(Reg, i8)> {
        if let Expr::Binary { op, lhs, rhs } = index
            && let Expr::Number(offset) = **rhs
            && matches!(op, BinOp::Add | BinOp::Sub)
            && is_integer(offset)
            && offset.abs() < 128.0
        {
            let sign = if *op == BinOp::Add { 1 } else { -1 };
            return Some((self.plain_register(lhs)?, sign * offset as i8));
        }
        Some((self.plain_register(index)?, 0))
    }

    fn element(&mut self, target: &'a Expr, indices: &'a [Expr]) -> Option<Operand> {
        let Expr::Ident(name) = target else {
            return None;
        };
        let mark = self.next;
        let op = match (self.lookup(name)?, indices) {
            (Name::Array(array), [index]) => {
                let (index, offset) = self.position(index)?;
                Op::Element(self.result(mark)?, array, index, offset)
            }
            (Name::Array(array), [row, col]) => {
                let row = self.plain_register(row)?;
                let col = self.plain_register(col)?;
                Op::Cell(self.result(mark)?, array, row, col)
            }
            (Name::Registers(base, units), [index]) => {
                let index = self.plain(index)?;
                if let Place::Constant(index) = index.place {
                    let position = super::quick::array_position(index, self.env.origin)?;
                    let unit = units.get(position)?.clone();
                    let register = usize::from(base) + position;
                    return Some(Operand::register(register as Reg, unit));
                }
                let unit = units.first()?.clone();
                if units.iter().any(|other| *other != unit) {
                    return None;
                }
                let index = self.load(&index)?;
                let d = self.result(mark)?;
                self.emit(Op::Pick {
                    d,
                    base,
                    len: units.len() as u8,
                    index,
                });
                return Some(Operand::register(d, unit));
            }
            _ => return None,
        };
        let (Op::Element(d, ..) | Op::Cell(d, ..)) = op else {
            return None;
        };
        self.emit(op);
        Some(Operand::register(d, Unit::default()))
    }

    fn call(&mut self, name: &'a str, args: &'a [Expr]) -> Option<Operand> {
        if let ("if", [condition, then, otherwise]) = (name, args) {
            return self.select(condition, then, otherwise);
        }
        let mark = self.next;
        match self.lookup(name)? {
            Name::Free => {}
            Name::Function(function) => return self.inline(name, function, args),
            Name::Itself => return self.recurse(args),
            _ => return None,
        }
        match args {
            [arg] => {
                let kernel = Kernel::named(name)?;
                let argument = self.plain_register(arg)?;
                let d = self.result(mark)?;
                self.emit(Op::Call(kernel, d, argument));
                Some(Operand::register(d, Unit::default()))
            }
            [a, b] if name == "mod" => {
                let (a, b) = (self.plain_register(a)?, self.plain_register(b)?);
                let d = self.result(mark)?;
                self.emit(Op::Rem(d, a, b));
                Some(Operand::register(d, Unit::default()))
            }
            _ => None,
        }
    }

    fn select(
        &mut self,
        condition: &'a Expr,
        then: &'a Expr,
        otherwise: &'a Expr,
    ) -> Option<Operand> {
        let mark = self.next;
        let mut to_otherwise = Vec::new();
        self.jump_if(condition, false, &mut to_otherwise)?;
        let d = self.result(mark)?;
        self.next = mark;
        let first = self.real(then)?;
        let a = self.load(&first)?;
        if a != d {
            self.emit(Op::Copy(d, a));
        }
        let end = self.emit_jump(Op::Jump(0));
        self.bind(to_otherwise)?;
        self.next = mark;
        let second = self.real(otherwise)?;
        let b = self.load(&second)?;
        if b != d {
            self.emit(Op::Copy(d, b));
        }
        self.bind(vec![end])?;
        self.result(mark)?;
        (first.unit == second.unit).then(|| Operand::register(d, first.unit))
    }

    /// Copy a value that leaves the arithmetic around it into `d`, checked.
    fn settle(&mut self, operand: &Operand, d: Reg) -> Option<()> {
        let source = self.load(operand)?;
        // Let the operation that computed the value check it. Unchecked
        // operations only write temporaries, which are used once.
        let joined = match self.last_op() {
            Some(op) => match op {
                Op::Add(t, a, b) if t == source => Some(Op::StoreAdd(d, a, b)),
                Op::Sub(t, a, b) if t == source => Some(Op::StoreSub(d, a, b)),
                Op::Mul(t, a, b) if t == source => Some(Op::StoreMul(d, a, b)),
                Op::Div(t, a, b) if t == source => Some(Op::StoreDiv(d, a, b)),
                Op::MulAdd(t, a, b, c) if t == source => Some(Op::StoreMulAdd(d, a, b, c)),
                _ => None,
            },
            None => None,
        };
        match joined {
            Some(op) => {
                self.code.ops.pop();
                self.emit(op);
            }
            None => self.emit(Op::Store(d, source)),
        }
        Some(())
    }

    /// Compile the body of another user function into the caller.
    fn inline(
        &mut self,
        name: &str,
        function: &'k Arc<FunctionValue>,
        args: &'a [Expr],
    ) -> Option<Operand> {
        if self.inlined >= MAX_INLINE_DEPTH {
            return None;
        }
        check_call(function, name, args.len(), self.depth).ok()?;
        let mark = self.next;
        let mut params = Vec::with_capacity(args.len());
        for arg in args {
            // Arrays can only be passed on by name.
            if let Expr::Ident(name) = arg
                && let Some(array @ (Name::Array(_) | Name::Registers(..))) = self.lookup(name)
            {
                params.push(array);
                continue;
            }
            let free = self.next;
            let operand = self.real(arg)?;
            if let Place::Register(register) = operand.place
                && usize::from(register) >= free
            {
                self.settle(&operand, register)?;
            }
            params.push(Name::Scalar(operand));
        }
        let inner = Surroundings::Function {
            function,
            params,
            recursive: false,
        };
        let outer = std::mem::replace(&mut self.surroundings, inner);
        let function_base = std::mem::replace(&mut self.function_base, self.locals.len());
        self.depth += 1;
        self.inlined += 1;
        self.code.helper_depth = self.code.helper_depth.max(self.inlined);
        let result = self.real(&function.body)?;
        self.inlined -= 1;
        self.depth -= 1;
        self.function_base = function_base;
        self.surroundings = outer;
        let Place::Register(register) = result.place else {
            self.next = mark;
            return Some(result);
        };
        if usize::from(register) < mark {
            self.next = mark;
            return Some(result);
        }
        let d = self.result(mark)?;
        if register != d {
            self.emit(Op::Copy(d, register));
        }
        Some(Operand::register(d, result.unit))
    }

    fn recurse(&mut self, args: &'a [Expr]) -> Option<Operand> {
        if args.len() != self.code.arity {
            return None;
        }
        let mark = self.next;
        for (index, arg) in args.iter().enumerate() {
            let operand = self.plain(arg)?;
            let source = self.load(&operand)?;
            self.next = mark + index;
            let d = self.allocate()?;
            if d != source {
                self.emit(Op::Copy(d, source));
            }
        }
        let args = Reg::try_from(mark).ok()?;
        let d = self.result(mark)?;
        self.flush();
        self.emit(Op::Recurse { d, args });
        self.recursive_calls += 1;
        Some(Operand::register(d, Unit::default()))
    }

    /// Emit jumps taken when `condition` evaluates to `when`.
    fn jump_if(&mut self, condition: &'a Expr, when: bool, jumps: &mut Vec<usize>) -> Option<()> {
        match condition {
            Expr::Bool(flag) => {
                if *flag == when {
                    jumps.push(self.emit_jump(Op::Jump(0)));
                }
            }
            Expr::Compare { op, lhs, rhs } => {
                let mark = self.next;
                let (a, b) = (self.real(lhs)?, self.real(rhs)?);
                if a.unit.dim != b.unit.dim {
                    return None;
                }
                let (a, b) = (self.load(&a)?, self.load(&b)?);
                self.next = mark;
                jumps.push(self.emit_jump(Op::Branch {
                    op: *op,
                    exact: self.env.rules.exact_comparisons,
                    expect: when,
                    a,
                    b,
                    target: 0,
                }));
            }
            Expr::Not(inner) => self.jump_if(inner, !when, jumps)?,
            Expr::Logical { op, lhs, rhs } => {
                // The value of the left side that decides the result alone.
                let decisive = *op == LogicalOp::Or;
                if when == decisive {
                    self.jump_if(lhs, when, jumps)?;
                    self.jump_if(rhs, when, jumps)?;
                } else {
                    let mut decided = Vec::new();
                    self.jump_if(lhs, decisive, &mut decided)?;
                    self.jump_if(rhs, when, jumps)?;
                    self.bind(decided)?;
                }
            }
            _ => return None,
        }
        Some(())
    }

    // -- Program blocks -----------------------------------------------------

    /// Compile a program block. With `tail` the code ends by returning the
    /// block's value.
    fn program(&mut self, steps: &'a [ProgramStep], tail: bool) -> Option<Operand> {
        let mark = self.next;
        let result = self.allocate()?;
        let block = Block {
            result,
            unit: None,
            tail,
            returns: Vec::new(),
        };
        let outer_block = self.block.replace(block);
        let outer_loops = std::mem::take(&mut self.loops);
        let outer_base = std::mem::replace(&mut self.block_base, self.locals.len());
        if !steps.iter().any(always_yields) {
            // Nothing may yield a value, and the block is then worth zero.
            self.settle(&Operand::constant(0.0, Unit::default()), result)?;
            self.block.as_mut()?.unit = Some(Unit::default());
        }
        self.steps(steps, true)?;
        self.locals.truncate(self.block_base);
        self.block_base = outer_base;
        self.loops = outer_loops;
        let block = std::mem::replace(&mut self.block, outer_block)?;
        self.bind(block.returns)?;
        self.next = mark;
        self.allocate()?;
        Some(Operand::register(result, block.unit?))
    }

    /// Record a value of the block; all of them must have the same unit.
    fn yield_value(&mut self, operand: &Operand) -> Option<()> {
        let block = self.block.as_mut()?;
        match &block.unit {
            Some(unit) if *unit != operand.unit => return None,
            Some(_) => {}
            None => block.unit = Some(operand.unit.clone()),
        }
        let result = block.result;
        self.settle(operand, result)
    }

    fn steps(&mut self, steps: &'a [ProgramStep], wanted: bool) -> Option<()> {
        // Values that a later step always replaces need not be kept.
        let superseded_before = if wanted {
            steps.iter().rposition(always_yields).unwrap_or(0)
        } else {
            steps.len()
        };
        for (index, step) in steps.iter().enumerate() {
            let mark = self.next;
            self.steps += 1;
            self.step(step, index >= superseded_before)?;
            // Only variables outlive a step.
            let variables = self.locals[self.block_base..].iter();
            let used = variables.map(|local| usize::from(local.register) + 1);
            self.next = used.fold(mark, usize::max);
        }
        Some(())
    }

    fn step(&mut self, step: &'a ProgramStep, wanted: bool) -> Option<()> {
        match step {
            ProgramStep::LocalAssign { target, expr } => {
                let mark = self.next;
                let value = self.real(expr)?;
                match target {
                    Expr::Ident(name) => {
                        let register = self.assign(name, &value, mark)?;
                        if wanted {
                            self.yield_value(&Operand::register(register, value.unit))?;
                        }
                    }
                    Expr::Index { target, indices } => {
                        self.assign_element(target, indices, &value)?;
                        if wanted {
                            self.yield_value(&value)?;
                        }
                    }
                    _ => return None,
                }
            }
            ProgramStep::LocalDestructure { .. } => return None,
            ProgramStep::Expr(expr) => {
                let value = self.real(expr)?;
                if wanted {
                    self.yield_value(&value)?;
                } else if let Place::Register(_) = value.place {
                    let d = self.allocate()?;
                    self.settle(&value, d)?;
                }
            }
            ProgramStep::Return(expr) => {
                let value = self.real(expr)?;
                match &self.block {
                    Some(block) if !block.tail => {
                        self.yield_value(&value)?;
                        let jump = self.emit_jump(Op::Jump(0));
                        self.block.as_mut()?.returns.push(jump);
                    }
                    Some(block) => {
                        // Returning directly saves a copy, but the units of
                        // all results still have to agree.
                        if *block.unit.as_ref().unwrap_or(&value.unit) != value.unit {
                            return None;
                        }
                        self.block.as_mut()?.unit = Some(value.unit.clone());
                        let value = self.load(&value)?;
                        self.emit_jump(Op::Return(value));
                    }
                    // Leaves the loop and the block around it.
                    None => {
                        let value = value.unit.is_plain().then(|| self.load(&value)).flatten()?;
                        self.emit_jump(Op::Return(value));
                    }
                }
            }
            ProgramStep::If {
                condition,
                then_body,
                branches,
                else_body,
            } => self.conditional(
                (condition, then_body.as_slice()),
                branches,
                else_body.as_deref(),
                wanted,
            )?,
            ProgramStep::For {
                var,
                iterable,
                body,
            } => self.for_loop(var, iterable, body, wanted)?,
            ProgramStep::While { condition, body } => self.while_loop(condition, body, wanted)?,
            ProgramStep::Break | ProgramStep::Continue => {
                let leave = matches!(step, ProgramStep::Break);
                if self.loops.is_empty() {
                    // A compiled loop body running once per item.
                    if self.block.is_some() {
                        return None;
                    }
                    self.emit_jump(if leave { Op::Break } else { Op::End });
                    return Some(());
                }
                let jump = self.emit_jump(Op::Jump(0));
                let exits = self.loops.last_mut()?;
                if leave {
                    exits.breaks.push(jump);
                } else {
                    exits.continues.push(jump);
                }
            }
            ProgramStep::Try { .. } => return None,
        }
        Some(())
    }

    /// Assign a value to a variable and return the variable's register.
    fn assign(&mut self, name: &'a str, value: &Operand, mark: usize) -> Option<Reg> {
        let locals = &mut self.locals[self.block_base..];
        if let Some(local) = locals.iter_mut().rfind(|local| same_name(local.name, name)) {
            if *local.unit.get_or_insert_with(|| value.unit.clone()) != value.unit {
                return None;
            }
            local.defined = true;
            let register = local.register;
            self.settle(value, register)?;
            return Some(register);
        }
        if self.block.is_some() {
            self.next = mark;
            let register = self.allocate()?;
            self.locals.push(Local {
                name,
                register,
                unit: Some(value.unit.clone()),
                defined: true,
            });
            self.settle(value, register)?;
            return Some(register);
        }
        let Surroundings::Loop {
            scope, variables, ..
        } = &self.surroundings
        else {
            return None;
        };
        let slot = scope.position(name)?;
        if *variables[slot].as_ref()? != value.unit {
            return None;
        }
        let register = slot as Reg;
        if !self.code.written.contains(&register) {
            self.code.written.push(register);
        }
        self.settle(value, register)?;
        Some(register)
    }

    fn assign_element(
        &mut self,
        target: &'a Expr,
        indices: &'a [Expr],
        value: &Operand,
    ) -> Option<()> {
        // Blocks other than the loop's own would have to copy the array.
        let Expr::Ident(name) = target else {
            return None;
        };
        if self.block.is_some() || !value.unit.is_plain() {
            return None;
        }
        let Name::Array(array) = self.lookup(name)? else {
            return None;
        };
        if !matches!(self.arrays[usize::from(array)], ArraySource::Variable(_)) {
            return None;
        }
        let value = self.load(value)?;
        let op = match indices {
            [index] => {
                let (index, offset) = self.position(index)?;
                Op::SetElement(array, index, offset, value)
            }
            [row, col] => {
                let row = self.plain_register(row)?;
                Op::SetCell(array, row, self.plain_register(col)?, value)
            }
            _ => return None,
        };
        // Nothing that can fail should follow without need.
        self.flush();
        self.emit(op);
        Some(())
    }

    /// Reserve registers for variables that `bodies` assign first, so that
    /// every path through them uses the same ones.
    fn reserve(&mut self, bodies: &[&'a [ProgramStep]]) -> Option<()> {
        if self.block.is_none() {
            return Some(());
        }
        let mut names = Vec::new();
        for body in bodies {
            assigned_names(body, &mut names);
        }
        for name in names {
            let known = &self.locals[self.block_base..];
            if !known.iter().any(|local| same_name(local.name, name)) {
                let register = self.allocate()?;
                self.locals.push(Local {
                    name,
                    register,
                    unit: None,
                    defined: false,
                });
            }
        }
        Some(())
    }

    fn defined(&self) -> Vec<bool> {
        self.locals.iter().map(|local| local.defined).collect()
    }

    fn set_defined(&mut self, defined: &[bool]) {
        for (local, defined) in self.locals.iter_mut().zip(defined) {
            local.defined = *defined;
        }
    }

    fn conditional(
        &mut self,
        (condition, then_body): (&'a Expr, &'a [ProgramStep]),
        branches: &'a [ConditionalBranch],
        else_body: Option<&'a [ProgramStep]>,
        wanted: bool,
    ) -> Option<()> {
        let otherwise = else_body.unwrap_or_default();
        let mut bodies = vec![then_body, otherwise];
        bodies.extend(branches.iter().map(|branch| branch.body.as_slice()));
        self.reserve(&bodies)?;
        // With `also if` branches, whether one matched is only known when
        // running; a register then holds the answer.
        let chained = |branch: &ConditionalBranch| branch.kind == ConditionalBranchKind::ElseIf;
        let matched = if branches.iter().all(chained) {
            None
        } else {
            let flag = self.allocate()?;
            self.settle(&Operand::constant(0.0, Unit::default()), flag)?;
            Some(flag)
        };
        let before = self.defined();
        let mut after = else_body.map(|_| vec![true; before.len()]);
        let mut to_end = Vec::new();
        let first = (false, condition, then_body);
        let rest = branches
            .iter()
            .map(|branch| (chained(branch), &branch.condition, branch.body.as_slice()));
        for (only_if_unmatched, condition, body) in std::iter::once(first).chain(rest) {
            let mut skip = Vec::new();
            if let Some(flag) = matched
                && only_if_unmatched
            {
                skip.push(self.jump_if_flag(flag)?);
            }
            self.jump_if(condition, false, &mut skip)?;
            if let Some(flag) = matched {
                self.settle(&Operand::constant(1.0, Unit::default()), flag)?;
            }
            self.steps(body, wanted)?;
            if let Some(after) = &mut after {
                for (all, local) in after.iter_mut().zip(&self.locals) {
                    *all &= local.defined;
                }
            }
            self.set_defined(&before);
            if matched.is_none() {
                to_end.push(self.emit_jump(Op::Jump(0)));
            }
            self.bind(skip)?;
        }
        if let Some(flag) = matched {
            to_end.push(self.jump_if_flag(flag)?);
        }
        self.steps(otherwise, wanted)?;
        if let Some(after) = &mut after {
            for (all, local) in after.iter_mut().zip(&self.locals) {
                *all &= local.defined;
            }
        }
        self.bind(to_end)?;
        self.set_defined(if matched.is_none() {
            after.as_deref().unwrap_or(&before)
        } else {
            &before
        });
        Some(())
    }

    fn jump_if_flag(&mut self, flag: Reg) -> Option<usize> {
        let one = self.load(&Operand::constant(1.0, Unit::default()))?;
        Some(self.emit_jump(Op::Branch {
            op: CompareOp::Eq,
            exact: self.env.rules.exact_comparisons,
            expect: true,
            a: flag,
            b: one,
            target: 0,
        }))
    }

    /// Compile the steps of a loop body and return its exits.
    fn loop_body(&mut self, body: &'a [ProgramStep], wanted: bool) -> Option<LoopExits> {
        // The interpreter drops the values of an iteration that a `break` or
        // `continue` cuts short.
        if wanted && leaves_loop(body) {
            return None;
        }
        self.loops.push(LoopExits::default());
        self.steps(body, wanted)?;
        self.loops.pop()
    }

    fn for_loop(
        &mut self,
        var: &'a str,
        iterable: &'a Expr,
        body: &'a [ProgramStep],
        wanted: bool,
    ) -> Option<()> {
        // Recursion would have to save the state of the loop.
        let Expr::Range { start, next, end } = iterable else {
            return None;
        };
        if self.code.arity > 0 {
            return None;
        }
        self.reserve(&[body])?;
        let walk = u8::try_from(self.walks).ok()?;
        self.walks += 1;
        let mark = self.next;
        let first = self.plain_register(start)?;
        let second = match next {
            Some(next) => Some(self.plain_register(next)?),
            None => None,
        };
        let last = self.plain_register(end)?;
        self.emit(match second {
            Some(second) => Op::WalkBy {
                walk,
                first,
                second,
                last,
            },
            None => Op::Walk { walk, first, last },
        });
        let register = self.result(mark)?;
        // The loop variable hides one of the same name until the loop ends.
        self.locals.push(Local {
            name: var,
            register,
            unit: Some(Unit::default()),
            defined: true,
        });
        let before = self.defined();
        let done = self.emit_jump(Op::Next {
            walk,
            d: register,
            done: 0,
        });
        let start = self.label()?;
        self.steps += 1;
        let mut exits = self.loop_body(body, wanted)?;
        self.set_defined(&before);
        self.bind(exits.continues)?;
        self.repeat(walk, register, done, start)?;
        exits.breaks.push(done);
        self.bind(exits.breaks)?;
        let variable = (self.locals.iter()).rposition(|local| local.register == register)?;
        self.locals.remove(variable);
        Some(())
    }

    /// End a loop over a walk whose [`Op::Next`] is at `next` and whose body
    /// starts at `body`, preparing it for batches if possible.
    fn repeat(&mut self, walk: u8, variable: Reg, next: usize, body: Target) -> Option<()> {
        let steps = u16::try_from(std::mem::take(&mut self.steps)).ok()?;
        let ops = &self.code.ops[usize::from(body)..];
        if let Some(batch) = Batch::new(ops, walk, variable, steps)
            && let Ok(index) = u8::try_from(self.code.batches.len())
        {
            self.code.batches.push(batch);
            self.code.ops[next] = Op::NextBatch {
                batch: index,
                d: variable,
                done: 0,
            };
        }
        self.emit(Op::Again {
            walk,
            d: variable,
            body,
            steps,
        });
        Some(())
    }

    fn while_loop(
        &mut self,
        condition: &'a Expr,
        body: &'a [ProgramStep],
        wanted: bool,
    ) -> Option<()> {
        if self.code.arity > 0 {
            return None;
        }
        self.reserve(&[body])?;
        let before = self.defined();
        self.steps += 1;
        let mut done = Vec::new();
        self.jump_if(condition, false, &mut done)?;
        let start = self.label()?;
        let mut exits = self.loop_body(body, wanted)?;
        self.set_defined(&before);
        self.bind(exits.continues)?;
        // Testing the condition again at the end saves a jump per iteration.
        self.steps += 1;
        let mut again = Vec::new();
        self.jump_if(condition, true, &mut again)?;
        self.redirect(again, start)?;
        exits.breaks.append(&mut done);
        self.bind(exits.breaks)
    }

    /// Finish code that returns the value of `expr`.
    fn returning(mut self, expr: &'a Expr) -> Option<Compiled<'k>> {
        let result = match expr {
            Expr::Program(steps) => self.program(steps, true)?,
            _ => self.real(expr)?,
        };
        let value = self.load(&result)?;
        self.emit_jump(Op::Return(value));
        self.code.memoise = self.recursive_calls > 1;
        Some(self.finish(result.unit))
    }

    fn finish(self, unit: Unit) -> Compiled<'k> {
        Compiled {
            code: self.code,
            arrays: self.arrays,
            walks: self.walks,
            unit,
        }
    }
}

/// Names that `steps` assign in their own block.
fn assigned_names<'a>(steps: &'a [ProgramStep], names: &mut Vec<&'a str>) {
    for step in steps {
        match step {
            ProgramStep::LocalAssign {
                target: Expr::Ident(name),
                ..
            } if !names.contains(&name.as_str()) => names.push(name),
            ProgramStep::If {
                then_body,
                branches,
                else_body,
                ..
            } => {
                assigned_names(then_body, names);
                for branch in branches {
                    assigned_names(&branch.body, names);
                }
                assigned_names(else_body.as_deref().unwrap_or_default(), names);
            }
            ProgramStep::For { body, .. } | ProgramStep::While { body, .. } => {
                assigned_names(body, names);
            }
            _ => {}
        }
    }
}

/// Whether `steps` contain a `break` or `continue` of the loop around them.
fn leaves_loop(steps: &[ProgramStep]) -> bool {
    steps.iter().any(|step| match step {
        ProgramStep::Break | ProgramStep::Continue => true,
        ProgramStep::If {
            then_body,
            branches,
            else_body,
            ..
        } => {
            leaves_loop(then_body)
                || branches.iter().any(|branch| leaves_loop(&branch.body))
                || else_body.as_deref().is_some_and(leaves_loop)
        }
        _ => false,
    })
}

/// Whether `steps` contain a loop.
fn has_loop(steps: &[ProgramStep]) -> bool {
    steps.iter().any(|step| match step {
        ProgramStep::For { .. } | ProgramStep::While { .. } => true,
        ProgramStep::If {
            then_body,
            branches,
            else_body,
            ..
        } => {
            has_loop(then_body)
                || branches.iter().any(|branch| has_loop(&branch.body))
                || else_body.as_deref().is_some_and(has_loop)
        }
        _ => false,
    })
}

/// Code with a result.
struct Compiled<'k> {
    code: Code,
    arrays: Vec<ArraySource<'k>>,
    walks: usize,
    unit: Unit,
}

impl<'k> Compiled<'k> {
    fn machine(&self) -> Option<Machine<'k>> {
        let cells = self.arrays.iter().map(|source| match source {
            ArraySource::Fixed(value) => fixed_cells(value),
            ArraySource::Variable(_) => None,
        });
        Some(Machine::new(
            &self.code,
            cells.collect::<Option<_>>()?,
            self.walks,
        ))
    }
}

fn fixed_cells(value: &Value) -> Option<Cells<'_>> {
    let (data, shape) = match value {
        Value::Vector(items) => (items.as_slice(), None),
        Value::Matrix(matrix) if matrix.data.len() == matrix.rows * matrix.cols => {
            (matrix.data.as_slice(), Some((matrix.rows, matrix.cols)))
        }
        _ => return None,
    };
    Some(Cells {
        data: CellData::Fixed(data),
        shape,
    })
}

/// Run `machine` on behalf of `ctx`, charging its program budget.
fn run_charged(
    machine: &mut Machine<'_>,
    code: &Code,
    budget: Option<&ProgramBudget>,
    depth: usize,
) -> Option<Exit> {
    let mut remaining = budget.map_or(usize::MAX, |budget| budget.remaining.get());
    let stop = budget.and_then(ProgramBudget::stop_flag);
    let exit = machine.run_once(code, &mut remaining, stop, depth)?;
    if let Some(budget) = budget {
        budget.remaining.set(remaining);
    }
    Some(exit)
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
    /// Compiled form for samples in the unit of the first one.
    compiled: RefCell<Option<SampleCode<'a>>>,
}

struct SampleCode<'a> {
    unit: Unit,
    /// `None` when the source cannot be compiled.
    running: Option<(Compiled<'a>, Machine<'a>)>,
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
        Self::new(env, SampleSource::Body { var, body }, ctx)
    }

    /// Sample a one-argument user function; `ctx` must be scalar.
    pub(super) fn function(
        env: &'a Environment,
        call_name: &'a str,
        function: &'a Arc<FunctionValue>,
        ctx: &'a EvalContext<'a>,
    ) -> Self {
        let source = SampleSource::Function {
            call_name,
            function,
        };
        Self::new(env, source, ctx)
    }

    fn new(env: &'a Environment, source: SampleSource<'a>, ctx: &'a EvalContext<'a>) -> Self {
        Self {
            env,
            ctx,
            source,
            compiled: RefCell::new(None),
        }
    }

    /// Sum or multiply the values at all items of `walk`, if the compiled form
    /// of the source covers them.
    pub(super) fn fold(&self, product: bool, walk: RealWalk) -> Option<Value> {
        let finish = |mut compiler: Compiler<'a, 'a>, expr: &'a Expr| {
            compiler.walks = 1;
            let next = compiler.emit_jump(Op::Next {
                walk: 0,
                d: 0,
                done: 0,
            });
            let body = compiler.label()?;
            let value = compiler.real(expr)?;
            if product && !value.unit.is_plain() {
                return None;
            }
            let (value, unit) = (compiler.load(&value)?, value.unit);
            compiler.emit(if product {
                Op::StoreMul(1, 1, value)
            } else {
                Op::StoreAdd(1, 1, value)
            });
            compiler.repeat(0, 0, next, body)?;
            compiler.bind(vec![next])?;
            compiler.emit_jump(Op::Return(1));
            Some(compiler.finish(unit))
        };
        let compiled = self.compile_with(&Unit::default(), 2, finish)?;
        let mut machine = compiled.machine()?;
        machine.walks[0] = walk;
        machine.registers[1] = if product { 1.0 } else { 0.0 };
        match run_charged(
            &mut machine,
            &compiled.code,
            self.ctx.budget,
            self.ctx.depth,
        )? {
            Exit::Return(total) => Some(compiled.unit.value(total)),
            _ => None,
        }
    }

    fn compile(&self, unit: Unit) -> SampleCode<'a> {
        let returning = |compiler: Compiler<'a, 'a>, expr: &'a Expr| compiler.returning(expr);
        let compiled = self.compile_with(&unit, 1, returning);
        let running = compiled.and_then(|compiled| {
            let machine = compiled.machine()?;
            Some((compiled, machine))
        });
        SampleCode { unit, running }
    }

    /// Compile the source for samples with the given unit in register 0.
    #[inline(never)]
    fn compile_with(
        &self,
        unit: &Unit,
        registers: usize,
        finish: impl FnOnce(Compiler<'a, 'a>, &'a Expr) -> Option<Compiled<'a>>,
    ) -> Option<Compiled<'a>> {
        match self.source {
            SampleSource::Body { var, body } => {
                // Program locals hide calculus variables.
                let program = EvalContext {
                    program: self.ctx.program,
                    ..EvalContext::default()
                };
                let hidden = lookup_binding(var, &program).is_some();
                let surroundings = Surroundings::Body {
                    var: (!hidden).then_some(var),
                    unit: unit.clone(),
                    ctx: self.ctx,
                };
                let mut compiler = Compiler::new(self.env, surroundings, registers);
                compiler.depth = self.ctx.depth;
                finish(compiler, body)
            }
            SampleSource::Function {
                call_name,
                function,
            } => {
                check_call(function, call_name, 1, self.ctx.depth).ok()?;
                let sample = Name::Scalar(Operand::register(0, unit.clone()));
                let mut compiler = function_compiler(self.env, function, vec![sample], registers);
                compiler.depth = self.ctx.depth + 1;
                finish(compiler, &function.body)
            }
        }
    }

    /// Run the compiled form, passing the result and its unit to `finish`.
    #[inline]
    fn run<T>(
        &self,
        x: f64,
        display: Option<&str>,
        dim: Dimension,
        finish: impl FnOnce(f64, &Unit) -> Option<T>,
    ) -> Option<T> {
        // Sampling is never re-entered: compiled code does not sample.
        let mut slot = self.compiled.borrow_mut();
        let compiled = slot.get_or_insert_with(|| {
            self.compile(Unit {
                dim,
                display: display.map(Rc::from),
            })
        });
        let (code, machine) = compiled.running.as_mut()?;
        if compiled.unit.dim != dim || compiled.unit.display.as_deref() != display {
            return None;
        }
        machine.registers[0] = x;
        match run_charged(machine, &code.code, self.ctx.budget, self.ctx.depth)? {
            Exit::Return(result) => finish(result, &code.unit),
            _ => None,
        }
    }

    pub(super) fn sample(&self, sample: Value) -> Result<Value, ValueError> {
        self.env.check_stopped()?;
        let finish = |result: f64, unit: &Unit| Some(unit.value(result));
        let compiled = match &sample {
            Value::Number(Number::Real(x)) => self.run(*x, None, Dimension::DIMENSIONLESS, finish),
            Value::Quantity(quantity) => match quantity.value {
                Number::Real(x) if !quantity.is_point() => {
                    self.run(x, quantity.display.as_deref(), quantity.dim, finish)
                }
                _ => None,
            },
            _ => None,
        };
        if let Some(result) = compiled {
            return Ok(result);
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

// ---------------------------------------------------------------------------
// Functions
// ---------------------------------------------------------------------------

/// Compiler for the body of `function` with parameters in the given places.
fn function_compiler<'a, 'k: 'a>(
    env: &'k Environment,
    function: &'k Arc<FunctionValue>,
    params: Vec<Name<'k>>,
    registers: usize,
) -> Compiler<'a, 'k> {
    let surroundings = Surroundings::Function {
        function,
        params,
        recursive: false,
    };
    Compiler::new(env, surroundings, registers)
}

/// Run a self-recursive function of real numbers, called from `caller`.
#[inline(never)]
pub(super) fn call_recursive(
    env: &Environment,
    function: &Arc<FunctionValue>,
    args: &[Value],
    caller: &EvalContext<'_>,
) -> Option<Value> {
    if args.is_empty() || args.len() > MAX_PARAMS {
        return None;
    }
    call(env, function, args, caller, true)
}

/// Run a function of real scalars that contains a loop.
#[inline(never)]
pub(super) fn call_looping(
    env: &Environment,
    function: &Arc<FunctionValue>,
    args: &[Value],
    caller: &EvalContext<'_>,
) -> Option<Value> {
    match function.body.as_ref() {
        Expr::Program(steps) if has_loop(steps) => call(env, function, args, caller, false),
        _ => None,
    }
}

/// Run a program block that contains a loop and stands on its own.
#[inline(never)]
pub(super) fn run_program(
    env: &Environment,
    program: &Expr,
    ctx: &EvalContext<'_>,
) -> Option<Value> {
    let Expr::Program(steps) = program else {
        return None;
    };
    if !has_loop(steps) {
        return None;
    }
    let surroundings = Surroundings::Body {
        var: None,
        unit: Unit::default(),
        ctx,
    };
    let mut compiler = Compiler::new(env, surroundings, 0);
    compiler.depth = ctx.depth;
    let compiled = compiler.returning(program)?;
    let mut machine = compiled.machine()?;
    match run_charged(&mut machine, &compiled.code, ctx.budget, ctx.depth)? {
        Exit::Return(result) => Some(compiled.unit.value(result)),
        _ => None,
    }
}

fn call(
    env: &Environment,
    function: &Arc<FunctionValue>,
    args: &[Value],
    caller: &EvalContext<'_>,
    recursive: bool,
) -> Option<Value> {
    if args.len() > MAX_VARIABLES {
        return None;
    }
    let scalars = args.iter().map(real_scalar).collect::<Option<Vec<_>>>()?;
    if recursive && scalars.iter().any(|(_, unit)| !unit.is_plain()) {
        return None;
    }
    let param =
        |(index, (_, unit)): (usize, &(f64, Unit))| Operand::register(index as Reg, unit.clone());
    let params = scalars.iter().enumerate().map(param).map(Name::Scalar);
    let surroundings = Surroundings::Function {
        function,
        params: params.collect(),
        recursive,
    };
    let mut compiler = Compiler::new(env, surroundings, args.len());
    compiler.depth = caller.depth + 1;
    if recursive {
        compiler.code.arity = args.len();
    }
    let compiled = compiler.returning(&function.body)?;
    // The code assumes that every call returns a plain number.
    if recursive && !compiled.unit.is_plain() {
        return None;
    }
    let mut machine = compiled.machine()?;
    for (register, (value, _)) in machine.registers.iter_mut().zip(&scalars) {
        *register = *value;
    }
    match run_charged(
        &mut machine,
        &compiled.code,
        caller.budget,
        caller.depth + 1,
    )? {
        Exit::Return(result) => Some(compiled.unit.value(result)),
        _ => None,
    }
}

/// Derivative function `D(x, y)` with the state in registers.
pub(super) struct CompiledDerivative<'k> {
    code: Code,
    machine: Machine<'k>,
    /// First register of the results.
    results: usize,
}

impl<'k> CompiledDerivative<'k> {
    /// Compile `function` for a state with the given units. Several states
    /// are passed as a vector, a single one as a scalar.
    pub(super) fn new(
        env: &'k Environment,
        function: &'k Arc<FunctionValue>,
        depth: usize,
        x: &ScalarMeta,
        states: &[ScalarMeta],
    ) -> Option<Self> {
        let count = states.len();
        let components = match function.body.as_ref() {
            Expr::Vector(items) => items.as_slice(),
            scalar => std::slice::from_ref(scalar),
        };
        if count == 0 || count > MAX_VARIABLES || components.len() != count {
            return None;
        }
        // Absolute temperatures have rules of their own.
        let is_point = |meta: &&ScalarMeta| {
            (meta.display.as_deref()).is_some_and(mathcrab_units::is_affine_symbol)
        };
        if std::iter::once(x).chain(states).any(|meta| is_point(&meta)) {
            return None;
        }
        let x = Name::Scalar(Operand::register(0, Unit::of_meta(x)));
        let state = match states {
            [state] => Name::Scalar(Operand::register(1, Unit::of_meta(state))),
            _ => Name::Registers(1, states.iter().map(Unit::of_meta).collect()),
        };
        let results = 1 + count;
        let mut compiler = function_compiler(env, function, vec![x, state], results + count);
        compiler.depth = depth + 1;
        for (index, component) in components.iter().enumerate() {
            let mark = compiler.next;
            let value = compiler.real(component)?;
            compiler.settle(&value, (results + index) as Reg)?;
            compiler.next = mark;
        }
        compiler.emit_jump(Op::End);
        let compiled = compiler.finish(Unit::default());
        let machine = compiled.machine()?;
        Some(Self {
            code: compiled.code,
            machine,
            results,
        })
    }

    #[inline]
    pub(super) fn eval(
        &mut self,
        x: f64,
        y: &[f64],
        out: &mut [f64],
        budget: Option<&ProgramBudget>,
    ) -> Option<()> {
        let registers = &mut self.machine.registers;
        registers[0] = x + 0.0;
        let mut finite = x.is_finite();
        for (register, state) in registers[1..self.results].iter_mut().zip(y) {
            finite &= state.is_finite();
            *register = state + 0.0;
        }
        if !finite || y.len() + 1 != self.results || out.len() != y.len() {
            return None;
        }
        run_charged(&mut self.machine, &self.code, budget, 0)?;
        out.copy_from_slice(&self.machine.registers[self.results..][..y.len()]);
        Some(())
    }
}

// ---------------------------------------------------------------------------
// Loops
// ---------------------------------------------------------------------------

/// How a compiled loop ended.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum LoopEnd {
    /// There is no further item.
    Finished,
    /// The loop was left with `break`.
    Left,
    Return(f64),
    /// The interpreter has to run the iteration for the last item loaded.
    Unfinished,
}

/// Loop body running on registers instead of scope variables.
///
/// While it runs the scope's variables are stale or missing; `run` writes them
/// back before it returns.
pub(super) struct CompiledLoop<'k> {
    code: Code,
    machine: Machine<'k>,
    /// Register of the loop variable.
    variable: Option<Reg>,
    units: Vec<Option<Unit>>,
    /// Slot of every array taken from the scope, by array index.
    taken: Vec<Option<usize>>,
}

impl<'k> CompiledLoop<'k> {
    /// Compile a loop whose variables all have their first value already.
    pub(super) fn new<'a>(
        env: &'k Environment,
        variable: Option<&str>,
        condition: Option<&'a Expr>,
        body: &'a [ProgramStep],
        scope: &'a mut ProgramScope<'_>,
        ctx: &'a EvalContext<'k>,
    ) -> Option<Self>
    where
        'k: 'a,
    {
        if scope.vars.len() > MAX_VARIABLES {
            return None;
        }
        let scalars = scope.vars.iter().map(|local| real_scalar(&local.value));
        let (values, units): (Vec<_>, Vec<_>) = scalars
            .map(|scalar| match scalar {
                Some((value, unit)) => (value, Some(unit)),
                None => (0.0, None),
            })
            .unzip();
        let variable = match variable {
            Some(name) => {
                let slot = scope.position(name)?;
                units[slot].as_ref().filter(|unit| unit.is_plain())?;
                Some(slot as Reg)
            }
            None => None,
        };
        let shared: &'a ProgramScope<'_> = scope;
        let surroundings = Surroundings::Loop {
            scope: shared,
            variables: units.clone(),
            ctx,
        };
        let mut compiler = Compiler::new(env, surroundings, values.len());
        compiler.depth = ctx.depth;
        compiler.steps = 1;
        if let Some(condition) = condition {
            let mut holds = Vec::new();
            compiler.jump_if(condition, true, &mut holds)?;
            compiler.emit_jump(Op::Break);
            compiler.bind(holds)?;
        }
        compiler.steps(body, false)?;
        compiler.emit_jump(Op::End);
        let assigns = |op: &&Op| matches!(op, Op::SetElement(..) | Op::SetCell(..));
        let ops = &compiler.code.ops;
        compiler.code.assigns_last = ops.iter().filter(assigns).count() == 1
            && ops.iter().rev().nth(1).as_ref().is_some_and(assigns);
        let (code, arrays, walks) = (compiler.code, compiler.arrays, compiler.walks);
        let mut cells = Vec::with_capacity(arrays.len());
        let mut taken = Vec::with_capacity(arrays.len());
        for source in arrays {
            taken.push(match source {
                ArraySource::Fixed(value) => {
                    cells.push(fixed_cells(value)?);
                    None
                }
                ArraySource::Variable(slot) => {
                    cells.push(Cells {
                        data: CellData::Owned(Vec::new()),
                        shape: None,
                    });
                    Some(slot)
                }
            });
        }
        let mut machine = Machine::new(&code, cells, walks);
        machine.registers[..values.len()].copy_from_slice(&values);
        Some(Self {
            code,
            machine,
            variable,
            units,
            taken,
        })
    }

    /// Whether every array assigned by element holds scalars only, which the
    /// interpreter checks on the first assignment.
    fn arrays_are_valid(taken: &[Option<usize>], scope: &mut ProgramScope<'_>) -> bool {
        taken.iter().flatten().all(|slot| {
            let local = &mut scope.vars[*slot];
            let valid = local.scalar_elements
                || match &local.value {
                    Value::Vector(items) => items.iter().all(is_scalar_element),
                    Value::Matrix(matrix) => {
                        matrix.data.len() == matrix.rows * matrix.cols
                            && matrix.data.iter().all(is_scalar_element)
                    }
                    _ => false,
                };
            local.scalar_elements = valid;
            valid
        })
    }

    /// Run the loop from `first` on. `next` loads the following item and
    /// returns `None` when the compiled code has to stop.
    #[inline(never)]
    pub(super) fn run(
        &mut self,
        first: f64,
        next: impl FnMut() -> Option<f64>,
        scope: &mut ProgramScope<'_>,
        budget: Option<&ProgramBudget>,
    ) -> LoopEnd {
        if !Self::arrays_are_valid(&self.taken, scope) {
            return LoopEnd::Unfinished;
        }
        for (cells, slot) in self.machine.arrays.iter_mut().zip(&self.taken) {
            let Some(slot) = slot else { continue };
            let (data, shape) = match &mut scope.vars[*slot].value {
                Value::Vector(items) => (std::mem::take(items), None),
                Value::Matrix(matrix) => (
                    std::mem::take(&mut matrix.data),
                    Some((matrix.rows, matrix.cols)),
                ),
                _ => continue,
            };
            *cells = Cells {
                data: CellData::Owned(data),
                shape,
            };
        }
        let mut remaining = budget.map_or(usize::MAX, |budget| budget.remaining.get());
        let exit = self.machine.run_items(
            &self.code,
            &mut remaining,
            budget.and_then(ProgramBudget::stop_flag),
            self.variable,
            first,
            next,
        );
        if let Some(budget) = budget {
            budget.remaining.set(remaining);
        }
        for (cells, slot) in self.machine.arrays.iter_mut().zip(&self.taken) {
            let Some(slot) = slot else { continue };
            let CellData::Owned(data) = &mut cells.data else {
                continue;
            };
            match &mut scope.vars[*slot].value {
                Value::Vector(items) => *items = std::mem::take(data),
                Value::Matrix(matrix) => matrix.data = std::mem::take(data),
                _ => {}
            }
        }
        for register in self.code.written.iter().chain(&self.variable) {
            let slot = usize::from(*register);
            if let Some(unit) = &self.units[slot] {
                scope.vars[slot].value = unit.value(self.machine.registers[slot]);
            }
        }
        match exit {
            Some(Exit::End) => LoopEnd::Finished,
            Some(Exit::Break) => LoopEnd::Left,
            Some(Exit::Return(value)) => LoopEnd::Return(value),
            None => LoopEnd::Unfinished,
        }
    }
}
