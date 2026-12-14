---
kind: product
parents: [my-application-can-look-after-itself]
related: [a-secret-gets-out, a-false-answer, ganzir-github-app/tokens-are-reused]
evidence:
  - claim: logins-are-hidden-whatever-the-rule
    tier: test
    at: crates/ganzir-github-app/src/provider.rs::known_credentials_are_hidden_whatever_rule_the_application_chose
    asserts: "With a ready-made rule, the application's own rule and no rule, no error holds the JWT or the token of the request it reports, or a token the plugin keeps for reuse, though GitHub repeats them."
  - claim: the-rule-covers-every-error
    tier: test
    at: crates/ganzir-github-app/src/provider.rs::the_applications_rule_runs_over_every_error
    asserts: "A name the application's rule hides is missing from every kind of error the plugin reports, in Display and in Debug."
  - claim: nothing-is-guessed
    tier: test
    at: crates/ganzir-github-app/src/provider.rs::what_else_is_hidden_is_the_applications_choice
    asserts: "With no rule, text that looks like a GitHub token the plugin never handled is reported as it came."
  - claim: hiding-changes-no-data
    tier: test
    at: crates/ganzir-github-app/src/hiding.rs::a_hidden_value_prints_what_the_rule_left_and_is_still_the_true_one
    asserts: "A value whose rule gives every text one name prints that name, and still reads, compares and orders as the true value."
  - claim: a-redirect-sends-nothing
    tier: test
    at: crates/ganzir-github-app/tests/redirects.rs::a_redirected_read_sends_nothing_to_the_address_it_names
    asserts: "Whichever redirect status GitHub answers with, the address it names receives no request, and so no login."
  - claim: a-rejected-token-is-dropped
    tier: test
    at: crates/ganzir-github-app/src/provider.rs::a_401_drops_the_entry_so_the_next_call_mints
    asserts: "After the application reports a token as rejected, the next request for the same access mints another."
  - claim: an-old-token-is-replaced
    tier: test
    at: crates/ganzir-github-app/src/provider.rs::a_token_with_under_five_minutes_left_is_minted_again
    asserts: "With 299 seconds left, a kept token is not returned, and a new one is minted."
  - claim: an-old-token-is-dropped
    tier: test
    at: crates/ganzir-github-app/src/provider.rs::an_old_token_is_dropped_when_any_other_is_asked_for
    asserts: "Once kept tokens are too old to reuse, asking for a different token, reusable or fresh, leaves the plugin holding none of them."
  - claim: the-http-client-logs-no-secret
    tier: test
    at: crates/ganzir-github-app/tests/logs.rs::no_log_of_an_encrypted_connection_holds_the_jwt_or_a_token
    asserts: "The shared Reqwest client, sending the GitHub App plugin's requests over TLS with everything captured at trace level, logs no login and no repository's owner or name that the application's rule hides."
  - claim: letting-go-is-unchecked
    tier: none
    asserts: "No test shows that ganzir-github-app lets go of a JWT when its request ends, or of a fresh token once the application has it. The code stores neither."
  - claim: messages-hold-no-login
    tier: test
    at: crates/ganzir-http-client-sim/tests/http.rs::recording_and_debug_omit_credentials_without_rewriting_server_data
    asserts: "With five shapes of login, each repeated by the server, no Message of ganzir-http-client prints or serializes one, and the application gets what the server sent as it came."
  - claim: logs-hold-no-login
    tier: test
    at: crates/ganzir-http-client-tokio/tests/transport.rs::http_and_https_transport_diagnostics_do_not_expose_logins
    asserts: "At trace level, the bundled client of ganzir-http-client logs no header, query or path that a login added, over HTTP and HTTPS."
  - claim: push-messages-hold-no-login
    tier: test
    at: crates/ganzir-github-push-tokio/tests/pushes/private.rs::the_token_is_in_no_log_message_argument_or_file
    asserts: "With the server repeating the token in its refusal, no Message of ganzir-github-push holds the token or the header that git sends it in, and nor do the logs, git's arguments or the files git writes."
  - claim: other-messages-are-unchecked
    tier: none
    asserts: "The tests of logins in Messages cover ganzir-http-client and ganzir-github-push-tokio. ganzir-github-app sends no Messages, and ganzir-suspend is given no login. No check would notice if that changed."
---

# Plugins expose a secret as little as they can, and never guess

## Scope

Covers every plugin: what it does with a login it was given, and everything it prints, records or reports. Where the application keeps its secrets, and what it writes itself, are outside it.

## Decision

The application keeps its secrets, and a plugin borrows a login to do its work. The plugin exposes it as little as it can: it never puts one in a Message, a log or a recording itself, sends one only where the work needs it, and keeps one only while it has a use for it.

What a service sends is the application's own data, and a plugin that hands it over does so as it came. A service can repeat a login in it, so the application should think before it logs or shows it.

What a plugin prints is its own, and holds no login that it has in hand. There are two ways to keep that, and a plugin uses the one that fits what it prints:

- **Show only what is known to be safe.** `ganzir-http-client` prints names, sizes and a status, and leaves out every value that a service sent, [without searching it](../../../../crates/ganzir-http-client/docs/design-basis/product/shows-only-what-is-safe.md).
- **Find its own logins and hide them.** `ganzir-github-app` quotes GitHub's message in its errors, because that often says which permission is missing. So it looks in that text for the logins it has in hand.

`ganzir-github-app` keeps two logins beyond one request: the App's key for as long as its provider exists, because every new token needs it, and a token to use again. A token too old to reuse is dropped the next time the provider is asked for any token.

