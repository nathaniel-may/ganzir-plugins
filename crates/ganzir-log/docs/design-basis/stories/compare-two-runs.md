---
kind: story
parents: [expressible-and-replayable]
related: []
evidence: []
---

# Compare two runs

Someone rerunning a test or replaying a recorded run wants two runs of the same scenario to produce the same log, so a diff shows only real changes in behaviour. A snapshot test, for example, should fail only when behaviour changed.

## Scope

Comparing logs from repeated simulations of the same scenario.

## Unsupported shapes

Expecting identical logs from production runs with different clocks, instance ids or concurrent event orders.

## Product

- [The deterministic log line format](../product/log-format.md)
