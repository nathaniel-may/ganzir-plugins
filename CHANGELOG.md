# Changelog

All notable changes to the Ganzir plugin crates are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/).

## [Unreleased]

## [0.6.0] - 2026-12-16

### Added

- The Tokio live-config Adapter re-reads the config path every 30 seconds by default, even if filesystem watching fails. Applications can register the restart-only `FileWatcherSection` and pass its `poll-interval` to the watcher. Set it to `"none"` to disable periodic reads. A periodic read of a missing file keeps the current values. When the file returns with changed contents, the Adapter applies the revision after the file settles. Filesystem events and lost-event notices still reload a missing file as an empty document.
- The live-config simulation can script watch failures with `SimFile::with_watch_failure`.

### Fixed

- A filesystem notice that events were lost now triggers a config reload.

### Breaking changes

- The plugins build on Ganzir `v0.5.0`. Move every Ganzir crate in your application to `v0.5.0`. `ganzir_tokio::run` takes a multi-thread runtime, wrapped with `ganzir_tokio::MultiThread::try_from(runtime)?`. If you use a current-thread runtime, enable Tokio’s `rt-multi-thread` feature and build the replacement with `tokio::runtime::Builder::new_multi_thread().enable_all().build()?` before wrapping it. Custom Ecosystems move `execute` into an `Executes<M>` implementation, and generic application builders now require `E: Executes<M>`. Scheduled shutdowns in simulation can now arrive while Messages are still being delivered, so shutdown timing and replay traces can change. Follow the full migration instructions in the [Ganzir v0.5.0 changelog](https://github.com/nathaniel-may/ganzir/blob/v0.5.0/CHANGELOG.md).
- Applications using the live-config plugin must add `ConfigWatchDegraded` to their `messages!` enum. The Fact carries a typed reason for the first failure and for a later failure that ends reloading. Custom live-config Adapters now construct revision Outcomes with `FileOutcome::Revision`.

## [0.5.0] - 2026-12-15

This release moves from 0.1.0 to 0.5.0 so the crates imported from Ganzir `v0.4.0` keep rising in version.

### Added

- The config crates `ganzir-config`, `ganzir-configurable`, `ganzir-config-live`, `ganzir-config-live-sim` and `ganzir-config-live-tokio`, and the log crates `ganzir-log`, `ganzir-log-sim` and `ganzir-log-tokio`. They come from Ganzir `v0.4.0` with the same API and behavior.

### Breaking changes

- `ganzir-github-app` and `ganzir-http-client-tokio` take `ganzir-config` from this repository. An application that passes them a `Secret` from Ganzir's copy of `ganzir-config` stops compiling, because the two are different types. Depend on every config and log crate from this repository, at the same tag as the other plugins.

### Known limitations

- With `ganzir-config-live-tokio`, edits can stop taking effect if the config file watch fails to start or fails while running, or if the reload thread fails to start or exits. The application keeps its last accepted values and receives no Message about the failure. If the watch or reload thread fails to start, restart the application to try again. [Live config exception](https://github.com/nathaniel-may/ganzir-plugins/blob/v0.5.0/docs/plugins/design-basis/exceptions.md#live-config-can-stop-unannounced)
