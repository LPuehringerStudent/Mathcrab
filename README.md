# Mathcrab 🦀

**An open-source engineering calculation worksheet, written in Rust.**

Mathcrab aims to be a free, cross-platform alternative to PTC Mathcad Prime:
write math the way it looks on paper, with live evaluation and real units,
on a free-form page that doubles as documentation.

> **Status: 0.1.0-alpha release.** The desktop app (`mathcrab-app`) and `mathcrab` CLI
> provide live 2D structural math editing, full dimensional analysis and physical
> units, symbolic algebra and calculus, numerical calculus/ODE/optimization solvers,
> XY/polar/contour/3D plots, solve blocks, collapsible areas, rich text with
> inline math, direct `.mcdx` import, and PDF/HTML/RTF export across Linux,
> Windows and macOS. This is early alpha software: verify results before relying
> on them for real engineering work. Contributions and feedback are welcome.

## Goals

- **Live math worksheets** – free-form page of math, text and plot regions, evaluated top-to-bottom, left-to-right
- **First-class units** – dimensional analysis on every operation (`3 kg * 9.81 m/s^2 → 29.43 N`)
- **Natural notation** – fractions, roots, subscripts, matrices, summations rendered as typeset math
- **Fast and portable** – native on Linux, Windows and macOS; a WebAssembly build later
- **Open file format** – human-readable, diff-friendly worksheets

## Try it

Download an archive for Linux, Windows or macOS from the
[releases page](https://github.com/LPuehringerStudent/Mathcrab/releases), or build from
source (see [`docs/release.md`](docs/release.md)). Each archive holds both programs.

The desktop app opens and edits `.mcrab` worksheets and exports them to PDF:

```sh
cargo run -p mathcrab-app -- examples/worksheets/newton.mcrab
```

The CLI evaluates plain-text, `.mcrab` and `.mcdx` worksheets:

```sh
cargo run -p mathcrab-cli -- examples/worksheets/newton.mcrab
cargo run -p mathcrab-cli -- -e "2 kg * 3 m/s^2 ="
cargo run -p mathcrab-cli -- run examples/worksheets/newton.mcrab
cargo run -p mathcrab-cli -- check --format json examples/worksheets/newton.mcrab
cargo run -p mathcrab-cli -- convert input.mcdx output.mcrab
```

## Repository layout

| Crate | Purpose |
|---|---|
| [`mathcrab-units`](crates/mathcrab-units) | Dimensions, quantities, unit catalog and conversions |
| [`mathcrab-core`](crates/mathcrab-core) | Expression AST, values (complex, arrays, functions), compiled VM and numerical solvers |
| [`mathcrab-symbolic`](crates/mathcrab-symbolic) | Symbolic algebra and calculus engine (`simplify`, `factor`, `solve`, `series`, `limit`, derivatives, integrals, `laplace`, …) |
| [`mathcrab-parser`](crates/mathcrab-parser) | Text input → AST |
| [`mathcrab-document`](crates/mathcrab-document) | Worksheet model, `.mcdx` importer, native `.mcrab` format, HTML/RTF export |
| [`mathcrab-io`](crates/mathcrab-io) | Sandboxed CSV, PRN, text, Excel and image worksheet I/O |
| [`mathcrab-plot`](crates/mathcrab-plot) | XY, polar, 2D contour and interactive 3D surface/mesh/scatter plotting |
| [`mathcrab-render`](crates/mathcrab-render) | Structured 2D math typesetting layout boxes |
| [`mathcrab-cli`](crates/mathcrab-cli) | `mathcrab` command-line runner, checker and converter |
| [`mathcrab-app`](crates/mathcrab-app) | Desktop GUI (egui/eframe) with Ribbon, 2D structural editor and vector PDF export |
| [`mathcrab-bench`](crates/mathcrab-bench) | Release performance benchmark suite (`--compare` JSON diffs) |
| [`mathcrab-testkit`](crates/mathcrab-testkit) | Deterministic generators, parity conformance and round-trip harnesses (tests only) |

See [`docs/architecture.md`](docs/architecture.md) for how they fit together and
[`docs/assets.md`](docs/assets.md) for the visual identity and asset plan.

## Building

Requires a stable Rust toolchain (see `rust-toolchain.toml`).

```sh
cargo build --workspace
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --all
```

Release builds, archives and the release workflow are described in
[`docs/release.md`](docs/release.md).

## Contributing

Read [CONTRIBUTING.md](CONTRIBUTING.md) and [AGENTS.md](AGENTS.md) first. By participating you agree to the
[Code of Conduct](CODE_OF_CONDUCT.md).

## License

Licensed under either of

- Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE))
- MIT license ([LICENSE-MIT](LICENSE-MIT))

at your option. Unless you explicitly state otherwise, any contribution intentionally
submitted for inclusion in this work, as defined in the Apache-2.0 license, shall be
dual licensed as above, without any additional terms or conditions.

## Trademarks

Mathcad and PTC are trademarks of PTC Inc. See [AGENTS.md](AGENTS.md) for reference-source
and contributor workflow guidelines.
