# RFC 0001: Value and numeric model

- **Status:** accepted
- **Author:** rfc1-agent
- **Created:** 2026-12-16
- **Decided:** 2026-12-21
- **Issue:** [#7](https://github.com/LPuehringerStudent/Mathcrab/issues/7); decision review [#20](https://github.com/LPuehringerStudent/Mathcrab/issues/20)
- **Affects:** `mathcrab-core`, `mathcrab-units`, `mathcrab-parser`, `mathcrab-render`,
  `mathcrab-document`, `mathcrab-cli`, `mathcrab-app` (future), worksheet formats

## Context

Today `mathcrab-core` evaluates an expression to a single real dimensioned value:

```rust
pub struct Environment {
    vars: HashMap<String, Quantity>,
}

impl Environment {
    pub fn exec(&mut self, stmt: &Statement) -> Result<Quantity, EvalError>;
    pub fn eval(&self, expr: &Expr) -> Result<Quantity, EvalError>;
}
```

`mathcrab-units::Quantity` is `{ value: f64, dim: Dimension }`, stored in SI base
units. The AST has numbers, identifiers, negation, binary operators, and (with the
WP-01 PR) `Expr::Call`. The parser, renderer, CLI and document model all currently
assume a scalar `Quantity` result.

That shape cannot represent the planned language without ad-hoc side channels:

- complex results (orthogonal to dimensions, e.g. impedance `3 + 4i Ω`);
- strings, booleans, comparisons and logical values;
- vectors, matrices, ranges and indexing;
- user-defined functions and closures;
- recoverable/missing worksheet values alongside hard evaluation errors;
- unit display labels and affine temperatures (`°C`, `°F`) that cannot be stored
  as a scale-only SI value without losing the offset/point semantics.

This RFC fixes the runtime value model, numeric policy, evaluation rules and the
migration path before WP-09, WP-10 and WP-11 implement them. One `Value` type must
be enough for scalar math, arrays, functions, documents and the CLI; no downstream
crate should need its own parallel value enum.

## Goals / non-goals

**Goals**

- One canonical `Value` enum in `mathcrab-core` covering real, complex, boolean,
  string, unitful quantity, vector, matrix, range, function, error and undefined
  values.
- `f64` baseline numeric precision with explicit, testable handling of NaN/inf,
  division by zero, complex branch behaviour, comparison and display formatting.
- Keep `mathcrab-units::Quantity` as the real linear SI quantity type and extend
  `mathcrab-units` with metadata for affine units; `units` never depends on
  `core`.
- Define lexical scoping, direct recursion, lazy/eager rules, range materialisation
  and array indexing semantics precisely enough to write conformance tests.
- A staged migration from `Result<Quantity, EvalError>` to
  `Result<Value, ValueError>` with compatibility adapters, mapped to WP-09,
  WP-10 and WP-11.
- Small, testable decisions: every open question has a recommended default.

**Non-goals**

- Arbitrary-precision, rational or symbolic arithmetic. `Number` is structured so
  a future numeric backend can be added behind it, but v1 is `f64`/complex `f64`.
- A full mathematical units solver, currency conversion or dimensional
  temperatures beyond point/delta handling described here.
- First-class lambdas (`x => x^2`), mutable assignment, loops, solve blocks, or
  higher-dimensional (N>2) arrays. `Value::Function` exists; named functions are
  implemented in WP-11 and lambda syntax is deferred.
- GUI layout/typesetting details (WP-04/WP-07); this RFC only defines the values
  and plain-text formatting hooks those layers consume.

## Proposal

### 1. `Value` and supporting types

The proposed core API (names are normative; small helper signatures may be refined
in implementation without changing the data model):

```rust
// mathcrab-core::value

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Number {
    /// Finite IEEE-754 binary64, -0.0 canonicalised to +0.0.
    Real(f64),
    /// Complex with finite components and im != 0.0 (see canonicalisation).
    Complex(Complex),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Complex {
    pub re: f64,
    pub im: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct QuantityValue {
    /// Canonical SI magnitude. Real or complex; never non-finite.
    pub value: Number,
    /// Always non-dimensionless; dimensionless results collapse to Value::Number.
    pub dim: Dimension,
    /// Optional display unit symbol validated against mathcrab-units.
    /// If the symbol is affine, this quantity is an absolute temperature point.
    pub display: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Matrix {
    pub rows: usize,
    pub cols: usize,
    /// Row-major, length == rows * cols. Elements are scalar Values
    /// (Number, Quantity, Bool or String); nested arrays are rejected.
    pub data: Vec<Value>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RangeValue {
    /// Canonical real endpoints/step; all share `dim` and are finite.
    pub start: f64,
    pub step: f64,
    pub end: f64,
    pub dim: Dimension,
    pub display: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct FunctionValue {
    pub name: Option<String>,
    pub params: Vec<String>,
    pub body: Arc<Expr>,
    /// Immutable lexical snapshot captured at definition time.
    pub captured: Arc<HashMap<String, Value>>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Number(Number),
    Quantity(QuantityValue),
    Bool(bool),
    String(String),
    Vector(Vec<Value>),
    Matrix(Matrix),
    Range(RangeValue),
    Function(Arc<FunctionValue>),
    /// First-class inert error for worksheet/document results.
    Error(Box<ValueError>),
    /// Missing/empty value (empty region, unset input); distinct from an error.
    Undefined,
}
```

**Invariants**

1. `Value::Number` is always dimensionless. Any arithmetic result with
   `Dimension::DIMENSIONLESS` normalises to `Value::Number`; a `QuantityValue`
   with dimensionless dimension is a bug rejected by constructors/tests.
2. All `f64` components in a `Value` are finite. `-0.0` is canonicalised to `+0.0`
   at value construction. NaN/inf never escape an operator or builtin; they become
   `ValueError::NonFiniteResult` (or target-specific error below).
3. `Number::complex(re, im)` folds `im == 0.0` to `Number::Real(re)`. Complex-only
   operations return `Number::Real` when the exact imaginary component is zero,
   so `sqrt(4)` is `Real(2)`, not `Complex(2, 0)`.
4. `Matrix` is the only 2-D shape; `Vector` is a 1-D sequence of `Value`s.
   `Matrix::new` checks `data.len() == rows * cols`; `rows == 0 || cols == 0` is
   rejected for matrices (use `Undefined`/empty vector as appropriate).
5. `QuantityValue::dim` is never dimensionless and its `display` symbol, if any,
   resolves in `mathcrab-units`.
6. `RangeValue` has finite components, `step != 0.0`, must make progress toward
   `end`, and is length-capped (`MAX_RANGE_LEN = 1_000_000`). Complex ranges and
   ranges with mixed dimensions are invalid.
7. `Value::Error` and `Value::Undefined` are inert worksheet sentinels. Normal
   expression evaluation returns `Err(ValueError)` instead of producing them;
   only the document layer/host creates them, and scalar operations encountering
   them propagate them unchanged (Error before Undefined).
8. `Function` values compare structurally (name, params, body, captured map) for
   `PartialEq`; they do not require pointer identity.

**Convenience conversions**

- `impl From<mathcrab_units::Quantity> for Value`: dimensionless -> `Number::Real`,
  otherwise `Quantity(QuantityValue { value: Real(q.value), dim: q.dim, display: None })`.
- `QuantityValue::as_quantity(&self) -> Result<Quantity, ValueError>`: succeeds only
  for real, non-affine quantities; used by legacy callers and the units crate.
- `Value::kind(&self) -> ValueKind` (small `Copy` enum: Number, Quantity, Bool,
  String, Vector, Matrix, Range, Function, Error, Undefined) for diagnostics.
- `Number` helpers: `re()`, `im()`, `is_real()`, `is_zero()`, `conj()`, `abs()`,
  `to_complex()`, and checked arithmetic returning `Result<Number, ValueError>`.

### 2. Relation to `Quantity`, `Expr`, `Statement` and `Environment`

**`mathcrab_units::Quantity` stays what it is:** a real `f64` magnitude plus a
`Dimension`, always in linear SI base units, `Copy`. It remains the unit table and
conversion workhorse. `mathcrab-units` gains unit metadata and affine conversion
primitives:

```rust
// Proposed addition in mathcrab-units (call from core; no core dependency)

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum UnitScale {
    /// SI value = input * factor.
    Linear(f64),
    /// SI value = input * scale + offset (temperature points).
    Affine { scale: f64, offset: f64 },
}

#[derive(Debug, Clone, PartialEq)]
pub struct UnitInfo {
    pub symbol: String,
    pub dim: Dimension,
    pub scale: UnitScale,
    pub prefixable: bool,
}

pub fn lookup_unit_info(symbol: &str) -> Option<UnitInfo>;

impl UnitScale {
    pub fn to_si(&self, x: f64) -> f64;
    pub fn from_si(&self, si: f64) -> f64;
}
```

`Quantity::new`, `Quantity::scalar`, `lookup_unit` and `Quantity::to_unit` remain
source-compatible with WP-02. `lookup_unit_info` is the metadata path core uses to
distinguish linear scales (including WP-02's scale-only `°F` compatibility entry)
from true affine point units (`°C`, `°F` in the affine table). If WP-02
introduces its own metadata API, WP-09 reuses it and only adds the affine pieces
missing from it; the core-facing requirements above are what matter.

**`Expr` and `Statement`:** `Expr` gains phased variants while keeping existing
ones stable:

- WP-09: `Expr::Bool(bool)`, `Expr::String(String)`, comparison/logical operators
  via `BinOp`/new `Expr::Compare`/`Expr::Logical`, and
  `Expr::AffineQuantity { value: f64, unit: String }` for literal `20 °C`/`68 °F`.
  Complex values do not need dedicated AST nodes: `i`/`j` resolve as constants and
  `2 + 3i` uses existing implicit multiplication. `polar(r, θ)` is a normal call.
- WP-10: `Expr::Vector(Vec<Expr>)`, `Expr::Matrix { rows, cols, data }`,
  `Expr::Range { start, next: Option<Box<Expr>>, end }`, and
  `Expr::Index { target: Box<Expr>, indices: Vec<Expr> }`.
- WP-11: `Statement::DefineFunction { name, params, body }`; `Expr::Call` from
  WP-01 is reused for user and builtin calls. No lambda AST yet.

`Statement::Define { name, expr }` and `Statement::Evaluate(expr)` are unchanged.
`Statement::Evaluate` result is now `Value`; `Define` still returns the defined
value and inserts it into the environment.

**`Environment`** stores `HashMap<String, Value>` for the global worksheet frame
and a stack of call frames. User functions are values in the same namespace;
builtins/units are fallback lookups, not stored variables.

### 3. Numeric precision and policy

**Baseline:** IEEE-754 `f64` (`Number::Real`) and a pair of `f64`s
(`Number::Complex`). No hidden decimal type, no rational backend, no tolerance in
core arithmetic.

**Finite policy**

- Literal parsing rejects non-finite values (`1e999` is a parse error, not `inf`).
- Every arithmetic operation and builtin checks its result; if either component is
  `NaN` or infinite, return:
  - `Dimensionless` division by zero (`x / 0`, including complex divisor `0+0i`):
    `ValueError::DivisionByZero`.
  - Overflow (`1e308 * 10`, `exp(1000)`): `ValueError::NonFiniteResult`.
  - Other NaN-producing forms (`inf - inf`, `0/0`): `DivisionByZero` when caused by
    zero divisor, otherwise `NonFiniteResult`.
- `Value::Number`/`QuantityValue` constructors used by hosts also reject non-finite
  values with `NonFiniteResult`. There is no exposed `nan` or `inf` constant in
  v1; if needed later it must be an explicit opt-in language feature.
- Domain behaviour for real functions is lifted to complex where mathematically
  defined (e.g. `sqrt(-1) = i`, `ln(-1) = iπ`, `asin(2)` complex), rather than
  returning NaN. Poles (e.g. `ln(0)`, `1/0`) are errors.

**Complex rules**

- Representation: `Complex { re, im }`, normalised; full precision on both parts.
- Literals/constants:
  - `i` and `j` resolve to `i` (`0 + 1i`) when not shadowed by an environment
    variable. Binding a variable named `i` shadows the constant for later
    expressions; existing variables always win over constants and units.
  - Rectangular literals are ordinary expressions: `3 + 4i`, `2i`, `-i`,
    `3i m` (complex quantity).
  - Polar constructor: `polar(r, θ)` returns `r * (cos θ + i sin θ)` with principal
    `θ` in radians after unit conversion. `r` may be a real number or a real
    quantity (same dimension/display preserved); `θ` must be real dimensionless
    (so `polar(5, 90 deg)` works because `deg` is dimensionless). A `r ∠ θ` infix
    syntax is deferred (see Open Questions).
- Arithmetic: `+ - * /` component-wise/complex algebra; `^` uses integer
  exponentiation for integer real exponents and `exp(w * ln(z))` for general
  complex/dimensionless exponents. `0^0 = 1`; `0^negative` is `DivisionByZero`.
- Branch convention: principal branch, `arg(z) ∈ (-π, π]`, `sqrt` cut on the
  negative real axis, `ln(z) = ln|z| + i arg(z)`. `re`, `im`, `arg`, `conj`,
  `abs` (returns real magnitude, preserving units), `exp`, `ln`, trig and
  hyperbolic functions support complex dimensionless values. Real-argument calls
  that land exactly on the real axis return `Number::Real` after canonicalisation.
- Comparisons: `==`/`!=` are defined for numbers and quantities; `< <= > >=` only
  for real numbers/quantities (complex ordered comparisons return
  `ValueError::TypeMismatch`).

**Equality and tolerance**

- Core `==` is exact on canonical numeric values after dimension compatibility
  checking (`1 m == 100 cm` is true in SI; `1 m == 1 s` returns
  `DimensionMismatch`; `2 == 2 + 0i` is true by canonicalisation).
- No epsilon in `Value` equality, dictionary keys or sort. Floating-point test
  assertions use a test helper (`approx_eq` with relative/absolute tolerance) and
  a builtin `approx_eq(a, b, tol)` can be added later if worksheets need it.
- `0.0 == -0.0` is true and both are stored as `+0.0`. Complex equality compares
  `re` and `im` exactly after canonicalisation.

**Rounding and display**

- Display is presentation only; stored values are never rounded.
- Core exposes:
  ```rust
  pub struct FormatOptions {
      pub significant_digits: u8,      // default 12
      pub fixed_decimals: Option<u8>,  // default None (auto)
      pub scientific: Option<bool>,    // default None (magnitude thresholds)
      pub show_units: bool,            // default true
      pub use_display_unit: bool,      // default true
      pub complex_form: ComplexForm,   // Rectangular (default) | Polar
  }
  pub fn format_value(value: &Value, opts: &FormatOptions) -> String;
  ```
- Default rules: round to at most `significant_digits` significant decimal digits,
  trim trailing zeros and trailing decimal point; use scientific notation when
  `|x| >= 1e12` or `0 < |x| < 1e-6`; integers in range display without exponent;
  `Display` on `Value` uses `FormatOptions::default()`. Rust's decimal formatting
  (nearest, ties-to-even at binary-to-decimal conversion) is the documented
  rounding behaviour.
- Examples: `1/3` -> `0.333333333333`; `1/4` -> `0.25`; `1000000000000` ->
  `1e12`; `0.0000001` -> `1e-7`; `3 + 4i` -> `3 + 4i`; `3 - 4i` -> `3 - 4i`;
  `0 + 1i` -> `i`; `-i` -> `-i`; `2i` -> `2i`; complex quantity `3 + 4i Ω`.
  With `fixed_decimals = Some(2)`, `1/3` -> `0.33`; with
  `complex_form = Polar`, `3 + 4i` -> `5 ∠ 53.1301°` (display only; polar is not
  stored).
- `FormatOptions` is a presentation hook: CLI `--digits`, worksheet format
  settings, renderer, and JSON serialisation can pass their own options without
  changing core arithmetic.

### 4. Unit-bearing values and temperatures

**Linear quantities**

- Unit symbols are resolved after variables/constants in identifiers; a bare
  linear unit resolves to `QuantityValue { value: 1, dim, display: Some(symbol) }`
  (or is treated identically during unit multiplication), preserving the current
  `F := 3 kg * 9.81 m/s^2` behaviour. Unit symbols are case-sensitive.
- Values are stored in canonical linear SI; `display` only records the preferred
  output unit. Arithmetic:
  - `+`/`-`: dimensions must be equal (`DimensionMismatch`); number/complex
    promotion as usual; keep the left operand's `display` if present, else right,
    else `None`. (Scalar left `2 + 3 m` is a `DimensionMismatch` because a plain
    number is dimensionless.)
  - `*`/`/`: values multiply/divide; dimensions combine via `Dimension`; result
    `display` is `None` unless one side is a real dimensionless scalar and the
    other is a quantity, in which case the quantity's display is preserved.
  - `^`: dimensionless base accepts real/complex exponent with complex power
    rules. Dimensioned base accepts a real dimensionless exponent: whole
    powers fit in `i8` (`NonScalarExponent` otherwise), and rational/fractional
    powers multiply exponents on Mathcad's rational `1/60000` dimension grid
    (for example `(m^2)^0.5 = m` and `(Pa·m^2)^0.5 = m^0.5·kg^0.5·s^-1`);
    dimension exponents are multiplied with overflow checked
    (`DimensionOverflow`). Complex exponents stay `NonScalarExponent`.
  - Unary minus preserves dimension/display; `abs` preserves real dimension,
    removes complex imaginary part, preserves display for real values.
  - `sqrt` and `cbrt` on dimensioned values use the same rational dimension
    rule (`sqrt(1 m) = m^0.5`). `sqrt(-1 m^2)` yields `i m` (dimension length,
    complex magnitude) by complex promotion; real `sqrt(9 m^2)` -> `3 m`.
  - Trig/log functions require dimensionless arguments; `sin(90 deg) = 1` since
    `deg` is a dimensionless scale factor `π/180`.
- Unit exponent arithmetic must check `i8` overflow before combining dimensions;
  error `DimensionOverflow` instead of panic/wrap.
- `Complex` quantities are allowed for any dimension (`(3 + 4i) Ω`).

**Affine temperature units**

Scale-only temperatures cannot represent `20 °C = 293.15 K`; the model treats
`20 °C` as an **absolute temperature point** and a linear `K` value as a
temperature interval/value:

- Literal syntax `20 °C`, `68 °F`, `20 degC`, `68 degF` is parsed as
  `Expr::AffineQuantity { value, unit }` at atom level so `2 * 20 °C` is
  `2 * (20 °C)` (an error), not `(2 * 20) °C`. The lexer accepts `°` in unit
  symbols and `degC`/`degF`; the parser asks core's unit metadata whether the
  symbol is affine (via a `core` helper re-exporting `lookup_unit_info`).
- Standing alone, an affine symbol is not a multiplicative unit:
  `Ident("°C")` returns `ValueError::InvalidArgument("affine unit requires a temperature value")`.
  Conversion goes through a builtin, e.g.
  `to_unit(293.15 K, "°C") -> 20 °C` and `to_unit(20 °C, "°F") -> 68 °F`
  (second argument a string unit symbol; dimension must match; result must be
  `>= 0 K`).
- Canonical storage for `20 °C` is `QuantityValue { value: 293.15, dim: TEMPERATURE,
  display: Some("°C") }` where `°C` resolves to
  `UnitScale::Affine { scale: 1.0, offset: 273.15 }`. `°F` uses
  `Affine { scale: 5/9, offset: 255.372222... }` in SI terms.
- Point/delta arithmetic:
  - point + point -> `ValueError::InvalidTemperatureOperation`;
  - point - point -> linear temperature interval (display cleared, canonical K);
  - point + interval / interval + point -> point, preserving point's display
    (result must be `>= 0 K`);
  - point - interval -> point (result must be `>= 0 K`);
  - interval - point -> `InvalidTemperatureOperation`;
  - `*`, `/`, `^` with any point-tagged operand -> `InvalidTemperatureOperation`;
  - constructing/converting a point below absolute zero -> `TemperatureBelowAbsoluteZero`;
  - non-temperature affine units are rejected by core/units metadata validation.
- Non-affine `K` values from arithmetic/range are intervals unless tagged by
  `to_unit(..., affine_symbol)` as a point; this is the documented way to resolve
  the K-as-absolute-vs-delta ambiguity.
- Internally, `RangeValue` temperature elements are linear intervals only;
  range construction with point-tagged endpoints is `InvalidTemperatureOperation`.

### 5. Evaluation model

**Environment, syntax and lookup**

```rust
pub struct Environment {
    globals: HashMap<String, Value>,
    // during eval: lexical call frames / closure snapshots
}

impl Environment {
    pub fn new() -> Self;
    pub fn exec(&mut self, stmt: &Statement) -> Result<Value, ValueError>;
    pub fn eval(&self, expr: &Expr) -> Result<Value, ValueError>;

    // Compatibility wrappers retained for one migration window:
    pub fn exec_quantity(&mut self, stmt: &Statement) -> Result<Quantity, ValueError>;
    pub fn eval_quantity(&self, expr: &Expr) -> Result<Quantity, ValueError>;
    pub fn get(&self, name: &str) -> Option<&Value>;
}
```

Name resolution order for an identifier (first match wins):

1. current call frame parameters (and future local bindings);
2. captured closure snapshot (`FunctionValue::captured`);
3. global environment variables/functions;
4. built-in constants (`pi`/`π`, `e`, `i`, `j`);
5. linear unit symbols / unit lookup (`m`, `kg`, ...);
6. affine unit symbols are rejected as standalone values as above.

Function call resolution (`Expr::Call { name, args }`): resolve `name` through the
same lookup order. If it resolves to `Value::Function`, call it; otherwise dispatch
to the builtin table (`sin`, `sqrt`, ... from WP-01); if an affine unit is called
as a function or a non-function is called, return `TypeMismatch`/`UnknownFunction`
accordingly. Variables/functions share one namespace: redefining `f` as a variable
shadows the function from that point on.

**Statements and worksheet order**

- `Statement::Define` evaluates `expr` eagerly, inserts/replaces the binding in
  the current global frame, and returns the value. A failed definition inserts
  nothing.
- `Statement::Evaluate` evaluates and returns the value without mutating the
  environment.
- Document regions execute in `Worksheet::in_reading_order()` against one
  `Environment`, so a region sees all definitions above/left of it. Each region's
  result is stored as `Result<Value, ValueError>`; one failed region does not
  prevent later independent regions from evaluating, but later references to the
  failed name yield `UndefinedVariable`. Blank regions map to `Value::Undefined`
  in the document layer without mutating the environment.

**Functions, closure and recursion (WP-11)**

- Syntax: `f(x, y) := expr` -> `Statement::DefineFunction { name, params, body }`.
  Duplicate parameter names or a parameter named like a reserved operator reject
  at parse/definition time (`InvalidArgument`). Definitions are single-expression
  bodies; no local `:=` blocks in WP-11 (see Open Questions).
- Closures are lexical snapshots: at definition time, `captured` is a clone of all
  names visible at the definition site (variables and earlier function values)
  excluding `name` itself; the function value is then bound to `name`. Later
  global redefinitions do not change an existing function's captured references.
- Calls are call-by-value, exact arity. On call, create a frame containing only
  the parameters (params shadow captured names), plus an implicit self-binding for
  direct recursion: if the body references the function's own `name` and that name
  is not shadowed by a parameter or captured entry, it resolves to the currently
  executing function. Mutual recursion is not available because a later function
  is not defined at the earlier definition site; use a future predeclaration
  feature if needed.
- Recursion limit: `MAX_CALL_DEPTH = 256`. Entering a call increments depth;
  exceeding it returns `ValueError::RecursionLimitExceeded { name, limit }`.
  Leaving a call decrements depth even on error (no leaked depth). Tail calls are
  not optimised in WP-11.
- `Value::Function` can be assigned/passed (`g := f`) and called via `g(x)` if
  lookup resolves `g` to a function. Lambda syntax is deferred; no first-class
  partial application in v1.
- Unit-aware calls are ordinary value calls: arguments retain their units, body
  arithmetic applies the same dimension rules, return value may be unitful or
  complex. Builtins and user functions use identical `Result<Value, ValueError>`
  calling convention.

**Eager vs lazy**

- Default evaluation is eager call-by-value: operands, call arguments, vector
  elements and matrix elements are evaluated left-to-right/top-to-bottom before
  the operation/applies; errors propagate immediately.
- Short-circuit special forms: `&&` and `||` evaluate the right operand only when
  needed; `!` is eager. `if(cond, then, else)` is a lazy special form: `cond` must
  evaluate to `Bool`, and only the selected branch is evaluated. This makes
  recursive functions deterministic and avoids evaluating invalid branches.
- Ranges are lazy descriptors: evaluating `Expr::Range` validates endpoints/step
  and length cap, returning `Value::Range`, without allocating all elements.
  Materialisation happens in explicit operations (`values(range)`, range indexing,
  iteration builtins) and is bounded by `MAX_RANGE_LEN`.
- `Value::Error`/`Value::Undefined` are absorbing at operation boundaries: a
  scalar/builtin receiving an Error returns that Error unchanged; if no Error but
  an Undefined operand is present, returns Undefined. Worksheet/document code may
  inspect the stored `Result` directly.

**Arrays and indexing**

- Vector literal syntax (WP-10): `[a, b, c]` (a column, as in Mathcad); a
  one-row matrix is `[a, b, c;]`; Matrix literal `[a, b; c, d]`
  with `;` separating rows and each row having equal column count. Elements are
  evaluated eagerly; matrices/vectors may contain numbers, quantities, bools or
  strings, but not nested arrays, ranges, functions, errors or undefined (type
  error `InvalidArgument`).
- Indexing is `v[i]` and `A[i, j]`, zero-based (`ORIGIN = 0` fixed in v1).
  Indices must be real dimensionless integers within bounds; otherwise
  `IndexOutOfBounds { axis, index, len }` or `TypeMismatch`. Negative indices are
  not Python-style wrapping; they are out of bounds.
- Operators:
  - `+`/`-` between same-shape arrays: element-wise using scalar rules (units may
    differ per element as long as each pair is compatible).
  - scalar (real/complex number or quantity) * vector/matrix: element-wise scale;
    vector/matrix / scalar likewise; division by scalar zero follows scalar error.
  - `Matrix * Matrix`: standard matrix product (inner dimensions equal; each
    product/sum uses scalar dimension rules; incompatible inner units ->
    `DimensionMismatch`). `Matrix * Vector` (column vector) and `Vector * Matrix`
    (row vector) follow standard shape rules; `Vector * Vector` is
    `TypeMismatch` (use `dot`), `Matrix / Matrix` is `TypeMismatch` (use future
    inverse/solve builtin).
  - `A ^ n` only for non-negative integer dimensionless `n` and square `A`
    (`A^0 = identity` of the same shape/element dimensionless 1? Identity
    elements are dimensionless 1); other shapes/powers `TypeMismatch`.
  - `Vector * Vector` element-wise Hadamard, scalar broadcasting to arrays, and
    automatic vectorisation of scalar builtins over arrays are **not** in WP-10;
    builtins `dot`, `cross`, `transpose`, `rows`, `cols`, `length`, `values` are
    explicit. Element-wise function application can be added later via `map`.
  - Builtins: `rows(A)`, `cols(A)`, `length(v)`/`length(r)` (no materialisation
    for ranges), `transpose(A)`, `dot(a,b)`, `cross(a,b)` (3-D vectors, numeric
    elements), `values(r)` materialises a range to a vector.
- Units in matrices: element storage is `Value`, so mixed-dimension matrices are
  legal for display/tables; linear operations enforce compatibility term-by-term.

**Range syntax and iteration**

- Syntax: `a..b` and `a, b .. c` (inclusive endpoints; lexer must not swallow
  `..` as part of a decimal number). Precedence: range literal binds below
  additive expressions and above comparison/logical; inside function call
  argument lists comma-separated arguments remain unambiguous because the
  `a, b .. c` form only applies when the comma is immediately followed by an
  expression and `..` follows that expression; parser tests cover
  `sum(0, 2..10)` and `f(1, 2, 3)`.
- Semantics:
  - `a, b .. c`: `start = a`, `step = b - a`, `end = c`; all three must be
    real scalars (Number or Quantity) with the same dimension (dimensionless
    number can promote with dimensionless quantity, but a plain number plus a
    unitful endpoint is `DimensionMismatch`).
  - `a..b`: `step` is one display unit of `a` if `a` is a quantity with a display
    symbol (e.g. `0 cm..10 cm` uses `1 cm`), otherwise one SI base unit of `a`'s
    dimension, or `1` for dimensionless numbers.
  - `step == 0` -> `InvalidRange`; direction not toward `end` -> `InvalidRange`
    (except `start == end`, which yields one element); non-finite -> error.
  - Element count uses `floor((end - start) / step + tol) + 1` with relative
    tolerance `1e-12` to avoid missing decimal endpoints, clamped to the cap;
    elements are generated as `start + k * step` (no cumulative addition drift).
    Exceeding `MAX_RANGE_LEN` -> `RangeTooLong`.
  - A range materialises in increasing order for positive step, decreasing for
    negative step. Elements are `Number::Real` when dimensionless, or
    `QuantityValue` with the range's dimension/display otherwise.
  - Range arithmetic is not implicit; `Range` participates in indexing
    (`r[k]` returns k-th element, out-of-bounds error), `length(r)`, `values(r)`,
    and `sum(r)`/`product(r)` if added to the array builtin set. Hidden implicit
    vectorisation is deferred.

### 6. Errors: `ValueError` replaces/extends `EvalError`

One diagnostic type in core, `ValueError`, is the error variant of `Result` and
the payload of `Value::Error`. `EvalError` remains as a compatibility type alias
for existing imports/matches:

```rust
#[derive(Debug, Clone, PartialEq)]
pub enum ValueError {
    // existing WP-01/current variants (names preserved)
    UndefinedVariable(String),
    DimensionMismatch,
    NonScalarExponent,
    UnknownFunction(String),
    WrongArity { name: String, expected: &'static str, got: usize },
    InvalidArgument(String),

    // new value-model variants
    TypeMismatch { expected: &'static str, found: ValueKind },
    DivisionByZero,
    NonFiniteResult,
    DimensionOverflow,
    IndexOutOfBounds { axis: &'static str, index: usize, len: usize },
    InvalidRange(String),
    RangeTooLong { limit: usize },
    RecursionLimitExceeded { name: String, limit: usize },
    InvalidTemperatureOperation,
    TemperatureBelowAbsoluteZero,
    Unit(mathcrab_units::UnitError),
}

pub type EvalError = ValueError; // deprecated compatibility alias
```

- `ValueError` implements `Display` and `std::error::Error`, matching the current
  human-readable diagnostic style; new variants get clear messages (e.g.
  `division by zero`, `expected a number, found a vector`).
- Hard failures return `Err(ValueError)`. `Value::Error` is only for values stored
  by the document layer or explicitly provided by a host; it lets a worksheet
  render an error cell without panicking or aborting independent regions.
- Parser errors remain `ParseError { pos, message }`; evaluation errors carry no
  span in core (AST nodes are spanless today). CLI/document attach line/region
  positions when reporting.

### 7. Worked examples (requirements)

The following are conformance examples; numeric displays use default
`FormatOptions` unless noted.

**Real scalar**

```text
x := 3
x^2 =                  -> 9
1 / 3 =                -> 0.333333333333
1 m + 25 cm =          -> 125 cm          (canonical 1.25 m, display left-bias cm)
sqrt(9 m^2) =          -> 3 m
1 / 0 =                -> Err(DivisionByZero)
1e308 * 10 =           -> Err(NonFiniteResult)
```

**Complex**

```text
z := 3 + 4i
re(z) =                -> 3
im(z) =                -> 4
abs(z) =               -> 5
conj(z) =              -> 3 - 4i
z^2 =                  -> -7 + 24i
sqrt(-1) =             -> i
ln(-1) =               -> 3.14159265359i
polar(5, pi / 2) =     -> 5i                (approx; exact real zero canonicalised if exact)
(3 + 4i) Ω =           -> (3 + 4i) Ω
abs((3 + 4i) Ω) =      -> 5 Ω
```

**Boolean and string**

```text
3 > 2 =                -> true
1 m == 100 cm =        -> true
1 m < 1 s =            -> Err(DimensionMismatch)
true && !false =       -> true
s := "hello"
s + " world" =         -> "hello world"
```

**Vector and matrix**

```text
v := [1, 2, 3]
v[1] =                 -> 2
A := [1, 2; 3, 4]
A[0, 1] =              -> 2
rows(A) =              -> 2
cols(A) =              -> 2
A * [5, 6] =           -> [17, 39]
dot(v, v) =            -> 14
length(v) =            -> 3
v[3] =                 -> Err(IndexOutOfBounds)
u := [1 m, 25 cm]
u[0] =                 -> 1 m
```

**Range**

```text
r := 0, 2 .. 10
length(r) =            -> 6
r[3] =                 -> 6
values(r) =            -> [0, 2, 4, 6, 8, 10]
q := 0 cm..10 cm       -> 11 elements, step 1 cm; values(q)[2] -> 2 cm
bad := 0, 0 .. 5       -> Err(InvalidRange)
too_long := 0..2000000 -> Err(RangeTooLong)
```

**Function**

```text
f(x) := x^2 + 1
f(3) =                 -> 10

a := 2
g(x) := a * x
a := 10
g(3) =                 -> 6              (lexical snapshot)
f(3 m) =               -> Err(DimensionMismatch)   (x^2 + 1 mismatches dimensions)

fact(n) := if(n <= 1, 1, n * fact(n - 1))
fact(5) =              -> 120
fact(100000) =         -> Err(RecursionLimitExceeded { name: "fact", limit: 256 })

f(x, y) := x + y       -> Err(WrongArity ...) when called with one argument
```

**Unitful quantity and temperature**

```text
F := 75 kg * 9.81 m/s^2
F =                    -> 735.75 m·kg·s^-2
to_unit(F, "N") =      -> 735.75 N
20 °C =                -> 20 °C             (canonical 293.15 K, point-tagged)
20 °C + 5 K =          -> 25 °C
20 °C - 10 °C =        -> 10 K              (delta, display cleared)
20 °C * 2 =            -> Err(InvalidTemperatureOperation)
to_unit(32 °F, "°C") = -> 0 °C
to_unit(0 K, "°C") =   -> -273.15 °C
to_unit(-500 K, "°C") = -> Err(TemperatureBelowAbsoluteZero)
```

**Error / Undefined values (document boundary)**

```text
# Region results stored by mathcrab-document:
# blank region        -> Value::Undefined
# failed eval region  -> Value::Error(Box::new(ValueError::DivisionByZero))
# A later region using an Error cell propagates Value::Error(..);
# one using an Undefined cell propagates Value::Undefined.
```

### 8. Compatibility, migration and crate impact

**Dependency direction (must stay acyclic):**

```text
mathcrab-units      (no dependency on core/parser/render)
      ▲
mathcrab-core       (Value, Number, Complex, QuantityValue, AST, Environment, ValueError)
   ▲       ▲
parser   render     (depend on core; parser never defines runtime values)
   ▲
document            (depends on core AST/Value; no dependency on GUI)
   ▲
cli / app           (cli depends core/parser/document/render; app depends document/render/parser/core)
```

`mathcrab-units` stores no `Value`, `Expr`, `Environment` or formatting strings
beyond unit metadata. Complex/quantity arithmetic lives in core, not units;
units only supplies dimensions, scale/affine conversion and `UnitError`.

**Migration from `Quantity`-returning evaluator**

1. Keep the public re-exports `mathcrab_core::{Dimension, Quantity}` and existing
   `EvalError` variant names. Add `Value`, `Number`, `Complex`, `QuantityValue`,
   `ValueError`, and `pub type EvalError = ValueError`.
2. Change `Environment::exec`/`eval` return type to `Result<Value, ValueError>`.
   Add `eval_quantity`/`exec_quantity` adapters that run the new evaluator and
   convert only real, non-affine scalar/quantity results to `Quantity`
   (`Number(Real(x))` -> `Quantity::scalar(x)`; `QuantityValue` real linear ->
   `Quantity`); other values return `ValueError::TypeMismatch`. Existing tests
   using `Quantity` can migrate to `eval` + pattern matching or to the adapter.
3. Update CLI formatting from `format_quantity(Quantity)` to
   `format_value(&Value, &opts)`. Preserve existing CLI output for real results
   by defaulting to the same dot-decimal trimming and unit display for current
   examples (`newton.mcrab` continues to evaluate identically apart from
   documented formatting options).
4. `mathcrab-parser` tests and `mathcrab-render::to_text` are updated for additive
   AST nodes as each WP lands; renderer must exhaustively match all `Expr`
   variants (no wildcard panic). `mathcrab-document` stores/executes `Statement`
   and may cache `Value`/`Result<Value, ValueError>` per region; `mcdx` importer
   only maps XML nodes to AST and needs no runtime `Value` dependency beyond core.
5. No external file format is changed by this RFC; `.mcrab`/`.mcdx` schemas are
   RFC 0002/WP-03 concerns. Future format writers serialise values through a
   versioned schema, not via Rust `Debug`.

**Phased implementation breakdown**

- **WP-09 (#11) — value and numeric model core**
  1. `mathcrab-units`: add `UnitScale`/`UnitInfo`/`lookup_unit_info` and affine
     metadata (`°C`, `°F`, `degC`, `degF`), preserving WP-02's API. If WP-02 is
     not yet merged, coordinate scope in the issue; units must not depend on core.
  2. `mathcrab-core`: add `value` module with `Value`, `Number`, `Complex`,
     `QuantityValue`, `Matrix`/`RangeValue`/`FunctionValue` shapes, `ValueKind`,
     `ValueError` + `EvalError` alias, checked numeric/complex/unit arithmetic,
     `FormatOptions`/`format_value`, affine temperature point/delta rules,
     `Bool`/`String` operations, comparison/logical operators, `if` lazy special
     form, `pi`/`e`/`i`/`j`/`polar` and existing builtins lifted to `Value`.
  3. `mathcrab-parser`: complex literals via `i`/`j` (no dedicated token needed),
     string/bool literals, comparison/logical operators, affine-literal syntax
     (`20 °C`), unit-symbol Unicode lexing; keep grammar docs/tests in sync.
  4. `mathcrab-render`: handle new `Expr` variants in `to_text`; add tests.
  5. `mathcrab-cli`: format `Value` via core formatter, preserve current CLI
     behavior, add error output for new variants; update parser/CLI tests.
  6. `mathcrab-document`: document/region result type may use
     `Result<Value, ValueError>` and `Value::Undefined`/`Value::Error`; keep
     existing `RegionKind` untouched.
  - Exit criteria: all worked examples for real, complex, bool, string, unitful
    quantity, temperature, error/undefined pass; `eval_quantity` adapters keep
    old callers compiling; no NaN/Inf escapes; `cargo fmt/clippy/test` green.
- **WP-10 (#12) — vectors, matrices, ranges**
  1. `mathcrab-core`: implement vector/matrix constructors and validation, indexing,
     operators (`+ -`, scalar scaling, matrix multiplication, `^`), range
     construction/iteration/cap, builtins (`rows`, `cols`, `length`, `transpose`,
     `dot`, `cross`, `values`, plus range `sum`/`product` if included), unit
     propagation per element.
  2. `mathcrab-parser`: vector/matrix literals, `..` range syntax, indexing, `;`
     row separator; lexer decimal-vs-`..` fix; precedence tests.
  3. `mathcrab-render`/`mathcrab-cli`: AST printing/formatting for arrays/ranges;
     CLI tests for vector/matrix/range examples and out-of-bounds errors.
  - Exit criteria: array/range examples and unit-in-matrix tests pass; no
    implicit broadcasting/vectorisation surprises; range cap enforced.
- **WP-11 (#13) — user-defined functions and scoping**
  1. `mathcrab-core`: `Statement::DefineFunction`, `FunctionValue` capture,
     parameter frames, symbol resolution order, self-recursion, call depth cap,
     arity/type/unit errors, function equality/storage; builtins vs user call
     resolution.
  2. `mathcrab-parser`: `f(x, y) := expr` parsing and duplicate-param validation.
  3. `mathcrab-render`/`mathcrab-cli`: render/parse function definitions and show
     closure/recursion examples.
  - Exit criteria: lexical snapshot, shadowing, redefinition, unit-aware function
    arguments/returns, direct recursion and `RecursionLimitExceeded` tests pass.
  - Deferred: lambda syntax, local `:=` blocks, mutual recursion/predeclaration.

**Downstream impact**

- **WP-03 mcdx importer:** no runtime change required; future mcdx nodes that map
  to complex/array constructs land after WP-09/10 parser support. Unsupported
  nodes continue returning explicit errors.
- **WP-04 render/WP-07 GUI:** consume AST/Value + `FormatOptions`; no GUI
  dependency enters core. Box layout will need AST nodes added by later WPs.
- **WP-08 CLI runner:** uses `Result<Value, ValueError>`, `format_value` and JSON
  serialisation shape derived from `Value`; error reporting attaches region/line
  around spanless core errors.
- **Future `.mcrab`/`.mcdx` implementation and CAS:** `Value` is the single runtime
  representation; `Number` can later gain exact/symbolic variants behind the
  existing enum boundary.

## Alternatives considered

1. **Extend `mathcrab_units::Quantity` to hold complex/arrays/strings.** Rejected:
   units would need core/AST concepts or dependency inversions, and every crate
   would couple to one giant units type. Keep `Quantity` linear real SI and layer
   `QuantityValue`/`Value` in core.
2. **One `Value::Real/Complex` scalar and make quantities dimensionless-only.**
   Rejected: loses unit metadata, breaks current `3 kg * 9.81 m/s^2`, and makes
   `sqrt(9 m^2)`/temperature point semantics impossible. Separate `Number` (always
   dimensionless) and `QuantityValue` (always dimensionful) keeps invariants
   simple and collapses dimensionless results cleanly.
3. **Store complex always (`Complex { re, im }`, even im=0).** Rejected: every
   real operation must remember to strip `0i`, equality/formatting become noisy,
   and existing tests expect real values. Canonicalisation at construction gives
   one representation per mathematical value.
4. **Allow NaN/Inf IEEE propagation instead of errors.** Rejected for worksheet
   UX: an error cell with `DivisionByZero`/`NonFiniteResult` is actionable and
   prevents NaN poisoning downstream cells; host can still construct explicit
   errors if needed.
5. **Approximate equality in `==`.** Rejected: hidden epsilon makes equality
   non-transitive and breaks indexing/dedup; tests use `approx_eq` helper and an
   optional builtin.
6. **Dynamic scoping / live global lookup in functions.** Rejected: redefinition
   would silently change previously defined functions depending on worksheet
   order. Lexical snapshots are deterministic and easy to test; a future explicit
   `globals`/recalculation model can be layered on top.
7. **Make affine temperatures scale-only like WP-02's initial `°F` entry.**
   Rejected: `20 °C` cannot be represented as a pure multiplicative factor around
   zero; point/delta metadata is required. Keep scale-only conversion helpers for
   unit library compatibility, but core uses `UnitScale::Affine` metadata.
8. **Implicit vectorisation/broadcasting (Mathcad-style).** Rejected for v1:
   makes unit/dimension rules and error attribution ambiguous. Explicit `dot`,
   `cross`, `transpose`, `values` and future `map` are testable and small.
9. **One error system with only `Result` and no `Value::Error`.** Rejected:
   worksheet/document regions need to display partial results and distinguish
   blank (`Undefined`) from failed (`Error`) cells while continuing independent
   regions. Keep `Err(ValueError)` for expression evaluation and use
   `Value::Error` only at the document boundary.

## Open questions and recommended defaults

Each question has a recommended default so implementation can proceed if the
coordinator accepts the RFC without further comment:

| # | Question | Recommended default |
|---|---|---|
| 1 | Exact/rational/arbitrary precision? | `f64` + complex `f64` only in v1; keep `Number` enum extensible. |
| 2 | NaN/Inf policy? | Reject computed non-finite results with `NonFiniteResult`; no exposed NaN/Inf constants. |
| 3 | Equality tolerance? | Exact canonical equality in core; `approx_eq` helper/builtin for floats. |
| 4 | Default display precision? | 12 significant digits, trim zeros, scientific at `>=1e12` or `<1e-6`; configurable `FormatOptions`. |
| 5 | `i`/`j` shadowability and polar syntax? | `i`/`j` are shadowable built-in constants; ship `polar(r, θ)`; defer `r ∠ θ` syntax. |
| 6 | Comparison of mismatched dimensions? | `DimensionMismatch` error for `==`/`<` etc; same-dimension quantities compare canonical SI values. |
| 7 | Temperature point/delta strictness? | Adopt point/delta rules in §4; reject product/pow and point+point; require explicit `to_unit` for conversions. |
| 8 | Default unitful range step? | One display unit of `start` if present, else SI base unit; explicit `a, b .. c` always preferred. |
| 9 | Range/recursion caps? | `MAX_RANGE_LEN = 1_000_000`, `MAX_CALL_DEPTH = 256`; constants in core, covered by tests. |
| 10 | Matrix/vector index origin? | Fixed zero-based `ORIGIN = 0` in v1; no configurable ORIGIN until a worksheet format RFC requires it. |
| 11 | Vectorisation/broadcasting? | No implicit broadcasting; explicit `dot`, `cross`, `transpose`, `values`; `map` later. |
| 12 | Function capture semantics? | Immutable lexical snapshot at definition; direct self-recursion; no mutual recursion/lambdas in WP-11. |
| 13 | Local variables/let blocks in functions? | Defer; WP-11 functions have parameters only. Revisit with parser block syntax. |
| 14 | Display unit retention rules? | Left-biased retention for `+`/`-`/scalar scaling; clear for products/divisions/powers/functions except explicit `to_unit`. |
| 15 | Where does plain-text formatting live? | `mathcrab-core::format_value` + `FormatOptions`; renderer/GUI adds layout around it. |
| 16 | `0^0` and complex branch cuts? | `0^0 = 1`; principal branch `arg ∈ (-π, π]`, cut on negative real axis. |
| 17 | Should `UnitError` be embedded in `ValueError`? | Yes, `ValueError::Unit(UnitError)` with `UnitError: Clone + PartialEq + Display + Error`; coordinate with WP-02. |
| 18 | First-class error/undefined propagation? | Normal eval uses `Result`; document layer stores `Value::Error`/`Value::Undefined`; operators propagate sentinels unchanged. |

## Decision

Accepted on 2026-12-21 by @LPuehringerStudent in [#20](https://github.com/LPuehringerStudent/Mathcrab/issues/20), adopting all recommended defaults in the Open questions table. The canonical `Value`/`Number` model, dimensionless collapse, checked finite `f64` policy (`DivisionByZero`/`NonFiniteResult`), exact canonical equality, 12-significant-digit default formatting with `FormatOptions`, shadowable `i`/`j` constants and `polar`, principal complex branches, strict affine point/delta temperatures, lexical snapshot closures, direct recursion with `MAX_CALL_DEPTH = 256`, lazy ranges capped at `MAX_RANGE_LEN = 1_000_000`, and no implicit broadcasting are accepted as written. Lambdas, mutable assignment, local `:=` blocks, and mutual recursion remain deferred. The unified `ValueError` with an `EvalError` compatibility alias and `eval_quantity`/`exec_quantity` adapters are accepted for migration. Implemented in WP-09/WP-10/WP-11 and merged in `dff687c`; no deviations from the recommended defaults were required.
