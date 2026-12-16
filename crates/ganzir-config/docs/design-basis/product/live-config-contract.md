---
kind: product
parents: [ganzir-config/change-settings-while-running]
related: [ganzir-config/config-contract, ganzir-config/config-file, ganzir-config/secrets-from-commands, live-config-stays-off]
evidence:
  - claim: rejected-baseline
    tier: test
    at: crates/ganzir-config/src/typed/bound_tests.rs::an_unreadable_or_unparsable_revision_is_rejected_and_keeps_the_baseline
    asserts: "Rejected revisions leave the last valid snapshot available for comparison."
  - claim: distinct-rejection
    tier: test
    at: crates/ganzir-config-live/src/file.rs::each_reason_is_reported_once_until_a_revision_loads
    asserts: "The logic suppresses a repeated reason and reports it again after a successful revision."
  - claim: watch-lifecycle
    tier: test
    at: crates/ganzir-config-live/src/file.rs::watches_only_between_started_and_stopping
    asserts: "Started gives Watch with zero Holds, and Stopping gives Unwatch and ends reporting."
  - claim: tokio-edit
    tier: test
    at: crates/ganzir-config-live-tokio/tests/tokio.rs::edits_to_the_file_become_facts
    asserts: "A file edit delivers typed live values and a restart-only notice."
  - claim: watch-failure-lifecycle
    tier: test
    at: crates/ganzir-config-live/src/file.rs::watch_failures_are_reported_once_per_severity_while_watching
    asserts: "The first failure and a later loss of the reload thread produce Facts only while Running."
  - claim: restart-only-poll-interval
    tier: test
    at: crates/ganzir-config-live-tokio/src/tests.rs::poll_interval_is_a_restart_setting_with_a_positive_duration_or_none
    asserts: "The restart-only section defaults to 30 seconds, accepts a positive duration or none, and rejects zero."
  - claim: missing-periodic-file
    tier: test
    at: crates/ganzir-config-live-tokio/src/tests.rs::polling_paths::polling_keeps_live_values_until_a_changed_file_returns
    asserts: "Periodic reads during a missing parent directory preserve current values until the replacement config settles."
  - claim: missing-event-file
    tier: test
    at: crates/ganzir-config-live-tokio/src/tests.rs::an_event_or_rescan_still_reloads_a_missing_file_as_empty
    asserts: "A filesystem event or lost-event notice can reload a missing file as an empty document."
---

# Live config reports changes, rejections and watch failures

## Scope

Covers `ganzir-config-live` and its simulation and Tokio Adapters.

## Decision

The application registers live and restart-only sections and supplies the assembled bound file to one Adapter per watched file. A plugin receives initial live values through its constructor. The watcher begins on Started and stops on Stopping. On reload a changed live section yields its full set of live values as `LiveConfig<P>`. Each changed restart-only key yields a `TakesEffectOnRestart` Fact with its section and key.

Each instance of `P` can receive every `LiveConfig<P>` Fact. The receiving plugin binds its section at construction and uses `values_for` to select its own updates. A receiver that ignores this convention may apply another section's values. Leaving required Messages out of the application enum fails to compile.

A rejected revision preserves the baseline and effective live values. The plugin issues `ConfigRejected` once for each distinct typed reason until a revision loads successfully.

The Tokio Adapter reloads on relevant filesystem events and on lost-event notices. It also re-reads the configured path every 30 seconds by default. The periodic deadline is independent of watch events. A changed periodic read waits for the file to settle before applying a revision. An unchanged periodic read produces no Outcome or log entry. A periodic read of a missing file also produces no Outcome or log entry and keeps the current values. When the file appears or returns with changed contents, a periodic read applies the revision after settling. The initial reload, filesystem events and lost-event notices treat a missing file as an empty document. Stopping ends the periodic wait.

