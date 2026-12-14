---
kind: product
parents: [ganzir-http-client/act-on-a-dropped-connection, my-application-can-look-after-itself]
related: [ganzir-http-client/the-answer-says-what-is-known, ganzir-http-client/every-request-has-limits, ganzir-http-client/one-permit-decides-what-was-sent, a-false-answer]
evidence:
  - claim: the-outcome-depends-on-sending
    tier: test
    at: crates/ganzir-http-client-sim/tests/http.rs::cancellation_and_stopping_track_dispatch
    asserts: "A read that is canceled, or that is under way when the application stops, is stopped whether or not it was sent. A POST is stopped only if it has not been sent, and is otherwise answered, under every seed."
  - claim: stopping-waits-for-a-change
    tier: test
    at: crates/ganzir-http-client-sim/tests/http.rs::cancellation_and_stopping_track_dispatch
    asserts: "An application that stops 1 ms after sending a POST ends when the answer arrives, at 20 ms, and serves a read asked for in between."
  - claim: a-change-waiting-its-turn-is-stopped
    tier: test
    at: crates/ganzir-http-client-tokio/tests/http.rs::a_write_waiting_for_client_capacity_can_be_stopped
    asserts: "On Tokio, a POST that is still waiting for its client has not been sent, and is stopped when it is canceled."
  - claim: canceling-on-tokio-comes-too-late
    tier: test
    at: crates/ganzir-http-client-tokio/src/lib.rs::Dispatch
    asserts: "In the doctest, a POST is canceled after its client took the permit to send. It is not answered as stopped, and gets its answer when its time is up."
---

# A change that was sent is waited for

## Scope

Covers a Request that is canceled, and one that is under way when the application stops.

## Decision

A read can be given up at any time, because nothing depends on it. A change can be given up only before it is sent. After that the plugin keeps waiting, until the answer comes or the Request's time is up, and the application gets that answer.

So when a change is answered `Canceled::Stopped`, it was never sent.

Stopping works the same way. The plugin holds the application open for the changes that were sent, ends the reads, and still serves a Request that another plugin makes while it finishes its work.

The plugin takes `GET`, `HEAD`, `OPTIONS` and `TRACE` for reads and everything else for a change. `with_mutation` says otherwise for one Request, such as a search that is sent as a `POST`.

## Not promised

- That the application stops at once. One change can hold it for as long as the Request's limit.
- That it waits longer than the runtime allows. Ganzir's Tokio runtime stops waiting after 25 seconds unless it is told otherwise, and the default limit of 24 seconds fits inside that. An application that raises one raises the other.
- That a service honours the difference. One that changes something on a `GET` has that change given up like a read, unless the application says it is a change.

## Stability

A release may not answer `Stopped` for a change that may have been sent, or end a change early because the application is stopping.

## Rejected

- **Give up everything on cancel.** The application would be told that a booking was stopped when it had gone through.
- **Refuse new Requests while stopping.** Another plugin may need one to finish cleanly, such as signing out.

## Test

Can an application be told that a change was stopped when it may have been sent? Yes fails.

## Cases

- Pass — Someone closes the application just after pressing *Pay*. It waits three seconds for the answer, records it and stops.
- Fail — A change makes stopping faster by ending every open connection, and answers each Request `Stopped`.

## Evidence

- **The outcome depends on sending** (test). A read that is canceled, or that is under way when the application stops, is stopped whether or not it was sent. A POST is stopped only if it has not been sent, and is otherwise answered, under every seed. [Source](../../../../ganzir-http-client-sim/tests/http.rs)
- **Stopping waits for a change** (test). An application that stops 1 ms after sending a POST ends when the answer arrives, at 20 ms, and serves a read asked for in between. [Source](../../../../ganzir-http-client-sim/tests/http.rs)
- **A change waiting its turn is stopped** (test). On Tokio, a POST that is still waiting for its client has not been sent, and is stopped when it is canceled. [Source](../../../../ganzir-http-client-tokio/tests/http.rs)
- **Canceling on tokio comes too late** (test). In the doctest, a POST is canceled after its client took the permit to send. It is not answered as stopped, and gets its answer when its time is up. [Source](../../../../ganzir-http-client-tokio/src/lib.rs)
