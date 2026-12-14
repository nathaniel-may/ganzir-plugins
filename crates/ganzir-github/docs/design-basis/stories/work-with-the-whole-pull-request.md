---
kind: story
parents: [useful-across-domains]
related: []
evidence: []
---

# Anything I can do to a pull request on GitHub, I can do here

A release engineer builds branches on a separate machine and wants their release tool to carry each change through review. They want to be able to say, “I can bring in a branch built elsewhere, open its pull request, handle the review and changes, and merge it through the same typed interface.”

## Scope

Operations on the pull request itself. The operation table in the [pull request crate](../../../../ganzir-github-pull-requests/README.md) leads to the supported release surface. Bundle pushes serve the related case of supplying a branch.

## Unsupported shapes

- Left for later: operating merge queues, resolving review threads, dismissing reviews, setting milestones, locking conversations and reverting merged pull requests.
- Belongs elsewhere: issue, repository and release management.

## Product

- [Application-defined operations](../product/applications-add-operations.md)
- [Write outcomes](../product/one-write-and-an-honest-answer.md)
- [Bundle verification](../product/bundle-pushes-verify-before-sending.md)
