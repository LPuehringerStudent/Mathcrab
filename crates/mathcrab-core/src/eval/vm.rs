//! Register machine for real arithmetic.
//!
//! [`super::compiled`] translates expressions and program steps into a flat
//! list of [`Op`]s over a file of `f64` registers, which [`Machine::run`]
//! executes without recursion or allocation.
//!
//! Every outcome other than a finite real result, including each error, ends
//! the run with `None`; the caller then repeats the work with the full
//! evaluator. That makes it unnecessary to check each intermediate result: an
//! overflow stays infinite or turns into a NaN until a value *escapes* into a
//! variable, comparison, index, function or result, and only those places
//! check. The one operation that could hide an overflow, dividing by it,
//! checks as well. The same places turn negative zero into the canonical one.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::ast::CompareOp;
use crate::hash::FastHash;
use crate::linalg::MAX_MATRIX_LEN;
use crate::numeric::{Number, checked_rem};
use crate::ops::compare_reals;
use crate::value::{MAX_CALL_DEPTH, RealWalk, Value};

use super::lanes::{Batch, Lane};
use super::quick::array_position;

/// Number of registers; any [`Reg`] is a valid index.
pub(super) const REGISTERS: usize = 256;
/// Index of a register.
pub(super) type Reg = u8;
/// Most parameters a recursive function can have.
pub(super) const MAX_PARAMS: usize = 4;

/// Function of one real number that returns NaN where it has no real value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kernel {
    Sin,
    Cos,
    Tan,
    Exp,
    Ln,
    Sqrt,
    Abs,
    Asin,
    Acos,
    Atan,
    Sinh,
    Cosh,
    Tanh,
    Erf,
    Gamma,
    J0,
}

impl Kernel {
    /// Kernel of a builtin under its usual spellings.
    #[inline]
    pub(super) fn named(name: &str) -> Option<Self> {
        Some(match name.as_bytes() {
            [b's', b'i', b'n'] => Self::Sin,
            [b'c', b'o', b's'] => Self::Cos,
            [b't', b'a', b'n'] => Self::Tan,
            [b'e', b'x', b'p'] => Self::Exp,
            [b'l', b'n'] => Self::Ln,
            [b's', b'q', b'r', b't'] => Self::Sqrt,
            [b'a', b'b', b's'] => Self::Abs,
            [b'a', b's', b'i', b'n'] => Self::Asin,
            [b'a', b'c', b'o', b's'] => Self::Acos,
            [b'a', b't', b'a', b'n'] => Self::Atan,
            [b's', b'i', b'n', b'h'] => Self::Sinh,
            [b'c', b'o', b's', b'h'] => Self::Cosh,
            [b't', b'a', b'n', b'h'] => Self::Tanh,
            [b'e', b'r', b'f'] => Self::Erf,
            [b'J' | b'j', b'0'] => Self::J0,
            _ if matches!(name, "Gamma" | "gamma" | "Γ") => Self::Gamma,
            _ => return None,
        })
    }

    /// Value at a finite argument with canonical zero.
    #[inline]
    pub(super) fn apply(self, x: f64) -> f64 {
        match self {
            Self::Sin => x.sin(),
            Self::Cos => x.cos(),
            Self::Tan => x.tan(),
            Self::Exp => x.exp(),
            // Zero and negative arguments are an error or complex.
            Self::Ln if x == 0.0 => f64::NAN,
            Self::Ln => x.ln(),
            Self::Sqrt => x.sqrt(),
            Self::Abs => x.abs(),
            Self::Asin => x.asin(),
            Self::Acos => x.acos(),
            Self::Atan => x.atan(),
            Self::Sinh => x.sinh(),
            Self::Cosh => x.cosh(),
            Self::Tanh => x.tanh(),
            Self::Erf => crate::stdlib::special::erf_real(x).unwrap_or(f64::NAN),
            Self::Gamma => crate::stdlib::special::gamma_real(x).unwrap_or(f64::NAN),
            Self::J0 => crate::stdlib::bessel::j0_real(x).unwrap_or(f64::NAN),
        }
    }
}

