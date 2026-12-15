---
kind: story
parents: [mechanism-not-policy, trustworthy-for-people]
related: []
evidence: []
---

# Change settings while running

Someone running a long-lived application wants to adjust it while it keeps going, because stopping it would interrupt work in flight or lose the problem they're investigating. They want to know which edits need a restart and keep the application working after a bad edit.

- Allow more concurrent workers when there's headroom.
- Slow a poll interval to stay under an API rate limit.
- Give a slow external check more time.
- Raise the log level to debug while chasing a bug.
- Tune timeouts, retries or circuit breakers.
- Change a rate limit or turn on a feature flag.
- Point at a different service without dropping connections.

## Scope

File edits during a run, including finding out which edits need a restart and whether an edit was accepted.

## Unsupported shapes

Pushing settings from another instance or applying startup-only settings to a running instance.

## Product

- [Live config contract](../product/live-config-contract.md)
