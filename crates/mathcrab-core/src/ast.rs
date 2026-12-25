//! Abstract syntax tree for math regions.

mod names;

use crate::label::NameLabel;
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

    /// Name and indices of an expression that may stand left of `:=` to define
    /// elements of an array: `v[i]`, `M[i, j]` or the column `j` of `M`.
    pub fn element_target(&self) -> Option<(&str, ElementIndices<'_>)> {
        match self {
            Expr::Index { target, indices } => match (&**target, indices.as_slice()) {
                (Expr::Ident(name), [index]) => Some((name, ElementIndices::One(index))),
                (Expr::Ident(name), [row, col]) => Some((name, ElementIndices::Two(row, col))),
                _ => None,
            },
            Expr::Call { name, args } if name == operator_names::MATRIX_COL => {
                match args.as_slice() {
                    [Expr::Ident(name), col] => Some((name, ElementIndices::Column(col))),
                    _ => None,
                }
            }
            _ => None,
        }
    }

    /// Entries of a destructuring definition target `[a; b]` or `[a, b]`.
    ///
    /// The entries are returned in row-major order. A bracketed comma list is
    /// represented as [`Expr::Vector`] and is treated as a single-column
    /// target of the same length, matching how the evaluator treats vectors
    /// as one-column arrays. Returns `None` for any other expression or for a
    /// matrix whose dimensions do not match its data.
    pub fn destructure_entries(&self) -> Option<&[Expr]> {
        match self {
            Expr::Matrix { rows, cols, data }
                if *rows > 0 && *cols > 0 && rows.checked_mul(*cols) == Some(data.len()) =>
            {
                Some(data)
            }
            Expr::Vector(items) if !items.is_empty() => Some(items),
            _ => None,
        }
    }

    /// Shape `(rows, cols)` of a destructuring definition target.
    ///
    /// A bracketed comma list is treated as a single-column vector target.
    pub fn destructure_shape(&self) -> Option<(usize, usize)> {
        match self {
            Expr::Matrix { rows, cols, data }
                if *rows > 0 && *cols > 0 && rows.checked_mul(*cols) == Some(data.len()) =>
            {
                Some((*rows, *cols))
            }
            Expr::Vector(items) if !items.is_empty() => Some((items.len(), 1)),
            _ => None,
        }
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
/// `y''` are names of their own. Only built-in functions such as `J0.sc` have a
/// dot in their name; see [`literal_subscript`]. A name may end with a
/// [label](crate::label::NameLabel).
pub fn is_valid_identifier(name: &str) -> bool {
    let name = crate::label::NameLabel::base(name);
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !(first.is_alphabetic() || matches!(first, '_' | '°' | '℃' | '℉' | '¤')) {
        return false;
    }
    let mut previous = first;
    chars.all(|ch| {
        let valid = ch.is_alphanumeric()
            || matches!(ch, '_' | '°' | '℃' | '℉' | '¤' | '\'' | '′')
            // Infinity is a name character only as a subscript (`R_∞`).
            || (ch == '∞' && previous == '_');
        previous = ch;
        valid
    }) || name.contains('.') && crate::stdlib::function_doc(name).is_some()
}

/// The two parts of a name that is drawn with a literal subscript: `F_max` and
/// `J0.sc` have the subscripts `max` and `sc`.
///
/// A doubled underscore (`__`) is an escaped literal underscore, so
/// `Experimental__Data` is not a subscript.
pub fn literal_subscript(name: &str) -> Option<(&str, &str)> {
    let bytes = name.as_bytes();
    let mut index = 0usize;
    while index < bytes.len() {
        if bytes[index] == b'_' {
            let start = index;
            while index < bytes.len() && bytes[index] == b'_' {
                index += 1;
            }
            if index - start == 1 {
                let base = &name[..start];
                let subscript = &name[index..];
                // A capital letter after an underscore is a literal underscore
                // in a word-like name (`Experimental_Data`), not a subscript.
                if !subscript.chars().next().is_some_and(char::is_uppercase)
                    && !base.is_empty()
                    && !subscript.is_empty()
                {
                    return Some((base, subscript));
                }
            }
        } else if bytes[index] == b'.' {
            let base = &name[..index];
            let subscript = &name[index + 1..];
            return (!base.is_empty() && !subscript.is_empty()).then_some((base, subscript));
        } else {
            index += 1;
        }
    }
    None
}

/// Visible text of a name that may contain escaped literal underscores.
pub fn literal_identifier_text(name: &str) -> std::borrow::Cow<'_, str> {
    if name.contains("__") {
        std::borrow::Cow::Owned(name.replace("__", "_"))
    } else {
        std::borrow::Cow::Borrowed(name)
    }
}

