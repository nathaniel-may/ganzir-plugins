//! Mints scoped tokens for a GitHub App installation.
//!
//! An installation is a GitHub account's grant for an App to access
//! repositories under that account. A [`GithubApp`] serves one installation.
//! It caches single-repository tokens by repository and permission set and
//! uses a separate mint for fresh multi-repository tokens. Either way, a token
//! is returned only if GitHub reports the grant that was asked for.
//!
//! A [`LimitedSource`] checks the repository and permissions before
//! delegating to its source. Give it to code that needs access to only part
//! of an installation. GitHub controls the permissions of tokens after
//! minting, including credentials handed over as text.
//!
//! # The HTTP client
//!
//! [`AppAuth`] sends the App's requests through the [`Client`](ganzir_http_client_tokio::Client)
//! your application gives it, which can be the one its HTTP plugin uses. The
//! answers don't pass through the plugin, because the answer to a mint holds
//! a token and no Message may.
//!
//! # What errors hide
//!
//! Errors can go to a log or a person as they are. They leave out the JWT and the
//! tokens of the request they report and every token in the cache, and
//! [`AppAuth::with_hiding_rule`] adds whatever else your application wants
//! hidden. [`redact_credentials`] is a ready-made rule for text that looks like
//! one of GitHub's credentials. Hiding changes what is printed, and never what is
//! true: an error holds what a rule can change as a [`Hidden`].
//!
//! # Features
//!
//! - `test-stub`: test doubles, for `[dev-dependencies]` only.
//!
//! # Examples
//!
//! ```
//! use std::sync::Arc;
//! use ganzir_github_app::{
//!     InstallationToken, Level, LimitedSource, MintError, Permission, Permissions, Repositories,
//!     Repository, TokenFuture, TokenSource, permissions,
//! };
//!
//! struct Unavailable;
//! impl TokenSource for Unavailable {
//!     fn token<'a>(&'a self, _: &'a Repository, _: Permissions) -> TokenFuture<'a> {
//!         Box::pin(async { Err(MintError::Failed("offline".into())) })
//!     }
//!
//!     fn rejected(&self, _: &Repository, _: Permissions, _: &Arc<InstallationToken>) {}
//! }
//!
//! const READ: Permissions = permissions![(Permission::CONTENTS, Level::Read)];
//! let repo = Repository { owner: "octo".into(), name: "widgets".into() };
//! let read_only: Arc<dyn TokenSource> = Arc::new(LimitedSource::new(
//!     Arc::new(Unavailable),
//!     Repositories::Only(vec![repo.clone()]),
//!     [READ],
//! ));
//! let write = permissions![(Permission::CONTENTS, Level::Write)];
//! # let runtime = tokio::runtime::Builder::new_current_thread().build()?;
//! let refused = runtime.block_on(read_only.token(&repo, write));
//! assert!(matches!(refused, Err(MintError::Refused(_))));
//! # Ok::<(), std::io::Error>(())
//! ```
#![forbid(unsafe_code)]
#![deny(missing_docs)]

mod hiding;
mod http;
mod key;
mod limited;
mod provider;
mod read;
mod send;
pub mod startup;
mod token;

// Compiles the README's examples, and runs the ones that need no GitHub.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct Readme;

pub use ganzir_github_permissions::{
    InvalidPermissions, Level, Permission, Permissions, Repositories, Repository, permissions,
    redact_credentials,
};
pub use hiding::Hidden;
pub use http::{CONNECT_TIMEOUT, READ_TIMEOUT, REQUEST_TIMEOUT, timed_out};
pub use key::{AppKey, JWT_BACKDATE_SECS, JWT_LIFETIME_SECS, Jwt, KeyError};
pub use limited::LimitedSource;
pub use provider::{
    AppAuth, Clock, GithubApp, HttpAnswer, Installation, REMINT_MARGIN_SECS, mint_body, mint_path,
    parse_utc, system_clock,
};
pub use read::FreshMintError;
#[cfg(feature = "test-stub")]
pub use token::StubTokens;
pub use token::{FreshTokenFuture, InstallationToken, MintError, TokenFuture, TokenSource};
