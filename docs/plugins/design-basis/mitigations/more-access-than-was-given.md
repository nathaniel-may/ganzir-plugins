---
kind: mitigation
parents: [harm-that-cannot-be-undone]
related: [ganzir-github/requests-use-narrowing-handles, ganzir-github/each-request-chooses-its-permissions, ganzir-github-app/operations-declare-their-access, ganzir-github-app/fresh-tokens-are-checked, ganzir-github-app/limits-refuse-first-and-only-narrow, ganzir-github-app/tokens-are-reused]
evidence:
  - claim: an-access-handle-can-only-narrow
    tier: test
    at: crates/ganzir-github-sim/tests/operations/main.rs::access_checks_types_names_and_repository_intersections
    asserts: "Types and repository intersections constrain a handle and its children."
  - claim: an-undeclared-grant-sends-nothing
    tier: test
    at: crates/ganzir-github-sim/tests/operations/merging.rs::a_request_for_unlisted_permissions_sends_nothing
    asserts: "An undeclared permission set cannot reach the transport."
  - claim: push-permissions-are-per-request
    tier: test
    at: crates/ganzir-github-push/src/request.rs::only_a_push_that_allows_workflow_changes_asks_for_that_permission
    asserts: "A push that refuses workflow edits asks for Contents write and Metadata read without Workflows write."
  - claim: push-asks-for-the-requested-repository
    tier: test
    at: crates/ganzir-github-push-tokio/tests/pushes/answers.rs::a_server_that_does_not_let_the_login_in_is_told_apart
    asserts: "A token source refusal for the Request's repository stops the push before contacting the server."
  - claim: github-plugin-service-behavior
    tier: none
    asserts: "The real service still has to demonstrate token scope and its permission requirements."
  - claim: a-wider-grant-is-refused
    tier: test
    at: crates/ganzir-github-app/src/provider.rs::a_token_whose_grant_differs_is_refused_and_never_cached
    asserts: "A wider, extra or missing permission, and an extra or missing repository, each give a refusal and no token."
  - claim: a-wider-grant-is-never-handed-over
    tier: test
    at: crates/ganzir-github-app/src/provider.rs::a_fresh_token_is_refused_with_every_grant_difference
    asserts: "A fresh token whose grant differs in a permission or a repository is not returned."
  - claim: limits-refuse-before-github
    tier: test
    at: crates/ganzir-github-app/src/provider.rs::a_limited_source_refuses_another_repo_permission_or_higher_level_before_minting
    asserts: "Another repository, another permission and a higher level are each refused with no request sent, for both kinds of token."
  - claim: tokens-are-never-shared
    tier: test
    at: crates/ganzir-github-app/src/provider.rs::each_repo_and_access_is_its_own_cache_entry
    asserts: "Two repositories, and two permission sets on one of them, each get their own token."
  - claim: a-push-asks-only-for-what-it-needs
    tier: test
    at: crates/ganzir-github-push-tokio/tests/pushes/workflows.rs::a_push_that_leaves_workflow_files_alone_lands_without_that_permission
    asserts: "A push that leaves workflow files alone lands with a token asked for without the workflows permission."
  - claim: the-push-login-goes-to-the-server-alone
    tier: test
    at: crates/ganzir-github-push-tokio/tests/pushes/private.rs::the_login_is_set_for_the_servers_address_alone_and_a_push_is_never_forced
    asserts: "The git that a push starts gets the login only as a header for the server's address, and is never asked to force the push."
  - claim: a-push-follows-no-redirect
    tier: test
    at: crates/ganzir-github-push-tokio/tests/pushes/hostile.rs::a_redirect_is_not_followed
    asserts: "A push that is redirected with 301, 302, 307 or 308 gives RepositoryMoved, and the address the server named gets no request."
  - claim: real-github-is-unchecked
    tier: none
    asserts: "Every test uses a stand-in for GitHub. No check has shown that the real service reports a grant in the form the comparison expects, or that the token does no more than the report says."
---

# Something gets more access than it was given

## Scope

