# Mathcrab rewrite — detailed implementation plan & work-package map

This is the working plan for the Rust rewrite. It is intentionally more specific than
[`roadmap.md`](roadmap.md): every active work package has a **GitHub issue**, a **strict
path ownership boundary**, **dependencies**, and **acceptance criteria**. The goal is to
let several agents/humans work in parallel on isolated git worktrees without overlapping
edits or merge conflicts.

Read [`CONTRIBUTING.md`](../CONTRIBUTING.md), [`docs/architecture.md`](architecture.md)
and the relevant RFCs in `docs/rfcs/` before claiming work. The decompiled Mathcad
reference notes live in the private sibling repo (`Mathcrab-decompile/notes/` and
`Mathcrab-decompile/native/`); use them for behaviour, never copy proprietary code or
assets into this repository.

## 1. Ground rules for parallel work

1. **One work package = one GitHub issue = one branch = one worktree = one PR.** Never
   work in the shared checkout.
2. **Stay inside owned paths.** Only edit paths listed under your issue's *Owned paths*.
   If you need a change outside them, comment on the issue (or open a new issue) instead
   of editing. This is what prevents overlapping work.
3. **Ready queue vs backlog.** Only issues labelled `status:ready` may be claimed.
   `status:backlog` issues are blocked by another work package/RFC; wait for the blocker
   to merge, then claim. The coordinator moves issues between `backlog` → `ready` when
   unblocked.
4. **Claim before editing** with a stable agent id:
   ```bash
   python3 tools/agent_coord.py next
   python3 tools/agent_coord.py start <issue-number> --agent <agent-id>
   ```
   `start` creates a dedicated worktree under `/tmp/opencode/agent-<agent-id>-issue-<n>`
   on a `wp/issue-<n>-<slug>` branch from `origin/main`, and posts a lease comment. The
   claim is exclusive; a second agent gets an error until the lease expires or the
   coordinator explicitly hands it over (`--steal`).
5. **Keep the lease fresh.** Post `progress` at milestones (or at least every ~2 h):
   ```bash
   python3 tools/agent_coord.py progress <issue> --agent <agent-id> --message "units table done; tests passing"
   ```
   If stuck: `block <issue> --agent <id> --reason "..."`; if stopping:
   `release <issue> --agent <id> --reason "handoff"`; when the PR is open:
   `submit <issue> --agent <id> --pr <pr-url> --message "..."`.
6. **Branches and PRs:** branch from up-to-date `origin/main`, one focused change, run
   `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`,
   `cargo test --workspace`; link `Closes #<issue>` in the PR body. At least one approval
   is required; do not push to `main`, do not force-push after review without a comment.
   The coordinator merges and updates roadmap/changelog/shared docs where needed.
7. **No `unsafe`** (`unsafe_code = "forbid"` in workspace lints), public items documented,
   new dependencies justified in the PR body (few, well-maintained, minimal features).
8. **Tests are part of the build.** Every behaviour change adds/updates tests; use
   synthetic fixtures in-repo, never proprietary `.mcdx` worksheets or assets.
9. **Toolchain/dependency policy:** the workspace tracks latest stable Rust (`rust-toolchain.toml` = `stable`) and prefers the **latest compatible crate versions** even when they raise MSRV. Workspace MSRV is currently **1.96** (required by the RFC 0003 GUI/text stack: egui 0.38 needs 1.95; parley/fontique 0.14 needs 1.96); bump it only when a chosen dependency requires it and record the reason in the PR. Keep `Cargo.lock` committed and review dependency additions.
10. **Shared/coordinator files** — do not edit unless your issue explicitly lists them:
   `Cargo.toml` (workspace root), `Cargo.lock`, `README.md`, `CONTRIBUTING.md`,
   `CHANGELOG.md`, `docs/roadmap.md`, `docs/architecture.md`, `docs/plan.md`,
   `docs/rfcs/README.md`, `.github/**`, `tools/**`. If a new workspace member/dependency
   genuinely requires a root manifest change, mention it in the PR and keep the diff
   minimal; the coordinator resolves shared-file ordering on merge.

## 2. Path ownership map

This map is the conflict-avoidance contract. A path is *owned* by the listed work
package while that WP is active; no two active WPs overlap.

