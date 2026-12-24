//! Rewrites, continued fractions and integral transforms.

use crate::assume::AssumptionSet;
use crate::canonical::normalize_budgeted_cancel_ref;
use crate::error::{CancelFlag, LimitKind, SymbolicBudget, SymbolicError, checkpoint};
use crate::exact::ExactRational;
use crate::expr::{BuiltinFunction, Constant, Symbol, SymbolicExpr, SymbolicFunction};
use crate::util;

mod families;
mod fourier;
mod generalized;
mod poles;

pub use fourier::FourierFactors;
pub(crate) use fourier::{mirrored, with_factors};

/// Target family for `rewrite(expr, target)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RewriteTarget {
    /// Rewrite trigonometric and hyperbolic functions in exponentials.
    Exp,
    /// Rewrite inverse trigonometric and inverse hyperbolic functions in logarithms.
    Ln,
    /// Rewrite logarithms to the base 10.
    Log,
    /// Rewrite in sines and cosines.
    SinCos,
    /// Rewrite in hyperbolic sines and cosines.
    SinhCosh,
    /// Rewrite trigonometric functions in terms of cotangent (half-angle).
    Cot,
    /// Rewrite hyperbolic functions in terms of coth (half-angle).
    Coth,
    /// Rewrite inverse trigonometric functions in terms of asin.
    Asin,
    /// Rewrite inverse trigonometric functions in terms of acos.
    Acos,
    /// Rewrite inverse trigonometric functions in terms of atan.
    Atan,
    /// Rewrite inverse trigonometric functions in terms of acot.
    Acot,
    /// Rewrite angles in terms of atan2.
    Atan2,
    /// Rewrite angles in terms of arg.
    Arg,
    /// Rewrite factorials and binomials in terms of the gamma function.
    Gamma,
    /// Rewrite gamma functions and binomials in terms of factorials.
    Factorial,
    /// Rewrite steps in terms of the sign function.
    Sign,
    /// Rewrite signs in terms of the Heaviside step.
    Heaviside,
    /// Rewrite trigonometric functions in terms of sine.
    Sin,
    /// Rewrite trigonometric functions in terms of cosine.
    Cos,
    /// Rewrite trigonometric functions in terms of tangent (half-angle).
    Tan,
    /// Rewrite hyperbolic and exponential expressions in terms of sinh.
    Sinh,
    /// Rewrite hyperbolic and exponential expressions in terms of cosh.
    Cosh,
    /// Rewrite hyperbolic and exponential expressions in terms of tanh.
    Tanh,
    /// Rewrite complex exponentials into rectangular `re + i*im` form.
    Rectangular,
    /// Rewrite a rectangular complex expression into `r*exp(i*theta)` polar form.
    Polar,
}

impl RewriteTarget {
    /// Canonical lowercase target name.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Exp => "exp",
            Self::Ln => "ln",
            Self::Log => "log",
            Self::SinCos => "sincos",
            Self::SinhCosh => "sinhcosh",
            Self::Cot => "cot",
            Self::Coth => "coth",
            Self::Asin => "asin",
            Self::Acos => "acos",
            Self::Atan => "atan",
            Self::Acot => "acot",
            Self::Atan2 => "atan2",
            Self::Arg => "arg",
            Self::Gamma => "gamma",
            Self::Factorial => "fact",
            Self::Sign => "sign",
            Self::Heaviside => "Φ",
            Self::Sin => "sin",
            Self::Cos => "cos",
            Self::Tan => "tan",
            Self::Sinh => "sinh",
            Self::Cosh => "cosh",
            Self::Tanh => "tanh",
            Self::Rectangular => "rectangular",
            Self::Polar => "polar",
        }
    }

    /// Parse a rewrite target name.
    pub fn from_name(name: &str) -> Option<Self> {
        Some(match name {
            "exp" | "e" => Self::Exp,
            "ln" => Self::Ln,
            "log" => Self::Log,
            "sincos" => Self::SinCos,
            "sinhcosh" => Self::SinhCosh,
            "cot" => Self::Cot,
            "coth" => Self::Coth,
            "asin" => Self::Asin,
            "acos" => Self::Acos,
            "atan" => Self::Atan,
            "acot" => Self::Acot,
            "atan2" => Self::Atan2,
            "arg" => Self::Arg,
            "gamma" | "Γ" => Self::Gamma,
            "fact" => Self::Factorial,
            "sign" | "signum" => Self::Sign,
            "Φ" | "Heaviside" => Self::Heaviside,
            "sin" => Self::Sin,
            "cos" => Self::Cos,
            "tan" => Self::Tan,
            "sinh" => Self::Sinh,
            "cosh" => Self::Cosh,
            "tanh" => Self::Tanh,
            "rectangular" | "rect" => Self::Rectangular,
            "polar" => Self::Polar,
            _ => return None,
        })
    }
}

/// Integral transform families.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TransformKind {
    /// Bilateral/unilateral Laplace transform `t -> s`.
    Laplace,
    /// Inverse Laplace transform `s -> t`.
    InverseLaplace,
    /// Fourier transform `t -> omega`.
    Fourier,
    /// Inverse Fourier transform `omega -> t`.
    InverseFourier,
    /// Unilateral Z transform `n -> z`.
    Z,
    /// Inverse Z transform `z -> n`.
    InverseZ,
}

impl TransformKind {
    /// Canonical lowercase command name.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Laplace => "laplace",
            Self::InverseLaplace => "invlaplace",
            Self::Fourier => "fourier",
            Self::InverseFourier => "invfourier",
            Self::Z => "ztrans",
            Self::InverseZ => "invztrans",
        }
    }

    /// Parse a transform command name.
    pub fn from_name(name: &str) -> Option<Self> {
        Some(match name {
            "laplace" => Self::Laplace,
            "invlaplace" => Self::InverseLaplace,
            "fourier" => Self::Fourier,
            "invfourier" => Self::InverseFourier,
            "ztrans" => Self::Z,
            "invztrans" => Self::InverseZ,
            _ => return None,
        })
    }

    /// Default source variable for variable-count command forms.
    pub const fn default_source(self) -> &'static str {
        match self {
            Self::Laplace | Self::Fourier => "t",
            Self::InverseLaplace => "s",
            Self::Z => "n",
            Self::InverseFourier => "w",
            Self::InverseZ => "z",
        }
    }

    /// Default target variable for variable-count command forms.
    pub const fn default_target(self) -> &'static str {
        match self {
            Self::Laplace => "s",
            Self::InverseLaplace => "t",
            Self::Fourier => "w",
            Self::InverseFourier => "t",
            Self::Z => "z",
            Self::InverseZ => "n",
        }
    }
}

fn polynomial_has_positive_degree(
    coefficients: &std::collections::BTreeMap<u32, SymbolicExpr>,
) -> bool {
    coefficients.keys().any(|degree| *degree > 0)
}

// ---------------------------------------------------------------------------
// rewrites
// ---------------------------------------------------------------------------

struct RewriteCtx<'a> {
    target: RewriteTarget,
    budget: &'a SymbolicBudget,
    cancel: &'a dyn CancelFlag,
    steps: usize,
}

impl<'a> RewriteCtx<'a> {
    fn step(&mut self) -> Result<(), SymbolicError> {
        checkpoint(self.cancel)?;
        self.steps = self.steps.saturating_add(1);
        if self.steps > self.budget.max_rewrite_steps {
            return Err(SymbolicError::limit(
                LimitKind::RewriteSteps,
                self.steps,
                self.budget.max_rewrite_steps,
            ));
        }
        Ok(())
    }

    fn norm(&self, expr: &SymbolicExpr) -> Result<SymbolicExpr, SymbolicError> {
        normalize_budgeted_cancel_ref(expr, self.budget, self.cancel)
    }

    fn rewrite(
        &mut self,
        expr: &SymbolicExpr,
        depth: usize,
    ) -> Result<SymbolicExpr, SymbolicError> {
        if depth > self.budget.max_depth.min(128) {
            return Err(SymbolicError::LimitExceeded {
                kind: LimitKind::Depth,
                observed: depth as u64,
                allowed: self.budget.max_depth.min(128) as u64,
            });
        }
        self.step()?;
        let transformed = match expr {
            SymbolicExpr::Add(terms) => {
                let mut next = Vec::with_capacity(terms.len());
                for term in terms {
                    next.push(self.rewrite(term, depth + 1)?);
                }
                self.norm(&SymbolicExpr::Add(next))?
            }
            SymbolicExpr::Mul(factors) => {
                let mut next = Vec::with_capacity(factors.len());
                for factor in factors {
                    next.push(self.rewrite(factor, depth + 1)?);
                }
                self.norm(&SymbolicExpr::Mul(next))?
            }
            // `e^x` as written by hand is the same function as `exp(x)`.
            SymbolicExpr::Pow { base, exponent }
                if **base == SymbolicExpr::Constant(Constant::E) =>
            {
                let exponent = self.rewrite(exponent, depth + 1)?;
                let exp = SymbolicFunction::Builtin(BuiltinFunction::Exp);
                self.rewrite_call(&exp, &[exponent])?
            }
            SymbolicExpr::Pow { base, exponent } => {
                if let Some(result) = self.even_power_rule(base, exponent)? {
                    return self.rewrite(&result, depth + 1);
                }
                let base = self.rewrite(base, depth + 1)?;
                let exponent = self.rewrite(exponent, depth + 1)?;
                if self.target == RewriteTarget::Exp && !exponent.symbols().is_empty() {
                    return util::formula(
                        "exp($n*ln($b))",
                        &[("n", &exponent), ("b", &base)],
                        self.budget,
                        self.cancel,
                    );
                }
                self.norm(&SymbolicExpr::Pow {
                    base: Box::new(base),
                    exponent: Box::new(exponent),
                })?
            }
            SymbolicExpr::Call { function, args } => {
                let mut next = Vec::with_capacity(args.len());
                for arg in args {
                    next.push(self.rewrite(arg, depth + 1)?);
                }
                self.rewrite_call(function, &next)?
            }
            SymbolicExpr::Quantity {
                magnitude,
                dimension,
            } => {
                let magnitude = self.rewrite(magnitude, depth + 1)?;
                self.norm(&SymbolicExpr::Quantity {
                    magnitude: Box::new(magnitude),
                    dimension: *dimension,
                })?
            }
            SymbolicExpr::Exact(_)
            | SymbolicExpr::Approx(_)
            | SymbolicExpr::Symbol(_)
            | SymbolicExpr::Constant(_) => expr.clone(),
        };
        Ok(transformed)
    }

    /// `cos(x)^2 = 1 - sin(x)^2` and its relatives, for even powers.
    fn even_power_rule(
        &self,
        base: &SymbolicExpr,
        exponent: &SymbolicExpr,
    ) -> Result<Option<SymbolicExpr>, SymbolicError> {
        let (
            SymbolicExpr::Call {
                function: SymbolicFunction::Builtin(builtin),
                args,
            },
            SymbolicExpr::Exact(power),
        ) = (base, exponent)
        else {
            return Ok(None);
        };
        let source = match (builtin, self.target) {
            (BuiltinFunction::Cos, RewriteTarget::Sin) => "(1 - sin($x)^2)^$n",
            (BuiltinFunction::Sin, RewriteTarget::Cos) => "(1 - cos($x)^2)^$n",
            (BuiltinFunction::Cosh, RewriteTarget::Sinh) => "(1 + sinh($x)^2)^$n",
            (BuiltinFunction::Sinh, RewriteTarget::Cosh) => "(cosh($x)^2 - 1)^$n",
            _ => return Ok(None),
        };
        let (Some(power), [arg]) = (power.as_integer(), args.as_slice()) else {
            return Ok(None);
        };
        if power % 2 != 0 {
            return Ok(None);
        }
        let half = util::integer(power / 2, self.budget)?;
        util::formula(
            source,
            &[("x", arg), ("n", &half)],
            self.budget,
            self.cancel,
        )
        .map(Some)
    }

    fn rewrite_call(
        &mut self,
        function: &SymbolicFunction,
        args: &[SymbolicExpr],
    ) -> Result<SymbolicExpr, SymbolicError> {
        if let Some(source) = families::formula(self.target, function, args) {
            let names = ["x", "y"];
            let bindings: Vec<_> = names.into_iter().zip(args).collect();
            return util::formula(source, &bindings, self.budget, self.cancel);
        }
        if let SymbolicFunction::Builtin(builtin) = function
            && args.len() == 1
        {
            let x = args[0].clone();
            // exp(i*v) = cos(v) + i*sin(v)
            let euler = match self.target {
                RewriteTarget::Sin => Some("sin($v + pi/2) + i*sin($v)"),
                RewriteTarget::Cos => Some("cos($v) + i*cos($v - pi/2)"),
                _ => None,
            };
            if *builtin == BuiltinFunction::Exp
                && contains_imaginary(&x)
                && let Some(source) = euler
            {
                let v = util::formula("-i*$x", &[("x", &x)], self.budget, self.cancel)?;
                let v = util::tidy(&v, self.budget, self.cancel)?;
                return util::formula(source, &[("v", &v)], self.budget, self.cancel);
            }
            if let Some(result) = self.call_rule(*builtin, &x)? {
                return self.norm(&result);
            }
        }
        self.norm(&SymbolicExpr::Call {
            function: function.clone(),
            args: args.to_vec(),
        })
    }

