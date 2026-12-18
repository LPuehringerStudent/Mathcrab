//! Evaluation of expressions against an environment of definitions.

use std::collections::HashMap;
use std::f64::consts::{E, PI};

use mathcrab_units::{Dimension, Quantity, UnitError, UnitScale, lookup_unit_info};

use crate::ast::{BinOp, Expr, LogicalOp, Statement};
pub use crate::error::{EvalError, ValueError};
use crate::numeric::{
    Number, RoundMode, checked_atan2, checked_rem, checked_round, polar_components, real_sign,
};
use crate::ops::{compare_values, logical_not, sentinel_single};
use crate::value::{QuantityValue, Value, ValueKind};

/// Variables defined so far. Worksheets are evaluated top-to-bottom,
/// left-to-right, so a region only sees definitions above it.
#[derive(Debug, Default, Clone)]
pub struct Environment {
    vars: HashMap<String, Value>,
}

impl Environment {
    /// Create an empty environment.
    pub fn new() -> Self {
        Self::default()
    }

    /// Execute a statement. Definitions insert eagerly and return the value.
    pub fn exec(&mut self, stmt: &Statement) -> Result<Value, ValueError> {
        match stmt {
            Statement::Define { name, expr } => {
                let value = self.eval(expr)?;
                self.vars.insert(name.clone(), value.clone());
                Ok(value)
            }
            Statement::Evaluate(expr) => self.eval(expr),
        }
    }

    /// Evaluate an expression without mutating the environment.
    pub fn eval(&self, expr: &Expr) -> Result<Value, ValueError> {
        match expr {
            Expr::Number(n) => Number::real(*n).map(Value::Number),
            Expr::Bool(flag) => Ok(Value::Bool(*flag)),
            Expr::String(text) => Ok(Value::String(text.clone())),
            Expr::AffineQuantity { value, unit } => eval_affine_literal(*value, unit),
            Expr::Ident(name) => self.lookup_ident(name),
            Expr::Neg(inner) => self.eval(inner)?.checked_neg(),
            Expr::Not(inner) => {
                let value = self.eval(inner)?;
                logical_not(&value)
            }
            Expr::Call { name, args } => self.eval_call(name, args),
            Expr::Binary { op, lhs, rhs } => {
                let left = self.eval(lhs)?;
                let right = self.eval(rhs)?;
                match op {
                    BinOp::Add => left.checked_add(&right),
                    BinOp::Sub => left.checked_sub(&right),
                    BinOp::Mul => left.checked_mul(&right),
                    BinOp::Div => left.checked_div(&right),
                    BinOp::Pow => left.checked_pow(&right),
                }
            }
            Expr::Compare { op, lhs, rhs } => {
                let left = self.eval(lhs)?;
                let right = self.eval(rhs)?;
                compare_values(*op, &left, &right)
            }
            Expr::Logical { op, lhs, rhs } => self.eval_logical(*op, lhs, rhs),
        }
    }

    /// Compatibility adapter: execute a statement and convert to a legacy
    /// linear real [`Quantity`].
    pub fn exec_quantity(&mut self, stmt: &Statement) -> Result<Quantity, ValueError> {
        let value = self.exec(stmt)?;
        value_to_quantity(&value)
    }

    /// Compatibility adapter: evaluate an expression and convert to a legacy
    /// linear real [`Quantity`].
    pub fn eval_quantity(&self, expr: &Expr) -> Result<Quantity, ValueError> {
        let value = self.eval(expr)?;
        value_to_quantity(&value)
    }

    /// Look up a variable by name.
    pub fn get(&self, name: &str) -> Option<&Value> {
        self.vars.get(name)
    }

    /// Bind a value directly (used by hosts and worksheet adapters).
    pub fn define(&mut self, name: impl Into<String>, value: Value) {
        self.vars.insert(name.into(), value);
    }

    fn lookup_ident(&self, name: &str) -> Result<Value, ValueError> {
        if let Some(value) = self.vars.get(name) {
            return Ok(value.clone());
        }
        match name {
            "pi" | "π" => return Number::real(PI).map(Value::Number),
            "e" => return Number::real(E).map(Value::Number),
            "i" | "j" => return Number::complex(0.0, 1.0).map(Value::Number),
            _ => {}
        }
        if let Some(info) = lookup_unit_info(name) {
            if info.scale.is_affine() {
                return Err(ValueError::InvalidArgument(
                    "affine unit requires a temperature value".into(),
                ));
            }
            let factor = info.scale.scale_factor();
            if info.dim.is_dimensionless() {
                return Number::real(factor).map(Value::Number);
            }
            return Value::quantity(Number::real(factor)?, info.dim, Some(name.to_string()));
        }
        Err(ValueError::UndefinedVariable(name.to_string()))
    }

