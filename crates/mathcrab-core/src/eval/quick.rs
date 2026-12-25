//! Allocation-free evaluation of side-effect-free scalar expressions.
//!
//! [`Environment::quick_value`] and its relatives handle the expressions that
//! dominate worksheets, loops and unit arithmetic: real numbers and linear
//! real quantities combined by operators, array indexing and elementary
//! functions. They give up on everything else, including every error, and the
//! caller then runs the full evaluator from scratch. Nothing evaluated here
//! has side effects, so the retry is unobservable and the full evaluator stays
//! the only place that defines diagnostics.
//!
//! A sub-result is a pair of machine words, an `f64` magnitude and a packed
//! [`Tag`], which stays in registers through the recursion. NaN means "not
//! covered". As in [`super::vm`], overflows travel along as infinities and are
//! rejected where a value leaves the arithmetic.

use mathcrab_units::Dimension;

use crate::ast::{BinOp, Expr, LogicalOp};
use crate::numeric::{Number, checked_rem, is_integer};
use crate::ops::compare_reals;
use crate::value::Value;

use super::vm::{Kernel, power};
use super::{Binding, Environment, EvalContext, lookup_binding};

/// Canonicalise negative zero and reject non-finite results.
#[inline]
pub(super) fn finite(x: f64) -> Option<f64> {
    x.is_finite().then_some(x + 0.0)
}

#[inline]
pub(super) fn real_binary(op: BinOp, a: f64, b: f64) -> Option<f64> {
    finite(raw_binary(op, a, b))
}

/// Result of a real operation, infinite or NaN if there is none. Operands may
/// be such results themselves.
#[inline]
fn raw_binary(op: BinOp, a: f64, b: f64) -> f64 {
    match op {
        BinOp::Add => a + b,
        BinOp::Sub => a - b,
        BinOp::Mul => a * b,
        // Dividing by an overflow would hide it.
        BinOp::Div if b == 0.0 || !b.is_finite() => f64::NAN,
        BinOp::Div => a / b,
        BinOp::Pow => raw_power(a, b),
    }
}

#[inline(never)]
fn raw_power(a: f64, b: f64) -> f64 {
    if a.is_finite() && b.is_finite() {
        power(a + 0.0, b + 0.0)
    } else {
        f64::NAN
    }
}

/// Zero-based position of an exact integer index.
#[inline]
pub(super) fn array_position(index: f64, origin: i64) -> Option<usize> {
    // These bounds keep every conversion exact; real arrays are smaller.
    const LIMIT: f64 = 4_294_967_296.0;
    if index.abs() >= LIMIT {
        return None;
    }
    let whole = index as i64;
    // NaN and fractions differ from their integer part.
    if whole as f64 != index {
        return None;
    }
    usize::try_from(whole.checked_sub(origin)?).ok()
}

/// Dimension in the low seven bytes and a display unit in the highest: zero
/// for none, otherwise one more than its index in [`Displays`].
#[derive(Clone, Copy)]
struct Tag(u64);

const DISPLAY_SHIFT: u32 = 56;
const DIMENSION_BITS: u64 = (1 << DISPLAY_SHIFT) - 1;

impl Tag {
    const PLAIN: Self = Self(0);

    #[inline]
    fn new(dimension: Dimension, display: u64) -> Option<Self> {
        if !dimension.is_integral() {
            return None;
        }
        Some(Self(dimension.to_bits() | display << DISPLAY_SHIFT))
    }

    #[inline]
    fn dimension(self) -> Dimension {
        Dimension::from_bits(self.0 & DIMENSION_BITS)
    }

    #[inline]
    fn is_plain(self) -> bool {
        self.0 & DIMENSION_BITS == 0
    }

    #[inline]
    fn display(self) -> u64 {
        self.0 >> DISPLAY_SHIFT
    }
}

/// Most different display units in one expression.
const MAX_DISPLAYS: usize = 4;

/// Display units met in one expression.
struct Displays<'v> {
    units: [&'v str; MAX_DISPLAYS],
    count: usize,
}

impl<'v> Displays<'v> {
    #[inline]
    fn new() -> Self {
        Self {
            units: [""; MAX_DISPLAYS],
            count: 0,
        }
    }

    /// Index of `unit` plus one, or zero when the table is full.
    #[inline]
    fn insert(&mut self, unit: &'v str) -> u64 {
        // The same variable often occurs again.
        let known = &self.units[..self.count.min(MAX_DISPLAYS)];
        if let Some(index) = known.iter().position(|known| std::ptr::eq(*known, unit)) {
            return index as u64 + 1;
        }
        let Some(slot) = self.units.get_mut(self.count) else {
            return 0;
        };
        *slot = unit;
        self.count += 1;
        self.count as u64
    }
}

/// Magnitude and unit; the magnitude is NaN when the expression is not covered.
type Scalar = (f64, Tag);

const NOT_COVERED: Scalar = (f64::NAN, Tag::PLAIN);

