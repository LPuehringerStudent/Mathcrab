//! Abstract syntax tree for math regions.

/// Expression node in the Mathcrab AST.
#[derive(Debug, Clone, PartialEq)]
pub enum Expr {
    /// Numeric literal (finite IEEE-754 binary64).
    Number(f64),
    /// Boolean literal.
    Bool(bool),
    /// String literal, stored unescaped.
    String(String),
    /// Affine temperature literal such as `20 °C` or `68 degF`.
    AffineQuantity {
        /// Numeric value in the literal's unit scale.
        value: f64,
        /// Unit symbol, validated against the units table during evaluation.
        unit: String,
    },
    /// Variable, constant, or unit identifier.
    Ident(String),
    /// Arithmetic negation.
    Neg(Box<Expr>),
    /// Boolean negation.
    Not(Box<Expr>),
    /// Function call by name with already-parsed argument expressions.
    Call {
        /// Called function name.
        name: String,
        /// Argument expressions in source order.
        args: Vec<Expr>,
    },
    /// Arithmetic binary operation.
    Binary {
        /// Arithmetic operator.
        op: BinOp,
        /// Left operand.
        lhs: Box<Expr>,
        /// Right operand.
        rhs: Box<Expr>,
    },
    /// Comparison operation producing a boolean.
    Compare {
        /// Comparison operator.
        op: CompareOp,
        /// Left operand.
        lhs: Box<Expr>,
        /// Right operand.
        rhs: Box<Expr>,
    },
    /// Short-circuiting logical operation.
    Logical {
        /// Logical operator.
        op: LogicalOp,
        /// Left operand.
        lhs: Box<Expr>,
        /// Right operand.
        rhs: Box<Expr>,
    },
    /// One-dimensional vector literal such as `[a, b, c]`.
    Vector(Vec<Expr>),
    /// Two-dimensional row-major matrix literal such as `[a, b; c, d]`.
    Matrix {
        /// Number of rows; non-zero for parsed literals.
        rows: usize,
        /// Number of columns; non-zero for parsed literals.
        cols: usize,
        /// Row-major scalar element expressions, length `rows * cols`.
        data: Vec<Expr>,
    },
    /// Inclusive range expression `start..end` or `start, next .. end`.
    Range {
        /// Inclusive first value.
        start: Box<Expr>,
        /// Optional second value; when present the step is `next - start`.
        next: Option<Box<Expr>>,
        /// Inclusive last value.
        end: Box<Expr>,
    },
    /// Array or range indexing such as `v[i]` or `A[i, j]` (zero-based).
    Index {
        /// Indexed expression.
        target: Box<Expr>,
        /// Index expressions in source order (one for vectors/ranges, two for matrices).
        indices: Vec<Expr>,
    },
}

/// Arithmetic binary operators.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BinOp {
    /// Addition.
    Add,
    /// Subtraction.
    Sub,
    /// Multiplication.
    Mul,
    /// Division.
    Div,
    /// Exponentiation.
    Pow,
}

/// Comparison operators producing boolean values.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompareOp {
    /// Equal.
    Eq,
    /// Not equal.
    Ne,
    /// Less than.
    Lt,
    /// Less than or equal.
    Le,
    /// Greater than.
    Gt,
    /// Greater than or equal.
    Ge,
}

/// Short-circuiting logical operators.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogicalOp {
    /// Logical AND (`&&`).
    And,
    /// Logical OR (`||`).
    Or,
}

/// A single math region: either a definition (`x := ...`) or an evaluation (`x =`).
#[derive(Debug, Clone, PartialEq)]
pub enum Statement {
    /// Bind a name to an expression's value.
    Define {
        /// Name being defined.
        name: String,
        /// Expression to evaluate eagerly.
        expr: Expr,
    },
    /// Evaluate an expression without changing the environment.
    Evaluate(Expr),
}
