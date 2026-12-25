//! Definitions of array elements, and evaluations that run over range
//! variables.

use crate::ast::{ElementIndices, Expr};
use crate::error::ValueError;
use crate::label::NameLabel;
use crate::linalg::MAX_MATRIX_LEN;
use crate::numeric::Number;
use crate::value::{RangeValue, Value, ValueKind, is_scalar_element};

use super::{
    Environment, EvalContext, array_limit_error, assign_indexed_value, assignment_index,
    create_indexed_value, is_valid_identifier, origin_from_value, tol_from_value, zero_fill_for,
};

/// Range variables with their values, the slowest first.
type Ranges = Vec<(String, RangeValue)>;

/// One validated target entry of a destructuring definition or assignment.
#[derive(Debug, Clone, Copy)]
pub(super) enum DestructureTarget<'a> {
    /// A variable bound to the corresponding value.
    Variable(&'a str),
    /// An indexed element of a named array set to the corresponding value.
    Element(&'a str, &'a [Expr]),
}

/// Validate the target matrix of a destructuring definition.
pub(super) fn destructure_targets(target: &Expr) -> Result<Vec<DestructureTarget<'_>>, ValueError> {
    let entries = target.destructure_entries().ok_or_else(|| {
        ValueError::InvalidArgument(
            "destructuring target must be a non-empty matrix or vector".into(),
        )
    })?;
    let mut targets = Vec::with_capacity(entries.len());
    for entry in entries {
        match entry {
            Expr::Ident(name) => {
                validate_destructure_name(name)?;
                targets.push(DestructureTarget::Variable(name));
            }
            Expr::Index {
                target: base,
                indices,
            } => {
                let Expr::Ident(name) = base.as_ref() else {
                    return Err(ValueError::InvalidArgument(
                        "destructuring target entries must be variables or indexed elements".into(),
                    ));
                };
                validate_destructure_name(name)?;
                if indices.is_empty() || indices.len() > 2 {
                    return Err(ValueError::InvalidArgument(
                        "a destructuring index expects one or two indices".into(),
                    ));
                }
                targets.push(DestructureTarget::Element(name, indices.as_slice()));
            }
            _ => {
                return Err(ValueError::InvalidArgument(
                    "destructuring target entries must be variables or indexed elements".into(),
                ));
            }
        }
    }
    Ok(targets)
}

fn validate_destructure_name(name: &str) -> Result<(), ValueError> {
    if is_valid_identifier(name) {
        Ok(())
    } else {
        Err(ValueError::InvalidArgument(format!(
            "invalid name in destructuring target: {name}"
        )))
    }
}

/// Values of a right-hand side matched to the shape of `target`.
pub(super) fn destructure_values(rhs: &Value, target: &Expr) -> Result<Vec<Value>, ValueError> {
    let (rows, cols) = target.destructure_shape().ok_or_else(|| {
        ValueError::InvalidArgument(
            "destructuring target must be a non-empty matrix or vector".into(),
        )
    })?;
    match rhs {
        Value::Vector(items) => {
            let matches_column = cols == 1 && rows == items.len();
            let matches_row = rows == 1 && cols == items.len();
            if matches_column || matches_row {
                Ok(items.clone())
            } else {
                Err(ValueError::DimensionMismatch)
            }
        }
        Value::Matrix(matrix) => {
            if matrix.rows == 0
                || matrix.cols == 0
                || matrix.rows.saturating_mul(matrix.cols) != matrix.data.len()
            {
                return Err(ValueError::InvalidArgument(
                    "matrix data length does not match its shape".into(),
                ));
            }
            let vector_like = matches!(target, Expr::Vector(_));
            let matches_shape = (matrix.rows == rows && matrix.cols == cols)
                || (vector_like
                    && ((matrix.rows == rows && matrix.cols == 1)
                        || (matrix.rows == 1 && matrix.cols == rows)));
            if matches_shape {
                Ok(matrix.data.clone())
            } else {
                Err(ValueError::DimensionMismatch)
            }
        }
        other => Err(ValueError::TypeMismatch {
            expected: "a vector or matrix",
            found: other.kind(),
        }),
    }
}