impl Kernel {
    /// [`Self::apply`] to many finite arguments.
    pub(super) fn apply_all(self, arguments: &[f64], out: &mut [f64]) {
        macro_rules! apply_each {
            ($($kernel:ident)*) => {
                match self {
                    // Every arm is a loop of its own over a known kernel.
                    $(Self::$kernel => {
                        for (slot, x) in out.iter_mut().zip(arguments) {
                            *slot = Self::$kernel.apply(x + 0.0);
                        }
                    })*
                }
            };
        }
        apply_each!(
            Sin Cos Tan Exp Ln Sqrt Abs Asin Acos Atan Sinh Cosh Tanh Erf Gamma J0
        );
    }
}

/// `base ^ exponent` for finite operands, NaN where it is not a real number.
#[inline]
pub(super) fn power(base: f64, exponent: f64) -> f64 {
    if exponent == 2.0 {
        return bounded_power(base * base);
    }
    match Number::Real(base).checked_pow(Number::Real(exponent)) {
        Ok(Number::Real(x)) => x,
        _ => f64::NAN,
    }
}

/// Powers above Mathcad's limit are overflows.
#[inline]
fn bounded_power(x: f64) -> f64 {
    if x <= 1e307 { x } else { f64::NAN }
}

/// Position in the code, small enough to keep every [`Op`] at eight bytes.
pub(super) type Target = u16;

/// One instruction. The first register is the destination, if there is one.
#[derive(Clone, Copy, Debug)]
pub(super) enum Op {
    Add(Reg, Reg, Reg),
    Sub(Reg, Reg, Reg),
    Mul(Reg, Reg, Reg),
    Div(Reg, Reg, Reg),
    /// `d = a * b + c`, rounding twice.
    MulAdd(Reg, Reg, Reg, Reg),
    Pow(Reg, Reg, Reg),
    Square(Reg, Reg),
    Rem(Reg, Reg, Reg),
    Neg(Reg, Reg),
    /// Copy without the checks of [`Op::Store`].
    Copy(Reg, Reg),
    /// Copy a value into a variable. This and the following variants of
    /// arithmetic check the result.
    Store(Reg, Reg),
    StoreAdd(Reg, Reg, Reg),
    StoreSub(Reg, Reg, Reg),
    StoreMul(Reg, Reg, Reg),
    StoreDiv(Reg, Reg, Reg),
    StoreMulAdd(Reg, Reg, Reg, Reg),
    Call(Kernel, Reg, Reg),
    /// Element `d = array[i + offset]` of a vector.
    Element(Reg, u8, Reg, i8),
    /// Cell `d = array[row, col]` of a matrix.
    Cell(Reg, u8, Reg, Reg),
    /// `d = registers[base + i]` for `i` below a length.
    Pick {
        d: Reg,
        base: Reg,
        len: u8,
        index: Reg,
    },
    /// `array[i + offset] = value`.
    SetElement(u8, Reg, i8, Reg),
    /// `array[row, col] = value`.
    SetCell(u8, Reg, Reg, Reg),
    /// Account for program steps.
    Steps(u32),
    Jump(Target),
    /// Jump when the comparison yields `expect`.
    Branch {
        op: CompareOp,
        /// Without tolerance.
        exact: bool,
        expect: bool,
        a: Reg,
        b: Reg,
        target: Target,
    },
    /// Start walking `first..last` with an implied step of ±1.
    Walk {
        walk: u8,
        first: Reg,
        last: Reg,
    },
    /// Start walking `first, second..last`.
    WalkBy {
        walk: u8,
        first: Reg,
        second: Reg,
        last: Reg,
    },
    /// Take the next element of a walk, or jump when there is none.
    Next {
        walk: u8,
        d: Reg,
        done: Target,
    },
    /// [`Op::Next`] in front of a body that can run in batches. When all
    /// iterations are done that way, the loop is over.
    NextBatch {
        batch: u8,
        d: Reg,
        done: Target,
    },
    /// Take the next element of a walk and jump back to the start of the loop
    /// body, or continue when there is none. The steps belong to the
    /// iteration that ends here.
    Again {
        walk: u8,
        d: Reg,
        body: Target,
        steps: u16,
    },
    /// Call the function itself with arguments from `args` on, preserving the
    /// registers below `args`.
    Recurse {
        d: Reg,
        args: Reg,
    },
    Return(Reg),
    /// Leave the surrounding loop.
    Break,
    /// The end of the code: commit and continue with the next item, if any.
    End,
}

