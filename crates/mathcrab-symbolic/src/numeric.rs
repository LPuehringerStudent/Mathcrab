//! Backend-neutral exact-to-float bridge and constant numeric evaluation.

use crate::error::{DomainError, SymbolicError};
use crate::exact::ExactRational;
use crate::expr::{BuiltinFunction, Constant, Symbol, SymbolicExpr, SymbolicFunction};

/// Backend boundary for adapters that convert symbolic values to runtime
/// numeric values. Implemented by a later integration crate.
pub trait NumericBackend {
    /// Backend value type.
    type Value;
    /// Backend error type.
    type Error;

    /// Convert an exact rational.
    fn exact(&mut self, value: ExactRational) -> Result<Self::Value, Self::Error>;
    /// Convert an approximate `f64`.
    fn approx(&mut self, value: f64) -> Result<Self::Value, Self::Error>;
    /// Convert an exact constant.
    fn constant(&mut self, constant: Constant) -> Result<Self::Value, Self::Error>;
    /// Resolve a free symbol.
    fn symbol(&mut self, symbol: &Symbol) -> Result<Self::Value, Self::Error>;
    /// Add two values.
    fn add(&mut self, lhs: Self::Value, rhs: Self::Value) -> Result<Self::Value, Self::Error>;
    /// Subtract two values.
    fn sub(&mut self, lhs: Self::Value, rhs: Self::Value) -> Result<Self::Value, Self::Error>;
    /// Multiply two values.
    fn mul(&mut self, lhs: Self::Value, rhs: Self::Value) -> Result<Self::Value, Self::Error>;
    /// Divide two values.
    fn div(&mut self, lhs: Self::Value, rhs: Self::Value) -> Result<Self::Value, Self::Error>;
    /// Raise a value to a power.
    fn pow(&mut self, base: Self::Value, exponent: Self::Value)
    -> Result<Self::Value, Self::Error>;
    /// Call a builtin or named function.
    fn call(
        &mut self,
        function: &SymbolicFunction,
        args: Vec<Self::Value>,
    ) -> Result<Self::Value, Self::Error>;
}

/// Evaluate a constant-only expression as `f64`.
///
/// Symbols, named functions, quantities and the imaginary unit are rejected.
pub fn evaluate_f64(expr: &SymbolicExpr) -> Result<f64, SymbolicError> {
    evaluate_f64_inner(expr, 1)
}

fn evaluate_f64_inner(expr: &SymbolicExpr, depth: usize) -> Result<f64, SymbolicError> {
    if depth > 256 {
        return Err(SymbolicError::LimitExceeded {
            kind: crate::error::LimitKind::Depth,
            observed: depth as u64,
            allowed: 256,
        });
    }
    match expr {
        SymbolicExpr::Exact(value) => value.to_f64(),
        SymbolicExpr::Approx(value) => Ok(value.value()),
        SymbolicExpr::Constant(Constant::Pi) => Ok(std::f64::consts::PI),
        SymbolicExpr::Constant(Constant::E) => Ok(std::f64::consts::E),
        SymbolicExpr::Constant(Constant::ImaginaryUnit) => Err(SymbolicError::Unsupported {
            operation: "evaluate_f64",
            reason: "the imaginary unit cannot be represented as a real f64".into(),
        }),
        SymbolicExpr::Symbol(symbol) => Err(SymbolicError::Unsupported {
            operation: "evaluate_f64",
            reason: format!("free symbol '{symbol}' cannot be evaluated numerically"),
        }),
        SymbolicExpr::Quantity { .. } => Err(SymbolicError::Unsupported {
            operation: "evaluate_f64",
            reason: "dimensioned quantity cannot be evaluated as a scalar".into(),
        }),
        SymbolicExpr::Add(terms) => {
            let mut sum = 0.0f64;
            for term in terms {
                sum += evaluate_f64_inner(term, depth + 1)?;
            }
            finite_f64(sum)
        }
        SymbolicExpr::Mul(factors) => {
            let mut product = 1.0f64;
            for factor in factors {
                product *= evaluate_f64_inner(factor, depth + 1)?;
            }
            finite_f64(product)
        }
        SymbolicExpr::Pow { base, exponent } => {
            let base = evaluate_f64_inner(base, depth + 1)?;
            let exponent = evaluate_f64_inner(exponent, depth + 1)?;
            if base == 0.0 && exponent < 0.0 {
                return Err(SymbolicError::Domain(DomainError::DivisionByZero));
            }
            finite_f64(base.powf(exponent))
        }
        SymbolicExpr::Call { function, args } => {
            let SymbolicFunction::Builtin(builtin) = function else {
                return Err(SymbolicError::Unsupported {
                    operation: "evaluate_f64",
                    reason: "named functions cannot be evaluated numerically".into(),
                });
            };
            let mut values = Vec::with_capacity(args.len());
            for arg in args {
                values.push(evaluate_f64_inner(arg, depth + 1)?);
            }
            evaluate_builtin_f64(*builtin, &values)
        }
    }
}