    fn call_rule(
        &mut self,
        builtin: BuiltinFunction,
        x: &SymbolicExpr,
    ) -> Result<Option<SymbolicExpr>, SymbolicError> {
        let budget = self.budget;
        let cancel = self.cancel;
        let i = SymbolicExpr::Constant(Constant::ImaginaryUnit);
        let half = util::rational(1, 2, budget)?;
        let two = util::integer(2, budget)?;
        match self.target {
            RewriteTarget::Exp => {
                let (
                    sin_arg,
                    cos_arg,
                    sinh_arg,
                    cosh_arg,
                    tan_arg,
                    cot_arg,
                    sec_arg,
                    csc_arg,
                    tanh_arg,
                ) = match builtin {
                    BuiltinFunction::Sin => {
                        (Some(x), None, None, None, None, None, None, None, None)
                    }
                    BuiltinFunction::Cos => {
                        (None, Some(x), None, None, None, None, None, None, None)
                    }
                    BuiltinFunction::Tan => {
                        (None, None, None, None, Some(x), None, None, None, None)
                    }
                    BuiltinFunction::Cot => {
                        (None, None, None, None, None, Some(x), None, None, None)
                    }
                    BuiltinFunction::Sec => {
                        (None, None, None, None, None, None, Some(x), None, None)
                    }
                    BuiltinFunction::Csc => {
                        (None, None, None, None, None, None, None, Some(x), None)
                    }
                    BuiltinFunction::Sinh => {
                        (None, None, Some(x), None, None, None, None, None, None)
                    }
                    BuiltinFunction::Cosh => {
                        (None, None, None, Some(x), None, None, None, None, None)
                    }
                    BuiltinFunction::Tanh => {
                        (None, None, None, None, None, None, None, None, Some(x))
                    }
                    _ => (None, None, None, None, None, None, None, None, None),
                };
                if let Some(arg) = sin_arg {
                    let ix = util::mul(vec![i.clone(), arg.clone()], budget, cancel)?;
                    let neg_ix = util::neg(ix.clone(), budget, cancel)?;
                    let e1 = util::builtin(BuiltinFunction::Exp, vec![ix], budget, cancel)?;
                    let e2 = util::builtin(BuiltinFunction::Exp, vec![neg_ix], budget, cancel)?;
                    let diff = util::sub(e1, e2, budget, cancel)?;
                    let denom = util::mul(vec![two, i], budget, cancel)?;
                    return Ok(Some(util::div(diff, denom, budget, cancel)?));
                }
                if let Some(arg) = cos_arg {
                    let ix = util::mul(vec![i.clone(), arg.clone()], budget, cancel)?;
                    let neg_ix = util::neg(ix.clone(), budget, cancel)?;
                    let e1 = util::builtin(BuiltinFunction::Exp, vec![ix], budget, cancel)?;
                    let e2 = util::builtin(BuiltinFunction::Exp, vec![neg_ix], budget, cancel)?;
                    return Ok(Some(util::div(
                        util::add(vec![e1, e2], budget, cancel)?,
                        two,
                        budget,
                        cancel,
                    )?));
                }
                if let Some(arg) = tan_arg {
                    let sin =
                        util::builtin(BuiltinFunction::Sin, vec![arg.clone()], budget, cancel)?;
                    let cos =
                        util::builtin(BuiltinFunction::Cos, vec![arg.clone()], budget, cancel)?;
                    let sin_exp = self.rewrite(&sin, 1)?;
                    let cos_exp = self.rewrite(&cos, 1)?;
                    return Ok(Some(util::div(sin_exp, cos_exp, budget, cancel)?));
                }
                if let Some(arg) = cot_arg {
                    let sin =
                        util::builtin(BuiltinFunction::Sin, vec![arg.clone()], budget, cancel)?;
                    let cos =
                        util::builtin(BuiltinFunction::Cos, vec![arg.clone()], budget, cancel)?;
                    let sin_exp = self.rewrite(&sin, 1)?;
                    let cos_exp = self.rewrite(&cos, 1)?;
                    return Ok(Some(util::div(cos_exp, sin_exp, budget, cancel)?));
                }
                if let Some(arg) = sec_arg {
                    let cos =
                        util::builtin(BuiltinFunction::Cos, vec![arg.clone()], budget, cancel)?;
                    let cos_exp = self.rewrite(&cos, 1)?;
                    return Ok(Some(util::div(util::one(), cos_exp, budget, cancel)?));
                }
                if let Some(arg) = csc_arg {
                    let sin =
                        util::builtin(BuiltinFunction::Sin, vec![arg.clone()], budget, cancel)?;
                    let sin_exp = self.rewrite(&sin, 1)?;
                    return Ok(Some(util::div(util::one(), sin_exp, budget, cancel)?));
                }
                if let Some(arg) = sinh_arg {
                    let e1 =
                        util::builtin(BuiltinFunction::Exp, vec![arg.clone()], budget, cancel)?;
                    let e2 = util::builtin(
                        BuiltinFunction::Exp,
                        vec![util::neg(arg.clone(), budget, cancel)?],
                        budget,
                        cancel,
                    )?;
                    return Ok(Some(util::div(
                        util::sub(e1, e2, budget, cancel)?,
                        two,
                        budget,
                        cancel,
                    )?));
                }
                if let Some(arg) = cosh_arg {
                    let e1 =
                        util::builtin(BuiltinFunction::Exp, vec![arg.clone()], budget, cancel)?;
                    let e2 = util::builtin(
                        BuiltinFunction::Exp,
                        vec![util::neg(arg.clone(), budget, cancel)?],
                        budget,
                        cancel,
                    )?;
                    return Ok(Some(util::div(
                        util::add(vec![e1, e2], budget, cancel)?,
                        two,
                        budget,
                        cancel,
                    )?));
                }
                if let Some(arg) = tanh_arg {
                    let sinh =
                        util::builtin(BuiltinFunction::Sinh, vec![arg.clone()], budget, cancel)?;
                    let cosh =
                        util::builtin(BuiltinFunction::Cosh, vec![arg.clone()], budget, cancel)?;
                    let sinh_exp = self.rewrite(&sinh, 1)?;
                    let cosh_exp = self.rewrite(&cosh, 1)?;
                    return Ok(Some(util::div(sinh_exp, cosh_exp, budget, cancel)?));
                }
                Ok(None)
            }
            RewriteTarget::Ln => match builtin {
                BuiltinFunction::Asin => {
                    let x2 = util::pow(x.clone(), two.clone(), budget, cancel)?;
                    let inside = util::sub(util::one(), x2, budget, cancel)?;
                    let root = util::sqrt(inside, budget, cancel)?;
                    let ix = util::mul(vec![i.clone(), x.clone()], budget, cancel)?;
                    let sum = util::add(vec![ix, root], budget, cancel)?;
                    let log = util::builtin(BuiltinFunction::Ln, vec![sum], budget, cancel)?;
                    let negative_i = util::neg(i, budget, cancel)?;
                    Ok(Some(util::mul(vec![negative_i, log], budget, cancel)?))
                }
                BuiltinFunction::Acos => {
                    let pi_half = util::div(
                        SymbolicExpr::Constant(Constant::Pi),
                        two.clone(),
                        budget,
                        cancel,
                    )?;
                    let x2 = util::pow(x.clone(), two.clone(), budget, cancel)?;
                    let inside = util::sub(util::one(), x2, budget, cancel)?;
                    let root = util::sqrt(inside, budget, cancel)?;
                    let ix = util::mul(vec![i.clone(), x.clone()], budget, cancel)?;
                    let sum = util::add(vec![ix, root], budget, cancel)?;
                    let log = util::builtin(BuiltinFunction::Ln, vec![sum], budget, cancel)?;
                    let negative_i = util::neg(i, budget, cancel)?;
                    let asin = util::mul(vec![negative_i, log], budget, cancel)?;
                    Ok(Some(util::sub(pi_half, asin, budget, cancel)?))
                }
                BuiltinFunction::Atan => {
                    let ix = util::mul(vec![i.clone(), x.clone()], budget, cancel)?;
                    let one_minus = util::sub(util::one(), ix.clone(), budget, cancel)?;
                    let one_plus = util::add(vec![util::one(), ix], budget, cancel)?;
                    let log1 = util::builtin(BuiltinFunction::Ln, vec![one_minus], budget, cancel)?;
                    let log2 = util::builtin(BuiltinFunction::Ln, vec![one_plus], budget, cancel)?;
                    let diff = util::sub(log1, log2, budget, cancel)?;
                    let factor = util::div(i, two, budget, cancel)?;
                    Ok(Some(util::mul(vec![factor, diff], budget, cancel)?))
                }
                BuiltinFunction::Asinh => {
                    let x2 = util::pow(x.clone(), two.clone(), budget, cancel)?;
                    let inside = util::add(vec![x2, util::one()], budget, cancel)?;
                    let root = util::sqrt(inside, budget, cancel)?;
                    let sum = util::add(vec![x.clone(), root], budget, cancel)?;
                    Ok(Some(util::builtin(
                        BuiltinFunction::Ln,
                        vec![sum],
                        budget,
                        cancel,
                    )?))
                }
                BuiltinFunction::Acosh => {
                    let x2 = util::pow(x.clone(), two.clone(), budget, cancel)?;
                    let inside = util::sub(x2, util::one(), budget, cancel)?;
                    let root = util::sqrt(inside, budget, cancel)?;
                    let sum = util::add(vec![x.clone(), root], budget, cancel)?;
                    Ok(Some(util::builtin(
                        BuiltinFunction::Ln,
                        vec![sum],
                        budget,
                        cancel,
                    )?))
                }
                BuiltinFunction::Atanh => {
                    let one_plus = util::add(vec![util::one(), x.clone()], budget, cancel)?;
                    let one_minus = util::sub(util::one(), x.clone(), budget, cancel)?;
                    let log1 = util::builtin(BuiltinFunction::Ln, vec![one_plus], budget, cancel)?;
                    let log2 = util::builtin(BuiltinFunction::Ln, vec![one_minus], budget, cancel)?;
                    let diff = util::sub(log1, log2, budget, cancel)?;
                    Ok(Some(util::div(diff, two, budget, cancel)?))
                }
                _ => Ok(None),
            },
            RewriteTarget::Sin => match builtin {
                BuiltinFunction::Cos => {
                    let shift = util::add(
                        vec![
                            x.clone(),
                            util::div(SymbolicExpr::Constant(Constant::Pi), two, budget, cancel)?,
                        ],
                        budget,
                        cancel,
                    )?;
                    Ok(Some(util::builtin(
                        BuiltinFunction::Sin,
                        vec![shift],
                        budget,
                        cancel,
                    )?))
                }
                BuiltinFunction::Tan => {
                    let sin = util::builtin(BuiltinFunction::Sin, vec![x.clone()], budget, cancel)?;
                    let shift = util::add(
                        vec![
                            x.clone(),
                            util::div(
                                SymbolicExpr::Constant(Constant::Pi),
                                two.clone(),
                                budget,
                                cancel,
                            )?,
                        ],
                        budget,
                        cancel,
                    )?;
                    let cos_as_sin =
                        util::builtin(BuiltinFunction::Sin, vec![shift], budget, cancel)?;
                    Ok(Some(util::div(sin, cos_as_sin, budget, cancel)?))
                }
                BuiltinFunction::Cot => {
                    let shift = util::add(
                        vec![
                            x.clone(),
                            util::div(
                                SymbolicExpr::Constant(Constant::Pi),
                                two.clone(),
                                budget,
                                cancel,
                            )?,
                        ],
                        budget,
                        cancel,
                    )?;
                    let cos_as_sin =
                        util::builtin(BuiltinFunction::Sin, vec![shift], budget, cancel)?;
                    let sin = util::builtin(BuiltinFunction::Sin, vec![x.clone()], budget, cancel)?;
                    Ok(Some(util::div(cos_as_sin, sin, budget, cancel)?))
                }
                BuiltinFunction::Sec => {
                    let shift = util::add(
                        vec![
                            x.clone(),
                            util::div(
                                SymbolicExpr::Constant(Constant::Pi),
                                two.clone(),
                                budget,
                                cancel,
                            )?,
                        ],
                        budget,
                        cancel,
                    )?;
                    let cos_as_sin =
                        util::builtin(BuiltinFunction::Sin, vec![shift], budget, cancel)?;
                    Ok(Some(util::div(util::one(), cos_as_sin, budget, cancel)?))
                }
                BuiltinFunction::Csc => {
                    let sin = util::builtin(BuiltinFunction::Sin, vec![x.clone()], budget, cancel)?;
                    Ok(Some(util::div(util::one(), sin, budget, cancel)?))
                }
                _ => Ok(None),
            },
            RewriteTarget::Cos => match builtin {
                BuiltinFunction::Sin => {
                    let shift = util::sub(
                        x.clone(),
                        util::div(SymbolicExpr::Constant(Constant::Pi), two, budget, cancel)?,
                        budget,
                        cancel,
                    )?;
                    Ok(Some(util::builtin(
                        BuiltinFunction::Cos,
                        vec![shift],
                        budget,
                        cancel,
                    )?))
                }
                BuiltinFunction::Tan => {
                    let shift = util::sub(
                        x.clone(),
                        util::div(
                            SymbolicExpr::Constant(Constant::Pi),
                            two.clone(),
                            budget,
                            cancel,
                        )?,
                        budget,
                        cancel,
                    )?;
                    let sin_as_cos =
                        util::builtin(BuiltinFunction::Cos, vec![shift], budget, cancel)?;
                    let cos = util::builtin(BuiltinFunction::Cos, vec![x.clone()], budget, cancel)?;
                    Ok(Some(util::div(sin_as_cos, cos, budget, cancel)?))
                }
                BuiltinFunction::Cot => {
                    let shift = util::sub(
                        x.clone(),
                        util::div(
                            SymbolicExpr::Constant(Constant::Pi),
                            two.clone(),
                            budget,
                            cancel,
                        )?,
                        budget,
                        cancel,
                    )?;
                    let sin_as_cos =
                        util::builtin(BuiltinFunction::Cos, vec![shift], budget, cancel)?;
                    let cos = util::builtin(BuiltinFunction::Cos, vec![x.clone()], budget, cancel)?;
                    Ok(Some(util::div(cos, sin_as_cos, budget, cancel)?))
                }
                BuiltinFunction::Sec => {
                    let cos = util::builtin(BuiltinFunction::Cos, vec![x.clone()], budget, cancel)?;
                    Ok(Some(util::div(util::one(), cos, budget, cancel)?))
                }
                BuiltinFunction::Csc => {
                    let shift = util::sub(
                        x.clone(),
                        util::div(
                            SymbolicExpr::Constant(Constant::Pi),
                            two.clone(),
                            budget,
                            cancel,
                        )?,
                        budget,
                        cancel,
                    )?;
                    let sin_as_cos =
                        util::builtin(BuiltinFunction::Cos, vec![shift], budget, cancel)?;
                    Ok(Some(util::div(util::one(), sin_as_cos, budget, cancel)?))
                }
                _ => Ok(None),
            },
            RewriteTarget::Tan => {
                let half_x = util::mul(vec![x.clone(), half.clone()], budget, cancel)?;
                let t = util::builtin(BuiltinFunction::Tan, vec![half_x], budget, cancel)?;
                let t2 = util::pow(t.clone(), two.clone(), budget, cancel)?;
                let one_plus = util::add(vec![util::one(), t2.clone()], budget, cancel)?;
                let one_minus = util::sub(util::one(), t2, budget, cancel)?;
                match builtin {
                    BuiltinFunction::Sin => {
                        let numerator = util::mul(vec![two, t], budget, cancel)?;
                        Ok(Some(util::div(numerator, one_plus, budget, cancel)?))
                    }
                    BuiltinFunction::Cos => {
                        Ok(Some(util::div(one_minus, one_plus, budget, cancel)?))
                    }
                    BuiltinFunction::Cot => {
                        let numerator = util::mul(vec![two, t], budget, cancel)?;
                        Ok(Some(util::div(one_minus, numerator, budget, cancel)?))
                    }
                    BuiltinFunction::Sec => {
                        Ok(Some(util::div(one_plus, one_minus, budget, cancel)?))
                    }
                    BuiltinFunction::Csc => {
                        let numerator = util::mul(vec![two, t], budget, cancel)?;
                        Ok(Some(util::div(one_plus, numerator, budget, cancel)?))
                    }
                    _ => Ok(None),
                }
            }
            RewriteTarget::Sinh => match builtin {
                BuiltinFunction::Cosh => {
                    let shift_arg = util::add(
                        vec![
                            x.clone(),
                            util::mul(
                                vec![
                                    i.clone(),
                                    util::div(
                                        SymbolicExpr::Constant(Constant::Pi),
                                        two.clone(),
                                        budget,
                                        cancel,
                                    )?,
                                ],
                                budget,
                                cancel,
                            )?,
                        ],
                        budget,
                        cancel,
                    )?;
                    let sinh =
                        util::builtin(BuiltinFunction::Sinh, vec![shift_arg], budget, cancel)?;
                    let negative_i = util::neg(i, budget, cancel)?;
                    Ok(Some(util::mul(vec![negative_i, sinh], budget, cancel)?))
                }
                BuiltinFunction::Tanh => {
                    let sinh =
                        util::builtin(BuiltinFunction::Sinh, vec![x.clone()], budget, cancel)?;
                    let cosh =
                        util::builtin(BuiltinFunction::Cosh, vec![x.clone()], budget, cancel)?;
                    let sinh_only = self.rewrite(&sinh, 1)?;
                    let cosh_only = self.rewrite(&cosh, 1)?;
                    Ok(Some(util::div(sinh_only, cosh_only, budget, cancel)?))
                }
                BuiltinFunction::Exp => {
                    let sinh =
                        util::builtin(BuiltinFunction::Sinh, vec![x.clone()], budget, cancel)?;
                    let shift_arg = util::add(
                        vec![
                            x.clone(),
                            util::mul(
                                vec![
                                    i.clone(),
                                    util::div(
                                        SymbolicExpr::Constant(Constant::Pi),
                                        two.clone(),
                                        budget,
                                        cancel,
                                    )?,
                                ],
                                budget,
                                cancel,
                            )?,
                        ],
                        budget,
                        cancel,
                    )?;
                    let cosh_as_sinh =
                        util::builtin(BuiltinFunction::Sinh, vec![shift_arg], budget, cancel)?;
                    let negative_i = util::neg(i, budget, cancel)?;
                    let cosh_only = util::mul(vec![negative_i, cosh_as_sinh], budget, cancel)?;
                    Ok(Some(util::add(vec![sinh, cosh_only], budget, cancel)?))
                }
                _ => Ok(None),
            },
            RewriteTarget::Cosh => match builtin {
                BuiltinFunction::Sinh => {
                    let shift_arg = util::sub(
                        x.clone(),
                        util::mul(
                            vec![
                                i.clone(),
                                util::div(
                                    SymbolicExpr::Constant(Constant::Pi),
                                    two.clone(),
                                    budget,
                                    cancel,
                                )?,
                            ],
                            budget,
                            cancel,
                        )?,
                        budget,
                        cancel,
                    )?;
                    let cosh =
                        util::builtin(BuiltinFunction::Cosh, vec![shift_arg], budget, cancel)?;
                    Ok(Some(util::mul(vec![i, cosh], budget, cancel)?))
                }
                BuiltinFunction::Tanh => {
                    let sinh =
                        util::builtin(BuiltinFunction::Sinh, vec![x.clone()], budget, cancel)?;
                    let cosh =
                        util::builtin(BuiltinFunction::Cosh, vec![x.clone()], budget, cancel)?;
                    let sinh_only = self.rewrite(&sinh, 1)?;
                    let cosh_only = self.rewrite(&cosh, 1)?;
                    Ok(Some(util::div(sinh_only, cosh_only, budget, cancel)?))
                }
                BuiltinFunction::Exp => {
                    let cosh =
                        util::builtin(BuiltinFunction::Cosh, vec![x.clone()], budget, cancel)?;
                    let shift_arg = util::sub(
                        x.clone(),
                        util::mul(
                            vec![
                                i.clone(),
                                util::div(
                                    SymbolicExpr::Constant(Constant::Pi),
                                    two.clone(),
                                    budget,
                                    cancel,
                                )?,
                            ],
                            budget,
                            cancel,
                        )?,
                        budget,
                        cancel,
                    )?;
                    let sinh_as_cosh =
                        util::builtin(BuiltinFunction::Cosh, vec![shift_arg], budget, cancel)?;
                    let sinh_only = util::mul(vec![i, sinh_as_cosh], budget, cancel)?;
                    Ok(Some(util::add(vec![sinh_only, cosh], budget, cancel)?))
                }
                _ => Ok(None),
            },
            RewriteTarget::Tanh => {
                let half_x = util::mul(vec![x.clone(), half], budget, cancel)?;
                let t = util::builtin(BuiltinFunction::Tanh, vec![half_x], budget, cancel)?;
                let t2 = util::pow(t.clone(), two.clone(), budget, cancel)?;
                let one_plus = util::add(vec![util::one(), t2.clone()], budget, cancel)?;
                let one_minus = util::sub(util::one(), t2, budget, cancel)?;
                match builtin {
                    BuiltinFunction::Sinh => {
                        let numerator = util::mul(vec![two, t], budget, cancel)?;
                        Ok(Some(util::div(numerator, one_minus, budget, cancel)?))
                    }
                    BuiltinFunction::Cosh => {
                        Ok(Some(util::div(one_plus, one_minus, budget, cancel)?))
                    }
                    BuiltinFunction::Exp => Ok(Some(util::div(
                        util::add(vec![util::one(), t.clone()], budget, cancel)?,
                        util::sub(util::one(), t, budget, cancel)?,
                        budget,
                        cancel,
                    )?)),
                    _ => Ok(None),
                }
            }
            RewriteTarget::Rectangular => {
                if builtin == BuiltinFunction::Exp
                    && let Some((real, imaginary)) = split_complex_parts(x)
                    && !imaginary.is_zero()
                {
                    let exp_real = if real.is_zero() {
                        util::one()
                    } else {
                        util::builtin(BuiltinFunction::Exp, vec![real], budget, cancel)?
                    };
                    let cos_im = util::builtin(
                        BuiltinFunction::Cos,
                        vec![imaginary.clone()],
                        budget,
                        cancel,
                    )?;
                    let sin_im =
                        util::builtin(BuiltinFunction::Sin, vec![imaginary], budget, cancel)?;
                    let imaginary_term = util::mul(vec![i, sin_im], budget, cancel)?;
                    let rectangular = util::add(vec![cos_im, imaginary_term], budget, cancel)?;
                    return Ok(Some(util::mul(
                        vec![exp_real, rectangular],
                        budget,
                        cancel,
                    )?));
                }
                Ok(None)
            }
            _ => Ok(None),
        }
    }
}

