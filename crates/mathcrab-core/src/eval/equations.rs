//! Built-in solvers for differential equations.

use std::sync::Arc;

use crate::ast::Expr;
use crate::calculus;
use crate::error::ValueError;
use crate::numeric::Number;
use crate::ops::sentinel_single;
use crate::solvers::{self, OdeExtras, OdeMethod, PdeGrid};
use crate::value::{FunctionValue, Value};

use super::compiled::Sampler;
use super::derivative::UserDerivative;
use super::{
    Environment, EvalContext, integer_bound, require_function_arg, sentinel_many, tol_from_value,
    wrong_arity,
};

/// Optional arguments after the derivative function of an integrator.
#[derive(Default)]
struct Options<'a> {
    jacobian: Option<&'a Arc<FunctionValue>>,
    mass: Option<&'a Value>,
    tol: Option<f64>,
}

impl<'a> Options<'a> {
    /// Sort `args` by what they are, in the order `[J], [M], [tol]`.
    fn parse(name: &str, args: &'a [Value], method: OdeMethod) -> Result<Self, ValueError> {
        let takes_jacobian = matches!(
            method,
            OdeMethod::Radau | OdeMethod::Bdf | OdeMethod::AdamsBdf
        );
        let mut options = Self::default();
        for arg in args {
            let later = options.mass.is_some() || options.tol.is_some();
            match arg {
                Value::Function(function)
                    if takes_jacobian && !later && options.jacobian.is_none() =>
                {
                    options.jacobian = Some(function);
                }
                Value::Matrix(_) if method == OdeMethod::Radau && !later => {
                    options.mass = Some(arg);
                }
                Value::Number(_) if options.tol.is_none() => {
                    options.tol = Some(tol_from_value(arg)?);
                }
                other => {
                    return Err(ValueError::InvalidArgument(format!(
                        "{name} does not accept {} there",
                        other.kind()
                    )));
                }
            }
        }
        Ok(options)
    }
}

fn positive_count(value: &Value, name: &str) -> Result<usize, ValueError> {
    let raw = integer_bound(value, "number of steps")?;
    if raw <= 0 {
        return Err(ValueError::InvalidArgument(format!(
            "{name} expects a positive integer number of steps"
        )));
    }
    usize::try_from(raw)
        .map_err(|_| ValueError::InvalidArgument(format!("{name} step count is too large")))
}

fn equation_count(value: &Value, label: &str) -> Result<usize, ValueError> {
    usize::try_from(integer_bound(value, label)?)
        .map_err(|_| ValueError::InvalidArgument(format!("{label} must be a non-negative integer")))
}

fn method_by_name(name: &str) -> Result<OdeMethod, ValueError> {
    Ok(match name.to_ascii_lowercase().as_str() {
        "fixed" | "rkfixed" | "rk4" => OdeMethod::RkFixed,
        "adaptive" | "rkadapt" | "dormand-prince" => OdeMethod::RkAdapt,
        "adams" | "adams-bashforth-moulton" => OdeMethod::Adams,
        "bdf" => OdeMethod::Bdf,
        "bulstoer" => OdeMethod::Bulstoer,
        "radau" | "radau5" | "stiff" => OdeMethod::Radau,
        "stiffb" => OdeMethod::Stiffb,
        "auto" | "adamsbdf" | "adams/bdf" | "adams/bdf (auto)" => OdeMethod::AdamsBdf,
        other => {
            return Err(ValueError::InvalidArgument(format!(
                "unknown ODE method: {other}"
            )));
        }
    })
}

/// Whether [`Environment::eval_equation_builtin`] evaluates `name`, which is
/// in lower case.
pub(super) fn is_equation_builtin(name: &str) -> bool {
    matches!(
        name,
        "rkfixed"
            | "rkadapt"
            | "bulstoer"
            | "adams"
            | "bdf"
            | "adamsbdf"
            | "radau"
            | "stiffb"
            | "stiffr"
            | "statespace"
            | "sbval"
            | "bvalfit"
            | "relax"
            | "multigrid"
            | "numol"
            | "odesolve"
            | "__odesolve_interp"
    )
}