/// True for language keywords and operator spellings that cannot be used as
/// function names or parameter names.
///
/// The parser rejects these at parse time; the evaluator also validates
/// manually constructed AST nodes so malformed definitions never bind.
pub fn is_reserved_name(name: &str) -> bool {
    let name = crate::label::NameLabel::base(name);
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

/// Which elements of an array a definition gives values to.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ElementIndices<'a> {
    /// An element of a vector.
    One(&'a Expr),
    /// The row and the column of an element of a matrix.
    Two(&'a Expr, &'a Expr),
    /// All elements in a column of a matrix.
    Column(&'a Expr),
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
    /// Define elements of an array: `v[i] := expr`, `M[i, j] := expr`, or a
    /// column `matcol(M, j) := expr`, for each value of the range variables
    /// in the indices. Elements in between that have no value become 0.
    DefineElements {
        /// The elements: an [`Expr::Index`] of a name, or a
        /// [column](Expr::matrix_column) of one.
        target: Expr,
        /// Expression evaluated once for each element.
        expr: Expr,
    },
    /// Define several variables or array elements from one vector or matrix:
    /// `[a; b] := [1; 2]`, `[a, b] := [1, 2]`, `[x[i]; y[i]] := expr`.
    ///
    /// The right-hand side is evaluated completely before any target is
    /// written, so `[a; b] := [b; a]` swaps the values. When target indices
    /// mention range variables, the definition runs once for each combination
    /// of their values, like [`Statement::DefineElements`].
    DefineDestructure {
        /// Matrix or vector of target variables and indexed elements.
        target: Expr,
        /// Expression evaluated once before each target assignment.
        expr: Expr,
    },
    /// Define several variables or array elements globally with `≡`:
    /// `[a; b] ≡ [1; 2]`.
    GlobalDefineDestructure {
        /// Matrix or vector of target variables and indexed elements.
        target: Expr,
        /// Expression evaluated once before each target assignment.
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
    /// A statement followed by a symbolic evaluation: `a := expr → keywords`,
    /// `f(x) := expr → keywords`, `a ≡ expr → keywords`, or any of these and
    /// `expr → keywords` chained with a numeric evaluation (`… =`).
    ///
    /// A plain `expr → keywords` is [`Statement::SymbolicEval`]. Build values
    /// with [`Statement::with_symbolic`], which keeps the two forms apart.
    SymbolicChain {
        /// Definition or evaluation whose expression stands left of the arrow.
        base: Box<Statement>,
        /// The arrow with its keyword stack.
        symbolic: SymbolicSpec,
        /// Numeric evaluation of the symbolic result, if chained.
        numeric: Option<NumericEval>,
    },
    /// A definition that also shows its value: `a := expr = [unit]` or
    /// `a ≡ expr = [unit]`. Build it with [`Statement::with_shown_value`].
    ShownDefinition {
        /// The definition.
        base: Box<Statement>,
        /// The numeric evaluation behind it.
        numeric: NumericEval,
    },
    /// Evaluate an expression without changing the environment.
    Evaluate(Expr),
}

/// The arrow of a symbolic evaluation: its keyword stack and display flags.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct SymbolicSpec {
    /// Keyword commands in source order (the Mathcad keyword stack).
    pub keywords: Vec<SymbolicKeyword>,
    /// Hide the expression left of the arrow (`hide_lhs`).
    pub hide_lhs: bool,
    /// Hide the keyword stack (`hide_keywords`).
    pub hide_keywords: bool,
}

/// A numeric evaluation `= [unit]` chained behind a symbolic one.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct NumericEval {
    /// Unit the value is displayed in, if one was entered.
    pub unit: Option<Expr>,
}

impl NumericEval {
    /// The unit as text, such as `km` or `kN·m/s^2`; `None` without a unit or
    /// for an expression that is no product of units.
    pub fn unit_text(&self) -> Option<String> {
        unit_text(self.unit.as_ref()?)
    }
}

/// Text of a unit expression such as `km` or `kN·m/s^2`. `None` for an
/// expression other than products, quotients and whole powers of names.
pub fn unit_text(unit: &Expr) -> Option<String> {
    let grouped = |expr: &Expr| {
        let text = unit_text(expr)?;
        let is_simple = matches!(expr, Expr::Ident(_));
        Some(if is_simple { text } else { format!("({text})") })
    };
    let is_product = |expr: &Expr| matches!(expr, Expr::Binary { op: BinOp::Mul, .. });
    let is_power = |expr: &Expr| matches!(expr, Expr::Binary { op: BinOp::Pow, .. });
    let factor = |expr: &Expr| {
        if is_power(expr) {
            unit_text(expr)
        } else {
            grouped(expr)
        }
    };
    match unit {
        Expr::Ident(name) => Some(NameLabel::base(name).to_string()),
        Expr::Call { name, args }
            if name == operator_names::PERCENT
                && args.len() == 1
                && matches!(args[0], Expr::Number(value) if value == 1.0) =>
        {
            Some("%".to_string())
        }
        Expr::Binary { op, lhs, rhs } => match op {
            BinOp::Mul => {
                let lhs = if is_product(lhs) {
                    unit_text(lhs)?
                } else {
                    factor(lhs)?
                };
                Some(format!("{lhs}·{}", factor(rhs)?))
            }
            BinOp::Div => {
                let one = matches!(&**lhs, Expr::Number(one) if *one == 1.0);
                let lhs = if one {
                    "1".to_string()
                } else if is_product(lhs) {
                    unit_text(lhs)?
                } else {
                    factor(lhs)?
                };
                Some(format!("{lhs}/{}", factor(rhs)?))
            }
            BinOp::Pow => {
                let exponent = whole_number(rhs)?;
                Some(format!("{}^{exponent}", grouped(lhs)?))
            }
            _ => None,
        },
        _ => None,
    }
}

fn whole_number(expr: &Expr) -> Option<i64> {
    match expr {
        Expr::Number(value) => {
            (value.fract() == 0.0 && value.abs() < 1000.0).then_some(*value as i64)
        }
        Expr::Neg(expr) => whole_number(expr).map(|value| -value),
        _ => None,
    }
}

/// Borrowed parts of a symbolic evaluation, whichever statement holds it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SymbolicParts<'a> {
    /// Expression left of the arrow.
    pub expr: &'a Expr,
    /// Keyword commands in source order.
    pub keywords: &'a [SymbolicKeyword],
    /// Whether the expression left of the arrow is hidden.
    pub hide_lhs: bool,
    /// Whether the keyword stack is hidden.
    pub hide_keywords: bool,
}