fn split_complex_parts(expr: &SymbolicExpr) -> Option<(SymbolicExpr, SymbolicExpr)> {
    match expr {
        SymbolicExpr::Exact(_)
        | SymbolicExpr::Approx(_)
        | SymbolicExpr::Symbol(_)
        | SymbolicExpr::Constant(Constant::Pi | Constant::E) => Some((expr.clone(), util::zero())),
        SymbolicExpr::Constant(Constant::ImaginaryUnit) => Some((util::zero(), util::one())),
        SymbolicExpr::Add(terms) => {
            let mut real = Vec::new();
            let mut imaginary = Vec::new();
            for term in terms {
                let (r, i) = split_complex_parts(term)?;
                real.push(r);
                imaginary.push(i);
            }
            let real = if real.is_empty() {
                util::zero()
            } else {
                SymbolicExpr::Add(real)
            };
            let imaginary = if imaginary.is_empty() {
                util::zero()
            } else {
                SymbolicExpr::Add(imaginary)
            };
            Some((real, imaginary))
        }
        SymbolicExpr::Mul(factors) => {
            let mut real = util::one();
            let mut imaginary = util::zero();
            for factor in factors {
                let (fr, fi) = split_complex_parts(factor)?;
                let new_real = SymbolicExpr::Add(vec![
                    SymbolicExpr::Mul(vec![real.clone(), fr.clone()]),
                    SymbolicExpr::Mul(vec![
                        SymbolicExpr::Exact(ExactRational::new(-1, 1).ok()?),
                        imaginary.clone(),
                        fi.clone(),
                    ]),
                ]);
                let new_imaginary = SymbolicExpr::Add(vec![
                    SymbolicExpr::Mul(vec![real, fi]),
                    SymbolicExpr::Mul(vec![imaginary, fr]),
                ]);
                real = normalize_budgeted_cancel_ref(
                    &new_real,
                    &SymbolicBudget::default(),
                    &crate::error::NoCancel,
                )
                .ok()?;
                imaginary = normalize_budgeted_cancel_ref(
                    &new_imaginary,
                    &SymbolicBudget::default(),
                    &crate::error::NoCancel,
                )
                .ok()?;
            }
            Some((real, imaginary))
        }
        SymbolicExpr::Pow { base, exponent } => {
            if !contains_imaginary(exponent)
                && let SymbolicExpr::Exact(value) = exponent.as_ref()
                && value.is_integer()
                && !value.is_negative()
            {
                let power = value.as_integer().and_then(|v| u32::try_from(v).ok())?;
                let (base_re, base_im) = split_complex_parts(base)?;
                let mut real = util::one();
                let mut imaginary = util::zero();
                for _ in 0..power {
                    let new_real = SymbolicExpr::Add(vec![
                        SymbolicExpr::Mul(vec![real.clone(), base_re.clone()]),
                        SymbolicExpr::Mul(vec![
                            SymbolicExpr::Exact(ExactRational::new(-1, 1).ok()?),
                            imaginary.clone(),
                            base_im.clone(),
                        ]),
                    ]);
                    let new_imaginary = SymbolicExpr::Add(vec![
                        SymbolicExpr::Mul(vec![real.clone(), base_im.clone()]),
                        SymbolicExpr::Mul(vec![imaginary.clone(), base_re.clone()]),
                    ]);
                    real = normalize_budgeted_cancel_ref(
                        &new_real,
                        &SymbolicBudget::default(),
                        &crate::error::NoCancel,
                    )
                    .ok()?;
                    imaginary = normalize_budgeted_cancel_ref(
                        &new_imaginary,
                        &SymbolicBudget::default(),
                        &crate::error::NoCancel,
                    )
                    .ok()?;
                }
                return Some((real, imaginary));
            }
            if !contains_imaginary(expr) {
                return Some((expr.clone(), util::zero()));
            }
            let SymbolicExpr::Exact(value) = exponent.as_ref() else {
                return None;
            };
            if value.as_integer().is_some_and(|power| power < 0) {
                // 1/(a + i b) = (a - i b)/(a^2 + b^2)
                let positive = SymbolicExpr::Pow {
                    base: base.clone(),
                    exponent: Box::new(SymbolicExpr::Exact(
                        value.neg(&SymbolicBudget::default()).ok()?,
                    )),
                };
                let (a, b) = split_complex_parts(&positive)?;
                let part = |source| {
                    util::formula(
                        source,
                        &[("a", &a), ("b", &b)],
                        &SymbolicBudget::default(),
                        &crate::error::NoCancel,
                    )
                    .ok()
                };
                return Some((part("$a/($a^2 + $b^2)")?, part("-$b/($a^2 + $b^2)")?));
            }
            None
        }
        SymbolicExpr::Call { function, args } => {
            if args.iter().any(contains_imaginary) {
                let (SymbolicFunction::Builtin(builtin), [arg]) = (function, args.as_slice())
                else {
                    return None;
                };
                split_complex_call(*builtin, arg)
            } else {
                Some((expr.clone(), util::zero()))
            }
        }
        SymbolicExpr::Quantity { .. } => {
            if contains_imaginary(expr) {
                None
            } else {
                Some((expr.clone(), util::zero()))
            }
        }
    }
}

/// Real and imaginary part of a function of a complex argument.
fn split_complex_call(
    builtin: BuiltinFunction,
    arg: &SymbolicExpr,
) -> Option<(SymbolicExpr, SymbolicExpr)> {
    let (a, b) = split_complex_parts(arg)?;
    let (real, imaginary) = match builtin {
        BuiltinFunction::Exp => ("exp($a)*cos($b)", "exp($a)*sin($b)"),
        BuiltinFunction::Sin => ("sin($a)*cosh($b)", "cos($a)*sinh($b)"),
        BuiltinFunction::Cos => ("cos($a)*cosh($b)", "-sin($a)*sinh($b)"),
        BuiltinFunction::Sinh => ("sinh($a)*cos($b)", "cosh($a)*sin($b)"),
        BuiltinFunction::Cosh => ("cosh($a)*cos($b)", "sinh($a)*sin($b)"),
        BuiltinFunction::Ln => ("ln(sqrt($a^2 + $b^2))", "atan2($b, $a)"),
        BuiltinFunction::Sqrt => {
            // The sign of the imaginary part follows the argument's.
            let below = crate::sampling::constant_real(&b)? < 0.0;
            (
                "sqrt((sqrt($a^2 + $b^2) + $a)/2)",
                if below {
                    "-sqrt((sqrt($a^2 + $b^2) - $a)/2)"
                } else {
                    "sqrt((sqrt($a^2 + $b^2) - $a)/2)"
                },
            )
        }
        _ => return None,
    };
    let part = |source| {
        util::formula(
            source,
            &[("a", &a), ("b", &b)],
            &SymbolicBudget::default(),
            &crate::error::NoCancel,
        )
        .ok()
    };
    Some((part(real)?, part(imaginary)?))
}

fn contains_imaginary(expr: &SymbolicExpr) -> bool {
    let mut stack = vec![expr];
    while let Some(current) = stack.pop() {
        match current {
            SymbolicExpr::Constant(Constant::ImaginaryUnit) => return true,
            SymbolicExpr::Add(children) | SymbolicExpr::Mul(children) => {
                stack.extend(children.iter());
            }
            SymbolicExpr::Pow { base, exponent } => {
                stack.push(base);
                stack.push(exponent);
            }
            SymbolicExpr::Call { args, .. } => stack.extend(args.iter()),
            SymbolicExpr::Quantity { magnitude, .. } => stack.push(magnitude),
            _ => {}
        }
    }
    false
}

fn polar_rewrite(
    expr: &SymbolicExpr,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
) -> Result<SymbolicExpr, SymbolicError> {
    if !contains_imaginary(expr) {
        if let SymbolicExpr::Exact(value) = expr
            && value.is_negative()
        {
            let positive = value.neg(budget)?;
            let pi = SymbolicExpr::Constant(Constant::Pi);
            let i = SymbolicExpr::Constant(Constant::ImaginaryUnit);
            let exponent = util::mul(vec![i, pi], budget, cancel)?;
            let exp = util::builtin(BuiltinFunction::Exp, vec![exponent], budget, cancel)?;
            return util::mul(vec![SymbolicExpr::Exact(positive), exp], budget, cancel);
        }
        return normalize_budgeted_cancel_ref(expr, budget, cancel);
    }
    let Some((real, imaginary)) = split_complex_parts(expr) else {
        return Err(SymbolicError::Unsupported {
            operation: "rewrite",
            reason: "polar rewrite requires an expression linear in the imaginary unit".into(),
        });
    };
    let real2 = util::pow(real.clone(), util::integer(2, budget)?, budget, cancel)?;
    let imag2 = util::pow(imaginary.clone(), util::integer(2, budget)?, budget, cancel)?;
    let radius_squared = util::add(vec![real2, imag2], budget, cancel)?;
    let radius = util::sqrt(radius_squared, budget, cancel)?;
    let angle = util::builtin(
        BuiltinFunction::Atan2,
        vec![imaginary, real],
        budget,
        cancel,
    )?;
    let angle = util::tidy(&angle, budget, cancel)?;
    let exponent = util::mul(
        vec![SymbolicExpr::Constant(Constant::ImaginaryUnit), angle],
        budget,
        cancel,
    )?;
    let exp = util::builtin(BuiltinFunction::Exp, vec![exponent], budget, cancel)?;
    util::mul(vec![radius, exp], budget, cancel)
}

