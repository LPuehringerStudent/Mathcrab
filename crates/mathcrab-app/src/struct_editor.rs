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
    BinOp, CompareOp, Expr, LogicalOp, Statement, is_reserved_name, is_valid_identifier,
};
use mathcrab_render::{
    Baseline, Height, LayoutBox, LayoutStyle, Metrics, Row, Text, TextShaper, TextStyle, Width,
    layout_fraction, layout_matrix, layout_radical, layout_subscript, layout_superscript,
};

pub use mathcrab_render::PLACEHOLDER_GLYPH;

use crate::greek;
use crate::render_bridge::{Point, Rect};

/// Default maximum number of undo snapshots retained by [`StructEditor`].
pub const DEFAULT_MAX_HISTORY: usize = 200;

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
        }
    }

    /// True if this node is a leaf edit slot (`Placeholder`, `Token`, or `StringLit`).
    pub fn is_leaf(&self) -> bool {
        matches!(
            self,
            Self::Placeholder | Self::Token(_) | Self::StringLit(_)
        )
    }

    /// Character count of editable text for leaf nodes, or `0` otherwise.
    pub fn leaf_char_len(&self) -> usize {
        match self {
            Self::Token(s) | Self::StringLit(s) => s.chars().count(),
            _ => 0,
        }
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
            | Self::Matrix { .. } => 5,
            Self::Power { .. } => 4,
            Self::Unary { .. } => 3,
            Self::Fraction { .. }
            | Self::Binary {
                op: BinaryOp::Mul, ..
            } => 2,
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
            Self::Binary { op, lhs, rhs } => Some(Expr::Binary {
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
        }
    }

    /// Build a [`MathEditNode`] from a core [`Expr`].
    pub fn from_expr(expr: &Expr) -> Self {
        match expr {
            Expr::Number(n) => Self::Token(n.to_string()),
            Expr::Bool(b) => Self::Token(if *b { "true" } else { "false" }.into()),
            Expr::String(s) => Self::StringLit(s.clone()),
            Expr::AffineQuantity { value, unit } => Self::Token(format!("{value} {unit}")),
            Expr::Ident(name) => Self::Token(name.clone()),
            Expr::Neg(inner) => Self::Unary {
                op: UnaryOp::Neg,
                operand: Box::new(Self::from_expr(inner)),
            },
            Expr::Not(inner) => Self::Unary {
                op: UnaryOp::Not,
                operand: Box::new(Self::from_expr(inner)),
            },
            Expr::Call { name, args } => {
                if name == "sqrt" && args.len() == 1 {
                    Self::Sqrt(Box::new(Self::from_expr(&args[0])))
                } else if name == "abs" && args.len() == 1 {
                    Self::Abs(Box::new(Self::from_expr(&args[0])))
                } else {
                    Self::Call {
                        name: name.clone(),
                        args: args.iter().map(Self::from_expr).collect(),
                    }
                }
            }
            Expr::Binary { op, lhs, rhs } => match op {
                BinOp::Div => Self::Fraction {
                    num: Box::new(Self::from_expr(lhs)),
                    den: Box::new(Self::from_expr(rhs)),
                },
                BinOp::Pow => Self::Power {
                    base: Box::new(Self::from_expr(lhs)),
                    exp: Box::new(Self::from_expr(rhs)),
                },
                BinOp::Add => Self::Binary {
                    op: BinaryOp::Add,
                    lhs: Box::new(Self::from_expr(lhs)),
                    rhs: Box::new(Self::from_expr(rhs)),
                },
                BinOp::Sub => Self::Binary {
                    op: BinaryOp::Sub,
                    lhs: Box::new(Self::from_expr(lhs)),
                    rhs: Box::new(Self::from_expr(rhs)),
                },
                BinOp::Mul => Self::Binary {
                    op: BinaryOp::Mul,
                    lhs: Box::new(Self::from_expr(lhs)),
                    rhs: Box::new(Self::from_expr(rhs)),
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
                    items.iter().map(Self::from_expr).collect()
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
                        cells: data.iter().map(Self::from_expr).collect(),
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
            Expr::Derivative { .. }
            | Expr::PartialDerivative { .. }
            | Expr::Integral { .. }
            | Expr::Summation { .. }
            | Expr::Product { .. }
            | Expr::Gradient { .. }
            | Expr::Limit { .. }
            | Expr::Program(_) => Self::Token(mathcrab_render::to_text(expr)),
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
                let inner = operand.to_canonical_source();
                if operand.precedence() < 3 {
                    format!("{prefix}({inner})")
                } else {
                    format!("{prefix}{inner}")
                }
            }
            Self::Binary { op, lhs, rhs } => {
                let left = format_binary_child(lhs, *op, false);
                let right = format_binary_child(rhs, *op, true);
                format!("{left}{}{right}", op.source_op())
            }
            Self::Fraction { num, den } => {
                let n = if num.precedence() < 2 {
                    format!("({})", num.to_canonical_source())
                } else {
                    num.to_canonical_source()
                };
                let d = if den.precedence() <= 2 {
                    format!("({})", den.to_canonical_source())
                } else {
                    den.to_canonical_source()
                };
                format!("{n} / {d}")
            }
            Self::Power { base, exp } => {
                let b = if base.precedence() < 5 {
                    format!("({})", base.to_canonical_source())
                } else {
                    base.to_canonical_source()
                };
                let e = if exp.precedence() < 4 {
                    format!("({})", exp.to_canonical_source())
                } else {
                    exp.to_canonical_source()
                };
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
                        col_strs.push(cell.to_canonical_source());
                    }
                    row_strs.push(col_strs.join(", "));
                }
                format!("[{}]", row_strs.join("; "))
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
                format!(
                    "{} {sym} {}",
                    lhs.to_canonical_source(),
                    rhs.to_canonical_source()
                )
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
        }
    }
}

fn format_binary_child(child: &MathEditNode, parent: BinaryOp, is_right: bool) -> String {
    let text = child.to_canonical_source();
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
    /// An explicit evaluation (`expr = [unit_slot]`).
    Evaluate {
        /// Expression to evaluate.
        expr: MathEditNode,
        /// Optional trailing display-unit placeholder or expression.
        unit_slot: Option<MathEditNode>,
    },
}

/// One navigation step along a [`NodePath`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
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
        self.0.last().copied()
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
}

impl EditCursor {
    /// Create a cursor at `path` with caret offset `caret` and no structural selection.
    pub fn new(path: NodePath, caret: usize) -> Self {
        Self {
            path,
            caret,
            selection_depth: 0,
        }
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
#[derive(Debug, Clone, PartialEq, Eq)]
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
    /// Insert a range (`start..end`), wrapping the active operand/selection
    /// into `start` and placing the cursor on `end`.
    InsertRange,
    /// Insert a column to the right of the current matrix cell (`Shift+Space`).
    MatrixAddCol,
    /// Insert a row below the current matrix cell (`Shift+Enter`).
    MatrixAddRow,
    /// Toggle the character immediately before the caret between Latin and Greek (`Ctrl+G`).
    ToggleGreek,
    /// Expand structural selection one level up the AST (`Space`).
    ExpandSelection,
    /// Shrink structural selection one level down toward the caret.
    ShrinkSelection,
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
    MoveDown,
    /// Delete character before caret or unwrap empty structural container.
    Backspace,
    /// Delete character after caret or unwrap empty structural container.
    Delete,
    /// Commit the region (`Enter`) — never inserts a newline.
    Commit,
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
}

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
        // Fallback: nearest leaf entry.
        self.entries.iter().filter(|e| e.is_leaf).min_by(|a, b| {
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
}

/// Pure 2D structural math editor state with undo/redo history.
#[derive(Debug, Clone, PartialEq)]
pub struct StructEditor {
    stmt: MathEditStmt,
    cursor: EditCursor,
    undo_stack: Vec<EditorSnapshot>,
    redo_stack: Vec<EditorSnapshot>,
    max_history: usize,
}

impl Default for StructEditor {
    fn default() -> Self {
        Self::new_empty()
    }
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
        }
    }

