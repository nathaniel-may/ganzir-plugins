---
kind: product
parents: [ganzir-http-client/logins-stay-out-of-logs, plugins-hide-what-they-are-told]
related: [ganzir-http-client/logins-are-named-in-messages, ganzir-http-client/a-redirect-is-followed-by-a-new-request, a-secret-gets-out, a-false-answer]
evidence:
  - claim: no-login-is-recorded
    tier: test
    at: crates/ganzir-http-client-sim/tests/http.rs::recording_and_debug_omit_credentials_without_rewriting_server_data
    asserts: "With five shapes of login, each repeated by the server in a header, the Location and the body, neither Debug nor serde of any Message, header or answer holds it, for a 200, a 401 and a 307."
  - claim: answers-are-passed-on-as-received
    tier: test
    at: crates/ganzir-http-client-sim/tests/http.rs::recording_and_debug_omit_credentials_without_rewriting_server_data
    asserts: "The same answers give the application the body, the header and the Location byte for byte, with the login in them."
  - claim: the-rule-covers-what-is-shown
    tier: test
    at: crates/ganzir-http-client-sim/tests/http.rs::application_rules_cover_metadata_and_leave_wire_values_intact
    asserts: "The application's rule changes the purpose, the address and the redirect's address where they are printed, and not in the data. No query value or fragment is printed."
  - claim: the-rule-covers-header-names
    tier: test
    at: crates/ganzir-http-client-sim/tests/http.rs::reused_server_headers_apply_the_rule_to_the_original_name
    asserts: "The application's rule changes header names where they are printed, also when a received header is sent again."
  - claim: a-login-in-the-address-hides-it
    tier: test
    at: crates/ganzir-http-client-sim/tests/http.rs::redirects_after_login_address_changes_record_only_the_target_origin
    asserts: "When a login changed the address, only the scheme, host and port of a redirect's address are printed."
  - claim: it-stays-hidden-down-the-chain
    tier: test
    at: crates/ganzir-http-client-sim/tests/http.rs::follow_up_redirects_keep_origin_only_recording_after_a_login_changes_the_address
    asserts: "The same holds for the Requests and redirects that follow from it."
  - claim: what-was-sent-never-prints
    tier: test
    at: crates/ganzir-http-client/src/exchange.rs::WireRequest
    asserts: "In the doctest, Debug of a request with a key in its address and in a header shows none of its fields."
  - claim: what-came-back-never-prints
    tier: test
    at: crates/ganzir-http-client/src/exchange.rs::WireResponse
    asserts: "In the doctest, Debug of a client's answer shows the status and nothing else."
  - claim: a-header-prints-its-name
    tier: test
    at: crates/ganzir-http-client/src/messages.rs::Header
    asserts: "In the doctest, Debug of a header with a key in it shows the name and nothing else."
  - claim: values-in-a-request-change-nothing
    tier: test
    at: crates/ganzir-http-client/src/messages.rs::Request
    asserts: "In the doctest, two Requests that differ only in a header's value, a query's value and the body print alike."
  - claim: values-in-an-answer-change-nothing
    tier: test
    at: crates/ganzir-http-client/src/messages.rs::Response
    asserts: "In the doctest, two answers that differ only in a header's value and the body print alike."
  - claim: the-bundled-client-logs-none
    tier: test
    at: crates/ganzir-http-client-tokio/tests/transport.rs::http_and_https_transport_diagnostics_do_not_expose_logins
    asserts: "With all of tracing and log captured at trace level, requests over HTTP and HTTPS log no header, query or path that a login added."
  - claim: the-adapter-logs-none
    tier: test
    at: crates/ganzir-http-client-tokio/tests/http.rs::real_requests_preserve_certainty_limits_and_hide_wire_data
    asserts: "The adapter's own log line shows the purpose as the application's rule left it, and none of five logins that the server repeated."
  - claim: a-name-the-server-chose-is-shown
    tier: test
    at: crates/ganzir-http-client-sim/tests/http.rs::server_chosen_header_names_and_paths_use_the_application_rule
    asserts: "A login that a server puts in a header's name, or in the path of a redirect, is printed unless the application's rule hides it."
  - claim: the-rule-misses-the-client-log
    tier: none
    asserts: "The application's rule doesn't run over what the bundled client logs, which includes the host of each connection."
  - claim: marking-a-header-is-unchecked
    tier: none
    asserts: "The plugin tells the bundled client which headers are sensitive, so that a library that logs headers hides them. No test fails if it stops, or if a login's header is no longer marked."
  - claim: http-2-logs-are-unchecked
    tier: none
    asserts: "The log tests speak HTTP/1.1, so they show nothing about what the libraries under Reqwest log over HTTP/2."
---

# The plugin shows only what it knows is safe, and searches for nothing

## Scope

Covers everything the plugin prints, logs or serializes: its Messages, its answers, and the bundled client's logs.

## Decision

Printing a Message shows a fixed list of things, and leaves out the rest without looking at it:

- **Of a Request:** its purpose, its method, its address without the query's values, the login's name, its headers' names, and the size of its body.
- **Of an answer:** which kind it is and why, the status, the headers' names, the body's size, and for a redirect the new address without its query.

