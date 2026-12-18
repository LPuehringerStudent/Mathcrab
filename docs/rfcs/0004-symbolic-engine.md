# RFC 0004: Symbolic engine and CAS integration

- **Status:** draft
- **Author:** rfc4-agent
- **Created:** 2026-12-18
- **Decided:** pending review
- **Issue:** [#48](https://github.com/LPuehringerStudent/Mathcrab/issues/48)
- **Affects:** proposed new crate `crates/mathcrab-symbolic`, future integration in
  `mathcrab-core`, `mathcrab-parser`, `mathcrab-render`, `mathcrab-cli`,
  `mathcrab-document`/`mathcrab-app` (future), and docs

## Context

Mathcrab is an MIT OR Apache-2.0 Rust workspace (`edition = "2024"`,
`rust-version = "1.96"`, `unsafe_code = "forbid"`, `missing_debug_implementations = "warn"`).
`docs/roadmap.md` lists **Symbolic evaluation** and **Solve blocks** under "Later" and
**WebAssembly / browser version** under "Later". `README.md` promises first-class units,
natural typeset math, native desktop builds and a later WebAssembly build. The current
`mathcrab-core` value model has real/complex `Number` values, dimensioned
`QuantityValue`, arrays, ranges, functions and worksheet sentinels; the parser accepts a
numeric/comparison/logical expression grammar and `Expr::Call`; there is no symbolic
representation, symbolic evaluation, symbolic equation type or CAS boundary anywhere in
the workspace. `docs/architecture.md` explicitly leaves the symbolic engine open:

> **Symbolic engine** – write our own, or integrate an existing CAS?

The issue that owns this RFC asks for a decision before any implementation starts so that
parser, renderer, evaluator and worksheet work do not each invent a different symbolic
expression shape. This RFC is docs-only: it adds no code, dependencies, manifests or
features. It fixes the boundary, semantics, constraints, staged scope and evaluation of
alternatives, and proposes follow-up implementation work packages.

### Symbolic needs

The table separates **public project commitments** (README, roadmap, RFC 0001 or existing
workspace code) from **design proposals** for a Mathcad-style engineering worksheet.
Proposals marked "design" are not claimed to exist today and are not copied from any
proprietary implementation.

| ID | Capability | Source | Why it matters |
|---|---|---|---|
| S1 | Symbolic expressions, variables, definitions and substitution | Design (extends roadmap "Symbolic evaluation") | `x := ...` / `f(x) := ...` must be able to stay symbolic and later be substituted or evaluated; worksheet order and lexical scoping follow RFC 0001. |
| S2 | Simplification, expansion, factoring and identity rewriting | Design | Engineering worksheets need readable exact answers; simplification must be predictable, bounded and assumption-aware, not a random search. |
| S3 | Symbolic equations and single-variable solving | Design; "Solve blocks" are a separate later roadmap item | `solve(lhs == rhs, x)`, domain restrictions, exact roots where available, explicit "unsupported" rather than a wrong or incomplete answer presented as complete. |
| S4 | Differentiation, integration, series and limits | Design | Core Mathcad-style calculus operations on expressions; results are expressions, series/limit outcomes, or a structured unsupported/error result. |
| S5 | Trigonometric/hyperbolic functions, exponentials, logarithms, radicals and constants | Design; numeric builtins already exist in repository | Exact values and algebraic identities require a finite, named function table and branch conventions shared by simplification and numeric fallback. |
| S6 | Units-aware symbolic values | README first-class units; RFC 0001 `QuantityValue`/`Dimension`; design for symbolic rules | Symbolic coefficients may carry units and dimensions; dimension checks are enforced before algebraic rewriting; affine temperatures stay outside symbolic algebra. |
| S7 | Assumptions and domains | Design | `sqrt(x^2)` is not `x` for all complex `x`; `x/x` is not unconditionally `1`; positive/real/nonzero/integer assumptions and branch-cut policy must be explicit. |
| S8 | Exact arithmetic with an exact-to-float bridge | RFC 0001 currently fixes `f64`/complex `f64` and explicitly excludes rational/symbolic arithmetic from v1; design for the extension | Exact rationals, radicals and constants remain exact until conversion to the existing numeric evaluator; no accidental f64 contamination. |
| S9 | Deterministic parsing and rendering round-trip | README natural notation; design | Canonical text must parse back deterministically; typeset output must be generated from the same canonical tree and never depend on hash iteration order or locale. |
| S10 | Bounded computation, deterministic limits and cancellation | README "fast and portable"; workspace `unsafe_code = "forbid"`; design | Expression swell is the normal failure mode of CAS work; every public operation needs node/depth/step/term/bit limits and a cancellation path without nondeterministic output. |
| S11 | Concurrency and no global mutable state | Repository parallel work/test model; design | Multiple evaluations may run in parallel (desktop threads, future workers); the engine must be reentrant and `Send + Sync` where appropriate, with no process-wide mutable caches. |
| S12 | Desktop and WebAssembly portability | README "WebAssembly build later"; design | The core must not require external processes, native shared libraries, JIT or OS-specific services unless explicitly isolated in an optional adapter. |
| S13 | Deterministic user-facing integration | Design; future worksheet/parser/render/CLI work | Symbolic commands and values need one canonical representation across parser, renderer, CLI and future GUI/document code. |
| S14 | Licensing and clean-room compliance | README/CONTRIBUTING MIT OR Apache-2.0 and clean-room policy | No proprietary code, rule tables or assets; third-party dependencies must be license-reviewed before use. |

### Facts checked for this RFC

Repository facts were checked against `origin/main` at the time of writing. Third-party
facts were checked on **2026-12-18** via crates.io metadata, `cargo info`/crate contents
and upstream repository/license sources. Versions and licenses below are factual for that
date; build-time, runtime and behavior claims are qualitative estimates unless stated
otherwise. No external code or data assets are included in this RFC.

| Project / crate | Checked facts on 2026-12-18 | Consequence for this RFC |
|---|---|---|
| `symbolica` | crates.io version 3.0.2, Rust `rust-version = "1.96"`; distributed under the **Symbolica Source-Available License 1.0** (a `license-file`, not an OSI license); default features include `integer-gmp`, `float-mpfr`, `mimalloc` and `native_code_generation`. | License and runtime terms do not fit permissive MIT/Apache redistribution without a separate commercial/runtime agreement; default build pulls native C libraries/toolchains and is not a plain pure-Rust WASM-friendly dependency. Verified metadata only; build effort/runtime characteristics are unverified estimates. |
| `symbolica-integrate` | crates.io version 2.0.2, MIT, Rubi-based integration for Symbolica. | MIT only covers the integration layer; it still requires Symbolica and therefore inherits the Symbolica license/runtime problem. |
| `egg` | crates.io version 0.11.0, MIT; last crates.io update 2025-12; offers a `deterministic` feature. | License/Rust fit are good, but it is a generic e-graph library, not a CAS; using it still requires all symbolic semantics, calculus, assumptions and units. |
| `symengine` (Rust crate) | crates.io version 0.2.2, BSD-3-Clause; last crates.io update 2020-05. Wraps the C++ SymEngine library via FFI. | License is compatible, but stale metadata and C++/FFI build burden conflict with pure-Rust, `unsafe_code = "forbid"` workspace ergonomics and WASM goals. |
| `alkahest-cas` | crates.io version 3.15.1, Apache-2.0; last update 2026-11; Rust project with low current adoption (~20 GitHub stars at check). | License fit looks good, but maturity, API, correctness, resource bounds and maintenance are unverified; monitor/research candidate, not a foundation to commit this RFC to. |
| `num-bigint`, `num-rational` | crates.io versions 0.5.1 / 0.4.2, MIT OR Apache-2.0, listed `rust-version = "1.60"` on the latest entries. | Compatible pure-Rust candidate if exact integers beyond `i128` are needed later; not added by this RFC. |
| Axiom | Upstream Axiom is a Lisp-hosted CAS re-released under a Modified BSD license (upstream/Wikipedia check); the Mathcad product context is only a motivation for compatibility, not a source of code. | External Lisp runtime, process/FFI integration, Windows/native packaging and hard resource bounds; unsuitable as the in-process cross-platform core for this workspace. |
| Maxima | Common Lisp CAS, GPL. | Copyleft license and Lisp runtime/process integration are poor fits for a permissively licensed, portable Rust library; rejected as runtime dependency. |
| GiNaC | C++ CAS library, GPL (verified via project/GitHub license data). | GPL linking is incompatible with distributing a combined MIT/Apache binary on permissive terms; C++ FFI and no WASM path are additional blockers. |
| SymPy | Python library, BSD-3-Clause. | License-compatible, but Python runtime, startup/interop cost and WASM packaging are unsuitable for core runtime; useful only as an offline test oracle. |
| Rubi rule collections | Public repositories such as `RuleBasedIntegration/Rubi-5` and `sympy/sympy_rubi` carry MIT licenses (GitHub API check). | Individual rule table provenance and translation would still need review; any use is deferred to a later explicit decision. |

## Goals / non-goals

### Goals

- Pick **one** symbolic architecture for Mathcrab with a clean, documented boundary and
  explicit reasons for rejecting the alternatives.
- Preserve the workspace constraints: MIT OR Apache-2.0 compatibility, pure Rust with
  `unsafe_code = "forbid"`, MSRV 1.96, deterministic output, bounded resources, no global
  mutable state, and a credible path to desktop and future WebAssembly builds.
- Define canonical symbolic representation, exactness rules, assumptions/domains, units
  interaction, canonical parsing/rendering round-trip, error model and test vectors.
- Stage delivery so an initial bounded engine can ship without pretending to be a full
  CAS, while leaving an honest path for harder operations later.
- Keep existing `Value`, `Expr`, parser grammar, renderer and CLI behavior unchanged in
  the first phases; integration is additive and feature/opt-in gated where needed.
- Produce a concrete requirements checklist and follow-up work-package breakdown.

### Non-goals

- Implementing any symbolic code, adding dependencies, changing Cargo manifests or
  modifying crate code in this RFC work package.
- Full CAS parity: general Risch integration, arbitrary Gröbner bases, differential
  equations, symbolic matrix/vector calculus, optimisation or ODE solve blocks.
- General systems of equations or solve blocks; Phase 0-3 cover one equation in one
  target symbol, with systems deferred.
- Symbolic treatment of affine temperature points or fractional physical dimensions
  beyond what `mathcrab-units::Dimension` can represent.
- Adding external processes, native FFI libraries, dynamic code generation or JIT to
  core Mathcrab.
- Committing to Rubi rules, Symbolica, Alkahest or any external CAS adapter before the
  native engine's coverage gaps are measured.
- Changing worksheet/file format, GUI design, numeric `f64` semantics or RFC 0001's
  existing `Value` contract in this RFC.

## Proposal

### 1. Decision in one paragraph

**Adopt a staged native Rust symbolic engine:** a bounded directed rewrite engine on top
of a canonical exact rational/multivariate polynomial core, exposed through one canonical
`SymbolicExpr` boundary in a new leaf crate `mathcrab-symbolic`. Build the boundary,
canonicalization, exact arithmetic, assumptions, units checks, parser/printer round-trip
and resource limits first; then add algebraic simplification, a bounded calculus/equation
subset, and finally opt-in parser/render/CLI/core adapters. **Do not embed or require
Axiom, Maxima, GiNaC, SymPy, Symbolica or any other external CAS** in the initial engine;
do not make `egg` or an external-CAS adapter part of the first implementation. Preserve
the option to add an internal e-graph optimization or a separately licensed, feature-gated
external backend later only after evidence shows the native engine's coverage is
insufficient.

This is the **native rewrite + polynomial/rational core** option (Option A below). It is
not an e-graph-first hybrid (Option E) and not an external CAS wrapper.

### 2. Crate boundary and dependency direction

Introduce a new workspace crate `crates/mathcrab-symbolic` that owns all symbolic data
types and algorithms:

```text
mathcrab-units
     ▲
mathcrab-symbolic          (new leaf crate: no core/parser/render dependencies)
     ▲            ▲               ▲
mathcrab-core  mathcrab-parser  mathcrab-render  (later adapters only)
                 ▲               ▲
            mathcrab-cli  mathcrab-document / future mathcrab-app
```

- **Phase 0-1 dependency rule:** `mathcrab-symbolic` depends only on
  `mathcrab-units` (for `Dimension`, unit lookup and later exact-scale metadata). It is
  pure Rust, has no process/file/network APIs, and owns its own error and limit types.
- `mathcrab-core` does **not** depend on `mathcrab-symbolic` in Phase 0-3 unless the
  optional numeric-bridge adapter is enabled in a later coordinated PR. `mathcrab-core`
  remains the owner of numeric evaluation and `Value`.
- `mathcrab-parser` may depend on `mathcrab-symbolic` for a new additive
  `parse_symbolic_command` entry point; existing `parse_statement` and `Expr` are
  untouched.
- `mathcrab-render` may depend on `mathcrab-symbolic` for a new additive
  `render_symbolic` layout entry point; existing layout types and `to_text` stay
  source-compatible.
- `mathcrab-cli` may depend on `mathcrab-symbolic` for an opt-in `--symbolic`/subcommand
  mode; default numeric evaluation and output remain unchanged.
- `mathcrab-document` and `mathcrab-app` are not changed by this RFC; future integration
  needs its own format/AST decision (RFC 0002 extension or follow-up RFC).
- No dependency cycle is allowed: `mathcrab-symbolic` must never depend on
  `mathcrab-core`, `mathcrab-parser`, `mathcrab-render`, `mathcrab-document`,
  `mathcrab-cli` or `mathcrab-app`.

Proposed internal module layout (names guide later WPs, not fixed public paths yet):

| Module | Responsibility |
|---|---|
| `expr` | `SymbolicExpr`, symbols, constants, functions, quantities, canonical ordering/hash invariants |
| `exact` | bounded exact integers/rationals and overflow checks |
| `assume` | `AssumptionSet`, `Domain`, domain/sign/nonzero/dimension guards, contradictions |
| `poly` | sparse multivariate polynomials over exact rationals and rational functions |
| `rewrite` | deterministic bounded rewrite driver, rule trait, built-in rule tables, conditions |
| `calculus` | differentiation, integration subset, series, limits |
| `solve` | equation normalization and single-variable solving subset |
| `parse` / `render` | canonical text grammar, parser and deterministic printer |
| `numeric` | backend-neutral exact-to-float bridge trait and conversion rules |
| `limits` / `error` | budgets, cancellation, structured errors |
| `units_bridge` | `mathcrab-units` lookup/dimension validation and approximate/exact scale tagging |

### 3. Canonical representation

The canonical AST is an owned, immutable-value tree (cheaply cloneable through `Arc`
where profiling shows benefit). The following is a **design sketch only**; no code is
added by this RFC. Every public type must implement `Debug` and preserve the invariants
below before any integration PR.

```rust
//! Design sketch for `mathcrab-symbolic::expr` — illustrative, not compiled here.

use std::collections::BTreeMap;
use std::sync::Arc;

use mathcrab_units::Dimension;

/// A symbolic variable or function name.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Symbol(Arc<str>);

/// Bounded exact integer backing (opaque to callers).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ExactInt(i128);

/// Canonical exact rational: denominator > 0, gcd(numerator, denominator) == 1.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ExactRational {
    numerator: ExactInt,
    denominator: ExactInt,
}

/// Canonical approximate binary64 bits: NaN, infinities and -0.0 are rejected.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ApproxF64(u64);

/// Exact constants recognised by the symbolic layer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Constant {
    Pi,
    E,
    ImaginaryUnit,
}

/// Built-in mathematical functions with fixed arity and branch semantics.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum BuiltinFunction {
    Sin,
    Cos,
    Tan,
    Cot,
    Sec,
    Csc,
    Asin,
    Acos,
    Atan,
    Atan2,
    Sinh,
    Cosh,
    Tanh,
    Asinh,
    Acosh,
    Atanh,
    Exp,
    Ln,
    Log10,
    Log2,
    Sqrt,
    Cbrt,
    Abs,
    Sign,
    Floor,
    Ceil,
}

/// Either a known builtin or an inert named user function.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SymbolicFunction {
    Builtin(BuiltinFunction),
    Named(Symbol),
}

/// Canonical symbolic expression. Ordering is defined by the canonical comparator
/// described in this RFC, not by derived enum discriminant order.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum SymbolicExpr {
    Exact(ExactRational),
    Approx(ApproxF64),
    Symbol(Symbol),
    Constant(Constant),
    Add(Vec<SymbolicExpr>),
    Mul(Vec<SymbolicExpr>),
    Pow {
        base: Box<SymbolicExpr>,
        exponent: Box<SymbolicExpr>,
    },
    Call {
        function: SymbolicFunction,
        args: Vec<SymbolicExpr>,
    },
    Quantity {
        magnitude: Box<SymbolicExpr>,
        dimension: Dimension,
    },
}

/// Symbolic equation: both sides are canonical expressions.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Equation {
    pub lhs: SymbolicExpr,
    pub rhs: SymbolicExpr,
}

/// Domain assumptions (default is complex so rules never assume realness silently).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub enum Domain {
    #[default]
    Complex,
    Real,
    Integer,
}

/// Sign assumptions are separate from the algebraic domain.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub enum Sign {
    #[default]
    Unknown,
    Positive,
    Negative,
    Zero,
    NonNegative,
    NonPositive,
}

/// Assumptions attached to one symbol in a `SymbolicContext`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SymbolAssumptions {
    pub domain: Domain,
    pub sign: Sign,
    pub nonzero: bool,
    pub dimension: Option<Dimension>,
}

/// Context-owned, explicitly passed assumption table.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct AssumptionSet {
    entries: BTreeMap<Symbol, SymbolAssumptions>,
}

/// Side conditions emitted by simplification/solving/calculus.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Condition {
    NonZero(SymbolicExpr),
    Positive(SymbolicExpr),
    Real(SymbolicExpr),
    Integer(SymbolicExpr),
    NotEqual {
        lhs: SymbolicExpr,
        rhs: SymbolicExpr,
    },
}

/// Result of a simplification request; conditions are never discarded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Simplification {
    pub expr: SymbolicExpr,
    pub conditions: Vec<Condition>,
}
```

Supporting API sketches for configuration, solving and limit/series results:

```rust
//! Design sketch for `mathcrab-symbolic` public operations — illustrative, not compiled here.

use std::sync::Arc;

use crate::expr::{AssumptionSet, Equation, ExactRational, Symbol, SymbolicExpr};

/// A cancellation flag shared with callers; `NoCancel` is always false.
pub trait CancelFlag: Send + Sync {
    fn is_cancelled(&self) -> bool;
}

/// Default non-cancellable flag.
#[derive(Debug, Clone, Copy, Default)]
pub struct NoCancel;

impl CancelFlag for NoCancel {
    fn is_cancelled(&self) -> bool {
        false
    }
}

/// Names of budgets reported in errors. Kept small and stable for diagnostics.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LimitKind {
    InputBytes,
    Nodes,
    Depth,
    RewriteSteps,
    Terms,
    IntegerBits,
    SeriesOrder,
    SolveDegree,
    DerivativeOrder,
}

/// Deterministic operation budgets. Defaults are normative for new contexts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    pub max_input_bytes: usize,
    pub max_nodes: usize,
    pub max_depth: usize,
    pub max_rewrite_steps: usize,
    pub max_terms: usize,
    pub max_integer_bits: u32,
    pub max_series_order: u32,
    pub max_solve_degree: u32,
    pub max_derivative_order: u32,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_input_bytes: 65_536,
            max_nodes: 100_000,
            max_depth: 256,
            max_rewrite_steps: 10_000,
            max_terms: 10_000,
            max_integer_bits: 127,
            max_series_order: 64,
            max_solve_degree: 16,
            max_derivative_order: 16,
        }
    }
}

/// Domain-level failure (distinct from unsupported operations and resource limits).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DomainError {
    DivisionByZero,
    DimensionMismatch {
        expected: mathcrab_units::Dimension,
        found: mathcrab_units::Dimension,
    },
    NonScalarExponent,
    DimensionOverflow,
    AffineQuantityNotSupported,
    FunctionDomain {
        function: crate::expr::BuiltinFunction,
    },
    NonFiniteApprox,
}

/// Structured symbolic error. No operation returns a partial or stale result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SymbolicError {
    Parse {
        position: usize,
        message: String,
    },
    InvalidInput {
        message: String,
    },
    Unsupported {
        operation: &'static str,
        reason: String,
    },
    Domain(DomainError),
    LimitExceeded {
        kind: LimitKind,
        observed: u64,
        allowed: u64,
    },
    Overflow {
        what: &'static str,
    },
    AssumptionConflict {
        symbol: Symbol,
        reason: String,
    },
    NumericBridge {
        message: String,
    },
    Cancelled,
}

/// One root of a solved equation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Solution {
    pub value: SymbolicExpr,
    pub multiplicity: u32,
    pub conditions: Vec<Condition>,
}

/// Result of solving one equation in one variable.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SolveResult {
    Solutions {
        roots: Vec<Solution>,
        conditions: Vec<Condition>,
        /// Present when some factor/domain could not be solved completely.
        residual: Option<SymbolicExpr>,
    },
    NoSolution,
    Identity {
        conditions: Vec<Condition>,
    },
}

/// Direction for a limit request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LimitDirection {
    Both,
    Left,
    Right,
}

/// Result of a limit request; unknown cases return `Unsupported` as an error.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LimitResult {
    Finite(SymbolicExpr),
    PositiveInfinity,
    NegativeInfinity,
    ComplexInfinity,
    DoesNotExist,
}

/// Truncated series around a point, rendered as `polynomial + O(variable^order)`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeriesResult {
    pub polynomial: SymbolicExpr,
    pub variable: Symbol,
    pub order: u32,
}

/// Symbolic evaluation context: assumptions + limits, no global mutable state.
#[derive(Debug, Clone)]
pub struct SymbolicContext {
    assumptions: AssumptionSet,
    limits: Limits,
}

impl SymbolicContext {
    pub fn new(limits: Limits) -> Self {
        Self {
            assumptions: AssumptionSet::default(),
            limits,
        }
    }

    pub fn with_assumptions(assumptions: AssumptionSet, limits: Limits) -> Self {
        Self {
            assumptions,
            limits,
        }
    }

    pub fn assumptions(&self) -> &AssumptionSet {
        &self.assumptions
    }

    pub fn limits(&self) -> &Limits {
        &self.limits
    }
}

/// The operation surface implemented by `SymbolicContext` in the staged WPs.
/// Signatures are the design contract; this RFC ships no implementation.
pub trait SymbolicOps {
    fn simplify(
        &self,
        expr: &SymbolicExpr,
        cancel: &dyn CancelFlag,
    ) -> Result<Simplification, SymbolicError>;

    fn expand(
        &self,
        expr: &SymbolicExpr,
        cancel: &dyn CancelFlag,
    ) -> Result<SymbolicExpr, SymbolicError>;

    fn solve(
        &self,
        equation: &Equation,
        variable: &Symbol,
        cancel: &dyn CancelFlag,
    ) -> Result<SolveResult, SymbolicError>;

    fn differentiate(
        &self,
        expr: &SymbolicExpr,
        variable: &Symbol,
        order: u32,
        cancel: &dyn CancelFlag,
    ) -> Result<SymbolicExpr, SymbolicError>;

    fn integrate(
        &self,
        expr: &SymbolicExpr,
        variable: &Symbol,
        lower: Option<&SymbolicExpr>,
        upper: Option<&SymbolicExpr>,
        cancel: &dyn CancelFlag,
    ) -> Result<SymbolicExpr, SymbolicError>;

    fn series(
        &self,
        expr: &SymbolicExpr,
        variable: &Symbol,
        point: &SymbolicExpr,
        order: u32,
        cancel: &dyn CancelFlag,
    ) -> Result<SeriesResult, SymbolicError>;

    fn limit(
        &self,
        expr: &SymbolicExpr,
        variable: &Symbol,
        point: &SymbolicExpr,
        direction: LimitDirection,
        cancel: &dyn CancelFlag,
    ) -> Result<LimitResult, SymbolicError>;
}

/// Exact-to-float bridge boundary implemented by the numeric integration layer.
pub trait NumericBackend {
    type Value;
    type Error;

    fn exact(&mut self, value: ExactRational) -> Result<Self::Value, Self::Error>;
    fn approx(&mut self, value: f64) -> Result<Self::Value, Self::Error>;
    fn constant(&mut self, constant: crate::expr::Constant) -> Result<Self::Value, Self::Error>;
    fn symbol(&mut self, symbol: &Symbol) -> Result<Self::Value, Self::Error>;
    fn add(&mut self, lhs: Self::Value, rhs: Self::Value) -> Result<Self::Value, Self::Error>;
    fn sub(&mut self, lhs: Self::Value, rhs: Self::Value) -> Result<Self::Value, Self::Error>;
    fn mul(&mut self, lhs: Self::Value, rhs: Self::Value) -> Result<Self::Value, Self::Error>;
    fn div(&mut self, lhs: Self::Value, rhs: Self::Value) -> Result<Self::Value, Self::Error>;
    fn pow(&mut self, base: Self::Value, exponent: Self::Value) -> Result<Self::Value, Self::Error>;
    fn call(
        &mut self,
        function: &crate::expr::SymbolicFunction,
        args: Vec<Self::Value>,
    ) -> Result<Self::Value, Self::Error>;
}

/// Result of parsing a symbolic command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SymbolicCommand {
    Simplify(SymbolicExpr),
    Expand(SymbolicExpr),
    Factor(SymbolicExpr),
    Solve {
        equation: Equation,
        variable: Symbol,
    },
    Differentiate {
        expr: SymbolicExpr,
        variable: Symbol,
        order: u32,
    },
    Integrate {
        expr: SymbolicExpr,
        variable: Symbol,
        lower: Option<SymbolicExpr>,
        upper: Option<SymbolicExpr>,
    },
    Series {
        expr: SymbolicExpr,
        variable: Symbol,
        point: SymbolicExpr,
        order: u32,
    },
    Limit {
        expr: SymbolicExpr,
        variable: Symbol,
        point: SymbolicExpr,
        direction: LimitDirection,
    },
}

/// Symbolic-specific input error; adapters in parser/CLI wrap this into their own errors.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseFailure {
    pub position: usize,
    pub message: String,
}
```

The types above are design signatures only; this RFC ships no implementation. The
normative content is the type shape, invariants and semantics below. Implementation
status will be tracked by the follow-up WPs; no stub with `Unsupported` for a shipped
feature is acceptable in code.

#### Canonical invariants

Every `SymbolicExpr` visible at a public API boundary satisfies these invariants:

1. **Exact numbers:** `ExactRational` is always reduced with `denominator > 0` and
   `gcd(|numerator|, denominator) == 1`; an integer has denominator `1`; zero is
   normalized to `0/1`. Construction from `ExactInt`/`ExactRational` returns an
   `Overflow`/`LimitExceeded` error rather than wrapping.
2. **Approximate numbers:** `ApproxF64` stores the canonical IEEE-754 binary64 bits.
   NaN, `+inf`, `-inf` and `-0.0` are rejected at construction; `-0.0` is canonicalized to
   `+0.0` before encoding. Approximate formatting never uses platform locale.
3. **Flattened sums/products:** `Add` and `Mul` have at least two children, never nested
   `Add` inside `Add` or `Mul` inside `Mul`; children are sorted by the canonical total
   order; zero/one identities are removed; exact like terms are combined. There is no
   `Sub` or `Div` variant: subtraction is addition with a negated term, division is a
   power with a negative exponent or an explicit rational function after polynomial
   normalization.
4. **Powers:** `Pow` has canonical base/exponent; `Pow(x, 1)` normalizes to `x`;
   integer powers of exact rationals are folded while within limits; `Pow(x, 0)` reduces
   to `1` only when `NonZero(x)` is known or emitted as a recorded condition (see
   assumptions/rules). `0^negative`, `0^0` and non-finite exponents return a structured
   domain error when evaluated or are left inert until assumptions/numeric evaluation
   resolve them; they are never silently mapped to a finite value.
5. **Functions:** `Call` keeps argument order (functions are not treated as symmetric
   unless a rule proves it); builtin arity is validated at construction/parse time;
   unknown user functions are inert `Named` calls and are not differentiated/integrated
   until a definition is supplied.
6. **Quantities:** `Quantity { magnitude, dimension }` requires
   `dimension != Dimension::DIMENSIONLESS`; dimensionless quantities collapse to their
   magnitude. `magnitude` is a dimensionless scalar expression in canonical SI base
   units. Dimension exponents are `i8` (the current `mathcrab-units::Dimension` type);
   overflow is a `DomainError::DimensionOverflow`, never wrapping.
7. **Conditions:** `conditions` vectors are sorted, deduplicated and rendered in the same
   canonical order as expressions. No operation drops conditions silently; callers that
   ignore them do so explicitly.
8. **Canonical ordering:** ordering is a total order over canonical forms: exact numbers
   first by numeric value, then exact rationals/approx by defined canonical key, then
   constants, symbols in UTF-8 byte order, powers/calls by structure, and quantities by
   dimension tuple then magnitude. Ordering is computed from values, not hash values or
   allocation addresses; `HashMap` iteration is never used for canonical output.
9. **Hashing:** `Hash` is derived only on canonical fields and never exposed as a stable
   serialized identifier. Equal canonical expressions hash equally; canonical equality is
   structural equality on normalized nodes. Stable persistence IDs, if ever needed, need
   a separately specified hash format.

#### Exactness rules

- **Exact by default from symbolic text:** decimal and scientific literals parsed by the
  symbolic parser are converted from their lexeme to exact rationals (`0.1` becomes
  `1/10`, `1.5e-3` becomes `3/2000`), not through `f64`. This is the only way `0.1 + 0.2`
  can simplify to `3/10` in exact symbolic mode.
- **Existing AST literals are approximate unless proven exact:** lifting
  `Expr::Number(f64)` from the numeric AST into symbolic form produces
  `SymbolicExpr::Approx` (canonical bits), because the original decimal lexeme has
  already been converted to `f64`. Lifting is lossless in IEEE-754 value but does not
  claim decimal exactness. A symbolic parser or explicit `ExactRational` constructor is
  required to create exact values.
- **No downgrade:** exact expressions stay exact until an operation requires an
  approximate value (unit scale without exact metadata, numeric bridge evaluation,
  approximate input). Approximate values never become exact through simplification;
  `Approx(a) + Approx(b)` either remains symbolic or folds with deterministic `f64`
  semantics to an `Approx` result, never to an exact rational.
- **Mixed exact/approximate:** if any operand of constant folding is approximate, the
  folded result is approximate; exact subexpressions are preserved as exact elsewhere in
  the tree.
- **Symbolic constants:** `Pi`, `E` and `ImaginaryUnit` are exact named constants.
  `to_numeric` evaluates them with the same `f64` constants as `mathcrab-core` (when the
  adapter is implemented); simplification may use exact identities such as
  `ImaginaryUnit^2 = -1` and known exact trig values.

### 4. Assumptions and domains

Assumptions are explicit context state, never hidden on a symbol or in a global cache.
The default domain for a free symbol is **Complex**, matching the existing `Number`
model (`Real(f64)`/`Complex(f64)`) and avoiding optimistic real-only identities. Built-in
constants have fixed knowledge: `Pi` and `E` are positive real; `ImaginaryUnit` is
non-real and nonzero.

- **Constructors:** `SymbolicContext::assume` adds or strengthens assumptions;
  contradictions (for example `Positive` plus `Negative`, `Real` plus nonzero `Zero`,
  `Integer` plus `dimension = Length`, or a conflicting dimension declaration) return
  `AssumptionConflict` and leave the context unchanged.
- **Implication closure:** `Positive`/`Negative` imply real and nonzero;
  `NonNegative`/`NonPositive` imply real; `Integer` implies real; `Zero` implies
  non-negative and non-positive and contradicts `NonZero`; `NonZero` with `Real` allows
  cancellation and `x^0 -> 1` with a recorded condition if cancellation was performed
  without proving it from assumptions.
- **Domain guard API:** internal rules call queries such as `is_real(expr)`,
  `is_positive(expr)`, `is_nonzero(expr)`, `is_integer(expr)` and `dimension_of(expr)`.
  A rule fires unconditionally only when the guard is provable from the context;
  otherwise it either does not fire or emits a `Condition`.
- **Conditions on results:** simplification/calculus/solving return side conditions when
  a transformation is valid only under a condition. Example: `(x^2 - 1)/(x - 1)`
  simplifies to `x + 1` with `Condition::NotEqual { lhs: x, rhs: 1 }`; with an assumption
  `x != 1` the condition is discharged and omitted. Conditions are never silently
  discarded.
- **Dimension assumptions:** an explicit `dimension: Some(dim)` declares a symbol as a
  dimensioned quantity. On entry to canonicalization such a symbol is rewritten to
  `Quantity { magnitude: Symbol(name), dimension: dim }` so the canonical tree carries
  the dimension explicitly. A symbol without a dimension declaration is treated as
  dimensionless for arithmetic checks.
- **Branch policy:** default complex arithmetic uses principal branches for `sqrt`,
  `ln`, `log` and non-integer powers. Real/positive assumptions unlock real identities
  such as `sqrt(x^2) -> abs(x)` (real) and `sqrt(x)^2 -> x` (non-negative or positive,
  with the relevant conditions recorded). No branch-cut rule may be applied silently.
- **No assumptions from float sampling:** numeric probing during tests or simplification
  never creates an assumption or proves a sign.

### 5. Rewrite engine and rule set

Simplification has two layers:

1. **Canonicalization (always, terminating):** flatten/sort `Add`/`Mul`, combine exact
   like terms and coefficients, reduce exact rationals, normalize powers and quantities,
   collapse trivial identities, sort/deduplicate conditions. Canonicalization is
   deterministic and idempotent: `normalize(normalize(e)) == normalize(e)`.
2. **Bounded simplification (rule passes):** a fixed, ordered list of rules that fire
   only when their guards hold. A pass traverses the canonical tree in a fixed
   post-order, applies at most one rule per node per pass in rule-priority order,
   canonicalizes after each successful rule (or deterministic batch), and repeats until
   no rule fires or the `max_rewrite_steps` budget is exhausted. Exceeding the budget is
   `LimitExceeded { kind: RewriteSteps, .. }`, not a partially simplified result.

Rule representation is a small trait implemented by static, immutable built-in rule
values; rules are registered in a fixed array or context-owned `Vec`, never in a global
mutable registry:

```rust
//! Design sketch for `mathcrab-symbolic::rewrite` — illustrative, not compiled here.

use crate::expr::SymbolicExpr;
use crate::expr::Condition;

/// Result of one rule application.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RewriteResult {
    pub expr: SymbolicExpr,
    pub conditions: Vec<Condition>,
}

/// Context passed to rule guards and callbacks (no interior mutability).
pub struct RuleContext<'a> {
    pub assumptions: &'a crate::expr::AssumptionSet,
    pub remaining_steps: &'a mut usize,
}

/// A deterministic rewrite rule. `id` is stable and used for ordering/diagnostics.
pub trait RewriteRule: Send + Sync {
    fn id(&self) -> &'static str;
    fn apply(
        &self,
        expr: &SymbolicExpr,
        context: &mut RuleContext<'_>,
    ) -> Result<Option<RewriteResult>, crate::error::SymbolicError>;
}
```

Rules are grouped and ordered by priority; within a node, the first rule that returns
`Some` wins, so adding a rule cannot change earlier rule ordering silently. Required
rule families for the staged engine:

- **Exact arithmetic and like terms:** fold exact rationals, collect like terms,
  distribute numeric coefficients over sums when expanding; combine exact powers with
  integer exponents; remove additive/multiplicative identities; normalize sign.
- **Polynomials/rational functions:** convert expressions that are polynomial or
  rational over exact rationals to the canonical polynomial/rational representation;
  cancel polynomial gcd factors only with a `NonZero` condition (or proof from
  assumptions); normalize denominator sign and leading coefficient; `factor` and
  `expand` are explicit commands with their own budget, not default simplification.
- **Radicals and integer powers:** simplify rational square factors in radicands
  (e.g. `sqrt(12) -> 2*sqrt(3)`), combine like radicals with the same canonical radicand,
  rationalize simple denominators only when requested or valid, handle `sqrt(a^2)` under
  real/positive assumptions, and keep fractional/negative powers in canonical form when
  branch conditions are not provable.
- **Exponential/logarithmic:** `exp(0) -> 1`, `ln(1) -> 0`, `ln(e) -> 1`,
  `log` base conversion, and `exp(ln(x)) -> x`/`ln(exp(x)) -> x` only with the branch
  conditions for the chosen domain; never apply real log product rules to complex-unknown
  arguments.
- **Trigonometric/hyperbolic:** parity (`sin(-x) -> -sin(x)`, `cos(-x) -> cos(x)`),
  periodic/special values for multiples of rational multiples of `pi` from a finite
  table, Pythagorean identities such as `sin(x)^2 + cos(x)^2 -> 1` (valid for complex
  arguments), and inverse-function simplifications only in their principal domain.
- **Assumptions-driven cancellation:** `(x - 1)/(x - 1) -> 1` with
  `Condition::NonZero(x - 1)`; `x/x -> 1` with `Condition::NonZero(x)`;
  `x^0 -> 1` with `Condition::NonZero(x)`. If a caller supplies a matching assumption,
  the condition is discharged.
- **Explicitly out of Phase 1:** general trigonometric equation solving, Risch
  integration, arbitrary simplification heuristics, rule search with backtracking and
  rewriting that introduces new symbols/constants without documenting them.

Every rule must be:
- **sound under its guards** (including branch cuts and domains);
- **deterministic** (no randomness, wall-clock choice or hash-order dependence);
- **terminating-oriented**: either strictly canonicalizes or consumes budget, with
  expansion/factorization isolated behind explicit commands;
- **tested** with positive, no-fire and condition-emitting vectors, including a
  test that repeated application reaches a fixed point or a limit error.

### 6. Canonical polynomial/rational core

Polynomials are the workhorse for exact simplification, expansion, factoring and
equation solving. The core uses sparse multivariate polynomials over `ExactRational`:

- **Monomial key:** a sorted map/vector pairing `Symbol` (or symbol index assigned in
  canonical symbol order) with non-negative integer exponent; total degree and term
  count bounded by `max_terms` and the degree limits.
- **Polynomial representation:** `BTreeMap<Monomial, ExactRational>` in canonical
  monomial order (graded lexicographic with a documented tie-break) so serialization and
  rendering are deterministic.
- **Rational functions:** `RationalFunction { numerator: Poly, denominator: Poly }`
  with nonzero denominator, canonical leading-coefficient normalization and gcd
  cancellation where available; polynomial division checks zero divisors and emits
  domain errors/conditions rather than wrapping.
- **Algorithms in scope:** add, subtract, multiply, exact scalar division, integer
  power, polynomial evaluation, univariate rational-root search, common monomial factor,
  univariate square-free factorization (bounded), simple quadratic factorization over
  exact rationals/radicals where needed for solving. Multivariate factorization,
  Gröbner bases and general gcd beyond the implemented subset return `Unsupported` when
  requested, never an unverified partial factorization.
- **Conversion boundary:** expressions that can be mapped losslessly into a polynomial
  or rational function are canonicalized there and converted back to `SymbolicExpr` only
  at the boundary; no second expression representation leaks into core APIs.
- **Limits:** `max_terms`, `max_integer_bits`, `max_solve_degree` and `max_rewrite_steps`
  are checked during polynomial operations; hitting a limit returns the structured
  limit/overflow error and does not return a truncated polynomial as if complete.

### 7. Calculus, solving, series and limits scope

These operations return precise results or `SymbolicError::Unsupported`; they never
guess numerically and present the guess as exact. Phase 2 is intentionally a strict
subset; coverage limits are part of the contract.

- **Differentiation:** derivatives with respect to a dimensionless free symbol,
  including sums, products, quotients, integer/rational powers, exponentials, logs,
  trig/hyperbolic and inverse functions with standard derivative rules, plus chain rule.
  Higher-order derivatives are repeated bounded differentiation (`order <=
  max_derivative_order`). Differentiating an inert `Named` function, an unknown constant
  or a dimensioned variable returns `Unsupported` with the reason. Partial derivatives
  are differentiated with respect to the named symbol; multivariate mixed partial
  notation is deferred.
- **Integration:** `integrate(expr, x)` returns an antiderivative expression (the
  arbitrary constant is omitted; see Open Question Q5) and `integrate(expr, x, a, b)`
  returns a definite result. Phase 2 covers exact polynomials, power rules with the
  `n != -1` condition, sums with linearity, `1/x -> ln(abs(x))` with domain conditions,
  simple exponential/trig/hyperbolic forms with linear inner arguments, and table
  substitutions such as `f(ax+b)` for supported `f`. Integration by parts, partial
  fractions, trigonometric substitution, special functions and general Risch/table
  integration return `Unsupported` rather than an unverified antiderivative. Definite
  integration requiring continuity/endpoint analysis emits conditions or returns
  `Unsupported` when it cannot establish them.
- **Series:** `series(expr, x, point, order)` computes a truncated Taylor/Laurent-style
  expansion only for functions whose derivative table is available and whose expansion
  rules exist (polynomials, exp, sin, cos, sinh, cosh, rational functions with invertible
  denominator at the point, and simple `log(1+x)`/`(1+x)^a` forms). `SeriesResult`
  contains the polynomial part plus `O(x^order)` metadata; unsupported or non-analytic
  points return `Unsupported`/`Domain` errors.
- **Limits:** `limit(expr, x, point, direction)` first attempts exact substitution; on an
  indeterminate form it may apply bounded algebraic cancellation/factorization and a
  fixed list of exact standard limits (for example `sin(x)/x -> 1` at `0`, simple
  rational-function degree rules and one-sided infinities). Unknown forms, oscillation
  and essential singularities return `Unsupported` or `LimitResult::DoesNotExist` only
  when provable; no numerical interpolation is used to assert a limit.
- **Equation solving:** `solve(eq, variable)` normalizes `lhs - rhs` to a rational
  expression, checks domains (`denominator != 0`, function domains), and applies in
  order: trivial identity/contradiction detection; exact linear isolation with
  `a != 0` condition; exact quadratic formula (assumption-aware real vs complex roots);
  polynomial factoring over exact rationals with rational-root/quadratic solving for
  bounded degree; and simple substitutions when the equation is linear in an inner
  expression. Return `SolveResult::Solutions { roots, conditions, residual }` with
  `residual: Some(...)` whenever any factor could not be solved completely, so callers
  can display "partial" rather than assume completeness. Systems, inequalities,
  transcendental equations (beyond explicit supported patterns) and solve blocks return
  `Unsupported` in this RFC's scope.
- **No silent fallback:** if a symbolic request is unsupported, the caller gets a
  structured `Unsupported` result/error; the high-level worksheet/CLI may then offer an
  explicit numeric fallback as a separate action, never as a disguised symbolic result.

### 8. Units-aware symbolic values

Units are a first-class constraint, not a post-processing decoration. The symbolic layer
uses `mathcrab-units::Dimension` (seven `i8` exponents) and `lookup_unit_info`; it does
not duplicate the unit table.

- **Representation:** a dimensioned symbolic value is
  `SymbolicExpr::Quantity { magnitude, dimension }`, where `magnitude` is a dimensionless
  canonical scalar expression in SI base units and `dimension` is non-dimensionless.
  Display-unit choice (`m` vs `ft`, `Ω` vs `V/A`) is presentation metadata carried by
  the render/bridge layer, validated against `mathcrab-units`; it is not semantic
  equality of the canonical expression.
- **Arithmetic rules:**
  - addition/subtraction/comparison require identical dimensions (after exact or
    approximate scale conversion), otherwise `DomainError::DimensionMismatch`;
  - multiplication/division add/subtract dimension exponents with checked `i8`
    arithmetic (`DimensionOverflow` on overflow);
  - powers of a dimensioned quantity require an exact integer exponent; non-integer
    exponents are allowed only for `sqrt`/root operations when every dimension exponent
    is divisible by the root index (matching the numeric evaluator's dimensional
    contract); otherwise `NonScalarExponent`;
  - arguments to `sin`, `cos`, `tan`, `exp`, `ln`, logs, inverse trig, etc. must be
    dimensionless; `abs` preserves dimension; inverse trig on dimensionless results
    returns dimensionless numeric/angle semantics matching core's existing angle model;
  - affine temperature points (`°C`, `°F`) are rejected with
    `DomainError::AffineQuantityNotSupported` in symbolic algebra; absolute
    temperature differences using scale-only Kelvin/Rankine-style quantities follow the
    normal dimension rules. Conversion of display units is a numeric/presentation
    operation, not a symbolic rewrite.
- **Exactness of unit scale:** `mathcrab-units` presently exposes `f64` scale/offset
  data. Symbolic conversion of a non-SI unit using an `f64` factor is tagged `Approx` and
  preserved as such; no decimal unit conversion is presented as exact unless the units
  table provides an exact rational scale. A follow-up units extension may expose exact
  rational scale metadata for decimal-defined units; this RFC does not change
  `mathcrab-units` and treats such metadata as an optional Phase 3 improvement (Open
  Question Q7).
- **Calculus with units:** differentiation/integration variables in Phase 2 are
  dimensionless symbols. A dimensioned expression may be differentiated/integrated with
  respect to a dimensionless symbol, preserving its outer dimension; differentiating
  with respect to a dimensioned quantity or integrating over a dimensioned variable is
  deferred and returns `Unsupported` rather than guessing unit products.

### 9. Exact-to-float bridge

The symbolic crate stays independent of `mathcrab-core`; conversion to runtime `Value`
happens through a backend trait (see `NumericBackend` sketch) implemented by a later
`mathcrab-core`/CLI adapter. That adapter uses the existing numeric operations and error
semantics so symbolic numeric evaluation cannot diverge from ordinary worksheet
evaluation.

- **Forward (symbolic -> numeric):** evaluate the canonical tree with a supplied
  environment mapping every free symbol to an existing runtime `Value`. Exact rationals
  convert to `Number`/`f64` using the existing `Number::real`/`Number::complex`
  constructors; exact constants map to core's existing constants; quantities pass
  through dimensionless-value evaluation and then reconstruct `QuantityValue` with the
  dimension and optional display unit checked by `QuantityValue::new`. Unbound symbols
  return the existing undefined-variable style error; symbolic errors map to a dedicated
  adapter error then to `ValueError` in core without losing the symbolic reason.
- **Backward (numeric -> symbolic):** lifting `Value::Number` and `Value::Quantity`
  produces `Approx` leaves (never silent exact decimals) plus the stored dimension;
  `Bool`, `String`, arrays, ranges and functions are not lifted into scalar symbolic
  expressions and return a type error. This mirrors "existing AST literals are
  approximate" and keeps round-trips honest.
- **Evaluation order and semantics:** arguments to functions are evaluated using the
  existing numeric builtin definitions/domains (including complex behaviour and
  non-finite rejection); approximate operations follow IEEE-754 semantics but symbolic
  simplification must not assume they are exact. If a symbolic approximation cannot be
  represented as a finite `Number`, the adapter returns `ValueError::NonFiniteResult`
  rather than a symbolic sentinel.
- **Determinism:** bridge evaluation is deterministic and uses no locale, thread-local
  state or random state. A successful numeric bridge returns the same error class for
  invalid input whether invoked from CLI or future GUI; tests compare against direct
  core evaluation on the same numeric inputs.

### 10. Parsing, canonical text and rendering round-trip

The symbolic layer defines one canonical textual form for round-trip and data exchange,
and a separate typesetting renderer consumes the same AST. Existing `mathcrab-parser`
and `mathcrab-render` behavior stays untouched until Phase 3 integration.

**Canonical grammar (sketch; whitespace insignificant except token separation):**

```text
expr       := sum
sum        := product (("+" | "-") product)*
product    := prefix (("*" | "/") prefix)*
prefix     := ("+" | "-")? power
power      := postfix ("^" prefix)?        // right-associative; parentheses required for clarity
postfix    := atom
atom       := rational | approx | symbol | constant | function_call
            | "(" expr ")" | "unit" "(" string ")"
rational   := integer | rational "/" integer   // canonical printer emits reduced p/q
approx     := "approx(" float_literal ")"
constant   := "pi" | "e" | "i"
function_call := function_name "(" [expr ("," expr)*] ")"
equation   := expr "==" expr
command    := "simplify" "(" expr ")"
            | "expand" "(" expr ")"
            | "factor" "(" expr ")"
            | "solve" "(" equation "," symbol ")"
            | "diff" "(" expr "," symbol ["," order] ")"
            | "integrate" "(" expr "," symbol ["," expr "," expr] ")"
            | "series" "(" expr "," symbol "," expr "," order ")"
            | "limit" "(" expr "," symbol "," expr ["," direction] ")"
direction  := "left" | "right" | "both"
```

Canonical text rules:

- Operators use explicit `*`, `/`, `^`; multiplication is never implicit in canonical
  text, avoiding unit/variable name ambiguity and guaranteeing parser round-trip.
- Exact rationals print as `p/q` reduced (integers as `p`); approximate values print as
  `approx(<round-trip decimal>)` parsed with Rust's deterministic shortest round-trip
  conversion and compared by canonical bits. No thousands separators, locale decimal
  comma, `NaN`, `inf` or `-0.0` are emitted.
- Quantities print with an explicit unit literal such as `2*unit("m")` (the canonical
  quantity node has SI magnitude; the unit argument is validation/display metadata);
  the parser accepts quoted unit symbols validated through `mathcrab-units`. A unit
  name is never printed as a bare symbol that could be shadowed by `m := 5`.
- Canonical pretty printer is deterministic and minimal-parenthesis:
  `parse_canonical(render_canonical(e))` canonicalizes to `e` for every valid `e`.
  Parentheses are emitted wherever precedence/associativity would change the parse;
  the printer has a fixed indentation/newline policy for commands and series `O(...)`
  suffix and never emits platform-dependent line endings.
- The parser bounds input bytes by `Limits::max_input_bytes`, reports 1-based byte/char
  position plus message, rejects non-finite/overflow literals, unknown functions,
  malformed unit strings, wrong arity and trailing tokens. It never panics on malformed
  input and never calls numeric evaluation implicitly.
- **Typeset rendering:** `mathcrab-render` consumes `SymbolicExpr` plus presentation
  options (display unit, fraction/radical style) to produce box-layout nodes. The text
  fallback/copy form is the canonical text above; typeset layout tests use golden
  deterministic geometry/glyph boxes already used by the renderer. Rendering never
  reorders commutative terms differently from the canonical AST; any pretty-print
  ordering must be a documented function of canonical keys.
- **Command round-trip:** `parse_command(render_command(c))` yields the same canonical
  command value as `c`; results (solutions, series, limits) have dedicated canonical
  rendering functions with golden vectors, including `O(x^n)` and infinity markers.

### 11. Limits, cancellation and error model

Defaults in the sketch are the normative starting budgets for a new `SymbolicContext`;
implementation WPs may lower/raise defaults only with tests and a documented rationale.
All limits are operation budgets counted deterministically; caller configuration cannot
disable the hard checks for input size/non-finite values.

- **Budget accounting:** node count and depth are checked on parse, expression
  construction/canonicalization and after each rewrite; term count and integer bits are
  checked during rational/polynomial operations; rewrite steps count each rule
  application and canonicalization pass; series order and solve/derivative order are
  checked against their maxima; input bytes are checked before lexing. Counts use
  checked arithmetic; overflowing a counter is itself a limit error.
- **Cancellation:** callers pass a `CancelFlag` (for example backed by an atomic bool);
  long loops check it at deterministic checkpoints and return `SymbolicError::Cancelled`
  with no partial result. Cancellation changes only whether an operation finishes, never
  the value of a successfully completed operation. No wall-clock deadline may influence
  rewrite order or branch selection; if a caller adds a timeout, it maps to cancellation
  externally and remains nondeterministic only in the stop decision.
- **Fail closed:** every public operation returns `Result<_, SymbolicError>` or a result
  enum; no error is represented as an `Undefined`-like symbolic node, and a failed
  operation leaves no mutated context (assumption insertion validates before
  committing). Errors carry stable structured variants and human-readable messages.
- **Recursion safety:** recursive descent in parser/printer/rules checks depth explicitly
  and returns `LimitExceeded { kind: Depth, .. }`; implementation avoids unbounded call
  stacks for attacker-controlled chains (an explicit work stack is preferred for
  canonical traversal and polynomial conversion).
- **Unsupported vs error:** `Unsupported` means the request is well-formed but outside
  the implemented subset; `Domain` means the mathematics/units are invalid; `LimitExceeded`
  means a resource budget refused the work; `Cancelled` means caller cancellation;
  `Parse`/`InvalidInput` mean malformed input. Callers can distinguish these without
  string matching.
- **No panics:** malformed input, huge numbers, deep nesting, divide-by-zero,
  non-finite approximations, dimension overflow, contradictory assumptions and
  cancellation must all return errors; arithmetic code uses checked operations.

### 12. Determinism, concurrency, security and dependency policy

- **No global mutable state:** symbols are value types; assumptions, limits, budgets and
  caches live in explicitly passed context objects; there is no global interner,
  `lazy_static`/`OnceLock` mutable table, thread-local cache or process-wide rule
  registry. Static immutable built-in tables are fine.
- **Thread-safety:** pure data types are `Send + Sync`; context is immutable during an
  operation (assumption changes take `&mut self` or return a new context). Concurrent
  operations on separate contexts must be independent; shared read-only references to
  assumptions/limits are safe.
- **No nondeterministic containers:** canonical traversal and output use sorted
  `BTreeMap`/`Vec`; `HashSet`/`HashMap` may be used only for local membership tests
  where iteration order can never affect behavior or diagnostics. Tests run with varied
  insertion orders and repeated in parallel to catch accidental dependence.
- **Security posture:** symbolic parsing accepts untrusted worksheet text, so input
  length, node count, depth, term count, bit width, rewrite steps and series/solve
  degrees are bounded; no file/network/process/environment access; no dynamic library
  loading or code generation; no `unsafe` in workspace code; no macros or arbitrary user
  code execution. Built-in function registry is closed; `Named` user functions are
  inert unless a caller explicitly supplies a definition mapping.
- **Dependency policy:** this RFC adds none. Future WPs must keep `mathcrab-symbolic`
  pure Rust and dual-license compatible. `num-bigint`/`num-rational` (MIT OR Apache-2.0,
  verified metadata above) are the preferred candidate if exact integers beyond `i128`
  become necessary; that decision requires a future implementation PR with lockfile and
  MSRV review. `unsafe`-bearing FFI bindings, native GMP/MPFR builds, source-available
  CAS code, GPL code and external process dependencies are out of scope for the core
  crate; any later external backend requires a separate RFC, license review, feature
  gate and platform story.

### 13. Integration points and expected evidence

| Layer | Phase 0-1 | Phase 2-3 (additive, opt-in) | Later (separate RFC/WP) |
|---|---|---|---|
| `mathcrab-symbolic` | New leaf crate with canonical types, parser/printer, limits, exact/poly core, rewrite engine, assumptions, tests | Calculus, solving, series/limits subsets, unit checks, numeric bridge trait | Optional internal e-graph/rule expansion or external adapter behind explicit API |
| `mathcrab-units` | Read-only use of `Dimension`, `lookup_unit_info`; no edit | Optional exact-scale metadata extension only if needed for exact unit conversions | Same |
| `mathcrab-core` | No change | Optional numeric adapter implementing `NumericBackend` over existing `Number`/`Quantity`/builtins; no `Value`/`Expr` break | Additive `Value::Symbolic`/AST integration only after API review and compatibility plan |
| `mathcrab-parser` | No change | Additive `parse_symbolic_command` front-end (or delegate to symbolic parser); existing `parse_statement` unchanged | Optional AST symbolic statement/region syntax with follow-up RFC |
| `mathcrab-render` | No change | Additive symbolic layout entry point using existing box-layout model; canonical text fallback | WYSIWYG symbolic templates; worksheet rendering |
| `mathcrab-cli` | No change | `--symbolic`/subcommand mode evaluating canonical commands, deterministic text output and exit codes; existing default path unchanged | Worksheet commands when document supports symbolic regions |
| `mathcrab-document` / `mathcrab-app` | No change | No format change in Phase 3; future GUI can call parser/render/symbolic APIs behind feature gates | Additive `.mcrab` schema/regions for symbolic commands/results after RFC 0002 extension |

**Evidence plan (must pass before each phase gate):**

- **Unit/golden vectors:** hand-curated exact inputs/outputs for every rule, assumption
  guard, unit operation, error variant and canonical text render; golden files are
  plain UTF-8 text in the repository (never proprietary `.mcdx` fixtures or copied
  CAS rule tables).
- **Property vectors (deterministic):** canonicalization idempotence; equality/hash
  consistency for canonical nodes; order-independence under reversed insertion orders;
  parse(render(e)) canonical equivalence; certificate-style algebraic checks where
  possible (for example expand factor product equals original polynomial via exact
  polynomial multiplication); numerical sample checks evaluate original and simplified
  expressions at fixed rational/float sample points with poles excluded, used as a
  regression oracle and not as proof of symbolic identity.
- **Numeric bridge differential tests:** for every pure-number vector, symbolic
  `to_numeric` via the core adapter matches direct `mathcrab-core` evaluation
  (`Value`/error) after mapping errors; unit/quantity tests compare dimensions and
  affine-temperature rejection against RFC 0001 rules.
- **Resource tests:** each `LimitKind` has a test that trips it exactly, confirms the
  structured error, and verifies no partial state; cancellation tests interrupt a long
  rewrite/series loop; malformed/deep/Large-parse inputs fail without panic; exact
  integer overflow is reported.
- **Determinism/concurrency tests:** same operations repeated in parallel threads and
  with shuffled hash-map construction produce identical canonical output; test suite
  runs with default settings and documents thread-safety of contexts.
- **Offline oracle (optional):** SymPy (BSD-3-Clause) may be used offline by a developer
  to cross-check generated expectations, but no Python runtime or generated proprietary
  data is a repository dependency; any fixture is committed as plain reviewed test data.
- **CI/quality gates for future WPs:** `cargo fmt --all --check`, workspace clippy with
  `-D warnings`, workspace tests, docs build for public items, and a dependency/license
  review on any manifest change. This RFC itself only requires markdown cleanliness and
  `git diff --check`.

Concrete test-vector matrix (minimum expectations for implementation WPs):

| Area | Input / context | Expected invariant or result |
|---|---|---|
| Exact decimal parsing | `simplify(0.1 + 0.2)` | Canonical exact `3/10` |
| Approx lifting | existing `Expr::Number(0.1)` lifted | `Approx`; never exact `1/10` without symbolic parser |
| Like terms | `simplify(2*x + 3*x - x)` | `4*x`, conditions empty |
| Identities | `simplify(x + 0)`, `simplify(x*1)`, `simplify(1*x)` | `x` |
| Cancellation guard | `simplify(x/x)` | `1` with `Condition::NonZero(x)`; with `assume(x, nonzero)` no condition |
| Zero power guard | `simplify(x^0)` | `1` with `Condition::NonZero(x)`; never silent unconditional `1` |
| Expand/factor | `expand((x + 1)^2)`; `factor(x^2 - 1)` | Exact polynomial `x^2 + 2*x + 1`; factor `(x - 1)*(x + 1)` (or left product if factoring unavailable; never wrong factors) |
| Radicals | `simplify(sqrt(12))`; `sqrt(x^2)` under Real/Positive | `2*sqrt(3)`; `abs(x)` under Real, `x` under Positive, condition recorded where needed |
| Trig | `sin(pi/6)`, `sin(x)^2 + cos(x)^2` | Exact `1/2`, `1` |
| Log/exp | `ln(exp(0))`, `exp(ln(x))` under Positive | `1`, `x`; complex/default branch keeps conditions conservative |
| Units | `2*unit("m") + 3*unit("ft")`; `2*x` with `dim(x)=Length` | Dimensioned sum with scale exactness tagged per units metadata; `dim(2*x)=Length` becomes `Quantity` |
| Unit errors | `x + 1*unit("m")` with dimensionless `x`; `sqrt(unit("m"))`; `unit("°C")` arithmetic | `DimensionMismatch`; `NonScalarExponent`; `AffineQuantityNotSupported` |
| Solve linear | `solve(2*x + 6 == 0, x)` | `x = -3` |
| Solve quadratic | `solve(x^2 == 4, x)`; `solve(x^2 + 1 == 0, x)` | `-2`, `2`; complex `-i`, `i` (or real-domain empty/conditions per assumptions) |
| Solve incomplete | `solve(x^5 - x + 1 == 0, x)` | `Unsupported` or `Solutions { residual: Some(...) }`; never a silently truncated complete root set |
| Differentiation | `diff(x^3, x)`; `diff(sin(x), x)`; `diff(x^2, x, 2)` | `3*x^2`; `cos(x)`; `2` |
| Integration | `integrate(x^2, x)`; `integrate(1/x, x)`; `integrate(x, x, 0, 1)` | `x^3/3` (constant omitted); `ln(abs(x))` with `NonZero(x)`; `1/2` |
| Series | `series(exp(x), x, 0, 3)` | Polynomial `1 + x + x^2/2 + x^3/6`, `O(x^4)` metadata |
| Limits | `limit(sin(x)/x, x, 0)`; `limit(1/x, x, 0, right)` | `1`; `PositiveInfinity`; two-sided `1/x` is `DoesNotExist`/unbounded, not finite |
| Round-trip | `render_canonical(e)` then `parse_expr` | Canonical result equals `e` for every golden expression; commands round-trip similarly |
| Limits/error | Input exceeding max depth/nodes/steps/terms/bits; cancel flag | Exact `LimitExceeded`/`Cancelled` variant; no panic and no partial result |

### 14. Proposed follow-up implementation work packages

These are proposed WP scopes for the coordinator to issue later; this RFC implements none
of them and adds no dependencies.

| Proposed WP | Scope | Owned boundary (proposed) | Exit gate |
|---|---|---|---|
| **WP-S0 — Symbolic boundary and canonical core** | Add `mathcrab-symbolic` crate, canonical `SymbolicExpr`/equation/types, bounded exact integers/rationals (`i128` initially), assumptions/conditions types, limits/error model, canonical parser/printer, unit dimension bridge, tests/golden vectors. No workspace behavior change. | New crate + later coordinator manifest update | All canonical invariants, round-trip, limits, unit-dimension tests pass; no unsafe; public API docs clean |
| **WP-S1 — Algebraic simplification and polynomial core** | Sparse multivariate polynomial/rational core, rewrite engine and Phase 1 rule families (arithmetic/like terms/powers/radicals/trig/log basics), expand/factor, condition emission/discharge, assumption queries, exact/approx propagation. | `mathcrab-symbolic` internals/public API; optional unit-scale metadata coordination | Golden/property vectors, idempotence/termination/budget tests, no silent condition loss |
| **WP-S2 — Calculus and equation solving subset** | Differentiation, integration subset, series, limits, single-variable solving (linear/quadratic/rational roots), result enums/conditions, explicit `Unsupported` cases; rule coverage evidence. | `mathcrab-symbolic` | Test vector matrix for calculus/solve; numeric cross-checks; cancellation/budget tests |
| **WP-S3 — Opt-in workspace adapters** | Numeric bridge adapter in any agreed core/CLI integration layer, additive parser symbolic command front-end, additive render symbolic layout with canonical text fallback, CLI opt-in mode and deterministic output/exit codes. No `Value`/`Expr` breaking change and no default-path behavior change. | `mathcrab-parser`, `mathcrab-render`, `mathcrab-cli`, optional adapter hooks; manifests coordinator-owned | Existing workspace tests unchanged; CLI golden runs; bridge matches core numeric evaluation; render golden tests |
| **WP-S4 — Worksheet/value integration and later CAS review (optional)** | Only after S0-S3 review: additive `Value::Symbolic`/AST/document representation plan (with compatibility plan), worksheet symbolic commands/results, measured coverage gaps, decision memo on whether to add an internal e-graph optimization, Rubi-derived rules or a feature-gated external backend. Any external dependency/process requires a new RFC and licensing review. | Follow-up RFCs/WPs | New RFC accepted if API/format/dependency changes are needed; no core dependency added implicitly |

## Alternatives considered

### Option A — Native Rust bounded rewrite engine + canonical polynomial/rational core (recommended)

**Shape:** the staged proposal above: exact rational/polynomial canonical core plus
deterministic directed rewrite rules behind one `SymbolicExpr` API.

**Strengths:** license-clean MIT/Apache; pure Rust, no `unsafe`/FFI/external process;
fits MSRV 1.96 and future WASM; explicit node/depth/step/term/bit limits; deterministic
output and ordering; units and assumptions are first-class in the same tree; can ship
useful algebra quickly and fail honestly on the rest; no dependency risk in Phase 0-1.

**Costs/tradeoffs:** limited coverage at first (no general Risch integration,
transcendental solving, multivariate factorization or systems); implementation and test
effort is real; exact integer backend initially bounded to `i128` unless a future WP
adopts `num-bigint`/`num-rational`; rule-based simplification requires careful ordering
and condition discipline. These are bounded, staged risks rather than platform or
licensing blockers.

### Option B — Integrate Axiom

**Shape:** embed or drive Axiom (Lisp-hosted CAS) like a full symbolic backend.

**Assessment:** upstream Axiom is permissively licensed (Modified BSD), but it requires a
Lisp runtime and external process/FFI boundary, has no Rust-native API, and is a large
platform packaging problem (especially for Windows/macOS/Linux desktop bundles and WASM).
Process control, deterministic resource limits, cancellation, error translation and
version skew would be significant; depending on a product-specific Axiom build is also
not an option because it is proprietary/not part of the open Mathcrab dependency set.
This workspace forbids `unsafe` in its own code and targets deterministic bounded
evaluation, which fits poorly with an external Lisp process. **Rejected as core
architecture**; no code or protocol from any product implementation is used.

### Option C — Maxima, GiNaC or SymPy external process/open-source dependency

- **Maxima:** strong symbolic coverage, but GPL + Common Lisp runtime + interactive
  process/REPL framing; copyleft is incompatible with distributing a combined permissive
  MIT/Apache product unless isolated as a separate optional program, and packaging/WASM
  are poor. **Rejected.**
- **GiNaC:** strong C++ CAS library, but GPL linking conflicts with permissive
  distribution; C++ FFI requires native compilation and unsafe/FFI wrapper work and has
  no credible WASM path. **Rejected.**
- **SymPy:** BSD-3-Clause and excellent coverage, but requires Python at runtime; process
  startup/latency, packaging, determinism/resource control and WASM are poor fits for a
  desktop worksheet's live evaluation. **Rejected as runtime dependency**; allowed only
  as an offline developer test oracle with plain test fixtures.
- **Rubi-style rule sets:** MIT repositories exist, but integrating/translating a large
  rule corpus still requires a rule engine and a licensing/provenance review of rule
  content; not needed for Phase 0-2. **Deferred**, not selected now.

### Option D — Rust crates (Symbolica, egg, SymEngine binding, Alkahest, others)

- **Symbolica (`symbolica` 3.0.2):** strong CAS and Rust API, but the source-available
  license plus runtime-license terms are incompatible with this workspace's permissive
  distribution expectations, and default features pull native GMP/MPFR/mimalloc and
  native code generation paths that complicate portability/WASM and review. **Rejected
  for the core.**
- **egg (`egg` 0.11.0):** MIT, pure Rust, mature e-graph library with a deterministic
  feature; however it is not a CAS, provides no calculus/assumptions/units/solving
  semantics, and equality saturation needs custom cost functions, budgets and
  deterministic extraction to be safe. **Rejected as the initial dependency** (see
  Option E).
- **`symengine` crate (0.2.2):** BSD-3 but stale crates.io release (2020) and wraps C++
  SymEngine via FFI; conflicts with pure-Rust/WASM/`unsafe` ergonomics. **Rejected.**
- **`alkahest-cas` (3.15.1):** Apache-2.0 and Rust, but low adoption and unverified API,
  correctness, maintenance and resource-bound behavior; cannot justify making it the
  foundation. **Monitor/research only; rejected for now.**

### Option E — Hybrid rewrite-rule/e-graph + polynomial core (`egg` or custom e-graph)

**Shape:** polynomial/rational canonical core plus an e-graph/equality-saturation
simplifier for identity-heavy rewrites.

**Assessment:** promising for rich identity saturation and can preserve good
determinism if given explicit budgets/cost functions and sorted extraction. But Phase 1
needs predictable, bounded normal forms and condition tracking; equality saturation
introduces large e-graph growth, extraction-cost design, assumptions/conditions not
naturally represented, and an extra dependency or substantial custom e-graph code. The
polynomial core already handles the highest-value algebraic cases deterministically.
**Rejected for Phase 0-2; kept as an internal optimization behind the same
`simplify`/rewrite API if later evidence shows directed rules are insufficient.** Any
future adoption needs a dedicated dependency/performance/termination review.

### Option F — Defer symbolic entirely or rely on an external tool

**Assessment:** cheapest short-term, but `docs/roadmap.md` lists symbolic evaluation and
solve blocks, `docs/architecture.md` asks this exact question, and deferral would let
parser/render/worksheet code invent incompatible shapes later. Relying on an external
tool violates the portable/WASM/deterministic/bounded goals and creates a poor worksheet
experience. **Rejected.**

### Decision matrix

Legend: **Strong** = fits well with low risk; **Adequate** = possible with work;
**Weak** = significant mismatch; **Blocked** = incompatible with a hard workspace
requirement. Ratings are engineering judgments from the facts above, not measured
benchmarks; unknown behaviors are marked accordingly.

| Option | Permissive license fit | Pure Rust / no FFI | WASM potential | Determinism & resource bounds | Symbolic coverage | Integration effort/risk | Verdict |
|---|---|---|---|---|---|---|---|
| A. Native bounded rewrite + exact polynomial/rational core | Strong (MIT/Apache) | Strong | Strong | Strong by design (explicit budgets, sorted canonical forms) | Adequate/Medium initially, expandable by WPs | Medium (new crate/adapters, no external runtime) | **Recommend** |
| B. Axiom | Mixed: upstream Modified BSD, Lisp runtime/distribution terms need care | Weak (Lisp process/FFI) | None/Blocked | Weak (external runtime, hard to bound/cancel deterministically) | Strong | High (runtime, packaging, process control) | Reject |
| C. Maxima / GiNaC / SymPy runtime | Maxima/GiNaC GPL Weak/Blocked; SymPy BSD-3 Strong | Weak (Lisp/C++/Python runtime) | None/Weak | Weak/Medium (external process) | Strong | High | Reject as runtime; SymPy only offline oracle |
| D1. Symbolica crate | Blocked (source-available + runtime license) | Medium/Weak (default native GMP/MPFR/mimalloc, codegen; details unverified) | Weak/Unverified | Medium (library internals, unclear bounds) | Strong | High (license + native build) | Reject |
| D2. `egg` as initial dependency | Strong (MIT) | Strong | Strong | Medium (deterministic feature; saturation/budget work needed) | Weak (rewrite engine only, no CAS semantics) | Medium | Not sufficient alone; defer |
| D3. SymEngine Rust binding | Strong (BSD-3) but stale 2020 crate | Weak (C++ FFI) | Weak/None | Medium/Weak | Strong-ish (upstream C++ ability, wrapper unverified) | High | Reject |
| D4. `alkahest-cas` | Strong (Apache-2.0) | Strong (Rust; unverified internals) | Likely/Unverified | Unverified | Unverified | High (maturity/adoption risk) | Monitor only; reject for now |
| E. Custom/egg e-graph hybrid + polynomial core | Strong (with egg MIT) | Strong | Strong | Medium/Weak (e-graph growth, extraction cost, condition modeling) | Adequate plus identity saturation | Medium-High | Defer to later optimization |
| F. Defer symbolic / external tool only | N/A for defer; external tool options above | Strong if deferred | Strong if deferred | Strong if deferred | None | Low short-term, high product debt | Reject |

## Compatibility, migration and impact

- **No breaking changes in this RFC or Phase 0-1:** existing `Value`, `Expr`,
  `Statement`, parser grammar, renderer APIs, CLI behavior, `.mcrab` format and numeric
  semantics are unchanged. `mathcrab-symbolic` is additive and opt-in; existing crates
  compile without it until a later adapter PR adds coordinated manifest entries.
- **Workspace manifest coordination:** adding a new workspace member and any optional
  dependency touches coordinator-owned `Cargo.toml`/`Cargo.lock`; implementation WPs must
  make minimal manifest changes, run workspace fmt/clippy/tests and justify every
  dependency in the PR body (per `docs/plan.md`). This RFC adds none.
- **Feature gating:** `mathcrab-symbolic` itself is a normal pure-Rust crate with no
  feature needed for its own tests. CLI opt-in uses a separate flag/subcommand, not a
  default behavior change. Any future `Value::Symbolic`/core-dependent adapter should be
  behind an additive Cargo feature (proposed name `symbolic`) until reviewed and made
  default in a later compatibility-approved release; adding enum variants to existing
  public enums is treated as breaking and requires an explicit follow-up RFC/compat plan
  (for example `#[non_exhaustive]` or a new wrapper type), not a silent WP change.
- **Crate dependency direction:** `mathcrab-symbolic -> mathcrab-units` only; parser,
  render, CLI and optional core adapters depend on `mathcrab-symbolic` in the direction
  shown above; no inverse dependency and no cycles.
- **Existing tests/CI:** unchanged and must stay green. New crate gets its own unit/
  golden/property/resource tests; no existing test expectations are rewritten to hide a
  compatibility change.
- **Documentation/ownership:** `docs/roadmap.md`, `docs/architecture.md`, `docs/plan.md`,
  `docs/rfcs/README.md` and root docs are coordinator-owned; only this RFC's index row is
  added here and later status updates follow the RFC process in `docs/rfcs/README.md`.
- **MSRV/toolchain:** Phase 0-3 must compile on the workspace's declared MSRV 1.96 with
  no toolchain bump expected; any future dependency that raises MSRV requires the
  documented PR rationale. `edition = "2024"`, `unsafe_code = "forbid"` and
  `missing_debug_implementations` apply to the new crate.
- **Security/licensing impact:** reduces supply-chain exposure compared with embedding a
  native CAS; no new external process/FFI/network surface in the core; no proprietary
  assets or code. Future optional external backends require separate review and cannot
  become required dependencies of the core.

## Risks and mitigations

| Risk | Mitigation |
|---|---|
| Expression swell/budget bypass causes hangs or OOM | Explicit limits on input, nodes, depth, terms, rewrite steps, bits and operation degrees; deterministic cancellation checkpoints; limit tests per phase |
| Unsound simplification changes domain or branch | Assumption guards, explicit conditions, conservative default complex domain, golden condition vectors, no silent condition dropping |
| Rule ordering/termination bugs | Ordered rule priority, canonicalize after rewrites, fixed-point/budget tests, explicit expand/factor commands |
| Exact integer overflow if limited to `i128` | Checked arithmetic and structured errors; opaque `ExactInt`/`ExactRational` boundary allows later switch to verified pure-Rust bigint crates without API break |
| Units exactness mismatch with `f64` unit table | Tag converted non-exact unit factors as `Approx`; document approximation; optional units exact-scale extension only after coordination |
| Scope creep into full CAS | Clear phase gates, explicit `Unsupported` subset, no external CAS requirement before S4 review |
| Third-party license/ABI surprise | No third-party runtime dependency in Phases 0-3; any future backend requires separate RFC, license review and feature gate |
| Integration diverges across parser/render/CLI/core | One canonical `SymbolicExpr` owned by `mathcrab-symbolic`, additive command/text grammar, bridge tests against core numeric evaluation |

## Open questions

Recommendations below are the defaults this RFC proposes for review; reviewers may
override any item before acceptance.

1. **Default symbol domain:** complex vs real. **Recommended default:** `Domain::Complex`
   (matches existing real/complex `Number`, makes branch conditions explicit); users can
   add `Real`/`Positive` assumptions per context or worksheet later.
2. **Exact integer backend in Phase 0/1:** checked `i128` first vs adding
   `num-bigint`/`num-rational` immediately. **Recommended default:** start with bounded
   `i128` behind the opaque `ExactInt`/`ExactRational` types and zero new dependencies;
   adopt `num-bigint`/`num-rational` (verified MIT OR Apache-2.0, MSRV 1.60 metadata) in
   a later WP if golden/overflow evidence demands it. No float fallback ever.
3. **Crate boundary:** new `mathcrab-symbolic` leaf crate vs module inside
   `mathcrab-core`. **Recommended default:** new leaf crate depending only on
   `mathcrab-units`; keeps core free of symbolic complexity and avoids parser/render
   cycles.
4. **First user-facing integration ordering:** CLI/parser/render opt-in before a
   `Value::Symbolic` enum variant. **Recommended default:** S0-S3 as staged above;
   `Value`/`Expr`/AST changes only in a follow-up RFC/WP with an explicit compatibility
   plan.
5. **Indefinite integral constant:** omit `+ C` vs include a named integration constant.
   **Recommended default:** `integrate(expr, x)` returns an antiderivative without the
   arbitrary constant; callers/renderers may append `+ C` as presentation if desired.
   Add a constant symbol later only if worksheet semantics require it.
6. **Incomplete symbolic solving:** return partial solutions with an explicit residual
   flag vs return `Unsupported` whenever completeness is not proven. **Recommended
   default:** use `SolveResult::Solutions { roots, residual: Some(..), .. }` with a
   clearly documented partial contract; never present partial roots as a complete root
   set. If a caller requires completeness, it treats `residual.is_some()` as
   `Unsupported`.
7. **Exact unit conversion metadata:** accept `Approx` for non-SI `f64` unit factors vs
   extend `mathcrab-units` with exact rational scale metadata. **Recommended default:**
   start with `Approx` tagging; add exact-scale metadata in a coordinated units change
   only if exact unit algebra is a reviewed requirement.
8. **Condition-handling policy:** refuse condition-requiring rewrites unless assumptions
   discharge them vs perform the rewrite and return conditions. **Recommended default:**
   perform and return explicit `Condition` entries, never silently discard; callers can
   request strict mode later by checking conditions.
9. **Assumption scope and persistence:** context-local `AssumptionSet` only vs
   worksheet-level persistent assumptions. **Recommended default:** context-local/
   explicit in S0-S3; worksheet/document persistence is part of future document
   integration design, with no global state.
10. **Complex branch convention:** principal-branch default vs real-first identity
    choices. **Recommended default:** principal complex branches with explicit
    real/positive assumptions unlocking real identities; document examples in tests.
11. **User-defined function calculus:** inert `Named` functions with `Unsupported`
    differentiation/integration vs introducing derivative/integral placeholder nodes.
    **Recommended default:** substitute user function definitions before symbolic
    operations when supplied; otherwise return `Unsupported` (no inert placeholder nodes
    with special evaluation semantics in Phase 2).
12. **Later external CAS or rule-table adapter (including Rubi):** define an abstraction
    now vs defer until Phase 2/3 coverage data exists. **Recommended default:** defer;
    keep the public `SymbolicExpr` boundary stable so a feature-gated adapter can be
    added later after a separate RFC and licensing/security review.

## Decision

Pending review. To be filled when accepted: chosen option, date, decision owner/reviewers,
and any conditions or changes requested during review.
