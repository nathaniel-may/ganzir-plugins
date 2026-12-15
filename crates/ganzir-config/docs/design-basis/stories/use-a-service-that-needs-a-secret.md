---
kind: story
parents: [downstream-control, expressible-and-replayable]
related: []
evidence: []
---

# Use a service that needs a secret

Someone wants a plugin to talk to a service that requires an authentication secret, such as an API token or a password. They want to keep the secret out of logs, error messages, recordings and files they commit. Anything that leaks there can be stolen.

## Scope

Using a secret to connect to an external service while keeping it out of the application's output.

## Unsupported shapes

Rotating a secret while the application runs.

## Product

- [Secrets from commands](../product/secrets-from-commands.md)