Main can register `FileWatcherSection` under its chosen name and pass the loaded `poll-interval` to `FileWatcher::with_poll_interval`. The setting is restart-only and accepts a positive `TimeLimit` or `"none"` to disable periodic reads. An application that registers no section gets the same default from `FileWatcher::new`.

The config plugin publishes `ConfigWatchDegraded` for the first failure reported between Started and Stopping. If that failure affects the watch alone, a later loss of the reload thread produces a second Fact so the application can tell operators that periodic reads have ended. Its typed reason identifies a failed watch registration, a failed reload thread start, a running watch error or a reload panic. The last accepted values remain in effect until another revision loads successfully. After a watch failure, a stable edit the watch misses can apply on the next periodic read after settling. With periodic reads disabled, or if the reload thread fails to start or panics, picking up edits may need an instance restart. Handle the Fact using its reason and the configured interval. A notification that the watched directory moved or was removed counts as a watch error. [Watch failure coverage](../../../../../docs/plugins/design-basis/mitigations/live-config-stays-off.md)

## Not promised

- The timing or count of filesystem events that the Tokio Adapter groups into one reload.
- The Adapter's Command and Outcome payloads.
- Successful watch registration or automatic recovery after a watch failure.
- With `poll-interval = "none"`, detection of changes the filesystem backend fails to report or the Adapter filters out. This includes replacing a parent of the config directory, retargeting a symlink in the path (including a Kubernetes ConfigMap update), and editing a symlinked config file's target outside the watched directory.
- A separate Fact for a repeated watch failure.
- Applying every intermediate version between reads, or recognizing a partial save that remains readable and unchanged past the settling period.
- A Fact for a reload panic in a Tokio build with `panic = "abort"`. The process aborts before the Adapter can report the failure.

## Stability

The public Facts, section routing, rejection behavior and first watch failure notice are part of the protocol. Applications can choose a different Adapter per Ecosystem.

## Rejected

One watcher per configurable plugin duplicates file reads and file-wide reports.

## Test

Does every accepted change produce the appropriate typed update or restart location, does a rejected revision preserve the previous baseline, and do the first failure and a later loss of the reload thread reach the application between Started and Stopping? Losing the baseline, applying a partial revision or reporting a watch failure only in logs fails.

## Cases

- Pass — A rejected revision leaves the previous live values in effect, and repeating the same rejection reason is suppressed.
- Pass — Two watch errors produce one Fact and a later edit can still take effect.
- Pass — Watch registration fails, and a periodic read applies a subsequent edit.
- Pass — The config file is missing during a periodic read, and the current values stay in effect.
- Fail — Independent file reads in each plugin produce disagreeing views of one revision.

## Evidence

- **Rejected baseline** (test). Unreadable and malformed revisions preserve the last valid baseline. [Source](../../../src/typed/bound_tests.rs)
- **Distinct rejection** (test). A successful revision clears suppression of repeated reasons. [Source](../../../../ganzir-config-live/src/file.rs)
- **Watch lifecycle** (test). Started and Stopping bound when file changes can be reported. [Source](../../../../ganzir-config-live/src/file.rs)
- **Tokio edit** (test). A watched file edit reaches the application as live and restart Facts. [Source](../../../../ganzir-config-live-tokio/tests/tokio.rs)
- **Watch failure lifecycle** (test). The first failure and a later loss of the reload thread produce Facts between Started and Stopping. [Source](../../../../ganzir-config-live/src/file.rs)
- **Polling interval** (test). The restart-only section defaults to 30 seconds, accepts a positive duration or `"none"`, and rejects zero. [Source](../../../../ganzir-config-live-tokio/src/tests.rs)
- **Missing file during polling** (test). Moving a parent directory away keeps the current values until the replacement file settles. [Source](../../../../ganzir-config-live-tokio/src/tests.rs)
- **Missing file after a watch event** (test). A filesystem event or lost-event notice can reload a missing file as an empty document. [Source](../../../../ganzir-config-live-tokio/src/tests.rs)
