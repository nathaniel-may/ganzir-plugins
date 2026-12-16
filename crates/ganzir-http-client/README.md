# ganzir-http-client

Call web services from Ganzir logic through an HTTP client your application configures. Attach a login by name when a service needs credentials, and use the answer to decide what to do if a connection fails or a service redirects you.

| Crate | What it holds | `no_std` |
| --- | --- | --- |
| `ganzir-http-client` | HTTP Requests, Responses, and exchange rules. | Yes |
| [`ganzir-http-client-tokio`](../ganzir-http-client-tokio/README.md) | Tokio adapter with a bundled Reqwest client. | No |
| [`ganzir-http-client-sim`](../ganzir-http-client-sim/README.md) | Scripted HTTP exchanges on virtual time. | No |

## Getting started

```toml
[dependencies]
ganzir-http-client = { git = "https://github.com/nathaniel-may/ganzir-plugins", tag = "v0.5.0" }
ganzir-http-client-tokio = { git = "https://github.com/nathaniel-may/ganzir-plugins", tag = "v0.5.0" }
```

This builds an adapter and a Request for a service that needs no login. Add the adapter’s plugin to your app and issue the Request from a logic handler.

```rust
use ganzir_http_client::{Request, Settings};
use ganzir_http_client_tokio::{NoLogins, reqwest, reqwest_plugin};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let _http = reqwest_plugin(reqwest::Client::builder(), NoLogins, Settings::default())?;
    let request = Request::<()>::get("https://weather.example/today")
        .for_purpose("Read today's forecast");
    assert_eq!(request.method(), "GET");
    Ok(())
}
```

## What you can rely on

- [Exchange and redirect rules](docs/design-basis/product/one-request-is-one-exchange.md)
- [Interpreting an answer](docs/design-basis/product/the-answer-says-what-is-known.md)
- [Request limits](docs/design-basis/product/every-request-has-limits.md)
- [What gets recorded](docs/design-basis/product/shows-only-what-is-safe.md)

## Test without the real service

Use [`ganzir-http-client-sim`](../ganzir-http-client-sim/README.md) in place of the Tokio adapter. Script a `Network` with a `Route` for each exchange and inspect its attempts or receipts after the run.

## Further reading

- Rustdoc with `cargo doc --open -p ganzir-http-client`.
- [Design basis](docs/design-basis/).
- [Complete Tokio application](https://github.com/nathaniel-may/ganzir-plugins/blob/v0.5.0/crates/ganzir-http-client-tokio/examples/tokio.rs).