    fn eval_logical(&self, op: LogicalOp, lhs: &Expr, rhs: &Expr) -> Result<Value, ValueError> {
        let left = self.eval(lhs)?;
        if let Some(sentinel) = sentinel_single(&left) {
            return Ok(sentinel);
        }
        let left_bool = match left {
            Value::Bool(flag) => flag,
            other => {
                return Err(ValueError::TypeMismatch {
                    expected: "a boolean",
                    found: other.kind(),
                });
            }
        };
        match op {
            LogicalOp::And if !left_bool => return Ok(Value::Bool(false)),
            LogicalOp::Or if left_bool => return Ok(Value::Bool(true)),
            _ => {}
        }
        let right = self.eval(rhs)?;
        if let Some(sentinel) = sentinel_single(&right) {
            return Ok(sentinel);
        }
        match right {
            Value::Bool(flag) => Ok(Value::Bool(flag)),
            other => Err(ValueError::TypeMismatch {
                expected: "a boolean",
                found: other.kind(),
            }),
        }
    }

    fn eval_call(&self, name: &str, args: &[Expr]) -> Result<Value, ValueError> {
        let lowered = name.to_ascii_lowercase();
        if lowered == "if" {
            return self.eval_if(args);
        }
        if let Some(bound) = self.vars.get(name) {
            if let Some(sentinel) = sentinel_single(bound) {
                return Ok(sentinel);
            }
            return match bound {
                Value::Function(_) => Err(ValueError::InvalidArgument(
                    "user-defined functions are implemented in a later work package".into(),
                )),
                other => Err(ValueError::TypeMismatch {
                    expected: "a function",
                    found: other.kind(),
                }),
            };
        }

        let mut values = Vec::with_capacity(args.len());
        let mut first_error: Option<Value> = None;
        let mut has_undefined = false;
        for arg in args {
            let value = self.eval(arg)?;
            match &value {
                Value::Error(_) => {
                    if first_error.is_none() {
                        first_error = Some(value.clone());
                    }
                }
                Value::Undefined => has_undefined = true,
                _ => {}
            }
            values.push(value);
        }
        if let Some(error) = first_error {
            return Ok(error);
        }
        if has_undefined {
            return Ok(Value::Undefined);
        }
        self.dispatch_builtin(name, &lowered, &values)
    }

    fn eval_if(&self, args: &[Expr]) -> Result<Value, ValueError> {
        if args.len() != 3 {
            return Err(wrong_arity("if", "3", args.len()));
        }
        let condition = self.eval(&args[0])?;
        if let Some(sentinel) = sentinel_single(&condition) {
            return Ok(sentinel);
        }
        let flag = match condition {
            Value::Bool(flag) => flag,
            other => {
                return Err(ValueError::TypeMismatch {
                    expected: "a boolean",
                    found: other.kind(),
                });
            }
        };
        if flag {
            self.eval(&args[1])
        } else {
            self.eval(&args[2])
        }
    }

    fn dispatch_builtin(
        &self,
        original: &str,
        name: &str,
        args: &[Value],
    ) -> Result<Value, ValueError> {
        match name {
            "sin" => unary_number(name, args, Number::sin),
            "cos" => unary_number(name, args, Number::cos),
            "tan" => unary_number(name, args, Number::tan),
            "asin" => unary_number(name, args, Number::asin),
            "acos" => unary_number(name, args, Number::acos),
            "atan" => unary_number(name, args, Number::atan),
            "sinh" => unary_number(name, args, Number::sinh),
            "cosh" => unary_number(name, args, Number::cosh),
            "tanh" => unary_number(name, args, Number::tanh),
            "asinh" => unary_number(name, args, Number::asinh),
            "acosh" => unary_number(name, args, Number::acosh),
            "atanh" => unary_number(name, args, Number::atanh),
            "exp" => unary_number(name, args, Number::exp),
            "ln" => unary_number(name, args, Number::ln),
            "log" | "log10" => unary_number(name, args, Number::log10),
            "log2" => unary_number(name, args, Number::log2),
            "sqrt" => builtin_sqrt(args),
            "abs" => builtin_abs(args),
            "re" => builtin_re(args),
            "im" => builtin_im(args),
            "conj" | "conjugate" => builtin_conj(args),
            "arg" => builtin_arg(args),
            "polar" => builtin_polar(args),
            "to_unit" => builtin_to_unit(args),
            "ceil" => builtin_round(name, args, RoundMode::Ceil),
            "floor" => builtin_round(name, args, RoundMode::Floor),
            "round" => builtin_round(name, args, RoundMode::Round),
            "trunc" => builtin_round(name, args, RoundMode::Trunc),
            "sign" | "signum" => builtin_sign(name, args),
            "atan2" => builtin_atan2(args),
            "mod" => builtin_mod(args),
            "min" => builtin_minmax(name, args, false),
            "max" => builtin_minmax(name, args, true),
            _ => Err(ValueError::UnknownFunction(original.to_string())),
        }
    }
}

