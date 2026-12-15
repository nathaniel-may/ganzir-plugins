---
kind: story
parents: [trustworthy-for-people]
related: []
evidence: []
---

# Follow a running application

Someone running an application wants to watch what it's doing as it happens, such as which requests came in, which were answered and which are taking too long, in a terminal and without attaching a debugger. They want to tell whether it's healthy and see where it's stuck.

## Scope

Following an instance's activity as it happens from a terminal.

## Unsupported shapes

Sampling or rate-limiting lines during a busy run.

## Product

- [The deterministic log line format](../product/log-format.md)
