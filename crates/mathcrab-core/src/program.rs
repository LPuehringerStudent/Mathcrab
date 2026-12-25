//! Mathcad program-block (`|`) statement model.
//!
//! Program blocks are expressions: [`Expr::Program`] holds an ordered list of
//! [`ProgramStep`] values that execute in a local lexical scope. The block
//! returns the value of the last evaluated step or the value supplied to an
//! explicit [`ProgramStep::Return`].

use crate::ast::Expr;

/// Default maximum number of program steps a single top-level evaluation may
/// execute before terminating with
/// [`ValueError::ProgramStepLimitExceeded`](crate::error::ValueError::ProgramStepLimitExceeded).
///
/// The budget is deterministic and shared across nested program blocks and
/// user-function calls within one evaluation.
pub const MAX_PROGRAM_STEPS: usize = 1_000_000;

/// Whether a branch of a program `if` step is an `else if` branch or an
/// independent `also if` branch.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ConditionalBranchKind {
    /// `else if`: evaluated only when no earlier branch matched.
    #[default]
    ElseIf,
    /// `also if`: evaluated independently in source order even when an earlier
    /// branch already matched.
    AlsoIf,
}

/// One `else if` or `also if` branch of a [`ProgramStep::If`] step.
#[derive(Debug, Clone, PartialEq)]
pub struct ConditionalBranch {
    /// Branch kind: chained `else if` or independent `also if`.
    pub kind: ConditionalBranchKind,
    /// Boolean condition expression.
    pub condition: Expr,
    /// Steps executed when the condition evaluates to `true`.
    pub body: Vec<ProgramStep>,
}

impl ConditionalBranch {
    /// Build an `else if` branch.
    pub fn else_if(condition: Expr, body: Vec<ProgramStep>) -> Self {
        Self {
            kind: ConditionalBranchKind::ElseIf,
            condition,
            body,
        }
    }

    /// Build an independent `also if` branch.
    pub fn also_if(condition: Expr, body: Vec<ProgramStep>) -> Self {
        Self {
            kind: ConditionalBranchKind::AlsoIf,
            condition,
            body,
        }
    }
}

/// A single sequential step inside a Mathcad program block.
#[derive(Debug, Clone, PartialEq)]
pub enum ProgramStep {
    /// Local assignment `target ← expr`.
    ///
    /// `target` is either a variable [`Expr::Ident`] or an indexed element
    /// [`Expr::Index`] such as `v[i]` or `A[i, j]`. Assignments write only to
    /// the current program scope and never mutate outer worksheet variables.
    LocalAssign {
        /// Assignment target: an identifier or indexed element expression.
        target: Expr,
        /// Right-hand side expression evaluated in the current program scope.
        expr: Expr,
    },
    /// Destructuring local assignment `[a; b] ← expr` or `[a, b] ← expr`.
    ///
    /// The right-hand side is evaluated completely before any target is
    /// written. The target is a matrix or vector of identifiers and indexed
    /// elements whose shape must match the right-hand-side vector or matrix.
    LocalDestructure {
        /// Matrix or vector of assignment targets.
        target: Expr,
        /// Right-hand side expression evaluated in the current program scope.
        expr: Expr,
    },
    /// Conditional `if condition { then_body } [else if / also if ...] [else ...]`.
    If {
        /// Condition of the leading `if` branch.
        condition: Expr,
        /// Body of the leading `if` branch.
        then_body: Vec<ProgramStep>,
        /// Additional `else if` and `also if` branches in source order.
        branches: Vec<ConditionalBranch>,
        /// Optional trailing `else` body executed when no branch matched.
        else_body: Option<Vec<ProgramStep>>,
    },
    /// `for var in iterable { body }` loop.
    ///
    /// The iterable is evaluated once and may be a [`Value::Range`](crate::value::Value::Range),
    /// a [`Value::Vector`](crate::value::Value::Vector), or a
    /// [`Value::Matrix`](crate::value::Value::Matrix) (whose elements are
    /// visited in row-major order).
    For {
        /// Loop variable name bound for each iteration.
        var: String,
        /// Iterable expression evaluated once before the loop starts.
        iterable: Expr,
        /// Steps executed for each iterated value.
        body: Vec<ProgramStep>,
    },
    /// `while condition { body }` loop.
    While {
        /// Boolean condition evaluated before each iteration.
        condition: Expr,
        /// Loop body.
        body: Vec<ProgramStep>,
    },
    /// `try { body } on error { on_error }` error-handling step.
    Try {
        /// Protected body.
        body: Vec<ProgramStep>,
        /// Fallback steps executed when `body` raises a catchable runtime error.
        on_error: Vec<ProgramStep>,
    },
    /// `break` out of the innermost enclosing loop.
    Break,
    /// `continue` with the next iteration of the innermost enclosing loop.
    Continue,
    /// `return expr` from the enclosing program block.
    Return(Expr),
    /// Evaluate an expression as a program step and yield its value.
    Expr(Expr),
}

impl ProgramStep {
    /// Build a local assignment step `target ← expr`.
    pub fn assign(target: Expr, expr: Expr) -> Self {
        Self::LocalAssign { target, expr }
    }

    /// Build a destructuring local assignment step `target ← expr`.
    pub fn destructure(target: Expr, expr: Expr) -> Self {
        Self::LocalDestructure { target, expr }
    }

    /// Build an expression step.
    pub fn expression(expr: Expr) -> Self {
        Self::Expr(expr)
    }
}
