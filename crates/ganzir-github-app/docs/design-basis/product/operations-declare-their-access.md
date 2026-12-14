---
kind: product
parents: [ganzir-github-app/only-the-access-it-needs, my-application-can-look-after-itself]
related: [ganzir-github-app/limits-refuse-first-and-only-narrow, ganzir-github-app/fresh-tokens-are-checked, ganzir-github-app/tokens-are-reused, ganzir-github-app/startup-checks-report, more-access-than-was-given, a-false-answer, ganzir-github/each-request-chooses-its-permissions]
evidence:
  - claim: repeated-permission-does-not-compile
    tier: compiler
    at: crates/ganzir-github-permissions/src/lib.rs::permissions
    asserts: "The compile_fail doctest that lists issues at both read and write is rejected."
  - claim: metadata-above-read-does-not-compile
    tier: compiler
    at: crates/ganzir-github-permissions/src/lib.rs::permissions
    asserts: "The compile_fail doctest that lists metadata at write is rejected."
  - claim: mint-asks-for-the-declared-set
    tier: test
    at: crates/ganzir-github-app/src/provider.rs::a_mint_sends_the_body_to_the_installation
    asserts: "A mint sends GitHub the request body for one repository and the declared set, and nothing else."
  - claim: request-names-one-repository
    tier: test
    at: crates/ganzir-github-app/src/provider.rs::mint_body
    asserts: "The doctest's body names one repository, the declared permission and metadata read."
  - claim: missing-permission-is-reported
    tier: test
    at: crates/ganzir-github-app/src/provider.rs::a_422_then_a_201_probe_fails_with_githubs_message
    asserts: "When the installation lacks a permission, the mint is refused with GitHub's own message."
  - claim: another-account-is-refused
    tier: test
    at: crates/ganzir-github-app/src/provider.rs::another_owner_is_not_installed_with_no_request
    asserts: "A repository under another account is refused without asking GitHub."
  - claim: different-grant-is-refused
    tier: test
    at: crates/ganzir-github-app/src/provider.rs::a_token_whose_grant_differs_is_refused_and_never_cached
    asserts: "A wider, extra or missing permission, and an extra or missing repository, each give MintError::Refused with the difference named, and the next request mints again."
  - claim: throttling-is-not-a-refusal
    tier: test
    at: crates/ganzir-github-app/src/provider.rs::a_throttled_403_is_told_apart_from_a_refusal
    asserts: "A 403 gives MintError::Failed when GitHub is throttling the App, and MintError::Refused when it isn't."
  - claim: new-permission-names-are-unchecked
    tier: none
    asserts: "Permission::new accepts any string, so a misspelled name compiles and surfaces only when GitHub refuses the mint."
---

# Operations declare their access

## Scope

Covers how an action says what access it needs, and what GitHub is then asked for. An action is anything the application does on GitHub with one token.

## Decision

Each operation declares the permission sets it may ask for next to its code. It selects one set from the Request fields and asks for a token with that set and one repository. Startup can enumerate the declared sets without constructing Requests. See [per-Request permission selection](../../../../ganzir-github/docs/design-basis/product/each-request-chooses-its-permissions.md). GitHub is asked for a token with those permissions on that repository and no more. `metadata: read` is always included, because GitHub gives it to every token.

The library then compares the grant GitHub reports with the request. If it is wider, narrower or for another repository, the operation gets no token. The error is `MintError::Refused`, which means that asking again won't help. `MintError::Failed` means that it might. A 403 from GitHub is a refusal, unless GitHub is throttling the App.

The set is written with `permissions!`. Listing a permission twice, or metadata above read, doesn't compile. The known permissions are constants, so misspelling one doesn't compile either. A permission GitHub adds later can be named with `Permission::new`. If the installation wasn't granted something in the set, the mint is refused and the error carries GitHub's message.

A provider serves one installation, which belongs to one account. A repository under any other account is refused without asking GitHub.

## Not promised

- The reason for a `MintError::Failed` as a value. It is text, for a deleted key and an outage alike. An application that needs to tell them apart calls `mint_fresh`, whose error holds GitHub's status: a 401 means that GitHub doesn't accept the key.
- Access finer than GitHub's permissions. [*Pull requests: write*](https://docs.github.com/en/rest/authentication/permissions-required-for-github-apps#repository-permissions-for-pull-requests) covers commenting, editing and closing. [*Contents: write*](https://docs.github.com/en/rest/authentication/permissions-required-for-github-apps#repository-permissions-for-contents) covers both merging and pushing.
- That the declared set is the smallest that works, or that the operation uses the token only for what it says. The library never sees the calls made with a token.
- That a token does only what GitHub reports. The check compares GitHub's own account of the grant with the request.
- Keeping a token away from public repositories. [Every App can read them](https://docs.github.com/en/apps/using-github-apps/installing-your-own-github-app).

## Stability

A release may not ask GitHub for more than the declared set and `metadata: read`, return a token whose reported grant differs from the request, or accept a set that lists a permission twice. Any release may add constants for GitHub's permissions.

## Rejected

- **One set for the whole application.** The action that reads what strangers write would hold the access of the one that merges.
- **Named roles such as reader or publisher.** The library would be deciding what a publisher may do, and applications differ on that.
- **Return a token with a wider grant and a warning.** The action that only reads could then change a repository.
- **Let the last entry win when a permission is listed twice.** Whoever reads the declaration could take it for the narrower one.

## Test

Can you enumerate every set an operation may ask for from its declaration, and is a token refused when GitHub reports a grant that differs from the selected set? Either "no" fails.

## Cases

- Pass — An action that only reads issues declares `issues: read`. Later it also needs to label them, and the change to `issues: write` shows up in its own diff.
- Fail — To save a mint, a change asks GitHub for every permission the installation has and hands that token to every operation.

## Evidence

- **Repeated permission does not compile** (compiler). The compile_fail doctest that lists issues at both read and write is rejected. [Source](../../../../ganzir-github-permissions/src/lib.rs)
- **Metadata above read does not compile** (compiler). The compile_fail doctest that lists metadata at write is rejected. [Source](../../../../ganzir-github-permissions/src/lib.rs)
- **Mint asks for the declared set** (test). A mint sends GitHub the request body for one repository and the declared set, and nothing else. [Source](../../../src/provider.rs)
- **Request names one repository** (test). The doctest's body names one repository, the declared permission and metadata read. [Source](../../../src/provider.rs)
- **Missing permission is reported** (test). When the installation lacks a permission, the mint is refused with GitHub's own message. [Source](../../../src/provider.rs)
- **Another account is refused** (test). A repository under another account is refused without asking GitHub. [Source](../../../src/provider.rs)
- **Different grant is refused** (test). A wider, extra or missing permission, and an extra or missing repository, each give MintError::Refused with the difference named, and the next request mints again. [Source](../../../src/provider.rs)
- **Throttling is not a refusal** (test). A 403 gives `MintError::Failed` when GitHub is throttling the App, and `MintError::Refused` when it isn't. [Source](../../../src/provider.rs)
- **New permission names are unchecked** (none). Permission::new accepts any string, so a misspelled name compiles and surfaces only when GitHub refuses the mint.
