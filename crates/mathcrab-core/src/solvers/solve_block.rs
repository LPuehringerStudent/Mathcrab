//! Nonlinear Solve Block engine (`Find`, `Minerr`, `Minimize`, `Maximize`).
//!
//! Mathcad solve blocks consist of guess values, constraint equations or
//! inequalities, an optional objective expression, and a solver call. This
//! module models that structure as [`SolveBlockSpec`] and solves it with pure
//! Rust numerical kernels:
//!
//! - `Find` / `Minerr`: Levenberg-Marquardt least-squares solver with a
//!   finite-difference Jacobian. `Find` requires all constraints to be met
//!   within `CTOL`; `Minerr` returns the least-squares best fit.
//! - `Minimize` / `Maximize`: BFGS quasi-Newton minimization with finite
//!   difference gradients, wrapped in a penalty schedule for inequality and
//!   equality constraints.
//!
//! Guess values retain their physical dimensions, and trial states are rebuilt
//! as dimensioned [`Value`]s for every constraint and objective evaluation.

use std::fmt;
use std::sync::Arc;

use crate::error::ValueError;
use crate::numeric::Number;
use crate::value::Value;

use super::{MAX_SOLVER_ITERATIONS, ScalarMeta, real_si};

/// Callback type for solve block residuals and objective functions.
///
/// The slice contains one [`Value`] per guess in declaration order, each
/// carrying the physical dimension of its initial guess.
pub type SolveFunction = Arc<dyn Fn(&[Value]) -> Result<Value, ValueError> + Send + Sync>;

/// A named solve block guess value.
#[derive(Debug, Clone, PartialEq)]
pub struct SolveGuess {
    /// Variable name associated with this guess (worksheet metadata).
    pub name: String,
    /// Initial guess value (number or dimensioned quantity).
    pub value: Value,
}

impl SolveGuess {
    /// Create a named guess value.
    pub fn new(name: impl Into<String>, value: Value) -> Self {
        Self {
            name: name.into(),
            value,
        }
    }
}

impl From<(&str, Value)> for SolveGuess {
    fn from((name, value): (&str, Value)) -> Self {
        Self::new(name, value)
    }
}

impl From<(String, Value)> for SolveGuess {
    fn from((name, value): (String, Value)) -> Self {
        Self::new(name, value)
    }
}

/// Relational sense of a solve block constraint.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SolveConstraintKind {
    /// `residual(x) = 0`.
    Equal,
    /// `residual(x) <= 0`.
    LessOrEqual,
    /// `residual(x) >= 0`.
    GreaterOrEqual,
}

/// A solve block constraint closure.
#[derive(Clone)]
pub struct SolveConstraint {
    /// Constraint sense.
    pub kind: SolveConstraintKind,
    /// Residual or inequality function (`0`, `<= 0`, or `>= 0` target).
    pub residual: SolveFunction,
}

impl fmt::Debug for SolveConstraint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SolveConstraint")
            .field("kind", &self.kind)
            .field("residual", &"<closure>")
            .finish()
    }
}

impl SolveConstraint {
    /// Create an equality constraint `f(x) = 0`.
    pub fn equal<F>(f: F) -> Self
    where
        F: Fn(&[Value]) -> Result<Value, ValueError> + Send + Sync + 'static,
    {
        Self {
            kind: SolveConstraintKind::Equal,
            residual: Arc::new(f),
        }
    }

    /// Create an inequality constraint `f(x) <= 0`.
    pub fn less_or_equal<F>(f: F) -> Self
    where
        F: Fn(&[Value]) -> Result<Value, ValueError> + Send + Sync + 'static,
    {
        Self {
            kind: SolveConstraintKind::LessOrEqual,
            residual: Arc::new(f),
        }
    }

    /// Create an inequality constraint `f(x) >= 0`.
    pub fn greater_or_equal<F>(f: F) -> Self
    where
        F: Fn(&[Value]) -> Result<Value, ValueError> + Send + Sync + 'static,
    {
        Self {
            kind: SolveConstraintKind::GreaterOrEqual,
            residual: Arc::new(f),
        }
    }
}

/// Solver call or objective selected at the end of a solve block.
#[derive(Clone)]
pub enum SolveCall {
    /// Solve the system of constraints (`Find`).
    Find,
    /// Least-squares solution of the constraints (`Minerr`).
    Minerr,
    /// Find the argument values minimizing the objective (`Minimize`).
    Minimize(SolveFunction),
    /// Find the argument values maximizing the objective (`Maximize`).
    Maximize(SolveFunction),
}

impl fmt::Debug for SolveCall {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Find => f.write_str("Find"),
            Self::Minerr => f.write_str("Minerr"),
            Self::Minimize(_) => f.write_str("Minimize(<closure>)"),
            Self::Maximize(_) => f.write_str("Maximize(<closure>)"),
        }
    }
}

/// Complete description of a Mathcad solve block.
#[derive(Clone)]
pub struct SolveBlockSpec {
    /// Guess values in solver variable order.
    pub guesses: Vec<SolveGuess>,
    /// Constraint equations and inequalities.
    pub constraints: Vec<SolveConstraint>,
    /// Solver call (`Find`, `Minerr`, `Minimize`, `Maximize`).
    pub objective_or_call: SolveCall,
}

impl fmt::Debug for SolveBlockSpec {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SolveBlockSpec")
            .field("guesses", &self.guesses)
            .field("constraints", &self.constraints)
            .field("objective_or_call", &self.objective_or_call)
            .finish()
    }
}

