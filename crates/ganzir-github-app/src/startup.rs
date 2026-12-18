//! Reads App identity, installation settings, and repository coverage.
//!
//! The application supplies the required permissions and decides which
//! observations should prevent startup. Request closures allow callers to
//! use an authenticated transport or supply scripted responses.
//!
//! Each check that reads an answer also takes `hide`, which decides what is
//! printed of everything it reports that isn't its own wording. With a real App
//! that is `|text| auth.hide(text)`, so that the checks hide what
//! [`AppAuth::hide`](crate::AppAuth::hide) does.

use std::collections::BTreeMap;
use std::fmt;

use ganzir_github_permissions::{Permissions, Repository};
use serde_json::Value;

use crate::hiding::{Hidden, github_message};
use crate::provider::{HttpAnswer, Installation};
use crate::read::permission_differences;
use crate::{KeyError, MintError};

/// Why a startup check of the App refused to start.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StartupError {
    /// The configured key is not an RSA PEM.
    Key(KeyError),
    /// A request made as the App got an answer it can't use, or none.
    Request {
        /// The request, as `GET <path>`.
        request: Hidden<String>,
        /// The status, when GitHub answered.
        status: Option<u16>,
        /// What it likely means, or why there was no answer.
        reason: String,
    },
    /// The App has no installation covering this repository.
    NotInstalled {
        /// The repository that was checked.
        repo: Hidden<Repository>,
    },
    /// The installation does not cover these repositories.
    NotCovered(Vec<Hidden<Repository>>),
    /// Minting a token failed for another reason.
    Mint(MintError),
}

impl fmt::Display for StartupError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Key(e) => write!(f, "{e}"),
            Self::Request {
                request,
                status: Some(status),
                reason,
            } => write!(
                f,
                "GitHub answered {status} to the App's {request}: {reason}"
            ),
            Self::Request {
                request,
                status: None,
                reason,
            } => write!(f, "the App's {request} got no answer from GitHub: {reason}"),
            Self::NotInstalled { repo } => write!(f, "the GitHub App isn't installed on {repo}"),
            Self::NotCovered(repos) => {
                let names: Vec<String> = repos.iter().map(ToString::to_string).collect();
                write!(f, "the GitHub App isn't installed on {}", names.join(", "))
            }
            Self::Mint(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for StartupError {}

impl From<KeyError> for StartupError {
    fn from(e: KeyError) -> Self {
        Self::Key(e)
    }
}

/// The path of the App itself.
pub const APP_PATH: &str = "/app";

/// The path that finds the App's installation on `repo`.
pub fn installation_path(repo: &Repository) -> String {
    format!("/repos/{}/{}/installation", repo.owner, repo.name)
}

/// The path of installation `id`.
pub fn installation_id_path(id: u64) -> String {
    format!("/app/installations/{id}")
}

/// What a status other than 200 likely means for a request made as the App.
fn meaning(status: u16) -> &'static str {
    match status {
        401 => "the app-id or the private key is wrong, or the local clock is off",
        403 => "the App may not make this request",
        404 => "not found",
        _ => "unexpected answer from GitHub",
    }
}

/// The JSON body of a 200 to `request`, or the error for anything else.
fn ok_json(
    request: &Hidden<String>,
    answer: Result<HttpAnswer, String>,
    hide: impl Fn(&str) -> String,
) -> Result<Value, StartupError> {
    let answer = answer.map_err(|reason| StartupError::Request {
        request: request.clone(),
        status: None,
        reason: hide(&reason),
    })?;
    if answer.status != 200 {
        return Err(StartupError::Request {
            request: request.clone(),
            status: Some(answer.status),
            reason: format!(
                "{} ({})",
                meaning(answer.status),
                hide(&github_message(&answer))
            ),
        });
    }
    answer.decode_json().map_err(|error| StartupError::Request {
        request: request.clone(),
        status: Some(200),
        reason: format!("the answer did not parse: {}", hide(&error.to_string())),
    })
}

