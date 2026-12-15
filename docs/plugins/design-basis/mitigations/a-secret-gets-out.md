---
kind: mitigation
parents: [harm-that-cannot-be-undone]
related: [plugins-hide-what-they-are-told, ganzir-config/secrets-from-commands, ganzir-github-app/credentials-stay-out-of-output, ganzir-http-client/a-redirect-is-followed-by-a-new-request, ganzir-http-client/logins-are-named-in-messages, ganzir-http-client/shows-only-what-is-safe]
evidence:
  - claim: an-http-refusal-hides-the-token
    tier: test
    at: crates/ganzir-github-sim/tests/operations/main.rs::a_token_echo_in_a_refusal_stays_in_the_http_body
    asserts: "An echoed test token remains available in the original body but does not appear in recorded Messages."
  - claim: github-plugin-service-behavior
    tier: none
    asserts: "Real GitHub auth refusals and redirects still need to be observed with redacted diagnostics."
  - claim: known-logins-are-hidden
    tier: test
    at: crates/ganzir-github-app/src/provider.rs::known_credentials_are_hidden_whatever_rule_the_application_chose
    asserts: "No error holds the JWT or the token of the request it reports, or a token still in the cache, with a ready-made rule, the application's own rule and no rule."
  - claim: the-key-never-prints
    tier: test
    at: crates/ganzir-github-app/src/key.rs::neither_the_key_nor_a_jwt_prints
    asserts: "Debug of the key, and Debug and Display of a JWT, print a placeholder."
  - claim: a-token-never-prints
    tier: test
    at: crates/ganzir-github-app/src/token.rs::a_token_never_prints
    asserts: "Debug and Display of a token print a placeholder, and only expose returns its text."
  - claim: the-jwt-header-is-marked
    tier: test
    at: crates/ganzir-github-app/src/send.rs::the_header_that_carries_the_jwt_prints_a_placeholder
    asserts: "The header that carries the JWT reaches the application's HTTP client marked sensitive, and Debug of it and of the request holds no part of the JWT."
  - claim: client-logs-hold-none
    tier: test
    at: crates/ganzir-github-app/tests/logs.rs::no_log_at_any_level_holds_the_jwt_or_a_token
    asserts: "With all tracing output captured at trace level, the shared Reqwest client logs neither the token, nor any part of the JWT, nor a repository that the application's rule hides, for mints and reads that work and that fail."
  - claim: encrypted-client-logs-hold-none
    tier: test
    at: crates/ganzir-github-app/tests/logs.rs::no_log_of_an_encrypted_connection_holds_the_jwt_or_a_token
    asserts: "The same holds over TLS, for what is written to tracing and to the log crate, in plain text, in hexadecimal and as a list of bytes."
  - claim: no-other-host-gets-the-jwt
    tier: test
    at: crates/ganzir-github-app/tests/redirects.rs::a_redirected_read_sends_nothing_to_the_address_it_names
    asserts: "Whichever redirect status GitHub answers a read with, the other host receives no request."
  - claim: no-other-host-gets-a-mint
    tier: test
    at: crates/ganzir-github-app/tests/redirects.rs::a_redirected_mint_sends_nothing_to_the_address_it_names
    asserts: "A mint that GitHub redirects to another host fails, and that host receives no request."
  - claim: no-message-holds-a-login
    tier: test
    at: crates/ganzir-http-client-sim/tests/http.rs::recording_and_debug_omit_credentials_without_rewriting_server_data
    asserts: "With five shapes of login, each repeated by the server, no Message of ganzir-http-client prints or serializes one, and the application gets what the server sent as it came."
  - claim: a-request-elsewhere-has-no-login
    tier: test
    at: crates/ganzir-http-client-sim/tests/http.rs::cross_origin_requests_never_forward_the_login_or_credential_headers
    asserts: "When a redirect changes the scheme, host or port, the Request that ganzir-http-client builds from it has no login, no standard credential header and no header marked sensitive."
  - claim: a-login-in-the-address-stops-the-redirect
    tier: test
    at: crates/ganzir-http-client-sim/tests/http.rs::redirect_targets_are_resolved_against_the_sent_address
    asserts: "When a login changed the address that was sent, ganzir-http-client builds no Request for another scheme, host or port."
  - claim: the-http-client-follows-no-redirect
    tier: test
    at: crates/ganzir-http-client-tokio/tests/http.rs::real_requests_preserve_certainty_limits_and_hide_wire_data
    asserts: "The bundled client of ganzir-http-client sends nothing to the address that a 307 names."
  - claim: the-sent-request-never-prints
    tier: test
    at: crates/ganzir-http-client/src/exchange.rs::WireRequest
    asserts: "In the doctest, Debug of a request with a key in its address and in a header shows none of its fields."
  - claim: values-in-an-answer-never-print
    tier: test
    at: crates/ganzir-http-client/src/messages.rs::Response
    asserts: "In the doctest, two answers of ganzir-http-client that differ only in a header's value and the body print alike."
  - claim: http-client-logs-hold-none
    tier: test
    at: crates/ganzir-http-client-tokio/tests/transport.rs::http_and_https_transport_diagnostics_do_not_expose_logins
    asserts: "At trace level, the bundled client of ganzir-http-client logs no header, query or path that a login added, over HTTP and HTTPS."
  - claim: http-client-log-lines-hold-none
    tier: test
    at: crates/ganzir-http-client-tokio/tests/http.rs::real_requests_preserve_certainty_limits_and_hide_wire_data
    asserts: "At trace level, with five logins that the server repeats, neither the log line of the Tokio adapter nor anything below it holds one."
  - claim: push-messages-hold-no-login
    tier: test
    at: crates/ganzir-github-push-tokio/tests/pushes/private.rs::the_token_is_in_no_log_message_argument_or_file
    asserts: "With the server repeating the token in its refusal, no Message of ganzir-github-push holds the token or the header that git sends it in, and nor do the logs, git's arguments or the files git writes."
  - claim: the-push-login-goes-to-the-server-alone
    tier: test
    at: crates/ganzir-github-push-tokio/tests/pushes/private.rs::the_login_is_set_for_the_servers_address_alone_and_a_push_is_never_forced
    asserts: "The git that a push starts gets the login only as a header for the server's address, and is never asked to force the push."
  - claim: a-push-follows-no-redirect
    tier: test
    at: crates/ganzir-github-push-tokio/tests/pushes/hostile.rs::a_redirect_is_not_followed
    asserts: "A push that is redirected with 301, 302, 307 or 308 gives RepositoryMoved, and the address the server named gets no request."
  - claim: other-messages-are-unchecked
    tier: none
    asserts: "The tests of logins in Messages cover ganzir-http-client, GitHub HTTP operations and ganzir-github-push-tokio. ganzir-github-app sends no Messages, and ganzir-suspend is given no login. No check would notice if that changed."
  - claim: real-github-is-unchecked
    tier: none
    asserts: "Every test of ganzir-github-app and ganzir-github-push-tokio uses a stand-in for GitHub."
  - claim: a-login-in-an-earlier-address-stops-the-redirect
    tier: test
    at: crates/ganzir-http-client-sim/tests/http.rs::login_address_changes_block_cross_origin_redirects_throughout_the_chain
    asserts: "When a login changed an address earlier in a chain of redirects, ganzir-http-client builds no Request for another host later in it, though the login changed nothing in the last exchange."
  - claim: marking-a-header-is-unchecked
    tier: none
    asserts: "The bundled client of ganzir-http-client marks the headers that a login adds, so that a library that logs headers hides them. No test fails if it stops."
  - claim: http-2-logs-are-unchecked
    tier: none
    asserts: "The log tests of ganzir-http-client speak HTTP/1.1. Nothing shows what its bundled client logs over HTTP/2."
  - claim: real-services-are-unchecked
    tier: none
    asserts: "Every test of ganzir-http-client uses a script or a local socket. No check has shown that a real service behaves as they do."
  - claim: a-resolved-secret-never-prints
    tier: test
    at: crates/ganzir-config/src/secret_tests.rs::a_secrets_debug_is_a_redaction
    asserts: "Debug of a secret that ganzir-config resolved prints a placeholder."
  - claim: a-failed-secret-command-hides-its-output
    tier: test
    at: crates/ganzir-config/src/secret_tests.rs::a_failing_reference_gives_its_status_and_none_of_its_output
    asserts: "When the command that prints a secret fails, the error names the command and its status, and Display and Debug hold nothing it wrote to stdout or stderr."
  - claim: a-refused-secret-is-not-quoted
    tier: test
    at: crates/ganzir-config/src/secret_tests.rs::output_its_type_rejects_gets_a_fixed_error_without_the_value
    asserts: "When a secret's type refuses the command's output with an error that repeats it, Display and Debug of the error ganzir-config gives leave the output out."
  - claim: a-rejected-reload-holds-no-value
    tier: test
    at: crates/ganzir-config/src/secret_tests.rs::a_reload_rejected_by_an_echoing_deserializer_carries_no_value
    asserts: "When a field's own error repeats what the file holds, the ConfigRejected Fact leaves it out, in Display, in Debug and serialized."
  - claim: a-misplaced-array-or-table-is-not-quoted
    tier: test
    at: crates/ganzir-config/src/typed/tests.rs::an_array_or_table_where_text_belongs_is_not_quoted_in_the_error
    asserts: "An array or a table where ganzir-config expects text gives a startup error that names the key, and neither Display nor Debug holds what was inside."
  - claim: a-secret-in-an-ordinary-setting-is-quoted
    tier: none
    asserts: "ganzir-config quotes a rejected ordinary value in its startup error and in the warning it logs when it rejects a reload, so a secret written there instead of as a SecretRef can be shown. No check warns about it."
