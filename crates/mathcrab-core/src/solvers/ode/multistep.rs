//! Variable-step, variable-order linear multistep methods.
//!
//! The solution is carried as a Nordsieck array (`y`, `h y'`, `h² y''/2`, ...),
//! which makes changing the step size and reading intermediate points cheap.
//! Adams-Moulton formulas of orders 1 to 12 serve non-stiff problems and
//! backward differentiation formulas of orders 1 to 5 serve stiff ones. The
//! automatic mode moves between the two families by comparing the step sizes
//! they allow (Petzold, "Automatic selection of methods for solving stiff and
//! nonstiff systems of ordinary differential equations", 1983).

use crate::error::ValueError;

use super::super::MAX_ODE_STEPS;
use super::super::banded::Factors;
use super::{Derivative, ErrorScale, JacobianClosure, SolutionRows, System, invalid_argument};

const MAX_ADAMS_ORDER: usize = 12;
const MAX_BDF_ORDER: usize = 5;

/// Corrector iterations per step.
const MAX_CORRECTOR_ITERATIONS: usize = 3;

/// Steps between two checks for a change of the family.
const SWITCH_INTERVAL: usize = 20;

/// How much larger the step of the other family has to be for a change to it.
const SWITCH_RATIO: f64 = 5.0;

/// Size of `|h λ|` up to which each Adams order stays stable.
const ADAMS_STABILITY: [f64; MAX_ADAMS_ORDER + 1] = [
    0.0, 0.5, 0.575, 0.55, 0.45, 0.35, 0.25, 0.2, 0.15, 0.1, 0.075, 0.05, 0.025,
];

/// Family of formulas an integration uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Family {
    /// Adams methods for non-stiff systems.
    Adams,
    /// Backward differentiation formulas for stiff systems.
    Bdf,
    /// Start with Adams and change whenever the other family is faster.
    Automatic,
}

/// Coefficients of one formula.
#[derive(Clone, Copy, Default)]
struct Formula {
    /// Weights that spread the correction over the Nordsieck array.
    spread: [f64; MAX_ADAMS_ORDER + 1],
    /// Error constants for the order below, this order and the order above.
    test: [f64; 3],
}

/// Coefficients of all orders of one family, indexed by order.
type Formulas = [Formula; MAX_ADAMS_ORDER + 2];

fn adams_formulas() -> Formulas {
    let mut formulas = [Formula::default(); MAX_ADAMS_ORDER + 2];
    formulas[1].spread[0] = 1.0;
    formulas[1].spread[1] = 1.0;
    formulas[1].test = [0.0, 2.0, 0.0];
    formulas[2].test[0] = 1.0;
    // Coefficients of (x + 1)(x + 2)...(x + order - 1).
    let mut product = [0.0; MAX_ADAMS_ORDER + 1];
    product[0] = 1.0;
    let mut factorial = 1.0;
    for order in 2..=MAX_ADAMS_ORDER {
        let previous_factorial = factorial;
        factorial /= order as f64;
        let shift = (order - 1) as f64;
        for i in (1..order).rev() {
            product[i] = product[i - 1] + shift * product[i];
        }
        product[0] *= shift;
        // Integrals of the polynomial and of x times it over [-1, 0].
        let (mut integral, mut moment, mut sign) = (0.0, 0.0, 1.0);
        for (i, coefficient) in product.iter().enumerate().take(order) {
            integral += sign * coefficient / (i + 1) as f64;
            moment += sign * coefficient / (i + 2) as f64;
            sign = -sign;
        }
        let formula = &mut formulas[order];
        formula.spread[0] = integral * previous_factorial;
        formula.spread[1] = 1.0;
        for i in 1..order {
            formula.spread[i + 1] = previous_factorial * product[i] / (i + 1) as f64;
        }
        let constant = 1.0 / (factorial * moment);
        formula.test[1] = constant;
        formulas[order + 1].test[0] = constant * factorial / (order + 1) as f64;
        formulas[order - 1].test[2] = constant;
    }
    formulas
}