An application says what else is secret with a hiding rule, which takes a text and returns what may be shown of it. The plugin hides that in everything it prints too.

A plugin that looks for a login finds it by its exact text, and never puts one that it doesn't send, such as a private key, into text. No plugin holds a list of credential formats, or hides anything for its looks. One can offer a service's formats as a ready-made rule the application can add.

Hiding changes what is shown, and never what is true. An error or a finding keeps the true value as data, without any login, and prints what the rule left of it. Code acts on what it asked about, and anyone can be shown the error unchecked, as far as the application has said what is secret.

## Not promised

- Hiding a secret nobody told the plugin about.
- That what a service sent is free of logins once the application takes it out and prints it. Nor is what follows from it, such as the full address that a redirect relative to the last one leads to.
- Hiding a login that comes back in another form, such as encoded or cut in half.
- Following a secret after the plugin has let go of it, such as recognising a login that a service repeats later. That belongs to whatever the application keeps its secrets in.
- Hiding a true value that the application takes out of an error and prints itself.
- That a hidden text stays readable. A rule can replace all of it.

## Stability

A release may not itself put a login in a Message, a log or a recording, send one somewhere the work doesn't need, or start keeping one that it lets go of today. Nor may it start printing a login it has in hand, change a true value or what a service sent in order to hide something, or skip the application's rule somewhere it ran before. It may not start hiding text for its looks without being asked. Any release may hide what it was told about in more places.

## Cost

An application with no hiding rule can print a secret that a service sent back and that the plugin never handled. Accepted because a plugin that guesses is wrong both ways: it misses what it doesn't recognise, and hides harmless text that the application needed.

## Rejected

- **Keep a list of credential formats in every plugin.** Each list would be out of date in its own way, and would look like a promise it can't keep.
- **Search everything a service sends, and take out the login.** It misses one that comes back encoded or cut short, and the application would trust the text all the same.
- **Leave hiding to the application's logging.** A plugin's error can also reach a screen, a file or another service.

## Test

Can a plugin itself put a login in a Message, a log or a recording, send one somewhere the work doesn't need it, or keep one with no use left for it? Can something the application told the plugin is secret appear in what the plugin prints, records or reports, is something hidden only for how it looks, or does hiding change what the application's code acts on? Yes to any fails.

## Cases

- Pass — A service repeats a key in the body of its error. The application gets the body as it came, and the plugin's log shows the status and the size.
- Pass — A shop's application gives a plugin a rule that hides its customers' names. They are missing from the error it shows when a request fails.
- Fail — A plugin signs in with a password, and keeps the password after it has the session it needed it for.
- Fail — An error holds a customer's shop under the name the rule gave every shop, and the application closes the wrong one.
- Fail — A plugin hides every long hexadecimal word by default, and the application can no longer show which version failed to install.

## Evidence

- **Logins are hidden whatever the rule** (test). No error holds the JWT or the token of the request it reports, or a token the plugin keeps for reuse, with a ready-made rule, the application's own rule and no rule. [Source](../../../../crates/ganzir-github-app/src/provider.rs)
- **The rule covers every error** (test). What the application's rule hides is missing from every kind of error. [Source](../../../../crates/ganzir-github-app/src/provider.rs)
- **Nothing is guessed** (test). With no rule, text that only looks like a token is reported as it came. [Source](../../../../crates/ganzir-github-app/src/provider.rs)
- **Hiding changes no data** (test). A value prints what the rule left, and code that reads it gets the true one. [Source](../../../../crates/ganzir-github-app/src/hiding.rs)
- **A redirect sends nothing** (test). The address a redirect names receives no request, and so no login. [Source](../../../../crates/ganzir-github-app/tests/redirects.rs)
- **A rejected token is dropped** (test). Once a token is reported as rejected, the next request mints another. [Source](../../../../crates/ganzir-github-app/src/provider.rs)
- **An old token is replaced** (test). A kept token with 299 seconds left is not returned, and a new one is minted. [Source](../../../../crates/ganzir-github-app/src/provider.rs)
- **An old token is dropped** (test). Once kept tokens are too old to reuse, asking for a different token, reusable or fresh, leaves the plugin holding none of them. [Source](../../../../crates/ganzir-github-app/src/provider.rs)
- **The HTTP client logs no secret** (test). The shared Reqwest client, sending the GitHub App plugin's requests, logs no login and no repository's owner or name that the rule hides. [Source](../../../../crates/ganzir-github-app/tests/logs.rs)
- **Letting go is unchecked** (none). No test shows that `ganzir-github-app` lets go of a JWT when its request ends, or of a fresh token once the application has it. The code stores neither.
- **Messages hold no login** (test). With five shapes of login, each repeated by the server, no Message of ganzir-http-client prints or serializes one, and the application gets what the server sent as it came. [Source](../../../../crates/ganzir-http-client-sim/tests/http.rs)
- **Logs hold no login** (test). At trace level, the bundled client of ganzir-http-client logs no header, query or path that a login added, over HTTP and HTTPS. [Source](../../../../crates/ganzir-http-client-tokio/tests/transport.rs)
- **Push messages hold no login** (test). With the server repeating the token in its refusal, no Message of ganzir-github-push holds the token or the header that git sends it in, and nor do the logs, git's arguments or the files git writes. [Source](../../../../crates/ganzir-github-push-tokio/tests/pushes/private.rs)
- **Other messages are unchecked** (none). The tests of logins in Messages cover ganzir-http-client and ganzir-github-push-tokio. ganzir-github-app sends no Messages, and ganzir-suspend is given no login. No check would notice if that changed.
