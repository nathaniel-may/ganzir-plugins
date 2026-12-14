---
kind: product
parents: [ganzir-github/work-with-pull-requests-my-way, my-application-can-look-after-itself]
related: [a-false-answer]
evidence:
  - claim: all-checks
    tier: test
    at: crates/ganzir-github-sim/tests/operations/checks.rs::every_kind_of_check_is_read_between_two_looks_at_the_pull_request
    asserts: "The script requires reads of workflow runs, statuses and rollup on the named head."
  - claim: real-check-accounting
    tier: none
    asserts: "GitHub has yet to demonstrate the counts, visibility and permission behavior used by the check reader."
  - claim: capped-list
    tier: test
    at: crates/ganzir-github-sim/tests/operations/checks.rs::lists_past_the_cap_are_marked_incomplete
    asserts: "A capped list is marked incomplete."
  - claim: hidden-check
    tier: test
    at: crates/ganzir-github-sim/tests/operations/checks.rs::a_concealed_check_run_makes_the_list_incomplete
    asserts: "Rollup counts reveal a hidden check run."
  - claim: shifted-list
    tier: test
    at: crates/ganzir-github-sim/tests/operations/checks.rs::a_list_that_changes_between_its_pages_is_not_trusted
    asserts: "Inconsistent lists are refused and never returned as complete."
  - claim: shifted-retry
    tier: test
    at: crates/ganzir-github-sim/tests/checks/waits.rs::a_shifted_read_is_retried_even_when_the_rule_accepts_anything
    asserts: "A shifted read reports failure even with an accepting Rule. A fresh complete read reports recovery and can end the wait successfully."
  - claim: application-rule
    tier: test
    at: crates/ganzir-github-sim/tests/checks/waits.rs::an_incomplete_read_is_never_good_enough_under_any_rule
    asserts: "An application Rule that approves the visible results cannot override the completeness check."
  - claim: required-check-poster
    tier: test
    at: crates/ganzir-github-sim/tests/checks/waits.rs::a_required_check_uses_the_named_posters_id
    asserts: "A required name matches the selected App or status account ID. An unmet requirement is reported when the wait expires."
  - claim: real-check-posters
    tier: none
    asserts: "Live GitHub responses have yet to confirm App and status creator fields under the existing read grant."
  - claim: incomplete-is-not-approval
    tier: test
    at: crates/ganzir-github-sim/tests/checks/waits.rs::an_incomplete_read_is_never_good_enough_under_any_rule
    asserts: "An accepting Rule gets Incomplete for a partial read."
  - claim: moved-head
    tier: test
    at: crates/ganzir-github-sim/tests/checks/waits.rs::a_head_that_moves_between_pages_ends_the_wait_with_the_new_head
    asserts: "A head move ends the wait and names the new head."
  - claim: open-and-ready
    tier: test
    at: crates/ganzir-github-sim/tests/checks/waits.rs::a_pull_request_that_is_merged_closed_or_a_draft_ends_the_wait_whatever_its_checks
    asserts: "The wait refuses a draft, closed or already merged pull request."
  - claim: read-facts
    tier: test
    at: crates/ganzir-github-sim/tests/checks/waits.rs::reads_that_fail_and_recover_are_reported_once_each
    asserts: "The wait reports failure and recovery once each."
  - claim: permanent-failure
    tier: test
    at: crates/ganzir-github-sim/tests/checks/waits.rs::a_failure_that_stays_ends_the_wait
    asserts: "A lasting failure ends the wait."
  - claim: expiry
    tier: test
    at: crates/ganzir-github-sim/tests/checks/waits.rs::a_limit_ends_the_wait_with_what_the_last_look_found
    asserts: "At expiry the wait returns its last observation."
---

# The application judges checks and an incomplete read cannot pass

## Scope

Checks read for a pull request head, and the result of waiting for the application’s Rule.

## Decision

The check reader gathers workflow runs, commit statuses and the GraphQL rollup for the pull request head. When a list hits its cap or the rollup reveals a hidden run, `Checks::incomplete()` reports the missing data. A count that changes between pages or disagrees with a complete-looking list can end the read with `ReadChecksRefusal::Shifted` and the wait can read again.

Every wait uses the application’s pure `Rule` and returns `GoodEnough` only for complete checks on the pinned head of an open, ready pull request. If the Rule accepts a partial read, the wait reports `Incomplete`. The wait reports temporary read failures and recovery as Facts, and ends with a typed conclusion for a permanent failure, a moved head or an expired wait.

