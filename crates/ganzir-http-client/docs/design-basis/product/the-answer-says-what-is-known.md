---
kind: product
parents: [ganzir-http-client/act-on-a-dropped-connection, my-application-can-look-after-itself]
related: [ganzir-http-client/one-request-is-one-exchange, ganzir-http-client/a-sent-change-is-waited-for, ganzir-http-client/every-request-has-limits, ganzir-http-client/one-permit-decides-what-was-sent, a-false-answer, a-change-happens-twice]
evidence:
  - claim: certainty-is-preserved
    tier: test
    at: crates/ganzir-http-client-sim/tests/http.rs::answers_preserve_status_and_delivery_certainty
    asserts: "A refused connection gives NeverSent. A lost one gives MayHaveBeenReceived whether or not the server received the request. A request that is invalid, whose login fails or that runs out of time before it is sent gives NeverSent with its own reason, and reaches no server."
  - claim: a-known-status-is-kept
    tier: test
    at: crates/ganzir-http-client-sim/tests/http.rs::answers_preserve_status_and_delivery_certainty
    asserts: "When the body is cut off, too large or late, the answer still has the status and headers, with the reason."
  - claim: a-late-answer-is-uncertain
    tier: test
    at: crates/ganzir-http-client-sim/tests/http.rs::answers_preserve_status_and_delivery_certainty
    asserts: "A POST that runs out of time is answered MayHaveBeenReceived, and the simulated server acts on it afterwards."
  - claim: real-sockets-keep-certainty
    tier: test
    at: crates/ganzir-http-client-tokio/tests/http.rs::real_requests_preserve_certainty_limits_and_hide_wire_data
    asserts: "Over local sockets, a closed port gives NeverSent, a connection dropped after the request was read gives MayHaveBeenReceived, and a panic after sending gives MayHaveBeenReceived."
  - claim: a-reused-connection-stays-uncertain
    tier: test
    at: crates/ganzir-http-client-tokio/tests/transport.rs::closing_a_reused_connection_after_receipt_keeps_the_answer_uncertain
    asserts: "A reused connection that closes after the server read the request gives MayHaveBeenReceived."
  - claim: time-up-after-sending-is-uncertain
    tier: test
    at: crates/ganzir-http-client-tokio/src/lib.rs::Dispatch
    asserts: "In the doctest, a client takes the permit to send a change and no answer comes. The answer is MayHaveBeenReceived, and not NeverSent."
  - claim: a-login-panic-sent-nothing
    tier: test
    at: crates/ganzir-http-client-tokio/tests/http.rs::a_login_panic_reports_that_nothing_was_sent
    asserts: "A login that panics gives NeverSent."
  - claim: connection-reasons-survive-simulation
    tier: test
    at: crates/ganzir-http-client-sim/tests/http.rs::connection_failures_preserve_the_reason_without_delivery
    asserts: "Every connection reason is returned as NeverSent and the simulated server receives nothing."
  - claim: certificate-reasons-are-typed
    tier: test
    at: crates/ganzir-http-client-tokio/tests/connection_reasons.rs::certificate_failures
    asserts: "An untrusted issuer, a certificate for another address and an expired certificate give distinct reasons before sending."
  - claim: setup-timeout-sent-nothing
    tier: test
    at: crates/ganzir-http-client-tokio/tests/connection_reasons.rs::connect_timeout
    asserts: "A connect timeout during TLS gives NeverSent with ConnectTimedOut."
  - claim: proxy-tunnel-failure-sent-nothing
    tier: test
    at: crates/ganzir-http-client-tokio/tests/connection_reasons.rs::proxy_refuses_tunnel
    asserts: "A proxy that rejects CONNECT or sends a malformed reply receives only the tunnel request. A 407 gives ProxyAuthenticationRequired and other unsuccessful replies give ProxyTunnelFailed."
  - claim: connection-errors-are-taken-on-trust
    tier: none
    asserts: "NeverSent with NoConnection relies on Reqwest reporting a connection error only when none of the application's HTTP request was written. Local tests exercise specific failures and leave other connection and proxy paths unchecked."
  - claim: system-resolver-and-routing-need-isolation
    tier: none
    asserts: "An isolated Linux probe exercised the system resolver and the kernel's no-route error. The portable gate substitutes resolver failures and cannot reproduce a missing route over loopback."
  - claim: real-services-are-unchecked
    tier: none
    asserts: "No test talks to a real service. Every server in the tests is a script or a local socket that answers as the tests expect."
---

# The answer says what is known about whether a request arrived

## Scope

Covers what each answer says about whether the server received the request. What happens to a Request that is canceled is in [a change that was sent is waited for](a-sent-change-is-waited-for.md).

## Decision

Every answer falls into one of three groups, and code can tell them apart by their variants:

- **It arrived.** `Answered`, `Redirect` and `BodyUnreadable` hold the server's status and headers. A body that is cut off, too large or late doesn't take the status away, because the status often says whether a change was made.
- **It didn't.** `NeverSent` means that the plugin can show that none of the application's request left. Sending it again can't do anything twice.
- **It may have.** `MayHaveBeenReceived` covers everything else. When in doubt, this is the answer.

`NeverSent` and `MayHaveBeenReceived` each have a reason that code can match on, so the application can wait for a connection, fix a Request that was malformed, or ask for another login.

