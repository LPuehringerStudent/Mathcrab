# Releases

How Mathcrab release archives are built, what they contain, and how to cut a release.

## Install from a release archive

Each release has one archive per platform. Every archive holds both programs:

| Platform | Archive |
|---|---|
| Linux x86_64 (glibc) | `mathcrab-<version>-x86_64-unknown-linux-gnu.tar.gz` |
| Windows x86_64 | `mathcrab-<version>-x86_64-pc-windows-msvc.zip` |
| macOS Apple silicon | `mathcrab-<version>-aarch64-apple-darwin.tar.gz` |

Each archive has a `.sha256` file next to it. Archive contents:

- `mathcrab` / `mathcrab.exe`: the command-line evaluator
- `mathcrab-app` / `mathcrab-app.exe`: the desktop app
- `README.md`, `CHANGELOG.md`, `LICENSE-MIT`, `LICENSE-APACHE`
- `licenses/`: licences of the bundled fonts (Inter, Liberation Sans; both OFL-1.1)
- `examples/`: a sample `.mcrab` worksheet
- Linux only: `packaging/`, with the `.desktop` entry, the `.mcrab` MIME type and icons
  (install steps in `packaging/README.md`)

Unpack the archive and run the binaries in place, or put them on your `PATH`:

```sh
sha256sum -c mathcrab-0.1.0-x86_64-unknown-linux-gnu.tar.gz.sha256
tar xzf mathcrab-0.1.0-x86_64-unknown-linux-gnu.tar.gz
cd mathcrab-0.1.0-x86_64-unknown-linux-gnu
./mathcrab examples/newton.mcrab
./mathcrab-app examples/newton.mcrab
```

On macOS, check with `shasum -a 256 -c …` instead. The binaries are not signed or
notarised, so Gatekeeper blocks them at first. Clear the quarantine flag with
`xattr -d com.apple.quarantine mathcrab mathcrab-app`.

## Build from source

You need the stable Rust toolchain (see `rust-toolchain.toml`; MSRV 1.96).

```sh
cargo build --release --locked -p mathcrab-cli -p mathcrab-app
./target/release/mathcrab --version
./target/release/mathcrab-app
```

To build the same archive the release workflow builds, for the host platform:

```sh
tools/package-release.sh 0.1.0 "$(rustc -vV | sed -n 's/^host: //p')" target/release dist
```

The archive and its `.sha256` file are written to `dist/`. On Windows, run the script
from Git Bash with `7z` or `zip` on `PATH`.

## Release workflow

`.github/workflows/release.yml` runs on any pushed `v*` tag, and by hand through
**Actions → Release → Run workflow**.

1. **Resolve version:** reads the workspace version with `cargo metadata`. On a tag
   push, the job fails unless the tag is `v<workspace version>`.
2. **Build:** on `ubuntu-latest`, `windows-latest` and `macos-latest`, with the stable
   toolchain:
   - `cargo build --release --locked -p mathcrab-cli -p mathcrab-app`
   - a smoke test (`--version` for both binaries, `mathcrab check` on the example)
   - `tools/package-release.sh`

   Each archive is uploaded as a workflow artifact, kept for 30 days.
3. **Draft release** (tag pushes only): downloads the archives, takes the matching
   section of `CHANGELOG.md` as release notes, and attaches everything to a **draft**
   GitHub release. A maintainer reviews the draft and publishes it by hand. Re-running
   the workflow for the same tag replaces the assets.

A manual run is a dry run. It builds and uploads workflow artifacts, but never creates
a release. The workflow uses only the built-in `GITHUB_TOKEN`. It does not sign
anything and does not publish to crates.io.

## Cutting a release

1. Make sure `main` is green in CI and the workspace `version` in `Cargo.toml` is the
   one you want.
2. In `CHANGELOG.md`, replace `TBD` in the `## [x.y.z] - TBD` heading with today's date.
   Then start a new empty `## [Unreleased]` section and merge the change.
3. Optional: run the workflow by hand on `main`, then download and check the artifacts.
4. Tag and push: `git tag -a vX.Y.Z -m "Mathcrab X.Y.Z" && git push origin vX.Y.Z`.
5. Review the draft release the workflow creates, then publish it.

## Limitations

- **Targets:** only Linux x86_64 (glibc), Windows x86_64 and macOS arm64. There are no
  builds for Linux arm64, Intel Macs, musl or WebAssembly. Build those from source.
- **Linux glibc:** the binaries are built on `ubuntu-latest`, so they need a glibc at
  least as new as that image's. Older distributions must build from source. The desktop
  app needs an X11 or Wayland session with OpenGL.
- **No signing or installers:** there are no code signatures, no notarisation, no
  `.msi`/`.dmg`/`.app`/AppImage/Flatpak, and the binaries do not embed the `.ico`/`.icns`
  icons. On Windows, `mathcrab-app.exe` has no console, so `--help` and `--version` print
  only when output is redirected.
- **Reproducibility:** builds use `--locked` and a fixed file list. On Linux, GNU tar
  also writes a stable entry order and timestamps. The `stable` toolchain still moves,
  though, so rebuilding later can give different bytes.
