# Roadmap

See [`plan.md`](plan.md) for the v0.1.0 work-package protocol and
[`mathcad-parity-plan.md`](mathcad-parity-plan.md) for the complete **Mathcad Prime
parity roadmap (`WP-23` – `WP-44`, Issues `#93` – `#114`)**, feature gap matrix,
dependency graph, and multi-agent claim queue.

Rough milestones; order and scope will change as the project evolves.

The 0.1, 0.2 and 0.3 milestones below are planning labels. Their finished items all
shipped together in the first usable release, **v0.1.0**; see
[`../CHANGELOG.md`](../CHANGELOG.md).

## 0.1 – Calculation engine
- [x] Workspace skeleton, CI
- [x] SI dimensions and basic units
- [x] Text parser: arithmetic, definitions, implicit multiplication
- [x] Full unit library (prefixes, imperial units, display-unit conversion)
- [x] Built-in functions (`sin`, `sqrt`, `ln`, …)
- [x] User-defined functions and lexical scoping
- [x] Complex numbers and the canonical value model
- [x] Vectors, matrices, range variables

## 0.2 – Worksheet
- [x] Worksheet file format (versioned, diff-friendly `.mcrab`)
- [x] Dependency-aware recalculation (incremental, with stale/pending/error states)
- [x] Error reporting attached to regions

## 0.3 – Desktop app
- [x] Choose GUI toolkit (egui/eframe; RFC 0003)
- [x] Math typesetting layout boxes (`mathcrab-render`)
- [x] Math editing: linear text input with live typeset display, templates, undo/redo
- [x] Text regions, pages, page setup, printing / PDF export
- [x] Mathcad-style worksheet layout: grid page, borderless regions, inline results
- [x] Own visual identity: logo, splash, app/file icons, UI icon set, theme (see [`assets.md`](assets.md))
- [x] Release workflow: tagged builds for Linux, Windows and macOS (see [`release.md`](release.md))

## 0.4 – Mathcad-grade UX & core parity (in progress / `WP-23` – `WP-44`)
- [ ] Structural (2D) WYSIWYG math editing, Mathcad shortcuts, derived SI display & tabbed Ribbon (PR #92)
- [ ] Extended math/matrix operators & linear algebra (`WP-23`, #93)
- [ ] Numeric calculus (`d/dx`, `∂/∂x`, `∫`, `∑`, `∏`, `∇`) (`WP-24`, #94)
- [ ] Worksheet programming blocks (`←`, `if`/`else if`/`also if`, `for`, `while`, `try`/`on error`) (`WP-25`, #95)
- [ ] Full engineering function library: special/Bessel/finance/stats/probability/fitting/FFT (`WP-26` #96, `WP-27` #97)
- [ ] Numerical solvers & Solve Blocks (`root`, `polyroots`, `Find`, `Minimize`, `Maximize`, `Odesolve`) (`WP-28`, #98)
- [ ] Symbolic engine, keywords & modifiers per RFC 0004 (`WP-29` #99, `WP-30` #100, `WP-31` #101)
- [ ] Calculation settings (`ORIGIN`, `TOL`, `CTOL`), unit systems (`SI`/`USCS`/`CGS`) & full result formatting (`WP-32`, #102)
- [ ] Document regions: headers/footers, collapsible areas, page breaks, images, input tables, includes (`WP-33`, #103)
- [ ] Sandboxed file I/O (`READCSV`, `READEXCEL`, `READPRN`, `READIMAGE`) (`WP-34`, #104)
- [ ] Plots: 2D XY, Polar, Contour & interactive 3D plots (`WP-35` #105, `WP-36` #106, `WP-37` #107)
- [ ] Rich text formatting, inline embedded math in text, hyperlinks & Find/Replace (`WP-38` #108, `WP-39` #109)
- [ ] Complete Mathcad Ribbon tabs, multi-document tabs, Draft View, Functions Browser & Input Controls (`WP-40` #110, `WP-41` #111, `WP-42` #112)
- [ ] Direct `.mcdx` open in desktop app, expanded `math50`/`worksheet50` import & HTML/RTF export (`WP-43`, #113)
- [ ] End-to-end Mathcad parity conformance & visual regression suite (`WP-44`, #114)

## Later
- [ ] Signed binaries and installers (`.msi`, `.dmg`/`.app`, AppImage/Flatpak)
- [ ] WebAssembly / browser version
- [ ] Import of other worksheet formats where legally possible
