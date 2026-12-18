# Roadmap

See [`plan.md`](plan.md) for the detailed work-package map, ownership boundaries and
agent/GitHub coordination protocol.

Rough milestones; order and scope will change as the project evolves.

## 0.1 – Calculation engine
- [x] Workspace skeleton, CI
- [x] SI dimensions and basic units
- [x] Text parser: arithmetic, definitions, implicit multiplication
- [ ] Full unit library (prefixes, imperial units, display-unit conversion)
- [x] Built-in functions (`sin`, `sqrt`, `ln`, …)
- [ ] User-defined functions
- [ ] Complex numbers
- [ ] Vectors, matrices, range variables

## 0.2 – Worksheet
- [ ] Worksheet file format (versioned, diff-friendly)
- [ ] Dependency-aware recalculation
- [ ] Error reporting attached to regions

## 0.3 – Desktop app
- [ ] Choose GUI toolkit
- [ ] Math typesetting and WYSIWYG math editing
- [ ] Text regions, pages, printing / PDF export

## Later
- [ ] 2D plots
- [ ] Solve blocks (equation systems, optimisation, ODEs)
- [ ] Symbolic evaluation
- [ ] WebAssembly / browser version
- [ ] Import of other worksheet formats where legally possible