fn bdf_formulas() -> Formulas {
    let mut formulas = [Formula::default(); MAX_ADAMS_ORDER + 2];
    // Coefficients of (x + 1)(x + 2)...(x + order).
    let mut product = [0.0; MAX_BDF_ORDER + 1];
    product[0] = 1.0;
    let mut inverse_factorial = 1.0;
    for (order, formula) in formulas
        .iter_mut()
        .enumerate()
        .take(MAX_BDF_ORDER + 1)
        .skip(1)
    {
        let shift = order as f64;
        for i in (1..=order).rev() {
            product[i] = product[i - 1] + shift * product[i];
        }
        product[0] *= shift;
        for i in 0..=order {
            formula.spread[i] = product[i] / product[1];
        }
        formula.test = [
            inverse_factorial,
            (order + 1) as f64 / formula.spread[0],
            (order + 2) as f64 / formula.spread[0],
        ];
        inverse_factorial /= shift;
    }
    formulas
}

/// Outcome of the corrector iteration of one trial step.
enum Corrected {
    /// Converged; holds the scaled size of the correction.
    Yes(f64),
    /// Did not converge with a Jacobian from an earlier step.
    WithOldJacobian,
    No,
}

/// State of an integration.
struct Integration<'s, 'd, 'a, 'b, D> {
    system: &'s mut System<'d, D>,
    /// Jacobian given by the caller; differences are used without it.
    user_jacobian: Option<&'a mut JacobianClosure<'b>>,
    m: usize,
    scale: ErrorScale,
    adams: Formulas,
    bdf: Formulas,
    /// Whether the current family is BDF.
    stiff: bool,
    automatic: bool,
    order: usize,
    x: f64,
    h: f64,
    /// Nordsieck array, one vector per derivative.
    nordsieck: Vec<Vec<f64>>,
    /// Accumulated correction of the current step.
    correction: Vec<f64>,
    /// Weight of every state in the error norm.
    weights: Vec<f64>,
    y: Vec<f64>,
    f: Vec<f64>,
    delta: Vec<f64>,
    jacobian: Vec<f64>,
    jacobian_age: Option<usize>,
    /// Factors of `1 - h β J` and the `h β` they belong to.
    factors: Option<Factors>,
    factored_for: Option<f64>,
    /// Estimated convergence rate of the corrector.
    rate: f64,
    /// Estimated Lipschitz constant of the right-hand side: the largest one
    /// since the last change of step and the one used for step limits.
    lipschitz: f64,
    last_lipschitz: f64,
    /// Steps until the order may change.
    hold: usize,
    /// Steps until the family may change.
    switch_hold: usize,
    /// Error of the last evaluation that failed.
    failure: Option<ValueError>,
}

impl<D: Derivative> Integration<'_, '_, '_, '_, D> {
    fn formula(&self) -> &Formula {
        if self.stiff {
            &self.bdf[self.order]
        } else {
            &self.adams[self.order]
        }
    }

    fn max_order(&self) -> usize {
        if self.stiff {
            MAX_BDF_ORDER
        } else {
            MAX_ADAMS_ORDER
        }
    }

    fn norm(&self, values: &[f64]) -> f64 {
        weighted_norm(values, &self.weights)
    }

    fn update_weights(&mut self) {
        self.scale.update(&self.nordsieck[0]);
        for (index, weight) in self.weights.iter_mut().enumerate() {
            *weight = 1.0 / self.scale.allowed(index, self.nordsieck[0][index].abs());
        }
    }

    /// Evaluate the right-hand side; false when it has no value there.
    fn eval(&mut self, x: f64) -> bool {
        match self.system.eval(x, &self.y, &mut self.f) {
            Ok(()) => true,
            Err(error) => {
                self.failure = Some(error);
                false
            }
        }
    }

    /// Change the step size and scale the Nordsieck array to it.
    fn rescale(&mut self, factor: f64) {
        let mut power = 1.0;
        for vector in &mut self.nordsieck[1..=self.order] {
            power *= factor;
            for value in vector {
                *value *= power;
            }
        }
        self.h *= factor;
        self.hold = self.order + 1;
    }

    fn predict(&mut self) {
        self.shift_nordsieck(1.0);
    }

    fn retract(&mut self) {
        self.shift_nordsieck(-1.0);
    }

    /// Multiply the Nordsieck array by the Pascal triangle or its inverse.
    fn shift_nordsieck(&mut self, sign: f64) {
        for first in 0..self.order {
            for index in (first..self.order).rev() {
                let (low, high) = self.nordsieck.split_at_mut(index + 1);
                for (slot, value) in low[index].iter_mut().zip(&high[0]) {
                    *slot += sign * value;
                }
            }
        }
    }

