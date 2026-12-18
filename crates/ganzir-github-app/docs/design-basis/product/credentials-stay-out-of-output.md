---
kind: product
parents: [ganzir-github-app/act-without-leaking-the-key, plugins-hide-what-they-are-told]
related: [ganzir-github-app/fresh-tokens-are-checked, ganzir-github-app/startup-checks-report, a-secret-gets-out]
evidence:
  - claim: key-and-jwt-never-print
    tier: test
    at: crates/ganzir-github-app/src/key.rs::neither_the_key_nor_a_jwt_prints
    asserts: "Debug of the key, and Debug and Display of a JWT, print a placeholder."
  - claim: token-never-prints
    tier: test
    at: crates/ganzir-github-app/src/token.rs::a_token_never_prints
    asserts: "Debug and Display of a token print a placeholder, and only expose returns its text."
  - claim: key-cannot-be-serialized
    tier: compiler
    at: crates/ganzir-github-app/src/key.rs::AppKey
    asserts: "The compile_fail doctest that asks for a serializable AppKey is rejected."
  - claim: jwt-cannot-be-serialized
    tier: compiler
    at: crates/ganzir-github-app/src/key.rs::Jwt
    asserts: "The compile_fail doctest that asks for a serializable Jwt is rejected."
  - claim: token-cannot-be-serialized
    tier: compiler
    at: crates/ganzir-github-app/src/token.rs::InstallationToken
    asserts: "The compile_fail doctest that asks for a serializable InstallationToken is rejected."
  - claim: bad-key-is-not-quoted
    tier: test
    at: crates/ganzir-github-app/src/key.rs::a_pem_that_does_not_parse_is_refused_without_quoting_it
    asserts: "Text that isn't an RSA key gives one fixed message that quotes none of it."
  - claim: unreadable-token-is-not-quoted
    tier: test
    at: crates/ganzir-github-app/src/provider.rs::a_failure_never_holds_a_token_jwt_or_key
    asserts: "When GitHub's answer to a mint doesn't parse, the error holds no token, JWT or line of the key."
  - claim: ready-made-rule-hides-echoed-credentials
    tier: test
    at: crates/ganzir-github-app/src/provider.rs::the_ready_made_rule_hides_credentials_echoed_by_github
    asserts: "With the ready-made rule, a token, the JWT and the key, each echoed in GitHub's error message, are missing from the errors of both kinds of mint and from Debug of the answer."
  - claim: only-the-message-is-quoted
    tier: test
    at: crates/ganzir-github-app/src/hiding.rs::non_message_error_bodies_and_token_fields_are_never_quoted
    asserts: "An error body without a message field is never quoted, and a value the body also gives in a token field is removed from the message."
  - claim: startup-errors-are-redacted
    tier: test
    at: crates/ganzir-github-app/src/startup.rs::no_startup_error_holds_a_pem_jwt_or_token
    asserts: "Startup errors hold no JWT, though GitHub's message repeats one."
  - claim: grant-differences-are-redacted
    tier: test
    at: crates/ganzir-github-app/src/provider.rs::a_fresh_token_is_refused_with_every_grant_difference
    asserts: "A token that GitHub returns as a repository's name is removed from the error that lists the differences."
  - claim: every-known-shape-is-redacted
    tier: test
    at: crates/ganzir-github-permissions/src/lib.rs::every_known_credential_shape_redacts_the_whole_message
    asserts: "Each token prefix, a key's header and footer, a three-part JWT and 40 hexadecimal digits are redacted, also with full stops straight after them."
  - claim: signing-failure-has-a-fixed-message
    tier: test
    at: crates/ganzir-github-app/src/key.rs::a_signing_failure_gives_a_fixed_message
    asserts: "A key that can't sign gives one fixed sentence, with none of the signing library's text."
  - claim: mint-answers-stay-inside
    tier: compiler
    at: crates/ganzir-github-app/src/provider.rs::AppAuth
    asserts: "The compile_fail doctest that sends a mint through AppAuth::post from outside the library is rejected."
  - claim: jwt-header-is-marked
    tier: test
    at: crates/ganzir-github-app/src/send.rs::the_header_that_carries_the_jwt_prints_a_placeholder
    asserts: "The header that carries the JWT reaches the application's client marked sensitive, and Debug of it and of the request holds no part of the JWT."
  - claim: shared-client-logs-no-secret
    tier: test
    at: crates/ganzir-github-app/tests/logs.rs::no_log_at_any_level_holds_the_jwt_or_a_token
    asserts: "With all tracing output captured at trace level, the shared Reqwest client logs no token, no part of a JWT, and no owner or name that the application's rule hides: for a mint that works, one that GitHub fails, one cut off partway, a read that works, one redirected on the API's address and one redirected elsewhere."
  - claim: a-redirected-read-goes-nowhere
    tier: test
    at: crates/ganzir-github-app/tests/redirects.rs::a_redirected_read_sends_nothing_to_the_address_it_names
    asserts: "Whichever redirect status GitHub answers the installation check with, to its own host or another, the address it names gets no request. The error gives the status and holds no part of the JWT, though the answer repeats it."
  - claim: a-redirected-mint-goes-nowhere
    tier: test
    at: crates/ganzir-github-app/tests/redirects.rs::a_redirected_mint_sends_nothing_to_the_address_it_names
    asserts: "The same holds for both kinds of mint: each fails with the redirect's status after one request."
  - claim: one-deadline-for-the-whole-answer
    tier: test
    at: crates/ganzir-github-app/src/send.rs::a_slow_answer_and_its_slow_body_share_one_deadline
    asserts: "An answer that starts after 50 seconds and takes 50 more to end fails at 90 seconds with the error that names the deadline, for a read and a mint, redirected or not."
  - claim: a-path-cannot-change-the-host
    tier: test
    at: crates/ganzir-github-app/src/send.rs::neither_a_path_nor_a_bad_base_url_sends_the_jwt_elsewhere
    asserts: "A path that would change the host once it is joined to the base URL, and a base URL that isn't valid, are errors with nothing sent."
  - claim: an-echoed-jwt-is-removed
    tier: test
    at: crates/ganzir-github-app/src/send.rs::an_answer_that_repeats_the_jwt_comes_back_without_it
    asserts: "The JWT is missing from an answer that repeats it, whatever its status. The answer otherwise keeps all that GitHub sent, duplicate keys too."
  - claim: known-credentials-are-hidden
    tier: test
    at: crates/ganzir-github-app/src/provider.rs::known_credentials_are_hidden_whatever_rule_the_application_chose
    asserts: "The JWT and the token of the request being reported, and a cached token, are missing from every error and from the data it holds, whether GitHub repeats them in its message, in a grant or in a redirect's message, with the ready-made rule, the application's own rule and no rule."
  - claim: the-rule-covers-every-error
    tier: test
    at: crates/ganzir-github-app/src/provider.rs::the_applications_rule_runs_over_every_error
    asserts: "A name the application's rule hides is missing from every kind of error, from a mint, a limited source and a startup check, in Display and in Debug."
  - claim: nothing-else-is-hidden
    tier: test
    at: crates/ganzir-github-app/src/provider.rs::what_else_is_hidden_is_the_applications_choice
    asserts: "Text shaped like a GitHub token that the library never handled is hidden by the ready-made rule, and left alone with no rule."
  - claim: rules-run-in-order
    tier: test
    at: crates/ganzir-github-app/src/provider.rs::rules_run_in_the_order_they_were_added
    asserts: "With two rules, the second is given what the first returned."
  - claim: encrypted-connections-log-no-credential
    tier: test
    at: crates/ganzir-github-app/tests/logs.rs::no_log_of_an_encrypted_connection_holds_the_jwt_or_a_token
    asserts: "The same requests over TLS write neither a credential nor a name the rule hides to tracing or to the log crate at trace level, in plain text, in hexadecimal or as a list of bytes."
