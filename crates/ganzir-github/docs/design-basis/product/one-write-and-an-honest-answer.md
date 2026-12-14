---
kind: product
parents: [ganzir-github/work-with-pull-requests-my-way, ganzir-github/work-with-the-whole-pull-request, my-application-can-look-after-itself]
related: [a-change-happens-twice, a-false-answer]
evidence:
  - claim: lost-http-write
    tier: test
    at: crates/ganzir-github-sim/tests/operations/main.rs::lost_writes_land_at_most_once_and_absence_remains_unknown
    asserts: "A lost HTTP mutation is sent once, and absence without proof leaves Unknown."
  - claim: definite-http-refusal
    tier: test
    at: crates/ganzir-github-sim/tests/operations/main.rs::an_unreadable_success_is_observed_and_an_unreadable_refusal_is_definitive
    asserts: "An unreadable success is observed and a definite refusal remains NotDone."
  - claim: partial-refusal
    tier: test
    at: crates/ganzir-github-sim/tests/operations/settings.rs::review_requests_name_the_reviewers_github_ignored
    asserts: "An incomplete reviewer change names the reviewers GitHub ignored."
  - claim: custom-observation
    tier: test
    at: crates/ganzir-github-sim/tests/operations/main.rs::a_custom_operation_can_use_a_404_before_and_after_dispatch
    asserts: "A custom operation interprets its own observations."
  - claim: real-write-observation
    tier: none
    asserts: "GitHub’s responses and read-back behavior after a lost write are unverified."
  - claim: lost-push
    tier: test
    at: crates/ganzir-github-push-sim/tests/pushes/sweep.rs::no_answer_is_false_even_if_curl_resends_the_push
    asserts: "The simulated server can receive two copies only when curl resends. The sweep checks answers against what the server observed."
  - claim: unannounced-close
    tier: test
    at: crates/ganzir-github-push-tokio/tests/pushes/answers.rs::a_server_that_closes_without_saying_so_gets_no_false_answer
    asserts: "The local server closes without announcing it. Curl sends a small push twice, and the test checks that the ref moves only once."
  - claim: remote-ref-race
    tier: test
    at: crates/ganzir-github-push-tokio/tests/pushes/answers.rs::a_branch_that_moves_during_the_push_is_refused
    asserts: "The server preserves a concurrent branch update."
  - claim: real-close
    tier: none
    asserts: "GitHub’s response to a Connection: close request and its behavior after a lost push answer are unverified."
  - claim: unreadable-resent-push
    tier: test
    at: crates/ganzir-github-push-tokio/tests/pushes/answers.rs::a_silent_close_after_acting_with_failed_branch_reads_is_unknown
    asserts: "Curl repeats a push that landed. Every branch read fails and the answer is Unknown after all configured reads."
  - claim: later-read-confirms-the-push
    tier: test
    at: crates/ganzir-github-push-sim/tests/pushes/answers.rs::a_resent_push_can_be_confirmed_after_a_failed_read
    asserts: "A later branch read can confirm a resent push after the first read fails."
  - claim: unreadable-before-dispatch
    tier: test
    at: crates/ganzir-github-push-sim/tests/pushes/answers.rs::a_branch_that_moved_before_the_push_is_refused_even_if_the_read_fails
    asserts: "An unreadable ref gives BranchMoved with no ref when the guard prevented the push."
  - claim: another-writer-moves-the-branch
    tier: test
    at: crates/ganzir-github-push-sim/tests/pushes/answers.rs::a_resent_push_can_be_followed_by_another_move
    asserts: "The first copy lands and a later writer moves the branch to a commit without it before read-back. The plugin reports BranchMoved with the observed ref."
  - claim: a-landed-push-built-on-is-done
    tier: test
    at: crates/ganzir-github-push-tokio/tests/pushes/answers.rs::a_landed_push_that_someone_built_on_is_done
    asserts: "Curl repeats a push or loses its reply, the first copy lands, and someone builds on it before the read. The answer is Done."
  - claim: a-history-without-the-commit-is-not-done
    tier: test
    at: crates/ganzir-github-push-tokio/tests/pushes/answers.rs::a_branch_whose_history_lacks_the_commit_is_moved_or_unknown
    asserts: "A force-push removes the landed commit before the read. A refusal gives BranchMoved and a lost reply gives Unknown."
  - claim: already-done
    tier: test
    at: crates/ganzir-github-push-tokio/tests/pushes/answers.rs::a_branch_that_is_already_there_is_done_without_a_push
    asserts: "A branch already at the target answers Done without a push."
  - claim: http-cancel
    tier: test
    at: crates/ganzir-github-sim/tests/operations/main.rs::cancel_and_stop_before_dispatch_during_read_and_during_write
    asserts: "Cancel and Stopping are exercised on both sides of dispatch."
  - claim: push-cancel
    tier: test
    at: crates/ganzir-github-push-sim/tests/pushes/answers.rs::a_push_is_stopped_until_git_starts_and_finishes_after_that
    asserts: "Cancel and Stopping can prevent a push up until git starts."
  - claim: http-deadline
    tier: test
    at: crates/ganzir-github-sim/tests/operations/main.rs::stopping_releases_the_write_at_the_request_deadline
    asserts: "Stopping releases an unresolved HTTP write at the Request deadline."
  - claim: http-call-limits
    tier: test
    at: crates/ganzir-github-tokio/tests/http/main.rs::a_deadline_or_connection_loss_is_reported_by_the_actual_transport
    asserts: "A stalled GitHub call reaches its configured call timeout while the adapter uses its defaults."
  - claim: http-request-limit-wins
    tier: test
    at: crates/ganzir-http-client-sim/tests/http.rs::a_requests_own_limits_win_over_the_settings
    asserts: "A Request’s explicit limit wins over Settings whether higher or lower."
  - claim: push-deadline
    tier: test
    at: crates/ganzir-github-push-tokio/tests/pushes/answers.rs::at_the_time_limit_a_push_is_judged_by_where_the_branch_is
    asserts: "A push at the limit reads back the remote branch."
  - claim: http-hold
    tier: test
    at: crates/ganzir-github-sim/tests/operations/main.rs::stopping_resends_an_interrupted_observation_without_resending_the_write
    asserts: "Stopping keeps an interrupted observation running without repeating the write."
  - claim: push-hold
    tier: test
    at: crates/ganzir-github-push-tokio/tests/pushes/answers.rs::a_push_is_stopped_before_git_starts_and_finishes_after_that
    asserts: "The live adapter finishes an already started git push during Stopping."
