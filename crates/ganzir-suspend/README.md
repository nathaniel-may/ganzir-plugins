# Suspend

The suspend plugin coordinates a quiet period across an application's plugins. It runs as pure logic and uses the time plugin for progress and wake recovery. The simulation crate provides a time adapter that models host sleep.

## Compose the application

Add the time plugin and `ganzir_suspend::plugin(decisions)`. Include the Messages in `SuspendMessages` in the application's Message enum. Use `Decisions` for exceptions.

```rust
use ganzir_suspend::{Decisions, plugin};
use ganzir_time::TimeLogic;

let suspend = plugin(Decisions::default().keeps_running::<TimeLogic>());
# let _ = suspend;
```

Preflight checks that each self-starting plugin handles `Suspended` or has a `keeps_running::<L>()` decision. An on-demand provider needs no entry. Registration order does not affect the check.

A `Suspended` handler stops starting work. If it needs more time to settle in-flight work, it opens a `SuspendHold { groups }` Request from that handler. The Request stays open as a session. Send `UpdateSuspendHold` with the original RequestId to replace its groups. Keep the ID private, cancel it when the work is quiet, and close any open hold on Stopping. A quiet handler opens no hold. Use `SuspendState` to defer new work from `Suspended` until the resume's `Recovered`.

Cancel long-running Requests when suspend begins. For example, the plugin that sent a Request to a `WaitForChecks` provider cancels its own Request. The on-demand provider follows its cancellation protocol.

## Drive and observe a suspend

A timer, input handler, or other application logic can send `Suspend` and `Resume`. `SuspendDone::Started` means the Request started the suspend. `SuspendDone::AlreadySuspended` means it joined one. The suspend plugin sends `Suspended` with `Out::send_then`. Its confirmation follows every handler and the Messages they sent while handling the Fact. It answers once the confirmation has arrived and every hold has closed. A resume arriving while the suspend is settling waits its turn. Canceling detaches the caller and the transition continues.

`SuspendStatus` reports each phase. While suspending it includes the open holds' groups and sampled elapsed time. `SuspendOptions::with_settle_ms` sets when the status flags a slow suspend. The application can display the Fact or take action when a hold persists.

## Recover

A resume, a clock jump while running, or a `Recover` Request starts recovery. If the roster contains a `PrepareRecovery` handler, that plugin sends `RecoveryPrepared` when it finishes preparation. The suspend plugin then sends `Recovered`. Concurrent recoveries share a pending preparation and keep the first reason. A clock jump during a suspend defers recovery to the resume. See the [product decisions](docs/design-basis/product/) for the full contract.
