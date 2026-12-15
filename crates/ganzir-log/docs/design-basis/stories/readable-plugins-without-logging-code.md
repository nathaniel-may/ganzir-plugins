---
kind: story
parents: [where-the-answer-is-known, mechanism-not-policy]
related: []
evidence: []
---

# Readable plugins without logging code

A plugin author wants everything their plugin sends and receives to appear readably in the application's logs, without writing a log call for each message.

## Scope

Making a plugin's Messages and Commands readable in the application's logs.

## Unsupported shapes

Inferring facts about a plugin's work that never appear in its Messages, Commands or Adapter events.

## Product

- [The deterministic log line format](../product/log-format.md)