/// Array operand.
#[derive(Debug)]
pub(super) struct Cells<'k> {
    pub data: CellData<'k>,
    /// Shape of a matrix; `None` for vectors.
    pub shape: Option<(usize, usize)>,
}

#[derive(Debug)]
pub(super) enum CellData<'k> {
    Fixed(&'k [Value]),
    /// Array taken from a program scope while a loop runs.
    Owned(Vec<Value>),
}

impl Cells<'_> {
    #[inline]
    fn values(&self) -> &[Value] {
        match &self.data {
            CellData::Fixed(values) => values,
            CellData::Owned(values) => values,
        }
    }

    #[inline]
    pub(super) fn real(&self, offset: usize) -> Option<f64> {
        match self.values().get(offset)? {
            Value::Number(Number::Real(x)) => Some(*x),
            _ => None,
        }
    }

    #[inline]
    pub(super) fn offset(&self, row: usize, col: usize) -> Option<usize> {
        let (rows, cols) = self.shape?;
        (row < rows && col < cols).then(|| row * cols + col)
    }
}

/// Compiled code together with what it refers to.
#[derive(Debug, Default)]
pub(super) struct Code {
    pub ops: Vec<Op>,
    pub constants: Vec<f64>,
    /// Loop bodies for [`Op::NextBatch`].
    pub batches: Vec<Batch>,
    /// Zero-based position of index 0.
    pub origin: i64,
    /// Variables an iteration can change, to be restored if it fails.
    pub written: Vec<Reg>,
    /// Number of parameters when the code calls itself, otherwise zero.
    pub arity: usize,
    /// Calls that a level of recursion makes on top of its own.
    pub helper_depth: usize,
    /// The code calls itself more than once and may repeat arguments.
    pub memoise: bool,
    /// The only array assignment is the last thing an iteration does, so there
    /// is never one to take back.
    pub assigns_last: bool,
}

/// Register that holds a constant.
#[inline]
pub(super) fn constant_register(index: usize) -> Reg {
    (REGISTERS - 1 - index) as Reg
}

/// How a run ended.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Exit {
    End,
    Break,
    Return(f64),
}

/// How to take back one array assignment.
#[derive(Debug)]
enum Undo {
    Element {
        array: usize,
        offset: usize,
        previous: f64,
    },
    Appended {
        array: usize,
    },
}

/// Suspended call of a recursive function.
#[derive(Debug)]
struct Frame {
    /// Where to continue, and where to put the result.
    pc: usize,
    d: Reg,
    /// Number of registers saved on the stack.
    saved: usize,
    /// Budget when the call started.
    remaining: usize,
    /// Deepest call seen before this one.
    deepest: usize,
    arguments: [f64; MAX_PARAMS],
}

/// Remembered result of a recursive call.
#[derive(Debug, Clone, Copy)]
struct Memo {
    value: f64,
    /// Program steps the call took.
    steps: usize,
    /// Levels of calls below this one.
    height: usize,
}

