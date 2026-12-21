# Architecture

Implementation sequencing and work-package ownership live in [`plan.md`](plan.md);
design decisions are recorded as RFCs in [`rfcs/`](rfcs/README.md); visual identity and
bundled assets are tracked in [`assets.md`](assets.md).

```
            ┌──────────────┐
            │ mathcrab-app │  desktop GUI (egui/eframe)
            └──────┬───────┘
       ┌───────────┼──────────────┐
       ▼           ▼              ▼
 ┌──────────┐ ┌──────────┐ ┌────────────┐      ┌──────────────┐
 │ document │ │  render  │ │   parser   │◄─────│ mathcrab-cli │
 └────┬─────┘ └────┬─────┘ └─────┬──────┘      └──────────────┘
      └────────────┼─────────────┘
                   ▼
            ┌──────────────┐
            │     core     │  AST, evaluation, environment
            └──────┬───────┘
                   ▼
            ┌──────────────┐
            │    units     │  dimensions, quantities
            └──────────────┘
```

## Crates

- **units** – `Dimension` (exponents of the 7 SI base dimensions), `Quantity`
  and the unit catalog/conversion metadata. Display units are a presentation concern.
- **core** – the expression AST (`Expr`, `Statement`), canonical `Value`/`ValueError`
  model (complex numbers, quantities, arrays, ranges, functions) and `Environment`,
  which evaluates statements in reading order.
- **parser** – turns linear text input into the AST, including complex literals,
  arrays/ranges, functions and affine temperatures.
- **document** – the worksheet: positioned regions (math, text, later plots,
  images, solve blocks), read-only `.mcdx` import and canonical `.mcrab` save/load.
- **render** – math typesetting into a structured, toolkit-independent box layout
  (`LayoutBox`, `layout()`, deterministic `TextShaper`).
- **cli** – headless evaluation, validation and worksheet format conversion.
- **app** – the desktop application (egui/eframe per RFC 0003).

## Design decisions

- **GUI toolkit** – egui/eframe 0.38.1 with Parley/Fontique shaping, native dialogs via `rfd`,
  and vector PDF via `krilla` (RFC 0003).
- **Numeric/value model** – canonical `Value` with checked real/complex arithmetic,
  dimensioned quantities, affine temperatures, booleans, strings, arrays, ranges and
  lexically captured functions (RFC 0001).
- **File format** – canonical, diff-friendly UTF-8 JSON `.mcrab` with versioned schema;
  `.mcdx` remains read-only import (RFC 0002).
- **Symbolic engine** – still open; candidate Axiom/CAS integration is a later spike.
- **Recalculation** – dependency-aware incremental recomputation with stale markers is
  the planned M3 app layer.