---

# A secret gets out

## Scope

Covers what a plugin prints, records or reports, and where it sends a login. A secret the application hands over or never told the plugin about, or that the plugin has let go of, is outside it. So is one that a service repeats in what the plugin hands to the application.

## Risk

A service can repeat a login in its error message. A networking library can write one to its log, and a redirect can carry one to a stranger's server. Whoever finds it can act as the application until it stops working, and nobody can take back what was read.

`ganzir-github-app`, the adapters of `ganzir-http-client` and `ganzir-github-push-tokio` hold logins. `ganzir-suspend` is given none. `ganzir-config` runs the commands that print an application's secrets, and holds each one until the application takes it. `ganzir-log` is given none, and writes the Messages and Commands it sees, so a secret in one would reach the log.

## Coverage

**Partial.** Tests cover the safeguards below, except sensitive header marking and HTTP/2 logging in `ganzir-http-client`. There is also no test that would catch a login in a future Message from a crate that sends no Messages today. The checks against the real GitHub and a real web service are due before the first release.

In `ganzir-github-app`:

- The key, a JWT and a token are values that print a placeholder.
- The JWT and tokens of the request being reported, and every token still in the cache, are hidden by their exact text in anything the plugin reports. The application's hiding rule runs over the rest.
- `ganzir-github-app` and the HTTP plugin can share one client. The Reqwest client of `ganzir-http-client-tokio` logs no path, header or body. The header that holds the JWT is marked, so a library that does log headers prints a placeholder.
- `ganzir-github-app` follows no redirect, and neither do the HTTP crates. It reports one as any other answer, and sends nothing to the address it names.