impl Environment {
    /// The range variables that some expressions mention, in this order.
    fn ranges_in<'e>(&self, exprs: impl IntoIterator<Item = &'e Expr>) -> Ranges {
        let mut ranges = Ranges::new();
        for name in exprs.into_iter().flat_map(Expr::mentioned_names) {
            if let Some(Value::Range(range)) = self.get(name)
                && ranges.iter().all(|(known, _)| known != name)
            {
                ranges.push((name.to_string(), range.clone()));
            }
        }
        ranges
    }

    /// Run `step` once for all combinations of the values of `ranges`, which
    /// are ordinary numbers meanwhile.
    fn for_each_value(
        &mut self,
        ranges: Ranges,
        mut step: impl FnMut(&mut Self) -> Result<(), ValueError>,
    ) -> Result<(), ValueError> {
        let count = ranges
            .iter()
            .try_fold(1_usize, |count, (_, range)| count.checked_mul(range.len()))
            .filter(|count| *count <= MAX_MATRIX_LEN)
            .ok_or_else(array_limit_error)?;
        let mut run = |env: &mut Self| {
            for combination in 0..count {
                env.check_stopped()?;
                let mut rest = combination;
                for (name, range) in ranges.iter().rev() {
                    let value = range.element(rest % range.len())?;
                    rest /= range.len();
                    if let Some(slot) = env.vars.get_mut(name) {
                        *slot = value;
                    }
                }
                step(env)?;
            }
            Ok(())
        };
        let result = run(self);
        for (name, range) in ranges {
            if let Some(slot) = self.vars.get_mut(&name) {
                *slot = Value::Range(range);
            }
        }
        result
    }

    /// `v[i] := expr`, `M[i, j] := expr` or a column of a matrix.
    pub(super) fn define_elements(
        &mut self,
        target: &Expr,
        expr: &Expr,
    ) -> Result<Value, ValueError> {
        let Some((name, indices)) = target.element_target() else {
            return Err(ValueError::InvalidArgument(
                "only elements of a named array can be defined".into(),
            ));
        };
        if !is_valid_identifier(name) {
            return Err(ValueError::InvalidArgument(format!(
                "invalid name of an array: {name}"
            )));
        }
        let previous = self.vars.get(name).cloned();
        let index_exprs = match indices {
            ElementIndices::One(index) | ElementIndices::Column(index) => vec![index],
            ElementIndices::Two(row, col) => vec![row, col],
        };
        let ranges = self.ranges_in(index_exprs.iter().copied());
        // A name without an array starts a new one. A range-indexed definition
        // replaces an earlier scalar/range definition, as Mathcad redefinitions
        // such as `R := 1000 Ω` followed by `R_i := ...` do.
        let array = match &previous {
            None | Some(Value::Undefined | Value::Function(_)) => None,
            Some(array @ (Value::Vector(_) | Value::Matrix(_))) => Some(array.clone()),
            Some(_) if !ranges.is_empty() => None,
            Some(other) => {
                return Err(ValueError::TypeMismatch {
                    expected: "a vector or matrix",
                    found: other.kind(),
                });
            }
        };
        let result = if expr.mentioned_names().contains(&name) {
            self.define_step_by_step(name, array, (indices, &index_exprs), expr, ranges)
        } else {
            self.define_at_once(name, array, (indices, &index_exprs), expr, ranges)
        };
        match result {
            Ok(value) => {
                self.bind(name.to_string(), value.clone());
                Ok(value)
            }
            Err(error) => {
                match previous {
                    Some(previous) => self.vars.insert(name.to_string(), previous),
                    None => self.vars.remove(NameLabel::base(name)),
                }
                Err(error)
            }
        }
    }

    /// Later elements may use the earlier ones, as in `x[k+1] := x[k]/2`.
    fn define_step_by_step(
        &mut self,
        name: &str,
        array: Option<Value>,
        (indices, index_exprs): (ElementIndices<'_>, &[&Expr]),
        expr: &Expr,
        ranges: Ranges,
    ) -> Result<Value, ValueError> {
        let mut has_array = array.is_some();
        let mut scalars = false;
        let permissive = (!ranges.is_empty()).then_some(name);
        self.for_each_value(ranges, |env| {
            for (indices, value) in env.elements_here(indices, index_exprs, expr, permissive)? {
                match env.vars.get_mut(name).filter(|_| has_array) {
                    Some(array) => {
                        let origin = env.origin;
                        assign_indexed_value(array, &mut scalars, &indices, value, origin)?;
                    }
                    None => {
                        let array = create_indexed_value(&indices, value, env.origin)?;
                        env.vars.insert(name.to_string(), array);
                        has_array = true;
                    }
                }
            }
            Ok(())
        })?;
        self.vars
            .get(name)
            .cloned()
            .ok_or(ValueError::DimensionMismatch)
    }

    /// All values first, so that the array gets its size once.
    fn define_at_once(
        &mut self,
        name: &str,
        mut array: Option<Value>,
        (indices, index_exprs): (ElementIndices<'_>, &[&Expr]),
        expr: &Expr,
        ranges: Ranges,
    ) -> Result<Value, ValueError> {
        let mut found = Vec::new();
        let permissive = (!ranges.is_empty()).then_some(name);
        self.for_each_value(ranges, |env| {
            found.extend(env.elements_here(indices, index_exprs, expr, permissive)?);
            if found.len() > MAX_MATRIX_LEN {
                return Err(array_limit_error());
            }
            Ok(())
        })?;
        let origin = self.origin;
        let mut scalars = false;
        if let Some((first, value)) = found.first() {
            // The corner behind which there are no elements.
            let mut corner = vec![origin; first.len()];
            for (indices, _) in &found {
                for (corner, index) in corner.iter_mut().zip(indices) {
                    *corner = (*corner).max(assignment_index(index, "index")?);
                }
            }
            let corner = corner
                .into_iter()
                .map(whole)
                .collect::<Result<Vec<_>, _>>()?;
            let zero = zero_fill_for(None, value);
            if array.is_none() {
                array = Some(create_indexed_value(&corner, zero, origin)?);
            }
        }
        let mut array = array.ok_or_else(|| {
            ValueError::InvalidArgument("the range variable has no values".into())
        })?;
        for (indices, value) in found {
            assign_indexed_value(&mut array, &mut scalars, &indices, value, origin)?;
        }
        Ok(array)
    }

    /// Indices and values for the present values of the range variables: one
    /// element, or all elements of a column.
    fn elements_here(
        &self,
        indices: ElementIndices<'_>,
        index_exprs: &[&Expr],
        expr: &Expr,
        permissive_target: Option<&str>,
    ) -> Result<Vec<(Vec<Value>, Value)>, ValueError> {
        let budget = self.budget();
        let mut ctx = EvalContext::top_level(&budget);
        ctx.missing_reads_except = permissive_target;
        let at = index_exprs
            .iter()
            .map(|index| self.eval_in(index, &ctx))
            .collect::<Result<Vec<_>, _>>()?;
        let value = self.eval_in(expr, &ctx)?;
        if !matches!(indices, ElementIndices::Column(_)) {
            return Ok(vec![(at, value)]);
        }
        let items = match value {
            Value::Vector(items) => items,
            Value::Matrix(matrix) if matrix.cols == 1 => matrix.data,
            other => {
                return Err(ValueError::TypeMismatch {
                    expected: "a vector for the column",
                    found: other.kind(),
                });
            }
        };
        let rows = items.into_iter().enumerate().map(|(row, item)| {
            let row = whole(self.origin + row as i64)?;
            Ok((vec![row, at[0].clone()], item))
        });
        rows.collect()
    }

    /// The value of an expression, or a value for each one of its range
    /// variable: `k^2` with `k := 0..3` is `[0; 1; 4; 9]`.
    pub(super) fn eval_over_ranges(&mut self, expr: &Expr) -> Result<Value, ValueError> {
        let error = match self.eval(expr) {
            Err(error) if stops_at_a_range(&error) => error,
            result => return result,
        };
        let ranges = self.ranges_in([expr]);
        if ranges.is_empty() {
            return Err(error);
        }
        let shape: Vec<usize> = ranges.iter().map(|(_, range)| range.len()).collect();
        let mut values = Vec::new();
        self.for_each_value(ranges, |env| {
            values.push(env.eval(expr)?);
            Ok(())
        })?;
        match shape.as_slice() {
            [rows, cols] => Value::matrix(*rows, *cols, values),
            _ => Value::vector(values),
        }
    }

    /// `[a; b] := expr`, `[a, b] := expr`, or destructuring into indexed
    /// elements. The right-hand side is evaluated fully before targets are
    /// assigned, and target indices over range variables iterate like
    /// [`Self::define_elements`].
    pub(super) fn define_destructure(
        &mut self,
        target: &Expr,
        expr: &Expr,
    ) -> Result<Value, ValueError> {
        let targets = destructure_targets(target)?;
        let index_exprs: Vec<&Expr> = targets
            .iter()
            .filter_map(|target| match target {
                DestructureTarget::Element(_, indices) => Some(indices.iter()),
                DestructureTarget::Variable(_) => None,
            })
            .flatten()
            .collect();
        let ranges = self.ranges_in(index_exprs);
        let saved_vars = self.vars.clone();
        let saved_has_labels = self.has_labels;
        let saved_settings = (self.origin, self.tol, self.ctol);
        let mut scalar_flags: std::collections::HashMap<String, bool> =
            std::collections::HashMap::new();
        let mut result = None;
        let outcome = self.for_each_value(ranges, |env| {
            let rhs = env.eval(expr)?;
            let values = destructure_values(&rhs, target)?;
            enum Planned<'a> {
                Variable(&'a str, Value),
                Element(&'a str, Vec<Value>, Value),
            }
            let mut plan = Vec::with_capacity(targets.len());
            for (target, value) in targets.iter().zip(values) {
                match target {
                    DestructureTarget::Variable(name) => {
                        plan.push(Planned::Variable(name, value));
                    }
                    DestructureTarget::Element(name, indices) => {
                        let mut index_values = Vec::with_capacity(indices.len());
                        for index in *indices {
                            index_values.push(env.eval(index)?);
                        }
                        plan.push(Planned::Element(name, index_values, value));
                    }
                }
            }
            for target in plan {
                match target {
                    Planned::Variable(name, value) => {
                        match NameLabel::base(name) {
                            "ORIGIN" => env.origin = origin_from_value(&value)?,
                            "TOL" => env.tol = tol_from_value(&value)?,
                            "CTOL" => env.ctol = tol_from_value(&value)?,
                            _ => {}
                        }
                        env.bind(name.to_string(), value);
                    }
                    Planned::Element(name, indices, value) => {
                        let mut array = match env.vars.get(name).cloned() {
                            None | Some(Value::Undefined | Value::Function(_)) => {
                                let scalars = is_scalar_element(&value);
                                let array = create_indexed_value(&indices, value, env.origin)?;
                                scalar_flags.insert(name.to_string(), scalars);
                                env.bind(name.to_string(), array);
                                continue;
                            }
                            Some(array @ (Value::Vector(_) | Value::Matrix(_))) => array,
                            Some(other) => {
                                return Err(ValueError::TypeMismatch {
                                    expected: "a vector or matrix",
                                    found: other.kind(),
                                });
                            }
                        };
                        let scalars = scalar_flags.entry(name.to_string()).or_insert(false);
                        assign_indexed_value(&mut array, scalars, &indices, value, env.origin)?;
                        env.bind(name.to_string(), array);
                    }
                }
            }
            result = Some(rhs);
            Ok(())
        });
        match outcome {
            Ok(()) => Ok(result.unwrap_or(Value::Undefined)),
            Err(error) => {
                self.vars = saved_vars;
                self.has_labels = saved_has_labels;
                (self.origin, self.tol, self.ctol) = saved_settings;
                Err(error)
            }
        }
    }
}

/// Whether an evaluation failed only because a range is no number.
fn stops_at_a_range(error: &ValueError) -> bool {
    matches!(
        error,
        ValueError::TypeMismatch {
            found: ValueKind::Range,
            ..
        }
    )
}

fn whole(index: i64) -> Result<Value, ValueError> {
    Number::real(index as f64).map(Value::Number)
}
