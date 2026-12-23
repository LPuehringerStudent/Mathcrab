//! Canonical symbolic expression types and ordering.

use std::cmp::Ordering;
use std::collections::BTreeSet;
use std::fmt;
use std::hash::{Hash, Hasher};
use std::sync::Arc;

use mathcrab_units::Dimension;

use crate::canonical;
use crate::error::{LimitKind, SymbolicBudget, SymbolicError};
use crate::exact::{ApproxF64, ExactRational};

/// A symbolic variable or function name.
#[derive(Debug, Clone)]
pub struct Symbol(Arc<str>);

// Clones share their text, and most names differ in the first byte, so both
// comparisons are usually decided without looking at the whole string.
impl PartialEq for Symbol {
    #[inline]
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0) || self.cmp(other) == Ordering::Equal
    }
}

impl Eq for Symbol {}

impl Ord for Symbol {
    #[inline]
    fn cmp(&self, other: &Self) -> Ordering {
        if Arc::ptr_eq(&self.0, &other.0) {
            return Ordering::Equal;
        }
        match (self.0.as_bytes().first(), other.0.as_bytes().first()) {
            (Some(a), Some(b)) if a != b => a.cmp(b),
            _ => self.0.cmp(&other.0),
        }
    }
}

impl PartialOrd for Symbol {
    #[inline]
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Hash for Symbol {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.0.hash(state);
    }
}

impl Symbol {
    /// Create a symbol from any string-like value.
    pub fn new(name: impl AsRef<str>) -> Self {
        Self(Arc::from(name.as_ref()))
    }

    /// Borrow the symbol text.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for Symbol {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Exact constants recognised by the symbolic layer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Constant {
    /// Pi (`π`).
    Pi,
    /// Euler's number (`e`).
    E,
    /// Imaginary unit (`i`).
    ImaginaryUnit,
}

impl Constant {
    /// Canonical text name.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Pi => "pi",
            Self::E => "e",
            Self::ImaginaryUnit => "i",
        }
    }
}

impl fmt::Display for Constant {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// Built-in mathematical functions with fixed arity and branch semantics.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum BuiltinFunction {
    /// Sine.
    Sin,
    /// Cosine.
    Cos,
    /// Tangent.
    Tan,
    /// Cotangent.
    Cot,
    /// Secant.
    Sec,
    /// Cosecant.
    Csc,
    /// Inverse sine.
    Asin,
    /// Inverse cosine.
    Acos,
    /// Inverse tangent.
    Atan,
    /// Two-argument inverse tangent.
    Atan2,
    /// Hyperbolic sine.
    Sinh,
    /// Hyperbolic cosine.
    Cosh,
    /// Hyperbolic tangent.
    Tanh,
    /// Inverse hyperbolic sine.
    Asinh,
    /// Inverse hyperbolic cosine.
    Acosh,
    /// Inverse hyperbolic tangent.
    Atanh,
    /// Exponential.
    Exp,
    /// Natural logarithm.
    Ln,
    /// Base-10 logarithm.
    Log10,
    /// Base-2 logarithm.
    Log2,
    /// Square root.
    Sqrt,
    /// Cube root.
    Cbrt,
    /// Absolute value.
    Abs,
    /// Sign function.
    Sign,
    /// Floor.
    Floor,
    /// Ceiling.
    Ceil,
    /// Heaviside step `Φ(x)`, one half at zero.
    Heaviside,
    /// Dirac delta `Δ(x)`, or its nth derivative `Δ(n, x)`.
    Dirac,
    /// Kronecker delta `δ(m, n)`.
    Kronecker,
}

impl BuiltinFunction {
    /// Parse a canonical builtin function name.
    pub fn from_name(name: &str) -> Option<Self> {
        Some(match name {
            "sin" => Self::Sin,
            "cos" => Self::Cos,
            "tan" => Self::Tan,
            "cot" => Self::Cot,
            "sec" => Self::Sec,
            "csc" => Self::Csc,
            "asin" => Self::Asin,
            "acos" => Self::Acos,
            "atan" => Self::Atan,
            "atan2" => Self::Atan2,
            "sinh" => Self::Sinh,
            "cosh" => Self::Cosh,
            "tanh" => Self::Tanh,
            "asinh" => Self::Asinh,
            "acosh" => Self::Acosh,
            "atanh" => Self::Atanh,
            "exp" => Self::Exp,
            "ln" => Self::Ln,
            "log10" | "log" => Self::Log10,
            "log2" => Self::Log2,
            "sqrt" => Self::Sqrt,
            "cbrt" => Self::Cbrt,
            "abs" => Self::Abs,
            "sign" => Self::Sign,
            "floor" => Self::Floor,
            "ceil" => Self::Ceil,
            "Φ" | "Heaviside" | "heaviside" => Self::Heaviside,
            "Δ" | "dirac" => Self::Dirac,
            "δ" | "delta" | "kronecker" => Self::Kronecker,
            _ => return None,
        })
    }

