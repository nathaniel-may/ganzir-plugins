# GitHub App tokens

This library lets your application act on GitHub as a [GitHub App](https://docs.github.com/en/apps/overview), with a token for each operation that allows only what that operation needs. It keeps the App's private key out of your logs and errors. It can also give an agent or another process a token of its own, so that never needs the key.

The [design basis](docs/design-basis/) says what you can rely on and what you can't, and the [glossary](../../docs/plugins/design-basis/glossary.md) defines the terms.

| Crate | What it holds |
| --- | --- |
| `ganzir-github-app` | Minting, limiting and checking tokens, and the startup checks. It needs Tokio. It sends its requests through [the HTTP client you give it](#choose-the-http-client). |
| `ganzir-github-permissions` | Repositories and permission sets. It is `no_std`, and `ganzir-github-app` re-exports it. |

## Set up GitHub first

1. **[Register a GitHub App](https://docs.github.com/en/apps/creating-github-apps/registering-a-github-app/registering-a-github-app).** You need its App ID. If your application receives no webhooks, turn them off.
2. **Choose its repository permissions.** They are the most that any token can have, so choose what all your operations need together and nothing more. If you add one later, the account has to approve it before a token can use it.
3. **[Generate a private key](https://docs.github.com/en/apps/creating-github-apps/authenticating-with-a-github-app/managing-private-keys-for-github-apps).** GitHub gives you a `.pem` file once. The key doesn't expire, and it can act on every repository the App is installed on. Keep it where your application can read it and your agents can't.
4. **[Install the App](https://docs.github.com/en/apps/using-github-apps/installing-your-own-github-app)** on the account that owns the repositories. Pick *Only select repositories*.

## Mint a token for one operation

Declare each operation’s permitted sets next to its code. Select one exact set per Request. A set that lists a permission twice doesn’t compile. See the [GitHub plugin family](../ganzir-github/README.md) for typed Requests and a complete example.

The example makes one HTTP client, and uses it for the App and for the HTTP plugin. So there is one set of certificates and proxies to look after. Besides this crate, it uses `ganzir-config` for `Secret`, `ganzir-http-client`, `ganzir-http-client-tokio`, Reqwest and Tokio.

```rust,no_run
use std::{error::Error, sync::Arc};

use ganzir_github_app::{
    AppAuth, AppKey, CONNECT_TIMEOUT, GithubApp, Level, Permission, Permissions, READ_TIMEOUT,
    Repository, TokenSource, permissions, startup, system_clock,
};
use ganzir_config::Secret;
use ganzir_http_client::Settings;
use ganzir_http_client_tokio::{NoLogins, Reqwest, reqwest};

/// What labelling an issue needs.
const LABEL_ISSUE: Permissions = permissions![(Permission::ISSUES, Level::Write)];

async fn label_issue(tokens: &dyn TokenSource, repo: &Repository) -> Result<(), Box<dyn Error>> {
    let token = tokens.token(repo, LABEL_ISSUE).await?;
    // Build your GitHub client with `token.expose()` and make the call.
    let unauthorized = false; // Did GitHub answer the call with a 401?
    if unauthorized {
        // The next request for this access mints a new token.
        tokens.rejected(repo, LABEL_ISSUE, &token);
    }
    Ok(())
}

fn main() -> Result<(), Box<dyn Error>> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let repo = Repository { owner: "octo".into(), name: "widgets".into() };

    let client = Arc::new(Reqwest::new(
        reqwest::Client::builder()
            .connect_timeout(CONNECT_TIMEOUT)
            .read_timeout(READ_TIMEOUT),
    )?);
    // For the rest of your application. Add it to your Ganzir `App`.
    let _http = ganzir_http_client_tokio::plugin(
        Arc::clone(&client),
        NoLogins,
        Settings::default(),
    );

    let pem = Secret::new(std::fs::read_to_string("/run/secrets/github-app.pem")?);
    let auth = AppAuth::new(
        AppKey::from_pem(pem)?,
        123_456, // The App ID.
        client,
        "https://api.github.com",
        system_clock(),
    );
    let installation = startup::repository_installation(
        &repo,
        |path| runtime.block_on(auth.get(path)),
        |text| auth.hide(text),
    )?;
    let app = GithubApp::new(auth, installation);

    runtime.block_on(label_issue(&app, &repo))
}
```

Ask for a token every time an operation runs. The library reuses one while more than five minutes of it remain, and mints another after that. It drops a token too old to reuse the next time you ask for any token. It doesn't see your calls to GitHub, so report a 401 with `rejected`, as above. Whether to repeat the call is up to you.

Every token is checked before you get it. If GitHub reports a grant that differs from the one you asked for, you get `MintError::Refused` and no token. Asking again won't help, as it might after `MintError::Failed`. If `Failed` keeps coming, `mint_fresh` tells you more: its `FreshMintError::Http` has GitHub's status, and a 401 means that GitHub doesn't accept the key.

A `GithubApp` serves one installation. If your App is installed on several accounts, make one for each.

## Choose what else is hidden

The library's errors never hold the key, which it never sends. Nor do they hold the JWT or the tokens of the request they report, or a token the `GithubApp` still keeps for reuse, even when GitHub's message repeats one. It doesn't guess at anything else. Say what else is secret with a hiding rule, a function that takes a text and returns what may be shown of it:

```rust,no_run
use ganzir_github_app::{AppAuth, redact_credentials};

fn with_rules(auth: AppAuth) -> AppAuth {
    auth.with_hiding_rule(redact_credentials)
        .with_hiding_rule(|text| text.replace("acme-corp", "a customer"))
}
```

`redact_credentials` is a ready-made rule. It replaces the whole text if any of it looks like a credential GitHub uses. A commit id looks like one too, so add the rule only if losing such a message is fine. Rules run in the order you add them.

A rule changes what is printed, and never what is true. An error such as `MintError::NotInstalled` holds the repository as a `Hidden<Repository>`: it prints what your rules left, and your code can act on the true one, which `*repo` and `into_inner` give. What the startup checks find works the same way.

Your own GitHub client reports errors that the library never sees. Pass those through `TokenSource::hide`, which hides every token still in the cache and then runs your rules. It can't recognise a token from `mint_fresh`, which is never cached, or one that has left the cache. So call it before `rejected`. A token with five minutes or less left also leaves the cache when any part of your application asks for a token, so add the `redact_credentials` rule if an operation can still be using one by then.

The rules don't run over your HTTP client's logs. `Reqwest` from `ganzir-http-client-tokio` has nothing for them to hide: over HTTP/1.1 it logs the address it connects to, and no path, header or body, so neither a credential nor a repository's name.

## Limit part of your application

Code that holds the `GithubApp` can mint anything the installation allows. Give code that needs less a `LimitedSource` instead. It refuses any other repository or permission before GitHub is asked.

```rust
use std::sync::Arc;

use ganzir_github_app::{
    Level, LimitedSource, Permission, Permissions, Repositories, Repository, TokenSource,
    permissions,
};

const READ: Permissions = permissions![
    (Permission::CONTENTS, Level::Read),
    (Permission::ISSUES, Level::Read),
];

/// What the part that reads issues from strangers gets.
fn read_only(app: Arc<dyn TokenSource>, repo: Repository) -> LimitedSource {
    LimitedSource::new(app, Repositories::Only(vec![repo]), [READ])
}
```

One of the sets you list has to cover the whole request. Two that each cover half don't add up. You can limit a limited source again, which can only narrow it.

## Hand a token to an agent or another process

Give it a fresh token, and never the key. `mint_fresh` mints a new token each time, for one or more repositories, so it has its full hour. If the grant differs from what you asked for, the error lists every difference.

```rust,no_run
use std::{
    error::Error,
    io::Write,
    process::{Child, Command, Stdio},
};

use ganzir_github_app::{InstallationToken, Permissions, Repository, TokenSource};

/// Starts an agent that can do only what `access` allows, on `repos`.
async fn start_agent(
    tokens: &dyn TokenSource,
    repos: &[Repository],
    access: Permissions,
) -> Result<Child, Box<dyn Error>> {
    let token = tokens.mint_fresh(repos, access).await?;
    Ok(spawn_with(&token)?)
}

/// Passes the token on stdin, so it isn't on the command line or in a file.
fn spawn_with(token: &InstallationToken) -> std::io::Result<Child> {
    let mut agent = Command::new("my-agent").stdin(Stdio::piped()).spawn()?;
    if let Some(mut stdin) = agent.stdin.take() {
        writeln!(stdin, "{}", token.expose())?;
    }
    Ok(agent)
}
```

Pass in the limited source from the previous section with its `READ` set, and the agent can't change a repository, whatever it is tricked into trying.

- **You can't narrow a token or take it back.** Whoever has the text can use it until it expires, an hour after it was minted. This library doesn't revoke tokens.
- **A running agent needs another token before then.** `expires_at` says when.
- **GitHub's permissions are coarse.** *Pull requests: write* covers commenting, editing and closing. *Contents: write* covers both merging and pushing. Nothing here can separate them.
- **Printing a token gives a placeholder.** `expose` gives the real text, so be careful where that goes.

## Check at startup

The checks tell you what GitHub says about your App and its installation, and you decide what is fatal. This application only warns when the App is installed on every repository, and treats everything else as fatal.

```rust,no_run
use std::error::Error;

use ganzir_github_app::{
    AppAuth, GithubApp, Level, Permission, Permissions, Repository, permissions, startup,
};
use tokio::runtime::Runtime;

/// What all the operations need together.
const NEEDED: Permissions = permissions![
    (Permission::CONTENTS, Level::Read),
    (Permission::ISSUES, Level::Write),
];

fn connect(
    runtime: &Runtime,
    auth: AppAuth,
    first: &Repository,
    others: Vec<Repository>,
) -> Result<GithubApp, Box<dyn Error>> {
    let get = |path: &str| runtime.block_on(auth.get(path));
    let hide = |text: &str| auth.hide(text);
    println!("acting as {}", startup::app_slug(get, hide)?);
    let installation = startup::repository_installation(first, get, hide)?;

    let found = startup::check_installation(installation.id, NEEDED, get, hide)?;
    if !found.permission_differences.is_empty() {
        let differences = found.permission_differences.iter().map(ToString::to_string);
        return Err(differences.collect::<Vec<_>>().join("; ").into());
    }
    if found.repository_selection.is_some_and(|selection| *selection == "all") {
        eprintln!("warning: the App is installed on every repository");
    }
    if let Some(since) = found.suspended_at {
        return Err(format!("the installation has been suspended since {since}").into());
    }

    let app = GithubApp::new(auth, installation);
    startup::check_coverage(others, |repo| runtime.block_on(app.probe(repo)))?;
    Ok(app)
}
```

Run the checks before you enter the runtime, because they block. Someone can change the installation while your application runs, so treat a refused mint as possible at any time. To look again later, make a second `AppAuth` from the same key and run the checks with it.

## Choose the HTTP client

Only the requests made as the App go through this library: the mints and the startup checks. They go through the `ganzir_http_client_tokio::Client` you pass to `AppAuth::new`, directly and not through the HTTP plugin, because the answer to a mint holds a token and no Message may. Pass it by value, or pass an `Arc` of one you share.

This library keeps these rules for each request, whichever client you choose:

- **One host.** The JWT goes only to the address you gave. The library follows no redirect: one is an answer like any other, and nothing is sent to the address it names. GitHub redirects a request that names a renamed repository, so `startup::repository_installation` then says to use the new name.
- **One deadline.** A request has `REQUEST_TIMEOUT`, 90 seconds, for everything: connecting and reading the answer. Set the shorter `CONNECT_TIMEOUT` and `READ_TIMEOUT` on the client, as in the first example, because the library can't. A client that keeps idle connections can also find one dead after the machine slept, and the request then waits for a time limit. If that matters, turn them off with `pool_max_idle_per_host(0)`.
- **One attempt.** A request that fails isn't sent again. Asking again for the token is up to you, and a token from a mint whose answer was lost harms nothing: nobody has it, and it expires.

`Reqwest` from `ganzir-http-client-tokio` is ready to use. If you write a `Client` of your own, don't let it follow redirects itself, or log what it sends or receives. Whoever has the JWT can act as your App until it expires, about nine minutes later, and the answer to a mint holds a new token.

## Test without GitHub

Turn on the `test-stub` feature under `[dev-dependencies]` only. `StubTokens` then stands in for the `GithubApp`. It mints nothing, and every token holds the text you give it.

```rust
use ganzir_github_app::{
    Level, Permission, Permissions, Repository, StubTokens, TokenSource, permissions,
};

const READ: Permissions = permissions![(Permission::ISSUES, Level::Read)];

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let widgets = Repository { owner: "octo".into(), name: "widgets".into() };
    let gadgets = Repository { owner: "octo".into(), name: "gadgets".into() };
    let tokens = StubTokens::new("not-a-real-token").not_installed(gadgets.clone());

    let token = tokens.token(&widgets, READ).await?;
    assert_eq!(token.expose(), "not-a-real-token");
    assert!(tokens.token(&gadgets, READ).await.is_err());

    // Your code should report a 401 once.
    tokens.rejected(&widgets, READ, &token);
    assert_eq!(tokens.rejections(), 1);
    Ok(())
}
```

`StubTokens` refuses `mint_fresh`. To test a hand-over, use a real `GithubApp` with `AppKey::for_tests` and a client that gives your own answers in place of GitHub's. This example also uses `serde_json`:

```rust
use ganzir_github_app::{
    AppAuth, AppKey, GithubApp, Installation, Level, Permission, Permissions, Repository,
    permissions, system_clock,
};
use ganzir_http_client::WireRequest;
use ganzir_http_client_tokio::{Client, Dispatch, Incoming, SendError, Task};
use serde_json::json;

const READ: Permissions = permissions![(Permission::ISSUES, Level::Read)];

/// Answers every mint with a token for `octo/widgets` at the given level.
struct FakeGithub(&'static str);

impl Client for FakeGithub {
    fn send(&self, _: WireRequest, _: Dispatch) -> Task<'_, Result<Incoming, SendError>> {
        let body = json!({
            "token": "not-a-real-token",
            "expires_at": "2100-01-01T00:00:00Z",
            "permissions": {"issues": self.0, "metadata": "read"},
            "repositories": [{"full_name": "octo/widgets"}],
        });
        Box::pin(async move { Ok(Incoming::complete(201, vec![], body.to_string().into())) })
    }
}

fn app(level: &'static str) -> Result<GithubApp, Box<dyn std::error::Error>> {
    let key = AppKey::for_tests()?;
    let auth = AppAuth::new(key, 1, FakeGithub(level), "https://api.github.com", system_clock());
    Ok(GithubApp::new(auth, Installation { id: 1, account: "octo".into() }))
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let repos = [Repository { owner: "octo".into(), name: "widgets".into() }];
    assert!(app("read")?.mint_fresh(&repos, READ).await.is_ok());
    // GitHub granted more than was asked, so there is no token to hand over.
    assert!(app("write")?.mint_fresh(&repos, READ).await.is_err());
    Ok(())
}
```
