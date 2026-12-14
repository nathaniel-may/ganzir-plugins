---
kind: product
parents: [ganzir-http-client/anything-http-can-say, my-application-can-look-after-itself]
related: [ganzir-http-client/the-answer-says-what-is-known, ganzir-http-client/a-sent-change-is-waited-for, ganzir-http-client/the-client-is-the-applications]
evidence:
  - claim: the-sum-of-all-steps-is-limited
    tier: test
    at: crates/ganzir-http-client-sim/tests/http.rs::answers_preserve_status_and_delivery_certainty
    asserts: "A login, an answer or a body that takes longer than the Request allows ends it at its limit, each with its own answer."
  - claim: a-large-body-is-refused
    tier: test
    at: crates/ganzir-http-client-sim/tests/http.rs::answers_preserve_status_and_delivery_certainty
    asserts: "A body one byte over the limit gives BodyUnreadable with TooLarge, and keeps the status."
  - claim: reading-stops-at-the-limit
    tier: test
    at: crates/ganzir-http-client-tokio/src/lib.rs::Incoming::read_body
    asserts: "The doctest reads a body of 5 bytes with a limit of 5, and is refused one with a limit of 4."
  - claim: real-sockets-keep-the-limits
    tier: test
    at: crates/ganzir-http-client-tokio/tests/http.rs::real_requests_preserve_certainty_limits_and_hide_wire_data
    asserts: "Over a local socket, a body over the limit and one that stalls for a second are both ended, with their status."
  - claim: a-requests-own-limit-wins
    tier: test
    at: crates/ganzir-http-client/src/messages.rs::Settings
    asserts: "In the doctest, a Request that sets no limit gets those in Settings, one that sets a lower or a higher limit gets its own, and one that sets only its time limit keeps the body limit in Settings."
  - claim: it-wins-in-simulation
    tier: test
    at: crates/ganzir-http-client-sim/tests/http.rs::a_requests_own_limits_win_over_the_settings
    asserts: "In simulation, a Request that raises either limit is answered where Settings would have cut it off, one that lowers either is cut off where Settings would have answered it, and limits of u64::MAX milliseconds and usize::MAX bytes are answered."
  - claim: a-higher-limit-wins-on-tokio
    tier: test
    at: crates/ganzir-http-client-tokio/tests/limits.rs::a_request_can_raise_either_limit_above_the_settings
    asserts: "On Tokio, a Request that raises its time limit or its body limit above Settings is answered where Settings would have cut it off."
  - claim: a-lower-limit-wins-on-tokio
    tier: test
    at: crates/ganzir-http-client-tokio/tests/limits.rs::a_request_can_lower_either_limit_below_the_settings
    asserts: "On Tokio, a Request that lowers its time limit or its body limit below Settings is cut off where Settings would have answered it."
  - claim: the-largest-limits-are-safe
    tier: test
    at: crates/ganzir-http-client-tokio/tests/limits.rs::the_largest_limits_neither_overflow_nor_panic
    asserts: "On Tokio, a Request with limits of u64::MAX milliseconds and usize::MAX bytes is answered, with no overflow and no panic."
  - claim: connections-are-not-limited
    tier: none
    asserts: "Nothing limits how many Requests are under way at once. Each can hold a body of up to the limit in memory."
---

# Every Request has a time limit and a size limit

## Scope

Covers how long a Request can take and how much of an answer is kept.

## Decision

Every Request is answered within its time limit. The limit covers everything: completing the login, waiting for a connection, sending, and reading the body. An answer's body is read up to a size limit, and one that is larger is given up.

Both limits are the application's. `Settings` holds the plugin's default for each limit, for a Request that leaves it unset. A Request can set either limit for itself, higher or lower, and its own wins. The defaults are 24 seconds and 1 MiB.

A change that was sent is [waited for](a-sent-change-is-waited-for.md) when the application stops, for as long as its limit allows. The runtime has a limit of its own for stopping, and stops waiting when it is reached. So an application that gives a change a longer limit than that has to raise the runtime's limit with it.

Reaching a limit is an answer that code can match on, and it says what is known: whether the request was sent, and the status if there was one.

## Not promised

- Part of a body. One that is too large or cut off is dropped, and only its status and headers are kept.
- A limit on headers, or on how many Requests are under way. The client can limit the first. The application decides how many Requests it makes.
- That a limit ends what the service is doing.
- That a login or a client that blocks the thread it runs on is cut off. Both have to wait without blocking.

## Stability

A release may not wait for a Request without a limit, or give a Request any limit but the one it set. Any release may change the defaults.

## Rejected

- **No limit unless one is set.** A server that stops answering would leave the application waiting, and nothing in its code would find out.
- **A separate limit for each step.** The application would have to add them up to know how long an answer can take.
- **Make the settings a ceiling.** An application with one slow endpoint would have to raise the limit for everything and lower it again everywhere else. One that wants a ceiling can keep it where it builds its Requests.

## Test

Can a Request go without an answer, or an answer fill the memory, without the application having chosen it? Does a Request that sets a limit get another one? Yes to any fails.

## Cases

- Pass — An application downloads maps of up to 30 MiB. It raises the limit on the Requests that fetch a map, and every other Request keeps the default.
- Fail — A change caps a Request's limit at the one in `Settings`, so an export that asks for ten minutes gets 24 seconds, and nothing says so.
- Fail — A change starts the clock when the request is sent, so a login that never finishes keeps the Request open forever.

## Evidence

- **The sum of all steps is limited** (test). A login, an answer or a body that takes longer than the Request allows ends it at its limit, each with its own answer. [Source](../../../../ganzir-http-client-sim/tests/http.rs)
- **A large body is refused** (test). A body one byte over the limit gives BodyUnreadable with TooLarge, and keeps the status. [Source](../../../../ganzir-http-client-sim/tests/http.rs)
- **Reading stops at the limit** (test). The doctest reads a body of 5 bytes with a limit of 5, and is refused one with a limit of 4. [Source](../../../../ganzir-http-client-tokio/src/lib.rs)
- **Real sockets keep the limits** (test). Over a local socket, a body over the limit and one that stalls for a second are both ended, with their status. [Source](../../../../ganzir-http-client-tokio/tests/http.rs)
- **A request's own limit wins** (test). In the doctest, a Request that sets no limit gets those in Settings, one that sets a lower or a higher limit gets its own, and one that sets only its time limit keeps the body limit in Settings. [Source](../../../src/messages.rs)
- **It wins in simulation** (test). In simulation, a Request that raises either limit is answered where Settings would have cut it off, one that lowers either is cut off where Settings would have answered it, and limits of u64::MAX milliseconds and usize::MAX bytes are answered. [Source](../../../../ganzir-http-client-sim/tests/http.rs)
- **A higher limit wins on Tokio** (test). On Tokio, a Request that raises its time limit or its body limit above Settings is answered where Settings would have cut it off. [Source](../../../../ganzir-http-client-tokio/tests/limits.rs)
- **A lower limit wins on Tokio** (test). On Tokio, a Request that lowers its time limit or its body limit below Settings is cut off where Settings would have answered it. [Source](../../../../ganzir-http-client-tokio/tests/limits.rs)
- **The largest limits are safe** (test). On Tokio, a Request with limits of u64::MAX milliseconds and usize::MAX bytes is answered, with no overflow and no panic. [Source](../../../../ganzir-http-client-tokio/tests/limits.rs)
- **Connections are not limited** (none). Nothing limits how many Requests are under way at once. Each can hold a body of up to the limit in memory.
