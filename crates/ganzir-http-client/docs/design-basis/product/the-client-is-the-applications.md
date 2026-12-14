---
kind: product
parents: [ganzir-http-client/anything-http-can-say]
related: [ganzir-http-client/one-request-is-one-exchange, ganzir-http-client/every-request-has-limits, ganzir-http-client/logins-are-named-in-messages, ganzir-http-client/adapters-share-the-exchange-rules]
evidence:
  - claim: any-method-and-body
    tier: test
    at: crates/ganzir-http-client-tokio/tests/http.rs::injected_client_is_preserved_and_handles_extension_methods
    asserts: "A client defined outside the plugin receives the method PATCH-WEATHER with its body and the login's query, and its 202 comes back with its body."
  - claim: the-client-stays-the-applications
    tier: test
    at: crates/ganzir-http-client-tokio/tests/http.rs::injected_client_is_preserved_and_handles_extension_methods
    asserts: "TokioAdapter::client returns the very client that the application passed in."
  - claim: framing-is-left-alone
    tier: test
    at: crates/ganzir-http-client-sim/tests/http.rs::empty_body_framing_preserves_explicit_headers_and_uses_the_sent_method
    asserts: "An empty POST, PUT or PATCH gets Content-Length: 0 unless the application gave its own framing, which is sent as it is."
  - claim: certificates-come-from-the-builder
    tier: test
    at: crates/ganzir-http-client-tokio/tests/transport.rs::http_and_https_transport_diagnostics_do_not_expose_logins
    asserts: "With the test certificate given to the Reqwest builder, HTTPS requests are answered. Without it, no connection is made."
  - claim: connections-are-reused
    tier: test
    at: crates/ganzir-http-client-tokio/tests/transport.rs::ten_consecutive_requests_share_one_connection
    asserts: "Ten requests to one address, one after another, use one connection."
  - claim: client-duties-are-unchecked
    tier: none
    asserts: "Nothing checks that a client the application brings sends once, asks for the permit before it sends, or keeps what it sends out of its logs."
  - claim: what-the-builder-loses-is-unchecked
    tier: none
    asserts: "No test shows that the plugin's settings win over the builder's for the Referer header, decompression or Reqwest's retries."
  - claim: a-system-proxy-is-unchecked
    tier: none
    asserts: "Reqwest uses a proxy named by the environment, or by the system if its system-proxy feature is on, unless the builder says otherwise. Every test of the bundled client turns that off."
  - claim: build-without-reqwest-is-unchecked
    tier: none
    asserts: "This repository's quality gate builds only with the default features, so it wouldn't notice a break in the build without Reqwest."
---

# The client is the application's

## Scope

Covers what the plugin leaves to the HTTP client, what it needs from one, and how an application chooses it.

## Decision

The application passes in the client that sends its requests. The plugin adds only what a client can't do by itself: it answers Requests as Messages, keeps track of what may have been sent, waits for changes when the application stops, completes logins, and runs the same way in simulation.

Everything else is the client's: connections, certificates, proxies, name lookup, the version of HTTP and cookies. **The test for anything new is whether the client that the application passes could do it.** If it could, it doesn't belong in the plugin.

With the default `reqwest` feature an application passes a Reqwest builder, and sets all of that there. The plugin then sets the few things that its own promises depend on: no redirects, no retries, no `Referer`, no decompression, and no logging of what is sent. Any other client works by implementing `Client`, and without the feature Reqwest isn't compiled.

The plugin needs these things from a client:

- It sends what it is given once, and follows no redirect.
- It asks for the permit right before it sends, and sends nothing without it.
- It reports `NeverSent` only when it can prove it.
- It returns the status and headers as soon as they arrive.
- It keeps what it sends out of its logs and errors.
- It stops when it is dropped.

A Request can hold any method, header and body that HTTP allows. The plugin changes none of them, and adds a header only where a server may need it: `Content-Length: 0` on an empty `POST`, `PUT` or `PATCH`.

## Not promised

- That a client does its part. With one that retries, a Request can be sent twice, and the plugin can't see it.
- That headers look as they did. The bundled client sends and returns their names in lower case, groups repeated names, and adds its own `Host` and `Accept`.
- A decompressed body. An application that asks for compression gets the bytes the server sent.
- That what the builder adds is kept to one service. Its default headers, and the logins for proxies and certificates, go wherever the client goes.
- A user name in an address. `https://name:password@host` is refused as an invalid Request, and the login adds an `Authorization` header instead.
- Why a builder was refused. `BuildError` gives no reason.

## Stability

A release may not take over something the client can do, ask more of a client without a new version of the `Client` trait, or make an application compile Reqwest to use another client.

## Rejected

- **Settings for proxies, certificates and connections.** The list would always be shorter than the client's own.
- **Cookies in the plugin.** A client that keeps them already exists, and the application can pass it in.
- **Take over the whole client and hide it.** The application couldn't share it, or read what it counts.

## Test

Could the client that the application passes do this already? Then it doesn't belong in the plugin, and adding it fails.

## Cases

- Pass — A town's proxy wants a certificate of its own. The application gives it to the builder, and the plugin doesn't change.
- Fail — A change adds a `max_connections` setting to the plugin, next to the one that Reqwest has.

## Evidence

- **Any method and body** (test). A client defined outside the plugin receives the method PATCH-WEATHER with its body and the login's query, and its 202 comes back with its body. [Source](../../../../ganzir-http-client-tokio/tests/http.rs)
- **The client stays the applications** (test). TokioAdapter::client returns the very client that the application passed in. [Source](../../../../ganzir-http-client-tokio/tests/http.rs)
- **Framing is left alone** (test). An empty POST, PUT or PATCH gets Content-Length: 0 unless the application gave its own framing, which is sent as it is. [Source](../../../../ganzir-http-client-sim/tests/http.rs)
- **Certificates come from the builder** (test). With the test certificate given to the Reqwest builder, HTTPS requests are answered. Without it, no connection is made. [Source](../../../../ganzir-http-client-tokio/tests/transport.rs)
- **Connections are reused** (test). Ten requests to one address, one after another, use one connection. [Source](../../../../ganzir-http-client-tokio/tests/transport.rs)
- **Client duties are unchecked** (none). Nothing checks that a client the application brings sends once, asks for the permit before it sends, or keeps what it sends out of its logs.
- **What the builder loses is unchecked** (none). No test shows that the plugin's settings win over the builder's for the Referer header, decompression or Reqwest's retries.
- **A system proxy is unchecked** (none). Reqwest uses a proxy named by the environment, or by the system if its system-proxy feature is on, unless the builder says otherwise. Every test of the bundled client turns that off.
- **Build without reqwest is unchecked** (none). This repository's quality gate builds only with the default features, so it wouldn't notice a break in the build without Reqwest.