impl SolveBlockSpec {
    /// Construct a solve block from guesses, constraints, and a solver call.
    pub fn new(
        guesses: Vec<SolveGuess>,
        constraints: Vec<SolveConstraint>,
        objective_or_call: SolveCall,
    ) -> Self {
        Self {
            guesses,
            constraints,
            objective_or_call,
        }
    }

    /// Construct a `Find` solve block.
    pub fn find(guesses: Vec<SolveGuess>, constraints: Vec<SolveConstraint>) -> Self {
        Self::new(guesses, constraints, SolveCall::Find)
    }

    /// Construct a `Minerr` solve block.
    pub fn minerr(guesses: Vec<SolveGuess>, constraints: Vec<SolveConstraint>) -> Self {
        Self::new(guesses, constraints, SolveCall::Minerr)
    }

    /// Construct a `Minimize` solve block.
    pub fn minimize<F>(
        objective: F,
        guesses: Vec<SolveGuess>,
        constraints: Vec<SolveConstraint>,
    ) -> Self
    where
        F: Fn(&[Value]) -> Result<Value, ValueError> + Send + Sync + 'static,
    {
        Self::new(
            guesses,
            constraints,
            SolveCall::Minimize(Arc::new(objective)),
        )
    }

    /// Construct a `Maximize` solve block.
    pub fn maximize<F>(
        objective: F,
        guesses: Vec<SolveGuess>,
        constraints: Vec<SolveConstraint>,
    ) -> Self
    where
        F: Fn(&[Value]) -> Result<Value, ValueError> + Send + Sync + 'static,
    {
        Self::new(
            guesses,
            constraints,
            SolveCall::Maximize(Arc::new(objective)),
        )
    }

    /// Append a guess value.
    pub fn with_guess(mut self, name: impl Into<String>, value: Value) -> Self {
        self.guesses.push(SolveGuess::new(name, value));
        self
    }

    /// Append an arbitrary constraint.
    pub fn with_constraint(mut self, constraint: SolveConstraint) -> Self {
        self.constraints.push(constraint);
        self
    }

    /// Append an equality constraint `f(x) = 0`.
    pub fn with_equality<F>(mut self, f: F) -> Self
    where
        F: Fn(&[Value]) -> Result<Value, ValueError> + Send + Sync + 'static,
    {
        self.constraints.push(SolveConstraint::equal(f));
        self
    }

    /// Append an inequality constraint `f(x) <= 0`.
    pub fn with_less_or_equal<F>(mut self, f: F) -> Self
    where
        F: Fn(&[Value]) -> Result<Value, ValueError> + Send + Sync + 'static,
    {
        self.constraints.push(SolveConstraint::less_or_equal(f));
        self
    }

    /// Append an inequality constraint `f(x) >= 0`.
    pub fn with_greater_or_equal<F>(mut self, f: F) -> Self
    where
        F: Fn(&[Value]) -> Result<Value, ValueError> + Send + Sync + 'static,
    {
        self.constraints.push(SolveConstraint::greater_or_equal(f));
        self
    }
}

/// Detailed outcome of a solve block evaluation.
#[derive(Debug, Clone, PartialEq)]
pub struct SolveResult {
    /// Solution values in guess order, preserving dimensions.
    pub solution: Vec<Value>,
    /// Objective value for `Minimize`/`Maximize` (if applicable).
    pub objective: Option<Value>,
    /// Final residual norm (sum of squares square root) for constraint solves.
    pub residual_norm: f64,
    /// Largest constraint violation in SI units.
    pub constraint_violation: f64,
    /// Whether the solver met its convergence criteria.
    pub converged: bool,
    /// Iterations performed by the main solver kernel.
    pub iterations: usize,
}

impl SolveResult {
    /// Convert the solution vector to a Mathcrab value: a scalar for one
    /// unknown, otherwise a vector.
    pub fn into_value(self) -> Result<Value, ValueError> {
        match self.solution.len() {
            0 => Err(ValueError::InvalidArgument(
                "solve block has no guess values".into(),
            )),
            1 => Ok(self.solution.into_iter().next().unwrap()),
            _ => Value::vector(self.solution),
        }
    }
}

/// Convert a scalar value into SI real and imaginary parts, preserving units.
fn complex_si(value: &Value, expected: &'static str) -> Result<(f64, f64), ValueError> {
    match value {
        Value::Number(number) => Ok((number.re(), number.im())),
        Value::Quantity(quantity) => {
            if quantity.is_point() {
                return Err(ValueError::InvalidTemperatureOperation);
            }
            Ok((quantity.value.re(), quantity.value.im()))
        }
        other => Err(ValueError::TypeMismatch {
            expected,
            found: other.kind(),
        }),
    }
}

/// Unit-preserving complex/real solve-block state for `Find` and `Minerr`.
struct ComplexProblem<'a> {
    metas: Vec<ScalarMeta>,
    initial: Vec<Number>,
    constraints: &'a [SolveConstraint],
    scales: Vec<f64>,
    needs_complex: bool,
}

