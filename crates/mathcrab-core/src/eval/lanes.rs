//! Batched execution of simple counting loops.
//!
//! The body of a loop such as `for k in 1..n { s ← s + k / (k + 1) }` is a
//! straight line in which the iterations only meet in running sums and
//! products. [`Batch`] runs each instruction of such a body for up to
//! [`LANES`] iterations at once, which spreads the cost of decoding it and
//! lets the processor's vector unit do the arithmetic. Running sums still add
//! their terms one after the other, so results are the same to the last bit.
//!
//! A batch either completes or changes nothing; [`super::vm`] then runs the
//! iterations one by one.

use crate::numeric::checked_rem;
use crate::value::RealWalk;

use super::quick::array_position;
use super::vm::{Cells, Kernel, Op, REGISTERS, Reg, power};

/// Iterations per batch.
const LANES: usize = 64;

/// Values of one register in all iterations of a batch.
pub(super) type Lane = [f64; LANES];

/// Index of a [`Lane`]: the loop variable, then the inputs, then the result of
/// every operation.
type Index = u16;

#[derive(Clone, Copy, Debug)]
enum LaneOp {
    Add(Index, Index),
    Sub(Index, Index),
    Mul(Index, Index),
    Div(Index, Index),
    MulAdd(Index, Index, Index),
    Pow(Index, Index),
    Square(Index),
    Rem(Index, Index),
    Neg(Index),
    Copy(Index),
    Call(Kernel, Index),
    Element(u8, Index, i8),
    Cell(u8, Index, Index),
}

/// Operation that carries a register from one iteration to the next.
#[derive(Clone, Copy, Debug)]
enum Reduction {
    Add,
    Sub,
    Mul,
}

/// Loop body in batched form.
#[derive(Debug)]
pub(super) struct Batch {
    pub walk: u8,
    /// Program steps per iteration.
    steps: usize,
    /// Registers the body only reads.
    inputs: Vec<Reg>,
    /// Operations, and whether their results have to be finite.
    ops: Vec<(LaneOp, bool)>,
    reductions: Vec<(Reg, Reduction, Index)>,
    /// Registers the body assigns, with their final lanes.
    outputs: Vec<(Reg, Index)>,
}

/// Marks indices of operation results until the number of inputs is known.
const RESULT: Index = 1 << 15;

/// Registers read by an operation that may appear in a batch.
fn operands(op: Op) -> Option<[Option<Reg>; 3]> {
    Some(match op {
        Op::Add(_, a, b)
        | Op::Sub(_, a, b)
        | Op::Mul(_, a, b)
        | Op::Div(_, a, b)
        | Op::Pow(_, a, b)
        | Op::Rem(_, a, b)
        | Op::StoreAdd(_, a, b)
        | Op::StoreSub(_, a, b)
        | Op::StoreMul(_, a, b)
        | Op::StoreDiv(_, a, b)
        | Op::Cell(_, _, a, b) => [Some(a), Some(b), None],
        Op::MulAdd(_, a, b, c) | Op::StoreMulAdd(_, a, b, c) => [Some(a), Some(b), Some(c)],
        Op::Square(_, a)
        | Op::Neg(_, a)
        | Op::Copy(_, a)
        | Op::Store(_, a)
        | Op::Call(_, _, a)
        | Op::Element(_, _, a, _) => [Some(a), None, None],
        _ => return None,
    })
}

/// Destination of an operation accepted by [`operands`].
fn destination(op: Op) -> Option<Reg> {
    match op {
        Op::Add(d, ..)
        | Op::Sub(d, ..)
        | Op::Mul(d, ..)
        | Op::Div(d, ..)
        | Op::Pow(d, ..)
        | Op::Rem(d, ..)
        | Op::StoreAdd(d, ..)
        | Op::StoreSub(d, ..)
        | Op::StoreMul(d, ..)
        | Op::StoreDiv(d, ..)
        | Op::Cell(d, ..)
        | Op::MulAdd(d, ..)
        | Op::StoreMulAdd(d, ..)
        | Op::Square(d, _)
        | Op::Neg(d, _)
        | Op::Copy(d, _)
        | Op::Store(d, _)
        | Op::Call(_, d, _)
        | Op::Element(d, ..) => Some(d),
        _ => None,
    }
}

/// Translation state of [`Batch::new`].
struct Translation {
    batch: Batch,
    /// Current lane of every register.
    lanes: [Option<Index>; REGISTERS],
    /// Registers the body assigns anywhere.
    assigned: [bool; REGISTERS],
}

