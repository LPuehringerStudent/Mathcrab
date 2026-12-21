# Agent Instructions (`AGENTS.md`)

Read this file first before planning, designing, or implementing any feature in Mathcrab.

## 1. Mandatory Reference Source Rule (READ FIRST)

Mathcrab is a full Rust rewrite of **PTC Mathcad Prime**. We have authorization from PTC to use the Mathcad Prime reference source tree directly as our implementation reference.

- **ALWAYS consult the Mathcad reference source code** before implementing, extending, or modifying any Mathcad-parity feature (operators, math evaluation, symbolic keywords/modifiers, functions, numerical solvers, plots, rich text, document regions, `.mcdx` schemas, result formatting, keyboard shortcuts, and Ribbon UI).
- Typical local reference paths to check first:
  - `../mathcad-prime-12/` (e.g. `managed/`, `mixed/`, `native/`, `schemas/prime12/`, `notes/`)
  - `../Mathcrab-decompile/` (notes, schemas, decompiled reference trees)
- **HARD STOP if source is missing:** If you cannot find the Mathcad reference source tree on disk, **STOP immediately and ask the user where to find the source code before continuing.** Do **not** guess, approximate, or invent Mathcad behavior without inspecting the reference source first.
- Verify exact operator semantics, edge cases, default settings (`ORIGIN`, `TOL`, `CTOL`, formatting defaults, unit systems), keyboard shortcuts, and UI layouts directly against the reference source (and against a live Mathcad Prime install when available) before writing Rust code.

## 2. Architecture & Code Rules

- **Pure Rust rewrite:** Implement features natively in idiomatic, safe Rust across the workspace crates (`mathcrab-units`, `mathcrab-core`, `mathcrab-parser`, `mathcrab-document`, `mathcrab-render`, `mathcrab-cli`, `mathcrab-app`, `mathcrab-testkit`, plus new crates such as `mathcrab-symbolic`, `mathcrab-plot`, `mathcrab-io`).
- **No `unsafe`:** `unsafe_code = "forbid"` is enforced workspace-wide.
- **GUI boundary:** Inside `crates/mathcrab-app`, only `src/app.rs` may depend on `egui`/`eframe`; keep all domain, editor, layout, plotting, formatting, and I/O modules pure and unit-testable without a display.
- **Public API docs:** Document all public items; CI runs `RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps`.
- **Dependencies:** Prefer minimal, well-maintained crates; justify any new dependency in the PR body.

## 3. Multi-Agent Ticket Workflow (`tools/agent_coord.py`)

Active work packages live in GitHub Issues (`WP-23` – `WP-44`, indexed in [`docs/mathcad-parity-plan.md`](docs/mathcad-parity-plan.md) and [`docs/plan.md`](docs/plan.md)):

```bash
# Discover unclaimed status:ready work packages
python3 tools/agent_coord.py next

# Claim a ticket and create an isolated worktree + branch
python3 tools/agent_coord.py start <issue-number> --agent <your-agent-id>

# Post milestone updates (renews the 8-hour claim lease)
python3 tools/agent_coord.py progress <issue-number> --agent <your-agent-id> --message "..."

# Submit PR when ready
python3 tools/agent_coord.py submit <issue-number> --agent <your-agent-id> --pr <pr-url> --message "..."
```

- Work only in your isolated worktree/branch and stay strictly inside your issue's **Owned paths**.
- Never push directly to `main`; open a PR with `Closes #<issue>`.

## 4. Required Verification Before Opening a PR

Run all workspace checks and confirm exit code `0`:

```bash
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps
cargo test --workspace
```

For user-visible changes, update `CHANGELOG.md` under `## [Unreleased]` and visually verify GUI changes in the running `mathcrab-app` binary.