impl<'a> ComplexProblem<'a> {
    fn new(spec: &'a SolveBlockSpec) -> Result<Self, ValueError> {
        if spec.guesses.is_empty() {
            return Err(invalid_argument(
                "solve block requires at least one guess value",
            ));
        }
        let mut metas = Vec::with_capacity(spec.guesses.len());
        let mut initial = Vec::with_capacity(spec.guesses.len());
        for guess in &spec.guesses {
            let (number, meta) = ScalarMeta::from_any(&guess.value, "a numeric scalar guess")?;
            metas.push(meta);
            initial.push(number);
        }
        let mut problem = Self {
            metas,
            initial,
            constraints: &spec.constraints,
            scales: vec![1.0; spec.constraints.len()],
            needs_complex: false,
        };
        let x0 = problem.flat_initial();
        let raw = problem.eval_constraints(&x0)?;
        problem.needs_complex = problem.initial.iter().any(|number| number.im() != 0.0)
            || raw.iter().any(|(_, im)| *im != 0.0);
        for (index, (re, im)) in raw.iter().enumerate() {
            let magnitude = re.hypot(*im);
            problem.scales[index] = if magnitude > 1e-9 { magnitude } else { 1.0 };
        }
        Ok(problem)
    }

    fn values(&self, x: &[f64]) -> Result<Vec<Value>, ValueError> {
        self.metas
            .iter()
            .enumerate()
            .map(|(index, meta)| {
                let number = Number::complex(x[2 * index], x[2 * index + 1])?;
                meta.to_value_number(number)
            })
            .collect()
    }

    fn flat_initial(&self) -> Vec<f64> {
        let mut x = Vec::with_capacity(self.initial.len() * 2);
        for number in &self.initial {
            x.push(number.re());
            x.push(number.im());
        }
        x
    }

    fn eval_constraints(&self, x: &[f64]) -> Result<Vec<(f64, f64)>, ValueError> {
        let values = self.values(x)?;
        self.constraints
            .iter()
            .map(|constraint| {
                let result = (constraint.residual)(&values)?;
                complex_si(&result, "a real or complex constraint residual")
            })
            .collect()
    }

    fn lm_residuals(&self, x: &[f64]) -> Result<Vec<f64>, ValueError> {
        let raw = self.eval_constraints(x)?;
        let mut out = Vec::with_capacity(raw.len() * 2);
        for (index, (constraint, (re, im))) in self.constraints.iter().zip(raw).enumerate() {
            let scale = self.scales.get(index).copied().unwrap_or(1.0);
            match constraint.kind {
                SolveConstraintKind::Equal => {
                    out.push(re / scale);
                    out.push(im / scale);
                }
                SolveConstraintKind::LessOrEqual => {
                    if im != 0.0 {
                        return Err(invalid_argument("an inequality constraint must be real"));
                    }
                    out.push(re.max(0.0) / scale);
                    out.push(0.0);
                }
                SolveConstraintKind::GreaterOrEqual => {
                    if im != 0.0 {
                        return Err(invalid_argument("an inequality constraint must be real"));
                    }
                    out.push((-re).max(0.0) / scale);
                    out.push(0.0);
                }
            }
        }
        Ok(out)
    }

    fn violation(&self, raw: &[(f64, f64)]) -> f64 {
        let mut max_violation = 0.0_f64;
        for (constraint, (re, im)) in self.constraints.iter().zip(raw) {
            let violation = match constraint.kind {
                SolveConstraintKind::Equal => re.hypot(*im),
                SolveConstraintKind::LessOrEqual => re.max(0.0),
                SolveConstraintKind::GreaterOrEqual => (-re).max(0.0),
            };
            if violation > max_violation {
                max_violation = violation;
            }
        }
        max_violation
    }

    fn residual_norm(&self, raw: &[(f64, f64)]) -> f64 {
        let mut sum = 0.0_f64;
        for (constraint, (re, im)) in self.constraints.iter().zip(raw) {
            let value = match constraint.kind {
                SolveConstraintKind::Equal => re * re + im * im,
                SolveConstraintKind::LessOrEqual => re.max(0.0).powi(2),
                SolveConstraintKind::GreaterOrEqual => (-re).max(0.0).powi(2),
            };
            sum += value;
        }
        sum.sqrt()
    }
}

struct Problem<'a> {
    metas: Vec<ScalarMeta>,
    x: Vec<f64>,
    constraints: &'a [SolveConstraint],
    scales: Vec<f64>,
}

impl<'a> Problem<'a> {
    fn new(spec: &'a SolveBlockSpec) -> Result<Self, ValueError> {
        if spec.guesses.is_empty() {
            return Err(ValueError::InvalidArgument(
                "solve block requires at least one guess value".into(),
            ));
        }
        let mut metas = Vec::with_capacity(spec.guesses.len());
        let mut x = Vec::with_capacity(spec.guesses.len());
        for guess in &spec.guesses {
            let (value, meta) = ScalarMeta::from_value(&guess.value, "a real scalar guess")?;
            metas.push(meta);
            x.push(value);
        }
        let mut problem = Self {
            metas,
            x,
            constraints: &spec.constraints,
            scales: vec![1.0; spec.constraints.len()],
        };
        let raw = problem.eval_constraints(&problem.x)?;
        for (index, residual) in raw.iter().enumerate() {
            let magnitude = residual.abs();
            problem.scales[index] = if magnitude > 1e-9 { magnitude } else { 1.0 };
        }
        Ok(problem)
    }

    fn values(&self, x: &[f64]) -> Result<Vec<Value>, ValueError> {
        x.iter()
            .zip(&self.metas)
            .map(|(&xi, meta)| meta.to_value(xi))
            .collect()
    }