fn finite_f64(value: f64) -> Result<f64, SymbolicError> {
    if value.is_finite() {
        Ok(if value == 0.0 { 0.0 } else { value })
    } else {
        Err(SymbolicError::Domain(DomainError::NonFiniteApprox))
    }
}

fn evaluate_builtin_f64(builtin: BuiltinFunction, args: &[f64]) -> Result<f64, SymbolicError> {
    if !builtin.accepts(args.len()) {
        return Err(SymbolicError::InvalidInput {
            message: format!(
                "function '{builtin}' expects {} argument(s), found {}",
                builtin.arity(),
                args.len()
            ),
        });
    }
    let first = args[0];
    let result = match builtin {
        BuiltinFunction::Sin => first.sin(),
        BuiltinFunction::Cos => first.cos(),
        BuiltinFunction::Tan => first.tan(),
        BuiltinFunction::Cot => 1.0 / first.tan(),
        BuiltinFunction::Sec => 1.0 / first.cos(),
        BuiltinFunction::Csc => 1.0 / first.sin(),
        BuiltinFunction::Asin => first.asin(),
        BuiltinFunction::Acos => first.acos(),
        BuiltinFunction::Atan => first.atan(),
        BuiltinFunction::Atan2 => first.atan2(args[1]),
        BuiltinFunction::Sinh => first.sinh(),
        BuiltinFunction::Cosh => first.cosh(),
        BuiltinFunction::Tanh => first.tanh(),
        BuiltinFunction::Asinh => first.asinh(),
        BuiltinFunction::Acosh => first.acosh(),
        BuiltinFunction::Atanh => first.atanh(),
        BuiltinFunction::Exp => first.exp(),
        BuiltinFunction::Ln => {
            if first <= 0.0 {
                return Err(SymbolicError::Domain(DomainError::FunctionDomain {
                    function: builtin,
                }));
            }
            first.ln()
        }
        BuiltinFunction::Log10 => {
            if first <= 0.0 {
                return Err(SymbolicError::Domain(DomainError::FunctionDomain {
                    function: builtin,
                }));
            }
            first.log10()
        }
        BuiltinFunction::Log2 => {
            if first <= 0.0 {
                return Err(SymbolicError::Domain(DomainError::FunctionDomain {
                    function: builtin,
                }));
            }
            first.log2()
        }
        BuiltinFunction::Sqrt => {
            if first < 0.0 {
                return Err(SymbolicError::Domain(DomainError::FunctionDomain {
                    function: builtin,
                }));
            }
            first.sqrt()
        }
        BuiltinFunction::Cbrt => first.cbrt(),
        BuiltinFunction::Abs => first.abs(),
        BuiltinFunction::Sign => {
            if first > 0.0 {
                1.0
            } else if first < 0.0 {
                -1.0
            } else {
                0.0
            }
        }
        BuiltinFunction::Floor => first.floor(),
        BuiltinFunction::Ceil => first.ceil(),
        BuiltinFunction::Heaviside => {
            if first == 0.0 {
                0.5
            } else {
                f64::from(u8::from(first > 0.0))
            }
        }
        BuiltinFunction::Dirac => {
            if args[args.len() - 1] == 0.0 {
                return Err(SymbolicError::Domain(DomainError::FunctionDomain {
                    function: builtin,
                }));
            }
            0.0
        }
        BuiltinFunction::Kronecker => f64::from(u8::from(first == args[1])),
    };
    if result.is_nan() {
        Err(SymbolicError::Domain(DomainError::FunctionDomain {
            function: builtin,
        }))
    } else {
        finite_f64(result)
    }
}

/// Round a finite `f64` to a number of significant decimal digits using a
/// deterministic locale-independent scientific formatter.
pub fn round_significant(value: f64, digits: u32) -> Result<f64, SymbolicError> {
    if digits == 0 || digits > 1000 {
        return Err(SymbolicError::InvalidInput {
            message: format!("float digits must be between 1 and 1000, found {digits}"),
        });
    }
    if !value.is_finite() {
        return Err(SymbolicError::Domain(DomainError::NonFiniteApprox));
    }
    if value == 0.0 {
        return Ok(0.0);
    }
    let precision = (digits.saturating_sub(1)) as usize;
    let formatted = format!("{value:.*e}", precision);
    let rounded = formatted
        .parse::<f64>()
        .map_err(|_| SymbolicError::Domain(DomainError::NonFiniteApprox))?;
    finite_f64(rounded)
}