impl Translation {
    fn read(&mut self, register: Reg) -> Option<Index> {
        let slot = usize::from(register);
        if let Some(lane) = self.lanes[slot] {
            return Some(lane);
        }
        // Assigned later, so this is the value of the previous iteration.
        if self.assigned[slot] {
            return None;
        }
        self.batch.inputs.push(register);
        let lane = self.batch.inputs.len() as Index;
        self.lanes[slot] = Some(lane);
        Some(lane)
    }

    fn push(&mut self, op: LaneOp, finite: bool) -> Index {
        self.batch.ops.push((op, finite));
        RESULT | (self.batch.ops.len() - 1) as Index
    }
}

impl Batch {
    /// Translate the loop body `ops` over `variable`, or return `None` when
    /// its iterations depend on each other.
    pub(super) fn new(ops: &[Op], walk: u8, variable: Reg, steps: u16) -> Option<Self> {
        let mut reads = [0u16; REGISTERS];
        let mut writes = [0u16; REGISTERS];
        for op in ops {
            for register in operands(*op)?.into_iter().flatten() {
                reads[usize::from(register)] += 1;
            }
            writes[usize::from(destination(*op)?)] += 1;
        }
        if writes[usize::from(variable)] > 0 {
            return None;
        }
        let mut state = Translation {
            batch: Self {
                walk,
                steps: usize::from(steps),
                inputs: Vec::new(),
                ops: Vec::with_capacity(ops.len()),
                reductions: Vec::new(),
                outputs: Vec::new(),
            },
            lanes: [None; REGISTERS],
            assigned: writes.map(|count| count > 0),
        };
        state.lanes[usize::from(variable)] = Some(0);
        for op in ops {
            let d = destination(*op)?;
            let slot = usize::from(d);
            // A register that only this operation touches carries a total.
            if state.lanes[slot].is_none() && reads[slot] == 1 && writes[slot] == 1 {
                let reduction = match *op {
                    Op::StoreAdd(_, a, b) if a == d || b == d => {
                        let term = if a == d { b } else { a };
                        Some((Reduction::Add, state.read(term)?))
                    }
                    Op::StoreMul(_, a, b) if a == d || b == d => {
                        let factor = if a == d { b } else { a };
                        Some((Reduction::Mul, state.read(factor)?))
                    }
                    Op::StoreSub(_, a, b) if a == d => Some((Reduction::Sub, state.read(b)?)),
                    Op::StoreMulAdd(_, a, b, c) if c == d => {
                        let (a, b) = (state.read(a)?, state.read(b)?);
                        Some((Reduction::Add, state.push(LaneOp::Mul(a, b), false)))
                    }
                    _ => None,
                };
                if let Some((kind, lane)) = reduction {
                    state.batch.reductions.push((d, kind, lane));
                    continue;
                }
            }
            let [a, b, c] = operands(*op)?.map(|register| register.map(|r| state.read(r)));
            let a = a??;
            let (b, c) = (b.unwrap_or(Some(0))?, c.unwrap_or(Some(0))?);
            let (lane_op, finite) = match *op {
                Op::Add(..) => (LaneOp::Add(a, b), false),
                Op::Sub(..) => (LaneOp::Sub(a, b), false),
                Op::Mul(..) => (LaneOp::Mul(a, b), false),
                Op::Div(..) => (LaneOp::Div(a, b), false),
                Op::MulAdd(..) => (LaneOp::MulAdd(a, b, c), false),
                Op::StoreAdd(..) => (LaneOp::Add(a, b), true),
                Op::StoreSub(..) => (LaneOp::Sub(a, b), true),
                Op::StoreMul(..) => (LaneOp::Mul(a, b), true),
                Op::StoreDiv(..) => (LaneOp::Div(a, b), true),
                Op::StoreMulAdd(..) => (LaneOp::MulAdd(a, b, c), true),
                Op::Pow(..) => (LaneOp::Pow(a, b), false),
                Op::Square(..) => (LaneOp::Square(a), false),
                Op::Rem(..) => (LaneOp::Rem(a, b), false),
                Op::Neg(..) => (LaneOp::Neg(a), false),
                Op::Copy(..) => (LaneOp::Copy(a), false),
                Op::Store(..) => (LaneOp::Copy(a), true),
                Op::Call(kernel, ..) => (LaneOp::Call(kernel, a), false),
                Op::Element(_, array, _, offset) => (LaneOp::Element(array, a, offset), false),
                Op::Cell(_, array, ..) => (LaneOp::Cell(array, a, b), false),
                _ => return None,
            };
            let lane = state.push(lane_op, finite);
            state.lanes[slot] = Some(lane);
        }
        let Translation {
            mut batch,
            lanes,
            assigned,
        } = state;
        // Final indices, now that the number of inputs is known.
        let first_result = batch.inputs.len() as Index + 1;
        let place = |index: Index| {
            if index & RESULT != 0 {
                first_result + (index & !RESULT)
            } else {
                index
            }
        };
        for (op, _) in &mut batch.ops {
            let (a, b, c) = match op {
                LaneOp::Add(a, b)
                | LaneOp::Sub(a, b)
                | LaneOp::Mul(a, b)
                | LaneOp::Div(a, b)
                | LaneOp::Pow(a, b)
                | LaneOp::Rem(a, b)
                | LaneOp::Cell(_, a, b) => (a, Some(b), None),
                LaneOp::MulAdd(a, b, c) => (a, Some(b), Some(c)),
                LaneOp::Square(a)
                | LaneOp::Neg(a)
                | LaneOp::Copy(a)
                | LaneOp::Call(_, a)
                | LaneOp::Element(_, a, _) => (a, None, None),
            };
            for index in std::iter::once(a).chain(b).chain(c) {
                *index = place(*index);
            }
        }
        for (_, _, lane) in &mut batch.reductions {
            *lane = place(*lane);
        }
        for (register, assigned) in assigned.into_iter().enumerate() {
            if let Some(lane) = lanes[register].filter(|_| assigned) {
                batch.outputs.push((register as Reg, place(lane)));
            }
        }
        Some(batch)
    }