It sends no Messages, so a login has no such path. No check would notice one if a change opened it.

In `ganzir-http-client`:

- A Message holds the name of a login. The adapter adds the login itself just before it sends.
- What the plugin prints is a fixed list of names, sizes and a status. Values are left out without being searched.
- The bundled HTTP client follows no redirect. The Request that the application can build from one leaves out the login and the marked headers when the scheme, host or port changes. It isn't built at all if a login changed an address anywhere in that chain of redirects.
- The bundled HTTP client is kept from logging what it sends.

In `ganzir-github-push-tokio`:

- The git a push starts gets the token as a header for the server's address alone, and follows no redirect.
- The adapter passes the token in the subprocess environment. A refusal it reports hides the token and its encoded value, even when the server repeats it. Its logs, git's arguments and the files git writes don't hold it.

In the GitHub HTTP operation plugin:

- The HTTP operation plugin retains the original response body for interpreting the service answer. Its typed refusal diagnostics apply the login type’s hiding rule, and the HTTP response representation records metadata.

In `ganzir-config`:

- The config holds [the command that prints a secret](../../../../crates/ganzir-config/docs/design-basis/product/secrets-from-commands.md), never the secret. A resolved secret prints a placeholder and can't be cloned or serialized.
- An error from resolving a secret names the command and leaves out everything it printed.
- The Fact that reports a rejected reload holds locations, and no values.
- A startup error may quote an ordinary setting, so that a person can fix it. A secret written there instead of as a command isn't protected.

