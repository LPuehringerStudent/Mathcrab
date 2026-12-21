//! Evaluation of expressions against an environment of definitions.

use std::collections::{HashMap, HashSet};
use std::f64::consts::{E, PI};
use std::sync::Arc;

use mathcrab_units::{Dimension, Quantity, UnitError, UnitScale, lookup_unit_info};

use crate::ast::{BinOp, Expr, LogicalOp, Statement, is_reserved_name, is_valid_identifier};
pub use crate::error::{EvalError, ValueError};
use crate::numeric::{
    Number, RoundMode, checked_atan2, checked_rem, checked_round, polar_components, real_sign,
};
use crate::ops::{compare_values, logical_not, matrix_transpose, sentinel_single, validate_matrix};
use crate::value::{
    FunctionValue, MAX_CALL_DEPTH, MAX_RANGE_LEN, QuantityValue, RangeValue, Value, ValueKind,
};

enum EvaluatedSequence {
    Values(Vec<Value>),
    Sentinel(Value),
}

/// Active user-function call frame: parameter bindings plus the function
/// whose lexical capture and self-binding are in effect.
struct CallFrame {
    function: Arc<FunctionValue>,
    params: HashMap<String, Value>,
}

/// Evaluation context carrying the active function frame and call depth.
#[derive(Clone, Copy, Default)]
struct EvalContext<'a> {
    frame: Option<&'a CallFrame>,
    depth: usize,
}

