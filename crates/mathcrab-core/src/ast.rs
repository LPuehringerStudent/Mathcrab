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
    /// Total derivative `d/dx` or `dⁿ/dxⁿ` evaluated at the current value of
    /// `var`.
    ///
    /// Numerical derivatives use adaptive Richardson-extrapolated central
    /// finite differences for orders `1..=5` and propagate dimensions as
    /// `dim(body) / dim(var)^order`.
    Derivative {
        /// Differentiation variable; its current environment value is the
        /// evaluation point and supplies its physical dimension.
        var: String,
        /// Derivative order, accepted in `1..=5`.
        order: u8,
        /// Expression being differentiated.
        body: Box<Expr>,
    },
    /// Partial derivative `∂/∂x` or `∂ⁿ/∂xⁿ` holding every other bound
    /// variable constant at its current environment value.
    PartialDerivative {
        /// Differentiation variable; its current environment value is the
        /// evaluation point and supplies its physical dimension.
        var: String,
        /// Derivative order, accepted in `1..=5`.
        order: u8,
        /// Expression being differentiated.
        body: Box<Expr>,
    },
    /// Definite integral `∫_lower^upper body d(var)`.
    Integral {
        /// Integration variable. It is bound locally while evaluating
        /// `body`; a current environment binding supplies its dimension when
        /// present.
        var: String,
        /// Lower integration bound; may be finite or `-∞`/`+∞`.
        lower: Box<CalculusBound>,
        /// Upper integration bound; may be finite or `-∞`/`+∞`.
        upper: Box<CalculusBound>,
        /// Integrand expression.
        body: Box<Expr>,
        /// Quadrature algorithm used for the numerical evaluation.
        algorithm: IntegrationAlgorithm,
    },
    /// Summation `∑` over integer bounds or a range-valued domain.
    Summation {
        /// Index variable bound locally for each term.
        var: String,
        /// Iteration domain: inclusive integer bounds or a range expression.
        domain: IterationDomain,
        /// Term expression evaluated for every domain value.
        body: Box<Expr>,
    },
    /// Product `∏` over integer bounds or a range-valued domain.
    Product {
        /// Index variable bound locally for each factor.
        var: String,
        /// Iteration domain: inclusive integer bounds or a range expression.
        domain: IterationDomain,
        /// Factor expression evaluated for every domain value.
        body: Box<Expr>,
    },
    /// Numeric gradient vector `∇body` over the listed variables, each partial
    /// derivative evaluated at the variable's current environment value.
    Gradient {
        /// Variables differentiated in vector component order; must be
        /// non-empty, unique, valid identifiers with current scalar values.
        vars: Vec<String>,
        /// Scalar expression whose gradient is evaluated.
        body: Box<Expr>,
    },
    /// Numeric limit `lim_{var → target} body`.
    Limit {
        /// Variable approaching `target`.
        var: String,
        /// Target value, finite expression or signed infinity.
        target: Box<CalculusBound>,
        /// Side or two-sided sampling mode.
        direction: LimitDirection,
        /// Expression evaluated near the target.
        body: Box<Expr>,
    },
}

/// Finite or infinite endpoint for a definite integral or limit target.
#[derive(Debug, Clone, PartialEq)]
pub enum CalculusBound {
    /// Endpoint expression evaluated in the current environment.
    Finite(Expr),
    /// Negative infinity (`-∞`).
    NegInfinity,
    /// Positive infinity (`+∞`).
    PosInfinity,
}

impl CalculusBound {
    /// Build a finite endpoint from an expression.
    pub fn finite(expr: Expr) -> Self {
        Self::Finite(expr)
    }
}

/// Quadrature algorithm for [`Expr::Integral`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum IntegrationAlgorithm {
    /// Adaptive 7-point Gauss / 15-point Kronrod quadrature with deterministic
    /// subdivision caps and infinite-endpoint transformations.
    #[default]
    AdaptiveGaussKronrod,
    /// Romberg extrapolation of the composite midpoint rule with a bounded
    /// refinement depth and infinite-endpoint transformations.
    Romberg,
}