fn value_to_quantity(value: &Value) -> Result<Quantity, ValueError> {
    match value {
        Value::Number(Number::Real(x)) => Ok(Quantity::scalar(*x)),
        Value::Quantity(q) => q.as_quantity(),
        other => Err(ValueError::TypeMismatch {
            expected: "a real scalar or quantity",
            found: other.kind(),
        }),
    }
}

fn eval_affine_literal(value: f64, unit: &str) -> Result<Value, ValueError> {
    let info = lookup_unit_info(unit)
        .ok_or_else(|| ValueError::Unit(UnitError::UnknownUnit(unit.to_string())))?;
    let UnitScale::Affine { .. } = info.scale else {
        return Err(ValueError::InvalidArgument(format!(
            "unit {unit} is not an affine temperature scale"
        )));
    };
    if info.dim != Dimension::TEMPERATURE {
        return Err(ValueError::InvalidArgument(
            "affine units are only defined for temperature".into(),
        ));
    }
    let input = Number::real(value)?;
    let Number::Real(raw) = input else {
        return Err(ValueError::InvalidTemperatureOperation);
    };
    let si = Number::real(info.scale.to_si(raw))?;
    QuantityValue::new(si, info.dim, Some(unit.to_string())).map(Value::Quantity)
}

fn wrong_arity(name: &str, expected: &'static str, got: usize) -> ValueError {
    ValueError::WrongArity {
        name: name.to_string(),
        expected,
        got,
    }
}

fn one_arg<'a>(name: &str, args: &'a [Value]) -> Result<&'a Value, ValueError> {
    match args {
        [arg] => Ok(arg),
        _ => Err(wrong_arity(name, "1", args.len())),
    }
}

fn require_dimensionless_number(value: &Value) -> Result<Number, ValueError> {
    match value {
        Value::Number(number) => Ok(*number),
        Value::Quantity(_) => Err(ValueError::DimensionMismatch),
        other => Err(ValueError::TypeMismatch {
            expected: "a number",
            found: other.kind(),
        }),
    }
}

fn unary_number(
    name: &str,
    args: &[Value],
    operation: fn(Number) -> Result<Number, ValueError>,
) -> Result<Value, ValueError> {
    let value = one_arg(name, args)?;
    let number = require_dimensionless_number(value)?;
    operation(number).map(Value::Number)
}

fn builtin_sqrt(args: &[Value]) -> Result<Value, ValueError> {
    let value = one_arg("sqrt", args)?;
    match value {
        Value::Number(number) => number.sqrt().map(Value::Number),
        Value::Quantity(q) => {
            if q.is_point() {
                return Err(ValueError::InvalidTemperatureOperation);
            }
            let mut out = [0i8; 7];
            for (slot, exponent) in out.iter_mut().zip(q.dim.0) {
                if exponent % 2 != 0 {
                    return Err(ValueError::NonScalarExponent);
                }
                *slot = exponent / 2;
            }
            let result = q.value.sqrt()?;
            Value::quantity(result, Dimension(out), None)
        }
        other => Err(ValueError::TypeMismatch {
            expected: "a number or quantity",
            found: other.kind(),
        }),
    }
}

