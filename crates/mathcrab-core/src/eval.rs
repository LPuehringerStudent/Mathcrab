//! Evaluation of expressions against an environment of definitions.

use std::collections::{HashMap, HashSet};
use std::f64::consts::{E, PI};
use std::sync::Arc;

use mathcrab_units::{Dimension, Quantity, UnitError, UnitScale, lookup_unit_info};

use crate::ast::{
    BinOp, CalculusBound, Expr, IntegrationAlgorithm, IterationDomain, LimitDirection, LogicalOp,
    Statement, is_reserved_name, is_valid_identifier,
};
use crate::calculus::{
    self, CalculusError, DEFAULT_TOLERANCE, IntegralEndpoint, MAX_DERIVATIVE_ORDER, MAX_ITERATIONS,
};
pub use crate::error::{EvalError, ValueError};
use crate::linalg::{self, MatrixNorm};
use crate::numeric::{
    Number, RoundMode, checked_atan2, checked_rem, checked_round, polar_components, real_sign,
};
use crate::ops::{
    compare_values, logical_not, matrix_transpose, sentinel_single, validate_matrix, vector_dot,
};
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

/// Active local variable binding pushed by calculus operators.
#[derive(Debug, Clone)]
struct BindingFrame {
    name: String,
    value: Value,
}

/// Variable binding metadata for one numerical calculus sample.
#[derive(Debug, Clone)]
struct CalculusSample<'a> {
    var: &'a str,
    dim: Dimension,
    display: Option<String>,
}

/// Evaluation context carrying the active function frame, call depth, and
/// local calculus bindings.
#[derive(Clone, Copy, Default)]
struct EvalContext<'a> {
    frame: Option<&'a CallFrame>,
    depth: usize,
    vectorized: bool,
    bindings: &'a [BindingFrame],
}

impl EvalContext<'_> {
    fn top_level() -> Self {
        Self::default()
    }

    fn scalar(&self) -> Self {
        Self {
            frame: self.frame,
            depth: self.depth,
            vectorized: false,
            bindings: self.bindings,
        }
    }

    fn vectorized(&self) -> Self {
        Self {
            frame: self.frame,
            depth: self.depth,
            vectorized: true,
            bindings: self.bindings,
        }
    }
}

/// Variables defined so far. Worksheets are evaluated top-to-bottom,
/// left-to-right, so a region only sees definitions above it.
#[derive(Debug, Default, Clone)]
pub struct Environment {
    vars: HashMap<String, Value>,
    origin: i64,
}

impl Environment {
    /// Create an empty environment.
    pub fn new() -> Self {
        Self::default()
    }

    /// Array origin used by indexing, row/column selectors, `submatrix`,
    /// `csort`/`rsort`, `last`, and lookup functions (Mathcad `ORIGIN`,
    /// default `0`).
    pub fn origin(&self) -> i64 {
        self.origin
    }

    /// Set the array origin used for subsequent evaluations.
    pub fn set_origin(&mut self, origin: i64) {
        self.origin = origin;
        if let Some(slot) = self.vars.get_mut("ORIGIN") {
            *slot = Value::Number(Number::Real(self.origin as f64));
        }
    }

    /// Builder-style array origin configuration.
    pub fn with_origin(mut self, origin: i64) -> Self {
        self.set_origin(origin);
        self
    }

