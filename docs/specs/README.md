# Mathcrab Conformance and TDD Specification Pack

- **Status:** Active
- **Baseline:** `origin/main` at `dff687c`, accepted RFC 0001/0002/0003
  (acceptance recorded in PR #54), `docs/typesetting.md`, `docs/architecture.md`,
  and the workspace's public APIs and existing tests.
- **Purpose:** Turn the accepted behaviour docs into worker-usable, testable
  contracts for extensive conformance and TDD work.

## Authority and conflict policy

Read these sources in this order:

1. **Accepted RFCs and behaviour docs:** `docs/rfcs/0001-value-model.md`,
   `docs/rfcs/0002-worksheet-format.md`, `docs/rfcs/0003-gui-toolkit.md`,
   `docs/typesetting.md`, and `docs/architecture.md`.
2. **This spec pack:** concrete test obligations, API surfaces, vectors, and
   non-goals derived from those documents and the merged implementation.
3. **Existing tests and public API doc comments:** useful coverage inventory,
   but not an oracle when they disagree with an accepted spec.
4. **Implementation:** never the sole oracle for expected behaviour.

If this pack disagrees with an accepted RFC/doc, the RFC/doc wins: report the
conflict and update the spec/tests, do not silently encode the discrepancy. If
the implementation appears to violate an accepted spec, write a failing test
only if the expectation is unambiguous; otherwise report the discrepancy with
a minimal reproducer. Do not weaken assertions to make a suite pass.

RFC 0004 (symbolic engine) is still **Draft** and out of scope for this pack.
Roadmap-later features (2D plots, solve blocks, symbolic evaluation, browser /
WASM product work, external worksheet imports beyond the read-only `.mcdx`
subset, visual identity assets) are also out of scope until separately accepted.

## Spec files

| File | Crate / area | Focus |
|---|---|---|
| [`units.md`](units.md) | `mathcrab-units` | Dimensions, quantities, prefixes, catalog, conversions, affine metadata |
| [`core-value-eval.md`](core-value-eval.md) | `mathcrab-core` | Value model, checked numerics, operators, values, functions, formatting, environment |
| [`parser.md`](parser.md) | `mathcrab-parser` | Lexer, grammar, precedence, literals, arrays/ranges, functions, parse errors |
| [`render-layout.md`](render-layout.md) | `mathcrab-render` | Box tree, geometry, AST mapping, shaper boundary, text fallback, bounds |
| [`document.md`](document.md) | `mathcrab-document` | Worksheet model/mutations, `.mcrab` schema/round-trip, read-only `.mcdx` import |
| [`cli.md`](cli.md) | `mathcrab-cli` | Invocations, exit codes, text/JSON output, loading, conversion, error paths |
| [`app.md`](app.md) | `mathcrab-app` | Toolkit-free domain/recalc/editor/export modules and headless GUI behaviour |
| [`testkit.md`](testkit.md) | `mathcrab-testkit` | Deterministic RNG, bounded generators, harness invariants and failure reporting |
| [`test-plan.md`](test-plan.md) | Worker coordination | Non-overlapping test packages, existing coverage to audit, and acceptance criteria |

## Scope

### In scope

- Public behaviour of the workspace crates already implemented on `dff687c`
  (calculation engine, parser, layout, worksheet format/import, CLI, pure app
  modules, headless GUI workflows, deterministic testkit).
- Boundary/error cases, malformed input, resource limits, determinism,
  round-trips, state transitions, and cross-crate consistency.
- Regression tests for every merged feature in RFC 0001/0002/0003.

### Out of scope for test workers

- Production-code changes or refactors. Workers deliver tests/reports only
  unless a separate implementation task explicitly says otherwise.
- Editing accepted RFCs, this spec pack, root manifests, `Cargo.lock`, CI
  workflows, or unrelated crates.
- Proprietary `.mcdx`/`.xmcd` files, PTC code/assets/fonts, screenshots, or
  network/OS-printer/GPU-dependent tests. Use synthetic archives/fixtures.
- Inventing expected behaviour for Draft/later roadmap features.

## Worker rules

1. Work in an isolated worktree/branch per test package from the current
   `origin/main` (or from the spec branch until this pack merges). Never work
   in a shared checkout with other active workers.
2. Stay inside your package's owned test paths. Do not edit production files,
   existing tests, specs, manifests, or shared docs.
3. First audit the existing tests listed in [`test-plan.md`](test-plan.md).
   Add only missing conformance/property/boundary cases; do not clone existing
   tests under a new name.
4. Use deterministic inputs and explicit seeds. No wall-clock dependence, no
   real filesystem outside temp dirs, no external processes, no network, no
   relying on installed fonts/display/GPU.
5. Use synthetic fixtures generated in-test or by `mathcrab-testkit`; never
   commit proprietary worksheets or extracted Mathcad resources.
6. Tests must compile against public APIs (or crate-private modules for app
   unit tests where that is the existing convention). Prefer asserting exact
   variants/values over brittle formatted strings, except where formatting is
   the contract (CLI/display specs).
7. For floating-point results, use a documented helper with relative/absolute
   tolerance appropriate to the operation (usually `1e-12`); never use `==`
   on general computed floats unless the spec says exact/canonical.
8. Every package must report: existing tests audited, new tests added,
   spec bullets still uncovered, any implementation/spec discrepancies, and
   the exact commands/results run.
9. Run at minimum:
   - `cargo fmt --all --check`
   - `cargo clippy --workspace --all-targets -- -D warnings`
   - `cargo test --workspace`
   Run focused tests while iterating, but the final report must include the
   workspace checks. Keep `unsafe` forbidden and add no dependencies without
   explicit approval (test packages should normally need none).

## TDD policy

Because the M1–M5b stack is already implemented, most work here is **backward
conformance**: tests may start green and should prove behaviour/error/edge
contracts, not merely mirror implementation. True red-phase TDD applies to
newly accepted future slices; those will get a new spec file and separate
worker package before implementation.

When a conformance test fails:

- If the spec is clear and the implementation is wrong, report the minimal
  reproducer and do not weaken the assertion.
- If the spec is ambiguous, report the ambiguity; do not freeze either guess.
- If the existing test is wrong, report it rather than deleting/editing it
  outside your owned path.
