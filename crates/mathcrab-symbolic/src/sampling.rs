//! Fast `f64` sampling of expressions over the complex numbers.
//!
//! Calculus and solving use this to reject results that disagree with the
//! input: extraneous roots, antiderivatives crossing a singularity, and
//! divergent integrals. Samples only ever veto an exact result; they never
//! produce one.

use crate::expr::{BuiltinFunction, Constant, Symbol, SymbolicExpr, SymbolicFunction};

/// Complex sample value.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Complex {
    pub(crate) re: f64,
    pub(crate) im: f64,
}

impl Complex {
    pub(crate) const fn real(re: f64) -> Self {
        Self { re, im: 0.0 }
    }

    pub(crate) const fn new(re: f64, im: f64) -> Self {
        Self { re, im }
    }

    pub(crate) fn abs(self) -> f64 {
        self.re.hypot(self.im)
    }

    pub(crate) fn add(self, rhs: Self) -> Self {
        Self::new(self.re + rhs.re, self.im + rhs.im)
    }

    pub(crate) fn sub(self, rhs: Self) -> Self {
        Self::new(self.re - rhs.re, self.im - rhs.im)
    }

    pub(crate) fn mul(self, rhs: Self) -> Self {
        Self::new(
            self.re * rhs.re - self.im * rhs.im,
            self.re * rhs.im + self.im * rhs.re,
        )
    }

    fn scale(self, factor: f64) -> Self {
        Self::new(self.re * factor, self.im * factor)
    }

    pub(crate) fn div(self, rhs: Self) -> Self {
        let norm = rhs.re * rhs.re + rhs.im * rhs.im;
        Self::new(
            (self.re * rhs.re + self.im * rhs.im) / norm,
            (self.im * rhs.re - self.re * rhs.im) / norm,
        )
    }

    fn times_i(self) -> Self {
        Self::new(-self.im, self.re)
    }

    fn exp(self) -> Self {
        if self.im == 0.0 {
            return Self::real(self.re.exp());
        }
        let radius = self.re.exp();
        Self::new(radius * self.im.cos(), radius * self.im.sin())
    }

    fn ln(self) -> Self {
        if self.im == 0.0 && self.re > 0.0 {
            return Self::real(self.re.ln());
        }
        Self::new(self.abs().ln(), self.im.atan2(self.re))
    }

    fn sqrt(self) -> Self {
        if self.im == 0.0 {
            return if self.re >= 0.0 {
                Self::real(self.re.sqrt())
            } else {
                Self::new(0.0, (-self.re).sqrt())
            };
        }
        self.ln().scale(0.5).exp()
    }

    fn pow(self, rhs: Self) -> Option<Self> {
        if rhs.im == 0.0 {
            if self.re == 0.0 && self.im == 0.0 {
                return match rhs.re.partial_cmp(&0.0)? {
                    std::cmp::Ordering::Greater => Some(Self::real(0.0)),
                    std::cmp::Ordering::Equal => Some(Self::real(1.0)),
                    std::cmp::Ordering::Less => None,
                };
            }
            if rhs.re.fract() == 0.0 && rhs.re.abs() <= 64.0 {
                if self.im == 0.0 {
                    return Some(Self::real(self.re.powi(rhs.re as i32)));
                }
                let mut result = Self::real(1.0);
                for _ in 0..(rhs.re.abs() as u32) {
                    result = result.mul(self);
                }
                return Some(if rhs.re < 0.0 {
                    Self::real(1.0).div(result)
                } else {
                    result
                });
            }
            if self.im == 0.0 && self.re > 0.0 {
                return Some(Self::real(self.re.powf(rhs.re)));
            }
        }
        if self.re == 0.0 && self.im == 0.0 {
            return None;
        }
        Some(rhs.mul(self.ln()).exp())
    }

    fn sin(self) -> Self {
        Self::new(
            self.re.sin() * self.im.cosh(),
            self.re.cos() * self.im.sinh(),
        )
    }

    fn cos(self) -> Self {
        Self::new(
            self.re.cos() * self.im.cosh(),
            -self.re.sin() * self.im.sinh(),
        )
    }

    fn sinh(self) -> Self {
        Self::new(
            self.re.sinh() * self.im.cos(),
            self.re.cosh() * self.im.sin(),
        )
    }

    fn cosh(self) -> Self {
        Self::new(
            self.re.cosh() * self.im.cos(),
            self.re.sinh() * self.im.sin(),
        )
    }
}

const ONE: Complex = Complex::real(1.0);

