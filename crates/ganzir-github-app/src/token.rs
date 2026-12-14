//! Installation tokens, the errors minting one gives, and the
//! [`TokenSource`] the GitHub adapters hold.

use std::fmt;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use ganzir_github_permissions::{Permissions, Repository};

use crate::{FreshMintError, Hidden};

/// A credential scoped to a GitHub App installation grant.
///
/// Debug and display formatting redact the credential. Use [`Self::expose`]
/// to pass the credential to a GitHub client or an intended recipient.
///
/// The token type does not implement serialization.
///
/// ```compile_fail
/// fn assert_serializable<T: serde::Serialize>() {}
/// assert_serializable::<ganzir_github_app::InstallationToken>();
/// ```
// design-basis:ganzir-github-app/credentials-stay-out-of-output
pub struct InstallationToken {
    value: String,
    expires_at: u64,
}

impl InstallationToken {
    pub(crate) fn new(value: String, expires_at: u64) -> Self {
        Self { value, expires_at }
    }

    /// A token holding `value`, expiring at `expires_at`, for another
    /// crate's tests. Only with the `test-stub` feature.
    #[cfg(feature = "test-stub")]
    pub fn for_tests(value: &str, expires_at: u64) -> Self {
        Self::new(value.to_owned(), expires_at)
    }

    /// The token itself, only for building a GitHub client with it.
    pub fn expose(&self) -> &str {
        &self.value
    }

    /// When GitHub says it expires, in seconds since the Unix epoch.
    pub fn expires_at(&self) -> u64 {
        self.expires_at
    }
}

impl fmt::Debug for InstallationToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("InstallationToken")
            .field("value", &"<redacted>")
            .field("expires_at", &self.expires_at)
            .finish()
    }
}

impl fmt::Display for InstallationToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("<redacted>")
    }
}

/// Why no installation token was minted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MintError {
    /// The App's installation does not cover `repo`: GitHub answered 404,
    /// or 422 for the mint and again for a metadata probe of the repo,
    /// or the repo's owner is not the installation's account.
    NotInstalled {
        /// The repo that was asked about.
        repo: Hidden<Repository>,
    },
    /// The provider or GitHub refused to grant the requested permissions, or
    /// GitHub reported a grant that differs from the request. Asking again
    /// gives the same answer until someone changes the request or the installation.
    Refused(String),
    /// A mint could not be completed, with a one-line description. It never holds a token,
    /// a JWT or the key.
    Failed(String),
}

impl fmt::Display for MintError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotInstalled { repo } => {
                write!(f, "the GitHub App isn't installed on {repo}")
            }
            Self::Refused(reason) | Self::Failed(reason) => f.write_str(reason),
        }
    }
}

impl std::error::Error for MintError {}

/// What [`TokenSource::token`] returns.
pub type TokenFuture<'a> =
    Pin<Box<dyn Future<Output = Result<Arc<InstallationToken>, MintError>> + Send + 'a>>;

/// The asynchronous result of minting a fresh installation token.
pub type FreshTokenFuture<'a> =
    Pin<Box<dyn Future<Output = Result<InstallationToken, FreshMintError>> + Send + 'a>>;

/// Supplies installation tokens for operations that declare their GitHub access.
pub trait TokenSource: Send + Sync {
    /// Returns a token scoped to the supplied repository and permissions.
    ///
    /// Implementations must enforce that scope for every token they return.
    ///
    /// # Errors
    ///
    /// Returns [`MintError`] if the source cannot supply the requested grant.
    ///
    /// # Panics
    ///
    /// Panics if a function the source was given does, such as the clock, the HTTP client or
    /// a hiding rule of a [`GithubApp`](crate::GithubApp).
    fn token<'a>(&'a self, repo: &'a Repository, permissions: Permissions) -> TokenFuture<'a>;

