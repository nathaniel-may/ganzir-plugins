//! [`GithubApp`]: the App's token provider, and [`AppAuth`], the App as it
//! authenticates its own requests.

use std::collections::BTreeMap;
use std::fmt;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use ganzir_github_permissions::{Permissions, Repository};
use ganzir_http_client_tokio::Client;
use serde_json::Value;

use crate::hiding::{HIDDEN, Hidden, github_message};
use crate::key::{AppKey, Jwt};
use crate::read::{FreshMintError, GrantError, checked_grant, different_scope, mint_request_body};
use crate::send::Api;
use crate::{FreshTokenFuture, InstallationToken, MintError, TokenFuture, TokenSource};

/// A token is reused only while more than this many seconds of it remain.
// design-basis:ganzir-github-app/tokens-are-reused
pub const REMINT_MARGIN_SECS: u64 = 5 * 60;

/// GitHub's answer to one request: its status and body text.
#[derive(Clone, PartialEq, Eq)]
pub struct HttpAnswer {
    /// The HTTP status.
    pub status: u16,
    /// The body, as text.
    pub body: String,
    /// Whether a rate-limit header indicates throttling: `x-ratelimit-remaining`
    /// is 0, or there is a `retry-after`. It marks a 403 as worth retrying.
    pub rate_limited: bool,
    /// Whether the response contained a repeated JSON object key before JWT hiding.
    pub repeated_json_key: bool,
}

impl HttpAnswer {
    /// Reads the hidden body as JSON and rejects repeated object keys.
    ///
    /// # Errors
    ///
    /// Returns a repeated-key error if either the original or hidden body has
    /// a repeated key, or an invalid-JSON error if the hidden body cannot be read.
    pub(crate) fn decode_json(&self) -> Result<Value, ganzir_json::DecodeError> {
        if self.repeated_json_key {
            return Err(ganzir_json::DecodeError::RepeatedKey);
        }
        ganzir_json::decode(self.body.as_bytes())
    }
}

impl fmt::Debug for HttpAnswer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HttpAnswer")
            .field("status", &self.status)
            .field("rate_limited", &self.rate_limited)
            .finish_non_exhaustive()
    }
}

/// Seconds since the Unix epoch, now.
pub type Clock = Arc<dyn Fn() -> u64 + Send + Sync>;

/// The system clock.
pub fn system_clock() -> Clock {
    Arc::new(|| {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs())
    })
}

/// One of the application's own hiding rules.
type Rule = Box<dyn Fn(&str) -> String + Send + Sync>;

/// The App, authenticating as itself with a fresh JWT per request: what
/// startup reads with, and what [`GithubApp`] mints with.
///
/// # What its errors hide
///
/// An error about a request leaves out the JWT it was sent with and the tokens in
/// GitHub's answer. An error from the [`GithubApp`] built on this type also leaves
/// out every token in its cache. They are found by their exact text. The library
/// doesn't guess what else might be secret: add a rule for that with
/// [`AppAuth::with_hiding_rule`].
///
/// # Minting
///
/// Only the provider can send a mint, because GitHub's answer holds the token:
///
/// ```compile_fail
/// async fn mint(auth: ganzir_github_app::AppAuth) {
///     let body = serde_json::json!({});
///     let _ = auth.post("/app/installations/7/access_tokens", &body).await;
/// }
/// ```
// design-basis:ganzir-github-app/credentials-stay-out-of-output
pub struct AppAuth {
    key: AppKey,
    app_id: u64,
    api: Api,
    clock: Clock,
    rules: Vec<Rule>,
}

impl AppAuth {
    /// App `app_id` with `key`, sending through `client` to the API at `api_url`,
    /// at the time `clock` tells. It has no hiding rule.
    ///
    /// `api_url` is the API's base URL, such as `https://api.github.com`. If it
    /// isn't a valid URL, every request fails and says so.
    ///
    /// Pass a client by value, or an `Arc` of one your application shares with its
    /// HTTP plugin. Set [`CONNECT_TIMEOUT`](crate::CONNECT_TIMEOUT) and
    /// [`READ_TIMEOUT`](crate::READ_TIMEOUT) on it. If it keeps idle connections,
    /// one that died while the host slept can hold up a request until a time limit
    /// ends it. Each request is sent once and
    /// has [`REQUEST_TIMEOUT`](crate::REQUEST_TIMEOUT) in all. A redirect is an
    /// answer like any other, and nothing is sent to the address it names.
    pub fn new(
        key: AppKey,
        app_id: u64,
        client: impl Client,
        api_url: impl Into<String>,
        clock: Clock,
    ) -> Self {
        Self {
            key,
            app_id,
            api: Api::new(client, api_url.into()),
            clock,
            rules: Vec::new(),
        }
    }

    /// Adds a rule that hides what your application considers secret from every error.
    ///
    /// `rule` gets each piece of text that isn't the library's own wording,
    /// such as GitHub's message or a repository's name, and returns what may be
    /// shown of it. It can run more than once over the same text. Rules run in
    /// the order they are added, after the credentials the library knows are
    /// gone. Add [`redact_credentials`](crate::redact_credentials) to hide text
    /// that looks like one of GitHub's credentials.
    ///
    /// A rule changes what is printed, and never what is true. An error that holds
    /// something a rule can change, such as a [`Repository`], holds it as a
    /// [`Hidden`], so your code can act on the true value.
    ///
    /// A rule doesn't change an [`HttpAnswer`], or what your HTTP client writes to
    /// its log.
    ///
    /// The library doesn't catch a panic in `rule`, so a rule that panics makes
    /// whatever was using it panic too: a mint, a startup check, or printing a
    /// [`GithubApp`] with `Debug`. Have the rule return a fixed text for anything
    /// it can't handle.
    ///
    /// # Examples
    ///
    /// The example needs the `test-stub` feature for its key:
    ///
    /// ```
    /// use ganzir_github_app::{AppAuth, AppKey, redact_credentials, system_clock};
    /// use ganzir_http_client_tokio::{Reqwest, reqwest};
    ///
    /// let client = Reqwest::new(reqwest::Client::builder())?;
    /// let api = "https://api.github.com";
    /// let auth = AppAuth::new(AppKey::for_tests()?, 42, client, api, system_clock())
    ///     .with_hiding_rule(redact_credentials)
    ///     .with_hiding_rule(|text| text.replace("acme", "a customer"));
    /// assert_eq!(auth.hide("no access to acme/shop"), "no access to a customer/shop");
    /// assert_eq!(auth.hide("bad credential ghp_abc"), "<redacted>");
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    // design-basis:ganzir-github-app/credentials-stay-out-of-output
    #[must_use]
    pub fn with_hiding_rule(
        mut self,
        rule: impl Fn(&str) -> String + Send + Sync + 'static,
    ) -> Self {
        self.rules.push(Box::new(rule));
        self
    }

    /// Returns what [your own rules](AppAuth::with_hiding_rule) leave of `text`, in
    /// the order you added them.
    ///
    /// Pass it to the [`startup`](crate::startup) checks, and use it for text of
    /// your own. Text that might repeat a token belongs in the
    /// [`hide`](TokenSource::hide) of the [`GithubApp`] that minted it.
    ///
    /// # Panics
    ///
    /// Panics if one of [your own rules](AppAuth::with_hiding_rule) does.
    pub fn hide(&self, text: &str) -> String {
        self.rules
            .iter()
            .fold(text.to_owned(), |text, rule| rule(&text))
    }

    /// The App's id.
    pub fn app_id(&self) -> u64 {
        self.app_id
    }

    /// `GET path` as the App, with a freshly signed JWT. `path` starts with `/`
    /// and follows the API's base URL.
    ///
    /// # Errors
    ///
    /// A one-line reason when the JWT cannot be signed, `path` doesn't start with
    /// `/`, or no answer came. Every HTTP status, 3xx, 4xx and 5xx
    /// included, is an `Ok`.
    ///
    /// # Panics
    ///
    /// Panics if the clock, the HTTP client or one of
    /// [your own hiding rules](AppAuth::with_hiding_rule) does, and outside a Tokio
    /// runtime with time enabled.
    pub async fn get(&self, path: &str) -> Result<HttpAnswer, String> {
        self.api
            .send(self.signed()?, "GET", path, None)
            .await
            .map_err(|reason| self.hide(&reason))
    }

