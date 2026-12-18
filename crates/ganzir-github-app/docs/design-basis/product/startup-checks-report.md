---
kind: product
parents: [ganzir-github-app/only-the-access-it-needs, my-application-can-look-after-itself]
related: [ganzir-github-app/credentials-stay-out-of-output, ganzir-github-app/operations-declare-their-access, a-false-answer]
evidence:
  - claim: settings-are-reported-without-judgement
    tier: test
    at: crates/ganzir-github-app/src/startup.rs::installation_settings_report_every_difference_without_applying_policy
    asserts: "An extra, a missing and a changed permission, a grant on all repositories and a suspension all come back as data, not as an error."
  - claim: exact-grant-reports-no-difference
    tier: test
    at: crates/ganzir-github-app/src/startup.rs::an_exact_grant_reports_selected_repositories_and_no_suspension
    asserts: "A grant equal to the expected set gives no differences, the selected repository setting and no suspension."
  - claim: every-uncovered-repository-is-named
    tier: test
    at: crates/ganzir-github-app/src/startup.rs::every_uncovered_repo_is_named_sorted
    asserts: "With three of four repositories uncovered, all four are checked and the error names the three."
  - claim: hidden-names-are-still-true
    tier: test
    at: crates/ganzir-github-app/src/startup.rs::uncovered_repos_are_the_true_ones_though_they_print_alike
    asserts: "With a rule that gives every repository one name, the error still holds each uncovered repository once, as the one that was asked about."
  - claim: identity-comes-from-github
    tier: test
    at: crates/ganzir-github-app/src/startup.rs::the_slug_comes_from_get_app
    asserts: "A working key gives the App's name, and a 401 gives an error that says the App id or the key may be wrong."
  - claim: missing-installation-is-named
    tier: test
    at: crates/ganzir-github-app/src/startup.rs::a_404_for_the_repository_installation_refuses_with_the_sentence
    asserts: "When the App isn't installed on a repository, the error says so and names it."
  - claim: renamed-repository-is-explained
    tier: test
    at: crates/ganzir-github-app/src/startup.rs::a_renamed_repository_is_an_error_that_says_to_use_its_new_name
    asserts: "For a 301, 302, 307 or 308, the error says that the repository was renamed or moved and to use its new name, and doesn't quote the address GitHub gave."
  - claim: repeated-json-keys-are-refused
    tier: test
    at: crates/ganzir-github-app/src/startup.rs::a_startup_answer_with_a_repeated_key_cannot_supply_a_slug_or_diagnostic
    asserts: "An answer with a repeated JSON key supplies neither a slug nor GitHub's diagnostic."
  - claim: checks-can-be-skipped
    tier: none
    asserts: "Nothing makes an application run these checks. GithubApp::new accepts an installation that was never checked."
---

# Startup checks report and the application decides

## Scope

Covers the functions in `startup`, which an application calls before it starts work to find out whether its key works and what its installation allows.

## Decision

The checks answer four questions, and the application calls the ones it wants:

- **Does the key work, and which App is this?** `app_slug`
- **Which installation covers this repository?** `repository_installation`. If GitHub answers that the repository was renamed or moved, the error says to use its new name.
- **How does the installation differ from what I expect?** `check_installation` lists each permission that is missing, extra or at another level. It also says whether the App is installed on all repositories or selected ones, and whether the installation is suspended.
- **Are all these repositories covered?** `check_coverage` lists every one that isn't.

When a check reads a JSON body, a repeated key anywhere in it makes the body unreadable.

What a check reports prints as the application's hiding rule leaves it, and holds the true value as data.

A difference found by `check_installation` is data, not an error. The application decides what stops it: one may refuse to start when the installation allows more than it needs, and another may log that and carry on. A check returns an error when its question couldn't be answered, and when the answer is that a repository isn't covered. No check ends the process or prints anything.

## Not promised

- That what was true at startup stays true. Someone can change the installation on GitHub at any time. A mint that needs something taken away is refused, but a reused token can hide that until it nears expiry, and nothing reports access that was added. An application that wants to know runs the checks again, with a second `AppAuth` made from the same key.
- A list of the permissions the application needs. It declares that set itself, since the library doesn't know its operations.
- That an extra permission is harmful, or that a suspended installation is an error. The application judges both.

## Stability

A release may not turn a reported difference into an error, or end the process. It may report more. The wording of the differences may change.

## Cost

Each check takes a function that makes the request and waits for the answer, so the same check runs against GitHub or a test's own answers. An async application has to block on that request, so it runs the checks before it enters its runtime.

## Rejected

- **One check that passes or fails.** Applications disagree about what is fatal, and one that disagreed would have to skip the check.
- **Run the checks when the provider is built.** Every test and short-lived tool would pay for requests it may not want.

## Test

Can two applications that disagree about which differences are fatal both use the check as it is? No fails.

## Cases

- Pass — A deploy tool refuses to start when its App can write to more than it needs. A dashboard using the same check shows a warning and starts.
- Fail — A change makes `check_installation` return an error when the App is installed on all repositories, so an application meant for a whole organization can't use it.

## Evidence

- **Settings are reported without judgement** (test). An extra, a missing and a changed permission, a grant on all repositories and a suspension all come back as data, not as an error. [Source](../../../src/startup.rs)
- **Exact grant reports no difference** (test). A grant equal to the expected set gives no differences, the selected repository setting and no suspension. [Source](../../../src/startup.rs)
- **Every uncovered repository is named** (test). With three of four repositories uncovered, all four are checked and the error names the three. [Source](../../../src/startup.rs)
- **Hidden names are still true** (test). With a rule that gives every repository one name, the error still holds each uncovered repository once, as the one that was asked about. [Source](../../../src/startup.rs)
- **Identity comes from GitHub** (test). A working key gives the App's name, and a 401 gives an error that says the App id or the key may be wrong. [Source](../../../src/startup.rs)
- **Missing installation is named** (test). When the App isn't installed on a repository, the error says so and names it. [Source](../../../src/startup.rs)
- **Renamed repository is explained** (test). For a 301, 302, 307 or 308, the error says that the repository was renamed or moved and to use its new name, and doesn't quote the address GitHub gave. [Source](../../../src/startup.rs)
- **Repeated JSON keys are refused** (test). An answer with a repeated JSON key supplies neither a slug nor GitHub’s diagnostic. [Source](../../../src/startup.rs)
- **Checks can be skipped** (none). Nothing makes an application run these checks. GithubApp::new accepts an installation that was never checked.