/// Evaluate `expr` with `variable` bound to a sample. `None` when a node has
/// no finite value, or mentions another symbol, a unit or an unknown function.
pub(crate) fn sample(expr: &SymbolicExpr, variable: &Symbol, value: Complex) -> Option<Complex> {
    let result = match expr {
        SymbolicExpr::Exact(exact) => Complex::real(exact.to_f64().ok()?),
        SymbolicExpr::Approx(approx) => Complex::real(approx.value()),
        SymbolicExpr::Constant(Constant::Pi) => Complex::real(std::f64::consts::PI),
        SymbolicExpr::Constant(Constant::E) => Complex::real(std::f64::consts::E),
        SymbolicExpr::Constant(Constant::ImaginaryUnit) => Complex::new(0.0, 1.0),
        SymbolicExpr::Symbol(symbol) if symbol == variable => value,
        SymbolicExpr::Symbol(_) | SymbolicExpr::Quantity { .. } => return None,
        SymbolicExpr::Add(terms) => {
            let mut sum = Complex::real(0.0);
            for term in terms {
                sum = sum.add(sample(term, variable, value)?);
            }
            sum
        }
        SymbolicExpr::Mul(factors) => {
            let mut product = ONE;
            for factor in factors {
                product = product.mul(sample(factor, variable, value)?);
            }
            product
        }
        SymbolicExpr::Pow { base, exponent } => {
            sample(base, variable, value)?.pow(sample(exponent, variable, value)?)?
        }
        SymbolicExpr::Call { function, args } => {
            let builtin = match function {
                SymbolicFunction::Builtin(builtin) => builtin,
                SymbolicFunction::Named(name) => {
                    let args = args.iter().map(|arg| sample(arg, variable, value));
                    let args = args.collect::<Option<Vec<_>>>()?;
                    return crate::special::value(name.as_str(), &args);
                }
            };
            let first = sample(args.first()?, variable, value)?;
            let second = match args.get(1) {
                Some(arg) => Some(sample(arg, variable, value)?),
                None => None,
            };
            call(*builtin, first, second)?
        }
    };
    (result.re.is_finite() && result.im.is_finite()).then_some(result)
}

/// Evaluate an expression without free symbols.
pub(crate) fn constant_value(expr: &SymbolicExpr) -> Option<Complex> {
    sample(expr, &Symbol::new("__mc_unbound"), ONE)
}

/// Real value of a constant expression, when its imaginary part vanishes.
pub(crate) fn constant_real(expr: &SymbolicExpr) -> Option<f64> {
    let value = constant_value(expr)?;
    (value.im.abs() <= 1.0e-12 * value.re.abs().max(1.0)).then_some(value.re)
}

