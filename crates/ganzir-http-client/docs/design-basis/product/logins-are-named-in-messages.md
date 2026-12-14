---
kind: product
parents: [ganzir-http-client/logins-stay-out-of-logs, plugins-hide-what-they-are-told]
related: [ganzir-http-client/shows-only-what-is-safe, ganzir-http-client/a-redirect-is-followed-by-a-new-request, ganzir-http-client/the-client-is-the-applications, a-secret-gets-out]
evidence:
  - claim: every-common-shape-works
    tier: test
    at: crates/ganzir-http-client-sim/tests/http.rs::recording_and_debug_omit_credentials_without_rewriting_server_data
    asserts: "A bearer header, a custom header, a key in the query, a key in the path and a signature over the address are each added by a login, and none is in the recorded Request."
  - claim: the-answer-keeps-the-original-address
    tier: test
    at: crates/ganzir-http-client-sim/tests/http.rs::application_rules_cover_metadata_and_leave_wire_values_intact
    asserts: "The answer's final_url is the address that the application gave, and not the one that was sent."
  - claim: a-login-can-fail-in-code
    tier: test
    at: crates/ganzir-http-client-sim/tests/http.rs::answers_preserve_status_and_delivery_certainty
    asserts: "A login that is refused or unavailable gives NeverSent with that reason, and no server receives anything."
  - claim: a-401-reaches-the-login
    tier: test
    at: crates/ganzir-http-client-sim/tests/http.rs::recording_and_debug_omit_credentials_without_rewriting_server_data
    asserts: "The callback that a login returned runs after a 401, and not after a 200 or a 307."
  - claim: a-401-on-tokio-does-too
    tier: test
    at: crates/ganzir-github-tokio/tests/http/main.rs::unauthorized_write_invalidates_the_token_and_does_not_resend
    asserts: "On the Tokio adapter, the callback runs once after a 401, and the write isn't sent again. The GitHub plugin holds the test."
  - claim: a-login-for-the-wrong-service
    tier: none
    asserts: "Nothing checks that a Request pairs a login with its own service. The application's login code can compare the address and refuse."
---

# Logins are named in Messages and completed in the adapter

## Scope

Covers how a login gets into a request. What is printed about it is in [the plugin shows only what it knows is safe](shows-only-what-is-safe.md).

## Decision

A Request holds the name of a login, and never the login. The application defines the names as a type of its own, usually an enum. When it adds the plugin, it gives the adapter the code that knows the keys.

Just before a request is sent, that code gets the whole of it and completes it. It can set headers, add to the query, change the path or replace the body, and it can read all of them to sign them. It can wait, for a token say. It can't change the method or the host, so a login can't send a request somewhere else.

One plugin serves every service that the application talks to, each with its own login. A Request with no login has none added.

A login can return a callback, which runs if the service answers 401. It can drop a token that stopped working, so that the next Request gets another. The Request that failed isn't sent again.

## Not promised

- That a Request pairs a login with the right address. The login code sees the address, and should refuse one that isn't its own, as the README's examples do.
- Keeping a token for reuse, or replacing one before it runs out. The login code does that.
- That a login that panics says nothing. The panic's own message is the application's.

## Stability

A release may not put what a login added into a Message itself, or complete a login anywhere but in the adapter.

## Cost

An application with one key writes a type with one name, and a few lines that add the key. Accepted because Messages are copied, recorded and replayed, and a key in one is in all of those.

## Rejected

- **Put the key in the Request, as a value that hides itself.** Every recording and every handler would still hold it, and a test would need a real one.
- **Ready-made logins for bearer tokens and keys.** Each is two lines in the application, and a list would never hold them all.
- **Hand the login to the HTTP client.** A signature covers the request, so it has to be made once the rest is settled.

## Test

Does the plugin ever put what a login added into a Message? Is there a way to add a login that this one can't do? Yes to either fails.

## Cases

- Pass — A storage service wants each request signed over its address, headers and body. The application writes that as a login, and a recording shows `storage`.
- Fail — For convenience, a change adds `Request::bearer(token)`.

## Evidence

- **Every common shape works** (test). A bearer header, a custom header, a key in the query, a key in the path and a signature over the address are each added by a login, and none is in the recorded Request. [Source](../../../../ganzir-http-client-sim/tests/http.rs)
- **The answer keeps the original address** (test). The answer's final_url is the address that the application gave, and not the one that was sent. [Source](../../../../ganzir-http-client-sim/tests/http.rs)
- **A login can fail in code** (test). A login that is refused or unavailable gives NeverSent with that reason, and no server receives anything. [Source](../../../../ganzir-http-client-sim/tests/http.rs)
- **A 401 reaches the login** (test). The callback that a login returned runs after a 401, and not after a 200 or a 307. [Source](../../../../ganzir-http-client-sim/tests/http.rs)
- **A 401 on tokio does too** (test). On the Tokio adapter, the callback runs once after a 401, and the write isn't sent again. The GitHub plugin holds the test. [Source](../../../../ganzir-github-tokio/tests/http/main.rs)
- **A login for the wrong service** (none). Nothing checks that a Request pairs a login with its own service. The application's login code can compare the address and refuse.