/// The field `name` of `body`, or the error naming it.
fn field<'a>(
    request: &Hidden<String>,
    body: &'a Value,
    name: &str,
) -> Result<&'a Value, StartupError> {
    body.get(name).ok_or_else(|| StartupError::Request {
        request: request.clone(),
        status: Some(200),
        reason: format!("the answer has no `{name}`"),
    })
}

/// Reads the App's slug through `GET /app`.
///
/// # Errors
///
/// [`StartupError::Request`] on anything but a 200 with a `slug`.
///
/// # Panics
///
/// Panics if `get` or `hide` does.
pub fn app_slug(
    get: impl FnOnce(&str) -> Result<HttpAnswer, String>,
    hide: impl Fn(&str) -> String,
) -> Result<String, StartupError> {
    let request = format!("GET {APP_PATH}").into();
    let body = ok_json(&request, get(APP_PATH), hide)?;
    field(&request, &body, "slug")?
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| StartupError::Request {
            request,
            status: Some(200),
            reason: "the answer's `slug` is not a string".into(),
        })
}

/// Finds the App installation that covers the supplied repository.
///
/// # Errors
///
/// [`StartupError::NotInstalled`] on a 404, and [`StartupError::Request`]
/// on any other failure. For a 301, 302, 307 or 308, which GitHub answers when
/// the repository was renamed or moved, its reason says to use the new name.
///
/// # Panics
///
/// Panics if `get` or `hide` does.
pub fn repository_installation(
    repo: &Repository,
    get: impl FnOnce(&str) -> Result<HttpAnswer, String>,
    hide: impl Fn(&str) -> String,
) -> Result<Installation, StartupError> {
    let path = installation_path(repo);
    let request = Hidden::new(format!("GET {path}"), &hide);
    let answer = get(&path);
    if matches!(&answer, Ok(a) if a.status == 404) {
        return Err(StartupError::NotInstalled {
            repo: Hidden::new(repo.clone(), hide),
        });
    }
    if let Ok(HttpAnswer {
        status: status @ (301 | 302 | 307 | 308),
        ..
    }) = answer
    {
        return Err(StartupError::Request {
            request,
            status: Some(status),
            reason: "the repository was renamed or moved, so use its new name".into(),
        });
    }
    let body = ok_json(&request, answer, hide)?;
    let id = field(&request, &body, "id")?.as_u64();
    let account = body
        .get("account")
        .and_then(|a| a.get("login"))
        .and_then(Value::as_str);
    match (id, account) {
        (Some(id), Some(account)) => Ok(Installation {
            id,
            account: account.to_owned(),
        }),
        _ => Err(StartupError::Request {
            request,
            status: Some(200),
            reason: "the answer has no readable `id` and `account.login`".into(),
        }),
    }
}

/// Describes the installation's permission, coverage and suspension settings.
// design-basis:ganzir-github-app/startup-checks-report
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstallationCheck {
    /// Every difference from the requested installation permissions.
    pub permission_differences: Vec<Hidden<String>>,
    /// GitHub's repository selection, usually `all` or `selected`.
    pub repository_selection: Option<Hidden<String>>,
    /// When GitHub suspended the installation, when reported.
    pub suspended_at: Option<Hidden<String>>,
}

/// Reports installation settings and differences from the expected permissions.
///
/// # Errors
///
/// Returns [`StartupError::Request`] when the response is unavailable or
/// its permissions object cannot be read.
///
/// # Panics
///
/// Panics if `get` or `hide` does.
// design-basis:ganzir-github-app/startup-checks-report
pub fn check_installation(
    id: u64,
    expected: Permissions,
    get: impl FnOnce(&str) -> Result<HttpAnswer, String>,
    hide: impl Fn(&str) -> String,
) -> Result<InstallationCheck, StartupError> {
    let path = installation_id_path(id);
    let request = format!("GET {path}").into();
    let body = ok_json(&request, get(&path), &hide)?;
    let permissions = field(&request, &body, "permissions")?
        .as_object()
        .ok_or_else(|| StartupError::Request {
            request: request.clone(),
            status: Some(200),
            reason: "the answer's `permissions` is not an object".into(),
        })?;
    let granted: BTreeMap<&str, &str> = permissions
        .iter()
        .map(|(name, level)| (name.as_str(), level.as_str().unwrap_or("?")))
        .collect();
    Ok(InstallationCheck {
        permission_differences: permission_differences(&granted, expected, "is not needed")
            .into_iter()
            .map(|difference| Hidden::new(difference, &hide))
            .collect(),
        repository_selection: body
            .get("repository_selection")
            .and_then(Value::as_str)
            .map(|selection| Hidden::new(selection.to_owned(), &hide)),
        suspended_at: body
            .get("suspended_at")
            .filter(|value| !value.is_null())
            .map(|at| at.as_str().map_or_else(|| at.to_string(), str::to_owned))
            .map(|at| Hidden::new(at, &hide)),
    })
}

