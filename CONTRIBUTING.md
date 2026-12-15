# Contributing to Mathcrab

Thanks for your interest! Mathcrab is in early development, so there is plenty to do.

## Getting started

1. Fork and clone the repository.
2. Install stable Rust via [rustup](https://rustup.rs) (the toolchain file selects the channel).
3. Make sure everything passes before you open a pull request:

   ```sh
   cargo fmt --all --check
   cargo clippy --workspace --all-targets -- -D warnings
   cargo test --workspace
   ```

## Finding work

- Issues labelled `good first issue` are small and well-scoped.
- Issues labelled `help wanted` are larger and open for anyone.
- For anything big (new crate, new dependency, file-format change), open an issue
  or discussion first so we can agree on the design.

## Pull requests

- Keep PRs focused: one feature or fix per PR.
- Add tests for new behaviour and bug fixes.
- Update `CHANGELOG.md` under **Unreleased** for user-visible changes.
- Use clear commit messages; [Conventional Commits](https://www.conventionalcommits.org)
  (`feat:`, `fix:`, `docs:` …) are preferred but not required.

## Code style

- `rustfmt` and `clippy` are the source of truth.
- `unsafe` code is forbidden workspace-wide.
- Public items should have doc comments.
- Prefer few, well-maintained dependencies; justify new ones in the PR.

## Clean-room policy

Mathcrab is an independent re-implementation. To keep the project legally clean:

- **Do not** contribute code, assets, icons, documentation text or screenshots taken
  from PTC Mathcad or any other proprietary product.
- **Do not** decompile, disassemble or otherwise reverse-engineer proprietary binaries.
- **Do not** commit proprietary worksheets (`.mcdx`, `.xmcd`) you do not have the right to share.
- Describing *behaviour* in your own words ("Mathcad evaluates regions top-to-bottom") is fine.

## License

By contributing you agree that your contributions are dual-licensed under
MIT OR Apache-2.0, as described in the README.