    /// Bring the Newton matrix up to date for the step to `x`.
    fn prepare_matrix(&mut self, x: f64) -> Result<bool, ValueError> {
        let m = self.m;
        if self.jacobian_age.is_none_or(|age| age >= SWITCH_INTERVAL) {
            match self.user_jacobian.as_mut() {
                Some(user) => user(x, &self.y, &mut self.jacobian)?,
                None => {
                    if !self.difference_jacobian(x) {
                        return Ok(false);
                    }
                }
            }
            if self.jacobian.iter().any(|value| !value.is_finite()) {
                return Ok(false);
            }
            self.jacobian_age = Some(0);
            self.factored_for = None;
        }
        let scale = self.h * self.formula().spread[0];
        if self
            .factored_for
            .is_some_and(|factored| (scale / factored - 1.0).abs() <= 0.3)
        {
            return Ok(true);
        }
        let mut factors = self.factors.take().unwrap_or_else(|| Factors::new(m, None));
        for (slot, value) in factors.lu.iter_mut().zip(&self.jacobian) {
            *slot = -scale * value;
        }
        for i in 0..m {
            factors.lu[i * m + i] += 1.0;
        }
        let regular = factors.factor();
        self.factors = Some(factors);
        self.factored_for = regular.then_some(scale);
        self.rate = 0.7;
        Ok(regular)
    }

    /// Jacobian by forward differences around the predicted state.
    fn difference_jacobian(&mut self, x: f64) -> bool {
        let m = self.m;
        let base = self.f.clone();
        for col in 0..m {
            let value = self.y[col];
            // The second term keeps a useful width for states near zero.
            let width = (f64::EPSILON.sqrt() * value.abs()).max(0.1 / self.weights[col]);
            self.y[col] = value + width;
            let found = self.eval(x);
            self.y[col] = value;
            if !found {
                return false;
            }
            for row in 0..m {
                self.jacobian[row * m + col] = (self.f[row] - base[row]) / width;
            }
        }
        self.f = base;
        true
    }

    /// Solve the implicit formula at `x`, starting from the prediction.
    fn correct(&mut self, x: f64) -> Result<Corrected, ValueError> {
        let formula = *self.formula();
        let limit = 0.5 / (self.order + 2) as f64;
        self.correction.fill(0.0);
        self.y.clone_from(&self.nordsieck[0]);
        if !self.eval(x) {
            return Ok(Corrected::No);
        }
        if self.stiff && !self.prepare_matrix(x)? {
            return Ok(Corrected::No);
        }
        let mut previous = 0.0;
        let mut worst_rate = 0.0_f64;
        for iteration in 0..MAX_CORRECTOR_ITERATIONS {
            for i in 0..self.m {
                let derivative = self.nordsieck[1][i] + self.correction[i];
                self.delta[i] = self.h * self.f[i] - derivative;
            }
            if self.stiff
                && !self
                    .factors
                    .as_ref()
                    .is_some_and(|factors| factors.solve(&mut self.delta))
            {
                break;
            }
            for i in 0..self.m {
                self.correction[i] += self.delta[i];
                self.y[i] = self.nordsieck[0][i] + formula.spread[0] * self.correction[i];
            }
            let size = self.norm(&self.delta);
            if !size.is_finite() {
                break;
            }
            if iteration > 0 {
                let rate = if size <= 1024.0 * previous {
                    size / previous
                } else {
                    1024.0
                };
                worst_rate = worst_rate.max(rate);
                self.rate = rate.max(0.2 * self.rate);
            }
            let remaining = size * (1.5 * self.rate).min(1.0) / (formula.test[1] * limit);
            // The automatic mode needs a second iteration to see how stiff the
            // system is.
            let unknown_rate = iteration == 0 && self.automatic && !self.stiff;
            if (remaining <= 1.0 && !unknown_rate) || size <= 1e-13 / self.scale.rtol {
                if !self.stiff && worst_rate > 0.0 {
                    let scale = (self.h * formula.spread[0]).abs();
                    self.lipschitz = self.lipschitz.max(worst_rate / scale);
                    self.last_lipschitz = self.lipschitz;
                }
                return Ok(Corrected::Yes(self.norm(&self.correction)));
            }
            if iteration > 0 && size > 2.0 * previous {
                break;
            }
            previous = size;
            if !self.eval(x) {
                break;
            }
        }
        Ok(if self.stiff && self.jacobian_age != Some(0) {
            Corrected::WithOldJacobian
        } else {
            Corrected::No
        })
    }

