---
kind: story
parents: [actionable-failures, expressible-and-replayable]
related: []
evidence: []
---

# Find out what went wrong

Someone investigating a failure wants a detailed record, kept on disk, of what the application did leading up to it, more detailed than what they watch live. They want to trace a bad outcome back to its cause, such as a request answered late, a timer that fired twice or a job that never finished, often when the run can't be reproduced or wasn't recorded. They might read it themselves, or hand it to a coding agent to reconstruct what happened and reproduce it.

## Scope

Investigating a past run using a detailed log kept on disk.

## Unsupported shapes

Managing log rotation and retention. Reproducing a run exactly from its log.

## Product

- [The deterministic log line format](../product/log-format.md)