    fn eval_constraints(&self, x: &[f64]) -> Result<Vec<f64>, ValueError> {
        let values = self.values(x)?;
        let mut out = Vec::with_capacity(self.constraints.len());
        for constraint in self.constraints {
            let result = (constraint.residual)(&values)?;
            let residual = real_si(&result, "a real constraint residual")?;
            out.push(residual);
        }
        Ok(out)
    }

    fn constraint_violation_from_residuals(&self, residuals: &[f64]) -> f64 {
        let mut max_violation = 0.0_f64;
        for (constraint, &residual) in self.constraints.iter().zip(residuals) {
            let violation = match constraint.kind {
                SolveConstraintKind::Equal => residual.abs(),
                SolveConstraintKind::LessOrEqual => residual.max(0.0),
                SolveConstraintKind::GreaterOrEqual => (-residual).max(0.0),
            };
            if violation > max_violation {
                max_violation = violation;
            }
        }
        max_violation
    }

    fn lm_residuals(&self, x: &[f64]) -> Result<Vec<f64>, ValueError> {
        let raw = self.eval_constraints(x)?;
        let mut out = Vec::with_capacity(raw.len());
        for (index, (constraint, residual)) in self.constraints.iter().zip(raw).enumerate() {
            let transformed = match constraint.kind {
                SolveConstraintKind::Equal => residual,
                SolveConstraintKind::LessOrEqual => residual.max(0.0),
                SolveConstraintKind::GreaterOrEqual => (-residual).max(0.0),
            };
            let scale = self.scales.get(index).copied().unwrap_or(1.0);
            out.push(transformed / scale);
        }
        Ok(out)
    }

    fn residual_norm(&self, raw: &[f64]) -> f64 {
        let mut sum = 0.0_f64;
        for (constraint, &residual) in self.constraints.iter().zip(raw) {
            let value = match constraint.kind {
                SolveConstraintKind::Equal => residual,
                SolveConstraintKind::LessOrEqual => residual.max(0.0),
                SolveConstraintKind::GreaterOrEqual => (-residual).max(0.0),
            };
            sum += value * value;
        }
        sum.sqrt()
    }

    fn eval_objective(
        &self,
        objective: &SolveFunction,
        x: &[f64],
        maximize: bool,
    ) -> Result<(f64, Value), ValueError> {
        let values = self.values(x)?;
        let result = objective(&values)?;
        let value = real_si(&result, "a real objective value")?;
        Ok((if maximize { -value } else { value }, result))
    }
}

fn invalid_argument(message: impl Into<String>) -> ValueError {
    ValueError::InvalidArgument(message.into())
}

pub(crate) fn solve_linear(mut a: Vec<Vec<f64>>, mut b: Vec<f64>) -> Option<Vec<f64>> {
    let n = b.len();
    for col in 0..n {
        let mut pivot_row = col;
        let mut pivot_abs = a[col][col].abs();
        for (row, row_data) in a.iter().enumerate().skip(col + 1) {
            let candidate = row_data[col].abs();
            if candidate > pivot_abs {
                pivot_abs = candidate;
                pivot_row = row;
            }
        }
        if !pivot_abs.is_finite() || pivot_abs <= 1e-300 {
            return None;
        }
        if pivot_row != col {
            a.swap(col, pivot_row);
            b.swap(col, pivot_row);
        }
        let pivot = a[col][col];
        for row in (col + 1)..n {
            let factor = a[row][col] / pivot;
            if factor == 0.0 {
                continue;
            }
            a[row][col] = 0.0;
            for j in (col + 1)..n {
                a[row][j] -= factor * a[col][j];
            }
            b[row] -= factor * b[col];
        }
    }
    let mut x = vec![0.0; n];
    for row in (0..n).rev() {
        let mut sum = b[row];
        for col in (row + 1)..n {
            sum -= a[row][col] * x[col];
        }
        let diag = a[row][row];
        if diag.abs() <= 1e-300 || !diag.is_finite() {
            return None;
        }
        x[row] = sum / diag;
        if !x[row].is_finite() {
            return None;
        }
    }
    Some(x)
}

fn finite_difference_step(x: f64) -> f64 {
    1e-6 * (1.0 + x.abs())
}

fn residual_jacobian<F>(eval: &mut F, x: &[f64], base: &[f64]) -> Result<Vec<Vec<f64>>, ValueError>
where
    F: FnMut(&[f64]) -> Result<Vec<f64>, ValueError>,
{
    let m = base.len();
    let n = x.len();
    let mut jacobian = vec![vec![0.0; n]; m];
    let mut trial = x.to_vec();
    for col in 0..n {
        let h = finite_difference_step(x[col]);
        let original = x[col];
        trial[col] = original + h;
        let plus = eval(&trial).ok();
        trial[col] = original - h;
        let minus = eval(&trial).ok();
        trial[col] = original;
        match (plus, minus) {
            (Some(plus), Some(minus)) if plus.len() == m && minus.len() == m => {
                let denom = 2.0 * h;
                for row in 0..m {
                    jacobian[row][col] = (plus[row] - minus[row]) / denom;
                }
            }
            (Some(plus), _) if plus.len() == m => {
                for row in 0..m {
                    jacobian[row][col] = (plus[row] - base[row]) / h;
                }
            }
            (_, Some(minus)) if minus.len() == m => {
                for row in 0..m {
                    jacobian[row][col] = (base[row] - minus[row]) / h;
                }
            }
            _ => {
                // Fall back to evaluating forward once more so domain errors propagate.
                trial[col] = original + h;
                let plus = eval(&trial)?;
                trial[col] = original;
                if plus.len() != m {
                    return Err(invalid_argument(
                        "constraint residual vector changed length during solver iteration",
                    ));
                }
                for row in 0..m {
                    jacobian[row][col] = (plus[row] - base[row]) / h;
                }
            }
        }
    }
    Ok(jacobian)
}