/// Results of earlier recursive calls.
///
/// Compiled functions are pure, so equal arguments give equal results. The
/// steps and depth of the remembered call still count against the limits,
/// which keeps them independent of this table.
#[derive(Debug, Default)]
struct Memory {
    results: HashMap<[u64; MAX_PARAMS], Memo, FastHash>,
    lookups: usize,
    hits: usize,
}

impl Memory {
    const MAX_ENTRIES: usize = 1 << 16;

    /// False once a sample of calls has hardly ever repeated arguments.
    #[inline]
    fn useful(&self) -> bool {
        self.lookups < 1024 || self.hits * 16 >= self.lookups
    }

    #[inline]
    fn get(&mut self, key: &[f64; MAX_PARAMS]) -> Option<Memo> {
        self.lookups += 1;
        let memo = self.results.get(&key.map(f64::to_bits)).copied();
        self.hits += usize::from(memo.is_some());
        memo
    }

    #[inline]
    fn insert(&mut self, key: &[f64; MAX_PARAMS], memo: Memo) {
        if self.results.len() < Self::MAX_ENTRIES {
            self.results.insert(key.map(f64::to_bits), memo);
        }
    }
}

/// Registers and arrays of running code.
#[derive(Debug)]
pub(super) struct Machine<'k> {
    pub registers: Box<[f64; REGISTERS]>,
    pub arrays: Vec<Cells<'k>>,
    pub walks: Vec<RealWalk>,
    lanes: Vec<Lane>,
    undo: Vec<Undo>,
    /// Values of the written registers before the current iteration.
    checkpoint: Vec<f64>,
}

/// Canonicalise negative zero and reject non-finite values.
#[inline(always)]
fn escape(x: f64) -> Option<f64> {
    if x.is_finite() { Some(x + 0.0) } else { None }
}

impl<'k> Machine<'k> {
    #[inline(never)]
    pub(super) fn new(code: &Code, arrays: Vec<Cells<'k>>, walks: usize) -> Self {
        let mut registers: Box<[f64; REGISTERS]> = Box::new([0.0; REGISTERS]);
        for (index, value) in code.constants.iter().enumerate() {
            registers[usize::from(constant_register(index))] = *value;
        }
        Self {
            registers,
            arrays,
            walks: vec![RealWalk::default(); walks],
            lanes: Vec::new(),
            undo: Vec::new(),
            checkpoint: vec![0.0; code.written.len()],
        }
    }

    /// Remember the state that [`Self::roll_back`] returns to.
    #[inline(always)]
    fn commit(&mut self, code: &Code) {
        for (value, register) in self.checkpoint.iter_mut().zip(&code.written) {
            *value = self.registers[usize::from(*register)];
        }
        if !self.undo.is_empty() {
            self.undo.clear();
        }
    }

    /// Return to the start of the iteration that failed.
    #[inline(never)]
    fn roll_back(&mut self, code: &Code) {
        for (value, register) in self.checkpoint.iter().zip(&code.written) {
            self.registers[usize::from(*register)] = *value;
        }
        while let Some(undo) = self.undo.pop() {
            match undo {
                Undo::Element {
                    array,
                    offset,
                    previous,
                } => {
                    if let CellData::Owned(values) = &mut self.arrays[array].data {
                        values[offset] = Value::Number(Number::Real(previous));
                    }
                }
                Undo::Appended { array } => {
                    if let CellData::Owned(values) = &mut self.arrays[array].data {
                        values.pop();
                    }
                }
            }
        }
    }

    /// Run code that neither loops over items nor assigns array elements.
    #[inline]
    pub(super) fn run_once(
        &mut self,
        code: &Code,
        remaining: &mut usize,
        stop: Option<&AtomicBool>,
        depth: usize,
    ) -> Option<Exit> {
        if code.arity > 0 {
            self.execute::<true>(code, remaining, stop, depth, &mut || None)
        } else {
            self.execute::<false>(code, remaining, stop, depth, &mut || None)
        }
    }