    /// Build an editor initialized from a parsed [`Statement`].
    pub fn from_statement(stmt: &Statement) -> Self {
        let edit_stmt = match stmt {
            Statement::Define { name, expr } | Statement::GlobalDefine { name, expr } => {
                MathEditStmt::Define {
                    lhs: MathEditNode::Token(name.clone()),
                    rhs: MathEditNode::from_expr(expr),
                }
            }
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
            Statement::SymbolicEval { .. } => MathEditStmt::Evaluate {
                expr: MathEditNode::Token(mathcrab_render::to_text(stmt)),
                unit_slot: None,
            },
            Statement::Evaluate(expr) => MathEditStmt::Evaluate {
                expr: MathEditNode::from_expr(expr),
                unit_slot: None,
            },
        };
        let mut editor = Self {
            stmt: edit_stmt,
            cursor: EditCursor::new(NodePath::single(PathStep::StmtBare), 0),
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            max_history: DEFAULT_MAX_HISTORY,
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
    /// Empty or whitespace-only input returns [`Self::new_empty`]. If parsing
    /// fails, returns an `Err(ParseError)`.
    pub fn from_source(src: &str) -> Result<Self, mathcrab_parser::ParseError> {
        if src.trim().is_empty() {
            return Ok(Self::new_empty());
        }
        let parsed = mathcrab_parser::parse_statement(src)?;
        Ok(Self::from_statement(&parsed))
    }

    /// Borrow the current structural statement.
    pub fn stmt(&self) -> &MathEditStmt {
        &self.stmt
    }

    /// Borrow the current edit cursor.
    pub fn cursor(&self) -> &EditCursor {
        &self.cursor
    }

    /// Return the currently selected [`NodePath`] (expanded by `selection_depth`).
    pub fn selected_path(&self) -> NodePath {
        self.cursor.selected_path()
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
            };
        }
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
        match &self.stmt {
            MathEditStmt::Bare(node) => node.has_placeholders(),
            MathEditStmt::Define { lhs, rhs } => lhs.has_placeholders() || rhs.has_placeholders(),
            MathEditStmt::Evaluate { expr, .. } => expr.has_placeholders(),
        }
    }

    /// Return the canonical source of the optional evaluation unit slot when filled.
    pub fn unit_slot_source(&self) -> Option<String> {
        match &self.stmt {
            MathEditStmt::Evaluate {
                unit_slot: Some(node),
                ..
            } if !node.has_placeholders() => Some(node.to_canonical_source()),
            _ => None,
        }
    }

    /// Populate or clear the optional trailing display-unit conversion slot on
    /// an [`MathEditStmt::Evaluate`] statement (no-op for other statement kinds).
    pub fn set_unit_slot(&mut self, unit: Option<&str>) {
        if let MathEditStmt::Evaluate { unit_slot, .. } = &mut self.stmt {
            *unit_slot = match unit.map(str::trim).filter(|u| !u.is_empty()) {
                Some(sym) => Some(MathEditNode::Token(sym.to_string())),
                None => Some(MathEditNode::Placeholder),
            };
        }
    }

