# mathcrab-testkit

Deterministic validation/testkit crate for the Mathcrab workspace. It provides
seeded PRNG helpers, bounded generators for expressions/statements/scripts/
worksheets, and reusable harness checks for the invariants future work packages
depend on. No third-party dependencies, no filesystem/network/UI access, no
`unsafe`, and no external state: every case is reproduced from an explicit
`u64` seed.

## What it covers

- **PRNG** (`rng::SplitMix64`): reference SplitMix64 sequence, seed
  reproduction, bounded integer/float/range helpers, selection and shuffling,
  and `derive_seed` for splitting a parent seed into independent streams.
- **Generators** (`generators::Generator`, `GenConfig`): bounded by depth,
  item counts, script lines, regions, pages, range length and string length.
  Covers integers/floats/scientific/negative/zero/constants, units and metric
  prefixes, affine temperatures (`°C`/`degC`/`°F`/`degF` points and intervals),
  complex `i`/`j`, booleans/strings, vectors/matrices/ranges/indexing,
  builtins (`sin`, `sqrt`, `to_unit`, `sum`, `dot`, `cross`, `transpose`, ...),
  user functions, lexical captures, safe recursion (`fact`/`fib`), text/math
  regions, pages/IDs/positions/sizes/settings/metadata and multi-page
  worksheets. Every generated source/statement/worksheet is parseable and
  evaluates successfully; invalid source and invalid `.mcrab` generators are
  provided for fail-closed checks.
- **Source formatting** (`source::expr_to_source`,
  `source::statement_to_source`): fully parenthesized parser-compatible writer
  for AST/source round-trips (the presentation renderer prints `·`, so it is
  not a parser source format).
- **Harness** (`harness::*`): parse→eval determinism and no-panic over fresh
  environments, display determinism across `FormatOptions` variants plus raw
  control-character sanitization, parser/source round-trips and renderer
  determinism/layout metrics invariants, canonical `.mcrab` bytes→model→bytes
  byte identity and model equality, worksheet reading-order evaluation,
  invalid source/`.mcrab` fail-closed checks, deterministic runtime error checks,
  bounded recursion-limit safety on a larger worker stack, and an
  `eval`/`eval_quantity` differential adapter check. Failures carry seed,
  context, offending source when available and a concrete diagnostic.

## Quick start

```rust
use mathcrab_testkit::generators::{GenConfig, Generator};
use mathcrab_testkit::harness::{
    assert_mcrab_roundtrip, assert_source, assert_worksheet_eval,
};

let mut generator = Generator::new(7, GenConfig::default());
let script = generator.source();
let worksheet = generator.worksheet();

assert_source(7, "generated script", &script);
assert_mcrab_roundtrip(7, "generated worksheet", &worksheet);
assert_worksheet_eval(7, "generated worksheet eval", &worksheet);
```

For non-panicking use, call the `check_*` functions (all return
`Result<_, mathcrab_testkit::harness::Failure>`) and report or inspect the
`Failure` fields. Future crates can depend on `mathcrab-testkit` as a
dev-dependency; do not add it as a runtime dependency.

## Determinism and bounds

`GenConfig` fields are clamped in `GenConfig::normalized()`:

| Field | Default | Hard cap |
|---|---:|---:|
| `max_depth` | 3 | 6 |
| `max_items` | 4 | 8 |
| `max_script_lines` | 16 | 32 |
| `max_regions` | 10 | 24 |
| `max_pages` | 3 | 4 |
| `max_range_len` | 8 | 32 |
| `max_string_chars` | 24 | 64 |

Generated AST templates add a small constant height for literal/type wrappers
around the recursive depth budget. Same `(seed, config, call sequence)` always
yields identical ASTs, source strings, values and worksheets.

## Tests

The crate's integration tests run multiple deterministic seeds over every
generator and harness helper: PRNG reference/reproduction/bounds, generator
determinism and category coverage, expression/script parse-eval and round-trip
invariants, canonical `.mcrab` round-trips for generated worksheets, reading
order evaluation, invalid-input fail-closed behavior, bounded recursion/error
safety, layout depth/invariant safety and the quantity adapter differential
check. The suite is fast and in-memory.