    /// Canonical lowercase name.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Sin => "sin",
            Self::Cos => "cos",
            Self::Tan => "tan",
            Self::Cot => "cot",
            Self::Sec => "sec",
            Self::Csc => "csc",
            Self::Asin => "asin",
            Self::Acos => "acos",
            Self::Atan => "atan",
            Self::Atan2 => "atan2",
            Self::Sinh => "sinh",
            Self::Cosh => "cosh",
            Self::Tanh => "tanh",
            Self::Asinh => "asinh",
            Self::Acosh => "acosh",
            Self::Atanh => "atanh",
            Self::Exp => "exp",
            Self::Ln => "ln",
            Self::Log10 => "log10",
            Self::Log2 => "log2",
            Self::Sqrt => "sqrt",
            Self::Cbrt => "cbrt",
            Self::Abs => "abs",
            Self::Sign => "sign",
            Self::Floor => "floor",
            Self::Ceil => "ceil",
            Self::Heaviside => "Φ",
            Self::Dirac => "Δ",
            Self::Kronecker => "δ",
        }
    }

    /// Required number of arguments; see [`Self::accepts`] for the optional
    /// order of the Dirac delta.
    pub const fn arity(self) -> usize {
        match self {
            Self::Atan2 | Self::Kronecker => 2,
            _ => 1,
        }
    }

    /// Whether the function can be called with `count` arguments.
    pub const fn accepts(self, count: usize) -> bool {
        count == self.arity() || (count == 2 && matches!(self, Self::Dirac))
    }

    /// True for trigonometric functions.
    pub const fn is_trig(self) -> bool {
        matches!(
            self,
            Self::Sin
                | Self::Cos
                | Self::Tan
                | Self::Cot
                | Self::Sec
                | Self::Csc
                | Self::Asin
                | Self::Acos
                | Self::Atan
                | Self::Atan2
        )
    }

    /// True for exponential/logarithmic functions.
    pub const fn is_exponential(self) -> bool {
        matches!(self, Self::Exp | Self::Ln | Self::Log10 | Self::Log2)
    }

    /// True when arguments must be dimensionless by default.
    pub const fn requires_dimensionless(self) -> bool {
        !matches!(
            self,
            Self::Abs | Self::Sqrt | Self::Cbrt | Self::Heaviside | Self::Dirac
        )
    }
}

impl fmt::Display for BuiltinFunction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// Either a known builtin or an inert named user function.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SymbolicFunction {
    /// Fixed-arity builtin.
    Builtin(BuiltinFunction),
    /// Inert named user function.
    Named(Symbol),
}

impl SymbolicFunction {
    /// Function display name.
    pub fn name(&self) -> String {
        match self {
            Self::Builtin(function) => function.name().to_string(),
            Self::Named(symbol) => symbol.as_str().to_string(),
        }
    }
}

impl fmt::Display for SymbolicFunction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Builtin(function) => function.fmt(f),
            Self::Named(symbol) => symbol.fmt(f),
        }
    }
}

