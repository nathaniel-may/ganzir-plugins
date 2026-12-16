use std::{borrow::Cow, cell::RefCell, convert::Infallible, rc::Rc, sync::Arc};

use ganzir::{
    Answer as Terminal, App, ExitReason, Logic, LogicDefinition, Out, RequestId, ShutdownRequested,
    Started, Wiring,
};
use ganzir_http_client::{
    Answer, Login, LoginRequest, Outcome, Request, Response, Settings, WireRequest,
};
use ganzir_http_client_tokio::{
    Client, Dispatch, Incoming, LoginError, Logins, OnRejected, SendError, Task, plugin,
};
use ganzir_run::{InstanceId, NoWitness};

#[derive(Clone, PartialEq, Eq)]
struct Account;
impl Login for Account {
    fn name(&self) -> &str {
        "test-account"
    }

    fn redact(text: &str) -> Cow<'_, str> {
        assert_ne!(text, "etag", "test redactor panic");
        if text.contains("private-purpose") {
            Cow::Owned(text.replace("private-purpose", "<purpose>"))
        } else {
            Cow::Borrowed(text)
        }
    }
}

const SECRET: &str = "example-value-for-echo";
const BEARER: &str = "example-bearer-value";
const CUSTOM: &str = "example-custom-value";
const PATH: &str = "example-secret-path";
const SIGNATURE: &str = "example-signature-value";
const SECRETS: [&str; 5] = [SECRET, BEARER, CUSTOM, PATH, SIGNATURE];
struct Credentials;
impl Logins<Account> for Credentials {
    fn complete<'a>(
        &'a self,
        _: &'a Account,
        mut request: LoginRequest<'a>,
    ) -> Task<'a, Result<Option<OnRejected>, LoginError>> {
        Box::pin(async move {
            let address = request.request().url();
            let path = address
                .split_once("://")
                .and_then(|(_, address)| address.split_once('/'))
                .map_or("", |(_, path)| path);
            let path = format!("/{path}/{PATH}");
            request.set_path(&path);
            request.set_header(ganzir_http_client::Header::new(
                "Authorization",
                format!("Bearer {BEARER}"),
            ));
            request.set_header(ganzir_http_client::Header::new("X-API-Key", CUSTOM));
            request.set_header(ganzir_http_client::Header::new("X-Signature", SIGNATURE));
            request.append_query("secret", SECRET);
            Ok(None)
        })
    }
}

ganzir_macros::messages! {
    enum Msg {
        Request(Request<Account>),
        Response(Response<Account>),
        Progress(Outcome<Account>),
    }
}

struct Caller {
    requests: std::vec::IntoIter<Request<Account>>,
    answers: Rc<RefCell<Vec<Response<Account>>>>,
}

impl LogicDefinition for Caller {
    type Command = Infallible;
    type Outcome = Infallible;
    fn name() -> Cow<'static, str> {
        "caller".into()
    }
}

impl Logic<Msg> for Caller {
    fn wire(w: &mut Wiring<Self, Msg>) {
        w.on(|this: &mut Self, _: &Started, out: &mut Out<Msg, Self>| this.next(out))
            .on(
                |this: &mut Self,
                 answer: Terminal<'_, Request<Account>>,
                 _: RequestId<Request<Account>>,
                 out: &mut Out<Msg, Self>| {
                    let Terminal::Response(answer) = answer else {
                        panic!("expected a Response");
                    };
                    this.answers.borrow_mut().push(answer.clone());
                    this.next(out);
                },
            );
    }
}

impl Caller {
    fn next(&mut self, out: &mut Out<Msg, Self>) {
        if let Some(request) = self.requests.next() {
            let _ = out.request(request);
        } else {
            out.send(ShutdownRequested);
        }
    }
}

fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap()
}

fn execute(
    rt: tokio::runtime::Runtime,
    client: impl Client,
    requests: Vec<Request<Account>>,
) -> Vec<Response<Account>> {
    execute_with(rt, client, Credentials, requests)
}

fn execute_with(
    rt: tokio::runtime::Runtime,
    client: impl Client,
    logins: impl Logins<Account>,
    requests: Vec<Request<Account>>,
) -> Vec<Response<Account>> {
    let answers = Rc::new(RefCell::new(Vec::new()));
    let http = plugin(client, logins, Settings::default());
    let app = App::builder().add_plugin(http).add_plugin(Caller {
        requests: requests.into_iter(),
        answers: answers.clone(),
    });
    let result = ganzir_tokio::run(
        ganzir_tokio::MultiThread::try_from(rt).expect("multi-thread runtime"),
        app.build().expect("valid wiring"),
        Default::default(),
        &(),
        InstanceId::from_seed(0),
        &mut NoWitness,
    );
    assert_eq!(result.exit, ExitReason::Clean);
    answers.take()
}

