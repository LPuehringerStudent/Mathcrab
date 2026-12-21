# Core Value Model and Evaluation Conformance Spec

- **Status:** Active
- **Area:** eval
- **Rust targets:** `mathcrab-core` (re-exports units types)
- **Authority:** RFC 0001 (all sections), `crates/mathcrab-core/src/*`,
  `tests/value_model.rs`, `tests/arrays_ranges.rs`, `tests/functions.rs`,
  `crates/mathcrab-parser/tests/conformance.rs`.

## Runtime value model

- `Number::Real(f64)` or `Number::Complex(Complex { re, im })`.
  - All stored finite components are finite; `-0.0` canonicalises to `+0.0`.
  - `Number::complex(re, im)` folds `im == 0.0` to `Real(re)` (including
    negative zero); `re`/`im`/`is_real`/`is_zero`/`conj`/`abs`/`magnitude`/
    `to_complex` follow RFC 0001.
  - Checked numeric operations return `ValueError::DivisionByZero` for zero
    divisors/poles and `NonFiniteResult` for NaN/infinite results.
- `Value` variants: `Number`, `Quantity`, `Bool`, `String`, `Vector`, `Matrix`,
  `Range`, `Function`, `Error`, `Undefined`; `ValueKind` maps 1:1 and `kind()`
  returns it.
- `QuantityValue { value: Number, dim: Dimension, display: Option<String> }`
  has non-dimensionless `dim`; dimensionless quantities normalise to
  `Value::Number`. `display` is validated against unit lookup; `is_point()`
  detects an affine display unit on a temperature dimension. `as_quantity()`
  returns legacy `Quantity` only for real, non-affine quantities.
- `Matrix { rows, cols, data }`: `rows`/`cols` non-zero, `data.len() ==
  rows * cols`, row-major scalar Values; nested arrays rejected. `Vector` is a
  1-D `Vec<Value>`.
- `RangeValue { start, step, end, dim, display }`: finite canonical values, same
  dimension, non-zero step that progresses toward `end`, length capped by
  `MAX_RANGE_LEN = 1_000_000`; complex ranges/mixed dimensions invalid.
- `FunctionValue`: `name: Option<String>`, params, `Arc<Expr>` body,
  `Arc<HashMap<String, Value>>` captured lexical snapshot; structural equality.
- `Value::Error(Box<ValueError>)` and `Value::Undefined` are inert document
  sentinels. Ordinary evaluation returns `Err(ValueError)` instead. Sentinel
  propagation in operators/arrays/functions: `Error` wins over `Undefined`;
  both propagate before type/dimension checks.
- Constants: `MAX_CALL_DEPTH = 256`, `MAX_RANGE_LEN = 1_000_000`.

## AST and environment

- `Expr` variants: `Number`, `Bool`, `String`, `AffineQuantity { value, unit }`,
  `Ident`, `Neg`, `Not`, `Call { name, args }`, `Binary`, `Compare`, `Logical`,
  `Vector`, `Matrix { rows, cols, data }`, `Range { start, next, end }`,
  `Index { target, indices }`.
- `Statement`: `Define { name, expr }`, `DefineFunction { name, params, body }`,
  `Evaluate(expr)`.
- `Environment`:
  - `new`, `exec(&mut self, &Statement) -> Result<Value, ValueError>`,
  - `eval(&self, &Expr) -> Result<Value, ValueError>`,
  - `get(name) -> Option<&Value>`, `define(name, value)`,
  - compatibility adapters `exec_quantity`/`eval_quantity` return `Quantity`
    for real non-affine scalar/quantity results and `TypeMismatch` otherwise.
- `exec(Define)` evaluates eagerly, installs/replaces binding only on success,
  returns the value. `exec(DefineFunction)` validates signature
  (non-reserved valid name, unique valid non-reserved params), snapshots all
  current globals excluding the function's own name, installs `Value::Function`,
  returns that function value.
