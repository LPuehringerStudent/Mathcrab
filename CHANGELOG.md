# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added
- Cargo workspace with `units`, `core`, `parser`, `document`, `render`, `cli` and `app` crates.
- SI dimensional analysis and a small set of built-in units.
- Linear text parser with definitions (`:=`), evaluation (`=`) and implicit multiplication.
- `mathcrab` CLI that evaluates plain-text worksheets.
- Built-in functions (`sin`, `cos`, `sqrt`, `ln`, `log`, `exp`, `atan2`, `min`, `max`, …)
  and constants (`pi`/`π`, `e`).
- Full unit catalog, conversions, affine temperature metadata and checked dimension arithmetic.
- Canonical value model with complex numbers, booleans/strings, affine temperatures,
  vectors, matrices, ranges and lexically scoped user-defined functions.
- Structured math layout engine (`mathcrab-render`) with a deterministic text shaper.
- Read-only `.mcdx` importer and canonical `.mcrab` save/load in `mathcrab-document`.
- CLI `run`, `check`, `import` subcommands with text/JSON output (`mathcrab-cli`).
- RFC 0001–0003 design documents and detailed rewrite plan.