    /// Largest factor for the step that keeps the error of `size` within the
    /// tolerance, with a safety factor.
    fn step_factor(size: f64, order: usize, safety: f64) -> f64 {
        let root = size.powf(1.0 / (order + 1) as f64);
        1.0 / (safety * root + safety * 1e-6)
    }

    /// Advance by one accepted step.
    fn step(&mut self, end: f64) -> Result<(), ValueError> {
        let direction = self.h.signum();
        let start = self.x;
        let mut failures = 0usize;
        loop {
            // Never evaluate beyond the end of the interval.
            let remaining = end - start;
            if (self.h - remaining) * direction > 0.0 {
                self.rescale(remaining / self.h);
            }
            if self.h.abs() <= 4.0 * f64::EPSILON * start.abs().max(1e-290) {
                return Err(self.failure.take().unwrap_or_else(|| {
                    invalid_argument(
                        "the step size became too small; the solution may have a singularity",
                    )
                }));
            }
            let x = start + self.h;
            self.predict();
            let size = match self.correct(x)? {
                Corrected::Yes(size) => size,
                Corrected::WithOldJacobian => {
                    self.retract();
                    self.jacobian_age = None;
                    continue;
                }
                Corrected::No => {
                    self.retract();
                    self.jacobian_age = None;
                    self.factored_for = None;
                    self.rescale(0.25);
                    continue;
                }
            };
            let error = size / self.formula().test[1];
            if error > 1.0 {
                self.retract();
                failures += 1;
                if failures >= 3 {
                    self.restart(start)?;
                    self.rescale(0.1);
                    continue;
                }
                let same = Self::step_factor(error, self.order, 1.2);
                let lower = self.lower_order_factor();
                if self.order > 1 && lower > same {
                    self.order -= 1;
                    self.rescale(lower.clamp(0.1, 0.9));
                } else {
                    self.rescale(same.clamp(0.1, 0.9));
                }
                continue;
            }
            self.accept(x, error);
            return Ok(());
        }
    }

    /// Return to order 1 with a fresh derivative after repeated failures.
    fn restart(&mut self, x: f64) -> Result<(), ValueError> {
        self.order = 1;
        self.y.clone_from(&self.nordsieck[0]);
        if !self.eval(x) {
            return Err(self.failure.take().unwrap_or(ValueError::NonFiniteResult));
        }
        for i in 0..self.m {
            self.nordsieck[1][i] = self.h * self.f[i];
        }
        self.jacobian_age = None;
        self.factored_for = None;
        Ok(())
    }

    /// Factor for the step when the order is reduced by one.
    fn lower_order_factor(&self) -> f64 {
        if self.order == 1 {
            return 0.0;
        }
        let size = self.norm(&self.nordsieck[self.order]) / self.formula().test[0];
        Self::step_factor(size, self.order - 1, 1.3)
    }

    /// Store an accepted step and choose family, order and step of the next.
    fn accept(&mut self, x: f64, error: f64) {
        self.failure = None;
        self.x = x;
        self.jacobian_age = self.jacobian_age.map(|age| age + 1);
        let spread = self.formula().spread;
        for (vector, weight) in self.nordsieck.iter_mut().zip(&spread[..=self.order]) {
            for (slot, value) in vector.iter_mut().zip(&self.correction) {
                *slot += weight * value;
            }
        }
        if self.automatic {
            self.switch_hold = self.switch_hold.saturating_sub(1);
            if self.switch_hold == 0 && self.change_family(error) {
                return;
            }
        }
        self.hold = self.hold.saturating_sub(1);
        if self.hold == 0 {
            self.change_order(error);
        } else if self.hold == 1 && self.order < self.max_order() {
            // Needed to estimate the error of the next higher order.
            let correction = std::mem::take(&mut self.correction);
            self.nordsieck[MAX_ADAMS_ORDER + 1].clone_from(&correction);
            self.correction = correction;
        }
    }

