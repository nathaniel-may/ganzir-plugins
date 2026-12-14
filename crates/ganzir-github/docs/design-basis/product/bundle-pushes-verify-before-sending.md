---
kind: product
parents: [ganzir-github/work-with-pull-requests-my-way, ganzir-github/work-with-the-whole-pull-request, my-application-can-look-after-itself]
related: []
evidence:
  - claim: invalid-request
    tier: test
    at: crates/ganzir-github-push-sim/tests/pushes/answers.rs::a_request_that_cannot_be_used_is_refused_before_git_runs
    asserts: "Invalid fields refuse the Request before running git."
  - claim: bundle-staging
    tier: test
    at: crates/ganzir-github-push-tokio/tests/pushes/stages.rs::a_push_uses_the_staged_bundle_after_the_original_is_replaced
    asserts: "Replacing the original after the copy leaves the staged commit as the one that gets pushed."
  - claim: bundle-size
    tier: test
    at: crates/ganzir-github-push-tokio/tests/pushes/answers.rs::a_bundle_over_the_size_limit_is_refused
    asserts: "The byte limit produces BundleTooLarge before a push."
  - claim: bundle-branch
    tier: test
    at: crates/ganzir-github-push-tokio/tests/pushes/answers.rs::a_bundle_with_two_branches_or_another_one_is_refused_with_what_it_holds
    asserts: "An extra branch or a different branch is refused."
  - claim: bundle-tip
    tier: test
    at: crates/ganzir-github-push-sim/tests/pushes/answers.rs::a_bundle_that_is_not_what_the_request_says_is_never_sent
    asserts: "A mismatch between the bundle tip and requested commit is refused before sending."
  - claim: missing-history
    tier: test
    at: crates/ganzir-github-push-tokio/tests/pushes/answers.rs::a_bundle_that_lacks_history_is_refused_with_the_missing_commits
    asserts: "Missing prerequisite history produces MissingCommits before a push."
  - claim: ancestry
    tier: test
    at: crates/ganzir-github-push-tokio/tests/pushes/answers.rs::a_branch_that_does_not_build_on_its_base_is_refused
    asserts: "A branch that does not descend from the expected old commit or starting point is refused."
  - claim: push-workflows
    tier: test
    at: crates/ganzir-github-push-tokio/tests/pushes/workflows.rs::a_push_that_changes_workflow_files_is_refused_with_the_files
    asserts: "Workflow changes produce a typed refusal that lists the files."
  - claim: new-branch-workflows
    tier: test
    at: crates/ganzir-github-push-tokio/tests/pushes/workflows.rs::a_new_branch_with_nothing_to_compare_with_is_refused_unless_changes_are_allowed
    asserts: "A new branch without a starting point needs Allow."
  - claim: successful-push
    tier: test
    at: crates/ganzir-github-push-tokio/tests/pushes/answers.rs::a_new_branch_and_an_update_are_pushed
    asserts: "A creation and an update leave the requested ref at the requested commit."
  - claim: remote-ref-race
    tier: test
    at: crates/ganzir-github-push-tokio/tests/pushes/answers.rs::a_branch_that_moves_during_the_push_is_refused
    asserts: "A racing ref move is preserved and reported."
  - claim: real-push
    tier: none
    asserts: "The receive-pack exchange has only been checked against a local Git server."
  - claim: bundle-contents
    tier: test
    at: crates/ganzir-github-push-tokio/tests/pushes/hostile.rs::files_in_a_bundle_start_no_program_and_name_no_address
    asserts: "Files inside a bundle neither start programs nor choose addresses."
  - claim: clean-environment
    tier: test
    at: crates/ganzir-github-push-tokio/tests/pushes/hostile.rs::the_applications_surroundings_do_not_reach_git
    asserts: "Git does not inherit the tested application configuration and environment."
  - claim: redirects
    tier: test
    at: crates/ganzir-github-push-tokio/tests/pushes/hostile.rs::a_redirect_is_not_followed
    asserts: "A redirect sends nothing to its destination."
  - claim: push-progress
    tier: test
    at: crates/ganzir-github-push-tokio/tests/pushes/stages.rs::a_landed_push_reports_each_stage_once_in_order
    asserts: "A successful push reports each stage’s Outcome once in order, including the branch read after a lost response."
  - claim: push-refusal-progress
    tier: test
    at: crates/ganzir-github-push-tokio/tests/pushes/stages.rs::a_refusal_at_each_stage_reports_the_completed_prefix_once
    asserts: "A refusal at each stage reports the completed stages once and reports no later stage."
  - claim: push-stop-progress
    tier: test
    at: crates/ganzir-github-push-tokio/tests/pushes/stages.rs::shutdown_stops_each_stoppable_stage_once
    asserts: "Stopping reports the completed stages once and stops each stage that can be stopped."
  - claim: push-drain-progress
    tier: test
    at: crates/ganzir-github-push-tokio/tests/pushes/stages.rs::shutdown_allows_a_committed_push_and_its_branch_read_to_report_once
    asserts: "A committed push and its branch read each report once during Stopping."
---