`NeverSent::NoConnection` carries a `ConnectionFailure` from typed transport evidence. Applications can distinguish a lookup failure, a refused or unreachable socket, an interrupted or timed-out setup, TLS or certificate failures, and HTTP proxy tunnel or authentication failures. Application clients can supply the same reasons and simulation can exercise each. When the evidence is unavailable, the answer carries `Unknown`. No reason contains error text, addresses or certificate data.

`ConnectTimedOut` covers only connection setup, including TCP and TLS. None of the application's request was sent. A transport timeout after setup while waiting for response headers gives `MayHaveBeenReceived`. When the Request's own time limit elapses, the reason is `Deadline` for the phase it reached.

A status is never turned into a failure. A 404 or a 503 is something the server said.

## Not promised

- What the service did. A Request deadline reached after dispatch began may give `MayHaveBeenReceived`.
- The root cause behind the typed reason. The bundled client cannot separate a missing name from a resolver failure, identify which endpoint a socket error concerns, or separate an HTTP proxy refusal other than 407 from a malformed proxy reply.
- That what hasn't happened won't. A service can still be working on a request after its connection has dropped, so an application that looks the change up and doesn't find it has no proof.
- Who answered. A proxy or a hotel's sign-in page can answer in a service's place, and looks the same.
- More about a failed login than `Refused` or `Unavailable`. The application's own login code knows the rest.

## Stability

A release may not answer `NeverSent` when the request may have left, or drop a status it has. A release adds a reason whenever it can distinguish a cause with certainty. Match the reasons the application handles explicitly and use `_` for the rest. A release may turn an uncertain answer into a certain one where it can prove it.

## Cost

An application has to handle an answer that tells it nothing has been settled. Accepted because the other choice is a guess, and a wrong guess does a thing twice or not at all.

## Rejected

- **One error for every failure.** The application would have to assume the worst each time, or the best.
- **Group causes an application probably handles the same way.** Another application may need to act on the distinction.
- **Infer a cause from transport error text.** It can change or contain credentials and cannot establish what happened.
- **Call any timeout a failure to send.** The request has usually left by then.
- **Leave out the status when the body fails.** An application would then look up a change that the server had already confirmed.

## Test

Can the application be told that a request wasn't sent when it may have been? Or can it fail to learn something that the plugin knew? Yes to either fails.

## Cases

- Pass — A booking is answered `MayHaveBeenReceived`. The application looks it up, finds it, and doesn't send it again.
- Fail — A change reports every error from the HTTP client as `NeverSent`, because most of them happen while connecting.

## Evidence

- **Certainty is preserved** (test). A refused connection gives NeverSent. A lost one gives MayHaveBeenReceived whether or not the server received the request. A request that is invalid, whose login fails or that runs out of time before it is sent gives NeverSent with its own reason, and reaches no server. [Source](../../../../ganzir-http-client-sim/tests/http.rs)
- **A known status is kept** (test). When the body is cut off, too large or late, the answer still has the status and headers, with the reason. [Source](../../../../ganzir-http-client-sim/tests/http.rs)
- **A late answer is uncertain** (test). A POST that runs out of time is answered MayHaveBeenReceived, and the simulated server acts on it afterwards. [Source](../../../../ganzir-http-client-sim/tests/http.rs)
- **Real sockets keep certainty** (test). Over local sockets, a closed port gives NeverSent, a connection dropped after the request was read gives MayHaveBeenReceived, and a panic after sending gives MayHaveBeenReceived. [Source](../../../../ganzir-http-client-tokio/tests/http.rs)
- **A reused connection stays uncertain** (test). A reused connection that closes after the server read the request gives MayHaveBeenReceived. [Source](../../../../ganzir-http-client-tokio/tests/transport.rs)
- **Time up after sending is uncertain** (test). In the doctest, a client takes the permit to send a change and no answer comes. The answer is MayHaveBeenReceived, and not NeverSent. [Source](../../../../ganzir-http-client-tokio/src/lib.rs)
- **A login panic sent nothing** (test). A login that panics gives NeverSent. [Source](../../../../ganzir-http-client-tokio/tests/http.rs)
- **Connection reasons survive simulation** (test). Every scripted reason is returned as `NeverSent` and the simulated server receives nothing. [Source](../../../../ganzir-http-client-sim/tests/http.rs)
- **Typed connection reasons reach the caller** (test). The bundled client reports distinct certificate failures, socket refusal, DNS failure, TLS protocol failure, interrupted setup and connection timeout. A timeout after the server receives the Request stays uncertain. [Source](../../../../ganzir-http-client-tokio/tests/connection_reasons.rs)
- **A failed proxy tunnel sent no application request** (test). The proxy receives only the tunnel request. The bundled client distinguishes an authentication challenge from other unsuccessful responses. [Source](../../../../ganzir-http-client-tokio/tests/connection_reasons.rs)
- **Connection errors are taken on trust** (none). The local tests exercise specific failures. For other paths the plugin relies on Reqwest to report a connection error only when no bytes of the application's HTTP request were written.
- **System resolver and routing need isolation** (none). The Linux probe exercised system DNS and missing routes in an isolated network namespace. The portable gate injects resolver failures and leaves the kernel's no-route path untested.
- **Real services are unchecked** (none). No test talks to a real service. Every server in the tests is a script or a local socket that answers as the tests expect.
