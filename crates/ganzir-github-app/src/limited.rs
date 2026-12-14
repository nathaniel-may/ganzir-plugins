//! Delegates token requests within caller-defined repository and permission limits.

use std::sync::Arc;

use crate::{
    FreshTokenFuture, InstallationToken, MintError, Permissions, Repositories, Repository,
    TokenFuture, TokenSource,
};

/// Enforces repository and permission limits on a token source.
///
/// Repository names compare case-insensitively. One allowed permission set
/// must cover the whole request. A limit applied to another limited source
/// must pass both sources' checks. Fresh mints check every repository before
/// delegating.
///
/// GitHub permission levels cover groups of actions. For example,
/// `pull_requests: write` permits commenting, editing and closing. Once a
/// token is exposed as text, only GitHub's grant limits its use.
///
/// # Examples
///
/// Two allowed sets stay separate, so no single token gets both. `StubTokens`
/// needs the `test-stub` feature:
///
/// ```
/// use std::sync::Arc;
/// use ganzir_github_app::{
///     Level, LimitedSource, MintError, Permission, Repositories, Repository, StubTokens,
///     TokenSource, permissions,
/// };
///
/// let source = LimitedSource::new(
///     Arc::new(StubTokens::new("not-a-real-token")),
///     Repositories::Except(vec![]),
///     [
///         permissions![(Permission::CONTENTS, Level::Read)],
///         permissions![(Permission::ISSUES, Level::Write)],
///     ],
/// );
/// let repo = Repository { owner: "octo".into(), name: "widgets".into() };
/// let both = permissions![
///     (Permission::CONTENTS, Level::Read),
///     (Permission::ISSUES, Level::Write),
/// ];
/// # let runtime = tokio::runtime::Builder::new_current_thread().build()?;
/// # runtime.block_on(async {
/// assert!(source.token(&repo, permissions![(Permission::ISSUES, Level::Write)]).await.is_ok());
/// assert!(matches!(source.token(&repo, both).await, Err(MintError::Refused(_))));
/// # });
/// # Ok::<(), std::io::Error>(())
/// ```
// design-basis:ganzir-github-app/limits-refuse-first-and-only-narrow
pub struct LimitedSource {
    source: Arc<dyn TokenSource>,
    repositories: Repositories,
    allowed: Vec<Permissions>,
}

impl LimitedSource {
    /// Restricts a source to the selected repositories and a list of permission ceilings.
    pub fn new(
        source: Arc<dyn TokenSource>,
        repositories: Repositories,
        allowed: impl Into<Vec<Permissions>>,
    ) -> Self {
        Self {
            source,
            repositories,
            allowed: allowed.into(),
        }
    }

    fn check(&self, repos: &[Repository], permissions: Permissions) -> Result<(), MintError> {
        let covered = self.allowed.iter().any(|set| set.covers(permissions));
        if let Some(repo) = repos
            .iter()
            .find(|repo| !covered || !self.repositories.allows(repo))
        {
            return Err(MintError::Refused(format!(
                "token source refuses {}",
                self.hide(&format!("{permissions} on {repo}"))
            )));
        }
        Ok(())
    }
}

impl TokenSource for LimitedSource {
    fn token<'a>(&'a self, repo: &'a Repository, permissions: Permissions) -> TokenFuture<'a> {
        Box::pin(async move {
            self.check(std::slice::from_ref(repo), permissions)?;
            self.source.token(repo, permissions).await
        })
    }

    fn mint_fresh<'a>(
        &'a self,
        repos: &'a [Repository],
        permissions: Permissions,
    ) -> FreshTokenFuture<'a> {
        Box::pin(async move {
            if repos.is_empty() {
                return Err(crate::FreshMintError::EmptyScope);
            }
            self.check(repos, permissions)?;
            self.source.mint_fresh(repos, permissions).await
        })
    }

    fn rejected(
        &self,
        repo: &Repository,
        permissions: Permissions,
        token: &Arc<InstallationToken>,
    ) {
        if self.check(std::slice::from_ref(repo), permissions).is_ok() {
            self.source.rejected(repo, permissions, token);
        }
    }

    /// Hides what the source inside hides.
    fn hide(&self, text: &str) -> String {
        self.source.hide(text)
    }
}