/// Canonical symbolic expression.
///
/// The ordering implemented for this type is the RFC 0004 canonical total
/// order, not the derived enum discriminant order. Callers should construct
/// values through the constructors or the parser so the canonical invariants
/// hold; every engine operation re-canonicalizes its input.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum SymbolicExpr {
    /// Exact rational number.
    Exact(ExactRational),
    /// Canonical approximate binary64 number.
    Approx(ApproxF64),
    /// Variable symbol.
    Symbol(Symbol),
    /// Exact named constant.
    Constant(Constant),
    /// Canonical flattened sum with at least two terms.
    Add(Vec<SymbolicExpr>),
    /// Canonical flattened product with at least two factors.
    Mul(Vec<SymbolicExpr>),
    /// Power with canonical base and exponent.
    Pow {
        /// Base expression.
        base: Box<SymbolicExpr>,
        /// Exponent expression.
        exponent: Box<SymbolicExpr>,
    },
    /// Function call; builtin arity is validated at construction.
    Call {
        /// Builtin or named function.
        function: SymbolicFunction,
        /// Ordered arguments.
        args: Vec<SymbolicExpr>,
    },
    /// Dimensioned scalar quantity with non-dimensionless SI dimension.
    Quantity {
        /// Dimensionless scalar magnitude in canonical SI base units.
        magnitude: Box<SymbolicExpr>,
        /// Non-dimensionless physical dimension.
        dimension: Dimension,
    },
}

impl SymbolicExpr {
    /// Exact rational leaf.
    pub const fn exact(rational: ExactRational) -> Self {
        Self::Exact(rational)
    }

    /// Exact integer leaf under the default budget.
    pub fn integer(value: i128) -> Result<Self, SymbolicError> {
        Ok(Self::Exact(ExactRational::integer(value)?))
    }

    /// Approximate leaf, rejecting non-finite values.
    pub fn approx(value: f64) -> Result<Self, SymbolicError> {
        Ok(Self::Approx(ApproxF64::new(value)?))
    }

    /// Symbol leaf.
    pub fn symbol(name: impl AsRef<str>) -> Self {
        Self::Symbol(Symbol::new(name))
    }

    /// Constant leaf.
    pub const fn constant(constant: Constant) -> Self {
        Self::Constant(constant)
    }

    /// Pi constant.
    pub const fn pi() -> Self {
        Self::Constant(Constant::Pi)
    }

    /// Euler's number constant.
    pub const fn e() -> Self {
        Self::Constant(Constant::E)
    }

    /// Imaginary unit constant.
    pub const fn imaginary_unit() -> Self {
        Self::Constant(Constant::ImaginaryUnit)
    }

    /// Build a canonical sum under the default budget.
    pub fn add(terms: Vec<SymbolicExpr>) -> Result<Self, SymbolicError> {
        canonical::normalize_with_budget(&Self::Add(terms), &SymbolicBudget::default())
    }

    /// Build a canonical product under the default budget.
    pub fn mul(factors: Vec<SymbolicExpr>) -> Result<Self, SymbolicError> {
        canonical::normalize_with_budget(&Self::Mul(factors), &SymbolicBudget::default())
    }

    /// Build a canonical power under the default budget.
    pub fn pow(base: SymbolicExpr, exponent: SymbolicExpr) -> Result<Self, SymbolicError> {
        canonical::normalize_with_budget(
            &Self::Pow {
                base: Box::new(base),
                exponent: Box::new(exponent),
            },
            &SymbolicBudget::default(),
        )
    }

    /// Build a validated builtin call under the default budget.
    pub fn builtin_call(
        function: BuiltinFunction,
        args: Vec<SymbolicExpr>,
    ) -> Result<Self, SymbolicError> {
        Self::call(SymbolicFunction::Builtin(function), args)
    }

    /// Build an inert named function call under the default budget.
    pub fn named_call(
        name: impl AsRef<str>,
        args: Vec<SymbolicExpr>,
    ) -> Result<Self, SymbolicError> {
        Self::call(SymbolicFunction::Named(Symbol::new(name)), args)
    }

    /// Build a validated function call under the default budget.
    pub fn call(
        function: SymbolicFunction,
        args: Vec<SymbolicExpr>,
    ) -> Result<Self, SymbolicError> {
        if let SymbolicFunction::Builtin(builtin) = &function
            && !builtin.accepts(args.len())
        {
            return Err(SymbolicError::InvalidInput {
                message: format!(
                    "function '{builtin}' expects {} argument(s), found {}",
                    builtin.arity(),
                    args.len()
                ),
            });
        }
        canonical::normalize_with_budget(&Self::Call { function, args }, &SymbolicBudget::default())
    }

    /// Build a canonical quantity; dimensionless dimensions collapse to the
    /// magnitude.
    pub fn quantity(magnitude: SymbolicExpr, dimension: Dimension) -> Result<Self, SymbolicError> {
        canonical::normalize_with_budget(
            &Self::Quantity {
                magnitude: Box::new(magnitude),
                dimension,
            },
            &SymbolicBudget::default(),
        )
    }

