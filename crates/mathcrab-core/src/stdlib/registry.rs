//! Machine-readable metadata for every built-in function known to the evaluator.

/// Documentation record for one built-in function.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FunctionDoc {
    /// Primary callable name (aliases are listed as their own records).
    pub name: &'static str,
    /// Coarse grouping used by function browsers.
    pub category: &'static str,
    /// Call signature with required and optional arguments.
    pub signature: &'static str,
    /// One-line description of the result.
    pub summary: &'static str,
}

macro_rules! doc {
    ($name:literal, $category:literal, $signature:literal, $summary:literal $(,)?) => {
        FunctionDoc {
            name: $name,
            category: $category,
            signature: $signature,
            summary: $summary,
        }
    };
}

/// Complete registry of Mathcrab built-in functions.
pub const FUNCTION_DOCS: &[FunctionDoc] = &[
    // Trigonometric and complex helpers.
    doc!(
        "sin",
        "Trigonometric",
        "sin(z)",
        "Sine of a real or complex angle in radians."
    ),
    doc!(
        "cos",
        "Trigonometric",
        "cos(z)",
        "Cosine of a real or complex angle in radians."
    ),
    doc!(
        "tan",
        "Trigonometric",
        "tan(z)",
        "Tangent of a real or complex angle in radians."
    ),
    doc!(
        "cot",
        "Trigonometric",
        "cot(z)",
        "Cotangent, cos(z)/sin(z)."
    ),
    doc!("sec", "Trigonometric", "sec(z)", "Secant, 1/cos(z)."),
    doc!("csc", "Trigonometric", "csc(z)", "Cosecant, 1/sin(z)."),
    doc!(
        "asin",
        "Trigonometric",
        "asin(z)",
        "Principal arcsine, lifting real values outside [-1, 1] to complex."
    ),
    doc!(
        "acos",
        "Trigonometric",
        "acos(z)",
        "Principal arccosine, lifting real values outside [-1, 1] to complex."
    ),
    doc!("atan", "Trigonometric", "atan(z)", "Principal arctangent."),
    doc!(
        "acot",
        "Trigonometric",
        "acot(z)",
        "Inverse cotangent, pi/2 - atan(z)."
    ),
    doc!(
        "asec",
        "Trigonometric",
        "asec(z)",
        "Inverse secant, acos(1/z)."
    ),
    doc!(
        "acsc",
        "Trigonometric",
        "acsc(z)",
        "Inverse cosecant, asin(1/z)."
    ),
    doc!(
        "atan2",
        "Trigonometric",
        "atan2(x, y)",
        "Angle in radians of the point (x, y), equal to arg(x + y*i)."
    ),
    doc!(
        "angle",
        "Trigonometric",
        "angle(x, y)",
        "Polar angle from the positive x-axis to (x, y), in [0, 2*pi)."
    ),
    doc!(
        "sinc",
        "Trigonometric",
        "sinc(z)",
        "Unnormalised sinc, sin(z)/z with value 1 at zero."
    ),
    doc!("sinh", "Hyperbolic", "sinh(z)", "Hyperbolic sine."),
    doc!("cosh", "Hyperbolic", "cosh(z)", "Hyperbolic cosine."),
    doc!("tanh", "Hyperbolic", "tanh(z)", "Hyperbolic tangent."),
    doc!("coth", "Hyperbolic", "coth(z)", "Hyperbolic cotangent."),
    doc!("sech", "Hyperbolic", "sech(z)", "Hyperbolic secant."),
    doc!("csch", "Hyperbolic", "csch(z)", "Hyperbolic cosecant."),
    doc!(
        "asinh",
        "Hyperbolic",
        "asinh(z)",
        "Inverse hyperbolic sine."
    ),
    doc!(
        "acosh",
        "Hyperbolic",
        "acosh(z)",
        "Principal inverse hyperbolic cosine."
    ),
    doc!(
        "atanh",
        "Hyperbolic",
        "atanh(z)",
        "Principal inverse hyperbolic tangent."
    ),
    doc!(
        "acoth",
        "Hyperbolic",
        "acoth(z)",
        "Inverse hyperbolic cotangent."
    ),
    doc!(
        "asech",
        "Hyperbolic",
        "asech(z)",
        "Inverse hyperbolic secant, acosh(1/z)."
    ),
    doc!(
        "acsch",
        "Hyperbolic",
        "acsch(z)",
        "Inverse hyperbolic cosecant, asinh(1/z)."
    ),
    doc!(
        "arg",
        "Complex",
        "arg(z)",
        "Principal argument in radians, in (-pi, pi]."
    ),
    doc!(
        "Re",
        "Complex",
        "Re(z)",
        "Real part of a number or quantity."
    ),
    doc!(
        "Im",
        "Complex",
        "Im(z)",
        "Imaginary part of a number or quantity."
    ),
    doc!("conj", "Complex", "conj(z)", "Complex conjugate."),
    doc!(
        "polar",
        "Complex",
        "polar(r, theta)",
        "Complex value r*exp(i*theta) from magnitude and angle in radians."
    ),
    doc!(
        "csgn",
        "Complex",
        "csgn(z)",
        "Complex sign: 1, -1, or 0 according to the principal half-plane."
    ),
    // Exponential, logarithmic, rounding, and sign functions.
    doc!("exp", "Logarithmic", "exp(z)", "Natural exponential."),
    doc!("ln", "Logarithmic", "ln(z)", "Principal natural logarithm."),
    doc!(
        "log",
        "Logarithmic",
        "log(z, [base])",
        "Base-10 logarithm, or logarithm with an optional real base."
    ),
    doc!("log10", "Logarithmic", "log10(z)", "Base-10 logarithm."),
    doc!("log2", "Logarithmic", "log2(z)", "Base-2 logarithm."),
    doc!(
        "sqrt",
        "Power",
        "sqrt(z)",
        "Principal square root; quantities halve their dimension exponents."
    ),
    doc!("cbrt", "Power", "cbrt(z)", "Cube root."),
    doc!(
        "abs",
        "Complex",
        "abs(z)",
        "Magnitude of a scalar, or vector/matrix norm."
    ),
    doc!(
        "ceil",
        "Rounding",
        "ceil(z)",
        "Smallest integer greater than or equal to z."
    ),
    doc!(
        "floor",
        "Rounding",
        "floor(z)",
        "Greatest integer less than or equal to z."
    ),
    doc!("trunc", "Rounding", "trunc(z)", "Integer part of z."),
    doc!(
        "round",
        "Rounding",
        "round(z, [n])",
        "Round z to n decimal places (default n = 0)."
    ),
    doc!(
        "Ceil",
        "Rounding",
        "Ceil(z, y)",
        "Smallest multiple of y greater than or equal to z, preserving units."
    ),
    doc!(
        "Floor",
        "Rounding",
        "Floor(z, y)",
        "Greatest multiple of y less than or equal to z, preserving units."
    ),
    doc!(
        "Trunc",
        "Rounding",
        "Trunc(z, y)",
        "Truncated multiple of y, preserving units."
    ),
    doc!(
        "Round",
        "Rounding",
        "Round(z, y)",
        "Nearest multiple of y, preserving units."
    ),
    doc!(
        "sign",
        "Sign",
        "sign(z)",
        "Sign of a real scalar: -1, 0, or 1."
    ),
    doc!(
        "signum",
        "Sign",
        "signum(z, [zero])",
        "Unit direction of z, or optional fallback for zero."
    ),
    doc!(
        "Heaviside",
        "Piecewise",
        "Heaviside(x)",
        "Heaviside step: 0 below 0, 0.5 at 0, and 1 above 0."
    ),
    doc!(
        "Φ",
        "Piecewise",
        "Φ(x)",
        "Heaviside step function, alias of Heaviside."
    ),
    doc!(
        "δ",
        "Piecewise",
        "δ(m, n)",
        "Kronecker delta: 1 when integer m equals n, otherwise 0."
    ),
    doc!(
        "delta",
        "Piecewise",
        "delta(m, n)",
        "Kronecker delta, alias of δ."
    ),
    doc!(
        "if",
        "Logical",
        "if(cond, t, f)",
        "Lazy conditional returning branch t or f."
    ),
    doc!(
        "IsNaN",
        "Type",
        "IsNaN(x)",
        "True when x is a numeric NaN; finite Mathcrab scalars return false."
    ),
    doc!(
        "IsScalar",
        "Type",
        "IsScalar(x)",
        "True when x is a dimensionless or dimensioned scalar."
    ),
    doc!(
        "IsArray",
        "Type",
        "IsArray(x)",
        "True when x is a vector or matrix."
    ),
    doc!(
        "IsString",
        "Type",
        "IsString(x)",
        "True when x is a string."
    ),
    doc!(
        "IsFunction",
        "Type",
        "IsFunction(x)",
        "True when x is a callable function value."
    ),
    doc!(
        "min",
        "Vector",
        "min(a, b, ...)",
        "Minimum of scalars, vectors, and matrices."
    ),
    doc!(
        "max",
        "Vector",
        "max(a, b, ...)",
        "Maximum of scalars, vectors, and matrices."
    ),
    // Special functions.
    doc!(
        "erf",
        "Special",
        "erf(z)",
        "Error function for real or complex arguments."
    ),
    doc!(
        "erfc",
        "Special",
        "erfc(z)",
        "Complementary error function 1 - erf(z)."
    ),
    doc!(
        "Gamma",
        "Special",
        "Gamma(z) or Gamma(a, x)",
        "Euler gamma function, or upper incomplete gamma Gamma(a, x)."
    ),
    doc!(
        "Γ",
        "Special",
        "Γ(z) or Γ(a, x)",
        "Euler gamma function, alias of Gamma."
    ),
    doc!(
        "lnGamma",
        "Special",
        "lnGamma(z)",
        "Natural logarithm of the gamma function."
    ),
    doc!(
        "lnΓ",
        "Special",
        "lnΓ(z)",
        "Natural logarithm of the gamma function, alias of lnGamma."
    ),
    doc!(
        "Psi",
        "Special",
        "Psi(z)",
        "Digamma function, derivative of lnGamma."
    ),
    doc!(
        "igamma",
        "Special",
        "igamma(a, x)",
        "Upper incomplete gamma Gamma(a, x)."
    ),
    doc!(
        "ibeta",
        "Special",
        "ibeta(p, a, b)",
        "Regularized incomplete beta I_p(a, b)."
    ),
    // Bessel, Airy, and orthogonal polynomials.
    doc!(
        "J0",
        "Bessel",
        "J0(x)",
        "Bessel function of the first kind, order 0."
    ),
    doc!(
        "J1",
        "Bessel",
        "J1(x)",
        "Bessel function of the first kind, order 1."
    ),
    doc!(
        "Jn",
        "Bessel",
        "Jn(n, x)",
        "Bessel function of the first kind, integer order n."
    ),
    doc!(
        "Y0",
        "Bessel",
        "Y0(x)",
        "Bessel function of the second kind, order 0, for x > 0."
    ),
    doc!(
        "Y1",
        "Bessel",
        "Y1(x)",
        "Bessel function of the second kind, order 1, for x > 0."
    ),
    doc!(
        "Yn",
        "Bessel",
        "Yn(n, x)",
        "Bessel function of the second kind, integer order n, for x > 0."
    ),
    doc!(
        "I0",
        "Bessel",
        "I0(x)",
        "Modified Bessel function of the first kind, order 0."
    ),
    doc!(
        "I1",
        "Bessel",
        "I1(x)",
        "Modified Bessel function of the first kind, order 1."
    ),
    doc!(
        "In",
        "Bessel",
        "In(n, x)",
        "Modified Bessel function of the first kind, integer order n."
    ),
    doc!(
        "K0",
        "Bessel",
        "K0(x)",
        "Modified Bessel function of the second kind, order 0, for x > 0."
    ),
    doc!(
        "K1",
        "Bessel",
        "K1(x)",
        "Modified Bessel function of the second kind, order 1, for x > 0."
    ),
    doc!(
        "Kn",
        "Bessel",
        "Kn(n, x)",
        "Modified Bessel function of the second kind, integer order n, for x > 0."
    ),
    doc!(
        "js",
        "Bessel",
        "js(n, x)",
        "Spherical Bessel function of the first kind, order n."
    ),
    doc!(
        "ys",
        "Bessel",
        "ys(n, x)",
        "Spherical Bessel function of the second kind, order n, for x > 0."
    ),
    doc!("Ai", "Airy", "Ai(x)", "Airy function of the first kind."),
    doc!("Bi", "Airy", "Bi(x)", "Airy function of the second kind."),
    doc!(
        "dAi",
        "Airy",
        "dAi(x)",
        "First derivative of the Airy function Ai."
    ),
    doc!(
        "dBi",
        "Airy",
        "dBi(x)",
        "First derivative of the Airy function Bi."
    ),
    doc!(
        "Leg",
        "Orthogonal Polynomials",
        "Leg(n, x)",
        "Legendre polynomial P_n(x)."
    ),
    doc!(
        "Tcheb",
        "Orthogonal Polynomials",
        "Tcheb(n, x)",
        "Chebyshev polynomial of the first kind T_n(x)."
    ),
    doc!(
        "Ucheb",
        "Orthogonal Polynomials",
        "Ucheb(n, x)",
        "Chebyshev polynomial of the second kind U_n(x)."
    ),
    doc!(
        "Her",
        "Orthogonal Polynomials",
        "Her(n, x)",
        "Physicist Hermite polynomial H_n(x)."
    ),
    doc!(
        "Lag",
        "Orthogonal Polynomials",
        "Lag(n, x)",
        "Laguerre polynomial L_n(x)."
    ),
    doc!(
        "Jac",
        "Orthogonal Polynomials",
        "Jac(n, a, b, x)",
        "Jacobi polynomial P_n^(a,b)(x)."
    ),
    // Strings.
    doc!(
        "strlen",
        "String",
        "strlen(s)",
        "Number of Unicode scalar values (characters) in s."
    ),
    doc!(
        "substr",
        "String",
        "substr(s, pos, n)",
        "Substring of n characters starting at pos; indices follow ORIGIN."
    ),
    doc!(
        "concat",
        "String",
        "concat(s1, s2, ...)",
        "Concatenate two or more strings."
    ),
    doc!(
        "search",
        "String",
        "search(s, sub, start)",
        "Character position of sub in s at or after start, or ORIGIN - 1."
    ),
    doc!(
        "num2str",
        "String",
        "num2str(z)",
        "Format a scalar number as a string."
    ),
    doc!(
        "str2num",
        "String",
        "str2num(s)",
        "Parse a real, engineering, or complex number string."
    ),
    doc!(
        "str2vec",
        "String",
        "str2vec(s)",
        "Convert a string into a vector of Unicode code points."
    ),
    doc!(
        "vec2str",
        "String",
        "vec2str(v)",
        "Build a string from a vector of Unicode code points."
    ),
    doc!(
        "error",
        "String",
        "error(msg)",
        "Raise a user error carrying msg."
    ),
    // Finance.
    doc!(
        "fv",
        "Finance",
        "fv(rate, nper, pmt, [pv], [type])",
        "Future value of an annuity or loan."
    ),
    doc!(
        "pv",
        "Finance",
        "pv(rate, nper, pmt, [fv], [type])",
        "Present value of an annuity or loan."
    ),
    doc!(
        "pmt",
        "Finance",
        "pmt(rate, nper, pv, [fv], [type])",
        "Periodic payment amount for a loan or annuity."
    ),
    doc!(
        "ipmt",
        "Finance",
        "ipmt(rate, per, nper, pv, [fv], [type])",
        "Interest component of a payment for period per."
    ),
    doc!(
        "ppmt",
        "Finance",
        "ppmt(rate, per, nper, pv, [fv], [type])",
        "Principal component of a payment for period per."
    ),
    doc!(
        "rate",
        "Finance",
        "rate(nper, pmt, pv, [fv], [type], [guess])",
        "Periodic interest rate solved from the annuity equation."
    ),
    doc!(
        "nper",
        "Finance",
        "nper(rate, pmt, pv, [fv], [type])",
        "Number of periods required for an annuity."
    ),
    doc!(
        "npv",
        "Finance",
        "npv(rate, values)",
        "Net present value of periodic cash flows discounted from period 1."
    ),
    doc!(
        "irr",
        "Finance",
        "irr(values, [guess])",
        "Internal rate of return of periodic cash flows."
    ),
    doc!(
        "mirr",
        "Finance",
        "mirr(values, finance_rate, reinvest_rate)",
        "Modified internal rate of return."
    ),
    doc!(
        "eff",
        "Finance",
        "eff(rate, nper)",
        "Effective annual rate from a nominal rate and compounding count."
    ),
    doc!(
        "nom",
        "Finance",
        "nom(rate, nper)",
        "Nominal annual rate from an effective rate and compounding count."
    ),
    doc!(
        "cumint",
        "Finance",
        "cumint(rate, nper, pv, start, end, [type])",
        "Cumulative interest paid between start and end periods."
    ),
    doc!(
        "cumprn",
        "Finance",
        "cumprn(rate, nper, pv, start, end, [type])",
        "Cumulative principal paid between start and end periods."
    ),
    // Array and matrix functions.
    doc!(
        "rows",
        "Array",
        "rows(M)",
        "Number of rows in a vector or matrix."
    ),
    doc!(
        "cols",
        "Array",
        "cols(M)",
        "Number of columns in a vector or matrix."
    ),
    doc!(
        "length",
        "Array",
        "length(v)",
        "Number of elements in a vector or range."
    ),
    doc!(
        "last",
        "Array",
        "last(v)",
        "Last element of a vector or range."
    ),
    doc!(
        "identity",
        "Matrix",
        "identity(n)",
        "n-by-n identity matrix."
    ),
    doc!(
        "diag",
        "Matrix",
        "diag(v)",
        "Diagonal matrix from a vector."
    ),
    doc!(
        "submatrix",
        "Matrix",
        "submatrix(M, i, j, r, c)",
        "Extract a submatrix by index range."
    ),
    doc!(
        "augment",
        "Matrix",
        "augment(A, B)",
        "Horizontally concatenate matrices."
    ),
    doc!(
        "stack",
        "Matrix",
        "stack(A, B)",
        "Vertically concatenate matrices."
    ),
    doc!(
        "reverse",
        "Array",
        "reverse(v)",
        "Reverse the order of vector elements."
    ),
    doc!(
        "matrix",
        "Matrix",
        "matrix(rows, cols, f)",
        "Build a matrix from a function of row and column indices."
    ),
    doc!("transpose", "Matrix", "transpose(M)", "Matrix transpose."),
    doc!("det", "Matrix", "det(M)", "Determinant of a square matrix."),
    doc!("inverse", "Matrix", "inverse(M)", "Matrix inverse."),
    doc!("matrow", "Matrix", "matrow(M, i)", "Extract a matrix row."),
    doc!(
        "matcol",
        "Matrix",
        "matcol(M, j)",
        "Extract a matrix column."
    ),
    doc!("tr", "Matrix", "tr(M)", "Trace of a square matrix."),
    doc!("rank", "Matrix", "rank(M)", "Matrix rank."),
    doc!("rref", "Matrix", "rref(M)", "Reduced row-echelon form."),
    doc!(
        "norm1",
        "Matrix",
        "norm1(M)",
        "One-norm of a vector or matrix."
    ),
    doc!(
        "norm2",
        "Matrix",
        "norm2(M)",
        "Two-norm of a vector or matrix."
    ),
    doc!("norme", "Matrix", "norme(M)", "Euclidean/Frobenius norm."),
    doc!(
        "normi",
        "Matrix",
        "normi(M)",
        "Infinity-norm of a vector or matrix."
    ),
    doc!("cond1", "Matrix", "cond1(M)", "One-norm condition number."),
    doc!("cond2", "Matrix", "cond2(M)", "Two-norm condition number."),
    doc!("conde", "Matrix", "conde(M)", "Euclidean condition number."),
    doc!(
        "condi",
        "Matrix",
        "condi(M)",
        "Infinity-norm condition number."
    ),
    doc!("lsolve", "Matrix", "lsolve(M, b)", "Solve a linear system."),
    doc!("lu", "Matrix", "lu(M)", "LU decomposition."),
    doc!("qr", "Matrix", "qr(M)", "QR decomposition."),
    doc!(
        "cholesky",
        "Matrix",
        "cholesky(M)",
        "Cholesky factorisation."
    ),
    doc!("svd", "Matrix", "svd(M)", "Singular value decomposition."),
    doc!("svds", "Matrix", "svds(M)", "Singular values."),
    doc!(
        "geninv",
        "Matrix",
        "geninv(M)",
        "Moore-Penrose pseudo-inverse."
    ),
    doc!(
        "eigenvals",
        "Matrix",
        "eigenvals(M)",
        "Eigenvalues of a square matrix."
    ),
    doc!(
        "eigenvecs",
        "Matrix",
        "eigenvecs(M)",
        "Eigenvectors of a square matrix."
    ),
    doc!(
        "eigenvec",
        "Matrix",
        "eigenvec(M, lambda)",
        "Eigenvector for an eigenvalue."
    ),
    doc!(
        "sort",
        "Array",
        "sort(v)",
        "Sort vector elements in ascending order."
    ),
    doc!(
        "csort",
        "Array",
        "csort(M, j)",
        "Sort matrix rows by column j."
    ),
    doc!(
        "rsort",
        "Array",
        "rsort(M, i)",
        "Sort matrix columns by row i."
    ),
    doc!(
        "match",
        "Array",
        "match(x, v)",
        "Index of a value in a vector."
    ),
    doc!(
        "lookup",
        "Array",
        "lookup(x, vx, vy)",
        "Look up a matching value in an ordered vector."
    ),
    doc!(
        "vlookup",
        "Array",
        "vlookup(x, M, j)",
        "Vertical lookup in a matrix column."
    ),
    doc!(
        "hlookup",
        "Array",
        "hlookup(x, M, i)",
        "Horizontal lookup in a matrix row."
    ),
    doc!(
        "vhlookup",
        "Array",
        "vhlookup(x, M, i, j)",
        "Two-dimensional lookup."
    ),
    doc!(
        "gcd",
        "Number Theory",
        "gcd(a, b, ...)",
        "Greatest common divisor of integers."
    ),
    doc!(
        "lcm",
        "Number Theory",
        "lcm(a, b, ...)",
        "Least common multiple of integers."
    ),
    doc!("dot", "Vector", "dot(u, v)", "Dot product of two vectors."),
    doc!(
        "cross",
        "Vector",
        "cross(u, v)",
        "Cross product of two 3-vectors."
    ),
    doc!(
        "values",
        "Vector",
        "values(r)",
        "Materialise a range into a vector."
    ),
    doc!(
        "sum",
        "Vector",
        "sum(v)",
        "Sum of vector or range elements."
    ),
    doc!(
        "product",
        "Vector",
        "product(v)",
        "Product of vector or range elements."
    ),
    doc!(
        "vector_sum",
        "Vector",
        "vector_sum(v)",
        "Sum of vector elements."
    ),
    doc!(
        "vector_product",
        "Vector",
        "vector_product(v)",
        "Product of vector elements."
    ),
    // Operators and calculus.
    doc!(
        "factor",
        "Arithmetic",
        "factor(n)",
        "Factorial or factorization operator."
    ),
    doc!("factorial", "Arithmetic", "factorial(n)", "Factorial n!."),
    doc!(
        "percent",
        "Arithmetic",
        "percent(x)",
        "Percentage operator x% = x/100."
    ),
    doc!(
        "mod",
        "Arithmetic",
        "mod(a, b)",
        "Remainder with the dividend's sign."
    ),
    doc!(
        "xor",
        "Logical",
        "xor(a, b)",
        "Exclusive-or of two booleans."
    ),
    doc!(
        "element_of",
        "Logical",
        "element_of(x, set)",
        "Membership test x ∈ set."
    ),
    doc!(
        "to_unit",
        "Units",
        "to_unit(x, unit)",
        "Display a number or quantity in the named unit."
    ),
    doc!(
        "derivative",
        "Calculus",
        "derivative(f, x, [order])",
        "Numeric derivative of a function."
    ),
    doc!(
        "integral",
        "Calculus",
        "integral(f, a, b)",
        "Numeric definite integral of a function."
    ),
    doc!(
        "romberg",
        "Calculus",
        "romberg(f, a, b)",
        "Romberg numerical integral of a function."
    ),
    doc!(
        "limit",
        "Calculus",
        "limit(f, a)",
        "Two-sided numerical limit."
    ),
    doc!(
        "limitleft",
        "Calculus",
        "limitleft(f, a)",
        "Left-hand numerical limit."
    ),
    doc!(
        "limitright",
        "Calculus",
        "limitright(f, a)",
        "Right-hand numerical limit."
    ),
    doc!(
        "gradient",
        "Calculus",
        "gradient(f, x, ...)",
        "Numerical gradient of a scalar function."
    ),
    doc!(
        "vectorize",
        "Array",
        "vectorize(expr)",
        "Apply an expression element-wise over arrays."
    ),
];

/// Return the complete built-in documentation registry.
pub fn function_docs() -> &'static [FunctionDoc] {
    FUNCTION_DOCS
}

/// Look up a built-in documentation record by exact name, then ASCII case-insensitively.
pub fn function_doc(name: &str) -> Option<&'static FunctionDoc> {
    FUNCTION_DOCS
        .iter()
        .find(|doc| doc.name == name)
        .or_else(|| {
            FUNCTION_DOCS
                .iter()
                .find(|doc| doc.name.eq_ignore_ascii_case(name))
        })
}