A header's value, a query's value and a body are never shown. If a login changed the address, only the scheme, host and port of a redirect are shown, because the rest may hold the login. The `serde` feature writes the same list, and so does the plugin's one log line.

A purpose is a short text that says what a Request is for. It is there because the list leaves out so much: `Save a reading` says more in a log than a method and a path.

`Login::redact` is the application's hiding rule. It runs over every text on the list, and changes only what is shown.

The plugin doesn't search for logins. What a server sent is the application's data, and the application gets it as it came. **For the application this means that an answer can hold its login.** When a signature is wrong, AWS answers with [the request as it read it](https://encore.dev/articles/s3-signature-does-not-match), which includes the signed headers and their values, and [a temporary login's token is one of them](https://docs.aws.amazon.com/IAM/latest/UserGuide/reference_sigv-create-signed-request.html). So an application should think before it logs a body, a `Location` or a header's value.

## Not promised

- That the list is free of what the application put there. It names purposes, paths, query parameters and headers itself, and the rule can hide what is secret in them.
- That a name the server chose is safe. A login in a header's name, or in the path of a redirect whose login didn't change the address, is shown unless the rule hides it.
- Hiding anything in what the application takes out of an answer.
- The rule over what the bundled client logs.

## Stability

A release may not add a header's value, a query's value or a body to what is shown, change what a server sent, or skip the application's rule where it runs today. Any release may show less.

## Cost

Someone looking at a log can't see why a service refused a request, because the reason is in the body. Accepted because the application can log that itself, where it knows which service answered and what it might repeat.

## Rejected

- **Look for the login in what the server sent, and replace it.** It finds only the exact text. A server can send it encoded, cut short or escaped, as JSON does, and the application would trust a text that still holds it. It also changes data the application acts on: a short key can be part of an ordinary word.
- **Show a body if it is short, or if it is an error.** An error is where a login is most likely to be repeated.

## Test

Can anything be printed that isn't on the list? Does the plugin change, or search, what a server sent? Yes to either fails.

## Cases

- Pass — A service puts the key it refused into its error message. The log shows a 403 and 61 bytes.
- Fail — To help with debugging, a change adds the first 200 bytes of every 4xx body to Debug.

## Evidence

- **No login is recorded** (test). With five shapes of login, each repeated by the server in a header, the Location and the body, neither Debug nor serde of any Message, header or answer holds it, for a 200, a 401 and a 307. [Source](../../../../ganzir-http-client-sim/tests/http.rs)
- **Answers are passed on as received** (test). The same answers give the application the body, the header and the Location byte for byte, with the login in them. [Source](../../../../ganzir-http-client-sim/tests/http.rs)
- **The rule covers what is shown** (test). The application's rule changes the purpose, the address and the redirect's address where they are printed, and not in the data. No query value or fragment is printed. [Source](../../../../ganzir-http-client-sim/tests/http.rs)
- **The rule covers header names** (test). The application's rule changes header names where they are printed, also when a received header is sent again. [Source](../../../../ganzir-http-client-sim/tests/http.rs)
- **A login in the address hides it** (test). When a login changed the address, only the scheme, host and port of a redirect's address are printed. [Source](../../../../ganzir-http-client-sim/tests/http.rs)
- **It stays hidden down the chain** (test). The same holds for the Requests and redirects that follow from it. [Source](../../../../ganzir-http-client-sim/tests/http.rs)
- **What was sent never prints** (test). In the doctest, Debug of a request with a key in its address and in a header shows none of its fields. [Source](../../../src/exchange.rs)
- **What came back never prints** (test). In the doctest, Debug of a client's answer shows the status and nothing else. [Source](../../../src/exchange.rs)
- **A header prints its name** (test). In the doctest, Debug of a header with a key in it shows the name and nothing else. [Source](../../../src/messages.rs)
- **Values in a request change nothing** (test). In the doctest, two Requests that differ only in a header's value, a query's value and the body print alike. [Source](../../../src/messages.rs)
- **Values in an answer change nothing** (test). In the doctest, two answers that differ only in a header's value and the body print alike. [Source](../../../src/messages.rs)
- **The bundled client logs none** (test). With all of tracing and log captured at trace level, requests over HTTP and HTTPS log no header, query or path that a login added. [Source](../../../../ganzir-http-client-tokio/tests/transport.rs)
- **The adapter logs none** (test). The adapter's own log line shows the purpose as the application's rule left it, and none of five logins that the server repeated. [Source](../../../../ganzir-http-client-tokio/tests/http.rs)
- **A name the server chose is shown** (test). A login that a server puts in a header's name, or in the path of a redirect, is printed unless the application's rule hides it. [Source](../../../../ganzir-http-client-sim/tests/http.rs)
- **The rule misses the client log** (none). The application's rule doesn't run over what the bundled client logs, which includes the host of each connection.
- **Marking a header is unchecked** (none). The plugin tells the bundled client which headers are sensitive, so that a library that logs headers hides them. No test fails if it stops, or if a login's header is no longer marked.
- **HTTP/2 logs are unchecked** (none). The log tests speak HTTP/1.1, so they show nothing about what the libraries under Reqwest log over HTTP/2.
