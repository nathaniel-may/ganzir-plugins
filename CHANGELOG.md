# Changelog

All notable changes to the Ganzir plugin crates are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/).

## [Unreleased]

### Added

- The Tokio live-config Adapter re-reads the config path every 30 seconds by default, even if filesystem watching fails. Applications can register the restart-only `FileWatcherSection` and pass its `poll-interval` to the watcher. Set it to `"none"` to disable periodic reads.

### Fixed

- A filesystem notice that events were lost now triggers a config reload.
- GitHub operation replies, GitHub App startup replies, token grants and error diagnostics, and the live-check REST fixture reject repeated JSON object keys.
- A JWT that GitHub echoes using JSON Unicode escapes is now hidden in reported text.

### Breaking changes

- Exhaustive matches on `ganzir_github::Failure` need a branch for `RepeatedJsonKey`, which reports a successful HTTP answer with a repeated JSON key that the operation could not read.
- The plugins build on Ganzir `v0.5.0`. Move every Ganzir crate in your application to `v0.5.0`, and follow its changelog. `ganzir_tokio::run` takes a multi-thread runtime, wrapped with `ganzir_tokio::MultiThread::try_from(runtime)?`.
- Struct literals for `ganzir_github_app::HttpAnswer`, such as in an `AppAuth` test stub, must set the new public field `repeated_json_key`. It indicates whether the response contained a repeated JSON object key before JWT hiding.
- Applications using the live-config plugin must add `ConfigWatchDegraded` to their `messages!` enum. The Fact carries a typed reason for the first failure and for a later failure that ends reloading. Custom live-config Adapters now construct revision Outcomes with `FileOutcome::Revision`.

## [0.5.0] - 2026-12-15

This release moves from 0.1.0 to 0.5.0 so the crates imported from Ganzir `v0.4.0` keep rising in version.

### Added

- The config crates `ganzir-config`, `ganzir-configurable`, `ganzir-config-live`, `ganzir-config-live-sim` and `ganzir-config-live-tokio`, and the log crates `ganzir-log`, `ganzir-log-sim` and `ganzir-log-tokio`. They come from Ganzir `v0.4.0` with the same API and behavior.

### Breaking changes

- `ganzir-github-app` and `ganzir-http-client-tokio` take `ganzir-config` from this repository. An application that passes them a `Secret` from Ganzir's copy of `ganzir-config` stops compiling, because the two are different types. Depend on every config and log crate from this repository, at the same tag as the other plugins.

### Known limitations

- With `ganzir-config-live-tokio`, edits can stop taking effect if the config file watch fails to start or fails while running, or if the reload thread fails to start or exits. The application keeps its last accepted values and receives no Message about the failure. If the watch or reload thread fails to start, restart the application to try again. [Live config exception](https://github.com/nathaniel-may/ganzir-plugins/blob/v0.5.0/docs/plugins/design-basis/exceptions.md#live-config-can-stop-unannounced)
