//! Pure 2D structural math editor engine.
//!
//! This module implements a Mathcad-style structural math editing tree
//! ([`MathEditStmt`] / [`MathEditNode`]), cursor and selection addressing
//! ([`NodePath`] / [`EditCursor`]), keyboard/action dispatch
//! ([`StructEditor::apply`]), undo/redo snapshots, conversion to/from
//! [`mathcrab_core::Statement`] and canonical linear source, and 2D layout
//! generation ([`StructEditor::to_layout_box`]) with a [`SlotMap`] for caret
//! rendering, structural selection highlighting, and click-to-place hit
//! testing.
//!
//! This module is completely toolkit-free (zero `egui`/`eframe` dependency)
//! and can be tested headlessly.

use mathcrab_core::{
    BinOp, CompareOp, ConditionalBranch, ConditionalBranchKind, Expr, IntegralAlgorithm,
    IterationBounds, LimitDirection, LogicalOp, NameLabel, NumericEval, PRIME_OPERATOR,
    ProgramStep, Statement, SymbolicKeyword, SymbolicSpec, is_reserved_name, is_valid_identifier,
};
use mathcrab_render::{
    Accent, AccentKind, Baseline, BigOperatorBox, DerivativeBox, Height, IntegralBox, LayoutBox,
    LayoutOptions, LayoutStyle, LimitBox, Matrix, Metrics, ProgramBox, ProgramLine, Row,
    SymbolicBox, Text, TextShaper, TextStyle, Width, layout_fraction, layout_matrix,
    layout_radical, layout_subscript, layout_superscript,
};
use std::borrow::Cow;

pub use mathcrab_render::PLACEHOLDER_GLYPH;

/// Identifier token substituted for [`PLACEHOLDER_GLYPH`] when parsing a
/// canonical structural source string with unfilled slots.
///
/// The linear parser accepts identifiers, so substituting this private marker
/// lets [`StructEditor::from_source`] round-trip incomplete 2D expressions
/// (integrals with empty limits, unfinished fractions, open program blocks)
/// without falling back to a stale last-valid AST. The marker is converted
/// back to [`MathEditNode::Placeholder`] immediately after parsing and is
/// never shown to users.
pub const PLACEHOLDER_TOKEN: &str = "__mathcrab_placeholder__";

/// Internal function name used while round-tripping explicit grouping
/// parentheses through the linear parser as a one-argument call. Converted
/// immediately into [`MathEditNode::Parens`] by [`MathEditNode::from_expr`].
const GROUP_TOKEN: &str = "__mathcrab_paren__";

use crate::formatting::{
    IdentifierLabel, resolved_label_style, source_has_explicit_eval, symbolic_result_expr,
};
use crate::greek;
use crate::render_bridge::{Point, Rect};
use crate::symbolic_bridge::is_symbolic_modifier;

/// Rewrite grouping parentheses as a private one-argument call before parsing
/// so the linear parser preserves explicit `(...)` groups as
/// [`MathEditNode::Parens`] nodes. Function call and definition-header
/// parentheses stay untouched.
fn mark_grouping_parens(src: &str) -> String {
    let mut out = String::with_capacity(src.len() + 16);
    let mut prev_sig: Option<char> = None;
    let mut in_string = false;
    let mut escaped = false;
    for ch in src.chars() {
        if in_string {
            out.push(ch);
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_string = false;
                prev_sig = Some('"');
            }
            continue;
        }
        if ch == '"' {
            in_string = true;
            out.push(ch);
            continue;
        }
        if ch == '(' {
            let grouping = match prev_sig {
                None => true,
                Some(c)
                    if c.is_alphanumeric()
                        || matches!(c, '_' | '\'' | '′')
                        || matches!(c, ')' | ']' | '}' | '∫' | '∑' | '∏' | '√') =>
                {
                    false
                }
                Some(_) => true,
            };
            if grouping {
                out.push_str(GROUP_TOKEN);
            }
            out.push('(');
        } else {
            out.push(ch);
        }
        if !ch.is_whitespace() {
            prev_sig = Some(ch);
        }
    }
    out
}

/// Two-dimensional slots whose layout already groups their content.
///
/// Linear source still needs parentheses in these positions (`2 / (a+b)`,
/// `x^(n+1)`, `9.81*(m / s^2)`), but the fraction bar or raised script makes
/// them redundant on the canvas. Canonical source therefore adds exactly one
/// structural layer, and parsing removes exactly one, so parentheses typed by
/// the user survive the round trip while purely structural ones never appear.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum GroupedSlot {
    /// Numerator above a fraction bar.
    FractionNum,
    /// Denominator below a fraction bar.
    FractionDen,
    /// Raised exponent.
    PowerExp,
    /// Right-hand factor of a product.
    ProductRhs,
    /// Operand of a prefix minus or logical not.
    UnaryOperand,
    /// Matrix cell, where a bare step range would read as two cells.
    MatrixCell,
}

impl GroupedSlot {
    /// True when linear source has to parenthesize `node` in this slot even
    /// though the two-dimensional layout shows no delimiters.
    fn needs_source_parens(self, node: &MathEditNode) -> bool {
        match self {
            Self::FractionNum => node.precedence() < 2,
            Self::FractionDen => node.precedence() <= 2,
            Self::PowerExp => node.precedence() < 4 && !matches!(node, MathEditNode::Unary { .. }),
            Self::ProductRhs => node.starts_with_fraction(),
            Self::UnaryOperand => matches!(node, MathEditNode::Fraction { .. }),
            Self::MatrixCell => matches!(node, MathEditNode::Range { .. }),
        }
    }

    /// Emit canonical source for `node`, adding the structural layer.
    fn to_source(self, node: &MathEditNode) -> String {
        let text = node.to_canonical_source();
        if self.needs_source_parens(node.without_parens()) {
            format!("({text})")
        } else {
            text
        }
    }

    /// Convert a parsed operand, removing the structural layer added by
    /// [`Self::to_source`].
    fn node_from_expr(self, expr: &Expr) -> MathEditNode {
        match MathEditNode::from_expr(expr) {
            MathEditNode::Parens(inner) if self.needs_source_parens(inner.without_parens()) => {
                *inner
            }
            node => node,
        }
    }
}

/// Default maximum number of undo snapshots retained by [`StructEditor`].
pub const DEFAULT_MAX_HISTORY: usize = 200;

/// Points between a result and the caret behind it.
const RESULT_CARET_GAP: f32 = 1.5;

/// Postfix or accent operator applied to a single operand.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PostfixKind {
    /// Factorial `n!`.
    Factorial,
    /// Percent `x%`.
    Percent,
    /// Matrix transpose `Mᵀ`.
    Transpose,
    /// Matrix inverse `M⁻¹`.
    Inverse,
    /// Complex conjugate `x̄`.
    Conjugate,
    /// Element-wise vectorization `→x`.
    Vectorize,
    /// Matrix determinant `|M|` / `det(M)`.
    Determinant,
    /// Vector sum `∑v`.
    VectorSum,
}

impl PostfixKind {
    /// Canonical operator call name in the core AST.
    pub const fn operator_name(self) -> &'static str {
        match self {
            Self::Factorial => mathcrab_core::ast::operator_names::FACTORIAL,
            Self::Percent => mathcrab_core::ast::operator_names::PERCENT,
            Self::Transpose => mathcrab_core::ast::operator_names::TRANSPOSE,
            Self::Inverse => mathcrab_core::ast::operator_names::INVERSE,
            Self::Conjugate => mathcrab_core::ast::operator_names::CONJUGATE,
            Self::Vectorize => mathcrab_core::ast::operator_names::VECTORIZE,
            Self::Determinant => mathcrab_core::ast::operator_names::DETERMINANT,
            Self::VectorSum => mathcrab_core::ast::operator_names::VECTOR_SUM,
        }
    }
}

/// Infix operator joining two operands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum InfixKind {
    /// Cross product `u × v`.
    Cross,
    /// Polar composition `r ∠ θ`.
    Polar,
    /// Logical exclusive-or `p ⊕ q`.
    Xor,
    /// Set membership `x ∈ s`.
    ElementOf,
    /// Matrix row selection `M^<r>`.
    MatrixRow,
    /// Matrix column selection `M^<c>`.
    MatrixColumn,
}

impl InfixKind {
    /// Canonical operator call name in the core AST.
    pub const fn operator_name(self) -> &'static str {
        match self {
            Self::Cross => mathcrab_core::ast::operator_names::CROSS,
            Self::Polar => mathcrab_core::ast::operator_names::POLAR,
            Self::Xor => mathcrab_core::ast::operator_names::XOR,
            Self::ElementOf => mathcrab_core::ast::operator_names::ELEMENT_OF,
            Self::MatrixRow => mathcrab_core::ast::operator_names::MATRIX_ROW,
            Self::MatrixColumn => mathcrab_core::ast::operator_names::MATRIX_COL,
        }
    }
}

/// Big-operator kind for stacked-bound iteration templates.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BigOpKind {
    /// Finite sum `∑`.
    Summation,
    /// Finite product `∏`.
    Product,
}

impl BigOpKind {
    /// Operator glyph rendered on the Ribbon.
    pub const fn glyph(self) -> &'static str {
        match self {
            Self::Summation => "∑",
            Self::Product => "∏",
        }
    }
}

/// Programming statement construct inserted into a program block.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ProgramStatementKind {
    /// Local assignment `x ← expr`.
    LocalAssign,
    /// Conditional `if cond { ... }`.
    If,
    /// `else if cond { ... }` branch on the enclosing `if`.
    ElseIf,
    /// Independent `also if cond { ... }` branch on the enclosing `if`.
    AlsoIf,
    /// Trailing `else { ... }` body on the enclosing `if`.
    Else,
    /// Counted/range `for` loop.
    For,
    /// Condition `while` loop.
    While,
    /// `return expr`.
    Return,
    /// `break` out of the innermost loop.
    Break,
    /// `continue` the next iteration.
    Continue,
    /// `try { ... } on error { ... }`.
    Try,
}

/// Editable conditional branch inside a program `if` step.
#[derive(Debug, Clone, PartialEq)]
pub struct ConditionalEdit {
    /// Branch flavour (`else if` or `also if`).
    pub kind: ConditionalBranchKind,
    /// Branch condition expression.
    pub condition: MathEditNode,
    /// Steps executed when the branch condition holds.
    pub body: Vec<ProgramStepEdit>,
}

/// Editable program step corresponding to a [`mathcrab_core::ProgramStep`].
#[derive(Debug, Clone, PartialEq)]
pub enum ProgramStepEdit {
    /// A bare expression step.
    Expr(MathEditNode),
    /// Local assignment `target ← expr`.
    LocalAssign {
        /// Assignment target (identifier or indexed expression).
        target: MathEditNode,
        /// Right-hand side expression.
        expr: MathEditNode,
    },
    /// Conditional statement.
    If {
        /// Leading `if` condition.
        condition: MathEditNode,
        /// Leading `if` body steps.
        then_body: Vec<ProgramStepEdit>,
        /// `else if` / `also if` branches.
        branches: Vec<ConditionalEdit>,
        /// Optional trailing `else` body.
        else_body: Option<Vec<ProgramStepEdit>>,
    },
    /// `for var in iterable { body }` loop.
    For {
        /// Loop variable slot.
        var: MathEditNode,
        /// Iterable expression.
        iterable: MathEditNode,
        /// Loop body steps.
        body: Vec<ProgramStepEdit>,
    },
    /// `while condition { body }` loop.
    While {
        /// Loop condition.
        condition: MathEditNode,
        /// Loop body steps.
        body: Vec<ProgramStepEdit>,
    },
    /// `try { body } on error { on_error }` step.
    Try {
        /// Protected body steps.
        body: Vec<ProgramStepEdit>,
        /// Error-handler steps.
        on_error: Vec<ProgramStepEdit>,
    },
    /// `return expr`.
    Return(MathEditNode),
    /// `break`.
    Break,
    /// `continue`.
    Continue,
}

/// One addressing segment inside a [`ProgramPath`].
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum ProgramSegment {
    /// Index of a step within the current block.
    Step(usize),
    /// Leading `if` then-body.
    Then,
    /// Trailing `else` body.
    Else,
    /// Loop or try body.
    Body,
    /// `try` error-handler body.
    OnError,
    /// Index of a conditional branch in an `if` step.
    Branch(usize),
    /// Field: condition.
    Condition,
    /// Field: iterable.
    Iterable,
    /// Field: loop variable.
    Var,
    /// Field: local-assign target.
    Target,
    /// Field: local-assign / return / step expression.
    Expr,
}

/// Path from a program root into nested steps and fields.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Default)]
pub struct ProgramPath(pub Vec<ProgramSegment>);

impl ProgramPath {
    /// Construct an empty program path.
    pub fn new() -> Self {
        Self(Vec::new())
    }

    /// Return a copy with `segment` appended.
    pub fn with(&self, segment: ProgramSegment) -> Self {
        let mut segments = self.0.clone();
        segments.push(segment);
        Self(segments)
    }

    /// Append the first editable field of a program statement kind.
    fn with_kind_field(&self, kind: ProgramStatementKind) -> Self {
        match kind {
            ProgramStatementKind::LocalAssign => self.with(ProgramSegment::Target),
            ProgramStatementKind::If | ProgramStatementKind::While => {
                self.with(ProgramSegment::Condition)
            }
            ProgramStatementKind::For => self.with(ProgramSegment::Var),
            ProgramStatementKind::Try => self
                .with(ProgramSegment::Body)
                .with(ProgramSegment::Step(0)),
            ProgramStatementKind::Else => self
                .with(ProgramSegment::Else)
                .with(ProgramSegment::Step(0)),
            ProgramStatementKind::ElseIf | ProgramStatementKind::AlsoIf => self
                .with(ProgramSegment::Branch(0))
                .with(ProgramSegment::Condition),
            ProgramStatementKind::Return
            | ProgramStatementKind::Break
            | ProgramStatementKind::Continue => self.clone(),
        }
    }
}

/// Program statement kind that Mathcad Prime's ConvertToOperator keyword text
/// names, from `DefaultDescriptorTable`'s `OperatorText` values.
fn program_operator_kind(name: &str) -> Option<ProgramStatementKind> {
    Some(match name.trim() {
        "if" => ProgramStatementKind::If,
        "else" => ProgramStatementKind::Else,
        "elseif" => ProgramStatementKind::ElseIf,
        "alsoif" => ProgramStatementKind::AlsoIf,
        "for" => ProgramStatementKind::For,
        "while" => ProgramStatementKind::While,
        "return" => ProgramStatementKind::Return,
        "break" => ProgramStatementKind::Break,
        "continue" => ProgramStatementKind::Continue,
        "try" => ProgramStatementKind::Try,
        _ => return None,
    })
}

/// Editable symbolic keyword command in a `→` keyword stack.
#[derive(Debug, Clone, PartialEq)]
pub struct SymbolicKeywordEdit {
    /// Keyword name leaf (token or placeholder).
    pub name: MathEditNode,
    /// Optional keyword argument expressions.
    pub args: Vec<MathEditNode>,
}

/// Unary operator in the structural editing tree.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum UnaryOp {
    /// Arithmetic negation (`-x`).
    Neg,
    /// Logical negation (`!x`).
    Not,
}

/// Inline binary operator in the structural editing tree.
///
/// Division (`/`) is represented as [`MathEditNode::Fraction`] and
/// exponentiation (`^`) as [`MathEditNode::Power`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BinaryOp {
    /// Addition (`+`).
    Add,
    /// Subtraction (`-`).
    Sub,
    /// Multiplication (`*`).
    Mul,
}

impl BinaryOp {
    fn precedence(self) -> u8 {
        match self {
            Self::Add | Self::Sub => 1,
            Self::Mul => 2,
        }
    }

    fn to_core(self) -> BinOp {
        match self {
            Self::Add => BinOp::Add,
            Self::Sub => BinOp::Sub,
            Self::Mul => BinOp::Mul,
        }
    }

    fn display_glyph(self) -> &'static str {
        match self {
            Self::Add => "+",
            Self::Sub => "−",
            Self::Mul => "·",
        }
    }

    fn source_op(self) -> &'static str {
        match self {
            Self::Add => " + ",
            Self::Sub => " - ",
            Self::Mul => " * ",
        }
    }
}

/// A node in the 2D structural math editing tree.
#[derive(Debug, Clone, PartialEq)]
pub enum MathEditNode {
    /// An empty fillable slot (`▯`).
    Placeholder,
    /// A number, identifier, boolean, or unit token currently being typed.
    Token(String),
    /// A unary operator applied to an operand.
    Unary {
        /// The unary operator.
        op: UnaryOp,
        /// The operand expression.
        operand: Box<MathEditNode>,
    },
    /// An inline binary operation (`+`, `-`, `*`).
    Binary {
        /// The binary operator.
        op: BinaryOp,
        /// Left-hand operand.
        lhs: Box<MathEditNode>,
        /// Right-hand operand.
        rhs: Box<MathEditNode>,
        /// True when the equation break operator (`Ctrl+Shift+Enter`) wraps
        /// this operator onto a second line (`LB_ADDITION` et al.).
        line_break: bool,
    },
    /// A stacked 2D fraction (`num / den`).
    Fraction {
        /// Numerator expression.
        num: Box<MathEditNode>,
        /// Denominator expression.
        den: Box<MathEditNode>,
    },
    /// A raised exponent (`base ^ exp`).
    Power {
        /// Base expression.
        base: Box<MathEditNode>,
        /// Exponent expression.
        exp: Box<MathEditNode>,
    },
    /// A square root (`\radicand`).
    Sqrt(Box<MathEditNode>),
    /// An `n`-th root with explicit degree index.
    NthRoot {
        /// Root degree index.
        index: Box<MathEditNode>,
        /// Expression under the radical bar.
        radicand: Box<MathEditNode>,
    },
    /// Explicit grouping parentheses `(inner)`.
    Parens(Box<MathEditNode>),
    /// Absolute value bars `|inner|`.
    Abs(Box<MathEditNode>),
    /// Function call `name(args...)`.
    Call {
        /// Function name.
        name: String,
        /// Argument list in source order.
        args: Vec<MathEditNode>,
    },
    /// Indexing / subscript access `target[indices...]`.
    Index {
        /// Indexed expression.
        target: Box<MathEditNode>,
        /// One or more index expressions.
        indices: Vec<MathEditNode>,
    },
    /// A 2D matrix or vector grid in row-major order.
    Matrix {
        /// Number of rows (`>= 1`).
        rows: usize,
        /// Number of columns (`>= 1`).
        cols: usize,
        /// Row-major cell nodes (`cells.len() == rows * cols`).
        cells: Vec<MathEditNode>,
    },
    /// Comparison expression (`==`, `!=`, `<`, `<=`, `>`, `>=`).
    Compare {
        /// Comparison operator.
        op: CompareOp,
        /// Left-hand operand.
        lhs: Box<MathEditNode>,
        /// Right-hand operand.
        rhs: Box<MathEditNode>,
    },
    /// Short-circuiting logical expression (`&&`, `||`).
    Logical {
        /// Logical operator.
        op: LogicalOp,
        /// Left-hand operand.
        lhs: Box<MathEditNode>,
        /// Right-hand operand.
        rhs: Box<MathEditNode>,
    },
    /// Inclusive range expression `start..end` or `start, next .. end`.
    Range {
        /// First value in the range.
        start: Box<MathEditNode>,
        /// Optional second value defining step size.
        next: Option<Box<MathEditNode>>,
        /// Inclusive last value.
        end: Box<MathEditNode>,
    },
    /// String literal (stored unescaped).
    StringLit(String),
    /// Postfix/accent operator applied to an operand.
    Postfix {
        /// Operator kind.
        op: PostfixKind,
        /// Operand expression.
        operand: Box<MathEditNode>,
    },
    /// Infix operator joining a left and right operand.
    Infix {
        /// Operator kind.
        op: InfixKind,
        /// Left-hand operand.
        lhs: Box<MathEditNode>,
        /// Right-hand operand.
        rhs: Box<MathEditNode>,
    },
    /// Derivative or partial derivative operator with editable variable/body.
    Derivative {
        /// True for `∂/∂x`, false for `d/dx`.
        partial: bool,
        /// Differentiation variable slot.
        var: Box<MathEditNode>,
        /// Optional derivative order slot.
        order: Option<Box<MathEditNode>>,
        /// Differentiated expression body.
        body: Box<MathEditNode>,
    },
    /// Definite integral `∫_{lower}^{upper} body d(var)`.
    Integral {
        /// Integration variable slot.
        var: Box<MathEditNode>,
        /// Lower limit slot.
        lower: Box<MathEditNode>,
        /// Upper limit slot.
        upper: Box<MathEditNode>,
        /// Integrand expression.
        body: Box<MathEditNode>,
    },
    /// Summation or product with stacked bounds.
    BigOperator {
        /// Summation or product.
        kind: BigOpKind,
        /// Bound index variable slot.
        var: Box<MathEditNode>,
        /// Lower bound (or range iterable when `upper` is `None`).
        lower: Box<MathEditNode>,
        /// Optional upper bound.
        upper: Option<Box<MathEditNode>>,
        /// Summand or product factor.
        body: Box<MathEditNode>,
    },
    /// Limit `lim_{var → target} body`.
    Limit {
        /// Limit variable slot.
        var: Box<MathEditNode>,
        /// Target point slot.
        target: Box<MathEditNode>,
        /// Approach direction.
        direction: LimitDirection,
        /// Body expression.
        body: Box<MathEditNode>,
    },
    /// Numeric gradient `∇_{vars} body`.
    Gradient {
        /// Differentiation variables.
        vars: Vec<MathEditNode>,
        /// Scalar body expression.
        body: Box<MathEditNode>,
    },
    /// Mathcad program block with an editable vertical-bar step list.
    Program(Vec<ProgramStepEdit>),
}

impl MathEditNode {
    /// True if this node or any descendant is [`MathEditNode::Placeholder`].
    pub fn has_placeholders(&self) -> bool {
        match self {
            Self::Placeholder => true,
            Self::Token(_) | Self::StringLit(_) => false,
            Self::Unary { operand, .. }
            | Self::Sqrt(operand)
            | Self::Parens(operand)
            | Self::Abs(operand) => operand.has_placeholders(),
            Self::Binary { lhs, rhs, .. }
            | Self::Compare { lhs, rhs, .. }
            | Self::Logical { lhs, rhs, .. } => lhs.has_placeholders() || rhs.has_placeholders(),
            Self::Fraction { num, den } => num.has_placeholders() || den.has_placeholders(),
            Self::Power { base, exp } => base.has_placeholders() || exp.has_placeholders(),
            Self::NthRoot { index, radicand } => {
                index.has_placeholders() || radicand.has_placeholders()
            }
            Self::Call { args, .. } => args.iter().any(Self::has_placeholders),
            Self::Index { target, indices } => {
                target.has_placeholders() || indices.iter().any(Self::has_placeholders)
            }
            Self::Matrix { cells, .. } => cells.iter().any(Self::has_placeholders),
            Self::Range { start, next, end } => {
                start.has_placeholders()
                    || next.as_deref().is_some_and(Self::has_placeholders)
                    || end.has_placeholders()
            }
            Self::Postfix { operand, .. } => operand.has_placeholders(),
            Self::Infix { lhs, rhs, .. } => lhs.has_placeholders() || rhs.has_placeholders(),
            Self::Derivative {
                var, order, body, ..
            } => {
                var.has_placeholders()
                    || order.as_deref().is_some_and(Self::has_placeholders)
                    || body.has_placeholders()
            }
            Self::Integral {
                var,
                lower,
                upper,
                body,
            } => {
                var.has_placeholders()
                    || lower.has_placeholders()
                    || upper.has_placeholders()
                    || body.has_placeholders()
            }
            Self::BigOperator {
                var,
                lower,
                upper,
                body,
                ..
            } => {
                var.has_placeholders()
                    || lower.has_placeholders()
                    || upper.as_deref().is_some_and(Self::has_placeholders)
                    || body.has_placeholders()
            }
            Self::Limit {
                var, target, body, ..
            } => var.has_placeholders() || target.has_placeholders() || body.has_placeholders(),
            Self::Gradient { vars, body } => {
                vars.iter().any(Self::has_placeholders) || body.has_placeholders()
            }
            Self::Program(steps) => {
                steps.is_empty() || steps.iter().any(ProgramStepEdit::has_placeholders)
            }
        }
    }

    /// True if this node is a leaf edit slot (`Placeholder`, `Token`, or `StringLit`).
    pub fn is_leaf(&self) -> bool {
        matches!(
            self,
            Self::Placeholder | Self::Token(_) | Self::StringLit(_)
        )
    }

    /// True for operators written on one line, whose operands are visited one
    /// by one instead of being crossed as a unit.
    fn is_inline_operator(&self) -> bool {
        matches!(
            self,
            Self::Unary { .. }
                | Self::Binary { .. }
                | Self::Infix { .. }
                | Self::Compare { .. }
                | Self::Logical { .. }
                | Self::Range { .. }
                | Self::Program(_)
        )
    }

    /// Character count of editable text for leaf nodes, or `0` otherwise.
    pub fn leaf_char_len(&self) -> usize {
        match self {
            Self::Token(s) => name_len(s),
            Self::StringLit(s) => s.chars().count(),
            _ => 0,
        }
    }

    /// Borrow the innermost node below any explicit parentheses.
    fn without_parens(&self) -> &Self {
        let mut node = self;
        while let Self::Parens(inner) = node {
            node = inner;
        }
        node
    }

    /// True for a fraction, or a product whose leftmost factor is one.
    fn starts_with_fraction(&self) -> bool {
        match self {
            Self::Fraction { .. } => true,
            Self::Binary {
                op: BinaryOp::Mul,
                lhs,
                ..
            } => lhs.starts_with_fraction(),
            _ => false,
        }
    }

    /// True for a disjunction used directly as an operand of `∧`, which binds
    /// tighter and therefore needs visible parentheses around it.
    fn is_loose_disjunction(&self, parent: LogicalOp) -> bool {
        parent == LogicalOp::And
            && matches!(
                self,
                Self::Logical {
                    op: LogicalOp::Or,
                    ..
                }
            )
    }

    fn precedence(&self) -> u8 {
        match self {
            Self::Placeholder
            | Self::Token(_)
            | Self::StringLit(_)
            | Self::Sqrt(_)
            | Self::NthRoot { .. }
            | Self::Parens(_)
            | Self::Abs(_)
            | Self::Call { .. }
            | Self::Index { .. }
            | Self::Matrix { .. }
            | Self::Postfix { .. } => 5,
            Self::Power { .. }
            | Self::Derivative { .. }
            | Self::Integral { .. }
            | Self::BigOperator { .. }
            | Self::Limit { .. }
            | Self::Gradient { .. }
            | Self::Program(_) => 4,
            Self::Unary { .. } => 3,
            Self::Fraction { .. }
            | Self::Binary {
                op: BinaryOp::Mul, ..
            }
            | Self::Infix { .. } => 2,
            Self::Binary {
                op: BinaryOp::Add | BinaryOp::Sub,
                ..
            } => 1,
            Self::Range { .. } | Self::Compare { .. } | Self::Logical { .. } => 0,
        }
    }

    /// Convert this node into a core [`Expr`], returning `None` if any
    /// [`MathEditNode::Placeholder`] or unparseable token is present.
    pub fn to_expr(&self) -> Option<Expr> {
        match self {
            Self::Placeholder => None,
            Self::Token(raw) => parse_token_to_expr(raw),
            Self::StringLit(s) => Some(Expr::String(s.clone())),
            Self::Unary { op, operand } => {
                let inner = Box::new(operand.to_expr()?);
                Some(match op {
                    UnaryOp::Neg => Expr::Neg(inner),
                    UnaryOp::Not => Expr::Not(inner),
                })
            }
            Self::Binary { op, lhs, rhs, .. } => Some(Expr::Binary {
                op: op.to_core(),
                lhs: Box::new(lhs.to_expr()?),
                rhs: Box::new(rhs.to_expr()?),
            }),
            Self::Fraction { num, den } => Some(Expr::Binary {
                op: BinOp::Div,
                lhs: Box::new(num.to_expr()?),
                rhs: Box::new(den.to_expr()?),
            }),
            Self::Power { base, exp } => Some(Expr::Binary {
                op: BinOp::Pow,
                lhs: Box::new(base.to_expr()?),
                rhs: Box::new(exp.to_expr()?),
            }),
            Self::Sqrt(radicand) => Some(Expr::Call {
                name: "sqrt".into(),
                args: vec![radicand.to_expr()?],
            }),
            Self::NthRoot { index, radicand } => {
                let rad = radicand.to_expr()?;
                let idx = index.to_expr()?;
                Some(Expr::Binary {
                    op: BinOp::Pow,
                    lhs: Box::new(rad),
                    rhs: Box::new(Expr::Binary {
                        op: BinOp::Div,
                        lhs: Box::new(Expr::Number(1.0)),
                        rhs: Box::new(idx),
                    }),
                })
            }
            Self::Parens(inner) => inner.to_expr(),
            Self::Abs(inner) => Some(Expr::Call {
                name: "abs".into(),
                args: vec![inner.to_expr()?],
            }),
            Self::Call { name, args } => {
                if !is_valid_identifier(name) || is_reserved_name(name) {
                    return None;
                }
                let mut converted = Vec::with_capacity(args.len());
                for arg in args {
                    converted.push(arg.to_expr()?);
                }
                Some(Expr::Call {
                    name: name.clone(),
                    args: converted,
                })
            }
            Self::Index { target, indices } => {
                if indices.is_empty() {
                    return None;
                }
                let target_expr = Box::new(target.to_expr()?);
                let mut idx_exprs = Vec::with_capacity(indices.len());
                for idx in indices {
                    idx_exprs.push(idx.to_expr()?);
                }
                Some(Expr::Index {
                    target: target_expr,
                    indices: idx_exprs,
                })
            }
            Self::Matrix { rows, cols, cells } => {
                if *rows == 0 || *cols == 0 || cells.len() != rows.saturating_mul(*cols) {
                    return None;
                }
                let mut data = Vec::with_capacity(cells.len());
                for cell in cells {
                    data.push(cell.to_expr()?);
                }
                Some(Expr::Matrix {
                    rows: *rows,
                    cols: *cols,
                    data,
                })
            }
            Self::Compare { op, lhs, rhs } => Some(Expr::Compare {
                op: *op,
                lhs: Box::new(lhs.to_expr()?),
                rhs: Box::new(rhs.to_expr()?),
            }),
            Self::Logical { op, lhs, rhs } => Some(Expr::Logical {
                op: *op,
                lhs: Box::new(lhs.to_expr()?),
                rhs: Box::new(rhs.to_expr()?),
            }),
            Self::Range { start, next, end } => {
                let start_expr = Box::new(start.to_expr()?);
                let next_expr = match next {
                    Some(n) => Some(Box::new(n.to_expr()?)),
                    None => None,
                };
                let end_expr = Box::new(end.to_expr()?);
                Some(Expr::Range {
                    start: start_expr,
                    next: next_expr,
                    end: end_expr,
                })
            }
            Self::Postfix { op, operand } => {
                let operand = operand.to_expr()?;
                Some(Expr::operator_call(op.operator_name(), vec![operand]))
            }
            Self::Infix { op, lhs, rhs } => {
                let lhs = lhs.to_expr()?;
                let rhs = rhs.to_expr()?;
                Some(Expr::operator_call(op.operator_name(), vec![lhs, rhs]))
            }
            Self::Derivative {
                partial,
                var,
                order,
                body,
            } => {
                let var = token_identifier(var)?;
                let order = match order {
                    Some(order) => Some(Box::new(order.to_expr()?)),
                    None => None,
                };
                let body = Box::new(body.to_expr()?);
                Some(if *partial {
                    Expr::PartialDerivative { var, order, body }
                } else {
                    Expr::Derivative { var, order, body }
                })
            }
            Self::Integral {
                var,
                lower,
                upper,
                body,
            } => Some(Expr::Integral {
                var: token_identifier(var)?,
                lower: Box::new(lower.to_expr()?),
                upper: Box::new(upper.to_expr()?),
                body: Box::new(body.to_expr()?),
                algorithm: IntegralAlgorithm::Auto,
            }),
            Self::BigOperator {
                kind,
                var,
                lower,
                upper,
                body,
            } => {
                let var = token_identifier(var)?;
                let body = Box::new(body.to_expr()?);
                let bounds = match upper {
                    Some(upper) => IterationBounds::Bounds {
                        lower: Box::new(lower.to_expr()?),
                        upper: Box::new(upper.to_expr()?),
                    },
                    None => IterationBounds::Range(Box::new(lower.to_expr()?)),
                };
                Some(match kind {
                    BigOpKind::Summation => Expr::Summation { var, bounds, body },
                    BigOpKind::Product => Expr::Product { var, bounds, body },
                })
            }
            Self::Limit {
                var,
                target,
                direction,
                body,
            } => Some(Expr::Limit {
                var: token_identifier(var)?,
                target: Box::new(target.to_expr()?),
                direction: *direction,
                body: Box::new(body.to_expr()?),
            }),
            Self::Gradient { vars, body } => {
                let mut converted = Vec::with_capacity(vars.len());
                for var in vars {
                    converted.push(token_identifier(var)?);
                }
                Some(Expr::Gradient {
                    vars: converted,
                    body: Box::new(body.to_expr()?),
                })
            }
            Self::Program(steps) => Some(Expr::Program(program_steps_to_core(steps)?)),
        }
    }

    /// Build a [`MathEditNode`] from a core [`Expr`].
    pub fn from_expr(expr: &Expr) -> Self {
        if let Expr::Call { name, args } = expr
            && name == GROUP_TOKEN
            && args.len() == 1
        {
            return Self::Parens(Box::new(Self::from_expr(&args[0])));
        }
        match expr {
            Expr::Number(n) => Self::Token(n.to_string()),
            Expr::Bool(b) => Self::Token(if *b { "true" } else { "false" }.into()),
            Expr::String(s) => Self::StringLit(s.clone()),
            Expr::AffineQuantity { value, unit } => Self::Token(format!("{value} {unit}")),
            Expr::Ident(name) => Self::Token(name.clone()),
            Expr::Neg(inner) => Self::Unary {
                op: UnaryOp::Neg,
                operand: Box::new(GroupedSlot::UnaryOperand.node_from_expr(inner)),
            },
            Expr::Not(inner) => Self::Unary {
                op: UnaryOp::Not,
                operand: Box::new(GroupedSlot::UnaryOperand.node_from_expr(inner)),
            },
            Expr::Call { name, args } => {
                if name == "sqrt" && args.len() == 1 {
                    return Self::Sqrt(Box::new(Self::from_expr(&args[0])));
                }
                if name == "abs" && args.len() == 1 {
                    return Self::Abs(Box::new(Self::from_expr(&args[0])));
                }
                if let Some(op) = postfix_kind_for_name(name)
                    && args.len() == 1
                {
                    return Self::Postfix {
                        op,
                        operand: Box::new(Self::from_expr(&args[0])),
                    };
                }
                if let Some(op) = infix_kind_for_name(name)
                    && args.len() == 2
                {
                    return Self::Infix {
                        op,
                        lhs: Box::new(Self::from_expr(&args[0])),
                        rhs: Box::new(Self::from_expr(&args[1])),
                    };
                }
                Self::Call {
                    name: name.clone(),
                    args: args.iter().map(Self::from_expr).collect(),
                }
            }
            Expr::Binary { op, lhs, rhs } => match op {
                BinOp::Div => Self::Fraction {
                    num: Box::new(GroupedSlot::FractionNum.node_from_expr(lhs)),
                    den: Box::new(GroupedSlot::FractionDen.node_from_expr(rhs)),
                },
                BinOp::Pow => Self::Power {
                    base: Box::new(Self::from_expr(lhs)),
                    exp: Box::new(GroupedSlot::PowerExp.node_from_expr(rhs)),
                },
                BinOp::Add => Self::Binary {
                    op: BinaryOp::Add,
                    lhs: Box::new(Self::from_expr(lhs)),
                    rhs: Box::new(Self::from_expr(rhs)),
                    line_break: false,
                },
                BinOp::Sub => Self::Binary {
                    op: BinaryOp::Sub,
                    lhs: Box::new(Self::from_expr(lhs)),
                    rhs: Box::new(Self::from_expr(rhs)),
                    line_break: false,
                },
                BinOp::Mul => Self::Binary {
                    op: BinaryOp::Mul,
                    lhs: Box::new(Self::from_expr(lhs)),
                    rhs: Box::new(GroupedSlot::ProductRhs.node_from_expr(rhs)),
                    line_break: false,
                },
            },
            Expr::Compare { op, lhs, rhs } => Self::Compare {
                op: *op,
                lhs: Box::new(Self::from_expr(lhs)),
                rhs: Box::new(Self::from_expr(rhs)),
            },
            Expr::Logical { op, lhs, rhs } => Self::Logical {
                op: *op,
                lhs: Box::new(Self::from_expr(lhs)),
                rhs: Box::new(Self::from_expr(rhs)),
            },
            Expr::Vector(items) => {
                let rows = items.len().max(1);
                let cells = if items.is_empty() {
                    vec![Self::Placeholder]
                } else {
                    items
                        .iter()
                        .map(|cell| GroupedSlot::MatrixCell.node_from_expr(cell))
                        .collect()
                };
                Self::Matrix {
                    rows,
                    cols: 1,
                    cells,
                }
            }
            Expr::Matrix { rows, cols, data } => {
                if *rows == 0 || *cols == 0 || data.len() != rows.saturating_mul(*cols) {
                    Self::Matrix {
                        rows: 1,
                        cols: 1,
                        cells: vec![Self::Placeholder],
                    }
                } else {
                    Self::Matrix {
                        rows: *rows,
                        cols: *cols,
                        cells: data
                            .iter()
                            .map(|cell| GroupedSlot::MatrixCell.node_from_expr(cell))
                            .collect(),
                    }
                }
            }
            Expr::Range { start, next, end } => Self::Range {
                start: Box::new(Self::from_expr(start)),
                next: next.as_deref().map(|n| Box::new(Self::from_expr(n))),
                end: Box::new(Self::from_expr(end)),
            },
            Expr::Index { target, indices } => Self::Index {
                target: Box::new(Self::from_expr(target)),
                indices: indices.iter().map(Self::from_expr).collect(),
            },
            Expr::Derivative { var, order, body }
            | Expr::PartialDerivative { var, order, body } => Self::Derivative {
                partial: matches!(expr, Expr::PartialDerivative { .. }),
                var: Box::new(Self::Token(var.clone())),
                order: order
                    .as_deref()
                    .map(|order| Box::new(Self::from_expr(order))),
                body: Box::new(Self::from_expr(body)),
            },
            Expr::Integral {
                var,
                lower,
                upper,
                body,
                ..
            } => Self::Integral {
                var: Box::new(Self::Token(var.clone())),
                lower: Box::new(Self::from_expr(lower)),
                upper: Box::new(Self::from_expr(upper)),
                body: Box::new(Self::from_expr(body)),
            },
            Expr::Summation { var, bounds, body } | Expr::Product { var, bounds, body } => {
                let kind = if matches!(expr, Expr::Product { .. }) {
                    BigOpKind::Product
                } else {
                    BigOpKind::Summation
                };
                let (lower, upper) = match bounds {
                    IterationBounds::Bounds { lower, upper } => (
                        Self::from_expr(lower),
                        Some(Box::new(Self::from_expr(upper))),
                    ),
                    IterationBounds::Range(range) => (Self::from_expr(range), None),
                };
                Self::BigOperator {
                    kind,
                    var: Box::new(Self::Token(var.clone())),
                    lower: Box::new(lower),
                    upper,
                    body: Box::new(Self::from_expr(body)),
                }
            }
            Expr::Limit {
                var,
                target,
                direction,
                body,
            } => Self::Limit {
                var: Box::new(Self::Token(var.clone())),
                target: Box::new(Self::from_expr(target)),
                direction: *direction,
                body: Box::new(Self::from_expr(body)),
            },
            Expr::Gradient { vars, body } => Self::Gradient {
                vars: vars.iter().map(|var| Self::Token(var.clone())).collect(),
                body: Box::new(Self::from_expr(body)),
            },
            Expr::Program(steps) => Self::Program(program_steps_from_core(steps)),
        }
    }

    /// Render this node as canonical linear Mathcrab source.
    pub fn to_canonical_source(&self) -> String {
        match self {
            Self::Placeholder => PLACEHOLDER_GLYPH.into(),
            Self::Token(s) => s.clone(),
            Self::StringLit(s) => format!("{s:?}"),
            Self::Unary { op, operand } => {
                let prefix = match op {
                    UnaryOp::Neg => "-",
                    UnaryOp::Not => "!",
                };
                let inner = GroupedSlot::UnaryOperand.to_source(operand);
                if operand.precedence() < 3 && !matches!(**operand, Self::Fraction { .. }) {
                    format!("{prefix}({inner})")
                } else {
                    format!("{prefix}{inner}")
                }
            }
            Self::Binary { op, lhs, rhs, .. } => {
                let left = format_binary_child(lhs, *op, false);
                let right = format_binary_child(rhs, *op, true);
                format!("{left}{}{right}", op.source_op())
            }
            Self::Fraction { num, den } => {
                let n = GroupedSlot::FractionNum.to_source(num);
                let d = GroupedSlot::FractionDen.to_source(den);
                format!("{n} / {d}")
            }
            Self::Power { base, exp } => {
                let b = if base.precedence() < 5 {
                    format!("({})", base.to_canonical_source())
                } else {
                    base.to_canonical_source()
                };
                let e = GroupedSlot::PowerExp.to_source(exp);
                format!("{b}^{e}")
            }
            Self::Sqrt(rad) => format!("sqrt({})", rad.to_canonical_source()),
            Self::NthRoot { index, radicand } => {
                let r = if radicand.precedence() < 5 {
                    format!("({})", radicand.to_canonical_source())
                } else {
                    radicand.to_canonical_source()
                };
                format!("{r}^(1 / {})", index.to_canonical_source())
            }
            Self::Parens(inner) => format!("({})", inner.to_canonical_source()),
            Self::Abs(inner) => format!("abs({})", inner.to_canonical_source()),
            Self::Call { name, args } => {
                let parts: Vec<String> = args.iter().map(Self::to_canonical_source).collect();
                format!("{name}({})", parts.join(", "))
            }
            Self::Index { target, indices } => {
                let t = if target.precedence() < 5 {
                    format!("({})", target.to_canonical_source())
                } else {
                    target.to_canonical_source()
                };
                let parts: Vec<String> = indices.iter().map(Self::to_canonical_source).collect();
                format!("{t}[{}]", parts.join(", "))
            }
            Self::Matrix { rows, cols, cells } => {
                let mut row_strs = Vec::with_capacity(*rows);
                for r in 0..*rows {
                    let mut col_strs = Vec::with_capacity(*cols);
                    for c in 0..*cols {
                        let cell = cells.get(r * *cols + c).unwrap_or(&Self::Placeholder);
                        col_strs.push(GroupedSlot::MatrixCell.to_source(cell));
                    }
                    row_strs.push(col_strs.join(", "));
                }
                // `[a, b]` is a column vector; a lone row keeps its shape with
                // a trailing separator.
                let row_mark = if *rows == 1 && *cols > 1 { ";" } else { "" };
                format!("[{}{row_mark}]", row_strs.join("; "))
            }
            Self::Compare { op, lhs, rhs } => {
                let sym = compare_op_str(*op);
                format!(
                    "{} {sym} {}",
                    lhs.to_canonical_source(),
                    rhs.to_canonical_source()
                )
            }
            Self::Logical { op, lhs, rhs } => {
                let sym = match op {
                    LogicalOp::And => "&&",
                    LogicalOp::Or => "||",
                };
                let side = |node: &Self| {
                    let text = node.to_canonical_source();
                    if node.is_loose_disjunction(*op) {
                        format!("({text})")
                    } else {
                        text
                    }
                };
                format!("{} {sym} {}", side(lhs), side(rhs))
            }
            Self::Range { start, next, end } => match next {
                Some(n) => format!(
                    "{}, {} .. {}",
                    start.to_canonical_source(),
                    n.to_canonical_source(),
                    end.to_canonical_source()
                ),
                None => format!(
                    "{}..{}",
                    start.to_canonical_source(),
                    end.to_canonical_source()
                ),
            },
            Self::Postfix { op, operand } => {
                let inner = paren_child(operand, 5);
                match op {
                    PostfixKind::Factorial => format!("{inner}!"),
                    PostfixKind::Percent => format!("{inner}%"),
                    PostfixKind::Transpose => format!("{inner}ᵀ"),
                    PostfixKind::Inverse => format!("{inner}⁻¹"),
                    PostfixKind::Conjugate => format!("{inner}\u{0304}"),
                    PostfixKind::Vectorize => format!("→{inner}"),
                    PostfixKind::Determinant => format!("det({})", operand.to_canonical_source()),
                    PostfixKind::VectorSum => {
                        format!("vector_sum({})", operand.to_canonical_source())
                    }
                }
            }
            Self::Infix { op, lhs, rhs } => {
                let left = paren_child(lhs, 2);
                let right = paren_child(rhs, 2);
                match op {
                    InfixKind::Cross => format!("{left} × {right}"),
                    InfixKind::Polar => format!("{left} ∠ {right}"),
                    InfixKind::Xor => format!("{left} ⊕ {right}"),
                    InfixKind::ElementOf => format!("{left} ∈ {right}"),
                    InfixKind::MatrixRow => format!(
                        "matrow({}, {})",
                        lhs.to_canonical_source(),
                        rhs.to_canonical_source()
                    ),
                    InfixKind::MatrixColumn => format!(
                        "matcol({}, {})",
                        lhs.to_canonical_source(),
                        rhs.to_canonical_source()
                    ),
                }
            }
            Self::Derivative {
                partial,
                var,
                order,
                body,
            } => {
                let name = if *partial { "pdiff" } else { "diff" };
                match order {
                    Some(order) => format!(
                        "{name}({}, {}, {})",
                        body.to_canonical_source(),
                        var.to_canonical_source(),
                        order.to_canonical_source()
                    ),
                    None => format!(
                        "{name}({}, {})",
                        body.to_canonical_source(),
                        var.to_canonical_source()
                    ),
                }
            }
            Self::Integral {
                var,
                lower,
                upper,
                body,
            } => format!(
                "∫({}, {}, {}, {})",
                body.to_canonical_source(),
                var.to_canonical_source(),
                lower.to_canonical_source(),
                upper.to_canonical_source()
            ),
            Self::BigOperator {
                kind,
                var,
                lower,
                upper,
                body,
            } => {
                let name = match kind {
                    BigOpKind::Summation => "sum",
                    BigOpKind::Product => "prod",
                };
                match upper {
                    Some(upper) => format!(
                        "{name}({}, {}, {}, {})",
                        body.to_canonical_source(),
                        var.to_canonical_source(),
                        lower.to_canonical_source(),
                        upper.to_canonical_source()
                    ),
                    None => format!(
                        "{name}({}, {} in {})",
                        body.to_canonical_source(),
                        var.to_canonical_source(),
                        lower.to_canonical_source()
                    ),
                }
            }
            Self::Limit {
                var,
                target,
                direction,
                body,
            } => {
                let dir = match direction {
                    LimitDirection::TwoSided => "",
                    LimitDirection::Left => ", left",
                    LimitDirection::Right => ", right",
                };
                format!(
                    "lim({}, {}, {}{dir})",
                    body.to_canonical_source(),
                    var.to_canonical_source(),
                    target.to_canonical_source()
                )
            }
            Self::Gradient { vars, body } => {
                let mut parts = vec![body.to_canonical_source()];
                parts.extend(vars.iter().map(Self::to_canonical_source));
                format!("grad({})", parts.join(", "))
            }
            Self::Program(steps) => program_steps_canonical(steps),
        }
    }
}

fn lhs_to_statement(lhs: &MathEditNode, rhs_expr: Expr, global: bool) -> Option<Statement> {
    match lhs {
        MathEditNode::Token(name) => {
            let name = name.trim();
            if !is_valid_identifier(name) || is_reserved_name(name) {
                return None;
            }
            Some(if global {
                Statement::GlobalDefine {
                    name: name.to_string(),
                    expr: rhs_expr,
                }
            } else {
                Statement::Define {
                    name: name.to_string(),
                    expr: rhs_expr,
                }
            })
        }
        MathEditNode::Call { name, args } if !global => {
            if !is_valid_identifier(name) || is_reserved_name(name) {
                return None;
            }
            let mut params = Vec::with_capacity(args.len());
            for arg in args {
                let MathEditNode::Token(p) = arg else {
                    return None;
                };
                let p = p.trim();
                if !is_valid_identifier(p)
                    || is_reserved_name(p)
                    || params.iter().any(|existing| existing == p)
                {
                    return None;
                }
                params.push(p.to_string());
            }
            Some(Statement::DefineFunction {
                name: name.clone(),
                params,
                body: rhs_expr,
            })
        }
        _ => {
            let target = lhs.to_expr()?;
            if target.destructure_entries().is_some() {
                if !valid_destructure_target(&target) {
                    return None;
                }
                return Some(if global {
                    Statement::GlobalDefineDestructure {
                        target,
                        expr: rhs_expr,
                    }
                } else {
                    Statement::DefineDestructure {
                        target,
                        expr: rhs_expr,
                    }
                });
            }
            if global {
                return None;
            }
            let (name, _) = target.element_target()?;
            if !is_valid_identifier(name) || is_reserved_name(name) {
                return None;
            }
            Some(Statement::DefineElements {
                target,
                expr: rhs_expr,
            })
        }
    }
}

fn valid_destructure_target(target: &Expr) -> bool {
    target.destructure_entries().is_some_and(|entries| {
        entries.iter().all(|entry| match entry {
            Expr::Ident(name) => is_valid_identifier(name) && !is_reserved_name(name),
            Expr::Index { target, indices } => {
                matches!(target.as_ref(), Expr::Ident(name)
                    if is_valid_identifier(name) && !is_reserved_name(name))
                    && matches!(indices.len(), 1 | 2)
            }
            _ => false,
        })
    })
}

/// Caret positions behind the first character of a token. A label at its end
/// is invisible, so the caret never goes behind it.
fn name_len(token: &str) -> usize {
    NameLabel::base(token).chars().count()
}

/// Style a token is drawn in while the caret is in it.
fn token_style(token: &str) -> TextStyle {
    match NameLabel::of(token) {
        Some(label) => TextStyle::for_label(label, true),
        None if is_valid_identifier(token.trim()) && !is_reserved_name(token.trim()) => {
            TextStyle::ITALIC
        }
        None => TextStyle::NORMAL,
    }
}

fn token_identifier(node: &MathEditNode) -> Option<String> {
    let MathEditNode::Token(raw) = node else {
        return None;
    };
    let trimmed = raw.trim();
    if is_valid_identifier(trimmed) && !is_reserved_name(trimmed) {
        Some(trimmed.to_string())
    } else {
        None
    }
}

fn paren_child(node: &MathEditNode, min_precedence: u8) -> String {
    let text = node.to_canonical_source();
    if node.precedence() < min_precedence {
        format!("({text})")
    } else {
        text
    }
}

fn postfix_kind_for_name(name: &str) -> Option<PostfixKind> {
    match name {
        "factorial" | "op_factorial" | "!" => Some(PostfixKind::Factorial),
        "percent" | "op_percent" | "%" => Some(PostfixKind::Percent),
        "transpose" | "matrix_transpose" | "op_transpose" => Some(PostfixKind::Transpose),
        "inverse" | "matrix_inverse" | "inv" => Some(PostfixKind::Inverse),
        "conjugate" | "op_conjugate" => Some(PostfixKind::Conjugate),
        "vectorize" | "op_vectorize" | "→" => Some(PostfixKind::Vectorize),
        "det" | "determinant" => Some(PostfixKind::Determinant),
        "vector_sum" | "vectorsum" => Some(PostfixKind::VectorSum),
        _ => None,
    }
}

fn infix_kind_for_name(name: &str) -> Option<InfixKind> {
    match name {
        "cross" | "cross_product" | "×" => Some(InfixKind::Cross),
        "polar" | "∠" => Some(InfixKind::Polar),
        "xor" | "⊕" => Some(InfixKind::Xor),
        "element_of" | "elementof" | "∈" => Some(InfixKind::ElementOf),
        "matrow" | "matrix_row" => Some(InfixKind::MatrixRow),
        "matcol" | "matrix_column" | "matrixcol" => Some(InfixKind::MatrixColumn),
        _ => None,
    }
}

impl ProgramStepEdit {
    /// True when this step or any nested step contains an empty placeholder.
    pub fn has_placeholders(&self) -> bool {
        match self {
            Self::Expr(expr) | Self::Return(expr) => expr.has_placeholders(),
            Self::LocalAssign { target, expr } => {
                target.has_placeholders() || expr.has_placeholders()
            }
            Self::If {
                condition,
                then_body,
                branches,
                else_body,
            } => {
                condition.has_placeholders()
                    || then_body.is_empty()
                    || then_body.iter().any(Self::has_placeholders)
                    || branches.iter().any(|branch| {
                        branch.condition.has_placeholders()
                            || branch.body.is_empty()
                            || branch.body.iter().any(Self::has_placeholders)
                    })
                    || else_body.as_ref().is_some_and(|body| {
                        body.is_empty() || body.iter().any(Self::has_placeholders)
                    })
            }
            Self::For {
                var,
                iterable,
                body,
            } => {
                var.has_placeholders()
                    || iterable.has_placeholders()
                    || body.is_empty()
                    || body.iter().any(Self::has_placeholders)
            }
            Self::While { condition, body } => {
                condition.has_placeholders()
                    || body.is_empty()
                    || body.iter().any(Self::has_placeholders)
            }
            Self::Try { body, on_error } => {
                body.is_empty()
                    || on_error.is_empty()
                    || body.iter().any(Self::has_placeholders)
                    || on_error.iter().any(Self::has_placeholders)
            }
            Self::Break | Self::Continue => false,
        }
    }
}

fn normalize_placeholder_node(node: &mut MathEditNode) {
    match node {
        MathEditNode::Token(text) => {
            if text == PLACEHOLDER_TOKEN {
                *node = MathEditNode::Placeholder;
            }
        }
        MathEditNode::Placeholder | MathEditNode::StringLit(_) => {}
        MathEditNode::Unary { operand, .. } | MathEditNode::Postfix { operand, .. } => {
            normalize_placeholder_node(operand);
        }
        MathEditNode::Sqrt(inner) | MathEditNode::Parens(inner) | MathEditNode::Abs(inner) => {
            normalize_placeholder_node(inner)
        }
        MathEditNode::Binary { lhs, rhs, .. }
        | MathEditNode::Compare { lhs, rhs, .. }
        | MathEditNode::Logical { lhs, rhs, .. }
        | MathEditNode::Infix { lhs, rhs, .. } => {
            normalize_placeholder_node(lhs);
            normalize_placeholder_node(rhs);
        }
        MathEditNode::Fraction { num, den } => {
            normalize_placeholder_node(num);
            normalize_placeholder_node(den);
        }
        MathEditNode::Power { base, exp } => {
            normalize_placeholder_node(base);
            normalize_placeholder_node(exp);
        }
        MathEditNode::NthRoot { index, radicand } => {
            normalize_placeholder_node(index);
            normalize_placeholder_node(radicand);
        }
        MathEditNode::Call { args, .. } => {
            for arg in args {
                normalize_placeholder_node(arg);
            }
        }
        MathEditNode::Index { target, indices } => {
            normalize_placeholder_node(target);
            for index in indices {
                normalize_placeholder_node(index);
            }
        }
        MathEditNode::Matrix { cells, .. } => {
            for cell in cells {
                normalize_placeholder_node(cell);
            }
        }
        MathEditNode::Range { start, next, end } => {
            normalize_placeholder_node(start);
            if let Some(next) = next {
                normalize_placeholder_node(next);
            }
            normalize_placeholder_node(end);
        }
        MathEditNode::Derivative {
            var, order, body, ..
        } => {
            normalize_placeholder_node(var);
            if let Some(order) = order {
                normalize_placeholder_node(order);
            }
            normalize_placeholder_node(body);
        }
        MathEditNode::Integral {
            var,
            lower,
            upper,
            body,
        } => {
            normalize_placeholder_node(var);
            normalize_placeholder_node(lower);
            normalize_placeholder_node(upper);
            normalize_placeholder_node(body);
        }
        MathEditNode::BigOperator {
            var,
            lower,
            upper,
            body,
            ..
        } => {
            normalize_placeholder_node(var);
            normalize_placeholder_node(lower);
            if let Some(upper) = upper {
                normalize_placeholder_node(upper);
            }
            normalize_placeholder_node(body);
        }
        MathEditNode::Limit {
            var, target, body, ..
        } => {
            normalize_placeholder_node(var);
            normalize_placeholder_node(target);
            normalize_placeholder_node(body);
        }
        MathEditNode::Gradient { vars, body } => {
            for var in vars {
                normalize_placeholder_node(var);
            }
            normalize_placeholder_node(body);
        }
        MathEditNode::Program(steps) => {
            for step in steps {
                normalize_placeholder_step(step);
            }
        }
    }
}

fn normalize_placeholder_steps(steps: &mut [ProgramStepEdit]) {
    for step in steps {
        normalize_placeholder_step(step);
    }
}

fn normalize_placeholder_step(step: &mut ProgramStepEdit) {
    match step {
        ProgramStepEdit::Expr(node) | ProgramStepEdit::Return(node) => {
            normalize_placeholder_node(node);
        }
        ProgramStepEdit::LocalAssign { target, expr } => {
            normalize_placeholder_node(target);
            normalize_placeholder_node(expr);
        }
        ProgramStepEdit::If {
            condition,
            then_body,
            branches,
            else_body,
        } => {
            normalize_placeholder_node(condition);
            normalize_placeholder_steps(then_body);
            for branch in branches {
                normalize_placeholder_node(&mut branch.condition);
                normalize_placeholder_steps(&mut branch.body);
            }
            if let Some(body) = else_body {
                normalize_placeholder_steps(body);
            }
        }
        ProgramStepEdit::For {
            var,
            iterable,
            body,
        } => {
            normalize_placeholder_node(var);
            normalize_placeholder_node(iterable);
            normalize_placeholder_steps(body);
        }
        ProgramStepEdit::While { condition, body } => {
            normalize_placeholder_node(condition);
            normalize_placeholder_steps(body);
        }
        ProgramStepEdit::Try { body, on_error } => {
            normalize_placeholder_steps(body);
            normalize_placeholder_steps(on_error);
        }
        ProgramStepEdit::Break | ProgramStepEdit::Continue => {}
    }
}

fn normalize_placeholder_stmt(stmt: &mut MathEditStmt) {
    match stmt {
        MathEditStmt::Bare(node) => normalize_placeholder_node(node),
        MathEditStmt::Define { lhs, rhs } | MathEditStmt::GlobalDefine { lhs, rhs } => {
            normalize_placeholder_node(lhs);
            normalize_placeholder_node(rhs);
        }
        MathEditStmt::Evaluate { expr, unit_slot } => {
            normalize_placeholder_node(expr);
            if let Some(unit) = unit_slot {
                normalize_placeholder_node(unit);
            }
        }
        MathEditStmt::SymbolicEval { expr, keywords, .. } => {
            normalize_placeholder_node(expr);
            normalize_placeholder_keywords(keywords);
        }
        MathEditStmt::SymbolicChain {
            base,
            keywords,
            unit_slot,
            ..
        } => {
            normalize_placeholder_stmt(base);
            normalize_placeholder_keywords(keywords);
            if let Some(unit) = unit_slot {
                normalize_placeholder_node(unit);
            }
        }
        MathEditStmt::ShownDefinition { base, unit_slot } => {
            normalize_placeholder_stmt(base);
            if let Some(unit) = unit_slot {
                normalize_placeholder_node(unit);
            }
        }
    }
}

fn normalize_placeholder_keywords(keywords: &mut [SymbolicKeywordEdit]) {
    for keyword in keywords {
        normalize_placeholder_node(&mut keyword.name);
        for arg in &mut keyword.args {
            normalize_placeholder_node(arg);
        }
    }
}

/// Editable keyword stack of a symbolic evaluation.
fn keywords_from_core(keywords: &[SymbolicKeyword]) -> Vec<SymbolicKeywordEdit> {
    keywords
        .iter()
        .map(|keyword| SymbolicKeywordEdit {
            name: MathEditNode::Token(keyword.name.clone()),
            args: keyword
                .arguments
                .iter()
                .map(MathEditNode::from_expr)
                .collect(),
        })
        .collect()
}

/// Keyword stack without its empty slots, or `None` with an unfilled argument.
fn keywords_to_core(keywords: &[SymbolicKeywordEdit]) -> Option<Vec<SymbolicKeyword>> {
    let mut out = Vec::with_capacity(keywords.len());
    for keyword in keywords {
        let MathEditNode::Token(name) = &keyword.name else {
            continue;
        };
        let name = name.trim();
        if name.is_empty() {
            continue;
        }
        let arguments = keyword
            .args
            .iter()
            .map(MathEditNode::to_expr)
            .collect::<Option<Vec<_>>>()?;
        out.push(SymbolicKeyword {
            name: name.to_string(),
            arguments,
        });
    }
    Some(out)
}

/// Canonical source of the arrow, its keywords and display flags.
fn symbolic_tail_source(
    keywords: &[SymbolicKeywordEdit],
    hide_lhs: bool,
    hide_keywords: bool,
) -> String {
    let mut out = String::from(" →");
    let mut first = true;
    for keyword in keywords {
        let name = keyword.name.to_canonical_source();
        if name == PLACEHOLDER_GLYPH || name.trim().is_empty() {
            continue;
        }
        out.push_str(if first { " " } else { " → " });
        first = false;
        out.push_str(&name);
        if !keyword.args.is_empty() {
            let args: Vec<String> = keyword
                .args
                .iter()
                .map(MathEditNode::to_canonical_source)
                .collect();
            out.push_str(&format!("({})", args.join(", ")));
        }
    }
    if hide_lhs {
        out.push_str(" hide_lhs");
    }
    if hide_keywords {
        out.push_str(" hide_keywords");
    }
    out
}

/// Canonical source of `=` and its unit slot.
fn numeric_tail_source(unit: Option<&MathEditNode>) -> String {
    match unit {
        Some(unit) if !matches!(unit, MathEditNode::Placeholder) => {
            format!(" = {}", unit.to_canonical_source())
        }
        _ => " =".to_string(),
    }
}

fn program_steps_from_core(steps: &[ProgramStep]) -> Vec<ProgramStepEdit> {
    steps.iter().map(program_step_from_core).collect()
}

fn program_step_from_core(step: &ProgramStep) -> ProgramStepEdit {
    match step {
        ProgramStep::Expr(expr) => ProgramStepEdit::Expr(MathEditNode::from_expr(expr)),
        ProgramStep::LocalAssign { target, expr }
        | ProgramStep::LocalDestructure { target, expr } => ProgramStepEdit::LocalAssign {
            target: MathEditNode::from_expr(target),
            expr: MathEditNode::from_expr(expr),
        },
        ProgramStep::If {
            condition,
            then_body,
            branches,
            else_body,
        } => ProgramStepEdit::If {
            condition: MathEditNode::from_expr(condition),
            then_body: program_steps_from_core(then_body),
            branches: branches
                .iter()
                .map(|branch| ConditionalEdit {
                    kind: branch.kind,
                    condition: MathEditNode::from_expr(&branch.condition),
                    body: program_steps_from_core(&branch.body),
                })
                .collect(),
            else_body: else_body.as_ref().map(|body| program_steps_from_core(body)),
        },
        ProgramStep::For {
            var,
            iterable,
            body,
        } => ProgramStepEdit::For {
            var: MathEditNode::Token(var.clone()),
            iterable: MathEditNode::from_expr(iterable),
            body: program_steps_from_core(body),
        },
        ProgramStep::While { condition, body } => ProgramStepEdit::While {
            condition: MathEditNode::from_expr(condition),
            body: program_steps_from_core(body),
        },
        ProgramStep::Try { body, on_error } => ProgramStepEdit::Try {
            body: program_steps_from_core(body),
            on_error: program_steps_from_core(on_error),
        },
        ProgramStep::Return(expr) => ProgramStepEdit::Return(MathEditNode::from_expr(expr)),
        ProgramStep::Break => ProgramStepEdit::Break,
        ProgramStep::Continue => ProgramStepEdit::Continue,
    }
}

fn program_steps_to_core(steps: &[ProgramStepEdit]) -> Option<Vec<ProgramStep>> {
    if steps.is_empty() {
        return None;
    }
    let mut out = Vec::with_capacity(steps.len());
    for step in steps {
        out.push(program_step_to_core(step)?);
    }
    Some(out)
}

fn program_step_to_core(step: &ProgramStepEdit) -> Option<ProgramStep> {
    match step {
        ProgramStepEdit::Expr(expr) => Some(ProgramStep::Expr(expr.to_expr()?)),
        ProgramStepEdit::LocalAssign { target, expr } => {
            let target = target.to_expr()?;
            let expr = expr.to_expr()?;
            Some(if target.destructure_entries().is_some() {
                ProgramStep::LocalDestructure { target, expr }
            } else {
                ProgramStep::LocalAssign { target, expr }
            })
        }
        ProgramStepEdit::If {
            condition,
            then_body,
            branches,
            else_body,
        } => {
            let mut core_branches = Vec::with_capacity(branches.len());
            for branch in branches {
                let mut body = Vec::with_capacity(branch.body.len());
                for nested in &branch.body {
                    body.push(program_step_to_core(nested)?);
                }
                core_branches.push(ConditionalBranch {
                    kind: branch.kind,
                    condition: branch.condition.to_expr()?,
                    body,
                });
            }
            Some(ProgramStep::If {
                condition: condition.to_expr()?,
                then_body: program_steps_to_core(then_body)?,
                branches: core_branches,
                else_body: match else_body {
                    Some(body) => Some(program_steps_to_core(body)?),
                    None => None,
                },
            })
        }
        ProgramStepEdit::For {
            var,
            iterable,
            body,
        } => Some(ProgramStep::For {
            var: token_identifier(var)?,
            iterable: iterable.to_expr()?,
            body: program_steps_to_core(body)?,
        }),
        ProgramStepEdit::While { condition, body } => Some(ProgramStep::While {
            condition: condition.to_expr()?,
            body: program_steps_to_core(body)?,
        }),
        ProgramStepEdit::Try { body, on_error } => Some(ProgramStep::Try {
            body: program_steps_to_core(body)?,
            on_error: program_steps_to_core(on_error)?,
        }),
        ProgramStepEdit::Return(expr) => Some(ProgramStep::Return(expr.to_expr()?)),
        ProgramStepEdit::Break => Some(ProgramStep::Break),
        ProgramStepEdit::Continue => Some(ProgramStep::Continue),
    }
}

fn make_program_step(kind: ProgramStatementKind) -> ProgramStepEdit {
    match kind {
        ProgramStatementKind::LocalAssign => ProgramStepEdit::LocalAssign {
            target: MathEditNode::Placeholder,
            expr: MathEditNode::Placeholder,
        },
        ProgramStatementKind::If | ProgramStatementKind::ElseIf | ProgramStatementKind::AlsoIf => {
            ProgramStepEdit::If {
                condition: MathEditNode::Placeholder,
                then_body: vec![ProgramStepEdit::Expr(MathEditNode::Placeholder)],
                branches: Vec::new(),
                else_body: None,
            }
        }
        ProgramStatementKind::Else => ProgramStepEdit::Expr(MathEditNode::Placeholder),
        ProgramStatementKind::For => ProgramStepEdit::For {
            var: MathEditNode::Placeholder,
            iterable: MathEditNode::Placeholder,
            body: vec![ProgramStepEdit::Expr(MathEditNode::Placeholder)],
        },
        ProgramStatementKind::While => ProgramStepEdit::While {
            condition: MathEditNode::Placeholder,
            body: vec![ProgramStepEdit::Expr(MathEditNode::Placeholder)],
        },
        ProgramStatementKind::Return => ProgramStepEdit::Return(MathEditNode::Placeholder),
        ProgramStatementKind::Break => ProgramStepEdit::Break,
        ProgramStatementKind::Continue => ProgramStepEdit::Continue,
        ProgramStatementKind::Try => ProgramStepEdit::Try {
            body: vec![ProgramStepEdit::Expr(MathEditNode::Placeholder)],
            on_error: vec![ProgramStepEdit::Expr(MathEditNode::Placeholder)],
        },
    }
}

fn program_parent_block_path(path: &ProgramPath) -> ProgramPath {
    for position in (0..path.0.len()).rev() {
        if matches!(path.0[position], ProgramSegment::Step(_)) {
            return ProgramPath(path.0[..position].to_vec());
        }
    }
    ProgramPath::new()
}

/// Path truncated to the containing step (`Step(index)`), dropping any field
/// or nested body/step segments after it.
fn program_step_path(path: &ProgramPath) -> ProgramPath {
    if let Some(position) = path
        .0
        .iter()
        .rposition(|segment| matches!(segment, ProgramSegment::Step(_)))
    {
        ProgramPath(path.0[..=position].to_vec())
    } else {
        path.clone()
    }
}

/// The block path and step index owning a nested block's final `Step`.
///
/// For `[Step(1), Body, Step(0)]` this returns `(ProgramPath([]), 1)`: the
/// parent block is the root list and the owning `for` step is index 1.
fn program_enclosing_owner(step_path: &ProgramPath) -> Option<(ProgramPath, usize)> {
    if !matches!(step_path.0.last(), Some(ProgramSegment::Step(_))) {
        return None;
    }
    let block_prefix = &step_path.0[..step_path.0.len() - 1];
    if block_prefix.is_empty() {
        return None;
    }
    let owner_position = block_prefix
        .iter()
        .rposition(|segment| matches!(segment, ProgramSegment::Step(_)))?;
    let ProgramSegment::Step(owner_index) = block_prefix[owner_position] else {
        return None;
    };
    Some((
        ProgramPath(block_prefix[..owner_position].to_vec()),
        owner_index,
    ))
}

enum ProgramDeleteOutcome {
    /// Lines were removed; the caret goes to the first or last leaf below
    /// `target`.
    Removed {
        target: ProgramPath,
        prefer_last: bool,
    },
    /// Nothing was removed because it would discard filled lines; the caret
    /// goes to `target` instead, on the side the pressed key deletes from.
    MoveTo {
        target: ProgramPath,
    },
    UnwrapRoot,
    NoOp,
}

/// True when a program body holds nothing but empty placeholder lines.
fn program_steps_blank(steps: &[ProgramStepEdit]) -> bool {
    steps
        .iter()
        .all(|step| matches!(step, ProgramStepEdit::Expr(MathEditNode::Placeholder)))
}

/// Body path that precedes branch `branch_index` (or the `else` body when
/// `branch_index` is the branch count) of the `if` step at `step_path`.
fn program_preceding_body(step_path: &ProgramPath, branch_index: usize) -> ProgramPath {
    match branch_index.checked_sub(1) {
        Some(previous) => step_path
            .with(ProgramSegment::Branch(previous))
            .with(ProgramSegment::Body),
        None => step_path.with(ProgramSegment::Then),
    }
}

/// Delete an empty program placeholder line, ascending through nested control
/// blocks when their body becomes empty. Sibling bodies (`else`, `else if`,
/// `on error`) that still hold lines are kept. Returns the new cursor target.
fn program_delete_empty_step(
    steps: &mut Vec<ProgramStepEdit>,
    step_path: &ProgramPath,
) -> ProgramDeleteOutcome {
    if !matches!(
        program_step_at(steps, step_path),
        Some(ProgramStepEdit::Expr(MathEditNode::Placeholder))
    ) {
        return ProgramDeleteOutcome::NoOp;
    }
    let mut remove_path = step_path.clone();
    loop {
        let Some(ProgramSegment::Step(index)) = remove_path.0.last().cloned() else {
            return ProgramDeleteOutcome::NoOp;
        };
        let last_position = remove_path.0.len() - 1;
        let block_prefix = ProgramPath(remove_path.0[..last_position].to_vec());
        let Some((block, _)) = program_block_mut(steps, &remove_path.0) else {
            return ProgramDeleteOutcome::NoOp;
        };
        if block.len() > 1 {
            block.remove(index);
            return ProgramDeleteOutcome::Removed {
                target: block_prefix.with(ProgramSegment::Step(index.saturating_sub(1))),
                prefer_last: index > 0,
            };
        }
        // The containing block only held this empty line, so the construct
        // that owns the block goes too, until either a sibling exists or the
        // root program itself unwraps to a placeholder.
        if last_position == 0 {
            return ProgramDeleteOutcome::UnwrapRoot;
        }
        let Some((owner_prefix, owner_index)) = program_enclosing_owner(&remove_path) else {
            return ProgramDeleteOutcome::NoOp;
        };
        let owner_path = owner_prefix.with(ProgramSegment::Step(owner_index));
        let Some((owner_block, _)) = program_block_mut(steps, &owner_path.0) else {
            return ProgramDeleteOutcome::NoOp;
        };
        let slot = &remove_path.0[owner_path.0.len()..last_position];
        match (&mut owner_block[owner_index], slot) {
            (
                ProgramStepEdit::If {
                    branches,
                    else_body,
                    ..
                },
                [ProgramSegment::Else],
            ) => {
                *else_body = None;
                return ProgramDeleteOutcome::Removed {
                    target: program_preceding_body(&owner_path, branches.len()),
                    prefer_last: true,
                };
            }
            (
                ProgramStepEdit::If { branches, .. },
                [ProgramSegment::Branch(branch), ProgramSegment::Body],
            ) if *branch < branches.len() => {
                branches.remove(*branch);
                return ProgramDeleteOutcome::Removed {
                    target: program_preceding_body(&owner_path, *branch),
                    prefer_last: true,
                };
            }
            (
                ProgramStepEdit::If {
                    branches,
                    else_body,
                    ..
                },
                [ProgramSegment::Then],
            ) if !branches.is_empty()
                || else_body
                    .as_ref()
                    .is_some_and(|body| !program_steps_blank(body)) =>
            {
                return ProgramDeleteOutcome::MoveTo {
                    target: owner_path.with(ProgramSegment::Condition),
                };
            }
            (ProgramStepEdit::Try { body, on_error }, [segment]) => {
                let from_body = *segment == ProgramSegment::Body;
                let survivor = std::mem::take(if from_body { on_error } else { body });
                if !program_steps_blank(&survivor) {
                    let last_index = owner_index + survivor.len() - 1;
                    owner_block.splice(owner_index..=owner_index, survivor);
                    return ProgramDeleteOutcome::Removed {
                        target: owner_prefix.with(ProgramSegment::Step(if from_body {
                            owner_index
                        } else {
                            last_index
                        })),
                        prefer_last: !from_body,
                    };
                }
            }
            _ => {}
        }
        remove_path = owner_path;
    }
}

/// Dissolve a program construct whose header slot `field` is empty. Every
/// filled header slot and body line survives as an ordinary program line.
///
/// Returns the replacement lines and, when the caret does not simply go to the
/// start of the first one, the path of its target relative to the step.
fn program_dissolve_step(
    step: ProgramStepEdit,
    field: &[ProgramSegment],
) -> (Vec<ProgramStepEdit>, Option<Vec<ProgramSegment>>) {
    let filled = |node: MathEditNode| {
        (!matches!(node, MathEditNode::Placeholder)).then_some(ProgramStepEdit::Expr(node))
    };
    let mut focus_end = None;
    let mut lines: Vec<ProgramStepEdit> = Vec::new();
    match step {
        ProgramStepEdit::Return(node) => lines.push(ProgramStepEdit::Expr(node)),
        ProgramStepEdit::LocalAssign { target, expr } => {
            if field == [ProgramSegment::Target] {
                lines.push(ProgramStepEdit::Expr(expr));
            } else {
                lines.push(ProgramStepEdit::Expr(target));
                focus_end = Some(Vec::new());
            }
        }
        ProgramStepEdit::For {
            var,
            iterable,
            body,
        } => {
            lines.extend(filled(var));
            lines.extend(filled(iterable));
            if !program_steps_blank(&body) {
                lines.extend(body);
            }
        }
        ProgramStepEdit::While { body, .. } => {
            if !program_steps_blank(&body) {
                lines = body;
            }
        }
        ProgramStepEdit::If {
            condition,
            mut then_body,
            mut branches,
            else_body,
        } => {
            if let [ProgramSegment::Branch(index), ..] = field
                && *index < branches.len()
            {
                let removed = branches.remove(*index);
                let (previous, body_path) = match index.checked_sub(1) {
                    Some(previous) => (
                        &mut branches[previous].body,
                        vec![ProgramSegment::Branch(previous), ProgramSegment::Body],
                    ),
                    None => (&mut then_body, vec![ProgramSegment::Then]),
                };
                if !program_steps_blank(&removed.body) {
                    if program_steps_blank(previous) {
                        previous.clear();
                    }
                    previous.extend(removed.body);
                }
                focus_end = Some(body_path);
                lines.push(ProgramStepEdit::If {
                    condition,
                    then_body,
                    branches,
                    else_body,
                });
            } else {
                if !program_steps_blank(&then_body) {
                    lines = then_body;
                }
                if branches.is_empty() {
                    lines.extend(
                        else_body
                            .filter(|body| !program_steps_blank(body))
                            .into_iter()
                            .flatten(),
                    );
                } else {
                    // The first `else if` / `also if` becomes the leading `if`.
                    let first = branches.remove(0);
                    lines.push(ProgramStepEdit::If {
                        condition: first.condition,
                        then_body: first.body,
                        branches,
                        else_body,
                    });
                }
            }
        }
        other => lines.push(other),
    }
    if lines.is_empty() {
        lines.push(ProgramStepEdit::Expr(MathEditNode::Placeholder));
    }
    (lines, focus_end)
}

fn program_path_to_node(
    base_steps: &[PathStep],
    program_position: usize,
    program_path: &ProgramPath,
) -> NodePath {
    let mut steps = base_steps.to_vec();
    if program_position < steps.len() {
        steps[program_position] = PathStep::Program(program_path.clone());
    } else {
        steps.push(PathStep::Program(program_path.clone()));
    }
    NodePath(steps)
}

fn program_step_at<'a>(
    steps: &'a [ProgramStepEdit],
    path: &ProgramPath,
) -> Option<&'a ProgramStepEdit> {
    let mut segments = path.0.as_slice();
    let mut block = steps;
    loop {
        let (segment, rest) = segments.split_first()?;
        let ProgramSegment::Step(index) = *segment else {
            return None;
        };
        let step = block.get(index)?;
        if rest.is_empty() {
            return Some(step);
        }
        let (body, skip) = match (step, rest.first()) {
            (ProgramStepEdit::If { then_body, .. }, Some(ProgramSegment::Then)) => (then_body, 1),
            (
                ProgramStepEdit::If {
                    else_body: Some(else_body),
                    ..
                },
                Some(ProgramSegment::Else),
            ) => (else_body, 1),
            (ProgramStepEdit::If { branches, .. }, Some(ProgramSegment::Branch(branch_index))) => {
                let branch = branches.get(*branch_index)?;
                if matches!(rest.get(1), Some(ProgramSegment::Body)) {
                    (&branch.body, 2)
                } else {
                    return None;
                }
            }
            (
                ProgramStepEdit::For { body, .. } | ProgramStepEdit::While { body, .. },
                Some(ProgramSegment::Body),
            ) => (body, 1),
            (ProgramStepEdit::Try { body, .. }, Some(ProgramSegment::Body)) => (body, 1),
            (ProgramStepEdit::Try { on_error, .. }, Some(ProgramSegment::OnError)) => (on_error, 1),
            _ => return None,
        };
        block = body;
        segments = &rest[skip..];
    }
}

fn program_block_at_ref<'a>(
    steps: &'a [ProgramStepEdit],
    block_path: &[ProgramSegment],
) -> Option<&'a [ProgramStepEdit]> {
    let Some((first, rest)) = block_path.split_first() else {
        return Some(steps);
    };
    let ProgramSegment::Step(index) = *first else {
        return None;
    };
    let step = steps.get(index)?;
    match (step, rest.first()) {
        (ProgramStepEdit::If { then_body, .. }, Some(ProgramSegment::Then)) => {
            program_block_at_ref(then_body, &rest[1..])
        }
        (
            ProgramStepEdit::If {
                else_body: Some(else_body),
                ..
            },
            Some(ProgramSegment::Else),
        ) => program_block_at_ref(else_body, &rest[1..]),
        (ProgramStepEdit::If { branches, .. }, Some(ProgramSegment::Branch(branch_index))) => {
            let branch = branches.get(*branch_index)?;
            if matches!(rest.get(1), Some(ProgramSegment::Body)) {
                program_block_at_ref(&branch.body, &rest[2..])
            } else {
                None
            }
        }
        (
            ProgramStepEdit::For { body, .. } | ProgramStepEdit::While { body, .. },
            Some(ProgramSegment::Body),
        ) => program_block_at_ref(body, &rest[1..]),
        (ProgramStepEdit::Try { body, .. }, Some(ProgramSegment::Body)) => {
            program_block_at_ref(body, &rest[1..])
        }
        (ProgramStepEdit::Try { on_error, .. }, Some(ProgramSegment::OnError)) => {
            program_block_at_ref(on_error, &rest[1..])
        }
        _ => None,
    }
}

fn program_block_at_mut<'a>(
    steps: &'a mut Vec<ProgramStepEdit>,
    block_path: &[ProgramSegment],
) -> Option<&'a mut Vec<ProgramStepEdit>> {
    let Some((first, rest)) = block_path.split_first() else {
        return Some(steps);
    };
    let ProgramSegment::Step(index) = *first else {
        return None;
    };
    let step = steps.get_mut(index)?;
    match (step, rest.first()) {
        (ProgramStepEdit::If { then_body, .. }, Some(ProgramSegment::Then)) => {
            program_block_at_mut(then_body, &rest[1..])
        }
        (
            ProgramStepEdit::If {
                else_body: Some(else_body),
                ..
            },
            Some(ProgramSegment::Else),
        ) => program_block_at_mut(else_body, &rest[1..]),
        (ProgramStepEdit::If { branches, .. }, Some(ProgramSegment::Branch(branch_index))) => {
            let branch = branches.get_mut(*branch_index)?;
            if matches!(rest.get(1), Some(ProgramSegment::Body)) {
                program_block_at_mut(&mut branch.body, &rest[2..])
            } else {
                None
            }
        }
        (
            ProgramStepEdit::For { body, .. } | ProgramStepEdit::While { body, .. },
            Some(ProgramSegment::Body),
        ) => program_block_at_mut(body, &rest[1..]),
        (ProgramStepEdit::Try { body, .. }, Some(ProgramSegment::Body)) => {
            program_block_at_mut(body, &rest[1..])
        }
        (ProgramStepEdit::Try { on_error, .. }, Some(ProgramSegment::OnError)) => {
            program_block_at_mut(on_error, &rest[1..])
        }
        _ => None,
    }
}

fn program_block_mut<'a>(
    steps: &'a mut Vec<ProgramStepEdit>,
    path: &[ProgramSegment],
) -> Option<(&'a mut Vec<ProgramStepEdit>, usize)> {
    let (first, rest) = path.split_first()?;
    let ProgramSegment::Step(index) = *first else {
        return None;
    };
    if index >= steps.len() {
        return None;
    }
    let is_field = matches!(
        rest.first(),
        None | Some(
            ProgramSegment::Condition
                | ProgramSegment::Target
                | ProgramSegment::Expr
                | ProgramSegment::Var
                | ProgramSegment::Iterable
        )
    ) || matches!(rest, [ProgramSegment::Branch(_), ProgramSegment::Condition]);
    if is_field {
        return Some((steps, index));
    }
    let step = steps.get_mut(index)?;
    match (step, rest.first()) {
        (ProgramStepEdit::If { then_body, .. }, Some(ProgramSegment::Then)) => {
            program_block_mut(then_body, &rest[1..])
        }
        (
            ProgramStepEdit::If {
                else_body: Some(else_body),
                ..
            },
            Some(ProgramSegment::Else),
        ) => program_block_mut(else_body, &rest[1..]),
        (ProgramStepEdit::If { branches, .. }, Some(ProgramSegment::Branch(branch_index))) => {
            let branch = branches.get_mut(*branch_index)?;
            if matches!(rest.get(1), Some(ProgramSegment::Body)) {
                program_block_mut(&mut branch.body, &rest[2..])
            } else {
                None
            }
        }
        (
            ProgramStepEdit::For { body, .. } | ProgramStepEdit::While { body, .. },
            Some(ProgramSegment::Body),
        ) => program_block_mut(body, &rest[1..]),
        (ProgramStepEdit::Try { body, .. }, Some(ProgramSegment::Body)) => {
            program_block_mut(body, &rest[1..])
        }
        (ProgramStepEdit::Try { on_error, .. }, Some(ProgramSegment::OnError)) => {
            program_block_mut(on_error, &rest[1..])
        }
        _ => None,
    }
}

fn program_steps_canonical(steps: &[ProgramStepEdit]) -> String {
    let parts: Vec<String> = steps
        .iter()
        .map(program_step_canonical)
        .filter(|text| !text.is_empty())
        .collect();
    format!("{{ {} }}", parts.join("; "))
}

fn program_step_canonical(step: &ProgramStepEdit) -> String {
    match step {
        ProgramStepEdit::Expr(expr) => expr.to_canonical_source(),
        ProgramStepEdit::LocalAssign { target, expr } => format!(
            "{} ← {}",
            target.to_canonical_source(),
            expr.to_canonical_source()
        ),
        ProgramStepEdit::If {
            condition,
            then_body,
            branches,
            else_body,
        } => {
            let mut out = format!(
                "if {} {}",
                condition.to_canonical_source(),
                program_steps_canonical(then_body)
            );
            for branch in branches {
                let keyword = match branch.kind {
                    ConditionalBranchKind::ElseIf => "else if",
                    ConditionalBranchKind::AlsoIf => "also if",
                };
                out.push_str(&format!(
                    " {keyword} {} {}",
                    branch.condition.to_canonical_source(),
                    program_steps_canonical(&branch.body)
                ));
            }
            if let Some(body) = else_body {
                out.push_str(&format!(" else {}", program_steps_canonical(body)));
            }
            out
        }
        ProgramStepEdit::For {
            var,
            iterable,
            body,
        } => format!(
            "for {} in {} {}",
            var.to_canonical_source(),
            iterable.to_canonical_source(),
            program_steps_canonical(body)
        ),
        ProgramStepEdit::While { condition, body } => format!(
            "while {} {}",
            condition.to_canonical_source(),
            program_steps_canonical(body)
        ),
        ProgramStepEdit::Try { body, on_error } => format!(
            "try {} on error {}",
            program_steps_canonical(body),
            program_steps_canonical(on_error)
        ),
        ProgramStepEdit::Return(expr) => format!("return {}", expr.to_canonical_source()),
        ProgramStepEdit::Break => "break".into(),
        ProgramStepEdit::Continue => "continue".into(),
    }
}

fn format_binary_child(child: &MathEditNode, parent: BinaryOp, is_right: bool) -> String {
    let text = if parent == BinaryOp::Mul && is_right {
        GroupedSlot::ProductRhs.to_source(child)
    } else {
        child.to_canonical_source()
    };
    let needs_parens = match parent {
        BinaryOp::Mul => child.precedence() < 2,
        BinaryOp::Add => child.precedence() < 1,
        BinaryOp::Sub => child.precedence() < 1 || (is_right && child.precedence() == 1),
    };
    if needs_parens {
        format!("({text})")
    } else {
        text
    }
}

fn compare_op_str(op: CompareOp) -> &'static str {
    match op {
        CompareOp::Eq => "==",
        CompareOp::Ne => "!=",
        CompareOp::Lt => "<",
        CompareOp::Le => "<=",
        CompareOp::Gt => ">",
        CompareOp::Ge => ">=",
    }
}

fn compare_op_glyph(op: CompareOp) -> &'static str {
    match op {
        CompareOp::Eq => "=",
        CompareOp::Ne => "≠",
        CompareOp::Lt => "<",
        CompareOp::Le => "≤",
        CompareOp::Gt => ">",
        CompareOp::Ge => "≥",
    }
}

fn parse_token_to_expr(raw: &str) -> Option<Expr> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed == "true" {
        return Some(Expr::Bool(true));
    }
    if trimmed == "false" {
        return Some(Expr::Bool(false));
    }
    if let Ok(n) = trimmed.parse::<f64>()
        && n.is_finite()
    {
        return Some(Expr::Number(n));
    }
    if is_valid_identifier(trimmed) && !is_reserved_name(trimmed) {
        return Some(Expr::Ident(trimmed.to_string()));
    }
    // Fallback to the Mathcrab parser for compound tokens such as `20 °C` or `10m`.
    match mathcrab_parser::parse_statement(trimmed) {
        Ok(Statement::Evaluate(expr)) => Some(expr),
        _ => None,
    }
}

/// Top-level statement held by [`StructEditor`].
#[derive(Debug, Clone, PartialEq)]
pub enum MathEditStmt {
    /// An expression without an explicit `:=` or `=` operator yet.
    Bare(MathEditNode),
    /// A variable or function definition (`lhs := rhs`).
    Define {
        /// Left-hand side (`Token("x")` or `Call { name: "f", args: [...] }`).
        lhs: MathEditNode,
        /// Right-hand side expression.
        rhs: MathEditNode,
    },
    /// A global definition (`lhs ≡ rhs`).
    GlobalDefine {
        /// Left-hand side identifier or function signature.
        lhs: MathEditNode,
        /// Right-hand side expression.
        rhs: MathEditNode,
    },
    /// An explicit evaluation (`expr = [unit_slot]`).
    Evaluate {
        /// Expression to evaluate.
        expr: MathEditNode,
        /// Optional trailing display-unit placeholder or expression.
        unit_slot: Option<MathEditNode>,
    },
    /// A symbolic evaluation (`expr → keyword ...`).
    SymbolicEval {
        /// Left-hand expression being transformed.
        expr: MathEditNode,
        /// Stacked symbolic keyword commands.
        keywords: Vec<SymbolicKeywordEdit>,
        /// Hide the left-hand expression (`hide-lhs`).
        hide_lhs: bool,
        /// Hide the keyword stack (`hide-keywords`).
        hide_keywords: bool,
    },
    /// A symbolic evaluation of a definition (`lhs := rhs → keyword ...`), or
    /// any symbolic evaluation with a numeric one behind it (`… = [unit]`).
    SymbolicChain {
        /// Statement left of the arrow: [`Bare`](Self::Bare),
        /// [`Define`](Self::Define) or [`GlobalDefine`](Self::GlobalDefine).
        /// Its slots keep the paths they have without the arrow.
        base: Box<MathEditStmt>,
        /// Stacked symbolic keyword commands.
        keywords: Vec<SymbolicKeywordEdit>,
        /// Hide the expression left of the arrow (`hide-lhs`).
        hide_lhs: bool,
        /// Hide the keyword stack (`hide-keywords`).
        hide_keywords: bool,
        /// True with a numeric evaluation `=` behind the symbolic one.
        numeric: bool,
        /// Display-unit slot of that `=`.
        unit_slot: Option<MathEditNode>,
    },
    /// A definition that shows its value (`lhs := rhs = [unit]`).
    ShownDefinition {
        /// [`Define`](Self::Define) or [`GlobalDefine`](Self::GlobalDefine).
        /// Its slots keep the paths they have without the `=`.
        base: Box<MathEditStmt>,
        /// Display-unit slot of the `=`.
        unit_slot: Option<MathEditNode>,
    },
}

impl MathEditStmt {
    /// The statement without the evaluations chained behind it.
    pub fn base(&self) -> &MathEditStmt {
        match self {
            Self::SymbolicChain { base, .. } | Self::ShownDefinition { base, .. } => base.base(),
            other => other,
        }
    }

    /// The variable, function or array that a definition gives a value to.
    pub fn defined_name(&self) -> Option<&str> {
        let (Self::Define { lhs, .. } | Self::GlobalDefine { lhs, .. }) = self.base() else {
            return None;
        };
        let array = match lhs {
            MathEditNode::Index { target, .. } => target,
            MathEditNode::Infix {
                op: InfixKind::MatrixColumn,
                lhs,
                ..
            } => lhs,
            other => other,
        };
        let (MathEditNode::Token(name) | MathEditNode::Call { name, .. }) = array else {
            return None;
        };
        Some(name.trim()).filter(|name| !name.is_empty())
    }

    /// Every name bound by this statement, including each target of a
    /// destructuring definition matrix.
    pub fn defined_names(&self) -> Vec<String> {
        let (Self::Define { lhs, .. } | Self::GlobalDefine { lhs, .. }) = self.base() else {
            return Vec::new();
        };
        if let Some(target) = lhs.to_expr() {
            if let Some(entries) = target.destructure_entries() {
                return entries
                    .iter()
                    .filter_map(|entry| match entry {
                        Expr::Ident(name) => Some(name.clone()),
                        Expr::Index { target, .. } => match target.as_ref() {
                            Expr::Ident(name) => Some(name.clone()),
                            _ => None,
                        },
                        _ => None,
                    })
                    .collect();
            }
            if let Some((name, _)) = target.element_target() {
                return vec![name.to_string()];
            }
            if let Some(name) = self.defined_name() {
                return vec![name.to_string()];
            }
        }
        self.defined_name()
            .map(str::to_string)
            .into_iter()
            .collect()
    }

    /// True for evaluations chained behind another statement.
    pub fn is_chain(&self) -> bool {
        matches!(
            self,
            Self::SymbolicChain { .. } | Self::ShownDefinition { .. }
        )
    }

    /// Definition of a variable that has a value to show, such as `a := 2`.
    fn defines_a_value(&self) -> bool {
        match self {
            Self::Define { lhs, rhs } | Self::GlobalDefine { lhs, rhs } => {
                !matches!(lhs, MathEditNode::Call { .. })
                    && !matches!(rhs, MathEditNode::Placeholder)
            }
            _ => false,
        }
    }

    /// The flags that hide the expression and the keywords of a symbolic
    /// evaluation.
    fn hidden_symbolic_parts_mut(&mut self) -> Option<(&mut bool, &mut bool)> {
        match self {
            Self::SymbolicEval {
                hide_lhs,
                hide_keywords,
                ..
            }
            | Self::SymbolicChain {
                hide_lhs,
                hide_keywords,
                ..
            } => Some((hide_lhs, hide_keywords)),
            _ => None,
        }
    }

    /// True when the statement carries a symbolic evaluation arrow.
    pub fn is_symbolic(&self) -> bool {
        self.symbolic_keywords().is_some()
    }

    /// True when a numeric result follows the statement (`expr =`).
    pub fn shows_value(&self) -> bool {
        matches!(
            self,
            Self::Evaluate { .. }
                | Self::SymbolicChain { numeric: true, .. }
                | Self::ShownDefinition { .. }
        )
    }

    /// Keyword stack of the symbolic evaluation arrow, if there is one.
    pub fn symbolic_keywords(&self) -> Option<&[SymbolicKeywordEdit]> {
        match self {
            Self::SymbolicEval { keywords, .. } | Self::SymbolicChain { keywords, .. } => {
                Some(keywords)
            }
            _ => None,
        }
    }

    fn symbolic_keywords_mut(&mut self) -> Option<&mut Vec<SymbolicKeywordEdit>> {
        match self {
            Self::SymbolicEval { keywords, .. } | Self::SymbolicChain { keywords, .. } => {
                Some(keywords)
            }
            _ => None,
        }
    }

    /// Slot of the expression that is defined or evaluated.
    fn expression_step(&self) -> PathStep {
        match self {
            Self::Bare(_) => PathStep::StmtBare,
            Self::Define { .. } => PathStep::StmtDefineRhs,
            Self::GlobalDefine { .. } => PathStep::StmtGlobalRhs,
            Self::Evaluate { .. } => PathStep::StmtEvalExpr,
            Self::SymbolicEval { .. } => PathStep::StmtSymbolicExpr,
            Self::SymbolicChain { base, .. } | Self::ShownDefinition { base, .. } => {
                base.expression_step()
            }
        }
    }

    /// Node in the statement slot `step`.
    fn slot(&self, step: &PathStep) -> Option<&MathEditNode> {
        Some(match (self, step) {
            (Self::Bare(node), PathStep::StmtBare) => node,
            (Self::Define { lhs, .. }, PathStep::StmtDefineLhs) => lhs,
            (Self::Define { rhs, .. }, PathStep::StmtDefineRhs) => rhs,
            (Self::GlobalDefine { lhs, .. }, PathStep::StmtGlobalLhs) => lhs,
            (Self::GlobalDefine { rhs, .. }, PathStep::StmtGlobalRhs) => rhs,
            (Self::Evaluate { expr, .. }, PathStep::StmtEvalExpr) => expr,
            (
                Self::Evaluate { unit_slot, .. }
                | Self::SymbolicChain { unit_slot, .. }
                | Self::ShownDefinition { unit_slot, .. },
                PathStep::StmtEvalUnit,
            ) => unit_slot.as_ref()?,
            (Self::SymbolicEval { expr, .. }, PathStep::StmtSymbolicExpr) => expr,
            (_, PathStep::StmtSymbolicKeyword(index)) => {
                &self.symbolic_keywords()?.get(*index)?.name
            }
            (_, PathStep::StmtSymbolicKeywordArg(keyword, arg)) => {
                self.symbolic_keywords()?.get(*keyword)?.args.get(*arg)?
            }
            (Self::SymbolicChain { base, .. } | Self::ShownDefinition { base, .. }, _) => {
                return base.slot(step);
            }
            _ => return None,
        })
    }

    fn slot_mut(&mut self, step: &PathStep) -> Option<&mut MathEditNode> {
        Some(match (self, step) {
            (Self::Bare(node), PathStep::StmtBare) => node,
            (Self::Define { lhs, .. }, PathStep::StmtDefineLhs) => lhs,
            (Self::Define { rhs, .. }, PathStep::StmtDefineRhs) => rhs,
            (Self::GlobalDefine { lhs, .. }, PathStep::StmtGlobalLhs) => lhs,
            (Self::GlobalDefine { rhs, .. }, PathStep::StmtGlobalRhs) => rhs,
            (Self::Evaluate { expr, .. }, PathStep::StmtEvalExpr) => expr,
            (
                Self::Evaluate { unit_slot, .. }
                | Self::SymbolicChain { unit_slot, .. }
                | Self::ShownDefinition { unit_slot, .. },
                PathStep::StmtEvalUnit,
            ) => unit_slot.as_mut()?,
            (Self::SymbolicEval { expr, .. }, PathStep::StmtSymbolicExpr) => expr,
            (stmt, PathStep::StmtSymbolicKeyword(index)) => {
                &mut stmt.symbolic_keywords_mut()?.get_mut(*index)?.name
            }
            (stmt, PathStep::StmtSymbolicKeywordArg(keyword, arg)) => stmt
                .symbolic_keywords_mut()?
                .get_mut(*keyword)?
                .args
                .get_mut(*arg)?,
            (Self::SymbolicChain { base, .. } | Self::ShownDefinition { base, .. }, _) => {
                return base.slot_mut(step);
            }
            _ => return None,
        })
    }

    /// Statement slots in reading order.
    fn slot_steps(&self) -> Vec<PathStep> {
        let mut steps = match self {
            Self::Bare(_) => vec![PathStep::StmtBare],
            Self::Define { .. } => vec![PathStep::StmtDefineLhs, PathStep::StmtDefineRhs],
            Self::GlobalDefine { .. } => vec![PathStep::StmtGlobalLhs, PathStep::StmtGlobalRhs],
            Self::Evaluate { .. } => vec![PathStep::StmtEvalExpr],
            Self::SymbolicEval { .. } => vec![PathStep::StmtSymbolicExpr],
            Self::SymbolicChain { base, .. } | Self::ShownDefinition { base, .. } => {
                base.slot_steps()
            }
        };
        for (index, keyword) in self.symbolic_keywords().into_iter().flatten().enumerate() {
            steps.push(PathStep::StmtSymbolicKeyword(index));
            for arg in 0..keyword.args.len() {
                steps.push(PathStep::StmtSymbolicKeywordArg(index, arg));
            }
        }
        if self.slot(&PathStep::StmtEvalUnit).is_some() {
            steps.push(PathStep::StmtEvalUnit);
        }
        steps
    }
}

/// One navigation step along a [`NodePath`].
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum PathStep {
    /// Root expression of [`MathEditStmt::Bare`].
    StmtBare,
    /// Left-hand side of [`MathEditStmt::Define`].
    StmtDefineLhs,
    /// Right-hand side of [`MathEditStmt::Define`].
    StmtDefineRhs,
    /// Expression of [`MathEditStmt::Evaluate`].
    StmtEvalExpr,
    /// Optional unit slot of [`MathEditStmt::Evaluate`].
    StmtEvalUnit,
    /// Operand of [`MathEditNode::Unary`].
    UnaryOperand,
    /// Left operand of [`MathEditNode::Binary`].
    BinaryLhs,
    /// Right operand of [`MathEditNode::Binary`].
    BinaryRhs,
    /// Numerator of [`MathEditNode::Fraction`].
    FractionNum,
    /// Denominator of [`MathEditNode::Fraction`].
    FractionDen,
    /// Base of [`MathEditNode::Power`].
    PowerBase,
    /// Exponent of [`MathEditNode::Power`].
    PowerExp,
    /// Radicand of [`MathEditNode::Sqrt`].
    SqrtRadicand,
    /// Degree index of [`MathEditNode::NthRoot`].
    NthRootIndex,
    /// Radicand of [`MathEditNode::NthRoot`].
    NthRootRadicand,
    /// Inner node of [`MathEditNode::Parens`].
    ParensInner,
    /// Inner node of [`MathEditNode::Abs`].
    AbsInner,
    /// Argument `usize` of [`MathEditNode::Call`].
    CallArg(usize),
    /// Target expression of [`MathEditNode::Index`].
    IndexTarget,
    /// Index expression `usize` of [`MathEditNode::Index`].
    IndexArg(usize),
    /// Cell `(row, col)` of [`MathEditNode::Matrix`].
    MatrixCell {
        /// Zero-based row index.
        row: usize,
        /// Zero-based column index.
        col: usize,
    },
    /// Left operand of [`MathEditNode::Compare`].
    CompareLhs,
    /// Right operand of [`MathEditNode::Compare`].
    CompareRhs,
    /// Left operand of [`MathEditNode::Logical`].
    LogicalLhs,
    /// Right operand of [`MathEditNode::Logical`].
    LogicalRhs,
    /// Start expression of [`MathEditNode::Range`].
    RangeStart,
    /// Optional second expression of [`MathEditNode::Range`].
    RangeNext,
    /// End expression of [`MathEditNode::Range`].
    RangeEnd,
    /// Left-hand side of a global definition (`≡`).
    StmtGlobalLhs,
    /// Right-hand side of a global definition (`≡`).
    StmtGlobalRhs,
    /// Left expression of a symbolic evaluation statement.
    StmtSymbolicExpr,
    /// Keyword name leaf `usize` of a symbolic evaluation stack.
    StmtSymbolicKeyword(usize),
    /// Argument `(keyword, arg)` of a symbolic evaluation stack.
    StmtSymbolicKeywordArg(usize, usize),
    /// Operand of a [`MathEditNode::Postfix`] operator.
    PostfixOperand,
    /// Left operand of a [`MathEditNode::Infix`] operator.
    InfixLhs,
    /// Right operand of a [`MathEditNode::Infix`] operator.
    InfixRhs,
    /// Differentiation variable of [`MathEditNode::Derivative`].
    DerivativeVar,
    /// Optional derivative order of [`MathEditNode::Derivative`].
    DerivativeOrder,
    /// Body of [`MathEditNode::Derivative`].
    DerivativeBody,
    /// Integration variable of [`MathEditNode::Integral`].
    IntegralVar,
    /// Lower limit of [`MathEditNode::Integral`].
    IntegralLower,
    /// Upper limit of [`MathEditNode::Integral`].
    IntegralUpper,
    /// Integrand of [`MathEditNode::Integral`].
    IntegralBody,
    /// Bound index variable of [`MathEditNode::BigOperator`].
    BigOpVar,
    /// Lower bound / range iterable of [`MathEditNode::BigOperator`].
    BigOpLower,
    /// Upper bound of [`MathEditNode::BigOperator`].
    BigOpUpper,
    /// Summand/factor body of [`MathEditNode::BigOperator`].
    BigOpBody,
    /// Limit variable of [`MathEditNode::Limit`].
    LimitVar,
    /// Limit target of [`MathEditNode::Limit`].
    LimitTarget,
    /// Limit body of [`MathEditNode::Limit`].
    LimitBody,
    /// Gradient variable `usize` of [`MathEditNode::Gradient`].
    GradientVar(usize),
    /// Gradient body of [`MathEditNode::Gradient`].
    GradientBody,
    /// Nested program step/field path.
    Program(ProgramPath),
}

/// Path from [`MathEditStmt`] to a specific [`MathEditNode`].
///
/// The first step always identifies the top-level statement slot (`StmtBare`,
/// `StmtDefineLhs`, `StmtDefineRhs`, `StmtEvalExpr`, or `StmtEvalUnit`).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Default)]
pub struct NodePath(pub Vec<PathStep>);

impl NodePath {
    /// Construct a path containing a single statement-slot step.
    pub fn single(step: PathStep) -> Self {
        Self(vec![step])
    }

    /// Return a new path with `step` appended.
    pub fn with(&self, step: PathStep) -> Self {
        let mut steps = self.0.clone();
        steps.push(step);
        Self(steps)
    }

    /// Return the parent path, or `None` if this path is already at a statement root.
    pub fn parent(&self) -> Option<Self> {
        if self.0.len() <= 1 {
            None
        } else {
            Some(Self(self.0[..self.0.len() - 1].to_vec()))
        }
    }

    /// Return the last step in the path, if any.
    pub fn last(&self) -> Option<PathStep> {
        self.0.last().cloned()
    }

    /// Number of steps in the path.
    pub fn len(&self) -> usize {
        self.0.len()
    }

    /// True if the path has no steps.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

/// Caret position and optional structural selection inside [`StructEditor`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditCursor {
    /// Path to the active leaf node.
    pub path: NodePath,
    /// Character offset inside a [`MathEditNode::Token`] or [`MathEditNode::StringLit`].
    pub caret: usize,
    /// Number of ancestor levels expanded via `Space` (`0` = no structural expansion).
    pub selection_depth: usize,
    /// The whole leaf at `path` is selected (first `Space` in Prime).
    pub leaf_selected: bool,
    /// Caret sits immediately after the structure at `path` (for example after a
    /// fraction, power, parenthesis group, or call) without selecting it.
    pub after_structure: bool,
    /// Caret sits behind the result of `→`. `path` is then the last leaf in
    /// front of the result, where the caret goes back to.
    pub at_result: bool,
    /// `→` or `=` and its result are marked red: pressing `Backspace` or
    /// `Delete` once more removes them, anything else drops the mark.
    pub result_marked: bool,
}

impl EditCursor {
    /// Create a cursor at `path` with caret offset `caret` and no structural selection.
    pub fn new(path: NodePath, caret: usize) -> Self {
        Self {
            path,
            caret,
            selection_depth: 0,
            leaf_selected: false,
            after_structure: false,
            at_result: false,
            result_marked: false,
        }
    }

    /// Create a caret positioned immediately after the structure at `path`.
    pub fn after(path: NodePath) -> Self {
        Self {
            path,
            caret: 0,
            selection_depth: 0,
            leaf_selected: false,
            after_structure: true,
            at_result: false,
            result_marked: false,
        }
    }

    /// True when a leaf or an enclosing sub-expression is selected.
    pub fn has_selection(&self) -> bool {
        self.selection_depth > 0 || self.leaf_selected
    }

    /// Return the currently selected [`NodePath`], accounting for `selection_depth`.
    ///
    /// Always retains at least the statement-slot root step (`len >= 1`).
    pub fn selected_path(&self) -> NodePath {
        if self.path.0.is_empty() {
            return self.path.clone();
        }
        let max_pop = self.path.0.len().saturating_sub(1);
        let pop = self.selection_depth.min(max_pop);
        NodePath(self.path.0[..self.path.0.len() - pop].to_vec())
    }
}

/// High-level editing action dispatched to [`StructEditor::apply`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MathEditAction {
    /// Insert a typed character (handles Mathcad structural triggers `:`, `=`, `/`, `^`, `\`, `[`, `(`, `)`, `,`, `|`, `+`, `-`, `*`, `!`, and normal token characters).
    InsertChar(char),
    /// Insert an `n`-th root (`Ctrl+\`), wrapping the active selection if any.
    NthRoot,
    /// Insert a `rows x cols` matrix (`Ctrl+M`, typically `2x2`).
    InsertMatrix {
        /// Number of rows (clamped to at least 1).
        rows: usize,
        /// Number of columns (clamped to at least 1).
        cols: usize,
    },
    /// Insert a 2×1 column vector, wrapping the active operand/selection if any.
    InsertVector,
    /// Insert a comparison operator (`=`, `≠`, `≤`, `≥`, `<`, `>`), wrapping
    /// the active operand/selection into `lhs` and placing the cursor on `rhs`.
    InsertCompare(CompareOp),
    /// Insert a logical connective (`∧`, `∨`), wrapping the active
    /// comparison/selection into `lhs` and placing the cursor on `rhs`.
    InsertLogical(LogicalOp),
    /// Apply logical negation `¬` to the active operand/selection.
    InsertNot,
    /// Insert a range (`start..end`), wrapping the active operand/selection
    /// into `start` and placing the cursor on `end`.
    InsertRange,
    /// Insert a column to the right of the current matrix cell (`Shift+Space`).
    MatrixAddCol,
    /// Insert a row below the current matrix cell (`Shift+Enter`).
    MatrixAddRow,
    /// Toggle the character immediately before the caret between Latin and Greek (`Ctrl+G`).
    ToggleGreek,
    /// Toggle literal subscript (`_`) at the active token (`Ctrl+Minus`).
    ToggleSubscript,
    /// Expand structural selection one level up the AST (`Space`).
    ExpandSelection,
    /// Shrink structural selection one level down toward the caret.
    ShrinkSelection,
    /// Drop the whole selection and keep the caret (`Escape`).
    ContractSelection,
    /// Extend the selection over what precedes it (`Shift+Left`).
    SelectLeft,
    /// Extend the selection over what follows it (`Shift+Right`).
    SelectRight,
    /// Extend the selection to the start of its slot or program line (`Shift+Home`).
    SelectToStart,
    /// Extend the selection to the end of its slot or program line (`Shift+End`).
    SelectToEnd,
    /// Move to the start of the expression or program line (`Home`).
    MoveToStart,
    /// Move to the end of the expression or program line (`End`).
    MoveToEnd,
    /// Move left over a whole token or structure (`Ctrl+Left`).
    MoveTermLeft,
    /// Move right over a whole token or structure (`Ctrl+Right`).
    MoveTermRight,
    /// Move to the next editable slot (`Tab`).
    NextSlot,
    /// Move to the previous editable slot (`Shift+Tab`).
    PrevSlot,
    /// Move cursor left (character-wise inside tokens, then to previous slot).
    MoveLeft,
    /// Move cursor right (character-wise inside tokens, then to next slot or out of wrapper).
    MoveRight,
    /// Move cursor vertically up (e.g. denominator → numerator, matrix row up).
    MoveUp,
    /// Move cursor vertically down (e.g. numerator → denominator, matrix row down).
    /// Also moves between stacked symbolic keywords.
    MoveDown,
    /// Delete character before caret or unwrap empty structural container.
    Backspace,
    /// Delete character after caret or unwrap empty structural container.
    Delete,
    /// Commit the region (`Enter`) — adds a program step inside a program
    /// block, otherwise commits and advances below.
    Commit,
    /// Insert a definite integral template (`Ctrl+Shift+I`).
    InsertIntegral,
    /// Insert a derivative (`d/dx`) or partial derivative (`∂/∂x`) template.
    InsertDerivative {
        /// True for a partial derivative.
        partial: bool,
    },
    /// Insert a summation template (`∑`).
    InsertSummation,
    /// Insert a product template (`∏`).
    InsertProduct,
    /// Insert a limit template (`lim`).
    InsertLimit,
    /// Insert a gradient template (`∇`).
    InsertGradient,
    /// Wrap the active selection with a postfix/accent operator.
    InsertPostfix(PostfixKind),
    /// Insert an infix operator with the active operand as left side.
    InsertInfix(InfixKind),
    /// Convert the current statement into a global definition (`≡`).
    InsertGlobalDefine,
    /// Insert a bold equality comparison (`=`).
    InsertBoldEqual,
    /// Toggle an equation line break (`Ctrl+Shift+Enter`) on the nearest
    /// enclosing inline binary operator.
    ToggleEquationBreak,
    /// Insert a vertical-bar program block.
    InsertProgram,
    /// Insert a programming construct inside the current program block.
    InsertProgramStatement(ProgramStatementKind),
    /// Convert the identifier at the cursor to the matching program operator
    /// (`Ctrl+J`), e.g. `if` to a program `if` block.
    ConvertToOperator,
    /// Append a new empty step line after the current program step.
    ProgramAddStep,
    /// Leave the current loop/if/try body and add a new outer program line
    /// after the enclosing control-flow block (`Shift+Enter`).
    ProgramExitBody,
    /// Append the prime operator to the function name at the cursor
    /// (`Ctrl+'`), `f′(x)`. Repeating it raises the derivative order.
    InsertPrime,
    /// Append a symbolic evaluation (`→`) to the statement, wherever the cursor
    /// is, or move to the keyword stack of the one already there.
    InsertSymbolicEval,
    /// Append a symbolic keyword or modifier to the `→` stack.
    AddSymbolicKeyword(&'static str),
    /// Insert an empty symbolic keyword row below the current keyword
    /// (`Shift+Enter` in a symbolic keyword stack).
    SymbolicAddKeywordRow,
    /// Remove the last/current symbolic keyword from the `→` stack.
    RemoveSymbolicKeyword,
    /// Toggle `Hide LHS` on the symbolic evaluation.
    ToggleHideSymbolicLhs,
    /// Toggle `Hide Keywords` on the symbolic evaluation.
    ToggleHideSymbolicKeywords,
    /// Set the identifier label style for the active token.
    SetLabel(IdentifierLabel),
    /// Insert a row above the active matrix cell.
    MatrixInsertRowAbove,
    /// Insert a row below the active matrix cell.
    MatrixInsertRowBelow,
    /// Insert a column left of the active matrix cell.
    MatrixInsertColLeft,
    /// Insert a column right of the active matrix cell.
    MatrixInsertColRight,
    /// Delete the active matrix row.
    MatrixDeleteRow,
    /// Delete the active matrix column.
    MatrixDeleteCol,
    /// Undo the last structural mutation.
    Undo,
    /// Redo a previously undone structural mutation.
    Redo,
}

/// Outcome returned by [`StructEditor::apply`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MathEditOutcome {
    /// The editor state (tree, cursor, or selection) changed.
    Changed,
    /// The action had no effect.
    NoOp,
    /// The user pressed `Enter`; the caller should commit the region and advance focus.
    CommitAndAdvance,
    /// The user pressed `=` on an already-defined statement; caller may trigger evaluation or insert an eval region.
    RequestEval,
}

/// Bounding geometry for one node in a laid-out [`StructEditor`] expression.
#[derive(Debug, Clone, PartialEq)]
pub struct SlotEntry {
    /// Structural path of the node.
    pub path: NodePath,
    /// Bounding rectangle in layout-local document points.
    pub rect: Rect,
    /// Y coordinate of the node's baseline in layout-local document points.
    pub baseline: f32,
    /// Effective font size in points for this node.
    pub font_size: f32,
    /// True when this node is a leaf edit slot (`Placeholder`, `Token`, or `StringLit`).
    pub is_leaf: bool,
}

/// Map from [`NodePath`] to bounding geometry in document points.
///
/// Produced alongside [`LayoutBox`] by [`StructEditor::to_layout_box`] so the
/// GUI layer can paint the structural caret, selection highlight, and handle
/// click-to-place cursor placement directly on the 2D layout.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct SlotMap {
    entries: Vec<SlotEntry>,
    /// Box of the whole statement with its result.
    extent: Rect,
}

/// Room taken by the `=` between an expression and its result, in points.
const EQUALS_WIDTH: f32 = 8.0;

impl SlotMap {
    /// Return all recorded slot entries.
    pub fn entries(&self) -> &[SlotEntry] {
        &self.entries
    }

    /// Look up the bounding rectangle for `path`.
    pub fn rect_for(&self, path: &NodePath) -> Option<Rect> {
        self.entry_for(path).map(|e| e.rect)
    }

    /// Look up the full [`SlotEntry`] for `path`.
    pub fn entry_for(&self, path: &NodePath) -> Option<&SlotEntry> {
        self.entries.iter().find(|e| &e.path == path)
    }

    /// Hit-test a point in layout-local document points.
    ///
    /// Returns the deepest (smallest-area) slot containing `point`. If `point`
    /// lies outside all slot boxes, returns the nearest leaf slot by Euclidean
    /// distance to its bounding rectangle.
    pub fn hit_test(&self, point: Point) -> Option<&SlotEntry> {
        let mut best_inside: Option<&SlotEntry> = None;
        for entry in &self.entries {
            if entry.rect.contains(point) {
                let better = match best_inside {
                    None => true,
                    Some(prev) => {
                        let prev_area = prev.rect.width * prev.rect.height;
                        let area = entry.rect.width * entry.rect.height;
                        entry.path.len() > prev.path.len()
                            || (entry.path.len() == prev.path.len() && area <= prev_area)
                    }
                };
                if better {
                    best_inside = Some(entry);
                }
            }
        }
        if best_inside.is_some() {
            return best_inside;
        }
        // A click on the result means its unit.
        let is_unit = |e: &&SlotEntry| e.path.0.first() == Some(&PathStep::StmtEvalUnit);
        let expression_end = self
            .entries
            .iter()
            .filter(|e| !is_unit(e))
            .map(|e| e.rect.right())
            .fold(f32::NEG_INFINITY, f32::max);
        let on_result = point.x > expression_end + EQUALS_WIDTH;
        // Fallback: nearest leaf entry.
        let leaves = || self.entries.iter().filter(|e| e.is_leaf);
        let has_unit = on_result && leaves().any(|e| is_unit(&e));
        leaves().filter(|e| !has_unit || is_unit(e)).min_by(|a, b| {
            let da = rect_distance_sq(a.rect, point);
            let db = rect_distance_sq(b.rect, point);
            da.total_cmp(&db)
        })
    }
}

fn rect_distance_sq(rect: Rect, p: Point) -> f32 {
    let dx = if p.x < rect.x {
        rect.x - p.x
    } else if p.x > rect.right() {
        p.x - rect.right()
    } else {
        0.0
    };
    let dy = if p.y < rect.y {
        rect.y - p.y
    } else if p.y > rect.bottom() {
        p.y - rect.bottom()
    } else {
        0.0
    };
    dx * dx + dy * dy
}

#[derive(Debug, Clone, PartialEq)]
struct EditorSnapshot {
    stmt: MathEditStmt,
    cursor: EditCursor,
    raw_source: bool,
}

/// Pure 2D structural math editor state with undo/redo history.
#[derive(Debug, Clone, PartialEq)]
pub struct StructEditor {
    stmt: MathEditStmt,
    cursor: EditCursor,
    undo_stack: Vec<EditorSnapshot>,
    redo_stack: Vec<EditorSnapshot>,
    max_history: usize,
    /// Set after a symbolic keyword is chosen from the palette/menu so the
    /// next token typed becomes an argument (or next keyword) instead of
    /// gluing onto the keyword name (`parfracx`).
    symbolic_keyword_menu_open: bool,
    /// Set while the tree holds stored source that does not parse. Characters
    /// are then edited literally, and each edit retries the structural parse.
    raw_source: bool,
    /// Set right after `Space` selected a number, so that a letter typed next
    /// attaches a unit to it (`3 m`) instead of replacing it.
    space_selected_number: bool,
    /// Lay out the parts of a symbolic result that are hidden otherwise.
    show_hidden_parts: bool,
}

impl Default for StructEditor {
    fn default() -> Self {
        Self::new_empty()
    }
}

/// Replace placeholder glyphs in canonical structural source with
/// [`PLACEHOLDER_TOKEN`] while leaving string-literal contents untouched.
pub fn placeholder_token_source(source: &str) -> String {
    let mut out = String::with_capacity(source.len());
    let mut in_string = false;
    let mut escaped = false;
    for ch in source.chars() {
        if in_string {
            out.push(ch);
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_string = false;
            }
        } else if ch == '"' {
            in_string = true;
            out.push(ch);
        } else if PLACEHOLDER_GLYPH.starts_with(ch) || ch == '□' {
            out.push_str(PLACEHOLDER_TOKEN);
        } else {
            out.push(ch);
        }
    }
    out
}

/// True when a statement AST still contains placeholder slots represented by
/// [`PLACEHOLDER_TOKEN`] (e.g. an incomplete inline embedded math expression).
pub fn statement_has_placeholders(statement: &Statement) -> bool {
    StructEditor::from_statement(statement).has_placeholders()
}

impl StructEditor {
    /// Create a new editor containing a single empty [`MathEditNode::Placeholder`].
    pub fn new_empty() -> Self {
        Self {
            stmt: MathEditStmt::Bare(MathEditNode::Placeholder),
            cursor: EditCursor::new(NodePath::single(PathStep::StmtBare), 0),
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            max_history: DEFAULT_MAX_HISTORY,
            symbolic_keyword_menu_open: false,
            raw_source: false,
            space_selected_number: false,
            show_hidden_parts: false,
        }
    }

    /// Build an editor initialized from a parsed [`Statement`].
    pub fn from_statement(stmt: &Statement) -> Self {
        let edit_stmt = match stmt {
            Statement::Define { name, expr } => MathEditStmt::Define {
                lhs: MathEditNode::Token(name.clone()),
                rhs: MathEditNode::from_expr(expr),
            },
            Statement::DefineElements { target, expr }
            | Statement::DefineDestructure { target, expr } => MathEditStmt::Define {
                lhs: MathEditNode::from_expr(target),
                rhs: MathEditNode::from_expr(expr),
            },
            Statement::GlobalDefine { name, expr } => MathEditStmt::GlobalDefine {
                lhs: MathEditNode::Token(name.clone()),
                rhs: MathEditNode::from_expr(expr),
            },
            Statement::GlobalDefineDestructure { target, expr } => MathEditStmt::GlobalDefine {
                lhs: MathEditNode::from_expr(target),
                rhs: MathEditNode::from_expr(expr),
            },
            Statement::DefineFunction { name, params, body } => MathEditStmt::Define {
                lhs: MathEditNode::Call {
                    name: name.clone(),
                    args: params
                        .iter()
                        .map(|p| MathEditNode::Token(p.clone()))
                        .collect(),
                },
                rhs: MathEditNode::from_expr(body),
            },
            Statement::SymbolicEval {
                expr,
                keywords,
                hide_lhs,
                hide_keywords,
            } => MathEditStmt::SymbolicEval {
                expr: MathEditNode::from_expr(expr),
                keywords: keywords_from_core(keywords),
                hide_lhs: *hide_lhs,
                hide_keywords: *hide_keywords,
            },
            Statement::SymbolicChain {
                base,
                symbolic,
                numeric,
            } => MathEditStmt::SymbolicChain {
                base: Box::new(match Self::from_statement(base).stmt {
                    MathEditStmt::Evaluate { expr, .. } => MathEditStmt::Bare(expr),
                    definition => definition,
                }),
                keywords: keywords_from_core(&symbolic.keywords),
                hide_lhs: symbolic.hide_lhs,
                hide_keywords: symbolic.hide_keywords,
                numeric: numeric.is_some(),
                unit_slot: numeric
                    .as_ref()
                    .and_then(|numeric| numeric.unit.as_ref())
                    .map(MathEditNode::from_expr),
            },
            Statement::ShownDefinition { base, numeric } => MathEditStmt::ShownDefinition {
                base: Box::new(Self::from_statement(base).stmt),
                unit_slot: numeric.unit.as_ref().map(MathEditNode::from_expr),
            },
            Statement::Evaluate(expr) => MathEditStmt::Evaluate {
                expr: MathEditNode::from_expr(expr),
                unit_slot: None,
            },
        };
        let mut edit_stmt = edit_stmt;
        normalize_placeholder_stmt(&mut edit_stmt);
        let mut editor = Self {
            stmt: edit_stmt,
            cursor: EditCursor::new(NodePath::single(PathStep::StmtBare), 0),
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            max_history: DEFAULT_MAX_HISTORY,
            symbolic_keyword_menu_open: false,
            raw_source: false,
            space_selected_number: false,
            show_hidden_parts: false,
        };
        if let Some(last_leaf) = editor.leaf_paths().pop() {
            let caret = editor
                .node_at(&last_leaf)
                .map_or(0, MathEditNode::leaf_char_len);
            editor.cursor = EditCursor::new(last_leaf, caret);
        }
        editor
    }

    /// Build an editor by parsing linear Mathcrab source via [`mathcrab_parser::parse_statement`].
    ///
    /// Empty or whitespace-only input returns [`Self::new_empty`]. Canonical
    /// structural source containing placeholder slots (`▯`) is understood and
    /// restored with [`MathEditNode::Placeholder`] nodes intact. If parsing
    /// fails, returns an `Err(ParseError)`.
    pub fn from_source(src: &str) -> Result<Self, mathcrab_parser::ParseError> {
        let trimmed = src.trim();
        if trimmed.is_empty()
            || trimmed == PLACEHOLDER_GLYPH
            || trimmed == "□"
            || trimmed == PLACEHOLDER_TOKEN
        {
            return Ok(Self::new_empty());
        }
        let normalized = placeholder_token_source(src);
        let marked = mark_grouping_parens(&normalized);
        let parsed = mathcrab_parser::parse_statement(&marked)?;
        let mut editor = Self::from_statement(&parsed);
        // Bare expressions are laid out without a trailing `=`; an implicit
        // evaluate wrapper from the linear parser is folded back to `Bare`
        // whenever the source did not explicitly end with `=`.
        if !source_has_explicit_eval(&normalized) && matches!(parsed, Statement::Evaluate(_)) {
            let old = std::mem::replace(
                &mut editor.stmt,
                MathEditStmt::Bare(MathEditNode::Placeholder),
            );
            if let MathEditStmt::Evaluate {
                expr,
                unit_slot: None,
            } = old
            {
                editor.stmt = MathEditStmt::Bare(expr);
                if let Some(last_leaf) = editor.leaf_paths().pop() {
                    let caret = editor
                        .node_at(&last_leaf)
                        .map_or(0, MathEditNode::leaf_char_len);
                    editor.cursor = EditCursor::new(last_leaf, caret);
                }
            } else {
                editor.stmt = old;
            }
        }
        Ok(editor)
    }

    /// Reopen a stored math source even when it is currently parse-invalid.
    ///
    /// Valid and placeholder-bearing sources are restored structurally through
    /// [`Self::from_source`]. Any other stored source is kept verbatim in a
    /// single leaf token positioned at the end so reopening an invalid region
    /// never falls back to an empty placeholder editor or discards the
    /// expression the user typed. The first edit that makes the text valid
    /// again rebuilds the structural tree with the caret at the same place.
    pub fn from_stored_source(src: &str) -> Self {
        if let Ok(editor) = Self::from_source(src) {
            return editor;
        }
        let mut editor = Self::new_empty();
        if src.trim().is_empty() {
            return editor;
        }
        // Labels belong to names, and there are none until the source parses.
        let src = &*NameLabel::strip_all(src);
        editor.stmt = MathEditStmt::Bare(MathEditNode::Token(src.to_string()));
        editor.cursor = EditCursor::new(NodePath::single(PathStep::StmtBare), src.chars().count());
        editor.raw_source = true;
        editor
    }

    /// Parse canonical structural source that still contains placeholder slots,
    /// returning `None` for complete or unparseable sources.
    pub fn from_incomplete_source(src: &str) -> Option<Self> {
        let editor = Self::from_source(src).ok()?;
        editor.has_placeholders().then_some(editor)
    }

    /// Borrow the current structural statement.
    pub fn stmt(&self) -> &MathEditStmt {
        &self.stmt
    }

    /// The empty boxes from left to right.
    pub fn placeholder_paths(&self) -> Vec<NodePath> {
        let mut paths = self.leaf_paths();
        paths.retain(|path| matches!(self.node_at(path), Some(MathEditNode::Placeholder)));
        paths
    }

    /// Borrow the current edit cursor.
    pub fn cursor(&self) -> &EditCursor {
        &self.cursor
    }

    /// Return the currently selected [`NodePath`] (expanded by `selection_depth`).
    pub fn selected_path(&self) -> NodePath {
        self.cursor.selected_path()
    }

    /// Focus the first argument placeholder of the innermost function call
    /// containing the cursor (used after inserting a call template so users
    /// fill arguments left-to-right with `Tab`).
    pub fn focus_first_call_argument(&mut self) -> bool {
        for step in self.cursor.path.0.iter_mut().rev() {
            if let PathStep::CallArg(index) = step {
                *index = 0;
                self.cursor.caret = 0;
                self.cursor.selection_depth = 0;
                self.cursor.leaf_selected = false;
                return true;
            }
        }
        false
    }

    /// Explicitly set the cursor (clearing invalid offsets).
    pub fn set_cursor(&mut self, cursor: EditCursor) {
        if let Some(node) = self.node_at(&cursor.path) {
            let clamped_caret = cursor.caret.min(node.leaf_char_len());
            let max_depth = cursor.path.len().saturating_sub(1);
            self.cursor = EditCursor {
                path: cursor.path,
                caret: clamped_caret,
                selection_depth: cursor.selection_depth.min(max_depth),
                leaf_selected: cursor.leaf_selected,
                after_structure: cursor.after_structure
                    && cursor.selection_depth == 0
                    && !cursor.leaf_selected,
                at_result: cursor.at_result && self.has_symbolic_result(),
                result_marked: false,
            };
        }
    }

    /// Set or clear an explicit identifier label override at the active cursor
    /// token ([`IdentifierLabel::Auto`] removes the override).
    pub fn set_token_label(&mut self, label: IdentifierLabel) -> MathEditOutcome {
        let path = self.cursor.selected_path();
        if let Some(MathEditNode::Call { name, .. }) = self.node_at(&path) {
            let labelled = label.on(name);
            if labelled == *name {
                return MathEditOutcome::NoOp;
            }
            self.push_undo();
            if let Some(MathEditNode::Call { name, .. }) = self.node_at_mut(&path) {
                *name = labelled;
            }
            return MathEditOutcome::Changed;
        }
        let Some(name) = self.node_at(&path).and_then(token_identifier) else {
            return MathEditOutcome::NoOp;
        };
        let labelled = label.on(&name);
        if labelled == name {
            return MathEditOutcome::NoOp;
        }
        self.push_undo();
        if let Some(MathEditNode::Token(text)) = self.node_at_mut(&path) {
            *text = labelled;
        }
        MathEditOutcome::Changed
    }

    /// Label of the name at the cursor; `None` when there is no name.
    pub fn token_label(&self) -> Option<IdentifierLabel> {
        let node = self.node_at(&self.cursor.selected_path())?;
        let name = match node {
            MathEditNode::Call { name, .. } => name.clone(),
            other => token_identifier(other)?,
        };
        Some(NameLabel::of(&name).into())
    }

    /// Lay out hidden parts of a symbolic result too, so they can be edited.
    pub fn show_hidden_parts(&mut self) {
        self.show_hidden_parts = true;
    }

    /// True if undo history is non-empty.
    pub fn can_undo(&self) -> bool {
        !self.undo_stack.is_empty()
    }

    /// True if redo history is non-empty.
    pub fn can_redo(&self) -> bool {
        !self.redo_stack.is_empty()
    }

    /// True if any required expression slot contains an unfilled [`MathEditNode::Placeholder`].
    ///
    /// Note that an optional empty `unit_slot` on [`MathEditStmt::Evaluate`]
    /// does not prevent evaluation (just like Mathcad's `F =`), so it is not
    /// counted as an unfinished placeholder here.
    pub fn has_placeholders(&self) -> bool {
        self.stmt.slot_steps().iter().any(|step| {
            !matches!(
                step,
                PathStep::StmtEvalUnit | PathStep::StmtSymbolicKeyword(_)
            ) && self
                .stmt
                .slot(step)
                .is_some_and(MathEditNode::has_placeholders)
        })
    }

    /// Return the canonical source of the optional evaluation unit slot when filled.
    pub fn unit_slot_source(&self) -> Option<String> {
        match &self.stmt {
            MathEditStmt::Evaluate {
                unit_slot: Some(node),
                ..
            }
            | MathEditStmt::SymbolicChain {
                unit_slot: Some(node),
                ..
            }
            | MathEditStmt::ShownDefinition {
                unit_slot: Some(node),
                ..
            } if !node.has_placeholders() => Some(node.to_canonical_source()),
            _ => None,
        }
    }

    /// Whether a unit has been started but still has empty boxes (`km/▯`).
    pub fn unit_slot_is_incomplete(&self) -> bool {
        matches!(
            &self.stmt,
            MathEditStmt::Evaluate { unit_slot: Some(node), .. }
                if *node != MathEditNode::Placeholder && node.has_placeholders()
        )
    }

    /// Populate or clear the optional trailing display-unit conversion slot on
    /// an [`MathEditStmt::Evaluate`] statement (no-op for other statement kinds).
    pub fn set_unit_slot(&mut self, unit: Option<&str>) {
        if let MathEditStmt::Evaluate { unit_slot, .. } = &mut self.stmt {
            *unit_slot = match unit.map(str::trim).filter(|u| !u.is_empty()) {
                Some(sym) => Some(unit_node(sym)),
                None => Some(MathEditNode::Placeholder),
            };
        }
    }

    /// Show the empty unit box behind a chained `=`.
    pub fn open_unit_slot(&mut self) {
        if let MathEditStmt::SymbolicChain {
            numeric: true,
            unit_slot: unit_slot @ None,
            ..
        }
        | MathEditStmt::ShownDefinition {
            unit_slot: unit_slot @ None,
            ..
        } = &mut self.stmt
        {
            *unit_slot = Some(MathEditNode::Placeholder);
        }
    }

    /// Convert the current structural tree into a [`Statement`].
    ///
    /// Returns `None` cleanly whenever unfinished placeholders or incomplete
    /// tokens exist, so callers never surface noisy syntax errors mid-edit.
    pub fn to_statement(&self) -> Option<Statement> {
        Self::stmt_to_core(&self.stmt)
    }

    fn stmt_to_core(stmt: &MathEditStmt) -> Option<Statement> {
        match stmt {
            MathEditStmt::Bare(node) => Some(Statement::Evaluate(node.to_expr()?)),
            MathEditStmt::Evaluate { expr, .. } => Some(Statement::Evaluate(expr.to_expr()?)),
            MathEditStmt::Define { lhs, rhs } => {
                let rhs_expr = rhs.to_expr()?;
                lhs_to_statement(lhs, rhs_expr, false)
            }
            MathEditStmt::GlobalDefine { lhs, rhs } => {
                let rhs_expr = rhs.to_expr()?;
                lhs_to_statement(lhs, rhs_expr, true)
            }
            MathEditStmt::SymbolicEval {
                expr,
                keywords,
                hide_lhs,
                hide_keywords,
            } => Some(Statement::SymbolicEval {
                expr: expr.to_expr()?,
                keywords: keywords_to_core(keywords)?,
                hide_lhs: *hide_lhs,
                hide_keywords: *hide_keywords,
            }),
            MathEditStmt::SymbolicChain {
                base,
                keywords,
                hide_lhs,
                hide_keywords,
                numeric,
                unit_slot,
            } => {
                let symbolic = SymbolicSpec {
                    keywords: keywords_to_core(keywords)?,
                    hide_lhs: *hide_lhs,
                    hide_keywords: *hide_keywords,
                };
                let numeric = numeric.then(|| NumericEval {
                    unit: unit_slot.as_ref().and_then(MathEditNode::to_expr),
                });
                Some(Self::stmt_to_core(base)?.with_symbolic(symbolic, numeric))
            }
            MathEditStmt::ShownDefinition { base, unit_slot } => {
                let unit = unit_slot.as_ref().and_then(MathEditNode::to_expr);
                Some(Self::stmt_to_core(base)?.with_shown_value(NumericEval { unit }))
            }
        }
    }

    /// Convert the current structural tree into a [`Statement`], including
    /// unfilled placeholder slots.
    ///
    /// Unlike [`Self::to_statement`], placeholders are serialized through the
    /// linear parser as reserved identifier tokens that the renderer draws as
    /// placeholder boxes and [`Self::from_statement`] converts back to
    /// [`MathEditNode::Placeholder`] nodes. This preserves incomplete inline
    /// math structure across commit/re-open without a stale last-valid AST.
    pub fn to_statement_with_placeholders(&self) -> Option<Statement> {
        if let Some(statement) = self.to_statement() {
            return Some(statement);
        }
        if !self.has_placeholders() {
            return None;
        }
        let source = placeholder_token_source(&self.to_canonical_source());
        mathcrab_parser::parse_statement(&source).ok()
    }

    /// Convert the primary expression into a core [`Expr`] suitable for
    /// [`mathcrab_render::layout()`], returning `None` if incomplete.
    pub fn to_render_expr(&self) -> Option<Expr> {
        self.stmt.slot(&self.stmt.expression_step())?.to_expr()
    }

    /// Serialize the current editing tree to canonical linear Mathcrab source.
    pub fn to_canonical_source(&self) -> String {
        Self::stmt_source(&self.stmt)
    }

    fn stmt_source(stmt: &MathEditStmt) -> String {
        match stmt {
            MathEditStmt::Bare(node) => node.to_canonical_source(),
            MathEditStmt::Define { lhs, rhs } => {
                format!(
                    "{} := {}",
                    lhs.to_canonical_source(),
                    rhs.to_canonical_source()
                )
            }
            MathEditStmt::GlobalDefine { lhs, rhs } => {
                format!(
                    "{} ≡ {}",
                    lhs.to_canonical_source(),
                    rhs.to_canonical_source()
                )
            }
            MathEditStmt::Evaluate { expr, unit_slot } => {
                expr.to_canonical_source() + &numeric_tail_source(unit_slot.as_ref())
            }
            MathEditStmt::SymbolicEval {
                expr,
                keywords,
                hide_lhs,
                hide_keywords,
            } => {
                expr.to_canonical_source()
                    + &symbolic_tail_source(keywords, *hide_lhs, *hide_keywords)
            }
            MathEditStmt::SymbolicChain {
                base,
                keywords,
                hide_lhs,
                hide_keywords,
                numeric,
                unit_slot,
            } => {
                let mut out = Self::stmt_source(base);
                out.push_str(&symbolic_tail_source(keywords, *hide_lhs, *hide_keywords));
                if *numeric {
                    out.push_str(&numeric_tail_source(unit_slot.as_ref()));
                }
                out
            }
            MathEditStmt::ShownDefinition { base, unit_slot } => {
                Self::stmt_source(base) + &numeric_tail_source(unit_slot.as_ref())
            }
        }
    }

    /// Lay out the current structural tree into a [`LayoutBox`] and a [`SlotMap`]
    /// mapping every [`NodePath`] to its bounding [`Rect`] in document points.
    pub fn to_layout_box(
        &self,
        style: &LayoutStyle,
        shaper: &dyn TextShaper,
    ) -> (LayoutBox, SlotMap) {
        self.to_layout_box_with_eval(style, shaper, None)
    }

    /// Lay out the current structural tree with an optional inline evaluation
    /// result placed between `=` and the trailing `unit_slot` (so the unit
    /// conversion slot always sits cleanly to the right of the evaluated value
    /// with zero overlap).
    pub fn to_layout_box_with_eval(
        &self,
        style: &LayoutStyle,
        shaper: &dyn TextShaper,
        eval_text: Option<&str>,
    ) -> (LayoutBox, SlotMap) {
        self.to_layout_box_with_eval_and_units(style, shaper, eval_text, None)
    }

    /// Lay out the current structural tree with an optional inline evaluation
    /// result and an optional unit predicate so unit tokens (and non-empty
    /// `unit_slot` tokens) emit upright (`italic: false`) styling during active
    /// editing.
    pub fn to_layout_box_with_eval_and_units(
        &self,
        style: &LayoutStyle,
        shaper: &dyn TextShaper,
        eval_text: Option<&str>,
        is_unit: Option<&dyn Fn(&str) -> bool>,
    ) -> (LayoutBox, SlotMap) {
        self.to_layout_box_with_eval_layout_and_units(style, shaper, None, eval_text, is_unit)
    }

    /// Lay out the current structural tree with an already-typeset rich result
    /// layout (for 2D scientific/fraction/unit result styling) and an optional
    /// unit predicate.
    pub fn to_layout_box_with_eval_layout_and_units(
        &self,
        style: &LayoutStyle,
        shaper: &dyn TextShaper,
        eval_layout: Option<&LayoutBox>,
        eval_text: Option<&str>,
        is_unit: Option<&dyn Fn(&str) -> bool>,
    ) -> (LayoutBox, SlotMap) {
        let mut revealed = None;
        if self.show_hidden_parts && self.stmt.is_symbolic() {
            let stmt = revealed.insert(self.stmt.clone());
            if let Some((hide_lhs, hide_keywords)) = stmt.hidden_symbolic_parts_mut() {
                (*hide_lhs, *hide_keywords) = (false, false);
            }
        }
        let annotated = layout_stmt(
            revealed.as_ref().unwrap_or(&self.stmt),
            style,
            shaper,
            eval_layout,
            eval_text,
            is_unit,
        );
        let mut entries = Vec::new();
        collect_slots(Point { x: 0.0, y: 0.0 }, &annotated, &mut entries);
        let metrics = annotated.layout.metrics();
        let extent = Rect::new(0.0, 0.0, metrics.width.0, metrics.height.0);
        (annotated.layout, SlotMap { entries, extent })
    }

    /// Compute the vertical caret rectangle in layout-local document points for
    /// the current cursor using `slot_map` and `shaper`.
    pub fn caret_rect(
        &self,
        slot_map: &SlotMap,
        shaper: &dyn TextShaper,
        caret_width: f32,
    ) -> Option<Rect> {
        let entry = slot_map.entry_for(&self.cursor.path)?;
        if self.cursor.at_result {
            let expr = NodePath::single(self.stmt.expression_step());
            let line = slot_map.rect_for(&expr).unwrap_or(entry.rect);
            return Some(Rect::new(
                slot_map.extent.right() + RESULT_CARET_GAP,
                line.y,
                caret_width.max(0.5),
                line.height.max(entry.font_size),
            ));
        }
        if self.cursor.after_structure {
            return Some(Rect::new(
                entry.rect.right(),
                entry.rect.y,
                caret_width.max(0.5),
                entry.rect.height.max(entry.font_size),
            ));
        }
        let node = self.node_at(&self.cursor.path)?;
        let x_offset = match node {
            MathEditNode::Token(s) | MathEditNode::StringLit(s) => {
                let mut prefix: String = s.chars().take(self.cursor.caret).collect();
                if matches!(node, MathEditNode::StringLit(_)) {
                    // The opening quote is drawn in front of the text.
                    prefix.insert(0, '"');
                }
                let text_style = match node {
                    MathEditNode::Token(_) => token_style(s),
                    _ => TextStyle::NORMAL,
                };
                shaper.measure(&prefix, entry.font_size, text_style).width.0
            }
            _ => 0.0,
        };
        Some(Rect::new(
            entry.rect.x + x_offset,
            entry.rect.y,
            caret_width.max(0.5),
            entry.rect.height.max(entry.font_size),
        ))
    }

    /// Area of `→` or `=` with everything behind it, while it is marked to be
    /// removed.
    pub fn marked_result_rect(&self, slot_map: &SlotMap) -> Option<Rect> {
        if !self.cursor.result_marked {
            return None;
        }
        let from = if self.has_symbolic_result() {
            NodePath::single(self.stmt.expression_step())
        } else {
            self.cursor.path.clone()
        };
        let left = slot_map.rect_for(&from)?.right();
        let all = slot_map.extent;
        Some(Rect::new(left, all.y, all.right() - left, all.height))
    }

    /// Place the cursor at a clicked point in layout-local document points.
    ///
    /// Returns `true` if a slot was found and the cursor was updated.
    pub fn place_cursor_at_point(
        &mut self,
        point: Point,
        slot_map: &SlotMap,
        shaper: &dyn TextShaper,
    ) -> bool {
        let Some(entry) = slot_map.hit_test(point) else {
            return false;
        };
        if self.has_symbolic_result() && !entry.rect.contains(point) {
            // Right of the arrow is the result, which has no slots.
            let front = slot_map.entries.iter().map(|entry| entry.rect.right());
            if point.x > front.fold(0.0, f32::max) + entry.font_size * 0.3 {
                self.place_caret_behind_result();
                return true;
            }
        }
        let target_path = if entry.is_leaf {
            entry.path.clone()
        } else {
            self.first_leaf_under(&entry.path)
                .unwrap_or_else(|| entry.path.clone())
        };
        let Some(node) = self.node_at(&target_path) else {
            return false;
        };
        let caret = match node {
            MathEditNode::Token(s) | MathEditNode::StringLit(s) => {
                let leaf_entry = slot_map.entry_for(&target_path).unwrap_or(entry);
                let rel_x = (point.x - leaf_entry.rect.x).max(0.0);
                let text_style = match node {
                    MathEditNode::Token(_) => token_style(s),
                    _ => TextStyle::NORMAL,
                };
                nearest_caret_offset(
                    NameLabel::base(s),
                    rel_x,
                    leaf_entry.font_size,
                    text_style,
                    shaper,
                )
            }
            _ => 0,
        };
        self.cursor = EditCursor::new(target_path, caret);
        true
    }

    /// Apply an editing action to the structural editor.
    pub fn apply(&mut self, action: MathEditAction) -> MathEditOutcome {
        let after_space = std::mem::take(&mut self.space_selected_number);
        if after_space
            && let MathEditAction::InsertChar(ch) = action
            && (ch.is_alphabetic() || matches!(ch, '°' | '℃' | '℉'))
        {
            // `3 m` attaches the unit instead of typing over the number.
            let caret = self
                .node_at(&self.cursor.path)
                .map_or(0, MathEditNode::leaf_char_len);
            self.cursor = EditCursor::new(self.cursor.path.clone(), caret);
            if ch.is_alphabetic() {
                return self.as_one_undo(|editor| {
                    editor.insert_binary(BinaryOp::Mul);
                    editor.insert_token_char(ch)
                });
            }
        }
        // Undo and redo restore the raw-source state along with the tree.
        if !self.raw_source || matches!(action, MathEditAction::Undo | MathEditAction::Redo) {
            return self.apply_action(action);
        }
        let had_selection = self.cursor.has_selection();
        let source = self.to_canonical_source();
        let outcome = match action {
            MathEditAction::InsertChar(ch)
                if !had_selection
                    && matches!(self.stmt, MathEditStmt::Bare(MathEditNode::Token(_))) =>
            {
                self.insert_raw_char(ch)
            }
            action => self.apply_action(action),
        };
        if outcome == MathEditOutcome::Changed && self.to_canonical_source() != source {
            if had_selection && matches!(self.stmt, MathEditStmt::Bare(MathEditNode::Token(_))) {
                // The invalid source was selected and typed over.
                self.raw_source = false;
            } else {
                self.rebuild_from_raw_source();
            }
        }
        outcome
    }

    /// Insert `ch` literally into the flat token holding invalid source.
    fn insert_raw_char(&mut self, ch: char) -> MathEditOutcome {
        if ch.is_control() {
            return MathEditOutcome::NoOp;
        }
        self.push_undo();
        let caret = self.cursor.caret;
        if let MathEditStmt::Bare(MathEditNode::Token(text)) = &mut self.stmt {
            insert_char_at(text, caret, ch);
            self.cursor.caret += 1;
        }
        MathEditOutcome::Changed
    }

    /// Replace invalid source by its structural tree once it parses, keeping
    /// the undo history and the caret's place in the text.
    fn rebuild_from_raw_source(&mut self) {
        let Ok(mut rebuilt) = Self::from_source(&self.to_canonical_source()) else {
            return;
        };
        if let Some(prefix) = self.source_before(&self.cursor.path, self.cursor.caret) {
            rebuilt.move_caret_to_source(&prefix);
        }
        self.stmt = rebuilt.stmt;
        self.cursor = rebuilt.cursor;
        self.raw_source = false;
    }

    /// Canonical source left of the caret position `caret` in the leaf `path`.
    fn source_before(&self, path: &NodePath, caret: usize) -> Option<String> {
        // A private-use character that cannot be part of valid source.
        const MARK: char = '\u{F8FE}';
        let mut marked = Self {
            stmt: self.stmt.clone(),
            ..Self::new_empty()
        };
        match marked.node_at_mut(path)? {
            MathEditNode::Token(text) | MathEditNode::StringLit(text) => {
                insert_char_at(text, caret, MARK);
            }
            slot @ MathEditNode::Placeholder => *slot = MathEditNode::Token(MARK.to_string()),
            _ => return None,
        }
        let mut source = marked.to_canonical_source();
        source.truncate(source.find(MARK)?);
        Some(source)
    }

    /// Place the caret where the linear source `prefix` ends.
    ///
    /// Parsing may change spacing and grouping, so positions are matched by the
    /// number of name and number characters before them. Behind a closing
    /// parenthesis the group is selected, as when `)` is typed.
    fn move_caret_to_source(&mut self, prefix: &str) {
        let is_text = |ch: char| ch.is_alphanumeric() || matches!(ch, '_' | '\'' | '′' | '.' | '°');
        let measure = |source: &str| {
            (
                source.chars().filter(|ch| is_text(*ch)).count(),
                source.trim_end().chars().next_back().is_some_and(is_text),
            )
        };
        let closed = prefix
            .chars()
            .rev()
            .filter(|ch| !ch.is_whitespace())
            .take_while(|ch| *ch == ')')
            .count();
        let (count, after_text) = measure(prefix);
        // Only the end of the last operand lies directly before a `)`.
        let after_text = after_text || closed > 0;
        let mut best: Option<((usize, bool), EditCursor)> = None;
        for path in self.leaf_paths() {
            let len = self.node_at(&path).map_or(0, MathEditNode::leaf_char_len);
            for caret in 0..=len {
                let Some(before) = self.source_before(&path, caret) else {
                    continue;
                };
                let (leaf_count, leaf_after_text) = measure(&before);
                let distance = (count.abs_diff(leaf_count), after_text != leaf_after_text);
                if best.as_ref().is_none_or(|(least, _)| distance < *least) {
                    best = Some((distance, EditCursor::new(path.clone(), caret)));
                }
            }
        }
        if let Some((_, cursor)) = best {
            self.cursor = cursor;
        }
        let groups = (1..self.cursor.path.len()).rev().filter(|depth| {
            matches!(
                self.cursor.path.0[*depth],
                PathStep::ParensInner | PathStep::CallArg(_)
            )
        });
        if let Some(depth) = groups.take(closed).last() {
            self.cursor.selection_depth = self.cursor.path.len() - depth;
        }
    }

    fn apply_action(&mut self, action: MathEditAction) -> MathEditOutcome {
        if !matches!(
            action,
            MathEditAction::InsertChar(_) | MathEditAction::AddSymbolicKeyword(_)
        ) {
            self.symbolic_keyword_menu_open = false;
        }
        let marked = std::mem::take(&mut self.cursor.result_marked);
        if self.cursor.at_result {
            match action {
                MathEditAction::Backspace => return self.delete_result(marked),
                // Nothing is to the right, and nothing can be typed into a
                // result.
                MathEditAction::Delete
                | MathEditAction::MoveRight
                | MathEditAction::MoveTermRight
                | MathEditAction::MoveToEnd => {
                    return if marked {
                        MathEditOutcome::Changed
                    } else {
                        MathEditOutcome::NoOp
                    };
                }
                MathEditAction::InsertChar(ch) if ch != '=' => return MathEditOutcome::NoOp,
                MathEditAction::MoveLeft => {
                    self.cursor.at_result = false;
                    return MathEditOutcome::Changed;
                }
                _ => self.cursor.at_result = false,
            }
        }
        match action {
            MathEditAction::Delete if self.caret_before_result() => self.delete_result(marked),
            MathEditAction::MoveToEnd if self.has_symbolic_result() => {
                self.place_caret_behind_result();
                MathEditOutcome::Changed
            }
            MathEditAction::MoveRight | MathEditAction::MoveTermRight
                if self.has_symbolic_result() =>
            {
                let selected = self.cursor.has_selection();
                let outcome = if action == MathEditAction::MoveRight {
                    self.move_right()
                } else {
                    self.move_term_right()
                };
                if outcome == MathEditOutcome::NoOp && !selected {
                    self.cursor.at_result = true;
                    return MathEditOutcome::Changed;
                }
                outcome
            }
            MathEditAction::Commit => {
                if self.cursor_in_program() {
                    self.program_commit()
                } else {
                    MathEditOutcome::CommitAndAdvance
                }
            }
            MathEditAction::Undo => self.undo(),
            MathEditAction::Redo => self.redo(),
            MathEditAction::ExpandSelection => self.expand_selection(),
            MathEditAction::ShrinkSelection => self.shrink_selection(),
            MathEditAction::ContractSelection => self.contract_selection(),
            MathEditAction::SelectLeft => self.extend_selection(true, false),
            MathEditAction::SelectRight => self.extend_selection(false, false),
            MathEditAction::SelectToStart => self.extend_selection(true, true),
            MathEditAction::SelectToEnd => self.extend_selection(false, true),
            MathEditAction::MoveToStart => self.move_to_edge(true),
            MathEditAction::MoveToEnd => self.move_to_edge(false),
            MathEditAction::MoveTermLeft => self.move_term_left(),
            MathEditAction::MoveTermRight => self.move_term_right(),
            MathEditAction::NextSlot => self.move_slot(1),
            MathEditAction::PrevSlot => self.move_slot(-1),
            MathEditAction::MoveLeft => self.move_left(),
            MathEditAction::MoveRight => self.move_right(),
            MathEditAction::MoveUp => self.move_line(true),
            MathEditAction::MoveDown => self.move_line(false),
            MathEditAction::ToggleGreek => self.toggle_greek(),
            MathEditAction::ToggleSubscript => self.toggle_subscript(),
            MathEditAction::NthRoot => self.insert_nth_root(),
            MathEditAction::InsertMatrix { rows, cols } => self.insert_matrix(rows, cols),
            MathEditAction::InsertVector => self.insert_matrix(2, 1),
            MathEditAction::InsertCompare(op) => self.insert_compare(op),
            MathEditAction::InsertLogical(op) => self.insert_logical(op),
            MathEditAction::InsertNot => self.insert_unary(UnaryOp::Not),
            MathEditAction::InsertRange => self.insert_range(),
            MathEditAction::MatrixAddCol => self.matrix_insert_col_right(),
            MathEditAction::MatrixAddRow => self.matrix_insert_row_below(),
            MathEditAction::InsertIntegral => self.insert_integral(),
            MathEditAction::InsertDerivative { partial } => self.insert_derivative(partial),
            MathEditAction::InsertSummation => self.insert_big_operator(BigOpKind::Summation),
            MathEditAction::InsertProduct => self.insert_big_operator(BigOpKind::Product),
            MathEditAction::InsertLimit => self.insert_limit(),
            MathEditAction::InsertGradient => self.insert_gradient(),
            MathEditAction::InsertPostfix(kind) => self.insert_postfix(kind),
            MathEditAction::InsertInfix(kind) => self.insert_infix(kind),
            MathEditAction::InsertGlobalDefine => self.insert_global_define(),
            MathEditAction::InsertBoldEqual => self.insert_compare(CompareOp::Eq),
            MathEditAction::ToggleEquationBreak => self.toggle_equation_break(),
            MathEditAction::InsertProgram => self.insert_program(),
            MathEditAction::InsertProgramStatement(kind) => self.insert_program_statement(kind),
            MathEditAction::ConvertToOperator => self.convert_to_operator(),
            MathEditAction::ProgramAddStep => self.program_add_step(),
            MathEditAction::ProgramExitBody => self.program_exit_body(false),
            MathEditAction::InsertPrime => self.insert_prime(),
            MathEditAction::InsertSymbolicEval => self.insert_symbolic_eval(),
            MathEditAction::AddSymbolicKeyword(name) => self.add_symbolic_keyword(name),
            MathEditAction::SymbolicAddKeywordRow => self.symbolic_add_keyword_row(),
            MathEditAction::RemoveSymbolicKeyword => self.remove_symbolic_keyword(),
            MathEditAction::ToggleHideSymbolicLhs => self.toggle_symbolic_flag(true),
            MathEditAction::ToggleHideSymbolicKeywords => self.toggle_symbolic_flag(false),
            MathEditAction::SetLabel(label) => self.set_token_label(label),
            MathEditAction::MatrixInsertRowAbove => self.matrix_insert_row_above(),
            MathEditAction::MatrixInsertRowBelow => self.matrix_insert_row_below(),
            MathEditAction::MatrixInsertColLeft => self.matrix_insert_col_left(),
            MathEditAction::MatrixInsertColRight => self.matrix_insert_col_right(),
            MathEditAction::MatrixDeleteRow => self.matrix_delete_row(),
            MathEditAction::MatrixDeleteCol => self.matrix_delete_col(),
            MathEditAction::Backspace => self.backspace(),
            MathEditAction::Delete => self.delete(),
            MathEditAction::InsertChar(ch) => {
                if matches!(ch, '+' | '-' | '*' | '^') {
                    self.leave_empty_unit();
                }
                self.insert_char(ch)
            }
        }
    }

    /// Whether the caret stands right behind the `:=` of a definition.
    fn caret_at_expression_start(&self) -> bool {
        let expression = NodePath::single(self.stmt.expression_step());
        self.cursor.caret == 0
            && !self.cursor.after_structure
            && self.first_leaf_under(&expression).as_ref() == Some(&self.cursor.path)
    }

    /// Go from the empty unit of a result to the end of its expression, where
    /// an operator belongs.
    fn leave_empty_unit(&mut self) {
        let is_empty_unit = self.cursor.path.0 == [PathStep::StmtEvalUnit]
            && !self.stmt.is_symbolic()
            && matches!(
                self.stmt.slot(&PathStep::StmtEvalUnit),
                Some(MathEditNode::Placeholder)
            );
        let expression = self.stmt.expression_step();
        let leaves = self.leaf_paths();
        let end = leaves
            .iter()
            .rfind(|leaf| leaf.0.first() == Some(&expression));
        if is_empty_unit && let Some(end) = end {
            self.cursor = self.cursor_at_end(end, 1);
        }
    }

    /// Borrow the node at `path`, if valid.
    pub fn node_at(&self, path: &NodePath) -> Option<&MathEditNode> {
        let (first, rest) = path.0.split_first()?;
        let root = self.stmt.slot(first)?;
        get_node_rel(root, rest)
    }

    fn node_at_mut(&mut self, path: &NodePath) -> Option<&mut MathEditNode> {
        let (first, rest) = path.0.split_first()?;
        let root = self.stmt.slot_mut(first)?;
        get_node_rel_mut(root, rest)
    }

    fn push_undo(&mut self) {
        self.undo_stack.push(EditorSnapshot {
            stmt: self.stmt.clone(),
            cursor: self.cursor.clone(),
            raw_source: self.raw_source,
        });
        if self.undo_stack.len() > self.max_history {
            self.undo_stack.remove(0);
        }
        self.redo_stack.clear();
    }

    /// Run `edit` so that everything it changes becomes a single undo step.
    fn as_one_undo<T>(&mut self, edit: impl FnOnce(&mut Self) -> T) -> T {
        let before = EditorSnapshot {
            stmt: self.stmt.clone(),
            cursor: self.cursor.clone(),
            raw_source: self.raw_source,
        };
        let history = std::mem::take(&mut self.undo_stack);
        let result = edit(self);
        let recorded = !self.undo_stack.is_empty();
        self.undo_stack = history;
        if recorded {
            self.undo_stack.push(before);
            if self.undo_stack.len() > self.max_history {
                self.undo_stack.remove(0);
            }
        }
        result
    }

    fn undo(&mut self) -> MathEditOutcome {
        let Some(prev) = self.undo_stack.pop() else {
            return MathEditOutcome::NoOp;
        };
        self.redo_stack.push(EditorSnapshot {
            stmt: self.stmt.clone(),
            cursor: self.cursor.clone(),
            raw_source: self.raw_source,
        });
        self.stmt = prev.stmt;
        self.cursor = prev.cursor;
        self.raw_source = prev.raw_source;
        MathEditOutcome::Changed
    }

    fn redo(&mut self) -> MathEditOutcome {
        let Some(next) = self.redo_stack.pop() else {
            return MathEditOutcome::NoOp;
        };
        self.undo_stack.push(EditorSnapshot {
            stmt: self.stmt.clone(),
            cursor: self.cursor.clone(),
            raw_source: self.raw_source,
        });
        self.stmt = next.stmt;
        self.cursor = next.cursor;
        self.raw_source = next.raw_source;
        MathEditOutcome::Changed
    }

    /// Widen the selection one level: the leaf first, then each ancestor.
    fn expand_selection(&mut self) -> MathEditOutcome {
        if self.cursor.after_structure {
            let structure = self.cursor.path.clone();
            self.select_structure(&structure);
            return MathEditOutcome::Changed;
        }
        if !self.cursor.has_selection() && self.cursor_leaf_has_text() {
            self.cursor.leaf_selected = true;
            return MathEditOutcome::Changed;
        }
        let max_depth = self.cursor.path.len().saturating_sub(1);
        if self.cursor.selection_depth < max_depth {
            self.cursor.selection_depth += 1;
            MathEditOutcome::Changed
        } else {
            MathEditOutcome::NoOp
        }
    }

    /// Select the whole node at `path`, keeping the caret leaf inside it.
    fn select_structure(&mut self, path: &NodePath) {
        let leaf = if !self.cursor.after_structure && self.cursor.path.0.starts_with(&path.0) {
            self.cursor.path.clone()
        } else {
            self.last_leaf_under(path).unwrap_or_else(|| path.clone())
        };
        let selection_depth = leaf.len() - path.len();
        let caret = self.node_at(&leaf).map_or(0, MathEditNode::leaf_char_len);
        self.cursor = EditCursor {
            path: leaf,
            caret,
            selection_depth,
            leaf_selected: selection_depth == 0,
            after_structure: false,
            at_result: false,
            result_marked: false,
        };
    }

    fn shrink_selection(&mut self) -> MathEditOutcome {
        if self.cursor.selection_depth > 0 {
            self.cursor.selection_depth -= 1;
            self.cursor.leaf_selected =
                self.cursor.selection_depth == 0 && self.cursor_leaf_has_text();
            MathEditOutcome::Changed
        } else if self.cursor.leaf_selected {
            self.cursor.leaf_selected = false;
            MathEditOutcome::Changed
        } else {
            MathEditOutcome::NoOp
        }
    }

    /// Drop the selection but stay in the leaf it grew from.
    fn contract_selection(&mut self) -> MathEditOutcome {
        if !self.cursor.has_selection() {
            return MathEditOutcome::NoOp;
        }
        self.cursor.selection_depth = 0;
        self.cursor.leaf_selected = false;
        MathEditOutcome::Changed
    }

    /// Leaves of the program line holding the caret, or `None` outside programs.
    fn program_line_leaves(&self) -> Option<Vec<NodePath>> {
        let (program_path, _) = self.cursor_program_info()?;
        let Some(MathEditNode::Program(steps)) = self.node_at(&program_path) else {
            return None;
        };
        let mut lines = Vec::new();
        collect_program_visual_lines(steps, &ProgramPath::new(), &program_path, &mut lines);
        lines.into_iter().find(|line| {
            line.iter()
                .any(|leaf| leaf.0.starts_with(&self.cursor.path.0))
        })
    }

    /// `Home`/`End`: the edge of the program line holding the caret, or of the
    /// whole expression.
    fn move_to_edge(&mut self, start: bool) -> MathEditOutcome {
        let leaves = self
            .program_line_leaves()
            .unwrap_or_else(|| self.leaf_paths());
        let leaf = if start { leaves.first() } else { leaves.last() };
        let Some(leaf) = leaf else {
            return MathEditOutcome::NoOp;
        };
        let cursor = if start {
            EditCursor::new(leaf.clone(), 0)
        } else {
            self.cursor_at_end(leaf, 1)
        };
        self.move_cursor_to(cursor)
    }

    fn move_cursor_to(&mut self, cursor: EditCursor) -> MathEditOutcome {
        if self.cursor == cursor {
            return MathEditOutcome::NoOp;
        }
        self.cursor = cursor;
        MathEditOutcome::Changed
    }

    /// Caret position behind `leaf` and behind every structure ending with it,
    /// without leaving the first `min_len` path steps or a program line.
    fn cursor_at_end(&self, leaf: &NodePath, min_len: usize) -> EditCursor {
        let node = self.node_at(leaf);
        let end = EditCursor::new(leaf.clone(), node.map_or(0, MathEditNode::leaf_char_len));
        if matches!(node, Some(MathEditNode::Placeholder)) {
            return end;
        }
        let mut outermost = None;
        let mut child = leaf.clone();
        while child.len() > min_len
            && let Some(parent) = child.parent()
        {
            let step = child.last();
            if matches!(step, Some(PathStep::Program(_)))
                || self.last_leaf_under(&parent).as_ref() != Some(leaf)
            {
                break;
            }
            if is_exitable_slot(step.as_ref()) {
                outermost = Some(parent.clone());
            }
            child = parent;
        }
        outermost.map_or(end, EditCursor::after)
    }

    /// Outermost 2D structure next to the caret that starts (or ends) with
    /// `leaf` and does not contain the caret.
    fn adjacent_structure(&self, leaf: &NodePath, starts_with_leaf: bool) -> Option<NodePath> {
        let mut found = None;
        let mut path = leaf.clone();
        while let Some(parent) = path.parent() {
            let edge = if starts_with_leaf {
                self.first_leaf_under(&parent)
            } else {
                self.last_leaf_under(&parent)
            };
            if self.cursor.path.0.starts_with(&parent.0) || edge.as_ref() != Some(leaf) {
                break;
            }
            if self
                .node_at(&parent)
                .is_some_and(|node| !node.is_inline_operator())
            {
                found = Some(parent.clone());
            }
            path = parent;
        }
        found
    }

    fn move_term_left(&mut self) -> MathEditOutcome {
        if self.cursor.after_structure || self.cursor.has_selection() {
            let path = self.cursor.selected_path();
            let start = self.first_leaf_under(&path).unwrap_or(path);
            return self.move_cursor_to(EditCursor::new(start, 0));
        }
        if self.cursor.caret > 0 {
            self.cursor.caret = 0;
            return MathEditOutcome::Changed;
        }
        let leaves = self.leaf_paths();
        let Some(pos) = leaves.iter().position(|path| path == &self.cursor.path) else {
            return MathEditOutcome::NoOp;
        };
        let Some(previous) = pos.checked_sub(1).map(|index| leaves[index].clone()) else {
            return MathEditOutcome::NoOp;
        };
        let start = self
            .adjacent_structure(&previous, false)
            .and_then(|structure| self.first_leaf_under(&structure))
            .unwrap_or(previous);
        self.move_cursor_to(EditCursor::new(start, 0))
    }

    fn move_term_right(&mut self) -> MathEditOutcome {
        if self.cursor.has_selection() {
            let selected = self.cursor.selected_path();
            let Some(last) = self.last_leaf_under(&selected) else {
                return MathEditOutcome::NoOp;
            };
            return self.move_cursor_to(self.cursor_at_end(&last, selected.len()));
        }
        let leaf_len = self
            .node_at(&self.cursor.path)
            .map_or(0, MathEditNode::leaf_char_len);
        if !self.cursor.after_structure && self.cursor.caret < leaf_len {
            self.cursor.caret = leaf_len;
            return MathEditOutcome::Changed;
        }
        let Some(last) = self.last_leaf_under(&self.cursor.path) else {
            return MathEditOutcome::NoOp;
        };
        let leaves = self.leaf_paths();
        let next = leaves
            .iter()
            .position(|path| path == &last)
            .and_then(|pos| leaves.get(pos + 1).cloned());
        // Leave the enclosing slot first, exactly as Right does.
        let mut left = self.clone();
        if left.move_right() == MathEditOutcome::Changed && left.cursor.after_structure {
            self.cursor = left.cursor;
            return MathEditOutcome::Changed;
        }
        let Some(next) = next else {
            return MathEditOutcome::NoOp;
        };
        let cursor = if let Some(structure) = self.adjacent_structure(&next, true) {
            EditCursor::after(structure)
        } else {
            let caret = self.node_at(&next).map_or(0, MathEditNode::leaf_char_len);
            EditCursor::new(next, caret)
        };
        self.move_cursor_to(cursor)
    }

    /// Widen the selection towards one side, by one operand or (`all`) up to
    /// the edge of the enclosing slot or program line. Never moves the caret
    /// without selecting.
    fn extend_selection(&mut self, left: bool, all: bool) -> MathEditOutcome {
        let before = self.cursor.clone();
        let scope = self.program_line_leaves().unwrap_or_else(|| {
            let root = self.cursor.path.0.first().cloned();
            let mut leaves = self.leaf_paths();
            leaves.retain(|leaf| leaf.0.first() == root.as_ref());
            leaves
        });
        if !self.cursor.has_selection() {
            // The token or structure is selected first, unless the caret is
            // already at the edge the selection grows from.
            let leaf_len = self
                .node_at(&self.cursor.path)
                .map_or(0, MathEditNode::leaf_char_len);
            let selects_own = if self.cursor.after_structure {
                left
            } else if left {
                self.cursor.caret > 0
            } else {
                self.cursor.caret < leaf_len
            };
            if self.cursor.after_structure {
                let structure = self.cursor.path.clone();
                self.select_structure(&structure);
            } else {
                self.cursor.leaf_selected = leaf_len > 0;
            }
            if selects_own && !all {
                return MathEditOutcome::Changed;
            }
            if selects_own {
                self.widen_selection(&scope, left, all);
                return MathEditOutcome::Changed;
            }
        }
        if self.widen_selection(&scope, left, all) {
            MathEditOutcome::Changed
        } else {
            self.cursor = before;
            MathEditOutcome::NoOp
        }
    }

    /// Select an ancestor reaching further to one side inside `scope`.
    fn widen_selection(&mut self, scope: &[NodePath], left: bool, all: bool) -> bool {
        let edge = |path: &NodePath| {
            if left {
                self.first_leaf_under(path)
            } else {
                self.last_leaf_under(path)
            }
        };
        let start = edge(&self.cursor.selected_path());
        let mut reached = start;
        let mut best = None;
        for depth in self.cursor.selection_depth + 1..self.cursor.path.len() {
            let path = NodePath(self.cursor.path.0[..self.cursor.path.len() - depth].to_vec());
            let inside = [self.first_leaf_under(&path), self.last_leaf_under(&path)]
                .iter()
                .all(|leaf| leaf.as_ref().is_some_and(|leaf| scope.contains(leaf)));
            if !inside {
                break;
            }
            let ancestor_edge = edge(&path);
            if ancestor_edge != reached {
                reached = ancestor_edge;
                best = Some(depth);
                if !all {
                    break;
                }
            }
        }
        let Some(depth) = best else {
            return false;
        };
        self.cursor.selection_depth = depth;
        self.cursor.leaf_selected = false;
        true
    }

    fn cursor_leaf_has_text(&self) -> bool {
        self.node_at(&self.cursor.path)
            .is_some_and(|node| node.leaf_char_len() > 0)
    }

    fn leaf_paths(&self) -> Vec<NodePath> {
        let mut out = Vec::new();
        for step in self.stmt.slot_steps() {
            if let Some(node) = self.stmt.slot(&step) {
                collect_leaves(node, &NodePath::single(step), &mut out);
            }
        }
        out
    }

    fn first_leaf_under(&self, path: &NodePath) -> Option<NodePath> {
        let node = self.node_at(path)?;
        let mut leaves = Vec::new();
        collect_leaves(node, path, &mut leaves);
        leaves.into_iter().next()
    }

    fn last_leaf_under(&self, path: &NodePath) -> Option<NodePath> {
        let node = self.node_at(path)?;
        let mut leaves = Vec::new();
        collect_leaves(node, path, &mut leaves);
        leaves.pop()
    }

    fn move_slot(&mut self, delta: isize) -> MathEditOutcome {
        // Right after a structure the closest slot to the left is the
        // structure's own last one; Tab continues from there.
        if self.enter_from_after_structure() {
            if delta > 0 {
                self.move_slot(delta);
            }
            return MathEditOutcome::Changed;
        }
        let leaves = self.leaf_paths();
        let Some(pos) = leaves.iter().position(|p| p == &self.cursor.path) else {
            return MathEditOutcome::NoOp;
        };
        // Prime: Tab in the last matrix cell appends a row.
        if delta > 0
            && let Some((matrix_path, row, _)) = self.find_enclosing_matrix()
            && self.last_leaf_under(&matrix_path).as_ref() == Some(&self.cursor.path)
        {
            let outcome = self.matrix_insert_row_at(row + 1);
            if outcome == MathEditOutcome::Changed {
                self.cursor_to_matrix_cell(&matrix_path, row + 1, 0);
            }
            return outcome;
        }
        // Tab keeps cycling through the slots of the region.
        let target_idx = (pos as isize + delta).rem_euclid(leaves.len() as isize) as usize;
        if target_idx == pos {
            return MathEditOutcome::NoOp;
        }
        let target = leaves[target_idx].clone();
        let caret = self.node_at(&target).map_or(0, MathEditNode::leaf_char_len);
        self.cursor = EditCursor::new(target, caret);
        MathEditOutcome::Changed
    }

    fn leaves_under(&self, root: &NodePath) -> Vec<NodePath> {
        let Some(node) = self.node_at(root) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        collect_leaves(node, root, &mut out);
        out
    }

    fn next_leaf_after_subtree(&self, node_path: &NodePath) -> Option<NodePath> {
        let last = self.last_leaf_under(node_path)?;
        let leaves = self.leaf_paths();
        let pos = leaves.iter().position(|path| path == &last)?;
        leaves.get(pos + 1).cloned()
    }

    /// Innermost exitable structure (fraction denominator, power exponent,
    /// parenthesis/call argument, and so on) whose final leaf is `leaf`.
    fn exit_target_for_leaf(&self, leaf: &NodePath) -> Option<NodePath> {
        let mut child = leaf.clone();
        while let Some(parent) = child.parent() {
            let step = child.last()?;
            if is_exitable_slot(Some(&step)) && self.last_leaf_under(&parent).as_ref() == Some(leaf)
            {
                return Some(parent);
            }
            child = parent;
        }
        None
    }

    /// Move into `target_root` preserving the leaf ordinal and character offset
    /// within `source_root` as far as the target slot allows.
    fn move_between_slots(&mut self, source_root: &NodePath, target_root: &NodePath) -> bool {
        let source_leaves = self.leaves_under(source_root);
        let current_leaf = if self.cursor.after_structure {
            self.last_leaf_under(&self.cursor.path)
        } else {
            Some(self.cursor.path.clone())
        };
        let Some(current_leaf) = current_leaf else {
            return false;
        };
        let Some(source_index) = source_leaves.iter().position(|path| path == &current_leaf) else {
            return false;
        };
        let target_leaves = self.leaves_under(target_root);
        if target_leaves.is_empty() {
            return false;
        }
        let target_index = source_index.min(target_leaves.len() - 1);
        let target = target_leaves[target_index].clone();
        let caret = if self.cursor.after_structure {
            self.node_at(&target).map_or(0, MathEditNode::leaf_char_len)
        } else {
            self.cursor
                .caret
                .min(self.node_at(&target).map_or(0, MathEditNode::leaf_char_len))
        };
        self.cursor = EditCursor::new(target, caret);
        true
    }

    fn move_left(&mut self) -> MathEditOutcome {
        if self.cursor.after_structure {
            let Some(last) = self.last_leaf_under(&self.cursor.path) else {
                return MathEditOutcome::NoOp;
            };
            let caret = self.node_at(&last).map_or(0, MathEditNode::leaf_char_len);
            self.cursor = EditCursor::new(last, caret);
            return MathEditOutcome::Changed;
        }
        if self.cursor.has_selection() {
            let sel = self.cursor.selected_path();
            if let Some(first) = self.first_leaf_under(&sel) {
                self.cursor = EditCursor::new(first, 0);
                return MathEditOutcome::Changed;
            }
            self.cursor.selection_depth = 0;
            self.cursor.leaf_selected = false;
            return MathEditOutcome::Changed;
        }
        if self.cursor.caret > 0 {
            self.cursor.caret -= 1;
            return MathEditOutcome::Changed;
        }
        let leaves = self.leaf_paths();
        let Some(pos) = leaves.iter().position(|p| p == &self.cursor.path) else {
            return MathEditOutcome::NoOp;
        };
        if pos == 0 {
            return MathEditOutcome::NoOp;
        }
        let prev = leaves[pos - 1].clone();
        let caret = self.node_at(&prev).map_or(0, MathEditNode::leaf_char_len);
        self.cursor = EditCursor::new(prev, caret);
        MathEditOutcome::Changed
    }

    fn move_right(&mut self) -> MathEditOutcome {
        if self.cursor.leaf_selected && self.cursor.selection_depth == 0 {
            let caret = self
                .node_at(&self.cursor.path)
                .map_or(0, MathEditNode::leaf_char_len);
            self.cursor = EditCursor::new(self.cursor.path.clone(), caret);
            return MathEditOutcome::Changed;
        }
        if self.cursor.selection_depth > 0 {
            let sel = self.cursor.selected_path();
            if let Some(last) = self.last_leaf_under(&sel) {
                let leaves = self.leaf_paths();
                if let Some(pos) = leaves.iter().position(|p| p == &last)
                    && pos + 1 < leaves.len()
                {
                    self.cursor = EditCursor::new(leaves[pos + 1].clone(), 0);
                    return MathEditOutcome::Changed;
                }
                let caret = self.node_at(&last).map_or(0, MathEditNode::leaf_char_len);
                self.cursor = EditCursor::new(last, caret);
                return MathEditOutcome::Changed;
            }
            self.cursor.selection_depth = 0;
            return MathEditOutcome::Changed;
        }
        if self.cursor.after_structure {
            // Climb out of the next enclosing structural slot first (for
            // example the power inside `sqrt(3^2)`).
            let current = self.cursor.path.clone();
            if let Some(parent) = current.parent()
                && is_exitable_slot(current.last().as_ref())
                && self.last_leaf_under(&parent) == self.last_leaf_under(&current)
            {
                self.cursor = EditCursor::after(parent);
                return MathEditOutcome::Changed;
            }
            if let Some(next) = self.next_leaf_after_subtree(&current) {
                self.cursor = EditCursor::new(next, 0);
                return MathEditOutcome::Changed;
            }
            return MathEditOutcome::NoOp;
        }
        let is_placeholder = matches!(
            self.node_at(&self.cursor.path),
            Some(MathEditNode::Placeholder)
        );
        let char_len = self
            .node_at(&self.cursor.path)
            .map_or(0, MathEditNode::leaf_char_len);
        if self.cursor.caret < char_len {
            self.cursor.caret += 1;
            return MathEditOutcome::Changed;
        }
        // At the end of the last leaf of an exitable structural slot, stop
        // immediately after the structure instead of selecting the wrapper.
        if let Some(exit) = self.exit_target_for_leaf(&self.cursor.path) {
            if is_placeholder {
                return MathEditOutcome::NoOp;
            }
            self.cursor = EditCursor::after(exit);
            return MathEditOutcome::Changed;
        }
        let leaves = self.leaf_paths();
        let Some(pos) = leaves.iter().position(|p| p == &self.cursor.path) else {
            return MathEditOutcome::NoOp;
        };
        if pos + 1 < leaves.len() {
            self.cursor = EditCursor::new(leaves[pos + 1].clone(), 0);
            return MathEditOutcome::Changed;
        }
        // At the end of an indented loop/if/try body with no further line,
        // Right exits the body and creates a new outer program line.
        if self.cursor_in_program() && self.program_current_path_in_nested_block() {
            return self.program_exit_body(false);
        }
        MathEditOutcome::NoOp
    }

    /// Leave the caret position right after a structure for the end of the
    /// structure's last leaf. Returns `false` when there was nothing to leave.
    fn enter_from_after_structure(&mut self) -> bool {
        if !self.cursor.after_structure {
            return false;
        }
        let Some(last) = self.last_leaf_under(&self.cursor.path) else {
            return false;
        };
        let caret = self.node_at(&last).map_or(0, MathEditNode::leaf_char_len);
        self.cursor = EditCursor::new(last, caret);
        true
    }

    /// Up/Down: the nearest 2D structure first, then stacked symbolic keyword
    /// rows, then the program line above or below.
    fn move_line(&mut self, up: bool) -> MathEditOutcome {
        let start = self.cursor.clone();
        let entered = self.enter_from_after_structure();
        let mut outcome = self.move_vertical(up);
        if outcome == MathEditOutcome::NoOp {
            outcome = self.move_symbolic_keyword_line(up);
        }
        if outcome == MathEditOutcome::NoOp {
            outcome = self.program_move_line(up);
        }
        if entered && outcome == MathEditOutcome::NoOp {
            let one_line = self.cursor.path.0[start.path.len()..].iter().all(|step| {
                use PathStep::{BinaryLhs, BinaryRhs, CallArg, ParensInner};
                matches!(step, BinaryLhs | BinaryRhs | CallArg(_) | ParensInner)
            });
            if one_line {
                // Nothing above or below: stay behind the structure.
                self.cursor = start;
            } else {
                outcome = MathEditOutcome::Changed;
            }
        }
        outcome
    }

    /// Move to the keyword row above or below the current one, keeping the
    /// leaf ordinal and caret offset as far as the target row allows.
    fn move_symbolic_keyword_line(&mut self, up: bool) -> MathEditOutcome {
        let Some(PathStep::StmtSymbolicKeyword(index) | PathStep::StmtSymbolicKeywordArg(index, _)) =
            self.cursor.path.0.first()
        else {
            return MathEditOutcome::NoOp;
        };
        let index = *index;
        let Some(keywords) = self.stmt.symbolic_keywords() else {
            return MathEditOutcome::NoOp;
        };
        if index >= keywords.len() {
            return MathEditOutcome::NoOp;
        }
        let target_index = if up {
            let Some(previous) = index.checked_sub(1) else {
                return MathEditOutcome::NoOp;
            };
            previous
        } else {
            let next = index + 1;
            if next >= keywords.len() {
                return MathEditOutcome::NoOp;
            }
            next
        };
        let current_root = NodePath::single(PathStep::StmtSymbolicKeyword(index));
        let target_root = NodePath::single(PathStep::StmtSymbolicKeyword(target_index));
        if self.move_between_slots(&current_root, &target_root) {
            MathEditOutcome::Changed
        } else {
            MathEditOutcome::NoOp
        }
    }

    fn move_vertical(&mut self, up: bool) -> MathEditOutcome {
        // Walk up from current path to find the nearest 2D vertical structure.
        for depth in (1..self.cursor.path.len()).rev() {
            let step = self.cursor.path.0[depth].clone();
            let parent_path = NodePath(self.cursor.path.0[..depth].to_vec());
            let target_step = match (self.node_at(&parent_path), step.clone(), up) {
                (Some(MathEditNode::Fraction { .. }), PathStep::FractionDen, true) => {
                    Some(PathStep::FractionNum)
                }
                (Some(MathEditNode::Fraction { .. }), PathStep::FractionNum, false) => {
                    Some(PathStep::FractionDen)
                }
                (Some(MathEditNode::Power { .. }), PathStep::PowerBase, true) => {
                    Some(PathStep::PowerExp)
                }
                (Some(MathEditNode::Power { .. }), PathStep::PowerExp, false) => {
                    Some(PathStep::PowerBase)
                }
                (Some(MathEditNode::NthRoot { .. }), PathStep::NthRootRadicand, true) => {
                    Some(PathStep::NthRootIndex)
                }
                (Some(MathEditNode::NthRoot { .. }), PathStep::NthRootIndex, false) => {
                    Some(PathStep::NthRootRadicand)
                }
                (Some(MathEditNode::Index { .. }), PathStep::IndexArg(_), true) => {
                    Some(PathStep::IndexTarget)
                }
                (Some(MathEditNode::Index { .. }), PathStep::IndexTarget, false) => {
                    Some(PathStep::IndexArg(0))
                }
                (Some(MathEditNode::Integral { .. }), PathStep::IntegralLower, true) => {
                    Some(PathStep::IntegralUpper)
                }
                (Some(MathEditNode::Integral { .. }), PathStep::IntegralUpper, false) => {
                    Some(PathStep::IntegralLower)
                }
                (Some(MathEditNode::BigOperator { .. }), PathStep::BigOpLower, true) => {
                    match self.node_at(&parent_path) {
                        Some(MathEditNode::BigOperator { upper: Some(_), .. }) => {
                            Some(PathStep::BigOpUpper)
                        }
                        _ => None,
                    }
                }
                (Some(MathEditNode::BigOperator { .. }), PathStep::BigOpUpper, false) => {
                    Some(PathStep::BigOpLower)
                }
                (Some(MathEditNode::Matrix { .. }), PathStep::MatrixCell { row, col }, true)
                    if row > 0 =>
                {
                    Some(PathStep::MatrixCell { row: row - 1, col })
                }
                (Some(MathEditNode::Matrix { .. }), PathStep::MatrixCell { row, col }, false) => {
                    match self.node_at(&parent_path) {
                        Some(MathEditNode::Matrix { rows, .. }) if row + 1 < *rows => {
                            Some(PathStep::MatrixCell { row: row + 1, col })
                        }
                        _ => None,
                    }
                }
                (
                    Some(MathEditNode::Binary {
                        line_break: true, ..
                    }),
                    PathStep::BinaryRhs,
                    true,
                ) => Some(PathStep::BinaryLhs),
                (
                    Some(MathEditNode::Binary {
                        line_break: true, ..
                    }),
                    PathStep::BinaryLhs,
                    false,
                ) => Some(PathStep::BinaryRhs),
                _ => None,
            };
            if let Some(next_step) = target_step {
                let source_root = parent_path.with(step);
                let target_root = parent_path.with(next_step);
                if self.move_between_slots(&source_root, &target_root) {
                    return MathEditOutcome::Changed;
                }
            }
        }
        MathEditOutcome::NoOp
    }

    fn toggle_greek(&mut self) -> MathEditOutcome {
        let path = self.cursor.path.clone();
        let caret = self.cursor.caret;
        let Some(MathEditNode::Token(text)) = self.node_at(&path) else {
            return MathEditOutcome::NoOp;
        };
        let Some(toggled) = greek::toggle_greek_before_offset(text, caret) else {
            return MathEditOutcome::NoOp;
        };
        self.push_undo();
        if let Some(MathEditNode::Token(slot)) = self.node_at_mut(&path) {
            *slot = toggled;
        }
        self.cursor.selection_depth = 0;
        self.cursor.leaf_selected = false;
        MathEditOutcome::Changed
    }

    fn toggle_subscript(&mut self) -> MathEditOutcome {
        let path = self.cursor.selected_path();
        let Some(MathEditNode::Token(text)) = self.node_at(&path).cloned() else {
            return MathEditOutcome::NoOp;
        };
        if text.trim().is_empty() {
            return MathEditOutcome::NoOp;
        }
        let (text, label) = NameLabel::split(&text);
        let chars: Vec<char> = text.chars().collect();
        let caret = if self.cursor.path == path {
            self.cursor.caret.min(chars.len())
        } else {
            chars.len()
        };
        let underscore = chars.iter().position(|ch| *ch == '_');
        self.push_undo();
        let mut new_text: String;
        let new_caret: usize;
        if let Some(index) = underscore
            && caret > index
        {
            let mut next = chars;
            next.remove(index);
            new_text = next.into_iter().collect();
            new_caret = caret.saturating_sub(1);
        } else {
            let mut next = chars;
            let insert_at = caret.min(next.len());
            next.insert(insert_at, '_');
            new_caret = insert_at + 1;
            new_text = next.into_iter().collect();
        }
        new_text.extend(label.map(NameLabel::mark));
        if let Some(MathEditNode::Token(slot)) = self.node_at_mut(&path) {
            *slot = new_text;
        }
        self.cursor = EditCursor::new(path, new_caret);
        MathEditOutcome::Changed
    }

    fn insert_nth_root(&mut self) -> MathEditOutcome {
        let target_path = self.cursor.selected_path();
        if self.node_at(&target_path).is_none() {
            return MathEditOutcome::NoOp;
        }
        self.push_undo();
        if let Some(slot) = self.node_at_mut(&target_path) {
            let old = std::mem::replace(slot, MathEditNode::Placeholder);
            *slot = MathEditNode::NthRoot {
                index: Box::new(MathEditNode::Placeholder),
                radicand: Box::new(old),
            };
        }
        self.cursor = EditCursor::new(target_path.with(PathStep::NthRootIndex), 0);
        MathEditOutcome::Changed
    }

    fn replace_selected_with(
        &mut self,
        build: impl FnOnce(MathEditNode) -> MathEditNode,
    ) -> Option<NodePath> {
        let target_path = self.cursor.selected_path();
        self.node_at(&target_path)?;
        self.push_undo();
        if let Some(slot) = self.node_at_mut(&target_path) {
            let old = std::mem::replace(slot, MathEditNode::Placeholder);
            *slot = build(old);
        }
        Some(target_path)
    }

    fn insert_integral(&mut self) -> MathEditOutcome {
        let Some(target) = self.replace_selected_with(|old| {
            let body = if matches!(old, MathEditNode::Placeholder) {
                MathEditNode::Placeholder
            } else {
                old
            };
            MathEditNode::Integral {
                var: Box::new(MathEditNode::Placeholder),
                lower: Box::new(MathEditNode::Placeholder),
                upper: Box::new(MathEditNode::Placeholder),
                body: Box::new(body),
            }
        }) else {
            return MathEditOutcome::NoOp;
        };
        self.cursor = EditCursor::new(target.with(PathStep::IntegralLower), 0);
        MathEditOutcome::Changed
    }

    fn insert_derivative(&mut self, partial: bool) -> MathEditOutcome {
        let Some(target) = self.replace_selected_with(|old| {
            let body = if matches!(old, MathEditNode::Placeholder) {
                MathEditNode::Placeholder
            } else {
                old
            };
            MathEditNode::Derivative {
                partial,
                var: Box::new(MathEditNode::Placeholder),
                order: None,
                body: Box::new(body),
            }
        }) else {
            return MathEditOutcome::NoOp;
        };
        self.cursor = EditCursor::new(target.with(PathStep::DerivativeVar), 0);
        MathEditOutcome::Changed
    }

    fn insert_big_operator(&mut self, kind: BigOpKind) -> MathEditOutcome {
        let Some(target) = self.replace_selected_with(|old| {
            let body = if matches!(old, MathEditNode::Placeholder) {
                MathEditNode::Placeholder
            } else {
                old
            };
            MathEditNode::BigOperator {
                kind,
                var: Box::new(MathEditNode::Placeholder),
                lower: Box::new(MathEditNode::Placeholder),
                upper: Some(Box::new(MathEditNode::Placeholder)),
                body: Box::new(body),
            }
        }) else {
            return MathEditOutcome::NoOp;
        };
        self.cursor = EditCursor::new(target.with(PathStep::BigOpVar), 0);
        MathEditOutcome::Changed
    }

    fn insert_limit(&mut self) -> MathEditOutcome {
        let Some(target) = self.replace_selected_with(|old| {
            let body = if matches!(old, MathEditNode::Placeholder) {
                MathEditNode::Placeholder
            } else {
                old
            };
            MathEditNode::Limit {
                var: Box::new(MathEditNode::Placeholder),
                target: Box::new(MathEditNode::Placeholder),
                direction: LimitDirection::TwoSided,
                body: Box::new(body),
            }
        }) else {
            return MathEditOutcome::NoOp;
        };
        self.cursor = EditCursor::new(target.with(PathStep::LimitVar), 0);
        MathEditOutcome::Changed
    }

    fn insert_gradient(&mut self) -> MathEditOutcome {
        let Some(target) = self.replace_selected_with(|old| {
            let body = if matches!(old, MathEditNode::Placeholder) {
                MathEditNode::Placeholder
            } else {
                old
            };
            MathEditNode::Gradient {
                vars: vec![MathEditNode::Placeholder],
                body: Box::new(body),
            }
        }) else {
            return MathEditOutcome::NoOp;
        };
        self.cursor = EditCursor::new(target.with(PathStep::GradientVar(0)), 0);
        MathEditOutcome::Changed
    }

    fn insert_postfix(&mut self, op: PostfixKind) -> MathEditOutcome {
        let mut target_cursor = self.cursor.selected_path();
        if !self.cursor.has_selection()
            && matches!(
                op,
                PostfixKind::Transpose
                    | PostfixKind::Inverse
                    | PostfixKind::Determinant
                    | PostfixKind::Vectorize
                    | PostfixKind::VectorSum
            )
            && let Some((matrix_path, _, _)) = self.find_enclosing_matrix()
        {
            target_cursor = matrix_path;
        }
        if self.node_at(&target_cursor).is_none() {
            return MathEditOutcome::NoOp;
        }
        self.push_undo();
        if let Some(slot) = self.node_at_mut(&target_cursor) {
            let old = std::mem::replace(slot, MathEditNode::Placeholder);
            *slot = MathEditNode::Postfix {
                op,
                operand: Box::new(old),
            };
        }
        let target = target_cursor;
        let operand_path = target.with(PathStep::PostfixOperand);
        if let Some(leaf) = self.last_leaf_under(&operand_path) {
            let caret = self.node_at(&leaf).map_or(0, MathEditNode::leaf_char_len);
            self.cursor = EditCursor::new(leaf, caret);
        } else {
            self.cursor = EditCursor::new(operand_path, 0);
        }
        MathEditOutcome::Changed
    }

    fn insert_infix(&mut self, op: InfixKind) -> MathEditOutcome {
        let mut target_cursor = self.cursor.selected_path();
        if !self.cursor.has_selection()
            && matches!(op, InfixKind::MatrixRow | InfixKind::MatrixColumn)
            && let Some((matrix_path, _, _)) = self.find_enclosing_matrix()
        {
            target_cursor = matrix_path;
        }
        if self.node_at(&target_cursor).is_none() {
            return MathEditOutcome::NoOp;
        }
        self.push_undo();
        if let Some(slot) = self.node_at_mut(&target_cursor) {
            let old = std::mem::replace(slot, MathEditNode::Placeholder);
            *slot = MathEditNode::Infix {
                op,
                lhs: Box::new(old),
                rhs: Box::new(MathEditNode::Placeholder),
            };
        }
        self.cursor = EditCursor::new(target_cursor.with(PathStep::InfixRhs), 0);
        MathEditOutcome::Changed
    }

    fn insert_global_define(&mut self) -> MathEditOutcome {
        match &self.stmt {
            MathEditStmt::Bare(node) | MathEditStmt::Evaluate { expr: node, .. } => {
                let lhs = node.clone();
                self.push_undo();
                self.stmt = MathEditStmt::GlobalDefine {
                    lhs,
                    rhs: MathEditNode::Placeholder,
                };
                self.cursor = EditCursor::new(NodePath::single(PathStep::StmtGlobalRhs), 0);
                MathEditOutcome::Changed
            }
            MathEditStmt::Define { lhs, rhs } => {
                let lhs = lhs.clone();
                let rhs = rhs.clone();
                self.push_undo();
                self.stmt = MathEditStmt::GlobalDefine { lhs, rhs };
                if let Some(first) = self.cursor.path.0.first_mut() {
                    match first {
                        PathStep::StmtDefineLhs => *first = PathStep::StmtGlobalLhs,
                        PathStep::StmtDefineRhs => *first = PathStep::StmtGlobalRhs,
                        _ => {}
                    }
                }
                MathEditOutcome::Changed
            }
            MathEditStmt::SymbolicChain { base, .. }
            | MathEditStmt::ShownDefinition { base, .. }
                if matches!(**base, MathEditStmt::Define { .. }) =>
            {
                self.edit_chain_base(Self::insert_global_define)
            }
            _ => MathEditOutcome::NoOp,
        }
    }

    fn toggle_equation_break(&mut self) -> MathEditOutcome {
        let mut target = self.cursor.selected_path();
        loop {
            if matches!(self.node_at(&target), Some(MathEditNode::Binary { .. })) {
                break;
            }
            let Some(parent) = target.parent() else {
                return MathEditOutcome::NoOp;
            };
            target = parent;
        }
        self.push_undo();
        if let Some(MathEditNode::Binary { line_break, .. }) = self.node_at_mut(&target) {
            *line_break = !*line_break;
            MathEditOutcome::Changed
        } else {
            MathEditOutcome::NoOp
        }
    }

    /// Append `→` at the right end of the statement and focus its keyword slot.
    /// The numeric evaluation of `expr =` stays behind it.
    fn insert_symbolic_eval(&mut self) -> MathEditOutcome {
        let blank = SymbolicKeywordEdit {
            name: MathEditNode::Placeholder,
            args: Vec::new(),
        };
        if self.stmt.is_symbolic() {
            if self.stmt.symbolic_keywords().is_some_and(<[_]>::is_empty) {
                self.push_undo();
                if let Some(keywords) = self.stmt.symbolic_keywords_mut() {
                    keywords.push(blank);
                }
            }
            let last = self
                .stmt
                .symbolic_keywords()
                .map_or(0, |keywords| keywords.len().saturating_sub(1));
            self.place_caret(
                &NodePath::single(PathStep::StmtSymbolicKeyword(last)),
                CaretAt::End,
            );
            return MathEditOutcome::Changed;
        }
        self.push_undo();
        let keywords = vec![blank];
        let stmt = std::mem::replace(
            &mut self.stmt,
            MathEditStmt::Bare(MathEditNode::Placeholder),
        );
        self.stmt = match stmt {
            MathEditStmt::Bare(expr) => MathEditStmt::SymbolicEval {
                expr,
                keywords,
                hide_lhs: false,
                hide_keywords: false,
            },
            stmt => {
                let (base, numeric, unit_slot) = match stmt {
                    MathEditStmt::Evaluate { expr, unit_slot } => {
                        (MathEditStmt::Bare(expr), true, unit_slot)
                    }
                    MathEditStmt::ShownDefinition { base, unit_slot } => (*base, true, unit_slot),
                    definition => (definition, false, None),
                };
                MathEditStmt::SymbolicChain {
                    base: Box::new(base),
                    keywords,
                    hide_lhs: false,
                    hide_keywords: false,
                    numeric,
                    unit_slot,
                }
            }
        };
        self.cursor = EditCursor::new(NodePath::single(PathStep::StmtSymbolicKeyword(0)), 0);
        MathEditOutcome::Changed
    }

    /// Append `=` behind the symbolic evaluation and focus its unit slot.
    fn append_numeric_eval(&mut self) -> MathEditOutcome {
        if self.stmt.slot(&PathStep::StmtEvalUnit).is_none() {
            self.push_undo();
            let stmt = std::mem::replace(
                &mut self.stmt,
                MathEditStmt::Bare(MathEditNode::Placeholder),
            );
            let unit_slot = Some(MathEditNode::Placeholder);
            self.stmt = match stmt {
                MathEditStmt::SymbolicEval {
                    expr,
                    keywords,
                    hide_lhs,
                    hide_keywords,
                } => MathEditStmt::SymbolicChain {
                    base: Box::new(MathEditStmt::Bare(expr)),
                    keywords,
                    hide_lhs,
                    hide_keywords,
                    numeric: true,
                    unit_slot,
                },
                MathEditStmt::SymbolicChain {
                    base,
                    keywords,
                    hide_lhs,
                    hide_keywords,
                    ..
                } => MathEditStmt::SymbolicChain {
                    base,
                    keywords,
                    hide_lhs,
                    hide_keywords,
                    numeric: true,
                    unit_slot,
                },
                other => other,
            };
        }
        self.place_caret(&NodePath::single(PathStep::StmtEvalUnit), CaretAt::End);
        MathEditOutcome::Changed
    }

    /// Apply `edit` to the statement left of a chained arrow, keeping the arrow
    /// and everything behind it.
    fn edit_chain_base(
        &mut self,
        edit: impl FnOnce(&mut Self) -> MathEditOutcome,
    ) -> MathEditOutcome {
        let (MathEditStmt::SymbolicChain { base, .. } | MathEditStmt::ShownDefinition { base, .. }) =
            &self.stmt
        else {
            return edit(self);
        };
        let base = (**base).clone();
        let whole = std::mem::replace(&mut self.stmt, base);
        let undo_steps = self.undo_stack.len();
        let outcome = edit(self);
        // Undo must bring back the arrow too.
        for snapshot in self.undo_stack.iter_mut().skip(undo_steps) {
            snapshot.stmt = whole.clone();
        }
        let edited = std::mem::replace(&mut self.stmt, whole);
        match (&mut self.stmt, edited) {
            (MathEditStmt::SymbolicChain { base, .. }, edited) => **base = edited,
            // Without its `:=` a definition is a plain evaluation.
            (MathEditStmt::ShownDefinition { unit_slot, .. }, MathEditStmt::Bare(expr)) => {
                let unit_slot = unit_slot.take();
                self.stmt = MathEditStmt::Evaluate { expr, unit_slot };
                if let Some(first) = self.cursor.path.0.first_mut() {
                    *first = PathStep::StmtEvalExpr;
                }
            }
            (MathEditStmt::ShownDefinition { base, .. }, edited) => **base = edited,
            _ => {}
        }
        outcome
    }

    /// Prime the function name at the cursor: `f` becomes `f′`, `f(x)` becomes
    /// `f′(x)` and `f′(x)` becomes `f″(x)`.
    fn insert_prime(&mut self) -> MathEditOutcome {
        let is_name = |node: &MathEditNode| {
            matches!(node, MathEditNode::Token(name)
                if is_valid_identifier(name.trim()) && !is_reserved_name(name.trim()))
        };
        // From an argument that is not a name, the call itself is meant.
        let mut target = Some(self.cursor.selected_path());
        while let Some(path) = &target {
            match self.node_at(path) {
                Some(MathEditNode::Call { .. }) => break,
                Some(node) if is_name(node) => break,
                Some(_) if !self.cursor.has_selection() && !self.cursor.after_structure => {
                    target = path.parent();
                }
                _ => return MathEditOutcome::NoOp,
            }
        }
        let Some(path) = target else {
            return MathEditOutcome::NoOp;
        };
        self.push_undo();
        let mut caret = None;
        match self.node_at_mut(&path) {
            Some(MathEditNode::Token(name)) => {
                *name = primed(name.trim_end());
                caret = Some(name_len(name));
            }
            Some(MathEditNode::Call { name, .. }) => *name = primed(name),
            _ => {}
        }
        if let Some(caret) = caret {
            self.cursor = EditCursor::new(path, caret);
        }
        MathEditOutcome::Changed
    }

    fn add_symbolic_keyword(&mut self, name: &'static str) -> MathEditOutcome {
        if !self.stmt.is_symbolic() {
            return MathEditOutcome::NoOp;
        }
        if is_symbolic_modifier(name)
            && let Some(outcome) = self.add_symbolic_modifier(name)
        {
            return outcome;
        }
        self.push_undo();
        let cursor = self.cursor.path.clone();
        let mut target_path = None;
        if let Some(keywords) = self.stmt.symbolic_keywords_mut() {
            if let Some(PathStep::StmtSymbolicKeyword(index)) = cursor.0.first()
                && let Some(keyword) = keywords.get_mut(*index)
            {
                let replaces_active = match &keyword.name {
                    MathEditNode::Placeholder => true,
                    MathEditNode::Token(prefix) => {
                        !prefix.is_empty() && name.starts_with(prefix.as_str())
                    }
                    _ => false,
                };
                if replaces_active {
                    keyword.name = MathEditNode::Token(name.to_string());
                    target_path = Some(NodePath::single(PathStep::StmtSymbolicKeyword(*index)));
                }
            }
            if target_path.is_none() {
                keywords.retain(|keyword| !matches!(keyword.name, MathEditNode::Placeholder));
                let index = keywords.len();
                keywords.push(SymbolicKeywordEdit {
                    name: MathEditNode::Token(name.to_string()),
                    args: Vec::new(),
                });
                target_path = Some(NodePath::single(PathStep::StmtSymbolicKeyword(index)));
            }
        }
        if let Some(path) = target_path {
            let caret = name.chars().count();
            self.cursor = EditCursor::new(path, caret);
        }
        self.symbolic_keyword_menu_open = true;
        MathEditOutcome::Changed
    }

    /// Write a modifier behind the keyword at the caret, or behind the last
    /// one: `fourier, nfact = ▯`. Inside an empty box it fills that box, as in
    /// `assume, x = integer`. Returns `None` if it has to stand alone.
    fn add_symbolic_modifier(&mut self, name: &'static str) -> Option<MathEditOutcome> {
        let first = self.cursor.path.0.first();
        // Completing a word that is being typed is not an insertion.
        if self
            .symbolic_keyword_prefix()
            .is_some_and(|prefix| !prefix.is_empty() && prefix != name && name.starts_with(prefix))
        {
            return None;
        }
        let keywords = self.stmt.symbolic_keywords()?;
        let named = |index: usize| {
            keywords.get(index).is_some_and(
                |keyword| matches!(&keyword.name, MathEditNode::Token(name) if !name.is_empty()),
            )
        };
        let (keyword, argument) = match first {
            Some(PathStep::StmtSymbolicKeyword(index)) if named(*index) => (*index, None),
            Some(PathStep::StmtSymbolicKeywordArg(index, argument)) if named(*index) => {
                (*index, Some(*argument))
            }
            _ => ((0..keywords.len()).rev().find(|index| named(*index))?, None),
        };
        let owner = match &keywords[keyword].name {
            MathEditNode::Token(owner) => owner.clone(),
            _ => return None,
        };
        let (value, blank) = symbolic_modifier_node(name);
        let in_box = argument.is_some()
            && !self.cursor.at_result
            && matches!(
                self.node_at(&self.cursor.path),
                Some(MathEditNode::Placeholder)
            );
        self.push_undo();
        if in_box {
            let path = self.cursor.path.clone();
            // `assume, ▯` needs a name in front of the set.
            if !(owner == "assume" && path.len() == 1) {
                *self.node_at_mut(&path)? = value;
                self.cursor = blank.map_or_else(
                    || EditCursor::new(path.clone(), name.chars().count()),
                    |step| EditCursor::new(path.with(step), 0),
                );
                return Some(MathEditOutcome::Changed);
            }
        }
        let (value, blank) = if owner == "assume" {
            (
                MathEditNode::Compare {
                    op: CompareOp::Eq,
                    lhs: Box::new(MathEditNode::Placeholder),
                    rhs: Box::new(value),
                },
                Some(PathStep::CompareLhs),
            )
        } else {
            (value, blank)
        };
        let keywords = self.stmt.symbolic_keywords_mut()?;
        let args = &mut keywords[keyword].args;
        let at = match argument {
            Some(at) if in_box => {
                args[at] = value;
                at
            }
            Some(at) => {
                let at = (at + 1).min(args.len());
                args.insert(at, value);
                at
            }
            None => {
                args.push(value);
                args.len() - 1
            }
        };
        keywords.retain(|keyword| !matches!(keyword.name, MathEditNode::Placeholder));
        let path = NodePath::single(PathStep::StmtSymbolicKeywordArg(keyword, at));
        self.cursor = blank.map_or_else(
            || EditCursor::new(path.clone(), name.chars().count()),
            |step| EditCursor::new(path.with(step), 0),
        );
        self.symbolic_keyword_menu_open = false;
        Some(MathEditOutcome::Changed)
    }

    /// Prefix currently being typed in the active symbolic keyword slot, if
    /// the cursor sits on the keyword stack (empty for a placeholder slot).
    pub fn symbolic_keyword_prefix(&self) -> Option<&str> {
        if self.cursor.selection_depth > 0 || self.cursor.at_result {
            return None;
        }
        let PathStep::StmtSymbolicKeyword(index) = self.cursor.path.0.first()? else {
            return None;
        };
        match &self.stmt.symbolic_keywords()?.get(*index)?.name {
            MathEditNode::Token(text) => Some(text.as_str()),
            MathEditNode::Placeholder => Some(""),
            _ => None,
        }
    }

    /// True when the caret sits on a symbolic keyword row or one of its
    /// arguments.
    pub fn cursor_in_symbolic_keywords(&self) -> bool {
        !self.cursor.at_result
            && matches!(
                self.cursor.path.0.first(),
                Some(PathStep::StmtSymbolicKeyword(_) | PathStep::StmtSymbolicKeywordArg(..))
            )
    }

    /// Insert an empty keyword row below the current symbolic keyword
    /// (`Shift+Enter`) and move the caret into it.
    fn symbolic_add_keyword_row(&mut self) -> MathEditOutcome {
        let index = match self.cursor.path.0.first() {
            Some(PathStep::StmtSymbolicKeyword(index))
            | Some(PathStep::StmtSymbolicKeywordArg(index, _)) => *index,
            _ => return MathEditOutcome::NoOp,
        };
        let Some(keywords) = self.stmt.symbolic_keywords() else {
            return MathEditOutcome::NoOp;
        };
        if index >= keywords.len() {
            return MathEditOutcome::NoOp;
        }
        self.push_undo();
        if let Some(keywords) = self.stmt.symbolic_keywords_mut() {
            keywords.insert(
                index + 1,
                SymbolicKeywordEdit {
                    name: MathEditNode::Placeholder,
                    args: Vec::new(),
                },
            );
        }
        self.cursor = EditCursor::new(
            NodePath::single(PathStep::StmtSymbolicKeyword(index + 1)),
            0,
        );
        MathEditOutcome::Changed
    }

    fn remove_symbolic_keyword(&mut self) -> MathEditOutcome {
        if self.stmt.symbolic_keywords().is_none_or(<[_]>::is_empty) {
            return MathEditOutcome::NoOp;
        }
        self.push_undo();
        let Some(keywords) = self.stmt.symbolic_keywords_mut() else {
            return MathEditOutcome::NoOp;
        };
        let remove_index = self
            .cursor
            .path
            .0
            .iter()
            .find_map(|step| match step {
                PathStep::StmtSymbolicKeyword(index) => Some(*index),
                _ => None,
            })
            .unwrap_or(keywords.len() - 1)
            .min(keywords.len() - 1);
        keywords.remove(remove_index);
        if keywords.is_empty() {
            self.focus_symbolic_keyword_end(None);
        } else {
            let index = remove_index.min(keywords.len() - 1);
            let caret = keywords
                .get(index)
                .map_or(0, |keyword| keyword.name.leaf_char_len());
            self.cursor = EditCursor::new(
                NodePath::single(PathStep::StmtSymbolicKeyword(index)),
                caret,
            );
        }
        MathEditOutcome::Changed
    }

    fn toggle_symbolic_flag(&mut self, lhs: bool) -> MathEditOutcome {
        if !self.stmt.is_symbolic() {
            return MathEditOutcome::NoOp;
        }
        self.push_undo();
        let Some((hide_lhs, hide_keywords)) = self.stmt.hidden_symbolic_parts_mut() else {
            return MathEditOutcome::NoOp;
        };
        if lhs {
            *hide_lhs = !*hide_lhs;
        } else {
            *hide_keywords = !*hide_keywords;
        }
        MathEditOutcome::Changed
    }

    fn insert_matrix(&mut self, rows: usize, cols: usize) -> MathEditOutcome {
        let rows = rows.max(1);
        let cols = cols.max(1);
        let target_path = self.cursor.selected_path();
        if self.node_at(&target_path).is_none() {
            return MathEditOutcome::NoOp;
        }
        self.push_undo();
        if let Some(slot) = self.node_at_mut(&target_path) {
            let old = std::mem::replace(slot, MathEditNode::Placeholder);
            let mut cells = vec![MathEditNode::Placeholder; rows * cols];
            if !matches!(old, MathEditNode::Placeholder) {
                cells[0] = old;
            }
            *slot = MathEditNode::Matrix { rows, cols, cells };
        }
        let first_cell = target_path.with(PathStep::MatrixCell { row: 0, col: 0 });
        let caret = self
            .node_at(&first_cell)
            .map_or(0, MathEditNode::leaf_char_len);
        let leaf = self.first_leaf_under(&first_cell).unwrap_or(first_cell);
        self.cursor = EditCursor::new(leaf, caret);
        MathEditOutcome::Changed
    }

    fn find_enclosing_matrix(&self) -> Option<(NodePath, usize, usize)> {
        for depth in (1..self.cursor.path.len()).rev() {
            if let PathStep::MatrixCell { row, col } = &self.cursor.path.0[depth] {
                let matrix_path = NodePath(self.cursor.path.0[..depth].to_vec());
                return Some((matrix_path, *row, *col));
            }
        }
        None
    }

    fn cursor_to_matrix_cell(&mut self, matrix_path: &NodePath, row: usize, col: usize) {
        let cell_path = matrix_path.with(PathStep::MatrixCell { row, col });
        if let Some(leaf) = self.first_leaf_under(&cell_path) {
            let caret = self.node_at(&leaf).map_or(0, MathEditNode::leaf_char_len);
            self.cursor = EditCursor::new(leaf, caret);
        } else {
            self.cursor = EditCursor::new(cell_path, 0);
        }
    }

    fn matrix_insert_row_at(&mut self, insert_row: usize) -> MathEditOutcome {
        let Some((matrix_path, row, col)) = self.find_enclosing_matrix() else {
            return MathEditOutcome::NoOp;
        };
        self.push_undo();
        let target_row = {
            let Some(MathEditNode::Matrix { rows, cols, cells }) = self.node_at_mut(&matrix_path)
            else {
                return MathEditOutcome::NoOp;
            };
            let insert_row = insert_row.min(*rows);
            let insert_idx = insert_row * *cols;
            let new_row = vec![MathEditNode::Placeholder; *cols];
            cells.splice(insert_idx..insert_idx, new_row);
            *rows += 1;
            insert_row
        };
        let col = col.min(match self.node_at(&matrix_path) {
            Some(MathEditNode::Matrix { cols, .. }) => cols.saturating_sub(1),
            _ => col,
        });
        let _ = row;
        self.cursor_to_matrix_cell(&matrix_path, target_row, col);
        MathEditOutcome::Changed
    }

    fn matrix_insert_row_above(&mut self) -> MathEditOutcome {
        let Some((_, row, _)) = self.find_enclosing_matrix() else {
            return MathEditOutcome::NoOp;
        };
        self.matrix_insert_row_at(row)
    }

    fn matrix_insert_row_below(&mut self) -> MathEditOutcome {
        let Some((_, row, _)) = self.find_enclosing_matrix() else {
            return MathEditOutcome::NoOp;
        };
        self.matrix_insert_row_at(row + 1)
    }

    fn matrix_insert_col_at(&mut self, insert_col: usize) -> MathEditOutcome {
        let Some((matrix_path, row, col)) = self.find_enclosing_matrix() else {
            return MathEditOutcome::NoOp;
        };
        self.push_undo();
        let target_col = {
            let Some(MathEditNode::Matrix { rows, cols, cells }) = self.node_at_mut(&matrix_path)
            else {
                return MathEditOutcome::NoOp;
            };
            let insert_col = insert_col.min(*cols);
            let new_cols = *cols + 1;
            let mut new_cells = Vec::with_capacity(*rows * new_cols);
            for r in 0..*rows {
                for c in 0..*cols {
                    new_cells.push(std::mem::replace(
                        &mut cells[r * *cols + c],
                        MathEditNode::Placeholder,
                    ));
                    if c == insert_col {
                        new_cells.push(MathEditNode::Placeholder);
                    }
                }
                if insert_col == *cols {
                    new_cells.push(MathEditNode::Placeholder);
                }
            }
            *cols = new_cols;
            *cells = new_cells;
            insert_col
        };
        let row = row.min(match self.node_at(&matrix_path) {
            Some(MathEditNode::Matrix { rows, .. }) => rows.saturating_sub(1),
            _ => row,
        });
        let _ = col;
        self.cursor_to_matrix_cell(&matrix_path, row, target_col);
        MathEditOutcome::Changed
    }

    fn matrix_insert_col_left(&mut self) -> MathEditOutcome {
        let Some((_, _, col)) = self.find_enclosing_matrix() else {
            return MathEditOutcome::NoOp;
        };
        self.matrix_insert_col_at(col)
    }

    fn matrix_insert_col_right(&mut self) -> MathEditOutcome {
        let Some((_, _, col)) = self.find_enclosing_matrix() else {
            return MathEditOutcome::NoOp;
        };
        self.matrix_insert_col_at(col + 1)
    }

    fn matrix_delete_row(&mut self) -> MathEditOutcome {
        let Some((matrix_path, row, col)) = self.find_enclosing_matrix() else {
            return MathEditOutcome::NoOp;
        };
        if matches!(
            self.node_at(&matrix_path),
            Some(MathEditNode::Matrix { rows, .. })
                if *rows <= 1
        ) {
            return MathEditOutcome::NoOp;
        }
        self.push_undo();
        let (new_rows, new_cols) = {
            let Some(MathEditNode::Matrix { rows, cols, cells }) = self.node_at_mut(&matrix_path)
            else {
                return MathEditOutcome::NoOp;
            };
            let row = row.min(*rows - 1);
            let start = row * *cols;
            cells.drain(start..start + *cols);
            *rows -= 1;
            (*rows, *cols)
        };
        let target_row = row.min(new_rows.saturating_sub(1));
        let target_col = col.min(new_cols.saturating_sub(1));
        self.cursor_to_matrix_cell(&matrix_path, target_row, target_col);
        MathEditOutcome::Changed
    }

    fn matrix_delete_col(&mut self) -> MathEditOutcome {
        let Some((matrix_path, row, col)) = self.find_enclosing_matrix() else {
            return MathEditOutcome::NoOp;
        };
        if matches!(
            self.node_at(&matrix_path),
            Some(MathEditNode::Matrix { cols, .. })
                if *cols <= 1
        ) {
            return MathEditOutcome::NoOp;
        }
        self.push_undo();
        let (new_rows, new_cols, target_col) = {
            let Some(MathEditNode::Matrix { rows, cols, cells }) = self.node_at_mut(&matrix_path)
            else {
                return MathEditOutcome::NoOp;
            };
            let target_col = col.min(*cols - 1);
            let mut new_cells = Vec::with_capacity(*rows * (*cols - 1));
            for r in 0..*rows {
                for c in 0..*cols {
                    if c != target_col {
                        new_cells.push(std::mem::replace(
                            &mut cells[r * *cols + c],
                            MathEditNode::Placeholder,
                        ));
                    }
                }
            }
            *cols -= 1;
            *cells = new_cells;
            (*rows, *cols, target_col)
        };
        let target_row = row.min(new_rows.saturating_sub(1));
        let target_col = target_col.min(new_cols.saturating_sub(1));
        self.cursor_to_matrix_cell(&matrix_path, target_row, target_col);
        MathEditOutcome::Changed
    }

    fn cursor_program_info(&self) -> Option<(NodePath, ProgramPath)> {
        let (position, step) = self
            .cursor
            .path
            .0
            .iter()
            .enumerate()
            .find(|(_, step)| matches!(step, PathStep::Program(_)))?;
        let PathStep::Program(program_path) = step else {
            return None;
        };
        Some((
            NodePath(self.cursor.path.0[..position].to_vec()),
            program_path.clone(),
        ))
    }

    /// True when the cursor is positioned inside a program block.
    pub fn cursor_in_program(&self) -> bool {
        self.cursor_program_info().is_some()
    }

    fn insert_program(&mut self) -> MathEditOutcome {
        let Some(target) = self.replace_selected_with(|old| {
            let first = if matches!(old, MathEditNode::Placeholder) {
                MathEditNode::Placeholder
            } else {
                old
            };
            MathEditNode::Program(vec![ProgramStepEdit::Expr(first)])
        }) else {
            return MathEditOutcome::NoOp;
        };
        let program_path = ProgramPath::new().with(ProgramSegment::Step(0));
        self.cursor = EditCursor::new(target.with(PathStep::Program(program_path)), 0);
        MathEditOutcome::Changed
    }

    fn program_add_step(&mut self) -> MathEditOutcome {
        let Some((program_node_path, program_path)) = self.cursor_program_info() else {
            return MathEditOutcome::NoOp;
        };
        let Some(program_position) = self
            .cursor
            .path
            .0
            .iter()
            .position(|step| matches!(step, PathStep::Program(_)))
        else {
            return MathEditOutcome::NoOp;
        };
        let base_steps = self.cursor.path.0[..program_position].to_vec();
        self.push_undo();
        let new_program_path = {
            let Some(MathEditNode::Program(steps)) = self.node_at_mut(&program_node_path) else {
                return MathEditOutcome::NoOp;
            };
            let Some((block, index)) = program_block_mut(steps, &program_path.0) else {
                return MathEditOutcome::NoOp;
            };
            let new_index = index + 1;
            block.insert(new_index, ProgramStepEdit::Expr(MathEditNode::Placeholder));
            program_parent_block_path(&program_path).with(ProgramSegment::Step(new_index))
        };
        let mut steps = base_steps;
        steps.push(PathStep::Program(new_program_path));
        self.cursor = EditCursor::new(NodePath(steps), 0);
        MathEditOutcome::Changed
    }

    fn program_current_path_in_nested_block(&self) -> bool {
        let Some((_, program_path)) = self.cursor_program_info() else {
            return false;
        };
        program_step_path(&program_path).0.len() > 1
    }

    fn program_current_step_is_empty_placeholder(&self) -> bool {
        let Some((program_node_path, program_path)) = self.cursor_program_info() else {
            return false;
        };
        let step_path = program_step_path(&program_path);
        let Some(MathEditNode::Program(steps)) = self.node_at(&program_node_path) else {
            return false;
        };
        matches!(
            program_step_at(steps, &step_path),
            Some(ProgramStepEdit::Expr(MathEditNode::Placeholder))
        )
    }

    fn program_commit(&mut self) -> MathEditOutcome {
        if self.cursor.selection_depth > 0 {
            if self.program_current_path_in_nested_block() {
                return self.program_exit_body(false);
            }
            return self.program_add_step();
        }
        if self.program_current_step_is_empty_placeholder() {
            if self.program_current_path_in_nested_block() {
                // Enter on an empty inner line removes it and exits the body.
                return self.program_exit_body(true);
            }
            return MathEditOutcome::NoOp;
        }
        self.program_add_step()
    }

    fn program_exit_body(&mut self, remove_extra_empty: bool) -> MathEditOutcome {
        let Some((program_node_path, program_path)) = self.cursor_program_info() else {
            return MathEditOutcome::NoOp;
        };
        let Some(program_position) = self
            .cursor
            .path
            .0
            .iter()
            .position(|step| matches!(step, PathStep::Program(_)))
        else {
            return MathEditOutcome::NoOp;
        };
        let base_steps = self.cursor.path.0[..program_position].to_vec();
        let step_path = program_step_path(&program_path);
        let Some((parent_block_prefix, owner_index)) = program_enclosing_owner(&step_path) else {
            return self.program_add_step();
        };
        self.push_undo();
        let owner_step_path = parent_block_prefix.with(ProgramSegment::Step(owner_index));
        let Some(new_program_path) = (|| {
            let Some(MathEditNode::Program(steps)) = self.node_at_mut(&program_node_path) else {
                return None;
            };
            if remove_extra_empty
                && let Some((current_block, current_index)) = program_block_mut(steps, &step_path.0)
                && current_block.len() > 1
                && matches!(
                    current_block.get(current_index),
                    Some(ProgramStepEdit::Expr(MathEditNode::Placeholder))
                )
            {
                current_block.remove(current_index);
            }
            let (parent_block, owner) = program_block_mut(steps, &owner_step_path.0)?;
            let new_index = owner.saturating_add(1);
            parent_block.insert(new_index, ProgramStepEdit::Expr(MathEditNode::Placeholder));
            Some(parent_block_prefix.with(ProgramSegment::Step(new_index)))
        })() else {
            self.undo_stack.pop();
            return MathEditOutcome::NoOp;
        };
        let node_path = program_path_to_node(&base_steps, program_position, &new_program_path);
        self.cursor = EditCursor::new(node_path, 0);
        MathEditOutcome::Changed
    }

    /// Put the caret in the first or last leaf below the program path `target`.
    fn focus_program_target(
        &mut self,
        program_node_path: &NodePath,
        target: &ProgramPath,
        prefer_last: bool,
    ) {
        let position = program_node_path.len();
        let mut leaves = self
            .leaves_under(program_node_path)
            .into_iter()
            .filter(|leaf| {
                matches!(
                    leaf.0.get(position),
                    Some(PathStep::Program(path)) if path.0.starts_with(&target.0)
                )
            });
        let leaf = if prefer_last {
            leaves.next_back()
        } else {
            leaves.next()
        };
        // `break` and `continue` have no leaf; the caret rests on the line.
        let leaf =
            leaf.unwrap_or_else(|| program_node_path.with(PathStep::Program(target.clone())));
        let caret = if prefer_last {
            self.node_at(&leaf).map_or(0, MathEditNode::leaf_char_len)
        } else {
            0
        };
        self.cursor = EditCursor::new(leaf, caret);
    }

    /// Delete the empty program line at `program_path`.
    fn program_delete_empty_line(
        &mut self,
        program_node_path: NodePath,
        program_path: &ProgramPath,
        forward: bool,
    ) -> MathEditOutcome {
        let step_path = program_step_path(program_path);
        self.push_undo();
        let outcome = match self.node_at_mut(&program_node_path) {
            Some(MathEditNode::Program(steps)) => program_delete_empty_step(steps, &step_path),
            _ => ProgramDeleteOutcome::NoOp,
        };
        match outcome {
            ProgramDeleteOutcome::NoOp => {
                self.undo_stack.pop();
                return MathEditOutcome::NoOp;
            }
            ProgramDeleteOutcome::MoveTo { target } => {
                self.undo_stack.pop();
                self.focus_program_target(&program_node_path, &target, !forward);
            }
            ProgramDeleteOutcome::UnwrapRoot => {
                if let Some(slot) = self.node_at_mut(&program_node_path) {
                    *slot = MathEditNode::Placeholder;
                }
                self.cursor = EditCursor::new(program_node_path, 0);
            }
            ProgramDeleteOutcome::Removed {
                target,
                prefer_last,
            } => self.focus_program_target(&program_node_path, &target, prefer_last),
        }
        MathEditOutcome::Changed
    }

    /// Replace the program step at `step_path` with `lines`, without an undo
    /// step of its own.
    fn program_replace_step(
        &mut self,
        program_node_path: &NodePath,
        step_path: &ProgramPath,
        replace: impl FnOnce(ProgramStepEdit) -> Vec<ProgramStepEdit>,
    ) {
        if let Some(MathEditNode::Program(steps)) = self.node_at_mut(program_node_path)
            && let Some((block, index)) = program_block_mut(steps, &step_path.0)
        {
            let step = std::mem::replace(&mut block[index], ProgramStepEdit::Break);
            block.splice(index..=index, replace(step));
        }
    }

    fn program_move_line(&mut self, up: bool) -> MathEditOutcome {
        if !self.cursor_in_program() {
            return MathEditOutcome::NoOp;
        }
        let Some((program_node_path, _)) = self.cursor_program_info() else {
            return MathEditOutcome::NoOp;
        };
        let Some(MathEditNode::Program(steps)) = self.node_at(&program_node_path).cloned() else {
            return MathEditOutcome::NoOp;
        };
        let mut lines = Vec::new();
        collect_program_visual_lines(&steps, &ProgramPath::new(), &program_node_path, &mut lines);
        let current_path = self.cursor.path.clone();
        let current_leaf = if self.cursor.after_structure {
            self.last_leaf_under(&current_path)
        } else {
            Some(current_path.clone())
        };
        let Some(current_leaf) = current_leaf else {
            return MathEditOutcome::NoOp;
        };
        let Some(current_line) = lines.iter().position(|line| {
            line.iter().any(|leaf| {
                leaf == &current_path
                    || (self.cursor.after_structure && leaf.0.starts_with(&current_path.0))
            })
        }) else {
            return MathEditOutcome::NoOp;
        };
        let source_index = lines[current_line]
            .iter()
            .position(|leaf| leaf == &current_leaf)
            .unwrap_or(0);
        let target_line = if up {
            (0..current_line)
                .rev()
                .find(|index| !lines[*index].is_empty())
        } else {
            (current_line + 1..lines.len()).find(|index| !lines[*index].is_empty())
        };
        if let Some(target_index) = target_line {
            let target_leaves = &lines[target_index];
            let leaf = target_leaves[source_index.min(target_leaves.len() - 1)].clone();
            let caret = self
                .cursor
                .caret
                .min(self.node_at(&leaf).map_or(0, MathEditNode::leaf_char_len));
            self.cursor = EditCursor::new(leaf, caret);
            return MathEditOutcome::Changed;
        }
        if !up && self.program_current_path_in_nested_block() {
            return self.program_exit_body(false);
        }
        MathEditOutcome::NoOp
    }

    fn cursor_for_program_step(
        &self,
        program_position: usize,
        base_steps: &[PathStep],
        step_program_path: &ProgramPath,
        kind: &ProgramStatementKind,
    ) -> Option<NodePath> {
        let field = match kind {
            ProgramStatementKind::LocalAssign => ProgramSegment::Target,
            ProgramStatementKind::If
            | ProgramStatementKind::While
            | ProgramStatementKind::ElseIf
            | ProgramStatementKind::AlsoIf => ProgramSegment::Condition,
            ProgramStatementKind::For => ProgramSegment::Var,
            ProgramStatementKind::Return
            | ProgramStatementKind::Break
            | ProgramStatementKind::Continue => {
                let path = program_path_to_node(base_steps, program_position, step_program_path);
                return self.node_at(&path).map(|_| path);
            }
            ProgramStatementKind::Try => ProgramSegment::Body,
            ProgramStatementKind::Else => ProgramSegment::Else,
        };
        if matches!(kind, ProgramStatementKind::Try) {
            let path = step_program_path
                .with(ProgramSegment::Body)
                .with(ProgramSegment::Step(0));
            return Some(program_path_to_node(base_steps, program_position, &path));
        }
        if matches!(kind, ProgramStatementKind::Else) {
            let path = step_program_path
                .with(ProgramSegment::Else)
                .with(ProgramSegment::Step(0));
            return Some(program_path_to_node(base_steps, program_position, &path));
        }
        let path = step_program_path.with(field);
        let path = program_path_to_node(base_steps, program_position, &path);
        self.node_at(&path).map(|_| path)
    }

    fn program_local_assign(&mut self) -> MathEditOutcome {
        let Some((program_node_path, program_path)) = self.cursor_program_info() else {
            let target = self.cursor.selected_path();
            let Some(_) = self.node_at(&target) else {
                return MathEditOutcome::NoOp;
            };
            self.push_undo();
            let old = self
                .node_at_mut(&target)
                .map(|slot| std::mem::replace(slot, MathEditNode::Placeholder))
                .unwrap_or(MathEditNode::Placeholder);
            let old_is_placeholder = matches!(old, MathEditNode::Placeholder);
            if let Some(slot) = self.node_at_mut(&target) {
                *slot = MathEditNode::Program(vec![ProgramStepEdit::LocalAssign {
                    target: if old_is_placeholder {
                        MathEditNode::Placeholder
                    } else {
                        old
                    },
                    expr: MathEditNode::Placeholder,
                }]);
            }
            let field = if old_is_placeholder {
                ProgramSegment::Target
            } else {
                ProgramSegment::Expr
            };
            self.cursor = EditCursor::new(
                target.with(PathStep::Program(
                    ProgramPath::new().with(ProgramSegment::Step(0)).with(field),
                )),
                0,
            );
            return MathEditOutcome::Changed;
        };
        let Some(program_position) = self
            .cursor
            .path
            .0
            .iter()
            .position(|step| matches!(step, PathStep::Program(_)))
        else {
            return MathEditOutcome::NoOp;
        };
        let base_steps = self.cursor.path.0[..program_position].to_vec();
        self.push_undo();
        let (step_program_path, field) = {
            let Some(MathEditNode::Program(steps)) = self.node_at_mut(&program_node_path) else {
                return MathEditOutcome::NoOp;
            };
            let Some((block, index)) = program_block_mut(steps, &program_path.0) else {
                return MathEditOutcome::NoOp;
            };
            let block_prefix = program_parent_block_path(&program_path);
            if let Some(ProgramStepEdit::Expr(existing)) = block.get_mut(index) {
                let old = std::mem::replace(existing, MathEditNode::Placeholder);
                let old_was_placeholder = matches!(old, MathEditNode::Placeholder);
                let target = if old_was_placeholder {
                    MathEditNode::Placeholder
                } else {
                    MathEditNode::Token(match old {
                        MathEditNode::Token(text) => text,
                        other => other.to_canonical_source(),
                    })
                };
                *block.get_mut(index).expect("checked") = ProgramStepEdit::LocalAssign {
                    target,
                    expr: MathEditNode::Placeholder,
                };
                (
                    block_prefix.with(ProgramSegment::Step(index)),
                    if old_was_placeholder {
                        ProgramSegment::Target
                    } else {
                        ProgramSegment::Expr
                    },
                )
            } else {
                let new_index = index + 1;
                block.insert(
                    new_index,
                    ProgramStepEdit::LocalAssign {
                        target: MathEditNode::Placeholder,
                        expr: MathEditNode::Placeholder,
                    },
                );
                (
                    block_prefix.with(ProgramSegment::Step(new_index)),
                    ProgramSegment::Target,
                )
            }
        };
        let path = program_path_to_node(
            &base_steps,
            program_position,
            &step_program_path.with(field),
        );
        self.cursor = EditCursor::new(path, 0);
        MathEditOutcome::Changed
    }

    fn nearest_if_program_path(
        &self,
        program_node_path: &NodePath,
        program_path: &ProgramPath,
    ) -> Option<ProgramPath> {
        let Some(MathEditNode::Program(steps)) = self.node_at(program_node_path) else {
            return None;
        };
        let mut prefix: Vec<ProgramSegment> = Vec::new();
        let mut nearest = None;
        for segment in &program_path.0 {
            if matches!(segment, ProgramSegment::Step(_)) {
                let mut candidate_segments = prefix.clone();
                candidate_segments.push(segment.clone());
                let candidate = ProgramPath(candidate_segments);
                if matches!(
                    program_step_at(steps, &candidate),
                    Some(ProgramStepEdit::If { .. })
                ) {
                    nearest = Some(candidate.with(ProgramSegment::Condition));
                }
            }
            prefix.push(segment.clone());
        }
        nearest
    }

    /// Convert the identifier at the cursor to a program operator (`Ctrl+J`),
    /// matching Mathcad Prime's `ConvertToOperator`.
    fn convert_to_operator(&mut self) -> MathEditOutcome {
        if self.cursor.at_result
            || self.cursor.after_structure
            || self.cursor_in_symbolic_keywords()
        {
            return MathEditOutcome::NoOp;
        }
        let path = if self.cursor.selection_depth > 0 {
            self.cursor.selected_path()
        } else {
            self.cursor.path.clone()
        };
        let Some(MathEditNode::Token(text)) = self.node_at(&path) else {
            return MathEditOutcome::NoOp;
        };
        let Some(kind) = program_operator_kind(text) else {
            return MathEditOutcome::NoOp;
        };
        if matches!(
            kind,
            ProgramStatementKind::Else
                | ProgramStatementKind::ElseIf
                | ProgramStatementKind::AlsoIf
        ) {
            return self.convert_to_branch_operator(kind);
        }
        if let Some((position, program_node_path, program_path)) = self.cursor_program_step_token()
        {
            self.push_undo();
            let Some(MathEditNode::Program(steps)) = self.node_at_mut(&program_node_path) else {
                return MathEditOutcome::NoOp;
            };
            let Some((block, index)) = program_block_mut(steps, &program_path.0) else {
                return MathEditOutcome::NoOp;
            };
            block[index] = make_program_step(kind);
            let base_steps = program_node_path.0.clone();
            let target = self.cursor_for_program_step(position, &base_steps, &program_path, &kind);
            if let Some(target) = target {
                self.cursor = EditCursor::new(target, 0);
            } else {
                self.cursor = EditCursor::new(
                    program_path_to_node(
                        &base_steps,
                        position,
                        &program_path.with_kind_field(kind),
                    ),
                    0,
                );
            }
            return MathEditOutcome::Changed;
        }
        self.push_undo();
        if let Some(slot) = self.node_at_mut(&path) {
            *slot = MathEditNode::Program(vec![make_program_step(kind)]);
        }
        let target = path.with(PathStep::Program(
            ProgramPath::new()
                .with(ProgramSegment::Step(0))
                .with_kind_field(kind),
        ));
        self.cursor = EditCursor::new(target, 0);
        MathEditOutcome::Changed
    }

    /// True when the caret is on a standalone program-step expression
    /// (`Expr(token)`), which can be replaced in place by a control-flow step.
    fn cursor_program_step_token(&self) -> Option<(usize, NodePath, ProgramPath)> {
        let (position, PathStep::Program(program_path)) = (self
            .cursor
            .path
            .0
            .iter()
            .enumerate()
            .rev()
            .find(|(_, step)| matches!(step, PathStep::Program(_))))?
        else {
            return None;
        };
        if position + 1 != self.cursor.path.0.len()
            || !matches!(program_path.0.last(), Some(ProgramSegment::Step(_)))
        {
            return None;
        }
        let program_node_path = NodePath(self.cursor.path.0[..position].to_vec());
        let Some(MathEditNode::Program(steps)) = self.node_at(&program_node_path) else {
            return None;
        };
        matches!(
            program_step_at(steps, program_path),
            Some(ProgramStepEdit::Expr(_))
        )
        .then(|| (position, program_node_path, program_path.clone()))
    }

    /// Step path of the `if` that owns the current program position, or the
    /// closest preceding `if` in the same block.
    fn nearest_if_step_path(
        &self,
        program_node_path: &NodePath,
        program_path: &ProgramPath,
    ) -> Option<ProgramPath> {
        if let Some(mut condition_path) =
            self.nearest_if_program_path(program_node_path, program_path)
        {
            if matches!(condition_path.0.last(), Some(ProgramSegment::Condition)) {
                condition_path.0.pop();
            }
            return Some(condition_path);
        }
        let Some(MathEditNode::Program(steps)) = self.node_at(program_node_path) else {
            return None;
        };
        let step_path = program_step_path(program_path);
        let Some(ProgramSegment::Step(index)) = step_path.0.last().cloned() else {
            return None;
        };
        let parent = program_parent_block_path(&step_path);
        let block = program_block_at_ref(steps, &parent.0)?;
        (0..index.min(block.len())).rev().find_map(|prior| {
            matches!(block.get(prior), Some(ProgramStepEdit::If { .. }))
                .then(|| parent.with(ProgramSegment::Step(prior)))
        })
    }

    /// Convert `else`, `elseif` or `alsoif` into a branch of the nearest
    /// enclosing program `if`.
    fn convert_to_branch_operator(&mut self, kind: ProgramStatementKind) -> MathEditOutcome {
        let Some((program_node_path, program_path)) = self.cursor_program_info() else {
            return MathEditOutcome::NoOp;
        };
        let Some(program_step_path) = self.nearest_if_step_path(&program_node_path, &program_path)
        else {
            return MathEditOutcome::NoOp;
        };
        let mut if_step_path = program_step_path;
        let Some(MathEditNode::Program(steps)) = self.node_at(&program_node_path) else {
            return MathEditOutcome::NoOp;
        };
        let Some(ProgramStepEdit::If { else_body, .. }) = program_step_at(steps, &if_step_path)
        else {
            return MathEditOutcome::NoOp;
        };
        if kind == ProgramStatementKind::Else && else_body.is_some() {
            return MathEditOutcome::NoOp;
        }
        let whole_step = self
            .cursor_program_step_token()
            .map(|(_, _, step_path)| step_path);
        let token_path = self.cursor.path.clone();
        self.push_undo();
        if let Some(token_step_path) = &whole_step {
            let parent = program_parent_block_path(token_step_path);
            let token_index = match token_step_path.0.last() {
                Some(ProgramSegment::Step(index)) => *index,
                _ => return MathEditOutcome::NoOp,
            };
            let Some(MathEditNode::Program(steps)) = self.node_at_mut(&program_node_path) else {
                return MathEditOutcome::NoOp;
            };
            if let Some(block) = program_block_at_mut(steps, &parent.0)
                && token_index < block.len()
            {
                block.remove(token_index);
            }
            let same_parent = program_parent_block_path(&if_step_path) == parent;
            if same_parent {
                let if_parent = program_parent_block_path(&if_step_path);
                if let Some(ProgramSegment::Step(if_index)) =
                    if_step_path.0.get_mut(if_parent.0.len())
                    && token_index < *if_index
                {
                    *if_index -= 1;
                }
            }
        } else if let Some(slot) = self.node_at_mut(&token_path) {
            *slot = MathEditNode::Placeholder;
        }
        let target_program_path = {
            let Some(MathEditNode::Program(steps)) = self.node_at_mut(&program_node_path) else {
                return MathEditOutcome::NoOp;
            };
            let Some((block, index)) = program_block_mut(steps, &if_step_path.0) else {
                return MathEditOutcome::NoOp;
            };
            let Some(ProgramStepEdit::If {
                branches,
                else_body,
                ..
            }) = block.get_mut(index)
            else {
                return MathEditOutcome::NoOp;
            };
            match kind {
                ProgramStatementKind::ElseIf | ProgramStatementKind::AlsoIf => {
                    let branch_kind = if kind == ProgramStatementKind::ElseIf {
                        ConditionalBranchKind::ElseIf
                    } else {
                        ConditionalBranchKind::AlsoIf
                    };
                    let branch_index = branches.len();
                    branches.push(ConditionalEdit {
                        kind: branch_kind,
                        condition: MathEditNode::Placeholder,
                        body: vec![ProgramStepEdit::Expr(MathEditNode::Placeholder)],
                    });
                    if_step_path
                        .with(ProgramSegment::Branch(branch_index))
                        .with(ProgramSegment::Condition)
                }
                ProgramStatementKind::Else => {
                    if else_body.is_none() {
                        *else_body = Some(vec![ProgramStepEdit::Expr(MathEditNode::Placeholder)]);
                    }
                    if_step_path
                        .with(ProgramSegment::Else)
                        .with(ProgramSegment::Step(0))
                }
                _ => return MathEditOutcome::NoOp,
            }
        };
        let program_position = program_node_path.len();
        let node_path =
            program_path_to_node(&program_node_path.0, program_position, &target_program_path);
        self.cursor = EditCursor::new(node_path, 0);
        MathEditOutcome::Changed
    }

    fn insert_program_statement(&mut self, kind: ProgramStatementKind) -> MathEditOutcome {
        if kind == ProgramStatementKind::LocalAssign {
            return self.program_local_assign();
        }
        if !self.cursor_in_program() {
            let target = self.cursor.selected_path();
            if self.node_at(&target).is_none() {
                return MathEditOutcome::NoOp;
            }
            self.push_undo();
            let step = make_program_step(kind);
            if let Some(slot) = self.node_at_mut(&target) {
                let old = std::mem::replace(slot, MathEditNode::Placeholder);
                let steps = if matches!(old, MathEditNode::Placeholder) {
                    vec![step]
                } else {
                    vec![ProgramStepEdit::Expr(old), step]
                };
                let step_index = steps.len() - 1;
                *slot = MathEditNode::Program(steps);
                let step_path = ProgramPath::new().with(ProgramSegment::Step(step_index));
                let program_position = target.0.len();
                if let Some(field_path) =
                    self.cursor_for_program_step(program_position, &target.0, &step_path, &kind)
                {
                    self.cursor = EditCursor::new(field_path, 0);
                }
            }
            return MathEditOutcome::Changed;
        }
        let Some((program_node_path, program_path)) = self.cursor_program_info() else {
            return MathEditOutcome::NoOp;
        };
        let Some(program_position) = self
            .cursor
            .path
            .0
            .iter()
            .position(|step| matches!(step, PathStep::Program(_)))
        else {
            return MathEditOutcome::NoOp;
        };
        let base_steps = self.cursor.path.0[..program_position].to_vec();
        let effective_program_path = match kind {
            ProgramStatementKind::ElseIf
            | ProgramStatementKind::AlsoIf
            | ProgramStatementKind::Else => self
                .nearest_if_program_path(&program_node_path, &program_path)
                .unwrap_or_else(|| program_path.clone()),
            _ => program_path.clone(),
        };
        self.push_undo();
        let new_program_path = {
            let Some(MathEditNode::Program(steps)) = self.node_at_mut(&program_node_path) else {
                return MathEditOutcome::NoOp;
            };
            let Some((block, index)) = program_block_mut(steps, &effective_program_path.0) else {
                return MathEditOutcome::NoOp;
            };
            let block_prefix = program_parent_block_path(&effective_program_path);
            match kind {
                ProgramStatementKind::ElseIf | ProgramStatementKind::AlsoIf => {
                    let Some(ProgramStepEdit::If { branches, .. }) = block.get_mut(index) else {
                        return MathEditOutcome::NoOp;
                    };
                    let branch_kind = if kind == ProgramStatementKind::ElseIf {
                        ConditionalBranchKind::ElseIf
                    } else {
                        ConditionalBranchKind::AlsoIf
                    };
                    let branch_index = branches.len();
                    branches.push(ConditionalEdit {
                        kind: branch_kind,
                        condition: MathEditNode::Placeholder,
                        body: vec![ProgramStepEdit::Expr(MathEditNode::Placeholder)],
                    });
                    block_prefix
                        .with(ProgramSegment::Step(index))
                        .with(ProgramSegment::Branch(branch_index))
                        .with(ProgramSegment::Condition)
                }
                ProgramStatementKind::Else => {
                    let Some(ProgramStepEdit::If { else_body, .. }) = block.get_mut(index) else {
                        return MathEditOutcome::NoOp;
                    };
                    if else_body.is_none() {
                        *else_body = Some(vec![ProgramStepEdit::Expr(MathEditNode::Placeholder)]);
                    }
                    block_prefix
                        .with(ProgramSegment::Step(index))
                        .with(ProgramSegment::Else)
                        .with(ProgramSegment::Step(0))
                }
                _ => {
                    if matches!(
                        block.get(index),
                        Some(ProgramStepEdit::Expr(MathEditNode::Placeholder))
                    ) {
                        block[index] = make_program_step(kind);
                        block_prefix.with(ProgramSegment::Step(index))
                    } else {
                        let new_index = index + 1;
                        block.insert(new_index, make_program_step(kind));
                        block_prefix.with(ProgramSegment::Step(new_index))
                    }
                }
            }
        };
        let target_program_path = match kind {
            ProgramStatementKind::ElseIf
            | ProgramStatementKind::AlsoIf
            | ProgramStatementKind::Else => new_program_path,
            ProgramStatementKind::If | ProgramStatementKind::While => {
                new_program_path.with(ProgramSegment::Condition)
            }
            ProgramStatementKind::For => new_program_path.with(ProgramSegment::Var),
            ProgramStatementKind::Return => new_program_path.clone(),
            ProgramStatementKind::Break | ProgramStatementKind::Continue => {
                new_program_path.clone()
            }
            ProgramStatementKind::Try => new_program_path
                .with(ProgramSegment::Body)
                .with(ProgramSegment::Step(0)),
            ProgramStatementKind::LocalAssign => unreachable!(),
        };
        let node_path = program_path_to_node(&base_steps, program_position, &target_program_path);
        if self.node_at(&node_path).is_some() {
            self.cursor = EditCursor::new(node_path, 0);
        }
        MathEditOutcome::Changed
    }

    /// True when the caret sits in the empty right-hand placeholder of a
    /// comparison operator (for example right after typing `=`, `<`, or `>`).
    pub fn cursor_at_compare_rhs_placeholder(&self) -> bool {
        self.cursor.selection_depth == 0
            && matches!(self.cursor.path.0.last(), Some(PathStep::CompareRhs))
            && matches!(
                self.node_at(&self.cursor.path),
                Some(MathEditNode::Placeholder)
            )
    }

    /// Replace the operator of the comparison whose right side is still empty.
    ///
    /// Returns `false` unless the cursor sits in that empty slot and the
    /// comparison currently uses `from`.
    fn retype_open_comparison(&mut self, from: CompareOp, to: CompareOp) -> bool {
        // The right side may already hold the text behind the caret.
        let behind_operator = !self.cursor.has_selection()
            && !self.cursor.after_structure
            && self.cursor.caret == 0
            && self.cursor.path.last() == Some(PathStep::CompareRhs);
        if !behind_operator {
            return false;
        }
        let Some(parent) = self.cursor.path.parent() else {
            return false;
        };
        if !matches!(self.node_at(&parent), Some(MathEditNode::Compare { op, .. }) if *op == from) {
            return false;
        }
        self.push_undo();
        if let Some(MathEditNode::Compare { op, .. }) = self.node_at_mut(&parent) {
            *op = to;
        }
        true
    }

    fn insert_char(&mut self, ch: char) -> MathEditOutcome {
        // Ignore control / newline characters.
        if ch == '\n' || ch == '\r' || ch.is_control() {
            return MathEditOutcome::NoOp;
        }
        if !(ch.is_alphanumeric()
            || matches!(
                ch,
                '_' | '°' | '℃' | '℉' | 'π' | '∞' | 'α' | 'β' | 'γ' | 'δ'
            ))
        {
            self.symbolic_keyword_menu_open = false;
        }

        // Inside a string literal, insert literally. A quote typed at its end
        // closes the string.
        if self.cursor_in_string() {
            if ch == '"'
                && self
                    .node_at(&self.cursor.path)
                    .is_some_and(|node| node.leaf_char_len() == self.cursor.caret)
            {
                self.cursor = EditCursor::after(self.cursor.path.clone());
                return MathEditOutcome::Changed;
            }
            self.push_undo();
            let path = self.cursor.path.clone();
            let caret = self.cursor.caret;
            if let Some(MathEditNode::StringLit(s)) = self.node_at_mut(&path) {
                insert_char_at(s, caret, ch);
            }
            self.cursor.caret += 1;
            return MathEditOutcome::Changed;
        }

        if !matches!(ch, '0'..='9' | '.' | '+' | '-') && self.cursor_after_open_exponent() {
            return self.as_one_undo(|editor| {
                editor.split_open_exponent();
                editor.insert_char(ch);
                MathEditOutcome::Changed
            });
        }

        if let Some(digit) = raised_digit(ch) {
            return self.insert_raised(digit);
        }

        match ch {
            ':' => self.handle_colon(),
            '=' => self.handle_equals(),
            '/' => self.wrap_fraction(),
            '^' => self.wrap_power(),
            '\\' => self.insert_sqrt(),
            '[' => self.wrap_index(),
            '(' => self.insert_open_paren(),
            ')' => self.handle_close_paren(),
            ',' => self.handle_comma(),
            '|' => self.handle_bar(),
            '<' => self.insert_compare(CompareOp::Lt),
            '>' => {
                if self.retype_open_comparison(CompareOp::Lt, CompareOp::Ne) {
                    MathEditOutcome::Changed
                } else {
                    self.insert_compare(CompareOp::Gt)
                }
            }
            '≤' => self.insert_compare(CompareOp::Le),
            '≥' => self.insert_compare(CompareOp::Ge),
            '≠' => self.insert_compare(CompareOp::Ne),
            '+' => self.insert_binary(BinaryOp::Add),
            '-' => self.handle_minus(),
            '*' => self.insert_binary(BinaryOp::Mul),
            '!' => {
                let target = self.cursor.selected_path();
                if matches!(self.node_at(&target), Some(MathEditNode::Placeholder)) {
                    self.insert_unary(UnaryOp::Not)
                } else {
                    self.insert_postfix(PostfixKind::Factorial)
                }
            }
            '%' => self.insert_postfix(PostfixKind::Percent),
            ']' => {
                if self.cursor_in_program() {
                    self.program_add_step()
                } else {
                    self.insert_program()
                }
            }
            '}' => self.insert_program_statement(ProgramStatementKind::If),
            '{' | '←' => self.program_local_assign(),
            '≡' => self.insert_global_define(),
            ' ' => {
                let outcome = self.expand_selection();
                self.space_selected_number = self.cursor.leaf_selected
                    && matches!(
                        self.node_at(&self.cursor.path),
                        Some(MathEditNode::Token(text)) if is_numeric_literal(text)
                    );
                outcome
            }
            '"' => self.insert_string_quote(),
            _ => self.insert_token_char(ch),
        }
    }

    /// True while typed characters belong to a string literal.
    pub fn cursor_in_string(&self) -> bool {
        !self.cursor.has_selection()
            && !self.cursor.after_structure
            && matches!(
                self.node_at(&self.cursor.path),
                Some(MathEditNode::StringLit(_))
            )
    }

    /// The name filling the whole region, when the caret is right behind it
    /// and nothing is selected. `Space` turns such a region into text.
    pub fn lone_identifier(&self) -> Option<&str> {
        let MathEditStmt::Bare(MathEditNode::Token(name)) = &self.stmt else {
            return None;
        };
        (!self.raw_source
            && NameLabel::of(name).is_none()
            && !self.cursor.has_selection()
            && !self.cursor.after_structure
            && self.cursor.caret == name.chars().count()
            && is_valid_identifier(name))
        .then_some(name)
    }

    /// True behind a number followed by a lone `e`, which is either the start
    /// of an exponent (`3e5`) or of a name (`3eV`).
    fn cursor_after_open_exponent(&self) -> bool {
        if self.cursor.has_selection() || self.cursor.after_structure {
            return false;
        }
        let Some(MathEditNode::Token(text)) = self.node_at(&self.cursor.path) else {
            return false;
        };
        self.cursor.caret == text.chars().count()
            && text
                .strip_suffix(['e', 'E'])
                .is_some_and(|mantissa| is_numeric_literal(mantissa) && !has_exponent(mantissa))
    }

    /// `3e` is `3 · e` once something other than an exponent follows.
    fn split_open_exponent(&mut self) {
        let path = self.cursor.path.clone();
        self.push_undo();
        let mut letter = None;
        if let Some(MathEditNode::Token(text)) = self.node_at_mut(&path) {
            letter = text.pop();
        }
        self.cursor.caret = self.cursor.caret.saturating_sub(1);
        self.insert_binary(BinaryOp::Mul);
        if let Some(letter) = letter {
            let slot = self.cursor.path.clone();
            if let Some(node) = self.node_at_mut(&slot) {
                *node = MathEditNode::Token(letter.to_string());
            }
            self.cursor = EditCursor::new(slot, 1);
        }
    }

    /// `"` starts a string in an empty slot or in place of the selection, and
    /// turns a name into one, as Prime does.
    fn insert_string_quote(&mut self) -> MathEditOutcome {
        if self.cursor.after_structure {
            return MathEditOutcome::NoOp;
        }
        let path = self.cursor.selected_path();
        let selected = self.cursor.has_selection();
        let caret = self.cursor.caret;
        let text = match self.node_at(&path) {
            Some(_) if selected => String::new(),
            Some(MathEditNode::Placeholder) => String::new(),
            Some(MathEditNode::Token(name)) if is_valid_identifier(name) => {
                NameLabel::base(name).to_string()
            }
            _ => return MathEditOutcome::NoOp,
        };
        let closes = !text.is_empty() && caret == text.chars().count();
        self.push_undo();
        if let Some(slot) = self.node_at_mut(&path) {
            *slot = MathEditNode::StringLit(text);
        }
        self.cursor = if closes {
            EditCursor::after(path)
        } else {
            EditCursor::new(path, if selected { 0 } else { caret })
        };
        MathEditOutcome::Changed
    }

    /// Cut the token at a caret that is not at its end. What precedes the
    /// caret stays in the tree (an empty slot at the start of the token) and
    /// what follows it is returned for the right side of the typed operator.
    ///
    /// Callers record the undo step first.
    fn split_token_at_caret(&mut self) -> Option<MathEditNode> {
        if self.cursor.has_selection() || self.cursor.after_structure {
            return None;
        }
        let caret = self.cursor.caret;
        let path = self.cursor.path.clone();
        let slot = self.node_at_mut(&path)?;
        let MathEditNode::Token(text) = slot else {
            return None;
        };
        // Neither part is the name the label was given to.
        let text = NameLabel::base(text);
        let (at, _) = text.char_indices().nth(caret)?;
        let right = MathEditNode::Token(text[at..].trim_start().to_string());
        let left = text[..at].trim_end();
        *slot = if left.is_empty() {
            MathEditNode::Placeholder
        } else {
            MathEditNode::Token(left.to_string())
        };
        Some(right)
    }

    /// Put the split-off text on the right of the new operator. The caret goes
    /// in front of it, or into the left operand while that is empty.
    fn place_split_token(&mut self, right: Option<MathEditNode>, lhs: &NodePath, rhs: NodePath) {
        let split = right.is_some();
        if let Some(token) = right
            && let Some(slot) = self.node_at_mut(&rhs)
        {
            *slot = token;
        }
        if split
            && let Some(leaf) = self.last_leaf_under(lhs)
            && matches!(self.node_at(&leaf), Some(MathEditNode::Placeholder))
        {
            self.cursor = EditCursor::new(leaf, 0);
        } else {
            self.cursor = EditCursor::new(rhs, 0);
        }
    }

    fn handle_colon(&mut self) -> MathEditOutcome {
        match &self.stmt {
            MathEditStmt::Bare(_) => {
                self.push_undo();
                let right = if matches!(self.stmt, MathEditStmt::Bare(MathEditNode::Token(_))) {
                    self.split_token_at_caret()
                } else {
                    None
                };
                let old_stmt = std::mem::replace(
                    &mut self.stmt,
                    MathEditStmt::Bare(MathEditNode::Placeholder),
                );
                let MathEditStmt::Bare(lhs) = old_stmt else {
                    unreachable!();
                };
                self.stmt = MathEditStmt::Define {
                    lhs,
                    rhs: MathEditNode::Placeholder,
                };
                self.place_split_token(
                    right,
                    &NodePath::single(PathStep::StmtDefineLhs),
                    NodePath::single(PathStep::StmtDefineRhs),
                );
                MathEditOutcome::Changed
            }
            MathEditStmt::Define { .. }
            | MathEditStmt::GlobalDefine { .. }
            | MathEditStmt::Evaluate { .. }
            | MathEditStmt::SymbolicEval { .. }
            | MathEditStmt::SymbolicChain { .. }
            | MathEditStmt::ShownDefinition { .. } => MathEditOutcome::NoOp,
        }
    }

    fn handle_equals(&mut self) -> MathEditOutcome {
        // The `=` following a typed `<` or `>` completes the two-character
        // inequality `≤`/`≥` and must not start an evaluation.
        if self.retype_open_comparison(CompareOp::Lt, CompareOp::Le)
            || self.retype_open_comparison(CompareOp::Gt, CompareOp::Ge)
        {
            return MathEditOutcome::Changed;
        }
        if self.cursor_at_compare_rhs_placeholder() {
            return MathEditOutcome::NoOp;
        }
        match &self.stmt {
            MathEditStmt::Bare(node) => {
                let splits = matches!(node, MathEditNode::Token(_)) && self.cursor.caret > 0;
                self.push_undo();
                let unit = if splits {
                    self.split_token_at_caret()
                } else {
                    None
                };
                let old_stmt = std::mem::replace(
                    &mut self.stmt,
                    MathEditStmt::Bare(MathEditNode::Placeholder),
                );
                let MathEditStmt::Bare(expr) = old_stmt else {
                    unreachable!();
                };
                self.stmt = MathEditStmt::Evaluate {
                    expr,
                    unit_slot: Some(unit.unwrap_or(MathEditNode::Placeholder)),
                };
                self.cursor = EditCursor::new(NodePath::single(PathStep::StmtEvalUnit), 0);
                MathEditOutcome::Changed
            }
            // `a := 2 + 3 =` shows the value it defines.
            stmt if stmt.defines_a_value()
                && self.cursor.path.0.first() == Some(&stmt.expression_step())
                && !self.caret_at_expression_start() =>
            {
                self.push_undo();
                let placeholder = MathEditStmt::Bare(MathEditNode::Placeholder);
                self.stmt = MathEditStmt::ShownDefinition {
                    base: Box::new(std::mem::replace(&mut self.stmt, placeholder)),
                    unit_slot: Some(MathEditNode::Placeholder),
                };
                self.cursor = EditCursor::new(NodePath::single(PathStep::StmtEvalUnit), 0);
                MathEditOutcome::Changed
            }
            MathEditStmt::ShownDefinition { .. } => {
                self.open_unit_slot();
                self.place_caret(&NodePath::single(PathStep::StmtEvalUnit), CaretAt::End);
                MathEditOutcome::Changed
            }
            MathEditStmt::Define { rhs, .. } => {
                // Allow typing `F:=mass*g` smoothly: `:` already created `Define`
                // with `rhs = Placeholder`, so the immediately following `=` is
                // consumed as part of `:=`.
                if matches!(rhs, MathEditNode::Placeholder)
                    && self.cursor.path == NodePath::single(PathStep::StmtDefineRhs)
                {
                    MathEditOutcome::NoOp
                } else {
                    MathEditOutcome::RequestEval
                }
            }
            MathEditStmt::GlobalDefine { rhs, .. } => {
                if matches!(rhs, MathEditNode::Placeholder)
                    && self.cursor.path == NodePath::single(PathStep::StmtGlobalRhs)
                {
                    MathEditOutcome::NoOp
                } else {
                    MathEditOutcome::RequestEval
                }
            }
            // `series, x = 1` and `substitute, x = 2` name a value.
            MathEditStmt::SymbolicEval { .. } | MathEditStmt::SymbolicChain { .. }
                if matches!(
                    self.cursor.path.0.first(),
                    Some(PathStep::StmtSymbolicKeywordArg(..))
                ) =>
            {
                self.insert_compare(CompareOp::Eq)
            }
            // The `=` of `:=` typed into a definition that already has `→`.
            MathEditStmt::SymbolicChain { base, .. }
                if !matches!(**base, MathEditStmt::Bare(_))
                    && self.cursor.path == NodePath::single(base.expression_step())
                    && matches!(
                        self.node_at(&self.cursor.path),
                        Some(MathEditNode::Placeholder)
                    ) =>
            {
                MathEditOutcome::NoOp
            }
            MathEditStmt::SymbolicEval { .. } | MathEditStmt::SymbolicChain { .. } => {
                self.append_numeric_eval()
            }
            MathEditStmt::Evaluate { unit_slot, .. } => {
                if unit_slot.is_none() {
                    self.push_undo();
                    if let MathEditStmt::Evaluate { unit_slot, .. } = &mut self.stmt {
                        *unit_slot = Some(MathEditNode::Placeholder);
                    }
                    self.cursor = EditCursor::new(NodePath::single(PathStep::StmtEvalUnit), 0);
                    MathEditOutcome::Changed
                } else {
                    self.cursor = EditCursor::new(NodePath::single(PathStep::StmtEvalUnit), 0);
                    MathEditOutcome::Changed
                }
            }
        }
    }

    fn wrap_fraction(&mut self) -> MathEditOutcome {
        let target_path = self.cursor.selected_path();
        if self.node_at(&target_path).is_none() {
            return MathEditOutcome::NoOp;
        }
        self.push_undo();
        let right = self.split_token_at_caret();
        if let Some(slot) = self.node_at_mut(&target_path) {
            let num = std::mem::replace(slot, MathEditNode::Placeholder);
            *slot = MathEditNode::Fraction {
                num: Box::new(num),
                den: Box::new(MathEditNode::Placeholder),
            };
        }
        self.place_split_token(
            right,
            &target_path.with(PathStep::FractionNum),
            target_path.with(PathStep::FractionDen),
        );
        MathEditOutcome::Changed
    }

    /// Type `²` as `^2`. The cursor ends up behind the power, so the next key
    /// goes on after it, and Backspace empties the exponent.
    fn insert_raised(&mut self, digit: char) -> MathEditOutcome {
        // `x¹²` is one exponent.
        let behind = self.cursor.after_structure && !self.cursor.has_selection();
        let extends = behind.then(|| self.cursor.path.with(PathStep::PowerExp));
        let exponent = extends.and_then(|path| match self.node_at(&path)? {
            MathEditNode::Token(text) if text.chars().all(|c| c.is_ascii_digit()) => {
                Some(EditCursor::new(path, text.len()))
            }
            _ => None,
        });
        self.as_one_undo(|editor| {
            match exponent {
                Some(end) => editor.cursor = end,
                _ => {
                    if editor.wrap_power() == MathEditOutcome::NoOp {
                        return MathEditOutcome::NoOp;
                    }
                }
            }
            let outcome = editor.insert_char(digit);
            if let Some(power) = editor.cursor.path.parent() {
                editor.cursor = EditCursor::after(power);
            }
            outcome
        })
    }

    fn wrap_power(&mut self) -> MathEditOutcome {
        let target_path = self.cursor.selected_path();
        if self.node_at(&target_path).is_none() {
            return MathEditOutcome::NoOp;
        }
        self.push_undo();
        let right = self.split_token_at_caret();
        if let Some(slot) = self.node_at_mut(&target_path) {
            let base = std::mem::replace(slot, MathEditNode::Placeholder);
            *slot = MathEditNode::Power {
                base: Box::new(base),
                exp: Box::new(MathEditNode::Placeholder),
            };
        }
        self.place_split_token(
            right,
            &target_path.with(PathStep::PowerBase),
            target_path.with(PathStep::PowerExp),
        );
        MathEditOutcome::Changed
    }

    fn insert_sqrt(&mut self) -> MathEditOutcome {
        let target_path = self.cursor.selected_path();
        if self.node_at(&target_path).is_none() {
            return MathEditOutcome::NoOp;
        }
        self.push_undo();
        if let Some(slot) = self.node_at_mut(&target_path) {
            let old = std::mem::replace(slot, MathEditNode::Placeholder);
            *slot = MathEditNode::Sqrt(Box::new(old));
        }
        let rad_path = target_path.with(PathStep::SqrtRadicand);
        let leaf = self.last_leaf_under(&rad_path).unwrap_or(rad_path);
        let caret = self.node_at(&leaf).map_or(0, MathEditNode::leaf_char_len);
        self.cursor = EditCursor::new(leaf, caret);
        MathEditOutcome::Changed
    }

    fn wrap_index(&mut self) -> MathEditOutcome {
        let target_path = self.cursor.selected_path();
        if self.node_at(&target_path).is_none() {
            return MathEditOutcome::NoOp;
        }
        self.push_undo();
        if let Some(slot) = self.node_at_mut(&target_path) {
            let target = std::mem::replace(slot, MathEditNode::Placeholder);
            *slot = MathEditNode::Index {
                target: Box::new(target),
                indices: vec![MathEditNode::Placeholder],
            };
        }
        self.cursor = EditCursor::new(target_path.with(PathStep::IndexArg(0)), 0);
        MathEditOutcome::Changed
    }

    fn insert_open_paren(&mut self) -> MathEditOutcome {
        // Function call trigger: `sin(` immediately after a valid identifier token.
        if !self.cursor.has_selection()
            && let Some(MathEditNode::Token(name)) = self.node_at(&self.cursor.path)
        {
            let trimmed = name.trim();
            if self.cursor.caret == name_len(name)
                && is_valid_identifier(trimmed)
                && !is_reserved_name(trimmed)
            {
                let fn_name = trimmed.to_string();
                let path = self.cursor.path.clone();
                self.push_undo();
                if let Some(slot) = self.node_at_mut(&path) {
                    *slot = MathEditNode::Call {
                        name: fn_name,
                        args: vec![MathEditNode::Placeholder],
                    };
                }
                self.cursor = EditCursor::new(path.with(PathStep::CallArg(0)), 0);
                return MathEditOutcome::Changed;
            }
        }

        // `2(` and `(a+b)(` multiply by a new group.
        let ends_number = !self.cursor.has_selection()
            && matches!(
                self.node_at(&self.cursor.path),
                Some(MathEditNode::Token(text))
                    if self.cursor.caret == text.chars().count() && is_numeric_literal(text)
            );
        if self.cursor.after_structure || ends_number {
            return self.as_one_undo(|editor| {
                editor.insert_binary(BinaryOp::Mul);
                editor.insert_open_paren()
            });
        }

        let target_path = self.cursor.selected_path();
        if self.node_at(&target_path).is_none() {
            return MathEditOutcome::NoOp;
        }
        self.push_undo();
        if let Some(slot) = self.node_at_mut(&target_path) {
            let old = std::mem::replace(slot, MathEditNode::Placeholder);
            *slot = MathEditNode::Parens(Box::new(old));
        }
        let inner_path = target_path.with(PathStep::ParensInner);
        let leaf = self.last_leaf_under(&inner_path).unwrap_or(inner_path);
        let caret = self.node_at(&leaf).map_or(0, MathEditNode::leaf_char_len);
        self.cursor = EditCursor::new(leaf, caret);
        MathEditOutcome::Changed
    }

    fn handle_close_paren(&mut self) -> MathEditOutcome {
        // Jump out of the nearest enclosing `Parens` or `Call`, placing the
        // caret right after it.
        for depth in (1..self.cursor.path.len()).rev() {
            if matches!(
                self.cursor.path.0[depth],
                PathStep::ParensInner | PathStep::CallArg(_)
            ) {
                self.cursor = EditCursor::after(NodePath(self.cursor.path.0[..depth].to_vec()));
                return MathEditOutcome::Changed;
            }
        }
        MathEditOutcome::NoOp
    }

    fn handle_comma(&mut self) -> MathEditOutcome {
        // Add a new argument inside the nearest enclosing `Call` or `Index`;
        // anywhere else `,` starts Prime's Step Range `start, next .. end`.
        for depth in (1..self.cursor.path.len()).rev() {
            match self.cursor.path.0[depth] {
                PathStep::CallArg(idx) => {
                    let call_path = NodePath(self.cursor.path.0[..depth].to_vec());
                    self.push_undo();
                    if let Some(MathEditNode::Call { args, .. }) = self.node_at_mut(&call_path) {
                        let insert_at = (idx + 1).min(args.len());
                        args.insert(insert_at, MathEditNode::Placeholder);
                        self.cursor =
                            EditCursor::new(call_path.with(PathStep::CallArg(insert_at)), 0);
                        return MathEditOutcome::Changed;
                    }
                }
                PathStep::IndexArg(idx) => {
                    let index_path = NodePath(self.cursor.path.0[..depth].to_vec());
                    self.push_undo();
                    if let Some(MathEditNode::Index { indices, .. }) = self.node_at_mut(&index_path)
                    {
                        let insert_at = (idx + 1).min(indices.len());
                        indices.insert(insert_at, MathEditNode::Placeholder);
                        self.cursor =
                            EditCursor::new(index_path.with(PathStep::IndexArg(insert_at)), 0);
                        return MathEditOutcome::Changed;
                    }
                }
                _ => {}
            }
        }
        // On the arrow it adds a keyword argument: `solve, x`.
        let (keyword_index, arg_index) = match self.cursor.path.0.first() {
            Some(PathStep::StmtSymbolicKeyword(keyword)) => (*keyword, 0),
            Some(PathStep::StmtSymbolicKeywordArg(keyword, arg)) => (*keyword, arg + 1),
            _ => return self.insert_range_node(true),
        };
        let named = matches!(
            self.node_at(&NodePath::single(PathStep::StmtSymbolicKeyword(keyword_index))),
            Some(MathEditNode::Token(name)) if !name.is_empty()
        );
        if !named {
            return MathEditOutcome::NoOp;
        }
        self.push_undo();
        if let Some(keywords) = self.stmt.symbolic_keywords_mut()
            && let Some(keyword) = keywords.get_mut(keyword_index)
        {
            let arg_index = arg_index.min(keyword.args.len());
            keyword.args.insert(arg_index, MathEditNode::Placeholder);
            self.cursor = EditCursor::new(
                NodePath::single(PathStep::StmtSymbolicKeywordArg(keyword_index, arg_index)),
                0,
            );
        }
        MathEditOutcome::Changed
    }

    /// `|` closes the innermost absolute value whose content ends at the
    /// caret, and opens a new one anywhere else.
    fn handle_bar(&mut self) -> MathEditOutcome {
        if let Some(path) = self.finished_abs() {
            self.cursor = EditCursor::after(path);
            return MathEditOutcome::Changed;
        }
        self.insert_abs()
    }

    fn finished_abs(&self) -> Option<NodePath> {
        if self.cursor.has_selection() {
            return None;
        }
        let leaf = self.last_leaf_under(&self.cursor.path)?;
        if !self.cursor.after_structure {
            let node = self.node_at(&leaf)?;
            if matches!(node, MathEditNode::Placeholder) || self.cursor.caret < node.leaf_char_len()
            {
                return None;
            }
        }
        (1..self.cursor.path.len()).rev().find_map(|depth| {
            let abs = NodePath(self.cursor.path.0[..depth].to_vec());
            (self.cursor.path.0[depth] == PathStep::AbsInner
                && self.last_leaf_under(&abs).as_ref() == Some(&leaf))
            .then_some(abs)
        })
    }

    fn insert_abs(&mut self) -> MathEditOutcome {
        let target_path = self.cursor.selected_path();
        if self.node_at(&target_path).is_none() {
            return MathEditOutcome::NoOp;
        }
        self.push_undo();
        if let Some(slot) = self.node_at_mut(&target_path) {
            let old = std::mem::replace(slot, MathEditNode::Placeholder);
            *slot = MathEditNode::Abs(Box::new(old));
        }
        let inner_path = target_path.with(PathStep::AbsInner);
        let leaf = self.last_leaf_under(&inner_path).unwrap_or(inner_path);
        let caret = self.node_at(&leaf).map_or(0, MathEditNode::leaf_char_len);
        self.cursor = EditCursor::new(leaf, caret);
        MathEditOutcome::Changed
    }

    fn handle_minus(&mut self) -> MathEditOutcome {
        if self.cursor.selection_depth == 0
            && matches!(
                self.node_at(&self.cursor.path),
                Some(MathEditNode::Placeholder)
            )
        {
            return self.insert_unary(UnaryOp::Neg);
        }
        if !self.cursor.has_selection()
            && !self.cursor.after_structure
            && self.cursor.caret == 0
            && matches!(
                self.node_at(&self.cursor.path),
                Some(MathEditNode::Token(text)) if !text.is_empty()
            )
        {
            return self.negate_operand_at_caret();
        }
        self.insert_binary(BinaryOp::Sub)
    }

    /// `-` typed in front of an operand negates it, including the exponent,
    /// index or postfix operator that belongs to it (`-x^2`).
    fn negate_operand_at_caret(&mut self) -> MathEditOutcome {
        let leaf = self.cursor.path.clone();
        let mut target = leaf.clone();
        while matches!(
            target.last(),
            Some(PathStep::PowerBase | PathStep::IndexTarget | PathStep::PostfixOperand)
        ) && let Some(parent) = target.parent()
        {
            target = parent;
        }
        self.push_undo();
        if let Some(slot) = self.node_at_mut(&target) {
            let operand = std::mem::replace(slot, MathEditNode::Placeholder);
            *slot = MathEditNode::Unary {
                op: UnaryOp::Neg,
                operand: Box::new(operand),
            };
        }
        let mut path = target.with(PathStep::UnaryOperand);
        path.0.extend_from_slice(&leaf.0[target.len()..]);
        self.cursor = EditCursor::new(path, 0);
        MathEditOutcome::Changed
    }

    fn insert_unary(&mut self, op: UnaryOp) -> MathEditOutcome {
        let target_path = self.cursor.selected_path();
        if self.node_at(&target_path).is_none() {
            return MathEditOutcome::NoOp;
        }
        self.push_undo();
        if let Some(slot) = self.node_at_mut(&target_path) {
            let old = std::mem::replace(slot, MathEditNode::Placeholder);
            *slot = MathEditNode::Unary {
                op,
                operand: Box::new(old),
            };
        }
        let operand_path = target_path.with(PathStep::UnaryOperand);
        let leaf = self.last_leaf_under(&operand_path).unwrap_or(operand_path);
        let caret = self.node_at(&leaf).map_or(0, MathEditNode::leaf_char_len);
        self.cursor = EditCursor::new(leaf, caret);
        MathEditOutcome::Changed
    }

    /// Left operand of an inline operator typed at the caret.
    fn binary_operand_path(&self, op: BinaryOp) -> NodePath {
        let mut target_path = self.cursor.selected_path();
        // When no explicit `Space` selection is active, climb out of higher-or-equal
        // precedence inline operators on the right-hand side (e.g. `a*b` + `+` -> `(a*b) + ▯`,
        // `a+b` + `+` -> `(a+b) + ▯`, while `a+b` + `*` stays `a + (b * ▯)`).
        if !self.cursor.has_selection() {
            while let Some(parent_path) = target_path.parent() {
                let last_step = target_path.last();
                let should_climb = match (self.node_at(&parent_path), last_step) {
                    (
                        Some(MathEditNode::Binary { op: parent_op, .. }),
                        Some(PathStep::BinaryRhs),
                    ) => {
                        // A factor typed right after a structure stays next to
                        // it (`a * (b / c * d)`); the product is the same.
                        parent_op.precedence() > op.precedence()
                            || (parent_op.precedence() == op.precedence()
                                && !(self.cursor.after_structure && op == BinaryOp::Mul))
                    }
                    (Some(MathEditNode::Unary { .. }), Some(PathStep::UnaryOperand)) => true,
                    _ => false,
                };
                if should_climb {
                    target_path = parent_path;
                } else {
                    break;
                }
            }
        }
        target_path
    }

    fn insert_binary(&mut self, op: BinaryOp) -> MathEditOutcome {
        let target_path = self.binary_operand_path(op);
        if self.node_at(&target_path).is_none() {
            return MathEditOutcome::NoOp;
        }
        self.push_undo();
        let right = self.split_token_at_caret();
        if let Some(slot) = self.node_at_mut(&target_path) {
            let lhs = std::mem::replace(slot, MathEditNode::Placeholder);
            *slot = MathEditNode::Binary {
                op,
                lhs: Box::new(lhs),
                rhs: Box::new(MathEditNode::Placeholder),
                line_break: false,
            };
        }
        self.place_split_token(
            right,
            &target_path.with(PathStep::BinaryLhs),
            target_path.with(PathStep::BinaryRhs),
        );
        MathEditOutcome::Changed
    }

    /// Slot that a comparison typed at the cursor wraps: the explicit
    /// selection, or the widest arithmetic term around the caret.
    fn comparison_operand_path(&self) -> NodePath {
        let mut target_path = self.cursor.selected_path();
        if !self.cursor.has_selection() {
            while let Some(parent_path) = target_path.parent() {
                let last_step = target_path.last();
                let should_climb = matches!(
                    (self.node_at(&parent_path), last_step),
                    (Some(MathEditNode::Binary { .. }), Some(PathStep::BinaryRhs))
                        | (
                            Some(MathEditNode::Unary { .. }),
                            Some(PathStep::UnaryOperand)
                        )
                        | (Some(MathEditNode::Power { .. }), Some(PathStep::PowerExp))
                        | (
                            Some(MathEditNode::Fraction { .. }),
                            Some(PathStep::FractionDen)
                        )
                        | (Some(MathEditNode::Sqrt(_)), Some(PathStep::SqrtRadicand))
                        | (
                            Some(MathEditNode::NthRoot { .. }),
                            Some(PathStep::NthRootRadicand)
                        )
                        | (
                            Some(MathEditNode::Derivative { .. }),
                            Some(PathStep::DerivativeBody)
                        )
                        | (
                            Some(MathEditNode::Integral { .. }),
                            Some(PathStep::IntegralBody)
                        )
                        | (
                            Some(MathEditNode::BigOperator { .. }),
                            Some(PathStep::BigOpBody)
                        )
                        | (Some(MathEditNode::Limit { .. }), Some(PathStep::LimitBody))
                        | (
                            Some(MathEditNode::Gradient { .. }),
                            Some(PathStep::GradientBody)
                        )
                        | (
                            Some(MathEditNode::Postfix { .. }),
                            Some(PathStep::PostfixOperand)
                        )
                );
                if should_climb {
                    target_path = parent_path;
                } else {
                    break;
                }
            }
        }
        target_path
    }

    fn insert_compare(&mut self, op: CompareOp) -> MathEditOutcome {
        let target_path = self.comparison_operand_path();
        if self.node_at(&target_path).is_none() {
            return MathEditOutcome::NoOp;
        }

        self.push_undo();
        let right = self.split_token_at_caret();
        if let Some(slot) = self.node_at_mut(&target_path) {
            let lhs = std::mem::replace(slot, MathEditNode::Placeholder);
            *slot = MathEditNode::Compare {
                op,
                lhs: Box::new(lhs),
                rhs: Box::new(MathEditNode::Placeholder),
            };
        }
        self.place_split_token(
            right,
            &target_path.with(PathStep::CompareLhs),
            target_path.with(PathStep::CompareRhs),
        );
        MathEditOutcome::Changed
    }

    fn insert_logical(&mut self, op: LogicalOp) -> MathEditOutcome {
        let mut target_path = self.comparison_operand_path();
        if self.node_at(&target_path).is_none() {
            return MathEditOutcome::NoOp;
        }
        if !self.cursor.has_selection() {
            // `a<b ∧` joins the whole comparison; `∨` also takes in a
            // preceding conjunction because it binds more loosely.
            while let Some(parent_path) = target_path.parent() {
                let should_climb = match (self.node_at(&parent_path), target_path.last()) {
                    (Some(MathEditNode::Compare { .. }), Some(PathStep::CompareRhs)) => true,
                    (
                        Some(MathEditNode::Logical { op: parent_op, .. }),
                        Some(PathStep::LogicalRhs),
                    ) => *parent_op == op || op == LogicalOp::Or,
                    _ => false,
                };
                if !should_climb {
                    break;
                }
                target_path = parent_path;
            }
        }
        self.push_undo();
        let right = self.split_token_at_caret();
        if let Some(slot) = self.node_at_mut(&target_path) {
            let lhs = std::mem::replace(slot, MathEditNode::Placeholder);
            *slot = MathEditNode::Logical {
                op,
                lhs: Box::new(lhs),
                rhs: Box::new(MathEditNode::Placeholder),
            };
        }
        self.place_split_token(
            right,
            &target_path.with(PathStep::LogicalLhs),
            target_path.with(PathStep::LogicalRhs),
        );
        MathEditOutcome::Changed
    }

    fn insert_range(&mut self) -> MathEditOutcome {
        // `1, 1.5 ..` continues the open step range instead of nesting one.
        for depth in (1..self.cursor.path.len()).rev() {
            match self.cursor.path.0[depth] {
                PathStep::RangeNext => {
                    let range_path = NodePath(self.cursor.path.0[..depth].to_vec());
                    let end = range_path.with(PathStep::RangeEnd);
                    let leaf = self.first_leaf_under(&end).unwrap_or(end);
                    self.cursor = EditCursor::new(leaf, 0);
                    return MathEditOutcome::Changed;
                }
                PathStep::CallArg(_) | PathStep::IndexArg(_) | PathStep::ParensInner => break,
                _ => {}
            }
        }
        self.insert_range_node(false)
    }

    /// Wrap the current term in a range, with a `next` slot for step ranges.
    fn insert_range_node(&mut self, stepped: bool) -> MathEditOutcome {
        let mut target_path = self.cursor.selected_path();
        if self.node_at(&target_path).is_none() {
            return MathEditOutcome::NoOp;
        }
        if !self.cursor.has_selection() {
            while let Some(parent_path) = target_path.parent() {
                let last_step = target_path.last();
                let should_climb = matches!(
                    (self.node_at(&parent_path), last_step),
                    (Some(MathEditNode::Binary { .. }), Some(PathStep::BinaryRhs))
                        | (
                            Some(MathEditNode::Unary { .. }),
                            Some(PathStep::UnaryOperand)
                        )
                );
                if should_climb {
                    target_path = parent_path;
                } else {
                    break;
                }
            }
        }

        self.push_undo();
        if let Some(slot) = self.node_at_mut(&target_path) {
            let start = std::mem::replace(slot, MathEditNode::Placeholder);
            *slot = MathEditNode::Range {
                start: Box::new(start),
                next: stepped.then(|| Box::new(MathEditNode::Placeholder)),
                end: Box::new(MathEditNode::Placeholder),
            };
        }
        let slot = if stepped {
            PathStep::RangeNext
        } else {
            PathStep::RangeEnd
        };
        self.cursor = EditCursor::new(target_path.with(slot), 0);
        MathEditOutcome::Changed
    }

    fn insert_token_char(&mut self, ch: char) -> MathEditOutcome {
        if self.symbolic_keyword_menu_open {
            self.symbolic_keyword_menu_open = false;
            let keyword_index = match self.cursor.path.0.first() {
                Some(PathStep::StmtSymbolicKeyword(index)) => Some(*index),
                _ => None,
            };
            if let Some(index) = keyword_index
                && let Some(keywords) = self.stmt.symbolic_keywords_mut()
                && let Some(keyword) = keywords.get_mut(index)
                && let MathEditNode::Token(name) = &keyword.name
            {
                if symbolic_keyword_accepts_arguments(name) {
                    let arg_index = keyword.args.len();
                    keyword.args.push(MathEditNode::Placeholder);
                    self.cursor = EditCursor::new(
                        NodePath::single(PathStep::StmtSymbolicKeywordArg(index, arg_index)),
                        0,
                    );
                } else {
                    keywords.push(SymbolicKeywordEdit {
                        name: MathEditNode::Placeholder,
                        args: Vec::new(),
                    });
                    let next_index = keywords.len() - 1;
                    self.cursor = EditCursor::new(
                        NodePath::single(PathStep::StmtSymbolicKeyword(next_index)),
                        0,
                    );
                }
            }
        }
        if self.cursor.after_structure {
            // `(1/2)` followed by `x` multiplies, as one undo step.
            if self.insert_binary(BinaryOp::Mul) == MathEditOutcome::NoOp {
                return MathEditOutcome::NoOp;
            }
            let outcome = self.insert_token_char(ch);
            self.undo_stack.pop();
            return outcome;
        }
        if self.cursor.has_selection() {
            let target_path = self.cursor.selected_path();
            self.push_undo();
            if let Some(slot) = self.node_at_mut(&target_path) {
                *slot = MathEditNode::Token(ch.to_string());
            }
            self.cursor = EditCursor::new(target_path, 1);
            return MathEditOutcome::Changed;
        }
        let path = self.cursor.path.clone();
        let caret = self.cursor.caret;
        match self.node_at(&path) {
            Some(MathEditNode::Placeholder) => {
                self.push_undo();
                if let Some(slot) = self.node_at_mut(&path) {
                    *slot = MathEditNode::Token(ch.to_string());
                }
                self.cursor = EditCursor::new(path, 1);
                MathEditOutcome::Changed
            }
            Some(MathEditNode::Token(text)) => {
                // A second `.` turns the preceding decimal point into `..`.
                let chars: Vec<char> = NameLabel::base(text).chars().collect();
                // `3m` is `3 · m`; only `e` may still continue the number.
                if caret == chars.len()
                    && ch.is_alphabetic()
                    && is_numeric_literal(text)
                    && (!matches!(ch, 'e' | 'E') || has_exponent(text))
                {
                    return self.as_one_undo(|editor| {
                        editor.insert_binary(BinaryOp::Mul);
                        editor.insert_token_char(ch)
                    });
                }
                let completes_range =
                    ch == '.' && caret == chars.len() && chars.last() == Some(&'.');
                self.push_undo();
                if completes_range {
                    let start: String = chars[..chars.len() - 1].iter().collect();
                    // `f(x)..` typed right after a structure: the first `.`
                    // started a factor, which now becomes the range operator.
                    if start.is_empty()
                        && path.last() == Some(PathStep::BinaryRhs)
                        && let Some(parent) = path.parent()
                        && let Some(slot) = self.node_at_mut(&parent)
                        && let MathEditNode::Binary {
                            op: BinaryOp::Mul,
                            lhs,
                            ..
                        } = slot
                    {
                        let factor = std::mem::replace(lhs.as_mut(), MathEditNode::Placeholder);
                        *slot = factor;
                        if self.node_at(&parent).is_some_and(MathEditNode::is_leaf) {
                            self.place_caret(&parent, CaretAt::End);
                        } else {
                            self.cursor = EditCursor::after(parent);
                        }
                        return self.insert_range();
                    }
                    if let Some(slot) = self.node_at_mut(&path) {
                        *slot = if start.is_empty() {
                            MathEditNode::Placeholder
                        } else {
                            MathEditNode::Token(start)
                        };
                    }
                    self.cursor.caret = caret - 1;
                    return self.insert_range();
                }
                if let Some(MathEditNode::Token(s)) = self.node_at_mut(&path) {
                    insert_char_at(s, caret, ch);
                }
                self.cursor.caret += 1;
                MathEditOutcome::Changed
            }
            _ => MathEditOutcome::NoOp,
        }
    }

    /// Replace the whole statement by `other` as one undo step.
    pub fn replace_with(&mut self, other: Self) {
        self.push_undo();
        self.stmt = other.stmt;
        self.cursor = other.cursor;
        self.raw_source = other.raw_source;
        self.space_selected_number = false;
    }

    /// Insert pasted linear source as one operand, in one undo step.
    ///
    /// It fills the empty slot or the selection. Behind or inside another
    /// operand it multiplies, becomes the argument of the name in front of it
    /// (`f` and `(x)`), or continues the sum when it starts with `+` or `-`.
    /// Returns [`MathEditOutcome::NoOp`] when `text` is no such fragment and
    /// has to be typed character by character.
    pub fn paste_source(&mut self, text: &str) -> MathEditOutcome {
        self.space_selected_number = false;
        if self.raw_source {
            return MathEditOutcome::NoOp;
        }
        if self.cursor_in_string() {
            let path = self.cursor.path.clone();
            self.push_undo();
            for ch in text.chars().filter(|ch| !ch.is_control()) {
                let caret = self.cursor.caret;
                if let Some(MathEditNode::StringLit(string)) = self.node_at_mut(&path) {
                    insert_char_at(string, caret, ch);
                }
                self.cursor.caret += 1;
            }
            return MathEditOutcome::Changed;
        }
        let text = text.trim();
        let target = self.cursor.selected_path();
        let Some(node) = self.node_at(&target) else {
            return MathEditOutcome::NoOp;
        };
        if self.cursor.has_selection() || matches!(node, MathEditNode::Placeholder) {
            let Some(fragment) = parse_fragment(text) else {
                return MathEditOutcome::NoOp;
            };
            self.push_undo();
            self.fill_slot(&target, fragment);
            return MathEditOutcome::Changed;
        }
        let at_end = self.cursor.after_structure || self.cursor.caret == node.leaf_char_len();
        let sum = match text.chars().next() {
            Some('+') => Some(BinaryOp::Add),
            Some('-') => Some(BinaryOp::Sub),
            _ => None,
        };
        if let Some(op) = sum {
            return if at_end {
                self.paste_sum(op, text)
            } else {
                MathEditOutcome::NoOp
            };
        }
        let function = match node {
            MathEditNode::Token(name)
                if at_end && is_valid_identifier(name) && !is_reserved_name(name) =>
            {
                Some(name.clone())
            }
            _ => None,
        };
        match (parse_fragment(text), function) {
            // Plain names and numbers continue the token at the caret.
            (None | Some(MathEditNode::Token(_)), _) => MathEditOutcome::NoOp,
            (Some(MathEditNode::Parens(argument)), Some(name)) => {
                self.push_undo();
                self.fill_slot(
                    &target,
                    MathEditNode::Call {
                        name,
                        args: vec![*argument],
                    },
                );
                MathEditOutcome::Changed
            }
            (Some(fragment), _) => self.as_one_undo(|editor| {
                let inside = !at_end && editor.cursor.caret > 0;
                editor.insert_binary(BinaryOp::Mul);
                if inside {
                    // The caret is now in front of the second half.
                    editor.insert_binary(BinaryOp::Mul);
                }
                let slot = editor.cursor.path.clone();
                editor.fill_slot(&slot, fragment);
                MathEditOutcome::Changed
            }),
        }
    }

    /// Continue the sum in front of the caret with pasted `+ …` or `- …`.
    fn paste_sum(&mut self, op: BinaryOp, text: &str) -> MathEditOutcome {
        let Some(mut fragment) = parse_fragment(&format!("{PLACEHOLDER_GLYPH} {text}")) else {
            return MathEditOutcome::NoOp;
        };
        // The first operand of the pasted sum is the one in front of the caret.
        let mut first = &mut fragment;
        while let MathEditNode::Binary { lhs, .. } = first {
            first = lhs;
        }
        if !matches!(first, MathEditNode::Placeholder) {
            return MathEditOutcome::NoOp;
        }
        let target = self.binary_operand_path(op);
        let Some(operand) = self.node_at(&target).cloned() else {
            return MathEditOutcome::NoOp;
        };
        *first = operand;
        self.push_undo();
        self.fill_slot(&target, fragment);
        MathEditOutcome::Changed
    }

    /// Store `node` at `path` with the caret behind it.
    fn fill_slot(&mut self, path: &NodePath, node: MathEditNode) {
        if let Some(slot) = self.node_at_mut(path) {
            *slot = node;
        }
        let leaf = self.last_leaf_under(path).unwrap_or_else(|| path.clone());
        self.cursor = self.cursor_at_end(&leaf, path.len());
    }

    /// Put the caret at the start, end or a given offset below `path`.
    fn place_caret(&mut self, path: &NodePath, at: CaretAt) {
        let leaf = match at {
            CaretAt::End => self.last_leaf_under(path),
            CaretAt::Start | CaretAt::Offset(_) => self.first_leaf_under(path),
        }
        .unwrap_or_else(|| path.clone());
        let caret = match at {
            CaretAt::Start => 0,
            CaretAt::End => self.node_at(&leaf).map_or(0, MathEditNode::leaf_char_len),
            CaretAt::Offset(offset) => offset,
        };
        self.cursor = EditCursor::new(leaf, caret);
    }

    /// Replace the node at `path` as one undo step and place the caret at
    /// `focus`, relative to it.
    fn replace_structure(
        &mut self,
        path: &NodePath,
        node: MathEditNode,
        focus: Vec<PathStep>,
        at: CaretAt,
    ) -> MathEditOutcome {
        self.push_undo();
        if let Some(slot) = self.node_at_mut(path) {
            *slot = node;
        }
        let mut target = path.clone();
        target.0.extend(focus);
        self.place_caret(&target, at);
        MathEditOutcome::Changed
    }

    fn replace_statement(
        &mut self,
        node: MathEditNode,
        focus: Vec<PathStep>,
        at: CaretAt,
    ) -> MathEditOutcome {
        self.push_undo();
        self.stmt = MathEditStmt::Bare(node);
        let mut target = NodePath::single(PathStep::StmtBare);
        target.0.extend(focus);
        self.place_caret(&target, at);
        MathEditOutcome::Changed
    }

    fn delete_selection(&mut self) -> MathEditOutcome {
        let target = self.cursor.selected_path();
        self.replace_structure(
            &target,
            MathEditNode::Placeholder,
            Vec::new(),
            CaretAt::Start,
        )
    }

    /// Backspace/Delete on a caret position without any editable text: an
    /// empty string, a call without arguments, or a `break`/`continue` line.
    fn delete_textless_position(&mut self) -> Option<MathEditOutcome> {
        let path = self.cursor.path.clone();
        let replacement = match self.node_at(&path) {
            Some(MathEditNode::Token(text) | MathEditNode::StringLit(text)) if text.is_empty() => {
                MathEditNode::Placeholder
            }
            Some(MathEditNode::Call { name, args }) if args.is_empty() => {
                MathEditNode::Token(name.clone())
            }
            None => {
                let Some(PathStep::Program(program_path)) = path.last() else {
                    return None;
                };
                let program_node_path = path.parent()?;
                let Some(MathEditNode::Program(steps)) = self.node_at(&program_node_path) else {
                    return None;
                };
                if !matches!(
                    program_step_at(steps, &program_path),
                    Some(ProgramStepEdit::Break | ProgramStepEdit::Continue)
                ) {
                    return None;
                }
                self.push_undo();
                self.program_replace_step(&program_node_path, &program_path, |_| {
                    vec![ProgramStepEdit::Expr(MathEditNode::Placeholder)]
                });
                self.cursor = EditCursor::new(path, 0);
                return Some(MathEditOutcome::Changed);
            }
            _ => return None,
        };
        Some(self.replace_structure(&path, replacement, Vec::new(), CaretAt::End))
    }

    fn backspace(&mut self) -> MathEditOutcome {
        if self.cursor.has_selection() {
            return self.delete_selection();
        }
        self.enter_from_after_structure();
        if let Some(outcome) = self.delete_textless_position() {
            return outcome;
        }

        let path = self.cursor.path.clone();
        let caret = self.cursor.caret;
        match self.node_at(&path) {
            Some(MathEditNode::Token(s)) if caret > 0 => {
                let will_empty = name_len(s) == 1;
                self.push_undo();
                if will_empty {
                    if let Some(slot) = self.node_at_mut(&path) {
                        *slot = MathEditNode::Placeholder;
                    }
                    self.cursor.caret = 0;
                } else {
                    if let Some(MathEditNode::Token(text)) = self.node_at_mut(&path) {
                        remove_char_at(text, caret - 1);
                    }
                    self.cursor.caret -= 1;
                }
                MathEditOutcome::Changed
            }
            Some(MathEditNode::StringLit(_)) if caret > 0 => {
                self.push_undo();
                if let Some(MathEditNode::StringLit(text)) = self.node_at_mut(&path) {
                    remove_char_at(text, caret - 1);
                }
                self.cursor.caret -= 1;
                MathEditOutcome::Changed
            }
            Some(MathEditNode::Placeholder) => self.unwrap_empty_slot(false),
            Some(_) => self.backspace_at_slot_start(),
            None => MathEditOutcome::NoOp,
        }
    }

    /// Backspace with the caret before the first character of a filled slot:
    /// remove the operator in front of the caret, or, when that would discard
    /// other operands, select the template first as Prime does.
    fn backspace_at_slot_start(&mut self) -> MathEditOutcome {
        let mut path = self.cursor.path.clone();
        loop {
            let Some(parent) = path.parent() else {
                let outcome = self.remove_definition_operator();
                return if outcome == MathEditOutcome::NoOp {
                    self.move_left()
                } else {
                    outcome
                };
            };
            let (Some(node), Some(step)) = (self.node_at(&parent), path.last()) else {
                return MathEditOutcome::NoOp;
            };
            match (node, &step) {
                (_, PathStep::Program(program_path)) => {
                    return self.backspace_at_program_slot_start(&parent, program_path);
                }
                // These slots start where their structure starts.
                (
                    _,
                    PathStep::BinaryLhs
                    | PathStep::FractionNum
                    | PathStep::PowerBase
                    | PathStep::CompareLhs
                    | PathStep::LogicalLhs
                    | PathStep::RangeStart
                    | PathStep::InfixLhs
                    | PathStep::IndexTarget
                    | PathStep::PostfixOperand,
                ) => path = parent,
                (MathEditNode::Unary { operand: inner, .. }, _)
                | (MathEditNode::Sqrt(inner), _)
                | (MathEditNode::Parens(inner), _)
                | (MathEditNode::Abs(inner), _) => {
                    let inner = inner.as_ref().clone();
                    return self.replace_structure(&parent, inner, Vec::new(), CaretAt::Start);
                }
                (MathEditNode::Matrix { .. }, PathStep::MatrixCell { row, col })
                    if (*row, *col) != (0, 0) =>
                {
                    return self.move_left();
                }
                (_, _) if is_operator_rhs(node, &step) => {
                    let Some((joined, focus, at)) = join_across_operator(node) else {
                        return self.move_left();
                    };
                    return self.replace_structure(&parent, joined, focus, at);
                }
                (MathEditNode::Range { .. }, _) => return self.move_left(),
                _ => {
                    if let Some(body) = body_of_bare_template(node, &step) {
                        let body = body.clone();
                        return self.replace_structure(&parent, body, Vec::new(), CaretAt::Start);
                    }
                    self.select_structure(&parent);
                    return MathEditOutcome::Changed;
                }
            }
        }
    }

    fn backspace_at_program_slot_start(
        &mut self,
        program_node_path: &NodePath,
        program_path: &ProgramPath,
    ) -> MathEditOutcome {
        let step_path = program_step_path(program_path);
        let Some(MathEditNode::Program(steps)) = self.node_at(program_node_path) else {
            return MathEditOutcome::NoOp;
        };
        let Some(ProgramSegment::Step(index)) = step_path.0.last().cloned() else {
            return MathEditOutcome::NoOp;
        };
        match program_step_at(steps, &step_path) {
            Some(ProgramStepEdit::Expr(node)) => {
                if step_path.0.len() == 1 && steps.len() == 1 {
                    let node = node.clone();
                    return self.replace_structure(
                        program_node_path,
                        node,
                        Vec::new(),
                        CaretAt::Start,
                    );
                }
                let Some(previous_index) = index.checked_sub(1) else {
                    return self.move_left();
                };
                let previous = program_parent_block_path(&step_path)
                    .with(ProgramSegment::Step(previous_index));
                if !matches!(
                    program_step_at(steps, &previous),
                    Some(ProgramStepEdit::Expr(MathEditNode::Placeholder))
                ) {
                    return self.move_left();
                }
                self.push_undo();
                self.program_replace_step(program_node_path, &previous, |_| Vec::new());
                self.focus_program_target(program_node_path, &previous, false);
                MathEditOutcome::Changed
            }
            Some(ProgramStepEdit::Return(_)) => {
                self.push_undo();
                self.program_replace_step(program_node_path, &step_path, |step| {
                    program_dissolve_step(step, &[]).0
                });
                self.focus_program_target(program_node_path, &step_path, false);
                MathEditOutcome::Changed
            }
            Some(ProgramStepEdit::LocalAssign { .. })
                if program_path.0.last() == Some(&ProgramSegment::Expr) =>
            {
                let outcome = self.remove_assignment_operator(program_node_path, &step_path);
                if outcome == MathEditOutcome::NoOp {
                    self.move_left()
                } else {
                    outcome
                }
            }
            _ => self.move_left(),
        }
    }

    /// Remove the `←` of a local assignment, joining both sides on the line.
    fn remove_assignment_operator(
        &mut self,
        program_node_path: &NodePath,
        step_path: &ProgramPath,
    ) -> MathEditOutcome {
        let joined = match self.node_at(program_node_path) {
            Some(MathEditNode::Program(steps)) => match program_step_at(steps, step_path) {
                Some(ProgramStepEdit::LocalAssign { target, expr }) => {
                    join_operands(target, expr, 0, false)
                }
                _ => None,
            },
            _ => None,
        };
        let Some((node, focus, at)) = joined else {
            return MathEditOutcome::NoOp;
        };
        self.push_undo();
        self.program_replace_step(program_node_path, step_path, |_| {
            vec![ProgramStepEdit::Expr(node)]
        });
        let mut target = program_node_path.with(PathStep::Program(step_path.clone()));
        target.0.extend(focus);
        self.place_caret(&target, at);
        MathEditOutcome::Changed
    }

    /// True when the cursor is left of a chained arrow.
    fn cursor_in_chain_base(&self) -> bool {
        !matches!(
            self.cursor.path.0.first(),
            Some(
                PathStep::StmtSymbolicKeyword(_)
                    | PathStep::StmtSymbolicKeywordArg(..)
                    | PathStep::StmtEvalUnit
            )
        )
    }

    /// Remove the `:=` or `≡` of the statement, joining both sides. `NoOp`
    /// when the statement has none or its sides cannot share one expression.
    fn remove_definition_operator(&mut self) -> MathEditOutcome {
        let (lhs, rhs, on_rhs) = match &self.stmt {
            MathEditStmt::Define { lhs, rhs } => (lhs, rhs, PathStep::StmtDefineRhs),
            MathEditStmt::GlobalDefine { lhs, rhs } => (lhs, rhs, PathStep::StmtGlobalRhs),
            MathEditStmt::SymbolicChain { base, .. }
            | MathEditStmt::ShownDefinition { base, .. }
                if !matches!(**base, MathEditStmt::Bare(_)) && self.cursor_in_chain_base() =>
            {
                return self.edit_chain_base(Self::remove_definition_operator);
            }
            _ => return MathEditOutcome::NoOp,
        };
        // Backspace at the very start of the left side has nothing to remove.
        if self.cursor.path.0.first() != Some(&on_rhs) && self.cursor.caret == 0 {
            let at_start = self.leaf_paths().first() == Some(&self.cursor.path);
            if at_start && !self.cursor.after_structure {
                return MathEditOutcome::NoOp;
            }
        }
        match join_operands(lhs, rhs, 0, false) {
            Some((node, focus, at)) => self.replace_statement(node, focus, at),
            None => MathEditOutcome::NoOp,
        }
    }

    /// Delete with the caret at the end of `from` (a leaf or a structure).
    /// The next leaf loses its first character only when it belongs to the
    /// same expression: `:=`, `=`, `→`, `←` and line ends are boundaries.
    fn delete_across(&mut self, from: &NodePath, next: NodePath) -> MathEditOutcome {
        let next_is_empty = matches!(self.node_at(&next), Some(MathEditNode::Placeholder));
        let split = from
            .0
            .iter()
            .zip(&next.0)
            .take_while(|(left, right)| left == right)
            .count();
        if split == 0 {
            let next_slot = next.0.first();
            // Behind the expression comes the arrow, not the definition.
            let at_arrow = matches!(
                next_slot,
                Some(
                    PathStep::StmtSymbolicKeyword(_)
                        | PathStep::StmtSymbolicKeywordArg(..)
                        | PathStep::StmtEvalUnit
                )
            );
            if !at_arrow && self.remove_definition_operator() == MathEditOutcome::Changed {
                return MathEditOutcome::Changed;
            }
            self.cursor = EditCursor::new(next, 0);
            let at_statement_slot = self.cursor.path.len() == 1;
            return if next_is_empty && at_statement_slot {
                self.unwrap_empty_slot(true)
            } else {
                MathEditOutcome::Changed
            };
        }
        if let (Some(PathStep::Program(left)), Some(PathStep::Program(right))) =
            (from.0.get(split), next.0.get(split))
        {
            let program_node_path = NodePath(from.0[..split].to_vec());
            let step_path = program_step_path(left);
            let next_step_path = program_step_path(right);
            if step_path == next_step_path
                && self.remove_assignment_operator(&program_node_path, &step_path)
                    == MathEditOutcome::Changed
            {
                return MathEditOutcome::Changed;
            }
            // An empty line below is removed like a line break in text.
            let same_block =
                program_parent_block_path(&step_path) == program_parent_block_path(&next_step_path);
            let caret = self.cursor.clone();
            self.cursor = EditCursor::new(next.clone(), 0);
            if next_is_empty
                && next.len() == split + 1
                && *right == next_step_path
                && step_path != next_step_path
                && same_block
            {
                let is_blank_line = matches!(
                    self.node_at(&program_node_path),
                    Some(MathEditNode::Program(steps)) if matches!(
                        program_step_at(steps, right),
                        Some(ProgramStepEdit::Expr(_))
                    )
                );
                if is_blank_line {
                    let right = right.clone();
                    let outcome = self.program_delete_empty_line(program_node_path, &right, true);
                    self.cursor = caret;
                    return outcome;
                }
            }
            return MathEditOutcome::Changed;
        }
        if next_is_empty {
            self.cursor = EditCursor::new(next, 0);
            return self.unwrap_empty_slot(true);
        }
        self.delete_forward_leaf(next)
    }

    fn delete_forward_leaf(&mut self, target: NodePath) -> MathEditOutcome {
        let (is_text, will_empty) = match self.node_at(&target) {
            Some(MathEditNode::Token(s)) | Some(MathEditNode::StringLit(s)) => {
                (!s.is_empty(), name_len(s) == 1)
            }
            _ => return MathEditOutcome::NoOp,
        };
        if !is_text {
            return MathEditOutcome::NoOp;
        }
        self.push_undo();
        if will_empty {
            if let Some(slot) = self.node_at_mut(&target) {
                *slot = MathEditNode::Placeholder;
            }
        } else if let Some(MathEditNode::Token(text) | MathEditNode::StringLit(text)) =
            self.node_at_mut(&target)
        {
            remove_char_at(text, 0);
        }
        self.cursor = EditCursor::new(target, 0);
        MathEditOutcome::Changed
    }

    fn delete(&mut self) -> MathEditOutcome {
        if self.cursor.has_selection() {
            return self.delete_selection();
        }
        if self.cursor.after_structure {
            let path = self.cursor.path.clone();
            return match self.next_leaf_after_subtree(&path) {
                Some(next) => self.delete_across(&path, next),
                None => MathEditOutcome::NoOp,
            };
        }
        if let Some(outcome) = self.delete_textless_position() {
            return outcome;
        }

        let path = self.cursor.path.clone();
        let caret = self.cursor.caret;
        match self.node_at(&path) {
            Some(MathEditNode::Token(s)) if caret < name_len(s) => {
                let will_empty = name_len(s) == 1;
                self.push_undo();
                if will_empty {
                    if let Some(slot) = self.node_at_mut(&path) {
                        *slot = MathEditNode::Placeholder;
                    }
                    self.cursor.caret = 0;
                } else if let Some(MathEditNode::Token(text)) = self.node_at_mut(&path) {
                    remove_char_at(text, caret);
                }
                MathEditOutcome::Changed
            }
            Some(MathEditNode::StringLit(s)) if caret < s.chars().count() => {
                self.push_undo();
                if let Some(MathEditNode::StringLit(text)) = self.node_at_mut(&path) {
                    remove_char_at(text, caret);
                }
                MathEditOutcome::Changed
            }
            Some(MathEditNode::Token(_) | MathEditNode::StringLit(_)) => {
                // Caret at the end of a leaf: delete the next token's first
                // character, as in a plain text field.
                let leaves = self.leaf_paths();
                let Some(pos) = leaves.iter().position(|candidate| candidate == &path) else {
                    return MathEditOutcome::NoOp;
                };
                match leaves.get(pos + 1).cloned() {
                    Some(next) => self.delete_across(&path, next),
                    None => MathEditOutcome::NoOp,
                }
            }
            Some(MathEditNode::Placeholder) => self.unwrap_empty_slot(true),
            _ => MathEditOutcome::NoOp,
        }
    }

    /// Backspace (`forward == false`) or Delete in an empty slot: dissolve the
    /// enclosing template when nothing filled is lost, otherwise select it so
    /// that a second press removes it.
    fn unwrap_empty_slot(&mut self, forward: bool) -> MathEditOutcome {
        let path = self.cursor.path.clone();
        let Some(step) = path.last() else {
            return MathEditOutcome::NoOp;
        };
        let Some(parent) = path.parent() else {
            return self.unwrap_empty_statement_slot(&step, forward);
        };
        if let PathStep::Program(program_path) = &step {
            return self.unwrap_empty_program_slot(parent, program_path, forward);
        }
        let Some(node) = self.node_at(&parent) else {
            return MathEditOutcome::NoOp;
        };
        if let Some((survivor, focus, at)) = remove_empty_slot(node, &step) {
            return self.replace_structure(&parent, survivor, focus, at);
        }
        // In a partly filled matrix the caret walks through the cells.
        if let (MathEditNode::Matrix { rows, cols, .. }, PathStep::MatrixCell { row, col }) =
            (node, &step)
        {
            let at_edge = if forward {
                row + 1 == *rows && col + 1 == *cols
            } else {
                *row == 0 && *col == 0
            };
            if !at_edge {
                return if forward {
                    self.focus_next_leaf()
                } else {
                    self.move_left()
                };
            }
        }
        self.select_structure(&parent);
        MathEditOutcome::Changed
    }

    /// Move to the start of the next leaf in the region.
    fn focus_next_leaf(&mut self) -> MathEditOutcome {
        match self.next_leaf_after_subtree(&self.cursor.path) {
            Some(next) => {
                self.cursor = EditCursor::new(next, 0);
                MathEditOutcome::Changed
            }
            None => MathEditOutcome::NoOp,
        }
    }

    /// Statement-level unwrapping, e.g. `v := ▯` -> `v` and `▯ := 5` -> `5`.
    fn unwrap_empty_statement_slot(&mut self, step: &PathStep, forward: bool) -> MathEditOutcome {
        let (survivor, at) = match (&self.stmt, step) {
            (MathEditStmt::Define { lhs, .. }, PathStep::StmtDefineRhs)
            | (MathEditStmt::GlobalDefine { lhs, .. }, PathStep::StmtGlobalRhs)
            | (MathEditStmt::Evaluate { expr: lhs, .. }, PathStep::StmtEvalUnit) => {
                (lhs.clone(), CaretAt::End)
            }
            (MathEditStmt::Define { rhs, .. }, PathStep::StmtDefineLhs)
            | (MathEditStmt::GlobalDefine { rhs, .. }, PathStep::StmtGlobalLhs) => {
                (rhs.clone(), CaretAt::Start)
            }
            (MathEditStmt::Evaluate { unit_slot, .. }, PathStep::StmtEvalExpr) => (
                unit_slot.clone().unwrap_or(MathEditNode::Placeholder),
                CaretAt::Start,
            ),
            (MathEditStmt::ShownDefinition { .. }, PathStep::StmtEvalUnit) => {
                return self.hide_defined_value();
            }
            (
                MathEditStmt::SymbolicChain { base, .. }
                | MathEditStmt::ShownDefinition { base, .. },
                _,
            ) if self.cursor_in_chain_base() && !matches!(**base, MathEditStmt::Bare(_)) => {
                return self
                    .edit_chain_base(|editor| editor.unwrap_empty_statement_slot(step, forward));
            }
            (MathEditStmt::SymbolicEval { .. } | MathEditStmt::SymbolicChain { .. }, _) => {
                return self.unwrap_empty_symbolic_slot(step, forward);
            }
            _ => return MathEditOutcome::NoOp,
        };
        self.replace_statement(survivor, Vec::new(), at)
    }

    fn unwrap_empty_symbolic_slot(&mut self, step: &PathStep, forward: bool) -> MathEditOutcome {
        let Some(keywords) = self.stmt.symbolic_keywords() else {
            return MathEditOutcome::NoOp;
        };
        let blank = |node: &MathEditNode| matches!(node, MathEditNode::Placeholder);
        let keyword_blank =
            |keyword: &SymbolicKeywordEdit| blank(&keyword.name) && keyword.args.iter().all(blank);
        match step {
            PathStep::StmtEvalUnit => {
                let last = keywords.len().checked_sub(1);
                self.push_undo();
                if let MathEditStmt::SymbolicChain {
                    numeric, unit_slot, ..
                } = &mut self.stmt
                {
                    *numeric = false;
                    *unit_slot = None;
                }
                self.focus_symbolic_keyword_end(last);
                self.cursor.at_result = !forward;
                MathEditOutcome::Changed
            }
            PathStep::StmtSymbolicExpr | PathStep::StmtBare => {
                if keywords.iter().all(keyword_blank) {
                    return self.replace_statement(
                        MathEditNode::Placeholder,
                        Vec::new(),
                        CaretAt::Start,
                    );
                }
                // Filled keywords stay: Delete walks on into them, and there
                // is nothing in front of the caret for Backspace.
                if forward {
                    self.focus_next_leaf()
                } else {
                    MathEditOutcome::NoOp
                }
            }
            PathStep::StmtSymbolicKeyword(index) => {
                let index = *index;
                let Some(keyword) = keywords.get(index) else {
                    return MathEditOutcome::NoOp;
                };
                if !keyword_blank(keyword) {
                    // Only the name is empty; continue in the filled arguments.
                    let (arg, at) = if forward {
                        (0, CaretAt::Start)
                    } else {
                        (keyword.args.len() - 1, CaretAt::End)
                    };
                    self.place_caret(
                        &NodePath::single(PathStep::StmtSymbolicKeywordArg(index, arg)),
                        at,
                    );
                    return MathEditOutcome::Changed;
                }
                if keywords.len() == 1 {
                    return self.remove_symbolic_eval();
                }
                self.push_undo();
                if let Some(keywords) = self.stmt.symbolic_keywords_mut()
                    && index < keywords.len()
                {
                    keywords.remove(index);
                }
                let remaining = self.stmt.symbolic_keywords().map_or(0, <[_]>::len);
                let target = if remaining == 0 {
                    None
                } else if forward {
                    Some(index.min(remaining - 1))
                } else {
                    Some(index.saturating_sub(1).min(remaining - 1))
                };
                self.focus_symbolic_keyword_end(target);
                MathEditOutcome::Changed
            }
            PathStep::StmtSymbolicKeywordArg(index, arg) => {
                let (index, arg) = (*index, *arg);
                self.push_undo();
                if let Some(keywords) = self.stmt.symbolic_keywords_mut()
                    && let Some(keyword) = keywords.get_mut(index)
                    && arg < keyword.args.len()
                {
                    keyword.args.remove(arg);
                }
                let previous = match arg.checked_sub(1) {
                    Some(previous) => PathStep::StmtSymbolicKeywordArg(index, previous),
                    None => PathStep::StmtSymbolicKeyword(index),
                };
                self.place_caret(&NodePath::single(previous), CaretAt::End);
                MathEditOutcome::Changed
            }
            _ => MathEditOutcome::NoOp,
        }
    }

    /// Caret at the end of keyword `index` and its arguments, or of the
    /// expression left of the arrow for `None`.
    fn focus_symbolic_keyword_end(&mut self, index: Option<usize>) {
        let step = match (self.stmt.symbolic_keywords(), index) {
            (Some(keywords), Some(index)) => {
                match keywords.get(index).map_or(0, |keyword| keyword.args.len()) {
                    0 => PathStep::StmtSymbolicKeyword(index),
                    args => PathStep::StmtSymbolicKeywordArg(index, args - 1),
                }
            }
            _ => self.stmt.expression_step(),
        };
        self.place_caret(&NodePath::single(step), CaretAt::End);
    }

    /// Whether the statement ends with the result of `→`.
    fn has_symbolic_result(&self) -> bool {
        self.stmt.is_symbolic() && self.stmt.slot(&PathStep::StmtEvalUnit).is_none()
    }

    /// Put the caret behind the result of `→`.
    fn place_caret_behind_result(&mut self) {
        let last = self
            .stmt
            .symbolic_keywords()
            .and_then(|keywords| keywords.len().checked_sub(1));
        self.focus_symbolic_keyword_end(last);
        self.cursor.selection_depth = 0;
        self.cursor.leaf_selected = false;
        self.cursor.at_result = true;
    }

    /// Whether `→` or `=` is what comes right behind the caret.
    fn caret_before_result(&self) -> bool {
        if self.cursor.has_selection() || self.cursor.at_result {
            return false;
        }
        let path = &self.cursor.path;
        let next = match self.node_at(path) {
            Some(MathEditNode::Placeholder) | None => return false,
            _ if self.cursor.after_structure => self.next_leaf_after_subtree(path),
            Some(node) if self.cursor.caret < node.leaf_char_len() => return false,
            _ => {
                let leaves = self.leaf_paths();
                let here = leaves.iter().position(|leaf| leaf == path);
                here.and_then(|index| leaves.get(index + 1).cloned())
            }
        };
        next.is_some_and(|next| {
            matches!(
                next.0.first(),
                Some(PathStep::StmtSymbolicKeyword(0) | PathStep::StmtEvalUnit)
            )
        })
    }

    /// Remove `→` or `=` next to the caret with its result. What was typed
    /// behind the operator is lost with it, so it is only `marked` first.
    fn delete_result(&mut self, marked: bool) -> MathEditOutcome {
        let blank = |node: &MathEditNode| matches!(node, MathEditNode::Placeholder);
        let unit = self.stmt.slot(&PathStep::StmtEvalUnit);
        // Behind `… → keyword` the next operator is the `=`, if there is one.
        let numeric = unit.is_some() && (!self.stmt.is_symbolic() || !self.cursor_in_chain_base());
        let typed = if numeric {
            unit.is_some_and(|unit| !blank(unit))
        } else {
            self.stmt.symbolic_keywords().is_some_and(|keywords| {
                (keywords.iter())
                    .any(|keyword| !blank(&keyword.name) || !keyword.args.iter().all(blank))
            })
        };
        if typed && !marked {
            self.cursor.result_marked = true;
            return MathEditOutcome::Changed;
        }
        if !numeric {
            return self.remove_symbolic_eval();
        }
        if matches!(self.stmt, MathEditStmt::ShownDefinition { .. }) {
            return self.hide_defined_value();
        }
        self.push_undo();
        match &mut self.stmt {
            MathEditStmt::SymbolicChain {
                numeric, unit_slot, ..
            } => {
                *numeric = false;
                *unit_slot = None;
            }
            stmt => {
                if let MathEditStmt::Evaluate { expr, .. } = stmt {
                    *stmt = MathEditStmt::Bare(expr.clone());
                    let expression = NodePath::single(PathStep::StmtBare);
                    self.place_caret(&expression, CaretAt::End);
                }
            }
        }
        MathEditOutcome::Changed
    }

    /// Take the `=` from behind a definition.
    fn hide_defined_value(&mut self) -> MathEditOutcome {
        let MathEditStmt::ShownDefinition { base, .. } = &self.stmt else {
            return MathEditOutcome::NoOp;
        };
        let base = (**base).clone();
        self.push_undo();
        let expression = NodePath::single(base.expression_step());
        self.stmt = base;
        self.place_caret(&expression, CaretAt::End);
        MathEditOutcome::Changed
    }

    /// Give `→` without a keyword its empty field back. It is not part of the
    /// worksheet, so it is missing when the math is opened again.
    pub fn open_keyword_slot(&mut self) {
        if let Some(keywords) = self.stmt.symbolic_keywords_mut()
            && keywords.is_empty()
        {
            keywords.push(SymbolicKeywordEdit {
                name: MathEditNode::Placeholder,
                args: Vec::new(),
            });
        }
    }

    /// Drop the arrow with its keywords, keeping what is left of it. A chained
    /// `=` survives behind a plain expression.
    fn remove_symbolic_eval(&mut self) -> MathEditOutcome {
        let stmt = match self.stmt.clone() {
            MathEditStmt::SymbolicEval { expr, .. } => MathEditStmt::Bare(expr),
            MathEditStmt::SymbolicChain {
                base,
                numeric,
                unit_slot,
                ..
            } => match *base {
                MathEditStmt::Bare(expr) if numeric => MathEditStmt::Evaluate { expr, unit_slot },
                base if numeric && base.defines_a_value() => MathEditStmt::ShownDefinition {
                    base: Box::new(base),
                    unit_slot,
                },
                base => base,
            },
            _ => return MathEditOutcome::NoOp,
        };
        self.push_undo();
        self.stmt = stmt;
        self.place_caret(&NodePath::single(self.stmt.expression_step()), CaretAt::End);
        MathEditOutcome::Changed
    }

    fn unwrap_empty_program_slot(
        &mut self,
        program_node_path: NodePath,
        program_path: &ProgramPath,
        forward: bool,
    ) -> MathEditOutcome {
        let step_path = program_step_path(program_path);
        let Some(MathEditNode::Program(steps)) = self.node_at(&program_node_path) else {
            return MathEditOutcome::NoOp;
        };
        let Some(step) = program_step_at(steps, &step_path) else {
            return MathEditOutcome::NoOp;
        };
        if matches!(step, ProgramStepEdit::Expr(_)) {
            return self.program_delete_empty_line(program_node_path, program_path, forward);
        }
        let field = &program_path.0[step_path.0.len()..];
        let (lines, focus_end) = program_dissolve_step(step.clone(), field);
        self.push_undo();
        self.program_replace_step(&program_node_path, &step_path, |_| lines);
        let mut target = step_path;
        let prefer_last = focus_end.is_some();
        target.0.extend(focus_end.unwrap_or_default());
        self.focus_program_target(&program_node_path, &target, prefer_last);
        MathEditOutcome::Changed
    }
}

/// Where the caret goes below a node after an edit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CaretAt {
    /// Before the first leaf.
    Start,
    /// After the last leaf.
    End,
    /// Character offset in the first leaf.
    Offset(usize),
}

/// Replacement node with the caret target relative to it.
type Survivor = (MathEditNode, Vec<PathStep>, CaretAt);

/// Body of a calculus template whose other slots are all still empty, when
/// `step` is that body slot.
fn body_of_bare_template<'a>(node: &'a MathEditNode, step: &PathStep) -> Option<&'a MathEditNode> {
    match (node, step) {
        (MathEditNode::Derivative { body, .. }, PathStep::DerivativeBody)
        | (MathEditNode::Integral { body, .. }, PathStep::IntegralBody)
        | (MathEditNode::BigOperator { body, .. }, PathStep::BigOpBody)
        | (MathEditNode::Limit { body, .. }, PathStep::LimitBody)
        | (MathEditNode::Gradient { body, .. }, PathStep::GradientBody)
            if template_bounds_empty(node) =>
        {
            Some(body)
        }
        _ => None,
    }
}

/// True when every slot of a calculus template except its body is empty.
fn template_bounds_empty(node: &MathEditNode) -> bool {
    let blank = |node: &MathEditNode| matches!(node, MathEditNode::Placeholder);
    match node {
        MathEditNode::Derivative { var, order, .. } => {
            blank(var) && order.as_deref().is_none_or(blank)
        }
        MathEditNode::Integral {
            var, lower, upper, ..
        } => blank(var) && blank(lower) && blank(upper),
        MathEditNode::BigOperator {
            var, lower, upper, ..
        } => blank(var) && blank(lower) && upper.as_deref().is_none_or(blank),
        MathEditNode::Limit { var, target, .. } => blank(var) && blank(target),
        MathEditNode::Gradient { vars, .. } => vars.iter().all(blank),
        _ => false,
    }
}

/// Dissolve the structure `node` around its empty slot `step`.
///
/// `None` means that other filled slots would be discarded, which matches
/// Prime keeping an operator whose non-primal slots are not all empty.
fn remove_empty_slot(node: &MathEditNode, step: &PathStep) -> Option<Survivor> {
    use CaretAt::{End, Start};
    let blank = |node: &MathEditNode| matches!(node, MathEditNode::Placeholder);
    let whole = |node: &MathEditNode, at| Some((node.clone(), Vec::new(), at));
    match (node, step) {
        (MathEditNode::Binary { lhs, .. }, PathStep::BinaryRhs)
        | (MathEditNode::Fraction { num: lhs, .. }, PathStep::FractionDen)
        | (MathEditNode::Power { base: lhs, .. }, PathStep::PowerExp)
        | (MathEditNode::Compare { lhs, .. }, PathStep::CompareRhs)
        | (MathEditNode::Logical { lhs, .. }, PathStep::LogicalRhs)
        | (MathEditNode::Infix { lhs, .. }, PathStep::InfixRhs)
        | (MathEditNode::NthRoot { index: lhs, .. }, PathStep::NthRootRadicand) => whole(lhs, End),
        (MathEditNode::Binary { rhs, .. }, PathStep::BinaryLhs)
        | (MathEditNode::Fraction { den: rhs, .. }, PathStep::FractionNum)
        | (MathEditNode::Power { exp: rhs, .. }, PathStep::PowerBase)
        | (MathEditNode::Compare { rhs, .. }, PathStep::CompareLhs)
        | (MathEditNode::Logical { rhs, .. }, PathStep::LogicalLhs)
        | (MathEditNode::Infix { rhs, .. }, PathStep::InfixLhs) => whole(rhs, Start),
        (MathEditNode::NthRoot { radicand, .. }, PathStep::NthRootIndex) => {
            Some((MathEditNode::Sqrt(radicand.clone()), Vec::new(), Start))
        }
        (
            MathEditNode::Unary { .. }
            | MathEditNode::Sqrt(_)
            | MathEditNode::Parens(_)
            | MathEditNode::Abs(_)
            | MathEditNode::Postfix { .. },
            _,
        ) => whole(&MathEditNode::Placeholder, Start),
        (MathEditNode::Range { start, next, end }, _) => {
            let range = |start: &MathEditNode, end: &MathEditNode| MathEditNode::Range {
                start: Box::new(start.clone()),
                next: None,
                end: Box::new(end.clone()),
            };
            match (step, next.as_deref()) {
                (PathStep::RangeNext, _) => {
                    Some((range(start, end), vec![PathStep::RangeStart], End))
                }
                (PathStep::RangeStart, None) => whole(end, Start),
                (PathStep::RangeEnd, None) => whole(start, End),
                (PathStep::RangeStart, Some(next)) => Some((range(next, end), Vec::new(), Start)),
                (_, Some(next)) if blank(next) => whole(start, End),
                _ => None,
            }
        }
        (MathEditNode::Call { name, args }, PathStep::CallArg(index)) => {
            if args.len() <= 1 {
                return whole(&MathEditNode::Token(name.clone()), End);
            }
            let mut args = args.clone();
            args.remove(*index);
            let (focus, at) = match index.checked_sub(1) {
                Some(previous) => (previous, End),
                None => (0, Start),
            };
            let call = MathEditNode::Call {
                name: name.clone(),
                args,
            };
            Some((call, vec![PathStep::CallArg(focus)], at))
        }
        (MathEditNode::Index { target, indices }, PathStep::IndexArg(index)) => {
            if indices.len() <= 1 {
                return whole(target, End);
            }
            let mut indices = indices.clone();
            indices.remove(*index);
            let (focus, at) = match index.checked_sub(1) {
                Some(previous) => (previous, End),
                None => (0, Start),
            };
            let indexed = MathEditNode::Index {
                target: target.clone(),
                indices,
            };
            Some((indexed, vec![PathStep::IndexArg(focus)], at))
        }
        (MathEditNode::Index { indices, .. }, PathStep::IndexTarget) => {
            let mut filled = indices.iter().filter(|index| !blank(index));
            match (filled.next(), filled.next()) {
                (None, _) => whole(&MathEditNode::Placeholder, Start),
                (Some(index), None) => whole(index, Start),
                _ => None,
            }
        }
        (MathEditNode::Matrix { cells, .. }, _) if cells.iter().all(blank) => {
            whole(&MathEditNode::Placeholder, Start)
        }
        (
            MathEditNode::Derivative {
                partial, var, body, ..
            },
            PathStep::DerivativeOrder,
        ) => Some((
            MathEditNode::Derivative {
                partial: *partial,
                var: var.clone(),
                order: None,
                body: body.clone(),
            },
            vec![PathStep::DerivativeVar],
            End,
        )),
        // `d/dx ▯` keeps the only filled slot.
        (
            MathEditNode::Derivative {
                var, order, body, ..
            },
            PathStep::DerivativeBody,
        ) if blank(body) && order.as_deref().is_none_or(blank) => whole(var, End),
        (MathEditNode::Gradient { vars, body }, PathStep::GradientVar(index)) if vars.len() > 1 => {
            let mut vars = vars.clone();
            vars.remove(*index);
            let (focus, at) = match index.checked_sub(1) {
                Some(previous) => (previous, End),
                None => (0, Start),
            };
            let gradient = MathEditNode::Gradient {
                vars,
                body: body.clone(),
            };
            Some((gradient, vec![PathStep::GradientVar(focus)], at))
        }
        (MathEditNode::Gradient { vars, .. }, PathStep::GradientBody) if vars.len() == 1 => {
            whole(&vars[0], End)
        }
        (
            MathEditNode::Derivative { body, .. }
            | MathEditNode::Integral { body, .. }
            | MathEditNode::BigOperator { body, .. }
            | MathEditNode::Limit { body, .. }
            | MathEditNode::Gradient { body, .. },
            _,
        ) if template_bounds_empty(node) => whole(body, Start),
        _ => None,
    }
}

/// True when `step` is the operand right after an operator that
/// [`join_across_operator`] can remove.
fn is_operator_rhs(node: &MathEditNode, step: &PathStep) -> bool {
    match (node, step) {
        (MathEditNode::Range { next, .. }, PathStep::RangeEnd) => next.is_none(),
        (MathEditNode::Index { indices, .. }, PathStep::IndexArg(_)) => indices.len() == 1,
        (
            _,
            PathStep::BinaryRhs
            | PathStep::FractionDen
            | PathStep::PowerExp
            | PathStep::CompareRhs
            | PathStep::LogicalRhs
            | PathStep::InfixRhs,
        ) => true,
        _ => false,
    }
}

/// Remove the operator between the two operands of `node`.
fn join_across_operator(node: &MathEditNode) -> Option<Survivor> {
    // Stacked operands are whole units, inline ones continue the line.
    const STACKED: u8 = u8::MAX - 1;
    match node {
        MathEditNode::Binary { op, lhs, rhs, .. } => {
            join_operands(lhs, rhs, op.precedence(), *op == BinaryOp::Mul)
        }
        MathEditNode::Fraction { num, den } => join_operands(num, den, STACKED, false),
        MathEditNode::Power { base, exp } => join_operands(base, exp, STACKED, false),
        MathEditNode::Index { target, indices } => {
            join_operands(target, indices.first()?, STACKED, false)
        }
        MathEditNode::Compare { lhs, rhs, .. }
        | MathEditNode::Logical { lhs, rhs, .. }
        | MathEditNode::Infix { lhs, rhs, .. } => join_operands(lhs, rhs, 0, false),
        MathEditNode::Range { start, end, .. } => join_operands(start, end, 0, false),
        _ => None,
    }
}

/// Put `lhs` and `rhs` next to each other after the operator between them, of
/// precedence `level`, was removed.
///
/// Adjacent names and numbers fuse as in text (`a + |b` -> `a|b`); anything
/// else becomes a product, which is how Prime reads adjacent operands. `None`
/// when no single expression can hold both sides, or when that product
/// (`was_product`) is what was there already.
fn join_operands(
    lhs: &MathEditNode,
    rhs: &MathEditNode,
    level: u8,
    was_product: bool,
) -> Option<Survivor> {
    if matches!(rhs, MathEditNode::Placeholder) {
        return Some((lhs.clone(), Vec::new(), CaretAt::End));
    }
    if matches!(lhs, MathEditNode::Placeholder) {
        return Some((rhs.clone(), Vec::new(), CaretAt::Start));
    }
    let is_operand = |node: &MathEditNode| {
        !matches!(
            node,
            MathEditNode::Compare { .. }
                | MathEditNode::Logical { .. }
                | MathEditNode::Range { .. }
                | MathEditNode::Program(_)
                | MathEditNode::StringLit(_)
        )
    };
    if !is_operand(lhs) || !is_operand(rhs) {
        return None;
    }
    let (mut items, mut ops) = (Vec::new(), Vec::new());
    flatten_inline(lhs, level, &mut items, &mut ops);
    let boundary = items.len() - 1;
    let (mut right_items, mut right_ops) = (Vec::new(), Vec::new());
    flatten_inline(rhs, level + 1, &mut right_items, &mut right_ops);
    let (focus, inner, at) = match join_atoms(&items[boundary], &right_items[0]) {
        Some((joined, inner, at)) => {
            items[boundary] = joined;
            right_items.remove(0);
            (boundary, inner, at)
        }
        None if was_product => return None,
        None => {
            ops.push((BinaryOp::Mul, false));
            (boundary + 1, Vec::new(), CaretAt::Start)
        }
    };
    items.append(&mut right_items);
    ops.append(&mut right_ops);
    let (node, mut path) = build_inline(&items, &ops, focus);
    path.extend(inner);
    Some((node, path, at))
}

/// Split an inline operator chain into operands and operators, descending
/// only where the grouping follows from precedence of at least `min`.
fn flatten_inline(
    node: &MathEditNode,
    min: u8,
    items: &mut Vec<MathEditNode>,
    ops: &mut Vec<(BinaryOp, bool)>,
) {
    match node {
        MathEditNode::Binary {
            op,
            lhs,
            rhs,
            line_break,
        } if op.precedence() >= min => {
            flatten_inline(lhs, op.precedence(), items, ops);
            ops.push((*op, *line_break));
            flatten_inline(rhs, op.precedence() + 1, items, ops);
        }
        other => items.push(other.clone()),
    }
}

/// Rebuild a chain from [`flatten_inline`], also returning the path of operand
/// `focus`. `items` always has one element more than `ops`.
fn build_inline(
    items: &[MathEditNode],
    ops: &[(BinaryOp, bool)],
    focus: usize,
) -> (MathEditNode, Vec<PathStep>) {
    // The last operator of the loosest precedence is the root.
    let Some((split, (op, line_break))) = ops
        .iter()
        .enumerate()
        .rev()
        .min_by_key(|(_, (op, _))| op.precedence())
    else {
        return (items[0].clone(), Vec::new());
    };
    let (lhs, lhs_path) = build_inline(&items[..=split], &ops[..split], focus.min(split));
    let (rhs, rhs_path) = build_inline(
        &items[split + 1..],
        &ops[split + 1..],
        focus.saturating_sub(split + 1),
    );
    let (step, tail) = if focus <= split {
        (PathStep::BinaryLhs, lhs_path)
    } else {
        (PathStep::BinaryRhs, rhs_path)
    };
    let mut path = vec![step];
    path.extend(tail);
    let node = MathEditNode::Binary {
        op: *op,
        lhs: Box::new(lhs),
        rhs: Box::new(rhs),
        line_break: *line_break,
    };
    (node, path)
}

/// Fuse the last token of `left` with the first token of `right` when they
/// touch on the page and still read as one token.
fn join_atoms(left: &MathEditNode, right: &MathEditNode) -> Option<Survivor> {
    let nested = |inner: &MathEditNode, step: PathStep| {
        let (node, path, at) = join_atoms(left, inner)?;
        let mut full = vec![step];
        full.extend(path);
        Some((Box::new(node), full, at))
    };
    match (left, right) {
        (MathEditNode::Placeholder, _) => Some((right.clone(), Vec::new(), CaretAt::Start)),
        (_, MathEditNode::Placeholder) => Some((left.clone(), Vec::new(), CaretAt::End)),
        (MathEditNode::Unary { op, operand }, _) => {
            let (node, path, at) = join_atoms(operand, right)?;
            let mut full = vec![PathStep::UnaryOperand];
            full.extend(path);
            let unary = MathEditNode::Unary {
                op: *op,
                operand: Box::new(node),
            };
            Some((unary, full, at))
        }
        (MathEditNode::Token(first), MathEditNode::Token(second)) => {
            let (first, label) = NameLabel::split(first);
            let mut joined = format!("{first}{}", NameLabel::base(second));
            joined.extend(label.or(NameLabel::of(second)).map(NameLabel::mark));
            parse_token_to_expr(&joined)?;
            Some((
                MathEditNode::Token(joined),
                Vec::new(),
                CaretAt::Offset(first.chars().count()),
            ))
        }
        (MathEditNode::Token(_), MathEditNode::Power { base, exp }) => {
            let (base, path, at) = nested(base, PathStep::PowerBase)?;
            let exp = exp.clone();
            Some((MathEditNode::Power { base, exp }, path, at))
        }
        (MathEditNode::Token(_), MathEditNode::Index { target, indices }) => {
            let (target, path, at) = nested(target, PathStep::IndexTarget)?;
            let indices = indices.clone();
            Some((MathEditNode::Index { target, indices }, path, at))
        }
        (MathEditNode::Token(_), MathEditNode::Postfix { op, operand }) => {
            let (operand, path, at) = nested(operand, PathStep::PostfixOperand)?;
            Some((MathEditNode::Postfix { op: *op, operand }, path, at))
        }
        _ => None,
    }
}

fn is_exitable_slot(step: Option<&PathStep>) -> bool {
    matches!(
        step,
        Some(
            PathStep::PowerExp
                | PathStep::FractionDen
                | PathStep::SqrtRadicand
                | PathStep::NthRootRadicand
                | PathStep::ParensInner
                | PathStep::AbsInner
                | PathStep::CallArg(_)
                | PathStep::IndexArg(_)
        )
    )
}

/// Parse pasted linear source as a single expression.
fn parse_fragment(text: &str) -> Option<MathEditNode> {
    match StructEditor::from_source(text).ok()?.stmt {
        MathEditStmt::Bare(MathEditNode::Placeholder) => None,
        MathEditStmt::Bare(node) => Some(node),
        _ => None,
    }
}

/// True for a complete number such as `3`, `.5` or `1e-3`.
fn is_numeric_literal(text: &str) -> bool {
    text.starts_with(|ch: char| ch.is_ascii_digit() || ch == '.') && text.parse::<f64>().is_ok()
}

fn has_exponent(number: &str) -> bool {
    number.contains(['e', 'E'])
}

/// `name` with one more prime, in front of its label.
fn primed(name: &str) -> String {
    let (base, label) = NameLabel::split(name);
    let mut primed = base.to_string();
    primed.push(PRIME_OPERATOR);
    primed.extend(label.map(NameLabel::mark));
    primed
}

/// The digit a superscript character such as `²` stands for.
pub(crate) fn raised_digit(ch: char) -> Option<char> {
    Some(match ch {
        '⁰' => '0',
        '¹' => '1',
        '²' => '2',
        '³' => '3',
        '⁴'..='⁹' => char::from(b'4' + (u32::from(ch) - u32::from('⁴')) as u8),
        _ => return None,
    })
}

/// Write superscript characters outside string literals as powers: `m·s⁻²`
/// becomes `m·s^-2`.
#[must_use]
pub fn raised_digits_as_powers(source: &str) -> Cow<'_, str> {
    if !source.contains(|ch| raised_digit(ch).is_some()) {
        return Cow::Borrowed(source);
    }
    let mut out = String::with_capacity(source.len() + 4);
    let mut in_string = false;
    let mut raised = false;
    let mut chars = source.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '"' {
            in_string = !in_string;
        }
        let digit = if in_string { None } else { raised_digit(ch) };
        let sign = digit.is_none()
            && !in_string
            && matches!(ch, '⁻' | '⁺')
            && chars
                .peek()
                .is_some_and(|&next| raised_digit(next).is_some());
        if (digit.is_some() || sign) && !raised {
            out.push('^');
        }
        raised = digit.is_some() || sign;
        match digit {
            Some(digit) => out.push(digit),
            None if sign && ch == '⁻' => out.push('-'),
            None if sign => {}
            None => out.push(ch),
        }
    }
    Cow::Owned(out)
}

fn insert_char_at(s: &mut String, char_idx: usize, ch: char) {
    let byte_idx = s
        .char_indices()
        .nth(char_idx)
        .map_or(s.len(), |(idx, _)| idx);
    s.insert(byte_idx, ch);
}

fn remove_char_at(s: &mut String, char_idx: usize) {
    if let Some((byte_idx, _)) = s.char_indices().nth(char_idx) {
        s.remove(byte_idx);
    }
}

fn program_node_at<'a>(
    steps: &'a [ProgramStepEdit],
    path: &[ProgramSegment],
) -> Option<&'a MathEditNode> {
    let (segment, rest) = path.split_first()?;
    let ProgramSegment::Step(index) = segment else {
        return None;
    };
    let step = steps.get(*index)?;
    match step {
        ProgramStepEdit::Expr(node) | ProgramStepEdit::Return(node) if rest.is_empty() => {
            Some(node)
        }
        ProgramStepEdit::LocalAssign { target, .. } if matches!(rest, [ProgramSegment::Target]) => {
            Some(target)
        }
        ProgramStepEdit::LocalAssign { expr, .. } if matches!(rest, [ProgramSegment::Expr]) => {
            Some(expr)
        }
        ProgramStepEdit::If { condition, .. } if matches!(rest, [ProgramSegment::Condition]) => {
            Some(condition)
        }
        ProgramStepEdit::If { then_body, .. } if rest.first() == Some(&ProgramSegment::Then) => {
            program_node_at(then_body, &rest[1..])
        }
        ProgramStepEdit::If { branches, .. }
            if matches!(rest.first(), Some(ProgramSegment::Branch(_))) =>
        {
            let ProgramSegment::Branch(branch_index) = rest[0] else {
                return None;
            };
            let branch = branches.get(branch_index)?;
            let tail = &rest[1..];
            match tail {
                [ProgramSegment::Condition] => Some(&branch.condition),
                [ProgramSegment::Body, rest @ ..] => program_node_at(&branch.body, rest),
                _ => None,
            }
        }
        ProgramStepEdit::If {
            else_body: Some(else_body),
            ..
        } if rest.first() == Some(&ProgramSegment::Else) => program_node_at(else_body, &rest[1..]),
        ProgramStepEdit::For { var, .. } if matches!(rest, [ProgramSegment::Var]) => Some(var),
        ProgramStepEdit::For { iterable, .. } if matches!(rest, [ProgramSegment::Iterable]) => {
            Some(iterable)
        }
        ProgramStepEdit::For { body, .. } if rest.first() == Some(&ProgramSegment::Body) => {
            program_node_at(body, &rest[1..])
        }
        ProgramStepEdit::While { condition, .. } if matches!(rest, [ProgramSegment::Condition]) => {
            Some(condition)
        }
        ProgramStepEdit::While { body, .. } if rest.first() == Some(&ProgramSegment::Body) => {
            program_node_at(body, &rest[1..])
        }
        ProgramStepEdit::Try { body, .. } if rest.first() == Some(&ProgramSegment::Body) => {
            program_node_at(body, &rest[1..])
        }
        ProgramStepEdit::Try { on_error, .. } if rest.first() == Some(&ProgramSegment::OnError) => {
            program_node_at(on_error, &rest[1..])
        }
        _ => None,
    }
}

fn program_node_at_mut<'a>(
    steps: &'a mut [ProgramStepEdit],
    path: &[ProgramSegment],
) -> Option<&'a mut MathEditNode> {
    let (segment, rest) = path.split_first()?;
    let ProgramSegment::Step(index) = *segment else {
        return None;
    };
    let step = steps.get_mut(index)?;
    match step {
        ProgramStepEdit::Expr(node) | ProgramStepEdit::Return(node) if rest.is_empty() => {
            Some(node)
        }
        ProgramStepEdit::LocalAssign { target, .. } if matches!(rest, [ProgramSegment::Target]) => {
            Some(target)
        }
        ProgramStepEdit::LocalAssign { expr, .. } if matches!(rest, [ProgramSegment::Expr]) => {
            Some(expr)
        }
        ProgramStepEdit::If { condition, .. } if matches!(rest, [ProgramSegment::Condition]) => {
            Some(condition)
        }
        ProgramStepEdit::If { then_body, .. } if rest.first() == Some(&ProgramSegment::Then) => {
            program_node_at_mut(then_body, &rest[1..])
        }
        ProgramStepEdit::If { branches, .. }
            if matches!(rest.first(), Some(ProgramSegment::Branch(_))) =>
        {
            let ProgramSegment::Branch(branch_index) = rest[0] else {
                return None;
            };
            let branch = branches.get_mut(branch_index)?;
            let tail = &rest[1..];
            match tail {
                [ProgramSegment::Condition] => Some(&mut branch.condition),
                [ProgramSegment::Body, rest @ ..] => program_node_at_mut(&mut branch.body, rest),
                _ => None,
            }
        }
        ProgramStepEdit::If {
            else_body: Some(else_body),
            ..
        } if rest.first() == Some(&ProgramSegment::Else) => {
            program_node_at_mut(else_body, &rest[1..])
        }
        ProgramStepEdit::For { var, .. } if matches!(rest, [ProgramSegment::Var]) => Some(var),
        ProgramStepEdit::For { iterable, .. } if matches!(rest, [ProgramSegment::Iterable]) => {
            Some(iterable)
        }
        ProgramStepEdit::For { body, .. } if rest.first() == Some(&ProgramSegment::Body) => {
            program_node_at_mut(body, &rest[1..])
        }
        ProgramStepEdit::While { condition, .. } if matches!(rest, [ProgramSegment::Condition]) => {
            Some(condition)
        }
        ProgramStepEdit::While { body, .. } if rest.first() == Some(&ProgramSegment::Body) => {
            program_node_at_mut(body, &rest[1..])
        }
        ProgramStepEdit::Try { body, .. } if rest.first() == Some(&ProgramSegment::Body) => {
            program_node_at_mut(body, &rest[1..])
        }
        ProgramStepEdit::Try { on_error, .. } if rest.first() == Some(&ProgramSegment::OnError) => {
            program_node_at_mut(on_error, &rest[1..])
        }
        _ => None,
    }
}

fn get_node_rel<'a>(node: &'a MathEditNode, steps: &[PathStep]) -> Option<&'a MathEditNode> {
    let (step, rest) = match steps.split_first() {
        Some(pair) => pair,
        None => return Some(node),
    };
    let child = match (node, step) {
        (MathEditNode::Unary { operand, .. }, PathStep::UnaryOperand) => operand.as_ref(),
        (MathEditNode::Binary { lhs, .. }, PathStep::BinaryLhs) => lhs.as_ref(),
        (MathEditNode::Binary { rhs, .. }, PathStep::BinaryRhs) => rhs.as_ref(),
        (MathEditNode::Fraction { num, .. }, PathStep::FractionNum) => num.as_ref(),
        (MathEditNode::Fraction { den, .. }, PathStep::FractionDen) => den.as_ref(),
        (MathEditNode::Power { base, .. }, PathStep::PowerBase) => base.as_ref(),
        (MathEditNode::Power { exp, .. }, PathStep::PowerExp) => exp.as_ref(),
        (MathEditNode::Sqrt(rad), PathStep::SqrtRadicand) => rad.as_ref(),
        (MathEditNode::NthRoot { index, .. }, PathStep::NthRootIndex) => index.as_ref(),
        (MathEditNode::NthRoot { radicand, .. }, PathStep::NthRootRadicand) => radicand.as_ref(),
        (MathEditNode::Parens(inner), PathStep::ParensInner) => inner.as_ref(),
        (MathEditNode::Abs(inner), PathStep::AbsInner) => inner.as_ref(),
        (MathEditNode::Call { args, .. }, PathStep::CallArg(i)) => args.get(*i)?,
        (MathEditNode::Index { target, .. }, PathStep::IndexTarget) => target.as_ref(),
        (MathEditNode::Index { indices, .. }, PathStep::IndexArg(i)) => indices.get(*i)?,
        (MathEditNode::Matrix { cols, cells, .. }, PathStep::MatrixCell { row, col }) => {
            if col >= cols {
                return None;
            }
            cells.get(row.checked_mul(*cols)?.checked_add(*col)?)?
        }
        (MathEditNode::Compare { lhs, .. }, PathStep::CompareLhs) => lhs.as_ref(),
        (MathEditNode::Compare { rhs, .. }, PathStep::CompareRhs) => rhs.as_ref(),
        (MathEditNode::Logical { lhs, .. }, PathStep::LogicalLhs) => lhs.as_ref(),
        (MathEditNode::Logical { rhs, .. }, PathStep::LogicalRhs) => rhs.as_ref(),
        (MathEditNode::Range { start, .. }, PathStep::RangeStart) => start.as_ref(),
        (MathEditNode::Range { next: Some(n), .. }, PathStep::RangeNext) => n.as_ref(),
        (MathEditNode::Range { end, .. }, PathStep::RangeEnd) => end.as_ref(),
        (MathEditNode::Postfix { operand, .. }, PathStep::PostfixOperand) => operand.as_ref(),
        (MathEditNode::Infix { lhs, .. }, PathStep::InfixLhs) => lhs.as_ref(),
        (MathEditNode::Infix { rhs, .. }, PathStep::InfixRhs) => rhs.as_ref(),
        (MathEditNode::Derivative { var, .. }, PathStep::DerivativeVar) => var.as_ref(),
        (
            MathEditNode::Derivative {
                order: Some(order), ..
            },
            PathStep::DerivativeOrder,
        ) => order.as_ref(),
        (MathEditNode::Derivative { body, .. }, PathStep::DerivativeBody) => body.as_ref(),
        (MathEditNode::Integral { var, .. }, PathStep::IntegralVar) => var.as_ref(),
        (MathEditNode::Integral { lower, .. }, PathStep::IntegralLower) => lower.as_ref(),
        (MathEditNode::Integral { upper, .. }, PathStep::IntegralUpper) => upper.as_ref(),
        (MathEditNode::Integral { body, .. }, PathStep::IntegralBody) => body.as_ref(),
        (MathEditNode::BigOperator { var, .. }, PathStep::BigOpVar) => var.as_ref(),
        (MathEditNode::BigOperator { lower, .. }, PathStep::BigOpLower) => lower.as_ref(),
        (
            MathEditNode::BigOperator {
                upper: Some(upper), ..
            },
            PathStep::BigOpUpper,
        ) => upper.as_ref(),
        (MathEditNode::BigOperator { body, .. }, PathStep::BigOpBody) => body.as_ref(),
        (MathEditNode::Limit { var, .. }, PathStep::LimitVar) => var.as_ref(),
        (MathEditNode::Limit { target, .. }, PathStep::LimitTarget) => target.as_ref(),
        (MathEditNode::Limit { body, .. }, PathStep::LimitBody) => body.as_ref(),
        (MathEditNode::Gradient { vars, .. }, PathStep::GradientVar(i)) => vars.get(*i)?,
        (MathEditNode::Gradient { body, .. }, PathStep::GradientBody) => body.as_ref(),
        (MathEditNode::Program(steps), PathStep::Program(program_path)) => {
            program_node_at(steps, &program_path.0)?
        }
        _ => return None,
    };
    get_node_rel(child, rest)
}

fn get_node_rel_mut<'a>(
    node: &'a mut MathEditNode,
    steps: &[PathStep],
) -> Option<&'a mut MathEditNode> {
    let (step, rest) = match steps.split_first() {
        Some(pair) => pair,
        None => return Some(node),
    };
    let child = match (node, step) {
        (MathEditNode::Unary { operand, .. }, PathStep::UnaryOperand) => operand.as_mut(),
        (MathEditNode::Binary { lhs, .. }, PathStep::BinaryLhs) => lhs.as_mut(),
        (MathEditNode::Binary { rhs, .. }, PathStep::BinaryRhs) => rhs.as_mut(),
        (MathEditNode::Fraction { num, .. }, PathStep::FractionNum) => num.as_mut(),
        (MathEditNode::Fraction { den, .. }, PathStep::FractionDen) => den.as_mut(),
        (MathEditNode::Power { base, .. }, PathStep::PowerBase) => base.as_mut(),
        (MathEditNode::Power { exp, .. }, PathStep::PowerExp) => exp.as_mut(),
        (MathEditNode::Sqrt(rad), PathStep::SqrtRadicand) => rad.as_mut(),
        (MathEditNode::NthRoot { index, .. }, PathStep::NthRootIndex) => index.as_mut(),
        (MathEditNode::NthRoot { radicand, .. }, PathStep::NthRootRadicand) => radicand.as_mut(),
        (MathEditNode::Parens(inner), PathStep::ParensInner) => inner.as_mut(),
        (MathEditNode::Abs(inner), PathStep::AbsInner) => inner.as_mut(),
        (MathEditNode::Call { args, .. }, PathStep::CallArg(i)) => args.get_mut(*i)?,
        (MathEditNode::Index { target, .. }, PathStep::IndexTarget) => target.as_mut(),
        (MathEditNode::Index { indices, .. }, PathStep::IndexArg(i)) => indices.get_mut(*i)?,
        (MathEditNode::Matrix { cols, cells, .. }, PathStep::MatrixCell { row, col }) => {
            if col >= cols {
                return None;
            }
            cells.get_mut(row.checked_mul(*cols)?.checked_add(*col)?)?
        }
        (MathEditNode::Compare { lhs, .. }, PathStep::CompareLhs) => lhs.as_mut(),
        (MathEditNode::Compare { rhs, .. }, PathStep::CompareRhs) => rhs.as_mut(),
        (MathEditNode::Logical { lhs, .. }, PathStep::LogicalLhs) => lhs.as_mut(),
        (MathEditNode::Logical { rhs, .. }, PathStep::LogicalRhs) => rhs.as_mut(),
        (MathEditNode::Range { start, .. }, PathStep::RangeStart) => start.as_mut(),
        (MathEditNode::Range { next: Some(n), .. }, PathStep::RangeNext) => n.as_mut(),
        (MathEditNode::Range { end, .. }, PathStep::RangeEnd) => end.as_mut(),
        (MathEditNode::Postfix { operand, .. }, PathStep::PostfixOperand) => operand.as_mut(),
        (MathEditNode::Infix { lhs, .. }, PathStep::InfixLhs) => lhs.as_mut(),
        (MathEditNode::Infix { rhs, .. }, PathStep::InfixRhs) => rhs.as_mut(),
        (MathEditNode::Derivative { var, .. }, PathStep::DerivativeVar) => var.as_mut(),
        (
            MathEditNode::Derivative {
                order: Some(order), ..
            },
            PathStep::DerivativeOrder,
        ) => order.as_mut(),
        (MathEditNode::Derivative { body, .. }, PathStep::DerivativeBody) => body.as_mut(),
        (MathEditNode::Integral { var, .. }, PathStep::IntegralVar) => var.as_mut(),
        (MathEditNode::Integral { lower, .. }, PathStep::IntegralLower) => lower.as_mut(),
        (MathEditNode::Integral { upper, .. }, PathStep::IntegralUpper) => upper.as_mut(),
        (MathEditNode::Integral { body, .. }, PathStep::IntegralBody) => body.as_mut(),
        (MathEditNode::BigOperator { var, .. }, PathStep::BigOpVar) => var.as_mut(),
        (MathEditNode::BigOperator { lower, .. }, PathStep::BigOpLower) => lower.as_mut(),
        (
            MathEditNode::BigOperator {
                upper: Some(upper), ..
            },
            PathStep::BigOpUpper,
        ) => upper.as_mut(),
        (MathEditNode::BigOperator { body, .. }, PathStep::BigOpBody) => body.as_mut(),
        (MathEditNode::Limit { var, .. }, PathStep::LimitVar) => var.as_mut(),
        (MathEditNode::Limit { target, .. }, PathStep::LimitTarget) => target.as_mut(),
        (MathEditNode::Limit { body, .. }, PathStep::LimitBody) => body.as_mut(),
        (MathEditNode::Gradient { vars, .. }, PathStep::GradientVar(i)) => vars.get_mut(*i)?,
        (MathEditNode::Gradient { body, .. }, PathStep::GradientBody) => body.as_mut(),
        (MathEditNode::Program(steps), PathStep::Program(program_path)) => {
            program_node_at_mut(steps, &program_path.0)?
        }
        _ => return None,
    };
    get_node_rel_mut(child, rest)
}

fn collect_program_visual_lines(
    steps: &[ProgramStepEdit],
    base: &ProgramPath,
    program_node_path: &NodePath,
    out: &mut Vec<Vec<NodePath>>,
) {
    for (index, step) in steps.iter().enumerate() {
        let step_path = base.with(ProgramSegment::Step(index));
        let path_for =
            |program_path: ProgramPath| program_node_path.with(PathStep::Program(program_path));
        match step {
            ProgramStepEdit::Expr(node) | ProgramStepEdit::Return(node) => {
                let mut line = Vec::new();
                collect_leaves(node, &path_for(step_path), &mut line);
                out.push(line);
            }
            ProgramStepEdit::LocalAssign { target, expr } => {
                let mut line = Vec::new();
                collect_leaves(
                    target,
                    &path_for(step_path.with(ProgramSegment::Target)),
                    &mut line,
                );
                collect_leaves(
                    expr,
                    &path_for(step_path.with(ProgramSegment::Expr)),
                    &mut line,
                );
                out.push(line);
            }
            ProgramStepEdit::If {
                condition,
                then_body,
                branches,
                else_body,
            } => {
                let mut line = Vec::new();
                collect_leaves(
                    condition,
                    &path_for(step_path.with(ProgramSegment::Condition)),
                    &mut line,
                );
                out.push(line);
                collect_program_visual_lines(
                    then_body,
                    &step_path.with(ProgramSegment::Then),
                    program_node_path,
                    out,
                );
                for (branch_index, branch) in branches.iter().enumerate() {
                    let branch_path = step_path.with(ProgramSegment::Branch(branch_index));
                    let mut line = Vec::new();
                    collect_leaves(
                        &branch.condition,
                        &path_for(branch_path.with(ProgramSegment::Condition)),
                        &mut line,
                    );
                    out.push(line);
                    collect_program_visual_lines(
                        &branch.body,
                        &branch_path.with(ProgramSegment::Body),
                        program_node_path,
                        out,
                    );
                }
                if let Some(body) = else_body {
                    collect_program_visual_lines(
                        body,
                        &step_path.with(ProgramSegment::Else),
                        program_node_path,
                        out,
                    );
                }
            }
            ProgramStepEdit::For {
                var,
                iterable,
                body,
            } => {
                let mut line = Vec::new();
                collect_leaves(
                    var,
                    &path_for(step_path.with(ProgramSegment::Var)),
                    &mut line,
                );
                collect_leaves(
                    iterable,
                    &path_for(step_path.with(ProgramSegment::Iterable)),
                    &mut line,
                );
                out.push(line);
                collect_program_visual_lines(
                    body,
                    &step_path.with(ProgramSegment::Body),
                    program_node_path,
                    out,
                );
            }
            ProgramStepEdit::While { condition, body } => {
                let mut line = Vec::new();
                collect_leaves(
                    condition,
                    &path_for(step_path.with(ProgramSegment::Condition)),
                    &mut line,
                );
                out.push(line);
                collect_program_visual_lines(
                    body,
                    &step_path.with(ProgramSegment::Body),
                    program_node_path,
                    out,
                );
            }
            ProgramStepEdit::Try { body, on_error } => {
                collect_program_visual_lines(
                    body,
                    &step_path.with(ProgramSegment::Body),
                    program_node_path,
                    out,
                );
                collect_program_visual_lines(
                    on_error,
                    &step_path.with(ProgramSegment::OnError),
                    program_node_path,
                    out,
                );
            }
            ProgramStepEdit::Break | ProgramStepEdit::Continue => {}
        }
    }
}

fn collect_program_leaves(
    steps: &[ProgramStepEdit],
    base: &ProgramPath,
    root_path: &NodePath,
    out: &mut Vec<NodePath>,
) {
    for (index, step) in steps.iter().enumerate() {
        let step_path = base.with(ProgramSegment::Step(index));
        let path_for = |program_path: ProgramPath| root_path.with(PathStep::Program(program_path));
        match step {
            ProgramStepEdit::Expr(node) | ProgramStepEdit::Return(node) => {
                collect_leaves(node, &path_for(step_path), out);
            }
            ProgramStepEdit::LocalAssign { target, expr } => {
                collect_leaves(
                    target,
                    &path_for(step_path.with(ProgramSegment::Target)),
                    out,
                );
                collect_leaves(expr, &path_for(step_path.with(ProgramSegment::Expr)), out);
            }
            ProgramStepEdit::If {
                condition,
                then_body,
                branches,
                else_body,
            } => {
                collect_leaves(
                    condition,
                    &path_for(step_path.with(ProgramSegment::Condition)),
                    out,
                );
                collect_program_leaves(
                    then_body,
                    &step_path.with(ProgramSegment::Then),
                    root_path,
                    out,
                );
                for (branch_index, branch) in branches.iter().enumerate() {
                    let branch_path = step_path.with(ProgramSegment::Branch(branch_index));
                    collect_leaves(
                        &branch.condition,
                        &path_for(branch_path.with(ProgramSegment::Condition)),
                        out,
                    );
                    collect_program_leaves(
                        &branch.body,
                        &branch_path.with(ProgramSegment::Body),
                        root_path,
                        out,
                    );
                }
                if let Some(body) = else_body {
                    collect_program_leaves(
                        body,
                        &step_path.with(ProgramSegment::Else),
                        root_path,
                        out,
                    );
                }
            }
            ProgramStepEdit::For {
                var,
                iterable,
                body,
            } => {
                collect_leaves(var, &path_for(step_path.with(ProgramSegment::Var)), out);
                collect_leaves(
                    iterable,
                    &path_for(step_path.with(ProgramSegment::Iterable)),
                    out,
                );
                collect_program_leaves(body, &step_path.with(ProgramSegment::Body), root_path, out);
            }
            ProgramStepEdit::While { condition, body } => {
                collect_leaves(
                    condition,
                    &path_for(step_path.with(ProgramSegment::Condition)),
                    out,
                );
                collect_program_leaves(body, &step_path.with(ProgramSegment::Body), root_path, out);
            }
            ProgramStepEdit::Try { body, on_error } => {
                collect_program_leaves(body, &step_path.with(ProgramSegment::Body), root_path, out);
                collect_program_leaves(
                    on_error,
                    &step_path.with(ProgramSegment::OnError),
                    root_path,
                    out,
                );
            }
            ProgramStepEdit::Break | ProgramStepEdit::Continue => {}
        }
    }
}

fn collect_leaves(node: &MathEditNode, path: &NodePath, out: &mut Vec<NodePath>) {
    match node {
        MathEditNode::Placeholder | MathEditNode::Token(_) | MathEditNode::StringLit(_) => {
            out.push(path.clone());
        }
        MathEditNode::Unary { operand, .. } => {
            collect_leaves(operand, &path.with(PathStep::UnaryOperand), out);
        }
        MathEditNode::Binary { lhs, rhs, .. } => {
            collect_leaves(lhs, &path.with(PathStep::BinaryLhs), out);
            collect_leaves(rhs, &path.with(PathStep::BinaryRhs), out);
        }
        MathEditNode::Fraction { num, den } => {
            collect_leaves(num, &path.with(PathStep::FractionNum), out);
            collect_leaves(den, &path.with(PathStep::FractionDen), out);
        }
        MathEditNode::Power { base, exp } => {
            collect_leaves(base, &path.with(PathStep::PowerBase), out);
            collect_leaves(exp, &path.with(PathStep::PowerExp), out);
        }
        MathEditNode::Sqrt(rad) => {
            collect_leaves(rad, &path.with(PathStep::SqrtRadicand), out);
        }
        MathEditNode::NthRoot { index, radicand } => {
            collect_leaves(index, &path.with(PathStep::NthRootIndex), out);
            collect_leaves(radicand, &path.with(PathStep::NthRootRadicand), out);
        }
        MathEditNode::Parens(inner) => {
            collect_leaves(inner, &path.with(PathStep::ParensInner), out);
        }
        MathEditNode::Abs(inner) => {
            collect_leaves(inner, &path.with(PathStep::AbsInner), out);
        }
        MathEditNode::Call { args, .. } => {
            for (i, arg) in args.iter().enumerate() {
                collect_leaves(arg, &path.with(PathStep::CallArg(i)), out);
            }
        }
        MathEditNode::Index { target, indices } => {
            collect_leaves(target, &path.with(PathStep::IndexTarget), out);
            for (i, idx) in indices.iter().enumerate() {
                collect_leaves(idx, &path.with(PathStep::IndexArg(i)), out);
            }
        }
        MathEditNode::Matrix { rows, cols, cells } => {
            for r in 0..*rows {
                for c in 0..*cols {
                    if let Some(cell) = cells.get(r * *cols + c) {
                        collect_leaves(
                            cell,
                            &path.with(PathStep::MatrixCell { row: r, col: c }),
                            out,
                        );
                    }
                }
            }
        }
        MathEditNode::Compare { lhs, rhs, .. } => {
            collect_leaves(lhs, &path.with(PathStep::CompareLhs), out);
            collect_leaves(rhs, &path.with(PathStep::CompareRhs), out);
        }
        MathEditNode::Logical { lhs, rhs, .. } => {
            collect_leaves(lhs, &path.with(PathStep::LogicalLhs), out);
            collect_leaves(rhs, &path.with(PathStep::LogicalRhs), out);
        }
        MathEditNode::Range { start, next, end } => {
            collect_leaves(start, &path.with(PathStep::RangeStart), out);
            if let Some(n) = next {
                collect_leaves(n, &path.with(PathStep::RangeNext), out);
            }
            collect_leaves(end, &path.with(PathStep::RangeEnd), out);
        }
        MathEditNode::Postfix { operand, .. } => {
            collect_leaves(operand, &path.with(PathStep::PostfixOperand), out);
        }
        MathEditNode::Infix { lhs, rhs, .. } => {
            collect_leaves(lhs, &path.with(PathStep::InfixLhs), out);
            collect_leaves(rhs, &path.with(PathStep::InfixRhs), out);
        }
        MathEditNode::Derivative {
            var, order, body, ..
        } => {
            collect_leaves(var, &path.with(PathStep::DerivativeVar), out);
            if let Some(order) = order {
                collect_leaves(order, &path.with(PathStep::DerivativeOrder), out);
            }
            collect_leaves(body, &path.with(PathStep::DerivativeBody), out);
        }
        MathEditNode::Integral {
            var,
            lower,
            upper,
            body,
        } => {
            collect_leaves(lower, &path.with(PathStep::IntegralLower), out);
            collect_leaves(upper, &path.with(PathStep::IntegralUpper), out);
            collect_leaves(body, &path.with(PathStep::IntegralBody), out);
            collect_leaves(var, &path.with(PathStep::IntegralVar), out);
        }
        MathEditNode::BigOperator {
            var,
            lower,
            upper,
            body,
            ..
        } => {
            collect_leaves(var, &path.with(PathStep::BigOpVar), out);
            collect_leaves(lower, &path.with(PathStep::BigOpLower), out);
            if let Some(upper) = upper {
                collect_leaves(upper, &path.with(PathStep::BigOpUpper), out);
            }
            collect_leaves(body, &path.with(PathStep::BigOpBody), out);
        }
        MathEditNode::Limit {
            var, target, body, ..
        } => {
            collect_leaves(var, &path.with(PathStep::LimitVar), out);
            collect_leaves(target, &path.with(PathStep::LimitTarget), out);
            collect_leaves(body, &path.with(PathStep::LimitBody), out);
        }
        MathEditNode::Gradient { vars, body } => {
            for (i, var) in vars.iter().enumerate() {
                collect_leaves(var, &path.with(PathStep::GradientVar(i)), out);
            }
            collect_leaves(body, &path.with(PathStep::GradientBody), out);
        }
        MathEditNode::Program(steps) => {
            collect_program_leaves(steps, &ProgramPath::new(), path, out);
        }
    }
}

fn nearest_caret_offset(
    text: &str,
    rel_x: f32,
    font_size: f32,
    style: TextStyle,
    shaper: &dyn TextShaper,
) -> usize {
    let char_count = text.chars().count();
    let mut best_idx = 0usize;
    let mut best_dist = rel_x.abs();
    let mut prefix = String::new();
    for (i, ch) in text.chars().enumerate() {
        prefix.push(ch);
        let w = shaper.measure(&prefix, font_size, style).width.0;
        let dist = (w - rel_x).abs();
        if dist <= best_dist {
            best_dist = dist;
            best_idx = i + 1;
        }
    }
    best_idx.min(char_count)
}

// ---------------------------------------------------------------------------
// 2D Layout & SlotMap construction
// ---------------------------------------------------------------------------

struct AnnotatedBox {
    layout: LayoutBox,
    path: Option<NodePath>,
    font_size: f32,
    is_leaf: bool,
    children: Vec<(Point, AnnotatedBox)>,
}

#[derive(Clone, Copy)]
struct LayoutCtx<'a> {
    style: &'a LayoutStyle,
    shaper: &'a dyn TextShaper,
    is_unit: Option<&'a dyn Fn(&str) -> bool>,
}

impl<'a> LayoutCtx<'a> {
    fn with_style(&'a self, style: &'a LayoutStyle) -> LayoutCtx<'a> {
        LayoutCtx {
            style,
            shaper: self.shaper,
            is_unit: self.is_unit,
        }
    }
}

fn collect_slots(origin: Point, node: &AnnotatedBox, out: &mut Vec<SlotEntry>) {
    let metrics = node.layout.metrics();
    if let Some(path) = &node.path {
        out.push(SlotEntry {
            path: path.clone(),
            rect: Rect::new(origin.x, origin.y, metrics.width.0, metrics.height.0),
            baseline: origin.y + metrics.baseline.0,
            font_size: node.font_size,
            is_leaf: node.is_leaf,
        });
    }
    for (offset, child) in &node.children {
        collect_slots(
            Point {
                x: origin.x + offset.x,
                y: origin.y + offset.y,
            },
            child,
            out,
        );
    }
}

fn make_text_annotated(
    text: impl Into<String>,
    font_size: f32,
    style: TextStyle,
    shaper: &dyn TextShaper,
    path: Option<NodePath>,
    is_leaf: bool,
) -> AnnotatedBox {
    let mut text = text.into();
    let (visible, label) = NameLabel::split(&text);
    if label.is_some() {
        text.truncate(visible.len());
    }
    let font_size = if font_size.is_finite() {
        font_size.max(0.0)
    } else {
        0.0
    };
    let raw = shaper.measure(&text, font_size, style);
    let metrics = normalize_metrics(raw);
    AnnotatedBox {
        layout: LayoutBox::Text(Text {
            label,
            metrics,
            text: text.into(),
            font_size,
            style,
            muted: false,
            rotation_deg: 0.0,
            source: None,
        }),
        path,
        font_size,
        is_leaf,
        children: Vec::new(),
    }
}

fn make_row_annotated(
    items: Vec<AnnotatedBox>,
    gap: f32,
    font_size: f32,
    path: Option<NodePath>,
) -> AnnotatedBox {
    let gap = non_neg(gap);
    let mut width = gap * items.len().saturating_sub(1) as f32;
    let mut ascent = 0.0_f32;
    let mut descent = 0.0_f32;
    for item in &items {
        let m = item.layout.metrics();
        width += m.width.0;
        ascent = ascent.max(m.baseline.0);
        descent = descent.max((m.height.0 - m.baseline.0).max(0.0));
    }
    let metrics = normalize_metrics(Metrics::new(
        Width(width),
        Height(ascent + descent),
        Baseline(ascent),
    ));

    let mut placements = Vec::with_capacity(items.len());
    let mut layout_children = Vec::with_capacity(items.len());
    let mut x = 0.0_f32;
    for item in items {
        let m = item.layout.metrics();
        let y = ascent - m.baseline.0;
        layout_children.push(item.layout.clone());
        placements.push((Point { x, y }, item));
        x += m.width.0 + gap;
    }

    AnnotatedBox {
        layout: LayoutBox::Row(Row {
            metrics,
            children: layout_children,
            gap: Width(gap),
        }),
        path,
        font_size,
        is_leaf: false,
        children: placements,
    }
}

/// A symbolic modifier as it is inserted, and the box to fill in first.
fn symbolic_modifier_node(name: &str) -> (MathEditNode, Option<PathStep>) {
    match name {
        "generated" | "nfact" | "ofact" => (
            MathEditNode::Compare {
                op: CompareOp::Eq,
                lhs: Box::new(MathEditNode::Token(name.to_string())),
                rhs: Box::new(MathEditNode::Placeholder),
            },
            Some(PathStep::CompareRhs),
        ),
        "RealRange" => (
            MathEditNode::Call {
                name: name.to_string(),
                args: vec![MathEditNode::Placeholder; 2],
            },
            Some(PathStep::CallArg(0)),
        ),
        _ => (MathEditNode::Token(name.to_string()), None),
    }
}

fn symbolic_keyword_accepts_arguments(name: &str) -> bool {
    matches!(
        name.trim(),
        "collect"
            | "coeffs"
            | "substitute"
            | "parfrac"
            | "combine"
            | "float"
            | "explicit"
            | "assume"
            | "solve"
            | "series"
            | "limit"
            | "rewrite"
            | "confrac"
            | "laplace"
            | "invlaplace"
            | "fourier"
            | "invfourier"
            | "ztrans"
            | "invztrans"
            | "decomp"
            | "using"
            | "coeff"
            | "generated"
            | "nfact"
            | "ofact"
            | "power"
    )
}

fn script_style(style: &LayoutStyle) -> LayoutStyle {
    let mut s = style.clone();
    s.font_size = non_neg(style.font_size * style.script_scale);
    s
}

fn make_delimiter_annotated(
    glyph: &str,
    inner: Metrics,
    style: &LayoutStyle,
    shaper: &dyn TextShaper,
) -> AnnotatedBox {
    let font_size = non_neg(style.font_size);
    let raw = normalize_metrics(shaper.measure(glyph, font_size, TextStyle::NORMAL));
    let final_height = raw.height.0.max(non_neg(inner.height.0));
    let final_baseline = if final_height > 0.0 {
        // Centre the delimiter on its content; a one-row matrix sits on the
        // math axis, so its bracket must not hang from the text baseline.
        if non_neg(inner.height.0) > 0.0 {
            let slack = (final_height - non_neg(inner.height.0)) * 0.5;
            (non_neg(inner.baseline.0) + slack).clamp(0.0, final_height)
        } else {
            non_neg(raw.baseline.0).clamp(0.0, final_height)
        }
    } else {
        0.0
    };
    AnnotatedBox {
        layout: LayoutBox::Text(Text {
            label: None,
            metrics: normalize_metrics(Metrics::new(
                Width(non_neg(raw.width.0)),
                Height(final_height),
                Baseline(final_baseline),
            )),
            text: glyph.into(),
            font_size,
            style: TextStyle::NORMAL,
            muted: false,
            rotation_deg: 0.0,
            source: None,
        }),
        path: None,
        font_size,
        is_leaf: false,
        children: Vec::new(),
    }
}

fn wrap_delimiters(
    inner: AnnotatedBox,
    open: &str,
    close: &str,
    ctx: &LayoutCtx<'_>,
    path: Option<NodePath>,
) -> AnnotatedBox {
    let inner_metrics = inner.layout.metrics();
    let open_box = make_delimiter_annotated(open, inner_metrics, ctx.style, ctx.shaper);
    let close_box = make_delimiter_annotated(close, inner_metrics, ctx.style, ctx.shaper);
    make_row_annotated(
        vec![open_box, inner, close_box],
        0.0,
        ctx.style.font_size,
        path,
    )
}

fn superscript_annotated(
    base: AnnotatedBox,
    script: AnnotatedBox,
    style: &LayoutStyle,
    path: Option<NodePath>,
) -> AnnotatedBox {
    let sup_layout = layout_superscript(base.layout.clone(), script.layout.clone(), style);
    let LayoutBox::Superscript(ref sup) = sup_layout else {
        unreachable!();
    };
    let base_m = base.layout.metrics();
    let script_m = script.layout.metrics();
    let composite_baseline = non_neg(sup.metrics.baseline.0);
    let base_y = composite_baseline - non_neg(base_m.baseline.0);
    let script_y = (composite_baseline - non_neg(sup.shift.0)) - non_neg(script_m.baseline.0);
    let script_x = non_neg(base_m.width.0) + non_neg(sup.gap.0);
    AnnotatedBox {
        layout: sup_layout,
        path,
        font_size: style.font_size,
        is_leaf: false,
        children: vec![
            (Point { x: 0.0, y: base_y }, base),
            (
                Point {
                    x: script_x,
                    y: script_y,
                },
                script,
            ),
        ],
    }
}

fn accent_annotated(
    child: AnnotatedBox,
    kind: AccentKind,
    ctx: &LayoutCtx<'_>,
    path: Option<NodePath>,
) -> AnnotatedBox {
    let style = ctx.style;
    let metrics = child.layout.metrics();
    let clearance = non_neg(style.font_size * 0.08);
    let rule_thickness = non_neg(style.font_size * 0.06);
    let accent_height = clearance + rule_thickness;
    let height = accent_height + metrics.height.0;
    let baseline = accent_height + metrics.baseline.0;
    let layout = LayoutBox::Accent(Accent {
        metrics: normalize_metrics(Metrics::new(
            Width(metrics.width.0),
            Height(height),
            Baseline(baseline),
        )),
        child: std::boxed::Box::new(child.layout.clone()),
        kind,
        clearance: Height(clearance),
        rule_thickness: Height(rule_thickness),
    });
    AnnotatedBox {
        layout,
        path,
        font_size: style.font_size,
        is_leaf: false,
        children: vec![(
            Point {
                x: 0.0,
                y: accent_height,
            },
            child,
        )],
    }
}

fn big_operator_annotated(
    glyph: &str,
    upper: Option<AnnotatedBox>,
    lower: Option<AnnotatedBox>,
    body: AnnotatedBox,
    ctx: &LayoutCtx<'_>,
    path: Option<NodePath>,
) -> AnnotatedBox {
    let style = ctx.style;
    let symbol_box = make_text_annotated(
        glyph,
        style.font_size * 1.9,
        TextStyle::NORMAL,
        ctx.shaper,
        None,
        false,
    );
    let limit_gap = non_neg(style.font_size * 0.06);
    let gap = non_neg(style.font_size * 0.16);
    let sym_m = symbol_box.layout.metrics();
    let upper_m = upper.as_ref().map(|boxed| boxed.layout.metrics());
    let lower_m = lower.as_ref().map(|boxed| boxed.layout.metrics());
    let stack_width = sym_m
        .width
        .0
        .max(upper_m.map_or(0.0, |m| m.width.0))
        .max(lower_m.map_or(0.0, |m| m.width.0));
    let mut stack_height = sym_m.height.0;
    if let Some(metrics) = upper_m {
        stack_height += limit_gap + metrics.height.0;
    }
    if let Some(metrics) = lower_m {
        stack_height += limit_gap + metrics.height.0;
    }
    let body_m = body.layout.metrics();
    let height = stack_height.max(body_m.height.0);
    let width = stack_width + gap + body_m.width.0;
    let body_top = (height - body_m.height.0) / 2.0;
    let baseline = body_top + body_m.baseline.0;

    let mut placements = Vec::new();
    let mut stack_y = (height - stack_height).max(0.0) / 2.0;
    if let Some(upper_box) = upper {
        let m = upper_box.layout.metrics();
        let x = (stack_width - m.width.0).max(0.0) / 2.0;
        placements.push((Point { x, y: stack_y }, upper_box));
        stack_y += m.height.0 + limit_gap;
    }
    let symbol_x = (stack_width - sym_m.width.0).max(0.0) / 2.0;
    placements.push((
        Point {
            x: symbol_x,
            y: stack_y,
        },
        symbol_box,
    ));
    stack_y += sym_m.height.0;
    if let Some(lower_box) = lower {
        stack_y += limit_gap;
        let m = lower_box.layout.metrics();
        let x = (stack_width - m.width.0).max(0.0) / 2.0;
        placements.push((Point { x, y: stack_y }, lower_box));
    }
    placements.push((
        Point {
            x: stack_width + gap,
            y: body_top,
        },
        body,
    ));

    // Rebuild the operator layout after consuming the child boxes.
    let mut layout_children = Vec::new();
    let mut rewritten = Vec::new();
    for (offset, child) in placements {
        layout_children.push(child.layout.clone());
        rewritten.push((offset, child));
    }
    // Reconstruct the optional upper/lower layouts from the placed children by
    // computing them from the original node order: placements are upper?,
    // symbol, lower?, body. We instead build the final layout using the
    // collected layouts below.
    let mut index = 0;
    let upper_layout_box = if upper_m.is_some() {
        let layout = std::boxed::Box::new(layout_children[index].clone());
        index += 1;
        Some(layout)
    } else {
        None
    };
    let symbol_layout_box = {
        let layout = std::boxed::Box::new(layout_children[index].clone());
        index += 1;
        layout
    };
    let lower_layout_box = if lower_m.is_some() {
        let layout = std::boxed::Box::new(layout_children[index].clone());
        index += 1;
        Some(layout)
    } else {
        None
    };
    let body_layout_box = std::boxed::Box::new(layout_children[index].clone());
    AnnotatedBox {
        layout: LayoutBox::BigOperator(BigOperatorBox {
            metrics: normalize_metrics(Metrics::new(
                Width(width),
                Height(height),
                Baseline(baseline),
            )),
            symbol: symbol_layout_box,
            upper: upper_layout_box,
            lower: lower_layout_box,
            body: body_layout_box,
            limit_gap: Height(limit_gap),
            gap: Width(gap),
        }),
        path,
        font_size: style.font_size,
        is_leaf: false,
        children: rewritten,
    }
}

fn keyword_text(ctx: &LayoutCtx<'_>, text: &str) -> AnnotatedBox {
    make_text_annotated(
        text,
        ctx.style.font_size,
        TextStyle::NORMAL,
        ctx.shaper,
        None,
        false,
    )
}

struct ProgramAnnotatedLine {
    indent: usize,
    content: AnnotatedBox,
}

fn layout_program_lines(
    steps: &[ProgramStepEdit],
    indent: usize,
    base: &ProgramPath,
    program_path: &NodePath,
    ctx: &LayoutCtx<'_>,
    out: &mut Vec<ProgramAnnotatedLine>,
) {
    let gap = ctx.style.font_size * ctx.style.operator_gap;
    for (index, step) in steps.iter().enumerate() {
        let step_path = base.with(ProgramSegment::Step(index));
        let path_for = |program_path_segment: ProgramPath| {
            program_path.with(PathStep::Program(program_path_segment))
        };
        match step {
            ProgramStepEdit::Expr(node) => {
                let content = layout_node(node, &path_for(step_path), ctx);
                out.push(ProgramAnnotatedLine { indent, content });
            }
            ProgramStepEdit::Return(node) => {
                let kw = keyword_text(ctx, "return");
                let expr = layout_node(node, &path_for(step_path), ctx);
                let content = make_row_annotated(vec![kw, expr], gap, ctx.style.font_size, None);
                out.push(ProgramAnnotatedLine { indent, content });
            }
            ProgramStepEdit::LocalAssign { target, expr } => {
                let target_box = layout_node(
                    target,
                    &path_for(step_path.with(ProgramSegment::Target)),
                    ctx,
                );
                let arrow = make_text_annotated(
                    "←",
                    ctx.style.font_size,
                    TextStyle::NORMAL,
                    ctx.shaper,
                    None,
                    false,
                );
                let expr_box =
                    layout_node(expr, &path_for(step_path.with(ProgramSegment::Expr)), ctx);
                let content = make_row_annotated(
                    vec![target_box, arrow, expr_box],
                    gap,
                    ctx.style.font_size,
                    None,
                );
                out.push(ProgramAnnotatedLine { indent, content });
            }
            ProgramStepEdit::If {
                condition,
                then_body,
                branches,
                else_body,
            } => {
                let kw = keyword_text(ctx, "if");
                let cond = layout_node(
                    condition,
                    &path_for(step_path.with(ProgramSegment::Condition)),
                    ctx,
                );
                let content = make_row_annotated(vec![kw, cond], gap, ctx.style.font_size, None);
                out.push(ProgramAnnotatedLine { indent, content });
                layout_program_lines(
                    then_body,
                    indent + 1,
                    &step_path.with(ProgramSegment::Then),
                    program_path,
                    ctx,
                    out,
                );
                for (branch_index, branch) in branches.iter().enumerate() {
                    let branch_path = step_path.with(ProgramSegment::Branch(branch_index));
                    let word = match branch.kind {
                        ConditionalBranchKind::ElseIf => "else if",
                        ConditionalBranchKind::AlsoIf => "also if",
                    };
                    let kw = keyword_text(ctx, word);
                    let cond = layout_node(
                        &branch.condition,
                        &path_for(branch_path.with(ProgramSegment::Condition)),
                        ctx,
                    );
                    let content =
                        make_row_annotated(vec![kw, cond], gap, ctx.style.font_size, None);
                    out.push(ProgramAnnotatedLine { indent, content });
                    layout_program_lines(
                        &branch.body,
                        indent + 1,
                        &branch_path.with(ProgramSegment::Body),
                        program_path,
                        ctx,
                        out,
                    );
                }
                if let Some(body) = else_body {
                    out.push(ProgramAnnotatedLine {
                        indent,
                        content: keyword_text(ctx, "else"),
                    });
                    layout_program_lines(
                        body,
                        indent + 1,
                        &step_path.with(ProgramSegment::Else),
                        program_path,
                        ctx,
                        out,
                    );
                }
            }
            ProgramStepEdit::For {
                var,
                iterable,
                body,
            } => {
                let kw = keyword_text(ctx, "for");
                let var_box = layout_node(var, &path_for(step_path.with(ProgramSegment::Var)), ctx);
                let in_box = make_text_annotated(
                    "∈",
                    ctx.style.font_size,
                    TextStyle::NORMAL,
                    ctx.shaper,
                    None,
                    false,
                );
                let iterable_box = layout_node(
                    iterable,
                    &path_for(step_path.with(ProgramSegment::Iterable)),
                    ctx,
                );
                let content = make_row_annotated(
                    vec![kw, var_box, in_box, iterable_box],
                    gap,
                    ctx.style.font_size,
                    None,
                );
                out.push(ProgramAnnotatedLine { indent, content });
                layout_program_lines(
                    body,
                    indent + 1,
                    &step_path.with(ProgramSegment::Body),
                    program_path,
                    ctx,
                    out,
                );
            }
            ProgramStepEdit::While { condition, body } => {
                let kw = keyword_text(ctx, "while");
                let cond = layout_node(
                    condition,
                    &path_for(step_path.with(ProgramSegment::Condition)),
                    ctx,
                );
                let content = make_row_annotated(vec![kw, cond], gap, ctx.style.font_size, None);
                out.push(ProgramAnnotatedLine { indent, content });
                layout_program_lines(
                    body,
                    indent + 1,
                    &step_path.with(ProgramSegment::Body),
                    program_path,
                    ctx,
                    out,
                );
            }
            ProgramStepEdit::Try { body, on_error } => {
                out.push(ProgramAnnotatedLine {
                    indent,
                    content: keyword_text(ctx, "try"),
                });
                layout_program_lines(
                    body,
                    indent + 1,
                    &step_path.with(ProgramSegment::Body),
                    program_path,
                    ctx,
                    out,
                );
                out.push(ProgramAnnotatedLine {
                    indent,
                    content: keyword_text(ctx, "on error"),
                });
                layout_program_lines(
                    on_error,
                    indent + 1,
                    &step_path.with(ProgramSegment::OnError),
                    program_path,
                    ctx,
                    out,
                );
            }
            ProgramStepEdit::Break => {
                out.push(ProgramAnnotatedLine {
                    indent,
                    content: keyword_text(ctx, "break"),
                });
            }
            ProgramStepEdit::Continue => {
                out.push(ProgramAnnotatedLine {
                    indent,
                    content: keyword_text(ctx, "continue"),
                });
            }
        }
    }
}

fn layout_program_node(
    steps: &[ProgramStepEdit],
    path: &NodePath,
    ctx: &LayoutCtx<'_>,
) -> AnnotatedBox {
    let style = ctx.style;
    let mut annotated_lines = Vec::new();
    layout_program_lines(
        steps,
        0,
        &ProgramPath::new(),
        path,
        ctx,
        &mut annotated_lines,
    );
    let line_gap = non_neg(style.font_size * 0.18);
    let indent_width = non_neg(style.font_size * 1.1);
    let bar_width = non_neg(style.font_size * 0.11);
    let bar_gap = non_neg(style.font_size * 0.32);
    let padding = non_neg(style.font_size * 0.1);
    let mut content_width = 0.0_f32;
    let mut content_height = 0.0_f32;
    for (index, line) in annotated_lines.iter().enumerate() {
        let metrics = line.content.layout.metrics();
        let width = line.indent as f32 * indent_width + metrics.width.0;
        content_width = content_width.max(width);
        if index > 0 {
            content_height += line_gap;
        }
        content_height += metrics.height.0;
    }
    let width = bar_width + bar_gap + content_width;
    let height = 2.0 * padding + content_height;
    let baseline = annotated_lines.first().map_or(padding, |line| {
        padding + line.content.layout.metrics().baseline.0
    });
    let mut program_lines = Vec::with_capacity(annotated_lines.len());
    let mut placements = Vec::with_capacity(annotated_lines.len());
    let mut y = padding;
    for line in annotated_lines {
        let metrics = line.content.layout.metrics();
        let x = bar_width + bar_gap + line.indent as f32 * indent_width;
        program_lines.push(ProgramLine {
            indent: line.indent,
            content: std::boxed::Box::new(line.content.layout.clone()),
        });
        placements.push((Point { x, y }, line.content));
        y += metrics.height.0 + line_gap;
    }
    AnnotatedBox {
        layout: LayoutBox::Program(ProgramBox {
            metrics: normalize_metrics(Metrics::new(
                Width(width),
                Height(height),
                Baseline(baseline),
            )),
            lines: program_lines,
            line_gap: Height(line_gap),
            indent_width: Width(indent_width),
            bar_width: Width(bar_width),
            bar_gap: Width(bar_gap),
            padding: Height(padding),
        }),
        path: Some(path.clone()),
        font_size: style.font_size,
        is_leaf: false,
        children: placements,
    }
}

/// Lay out one `keyword, argument…` line above the symbolic arrow, at full
/// size and in italics like Prime.
fn layout_symbolic_keyword(
    keyword: &SymbolicKeywordEdit,
    index: usize,
    ctx: &LayoutCtx<'_>,
) -> AnnotatedBox {
    let font_size = ctx.style.font_size;
    let name_path = NodePath::single(PathStep::StmtSymbolicKeyword(index));
    let mut items = Vec::new();
    items.push(match &keyword.name {
        MathEditNode::Token(text) => make_text_annotated(
            text.clone(),
            font_size,
            TextStyle::ITALIC,
            ctx.shaper,
            Some(name_path),
            true,
        ),
        other => layout_node(other, &name_path, ctx),
    });
    for (arg_index, arg) in keyword.args.iter().enumerate() {
        items.push(make_text_annotated(
            ", ",
            font_size,
            TextStyle::NORMAL,
            ctx.shaper,
            None,
            false,
        ));
        items.push(layout_node(
            arg,
            &NodePath::single(PathStep::StmtSymbolicKeywordArg(index, arg_index)),
            ctx,
        ));
    }
    make_row_annotated(items, 0.0, font_size, None)
}

fn layout_symbolic_stmt(
    lhs_box: Option<AnnotatedBox>,
    keywords: &[SymbolicKeywordEdit],
    hide_keywords: bool,
    eval_text: Option<&str>,
    ctx: &LayoutCtx<'_>,
) -> AnnotatedBox {
    let style = ctx.style;
    let mut arrow = make_text_annotated(
        "→",
        style.font_size,
        TextStyle::NORMAL,
        ctx.shaper,
        None,
        false,
    );
    let mut keyword_boxes = Vec::new();
    if !hide_keywords {
        for (index, keyword) in keywords.iter().enumerate() {
            keyword_boxes.push(layout_symbolic_keyword(keyword, index, ctx));
        }
    }
    if !keyword_boxes.is_empty() {
        arrow.layout =
            mathcrab_render::compact_symbolic_arrow(arrow.layout.clone(), style.font_size);
    }
    let hide_lhs = lhs_box.is_none();
    let result_box = eval_text
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(|text| {
            if let Some(result_expr) = symbolic_result_expr(text) {
                let layout = mathcrab_render::layout_with_options(
                    &result_expr,
                    style,
                    ctx.shaper,
                    LayoutOptions::default(),
                );
                AnnotatedBox {
                    layout,
                    path: None,
                    font_size: style.font_size,
                    is_leaf: false,
                    children: Vec::new(),
                }
            } else {
                make_text_annotated(
                    text,
                    style.font_size,
                    TextStyle::NORMAL,
                    ctx.shaper,
                    None,
                    false,
                )
            }
        });

    let keyword_gap = non_neg(style.font_size * 0.08);
    let gap = non_neg(style.font_size * style.operator_gap);
    let arrow_m = arrow.layout.metrics();
    let mut stack_width = 0.0_f32;
    let mut stack_height = 0.0_f32;
    for (index, keyword) in keyword_boxes.iter().enumerate() {
        let metrics = keyword.layout.metrics();
        stack_width = stack_width.max(metrics.width.0);
        if index > 0 {
            stack_height += keyword_gap;
        }
        stack_height += metrics.height.0;
    }
    let has_keywords = !keyword_boxes.is_empty();
    let column_width = stack_width.max(arrow_m.width.0);
    let column_height = if has_keywords {
        stack_height + keyword_gap + arrow_m.height.0
    } else {
        arrow_m.height.0
    };
    let column_baseline = if has_keywords {
        stack_height + keyword_gap + arrow_m.baseline.0
    } else {
        arrow_m.baseline.0
    };
    let mut width = column_width;
    let mut ascent = column_baseline;
    let mut descent = column_height - column_baseline;
    if let Some(lhs) = &lhs_box {
        let metrics = lhs.layout.metrics();
        width += metrics.width.0 + gap;
        ascent = ascent.max(metrics.baseline.0);
        descent = descent.max(metrics.height.0 - metrics.baseline.0);
    }
    if let Some(result) = &result_box {
        let metrics = result.layout.metrics();
        width += gap + metrics.width.0;
        ascent = ascent.max(metrics.baseline.0);
        descent = descent.max(metrics.height.0 - metrics.baseline.0);
    }
    let height = ascent + descent;
    let baseline_y = ascent;
    let column_top = baseline_y - column_baseline;

    let mut placements = Vec::new();
    let mut x = 0.0_f32;
    let mut lhs_layout = None;
    if let Some(lhs) = lhs_box {
        let metrics = lhs.layout.metrics();
        let y = baseline_y - metrics.baseline.0;
        lhs_layout = Some(std::boxed::Box::new(lhs.layout.clone()));
        placements.push((Point { x, y }, lhs));
        x += metrics.width.0 + gap;
    }
    let column_x = x;
    let mut keyword_y = column_top;
    let mut keyword_layouts = Vec::with_capacity(keyword_boxes.len());
    for keyword in keyword_boxes {
        let metrics = keyword.layout.metrics();
        let kw_x = column_x + (column_width - metrics.width.0).max(0.0) / 2.0;
        keyword_layouts.push(keyword.layout.clone());
        placements.push((
            Point {
                x: kw_x,
                y: keyword_y,
            },
            keyword,
        ));
        keyword_y += metrics.height.0 + keyword_gap;
    }
    let arrow_y = if has_keywords {
        column_top + stack_height + keyword_gap
    } else {
        column_top
    };
    let arrow_x = column_x + (column_width - arrow_m.width.0).max(0.0) / 2.0;
    let arrow_layout = arrow.layout.clone();
    placements.push((
        Point {
            x: arrow_x,
            y: arrow_y,
        },
        arrow,
    ));
    let mut result_layout = None;
    if let Some(result) = result_box {
        let metrics = result.layout.metrics();
        result_layout = Some(std::boxed::Box::new(result.layout.clone()));
        placements.push((
            Point {
                x: column_x + column_width + gap,
                y: baseline_y - metrics.baseline.0,
            },
            result,
        ));
    }
    AnnotatedBox {
        layout: LayoutBox::Symbolic(SymbolicBox {
            metrics: normalize_metrics(Metrics::new(
                Width(width),
                Height(height),
                Baseline(ascent),
            )),
            lhs: lhs_layout,
            keywords: keyword_layouts,
            arrow: std::boxed::Box::new(arrow_layout),
            result: result_layout,
            keyword_gap: Height(keyword_gap),
            gap: Width(gap),
            hide_lhs,
            hide_keywords,
        }),
        path: None,
        font_size: style.font_size,
        is_leaf: false,
        children: placements,
    }
}

fn layout_stmt(
    stmt: &MathEditStmt,
    style: &LayoutStyle,
    shaper: &dyn TextShaper,
    eval_layout: Option<&LayoutBox>,
    eval_text: Option<&str>,
    is_unit: Option<&dyn Fn(&str) -> bool>,
) -> AnnotatedBox {
    let ctx = LayoutCtx {
        style,
        shaper,
        is_unit,
    };
    match stmt {
        MathEditStmt::Bare(node) => layout_node(node, &NodePath::single(PathStep::StmtBare), &ctx),
        MathEditStmt::Define { lhs, rhs } => {
            let lhs_box = layout_node(lhs, &NodePath::single(PathStep::StmtDefineLhs), &ctx);
            let op_box = make_text_annotated(
                ":=",
                style.font_size,
                TextStyle::NORMAL,
                shaper,
                None,
                false,
            );
            let rhs_box = layout_node(rhs, &NodePath::single(PathStep::StmtDefineRhs), &ctx);
            make_row_annotated(
                vec![lhs_box, op_box, rhs_box],
                style.font_size * style.operator_gap,
                style.font_size,
                None,
            )
        }
        MathEditStmt::GlobalDefine { lhs, rhs } => {
            let lhs_box = layout_node(lhs, &NodePath::single(PathStep::StmtGlobalLhs), &ctx);
            let op_box =
                make_text_annotated("≡", style.font_size, TextStyle::NORMAL, shaper, None, false);
            let rhs_box = layout_node(rhs, &NodePath::single(PathStep::StmtGlobalRhs), &ctx);
            make_row_annotated(
                vec![lhs_box, op_box, rhs_box],
                style.font_size * style.operator_gap,
                style.font_size,
                None,
            )
        }
        MathEditStmt::Evaluate { expr, unit_slot } => {
            let expr_box = layout_node(expr, &NodePath::single(PathStep::StmtEvalExpr), &ctx);
            let mut items = vec![expr_box];
            push_numeric_tail(&mut items, eval_layout, eval_text, unit_slot.as_ref(), &ctx);
            make_row_annotated(
                items,
                style.font_size * style.operator_gap,
                style.font_size,
                None,
            )
        }
        MathEditStmt::SymbolicEval {
            expr,
            keywords,
            hide_lhs,
            hide_keywords,
        } => {
            let expr = (!hide_lhs)
                .then(|| layout_node(expr, &NodePath::single(PathStep::StmtSymbolicExpr), &ctx));
            layout_symbolic_stmt(expr, keywords, *hide_keywords, eval_text, &ctx)
        }
        MathEditStmt::ShownDefinition { base, unit_slot } => {
            let definition = layout_stmt(base, style, shaper, None, None, ctx.is_unit);
            let mut items = vec![definition];
            push_numeric_tail(&mut items, eval_layout, eval_text, unit_slot.as_ref(), &ctx);
            make_row_annotated(
                items,
                style.font_size * style.operator_gap,
                style.font_size,
                None,
            )
        }
        MathEditStmt::SymbolicChain {
            base,
            keywords,
            hide_lhs,
            hide_keywords,
            numeric,
            unit_slot,
        } => {
            let slot = |step: PathStep| {
                base.slot(&step)
                    .map(|node| layout_node(node, &NodePath::single(step), &ctx))
            };
            let head = match **base {
                MathEditStmt::Define { .. } => Some((PathStep::StmtDefineLhs, ":=")),
                MathEditStmt::GlobalDefine { .. } => Some((PathStep::StmtGlobalLhs, "≡")),
                _ => None,
            };
            let mut items = Vec::new();
            if let Some((step, operator)) = head {
                items.extend(slot(step));
                items.push(make_text_annotated(
                    operator,
                    style.font_size,
                    TextStyle::NORMAL,
                    shaper,
                    None,
                    false,
                ));
            }
            let expr = (!hide_lhs).then(|| slot(base.expression_step())).flatten();
            items.push(layout_symbolic_stmt(
                expr,
                keywords,
                *hide_keywords,
                eval_text,
                &ctx,
            ));
            if *numeric {
                push_numeric_tail(&mut items, eval_layout, None, unit_slot.as_ref(), &ctx);
            }
            make_row_annotated(
                items,
                style.font_size * style.operator_gap,
                style.font_size,
                None,
            )
        }
    }
}

/// The editable form of a unit, such as a fraction for `kN / m`.
fn unit_node(unit: &str) -> MathEditNode {
    match StructEditor::from_source(unit).map(|editor| editor.stmt) {
        Ok(MathEditStmt::Bare(node)) => without_fraction_parens(node),
        _ => MathEditNode::Token(unit.to_string()),
    }
}

/// The parts of a fraction need no parentheses around them.
fn without_fraction_parens(node: MathEditNode) -> MathEditNode {
    let part = |node: Box<MathEditNode>| match *node {
        MathEditNode::Parens(inner) => inner,
        _ => node,
    };
    match node {
        MathEditNode::Fraction { num, den } => MathEditNode::Fraction {
            num: part(num),
            den: part(den),
        },
        node => node,
    }
}

/// Lay out a unit made of several ones like an equation. `None` for a single
/// one.
pub(crate) fn structured_unit_layout(
    unit: &str,
    style: &LayoutStyle,
    shaper: &dyn TextShaper,
) -> Option<LayoutBox> {
    if !unit.contains(['(', '/', '^', '·', '*']) {
        return None;
    }
    let mut editor = StructEditor::from_source(unit).ok()?;
    let MathEditStmt::Bare(node) = editor.stmt else {
        return None;
    };
    editor.stmt = MathEditStmt::Bare(without_fraction_parens(node));
    let is_unit = |name: &str| !name.trim().is_empty();
    let (layout, _) =
        editor.to_layout_box_with_eval_layout_and_units(style, shaper, None, None, Some(&is_unit));
    Some(layout)
}

/// Lay out `=`, the numeric result and the unit slot.
fn push_numeric_tail(
    items: &mut Vec<AnnotatedBox>,
    eval_layout: Option<&LayoutBox>,
    eval_text: Option<&str>,
    unit_slot: Option<&MathEditNode>,
    ctx: &LayoutCtx<'_>,
) {
    let font_size = ctx.style.font_size;
    let text = |text: &str| {
        make_text_annotated(text, font_size, TextStyle::NORMAL, ctx.shaper, None, false)
    };
    items.push(text("="));
    if let Some(layout) = eval_layout {
        items.push(AnnotatedBox {
            layout: layout.clone(),
            path: None,
            font_size,
            is_leaf: false,
            children: Vec::new(),
        });
    } else if let Some(eval) = eval_text.filter(|text| !text.is_empty()) {
        items.push(text(eval));
    }
    if let Some(unit) = unit_slot {
        let is_unit = |name: &str| !name.trim().is_empty();
        items.push(layout_node(
            unit,
            &NodePath::single(PathStep::StmtEvalUnit),
            &LayoutCtx {
                style: ctx.style,
                shaper: ctx.shaper,
                is_unit: Some(&is_unit),
            },
        ));
    }
}

/// Lay out an identifier, dropping the part after the first `_` to a literal
/// subscript (`F_max`). `path` marks an editable leaf.
fn layout_identifier_text(
    text: &str,
    ts: TextStyle,
    path: Option<NodePath>,
    ctx: &LayoutCtx<'_>,
) -> AnnotatedBox {
    let style = ctx.style;
    let shaper = ctx.shaper;
    let is_leaf = path.is_some();
    if let Some((base, suffix)) = mathcrab_core::literal_subscript(text.trim()) {
        let script = script_style(style);
        let base_box = make_text_annotated(
            mathcrab_core::literal_identifier_text(base).into_owned(),
            style.font_size,
            ts,
            shaper,
            None,
            false,
        );
        let script_box = make_text_annotated(
            mathcrab_core::literal_identifier_text(suffix).into_owned(),
            script.font_size,
            ts,
            shaper,
            None,
            false,
        );
        let sub_layout =
            layout_subscript(base_box.layout.clone(), script_box.layout.clone(), style);
        let LayoutBox::Subscript(ref sub) = sub_layout else {
            unreachable!();
        };
        let base_m = base_box.layout.metrics();
        let script_m = script_box.layout.metrics();
        let composite_baseline = non_neg(sub.metrics.baseline.0);
        let base_y = composite_baseline - non_neg(base_m.baseline.0);
        let script_y = (composite_baseline + non_neg(sub.shift.0)) - non_neg(script_m.baseline.0);
        let script_x = non_neg(base_m.width.0);
        AnnotatedBox {
            layout: sub_layout,
            path,
            font_size: style.font_size,
            is_leaf,
            children: vec![
                (Point { x: 0.0, y: base_y }, base_box),
                (
                    Point {
                        x: script_x,
                        y: script_y,
                    },
                    script_box,
                ),
            ],
        }
    } else {
        make_text_annotated(
            mathcrab_core::literal_identifier_text(text).into_owned(),
            style.font_size,
            ts,
            shaper,
            path,
            is_leaf,
        )
    }
}

/// Let the painter color the parts of a name by its label.
fn set_label(node: &mut AnnotatedBox, label: NameLabel) {
    fn mark(layout: &mut LayoutBox, label: NameLabel) {
        match layout {
            LayoutBox::Text(text) => text.label = Some(label),
            LayoutBox::Subscript(sub) => {
                mark(&mut sub.base, label);
                mark(&mut sub.script, label);
            }
            _ => {}
        }
    }
    mark(&mut node.layout, label);
}

/// Lay out a part of a formula.
///
/// A long sum is nested as deep as it has terms. So operations have a function
/// of their own, which needs little of the stack for each of them.
fn layout_node(node: &MathEditNode, path: &NodePath, ctx: &LayoutCtx<'_>) -> AnnotatedBox {
    match node {
        MathEditNode::Binary {
            op,
            lhs,
            rhs,
            line_break,
        } => {
            let mut left = layout_node(lhs, &path.with(PathStep::BinaryLhs), ctx);
            if lhs.precedence() < op.precedence() {
                left = wrap_delimiters(left, "(", ")", ctx, None);
            }
            let mut right = layout_node(rhs, &path.with(PathStep::BinaryRhs), ctx);
            let right_needs_parens = rhs.precedence() < op.precedence()
                || (*op == BinaryOp::Sub && rhs.precedence() == 1);
            if right_needs_parens {
                right = wrap_delimiters(right, "(", ")", ctx, None);
            }
            layout_operation(*op, left, right, *line_break, path, ctx)
        }
        _ => layout_other_node(node, path, ctx),
    }
}

/// Put an operator between its operands, or on a new line with the second one.
#[inline(never)]
fn layout_operation(
    op: BinaryOp,
    left: AnnotatedBox,
    right: AnnotatedBox,
    line_break: bool,
    path: &NodePath,
    ctx: &LayoutCtx<'_>,
) -> AnnotatedBox {
    let style = ctx.style;
    let shaper = ctx.shaper;
    let op_box = make_text_annotated(
        op.display_glyph(),
        style.font_size,
        // Prime draws a heavy multiplication dot.
        if op == BinaryOp::Mul {
            TextStyle::BOLD
        } else {
            TextStyle::NORMAL
        },
        shaper,
        None,
        false,
    );
    if line_break {
        // Equation break: first operand on top, operator + second
        // operand on the wrapped line (Prime `LB_ADDITION` et al.).
        let line_gap = non_neg(style.font_size * 0.15);
        let line2 = make_row_annotated(
            vec![op_box, right],
            non_neg(style.font_size * style.operator_gap),
            style.font_size,
            None,
        );
        let left_metrics = left.layout.metrics();
        let line2_metrics = line2.layout.metrics();
        let width = left_metrics.width.0.max(line2_metrics.width.0);
        let height = left_metrics.height.0 + line_gap + line2_metrics.height.0;
        let baseline = left_metrics.height.0 + line_gap + line2_metrics.baseline.0;
        let matrix = Matrix {
            metrics: Metrics::new(
                Width(width),
                Height(height),
                Baseline(baseline.clamp(0.0, height)),
            ),
            rows: vec![vec![left.layout.clone()], vec![line2.layout.clone()]],
            column_widths: vec![Width(width)],
            row_heights: vec![
                Height(left_metrics.height.0),
                Height(line2_metrics.height.0),
            ],
            row_baselines: vec![left_metrics.baseline, line2_metrics.baseline],
            column_gap: Width::ZERO,
            row_gap: Height(line_gap),
        };
        let children = vec![
            (Point { x: 0.0, y: 0.0 }, left),
            (
                Point {
                    x: 0.0,
                    y: left_metrics.height.0 + line_gap,
                },
                line2,
            ),
        ];
        AnnotatedBox {
            layout: LayoutBox::Matrix(Box::new(matrix)),
            path: Some(path.clone()),
            font_size: style.font_size,
            is_leaf: false,
            children,
        }
    } else {
        make_row_annotated(
            vec![left, op_box, right],
            style.font_size * style.operator_gap,
            style.font_size,
            Some(path.clone()),
        )
    }
}

#[inline(never)]
fn layout_other_node(node: &MathEditNode, path: &NodePath, ctx: &LayoutCtx<'_>) -> AnnotatedBox {
    let style = ctx.style;
    let shaper = ctx.shaper;
    match node {
        MathEditNode::Placeholder => {
            // Reserve the painted slot width so neighbours never touch it.
            let mut slot = make_text_annotated(
                PLACEHOLDER_GLYPH,
                style.font_size,
                TextStyle::NORMAL,
                shaper,
                Some(path.clone()),
                true,
            );
            if let LayoutBox::Text(text) = &mut slot.layout {
                let width = text.metrics.width.0.max(style.font_size * 0.8);
                text.metrics.width = Width(width);
            }
            slot
        }
        MathEditNode::Token(text) => {
            let trimmed = text.trim();
            if let (name, Some(label)) = NameLabel::split(trimmed) {
                let mut drawn = layout_identifier_text(
                    name,
                    TextStyle::for_label(label, true),
                    Some(path.clone()),
                    ctx,
                );
                set_label(&mut drawn, label);
                return drawn;
            }
            let is_unit_token = ctx.is_unit.is_some_and(|pred| pred(trimmed));
            let is_ident =
                is_valid_identifier(trimmed) && !is_reserved_name(trimmed) && !is_unit_token;
            let ts = resolved_label_style(text, is_ident, is_unit_token);
            if is_ident {
                layout_identifier_text(text, ts, Some(path.clone()), ctx)
            } else {
                make_text_annotated(
                    text.clone(),
                    style.font_size,
                    ts,
                    shaper,
                    Some(path.clone()),
                    true,
                )
            }
        }
        MathEditNode::StringLit(text) => make_text_annotated(
            format!("{text:?}"),
            style.font_size,
            TextStyle::NORMAL,
            shaper,
            Some(path.clone()),
            true,
        ),
        MathEditNode::Unary { op, operand } => {
            let glyph = match op {
                UnaryOp::Neg => "−",
                UnaryOp::Not => "¬",
            };
            let op_box = make_text_annotated(
                glyph,
                style.font_size,
                TextStyle::NORMAL,
                shaper,
                None,
                false,
            );
            let mut operand_box = layout_node(operand, &path.with(PathStep::UnaryOperand), ctx);
            if operand.precedence() < 3 && !matches!(**operand, MathEditNode::Fraction { .. }) {
                operand_box = wrap_delimiters(operand_box, "(", ")", ctx, None);
            }
            make_row_annotated(
                vec![op_box, operand_box],
                0.0,
                style.font_size,
                Some(path.clone()),
            )
        }
        MathEditNode::Binary { .. } => layout_node(node, path, ctx),
        MathEditNode::Fraction { num, den } => {
            let num_box = layout_node(num, &path.with(PathStep::FractionNum), ctx);
            let den_box = layout_node(den, &path.with(PathStep::FractionDen), ctx);
            let frac_layout =
                layout_fraction(num_box.layout.clone(), den_box.layout.clone(), style);
            let LayoutBox::Fraction(ref frac) = frac_layout else {
                unreachable!();
            };
            let width = non_neg(frac.metrics.width.0);
            let padding = non_neg(frac.padding.0);
            let content_width = (width - 2.0 * padding).max(0.0);
            let gap = non_neg(frac.gap.0);
            let thickness = non_neg(frac.rule_thickness.0);

            let num_m = num_box.layout.metrics();
            let num_x = padding + (content_width - non_neg(num_m.width.0)).max(0.0) / 2.0;
            let den_m = den_box.layout.metrics();
            let den_x = padding + (content_width - non_neg(den_m.width.0)).max(0.0) / 2.0;
            let den_y = non_neg(num_m.height.0) + gap + thickness + gap;

            AnnotatedBox {
                layout: frac_layout,
                path: Some(path.clone()),
                font_size: style.font_size,
                is_leaf: false,
                children: vec![
                    (Point { x: num_x, y: 0.0 }, num_box),
                    (Point { x: den_x, y: den_y }, den_box),
                ],
            }
        }
        MathEditNode::Power { base, exp } => {
            let mut base_box = layout_node(base, &path.with(PathStep::PowerBase), ctx);
            if base.precedence() < 5 {
                base_box = wrap_delimiters(base_box, "(", ")", ctx, None);
            }
            let script = script_style(style);
            let exp_ctx = ctx.with_style(&script);
            let exp_box = layout_node(exp, &path.with(PathStep::PowerExp), &exp_ctx);
            superscript_annotated(base_box, exp_box, style, Some(path.clone()))
        }
        MathEditNode::Sqrt(radicand) => {
            let rad_box = layout_node(radicand, &path.with(PathStep::SqrtRadicand), ctx);
            let rad_layout = layout_radical(rad_box.layout.clone(), None, style);
            let LayoutBox::Radical(ref rad) = rad_layout else {
                unreachable!();
            };
            let rad_x = non_neg(rad.sign_width.0) + non_neg(rad.gap.0);
            let rad_y = non_neg(rad.rule_thickness.0) + non_neg(rad.clearance.0);
            AnnotatedBox {
                layout: rad_layout,
                path: Some(path.clone()),
                font_size: style.font_size,
                is_leaf: false,
                children: vec![(Point { x: rad_x, y: rad_y }, rad_box)],
            }
        }
        MathEditNode::NthRoot { index, radicand } => {
            let script = script_style(style);
            let idx_ctx = ctx.with_style(&script);
            let idx_box = layout_node(index, &path.with(PathStep::NthRootIndex), &idx_ctx);
            let rad_box = layout_node(radicand, &path.with(PathStep::NthRootRadicand), ctx);
            let rad_layout =
                layout_radical(rad_box.layout.clone(), Some(idx_box.layout.clone()), style);
            let LayoutBox::Radical(ref rad) = rad_layout else {
                unreachable!();
            };
            let radicand_top = non_neg(rad.rule_thickness.0) + non_neg(rad.clearance.0);
            let top_extra = (non_neg(idx_box.layout.metrics().height.0) - radicand_top).max(0.0);
            let rad_x = non_neg(rad.sign_width.0) + non_neg(rad.gap.0);
            let rad_y = top_extra + radicand_top;
            AnnotatedBox {
                layout: rad_layout,
                path: Some(path.clone()),
                font_size: style.font_size,
                is_leaf: false,
                children: vec![
                    (Point { x: 0.0, y: 0.0 }, idx_box),
                    (Point { x: rad_x, y: rad_y }, rad_box),
                ],
            }
        }
        MathEditNode::Parens(inner) => {
            let inner_box = layout_node(inner, &path.with(PathStep::ParensInner), ctx);
            wrap_delimiters(inner_box, "(", ")", ctx, Some(path.clone()))
        }
        MathEditNode::Abs(inner) => {
            let inner_box = layout_node(inner, &path.with(PathStep::AbsInner), ctx);
            wrap_delimiters(inner_box, "|", "|", ctx, Some(path.clone()))
        }
        MathEditNode::Call { name, args } => {
            // Built-ins are upright, user functions italic like variables.
            let name_box = if let (base, Some(label)) = NameLabel::split(name) {
                let style = TextStyle::for_label(label, true);
                let mut drawn = layout_identifier_text(base, style, None, ctx);
                set_label(&mut drawn, label);
                drawn
            } else if mathcrab_render::is_builtin_function(name) && name.contains(['.', '_']) {
                layout_identifier_text(name, TextStyle::NORMAL, None, ctx)
            } else if mathcrab_render::is_builtin_function(name) {
                make_text_annotated(
                    name.clone(),
                    style.font_size,
                    TextStyle::NORMAL,
                    shaper,
                    None,
                    false,
                )
            } else {
                layout_identifier_text(name, TextStyle::ITALIC, None, ctx)
            };
            let mut arg_items = Vec::with_capacity(args.len() * 2);
            for (i, arg) in args.iter().enumerate() {
                if i > 0 {
                    arg_items.push(make_text_annotated(
                        ", ",
                        style.font_size,
                        TextStyle::NORMAL,
                        shaper,
                        None,
                        false,
                    ));
                }
                arg_items.push(layout_node(arg, &path.with(PathStep::CallArg(i)), ctx));
            }
            let args_row = make_row_annotated(arg_items, 0.0, style.font_size, None);
            let delimited = wrap_delimiters(args_row, "(", ")", ctx, None);
            make_row_annotated(
                vec![name_box, delimited],
                0.0,
                style.font_size,
                Some(path.clone()),
            )
        }
        MathEditNode::Index { target, indices } => {
            let base_box = layout_node(target, &path.with(PathStep::IndexTarget), ctx);
            let script = script_style(style);
            let sub_ctx = ctx.with_style(&script);
            let script_box = if indices.len() == 1 {
                layout_node(&indices[0], &path.with(PathStep::IndexArg(0)), &sub_ctx)
            } else {
                let mut items = Vec::with_capacity(indices.len() * 2);
                for (i, idx) in indices.iter().enumerate() {
                    if i > 0 {
                        items.push(make_text_annotated(
                            ",",
                            script.font_size,
                            TextStyle::NORMAL,
                            shaper,
                            None,
                            false,
                        ));
                    }
                    items.push(layout_node(
                        idx,
                        &path.with(PathStep::IndexArg(i)),
                        &sub_ctx,
                    ));
                }
                make_row_annotated(items, 0.0, script.font_size, None)
            };
            let sub_layout =
                layout_subscript(base_box.layout.clone(), script_box.layout.clone(), style);
            let LayoutBox::Subscript(ref sub) = sub_layout else {
                unreachable!();
            };
            let base_m = base_box.layout.metrics();
            let script_m = script_box.layout.metrics();
            let composite_baseline = non_neg(sub.metrics.baseline.0);
            let base_y = composite_baseline - non_neg(base_m.baseline.0);
            let script_y =
                (composite_baseline + non_neg(sub.shift.0)) - non_neg(script_m.baseline.0);
            let script_x = non_neg(base_m.width.0) + non_neg(sub.gap.0);
            AnnotatedBox {
                layout: sub_layout,
                path: Some(path.clone()),
                font_size: style.font_size,
                is_leaf: false,
                children: vec![
                    (Point { x: 0.0, y: base_y }, base_box),
                    (
                        Point {
                            x: script_x,
                            y: script_y,
                        },
                        script_box,
                    ),
                ],
            }
        }
        MathEditNode::Matrix { rows, cols, cells } => {
            let mut annotated_rows = Vec::with_capacity(*rows);
            let mut layout_rows = Vec::with_capacity(*rows);
            for r in 0..*rows {
                let mut a_row = Vec::with_capacity(*cols);
                let mut l_row = Vec::with_capacity(*cols);
                for c in 0..*cols {
                    let cell = cells
                        .get(r * *cols + c)
                        .unwrap_or(&MathEditNode::Placeholder);
                    let a_cell = layout_node(
                        cell,
                        &path.with(PathStep::MatrixCell { row: r, col: c }),
                        ctx,
                    );
                    l_row.push(a_cell.layout.clone());
                    a_row.push(a_cell);
                }
                annotated_rows.push(a_row);
                layout_rows.push(l_row);
            }
            let mat_layout = layout_matrix(&layout_rows, style);
            let LayoutBox::Matrix(ref mat) = mat_layout else {
                unreachable!();
            };
            let col_gap = non_neg(mat.column_gap.0);
            let row_gap = non_neg(mat.row_gap.0);
            let mut col_x = Vec::with_capacity(*cols);
            let mut cx = 0.0_f32;
            for c in 0..*cols {
                col_x.push(cx);
                let w = mat.column_widths.get(c).map_or(0.0, |w| non_neg(w.0));
                cx += w + col_gap;
            }
            let mut placements = Vec::with_capacity(rows * cols);
            let mut ry = 0.0_f32;
            for (r, a_row) in annotated_rows.into_iter().enumerate() {
                let row_h = mat.row_heights.get(r).map_or(0.0, |h| non_neg(h.0));
                let row_b = mat.row_baselines.get(r).map_or(0.0, |b| non_neg(b.0));
                for (c, a_cell) in a_row.into_iter().enumerate() {
                    let cell_x = col_x.get(c).copied().unwrap_or(0.0);
                    let cell_y = ry + row_b - non_neg(a_cell.layout.metrics().baseline.0);
                    placements.push((
                        Point {
                            x: cell_x,
                            y: cell_y,
                        },
                        a_cell,
                    ));
                }
                ry += row_h + row_gap;
            }
            let grid_box = AnnotatedBox {
                layout: mat_layout,
                path: None,
                font_size: style.font_size,
                is_leaf: false,
                children: placements,
            };
            wrap_delimiters(grid_box, "[", "]", ctx, Some(path.clone()))
        }
        MathEditNode::Compare { op, lhs, rhs } => {
            let left = layout_node(lhs, &path.with(PathStep::CompareLhs), ctx);
            let glyph = compare_op_glyph(*op);
            let op_style = if matches!(op, CompareOp::Eq) {
                TextStyle::BOLD
            } else {
                TextStyle::NORMAL
            };
            let op_box = make_text_annotated(glyph, style.font_size, op_style, shaper, None, false);
            let right = layout_node(rhs, &path.with(PathStep::CompareRhs), ctx);
            make_row_annotated(
                vec![left, op_box, right],
                style.font_size * style.operator_gap,
                style.font_size,
                Some(path.clone()),
            )
        }
        MathEditNode::Logical { op, lhs, rhs } => {
            let mut left = layout_node(lhs, &path.with(PathStep::LogicalLhs), ctx);
            if lhs.is_loose_disjunction(*op) {
                left = wrap_delimiters(left, "(", ")", ctx, None);
            }
            let glyph = match op {
                LogicalOp::And => "∧",
                LogicalOp::Or => "∨",
            };
            let op_box = make_text_annotated(
                glyph,
                style.font_size,
                TextStyle::NORMAL,
                shaper,
                None,
                false,
            );
            let mut right = layout_node(rhs, &path.with(PathStep::LogicalRhs), ctx);
            if rhs.is_loose_disjunction(*op) {
                right = wrap_delimiters(right, "(", ")", ctx, None);
            }
            make_row_annotated(
                vec![left, op_box, right],
                style.font_size * style.operator_gap,
                style.font_size,
                Some(path.clone()),
            )
        }
        MathEditNode::Range { start, next, end } => {
            let mut items = vec![layout_node(start, &path.with(PathStep::RangeStart), ctx)];
            if let Some(n) = next {
                items.push(make_text_annotated(
                    ", ",
                    style.font_size,
                    TextStyle::NORMAL,
                    shaper,
                    None,
                    false,
                ));
                items.push(layout_node(n, &path.with(PathStep::RangeNext), ctx));
            }
            items.push(make_text_annotated(
                "..",
                style.font_size,
                TextStyle::NORMAL,
                shaper,
                None,
                false,
            ));
            items.push(layout_node(end, &path.with(PathStep::RangeEnd), ctx));
            make_row_annotated(items, 0.0, style.font_size, Some(path.clone()))
        }
        MathEditNode::Postfix { op, operand } => match op {
            PostfixKind::Factorial | PostfixKind::Percent => {
                let mut operand_box =
                    layout_node(operand, &path.with(PathStep::PostfixOperand), ctx);
                if operand.precedence() < 5 {
                    operand_box = wrap_delimiters(operand_box, "(", ")", ctx, None);
                }
                let glyph = match op {
                    PostfixKind::Factorial => "!",
                    PostfixKind::Percent => "%",
                    _ => unreachable!(),
                };
                let op_box = make_text_annotated(
                    glyph,
                    style.font_size,
                    TextStyle::NORMAL,
                    shaper,
                    None,
                    false,
                );
                make_row_annotated(
                    vec![operand_box, op_box],
                    style.font_size * 0.03,
                    style.font_size,
                    Some(path.clone()),
                )
            }
            PostfixKind::Transpose | PostfixKind::Inverse => {
                let mut base_box = layout_node(operand, &path.with(PathStep::PostfixOperand), ctx);
                if operand.precedence() < 5 {
                    base_box = wrap_delimiters(base_box, "(", ")", ctx, None);
                }
                let script = script_style(style);
                let script_text = match op {
                    PostfixKind::Transpose => "T",
                    PostfixKind::Inverse => "−1",
                    _ => unreachable!(),
                };
                let script_box = make_text_annotated(
                    script_text,
                    script.font_size,
                    TextStyle::NORMAL,
                    shaper,
                    None,
                    false,
                );
                superscript_annotated(base_box, script_box, style, Some(path.clone()))
            }
            PostfixKind::Conjugate | PostfixKind::Vectorize => {
                let operand_box = layout_node(operand, &path.with(PathStep::PostfixOperand), ctx);
                let kind = match op {
                    PostfixKind::Conjugate => AccentKind::Conjugate,
                    PostfixKind::Vectorize => AccentKind::Vectorize,
                    _ => unreachable!(),
                };
                accent_annotated(operand_box, kind, ctx, Some(path.clone()))
            }
            PostfixKind::Determinant => {
                let operand_box = layout_node(operand, &path.with(PathStep::PostfixOperand), ctx);
                wrap_delimiters(operand_box, "|", "|", ctx, Some(path.clone()))
            }
            PostfixKind::VectorSum => {
                let body = layout_node(operand, &path.with(PathStep::PostfixOperand), ctx);
                big_operator_annotated("∑", None, None, body, ctx, Some(path.clone()))
            }
        },
        MathEditNode::Infix { op, lhs, rhs } => match op {
            InfixKind::Cross | InfixKind::Polar | InfixKind::Xor | InfixKind::ElementOf => {
                let mut left = layout_node(lhs, &path.with(PathStep::InfixLhs), ctx);
                if lhs.precedence() < 2 {
                    left = wrap_delimiters(left, "(", ")", ctx, None);
                }
                let mut right = layout_node(rhs, &path.with(PathStep::InfixRhs), ctx);
                if rhs.precedence() < 2 {
                    right = wrap_delimiters(right, "(", ")", ctx, None);
                }
                let glyph = match op {
                    InfixKind::Cross => "×",
                    InfixKind::Polar => "∠",
                    InfixKind::Xor => "⊕",
                    InfixKind::ElementOf => "∈",
                    _ => unreachable!(),
                };
                let op_box = make_text_annotated(
                    glyph,
                    style.font_size,
                    TextStyle::NORMAL,
                    shaper,
                    None,
                    false,
                );
                make_row_annotated(
                    vec![left, op_box, right],
                    style.font_size * style.operator_gap,
                    style.font_size,
                    Some(path.clone()),
                )
            }
            InfixKind::MatrixRow | InfixKind::MatrixColumn => {
                let mut base_box = layout_node(lhs, &path.with(PathStep::InfixLhs), ctx);
                if lhs.precedence() < 5 {
                    base_box = wrap_delimiters(base_box, "(", ")", ctx, None);
                }
                let script = script_style(style);
                let sctx = ctx.with_style(&script);
                let index_box = layout_node(rhs, &path.with(PathStep::InfixRhs), &sctx);
                let open = make_text_annotated(
                    "⟨",
                    script.font_size,
                    TextStyle::NORMAL,
                    shaper,
                    None,
                    false,
                );
                let close = make_text_annotated(
                    "⟩",
                    script.font_size,
                    TextStyle::NORMAL,
                    shaper,
                    None,
                    false,
                );
                let script_box =
                    make_row_annotated(vec![open, index_box, close], 0.0, script.font_size, None);
                superscript_annotated(base_box, script_box, style, Some(path.clone()))
            }
        },
        MathEditNode::Derivative {
            partial,
            var,
            order,
            body,
        } => {
            let glyph = if *partial { "∂" } else { "d" };
            let num_glyph = make_text_annotated(
                glyph,
                style.font_size,
                TextStyle::NORMAL,
                shaper,
                None,
                false,
            );
            let var_box = layout_node(var, &path.with(PathStep::DerivativeVar), ctx);
            let mut den_row = {
                let den_glyph = make_text_annotated(
                    glyph,
                    style.font_size,
                    TextStyle::NORMAL,
                    shaper,
                    None,
                    false,
                );
                make_row_annotated(vec![den_glyph, var_box], 0.0, style.font_size, None)
            };
            if let Some(order_node) = order {
                let script = script_style(style);
                let octx = ctx.with_style(&script);
                let order_box =
                    layout_node(order_node, &path.with(PathStep::DerivativeOrder), &octx);
                den_row = superscript_annotated(den_row, order_box, style, None);
            }
            let body_box = layout_node(body, &path.with(PathStep::DerivativeBody), ctx);
            let gap = non_neg(style.font_size * style.fraction_gap);
            let rule_thickness = non_neg(style.font_size * style.fraction_rule_thickness);
            let padding = non_neg(style.font_size * style.fraction_padding);
            let body_gap = non_neg(style.font_size * style.operator_gap);
            let num_m = num_glyph.layout.metrics();
            let den_m = den_row.layout.metrics();
            let body_m = body_box.layout.metrics();
            let content_width = num_m.width.0.max(den_m.width.0);
            let operator_width = content_width + 2.0 * padding;
            let operator_height = num_m.height.0 + gap + rule_thickness + gap + den_m.height.0;
            let width = operator_width + body_gap + body_m.width.0;
            let height = operator_height.max(body_m.height.0);
            let body_top = (height - body_m.height.0) / 2.0;
            let baseline = body_top + body_m.baseline.0;
            let num_x = padding + (content_width - num_m.width.0).max(0.0) / 2.0;
            let den_y = num_m.height.0 + gap + rule_thickness + gap;
            let den_x = padding + (content_width - den_m.width.0).max(0.0) / 2.0;
            AnnotatedBox {
                layout: LayoutBox::Derivative(DerivativeBox {
                    metrics: normalize_metrics(Metrics::new(
                        Width(width),
                        Height(height),
                        Baseline(baseline),
                    )),
                    numerator: std::boxed::Box::new(num_glyph.layout.clone()),
                    denominator: std::boxed::Box::new(den_row.layout.clone()),
                    body: std::boxed::Box::new(body_box.layout.clone()),
                    gap: Height(gap),
                    rule_thickness: Height(rule_thickness),
                    padding: Width(padding),
                    body_gap: Width(body_gap),
                }),
                path: Some(path.clone()),
                font_size: style.font_size,
                is_leaf: false,
                children: vec![
                    (Point { x: num_x, y: 0.0 }, num_glyph),
                    (Point { x: den_x, y: den_y }, den_row),
                    (
                        Point {
                            x: operator_width + body_gap,
                            y: body_top,
                        },
                        body_box,
                    ),
                ],
            }
        }
        MathEditNode::Integral {
            var,
            lower,
            upper,
            body,
        } => {
            let script = script_style(style);
            let sctx = ctx.with_style(&script);
            let upper_box = layout_node(upper, &path.with(PathStep::IntegralUpper), &sctx);
            let lower_box = layout_node(lower, &path.with(PathStep::IntegralLower), &sctx);
            let var_box = layout_node(var, &path.with(PathStep::IntegralVar), ctx);
            let symbol_box = make_text_annotated(
                "∫",
                style.font_size * 2.4,
                TextStyle::NORMAL,
                shaper,
                None,
                false,
            );
            let d_glyph =
                make_text_annotated("d", style.font_size, TextStyle::NORMAL, shaper, None, false);
            let differential =
                make_row_annotated(vec![d_glyph, var_box], 0.0, style.font_size, None);
            let integrand = layout_node(body, &path.with(PathStep::IntegralBody), ctx);
            let limit_gap = non_neg(style.font_size * 0.07);
            let gap = non_neg(style.font_size * 0.18);
            let differential_gap = non_neg(style.font_size * 0.12);
            let symbol_m = symbol_box.layout.metrics();
            let upper_m = upper_box.layout.metrics();
            let lower_m = lower_box.layout.metrics();
            let integrand_m = integrand.layout.metrics();
            let differential_m = differential.layout.metrics();
            let stack_width = symbol_m.width.0.max(upper_m.width.0).max(lower_m.width.0);
            let stack_height =
                upper_m.height.0 + limit_gap + symbol_m.height.0 + limit_gap + lower_m.height.0;
            let body_width = integrand_m.width.0 + differential_gap + differential_m.width.0;
            let ascent_m = integrand_m.baseline.0.max(differential_m.baseline.0);
            let descent_m = (integrand_m.height.0 - integrand_m.baseline.0)
                .max(differential_m.height.0 - differential_m.baseline.0);
            let body_height = ascent_m + descent_m;
            let height = stack_height.max(body_height);
            let width = stack_width + gap + body_width;
            let body_top = (height - body_height) / 2.0;
            let baseline = body_top + ascent_m;

            let upper_x = (stack_width - upper_m.width.0).max(0.0) / 2.0;
            let upper_y = (height - stack_height).max(0.0) / 2.0;
            let symbol_y = upper_y + upper_m.height.0 + limit_gap;
            let symbol_x = (stack_width - symbol_m.width.0).max(0.0) / 2.0;
            let lower_y = symbol_y + symbol_m.height.0 + limit_gap;
            let lower_x = (stack_width - lower_m.width.0).max(0.0) / 2.0;
            let body_x = stack_width + gap;
            let integrand_y = body_top + ascent_m - integrand_m.baseline.0;
            let differential_x = body_x + integrand_m.width.0 + differential_gap;
            let differential_y = body_top + ascent_m - differential_m.baseline.0;
            AnnotatedBox {
                layout: LayoutBox::Integral(IntegralBox {
                    metrics: normalize_metrics(Metrics::new(
                        Width(width),
                        Height(height),
                        Baseline(baseline),
                    )),
                    symbol: std::boxed::Box::new(symbol_box.layout.clone()),
                    upper: Some(std::boxed::Box::new(upper_box.layout.clone())),
                    lower: Some(std::boxed::Box::new(lower_box.layout.clone())),
                    integrand: std::boxed::Box::new(integrand.layout.clone()),
                    differential: std::boxed::Box::new(differential.layout.clone()),
                    limit_gap: Height(limit_gap),
                    gap: Width(gap),
                    differential_gap: Width(differential_gap),
                }),
                path: Some(path.clone()),
                font_size: style.font_size,
                is_leaf: false,
                children: vec![
                    (
                        Point {
                            x: upper_x,
                            y: upper_y,
                        },
                        upper_box,
                    ),
                    (
                        Point {
                            x: symbol_x,
                            y: symbol_y,
                        },
                        symbol_box,
                    ),
                    (
                        Point {
                            x: lower_x,
                            y: lower_y,
                        },
                        lower_box,
                    ),
                    (
                        Point {
                            x: body_x,
                            y: integrand_y,
                        },
                        integrand,
                    ),
                    (
                        Point {
                            x: differential_x,
                            y: differential_y,
                        },
                        differential,
                    ),
                ],
            }
        }
        MathEditNode::BigOperator {
            kind,
            var,
            lower,
            upper,
            body,
        } => {
            let script = script_style(style);
            let sctx = ctx.with_style(&script);
            let var_box = layout_node(var, &path.with(PathStep::BigOpVar), &sctx);
            let lower_box = layout_node(lower, &path.with(PathStep::BigOpLower), &sctx);
            let lower_row = if upper.is_some() {
                let eq = make_text_annotated(
                    "=",
                    script.font_size,
                    TextStyle::NORMAL,
                    shaper,
                    None,
                    false,
                );
                make_row_annotated(
                    vec![var_box, eq, lower_box],
                    script.font_size * 0.1,
                    script.font_size,
                    None,
                )
            } else {
                let belongs = make_text_annotated(
                    "∈",
                    script.font_size,
                    TextStyle::NORMAL,
                    shaper,
                    None,
                    false,
                );
                make_row_annotated(
                    vec![var_box, belongs, lower_box],
                    script.font_size * 0.1,
                    script.font_size,
                    None,
                )
            };
            let upper_box = upper
                .as_ref()
                .map(|upper_node| layout_node(upper_node, &path.with(PathStep::BigOpUpper), &sctx));
            let body_box = layout_node(body, &path.with(PathStep::BigOpBody), ctx);
            big_operator_annotated(
                kind.glyph(),
                upper_box,
                Some(lower_row),
                body_box,
                ctx,
                Some(path.clone()),
            )
        }
        MathEditNode::Limit {
            var,
            target,
            direction,
            body,
        } => {
            let script = script_style(style);
            let sctx = ctx.with_style(&script);
            let label_box = make_text_annotated(
                "lim",
                style.font_size,
                TextStyle::NORMAL,
                shaper,
                None,
                false,
            );
            let var_box = layout_node(var, &path.with(PathStep::LimitVar), &sctx);
            let arrow = make_text_annotated(
                "→",
                script.font_size,
                TextStyle::NORMAL,
                shaper,
                None,
                false,
            );
            let target_box = layout_node(target, &path.with(PathStep::LimitTarget), &sctx);
            let mut cond_items = vec![var_box, arrow, target_box];
            match direction {
                LimitDirection::TwoSided => {}
                LimitDirection::Left => cond_items.push(make_text_annotated(
                    "⁻",
                    script.font_size,
                    TextStyle::NORMAL,
                    shaper,
                    None,
                    false,
                )),
                LimitDirection::Right => cond_items.push(make_text_annotated(
                    "⁺",
                    script.font_size,
                    TextStyle::NORMAL,
                    shaper,
                    None,
                    false,
                )),
            }
            let condition =
                make_row_annotated(cond_items, script.font_size * 0.12, script.font_size, None);
            let body_box = layout_node(body, &path.with(PathStep::LimitBody), ctx);
            let label_m = label_box.layout.metrics();
            let cond_m = condition.layout.metrics();
            let body_m = body_box.layout.metrics();
            let under_gap = non_neg(style.font_size * 0.06);
            let gap = non_neg(style.font_size * 0.16);
            let stack_width = label_m.width.0.max(cond_m.width.0);
            let stack_height = label_m.height.0 + under_gap + cond_m.height.0;
            let height = stack_height.max(body_m.height.0);
            let width = stack_width + gap + body_m.width.0;
            let body_top = (height - body_m.height.0) / 2.0;
            let baseline = body_top + body_m.baseline.0;
            let label_x = (stack_width - label_m.width.0).max(0.0) / 2.0;
            let stack_top = (height - stack_height).max(0.0) / 2.0;
            let cond_y = stack_top + label_m.height.0 + under_gap;
            let cond_x = (stack_width - cond_m.width.0).max(0.0) / 2.0;
            AnnotatedBox {
                layout: LayoutBox::Limit(LimitBox {
                    metrics: normalize_metrics(Metrics::new(
                        Width(width),
                        Height(height),
                        Baseline(baseline),
                    )),
                    label: std::boxed::Box::new(label_box.layout.clone()),
                    condition: std::boxed::Box::new(condition.layout.clone()),
                    body: std::boxed::Box::new(body_box.layout.clone()),
                    under_gap: Height(under_gap),
                    gap: Width(gap),
                }),
                path: Some(path.clone()),
                font_size: style.font_size,
                is_leaf: false,
                children: vec![
                    (
                        Point {
                            x: label_x,
                            y: stack_top,
                        },
                        label_box,
                    ),
                    (
                        Point {
                            x: cond_x,
                            y: cond_y,
                        },
                        condition,
                    ),
                    (
                        Point {
                            x: stack_width + gap,
                            y: body_top,
                        },
                        body_box,
                    ),
                ],
            }
        }
        MathEditNode::Gradient { vars, body } => {
            let script = script_style(style);
            let sctx = ctx.with_style(&script);
            let mut var_items = Vec::new();
            for (index, var) in vars.iter().enumerate() {
                if index > 0 {
                    var_items.push(make_text_annotated(
                        ", ",
                        script.font_size,
                        TextStyle::NORMAL,
                        shaper,
                        None,
                        false,
                    ));
                }
                var_items.push(layout_node(
                    var,
                    &path.with(PathStep::GradientVar(index)),
                    &sctx,
                ));
            }
            let vars_row = make_row_annotated(var_items, 0.0, script.font_size, None);
            let nabla = make_text_annotated(
                "∇",
                style.font_size * 1.5,
                TextStyle::NORMAL,
                shaper,
                None,
                false,
            );
            let sub_layout = layout_subscript(nabla.layout.clone(), vars_row.layout.clone(), style);
            let LayoutBox::Subscript(ref sub) = sub_layout else {
                unreachable!();
            };
            let base_m = nabla.layout.metrics();
            let script_m = vars_row.layout.metrics();
            let composite_baseline = non_neg(sub.metrics.baseline.0);
            let base_y = composite_baseline - non_neg(base_m.baseline.0);
            let script_y =
                (composite_baseline + non_neg(sub.shift.0)) - non_neg(script_m.baseline.0);
            let script_x = non_neg(base_m.width.0) + non_neg(sub.gap.0);
            let operator = AnnotatedBox {
                layout: sub_layout,
                path: None,
                font_size: style.font_size,
                is_leaf: false,
                children: vec![
                    (Point { x: 0.0, y: base_y }, nabla),
                    (
                        Point {
                            x: script_x,
                            y: script_y,
                        },
                        vars_row,
                    ),
                ],
            };
            let body_box = layout_node(body, &path.with(PathStep::GradientBody), ctx);
            make_row_annotated(
                vec![operator, body_box],
                style.font_size * style.operator_gap,
                style.font_size,
                Some(path.clone()),
            )
        }
        MathEditNode::Program(steps) => layout_program_node(steps, path, ctx),
    }
}

fn non_neg(value: f32) -> f32 {
    if value.is_finite() {
        value.max(0.0)
    } else {
        0.0
    }
}

fn normalize_metrics(metrics: Metrics) -> Metrics {
    let width = non_neg(metrics.width.0);
    let height = non_neg(metrics.height.0);
    let baseline = if metrics.baseline.0.is_finite() {
        metrics.baseline.0.clamp(0.0, height)
    } else {
        0.0
    };
    Metrics::new(Width(width), Height(height), Baseline(baseline))
}

#[cfg(test)]
mod tests {
    use super::*;
    use mathcrab_render::DeterministicShaper;

    fn type_chars(editor: &mut StructEditor, s: &str) {
        for ch in s.chars() {
            editor.apply(MathEditAction::InsertChar(ch));
        }
    }

    #[test]
    fn new_empty_has_placeholder_and_no_statement() {
        let ed = StructEditor::new_empty();
        assert!(ed.has_placeholders());
        assert_eq!(ed.to_statement(), None);
        assert_eq!(ed.to_canonical_source(), PLACEHOLDER_GLYPH);
    }

    #[test]
    fn sequence_define_velocity_with_fraction() {
        // v:10*m/s -> v := 10 * (m / s)
        let mut ed = StructEditor::new_empty();
        type_chars(&mut ed, "v:10*m/s");
        assert!(!ed.has_placeholders());
        assert_eq!(ed.to_canonical_source(), "v := 10 * (m / s)");
        let stmt = ed.to_statement().expect("complete statement");
        assert_eq!(
            stmt,
            Statement::Define {
                name: "v".into(),
                expr: Expr::Binary {
                    op: BinOp::Mul,
                    lhs: Box::new(Expr::Number(10.0)),
                    rhs: Box::new(Expr::Binary {
                        op: BinOp::Div,
                        lhs: Box::new(Expr::Ident("m".into())),
                        rhs: Box::new(Expr::Ident("s".into())),
                    }),
                },
            }
        );
    }

    #[test]
    fn sequence_define_with_colon_equals_syntax() {
        // F:=mass*g -> F := mass * g
        let mut ed = StructEditor::new_empty();
        type_chars(&mut ed, "F:=mass*g");
        assert!(!ed.has_placeholders());
        assert_eq!(ed.to_canonical_source(), "F := mass * g");
        let stmt = ed.to_statement().expect("complete define");
        assert_eq!(
            stmt,
            Statement::Define {
                name: "F".into(),
                expr: Expr::Binary {
                    op: BinOp::Mul,
                    lhs: Box::new(Expr::Ident("mass".into())),
                    rhs: Box::new(Expr::Ident("g".into())),
                },
            }
        );
    }

    #[test]
    fn sequence_evaluate_f_equals() {
        // F= -> Evaluate { expr: Token("F"), unit_slot: Some(Placeholder) }
        let mut ed = StructEditor::new_empty();
        type_chars(&mut ed, "F=");
        assert!(!ed.has_placeholders());
        assert_eq!(ed.to_canonical_source(), "F =");
        assert_eq!(
            ed.to_statement(),
            Some(Statement::Evaluate(Expr::Ident("F".into())))
        );
        assert_eq!(ed.cursor().path, NodePath::single(PathStep::StmtEvalUnit));
        // Typing a unit into the unit slot works cleanly.
        type_chars(&mut ed, "N");
        assert_eq!(ed.unit_slot_source().as_deref(), Some("N"));
        assert_eq!(ed.to_canonical_source(), "F = N");
    }

    #[test]
    fn sequence_precedence_3_plus_4_div_5() {
        // 3+4/5 -> 3 + (4/5)
        let mut ed = StructEditor::new_empty();
        type_chars(&mut ed, "3+4/5");
        assert_eq!(ed.to_canonical_source(), "3 + 4 / 5");
        assert_eq!(
            ed.to_statement(),
            Some(Statement::Evaluate(Expr::Binary {
                op: BinOp::Add,
                lhs: Box::new(Expr::Number(3.0)),
                rhs: Box::new(Expr::Binary {
                    op: BinOp::Div,
                    lhs: Box::new(Expr::Number(4.0)),
                    rhs: Box::new(Expr::Number(5.0)),
                }),
            }))
        );
    }

    #[test]
    fn sequence_space_selection_expansion_fraction() {
        // 3+4 -> Space -> Space -> / -> 5 => (3 + 4) / 5
        let mut ed = StructEditor::new_empty();
        type_chars(&mut ed, "3+4");
        // Prime selects the operand first, then the enclosing expression.
        assert_eq!(
            ed.apply(MathEditAction::ExpandSelection),
            MathEditOutcome::Changed
        );
        assert!(ed.cursor().leaf_selected);
        assert_eq!(ed.selected_path(), ed.cursor().path);
        assert_eq!(
            ed.apply(MathEditAction::ExpandSelection),
            MathEditOutcome::Changed
        );
        assert_eq!(ed.selected_path(), NodePath::single(PathStep::StmtBare));
        ed.apply(MathEditAction::InsertChar('/'));
        ed.apply(MathEditAction::InsertChar('5'));
        assert_eq!(ed.to_canonical_source(), "(3 + 4) / 5");
        assert_eq!(
            ed.to_statement(),
            Some(Statement::Evaluate(Expr::Binary {
                op: BinOp::Div,
                lhs: Box::new(Expr::Binary {
                    op: BinOp::Add,
                    lhs: Box::new(Expr::Number(3.0)),
                    rhs: Box::new(Expr::Number(4.0)),
                }),
                rhs: Box::new(Expr::Number(5.0)),
            }))
        );
    }

    /// Typing `keys`, committing and reopening the region must keep both the
    /// tree and its evaluation order.
    fn assert_round_trip(keys: &str, source: &str) {
        let mut ed = StructEditor::new_empty();
        type_chars(&mut ed, keys);
        assert_eq!(ed.to_canonical_source(), source, "typed {keys:?}");
        let reopened = StructEditor::from_source(source).expect("canonical source parses");
        assert_eq!(reopened.stmt(), ed.stmt(), "reopened {source:?}");
        assert_eq!(reopened.to_canonical_source(), source);
    }

    #[test]
    fn structural_grouping_round_trips_without_gaining_parentheses() {
        assert_round_trip("9.81*m/s^2", "9.81 * (m / s^2)");
        assert_round_trip("2/3-x", "2 / (3 - x)");
        assert_round_trip("a^2+1", "a^(2 + 1)");
        assert_round_trip("-a/b", "-(a / b)");
        assert_round_trip("a+b  /c", "(a + b) / c");
    }

    #[test]
    fn typed_parentheses_survive_the_round_trip() {
        assert_round_trip("(a+b)  /c", "((a + b)) / c");
        assert_round_trip("2/(3-x)", "2 / ((3 - x))");
        assert_round_trip("a*(b/c)", "a * ((b / c))");
        assert_round_trip("(a+b)*c", "(a + b) * c");
        assert_round_trip("(a)/c", "(a) / c");
    }

    #[test]
    fn factor_after_a_nested_fraction_keeps_its_place() {
        let mut ed = StructEditor::new_empty();
        type_chars(&mut ed, "a*b/c");
        ed.apply(MathEditAction::MoveRight);
        type_chars(&mut ed, "*d");
        let source = ed.to_canonical_source();
        assert_eq!(source, "a * (b / c * d)");
        assert_eq!(
            StructEditor::from_source(&source).unwrap().stmt(),
            ed.stmt()
        );
    }

    #[test]
    fn comma_starts_a_step_range_outside_calls() {
        assert_round_trip("x:-5,-4.9..5", "x := -5, -4.9 .. 5");
        assert_round_trip("i:0..n", "i := 0..n");
        let mut ed = StructEditor::new_empty();
        type_chars(&mut ed, "x:0,0.5..2");
        let MathEditStmt::Define { rhs, .. } = ed.stmt() else {
            panic!("definition expected");
        };
        assert!(matches!(rhs, MathEditNode::Range { next: Some(_), .. }));
        // Inside a call the comma still separates arguments.
        let mut ed = StructEditor::new_empty();
        type_chars(&mut ed, "atan2(1,2");
        assert_eq!(ed.to_canonical_source(), "atan2(1, 2)");
    }

    #[test]
    fn typed_comparisons_are_strict_until_completed() {
        for (keys, source) in [
            ("x<3", "x < 3"),
            ("x>3", "x > 3"),
            ("x<=3", "x <= 3"),
            ("x>=3", "x >= 3"),
            ("x<>3", "x != 3"),
        ] {
            assert_round_trip(keys, source);
        }
    }

    #[test]
    fn logical_connectives_join_comparisons_with_the_right_precedence() {
        let mut ed = StructEditor::new_empty();
        type_chars(&mut ed, "a<b");
        ed.apply(MathEditAction::InsertLogical(LogicalOp::And));
        type_chars(&mut ed, "c>d");
        ed.apply(MathEditAction::InsertLogical(LogicalOp::Or));
        type_chars(&mut ed, "x");
        assert_eq!(ed.to_canonical_source(), "a < b && c > d || x");
        // Joining an explicitly selected disjunction needs parentheses.
        let mut ed = StructEditor::new_empty();
        type_chars(&mut ed, "p");
        ed.apply(MathEditAction::InsertLogical(LogicalOp::Or));
        type_chars(&mut ed, "q  ");
        ed.apply(MathEditAction::InsertLogical(LogicalOp::And));
        type_chars(&mut ed, "r");
        assert_eq!(ed.to_canonical_source(), "(p || q) && r");
    }

    #[test]
    fn selected_leaf_is_replaced_or_wrapped_on_its_own() {
        let mut ed = StructEditor::new_empty();
        type_chars(&mut ed, "a+foo x");
        assert_eq!(ed.to_canonical_source(), "a + x");
        let mut ed = StructEditor::new_empty();
        type_chars(&mut ed, "a*foo +1");
        assert_eq!(ed.to_canonical_source(), "a * (foo + 1)");
        let mut ed = StructEditor::new_empty();
        type_chars(&mut ed, "a+foo ");
        ed.apply(MathEditAction::Backspace);
        assert_eq!(ed.to_canonical_source(), "a + ▯");
    }

    #[test]
    fn comma_in_a_matrix_cell_starts_a_step_range() {
        let mut ed = StructEditor::new_empty();
        ed.apply(MathEditAction::InsertMatrix { rows: 1, cols: 2 });
        type_chars(&mut ed, "1,2");
        ed.apply(MathEditAction::NextSlot);
        type_chars(&mut ed, "4");
        assert_eq!(ed.to_canonical_source(), "[(1, 2 .. 4), ▯;]");
        let round = StructEditor::from_source("[(1, 2 .. 4), 5;]").unwrap();
        assert_eq!(round.to_canonical_source(), "[(1, 2 .. 4), 5;]");
        let MathEditStmt::Bare(MathEditNode::Matrix { rows, cols, cells }) = round.stmt() else {
            panic!("expected a matrix");
        };
        assert_eq!((*rows, *cols), (1, 2));
        assert!(matches!(cells[0], MathEditNode::Range { .. }));
    }

    #[test]
    fn one_row_matrix_keeps_its_shape_after_committing() {
        let mut ed = StructEditor::new_empty();
        ed.apply(MathEditAction::InsertMatrix { rows: 1, cols: 3 });
        for (index, digit) in ["1", "2", "3"].into_iter().enumerate() {
            if index > 0 {
                ed.apply(MathEditAction::NextSlot);
            }
            type_chars(&mut ed, digit);
        }
        let source = ed.to_canonical_source();
        assert_eq!(source, "[1, 2, 3;]");
        let round = StructEditor::from_source(&source).unwrap();
        let MathEditStmt::Bare(MathEditNode::Matrix { rows, cols, .. }) = round.stmt() else {
            panic!("expected a matrix");
        };
        assert_eq!((*rows, *cols), (1, 3));
    }

    #[test]
    fn tab_in_the_last_matrix_cell_appends_a_row() {
        let mut ed = StructEditor::new_empty();
        ed.apply(MathEditAction::InsertMatrix { rows: 1, cols: 2 });
        type_chars(&mut ed, "1");
        ed.apply(MathEditAction::NextSlot);
        type_chars(&mut ed, "2");
        ed.apply(MathEditAction::NextSlot);
        type_chars(&mut ed, "3");
        ed.apply(MathEditAction::NextSlot);
        type_chars(&mut ed, "4");
        assert_eq!(ed.to_canonical_source(), "[1, 2; 3, 4]");
    }

    #[test]
    fn closing_brace_inserts_an_if_statement() {
        let mut ed = StructEditor::new_empty();
        type_chars(&mut ed, "f(x):}x<0");
        assert!(matches!(
            ed.stmt(),
            MathEditStmt::Define { rhs: MathEditNode::Program(steps), .. }
                if matches!(steps.as_slice(), [ProgramStepEdit::If { .. }])
        ));
    }

    #[test]
    fn sequence_space_char_also_expands_selection() {
        let mut ed = StructEditor::new_empty();
        type_chars(&mut ed, "a+b  /c");
        assert_eq!(ed.to_canonical_source(), "(a + b) / c");
        let mut ed = StructEditor::new_empty();
        type_chars(&mut ed, "a+b /c");
        assert_eq!(ed.to_canonical_source(), "a + b / c");
    }

    #[test]
    fn sequence_sqrt_pythagorean_with_right_exit() {
        // \3^2 -> Right -> +4^2 => sqrt(3^2 + 4^2)
        let mut ed = StructEditor::new_empty();
        type_chars(&mut ed, "\\3^2");
        assert_eq!(
            ed.apply(MathEditAction::MoveRight),
            MathEditOutcome::Changed
        );
        type_chars(&mut ed, "+4^2");
        assert_eq!(ed.to_canonical_source(), "sqrt(3^2 + 4^2)");
        assert!(ed.to_statement().is_some());
    }

    #[test]
    fn sequence_greek_ctrl_g_pi() {
        let mut ed = StructEditor::new_empty();
        ed.apply(MathEditAction::InsertChar('p'));
        assert_eq!(
            ed.apply(MathEditAction::ToggleGreek),
            MathEditOutcome::Changed
        );
        assert_eq!(ed.to_canonical_source(), "π");
        assert_eq!(
            ed.to_statement(),
            Some(Statement::Evaluate(Expr::Ident("π".into())))
        );
        // Toggling again restores Latin `p`.
        assert_eq!(
            ed.apply(MathEditAction::ToggleGreek),
            MathEditOutcome::Changed
        );
        assert_eq!(ed.to_canonical_source(), "p");
    }

    #[test]
    fn sequence_function_call_sin_x() {
        let mut ed = StructEditor::new_empty();
        type_chars(&mut ed, "sin(x");
        assert_eq!(ed.to_canonical_source(), "sin(x)");
        assert_eq!(
            ed.to_statement(),
            Some(Statement::Evaluate(Expr::Call {
                name: "sin".into(),
                args: vec![Expr::Ident("x".into())],
            }))
        );
    }

    #[test]
    fn sequence_multi_arg_function_call_and_define_function() {
        let mut ed = StructEditor::new_empty();
        type_chars(&mut ed, "f(x,y)");
        ed.apply(MathEditAction::InsertChar(':'));
        type_chars(&mut ed, "x+y");
        assert_eq!(ed.to_canonical_source(), "f(x, y) := x + y");
        assert_eq!(
            ed.to_statement(),
            Some(Statement::DefineFunction {
                name: "f".into(),
                params: vec!["x".into(), "y".into()],
                body: Expr::Binary {
                    op: BinOp::Add,
                    lhs: Box::new(Expr::Ident("x".into())),
                    rhs: Box::new(Expr::Ident("y".into())),
                },
            })
        );
    }

    #[test]
    fn sequence_matrix_insert_and_add_row_col() {
        let mut ed = StructEditor::new_empty();
        assert_eq!(
            ed.apply(MathEditAction::InsertMatrix { rows: 2, cols: 2 }),
            MathEditOutcome::Changed
        );
        type_chars(&mut ed, "1");
        assert_eq!(ed.apply(MathEditAction::NextSlot), MathEditOutcome::Changed);
        type_chars(&mut ed, "2");
        assert_eq!(
            ed.apply(MathEditAction::MatrixAddCol),
            MathEditOutcome::Changed
        );
        type_chars(&mut ed, "3");
        assert_eq!(
            ed.apply(MathEditAction::MatrixAddRow),
            MathEditOutcome::Changed
        );
        type_chars(&mut ed, "6");

        match ed.stmt() {
            MathEditStmt::Bare(MathEditNode::Matrix { rows, cols, cells }) => {
                assert_eq!(*rows, 3);
                assert_eq!(*cols, 3);
                assert_eq!(cells.len(), 9);
                assert_eq!(cells[0], MathEditNode::Token("1".into()));
                assert_eq!(cells[1], MathEditNode::Token("2".into()));
                assert_eq!(cells[2], MathEditNode::Token("3".into()));
                assert_eq!(cells[5], MathEditNode::Token("6".into()));
            }
            other => panic!("expected 3x3 matrix, got {other:?}"),
        }
    }

    #[test]
    fn matrix_vertical_navigation() {
        let mut ed = StructEditor::new_empty();
        ed.apply(MathEditAction::InsertMatrix { rows: 2, cols: 2 });
        type_chars(&mut ed, "1");
        assert_eq!(ed.apply(MathEditAction::MoveDown), MathEditOutcome::Changed);
        type_chars(&mut ed, "3");
        assert_eq!(ed.apply(MathEditAction::MoveUp), MathEditOutcome::Changed);
        assert_eq!(
            ed.cursor().path,
            NodePath(vec![
                PathStep::StmtBare,
                PathStep::MatrixCell { row: 0, col: 0 }
            ])
        );
    }

    #[test]
    fn backspace_dissolves_empty_fraction_to_numerator() {
        let mut ed = StructEditor::new_empty();
        type_chars(&mut ed, "42/");
        assert!(ed.has_placeholders());
        assert_eq!(
            ed.apply(MathEditAction::Backspace),
            MathEditOutcome::Changed
        );
        assert!(!ed.has_placeholders());
        assert_eq!(ed.to_canonical_source(), "42");
        assert_eq!(ed.cursor().caret, 2);
    }

    #[test]
    fn backspace_dissolves_empty_power_to_base() {
        let mut ed = StructEditor::new_empty();
        type_chars(&mut ed, "x^");
        assert_eq!(
            ed.apply(MathEditAction::Backspace),
            MathEditOutcome::Changed
        );
        assert_eq!(ed.to_canonical_source(), "x");
    }

    #[test]
    fn a_superscript_character_types_a_power() {
        let mut ed = StructEditor::new_empty();
        type_chars(&mut ed, "x²+1");
        assert_eq!(ed.to_canonical_source(), "x^2 + 1");
        let mut twelve = StructEditor::new_empty();
        type_chars(&mut twelve, "x¹²");
        assert_eq!(twelve.to_canonical_source(), "x^12");
        let mut selected = StructEditor::new_empty();
        type_chars(&mut selected, "a+b");
        selected.apply(MathEditAction::ExpandSelection);
        selected.apply(MathEditAction::ExpandSelection);
        type_chars(&mut selected, "³");
        assert_eq!(selected.to_canonical_source(), "(a + b)^3");
        let mut text = StructEditor::new_empty();
        type_chars(&mut text, "\"m²");
        assert_eq!(text.to_canonical_source(), "\"m²\"");
    }

    #[test]
    fn deleting_a_superscript_character_leaves_the_exponent_box() {
        let mut ed = StructEditor::new_empty();
        type_chars(&mut ed, "x²");
        ed.apply(MathEditAction::Backspace);
        assert_eq!(ed.to_canonical_source(), format!("x^{PLACEHOLDER_GLYPH}"));
        type_chars(&mut ed, "5");
        assert_eq!(ed.to_canonical_source(), "x^5");
        ed.apply(MathEditAction::Backspace);
        ed.apply(MathEditAction::Backspace);
        assert_eq!(ed.to_canonical_source(), "x");
    }

    #[test]
    fn a_superscript_character_is_one_undo_step() {
        let mut ed = StructEditor::new_empty();
        type_chars(&mut ed, "x²");
        ed.apply(MathEditAction::Undo);
        assert_eq!(ed.to_canonical_source(), "x");
    }

    #[test]
    fn superscript_characters_in_source_become_powers() {
        assert_eq!(raised_digits_as_powers("9.81·m·s⁻²"), "9.81·m·s^-2");
        assert_eq!(raised_digits_as_powers("x¹²+y⁴⁹"), "x^12+y^49");
        assert_eq!(raised_digits_as_powers("\"m²\"+a³"), "\"m²\"+a^3");
        assert_eq!(raised_digits_as_powers("a+b"), "a+b");
    }

    #[test]
    fn backspace_dissolves_empty_define_to_bare() {
        let mut ed = StructEditor::new_empty();
        type_chars(&mut ed, "v:");
        assert!(matches!(ed.stmt(), MathEditStmt::Define { .. }));
        assert_eq!(
            ed.apply(MathEditAction::Backspace),
            MathEditOutcome::Changed
        );
        assert!(matches!(ed.stmt(), MathEditStmt::Bare(_)));
        assert_eq!(ed.to_canonical_source(), "v");
    }

    #[test]
    fn backspace_dissolves_empty_call_back_to_identifier() {
        let mut ed = StructEditor::new_empty();
        type_chars(&mut ed, "cos(");
        assert_eq!(
            ed.apply(MathEditAction::Backspace),
            MathEditOutcome::Changed
        );
        assert_eq!(ed.to_canonical_source(), "cos");
    }

    #[test]
    fn backspace_removes_extra_call_argument() {
        let mut ed = StructEditor::new_empty();
        type_chars(&mut ed, "max(1,");
        assert_eq!(
            ed.apply(MathEditAction::Backspace),
            MathEditOutcome::Changed
        );
        assert_eq!(ed.to_canonical_source(), "max(1)");
    }

    #[test]
    fn backspace_dissolves_empty_sqrt_parens_abs() {
        let mut ed = StructEditor::new_empty();
        ed.apply(MathEditAction::InsertChar('\\'));
        ed.apply(MathEditAction::Backspace);
        assert_eq!(ed.stmt(), &MathEditStmt::Bare(MathEditNode::Placeholder));

        ed.apply(MathEditAction::InsertChar('('));
        type_chars(&mut ed, "x");
        ed.apply(MathEditAction::MoveLeft);
        ed.apply(MathEditAction::Backspace);
        assert_eq!(ed.to_canonical_source(), "x");

        ed.apply(MathEditAction::InsertChar('|'));
        ed.apply(MathEditAction::MoveLeft);
        ed.apply(MathEditAction::Backspace);
        assert_eq!(ed.to_canonical_source(), "x");
    }

    #[test]
    fn enter_returns_commit_and_advance_never_newline() {
        let mut ed = StructEditor::new_empty();
        type_chars(&mut ed, "x:5");
        let before = ed.stmt().clone();
        assert_eq!(
            ed.apply(MathEditAction::Commit),
            MathEditOutcome::CommitAndAdvance
        );
        assert_eq!(ed.stmt(), &before);
        // Raw '\n' via InsertChar is also ignored.
        assert_eq!(
            ed.apply(MathEditAction::InsertChar('\n')),
            MathEditOutcome::NoOp
        );
        assert_eq!(ed.to_canonical_source(), "x := 5");
    }

    #[test]
    fn tab_and_shift_tab_navigate_all_slots() {
        let mut ed = StructEditor::new_empty();
        type_chars(&mut ed, "a/b");
        assert_eq!(
            ed.cursor().path,
            NodePath(vec![PathStep::StmtBare, PathStep::FractionDen])
        );
        assert_eq!(ed.apply(MathEditAction::PrevSlot), MathEditOutcome::Changed);
        assert_eq!(
            ed.cursor().path,
            NodePath(vec![PathStep::StmtBare, PathStep::FractionNum])
        );
        assert_eq!(ed.apply(MathEditAction::NextSlot), MathEditOutcome::Changed);
        assert_eq!(
            ed.cursor().path,
            NodePath(vec![PathStep::StmtBare, PathStep::FractionDen])
        );
        // Tab wraps from the last slot to the first, and back.
        assert_eq!(ed.apply(MathEditAction::NextSlot), MathEditOutcome::Changed);
        assert_eq!(
            ed.cursor().path,
            NodePath(vec![PathStep::StmtBare, PathStep::FractionNum])
        );
        assert_eq!(ed.apply(MathEditAction::PrevSlot), MathEditOutcome::Changed);
        assert_eq!(
            ed.cursor().path,
            NodePath(vec![PathStep::StmtBare, PathStep::FractionDen])
        );
    }

    #[test]
    fn arrow_up_down_navigate_fraction_and_power() {
        let mut ed = StructEditor::new_empty();
        type_chars(&mut ed, "1/2");
        assert_eq!(ed.apply(MathEditAction::MoveUp), MathEditOutcome::Changed);
        assert_eq!(
            ed.cursor().path,
            NodePath(vec![PathStep::StmtBare, PathStep::FractionNum])
        );
        assert_eq!(ed.apply(MathEditAction::MoveDown), MathEditOutcome::Changed);
        assert_eq!(
            ed.cursor().path,
            NodePath(vec![PathStep::StmtBare, PathStep::FractionDen])
        );

        let mut p = StructEditor::new_empty();
        type_chars(&mut p, "x^2");
        assert_eq!(p.apply(MathEditAction::MoveDown), MathEditOutcome::Changed);
        assert_eq!(
            p.cursor().path,
            NodePath(vec![PathStep::StmtBare, PathStep::PowerBase])
        );
        assert_eq!(p.apply(MathEditAction::MoveUp), MathEditOutcome::Changed);
        assert_eq!(
            p.cursor().path,
            NodePath(vec![PathStep::StmtBare, PathStep::PowerExp])
        );
    }

    #[test]
    fn undo_and_redo_restore_tree_and_cursor() {
        let mut ed = StructEditor::new_empty();
        assert!(!ed.can_undo());
        type_chars(&mut ed, "a+b");
        assert!(ed.can_undo());
        assert_eq!(ed.to_canonical_source(), "a + b");
        assert_eq!(ed.apply(MathEditAction::Undo), MathEditOutcome::Changed);
        assert!(ed.has_placeholders());
        assert!(ed.can_redo());
        assert_eq!(ed.apply(MathEditAction::Redo), MathEditOutcome::Changed);
        assert_eq!(ed.to_canonical_source(), "a + b");
    }

    #[test]
    fn nth_root_converts_to_fractional_power_and_layouts_with_index() {
        let mut ed = StructEditor::new_empty();
        type_chars(&mut ed, "8");
        assert_eq!(ed.apply(MathEditAction::NthRoot), MathEditOutcome::Changed);
        type_chars(&mut ed, "3");
        assert!(!ed.has_placeholders());
        assert_eq!(ed.to_canonical_source(), "8^(1 / 3)");
        assert!(ed.to_statement().is_some());

        let style = LayoutStyle::default();
        let shaper = DeterministicShaper::default();
        let (layout, slots) = ed.to_layout_box(&style, &shaper);
        assert!(matches!(layout, LayoutBox::Radical(ref r) if r.index.is_some()));
        assert!(
            slots
                .rect_for(&NodePath(vec![PathStep::StmtBare, PathStep::NthRootIndex]))
                .is_some()
        );
        assert!(
            slots
                .rect_for(&NodePath(vec![
                    PathStep::StmtBare,
                    PathStep::NthRootRadicand
                ]))
                .is_some()
        );
    }

    #[test]
    fn indexing_single_and_multi_dimensional() {
        let mut ed = StructEditor::new_empty();
        type_chars(&mut ed, "A[i,j");
        assert_eq!(ed.to_canonical_source(), "A[i, j]");
        assert_eq!(
            ed.to_statement(),
            Some(Statement::Evaluate(Expr::Index {
                target: Box::new(Expr::Ident("A".into())),
                indices: vec![Expr::Ident("i".into()), Expr::Ident("j".into())],
            }))
        );
    }

    #[test]
    fn unary_minus_at_placeholder_and_precedence() {
        let mut ed = StructEditor::new_empty();
        type_chars(&mut ed, "-5+2");
        assert_eq!(ed.to_canonical_source(), "-5 + 2");
        assert_eq!(
            ed.to_statement(),
            Some(Statement::Evaluate(Expr::Binary {
                op: BinOp::Add,
                lhs: Box::new(Expr::Neg(Box::new(Expr::Number(5.0)))),
                rhs: Box::new(Expr::Number(2.0)),
            }))
        );
    }

    #[test]
    fn multiplication_then_addition_climbs_precedence() {
        // a*b+c -> (a * b) + c
        let mut ed = StructEditor::new_empty();
        type_chars(&mut ed, "a*b+c");
        assert_eq!(ed.to_canonical_source(), "a * b + c");
        assert_eq!(
            ed.to_statement(),
            Some(Statement::Evaluate(Expr::Binary {
                op: BinOp::Add,
                lhs: Box::new(Expr::Binary {
                    op: BinOp::Mul,
                    lhs: Box::new(Expr::Ident("a".into())),
                    rhs: Box::new(Expr::Ident("b".into())),
                }),
                rhs: Box::new(Expr::Ident("c".into())),
            }))
        );
    }

    #[test]
    fn addition_then_multiplication_binds_tighter() {
        // a+b*c -> a + (b * c)
        let mut ed = StructEditor::new_empty();
        type_chars(&mut ed, "a+b*c");
        assert_eq!(ed.to_canonical_source(), "a + b * c");
        assert_eq!(
            ed.to_statement(),
            Some(Statement::Evaluate(Expr::Binary {
                op: BinOp::Add,
                lhs: Box::new(Expr::Ident("a".into())),
                rhs: Box::new(Expr::Binary {
                    op: BinOp::Mul,
                    lhs: Box::new(Expr::Ident("b".into())),
                    rhs: Box::new(Expr::Ident("c".into())),
                }),
            }))
        );
    }

    #[test]
    fn from_source_and_from_statement_round_trip() {
        let ed = StructEditor::from_source("F := 3 * 9.81 / 2^2").expect("valid source");
        assert!(!ed.has_placeholders());
        assert_eq!(ed.to_canonical_source(), "F := 3 * 9.81 / 2^2");
        let stmt = ed.to_statement().expect("round-trip statement");
        let ed2 = StructEditor::from_statement(&stmt);
        assert_eq!(ed2.to_statement(), Some(stmt));
    }

    #[test]
    fn from_source_empty_returns_placeholder() {
        let ed = StructEditor::from_source("   ").expect("empty ok");
        assert!(ed.has_placeholders());
        assert_eq!(ed.to_statement(), None);
    }

    #[test]
    fn layout_box_and_slot_map_hit_test_and_caret() {
        let mut ed = StructEditor::new_empty();
        type_chars(&mut ed, "12/345");
        let style = LayoutStyle::default();
        let shaper = DeterministicShaper::default();
        let (layout, slots) = ed.to_layout_box(&style, &shaper);
        assert!(matches!(layout, LayoutBox::Fraction(_)));

        let num_path = NodePath(vec![PathStep::StmtBare, PathStep::FractionNum]);
        let den_path = NodePath(vec![PathStep::StmtBare, PathStep::FractionDen]);
        let num_rect = slots.rect_for(&num_path).expect("num rect");
        let den_rect = slots.rect_for(&den_path).expect("den rect");
        assert!(
            num_rect.bottom() < den_rect.y,
            "numerator should sit above denominator"
        );

        // Click inside numerator places cursor on numerator.
        let click = Point {
            x: num_rect.x + num_rect.width * 0.5,
            y: num_rect.y + num_rect.height * 0.5,
        };
        assert!(ed.place_cursor_at_point(click, &slots, &shaper));
        assert_eq!(ed.cursor().path, num_path);

        let caret = ed.caret_rect(&slots, &shaper, 1.5).expect("caret rect");
        assert!(caret.x >= num_rect.x && caret.x <= num_rect.right());
        assert!(caret.height > 0.0);
    }

    #[test]
    fn delete_action_removes_forward_char_and_unwraps_placeholder() {
        let mut ed = StructEditor::new_empty();
        type_chars(&mut ed, "ab");
        ed.apply(MathEditAction::MoveLeft);
        assert_eq!(ed.apply(MathEditAction::Delete), MathEditOutcome::Changed);
        assert_eq!(ed.to_canonical_source(), "a");

        // Deleting empty denominator unwraps fraction.
        ed.apply(MathEditAction::InsertChar('/'));
        assert_eq!(ed.apply(MathEditAction::Delete), MathEditOutcome::Changed);
        assert_eq!(ed.to_canonical_source(), "a");
    }

    #[test]
    fn shrink_selection_returns_to_leaf() {
        let mut ed = StructEditor::new_empty();
        type_chars(&mut ed, "a+b");
        for _ in 0..2 {
            assert_eq!(
                ed.apply(MathEditAction::ExpandSelection),
                MathEditOutcome::Changed
            );
        }
        assert_eq!(ed.cursor().selection_depth, 1);
        assert_eq!(
            ed.apply(MathEditAction::ShrinkSelection),
            MathEditOutcome::Changed
        );
        assert_eq!(ed.cursor().selection_depth, 0);
        assert!(ed.cursor().has_selection());
        assert_eq!(
            ed.apply(MathEditAction::ShrinkSelection),
            MathEditOutcome::Changed
        );
        assert!(!ed.cursor().has_selection());
        assert_eq!(
            ed.apply(MathEditAction::ShrinkSelection),
            MathEditOutcome::NoOp
        );
    }

    #[test]
    fn abs_wraps_and_converts_to_abs_call() {
        let mut ed = StructEditor::new_empty();
        type_chars(&mut ed, "|x");
        assert_eq!(ed.to_canonical_source(), "abs(x)");
        assert_eq!(
            ed.to_statement(),
            Some(Statement::Evaluate(Expr::Call {
                name: "abs".into(),
                args: vec![Expr::Ident("x".into())],
            }))
        );
    }

    #[test]
    fn equals_behind_a_complete_definition_shows_its_value() {
        let mut ed = StructEditor::new_empty();
        type_chars(&mut ed, "x:10");
        assert_eq!(
            ed.apply(MathEditAction::InsertChar('=')),
            MathEditOutcome::Changed
        );
        assert!(ed.stmt().shows_value());
    }

    #[test]
    fn layout_box_for_define_and_matrix_has_all_slots() {
        let mut ed = StructEditor::new_empty();
        type_chars(&mut ed, "M:");
        ed.apply(MathEditAction::InsertMatrix { rows: 2, cols: 2 });
        let style = LayoutStyle::default();
        let shaper = DeterministicShaper::default();
        let (layout, slots) = ed.to_layout_box(&style, &shaper);
        assert!(matches!(layout, LayoutBox::Row(_)));
        assert!(
            slots
                .rect_for(&NodePath::single(PathStep::StmtDefineLhs))
                .is_some()
        );
        for r in 0..2 {
            for c in 0..2 {
                let p = NodePath(vec![
                    PathStep::StmtDefineRhs,
                    PathStep::MatrixCell { row: r, col: c },
                ]);
                assert!(
                    slots.rect_for(&p).is_some(),
                    "missing matrix cell ({r}, {c})"
                );
            }
        }
    }

    #[test]
    fn to_layout_box_with_eval_places_unit_slot_after_result_without_overlap() {
        let mut ed = StructEditor::new_empty();
        type_chars(&mut ed, "F=");
        let style = LayoutStyle::default();
        let shaper = DeterministicShaper::default();
        let (_, slots_plain) = ed.to_layout_box(&style, &shaper);
        let (_, slots_eval) = ed.to_layout_box_with_eval(&style, &shaper, Some("735.8 N"));
        let unit_path = NodePath::single(PathStep::StmtEvalUnit);
        let plain_rect = slots_plain.rect_for(&unit_path).expect("unit slot rect");
        let eval_rect = slots_eval.rect_for(&unit_path).expect("unit slot rect");
        assert!(
            eval_rect.x > plain_rect.x + 10.0,
            "unit slot must shift cleanly to the right of embedded eval text: plain={} eval={}",
            plain_rect.x,
            eval_rect.x
        );
    }

    #[test]
    fn insert_compare_range_and_vector_actions() {
        for (op, sym) in [
            (CompareOp::Eq, "=="),
            (CompareOp::Ne, "!="),
            (CompareOp::Le, "<="),
            (CompareOp::Ge, ">="),
        ] {
            let mut ed = StructEditor::new_empty();
            type_chars(&mut ed, "x");
            assert_eq!(
                ed.apply(MathEditAction::InsertCompare(op)),
                MathEditOutcome::Changed
            );
            type_chars(&mut ed, "5");
            assert_eq!(ed.to_canonical_source(), format!("x {sym} 5"));
        }

        let mut ed_range = StructEditor::new_empty();
        type_chars(&mut ed_range, "0");
        assert_eq!(
            ed_range.apply(MathEditAction::InsertRange),
            MathEditOutcome::Changed
        );
        type_chars(&mut ed_range, "10");
        assert_eq!(ed_range.to_canonical_source(), "0..10");

        let mut ed_vec = StructEditor::new_empty();
        type_chars(&mut ed_vec, "3");
        assert_eq!(
            ed_vec.apply(MathEditAction::InsertVector),
            MathEditOutcome::Changed
        );
        assert!(matches!(
            ed_vec.stmt(),
            MathEditStmt::Bare(MathEditNode::Matrix {
                rows: 2,
                cols: 1,
                ..
            })
        ));
        assert_eq!(
            ed_vec.apply(MathEditAction::NextSlot),
            MathEditOutcome::Changed
        );
        type_chars(&mut ed_vec, "4");
        assert_eq!(ed_vec.to_canonical_source(), "[3; 4]");
    }

    #[test]
    fn logical_glyphs_and_active_edit_unit_styling() {
        let style = LayoutStyle::default();
        let shaper = DeterministicShaper::default();

        // Logical glyphs match mathcrab-render: ∧, ∨, ¬
        let stmt = mathcrab_parser::parse_statement("(!a && b) || c").unwrap();
        let ed = StructEditor::from_statement(&stmt);
        let (layout, _) = ed.to_layout_box(&style, &shaper);
        let mut texts = Vec::new();
        fn collect_texts(b: &LayoutBox, out: &mut Vec<(String, bool)>) {
            match b {
                LayoutBox::Text(t) => out.push((t.text.to_string(), t.style.italic)),
                LayoutBox::Row(r) => {
                    for c in &r.children {
                        collect_texts(c, out);
                    }
                }
                LayoutBox::Fraction(f) => {
                    collect_texts(&f.numerator, out);
                    collect_texts(&f.denominator, out);
                }
                LayoutBox::Superscript(s) => {
                    collect_texts(&s.base, out);
                    collect_texts(&s.script, out);
                }
                LayoutBox::Subscript(s) => {
                    collect_texts(&s.base, out);
                    collect_texts(&s.script, out);
                }
                LayoutBox::Radical(r) => {
                    if let Some(i) = &r.index {
                        collect_texts(i, out);
                    }
                    collect_texts(&r.radicand, out);
                }
                LayoutBox::Matrix(m) => {
                    for row in &m.rows {
                        for cell in row {
                            collect_texts(cell, out);
                        }
                    }
                }
                _ => {}
            }
        }
        collect_texts(&layout, &mut texts);
        assert!(texts.iter().any(|(t, _)| t == "¬"));
        assert!(texts.iter().any(|(t, _)| t == "∧"));
        assert!(texts.iter().any(|(t, _)| t == "∨"));

        // Unit tokens and non-empty unit_slot tokens emit upright (`italic: false`).
        let mut ed_unit = StructEditor::new_empty();
        type_chars(&mut ed_unit, "F:=10*N");
        let unit_pred = |s: &str| s == "N";
        let (unit_layout, _) =
            ed_unit.to_layout_box_with_eval_and_units(&style, &shaper, None, Some(&unit_pred));
        let mut unit_texts = Vec::new();
        collect_texts(&unit_layout, &mut unit_texts);
        assert!(
            unit_texts.iter().any(|(t, italic)| t == "F" && *italic),
            "variable F should be italic"
        );
        assert!(
            unit_texts.iter().any(|(t, italic)| t == "N" && *italic),
            "unit N should be bold italic"
        );

        let mut ed_eval = StructEditor::new_empty();
        type_chars(&mut ed_eval, "F=");
        type_chars(&mut ed_eval, "kN");
        let (eval_layout, _) = ed_eval.to_layout_box_with_eval_and_units(
            &style,
            &shaper,
            Some("10 N"),
            Some(&unit_pred),
        );
        let mut eval_texts = Vec::new();
        collect_texts(&eval_layout, &mut eval_texts);
        assert!(
            eval_texts.iter().any(|(t, italic)| t == "kN" && *italic),
            "unit_slot token kN should be bold italic"
        );
    }

    fn sample_layout(editor: &StructEditor) -> (LayoutBox, SlotMap) {
        let style = LayoutStyle::default();
        let shaper = DeterministicShaper::default();
        editor.to_layout_box(&style, &shaper)
    }

    fn root_node(editor: &StructEditor) -> &MathEditNode {
        match editor.stmt() {
            MathEditStmt::Bare(node) => node,
            MathEditStmt::Evaluate { expr, .. } => expr,
            other => panic!("expected bare/evaluate root, got {other:?}"),
        }
    }

    fn first_expr_layout(layout: LayoutBox) -> LayoutBox {
        match layout {
            LayoutBox::Row(mut row) if row.children.len() >= 2 => row.children.remove(0),
            other => other,
        }
    }

    #[test]
    fn calculus_templates_tab_order_and_evaluation() {
        let mut ed = StructEditor::new_empty();
        assert_eq!(
            ed.apply(MathEditAction::InsertIntegral),
            MathEditOutcome::Changed
        );
        assert_eq!(
            ed.cursor().path,
            NodePath(vec![PathStep::StmtBare, PathStep::IntegralLower])
        );
        type_chars(&mut ed, "0");
        assert_eq!(ed.apply(MathEditAction::NextSlot), MathEditOutcome::Changed);
        assert_eq!(
            ed.cursor().path,
            NodePath(vec![PathStep::StmtBare, PathStep::IntegralUpper])
        );
        type_chars(&mut ed, "1");
        assert_eq!(ed.apply(MathEditAction::NextSlot), MathEditOutcome::Changed);
        type_chars(&mut ed, "x^2");
        assert_eq!(ed.apply(MathEditAction::NextSlot), MathEditOutcome::Changed);
        assert_eq!(
            ed.cursor().path,
            NodePath(vec![PathStep::StmtBare, PathStep::IntegralVar])
        );
        type_chars(&mut ed, "x");
        assert!(!ed.has_placeholders());
        assert_eq!(ed.to_canonical_source(), "∫(x^2, x, 0, 1)");
        let statement = ed.to_statement().expect("integral statement");
        assert!(matches!(
            &statement,
            Statement::Evaluate(Expr::Integral { var, .. }) if var == "x"
        ));
        let mut env = mathcrab_core::Environment::new();
        let value = env.exec(&statement).expect("numeric integral evaluates");
        let mathcrab_core::Value::Number(number) = value else {
            panic!("expected numeric integral value");
        };
        assert!((number.re() - 1.0 / 3.0).abs() < 1e-5, "{number:?}");

        let (layout, slots) = sample_layout(&ed);
        assert!(matches!(layout, LayoutBox::Integral(_)));
        for step in [
            PathStep::IntegralLower,
            PathStep::IntegralUpper,
            PathStep::IntegralBody,
            PathStep::IntegralVar,
        ] {
            assert!(
                slots
                    .rect_for(&NodePath(vec![PathStep::StmtBare, step.clone()]))
                    .is_some(),
                "missing slot {step:?}"
            );
        }

        let mut deriv = StructEditor::new_empty();
        deriv.apply(MathEditAction::InsertDerivative { partial: false });
        assert_eq!(
            deriv.cursor().path,
            NodePath(vec![PathStep::StmtBare, PathStep::DerivativeVar])
        );
        type_chars(&mut deriv, "x");
        deriv.apply(MathEditAction::NextSlot);
        type_chars(&mut deriv, "x^2");
        assert_eq!(deriv.to_canonical_source(), "diff(x^2, x)");
        let mut env = mathcrab_core::Environment::new();
        env.exec(&Statement::Define {
            name: "x".into(),
            expr: Expr::Number(3.0),
        })
        .unwrap();
        let value = env.exec(&deriv.to_statement().unwrap()).unwrap();
        let mathcrab_core::Value::Number(number) = value else {
            panic!("expected derivative value");
        };
        assert!((number.re() - 6.0).abs() < 1e-5, "{number:?}");
        let (deriv_layout, deriv_slots) = sample_layout(&deriv);
        assert!(matches!(deriv_layout, LayoutBox::Derivative(_)));
        assert!(
            deriv_slots
                .rect_for(&NodePath(vec![PathStep::StmtBare, PathStep::DerivativeVar]))
                .is_some()
        );

        let mut partial = StructEditor::new_empty();
        partial.apply(MathEditAction::InsertDerivative { partial: true });
        type_chars(&mut partial, "y");
        partial.apply(MathEditAction::NextSlot);
        type_chars(&mut partial, "y^2");
        assert_eq!(partial.to_canonical_source(), "pdiff(y^2, y)");
    }

    #[test]
    fn summation_product_limit_and_gradient_templates() {
        let mut sum = StructEditor::new_empty();
        sum.apply(MathEditAction::InsertSummation);
        type_chars(&mut sum, "i");
        sum.apply(MathEditAction::NextSlot);
        type_chars(&mut sum, "1");
        sum.apply(MathEditAction::NextSlot);
        type_chars(&mut sum, "4");
        sum.apply(MathEditAction::NextSlot);
        type_chars(&mut sum, "i");
        assert_eq!(sum.to_canonical_source(), "sum(i, i, 1, 4)");
        let mut env = mathcrab_core::Environment::new();
        let value = env.exec(&sum.to_statement().unwrap()).unwrap();
        let mathcrab_core::Value::Number(number) = value else {
            panic!("expected sum value");
        };
        assert!((number.re() - 10.0).abs() < 1e-9);
        let (layout, slots) = sample_layout(&sum);
        assert!(matches!(layout, LayoutBox::BigOperator(_)));
        assert!(
            slots
                .rect_for(&NodePath(vec![PathStep::StmtBare, PathStep::BigOpUpper]))
                .is_some()
        );

        let mut prod = StructEditor::new_empty();
        prod.apply(MathEditAction::InsertProduct);
        type_chars(&mut prod, "i");
        prod.apply(MathEditAction::NextSlot);
        type_chars(&mut prod, "1");
        prod.apply(MathEditAction::NextSlot);
        type_chars(&mut prod, "4");
        prod.apply(MathEditAction::NextSlot);
        type_chars(&mut prod, "i");
        assert_eq!(prod.to_canonical_source(), "prod(i, i, 1, 4)");

        let limit_stmt = mathcrab_parser::parse_statement("lim(x^2, x, 2)").unwrap();
        let limit = StructEditor::from_statement(&limit_stmt);
        assert_eq!(limit.to_statement(), Some(limit_stmt));
        let (layout, slots) = sample_layout(&limit);
        assert!(matches!(first_expr_layout(layout), LayoutBox::Limit(_)));
        assert!(
            slots
                .rect_for(&NodePath(vec![
                    PathStep::StmtEvalExpr,
                    PathStep::LimitTarget
                ]))
                .is_some()
        );

        let mut grad = StructEditor::new_empty();
        grad.apply(MathEditAction::InsertGradient);
        type_chars(&mut grad, "x");
        grad.apply(MathEditAction::NextSlot);
        type_chars(&mut grad, "x^2");
        assert_eq!(grad.to_canonical_source(), "grad(x^2, x)");
    }

    #[test]
    fn program_block_live_steps_and_round_trip_layout() {
        let mut ed = StructEditor::new_empty();
        type_chars(&mut ed, "1");
        assert_eq!(
            ed.apply(MathEditAction::InsertProgram),
            MathEditOutcome::Changed
        );
        assert_eq!(
            ed.apply(MathEditAction::Commit),
            MathEditOutcome::Changed,
            "Enter inside a program adds a new step"
        );
        type_chars(&mut ed, "2");
        assert_eq!(ed.to_canonical_source(), "{ 1; 2 }");
        let statement = ed.to_statement().expect("program statement");
        assert!(
            matches!(&statement, Statement::Evaluate(Expr::Program(steps)) if steps.len() == 2)
        );
        let mut env = mathcrab_core::Environment::new();
        let value = env.exec(&statement).unwrap();
        let mathcrab_core::Value::Number(number) = value else {
            panic!("expected program value");
        };
        assert_eq!(number.re(), 2.0);
        let (layout, slots) = sample_layout(&ed);
        assert!(matches!(layout, LayoutBox::Program(_)));
        assert!(slots.entries().iter().any(|entry| {
            entry
                .path
                .0
                .iter()
                .any(|step| matches!(step, PathStep::Program(path) if path.0.len() == 1))
        }));

        let source = "{ s ← 0; for i in 1..5 { s ← s + i }; s }";
        let parsed = mathcrab_parser::parse_statement(source).expect("parse program");
        let editor = StructEditor::from_statement(&parsed);
        assert_eq!(editor.to_statement(), Some(parsed));
        let (layout, _) = sample_layout(&editor);
        assert!(matches!(first_expr_layout(layout), LayoutBox::Program(_)));

        let function_source = "f(n) := { s ← 0; for i in 1..n { s ← s + i }; s }";
        let function_stmt = mathcrab_parser::parse_statement(function_source).unwrap();
        let mut env = mathcrab_core::Environment::new();
        env.exec(&function_stmt).unwrap();
        let result = env
            .eval(&Expr::Call {
                name: "f".into(),
                args: vec![Expr::Number(4.0)],
            })
            .unwrap();
        let mathcrab_core::Value::Number(number) = result else {
            panic!("expected function value");
        };
        assert_eq!(number.re(), 10.0);
    }

    #[test]
    fn program_statement_insertions_produce_control_flow() {
        let mut ed = StructEditor::new_empty();
        ed.apply(MathEditAction::InsertProgramStatement(
            ProgramStatementKind::For,
        ));
        assert!(matches!(
            ed.stmt(),
            MathEditStmt::Bare(MathEditNode::Program(steps))
                if matches!(steps.first(), Some(ProgramStepEdit::For { .. }))
        ));
        type_chars(&mut ed, "i");
        ed.apply(MathEditAction::NextSlot);
        type_chars(&mut ed, "1..3");
        ed.apply(MathEditAction::NextSlot);
        type_chars(&mut ed, "i");
        assert!(ed.to_statement().is_some());

        let mut cond = StructEditor::new_empty();
        cond.apply(MathEditAction::InsertProgramStatement(
            ProgramStatementKind::If,
        ));
        type_chars(&mut cond, "1<3");
        cond.apply(MathEditAction::NextSlot);
        type_chars(&mut cond, "7");
        cond.apply(MathEditAction::InsertProgramStatement(
            ProgramStatementKind::ElseIf,
        ));
        type_chars(&mut cond, "2<3");
        cond.apply(MathEditAction::NextSlot);
        type_chars(&mut cond, "8");
        cond.apply(MathEditAction::InsertProgramStatement(
            ProgramStatementKind::Else,
        ));
        type_chars(&mut cond, "9");
        let statement = cond.to_statement().expect("if/else program");
        let Statement::Evaluate(Expr::Program(steps)) = statement else {
            panic!("expected program statement");
        };
        assert_eq!(steps.len(), 1);
        assert!(matches!(
            &steps[0],
            ProgramStep::If {
                branches,
                else_body: Some(body),
                ..
            } if branches.len() == 1 && body.len() == 1
        ));
        let mut env = mathcrab_core::Environment::new();
        let value = env
            .exec(&Statement::Evaluate(Expr::Program(steps)))
            .unwrap();
        let mathcrab_core::Value::Number(number) = value else {
            panic!("expected if/else value");
        };
        assert_eq!(number.re(), 7.0);

        let mut try_ed = StructEditor::new_empty();
        try_ed.apply(MathEditAction::InsertProgramStatement(
            ProgramStatementKind::Try,
        ));
        assert!(matches!(
            try_ed.stmt(),
            MathEditStmt::Bare(MathEditNode::Program(steps))
                if matches!(steps.first(), Some(ProgramStepEdit::Try { .. }))
        ));
    }

    #[test]
    fn symbolic_eval_arrow_stack_and_live_result_layout() {
        let source = "(x+1)^3 → expand";
        let parsed = mathcrab_parser::parse_statement(source).unwrap();
        let editor = StructEditor::from_statement(&parsed);
        assert_eq!(editor.to_statement(), Some(parsed));
        let (layout, slots) = sample_layout(&editor);
        let LayoutBox::Symbolic(boxed) = layout else {
            panic!("expected symbolic box");
        };
        assert!(boxed.lhs.is_some());
        assert_eq!(boxed.keywords.len(), 1);
        assert!(
            slots
                .rect_for(&NodePath::single(PathStep::StmtSymbolicKeyword(0)))
                .is_some()
        );

        let mut live = StructEditor::from_source("(x+1)^3").unwrap();
        live.apply(MathEditAction::InsertSymbolicEval);
        live.apply(MathEditAction::AddSymbolicKeyword("expand"));
        assert_eq!(live.to_canonical_source(), "(x + 1)^3 → expand");
        let style = LayoutStyle::default();
        let shaper = DeterministicShaper::default();
        let (layout, _) =
            live.to_layout_box_with_eval(&style, &shaper, Some("x^3 + 3*x^2 + 3*x + 1"));
        let LayoutBox::Symbolic(boxed) = layout else {
            panic!("expected symbolic live box");
        };
        assert!(boxed.result.is_some(), "symbolic result sits beside arrow");
        let boxed_result_width = boxed.result.as_ref().unwrap().width().0;
        assert!(boxed_result_width > 0.0);
        assert!(boxed.metrics.width.0 > boxed.arrow.width().0);

        live.apply(MathEditAction::ToggleHideSymbolicLhs);
        live.apply(MathEditAction::ToggleHideSymbolicKeywords);
        let (layout, _) = live.to_layout_box(&style, &shaper);
        let LayoutBox::Symbolic(boxed) = layout else {
            panic!("expected symbolic box");
        };
        assert!(boxed.hide_lhs && boxed.hide_keywords);
        assert!(boxed.lhs.is_none());
        assert!(boxed.keywords.is_empty());

        live.apply(MathEditAction::RemoveSymbolicKeyword);
        assert_eq!(
            live.to_canonical_source(),
            "(x + 1)^3 → hide_lhs hide_keywords"
        );
    }

    #[test]
    fn matrix_ribbon_row_column_edits_preserve_cells() {
        let parsed = mathcrab_parser::parse_statement("[1, 2; 3, 4]").unwrap();
        let mut ed = StructEditor::from_statement(&parsed);
        ed.set_cursor(EditCursor::new(
            NodePath(vec![
                PathStep::StmtEvalExpr,
                PathStep::MatrixCell { row: 0, col: 1 },
            ]),
            1,
        ));
        assert_eq!(
            ed.apply(MathEditAction::MatrixInsertRowAbove),
            MathEditOutcome::Changed
        );
        assert!(matches!(
            ed.stmt(),
            MathEditStmt::Evaluate {
                expr: MathEditNode::Matrix {
                    rows: 3,
                    cols: 2,
                    ..
                },
                ..
            }
        ));
        ed.apply(MathEditAction::MatrixDeleteRow);
        assert!(matches!(
            ed.stmt(),
            MathEditStmt::Evaluate {
                expr: MathEditNode::Matrix {
                    rows: 2,
                    cols: 2,
                    ..
                },
                ..
            }
        ));
        ed.apply(MathEditAction::MatrixInsertColLeft);
        assert!(matches!(
            ed.stmt(),
            MathEditStmt::Evaluate {
                expr: MathEditNode::Matrix {
                    rows: 2,
                    cols: 3,
                    ..
                },
                ..
            }
        ));
        ed.apply(MathEditAction::MatrixDeleteCol);
        assert!(matches!(
            ed.stmt(),
            MathEditStmt::Evaluate {
                expr: MathEditNode::Matrix {
                    rows: 2,
                    cols: 2,
                    ..
                },
                ..
            }
        ));

        // A 1-row matrix refuses to delete its last row.
        let row = mathcrab_parser::parse_statement("[1]").unwrap();
        let mut single = StructEditor::from_statement(&row);
        single.set_cursor(EditCursor::new(
            NodePath(vec![
                PathStep::StmtEvalExpr,
                PathStep::MatrixCell { row: 0, col: 0 },
            ]),
            1,
        ));
        assert_eq!(
            single.apply(MathEditAction::MatrixDeleteRow),
            MathEditOutcome::NoOp
        );
        assert_eq!(
            single.apply(MathEditAction::MatrixDeleteCol),
            MathEditOutcome::NoOp
        );
        single.apply(MathEditAction::MatrixInsertColRight);
        assert!(matches!(
            single.stmt(),
            MathEditStmt::Evaluate {
                expr: MathEditNode::Matrix {
                    rows: 1,
                    cols: 2,
                    ..
                },
                ..
            }
        ));
    }

    #[test]
    fn a_label_stays_with_its_name_while_editing() {
        let label = |editor: &StructEditor| editor.token_label().expect("a name");
        let mut ed = StructEditor::new_empty();
        type_chars(&mut ed, "m");
        ed.apply(MathEditAction::SetLabel(IdentifierLabel::Unit));
        assert_eq!(label(&ed), IdentifierLabel::Unit);
        assert_eq!(ed.cursor().caret, 1);

        // Typing goes on in front of the invisible label.
        type_chars(&mut ed, "2");
        assert_eq!(ed.to_canonical_source(), NameLabel::Unit.apply("m2"));
        ed.apply(MathEditAction::Backspace);
        assert_eq!(ed.to_canonical_source(), NameLabel::Unit.apply("m"));
        ed.apply(MathEditAction::Delete);
        assert_eq!(ed.to_canonical_source(), NameLabel::Unit.apply("m"));

        // Operators after the name leave the label on the name alone.
        type_chars(&mut ed, "*m");
        assert_eq!(label(&ed), IdentifierLabel::Auto);
        let source = format!("{} * m", NameLabel::Unit.apply("m"));
        assert_eq!(ed.to_canonical_source(), source);
        let reopened = StructEditor::from_source(&source).expect("parses");
        assert_eq!(reopened.stmt(), ed.stmt());

        ed.apply(MathEditAction::SetLabel(IdentifierLabel::Variable));
        assert_eq!(label(&ed), IdentifierLabel::Variable);
        ed.apply(MathEditAction::Undo);
        assert_eq!(label(&ed), IdentifierLabel::Auto);

        // An emptied name takes its label with it.
        let mut ed = StructEditor::new_empty();
        type_chars(&mut ed, "m");
        ed.apply(MathEditAction::SetLabel(IdentifierLabel::Unit));
        ed.apply(MathEditAction::Backspace);
        type_chars(&mut ed, "k");
        assert_eq!(ed.to_canonical_source(), "k");
    }

    #[test]
    fn a_label_is_drawn_as_style_only() {
        let source = format!("{} + 1", NameLabel::Constant.apply("k_max"));
        let editor = StructEditor::from_source(&source).expect("parses");
        let (layout, _) = sample_layout(&editor);
        let ops = crate::render_bridge::layout_to_draw_ops(&layout, Point { x: 0.0, y: 0.0 });
        let runs: Vec<_> = ops
            .iter()
            .filter_map(|op| match op {
                crate::render_bridge::DrawOp::TextRun { text, label, .. } => {
                    Some((text.as_str(), *label))
                }
                _ => None,
            })
            .collect();
        let constant = Some(NameLabel::Constant);
        assert_eq!(runs[..2], [("k", constant), ("max", constant)]);
        assert!(runs[2..].iter().all(|(_, label)| label.is_none()));
    }

    #[test]
    fn extended_operators_global_define_and_labels() {
        let mut ed = StructEditor::new_empty();
        type_chars(&mut ed, "3");
        ed.apply(MathEditAction::InsertPostfix(PostfixKind::Factorial));
        assert_eq!(ed.to_canonical_source(), "3!");
        let mut env = mathcrab_core::Environment::new();
        let value = env.exec(&ed.to_statement().unwrap()).unwrap();
        let mathcrab_core::Value::Number(number) = value else {
            panic!("expected factorial value");
        };
        assert_eq!(number.re(), 6.0);

        let mut pct = StructEditor::new_empty();
        type_chars(&mut pct, "50");
        pct.apply(MathEditAction::InsertPostfix(PostfixKind::Percent));
        assert_eq!(pct.to_canonical_source(), "50%");

        let transpose = StructEditor::from_source("Mᵀ").unwrap();
        assert!(matches!(
            root_node(&transpose),
            MathEditNode::Postfix {
                op: PostfixKind::Transpose,
                ..
            }
        ));
        let (layout, _) = sample_layout(&transpose);
        assert!(matches!(
            first_expr_layout(layout),
            LayoutBox::Superscript(_)
        ));

        let inverse = StructEditor::from_source("M⁻¹").unwrap();
        assert!(matches!(
            root_node(&inverse),
            MathEditNode::Postfix {
                op: PostfixKind::Inverse,
                ..
            }
        ));

        let conjugate = StructEditor::from_source("x\u{0304}").unwrap();
        assert!(matches!(
            root_node(&conjugate),
            MathEditNode::Postfix {
                op: PostfixKind::Conjugate,
                ..
            }
        ));
        let (layout, _) = sample_layout(&conjugate);
        assert!(matches!(first_expr_layout(layout), LayoutBox::Accent(_)));

        let cross = StructEditor::from_source("u × v").unwrap();
        assert!(matches!(
            root_node(&cross),
            MathEditNode::Infix {
                op: InfixKind::Cross,
                ..
            }
        ));

        let row = StructEditor::from_source("matrow(M, r)").unwrap();
        assert!(matches!(
            root_node(&row),
            MathEditNode::Infix {
                op: InfixKind::MatrixRow,
                ..
            }
        ));

        let mut global = StructEditor::new_empty();
        type_chars(&mut global, "g");
        global.apply(MathEditAction::InsertGlobalDefine);
        type_chars(&mut global, "5");
        assert_eq!(
            global.to_statement(),
            Some(Statement::GlobalDefine {
                name: "g".into(),
                expr: Expr::Number(5.0),
            })
        );

        let mut cmp = StructEditor::new_empty();
        type_chars(&mut cmp, "x");
        cmp.apply(MathEditAction::InsertBoldEqual);
        type_chars(&mut cmp, "5");
        assert!(matches!(
            cmp.to_statement(),
            Some(Statement::Evaluate(Expr::Compare {
                op: CompareOp::Eq,
                ..
            }))
        ));
        let (layout, _) = sample_layout(&cmp);
        let LayoutBox::Row(row) = layout else {
            panic!("expected compare row");
        };
        assert!(row.children.iter().any(
            |child| matches!(child, LayoutBox::Text(text) if text.text == "=" && text.style.bold)
        ));

        let mut labelled = StructEditor::new_empty();
        type_chars(&mut labelled, "x");
        labelled.apply(MathEditAction::SetLabel(IdentifierLabel::Constant));
        let style = LayoutStyle::default();
        let shaper = DeterministicShaper::default();
        let (layout, _) = labelled.to_layout_box(&style, &shaper);
        assert!(matches!(
            layout,
            LayoutBox::Text(ref text) if text.style.bold && text.style.italic
        ));
        labelled.apply(MathEditAction::SetLabel(IdentifierLabel::Auto));
        let (layout, _) = labelled.to_layout_box(&style, &shaper);
        assert!(matches!(
            layout,
            LayoutBox::Text(ref text) if text.style.italic && !text.style.bold
        ));
    }

    #[test]
    fn equation_break_wraps_binary_operator_and_keeps_evaluation() {
        let mut ed = StructEditor::new_empty();
        type_chars(&mut ed, "1+2");
        assert_eq!(
            ed.apply(MathEditAction::ToggleEquationBreak),
            MathEditOutcome::Changed
        );
        assert!(matches!(
            ed.stmt(),
            MathEditStmt::Bare(MathEditNode::Binary {
                line_break: true,
                ..
            })
        ));
        assert_eq!(ed.to_canonical_source(), "1 + 2");
        let (layout, slots) = sample_layout(&ed);
        let LayoutBox::Matrix(matrix) = layout else {
            panic!("expected two-line equation-break matrix, got {layout:?}");
        };
        assert_eq!(matrix.rows.len(), 2);
        let row_texts = |row: &[LayoutBox]| -> Vec<String> {
            row.iter()
                .filter_map(|cell| match cell {
                    LayoutBox::Text(text) => Some(text.text.to_string()),
                    LayoutBox::Row(row) => Some(
                        row.children
                            .iter()
                            .filter_map(|child| match child {
                                LayoutBox::Text(text) => Some(text.text.to_string()),
                                _ => None,
                            })
                            .collect::<String>(),
                    ),
                    _ => None,
                })
                .collect()
        };
        assert_eq!(row_texts(&matrix.rows[0]), vec!["1"]);
        assert_eq!(row_texts(&matrix.rows[1]), vec!["+2"]);
        assert!(
            slots
                .rect_for(&NodePath(vec![PathStep::StmtBare, PathStep::BinaryRhs]))
                .is_some()
        );
        let mut env = mathcrab_core::Environment::new();
        let value = env.exec(&ed.to_statement().unwrap()).unwrap();
        let mathcrab_core::Value::Number(number) = value else {
            panic!("expected numeric equation-break value");
        };
        assert_eq!(number.re(), 3.0);
        ed.apply(MathEditAction::ToggleEquationBreak);
        let (layout, _) = sample_layout(&ed);
        assert!(matches!(layout, LayoutBox::Row(_)));
    }

    #[test]
    fn incomplete_canonical_source_round_trips_placeholders() {
        for source in [
            "Q := 7 * ∫(▯, ▯, ▯, ▯)",
            "q := diff(▯, ▯)",
            "sqrt(▯)",
            "f(n) := { s ← 0; for i in 1..n { s ← s + i^2 }; ▯ }",
            "x^2 + ▯ =",
            "[1, ▯; ▯, 4]",
        ] {
            let editor = StructEditor::from_source(source)
                .unwrap_or_else(|error| panic!("{source}: {error}"));
            assert!(
                editor.has_placeholders(),
                "expected placeholder slots in {source}"
            );
            assert_eq!(editor.to_canonical_source(), source);
        }
    }

    #[test]
    fn incomplete_statement_skeleton_round_trips_placeholders() {
        for source in [
            "Q := 7 * ∫(▯, ▯, ▯, ▯)",
            "q := diff(▯, ▯)",
            "sqrt(▯)",
            "f(n) := { s ← 0; for i in 1..n { s ← s + i^2 }; ▯ }",
            "x^2 + ▯ =",
            "[1, ▯; ▯, 4]",
        ] {
            let editor = StructEditor::from_source(source).unwrap();
            let statement = editor
                .to_statement_with_placeholders()
                .unwrap_or_else(|| panic!("skeleton statement for {source}"));
            assert!(
                statement_has_placeholders(&statement),
                "expected placeholder token in {source}"
            );
            let restored = StructEditor::from_statement(&statement);
            assert!(
                restored.has_placeholders(),
                "restored editor lost placeholders in {source}"
            );
            assert!(
                restored.to_canonical_source().contains('▯'),
                "canonical source lost placeholder glyph in {source}: {}",
                restored.to_canonical_source()
            );
        }
        // String literals containing the placeholder glyph stay literal.
        let editor = StructEditor::from_source("s := \"▯\" + ▯").unwrap();
        let statement = editor
            .to_statement_with_placeholders()
            .expect("mixed string and placeholder");
        let restored = StructEditor::from_statement(&statement);
        let canonical = restored.to_canonical_source();
        assert!(canonical.contains("\"▯\""), "{canonical}");
        assert!(canonical.contains(" + ▯"), "{canonical}");
    }

    #[test]
    fn program_keyboard_flow_exits_loop_and_evaluates_sum() {
        let mut ed = StructEditor::new_empty();
        type_chars(&mut ed, "f(n):");
        ed.apply(MathEditAction::InsertChar(']'));
        type_chars(&mut ed, "s");
        ed.apply(MathEditAction::InsertChar('←'));
        type_chars(&mut ed, "0");
        assert_eq!(ed.apply(MathEditAction::Commit), MathEditOutcome::Changed);
        assert_eq!(
            ed.apply(MathEditAction::InsertProgramStatement(
                ProgramStatementKind::For
            )),
            MathEditOutcome::Changed
        );
        type_chars(&mut ed, "i");
        ed.apply(MathEditAction::NextSlot);
        type_chars(&mut ed, "1..n");
        ed.apply(MathEditAction::NextSlot);
        type_chars(&mut ed, "s");
        ed.apply(MathEditAction::InsertChar('←'));
        type_chars(&mut ed, "s+i^2");
        assert_eq!(
            ed.to_canonical_source(),
            "f(n) := { s ← 0; for i in 1..n { s ← s + i^2 } }"
        );
        // Enter adds an empty inner line; a second Enter on that empty inner
        // line removes it and creates a new outer program line after the loop.
        assert_eq!(ed.apply(MathEditAction::Commit), MathEditOutcome::Changed);
        assert_eq!(ed.apply(MathEditAction::Commit), MathEditOutcome::Changed);
        type_chars(&mut ed, "s");
        let statement = ed.to_statement().expect("program statement");
        assert_eq!(
            ed.to_canonical_source(),
            "f(n) := { s ← 0; for i in 1..n { s ← s + i^2 }; s }"
        );
        let mut env = mathcrab_core::Environment::new();
        env.exec(&statement).unwrap();
        let value = env
            .eval(&Expr::Call {
                name: "f".into(),
                args: vec![Expr::Number(5.0)],
            })
            .unwrap();
        let mathcrab_core::Value::Number(number) = value else {
            panic!("expected numeric function value");
        };
        assert_eq!(number.re(), 55.0);
    }

    #[test]
    fn program_right_and_backspace_navigation_escape_body_and_empty_lines() {
        let mut ed = StructEditor::from_source("f(n) := { for i in 1..n { s ← s + i } }").unwrap();
        let program_position = ed
            .cursor()
            .path
            .0
            .iter()
            .position(|step| matches!(step, PathStep::Program(_)))
            .unwrap();
        let base_steps = ed.cursor().path.0[..program_position].to_vec();
        let body_path = ProgramPath::new()
            .with(ProgramSegment::Step(0))
            .with(ProgramSegment::Body)
            .with(ProgramSegment::Step(0))
            .with(ProgramSegment::Expr);
        let field = program_path_to_node(&base_steps, program_position, &body_path);
        let leaf = ed.last_leaf_under(&field).expect("last body leaf");
        ed.set_cursor(EditCursor::new(leaf, 99));
        // Right at the end of the last body leaf exits the body and creates
        // a new outer line.
        let outcome = ed.move_right();
        assert_eq!(outcome, MathEditOutcome::Changed);
        assert_eq!(
            ed.to_canonical_source(),
            "f(n) := { for i in 1..n { s ← s + i }; ▯ }"
        );
        // Backspace removes the empty outer placeholder line cleanly.
        assert_eq!(
            ed.apply(MathEditAction::Backspace),
            MathEditOutcome::Changed
        );
        assert_eq!(
            ed.to_canonical_source(),
            "f(n) := { for i in 1..n { s ← s + i } }"
        );
    }

    #[test]
    fn program_layout_renders_element_of_and_local_variables_as_italic_variables() {
        let source = "f(n) := { s ← 0; for i in 1..n { s ← s + i^2 }; s }";
        let ed = StructEditor::from_source(source).unwrap();
        let style = LayoutStyle::default();
        let shaper = DeterministicShaper::default();
        let unit_pred = |name: &str| {
            mathcrab_core::lookup_unit_info(name).is_some() && name != "s" && name != "i"
        };
        let (layout, _) =
            ed.to_layout_box_with_eval_and_units(&style, &shaper, None, Some(&unit_pred));
        fn collect(node: &LayoutBox, out: &mut Vec<(String, bool)>) {
            match node {
                LayoutBox::Text(text) => out.push((text.text.to_string(), text.style.italic)),
                LayoutBox::Row(row) => {
                    for child in &row.children {
                        collect(child, out);
                    }
                }
                LayoutBox::Program(program) => {
                    for line in &program.lines {
                        collect(&line.content, out);
                    }
                }
                _ => {}
            }
        }
        let mut texts = Vec::new();
        collect(&layout, &mut texts);
        assert!(
            texts.iter().any(|(text, _)| text == "∈"),
            "for loop must render ∈: {texts:?}"
        );
        assert!(
            !texts.iter().any(|(text, _)| text == "in"),
            "for loop must not render the word in: {texts:?}"
        );
        let s_vars: Vec<bool> = texts
            .iter()
            .filter(|(text, _)| text == "s")
            .map(|(_, italic)| *italic)
            .collect();
        assert!(!s_vars.is_empty(), "expected local s runs");
        assert!(
            s_vars.iter().all(|italic| *italic),
            "local program variable s must be italic/variable, not a unit: {texts:?}"
        );
    }

    fn focus_program_step_leaf(ed: &mut StructEditor, program_path: ProgramPath) {
        let program_position = ed
            .cursor()
            .path
            .0
            .iter()
            .position(|step| matches!(step, PathStep::Program(_)))
            .unwrap();
        let base_steps = ed.cursor().path.0[..program_position].to_vec();
        let field = program_path_to_node(&base_steps, program_position, &program_path);
        let leaf = ed.last_leaf_under(&field).expect("program step leaf");
        ed.set_cursor(EditCursor::new(leaf, 99));
    }

    #[test]
    fn program_navigation_exits_while_if_else_try_and_nested_loops() {
        // Right at the end of an inner body exits to a line after the control block.
        for (source, body_step) in [
            (
                "f(n) := { while n > 0 { n ← n - 1 } }",
                ProgramPath::new()
                    .with(ProgramSegment::Step(0))
                    .with(ProgramSegment::Body)
                    .with(ProgramSegment::Step(0))
                    .with(ProgramSegment::Expr),
            ),
            (
                "f(x) := { if x > 0 { x ← 1 } }",
                ProgramPath::new()
                    .with(ProgramSegment::Step(0))
                    .with(ProgramSegment::Then)
                    .with(ProgramSegment::Step(0))
                    .with(ProgramSegment::Expr),
            ),
            (
                "f(x) := { if x > 0 { x ← 1 } else { x ← 0 } }",
                ProgramPath::new()
                    .with(ProgramSegment::Step(0))
                    .with(ProgramSegment::Else)
                    .with(ProgramSegment::Step(0))
                    .with(ProgramSegment::Expr),
            ),
            (
                "f() := { try { x ← 1 } on error { x ← 2 } }",
                ProgramPath::new()
                    .with(ProgramSegment::Step(0))
                    .with(ProgramSegment::OnError)
                    .with(ProgramSegment::Step(0))
                    .with(ProgramSegment::Expr),
            ),
        ] {
            let mut ed = StructEditor::from_source(source).unwrap();
            focus_program_step_leaf(&mut ed, body_step);
            assert_eq!(ed.move_right(), MathEditOutcome::Changed, "{source}");
            let canonical = ed.to_canonical_source();
            assert!(canonical.ends_with("; ▯ }"), "{source} -> {canonical}");
            assert!(
                !canonical.contains("{ ▯ }"),
                "empty inner line should not remain: {canonical}"
            );
        }

        // Shift+Enter (ProgramExitBody) from a nested loop body inserts a line
        // in the outer loop's body, not inside the inner loop.
        let mut nested = StructEditor::from_source(
            "f(n) := { for i in 1..n { for j in 1..i { s ← s + j } }; s }",
        )
        .unwrap();
        focus_program_step_leaf(
            &mut nested,
            ProgramPath::new()
                .with(ProgramSegment::Step(0))
                .with(ProgramSegment::Body)
                .with(ProgramSegment::Step(0))
                .with(ProgramSegment::Body)
                .with(ProgramSegment::Step(0))
                .with(ProgramSegment::Expr),
        );
        assert_eq!(
            nested.apply(MathEditAction::ProgramExitBody),
            MathEditOutcome::Changed
        );
        assert_eq!(
            nested.to_canonical_source(),
            "f(n) := { for i in 1..n { for j in 1..i { s ← s + j }; ▯ }; s }"
        );

        // Enter on an empty inner line removes it and exits the body.
        let mut empty_inner =
            StructEditor::from_source("f(n) := { for i in 1..n { s ← s + i; ▯ } }").unwrap();
        focus_program_step_leaf(
            &mut empty_inner,
            ProgramPath::new()
                .with(ProgramSegment::Step(0))
                .with(ProgramSegment::Body)
                .with(ProgramSegment::Step(1)),
        );
        assert_eq!(
            empty_inner.apply(MathEditAction::Commit),
            MathEditOutcome::Changed
        );
        assert_eq!(
            empty_inner.to_canonical_source(),
            "f(n) := { for i in 1..n { s ← s + i }; ▯ }"
        );
    }

    #[test]
    fn program_backspace_deletes_empty_inner_lines_without_dropping_loop() {
        let mut ed =
            StructEditor::from_source("f(n) := { for i in 1..n { s ← s + i; ▯ } }").unwrap();
        focus_program_step_leaf(
            &mut ed,
            ProgramPath::new()
                .with(ProgramSegment::Step(0))
                .with(ProgramSegment::Body)
                .with(ProgramSegment::Step(1)),
        );
        assert_eq!(
            ed.apply(MathEditAction::Backspace),
            MathEditOutcome::Changed
        );
        assert_eq!(
            ed.to_canonical_source(),
            "f(n) := { for i in 1..n { s ← s + i } }"
        );

        let mut only_inner =
            StructEditor::from_source("f(n) := { for i in 1..n { ▯ }; s }").unwrap();
        focus_program_step_leaf(
            &mut only_inner,
            ProgramPath::new()
                .with(ProgramSegment::Step(0))
                .with(ProgramSegment::Body)
                .with(ProgramSegment::Step(0)),
        );
        assert_eq!(
            only_inner.apply(MathEditAction::Backspace),
            MathEditOutcome::Changed
        );
        assert_eq!(only_inner.to_canonical_source(), "f(n) := { s }");

        let mut sole = StructEditor::from_source("f() := { ▯ }").unwrap();
        focus_program_step_leaf(&mut sole, ProgramPath::new().with(ProgramSegment::Step(0)));
        assert_eq!(
            sole.apply(MathEditAction::Backspace),
            MathEditOutcome::Changed
        );
        assert_eq!(sole.to_canonical_source(), "f() := ▯");
    }

    #[test]
    fn typed_inequality_operators_create_comparisons() {
        for (source, expected) in [("x<=2", "x <= 2"), ("x>=2", "x >= 2")] {
            let mut ed = StructEditor::new_empty();
            type_chars(&mut ed, source);
            assert_eq!(ed.to_canonical_source(), expected, "{source}");
            assert!(matches!(
                ed.to_statement(),
                Some(Statement::Evaluate(Expr::Compare { .. }))
            ));
        }
    }

    #[test]
    fn symbolic_keyword_prefix_and_partial_accept() {
        let mut ed = StructEditor::from_source("(x+1)^3").unwrap();
        ed.apply(MathEditAction::InsertSymbolicEval);
        assert_eq!(ed.symbolic_keyword_prefix(), Some(""));
        type_chars(&mut ed, "ex");
        assert_eq!(ed.symbolic_keyword_prefix(), Some("ex"));
        ed.apply(MathEditAction::AddSymbolicKeyword("expand"));
        assert_eq!(ed.to_canonical_source(), "(x + 1)^3 → expand");
        assert_eq!(ed.symbolic_keyword_prefix(), Some("expand"));
    }

    #[test]
    fn symbolic_modifiers_go_behind_their_keyword() {
        let inserted = |source: &str, names: &[&'static str]| {
            let mut ed = StructEditor::from_source("t").unwrap();
            ed.apply(MathEditAction::InsertSymbolicEval);
            for name in names {
                ed.apply(MathEditAction::AddSymbolicKeyword(name));
            }
            assert_eq!(ed.to_canonical_source(), source);
            ed
        };
        let mut ed = inserted("t → fourier(nfact == ▯)", &["fourier", "nfact"]);
        type_chars(&mut ed, "2");
        ed.apply(MathEditAction::AddSymbolicKeyword("ofact"));
        type_chars(&mut ed, "3");
        assert_eq!(
            ed.to_canonical_source(),
            "t → fourier(nfact == 2, ofact == 3)"
        );

        let mut ed = inserted("t → assume(▯ == integer)", &["assume", "integer"]);
        type_chars(&mut ed, "t");
        assert_eq!(ed.to_canonical_source(), "t → assume(t == integer)");

        let mut ed = inserted("t → assume(▯ == RealRange(▯, ▯))", &["assume", "RealRange"]);
        assert_eq!(ed.apply(MathEditAction::Undo), MathEditOutcome::Changed);
        assert_eq!(ed.to_canonical_source(), "t → assume");

        inserted("t → rewrite(sin)", &["rewrite", "sin"]);
        // Without a keyword in front it is one itself.
        inserted("t → fully", &["fully"]);
    }

    /// `x+1` with `typed` behind it.
    fn with_result(typed: &str) -> StructEditor {
        let mut ed = StructEditor::new_empty();
        type_chars(&mut ed, "x+1");
        ed.apply(MathEditAction::InsertSymbolicEval);
        type_chars(&mut ed, typed);
        ed
    }

    #[test]
    fn caret_goes_behind_a_symbolic_result_and_back() {
        for forward in [MathEditAction::MoveToEnd, MathEditAction::MoveRight] {
            let mut ed = with_result("");
            assert_eq!(ed.symbolic_keyword_prefix(), Some(""));
            assert_eq!(ed.apply(forward), MathEditOutcome::Changed);
            assert!(ed.cursor().at_result);
            assert_eq!(ed.symbolic_keyword_prefix(), None);
            assert_eq!(ed.apply(forward), MathEditOutcome::NoOp);
            // Nothing can be typed into the result.
            type_chars(&mut ed, "y");
            assert_eq!(
                ed.to_canonical_source(),
                with_result("").to_canonical_source()
            );
            ed.apply(MathEditAction::MoveLeft);
            assert_eq!(ed.symbolic_keyword_prefix(), Some(""));
        }
        let shaper = DeterministicShaper::default();
        let mut ed = with_result("");
        ed.apply(MathEditAction::MoveToEnd);
        let (layout, slots) =
            ed.to_layout_box_with_eval(&LayoutStyle::default(), &shaper, Some("x + 1"));
        let caret = ed.caret_rect(&slots, &shaper, 1.0).expect("caret");
        assert!((caret.x - layout.width().0 - RESULT_CARET_GAP).abs() < 0.01);
    }

    #[test]
    fn one_backspace_removes_an_arrow_without_keywords() {
        let mut ed = with_result("");
        ed.apply(MathEditAction::MoveToEnd);
        ed.apply(MathEditAction::Backspace);
        assert_eq!(ed.to_canonical_source(), "x + 1");
        type_chars(&mut ed, "2");
        assert_eq!(ed.to_canonical_source(), "x + 12", "caret is at the end");
        ed.apply(MathEditAction::Undo);
        ed.apply(MathEditAction::Undo);
        assert!(ed.stmt().is_symbolic());
    }

    #[test]
    fn typed_keywords_are_marked_before_they_are_removed() {
        let mut ed = with_result("expand");
        let source = ed.to_canonical_source();
        ed.apply(MathEditAction::MoveToEnd);
        ed.apply(MathEditAction::Backspace);
        assert!(ed.cursor().result_marked);
        assert_eq!(ed.to_canonical_source(), source);
        // Moving the caret drops the mark.
        ed.apply(MathEditAction::MoveLeft);
        assert!(!ed.cursor().result_marked);
        ed.apply(MathEditAction::MoveToEnd);
        ed.apply(MathEditAction::Backspace);
        assert_eq!(ed.to_canonical_source(), source);
        ed.apply(MathEditAction::Backspace);
        assert_eq!(ed.to_canonical_source(), "x + 1");
    }

    #[test]
    fn delete_in_front_of_an_operator_removes_it_the_same_way() {
        let to_front = |ed: &mut StructEditor| {
            ed.apply(MathEditAction::MoveToStart);
            for _ in 0.."x+1".len() {
                ed.apply(MathEditAction::MoveRight);
            }
        };
        let mut ed = with_result("");
        to_front(&mut ed);
        ed.apply(MathEditAction::Delete);
        assert_eq!(ed.to_canonical_source(), "x + 1");

        let mut ed = with_result("expand");
        to_front(&mut ed);
        ed.apply(MathEditAction::Delete);
        assert!(ed.cursor().result_marked);
        ed.apply(MathEditAction::Delete);
        assert_eq!(ed.to_canonical_source(), "x + 1");

        let mut ed = StructEditor::new_empty();
        type_chars(&mut ed, "x+1=mm");
        let source = ed.to_canonical_source();
        to_front(&mut ed);
        ed.apply(MathEditAction::Delete);
        assert_eq!(ed.to_canonical_source(), source);
        assert!(ed.cursor().result_marked);
        ed.apply(MathEditAction::Delete);
        assert_eq!(ed.to_canonical_source(), "x + 1");
    }

    #[test]
    fn backspace_behind_a_numeric_result_removes_the_equals_sign() {
        let mut ed = StructEditor::new_empty();
        type_chars(&mut ed, "x+1=");
        ed.apply(MathEditAction::MoveToStart);
        ed.apply(MathEditAction::MoveToEnd);
        ed.apply(MathEditAction::Backspace);
        assert_eq!(ed.to_canonical_source(), "x + 1");
        type_chars(&mut ed, "2");
        assert_eq!(ed.to_canonical_source(), "x + 12");
    }

    #[test]
    fn chained_operators_go_one_by_one() {
        let mut ed = with_result("");
        ed.apply(MathEditAction::MoveToEnd);
        type_chars(&mut ed, "=");
        ed.apply(MathEditAction::Backspace);
        assert!(ed.cursor().at_result, "behind the symbolic result");
        ed.apply(MathEditAction::Backspace);
        assert_eq!(ed.to_canonical_source(), "x + 1");
    }

    #[test]
    fn delete_at_token_end_removes_next_token_first_character() {
        let mut ed = StructEditor::new_empty();
        type_chars(&mut ed, "12+34");
        ed.apply(MathEditAction::MoveLeft);
        ed.apply(MathEditAction::MoveLeft);
        ed.apply(MathEditAction::MoveLeft);
        assert_eq!(ed.to_canonical_source(), "12 + 34");
        assert_eq!(ed.cursor().caret, 2);
        assert_eq!(ed.apply(MathEditAction::Delete), MathEditOutcome::Changed);
        assert_eq!(ed.to_canonical_source(), "12 + 4");
        assert_eq!(
            ed.cursor().path,
            NodePath(vec![PathStep::StmtBare, PathStep::BinaryRhs])
        );
        assert_eq!(ed.cursor().caret, 0);

        let mut define = StructEditor::from_source("F := mass * g").unwrap();
        define.set_cursor(EditCursor::new(
            NodePath(vec![PathStep::StmtDefineRhs, PathStep::BinaryLhs]),
            4,
        ));
        assert_eq!(
            define.apply(MathEditAction::Delete),
            MathEditOutcome::Changed
        );
        assert_eq!(define.to_canonical_source(), "F := mass * ▯");

        let mut single = StructEditor::new_empty();
        type_chars(&mut single, "12+3");
        single.apply(MathEditAction::MoveLeft);
        single.apply(MathEditAction::MoveLeft);
        assert_eq!(single.cursor().caret, 2);
        assert_eq!(
            single.apply(MathEditAction::Delete),
            MathEditOutcome::Changed
        );
        assert_eq!(single.to_canonical_source(), "12 + ▯");
    }

    #[test]
    fn right_arrow_moves_after_fraction_power_parens_and_call_without_selecting() {
        let fraction = NodePath(vec![PathStep::StmtDefineRhs]);
        let mut ed = StructEditor::from_source("y := 1/2").unwrap();
        ed.set_cursor(EditCursor::new(
            NodePath(vec![PathStep::StmtDefineRhs, PathStep::FractionDen]),
            1,
        ));
        assert_eq!(
            ed.apply(MathEditAction::MoveRight),
            MathEditOutcome::Changed
        );
        assert!(ed.cursor().after_structure);
        assert!(!ed.cursor().has_selection());
        assert_eq!(ed.cursor().path, fraction);
        assert_eq!(ed.apply(MathEditAction::MoveRight), MathEditOutcome::NoOp);
        assert_eq!(ed.to_canonical_source(), "y := 1 / 2");

        let mut sum = StructEditor::from_source("u := 1/2 + 3").unwrap();
        sum.set_cursor(EditCursor::new(
            NodePath(vec![
                PathStep::StmtDefineRhs,
                PathStep::BinaryLhs,
                PathStep::FractionDen,
            ]),
            1,
        ));
        assert_eq!(
            sum.apply(MathEditAction::MoveRight),
            MathEditOutcome::Changed
        );
        assert!(sum.cursor().after_structure);
        assert_eq!(
            sum.cursor().path,
            NodePath(vec![PathStep::StmtDefineRhs, PathStep::BinaryLhs])
        );
        assert_eq!(
            sum.apply(MathEditAction::MoveRight),
            MathEditOutcome::Changed
        );
        assert_eq!(
            sum.cursor().path,
            NodePath(vec![PathStep::StmtDefineRhs, PathStep::BinaryRhs])
        );
        assert_eq!(sum.cursor().caret, 0);
        assert_eq!(sum.to_canonical_source(), "u := 1 / 2 + 3");

        let mut call = StructEditor::from_source("f(x) := x^2").unwrap();
        call.set_cursor(EditCursor::new(
            NodePath(vec![PathStep::StmtDefineLhs, PathStep::CallArg(0)]),
            1,
        ));
        assert_eq!(
            call.apply(MathEditAction::MoveRight),
            MathEditOutcome::Changed
        );
        assert!(call.cursor().after_structure);
        assert_eq!(call.cursor().path, NodePath(vec![PathStep::StmtDefineLhs]));
        assert_eq!(
            call.apply(MathEditAction::MoveRight),
            MathEditOutcome::Changed
        );
        assert_eq!(
            call.cursor().path,
            NodePath(vec![PathStep::StmtDefineRhs, PathStep::PowerBase])
        );
        assert_eq!(call.cursor().caret, 0);

        let mut parens = StructEditor::from_source("(x + 2)").unwrap();
        parens.set_cursor(EditCursor::new(
            NodePath(vec![
                PathStep::StmtBare,
                PathStep::ParensInner,
                PathStep::BinaryRhs,
            ]),
            1,
        ));
        assert_eq!(
            parens.apply(MathEditAction::MoveRight),
            MathEditOutcome::Changed
        );
        assert!(parens.cursor().after_structure);
        assert_eq!(parens.cursor().path, NodePath(vec![PathStep::StmtBare]));
        assert!(!parens.cursor().has_selection());
    }

    #[test]
    fn right_arrow_on_empty_exponent_stays_in_exponent_without_selecting_power() {
        let mut ed = StructEditor::new_empty();
        type_chars(&mut ed, "x:3^");
        assert!(matches!(
            ed.node_at(&NodePath(vec![PathStep::StmtDefineRhs, PathStep::PowerExp])),
            Some(MathEditNode::Placeholder)
        ));
        assert_eq!(ed.apply(MathEditAction::MoveRight), MathEditOutcome::NoOp);
        assert!(!ed.cursor().has_selection());
        assert_eq!(ed.cursor().selection_depth, 0);
        assert_eq!(
            ed.cursor().path,
            NodePath(vec![PathStep::StmtDefineRhs, PathStep::PowerExp])
        );
        type_chars(&mut ed, "2");
        assert_eq!(ed.to_canonical_source(), "x := 3^2");
    }

    #[test]
    fn up_down_navigation_preserves_column_and_walks_equation_breaks() {
        let mut ed = StructEditor::new_empty();
        type_chars(&mut ed, "123/45");
        assert_eq!(
            ed.cursor().path,
            NodePath(vec![PathStep::StmtBare, PathStep::FractionDen])
        );
        assert_eq!(ed.cursor().caret, 2);
        assert_eq!(ed.apply(MathEditAction::MoveUp), MathEditOutcome::Changed);
        assert_eq!(
            ed.cursor().path,
            NodePath(vec![PathStep::StmtBare, PathStep::FractionNum])
        );
        assert_eq!(ed.cursor().caret, 2);
        assert_eq!(ed.apply(MathEditAction::MoveDown), MathEditOutcome::Changed);
        assert_eq!(
            ed.cursor().path,
            NodePath(vec![PathStep::StmtBare, PathStep::FractionDen])
        );
        assert_eq!(ed.cursor().caret, 2);

        let mut broken = StructEditor::new_empty();
        type_chars(&mut broken, "1+2");
        assert_eq!(
            broken.apply(MathEditAction::ToggleEquationBreak),
            MathEditOutcome::Changed
        );
        assert_eq!(
            broken.cursor().path,
            NodePath(vec![PathStep::StmtBare, PathStep::BinaryRhs])
        );
        assert_eq!(broken.cursor().caret, 1);
        assert_eq!(
            broken.apply(MathEditAction::MoveUp),
            MathEditOutcome::Changed
        );
        assert_eq!(
            broken.cursor().path,
            NodePath(vec![PathStep::StmtBare, PathStep::BinaryLhs])
        );
        assert_eq!(broken.cursor().caret, 1);
        assert_eq!(
            broken.apply(MathEditAction::MoveDown),
            MathEditOutcome::Changed
        );
        assert_eq!(
            broken.cursor().path,
            NodePath(vec![PathStep::StmtBare, PathStep::BinaryRhs])
        );
        assert_eq!(broken.cursor().caret, 1);
    }

    #[test]
    fn up_down_in_program_moves_between_visual_lines_preserving_column() {
        let mut ed = StructEditor::from_source("f() := { x ← 1 + 2; y ← 3 + 4 }").unwrap();
        let first_line = NodePath(vec![
            PathStep::StmtDefineRhs,
            PathStep::Program(
                ProgramPath::new()
                    .with(ProgramSegment::Step(0))
                    .with(ProgramSegment::Expr),
            ),
            PathStep::BinaryLhs,
        ]);
        let second_line = NodePath(vec![
            PathStep::StmtDefineRhs,
            PathStep::Program(
                ProgramPath::new()
                    .with(ProgramSegment::Step(1))
                    .with(ProgramSegment::Expr),
            ),
            PathStep::BinaryLhs,
        ]);
        ed.set_cursor(EditCursor::new(first_line.clone(), 1));
        assert_eq!(ed.apply(MathEditAction::MoveDown), MathEditOutcome::Changed);
        assert_eq!(ed.cursor().path, second_line);
        assert_eq!(ed.cursor().caret, 1);
        assert_eq!(ed.apply(MathEditAction::MoveUp), MathEditOutcome::Changed);
        assert_eq!(ed.cursor().path, first_line);
        assert_eq!(ed.cursor().caret, 1);
        assert_eq!(ed.apply(MathEditAction::MoveUp), MathEditOutcome::NoOp);
    }

    #[test]
    fn backspace_unwraps_calculus_templates_from_placeholder_slots() {
        for action in [
            MathEditAction::InsertDerivative { partial: false },
            MathEditAction::InsertDerivative { partial: true },
            MathEditAction::InsertIntegral,
            MathEditAction::InsertSummation,
            MathEditAction::InsertLimit,
            MathEditAction::InsertGradient,
        ] {
            let mut ed = StructEditor::new_empty();
            type_chars(&mut ed, "5");
            assert_eq!(ed.apply(action), MathEditOutcome::Changed);
            assert!(ed.has_placeholders(), "{action:?}");
            assert_eq!(
                ed.apply(MathEditAction::Backspace),
                MathEditOutcome::Changed,
                "{action:?}"
            );
            assert_eq!(ed.to_canonical_source(), "5", "{action:?}");
        }
    }

    #[test]
    fn from_stored_source_preserves_invalid_source_and_caret() {
        let invalid = "u := 1 / 2 + 3'";
        let mut ed = StructEditor::from_stored_source(invalid);
        assert_eq!(ed.to_canonical_source(), invalid);
        assert_eq!(ed.cursor().caret, invalid.chars().count());
        assert!(!ed.has_placeholders());
        assert_eq!(
            ed.apply(MathEditAction::InsertChar('\'')),
            MathEditOutcome::Changed
        );
        assert_eq!(ed.to_canonical_source(), "u := 1 / 2 + 3''");
        assert_eq!(ed.undo(), MathEditOutcome::Changed);
        assert_eq!(ed.to_canonical_source(), invalid);

        // Valid sources still reopen structurally (the fraction stays 2-D).
        let valid = StructEditor::from_stored_source("u := 1/2 + 3");
        assert!(matches!(
            valid.stmt(),
            MathEditStmt::Define {
                rhs: MathEditNode::Binary { .. },
                ..
            }
        ));
    }

    fn type_text(ed: &mut StructEditor, text: &str) {
        for ch in text.chars() {
            ed.apply(MathEditAction::InsertChar(ch));
        }
    }

    #[test]
    fn prime_marks_type_into_names_and_function_definitions() {
        for (typed, name) in [
            ("f'(x:=x^2", "f'"),
            ("g′(x:=x^2", "g′"),
            ("y''(x:=x^2", "y''"),
        ] {
            let mut ed = StructEditor::new_empty();
            type_text(&mut ed, typed);
            assert!(
                matches!(
                    ed.stmt(),
                    MathEditStmt::Define { lhs: MathEditNode::Call { name: n, args }, .. }
                        if n == name && *args == [MathEditNode::Token("x".into())]
                ),
                "{typed}: {:?}",
                ed.stmt()
            );
            assert!(matches!(
                ed.to_statement(),
                Some(Statement::DefineFunction { name: n, .. }) if n == name
            ));
            let source = ed.to_canonical_source();
            let reopened = StructEditor::from_source(&source).expect("reopens");
            assert_eq!(reopened.stmt(), ed.stmt());
        }
        let mut ed = StructEditor::new_empty();
        type_text(&mut ed, "f'(3");
        assert_eq!(ed.to_canonical_source(), "f'(3)");
    }

    #[test]
    fn raw_source_rebuilds_the_tree_when_an_edit_makes_it_valid() {
        let expected = StructEditor::from_source("u := 1/2 + 3").expect("valid");
        let mut ed = StructEditor::from_stored_source("u := 1/2 + 3@");
        assert!(ed.to_statement().is_none());
        assert_eq!(
            ed.apply(MathEditAction::Backspace),
            MathEditOutcome::Changed
        );
        assert_eq!(ed.stmt(), expected.stmt());
        assert_eq!(ed.cursor(), expected.cursor());
        assert!(ed.to_statement().is_some());

        // Undo returns to the invalid text, which can be repaired again.
        assert_eq!(ed.undo(), MathEditOutcome::Changed);
        assert_eq!(ed.to_canonical_source(), "u := 1/2 + 3@");
        ed.apply(MathEditAction::Backspace);
        assert_eq!(ed.stmt(), expected.stmt());

        assert_eq!(
            ed.clone().apply(MathEditAction::InsertChar('=')),
            MathEditOutcome::Changed
        );
        type_text(&mut ed, "+1");
        assert_eq!(
            ed.to_statement(),
            mathcrab_parser::parse_statement("u := 1/2 + 3 + 1").ok()
        );
    }

    #[test]
    fn raw_source_rebuild_keeps_the_caret_place() {
        // `|` marks the caret before and after the edit.
        for (invalid, delete, typed, expected) in [
            ("u := 1@|/2 + 3", false, "7", "u := 17/2 + 3"),
            ("u := 1/2 + |@34", true, "7", "u := 1/2 + 734"),
            ("u := 1/2 + 3@|4", false, "7", "u := 1/2 + 374"),
            ("u := (1 + 2)@|", false, "*5", "u := (1 + 2)*5"),
            ("f'(3)@|", false, "+1", "f'(3) + 1"),
        ] {
            let caret = invalid.chars().position(|ch| ch == '|').expect("caret");
            let mut ed = StructEditor::from_stored_source(&invalid.replace('|', ""));
            let path = ed.cursor().path.clone();
            ed.set_cursor(EditCursor::new(path, caret));
            ed.apply(if delete {
                MathEditAction::Delete
            } else {
                MathEditAction::Backspace
            });
            type_text(&mut ed, typed);
            let expected = StructEditor::from_source(expected).expect("valid");
            assert_eq!(ed.stmt(), expected.stmt(), "{invalid}");
        }
    }

    #[test]
    fn raw_source_takes_typed_operators_literally_until_valid() {
        let mut ed = StructEditor::from_stored_source("u := (1/2");
        type_text(&mut ed, " + 3");
        assert_eq!(ed.to_canonical_source(), "u := (1/2 + 3");
        assert!(ed.to_statement().is_none());
        type_text(&mut ed, ")*2");
        assert_eq!(
            ed.stmt(),
            StructEditor::from_source("u := (1/2 + 3)*2")
                .expect("valid")
                .stmt()
        );

        // Typing over the selected invalid text starts a fresh expression.
        let mut ed = StructEditor::from_stored_source("1 + @");
        ed.apply(MathEditAction::ExpandSelection);
        type_text(&mut ed, "x=");
        assert!(matches!(ed.stmt(), MathEditStmt::Evaluate { .. }));
    }

    #[test]
    fn commas_and_equals_type_symbolic_keyword_arguments() {
        for (typed, source) in [
            ("solve,x", "x → solve(x)"),
            ("solve,x,fully", "x → solve(x, fully)"),
            ("invlaplace,s,t", "x → invlaplace(s, t)"),
            ("series,x=1,3", "x → series(x == 1, 3)"),
        ] {
            let mut ed = StructEditor::from_source("x").unwrap();
            // A comma before any keyword is ignored.
            ed.apply(MathEditAction::InsertSymbolicEval);
            type_chars(&mut ed, ",");
            type_chars(&mut ed, typed);
            assert_eq!(ed.to_canonical_source(), source, "typed {typed}");
            assert!(ed.to_statement().is_some(), "typed {typed}");
        }
    }

    fn edit(source: &str, path: Vec<PathStep>, caret: usize) -> StructEditor {
        let mut ed = StructEditor::from_source(source).unwrap_or_else(|e| panic!("{source}: {e}"));
        ed.set_cursor(EditCursor::new(NodePath(path), caret));
        ed
    }

    fn after(source: &str, path: Vec<PathStep>) -> StructEditor {
        let mut ed = StructEditor::from_source(source).unwrap();
        ed.set_cursor(EditCursor::after(NodePath(path)));
        assert!(ed.cursor().after_structure, "{source}");
        ed
    }

    fn program_slot(root: PathStep, segments: &[ProgramSegment]) -> Vec<PathStep> {
        vec![root, PathStep::Program(ProgramPath(segments.to_vec()))]
    }

    const DELETE_KEYS: [MathEditAction; 2] = [MathEditAction::Backspace, MathEditAction::Delete];

    /// Every template, with its slots all empty and with every combination of
    /// filled and empty slots.
    fn template_statements() -> Vec<MathEditStmt> {
        type Build = Box<dyn Fn(&[MathEditNode]) -> MathEditNode>;
        let b = |node: &MathEditNode| Box::new(node.clone());
        let line = |node: &MathEditNode| vec![ProgramStepEdit::Expr(node.clone())];
        let mut templates: Vec<(usize, Build)> = vec![
            (
                1,
                Box::new(move |s| MathEditNode::Unary {
                    op: UnaryOp::Neg,
                    operand: b(&s[0]),
                }),
            ),
            (
                2,
                Box::new(move |s| MathEditNode::Fraction {
                    num: b(&s[0]),
                    den: b(&s[1]),
                }),
            ),
            (
                2,
                Box::new(move |s| MathEditNode::Power {
                    base: b(&s[0]),
                    exp: b(&s[1]),
                }),
            ),
            (1, Box::new(move |s| MathEditNode::Sqrt(b(&s[0])))),
            (1, Box::new(move |s| MathEditNode::Parens(b(&s[0])))),
            (1, Box::new(move |s| MathEditNode::Abs(b(&s[0])))),
            (
                2,
                Box::new(move |s| MathEditNode::NthRoot {
                    index: b(&s[0]),
                    radicand: b(&s[1]),
                }),
            ),
            (
                3,
                Box::new(move |s| MathEditNode::Index {
                    target: b(&s[0]),
                    indices: s[1..].to_vec(),
                }),
            ),
            (
                2,
                Box::new(move |s| MathEditNode::Index {
                    target: b(&s[0]),
                    indices: s[1..].to_vec(),
                }),
            ),
            (
                2,
                Box::new(move |s| MathEditNode::Compare {
                    op: CompareOp::Lt,
                    lhs: b(&s[0]),
                    rhs: b(&s[1]),
                }),
            ),
            (
                2,
                Box::new(move |s| MathEditNode::Logical {
                    op: LogicalOp::And,
                    lhs: b(&s[0]),
                    rhs: b(&s[1]),
                }),
            ),
            (
                2,
                Box::new(move |s| MathEditNode::Range {
                    start: b(&s[0]),
                    next: None,
                    end: b(&s[1]),
                }),
            ),
            (
                3,
                Box::new(move |s| MathEditNode::Range {
                    start: b(&s[0]),
                    next: Some(b(&s[1])),
                    end: b(&s[2]),
                }),
            ),
            (
                2,
                Box::new(move |s| MathEditNode::Infix {
                    op: InfixKind::Cross,
                    lhs: b(&s[0]),
                    rhs: b(&s[1]),
                }),
            ),
            (
                4,
                Box::new(move |s| MathEditNode::Integral {
                    var: b(&s[0]),
                    lower: b(&s[1]),
                    upper: b(&s[2]),
                    body: b(&s[3]),
                }),
            ),
            (
                3,
                Box::new(move |s| MathEditNode::BigOperator {
                    kind: BigOpKind::Summation,
                    var: b(&s[0]),
                    lower: b(&s[1]),
                    upper: None,
                    body: b(&s[2]),
                }),
            ),
            (
                3,
                Box::new(move |s| MathEditNode::Limit {
                    var: b(&s[0]),
                    target: b(&s[1]),
                    direction: LimitDirection::TwoSided,
                    body: b(&s[2]),
                }),
            ),
            (
                3,
                Box::new(move |s| {
                    MathEditNode::Program(vec![ProgramStepEdit::For {
                        var: s[0].clone(),
                        iterable: s[1].clone(),
                        body: line(&s[2]),
                    }])
                }),
            ),
            (
                2,
                Box::new(move |s| {
                    MathEditNode::Program(vec![ProgramStepEdit::While {
                        condition: s[0].clone(),
                        body: line(&s[1]),
                    }])
                }),
            ),
            (
                5,
                Box::new(move |s| {
                    MathEditNode::Program(vec![ProgramStepEdit::If {
                        condition: s[0].clone(),
                        then_body: line(&s[1]),
                        branches: vec![ConditionalEdit {
                            kind: ConditionalBranchKind::ElseIf,
                            condition: s[2].clone(),
                            body: line(&s[3]),
                        }],
                        else_body: Some(line(&s[4])),
                    }])
                }),
            ),
            (
                2,
                Box::new(move |s| {
                    MathEditNode::Program(vec![ProgramStepEdit::Try {
                        body: line(&s[0]),
                        on_error: line(&s[1]),
                    }])
                }),
            ),
            (
                2,
                Box::new(move |s| {
                    MathEditNode::Program(vec![ProgramStepEdit::LocalAssign {
                        target: s[0].clone(),
                        expr: s[1].clone(),
                    }])
                }),
            ),
            (
                2,
                Box::new(move |s| {
                    MathEditNode::Program(vec![
                        ProgramStepEdit::Return(s[0].clone()),
                        ProgramStepEdit::Break,
                        ProgramStepEdit::Expr(s[1].clone()),
                    ])
                }),
            ),
        ];
        for op in [BinaryOp::Add, BinaryOp::Sub, BinaryOp::Mul] {
            templates.push((
                2,
                Box::new(move |s| MathEditNode::Binary {
                    op,
                    lhs: b(&s[0]),
                    rhs: b(&s[1]),
                    line_break: false,
                }),
            ));
        }
        for op in [PostfixKind::Factorial, PostfixKind::Transpose] {
            templates.push((
                1,
                Box::new(move |s| MathEditNode::Postfix {
                    op,
                    operand: b(&s[0]),
                }),
            ));
        }
        for args in 1..=3 {
            templates.push((
                args,
                Box::new(|s| MathEditNode::Call {
                    name: "f".into(),
                    args: s.to_vec(),
                }),
            ));
        }
        for vars in 1..=2 {
            templates.push((
                vars + 1,
                Box::new(move |s| MathEditNode::Gradient {
                    vars: s[..vars].to_vec(),
                    body: b(&s[vars]),
                }),
            ));
        }
        for partial in [false, true] {
            templates.push((
                2,
                Box::new(move |s| MathEditNode::Derivative {
                    partial,
                    var: b(&s[0]),
                    order: None,
                    body: b(&s[1]),
                }),
            ));
            templates.push((
                3,
                Box::new(move |s| MathEditNode::Derivative {
                    partial,
                    var: b(&s[0]),
                    order: Some(b(&s[1])),
                    body: b(&s[2]),
                }),
            ));
        }
        templates.push((
            4,
            Box::new(move |s| MathEditNode::BigOperator {
                kind: BigOpKind::Product,
                var: b(&s[0]),
                lower: b(&s[1]),
                upper: Some(b(&s[2])),
                body: b(&s[3]),
            }),
        ));
        for (rows, cols) in [(1, 1), (2, 2), (1, 3)] {
            templates.push((
                rows * cols,
                Box::new(move |s| MathEditNode::Matrix {
                    rows,
                    cols,
                    cells: s.to_vec(),
                }),
            ));
        }

        let fill = |count: usize, mask: usize| -> Vec<MathEditNode> {
            (0..count)
                .map(|slot| {
                    if mask & (1 << slot) == 0 {
                        MathEditNode::Placeholder
                    } else {
                        MathEditNode::Token(format!("v{slot}"))
                    }
                })
                .collect()
        };
        let mut statements = Vec::new();
        for (count, build) in &templates {
            for mask in 0..1 << count {
                let node = build(&fill(*count, mask));
                statements.push(MathEditStmt::Bare(node.clone()));
                statements.push(MathEditStmt::Define {
                    lhs: MathEditNode::Token("y".into()),
                    rhs: MathEditNode::Binary {
                        op: BinaryOp::Add,
                        lhs: Box::new(MathEditNode::Token("p".into())),
                        rhs: Box::new(node),
                        line_break: false,
                    },
                });
            }
        }
        for mask in 0..4 {
            let slots = fill(2, mask);
            let (lhs, rhs) = (slots[0].clone(), slots[1].clone());
            statements.push(MathEditStmt::Define {
                lhs: lhs.clone(),
                rhs: rhs.clone(),
            });
            statements.push(MathEditStmt::GlobalDefine {
                lhs: lhs.clone(),
                rhs: rhs.clone(),
            });
            statements.push(MathEditStmt::Evaluate {
                expr: lhs,
                unit_slot: Some(rhs),
            });
        }
        for mask in 0..32 {
            let slots = fill(5, mask);
            statements.push(MathEditStmt::SymbolicEval {
                expr: slots[0].clone(),
                keywords: vec![
                    SymbolicKeywordEdit {
                        name: slots[1].clone(),
                        args: vec![slots[2].clone(), slots[3].clone()],
                    },
                    SymbolicKeywordEdit {
                        name: slots[4].clone(),
                        args: Vec::new(),
                    },
                ],
                hide_lhs: false,
                hide_keywords: false,
            });
        }
        statements
    }

    fn filled_tokens(ed: &StructEditor) -> Vec<String> {
        ed.leaf_paths()
            .iter()
            .filter_map(|leaf| match ed.node_at(leaf) {
                Some(MathEditNode::Token(text)) => Some(text.clone()),
                _ => None,
            })
            .collect()
    }

    /// The caret must always rest on a node (or a leafless program line).
    fn assert_caret_valid(ed: &StructEditor, context: &str) {
        let mut probe = ed.clone();
        assert!(
            ed.node_at(&ed.cursor().path)
                .is_some_and(|node| node.is_leaf() || matches!(node, MathEditNode::Call { .. }))
                || probe.delete_textless_position().is_some(),
            "{context}: caret on nothing at {:?}",
            ed.cursor()
        );
    }

    #[test]
    fn backspace_and_delete_never_trap_in_any_template_slot() {
        let mut checked = 0;
        for stmt in template_statements() {
            let mut base = StructEditor::new_empty();
            base.stmt = stmt.clone();
            for leaf in base.leaf_paths() {
                if !matches!(base.node_at(&leaf), Some(MathEditNode::Placeholder)) {
                    continue;
                }
                for key in DELETE_KEYS {
                    let mut ed = base.clone();
                    ed.cursor = EditCursor::new(leaf.clone(), 0);
                    let context = format!("{key:?} at {leaf:?} in {}", base.to_canonical_source());
                    let first = ed.apply(key);
                    // Nothing precedes an empty expression whose keywords are
                    // filled, so only Backspace there has nothing to remove.
                    if key == MathEditAction::Backspace
                        && leaf == NodePath::single(PathStep::StmtSymbolicExpr)
                        && !filled_tokens(&base).is_empty()
                    {
                        assert_eq!(first, MathEditOutcome::NoOp, "{context}");
                        continue;
                    }
                    if base.stmt == MathEditStmt::Bare(MathEditNode::Placeholder) {
                        continue;
                    }
                    assert_eq!(first, MathEditOutcome::Changed, "{context}");
                    assert_caret_valid(&ed, &context);
                    // One press never discards anything that was typed, except
                    // that a construct goes with the last line of its body.
                    let is_body_line = matches!(
                        leaf.last(),
                        Some(PathStep::Program(ref path)) if path.0.len() > 1
                            && matches!(path.0.last(), Some(ProgramSegment::Step(_)))
                    );
                    let (before, after) = (filled_tokens(&base), filled_tokens(&ed));
                    for token in before.iter().filter(|_| !is_body_line) {
                        assert!(after.contains(token), "{context}: lost {token}");
                    }
                    // Holding the key edits the tree within a few presses.
                    let mut presses = 1;
                    while ed.stmt == base.stmt && presses < 8 {
                        assert_eq!(ed.apply(key), MathEditOutcome::Changed, "{context}");
                        assert_caret_valid(&ed, &context);
                        presses += 1;
                    }
                    assert_ne!(ed.stmt, base.stmt, "{context}: trapped");
                    // And undo restores the template.
                    while ed.can_undo() {
                        ed.apply(MathEditAction::Undo);
                    }
                    assert_eq!(ed.stmt, base.stmt, "{context}");
                    checked += 1;
                }
            }
        }
        assert!(checked > 1000, "only {checked} slots");
    }

    #[test]
    fn holding_backspace_from_the_end_clears_every_template() {
        for stmt in template_statements() {
            let mut ed = StructEditor::new_empty();
            ed.stmt = stmt;
            let context = ed.to_canonical_source();
            ed.cursor = EditCursor::new(ed.leaf_paths().pop().unwrap(), 0);
            ed.cursor.caret = ed
                .node_at(&ed.cursor.path)
                .map_or(0, MathEditNode::leaf_char_len);
            let mut presses = 0;
            while ed.stmt != MathEditStmt::Bare(MathEditNode::Placeholder) {
                presses += 1;
                assert!(
                    presses < 60,
                    "{context}: stuck at {}",
                    ed.to_canonical_source()
                );
                if ed.apply(MathEditAction::Backspace) == MathEditOutcome::NoOp {
                    // Only text after the caret may be left over.
                    assert_eq!(ed.leaf_paths().first(), Some(&ed.cursor.path), "{context}");
                    assert_eq!(ed.cursor.caret, 0, "{context}");
                    break;
                }
                assert_caret_valid(&ed, &context);
            }
        }
    }

    #[test]
    fn filled_calculus_bounds_are_selected_before_they_are_deleted() {
        use PathStep::*;
        let bounds = |lower: MathEditNode, body: MathEditNode| {
            let mut ed = StructEditor::new_empty();
            ed.stmt = MathEditStmt::Bare(MathEditNode::Integral {
                var: Box::new(MathEditNode::Token("x".into())),
                lower: Box::new(lower),
                upper: Box::new(MathEditNode::Token("1".into())),
                body: Box::new(body),
            });
            ed
        };
        let x = || MathEditNode::Token("x".into());
        for (base, slot) in [
            (bounds(x(), MathEditNode::Placeholder), IntegralBody),
            (bounds(MathEditNode::Placeholder, x()), IntegralLower),
        ] {
            for key in DELETE_KEYS {
                let mut ed = base.clone();
                ed.set_cursor(EditCursor::new(NodePath(vec![StmtBare, slot.clone()]), 0));
                assert_eq!(ed.apply(key), MathEditOutcome::Changed);
                assert_eq!(ed.stmt(), base.stmt());
                assert!(ed.cursor().has_selection());
                assert_eq!(ed.selected_path(), NodePath::single(StmtBare));
                ed.apply(key);
                assert_eq!(ed.stmt(), &MathEditStmt::Bare(MathEditNode::Placeholder));
            }
        }
    }

    #[test]
    fn backspace_after_an_operator_joins_both_operands() {
        use PathStep::*;
        for (source, path, expected, caret) in [
            ("a + b", vec![StmtBare, BinaryRhs], "ab", 1),
            ("a - b", vec![StmtBare, BinaryRhs], "ab", 1),
            ("a / b", vec![StmtBare, FractionDen], "ab", 1),
            ("a^b", vec![StmtBare, PowerExp], "ab", 1),
            ("a < b", vec![StmtBare, CompareRhs], "ab", 1),
            ("12..34", vec![StmtBare, RangeEnd], "1234", 2),
            ("x := 12", vec![StmtDefineRhs], "x12", 1),
            // The joined token keeps the precedence of the rest of the line.
            (
                "a * b + c * d",
                vec![StmtBare, BinaryRhs, BinaryLhs],
                "a * bc * d",
                1,
            ),
            ("a + b^2", vec![StmtBare, BinaryRhs, PowerBase], "ab^2", 1),
            ("x := 1 + 2", vec![StmtDefineRhs, BinaryLhs], "x1 + 2", 1),
            // Operands that cannot share a token are multiplied.
            ("a / b + c", vec![StmtBare, BinaryRhs], "a / b * c", 0),
            (
                "a + b / c",
                vec![StmtBare, BinaryRhs, FractionNum],
                "a * (b / c)",
                0,
            ),
        ] {
            let mut ed = StructEditor::from_source(source).unwrap();
            ed.set_cursor(EditCursor::new(NodePath(path.clone()), 0));
            assert_eq!(ed.cursor().path.0, path, "{source}");
            assert_eq!(
                ed.apply(MathEditAction::Backspace),
                MathEditOutcome::Changed,
                "{source}"
            );
            assert_eq!(ed.to_canonical_source(), expected, "{source}");
            assert_eq!(ed.cursor().caret, caret, "{source}");
            assert!(ed.node_at(&ed.cursor().path).unwrap().is_leaf(), "{source}");
            ed.apply(MathEditAction::Undo);
            assert_eq!(ed.to_canonical_source(), source);
        }
        // A product that cannot fuse keeps its operator; the caret steps over.
        let mut ed = edit("a / b * c", vec![StmtBare, BinaryRhs], 0);
        assert_eq!(
            ed.apply(MathEditAction::Backspace),
            MathEditOutcome::Changed
        );
        assert_eq!(ed.to_canonical_source(), "a / b * c");
        assert_eq!(ed.cursor().path.0, vec![StmtBare, BinaryLhs, FractionDen]);
        // Nothing precedes the first operand.
        let mut ed = edit("a + b", vec![StmtBare, BinaryLhs], 0);
        assert_eq!(ed.apply(MathEditAction::Backspace), MathEditOutcome::NoOp);
        let mut ed = edit("x := 12", vec![StmtDefineLhs], 0);
        assert_eq!(ed.apply(MathEditAction::Backspace), MathEditOutcome::NoOp);
        assert_eq!(ed.to_canonical_source(), "x := 12");
    }

    #[test]
    fn delete_before_a_definition_operator_keeps_the_right_side() {
        use PathStep::*;
        let mut ed = edit("x := 12", vec![StmtDefineLhs], 1);
        assert_eq!(ed.apply(MathEditAction::Delete), MathEditOutcome::Changed);
        assert_eq!(ed.to_canonical_source(), "x12");
        assert_eq!(ed.cursor().caret, 1);

        // Sides that cannot merge stay; the caret crosses the operator.
        let mut ed = edit("x := 1..5", vec![StmtDefineLhs], 1);
        assert_eq!(ed.apply(MathEditAction::Delete), MathEditOutcome::Changed);
        assert_eq!(ed.to_canonical_source(), "x := 1..5");
        assert_eq!(ed.cursor().path.0, vec![StmtDefineRhs, RangeStart]);

        let mut ed = StructEditor::new_empty();
        type_chars(&mut ed, "x:");
        ed.apply(MathEditAction::MoveLeft);
        assert_eq!(ed.apply(MathEditAction::Delete), MathEditOutcome::Changed);
        assert_eq!(ed.to_canonical_source(), "x");

        // Keywords behind the arrow keep their letters too.
        let mut ed = StructEditor::from_source("x").unwrap();
        ed.apply(MathEditAction::InsertSymbolicEval);
        type_chars(&mut ed, "solve");
        ed.set_cursor(EditCursor::new(NodePath::single(StmtSymbolicExpr), 1));
        ed.apply(MathEditAction::Delete);
        assert_eq!(ed.to_canonical_source(), "x → solve");
    }

    #[test]
    fn program_lines_are_removed_without_losing_filled_siblings() {
        use ProgramSegment::*;
        let cases: [(&str, &[ProgramSegment], &str); 7] = [
            (
                "{ if a { b } else { ▯ } }",
                &[Step(0), Else, Step(0)],
                "{ if a { b } }",
            ),
            ("{ while ▯ { b } }", &[Step(0), Condition], "{ b }"),
            ("{ for ▯ in 1..n { b } }", &[Step(0), Var], "{ 1..n; b }"),
            ("{ s ← ▯ }", &[Step(0), Expr], "{ s }"),
            ("{ ▯ ← 1 }", &[Step(0), Target], "{ 1 }"),
            ("{ return ▯ }", &[Step(0)], "{ ▯ }"),
            ("{ break; ▯ }", &[Step(1)], "{ break }"),
        ];
        for (body, segments, expected) in cases {
            for key in DELETE_KEYS {
                let source = format!("f() := {body}");
                let mut ed = StructEditor::from_incomplete_source(&source).expect("source");
                ed.set_cursor(EditCursor::new(
                    NodePath(program_slot(PathStep::StmtDefineRhs, segments)),
                    0,
                ));
                assert_eq!(ed.apply(key), MathEditOutcome::Changed, "{source}");
                assert_eq!(
                    ed.to_canonical_source(),
                    format!("f() := {expected}"),
                    "{source}"
                );
                assert_caret_valid(&ed, &source);
            }
        }
        // The caret on a `break` line can still remove it.
        let mut ed = StructEditor::from_source("f() := { ▯ }").unwrap();
        focus_program_step_leaf(&mut ed, ProgramPath::new().with(Step(0)));
        ed.apply(MathEditAction::InsertProgramStatement(
            ProgramStatementKind::Break,
        ));
        assert_eq!(ed.to_canonical_source(), "f() := { break }");
        ed.apply(MathEditAction::Backspace);
        assert_eq!(ed.to_canonical_source(), "f() := { ▯ }");
        // Delete at a line end leaves the next line alone.
        let mut ed = StructEditor::from_source("f() := { a; b }").unwrap();
        focus_program_step_leaf(&mut ed, ProgramPath::new().with(Step(0)));
        ed.apply(MathEditAction::Delete);
        assert_eq!(ed.to_canonical_source(), "f() := { a; b }");
    }

    #[test]
    fn space_after_a_structure_selects_it() {
        let mut ed = StructEditor::from_source("1/2 + 3").unwrap();
        ed.set_cursor(EditCursor::new(
            NodePath(vec![
                PathStep::StmtBare,
                PathStep::BinaryLhs,
                PathStep::FractionDen,
            ]),
            1,
        ));
        ed.apply(MathEditAction::MoveRight);
        assert!(ed.cursor().after_structure);
        for key in DELETE_KEYS {
            let mut ed = ed.clone();
            type_chars(&mut ed, " ");
            assert!(!ed.cursor().after_structure);
            assert_eq!(
                ed.selected_path().0,
                vec![PathStep::StmtBare, PathStep::BinaryLhs]
            );
            ed.apply(key);
            assert_eq!(ed.to_canonical_source(), "▯ + 3");
        }
        type_chars(&mut ed, "  ");
        assert_eq!(ed.selected_path().0, vec![PathStep::StmtBare]);
    }

    #[test]
    fn text_after_a_structure_multiplies_instead_of_vanishing() {
        for (typed, more, expected) in [
            ("(1/2)", "x", "(1 / 2) * x"),
            ("f(x)", "y2", "f(x) * y2"),
            ("sin(x)", "7", "sin(x) * 7"),
            ("f(x)", "..5", "f(x)..5"),
        ] {
            let mut ed = StructEditor::new_empty();
            type_chars(&mut ed, typed);
            if !ed.cursor().after_structure {
                ed.apply(MathEditAction::MoveRight);
            }
            assert!(ed.cursor().after_structure, "{typed}");
            type_chars(&mut ed, more);
            assert_eq!(ed.to_canonical_source(), expected);
        }
        let mut ed = after("3^2", vec![PathStep::StmtBare]);
        type_chars(&mut ed, "x");
        assert_eq!(ed.to_canonical_source(), "3^2 * x");
        ed.apply(MathEditAction::Undo);
        assert_eq!(ed.to_canonical_source(), "3^2");
        type_chars(&mut ed, "'");
        assert_eq!(ed.to_canonical_source(), "3^2 * '");
        // Looser operators leave the product the structure belongs to.
        let mut ed = after("2 * 3^2", vec![PathStep::StmtBare, PathStep::BinaryRhs]);
        type_chars(&mut ed, "+1");
        assert_eq!(ed.to_canonical_source(), "2 * 3^2 + 1");
        let mut ed = after("a - b^2", vec![PathStep::StmtBare, PathStep::BinaryRhs]);
        type_chars(&mut ed, "+1");
        assert_eq!(ed.to_canonical_source(), "a - b^2 + 1");
    }

    #[test]
    fn navigation_keys_leave_the_position_after_a_structure() {
        use PathStep::*;
        let fraction = || after("1/2 + 3", vec![StmtBare, BinaryLhs]);
        for (action, path) in [
            (MathEditAction::NextSlot, vec![StmtBare, BinaryRhs]),
            (
                MathEditAction::PrevSlot,
                vec![StmtBare, BinaryLhs, FractionDen],
            ),
            (
                MathEditAction::MoveUp,
                vec![StmtBare, BinaryLhs, FractionNum],
            ),
            (
                MathEditAction::MoveDown,
                vec![StmtBare, BinaryLhs, FractionDen],
            ),
        ] {
            let mut ed = fraction();
            assert_eq!(ed.apply(action), MathEditOutcome::Changed, "{action:?}");
            assert_eq!(ed.cursor().path.0, path, "{action:?}");
            assert!(!ed.cursor().after_structure, "{action:?}");
        }
        // The only slot of a region is still reachable.
        let mut ed = StructEditor::new_empty();
        type_chars(&mut ed, "(x)");
        assert!(ed.cursor().after_structure);
        assert_eq!(ed.apply(MathEditAction::NextSlot), MathEditOutcome::Changed);
        assert_eq!(ed.cursor().path.0, vec![StmtBare, ParensInner]);

        // `)` leaves one enclosing group after the other.
        let mut ed = StructEditor::new_empty();
        type_chars(&mut ed, "f((1/2");
        for path in [vec![StmtBare, CallArg(0)], vec![StmtBare]] {
            type_chars(&mut ed, ")");
            assert!(ed.cursor().after_structure);
            assert_eq!(ed.cursor().path.0, path);
        }
        assert_eq!(ed.to_canonical_source(), "f((1 / 2))");
    }

    #[test]
    fn shift_enter_stacks_symbolic_keywords_and_chains_numeric_eval() {
        let mut ed = StructEditor::from_source("x^2 - 4").unwrap();
        ed.apply(MathEditAction::InsertSymbolicEval);
        type_chars(&mut ed, "assume,x>0");
        assert_eq!(ed.to_canonical_source(), "x^2 - 4 → assume(x > 0)");
        assert!(ed.cursor_in_symbolic_keywords());
        assert_eq!(
            ed.apply(MathEditAction::SymbolicAddKeywordRow),
            MathEditOutcome::Changed
        );
        assert_eq!(
            ed.cursor().path,
            NodePath::single(PathStep::StmtSymbolicKeyword(1))
        );
        assert_eq!(ed.cursor().caret, 0);
        type_chars(&mut ed, "solve,x");
        assert_eq!(
            ed.to_canonical_source(),
            "x^2 - 4 → assume(x > 0) → solve(x)"
        );
        let expected =
            mathcrab_parser::parse_statement("x^2 - 4 → assume(x > 0) → solve(x)").unwrap();
        assert_eq!(ed.to_statement(), Some(expected));
        assert_eq!(
            ed.apply(MathEditAction::Commit),
            MathEditOutcome::CommitAndAdvance
        );

        // `=` on the keyword stack chains the numeric evaluation.
        let mut chained = StructEditor::from_source("x^2 - 4 → assume(x > 0) → simplify").unwrap();
        assert_eq!(
            chained.apply(MathEditAction::InsertChar('=')),
            MathEditOutcome::Changed
        );
        assert_eq!(
            chained.to_canonical_source(),
            "x^2 - 4 → assume(x > 0) → simplify ="
        );
        assert!(chained.to_statement().is_some());
        type_chars(&mut chained, "m");
        assert_eq!(
            chained.to_canonical_source(),
            "x^2 - 4 → assume(x > 0) → simplify = m"
        );
        assert_eq!(
            chained.to_statement(),
            Some(
                mathcrab_parser::parse_statement("x^2 - 4 → assume(x > 0) → simplify = m").unwrap()
            )
        );
    }

    #[test]
    fn vertical_navigation_and_deletion_in_a_symbolic_keyword_stack() {
        use PathStep::*;
        let keyword_row = |ed: &StructEditor| match ed.cursor().path.0.first() {
            Some(StmtSymbolicKeyword(index)) | Some(StmtSymbolicKeywordArg(index, _)) => *index,
            other => panic!("expected a keyword row, got {other:?}"),
        };
        let mut ed = StructEditor::from_source("x → assume(x > 0) → solve(x)").unwrap();
        ed.set_cursor(EditCursor::new(NodePath::single(StmtSymbolicKeyword(1)), 5));
        assert!(ed.cursor_in_symbolic_keywords());
        assert_eq!(ed.apply(MathEditAction::MoveUp), MathEditOutcome::Changed);
        assert_eq!(keyword_row(&ed), 0);
        assert!(ed.cursor_in_symbolic_keywords());
        assert_eq!(ed.apply(MathEditAction::MoveDown), MathEditOutcome::Changed);
        assert_eq!(keyword_row(&ed), 1);
        assert_eq!(ed.apply(MathEditAction::MoveDown), MathEditOutcome::NoOp);

        // An extra empty row goes away on Backspace or Delete and leaves the
        // remaining keyword row focused.
        let mut extra = StructEditor::from_source("x → assume(x > 0)").unwrap();
        extra.set_cursor(EditCursor::new(NodePath::single(StmtSymbolicKeyword(0)), 0));
        for _ in 0..2 {
            extra.apply(MathEditAction::SymbolicAddKeywordRow);
        }
        assert_eq!(extra.stmt().symbolic_keywords().unwrap().len(), 3);
        assert_eq!(
            extra.apply(MathEditAction::Backspace),
            MathEditOutcome::Changed
        );
        assert_eq!(extra.stmt().symbolic_keywords().unwrap().len(), 2);
        assert_eq!(keyword_row(&extra), 1);
        assert!(extra.cursor_in_symbolic_keywords());
        // Deleting the first of two empty rows keeps the remaining keyword slot.
        let mut empty_pair = StructEditor::from_source("x → ▯ → ▯").unwrap();
        assert_eq!(empty_pair.stmt().symbolic_keywords().unwrap().len(), 2);
        assert_eq!(
            empty_pair.apply(MathEditAction::Delete),
            MathEditOutcome::Changed
        );
        assert_eq!(empty_pair.stmt().symbolic_keywords().unwrap().len(), 1);
        assert!(empty_pair.to_canonical_source().starts_with('x'));
    }

    #[test]
    fn convert_to_operator_turns_keywords_into_program_constructs() {
        use ProgramSegment::*;
        for (keyword, expected) in [
            ("if", "{ if ▯ { ▯ } }"),
            ("for", "{ for ▯ in ▯ { ▯ } }"),
            ("while", "{ while ▯ { ▯ } }"),
            ("return", "{ return ▯ }"),
            ("break", "{ break }"),
            ("continue", "{ continue }"),
            ("try", "{ try { ▯ } on error { ▯ } }"),
        ] {
            let mut ed = StructEditor::new_empty();
            type_chars(&mut ed, keyword);
            assert_eq!(
                ed.apply(MathEditAction::ConvertToOperator),
                MathEditOutcome::Changed,
                "{keyword}"
            );
            assert_eq!(ed.to_canonical_source(), expected, "{keyword}");
        }

        // Inside a program the keyword's own line becomes the construct.
        let mut inner = StructEditor::from_source("f() := { ▯ }").unwrap();
        inner.apply(MathEditAction::MoveToStart);
        type_chars(&mut inner, "if");
        assert_eq!(
            inner.apply(MathEditAction::ConvertToOperator),
            MathEditOutcome::Changed
        );
        assert_eq!(inner.to_canonical_source(), "f() := { if ▯ { ▯ } }");

        // `else` becomes the trailing branch of the enclosing `if`.
        let mut branch = StructEditor::from_source("f() := { if x > 0 { x ← 1 }; ▯ }").unwrap();
        focus_program_step_leaf(&mut branch, ProgramPath::new().with(Step(1)));
        type_chars(&mut branch, "else");
        assert_eq!(
            branch.apply(MathEditAction::ConvertToOperator),
            MathEditOutcome::Changed
        );
        assert_eq!(
            branch.to_canonical_source(),
            "f() := { if x > 0 { x ← 1 } else { ▯ } }"
        );

        // Non-keywords and symbolic keyword names are left alone.
        let mut variable = StructEditor::new_empty();
        type_chars(&mut variable, "x");
        assert_eq!(
            variable.apply(MathEditAction::ConvertToOperator),
            MathEditOutcome::NoOp
        );
    }
}