/// Pass several states as a vector and a single one as a scalar.
fn state_argument(states: &[Value]) -> Result<Value, ValueError> {
    match states {
        [state] => Ok(state.clone()),
        _ => Value::vector(states.to_vec()),
    }
}

impl Environment {
    #[inline(never)]
    pub(super) fn eval_equation_builtin(
        &self,
        name: &str,
        args: &[Value],
        ctx: &EvalContext<'_>,
    ) -> Result<Value, ValueError> {
        if let Some(sentinel) = sentinel_many(args.iter()) {
            return Ok(sentinel);
        }
        let scalar_ctx = ctx.scalar();
        // Functions of `x` and the state, called by value.
        let call = |function: &Arc<FunctionValue>, x: Value, states: &[Value]| {
            self.call_function(
                name,
                function,
                vec![x, state_argument(states)?],
                &scalar_ctx,
            )
        };
        let arity = |allowed: std::ops::RangeInclusive<usize>, text: &'static str| {
            if allowed.contains(&args.len()) {
                Ok(())
            } else {
                Err(wrong_arity(name, text, args.len()))
            }
        };
        let integrate = |method: OdeMethod| {
            let count = positive_count(&args[3], name)?;
            // A tolerance in front of the function is accepted as well.
            let (function, rest, early) = match (&args[4], args.get(5)) {
                (Value::Number(_), Some(function @ Value::Function(_))) => {
                    (function, &args[6..], Some(tol_from_value(&args[4])?))
                }
                (function, _) => (function, &args[5..], None),
            };
            let function = require_function_arg(function, name)?;
            let options = Options::parse(name, rest, method)?;
            let mut jacobian = options
                .jacobian
                .map(|function| move |x: Value, y: &[Value]| call(function, x, y));
            solvers::solve_ode_with(
                (&args[0], &args[1], &args[2]),
                count,
                UserDerivative::new(self, &scalar_ctx, name, &function),
                method,
                OdeExtras {
                    jacobian: jacobian
                        .as_mut()
                        .map(|closure| closure as &mut solvers::JacobianFunction<'_>),
                    mass: options.mass,
                },
                options.tol.or(early).unwrap_or(self.tol),
            )
        };
        match name {
            "rkfixed" => {
                arity(5..=5, "5")?;
                integrate(OdeMethod::RkFixed)
            }
            "rkadapt" | "bulstoer" | "adams" => {
                arity(5..=6, "5 or 6")?;
                integrate(match name {
                    "rkadapt" => OdeMethod::RkAdapt,
                    "adams" => OdeMethod::Adams,
                    _ => OdeMethod::Bulstoer,
                })
            }
            "bdf" | "adamsbdf" => {
                arity(5..=7, "5 to 7")?;
                integrate(match name {
                    "bdf" => OdeMethod::Bdf,
                    _ => OdeMethod::AdamsBdf,
                })
            }
            "radau" => {
                arity(5..=8, "5 to 8")?;
                integrate(OdeMethod::Radau)
            }
            "stiffb" | "stiffr" => {
                arity(5..=6, "6")?;
                if name == "stiffb" && args.len() == 5 {
                    return integrate(OdeMethod::Radau);
                }
                arity(6..=6, "6")?;
                let count = positive_count(&args[3], name)?;
                let function = require_function_arg(&args[4], name)?;
                let partials = require_function_arg(&args[5], name)?;
                let rhs = |x: Value, y: &[Value]| call(&function, x, y);
                let partials = |x: Value, y: &[Value]| call(&partials, x, y);
                if name == "stiffb" {
                    solvers::stiffb_value(
                        &args[0], &args[1], &args[2], count, rhs, partials, self.tol,
                    )
                } else {
                    let problem = (&args[0], &args[1], &args[2]);
                    solvers::stiffr_value(problem, count, rhs, partials, self.tol)
                }
            }
            "statespace" => {
                arity(5..=7, "5 or 7")?;
                if args.len() == 6 {
                    return Err(wrong_arity(name, "5 or 7", 6));
                }
                let count = positive_count(&args[3], name)?;
                let function_of_time = |index: usize| -> Result<_, ValueError> {
                    let function = require_function_arg(&args[index], name)?;
                    Ok(move |t: Value| self.call_function(name, &function, vec![t], &scalar_ctx))
                };
                let input = match args.len() {
                    7 => {
                        let (gain, input) = (function_of_time(5)?, function_of_time(6)?);
                        Some(move |t: Value| gain(t.clone())?.checked_mul(&input(t)?))
                    }
                    _ => None,
                };
                let problem = (&args[0], &args[1], &args[2]);
                solvers::statespace_value(problem, count, function_of_time(4)?, input, self.tol)
            }
            "sbval" => {
                arity(6..=6, "6")?;
                let derivative = require_function_arg(&args[3], name)?;
                let load = require_function_arg(&args[4], name)?;
                let score = require_function_arg(&args[5], name)?;
                solvers::sbval_value(
                    &args[0],
                    &args[1],
                    &args[2],
                    |x, y| call(&derivative, x, y),
                    |x, v| call(&load, x, v),
                    |x, y| call(&score, x, y),
                    self.tol,
                )
            }
            "bvalfit" => {
                arity(9..=9, "9")?;
                let [derivative, load1, load2, score] = [
                    require_function_arg(&args[5], name)?,
                    require_function_arg(&args[6], name)?,
                    require_function_arg(&args[7], name)?,
                    require_function_arg(&args[8], name)?,
                ];
                solvers::bvalfit_value(
                    [&args[0], &args[1]],
                    [&args[2], &args[3], &args[4]],
                    |x, y| call(&derivative, x, y),
                    (
                        |x, v: &[Value]| call(&load1, x, v),
                        |x, v: &[Value]| call(&load2, x, v),
                    ),
                    |x, y| call(&score, x, y),
                    self.tol,
                )
            }
            "relax" => {
                arity(8..=8, "8")?;
                let Value::Number(Number::Real(radius)) = args[7] else {
                    return Err(ValueError::TypeMismatch {
                        expected: "a real number between 0 and 1",
                        found: args[7].kind(),
                    });
                };
                let coefficients = [&args[0], &args[1], &args[2], &args[3], &args[4]];
                solvers::relax(coefficients, &args[5], &args[6], radius)
            }
            "multigrid" => {
                arity(2..=2, "2")?;
                solvers::multigrid(&args[0], positive_count(&args[1], name)?)
            }
            "numol" => {
                arity(9..=9, "9")?;
                let grid = PdeGrid {
                    space: &args[0],
                    space_points: positive_count(&args[1], name)?,
                    time: &args[2],
                    time_points: positive_count(&args[3], name)?,
                };
                let equations = (
                    equation_count(&args[4], "num_pde")?,
                    equation_count(&args[5], "num_pae")?,
                );
                let rhs = require_function_arg(&args[6], name)?;
                let initial = require_function_arg(&args[7], name)?;
                let edges = require_function_arg(&args[8], name)?;
                let call = |function: &Arc<FunctionValue>, args: Vec<Value>| {
                    self.call_function(name, function, args, &scalar_ctx)
                };
                solvers::numol_value(
                    grid,
                    equations,
                    |args| call(&rhs, args.into()),
                    |x| call(&initial, vec![x]),
                    |t| call(&edges, vec![t]),
                    self.tol,
                )
            }
            "odesolve" => {
                arity(4..=6, "4, 5 or 6")?;
                let (count, function) = match args.len() {
                    4 => (100, &args[3]),
                    _ => (positive_count(&args[3], name)?, &args[4]),
                };
                let method = match args.get(5) {
                    Some(Value::String(text)) => method_by_name(text.as_str())?,
                    Some(other) => {
                        return Err(ValueError::TypeMismatch {
                            expected: "a method name string",
                            found: other.kind(),
                        });
                    }
                    None => OdeMethod::AdamsBdf,
                };
                let function = require_function_arg(function, name)?;
                solvers::odesolve_with(
                    &args[0],
                    &args[1],
                    &args[2],
                    count,
                    UserDerivative::new(self, &scalar_ctx, name, &function),
                    method,
                    self.tol,
                )
            }
            "__odesolve_interp" => {
                arity(2..=2, "2")?;
                solvers::interpolate_solution(&args[0], &args[1])
            }
            _ => Err(ValueError::UnknownFunction(name.to_string())),
        }
    }