fn builtin_abs(args: &[Value]) -> Result<Value, ValueError> {
    let value = one_arg("abs", args)?;
    match value {
        Value::Number(number) => number.abs().map(Value::Number),
        Value::Quantity(q) => {
            if q.is_point() {
                return Err(ValueError::InvalidTemperatureOperation);
            }
            let magnitude = q.value.abs()?;
            Value::quantity(magnitude, q.dim, q.display.clone())
        }
        other => Err(ValueError::TypeMismatch {
            expected: "a number or quantity",
            found: other.kind(),
        }),
    }
}

fn builtin_re(args: &[Value]) -> Result<Value, ValueError> {
    let value = one_arg("re", args)?;
    match value {
        Value::Number(number) => Number::real(number.re()).map(Value::Number),
        Value::Quantity(q) => {
            let real = Number::real(q.value.re())?;
            QuantityValue::new(real, q.dim, q.display.clone()).map(Value::Quantity)
        }
        other => Err(ValueError::TypeMismatch {
            expected: "a number or quantity",
            found: other.kind(),
        }),
    }
}

fn builtin_im(args: &[Value]) -> Result<Value, ValueError> {
    let value = one_arg("im", args)?;
    match value {
        Value::Number(number) => Number::real(number.im()).map(Value::Number),
        Value::Quantity(q) => {
            if q.is_point() {
                return Err(ValueError::InvalidTemperatureOperation);
            }
            let imag = Number::real(q.value.im())?;
            Value::quantity(imag, q.dim, q.display.clone())
        }
        other => Err(ValueError::TypeMismatch {
            expected: "a number or quantity",
            found: other.kind(),
        }),
    }
}

fn builtin_conj(args: &[Value]) -> Result<Value, ValueError> {
    let value = one_arg("conj", args)?;
    match value {
        Value::Number(number) => Ok(Value::Number(number.conj())),
        Value::Quantity(q) => {
            if q.is_point() {
                return Ok(Value::Quantity(q.clone()));
            }
            Value::quantity(q.value.conj(), q.dim, q.display.clone())
        }
        other => Err(ValueError::TypeMismatch {
            expected: "a number or quantity",
            found: other.kind(),
        }),
    }
}

fn builtin_arg(args: &[Value]) -> Result<Value, ValueError> {
    let value = one_arg("arg", args)?;
    match value {
        Value::Number(number) => Number::real(number.arg()?).map(Value::Number),
        Value::Quantity(q) => Number::real(q.value.arg()?).map(Value::Number),
        other => Err(ValueError::TypeMismatch {
            expected: "a number or quantity",
            found: other.kind(),
        }),
    }
}

fn builtin_polar(args: &[Value]) -> Result<Value, ValueError> {
    if args.len() != 2 {
        return Err(wrong_arity("polar", "2", args.len()));
    }
    let theta = match &args[1] {
        Value::Number(Number::Real(theta)) => *theta,
        Value::Number(Number::Complex(_)) => {
            return Err(ValueError::TypeMismatch {
                expected: "a real number",
                found: ValueKind::Number,
            });
        }
        Value::Quantity(_) => return Err(ValueError::DimensionMismatch),
        other => {
            return Err(ValueError::TypeMismatch {
                expected: "a real number",
                found: other.kind(),
            });
        }
    };
    match &args[0] {
        Value::Number(Number::Real(radius)) => {
            let (re, im) = polar_components(*radius, theta)?;
            Number::complex(re, im).map(Value::Number)
        }
        Value::Number(Number::Complex(_)) => Err(ValueError::TypeMismatch {
            expected: "a real number",
            found: ValueKind::Number,
        }),
        Value::Quantity(q) => {
            if q.is_point() {
                return Err(ValueError::InvalidTemperatureOperation);
            }
            let Number::Real(radius) = q.value else {
                return Err(ValueError::TypeMismatch {
                    expected: "a real quantity",
                    found: ValueKind::Quantity,
                });
            };
            let (re, im) = polar_components(radius, theta)?;
            let value = Number::complex(re, im)?;
            Value::quantity(value, q.dim, q.display.clone())
        }
        other => Err(ValueError::TypeMismatch {
            expected: "a real number or quantity",
            found: other.kind(),
        }),
    }
}

