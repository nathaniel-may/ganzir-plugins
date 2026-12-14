---
kind: architecture
parents: [decisions-in-logic]
related: [ganzir-http-client/the-client-is-the-applications]
evidence:
  - claim: both-adapters-prepare-alike
    tier: test
    at: crates/ganzir-http-client-sim/tests/http.rs::empty_body_framing_preserves_explicit_headers_and_uses_the_sent_method
    asserts: "On the simulated network, an empty POST is sent with Content-Length: 0, which the shared rules add."
  - claim: the-tokio-adapter-does-too
    tier: test
    at: crates/ganzir-http-client-tokio/tests/http.rs::real_requests_preserve_certainty_limits_and_hide_wire_data
    asserts: "Over a local socket, an empty POST arrives with content-length: 0."
  - claim: each-run-is-repeatable
    tier: test
    at: crates/ganzir-http-client-sim/tests/http.rs::http_deterministic
    asserts: "The same seed gives the same run on the simulated network."
  - claim: the-no-std-build-is-unchecked
    tier: none
    asserts: "The crate is declared no_std. This repository's quality gate doesn't build it for a target without std, so it wouldn't notice a dependency that needs it."
---

# Both adapters share the rules of an exchange

## Scope

Covers where the plugin's rules for one exchange live: what makes a request valid, its limits, what a status means, and what a redirect leads to.

## Decision

The rules are in `ganzir-http-client`, in `Exchange` and `redirect_request`, and need no runtime. An adapter asks `Exchange` for the request to send, carries it out, and hands back what arrived. `Exchange` turns that into the answer. The simulated adapter and the Tokio adapter make the same calls, so what a test shows about a redirect or a limit on the simulated network holds for the rule that runs against a real one.

What is left in each adapter is time and the network: waiting, sending once, and knowing whether something was sent.

## Rejected

- **Let each adapter build its answers.** The two would drift apart, and the tests would be about the wrong one.
- **Split an exchange into Commands for each step.** The logic would have to hold the completed request between them, and a completed request holds the login.

## Test

Does an adapter decide something about an answer that the other one would have to copy? Yes fails.

## Cases

- Pass — A new rule for a redirect's method is written in `ganzir-http-client`, with a test on the simulated network.
- Fail — The Tokio adapter treats a 429 as a failure, and no simulated test can show it.

## Evidence

- **Both adapters prepare alike** (test). On the simulated network, an empty POST is sent with Content-Length: 0, which the shared rules add. [Source](../../../../ganzir-http-client-sim/tests/http.rs)
- **The tokio adapter does too** (test). Over a local socket, an empty POST arrives with content-length: 0. [Source](../../../../ganzir-http-client-tokio/tests/http.rs)
- **Each run is repeatable** (test). The same seed gives the same run on the simulated network. [Source](../../../../ganzir-http-client-sim/tests/http.rs)
- **The no std build is unchecked** (none). The crate is declared no_std. This repository's quality gate doesn't build it for a target without std, so it wouldn't notice a dependency that needs it.
