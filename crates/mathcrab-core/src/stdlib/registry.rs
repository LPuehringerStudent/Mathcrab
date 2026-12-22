//! Machine-readable metadata for every built-in Mathcrab function.
//!
//! WP-42's Functions browser can consume [`all_function_docs`] directly
//! instead of maintaining a second table of names and signatures.

use std::fmt;

/// Broad Mathcad Prime function category used for grouping in browsers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FunctionCategory {
    /// Trigonometric functions.
    Trig,
    /// Hyperbolic functions.
    Hyperbolic,
    /// Complex-number functions.
    Complex,
    /// Derivatives, integrals, limits, and gradients.
    Calculus,
    /// Rounding and truncation functions.
    Rounding,
    /// Logarithmic functions.
    Logarithm,
    /// Exponential and root functions.
    Exponential,
    /// Piecewise, step, and sign functions.
    Piecewise,
    /// Error, gamma, and special functions.
    Special,
    /// Bessel, spherical Bessel, and Airy functions.
    Bessel,
    /// String functions.
    String,
    /// Financial functions.
    Finance,
    /// Matrix and linear-algebra functions.
    Matrix,
    /// Vector and array reduction functions.
    Vector,
    /// Lookup and sorting functions.
    Lookup,
    /// Array construction and inspection functions.
    Array,
    /// Logical and boolean functions.
    Logic,
    /// Scalar arithmetic and number-theory functions.
    Arithmetic,
    /// Expression type predicates.
    Type,
    /// Operators exposed as callable functions.
    Operator,
}

impl FunctionCategory {
    /// Human-readable category name.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Trig => "Trigonometric",
            Self::Hyperbolic => "Hyperbolic",
            Self::Complex => "Complex",
            Self::Calculus => "Calculus",
            Self::Rounding => "Rounding",
            Self::Logarithm => "Logarithmic",
            Self::Exponential => "Exponential",
            Self::Piecewise => "Piecewise",
            Self::Special => "Special",
            Self::Bessel => "Bessel",
            Self::String => "String",
            Self::Finance => "Finance",
            Self::Matrix => "Matrix",
            Self::Vector => "Vector",
            Self::Lookup => "Lookup",
            Self::Array => "Array",
            Self::Logic => "Logical",
            Self::Arithmetic => "Arithmetic",
            Self::Type => "Type",
            Self::Operator => "Operator",
        }
    }
}

impl fmt::Display for FunctionCategory {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// One entry in the built-in function metadata registry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FunctionDoc {
    /// Canonical Mathcad function name.
    pub name: &'static str,
    /// Browser category.
    pub category: FunctionCategory,
    /// Call signature with optional arguments in square brackets.
    pub signature: &'static str,
    /// Short description of the result.
    pub summary: &'static str,
}

impl FunctionDoc {
    const fn new(
        name: &'static str,
        category: FunctionCategory,
        signature: &'static str,
        summary: &'static str,
    ) -> Self {
        Self {
            name,
            category,
            signature,
            summary,
        }
    }
}

/// Return the metadata registry for all built-in functions.
pub fn all_function_docs() -> &'static [FunctionDoc] {
    FUNCTION_DOCS
}

/// Look up one built-in function by name (ASCII case-insensitive).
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

use FunctionCategory::{
    Arithmetic, Array, Bessel, Calculus, Complex, Exponential, Finance, Hyperbolic, Logarithm,
    Logic, Lookup, Matrix, Operator, Piecewise, Rounding, Special, String, Trig, Type, Vector,
};

