---
kind: mitigation
parents: [harm-that-cannot-be-undone]
related: [ganzir-github/one-write-and-an-honest-answer, ganzir-suspend/resume-recovers-first, ganzir-suspend/suspend-waits-for-participants, ganzir-http-client/one-request-is-one-exchange, ganzir-http-client/the-answer-says-what-is-known]
evidence:
  - claim: a-lost-http-write-is-sent-once
    tier: test
    at: crates/ganzir-github-sim/tests/operations/main.rs::lost_writes_land_at_most_once_and_absence_remains_unknown
    asserts: "A lost comment write sends one mutation whether it lands or not."
  - claim: a-lost-push-is-sent-once
    tier: test
    at: crates/ganzir-github-push-sim/tests/pushes/answers.rs::a_lost_reply_is_judged_by_where_the_branch_is_and_never_sent_again
    asserts: "A lost push is observed without another push."
  - claim: repeated-transport-keeps-the-ref-safe
    tier: test
    at: crates/ganzir-github-push-tokio/tests/pushes/answers.rs::a_server_that_closes_without_saying_so_gets_no_false_answer
    asserts: "Curl sends a small push twice after an unannounced close, and the remote ref changes once."
  - claim: a-refused-repeat-does-not-start-another-push
    tier: test
    at: crates/ganzir-github-push-tokio/tests/pushes/answers.rs::a_silent_close_after_acting_with_failed_branch_reads_is_unknown
    asserts: "After a server refusal of a transport repeat, the adapter retries the read and sends no further push."
  - claim: a-push-built-on-is-not-pushed-again
    tier: test
    at: crates/ganzir-github-push-tokio/tests/pushes/answers.rs::a_landed_push_that_someone_built_on_is_done
    asserts: "A landed push that someone built on before the read answers Done, so the application has no reason to push it again."
  - claim: github-plugin-service-behavior
    tier: none
    asserts: "GitHub receive-pack behavior and the response to a lost exchange still need a scratch check."
  - claim: recovery-comes-before-work
    tier: test
    at: crates/ganzir-suspend-sim/tests/sim.rs::a_resume_joins_pending_recovery_and_keeps_its_reason_before_answering
    asserts: "A resume sends Recovered only after the application's step has reported."
  - claim: another-recovery-starts-nothing
    tier: test
    at: crates/ganzir-suspend-sim/tests/sim.rs::a_recovery_under_way_does_not_end_a_suspend_or_restart_its_participant
    asserts: "When a suspend starts during a recovery, the participant starts work only after the resume's own Recovered, under every seed."
  - claim: a-lost-request-is-sent-once
    tier: test
    at: crates/ganzir-http-client-tokio/tests/http.rs::real_requests_preserve_certainty_limits_and_hide_wire_data
    asserts: "When the server drops the connection after reading a POST, it has seen that POST once."
  - claim: a-reused-connection-sends-once
    tier: test
    at: crates/ganzir-http-client-tokio/tests/transport.rs::closing_a_reused_connection_after_receipt_keeps_the_answer_uncertain
    asserts: "When a reused connection closes after the server read a POST, the bundled client of ganzir-http-client reports it as uncertain and sends nothing more."
  - claim: a-redirect-sends-nothing
    tier: test
    at: crates/ganzir-http-client-tokio/tests/http.rs::real_requests_preserve_certainty_limits_and_hide_wire_data
    asserts: "A 307, which asks for the same request at another address, is answered as a redirect, and the bundled client sends nothing more."
  - claim: turning-off-retries-is-unchecked
    tier: none
    asserts: "Reqwest sends a request again by default when a server refuses it over HTTP/2. The bundled client of ganzir-http-client turns that off, and no test fails when it is left on."
  - claim: real-services-are-unchecked
    tier: none
    asserts: "The tests of ganzir-http-client use scripts or local sockets, including a stand-in for an HTTP proxy. No check has shown that a request reaches a real service once."
---

# A change happens twice

## Scope

Covers a plugin that repeats a change, or tells the application to start before it can know what is already done. Whether a participant recovers its own work correctly is outside it, and so is an HTTP client that the application brings.

## Risk

A file is sent again, or an order is placed twice. It happens when work starts again before anyone has found out how far it got, or when a request that may already have worked is repeated.