/// The dimension and display-unit rules of [`Value`] arithmetic for linear
/// real operands of which at least one has a dimension.
#[inline]
fn combine_tags(op: BinOp, a: Tag, b: Tag, exponent: f64) -> Option<Tag> {
    let (dimension, display) = match op {
        BinOp::Add | BinOp::Sub => {
            if (a.0 ^ b.0) & DIMENSION_BITS != 0 {
                return None;
            }
            // Equal dimensions, so either tag serves.
            return Some(if a.display() == 0 { b } else { a });
        }
        BinOp::Mul => {
            // Only scaling by a plain number keeps the operand's unit.
            if a.is_plain() {
                return Some(b);
            }
            if b.is_plain() {
                return Some(a);
            }
            (a.dimension().checked_mul(b.dimension())?, 0)
        }
        BinOp::Div => {
            if b.is_plain() {
                return Some(a);
            }
            (a.dimension().checked_div(b.dimension())?, 0)
        }
        BinOp::Pow => {
            if !b.is_plain() || !is_integer(exponent) || !(-128.0..=127.0).contains(&exponent) {
                return None;
            }
            (a.dimension().checked_powi(exponent as i8)?, 0)
        }
    };
    Tag::new(dimension, display)
}

impl Environment {
    /// Evaluate `expr` when the quick paths cover it completely.
    #[inline(never)]
    pub(super) fn quick_value(&self, expr: &Expr, ctx: &EvalContext<'_>) -> Option<Value> {
        match expr {
            Expr::Binary { .. } | Expr::Index { .. } | Expr::Neg(_) | Expr::Call { .. } => {
                // Worksheet formulas read nothing but global variables, so
                // they skip the search through local scopes at every name.
                if ctx.program.is_some() || ctx.local.is_some() || ctx.frame.is_some() {
                    self.quick_quantity::<true>(expr, ctx)
                } else {
                    self.quick_quantity::<false>(expr, ctx)
                }
            }
            Expr::Compare { .. } | Expr::Logical { .. } | Expr::Not(_) => {
                self.quick_bool(expr, ctx).map(Value::Bool)
            }
            _ => None,
        }
    }

    #[inline(never)]
    fn quick_quantity<const SCOPED: bool>(
        &self,
        expr: &Expr,
        ctx: &EvalContext<'_>,
    ) -> Option<Value> {
        let mut displays = Displays::new();
        let (x, tag) = self.quick_scalar::<SCOPED>(expr, ctx, &mut displays);
        let value = Number::Real(finite(x)?);
        if tag.is_plain() {
            return Some(Value::Number(value));
        }
        let display = match tag.display() {
            // Units may have been left out of a full table.
            0 if displays.count >= MAX_DISPLAYS => return None,
            0 => None,
            index => Some(String::from(displays.units[index as usize - 1])),
        };
        Some(Value::linear_quantity(value, tag.dimension(), display))
    }

