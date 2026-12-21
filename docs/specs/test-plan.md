# Conformance Test Work Packages

- **Status:** Active
- **Baseline:** `origin/main` at `dff687c`
- **Companion:** [`README.md`](README.md), crate specs in this directory

Each package is one worker, one branch/worktree, one PR. Workers add **new test
files only** (plus a short report in the PR body); do not modify production
code, existing test files, specs, manifests, or shared docs. If a package finds
an implementation bug, keep the failing test/reproducer and report it; do not
patch production code in the test-only PR.

## Sequencing and ownership

| Package | Spec | New test file(s) (owned) | Existing tests to audit |
|---|---|---|---|
| **TP-01 Units** | [`units.md`](units.md) | `crates/mathcrab-units/tests/conformance.rs` | `src/lib.rs` unit tests |
| **TP-02 Core values/ops** | [`core-value-eval.md`](core-value-eval.md) | `crates/mathcrab-core/tests/conformance_values_ops.rs` | `tests/value_model.rs`, `src/value.rs`, `src/numeric.rs`, `src/ops.rs` tests |
| **TP-03 Core eval/arrays/functions** | [`core-value-eval.md`](core-value-eval.md) | `crates/mathcrab-core/tests/conformance_eval_arrays_functions.rs` | `tests/arrays_ranges.rs`, `tests/functions.rs`, `src/eval.rs` tests |
| **TP-04 Parser** | [`parser.md`](parser.md) | `crates/mathcrab-parser/tests/conformance_extra.rs` | `tests/conformance.rs`, `tests/arrays_ranges.rs`, `tests/functions.rs`, `src/lib.rs` tests |
| **TP-05 Render** | [`render-layout.md`](render-layout.md) | `crates/mathcrab-render/tests/conformance_extra.rs` | `tests/layout.rs`, `src/lib.rs` tests |
| **TP-06 Document model / `.mcrab`** | [`document.md`](document.md) | `crates/mathcrab-document/tests/mcrab_conformance.rs` | `tests/mcrab.rs`, `src/lib.rs` tests |
| **TP-07 Document `.mcdx`** | [`document.md`](document.md) | `crates/mathcrab-document/tests/mcdx_conformance.rs` | `tests/mcdx.rs` |
| **TP-08 CLI** | [`cli.md`](cli.md) | `crates/mathcrab-cli/tests/conformance_cli.rs` | `tests/cli.rs`, `src/args.rs` tests, `src/eval.rs` tests, `src/render.rs` tests |
| **TP-09 App pure engine** | [`app.md`](app.md) | `crates/mathcrab-app/tests/conformance_domain_recalc.rs` | `domain.rs`, `dependency.rs`, `recalc.rs`, `scheduler.rs`, `evaluation_m3.rs`, `m3_headless.rs` tests |
| **TP-10 App editor/layout/io** | [`app.md`](app.md) | `crates/mathcrab-app/tests/conformance_editor_layout_io.rs` | `editor.rs`, `history.rs`, `session.rs`, `layout_map.rs`, `text_layout.rs`, `worksheet_authoring.rs`, `document_history.rs`, `document_io.rs`, `page_setup.rs`, `prefs.rs`, `view_model.rs`, `render_bridge.rs` tests |
| **TP-11 App export/UI** | [`app.md`](app.md) | `crates/mathcrab-app/tests/conformance_export_ui.rs` | `export.rs`, `platform.rs`, `app.rs`, `startup.rs` tests, `export_pdf_m5.rs`, `export_headless_m5.rs`, `m5b_polish.rs`, `authoring_*`, `editor_headless.rs`, `headless_smoke.rs` |
| **TP-12 Testkit** | [`testkit.md`](testkit.md) | `crates/mathcrab-testkit/tests/conformance_extra.rs` | `tests/generators.rs`, `tests/harness.rs`, `tests/rng_and_source.rs` |

Notes:

- TP-02 and TP-03 own different `mathcrab-core` test files and may run in
  parallel; do not edit shared files.
- TP-06 and TP-07 own different `mathcrab-document` test files and may run in
  parallel.
- App packages TP-09/10/11 must not touch each other's files; shared app modules
  are read-only. Prefer pure-module tests; only TP-11 may add new headless
  `egui_kittest` tests if a spec bullet cannot be covered by pure modules.
- TP-12 can start immediately and may add deterministic regression seeds and
  harness checks used by other packages, but must not change existing APIs.

## Priority order

Workers can claim packages in parallel by crate boundaries. Recommended queue:

1. **P0:** TP-01, TP-02, TP-03, TP-04, TP-06, TP-07, TP-08 — pure calculation,
   parsing, document format, CLI contracts.
2. **P1:** TP-05, TP-09, TP-10 — render geometry, incremental engine, editor/
   layout/document lifecycle.
3. **P2:** TP-11, TP-12 — export/headless GUI and cross-cutting generated
   property corpus (valuable but heavier / higher flake risk).

## What each worker must deliver

1. **Coverage audit** in the PR body: list existing tests reviewed and the spec
   bullets that were already covered vs uncovered.
2. **New conformance tests** in the owned new test file(s). Typical target:
   every behavioural bullet and table row in the assigned spec has at least
   one test or is explicitly marked covered by an existing test. Include:
   - normal vectors,
   - boundary values/limits,
   - malformed input and every specified error variant/category,
   - determinism and round-trip/invariant checks where applicable,
   - no-panic checks for hostile/deep inputs.
3. **Discrepancy report:** failing test/reproducer and expected-vs-actual when
   implementation and spec disagree; do not weaken assertions or edit code.
4. **Verification:** run focused tests, then `cargo fmt --all --check`,
   `cargo clippy --workspace --all-targets -- -D warnings`, and
   `cargo test --workspace`. Report exact commands and exit statuses.

## Definition of done for a package

- Only owned new test files changed (plus no production/spec/manifest edits).
- No test depends on wall clock, network, display/GPU, external printers, system
  fonts, or user files; synthetic fixtures/tempdirs only.
- Tests use descriptive names and fail with useful diagnostics.
- All workspace checks pass on a clean checkout of the base branch. If a real
  spec violation prevents green, the PR clearly reports it as a blocker rather
  than hiding it.
