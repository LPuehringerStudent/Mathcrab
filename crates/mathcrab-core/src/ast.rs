//! Abstract syntax tree for math regions.

use crate::program::ProgramStep;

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
    /// Numeric total derivative `d/dx body` or `dⁿ/dxⁿ body` evaluated at the
    /// current binding of `var` (order `0..=5`, default `1`).
    Derivative {
        /// Variable of differentiation.
        var: String,
        /// Optional derivative order expression (integer in `0..=5`; `None` means `1`).
        order: Option<Box<Expr>>,
        /// Differentiated expression.
        body: Box<Expr>,
    },
    /// Numeric partial derivative `∂/∂x body` or `∂ⁿ/∂xⁿ body` holding all other
    /// bound variables constant at their current environment values.
    PartialDerivative {
        /// Variable of partial differentiation.
        var: String,
        /// Optional derivative order expression (integer in `0..=5`; `None` means `1`).
        order: Option<Box<Expr>>,
        /// Differentiated expression.
        body: Box<Expr>,
    },
    /// Definite numerical integral `∫_{lower}^{upper} body d(var)`.
    Integral {
        /// Bound integration variable.
        var: String,
        /// Lower limit of integration.
        lower: Box<Expr>,
        /// Upper limit of integration.
        upper: Box<Expr>,
        /// Integrand expression.
        body: Box<Expr>,
        /// Numerical quadrature algorithm selector.
        algorithm: IntegralAlgorithm,
    },
    /// Finite summation `∑_{var=lower}^{upper} body` or range summation `∑_{var ∈ range} body`.
    Summation {
        /// Bound summation index variable.
        var: String,
        /// Integer bounds or range-variable iteration source.
        bounds: IterationBounds,
        /// Summand expression.
        body: Box<Expr>,
    },
    /// Finite product `∏_{var=lower}^{upper} body` or range product `∏_{var ∈ range} body`.
    Product {
        /// Bound product index variable.
        var: String,
        /// Integer bounds or range-variable iteration source.
        bounds: IterationBounds,
        /// Factor expression.
        body: Box<Expr>,
    },
    /// Numeric gradient vector `∇ body` with first-order partial derivatives over `vars`
    /// evaluated at their current environment bindings.
    Gradient {
        /// Variables to differentiate with respect to, in output-vector order.
        vars: Vec<String>,
        /// Scalar expression whose gradient is computed.
        body: Box<Expr>,
    },
    /// Numeric limit estimate `lim_{var → target} body` (two-sided, left, or right).
    Limit {
        /// Bound limit variable.
        var: String,
        /// Limit target point (finite real value or `±∞`).
        target: Box<Expr>,
        /// Approach direction.
        direction: LimitDirection,
        /// Expression whose limit is estimated.
        body: Box<Expr>,
    },
    /// Mathcad program block (`|`): sequential steps executed in a local
    /// lexical scope, returning the last evaluated value or explicit `return`.
    Program(Vec<ProgramStep>),
}

/// Numerical quadrature algorithm selector (mirrors Mathcad Prime 12 `integral@algorithm`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum IntegralAlgorithm {
    /// Automatic selection: infinite-endpoint transformation when either bound is
    /// infinite (`±∞` / `|bound| >= 1e307`), otherwise adaptive Gauss-Kronrod `G10/K21`.
    #[default]
    Auto,
    /// Adaptive 21-point Gauss-Kronrod (`G10/K21`) quadrature.
    Adaptive,
    /// Romberg Richardson-extrapolated trapezoidal quadrature (with open-midpoint
    /// fallback when an endpoint fails to evaluate).
    Romberg,
    /// Infinite-endpoint variable transformation (QUADPACK `QAGI`) with adaptive `G10/K21`.
    Infinite,
}

/// Approach direction for numeric limit evaluation (mirrors Mathcad Prime 12 `limit@direction`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LimitDirection {
    /// Two-sided limit (`x → a`): requires left and right limits to exist and agree.
    #[default]
    TwoSided,
    /// Left-hand limit (`x → a⁻`).
    Left,
    /// Right-hand limit (`x → a⁺`).
    Right,
}

