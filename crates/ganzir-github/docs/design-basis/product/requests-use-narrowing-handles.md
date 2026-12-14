---
kind: product
parents: [ganzir-github/work-with-pull-requests-my-way, my-application-can-look-after-itself]
related: [more-access-than-was-given]
evidence:
  - claim: access-intersections
    tier: test
    at: crates/ganzir-github-sim/tests/operations/main.rs::access_checks_types_names_and_repository_intersections
    asserts: "Child handles refuse types and repositories outside their parents."
  - claim: push-uses-access
    tier: test
    at: crates/ganzir-github-push-sim/tests/pushes/answers.rs::a_push_is_only_made_through_access
    asserts: "A push requires a handle with its type and repository."
  - claim: wait-read-access
    tier: test
    at: crates/ganzir-github-sim/tests/checks/waits.rs::a_wait_outside_the_access_handle_is_not_allowed
    asserts: "A wait whose read handle refuses access ends with NotAllowed."
---

# Requests go through an access handle that can only narrow

## Scope

Creating typed operation Requests, including push Requests. The check wait has its own handle for the reads it issues.

## Decision

The plugins take typed Requests created through an access handle, including Requests to push a bundle.

A child handle can only grant operation types from its parent and repositories allowed by both handles. An access handle returns an `AccessError` when it refuses an operation. A check wait ends with `Conclusion::NotAllowed` if its read handle refuses the read.

## Not promised

An in-process security boundary. Code with ordinary Rust access can create `Access::full()`, define an operation, or use a token source directly if given one. The handle limits the requests made through it. Give the application independent control over the token source and isolate code that needs a security boundary.

## Stability

A narrower handle cannot regain a repository or operation omitted by its parent.

## Rejected

- Check only names. Two Rust types can try to claim the same Message name.
- Use the GitHub App token alone as the application capability. Its permissions cover multiple operations.

## Test

Can an application give one part the ability to comment on its repository while refusing approval and merge through that handle and its descendants?

## Cases

- Pass — A review tool receives a handle that can read and comment on one repository. An attempted approval returns an access error.
- Fail — A child can add merging or recover all repositories.

## Evidence

- **Access intersections** (test). Child handles refuse types and repositories outside their parents. [Source](../../../../ganzir-github-sim/tests/operations/main.rs)
- **Push uses access** (test). A push requires a handle with its type and repository. [Source](../../../../ganzir-github-push-sim/tests/pushes/answers.rs)
- **Wait read access** (test). A wait whose read handle refuses access ends with NotAllowed. [Source](../../../../ganzir-github-sim/tests/checks/waits.rs)
