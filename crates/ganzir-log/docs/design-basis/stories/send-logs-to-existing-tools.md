---
kind: story
parents: [mechanism-not-policy, useful-across-domains]
related: []
evidence: []
---

# Send logs to existing tools

Someone operating an application among others wants its logs in a structured form their log tools can collect, search and alert on, such as Loki, Elasticsearch, Datadog or CloudWatch, or simply `jq` in a terminal. When several instances write to the same place, they want to tell them apart.

## Scope

Collecting and distinguishing structured records from one or more instances in existing tools.

## Unsupported shapes

Shipping logs to a remote service from inside the application.

## Product

- [The deterministic log line format](../product/log-format.md)
