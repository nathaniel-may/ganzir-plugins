---
kind: product
parents: [ganzir-suspend/resuming-carries-no-risk]
related: [ganzir-suspend/suspend-waits-for-participants, ganzir-suspend/suspend-by-request, ganzir-suspend/recovery-triggers-and-step, a-change-happens-twice, a-false-answer]
evidence:
  - claim: recovers-before-running
    tier: test
    at: crates/ganzir-suspend-sim/tests/sim.rs::confirmation_follows_both_holds_before_the_timer_requested_resume
    asserts: "The resume Response follows preparation and the Recovered Fact."
  - claim: work-waits-for-recovered
    tier: test
    at: crates/ganzir-suspend/src/messages.rs::SuspendState
    asserts: "A participant stays suspended through Resumed until Recovered."
  - claim: recovery-is-not-a-resume
    tier: test
    at: crates/ganzir-suspend-sim/tests/sim.rs::a_recover_while_suspended_leaves_the_suspend_in_place
    asserts: "An explicit recovery while suspended prepares and answers without starting a resume."
  - claim: answer-follows-recovered
    tier: test
    at: crates/ganzir-suspend-sim/tests/sim.rs::a_resume_joins_pending_recovery_and_keeps_its_reason_before_answering
    asserts: "A joined resume keeps the original recovery reason and answers after the recovery Fact."
  - claim: stopping-ends-a-suspend
    tier: test
    at: crates/ganzir-suspend-sim/tests/sim.rs::stopping_ends_active_queued_and_new_suspend_and_resume_requests
    asserts: "Stopping answers active, queued, and new transition Requests with Stopped."
  - claim: pending-recovery-during-stopping
    tier: test
    at: crates/ganzir-suspend-sim/tests/sim.rs::stopping_cancels_the_resume_while_its_pending_recovery_finishes
    asserts: "Stopping ends a resume Request while its pending preparation and recovery finish."
---

# Resume recovers before starting new work

## Scope

The order of a resume, preparation, recovery, and the response.

## Decision

A resume sends `Resumed`, then starts or joins recovery. `Recovered` follows any application preparation. Participating plugins use `SuspendState` to remain paused until recovery is announced and to ignore recovery while still suspended. A resume answers with `ResumeDone` once recovery has been announced.

## Not promised

- Waiting for each participant to finish its own recovery. Each participant chooses when its work can start.
- A separate preparation for a resume that joins recovery already in progress.

## Stability

The resume Response follows `Recovered`. New work remains paused until recovery. A suspend ends only through a resume or Stopping.

## Rejected

- **Resume and recover later.** A participant could repeat work before it learns that it had already completed.

## Test

Can new work start before recovery is announced?

## Cases

- Pass — The application acknowledges preparation, then participants recover and the resume answers.
- Fail — A participant starts new work on `Resumed` while recovery is still waiting.

## Evidence

- A timer-driven resume waits for preparation and recovery before it answers. [Source](../../../../ganzir-suspend-sim/tests/sim.rs)
- Simulations also check that an explicit recovery leaves a suspend in place, a merged resume retains the first reason, and Stopping ends transition Requests while pending recovery finishes. [Source](../../../../ganzir-suspend-sim/tests/sim.rs)