/// Variable or array base name named by one entry of a destructuring target.
fn destructure_entry_name(entry: &Expr) -> Option<&str> {
    match entry {
        Expr::Ident(name) => Some(name),
        Expr::Index { target, .. } => match target.as_ref() {
            Expr::Ident(name) => Some(name),
            _ => None,
        },
        _ => None,
    }
}

impl Statement {
    /// Append a symbolic evaluation, and optionally a numeric one, to a
    /// definition or evaluation. An arrow already present is replaced.
    pub fn with_symbolic(self, symbolic: SymbolicSpec, numeric: Option<NumericEval>) -> Self {
        match (self, numeric) {
            (Statement::SymbolicChain { base, .. }, numeric) => {
                base.with_symbolic(symbolic, numeric)
            }
            (
                Statement::ShownDefinition {
                    base,
                    numeric: shown,
                },
                numeric,
            ) => base.with_symbolic(symbolic, numeric.or(Some(shown))),
            (Statement::Evaluate(expr) | Statement::SymbolicEval { expr, .. }, None) => {
                Statement::SymbolicEval {
                    expr,
                    keywords: symbolic.keywords,
                    hide_lhs: symbolic.hide_lhs,
                    hide_keywords: symbolic.hide_keywords,
                }
            }
            (Statement::SymbolicEval { expr, .. }, numeric) => Statement::SymbolicChain {
                base: Box::new(Statement::Evaluate(expr)),
                symbolic,
                numeric,
            },
            (base, numeric) => Statement::SymbolicChain {
                base: Box::new(base),
                symbolic,
                numeric,
            },
        }
    }