/// Apply a rewrite target to an expression.
pub(crate) fn rewrite_expression(
    expr: &SymbolicExpr,
    target: RewriteTarget,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
) -> Result<SymbolicExpr, SymbolicError> {
    let canonical = normalize_budgeted_cancel_ref(expr, budget, cancel)?;
    if target == RewriteTarget::Polar {
        return polar_rewrite(&canonical, budget, cancel);
    }
    if target == RewriteTarget::Rectangular
        && contains_imaginary(&canonical)
        && !matches!(&canonical, SymbolicExpr::Call { function, .. }
            if *function == SymbolicFunction::Builtin(BuiltinFunction::Exp))
        && let Some((real, imaginary)) = split_complex_parts(&canonical)
    {
        let real = util::tidy(&real, budget, cancel)?;
        let imaginary = util::tidy(&imaginary, budget, cancel)?;
        return util::formula(
            "$a + i*$b",
            &[("a", &real), ("b", &imaginary)],
            budget,
            cancel,
        );
    }
    let mut ctx = RewriteCtx {
        target,
        budget,
        cancel,
        steps: 0,
    };
    ctx.rewrite(&canonical, 1)
}

// ---------------------------------------------------------------------------
// continued fractions
// ---------------------------------------------------------------------------

/// Expand a rational number or univariate rational function as a nested
/// continued fraction.
pub(crate) fn continued_fraction_expression(
    expr: &SymbolicExpr,
    variable: Option<&Symbol>,
    terms: Option<u32>,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
) -> Result<SymbolicExpr, SymbolicError> {
    let canonical = normalize_budgeted_cancel_ref(expr, budget, cancel)?;
    let max_terms = terms.unwrap_or(64);
    if max_terms == 0 {
        return Err(SymbolicError::InvalidInput {
            message: "continued fraction term count must be at least 1".into(),
        });
    }
    if let SymbolicExpr::Exact(value) = canonical {
        return continued_fraction_rational(value, max_terms, budget, cancel);
    }
    if let Some(value) = crate::sampling::constant_real(&canonical) {
        return continued_fraction_constant(value, terms, budget);
    }
    let chosen;
    let variable = match variable {
        Some(variable) => variable,
        None => {
            let symbols = canonical.symbols();
            if symbols.len() != 1 {
                return Err(SymbolicError::Unsupported {
                    operation: "confrac",
                    reason: "continued fraction requires one variable or builtin rational number"
                        .into(),
                });
            }
            chosen = symbols
                .into_iter()
                .next()
                .ok_or_else(|| SymbolicError::Unsupported {
                    operation: "confrac",
                    reason: "no variable available for continued fraction".into(),
                })?;
            &chosen
        }
    };
    let Some(rf) = crate::poly::RationalFunction::from_expr(&canonical, budget, cancel)? else {
        let Some(terms) = terms else {
            return Err(SymbolicError::Unsupported {
                operation: "confrac",
                reason: "the continued fraction of this function is infinite; give a term count"
                    .into(),
            });
        };
        let mut parts =
            crate::series::continued_fraction_terms(&canonical, variable, terms, budget, cancel)?;
        let mut tail: Option<SymbolicExpr> = None;
        let x = SymbolicExpr::Symbol(variable.clone());
        while let Some((coefficient, power)) = parts.pop() {
            let power = util::integer(i128::from(power), budget)?;
            let bindings = [("c", &coefficient), ("x", &x), ("k", &power)];
            let numerator = if power.is_zero() {
                coefficient
            } else {
                util::formula("$c*$x^$k", &bindings, budget, cancel)?
            };
            tail = Some(match tail {
                None => numerator,
                Some(inner) if parts.is_empty() => {
                    util::add(vec![numerator, inner], budget, cancel)?
                }
                Some(inner) => {
                    let denominator = util::add(vec![util::one(), inner], budget, cancel)?;
                    util::div(numerator, denominator, budget, cancel)?
                }
            });
        }
        return Ok(tail.unwrap_or_else(util::zero));
    };
    let mut variables = rf.numerator.variables();
    variables.extend(rf.denominator.variables());
    if variables.iter().any(|symbol| symbol != variable) {
        return Err(SymbolicError::Unsupported {
            operation: "confrac",
            reason: "continued fraction requires a univariate rational function".into(),
        });
    }
    let reduced = crate::poly::RationalFunction::new(
        rf.numerator.clone(),
        rf.denominator.clone(),
        budget,
        cancel,
    )?;
    let mut numerator = reduced.numerator;
    let mut denominator = reduced.denominator;
    let mut quotients: Vec<SymbolicExpr> = Vec::new();
    let mut steps = 0u32;
    loop {
        checkpoint(cancel)?;
        steps = steps.saturating_add(1);
        if steps > max_terms {
            return Err(SymbolicError::Unsupported {
                operation: "confrac",
                reason: "continued fraction did not terminate within the requested term count"
                    .into(),
            });
        }
        if denominator.is_zero() {
            return Err(SymbolicError::Domain(
                crate::error::DomainError::DivisionByZero,
            ));
        }
        let (quotient, remainder) = numerator.div_rem(&denominator, budget, cancel)?;
        quotients.push(quotient.to_expr(budget, cancel)?);
        if remainder.is_zero() {
            break;
        }
        numerator = denominator;
        denominator = remainder;
    }
    let mut tail = quotients
        .pop()
        .unwrap_or_else(|| SymbolicExpr::Exact(ExactRational::zero()));
    while let Some(quotient) = quotients.pop() {
        let inverse = util::pow(tail, util::integer(-1, budget)?, budget, cancel)?;
        tail = util::add(vec![quotient, inverse], budget, cancel)?;
    }
    Ok(tail)
}

/// Leading terms of the continued fraction of an irrational constant, as far
/// as double precision determines them.
fn continued_fraction_constant(
    value: f64,
    terms: Option<u32>,
    budget: &SymbolicBudget,
) -> Result<SymbolicExpr, SymbolicError> {
    const DEFAULT_TERMS: usize = 6;
    let wanted = terms.map_or(DEFAULT_TERMS, |terms| terms as usize);
    let error = value.abs().max(1.0) * 8.0 * f64::EPSILON;
    let (mut low, mut high) = (value - error, value + error);
    let mut quotients = Vec::new();
    while quotients.len() < wanted {
        let quotient = low.floor();
        if quotient != high.floor() || quotient.abs() > 1.0e9 || low == quotient {
            return Err(SymbolicError::Unsupported {
                operation: "confrac",
                reason: format!(
                    "only {} terms of this constant can be determined reliably",
                    quotients.len()
                ),
            });
        }
        quotients.push(quotient as i128);
        (low, high) = (1.0 / (high - quotient), 1.0 / (low - quotient));
    }
    nested_fraction(quotients, budget)
}

fn continued_fraction_rational(
    value: ExactRational,
    max_terms: u32,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
) -> Result<SymbolicExpr, SymbolicError> {
    let mut numerator = value.numerator_i128();
    let denominator = value.denominator_i128();
    let mut quotients = Vec::new();
    let mut remaining = denominator;
    let mut steps = 0u32;
    loop {
        checkpoint(cancel)?;
        steps = steps.saturating_add(1);
        if steps > max_terms {
            return Err(SymbolicError::Unsupported {
                operation: "confrac",
                reason: "continued fraction did not terminate within the requested term count"
                    .into(),
            });
        }
        let quotient = numerator.div_euclid(remaining);
        let remainder = numerator.rem_euclid(remaining);
        quotients.push(quotient);
        if remainder == 0 {
            break;
        }
        numerator = remaining;
        remaining = remainder;
    }
    nested_fraction(quotients, budget)
}

fn nested_fraction(
    quotients: Vec<i128>,
    budget: &SymbolicBudget,
) -> Result<SymbolicExpr, SymbolicError> {
    // Build an unnormalized nested tree so exact rational arithmetic does not
    // collapse the continued fraction back to the original fraction.
    let mut quotients = quotients;
    // A final quotient of 1 belongs to the one before it: 292 + 1/1 = 293.
    if let [.., previous, 1] = quotients.as_mut_slice() {
        *previous += 1;
        quotients.pop();
    }
    let mut iterator = quotients.into_iter().rev();
    let Some(last) = iterator.next() else {
        return Ok(SymbolicExpr::Exact(ExactRational::zero()));
    };
    let mut tail = SymbolicExpr::Exact(ExactRational::integer_with_budget(last, budget)?);
    for quotient in iterator {
        let q = SymbolicExpr::Exact(ExactRational::integer_with_budget(quotient, budget)?);
        tail = SymbolicExpr::Add(vec![
            q,
            SymbolicExpr::Pow {
                base: Box::new(tail),
                exponent: Box::new(SymbolicExpr::Exact(ExactRational::new_with_budget(
                    -1, 1, budget,
                )?)),
            },
        ]);
    }
    Ok(tail)
}

// ---------------------------------------------------------------------------
// transforms
// ---------------------------------------------------------------------------

fn laplace_transform(
    expr: &SymbolicExpr,
    t: &Symbol,
    s: &Symbol,
    signs: &AssumptionSet,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
    depth: usize,
) -> Result<SymbolicExpr, SymbolicError> {
    if depth > budget.max_depth.min(32) {
        return Err(SymbolicError::Unsupported {
            operation: "laplace",
            reason: "laplace recursion depth exceeded".into(),
        });
    }
    let expr = normalize_budgeted_cancel_ref(expr, budget, cancel)?;
    if expr.is_zero() {
        return Ok(util::zero());
    }
    if util::is_free_of(&expr, t) {
        let s_expr = SymbolicExpr::Symbol(s.clone());
        return util::div(expr, s_expr, budget, cancel);
    }
    if generalized::calls(
        &expr,
        t,
        &[BuiltinFunction::Heaviside, BuiltinFunction::Dirac],
    ) && !matches!(expr, SymbolicExpr::Add(_))
    {
        let rules = generalized::Rules {
            operation: "laplace",
            signs,
            budget,
            cancel,
            depth,
        };
        return rules.laplace(&expr, t, s);
    }
    if let SymbolicExpr::Add(terms) = &expr {
        let mut transforms = Vec::with_capacity(terms.len());
        for term in terms {
            transforms.push(laplace_transform(
                term,
                t,
                s,
                signs,
                budget,
                cancel,
                depth + 1,
            )?);
        }
        return util::add(transforms, budget, cancel);
    }
    // t^n and half-integer powers.
    if let SymbolicExpr::Symbol(symbol) = &expr
        && symbol == t
    {
        let s_expr = SymbolicExpr::Symbol(s.clone());
        let s2 = util::pow(s_expr, util::integer(2, budget)?, budget, cancel)?;
        return util::div(util::one(), s2, budget, cancel);
    }
    if let Some(power) = power_of(&expr, t) {
        return laplace_power(power, s, budget, cancel);
    }
    // Polynomial in t with symbolic coefficients.
    if let Some(coefficients) =
        util::polynomial_coeffs(&expr, t, budget.max_solve_degree.min(16), budget, cancel)?
        && polynomial_has_positive_degree(&coefficients)
    {
        let mut parts = Vec::new();
        for (degree, coefficient) in coefficients {
            let power_transform = laplace_power(
                ExactRational::integer_with_budget(i128::from(degree), budget)?,
                s,
                budget,
                cancel,
            )?;
            parts.push(util::mul(
                vec![coefficient, power_transform],
                budget,
                cancel,
            )?);
        }
        return util::add(parts, budget, cancel);
    }
    if let SymbolicExpr::Call { function, args } = &expr {
        let SymbolicFunction::Builtin(builtin) = function else {
            return Err(SymbolicError::Unsupported {
                operation: "laplace",
                reason: "laplace of a named function is not supported".into(),
            });
        };
        if args.len() != 1 {
            return Err(SymbolicError::Unsupported {
                operation: "laplace",
                reason: "laplace requires univariate table functions".into(),
            });
        }
        let argument = &args[0];
        let Some((slope, offset)) = util::split_linear(argument, t, budget, cancel)? else {
            return Err(SymbolicError::Unsupported {
                operation: "laplace",
                reason: format!("laplace of {builtin} with a non-linear argument"),
            });
        };
        if slope.is_zero() {
            let value = util::builtin(*builtin, vec![offset], budget, cancel)?;
            let s_expr = SymbolicExpr::Symbol(s.clone());
            return util::div(value, s_expr, budget, cancel);
        }
        let s_expr = SymbolicExpr::Symbol(s.clone());
        match builtin {
            BuiltinFunction::Exp => {
                let denominator = util::sub(s_expr, slope, budget, cancel)?;
                let exponential =
                    util::builtin(BuiltinFunction::Exp, vec![offset], budget, cancel)?;
                return util::div(exponential, denominator, budget, cancel);
            }
            BuiltinFunction::Sin | BuiltinFunction::Cos => {
                let s2 = util::pow(s_expr.clone(), util::integer(2, budget)?, budget, cancel)?;
                let a2 = util::pow(slope.clone(), util::integer(2, budget)?, budget, cancel)?;
                let denominator = util::add(vec![s2.clone(), a2.clone()], budget, cancel)?;
                let sin_offset =
                    util::builtin(BuiltinFunction::Sin, vec![offset.clone()], budget, cancel)?;
                let cos_offset = util::builtin(BuiltinFunction::Cos, vec![offset], budget, cancel)?;
                let slope_cos_offset =
                    util::mul(vec![slope.clone(), cos_offset.clone()], budget, cancel)?;
                let slope_sin_offset =
                    util::mul(vec![slope.clone(), sin_offset.clone()], budget, cancel)?;
                let s_sin_offset = util::mul(vec![s_expr.clone(), sin_offset], budget, cancel)?;
                let s_cos_offset = util::mul(vec![s_expr, cos_offset], budget, cancel)?;
                let numerator = if *builtin == BuiltinFunction::Sin {
                    util::add(vec![slope_cos_offset, s_sin_offset], budget, cancel)?
                } else {
                    util::sub(s_cos_offset, slope_sin_offset, budget, cancel)?
                };
                let _ = a2;
                return util::div(numerator, denominator, budget, cancel);
            }
            BuiltinFunction::Sinh | BuiltinFunction::Cosh => {
                let s2 = util::pow(s_expr.clone(), util::integer(2, budget)?, budget, cancel)?;
                let a2 = util::pow(slope.clone(), util::integer(2, budget)?, budget, cancel)?;
                let denominator = util::sub(s2.clone(), a2.clone(), budget, cancel)?;
                let sinh_offset =
                    util::builtin(BuiltinFunction::Sinh, vec![offset.clone()], budget, cancel)?;
                let cosh_offset =
                    util::builtin(BuiltinFunction::Cosh, vec![offset], budget, cancel)?;
                let s_sinh = util::mul(vec![s_expr.clone(), sinh_offset.clone()], budget, cancel)?;
                let s_cosh = util::mul(vec![s_expr, cosh_offset.clone()], budget, cancel)?;
                let a_sinh = util::mul(vec![slope.clone(), sinh_offset], budget, cancel)?;
                let a_cosh = util::mul(vec![slope, cosh_offset], budget, cancel)?;
                let numerator = if *builtin == BuiltinFunction::Sinh {
                    util::add(vec![a_cosh, s_sinh], budget, cancel)?
                } else {
                    util::add(vec![s_cosh, a_sinh], budget, cancel)?
                };
                return util::div(numerator, denominator, budget, cancel);
            }
            BuiltinFunction::Sqrt if offset.is_zero() && slope.is_one() => {
                return laplace_power(ExactRational::new(1, 2)?, s, budget, cancel);
            }
            _ => {
                return Err(SymbolicError::Unsupported {
                    operation: "laplace",
                    reason: format!("laplace table has no entry for {builtin}"),
                });
            }
        }
    }
    if let SymbolicExpr::Mul(factors) = &expr {
        let mut constant_factors = Vec::new();
        let mut variable_factors = Vec::new();
        for factor in factors {
            if util::is_free_of(factor, t) {
                constant_factors.push(factor.clone());
            } else {
                variable_factors.push(factor.clone());
            }
        }
        if variable_factors.is_empty() {
            let product = util::mul(factors.clone(), budget, cancel)?;
            let s_expr = SymbolicExpr::Symbol(s.clone());
            return util::div(product, s_expr, budget, cancel);
        }
        if !constant_factors.is_empty() {
            let constant = util::mul(constant_factors, budget, cancel)?;
            let rest = util::mul(variable_factors, budget, cancel)?;
            let transformed = laplace_transform(&rest, t, s, signs, budget, cancel, depth + 1)?;
            return util::mul(vec![constant, transformed], budget, cancel);
        }
        // Exponential shift: exp(a*t + b) * g(t) => exp(b) * G(s - a).
        if let Some((exp_arg, remaining)) =
            extract_exponential_factor(&variable_factors, t, budget, cancel)?
        {
            let (slope, offset) =
                util::split_linear(&exp_arg, t, budget, cancel)?.ok_or_else(|| {
                    SymbolicError::Unsupported {
                        operation: "laplace",
                        reason: "exponential shift requires a linear exponent".into(),
                    }
                })?;
            if slope.is_zero() {
                let exp_offset = util::builtin(BuiltinFunction::Exp, vec![offset], budget, cancel)?;
                let rest = util::mul(remaining, budget, cancel)?;
                let transformed = laplace_transform(&rest, t, s, signs, budget, cancel, depth + 1)?;
                return util::mul(vec![exp_offset, transformed], budget, cancel);
            }
            let rest = util::mul(remaining, budget, cancel)?;
            let transformed = laplace_transform(&rest, t, s, signs, budget, cancel, depth + 1)?;
            let shifted_target = util::sub(SymbolicExpr::Symbol(s.clone()), slope, budget, cancel)?;
            let shifted = util::substitute_var(&transformed, s, &shifted_target, budget, cancel)?;
            let exp_offset = util::builtin(BuiltinFunction::Exp, vec![offset], budget, cancel)?;
            return util::mul(vec![exp_offset, shifted], budget, cancel);
        }
        // Derivative property: polynomial p(t) * g(t) => p(-d/ds) G(s).
        if let Some((polynomial_factor_index, _)) =
            variable_factors
                .iter()
                .enumerate()
                .find_map(|(index, factor)| {
                    util::polynomial_coeffs(factor, t, 8, budget, cancel)
                        .ok()
                        .flatten()
                        .filter(polynomial_has_positive_degree)
                        .map(|_| (index, ()))
                })
        {
            let polynomial_factor = variable_factors.remove(polynomial_factor_index);
            let remaining = util::mul(variable_factors, budget, cancel)?;
            let transformed =
                laplace_transform(&remaining, t, s, signs, budget, cancel, depth + 1)?;
            let coefficients = util::polynomial_coeffs(&polynomial_factor, t, 8, budget, cancel)?
                .ok_or(SymbolicError::Unsupported {
                operation: "laplace",
                reason: "derivative-property factor is not polynomial".into(),
            })?;
            let mut terms = Vec::new();
            for (degree, coefficient) in coefficients {
                let mut derivative = transformed.clone();
                for _ in 0..degree {
                    derivative = crate::calculus::differentiate_expression(
                        &derivative,
                        s,
                        1,
                        budget,
                        cancel,
                    )?
                    .expr;
                }
                if degree % 2 == 1 {
                    derivative = util::neg(derivative, budget, cancel)?;
                }
                terms.push(util::mul(vec![coefficient, derivative], budget, cancel)?);
            }
            return util::add(terms, budget, cancel);
        }
    }
    if let Some(sum) = crate::calculus::linearize_trigonometric(&expr, t, budget, cancel)?
        .filter(|sum| *sum != expr)
    {
        return laplace_transform(&sum, t, s, signs, budget, cancel, depth + 1);
    }
    // Powers of hyperbolic functions and products of sums, term by term.
    let exponential = if matches!(&expr, SymbolicExpr::Pow { .. } | SymbolicExpr::Mul(_)) {
        rewrite_expression(&expr, RewriteTarget::Exp, budget, cancel)?
    } else {
        expr.clone()
    };
    let expanded = crate::keywords::expand_expression(&exponential, budget, cancel)?;
    let expanded = util::tidy(&expanded, budget, cancel)?;
    if matches!(expanded, SymbolicExpr::Add(_)) && !contains_imaginary(&expanded) {
        return laplace_transform(&expanded, t, s, signs, budget, cancel, depth + 8);
    }
    Err(SymbolicError::Unsupported {
        operation: "laplace",
        reason: "expression is outside the supported Laplace table and properties".into(),
    })
}