const FUNCTION_DOCS: &[FunctionDoc] = &[
    // Trigonometric
    FunctionDoc::new("sin", Trig, "sin(z)", "Sine of a dimensionless angle."),
    FunctionDoc::new("cos", Trig, "cos(z)", "Cosine of a dimensionless angle."),
    FunctionDoc::new("tan", Trig, "tan(z)", "Tangent of a dimensionless angle."),
    FunctionDoc::new("cot", Trig, "cot(z)", "Cotangent of a dimensionless angle."),
    FunctionDoc::new("sec", Trig, "sec(z)", "Secant of a dimensionless angle."),
    FunctionDoc::new("csc", Trig, "csc(z)", "Cosecant of a dimensionless angle."),
    FunctionDoc::new("asin", Trig, "asin(z)", "Principal arcsine in radians."),
    FunctionDoc::new("acos", Trig, "acos(z)", "Principal arccosine in radians."),
    FunctionDoc::new("atan", Trig, "atan(z)", "Principal arctangent in radians."),
    FunctionDoc::new(
        "acot",
        Trig,
        "acot(z)",
        "Principal arccotangent in radians.",
    ),
    FunctionDoc::new("asec", Trig, "asec(z)", "Principal arcsecant in radians."),
    FunctionDoc::new("acsc", Trig, "acsc(z)", "Principal arccosecant in radians."),
    FunctionDoc::new(
        "atan2",
        Trig,
        "atan2(x, y)",
        "Four-quadrant angle of point (x, y) in (-pi, pi].",
    ),
    FunctionDoc::new(
        "angle",
        Trig,
        "angle(x, y)",
        "Angle of point (x, y) in [0, 2*pi).",
    ),
    FunctionDoc::new(
        "sinc",
        Trig,
        "sinc(z)",
        "Unnormalised sinc sin(z)/z with sinc(0)=1.",
    ),
    // Hyperbolic
    FunctionDoc::new("sinh", Hyperbolic, "sinh(z)", "Hyperbolic sine."),
    FunctionDoc::new("cosh", Hyperbolic, "cosh(z)", "Hyperbolic cosine."),
    FunctionDoc::new("tanh", Hyperbolic, "tanh(z)", "Hyperbolic tangent."),
    FunctionDoc::new("coth", Hyperbolic, "coth(z)", "Hyperbolic cotangent."),
    FunctionDoc::new("sech", Hyperbolic, "sech(z)", "Hyperbolic secant."),
    FunctionDoc::new("csch", Hyperbolic, "csch(z)", "Hyperbolic cosecant."),
    FunctionDoc::new("asinh", Hyperbolic, "asinh(z)", "Inverse hyperbolic sine."),
    FunctionDoc::new(
        "acosh",
        Hyperbolic,
        "acosh(z)",
        "Inverse hyperbolic cosine.",
    ),
    FunctionDoc::new(
        "atanh",
        Hyperbolic,
        "atanh(z)",
        "Inverse hyperbolic tangent.",
    ),
    FunctionDoc::new(
        "acoth",
        Hyperbolic,
        "acoth(z)",
        "Inverse hyperbolic cotangent.",
    ),
    FunctionDoc::new(
        "asech",
        Hyperbolic,
        "asech(z)",
        "Inverse hyperbolic secant.",
    ),
    FunctionDoc::new(
        "acsch",
        Hyperbolic,
        "acsch(z)",
        "Inverse hyperbolic cosecant.",
    ),
    // Complex
    FunctionDoc::new(
        "Re",
        Complex,
        "Re(z)",
        "Real part of a real or complex scalar.",
    ),
    FunctionDoc::new(
        "Im",
        Complex,
        "Im(z)",
        "Imaginary part of a real or complex scalar.",
    ),
    FunctionDoc::new(
        "re",
        Complex,
        "re(z)",
        "Real part of a real or complex scalar.",
    ),
    FunctionDoc::new(
        "im",
        Complex,
        "im(z)",
        "Imaginary part of a real or complex scalar.",
    ),
    FunctionDoc::new("arg", Complex, "arg(z)", "Principal argument in (-pi, pi]."),
    FunctionDoc::new(
        "csgn",
        Complex,
        "csgn(z)",
        "Complex sign of a scalar (0, 1, or -1).",
    ),
    FunctionDoc::new("conj", Complex, "conj(z)", "Complex conjugate."),
    FunctionDoc::new("conjugate", Complex, "conjugate(z)", "Complex conjugate."),
    FunctionDoc::new(
        "polar",
        Complex,
        "polar(r, theta)",
        "Complex number from magnitude and angle.",
    ),
    FunctionDoc::new(
        "conj_op",
        Complex,
        "conj(z)",
        "Complex conjugate operator alias.",
    ),
    FunctionDoc::new(
        "op_conjugate",
        Complex,
        "conj(z)",
        "Complex conjugate operator alias.",
    ),
    FunctionDoc::new("x̄", Complex, "conj(z)", "Complex conjugate operator alias."),
    FunctionDoc::new(
        "op_polar",
        Complex,
        "polar(r, theta)",
        "Polar complex constructor operator alias.",
    ),
    FunctionDoc::new(
        "∠",
        Complex,
        "polar(r, theta)",
        "Polar complex constructor operator alias.",
    ),
    FunctionDoc::new("phi", Piecewise, "phi(x)", "Alias of Heaviside."),
    // Rounding, signs, piecewise
    FunctionDoc::new(
        "ceil",
        Rounding,
        "ceil(x)",
        "Smallest integer greater than or equal to x.",
    ),
    FunctionDoc::new(
        "floor",
        Rounding,
        "floor(x)",
        "Largest integer less than or equal to x.",
    ),
    FunctionDoc::new(
        "trunc",
        Rounding,
        "trunc(x)",
        "Integer part of x towards zero.",
    ),
    FunctionDoc::new(
        "round",
        Rounding,
        "round(x, [n])",
        "Round to n decimal places (default 0).",
    ),
    FunctionDoc::new(
        "Ceil",
        Rounding,
        "Ceil(x, y)",
        "Round x up to a multiple of y, preserving units.",
    ),
    FunctionDoc::new(
        "Floor",
        Rounding,
        "Floor(x, y)",
        "Round x down to a multiple of y, preserving units.",
    ),
    FunctionDoc::new(
        "Trunc",
        Rounding,
        "Trunc(x, y)",
        "Truncate x to a multiple of y, preserving units.",
    ),
    FunctionDoc::new(
        "Round",
        Rounding,
        "Round(x, y)",
        "Round x to the nearest multiple of y.",
    ),
    FunctionDoc::new("sign", Piecewise, "sign(x)", "Real sign: -1, 0, or 1."),
    FunctionDoc::new(
        "signum",
        Piecewise,
        "signum(x, [fallback])",
        "Complex unit sign, returning fallback at zero.",
    ),
    FunctionDoc::new(
        "Φ",
        Piecewise,
        "Φ(x)",
        "Heaviside step: 0 for x<0, 0.5 at 0, 1 for x>0.",
    ),
    FunctionDoc::new(
        "Heaviside",
        Piecewise,
        "Heaviside(x)",
        "Heaviside step: 0 for x<0, 0.5 at 0, 1 for x>0.",
    ),
    FunctionDoc::new(
        "δ",
        Piecewise,
        "δ(m, n)",
        "Kronecker delta: 1 when m = n, otherwise 0.",
    ),
    FunctionDoc::new(
        "delta",
        Piecewise,
        "delta(m, n)",
        "Kronecker delta: 1 when m = n, otherwise 0.",
    ),
    FunctionDoc::new(
        "if",
        Piecewise,
        "if(cond, t, f)",
        "Return t when cond is true, otherwise f.",
    ),
    // Logarithmic and exponential
    FunctionDoc::new("ln", Logarithm, "ln(x)", "Natural logarithm."),
    FunctionDoc::new(
        "log",
        Logarithm,
        "log(x, [base])",
        "Logarithm with optional positive base (default 10).",
    ),
    FunctionDoc::new("log10", Logarithm, "log10(x)", "Base-10 logarithm."),
    FunctionDoc::new("log2", Logarithm, "log2(x)", "Base-2 logarithm."),
    FunctionDoc::new("exp", Exponential, "exp(x)", "Natural exponential."),
    FunctionDoc::new("sqrt", Exponential, "sqrt(x)", "Principal square root."),
    FunctionDoc::new(
        "cbrt",
        Exponential,
        "cbrt(x)",
        "Real or principal cube root.",
    ),
    // Calculus
    FunctionDoc::new(
        "deriv",
        Calculus,
        "deriv(f, x, [n])",
        "Numerical derivative of f at x.",
    ),
    FunctionDoc::new(
        "pderiv",
        Calculus,
        "pderiv(f, x, [n])",
        "Numerical partial derivative of f at x.",
    ),
    FunctionDoc::new(
        "derivative",
        Calculus,
        "derivative(f, x, [n])",
        "Numerical derivative of f at x.",
    ),
    FunctionDoc::new(
        "integral",
        Calculus,
        "integral(f, a, b)",
        "Numerical definite integral of f over [a, b].",
    ),
    FunctionDoc::new(
        "integrate",
        Calculus,
        "integrate(f, a, b)",
        "Numerical definite integral of f over [a, b].",
    ),
    FunctionDoc::new(
        "romberg",
        Calculus,
        "romberg(f, a, b)",
        "Romberg numerical definite integral of f over [a, b].",
    ),
    FunctionDoc::new(
        "limit",
        Calculus,
        "limit(f, x)",
        "Two-sided numerical limit of f at x.",
    ),
    FunctionDoc::new(
        "limitleft",
        Calculus,
        "limitleft(f, x)",
        "Left-sided numerical limit of f at x.",
    ),
    FunctionDoc::new(
        "limitright",
        Calculus,
        "limitright(f, x)",
        "Right-sided numerical limit of f at x.",
    ),
    FunctionDoc::new(
        "gradient",
        Calculus,
        "gradient(f, x, ...)",
        "Numerical gradient of f at a point.",
    ),
    FunctionDoc::new(
        "grad",
        Calculus,
        "grad(f, x, ...)",
        "Numerical gradient of f at a point.",
    ),
    // Special
    FunctionDoc::new("erf", Special, "erf(x)", "Error function of a real scalar."),
    FunctionDoc::new(
        "erfc",
        Special,
        "erfc(x)",
        "Complementary error function of a real scalar.",
    ),
    FunctionDoc::new(
        "Γ",
        Special,
        "Γ(z) or Γ(a, x)",
        "Euler gamma function or upper incomplete gamma.",
    ),
    FunctionDoc::new(
        "Gamma",
        Special,
        "Gamma(z) or Gamma(a, x)",
        "Euler gamma function or upper incomplete gamma.",
    ),
    FunctionDoc::new(
        "lnΓ",
        Special,
        "lnΓ(z)",
        "Natural logarithm of the gamma function.",
    ),
    FunctionDoc::new(
        "lnGamma",
        Special,
        "lnGamma(z)",
        "Natural logarithm of the gamma function.",
    ),
    FunctionDoc::new(
        "lnγ",
        Special,
        "lnγ(z)",
        "Natural logarithm of the gamma function.",
    ),
    FunctionDoc::new("Psi", Special, "Psi(x)", "Digamma function psi(x)."),
    FunctionDoc::new(
        "ibeta",
        Special,
        "ibeta(a, x, y)",
        "Regularized incomplete beta function I_a(x, y).",
    ),
    FunctionDoc::new(
        "igamma",
        Special,
        "igamma(a, x)",
        "Regularized lower incomplete gamma P(a, x).",
    ),
    FunctionDoc::new("Leg", Special, "Leg(n, x)", "Legendre polynomial P_n(x)."),
    FunctionDoc::new(
        "Tcheb",
        Special,
        "Tcheb(n, x)",
        "Chebyshev polynomial of the first kind T_n(x).",
    ),
    FunctionDoc::new(
        "Ucheb",
        Special,
        "Ucheb(n, x)",
        "Chebyshev polynomial of the second kind U_n(x).",
    ),
    FunctionDoc::new(
        "Her",
        Special,
        "Her(n, x)",
        "Physicists' Hermite polynomial H_n(x).",
    ),
    FunctionDoc::new("Lag", Special, "Lag(n, x)", "Laguerre polynomial L_n(x)."),
    FunctionDoc::new(
        "Jac",
        Special,
        "Jac(n, a, b, x)",
        "Jacobi polynomial P_n^(a,b)(x).",
    ),
    // Bessel and Airy
    FunctionDoc::new(
        "J0",
        Bessel,
        "J0(z)",
        "Bessel function of the first kind, order 0.",
    ),
    FunctionDoc::new(
        "J1",
        Bessel,
        "J1(z)",
        "Bessel function of the first kind, order 1.",
    ),
    FunctionDoc::new(
        "Jn",
        Bessel,
        "Jn(m, z)",
        "Bessel function of the first kind, order m.",
    ),
    FunctionDoc::new(
        "Y0",
        Bessel,
        "Y0(z)",
        "Bessel function of the second kind, order 0.",
    ),
    FunctionDoc::new(
        "Y1",
        Bessel,
        "Y1(z)",
        "Bessel function of the second kind, order 1.",
    ),
    FunctionDoc::new(
        "Yn",
        Bessel,
        "Yn(m, z)",
        "Bessel function of the second kind, order m.",
    ),
    FunctionDoc::new(
        "I0",
        Bessel,
        "I0(z)",
        "Modified Bessel function of the first kind, order 0.",
    ),
    FunctionDoc::new(
        "I1",
        Bessel,
        "I1(z)",
        "Modified Bessel function of the first kind, order 1.",
    ),
    FunctionDoc::new(
        "In",
        Bessel,
        "In(m, z)",
        "Modified Bessel function of the first kind, order m.",
    ),
    FunctionDoc::new(
        "K0",
        Bessel,
        "K0(z)",
        "Modified Bessel function of the second kind, order 0.",
    ),
    FunctionDoc::new(
        "K1",
        Bessel,
        "K1(z)",
        "Modified Bessel function of the second kind, order 1.",
    ),
    FunctionDoc::new(
        "Kn",
        Bessel,
        "Kn(m, z)",
        "Modified Bessel function of the second kind, order m.",
    ),
    FunctionDoc::new(
        "js",
        Bessel,
        "js(m, z)",
        "Spherical Bessel function of the first kind.",
    ),
    FunctionDoc::new(
        "ys",
        Bessel,
        "ys(m, z)",
        "Spherical Bessel function of the second kind.",
    ),
    FunctionDoc::new("Ai", Bessel, "Ai(z)", "Airy function of the first kind."),
    FunctionDoc::new("Bi", Bessel, "Bi(z)", "Airy function of the second kind."),
    FunctionDoc::new(
        "dAi",
        Bessel,
        "dAi(z)",
        "Derivative of the Airy function Ai.",
    ),
    FunctionDoc::new(
        "dBi",
        Bessel,
        "dBi(z)",
        "Derivative of the Airy function Bi.",
    ),
    FunctionDoc::new(
        "DAi",
        Bessel,
        "DAi(z)",
        "Derivative of the Airy function Ai.",
    ),
    FunctionDoc::new(
        "DBi",
        Bessel,
        "DBi(z)",
        "Derivative of the Airy function Bi.",
    ),
    // Strings
    FunctionDoc::new(
        "strlen",
        String,
        "strlen(s)",
        "Number of characters in a string.",
    ),
    FunctionDoc::new(
        "substr",
        String,
        "substr(s, pos, n)",
        "Substring of n characters starting at pos.",
    ),
    FunctionDoc::new(
        "concat",
        String,
        "concat(s1, s2, ...)",
        "Concatenate strings.",
    ),
    FunctionDoc::new(
        "search",
        String,
        "search(s, sub, start)",
        "Starting position of sub in s, or -1/ORIGIN-1.",
    ),
    FunctionDoc::new(
        "num2str",
        String,
        "num2str(x)",
        "Convert a scalar to a string.",
    ),
    FunctionDoc::new(
        "str2num",
        String,
        "str2num(s)",
        "Parse a real or complex number from a string.",
    ),
    FunctionDoc::new(
        "str2vec",
        String,
        "str2vec(s)",
        "Convert a string to a vector of character codes.",
    ),
    FunctionDoc::new(
        "vec2str",
        String,
        "vec2str(v)",
        "Convert a vector of character codes to a string.",
    ),
    FunctionDoc::new(
        "error",
        String,
        "error(s)",
        "Raise a user error with message s.",
    ),
    // Finance
    FunctionDoc::new(
        "fv",
        Finance,
        "fv(rate, nper, pmt, [pv], [type])",
        "Future value of periodic payments.",
    ),
    FunctionDoc::new(
        "pv",
        Finance,
        "pv(rate, nper, pmt, [fv], [type])",
        "Present value of periodic payments.",
    ),
    FunctionDoc::new(
        "pmt",
        Finance,
        "pmt(rate, nper, pv, [fv], [type])",
        "Periodic payment amount.",
    ),
    FunctionDoc::new(
        "ipmt",
        Finance,
        "ipmt(rate, per, nper, pv, [fv], [type])",
        "Interest portion of a payment.",
    ),
    FunctionDoc::new(
        "ppmt",
        Finance,
        "ppmt(rate, per, nper, pv, [fv], [type])",
        "Principal portion of a payment.",
    ),
    FunctionDoc::new(
        "nper",
        Finance,
        "nper(rate, pmt, pv, [fv], [type])",
        "Number of compounding periods.",
    ),
    FunctionDoc::new(
        "rate",
        Finance,
        "rate(nper, pmt, pv, [fv], [type], [guess])",
        "Interest rate per period.",
    ),
    FunctionDoc::new(
        "npv",
        Finance,
        "npv(rate, v)",
        "Net present value of a cash-flow vector.",
    ),
    FunctionDoc::new(
        "irr",
        Finance,
        "irr(v, [guess])",
        "Internal rate of return.",
    ),
    FunctionDoc::new(
        "mirr",
        Finance,
        "mirr(v, fin_rate, rein_rate)",
        "Modified internal rate of return.",
    ),
    FunctionDoc::new(
        "eff",
        Finance,
        "eff(rate, nper)",
        "Effective annual percentage rate.",
    ),
    FunctionDoc::new(
        "nom",
        Finance,
        "nom(apr, nper)",
        "Nominal annual interest rate.",
    ),
    FunctionDoc::new(
        "cumint",
        Finance,
        "cumint(rate, nper, pv, start, end, [type])",
        "Cumulative interest paid between periods.",
    ),
    FunctionDoc::new(
        "cumprn",
        Finance,
        "cumprn(rate, nper, pv, start, end, [type])",
        "Cumulative principal paid between periods.",
    ),
    // Type predicates
    FunctionDoc::new("IsNaN", Type, "IsNaN(x)", "True when x is NaN."),
    FunctionDoc::new(
        "IsScalar",
        Type,
        "IsScalar(x)",
        "True when x is a real or complex scalar.",
    ),
    FunctionDoc::new(
        "IsArray",
        Type,
        "IsArray(x)",
        "True when x is a vector or matrix.",
    ),
    FunctionDoc::new("IsString", Type, "IsString(x)", "True when x is a string."),
    FunctionDoc::new("IsRange", Type, "IsRange(x)", "True when x is a range."),
    FunctionDoc::new(
        "IsFunction",
        Type,
        "IsFunction(x)",
        "True when x is a function.",
    ),
    // Arithmetic, logical, operators
    FunctionDoc::new(
        "abs",
        Arithmetic,
        "abs(x)",
        "Absolute value, complex magnitude, or matrix norm.",
    ),
    FunctionDoc::new(
        "to_unit",
        Arithmetic,
        "to_unit(x, unit)",
        "Convert a value to the named display unit.",
    ),
    FunctionDoc::new(
        "mod",
        Arithmetic,
        "mod(x, y)",
        "Remainder with the sign of the dividend.",
    ),
    FunctionDoc::new(
        "modulo",
        Arithmetic,
        "modulo(x, y)",
        "Remainder with the sign of the dividend.",
    ),
    FunctionDoc::new(
        "percent",
        Arithmetic,
        "percent(x)",
        "Convert a percentage to a fraction (x/100).",
    ),
    FunctionDoc::new(
        "factor",
        Arithmetic,
        "factor(n)",
        "Factorial n! for non-negative integers.",
    ),
    FunctionDoc::new(
        "factorial",
        Arithmetic,
        "factorial(n)",
        "Factorial n! for non-negative integers.",
    ),
    FunctionDoc::new(
        "fact",
        Arithmetic,
        "fact(n)",
        "Factorial n! for non-negative integers.",
    ),
    FunctionDoc::new(
        "gcd",
        Arithmetic,
        "gcd(a, b, ...)",
        "Greatest common divisor.",
    ),
    FunctionDoc::new(
        "lcm",
        Arithmetic,
        "lcm(a, b, ...)",
        "Least common multiple.",
    ),
    FunctionDoc::new("sum", Vector, "sum(v)", "Sum of a vector or range."),
    FunctionDoc::new(
        "product",
        Vector,
        "product(v)",
        "Product of a vector or range.",
    ),
    FunctionDoc::new(
        "vector_sum",
        Vector,
        "vector_sum(v)",
        "Sum of vector elements.",
    ),
    FunctionDoc::new(
        "vectorsum",
        Vector,
        "vectorsum(v)",
        "Sum of vector elements.",
    ),
    FunctionDoc::new("vsum", Vector, "vsum(v)", "Sum of vector elements."),
    FunctionDoc::new("sigmasum", Vector, "sigmasum(v)", "Sum of vector elements."),
    FunctionDoc::new(
        "vector_product",
        Vector,
        "vector_product(v)",
        "Product of vector elements.",
    ),
    FunctionDoc::new(
        "vectorproduct",
        Vector,
        "vectorproduct(v)",
        "Product of vector elements.",
    ),
    FunctionDoc::new(
        "sigmaproduct",
        Vector,
        "sigmaproduct(v)",
        "Product of vector elements.",
    ),
    FunctionDoc::new(
        "min",
        Vector,
        "min(a, ...)",
        "Minimum of scalars, vectors, or matrices.",
    ),
    FunctionDoc::new(
        "max",
        Vector,
        "max(a, ...)",
        "Maximum of scalars, vectors, or matrices.",
    ),
    FunctionDoc::new("dot", Vector, "dot(u, v)", "Vector dot product."),
    FunctionDoc::new("cross", Vector, "cross(u, v)", "3D vector cross product."),
    FunctionDoc::new(
        "cross_product",
        Vector,
        "cross_product(u, v)",
        "3D vector cross product.",
    ),
    FunctionDoc::new(
        "crossprod",
        Vector,
        "crossprod(u, v)",
        "3D vector cross product.",
    ),
    FunctionDoc::new(
        "values",
        Array,
        "values(r)",
        "Materialise a range as a vector.",
    ),
    FunctionDoc::new("rows", Array, "rows(M)", "Number of rows in an array."),
    FunctionDoc::new("cols", Array, "cols(M)", "Number of columns in an array."),
    FunctionDoc::new(
        "length",
        Array,
        "length(v)",
        "Number of elements in a vector or range.",
    ),
    FunctionDoc::new(
        "last",
        Array,
        "last(v)",
        "Index of the last element using ORIGIN.",
    ),
    FunctionDoc::new(
        "matrix",
        Matrix,
        "matrix(m, n, f)",
        "Construct a matrix from an index function.",
    ),
    FunctionDoc::new(
        "identity",
        Matrix,
        "identity(n)",
        "Identity matrix of size n.",
    ),
    FunctionDoc::new("diag", Matrix, "diag(v)", "Diagonal matrix from a vector."),
    FunctionDoc::new(
        "submatrix",
        Matrix,
        "submatrix(M, ir, jr, ic, jc)",
        "Extract a submatrix.",
    ),
    FunctionDoc::new(
        "augment",
        Matrix,
        "augment(A, B, ...)",
        "Join matrices side by side.",
    ),
    FunctionDoc::new(
        "stack",
        Matrix,
        "stack(A, B, ...)",
        "Stack matrices vertically.",
    ),
    FunctionDoc::new(
        "reverse",
        Matrix,
        "reverse(v)",
        "Reverse array element order.",
    ),
    FunctionDoc::new("transpose", Matrix, "transpose(M)", "Matrix transpose."),
    FunctionDoc::new("det", Matrix, "det(M)", "Matrix determinant."),
    FunctionDoc::new(
        "determinant",
        Matrix,
        "determinant(M)",
        "Matrix determinant.",
    ),
    FunctionDoc::new("inverse", Matrix, "inverse(M)", "Matrix inverse."),
    FunctionDoc::new("inv", Matrix, "inv(M)", "Matrix inverse."),
    FunctionDoc::new("tr", Matrix, "tr(M)", "Matrix trace."),
    FunctionDoc::new("trace", Matrix, "trace(M)", "Matrix trace."),
    FunctionDoc::new("rank", Matrix, "rank(M)", "Matrix rank."),
    FunctionDoc::new("rref", Matrix, "rref(M)", "Reduced row echelon form."),
    FunctionDoc::new("norm1", Matrix, "norm1(M)", "1-norm of a matrix."),
    FunctionDoc::new("norm2", Matrix, "norm2(M)", "2-norm of a matrix."),
    FunctionDoc::new("norme", Matrix, "norme(M)", "Euclidean/Frobenius norm."),
    FunctionDoc::new("normi", Matrix, "normi(M)", "Infinity norm of a matrix."),
    FunctionDoc::new("cond1", Matrix, "cond1(M)", "1-norm condition number."),
    FunctionDoc::new("cond2", Matrix, "cond2(M)", "2-norm condition number."),
    FunctionDoc::new("conde", Matrix, "conde(M)", "Euclidean condition number."),
    FunctionDoc::new(
        "condi",
        Matrix,
        "condi(M)",
        "Infinity-norm condition number.",
    ),
    FunctionDoc::new("lsolve", Matrix, "lsolve(A, b)", "Solve a linear system."),
    FunctionDoc::new("lu", Matrix, "lu(M)", "LU factorization."),
    FunctionDoc::new("qr", Matrix, "qr(M)", "QR factorization."),
    FunctionDoc::new("cholesky", Matrix, "cholesky(M)", "Cholesky factorization."),
    FunctionDoc::new("svd", Matrix, "svd(M)", "Singular value decomposition."),
    FunctionDoc::new("svds", Matrix, "svds(M)", "Singular values."),
    FunctionDoc::new(
        "geninv",
        Matrix,
        "geninv(M)",
        "Generalized (Moore-Penrose) inverse.",
    ),
    FunctionDoc::new("eigenvals", Matrix, "eigenvals(M)", "Matrix eigenvalues."),
    FunctionDoc::new("eigenvecs", Matrix, "eigenvecs(M)", "Matrix eigenvectors."),
    FunctionDoc::new(
        "eigenvec",
        Matrix,
        "eigenvec(M, lambda)",
        "Eigenvector for an eigenvalue.",
    ),
    FunctionDoc::new("matrow", Matrix, "matrow(M, i)", "Extract a matrix row."),
    FunctionDoc::new("row", Matrix, "row(M, i)", "Extract a matrix row."),
    FunctionDoc::new("matcol", Matrix, "matcol(M, j)", "Extract a matrix column."),
    FunctionDoc::new("col", Matrix, "col(M, j)", "Extract a matrix column."),
    FunctionDoc::new("column", Matrix, "column(M, j)", "Extract a matrix column."),
    FunctionDoc::new(
        "matrix_transpose",
        Matrix,
        "matrix_transpose(M)",
        "Matrix transpose alias.",
    ),
    FunctionDoc::new(
        "transpose_op",
        Matrix,
        "transpose(M)",
        "Matrix transpose operator alias.",
    ),
    FunctionDoc::new(
        "ᵀ",
        Matrix,
        "transpose(M)",
        "Matrix transpose operator alias.",
    ),
    FunctionDoc::new(
        "row_selector",
        Matrix,
        "row(M, i)",
        "Matrix row selector alias.",
    ),
    FunctionDoc::new(
        "matrix_row",
        Matrix,
        "row(M, i)",
        "Matrix row selector alias.",
    ),
    FunctionDoc::new(
        "matrixrow",
        Matrix,
        "row(M, i)",
        "Matrix row selector alias.",
    ),
    FunctionDoc::new(
        "op_matrow",
        Matrix,
        "row(M, i)",
        "Matrix row selector alias.",
    ),
    FunctionDoc::new(
        "column_selector",
        Matrix,
        "col(M, j)",
        "Matrix column selector alias.",
    ),
    FunctionDoc::new(
        "matrix_column",
        Matrix,
        "col(M, j)",
        "Matrix column selector alias.",
    ),
    FunctionDoc::new(
        "matrixcol",
        Matrix,
        "col(M, j)",
        "Matrix column selector alias.",
    ),
    FunctionDoc::new(
        "op_matcol",
        Matrix,
        "col(M, j)",
        "Matrix column selector alias.",
    ),
    FunctionDoc::new(
        "matrix_inverse",
        Matrix,
        "inverse(M)",
        "Matrix inverse alias.",
    ),
    FunctionDoc::new(
        "m_inv",
        Matrix,
        "inverse(M)",
        "Matrix inverse operator alias.",
    ),
    FunctionDoc::new(
        "op_inverse",
        Matrix,
        "inverse(M)",
        "Matrix inverse operator alias.",
    ),
    FunctionDoc::new(
        "op_det",
        Matrix,
        "det(M)",
        "Matrix determinant operator alias.",
    ),
    FunctionDoc::new(
        "op_cross",
        Vector,
        "cross(u, v)",
        "Vector cross product operator alias.",
    ),
    FunctionDoc::new(
        "×",
        Vector,
        "cross(u, v)",
        "Vector cross product operator alias.",
    ),
    FunctionDoc::new(
        "op_transpose",
        Matrix,
        "transpose(M)",
        "Matrix transpose operator alias.",
    ),
    FunctionDoc::new(
        "op_factorial",
        Arithmetic,
        "factor(n)",
        "Factorial operator alias.",
    ),
    FunctionDoc::new("!", Arithmetic, "factor(n)", "Factorial operator alias."),
    FunctionDoc::new(
        "op_percent",
        Arithmetic,
        "percent(x)",
        "Percent operator alias.",
    ),
    FunctionDoc::new("%", Arithmetic, "percent(x)", "Percent operator alias."),
    FunctionDoc::new("op_xor", Logic, "xor(a, b)", "Exclusive OR operator alias."),
    FunctionDoc::new("⊕", Logic, "xor(a, b)", "Exclusive OR operator alias."),
    FunctionDoc::new(
        "∈",
        Logic,
        "element_of(x, set)",
        "Set membership operator alias.",
    ),
    FunctionDoc::new("∑", Vector, "sigmasum(v)", "Summation operator alias."),
    FunctionDoc::new(
        "op_sigmasum",
        Vector,
        "sigmasum(v)",
        "Summation operator alias.",
    ),
    FunctionDoc::new("∏", Vector, "sigmaproduct(v)", "Product operator alias."),
    FunctionDoc::new(
        "op_sigmaproduct",
        Vector,
        "sigmaproduct(v)",
        "Product operator alias.",
    ),
    FunctionDoc::new(
        "sort",
        Lookup,
        "sort(v)",
        "Sort a vector in ascending order.",
    ),
    FunctionDoc::new(
        "csort",
        Lookup,
        "csort(M, j)",
        "Sort matrix rows by a column.",
    ),
    FunctionDoc::new(
        "rsort",
        Lookup,
        "rsort(M, i)",
        "Sort matrix columns by a row.",
    ),
    FunctionDoc::new("match", Lookup, "match(x, v)", "Find a value in an array."),
    FunctionDoc::new(
        "lookup",
        Lookup,
        "lookup(x, A, B)",
        "Look up a value in a lookup table.",
    ),
    FunctionDoc::new("vlookup", Lookup, "vlookup(x, A, B)", "Vertical lookup."),
    FunctionDoc::new("hlookup", Lookup, "hlookup(x, A, B)", "Horizontal lookup."),
    FunctionDoc::new(
        "vhlookup",
        Lookup,
        "vhlookup(x, A, B)",
        "Vector/horizontal lookup.",
    ),
    FunctionDoc::new("xor", Logic, "xor(a, b)", "Exclusive OR of two booleans."),
    FunctionDoc::new(
        "element_of",
        Logic,
        "element_of(x, set)",
        "Membership test for a numeric set.",
    ),
    FunctionDoc::new(
        "is_element_of",
        Logic,
        "is_element_of(x, set)",
        "Membership test for a numeric set.",
    ),
    FunctionDoc::new(
        "elementof",
        Logic,
        "elementof(x, set)",
        "Membership test for a numeric set.",
    ),
    FunctionDoc::new(
        "vectorize",
        Operator,
        "vectorize(expr)",
        "Evaluate an expression element-wise.",
    ),
    FunctionDoc::new(
        "CreateMesh",
        Vector,
        "CreateMesh(f, [u0, u1, v0, v1, n, m])",
        "Build a 3D surface mesh from f(u, v) or three coordinate functions.",
    ),
    FunctionDoc::new(
        "CreateSpace",
        Vector,
        "CreateSpace(f, [t0, t1, n])",
        "Build a 3D parametric curve from f(t) or three coordinate functions.",
    ),
];
