---
kind: product
parents: [ganzir-suspend/quiet-before-sleep, ganzir-suspend/decide-what-suspending-means, my-application-can-look-after-itself]
related: [ganzir-suspend/suspend-waits-for-participants, ganzir-suspend/suspend-by-request, ganzir-suspend/participants-from-the-roster]
evidence:
  - claim: status-reports-progress
    tier: test
    at: crates/ganzir-suspend-sim/tests/sim.rs::open_groups_change_and_disappear_before_settlement
    asserts: "The status shows changed groups for an open hold and drops its groups when it closes."
---

# Status reports what the suspend waits for

## Scope

What application logic can learn about the suspend and resume cycle.

## Decision

The plugin sends a `SuspendStatus` snapshot on Started if it has yet to send one, and whenever the snapshot changes. It distinguishes running, suspending, suspended and resuming. While suspending, it publishes the groups from open holds, elapsed milliseconds sampled from the time plugin, and whether the slow-suspend delay passed. Plugins choose what to put in their groups. Session IDs stay in Requests.

The application decides what to show to an operator and how to act on a slow suspend.

## Not promised

- Rendering or input handling.
- Exact timing between samples, or a stream of identical snapshots.
- Details a participant has not reported.

## Stability

Other application logic can observe each phase, and can see the groups of open holds even before the slow-suspend delay.

## Rejected

- **Draw a status line from the suspend plugin.** A terminal status provides nothing an unattended application can act on.
- **Report only when settlement is late.** The application could not present progress before the threshold.

## Test

Can a plugin that has no terminal observe the open holds’ reported work and when the suspend settles?

## Cases

- Pass — An appliance reports held work through its own display.
- Fail — A stuck suspend can be discovered only from a log.

## Evidence

- The simulation reads status updates with a timer and several participants. [Source](../../../../ganzir-suspend-sim/tests/sim.rs)