    /// Run the code once per item, calling `next` to load the next one. It
    /// returns false when there is no further item.
    ///
    /// On `None` everything is as it was after the last completed iteration,
    /// including the budget.
    pub(super) fn run_items(
        &mut self,
        code: &Code,
        remaining: &mut usize,
        stop: Option<&AtomicBool>,
        variable: Option<Reg>,
        first: f64,
        mut next: impl FnMut() -> Option<f64>,
    ) -> Option<Exit> {
        self.commit(code);
        if let Some(variable) = variable {
            self.registers[usize::from(variable)] = first;
        }
        let mut load = || next().map(|item| (variable, item));
        let exit = self.execute::<false>(code, remaining, stop, 0, &mut load);
        if exit.is_none() {
            self.roll_back(code);
        }
        exit
    }

    /// The interpreter loop. `RECURSIVE` enables [`Op::Recurse`], whose state
    /// would otherwise burden all other code.
    #[inline(always)]
    fn execute<const RECURSIVE: bool>(
        &mut self,
        code: &Code,
        budget: &mut usize,
        stop: Option<&AtomicBool>,
        depth: usize,
        next: &mut impl FnMut() -> Option<(Option<Reg>, f64)>,
    ) -> Option<Exit> {
        let ops = code.ops.as_slice();
        let mut remaining = *budget;
        // Leaving the code hands over to the interpreter, which reports the stop.
        let stopped = || stop.is_some_and(|stop| stop.load(Ordering::Relaxed));
        let mut pc = 0;
        // Only recursive code uses these.
        let mut depth = depth;
        let mut deepest = depth;
        let mut frames: Vec<Frame> = Vec::new();
        let mut saved: Vec<f64> = Vec::new();
        let mut memory = Memory::default();
        macro_rules! r {
            ($register:expr) => {
                self.registers[usize::from($register)]
            };
        }
        macro_rules! checked {
            ($register:expr, $value:expr) => {{
                let value: f64 = $value;
                if !value.is_finite() {
                    return None;
                }
                r!($register) = value + 0.0;
            }};
        }
        loop {
            let op = *ops.get(pc)?;
            pc += 1;
            match op {
                Op::Add(d, a, b) => r!(d) = r!(a) + r!(b),
                Op::Sub(d, a, b) => r!(d) = r!(a) - r!(b),
                Op::Mul(d, a, b) => r!(d) = r!(a) * r!(b),
                Op::Div(d, a, b) => {
                    let divisor = r!(b);
                    if divisor == 0.0 || !divisor.is_finite() {
                        return None;
                    }
                    r!(d) = r!(a) / divisor;
                }
                Op::MulAdd(d, a, b, c) => r!(d) = r!(a) * r!(b) + r!(c),
                Op::Pow(d, a, b) => r!(d) = power(escape(r!(a))?, escape(r!(b))?),
                Op::Square(d, a) => r!(d) = bounded_power(r!(a) * r!(a)),
                Op::Rem(d, a, b) => {
                    r!(d) = checked_rem(escape(r!(a))?, escape(r!(b))?).ok()?;
                }
                Op::Neg(d, a) => r!(d) = 0.0 - r!(a),
                Op::Copy(d, a) => r!(d) = r!(a),
                Op::Store(d, a) => checked!(d, r!(a)),
                Op::StoreAdd(d, a, b) => checked!(d, r!(a) + r!(b)),
                Op::StoreSub(d, a, b) => checked!(d, r!(a) - r!(b)),
                Op::StoreMul(d, a, b) => checked!(d, r!(a) * r!(b)),
                Op::StoreDiv(d, a, b) => {
                    let divisor = r!(b);
                    if divisor == 0.0 || !divisor.is_finite() {
                        return None;
                    }
                    checked!(d, r!(a) / divisor);
                }
                Op::StoreMulAdd(d, a, b, c) => checked!(d, r!(a) * r!(b) + r!(c)),
                Op::Call(kernel, d, a) => r!(d) = kernel.apply(escape(r!(a))?),
                Op::Element(d, array, index, offset) => {
                    let origin = code.origin - i64::from(offset);
                    let position = array_position(r!(index), origin)?;
                    let cells = self.arrays.get(usize::from(array))?;
                    r!(d) = cells.real(position)?;
                }
                Op::Cell(d, array, row, col) => {
                    let row = array_position(r!(row), code.origin)?;
                    let col = array_position(r!(col), code.origin)?;
                    let cells = self.arrays.get(usize::from(array))?;
                    r!(d) = cells.real(cells.offset(row, col)?)?;
                }
                Op::Pick {
                    d,
                    base,
                    len,
                    index,
                } => {
                    let position = array_position(r!(index), code.origin)?;
                    if position >= usize::from(len) {
                        return None;
                    }
                    r!(d) = *self.registers.get(usize::from(base) + position)?;
                }
                Op::SetElement(array, index, offset, value) => {
                    let value = escape(r!(value))?;
                    let origin = code.origin - i64::from(offset);
                    let position = array_position(r!(index), origin)?;
                    self.set_element(code, usize::from(array), position, value)?;
                }
                Op::SetCell(array, row, col, value) => {
                    let value = escape(r!(value))?;
                    let row = array_position(r!(row), code.origin)?;
                    let col = array_position(r!(col), code.origin)?;
                    let array = usize::from(array);
                    let offset = self.arrays.get(array)?.offset(row, col)?;
                    self.set_element(code, array, offset, value)?;
                }
                Op::Steps(count) => remaining = remaining.checked_sub(count as usize)?,
                Op::Jump(target) => pc = usize::from(target),
                Op::Branch {
                    op,
                    exact,
                    expect,
                    a,
                    b,
                    target,
                } => {
                    let (a, b) = (r!(a), r!(b));
                    if !a.is_finite() || !b.is_finite() {
                        return None;
                    }
                    if compare_reals(op, a, b, exact) == expect {
                        pc = usize::from(target);
                    }
                }
                Op::Walk { walk, first, last } => {
                    let (first, last) = (escape(r!(first))?, escape(r!(last))?);
                    let step = if last >= first { 1.0 } else { -1.0 };
                    *self.walks.get_mut(usize::from(walk))? = RealWalk::new(first, step, last)?;
                }
                Op::WalkBy {
                    walk,
                    first,
                    second,
                    last,
                } => {
                    let (first, last) = (escape(r!(first))?, escape(r!(last))?);
                    let step = escape(r!(second))? - first;
                    *self.walks.get_mut(usize::from(walk))? = RealWalk::new(first, step, last)?;
                }
                Op::Next { walk, d, done } => {
                    if stopped() {
                        return None;
                    }
                    match self.walks.get_mut(usize::from(walk))?.next() {
                        Some(item) => r!(d) = item,
                        None => pc = usize::from(done),
                    }
                }
                Op::NextBatch { batch, d, done } => {
                    if stopped() {
                        return None;
                    }
                    pc = match self.run_batches(code, batch, d, &mut remaining)? {
                        true => usize::from(done),
                        false => pc,
                    };
                }
                Op::Again {
                    walk,
                    d,
                    body,
                    steps,
                } => {
                    remaining = remaining.checked_sub(usize::from(steps))?;
                    if let Some(item) = self.walks.get_mut(usize::from(walk))?.next() {
                        r!(d) = item;
                        pc = usize::from(body);
                    }
                }
                Op::Recurse { .. } if !RECURSIVE => return None,
                Op::Recurse { d, args } => {
                    let base = usize::from(args);
                    let mut arguments = [0.0; MAX_PARAMS];
                    for (index, slot) in arguments.iter_mut().enumerate().take(code.arity) {
                        *slot = escape(*self.registers.get(base + index)?)?;
                    }
                    if depth + 1 + code.helper_depth > MAX_CALL_DEPTH {
                        return None;
                    }
                    if code.memoise
                        && memory.useful()
                        && let Some(memo) = memory.get(&arguments)
                        // Close to a limit the call has to run for real.
                        && memo.steps <= remaining
                        && depth + 1 + memo.height + code.helper_depth <= MAX_CALL_DEPTH
                    {
                        remaining -= memo.steps;
                        deepest = deepest.max(depth + 1 + memo.height);
                        r!(d) = memo.value;
                        continue;
                    }
                    saved.extend_from_slice(self.registers.get(..base)?);
                    frames.push(Frame {
                        pc,
                        d,
                        saved: base,
                        remaining,
                        deepest,
                        arguments,
                    });
                    depth += 1;
                    deepest = depth;
                    for (register, argument) in self.registers.iter_mut().zip(arguments) {
                        *register = argument;
                    }
                    pc = 0;
                }
                Op::Return(value) => {
                    let value = escape(r!(value))?;
                    if !RECURSIVE {
                        *budget = remaining;
                        return Some(Exit::Return(value));
                    }
                    let Some(frame) = frames.pop() else {
                        *budget = remaining;
                        return Some(Exit::Return(value));
                    };
                    if code.memoise && memory.useful() {
                        let memo = Memo {
                            value,
                            steps: frame.remaining - remaining,
                            height: deepest - depth,
                        };
                        memory.insert(&frame.arguments, memo);
                    }
                    let rest = saved.len() - frame.saved;
                    self.registers
                        .get_mut(..frame.saved)?
                        .copy_from_slice(&saved[rest..]);
                    saved.truncate(rest);
                    depth -= 1;
                    deepest = deepest.max(frame.deepest);
                    r!(frame.d) = value;
                    pc = frame.pc;
                }
                Op::Break => {
                    *budget = remaining;
                    return Some(Exit::Break);
                }
                Op::End => {
                    *budget = remaining;
                    let Some((variable, item)) = next() else {
                        return Some(Exit::End);
                    };
                    self.commit(code);
                    if let Some(variable) = variable {
                        r!(variable) = item;
                    }
                    pc = 0;
                }
            }
        }
    }

