---
kind: mitigation
parents: [harm-that-cannot-be-undone]
related: [ganzir-github/one-write-and-an-honest-answer, ganzir-github/complete-checks-use-the-applications-rule, plugins-hide-what-they-are-told, ganzir-suspend/suspend-waits-for-participants, ganzir-suspend/suspend-by-request, ganzir-suspend/resume-recovers-first, ganzir-github-app/startup-checks-report, ganzir-github-app/fresh-tokens-are-checked, ganzir-github-app/operations-declare-their-access, ganzir-http-client/the-answer-says-what-is-known, ganzir-http-client/a-sent-change-is-waited-for, ganzir-http-client/shows-only-what-is-safe]
evidence:
  - claim: an-unobserved-http-write-is-unknown
    tier: test
    at: crates/ganzir-github-sim/tests/operations/main.rs::lost_writes_land_at_most_once_and_absence_remains_unknown
    asserts: "A lost comment write whose effect cannot be observed remains Unknown."
  - claim: an-unobserved-push-is-unknown
    tier: test
    at: crates/ganzir-github-push-sim/tests/pushes/sweep.rs::no_answer_is_false_even_if_curl_resends_the_push
    asserts: "The simulated scenarios return Done only with evidence and preserve uncertainty about a push that can land."
  - claim: failed-reads-after-a-repeat-leave-unknown
    tier: test
    at: crates/ganzir-github-push-tokio/tests/pushes/answers.rs::a_silent_close_after_acting_with_failed_branch_reads_is_unknown
    asserts: "When the first copy lands and the server refuses the second, all failed branch reads end in Unknown."
  - claim: done-means-in-the-branchs-history
    tier: test
    at: crates/ganzir-github-push-tokio/tests/pushes/answers.rs::a_landed_push_that_someone_built_on_is_done
    asserts: "A push that landed and was built on before the read answers Done, after a refusal of curl's repeat and after a lost reply."
  - claim: a-partial-check-read-cannot-pass
    tier: test
    at: crates/ganzir-github-sim/tests/checks/waits.rs::an_incomplete_read_is_never_good_enough_under_any_rule
    asserts: "A Rule that approves an incomplete read still cannot produce GoodEnough."
  - claim: github-plugin-service-behavior
    tier: none
    asserts: "GitHub response and observation behavior still need checks against the real service."
  - claim: suspended-means-settled
    tier: test
    at: crates/ganzir-suspend-sim/tests/sim.rs::confirmation_follows_both_holds_before_the_timer_requested_resume
    asserts: "SuspendDone follows confirmation and closure of both sessions under every tested seed."
  - claim: a-stuck-suspend-is-never-answered
    tier: none
  - claim: resumed-means-recovered
    tier: test
    at: crates/ganzir-suspend-sim/tests/sim.rs::a_resume_joins_pending_recovery_and_keeps_its_reason_before_answering
    asserts: "A Resume Request that joins recovery is answered after Recovered under every tested seed."
  - claim: a-refusal-is-not-a-delay
    tier: test
    at: crates/ganzir-github-app/src/provider.rs::a_throttled_403_is_told_apart_from_a_refusal
    asserts: "A 403 is reported as worth asking again only when its x-ratelimit-remaining header is 0 or it has a retry-after header, for both kinds of token."
  - claim: hiding-changes-no-data
    tier: test
    at: crates/ganzir-github-app/src/hiding.rs::a_hidden_value_prints_what_the_rule_left_and_is_still_the_true_one
    asserts: "A value whose rule gives every text one name prints that name, and still reads, compares and orders as the true value."
  - claim: uncovered-repositories-keep-their-names
    tier: test
    at: crates/ganzir-github-app/src/startup.rs::uncovered_repos_are_the_true_ones_though_they_print_alike
    asserts: "With a rule that gives every repository one name, the startup check reports each uncovered repository once, as the one it asked about."
  - claim: findings-are-what-the-service-said
    tier: test
    at: crates/ganzir-github-app/src/startup.rs::findings_hold_what_github_said_though_they_print_what_the_rule_left
    asserts: "With a rule that replaces every text, the startup checks' findings and errors still hold what GitHub reported and what was asked."
  - claim: an-unreadable-answer-gives-no-token
    tier: test
    at: crates/ganzir-github-app/src/provider.rs::an_answer_with_no_readable_expiry_gives_no_token
    asserts: "When GitHub's answer holds a token and the right grant but no readable expiry, the application gets an error and no token, for both kinds of token."
  - claim: a-lost-request-is-uncertain
    tier: test
    at: crates/ganzir-http-client-tokio/tests/transport.rs::closing_a_reused_connection_after_receipt_keeps_the_answer_uncertain
    asserts: "When the connection closes after the server read a request, ganzir-http-client says that it may have been received."
  - claim: time-up-is-uncertain
    tier: test
    at: crates/ganzir-http-client-tokio/src/lib.rs::Dispatch
    asserts: "In the doctest, a change that was sent, then canceled, and never answered is reported as possibly received, and not as stopped or never sent."
  - claim: a-panic-is-judged-by-what-was-sent
    tier: test
    at: crates/ganzir-http-client-tokio/tests/http.rs::real_requests_preserve_certainty_limits_and_hide_wire_data
    asserts: "When ganzir-http-client fails after a request was sent, it says that the request may have been received."
  - claim: a-sent-change-is-not-stopped
    tier: test
    at: crates/ganzir-http-client-sim/tests/http.rs::cancellation_and_stopping_track_dispatch
    asserts: "A change that is canceled, or under way when the application stops, is answered as stopped only if it was not sent, under every seed."
  - claim: what-a-service-sent-is-unchanged
    tier: test
    at: crates/ganzir-http-client-sim/tests/http.rs::application_rules_cover_metadata_and_leave_wire_values_intact
    asserts: "With a rule that hides part of an address, the application still gets the redirect's address as the server sent it."
  - claim: real-github-is-unchecked
    tier: none
    asserts: "Every test uses a stand-in for GitHub. No check has shown that the real service's statuses and throttling headers mean what the plugin reports them to mean."
  - claim: a-late-request-is-refused
    tier: test
    at: crates/ganzir-http-client-tokio/src/lib.rs::Dispatch::begin
    asserts: "In the doctest, a client that asks for its permit after the Request was canceled, or after its time was up, is refused."
  - claim: a-refused-proxy-tunnel-sent-no-request
    tier: test
    at: crates/ganzir-http-client-tokio/tests/connection_reasons.rs::proxy_refuses_tunnel
    asserts: "A proxy that rejects CONNECT receives only the tunnel request. The application receives NeverSent with a reason for an unsuccessful tunnel or required proxy authentication."
  - claim: a-timeout-after-receipt-is-uncertain
    tier: test
    at: crates/ganzir-http-client-tokio/tests/connection_reasons.rs::timeout_waiting_for_an_answer_stays_uncertain
    asserts: "When the server reads the POST and never answers, the bundled client reports MayHaveBeenReceived."
  - claim: connection-errors-are-taken-on-trust
    tier: none
    asserts: "The bundled client relies on Reqwest to identify pre-send connection failures. The gate checks specific socket, TLS, DNS and proxy failures. System DNS and no-route errors required an isolated Linux probe, and other proxy failures remain unchecked."
  - claim: real-services-are-unchecked
    tier: none
    asserts: "Every test of ganzir-http-client uses a script or a local socket. No check has shown that its answers are true of a real service."