---

# A write is sent once and uncertainty has an answer

## Scope

One write Request, including preparatory reads, the mutation, and observations after dispatch.

## Decision

An HTTP write Request sends at most one mutation and answers `Done`, `NotDone` or `Unknown`. When a write applies only part of what was requested, its refusal can report the parts that did and did not apply. If the write’s answer is missing or ambiguous, the plugin can read back what changed using the operation’s own rules for evidence. If the read cannot establish what happened, the plugin answers `Unknown`.

The bundle push plugin starts at most one `git push` per Request. If a server closes a reused connection without announcing it, curl can send a small push again. The server refuses a repeat while the branch stays at its new value because the push names the expected old ref and the server checks it when it updates the branch. If the remote branch already equals the requested commit, the plugin can answer `Done` without pushing.

When the server reports a changed ref after a push may have been sent, the plugin reads the branch, retries failed reads within its limits, and answers `Unknown` if every read fails. `BranchMoved { now: None }` means no push was sent and the branch could not be read. When it finds the branch at another commit, it fetches the branch and asks whether the requested commit is in its history. Done means the commit was in the branch's history when the plugin read it. Otherwise a refusal answers `BranchMoved` with where the branch is, or `Rejected` if that is where the Request expected it, and a lost reply answers `Unknown`, as they do when the history can't be read.

Before dispatch a cancellation can stop an HTTP write or bundle push. Once dispatched the plugins finish or read back the write within their configured limits. Each GitHub HTTP call uses the smaller of its configured call timeout and the operation’s remaining time, overriding the HTTP adapter’s default timeout in either direction. GitHub calls leave the response body limit to the HTTP adapter’s settings. During Stopping the plugins keep a Hold for that work, so the driver must give them time to finish.

## Not promised

- Read-back can show that a change happened. It may be unable to tell who made it if someone else made the same change. Consult the operation's rustdoc for where that matters.
- Uniform safety of sending a new Request after `Unknown`. Repeating a comment can post it twice. A bundle push can land again if someone restores the expected old ref between attempts.
- Delivery of a Response after the application is killed. Read the service state when recovering.

## Stability

The three answers keep their meanings. The plugin may use better evidence to settle more writes.

## Cost

A response can take longer after dispatch while the plugin gathers evidence. A push can spend additional time reading the remote ref after the push limit.

## Rejected

- Have the HTTP operation plugin resend on a dropped connection. GitHub could apply both mutations.
- Treat absence on the first read as a refusal. The first write can still land.

## Test

