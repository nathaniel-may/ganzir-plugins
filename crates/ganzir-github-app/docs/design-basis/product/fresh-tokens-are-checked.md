---
kind: product
parents: [ganzir-github-app/act-without-leaking-the-key, ganzir-github-app/only-the-access-it-needs, my-application-can-look-after-itself]
related: [ganzir-github-app/credentials-stay-out-of-output, ganzir-github-app/operations-declare-their-access, ganzir-github-app/limits-refuse-first-and-only-narrow, ganzir-github-app/tokens-are-reused, more-access-than-was-given, a-false-answer]
evidence:
  - claim: checked-and-never-reused
    tier: test
    at: crates/ganzir-github-app/src/provider.rs::a_fresh_token_is_verified_and_never_cached
    asserts: "A token for two repositories is returned when the grant matches, whatever its order or letter case, and a second call mints another."
  - claim: every-difference-is-refused
    tier: test
    at: crates/ganzir-github-app/src/provider.rs::a_fresh_token_is_refused_with_every_grant_difference
    asserts: "An extra, a missing and a changed permission, and an extra and a missing repository, give no token and an error that lists them all."
  - claim: repeated-permission-is-refused
    tier: test
    at: crates/ganzir-github-app/src/provider.rs::a_fresh_grant_cannot_hide_an_elevated_permission_behind_a_duplicate
    asserts: "An answer that lists contents at write and then at read gives an error and no token."
  - claim: repeated-keys-in-ignored-data-are-refused
    tier: test
    at: crates/ganzir-github-app/src/provider.rs::a_grant_with_a_repeated_key_in_ignored_data_gives_no_token
    asserts: "A repeated key in a repository field the grant does not use gives an error and no token."
  - claim: nothing-sent-for-an-empty-or-foreign-scope
    tier: test
    at: crates/ganzir-github-app/src/provider.rs::a_fresh_token_for_another_owner_or_no_repos_sends_nothing
    asserts: "A request with no repositories, or with one under another account, fails without asking GitHub."
  - claim: limits-apply-to-every-repository
    tier: test
    at: crates/ganzir-github-app/src/provider.rs::a_limited_source_refuses_another_repo_permission_or_higher_level_before_minting
    asserts: "A limited source refuses a fresh token for two repositories when it allows only one of them."
  - claim: throttling-is-reported
    tier: test
    at: crates/ganzir-github-app/src/provider.rs::a_throttled_403_is_told_apart_from_a_refusal
    asserts: "A 403 gives an error that holds the status and says whether GitHub is throttling the App."
---

# Fresh tokens are checked

## Scope

Covers `mint_fresh`, for a token whose text leaves the application: one given to an agent, a child process or another machine.

## Decision

To let something outside the application act on GitHub, the application gives it a token and never the App's key. The token can do only what it was minted for, and [GitHub expires it after an hour](https://docs.github.com/en/apps/creating-github-apps/authenticating-with-a-github-app/generating-an-installation-access-token-for-a-github-app).

`mint_fresh` mints a new token each time, for one or more repositories, so the one who receives it gets the whole hour. It gets the same check as [every other token](operations-declare-their-access.md), here for all its repositories at once. Any difference, narrower or wider, gives an error that lists every difference, and no token. A request for no repositories is an error, because GitHub grants every repository the installation covers when none is named.

A repeated JSON key anywhere in a grant makes the answer unreadable and no token is returned.

When GitHub answers with an error, the application's own code can tell what to do: `FreshMintError::Http` holds the status and whether GitHub is throttling the App, and no answer at all gives `FreshMintError::Transport`.

The application takes the text with `expose` and passes it on. `expires_at` says when a new one will be needed.

## Not promised

- Narrowing or taking back a token. Once minted, its access is fixed until it expires, and this library doesn't revoke tokens.
- Any hold on the token once its text is handed over. Only GitHub's grant limits it, and whoever has the text can use it or pass it on.
- That a token GitHub granted wrongly is gone. The library drops it without revoking it.
- Renewal. The application mints another token and hands it over before the first one expires.

## Stability

A release may not return a fresh token whose reported grant differs from the request, or one returned before. The wording of the differences may change.

## Cost

Every hand-over waits for a request to GitHub.

## Rejected

- **Hand over a token the application already uses.** It could have only a few minutes left.
- **Accept a narrower grant.** The one who receives the token would find out halfway through its work.
- **Hand over the key and let the other side mint.** It could then act on every repository the App covers.

## Test

When a token leaves the application, has GitHub's report of its grant been found equal to what was asked? No fails.

## Cases

- Pass — An agent that reviews code in two repositories gets a token with `contents: read` on those two. When GitHub reports a third repository in the grant, the application gets an error and the agent isn't started.
- Fail — A change logs a warning when the grant is wider than the request, and returns the token anyway.

## Evidence

- **Checked and never reused** (test). A token for two repositories is returned when the grant matches, whatever its order or letter case, and a second call mints another. [Source](../../../src/provider.rs)
- **Every difference is refused** (test). An extra, a missing and a changed permission, and an extra and a missing repository, give no token and an error that lists them all. [Source](../../../src/provider.rs)
- **Repeated permission is refused** (test). An answer that lists contents at write and then at read gives an error and no token. [Source](../../../src/provider.rs)
- **Repeated keys in ignored data are refused** (test). A repeated key in an unused repository field gives an error and no token. [Source](../../../src/provider.rs)
- **Nothing sent for an empty or foreign scope** (test). A request with no repositories, or with one under another account, fails without asking GitHub. [Source](../../../src/provider.rs)
- **Limits apply to every repository** (test). A limited source refuses a fresh token for two repositories when it allows only one of them. [Source](../../../src/provider.rs)
- **Throttling is reported** (test). A 403 gives an error that holds the status and says whether GitHub is throttling the App. [Source](../../../src/provider.rs)