/// Iteration specification for [`Expr::Summation`] (`∑`) and [`Expr::Product`] (`∏`).
#[derive(Debug, Clone, PartialEq)]
pub enum IterationBounds {
    /// Explicit inclusive integer bounds `var = lower .. upper` with step `1`.
    Bounds {
        /// Lower integer bound expression.
        lower: Box<Expr>,
        /// Upper integer bound expression.
        upper: Box<Expr>,
    },
    /// Range-variable or vector iteration over an evaluated expression.
    Range(Box<Expr>),
}

/// Canonical evaluator call names for Mathcad operators without dedicated
/// [`Expr`] variants.
///
/// Extended operators are represented as [`Expr::Call`] nodes so the public
/// AST stays source-compatible with parser, renderer, and document crates.
/// The evaluator accepts these names (and common aliases) through its builtin
/// dispatch.
pub mod operator_names {
    /// Factorial `n!` (alias for the `factorial` builtin).
    pub const FACTORIAL: &str = "factorial";
    /// Percent `x%` (alias for the `percent` builtin).
    pub const PERCENT: &str = "percent";
    /// Complex conjugate `x̄` (alias for the `conjugate` builtin).
    pub const CONJUGATE: &str = "conjugate";
    /// Matrix transpose `Mᵀ` (alias for the `transpose` builtin).
    pub const TRANSPOSE: &str = "transpose";
    /// Matrix determinant `|M|` (alias for the `det` builtin).
    pub const DETERMINANT: &str = "det";
    /// Vector sum `∑v` (alias for the `vector_sum` builtin).
    pub const VECTOR_SUM: &str = "vector_sum";
    /// Element-wise vectorization operator `→`.
    pub const VECTORIZE: &str = "vectorize";
    /// Polar composition `r ∠ θ` (alias for the `polar` builtin).
    pub const POLAR: &str = "polar";
    /// Cross product `u × v` (alias for the `cross` builtin).
    pub const CROSS: &str = "cross";
    /// Matrix inverse `M⁻¹` (alias for the `inverse` builtin).
    pub const INVERSE: &str = "inverse";
    /// Matrix row selector `M^<r>` (alias for the `matrow` builtin).
    pub const MATRIX_ROW: &str = "matrow";
    /// Matrix column selector `M^<c>` (alias for the `matcol` builtin).
    pub const MATRIX_COL: &str = "matcol";
    /// Logical exclusive-or `⊕` (alias for the `xor` builtin).
    pub const XOR: &str = "xor";
    /// Set membership `∈` (alias for the `element_of` builtin).
    pub const ELEMENT_OF: &str = "element_of";
}

impl Expr {
    /// Build a call expression for a builtin or operator name.
    pub fn operator_call(name: impl Into<String>, args: Vec<Expr>) -> Expr {
        Expr::Call {
            name: name.into(),
            args,
        }
    }

    /// Build a factorial expression `n!`.
    pub fn factorial(operand: Expr) -> Expr {
        Self::operator_call(operator_names::FACTORIAL, vec![operand])
    }

    /// Build a percent expression `x%`.
    pub fn percent(operand: Expr) -> Expr {
        Self::operator_call(operator_names::PERCENT, vec![operand])
    }

    /// Build a complex conjugate expression `x̄`.
    pub fn conjugate(operand: Expr) -> Expr {
        Self::operator_call(operator_names::CONJUGATE, vec![operand])
    }

    /// Build a matrix transpose expression `Mᵀ`.
    pub fn matrix_transpose(operand: Expr) -> Expr {
        Self::operator_call(operator_names::TRANSPOSE, vec![operand])
    }

    /// Build a determinant expression `|M|`.
    pub fn determinant(operand: Expr) -> Expr {
        Self::operator_call(operator_names::DETERMINANT, vec![operand])
    }

    /// Build a vector-sum expression `∑v`.
    pub fn vector_sum(operand: Expr) -> Expr {
        Self::operator_call(operator_names::VECTOR_SUM, vec![operand])
    }

