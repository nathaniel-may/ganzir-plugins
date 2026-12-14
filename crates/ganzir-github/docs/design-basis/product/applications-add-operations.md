---
kind: product
parents: [ganzir-github/work-with-pull-requests-my-way, ganzir-github/work-with-the-whole-pull-request]
related: []
evidence:
  - claim: custom-operation
    tier: test
    at: crates/ganzir-github-sim/tests/operations/main.rs::a_custom_operation_can_use_a_404_before_and_after_dispatch
    asserts: "A custom write handles a 404 before dispatch and while observing its result."
  - claim: custom-doctest
    tier: test
    at: crates/ganzir-github/src/example.md::Lock
    asserts: "The custom lock operation declares permissions, creates a typed Request and receives Done in simulation."
  - claim: push-uses-access
    tier: test
    at: crates/ganzir-github-push-sim/tests/pushes/answers.rs::a_push_is_only_made_through_access
    asserts: "The bundle plugin uses the same access handles for an effect outside the HTTP operation plugin."
  - claim: downstream-non-http
    tier: none
    asserts: "There is no downstream example that defines and serves its own non-HTTP Request."
---

# Application-defined operations use the same Request contract

## Scope

Extending the available operation types without editing a built-in operation list.

## Decision

An application can add its own HTTP operation with its own Request and Response names, permission sets and steps. The GitHub plugin runs it with the same access handles and write outcomes as built-in operations.

An application can also serve typed Requests for effects other than HTTP through its own plugin implementing the same access contract.

## Not promised

The application’s choice of endpoint, effect or attribution logic is correct. Custom operation authors own those choices. A custom plugin serving `Allowable` must enforce its own execution contract.

## Stability

An application operation can use the same generic plugin, access handle and token interface as a shipped HTTP operation.

## Rejected

- A closed enum of endpoints. Adding an operation needs a change to the central crate.
- Put callbacks that perform network effects on Messages. Replaying or simulating the steps would then depend on opaque behavior.

## Test

Can an application declare its own operation and use the same access and outcome mechanism as the shipped ones?

## Cases

- Pass — A custom read or write is wired alongside shipped operations.
- Fail — An application must modify the GitHub plugin to add one more HTTP endpoint.

## Evidence

- **Custom operation** (test). A custom write handles a 404 before dispatch and while observing its result. [Source](../../../../ganzir-github-sim/tests/operations/main.rs)
- **Custom doctest** (test). The custom lock operation declares permissions, creates a typed Request and receives Done in simulation. [Source](../../../src/example.md)
- **Push uses access** (test). The bundle plugin uses the same access handles for an effect outside the HTTP operation plugin. [Source](../../../../ganzir-github-push-sim/tests/pushes/answers.rs)
- **Downstream non-HTTP operation** (none). There is no downstream example that defines and serves its own non-HTTP Request.
