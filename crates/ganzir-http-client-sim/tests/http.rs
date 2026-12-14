use std::{borrow::Cow, cell::RefCell, rc::Rc};

use ganzir::{
    Adapter, Answer as Terminal, App, AppBuilder, Canceled, ExitReason, Logic, LogicDefinition,
    Out, Plugins, RequestId, ShutdownRequested, Started, Stopping, Wiring,
};
use ganzir_ecosystem_sim::{Sim, SimCx, VirtualTime};
use ganzir_http_client::{
    Answer, BodyError, ConnectionFailure, Header, Login, LoginError, LoginRequest, NeverSent,
    Outcome, RedirectBody, RedirectError, Request, Response, Settings, Uncertain, WireRequest,
    WireResponse,
};
use ganzir_http_client_sim::{Logins, Network, OnRejected, Plan, Route, plugin};
use ganzir_sim::{Recorder, SimConfig, SimExit, run};

const HOME: &str = "https://one.example";
const OTHER: &str = "https://two.example";
const BEARER: &str = "bearer-example-value";
const QUERY: &str = "query&value";
const ENCODED_KEY_QUERY: &str = "access_key=query%26value";
const CUSTOM: &str = "custom-example-value";
const PATH: &str = "path-example-value";
const SIGNATURE: &str = "signature-example-value";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Account {
    Bearer,
    Key,
    KeyIfMissing,
    Custom,
    Path,
    Signature,
    Slow,
    Missing,
    Unavailable,
}
impl Login for Account {
    fn name(&self) -> &str {
        match self {
            Self::Bearer => "bearer",
            Self::Key | Self::KeyIfMissing => "key",
            Self::Custom => "custom",
            Self::Path => "path",
            Self::Signature => "signing",
            Self::Slow => "slow",
            Self::Missing => "missing",
            Self::Unavailable => "unavailable",
        }
    }

    fn redact(text: &str) -> Cow<'_, str> {
        Cow::Owned(text.replace("private", "<hidden>").replace('?', "/query/"))
    }
}

#[derive(Default, Clone)]
struct Credentials(Rc<RefCell<Vec<Account>>>);

impl Logins<Account> for Credentials {
    fn delay_ms(&self, account: &Account) -> u64 {
        if *account == Account::Slow { 20 } else { 0 }
    }