---

# A plugin gives a false answer

## Scope

Covers what a plugin tells the application through a Message, a returned value or a typed error. What a participant says about itself is outside it, and so is the wording of text meant for people.

## Risk

The application acts on what it's told. Told that everything is quiet, it lets the machine sleep during a write. Told that something wasn't done when it was, it does it again. Nothing further on can correct it, because nothing else knows better.

## Coverage

**Partial.** Local tests cover connection setup, including failed HTTP proxy tunnels, and post-send failures. A stuck suspend is not yet shown. Delivery certainty still depends on Reqwest accurately identifying connection errors. The checks against the real GitHub and against a real web service are missing, and are due before the first release.

- `ganzir-suspend` answers a suspend only after delivery is confirmed and all holds close. Its status reports the open holds’ groups.
- `ganzir-suspend` answers a resume only after it has told participants to recover.
- `ganzir-github-app` reports a refusal and a failure that may pass as different errors. An answer it can't read gives an error, and never a token.
- `ganzir-http-client` says that a request wasn't sent only when it can show that. Otherwise it says that the request may have been received. Connection failures carry a reason based on typed evidence or `Unknown`. A change that was sent is never reported as stopped.
- `ganzir-http-client` hands over what a service sent as it came.
- Hiding changes what is shown, and never what is true. An error or a finding of `ganzir-github-app` holds the true value, such as the repository that was asked about, and only printing it runs the application's hiding rule.

- HTTP writes distinguish known completion, known refusal and uncertainty. If a push may have been sent and the server reports a changed ref, the plugin retries failed branch reads and answers Unknown if they all fail. Done means the commit was in the branch's history when the plugin read it.
- A check wait independently guards against a Rule accepting an incomplete read.

## Test

When a plugin can't know something, or is still waiting to know, can it answer as if it did? Or can hiding change what the application acts on? Yes to either fails.

## Cases

- Pass — A suspend has waited for an hour. Status still reports the open hold’s groups, and the Request remains open.
- Fail — A change answers `Suspend` after ten seconds so that callers never wait long.

