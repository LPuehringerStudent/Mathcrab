//! Shared test helpers for WP-30 integration tests.

#![allow(dead_code)]

use mathcrab_symbolic::{
    BuiltinFunction, Constant, ExactRational, NoCancel, SymbolicContext, SymbolicExpr,
    SymbolicFunction, evaluate_f64, parse_symbolic, render_canonical,
};

/// Parse canonical expression text or panic with the parser diagnostic.
pub fn parse(input: &str) -> SymbolicExpr {
    parse_symbolic(input).unwrap_or_else(|error| panic!("parse '{input}' failed: {error}"))
}

/// Render an expression canonically.
pub fn render(expr: &SymbolicExpr) -> String {
    render_canonical(expr)
}

/// Parse expected and actual and compare canonically.
pub fn assert_canonical(actual: &SymbolicExpr, expected: &str) {
    let expected_expr = parse(expected);
    assert_eq!(
        actual,
        &expected_expr,
        "expected '{}' but got '{}'",
        render_canonical(&expected_expr),
        render_canonical(actual)
    );
}

/// Evaluate a univariate expression with `variable = value` as `f64`.
pub fn eval_at(expr: &SymbolicExpr, variable: &str, value: f64) -> f64 {
    let context = SymbolicContext::default();
    let substituted = context
        .substitute(
            expr,
            &[(
                SymbolicExpr::symbol(variable),
                SymbolicExpr::approx(value).expect("finite sample"),
            )],
            &NoCancel,
        )
        .expect("substitution");
    evaluate_f64(&substituted).unwrap_or_else(|error| {
        panic!(
            "evaluate '{}' at {variable}={value}: {error}",
            render_canonical(expr)
        )
    })
}

/// Evaluate a univariate expression at two-variable sample.
pub fn eval_at2(expr: &SymbolicExpr, first: (&str, f64), second: (&str, f64)) -> f64 {
    let context = SymbolicContext::default();
    let substituted = context
        .substitute(
            expr,
            &[
                (
                    SymbolicExpr::symbol(first.0),
                    SymbolicExpr::approx(first.1).expect("finite sample"),
                ),
                (
                    SymbolicExpr::symbol(second.0),
                    SymbolicExpr::approx(second.1).expect("finite sample"),
                ),
            ],
            &NoCancel,
        )
        .expect("substitution");
    evaluate_f64(&substituted).unwrap_or_else(|error| {
        panic!(
            "evaluate '{}' at {:?}/{:?}: {error}",
            render_canonical(expr),
            first,
            second
        )
    })
}

/// Finite-difference derivative check at a point.
pub fn assert_derivative_numeric(
    original: &SymbolicExpr,
    derivative: &SymbolicExpr,
    variable: &str,
    at: f64,
) {
    let h = 1.0e-5;
    let forward = eval_at(original, variable, at + h);
    let backward = eval_at(original, variable, at - h);
    let numeric = (forward - backward) / (2.0 * h);
    let symbolic = eval_at(derivative, variable, at);
    let tolerance = 1.0e-4 * (1.0 + numeric.abs().max(symbolic.abs()));
    assert!(
        (numeric - symbolic).abs() <= tolerance,
        "derivative mismatch at {variable}={at}: numeric {numeric}, symbolic {symbolic}, expr {}",
        render_canonical(derivative)
    );
}

/// Composite Simpson integration of `f` on `[lower, upper]`.
pub fn simpson<F: Fn(f64) -> f64>(f: F, lower: f64, upper: f64, intervals: usize) -> f64 {
    assert!(intervals.is_multiple_of(2) && intervals > 0);
    let h = (upper - lower) / intervals as f64;
    let mut sum = f(lower) + f(upper);
    for index in 1..intervals {
        let x = lower + index as f64 * h;
        let weight = if index % 2 == 0 { 2.0 } else { 4.0 };
        sum += weight * f(x);
    }
    sum * h / 3.0
}

/// Tiny complex number for test-side numerical cross-checks.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Complex {
    pub re: f64,
    pub im: f64,
}

impl Complex {
    pub const fn new(re: f64, im: f64) -> Self {
        Self { re, im }
    }

    pub fn abs(self) -> f64 {
        self.re.hypot(self.im)
    }

    pub fn arg(self) -> f64 {
        self.im.atan2(self.re)
    }

    pub fn add(self, other: Self) -> Self {
        Self::new(self.re + other.re, self.im + other.im)
    }

    pub fn sub(self, other: Self) -> Self {
        Self::new(self.re - other.re, self.im - other.im)
    }

    pub fn mul(self, other: Self) -> Self {
        Self::new(
            self.re * other.re - self.im * other.im,
            self.re * other.im + self.im * other.re,
        )
    }

