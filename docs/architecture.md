# Architecture

Implementation sequencing and work-package ownership live in [`plan.md`](plan.md);
design decisions are recorded as RFCs in [`rfcs/`](rfcs/README.md).

```
            ┌──────────────┐
            │ mathcrab-app │  desktop GUI (toolkit TBD)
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

- **units** – `Dimension` (exponents of the 7 SI base dimensions) and `Quantity`
  (value in SI base units + dimension). Display units are a presentation concern.
- **core** – the expression AST (`Expr`, `Statement`) and `Environment`, which
  evaluates statements in order and holds definitions.
- **parser** – turns linear text input into the AST. The GUI editor will build
  ASTs directly, but the text form stays useful for tests, the CLI and copy/paste.
- **document** – the worksheet: positioned regions (math, text, later plots,
  images, solve blocks). Defines evaluation order (reading order).
- **render** – math typesetting into a box layout that a GUI backend draws.
- **cli** – headless evaluation; useful for testing and batch recalculation.
- **app** – the desktop application.

## Open design questions

These should be settled in issues before major work starts:

- **GUI toolkit** – candidates: `egui`, `iced`, `slint`, `vello`/`xilem`, `gpui`.
  Needs: precise custom text layout for math, good keyboard handling, WASM support.
- **Numeric types** – `f64` only, or also complex numbers, exact rationals,
  arbitrary precision?
- **Symbolic engine** – write our own, or integrate an existing CAS?
- **File format** – likely a zipped or plain-text format with a versioned schema
  (JSON / RON / TOML). Must be diff-friendly.
- **Recalculation** – full recompute vs. dependency graph with incremental updates.