impl EvalContext<'_> {
    fn top_level() -> Self {
        Self::default()
    }
}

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
            Statement::DefineFunction { name, params, body } => {
                validate_function_signature(name, params)?;
                let mut captured = self.vars.clone();
                captured.remove(name);
                let function = FunctionValue::new(
                    Some(name.clone()),
                    params.clone(),
                    Arc::new(body.clone()),
                    Arc::new(captured),
                );
                let value = Value::Function(Arc::new(function));
                self.vars.insert(name.clone(), value.clone());
                Ok(value)
            }
            Statement::Evaluate(expr) => self.eval(expr),
        }
    }

    /// Evaluate an expression without mutating the environment.
    pub fn eval(&self, expr: &Expr) -> Result<Value, ValueError> {
        self.eval_in(expr, &EvalContext::top_level())
    }

    fn eval_in(&self, expr: &Expr, ctx: &EvalContext<'_>) -> Result<Value, ValueError> {
        match expr {
            Expr::Number(n) => Number::real(*n).map(Value::Number),
            Expr::Bool(flag) => Ok(Value::Bool(*flag)),
            Expr::String(text) => Ok(Value::String(text.clone())),
            Expr::AffineQuantity { value, unit } => eval_affine_literal(*value, unit),
            Expr::Ident(name) => self.lookup_ident(name, ctx),
            Expr::Neg(inner) => self.eval_neg(inner, ctx),
            Expr::Not(inner) => self.eval_not(inner, ctx),
            Expr::Call { name, args } => self.eval_call(name, args, ctx),
            Expr::Binary { op, lhs, rhs } => self.eval_binary(*op, lhs, rhs, ctx),
            Expr::Compare { op, lhs, rhs } => self.eval_compare(*op, lhs, rhs, ctx),
            Expr::Logical { op, lhs, rhs } => self.eval_logical(*op, lhs, rhs, ctx),
            Expr::Vector(elements) => self.eval_vector(elements, ctx),
            Expr::Matrix { rows, cols, data } => self.eval_matrix(*rows, *cols, data, ctx),
            Expr::Range { start, next, end } => self.eval_range(start, next.as_deref(), end, ctx),
            Expr::Index { target, indices } => self.eval_index(target, indices, ctx),
        }
    }

    #[inline(never)]
    fn eval_neg(&self, inner: &Expr, ctx: &EvalContext<'_>) -> Result<Value, ValueError> {
        self.eval_in(inner, ctx)?.checked_neg()
    }

    #[inline(never)]
    fn eval_not(&self, inner: &Expr, ctx: &EvalContext<'_>) -> Result<Value, ValueError> {
        let value = self.eval_in(inner, ctx)?;
        logical_not(&value)
    }

    #[inline(never)]
    fn eval_binary(
        &self,
        op: BinOp,
        lhs: &Expr,
        rhs: &Expr,
        ctx: &EvalContext<'_>,
    ) -> Result<Value, ValueError> {
        let left = self.eval_in(lhs, ctx)?;
        let right = self.eval_in(rhs, ctx)?;
        match op {
            BinOp::Add => left.checked_add(&right),
            BinOp::Sub => left.checked_sub(&right),
            BinOp::Mul => left.checked_mul(&right),
            BinOp::Div => left.checked_div(&right),
            BinOp::Pow => left.checked_pow(&right),
        }
    }

    #[inline(never)]
    fn eval_compare(
        &self,
        op: crate::ast::CompareOp,
        lhs: &Expr,
        rhs: &Expr,
        ctx: &EvalContext<'_>,
    ) -> Result<Value, ValueError> {
        let left = self.eval_in(lhs, ctx)?;
        let right = self.eval_in(rhs, ctx)?;
        compare_values(op, &left, &right)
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

    /// Look up a top-level variable or function by name.
    pub fn get(&self, name: &str) -> Option<&Value> {
        self.vars.get(name)
    }

    /// Bind a value directly (used by hosts and worksheet adapters).
    pub fn define(&mut self, name: impl Into<String>, value: Value) {
        self.vars.insert(name.into(), value);
    }

    fn lookup_ident(&self, name: &str, ctx: &EvalContext<'_>) -> Result<Value, ValueError> {
        if let Some(value) = lookup_scoped(name, ctx) {
            return Ok(value);
        }
        if ctx.frame.is_none()
            && let Some(value) = self.vars.get(name)
        {
            return Ok(value.clone());
        }
        lookup_constant_or_unit(name)
    }

    fn eval_vector(&self, elements: &[Expr], ctx: &EvalContext<'_>) -> Result<Value, ValueError> {
        match self.eval_sequence(elements, ctx)? {
            EvaluatedSequence::Values(values) => Value::vector(values),
            EvaluatedSequence::Sentinel(sentinel) => Ok(sentinel),
        }
    }

    fn eval_matrix(
        &self,
        rows: usize,
        cols: usize,
        data: &[Expr],
        ctx: &EvalContext<'_>,
    ) -> Result<Value, ValueError> {
        match self.eval_sequence(data, ctx)? {
            EvaluatedSequence::Values(values) => Value::matrix(rows, cols, values),
            EvaluatedSequence::Sentinel(sentinel) => Ok(sentinel),
        }
    }

    fn eval_sequence(
        &self,
        exprs: &[Expr],
        ctx: &EvalContext<'_>,
    ) -> Result<EvaluatedSequence, ValueError> {
        let mut values = Vec::with_capacity(exprs.len());
        let mut first_error: Option<Value> = None;
        let mut has_undefined = false;
        for expr in exprs {
            let value = self.eval_in(expr, ctx)?;
            match &value {
                Value::Error(_) => {
                    if first_error.is_none() {
                        first_error = Some(value.clone());
                    }
                }
                Value::Undefined => has_undefined = true,
                _ => values.push(value),
            }
        }
        if let Some(error) = first_error {
            return Ok(EvaluatedSequence::Sentinel(error));
        }
        if has_undefined {
            return Ok(EvaluatedSequence::Sentinel(Value::Undefined));
        }
        Ok(EvaluatedSequence::Values(values))
    }

    fn eval_range(
        &self,
        start: &Expr,
        next: Option<&Expr>,
        end: &Expr,
        ctx: &EvalContext<'_>,
    ) -> Result<Value, ValueError> {
        let start_value = self.eval_in(start, ctx)?;
        let next_value = match next {
            Some(expr) => Some(self.eval_in(expr, ctx)?),
            None => None,
        };
        let end_value = self.eval_in(end, ctx)?;
        let mut refs = vec![&start_value, &end_value];
        if let Some(value) = &next_value {
            refs.push(value);
        }
        if let Some(sentinel) = sentinel_many(refs) {
            return Ok(sentinel);
        }
        let start_ep = real_endpoint(&start_value)?;
        let next_ep = match &next_value {
            Some(value) => Some(real_endpoint(value)?),
            None => None,
        };
        let end_ep = real_endpoint(&end_value)?;
        if start_ep.dim != end_ep.dim {
            return Err(ValueError::DimensionMismatch);
        }
        if let Some(next_ep) = &next_ep
            && next_ep.dim != start_ep.dim
        {
            return Err(ValueError::DimensionMismatch);
        }
        let step = match &next_ep {
            Some(next_ep) => next_ep.si - start_ep.si,
            None => match &start_ep.display {
                Some(symbol) => {
                    let info = lookup_unit_info(symbol)
                        .ok_or_else(|| ValueError::Unit(UnitError::UnknownUnit(symbol.clone())))?;
                    if info.dim != start_ep.dim {
                        return Err(ValueError::DimensionMismatch);
                    }
                    if info.scale.is_affine() {
                        return Err(ValueError::InvalidTemperatureOperation);
                    }
                    info.scale.scale_factor()
                }
                None => 1.0,
            },
        };
        let display = start_ep
            .display
            .clone()
            .or_else(|| next_ep.as_ref().and_then(|ep| ep.display.clone()))
            .or_else(|| end_ep.display.clone());
        RangeValue::new(start_ep.si, step, end_ep.si, start_ep.dim, display).map(Value::Range)
    }

    fn eval_index(
        &self,
        target: &Expr,
        indices: &[Expr],
        ctx: &EvalContext<'_>,
    ) -> Result<Value, ValueError> {
        let target_value = self.eval_in(target, ctx)?;
        let mut index_values = Vec::with_capacity(indices.len());
        for index in indices {
            index_values.push(self.eval_in(index, ctx)?);
        }
        if let Some(sentinel) =
            sentinel_many(std::iter::once(&target_value).chain(index_values.iter()))
        {
            return Ok(sentinel);
        }
        match target_value {
            Value::Vector(items) => {
                if index_values.len() != 1 {
                    return Err(ValueError::InvalidArgument(format!(
                        "vector indexing expects 1 index, got {}",
                        index_values.len()
                    )));
                }
                let index = checked_index(&index_values[0], "index", items.len())?;
                items
                    .get(index)
                    .cloned()
                    .ok_or_else(|| ValueError::InvalidArgument("vector index out of range".into()))
            }
            Value::Matrix(matrix) => {
                validate_matrix(&matrix)?;
                if index_values.len() != 2 {
                    return Err(ValueError::InvalidArgument(format!(
                        "matrix indexing expects 2 indices, got {}",
                        index_values.len()
                    )));
                }
                let row = checked_index(&index_values[0], "row", matrix.rows)?;
                let col = checked_index(&index_values[1], "column", matrix.cols)?;
                matrix
                    .data
                    .get(row * matrix.cols + col)
                    .cloned()
                    .ok_or_else(|| {
                        ValueError::InvalidArgument(
                            "matrix data length does not match its shape".into(),
                        )
                    })
            }
            Value::Range(range) => {
                if index_values.len() != 1 {
                    return Err(ValueError::InvalidArgument(format!(
                        "range indexing expects 1 index, got {}",
                        index_values.len()
                    )));
                }
                let index = checked_index(&index_values[0], "index", range.len())?;
                range.element(index)
            }
            other => Err(ValueError::TypeMismatch {
                expected: "a vector, matrix or range",
                found: other.kind(),
            }),
        }
    }

    fn eval_logical(
        &self,
        op: LogicalOp,
        lhs: &Expr,
        rhs: &Expr,
        ctx: &EvalContext<'_>,
    ) -> Result<Value, ValueError> {
        let left = self.eval_in(lhs, ctx)?;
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
        let right = self.eval_in(rhs, ctx)?;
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

    fn eval_call(
        &self,
        name: &str,
        args: &[Expr],
        ctx: &EvalContext<'_>,
    ) -> Result<Value, ValueError> {
        let lowered = name.to_ascii_lowercase();
        if lowered == "if" {
            return self.eval_if(args, ctx);
        }
        if let Some(bound) = lookup_callable(name, ctx, &self.vars) {
            return self.eval_bound_call(name, bound, args, ctx);
        }
        self.eval_builtin_call(name, &lowered, args, ctx)
    }

    #[inline(never)]
    fn eval_bound_call(
        &self,
        name: &str,
        bound: Value,
        args: &[Expr],
        ctx: &EvalContext<'_>,
    ) -> Result<Value, ValueError> {
        let bound = bound_callable(bound)?;
        match bound {
            BoundCallable::Sentinel(bound_sentinel) => {
                // A sentinel callable propagates itself even when an argument
                // expression raises a hard evaluation error, but an explicit
                // worksheet `Value::Error` sentinel still takes precedence
                // over `Undefined`.
                match self.eval_call_args(args, ctx) {
                    Ok(EvaluatedSequence::Sentinel(arg_sentinel)) => {
                        Ok(sentinel_many([&bound_sentinel, &arg_sentinel])
                            .unwrap_or(bound_sentinel))
                    }
                    _ => Ok(bound_sentinel),
                }
            }
            BoundCallable::Function(function) => {
                let values = match self.eval_call_args(args, ctx)? {
                    EvaluatedSequence::Values(values) => values,
                    EvaluatedSequence::Sentinel(sentinel) => return Ok(sentinel),
                };
                self.call_function(name, function, values, ctx)
            }
        }
    }

    #[inline(never)]
    fn eval_builtin_call(
        &self,
        name: &str,
        lowered: &str,
        args: &[Expr],
        ctx: &EvalContext<'_>,
    ) -> Result<Value, ValueError> {
        let values = match self.eval_call_args(args, ctx)? {
            EvaluatedSequence::Values(values) => values,
            EvaluatedSequence::Sentinel(sentinel) => return Ok(sentinel),
        };
        self.dispatch_builtin(name, lowered, &values)
    }

    #[inline(never)]
    fn eval_call_args(
        &self,
        args: &[Expr],
        ctx: &EvalContext<'_>,
    ) -> Result<EvaluatedSequence, ValueError> {
        // Builtin and user calls both evaluate arguments eagerly left-to-right
        // and propagate worksheet sentinels Error-before-Undefined.
        self.eval_sequence(args, ctx)
    }

    #[inline(never)]
    fn call_function(
        &self,
        call_name: &str,
        function: Arc<FunctionValue>,
        args: Vec<Value>,
        ctx: &EvalContext<'_>,
    ) -> Result<Value, ValueError> {
        check_call(&function, call_name, args.len(), ctx.depth)?;
        let frame = build_call_frame(&function, args);
        let body = Arc::clone(&function.body);
        let inner = EvalContext {
            frame: Some(&frame),
            depth: ctx.depth + 1,
        };
        self.eval_in(&body, &inner)
    }

    fn eval_if(&self, args: &[Expr], ctx: &EvalContext<'_>) -> Result<Value, ValueError> {
        if args.len() != 3 {
            return Err(wrong_arity("if", "3", args.len()));
        }
        let condition = self.eval_in(&args[0], ctx)?;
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
            self.eval_in(&args[1], ctx)
        } else {
            self.eval_in(&args[2], ctx)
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
            "cbrt" => unary_number(name, args, Number::cbrt),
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
            "rows" => builtin_rows(args),
            "cols" => builtin_cols(args),
            "length" => builtin_length(args),
            "transpose" => builtin_transpose(args),
            "dot" => builtin_dot(args),
            "cross" => builtin_cross(args),
            "values" => builtin_values(args),
            "sum" => builtin_sum_product(name, args, false),
            "product" => builtin_sum_product(name, args, true),
            _ => {
                if let Some(kind) = constant_or_unit_kind(original) {
                    Err(ValueError::TypeMismatch {
                        expected: "a function",
                        found: kind,
                    })
                } else {
                    Err(ValueError::UnknownFunction(original.to_string()))
                }
            }
        }
    }
}