struct Custom;
impl Client for Custom {
    fn send(&self, wire: WireRequest, dispatch: Dispatch) -> Task<'_, Result<Incoming, SendError>> {
        Box::pin(async move {
            assert_eq!(wire.method(), "PATCH-WEATHER");
            assert_eq!(wire.body(), b"two bytes plus");
            assert!(wire.url().ends_with(SECRET));
            assert!(dispatch.begin());
            Ok(Incoming::complete(202, vec![], b"queued".to_vec()))
        })
    }
}

#[test]
fn injected_client_is_preserved_and_handles_extension_methods() {
    let client = Arc::new(Custom);
    let (_, adapter) = plugin(client.clone(), Credentials, Settings::default());
    assert!(Arc::ptr_eq(adapter.client(), &client));
    let request = Request::new("PATCH-WEATHER", "https://example.test/forecast")
        .with_body(b"two bytes plus")
        .with_login(Account);
    let answers = execute(runtime(), client, vec![request]);
    assert!(matches!(
        answers[0].answer(),
        Answer::Answered { status: 202, body, .. } if body == b"queued"
    ));
}

#[cfg(feature = "reqwest")]
mod local {
    use super::*;

    use std::{io::Write, sync::Mutex, time::Duration};

    use ganzir_http_client::{BodyError, NeverSent, RedirectBody, Uncertain};
    use ganzir_http_client_tokio::Reqwest;
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::{TcpListener, TcpSocket, TcpStream},
    };

    #[derive(Clone, Default)]
    struct Logs(Arc<Mutex<Vec<u8>>>);
    impl Write for Logs {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            Write::write(&mut *self.0.lock().unwrap(), bytes)
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    struct Logger;
    static LOGGER: Logger = Logger;
    static RECORDS: Mutex<Vec<String>> = Mutex::new(Vec::new());

    impl log::Log for Logger {
        fn enabled(&self, _: &log::Metadata<'_>) -> bool {
            true
        }

        fn log(&self, record: &log::Record<'_>) {
            RECORDS.lock().unwrap().push(record.args().to_string());
        }

        fn flush(&self) {}
    }

    async fn read_request(socket: &mut TcpStream) -> String {
        let mut bytes = Vec::new();
        loop {
            bytes.push(socket.read_u8().await.unwrap());
            if bytes.ends_with(b"\r\n\r\n") {
                return String::from_utf8(bytes).unwrap();
            }
        }
    }

    #[test]
    fn real_requests_preserve_certainty_limits_and_hide_wire_data() {
        let logs = Logs::default();
        let output = logs.clone();
        tracing::subscriber::set_global_default(
            tracing_subscriber::fmt()
                .with_max_level(tracing::Level::TRACE)
                .with_ansi(false)
                .without_time()
                .with_writer(move || output.clone())
                .finish(),
        )
        .unwrap();
        log::set_logger(&LOGGER).unwrap();
        log::set_max_level(log::LevelFilter::Trace);
        let rt = runtime();
        // Keep the refused port bound without listening so another test
        // process cannot start accepting connections to it.
        let refused = TcpSocket::new_v4().unwrap();
        refused.bind("127.0.0.1:0".parse().unwrap()).unwrap();
        let refused_address = refused.local_addr().unwrap();
        let listener = rt.block_on(TcpListener::bind("127.0.0.1:0")).unwrap();
        let address = listener.local_addr().unwrap();
        let received = Arc::new(Mutex::new(Vec::new()));
        let captures = received.clone();
        rt.spawn(async move {
            for index in 0..8 {
                let (mut socket, _) = listener.accept().await.unwrap();
                let wire = read_request(&mut socket).await;
                captures.lock().unwrap().push(wire);
                match index {
                    0 => {
                        let body = SECRET;
                        let response = format!("HTTP/1.1 401 Unauthorized\r\nConnection: close\r\nContent-Length: {}\r\nX-Echo: {SECRET}\r\n\r\n{body}", body.len());
                        socket.write_all(response.as_bytes()).await.unwrap();
                    }
                    1 => {}
                    2 => socket.write_all(b"HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: 5\r\n\r\nlarge").await.unwrap(),
                    3 => socket.write_all(b"HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: 10\r\n\r\nshort").await.unwrap(),
                    4 => socket.write_all(b"HTTP/1.1 201 Created\r\nETag: example\r\nConnection: close\r\nContent-Length: 0\r\n\r\n").await.unwrap(),
                    5 => {
                        let echoed = SECRETS.join("/");
                        let response = format!(
                            "HTTP/1.1 307 Temporary Redirect\r\nConnection: close\r\nLocation: /{echoed}?copy={echoed}\r\nX-Request-ID: {echoed}\r\nContent-Length: {}\r\n\r\n{echoed}",
                            echoed.len()
                        );
                        socket.write_all(response.as_bytes()).await.unwrap();
                    }
                    6 => {
                        let echoed = SECRETS.join("/");
                        let response = format!(
                            "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{echoed}",
                            echoed.len()
                        );
                        socket.write_all(response.as_bytes()).await.unwrap();
                    }
                    _ => {
                        socket.write_all(b"HTTP/1.1 202 Accepted\r\nConnection: close\r\nContent-Length: 4\r\n\r\n").await.unwrap();
                        tokio::time::sleep(Duration::from_secs(1)).await;
                    }
                }
            }
        });
        let url = |path| format!("http://{address}/{path}");
        let client = Reqwest::new(
            reqwest::Client::builder()
                .no_proxy()
                .connection_verbose(true)
                .pool_max_idle_per_host(10),
        )
        .unwrap();
        let answers = execute(
            rt,
            client,
            vec![
                Request::get(format!("http://{refused_address}"))
                    .for_purpose("Refused private-purpose")
                    .with_login(Account),
                Request::get(url("echo"))
                    .with_login(Account)
                    .for_purpose("Echo"),
                Request::new("POST", url("drop"))
                    .with_login(Account)
                    .for_purpose("Lost"),
                Request::get(url("large"))
                    .with_login(Account)
                    .with_max_body_bytes(4),
                Request::get(url("cut")).with_login(Account),
                Request::new("POST", url("panic"))
                    .with_login(Account)
                    .with_timeout_ms(500),
                Request::get(url("redirect")).with_login(Account),
                Request::get(url("ok")).with_login(Account),
                Request::get(url("slow"))
                    .with_login(Account)
                    .with_timeout_ms(250),
            ],
        );
        assert_eq!(
            answers[0].answer(),
            &Answer::NeverSent(NeverSent::NoConnection(
                ganzir_http_client::ConnectionFailure::ConnectionRefused
            ))
        );
        let Answer::Answered {
            status: 401,
            headers,
            body,
            ..
        } = answers[1].answer()
        else {
            panic!("expected a complete unauthorized answer: {:?}", answers[1]);
        };
        assert_eq!(body, SECRET.as_bytes());
        let echoed = headers.iter().find(|h| h.name() == "x-echo").unwrap();
        assert_eq!(echoed.value(), SECRET.as_bytes());
        assert_eq!(
            answers[2].answer(),
            &Answer::MayHaveBeenReceived(Uncertain::ConnectionLost)
        );
        assert!(matches!(
            answers[3].answer(),
            Answer::BodyUnreadable {
                status: 200,
                reason: BodyError::TooLarge,
                ..
            }
        ));
        assert!(matches!(
            answers[4].answer(),
            Answer::BodyUnreadable {
                status: 200,
                reason: BodyError::CutOff,
                ..
            }
        ));
        assert_eq!(
            answers[5].answer(),
            &Answer::MayHaveBeenReceived(Uncertain::AdapterFailed)
        );
        let echoed = SECRETS.join("/");
        assert!(matches!(
            answers[6].answer(),
            Answer::Redirect { status: 307, location: Some(location), address_changed: true, body: Ok(body), .. }
                if location == format!("/{echoed}?copy={echoed}").as_bytes() && body == echoed.as_bytes()
        ));
        let next = answers[6]
            .redirect_request(RedirectBody::SameOrigin)
            .unwrap();
        assert!(
            matches!(answers[7].answer(), Answer::Answered { status: 200, body, .. } if body == echoed.as_bytes())
        );
        assert!(matches!(
            answers[8].answer(),
            Answer::BodyUnreadable {
                status: 202,
                reason: BodyError::Deadline,
                ..
            }
        ));
        let received = received.lock().unwrap();
        assert_eq!(received.len(), 8);
        assert!(received[4].starts_with("POST /panic/"));
        for index in [1, 4] {
            assert!(
                received[index]
                    .lines()
                    .any(|line| line == "content-length: 0")
            );
        }
        assert_eq!(
            received
                .iter()
                .filter(|request| request.starts_with("POST /drop/"))
                .count(),
            1
        );
        assert!(received[0].contains(SECRET));
        let logs = String::from_utf8(logs.0.lock().unwrap().clone()).unwrap();
        assert!(logs.contains("Echo"));
        assert!(logs.contains("x-request-id"));
        assert!(logs.contains("Refused <purpose>"));
        assert!(!logs.contains("private-purpose"));
        let log_records = RECORDS.lock().unwrap().join("\n");
        assert!(log_records.contains("starting new connection"));
        for secret in SECRETS {
            assert!(!logs.contains(secret), "{logs}");
            assert!(!log_records.contains(secret), "{log_records}");
            assert!(!format!("{answers:?} {next:?}").contains(secret));
            #[cfg(feature = "serde")]
            assert!(
                !serde_json::to_string(&(&answers, &next))
                    .unwrap()
                    .contains(secret)
            );
        }
    }
}

