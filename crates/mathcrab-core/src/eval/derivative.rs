//! User-defined derivative functions for the ODE solvers.

use std::sync::Arc;

use crate::error::ValueError;
use crate::solvers::{Derivative, StateMetas, store_derivative};
use crate::value::{FunctionValue, Value};

use super::compiled::CompiledDerivative;
use super::{CallFrame, Environment, EvalContext, check_call};

/// A user function `D(x, y)` whose argument values are reused between calls.
pub(super) struct UserDerivative<'a> {
    env: &'a Environment,
    ctx: &'a EvalContext<'a>,
    frame: CallFrame<'a>,
    call_name: &'a str,
    /// Compiled body once the first call has shown the state's shape and
    /// units; the inner option is empty when it has to be interpreted.
    compiled: Option<Option<CompiledDerivative<'a>>>,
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

    /// Evaluate a body made of real expressions straight into `out`.
    #[inline]
    fn eval_compiled(
        &mut self,
        metas: &StateMetas<'_>,
        x: f64,
        y: &[f64],
        out: &mut [f64],
    ) -> Option<()> {
        let compiled = self.compiled.get_or_insert_with(|| {
            let (function, depth) = (self.frame.function, self.ctx.depth);
            check_call(function, self.call_name, 2, depth).ok()?;
            CompiledDerivative::new(self.env, function, depth, metas.x, metas.states)
        });
        compiled.as_mut()?.eval(x, y, out, self.ctx.budget)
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
        self.env.check_stopped()?;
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