fn call(builtin: BuiltinFunction, x: Complex, second: Option<Complex>) -> Option<Complex> {
    let real = x.im == 0.0;
    let neg_i = |z: Complex| Complex::new(z.im, -z.re);
    Some(match builtin {
        BuiltinFunction::Sin => x.sin(),
        BuiltinFunction::Cos => x.cos(),
        BuiltinFunction::Tan => x.sin().div(x.cos()),
        BuiltinFunction::Cot => x.cos().div(x.sin()),
        BuiltinFunction::Sec => ONE.div(x.cos()),
        BuiltinFunction::Csc => ONE.div(x.sin()),
        BuiltinFunction::Asin | BuiltinFunction::Acos => {
            let asin = if real && x.re.abs() <= 1.0 {
                Complex::real(x.re.asin())
            } else {
                neg_i(x.times_i().add(ONE.sub(x.mul(x)).sqrt()).ln())
            };
            if builtin == BuiltinFunction::Asin {
                asin
            } else {
                Complex::real(std::f64::consts::FRAC_PI_2).sub(asin)
            }
        }
        BuiltinFunction::Atan => {
            if real {
                Complex::real(x.re.atan())
            } else {
                let ix = x.times_i();
                ONE.sub(ix).ln().sub(ONE.add(ix).ln()).times_i().scale(0.5)
            }
        }
        BuiltinFunction::Atan2 => {
            let y = second?;
            if !real || y.im != 0.0 {
                return None;
            }
            Complex::real(x.re.atan2(y.re))
        }
        BuiltinFunction::Sinh => x.sinh(),
        BuiltinFunction::Cosh => x.cosh(),
        BuiltinFunction::Tanh => {
            if real {
                Complex::real(x.re.tanh())
            } else {
                x.sinh().div(x.cosh())
            }
        }
        BuiltinFunction::Asinh => {
            if real {
                Complex::real(x.re.asinh())
            } else {
                x.add(x.mul(x).add(ONE).sqrt()).ln()
            }
        }
        BuiltinFunction::Acosh => x.add(x.sub(ONE).sqrt().mul(x.add(ONE).sqrt())).ln(),
        BuiltinFunction::Atanh => ONE.add(x).ln().sub(ONE.sub(x).ln()).scale(0.5),
        BuiltinFunction::Exp => x.exp(),
        BuiltinFunction::Ln => x.ln(),
        BuiltinFunction::Log10 => x.ln().scale(std::f64::consts::LOG10_E),
        BuiltinFunction::Log2 => x.ln().scale(std::f64::consts::LOG2_E),
        BuiltinFunction::Sqrt => x.sqrt(),
        BuiltinFunction::Cbrt => {
            if real {
                Complex::real(x.re.cbrt())
            } else {
                x.ln().scale(1.0 / 3.0).exp()
            }
        }
        BuiltinFunction::Abs => Complex::real(x.abs()),
        BuiltinFunction::Sign if real => {
            Complex::real(if x.re == 0.0 { 0.0 } else { x.re.signum() })
        }
        BuiltinFunction::Floor if real => Complex::real(x.re.floor()),
        BuiltinFunction::Ceil if real => Complex::real(x.re.ceil()),
        BuiltinFunction::Heaviside if real => Complex::real(if x.re == 0.0 {
            0.5
        } else {
            f64::from(u8::from(x.re > 0.0))
        }),
        BuiltinFunction::Kronecker if real => {
            Complex::real(f64::from(u8::from(second?.sub(x).abs() < 1.0e-9)))
        }
        // A delta has no point values worth comparing.
        BuiltinFunction::Dirac
        | BuiltinFunction::Heaviside
        | BuiltinFunction::Kronecker
        | BuiltinFunction::Sign
        | BuiltinFunction::Floor
        | BuiltinFunction::Ceil => return None,
    })
}

/// Points per half axis and step of the tanh-sinh rule.
const NODES: i32 = 160;

/// Tanh-sinh estimate of `∫|f|` and `∫f` on `[lower, upper]` (either bound may
/// be infinite), or `None` when the integrand cannot be sampled. The estimate
/// is computed at two resolutions; the second value is their disagreement.
pub(crate) fn quadrature(
    expr: &SymbolicExpr,
    variable: &Symbol,
    lower: f64,
    upper: f64,
) -> Option<(Complex, f64)> {
    let coarse = tanh_sinh(expr, variable, lower, upper, 2)?;
    let fine = tanh_sinh(expr, variable, lower, upper, 1)?;
    Some((fine, fine.sub(coarse).abs()))
}

fn tanh_sinh(
    expr: &SymbolicExpr,
    variable: &Symbol,
    lower: f64,
    upper: f64,
    stride: i32,
) -> Option<Complex> {
    const STEP: f64 = 0.025;
    let mut sum = Complex::real(0.0);
    let mut sampled = 0;
    let mut k = -NODES;
    while k <= NODES {
        let t = f64::from(k) * STEP;
        k += stride;
        let u = std::f64::consts::FRAC_PI_2 * t.sinh();
        let (x, weight) = if lower.is_finite() && upper.is_finite() {
            let half = 0.5 * (upper - lower);
            // Measured from the nearer end, so endpoint singularities keep
            // their relative precision.
            let gap = half * (-u.abs()).exp() / u.cosh();
            let x = if u < 0.0 { lower + gap } else { upper - gap };
            if x <= lower || x >= upper {
                continue;
            }
            let cosh = u.cosh();
            (
                x,
                half * std::f64::consts::FRAC_PI_2 * t.cosh() / (cosh * cosh),
            )
        } else if lower.is_finite() || upper.is_finite() {
            let growth = u.exp();
            let jacobian = growth * std::f64::consts::FRAC_PI_2 * t.cosh();
            if lower.is_finite() {
                (lower + growth, jacobian)
            } else {
                (upper - growth, jacobian)
            }
        } else {
            (u.sinh(), u.cosh() * std::f64::consts::FRAC_PI_2 * t.cosh())
        };
        if weight == 0.0 || !weight.is_finite() || !x.is_finite() {
            continue;
        }
        if let Some(value) = sample(expr, variable, Complex::real(x)) {
            let term = value.scale(weight);
            if term.re.is_finite() && term.im.is_finite() {
                sum = sum.add(term);
                sampled += 1;
            }
        }
    }
    (sampled > NODES / stride).then(|| sum.scale(STEP * f64::from(stride)))
}