    /// Mints an uncached token whose grant exactly matches the requested repositories and permissions.
    ///
    /// # Errors
    ///
    /// Returns [`FreshMintError`] if the source cannot mint or verify that grant.
    /// Sources that only provide cached tokens refuse by default.
    ///
    /// # Panics
    ///
    /// Panics if a function the source was given does, such as the clock, the HTTP client or
    /// a hiding rule of a [`GithubApp`](crate::GithubApp).
    fn mint_fresh<'a>(
        &'a self,
        repos: &'a [Repository],
        permissions: Permissions,
    ) -> FreshTokenFuture<'a> {
        Box::pin(async move {
            let repos = repos
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join(", ");
            Err(MintError::Refused(format!(
                "this source cannot mint a fresh token with {}",
                self.hide(&format!("{permissions} on {repos}"))
            ))
            .into())
        })
    }

    /// GitHub answered 401 to a call made with `token`, for `repo` and
    /// `permissions`: drop it from the cache, if it is still the one held, so the
    /// next call mints again. The call that got the 401 is never re-sent.
    fn rejected(&self, repo: &Repository, permissions: Permissions, token: &Arc<InstallationToken>);

    /// Returns what an error may show of `text`.
    ///
    /// A [`GithubApp`](crate::GithubApp) replaces text that holds a token in its cache, then
    /// hides what [`AppAuth::hide`](crate::AppAuth::hide) does. It doesn't recognise a token
    /// that has left the cache: one reported with [`rejected`](TokenSource::rejected), one
    /// dropped by [`forget_tokens`](crate::GithubApp::forget_tokens), or one too old to reuse
    /// when any token was next asked for. A
    /// [`LimitedSource`](crate::LimitedSource) hides what the source inside it does. By default
    /// nothing is hidden, so a source of your own that wraps another should pass this on.
    ///
    /// # Panics
    ///
    /// Panics if one of the application's [hiding rules](crate::AppAuth::with_hiding_rule) does.
    fn hide(&self, text: &str) -> String {
        text.to_owned()
    }
}

/// A [`TokenSource`] for other crates' tests: every token is `value`,
/// expiring far in the future, and nothing is ever minted. Repos in
/// `not_installed` answer [`MintError::NotInstalled`]. Only with the
/// `test-stub` feature.
#[cfg(feature = "test-stub")]
#[derive(Default)]
pub struct StubTokens {
    tokens: std::sync::Mutex<
        std::collections::BTreeMap<(Repository, Permissions), Arc<InstallationToken>>,
    >,
    not_installed: Vec<Repository>,
    rejected: std::sync::atomic::AtomicUsize,
    value: String,
}

#[cfg(feature = "test-stub")]
impl fmt::Debug for StubTokens {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StubTokens").finish_non_exhaustive()
    }
}

#[cfg(feature = "test-stub")]
impl StubTokens {
    /// A stub whose every token is `value`.
    pub fn new(value: &str) -> Self {
        Self {
            value: value.to_owned(),
            ..Self::default()
        }
    }

    /// The same stub, answering [`MintError::NotInstalled`] for `repo`.
    #[must_use]
    pub fn not_installed(mut self, repo: Repository) -> Self {
        self.not_installed.push(repo);
        self
    }

    /// How many times [`TokenSource::rejected`] was called.
    pub fn rejections(&self) -> usize {
        self.rejected.load(std::sync::atomic::Ordering::Relaxed)
    }
}

#[cfg(feature = "test-stub")]
impl TokenSource for StubTokens {
    fn token<'a>(&'a self, repo: &'a Repository, permissions: Permissions) -> TokenFuture<'a> {
        Box::pin(async move {
            if self.not_installed.contains(repo) {
                return Err(MintError::NotInstalled {
                    repo: repo.clone().into(),
                });
            }
            let mut tokens = self
                .tokens
                .lock()
                .map_err(|_| MintError::Failed("the stub's lock is poisoned".into()))?;
            let token = tokens
                .entry((repo.clone(), permissions))
                .or_insert_with(|| Arc::new(InstallationToken::new(self.value.clone(), u64::MAX)));
            Ok(Arc::clone(token))
        })
    }

    fn rejected(
        &self,
        repo: &Repository,
        permissions: Permissions,
        token: &Arc<InstallationToken>,
    ) {
        self.rejected
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        if let Ok(mut tokens) = self.tokens.lock() {
            let key = (repo.clone(), permissions);
            if tokens
                .get(&key)
                .is_some_and(|held| Arc::ptr_eq(held, token))
            {
                tokens.remove(&key);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_token_never_prints() {
        let token = InstallationToken::new("ghs_supersecret".into(), 7);
        for shown in [format!("{token:?}"), token.to_string()] {
            assert!(!shown.contains("ghs_supersecret"), "{shown}");
            assert!(shown.contains("<redacted>"), "{shown}");
        }
        assert_eq!(token.expose(), "ghs_supersecret");
    }

    #[test]
    fn not_installed_names_the_repo_exactly() {
        let error = MintError::NotInstalled {
            repo: Repository {
                owner: "octo".into(),
                name: "gadgets".into(),
            }
            .into(),
        };
        assert_eq!(
            error.to_string(),
            "the GitHub App isn't installed on octo/gadgets"
        );
    }
}
