---
kind: product
parents: [ganzir-github/work-with-pull-requests-my-way, my-application-can-look-after-itself]
related: [ganzir-github-app/operations-declare-their-access, more-access-than-was-given]
evidence:
  - claim: declared-and-selected
    tier: test
    at: crates/ganzir-github-sim/tests/operations/merging.rs::each_request_asks_for_its_own_permissions_and_startup_lists_them_all
    asserts: "Merge Requests select their permission sets and startup can list every declared set."
  - claim: mint-scope
    tier: test
    at: crates/ganzir-github-app/src/provider.rs::mint_body
    asserts: "The doctest checks that the mint names one repository, the requested permission and Metadata read."
  - claim: push-scope
    tier: test
    at: crates/ganzir-github-push-tokio/tests/pushes/workflows.rs::a_push_that_leaves_workflow_files_alone_lands_without_that_permission
    asserts: "The push uses the set without Workflows write."
  - claim: push-repository
    tier: test
    at: crates/ganzir-github-push-tokio/tests/pushes/answers.rs::a_server_that_does_not_let_the_login_in_is_told_apart
    asserts: "A token source that refuses the Request's repository stops the push before contacting the server."
  - claim: undeclared-sends-nothing
    tier: test
    at: crates/ganzir-github-sim/tests/operations/merging.rs::a_request_for_unlisted_permissions_sends_nothing
    asserts: "An undeclared set produces InvalidStep and sends nothing."
---

# Each Request selects one declared permission set

## Scope

The repository and exact permission set sent to the token provider and the sets startup can enumerate.

## Decision

An operation declares every permission set it supports, and startup can list those sets without making Requests. The Request fields choose one set, and the plugin asks for a token with that set and Metadata read for its repository. An HTTP operation that selects an undeclared set fails before sending anything.

## Not promised

Automatic discovery of the application’s installed operations from the token provider, or a check that third-party operation code uses only the privileges it intended. GitHub grants permissions at its own granularity.

## Stability

A Request must keep its declared set and runtime selection in agreement. A new permission requirement changes what an installation must provide.

## Rejected

- Mint a token for the union of all installed operations on every Request. A reader would carry write access.
- Keep a separate handwritten startup permission table. It can drift from the operation declarations.

## Test

Can startup list every set without constructing sample Requests, and does an undeclared runtime selection fail before sending?

## Cases

- Pass — A merge that refuses workflow changes selects a set without Workflows write. Both that set and the opt-in set are visible at startup.
- Fail — A selection outside the declaration silently mints a token.

## Evidence

- **Declared and selected** (test). Merge Requests select their permission sets and startup can list every declared set. [Source](../../../../ganzir-github-sim/tests/operations/merging.rs)
- **Mint scope** (test). The doctest checks that the mint names one repository, the requested permission and Metadata read. [Source](../../../../ganzir-github-app/src/provider.rs)
- **Push scope** (test). The push uses the set without Workflows write. [Source](../../../../ganzir-github-push-tokio/tests/pushes/workflows.rs)
- **Push repository** (test). A token source that refuses the Request's repository stops the push before contacting the server. [Source](../../../../ganzir-github-push-tokio/tests/pushes/answers.rs)
- **Undeclared sends nothing** (test). An undeclared set produces InvalidStep and sends nothing. [Source](../../../../ganzir-github-sim/tests/operations/merging.rs)
