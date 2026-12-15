# ganzir-github-app

Act on GitHub as an installed App. Ask for a token for the repositories and permissions an operation needs, and give another process its own token while keeping the App’s private key with your application.

| Crate | What it holds | `no_std` |
| --- | --- | --- |
| `ganzir-github-app` | Token minting and caching, access limits, startup checks, and test doubles. | No |
| [`ganzir-github-permissions`](../ganzir-github-permissions/README.md) | Repository identities and permission sets, re-exported by the App crate. | Yes |

## Getting started

```toml
[dependencies]
ganzir-github-app = { git = "https://github.com/nathaniel-may/ganzir-plugins", tag = "v0.5.0" }
ganzir-http-client-tokio = { git = "https://github.com/nathaniel-may/ganzir-plugins", tag = "v0.5.0" }
ganzir-config = { git = "https://github.com/nathaniel-may/ganzir-plugins", tag = "v0.5.0" }
tokio = { version = "1", features = ["rt", "net", "time"] }
```

From `v0.5.0`, `ganzir-config` comes from `ganzir-plugins` at the same tag as the other plugins.

Register an App with Issues read access and install it on your repository. Replace the App ID and repository below with yours and provide the private key at `app.pem`.

```rust,no_run
use ganzir_config::Secret;
use ganzir_github_app::{
    AppAuth, AppKey, CONNECT_TIMEOUT, GithubApp, Level, Permission, READ_TIMEOUT,
    Repository, permissions, startup, system_clock,
};
use ganzir_http_client_tokio::{Reqwest, reqwest};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let repo = Repository { owner: "octo".into(), name: "widgets".into() };
    let key = AppKey::from_pem(Secret::new(std::fs::read_to_string("app.pem")?))?;
    let client = Reqwest::new(reqwest::Client::builder()
        .connect_timeout(CONNECT_TIMEOUT)
        .read_timeout(READ_TIMEOUT))?;
    let auth = AppAuth::new(key, 123_456, client, "https://api.github.com", system_clock());
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
    let installation = startup::repository_installation(
        &repo, |path| runtime.block_on(auth.get(path)), |text| auth.hide(text),
    )?;
    let tokens = GithubApp::new(auth, installation);
    let token = runtime.block_on(tokens.token(&repo, permissions![(Permission::ISSUES, Level::Read)]))?;
    // Pass token.expose() to your GitHub client.
    println!("Token expires at Unix time {}", token.expires_at());
    Ok(())
}
```

## What you can rely on

- [Permission declarations](docs/design-basis/product/operations-declare-their-access.md)
- [Token reuse](docs/design-basis/product/tokens-are-reused.md)
- [Fresh token checks](docs/design-basis/product/fresh-tokens-are-checked.md)
- [Access limits](docs/design-basis/product/limits-refuse-first-and-only-narrow.md)
- [Credential hiding](docs/design-basis/product/credentials-stay-out-of-output.md)

## Test without the real service

Enable `test-stub` under `[dev-dependencies]` and pass `StubTokens` as the token source. For fresh mints, use `AppKey::for_tests` and a scripted HTTP client with a `GithubApp`.

## Further reading

- Rustdoc with `cargo doc --open -p ganzir-github-app`.
- [Design basis](docs/design-basis/).