---

# Credentials stay out of output

## Scope

Covers the App's private key, the JWT the library signs with it for each request it makes as the App, and the tokens GitHub returns: in printed text, serialized data and error messages, and where the library sends the JWT. What the application does with a token's text is outside it.

## Decision

The key, a JWT and a token are each an opaque value. Printing one gives a placeholder, and serializing one doesn't compile. Nothing returns the text of the key, and it is never sent to GitHub: only a JWT signed with it is. The text of a token or a JWT comes out of one method, `expose`, so every place that could leak it can be found by searching for that name.

An application calls `InstallationToken::expose` to give a token to its GitHub client. It calls `Jwt::expose` only to send a request of its own as the App.

The library sends its requests through the HTTP client the application gives it, which can be the one its HTTP plugin uses. They go straight to the client and not through the plugin, because the answer to a mint holds a token and no Message may. The HTTP crates follow no redirect and don't look for a login in what a server sends, so the library looks for its own logins in what comes back. What the Reqwest client of `ganzir-http-client-tokio` and the libraries under it write to `tracing` and `log` holds no credential, and no path, so no repository's name either, over plain and encrypted connections.

The library sends the JWT only to the API address the application gave it. It follows no redirect: one is an answer like any other, and nothing is sent to the address it names. GitHub redirects a request that names a renamed repository, and the [startup check](startup-checks-report.md) then says that the repository moved.

GitHub's answer to a mint holds the new token as plain text, so the application can't ask for that answer. It gets the token or an error.

Errors can go into a log as they are, as far as the application has [said what is secret](../../../../../docs/plugins/design-basis/product/plugins-hide-what-they-are-told.md). An error that reports GitHub's refusal quotes only the `message` field of GitHub's answer. These are hidden in every error, including one for a connection that failed:

- **The credentials the library has in hand.** These are the JWT of the request being reported, the tokens in GitHub's answer to it, and every token still in the cache. The library finds them by their exact text. The JWT and the answer's own tokens are replaced where they stand, and a text that repeats a cached token is replaced whole.
- **Whatever the application's own hiding rule hides.** The application adds one with `AppAuth::with_hiding_rule`, and it runs over everything in an error that isn't the library's own wording, such as GitHub's message and the names of repositories. Several rules run in the order they were added.

A rule changes what is printed, and never what is true. An error or a finding holds what the rule can change as a `Hidden` value: it prints what the rule left, and code that acts on it gets the true value. Only the credentials above are missing from the data too.

When an error body contains a repeated JSON key, the diagnostic reports the repeated key without including the key or any of the body’s text. Hiding an echoed JWT preserves equality between JSON keys, including when one spelling uses Unicode escapes. If a key already uses the usual placeholder, the hiding rule chooses a different one for the JWT in keys.

The library guesses at nothing else. `redact_credentials` is a ready-made rule that the application can add. It replaces the whole text if it finds a credential of a shape GitHub uses: one of its token prefixes (`ghs_`, `ghp_`, `gho_`, `ghu_`, `ghr_`, `github_pat_`), the header or footer of a PEM private key, three dot-separated parts of which the first starts with `eyJ`, or a word of exactly 40 hexadecimal digits. Full stops around a word don't count.

`TokenSource::hide` hides every token still in the cache and then runs the rules, so the application can use it on what its own GitHub client reports. It doesn't recognise a fresh token, which is never cached, or one that has left the cache: the application reported it as rejected or called `forget_tokens`, or it was [too old to reuse](tokens-are-reused.md) when the provider was next asked for a token. `AppAuth::hide` applies the rules alone, since an `AppAuth` keeps no tokens. If signing the JWT fails, the error is one fixed sentence.

## Not promised

- Hiding a credential the library never handled, unless the application's rule does. The ready-made rule knows the shapes above and no others.
- Hiding a credential that comes back in another form, such as percent-encoded or with its case changed.
- Following a credential after the library has let go of it, such as recognising one that a service repeats later. That is the JWT of an earlier request, a fresh token the application was handed, or a token no longer in the cache. Following one belongs to whatever the application keeps its secrets in.
- Hiding a true value that the application takes out of a `Hidden` and prints itself.
- Catching a panic in the application's rule. Whatever was reporting the error panics too.
- That a message survives the ready-made rule. A commit id has 40 hexadecimal digits too, so a message that quotes one is replaced whole.
- Redacted answers. `HttpAnswer` hides its body when printed, but its `body` field is what GitHub sent, without the JWT.
- What an HTTP client that the application wrote logs, or where it sends what it is given. The library can't see either. The same goes for Reqwest over HTTP/2, which `ganzir-http-client-tokio` doesn't turn on.
- Anything about text the application takes from `expose`. Whoever has a JWT can act as the App until it expires, about nine minutes after it was signed.
- Anything about the key before it reaches `AppKey::from_pem`.
- That the key leaves memory. The text passed in is wiped once parsed, but the parsed key stays for as long as the provider does.

## Stability

A release may not make any of the three printable or serializable, add a way to read the key, return GitHub's answer to a mint, or quote more of it in an error. Nor may the library send the JWT to another host, or an error skip the application's rule. The ready-made rule may learn new shapes in any release, and the library never applies it by itself.

## Rejected

- **Look for credentials by their shape in every application.** It misses a shape it doesn't know, replaces messages that only quote a commit, and leaves the application no say.
- **Have the ready-made rule replace only the credential within a message.** A shape match can be wrong about where a credential ends, and the rest of it would be printed.
- **Send the requests through the HTTP plugin.** GitHub's answer to a mint would be a Message, which every plugin can see and a recording can keep.
- **Give the library a client of its own.** An application would set up two, with two sets of certificates and proxies and two places where a login could leak.
- **Follow a redirect on GitHub's own address.** It would save an operator one edit after a rename, and leave the application using a name that's no longer the repository's.
- **Keep the JWT's text inside the library.** An application couldn't then make a request as the App that the library doesn't offer.
- **Leave out GitHub's message altogether.** It is often the only thing that says which permission is missing.

## Test

Could a change put the key, a JWT or a token into text the application prints, serializes or reports as an error, without the application calling `expose` or writing its own HTTP client? Or could the library send the JWT to another host? Yes to either fails.

## Cases

- Pass — GitHub starts using a new token prefix. The tokens the library mints stay hidden with no change, and a release adds the prefix to the ready-made rule.
- Fail — To help with debugging, a change adds GitHub's whole answer to the error for a mint that didn't parse. That answer holds the token.