    /// Deterministic node count (including this node).
    pub fn node_count(&self) -> usize {
        let mut count = 0usize;
        let mut stack = vec![self];
        while let Some(expr) = stack.pop() {
            count = count.saturating_add(1);
            match expr {
                Self::Add(children) | Self::Mul(children) => stack.extend(children.iter()),
                Self::Pow { base, exponent } => {
                    stack.push(base);
                    stack.push(exponent);
                }
                Self::Call { args, .. } => stack.extend(args.iter()),
                Self::Quantity { magnitude, .. } => stack.push(magnitude),
                Self::Exact(_) | Self::Approx(_) | Self::Symbol(_) | Self::Constant(_) => {}
            }
        }
        count
    }

    /// Deterministic expression depth (`1` for a leaf), computed iteratively.
    pub fn depth(&self) -> usize {
        let mut max_depth = 0usize;
        let mut stack = vec![(self, 1usize)];
        while let Some((expr, depth)) = stack.pop() {
            if depth > max_depth {
                max_depth = depth;
            }
            match expr {
                Self::Add(children) | Self::Mul(children) => {
                    for child in children {
                        stack.push((child, depth.saturating_add(1)));
                    }
                }
                Self::Pow { base, exponent } => {
                    stack.push((base, depth.saturating_add(1)));
                    stack.push((exponent, depth.saturating_add(1)));
                }
                Self::Call { args, .. } => {
                    for arg in args {
                        stack.push((arg, depth.saturating_add(1)));
                    }
                }
                Self::Quantity { magnitude, .. } => {
                    stack.push((magnitude, depth.saturating_add(1)));
                }
                Self::Exact(_) | Self::Approx(_) | Self::Symbol(_) | Self::Constant(_) => {}
            }
        }
        max_depth
    }

    /// True when the expression contains the given symbol as a free variable.
    pub fn contains_symbol(&self, symbol: &Symbol) -> bool {
        let mut stack = vec![self];
        while let Some(expr) = stack.pop() {
            match expr {
                Self::Symbol(found) => {
                    if found == symbol {
                        return true;
                    }
                }
                Self::Add(children) | Self::Mul(children) => stack.extend(children.iter()),
                Self::Pow { base, exponent } => {
                    stack.push(base);
                    stack.push(exponent);
                }
                Self::Call { args, .. } => stack.extend(args.iter()),
                Self::Quantity { magnitude, .. } => stack.push(magnitude),
                Self::Exact(_) | Self::Approx(_) | Self::Constant(_) => {}
            }
        }
        false
    }

    /// True when the expression calls `builtin` anywhere.
    pub(crate) fn contains_call(&self, builtin: BuiltinFunction) -> bool {
        match self {
            Self::Add(children) | Self::Mul(children) => {
                children.iter().any(|child| child.contains_call(builtin))
            }
            Self::Pow { base, exponent } => {
                base.contains_call(builtin) || exponent.contains_call(builtin)
            }
            Self::Call { function, args } => {
                *function == SymbolicFunction::Builtin(builtin)
                    || args.iter().any(|arg| arg.contains_call(builtin))
            }
            Self::Quantity { magnitude, .. } => magnitude.contains_call(builtin),
            Self::Exact(_) | Self::Approx(_) | Self::Symbol(_) | Self::Constant(_) => false,
        }
    }

    /// All free symbols in deterministic UTF-8 byte order.
    pub fn symbols(&self) -> BTreeSet<Symbol> {
        let mut symbols = BTreeSet::new();
        let mut stack = vec![self];
        while let Some(expr) = stack.pop() {
            match expr {
                Self::Symbol(symbol) => {
                    symbols.insert(symbol.clone());
                }
                Self::Add(children) | Self::Mul(children) => stack.extend(children.iter()),
                Self::Pow { base, exponent } => {
                    stack.push(base);
                    stack.push(exponent);
                }
                Self::Call { args, .. } => stack.extend(args.iter()),
                Self::Quantity { magnitude, .. } => stack.push(magnitude),
                Self::Exact(_) | Self::Approx(_) | Self::Constant(_) => {}
            }
        }
        symbols
    }