/// Checks installation coverage of every listed repository using the supplied probe.
///
/// # Errors
///
/// [`StartupError::NotCovered`] with every repo that answered
/// [`MintError::NotInstalled`], sorted, or the first other mint failure, as
/// [`StartupError::Mint`].
///
/// # Panics
///
/// Panics if `probe` does.
// design-basis:ganzir-github-app/startup-checks-report
pub fn check_coverage(
    repos: impl IntoIterator<Item = Repository>,
    mut probe: impl FnMut(&Repository) -> Result<(), MintError>,
) -> Result<(), StartupError> {
    let mut missing = Vec::new();
    for repo in repos {
        match probe(&repo) {
            Ok(()) => {}
            Err(MintError::NotInstalled { repo }) => missing.push(repo),
            Err(e) => return Err(StartupError::Mint(e)),
        }
    }
    if missing.is_empty() {
        return Ok(());
    }
    missing.sort();
    missing.dedup();
    Err(StartupError::NotCovered(missing))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::redact_credentials;

    fn repo(owner: &str, name: &str) -> Repository {
        Repository {
            owner: owner.into(),
            name: name.into(),
        }
    }

    fn answer(status: u16, body: Value) -> Result<HttpAnswer, String> {
        Ok(HttpAnswer {
            rate_limited: false,
            status,
            body: body.to_string(),
            repeated_json_key: false,
        })
    }

    fn installation(permissions: Value, selection: &str, suspended: Value) -> Value {
        json!({
            "id": 7,
            "account": {"login": "octo"},
            "permissions": permissions,
            "repository_selection": selection,
            "suspended_at": suspended,
        })
    }

    const EXPECTED: Permissions = crate::permissions![
        (crate::Permission::CONTENTS, crate::Level::Write),
        (crate::Permission::ISSUES, crate::Level::Read),
    ];

    fn check(body: Value) -> Result<InstallationCheck, StartupError> {
        check_installation(
            7,
            EXPECTED,
            |path| {
                assert_eq!(path, "/app/installations/7");
                answer(200, body)
            },
            redact_credentials,
        )
    }

    #[test]
    fn the_slug_comes_from_get_app() {
        let slug = app_slug(
            |path| {
                assert_eq!(path, "/app");
                answer(200, json!({"slug": "sample-app", "id": 1}))
            },
            redact_credentials,
        );
        assert_eq!(slug, Ok("sample-app".into()));
        let refused = app_slug(
            |_| {
                answer(
                    401,
                    json!({"message": "A JSON web token could not be decoded"}),
                )
            },
            redact_credentials,
        )
        .map_err(|e| e.to_string());
        let message = refused.expect_err("a 401 refuses");
        assert!(message.contains("401"), "{message}");
        assert!(message.contains("app-id or the private key"), "{message}");
        assert!(app_slug(|_| Err("connection refused".into()), redact_credentials).is_err());
    }

    #[test]
    fn a_startup_answer_with_a_repeated_key_cannot_supply_a_slug_or_diagnostic() {
        for (status, body) in [
            (200, r#"{"slug":"first","slug":"second"}"#),
            (
                401,
                r#"{"message":"echoed secret","details":[{"token":"secret","token":"decoy"}]}"#,
            ),
        ] {
            let error = app_slug(
                |_| {
                    Ok(HttpAnswer {
                        status,
                        body: body.into(),
                        rate_limited: false,
                        repeated_json_key: false,
                    })
                },
                str::to_owned,
            )
            .expect_err("ambiguous answer");
            assert!(
                matches!(error, StartupError::Request { status: Some(found), .. } if found == status)
            );
            assert!(error.to_string().contains("repeated"));
            assert!(!format!("{error:?}").contains("secret"));
        }
    }

    #[test]
    fn the_repository_installation_is_found() {
        let target = repo("octo", "widgets");
        let found = repository_installation(
            &target,
            |path| {
                assert_eq!(path, "/repos/octo/widgets/installation");
                answer(200, json!({"id": 7, "account": {"login": "octo"}}))
            },
            redact_credentials,
        );
        assert_eq!(
            found,
            Ok(Installation {
                id: 7,
                account: "octo".into()
            })
        );
    }

    #[test]
    fn a_404_for_the_repository_installation_refuses_with_the_sentence() {
        let target = repo("octo", "widgets");
        let error =
            repository_installation(&target, |_| answer(404, json!({})), redact_credentials)
                .expect_err("refused");
        assert_eq!(
            error.to_string(),
            "the GitHub App isn't installed on octo/widgets"
        );
    }

    #[test]
    fn a_renamed_repository_is_an_error_that_says_to_use_its_new_name() {
        for status in [301, 302, 307, 308] {
            let moved = json!({
                "message": "Moved to https://api.github.com/repositories/5",
                "url": "https://api.github.com/repositories/5",
            });
            let error = repository_installation(
                &repo("octo", "widgets"),
                |_| answer(status, moved),
                str::to_owned,
            )
            .expect_err("moved");
            assert_eq!(
                error.to_string(),
                format!(
                    "GitHub answered {status} to the App's GET /repos/octo/widgets/installation: \
                     the repository was renamed or moved, so use its new name"
                )
            );
            assert!(!format!("{error:?}").contains("repositories/5"));
        }
        // GitHub doesn't use a 303 for a rename, so it gets no such advice.
        let other = repository_installation(
            &repo("octo", "widgets"),
            |_| answer(303, json!({})),
            str::to_owned,
        )
        .expect_err("not an installation");
        assert!(
            other.to_string().contains("unexpected answer from GitHub"),
            "{other}"
        );
    }

    #[test]
    fn installation_settings_report_every_difference_without_applying_policy() {
        let result = check(installation(
            json!({"contents": "read", "metadata": "read", "checks": "write"}),
            "all",
            json!("2026-11-30T00:00:00Z"),
        ))
        .expect("settings");
        assert_eq!(
            result,
            InstallationCheck {
                permission_differences: [
                    "checks is granted (write), and is not needed",
                    "contents is read, expected write",
                    "issues is missing, expected read",
                ]
                .map(|difference| difference.to_owned().into())
                .into(),
                repository_selection: Some("all".to_owned().into()),
                suspended_at: Some("2026-11-30T00:00:00Z".to_owned().into()),
            }
        );
    }

    #[test]
    fn an_exact_grant_reports_selected_repositories_and_no_suspension() {
        let result = check(installation(
            json!({"contents": "write", "metadata": "read", "issues": "read"}),
            "selected",
            Value::Null,
        ))
        .expect("settings");
        assert_eq!(
            result,
            InstallationCheck {
                permission_differences: vec![],
                repository_selection: Some("selected".to_owned().into()),
                suspended_at: None,
            }
        );
    }

    #[test]
    fn every_uncovered_repo_is_named_sorted() {
        let repos = [
            repo("octo", "widgets"),
            repo("octo", "gadgets"),
            repo("octo", "dotfiles"),
            repo("octo", "covered"),
        ];
        let mut probed = Vec::new();
        let error = check_coverage(repos, |r| {
            probed.push(r.clone());
            if r.name == "covered" {
                Ok(())
            } else {
                Err(MintError::NotInstalled {
                    repo: r.clone().into(),
                })
            }
        })
        .expect_err("refused");
        assert_eq!(probed.len(), 4);
        assert_eq!(
            error.to_string(),
            "the GitHub App isn't installed on octo/dotfiles, octo/gadgets, octo/widgets"
        );
    }

    #[test]
    fn uncovered_repos_are_the_true_ones_though_they_print_alike() {
        let repos = ["widgets", "gadgets", "widgets", "dotfiles"].map(|name| repo("octo", name));
        let error = check_coverage(repos, |repo| {
            Err(MintError::NotInstalled {
                repo: Hidden::new(repo.clone(), |_| "a repo".into()),
            })
        })
        .expect_err("refused");
        assert_eq!(
            error.to_string(),
            "the GitHub App isn't installed on a repo, a repo, a repo"
        );
        let missing = ["dotfiles", "gadgets", "widgets"].map(|name| repo("octo", name).into());
        assert_eq!(error, StartupError::NotCovered(missing.into()));
    }

    #[test]
    fn findings_hold_what_github_said_though_they_print_what_the_rule_left() {
        let found = check_installation(
            7,
            EXPECTED,
            |_| {
                answer(
                    200,
                    installation(json!({"contents": "write"}), "selected", json!("yesterday")),
                )
            },
            |_| "hidden".into(),
        )
        .expect("settings");
        assert_eq!(
            *found.permission_differences[0],
            "issues is missing, expected read"
        );
        assert_eq!(
            found.repository_selection,
            Some("selected".to_owned().into())
        );
        assert_eq!(found.suspended_at, Some("yesterday".to_owned().into()));
        assert_eq!(format!("{found:?}").matches("\"hidden\"").count(), 4);

        let widgets = repo("octo", "widgets");
        for status in [404, 500] {
            let error = repository_installation(
                &widgets,
                |_| answer(status, json!({})),
                |_| "hidden".into(),
            )
            .expect_err("refused");
            assert!(!format!("{error} {error:?}").contains("octo"), "{error:?}");
            match error {
                StartupError::NotInstalled { repo } => assert_eq!(*repo, widgets),
                StartupError::Request { request, .. } => {
                    assert_eq!(*request, "GET /repos/octo/widgets/installation");
                }
                other => panic!("{other:?}"),
            }
        }
    }

    #[test]
    fn an_empty_coverage_check_passes_and_another_failure_refuses_with_its_message() {
        assert_eq!(check_coverage([], |_| Ok(())), Ok(()));
        let error = check_coverage([repo("octo", "widgets")], |_| {
            Err(MintError::Failed("GitHub answered 500".into()))
        })
        .expect_err("refused");
        assert_eq!(error.to_string(), "GitHub answered 500");
    }

    #[test]
    fn no_startup_error_holds_a_pem_jwt_or_token() {
        use crate::key::tests::{TEST_PEM, test_key};
        let jwt = test_key().jwt(1, 1_800_000_000).expect("signed");
        let secrets = [
            TEST_PEM.lines().nth(1).unwrap_or_default().to_owned(),
            jwt.expose().to_owned(),
            "ghs_secret".to_owned(),
        ];
        let body = json!({"message": format!("JWT {jwt} {}", jwt.expose())});
        let errors = [
            StartupError::from(crate::KeyError),
            app_slug(|_| answer(401, body.clone()), redact_credentials).expect_err("401"),
            app_slug(|_| Err("connection reset".into()), redact_credentials)
                .expect_err("no answer"),
            repository_installation(
                &repo("octo", "widgets"),
                |_| answer(404, json!({})),
                redact_credentials,
            )
            .expect_err("404"),
            repository_installation(
                &repo("octo", "widgets"),
                |_| answer(500, body.clone()),
                redact_credentials,
            )
            .expect_err("500"),
            check(installation(Value::Null, "all", Value::Null)).expect_err("permissions"),
            check_coverage([repo("octo", "x")], |r| {
                Err(MintError::NotInstalled {
                    repo: r.clone().into(),
                })
            })
            .expect_err("uncovered"),
            check_coverage([repo("octo", "x")], |_| {
                Err(MintError::Failed("HTTP 500".into()))
            })
            .expect_err("mint"),
        ];
        for error in &errors {
            for shown in [error.to_string(), format!("{error:?}")] {
                for secret in &secrets {
                    assert!(!shown.contains(secret.as_str()), "{shown}");
                }
            }
        }
    }
}