## Coverage

**Partial.** The local safeguards are exercised, except that no test shows that the bundled Reqwest client turns off its own retries. The GitHub transport check and the check of `ganzir-http-client` against a real service are due before the first release.

- `ganzir-suspend` tells participants to recover before they start anything, and `SuspendState` keeps them waiting until then. A recovery that isn't the resume's own starts nothing.
- `ganzir-github-app` makes no change on GitHub and never sees the application's calls, so it has none to repeat. The one thing it creates is a token.
- `ganzir-http-client` sends a Request at most once. It repeats nothing after a lost connection and follows no redirect. When a change may have been received, it says so, and the application decides.

- Each GitHub HTTP Request can dispatch one mutation. A missing answer leads to observation without another mutation.
- Each bundle Request starts one `git push` at most. Curl can send a small push twice if a reused connection closes without an announcement. The push names the old commit or requires the branch to be absent. If the first copy lands, the server refuses the second while the old ref no longer matches. An actor who restores the expected old ref between the two attempts can make the comparison pass again. If the server reports a changed ref after the push may have been sent, the plugin retries failed branch reads and answers Unknown if they all fail. Done means the commit was in the branch's history when the plugin read it, so a landed push that someone built on isn't reported as not done when the plugin can read the branch's history.

## Test

Can a plugin repeat a change, or start work that was under way, before the part that owns the work has had the chance to check? Yes fails.

## Cases

- Pass — On `Recovered`, an uploader asks the server what arrived, and then sends the rest.
- Fail — A plugin sends a request again after a lost connection, though the first one may have worked.

## Evidence

- **Recovery comes before work** (test). `Recovered` comes only after the application's step has reported. [Source](../../../../crates/ganzir-suspend-sim/tests/sim.rs)
- **Another recovery starts nothing** (test). A participant starts work only after the resume's own `Recovered`. [Source](../../../../crates/ganzir-suspend-sim/tests/sim.rs)
- **A lost HTTP write is sent once** (test). A lost comment write sends one mutation whether it lands or not. [Source](../../../../crates/ganzir-github-sim/tests/operations/main.rs)
- **A lost push is sent once** (test). A lost push is observed without another push. [Source](../../../../crates/ganzir-github-push-sim/tests/pushes/answers.rs)
- **Repeated transport keeps the ref safe** (test). Curl sends a small push twice after an unannounced close, and the ref changes once. [Source](../../../../crates/ganzir-github-push-tokio/tests/pushes/answers.rs)
- **A refused repeat does not start another push** (test). A real git invocation sends two copies. After the refusal the adapter retries only the branch read, and reports Unknown when every read fails. [Source](../../../../crates/ganzir-github-push-tokio/tests/pushes/answers.rs)
- **A push built on is not pushed again** (test). A landed push that someone built on before the read answers Done, so the application has no reason to push it again. [Source](../../../../crates/ganzir-github-push-tokio/tests/pushes/answers.rs)
- **GitHub plugin service behavior** (none). GitHub receive-pack behavior and the response to a lost exchange still need a scratch check. [Scratch checks](../../../../crates/ganzir-github/docs/design-basis/what-hasnt-been-shown.md#bundle-transport)
- **A lost request is sent once** (test). When the server drops the connection after reading a POST, it has seen that POST once. [Source](../../../../crates/ganzir-http-client-tokio/tests/http.rs)
- **A reused connection sends once** (test). When a reused connection closes after the server read a POST, the bundled client of ganzir-http-client reports it as uncertain and sends nothing more. [Source](../../../../crates/ganzir-http-client-tokio/tests/transport.rs)
- **A redirect sends nothing** (test). A 307, which asks for the same request at another address, is answered as a redirect, and the bundled client sends nothing more. [Source](../../../../crates/ganzir-http-client-tokio/tests/http.rs)
- **Turning off retries is unchecked** (none). Reqwest sends a request again by default when a server refuses it over HTTP/2. The bundled client of ganzir-http-client turns that off, and no test fails when it is left on.
- **Real services are unchecked** (none). The tests of ganzir-http-client use scripts or local sockets, including a stand-in for an HTTP proxy. No check has shown that a request reaches a real service once.
