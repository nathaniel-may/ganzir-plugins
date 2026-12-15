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
  - claim: replaced-parent
    tier: test
    at: crates/ganzir-config-live-tokio/src/tests.rs::polling_paths::polling_follows_a_replaced_parent_directory
    asserts: "Periodic reads apply an edit after a parent of the config directory is replaced."
  - claim: config-map-update
    tier: test
    at: crates/ganzir-config-live-tokio/src/tests.rs::polling_paths::polling_follows_a_config_map_symlink_swap
    asserts: "Periodic reads apply an edit after an intermediate symlink in a ConfigMap layout is swapped."
  - claim: external-symlink-target
    tier: test
    at: crates/ganzir-config-live-tokio/src/tests.rs::polling_paths::polling_reads_edits_to_an_external_symlink_target
    asserts: "Periodic reads apply an edit to a symlink target outside the watched directory."
  - claim: polling-disabled
    tier: test
    at: crates/ganzir-config-live-tokio/src/tests.rs::polling_paths::disabling_polling_leaves_a_replaced_parent_unwatched
    asserts: "Without periodic reads, replacing a parent can leave edits in the new directory unnoticed."
  - claim: polling-after-watch-failure
    tier: test
    at: crates/ganzir-config-live-tokio/src/tests.rs::polling_applies_an_edit_after_watch_registration_fails
    asserts: "A failed registration produces one Fact and a later periodic read applies an edit."
  - claim: continued-events
    tier: test
    at: crates/ganzir-config-live-tokio/src/tests.rs::a_busy_watch_cannot_delay_periodic_reads
    asserts: "Continued watch events do not delay periodic reads of stable contents."
  - claim: terminal-failure-after-watch-failure
    tier: test
    at: crates/ganzir-config-live-tokio/src/tests.rs::a_reload_panic_after_a_watch_failure_reaches_the_application
    asserts: "A reload panic still produces a Fact after watch registration has failed."
  - claim: rescan-notice
    tier: test
    at: crates/ganzir-config-live-tokio/src/tests.rs::a_pathless_rescan_notice_applies_a_missed_edit
    asserts: "A pathless rescan notice reloads an edit even though no event named the config file."
---

# Live config stays off

## Scope

Covers the Tokio Adapter when a filesystem watch misses edits or fails, when the reload thread cannot start, and when a panic ends the thread. `ConfigRejected` covers rejected revisions.

## Risk

The application keeps its last accepted values, and later edits may stop taking effect.

## Coverage

**Present with periodic reads enabled.** The Tokio Adapter reopens the configured path every 30 seconds by default. It picks up stable edits after a watch failure, a replaced parent directory, a symlink retargeting or an edit to an external symlink target. A lost-events notice also triggers a reload.

The Adapter logs failures and the config plugin publishes a typed `ConfigWatchDegraded` Fact for the first failure while Running. If a watch failure comes first, losing the reload thread produces another Fact so the application can report that periodic reads have ended. A reported move or removal of the watched directory counts as a watch error. The application can use the reason and its polling setting to tell operators whether edits can still apply. A failed thread start or a reload panic stops the reads. A panic is reported during unwinding. With `panic = "abort"` the process exits before it can report the failure.

**With `poll-interval = "none"`.** The operator accepts relying on filesystem events. Replacing a parent of the config directory, retargeting a symlink in the path, or editing the target of a symlinked config file outside the watched directory can silently interrupt updates. In a Kubernetes ConfigMap layout, swapping the intermediate `..data` symlink can produce events that do not name the configured file and are filtered out. A running watch may still deliver edits after an error, and restarting the instance can restore the watch.

## Test

With periodic reads enabled, do stable edits continue after the watch misses them, and can the application tell when periodic reads stop? A missed edit or an unreported loss of the reload thread fails.

## Cases

- Pass — The watch cannot start. The application handles `ConfigWatchDegraded` and tells the operator that a stable edit can apply on the next periodic read.
- Pass — The operator replaces a parent directory, and a periodic read picks up the new config at the original path.
- Fail — The first reload failure only appears in a log, leaving the application unable to respond in code.

## Evidence

- **Watch registration failure** (test). A file whose directory cannot be watched produces a ConfigWatchDegraded Fact with reason WatchStartFailed. [Source](../../../../crates/ganzir-config-live-tokio/src/tests.rs)
- **Thread startup failure** (test). A failed reload thread spawn produces a ConfigWatchDegraded Fact with reason ReloadThreadStartFailed. [Source](../../../../crates/ganzir-config-live-tokio/src/tests.rs)
- **Reload panic** (test). A deserializer panic produces a ConfigWatchDegraded Fact with reason ReloadPanicked while the reload thread unwinds. [Source](../../../../crates/ganzir-config-live-tokio/src/tests.rs)
- **Running watch errors** (test). Two watch errors produce one ConfigWatchDegraded Fact with reason WatchError and a later edit still applies. [Source](../../../../crates/ganzir-config-live-tokio/src/tests.rs)
- **Watched directory replaced** (test). On Linux, removing or moving the watched directory and recreating it produces a ConfigWatchDegraded Fact with reason WatchError. [Source](../../../../crates/ganzir-config-live-tokio/src/tests.rs)
- **Replaced parent and polling disabled** (tests). The edit applies through a periodic read and is missed with periodic reads disabled. [Source](../../../../crates/ganzir-config-live-tokio/src/tests.rs)
- **ConfigMap swap and external symlink target** (tests). Reopening the configured path applies both kinds of edit. [Source](../../../../crates/ganzir-config-live-tokio/src/tests.rs)
- **Polling after failed registration** (test). The watch failure reaches the application once and the periodic read picks up the later edit. [Source](../../../../crates/ganzir-config-live-tokio/src/tests.rs)
- **Busy watch** (test). Continued watch events do not starve periodic reads. [Source](../../../../crates/ganzir-config-live-tokio/src/tests.rs)
- **Later reload panic** (test). A panic after watch registration fails produces a Fact. [Source](../../../../crates/ganzir-config-live-tokio/src/tests.rs)
- **Pathless rescan notice** (test). A notice that events were lost applies a missed edit. [Source](../../../../crates/ganzir-config-live-tokio/src/tests.rs)