## Evidence

- **Key and JWT never print** (test). Debug of the key, and Debug and Display of a JWT, print a placeholder. [Source](../../../src/key.rs)
- **Token never prints** (test). Debug and Display of a token print a placeholder, and only expose returns its text. [Source](../../../src/token.rs)
- **Key cannot be serialized** (compiler). The compile_fail doctest that asks for a serializable AppKey is rejected. [Source](../../../src/key.rs)
- **JWT cannot be serialized** (compiler). The compile_fail doctest that asks for a serializable Jwt is rejected. [Source](../../../src/key.rs)
- **Token cannot be serialized** (compiler). The compile_fail doctest that asks for a serializable InstallationToken is rejected. [Source](../../../src/token.rs)
- **Bad key is not quoted** (test). Text that isn't an RSA key gives one fixed message that quotes none of it. [Source](../../../src/key.rs)
- **Unreadable token is not quoted** (test). When GitHub's answer to a mint doesn't parse, the error holds no token, JWT or line of the key. [Source](../../../src/provider.rs)
- **Ready made rule hides echoed credentials** (test). With the ready-made rule, a token, the JWT and the key, each echoed in GitHub's error message, are missing from the errors of both kinds of mint and from Debug of the answer. [Source](../../../src/provider.rs)
- **Only the message is quoted** (test). An error body without a message field is never quoted, and a value the body also gives in a token field is removed from the message. [Source](../../../src/hiding.rs)
- **Startup errors are redacted** (test). Startup errors hold no JWT, though GitHub's message repeats one. [Source](../../../src/startup.rs)
- **Grant differences are redacted** (test). A token that GitHub returns as a repository's name is removed from the error that lists the differences. [Source](../../../src/provider.rs)
- **Every known shape is redacted** (test). Each token prefix, a key's header and footer, a three-part JWT and 40 hexadecimal digits are redacted, also with full stops straight after them. [Source](../../../../ganzir-github-permissions/src/lib.rs)
- **Signing failure has a fixed message** (test). A key that can't sign gives one fixed sentence, with none of the signing library's text. [Source](../../../src/key.rs)
- **Mint answers stay inside** (compiler). The compile_fail doctest that sends a mint through AppAuth::post from outside the library is rejected. [Source](../../../src/provider.rs)
- **JWT header is marked** (test). The header that carries the JWT reaches the application's client marked sensitive, and Debug of it and of the request holds no part of the JWT. [Source](../../../src/send.rs)
- **Shared client logs no secret** (test). With all tracing output captured at trace level, the shared Reqwest client logs no token, no part of a JWT, and no owner or name that the application's rule hides: for a mint that works, one that GitHub fails, one cut off partway, a read that works, one redirected on the API's address and one redirected elsewhere. [Source](../../../tests/logs.rs)
- **A redirected read goes nowhere** (test). Whichever redirect status GitHub answers the installation check with, to its own host or another, the address it names gets no request. The error gives the status and holds no part of the JWT, though the answer repeats it. [Source](../../../tests/redirects.rs)
- **A redirected mint goes nowhere** (test). The same holds for both kinds of mint: each fails with the redirect's status after one request. [Source](../../../tests/redirects.rs)
- **One deadline for the whole answer** (test). An answer that starts after 50 seconds and takes 50 more to end fails at 90 seconds with the error that names the deadline, for a read and a mint, redirected or not. [Source](../../../src/send.rs)
- **A path cannot change the host** (test). A path that would change the host once it is joined to the base URL, and a base URL that isn't valid, are errors with nothing sent. [Source](../../../src/send.rs)
- **An echoed JWT is removed** (test). The JWT is missing from an answer that repeats it, whatever its status. The answer otherwise keeps all that GitHub sent, duplicate keys too. [Source](../../../src/send.rs)
- **Known credentials are hidden** (test). The JWT and the token of the request being reported, and a cached token, are missing from every error and from the data it holds, whether GitHub repeats them in its message, in a grant or in a redirect's message, with the ready-made rule, the application's own rule and no rule. [Source](../../../src/provider.rs)
- **The rule covers every error** (test). A name the application's rule hides is missing from every kind of error, from a mint, a limited source and a startup check, in Display and in Debug. [Source](../../../src/provider.rs)
- **Nothing else is hidden** (test). Text shaped like a GitHub token that the library never handled is hidden by the ready-made rule, and left alone with no rule. [Source](../../../src/provider.rs)
- **Rules run in order** (test). With two rules, the second is given what the first returned. [Source](../../../src/provider.rs)
- **Encrypted connections log no credential** (test). The same requests over TLS write neither a credential nor a name the rule hides to tracing or to the log crate at trace level, in plain text, in hexadecimal or as a list of bytes. [Source](../../../tests/logs.rs)