/// Side used by [`Expr::Limit`] sampling.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LimitDirection {
    /// Sample the variable approaching the target from below (`x → a⁻`).
    Left,
    /// Sample the variable approaching the target from above (`x → a⁺`).
    Right,
    /// Sample both sides and require them to agree.
    #[default]
    TwoSided,
}

/// Iteration domain for [`Expr::Summation`] and [`Expr::Product`].
#[derive(Debug, Clone, PartialEq)]
pub enum IterationDomain {
    /// Inclusive integer bounds `lower..=upper`; both expressions must
    /// evaluate to dimensionless real integers.
    Integer {
        /// Inclusive lower bound expression.
        lower: Box<Expr>,
        /// Inclusive upper bound expression.
        upper: Box<Expr>,
    },
    /// Iterate the elements of a range or vector expression, binding the
    /// iteration variable to each element in order.
    Range(Box<Expr>),
}

impl IterationDomain {
    /// Build inclusive integer bounds from lower and upper expressions.
    pub fn bounds(lower: Expr, upper: Expr) -> Self {
        Self::Integer {
            lower: Box::new(lower),
            upper: Box::new(upper),
        }
    }

    /// Build a range or vector iteration domain from an expression.
    pub fn range(expr: Expr) -> Self {
        Self::Range(Box::new(expr))
    }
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

    /// Build a derivative expression `d/dx` or `dⁿ/dxⁿ` evaluated at the
    /// current value of `var`.
    pub fn derivative(var: impl Into<String>, order: u8, body: Expr) -> Expr {
        Self::Derivative {
            var: var.into(),
            order,
            body: Box::new(body),
        }
    }

    /// Build a partial derivative expression `∂/∂x` evaluated at the current
    /// value of `var` with other bound variables held constant.
    pub fn partial_derivative(var: impl Into<String>, order: u8, body: Expr) -> Expr {
        Self::PartialDerivative {
            var: var.into(),
            order,
            body: Box::new(body),
        }
    }

    /// Build a definite integral expression.
    pub fn integral(
        var: impl Into<String>,
        lower: CalculusBound,
        upper: CalculusBound,
        body: Expr,
        algorithm: IntegrationAlgorithm,
    ) -> Expr {
        Self::Integral {
            var: var.into(),
            lower: Box::new(lower),
            upper: Box::new(upper),
            body: Box::new(body),
            algorithm,
        }
    }

    /// Build a summation expression over an iteration domain.
    pub fn summation(var: impl Into<String>, domain: IterationDomain, body: Expr) -> Expr {
        Self::Summation {
            var: var.into(),
            domain,
            body: Box::new(body),
        }
    }

    /// Build a product expression over an iteration domain.
    pub fn product(var: impl Into<String>, domain: IterationDomain, body: Expr) -> Expr {
        Self::Product {
            var: var.into(),
            domain,
            body: Box::new(body),
        }
    }

    /// Build a gradient expression over an ordered list of variables.
    pub fn gradient<I, S>(vars: I, body: Expr) -> Expr
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        Self::Gradient {
            vars: vars.into_iter().map(Into::into).collect(),
            body: Box::new(body),
        }
    }

    /// Build a limit expression.
    pub fn limit(
        var: impl Into<String>,
        target: CalculusBound,
        direction: LimitDirection,
        body: Expr,
    ) -> Expr {
        Self::Limit {
            var: var.into(),
            target: Box::new(target),
            direction,
            body: Box::new(body),
        }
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
/// alphanumeric characters, `_`, or `°`.
pub fn is_valid_identifier(name: &str) -> bool {
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !(first.is_alphabetic() || matches!(first, '_' | '°' | '℃' | '℉')) {
        return false;
    }
    chars.all(|ch| ch.is_alphanumeric() || matches!(ch, '_' | '°' | '℃' | '℉'))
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
