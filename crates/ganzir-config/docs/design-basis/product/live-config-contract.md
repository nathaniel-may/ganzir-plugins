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
    at: crates/ganzir-config-live/src/file.rs::watch_failures_are_reported_once_only_while_watching
    asserts: "Only the first watch failure during Running produces a Fact, even if a revision succeeds later."
---

# Live config reports changes, rejections and watch failures

## Scope

Covers `ganzir-config-live` and its simulation and Tokio Adapters.

## Decision

The application registers live and restart-only sections and supplies the assembled bound file to one Adapter per watched file. A plugin receives initial live values through its constructor. The watcher begins on Started and stops on Stopping. On reload a changed live section yields its full set of live values as `LiveConfig<P>`. Each changed restart-only key yields a `TakesEffectOnRestart` Fact with its section and key.

Each instance of `P` can receive every `LiveConfig<P>` Fact. The receiving plugin binds its section at construction and uses `values_for` to select its own updates. A receiver that ignores this convention may apply another section's values. Leaving required Messages out of the application enum fails to compile.

A rejected revision preserves the baseline and effective live values. The plugin issues `ConfigRejected` once for each distinct typed reason until a revision loads successfully.

The config plugin publishes `ConfigWatchDegraded` for the first watch failure between Started and Stopping. Its typed reason identifies a failed watch registration, a failed reload thread start, a running watch error or a reload panic. The last accepted values remain in effect. Handle the Fact to tell operators that edits may need an instance restart. A running watch can still deliver edits after an error. A notification that the watched directory moved or was removed counts as a watch error. [Watch failure coverage](../../../../../docs/plugins/design-basis/mitigations/live-config-stays-off.md)

## Not promised

- The timing or count of filesystem events that the Tokio Adapter groups into one reload.
- The Adapter's Command and Outcome payloads.
- Successful watch registration or automatic recovery after a watch failure.
- Detection of changes that the filesystem backend fails to report or the Adapter filters out. This includes replacing a parent of the config directory, pointing a symlink used to reach the config file at another directory, and editing the target of a symlinked config file outside the watched directory.
- A Fact for a reload panic in a Tokio build with `panic = "abort"`. The process aborts before the Adapter can report the failure.

## Stability

The public Facts, section routing, rejection behavior and first watch failure notice are part of the protocol. Applications can choose a different Adapter per Ecosystem.

## Rejected

One watcher per configurable plugin duplicates file reads and file-wide reports.

## Test

Does every accepted change produce the appropriate typed update or restart location, does a rejected revision preserve the previous baseline, and does the first watch failure reach the application between Started and Stopping? Losing the baseline, applying a partial revision or reporting a watch failure only in logs fails.

## Cases

- Pass — A rejected revision leaves the previous live values in effect, and repeating the same rejection reason is suppressed.
- Pass — Two watch errors produce one Fact and a later edit can still take effect.
- Fail — Independent file reads in each plugin produce disagreeing views of one revision.

## Evidence

- **Rejected baseline** (test). Unreadable and malformed revisions preserve the last valid baseline. [Source](../../../src/typed/bound_tests.rs)
- **Distinct rejection** (test). A successful revision clears suppression of repeated reasons. [Source](../../../../ganzir-config-live/src/file.rs)
- **Watch lifecycle** (test). Started and Stopping bound when file changes can be reported. [Source](../../../../ganzir-config-live/src/file.rs)
- **Tokio edit** (test). A watched file edit reaches the application as live and restart Facts. [Source](../../../../ganzir-config-live-tokio/tests/tokio.rs)
- **Watch failure lifecycle** (test). Only the first watch failure between Started and Stopping produces a Fact. [Source](../../../../ganzir-config-live/src/file.rs)