fn builtin_to_unit(args: &[Value]) -> Result<Value, ValueError> {
    if args.len() != 2 {
        return Err(wrong_arity("to_unit", "2", args.len()));
    }
    let symbol = match &args[1] {
        Value::String(symbol) => symbol.clone(),
        other => {
            return Err(ValueError::TypeMismatch {
                expected: "a string",
                found: other.kind(),
            });
        }
    };
    let info = lookup_unit_info(&symbol)
        .ok_or_else(|| ValueError::Unit(UnitError::UnknownUnit(symbol.clone())))?;
    match &args[0] {
        Value::Quantity(q) => {
            if info.dim != q.dim {
                return Err(ValueError::DimensionMismatch);
            }
            if info.scale.is_affine() {
                if q.dim != Dimension::TEMPERATURE {
                    return Err(ValueError::InvalidArgument(
                        "affine units are only defined for temperature".into(),
                    ));
                }
                let Number::Real(si) = q.value else {
                    return Err(ValueError::TypeMismatch {
                        expected: "a real quantity",
                        found: ValueKind::Quantity,
                    });
                };
                let value = Number::real(si)?;
                QuantityValue::new(value, q.dim, Some(symbol)).map(Value::Quantity)
            } else {
                Value::quantity(q.value, q.dim, Some(symbol))
            }
        }
        Value::Number(number) => {
            if info.dim.is_dimensionless() {
                Ok(Value::Number(*number))
            } else {
                Err(ValueError::DimensionMismatch)
            }
        }
        other => Err(ValueError::TypeMismatch {
            expected: "a number or quantity",
            found: other.kind(),
        }),
    }
}

fn builtin_round(name: &str, args: &[Value], mode: RoundMode) -> Result<Value, ValueError> {
    let value = one_arg(name, args)?;
    let number = require_dimensionless_number(value)?;
    match number {
        Number::Real(x) => Number::real(checked_round(x, mode)?).map(Value::Number),
        Number::Complex(_) => Err(ValueError::TypeMismatch {
            expected: "a real number",
            found: ValueKind::Number,
        }),
    }
}

fn builtin_sign(name: &str, args: &[Value]) -> Result<Value, ValueError> {
    let value = one_arg(name, args)?;
    match value {
        Value::Number(Number::Real(x)) => Number::real(real_sign(*x)?).map(Value::Number),
        Value::Number(Number::Complex(_)) => Err(ValueError::TypeMismatch {
            expected: "a real number",
            found: ValueKind::Number,
        }),
        Value::Quantity(q) => match q.value {
            Number::Real(x) => Number::real(real_sign(x)?).map(Value::Number),
            Number::Complex(_) => Err(ValueError::TypeMismatch {
                expected: "a real quantity",
                found: ValueKind::Quantity,
            }),
        },
        other => Err(ValueError::TypeMismatch {
            expected: "a number or quantity",
            found: other.kind(),
        }),
    }
}

fn builtin_atan2(args: &[Value]) -> Result<Value, ValueError> {
    if args.len() != 2 {
        return Err(wrong_arity("atan2", "2", args.len()));
    }
    let angle = match (&args[0], &args[1]) {
        (Value::Number(Number::Real(y)), Value::Number(Number::Real(x))) => checked_atan2(*y, *x)?,
        (Value::Quantity(y), Value::Quantity(x)) => {
            if y.dim != x.dim {
                return Err(ValueError::DimensionMismatch);
            }
            let (Number::Real(yv), Number::Real(xv)) = (&y.value, &x.value) else {
                return Err(ValueError::TypeMismatch {
                    expected: "a real quantity",
                    found: ValueKind::Quantity,
                });
            };
            checked_atan2(*yv, *xv)?
        }
        (Value::Number(Number::Complex(_)), _) | (_, Value::Number(Number::Complex(_))) => {
            return Err(ValueError::TypeMismatch {
                expected: "a real number",
                found: ValueKind::Number,
            });
        }
        (Value::Quantity(q), _) if matches!(q.value, Number::Complex(_)) => {
            return Err(ValueError::TypeMismatch {
                expected: "a real quantity",
                found: ValueKind::Quantity,
            });
        }
        (_, Value::Quantity(q)) if matches!(q.value, Number::Complex(_)) => {
            return Err(ValueError::TypeMismatch {
                expected: "a real quantity",
                found: ValueKind::Quantity,
            });
        }
        (a, b)
            if matches!(a, Value::Number(_) | Value::Quantity(_))
                && matches!(b, Value::Number(_) | Value::Quantity(_)) =>
        {
            return Err(ValueError::DimensionMismatch);
        }
        (Value::Number(_) | Value::Quantity(_), b) => {
            return Err(ValueError::TypeMismatch {
                expected: "a number or quantity",
                found: b.kind(),
            });
        }
        (a, _) => {
            return Err(ValueError::TypeMismatch {
                expected: "a number or quantity",
                found: a.kind(),
            });
        }
    };
    Number::real(angle).map(Value::Number)
}