    /// `POST path` with `body` as the App, with a freshly signed JWT. The answer
    /// to a mint holds the token.
    ///
    /// # Errors
    ///
    /// As [`AppAuth::get`], before any rule has run: a cached token has to be
    /// found first.
    pub(crate) async fn post(&self, path: &str, body: &Value) -> Result<HttpAnswer, String> {
        self.api
            .send(self.signed()?, "POST", path, Some(body))
            .await
    }

    /// A new JWT.
    fn signed(&self) -> Result<Jwt, String> {
        self.key.jwt(self.app_id, (self.clock)())
    }
}

impl fmt::Debug for AppAuth {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AppAuth")
            .field("key", &self.key)
            .field("app_id", &self.app_id)
            .finish_non_exhaustive()
    }
}

/// Identifies an installation and the GitHub account that owns it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Installation {
    /// Its id.
    pub id: u64,
    /// The login of the account it is installed on: every repo it can
    /// cover belongs to it.
    pub account: String,
}

/// The cached tokens, per repo and permission set.
type TokenCache = BTreeMap<(Repository, Permissions), Arc<InstallationToken>>;

/// Mints and caches scoped tokens for one GitHub App installation.
///
/// The installation belongs to one account. Use a separate provider for
/// another installation, even when both belong to the same App.
pub struct GithubApp {
    auth: AppAuth,
    installation: Installation,
    cache: Mutex<TokenCache>,
    /// Held across a mint, so concurrent requests for one key mint once.
    minting: tokio::sync::Mutex<()>,
}

impl GithubApp {
    /// Creates a token provider for an installation of the authenticated App.
    pub fn new(auth: AppAuth, installation: Installation) -> Self {
        Self {
            auth,
            installation,
            cache: Mutex::new(BTreeMap::new()),
            minting: tokio::sync::Mutex::new(()),
        }
    }

    /// Returns a cached or freshly minted token for the repository and permissions.
    ///
    /// A cached token is reused while more than [`REMINT_MARGIN_SECS`] remain.
    /// Each call also drops every cached token too old for that, whatever it was
    /// for. Dropping a token from the cache doesn't change one you already hold.
    ///
    /// # Errors
    ///
    /// Returns [`MintError::NotInstalled`] for an uncovered repo,
    /// [`MintError::Refused`] for a permanent refusal or a grant that differs
    /// from the request, or [`MintError::Failed`] when minting cannot be completed.
    ///
    /// # Panics
    ///
    /// Panics if the clock, the HTTP client or one of
    /// [your own hiding rules](AppAuth::with_hiding_rule) does, and outside a Tokio
    /// runtime with time enabled.
    // design-basis:ganzir-github-app/tokens-are-reused
    pub async fn token(
        &self,
        repo: &Repository,
        permissions: Permissions,
    ) -> Result<Arc<InstallationToken>, MintError> {
        let key = (repo.clone(), permissions);
        if let Some(token) = self.cached(&key) {
            return Ok(token);
        }
        let _minting = self.minting.lock().await;
        // Another request may have minted it while this one waited.
        if let Some(token) = self.cached(&key) {
            return Ok(token);
        }
        let token = Arc::new(self.mint(repo, permissions).await?);
        self.lock_cache()?.insert(key, Arc::clone(&token));
        Ok(token)
    }

    /// The cached token for `key`, if more than the margin of it remains.
    fn cached(&self, key: &(Repository, Permissions)) -> Option<Arc<InstallationToken>> {
        self.reusable()?.get(key).map(Arc::clone)
    }