- Name lookup order for identifiers: current call frame params → captured
  closure → global vars/functions → builtin constants (`pi`/`π`, `e`, `i`/`j`)
  → linear units. Standalone affine unit symbols (`°C`, `degF`, etc.) return
  `InvalidArgument("affine unit requires a temperature value")`.
- Variables and functions share one namespace; a variable binding shadows a
  function for later calls. Redefinition replaces the binding for later
  statements.
- Function calls are eager call-by-value, exact arity, lexical-snapshot
  closures. Parameters shadow captured/global names and constants/builtins.
  Direct self-recursion resolves via an implicit self-binding when not shadowed;
  call depth `>= MAX_CALL_DEPTH` returns `RecursionLimitExceeded { name, limit }`.
  Mutual recursion is unavailable; calling before definition is undefined.
  User functions override builtins of the same name.
- `if(cond, then, else)` is a lazy special form: `cond` must be `Bool`; only the
  selected branch is evaluated. `&&`/`||` short-circuit; `!` is eager.
  Comparisons produce `Bool`; ordering complex values returns `TypeMismatch`.

## Numeric and operation rules

- Arithmetic operands are numeric (`Number`/`Quantity`) or arrays where defined.
  Addition/subtraction require identical dimensions; multiplication/division
  add/subtract dimensions with checked `i8` exponents (`DimensionOverflow`);
  unary negation preserves dimension/display.- Dimensionless bases accept real/complex exponents using principal-branch
  complex powers; dimensioned bases require a real dimensionless integer
  exponent that fits in `i8` (`NonScalarExponent` otherwise; for example
  `(1 m)^200` is rejected because 200 exceeds `i8`), and checked exponent
  multiplication yields `DimensionOverflow` (for example `(1 m^100)^2`).
  `0^0 = 1`; `0^negative` is `DivisionByZero`.
- Complex arithmetic uses principal branch with `arg ∈ (-π, π]`, cut on
  negative real axis; real-axis folded results canonicalise to `Number::Real`.
  `sqrt(-1) = i`, `ln(-1) = iπ`, `asin(2)` complex; trig/hyperbolic/log/root
  builtins lift to complex where defined; non-finite outcomes error.
- Affine temperature points:
  - `20 °C` is a temperature point stored canonically as 293.15 K with
    `display: Some("°C")`; below absolute zero is
    `TemperatureBelowAbsoluteZero`.
  - point + point, point * / ^ anything, interval - point are
    `InvalidTemperatureOperation`;
  - point - point = linear temperature interval (display cleared, canonical K);
  - point ± interval and interval + point preserve point display; resulting
    point must be >= 0 K;
  - `to_unit(quantity, "unit")` validates dimension and returns point for
    affine targets (below absolute zero rejected), linear display for linear
    targets; bad target string is `UnitError`/`InvalidArgument` as implemented
    in tests.
- Arrays/ranges:
  - Vector +/− vector elementwise, matching shape required; scalar scaling/
    multiplication/division broadcast to array elements; matrix × matrix
    shape-checked; matrix × vector/matrix rules; matrix integer powers
    non-negative; no implicit elementwise `*` between two vectors
    (`TypeMismatch`/`InvalidArgument` as existing tests).
  - Zero-based indexing; out-of-bounds returns `IndexOutOfBounds { axis, index,
    len }` with axis `"index"`, `"row"`, or `"column"`; negative index reported
    with `index == usize::MAX` display text "negative index".
  - Ranges: `a..b` uses default step in one display unit of `a` (else SI base
    unit) and must progress toward `b`; explicit `a, next..b` step `next - a`;
    `step == 0`/wrong direction/endpoints invalid → `InvalidRange`; exceeding
    cap → `RangeTooLong { limit }`; `len`, `element`, indexing.
