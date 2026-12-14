---
kind: product
parents: [ganzir-github/work-with-pull-requests-my-way, my-application-can-look-after-itself]
related: []
evidence:
  - claim: merge-permissions
    tier: test
    at: crates/ganzir-github-sim/tests/operations/merging.rs::each_request_asks_for_its_own_permissions_and_startup_lists_them_all
    asserts: "Merge selects the same permission set for Allow and Refuse. The auto-merge sets distinguish the two choices."
  - claim: push-permissions
    tier: test
    at: crates/ganzir-github-push/src/request.rs::only_a_push_that_allows_workflow_changes_asks_for_that_permission
    asserts: "Only the permissive push set includes Workflows write."
  - claim: merge-workflows
    tier: test
    at: crates/ganzir-github-sim/tests/operations/merging.rs::a_workflow_change_is_refused_before_anything_is_sent
    asserts: "A merge with a known workflow change stops before writing."
  - claim: complete-files
    tier: test
    at: crates/ganzir-github-sim/tests/operations/merging.rs::a_list_of_files_that_cannot_be_read_whole_is_refused
    asserts: "Merge preparation refuses an incomplete changed-file list."
  - claim: stable-base
    tier: test
    at: crates/ganzir-github-sim/tests/operations/merging.rs::a_base_that_changes_during_the_reads_stops_the_merge
    asserts: "A changed base name or a changed commit under Refuse stops the merge."
  - claim: push-workflows
    tier: test
    at: crates/ganzir-github-push-tokio/tests/pushes/workflows.rs::a_push_that_changes_workflow_files_is_refused_with_the_files
    asserts: "The push refuses changed workflow files, including changes reverted later in the branch."
  - claim: typed-refusal
    tier: test
    at: crates/ganzir-github-sim/tests/operations/merging.rs::a_merge_refusal_names_its_reason_before_and_after_the_write
    asserts: "The merge classifies recognized service refusals."
  - claim: typed-push-refusal
    tier: test
    at: crates/ganzir-github-push/src/report/tests.rs::githubs_refusals_are_told_apart
    asserts: "Recognized server wording becomes WorkflowsNotPermitted."
  - claim: service-workflow-permission-on-merge-and-update
    tier: test
    at: crates/plugins-live-check/src/checks.rs::workflow
    asserts: "On 2026-12-14, GitHub accepted a merge and a branch update that brought in workflow changes without Workflows write."
  - claim: service-workflow-permission-on-push
    tier: none
    asserts: "A controlled GitHub push comparison with and without Workflows write still needs recorded receive-pack diagnostics."
---

# Each merge or push chooses whether workflow files may change

## Scope

`MergePullRequest`, `EnableAutoMerge`, and `PushBundle`. The option concerns paths under `.github/workflows`.

## Decision

Each merge, auto-merge enable and bundle push Request carries its own choice about workflow changes. Under Refuse, merge preparation stops for known workflow changes or an incomplete changed-file list, and checks that the base branch and commit still match after reading that list. A push under Refuse checks the proposed update, including changes later undone within the pushed history. For `PushBundle` and `EnableAutoMerge`, Allow asks for Workflows write and Refuse leaves it out. `MergePullRequest` uses Contents write, Pull requests read, and Metadata read for either choice. A workflow permission refusal recognized by the plugin has a typed reason.

GitHub requires Workflows write for a push that adds or changes a workflow file. [GitHub's permissions for Git access](https://docs.github.com/en/apps/creating-github-apps/registering-a-github-app/choosing-permissions-for-a-github-app#choosing-permissions-for-git-access)

On 2026-12-14, live checks against GitHub showed that a merge and a branch update can each bring in a workflow change without Workflows write. For a merge, the plugin's preparation check alone enforces Refuse.

## Not promised

A pin on the merge base after the last read, or on the future head of an enabled auto-merge. GitHub enforces its own permissions and branch rules. `UpdateBranch` has its own contract and can report a workflow permission refusal.

## Stability

Refuse must keep its local precheck. Merge tokens omit Workflows write for either choice. Allow leaves the decision about repository policy to GitHub.

## Rejected

- Grant Workflows write by default. Reading what will merge can race with a change to the base.
- Assume a truncated file list contains every workflow path.

## Test

Does the caller choose on each Request, and can a Request that refuses workflows proceed only after the applicable local check?

## Cases

- Pass — A rename out of the workflow directory is reported as a workflow change.
- Fail — A merge proceeds with a truncated changed-file list under Refuse.

## Evidence

- **Merge permissions** (test). Merge selects the same permission set for Allow and Refuse. The auto-merge sets distinguish the two choices. [Source](../../../../ganzir-github-sim/tests/operations/merging.rs)
- **Push permissions** (test). Only the permissive push set includes Workflows write. [Source](../../../../ganzir-github-push/src/request.rs)
- **Merge workflows** (test). A merge with a known workflow change stops before writing. [Source](../../../../ganzir-github-sim/tests/operations/merging.rs)
- **Complete files** (test). Merge preparation refuses an incomplete changed-file list. [Source](../../../../ganzir-github-sim/tests/operations/merging.rs)
- **Stable base** (test). A changed base name or a changed commit under Refuse stops the merge. [Source](../../../../ganzir-github-sim/tests/operations/merging.rs)
- **Push workflows** (test). The push refuses changed workflow files, including changes reverted later in the branch. [Source](../../../../ganzir-github-push-tokio/tests/pushes/workflows.rs)
- **Typed refusal** (test). The merge classifies recognized service refusals. [Source](../../../../ganzir-github-sim/tests/operations/merging.rs)
- **Typed push refusal** (test). Recognized server wording becomes WorkflowsNotPermitted. [Source](../../../../ganzir-github-push/src/report/tests.rs)
- **Service workflow permission on merge and branch update** (test). In the live checks on 2026-12-14, GitHub merged a workflow change with Contents write, Pull requests read, and Metadata read. GitHub also accepted a branch update that brought in a workflow change without Workflows write. [Live checks](../../../../plugins-live-check/README.md)
- **Service workflow permission on push** (none). A controlled comparison with and without Workflows write still needs recorded receive-pack diagnostics. [Push scratch check](../what-hasnt-been-shown.md#bundle-transport)