    /// The cache, once every token too old to reuse is dropped from it.
    // design-basis:plugins-hide-what-they-are-told
    fn reusable(&self) -> Option<MutexGuard<'_, TokenCache>> {
        // Read before locking, so a clock that panics can't poison the cache.
        let now = (self.auth.clock)();
        let mut cache = self.cache.lock().ok()?;
        cache.retain(|_, token| token.expires_at() > now.saturating_add(REMINT_MARGIN_SECS));
        Some(cache)
    }

    fn lock_cache(&self) -> Result<MutexGuard<'_, TokenCache>, MintError> {
        self.cache
            .lock()
            .map_err(|_| MintError::Failed("the token cache's lock is poisoned".into()))
    }

    /// Mints a token for `repo` with `permissions`, with no cache.
    async fn mint(
        &self,
        repo: &Repository,
        permissions: Permissions,
    ) -> Result<InstallationToken, MintError> {
        let answer = self.request(repo, permissions).await?;
        match answer.status {
            201 | 200 => {
                checked_grant(&answer, std::slice::from_ref(repo), permissions).map_err(|error| {
                    match error {
                        GrantError::Unreadable(what) => MintError::Failed(format!(
                            "GitHub's answer minting a token for {} {what}",
                            self.hide(&repo.to_string())
                        )),
                        GrantError::Differs(differences) => MintError::Refused(format!(
                            "could not mint a {}: {}",
                            self.what(repo, permissions),
                            different_scope(&self.hidden_each(differences))
                        )),
                    }
                })
            }
            404 => Err(self.not_installed(repo)),
            422 if permissions == Permissions::METADATA => Err(self.not_installed(repo)),
            422 => {
                // Either the repo is not covered, or a permission is not
                // granted. A probe asks for metadata alone, which every
                // installation has: if it too is refused, the repo is not
                // covered.
                let probe = self.request(repo, Permissions::METADATA).await?;
                if probe.status == 422 {
                    Err(self.not_installed(repo))
                } else {
                    Err(MintError::Refused(self.failure(repo, permissions, &answer)))
                }
            }
            status @ 400..=499
                if !matches!(status, 401 | 408 | 429)
                    && !(status == 403 && answer.rate_limited) =>
            {
                Err(MintError::Refused(self.failure(repo, permissions, &answer)))
            }
            _ => Err(MintError::Failed(self.failure(repo, permissions, &answer))),
        }
    }

    /// Sends the mint request for `repo` with `permissions`.
    // design-basis:ganzir-github-app/operations-declare-their-access
    async fn request(
        &self,
        repo: &Repository,
        permissions: Permissions,
    ) -> Result<HttpAnswer, MintError> {
        if !repo.owner.eq_ignore_ascii_case(&self.installation.account) {
            return Err(self.not_installed(repo));
        }
        self.auth
            .post(
                &mint_path(self.installation.id),
                &mint_body(repo, permissions),
            )
            .await
            .map_err(|e| {
                MintError::Failed(format!(
                    "could not mint a {}: {}",
                    self.what(repo, permissions),
                    self.hide(&e)
                ))
            })
    }

    /// The error for a repository the installation doesn't cover.
    fn not_installed(&self, repo: &Repository) -> MintError {
        MintError::NotInstalled {
            repo: Hidden::new(repo.clone(), |text| self.hide(text)),
        }
    }

    /// `text`, printed without what this App hides.
    ///
    /// A text that holds a cached token is replaced whole, even as data, before a
    /// rule could change part of the token and leave the rest.
    // design-basis:ganzir-github-app/credentials-stay-out-of-output
    fn hidden(&self, mut text: String) -> Hidden<String> {
        let cache = self.cache.lock().unwrap_or_else(PoisonError::into_inner);
        let known = |token: &str| !token.is_empty() && text.contains(token);
        if cache.values().any(|token| known(token.expose())) {
            text = HIDDEN.into();
        }
        drop(cache);
        Hidden::new(text, |text| self.auth.hide(text))
    }

    fn hidden_each(&self, texts: Vec<String>) -> Vec<Hidden<String>> {
        texts.into_iter().map(|text| self.hidden(text)).collect()
    }

    /// The token a mint asked for, as an error may describe it.
    fn what(&self, repo: &Repository, permissions: Permissions) -> String {
        self.hide(&format!("{permissions} token for {repo}"))
    }

    /// The failure for a mint GitHub refused: the status and GitHub's message.
    fn failure(&self, repo: &Repository, permissions: Permissions, answer: &HttpAnswer) -> String {
        format!(
            "GitHub answered {} minting a {}: {}",
            answer.status,
            self.what(repo, permissions),
            self.hide(&github_message(answer))
        )
    }

    /// Checks coverage by minting and immediately dropping a metadata token.
    ///
    /// # Errors
    ///
    /// As [`GithubApp::token`]: `NotInstalled` when the installation does
    /// not cover `repo`.
    ///
    /// # Panics
    ///
    /// As [`GithubApp::token`].
    pub async fn probe(&self, repo: &Repository) -> Result<(), MintError> {
        self.mint(repo, Permissions::METADATA).await.map(drop)
    }

    /// Mints a fresh token and verifies every repository and permission granted.
    ///
    /// The returned token never comes from the cache and is never put there. It
    /// carries the grant GitHub issued for its lifetime. Like [`GithubApp::token`],
    /// each call drops every cached token too old to reuse.
    ///
    /// # Errors
    ///
    /// Returns [`FreshMintError`] for an empty scope, an unavailable repository,
    /// an unsuccessful or unreadable response, or a grant that differs from the request.
    ///
    /// # Panics
    ///
    /// Panics if the clock, the HTTP client or one of
    /// [your own hiding rules](AppAuth::with_hiding_rule) does, and outside a Tokio
    /// runtime with time enabled.
    // design-basis:ganzir-github-app/fresh-tokens-are-checked
    pub async fn mint_fresh(
        &self,
        repos: &[Repository],
        permissions: Permissions,
    ) -> Result<InstallationToken, FreshMintError> {
        drop(self.reusable());
        if repos.is_empty() {
            return Err(FreshMintError::EmptyScope);
        }
        if let Some(repo) = repos
            .iter()
            .find(|r| !r.owner.eq_ignore_ascii_case(&self.installation.account))
        {
            return Err(self.not_installed(repo).into());
        }
        let names: Vec<&str> = repos.iter().map(|r| r.name.as_str()).collect();
        let scope = self.hidden(format!(
            "{permissions} on {}",
            repos
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join(", ")
        ));
        let answer = self
            .auth
            .post(
                &mint_path(self.installation.id),
                &mint_request_body(&names, permissions),
            )
            .await
            .map_err(|reason| FreshMintError::Transport {
                scope: scope.clone(),
                reason: self.hidden(reason),
            })?;
        match answer.status {
            201 | 200 => checked_grant(&answer, repos, permissions).map_err(|error| match error {
                GrantError::Unreadable(what) => {
                    MintError::Failed(format!("GitHub's answer minting a token {what}")).into()
                }
                GrantError::Differs(differences) => {
                    FreshMintError::GrantMismatch(self.hidden_each(differences))
                }
            }),
            status => Err(FreshMintError::Http {
                scope,
                status,
                rate_limited: answer.rate_limited,
                message: self.hidden(github_message(&answer)),
            }),
        }
    }

    /// Clears cached tokens so the next request for each grant mints again.
    ///
    /// Tokens already held by callers remain valid until GitHub expires or
    /// revokes them.
    pub fn forget_tokens(&self) {
        if let Ok(mut cache) = self.cache.lock() {
            cache.clear();
        }
    }

    /// Drops `token` for `repo` and `permissions` from the cache, if it is still
    /// the one held.
    // design-basis:ganzir-github-app/tokens-are-reused
    pub fn drop_token(
        &self,
        repo: &Repository,
        permissions: Permissions,
        token: &Arc<InstallationToken>,
    ) {
        if let Ok(mut cache) = self.cache.lock() {
            let key = (repo.clone(), permissions);
            if cache.get(&key).is_some_and(|held| Arc::ptr_eq(held, token)) {
                cache.remove(&key);
            }
        }
    }
}

impl TokenSource for GithubApp {
    fn token<'a>(&'a self, repo: &'a Repository, permissions: Permissions) -> TokenFuture<'a> {
        Box::pin(GithubApp::token(self, repo, permissions))
    }

    fn mint_fresh<'a>(
        &'a self,
        repos: &'a [Repository],
        permissions: Permissions,
    ) -> FreshTokenFuture<'a> {
        Box::pin(GithubApp::mint_fresh(self, repos, permissions))
    }

    fn rejected(
        &self,
        repo: &Repository,
        permissions: Permissions,
        token: &Arc<InstallationToken>,
    ) {
        self.drop_token(repo, permissions, token);
    }

    fn hide(&self, text: &str) -> String {
        self.hidden(text.to_owned()).to_string()
    }
}

impl fmt::Debug for GithubApp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GithubApp")
            .field("app_id", &self.auth.app_id)
            .field("installation", &self.installation.id)
            .field("account", &self.hide(&self.installation.account))
            .finish_non_exhaustive()
    }
}

/// The path that mints a token for installation `id`.
pub fn mint_path(id: u64) -> String {
    format!("/app/installations/{id}/access_tokens")
}

/// Builds the request body for an installation token scoped to one repository.
///
/// # Examples
///
/// ```
/// use ganzir_github_app::{Level, Permission, Repository, mint_body, permissions};
///
/// let repo = Repository { owner: "octo".into(), name: "widgets".into() };
/// assert_eq!(
///     mint_body(&repo, permissions![(Permission::CONTENTS, Level::Write)]),
///     serde_json::json!({
///         "repositories": ["widgets"],
///         "permissions": {"contents": "write", "metadata": "read"},
///     })
/// );
/// ```
// design-basis:ganzir-github-app/operations-declare-their-access
pub fn mint_body(repo: &Repository, permissions: Permissions) -> Value {
    mint_request_body(&[&repo.name], permissions)
}