    fn complete(
        &self,
        account: &Account,
        mut request: LoginRequest<'_>,
    ) -> Result<Option<OnRejected>, LoginError> {
        match account {
            Account::Bearer => {
                request.set_header(Header::new("authorization", format!("Bearer {BEARER}")))
            }
            Account::Key => request.append_query("access_key", QUERY),
            Account::KeyIfMissing => {
                let query = request
                    .request()
                    .url()
                    .split_once('?')
                    .map(|(_, query)| query);
                if !query
                    .is_some_and(|query| query.split('&').any(|pair| pair == ENCODED_KEY_QUERY))
                {
                    request.append_query("access_key", QUERY);
                }
            }
            Account::Custom => request.set_header(Header::new("x-api-key", CUSTOM)),
            Account::Path => request.set_path(&format!("/signed/{PATH}/start")),
            Account::Signature => {
                let wire = request.request();
                let signature = format!("{SIGNATURE}:{}", wire.url());
                request.set_header(Header::new("x-signature", signature));
            }
            Account::Slow => {}
            Account::Missing => return Err(LoginError::Refused),
            Account::Unavailable => return Err(LoginError::Unavailable),
        }
        let rejected = self.0.clone();
        let account = *account;
        Ok(Some(Box::new(move || rejected.borrow_mut().push(account))))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct CancelNow;
ganzir_macros::outcome!(CancelNow);
ganzir_macros::messages! {
    enum Msg {
        Request(Request<Account>),
        Response(Response<Account>),
        Http(Outcome<Account>),
        CancelDue(CancelNow),
    }
}

type Answers = Vec<Result<Response<Account>, Canceled>>;
type Results = Rc<RefCell<Answers>>;

struct Caller {
    initial: Request<Account>,
    on_stop: Option<Request<Account>>,
    cancel_at: Option<u64>,
    id: Option<RequestId<Request<Account>>>,
    results: Results,
}

impl LogicDefinition for Caller {
    type Command = u64;
    type Outcome = CancelNow;
    fn name() -> Cow<'static, str> {
        "caller".into()
    }
}

impl Logic<Msg> for Caller {
    fn wire(w: &mut Wiring<Self, Msg>) {
        w.on(|this: &mut Self, _: &Started, out: &mut Out<Msg, Self>| {
            this.id = Some(out.request(this.initial.clone()));
            if let Some(at) = this.cancel_at {
                out.command(at);
            }
        })
        .on(|this: &mut Self, _: &CancelNow, out: &mut Out<Msg, Self>| {
            if let Some(id) = this.id.take() {
                out.cancel(id);
            }
        })
        .on(|this: &mut Self, _: &Stopping, out: &mut Out<Msg, Self>| {
            if let Some(request) = this.on_stop.take() {
                let _ = out.request(request);
            }
        })
        .on(
            |this: &mut Self,
             answer: Terminal<'_, Request<Account>>,
             _: RequestId<Request<Account>>,
             out: &mut Out<Msg, Self>| {
                this.results.borrow_mut().push(match answer {
                    Terminal::Response(response) => Ok(response.clone()),
                    Terminal::Canceled(reason) => Err(reason),
                });
                if this.on_stop.is_none() {
                    out.send(ShutdownRequested);
                }
            },
        );
    }
}

struct Timer;
impl Adapter for Timer {
    type Ecosystem = Sim;
    type Command = u64;
    type Outcome = CancelNow;
    fn execute(&mut self, at: u64, cx: &mut SimCx<CancelNow>) {
        cx.schedule_at(VirtualTime(at), CancelNow);
    }
}

fn app(
    network: Network,
    credentials: Credentials,
    settings: Settings,
    caller: Caller,
) -> AppBuilder<Sim, Msg, impl Plugins<Sim, Msg>> {
    App::builder()
        .add_plugin(plugin(network, credentials, settings))
        .add_plugin((caller, Timer))
}

fn caller(request: Request<Account>) -> Caller {
    Caller {
        initial: request,
        on_stop: None,
        cancel_at: None,
        id: None,
        results: Results::default(),
    }
}

fn request() -> Request<Account> {
    Request::get(format!("{HOME}/start")).for_purpose("Read HTTP example")
}

fn answer(status: u16, body: &[u8]) -> Plan {
    Plan::Answer(WireResponse::new(status, vec![], Ok(body.to_vec())))
}

fn redirect(status: u16, location: impl Into<Vec<u8>>) -> Route {
    Route::new(
        |_| true,
        Plan::Answer(WireResponse::new(
            status,
            vec![Header::new("location", location)],
            Ok(vec![]),
        )),
    )
}

fn scripted(plan: Plan) -> Network {
    let net = Network::default();
    net.push(Route::new(|_| true, plan));
    net
}

fn minimal_app() -> AppBuilder<Sim, Msg, impl Plugins<Sim, Msg>> {
    app(
        scripted(answer(200, b"ok")),
        Credentials::default(),
        Settings::default(),
        caller(request()),
    )
}

#[test]
fn http_preflight() -> Result<(), ganzir::PreflightReport> {
    let _ = minimal_app().build()?;
    Ok(())
}
ganzir_test::determinism_test!(http_deterministic, minimal_app(), SimConfig::default());

fn execute(
    network: &Network,
    credentials: Credentials,
    settings: Settings,
    caller: Caller,
    seed: u64,
    stop_at: Option<u64>,
) -> (Answers, Recorder<Msg>, u64) {
    let results = caller.results.clone();
    let mut recording = Recorder::new();
    let result = run(
        app(network.clone(), credentials, settings, caller)
            .build()
            .expect("valid wiring"),
        SimConfig {
            seed,
            shutdown_at: stop_at.map(VirtualTime),
            ..SimConfig::default()
        },
        &mut recording,
    );
    assert_eq!(result.exit, SimExit::Exited(ExitReason::Clean), "{result}");
    (results.take(), recording, result.now.0)
}

fn call(
    network: &Network,
    settings: Settings,
    request: Request<Account>,
    seed: u64,
) -> Response<Account> {
    execute(
        network,
        Credentials::default(),
        settings,
        caller(request),
        seed,
        None,
    )
    .0
    .pop()
    .expect("terminal answer")
    .expect("HTTP answer")
}

#[test]
fn a_requests_own_limits_win_over_the_settings() {
    let late = || {
        let net = Network::default();
        net.push(Route::new(|_| true, answer(200, b"ok")).after_ms(20));
        net
    };
    let large = || scripted(answer(200, b"large"));
    let is_answered = |response: &Response<Account>| {
        matches!(response.answer(), Answer::Answered { status: 200, .. })
    };
    let too_large = |response: &Response<Account>| {
        matches!(
            response.answer(),
            Answer::BodyUnreadable {
                reason: BodyError::TooLarge,
                ..
            }
        )
    };
    let deadline = &Answer::MayHaveBeenReceived(Uncertain::Deadline);

    // Raised above tight settings.
    let tight = Settings {
        timeout_ms: 10,
        max_body_bytes: 4,
    };
    assert_eq!(call(&late(), tight, request(), 0).answer(), deadline);
    assert!(is_answered(&call(
        &late(),
        tight,
        request().with_timeout_ms(50),
        0
    )));
    assert!(too_large(&call(&large(), tight, request(), 0)));
    let more = request().with_max_body_bytes(8);
    assert!(is_answered(&call(&large(), tight, more, 0)));

    // Lowered below roomy ones.
    let roomy = Settings::default();
    assert!(is_answered(&call(&late(), roomy, request(), 0)));
    let less = request().with_timeout_ms(10);
    assert_eq!(call(&late(), roomy, less, 0).answer(), deadline);
    assert!(is_answered(&call(&large(), roomy, request(), 0)));
    assert!(too_large(&call(
        &large(),
        roomy,
        request().with_max_body_bytes(4),
        0
    )));

    // The largest limits neither overflow nor panic.
    let most = request()
        .with_timeout_ms(u64::MAX)
        .with_max_body_bytes(usize::MAX);
    assert!(is_answered(&call(&late(), roomy, most, 0)));
}

#[test]
fn connection_failures_preserve_the_reason_without_delivery() {
    for reason in [
        ConnectionFailure::DnsResolutionFailed,
        ConnectionFailure::NetworkUnreachable,
        ConnectionFailure::ConnectionRefused,
        ConnectionFailure::ConnectionInterrupted,
        ConnectionFailure::ConnectTimedOut,
        ConnectionFailure::UntrustedCertificate,
        ConnectionFailure::CertificateNameMismatch,
        ConnectionFailure::CertificateExpired,
        ConnectionFailure::InvalidCertificate,
        ConnectionFailure::TlsHandshakeFailed,
        ConnectionFailure::ProxyAuthenticationRequired,
        ConnectionFailure::ProxyTunnelFailed,
        ConnectionFailure::Unknown,
    ] {
        let net = scripted(Plan::ConnectionFailed(reason));
        let response = call(&net, Settings::default(), request(), 0);
        assert_eq!(
            response.answer(),
            &Answer::NeverSent(NeverSent::NoConnection(reason)),
        );
        assert_eq!(net.attempts().len(), 1);
        assert!(net.received(HOME).is_empty());
    }
}

#[test]
fn answers_preserve_status_and_delivery_certainty() {
    let settings = Settings::default();
    for seed in 0..12 {
        let net = scripted(answer(503, b"busy"));
        let response = call(&net, settings, request(), seed);
        assert!(matches!(
            response.answer(),
            Answer::Answered { status: 503, body, .. } if body == b"busy"
        ));
        assert_eq!(net.received(HOME).len(), 1);

        for (plan, expected, received) in [
            (
                Plan::RefuseConnection,
                Answer::NeverSent(NeverSent::NoConnection(
                    ConnectionFailure::ConnectionRefused,
                )),
                false,
            ),
            (
                Plan::Lost { received: false },
                Answer::MayHaveBeenReceived(Uncertain::ConnectionLost),
                false,
            ),
            (
                Plan::Lost { received: true },
                Answer::MayHaveBeenReceived(Uncertain::ConnectionLost),
                true,
            ),
        ] {
            let net = scripted(plan);
            let response = call(&net, settings, request(), seed);
            assert_eq!(*response.answer(), expected);
            assert_eq!(net.attempts().len(), 1);
            assert_eq!(net.received(HOME).len(), usize::from(received));
        }

        let net = scripted(Plan::Answer(WireResponse::new(
            200,
            vec![Header::new("x-result", "known")],
            Err(BodyError::CutOff),
        )));
        let response = call(&net, settings, request(), seed);
        assert!(matches!(
            response.answer(),
            Answer::BodyUnreadable { status: 200, headers, reason: BodyError::CutOff, .. }
                if headers[0].value() == b"known"
        ));
        assert_eq!(net.attempts().len(), 1);
        assert_eq!(net.received(HOME).len(), 1);

        let net = Network::default();
        for (request, why) in [
            (
                Request::get("http://name:password@one.example"),
                NeverSent::InvalidRequest,
            ),
            (
                Request::get("ftp://one.example/path"),
                NeverSent::InvalidRequest,
            ),
            (Request::new("BAD METHOD", HOME), NeverSent::InvalidRequest),
            (
                request().with_login(Account::Missing),
                NeverSent::LoginFailed(LoginError::Refused),
            ),
            (
                request().with_login(Account::Unavailable),
                NeverSent::LoginFailed(LoginError::Unavailable),
            ),
            (
                request().with_login(Account::Slow).with_timeout_ms(5),
                NeverSent::Deadline,
            ),
        ] {
            assert_eq!(
                call(&net, settings, request, seed).answer(),
                &Answer::NeverSent(why)
            );
        }
        assert!(net.attempts().is_empty());

        let net = scripted(answer(200, b"large"));
        let result = call(&net, settings, request().with_max_body_bytes(4), seed);
        assert!(matches!(
            result.answer(),
            Answer::BodyUnreadable {
                status: 200,
                reason: BodyError::TooLarge,
                ..
            }
        ));

        let net = Network::default();
        net.push(
            Route::new(|_| true, answer(201, b"late"))
                .after_ms(20)
                .act_after_ms(15),
        );
        let result = call(
            &net,
            settings,
            Request::new("POST", HOME).with_timeout_ms(5),
            seed,
        );
        assert_eq!(
            result.answer(),
            &Answer::MayHaveBeenReceived(Uncertain::Deadline)
        );
        assert_eq!(net.received(HOME)[0].action_at, Some(VirtualTime(15)));

        let net = Network::default();
        net.push(Route::new(|_| true, answer(202, b"late")).with_body_delay(20));
        let result = call(&net, settings, request().with_timeout_ms(5), seed);
        assert!(matches!(
            result.answer(),
            Answer::BodyUnreadable {
                status: 202,
                reason: BodyError::Deadline,
                ..
            }
        ));
    }
}

#[test]
fn cancellation_and_stopping_track_dispatch() {
    let settings = Settings::default();
    for seed in 0..8 {
        for (method, login, cancel_at, stop_at, sent, stopped) in [
            ("POST", Some(Account::Slow), Some(1), None, false, true),
            ("GET", Some(Account::Slow), Some(1), None, false, true),
            ("GET", None, Some(1), None, true, true),
            ("POST", None, Some(1), None, true, false),
            ("GET", Some(Account::Slow), None, Some(1), false, true),
            ("GET", None, None, Some(1), true, true),
            ("POST", None, None, Some(1), true, false),
            ("POST", Some(Account::Slow), None, Some(1), false, true),
        ] {
            let net = Network::default();
            net.push(Route::new(|_| true, answer(200, b"ok")).after_ms(10));
            let mut caller = caller(Request::new(method, HOME));
            if let Some(login) = login {
                caller.initial = caller.initial.with_login(login);
            }
            caller.cancel_at = cancel_at;
            let (results, _, _) = execute(
                &net,
                Credentials::default(),
                settings,
                caller,
                seed,
                stop_at,
            );
            assert_eq!(results.len(), 1);
            if stopped {
                assert_eq!(results[0], Err(Canceled::Stopped));
            } else {
                assert!(matches!(
                    results[0].as_ref().unwrap().answer(),
                    Answer::Answered { .. }
                ));
            }
            assert_eq!(net.attempts().len(), usize::from(sent));
        }

        let net = Network::default();
        net.push(Route::new(|wire| wire.method() == "POST", answer(200, b"settled")).after_ms(20));
        net.push(
            Route::new(
                |wire| wire.method() == "GET",
                answer(200, b"read while stopping"),
            )
            .after_ms(5),
        );
        let mut caller = caller(Request::new("POST", HOME));
        caller.on_stop = Some(request());
        let (answers, _, time) = execute(
            &net,
            Credentials::default(),
            settings,
            caller,
            seed,
            Some(1),
        );
        assert_eq!(answers.len(), 2);
        assert!(answers.iter().all(|answer| answer.is_ok()));
        assert_eq!(time, 20);
    }
}

#[test]
fn empty_body_framing_preserves_explicit_headers_and_uses_the_sent_method() {
    let settings = Settings::default();
    for (method, body, framing, expected) in [
        ("POST", "", None, Some("0")),
        ("PUT", "", None, Some("0")),
        ("PATCH", "", None, Some("0")),
        ("POST", "value", None, None),
        ("GET", "", None, None),
        ("PATCH", "", Some(("CoNtEnT-LeNgTh", "00")), Some("00")),
        ("POST", "", Some(("Transfer-Encoding", "chunked")), None),
    ] {
        let net = scripted(answer(204, b""));
        let mut request = Request::new(method, HOME).with_body(body);
        if let Some((name, value)) = framing {
            request = request.with_header(Header::new(name, value));
        }
        let result = call(&net, settings, request, 0);
        assert!(matches!(
            result.answer(),
            Answer::Answered { status: 204, .. }
        ));
        let attempts = net.attempts();
        let lengths: Vec<_> = attempts[0]
            .wire
            .headers()
            .iter()
            .filter(|h| h.name().eq_ignore_ascii_case("content-length"))
            .map(Header::value)
            .collect();
        assert_eq!(
            lengths,
            expected.map(str::as_bytes).into_iter().collect::<Vec<_>>()
        );
    }

    let net = Network::default();
    net.push(redirect(303, "/finish"));
    net.push(Route::new(|_| true, answer(204, b"")));
    let result = call(
        &net,
        settings,
        Request::new("POST", format!("{HOME}/start")),
        0,
    );
    assert!(matches!(
        result.answer(),
        Answer::Redirect { status: 303, .. }
    ));
    assert_eq!(net.attempts().len(), 1);
    let next = result.redirect_request(RedirectBody::SameOrigin).unwrap();
    assert!(matches!(
        call(&net, settings, next, 0).answer(),
        Answer::Answered { status: 204, .. }
    ));
    let attempts = net.attempts();
    assert_eq!(attempts[0].wire.headers()[0].value(), b"0");
    assert_eq!(attempts[1].wire.method(), "GET");
    assert!(attempts[1].wire.headers().is_empty());
}

#[test]
fn redirect_methods_and_bodies_follow_http_rules() {
    let settings = Settings::default();
    for seed in 0..8 {
        for status in [301, 302, 303, 307, 308] {
            for method in ["GET", "HEAD", "POST", "PATCH"] {
                for body in [b"".as_slice(), b"payload"] {
                    let network = Network::default();
                    network.push(redirect(status, "finish?next=value"));
                    network.push(Route::responding(
                        |wire| wire.url() == format!("{HOME}/dir/finish?next=value"),
                        |past, _| {
                            assert_eq!(past.len(), 1);
                            assert!(past[0].received);
                            answer(200, b"done")
                        },
                    ));
                    let initial = Request::new(method, format!("{HOME}/dir/start"))
                        .with_body(body)
                        .with_header(Header::new("content-type", "text/plain"))
                        .with_header(Header::new("Digest", "sha-256=:example:"))
                        .with_header(Header::new(
                            "Last-Modified",
                            "Fri, 11 Dec 2026 08:20:00 GMT",
                        ))
                        .with_login(Account::Signature);
                    let response = call(&network, settings, initial, seed);
                    assert!(matches!(response.answer(), Answer::Redirect {
                        status: actual, location: Some(location), address_changed: false, ..
                    } if *actual == status && location == b"finish?next=value"));
                    assert_eq!(network.attempts().len(), 1);

                    let next = response.redirect_request(RedirectBody::SameOrigin).unwrap();
                    let retrieval =
                        status == 303 || matches!(status, 301 | 302) && method == "POST";
                    let expected_method = if retrieval && method != "HEAD" {
                        "GET"
                    } else {
                        method
                    };
                    assert_eq!(next.method(), expected_method);
                    assert!(matches!(
                        call(&network, settings, next, seed).answer(),
                        Answer::Answered { status: 200, .. }
                    ));
                    let [first, second]: [_; 2] = network.attempts().try_into().unwrap();
                    assert_eq!(second.wire.body(), if retrieval { &[] } else { body });
                    for name in ["content-type", "Digest", "Last-Modified"] {
                        assert_eq!(
                            second
                                .wire
                                .headers()
                                .iter()
                                .any(|header| header.name() == name),
                            !retrieval
                        );
                    }
                    let signature = |wire: &WireRequest| {
                        wire.headers()
                            .iter()
                            .find(|h| h.name() == "x-signature")
                            .unwrap()
                            .value()
                            .to_vec()
                    };
                    assert_ne!(signature(&first.wire), signature(&second.wire));
                    assert!(signature(&second.wire).ends_with(second.wire.url().as_bytes()));
                }
            }
        }
    }
}

#[test]
fn cross_origin_requests_never_forward_the_login_or_credential_headers() {
    let settings = Settings::default();
    // Exercise the same property across schemes, hosts, ports, statuses, and transport seeds.
    for seed in 0..8 {
        for target in ["http://one.example", OTHER, "https://one.example:444"] {
            for status in [301, 302, 303, 307, 308] {
                for body_policy in [RedirectBody::SameOrigin, RedirectBody::AnyOrigin] {
                    let network = Network::default();
                    network.push(redirect(status, format!("{target}/finish")));
                    network.push(Route::new(|_| true, answer(204, b"")));
                    let request = Request::new("PATCH", HOME)
                        .with_login(Account::Signature)
                        .with_header(Header::new("x-api-key", CUSTOM).sensitive())
                        .with_header(Header::new("aUtHoRiZaTiOn", BEARER))
                        .with_header(Header::new("Proxy-Authorization", BEARER))
                        .with_header(Header::new("cookie", BEARER))
                        .with_header(Header::new("Cookie2", BEARER))
                        .with_header(Header::new("referer", HOME))
                        .with_header(Header::new("origin", HOME))
                        .with_header(Header::new("host", "one.example"))
                        .with_header(Header::new("accept", "text/plain"))
                        .with_header(Header::new("content-type", "text/plain"))
                        .with_body("payload");
                    let response = call(&network, settings, request, seed);
                    assert_eq!(network.attempts().len(), 1);
                    let next = response.redirect_request(body_policy).unwrap();
                    assert!(matches!(
                        call(&network, settings, next, seed).answer(),
                        Answer::Answered { status: 204, .. }
                    ));
                    let [_, received]: [_; 2] = network.attempts().try_into().unwrap();
                    assert_eq!(received.wire.origin(), target);
                    let forward = status != 303 && body_policy == RedirectBody::AnyOrigin;
                    assert_eq!(
                        received.wire.body(),
                        if forward { b"payload".as_slice() } else { b"" }
                    );
                    assert_eq!(
                        received
                            .wire
                            .headers()
                            .iter()
                            .map(Header::name)
                            .collect::<Vec<_>>(),
                        if forward {
                            vec!["accept", "content-type"]
                        } else if status == 303 {
                            vec!["accept"]
                        } else {
                            vec!["accept", "content-length"]
                        },
                    );
                }
            }
        }
    }
}

#[test]
fn redirect_targets_are_resolved_against_the_sent_address() {
    let settings = Settings::default();
    for (login, location, expected) in [
        (
            Account::Path,
            Some("next"),
            Ok("https://one.example/signed/path-example-value/next"),
        ),
        (
            Account::Key,
            Some("?page=2"),
            Ok("https://one.example/start?page=2"),
        ),
        (
            Account::Key,
            Some("https://one.example:443/next"),
            Ok("https://one.example/next"),
        ),
        (
            Account::Path,
            Some("//two.example/next"),
            Err(RedirectError::AddressChanged),
        ),
        (
            Account::Key,
            Some("https://one.example:444/next"),
            Err(RedirectError::AddressChanged),
        ),
        (
            Account::Key,
            Some("http://one.example/next"),
            Err(RedirectError::AddressChanged),
        ),
        (
            Account::Key,
            Some("ftp://one.example/next"),
            Err(RedirectError::UnsupportedScheme),
        ),
        (
            Account::Key,
            Some("https://user:pass@one.example"),
            Err(RedirectError::InvalidLocation),
        ),
        (
            Account::Key,
            Some("https://@one.example"),
            Err(RedirectError::InvalidLocation),
        ),
        (
            Account::Key,
            Some("https:///two.example"),
            Err(RedirectError::InvalidLocation),
        ),
        (
            Account::Key,
            Some("https:next"),
            Err(RedirectError::InvalidLocation),
        ),
        (
            Account::Key,
            Some(" /ambiguous\\path "),
            Err(RedirectError::InvalidLocation),
        ),
        (
            Account::Key,
            Some("/bad%"),
            Err(RedirectError::InvalidLocation),
        ),
        (Account::Key, Some(""), Err(RedirectError::InvalidLocation)),
        (Account::Key, None, Err(RedirectError::MissingLocation)),
    ] {
        let headers = location
            .into_iter()
            .map(|value| Header::new("Location", value))
            .collect();
        let network = scripted(Plan::Answer(WireResponse::new(307, headers, Ok(vec![]))));
        let response = call(&network, settings, request().with_login(login), 0);
        assert!(matches!(response.answer(), Answer::Redirect {
            location: raw, address_changed: true, ..
        } if raw.as_deref() == location.map(str::as_bytes)));
        let next = response.redirect_request(RedirectBody::AnyOrigin);
        assert_eq!(
            next.as_ref().map(Request::url).map_err(|err| *err),
            expected
        );
        assert_eq!(network.attempts().len(), 1);
    }

    let network = Network::default();
    network.push(redirect(307, "/different"));
    let connect = Request::new("CONNECT", format!("{HOME}/start"));
    let response = call(&network, settings, connect, 0);
    assert_eq!(network.attempts().len(), 1);
    assert_eq!(
        response
            .redirect_request(RedirectBody::SameOrigin)
            .unwrap()
            .method(),
        "CONNECT"
    );

    let response = call(&scripted(answer(304, b"")), settings, request(), 0);
    assert_eq!(
        response.redirect_request(RedirectBody::SameOrigin),
        Err(RedirectError::NotRedirect)
    );
}

#[test]
fn recording_and_debug_omit_credentials_without_rewriting_server_data() {
    let settings = Settings::default();
    for (login, secret, echo) in [
        (Account::Bearer, BEARER, BEARER),
        (Account::Custom, CUSTOM, CUSTOM),
        (Account::Key, QUERY, "q%75ery%26value"),
        (Account::Path, PATH, PATH),
        (Account::Signature, SIGNATURE, SIGNATURE),
    ] {
        let location = format!("/result?copy={echo}");
        let header_name = "x-request-id";
        let body = format!(r#"{{"error":"{echo}","also":"bearer\u002dexample-value"}}"#);
        for status in [200, 401, 307] {
            let network = scripted(Plan::Answer(WireResponse::new(
                status,
                vec![
                    Header::new(header_name, echo),
                    Header::new("Location", location.as_str()),
                ],
                Ok(body.as_bytes().to_vec()),
            )));
            let credentials = Credentials::default();
            let (answers, recording, _) = execute(
                &network,
                credentials.clone(),
                settings,
                caller(request().with_login(login)),
                3,
                None,
            );
            let response = answers[0].as_ref().unwrap();
            let (headers, received) = match response.answer() {
                Answer::Answered { headers, body, .. } => (headers, body),
                Answer::Redirect {
                    headers,
                    location: returned,
                    body: Ok(body),
                    ..
                } => {
                    assert_eq!(returned.as_deref(), Some(location.as_bytes()));
                    let next = response.redirect_request(RedirectBody::SameOrigin).unwrap();
                    assert!(!format!("{next:?}").contains(echo));
                    (headers, body)
                }
                other => panic!("expected a complete answer: {other:?}"),
            };
            assert_eq!(received, body.as_bytes());
            assert_eq!(headers[0].name(), header_name);
            assert_eq!(headers[0].value(), echo.as_bytes());
            assert_eq!(credentials.0.borrow().len(), usize::from(status == 401));
            assert_eq!(network.attempts().len(), 1);
            let debug = recording
                .delivered()
                .map(|record| format!("{:?}", record.msg))
                .collect::<String>();
            assert!(debug.contains("Read HTTP example"));
            for text in [
                debug,
                format!("{:?}", headers[0]),
                format!("{:?}", response.answer()),
            ] {
                for sensitive in [secret, echo] {
                    assert!(!text.contains(sensitive), "{text}");
                }
            }
            #[cfg(feature = "serde")]
            {
                let json = recording
                    .delivered()
                    .filter_map(|record| match &record.msg {
                        Msg::Request(request) => Some(serde_json::to_string(request).unwrap()),
                        Msg::Response(response) => Some(serde_json::to_string(response).unwrap()),
                        Msg::Http(outcome) => Some(serde_json::to_string(outcome).unwrap()),
                        _ => None,
                    })
                    .collect::<String>();
                assert!(json.contains("Read HTTP example"));
                for sensitive in [secret, echo] {
                    assert!(!json.contains(sensitive), "{json}");
                }
            }
        }
    }
}

#[test]
fn application_rules_cover_metadata_and_leave_wire_values_intact() {
    let network = Network::default();
    network.push(redirect(307, "/accounts/private?show=redirect-value"));
    let url = format!("{HOME}/private#fragment-value");
    let request = Request::<Account>::get(&url).for_purpose("Read private settings");
    assert!(format!("{request:?}").contains("<hidden>"));
    let response = call(&network, Settings::default(), request, 1);
    assert!(
        matches!(response.answer(), Answer::Redirect { location: Some(location), final_url, .. }
        if location == b"/accounts/private?show=redirect-value" && final_url == &url)
    );
    let debug = format!("{response:?}");
    assert!(debug.contains("Read <hidden> settings"));
    assert!(debug.contains("/accounts/<hidden>"));
    for hidden in ["private", "fragment-value", "redirect-value"] {
        assert!(!debug.contains(hidden));
    }

    let network = Network::default();
    network.push(redirect(307, b"/\xff?key=secret"));
    let response = call(
        &network,
        Settings::default(),
        Request::get(format!("{HOME}/path?key=application-value")),
        0,
    );
    assert!(
        matches!(response.answer(), Answer::Redirect { location: Some(location), .. } if location == b"/\xff?key=secret")
    );
    assert_eq!(
        response.redirect_request(RedirectBody::SameOrigin),
        Err(RedirectError::InvalidLocation)
    );
    let debug = format!("{response:?}");
    assert!(debug.contains("/query/key"));
    assert!(!debug.contains("application-value"));
    assert!(!debug.contains("secret"));
}

#[test]
fn reused_server_headers_apply_the_rule_to_the_original_name() {
    let name = "x-private";
    let network = scripted(Plan::Answer(WireResponse::new(
        200,
        vec![Header::new(name, BEARER)],
        Ok(vec![]),
    )));
    let settings = Settings::default();
    let response = call(&network, settings, request().with_login(Account::Bearer), 0);
    let Answer::Answered { headers, .. } = response.answer() else {
        panic!("expected a complete answer");
    };
    let request = request().with_header(headers[0].clone());
    let network = scripted(Plan::Answer(WireResponse::new(
        200,
        vec![headers[0].clone(), Header::new(name, BEARER)],
        Ok(vec![]),
    )));
    let request_debug = format!("{request:?}");
    assert!(request_debug.contains("x-<hidden>"));
    assert!(!request_debug.contains(name));
    let response = call(&network, settings, request, 0);
    let Answer::Answered { headers, .. } = response.answer() else {
        panic!("expected a complete answer");
    };
    assert_eq!(headers[0].name(), name);
    assert_eq!(headers[1].name(), name);
    let debug = format!("{headers:?} {response:?}");
    assert!(debug.contains("x-<hidden>"));
    assert!(!debug.contains(name));
    assert!(!debug.contains(BEARER));
    #[cfg(feature = "serde")]
    assert_eq!(
        serde_json::to_value(&response).unwrap()["header_names"],
        serde_json::json!(["x-<hidden>", "x-<hidden>"]),
    );
}

#[test]
fn redirect_metadata_shows_the_target_and_header_names_with_a_login() {
    for origin in [HOME, OTHER] {
        let target = format!("{origin}/private/finish?cursor=private-query-value");
        let network = scripted(Plan::Answer(WireResponse::new(
            307,
            vec![
                Header::new("Location", target.as_str()),
                Header::new("X-Request-ID", "request-id-value"),
            ],
            Ok(vec![]),
        )));
        let response = call(
            &network,
            Settings::default(),
            request()
                .with_login(Account::Bearer)
                .with_body("application-body-value"),
            0,
        );
        let visible = format!("{origin}/<hidden>/finish");
        let debug = format!("{response:?}");
        assert!(debug.contains(&visible), "{debug}");
        assert!(debug.contains("X-Request-ID"), "{debug}");
        assert!(!debug.contains("cursor"), "{debug}");
        assert!(!debug.contains("request-id-value"), "{debug}");
        let next = response.redirect_request(RedirectBody::SameOrigin).unwrap();
        assert_eq!(next.url(), target);
        let next_debug = format!("{next:?}");
        assert!(
            next_debug.contains(&format!("{visible}/query/cursor")),
            "{next_debug}"
        );
        assert!(!next_debug.contains("query-value"), "{next_debug}");

        #[cfg(feature = "serde")]
        {
            let recording = serde_json::to_value(&response).unwrap();
            assert_eq!(recording["location"], visible);
            assert_eq!(
                recording["header_names"],
                serde_json::json!(["Location", "X-Request-ID"])
            );
            let recorded_request = serde_json::to_value(next).unwrap();
            assert_eq!(recorded_request["url"], format!("{visible}/query/cursor"));
        }
    }
}

#[test]
fn redirects_after_login_address_changes_record_only_the_target_origin() {
    for (login, secret) in [(Account::Path, PATH), (Account::Key, QUERY)] {
        for origin in [HOME, OTHER] {
            let target = if origin == HOME {
                format!("?copy={secret}")
            } else {
                format!("{origin}/{secret}/finish?copy=server-query-value")
            };
            let network = Network::default();
            network.push(redirect(307, target));
            let response = call(
                &network,
                Settings::default(),
                request().with_login(login),
                0,
            );
            assert!(matches!(
                response.answer(),
                Answer::Redirect {
                    address_changed: true,
                    ..
                }
            ));
            let debug = format!("{response:?}");
            assert!(
                debug.contains(&format!("location: Some({origin:?})")),
                "{debug}"
            );
            assert!(!debug.contains(secret), "{debug}");
            assert!(!debug.contains("copy"), "{debug}");
            #[cfg(feature = "serde")]
            assert_eq!(serde_json::to_value(&response).unwrap()["location"], origin);

            let next = response.redirect_request(RedirectBody::SameOrigin);
            if origin == OTHER {
                assert_eq!(next, Err(RedirectError::AddressChanged));
            } else {
                let next = next.unwrap();
                let debug = format!("{next:?}");
                assert!(debug.contains(&format!("url: {origin:?}")), "{debug}");
                assert!(!debug.contains(secret), "{debug}");
                #[cfg(feature = "serde")]
                assert_eq!(serde_json::to_value(&next).unwrap()["url"], origin);
            }
        }
    }
}

#[test]
fn follow_up_redirects_keep_origin_only_recording_after_a_login_changes_the_address() {
    let settings = Settings::default();
    for target in [
        "next?view=full".into(),
        format!("/signed/{PATH}/start/"),
        format!("{HOME}/signed/{PATH}/start/"),
        format!("/signed/{PATH}/start/next"),
        format!("/signed/{PATH}/next"),
        format!("{OTHER}/signed/{PATH}/next"),
        "/finish?view=full".into(),
    ] {
        let network = Network::default();
        network.push(redirect(307, "?page=2"));
        network.push(redirect(307, target.as_str()));
        let first = call(&network, settings, request().with_login(Account::Path), 0);
        let second = call(
            &network,
            settings,
            first.redirect_request(RedirectBody::SameOrigin).unwrap(),
            0,
        );
        assert!(matches!(
            second.answer(),
            Answer::Redirect {
                address_changed: false,
                ..
            }
        ));
        let origin = if target.starts_with(OTHER) {
            OTHER
        } else {
            HOME
        };
        let debug = format!("{second:?}");
        assert!(
            debug.contains(&format!("location: Some({origin:?})")),
            "{debug}"
        );
        assert!(!debug.contains(PATH), "{debug}");
        assert!(!debug.contains("finish"), "{debug}");
        #[cfg(feature = "serde")]
        assert_eq!(serde_json::to_value(&second).unwrap()["location"], origin);

        let next = second.redirect_request(RedirectBody::SameOrigin);
        if origin == OTHER {
            assert_eq!(next, Err(RedirectError::AddressChanged));
        } else {
            let next = next.unwrap();
            let debug = format!("{next:?}");
            assert!(debug.contains(&format!("url: {origin:?}")), "{debug}");
            assert!(!debug.contains(PATH), "{debug}");
            assert!(!debug.contains("finish"), "{debug}");
            #[cfg(feature = "serde")]
            assert_eq!(serde_json::to_value(next).unwrap()["url"], origin);
        }
    }
}

#[test]
fn login_address_changes_block_cross_origin_redirects_throughout_the_chain() {
    let settings = Settings::default();
    for (login, same_origin) in [
        (Account::Path, format!("/signed/{PATH}/start")),
        (Account::KeyIfMissing, format!("?{ENCODED_KEY_QUERY}")),
    ] {
        for same_origin_hops in [1, 3] {
            let network = Network::default();
            for _ in 0..same_origin_hops {
                network.push(redirect(307, same_origin.as_str()));
            }
            network.push(redirect(307, format!("{OTHER}/finish")));
            let mut next = request().with_login(login);
            for hop in 0..same_origin_hops {
                let response = call(&network, settings, next, 0);
                assert!(matches!(
                    response.answer(),
                    Answer::Redirect { address_changed, .. } if *address_changed == (hop == 0)
                ));
                next = response.redirect_request(RedirectBody::AnyOrigin).unwrap();
            }
            let response = call(&network, settings, next, 0);
            assert!(matches!(
                response.answer(),
                Answer::Redirect {
                    address_changed: false,
                    ..
                }
            ));
            assert_eq!(
                response.redirect_request(RedirectBody::AnyOrigin),
                Err(RedirectError::AddressChanged)
            );
            assert_eq!(network.attempts().len(), same_origin_hops + 1);
        }
    }

    let network = Network::default();
    network.push(redirect(307, format!("{OTHER}/finish")));
    let fresh = call(&network, settings, request(), 0);
    assert!(fresh.redirect_request(RedirectBody::AnyOrigin).is_ok());
}

#[test]
fn header_only_login_is_dropped_when_a_redirect_chain_changes_origin() {
    let settings = Settings::default();
    let network = Network::default();
    network.push(redirect(307, "/next"));
    network.push(redirect(307, format!("{OTHER}/finish")));
    network.push(Route::new(|_| true, answer(204, b"")));

    let mut next = request().with_login(Account::Custom);
    for _ in 0..2 {
        let response = call(&network, settings, next, 0);
        next = response.redirect_request(RedirectBody::SameOrigin).unwrap();
    }
    let response = call(&network, settings, next, 0);
    assert!(matches!(
        response.answer(),
        Answer::Answered { status: 204, .. }
    ));

    let [first, second, third]: [_; 3] = network.attempts().try_into().unwrap();
    for attempt in [first, second] {
        assert_eq!(attempt.wire.origin(), HOME);
        assert!(
            attempt
                .wire
                .headers()
                .iter()
                .any(|h| h.name() == "x-api-key")
        );
    }
    assert_eq!(third.wire.origin(), OTHER);
    assert!(third.wire.headers().is_empty());
}

#[test]
fn server_chosen_header_names_and_paths_use_the_application_rule() {
    let name = format!("x-{BEARER}");
    let target = format!("{HOME}/{BEARER}");
    let network = scripted(Plan::Answer(WireResponse::new(
        307,
        vec![
            Header::new(name.as_str(), "header-value"),
            Header::new("Location", target.as_str()),
        ],
        Ok(vec![]),
    )));
    let response = call(
        &network,
        Settings::default(),
        request().with_login(Account::Bearer),
        0,
    );
    let debug = format!("{response:?}");
    assert!(debug.contains(&name), "{debug}");
    assert!(debug.contains(&target), "{debug}");
    assert!(!debug.contains("header-value"), "{debug}");
    #[cfg(feature = "serde")]
    {
        let recording = serde_json::to_value(&response).unwrap();
        assert_eq!(recording["location"], target);
        assert_eq!(recording["header_names"][0], name);
    }
}