    /// Convert the current structural tree into a [`Statement`].
    ///
    /// Returns `None` cleanly whenever unfinished placeholders or incomplete
    /// tokens exist, so callers never surface noisy syntax errors mid-edit.
    pub fn to_statement(&self) -> Option<Statement> {
        match &self.stmt {
            MathEditStmt::Bare(node) => Some(Statement::Evaluate(node.to_expr()?)),
            MathEditStmt::Evaluate { expr, .. } => Some(Statement::Evaluate(expr.to_expr()?)),
            MathEditStmt::Define { lhs, rhs } => {
                let rhs_expr = rhs.to_expr()?;
                match lhs {
                    MathEditNode::Token(name) => {
                        let name = name.trim();
                        if is_valid_identifier(name) && !is_reserved_name(name) {
                            Some(Statement::Define {
                                name: name.to_string(),
                                expr: rhs_expr,
                            })
                        } else {
                            None
                        }
                    }
                    MathEditNode::Call { name, args } => {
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
                    _ => None,
                }
            }
        }
    }

    /// Convert the primary expression into a core [`Expr`] suitable for
    /// [`mathcrab_render::layout()`], returning `None` if incomplete.
    pub fn to_render_expr(&self) -> Option<Expr> {
        match &self.stmt {
            MathEditStmt::Bare(node) => node.to_expr(),
            MathEditStmt::Define { rhs, .. } => rhs.to_expr(),
            MathEditStmt::Evaluate { expr, .. } => expr.to_expr(),
        }
    }

    /// Serialize the current editing tree to canonical linear Mathcrab source.
    pub fn to_canonical_source(&self) -> String {
        match &self.stmt {
            MathEditStmt::Bare(node) => node.to_canonical_source(),
            MathEditStmt::Define { lhs, rhs } => {
                format!(
                    "{} := {}",
                    lhs.to_canonical_source(),
                    rhs.to_canonical_source()
                )
            }
            MathEditStmt::Evaluate { expr, unit_slot } => match unit_slot {
                Some(unit) if !matches!(unit, MathEditNode::Placeholder) => {
                    format!(
                        "{} = {}",
                        expr.to_canonical_source(),
                        unit.to_canonical_source()
                    )
                }
                _ => format!("{} =", expr.to_canonical_source()),
            },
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
        let annotated = layout_stmt(&self.stmt, style, shaper, eval_text, is_unit);
        let mut entries = Vec::new();
        collect_slots(Point { x: 0.0, y: 0.0 }, &annotated, &mut entries);
        (annotated.layout, SlotMap { entries })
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
        let node = self.node_at(&self.cursor.path)?;
        let x_offset = match node {
            MathEditNode::Token(s) | MathEditNode::StringLit(s) => {
                let prefix: String = s.chars().take(self.cursor.caret).collect();
                let is_ident = matches!(node, MathEditNode::Token(_))
                    && is_valid_identifier(s.trim())
                    && !is_reserved_name(s.trim());
                let text_style = TextStyle {
                    italic: is_ident,
                    bold: false,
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
                let is_ident = matches!(node, MathEditNode::Token(_))
                    && is_valid_identifier(s.trim())
                    && !is_reserved_name(s.trim());
                let text_style = TextStyle {
                    italic: is_ident,
                    bold: false,
                };
                nearest_caret_offset(s, rel_x, leaf_entry.font_size, text_style, shaper)
            }
            _ => 0,
        };
        self.cursor = EditCursor::new(target_path, caret);
        true
    }

    /// Apply an editing action to the structural editor.
    pub fn apply(&mut self, action: MathEditAction) -> MathEditOutcome {
        match action {
            MathEditAction::Commit => MathEditOutcome::CommitAndAdvance,
            MathEditAction::Undo => self.undo(),
            MathEditAction::Redo => self.redo(),
            MathEditAction::ExpandSelection => self.expand_selection(),
            MathEditAction::ShrinkSelection => self.shrink_selection(),
            MathEditAction::NextSlot => self.move_slot(1),
            MathEditAction::PrevSlot => self.move_slot(-1),
            MathEditAction::MoveLeft => self.move_left(),
            MathEditAction::MoveRight => self.move_right(),
            MathEditAction::MoveUp => self.move_vertical(true),
            MathEditAction::MoveDown => self.move_vertical(false),
            MathEditAction::ToggleGreek => self.toggle_greek(),
            MathEditAction::NthRoot => self.insert_nth_root(),
            MathEditAction::InsertMatrix { rows, cols } => self.insert_matrix(rows, cols),
            MathEditAction::InsertVector => self.insert_matrix(2, 1),
            MathEditAction::InsertCompare(op) => self.insert_compare(op),
            MathEditAction::InsertRange => self.insert_range(),
            MathEditAction::MatrixAddCol => self.matrix_add_col(),
            MathEditAction::MatrixAddRow => self.matrix_add_row(),
            MathEditAction::Backspace => self.backspace(),
            MathEditAction::Delete => self.delete(),
            MathEditAction::InsertChar(ch) => self.insert_char(ch),
        }
    }

    /// Borrow the node at `path`, if valid.
    pub fn node_at(&self, path: &NodePath) -> Option<&MathEditNode> {
        let (&first, rest) = path.0.split_first()?;
        let root = match (&self.stmt, first) {
            (MathEditStmt::Bare(node), PathStep::StmtBare) => node,
            (MathEditStmt::Define { lhs, .. }, PathStep::StmtDefineLhs) => lhs,
            (MathEditStmt::Define { rhs, .. }, PathStep::StmtDefineRhs) => rhs,
            (MathEditStmt::Evaluate { expr, .. }, PathStep::StmtEvalExpr) => expr,
            (
                MathEditStmt::Evaluate {
                    unit_slot: Some(unit),
                    ..
                },
                PathStep::StmtEvalUnit,
            ) => unit,
            _ => return None,
        };
        get_node_rel(root, rest)
    }

    fn node_at_mut(&mut self, path: &NodePath) -> Option<&mut MathEditNode> {
        let (&first, rest) = path.0.split_first()?;
        let root = match (&mut self.stmt, first) {
            (MathEditStmt::Bare(node), PathStep::StmtBare) => node,
            (MathEditStmt::Define { lhs, .. }, PathStep::StmtDefineLhs) => lhs,
            (MathEditStmt::Define { rhs, .. }, PathStep::StmtDefineRhs) => rhs,
            (MathEditStmt::Evaluate { expr, .. }, PathStep::StmtEvalExpr) => expr,
            (
                MathEditStmt::Evaluate {
                    unit_slot: Some(unit),
                    ..
                },
                PathStep::StmtEvalUnit,
            ) => unit,
            _ => return None,
        };
        get_node_rel_mut(root, rest)
    }

    fn push_undo(&mut self) {
        self.undo_stack.push(EditorSnapshot {
            stmt: self.stmt.clone(),
            cursor: self.cursor.clone(),
        });
        if self.undo_stack.len() > self.max_history {
            self.undo_stack.remove(0);
        }
        self.redo_stack.clear();
    }

    fn undo(&mut self) -> MathEditOutcome {
        let Some(prev) = self.undo_stack.pop() else {
            return MathEditOutcome::NoOp;
        };
        self.redo_stack.push(EditorSnapshot {
            stmt: self.stmt.clone(),
            cursor: self.cursor.clone(),
        });
        self.stmt = prev.stmt;
        self.cursor = prev.cursor;
        MathEditOutcome::Changed
    }

    fn redo(&mut self) -> MathEditOutcome {
        let Some(next) = self.redo_stack.pop() else {
            return MathEditOutcome::NoOp;
        };
        self.undo_stack.push(EditorSnapshot {
            stmt: self.stmt.clone(),
            cursor: self.cursor.clone(),
        });
        self.stmt = next.stmt;
        self.cursor = next.cursor;
        MathEditOutcome::Changed
    }

    fn expand_selection(&mut self) -> MathEditOutcome {
        let max_depth = self.cursor.path.len().saturating_sub(1);
        if self.cursor.selection_depth < max_depth {
            self.cursor.selection_depth += 1;
            MathEditOutcome::Changed
        } else {
            MathEditOutcome::NoOp
        }
    }

    fn shrink_selection(&mut self) -> MathEditOutcome {
        if self.cursor.selection_depth > 0 {
            self.cursor.selection_depth -= 1;
            MathEditOutcome::Changed
        } else {
            MathEditOutcome::NoOp
        }
    }

    fn leaf_paths(&self) -> Vec<NodePath> {
        let mut out = Vec::new();
        match &self.stmt {
            MathEditStmt::Bare(node) => {
                collect_leaves(node, &NodePath::single(PathStep::StmtBare), &mut out);
            }
            MathEditStmt::Define { lhs, rhs } => {
                collect_leaves(lhs, &NodePath::single(PathStep::StmtDefineLhs), &mut out);
                collect_leaves(rhs, &NodePath::single(PathStep::StmtDefineRhs), &mut out);
            }
            MathEditStmt::Evaluate { expr, unit_slot } => {
                collect_leaves(expr, &NodePath::single(PathStep::StmtEvalExpr), &mut out);
                if let Some(unit) = unit_slot {
                    collect_leaves(unit, &NodePath::single(PathStep::StmtEvalUnit), &mut out);
                }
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
        let leaves = self.leaf_paths();
        let Some(pos) = leaves.iter().position(|p| p == &self.cursor.path) else {
            return MathEditOutcome::NoOp;
        };
        let target_idx = pos as isize + delta;
        if target_idx < 0 || target_idx as usize >= leaves.len() {
            return MathEditOutcome::NoOp;
        }
        let target = leaves[target_idx as usize].clone();
        let caret = self.node_at(&target).map_or(0, MathEditNode::leaf_char_len);
        self.cursor = EditCursor::new(target, caret);
        MathEditOutcome::Changed
    }

    fn move_left(&mut self) -> MathEditOutcome {
        if self.cursor.selection_depth > 0 {
            let sel = self.cursor.selected_path();
            if let Some(first) = self.first_leaf_under(&sel) {
                self.cursor = EditCursor::new(first, 0);
                return MathEditOutcome::Changed;
            }
            self.cursor.selection_depth = 0;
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
        let char_len = self
            .node_at(&self.cursor.path)
            .map_or(0, MathEditNode::leaf_char_len);
        if self.cursor.caret < char_len {
            self.cursor.caret += 1;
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
        // At the end of a structural box with no following leaf (e.g. `3^2` at end of exponent):
        // step out by expanding selection one level so subsequent `+`/`-`/`*` attach to the wrapper.
        let max_depth = self.cursor.path.len().saturating_sub(1);
        if self.cursor.selection_depth < max_depth && is_exitable_slot(self.cursor.path.last()) {
            self.cursor.selection_depth += 1;
            return MathEditOutcome::Changed;
        }
        MathEditOutcome::NoOp
    }

    fn move_vertical(&mut self, up: bool) -> MathEditOutcome {
        // Walk up from current path to find the nearest 2D vertical structure.
        for depth in (1..self.cursor.path.len()).rev() {
            let step = self.cursor.path.0[depth];
            let parent_path = NodePath(self.cursor.path.0[..depth].to_vec());
            let target_step = match (step, up) {
                (PathStep::FractionDen, true) => Some(PathStep::FractionNum),
                (PathStep::FractionNum, false) => Some(PathStep::FractionDen),
                (PathStep::PowerBase, true) => Some(PathStep::PowerExp),
                (PathStep::PowerExp, false) => Some(PathStep::PowerBase),
                (PathStep::IndexArg(_), true) => Some(PathStep::IndexTarget),
                (PathStep::IndexTarget, false) => Some(PathStep::IndexArg(0)),
                (PathStep::MatrixCell { row, col }, true) if row > 0 => {
                    Some(PathStep::MatrixCell { row: row - 1, col })
                }
                (PathStep::MatrixCell { row, col }, false) => {
                    if let Some(MathEditNode::Matrix { rows, .. }) = self.node_at(&parent_path)
                        && row + 1 < *rows
                    {
                        Some(PathStep::MatrixCell { row: row + 1, col })
                    } else {
                        None
                    }
                }
                _ => None,
            };
            if let Some(next_step) = target_step {
                let target_root = parent_path.with(next_step);
                if let Some(leaf) = self.first_leaf_under(&target_root) {
                    let caret = self.node_at(&leaf).map_or(0, MathEditNode::leaf_char_len);
                    self.cursor = EditCursor::new(leaf, caret);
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
            if let PathStep::MatrixCell { row, col } = self.cursor.path.0[depth] {
                let matrix_path = NodePath(self.cursor.path.0[..depth].to_vec());
                return Some((matrix_path, row, col));
            }
        }
        None
    }

    fn matrix_add_col(&mut self) -> MathEditOutcome {
        let Some((matrix_path, row, col)) = self.find_enclosing_matrix() else {
            return MathEditOutcome::NoOp;
        };
        self.push_undo();
        if let Some(MathEditNode::Matrix { rows, cols, cells }) = self.node_at_mut(&matrix_path) {
            let new_cols = *cols + 1;
            let insert_col = col + 1;
            let mut new_cells = Vec::with_capacity(*rows * new_cols);
            for r in 0..*rows {
                for c in 0..*cols {
                    new_cells.push(std::mem::replace(
                        &mut cells[r * *cols + c],
                        MathEditNode::Placeholder,
                    ));
                    if c + 1 == insert_col {
                        new_cells.push(MathEditNode::Placeholder);
                    }
                }
            }
            *cols = new_cols;
            *cells = new_cells;
            self.cursor = EditCursor::new(
                matrix_path.with(PathStep::MatrixCell {
                    row,
                    col: insert_col,
                }),
                0,
            );
            return MathEditOutcome::Changed;
        }
        MathEditOutcome::NoOp
    }

    fn matrix_add_row(&mut self) -> MathEditOutcome {
        let Some((matrix_path, row, col)) = self.find_enclosing_matrix() else {
            return MathEditOutcome::NoOp;
        };
        self.push_undo();
        if let Some(MathEditNode::Matrix { rows, cols, cells }) = self.node_at_mut(&matrix_path) {
            let insert_row = row + 1;
            let insert_idx = insert_row * *cols;
            let new_row = vec![MathEditNode::Placeholder; *cols];
            cells.splice(insert_idx..insert_idx, new_row);
            *rows += 1;
            self.cursor = EditCursor::new(
                matrix_path.with(PathStep::MatrixCell {
                    row: insert_row,
                    col,
                }),
                0,
            );
            return MathEditOutcome::Changed;
        }
        MathEditOutcome::NoOp
    }

    fn insert_char(&mut self, ch: char) -> MathEditOutcome {
        // Ignore control / newline characters.
        if ch == '\n' || ch == '\r' || ch.is_control() {
            return MathEditOutcome::NoOp;
        }

        // Inside a string literal, insert literally (except closing quote).
        if self.cursor.selection_depth == 0
            && matches!(
                self.node_at(&self.cursor.path),
                Some(MathEditNode::StringLit(_))
            )
        {
            self.push_undo();
            let path = self.cursor.path.clone();
            let caret = self.cursor.caret;
            if let Some(MathEditNode::StringLit(s)) = self.node_at_mut(&path) {
                insert_char_at(s, caret, ch);
            }
            self.cursor.caret += 1;
            return MathEditOutcome::Changed;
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
            '|' => self.insert_abs(),
            '+' => self.insert_binary(BinaryOp::Add),
            '-' => self.handle_minus(),
            '*' => self.insert_binary(BinaryOp::Mul),
            '!' => self.insert_unary(UnaryOp::Not),
            ' ' => self.expand_selection(),
            _ => self.insert_token_char(ch),
        }
    }

    fn handle_colon(&mut self) -> MathEditOutcome {
        match &self.stmt {
            MathEditStmt::Bare(_) => {
                self.push_undo();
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
                self.cursor = EditCursor::new(NodePath::single(PathStep::StmtDefineRhs), 0);
                MathEditOutcome::Changed
            }
            MathEditStmt::Define { .. } | MathEditStmt::Evaluate { .. } => MathEditOutcome::NoOp,
        }
    }

    fn handle_equals(&mut self) -> MathEditOutcome {
        match &self.stmt {
            MathEditStmt::Bare(_) => {
                self.push_undo();
                let old_stmt = std::mem::replace(
                    &mut self.stmt,
                    MathEditStmt::Bare(MathEditNode::Placeholder),
                );
                let MathEditStmt::Bare(expr) = old_stmt else {
                    unreachable!();
                };
                self.stmt = MathEditStmt::Evaluate {
                    expr,
                    unit_slot: Some(MathEditNode::Placeholder),
                };
                self.cursor = EditCursor::new(NodePath::single(PathStep::StmtEvalUnit), 0);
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
        if let Some(slot) = self.node_at_mut(&target_path) {
            let num = std::mem::replace(slot, MathEditNode::Placeholder);
            *slot = MathEditNode::Fraction {
                num: Box::new(num),
                den: Box::new(MathEditNode::Placeholder),
            };
        }
        self.cursor = EditCursor::new(target_path.with(PathStep::FractionDen), 0);
        MathEditOutcome::Changed
    }

    fn wrap_power(&mut self) -> MathEditOutcome {
        let target_path = self.cursor.selected_path();
        if self.node_at(&target_path).is_none() {
            return MathEditOutcome::NoOp;
        }
        self.push_undo();
        if let Some(slot) = self.node_at_mut(&target_path) {
            let base = std::mem::replace(slot, MathEditNode::Placeholder);
            *slot = MathEditNode::Power {
                base: Box::new(base),
                exp: Box::new(MathEditNode::Placeholder),
            };
        }
        self.cursor = EditCursor::new(target_path.with(PathStep::PowerExp), 0);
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
        if self.cursor.selection_depth == 0
            && let Some(MathEditNode::Token(name)) = self.node_at(&self.cursor.path)
        {
            let trimmed = name.trim();
            if self.cursor.caret == name.chars().count()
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
        // Jump out of the nearest enclosing `Parens` or `Call` by selecting it.
        for depth in (1..self.cursor.path.len()).rev() {
            if matches!(
                self.cursor.path.0[depth],
                PathStep::ParensInner | PathStep::CallArg(_)
            ) {
                self.cursor.selection_depth = self.cursor.path.len() - depth;
                return MathEditOutcome::Changed;
            }
        }
        MathEditOutcome::NoOp
    }

    fn handle_comma(&mut self) -> MathEditOutcome {
        // Add a new argument inside the nearest enclosing `Call` or `Index`.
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
        MathEditOutcome::NoOp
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
        self.insert_binary(BinaryOp::Sub)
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

    fn insert_binary(&mut self, op: BinaryOp) -> MathEditOutcome {
        let mut target_path = self.cursor.selected_path();
        if self.node_at(&target_path).is_none() {
            return MathEditOutcome::NoOp;
        }
        // When no explicit `Space` selection is active, climb out of higher-or-equal
        // precedence inline operators on the right-hand side (e.g. `a*b` + `+` -> `(a*b) + ▯`,
        // `a+b` + `+` -> `(a+b) + ▯`, while `a+b` + `*` stays `a + (b * ▯)`).
        if self.cursor.selection_depth == 0 {
            while let Some(parent_path) = target_path.parent() {
                let last_step = target_path.last();
                let should_climb = match (self.node_at(&parent_path), last_step) {
                    (
                        Some(MathEditNode::Binary { op: parent_op, .. }),
                        Some(PathStep::BinaryRhs),
                    ) => parent_op.precedence() >= op.precedence(),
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

        self.push_undo();
        if let Some(slot) = self.node_at_mut(&target_path) {
            let lhs = std::mem::replace(slot, MathEditNode::Placeholder);
            *slot = MathEditNode::Binary {
                op,
                lhs: Box::new(lhs),
                rhs: Box::new(MathEditNode::Placeholder),
            };
        }
        self.cursor = EditCursor::new(target_path.with(PathStep::BinaryRhs), 0);
        MathEditOutcome::Changed
    }

    fn insert_compare(&mut self, op: CompareOp) -> MathEditOutcome {
        let mut target_path = self.cursor.selected_path();
        if self.node_at(&target_path).is_none() {
            return MathEditOutcome::NoOp;
        }
        if self.cursor.selection_depth == 0 {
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
            let lhs = std::mem::replace(slot, MathEditNode::Placeholder);
            *slot = MathEditNode::Compare {
                op,
                lhs: Box::new(lhs),
                rhs: Box::new(MathEditNode::Placeholder),
            };
        }
        self.cursor = EditCursor::new(target_path.with(PathStep::CompareRhs), 0);
        MathEditOutcome::Changed
    }

    fn insert_range(&mut self) -> MathEditOutcome {
        let mut target_path = self.cursor.selected_path();
        if self.node_at(&target_path).is_none() {
            return MathEditOutcome::NoOp;
        }
        if self.cursor.selection_depth == 0 {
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
                next: None,
                end: Box::new(MathEditNode::Placeholder),
            };
        }
        self.cursor = EditCursor::new(target_path.with(PathStep::RangeEnd), 0);
        MathEditOutcome::Changed
    }

    fn insert_token_char(&mut self, ch: char) -> MathEditOutcome {
        if self.cursor.selection_depth > 0 {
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
            Some(MathEditNode::Token(_)) => {
                self.push_undo();
                if let Some(MathEditNode::Token(s)) = self.node_at_mut(&path) {
                    insert_char_at(s, caret, ch);
                }
                self.cursor.caret += 1;
                MathEditOutcome::Changed
            }
            _ => MathEditOutcome::NoOp,
        }
    }

    fn backspace(&mut self) -> MathEditOutcome {
        if self.cursor.selection_depth > 0 {
            let target = self.cursor.selected_path();
            self.push_undo();
            if let Some(slot) = self.node_at_mut(&target) {
                *slot = MathEditNode::Placeholder;
            }
            self.cursor = EditCursor::new(target, 0);
            return MathEditOutcome::Changed;
        }

        let path = self.cursor.path.clone();
        let caret = self.cursor.caret;
        match self.node_at(&path) {
            Some(MathEditNode::Token(s)) if caret > 0 => {
                let will_empty = s.chars().count() == 1;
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
            Some(_) => self.unwrap_empty_parent(),
            None => MathEditOutcome::NoOp,
        }
    }

    fn delete(&mut self) -> MathEditOutcome {
        if self.cursor.selection_depth > 0 {
            let target = self.cursor.selected_path();
            self.push_undo();
            if let Some(slot) = self.node_at_mut(&target) {
                *slot = MathEditNode::Placeholder;
            }
            self.cursor = EditCursor::new(target, 0);
            return MathEditOutcome::Changed;
        }

        let path = self.cursor.path.clone();
        let caret = self.cursor.caret;
        match self.node_at(&path) {
            Some(MathEditNode::Token(s)) if caret < s.chars().count() => {
                let will_empty = s.chars().count() == 1;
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
            Some(MathEditNode::Placeholder) => self.unwrap_empty_parent(),
            _ => MathEditOutcome::NoOp,
        }
    }

    fn unwrap_empty_parent(&mut self) -> MathEditOutcome {
        // Statement-level unwrapping: e.g. `v := ▯` -> `v`, `F = ▯` -> `F`.
        if self.cursor.path.len() == 1 {
            match (&self.stmt, self.cursor.path.0[0]) {
                (
                    MathEditStmt::Define {
                        rhs: MathEditNode::Placeholder,
                        ..
                    },
                    PathStep::StmtDefineRhs,
                ) => {
                    self.push_undo();
                    let old = std::mem::replace(
                        &mut self.stmt,
                        MathEditStmt::Bare(MathEditNode::Placeholder),
                    );
                    let MathEditStmt::Define { lhs, .. } = old else {
                        unreachable!();
                    };
                    self.stmt = MathEditStmt::Bare(lhs);
                    let root = NodePath::single(PathStep::StmtBare);
                    let leaf = self.last_leaf_under(&root).unwrap_or(root);
                    let caret = self.node_at(&leaf).map_or(0, MathEditNode::leaf_char_len);
                    self.cursor = EditCursor::new(leaf, caret);
                    return MathEditOutcome::Changed;
                }
                (
                    MathEditStmt::Evaluate {
                        unit_slot: Some(MathEditNode::Placeholder),
                        ..
                    },
                    PathStep::StmtEvalUnit,
                ) => {
                    self.push_undo();
                    let old = std::mem::replace(
                        &mut self.stmt,
                        MathEditStmt::Bare(MathEditNode::Placeholder),
                    );
                    let MathEditStmt::Evaluate { expr, .. } = old else {
                        unreachable!();
                    };
                    self.stmt = MathEditStmt::Bare(expr);
                    let root = NodePath::single(PathStep::StmtBare);
                    let leaf = self.last_leaf_under(&root).unwrap_or(root);
                    let caret = self.node_at(&leaf).map_or(0, MathEditNode::leaf_char_len);
                    self.cursor = EditCursor::new(leaf, caret);
                    return MathEditOutcome::Changed;
                }
                _ => return MathEditOutcome::NoOp,
            }
        }

        let Some(parent_path) = self.cursor.path.parent() else {
            return MathEditOutcome::NoOp;
        };
        let Some(last_step) = self.cursor.path.last() else {
            return MathEditOutcome::NoOp;
        };
        let is_placeholder = matches!(
            self.node_at(&self.cursor.path),
            Some(MathEditNode::Placeholder)
        );

        let can_unwrap = match (self.node_at(&parent_path), last_step) {
            (
                Some(MathEditNode::Fraction { .. }),
                PathStep::FractionDen | PathStep::FractionNum,
            )
            | (Some(MathEditNode::Power { .. }), PathStep::PowerExp | PathStep::PowerBase)
            | (Some(MathEditNode::Binary { .. }), PathStep::BinaryRhs | PathStep::BinaryLhs)
            | (
                Some(MathEditNode::NthRoot { .. }),
                PathStep::NthRootIndex | PathStep::NthRootRadicand,
            )
            | (Some(MathEditNode::Call { .. }), PathStep::CallArg(_))
            | (Some(MathEditNode::Index { .. }), PathStep::IndexArg(_)) => is_placeholder,
            (Some(MathEditNode::Unary { .. }), PathStep::UnaryOperand)
            | (Some(MathEditNode::Sqrt(_)), PathStep::SqrtRadicand)
            | (Some(MathEditNode::Parens(_)), PathStep::ParensInner)
            | (Some(MathEditNode::Abs(_)), PathStep::AbsInner) => true,
            _ => false,
        };

        if !can_unwrap {
            return MathEditOutcome::NoOp;
        }

        self.push_undo();
        let Some(parent_slot) = self.node_at_mut(&parent_path) else {
            return MathEditOutcome::NoOp;
        };

        // Handle multi-arg Call / Index removal separately so we keep the container.
        if let (MathEditNode::Call { args, .. }, PathStep::CallArg(idx)) =
            (&mut *parent_slot, last_step)
            && args.len() > 1
            && idx < args.len()
        {
            args.remove(idx);
            let next_idx = idx.saturating_sub(1);
            let target = parent_path.with(PathStep::CallArg(next_idx));
            let leaf = self.last_leaf_under(&target).unwrap_or(target);
            let caret = self.node_at(&leaf).map_or(0, MathEditNode::leaf_char_len);
            self.cursor = EditCursor::new(leaf, caret);
            return MathEditOutcome::Changed;
        }
        if let (MathEditNode::Index { indices, .. }, PathStep::IndexArg(idx)) =
            (&mut *parent_slot, last_step)
            && indices.len() > 1
            && idx < indices.len()
        {
            indices.remove(idx);
            let next_idx = idx.saturating_sub(1);
            let target = parent_path.with(PathStep::IndexArg(next_idx));
            let leaf = self.last_leaf_under(&target).unwrap_or(target);
            let caret = self.node_at(&leaf).map_or(0, MathEditNode::leaf_char_len);
            self.cursor = EditCursor::new(leaf, caret);
            return MathEditOutcome::Changed;
        }

        let old_parent = std::mem::replace(parent_slot, MathEditNode::Placeholder);
        let survivor = match (old_parent, last_step) {
            (MathEditNode::Fraction { num, .. }, PathStep::FractionDen) => *num,
            (MathEditNode::Fraction { den, .. }, PathStep::FractionNum) => *den,
            (MathEditNode::Power { base, .. }, PathStep::PowerExp) => *base,
            (MathEditNode::Power { exp, .. }, PathStep::PowerBase) => *exp,
            (MathEditNode::Binary { lhs, .. }, PathStep::BinaryRhs) => *lhs,
            (MathEditNode::Binary { rhs, .. }, PathStep::BinaryLhs) => *rhs,
            (MathEditNode::Unary { operand, .. }, PathStep::UnaryOperand) => *operand,
            (MathEditNode::Sqrt(rad), PathStep::SqrtRadicand) => *rad,
            (MathEditNode::NthRoot { radicand, .. }, PathStep::NthRootIndex) => {
                MathEditNode::Sqrt(radicand)
            }
            (MathEditNode::NthRoot { index, .. }, PathStep::NthRootRadicand) => *index,
            (MathEditNode::Parens(inner), PathStep::ParensInner) => *inner,
            (MathEditNode::Abs(inner), PathStep::AbsInner) => *inner,
            (MathEditNode::Call { name, .. }, PathStep::CallArg(_)) => MathEditNode::Token(name),
            (MathEditNode::Index { target, .. }, PathStep::IndexArg(_)) => *target,
            (other, _) => other,
        };
        *parent_slot = survivor;

        let leaf = self
            .last_leaf_under(&parent_path)
            .unwrap_or_else(|| parent_path.clone());
        let caret = self.node_at(&leaf).map_or(0, MathEditNode::leaf_char_len);
        self.cursor = EditCursor::new(leaf, caret);
        MathEditOutcome::Changed
    }
}

fn is_exitable_slot(step: Option<PathStep>) -> bool {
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

fn get_node_rel<'a>(node: &'a MathEditNode, steps: &[PathStep]) -> Option<&'a MathEditNode> {
    let (&step, rest) = match steps.split_first() {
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
        (MathEditNode::Call { args, .. }, PathStep::CallArg(i)) => args.get(i)?,
        (MathEditNode::Index { target, .. }, PathStep::IndexTarget) => target.as_ref(),
        (MathEditNode::Index { indices, .. }, PathStep::IndexArg(i)) => indices.get(i)?,
        (MathEditNode::Matrix { cols, cells, .. }, PathStep::MatrixCell { row, col }) => {
            if col >= *cols {
                return None;
            }
            cells.get(row.checked_mul(*cols)?.checked_add(col)?)?
        }
        (MathEditNode::Compare { lhs, .. }, PathStep::CompareLhs) => lhs.as_ref(),
        (MathEditNode::Compare { rhs, .. }, PathStep::CompareRhs) => rhs.as_ref(),
        (MathEditNode::Logical { lhs, .. }, PathStep::LogicalLhs) => lhs.as_ref(),
        (MathEditNode::Logical { rhs, .. }, PathStep::LogicalRhs) => rhs.as_ref(),
        (MathEditNode::Range { start, .. }, PathStep::RangeStart) => start.as_ref(),
        (MathEditNode::Range { next: Some(n), .. }, PathStep::RangeNext) => n.as_ref(),
        (MathEditNode::Range { end, .. }, PathStep::RangeEnd) => end.as_ref(),
        _ => return None,
    };
    get_node_rel(child, rest)
}

fn get_node_rel_mut<'a>(
    node: &'a mut MathEditNode,
    steps: &[PathStep],
) -> Option<&'a mut MathEditNode> {
    let (&step, rest) = match steps.split_first() {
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
        (MathEditNode::Call { args, .. }, PathStep::CallArg(i)) => args.get_mut(i)?,
        (MathEditNode::Index { target, .. }, PathStep::IndexTarget) => target.as_mut(),
        (MathEditNode::Index { indices, .. }, PathStep::IndexArg(i)) => indices.get_mut(i)?,
        (MathEditNode::Matrix { cols, cells, .. }, PathStep::MatrixCell { row, col }) => {
            if col >= *cols {
                return None;
            }
            cells.get_mut(row.checked_mul(*cols)?.checked_add(col)?)?
        }
        (MathEditNode::Compare { lhs, .. }, PathStep::CompareLhs) => lhs.as_mut(),
        (MathEditNode::Compare { rhs, .. }, PathStep::CompareRhs) => rhs.as_mut(),
        (MathEditNode::Logical { lhs, .. }, PathStep::LogicalLhs) => lhs.as_mut(),
        (MathEditNode::Logical { rhs, .. }, PathStep::LogicalRhs) => rhs.as_mut(),
        (MathEditNode::Range { start, .. }, PathStep::RangeStart) => start.as_mut(),
        (MathEditNode::Range { next: Some(n), .. }, PathStep::RangeNext) => n.as_mut(),
        (MathEditNode::Range { end, .. }, PathStep::RangeEnd) => end.as_mut(),
        _ => return None,
    };
    get_node_rel_mut(child, rest)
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
    let text = text.into();
    let font_size = if font_size.is_finite() {
        font_size.max(0.0)
    } else {
        0.0
    };
    let raw = shaper.measure(&text, font_size, style);
    let metrics = normalize_metrics(raw);
    AnnotatedBox {
        layout: LayoutBox::Text(Text {
            metrics,
            text,
            font_size,
            style,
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

fn layout_stmt(
    stmt: &MathEditStmt,
    style: &LayoutStyle,
    shaper: &dyn TextShaper,
    eval_text: Option<&str>,
    is_unit: Option<&dyn Fn(&str) -> bool>,
) -> AnnotatedBox {
    match stmt {
        MathEditStmt::Bare(node) => layout_node(
            node,
            &NodePath::single(PathStep::StmtBare),
            style,
            shaper,
            is_unit,
        ),
        MathEditStmt::Define { lhs, rhs } => {
            let lhs_box = layout_node(
                lhs,
                &NodePath::single(PathStep::StmtDefineLhs),
                style,
                shaper,
                is_unit,
            );
            let op_box = make_text_annotated(
                ":=",
                style.font_size,
                TextStyle::NORMAL,
                shaper,
                None,
                false,
            );
            let rhs_box = layout_node(
                rhs,
                &NodePath::single(PathStep::StmtDefineRhs),
                style,
                shaper,
                is_unit,
            );
            make_row_annotated(
                vec![lhs_box, op_box, rhs_box],
                style.font_size * style.operator_gap,
                style.font_size,
                None,
            )
        }
        MathEditStmt::Evaluate { expr, unit_slot } => {
            let expr_box = layout_node(
                expr,
                &NodePath::single(PathStep::StmtEvalExpr),
                style,
                shaper,
                is_unit,
            );
            let eq_box =
                make_text_annotated("=", style.font_size, TextStyle::NORMAL, shaper, None, false);
            let mut items = vec![expr_box, eq_box];
            if let Some(eval) = eval_text.filter(|s| !s.is_empty()) {
                items.push(make_text_annotated(
                    eval,
                    style.font_size,
                    TextStyle::NORMAL,
                    shaper,
                    None,
                    false,
                ));
            }
            if let Some(unit) = unit_slot {
                let unit_slot_pred = |s: &str| !s.trim().is_empty();
                items.push(layout_node(
                    unit,
                    &NodePath::single(PathStep::StmtEvalUnit),
                    style,
                    shaper,
                    Some(&unit_slot_pred),
                ));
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

fn script_style(style: &LayoutStyle) -> LayoutStyle {
    let mut s = style.clone();
    s.font_size = non_neg(style.font_size * style.script_scale);
    s
}

fn wrap_delimiters(
    inner: AnnotatedBox,
    open: &str,
    close: &str,
    style: &LayoutStyle,
    shaper: &dyn TextShaper,
    path: Option<NodePath>,
) -> AnnotatedBox {
    let open_box = make_text_annotated(
        open,
        style.font_size,
        TextStyle::NORMAL,
        shaper,
        None,
        false,
    );
    let close_box = make_text_annotated(
        close,
        style.font_size,
        TextStyle::NORMAL,
        shaper,
        None,
        false,
    );
    make_row_annotated(vec![open_box, inner, close_box], 0.0, style.font_size, path)
}

fn layout_node(
    node: &MathEditNode,
    path: &NodePath,
    style: &LayoutStyle,
    shaper: &dyn TextShaper,
    is_unit: Option<&dyn Fn(&str) -> bool>,
) -> AnnotatedBox {
    match node {
        MathEditNode::Placeholder => make_text_annotated(
            PLACEHOLDER_GLYPH,
            style.font_size,
            TextStyle::NORMAL,
            shaper,
            Some(path.clone()),
            true,
        ),
        MathEditNode::Token(text) => {
            let trimmed = text.trim();
            let is_unit_token = is_unit.is_some_and(|pred| pred(trimmed));
            let is_ident =
                is_valid_identifier(trimmed) && !is_reserved_name(trimmed) && !is_unit_token;
            let ts = TextStyle {
                italic: style.italic_identifiers && is_ident,
                bold: false,
            };
            make_text_annotated(
                text.clone(),
                style.font_size,
                ts,
                shaper,
                Some(path.clone()),
                true,
            )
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
            let mut operand_box = layout_node(
                operand,
                &path.with(PathStep::UnaryOperand),
                style,
                shaper,
                is_unit,
            );
            if operand.precedence() < 3 {
                operand_box = wrap_delimiters(operand_box, "(", ")", style, shaper, None);
            }
            make_row_annotated(
                vec![op_box, operand_box],
                0.0,
                style.font_size,
                Some(path.clone()),
            )
        }
        MathEditNode::Binary { op, lhs, rhs } => {
            let mut left =
                layout_node(lhs, &path.with(PathStep::BinaryLhs), style, shaper, is_unit);
            if lhs.precedence() < op.precedence() {
                left = wrap_delimiters(left, "(", ")", style, shaper, None);
            }
            let mut right =
                layout_node(rhs, &path.with(PathStep::BinaryRhs), style, shaper, is_unit);
            let right_needs_parens = rhs.precedence() < op.precedence()
                || (*op == BinaryOp::Sub && rhs.precedence() == 1);
            if right_needs_parens {
                right = wrap_delimiters(right, "(", ")", style, shaper, None);
            }
            let op_box = make_text_annotated(
                op.display_glyph(),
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
        MathEditNode::Fraction { num, den } => {
            let num_box = layout_node(
                num,
                &path.with(PathStep::FractionNum),
                style,
                shaper,
                is_unit,
            );
            let den_box = layout_node(
                den,
                &path.with(PathStep::FractionDen),
                style,
                shaper,
                is_unit,
            );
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
            let mut base_box = layout_node(
                base,
                &path.with(PathStep::PowerBase),
                style,
                shaper,
                is_unit,
            );
            if base.precedence() < 5 {
                base_box = wrap_delimiters(base_box, "(", ")", style, shaper, None);
            }
            let exp_style = script_style(style);
            let exp_box = layout_node(
                exp,
                &path.with(PathStep::PowerExp),
                &exp_style,
                shaper,
                is_unit,
            );
            let sup_layout =
                layout_superscript(base_box.layout.clone(), exp_box.layout.clone(), style);
            let LayoutBox::Superscript(ref sup) = sup_layout else {
                unreachable!();
            };
            let base_m = base_box.layout.metrics();
            let exp_m = exp_box.layout.metrics();
            let composite_baseline = non_neg(sup.metrics.baseline.0);
            let base_y = composite_baseline - non_neg(base_m.baseline.0);
            let exp_y = (composite_baseline - non_neg(sup.shift.0)) - non_neg(exp_m.baseline.0);
            let exp_x = non_neg(base_m.width.0);

            AnnotatedBox {
                layout: sup_layout,
                path: Some(path.clone()),
                font_size: style.font_size,
                is_leaf: false,
                children: vec![
                    (Point { x: 0.0, y: base_y }, base_box),
                    (Point { x: exp_x, y: exp_y }, exp_box),
                ],
            }
        }
        MathEditNode::Sqrt(radicand) => {
            let rad_box = layout_node(
                radicand,
                &path.with(PathStep::SqrtRadicand),
                style,
                shaper,
                is_unit,
            );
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
            let idx_style = script_style(style);
            let idx_box = layout_node(
                index,
                &path.with(PathStep::NthRootIndex),
                &idx_style,
                shaper,
                is_unit,
            );
            let rad_box = layout_node(
                radicand,
                &path.with(PathStep::NthRootRadicand),
                style,
                shaper,
                is_unit,
            );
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
            let inner_box = layout_node(
                inner,
                &path.with(PathStep::ParensInner),
                style,
                shaper,
                is_unit,
            );
            wrap_delimiters(inner_box, "(", ")", style, shaper, Some(path.clone()))
        }
        MathEditNode::Abs(inner) => {
            let inner_box = layout_node(
                inner,
                &path.with(PathStep::AbsInner),
                style,
                shaper,
                is_unit,
            );
            wrap_delimiters(inner_box, "|", "|", style, shaper, Some(path.clone()))
        }
        MathEditNode::Call { name, args } => {
            let mut items = Vec::with_capacity(args.len() * 2 + 3);
            items.push(make_text_annotated(
                name.clone(),
                style.font_size,
                TextStyle::NORMAL,
                shaper,
                None,
                false,
            ));
            items.push(make_text_annotated(
                "(",
                style.font_size,
                TextStyle::NORMAL,
                shaper,
                None,
                false,
            ));
            for (i, arg) in args.iter().enumerate() {
                if i > 0 {
                    items.push(make_text_annotated(
                        ", ",
                        style.font_size,
                        TextStyle::NORMAL,
                        shaper,
                        None,
                        false,
                    ));
                }
                items.push(layout_node(
                    arg,
                    &path.with(PathStep::CallArg(i)),
                    style,
                    shaper,
                    is_unit,
                ));
            }
            items.push(make_text_annotated(
                ")",
                style.font_size,
                TextStyle::NORMAL,
                shaper,
                None,
                false,
            ));
            make_row_annotated(items, 0.0, style.font_size, Some(path.clone()))
        }
        MathEditNode::Index { target, indices } => {
            let base_box = layout_node(
                target,
                &path.with(PathStep::IndexTarget),
                style,
                shaper,
                is_unit,
            );
            let sub_style = script_style(style);
            let script_box = if indices.len() == 1 {
                layout_node(
                    &indices[0],
                    &path.with(PathStep::IndexArg(0)),
                    &sub_style,
                    shaper,
                    is_unit,
                )
            } else {
                let mut items = Vec::with_capacity(indices.len() * 2);
                for (i, idx) in indices.iter().enumerate() {
                    if i > 0 {
                        items.push(make_text_annotated(
                            ",",
                            sub_style.font_size,
                            TextStyle::NORMAL,
                            shaper,
                            None,
                            false,
                        ));
                    }
                    items.push(layout_node(
                        idx,
                        &path.with(PathStep::IndexArg(i)),
                        &sub_style,
                        shaper,
                        is_unit,
                    ));
                }
                make_row_annotated(items, 0.0, sub_style.font_size, None)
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
            let script_x = non_neg(base_m.width.0);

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
                        style,
                        shaper,
                        is_unit,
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
            wrap_delimiters(grid_box, "[", "]", style, shaper, Some(path.clone()))
        }
        MathEditNode::Compare { op, lhs, rhs } => {
            let left = layout_node(
                lhs,
                &path.with(PathStep::CompareLhs),
                style,
                shaper,
                is_unit,
            );
            let op_box = make_text_annotated(
                compare_op_str(*op),
                style.font_size,
                TextStyle::NORMAL,
                shaper,
                None,
                false,
            );
            let right = layout_node(
                rhs,
                &path.with(PathStep::CompareRhs),
                style,
                shaper,
                is_unit,
            );
            make_row_annotated(
                vec![left, op_box, right],
                style.font_size * style.operator_gap,
                style.font_size,
                Some(path.clone()),
            )
        }
        MathEditNode::Logical { op, lhs, rhs } => {
            let left = layout_node(
                lhs,
                &path.with(PathStep::LogicalLhs),
                style,
                shaper,
                is_unit,
            );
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
            let right = layout_node(
                rhs,
                &path.with(PathStep::LogicalRhs),
                style,
                shaper,
                is_unit,
            );
            make_row_annotated(
                vec![left, op_box, right],
                style.font_size * style.operator_gap,
                style.font_size,
                Some(path.clone()),
            )
        }
        MathEditNode::Range { start, next, end } => {
            let mut items = vec![layout_node(
                start,
                &path.with(PathStep::RangeStart),
                style,
                shaper,
                is_unit,
            )];
            if let Some(n) = next {
                items.push(make_text_annotated(
                    ", ",
                    style.font_size,
                    TextStyle::NORMAL,
                    shaper,
                    None,
                    false,
                ));
                items.push(layout_node(
                    n,
                    &path.with(PathStep::RangeNext),
                    style,
                    shaper,
                    is_unit,
                ));
            }
            items.push(make_text_annotated(
                "..",
                style.font_size,
                TextStyle::NORMAL,
                shaper,
                None,
                false,
            ));
            items.push(layout_node(
                end,
                &path.with(PathStep::RangeEnd),
                style,
                shaper,
                is_unit,
            ));
            make_row_annotated(items, 0.0, style.font_size, Some(path.clone()))
        }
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
        assert_eq!(ed.to_canonical_source(), "v := 10 * m / s");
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
        // 3+4 -> Space -> / -> 5 => (3 + 4) / 5
        let mut ed = StructEditor::new_empty();
        type_chars(&mut ed, "3+4");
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

    #[test]
    fn sequence_space_char_also_expands_selection() {
        let mut ed = StructEditor::new_empty();
        type_chars(&mut ed, "a+b /c");
        assert_eq!(ed.to_canonical_source(), "(a + b) / c");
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
        assert_eq!(ed.apply(MathEditAction::PrevSlot), MathEditOutcome::NoOp);
        assert_eq!(ed.apply(MathEditAction::NextSlot), MathEditOutcome::Changed);
        assert_eq!(
            ed.cursor().path,
            NodePath(vec![PathStep::StmtBare, PathStep::FractionDen])
        );
        assert_eq!(ed.apply(MathEditAction::NextSlot), MathEditOutcome::NoOp);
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
        assert_eq!(
            ed.apply(MathEditAction::ExpandSelection),
            MathEditOutcome::Changed
        );
        assert_eq!(ed.cursor().selection_depth, 1);
        assert_eq!(
            ed.apply(MathEditAction::ShrinkSelection),
            MathEditOutcome::Changed
        );
        assert_eq!(ed.cursor().selection_depth, 0);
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
    fn define_equals_on_complete_rhs_returns_request_eval() {
        let mut ed = StructEditor::new_empty();
        type_chars(&mut ed, "x:10");
        assert_eq!(
            ed.apply(MathEditAction::InsertChar('=')),
            MathEditOutcome::RequestEval
        );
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
                LayoutBox::Text(t) => out.push((t.text.clone(), t.style.italic)),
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
            unit_texts.iter().any(|(t, italic)| t == "N" && !*italic),
            "unit N should be upright"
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
            eval_texts.iter().any(|(t, italic)| t == "kN" && !*italic),
            "unit_slot token kN should be upright"
        );
    }
}