fn laplace_power(
    power: ExactRational,
    s: &Symbol,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
) -> Result<SymbolicExpr, SymbolicError> {
    let s_expr = SymbolicExpr::Symbol(s.clone());
    if power.is_integer() && !power.is_negative() {
        let Some(integer) = power.as_integer() else {
            return Err(SymbolicError::Overflow {
                what: "laplace exponent",
            });
        };
        let mut factorial = ExactRational::one();
        for value in 1..=integer {
            factorial =
                factorial.mul(ExactRational::integer_with_budget(value, budget)?, budget)?;
        }
        let exponent = util::integer(-(integer + 1), budget)?;
        let s_power = util::pow(s_expr, exponent, budget, cancel)?;
        return util::mul(
            vec![SymbolicExpr::Exact(factorial), s_power],
            budget,
            cancel,
        );
    }
    if power.denominator_i128() == 2 && power.numerator_i128() >= -1 {
        // Gamma(p + 1) = sqrt(pi) * (1/2)(3/2)...p
        let mut gamma = ExactRational::one();
        for odd in (1..=power.numerator_i128()).step_by(2) {
            gamma = gamma.mul(ExactRational::new_with_budget(odd, 2, budget)?, budget)?;
        }
        let sqrt_pi = util::sqrt(SymbolicExpr::Constant(Constant::Pi), budget, cancel)?;
        let numerator = util::integer(gamma.numerator_i128(), budget)?;
        let numerator = util::mul(vec![numerator, sqrt_pi], budget, cancel)?;
        let exponent = power.add(ExactRational::one(), budget)?;
        let root = if power.is_negative() {
            util::sqrt(s_expr, budget, cancel)?
        } else {
            util::pow(s_expr, SymbolicExpr::Exact(exponent), budget, cancel)?
        };
        let denominator = util::integer(gamma.denominator_i128(), budget)?;
        let denominator = util::mul(vec![denominator, root], budget, cancel)?;
        return util::div(numerator, denominator, budget, cancel);
    }
    Err(SymbolicError::Unsupported {
        operation: "laplace",
        reason: "powers must be integers or half-integers above -1".into(),
    })
}

/// Exponent `p` when `expr` is `t^p`, also written with `sqrt(t)`.
fn power_of(expr: &SymbolicExpr, variable: &Symbol) -> Option<ExactRational> {
    match expr {
        SymbolicExpr::Symbol(symbol) if symbol == variable => Some(ExactRational::one()),
        SymbolicExpr::Call {
            function: SymbolicFunction::Builtin(BuiltinFunction::Sqrt),
            args,
        } => power_of(args.first()?, variable)?
            .mul(ExactRational::new(1, 2).ok()?, &SymbolicBudget::default())
            .ok(),
        SymbolicExpr::Pow { base, exponent } => match exponent.as_ref() {
            SymbolicExpr::Exact(power) => power_of(base, variable)?
                .mul(*power, &SymbolicBudget::default())
                .ok(),
            _ => None,
        },
        SymbolicExpr::Mul(factors) => {
            factors
                .iter()
                .try_fold(ExactRational::zero(), |sum, factor| {
                    sum.add(power_of(factor, variable)?, &SymbolicBudget::default())
                        .ok()
                })
        }
        _ => None,
    }
}

fn extract_exponential_factor(
    factors: &[SymbolicExpr],
    variable: &Symbol,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
) -> Result<Option<(SymbolicExpr, Vec<SymbolicExpr>)>, SymbolicError> {
    for (index, factor) in factors.iter().enumerate() {
        if let SymbolicExpr::Call {
            function: SymbolicFunction::Builtin(BuiltinFunction::Exp),
            args,
        } = factor
            && args.len() == 1
            && args[0].contains_symbol(variable)
            && let Some((slope, _)) = util::split_linear(&args[0], variable, budget, cancel)?
            && !slope.is_zero()
        {
            let mut remaining = factors.to_vec();
            remaining.remove(index);
            return Ok(Some((args[0].clone(), remaining)));
        }
    }
    Ok(None)
}

fn inverse_laplace_transform(
    expr: &SymbolicExpr,
    s: &Symbol,
    t: &Symbol,
    signs: &AssumptionSet,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
    depth: usize,
) -> Result<SymbolicExpr, SymbolicError> {
    if depth > budget.max_depth.min(32) {
        return Err(SymbolicError::Unsupported {
            operation: "invlaplace",
            reason: "inverse laplace recursion depth exceeded".into(),
        });
    }
    let expr = normalize_budgeted_cancel_ref(expr, budget, cancel)?;
    if expr.is_zero() {
        return Ok(util::zero());
    }
    if let SymbolicExpr::Add(terms) = &expr {
        let mut results = Vec::with_capacity(terms.len());
        for term in terms {
            results.push(inverse_laplace_transform(
                term,
                s,
                t,
                signs,
                budget,
                cancel,
                depth + 1,
            )?);
        }
        return util::add(results, budget, cancel);
    }
    if let SymbolicExpr::Mul(factors) = &expr {
        let mut constants = Vec::new();
        let mut rest = Vec::new();
        for factor in factors {
            if util::is_free_of(factor, s) {
                constants.push(factor.clone());
            } else {
                rest.push(factor.clone());
            }
        }
        if !constants.is_empty() && !rest.is_empty() {
            let coefficient = util::mul(constants, budget, cancel)?;
            let remaining = util::mul(rest, budget, cancel)?;
            let transformed =
                inverse_laplace_transform(&remaining, s, t, signs, budget, cancel, depth + 1)?;
            return util::mul(vec![coefficient, transformed], budget, cancel);
        }
    }
    let rules = generalized::Rules {
        operation: "invlaplace",
        signs,
        budget,
        cancel,
        depth,
    };
    if let Some(result) = rules.inverse_laplace(&expr, s, t)? {
        return Ok(result);
    }
    if let Some(power) = power_of(&expr, s)
        && power.denominator_i128() == 2
        && power.is_negative()
    {
        // s^(-p) -> t^(p-1)/Gamma(p)
        let shifted = power.neg(budget)?.sub(ExactRational::one(), budget)?;
        let forward = laplace_power(shifted, s, budget, cancel)?;
        let scale = util::mul(
            vec![forward, util::div(util::one(), expr, budget, cancel)?],
            budget,
            cancel,
        )?;
        let scale = util::tidy(&scale, budget, cancel)?;
        let power = util::pow(
            SymbolicExpr::Symbol(t.clone()),
            SymbolicExpr::Exact(shifted),
            budget,
            cancel,
        )?;
        let result = util::div(power, scale, budget, cancel)?;
        return util::tidy(&result, budget, cancel);
    }
    // Decompose as numerator/denominator in s when rational in s.
    let Some((numerator, denominator)) =
        crate::solve::split_rational_expression(&expr, s, budget, cancel)?
    else {
        // Table forms like 1/s may already be Pow(s,-1).
        return inverse_laplace_rational(&expr, &util::one(), s, t, budget, cancel);
    };
    if needs_pole_expansion(&numerator, &denominator, s, budget, cancel)? {
        return poles::inverse_laplace(&expr, (&numerator, &denominator), s, t, budget, cancel);
    }
    inverse_laplace_rational(&numerator, &denominator, s, t, budget, cancel)
}

/// Whether a proper rational function falls outside the direct table: above
/// degree two, already factored, or a damped quadratic with rational poles.
fn needs_pole_expansion(
    numerator: &SymbolicExpr,
    denominator: &SymbolicExpr,
    variable: &Symbol,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
) -> Result<bool, SymbolicError> {
    let coeffs = |expr| util::polynomial_coeffs(expr, variable, 16, budget, cancel);
    let (Some(numerator), Some(bottom)) = (coeffs(numerator)?, coeffs(denominator)?) else {
        return Ok(false);
    };
    let degree = |coeffs: &std::collections::BTreeMap<u32, SymbolicExpr>| {
        coeffs.keys().next_back().copied().unwrap_or(0)
    };
    if degree(&numerator) >= degree(&bottom) {
        return Ok(false);
    }
    if degree(&bottom) > 2 {
        return Ok(true);
    }
    if degree(&bottom) < 2 || !bottom.contains_key(&1) {
        return Ok(false);
    }
    let exact = |power| match bottom.get(&power) {
        None => Some(ExactRational::zero()),
        Some(SymbolicExpr::Exact(value)) => Some(*value),
        Some(_) => None,
    };
    let (Some(c), Some(b), Some(a)) = (exact(0), exact(1), exact(2)) else {
        // Symbolic poles are only known when the factors are.
        return Ok(!matches!(
            denominator,
            SymbolicExpr::Add(_) | SymbolicExpr::Pow { .. }
        ));
    };
    let four = ExactRational::new(4, 1)?;
    let discriminant = b
        .mul(b, budget)?
        .sub(four.mul(a, budget)?.mul(c, budget)?, budget)?;
    if !discriminant.is_positive() {
        return Ok(false);
    }
    let root = util::sqrt(SymbolicExpr::Exact(discriminant), budget, cancel)?;
    Ok(matches!(
        util::tidy(&root, budget, cancel)?,
        SymbolicExpr::Exact(_)
    ))
}