/// An RFC 3339 UTC time GitHub gives, `YYYY-MM-DDTHH:MM:SSZ` with optional
/// fractional seconds, in seconds since the Unix epoch.
///
/// ```
/// use ganzir_github_app::parse_utc;
///
/// assert_eq!(parse_utc("1970-01-01T00:00:00Z"), Some(0));
/// assert_eq!(parse_utc("2016-07-11T22:14:10Z"), Some(1_468_275_250));
/// assert_eq!(parse_utc("2016-07-11T22:14:10.123Z"), Some(1_468_275_250));
/// assert_eq!(parse_utc("2016-07-11 22:14:10"), None);
/// ```
pub fn parse_utc(text: &str) -> Option<u64> {
    let text = text.strip_suffix('Z')?;
    let (date, time) = text.split_once('T')?;
    let mut date = date.split('-');
    let year: i64 = date.next()?.parse().ok()?;
    let month: i64 = date.next()?.parse().ok()?;
    let day: i64 = date.next()?.parse().ok()?;
    if date.next().is_some() || !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    let time = time.split('.').next()?;
    let mut time = time.split(':');
    let hour: i64 = time.next()?.parse().ok()?;
    let minute: i64 = time.next()?.parse().ok()?;
    let second: i64 = time.next()?.parse().ok()?;
    if time.next().is_some() || hour > 23 || minute > 59 || second > 60 {
        return None;
    }
    // Days from the civil date (Howard Hinnant's algorithm).
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (month + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    u64::try_from(days * 86_400 + hour * 3_600 + minute * 60 + second).ok()
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

    use ganzir_http_client::{Header, Uncertain, WireRequest};
    use ganzir_http_client_tokio::{Dispatch, Incoming, SendError, Task};
    use serde_json::json;

    use super::*;
    use crate::{Level, LimitedSource, Permission, Repositories, permissions};

    const READ: Permissions = permissions![
        (Permission::CONTENTS, Level::Read),
        (Permission::ISSUES, Level::Read),
    ];
    const REORDERED_READ: Permissions = permissions![
        (Permission::ISSUES, Level::Read),
        (Permission::METADATA, Level::Read),
        (Permission::CONTENTS, Level::Read),
    ];
    const CONTENTS: Permissions = permissions![(Permission::CONTENTS, Level::Write)];
    const ISSUES: Permissions = permissions![(Permission::ISSUES, Level::Write)];
    const CHECKS: Permissions = permissions![(Permission::CHECKS, Level::Read)];
    use crate::key::tests::test_key;

    const NOW: u64 = 1_800_000_000;

    fn repo(owner: &str, name: &str) -> Repository {
        Repository {
            owner: owner.into(),
            name: name.into(),
        }
    }

    fn gadgets() -> Repository {
        repo("octo", "gadgets")
    }

    fn widgets() -> Repository {
        repo("octo", "widgets")
    }

    /// When a token minted at `now` expires: an hour later.
    fn rfc3339(secs: u64) -> String {
        // Only whole days and seconds within one, enough for the tests.
        let days = secs / 86_400;
        let rest = secs % 86_400;
        let base = parse_utc("2027-01-15T00:00:00Z").unwrap_or_default();
        let day = (days * 86_400).saturating_sub(base) / 86_400;
        format!(
            "2027-01-{:02}T{:02}:{:02}:{:02}Z",
            15 + day,
            rest / 3_600,
            rest % 3_600 / 60,
            rest % 60
        )
    }

    /// A stub GitHub: every mint answers with `answers` in turn, the last
    /// repeating, and is recorded. A token answer that reports no grant gets
    /// the one the request asked for, and `{jwt}` in an answer becomes the request's
    /// JWT. A redirect names a host that holds the JWT. Every GET loses its
    /// connection.
    struct Stub {
        answers: Mutex<Vec<(u16, String)>>,
        sent: Mutex<Vec<(String, Value)>>,
        mints: AtomicUsize,
        now: Arc<AtomicU64>,
        jwts: Mutex<Vec<String>>,
    }

    impl Stub {
        fn new(answers: &[(u16, &str)]) -> Arc<Self> {
            Arc::new(Self {
                answers: Mutex::new(
                    answers
                        .iter()
                        .rev()
                        .map(|(s, b)| (*s, (*b).to_owned()))
                        .collect(),
                ),
                sent: Mutex::new(Vec::new()),
                mints: AtomicUsize::new(0),
                now: Arc::new(AtomicU64::new(NOW)),
                jwts: Mutex::new(Vec::new()),
            })
        }

        fn minted(&self, token: &str, expires_at: u64) -> (u16, String) {
            (
                201,
                json!({"token": token, "expires_at": rfc3339(expires_at)}).to_string(),
            )
        }

        fn sent(&self) -> Vec<(String, Value)> {
            self.sent.lock().map(|s| s.clone()).unwrap_or_default()
        }
    }

    const API: &str = "https://api.github.com";

    /// The JWT `wire` was sent with.
    fn bearer(wire: &WireRequest) -> String {
        let mut headers = wire.headers().iter();
        let header = headers.find(|h| h.name() == "authorization").unwrap();
        let value = std::str::from_utf8(header.value()).unwrap();
        value.strip_prefix("Bearer ").unwrap().to_owned()
    }

    impl Client for Stub {
        fn send(&self, wire: WireRequest, _: Dispatch) -> Task<'_, Result<Incoming, SendError>> {
            Box::pin(async move {
                let lost = SendError::MayHaveBeenReceived(Uncertain::ConnectionLost);
                if wire.method() == "GET" {
                    return Err(lost);
                }
                let jwt = bearer(&wire);
                let path = wire.url().strip_prefix(API).unwrap().to_owned();
                let body_sent: Value = serde_json::from_slice(wire.body()).unwrap();
                let n = self.mints.fetch_add(1, Ordering::SeqCst);
                self.jwts.lock().unwrap().push(jwt.clone());
                self.sent.lock().unwrap().push((path, body_sent.clone()));
                // Let a concurrent caller run while this mint is in flight.
                tokio::task::yield_now().await;
                let mut answers = self.answers.lock().unwrap();
                let answer = if answers.len() > 1 {
                    answers.pop()
                } else {
                    answers.last().cloned()
                };
                let (status, body) = answer.ok_or(lost)?;
                let body = body.replace("{n}", &n.to_string()).replace("{jwt}", &jwt);
                let body = granting(body, &body_sent).into_bytes();
                let location = Header::new("location", format!("https://{jwt}/"));
                let redirected = (300..400).contains(&status);
                let headers = redirected.then_some(location).into_iter().collect();
                Ok(Incoming::complete(status, headers, body))
            })
        }
    }

    /// `answer`, with the grant `request` asks for if it has a token and none.
    fn granting(answer: String, request: &Value) -> String {
        let Ok(Value::Object(mut fields)) = serde_json::from_str(&answer) else {
            return answer;
        };
        if !fields.contains_key("token") || fields.contains_key("permissions") {
            return answer;
        }
        let repos: Vec<Value> = request["repositories"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(|name| json!({"full_name": format!("octo/{name}")}))
            .collect();
        fields.insert("permissions".into(), request["permissions"].clone());
        fields.insert("repositories".into(), repos.into());
        Value::Object(fields).to_string()
    }

    fn auth(stub: &Arc<Stub>) -> AppAuth {
        let now = Arc::clone(&stub.now);
        AppAuth::new(
            test_key(),
            42,
            Arc::clone(stub),
            API,
            Arc::new(move || now.load(Ordering::SeqCst)),
        )
    }

    fn app(stub: &Arc<Stub>) -> GithubApp {
        app_with(auth(stub))
    }

    fn app_with(auth: AppAuth) -> GithubApp {
        GithubApp::new(
            auth,
            Installation {
                id: 7,
                account: "octo".into(),
            },
        )
    }

    fn block_on<F: Future>(f: F) -> F::Output {
        tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .map(|rt| rt.block_on(f))
            .unwrap_or_else(|e| unreachable!("{e}"))
    }

    fn token_answer(stub: &Stub, expires_in: u64) -> (u16, String) {
        stub.minted("ghs_token{n}", NOW + expires_in)
    }

    #[test]
    fn a_mint_sends_the_body_to_the_installation() {
        let stub = Stub::new(&[]);
        let answer = token_answer(&stub, 3_600);
        *stub.answers.lock().unwrap_or_else(|e| e.into_inner()) = vec![answer];
        let token = block_on(app(&stub).token(&widgets(), READ)).expect("minted");
        assert_eq!(token.expose(), "ghs_token0");
        assert_eq!(token.expires_at(), NOW + 3_600);
        assert_eq!(
            stub.sent(),
            [(
                "/app/installations/7/access_tokens".to_owned(),
                mint_body(&widgets(), READ)
            )]
        );
    }

    #[test]
    fn a_limited_source_refuses_another_repo_permission_or_higher_level_before_minting() {
        let stub = Stub::new(&[(500, "{}")]);
        let source = LimitedSource::new(
            Arc::new(app(&stub)),
            Repositories::Only(vec![widgets()]),
            [READ],
        );
        for (repo, permissions) in [
            (gadgets(), READ),
            (widgets(), CHECKS),
            (widgets(), CONTENTS),
        ] {
            let error = block_on(source.token(&repo, permissions)).expect_err("outside the limit");
            assert!(matches!(error, MintError::Refused(_)));
            assert!(error.to_string().contains(&repo.to_string()));
            assert!(error.to_string().contains(&permissions.to_string()));
        }
        let error = block_on(source.mint_fresh(&[widgets(), gadgets()], READ))
            .expect_err("all repositories must be allowed");
        assert!(matches!(error, FreshMintError::Mint(MintError::Refused(_))));
        assert!(error.to_string().contains("octo/gadgets"));
        let error = block_on(source.mint_fresh(&[widgets()], CONTENTS))
            .expect_err("fresh grants must meet permission ceilings");
        assert!(matches!(error, FreshMintError::Mint(MintError::Refused(_))));
        assert_eq!(stub.mints.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn nested_limits_keep_both_repository_and_permission_checks() {
        let stub = Stub::new(&[]);
        *stub.answers.lock().unwrap() = vec![token_answer(&stub, 3_600)];
        let inner = LimitedSource::new(
            Arc::new(app(&stub)),
            Repositories::Except(vec![gadgets()]),
            [READ, CHECKS],
        );
        let outer = LimitedSource::new(
            Arc::new(inner),
            Repositories::Only(vec![widgets(), gadgets()]),
            [CONTENTS, READ],
        );
        for (repo, permissions) in [
            (gadgets(), READ),
            (widgets(), CONTENTS),
            (widgets(), CHECKS),
        ] {
            assert!(matches!(
                block_on(outer.token(&repo, permissions)),
                Err(MintError::Refused(_))
            ));
        }
        assert!(block_on(outer.token(&widgets(), READ)).is_ok());
        assert_eq!(stub.mints.load(Ordering::SeqCst), 1);
    }

    fn panic_any(message: &str) {
        assert!(message.is_empty(), "{message}");
    }

    #[test]
    fn a_second_call_within_validity_does_not_mint() {
        let stub = Stub::new(&[]);
        let answer = token_answer(&stub, 3_600);
        *stub.answers.lock().unwrap_or_else(|e| e.into_inner()) = vec![answer];
        let app = app(&stub);
        let first = block_on(app.token(&widgets(), READ)).expect("minted");
        stub.now.store(NOW + 3_600 - 301, Ordering::SeqCst);
        assert_eq!(READ, REORDERED_READ);
        let second = block_on(app.token(&widgets(), REORDERED_READ)).expect("cached");
        assert!(Arc::ptr_eq(&first, &second));
        assert_eq!(stub.mints.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn after_forget_tokens_the_next_token_for_a_cached_key_mints_again() {
        let stub = Stub::new(&[]);
        let answer = token_answer(&stub, 3_600);
        *stub.answers.lock().unwrap_or_else(|e| e.into_inner()) = vec![answer];
        let app = app(&stub);
        let first = block_on(app.token(&widgets(), READ)).expect("minted");
        let other_read = block_on(app.token(&gadgets(), READ)).expect("minted");
        assert_eq!(stub.mints.load(Ordering::SeqCst), 2);
        app.forget_tokens();
        let second = block_on(app.token(&widgets(), READ)).expect("minted again");
        assert!(!Arc::ptr_eq(&first, &second));
        assert_eq!(stub.mints.load(Ordering::SeqCst), 3);
        let again = block_on(app.token(&gadgets(), READ)).expect("minted again");
        assert!(!Arc::ptr_eq(&other_read, &again));
        assert_eq!(stub.mints.load(Ordering::SeqCst), 4);
        // The new tokens are cached as usual.
        let cached = block_on(app.token(&widgets(), READ)).expect("cached");
        assert!(Arc::ptr_eq(&second, &cached));
        assert_eq!(stub.mints.load(Ordering::SeqCst), 4);
    }

    #[test]
    fn a_token_with_under_five_minutes_left_is_minted_again() {
        let stub = Stub::new(&[]);
        let answer = token_answer(&stub, 3_600);
        *stub.answers.lock().unwrap_or_else(|e| e.into_inner()) = vec![answer];
        let app = app(&stub);
        let first = block_on(app.token(&widgets(), READ)).expect("minted");
        stub.now.store(NOW + 3_600 - 299, Ordering::SeqCst);
        let second = block_on(app.token(&widgets(), READ)).expect("minted again");
        assert!(!Arc::ptr_eq(&first, &second));
        assert_eq!(stub.mints.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn an_old_token_is_dropped_when_any_other_is_asked_for() {
        for fresh in [false, true] {
            let stub = Stub::new(&[]);
            *stub.answers.lock().unwrap() = vec![token_answer(&stub, 3_600)];
            let app = app(&stub);
            // Only the provider holds these two.
            let old = [READ, CONTENTS].map(|access| {
                Arc::downgrade(&block_on(app.token(&widgets(), access)).expect("minted"))
            });
            let in_use = block_on(app.token(&widgets(), ISSUES)).expect("minted");
            assert!(old.iter().all(|token| token.upgrade().is_some()));

            stub.now.store(NOW + 3_600 - 299, Ordering::SeqCst);
            if fresh {
                block_on(app.mint_fresh(&[gadgets()], READ)).expect("minted");
            } else {
                block_on(app.token(&gadgets(), READ)).expect("minted");
            }
            assert!(
                old.iter().all(|token| token.upgrade().is_none()),
                "fresh: {fresh}"
            );
            // The provider let go of this one too, and its user still has it.
            assert_eq!(Arc::strong_count(&in_use), 1);
            assert_eq!(in_use.expose(), "ghs_token2");
        }
    }

    #[test]
    fn a_token_is_kept_until_exactly_five_minutes_are_left() {
        let stub = Stub::new(&[]);
        *stub.answers.lock().unwrap() = vec![token_answer(&stub, 3_600)];
        let app = app(&stub);
        let token = Arc::downgrade(&block_on(app.token(&widgets(), READ)).expect("minted"));

        stub.now.store(NOW + 3_600 - 301, Ordering::SeqCst);
        block_on(app.token(&gadgets(), READ)).expect("minted");
        let reused = block_on(app.token(&widgets(), READ)).expect("cached");
        assert!(std::ptr::eq(Arc::as_ptr(&reused), token.as_ptr()));
        assert_eq!(stub.mints.load(Ordering::SeqCst), 2);
        drop(reused);

        stub.now.store(NOW + 3_600 - 300, Ordering::SeqCst);
        block_on(app.token(&gadgets(), READ)).expect("minted again");
        assert!(token.upgrade().is_none());
    }

    #[test]
    fn a_clock_set_forward_and_back_never_brings_a_dropped_token_back() {
        let stub = Stub::new(&[]);
        *stub.answers.lock().unwrap() = vec![token_answer(&stub, 3_600)];
        let app = app(&stub);
        let first = block_on(app.token(&widgets(), READ)).expect("minted");

        stub.now.store(NOW + 7_200, Ordering::SeqCst);
        block_on(app.token(&gadgets(), READ)).expect("minted");
        stub.now.store(NOW, Ordering::SeqCst);
        let second = block_on(app.token(&widgets(), READ)).expect("minted again");
        assert!(!Arc::ptr_eq(&first, &second));
        assert_eq!(stub.mints.load(Ordering::SeqCst), 3);
    }

    #[test]
    fn a_token_reused_under_a_clock_set_back_is_dropped_at_its_margin() {
        let stub = Stub::new(&[]);
        *stub.answers.lock().unwrap() = vec![token_answer(&stub, 3_600)];
        let app = app(&stub);
        let first = block_on(app.token(&widgets(), READ)).expect("minted");

        stub.now.store(NOW - 7_200, Ordering::SeqCst);
        let reused = block_on(app.token(&widgets(), READ)).expect("cached");
        assert!(Arc::ptr_eq(&first, &reused));
        stub.now.store(NOW + 3_600 - 300, Ordering::SeqCst);
        let second = block_on(app.token(&widgets(), READ)).expect("minted again");
        assert!(!Arc::ptr_eq(&first, &second));
        assert_eq!(stub.mints.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn each_repo_and_access_is_its_own_cache_entry() {
        let stub = Stub::new(&[]);
        let answer = token_answer(&stub, 3_600);
        *stub.answers.lock().unwrap_or_else(|e| e.into_inner()) = vec![answer];
        let app = app(&stub);
        for (repo, access) in [
            (widgets(), READ),
            (widgets(), CONTENTS),
            (repo("octo", "gadgets"), READ),
            (widgets(), READ),
        ] {
            block_on(app.token(&repo, access)).expect("minted");
        }
        assert_eq!(stub.mints.load(Ordering::SeqCst), 3);
    }

    #[test]
    fn a_401_drops_the_entry_so_the_next_call_mints() {
        let stub = Stub::new(&[]);
        let answer = token_answer(&stub, 3_600);
        *stub.answers.lock().unwrap_or_else(|e| e.into_inner()) = vec![answer];
        let app = app(&stub);
        let first = block_on(app.token(&widgets(), READ)).expect("minted");
        TokenSource::rejected(&app, &widgets(), READ, &first);
        let second = block_on(app.token(&widgets(), READ)).expect("minted again");
        assert!(!Arc::ptr_eq(&first, &second));
        // A stale rejection of the first token leaves the second in place.
        TokenSource::rejected(&app, &widgets(), READ, &first);
        let third = block_on(app.token(&widgets(), READ)).expect("cached");
        assert!(Arc::ptr_eq(&second, &third));
        assert_eq!(stub.mints.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn two_concurrent_calls_for_one_key_mint_once() {
        let stub = Stub::new(&[]);
        let answer = token_answer(&stub, 3_600);
        *stub.answers.lock().unwrap_or_else(|e| e.into_inner()) = vec![answer];
        let app = app(&stub);
        let repo = widgets();
        let (a, b) = block_on(async {
            tokio::join!(app.token(&repo, READ), app.token(&repo, REORDERED_READ))
        });
        assert!(Arc::ptr_eq(&a.expect("a"), &b.expect("b")));
        assert_eq!(stub.mints.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn a_probe_is_never_cached() {
        let stub = Stub::new(&[]);
        let answer = token_answer(&stub, 3_600);
        *stub.answers.lock().unwrap_or_else(|e| e.into_inner()) = vec![answer];
        let app = app(&stub);
        block_on(app.probe(&widgets())).expect("covered");
        block_on(app.probe(&widgets())).expect("covered");
        assert_eq!(stub.mints.load(Ordering::SeqCst), 2);
        assert_eq!(
            stub.sent().first().map(|s| s.1.clone()),
            Some(mint_body(&widgets(), Permissions::METADATA))
        );
    }

    #[test]
    fn a_404_is_not_installed() {
        let stub = Stub::new(&[(404, r#"{"message": "Not Found"}"#)]);
        assert_eq!(
            block_on(app(&stub).token(&widgets(), READ)).map(|_| ()),
            Err(MintError::NotInstalled {
                repo: widgets().into()
            })
        );
    }

    #[test]
    fn a_422_then_a_422_probe_is_not_installed() {
        for access in [CONTENTS, ISSUES] {
            let stub = Stub::new(&[(422, r#"{"message": "no"}"#)]);
            assert_eq!(
                block_on(app(&stub).token(&widgets(), access)).map(|_| ()),
                Err(MintError::NotInstalled {
                    repo: widgets().into()
                })
            );
            let sent = stub.sent();
            assert_eq!(sent.len(), 2);
            assert_eq!(
                sent.get(1).map(|s| &s.1),
                Some(&mint_body(&widgets(), Permissions::METADATA))
            );
        }
    }

    #[test]
    fn a_422_then_a_201_probe_fails_with_githubs_message() {
        for access in [CONTENTS, ISSUES] {
            let stub = Stub::new(&[]);
            let probe = token_answer(&stub, 3_600);
            *stub.answers.lock().unwrap_or_else(|e| e.into_inner()) = vec![
                probe,
                (
                    422,
                    r#"{"message": "The permissions requested are not granted to this installation."}"#
                        .into(),
                ),
            ];
            match block_on(app(&stub).token(&widgets(), access)) {
                Err(MintError::Refused(e)) => {
                    assert!(e.contains("422"), "{e}");
                    assert!(e.contains("not granted to this installation"), "{e}");
                    assert!(!e.contains("ghs_"), "{e}");
                }
                other => panic_any(&format!("{other:?}")),
            }
        }
    }

    #[test]
    fn issue_mints_handle_404_and_transient_failures_without_probing() {
        for (status, expected) in [(404, "not installed"), (500, "failed")] {
            let stub = Stub::new(&[(status, "{}")]);
            let result = block_on(app(&stub).token(&widgets(), ISSUES));
            match (result, expected) {
                (Err(MintError::NotInstalled { .. }), "not installed")
                | (Err(MintError::Failed(_)), "failed") => {}
                (other, _) => panic_any(&format!("{status}: {other:?}")),
            }
            assert_eq!(stub.mints.load(Ordering::SeqCst), 1);
        }
        let stub = Stub::new(&[]);
        assert!(matches!(
            block_on(app(&stub).token(&widgets(), ISSUES)),
            Err(MintError::Failed(_))
        ));
    }

    /// Answers every mint with a 403 that has this header.
    struct Forbids(&'static str, &'static str);

    impl Client for Forbids {
        fn send(&self, _: WireRequest, _: Dispatch) -> Task<'_, Result<Incoming, SendError>> {
            let header = Header::new(self.0, self.1);
            let body = br#"{"message": "no"}"#.to_vec();
            Box::pin(async { Ok(Incoming::complete(403, vec![header], body)) })
        }
    }

    #[test]
    fn a_throttled_403_is_told_apart_from_a_refusal() {
        for (name, value, throttled) in [
            ("x-ratelimit-remaining", "10", false),
            ("x-ratelimit-remaining", "0", true),
            ("Retry-After", "60", true),
        ] {
            let client = Forbids(name, value);
            let app = app_with(AppAuth::new(test_key(), 42, client, API, system_clock()));
            let error = block_on(app.token(&widgets(), READ)).expect_err("403");
            assert_eq!(matches!(error, MintError::Failed(_)), throttled);
            assert_eq!(matches!(error, MintError::Refused(_)), !throttled);
            let fresh = block_on(app.mint_fresh(&[widgets()], READ)).expect_err("403");
            assert!(
                matches!(
                    fresh,
                    FreshMintError::Http { status: 403, rate_limited, .. }
                        if rate_limited == throttled
                ),
                "{fresh:?}"
            );
        }
    }

    #[test]
    fn another_owner_is_not_installed_with_no_request() {
        let stub = Stub::new(&[(500, "{}")]);
        let other = repo("someone-else", "widgets");
        assert_eq!(
            block_on(app(&stub).token(&other, READ)).map(|_| ()),
            Err(MintError::NotInstalled { repo: other.into() })
        );
        assert_eq!(stub.mints.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn a_failure_never_holds_a_token_jwt_or_key() {
        let stub = Stub::new(&[(500, r#"{"message": "boom"}"#)]);
        let app = app(&stub);
        let failed = block_on(app.token(&widgets(), READ)).map(|_| ());
        let stub_ok = Stub::new(&[(201, r#"{"token": "ghs_leak", "expires_at": "nonsense"}"#)]);
        let app_ok = self::app(&stub_ok);
        let unreadable = block_on(app_ok.token(&widgets(), READ)).map(|_| ());
        let stub_bad = Stub::new(&[(201, "ghs_leak not json")]);
        let app_bad = self::app(&stub_bad);
        let unparsed = block_on(app_bad.token(&widgets(), READ)).map(|_| ());
        let jwts: Vec<String> = [&stub, &stub_ok, &stub_bad]
            .iter()
            .flat_map(|s| s.jwts.lock().map(|j| j.clone()).unwrap_or_default())
            .collect();
        assert_eq!(jwts.len(), 3);
        let pem_line: String = crate::key::tests::TEST_PEM
            .lines()
            .nth(1)
            .unwrap_or_default()
            .into();
        for shown in [
            format!("{failed:?}"),
            format!("{unreadable:?}"),
            format!("{unparsed:?}"),
            format!("{app:?}"),
            failed.err().map(|e| e.to_string()).unwrap_or_default(),
        ] {
            assert!(!shown.contains("ghs_leak"), "{shown}");
            assert!(!shown.contains(&pem_line), "{shown}");
            for jwt in &jwts {
                assert!(!shown.contains(jwt.as_str()), "{shown}");
            }
        }
        assert!(format!("{app:?}").contains("app_id: 42"));
    }

    fn fresh_answer(permissions: Value, repos: &[&str]) -> (u16, String) {
        let repositories: Vec<_> = repos
            .iter()
            .map(|repo| json!({"full_name": repo}))
            .collect();
        (
            201,
            json!({
                "token": "ghs_read{n}",
                "expires_at": rfc3339(NOW + 3_600),
                "permissions": permissions,
                "repositories": repositories,
            })
            .to_string(),
        )
    }

    #[test]
    fn a_token_whose_grant_differs_is_refused_and_never_cached() {
        let exact = json!({"contents": "read", "metadata": "read", "issues": "read"});
        let wider = json!({"contents": "write", "metadata": "read", "issues": "read"});
        let extra =
            json!({"contents": "read", "metadata": "read", "issues": "read", "checks": "read"});
        let narrower = json!({"contents": "read", "metadata": "read"});
        for (permissions, repos, difference) in [
            (
                &wider,
                vec!["octo/widgets"],
                "contents is write, expected read",
            ),
            (&extra, vec!["octo/widgets"], "checks is granted (read)"),
            (&narrower, vec!["octo/widgets"], "issues is missing"),
            (
                &exact,
                vec!["octo/widgets", "octo/gadgets"],
                "repo octo/gadgets was granted",
            ),
            (&exact, vec![], "repo octo/widgets is missing"),
        ] {
            let stub = Stub::new(&[]);
            *stub.answers.lock().unwrap() = vec![
                fresh_answer(exact.clone(), &["octo/widgets"]),
                fresh_answer(permissions.clone(), &repos),
            ];
            let app = app(&stub);
            let error = block_on(app.token(&widgets(), READ)).expect_err(difference);
            assert!(matches!(&error, MintError::Refused(_)), "{error:?}");
            assert!(error.to_string().contains(difference), "{error}");
            assert!(!format!("{error:?}").contains("ghs_"), "{error:?}");
            // The refused token was not kept: the next call mints another.
            let token = block_on(app.token(&widgets(), READ)).expect("an exact grant");
            assert_eq!(token.expose(), "ghs_read1");
        }
    }

    #[test]
    fn a_fresh_token_is_verified_and_never_cached() {
        let stub = Stub::new(&[]);
        let permissions = json!({"contents": "read", "metadata": "read", "issues": "read"});
        *stub.answers.lock().unwrap() = vec![fresh_answer(
            permissions.clone(),
            &["OCTO/Gadgets", "octo/widgets"],
        )];
        let app = app(&stub);
        let repos = [widgets(), gadgets()];
        let first = block_on(app.mint_fresh(&repos, READ)).expect("minted");
        assert_eq!(first.expose(), "ghs_read0");
        assert_eq!(first.expires_at(), NOW + 3_600);
        let second = block_on(app.mint_fresh(&repos, READ)).expect("minted again");
        assert_eq!(second.expose(), "ghs_read1");
        assert_eq!(
            stub.sent(),
            vec![
                (
                    mint_path(7),
                    json!({"repositories": ["widgets", "gadgets"], "permissions": permissions})
                );
                2
            ],
        );
    }

    #[test]
    fn a_fresh_token_is_refused_with_every_grant_difference() {
        let stub = Stub::new(&[]);
        *stub.answers.lock().unwrap() = vec![fresh_answer(
            json!({"checks": "read", "contents": "write", "metadata": "read"}),
            &["octo/widgets", "octo/extra", "octo/ghs_read0"],
        )];
        let error = block_on(app(&stub).mint_fresh(&[widgets(), gadgets()], READ))
            .expect_err("wrong grant");
        for rendered in [error.to_string(), format!("{error:?}")] {
            assert!(!rendered.contains("ghs_read0"));
        }
        assert_eq!(
            error,
            FreshMintError::GrantMismatch(
                [
                    "checks is granted (read), and was not asked for",
                    "contents is write, expected read",
                    "issues is missing, expected read",
                    "repo octo/gadgets is missing",
                    "repo octo/extra was granted, and was not asked for",
                    "repo octo/<redacted> was granted, and was not asked for",
                ]
                .map(|difference| difference.to_owned().into())
                .into()
            )
        );
    }

    #[test]
    fn a_fresh_token_for_another_owner_or_no_repos_sends_nothing() {
        let stub = Stub::new(&[(500, "{}")]);
        let app = app(&stub);
        let other = repo("someone-else", "widgets");
        assert_eq!(
            block_on(app.mint_fresh(&[widgets(), other.clone()], READ)).map(|_| ()),
            Err(FreshMintError::Mint(MintError::NotInstalled {
                repo: other.into()
            }))
        );
        assert!(matches!(
            block_on(app.mint_fresh(&[], READ)),
            Err(FreshMintError::EmptyScope)
        ));
        assert_eq!(stub.mints.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn the_ready_made_rule_hides_credentials_echoed_by_github() {
        let jwt = test_key().jwt(42, NOW).unwrap();
        let pem = crate::key::tests::TEST_PEM;
        for secret in ["ghs_sensitive", jwt.expose(), pem] {
            let body = json!({"message": format!("GitHub echoed {secret}")}).to_string();
            let stub = Stub::new(&[(503, &body)]);
            let source = LimitedSource::new(
                Arc::new(app_with(
                    auth(&stub).with_hiding_rule(crate::redact_credentials),
                )),
                Repositories::Only(vec![widgets()]),
                [READ],
            );
            let error = block_on(source.token(&widgets(), READ)).expect_err("503");
            let fresh = block_on(source.mint_fresh(&[widgets()], READ)).expect_err("503");
            let answer = HttpAnswer {
                status: 503,
                body,
                rate_limited: false,
                repeated_json_key: false,
            };
            for rendered in [
                error.to_string(),
                format!("{error:?}"),
                fresh.to_string(),
                format!("{fresh:?}"),
                format!("{answer:?}"),
            ] {
                assert!(!rendered.contains(secret));
                assert!(!rendered.contains("PRIVATE KEY"));
            }
        }
    }

    /// A rule of the application's own: it hides a customer's name.
    fn hide_customer(text: &str) -> String {
        text.replace("octo", "a customer")
    }

    /// The App with the ready-made rule, with the application's own, and with none.
    fn every_choice_of_rule(stub: &Arc<Stub>) -> [(&'static str, GithubApp); 3] {
        [
            (
                "ready-made",
                app_with(auth(stub).with_hiding_rule(crate::redact_credentials)),
            ),
            ("own", app_with(auth(stub).with_hiding_rule(hide_customer))),
            ("none", app(stub)),
        ]
    }

    #[test]
    fn known_credentials_are_hidden_whatever_rule_the_application_chose() {
        // Of no shape the ready-made rule knows. The application's own rule changes
        // part of each, so it must not run first.
        const CACHED: &str = "octo-cached-secret";
        const OWN: &str = "octo-own-secret";
        let holds_one = |text: &str| text.contains("secret") || text.contains("eyJ");
        for choice in 0..3 {
            let stub = Stub::new(&[]);
            let (rule, app) = every_choice_of_rule(&stub).into_iter().nth(choice).unwrap();
            *stub.answers.lock().unwrap() = vec![stub.minted(CACHED, NOW + 3_600)];
            block_on(app.token(&widgets(), READ)).expect("minted");

            let mut texts = Vec::new();
            for secret in ["{jwt}", CACHED, OWN] {
                let message = format!("no access for {secret}");
                let refusal = json!({"message": message, "token": OWN, "permissions": {}});
                let other_grant = json!({
                    "token": OWN,
                    "expires_at": rfc3339(NOW + 3_600),
                    "permissions": {(secret): "read"},
                    "repositories": [{"full_name": format!("octo/{secret}")}],
                });
                for (status, body) in [
                    (403, refusal.to_string()),
                    (503, refusal.to_string()),
                    (201, other_grant.to_string()),
                    (307, refusal.to_string()),
                ] {
                    *stub.answers.lock().unwrap() = vec![(status, body)];
                    let reused = block_on(app.token(&gadgets(), READ)).expect_err("refused");
                    let fresh = block_on(app.mint_fresh(&[gadgets()], READ)).expect_err("refused");
                    texts.extend([
                        reused.to_string(),
                        format!("{reused:?}"),
                        fresh.to_string(),
                        format!("{fresh:?}"),
                    ]);
                    // It isn't in the data either.
                    match fresh {
                        FreshMintError::Http { message, .. } => texts.push(message.into_inner()),
                        FreshMintError::GrantMismatch(differences) => {
                            let differences = differences.into_iter().map(Hidden::into_inner);
                            texts.push(differences.collect::<Vec<_>>().join("; "));
                        }
                        other => panic_any(&format!("{other:?}")),
                    }
                }
            }
            texts.push(app.hide(&format!("said {CACHED}")));
            for text in &texts {
                assert!(!holds_one(text), "{rule}: {text}");
                assert!(text.contains(HIDDEN), "{rule}: {text}");
            }
        }
    }

    #[test]
    fn what_else_is_hidden_is_the_applications_choice() {
        // Looks like one of GitHub's, and this App never handled it.
        let body = json!({"message": "octo may not use ghp_someone"}).to_string();
        let stub = Stub::new(&[(403, &body)]);
        for (rule, app) in every_choice_of_rule(&stub) {
            let error = block_on(app.token(&widgets(), CONTENTS)).expect_err("403");
            let said = match rule {
                "ready-made" => "token for octo/widgets: <redacted>",
                "own" => "token for a customer/widgets: a customer may not use ghp_someone",
                _ => "token for octo/widgets: octo may not use ghp_someone",
            };
            assert_eq!(
                error.to_string(),
                format!("GitHub answered 403 minting a contents: write, metadata: read {said}")
            );
        }
    }

    #[test]
    fn rules_run_in_the_order_they_were_added() {
        let auth = auth(&Stub::new(&[]))
            .with_hiding_rule(|text| text.replace("acme", "a customer"))
            .with_hiding_rule(|text| text.replace("customer", "client"));
        assert_eq!(auth.hide("acme/shop"), "a client/shop");
    }

    #[test]
    fn the_applications_rule_runs_over_every_error() {
        let rule =
            |stub: &Arc<Stub>| Arc::new(app_with(auth(stub).with_hiding_rule(hide_customer)));
        let other = repo("octo-labs", "widgets");
        let mut errors: Vec<String> = Vec::new();
        for (status, body) in [
            (404, "{}"),
            (422, r#"{"message": "octo said no"}"#),
            (403, r#"{"message": "octo said no"}"#),
            (500, r#"{"message": "octo is down"}"#),
            (201, r#"{"token": "t0ken", "expires_at": "never"}"#),
            (
                201,
                r#"{"token": "t0ken", "expires_at": "2099-01-01T00:00:00Z", "permissions": {},
                    "repositories": [{"full_name": "octo/other"}]}"#,
            ),
        ] {
            let stub = Stub::new(&[(status, body)]);
            let app = rule(&stub);
            let limited = LimitedSource::new(
                Arc::clone(&app) as Arc<dyn TokenSource>,
                Repositories::Only(vec![gadgets()]),
                [READ],
            );
            for result in [
                block_on(app.token(&widgets(), READ)),
                block_on(app.token(&other, READ)),
                block_on(limited.token(&widgets(), READ)),
            ] {
                let error = result.expect_err("refused");
                errors.extend([error.to_string(), format!("{error:?}")]);
            }
            for result in [
                block_on(app.mint_fresh(&[widgets()], READ)),
                block_on(app.mint_fresh(std::slice::from_ref(&other), READ)),
                block_on(limited.mint_fresh(&[widgets()], READ)),
            ] {
                let error = result.expect_err("refused");
                errors.extend([error.to_string(), format!("{error:?}")]);
            }
            let covered = crate::startup::check_coverage([widgets(), other.clone()], |repo| {
                block_on(app.probe(repo))
            });
            errors.push(format!("{:?}", covered.expect_err("refused")));
            errors.push(format!("{app:?}"));
            let answer = || {
                Ok(HttpAnswer {
                    status,
                    body: body.to_owned(),
                    rate_limited: false,
                    repeated_json_key: false,
                })
            };
            for found in [Err("octo did not answer".to_owned()), answer()] {
                let hide = |text: &str| app.hide(text);
                let installed =
                    crate::startup::repository_installation(&widgets(), |_| found.clone(), hide);
                errors.push(format!("{:?}", installed.expect_err("refused")));
            }
        }
        // The error names the path, and every GET of `Stub`'s loses its connection.
        let app = rule(&Stub::new(&[]));
        errors.push(block_on(app.auth.get("/repos/octo/widgets")).expect_err("no answer"));
        for error in errors {
            assert!(!error.contains("octo"), "{error}");
        }
    }

    #[test]
    fn an_answer_with_no_readable_expiry_gives_no_token() {
        // The grant is right, and only the time is wrong.
        let body = |expires_at: &str| {
            json!({
                "token": "t0ken",
                "expires_at": expires_at,
                "permissions": {"contents": "read", "issues": "read", "metadata": "read"},
                "repositories": [{"full_name": "octo/widgets"}],
            })
            .to_string()
        };
        let good = body("2099-01-01T00:00:00Z");
        block_on(app(&Stub::new(&[(201, &good)])).token(&widgets(), READ)).expect("readable");
        let bad = body("in an hour");
        let app = app(&Stub::new(&[(201, &bad)]));
        let reused = block_on(app.token(&widgets(), READ)).expect_err("no expiry");
        assert!(matches!(reused, MintError::Failed(_)), "{reused:?}");
        block_on(app.mint_fresh(&[widgets()], READ)).expect_err("no expiry");
    }

    #[test]
    fn a_fresh_grant_cannot_hide_an_elevated_permission_behind_a_duplicate() {
        let stub = Stub::new(&[(
            201,
            r#"{
            "token": "ghs_unusable",
            "expires_at": "2027-01-15T09:00:00Z",
            "permissions": {"contents": "write", "contents": "read", "issues": "read", "metadata": "read"},
            "repositories": [{"full_name": "octo/widgets"}]
        }"#,
        )]);
        let error =
            block_on(app(&stub).mint_fresh(&[widgets()], READ)).expect_err("ambiguous grant");
        assert_eq!(
            error.to_string(),
            "GitHub's answer minting a token contains a repeated JSON object key"
        );
        assert!(!format!("{error:?}").contains("ghs_unusable"));
    }

    #[test]
    fn a_grant_with_a_repeated_key_in_ignored_data_gives_no_token() {
        let stub = Stub::new(&[(
            201,
            r#"{
                "token": "ghs_unusable",
                "expires_at": "2099-01-01T00:00:00Z",
                "permissions": {"contents":"read","issues":"read","metadata":"read"},
                "repositories": [{"full_name":"octo/widgets","details":{"id":1,"id":2}}]
            }"#,
        )]);
        let app = app(&stub);
        let error = block_on(app.token(&widgets(), READ)).expect_err("ambiguous grant");
        assert!(matches!(error, MintError::Failed(_)));
        assert!(error.to_string().contains("repeated JSON object key"));
        assert!(!format!("{error:?}").contains("ghs_unusable"));
    }

    #[test]
    fn utc_times_parse() {
        assert_eq!(parse_utc("2026-11-30T12:00:00Z"), Some(1_796_040_000));
        assert_eq!(parse_utc("2000-02-29T00:00:00Z"), Some(951_782_400));
        for bad in [
            "",
            "2026-11-30T12:00:00",
            "2026-13-01T00:00:00Z",
            "x-y-zT1:2:3Z",
        ] {
            assert_eq!(parse_utc(bad), None, "{bad}");
        }
    }
}
