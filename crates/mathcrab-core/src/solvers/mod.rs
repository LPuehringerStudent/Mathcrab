//! Numerical solvers and differential equation engines aligned with Mathcad Prime 12.
//!
//! This module provides:
//! - Scalar root finding (`root`) using Brent's method for bracketed calls and a
//!   safeguarded secant/Müller search around an initial guess otherwise.
//! - Polynomial roots (`polyroots`) via Laguerre deflation with a companion-matrix
//!   shifted QR eigenvalue fallback, preserving geometric coefficient units.
//! - Nonlinear equation and optimization solve blocks (`Find`, `Minerr`,
//!   `Minimize`, `Maximize`) via Levenberg-Marquardt, BFGS, and penalized
//!   constrained optimization.
//! - Initial value problem solvers (`rkfixed`, `Rkadapt`, `Bulstoer`, `Adams`,
//!   `BDF`, `AdamsBDF`, `Radau`, `Stiffb`, `Stiffr`, `statespace`), boundary
//!   value shooting (`sbval`, `bvalfit`), and the interpolated callable returned
//!   by `Odesolve`.
//! - Partial differential equations in one space dimension (`numol`).
//! - Poisson's equation on a square grid (`relax`, `multigrid`).
//!
//! Every iterative kernel has deterministic iteration caps and reports explicit
//! non-convergence diagnostics instead of hanging.

use mathcrab_units::Dimension;

use crate::error::ValueError;
use crate::numeric::Number;
use crate::value::Value;

mod banded;
pub mod ode;
pub mod pde;
pub mod poisson;
pub mod polyroots;
pub mod root;
pub mod solve_block;

pub(crate) use ode::{
    Derivative, SOLUTION_LOOKUP, StateMetas, interpolate_field, odesolve_with, shoot,
    solution_field, solution_function, solve_ode_with, store_derivative,
};
pub use ode::{
    JacobianFunction, OdeExtras, OdeMethod, bvalfit_value, interpolate_solution, odesolve_function,
    radau_value, rkadapt_value, rkfixed_value, sbval_value, solve_ode, statespace_value,
    stiffb_value, stiffr_value,
};
pub(crate) use pde::{Edge, LineProblem, MIN_SPACE_POINTS, parse_interval};
pub use pde::{PdeGrid, numol_value};
pub use poisson::{multigrid, relax};
pub use polyroots::polyroots;
pub use root::{root_bracketed, root_guess_or_bracket, root_unbracketed};
pub(crate) use solve_block::solve_linear;
pub use solve_block::{
    SolveBlockSpec, SolveCall, SolveConstraint, SolveConstraintKind, SolveGuess, SolveResult,
    solve_block,
};

/// Default Mathcad Prime 12 constraint tolerance (`CTOL = 1e-3`).
pub const DEFAULT_CTOL: f64 = 1e-3;

/// Deterministic cap on nonlinear/optimization solver iterations.
pub const MAX_SOLVER_ITERATIONS: usize = 200;

/// Deterministic cap on scalar root-finding iterations.
pub const MAX_ROOT_ITERATIONS: usize = 200;

/// Deterministic cap on ODE integration steps per output interval.
pub const MAX_ODE_STEPS: usize = 100_000;

/// Extract a real scalar in SI units from a number or non-affine quantity.
pub(crate) fn real_si(value: &Value, expected: &'static str) -> Result<f64, ValueError> {
    match value {
        Value::Number(Number::Real(x)) => {
            if x.is_finite() {
                Ok(*x)
            } else {
                Err(ValueError::NonFiniteResult)
            }
        }
        Value::Quantity(q) => {
            if q.is_point() {
                return Err(ValueError::InvalidTemperatureOperation);
            }
            match q.value {
                Number::Real(x) => {
                    if x.is_finite() {
                        Ok(x)
                    } else {
                        Err(ValueError::NonFiniteResult)
                    }
                }
                Number::Complex(_) => Err(ValueError::TypeMismatch {
                    expected,
                    found: value.kind(),
                }),
            }
        }
        Value::Number(Number::Complex(_)) => Err(ValueError::TypeMismatch {
            expected,
            found: value.kind(),
        }),
        other => Err(ValueError::TypeMismatch {
            expected,
            found: other.kind(),
        }),
    }
}

/// Scalar unit metadata used when rebuilding trial values for unit-aware solvers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ScalarMeta {
    pub dim: Dimension,
    pub display: Option<String>,
}

impl ScalarMeta {
    pub(crate) fn from_value(
        value: &Value,
        expected: &'static str,
    ) -> Result<(f64, Self), ValueError> {
        match value {
            Value::Number(Number::Real(x)) => {
                if !x.is_finite() {
                    return Err(ValueError::NonFiniteResult);
                }
                Ok((
                    *x,
                    Self {
                        dim: Dimension::DIMENSIONLESS,
                        display: None,
                    },
                ))
            }
            Value::Number(Number::Complex(_)) => Err(ValueError::TypeMismatch {
                expected,
                found: value.kind(),
            }),
            Value::Quantity(q) => {
                if q.is_point() {
                    return Err(ValueError::InvalidTemperatureOperation);
                }
                match q.value {
                    Number::Real(x) => {
                        if !x.is_finite() {
                            return Err(ValueError::NonFiniteResult);
                        }
                        Ok((
                            x,
                            Self {
                                dim: q.dim,
                                display: q.display.clone(),
                            },
                        ))
                    }
                    Number::Complex(_) => Err(ValueError::TypeMismatch {
                        expected,
                        found: value.kind(),
                    }),
                }
            }
            other => Err(ValueError::TypeMismatch {
                expected,
                found: other.kind(),
            }),
        }
    }

    pub(crate) fn from_any(
        value: &Value,
        expected: &'static str,
    ) -> Result<(Number, Self), ValueError> {
        match value {
            Value::Number(n) => {
                if !n.re().is_finite() || !n.im().is_finite() {
                    return Err(ValueError::NonFiniteResult);
                }
                Ok((
                    *n,
                    Self {
                        dim: Dimension::DIMENSIONLESS,
                        display: None,
                    },
                ))
            }
            Value::Quantity(q) => {
                if q.is_point() {
                    return Err(ValueError::InvalidTemperatureOperation);
                }
                let n = q.value;
                if !n.re().is_finite() || !n.im().is_finite() {
                    return Err(ValueError::NonFiniteResult);
                }
                Ok((
                    n,
                    Self {
                        dim: q.dim,
                        display: q.display.clone(),
                    },
                ))
            }
            other => Err(ValueError::TypeMismatch {
                expected,
                found: other.kind(),
            }),
        }
    }

    pub(crate) fn to_value(&self, x: f64) -> Result<Value, ValueError> {
        self.to_value_number(Number::real(x)?)
    }

    /// Rebuild a value from a real or complex SI number, preserving dimensions.
    pub(crate) fn to_value_number(&self, number: Number) -> Result<Value, ValueError> {
        if self.dim.is_dimensionless() {
            Ok(Value::Number(number))
        } else {
            Value::quantity(number, self.dim, self.display.clone())
        }
    }
}

/// Build a dimensionless or dimensioned scalar value from a real SI number.
pub(crate) fn value_from_real(
    x: f64,
    dim: Dimension,
    display: Option<String>,
) -> Result<Value, ValueError> {
    let num = Number::real(x)?;
    if dim.is_dimensionless() {
        Ok(Value::Number(num))
    } else {
        Value::quantity(num, dim, display)
    }
}
