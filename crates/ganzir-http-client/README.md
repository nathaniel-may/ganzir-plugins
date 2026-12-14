# HTTP client plugin for Ganzir

This plugin lets a [Ganzir](https://github.com/nathaniel-may/ganzir) application call web services. Send any method, headers and body, through an HTTP client you choose. Each Request is sent at most once, and its answer says what is known about whether it arrived. The plugin never puts your keys in a Message or a log itself. What a service sends back is passed on as it came, and [can repeat one](#what-goes-into-a-log).

The [design basis](docs/design-basis/) says what you can rely on and what you can't, and the [glossary](../../docs/plugins/design-basis/glossary.md) defines the terms.

| Crate | What it holds |
| --- | --- |
| `ganzir-http-client` | The plugin's logic and its Messages. It is `no_std`. |
| `ganzir-http-client-tokio` | The Tokio adapter. It sends through [Reqwest](https://docs.rs/reqwest), unless you [bring your own client](#use-your-own-client). |
| `ganzir-http-client-sim` | A simulated network, for tests. |

## Call an API with a login

This application saves one weather reading and stops. The API wants a key in a header.

The example needs Tokio's `rt-multi-thread` feature. Use `ganzir_http_client_tokio::reqwest` for the builder.

```rust,no_run
use std::{borrow::Cow, convert::Infallible};

use ganzir::{
    Answer as Terminal, App, Logic, LogicDefinition, Out, RequestId, ShutdownRequested, Started,
    Wiring,
};
use ganzir_config::Secret;
use ganzir_run::{InstanceId, NoWitness};
use ganzir_http_client::{Answer, Header, Login, LoginRequest, Outcome, Request, Response, Settings};
use ganzir_http_client_tokio::{LoginError, Logins, OnRejected, SecretText, Task, reqwest, reqwest_plugin};

ganzir_macros::messages! {
    enum Msg {
        HttpRequest(Request<Account>),
        HttpResponse(Response<Account>),
        HttpOutcome(Outcome<Account>),
    }
}

/// Names each login. This is all that a Message says about one.
#[derive(Clone, PartialEq, Eq)]
enum Account {
    Weather,
}

impl Login for Account {
    fn name(&self) -> &str {
        match self {
            Self::Weather => "weather",
        }
    }
}

/// Holds the keys themselves. Only the adapter has it.
struct Keys {
    weather: Secret<String>,
}

impl Logins<Account> for Keys {
    fn complete<'a>(
        &'a self,
        login: &'a Account,
        mut request: LoginRequest<'a>,
    ) -> Task<'a, Result<Option<OnRejected>, LoginError>> {
        Box::pin(async move {
            match login {
                Account::Weather => {
                    // Never add the key to a request that is going anywhere else.
                    if request.request().origin() != "https://weather.example" {
                        return Err(LoginError::Refused);
                    }
                    let value = format!("Bearer {}", self.weather.secret_text());
                    request.set_header(Header::new("authorization", value));
                }
            }
            Ok(None)
        })
    }
}

struct SaveReading;

impl SaveReading {
    fn on_started(&mut self, _: &Started, out: &mut Out<Msg, Self>) {
        let save = Request::new("POST", "https://weather.example/readings")
            .with_header(Header::new("content-type", "application/json"))
            .with_body(r#"{"id": "oslo-17", "celsius": -4}"#)
            .with_login(Account::Weather)
            .for_purpose("Save a reading");
        // It returns an id. Keep that if you may want to cancel the Request.
        let _ = out.request(save);
    }

    fn on_answer(
        &mut self,
        answer: Terminal<'_, Request<Account>>,
        _: RequestId<Request<Account>>,
        out: &mut Out<Msg, Self>,
    ) {
        match answer {
            Terminal::Response(response) => match response.answer() {
                Answer::Answered { status: 200..=299, .. } => println!("saved"),
                // The service answered, and said no. `body` has its bytes, which may say why.
                Answer::Answered { status: 401, .. } => println!("the key was rejected"),
                Answer::Answered { status, .. } => println!("refused with status {status}"),
                // The status is known, but the body is too large, cut off or late.
                Answer::BodyUnreadable { status, .. } => println!("status {status}, no body"),
                // The service named another address. See "Follow a redirect".
                Answer::Redirect { status, .. } => println!("redirected with status {status}"),
                // Nothing was sent, so sending it again can't save it twice.
                Answer::NeverSent(reason) => println!("not sent: {reason:?}"),
                // It may have been saved. See "When the connection drops".
                Answer::MayHaveBeenReceived(reason) => println!("can't tell: {reason:?}"),
                other => println!("something new: {other:?}"),
            },
            // It was canceled, or the application stopped, before it was sent.
            Terminal::Canceled(reason) => println!("canceled: {reason:?}"),
        }
        out.send(ShutdownRequested);
    }
}

impl LogicDefinition for SaveReading {
    type Command = Infallible;
    type Outcome = Infallible;

    fn name() -> Cow<'static, str> {
        "save-reading".into()
    }
}

impl Logic<Msg> for SaveReading {
    fn wire(w: &mut Wiring<Self, Msg>) {
        w.on(Self::on_started).on(Self::on_answer);
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let keys = Keys {
        weather: Secret::new(std::env::var("WEATHER_KEY")?),
    };
    let http = reqwest_plugin(reqwest::Client::builder(), keys, Settings::default())?;
    let app = App::builder()
        .add_plugin(http)
        .add_plugin(SaveReading)
        .build()
        .map_err(|report| format!("{report:?}"))?;

    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    ganzir_tokio::run(
        runtime,
        app,
        Default::default(),
        &(),
        InstanceId::from_seed(0),
        &mut NoWitness,
    );
    Ok(())
}
```

For an API that needs no login, use `Request<()>` and pass `NoLogins` in place of `Keys`.

## When the connection drops

The plugin never sends a Request again by itself, because only your application knows whether that is safe.

| Answer | Did it arrive? | Before you send it again |
| --- | --- | --- |
| `Answered`, `BodyUnreadable`, `Redirect` | Yes | Read the status. |
| `NeverSent` | No | Nothing can have happened twice. Fix the cause, or wait. |
| `MayHaveBeenReceived` | Nobody can tell from here | For a read, just ask again. For a change, see below. |

A change that may have been received can still happen later, while the service works through what it was sent. So make it one that is safe to repeat, if the service lets you:

- **Choose the address yourself, and use `PUT`.** HTTP says that [sending the same `PUT` twice is the same as sending it once](https://www.rfc-editor.org/rfc/rfc9110.html#section-9.2.2). Use an address that nothing else writes to, or a late `PUT` can replace something newer.
- **Send a key with the change,** often in a header called `Idempotency-Key`, if the service says that it makes a change once for each key. Send the same key every time.
- **Otherwise, look it up.** If you find the change, it happened. If you don't, it may only be late. Wait longer than the service could take, and then decide which is worse: that it happens twice, or never.

This application saves a reading at an address it chose, and sends it again if it can't tell whether it arrived. It runs on the simulated network, so the test is over at once. It imports `ganzir-sim` and `ganzir-http-client-sim`.

```rust
use std::{borrow::Cow, convert::Infallible};

use ganzir::{
    Answer as Terminal, App, Logic, LogicDefinition, Out, RequestId, ShutdownRequested, Started,
    Wiring,
};
use ganzir_sim::{Recorder, SimConfig};
use ganzir_http_client::{Answer, Outcome, Request, Response, Settings};
use ganzir_http_client_sim::{Network, NoLogins, Plan, Route, WireResponse, plugin};

ganzir_macros::messages! {
    enum Msg {
        HttpRequest(Request<()>),
        HttpResponse(Response<()>),
        HttpOutcome(Outcome<()>),
    }
}

const READING: &str = "https://weather.example/readings/oslo-17";

struct SaveReading {
    tries_left: u8,
}

impl SaveReading {
    fn save(&mut self, out: &mut Out<Msg, Self>) {
        self.tries_left -= 1;
        let _ = out.request(Request::new("PUT", READING).with_body("-4"));
    }

    fn on_answer(
        &mut self,
        answer: Terminal<'_, Request<()>>,
        _: RequestId<Request<()>>,
        out: &mut Out<Msg, Self>,
    ) {
        let Terminal::Response(response) = answer else {
            return;
        };
        match response.answer() {
            // It may have arrived. The same PUT twice still leaves one reading.
            // A real application would wait a little first.
            Answer::MayHaveBeenReceived(_) if self.tries_left > 0 => self.save(out),
            // A real application would also look at the status, and say if it gave up.
            _ => out.send(ShutdownRequested),
        }
    }
}

impl LogicDefinition for SaveReading {
    type Command = Infallible;
    type Outcome = Infallible;

    fn name() -> Cow<'static, str> {
        "save-reading".into()
    }
}

impl Logic<Msg> for SaveReading {
    fn wire(w: &mut Wiring<Self, Msg>) {
        w.on(|this: &mut Self, _: &Started, out: &mut Out<Msg, Self>| this.save(out))
            .on(Self::on_answer);
    }
}

/// Runs the application, and returns the methods it sent.
fn methods_sent(network: &Network) -> Vec<String> {
    let http = plugin(network.clone(), NoLogins, Settings::default());
    let app = App::builder()
        .add_plugin(http)
        .add_plugin(SaveReading { tries_left: 3 })
        .build()
        .expect("valid wiring");
    ganzir_sim::run(app, SimConfig::default(), &mut Recorder::new());
    let attempts = network.attempts();
    attempts.iter().map(|sent| sent.wire.method().to_owned()).collect()
}

fn main() {
    let put = |plan| Route::new(|sent| sent.method() == "PUT", plan);
    let saved = || Plan::Answer(WireResponse::new(204, vec![], Ok(vec![])));

    // The connection drops once, before or after the reading arrived.
    for received in [false, true] {
        let network = Network::default();
        network.push(put(Plan::Lost { received }));
        network.push(put(saved()));
        assert_eq!(methods_sent(&network), ["PUT", "PUT"]);
    }

    // It never comes back, so the application gives up.
    let network = Network::default();
    assert_eq!(methods_sent(&network), ["PUT", "PUT", "PUT"]);
}
```

- **The network is a script.** Each `Route` answers one attempt. A `WireResponse` is a status, the headers and the body, so a redirect is `WireResponse::new(307, vec![Header::new("location", "/new")], Ok(vec![]))`. `after_ms`, `with_body_delay` and `act_after_ms` add delays in virtual time, and a Request that matches no route loses its connection.
- **`attempts` shows what was really sent**, with the logins added. `received` shows only what arrived at one address.
- **Pass your own logins in place of `NoLogins`**, as a closure. It gets the same `LoginRequest` as the Tokio adapter's `Logins`, but can't wait. Put the lines that change the request in a function of their own, and your test runs the same ones as your application:

```rust
use ganzir_http_client::{Header, Http, Login, LoginError, LoginRequest, Settings};
use ganzir_http_client_sim::{Logins, Network, SimAdapter, plugin};

#[derive(Clone, PartialEq, Eq)]
struct Weather;

impl Login for Weather {
    fn name(&self) -> &str {
        "weather"
    }
}

/// Call this from `Logins::complete` on Tokio too, with the real key.
fn add_key(request: &mut LoginRequest<'_>, key: &str) -> Result<(), LoginError> {
    if request.request().origin() != "https://weather.example" {
        return Err(LoginError::Refused);
    }
    request.set_header(Header::new("x-api-key", key));
    Ok(())
}

fn simulated(network: Network) -> (Http<Weather>, SimAdapter<Weather, impl Logins<Weather>>) {
    let logins = |_: &Weather, mut request: LoginRequest<'_>| {
        add_key(&mut request, "not-a-real-key")?;
        Ok(None)
    };
    plugin(network, logins, Settings::default())
}
```

## Handle a failed connection

`Answer::NeverSent(NeverSent::NoConnection(reason))` means that no bytes of the application's HTTP request were sent. Match on `ConnectionFailure` to choose what to do. For example, a certificate name mismatch can point someone to the configured address, while a connection timeout can be handled by waiting.

The bundled client reports DNS resolution failure, an unreachable host or network, a refused or interrupted connection, a setup timeout, and TLS handshake and certificate errors when it has typed evidence. A DNS failure can mean a missing name or a resolver problem. A socket failure can belong to the destination or to a proxy. A failed HTTP proxy tunnel has its own reason, and a proxy requesting authentication gives `ProxyAuthenticationRequired`. An unsuccessful tunnel can involve a refusal or a malformed reply. If the transport gives no usable reason, the reason is `Unknown`. The reason carries no error text, address or certificate data.

Use `Plan::ConnectionFailed(reason)` in a simulated route to exercise the application's response. The simulated network records the attempt with no receipt.

## Follow a redirect

The plugin never follows a redirect. It gives you `Answer::Redirect`, and you decide. That is deliberate: following one means sending something to an address that the server chose, and HTTP clients that did it for you have sent people's keys along.

These few lines follow one. If your login puts a key in the address, use [the other version](#a-key-in-the-query) instead, or the key is sent twice:

```rust
use ganzir_http_client::{Login, RedirectBody, Request, Response};

/// The only address this application follows a redirect to. Without the last
/// slash, `https://weather.example.evil.example` would pass too.
const HOME: &str = "https://weather.example/";

/// Builds the Request that follows a redirect, or `None` if it shouldn't be followed.
///
/// Call it only for a Request that was a read.
fn follow<L: Login>(response: &Response<L>, redirects_left: &mut u8) -> Option<Request<L>> {
    let next = response.redirect_request(RedirectBody::SameOrigin).ok()?;
    if !next.url().starts_with(HOME) {
        return None;
    }
    *redirects_left = redirects_left.checked_sub(1)?;
    Some(next)
}
```

Give `redirects_left` a small number, such as 5, for each read you start. Send what `follow` returns with `out.request`, and treat `None` as a failure to report.

`redirect_request` sends nothing. It resolves the `Location`, changes the method as HTTP says, drops any `#fragment`, and builds the next Request, or returns a `RedirectError` that says why it can't. If the scheme, host or port changes, it leaves out the login, any header marked `sensitive`, `Authorization`, `Cookie` and the body. The login then runs again for the new address, so a login that signs the address signs the right one.

What to watch for:

- **A login or a header sent to another address.** [follow-redirects](https://osv.dev/vulnerability/GHSA-r4q5-vmmm-2653) removed `Authorization` and `Cookie`, but sent headers such as `X-API-Key` on to the new host. [urllib](https://advisories.gitlab.com/npm/urllib/CVE-2026-55553/) sent them all. [Go](https://access.redhat.com/security/cve/cve-2024-45336) removed them on the first redirect and put them back on the second. Here, a header you add with `with_header` goes along unless you mark it, so use a login for anything secret, or `Header::new(…).sensitive()`.
- **A key in the query, or in the path.** Servers often copy the whole address into `Location`. The key is then in an address that the server wrote, where the plugin can't tell it from the rest. Once a login has changed an address, `redirect_request` refuses to go to another host for the rest of that chain of redirects. Check the host yourself as well, as `follow` does, because the server chose the address. Don't build a Request from `location` yourself: that starts a new chain, and the plugin no longer knows that the address may hold a key. On the same host, the login would add the key a second time, so [build the address again](#a-key-in-the-query).
- **A POST that becomes a GET.** After a 301 or 302, HTTP lets [a POST turn into a GET](https://www.rfc-editor.org/rfc/rfc9110.html#section-15.4) with no body, and after a 303 it has to. A 200 from the second request doesn't say that your change was made. A 307 or 308 asks you to make the change again, at the new address. So don't follow a redirect for a change without knowing what the service means by it.
- **A loop.** Two addresses can redirect to each other forever, so count.

### A key in the query

Some APIs want the key in the address, as in `?key=…`. Add it in the login with `append_query`, and follow a redirect with this in place of `follow`:

```rust
use ganzir_http_client::{Login, RedirectBody, Request, Response};

const HOME: &str = "https://maps.example/"; // Keep the last slash.

/// Follows a redirect for a read whose login adds a key to the query.
///
/// `query` is what your application asks for, such as `near=oslo`, without the key.
fn follow_with_query_key<L: Login>(
    response: &Response<L>,
    login: L,
    query: &str,
    redirects_left: &mut u8,
) -> Option<Request<L>> {
    let next = response.redirect_request(RedirectBody::SameOrigin).ok()?;
    if !next.url().starts_with(HOME) {
        return None;
    }
    *redirects_left = redirects_left.checked_sub(1)?;
    // The server's query may hold the key already. Use your own, and let the
    // login add the key.
    let path = next.url().split('?').next()?;
    Some(Request::get(format!("{path}?{query}")).with_login(login))
}
```

- **It ignores the server's query.** If you need a value from it, such as a page number, take out that one and check it.
- **It starts a new Request,** without the first one's purpose, headers and limits. Add the ones you need.
- **It starts a new chain,** and names the login again. The plugin then knows only about the last exchange, so don't leave out this function's own check of the host. That check is what keeps the key at home, whatever the login changed.
- **It doesn't help with a key in the path.** A server can put that anywhere in the new address, and the new Request would print it. Don't follow a redirect then, unless you know how the service builds its addresses.

If the API takes the key in a header as well, prefer that. Addresses end up in other people's logs.

## Several APIs, several logins

One plugin serves them all. Give each login its own name, and match on it. Check the address for each one, so that a mistake elsewhere in your application can't send one service's key to another.

```rust
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
};

use ganzir_config::Secret;
use ganzir_http_client::{Header, Login, LoginRequest};
use ganzir_http_client_tokio::{LoginError, Logins, OnRejected, SecretText, Task};

#[derive(Clone, PartialEq, Eq)]
enum Account {
    /// A key in a header.
    Weather,
    /// A key in the query.
    Maps,
    /// A token for one shop, which can stop working at any time.
    Shop(u32),
}

impl Login for Account {
    fn name(&self) -> &str {
        match self {
            Self::Weather => "weather",
            Self::Maps => "maps",
            Self::Shop(_) => "shop",
        }
    }
}

struct Keys {
    weather: Secret<String>,
    maps: Secret<String>,
    /// The token held for each shop.
    shops: Arc<Mutex<BTreeMap<u32, String>>>,
    /// Asks the service for a new token for one shop. How is up to the service.
    new_token: fn(u32) -> Task<'static, Result<String, LoginError>>,
}

impl Logins<Account> for Keys {
    fn complete<'a>(
        &'a self,
        login: &'a Account,
        mut request: LoginRequest<'a>,
    ) -> Task<'a, Result<Option<OnRejected>, LoginError>> {
        Box::pin(async move {
            let home = match login {
                Account::Weather => "https://weather.example",
                Account::Maps => "https://maps.example",
                Account::Shop(_) => "https://shop.example",
            };
            if request.request().origin() != home {
                return Err(LoginError::Refused);
            }
            match login {
                Account::Weather => {
                    request.set_header(Header::new("x-api-key", self.weather.secret_text()));
                }
                Account::Maps => request.append_query("key", self.maps.secret_text()),
                Account::Shop(shop) => {
                    let token = self.shop_token(*shop).await?;
                    let value = format!("Bearer {token}");
                    request.set_header(Header::new("authorization", value));
                    // Runs if the service answers 401. The next Request gets a new token.
                    let (shops, shop) = (Arc::clone(&self.shops), *shop);
                    let forget: OnRejected = Box::new(move || {
                        if let Ok(mut shops) = shops.lock()
                            && shops.get(&shop) == Some(&token)
                        {
                            shops.remove(&shop);
                        }
                    });
                    return Ok(Some(forget));
                }
            }
            Ok(None)
        })
    }
}

impl Keys {
    /// Returns the token held for this shop, or asks for a new one and keeps it.
    async fn shop_token(&self, shop: u32) -> Result<String, LoginError> {
        let held = || self.shops.lock().map_err(|_| LoginError::Unavailable);
        let token = held()?.get(&shop).cloned();
        if let Some(token) = token {
            return Ok(token);
        }
        let token = (self.new_token)(shop).await?;
        held()?.insert(shop, token.clone());
        Ok(token)
    }
}
```

`complete` can wait, for a token say. The time it takes counts towards the Request's limit. It gets the whole request, so it can sign the method, address, headers and body. It can change everything but the method and the host.

`LoginError` becomes `NeverSent(LoginFailed(…))`. Use `Refused` when asking again won't help, and `Unavailable` when it might.

## What goes into a log

Print a Request, a Response or any of the plugin's Messages, and you see what the plugin knows is safe: the purpose, the method, the address without its query values, the login's name, header names, the status and sizes. Once a login has changed an address, you see only the scheme, host and port of one that a redirect names. Print the whole Response, because `answer()` on its own prints only which kind it is, and why it failed. You never see a header's value, a body or a query value. The same goes for what the `serde` feature writes.

- **Say what else is secret.** If the address, the purpose or a header's name can hold a customer's name, replace it in `Login::redact`. It changes what is printed, and never what is sent or what your code reads.
- **Think before you log a body.** `body`, `location` and a header's value are what the server sent, and a server can repeat your login. When a signature is wrong, [AWS answers with the request as it read it](https://encore.dev/articles/s3-signature-does-not-match), signed headers and all. The plugin doesn't search for logins in what it receives.
- **Keep logins in a login.** The plugin can't tell that a purpose, a path or a header's name that you wrote is secret.

## Set the limits

By default a Request has 24 seconds, and its answer's body can have 1 MiB. Pass other `Settings` to change the defaults for the whole plugin. A Request that needs something else sets its own limit, higher or lower, with `with_timeout_ms` and `with_max_body_bytes`, and its own wins:

```rust
use ganzir_http_client::Request;

// One slow export gets ten minutes. Every other Request keeps the default.
let export = Request::<()>::get("https://shop.example/export").with_timeout_ms(10 * 60 * 1_000);
```

The whole body is kept in memory, and there are no streams yet.

If your application stops, or cancels a Request, a read ends at once. A change that has been sent is waited for, so you learn what became of it. The runtime stops waiting at its own limit for stopping, `stopping_deadline` in Ganzir's `DriverSettings`, which is 25 seconds on Tokio by default. If you give a change more time than that, raise `stopping_deadline` too. `GET`, `HEAD`, `OPTIONS` and `TRACE` count as reads, and everything else as a change. If that is wrong for a Request, say so with `with_mutation`.

## Use your own client

`reqwest_plugin` takes a Reqwest builder, so certificates, proxies, connection limits and DNS are set there:

```rust,no_run
use ganzir_http_client::Settings;
use ganzir_http_client_tokio::{NoLogins, Plugin, Reqwest, reqwest, reqwest_plugin};

fn http(ca: &[u8]) -> Result<Plugin<(), Reqwest, NoLogins>, Box<dyn std::error::Error>> {
    let builder = reqwest::Client::builder()
        .tls_certs_only([reqwest::Certificate::from_pem(ca)?])
        .proxy(reqwest::Proxy::https("http://proxy.example:3128")?);
    Ok(reqwest_plugin(builder, NoLogins, Settings::default())?)
}
```

It turns off Reqwest's redirects, retries, decompression and logging of what is sent. Don't put a key in the builder's default headers: they go to every address. Unless you choose a proxy or call `no_proxy`, Reqwest uses the one that the environment names, or the system's if its `system-proxy` feature is on.

To use another client, depend on `ganzir-http-client-tokio` with `default-features = false`, which drops Reqwest, and implement `Client`:

```rust
use ganzir_http_client::{Header, NeverSent, Uncertain, WireRequest};
use ganzir_http_client_tokio::{Client, Dispatch, Incoming, SendError, Task};

struct MyClient;

impl Client for MyClient {
    fn send(
        &self,
        request: WireRequest,
        dispatch: Dispatch,
    ) -> Task<'_, Result<Incoming, SendError>> {
        Box::pin(async move {
            // Anything slow that comes before sending goes here, such as waiting for a turn.
            if !dispatch.begin() {
                // It was canceled, or ran out of time. Send nothing.
                return Err(SendError::NeverSent(NeverSent::Deadline));
            }
            match your_client(request.method(), request.url(), request.headers(), request.body())
                .await
            {
                Ok((status, headers, body)) => Ok(Incoming::complete(status, headers, body)),
                Err(()) => Err(SendError::MayHaveBeenReceived(Uncertain::ConnectionLost)),
            }
        })
    }
}

async fn your_client(
    _method: &str,
    _url: &str,
    _headers: &[Header],
    _body: &[u8],
) -> Result<(u16, Vec<Header>, Vec<u8>), ()> {
    Ok((200, Vec::new(), Vec::new()))
}
```

Pass it to `ganzir_http_client_tokio::plugin`. The plugin's promises then rest on it, so:

- **Send once.** Turn off its redirects and its retries.
- **Call `dispatch.begin()` right before you send,** and send nothing if it returns `false`.
- **Return `NeverSent` only if you can prove it.** For a failed connection, use `NoConnection(reason)` and choose `ConnectionFailure::Unknown` when you cannot tell the cause. When in doubt about delivery, return `MayHaveBeenReceived`.
- **Return the status as soon as it arrives.** Use `Incoming::new` with a `Body` to read the rest, so that a slow body doesn't lose the status, and a huge one is cut off at the limit.
- **Keep the request out of its logs.** It holds the login. `Header::is_sensitive` says which headers do.
- **Stop when the future is dropped.** That is how a Request is canceled.