struct LmOutcome {
    x: Vec<f64>,
    converged: bool,
    iterations: usize,
}

fn levenberg_marquardt<F>(
    x0: &[f64],
    mut eval: F,
    tol: f64,
    ctol: f64,
    exact: bool,
) -> Result<LmOutcome, ValueError>
where
    F: FnMut(&[f64]) -> Result<Vec<f64>, ValueError>,
{
    let mut x = x0.to_vec();
    let mut residuals = eval(&x)?;
    if residuals.is_empty() {
        return Err(invalid_argument("solve block has no constraints to solve"));
    }
    if residuals.iter().any(|r| !r.is_finite()) {
        return Err(ValueError::NonFiniteResult);
    }
    let mut cost = residuals.iter().map(|r| r * r).sum::<f64>();
    let strict_tol = (ctol * 1e-6).clamp(1e-12, 1e-9);
    let step_tol = (tol.min(ctol) * 1e-7).clamp(1e-13, 1e-10);
    let max_residual = residuals.iter().map(|r| r.abs()).fold(0.0_f64, f64::max);
    if max_residual <= strict_tol {
        return Ok(LmOutcome {
            x,
            converged: true,
            iterations: 0,
        });
    }
    let mut lambda = 1e-3_f64;
    let mut iterations = 0usize;
    let mut converged = false;
    let n = x.len();
    for iteration in 1..=MAX_SOLVER_ITERATIONS {
        iterations = iteration;
        let jacobian = residual_jacobian(&mut eval, &x, &residuals)?;
        let m = residuals.len();
        let mut normal = vec![vec![0.0; n]; n];
        let mut gradient = vec![0.0; n];
        for row in 0..m {
            for i in 0..n {
                let jri = jacobian[row][i];
                if jri == 0.0 {
                    continue;
                }
                gradient[i] += jri * residuals[row];
                for j in i..n {
                    normal[i][j] += jri * jacobian[row][j];
                }
            }
        }
        for i in 0..n {
            for j in 0..i {
                normal[i][j] = normal[j][i];
            }
        }
        let gradient_norm = gradient.iter().map(|g| g.abs()).fold(0.0_f64, f64::max);
        let max_residual = residuals.iter().map(|r| r.abs()).fold(0.0_f64, f64::max);
        if max_residual <= strict_tol {
            converged = true;
            break;
        }
        let grad_limit = if exact {
            step_tol * (1.0 + cost)
        } else {
            (tol.min(ctol) * 1e-4).clamp(1e-9, 1e-6) * (1.0 + cost)
        };
        if gradient_norm <= grad_limit {
            // At a stationary point; for exact solves check the residual bound.
            converged = if exact {
                max_residual <= ctol.max(strict_tol)
            } else {
                true
            };
            break;
        }
        let mut accepted = false;
        for _ in 0..32 {
            let mut damped = normal.clone();
            for i in 0..n {
                let diag = normal[i][i].abs().max(1e-12);
                damped[i][i] += lambda * diag;
            }
            let rhs: Vec<f64> = gradient.iter().map(|g| -g).collect();
            let Some(delta) = solve_linear(damped, rhs) else {
                lambda = (lambda * 10.0).min(1e14);
                continue;
            };
            let step_norm = delta.iter().map(|d| d.abs()).fold(0.0_f64, f64::max);
            if !step_norm.is_finite() {
                lambda = (lambda * 10.0).min(1e14);
                continue;
            }
            let trial: Vec<f64> = x.iter().zip(&delta).map(|(xi, di)| xi + di).collect();
            let Ok(trial_residuals) = eval(&trial) else {
                lambda = (lambda * 10.0).min(1e14);
                continue;
            };
            if trial_residuals.len() != residuals.len()
                || trial_residuals.iter().any(|r| !r.is_finite())
            {
                lambda = (lambda * 10.0).min(1e14);
                continue;
            }
            let trial_cost = trial_residuals.iter().map(|r| r * r).sum::<f64>();
            if trial_cost < cost {
                x = trial;
                residuals = trial_residuals;
                cost = trial_cost;
                lambda = (lambda * 0.3).max(1e-12);
                accepted = true;
                let residual_norm = residuals.iter().map(|r| r.abs()).fold(0.0_f64, f64::max);
                if residual_norm <= strict_tol
                    || step_norm <= step_tol * (1.0 + x.iter().map(|v| v.abs()).fold(0.0, f64::max))
                {
                    converged = true;
                }
                break;
            } else {
                lambda = (lambda * 10.0).min(1e14);
            }
            if lambda >= 1e14 {
                break;
            }
        }
        if converged || !accepted {
            if !converged {
                let residual_norm = residuals.iter().map(|r| r.abs()).fold(0.0_f64, f64::max);
                if (!exact && gradient_norm <= 1e-4 * (1.0 + cost))
                    || residual_norm <= ctol.max(strict_tol)
                {
                    converged = true;
                }
            }
            break;
        }
    }
    Ok(LmOutcome {
        x,
        converged,
        iterations,
    })
}