## Test

Is there a way for a login to leave the application, other than by the application's own choice, that no test would notice? Yes fails.

## Cases

- Pass — A change to the HTTP client comes with a run of the log test, which captures everything at trace level.
- Fail — A new error quotes a service's answer without passing it through what the plugin hides.

## Evidence

- **Known logins are hidden** (test). No error holds the JWT or the token of the request it reports, or a token still in the cache, whichever rule the application chose. [Source](../../../../crates/ganzir-github-app/src/provider.rs)
- **The key never prints** (test). Debug of the key, and Debug and Display of a JWT, print a placeholder. [Source](../../../../crates/ganzir-github-app/src/key.rs)
- **A token never prints** (test). Debug and Display of a token print a placeholder. [Source](../../../../crates/ganzir-github-app/src/token.rs)
- **The JWT header is marked** (test). The header that carries the JWT reaches the application's HTTP client marked sensitive, and Debug of it holds no part of the JWT. [Source](../../../../crates/ganzir-github-app/src/send.rs)
- **Client logs hold none** (test). At trace level, the shared Reqwest client logs neither the token, nor any part of the JWT, nor a repository the rule hides. [Source](../../../../crates/ganzir-github-app/tests/logs.rs)
- **Encrypted client logs hold none** (test). The same holds over TLS, for `tracing` and for the `log` crate. [Source](../../../../crates/ganzir-github-app/tests/logs.rs)
- **An HTTP refusal hides the token** (test). An echoed test token remains available in the original body but does not appear in recorded Messages. [Source](../../../../crates/ganzir-github-sim/tests/operations/main.rs)
- **GitHub plugin service behavior** (none). Real GitHub auth refusals and redirects still need to be observed with redacted diagnostics. [Scratch checks](../../../../crates/ganzir-github/docs/design-basis/what-hasnt-been-shown.md#token-and-transport)
- **No other host gets the JWT** (test). A host that GitHub redirects a read to receives no request. [Source](../../../../crates/ganzir-github-app/tests/redirects.rs)
- **No other host gets a mint** (test). A mint redirected to another host fails, and that host receives no request. [Source](../../../../crates/ganzir-github-app/tests/redirects.rs)
- **No message holds a login** (test). With five shapes of login, each repeated by the server, no Message of ganzir-http-client prints or serializes one, and the application gets what the server sent as it came. [Source](../../../../crates/ganzir-http-client-sim/tests/http.rs)
- **A request elsewhere has no login** (test). When a redirect changes the scheme, host or port, the Request that ganzir-http-client builds from it has no login, no standard credential header and no header marked sensitive. [Source](../../../../crates/ganzir-http-client-sim/tests/http.rs)
- **A login in the address stops the redirect** (test). When a login changed the address that was sent, ganzir-http-client builds no Request for another scheme, host or port. [Source](../../../../crates/ganzir-http-client-sim/tests/http.rs)
- **The HTTP client follows no redirect** (test). The bundled client of ganzir-http-client sends nothing to the address that a 307 names. [Source](../../../../crates/ganzir-http-client-tokio/tests/http.rs)
- **The sent request never prints** (test). In the doctest, Debug of a request with a key in its address and in a header shows none of its fields. [Source](../../../../crates/ganzir-http-client/src/exchange.rs)
- **Values in an answer never print** (test). In the doctest, two answers of ganzir-http-client that differ only in a header's value and the body print alike. [Source](../../../../crates/ganzir-http-client/src/messages.rs)
- **HTTP client logs hold none** (test). At trace level, the bundled client of ganzir-http-client logs no header, query or path that a login added, over HTTP and HTTPS. [Source](../../../../crates/ganzir-http-client-tokio/tests/transport.rs)
- **HTTP client log lines hold none** (test). At trace level, with five logins that the server repeats, neither the log line of the Tokio adapter nor anything below it holds one. [Source](../../../../crates/ganzir-http-client-tokio/tests/http.rs)
- **Push messages hold no login** (test). With the server repeating the token in its refusal, no Message of ganzir-github-push holds the token or the header that git sends it in, and nor do the logs, git's arguments or the files git writes. [Source](../../../../crates/ganzir-github-push-tokio/tests/pushes/private.rs)
- **The push login goes to the server alone** (test). The git that a push starts gets the login only as a header for the server's address, and is never asked to force the push. [Source](../../../../crates/ganzir-github-push-tokio/tests/pushes/private.rs)
- **A push follows no redirect** (test). A push that is redirected with 301, 302, 307 or 308 gives RepositoryMoved, and the address the server named gets no request. [Source](../../../../crates/ganzir-github-push-tokio/tests/pushes/hostile.rs)
- **Other messages are unchecked** (none). The tests of logins in Messages cover ganzir-http-client, GitHub HTTP operations and ganzir-github-push-tokio. ganzir-github-app sends no Messages, and ganzir-suspend is given no login. No check would notice if that changed.
- **Real GitHub is unchecked** (none). Every test of `ganzir-github-app` and `ganzir-github-push-tokio` uses a stand-in for GitHub.
- **A login in an earlier address stops the redirect** (test). When a login changed an address earlier in a chain of redirects, ganzir-http-client builds no Request for another host later in it, though the login changed nothing in the last exchange. [Source](../../../../crates/ganzir-http-client-sim/tests/http.rs)
- **Marking a header is unchecked** (none). The bundled client of ganzir-http-client marks the headers that a login adds, so that a library that logs headers hides them. No test fails if it stops.
- **HTTP/2 logs are unchecked** (none). The log tests of ganzir-http-client speak HTTP/1.1. Nothing shows what its bundled client logs over HTTP/2.
- **Real services are unchecked** (none). Every test of ganzir-http-client uses a script or a local socket. No check has shown that a real service behaves as they do.
- **A resolved secret never prints** (test). Debug of a secret that ganzir-config resolved prints a placeholder. [Source](../../../../crates/ganzir-config/src/secret_tests.rs)
- **A failed secret command hides its output** (test). When the command that prints a secret fails, the error names the command and its status, and Display and Debug hold nothing it wrote to stdout or stderr. [Source](../../../../crates/ganzir-config/src/secret_tests.rs)
- **A refused secret is not quoted** (test). When a secret's type refuses the command's output with an error that repeats it, Display and Debug of the error ganzir-config gives leave the output out. [Source](../../../../crates/ganzir-config/src/secret_tests.rs)
- **A rejected reload holds no value** (test). When a field's own error repeats what the file holds, the ConfigRejected Fact leaves it out, in Display, in Debug and serialized. [Source](../../../../crates/ganzir-config/src/secret_tests.rs)
- **A misplaced array or table is not quoted** (test). An array or a table where ganzir-config expects text gives a startup error that names the key, and neither Display nor Debug holds what was inside. [Source](../../../../crates/ganzir-config/src/typed/tests.rs)
- **A secret in an ordinary setting is quoted** (none). ganzir-config quotes a rejected ordinary value in its startup error and in the warning it logs when it rejects a reload, so a secret written there instead of as a SecretRef can be shown. No check warns about it.
