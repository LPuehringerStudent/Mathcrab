//! Deterministic generators and validation harnesses for Mathcrab.
//!
//! This crate is the shared validation/testkit layer for workspace tests and
//! future work packages. It has no third-party dependencies beyond the
//! workspace crates, performs no filesystem/network/UI access, forbids unsafe
//! code via the workspace lints, and runs entirely deterministically from
//! explicit seeds.
//!
//! # Modules
//!
//! - [`rng`] — [`rng::SplitMix64`] PRNG with seed reproduction, bounded range
//!   helpers, selection and shuffling.
//! - [`source`] — parser-compatible [`source::expr_to_source`] /
//!   [`source::statement_to_source`] formatting and string literal quoting used
//!   for AST/source round-trip checks.
//! - [`generators`] — seeded bounded generators for expressions, statements,
//!   scripts and worksheets covering numbers, units/prefixes, affine
//!   temperatures, complex `i`/`j`, booleans/strings, vectors/matrices/ranges/
//!   indexing, builtins, user functions/captures/safe recursion, text/math
//!   regions, pages, IDs, positions, sizes, settings and metadata.
//! - [`harness`] — reusable invariant checks with rich [`harness::Failure`]
//!   context: parse→eval determinism and no-panic, display determinism and
//!   control-character sanitization, statement/expression round-trips, layout
//!   invariants, canonical `.mcrab` byte/model round-trips, fail-closed invalid
//!   input checks, bounded recursion/error safety and `eval`/`eval_quantity`
//!   differential checks.
//!
//! # Quick start
//!
//! ```rust
//! use mathcrab_testkit::generators::{GenConfig, Generator};
//! use mathcrab_testkit::harness::{
//!     assert_mcrab_roundtrip, assert_source, assert_worksheet_eval,
//! };
//!
//! let mut generator = Generator::new(7, GenConfig::default());
//! let script = generator.source();
//! let worksheet = generator.worksheet();
//!
//! let _values = assert_source(7, "generated script", &script);
//! let _bytes = assert_mcrab_roundtrip(7, "generated worksheet", &worksheet);
//! let _values = assert_worksheet_eval(7, "generated worksheet eval", &worksheet);
//! ```
//!
//! Future crates can depend on this crate as a dev-dependency and call the
//! `check_*` functions (returning `Result<_, Failure>`) or the panicking
//! `assert_*` wrappers. Every failure includes seed, context, offending source
//! when available and a concrete diagnostic.
//!
//! # Seed reproduction
//!
//! The same seed plus the same sequence of generator calls always produces the
//! same output. [`rng::derive_seed`] splits a parent seed into independent
//! streams for test categories when a suite wants stable per-category seeds.

pub mod generators;
pub mod harness;
pub mod rng;
pub mod source;
