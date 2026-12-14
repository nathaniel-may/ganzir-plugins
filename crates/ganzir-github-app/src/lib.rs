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
//! # Set up GitHub first
//!
//! [Register a GitHub App](https://docs.github.com/en/apps/creating-github-apps/registering-a-github-app/registering-a-github-app)
//! and record its ID. Disable webhooks if your application receives none. Set
//! the repository permissions to cover the operations you will request. Later
//! permission increases require approval from the account that installed it.
//!
//! [Generate a private key](https://docs.github.com/en/apps/creating-github-apps/authenticating-with-a-github-app/managing-private-keys-for-github-apps)
//! and put the PEM file where your application can read it. The key covers all
//! installations of the App and is long-lived.
//! [Install the App](https://docs.github.com/en/apps/using-github-apps/installing-your-own-github-app)
//! on the account that owns the repositories and choose *Only select repositories*.
//!
//! # Check at startup
//!
//! Run the blocking [`startup`] checks before entering the runtime. Check
//! the App identity, find the installation for your first repository, and
//! compare the granted permissions with the highest levels your operation
//! settings can request. Check the remaining repositories with
//! [`startup::check_coverage`] and [`GithubApp::probe`]. Use the report to
//! decide whether to stop or warn. A later grant change can still cause a
//! mint to be refused. To check again later with fresh authentication,
//! build a second [`AppAuth`].
//!
//! ```rust,no_run
//! use std::error::Error;
//!
//! use ganzir_github_app::{
//!     AppAuth, GithubApp, Level, Permission, Permissions, Repository, permissions, startup,
//! };
//! use tokio::runtime::Runtime;
//!
//! /// What all the operations need together.
//! const NEEDED: Permissions = permissions![
//!     (Permission::CONTENTS, Level::Read),
//!     (Permission::ISSUES, Level::Write),
//! ];
//!
//! fn connect(
//!     runtime: &Runtime,
//!     auth: AppAuth,
//!     first: &Repository,
//!     others: Vec<Repository>,
//! ) -> Result<GithubApp, Box<dyn Error>> {
//!     let get = |path: &str| runtime.block_on(auth.get(path));
//!     let hide = |text: &str| auth.hide(text);
//!     println!("acting as {}", startup::app_slug(get, hide)?);
//!     let installation = startup::repository_installation(first, get, hide)?;
//!
//!     let found = startup::check_installation(installation.id, NEEDED, get, hide)?;
//!     if !found.permission_differences.is_empty() {
//!         let differences = found.permission_differences.iter().map(ToString::to_string);
//!         return Err(differences.collect::<Vec<_>>().join("; ").into());
//!     }
//!     if found.repository_selection.is_some_and(|selection| *selection == "all") {
//!         eprintln!("warning: the App is installed on every repository");
//!     }
//!     if let Some(since) = found.suspended_at {
//!         return Err(format!("the installation has been suspended since {since}").into());
//!     }
//!
//!     let app = GithubApp::new(auth, installation);
//!     startup::check_coverage(others, |repo| runtime.block_on(app.probe(repo)))?;
//!     Ok(app)
//! }
//! ```
//!
//! # Hand a token to another process
//!
//! Use [`TokenSource::mint_fresh`] to give the process a full token lifetime
//! and only the repositories and permissions it needs. Take care where you
//! pass the result of [`InstallationToken::expose`], which gives the token
//! text. A long-lived process needs a replacement before
//! [`InstallationToken::expires_at`]. Once handed out, the token carries the
//! rights GitHub granted for its lifetime. GitHub groups capabilities under
//! permissions such as Pull requests write and Contents write.
//!
//! ```rust,no_run
//! use std::{
//!     error::Error,
//!     io::Write,
//!     process::{Child, Command, Stdio},
//! };
//!
//! use ganzir_github_app::{InstallationToken, Permissions, Repository, TokenSource};
//!
//! /// Starts an agent that can do only what `access` allows, on `repos`.
//! async fn start_agent(
//!     tokens: &dyn TokenSource,
//!     repos: &[Repository],
//!     access: Permissions,
//! ) -> Result<Child, Box<dyn Error>> {
//!     let token = tokens.mint_fresh(repos, access).await?;
//!     Ok(spawn_with(&token)?)
//! }
//!
//! /// Passes the token on stdin, so it isn't on the command line or in a file.
//! fn spawn_with(token: &InstallationToken) -> std::io::Result<Child> {
//!     let mut agent = Command::new("my-agent").stdin(Stdio::piped()).spawn()?;
//!     if let Some(mut stdin) = agent.stdin.take() {
//!         writeln!(stdin, "{}", token.expose())?;
//!     }
//!     Ok(agent)
//! }
//! ```
//!
//! # Test token handling
//!
//! Enable `test-stub` on this crate under `[dev-dependencies]` and use
//! `StubTokens` to provide a token or exercise a missing installation and
//! observe a rejected token.
//!
//! ```rust
//! use ganzir_github_app::{
//!     Level, Permission, Permissions, Repository, StubTokens, TokenSource, permissions,
//! };
//!
//! const READ: Permissions = permissions![(Permission::ISSUES, Level::Read)];
//!
//! #[tokio::main(flavor = "current_thread")]
//! async fn main() -> Result<(), Box<dyn std::error::Error>> {
//!     let widgets = Repository { owner: "octo".into(), name: "widgets".into() };
//!     let gadgets = Repository { owner: "octo".into(), name: "gadgets".into() };
//!     let tokens = StubTokens::new("not-a-real-token").not_installed(gadgets.clone());
//!
//!     let token = tokens.token(&widgets, READ).await?;
//!     assert_eq!(token.expose(), "not-a-real-token");
//!     assert!(tokens.token(&gadgets, READ).await.is_err());
//!
//!     // Your code should report a 401 once.
//!     tokens.rejected(&widgets, READ, &token);
//!     assert_eq!(tokens.rejections(), 1);
//!     Ok(())
//! }
//! ```
//!
//! `StubTokens` refuses fresh mints. Test a fresh mint with `AppKey::for_tests`
//! and a client that returns a scripted grant.
//!
//! ```rust
//! use ganzir_github_app::{
//!     AppAuth, AppKey, GithubApp, Installation, Level, Permission, Permissions, Repository,
//!     permissions, system_clock,
//! };
//! use ganzir_http_client::WireRequest;
//! use ganzir_http_client_tokio::{Client, Dispatch, Incoming, SendError, Task};
//! use serde_json::json;
//!
//! const READ: Permissions = permissions![(Permission::ISSUES, Level::Read)];
//!
//! /// Answers every mint with a token for `octo/widgets` at the given level.
//! struct FakeGithub(&'static str);
//!
//! impl Client for FakeGithub {
//!     fn send(&self, _: WireRequest, _: Dispatch) -> Task<'_, Result<Incoming, SendError>> {
//!         let body = json!({
//!             "token": "not-a-real-token",
//!             "expires_at": "2100-01-01T00:00:00Z",
//!             "permissions": {"issues": self.0, "metadata": "read"},
//!             "repositories": [{"full_name": "octo/widgets"}],
//!         });
//!         Box::pin(async move { Ok(Incoming::complete(201, vec![], body.to_string().into())) })
//!     }
//! }
//!
//! fn app(level: &'static str) -> Result<GithubApp, Box<dyn std::error::Error>> {
//!     let key = AppKey::for_tests()?;
//!     let auth = AppAuth::new(key, 1, FakeGithub(level), "https://api.github.com", system_clock());
//!     Ok(GithubApp::new(auth, Installation { id: 1, account: "octo".into() }))
//! }
//!
//! #[tokio::main(flavor = "current_thread")]
//! async fn main() -> Result<(), Box<dyn std::error::Error>> {
//!     let repos = [Repository { owner: "octo".into(), name: "widgets".into() }];
//!     assert!(app("read")?.mint_fresh(&repos, READ).await.is_ok());
//!     // GitHub granted more than was asked, so there is no token to hand over.
//!     assert!(app("write")?.mint_fresh(&repos, READ).await.is_err());
//!     Ok(())
//! }
//! ```
//!
//! # The HTTP client
//!
//! [`AppAuth`] sends the App's requests through the [`Client`](ganzir_http_client_tokio::Client)
//! your application gives it, which can be the one its HTTP plugin uses. The
//! answers don't pass through the plugin, because the answer to a mint holds
//! a token and no Message may. Set the client's [`CONNECT_TIMEOUT`] and
//! [`READ_TIMEOUT`] separately from the whole exchange's [`REQUEST_TIMEOUT`].
//! If pooled connections stall after host sleep, consider turning off idle
//! pooling with `pool_max_idle_per_host(0)` on the Reqwest builder. A
//! custom client must keep redirects and wire
//! logging disabled because the exchange carries the JWT and token.
//!
//! # What errors hide
//!
//! Errors can go to a log or a person as they are. They leave out the JWT and the
//! tokens of the request they report and every token in the cache, and
//! [`AppAuth::with_hiding_rule`] adds whatever else your application wants
//! hidden. [`redact_credentials`] is a ready-made rule for text that looks like
//! one of GitHub's credentials. Hiding changes what is printed, and never what is
//! true: an error holds what a rule can change as a [`Hidden`]. Call
//! [`TokenSource::hide`] before reporting a 401 with [`TokenSource::rejected`]
//! so the token is still in the cache when hiding runs. For fresh or
//! evicted tokens, use a rule such as [`redact_credentials`]. It can also
//! hide text resembling a credential, including a commit ID. Rules run
//! in the order they were added.
//!
//! # Features
//!
//! - `test-stub`: test doubles, for `[dev-dependencies]` only.
//!
//! # Examples
//!
//! Create a token source for one installation. Ask it for a token each
//! time an operation runs. This example also needs `ganzir-config`, Tokio,
//! and the HTTP client crates with the Tokio adapter’s `reqwest` feature.
//! Report a 401 with [`TokenSource::rejected`]
//! before deciding whether to try the operation again.
//!
//! ```rust,no_run
//! use std::{error::Error, sync::Arc};
//!
//! use ganzir_github_app::{
//!     AppAuth, AppKey, CONNECT_TIMEOUT, GithubApp, Level, Permission, Permissions, READ_TIMEOUT,
//!     Repository, TokenSource, permissions, startup, system_clock,
//! };
//! use ganzir_config::Secret;
//! use ganzir_http_client::Settings;
//! use ganzir_http_client_tokio::{NoLogins, Reqwest, reqwest};
//!
//! /// What labelling an issue needs.
//! const LABEL_ISSUE: Permissions = permissions![(Permission::ISSUES, Level::Write)];
//!
//! async fn label_issue(tokens: &dyn TokenSource, repo: &Repository) -> Result<(), Box<dyn Error>> {
//!     let token = tokens.token(repo, LABEL_ISSUE).await?;
//!     // Build your GitHub client with `token.expose()` and make the call.
//!     let unauthorized = false; // Did GitHub answer the call with a 401?
//!     if unauthorized {
//!         // The next request for this access mints a new token.
//!         tokens.rejected(repo, LABEL_ISSUE, &token);
//!     }
//!     Ok(())
//! }
//!
//! fn main() -> Result<(), Box<dyn Error>> {
//!     let runtime = tokio::runtime::Builder::new_current_thread()
//!         .enable_all()
//!         .build()?;
//!     let repo = Repository { owner: "octo".into(), name: "widgets".into() };
//!
//!     let client = Arc::new(Reqwest::new(
//!         reqwest::Client::builder()
//!             .connect_timeout(CONNECT_TIMEOUT)
//!             .read_timeout(READ_TIMEOUT),
//!     )?);
//!     // For the rest of your application. Add it to your Ganzir `App`.
//!     let _http = ganzir_http_client_tokio::plugin(
//!         Arc::clone(&client),
//!         NoLogins,
//!         Settings::default(),
//!     );
//!
//!     let pem = Secret::new(std::fs::read_to_string("/run/secrets/github-app.pem")?);
//!     let auth = AppAuth::new(
//!         AppKey::from_pem(pem)?,
//!         123_456, // The App ID.
//!         client,
//!         "https://api.github.com",
//!         system_clock(),
//!     );
//!     let installation = startup::repository_installation(
//!         &repo,
//!         |path| runtime.block_on(auth.get(path)),
//!         |text| auth.hide(text),
//!     )?;
//!     let app = GithubApp::new(auth, installation);
//!
//!     runtime.block_on(label_issue(&app, &repo))
//! }
//! ```
//!
//! Limit a part of the application to one repository and permission set.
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