    /// True for the exact rational zero or canonical approximate zero.
    pub fn is_zero(&self) -> bool {
        match self {
            Self::Exact(value) => value.is_zero(),
            Self::Approx(value) => value.is_zero(),
            _ => false,
        }
    }

    /// True for the exact rational one.
    pub fn is_one(&self) -> bool {
        matches!(self, Self::Exact(value) if *value == ExactRational::one())
    }

    /// True for a constant leaf that is structurally known to be nonzero.
    pub fn is_known_nonzero(&self) -> bool {
        match self {
            Self::Exact(value) => !value.is_zero(),
            Self::Approx(value) => !value.is_zero(),
            Self::Constant(Constant::Pi | Constant::E | Constant::ImaginaryUnit) => true,
            Self::Quantity { magnitude, .. } => magnitude.is_known_nonzero(),
            _ => false,
        }
    }

    /// True for an exact rational or approximate leaf.
    pub fn is_number(&self) -> bool {
        matches!(self, Self::Exact(_) | Self::Approx(_))
    }
}

fn rank(expr: &SymbolicExpr) -> u8 {
    match expr {
        SymbolicExpr::Exact(_) => 0,
        SymbolicExpr::Approx(_) => 1,
        SymbolicExpr::Constant(_) => 2,
        SymbolicExpr::Symbol(_) => 3,
        SymbolicExpr::Call { .. } => 4,
        SymbolicExpr::Mul(_) => 5,
        SymbolicExpr::Pow { .. } => 6,
        SymbolicExpr::Add(_) => 7,
        SymbolicExpr::Quantity { .. } => 8,
    }
}

fn cmp_expr_slices(lhs: &[SymbolicExpr], rhs: &[SymbolicExpr]) -> Ordering {
    for (a, b) in lhs.iter().zip(rhs.iter()) {
        let ordering = a.cmp(b);
        if ordering != Ordering::Equal {
            return ordering;
        }
    }
    lhs.len().cmp(&rhs.len())
}

impl Ord for SymbolicExpr {
    fn cmp(&self, other: &Self) -> Ordering {
        let rank_cmp = rank(self).cmp(&rank(other));
        if rank_cmp != Ordering::Equal {
            return rank_cmp;
        }
        match (self, other) {
            (Self::Exact(a), Self::Exact(b)) => a.cmp(b),
            (Self::Approx(a), Self::Approx(b)) => a.bits().cmp(&b.bits()),
            (Self::Symbol(a), Self::Symbol(b)) => a.cmp(b),
            (Self::Constant(a), Self::Constant(b)) => a.cmp(b),
            (
                Self::Call {
                    function: f1,
                    args: a1,
                },
                Self::Call {
                    function: f2,
                    args: a2,
                },
            ) => f1.cmp(f2).then_with(|| cmp_expr_slices(a1, a2)),
            (Self::Mul(a), Self::Mul(b)) => cmp_expr_slices(a, b),
            (
                Self::Pow {
                    base: b1,
                    exponent: e1,
                },
                Self::Pow {
                    base: b2,
                    exponent: e2,
                },
            ) => b1.cmp(b2).then_with(|| e1.cmp(e2)),
            (Self::Add(a), Self::Add(b)) => cmp_expr_slices(a, b),
            (
                Self::Quantity {
                    magnitude: m1,
                    dimension: d1,
                },
                Self::Quantity {
                    magnitude: m2,
                    dimension: d2,
                },
            ) => d1.0.cmp(&d2.0).then_with(|| m1.cmp(m2)),
            _ => Ordering::Equal,
        }
    }
}

impl PartialOrd for SymbolicExpr {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl fmt::Display for SymbolicExpr {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&crate::render::render_canonical(self))
    }
}

/// Symbolic equation: both sides are canonical expressions.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Equation {
    /// Left-hand side.
    pub lhs: SymbolicExpr,
    /// Right-hand side.
    pub rhs: SymbolicExpr,
}

impl Equation {
    /// Construct an equation from raw sides after canonicalizing both.
    pub fn new(lhs: SymbolicExpr, rhs: SymbolicExpr) -> Result<Self, SymbolicError> {
        let budget = SymbolicBudget::default();
        Ok(Self {
            lhs: canonical::normalize_with_budget(&lhs, &budget)?,
            rhs: canonical::normalize_with_budget(&rhs, &budget)?,
        })
    }
}