    /// Run a loop in batches. If that does not finish it, load the next item
    /// and return false.
    #[inline(never)]
    fn run_batches(
        &mut self,
        code: &Code,
        batch: u8,
        d: Reg,
        remaining: &mut usize,
    ) -> Option<bool> {
        let batch = code.batches.get(usize::from(batch))?;
        let walk = self.walks.get_mut(usize::from(batch.walk))?;
        if self.lanes.len() < batch.lane_count() {
            self.lanes.resize(batch.lane_count(), [0.0; _]);
        }
        let finished = batch.run(
            &mut self.registers,
            &mut self.lanes,
            &self.arrays,
            code.origin,
            walk,
            remaining,
        );
        if finished {
            return Some(true);
        }
        self.registers[usize::from(d)] = walk.next()?;
        Some(false)
    }

    /// Overwrite a real array element, or append one directly after the end of
    /// a vector. Other growth is left to the interpreter.
    #[inline(always)]
    fn set_element(&mut self, code: &Code, array: usize, offset: usize, value: f64) -> Option<()> {
        let cells = self.arrays.get_mut(array)?;
        let CellData::Owned(values) = &mut cells.data else {
            return None;
        };
        if let Some(element) = values.get_mut(offset) {
            let Value::Number(Number::Real(element)) = element else {
                return None;
            };
            if !code.assigns_last {
                self.undo.push(Undo::Element {
                    array,
                    offset,
                    previous: *element,
                });
            }
            *element = value;
            return Some(());
        }
        if cells.shape.is_some() || offset != values.len() || offset >= MAX_MATRIX_LEN {
            return None;
        }
        values.push(Value::Number(Number::Real(value)));
        if !code.assigns_last {
            self.undo.push(Undo::Appended { array });
        }
        Some(())
    }
}
