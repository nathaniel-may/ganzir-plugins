---
kind: architecture
parents: [where-the-answer-is-known]
related: [ganzir-http-client/the-answer-says-what-is-known, ganzir-http-client/a-sent-change-is-waited-for]
evidence:
  - claim: a-permit-is-given-once
    tier: test
    at: crates/ganzir-http-client-tokio/src/lib.rs::Dispatch
    asserts: "In the doctest, once the client has taken the permit for a change, canceling it has no effect and the end of its time gives an uncertain answer."
  - claim: no-permit-means-not-sent
    tier: test
    at: crates/ganzir-http-client-tokio/tests/http.rs::a_write_waiting_for_client_capacity_can_be_stopped
    asserts: "A POST whose client has not taken the permit is canceled, and is answered as stopped."
  - claim: a-panic-is-judged-by-the-permit
    tier: test
    at: crates/ganzir-http-client-tokio/tests/http.rs::a_login_panic_reports_that_nothing_was_sent
    asserts: "A panic before the permit was taken gives NeverSent."
  - claim: a-late-permit-is-refused
    tier: test
    at: crates/ganzir-http-client-tokio/src/lib.rs::Dispatch::begin
    asserts: "In the doctest, a client that asks for its permit after the Request was canceled, or after its time was up, is refused."
---

# One permit decides what was sent

## Scope

Covers how the Tokio adapter knows whether a request may have left, when a cancellation, the time limit, a panic and the client all happen at once.

## Decision

The client knows the moment before it sends, and nothing else does. So the adapter gives it a permit, `Dispatch`, and the client takes it at that moment with `begin`.

The permit can be taken once. A cancellation and the time limit use up the same permit, under the same lock, so exactly one of them comes first. If the client was first, the request may have left. If not, the client is refused, and nothing was sent. Every later question about what happened is answered from the permit: whether a change can still be canceled, and what a timeout or a panic means.

The bundled client takes the permit before it connects, because Reqwest connects and sends in one step. A Request whose time runs out while connecting is therefore answered as uncertain.

## Rejected

- **Work it out from the client's error.** There is no error when the Request is canceled, its time runs out or the client panics.
- **Count a request as sent when it is handed to the client.** A change that is waiting for its turn could then never be canceled.
- **Have the client report after it has sent.** A cancellation between the two would be answered as if nothing had left.

## Test

Is there a moment when the request may have left and the permit doesn't say so? Yes fails.

## Cases

- Pass — A client limits itself to four connections. It waits for a free one first, and then takes the permit.
- Fail — A client takes the permit after its first write, to make more Requests cancelable.

## Evidence

- **A permit is given once** (test). In the doctest, once the client has taken the permit for a change, canceling it has no effect and the end of its time gives an uncertain answer. [Source](../../../../ganzir-http-client-tokio/src/lib.rs)
- **No permit means not sent** (test). A POST whose client has not taken the permit is canceled, and is answered as stopped. [Source](../../../../ganzir-http-client-tokio/tests/http.rs)
- **A panic is judged by the permit** (test). A panic before the permit was taken gives NeverSent. [Source](../../../../ganzir-http-client-tokio/tests/http.rs)
- **A late permit is refused** (test). In the doctest, a client that asks for its permit after the Request was canceled, or after its time was up, is refused. [Source](../../../../ganzir-http-client-tokio/src/lib.rs)