A check run carries the App ID and slug from its check suite when GitHub
names the App. Commit statuses come from the REST list, which includes
the submitting account where the combined status omits it. The reader
keeps the latest submission for each case-insensitive context and creator. The default
judgment still uses the latest submission per context. An application
can require a successful name in `AllChecksPass` and bind it to an App ID
for a check run or a creator account ID for a commit status. An unmet
requirement keeps the wait open and can name the expected poster at
expiry. Both reads use the existing read grant.

[GitHub GraphQL public schema](https://docs.github.com/en/graphql/overview/public-schema) ·
[GitHub REST commit statuses](https://docs.github.com/en/rest/commits/statuses)

## Not promised

An atomic snapshot of all GitHub endpoints or a prediction of what GitHub’s branch rules permit. Completeness is judged using the lists, counts and data GitHub supplies. A matching check from an unidentified poster cannot satisfy an ID requirement. A later head needs a new wait. Changes to checks after a successful wait can still affect what GitHub allows.

## Stability

A custom Rule keeps control over what is sufficient. The completeness and head checks apply to every Rule.

## Cost

Checking several lists, comparing totals and re-reading the pull request can take multiple round trips. A long wait can encounter rate limits. The status list includes revisions to
a context. A busy context can use up the read cap, causing the wait to
report incomplete checks.

## Rejected

- Decide from GitHub’s summary alone. It can count runs the application policy would judge differently.
- Treat missing or inaccessible check data as success.
- Match posters by slug or login. Both can be renamed and reused.
- Use the combined REST status for a poster requirement. It omits the
  creator and collapses submissions from different accounts.

## Test

Can a rule that accepts every input cause a partial check read to authorize a merge through a successful wait? Yes fails. Can a same-named
check from an unknown or different poster satisfy an ID requirement? Yes fails.

## Cases

- Pass — An omitted check run leaves an incomplete result even when the Rule accepts the visible checks.
- Fail — A paginated response yields success after only its first page.
- Pass — The observed checks include successful runs with the required name
  from two Apps, and the required App's run satisfies the requirement.
- Fail — The wait approves a check whose name matches but whose App ID is absent.

## Evidence

- **All checks** (test). The script requires reads of workflow runs, statuses and rollup on the named head. [Source](../../../../ganzir-github-sim/tests/operations/checks.rs)
- **Real check accounting** (none). GitHub has yet to demonstrate the counts, visibility and permission behavior used by the check reader. [Source](../what-hasnt-been-shown.md#checks-and-file-lists)
- **Capped list** (test). A capped list is marked incomplete. [Source](../../../../ganzir-github-sim/tests/operations/checks.rs)
- **Hidden check** (test). Rollup counts reveal a hidden check run. [Source](../../../../ganzir-github-sim/tests/operations/checks.rs)
- **Shifted list** (test). Inconsistent lists are refused and never returned as complete. [Source](../../../../ganzir-github-sim/tests/operations/checks.rs)
- **Shifted retry** (test). A shifted read reports failure even with an accepting Rule. A fresh complete read reports recovery and can end the wait successfully. [Source](../../../../ganzir-github-sim/tests/checks/waits.rs)
- **Application rule** (test). An application Rule that approves the visible results cannot override the completeness check. [Source](../../../../ganzir-github-sim/tests/checks/waits.rs)
- **Incomplete is not approval** (test). An accepting Rule gets Incomplete for a partial read. [Source](../../../../ganzir-github-sim/tests/checks/waits.rs)
- **Moved head** (test). A head move ends the wait and names the new head. [Source](../../../../ganzir-github-sim/tests/checks/waits.rs)
- **Open and ready** (test). The wait refuses a draft, closed or already merged pull request. [Source](../../../../ganzir-github-sim/tests/checks/waits.rs)
- **Read facts** (test). The wait reports failure and recovery once each. [Source](../../../../ganzir-github-sim/tests/checks/waits.rs)
- **Permanent failure** (test). A lasting failure ends the wait. [Source](../../../../ganzir-github-sim/tests/checks/waits.rs)
- **Expiry** (test). At expiry the wait returns its last observation. [Source](../../../../ganzir-github-sim/tests/checks/waits.rs)
- **Required check poster** (test). An unmet requirement is reported at expiry and only the selected App or account ID satisfies it. [Source](../../../../ganzir-github-sim/tests/checks/waits.rs)
- **Real check posters** (none). Live responses under the declared grant have yet to establish which poster fields GitHub supplies. [Source](../what-hasnt-been-shown.md#checks-and-file-lists)