fn inverse_laplace_rational(
    numerator: &SymbolicExpr,
    denominator: &SymbolicExpr,
    s: &Symbol,
    t: &Symbol,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
) -> Result<SymbolicExpr, SymbolicError> {
    let den_coeffs = util::polynomial_coeffs(denominator, s, 8, budget, cancel)?.ok_or(
        SymbolicError::Unsupported {
            operation: "invlaplace",
            reason: "inverse Laplace denominator must be polynomial in the transform variable"
                .into(),
        },
    )?;
    let num_coeffs = util::polynomial_coeffs(numerator, s, 8, budget, cancel)?.ok_or(
        SymbolicError::Unsupported {
            operation: "invlaplace",
            reason: "inverse Laplace numerator must be polynomial in the transform variable".into(),
        },
    )?;
    let den_degree = den_coeffs.keys().next_back().copied().unwrap_or(0);
    let num_degree = num_coeffs.keys().next_back().copied().unwrap_or(0);
    if num_degree >= den_degree {
        return Err(SymbolicError::Unsupported {
            operation: "invlaplace",
            reason: "improper rational inverse Laplace transform is not supported".into(),
        });
    }
    let t_expr = SymbolicExpr::Symbol(t.clone());
    if den_degree == 1 {
        let b = den_coeffs.get(&0).cloned().unwrap_or_else(util::zero);
        let a = den_coeffs.get(&1).cloned().unwrap_or_else(util::zero);
        if a.is_zero() {
            return Err(SymbolicError::Domain(
                crate::error::DomainError::DivisionByZero,
            ));
        }
        let constant = num_coeffs.get(&0).cloned().unwrap_or_else(util::zero);
        let root = util::neg(util::div(b, a.clone(), budget, cancel)?, budget, cancel)?;
        let exp = if root.is_zero() {
            util::one()
        } else {
            util::builtin(
                BuiltinFunction::Exp,
                vec![util::mul(vec![root, t_expr], budget, cancel)?],
                budget,
                cancel,
            )?
        };
        let scale = util::div(constant, a, budget, cancel)?;
        return util::mul(vec![scale, exp], budget, cancel);
    }
    if den_degree == 2 {
        let c0 = den_coeffs.get(&0).cloned().unwrap_or_else(util::zero);
        let c1 = den_coeffs.get(&1).cloned().unwrap_or_else(util::zero);
        let c2 = den_coeffs.get(&2).cloned().unwrap_or_else(util::zero);
        if c2.is_zero() {
            return Err(SymbolicError::Unsupported {
                operation: "invlaplace",
                reason: "quadratic denominator has zero leading coefficient".into(),
            });
        }
        let n0 = num_coeffs.get(&0).cloned().unwrap_or_else(util::zero);
        let n1 = num_coeffs.get(&1).cloned().unwrap_or_else(util::zero);
        // Normalize denominator to monic: B = c1/c2, C = c0/c2.
        let big_b = util::div(c1, c2.clone(), budget, cancel)?;
        let big_c = util::div(c0, c2.clone(), budget, cancel)?;
        let n0_scaled = util::div(n0, c2.clone(), budget, cancel)?;
        let n1_scaled = util::div(n1, c2, budget, cancel)?;
        let half = util::rational(1, 2, budget)?;
        let half_b = util::mul(vec![big_b.clone(), half], budget, cancel)?;
        let half_b_squared = util::mul(vec![half_b.clone(), half_b.clone()], budget, cancel)?;
        let a2 = util::sub(big_c, half_b_squared, budget, cancel)?;
        let m = n1_scaled;
        let n = util::sub(
            n0_scaled,
            util::mul(vec![m.clone(), half_b.clone()], budget, cancel)?,
            budget,
            cancel,
        )?;
        let damping = util::neg(half_b, budget, cancel)?;
        let exp_damping = if damping.is_zero() {
            util::one()
        } else {
            util::builtin(
                BuiltinFunction::Exp,
                vec![util::mul(vec![damping, t_expr.clone()], budget, cancel)?],
                budget,
                cancel,
            )?
        };
        let a2_sign = match &a2 {
            SymbolicExpr::Exact(value) => Some(value.signum()),
            _ => None,
        };
        let (cos_part, sin_part) = match a2_sign {
            Some(-1) => {
                let positive = util::neg(a2.clone(), budget, cancel)?;
                let w = util::sqrt(positive, budget, cancel)?;
                let wt = util::mul(vec![w.clone(), t_expr], budget, cancel)?;
                (
                    util::builtin(BuiltinFunction::Cosh, vec![wt.clone()], budget, cancel)?,
                    util::div(
                        util::builtin(BuiltinFunction::Sinh, vec![wt], budget, cancel)?,
                        w,
                        budget,
                        cancel,
                    )?,
                )
            }
            Some(0) => (util::one(), t_expr),
            _ => {
                let w = if matches!(a2, SymbolicExpr::Exact(_)) {
                    util::sqrt(a2.clone(), budget, cancel)?
                } else {
                    util::even_root(&util::tidy(&a2, budget, cancel)?, budget, cancel)?
                };
                let wt = util::mul(vec![w.clone(), t_expr], budget, cancel)?;
                (
                    util::builtin(BuiltinFunction::Cos, vec![wt.clone()], budget, cancel)?,
                    util::div(
                        util::builtin(BuiltinFunction::Sin, vec![wt], budget, cancel)?,
                        w,
                        budget,
                        cancel,
                    )?,
                )
            }
        };
        let first = util::mul(vec![m, cos_part], budget, cancel)?;
        let second = util::mul(vec![n, sin_part], budget, cancel)?;
        let sum = util::add(vec![first, second], budget, cancel)?;
        return util::mul(vec![exp_damping, sum], budget, cancel);
    }
    Err(SymbolicError::Unsupported {
        operation: "invlaplace",
        reason: "inverse Laplace table supports denominators up to degree two".into(),
    })
}

// Fourier transforms ---------------------------------------------------------

fn positive_parameter(
    expr: &SymbolicExpr,
    _budget: &SymbolicBudget,
    _cancel: &dyn CancelFlag,
) -> Result<bool, SymbolicError> {
    match expr {
        SymbolicExpr::Exact(value) => Ok(value.is_positive()),
        SymbolicExpr::Constant(Constant::Pi | Constant::E) => Ok(true),
        SymbolicExpr::Mul(factors) => {
            let mut positive = true;
            for factor in factors {
                if matches!(factor, SymbolicExpr::Exact(value) if value.is_negative()) {
                    return Ok(false);
                }
                if !positive_parameter(factor, _budget, _cancel)? {
                    positive = false;
                }
            }
            Ok(positive)
        }
        SymbolicExpr::Add(_) => {
            let value = crate::numeric::evaluate_f64(expr);
            if let Ok(number) = value {
                return Ok(number > 0.0);
            }
            Ok(false)
        }
        _ => Ok(false),
    }
}

fn fourier_transform(
    expr: &SymbolicExpr,
    t: &Symbol,
    w: &Symbol,
    signs: &AssumptionSet,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
    depth: usize,
) -> Result<SymbolicExpr, SymbolicError> {
    if depth > budget.max_depth.min(32) {
        return Err(SymbolicError::Unsupported {
            operation: "fourier",
            reason: "fourier recursion depth exceeded".into(),
        });
    }
    let expr = normalize_budgeted_cancel_ref(expr, budget, cancel)?;
    if expr.is_zero() {
        return Ok(util::zero());
    }
    let rules = generalized::Rules {
        operation: "fourier",
        signs,
        budget,
        cancel,
        depth,
    };
    if let SymbolicExpr::Add(terms) = &expr {
        let mut parts = Vec::with_capacity(terms.len());
        for term in terms {
            parts.push(fourier_transform(
                term,
                t,
                w,
                signs,
                budget,
                cancel,
                depth + 1,
            )?);
        }
        return rules.collect_deltas(&util::add(parts, budget, cancel)?, w);
    }
    if let SymbolicExpr::Mul(factors) = &expr {
        let mut constants = Vec::new();
        let mut rest = Vec::new();
        for factor in factors {
            if util::is_free_of(factor, t) {
                constants.push(factor.clone());
            } else {
                rest.push(factor.clone());
            }
        }
        if !constants.is_empty() && !rest.is_empty() {
            let coefficient = util::mul(constants, budget, cancel)?;
            let remainder = util::mul(rest, budget, cancel)?;
            let transformed =
                fourier_transform(&remainder, t, w, signs, budget, cancel, depth + 1)?;
            return util::mul(vec![coefficient, transformed], budget, cancel);
        }
    }
    // Gaussian factor: exp(-a*t^2).
    if let Some(a) = extract_gaussian(&expr, t, budget, cancel)? {
        if rules.sign(&a)? <= 0 {
            return Err(SymbolicError::Unsupported {
                operation: "fourier",
                reason: "Gaussian Fourier transform requires a positive decay parameter".into(),
            });
        }
        let w_expr = SymbolicExpr::Symbol(w.clone());
        let w2 = util::pow(w_expr, util::integer(2, budget)?, budget, cancel)?;
        let denominator = util::mul(vec![util::integer(4, budget)?, a.clone()], budget, cancel)?;
        let exponent = util::neg(util::div(w2, denominator, budget, cancel)?, budget, cancel)?;
        let exp = util::builtin(BuiltinFunction::Exp, vec![exponent], budget, cancel)?;
        let pi_over_a = util::div(SymbolicExpr::Constant(Constant::Pi), a, budget, cancel)?;
        let scale = util::sqrt(pi_over_a, budget, cancel)?;
        return util::mul(vec![scale, exp], budget, cancel);
    }
    // Abs-exponential pair exp(-a*abs(t)) and Lorentzian 1/(t^2+a^2).
    if let SymbolicExpr::Call {
        function: SymbolicFunction::Builtin(BuiltinFunction::Exp),
        args,
    } = &expr
        && args.len() == 1
        && let Some((a, sign)) = abs_exponential_parameter(&args[0], t, budget, cancel)?
        && sign == -1
    {
        if rules.sign(&a)? <= 0 {
            return Err(SymbolicError::Unsupported {
                operation: "fourier",
                reason: "exponential Fourier transform requires a positive decay parameter".into(),
            });
        }
        let w_expr = SymbolicExpr::Symbol(w.clone());
        let w2 = util::pow(w_expr, util::integer(2, budget)?, budget, cancel)?;
        let a2 = util::pow(a.clone(), util::integer(2, budget)?, budget, cancel)?;
        let denominator = util::add(vec![a2, w2], budget, cancel)?;
        let numerator = util::mul(vec![util::integer(2, budget)?, a], budget, cancel)?;
        return util::div(numerator, denominator, budget, cancel);
    }
    if let Some(result) = lorentzian_fourier(&expr, t, w, budget, cancel)? {
        return Ok(result);
    }
    if let Some(result) = rules.fourier(&expr, t, w)? {
        return Ok(result);
    }
    Err(SymbolicError::Unsupported {
        operation: "fourier",
        reason: "expression is outside the supported Fourier table and linearity".into(),
    })
}

fn extract_gaussian(
    expr: &SymbolicExpr,
    t: &Symbol,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
) -> Result<Option<SymbolicExpr>, SymbolicError> {
    let SymbolicExpr::Call {
        function: SymbolicFunction::Builtin(BuiltinFunction::Exp),
        args,
    } = expr
    else {
        return Ok(None);
    };
    if args.len() != 1 {
        return Ok(None);
    }
    let argument = &args[0];
    let coeffs = util::polynomial_coeffs(argument, t, 2, budget, cancel)?;
    let Some(coeffs) = coeffs else {
        return Ok(None);
    };
    if coeffs.contains_key(&1) || !coeffs.contains_key(&2) {
        return Ok(None);
    }
    if coeffs.contains_key(&0) {
        return Ok(None);
    }
    let coefficient2 = coeffs.get(&2).cloned().unwrap_or_else(util::zero);
    let magnitude = util::neg(coefficient2, budget, cancel)?;
    Ok(Some(magnitude))
}

fn abs_exponential_parameter(
    argument: &SymbolicExpr,
    t: &Symbol,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
) -> Result<Option<(SymbolicExpr, i8)>, SymbolicError> {
    let SymbolicExpr::Mul(factors) = argument else {
        return Ok(None);
    };
    let mut sign = 1i8;
    let mut value: Option<SymbolicExpr> = None;
    let mut found_abs = false;
    for factor in factors {
        if let SymbolicExpr::Exact(exact) = factor {
            if *exact == ExactRational::one() {
                continue;
            }
            if exact.is_negative() {
                sign = -sign;
            }
            let magnitude = ExactRational::new_with_budget(
                exact.numerator_i128().abs(),
                exact.denominator_i128(),
                budget,
            )?;
            let magnitude_expr = SymbolicExpr::Exact(magnitude);
            value = Some(match value {
                Some(existing) => util::mul(vec![existing, magnitude_expr], budget, cancel)?,
                None => magnitude_expr,
            });
            continue;
        }
        if let SymbolicExpr::Call {
            function: SymbolicFunction::Builtin(BuiltinFunction::Abs),
            args,
        } = factor
            && args.len() == 1
            && args[0] == SymbolicExpr::Symbol(t.clone())
        {
            found_abs = true;
            continue;
        }
        if factor == &SymbolicExpr::Symbol(t.clone()) {
            continue;
        }
        if let SymbolicExpr::Symbol(symbol) = factor {
            let _ = symbol;
            value = Some(match value {
                Some(existing) => util::mul(vec![existing, factor.clone()], budget, cancel)?,
                None => factor.clone(),
            });
            continue;
        }
        return Ok(None);
    }
    if found_abs {
        let Some(value) = value else {
            return Ok(Some((util::one(), sign)));
        };
        Ok(Some((value, sign)))
    } else {
        Ok(None)
    }
}

fn cancel_inverse_factors(
    expr: &SymbolicExpr,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
) -> Result<SymbolicExpr, SymbolicError> {
    let SymbolicExpr::Mul(factors) = expr else {
        return Ok(expr.clone());
    };
    let mut remaining = factors.clone();
    let mut index = 0usize;
    while index < remaining.len() {
        let candidate_inverse = match &remaining[index] {
            SymbolicExpr::Pow { base, exponent } => {
                if matches!(exponent.as_ref(), SymbolicExpr::Exact(value) if *value == ExactRational::new(-1, 1)?)
                {
                    Some((**base).clone())
                } else {
                    None
                }
            }
            _ => None,
        };
        if let Some(base) = candidate_inverse
            && let Some(other_index) = remaining
                .iter()
                .enumerate()
                .position(|(other_index, factor)| other_index != index && *factor == base)
        {
            let (low, high) = if index < other_index {
                (index, other_index)
            } else {
                (other_index, index)
            };
            remaining.remove(high);
            remaining.remove(low);
            index = 0;
            continue;
        }
        index += 1;
    }
    util::mul(remaining, budget, cancel)
}

fn lorentzian_fourier(
    expr: &SymbolicExpr,
    t: &Symbol,
    w: &Symbol,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
) -> Result<Option<SymbolicExpr>, SymbolicError> {
    let Some(rf) = crate::poly::RationalFunction::from_expr(expr, budget, cancel)? else {
        return Ok(None);
    };
    if !rf.numerator.is_one() {
        return Ok(None);
    }
    let variables = rf.denominator.variables();
    if variables.iter().any(|symbol| symbol != t) {
        return Ok(None);
    }
    let Some((_, dense)) = rf.denominator.to_univariate(budget)? else {
        return Ok(None);
    };
    if dense.len() != 3 || !dense[1].is_zero() {
        return Ok(None);
    }
    if dense[2] != ExactRational::one() {
        return Ok(None);
    }
    let a2 = dense[0];
    if !a2.is_positive() {
        return Ok(None);
    }
    let a_expr = util::sqrt(SymbolicExpr::Exact(a2), budget, cancel)?;
    // Need an explicit parameter `a` for the formula; if a^2 is a perfect
    // square this gives a clean rational/radical expression.
    let w_expr = SymbolicExpr::Symbol(w.clone());
    let abs_w = util::builtin(BuiltinFunction::Abs, vec![w_expr], budget, cancel)?;
    let exponent = util::mul(vec![a_expr.clone(), abs_w], budget, cancel)?;
    let exponent = util::neg(exponent, budget, cancel)?;
    let exp = util::builtin(BuiltinFunction::Exp, vec![exponent], budget, cancel)?;
    let pi = SymbolicExpr::Constant(Constant::Pi);
    let scale = util::div(pi, a_expr, budget, cancel)?;
    Ok(Some(util::mul(vec![scale, exp], budget, cancel)?))
}

