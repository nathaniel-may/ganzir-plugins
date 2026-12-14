---
kind: story
parents: [mechanism-not-policy]
related: []
evidence: []
---

# I can work with pull requests in my own way

A maintainer directs an agent to build a release tool. Their team has separate rules for approvals and release checks, and the part that comments on reviews should have no ability to merge. They want to be able to say, “My application decides who may approve, which checks count and when to merge. My agent can add an operation the plugins lack and give each part only the operations it needs.”

## Scope

Application policy, operation extensions and access to the effects those operations perform.

## Unsupported shapes

- Deciding who in a team should approve a change or which checks the team ought to require.
- Isolating arbitrary code within the same process.

## Product

- [Narrowing access handles](../product/requests-use-narrowing-handles.md)
- [Per-Request permissions](../product/each-request-chooses-its-permissions.md)
- [Workflow changes](../product/workflow-changes-are-per-request.md)
- [Checks and the Rule](../product/complete-checks-use-the-applications-rule.md)
- [Application-defined operations](../product/applications-add-operations.md)
- [Write outcomes](../product/one-write-and-an-honest-answer.md)
- [Bundle verification](../product/bundle-pushes-verify-before-sending.md)
