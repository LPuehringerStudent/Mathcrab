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

/// True when `name` uses the identifier spelling accepted by the parser
/// lexer for function and parameter names.
///
/// Identifiers start with a letter, `_`, or `°` and continue with
/// alphanumeric characters, `_`, or `°`.
pub fn is_valid_identifier(name: &str) -> bool {
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !(first.is_alphabetic() || first == '_' || first == '°') {
        return false;
    }
    chars.all(|ch| ch.is_alphanumeric() || ch == '_' || ch == '°')
}

/// True for language keywords and operator spellings that cannot be used as
/// function names or parameter names.
///
/// The parser rejects these at parse time; the evaluator also validates
/// manually constructed AST nodes so malformed definitions never bind.
pub fn is_reserved_name(name: &str) -> bool {
    name.is_empty()
        || matches!(
            name,
            "true"
                | "false"
                | "if"
                | "+"
                | "-"
                | "*"
                | "/"
                | "^"
                | "="
                | ":="
                | "=="
                | "!="
                | "<"
                | "<="
                | ">"
                | ">="
                | "&&"
                | "||"
                | "!"
                | ","
                | ";"
                | "."
                | ".."
                | "("
                | ")"
                | "["
                | "]"
        )
}

/// A single math region: a variable definition (`x := ...`), a function
/// definition (`f(x, y) := ...`), or an evaluation (`x =`).
#[derive(Debug, Clone, PartialEq)]
pub enum Statement {
    /// Bind a name to an expression's value.
    Define {
        /// Name being defined.
        name: String,
        /// Expression to evaluate eagerly.
        expr: Expr,
    },
    /// Define a user function with lexical capture at this worksheet point.
    DefineFunction {
        /// Function name bound in the environment.
        name: String,
        /// Parameter names in declaration order; must be unique and not
        /// reserved language names.
        params: Vec<String>,
        /// Single-expression body evaluated in a parameter frame plus the
        /// captured lexical snapshot.
        body: Expr,
    },
    /// Evaluate an expression without changing the environment.
    Evaluate(Expr),
}
