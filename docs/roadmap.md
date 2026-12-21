# Roadmap

See [`plan.md`](plan.md) for the detailed work-package map, ownership boundaries and
agent/GitHub coordination protocol.

Rough milestones; order and scope will change as the project evolves.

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
- [ ] Dependency-aware recalculation
- [ ] Error reporting attached to regions

## 0.3 – Desktop app
- [x] Choose GUI toolkit (egui/eframe; RFC 0003)
- [x] Math typesetting layout boxes (`mathcrab-render`)
- [ ] WYSIWYG math editing (editor in review)
- [ ] Text regions, pages, printing / PDF export
- [ ] Own visual identity: logo, splash, app/file icons, UI icon set, theme (see [`assets.md`](assets.md))

## Later
- [ ] 2D plots
- [ ] Solve blocks (equation systems, optimisation, ODEs)
- [ ] Symbolic evaluation
- [ ] WebAssembly / browser version
- [ ] Import of other worksheet formats where legally possible