Covers access that a plugin hands to a part of the application, or to a program outside it. Access the application chose to give is outside it, however wide.

## Risk

An operation that should only read gets a token that can write, or one for another repository. A bug in it, or a stranger's text that it acts on, can then change or delete something it was never meant to reach.

`ganzir-github-app` and `ganzir-github-push-tokio` hand out access. The GitHub plugins restrict access to typed Requests. `ganzir-suspend` gives none. `ganzir-http-client` uses a login for the Request that names it, and hands it to nobody. `ganzir-github-push-tokio` asks for a token that can write a repository's contents, and can change its workflow files only when the push may. It gives the token to the git it starts, for the server's address alone.

## Coverage

**Partial.** Each path below has a safeguard with a test that fails if it is removed. The remaining gap is GitHub itself. Check that the reported grant has the expected shape and that the token cannot exceed it.

- The grant GitHub reports has to equal the request, or there is no token.
- A limited source refuses a request outside its limits before GitHub is asked.
- A token is reused only for the repository and permission set it was minted for.
- A push asks for the permission to change workflow files only when it may change them.
- The git a push starts gets the login for the server's address alone, and follows no redirect.

- The typed access handle intersects repository limits and restricts operation types, including in child handles.
- The GitHub HTTP plugin refuses an undeclared permission selection before it asks for a token.
- The bundle push chooses its repository and permission set from the Request. A push that refuses workflow changes leaves Workflows write out of its token.

## Test

Can anything get a token that allows more than it asked for, or more than its limits allow? Yes fails.

## Cases

- Pass — A new way to get a token compares the reported grant with the request before it returns anything.
- Fail — To save requests, a change reuses a token that can write for an operation that only reads.

## Evidence

- **A wider grant is refused** (test). Any difference in permissions or repositories gives a refusal and no token. [Source](../../../../crates/ganzir-github-app/src/provider.rs)
- **A wider grant is never handed over** (test). A fresh token whose grant differs is not returned. [Source](../../../../crates/ganzir-github-app/src/provider.rs)
- **Limits refuse before GitHub** (test). A request outside the limits is refused with nothing sent, for both kinds of token. [Source](../../../../crates/ganzir-github-app/src/provider.rs)
- **Tokens are never shared** (test). Each repository and permission set gets its own token. [Source](../../../../crates/ganzir-github-app/src/provider.rs)
- **A push asks only for what it needs** (test). A push that leaves workflow files alone lands with a token asked for without the workflows permission. [Source](../../../../crates/ganzir-github-push-tokio/tests/pushes/workflows.rs)
- **The push login goes to the server alone** (test). The git that a push starts gets the login only as a header for the server's address, and is never asked to force the push. [Source](../../../../crates/ganzir-github-push-tokio/tests/pushes/private.rs)
- **A push follows no redirect** (test). A push that is redirected with 301, 302, 307 or 308 gives RepositoryMoved, and the address the server named gets no request. [Source](../../../../crates/ganzir-github-push-tokio/tests/pushes/hostile.rs)
- **Real GitHub is unchecked** (none). Every test uses a stand-in for GitHub.
- **An access handle can only narrow** (test). Types and repository intersections constrain a handle and its children. [Source](../../../../crates/ganzir-github-sim/tests/operations/main.rs)
- **An undeclared grant sends nothing** (test). An undeclared permission set cannot reach the transport. [Source](../../../../crates/ganzir-github-sim/tests/operations/merging.rs)
- **Push permissions are per Request** (test). A push that refuses workflow edits leaves Workflows write out of its set. [Source](../../../../crates/ganzir-github-push/src/request.rs)
- **Push asks for the requested repository** (test). When the token source refuses the Request's repository, the adapter sends nothing to the server. [Source](../../../../crates/ganzir-github-push-tokio/tests/pushes/answers.rs)
- **GitHub plugin service behavior** (none). The real service still has to demonstrate token scope and its permission requirements. [Scratch checks](../../../../crates/ganzir-github/docs/design-basis/what-hasnt-been-shown.md#token-and-transport)