    /// Show the value of a definition of a variable behind it. Other
    /// statements stay as they are.
    pub fn with_shown_value(self, numeric: NumericEval) -> Self {
        match self {
            Statement::Define { .. }
            | Statement::GlobalDefine { .. }
            | Statement::DefineElements { .. }
            | Statement::DefineDestructure { .. }
            | Statement::GlobalDefineDestructure { .. } => Statement::ShownDefinition {
                base: Box::new(self),
                numeric,
            },
            Statement::ShownDefinition { base, .. } => Statement::ShownDefinition { base, numeric },
            other => other,
        }
    }

    /// The statement without the evaluations chained behind it.
    pub fn base(&self) -> &Statement {
        match self {
            Statement::ShownDefinition { base, .. } => base,
            Statement::SymbolicChain { base, .. } => base.base(),
            other => other,
        }
    }

    /// Expression that is defined or evaluated.
    pub fn expr(&self) -> &Expr {
        match self {
            Statement::Define { expr, .. }
            | Statement::GlobalDefine { expr, .. }
            | Statement::DefineElements { expr, .. }
            | Statement::DefineDestructure { expr, .. }
            | Statement::GlobalDefineDestructure { expr, .. }
            | Statement::DefineFunction { body: expr, .. }
            | Statement::SymbolicEval { expr, .. }
            | Statement::Evaluate(expr) => expr,
            Statement::SymbolicChain { base, .. } | Statement::ShownDefinition { base, .. } => {
                base.expr()
            }
        }
    }

    /// Copy of the [base](Self::base) statement with another expression.
    pub fn base_with_expr(&self, expr: Expr) -> Statement {
        match self.base() {
            Statement::Define { name, .. } => Statement::Define {
                name: name.clone(),
                expr,
            },
            Statement::GlobalDefine { name, .. } => Statement::GlobalDefine {
                name: name.clone(),
                expr,
            },
            Statement::DefineElements { target, .. } => Statement::DefineElements {
                target: target.clone(),
                expr,
            },
            Statement::DefineDestructure { target, .. } => Statement::DefineDestructure {
                target: target.clone(),
                expr,
            },
            Statement::GlobalDefineDestructure { target, .. } => {
                Statement::GlobalDefineDestructure {
                    target: target.clone(),
                    expr,
                }
            }
            Statement::DefineFunction { name, params, .. } => Statement::DefineFunction {
                name: name.clone(),
                params: params.clone(),
                body: expr,
            },
            _ => Statement::Evaluate(expr),
        }
    }

    /// Name bound by a definition.
    ///
    /// A destructuring definition binds several names; this returns the first
    /// one. Use [`defined_names`](Self::defined_names) to get all of them.
    pub fn defined_name(&self) -> Option<&str> {
        match self.base() {
            Statement::Define { name, .. }
            | Statement::GlobalDefine { name, .. }
            | Statement::DefineFunction { name, .. } => Some(name),
            Statement::DefineElements { target, .. } => Some(target.element_target()?.0),
            Statement::DefineDestructure { target, .. }
            | Statement::GlobalDefineDestructure { target, .. } => target
                .destructure_entries()?
                .iter()
                .find_map(destructure_entry_name),
            _ => None,
        }
    }