/// Validate node/depth/term limits on an arbitrary expression tree.
pub fn validate_limits(expr: &SymbolicExpr, budget: &SymbolicBudget) -> Result<(), SymbolicError> {
    let mut nodes = 0usize;
    if within_limits(expr, budget, budget.max_depth, &mut nodes) {
        return Ok(());
    }
    limit_violation(expr, budget)
}

/// Allocation-free check of every limit; recursion is bounded by `max_depth`.
fn within_limits(
    expr: &SymbolicExpr,
    budget: &SymbolicBudget,
    depth_left: usize,
    nodes: &mut usize,
) -> bool {
    *nodes = nodes.saturating_add(1);
    if depth_left == 0 || *nodes > budget.max_nodes {
        return false;
    }
    let mut all = |children: &[SymbolicExpr]| {
        children
            .iter()
            .all(|child| within_limits(child, budget, depth_left - 1, nodes))
    };
    match expr {
        SymbolicExpr::Add(children) | SymbolicExpr::Mul(children) => {
            children.len() <= budget.max_terms && all(children)
        }
        SymbolicExpr::Call { args, .. } => all(args),
        SymbolicExpr::Pow { base, exponent } => {
            within_limits(base, budget, depth_left - 1, nodes)
                && within_limits(exponent, budget, depth_left - 1, nodes)
        }
        SymbolicExpr::Quantity {
            magnitude,
            dimension,
        } => {
            *dimension != Dimension::DIMENSIONLESS
                && within_limits(magnitude, budget, depth_left - 1, nodes)
        }
        SymbolicExpr::Exact(_)
        | SymbolicExpr::Approx(_)
        | SymbolicExpr::Symbol(_)
        | SymbolicExpr::Constant(_) => true,
    }
}

/// Report the first violated limit in the engine's traversal order.
fn limit_violation(expr: &SymbolicExpr, budget: &SymbolicBudget) -> Result<(), SymbolicError> {
    let mut nodes = 0usize;
    let mut stack = vec![(expr, 1usize)];
    while let Some((current, depth)) = stack.pop() {
        if depth > budget.max_depth {
            return Err(SymbolicError::LimitExceeded {
                kind: LimitKind::Depth,
                observed: depth as u64,
                allowed: budget.max_depth as u64,
            });
        }
        nodes = nodes.saturating_add(1);
        if nodes > budget.max_nodes {
            return Err(SymbolicError::limit(
                LimitKind::Nodes,
                nodes,
                budget.max_nodes,
            ));
        }
        match current {
            SymbolicExpr::Add(children) | SymbolicExpr::Mul(children) => {
                if children.len() > budget.max_terms {
                    return Err(SymbolicError::limit(
                        LimitKind::Terms,
                        children.len(),
                        budget.max_terms,
                    ));
                }
                for child in children {
                    stack.push((child, depth.saturating_add(1)));
                }
            }
            SymbolicExpr::Pow { base, exponent } => {
                stack.push((base, depth.saturating_add(1)));
                stack.push((exponent, depth.saturating_add(1)));
            }
            SymbolicExpr::Call { args, .. } => {
                for arg in args {
                    stack.push((arg, depth.saturating_add(1)));
                }
            }
            SymbolicExpr::Quantity {
                magnitude,
                dimension,
            } => {
                if *dimension == Dimension::DIMENSIONLESS {
                    return Err(SymbolicError::InvalidInput {
                        message: "canonical quantity must not be dimensionless".into(),
                    });
                }
                stack.push((magnitude, depth.saturating_add(1)));
            }
            SymbolicExpr::Exact(_)
            | SymbolicExpr::Approx(_)
            | SymbolicExpr::Symbol(_)
            | SymbolicExpr::Constant(_) => {}
        }
    }
    Ok(())
}

/// Validate a function call's builtin arity and dimensionless constraints.
pub(crate) fn validate_call(
    function: &SymbolicFunction,
    args: &[SymbolicExpr],
) -> Result<(), SymbolicError> {
    if let SymbolicFunction::Builtin(builtin) = function
        && !builtin.accepts(args.len())
    {
        return Err(SymbolicError::InvalidInput {
            message: format!(
                "function '{builtin}' expects {} argument(s), found {}",
                builtin.arity(),
                args.len()
            ),
        });
    }
    Ok(())
}