    /// Number of lanes that [`Self::run`] works with.
    pub(super) fn lane_count(&self) -> usize {
        1 + self.inputs.len() + self.ops.len()
    }

    /// Run iterations until the walk ends, returning true, or a batch cannot
    /// be completed. The walk then continues with that batch's first item.
    pub(super) fn run(
        &self,
        registers: &mut [f64; REGISTERS],
        lanes: &mut [Lane],
        arrays: &[Cells<'_>],
        origin: i64,
        walk: &mut RealWalk,
        remaining: &mut usize,
    ) -> bool {
        let width = walk.remaining().min(LANES);
        for (lane, register) in lanes[1..].iter_mut().zip(&self.inputs) {
            lane[..width].fill(registers[usize::from(*register)]);
        }
        loop {
            let mut ahead = *walk;
            let count = ahead.remaining().min(LANES);
            if count == 0 {
                return true;
            }
            let steps = count * self.steps;
            if steps > *remaining {
                return false;
            }
            for (slot, item) in lanes[0][..count].iter_mut().zip(&mut ahead) {
                *slot = item;
            }
            if self
                .run_batch(registers, lanes, arrays, origin, count)
                .is_none()
            {
                return false;
            }
            *walk = ahead;
            *remaining -= steps;
        }
    }

    #[inline(always)]
    fn run_batch(
        &self,
        registers: &mut [f64; REGISTERS],
        lanes: &mut [Lane],
        arrays: &[Cells<'_>],
        origin: i64,
        count: usize,
    ) -> Option<()> {
        let first_result = 1 + self.inputs.len();
        for (index, (op, finite)) in self.ops.iter().enumerate() {
            let (done, rest) = lanes.split_at_mut_checked(first_result + index)?;
            let out = rest.first_mut()?.get_mut(..count)?;
            let lane = |index: Index| done.get(usize::from(index))?.get(..count);
            match *op {
                LaneOp::Add(a, b) => map2(out, lane(a)?, lane(b)?, |a, b| a + b),
                LaneOp::Sub(a, b) => map2(out, lane(a)?, lane(b)?, |a, b| a - b),
                LaneOp::Mul(a, b) => map2(out, lane(a)?, lane(b)?, |a, b| a * b),
                LaneOp::Div(a, b) => {
                    let divisor = lane(b)?;
                    // A zero divisor makes the quotient infinite or NaN, which
                    // does not go unnoticed later on.
                    if !all_finite(divisor) {
                        return None;
                    }
                    map2(out, lane(a)?, divisor, |a, b| a / b);
                }
                LaneOp::MulAdd(a, b, c) => {
                    let (a, b, c) = (lane(a)?, lane(b)?, lane(c)?);
                    for (((slot, a), b), c) in out.iter_mut().zip(a).zip(b).zip(c) {
                        *slot = a * b + c;
                    }
                }
                LaneOp::Square(a) => {
                    let a = lane(a)?;
                    map2(out, a, a, |a, b| a * b);
                    if out.iter().any(|x| *x > 1e307) {
                        return None;
                    }
                }
                LaneOp::Neg(a) => map(out, lane(a)?, |a| 0.0 - a),
                LaneOp::Copy(a) => out.copy_from_slice(lane(a)?),
                LaneOp::Pow(a, b) => {
                    let (a, b) = (lane(a)?, lane(b)?);
                    if !all_finite(a) || !all_finite(b) {
                        return None;
                    }
                    map2(out, a, b, |a, b| power(a + 0.0, b + 0.0));
                }
                LaneOp::Rem(a, b) => {
                    let (a, b) = (lane(a)?, lane(b)?);
                    if !all_finite(a) || !all_finite(b) {
                        return None;
                    }
                    for ((slot, a), b) in out.iter_mut().zip(a).zip(b) {
                        *slot = checked_rem(a + 0.0, b + 0.0).ok()?;
                    }
                }
                LaneOp::Call(kernel, a) => {
                    let a = lane(a)?;
                    if !all_finite(a) {
                        return None;
                    }
                    kernel.apply_all(a, out);
                }
                LaneOp::Element(array, index, offset) => {
                    let cells = arrays.get(usize::from(array))?;
                    let origin = origin - i64::from(offset);
                    for (slot, index) in out.iter_mut().zip(lane(index)?) {
                        *slot = cells.real(array_position(*index, origin)?)?;
                    }
                }
                LaneOp::Cell(array, row, col) => {
                    let cells = arrays.get(usize::from(array))?;
                    for ((slot, row), col) in out.iter_mut().zip(lane(row)?).zip(lane(col)?) {
                        let row = array_position(*row, origin)?;
                        let col = array_position(*col, origin)?;
                        *slot = cells.real(cells.offset(row, col)?)?;
                    }
                }
            }
            if *finite {
                if !all_finite(out) {
                    return None;
                }
                for slot in out {
                    *slot += 0.0;
                }
            }
        }
        let totals = |(register, kind, lane): &(Reg, Reduction, Index)| {
            let values = lanes.get(usize::from(*lane))?.get(..count)?;
            let start = registers[usize::from(*register)];
            let total = match kind {
                Reduction::Add => values.iter().fold(start, |total, x| total + x),
                Reduction::Sub => values.iter().fold(start, |total, x| total - x),
                Reduction::Mul => values.iter().fold(start, |total, x| total * x),
            };
            // An overflow on the way leaves the total infinite or NaN.
            total.is_finite().then_some(total + 0.0)
        };
        match self.reductions.as_slice() {
            [only] => {
                let total = totals(only)?;
                registers[usize::from(only.0)] = total;
            }
            many => {
                let totals = many.iter().map(totals).collect::<Option<Vec<f64>>>()?;
                for ((register, ..), total) in many.iter().zip(totals) {
                    registers[usize::from(*register)] = total;
                }
            }
        }
        for (register, lane) in &self.outputs {
            registers[usize::from(*register)] = lanes[usize::from(*lane)][count - 1];
        }
        Some(())
    }
}

#[inline(always)]
fn map(out: &mut [f64], a: &[f64], f: impl Fn(f64) -> f64) {
    for (slot, a) in out.iter_mut().zip(a) {
        *slot = f(*a);
    }
}

#[inline(always)]
fn map2(out: &mut [f64], a: &[f64], b: &[f64], f: impl Fn(f64, f64) -> f64) {
    for ((slot, a), b) in out.iter_mut().zip(a).zip(b) {
        *slot = f(*a, *b);
    }
}

/// Whether no value is infinite or NaN.
#[inline]
fn all_finite(values: &[f64]) -> bool {
    // Zero times a non-finite value is NaN, and so is any sum with it.
    let mut sums = [0.0; 4];
    let (chunks, rest) = values.as_chunks::<4>();
    for chunk in chunks {
        for (sum, x) in sums.iter_mut().zip(chunk) {
            *sum += x * 0.0;
        }
    }
    let rest: f64 = rest.iter().map(|x| x * 0.0).sum();
    sums.iter().sum::<f64>() + rest == 0.0
}
