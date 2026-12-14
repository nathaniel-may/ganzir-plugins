---
kind: product
parents: [ganzir-suspend/quiet-before-sleep, ganzir-suspend/decide-what-suspending-means, my-application-can-look-after-itself]
related: [ganzir-suspend/resume-recovers-first, ganzir-suspend/participants-from-the-roster, ganzir-suspend/status-reports-what-it-waits-for, a-change-happens-twice, a-false-answer]
evidence:
  - claim: waits-for-the-last-participant
    tier: test
    at: crates/ganzir-suspend-sim/tests/sim.rs::confirmation_follows_both_holds_before_the_timer_requested_resume
    asserts: "Confirmation follows both hold Requests, and the queued resume follows their closure in both plugin orders."
  - claim: confirmation-with-no-holds
    tier: test
    at: crates/ganzir-suspend/src/tests.rs::a_confirmation_without_holds_settles_and_withdraws_the_slow_timer
    asserts: "A confirmation with no open holds settles the suspend and withdraws the slow timer."
  - claim: sleep-starts-no-recovery
    tier: test
    at: crates/ganzir-suspend-sim/tests/recover.rs::a_sleep_while_suspended_recovers_only_at_the_resume_with_the_resumed_reason
    asserts: "A three-hour host sleep while suspended sends no Recovered until the resume."
  - claim: stray-recovery-is-ignored
    tier: test
    at: crates/ganzir-suspend/src/messages.rs::SuspendState
    asserts: "Recovery alone leaves SuspendState suspended."
  - claim: recovery-under-way-does-not-end-it
    tier: test
    at: crates/ganzir-suspend-sim/tests/sim.rs::a_recovery_under_way_does_not_end_a_suspend_or_restart_its_participant
    asserts: "A recovery that started first leaves a suspend in place and the participant restarts only after the resume's recovery."
  - claim: live-hold-groups
    tier: test
    at: crates/ganzir-suspend-sim/tests/sim.rs::open_groups_change_and_disappear_before_settlement
    asserts: "A slow suspend publishes updates to its holds and drops their groups as the sessions close."
---

# A suspend settles after delivery is confirmed and all holds close

## Scope

Covers the time from the start of a suspend until its resume. What starts one is in [Suspend by Request](suspend-by-request.md).

## Decision

The suspend plugin sends `Suspended` with `Out::send_then`. Confirmation follows delivery to every handler and delivery of each Message they sent while handling it. A Request has been delivered when its provider handles it.

The `Suspended` handler stops starting work. If its work is still settling, it opens a `SuspendHold` session from that handler and closes it by canceling the Request when quiet. It can update the groups with an `UpdateSuspendHold` Request naming that session. The private RequestId stays out of Facts. Only the opener can cancel the session. A handler with no work to settle opens no hold.

The suspend settles when the confirmation arrives and every hold has closed. The suspend plugin answers the pending `Suspend` Requests at settlement. A `Resume` Request received during settlement waits its turn. Stopping ends pending transitions and clears open holds. After the configured delay, `SuspendStatus` marks a pending suspend as slow and continues reporting held groups as they change.

A host sleep noticed while suspending or suspended starts no recovery. An explicit `Recover` Request and a recovery already under way can still finish. Their `Recovered` does not end the suspend. A plugin that sent a long-running Request, such as work from a `WaitForChecks` provider, is responsible for canceling its own Request when suspend begins.

## Not promised

- Settlement before the operating system sleeps.
- A suspend that survives a restart.
- Completion of a handler's Commands or transitive work. A handler declares the work it needs to settle with a hold.
- How long settling takes. The application can wait or stop itself if a hold persists.

## Stability

A release may not answer `Suspend` or publish the settled status before confirmation arrives and all holds close. A clock jump during suspend defers recovery to resume. Releases may change the clock cadence and default slow-suspend delay.

## Cost

A participant that gets stuck keeps everyone from resuming, and unless the application can unstick it, the way out is to stop. Accepted because an application that says it is quiet while work is still running has told the person something false.

## Rejected

- **Take effect after a timeout.** The person would close the laptop, or pull the plug, on work still in flight.
- **Stop the application when a participant is stuck.** Some applications would rather wait for an hour than lose the work. The plugin reports, and the application decides.
- **Let a resume interrupt a suspend that hasn't settled.** Every participant would have to handle being told to start again while it is still stopping.
- **Count acknowledgments by plugin name or type.** Confirmation accounts for every handler and sessions distinguish separate instances.

## Test

Can the suspend settle before confirmation or while any suspend hold remains open? Yes fails.

## Cases

- Pass — A participant that uploads files finishes the current one, keeps the rest for later and then settles. The suspend takes effect after that.
- Fail — A change answers the `Suspend` Request after ten seconds whether or not the uploader has settled, so a sleep hook lets the machine sleep in the middle of a file.

## Evidence

- Simulations exercise settlement and queued resume under several seeds and both registration orders. [Source](../../../../ganzir-suspend-sim/tests/sim.rs)
- A simulated sleep during a suspend defers recovery until resume. [Source](../../../../ganzir-suspend-sim/tests/recover.rs)
- The simulations cover group replacement on an open hold, Stopping during a hold, and record and replay. A recovery that began before the suspend leaves its participant paused. [Source](../../../../ganzir-suspend-sim/tests/sim.rs)