- Builtins (all use `ValueError` categories and RFC 0001 rules):
  - real/complex: `sin`, `cos`, `tan`, `asin`, `acos`, `atan`, `sinh`, `cosh`,
    `tanh`, `asinh`, `acosh`, `atanh`, `exp`, `ln`, `log`/`log10`, `log2`,
    `sqrt`, `cbrt`, `abs`, `sign`, `floor`, `ceil`, `round` (half away from
    zero), `trunc`, `atan2`, `min`/`max` (2+ args), `mod`, `polar`, `re`, `im`,
    `arg`, `conj`/`conjugate`;
  - `cbrt`: real inputs use the real cube root, including negative reals
    (`cbrt(-8) = -2`); complex inputs use the principal cube root; non-finite
    outcomes error.
  - conversions/arrays: `to_unit`, `rows`, `cols`, `length`, `transpose`,
    `dot`, `cross`, `values`, `sum`, `product` (accept ranges/vectors where
    specified by tests); `if` as lazy special form.
  - unknown function → `UnknownFunction`; wrong arity → `WrongArity { name,
    expected, got }`; invalid argument/domain violations → `InvalidArgument` or
    `DimensionMismatch`/`DivisionByZero` as specified.

## Formatting contract (`format_value` / `FormatOptions`)

- Default `FormatOptions`: `significant_digits = 12`, `fixed_decimals = None`,
  `scientific = None`, `show_units = true`, `use_display_unit = true`,
  `complex_form = Rectangular`.
- Max significant digits, trim trailing zeros/decimal point, scientific when
  `|x| >= 1e12` or `0 < |x| < 1e-6`, integers in display range without
  exponent; `fixed_decimals = Some(n)` fixes decimals; `scientific =
  Some(true/false)` forces/avoids exponent; rounding is Rust decimal
  formatting (ties-to-even at binary-to-decimal conversion).
- Display examples: `1/3` → `0.333333333333`; `1/4` → `0.25`; `1000000000000`
  → `1e12`; `0.0000001` → `1e-7`; complex `3 + 4i`, `3 - 4i`, `i`, `-i`, `2i`;
  polar form `3 + 4i` → `5 ∠ 53.1301°` (presentation only).
- Quantity: uses validated display unit when `use_display_unit` and converts
  affine points via `UnitScale::from_si`; with `show_units=false` omits suffix;
  no display unit falls back to dimension string; complex quantity formatted
  with parentheses around complex value when unit suffix is shown
  (`(3 + 4i) Ω`).
- Strings are quoted and escaped, vectors `[a, b]`, matrices `[a, b; c, d]`,
  ranges `start, step .. end` with unit display if present, functions
  `name(params)`/`function(params)`, errors `error: ...`, undefined
  `undefined`. Raw control characters in displayed text are sanitized for
  deterministic/safe output (see testkit harness).

## Required test coverage

TP-02 (`conformance_values_ops.rs`) covers value constructors/invariants,
canonicalisation, checked numeric operations/complex branches, `Value`
arithmetic/comparisons/logical/sentinels, matrices/vectors/range arithmetic,
affine temperature ops, formatting options/examples/sanitization, error
variants/display. TP-03 (`conformance_eval_arrays_functions.rs`) covers
environment lookup/order/shadowing/constants/units, lazy `if`/short-circuit,
function closures/redefinition/recursion cap/arity/errors, builtins/domain
cases, indexing/ranges/builtins, and end-to-end parser-independent AST tests.

Avoid duplicating existing tests; add missing boundaries such as:
negative zero through every operation, extreme exponent overflow, all sentinel
combinations (especially Error-before-Undefined), complex branch labels
(`arg` at ±π/axis boundaries), `0^0`/zero poles, temperature delta/point
matrix/function interactions, matrix power 0/-1/shape errors, range cap exact
boundary (`MAX_RANGE_LEN-1` allowed, `MAX_RANGE_LEN` rejected) and huge
denominators, recursion depth 255 vs 256 and depth reset after error, closure
isolation across redefinitions, formatting option combinations and controls,
and deterministic repeated evaluation.
