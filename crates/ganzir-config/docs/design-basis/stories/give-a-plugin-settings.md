---
kind: story
parents: [mechanism-not-policy]
related: []
evidence: []
---

# Give a plugin settings

A plugin author wants people running an application to be able to tune the behavior it gets from their plugin. The author wants to offer these settings without writing file handling or parsing code. They want it to keep working with sensible defaults when nobody configures it.

## Scope

Offering settings and defaults for behavior an application gets from a plugin.

## Unsupported shapes

Adding new configurable fields to a plugin in an already built application.

## Product

- [Config file](../product/config-file.md)
- [Config contract](../product/config-contract.md)