struct CapacityLimited;

impl Client for CapacityLimited {
    fn send(
        &self,
        request: WireRequest,
        dispatch: Dispatch,
    ) -> Task<'_, Result<Incoming, SendError>> {
        Box::pin(async move {
            if request.method() == "POST" {
                // The write has no capacity until it is canceled.
                std::future::pending::<()>().await;
            }
            assert!(dispatch.begin());
            Ok(Incoming::complete(204, vec![], vec![]))
        })
    }
}

struct CancelWrite {
    id: Option<RequestId<Request<Account>>>,
    canceled: Rc<RefCell<bool>>,
}

impl LogicDefinition for CancelWrite {
    type Command = Infallible;
    type Outcome = Infallible;
    fn name() -> Cow<'static, str> {
        "cancel-write".into()
    }
}

impl Logic<Msg> for CancelWrite {
    fn wire(w: &mut Wiring<Self, Msg>) {
        w.on(|this: &mut Self, _: &Started, out: &mut Out<Msg, Self>| {
            this.id =
                Some(out.request(
                    Request::new("POST", "https://example.test/write").with_timeout_ms(500),
                ));
            let _ = out.request(Request::get("https://example.test/read"));
        })
        .on(
            |this: &mut Self,
             answer: Terminal<'_, Request<Account>>,
             id: RequestId<Request<Account>>,
             out: &mut Out<Msg, Self>| {
                if Some(id) == this.id {
                    *this.canceled.borrow_mut() =
                        answer == Terminal::Canceled(ganzir::Canceled::Stopped);
                    out.send(ShutdownRequested);
                } else if let Some(write) = this.id {
                    out.cancel(write);
                }
            },
        );
    }
}