    /// Build a vectorization expression applying `expr` element-wise.
    pub fn vectorize(expr: Expr) -> Expr {
        Self::operator_call(operator_names::VECTORIZE, vec![expr])
    }

    /// Build a polar composition expression `radius ∠ angle`.
    pub fn polar(radius: Expr, angle: Expr) -> Expr {
        Self::operator_call(operator_names::POLAR, vec![radius, angle])
    }

    /// Build a cross-product expression `lhs × rhs`.
    pub fn cross(lhs: Expr, rhs: Expr) -> Expr {
        Self::operator_call(operator_names::CROSS, vec![lhs, rhs])
    }

    /// Build a matrix inverse expression `M⁻¹`.
    pub fn matrix_inverse(operand: Expr) -> Expr {
        Self::operator_call(operator_names::INVERSE, vec![operand])
    }

    /// Build a matrix row selector expression `M^<row>`.
    pub fn matrix_row(matrix: Expr, row: Expr) -> Expr {
        Self::operator_call(operator_names::MATRIX_ROW, vec![matrix, row])
    }

    /// Build a matrix column selector expression `M^<col>`.
    pub fn matrix_column(matrix: Expr, col: Expr) -> Expr {
        Self::operator_call(operator_names::MATRIX_COL, vec![matrix, col])
    }

    /// Build a logical xor expression `lhs ⊕ rhs`.
    pub fn xor(lhs: Expr, rhs: Expr) -> Expr {
        Self::operator_call(operator_names::XOR, vec![lhs, rhs])
    }

    /// Build a set-membership expression `element ∈ set`.
    pub fn element_of(element: Expr, set: Expr) -> Expr {
        Self::operator_call(operator_names::ELEMENT_OF, vec![element, set])
    }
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
/// alphanumeric characters, `_`, `°`, or a prime mark (`'` or `′`), so `f'` and
/// `y''` are names of their own.
pub fn is_valid_identifier(name: &str) -> bool {
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !(first.is_alphabetic() || matches!(first, '_' | '°' | '℃' | '℉')) {
        return false;
    }
    chars.all(|ch| ch.is_alphanumeric() || matches!(ch, '_' | '°' | '℃' | '℉' | '\'' | '′'))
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

/// One keyword command in a symbolic evaluation keyword stack (`expr → ...`).
///
/// Mathcad symbolic evaluation carries one or more commands stacked over the
/// right arrow. Each command names a symbolic keyword (`simplify`, `expand`,
/// `factor`, `collect`, `coeffs`, `substitute`, `parfrac`, `combine`, `float`,
/// `explicit`, `assume`, ...) and optional argument or modifier expressions in
/// source order.
#[derive(Debug, Clone, PartialEq)]
pub struct SymbolicKeyword {
    /// Keyword name, for example `expand` or `factor`.
    pub name: String,
    /// Optional keyword arguments or modifiers in source order.
    pub arguments: Vec<Expr>,
}

/// A single math region: a variable definition (`x := ...`), a function
/// definition (`f(x, y) := ...`), a global definition (`x ≡ ...`), a symbolic
/// evaluation (`expr → keyword ...`), or an evaluation (`x =`).
#[derive(Debug, Clone, PartialEq)]
pub enum Statement {
    /// Bind a name to an expression's value.
    Define {
        /// Name being defined.
        name: String,
        /// Expression to evaluate eagerly.
        expr: Expr,
    },
    /// Bind a name globally with `≡`.
    GlobalDefine {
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
    /// Symbolic evaluation statement `expr → keyword [args] [, modifier ...]`.
    SymbolicEval {
        /// Expression being transformed symbolically.
        expr: Expr,
        /// Keyword commands in source order (the Mathcad keyword stack).
        keywords: Vec<SymbolicKeyword>,
        /// Hide the left-hand expression (`hide_lhs` / `hide-lhs`).
        hide_lhs: bool,
        /// Hide the keyword stack (`hide_keywords` / `hide-keywords`).
        hide_keywords: bool,
    },
    /// Evaluate an expression without changing the environment.
    Evaluate(Expr),
}
