---
kind: product
parents: [ganzir-http-client/logins-stay-out-of-logs, ganzir-http-client/anything-http-can-say, plugins-hide-what-they-are-told]
related: [ganzir-http-client/one-request-is-one-exchange, ganzir-http-client/logins-are-named-in-messages, ganzir-http-client/shows-only-what-is-safe, a-secret-gets-out]
evidence:
  - claim: nothing-secret-crosses-origins
    tier: test
    at: crates/ganzir-http-client-sim/tests/http.rs::cross_origin_requests_never_forward_the_login_or_credential_headers
    asserts: "When the scheme, the host or the port changes, the next Request has no login, no Authorization, Proxy-Authorization, Cookie, Cookie2, Host, Origin or Referer header, and no header marked sensitive, for each of the five statuses."
  - claim: the-body-stays-unless-asked
    tier: test
    at: crates/ganzir-http-client-sim/tests/http.rs::cross_origin_requests_never_forward_the_login_or_credential_headers
    asserts: "Across origins the body goes along only with RedirectBody::AnyOrigin, and never after a 303."
  - claim: methods-follow-http
    tier: test
    at: crates/ganzir-http-client-sim/tests/http.rs::redirect_methods_and_bodies_follow_http_rules
    asserts: "A 303 gives GET, or HEAD for a HEAD. A 301 or 302 turns POST into GET and leaves other methods alone. A 307 or 308 keeps the method and the body. A change to GET drops the body and the headers that describe it."
  - claim: the-login-signs-again
    tier: test
    at: crates/ganzir-http-client-sim/tests/http.rs::redirect_methods_and_bodies_follow_http_rules
    asserts: "On the same origin, a login that signs the address signs the new one for the second Request."
  - claim: a-changed-address-is-refused-elsewhere
    tier: test
    at: crates/ganzir-http-client-sim/tests/http.rs::redirect_targets_are_resolved_against_the_sent_address
    asserts: "When a login put a key in the query or the path, a redirect to another scheme, host or port gives AddressChanged and no Request."
  - claim: a-bad-location-is-refused
    tier: test
    at: crates/ganzir-http-client-sim/tests/http.rs::redirect_targets_are_resolved_against_the_sent_address
    asserts: "A Location that is missing, empty, malformed, holds a user name or names another scheme gives its own error and no Request."
  - claim: the-refusal-lasts-for-the-chain
    tier: test
    at: crates/ganzir-http-client-sim/tests/http.rs::login_address_changes_block_cross_origin_redirects_throughout_the_chain
    asserts: "With a login that puts a key in the path, and one that adds a key to the query only if it's missing, a redirect to another host gives AddressChanged after one and after three redirects on the same origin, though the login changed nothing in the last exchange."
  - claim: custom-headers-go-along
    tier: none
    asserts: "Nothing tells the application that it left a header with a key in it unmarked. Such a header goes to the new host."
---

# A redirect is followed by a new Request, which the application sends

## Scope

Covers `Response::redirect_request`, which builds the Request that follows a redirect. Whether to follow one is the application's choice, and the [method documentation](../../../src/redirect.rs) covers how to vet a destination.

## Decision

`redirect_request` turns a redirect into the next Request, and sends nothing. The application reads the address, decides whether it wants to go there, and sends the Request like any other.

The helper does what is the same for everyone:

- It resolves the `Location` against the address that was sent.
- It changes the method and drops the body as [HTTP says](https://www.rfc-editor.org/rfc/rfc9110.html#section-15.4).
- On the same scheme, host and port it keeps the login's name, so that the login is completed again for the new address.
- On any other it leaves out the login, the standard credential headers and every header marked sensitive. It leaves out the body too, unless the application passes `RedirectBody::AnyOrigin`.
- Once completing a login has changed an address, it refuses to build a Request for another scheme, host or port for the rest of that chain of redirects, because the new address may hold the login. A Request that the application builds itself starts a new chain.

What differs between applications stays with them: which addresses to trust, how many redirects to follow, and whether a change should be followed at all.

## Not promised

- That the new address is a good one. The server chose it, so the application should check the host before it follows.
- That a header the application added without marking it stays behind. Only `Header::sensitive` or a login says that it's secret.
- That the next Request's address holds no login. A server can copy a key from the query into its `Location`, and a relative one such as `?page=2` keeps the path that the login set. The plugin prints only the host of such an address, but `url()` returns all of it, and on the same host the login then adds its key again.
- That the refusal outlasts the chain. If the application builds a Request itself from an address that a server sent, the plugin doesn't know that the address may hold a key.
- A limit on how many redirects to follow.

## Stability

A release may not keep a login or a marked header when the scheme, host or port changes, or build a Request where it refuses one today because the login changed the address. It may leave out more headers.

## Rejected

- **Leave it all to the application.** Each would write the method table and the list of credential headers again, and the advisories show how that goes.
- **Drop every header the application added.** An `Accept` header is usually wanted at the new address, and the application can mark what isn't.
- **Offer a list of trusted hosts as a setting.** Comparing an address with a list is one line in the application, where it can also ask what the Request was for.

## Test

Can a login, or a header the application marked, be in a Request for another scheme, host or port? Does the helper send anything? Yes to either fails.

## Cases

- Pass — A photo service redirects a signed `GET` to a content network on another host. The next Request has no login and no signature.
- Fail — To save typing, a change treats `api.shop.example` and `shop.example` as one place, and the login goes to both.

## Evidence

- **Nothing secret crosses origins** (test). When the scheme, the host or the port changes, the next Request has no login, no Authorization, Proxy-Authorization, Cookie, Cookie2, Host, Origin or Referer header, and no header marked sensitive, for each of the five statuses. [Source](../../../../ganzir-http-client-sim/tests/http.rs)
- **The body stays unless asked** (test). Across origins the body goes along only with RedirectBody::AnyOrigin, and never after a 303. [Source](../../../../ganzir-http-client-sim/tests/http.rs)
- **Methods follow http** (test). A 303 gives GET, or HEAD for a HEAD. A 301 or 302 turns POST into GET and leaves other methods alone. A 307 or 308 keeps the method and the body. A change to GET drops the body and the headers that describe it. [Source](../../../../ganzir-http-client-sim/tests/http.rs)
- **The login signs again** (test). On the same origin, a login that signs the address signs the new one for the second Request. [Source](../../../../ganzir-http-client-sim/tests/http.rs)
- **A changed address is refused elsewhere** (test). When a login put a key in the query or the path, a redirect to another scheme, host or port gives AddressChanged and no Request. [Source](../../../../ganzir-http-client-sim/tests/http.rs)
- **A bad location is refused** (test). A Location that is missing, empty, malformed, holds a user name or names another scheme gives its own error and no Request. [Source](../../../../ganzir-http-client-sim/tests/http.rs)
- **The refusal lasts for the chain** (test). With a login that puts a key in the path, and one that adds a key to the query only if it's missing, a redirect to another host gives AddressChanged after one and after three redirects on the same origin, though the login changed nothing in the last exchange. [Source](../../../../ganzir-http-client-sim/tests/http.rs)
- **Custom headers go along** (none). Nothing tells the application that it left a header with a key in it unmarked. Such a header goes to the new host.