    /// `Jacob(F(x), x, [k])`: partial derivatives of every component of `F(x)`
    /// by every element of the vector `x`, at the current value of `x`.
    ///
    /// `k` sets the number of columns; `F` does not depend on elements that
    /// `x` does not have.
    #[inline(never)]
    pub(super) fn eval_jacobian(
        &self,
        args: &[Expr],
        ctx: &EvalContext<'_>,
    ) -> Result<Value, ValueError> {
        let (body, var, columns) = match args {
            [body, var] => (body, var, None),
            [body, var, columns] => (body, var, Some(columns)),
            _ => return Err(wrong_arity("Jacob", "2 or 3", args.len())),
        };
        let Expr::Ident(var) = var else {
            return Err(ValueError::InvalidArgument(
                "the second argument of Jacob must be the name of a variable".into(),
            ));
        };
        let scalar_ctx = ctx.scalar();
        let point = self.lookup_ident(var, &scalar_ctx)?;
        if let Some(sentinel) = sentinel_single(&point) {
            return Ok(sentinel);
        }
        let elements = match &point {
            Value::Vector(items) => items.clone(),
            Value::Matrix(matrix) if matrix.cols == 1 => matrix.data.clone(),
            Value::Number(_) | Value::Quantity(_) => vec![point.clone()],
            other => {
                return Err(ValueError::TypeMismatch {
                    expected: "a vector",
                    found: other.kind(),
                });
            }
        };
        let is_scalar = matches!(point, Value::Number(_) | Value::Quantity(_));
        let columns = match columns {
            Some(expr) => positive_count(&self.eval_in(expr, &scalar_ctx)?, "Jacob")?,
            None => elements.len(),
        };
        let sampler = Sampler::body(self, var, body, &scalar_ctx);
        let components = |value: Value| match value {
            Value::Vector(items) => Ok(items),
            Value::Matrix(matrix) if matrix.cols == 1 => Ok(matrix.data),
            value @ (Value::Number(_) | Value::Quantity(_)) => Ok(vec![value]),
            other => Err(ValueError::TypeMismatch {
                expected: "a vector function",
                found: other.kind(),
            }),
        };
        let start = if is_scalar {
            point.clone()
        } else {
            Value::vector(elements.clone())?
        };
        let rows = components(sampler.sample(start)?)?.len();
        let zero = Value::Number(Number::Real(0.0));
        let mut cells = vec![
            zero;
            rows.saturating_mul(columns)
                .min(crate::linalg::MAX_MATRIX_LEN)
        ];
        if cells.len() < rows * columns {
            return Err(ValueError::InvalidArgument(
                "the Jacobian matrix would be too large".into(),
            ));
        }
        for (col, element) in elements.iter().enumerate().take(columns) {
            for row in 0..rows {
                cells[row * columns + col] = calculus::numeric_derivative(element, 1, |sample| {
                    let argument = if is_scalar {
                        sample
                    } else {
                        let mut moved = elements.clone();
                        moved[col] = sample;
                        Value::vector(moved)?
                    };
                    components(sampler.sample(argument)?)?
                        .into_iter()
                        .nth(row)
                        .ok_or_else(|| {
                            ValueError::InvalidArgument(
                                "the function changes the length of its result".into(),
                            )
                        })
                })?;
            }
        }
        Value::matrix(rows, columns, cells)
    }
}
