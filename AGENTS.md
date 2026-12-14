# ganzir-plugins

Plugins for [Ganzir](https://github.com/nathaniel-may/ganzir) applications. Each plugin family lives in `crates/`: its logic crate, plus a Tokio adapter and a simulation where the family has them.

## Design basis

Before a design decision or a docs change, read and use the design basis to judge the change, and use the terms in its glossary.

- Shared by every plugin: [`docs/plugins/design-basis/`](docs/plugins/design-basis/README.md), with the [glossary](docs/plugins/design-basis/glossary.md) and the [exceptions ledger](docs/plugins/design-basis/exceptions.md).
- Each family's own: `crates/<family>/docs/design-basis/`, for `ganzir-github`, `ganzir-github-app`, `ganzir-http-client` and `ganzir-suspend`.

## Rust

The exact toolchain in `rust-toolchain.toml` supplies rustfmt, Clippy and the `thumbv7em-none-eabi` target. Use it locally and in CI. A toolchain bump is a separate change.

A logic crate opts in to the workspace's pure-logic lints with `[lints] workspace = true`: no `unsafe`, no `unwrap`, `expect`, `panic!`, slice indexing or float arithmetic, and `core`/`alloc` paths in place of `std`. An effectful crate, such as a Tokio adapter, does not opt in; a crate's `Cargo.toml` shows which it is. Every crate forbids `unsafe` code and documents every public item. Write executables with `ganzir_exec_file::write_executable`: `clippy.toml` disallows setting a Unix file mode directly.

## Dependencies

Fix advisories and yanks in `Cargo.lock`. Raise a `Cargo.toml` minimum only when the plugins' code needs the newer version. Every Ganzir crate in the workspace `Cargo.toml` pins the same Ganzir tag; move them together.

## Quality gate

Run before opening a PR, from the repository root:

- `cargo fmt --all --check`
- `cargo clippy --workspace --all-targets -- -D warnings`
- `cargo test --workspace`
- `RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps` (a broken intra-doc link fails the build)
- `cargo build --target thumbv7em-none-eabi -p ganzir-github -p ganzir-github-permissions -p ganzir-github-pull-requests -p ganzir-github-push -p ganzir-github-push-sim -p ganzir-http-client -p ganzir-suspend -p ganzir-suspend-sim` (proves these crates are `no_std`)

CI (`.github/workflows/ci.yml`) runs the same commands on every pull request and every push to `main`. A change to this list changes `ci.yml` in the same PR.
