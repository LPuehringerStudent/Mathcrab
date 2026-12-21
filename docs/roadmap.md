# Roadmap

See [`plan.md`](plan.md) for the detailed work-package map, ownership boundaries and
agent/GitHub coordination protocol.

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

## Next
- [x] Release workflow: tagged builds for Linux, Windows and macOS (see [`release.md`](release.md))
- [ ] Structural (2D) WYSIWYG math editing
- [ ] Ribbon tabs, document tabs and status bar (Mathcad-style layout, step 2)
- [ ] Signed binaries and installers (`.msi`, `.dmg`/`.app`, AppImage/Flatpak)

## Later
- [ ] Open `.mcdx` directly in the desktop app (the CLI can already convert it)
- [ ] 2D plots
- [ ] Solve blocks (equation systems, optimisation, ODEs)
- [ ] Symbolic evaluation (staged plan in RFC 0004)
- [ ] WebAssembly / browser version
- [ ] Import of other worksheet formats where legally possible