    pub fn div(self, other: Self) -> Self {
        let denominator = other.re * other.re + other.im * other.im;
        Self::new(
            (self.re * other.re + self.im * other.im) / denominator,
            (self.im * other.re - self.re * other.im) / denominator,
        )
    }

    pub fn scale(self, factor: f64) -> Self {
        Self::new(self.re * factor, self.im * factor)
    }

    pub fn exp(self) -> Self {
        let magnitude = self.re.exp();
        Self::new(magnitude * self.im.cos(), magnitude * self.im.sin())
    }

    pub fn ln(self) -> Self {
        Self::new(self.abs().ln(), self.arg())
    }

    pub fn sqrt(self) -> Self {
        let radius = self.abs().sqrt();
        let half_angle = self.arg() / 2.0;
        Self::new(radius * half_angle.cos(), radius * half_angle.sin())
    }

    pub fn cbrt(self) -> Self {
        if self.im.abs() < 1.0e-12 {
            return Self::new(self.re.cbrt(), 0.0);
        }
        let radius = self.abs().cbrt();
        let third = self.arg() / 3.0;
        Self::new(radius * third.cos(), radius * third.sin())
    }

    pub fn sin(self) -> Self {
        Self::new(
            self.re.sin() * self.im.cosh(),
            self.re.cos() * self.im.sinh(),
        )
    }

    pub fn cos(self) -> Self {
        Self::new(
            self.re.cos() * self.im.cosh(),
            -self.re.sin() * self.im.sinh(),
        )
    }

    pub fn sinh(self) -> Self {
        Self::new(
            self.re.sinh() * self.im.cos(),
            self.re.cosh() * self.im.sin(),
        )
    }

    pub fn cosh(self) -> Self {
        Self::new(
            self.re.cosh() * self.im.cos(),
            self.re.sinh() * self.im.sin(),
        )
    }

    pub fn tan(self) -> Self {
        self.sin().div(self.cos())
    }

    pub fn tanh(self) -> Self {
        self.sinh().div(self.cosh())
    }

    pub fn pow_int(self, exponent: i64) -> Self {
        if exponent == 0 {
            return Self::new(1.0, 0.0);
        }
        let negative = exponent < 0;
        let mut magnitude = exponent.unsigned_abs();
        let mut result = Self::new(1.0, 0.0);
        let mut base = if negative {
            Self::new(1.0, 0.0).div(self)
        } else {
            self
        };
        while magnitude > 0 {
            if magnitude & 1 == 1 {
                result = result.mul(base);
            }
            magnitude >>= 1;
            if magnitude > 0 {
                base = base.mul(base);
            }
        }
        result
    }

    pub fn close(self, other: Self, tolerance: f64) -> bool {
        (self.re - other.re).abs() <= tolerance && (self.im - other.im).abs() <= tolerance
    }
}