#[test]
fn a_write_waiting_for_client_capacity_can_be_stopped() {
    let canceled = Rc::new(RefCell::new(false));
    let app = App::builder()
        .add_plugin(plugin(CapacityLimited, Credentials, Settings::default()))
        .add_plugin(CancelWrite {
            id: None,
            canceled: canceled.clone(),
        });
    let result = ganzir_tokio::run(
        ganzir_tokio::MultiThread::try_from(runtime()).expect("multi-thread runtime"),
        app.build().expect("valid wiring"),
        Default::default(),
        &(),
        InstanceId::from_seed(0),
        &mut NoWitness,
    );
    assert_eq!(result.exit, ExitReason::Clean);
    assert!(*canceled.borrow());
}

struct PanickingLogin;

impl Logins<Account> for PanickingLogin {
    fn complete<'a>(
        &'a self,
        _: &'a Account,
        _: LoginRequest<'a>,
    ) -> Task<'a, Result<Option<OnRejected>, LoginError>> {
        Box::pin(async { panic!("test login panic") })
    }
}

#[test]
fn a_login_panic_reports_that_nothing_was_sent() {
    let request = Request::new("POST", "https://example.test/write")
        .with_login(Account)
        .with_timeout_ms(500);
    let answers = execute_with(runtime(), CapacityLimited, PanickingLogin, vec![request]);
    assert_eq!(
        answers[0].answer(),
        &Answer::NeverSent(ganzir_http_client::NeverSent::AdapterFailed)
    );
}
