//! User-defined derivative functions for the ODE solvers.

use std::sync::Arc;

use crate::ast::Expr;
use crate::error::ValueError;
use crate::solvers::{Derivative, ScalarMeta, StateMetas, store_derivative};
use crate::value::{FunctionValue, Value};

use super::compiled::{Name, Real, compile_function};
use super::{CallFrame, Environment, EvalContext, check_call};

/// A user function `D(x, y)` whose argument values are reused between calls.
pub(super) struct UserDerivative<'a> {
    env: &'a Environment,
    ctx: &'a EvalContext<'a>,
    frame: CallFrame<'a>,
    call_name: &'a str,
    /// Compiled components once the first call has shown the state's shape;
    /// empty when the body has to be interpreted.
    compiled: Option<Vec<Real<'a>>>,
}

impl<'a> UserDerivative<'a> {
    pub(super) fn new(
        env: &'a Environment,
        ctx: &'a EvalContext<'a>,
        call_name: &'a str,
        function: &'a Arc<FunctionValue>,
    ) -> Self {
        Self {
            env,
            ctx,
            frame: CallFrame {
                function,
                args: vec![Value::Undefined, Value::Undefined],
                recursive: false,
            },
            call_name,
            compiled: None,
        }
    }

    /// Store the arguments of the next call in the frame. Several states are
    /// passed as a vector, a single one as a scalar.
    fn bind(&mut self, metas: &StateMetas<'_>, x: f64, y: &[f64]) -> Result<(), ValueError> {
        self.frame.args[0] = metas.x.to_value(x)?;
        if let ([state], [meta]) = (y, metas.states) {
            self.frame.args[1] = meta.to_value(*state)?;
            return Ok(());
        }
        if !matches!(&self.frame.args[1], Value::Vector(items) if items.len() == y.len()) {
            self.frame.args[1] = Value::Vector(vec![Value::Undefined; y.len()]);
        }
        if let Value::Vector(items) = &mut self.frame.args[1] {
            for ((slot, state), meta) in items.iter_mut().zip(y).zip(metas.states) {
                *slot = meta.to_value(*state)?;
            }
        }
        Ok(())
    }

    /// Compile the body for `states` plain real states.
    fn compile(&self, states: usize) -> Option<Vec<Real<'a>>> {
        let function = self.frame.function;
        check_call(function, self.call_name, 2, self.ctx.depth).ok()?;
        let components = match function.body.as_ref() {
            Expr::Vector(items) => items.as_slice(),
            scalar => std::slice::from_ref(scalar),
        };
        if components.len() != states {
            return None;
        }
        let state = if states == 1 {
            Name::Register(1)
        } else {
            Name::Array(0)
        };
        let params = [Name::Register(0), state];
        components
            .iter()
            .map(|expr| compile_function(self.env, function, self.ctx, expr, &params))
            .collect()
    }

    /// Evaluate a body made of plain real expressions straight into `out`.
    fn eval_compiled(
        &mut self,
        metas: &StateMetas<'_>,
        x: f64,
        y: &[f64],
        out: &mut [f64],
    ) -> Option<()> {
        if self.compiled.is_none() {
            let plain = metas.x.is_plain() && metas.states.iter().all(ScalarMeta::is_plain);
            let components = plain.then(|| self.compile(y.len())).flatten();
            self.compiled = Some(components.unwrap_or_default());
        }
        let components = self.compiled.as_deref()?;
        let finite = x.is_finite() && y.iter().all(|state| state.is_finite());
        if !finite || components.is_empty() || components.len() != out.len() {
            return None;
        }
        let registers = [x + 0.0, y.first().copied()? + 0.0];
        for (slot, component) in out.iter_mut().zip(components) {
            *slot = component.eval(&registers, y)?;
        }
        Some(())
    }
}

impl Derivative for UserDerivative<'_> {
    fn eval(
        &mut self,
        metas: &StateMetas<'_>,
        x: f64,
        y: &[f64],
        out: &mut [f64],
    ) -> Result<(), ValueError> {
        if self.eval_compiled(metas, x, y, out).is_some() {
            return Ok(());
        }
        self.bind(metas, x, y)?;
        let function = self.frame.function;
        check_call(
            function,
            self.call_name,
            self.frame.args.len(),
            self.ctx.depth,
        )?;
        let ctx = EvalContext::call(&self.frame, self.ctx);
        store_derivative(&self.env.eval_in(&function.body, &ctx)?, out)
    }
}