After the server acts and drops its response, can the application act on a definite answer only when the operation can establish it, with no second mutation from the plugin?

## Cases

- Pass — A lost comment Response leads to observation. If several new comments fit, the application receives `Unknown`.
- Fail — An empty read-back causes another comment to be sent.

## Evidence

- **Lost HTTP write** (test). A lost HTTP mutation is sent once, and absence without proof leaves Unknown. [Source](../../../../ganzir-github-sim/tests/operations/main.rs)
- **Definite HTTP refusal** (test). An unreadable success is observed and a definite refusal remains NotDone. [Source](../../../../ganzir-github-sim/tests/operations/main.rs)
- **Partial refusal** (test). An incomplete reviewer change names the reviewers GitHub ignored. [Source](../../../../ganzir-github-sim/tests/operations/settings.rs)
- **Custom observation** (test). A custom operation interprets its own observations. [Source](../../../../ganzir-github-sim/tests/operations/main.rs)
- **Real write observation** (none). GitHub’s responses and read-back behavior after a lost write are unverified. [Source](../what-hasnt-been-shown.md#pull-request-writes)
- **Lost push** (test). The simulated server can receive two copies only when curl resends. The sweep checks answers against what the server observed. [Source](../../../../ganzir-github-push-sim/tests/pushes/sweep.rs)
- **Unannounced close** (test). The local server closes without announcing it. Curl sends a small push twice, and the test checks that the ref moves only once. [Source](../../../../ganzir-github-push-tokio/tests/pushes/answers.rs)
- **Remote ref race** (test). The server preserves a concurrent branch update. [Source](../../../../ganzir-github-push-tokio/tests/pushes/answers.rs)
- **Real close** (none). GitHub’s response to a Connection: close request and its behavior after a lost push answer are unverified. [Source](../what-hasnt-been-shown.md#bundle-transport)
- **Unreadable resent push** (test). Curl repeats a push that landed. Every branch read fails and the answer is Unknown after all configured reads. [Source](../../../../ganzir-github-push-tokio/tests/pushes/answers.rs)
- **Later read confirms the push** (test). A later branch read can confirm a resent push after the first read fails. [Source](../../../../ganzir-github-push-sim/tests/pushes/answers.rs)
- **Unreadable before dispatch** (test). An unreadable ref gives BranchMoved with no ref when the guard prevented the push. [Source](../../../../ganzir-github-push-sim/tests/pushes/answers.rs)
- **Another writer moves the branch** (test). The first copy lands and a later writer moves the branch to a commit without it before read-back. The plugin reports BranchMoved with the observed ref. [Source](../../../../ganzir-github-push-sim/tests/pushes/answers.rs)
- **A landed push built on is Done** (test). Curl repeats a push or loses its reply, the first copy lands, and someone builds on it before the read. The answer is Done. [Source](../../../../ganzir-github-push-tokio/tests/pushes/answers.rs)
- **A history without the commit is not Done** (test). A force-push removes the landed commit before the read. A refusal gives BranchMoved and a lost reply gives Unknown. [Source](../../../../ganzir-github-push-tokio/tests/pushes/answers.rs)
- **Already done** (test). A branch already at the target answers Done without a push. [Source](../../../../ganzir-github-push-tokio/tests/pushes/answers.rs)
- **HTTP cancellation** (test). Cancel and Stopping are exercised on both sides of dispatch. [Source](../../../../ganzir-github-sim/tests/operations/main.rs)
- **Push cancel** (test). Cancel and Stopping can prevent a push up until git starts. [Source](../../../../ganzir-github-push-sim/tests/pushes/answers.rs)
- **HTTP deadline** (test). Stopping releases an unresolved HTTP write at the Request deadline. [Source](../../../../ganzir-github-sim/tests/operations/main.rs)
- **GitHub call timeout** (test). A stalled GitHub call reaches its configured call timeout while the adapter uses its defaults. [Source](../../../../ganzir-github-tokio/tests/http/main.rs)
- **HTTP Request limit wins** (test). A Request’s explicit limit wins over Settings whether higher or lower. [Source](../../../../ganzir-http-client-sim/tests/http.rs)
- **Push deadline** (test). A push at the limit reads back the remote branch. [Source](../../../../ganzir-github-push-tokio/tests/pushes/answers.rs)
- **HTTP Hold** (test). Stopping keeps an interrupted observation running without repeating the write. [Source](../../../../ganzir-github-sim/tests/operations/main.rs)
- **Push hold** (test). The live adapter finishes an already started git push during Stopping. [Source](../../../../ganzir-github-push-tokio/tests/pushes/answers.rs)