    /// Switch between Adams and BDF when that allows a much larger step.
    fn change_family(&mut self, error: f64) -> bool {
        let limit = |stiffness: f64, order: usize, factor: f64| {
            if stiffness * factor > 1e-5 {
                factor.min(ADAMS_STABILITY[order] / stiffness)
            } else {
                factor
            }
        };
        let unlimited = |size: f64, order: usize| Self::step_factor(size, order, 1.2);
        let order = self.order;
        if !self.stiff && self.last_lipschitz == 0.0 {
            return false;
        }
        let (next_order, factor) = if self.stiff {
            let constant = self.adams[order].test[1] * self.adams[order].spread[order];
            let other = self.bdf[order].test[1] * self.bdf[order].spread[order];
            let stiffness = self.jacobian_norm() * self.h.abs();
            let adams = limit(stiffness, order, unlimited(error * other / constant, order));
            if adams < unlimited(error, order) {
                return false;
            }
            (order, adams)
        } else {
            let adams = limit(
                self.last_lipschitz * self.h.abs(),
                order,
                unlimited(error, order),
            );
            let (bdf_order, size) = if order > MAX_BDF_ORDER {
                let size = self.norm(&self.nordsieck[MAX_BDF_ORDER + 1])
                    / (self.bdf[MAX_BDF_ORDER].test[1]
                        * self.bdf[MAX_BDF_ORDER].spread[MAX_BDF_ORDER]);
                (MAX_BDF_ORDER, size)
            } else {
                let constant = self.bdf[order].test[1] * self.bdf[order].spread[order];
                let other = self.adams[order].test[1] * self.adams[order].spread[order];
                (order, error * other / constant)
            };
            let bdf = unlimited(size, bdf_order);
            if bdf < SWITCH_RATIO * adams {
                return false;
            }
            // The rate of the corrector depends on the error weights and can
            // suggest a stiffness that is not there, so look at the Jacobian.
            if !self.confirm_stiffness(order) {
                self.switch_hold = SWITCH_INTERVAL;
                return false;
            }
            (bdf_order, bdf)
        };
        self.stiff = !self.stiff;
        self.order = next_order;
        self.switch_hold = SWITCH_INTERVAL;
        self.lipschitz = 0.0;
        self.last_lipschitz = 0.0;
        self.jacobian_age = None;
        self.factored_for = None;
        self.rate = 0.7;
        self.rescale(factor.min(10.0));
        true
    }

    /// Whether the largest eigenvalue of the Jacobian, and not the accuracy,
    /// is what limits the step of the Adams method.
    fn confirm_stiffness(&mut self, order: usize) -> bool {
        self.y.clone_from(&self.nordsieck[0]);
        if !self.eval(self.x) || !self.difference_jacobian(self.x) {
            return false;
        }
        // Power iteration; the mean growth over the later rounds also settles
        // for pairs of complex eigenvalues.
        const ROUNDS: usize = 12;
        let m = self.m;
        let mut vector: Vec<f64> = (0..m)
            .map(|index| (1.0 + 0.37 * index as f64) / self.weights[index])
            .collect();
        let mut growth = 0.0;
        for round in 0..ROUNDS {
            let image: Vec<f64> = self
                .jacobian
                .chunks_exact(m)
                .map(|row| row.iter().zip(&vector).map(|(a, b)| a * b).sum())
                .collect();
            let (size, before) = (self.norm(&image), self.norm(&vector));
            if size == 0.0 || !size.is_finite() || before == 0.0 {
                return false;
            }
            if round >= ROUNDS / 2 {
                growth += (size / before).ln();
            }
            vector = image.iter().map(|value| value / size).collect();
        }
        let radius = (growth / (ROUNDS - ROUNDS / 2) as f64).exp();
        radius * self.h.abs() > 0.5 * ADAMS_STABILITY[order]
    }

    /// Largest absolute row sum of the Jacobian, scaled by the error weights.
    fn jacobian_norm(&self) -> f64 {
        self.jacobian
            .chunks_exact(self.m)
            .zip(&self.weights)
            .map(|(row, weight)| {
                let sum: f64 = row
                    .iter()
                    .zip(&self.weights)
                    .map(|(value, column)| value.abs() / column)
                    .sum();
                sum * weight
            })
            .fold(0.0, f64::max)
    }

    fn change_order(&mut self, error: f64) {
        let order = self.order;
        let mut same = Self::step_factor(error, order, 1.2);
        let mut lower = self.lower_order_factor();
        let mut higher = 0.0;
        if order < self.max_order() {
            let change = self
                .correction
                .iter()
                .zip(&self.nordsieck[MAX_ADAMS_ORDER + 1])
                .zip(&self.weights)
                .map(|((new, old), weight)| ((new - old) * weight).abs())
                .fold(0.0, f64::max);
            higher = Self::step_factor(change / self.formula().test[2], order + 1, 1.4);
        }
        if !self.stiff {
            let stiffness = (self.h.abs() * self.last_lipschitz).max(1e-6);
            same = same.min(ADAMS_STABILITY[order] / stiffness);
            lower = lower.min(ADAMS_STABILITY[order - 1] / stiffness);
            if order < MAX_ADAMS_ORDER {
                higher = higher.min(ADAMS_STABILITY[order + 1] / stiffness);
            }
        }
        // Estimate anew, so that a large value from the start does not stay.
        self.lipschitz = 0.0;
        let best = same.max(lower).max(higher);
        if best < 1.1 {
            self.hold = 3;
            return;
        }
        if best == higher {
            let weight = self.formula().spread[order] / (order + 1) as f64;
            for (slot, value) in self.nordsieck[order + 1].iter_mut().zip(&self.correction) {
                *slot = weight * value;
            }
            self.order += 1;
        } else if best > same {
            self.order -= 1;
        }
        self.rescale(best.min(10.0));
    }

