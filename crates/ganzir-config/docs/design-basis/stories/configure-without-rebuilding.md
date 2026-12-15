---
kind: story
parents: [trustworthy-for-people, mistakes-surface-early]
related: []
evidence: []
---

# Configure without rebuilding

Someone running an application wants to change how it behaves by editing a file without recompiling. They might change which repository it watches, how often it polls, or where it writes logs. If they mistype a setting, they want to find out right away and clearly: which setting is wrong, what they wrote and what would be accepted, so they can fix it in one edit. For example, a misspelled key, a duration written as `30` instead of `"30 seconds"`, or an agent name a plugin doesn't support.

## Scope

Editing an application's settings file before starting it and finding mistakes at startup.

## Unsupported shapes

Fetching settings from a remote service. Keeping a secret hidden after it was written into an ordinary setting instead of given as a secret reference.

## Product

- [Config file](../product/config-file.md)
- [Config contract](../product/config-contract.md)
