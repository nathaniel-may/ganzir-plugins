---
kind: product
parents: [ganzir-github-app/only-the-access-it-needs]
related: [ganzir-github-app/operations-declare-their-access, ganzir-github-app/fresh-tokens-are-checked, more-access-than-was-given, plugins-hide-what-they-are-told]
evidence:
  - claim: reused-while-enough-time-remains
    tier: test
    at: crates/ganzir-github-app/src/provider.rs::a_second_call_within_validity_does_not_mint
    asserts: "With 301 seconds left, the same token is returned and nothing is minted, though the set is written in another order."
  - claim: replaced-near-expiry
    tier: test
    at: crates/ganzir-github-app/src/provider.rs::a_token_with_under_five_minutes_left_is_minted_again
    asserts: "With 299 seconds left, a new token is minted."
  - claim: old-tokens-are-dropped
    tier: test
    at: crates/ganzir-github-app/src/provider.rs::an_old_token_is_dropped_when_any_other_is_asked_for
    asserts: "With 299 seconds left on two tokens that only the provider holds, asking for a different token, reusable or fresh, drops both. One the application still holds keeps its text."
  - claim: dropped-at-five-minutes
    tier: test
    at: crates/ganzir-github-app/src/provider.rs::a_token_is_kept_until_exactly_five_minutes_are_left
    asserts: "With 301 seconds left, a token outlasts a request for another and is reused. With 300 seconds left, the next request for another drops it."
  - claim: a-dropped-token-stays-dropped
    tier: test
    at: crates/ganzir-github-app/src/provider.rs::a_clock_set_forward_and_back_never_brings_a_dropped_token_back
    asserts: "A token dropped while the clock was set forward is not returned once the clock is set back."
  - claim: the-margin-holds-after-a-clock-set-back
    tier: test
    at: crates/ganzir-github-app/src/provider.rs::a_token_reused_under_a_clock_set_back_is_dropped_at_its_margin
    asserts: "A token reused while the clock was set back is replaced once the clock shows 300 seconds left."
  - claim: never-shared-between-grants
    tier: test
    at: crates/ganzir-github-app/src/provider.rs::each_repo_and_access_is_its_own_cache_entry
    asserts: "Two repositories, and two permission sets on one of them, each get their own token."
  - claim: rejected-token-is-dropped
    tier: test
    at: crates/ganzir-github-app/src/provider.rs::a_401_drops_the_entry_so_the_next_call_mints
    asserts: "After a rejection the next request mints, and a late rejection of the old token leaves the new one in place."
  - claim: simultaneous-requests-mint-once
    tier: test
    at: crates/ganzir-github-app/src/provider.rs::two_concurrent_calls_for_one_key_mint_once
    asserts: "Two requests for one grant at the same time get the same token from a single mint."
  - claim: all-tokens-can-be-forgotten
    tier: test
    at: crates/ganzir-github-app/src/provider.rs::after_forget_tokens_the_next_token_for_a_cached_key_mints_again
    asserts: "After forget_tokens, the next request for each grant mints a new token."
---

# Tokens are reused until they near expiry

## Scope

Covers tokens from `TokenSource::token`, for operations inside the application. [Fresh tokens](fresh-tokens-are-checked.md) are never reused.

## Decision

Giving each action its own access costs one mint for each repository and permission set, and not one for each action. A token is returned again for the same repository and set while more than five minutes of it remain, and is never returned for any other. So an operation can ask for its token every time it runs, and holds one only as long as it needs it.

A token too old to reuse is dropped the next time the provider is asked for any token, reusable or fresh. Dropping it changes nothing for an operation that still holds it.

Two requests for the same grant at the same time share one mint.

The library doesn't see the calls made with a token. When GitHub answers one with a 401, the application calls `rejected` with that token, and the next request mints a new one. Reporting an old token late does no harm to its replacement. The library never repeats the call that failed, because only the application knows whether that is safe. `forget_tokens` drops every token at once.

## Not promised

- That a returned token still works. GitHub may have ended it early, and the five minutes are counted on the local clock.
- That a token outlasts an operation that takes more than five minutes.
- That an old token leaves memory by itself. A provider that nobody asks keeps it, and it stops working within five minutes.
- That dropping a token ends it. GitHub accepts it until it expires.
- That mints run side by side. Requests that need a mint take turns, even for different repositories.
- Tokens that survive a restart. They are held only in memory.

## Stability

A release may not return a token for a repository or set other than the one it was minted for, or repeat a call the application made. Any release may change how much time must remain.

## Rejected

- **Return any token that already covers the request.** A read-only action could then get a token that can write.
- **Mint for every operation.** Each would wait for GitHub, which would push applications towards one wide token.
- **Drop old tokens on a timer.** The library would need a task of its own inside whatever the application runs on, to remove a token that stops working within five minutes anyway.
- **Watch the application's calls for a 401.** The library would have to own the application's GitHub client.

## Test

Can an operation get a token minted for another grant, or keep getting one the application reported as rejected? Either "yes" fails.

## Cases

- Pass — An application checks twenty pull requests in one repository with a read-only set. It asks for a token twenty times, and GitHub is asked for one.
- Fail — A change looks for any cached token on the repository that allows at least what was asked, so the action that reads issues is given the token of the one that merges.

## Evidence

- **Reused while enough time remains** (test). With 301 seconds left, the same token is returned and nothing is minted, though the set is written in another order. [Source](../../../src/provider.rs)
- **Replaced near expiry** (test). With 299 seconds left, a new token is minted. [Source](../../../src/provider.rs)
- **Old tokens are dropped** (test). With 299 seconds left on two tokens that only the provider holds, asking for a different token, reusable or fresh, drops both. One the application still holds keeps its text. [Source](../../../src/provider.rs)
- **Dropped at five minutes** (test). With 301 seconds left, a token outlasts a request for another and is reused. With 300 seconds left, the next request for another drops it. [Source](../../../src/provider.rs)
- **A dropped token stays dropped** (test). A token dropped while the clock was set forward is not returned once the clock is set back. [Source](../../../src/provider.rs)
- **The margin holds after a clock set back** (test). A token reused while the clock was set back is replaced once the clock shows 300 seconds left. [Source](../../../src/provider.rs)
- **Never shared between grants** (test). Two repositories, and two permission sets on one of them, each get their own token. [Source](../../../src/provider.rs)
- **Rejected token is dropped** (test). After a rejection the next request mints, and a late rejection of the old token leaves the new one in place. [Source](../../../src/provider.rs)
- **Simultaneous requests mint once** (test). Two requests for one grant at the same time get the same token from a single mint. [Source](../../../src/provider.rs)
- **All tokens can be forgotten** (test). After forget_tokens, the next request for each grant mints a new token. [Source](../../../src/provider.rs)