fn builtin_mod(args: &[Value]) -> Result<Value, ValueError> {
    if args.len() != 2 {
        return Err(wrong_arity("mod", "2", args.len()));
    }
    match (&args[0], &args[1]) {
        (Value::Number(Number::Real(a)), Value::Number(Number::Real(b))) => {
            Number::real(checked_rem(*a, *b)?).map(Value::Number)
        }
        (Value::Quantity(a), Value::Quantity(b)) => {
            if a.dim != b.dim {
                return Err(ValueError::DimensionMismatch);
            }
            let (Number::Real(av), Number::Real(bv)) = (&a.value, &b.value) else {
                return Err(ValueError::TypeMismatch {
                    expected: "a real quantity",
                    found: ValueKind::Quantity,
                });
            };
            let remainder = Number::real(checked_rem(*av, *bv)?)?;
            Value::quantity(remainder, a.dim, a.display.clone())
        }
        (Value::Number(Number::Complex(_)), _) | (_, Value::Number(Number::Complex(_))) => {
            Err(ValueError::TypeMismatch {
                expected: "a real number",
                found: ValueKind::Number,
            })
        }
        (Value::Quantity(a), _) if matches!(a.value, Number::Complex(_)) => {
            Err(ValueError::TypeMismatch {
                expected: "a real quantity",
                found: ValueKind::Quantity,
            })
        }
        (_, Value::Quantity(b)) if matches!(b.value, Number::Complex(_)) => {
            Err(ValueError::TypeMismatch {
                expected: "a real quantity",
                found: ValueKind::Quantity,
            })
        }
        (a, b)
            if matches!(a, Value::Number(_) | Value::Quantity(_))
                && matches!(b, Value::Number(_) | Value::Quantity(_)) =>
        {
            Err(ValueError::DimensionMismatch)
        }
        (Value::Number(_) | Value::Quantity(_), b) => Err(ValueError::TypeMismatch {
            expected: "a number or quantity",
            found: b.kind(),
        }),
        (a, _) => Err(ValueError::TypeMismatch {
            expected: "a number or quantity",
            found: a.kind(),
        }),
    }
}

fn builtin_minmax(name: &str, args: &[Value], maximum: bool) -> Result<Value, ValueError> {
    if args.len() < 2 {
        return Err(wrong_arity(name, "at least 2", args.len()));
    }
    if args.iter().all(|v| matches!(v, Value::Number(_))) {
        let mut best: Option<f64> = None;
        for value in args {
            let Value::Number(Number::Real(x)) = value else {
                return Err(ValueError::TypeMismatch {
                    expected: "a real number",
                    found: ValueKind::Number,
                });
            };
            best = Some(match best {
                Some(current) => choose(current, *x, maximum),
                None => *x,
            });
        }
        return Number::real(best.unwrap_or(0.0)).map(Value::Number);
    }
    if args.iter().all(|v| matches!(v, Value::Quantity(_))) {
        let mut dimension = None;
        let mut best: Option<(f64, Option<String>)> = None;
        for value in args {
            let Value::Quantity(q) = value else {
                continue;
            };
            match dimension {
                Some(expected) if expected != q.dim => return Err(ValueError::DimensionMismatch),
                None => dimension = Some(q.dim),
                _ => {}
            }
            let Number::Real(x) = q.value else {
                return Err(ValueError::TypeMismatch {
                    expected: "a real quantity",
                    found: ValueKind::Quantity,
                });
            };
            let replace = match &best {
                Some((current, _)) => {
                    if maximum {
                        x > *current
                    } else {
                        x < *current
                    }
                }
                None => true,
            };
            if replace {
                best = Some((x, q.display.clone()));
            }
        }
        let (selected, display) = best.unwrap_or((0.0, None));
        let dimension = dimension.unwrap_or(Dimension::DIMENSIONLESS);
        return Value::quantity(Number::real(selected)?, dimension, display);
    }
    let all_numeric = args
        .iter()
        .all(|v| matches!(v, Value::Number(_) | Value::Quantity(_)));
    if all_numeric {
        return Err(ValueError::DimensionMismatch);
    }
    let bad = args
        .iter()
        .find(|v| !matches!(v, Value::Number(_) | Value::Quantity(_)))
        .map(Value::kind)
        .unwrap_or(ValueKind::Number);
    Err(ValueError::TypeMismatch {
        expected: "numbers or quantities",
        found: bad,
    })
}

