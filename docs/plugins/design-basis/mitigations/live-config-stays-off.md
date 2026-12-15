---
kind: mitigation
parents: [work-that-stops-or-slows]
related: [ganzir-config/live-config-contract]
evidence:
  - claim: an-unwatchable-file-leaves-it-off
    tier: test
    at: crates/ganzir-config-live-tokio/src/lib.rs::an_unwatchable_path_leaves_live_config_off
    asserts: "When the file's directory can't be watched, the Tokio adapter keeps no watch and starts no reload thread."
  - claim: a-failed-thread-leaves-it-off
    tier: test
    at: crates/ganzir-config-live-tokio/src/lib.rs::a_failed_reload_thread_leaves_live_config_off
    asserts: "When the reload thread can't start, the Tokio adapter keeps no watch."
  - claim: the-application-is-not-told
    tier: none
    asserts: "No Message says that the watch failed to start or failed later. The Tokio adapter only logs it, and a panic that ends the reload thread isn't logged by the adapter at all."
---

# Live config stays off

## Scope

Covers the Tokio adapter of `ganzir-config-live` when it can't watch the config file or start the thread that reads it again, when a running watch reports an error, and when the application's own code panics during a reload. A file that can be read but is rejected is outside it: `ConfigRejected` reports that.

## Risk

The application keeps running on the last values it accepted, which are the ones it started with if the watch never began, and later edits to the file may do nothing. Its code can't tell a file that nobody edited from one that nobody is watching.

## Coverage

**Missing.** The adapter writes a warning when the watch or the thread can't start, and an error when a running watch fails. A panic during a reload, such as one in a field's deserializer, ends the reload thread, and the adapter logs nothing about the edits that follow. The [risk budget](../risk-budget.md#work-that-stops-or-slows) doesn't count a log line, because an application can't act on one.

The crate came from Ganzir with this behavior, and telling the application needs a new typed Fact or Outcome, which changes its API. A maintainer has yet to choose between adding one and granting an exception, so the [ledger](../exceptions.md) holds none.

## Test

When edits to the config file stop reaching the application, does it learn so in its own code? No fails.

## Cases

- Pass — The watch can't start, a Message says so, and the application tells the person that edits need a restart.
- Fail — The watch can't start, the log has a warning, and the application goes on saying that edits apply at once.

## Evidence

- **An unwatchable file leaves it off** (test). When the file's directory can't be watched, the Tokio adapter keeps no watch and starts no reload thread. [Source](../../../../crates/ganzir-config-live-tokio/src/lib.rs)
- **A failed thread leaves it off** (test). When the reload thread can't start, the Tokio adapter keeps no watch. [Source](../../../../crates/ganzir-config-live-tokio/src/lib.rs)
- **The application is not told** (none). No Message says that the watch failed to start or failed later. The Tokio adapter only logs it, and a panic that ends the reload thread isn't logged by the adapter at all.