fn objective_gradient<F>(f: &mut F, x: &[f64]) -> Result<Vec<f64>, ValueError>
where
    F: FnMut(&[f64]) -> Result<f64, ValueError>,
{
    let n = x.len();
    let mut gradient = vec![0.0; n];
    let mut trial = x.to_vec();
    for i in 0..n {
        let h = finite_difference_step(x[i]).max(1e-8);
        let original = x[i];
        trial[i] = original + h;
        let plus = f(&trial)?;
        trial[i] = original - h;
        let minus = match f(&trial) {
            Ok(v) => v,
            Err(_) => {
                trial[i] = original;
                return Err(ValueError::NonFiniteResult);
            }
        };
        trial[i] = original;
        gradient[i] = (plus - minus) / (2.0 * h);
    }
    Ok(gradient)
}

struct BfgsOutcome {
    x: Vec<f64>,
    iterations: usize,
    converged: bool,
}

fn bfgs_minimize<F>(
    x0: &[f64],
    mut f: F,
    tol: f64,
    max_iterations: usize,
) -> Result<BfgsOutcome, ValueError>
where
    F: FnMut(&[f64]) -> Result<f64, ValueError>,
{
    let n = x0.len();
    if n == 0 {
        return Err(invalid_argument(
            "optimization requires at least one variable",
        ));
    }
    let mut x = x0.to_vec();
    let mut fx = f(&x)?;
    if !fx.is_finite() {
        return Err(ValueError::NonFiniteResult);
    }
    let mut gradient = objective_gradient(&mut f, &x)?;
    if gradient.iter().any(|g| !g.is_finite()) {
        return Err(ValueError::NonFiniteResult);
    }
    let mut inverse_hessian = vec![vec![0.0; n]; n];
    for (i, row) in inverse_hessian.iter_mut().enumerate() {
        row[i] = 1.0;
    }
    let grad_tol = (tol * 1e-7).clamp(1e-10, 1e-7);
    let step_tol = (tol * 1e-7).clamp(1e-12, 1e-8);
    let mut iterations = 0usize;
    let mut converged = false;
    for iteration in 1..=max_iterations {
        iterations = iteration;
        let gnorm = gradient.iter().map(|g| g.abs()).fold(0.0_f64, f64::max);
        if gnorm <= grad_tol * (1.0 + fx.abs()) {
            converged = true;
            break;
        }
        let mut direction: Vec<f64> = (0..n)
            .map(|i| {
                -(0..n)
                    .map(|j| inverse_hessian[i][j] * gradient[j])
                    .sum::<f64>()
            })
            .collect();
        let mut directional = direction
            .iter()
            .zip(&gradient)
            .map(|(p, g)| p * g)
            .sum::<f64>();
        if !directional.is_finite() || directional >= 0.0 {
            for (i, row) in inverse_hessian.iter_mut().enumerate() {
                for (j, cell) in row.iter_mut().enumerate() {
                    *cell = if i == j { 1.0 } else { 0.0 };
                }
            }
            direction = gradient.iter().map(|g| -g).collect();
            directional = direction.iter().zip(&gradient).map(|(p, g)| p * g).sum();
        }
        let max_dir = direction.iter().map(|d| d.abs()).fold(0.0_f64, f64::max);
        if !max_dir.is_finite() {
            return Err(ValueError::NonFiniteResult);
        }
        let scale_cap = 10.0 * (1.0 + x.iter().map(|v| v.abs()).fold(0.0, f64::max));
        if max_dir > scale_cap {
            let factor = scale_cap / max_dir;
            for d in &mut direction {
                *d *= factor;
            }
            directional *= factor;
        }
        let mut alpha = 1.0_f64;
        let mut accepted: Option<(Vec<f64>, f64)> = None;
        for _ in 0..40 {
            let trial: Vec<f64> = x
                .iter()
                .zip(&direction)
                .map(|(xi, di)| xi + alpha * di)
                .collect();
            if let Ok(f_trial) = f(&trial)
                && f_trial.is_finite()
                && f_trial <= fx + 1e-4 * alpha * directional
            {
                accepted = Some((trial, f_trial));
                break;
            }
            alpha *= 0.5;
        }
        let Some((new_x, new_fx)) = accepted else {
            // Possibly at a precision-limited optimum.
            if gnorm <= 1e-4 * (1.0 + fx.abs()) {
                converged = true;
            }
            break;
        };
        let new_gradient = match objective_gradient(&mut f, &new_x) {
            Ok(g) if g.iter().all(|v| v.is_finite()) => g,
            _ => {
                x = new_x;
                let _ = new_fx;
                break;
            }
        };
        let s: Vec<f64> = new_x.iter().zip(&x).map(|(a, b)| a - b).collect();
        let y: Vec<f64> = new_gradient
            .iter()
            .zip(&gradient)
            .map(|(a, b)| a - b)
            .collect();
        let mut sy = 0.0;
        let mut s_norm = 0.0;
        let mut y_norm = 0.0;
        for i in 0..n {
            sy += s[i] * y[i];
            s_norm += s[i] * s[i];
            y_norm += y[i] * y[i];
        }
        if sy > 1e-14 * s_norm.sqrt() * y_norm.sqrt() && sy > 1e-300 {
            let rho = 1.0 / sy;
            // BFGS inverse Hessian update:
            // H' = (I - rho s y^T) H (I - rho y s^T) + rho s s^T
            let mut hy = vec![0.0; n];
            for i in 0..n {
                hy[i] = (0..n).map(|j| inverse_hessian[i][j] * y[j]).sum();
            }
            let y_hy: f64 = y.iter().zip(&hy).map(|(a, b)| a * b).sum();
            let factor = (1.0 + rho * y_hy) * rho;
            for i in 0..n {
                for j in 0..n {
                    inverse_hessian[i][j] +=
                        factor * s[i] * s[j] - rho * (hy[i] * s[j] + s[i] * hy[j]);
                }
            }
        }
        let max_step = new_x
            .iter()
            .zip(&x)
            .map(|(a, b)| (a - b).abs())
            .fold(0.0_f64, f64::max);
        x = new_x;
        fx = new_fx;
        gradient = new_gradient;
        if max_step <= step_tol * (1.0 + x.iter().map(|v| v.abs()).fold(0.0_f64, f64::max)) {
            converged = true;
            break;
        }
    }
    Ok(BfgsOutcome {
        x,
        iterations,
        converged,
    })
}