    /// Resolve a name to a bound value, leaving worksheet settings, constants
    /// and units to the full evaluator.
    #[inline(always)]
    fn quick_lookup<'v, const SCOPED: bool>(
        &'v self,
        name: &str,
        ctx: &EvalContext<'v>,
    ) -> Option<&'v Value> {
        if SCOPED {
            self.quick_scoped_lookup(name, ctx)
        } else {
            self.vars.get_plain(name)
        }
    }

    #[inline(never)]
    fn quick_scoped_lookup<'v>(&'v self, name: &str, ctx: &EvalContext<'v>) -> Option<&'v Value> {
        match lookup_binding(name, ctx) {
            Some(Binding::Value(value)) => Some(value),
            Some(Binding::Function(_)) => None,
            None if ctx.frame.is_some() => None,
            None => self.vars.get_plain(name),
        }
    }

    /// Element `target[index]` of a bound vector or `target[row, col]` of a
    /// bound matrix.
    fn quick_element<'v, const SCOPED: bool>(
        &'v self,
        target: &Expr,
        indices: &[Expr],
        ctx: &EvalContext<'v>,
    ) -> Option<&'v Value> {
        let Expr::Ident(name) = target else {
            return None;
        };
        match (self.quick_lookup::<SCOPED>(name, ctx)?, indices) {
            (Value::Vector(items), [index]) => {
                items.get(self.quick_position::<SCOPED>(index, ctx)?)
            }
            (Value::Matrix(matrix), [row, col]) => {
                let row = self.quick_position::<SCOPED>(row, ctx)?;
                let col = self.quick_position::<SCOPED>(col, ctx)?;
                let consistent = matrix.data.len() == matrix.rows.saturating_mul(matrix.cols);
                if !consistent || row >= matrix.rows || col >= matrix.cols {
                    return None;
                }
                matrix.data.get(row * matrix.cols + col)
            }
            _ => None,
        }
    }

    /// Zero-based position of an exact integer index.
    fn quick_position<const SCOPED: bool>(
        &self,
        index: &Expr,
        ctx: &EvalContext<'_>,
    ) -> Option<usize> {
        array_position(self.quick_plain::<SCOPED>(index, ctx)?, self.origin)
    }

    /// Evaluate an expression whose value is a finite plain number.
    #[inline]
    pub(super) fn quick_real(&self, expr: &Expr, ctx: &EvalContext<'_>) -> Option<f64> {
        self.quick_plain::<true>(expr, ctx)
    }

    #[inline]
    fn quick_plain<const SCOPED: bool>(&self, expr: &Expr, ctx: &EvalContext<'_>) -> Option<f64> {
        let (x, tag) = self.quick_scalar::<SCOPED>(expr, ctx, &mut Displays::new());
        finite(x).filter(|_| tag.is_plain())
    }

    /// Real kernels of common builtins that no binding shadows.
    #[inline(never)]
    fn quick_call<const SCOPED: bool>(
        &self,
        name: &str,
        args: &[Expr],
        ctx: &EvalContext<'_>,
    ) -> Option<f64> {
        let shadowed = (SCOPED && lookup_binding(name, ctx).is_some())
            || (ctx.frame.is_none() && self.vars.contains(name));
        if shadowed {
            return None;
        }
        match args {
            [arg] => {
                let kernel = Kernel::named(name)?;
                Some(kernel.apply(self.quick_plain::<SCOPED>(arg, ctx)?))
            }
            [a, b] if name == "mod" => {
                let a = self.quick_plain::<SCOPED>(a, ctx)?;
                let b = self.quick_plain::<SCOPED>(b, ctx)?;
                checked_rem(a, b).ok()
            }
            _ => None,
        }
    }

    /// Evaluate a condition over real operands.
    pub(super) fn quick_bool(&self, expr: &Expr, ctx: &EvalContext<'_>) -> Option<bool> {
        match expr {
            Expr::Bool(flag) => Some(*flag),
            Expr::Compare { op, lhs, rhs } => {
                let a = self.quick_real(lhs, ctx)?;
                let b = self.quick_real(rhs, ctx)?;
                Some(compare_reals(*op, a, b, self.rules.exact_comparisons))
            }
            Expr::Logical { op, lhs, rhs } => match (op, self.quick_bool(lhs, ctx)?) {
                (LogicalOp::And, false) => Some(false),
                (LogicalOp::Or, true) => Some(true),
                _ => self.quick_bool(rhs, ctx),
            },
            Expr::Not(inner) => self.quick_bool(inner, ctx).map(|flag| !flag),
            _ => None,
        }
    }

    /// Evaluate an expression over real numbers and linear real quantities,
    /// reading leaves in place of a call.
    #[inline(always)]
    fn quick_scalar<'v, const SCOPED: bool>(
        &'v self,
        expr: &Expr,
        ctx: &EvalContext<'v>,
        displays: &mut Displays<'v>,
    ) -> Scalar {
        match expr {
            Expr::Number(x) => (*x, Tag::PLAIN),
            Expr::Ident(name) => scalar_of(self.quick_lookup::<SCOPED>(name, ctx), displays),
            _ => self.quick_node::<SCOPED>(expr, ctx, displays),
        }
    }

    fn quick_node<'v, const SCOPED: bool>(
        &'v self,
        expr: &Expr,
        ctx: &EvalContext<'v>,
        displays: &mut Displays<'v>,
    ) -> Scalar {
        match expr {
            Expr::Binary { op, lhs, rhs } => {
                let (a, left) = self.quick_scalar::<SCOPED>(lhs, ctx, displays);
                if a.is_nan() {
                    return NOT_COVERED;
                }
                let (b, right) = self.quick_scalar::<SCOPED>(rhs, ctx, displays);
                let x = raw_binary(*op, a, b);
                if left.0 | right.0 == 0 {
                    return (x, Tag::PLAIN);
                }
                match combine_tags(*op, left, right, b) {
                    Some(tag) => (x, tag),
                    None => NOT_COVERED,
                }
            }
            Expr::Index { target, indices } => {
                scalar_of(self.quick_element::<SCOPED>(target, indices, ctx), displays)
            }
            Expr::Neg(inner) => {
                let (x, tag) = self.quick_scalar::<SCOPED>(inner, ctx, displays);
                (0.0 - x, tag)
            }
            Expr::Call { name, args } => {
                let result = self.quick_call::<SCOPED>(name, args, ctx);
                (result.unwrap_or(f64::NAN), Tag::PLAIN)
            }
            _ => NOT_COVERED,
        }
    }
}

/// Magnitude and unit of a bound value.
#[inline(always)]
fn scalar_of<'v>(value: Option<&'v Value>, displays: &mut Displays<'v>) -> Scalar {
    match value {
        Some(Value::Number(Number::Real(x))) => (*x, Tag::PLAIN),
        Some(Value::Quantity(quantity)) => {
            // Only temperatures can be points of an affine scale.
            let is_point = quantity.dim == Dimension::TEMPERATURE && quantity.is_point();
            let (Number::Real(x), false) = (quantity.value, is_point) else {
                return NOT_COVERED;
            };
            let display = quantity.display.as_deref();
            let display = display.map_or(0, |unit| displays.insert(unit));
            match Tag::new(quantity.dim, display) {
                Some(tag) => (x, tag),
                None => NOT_COVERED,
            }
        }
        _ => NOT_COVERED,
    }
}
