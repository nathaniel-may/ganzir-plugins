//! Fresh token requests and checks of GitHub's reported grant.

use std::collections::BTreeMap;
use std::fmt;

use ganzir_github_permissions::{Permissions, Repository};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::hiding::{HIDDEN, Hidden};
use crate::provider::HttpAnswer;
use crate::{InstallationToken, MintError};

/// Explains why a fresh installation token could not be returned.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FreshMintError {
    /// The request named no repositories.
    EmptyScope,
    /// The source cannot grant the request or GitHub's response could not be read.
    Mint(MintError),
    /// The request did not receive an HTTP response.
    Transport {
        /// The requested permissions and repositories.
        scope: Hidden<String>,
        /// The transport error.
        reason: Hidden<String>,
    },
    /// GitHub returned an unsuccessful status.
    ///
    /// A 401 means GitHub rejected the App authentication. Check the App ID,
    /// private key, and local clock.
    Http {
        /// The requested permissions and repositories.
        scope: Hidden<String>,
        /// The HTTP status.
        status: u16,
        /// Whether GitHub is throttling the App, as [`HttpAnswer::rate_limited`](crate::HttpAnswer::rate_limited)
        /// says. A 403 is then worth asking again later, and is a refusal otherwise.
        rate_limited: bool,
        /// GitHub's diagnostic.
        message: Hidden<String>,
    },
    /// Each permission or repository that differs from the request.
    GrantMismatch(Vec<Hidden<String>>),
}

impl fmt::Display for FreshMintError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyScope => f.write_str("a fresh token requires at least one repository"),
            Self::Mint(error) => error.fmt(f),
            Self::Transport { scope, reason } => {
                write!(f, "could not mint a token for {scope}: {reason}")
            }
            Self::Http {
                scope,
                status,
                message,
                ..
            } => {
                write!(
                    f,
                    "GitHub answered {status} minting a token for {scope}: {message}"
                )
            }
            Self::GrantMismatch(differences) => f.write_str(&different_scope(differences)),
        }
    }
}

impl std::error::Error for FreshMintError {}

impl From<MintError> for FreshMintError {
    fn from(error: MintError) -> Self {
        Self::Mint(error)
    }
}

pub(crate) fn mint_request_body(names: &[&str], permissions: Permissions) -> Value {
    let permissions: serde_json::Map<String, Value> = permissions
        .iter()
        .map(|(permission, level)| (permission.as_str().to_owned(), Value::from(level.as_str())))
        .collect();
    json!({
        "repositories": names,
        "permissions": permissions,
    })
}

/// Why GitHub's answer to a mint gave no token.
pub(crate) enum GrantError {
    /// What is wrong with the answer. It never quotes it, since it may hold
    /// the token.
    Unreadable(&'static str),
    /// Each permission or repository that differs from the request.
    Differs(Vec<String>),
}

pub(crate) fn different_scope(differences: &[Hidden<String>]) -> String {
    let shown: Vec<String> = differences.iter().map(ToString::to_string).collect();
    format!("GitHub granted a different scope: {}", shown.join("; "))
}

#[derive(Deserialize)]
struct GrantJson {
    token: String,
    expires_at: String,
    #[serde(default)]
    permissions: BTreeMap<String, String>,
    #[serde(default)]
    repositories: Vec<RepoJson>,
}

#[derive(Deserialize)]
struct RepoJson {
    full_name: String,
}

/// Returns the token when GitHub granted exactly the requested access.
///
/// # Errors
///
/// Returns an unreadable-answer error for invalid JSON, repeated keys, or an
/// unreadable grant. Returns the differences when the grant changes the scope.
// design-basis:ganzir-github-app/fresh-tokens-are-checked, design-basis:ganzir-github-app/operations-declare-their-access
pub(crate) fn checked_grant(
    answer: &HttpAnswer,
    repos: &[Repository],
    permissions: Permissions,
) -> Result<InstallationToken, GrantError> {
    let value = answer.decode_json().map_err(|error| {
        GrantError::Unreadable(match error {
            ganzir_json::DecodeError::RepeatedKey => "contains a repeated JSON object key",
            ganzir_json::DecodeError::Invalid(_) => "did not parse",
        })
    })?;
    let grant: GrantJson =
        serde_json::from_value(value).map_err(|_| GrantError::Unreadable("did not parse"))?;
    let expires_at = crate::parse_utc(&grant.expires_at)
        .ok_or(GrantError::Unreadable("has an unreadable expires_at"))?;
    let differences = grant_differences(&grant, repos, permissions);
    if !differences.is_empty() {
        return Err(GrantError::Differs(differences));
    }
    Ok(InstallationToken::new(grant.token, expires_at))
}

fn grant_differences(
    grant: &GrantJson,
    repos: &[Repository],
    permissions: Permissions,
) -> Vec<String> {
    let wanted = repos.iter().map(ToString::to_string).collect::<Vec<_>>();
    let granted = grant
        .repositories
        .iter()
        .map(|repo| repo.full_name.as_str())
        .collect::<Vec<_>>();
    let granted_permissions = grant
        .permissions
        .iter()
        .map(|(name, level)| (name.as_str(), level.as_str()))
        .collect();
    let mut differences =
        permission_differences(&granted_permissions, permissions, "was not asked for");
    for repo in &wanted {
        if !granted.iter().any(|name| repo.eq_ignore_ascii_case(name)) {
            differences.push(format!("repo {repo} is missing"));
        }
    }
    for repo in granted {
        if !wanted.iter().any(|name| repo.eq_ignore_ascii_case(name)) {
            differences.push(format!("repo {repo} was granted, and was not asked for"));
        }
    }
    if !grant.token.is_empty() {
        for difference in &mut differences {
            *difference = difference.replace(&grant.token, HIDDEN);
        }
    }
    differences
}

pub(crate) fn permission_differences(
    granted: &BTreeMap<&str, &str>,
    permissions: Permissions,
    extra: &str,
) -> Vec<String> {
    let required: BTreeMap<_, _> = permissions
        .iter()
        .map(|(permission, level)| (permission.as_str(), level.as_str()))
        .collect();
    let mut names: Vec<&str> = required.keys().chain(granted.keys()).copied().collect();
    names.sort_unstable();
    names.dedup();
    names
        .into_iter()
        .filter_map(|name| match (required.get(name), granted.get(name)) {
            (Some(want), Some(got)) if want != got => {
                Some(format!("{name} is {got}, expected {want}"))
            }
            (Some(want), None) => Some(format!("{name} is missing, expected {want}")),
            (None, Some(got)) => Some(format!("{name} is granted ({got}), and {extra}")),
            _ => None,
        })
        .collect()
}