fn penalty_value(problem: &Problem<'_>, x: &[f64], weight: f64) -> Result<f64, ValueError> {
    let residuals = problem.eval_constraints(x)?;
    let mut penalty = 0.0;
    for (constraint, residual) in problem.constraints.iter().zip(residuals) {
        let violation = match constraint.kind {
            SolveConstraintKind::Equal => residual,
            SolveConstraintKind::LessOrEqual => residual.max(0.0),
            SolveConstraintKind::GreaterOrEqual => (-residual).max(0.0),
        };
        penalty += weight * violation * violation;
    }
    if !penalty.is_finite() {
        return Err(ValueError::NonFiniteResult);
    }
    Ok(penalty)
}

fn evaluate_penalized(
    problem: &Problem<'_>,
    objective: &SolveFunction,
    maximize: bool,
    weight: f64,
    x: &[f64],
) -> Result<f64, ValueError> {
    let (objective_value, _) = problem.eval_objective(objective, x, maximize)?;
    let penalty = penalty_value(problem, x, weight)?;
    let total = objective_value + penalty;
    if total.is_finite() {
        Ok(total)
    } else {
        Err(ValueError::NonFiniteResult)
    }
}

fn complex_attempt(
    complex: &ComplexProblem<'_>,
    x0: &[f64],
    is_minerr: bool,
    tol: f64,
    ctol: f64,
) -> Result<SolveResult, ValueError> {
    let outcome = levenberg_marquardt(
        x0,
        |x: &[f64]| complex.lm_residuals(x),
        tol,
        ctol,
        !is_minerr,
    )?;
    let raw = complex.eval_constraints(&outcome.x)?;
    let violation = complex.violation(&raw);
    let residual_norm = complex.residual_norm(&raw);
    let converged = if is_minerr {
        outcome.converged || violation <= ctol.max(1e-12)
    } else {
        violation <= ctol.max(1e-12)
    };
    if !converged {
        return Err(invalid_argument(format!(
            "solve block did not converge: constraint violation {violation:.3e} \
             (iterations {})",
            outcome.iterations
        )));
    }
    let solution = complex.values(&outcome.x)?;
    Ok(SolveResult {
        solution,
        objective: None,
        residual_norm,
        constraint_violation: violation,
        converged: true,
        iterations: outcome.iterations,
    })
}

fn solve_complex_find(
    complex: &ComplexProblem<'_>,
    is_minerr: bool,
    tol: f64,
    ctol: f64,
) -> Result<SolveResult, ValueError> {
    let base = complex.flat_initial();
    let mut seeds = vec![base.clone()];
    // A real stationary point can have a zero complex derivative (for
    // example sin(z) = z^2 + 1 at its real extremum). Perturbing the
    // imaginary direction leaves that saddle and reaches complex roots.
    let shift: Vec<f64> = base
        .iter()
        .enumerate()
        .map(|(index, value)| {
            if index % 2 == 0 {
                0.1 * (1.0 + value.abs())
            } else {
                0.0
            }
        })
        .collect();
    let mut plus = base.clone();
    for index in (1..plus.len()).step_by(2) {
        plus[index] += shift[index - 1];
    }
    seeds.push(plus);
    let mut minus = base.clone();
    for index in (1..minus.len()).step_by(2) {
        minus[index] -= shift[index - 1];
    }
    seeds.push(minus);
    let mut alternating = base;
    let mut sign = 1.0;
    for index in (1..alternating.len()).step_by(2) {
        alternating[index] += sign * shift[index - 1];
        sign = -sign;
    }
    seeds.push(alternating);

    let mut first_error = None;
    for seed in seeds {
        match complex_attempt(complex, &seed, is_minerr, tol, ctol) {
            Ok(result) => return Ok(result),
            Err(error) => {
                if first_error.is_none() {
                    first_error = Some(error);
                }
            }
        }
    }
    Err(first_error.unwrap_or_else(|| invalid_argument("solve block did not converge")))
}