    /// Solution at `x`, which lies within the last step.
    fn interpolate(&self, x: f64, out: &mut [f64]) {
        let position = (x - self.x) / self.h;
        out.clone_from_slice(&self.nordsieck[self.order]);
        for vector in self.nordsieck[..self.order].iter().rev() {
            for (slot, value) in out.iter_mut().zip(vector) {
                *slot = *slot * position + value;
            }
        }
    }
}

/// Largest weighted magnitude.
fn weighted_norm(values: &[f64], weights: &[f64]) -> f64 {
    values
        .iter()
        .zip(weights)
        .map(|(value, weight)| (value * weight).abs())
        // `max` would drop an undefined value.
        .fold(0.0, |norm, value| {
            if value > norm || value.is_nan() {
                value
            } else {
                norm
            }
        })
}

/// Integrate from `x0` to `x1` and record `n + 1` equally spaced points.
pub(super) fn multistep_rows<D: Derivative>(
    system: &mut System<'_, D>,
    y0: &[f64],
    (x0, x1): (f64, f64),
    n: usize,
    family: Family,
    user_jacobian: Option<&mut JacobianClosure<'_>>,
    tol: f64,
) -> Result<SolutionRows, ValueError> {
    let m = y0.len();
    // Results are read to about as many digits as the tolerance names, so the
    // error of a single step has to stay well below it.
    let rtol = (tol.min(1e-5) * 0.1).max(1e-13);
    let span = x1 - x0;
    let mut run = Integration {
        system,
        user_jacobian,
        m,
        scale: ErrorScale::new(rtol, y0),
        adams: adams_formulas(),
        bdf: bdf_formulas(),
        stiff: family == Family::Bdf,
        automatic: family == Family::Automatic,
        order: 1,
        x: x0,
        h: span,
        nordsieck: vec![vec![0.0; m]; MAX_ADAMS_ORDER + 2],
        correction: vec![0.0; m],
        weights: vec![0.0; m],
        y: y0.to_vec(),
        f: vec![0.0; m],
        delta: vec![0.0; m],
        jacobian: vec![0.0; m * m],
        jacobian_age: None,
        factors: None,
        factored_for: None,
        rate: 0.7,
        lipschitz: 0.0,
        last_lipschitz: 0.0,
        hold: 2,
        switch_hold: SWITCH_INTERVAL,
        failure: None,
    };
    run.nordsieck[0].copy_from_slice(y0);
    run.update_weights();
    run.restart(x0)?;
    // A first step whose Euler error is far below the tolerance.
    let slope = weighted_norm(&run.nordsieck[1], &run.weights) / span.abs();
    let first = if slope > 0.0 {
        (rtol.sqrt() * 1e-1 / (slope * rtol)).min(span.abs() * 1e-3)
    } else {
        span.abs() * 1e-3
    };
    run.rescale((first / span.abs()).max(1e-14));

    let mut rows = SolutionRows::new(n + 1, x0, y0);
    let mut out = vec![0.0; m];
    let mut steps = 0usize;
    for index in 1..=n {
        let target = x0 + span * (index as f64) / (n as f64);
        while (target - run.x) * span.signum() > 4.0 * f64::EPSILON * x0.abs().max(x1.abs()) {
            steps += 1;
            if steps > MAX_ODE_STEPS {
                return Err(invalid_argument(
                    "the solver needs too many steps; try a method for stiff systems",
                ));
            }
            run.step(x1)?;
            run.update_weights();
        }
        run.interpolate(target, &mut out);
        if out.iter().any(|value| !value.is_finite()) {
            return Err(ValueError::NonFiniteResult);
        }
        rows.push(target, &out);
    }
    Ok(rows)
}