fn validate_function_signature(name: &str, params: &[String]) -> Result<(), ValueError> {
    if !is_valid_identifier(name) || is_reserved_name(name) {
        return Err(ValueError::InvalidArgument(format!(
            "invalid function name: {name}"
        )));
    }
    let mut seen = HashSet::with_capacity(params.len());
    for param in params {
        if !is_valid_identifier(param) || is_reserved_name(param) {
            return Err(ValueError::InvalidArgument(format!(
                "invalid parameter name: {param}"
            )));
        }
        if !seen.insert(param.as_str()) {
            return Err(ValueError::InvalidArgument(format!(
                "duplicate parameter name: {param}"
            )));
        }
    }
    Ok(())
}

const ARITY_LABELS: [&str; 33] = [
    "0", "1", "2", "3", "4", "5", "6", "7", "8", "9", "10", "11", "12", "13", "14", "15", "16",
    "17", "18", "19", "20", "21", "22", "23", "24", "25", "26", "27", "28", "29", "30", "31", "32",
];

fn arity_label(count: usize) -> &'static str {
    ARITY_LABELS
        .get(count)
        .copied()
        .unwrap_or("a different number of")
}

enum BoundCallable {
    Sentinel(Value),
    Function(Arc<FunctionValue>),
}

fn bound_callable(bound: Value) -> Result<BoundCallable, ValueError> {
    if let Some(sentinel) = sentinel_single(&bound) {
        return Ok(BoundCallable::Sentinel(sentinel));
    }
    match bound {
        Value::Function(function) => Ok(BoundCallable::Function(function)),
        other => Err(ValueError::TypeMismatch {
            expected: "a function",
            found: other.kind(),
        }),
    }
}