## Evidence

- **Suspended means settled** (test). `SuspendDone` follows the confirmation and closure of the holds. [Source](../../../../crates/ganzir-suspend-sim/tests/sim.rs)
- **A stuck suspend is never answered.** Not yet shown: no test in this repository covers a stuck suspend.
- **Resumed means recovered** (test). `Resume` is answered only after `Recovered`. [Source](../../../../crates/ganzir-suspend-sim/tests/sim.rs)
- **A refusal is not a delay** (test). A 403 is worth asking again only when GitHub is throttling the App. [Source](../../../../crates/ganzir-github-app/src/provider.rs)
- **Hiding changes no data** (test). A value prints what the rule left, and code that reads it gets the true one. [Source](../../../../crates/ganzir-github-app/src/hiding.rs)
- **Uncovered repositories keep their names** (test). A rule that gives every repository one name leaves the startup check's list right. [Source](../../../../crates/ganzir-github-app/src/startup.rs)
- **Findings are what the service said** (test). A rule that replaces every text leaves the findings of the startup checks true. [Source](../../../../crates/ganzir-github-app/src/startup.rs)
- **An unreadable answer gives no token** (test). An answer without a readable expiry gives an error and no token. [Source](../../../../crates/ganzir-github-app/src/provider.rs)
- **An unobserved http write is unknown** (test). A lost comment write whose effect cannot be observed remains Unknown. [Source](../../../../crates/ganzir-github-sim/tests/operations/main.rs)
- **An unobserved push is unknown in simulation** (test). The simulated scenarios return Done only with evidence and preserve uncertainty about a push that can land. [Source](../../../../crates/ganzir-github-push-sim/tests/pushes/sweep.rs)
- **Failed reads after a repeat leave Unknown** (test). Curl repeats a push that landed, and the plugin reports Unknown after all branch reads fail. [Source](../../../../crates/ganzir-github-push-tokio/tests/pushes/answers.rs)
- **Done means in the branch's history** (test). A push that landed and was built on before the read answers Done, after a refusal of curl's repeat and after a lost reply. [Source](../../../../crates/ganzir-github-push-tokio/tests/pushes/answers.rs)
- **A partial check read cannot pass** (test). A Rule that approves an incomplete read still cannot produce GoodEnough. [Source](../../../../crates/ganzir-github-sim/tests/checks/waits.rs)
- **GitHub plugin service behavior** (none). GitHub response and observation behavior still need checks against the real service. [Scratch checks](../../../../crates/ganzir-github/docs/design-basis/what-hasnt-been-shown.md#pull-request-writes)
- **A lost request is uncertain** (test). When the connection closes after the server read a request, ganzir-http-client says that it may have been received. [Source](../../../../crates/ganzir-http-client-tokio/tests/transport.rs)
- **Time up is uncertain** (test). In the doctest, a change that was sent, then canceled, and never answered is reported as possibly received, and not as stopped or never sent. [Source](../../../../crates/ganzir-http-client-tokio/src/lib.rs)
- **A panic is judged by what was sent** (test). When ganzir-http-client fails after a request was sent, it says that the request may have been received. [Source](../../../../crates/ganzir-http-client-tokio/tests/http.rs)
- **A sent change is not stopped** (test). A change that is canceled, or under way when the application stops, is answered as stopped only if it was not sent, under every seed. [Source](../../../../crates/ganzir-http-client-sim/tests/http.rs)
- **What a service sent is unchanged** (test). With a rule that hides part of an address, the application still gets the redirect's address as the server sent it. [Source](../../../../crates/ganzir-http-client-sim/tests/http.rs)
- **Real GitHub is unchecked** (none). Every test of `ganzir-github-app` uses a stand-in for GitHub.
- **A late request is refused** (test). In the doctest, a client that asks for its permit after the Request was canceled, or after its time was up, is refused. [Source](../../../../crates/ganzir-http-client-tokio/src/lib.rs)
- **A refused proxy tunnel sent no request** (test). The proxy receives only CONNECT. The application learns that its request was unsent and whether the proxy asked for authentication. [Source](../../../../crates/ganzir-http-client-tokio/tests/connection_reasons.rs)
- **A timeout after receipt is uncertain** (test). The server reads the POST and a read timeout gives `MayHaveBeenReceived`. [Source](../../../../crates/ganzir-http-client-tokio/tests/connection_reasons.rs)
- **Connection errors are taken on trust** (none). Other connection and proxy failure paths rely on Reqwest to distinguish setup failures from failures after sending. System DNS and routing were checked by an isolated Linux probe outside the portable gate.
- **Real services are unchecked** (none). Every test of ganzir-http-client uses a script or a local socket. No check has shown that its answers are true of a real service.