/// Evaluate a symbolic expression as a complex number at one real sample point.
pub fn eval_complex(expr: &SymbolicExpr, variable: &str, value: f64) -> Complex {
    match expr {
        SymbolicExpr::Exact(exact) => Complex::new(exact.to_f64().expect("exact"), 0.0),
        SymbolicExpr::Approx(approx) => Complex::new(approx.value(), 0.0),
        SymbolicExpr::Constant(Constant::Pi) => Complex::new(std::f64::consts::PI, 0.0),
        SymbolicExpr::Constant(Constant::E) => Complex::new(std::f64::consts::E, 0.0),
        SymbolicExpr::Constant(Constant::ImaginaryUnit) => Complex::new(0.0, 1.0),
        SymbolicExpr::Symbol(symbol) if symbol.as_str() == variable => Complex::new(value, 0.0),
        SymbolicExpr::Symbol(symbol) => Complex::new(symbol.as_str().len() as f64, 0.0),
        SymbolicExpr::Add(terms) => {
            let mut sum = Complex::new(0.0, 0.0);
            for term in terms {
                sum = sum.add(eval_complex(term, variable, value));
            }
            sum
        }
        SymbolicExpr::Mul(factors) => {
            let mut product = Complex::new(1.0, 0.0);
            for factor in factors {
                product = product.mul(eval_complex(factor, variable, value));
            }
            product
        }
        SymbolicExpr::Pow { base, exponent } => {
            let base_value = eval_complex(base, variable, value);
            let exponent_value = eval_complex(exponent, variable, value);
            if exponent_value.im.abs() < 1.0e-12 {
                let exponent_f64 = exponent_value.re;
                if (exponent_f64 - exponent_f64.round()).abs() < 1.0e-12 {
                    base_value.pow_int(exponent_f64.round() as i64)
                } else if exponent_f64 == 0.5 {
                    base_value.sqrt()
                } else if (exponent_f64 - 1.0 / 3.0).abs() < 1.0e-12 {
                    base_value.cbrt()
                } else {
                    exponent_value.mul(base_value.ln()).exp()
                }
            } else {
                exponent_value.mul(base_value.ln()).exp()
            }
        }
        SymbolicExpr::Call { function, args } => {
            let SymbolicFunction::Builtin(builtin) = function else {
                panic!("named function in numeric complex evaluation");
            };
            let values: Vec<Complex> = args
                .iter()
                .map(|arg| eval_complex(arg, variable, value))
                .collect();
            let first = values[0];
            match builtin {
                BuiltinFunction::Sin => first.sin(),
                BuiltinFunction::Cos => first.cos(),
                BuiltinFunction::Tan => first.tan(),
                BuiltinFunction::Cot => Complex::new(1.0, 0.0).div(first.tan()),
                BuiltinFunction::Sec => Complex::new(1.0, 0.0).div(first.cos()),
                BuiltinFunction::Csc => Complex::new(1.0, 0.0).div(first.sin()),
                BuiltinFunction::Sinh => first.sinh(),
                BuiltinFunction::Cosh => first.cosh(),
                BuiltinFunction::Tanh => first.tanh(),
                BuiltinFunction::Exp => first.exp(),
                BuiltinFunction::Ln => first.ln(),
                BuiltinFunction::Log10 => first.ln().scale(1.0 / std::f64::consts::LN_10),
                BuiltinFunction::Log2 => first.ln().scale(1.0 / std::f64::consts::LN_2),
                BuiltinFunction::Sqrt => first.sqrt(),
                BuiltinFunction::Cbrt => first.cbrt(),
                BuiltinFunction::Abs => Complex::new(first.abs(), 0.0),
                BuiltinFunction::Atan2 => Complex::new(first.re.atan2(values[1].re), 0.0),
                BuiltinFunction::Asin => {
                    let one = Complex::new(1.0, 0.0);
                    let inner = Complex::new(0.0, 1.0)
                        .mul(first)
                        .add(one.sub(first.mul(first)).sqrt());
                    Complex::new(0.0, -1.0).mul(inner.ln())
                }
                BuiltinFunction::Acos => {
                    let asin = {
                        let one = Complex::new(1.0, 0.0);
                        let inner = Complex::new(0.0, 1.0)
                            .mul(first)
                            .add(one.sub(first.mul(first)).sqrt());
                        Complex::new(0.0, -1.0).mul(inner.ln())
                    };
                    Complex::new(std::f64::consts::FRAC_PI_2, 0.0).sub(asin)
                }
                BuiltinFunction::Atan => {
                    let i = Complex::new(0.0, 1.0);
                    let ix = i.mul(first);
                    let one = Complex::new(1.0, 0.0);
                    let diff = one.sub(ix).ln().sub(one.add(ix).ln());
                    i.scale(0.5).mul(diff)
                }
                BuiltinFunction::Asinh => {
                    let one = Complex::new(1.0, 0.0);
                    first.add(one.add(first.mul(first)).sqrt()).ln()
                }
                BuiltinFunction::Acosh => {
                    let one = Complex::new(1.0, 0.0);
                    first.add(first.mul(first).sub(one).sqrt()).ln()
                }
                BuiltinFunction::Atanh => {
                    let one = Complex::new(1.0, 0.0);
                    one.add(first).ln().sub(one.sub(first).ln()).scale(0.5)
                }
                BuiltinFunction::Sign => {
                    Complex::new(if first.re >= 0.0 { 1.0 } else { -1.0 }, 0.0)
                }
                BuiltinFunction::Floor => Complex::new(first.re.floor(), 0.0),
                BuiltinFunction::Ceil => Complex::new(first.re.ceil(), 0.0),
                BuiltinFunction::Heaviside => Complex::new(
                    if first.re > 0.0 {
                        1.0
                    } else if first.re < 0.0 {
                        0.0
                    } else {
                        0.5
                    },
                    0.0,
                ),
                BuiltinFunction::Dirac => {
                    assert!(first.re != 0.0, "the delta function has no value at 0");
                    Complex::new(0.0, 0.0)
                }
                BuiltinFunction::Kronecker => Complex::new(
                    if first.sub(values[1]).abs() < 1e-12 {
                        1.0
                    } else {
                        0.0
                    },
                    0.0,
                ),
            }
        }
        SymbolicExpr::Quantity { magnitude, .. } => eval_complex(magnitude, variable, value),
    }
}

/// Assert two complex numbers match within tolerance.
pub fn assert_complex_close(actual: Complex, expected: Complex, tolerance: f64) {
    assert!(
        actual.close(expected, tolerance),
        "expected {expected:?}, got {actual:?} (tolerance {tolerance})"
    );
}

/// Convenience: exact rational from integers.
pub fn rational(numerator: i128, denominator: i128) -> ExactRational {
    ExactRational::new(numerator, denominator).expect("valid rational")
}