fn function_display_name(function: &FunctionValue, call_name: &str) -> String {
    function
        .name
        .clone()
        .unwrap_or_else(|| call_name.to_string())
}

#[inline(never)]
fn check_call(
    function: &FunctionValue,
    call_name: &str,
    got: usize,
    depth: usize,
) -> Result<(), ValueError> {
    if got != function.params.len() {
        return Err(ValueError::WrongArity {
            name: function_display_name(function, call_name),
            expected: arity_label(function.params.len()),
            got,
        });
    }
    if depth >= MAX_CALL_DEPTH {
        return Err(ValueError::RecursionLimitExceeded {
            name: function_display_name(function, call_name),
            limit: MAX_CALL_DEPTH,
        });
    }
    Ok(())
}

#[inline(never)]
fn build_call_frame(function: &Arc<FunctionValue>, args: Vec<Value>) -> CallFrame {
    let mut params = HashMap::with_capacity(function.params.len());
    for (param, value) in function.params.iter().zip(args) {
        params.insert(param.clone(), value);
    }
    CallFrame {
        function: Arc::clone(function),
        params,
    }
}

/// Look up a bound name in the active call frame (parameters, captured
/// snapshot, implicit self-binding) or, at top level, the global map.
fn lookup_callable(
    name: &str,
    ctx: &EvalContext<'_>,
    globals: &HashMap<String, Value>,
) -> Option<Value> {
    if ctx.frame.is_some() {
        lookup_scoped(name, ctx)
    } else {
        globals.get(name).cloned()
    }
}