    /// Every name bound by a definition, in source order.
    ///
    /// Single-name definitions return one name. A destructuring definition
    /// returns each variable or indexed array base named in its target matrix.
    pub fn defined_names(&self) -> Vec<&str> {
        match self.base() {
            Statement::Define { name, .. }
            | Statement::GlobalDefine { name, .. }
            | Statement::DefineFunction { name, .. } => vec![name],
            Statement::DefineElements { target, .. } => target
                .element_target()
                .map(|(name, _)| vec![name])
                .unwrap_or_default(),
            Statement::DefineDestructure { target, .. }
            | Statement::GlobalDefineDestructure { target, .. } => target
                .destructure_entries()
                .map(|entries| entries.iter().filter_map(destructure_entry_name).collect())
                .unwrap_or_default(),
            _ => Vec::new(),
        }
    }

    /// Names that `clear(x, y)` takes the definitions from.
    pub fn cleared_names(&self) -> Vec<&str> {
        self.names_given_to(&["clear"])
    }

    /// Names that `clear.sym(x, y)` makes unknown to symbolic evaluation only.
    pub fn symbolically_cleared_names(&self) -> Vec<&str> {
        self.names_given_to(&["clear.sym", "clear_sym"])
    }

    /// Arguments of a call that stands alone, if all of them are names.
    fn names_given_to(&self, functions: &[&str]) -> Vec<&str> {
        let Statement::Evaluate(Expr::Call { name, args }) = self else {
            return Vec::new();
        };
        if !functions.contains(&NameLabel::base(name)) {
            return Vec::new();
        }
        let names = args.iter().map(|arg| match arg {
            Expr::Ident(name) => Some(name.as_str()),
            _ => None,
        });
        names.collect::<Option<_>>().unwrap_or_default()
    }

    /// The symbolic evaluation of this statement, if it has one.
    pub fn symbolic(&self) -> Option<SymbolicParts<'_>> {
        match self {
            Statement::SymbolicEval {
                expr,
                keywords,
                hide_lhs,
                hide_keywords,
            } => Some(SymbolicParts {
                expr,
                keywords,
                hide_lhs: *hide_lhs,
                hide_keywords: *hide_keywords,
            }),
            Statement::SymbolicChain { base, symbolic, .. } => Some(SymbolicParts {
                expr: base.expr(),
                keywords: &symbolic.keywords,
                hide_lhs: symbolic.hide_lhs,
                hide_keywords: symbolic.hide_keywords,
            }),
            _ => None,
        }
    }

    /// The numeric evaluation chained behind a definition or a symbolic
    /// evaluation, if any.
    pub fn chained_numeric(&self) -> Option<&NumericEval> {
        match self {
            Statement::SymbolicChain { numeric, .. } => numeric.as_ref(),
            Statement::ShownDefinition { numeric, .. } => Some(numeric),
            _ => None,
        }
    }

    /// Whether evaluations are chained behind another statement, as in
    /// `a := expr → expand` or `a := expr =`.
    pub fn is_chain(&self) -> bool {
        matches!(
            self,
            Statement::SymbolicChain { .. } | Statement::ShownDefinition { .. }
        )
    }

    /// Whether the statement displays a numeric value (`expr =`).
    pub fn shows_value(&self) -> bool {
        (matches!(self, Statement::Evaluate(_))
            && self.cleared_names().is_empty()
            && self.symbolically_cleared_names().is_empty())
            || self.chained_numeric().is_some()
    }
}

/// Names that a name carrying the [prime operator](PRIME_OPERATOR) may be a
/// derivative of, with the derivative order: `f′′` yields `("f′", 1)` and
/// `("f", 2)`.
///
/// Such a name, unless it is itself defined, denotes the derivative of the
/// first of these that is a function. A typed apostrophe is a character like
/// any other: `f'` yields nothing.
pub fn prime_derivative_bases(name: &str) -> impl Iterator<Item = (&str, u32)> {
    let mut rest = name;
    let mut order = 0;
    std::iter::from_fn(move || {
        rest = rest.strip_suffix(PRIME_OPERATOR)?;
        order += 1;
        (!rest.is_empty()).then_some((rest, order))
    })
}

/// Mark written by the prime operator (`Ctrl+'`), `f′(x)`.
///
/// It differs from the apostrophe of a typed name: `f'` is only a name, which
/// has no meaning until the worksheet defines it.
pub const PRIME_OPERATOR: char = '′';