fn solve_real_find(
    spec: &SolveBlockSpec,
    is_minerr: bool,
    tol: f64,
    ctol: f64,
) -> Result<SolveResult, ValueError> {
    let problem = Problem::new(spec)?;
    let (x, iterations) = if is_minerr {
        let mut cost = |trial: &[f64]| -> Result<f64, ValueError> {
            let residuals = problem.eval_constraints(trial)?;
            let mut sum = 0.0;
            for (constraint, residual) in problem.constraints.iter().zip(residuals) {
                let value = match constraint.kind {
                    SolveConstraintKind::Equal => residual,
                    SolveConstraintKind::LessOrEqual => residual.max(0.0),
                    SolveConstraintKind::GreaterOrEqual => (-residual).max(0.0),
                };
                sum += value * value;
            }
            Ok(sum)
        };
        let outcome = bfgs_minimize(&problem.x, &mut cost, 1e-9, MAX_SOLVER_ITERATIONS)?;
        (outcome.x, outcome.iterations)
    } else {
        let outcome = levenberg_marquardt(
            &problem.x,
            |x: &[f64]| problem.lm_residuals(x),
            tol,
            ctol,
            true,
        )?;
        (outcome.x, outcome.iterations)
    };
    let raw = problem.eval_constraints(&x)?;
    let violation = problem.constraint_violation_from_residuals(&raw);
    let residual_norm = problem.residual_norm(&raw);
    let converged = if is_minerr {
        true
    } else {
        violation <= ctol.max(1e-12)
    };
    if !converged {
        return Err(invalid_argument(format!(
            "solve block did not converge: constraint violation {violation:.3e} \
             (iterations {iterations})"
        )));
    }
    let solution = x
        .iter()
        .zip(&problem.metas)
        .map(|(value, meta)| meta.to_value(*value))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(SolveResult {
        solution,
        objective: None,
        residual_norm,
        constraint_violation: violation,
        converged: true,
        iterations,
    })
}

/// Solve a [`SolveBlockSpec`] with the given `TOL` and `CTOL` settings.
pub fn solve_block(spec: &SolveBlockSpec, tol: f64, ctol: f64) -> Result<SolveResult, ValueError> {
    if !tol.is_finite() || tol <= 0.0 || tol > 1.0 {
        return Err(invalid_argument("TOL must be a finite number in (0, 1]"));
    }
    if !ctol.is_finite() || ctol <= 0.0 || ctol > 1.0 {
        return Err(invalid_argument("CTOL must be a finite number in (0, 1]"));
    }
    match &spec.objective_or_call {
        SolveCall::Find | SolveCall::Minerr => {
            let is_minerr = matches!(spec.objective_or_call, SolveCall::Minerr);
            let complex = ComplexProblem::new(spec)?;
            if complex.needs_complex {
                return solve_complex_find(&complex, is_minerr, tol, ctol);
            }
            match solve_real_find(spec, is_minerr, tol, ctol) {
                Ok(result) => Ok(result),
                Err(real_error) if !is_minerr => {
                    solve_complex_find(&complex, is_minerr, tol, ctol).map_err(|_| real_error)
                }
                Err(error) => Err(error),
            }
        }
        SolveCall::Minimize(objective) | SolveCall::Maximize(objective) => {
            let problem = Problem::new(spec)?;
            let target_violation = (ctol * 1e-4).clamp(1e-10, 1e-6);
            let maximize = matches!(spec.objective_or_call, SolveCall::Maximize(_));
            let mut x = problem.x.clone();
            let mut total_iterations = 0usize;
            if problem.constraints.is_empty() {
                let outcome = {
                    let problem_ref = &problem;
                    let mut f = |trial: &[f64]| {
                        problem_ref
                            .eval_objective(objective, trial, maximize)
                            .map(|(v, _)| v)
                    };
                    bfgs_minimize(&x, &mut f, tol, MAX_SOLVER_ITERATIONS)?
                };
                total_iterations += outcome.iterations;
                x = outcome.x;
                if !outcome.converged {
                    return Err(invalid_argument(format!(
                        "solve block did not converge within {total_iterations} iterations"
                    )));
                }
            } else {
                let schedule = [
                    10.0_f64,
                    100.0,
                    1_000.0,
                    10_000.0,
                    100_000.0,
                    1_000_000.0,
                    1e7,
                    1e8,
                    1e9,
                ];
                for weight in schedule {
                    let outcome = {
                        let problem_ref = &problem;
                        let mut f = |trial: &[f64]| {
                            evaluate_penalized(problem_ref, objective, maximize, weight, trial)
                        };
                        bfgs_minimize(&x, &mut f, tol, 80)?
                    };
                    total_iterations += outcome.iterations;
                    x = outcome.x;
                    let residuals = problem.eval_constraints(&x)?;
                    let violation = problem.constraint_violation_from_residuals(&residuals);
                    if violation <= target_violation {
                        break;
                    }
                }
            }
            let residuals = problem.eval_constraints(&x)?;
            let violation = problem.constraint_violation_from_residuals(&residuals);
            let objective_value = problem.eval_objective(objective, &x, maximize)?.1;
            if !matches_base_finite(&objective_value) {
                return Err(ValueError::NonFiniteResult);
            }
            if violation > ctol {
                return Err(invalid_argument(format!(
                    "solve block did not converge: constraint violation {violation:.3e} \
                     (iterations {total_iterations})"
                )));
            }
            let solution = x
                .iter()
                .zip(&problem.metas)
                .map(|(value, meta)| meta.to_value(*value))
                .collect::<Result<Vec<_>, _>>()?;
            Ok(SolveResult {
                solution,
                objective: Some(objective_value),
                residual_norm: residuals.iter().map(|r| r * r).sum::<f64>().sqrt(),
                constraint_violation: violation,
                converged: true,
                iterations: total_iterations,
            })
        }
    }
}

fn matches_base_finite(value: &Value) -> bool {
    match value {
        Value::Number(n) => n.re().is_finite() && n.im().is_finite(),
        Value::Quantity(q) => q.value.re().is_finite() && q.value.im().is_finite(),
        _ => false,
    }
}