fn choose(a: f64, b: f64, maximum: bool) -> f64 {
    if maximum {
        if b > a { b } else { a }
    } else if b < a {
        b
    } else {
        a
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ast::BinOp;

    fn define(env: &mut Environment, name: &str, expr: Expr) -> Value {
        env.exec(&Statement::Define {
            name: name.to_string(),
            expr,
        })
        .unwrap()
    }

    #[test]
    fn define_then_use_legacy_adapter() {
        let mut env = Environment::new();
        define(&mut env, "x", Expr::Number(3.0));
        let r = env
            .eval_quantity(&Expr::Binary {
                op: BinOp::Pow,
                lhs: Box::new(Expr::Ident("x".into())),
                rhs: Box::new(Expr::Number(2.0)),
            })
            .unwrap();
        assert_eq!(r.value, 9.0);
    }

    #[test]
    fn adding_length_to_time_fails() {
        let env = Environment::new();
        let e = Expr::Binary {
            op: BinOp::Add,
            lhs: Box::new(Expr::Ident("m".into())),
            rhs: Box::new(Expr::Ident("s".into())),
        };
        assert_eq!(env.eval(&e), Err(ValueError::DimensionMismatch));
    }

    #[test]
    fn complex_constants_and_builtins() {
        let env = Environment::new();
        let z = Expr::Binary {
            op: BinOp::Add,
            lhs: Box::new(Expr::Number(3.0)),
            rhs: Box::new(Expr::Binary {
                op: BinOp::Mul,
                lhs: Box::new(Expr::Number(4.0)),
                rhs: Box::new(Expr::Ident("i".into())),
            }),
        };
        let value = env.eval(&z).unwrap();
        assert_eq!(value, Value::Number(Number::complex(3.0, 4.0).unwrap()));
        let abs = env
            .eval(&Expr::Call {
                name: "abs".into(),
                args: vec![z.clone()],
            })
            .unwrap();
        assert_eq!(abs, Value::Number(Number::Real(5.0)));
        let conj = env
            .eval(&Expr::Call {
                name: "conj".into(),
                args: vec![z],
            })
            .unwrap();
        assert_eq!(conj, Value::Number(Number::complex(3.0, -4.0).unwrap()));
    }

    #[test]
    fn affine_temperature_rules() {
        let env = Environment::new();
        let c20 = Expr::AffineQuantity {
            value: 20.0,
            unit: "°C".into(),
        };
        let value = env.eval(&c20).unwrap();
        let Value::Quantity(q) = &value else {
            panic!("expected quantity");
        };
        assert!((q.value.re() - 293.15).abs() < 1e-12);
        assert_eq!(q.display.as_deref(), Some("°C"));

        let add_interval = Expr::Binary {
            op: BinOp::Add,
            lhs: Box::new(c20.clone()),
            rhs: Box::new(Expr::Binary {
                op: BinOp::Mul,
                lhs: Box::new(Expr::Number(5.0)),
                rhs: Box::new(Expr::Ident("K".into())),
            }),
        };
        let added = env.eval(&add_interval).unwrap();
        let Value::Quantity(added_q) = &added else {
            panic!("expected quantity");
        };
        assert!(added_q.is_point());
        assert!((added_q.value.re() - 298.15).abs() < 1e-12);

        let point_times_number = Expr::Binary {
            op: BinOp::Mul,
            lhs: Box::new(c20.clone()),
            rhs: Box::new(Expr::Number(2.0)),
        };
        assert_eq!(
            env.eval(&point_times_number),
            Err(ValueError::InvalidTemperatureOperation)
        );

        let diff = Expr::Binary {
            op: BinOp::Sub,
            lhs: Box::new(c20),
            rhs: Box::new(Expr::AffineQuantity {
                value: 10.0,
                unit: "°C".into(),
            }),
        };
        let delta = env.eval(&diff).unwrap();
        let Value::Quantity(q) = delta else {
            panic!("expected quantity");
        };
        assert!((q.value.re() - 10.0).abs() < 1e-12);
        assert_eq!(q.display, None);
    }
}
