# ganzir-plugins

Plugins for [Ganzir](https://github.com/nathaniel-may/ganzir) applications. Each plugin family lives in `crates/`: its logic crate, plus a Tokio adapter and a simulation where the family has them.

## Design basis

Before a design decision or a docs change, read and use the design basis to judge the change, and use the terms in its glossary.

- Shared by every plugin: [`docs/plugins/design-basis/`](docs/plugins/design-basis/README.md), with the [glossary](docs/plugins/design-basis/glossary.md) and the [exceptions ledger](docs/plugins/design-basis/exceptions.md).
- Each family's own: `crates/<family>/docs/design-basis/`, for `ganzir-config`, `ganzir-github`, `ganzir-github-app`, `ganzir-http-client`, `ganzir-log` and `ganzir-suspend`.

## Writing a plugin

These rules keep a published plugin composable: applications combine it with plugins you have never seen and replace plugins you might expect. Links into Ganzir go to its design basis at the tag this workspace pins; move them in the link block below when the tag moves. Ganzir's [glossary][ganzir-glossary] defines the terms. Where another section sets a stricter rule for this repository's own crates, follow that one.

### Depending on other plugins

- Depend only on other plugins' Message types, never on their conventions. An application may [replace the plugin you expect][replace-a-component] with one that handles the same Messages but was designed differently, and yours must still work.
- Affect other plugins [only through Messages][plugin-isolation]. Never connect your adapter to another plugin's adapter through in-process state, channels or calls: a Witness can't see what moves outside the queue, so replay and simulation silently break. Adapters may share a resource the application's `main` gives them, such as an HTTP client.
- Your logic reaches its adapter only through Commands, and the adapter answers only with [Outcomes that carry plain data][outcomes-re-enter].
- Never depend on where an application adds your plugin [relative to others][order-independence].
- Adding a Message type to your `ganzir_macros::uses!` is a [breaking change][message-enum]: an application whose `messages!` lacks the type stops compiling until it gains the line. Bump the minor version before 1.0 and the major version from 1.0 onward.

### Names

- Return a specific kebab-case name from `LogicDefinition::name()`, such as `github-work-orders` rather than `work-orders`. It labels your plugin in logs and the kernel's reports, and is its default config section. [The kernel accepts duplicates][plugin-names], but `ganzir-config` refuses to load two sections with one name, so the application must rename a plugin with `AppBuilder::add_plugin_as` and `ganzir_config::typed::plugin_as`.

### Config

- Declare settings with `config_section!` from `ganzir-configurable`, which is `no_std`, so the logic crate stays pure. Write each key as a kebab-case literal, and use `TimeLimit` for a length of time. The application's `main` [loads the file][config-file] and passes your typed values to your constructor; the plugin never opens it.
- Give every field a sensible default. Leave one out only when none makes sense, such as a repository address: the missing field is then a load error at startup.
- Declare a value that can change while running in the `live` struct. Take its starting value in your constructor, then handle the [`LiveConfig<YourPlugin>`][live-config] Fact from `ganzir-config-live`. Work without that Fact too, since an application need not add the config plugin.
- Take your section's name in the constructor too, and read each `LiveConfig` with `values_for(section)`: every instance of your plugin receives every instance's updates.
- Choose a field's type by where its value comes from: a plain `T` the operator writes, a `Derived<T>` a command prints, or a `SecretRef` for anything secret. Never take a secret as a `String` or a `Derived<T>`, whose errors may quote it.
- Declare a `SecretRef` or `Derived<T>` in the `restart` struct, never `live`; the compiler doesn't check this. [Each holds only the command][secrets-from-commands].
- Resolve a `SecretRef` or `Derived<T>` once, at startup, in the application's `main`, with `ganzir-config`'s `ResolveSecret` or `ResolveDerived`. Pass a `Secret<T>` to the adapter's constructor: logic never holds a secret, and neither does a Message or a Command. Pass a derived value, which isn't secret, to whichever constructor uses it, the logic's or the adapter's.
- If the plugin needs the instance id, take `ganzir_run::InstanceId` in your constructor. [`main` makes the one id][instance-id]; never make your own.

### Shape

- Keep logic [pure][pure-logic]: deterministic, `#![forbid(unsafe_code)]` and free of panics, with no clock, randomness, files, threads, environment or `HashMap` iteration order. Everything from outside arrives as a Message. Prefer a `#![no_std]` logic crate with `alloc` once the plugin is published, so the compiler checks most of this.
- Constructors [do no IO][outcomes-re-enter].
- Start with one crate holding the logic and, if it touches the outside world, the adapter you run. Splitting out a `no_std` logic crate, and giving the simulation adapter its own crate, is optional; it buys the compiler's check and tests without IO.
- Prefer to keep the Facts, Requests and Responses other plugins use, and the data they carry, in a public module that doesn't depend on your logic or adapter, such as `messages`. They can then become a crate of their own if a second implementation of the protocol appears; don't split them out before then.

### Tests

- Ship a simulation adapter with any plugin that has an adapter, in the same crate or its own.
- Include `ganzir_test::determinism_test!` in the integration tests (`ganzir-test` is a dev-dependency). It builds the application, so it also runs [Preflight][plugin-preflight].
- Keep a test that runs the plugin in an application under `ganzir-sim` and asserts what happened. A determinism test shows only that a run repeats, and a [wrong run can repeat][simulation-replay].

### Requests and Lifecycle

- Keep the [`Reply`][request-correlation] of each Request you haven't answered yet, in your logic's state or in the Command and Outcome that do its work. Drop it as you answer, so nothing is answered twice. `ganzir-requests`' `OpenRequests` does both; your own state works too when it already tracks the work.
- Answer a Request kept in `OpenRequests` through the table, which removes it: `respond` or `respond_all` with a Response, `stopped`, `stopped_all` or `detached` without one. Calling `out.respond` on a Request still in the table lets `respond_all` answer it again, which stops the instance with `Miswired::AnsweredTwice`. For a Request you answer at once or keep in your own state, use `out.respond` when the answer carries a Response; otherwise end it with `out.stopped` or `out.detached`, under the validity rules linked in the next bullet.
- Read [when `stopped` and `detached` are valid][one-terminal-answer] before reporting either. Reporting one where it isn't stops the instance with `Miswired::NotCanceled`.
- Write the `Stopping` handler knowing that Starting completed but `Started` may never have arrived: a shutdown request [never interrupts Starting][holds-gate-phases], but it does skip Running. An instance that passes its Starting deadline exits without Stopping.

[ganzir-glossary]: https://github.com/nathaniel-may/ganzir/blob/v0.4.0/docs/design-basis/glossary.md
[replace-a-component]: https://github.com/nathaniel-may/ganzir/blob/v0.4.0/docs/design-basis/stories/replace-a-component.md
[plugin-isolation]: https://github.com/nathaniel-may/ganzir/blob/v0.4.0/docs/design-basis/product/plugin-isolation.md
[outcomes-re-enter]: https://github.com/nathaniel-may/ganzir/blob/v0.4.0/docs/design-basis/architecture/outcomes-re-enter.md
[order-independence]: https://github.com/nathaniel-may/ganzir/blob/v0.4.0/docs/design-basis/principles.md#order-independence
[message-enum]: https://github.com/nathaniel-may/ganzir/blob/v0.4.0/docs/design-basis/architecture/message-enum-written-out.md
[plugin-names]: https://github.com/nathaniel-may/ganzir/blob/v0.4.0/docs/design-basis/product/plugin-names.md
[config-file]: crates/ganzir-config/docs/design-basis/product/config-file.md
[live-config]: crates/ganzir-config/docs/design-basis/product/live-config-contract.md
[secrets-from-commands]: crates/ganzir-config/docs/design-basis/product/secrets-from-commands.md
[instance-id]: https://github.com/nathaniel-may/ganzir/blob/v0.4.0/docs/design-basis/product/instance-id.md
[pure-logic]: https://github.com/nathaniel-may/ganzir/blob/v0.4.0/docs/design-basis/principles.md#pure-logic
[plugin-preflight]: https://github.com/nathaniel-may/ganzir/blob/v0.4.0/docs/design-basis/product/plugin-preflight.md
[simulation-replay]: https://github.com/nathaniel-may/ganzir/blob/v0.4.0/docs/design-basis/product/simulation-replay.md
[request-correlation]: https://github.com/nathaniel-may/ganzir/blob/v0.4.0/docs/design-basis/product/request-lifecycle.md#request-correlation
[one-terminal-answer]: https://github.com/nathaniel-may/ganzir/blob/v0.4.0/docs/design-basis/product/request-lifecycle.md#one-terminal-answer
[holds-gate-phases]: https://github.com/nathaniel-may/ganzir/blob/v0.4.0/docs/design-basis/product/holds-gate-phases.md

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
- `cargo test -p ganzir-config-live -p ganzir-configurable --features serde` (these crates' `serde` features are off by default, so their tests run here)
- `RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps` (a broken intra-doc link fails the build)
- `cargo build --target thumbv7em-none-eabi -p ganzir-github -p ganzir-github-permissions -p ganzir-github-pull-requests -p ganzir-github-push -p ganzir-github-push-sim -p ganzir-http-client -p ganzir-suspend -p ganzir-suspend-sim -p ganzir-configurable -p ganzir-config-live` (proves these crates are `no_std`)
- `cargo build --target thumbv7em-none-eabi -p ganzir-configurable -p ganzir-config-live -p ganzir-log --features serde` (the config crates stay `no_std` with their `serde` features on; `ganzir-log` always turns `serde` on, so it builds here)

CI (`.github/workflows/ci.yml`) runs the same commands on every pull request and every push to `main`. A change to this list changes `ci.yml` in the same PR.
