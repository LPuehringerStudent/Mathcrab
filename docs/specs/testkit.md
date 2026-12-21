# Testkit Conformance Spec

- **Status:** Active
- **Area:** validation
- **Rust target:** `mathcrab-testkit`
- **Authority:** `crates/mathcrab-testkit/README.md`,
  `src/{rng,generators,source,harness}.rs`, `tests/*`.

## Contract

- Pure deterministic validation crate: no third-party dependencies, no
  filesystem/network/UI access, no `unsafe`, no external state. Every generated
  case is reproducible from an explicit `u64` seed and config/call sequence.
- `rng::SplitMix64`: reference SplitMix64 sequence, same seed reproduces same
  stream, independent `derive_seed` streams; bounded integer/float/range
  helpers handle degenerate/inverted/zero bounds without panic; selection and
  shuffle deterministic/permutation.
- `generators::{Generator, GenConfig}`: same `(seed, config, call sequence)`
  produces identical ASTs/source/values/worksheets; config normalized/clamped
  to defaults/caps:
  `max_depth 3/6`, `max_items 4/8`, `max_script_lines 16/32`,
  `max_regions 10/24`, `max_pages 3/4`, `max_range_len 8/32`,
  `max_string_chars 24/64`. Generators cover ints/floats/scientific/negatives/
  zero/constants, units/prefixes, affine temperatures (`°C`/`degC`/`°F`/`degF`
  points/intervals), complex `i`/`j`, bools/strings, vectors/matrices/ranges/
  indexing, builtins (sin, sqrt, to_unit, sum, dot, cross, transpose, ...),
  user functions/captures/safe recursion (`fact`/`fib`), text/math regions,
  pages/IDs/positions/sizes/settings/metadata/multi-page worksheets. Generated
  valid source/statements/worksheets parse/evaluate successfully; invalid
  source and invalid `.mcrab` generators exist for fail-closed checks.
  Template wrappers may add small constant depth above recursive budget.
- `source::{expr_to_source, statement_to_source}`: fully parenthesized
  parser-compatible writer; round-trips every `Expr`/`Statement` variant and
  produces parseable sane strings (presentation `to_text` is not parser
  source).
- `harness::*`: `check_*` return `Result<_, Failure>` (non-panicking), assert_*
  panic with seed/context/offending source/diagnostic. `Failure` fields stable
  and `Display` deterministic. Harness checks:
  - parse→eval determinism/no-panic over fresh environments;
  - display determinism across `FormatOptions` variants + raw control-character
    sanitization;
  - parser/source round-trips and renderer determinism/layout metrics;
  - canonical `.mcrab` bytes→model→bytes byte identity and model equality;
  - worksheet reading-order evaluation;
  - invalid source/`.mcrab` fail-closed;
  - deterministic runtime error checks;
  - bounded recursion-limit safety on larger worker stack;
  - `eval`/`eval_quantity` differential adapter check;
  - generated harness differential smoke and failure diagnostics.
- `GenConfig::normalized()` defaults/caps and bound behavior as README table;
  invalid generated inputs fail closed with `Failure`.

## Required test coverage (TP-12)

New `tests/conformance_extra.rs` (do not duplicate existing tests) must cover:

1. RNG: empty/degenerate/inverted bounds, overflow-prone ranges, seeded
   sequence/derive_seed independence/permutation/select bounds across many
   seeds; reference vector remains exact.
2. GenConfig normalization: each field below/at/above cap, zero/negative/NaN
   handling where types permit, determinism and sensitivity to seed/config.
3. Generator category/invariant coverage over additional seeds: every
   expression/statement/worksheet variant, units/affine/complex/arrays/ranges/
   functions, valid source parses and evaluates, invalid generators fail
   closed, output respects depth/item/line/region/page/range/string caps.
4. Source writer round-trip for every variant, quoting/control/Unicode strings,
   generated scripts parse back to equivalent AST/semantics.
5. Harness `check_*` returns `Ok` for valid fixtures and structured `Failure`
   with expected fields for each failure family; controls sanitized; display
   invariant; mcrab roundtrip idempotence/canonical rejection; eval_quantity
   differential differences reported; recursion safety on large-stack worker
   without leaking state; repeated calls same seed identical results.
6. No-panic/property loops over many deterministic seeds and tight config
   bounds; runtime bounded (keep suite fast, in-memory).
