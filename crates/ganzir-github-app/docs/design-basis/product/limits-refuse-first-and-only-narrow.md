---
kind: product
parents: [ganzir-github-app/only-the-access-it-needs]
related: [ganzir-github-app/operations-declare-their-access, ganzir-github-app/fresh-tokens-are-checked, more-access-than-was-given]
evidence:
  - claim: refused-before-github-is-asked
    tier: test
    at: crates/ganzir-github-app/src/provider.rs::a_limited_source_refuses_another_repo_permission_or_higher_level_before_minting
    asserts: "Another repository, another permission and a higher level are each refused with no request sent, for both kinds of token."
  - claim: limits-stack
    tier: test
    at: crates/ganzir-github-app/src/provider.rs::nested_limits_keep_both_repository_and_permission_checks
    asserts: "With one limited source inside another, what either refuses is refused, and what both allow is minted."
  - claim: allowed-sets-do-not-add-up
    tier: test
    at: crates/ganzir-github-app/src/limited.rs::LimitedSource
    asserts: "In the doctest, a request that needs one permission from each of two allowed sets is refused."
  - claim: higher-levels-cover-lower
    tier: test
    at: crates/ganzir-github-permissions/src/lib.rs::covers
    asserts: "In the doctest, a set with contents write covers a request for contents read, and not the reverse."
---

# Limits refuse first and only narrow

## Scope

Covers `LimitedSource`, which stands between a part of the application and the provider that can mint for the whole installation.

## Decision

The application wraps its source in a `LimitedSource` that names the repositories and the permission sets it allows, and gives the wrapped one to the code it wants to limit. Both implement `TokenSource`, so the code asks for tokens the same way with either.

A request outside the limits is refused before GitHub is asked, with an error that names the permissions and the repository. It is refused, never trimmed to fit. One allowed set has to cover the whole request, and a higher level covers a lower one. Two sets that each cover half don't add up, so an application can allow either of two kinds of access without allowing both in one token.

A limited source can be limited again. A request then has to pass both, so no wrapper can widen what is inside it.

The repositories are either the only ones allowed or the only ones refused. With `Repositories::Except`, a repository the installation covers later is allowed from the start.

## Not promised

- Any limit on code that also holds the source inside. Code in the same process that can reach the `GithubApp` can mint whatever the installation allows, so give limited code only the limited source.
- Finer access than GitHub's permissions. A limited source that allows *Pull requests: write* can't allow a comment and refuse a close, and one that allows *Contents: write* can't allow a merge and refuse a push.
- Any limit on a token once it has been given out. It carries its own grant until it expires.

## Stability

A release may not let a limited source pass on a request outside its limits, or let wrapping widen them. The text of a refusal may change.

## Rejected

- **Trim the request to what is allowed.** The operation would get a token that fails halfway through its work, with nothing saying why.
- **Combine the allowed sets into one ceiling.** Allowing two separate kinds of access would quietly allow a token with both.
- **Leave the limits to GitHub's grant.** The installation's grant has to cover every action the application takes, so it can't hold one of them to less.

## Test

Can code that holds only a limited source get a token that its limits, or those of any source inside it, don't allow? Yes fails.

## Cases

- Pass — The part of an application that reads strangers' issues gets a source limited to `issues: read` on one repository. A bug makes it ask for `contents: write`, and the request is refused without a call to GitHub.
- Fail — A change adds a method that returns the source inside a limited one, so limited code can reach the whole installation.

## Evidence

- **Refused before GitHub is asked** (test). Another repository, another permission and a higher level are each refused with no request sent, for both kinds of token. [Source](../../../src/provider.rs)
- **Limits stack** (test). With one limited source inside another, what either refuses is refused, and what both allow is minted. [Source](../../../src/provider.rs)
- **Allowed sets do not add up** (test). In the doctest, a request that needs one permission from each of two allowed sets is refused. [Source](../../../src/limited.rs)
- **Higher levels cover lower** (test). In the doctest, a set with contents write covers a request for contents read, and not the reverse. [Source](../../../../ganzir-github-permissions/src/lib.rs)