fn inverse_fourier_transform(
    expr: &SymbolicExpr,
    w: &Symbol,
    t: &Symbol,
    signs: &AssumptionSet,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
    depth: usize,
) -> Result<SymbolicExpr, SymbolicError> {
    if depth > budget.max_depth.min(32) {
        return Err(SymbolicError::Unsupported {
            operation: "invfourier",
            reason: "inverse fourier recursion depth exceeded".into(),
        });
    }
    let expr = normalize_budgeted_cancel_ref(expr, budget, cancel)?;
    if expr.is_zero() {
        return Ok(util::zero());
    }
    if let SymbolicExpr::Add(terms) = &expr {
        let mut parts = Vec::with_capacity(terms.len());
        for term in terms {
            parts.push(inverse_fourier_transform(
                term,
                w,
                t,
                signs,
                budget,
                cancel,
                depth + 1,
            )?);
        }
        return util::add(parts, budget, cancel);
    }
    if let SymbolicExpr::Mul(factors) = &expr {
        let mut constants = Vec::new();
        let mut rest = Vec::new();
        for factor in factors {
            if util::is_free_of(factor, w) {
                constants.push(factor.clone());
            } else {
                rest.push(factor.clone());
            }
        }
        if !constants.is_empty() && !rest.is_empty() {
            let coefficient = util::mul(constants, budget, cancel)?;
            let remaining = util::mul(rest, budget, cancel)?;
            let transformed =
                inverse_fourier_transform(&remaining, w, t, signs, budget, cancel, depth + 1)?;
            let product = util::mul(vec![coefficient, transformed], budget, cancel)?;
            let simplified = crate::rewrite::simplify_expression(
                &product,
                &AssumptionSet::default(),
                budget,
                false,
                false,
                cancel,
            )?;
            return cancel_inverse_factors(&simplified.expr, budget, cancel);
        }
    }
    // Gaussian: c*exp(-a*w^2) -> c/sqrt(4*pi*a) * exp(-t^2/(4*a)).
    if let SymbolicExpr::Call {
        function: SymbolicFunction::Builtin(BuiltinFunction::Exp),
        args,
    } = &expr
        && args.len() == 1
        && let Some(coefficients) = util::polynomial_coeffs(&args[0], w, 2, budget, cancel)?
        && !coefficients.contains_key(&1)
        && !coefficients.contains_key(&0)
        && let Some(coefficient2) = coefficients.get(&2)
    {
        let a = util::neg(coefficient2.clone(), budget, cancel)?;
        if positive_parameter(&a, budget, cancel)? {
            let t_expr = SymbolicExpr::Symbol(t.clone());
            let t2 = util::pow(t_expr, util::integer(2, budget)?, budget, cancel)?;
            let denominator =
                util::mul(vec![util::integer(4, budget)?, a.clone()], budget, cancel)?;
            let exponent = util::neg(util::div(t2, denominator, budget, cancel)?, budget, cancel)?;
            let exp = util::builtin(BuiltinFunction::Exp, vec![exponent], budget, cancel)?;
            let four_pi_a = util::mul(
                vec![
                    util::integer(4, budget)?,
                    SymbolicExpr::Constant(Constant::Pi),
                    a,
                ],
                budget,
                cancel,
            )?;
            let scale = util::div(
                util::one(),
                util::sqrt(four_pi_a, budget, cancel)?,
                budget,
                cancel,
            )?;
            return util::mul(vec![scale, exp], budget, cancel);
        }
    }
    // Lorentzian spectrum: exp(-a*abs(w)) scaled by pi/a -> 1/(t^2+a^2).
    if let SymbolicExpr::Call {
        function: SymbolicFunction::Builtin(BuiltinFunction::Exp),
        args,
    } = &expr
        && args.len() == 1
        && let Some((a, sign)) = abs_exponential_parameter(&args[0], w, budget, cancel)?
        && sign == -1
        && positive_parameter(&a, budget, cancel)?
    {
        let t_expr = SymbolicExpr::Symbol(t.clone());
        let t2 = util::pow(t_expr, util::integer(2, budget)?, budget, cancel)?;
        let a2 = util::pow(a.clone(), util::integer(2, budget)?, budget, cancel)?;
        let denominator = util::add(vec![t2, a2], budget, cancel)?;
        let pi_den = util::mul(
            vec![SymbolicExpr::Constant(Constant::Pi), denominator],
            budget,
            cancel,
        )?;
        let rational = util::div(a, pi_den, budget, cancel)?;
        return Ok(rational);
    }
    // Rational Lorentzian c/(w^2+a^2) -> c/(2a) * exp(-a*abs(t)).
    if let Some(rf) = crate::poly::RationalFunction::from_expr(&expr, budget, cancel)? {
        let mut variables = rf.numerator.variables();
        variables.extend(rf.denominator.variables());
        if variables.iter().all(|symbol| symbol == w)
            && let Some((_, den_dense)) = rf.denominator.to_univariate(budget)?
            && den_dense.len() == 3
            && den_dense[1].is_zero()
            && den_dense[2] == ExactRational::one()
            && den_dense[0] > ExactRational::zero()
            && let Some(numerator_constant) = rf.numerator.as_constant()
        {
            let a_expr = util::sqrt(SymbolicExpr::Exact(den_dense[0]), budget, cancel)?;
            let t_expr = SymbolicExpr::Symbol(t.clone());
            let abs_t = util::builtin(BuiltinFunction::Abs, vec![t_expr], budget, cancel)?;
            let exponent = util::neg(
                util::mul(vec![a_expr.clone(), abs_t], budget, cancel)?,
                budget,
                cancel,
            )?;
            let exp = util::builtin(BuiltinFunction::Exp, vec![exponent], budget, cancel)?;
            let two_a = util::mul(vec![util::integer(2, budget)?, a_expr], budget, cancel)?;
            let scale = util::div(
                SymbolicExpr::Exact(numerator_constant),
                two_a,
                budget,
                cancel,
            )?;
            return util::mul(vec![scale, exp], budget, cancel);
        }
    }
    generalized::Rules {
        operation: "invfourier",
        signs,
        budget,
        cancel,
        depth,
    }
    .inverse_fourier(&expr, w, t)
}

// Z transforms -----------------------------------------------------------------

fn z_transform(
    expr: &SymbolicExpr,
    n: &Symbol,
    z: &Symbol,
    signs: &AssumptionSet,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
    depth: usize,
) -> Result<SymbolicExpr, SymbolicError> {
    if depth > budget.max_depth.min(32) {
        return Err(SymbolicError::Unsupported {
            operation: "ztrans",
            reason: "ztransform recursion depth exceeded".into(),
        });
    }
    let expr = normalize_budgeted_cancel_ref(expr, budget, cancel)?;
    if expr.is_zero() {
        return Ok(util::zero());
    }
    let z_expr = SymbolicExpr::Symbol(z.clone());
    let z_minus_one = util::sub(z_expr.clone(), util::one(), budget, cancel)?;
    let z_over_z_minus_one = util::div(z_expr.clone(), z_minus_one, budget, cancel)?;
    if util::is_free_of(&expr, n) {
        return util::mul(vec![expr, z_over_z_minus_one], budget, cancel);
    }
    if let SymbolicExpr::Add(terms) = &expr {
        let mut parts = Vec::with_capacity(terms.len());
        for term in terms {
            parts.push(z_transform(term, n, z, signs, budget, cancel, depth + 1)?);
        }
        return util::add(parts, budget, cancel);
    }
    if let SymbolicExpr::Symbol(symbol) = &expr
        && symbol == n
    {
        let one_minus_z = util::sub(z_expr.clone(), util::one(), budget, cancel)?;
        let denominator = util::pow(one_minus_z, util::integer(2, budget)?, budget, cancel)?;
        return util::div(z_expr, denominator, budget, cancel);
    }
    if generalized::calls(
        &expr,
        n,
        &[BuiltinFunction::Heaviside, BuiltinFunction::Kronecker],
    ) {
        let rules = generalized::Rules {
            operation: "ztrans",
            signs,
            budget,
            cancel,
            depth,
        };
        return rules.z(&expr, n, z);
    }
    // Pure polynomial sequence n^k or sum thereof.
    if let Some(coefficients) =
        util::polynomial_coeffs(&expr, n, budget.max_solve_degree.min(16), budget, cancel)?
        && polynomial_has_positive_degree(&coefficients)
    {
        let mut parts = Vec::new();
        for (degree, coefficient) in coefficients {
            let transformed = z_power_transform(degree, z, budget, cancel)?;
            parts.push(util::mul(vec![coefficient, transformed], budget, cancel)?);
        }
        return util::add(parts, budget, cancel);
    }
    if let SymbolicExpr::Call { function, args } = &expr {
        let SymbolicFunction::Builtin(builtin) = function else {
            return Err(SymbolicError::Unsupported {
                operation: "ztrans",
                reason: "ztransform of a named function is not supported".into(),
            });
        };
        if args.len() == 1
            && *builtin == BuiltinFunction::Exp
            && let Some((slope, offset)) = util::split_linear(&args[0], n, budget, cancel)?
            && !slope.is_zero()
        {
            let base = util::builtin(BuiltinFunction::Exp, vec![slope], budget, cancel)?;
            let denominator = util::sub(z_expr.clone(), base, budget, cancel)?;
            let fraction = util::div(z_expr, denominator, budget, cancel)?;
            if offset.is_zero() {
                return Ok(fraction);
            }
            let scale = util::builtin(BuiltinFunction::Exp, vec![offset], budget, cancel)?;
            return util::mul(vec![scale, fraction], budget, cancel);
        }
        if args.len() == 1
            && matches!(
                builtin,
                BuiltinFunction::Sin
                    | BuiltinFunction::Cos
                    | BuiltinFunction::Sinh
                    | BuiltinFunction::Cosh
            )
            && let Some((slope, offset)) = util::split_linear(&args[0], n, budget, cancel)?
            && !slope.is_zero()
        {
            if !offset.is_zero() {
                // sin(a*n + b) and its relatives by their addition theorems.
                let source = match builtin {
                    BuiltinFunction::Sin => "sin($a*$n)*cos($b) + cos($a*$n)*sin($b)",
                    BuiltinFunction::Cos => "cos($a*$n)*cos($b) - sin($a*$n)*sin($b)",
                    BuiltinFunction::Sinh => "sinh($a*$n)*cosh($b) + cosh($a*$n)*sinh($b)",
                    _ => "cosh($a*$n)*cosh($b) + sinh($a*$n)*sinh($b)",
                };
                let index = SymbolicExpr::Symbol(n.clone());
                let sum = util::formula(
                    source,
                    &[("a", &slope), ("n", &index), ("b", &offset)],
                    budget,
                    cancel,
                )?;
                return z_transform(&sum, n, z, signs, budget, cancel, depth + 1);
            }
            return z_trig_transform(*builtin, &slope, z, budget, cancel);
        }
    }
    // p^(m*n + b) = p^b*(p^m)^n
    if let Some(split) = split_shifted_powers(&expr, n, budget, cancel)? {
        return z_transform(&split, n, z, signs, budget, cancel, depth + 1);
    }
    if let SymbolicExpr::Mul(factors) = &expr {
        let mut constants = Vec::new();
        let mut rest = Vec::new();
        for factor in factors {
            if util::is_free_of(factor, n) {
                constants.push(factor.clone());
            } else {
                rest.push(factor.clone());
            }
        }
        if !constants.is_empty() {
            let coefficient = util::mul(constants, budget, cancel)?;
            let remainder = util::mul(rest, budget, cancel)?;
            let transformed = z_transform(&remainder, n, z, signs, budget, cancel, depth + 1)?;
            return util::mul(vec![coefficient, transformed], budget, cancel);
        }
        if rest.is_empty() {
            return util::mul(vec![expr, z_over_z_minus_one], budget, cancel);
        }
        // Exponential sequence a^n shift.
        if let Some((base, index)) =
            rest.iter()
                .enumerate()
                .find_map(|(index, factor)| match factor {
                    SymbolicExpr::Pow { base, exponent }
                        if exponent.as_ref() == &SymbolicExpr::Symbol(n.clone()) =>
                    {
                        Some(((**base).clone(), index))
                    }
                    _ => None,
                })
        {
            let mut remaining_factors = rest.clone();
            remaining_factors.remove(index);
            let remaining = util::mul(remaining_factors, budget, cancel)?;
            let transformed = z_transform(&remaining, n, z, signs, budget, cancel, depth + 1)?;
            let shifted = util::div(z_expr.clone(), base, budget, cancel)?;
            return util::substitute_var(&transformed, z, &shifted, budget, cancel);
        }
        // n^k factor derivative property.
        if let Some((poly_index, _)) = rest.iter().enumerate().find_map(|(index, factor)| {
            util::polynomial_coeffs(factor, n, 8, budget, cancel)
                .ok()
                .flatten()
                .filter(polynomial_has_positive_degree)
                .map(|_| (index, ()))
        }) {
            let polynomial = rest.remove(poly_index);
            let remaining = util::mul(rest, budget, cancel)?;
            let transformed = z_transform(&remaining, n, z, signs, budget, cancel, depth + 1)?;
            let coefficients = util::polynomial_coeffs(&polynomial, n, 8, budget, cancel)?.ok_or(
                SymbolicError::Unsupported {
                    operation: "ztrans",
                    reason: "ztransform polynomial factor is not polynomial".into(),
                },
            )?;
            let mut terms = Vec::new();
            for (degree, coefficient) in coefficients {
                let mut derivative = transformed.clone();
                for _ in 0..degree {
                    derivative = z_derivative_operator(&derivative, z, budget, cancel)?;
                }
                terms.push(util::mul(vec![coefficient, derivative], budget, cancel)?);
            }
            let combined = util::add(terms, budget, cancel)?;
            let simplified = crate::rewrite::simplify_expression(
                &combined,
                &AssumptionSet::default(),
                budget,
                false,
                true,
                cancel,
            )?;
            return Ok(simplified.expr);
        }
    }
    // Exponential sequence base^n.
    if let SymbolicExpr::Pow { base, exponent } = &expr
        && exponent.as_ref() == &SymbolicExpr::Symbol(n.clone())
        && util::is_free_of(base, n)
    {
        if base.is_zero() {
            return Err(SymbolicError::Unsupported {
                operation: "ztrans",
                reason: "Z transform of 0^n is not a standard causal sequence".into(),
            });
        }
        let denominator = util::sub(z_expr.clone(), (**base).clone(), budget, cancel)?;
        return util::div(z_expr, denominator, budget, cancel);
    }
    Err(SymbolicError::Unsupported {
        operation: "ztrans",
        reason: "expression is outside the supported Z transform table and properties".into(),
    })
}

/// Rewrite `p^(m*n + b)` as `p^b*(p^m)^n`, or `None` without such a factor.
fn split_shifted_powers(
    expr: &SymbolicExpr,
    n: &Symbol,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
) -> Result<Option<SymbolicExpr>, SymbolicError> {
    let index = SymbolicExpr::Symbol(n.clone());
    let factors = match expr {
        SymbolicExpr::Mul(factors) => factors.clone(),
        single => vec![single.clone()],
    };
    let mut constant = Vec::new();
    let mut result = Vec::with_capacity(factors.len());
    for factor in factors {
        if let SymbolicExpr::Pow { base, exponent } = &factor
            && util::is_free_of(base, n)
            && exponent.as_ref() != &index
            && let Some((slope, offset)) = util::split_linear(exponent, n, budget, cancel)?
            && !slope.is_zero()
        {
            constant.push(util::pow((**base).clone(), offset, budget, cancel)?);
            let base = util::pow((**base).clone(), slope, budget, cancel)?;
            // Built directly: normalizing could merge the exponents again.
            result.push(SymbolicExpr::Pow {
                base: Box::new(util::tidy(&base, budget, cancel)?),
                exponent: Box::new(index.clone()),
            });
        } else {
            result.push(factor);
        }
    }
    if constant.is_empty() {
        return Ok(None);
    }
    constant.extend(result);
    let split = util::mul(constant, budget, cancel)?;
    Ok((split != *expr).then_some(split))
}