| Path / glob | Owner (active WP / status) | Notes |
|---|---|---|
| `crates/mathcrab-units/**` | **WP-02 (#4)** — ready | Units and conversions only; no other crate edits |
| `crates/mathcrab-core/**, crates/mathcrab-parser/**, crates/mathcrab-render/**, crates/mathcrab-cli/** | **WP-01 (#3, PR #2)** — locked in review | Freed to next core/render/cli WP after PR #2 merges |
| `crates/mathcrab-document/**` | **WP-03 (#5)** — backlog, blocked by WP-01 | `.mcdx` importer + synthetic test fixtures; owns its crate Cargo.toml |
| `crates/mathcrab-render/**`, `docs/typesetting.md` | **WP-04 (#6)** — backlog, blocked by WP-01 | Box-layout model; render crate only |
| `docs/rfcs/0001-value-model.md` | **WP-05 (#7)** — ready | Docs only, no code |
| `docs/rfcs/0002-worksheet-format.md` | **WP-06 (#8)** — ready | Docs only, no code |
| `docs/rfcs/0003-gui-toolkit.md` | **WP-07 (#9)** — ready | Docs only, no code |
| `crates/mathcrab-cli/**`, `examples/worksheets/**` | **WP-08 (#10)** — backlog, blocked by WP-01 + WP-03 | Headless runner/check/import CLI |
| Core value/complex implementation | **WP-09 (#11)** — backlog, blocked by WP-05 + WP-01 | Exclusive core lock when active; files per RFC |
| Matrix/vector/range implementation | **WP-10 (#12)** — backlog, blocked by WP-05 + WP-09 | Serialized after WP-09 |
| User-defined functions/scopes | **WP-11 (#13)** — backlog, blocked by WP-05 + WP-09 + WP-10 | Serialized after WP-10 |
| `crates/mathcrab-app/**` | unassigned (future WP after WP-07) | GUI implementation after toolkit RFC |
| `tools/**`, `.github/**`, root docs, manifests | coordinator | Only coordinator edits; workers report needed changes in issues |

### Dependency graph

```
WP-01 (#3/PR2, in review) ──┐
                            ├─> WP-03 (#5 mcdx) ──┐
WP-02 (#4 units, ready) ────┘                      ├─> WP-08 (#10 CLI)
                            └─> WP-04 (#6 render)  │
WP-05 (#7 value RFC, ready) ──> WP-09 (#11 complex) ──> WP-10 (#12 matrices/ranges) ──> WP-11 (#13 functions)
WP-06 (#8 format RFC, ready) ─────────────────────────────> future .mcrab implementation WP
WP-07 (#9 GUI RFC, ready) ──────────────────────────────────> future mathcrab-app WP
```

**Start now (parallel, zero path overlap):** WP-02 (units crate), WP-05 (RFC 0001),
WP-06 (RFC 0002), WP-07 (RFC 0003). **Locked until PR #2 merges:** anything touching
`core`/`parser`/`render`/`cli`. **Serialized core waves:** after WP-05 acceptance, WP-09,
then WP-10, then WP-11 — only one active at a time, with ownership reassigned in the issue
before starting.

## 3. Work packages

Each package below has its detailed brief on the linked GitHub issue. Issues are the
source of truth for status/claims; this section is the overview and ordering.

### WP-01 — Built-in functions and constants (#3, PR #2) — in review
- **Deliverable:** function-call AST/parser, Mathcad-style built-ins/constants (`sin`,
  `cos`, `sqrt`, `ln`, `log`, `exp`, `atan2`, `min`, `max`, ...), unit-aware `sqrt`, errors.
- **Owned paths:** `crates/mathcrab-core/src/ast.rs`, `crates/mathcrab-core/src/eval.rs`,
  `crates/mathcrab-parser/src/lib.rs`, `crates/mathcrab-render/src/lib.rs`, plus its
  changelog/roadmap lines (already in PR #2).
- **Acceptance:** PR #2 reviewed/merged, CI green. While in review, core/parser/render/cli
  paths are frozen.

### WP-02 — Complete units library expansion (#4) — ready, parallel
- **Deliverable:** SI base/derived, prefixes, US/CGS, angle units, lookup/conversion API,
  `UnitError`, comprehensive tests; keep existing API source-compatible.
- **Owned paths:** `crates/mathcrab-units/**` only.
- **Acceptance:** conversion and dimension tests; unknown/incompatible unit errors; CI green.
- **Out of scope:** affine temperature semantics (tracked by WP-05 RFC), parser/eval changes.

### WP-03 — `.mcdx` read-only importer (#5) — backlog (needs WP-01)
- **Deliverable:** `mathcrab-document::mcdx` reading zip/OPC `mathcad/worksheet.xml` into
  `Worksheet`/`RegionKind::Math(Statement)` / text placeholders; math50 subset parser
  (`real`, `id`, binary/unary `apply`, `define`, `eval`), `McdxError`, synthetic fixture
  tests. Coordinates from region `top`/`left`. Unsupported nodes return explicit error.
- **Owned paths:** `crates/mathcrab-document/**` (incl. crate `Cargo.toml` and tests).
- **Acceptance:** synthetic archive tests, error cases, CI green; PR lists supported nodes
  and limitations. No proprietary `.mcdx` committed.

### WP-04 — Typesetting box-layout engine (#6) — backlog (needs WP-01)
- **Deliverable:** structured layout tree (`Box`, `Row`, `Fraction`, scripts, radical,
  matrix) with metrics and `layout()`; keep `to_text()`; deterministic geometry tests;
  `docs/typesetting.md`.
- **Owned paths:** `crates/mathcrab-render/**`, `docs/typesetting.md`.
- **Acceptance:** fraction/script/radical/precedence tests; no GUI deps; CI green.

### WP-05 — RFC 0001: Value and numeric model (#7) — ready, parallel docs
- **Deliverable:** `docs/rfcs/0001-value-model.md`: `Value` design (real/complex/string/
  bool/matrix/range/function/error/units), precision/formatting, scoping/functions, error
  model, migration from `Quantity`-returning evaluator, impact on all crates, open
  questions + recommendation, phased breakdown.
- **Owned paths:** `docs/rfcs/0001-value-model.md` only.
- **Acceptance:** RFC reviewed/accepted; unlocks WP-09/10/11.

### WP-06 — RFC 0002: Native worksheet format `.mcrab` (#8) — ready, parallel docs
- **Deliverable:** `docs/rfcs/0002-worksheet-format.md`: plain/diff-friendly versioned
  format, document model mapping, round-trip/validation, compatibility/migrations,
  v0 schema example, relationship to `.mcdx` import.
- **Owned paths:** `docs/rfcs/0002-worksheet-format.md` only.
- **Acceptance:** RFC reviewed; drives future format implementation WP.

### WP-07 — RFC 0003: GUI toolkit and editor architecture (#9) — ready, parallel docs
- **Deliverable:** `docs/rfcs/0003-gui-toolkit.md`: comparison of egui/iced/slint/vello/
  xilem/gpui etc., recommendation, app/<->document/evaluator/render architecture,
  interaction/undo/printing requirements, milestone plan.
- **Owned paths:** `docs/rfcs/0003-gui-toolkit.md` only.
- **Acceptance:** decision table + recommendation; reviewed; no code.

### WP-08 — CLI worksheet runner and format commands (#10) — backlog (needs WP-01 + WP-03)
- **Deliverable:** preserve existing eval behavior; add `run`, `check`, `--mcdx`/`import`
  and `--format text|json` subcommands with clean exit codes/errors; integration tests.
- **Owned paths:** `crates/mathcrab-cli/**`, `examples/worksheets/**`.
- **Acceptance:** tests for success/error paths, malformed input never panics; CI green.

### WP-09 — Complex numbers / value-model implementation (#11) — backlog (needs RFC 0001 + WP-01)
- **Deliverable:** implement accepted RFC 0001 numeric/value changes (complex components,
  parser literals, complex builtins, units integration, display, CLI); tests and RFC
  conformance notes in PR.
- **Owned paths:** core/parser/render/units/cli files as specified in RFC; **exclusive
  core lock** — no other core WP active.
- **Acceptance:** RFC conformance review, full CI green; then release lock to WP-10.

### WP-10 — Vectors, matrices, range variables (#12) — backlog (needs WP-05 + WP-09)
- **Deliverable:** array/matrix/range values, indexing and operators, basic array builtins,
  range syntax/iteration, display, unit propagation; tests.
- **Owned paths:** as specified by RFC; **exclusive core lock after WP-09 merges**.
- **Acceptance:** RFC conformance, tests/CI; then release lock to WP-11.

### WP-11 — User-defined functions, lambdas, scoping (#13) — backlog (needs WP-05 + WP-10)
- **Deliverable:** function definition syntax/`f(x):=`, closures/lambdas if RFC includes,
  scopes, recursion limits, redefinition rules, unit-aware calls; tests.
- **Owned paths:** as specified by RFC; **exclusive core lock after WP-10 merges**.
- **Acceptance:** RFC conformance, tests/CI; unlocks downstream worksheet execution work.

### Future packages (open an issue when the blocker lands; do not start early)
- **WP-12+** `.mcrab` save/load implementation (after WP-06 RFC + WP-03 document model).
- **WP-13+** `mathcrab-app` implementation (after WP-07 RFC; owns `crates/mathcrab-app/**`).
- **WP-14+** Symbolic engine integration spike (Axiom/CAS comparison; docs/RFC first).
- **WP-15+** Validation/testkit crate and differential/property tests (own new
  `crates/mathcrab-testkit/**` only; workspace manifest update coordinated).

## 4. Coordination workflow (GitHub is the only message bus)

The helper `tools/agent_coord.py` (included in this PR) wraps `gh` and stores all state in
GitHub issue comments/labels. No local lock files or shared chat are needed.

```bash
python3 tools/agent_coord.py next                        # unclaimed status:ready work packages
python3 tools/agent_coord.py status                      # open work packages + active claims
python3 tools/agent_coord.py start <issue> --agent <id>  # claim + isolated worktree
python3 tools/agent_coord.py progress <issue> --agent <id> --message "..."
python3 tools/agent_coord.py block <issue> --agent <id> --reason "..."
python3 tools/agent_coord.py release <issue> --agent <id> --reason "..."
python3 tools/agent_coord.py submit <issue> --agent <id> --pr <url> --message "..."
```

- **Labels:** `work-package`; status `status:backlog`, `status:ready`, `status:claimed`,
  `status:blocked`, `status:review`; tracks `track:units`, `track:core`, `track:parser`,
  `track:document`, `track:render`, `track:cli`, `track:app`, `track:docs`.
- **Claim marker:** each claim/progress/block/release/submit comment carries a hidden
  `<!-- agent-coord:{...} -->` JSON marker plus a human-readable line. Default lease is
  8 hours; `progress` renews it. The latest event per agent determines active claims.
  Stale/expired leases may be taken over by the coordinator with `--steal` after comment.
- **Status transitions:** `backlog` → coordinator moves to `ready` once dependencies merge
  → worker claims (`claimed`) → blocked if needed (`blocked`) → PR opened (`review`) →
  merged/closed (`done`; branch/issue closes via `Closes #`).
- **Handoff:** always write a `progress` comment with what changed, files touched, tests
  run, next step, and blockers. If leaving the task, `release` with clear notes.
- **Escalation:** disagreement about an API/shared file/plan → comment on the WP issue
  tagging the coordinator; do not edit outside your owned paths.
- **Worktree hygiene:** remove your worktree when the PR is merged
  (`git worktree remove <path>`); keep branches short-lived; rebase on `origin/main`
  before requesting review.

## 5. Definition of done (every WP)

- [ ] Claim recorded and kept fresh; work done only in the agent's own worktree/branch.
- [ ] Changes confined to the issue's owned paths; shared-file needs reported, not edited.
- [ ] Tests added/updated; no `unsafe`; public APIs documented; dependency changes justified.
- [ ] `cargo fmt --all --check` passes.
- [ ] `cargo clippy --workspace --all-targets -- -D warnings` passes.
- [ ] `cargo test --workspace` passes.
- [ ] PR links `Closes #<issue>`, describes behaviour and limits; reviewed + merged.
- [ ] Worktree removed; issue closed; any newly unblocked WP issue moved to `ready` by
  coordinator.
