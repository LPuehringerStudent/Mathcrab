//! Reproducible performance benchmarks for every Mathcrab subsystem.
//!
//! The `mathcrab-bench` binary measures startup, parsing, evaluation,
//! symbolics, document I/O, layout, plotting and whole worksheets, writes JSON
//! reports, and compares a run against an earlier report. See
//! `docs/benchmarking.md` for usage and methodology.

pub mod args;
pub mod compare;
pub mod report;
pub mod runner;
pub mod stats;
pub mod suites;
pub mod system;