# A bundle push verifies the proposed branch before sending it

## Scope

The bundle, arguments, git environment and remote ref for a `PushBundle` Request.

## Decision

The adapter validates the Request, copies the bundle into a private temporary directory and checks it in a fresh repository before pushing. The bundle must fit its byte limit and contain exactly the named branch at the requested commit with its full history. An update must descend from the expected remote commit, and a new branch with a starting point must descend from that commit. Under Refuse the adapter checks workflow changes before pushing, and a new branch without a starting point requires Allow.

The adapter pushes the checked commit and branch to the configured server only if the server still finds the expected old ref. Git runs without a checkout, ambient configuration, credential helpers or redirects, so files inside the bundle cannot choose a program or server through those Git features. A push reports refusals with typed reasons. The adapter reports each stage to the push plugin as a typed Outcome.

## Not promised

A sandbox for git itself or general resource containment. Git parses untrusted data as the application user. The input-byte and time limits do not cap unpacked size or memory. The application controls its git executable and server settings. For a new branch the application supplies a trusted starting point. The ancestry check establishes that the commit is in the bundle’s history. Remote presence of that starting point is outside the check. The runtime’s rustdoc describes what happens if the process is killed.

## Stability

Verification precedes a push, and a race that changes the expected remote ref cannot cause it to be overwritten.

## Cost

An input bundle must include the whole branch history. The runtime uses temporary disk space and checks the unpacked objects.

## Rejected

- Fetch into the application’s ordinary checkout. User configuration and checked-out files have effects beyond this Request.
- Push an update without a remote ref expectation. A concurrent update could be overwritten.

## Test

Can a different head, incomplete history, unrelated ancestry or a moved remote branch be published by the Request? Can bundle contents select a program or address through git configuration or checkout? Yes fails.

## Cases

- Pass — The bundle names another branch. The adapter refuses before it starts a push.
- Fail — The same path is checked and opened later from an untrusted directory for the actual push.

## Evidence

- **Invalid request** (test). Invalid fields refuse the Request before running git. [Source](../../../../ganzir-github-push-sim/tests/pushes/answers.rs)
- **Bundle staging** (test). Replacing the original after the copy leaves the staged commit as the one that gets pushed. [Source](../../../../ganzir-github-push-tokio/tests/pushes/stages.rs)
- **Bundle size** (test). The byte limit produces BundleTooLarge before a push. [Source](../../../../ganzir-github-push-tokio/tests/pushes/answers.rs)
- **Bundle branch** (test). An extra branch or a different branch is refused. [Source](../../../../ganzir-github-push-tokio/tests/pushes/answers.rs)
- **Bundle tip** (test). A mismatch between the bundle tip and requested commit is refused before sending. [Source](../../../../ganzir-github-push-sim/tests/pushes/answers.rs)
- **Missing history** (test). Missing prerequisite history produces MissingCommits before a push. [Source](../../../../ganzir-github-push-tokio/tests/pushes/answers.rs)
- **Ancestry** (test). A branch that does not descend from the expected old commit or starting point is refused. [Source](../../../../ganzir-github-push-tokio/tests/pushes/answers.rs)
- **Push workflows** (test). Workflow changes produce a typed refusal that lists the files. [Source](../../../../ganzir-github-push-tokio/tests/pushes/workflows.rs)
- **New branch workflows** (test). A new branch without a starting point needs Allow. [Source](../../../../ganzir-github-push-tokio/tests/pushes/workflows.rs)
- **Successful push** (test). A creation and an update leave the requested ref at the requested commit. [Source](../../../../ganzir-github-push-tokio/tests/pushes/answers.rs)
- **Remote ref race** (test). A racing ref move is preserved and reported. [Source](../../../../ganzir-github-push-tokio/tests/pushes/answers.rs)
- **Real push** (none). The receive-pack exchange has only been checked against a local Git server. [Source](../what-hasnt-been-shown.md#bundle-transport)
- **Bundle contents** (test). Files inside a bundle neither start programs nor choose addresses. [Source](../../../../ganzir-github-push-tokio/tests/pushes/hostile.rs)
- **Clean environment** (test). Git does not inherit the tested application configuration and environment. [Source](../../../../ganzir-github-push-tokio/tests/pushes/hostile.rs)
- **Redirects** (test). A redirect sends nothing to its destination. [Source](../../../../ganzir-github-push-tokio/tests/pushes/hostile.rs)
- **Push progress** (test). A successful push reports each stage’s Outcome once in order, including the branch read after a lost response. [Source](../../../../ganzir-github-push-tokio/tests/pushes/stages.rs)
- **Push refusal progress** (test). A refusal at each stage reports the completed stages once and reports no later stage. [Source](../../../../ganzir-github-push-tokio/tests/pushes/stages.rs)
- **Push stop progress** (test). Stopping reports the completed stages once and stops each stage that can be stopped. [Source](../../../../ganzir-github-push-tokio/tests/pushes/stages.rs)
- **Push progress during Stopping** (test). A committed push and its branch read each report once during Stopping. [Source](../../../../ganzir-github-push-tokio/tests/pushes/stages.rs)