fn z_power_transform(
    degree: u32,
    z: &Symbol,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
) -> Result<SymbolicExpr, SymbolicError> {
    let z_expr = SymbolicExpr::Symbol(z.clone());
    let z_minus_one = util::sub(z_expr.clone(), util::one(), budget, cancel)?;
    let one = util::one();
    let z_pow = |power: i128| {
        util::pow(
            z_expr.clone(),
            util::integer(power, budget)?,
            budget,
            cancel,
        )
    };
    let denominator = util::pow(
        z_minus_one,
        util::integer(i128::from(degree) + 1, budget)?,
        budget,
        cancel,
    )?;
    let numerator = match degree {
        0 => z_expr.clone(),
        1 => z_expr.clone(),
        2 => {
            let z_plus_one = util::add(vec![z_expr.clone(), one], budget, cancel)?;
            util::mul(vec![z_expr.clone(), z_plus_one], budget, cancel)?
        }
        3 => {
            let z2 = z_pow(2)?;
            let four_z = util::mul(
                vec![util::integer(4, budget)?, z_expr.clone()],
                budget,
                cancel,
            )?;
            let polynomial = util::add(vec![z2, four_z, one], budget, cancel)?;
            util::mul(vec![z_expr.clone(), polynomial], budget, cancel)?
        }
        4 => {
            let z2 = z_pow(2)?;
            let z3 = z_pow(3)?;
            let eleven_z2 = util::mul(vec![util::integer(11, budget)?, z2], budget, cancel)?;
            let eleven_z = util::mul(
                vec![util::integer(11, budget)?, z_expr.clone()],
                budget,
                cancel,
            )?;
            let polynomial = util::add(vec![z3, eleven_z2, eleven_z, one], budget, cancel)?;
            util::mul(vec![z_expr.clone(), polynomial], budget, cancel)?
        }
        _ => {
            let mut transformed = z_over_z_minus_one_for(z, budget, cancel)?;
            for _ in 0..degree {
                transformed = z_derivative_operator(&transformed, z, budget, cancel)?;
            }
            let simplified = crate::rewrite::simplify_expression(
                &transformed,
                &AssumptionSet::default(),
                budget,
                false,
                true,
                cancel,
            )?;
            return Ok(simplified.expr);
        }
    };
    let denominator = if degree == 1 {
        util::pow(
            util::sub(z_expr, util::one(), budget, cancel)?,
            util::integer(2, budget)?,
            budget,
            cancel,
        )?
    } else {
        denominator
    };
    util::div(numerator, denominator, budget, cancel)
}

fn z_over_z_minus_one_for(
    z: &Symbol,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
) -> Result<SymbolicExpr, SymbolicError> {
    let z_expr = SymbolicExpr::Symbol(z.clone());
    let denominator = util::sub(z_expr.clone(), util::one(), budget, cancel)?;
    util::div(z_expr, denominator, budget, cancel)
}

fn z_derivative_operator(
    expr: &SymbolicExpr,
    z: &Symbol,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
) -> Result<SymbolicExpr, SymbolicError> {
    let derivative = crate::calculus::differentiate_expression(expr, z, 1, budget, cancel)?.expr;
    let z_expr = SymbolicExpr::Symbol(z.clone());
    let product = util::mul(vec![z_expr, derivative], budget, cancel)?;
    util::neg(product, budget, cancel)
}

fn z_trig_transform(
    builtin: BuiltinFunction,
    frequency: &SymbolicExpr,
    z: &Symbol,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
) -> Result<SymbolicExpr, SymbolicError> {
    let z_expr = SymbolicExpr::Symbol(z.clone());
    let sin_call = util::builtin(
        BuiltinFunction::Sin,
        vec![frequency.clone()],
        budget,
        cancel,
    )?;
    let cos_call = util::builtin(
        BuiltinFunction::Cos,
        vec![frequency.clone()],
        budget,
        cancel,
    )?;
    let sin = crate::rewrite::simplify_expression(
        &sin_call,
        &AssumptionSet::default(),
        budget,
        false,
        false,
        cancel,
    )?
    .expr;
    let cos = crate::rewrite::simplify_expression(
        &cos_call,
        &AssumptionSet::default(),
        budget,
        false,
        false,
        cancel,
    )?
    .expr;
    let z2 = util::pow(z_expr.clone(), util::integer(2, budget)?, budget, cancel)?;
    let two_z_cos = util::mul(
        vec![util::integer(2, budget)?, z_expr.clone(), cos.clone()],
        budget,
        cancel,
    )?;
    let denominator = util::add(
        vec![
            util::sub(z2.clone(), two_z_cos, budget, cancel)?,
            util::one(),
        ],
        budget,
        cancel,
    )?;
    match builtin {
        BuiltinFunction::Sin => {
            let numerator = util::mul(vec![z_expr, sin], budget, cancel)?;
            util::div(numerator, denominator, budget, cancel)
        }
        BuiltinFunction::Cos => {
            let inner = util::sub(z_expr.clone(), cos, budget, cancel)?;
            let numerator = util::mul(vec![z_expr, inner], budget, cancel)?;
            util::div(numerator, denominator, budget, cancel)
        }
        BuiltinFunction::Sinh => {
            let sinh = util::builtin(
                BuiltinFunction::Sinh,
                vec![frequency.clone()],
                budget,
                cancel,
            )?;
            let cosh = util::builtin(
                BuiltinFunction::Cosh,
                vec![frequency.clone()],
                budget,
                cancel,
            )?;
            let two_z_cosh = util::mul(
                vec![util::integer(2, budget)?, z_expr.clone(), cosh],
                budget,
                cancel,
            )?;
            let denom = util::sub(
                util::add(vec![z2, util::one()], budget, cancel)?,
                two_z_cosh,
                budget,
                cancel,
            )?;
            let numerator = util::mul(vec![z_expr, sinh], budget, cancel)?;
            util::div(numerator, denom, budget, cancel)
        }
        BuiltinFunction::Cosh => {
            let cosh = util::builtin(
                BuiltinFunction::Cosh,
                vec![frequency.clone()],
                budget,
                cancel,
            )?;
            let two_z_cosh = util::mul(
                vec![util::integer(2, budget)?, z_expr.clone(), cosh.clone()],
                budget,
                cancel,
            )?;
            let denom = util::sub(
                util::add(vec![z2.clone(), util::one()], budget, cancel)?,
                two_z_cosh,
                budget,
                cancel,
            )?;
            let inner = util::sub(z_expr.clone(), cosh, budget, cancel)?;
            let numerator = util::mul(vec![z_expr, inner], budget, cancel)?;
            util::div(numerator, denom, budget, cancel)
        }
        _ => Err(SymbolicError::Unsupported {
            operation: "ztrans",
            reason: "unsupported trigonometric Z transform".into(),
        }),
    }
}

fn inverse_z_transform(
    expr: &SymbolicExpr,
    z: &Symbol,
    n: &Symbol,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
    depth: usize,
) -> Result<SymbolicExpr, SymbolicError> {
    if depth > budget.max_depth.min(32) {
        return Err(SymbolicError::Unsupported {
            operation: "invztrans",
            reason: "inverse ztransform recursion depth exceeded".into(),
        });
    }
    let expr = normalize_budgeted_cancel_ref(expr, budget, cancel)?;
    if expr.is_zero() {
        return Ok(util::zero());
    }
    if let SymbolicExpr::Add(terms) = &expr {
        let mut parts = Vec::with_capacity(terms.len());
        for term in terms {
            parts.push(inverse_z_transform(term, z, n, budget, cancel, depth + 1)?);
        }
        return util::add(parts, budget, cancel);
    }
    if let SymbolicExpr::Mul(factors) = &expr {
        let mut constants = Vec::new();
        let mut rest = Vec::new();
        for factor in factors {
            if util::is_free_of(factor, z) {
                constants.push(factor.clone());
            } else {
                rest.push(factor.clone());
            }
        }
        if !constants.is_empty() && !rest.is_empty() {
            let coefficient = util::mul(constants, budget, cancel)?;
            let remainder = util::mul(rest, budget, cancel)?;
            let transformed = inverse_z_transform(&remainder, z, n, budget, cancel, depth + 1)?;
            return util::mul(vec![coefficient, transformed], budget, cancel);
        }
    }
    if util::is_free_of(&expr, z) {
        // A constant is an impulse at the start.
        let index = SymbolicExpr::Symbol(n.clone());
        return util::formula(
            "$c*δ($n, 0)",
            &[("c", &expr), ("n", &index)],
            budget,
            cancel,
        );
    }
    let Some((numerator, denominator)) =
        crate::solve::split_rational_expression(&expr, z, budget, cancel)?
    else {
        return Err(SymbolicError::Unsupported {
            operation: "invztrans",
            reason: "inverse Z transform requires a rational function of z".into(),
        });
    };
    let num_coeffs = util::polynomial_coeffs(&numerator, z, 8, budget, cancel)?.ok_or(
        SymbolicError::Unsupported {
            operation: "invztrans",
            reason: "inverse Z numerator is not polynomial in z".into(),
        },
    )?;
    let num_degree = num_coeffs.keys().next_back().copied().unwrap_or(0);
    let den_degree = util::polynomial_coeffs(&denominator, z, 16, budget, cancel)?
        .and_then(|coeffs| coeffs.keys().next_back().copied())
        .ok_or(SymbolicError::Unsupported {
            operation: "invztrans",
            reason: "inverse Z denominator is not polynomial in z".into(),
        })?;
    if num_degree > den_degree {
        return Err(SymbolicError::Unsupported {
            operation: "invztrans",
            reason: "an improper fraction is not the transform of a causal sequence".into(),
        });
    }
    let single_pole = match &denominator {
        SymbolicExpr::Pow { base, .. } => util::split_linear(base, z, budget, cancel)?.is_some(),
        other => util::split_linear(other, z, budget, cancel)?.is_some(),
    };
    if num_degree != 1 || num_coeffs.contains_key(&0) || !single_pole {
        return poles::inverse_z(&expr, (&numerator, &denominator), z, n, budget, cancel);
    }
    let numerator_coefficient = num_coeffs.get(&1).cloned().unwrap_or_else(util::zero);
    // Denominator must be (a*z+b)^k with a nonzero.
    let (linear_base, multiplicity) = match &denominator {
        SymbolicExpr::Pow { base, exponent } => {
            let SymbolicExpr::Exact(power) = exponent.as_ref() else {
                return Err(SymbolicError::Unsupported {
                    operation: "invztrans",
                    reason: "inverse Z denominator exponent must be an integer".into(),
                });
            };
            let Some(power_u32) = power
                .as_integer()
                .and_then(|value| i32::try_from(value).ok())
                .and_then(|value| u32::try_from(value).ok())
            else {
                return Err(SymbolicError::Unsupported {
                    operation: "invztrans",
                    reason: "inverse Z denominator exponent is unsupported".into(),
                });
            };
            ((**base).clone(), power_u32)
        }
        other => (other.clone(), 1),
    };
    let Some((slope, offset)) = util::split_linear(&linear_base, z, budget, cancel)? else {
        return Err(SymbolicError::Unsupported {
            operation: "invztrans",
            reason: "inverse Z denominator must be a power of a linear factor".into(),
        });
    };
    if slope.is_zero() {
        return Err(SymbolicError::Unsupported {
            operation: "invztrans",
            reason: "inverse Z denominator linear factor has zero slope".into(),
        });
    }
    let pole = util::neg(
        util::div(offset, slope.clone(), budget, cancel)?,
        budget,
        cancel,
    )?;
    if pole.is_zero() && multiplicity != 1 {
        return Err(SymbolicError::Unsupported {
            operation: "invztrans",
            reason: "inverse Z repeated pole at zero is not a supported causal sequence".into(),
        });
    }
    if pole.is_zero() {
        // z/(a*z) = 1/a corresponds to the unit impulse at n=0; only the
        // constant sequence value is reported here.
        return util::div(numerator_coefficient, slope, budget, cancel);
    }
    let slope_power = util::pow(
        slope.clone(),
        util::integer(i128::from(multiplicity), budget)?,
        budget,
        cancel,
    )?;
    let mut scale = util::div(numerator_coefficient, slope_power, budget, cancel)?;
    // C(n, k-1) / p^(k-1) * z/(z-p)^k -> C(n, k-1) p^(n-k+1)
    let mut falling_factors = Vec::new();
    let mut factorial = ExactRational::one();
    for j in 0..multiplicity.saturating_sub(1) {
        let n_expr = SymbolicExpr::Symbol(n.clone());
        let shift = util::integer(i128::from(j), budget)?;
        let factor = util::sub(n_expr, shift, budget, cancel)?;
        falling_factors.push(factor);
        factorial = factorial.mul(
            ExactRational::integer_with_budget(i128::from(j + 1), budget)?,
            budget,
        )?;
    }
    let falling = if falling_factors.is_empty() {
        util::one()
    } else {
        util::mul(falling_factors, budget, cancel)?
    };
    let pole_shift_power = if multiplicity == 1 {
        util::one()
    } else {
        util::pow(
            pole.clone(),
            util::integer(i128::from(multiplicity.saturating_sub(1)), budget)?,
            budget,
            cancel,
        )?
    };
    let denominator = util::mul(
        vec![SymbolicExpr::Exact(factorial), pole_shift_power],
        budget,
        cancel,
    )?;
    scale = util::div(scale, denominator, budget, cancel)?;
    let pole_power = util::pow(pole, SymbolicExpr::Symbol(n.clone()), budget, cancel)?;
    util::mul(vec![scale, falling, pole_power], budget, cancel)
}

/// Apply an integral transform to an expression.
pub(crate) fn transform_expression(
    expr: &SymbolicExpr,
    kind: TransformKind,
    (source, target): (&Symbol, &Symbol),
    (signs, budget): (&AssumptionSet, &SymbolicBudget),
    cancel: &dyn CancelFlag,
) -> Result<SymbolicExpr, SymbolicError> {
    if source == target {
        return Err(SymbolicError::InvalidInput {
            message: "transform source and target variables must differ".into(),
        });
    }
    let polish = |operation, result: Result<SymbolicExpr, SymbolicError>| {
        let rules = generalized::Rules {
            operation,
            signs,
            budget,
            cancel,
            depth: 0,
        };
        rules.polish(result?, target)
    };
    match kind {
        TransformKind::Laplace => laplace_transform(expr, source, target, signs, budget, cancel, 0),
        TransformKind::InverseLaplace => {
            inverse_laplace_transform(expr, source, target, signs, budget, cancel, 0)
        }
        TransformKind::Fourier => polish(
            "fourier",
            fourier_transform(expr, source, target, signs, budget, cancel, 0),
        ),
        TransformKind::InverseFourier => polish(
            "invfourier",
            inverse_fourier_transform(expr, source, target, signs, budget, cancel, 0),
        ),
        TransformKind::Z => z_transform(expr, source, target, signs, budget, cancel, 0),
        TransformKind::InverseZ => inverse_z_transform(expr, source, target, budget, cancel, 0),
    }
}
