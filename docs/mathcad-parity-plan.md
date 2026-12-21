# Mathcrab Full Mathcad Parity Plan (`WP-23` – `WP-44`)

This document explains why **Mathcrab v0.1.0** still lacks many features of PTC Mathcad Prime, catalogs the complete feature gap across engine, document, plot, rich-text, and UI subsystems, and lays out a **22-ticket, multi-agent-ready work-package backlog (`WP-23` – `WP-44`, Issues `#93` – `#114`)** designed so humans and AI agents can work through the roadmap one ticket at a time—and in parallel where path boundaries do not overlap.

> **Clean-room policy ([CONTRIBUTING.md](../CONTRIBUTING.md#clean-room-policy)):**
> Mathcrab is an independent Rust re-implementation. Describe observable mathematical and worksheet behavior in original words; **never** copy code, XAML, icons, assets, screenshots, or documentation text from PTC Mathcad into this repository.

---

## 1. Why so much of Mathcad is not in v0.1.0 yet

Mathcrab's initial phase (`WP-01` – `WP-22` plus conformance test packages `TP-01` – `TP-12`) was deliberately scoped in [`docs/plan.md`](plan.md) and [`docs/roadmap.md`](roadmap.md) to deliver a **working, well-tested vertical slice first (v0.1.0)**:

- Core SI/imperial unit algebra (`mathcrab-units`)
- Basic scalar, complex, vector, matrix, range, and user-function evaluation (`mathcrab-core`)
- Linear expression parser (`mathcrab-parser`) and box layout engine (`mathcrab-render`)
- Native `.mcrab` v0 format + read-only `.mcdx` subset importer (`mathcrab-document`)
- Headless CLI (`mathcrab`) and first desktop shell (`mathcrab-app`, recently upgraded with 2D inline editing & Mathcad Ribbon in PR #92)

Everything beyond that vertical slice—roughly **80–85% of a full Mathcad Prime feature set** (symbolic algebra/calculus/transforms, numerical calculus, programming blocks, nonlinear & ODE solve blocks, ~400+ engineering functions across statistics/fitting/FFT/signal/Bessel/finance, 2D/Polar/Contour/3D plots, rich text formatting with embedded inline math, headers/footers, collapsible areas, input tables, multi-document tabs, calculation settings `ORIGIN`/`TOL`/`CTOL`, unit systems, file I/O, interactive controls, and full `.mcdx` round-trip)—was explicitly deferred under **Next / Later** in [`docs/roadmap.md`](roadmap.md) and had **not yet been broken down into claimable work-package issues**.

This plan turns that entire gap into an actionable, dependency-ordered backlog compatible with [`tools/agent_coord.py`](../tools/agent_coord.py).

---

## 2. Complete Feature Parity Matrix (Mathcad Prime vs. Mathcrab)

| Subsystem / Ribbon Tab | Present in v0.1.0 (+ PR #92) | Still Missing (Target Work Package) |
|---|---|---|
| **Math — Operators** | `+`, `-`, `*`, `/`, `^`, `√`, `ⁿ√`, `|x|`, `()`, `:=`, `=`, `[i]`, `a..b`, comparisons, `∧`/`∨`/`¬` | `n!`, `%`, `∠`, `x̄`, `Mᵀ`, `M⁻¹`, `|M|` det, `×` cross, `M^<r>`/`M^<c>`, vectorize `→`, `∑v`, `⊕`, `∈`, `≡` global define, equation break (`WP-23`, `WP-31`, `WP-40`) |
| **Math — Calculus** | None | Numeric & symbolic `d/dx`, `dⁿ/dxⁿ`, `∂/∂x`, definite/indefinite `∫`, `∑`, `∏`, `lim` (two-sided/left/right), `∇` gradient (`WP-24`, `WP-30`, `WP-31`, `WP-40`) |
| **Math — Programming** | None | Vertical program blocks, `←` local assignment, `if`/`else if`/`also if`/`else`, `for`, `while`, `break`, `continue`, `return`, `try`/`on error` (`WP-25`, `WP-31`, `WP-40`) |
| **Math — Symbolics (`→`)** | RFC 0004 design only | Pure-Rust `mathcrab-symbolic` CAS + keywords (`simplify`, `expand`, `factor`, `collect`, `coeffs`, `substitute`, `parfrac`, `combine`, `float`, `explicit`, `assume`, `solve`, `series`, `limit`, `rewrite`, `confrac`, `laplace`, `fourier`, `ztrans`) & modifiers (`fully`, `all`, `max`, `raw`, `complex`, `real`, `domain`, `using`) (`WP-29`, `WP-30`, `WP-31`, `WP-40`) |
| **Math — Solvers & Solve Blocks** | None | `root`, `polyroots`, Solve Block container (`Find`, `Minerr`, `Minimize`, `Maximize`), ODE solvers (`rkfixed`, `Rkadapt`, `Adams`, `Radau`, `Odesolve`) (`WP-28`, `WP-33`, `WP-41`) |
| **Functions Tab** | ~20 basic math functions | ~250+ core engineering functions: full hyperbolic/trig, Bessel/Airy, Gamma/Beta/orthogonal polynomials, strings, finance, statistics, probability distributions (`d*`/`p*`/`q*`/`r*`), splines/curve fitting/smoothing, FFT & signal windows + searchable `Functions` Ribbon & side panel (`WP-26`, `WP-27`, `WP-42`) |
| **Matrices/Tables Tab** | `Ctrl+M` basic 2×2 matrix literal | Linear algebra (`det`, `tr`, `rref`, `rank`, `lu`, `qr`, `cholesky`, `svd`, `eigenvals`, `eigenvecs`, `lsolve`, `geninv`, norms, conditioning, `submatrix`, `augment`, `stack`, sorting/lookup), Input Tables (`SpecTable` with header + unit row), visual `M×N` picker & row/col buttons (`WP-23`, `WP-33`, `WP-40`, `WP-41`) |
| **Plots Tab** | None | 2D XY Plot (multi-trace, log/linear, unit-aware axes, markers, styles), Polar Plot, Contour Plot, interactive 3D Surface/Mesh/Scatter Plot + vector PDF export (`WP-35`, `WP-36`, `WP-37`) |
| **Math Formatting Tab** | General/Decimal/Scientific/Engineering, precision, simplified SI units | Per-region `ResultFormat` overrides (Fraction/mixed numbers, Percent, Radix `Dec`/`Bin`/`Oct`/`Hex`, Complex `i`/`j`/Polar, Zero/Complex/Exp thresholds, Matrix display/expand/indices), identifier label styling (`Variable`/`Unit`/`Constant`/`Function`/`System`/`Keyword`) (`WP-32`, `WP-40`) |
| **Text Formatting Tab** | Plain text boxes & full-width text blocks | Rich text runs (font, size, B/I/U/S, sub/superscript, color, highlight), alignment, bullets & numbered lists, text styles, hyperlinks (`Ctrl+K`), **inline embedded math inside text paragraphs**, Find & Replace (`Ctrl+F`/`Ctrl+H`) (`WP-38`, `WP-39`) |
| **Calculation Tab** | Auto-recalc + `F5` | `ORIGIN` (`0`/`1`), `TOL`, `CTOL`, `Random Seed`, `Auto Calculation` toggle, `Disable Region`, `Stop All`, Unit Systems (`SI`/`USCS`/`CGS`/`Custom`), Error Tracing (`First`/`Prev`/`Next`/`Last Error`) (`WP-32`, `WP-41`) |
| **Document Tab** | Single doc, Letter/A4, margins, grid, PDF export | Multi-document tabs, Page View vs Draft View, Grid Size (`Standard`/`Fine`), Headers & Footers (Page Number, File Name/Path, Saved Date, different first page), Collapsible Areas (with lock), Page Breaks, Images, Region Align & Separate Regions (`WP-33`, `WP-41`) |
| **Input/Output Tab** | Open/Save `.mcrab`, CLI `.mcdx` convert | `READCSV`/`WRITECSV`/`READPRN`/`READTEXT`/`READEXCEL`/`READIMAGE`, Include Worksheet regions, interactive Input Controls (Slider, CheckBox, ComboBox, TextBox, RadioButton), direct `.mcdx` open in GUI, HTML/RTF export (`WP-34`, `WP-42`, `WP-43`) |

---

## 3. Dependency Graph

```mermaid
flowchart TD
    WP23["#93 WP-23 (ready)<br/>Extended Ops & LinAlg"]
    WP24["#94 WP-24<br/>Numeric Calculus"]
    WP25["#95 WP-25<br/>Programming Blocks"]
    WP26["#96 WP-26<br/>Stdlib Pt 1"]
    WP27["#97 WP-27<br/>Stdlib Pt 2"]
    WP28["#98 WP-28<br/>Solvers & Solve Blocks"]

    WP29["#99 WP-29 (ready)<br/>Symbolic Core S0+S1"]
    WP30["#100 WP-30<br/>Symbolic Calc & Solvers S2"]
    WP31["#101 WP-31<br/>Parser & Render Expansion"]

    WP32["#102 WP-32 (ready)<br/>Calc Settings & Unit Systems"]
    WP33["#103 WP-33<br/>Doc Regions & Headers"]
    WP34["#104 WP-34 (ready)<br/>File I/O Crate"]

    WP35["#105 WP-35 (ready)<br/>2D XY & Polar Plot Engine"]
    WP36["#106 WP-36<br/>Interactive 2D/Polar Plots UI"]
    WP37["#107 WP-37<br/>Contour & 3D Plots"]

    WP38["#108 WP-38<br/>Rich Text & Embedded Math Model"]
    WP39["#109 WP-39<br/>Rich Text UI & Find/Replace"]
    WP40["#110 WP-40<br/>2D Editor & Math Tabs"]
    WP41["#111 WP-41<br/>Doc/Calc Tabs & Multi-Doc"]
    WP42["#112 WP-42<br/>Functions Browser & Controls"]
    WP43["#113 WP-43<br/>Direct .mcdx & HTML/RTF Export"]
    WP44["#114 WP-44<br/>End-to-End Parity Suite"]

    WP23 --> WP24 --> WP25
    WP23 --> WP26 --> WP27
    WP23 --> WP28
    WP24 --> WP28

    WP29 --> WP30
    WP23 --> WP31
    WP24 --> WP31
    WP25 --> WP31
    WP29 --> WP31

    WP32 --> WP33 --> WP38 --> WP39
    WP35 --> WP36 --> WP37
    WP33 --> WP36

    WP31 --> WP40
    WP32 --> WP40
    WP28 --> WP41
    WP32 --> WP41
    WP33 --> WP41
    WP26 --> WP42
    WP27 --> WP42
    WP34 --> WP42
    WP41 --> WP42

    WP31 --> WP43
    WP32 --> WP43
    WP33 --> WP43
    WP35 --> WP43
    WP38 --> WP43

    WP36 --> WP44
    WP37 --> WP44
    WP39 --> WP44
    WP40 --> WP44
    WP41 --> WP44
    WP42 --> WP44
    WP43 --> WP44
```

---

## 4. Ticket Index & Strict Path Ownership Map

### Start Now — 5 Parallel `status:ready` Tracks (Zero File Overlap)

| WP | Issue | Track | Owned Paths | Summary |
|---|---|---|---|---|
| **WP-23** | [#93](https://github.com/LPuehringerStudent/Mathcrab/issues/93) | `track:core` | `crates/mathcrab-core/src/{ast,ops,eval,value,linalg}.rs` | Factorial, `%`, `∠`, conjugate, transpose, det, inverse, cross, row/col, vectorize, linear algebra (`lu`/`qr`/`svd`/`eigen*`/`lsolve`), lookup/sort |
| **WP-29** | [#99](https://github.com/LPuehringerStudent/Mathcrab/issues/99) | `track:core` | NEW `crates/mathcrab-symbolic/**` | RFC 0004 `WP-S0` + `WP-S1`: canonical `SymbolicExpr`, exact rationals, polynomial core, assumptions, `simplify`/`expand`/`factor`/`collect`/`coeffs`/`substitute`/`parfrac`/`combine`/`float`/`explicit`/`assume` |
| **WP-32** | [#102](https://github.com/LPuehringerStudent/Mathcrab/issues/102) | `track:document`, `track:units` | `crates/mathcrab-document/src/{lib,mcrab,settings}.rs`, `crates/mathcrab-units/src/{systems,lib}.rs` | `ORIGIN`, `TOL`, `CTOL`, unit systems (`SI`/`USCS`/`CGS`/`Custom`), full `ResultFormat` schema (radix, complex, thresholds, matrix display) |
| **WP-34** | [#104](https://github.com/LPuehringerStudent/Mathcrab/issues/104) | `track:core` | NEW `crates/mathcrab-io/**` | Sandboxed `READCSV`/`WRITECSV`/`READPRN`/`READTEXT`/`READEXCEL`/`READIMAGE` crate |
| **WP-35** | [#105](https://github.com/LPuehringerStudent/Mathcrab/issues/105) | `track:render` | NEW `crates/mathcrab-plot/**` | Pure toolkit-free 2D XY & Polar plot auto-sampling, unit-aware axes, log scales, ticks, and deterministic `PlotDrawOp`s |

### Sequenced `status:backlog` Queue (Coordinator Moves to `status:ready` as Blockers Merge)

| Phase | WP | Issue | Blocked By | Track | Summary |
|---|---|---|---|---|---|
| **A — Engine** | WP-24 | [#94](https://github.com/LPuehringerStudent/Mathcrab/issues/94) | #93 | `track:core` | Numeric derivatives (`d/dx`, `∂/∂x`), definite integrals (`∫`), `∑`, `∏`, `∇` |
| **A — Engine** | WP-25 | [#95](https://github.com/LPuehringerStudent/Mathcrab/issues/95) | #94 | `track:core` | Program blocks (`←`, `if`/`else if`/`also if`/`else`, `for`, `while`, `break`, `continue`, `return`, `try`/`on error`) |
| **A — Engine** | WP-26 | [#96](https://github.com/LPuehringerStudent/Mathcrab/issues/96) | #93 | `track:core` | Stdlib Part 1: hyperbolic/trig, special/Bessel/Airy, strings, piecewise, finance + `FunctionDoc` registry |
| **A — Engine** | WP-27 | [#97](https://github.com/LPuehringerStudent/Mathcrab/issues/97) | #96 | `track:core` | Stdlib Part 2: statistics, probability (`d*`/`p*`/`q*`/`r*`), splines/fitting/smoothing, FFT & signal |
| **A — Engine** | WP-28 | [#98](https://github.com/LPuehringerStudent/Mathcrab/issues/98) | #93, #94 | `track:core` | `root`, `polyroots`, Solve Blocks (`Find`/`Minerr`/`Minimize`/`Maximize`), ODE solvers (`rkfixed`/`Rkadapt`/`Adams`/`Radau`/`Odesolve`) |
| **B — Symbolics** | WP-30 | [#100](https://github.com/LPuehringerStudent/Mathcrab/issues/100) | #99 | `track:core` | RFC 0004 `WP-S2`: symbolic diff/integrate, `series`, `limit`, `solve`, `rewrite`, `confrac`, `laplace`/`fourier`/`ztrans` |
| **B — Symbolics** | WP-31 | [#101](https://github.com/LPuehringerStudent/Mathcrab/issues/101) | #93, #94, #95, #99 | `track:parser` | Parser, 2D `mathcrab-render` boxes, and CLI for calculus, programming, extended ops, and symbolic `→` arrows |
| **C — Document** | WP-33 | [#103](https://github.com/LPuehringerStudent/Mathcrab/issues/103) | #102 | `track:document` | Headers & footers (dynamic fields), collapsible areas, page breaks, images, input tables, solve blocks, includes |
| **D — Plots** | WP-36 | [#106](https://github.com/LPuehringerStudent/Mathcrab/issues/106) | #105, #103 | `track:app` | Interactive 2D XY & Polar plot regions, `Plots` Ribbon tab, inline axis placeholders, vector PDF export |
| **D — Plots** | WP-37 | [#107](https://github.com/LPuehringerStudent/Mathcrab/issues/107) | #105, #106 | `track:app` | Contour plots (marching squares) & rotatable 3D surface/mesh/scatter plots |
| **E — Rich Text & UI** | WP-38 | [#108](https://github.com/LPuehringerStudent/Mathcrab/issues/108) | #103 | `track:document` | Rich text document model (styles, lists, hyperlinks) & inline embedded math inside paragraphs |
| **E — Rich Text & UI** | WP-39 | [#109](https://github.com/LPuehringerStudent/Mathcrab/issues/109) | #108 | `track:app` | `Text Formatting` Ribbon tab, rich text & embedded math editing, hyperlinks, Find & Replace (`Ctrl+F`/`H`), PDF export |
| **E — Rich Text & UI** | WP-40 | [#110](https://github.com/LPuehringerStudent/Mathcrab/issues/110) | #101, #102 | `track:app` | 2D structural editor for calculus, programming, symbolic `→` stacks, `Matrices/Tables` & `Math Formatting` tabs |
| **E — Rich Text & UI** | WP-41 | [#111](https://github.com/LPuehringerStudent/Mathcrab/issues/111) | #98, #102, #103 | `track:app` | `Document` & `Calculation` tabs, multi-doc tabs, Draft View, headers/footers UI, collapsible areas, Solve Block UI, Error Tracing |
| **E — Rich Text & UI** | WP-42 | [#112](https://github.com/LPuehringerStudent/Mathcrab/issues/112) | #96, #97, #104, #111 | `track:app` | `Functions` Browser panel, `Input/Output` Ribbon tab, `mathcrab-io` wiring, interactive Slider/CheckBox/ComboBox controls |
| **F — Interop & QA** | WP-43 | [#113](https://github.com/LPuehringerStudent/Mathcrab/issues/113) | #101, #102, #103, #105, #108 | `track:document` | Direct `.mcdx` open in GUI, expanded `math50`/`worksheet50` importer, HTML & RTF export |
| **F — Interop & QA** | WP-44 | [#114](https://github.com/LPuehringerStudent/Mathcrab/issues/114) | #106, #107, #109–#113 | `track:app` | Showcase engineering worksheets, differential numeric-vs-symbolic conformance tests, and visual regression proof |

---

## 5. Quickstart for Group Members & Other Agents

Any contributor or autonomous agent can pick up an unclaimed ticket immediately using the repository's GitHub coordination CLI:

```bash
# 1. List unclaimed status:ready work packages
python3 tools/agent_coord.py next

# 2. Claim a ticket and spin up an isolated git worktree + branch
python3 tools/agent_coord.py start 93 --agent <your-agent-id>

# 3. Post milestone progress (renews the 8-hour lease)
python3 tools/agent_coord.py progress 93 --agent <your-agent-id> --message "linalg decompositions done; adding unit tests"

# 4. Run required workspace checks before opening your PR
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps
cargo test --workspace

# 5. Open a focused PR with `Closes #<issue>` and submit via coordinator
python3 tools/agent_coord.py submit 93 --agent <your-agent-id> --pr https://github.com/LPuehringerStudent/Mathcrab/pull/<pr> --message "Ready for review"
```

### Handoff & Unblocking Protocol
- When a PR merges and closes an issue, the coordinator checks the dependency table above and moves newly unblocked tickets from `status:backlog` → `status:ready` (`gh issue edit <n> --remove-label status:backlog --add-label status:ready`).
- Never edit outside your ticket's **Owned paths**; if a shared manifest (`Cargo.toml` workspace root) or cross-crate hook is needed, document the exact diff needed in the PR body or issue comments.
