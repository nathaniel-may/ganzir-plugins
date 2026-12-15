# Changelog

All notable changes to the Ganzir plugin crates are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/).

## [Unreleased]

The next release is 0.5.0. It skips from 0.1.0 so that the versions of the crates that came from Ganzir 0.4.0 keep rising.

### Added

- The config crates `ganzir-config`, `ganzir-configurable`, `ganzir-config-live`, `ganzir-config-live-sim` and `ganzir-config-live-tokio`, and the log crates `ganzir-log`, `ganzir-log-sim` and `ganzir-log-tokio`. They come from Ganzir `v0.4.0` with the same API and behavior.

### Breaking changes

- `ganzir-github-app` and `ganzir-http-client-tokio` take `ganzir-config` from this repository. An application that passes them a `Secret` from Ganzir's copy of `ganzir-config` stops compiling, because the two are different types. Depend on every config and log crate from this repository, at the same tag as the other plugins.
