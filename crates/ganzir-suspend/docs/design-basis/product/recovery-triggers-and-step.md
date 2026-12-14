---
kind: product
parents: [ganzir-suspend/resuming-carries-no-risk, ganzir-suspend/decide-what-suspending-means, my-application-can-look-after-itself]
related: [ganzir-suspend/resume-recovers-first]
evidence:
  - claim: host-sleep-recovers-once
    tier: test
    at: crates/ganzir-suspend-sim/tests/recover.rs::a_host_that_slept_two_hours_recovers_once_after_the_step
    asserts: "A two-hour sleep gives one Recovered with the reason host-slept, after the step has reported and within one tick of waking."
  - claim: short-sleep-goes-unnoticed
    tier: test
    at: crates/ganzir-suspend-sim/tests/recover.rs::a_sleep_under_the_threshold_recovers_nothing
    asserts: "A 55-second sleep runs no step and sends no Recovered."
  - claim: jump-threshold
    tier: test
    at: crates/ganzir-suspend/src/tests.rs::ticks_publish_time_and_only_forward_jumps_past_the_threshold_recover
    asserts: "A gap of one tick plus one minute starts nothing, and one millisecond more starts a recovery."
  - claim: application-reason
    tier: test
    at: crates/ganzir-suspend-sim/tests/recover.rs::a_recover_request_with_its_own_reason_is_answered_after_one_recovered
    asserts: "A Recover Request with the application's own reason gives one Recovered carrying that reason, and then its answer."
  - claim: step-runs-first
    tier: test
    at: crates/ganzir-suspend-sim/tests/recover.rs::the_callers_step_runs_to_completion_before_recovered
    asserts: "The preparation acknowledgment precedes Recovered."
  - claim: pending-recoveries-merge
    tier: test
    at: crates/ganzir-suspend-sim/tests/recover.rs::two_requests_while_one_is_pending_give_one_recovered_and_answer_both
    asserts: "Two Recover Requests run one step and send one Recovered with the first reason, and both are answered."
  - claim: work-before-a-sleep-is-noticed
    tier: none
    asserts: "After a sleep nobody suspended for, participants can start work for up to one tick before the plugin notices the sleep and recovers."
  - claim: untested-on-a-sleeping-host
    tier: none
    asserts: "Sleep detection is shown in simulation and unit tests. No test puts a real host to sleep with real time."
---

# Recovery starts from a resume, a host sleep or the application's own reason

## Scope

Covers what starts a recovery and the step that runs first. The order within a resume is in [Resume recovers first](resume-recovers-first.md).

## Decision

Three things start a recovery: a resume, a host sleep the plugin notices, and a `Recover` Request, which the application sends for a reason of its own, such as a changed network. Every recovery takes the same path. The application's pre-recovery step runs, then `Recovered` tells participants to recover, with the reason.

An application that needs preparation adds one plugin that handles `PrepareRecovery` and sends `RecoveryPrepared` when done. With no such handler, the suspend plugin sends `Recovered` immediately. Reasons are constants that the application declares, and the plugin never acts on which one it was given. Recoveries asked for while one is pending join it: the step runs once, and the first reason is the one reported.

The plugin notices a host sleep from the wall clock. It asks for a timer every five seconds. Timers stand still while the host sleeps, so a tick that comes over a minute late by the wall clock means the host slept. The recovery starts with the first tick after waking. A sleep during a suspend is left to the resume's recovery.

## Not promised

- That a short sleep is noticed. One of a minute or less goes by without a recovery, and so does one that begins before the plugin's first tick, a few seconds after starting. An application that cares about shorter ones compares the times in `ClockTick` itself, and sends `Recover`.
- That a clock jump is a sleep. The plugin needs a wall clock that is right on waking. It takes a clock set forward by over a minute for a sleep, and misses a sleep if the clock hasn't caught up.
- That nothing starts before the recovery when the host slept and nobody had suspended the application. The reason `HOST_SLEPT` on `Recovered` tells each participant that it may have.
- Exactly one recovery for a sleep and a resume close together. When the resume comes before the first tick after waking, a second recovery can follow, with the reason `host-slept`.
- That no step runs while suspended. A `Recover` Request runs it then too.

## Stability

A release may not send `Recovered` before the application's step has reported, or act on the application's reasons. Any release may notice shorter sleeps, or notice sleeps in another way.

## Cost

With a preparation handler, recovery waits for its acknowledgment. The application owns the preparation step and its completion, including during Stopping.

## Rejected

- **Subscribe to the OS's sleep events.** It needs code and permissions for each platform, while the wall clock works on all of them. An application that has an OS event of its own can already send `Recover`.
- **Build in a step, such as closing every connection.** The plugin can't know what an application caches.
- **A fixed list of reasons.** An application would have to change the plugin to name its own.

## Test

Can the application choose when to recover and what runs first without changing the plugin, and does that step always report before `Recovered` is sent? Either "no" fails.

## Cases

- Pass — A sync client sends `Recover` with its own `network-changed` reason when it joins another network, and the same step and recovery run as after a sleep.
- Fail — A change retries the pre-recovery step three times when it is slow. How often to retry is the application's choice, and now it can't make it.

## Evidence

- **Host sleep recovers once** (test). A two-hour sleep gives one `Recovered`, after the step has reported and within one tick of waking. [Source](../../../../ganzir-suspend-sim/tests/recover.rs)
- **Short sleep goes unnoticed** (test). A 55-second sleep runs no step and sends no `Recovered`. [Source](../../../../ganzir-suspend-sim/tests/recover.rs)
- **Jump threshold** (test). A gap of one tick plus one minute starts nothing, and one millisecond more starts a recovery. [Source](../../../src/tests.rs)
- **Application reason** (test). A `Recover` Request gives one `Recovered` carrying the application's reason, and then its answer. [Source](../../../../ganzir-suspend-sim/tests/recover.rs)
- **Preparation comes first** (test). `Recovered` follows `RecoveryPrepared`. [Source](../../../../ganzir-suspend-sim/tests/recover.rs)
- **Pending recoveries merge** (test). Two `Recover` Requests run one step, send one `Recovered` and are both answered. [Source](../../../../ganzir-suspend-sim/tests/recover.rs)
- **Work before a sleep is noticed** (none). After a sleep nobody suspended for, participants can start work for up to one tick before the recovery.
- **Untested on a sleeping host** (none). Sleep detection is shown in simulation and unit tests. No test puts a real host to sleep with real time.