fn lookup_scoped(name: &str, ctx: &EvalContext<'_>) -> Option<Value> {
    let frame = ctx.frame?;
    if let Some(value) = frame.params.get(name) {
        return Some(value.clone());
    }
    if let Some(value) = frame.function.captured.get(name) {
        return Some(value.clone());
    }
    if frame.function.name.as_deref() == Some(name) {
        return Some(Value::Function(Arc::clone(&frame.function)));
    }
    None
}

fn lookup_constant_or_unit(name: &str) -> Result<Value, ValueError> {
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

fn constant_or_unit_kind(name: &str) -> Option<ValueKind> {
    match name {
        "pi" | "π" | "e" | "i" | "j" => Some(ValueKind::Number),
        _ => lookup_unit_info(name).map(|info| {
            if info.dim.is_dimensionless() {
                ValueKind::Number
            } else {
                ValueKind::Quantity
            }
        }),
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

fn sentinel_many<'a>(values: impl IntoIterator<Item = &'a Value>) -> Option<Value> {
    let mut undefined = false;
    for value in values {
        match value {
            Value::Error(_) => return Some(value.clone()),
            Value::Undefined => undefined = true,
            _ => {}
        }
    }
    undefined.then_some(Value::Undefined)
}

struct RealEndpoint {
    si: f64,
    dim: Dimension,
    display: Option<String>,
}

fn real_endpoint(value: &Value) -> Result<RealEndpoint, ValueError> {
    match value {
        Value::Number(Number::Real(x)) => Ok(RealEndpoint {
            si: *x,
            dim: Dimension::DIMENSIONLESS,
            display: None,
        }),
        Value::Number(Number::Complex(_)) => Err(ValueError::TypeMismatch {
            expected: "a real number",
            found: ValueKind::Number,
        }),
        Value::Quantity(q) => {
            if q.is_point() {
                return Err(ValueError::InvalidTemperatureOperation);
            }
            let Number::Real(x) = q.value else {
                return Err(ValueError::TypeMismatch {
                    expected: "a real quantity",
                    found: ValueKind::Quantity,
                });
            };
            Ok(RealEndpoint {
                si: x,
                dim: q.dim,
                display: q.display.clone(),
            })
        }
        other => Err(ValueError::TypeMismatch {
            expected: "a number or quantity",
            found: other.kind(),
        }),
    }
}

fn checked_index(value: &Value, axis: &'static str, len: usize) -> Result<usize, ValueError> {
    match value {
        Value::Number(Number::Real(x)) => {
            if x.fract() != 0.0 {
                return Err(ValueError::TypeMismatch {
                    expected: "an integer index",
                    found: ValueKind::Number,
                });
            }
            if *x < 0.0 {
                // Negative indices are never wrapped; encode the rejection in
                // the same out-of-bounds diagnostic variant.
                return Err(ValueError::IndexOutOfBounds {
                    axis,
                    index: usize::MAX,
                    len,
                });
            }
            let index = *x as usize;
            if index >= len {
                return Err(ValueError::IndexOutOfBounds { axis, index, len });
            }
            Ok(index)
        }
        Value::Number(Number::Complex(_)) => Err(ValueError::TypeMismatch {
            expected: "a real number",
            found: ValueKind::Number,
        }),
        Value::Quantity(_) => Err(ValueError::DimensionMismatch),
        other => Err(ValueError::TypeMismatch {
            expected: "a real number",
            found: other.kind(),
        }),
    }
}

fn builtin_rows(args: &[Value]) -> Result<Value, ValueError> {
    let value = one_arg("rows", args)?;
    match value {
        Value::Matrix(matrix) => {
            validate_matrix(matrix)?;
            Number::real(matrix.rows as f64).map(Value::Number)
        }
        other => Err(ValueError::TypeMismatch {
            expected: "a matrix",
            found: other.kind(),
        }),
    }
}

fn builtin_cols(args: &[Value]) -> Result<Value, ValueError> {
    let value = one_arg("cols", args)?;
    match value {
        Value::Matrix(matrix) => {
            validate_matrix(matrix)?;
            Number::real(matrix.cols as f64).map(Value::Number)
        }
        other => Err(ValueError::TypeMismatch {
            expected: "a matrix",
            found: other.kind(),
        }),
    }
}

fn builtin_length(args: &[Value]) -> Result<Value, ValueError> {
    let value = one_arg("length", args)?;
    let len = match value {
        Value::Vector(items) => items.len(),
        Value::Range(range) => range.len(),
        other => {
            return Err(ValueError::TypeMismatch {
                expected: "a vector or range",
                found: other.kind(),
            });
        }
    };
    Number::real(len as f64).map(Value::Number)
}

fn builtin_transpose(args: &[Value]) -> Result<Value, ValueError> {
    let value = one_arg("transpose", args)?;
    match value {
        Value::Matrix(matrix) => matrix_transpose(matrix).map(Value::Matrix),
        other => Err(ValueError::TypeMismatch {
            expected: "a matrix",
            found: other.kind(),
        }),
    }
}

fn vector_arg(value: &Value) -> Result<&[Value], ValueError> {
    match value {
        Value::Vector(items) => Ok(items),
        other => Err(ValueError::TypeMismatch {
            expected: "a vector",
            found: other.kind(),
        }),
    }
}

fn builtin_dot(args: &[Value]) -> Result<Value, ValueError> {
    if args.len() != 2 {
        return Err(wrong_arity("dot", "2", args.len()));
    }
    let lhs = vector_arg(&args[0])?;
    let rhs = vector_arg(&args[1])?;
    if lhs.len() != rhs.len() {
        return Err(ValueError::InvalidArgument(format!(
            "dot product requires equal vector lengths, got {} and {}",
            lhs.len(),
            rhs.len()
        )));
    }
    let mut acc: Option<Value> = None;
    for (left, right) in lhs.iter().zip(rhs) {
        let product = left.checked_mul(right)?;
        acc = Some(match acc {
            Some(previous) => previous.checked_add(&product)?,
            None => product,
        });
    }
    match acc {
        Some(value) => Ok(value),
        None => Number::real(0.0).map(Value::Number),
    }
}

fn builtin_cross(args: &[Value]) -> Result<Value, ValueError> {
    if args.len() != 2 {
        return Err(wrong_arity("cross", "2", args.len()));
    }
    let lhs = vector_arg(&args[0])?;
    let rhs = vector_arg(&args[1])?;
    if lhs.len() != 3 || rhs.len() != 3 {
        return Err(ValueError::InvalidArgument(
            "cross product requires two 3-dimensional vectors".into(),
        ));
    }
    let c0 = cross_component(&lhs[1], &rhs[2], &lhs[2], &rhs[1])?;
    let c1 = cross_component(&lhs[2], &rhs[0], &lhs[0], &rhs[2])?;
    let c2 = cross_component(&lhs[0], &rhs[1], &lhs[1], &rhs[0])?;
    Value::vector(vec![c0, c1, c2])
}

fn cross_component(a: &Value, b: &Value, c: &Value, d: &Value) -> Result<Value, ValueError> {
    let first = a.checked_mul(b)?;
    let second = c.checked_mul(d)?;
    first.checked_sub(&second)
}

fn builtin_values(args: &[Value]) -> Result<Value, ValueError> {
    let value = one_arg("values", args)?;
    match value {
        Value::Range(range) => materialise_range(range),
        other => Err(ValueError::TypeMismatch {
            expected: "a range",
            found: other.kind(),
        }),
    }
}

fn materialise_range(range: &RangeValue) -> Result<Value, ValueError> {
    let len = range.len();
    if len > MAX_RANGE_LEN {
        return Err(ValueError::RangeTooLong {
            limit: MAX_RANGE_LEN,
        });
    }
    let mut data = Vec::with_capacity(len);
    for index in 0..len {
        data.push(range.element(index)?);
    }
    Value::vector(data)
}

fn builtin_sum_product(name: &str, args: &[Value], product: bool) -> Result<Value, ValueError> {
    let value = one_arg(name, args)?;
    match value {
        Value::Vector(items) => {
            for item in items {
                if !matches!(item, Value::Number(_) | Value::Quantity(_)) {
                    return Err(ValueError::TypeMismatch {
                        expected: "a number or quantity",
                        found: item.kind(),
                    });
                }
            }
            fold_numeric(items.iter(), product)
        }
        Value::Range(range) => fold_range(range, product),
        other => Err(ValueError::TypeMismatch {
            expected: "a range or vector",
            found: other.kind(),
        }),
    }
}

fn fold_numeric<'a>(
    mut iter: impl Iterator<Item = &'a Value>,
    product: bool,
) -> Result<Value, ValueError> {
    match iter.next() {
        None => {
            let identity = if product { 1.0 } else { 0.0 };
            Number::real(identity).map(Value::Number)
        }
        Some(first) => {
            let mut acc = first.clone();
            for item in iter {
                acc = if product {
                    acc.checked_mul(item)?
                } else {
                    acc.checked_add(item)?
                };
            }
            Ok(acc)
        }
    }
}

fn fold_range(range: &RangeValue, product: bool) -> Result<Value, ValueError> {
    let len = range.len();
    if len > MAX_RANGE_LEN {
        return Err(ValueError::RangeTooLong {
            limit: MAX_RANGE_LEN,
        });
    }
    if len == 0 {
        let identity = if product { 1.0 } else { 0.0 };
        return Number::real(identity).map(Value::Number);
    }
    let mut acc = range.element(0)?;
    for index in 1..len {
        let element = range.element(index)?;
        acc = if product {
            acc.checked_mul(&element)?
        } else {
            acc.checked_add(&element)?
        };
    }
    Ok(acc)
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
