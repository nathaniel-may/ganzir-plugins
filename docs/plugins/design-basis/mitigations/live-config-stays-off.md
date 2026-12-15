---
kind: mitigation
parents: [work-that-stops-or-slows]
related: [ganzir-config/live-config-contract]
evidence:
  - claim: watch-start-failure
    tier: test
    at: crates/ganzir-config-live-tokio/src/tests.rs::an_unwatchable_path_reports_the_failure
    asserts: "A file whose directory cannot be watched produces a ConfigWatchDegraded Fact with reason WatchStartFailed."
  - claim: thread-start-failure
    tier: test
    at: crates/ganzir-config-live-tokio/src/tests.rs::a_failed_reload_thread_reports_the_failure
    asserts: "A failed reload thread spawn produces a ConfigWatchDegraded Fact with reason ReloadThreadStartFailed."
  - claim: reload-panic
    tier: test
    at: crates/ganzir-config-live-tokio/src/tests.rs::a_reload_panic_reports_the_failure
    asserts: "A deserializer panic produces a ConfigWatchDegraded Fact with reason ReloadPanicked while the reload thread unwinds."
  - claim: running-watch-error
    tier: test
    at: crates/ganzir-config-live-tokio/src/tests.rs::a_watch_error_reports_the_failure_and_later_edits_apply
    asserts: "Two watch errors produce one ConfigWatchDegraded Fact with reason WatchError and a later edit still applies."
  - claim: watched-directory-replaced
    tier: test
    at: crates/ganzir-config-live-tokio/src/tests.rs::replacing_the_watched_directory_reports_the_failure
    asserts: "On Linux, removing or moving the watched directory and recreating it produces a ConfigWatchDegraded Fact with reason WatchError."
  - claim: undetected-filesystem-changes
    tier: none
    asserts: "Replacing a parent of the config directory or pointing a symlink used to reach the config file at another directory can stop edits from reaching the application without a ConfigWatchDegraded Fact. This includes updating an intermediate symlink used by a symlinked config file. Edits to a symlinked config file whose target is outside the watched directory can also go unreported."
---

# Live config stays off

## Scope

Covers the Tokio Adapter when it cannot register the watch or start the reload thread, when a running watch reports an error, and when a panic ends the reload thread. `ConfigRejected` covers rejected revisions.

## Risk

The application keeps its last accepted values, and later edits may stop taking effect.

## Coverage

**Partial.** The adapter logs each failure. The config plugin publishes the first reason as a typed `ConfigWatchDegraded` Fact while watching. The application can tell operators that edits may need an instance restart. A running watch can still deliver edits after an error. A notification that the watched directory moved or was removed is reported as a watch error.

Replacing a parent of the config directory or pointing a symlink used to reach the config file at another directory can stop edits from reaching the application without a `ConfigWatchDegraded` Fact. This includes a symlinked config file whose target goes through an intermediate symlink, as in a Kubernetes ConfigMap mount. Updating that intermediate link can produce events whose paths name only the changed link and its new target directory, which the Adapter ignores. When the config file is a symlink to a file outside the watched directory, editing the target can also go unreported.

A reload panic is reported as the thread unwinds. With `panic = "abort"`, the process exits before it can report the failure.

## Test

When edits to the config file stop reaching the application, does it learn so in its own code? No fails.

## Cases

- Pass — The watch cannot start, and the application handles `ConfigWatchDegraded` by telling the operator that edits need a restart.
- Fail — The watch cannot start, and the application continues telling operators that edits apply at once.
- Fail — The operator moves a parent of the config directory aside and puts a replacement in its place. The watch stays with the old directory and edits in the replacement stop reaching the application without a Fact.

## Evidence

- **Watch registration failure** (test). A file whose directory cannot be watched produces a ConfigWatchDegraded Fact with reason WatchStartFailed. [Source](../../../../crates/ganzir-config-live-tokio/src/tests.rs)
- **Thread startup failure** (test). A failed reload thread spawn produces a ConfigWatchDegraded Fact with reason ReloadThreadStartFailed. [Source](../../../../crates/ganzir-config-live-tokio/src/tests.rs)
- **Reload panic** (test). A deserializer panic produces a ConfigWatchDegraded Fact with reason ReloadPanicked while the reload thread unwinds. [Source](../../../../crates/ganzir-config-live-tokio/src/tests.rs)
- **Running watch errors** (test). Two watch errors produce one ConfigWatchDegraded Fact with reason WatchError and a later edit still applies. [Source](../../../../crates/ganzir-config-live-tokio/src/tests.rs)
- **Watched directory replaced** (test). On Linux, removing or moving the watched directory and recreating it produces a ConfigWatchDegraded Fact with reason WatchError. [Source](../../../../crates/ganzir-config-live-tokio/src/tests.rs)
- **Undetected filesystem changes** (none). Replacing a parent of the config directory or pointing a symlink used to reach the config file at another directory can leave the application without a Fact when edits stop reaching it. Edits to a symlinked config file whose target is outside the watched directory can also go unreported.