    /// Execute a statement. Definitions insert eagerly and return the value.
    pub fn exec(&mut self, stmt: &Statement) -> Result<Value, ValueError> {
        match stmt {
            Statement::Define { name, expr } => {
                let value = self.eval(expr)?;
                if name == "ORIGIN" {
                    let origin = origin_from_value(&value)?;
                    self.origin = origin;
                }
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
        if ctx.vectorized {
            return self.eval_vectorized(expr, ctx);
        }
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
            Expr::Derivative { var, order, body } => {
                map_calculus(self.eval_derivative(var, *order, body, ctx))
            }
            Expr::PartialDerivative { var, order, body } => {
                map_calculus(self.eval_derivative(var, *order, body, ctx))
            }
            Expr::Integral {
                var,
                lower,
                upper,
                body,
                algorithm,
            } => map_calculus(self.eval_integral(var, lower, upper, body, *algorithm, ctx)),
            Expr::Summation { var, domain, body } => {
                map_calculus(self.eval_iteration(var, domain, body, false, ctx))
            }
            Expr::Product { var, domain, body } => {
                map_calculus(self.eval_iteration(var, domain, body, true, ctx))
            }
            Expr::Gradient { vars, body } => map_calculus(self.eval_gradient(vars, body, ctx)),
            Expr::Limit {
                var,
                target,
                direction,
                body,
            } => map_calculus(self.eval_limit(var, target, *direction, body, ctx)),
        }
    }

    #[inline(never)]
    fn eval_vectorized(&self, expr: &Expr, ctx: &EvalContext<'_>) -> Result<Value, ValueError> {
        match expr {
            Expr::Number(_)
            | Expr::Bool(_)
            | Expr::String(_)
            | Expr::AffineQuantity { .. }
            | Expr::Ident(_) => self.eval_in(expr, &ctx.scalar()),
            Expr::Neg(inner) => {
                let value = self.eval_in(inner, ctx)?;
                value.checked_neg()
            }
            Expr::Not(inner) => {
                let value = self.eval_in(inner, ctx)?;
                map_unary_value(&value, logical_not)
            }
            Expr::Call { name, args } => self.eval_vectorized_call(name, args, ctx),
            Expr::Binary { op, lhs, rhs } => {
                let left = self.eval_in(lhs, ctx)?;
                let right = self.eval_in(rhs, ctx)?;
                vectorized_binary(*op, &left, &right)
            }
            Expr::Compare { op, lhs, rhs } => {
                let left = self.eval_in(lhs, ctx)?;
                let right = self.eval_in(rhs, ctx)?;
                vectorized_binary_values(&left, &right, |a, b| compare_values(*op, a, b))
            }
            Expr::Logical { op, lhs, rhs } => {
                let left = self.eval_in(lhs, ctx)?;
                let right = self.eval_in(rhs, ctx)?;
                vectorized_binary_values(&left, &right, |a, b| match (a, b) {
                    (Value::Bool(x), Value::Bool(y)) => Ok(Value::Bool(match op {
                        LogicalOp::And => *x && *y,
                        LogicalOp::Or => *x || *y,
                    })),
                    (Value::Bool(_), other) => Err(ValueError::TypeMismatch {
                        expected: "a boolean",
                        found: other.kind(),
                    }),
                    (other, _) => Err(ValueError::TypeMismatch {
                        expected: "a boolean",
                        found: other.kind(),
                    }),
                })
            }
            Expr::Vector(elements) => match self.eval_sequence(elements, ctx)? {
                EvaluatedSequence::Values(values) => Value::vector(values),
                EvaluatedSequence::Sentinel(sentinel) => Ok(sentinel),
            },
            Expr::Matrix { rows, cols, data } => match self.eval_sequence(data, ctx)? {
                EvaluatedSequence::Values(values) => Value::matrix(*rows, *cols, values),
                EvaluatedSequence::Sentinel(sentinel) => Ok(sentinel),
            },
            Expr::Range { start, next, end } => self.eval_range(start, next.as_deref(), end, ctx),
            Expr::Index { target, indices } => self.eval_index(target, indices, ctx),
            Expr::Derivative { .. }
            | Expr::PartialDerivative { .. }
            | Expr::Integral { .. }
            | Expr::Summation { .. }
            | Expr::Product { .. }
            | Expr::Gradient { .. }
            | Expr::Limit { .. } => self.eval_in(expr, &ctx.scalar()),
        }
    }

    fn eval_vectorized_call(
        &self,
        name: &str,
        args: &[Expr],
        ctx: &EvalContext<'_>,
    ) -> Result<Value, ValueError> {
        let lowered = name.to_ascii_lowercase();
        if matches!(
            lowered.as_str(),
            "vectorize" | "vectorise" | "→" | "op_vectorize"
        ) {
            if args.len() != 1 {
                return Err(wrong_arity("vectorize", "1", args.len()));
            }
            return self.eval_in(&args[0], ctx);
        }
        if lowered == "if" {
            return self.eval_if(args, ctx);
        }
        let values = match self.eval_sequence(args, ctx)? {
            EvaluatedSequence::Values(values) => values,
            EvaluatedSequence::Sentinel(sentinel) => return Ok(sentinel),
        };
        if let Some(bound) = lookup_callable(name, ctx, &self.vars) {
            let bound = bound_callable(bound)?;
            return match bound {
                BoundCallable::Sentinel(sentinel) => Ok(sentinel),
                BoundCallable::Function(function) => {
                    if values.iter().any(is_array_value) {
                        map_over_value_args(&values, |scalar_args| {
                            self.call_function(
                                name,
                                Arc::clone(&function),
                                scalar_args,
                                &ctx.scalar(),
                            )
                        })
                    } else {
                        self.call_function(name, function, values, &ctx.scalar())
                    }
                }
            };
        }
        if values.iter().any(is_array_value) {
            map_over_value_args(&values, |scalar_args| {
                self.dispatch_builtin(name, &lowered, &scalar_args, ctx)
            })
        } else {
            self.dispatch_builtin(name, &lowered, &values, ctx)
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
        apply_binary_op(op, &left, &right)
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
        let name = name.into();
        if name == "ORIGIN"
            && let Ok(origin) = origin_from_value(&value)
        {
            self.origin = origin;
        }
        self.vars.insert(name, value);
    }

    fn lookup_ident(&self, name: &str, ctx: &EvalContext<'_>) -> Result<Value, ValueError> {
        if let Some(value) = binding_value(name, ctx) {
            return Ok(value.clone());
        }
        if let Some(value) = lookup_scoped(name, ctx) {
            return Ok(value);
        }
        if name == "ORIGIN" {
            return Number::real(self.origin as f64).map(Value::Number);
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
            None => {
                // Reference Mathcad Help `range_operators.html`: a range with
                // units must provide an explicit second value; default step 1
                // applies only to plain dimensionless numbers.
                if !start_ep.dim.is_dimensionless() || start_ep.display.is_some() {
                    return Err(ValueError::InvalidRange(
                        "a range with units requires an explicit step".into(),
                    ));
                }
                // RngVal.mkRange2 chooses +1 or -1 from endpoint order.
                if end_ep.si >= start_ep.si { 1.0 } else { -1.0 }
            }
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
                let index = checked_index(&index_values[0], "index", items.len(), self.origin)?;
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
                let row = checked_index(&index_values[0], "row", matrix.rows, self.origin)?;
                let col = checked_index(&index_values[1], "column", matrix.cols, self.origin)?;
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
                let index = checked_index(&index_values[0], "index", range.len(), self.origin)?;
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

    #[inline(never)]
    fn eval_call(
        &self,
        name: &str,
        args: &[Expr],
        ctx: &EvalContext<'_>,
    ) -> Result<Value, ValueError> {
        if name.eq_ignore_ascii_case("if") {
            return self.eval_if(args, ctx);
        }
        if is_vectorize_name(name) {
            return self.eval_vectorize_call(args, ctx);
        }
        self.eval_regular_call(name, args, ctx)
    }

    #[inline(never)]
    fn eval_vectorize_call(
        &self,
        args: &[Expr],
        ctx: &EvalContext<'_>,
    ) -> Result<Value, ValueError> {
        if args.len() != 1 {
            return Err(wrong_arity("vectorize", "1", args.len()));
        }
        self.eval_in(&args[0], &ctx.vectorized())
    }

    #[inline(never)]
    fn eval_regular_call(
        &self,
        name: &str,
        args: &[Expr],
        ctx: &EvalContext<'_>,
    ) -> Result<Value, ValueError> {
        match self.prepare_bound_call(name, args, ctx)? {
            PreparedBoundCall::NotBound => self.eval_builtin_call(name, args, ctx),
            PreparedBoundCall::Sentinel(sentinel) => Ok(*sentinel),
            PreparedBoundCall::Function(function, values) => {
                self.call_function(name, function, values, ctx)
            }
        }
    }

    #[inline(never)]
    fn prepare_bound_call(
        &self,
        name: &str,
        args: &[Expr],
        ctx: &EvalContext<'_>,
    ) -> Result<PreparedBoundCall, ValueError> {
        let Some(bound) = lookup_callable(name, ctx, &self.vars) else {
            return Ok(PreparedBoundCall::NotBound);
        };
        let bound = bound_callable(bound)?;
        let args = self.eval_call_args(args, ctx)?;
        Ok(match (bound, args) {
            (
                BoundCallable::Sentinel(bound_sentinel),
                EvaluatedSequence::Sentinel(arg_sentinel),
            ) => PreparedBoundCall::Sentinel(Box::new(
                sentinel_many([&bound_sentinel, &arg_sentinel]).unwrap_or(arg_sentinel),
            )),
            (BoundCallable::Sentinel(bound_sentinel), EvaluatedSequence::Values(_)) => {
                PreparedBoundCall::Sentinel(Box::new(bound_sentinel))
            }
            (BoundCallable::Function(_), EvaluatedSequence::Sentinel(arg_sentinel)) => {
                PreparedBoundCall::Sentinel(Box::new(arg_sentinel))
            }
            (BoundCallable::Function(function), EvaluatedSequence::Values(values)) => {
                PreparedBoundCall::Function(function, values)
            }
        })
    }

    #[inline(never)]
    fn eval_builtin_call(
        &self,
        name: &str,
        args: &[Expr],
        ctx: &EvalContext<'_>,
    ) -> Result<Value, ValueError> {
        let values = match self.eval_call_args(args, ctx)? {
            EvaluatedSequence::Values(values) => values,
            EvaluatedSequence::Sentinel(sentinel) => return Ok(sentinel),
        };
        let lowered = name.to_ascii_lowercase();
        self.dispatch_builtin(name, &lowered, &values, ctx)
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
            vectorized: false,
            bindings: &[],
        };
        self.eval_in(&body, &inner)
    }

    #[inline(never)]
    fn eval_if(&self, args: &[Expr], ctx: &EvalContext<'_>) -> Result<Value, ValueError> {
        if args.len() != 3 {
            return Err(wrong_arity("if", "3", args.len()));
        }
        match self.eval_if_condition(&args[0], ctx)? {
            IfDecision::Return(value) => Ok(*value),
            IfDecision::Vectorized(shape, condition) => {
                self.eval_vectorized_if(shape, &condition, &args[1], &args[2], ctx)
            }
            IfDecision::Select(flag) => {
                let branch = if flag { &args[1] } else { &args[2] };
                self.eval_in(branch, ctx)
            }
        }
    }

    #[inline(never)]
    fn eval_if_condition(
        &self,
        cond_expr: &Expr,
        ctx: &EvalContext<'_>,
    ) -> Result<IfDecision, ValueError> {
        let condition = self.eval_in(cond_expr, ctx)?;
        if let Some(sentinel) = sentinel_single(&condition) {
            return Ok(IfDecision::Return(Box::new(sentinel)));
        }
        if ctx.vectorized
            && let Some(shape) = array_shape(&condition)
        {
            return Ok(IfDecision::Vectorized(shape, Box::new(condition)));
        }
        match condition {
            Value::Bool(flag) => Ok(IfDecision::Select(flag)),
            other => Err(ValueError::TypeMismatch {
                expected: "a boolean",
                found: other.kind(),
            }),
        }
    }

    #[inline(never)]
    fn eval_vectorized_if(
        &self,
        shape: ValueArrayShape,
        condition: &Value,
        then_expr: &Expr,
        else_expr: &Expr,
        ctx: &EvalContext<'_>,
    ) -> Result<Value, ValueError> {
        let then_value = self.eval_in(then_expr, ctx)?;
        let else_value = self.eval_in(else_expr, ctx)?;
        vectorized_select(shape, condition, &then_value, &else_value)
    }

    fn dispatch_builtin(
        &self,
        original: &str,
        name: &str,
        args: &[Value],
        ctx: &EvalContext<'_>,
    ) -> Result<Value, ValueError> {
        // Mathcad's uppercase truncation functions take a second argument with
        // units (`Floor(z, y) = y * floor(z / y)`), distinct from lowercase.
        match original {
            "Floor" => return builtin_multiple_round("Floor", args, RoundMode::Floor),
            "Ceil" => return builtin_multiple_round("Ceil", args, RoundMode::Ceil),
            "Round" => return builtin_multiple_round("Round", args, RoundMode::Round),
            "Trunc" => return builtin_multiple_round("Trunc", args, RoundMode::Trunc),
            _ => {}
        }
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
            "log" => builtin_log(args),
            "log10" => unary_number(name, args, Number::log10),
            "log2" => unary_number(name, args, Number::log2),
            "sqrt" => builtin_sqrt(args),
            "cbrt" => unary_number(name, args, Number::cbrt),
            "abs" => builtin_abs(args),
            "re" => builtin_re(args),
            "im" => builtin_im(args),
            "conj" | "conjugate" | "op_conjugate" | "conj_op" | "x̄" => builtin_conj(args),
            "arg" => builtin_arg(args),
            "polar" | "∠" | "op_polar" => builtin_polar(args),
            "to_unit" => builtin_to_unit(args),
            "ceil" => builtin_round(name, args, RoundMode::Ceil),
            "floor" => builtin_round(name, args, RoundMode::Floor),
            "round" => builtin_round_places(args),
            "trunc" => builtin_round(name, args, RoundMode::Trunc),
            "sign" => builtin_sign(name, args),
            "signum" => builtin_signum(args),
            "csgn" => builtin_csgn(args),
            "atan2" => builtin_atan2(args),
            "mod" | "modulo" => builtin_mod(args),
            "min" => builtin_minmax(name, args, false),
            "max" => builtin_minmax(name, args, true),
            "factor" | "factorial" | "fact" | "!" | "op_factorial" => builtin_factorial(args),
            "percent" | "%" | "op_percent" => builtin_percent(args),
            "xor" | "⊕" | "op_xor" => builtin_xor(args),
            "element_of" | "elementof" | "∈" | "is_element_of" => builtin_element_of(args),
            "rows" => builtin_rows(args),
            "cols" => builtin_cols(args),
            "length" => builtin_length(args),
            "last" => builtin_last(args, self.origin),
            "identity" => builtin_identity(args),
            "diag" => builtin_diag(args),
            "submatrix" => builtin_submatrix(args, self.origin),
            "augment" => builtin_augment(args),
            "stack" => builtin_stack(args),
            "reverse" => builtin_reverse(args),
            "matrix" => self.eval_matrix_builtin(args, ctx),
            "transpose" | "op_transpose" | "matrix_transpose" | "ᵀ" | "transpose_op" => {
                builtin_transpose(args)
            }
            "det" | "determinant" | "op_det" => builtin_determinant(args),
            "inverse" | "inv" | "matrix_inverse" | "op_inverse" | "m_inv" => builtin_inverse(args),
            "matrow" | "matrixrow" | "matrix_row" | "row_selector" | "row" | "op_matrow" => {
                builtin_matrow(args, self.origin)
            }
            "matcol" | "matrixcol" | "matrix_column" | "column_selector" | "col" | "column"
            | "op_matcol" => builtin_matcol(args, self.origin),
            "tr" | "trace" => builtin_trace(args),
            "rank" => builtin_rank(args),
            "rref" => builtin_rref(args),
            "norm1" => builtin_norm(args, MatrixNorm::One),
            "norm2" => builtin_norm(args, MatrixNorm::Two),
            "norme" => builtin_norm(args, MatrixNorm::Euclidean),
            "normi" => builtin_norm(args, MatrixNorm::Infinity),
            "cond1" => builtin_cond(args, MatrixNorm::One),
            "cond2" => builtin_cond(args, MatrixNorm::Two),
            "conde" => builtin_cond(args, MatrixNorm::Euclidean),
            "condi" => builtin_cond(args, MatrixNorm::Infinity),
            "lsolve" => builtin_lsolve(args),
            "lu" => builtin_lu(args),
            "qr" => builtin_qr(args),
            "cholesky" => builtin_cholesky(args),
            "svd" => builtin_svd(args),
            "svds" => builtin_svds(args),
            "geninv" => builtin_geninv(args),
            "eigenvals" => builtin_eigenvals(args),
            "eigenvecs" => builtin_eigenvecs(args),
            "eigenvec" => builtin_eigenvec(args),
            "sort" => builtin_sort(args),
            "csort" => builtin_csort(args, self.origin),
            "rsort" => builtin_rsort(args, self.origin),
            "match" => builtin_match(args, self.origin),
            "lookup" => builtin_lookup(args, self.origin),
            "vlookup" => builtin_vlookup(args, self.origin),
            "hlookup" => builtin_hlookup(args, self.origin),
            "vhlookup" => builtin_vhlookup(args, self.origin),
            "gcd" => builtin_gcd(args),
            "lcm" => builtin_lcm(args),
            "dot" => builtin_dot(args),
            "cross" | "cross_product" | "crossprod" | "×" | "op_cross" => builtin_cross(args),
            "values" => builtin_values(args),
            "sum" => builtin_sum_product(name, args, false),
            "product" => builtin_sum_product(name, args, true),
            "vector_sum" | "vectorsum" | "vsum" | "sigmasum" | "∑" | "op_sigmasum" => {
                builtin_sigma_sum_product(name, args, false)
            }
            "vector_product" | "vectorproduct" | "sigmaproduct" | "∏" | "op_sigmaproduct" => {
                builtin_sigma_sum_product(name, args, true)
            }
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

    fn eval_matrix_builtin(
        &self,
        args: &[Value],
        ctx: &EvalContext<'_>,
    ) -> Result<Value, ValueError> {
        if args.len() != 3 {
            return Err(wrong_arity("matrix", "3", args.len()));
        }
        if let Some(sentinel) = sentinel_many(args.iter()) {
            return Ok(sentinel);
        }
        let function = match &args[2] {
            Value::Function(function) => Arc::clone(function),
            other => {
                return Err(ValueError::TypeMismatch {
                    expected: "a function",
                    found: other.kind(),
                });
            }
        };
        let scalar_ctx = ctx.scalar();
        linalg::matrix_from_fn(&args[0], &args[1], |row, col| {
            self.call_function(
                "matrix",
                Arc::clone(&function),
                vec![
                    Value::Number(Number::Real(row as f64)),
                    Value::Number(Number::Real(col as f64)),
                ],
                &scalar_ctx,
            )
        })
    }
}

impl Environment {
    fn calculus_tolerance(&self) -> Result<f64, CalculusError> {
        match self.vars.get("TOL") {
            None => Ok(DEFAULT_TOLERANCE),
            Some(Value::Number(Number::Real(tol)))
                if tol.is_finite() && *tol > 0.0 && *tol < 1.0 =>
            {
                Ok(*tol)
            }
            Some(_) => Err(CalculusError::ValueError(ValueError::InvalidArgument(
                "TOL must be a dimensionless real number in (0, 1)".into(),
            ))),
        }
    }

    fn lookup_bound_variable(&self, name: &str, ctx: &EvalContext<'_>) -> Option<Value> {
        if let Some(value) = binding_value(name, ctx) {
            return Some(value.clone());
        }
        if let Some(value) = lookup_scoped(name, ctx) {
            return Some(value);
        }
        if ctx.frame.is_none() {
            self.vars.get(name).cloned()
        } else {
            None
        }
    }

    fn eval_bound_body(
        &self,
        body: &Expr,
        ctx: &EvalContext<'_>,
        var: &str,
        value: Value,
    ) -> Result<Value, CalculusError> {
        let mut bindings = Vec::with_capacity(ctx.bindings.len() + 1);
        bindings.extend_from_slice(ctx.bindings);
        bindings.push(BindingFrame {
            name: var.to_string(),
            value,
        });
        let inner = EvalContext {
            bindings: &bindings,
            ..*ctx
        };
        self.eval_in(body, &inner)
            .map_err(CalculusError::ValueError)
    }

    fn eval_body_sample(
        &self,
        body: &Expr,
        ctx: &EvalContext<'_>,
        sample: &CalculusSample<'_>,
        x: f64,
        body_dim: &mut Option<Dimension>,
    ) -> Result<Number, CalculusError> {
        let number = Number::real(x).map_err(CalculusError::ValueError)?;
        let value = Value::quantity(number, sample.dim, sample.display.clone())
            .map_err(CalculusError::ValueError)?;
        let result = self.eval_bound_body(body, ctx, sample.var, value)?;
        let (number, observed) = scalar_from_value(&result)?;
        match *body_dim {
            None => *body_dim = Some(observed),
            Some(existing) if existing != observed => {
                return Err(CalculusError::ValueError(ValueError::DimensionMismatch));
            }
            Some(_) => {}
        }
        Ok(number)
    }

    fn eval_calculus_bound(
        &self,
        bound: &CalculusBound,
        ctx: &EvalContext<'_>,
    ) -> Result<EvaluatedBound, CalculusError> {
        match bound {
            CalculusBound::NegInfinity => Ok(EvaluatedBound::NegInfinity),
            CalculusBound::PosInfinity => Ok(EvaluatedBound::PosInfinity),
            CalculusBound::Finite(expr) => {
                let value = self.eval_in(expr, ctx).map_err(CalculusError::ValueError)?;
                if value.is_error() || value.is_undefined() {
                    return Err(CalculusError::Sentinel(value));
                }
                let endpoint = real_endpoint(&value).map_err(CalculusError::ValueError)?;
                Ok(EvaluatedBound::Finite(endpoint))
            }
        }
    }

    fn eval_derivative(
        &self,
        var: &str,
        order: u8,
        body: &Expr,
        ctx: &EvalContext<'_>,
    ) -> Result<Value, CalculusError> {
        validate_calculus_variable(var)?;
        if !(1..=MAX_DERIVATIVE_ORDER).contains(&order) {
            return Err(CalculusError::ValueError(ValueError::InvalidArgument(
                format!("derivative order must be between 1 and {MAX_DERIVATIVE_ORDER}"),
            )));
        }
        let var_value = self.lookup_bound_variable(var, ctx).ok_or_else(|| {
            CalculusError::ValueError(ValueError::UndefinedVariable(var.to_string()))
        })?;
        if var_value.is_error() || var_value.is_undefined() {
            return Err(CalculusError::Sentinel(var_value));
        }
        let center = real_endpoint(&var_value).map_err(CalculusError::ValueError)?;
        let tol = self.calculus_tolerance()?;
        let var_dim = center.dim;
        let sample_spec = CalculusSample {
            var,
            dim: var_dim,
            display: center.display,
        };
        let mut body_dim: Option<Dimension> = None;
        let result = {
            let mut sample =
                |x: f64| self.eval_body_sample(body, ctx, &sample_spec, x, &mut body_dim);
            calculus::derivative(&mut sample, center.si, order, tol)?
        };
        let body_dim = body_dim.ok_or_else(|| {
            CalculusError::ValueError(ValueError::InvalidArgument(
                "derivative body produced no samples".into(),
            ))
        })?;
        let order_i8 = i8::try_from(order).map_err(|_| {
            CalculusError::ValueError(ValueError::InvalidArgument(
                "derivative order out of range".into(),
            ))
        })?;
        let divisor = var_dim
            .checked_powi(order_i8)
            .ok_or(ValueError::DimensionOverflow)?;
        let result_dim = body_dim
            .checked_div(divisor)
            .ok_or(ValueError::DimensionOverflow)?;
        Value::quantity(result, result_dim, None).map_err(CalculusError::ValueError)
    }

    fn eval_gradient(
        &self,
        vars: &[String],
        body: &Expr,
        ctx: &EvalContext<'_>,
    ) -> Result<Value, CalculusError> {
        if vars.is_empty() {
            return Err(CalculusError::ValueError(ValueError::InvalidArgument(
                "gradient requires at least one variable".into(),
            )));
        }
        let mut seen = HashSet::with_capacity(vars.len());
        for var in vars {
            validate_calculus_variable(var)?;
            if !seen.insert(var.as_str()) {
                return Err(CalculusError::ValueError(ValueError::InvalidArgument(
                    format!("duplicate gradient variable: {var}"),
                )));
            }
        }
        let mut components = Vec::with_capacity(vars.len());
        for var in vars {
            components.push(self.eval_derivative(var, 1, body, ctx)?);
        }
        Value::vector(components).map_err(CalculusError::ValueError)
    }

    fn eval_integral(
        &self,
        var: &str,
        lower: &CalculusBound,
        upper: &CalculusBound,
        body: &Expr,
        algorithm: IntegrationAlgorithm,
        ctx: &EvalContext<'_>,
    ) -> Result<Value, CalculusError> {
        validate_calculus_variable(var)?;
        let lower_bound = self.eval_calculus_bound(lower, ctx)?;
        let upper_bound = self.eval_calculus_bound(upper, ctx)?;
        let var_env = self.optional_variable_endpoint(var, ctx)?;

        let mut resolved_dim = Dimension::DIMENSIONLESS;
        let mut resolved_display: Option<String> = None;
        if let Some(endpoint) = &var_env {
            merge_dimension(
                &mut resolved_dim,
                &mut resolved_display,
                endpoint.dim,
                endpoint.display.clone(),
            )?;
        }
        if let EvaluatedBound::Finite(endpoint) = &lower_bound {
            merge_dimension(
                &mut resolved_dim,
                &mut resolved_display,
                endpoint.dim,
                endpoint.display.clone(),
            )?;
        }
        if let EvaluatedBound::Finite(endpoint) = &upper_bound {
            merge_dimension(
                &mut resolved_dim,
                &mut resolved_display,
                endpoint.dim,
                endpoint.display.clone(),
            )?;
        }
        let lower_endpoint = integral_endpoint(&lower_bound, resolved_dim)?;
        let upper_endpoint = integral_endpoint(&upper_bound, resolved_dim)?;
        let tol = self.calculus_tolerance()?;
        let sample_spec = CalculusSample {
            var,
            dim: resolved_dim,
            display: resolved_display,
        };
        let mut body_dim: Option<Dimension> = None;
        let result = {
            let mut sample =
                |x: f64| self.eval_body_sample(body, ctx, &sample_spec, x, &mut body_dim);
            calculus::integrate(&mut sample, lower_endpoint, upper_endpoint, algorithm, tol)?
        };
        if body_dim.is_none() {
            let probe = match (lower_endpoint, upper_endpoint) {
                (IntegralEndpoint::Finite(a), _) => a,
                (_, IntegralEndpoint::Finite(b)) => b,
                _ => 0.0,
            };
            let _ = self.eval_body_sample(body, ctx, &sample_spec, probe, &mut body_dim)?;
        }
        let body_dim = body_dim.ok_or_else(|| {
            CalculusError::ValueError(ValueError::InvalidArgument(
                "integrand produced no samples".into(),
            ))
        })?;
        let result_dim = body_dim
            .checked_mul(resolved_dim)
            .ok_or(ValueError::DimensionOverflow)?;
        Value::quantity(result, result_dim, None).map_err(CalculusError::ValueError)
    }

    fn eval_iteration(
        &self,
        var: &str,
        domain: &IterationDomain,
        body: &Expr,
        product: bool,
        ctx: &EvalContext<'_>,
    ) -> Result<Value, CalculusError> {
        validate_calculus_variable(var)?;
        let mut accumulator: Option<Value> = None;
        match domain {
            IterationDomain::Integer { lower, upper } => {
                let lower_value = self
                    .eval_in(lower, ctx)
                    .map_err(CalculusError::ValueError)?;
                let upper_value = self
                    .eval_in(upper, ctx)
                    .map_err(CalculusError::ValueError)?;
                let lower_int = integer_bound(&lower_value, "lower")?;
                let upper_int = integer_bound(&upper_value, "upper")?;
                if lower_int <= upper_int {
                    let count = i128::from(upper_int) - i128::from(lower_int) + 1;
                    if count > MAX_ITERATIONS as i128 {
                        return Err(CalculusError::ValueError(
                            ValueError::IterationLimitExceeded {
                                limit: MAX_ITERATIONS,
                            },
                        ));
                    }
                    for offset in 0..count as usize {
                        let index = lower_int + offset as i64;
                        let bound = Value::Number(
                            Number::real(index as f64).map_err(CalculusError::ValueError)?,
                        );
                        let term = self.eval_bound_body(body, ctx, var, bound)?;
                        accumulator = accumulate_iteration(accumulator, term, product)?;
                    }
                }
            }
            IterationDomain::Range(domain_expr) => {
                let domain_value = self
                    .eval_in(domain_expr, ctx)
                    .map_err(CalculusError::ValueError)?;
                if domain_value.is_error() || domain_value.is_undefined() {
                    return Err(CalculusError::Sentinel(domain_value));
                }
                match domain_value {
                    Value::Range(range) => {
                        let len = range.len();
                        if len > MAX_ITERATIONS {
                            return Err(CalculusError::ValueError(
                                ValueError::IterationLimitExceeded {
                                    limit: MAX_ITERATIONS,
                                },
                            ));
                        }
                        for index in 0..len {
                            let item = range.element(index).map_err(CalculusError::ValueError)?;
                            let term = self.eval_bound_body(body, ctx, var, item)?;
                            accumulator = accumulate_iteration(accumulator, term, product)?;
                        }
                    }
                    Value::Vector(items) => {
                        if items.len() > MAX_ITERATIONS {
                            return Err(CalculusError::ValueError(
                                ValueError::IterationLimitExceeded {
                                    limit: MAX_ITERATIONS,
                                },
                            ));
                        }
                        for item in items {
                            let term = self.eval_bound_body(body, ctx, var, item)?;
                            accumulator = accumulate_iteration(accumulator, term, product)?;
                        }
                    }
                    other => {
                        return Err(CalculusError::ValueError(ValueError::TypeMismatch {
                            expected: "a range or vector",
                            found: other.kind(),
                        }));
                    }
                }
            }
        }
        Ok(accumulator.unwrap_or(Value::Number(Number::Real(if product { 1.0 } else { 0.0 }))))
    }

    fn eval_limit(
        &self,
        var: &str,
        target: &CalculusBound,
        direction: LimitDirection,
        body: &Expr,
        ctx: &EvalContext<'_>,
    ) -> Result<Value, CalculusError> {
        validate_calculus_variable(var)?;
        let target_bound = self.eval_calculus_bound(target, ctx)?;
        let var_env = self.optional_variable_endpoint(var, ctx)?;

        let mut resolved_dim = Dimension::DIMENSIONLESS;
        let mut resolved_display: Option<String> = None;
        if let Some(endpoint) = &var_env {
            merge_dimension(
                &mut resolved_dim,
                &mut resolved_display,
                endpoint.dim,
                endpoint.display.clone(),
            )?;
        }
        if let EvaluatedBound::Finite(endpoint) = &target_bound {
            merge_dimension(
                &mut resolved_dim,
                &mut resolved_display,
                endpoint.dim,
                endpoint.display.clone(),
            )?;
        }
        let tol = self.calculus_tolerance()?;
        let sample_spec = CalculusSample {
            var,
            dim: resolved_dim,
            display: resolved_display,
        };
        let mut body_dim: Option<Dimension> = None;
        let run_probe = |probe: LimitProbe,
                         body_dim: &mut Option<Dimension>|
         -> Result<Number, CalculusError> {
            match probe {
                LimitProbe::Finite { target, side } => {
                    let h0 = 0.25 * (target.abs() * 1e-4).max(1.0);
                    let dim_slot = body_dim;
                    let mut sample = |h: f64| {
                        self.eval_body_sample(
                            body,
                            ctx,
                            &sample_spec,
                            target + side * h,
                            &mut *dim_slot,
                        )
                    };
                    calculus::limit_extrapolate(&mut sample, h0, tol)
                }
                LimitProbe::Infinite { sign } => {
                    let dim_slot = body_dim;
                    let mut sample = |h: f64| {
                        self.eval_body_sample(body, ctx, &sample_spec, sign / h, &mut *dim_slot)
                    };
                    calculus::limit_extrapolate(&mut sample, 0.25, tol)
                }
            }
        };
        let result = match target_bound {
            EvaluatedBound::Finite(endpoint) => match direction {
                LimitDirection::Left => run_probe(
                    LimitProbe::Finite {
                        target: endpoint.si,
                        side: -1.0,
                    },
                    &mut body_dim,
                )?,
                LimitDirection::Right => run_probe(
                    LimitProbe::Finite {
                        target: endpoint.si,
                        side: 1.0,
                    },
                    &mut body_dim,
                )?,
                LimitDirection::TwoSided => {
                    let left = run_probe(
                        LimitProbe::Finite {
                            target: endpoint.si,
                            side: -1.0,
                        },
                        &mut body_dim,
                    )?;
                    let right = run_probe(
                        LimitProbe::Finite {
                            target: endpoint.si,
                            side: 1.0,
                        },
                        &mut body_dim,
                    )?;
                    let difference = left.checked_sub(right)?.magnitude()?;
                    let scale = left.magnitude()?.max(right.magnitude()?.max(1.0));
                    if difference > tol * scale {
                        return Err(CalculusError::ValueError(ValueError::ConvergenceFailure(
                            "two-sided limit does not exist: left and right estimates differ"
                                .into(),
                        )));
                    }
                    left.checked_add(right)?.checked_div(Number::real(2.0)?)?
                }
            },
            EvaluatedBound::PosInfinity => {
                run_probe(LimitProbe::Infinite { sign: 1.0 }, &mut body_dim)?
            }
            EvaluatedBound::NegInfinity => {
                run_probe(LimitProbe::Infinite { sign: -1.0 }, &mut body_dim)?
            }
        };
        let body_dim = body_dim.ok_or_else(|| {
            CalculusError::ValueError(ValueError::InvalidArgument(
                "limit body produced no samples".into(),
            ))
        })?;
        Value::quantity(result, body_dim, None).map_err(CalculusError::ValueError)
    }

    fn optional_variable_endpoint(
        &self,
        name: &str,
        ctx: &EvalContext<'_>,
    ) -> Result<Option<RealEndpoint>, CalculusError> {
        match self.lookup_bound_variable(name, ctx) {
            None => Ok(None),
            Some(value) => {
                if value.is_error() || value.is_undefined() {
                    return Err(CalculusError::Sentinel(value));
                }
                real_endpoint(&value)
                    .map(Some)
                    .map_err(CalculusError::ValueError)
            }
        }
    }
}

enum EvaluatedBound {
    Finite(RealEndpoint),
    NegInfinity,
    PosInfinity,
}

enum LimitProbe {
    Finite { target: f64, side: f64 },
    Infinite { sign: f64 },
}

fn map_calculus(result: Result<Value, CalculusError>) -> Result<Value, ValueError> {
    match result {
        Ok(value) => Ok(value),
        Err(CalculusError::Sentinel(value)) => Ok(value),
        Err(CalculusError::ValueError(error)) => Err(error),
    }
}

fn scalar_from_value(value: &Value) -> Result<(Number, Dimension), CalculusError> {
    match value {
        Value::Number(number) => Ok((*number, Dimension::DIMENSIONLESS)),
        Value::Quantity(quantity) => Ok((quantity.value, quantity.dim)),
        Value::Error(_) | Value::Undefined => Err(CalculusError::Sentinel(value.clone())),
        other => Err(CalculusError::ValueError(ValueError::TypeMismatch {
            expected: "a number or quantity",
            found: other.kind(),
        })),
    }
}

fn validate_calculus_variable(name: &str) -> Result<(), CalculusError> {
    if !is_valid_identifier(name) || is_reserved_name(name) {
        return Err(CalculusError::ValueError(ValueError::InvalidArgument(
            format!("invalid calculus variable name: {name}"),
        )));
    }
    Ok(())
}

fn merge_dimension(
    resolved_dim: &mut Dimension,
    resolved_display: &mut Option<String>,
    dim: Dimension,
    display: Option<String>,
) -> Result<(), CalculusError> {
    if dim.is_dimensionless() {
        return Ok(());
    }
    if resolved_dim.is_dimensionless() {
        *resolved_dim = dim;
        *resolved_display = display;
        Ok(())
    } else if *resolved_dim == dim {
        if resolved_display.is_none() {
            *resolved_display = display;
        }
        Ok(())
    } else {
        Err(CalculusError::ValueError(ValueError::DimensionMismatch))
    }
}

fn integral_endpoint(
    bound: &EvaluatedBound,
    resolved_dim: Dimension,
) -> Result<IntegralEndpoint, CalculusError> {
    match bound {
        EvaluatedBound::NegInfinity => Ok(IntegralEndpoint::NegInfinity),
        EvaluatedBound::PosInfinity => Ok(IntegralEndpoint::PosInfinity),
        EvaluatedBound::Finite(endpoint) => {
            if endpoint.dim != resolved_dim && !endpoint.dim.is_dimensionless() {
                return Err(CalculusError::ValueError(ValueError::DimensionMismatch));
            }
            Ok(IntegralEndpoint::Finite(endpoint.si))
        }
    }
}

fn integer_bound(value: &Value, label: &'static str) -> Result<i64, CalculusError> {
    if value.is_error() || value.is_undefined() {
        return Err(CalculusError::Sentinel(value.clone()));
    }
    match value {
        Value::Number(Number::Real(x)) => {
            const MAX_EXACT_INTEGER: f64 = 9_007_199_254_740_992.0;
            if !x.is_finite() || x.fract() != 0.0 || x.abs() > MAX_EXACT_INTEGER {
                return Err(CalculusError::ValueError(ValueError::InvalidArgument(
                    format!("{label} bound must be a finite integer"),
                )));
            }
            Ok(*x as i64)
        }
        Value::Number(Number::Complex(_)) => {
            Err(CalculusError::ValueError(ValueError::TypeMismatch {
                expected: "a real integer",
                found: ValueKind::Number,
            }))
        }
        Value::Quantity(_) => Err(CalculusError::ValueError(ValueError::DimensionMismatch)),
        other => Err(CalculusError::ValueError(ValueError::TypeMismatch {
            expected: "a real integer",
            found: other.kind(),
        })),
    }
}

fn accumulate_iteration(
    accumulator: Option<Value>,
    value: Value,
    product: bool,
) -> Result<Option<Value>, CalculusError> {
    if value.is_error() || value.is_undefined() {
        return Err(CalculusError::Sentinel(value));
    }
    if !matches!(value, Value::Number(_) | Value::Quantity(_)) {
        return Err(CalculusError::ValueError(ValueError::TypeMismatch {
            expected: "a number or quantity",
            found: value.kind(),
        }));
    }
    match accumulator {
        None => Ok(Some(value)),
        Some(current) => {
            let next = if product {
                current.checked_mul(&value)?
            } else {
                current.checked_add(&value)?
            };
            Ok(Some(next))
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ValueArrayShape {
    Vector(usize),
    Matrix(usize, usize),
}

enum PreparedBoundCall {
    NotBound,
    Sentinel(Box<Value>),
    Function(Arc<FunctionValue>, Vec<Value>),
}

enum IfDecision {
    Select(bool),
    Return(Box<Value>),
    Vectorized(ValueArrayShape, Box<Value>),
}

fn is_vectorize_name(name: &str) -> bool {
    name == "→"
        || name.eq_ignore_ascii_case("vectorize")
        || name.eq_ignore_ascii_case("vectorise")
        || name.eq_ignore_ascii_case("op_vectorize")
}

#[inline(never)]
fn apply_binary_op(op: BinOp, left: &Value, right: &Value) -> Result<Value, ValueError> {
    match op {
        BinOp::Add => left.checked_add(right),
        BinOp::Sub => left.checked_sub(right),
        BinOp::Mul => left.checked_mul(right),
        BinOp::Div => left.checked_div(right),
        BinOp::Pow => match (left, right) {
            (Value::Matrix(_), Value::Number(Number::Real(x))) if *x == -1.0 => {
                left.checked_inverse()
            }
            _ => left.checked_pow(right),
        },
    }
}

impl ValueArrayShape {
    fn len(self) -> usize {
        match self {
            Self::Vector(len) => len,
            Self::Matrix(rows, cols) => rows * cols,
        }
    }
}

fn is_array_value(value: &Value) -> bool {
    matches!(value, Value::Vector(_) | Value::Matrix(_))
}

fn array_shape(value: &Value) -> Option<ValueArrayShape> {
    match value {
        Value::Vector(items) => Some(ValueArrayShape::Vector(items.len())),
        Value::Matrix(matrix) => Some(ValueArrayShape::Matrix(matrix.rows, matrix.cols)),
        _ => None,
    }
}

fn array_element_at(value: &Value, index: usize) -> Result<Value, ValueError> {
    match value {
        Value::Vector(items) => items
            .get(index)
            .cloned()
            .ok_or_else(|| ValueError::InvalidArgument("vector index out of range".into())),
        Value::Matrix(matrix) => {
            validate_matrix(matrix)?;
            matrix
                .data
                .get(index)
                .cloned()
                .ok_or_else(|| ValueError::InvalidArgument("matrix index out of range".into()))
        }
        other => Ok(other.clone()),
    }
}

fn build_array(shape: ValueArrayShape, data: Vec<Value>) -> Result<Value, ValueError> {
    match shape {
        ValueArrayShape::Vector(_) => Value::vector(data),
        ValueArrayShape::Matrix(rows, cols) => Value::matrix(rows, cols, data),
    }
}

fn broadcast_value_shape(lhs: &Value, rhs: &Value) -> Result<Option<ValueArrayShape>, ValueError> {
    let lhs_shape = array_shape(lhs);
    let rhs_shape = array_shape(rhs);
    match (lhs_shape, rhs_shape) {
        (None, None) => Ok(None),
        (Some(shape), None) | (None, Some(shape)) => Ok(Some(shape)),
        (Some(a), Some(b)) if a == b => Ok(Some(a)),
        (Some(_), Some(_)) => Err(ValueError::InvalidArgument(
            "vectorized arguments must have conforming shapes".into(),
        )),
    }
}

fn vectorized_binary_values(
    lhs: &Value,
    rhs: &Value,
    mut op: impl FnMut(&Value, &Value) -> Result<Value, ValueError>,
) -> Result<Value, ValueError> {
    if let Some(sentinel) = sentinel_single(lhs) {
        return Ok(sentinel);
    }
    if let Some(sentinel) = sentinel_single(rhs) {
        return Ok(sentinel);
    }
    let Some(shape) = broadcast_value_shape(lhs, rhs)? else {
        return op(lhs, rhs);
    };
    let mut data = Vec::with_capacity(shape.len());
    for index in 0..shape.len() {
        let left = array_element_at(lhs, index)?;
        let right = array_element_at(rhs, index)?;
        data.push(op(&left, &right)?);
    }
    build_array(shape, data)
}

fn vectorized_binary(op: BinOp, lhs: &Value, rhs: &Value) -> Result<Value, ValueError> {
    vectorized_binary_values(lhs, rhs, |a, b| match op {
        BinOp::Add => a.checked_add(b),
        BinOp::Sub => a.checked_sub(b),
        BinOp::Mul => a.checked_mul(b),
        BinOp::Div => a.checked_div(b),
        BinOp::Pow => a.checked_pow(b),
    })
}

fn vectorized_select(
    shape: ValueArrayShape,
    condition: &Value,
    then_value: &Value,
    else_value: &Value,
) -> Result<Value, ValueError> {
    for branch in [then_value, else_value] {
        if let Some(branch_shape) = array_shape(branch)
            && branch_shape != shape
        {
            return Err(ValueError::InvalidArgument(
                "vectorized arguments must have conforming shapes".into(),
            ));
        }
    }
    let mut data = Vec::with_capacity(shape.len());
    for index in 0..shape.len() {
        let cond = array_element_at(condition, index)?;
        let Value::Bool(flag) = cond else {
            return Err(ValueError::TypeMismatch {
                expected: "a boolean",
                found: cond.kind(),
            });
        };
        let chosen = if flag {
            array_element_at(then_value, index)?
        } else {
            array_element_at(else_value, index)?
        };
        if let Some(sentinel) = sentinel_single(&chosen) {
            return Ok(sentinel);
        }
        data.push(chosen);
    }
    build_array(shape, data)
}

fn map_unary_value(
    value: &Value,
    mut op: impl FnMut(&Value) -> Result<Value, ValueError>,
) -> Result<Value, ValueError> {
    if let Some(sentinel) = sentinel_single(value) {
        return Ok(sentinel);
    }
    let Some(shape) = array_shape(value) else {
        return op(value);
    };
    let mut data = Vec::with_capacity(shape.len());
    for index in 0..shape.len() {
        let item = array_element_at(value, index)?;
        data.push(op(&item)?);
    }
    build_array(shape, data)
}

fn map_over_value_args(
    values: &[Value],
    mut op: impl FnMut(Vec<Value>) -> Result<Value, ValueError>,
) -> Result<Value, ValueError> {
    let mut shape: Option<ValueArrayShape> = None;
    for value in values {
        if let Some(candidate) = array_shape(value) {
            match shape {
                Some(existing) if existing != candidate => {
                    return Err(ValueError::InvalidArgument(
                        "vectorized arguments must have conforming shapes".into(),
                    ));
                }
                Some(_) => {}
                None => shape = Some(candidate),
            }
        }
    }
    let Some(shape) = shape else {
        return op(values.to_vec());
    };
    let mut data = Vec::with_capacity(shape.len());
    for index in 0..shape.len() {
        let mut scalar_args = Vec::with_capacity(values.len());
        for value in values {
            scalar_args.push(if is_array_value(value) {
                array_element_at(value, index)?
            } else {
                value.clone()
            });
        }
        data.push(op(scalar_args)?);
    }
    build_array(shape, data)
}

fn builtin_factorial(args: &[Value]) -> Result<Value, ValueError> {
    let value = one_arg("factorial", args)?;
    value.checked_factorial()
}

fn builtin_percent(args: &[Value]) -> Result<Value, ValueError> {
    let value = one_arg("percent", args)?;
    value.checked_percent()
}

fn builtin_xor(args: &[Value]) -> Result<Value, ValueError> {
    if args.len() != 2 {
        return Err(wrong_arity("xor", "2", args.len()));
    }
    if let Some(sentinel) = sentinel_many(args.iter()) {
        return Ok(sentinel);
    }
    match (&args[0], &args[1]) {
        (Value::Bool(a), Value::Bool(b)) => Ok(Value::Bool(*a ^ *b)),
        (Value::Bool(_), other) => Err(ValueError::TypeMismatch {
            expected: "a boolean",
            found: other.kind(),
        }),
        (other, _) => Err(ValueError::TypeMismatch {
            expected: "a boolean",
            found: other.kind(),
        }),
    }
}

fn builtin_element_of(args: &[Value]) -> Result<Value, ValueError> {
    if args.len() != 2 {
        return Err(wrong_arity("element_of", "2", args.len()));
    }
    if let Some(sentinel) = sentinel_many(args.iter()) {
        return Ok(sentinel);
    }
    let Value::String(set) = &args[1] else {
        return Err(ValueError::TypeMismatch {
            expected: "a string",
            found: args[1].kind(),
        });
    };
    let set_key = set.trim().to_ascii_lowercase();
    let is_complex = matches!(args[0], Value::Number(Number::Complex(_)));
    let is_real = matches!(args[0], Value::Number(Number::Real(_)));
    let is_quantity = matches!(args[0], Value::Quantity(_));
    let result = match set_key.as_str() {
        "the integers" | "integers" | "z" | "ℤ" => {
            is_real && matches!(args[0], Value::Number(Number::Real(x)) if x.fract() == 0.0)
        }
        "the real numbers" | "real numbers" | "reals" | "real" | "r" | "ℝ" => is_real,
        "the rational numbers" | "rational numbers" | "rationals" | "q" | "ℚ" => {
            is_real && !is_complex
        }
        "the complex numbers" | "complex numbers" | "complex" | "c" | "ℂ" => {
            (is_real || is_complex) && !is_quantity
        }
        _ => return Err(ValueError::InvalidArgument("invalid argument".into())),
    };
    Ok(Value::Bool(result))
}

fn checked_origin_index(
    value: &Value,
    origin: i64,
    len: usize,
    axis: &'static str,
) -> Result<usize, ValueError> {
    match value {
        Value::Number(Number::Real(x)) => {
            if x.fract() != 0.0 {
                return Err(ValueError::TypeMismatch {
                    expected: "an integer index",
                    found: ValueKind::Number,
                });
            }
            if *x < i64::MIN as f64 || *x > i64::MAX as f64 {
                return Err(ValueError::IndexOutOfBounds {
                    axis,
                    index: usize::MAX,
                    len,
                });
            }
            let index = *x as i64;
            let max = origin + len as i64 - 1;
            if index < origin || index > max {
                let encoded = if index < 0 {
                    usize::MAX
                } else {
                    usize::try_from(index).unwrap_or(usize::MAX)
                };
                return Err(ValueError::IndexOutOfBounds {
                    axis,
                    index: encoded,
                    len,
                });
            }
            Ok((index - origin) as usize)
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

fn builtin_last(args: &[Value], origin: i64) -> Result<Value, ValueError> {
    let value = one_arg("last", args)?;
    linalg::last(value, origin)
}

fn builtin_identity(args: &[Value]) -> Result<Value, ValueError> {
    let value = one_arg("identity", args)?;
    linalg::identity(value)
}

fn builtin_diag(args: &[Value]) -> Result<Value, ValueError> {
    let value = one_arg("diag", args)?;
    linalg::diag(value)
}

fn builtin_submatrix(args: &[Value], origin: i64) -> Result<Value, ValueError> {
    if args.len() != 5 {
        return Err(wrong_arity("submatrix", "5", args.len()));
    }
    if let Some(sentinel) = sentinel_many(args.iter()) {
        return Ok(sentinel);
    }
    let column_matrix;
    let matrix = match &args[0] {
        Value::Matrix(matrix) => matrix,
        Value::Vector(items) => {
            column_matrix = crate::value::Matrix::new(items.len(), 1, items.clone())?;
            &column_matrix
        }
        other => {
            return Err(ValueError::TypeMismatch {
                expected: "a matrix",
                found: other.kind(),
            });
        }
    };
    linalg::submatrix(matrix, &args[1], &args[2], &args[3], &args[4], origin)
}

fn builtin_augment(args: &[Value]) -> Result<Value, ValueError> {
    if args.is_empty() {
        return Err(wrong_arity("augment", "at least 1", 0));
    }
    linalg::augment(args)
}

fn builtin_stack(args: &[Value]) -> Result<Value, ValueError> {
    if args.is_empty() {
        return Err(wrong_arity("stack", "at least 1", 0));
    }
    linalg::stack(args)
}

fn builtin_reverse(args: &[Value]) -> Result<Value, ValueError> {
    let value = one_arg("reverse", args)?;
    linalg::reverse(value)
}

fn builtin_determinant(args: &[Value]) -> Result<Value, ValueError> {
    let value = one_arg("det", args)?;
    linalg::determinant(value)
}

fn builtin_inverse(args: &[Value]) -> Result<Value, ValueError> {
    let value = one_arg("inverse", args)?;
    linalg::inverse(value)
}

fn row_col_selector(args: &[Value], origin: i64, row: bool) -> Result<Value, ValueError> {
    let name = if row { "matrow" } else { "matcol" };
    if args.len() != 2 {
        return Err(wrong_arity(name, "2", args.len()));
    }
    if let Some(sentinel) = sentinel_many(args.iter()) {
        return Ok(sentinel);
    }
    let (array_arg, index_arg) = if is_array_value(&args[0]) && !is_array_value(&args[1]) {
        (&args[0], &args[1])
    } else if is_array_value(&args[1]) && !is_array_value(&args[0]) {
        (&args[1], &args[0])
    } else {
        (&args[0], &args[1])
    };
    match array_arg {
        Value::Matrix(matrix) => {
            validate_matrix(matrix)?;
            if row {
                let index = checked_origin_index(index_arg, origin, matrix.rows, "row")?;
                let start = index * matrix.cols;
                Value::vector(matrix.data[start..start + matrix.cols].to_vec())
            } else {
                let index = checked_origin_index(index_arg, origin, matrix.cols, "column")?;
                let mut data = Vec::with_capacity(matrix.rows);
                for r in 0..matrix.rows {
                    data.push(matrix.data[r * matrix.cols + index].clone());
                }
                Value::vector(data)
            }
        }
        Value::Vector(items) => {
            if row {
                let index = checked_origin_index(index_arg, origin, items.len(), "row")?;
                Ok(items[index].clone())
            } else {
                let _index = checked_origin_index(index_arg, origin, 1, "column")?;
                Value::vector(items.clone())
            }
        }
        other => Err(ValueError::TypeMismatch {
            expected: "a matrix or vector",
            found: other.kind(),
        }),
    }
}

fn builtin_matrow(args: &[Value], origin: i64) -> Result<Value, ValueError> {
    row_col_selector(args, origin, true)
}

fn builtin_matcol(args: &[Value], origin: i64) -> Result<Value, ValueError> {
    row_col_selector(args, origin, false)
}

fn builtin_trace(args: &[Value]) -> Result<Value, ValueError> {
    let value = one_arg("tr", args)?;
    linalg::trace(value)
}

fn builtin_rank(args: &[Value]) -> Result<Value, ValueError> {
    let value = one_arg("rank", args)?;
    linalg::rank(value)
}

fn builtin_rref(args: &[Value]) -> Result<Value, ValueError> {
    let value = one_arg("rref", args)?;
    linalg::rref(value)
}

fn builtin_norm(args: &[Value], kind: MatrixNorm) -> Result<Value, ValueError> {
    let value = one_arg("norm", args)?;
    linalg::norm_of(value, kind)
}

fn builtin_cond(args: &[Value], kind: MatrixNorm) -> Result<Value, ValueError> {
    let value = one_arg("cond", args)?;
    linalg::condition_number(value, kind)
}

fn builtin_lsolve(args: &[Value]) -> Result<Value, ValueError> {
    if args.len() != 2 {
        return Err(wrong_arity("lsolve", "2", args.len()));
    }
    if let Some(sentinel) = sentinel_many(args.iter()) {
        return Ok(sentinel);
    }
    linalg::lsolve(&args[0], &args[1])
}

fn builtin_lu(args: &[Value]) -> Result<Value, ValueError> {
    let value = one_arg("lu", args)?;
    linalg::lu(value)
}

fn builtin_qr(args: &[Value]) -> Result<Value, ValueError> {
    let value = one_arg("qr", args)?;
    linalg::qr(value)
}

fn builtin_cholesky(args: &[Value]) -> Result<Value, ValueError> {
    let value = one_arg("cholesky", args)?;
    linalg::cholesky(value)
}

fn builtin_svd(args: &[Value]) -> Result<Value, ValueError> {
    let value = one_arg("svd", args)?;
    linalg::svd(value)
}

fn builtin_svds(args: &[Value]) -> Result<Value, ValueError> {
    let value = one_arg("svds", args)?;
    linalg::svds(value)
}

fn builtin_geninv(args: &[Value]) -> Result<Value, ValueError> {
    let value = one_arg("geninv", args)?;
    linalg::geninv(value)
}

fn builtin_eigenvals(args: &[Value]) -> Result<Value, ValueError> {
    let value = one_arg("eigenvals", args)?;
    linalg::eigenvals(value)
}

fn builtin_eigenvecs(args: &[Value]) -> Result<Value, ValueError> {
    if args.is_empty() || args.len() > 2 {
        return Err(wrong_arity("eigenvecs", "1 or 2", args.len()));
    }
    if let Some(sentinel) = sentinel_many(args.iter()) {
        return Ok(sentinel);
    }
    linalg::eigenvecs(args)
}

fn builtin_eigenvec(args: &[Value]) -> Result<Value, ValueError> {
    if args.len() != 2 {
        return Err(wrong_arity("eigenvec", "2", args.len()));
    }
    if let Some(sentinel) = sentinel_many(args.iter()) {
        return Ok(sentinel);
    }
    linalg::eigenvec(args)
}

fn builtin_sort(args: &[Value]) -> Result<Value, ValueError> {
    let value = one_arg("sort", args)?;
    linalg::sort(value)
}

fn builtin_csort(args: &[Value], origin: i64) -> Result<Value, ValueError> {
    if args.len() != 2 {
        return Err(wrong_arity("csort", "2", args.len()));
    }
    if let Some(sentinel) = sentinel_many(args.iter()) {
        return Ok(sentinel);
    }
    linalg::csort(args, origin)
}

fn builtin_rsort(args: &[Value], origin: i64) -> Result<Value, ValueError> {
    if args.len() != 2 {
        return Err(wrong_arity("rsort", "2", args.len()));
    }
    if let Some(sentinel) = sentinel_many(args.iter()) {
        return Ok(sentinel);
    }
    linalg::rsort(args, origin)
}

fn builtin_match(args: &[Value], origin: i64) -> Result<Value, ValueError> {
    if args.len() != 2 && args.len() != 3 {
        return Err(wrong_arity("match", "2 or 3", args.len()));
    }
    if let Some(sentinel) = sentinel_many(args.iter()) {
        return Ok(sentinel);
    }
    linalg::match_values(args, origin)
}

fn builtin_lookup(args: &[Value], origin: i64) -> Result<Value, ValueError> {
    if args.len() != 3 && args.len() != 4 {
        return Err(wrong_arity("lookup", "3 or 4", args.len()));
    }
    if let Some(sentinel) = sentinel_many(args.iter()) {
        return Ok(sentinel);
    }
    linalg::lookup(args, origin)
}

fn builtin_vlookup(args: &[Value], origin: i64) -> Result<Value, ValueError> {
    if args.len() != 3 && args.len() != 4 {
        return Err(wrong_arity("vlookup", "3 or 4", args.len()));
    }
    if let Some(sentinel) = sentinel_many(args.iter()) {
        return Ok(sentinel);
    }
    linalg::vlookup(args, origin)
}

fn builtin_hlookup(args: &[Value], origin: i64) -> Result<Value, ValueError> {
    if args.len() != 3 && args.len() != 4 {
        return Err(wrong_arity("hlookup", "3 or 4", args.len()));
    }
    if let Some(sentinel) = sentinel_many(args.iter()) {
        return Ok(sentinel);
    }
    linalg::hlookup(args, origin)
}

fn builtin_vhlookup(args: &[Value], origin: i64) -> Result<Value, ValueError> {
    if args.len() != 3 && args.len() != 4 {
        return Err(wrong_arity("vhlookup", "3 or 4", args.len()));
    }
    if let Some(sentinel) = sentinel_many(args.iter()) {
        return Ok(sentinel);
    }
    linalg::vhlookup(args, origin)
}

fn builtin_gcd(args: &[Value]) -> Result<Value, ValueError> {
    if args.is_empty() {
        return Err(wrong_arity("gcd", "at least 1", 0));
    }
    if let Some(sentinel) = sentinel_many(args.iter()) {
        return Ok(sentinel);
    }
    linalg::gcd(args)
}

fn builtin_lcm(args: &[Value]) -> Result<Value, ValueError> {
    if args.is_empty() {
        return Err(wrong_arity("lcm", "at least 1", 0));
    }
    if let Some(sentinel) = sentinel_many(args.iter()) {
        return Ok(sentinel);
    }
    linalg::lcm(args)
}

fn builtin_sigma_sum_product(
    name: &str,
    args: &[Value],
    product: bool,
) -> Result<Value, ValueError> {
    let value = one_arg(name, args)?;
    if let Some(sentinel) = sentinel_single(value) {
        return Ok(sentinel);
    }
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
        Value::Matrix(matrix) => {
            validate_matrix(matrix)?;
            for item in &matrix.data {
                if !matches!(item, Value::Number(_) | Value::Quantity(_)) {
                    return Err(ValueError::TypeMismatch {
                        expected: "a number or quantity",
                        found: item.kind(),
                    });
                }
            }
            fold_numeric(matrix.data.iter(), product)
        }
        other => Err(ValueError::TypeMismatch {
            expected: "a vector, range or matrix",
            found: other.kind(),
        }),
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

fn binding_value<'a>(name: &str, ctx: &'a EvalContext<'_>) -> Option<&'a Value> {
    ctx.bindings
        .iter()
        .rev()
        .find(|binding| binding.name == name)
        .map(|binding| &binding.value)
}

/// Look up a bound name in the active call frame (parameters, captured
/// snapshot, implicit self-binding) or, at top level, the global map.
fn lookup_callable(
    name: &str,
    ctx: &EvalContext<'_>,
    globals: &HashMap<String, Value>,
) -> Option<Value> {
    if let Some(value) = binding_value(name, ctx) {
        return Some(value.clone());
    }
    if ctx.frame.is_some() {
        lookup_scoped(name, ctx)
    } else {
        globals.get(name).cloned()
    }
}

fn lookup_scoped(name: &str, ctx: &EvalContext<'_>) -> Option<Value> {
    if let Some(value) = binding_value(name, ctx) {
        return Some(value.clone());
    }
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
        "γ" => return Number::real(std::f64::consts::EULER_GAMMA).map(Value::Number),
        "Catalan" => return Number::real(0.915_965_594_177_219).map(Value::Number),
        "i" | "j" => return Number::complex(0.0, 1.0).map(Value::Number),
        "ℤ" => return Ok(Value::String("the integers".into())),
        "ℝ" => return Ok(Value::String("the real numbers".into())),
        "ℚ" => return Ok(Value::String("the rational numbers".into())),
        "ℂ" => return Ok(Value::String("the complex numbers".into())),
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
        "pi" | "π" | "e" | "γ" | "Catalan" | "i" | "j" => Some(ValueKind::Number),
        "ℤ" | "ℝ" | "ℚ" | "ℂ" => Some(ValueKind::String),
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

fn origin_from_value(value: &Value) -> Result<i64, ValueError> {
    match value {
        Value::Number(Number::Real(x)) => {
            if !x.is_finite() || x.fract() != 0.0 || *x < i64::MIN as f64 || *x > i64::MAX as f64 {
                return Err(ValueError::InvalidArgument(
                    "ORIGIN must be an integer".into(),
                ));
            }
            Ok(*x as i64)
        }
        Value::Number(Number::Complex(_)) => Err(ValueError::TypeMismatch {
            expected: "a real integer",
            found: ValueKind::Number,
        }),
        Value::Quantity(_) => Err(ValueError::DimensionMismatch),
        other => Err(ValueError::TypeMismatch {
            expected: "a real integer",
            found: other.kind(),
        }),
    }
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

fn builtin_log(args: &[Value]) -> Result<Value, ValueError> {
    if args.is_empty() || args.len() > 2 {
        return Err(wrong_arity("log", "1 or 2", args.len()));
    }
    let value = &args[0];
    let number = require_dimensionless_number(value)?;
    let base = if let Some(base_arg) = args.get(1) {
        match base_arg {
            Value::Number(Number::Real(b)) => {
                if *b < 1e-15 || *b == 1.0 {
                    return Err(ValueError::InvalidArgument("Invalid base".into()));
                }
                Some(*b)
            }
            Value::Number(Number::Complex(_)) => {
                return Err(ValueError::InvalidArgument("Invalid base".into()));
            }
            Value::Quantity(_) => return Err(ValueError::DimensionMismatch),
            other => {
                return Err(ValueError::TypeMismatch {
                    expected: "a real number",
                    found: other.kind(),
                });
            }
        }
    } else {
        None
    };
    if number.is_zero() {
        return Err(ValueError::InvalidArgument("log(0) is undefined".into()));
    }
    match base {
        None => number.log10().map(Value::Number),
        Some(b) => {
            if b == 10.0 {
                return number.log10().map(Value::Number);
            }
            let ln_value = number.ln()?;
            let ln_base = Number::real(b)?.ln()?;
            ln_value.checked_div(ln_base).map(Value::Number)
        }
    }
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
        Value::Vector(_) => {
            let extracted = extract_vector_for_linalg(value)?;
            vector_norm_value(&extracted)
        }
        Value::Matrix(matrix) => {
            validate_matrix(matrix)?;
            if matrix.cols == 1 && matrix.rows > 1 {
                let items = matrix.data.clone();
                let vector = Value::Vector(items);
                let extracted = extract_vector_for_linalg(&vector)?;
                vector_norm_value(&extracted)
            } else if matrix.rows == matrix.cols {
                linalg::determinant(value)
            } else {
                Err(ValueError::InvalidArgument("must be square".into()))
            }
        }
        other => Err(ValueError::TypeMismatch {
            expected: "a number or quantity",
            found: other.kind(),
        }),
    }
}

fn extract_vector_for_linalg(value: &Value) -> Result<Vec<Value>, ValueError> {
    let Value::Vector(items) = value else {
        return Err(ValueError::InvalidArgument("expected a vector".into()));
    };
    Ok(items.clone())
}

fn vector_norm_value(items: &[Value]) -> Result<Value, ValueError> {
    if items.is_empty() {
        return Number::real(0.0).map(Value::Number);
    }
    let mut dimension: Option<Dimension> = None;
    let mut display: Option<String> = None;
    let mut display_consistent = true;
    let mut sum = 0.0_f64;
    for (index, item) in items.iter().enumerate() {
        let (magnitude, item_dim) = match item {
            Value::Number(number) => (number.magnitude()?, Dimension::DIMENSIONLESS),
            Value::Quantity(q) => {
                if q.is_point() {
                    return Err(ValueError::InvalidTemperatureOperation);
                }
                let magnitude = q.value.magnitude()?;
                if index == 0 {
                    display = q.display.clone();
                } else if display != q.display {
                    display_consistent = false;
                }
                (magnitude, q.dim)
            }
            other => {
                return Err(ValueError::TypeMismatch {
                    expected: "a number or quantity",
                    found: other.kind(),
                });
            }
        };
        match dimension {
            None => dimension = Some(item_dim),
            Some(existing) if existing != item_dim => return Err(ValueError::DimensionMismatch),
            Some(_) => {}
        }
        if matches!(item, Value::Number(_)) && dimension != Some(Dimension::DIMENSIONLESS) {
            return Err(ValueError::DimensionMismatch);
        }
        sum += magnitude * magnitude;
    }
    let norm = sum.sqrt();
    if !norm.is_finite() {
        return Err(ValueError::NonFiniteResult);
    }
    let dim = dimension.unwrap_or(Dimension::DIMENSIONLESS);
    let display = if display_consistent { display } else { None };
    if dim.is_dimensionless() {
        Number::real(norm).map(Value::Number)
    } else {
        QuantityValue::new(Number::real(norm)?, dim, display).map(Value::Quantity)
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
    value.checked_conjugate()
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

fn check_non_negative_radius(radius: f64) -> Result<(), ValueError> {
    if radius < 0.0 {
        return Err(ValueError::InvalidArgument("must be non-negative".into()));
    }
    Ok(())
}

fn builtin_polar(args: &[Value]) -> Result<Value, ValueError> {
    if args.len() != 2 {
        return Err(wrong_arity("polar", "2", args.len()));
    }
    if let Some(sentinel) = sentinel_many(args.iter()) {
        return Ok(sentinel);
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
            check_non_negative_radius(*radius)?;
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
            check_non_negative_radius(radius)?;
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

fn apply_round_mode(number: Number, mode: RoundMode) -> Result<Number, ValueError> {
    match number {
        Number::Real(x) => Number::real(checked_round(x, mode)?),
        Number::Complex(c) => {
            let re = checked_round(c.re, mode)?;
            let im = checked_round(c.im, mode)?;
            Number::complex(re, im)
        }
    }
}

fn builtin_round(name: &str, args: &[Value], mode: RoundMode) -> Result<Value, ValueError> {
    let value = one_arg(name, args)?;
    let number = require_dimensionless_number(value)?;
    apply_round_mode(number, mode).map(Value::Number)
}

fn round_places_component(x: f64, places: i32) -> Result<f64, ValueError> {
    if places == 0 {
        return checked_round(x, RoundMode::Round);
    }
    let sign = if x < 0.0 { -1.0 } else { 1.0 };
    let magnitude = x.abs();
    if magnitude > 4_503_599_627_370_495.0 {
        return Number::real(x).map(|n| n.re());
    }
    let out = if places > 0 {
        let scale = 10f64.powi(places);
        let scaled = scale * magnitude;
        if !scaled.is_finite() {
            return Err(ValueError::NonFiniteResult);
        }
        checked_round(scaled, RoundMode::Round)? / scale
    } else {
        let scale = 10f64.powi(-places);
        checked_round(magnitude / scale, RoundMode::Round)? * scale
    };
    Number::real(sign * out).map(|n| n.re())
}

fn apply_round_places(number: Number, places: i32) -> Result<Number, ValueError> {
    match number {
        Number::Real(x) => Number::real(round_places_component(x, places)?),
        Number::Complex(c) => {
            let re = round_places_component(c.re, places)?;
            let im = round_places_component(c.im, places)?;
            Number::complex(re, im)
        }
    }
}

fn builtin_round_places(args: &[Value]) -> Result<Value, ValueError> {
    if args.is_empty() || args.len() > 2 {
        return Err(wrong_arity("round", "1 or 2", args.len()));
    }
    let number = require_dimensionless_number(&args[0])?;
    let places = if let Some(place_arg) = args.get(1) {
        match place_arg {
            Value::Number(Number::Real(x)) => {
                if x.fract() != 0.0 {
                    return Err(ValueError::InvalidArgument("must be integer".into()));
                }
                if *x < -307.0 {
                    return Ok(Value::Number(Number::Real(0.0)));
                }
                if *x > 307.0 {
                    return Ok(Value::Number(number));
                }
                *x as i32
            }
            Value::Number(Number::Complex(_)) => {
                return Err(ValueError::InvalidArgument("must be real".into()));
            }
            Value::Quantity(_) => return Err(ValueError::DimensionMismatch),
            other => {
                return Err(ValueError::TypeMismatch {
                    expected: "a real number",
                    found: other.kind(),
                });
            }
        }
    } else {
        0
    };
    apply_round_places(number, places).map(Value::Number)
}

fn builtin_multiple_round(
    name: &str,
    args: &[Value],
    mode: RoundMode,
) -> Result<Value, ValueError> {
    if args.len() != 2 {
        return Err(wrong_arity(name, "2", args.len()));
    }
    let multiple = &args[1];
    if matches!(multiple, Value::Number(Number::Real(x)) if *x == 0.0) {
        return Err(ValueError::DivisionByZero);
    }
    let quotient = args[0].checked_div(multiple)?;
    let rounded = match quotient {
        Value::Number(number) => Value::Number(apply_round_mode(number, mode)?),
        Value::Quantity(q) => {
            let rounded = apply_round_mode(q.value, mode)?;
            Value::quantity(rounded, q.dim, q.display)?
        }
        other => {
            return Err(ValueError::TypeMismatch {
                expected: "a number or quantity",
                found: other.kind(),
            });
        }
    };
    rounded.checked_mul(multiple)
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

fn builtin_signum(args: &[Value]) -> Result<Value, ValueError> {
    if args.is_empty() || args.len() > 2 {
        return Err(wrong_arity("signum", "1 or 2", args.len()));
    }
    let fallback = if let Some(arg) = args.get(1) {
        match arg {
            Value::Number(_) | Value::Quantity(_) => arg.clone(),
            other => {
                return Err(ValueError::TypeMismatch {
                    expected: "a number or quantity",
                    found: other.kind(),
                });
            }
        }
    } else {
        Number::real(1.0).map(Value::Number)?
    };
    let sign_unit = |number: Number| -> Result<Value, ValueError> {
        if number.is_zero() {
            return Ok(fallback.clone());
        }
        match number {
            Number::Real(x) => Number::real(real_sign(x)?).map(Value::Number),
            Number::Complex(c) => {
                let magnitude = c.magnitude()?;
                Number::complex(c.re / magnitude, c.im / magnitude).map(Value::Number)
            }
        }
    };
    match &args[0] {
        Value::Number(number) => sign_unit(*number),
        Value::Quantity(q) => match q.value {
            Number::Real(x) if q.is_point() => {
                if x == 0.0 {
                    Ok(fallback)
                } else {
                    Number::real(real_sign(x)?).map(Value::Number)
                }
            }
            Number::Real(x) => Number::real(real_sign(x)?).map(Value::Number),
            Number::Complex(c) => {
                let magnitude = c.magnitude()?;
                Number::complex(c.re / magnitude, c.im / magnitude).map(Value::Number)
            }
        },
        other => Err(ValueError::TypeMismatch {
            expected: "a number or quantity",
            found: other.kind(),
        }),
    }
}

fn builtin_csgn(args: &[Value]) -> Result<Value, ValueError> {
    let value = one_arg("csgn", args)?;
    let number = require_dimensionless_number(value)?;
    if number.is_zero() {
        return Number::real(0.0).map(Value::Number);
    }
    let sign = if number.re() > 0.0 || (number.re() == 0.0 && number.im() > 0.0) {
        1.0
    } else {
        -1.0
    };
    Number::real(sign).map(Value::Number)
}

fn builtin_atan2(args: &[Value]) -> Result<Value, ValueError> {
    if args.len() != 2 {
        return Err(wrong_arity("atan2", "2", args.len()));
    }
    let (x, y) = match (&args[0], &args[1]) {
        (Value::Number(Number::Real(x)), Value::Number(Number::Real(y))) => (*x, *y),
        (Value::Quantity(x), Value::Quantity(y)) => {
            if x.dim != y.dim {
                return Err(ValueError::DimensionMismatch);
            }
            let (Number::Real(xv), Number::Real(yv)) = (&x.value, &y.value) else {
                return Err(ValueError::TypeMismatch {
                    expected: "a real quantity",
                    found: ValueKind::Quantity,
                });
            };
            (*xv, *yv)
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
    if x == 0.0 && y == 0.0 {
        return Err(ValueError::InvalidArgument(
            "atan2(0, 0) is undefined".into(),
        ));
    }
    // Mathcad `atan2(x, y)` = arg(x + yi): first argument is x, second is y.
    let angle = checked_atan2(y, x)?;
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
    if args.is_empty() {
        return Err(wrong_arity(name, "at least 1", 0));
    }
    let mut items: Vec<&Value> = Vec::new();
    for arg in args {
        match arg {
            Value::Vector(items_vec) => items.extend(items_vec.iter()),
            Value::Matrix(matrix) => {
                validate_matrix(matrix)?;
                items.extend(matrix.data.iter());
            }
            other => items.push(other),
        }
    }
    if items.is_empty() {
        return Err(ValueError::InvalidArgument(
            "cannot take the minimum or maximum of an empty array".into(),
        ));
    }
    if items.iter().all(|v| matches!(v, Value::String(_))) {
        let mut best: Option<&str> = None;
        for item in &items {
            let Value::String(text) = item else {
                continue;
            };
            best = Some(match best {
                None => text.as_str(),
                Some(current) => {
                    if maximum {
                        if text.as_str() > current {
                            text
                        } else {
                            current
                        }
                    } else if text.as_str() < current {
                        text
                    } else {
                        current
                    }
                }
            });
        }
        return Ok(Value::String(best.unwrap_or("").to_string()));
    }
    let all_numeric = items
        .iter()
        .all(|v| matches!(v, Value::Number(_) | Value::Quantity(_)));
    if !all_numeric {
        let bad = items
            .iter()
            .find(|v| !matches!(v, Value::Number(_) | Value::Quantity(_)))
            .map(|v| v.kind())
            .unwrap_or(ValueKind::Number);
        return Err(ValueError::TypeMismatch {
            expected: "numbers or quantities",
            found: bad,
        });
    }
    let has_quantity = items.iter().any(|v| matches!(v, Value::Quantity(_)));
    let has_number = items.iter().any(|v| matches!(v, Value::Number(_)));
    if has_quantity && has_number {
        return Err(ValueError::DimensionMismatch);
    }
    let mut dimension = Dimension::DIMENSIONLESS;
    if has_quantity {
        for item in &items {
            if let Value::Quantity(q) = item {
                if dimension.is_dimensionless() {
                    dimension = q.dim;
                } else if dimension != q.dim {
                    return Err(ValueError::DimensionMismatch);
                }
            }
        }
        if let Some(Value::Quantity(q)) = items.first()
            && !q.dim.is_dimensionless()
        {
            dimension = q.dim;
        }
    }
    let mut best_re: Option<f64> = None;
    let mut best_im: Option<f64> = None;
    let mut display: Option<String> = None;
    let mut any_imaginary = false;
    for item in &items {
        let (number, item_display) = match item {
            Value::Number(number) => (*number, None),
            Value::Quantity(q) => (q.value, q.display.clone()),
            _ => unreachable!("validated numeric items above"),
        };
        let re = number.re();
        let replace = match best_re {
            None => true,
            Some(current) => {
                if maximum {
                    re > current
                } else {
                    re < current
                }
            }
        };
        if replace {
            best_re = Some(re);
            display = item_display;
        }
        let im = number.im();
        if im != 0.0 {
            any_imaginary = true;
            best_im = Some(match best_im {
                None => im,
                Some(current) => choose(current, im, maximum),
            });
        }
    }
    let real_part = best_re.unwrap_or(0.0);
    let imag_part = if any_imaginary {
        best_im.unwrap_or(0.0)
    } else {
        0.0
    };
    if has_quantity {
        Value::quantity(Number::complex(real_part, imag_part)?, dimension, display)
    } else {
        Number::complex(real_part, imag_part).map(Value::Number)
    }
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

fn checked_index(
    value: &Value,
    axis: &'static str,
    len: usize,
    origin: i64,
) -> Result<usize, ValueError> {
    match value {
        Value::Number(Number::Real(x)) => {
            if x.fract() != 0.0 {
                return Err(ValueError::TypeMismatch {
                    expected: "an integer index",
                    found: ValueKind::Number,
                });
            }
            if !x.is_finite() || *x < i64::MIN as f64 || *x > i64::MAX as f64 {
                return Err(ValueError::IndexOutOfBounds {
                    axis,
                    index: usize::MAX,
                    len,
                });
            }
            let raw = *x as i64;
            let min = origin as i128;
            let max = origin as i128 + len as i128 - 1;
            if (raw as i128) < min || (raw as i128) > max {
                let encoded = if raw < 0 {
                    usize::MAX
                } else {
                    usize::try_from(raw).unwrap_or(usize::MAX)
                };
                return Err(ValueError::IndexOutOfBounds {
                    axis,
                    index: encoded,
                    len,
                });
            }
            Ok((raw - origin) as usize)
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
    let rows = match value {
        Value::Vector(items) => items.len(),
        Value::Matrix(matrix) => {
            validate_matrix(matrix)?;
            matrix.rows
        }
        // Reference `dimensions_of_a_matrix`: non-array values return zero.
        _ => 0,
    };
    Number::real(rows as f64).map(Value::Number)
}

fn builtin_cols(args: &[Value]) -> Result<Value, ValueError> {
    let value = one_arg("cols", args)?;
    let cols = match value {
        Value::Vector(_) => 1,
        Value::Matrix(matrix) => {
            validate_matrix(matrix)?;
            matrix.cols
        }
        _ => 0,
    };
    Number::real(cols as f64).map(Value::Number)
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
    vector_dot(lhs, rhs)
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
