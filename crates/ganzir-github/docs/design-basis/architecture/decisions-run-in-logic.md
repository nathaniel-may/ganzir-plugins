---
kind: architecture
parents: [decisions-in-logic]
related: []
evidence:
  - claim: the-same-wait-in-simulation
    tier: test
    at: crates/ganzir-github-sim/tests/checks/waits.rs::a_check_that_finishes_between_two_looks_is_found_by_the_next
    asserts: "The real WaitForChecks logic follows the simulated clock and accepts a later complete read."
  - claim: repeated-json-keys-are-refused
    tier: test
    at: crates/ganzir-github-sim/tests/operations/main.rs::a_repeated_json_key_fails_a_simulated_read_and_discards_refusal_text
    asserts: "Logic refuses a successful reply with a repeated JSON key and discards the diagnostic in a refusal with a repeated key."
---

# Decisions run in pure logic

## Scope

HTTP operation steps, check waits and bundle push decisions.

## Decision

`ganzir-github` combines typed operations with the shared HTTP and time plugins.
`ganzir-github-pull-requests` provides pure operation steps and a pure wait plugin.
It has no adapter of its own. The same operation and wait code runs in
simulation and on Tokio. `ganzir-github-tokio` supplies logins to
`ganzir-http-client-tokio`. Bundle pushes need a separate git effect, so the
`ganzir-github-push` logic has its own sim and Tokio adapters. The runtime adapter
reports the git process, local inspection and network results to the logic.

The GitHub logic decodes JSON response bodies before dispatching operation
steps. A repeated object key anywhere makes a successful response unreadable.
A read reports `Failure::RepeatedJsonKey`. A dispatched write whose reply
contains a repeated key follows the same observation path as an unreadable
reply. When the HTTP status carries a refusal, any diagnostic from the body
is replaced with a repeated-key message.

## Rejected

- Put the rules for retrying checks or settling writes in the transport.
  Simulation would have to duplicate the rules to exercise them.
- Add a pull-request-specific HTTP adapter. The existing HTTP plugin already
  supplies the needed exchange and the time plugin supplies timers.

## Test

Can simulation run the code that decides what check read or observation to
send and what Response to deliver?

## Cases

- Pass — A simulated rate limit goes through the same check-wait decision
  as the real HTTP adapter's response.
- Fail — The runtime adapter silently resends an ambiguous mutation.

## Evidence

- **The same wait in simulation** (test). The real wait logic accepts a
  later complete read. [Source](../../../../ganzir-github-sim/tests/checks/waits.rs)
- **Repeated JSON keys are refused** (test). A successful reply with a repeated JSON key fails a read, and a refusal with a repeated key supplies no GitHub diagnostic. [Source](../../../../ganzir-github-sim/tests/operations/main.rs)
