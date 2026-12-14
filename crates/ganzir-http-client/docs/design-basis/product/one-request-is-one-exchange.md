---
kind: product
parents: [ganzir-http-client/act-on-a-dropped-connection, ganzir-http-client/anything-http-can-say, my-application-can-look-after-itself]
related: [ganzir-http-client/a-redirect-is-followed-by-a-new-request, ganzir-http-client/the-answer-says-what-is-known, ganzir-http-client/the-client-is-the-applications, a-change-happens-twice]
evidence:
  - claim: a-redirect-is-an-answer
    tier: test
    at: crates/ganzir-http-client-sim/tests/http.rs::redirect_methods_and_bodies_follow_http_rules
    asserts: "For statuses 301, 302, 303, 307 and 308, the Request is answered with Redirect after one attempt, and nothing more is sent until the application makes another Request."
  - claim: the-bundled-client-follows-none
    tier: test
    at: crates/ganzir-http-client-tokio/tests/http.rs::real_requests_preserve_certainty_limits_and_hide_wire_data
    asserts: "Over a local socket, a 307 to the same host is answered as a Redirect, and the server receives no second request for it."
  - claim: a-lost-connection-is-not-retried
    tier: test
    at: crates/ganzir-http-client-tokio/tests/transport.rs::closing_a_reused_connection_after_receipt_keeps_the_answer_uncertain
    asserts: "When the server closes a reused connection after reading a POST, the bundled client reports that it may have been received, though the server waits to answer another attempt."
  - claim: the-adapter-sends-once
    tier: test
    at: crates/ganzir-http-client-tokio/tests/http.rs::real_requests_preserve_certainty_limits_and_hide_wire_data
    asserts: "The server sees one POST for the Request whose connection it drops."
  - claim: a-stale-connection-is-replaced
    tier: test
    at: crates/ganzir-http-client-tokio/tests/transport.rs::closed_idle_connection_is_replaced_without_replaying
    asserts: "After the server closes an idle connection, the next POST arrives once, on a new one."
  - claim: http-2-is-unchecked
    tier: none
    asserts: "Every test of the bundled client speaks HTTP/1.1. Over HTTP/2 a server can refuse a request and leave it safe to repeat, which Reqwest does by default and the plugin turns off. No test fails when it is left on."
  - claim: real-services-are-unchecked
    tier: none
    asserts: "No test talks to a real service. Every server in the tests is a script or a local socket that answers as the tests expect."
---

# One Request is one exchange

## Scope

Covers how often a Request is sent, and what the plugin does when an answer asks for another. Building the Request that follows a redirect is in [its own decision](a-redirect-is-followed-by-a-new-request.md).

## Decision

A Request is sent at most once, to the address it names, and gets one answer. The plugin never sends it again: not after a lost connection, not for a method that is safe to repeat, and not because the service answered 429 or 503.

A redirect is an answer like any other. The application gets its status, its headers, its body and the `Location` as the server sent it, and nothing is sent to the address it names.

So whatever reaches a service is something the application asked for, at an address the application chose, and a test that counts the application's Requests has counted everything that was sent.

If a kept connection turns out to be closed before any of the request has left, the bundled client opens another and sends on that. The request is still sent once.

## Not promised

- That the service acts once. A proxy on the way can send a request again, and so can a client the application brings.
- That the application hears of a redirect that something on the way has already followed.
- That nothing else is sent. A login can make calls of its own, such as one to get a token.

## Stability

A release may not send a Request twice, or follow a redirect, even by a setting that is off by default.

## Cost

Every application that meets a redirect needs a few lines to follow it, and one that wants retries writes them. Accepted because only the application knows which addresses it trusts and which of its requests are safe to repeat.

## Rejected

- **Follow redirects when a setting says so.** Clients that follow them have sent credentials where they didn't belong. [follow-redirects](https://osv.dev/vulnerability/GHSA-r4q5-vmmm-2653) removed the standard credential headers and passed custom ones such as `X-API-Key` to the new host. [urllib](https://advisories.gitlab.com/npm/urllib/CVE-2026-55553/) passed on every header the caller had set. [Go's net/http](https://access.redhat.com/security/cve/cve-2024-45336) removed them on a redirect to another host, and restored them when that host redirected again. A login that signs the address has the opposite trouble: a followed redirect arrives unsigned, as [AWS warns](https://aws.amazon.com/blogs/developer/introducing-a-standalone-sigv4-signer-for-the-aws-sdk-for-net/) about its own signer. A setting would need to know which headers are secret, which hosts are trusted and what a service means by the redirect, and the application knows all three.
- **Retry what HTTP calls idempotent.** [HTTP allows it](https://www.rfc-editor.org/rfc/rfc9110.html#section-9.2.2). But whether a repeated `DELETE` does harm depends on the service, and a client that retries hides from the application that anything went wrong.

## Test

Can one Request lead to two requests that a server could act on, or to a request to an address the application didn't name? Yes to either fails.

## Cases

- Pass — A service answers a `GET` with a 301. The application sees the new address, finds it on its own list, and sends a second Request.
- Fail — To smooth over a flaky network, a change sends a `PUT` again when the connection drops.

## Evidence

- **A redirect is an answer** (test). For statuses 301, 302, 303, 307 and 308, the Request is answered with Redirect after one attempt, and nothing more is sent until the application makes another Request. [Source](../../../../ganzir-http-client-sim/tests/http.rs)
- **The bundled client follows none** (test). Over a local socket, a 307 to the same host is answered as a Redirect, and the server receives no second request for it. [Source](../../../../ganzir-http-client-tokio/tests/http.rs)
- **A lost connection is not retried** (test). When the server closes a reused connection after reading a POST, the bundled client reports that it may have been received, though the server waits to answer another attempt. [Source](../../../../ganzir-http-client-tokio/tests/transport.rs)
- **The adapter sends once** (test). The server sees one POST for the Request whose connection it drops. [Source](../../../../ganzir-http-client-tokio/tests/http.rs)
- **A stale connection is replaced** (test). After the server closes an idle connection, the next POST arrives once, on a new one. [Source](../../../../ganzir-http-client-tokio/tests/transport.rs)
- **HTTP/2 is unchecked** (none). Every test of the bundled client speaks HTTP/1.1. Over HTTP/2 a server can refuse a request and leave it safe to repeat, which Reqwest does by default and the plugin turns off. No test fails when it is left on.
- **Real services are unchecked** (none). No test talks to a real service. Every server in the tests is a script or a local socket that answers as the tests expect.
