---
kind: story
parents: [expressible-and-replayable]
related: []
evidence: []
---

# See a past run's config

Someone investigating a past run, whether a failure or a replay, wants to know exactly what settings it ran with, without that exposing the secrets it used.

## Scope

Inspecting the settings recorded at startup for a past run.

## Unsupported shapes

Recovering unrecorded settings or secret values from a recording.

## Product

- [Config contract](../product/config-contract.md)
- [Secrets from commands](../product/secrets-from-commands.md)
