---
kind: product
parents: [ganzir-suspend/quiet-before-sleep, ganzir-suspend/decide-what-suspending-means, my-application-can-look-after-itself]
related: [ganzir-suspend/resume-recovers-first, ganzir-suspend/status-reports-what-it-waits-for, a-false-answer]
evidence:
  - claim: timer-requests-work
    tier: test
    at: crates/ganzir-suspend-sim/tests/sim.rs::confirmation_follows_both_holds_before_the_timer_requested_resume
    asserts: "A timer-driven suspend and resume complete without terminal input."
  - claim: typed-ownership-response
    tier: test
    at: crates/ganzir-suspend-sim/tests/sim.rs::concurrent_suspend_requests_name_which_one_started_the_suspend
    asserts: "One Request starts the suspend and subsequent Requests join it."
  - claim: wake-before-settlement
    tier: test
    at: crates/ganzir-suspend-sim/tests/sim.rs::waking_before_the_suspend_settles_resumes_after_the_ownership_response
    asserts: "A hook that wakes early waits for the ownership Response before requesting a resume."
  - claim: outside-resume-ends-ownership
    tier: test
    at: crates/ganzir-suspend-sim/tests/sim.rs::a_hook_drops_its_claim_when_someone_else_resumes
    asserts: "On wake, a hook leaves the later suspend alone after observing Resumed."
---

# Suspend and resume start with Requests

## Scope

How an application starts either transition and learns what its Request did.

## Decision

A `Suspend` Request starts or joins a suspend and answers only after settlement. `SuspendDone::Started` identifies the Request that started it. `SuspendDone::AlreadySuspended` identifies a Request that joined an ongoing or settled suspend. A `Resume` Request answers once recovery has been announced and work may start.

The application controls what sends either Request. A hook that wants to resume only its own suspend can retain ownership when the Response is `Started`, and clear it on `Resumed`. Canceling a Request detaches the requester and leaves the transition in progress. Opposite transitions run in arrival order.

## Not promised

- Terminal keys, timers chosen by the plugin, or hooks for host sleep.
- Suspending before a host deadline. The application controls how long it waits.

## Stability

A Request participates in the same transition as any other Request. Its Response names whether it started the suspend after the participants settle.

## Rejected

- **Read input in the suspend plugin.** That would tie the mechanism to a particular input source.
- **Toggle with one Request.** The requester would be unable to ask for a specific state.

## Test

Can a timer-driven plugin suspend and resume an application with no terminal?

## Cases

- Pass — A power monitor requests a suspend and waits for settlement.
- Fail — The application must synthesize a key press to start a suspend.

## Evidence

- Timed Requests exercise both transitions and distinguish the two responses to a suspend. [Source](../../../../ganzir-suspend-sim/tests/sim.rs)
- The sleep-hook simulations check early wake and external resume. [Source](../../../../ganzir-suspend-sim/tests/sim.rs)
