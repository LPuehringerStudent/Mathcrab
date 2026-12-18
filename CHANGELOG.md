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
