//! Supply GitHub App installation tokens to the Tokio HTTP plugin.
//!
//! Pass [GithubLogins] directly to the HTTP adapter, or delegate the GitHub
//! case of a multi-service [Logins] implementation to it. The source mints
//! tokens as HTTP requests need them and invalidates a token when its request
//! receives HTTP 401. The `read_pull_request` example shows the complete
//! Message list and runs a read against the configured API.

#![doc = include_str!("merge.md")]
#![forbid(unsafe_code)]
#![deny(missing_docs, rustdoc::broken_intra_doc_links)]

#[cfg(doctest)]
#[doc = include_str!("../../ganzir-github/README.md")]
struct FamilyReadme;

use std::sync::Arc;

use ganzir_github::Login;
use ganzir_github_app::MintError;
pub use ganzir_github_app::{InstallationToken, TokenSource};
use ganzir_http_client::{Header, LoginRequest};
use ganzir_http_client_tokio::{LoginError, Logins, OnRejected, Task};
use url::Url;

/// Applies scoped GitHub App credentials at one configured API origin.
#[derive(Clone)]
pub struct GithubLogins {
    tokens: Arc<dyn TokenSource>,
    origin: String,
}

impl GithubLogins {
    /// Uses `tokens` to authenticate requests at the origin of `api_base_url`.
    ///
    /// # Errors
    ///
    /// Returns a [url::ParseError] if the base URL cannot be parsed as an absolute URL.
    pub fn new(tokens: Arc<dyn TokenSource>, api_base_url: &str) -> Result<Self, url::ParseError> {
        Ok(Self {
            tokens,
            origin: Url::parse(api_base_url)?.origin().ascii_serialization(),
        })
    }
}

impl Logins<Login> for GithubLogins {
    fn complete<'a>(
        &'a self,
        login: &'a Login,
        mut request: LoginRequest<'a>,
    ) -> Task<'a, Result<Option<OnRejected>, LoginError>> {
        Box::pin(async move {
            if request.request().origin() != self.origin {
                return Err(LoginError::Refused);
            }
            let token = self
                .tokens
                .token(&login.repo, login.permissions)
                .await
                .map_err(|error| match error {
                    MintError::NotInstalled { .. } | MintError::Refused(_) => LoginError::Refused,
                    MintError::Failed(_) => LoginError::Unavailable,
                })?;
            request.set_header(Header::new(
                "authorization",
                format!("Bearer {}", token.expose()).into_bytes(),
            ));

            let tokens = Arc::clone(&self.tokens);
            let login = login.clone();
            let rejected: OnRejected = Box::new(move || {
                tokens.rejected(&login.repo, login.permissions, &token);
            });
            Ok(Some(rejected))
        })
    }
}
