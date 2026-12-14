//! What the shared HTTP client logs while it sends the App's requests, with and
//! without TLS: no credential and no repository, at any level.

use std::io::{self, Write};
use std::process::Command;
use std::sync::{Arc, Mutex};

use ganzir_github_app::{
    AppAuth, AppKey, GithubApp, Installation, Level, MintError, Permission, Permissions,
    Repository, permissions, system_clock,
};
use ganzir_http_client_tokio::Reqwest;
use serde_json::json;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio_rustls::TlsAcceptor;
use tokio_rustls::rustls::ServerConfig;
use tokio_rustls::rustls::crypto::aws_lc_rs;
use tokio_rustls::rustls::pki_types::pem::PemObject;
use tokio_rustls::rustls::pki_types::{CertificateDer, PrivateKeyDer};
use tracing::level_filters::LevelFilter;
use tracing_subscriber::fmt::format::FmtSpan;

const READ: Permissions = permissions![(Permission::ISSUES, Level::Read)];
const TOKEN: &str = "ghs_logged_nowhere";
const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures");
/// What the application's rule hides.
const OWNER: &str = "secretive-owner";
const NAME: &str = "unreleased-product";

/// Everything the subscriber wrote.
#[derive(Clone, Default)]
struct Captured(Arc<Mutex<Vec<u8>>>);

impl Write for Captured {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Reads one request, headers and body, and returns its bearer.
async fn bearer(stream: &mut (impl AsyncRead + Unpin)) -> String {
    let mut request = Vec::new();
    loop {
        let mut chunk = [0; 4096];
        let read = stream.read(&mut chunk).await.unwrap();
        assert_ne!(read, 0, "the client closed before sending its request");
        request.extend_from_slice(&chunk[..read]);
        let text = String::from_utf8_lossy(&request);
        let Some((head, body)) = text.split_once("\r\n\r\n") else {
            continue;
        };
        let header = |name: &str| {
            head.lines().find_map(|line| {
                let (key, value) = line.split_once(": ")?;
                key.eq_ignore_ascii_case(name).then(|| value.to_owned())
            })
        };
        let length = header("content-length").map_or(0, |length| length.parse().unwrap());
        if body.len() >= length {
            return header("authorization")
                .unwrap()
                .strip_prefix("Bearer ")
                .unwrap()
                .to_owned();
        }
    }
}

trait Stream: AsyncRead + AsyncWrite + Unpin {}
impl<T: AsyncRead + AsyncWrite + Unpin> Stream for T {}

/// Sends the App's requests to a local listener, over TLS when given an acceptor,
/// and returns the bearer of each: one mint that works, one GitHub fails, one cut off
/// partway through, a read that works, and one that GitHub redirects on its own
/// address and one that it redirects elsewhere.
async fn act_as_the_app(tls: Option<TlsAcceptor>) -> Vec<String> {
    let granted = json!({
        "token": TOKEN,
        "expires_at": "2099-01-01T00:00:00Z",
        "permissions": {"issues": "read", "metadata": "read"},
        "repositories": [{"full_name": format!("{OWNER}/{NAME}")}],
    })
    .to_string();
    let echoed = json!({"message": format!("bad token {TOKEN} for {OWNER}/{NAME}")}).to_string();
    let moved = format!("302 Found\r\nlocation: /repos/{OWNER}/{NAME}/moved");
    let elsewhere = format!("302 Found\r\nlocation: http://localhost:1/{OWNER}/{NAME}");
    let answers = [
        ("201 Created", granted.clone(), granted.len()),
        ("500 Internal Server Error", echoed.clone(), echoed.len()),
        ("201 Created", granted.clone(), granted.len() + 100),
        (&moved, String::new(), 0),
        ("200 OK", echoed.clone(), echoed.len()),
        (&elsewhere, String::new(), 0),
    ];

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let scheme = if tls.is_some() { "https" } else { "http" };
    let base_uri = format!("{scheme}://{}", listener.local_addr().unwrap());
    let ca = std::fs::read(format!("{FIXTURES}/test-only-tls-ca.pem")).unwrap();
    let ca = reqwest::Certificate::from_pem(&ca).unwrap();
    let builder = reqwest::Client::builder().no_proxy().tls_certs_only([ca]);
    let client = Arc::new(Reqwest::new(builder).unwrap());
    let auth = || {
        let key = AppKey::for_tests().unwrap();
        AppAuth::new(key, 42, client.clone(), &base_uri, system_clock())
            .with_hiding_rule(|text| text.replace(OWNER, "an owner").replace(NAME, "a repo"))
    };
    let app = GithubApp::new(
        auth(),
        Installation {
            id: 7,
            account: OWNER.into(),
        },
    );
    let repo = Repository {
        owner: OWNER.into(),
        name: NAME.into(),
    };
    let github = async {
        let mut bearers = Vec::new();
        for (status, body, length) in answers {
            let (stream, _) = listener.accept().await.unwrap();
            let mut stream: Box<dyn Stream> = match &tls {
                Some(tls) => Box::new(tls.accept(stream).await.unwrap()),
                None => Box::new(stream),
            };
            bearers.push(bearer(&mut stream).await);
            let answer = format!(
                "HTTP/1.1 {status}\r\ncontent-type: application/json\r\n\
                 content-length: {length}\r\nconnection: close\r\n\r\n{body}"
            );
            stream.write_all(answer.as_bytes()).await.unwrap();
            stream.shutdown().await.unwrap();
        }
        bearers
    };
    let client = async {
        let token = app.token(&repo, READ).await.unwrap();
        assert_eq!(token.expose(), TOKEN);
        for _ in 0..2 {
            app.forget_tokens();
            let failed = app.token(&repo, READ).await;
            assert!(matches!(failed, Err(MintError::Failed(_))), "{failed:?}");
        }
        let path = format!("/repos/{OWNER}/{NAME}/installation");
        for status in [302, 200, 302] {
            assert_eq!(auth().get(&path).await.unwrap().status, status);
        }
    };
    tokio::join!(github, client).0
}

/// Every way a logger might write `text`: as it is, or as its bytes.
fn renderings(text: &str) -> [String; 4] {
    let bytes = |render: fn(&u8) -> String, between| {
        let rendered: Vec<_> = text.as_bytes().iter().map(render).collect();
        rendered.join(between)
    };
    [
        text.to_owned(),
        bytes(|b| format!("{b:02x}"), ""),
        bytes(|b| b.to_string(), ", "),
        bytes(|b| format!("0x{b:02x}"), ", "),
    ]
}

fn assert_nothing_secret(logs: &str, bearers: &[String]) {
    // No header at all, so nothing depends on the JWT's being marked sensitive.
    let lower = logs.to_lowercase();
    assert!(
        !lower.contains("authorization"),
        "a header was logged:\n{logs}"
    );
    assert_eq!(bearers.len(), 6);
    for jwt in bearers {
        assert!(jwt.starts_with("eyJ"), "the listener saw no JWT");
        // No part of it either: the signature alone identifies the credential.
        for part in jwt.split('.').chain([jwt.as_str()]).flat_map(renderings) {
            assert!(!logs.contains(&part), "a JWT was logged:\n{logs}");
        }
    }
    for secret in [TOKEN, OWNER, NAME].into_iter().flat_map(renderings) {
        assert!(!logs.contains(&secret), "{secret} was logged:\n{logs}");
    }
}

fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
}

fn subscriber(captured: &Captured) -> impl tracing::Subscriber + Send + Sync + use<> {
    let writer = captured.clone();
    tracing_subscriber::fmt()
        .with_max_level(LevelFilter::TRACE)
        .with_span_events(FmtSpan::FULL)
        .with_ansi(false)
        .with_writer(move || writer.clone())
        .finish()
}

impl Captured {
    fn text(&self) -> String {
        String::from_utf8(self.0.lock().unwrap().clone()).unwrap()
    }
}

#[test]
fn no_log_at_any_level_holds_the_jwt_or_a_token() {
    let captured = Captured::default();
    // One thread, so the subscriber sees everything the client does.
    let bearers = tracing::subscriber::with_default(subscriber(&captured), || {
        runtime().block_on(act_as_the_app(None))
    });
    let logs = captured.text();
    // The capture reached the client's connections.
    for expected in ["TRACE", "hyper_util::client::legacy::pool"] {
        assert!(logs.contains(expected), "no {expected} in:\n{logs}");
    }
    assert_nothing_secret(&logs, &bearers);
}

/// Writes everything logged through `log` to the same place as `tracing`.
impl log::Log for Captured {
    fn enabled(&self, _: &log::Metadata<'_>) -> bool {
        true
    }

    fn log(&self, record: &log::Record<'_>) {
        writeln!(
            self.clone(),
            "log {} {}: {}",
            record.level(),
            record.target(),
            record.args()
        )
        .unwrap();
    }

    fn flush(&self) {}
}

/// Runs in a process of its own, where every logger can be replaced.
#[test]
fn no_log_of_an_encrypted_connection_holds_the_jwt_or_a_token() {
    const CHILD: &str = "GITHUB_APP_TEST_TLS_LOGS";
    if std::env::var_os(CHILD).is_none() {
        let child = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "no_log_of_an_encrypted_connection_holds_the_jwt_or_a_token",
            ])
            .env(CHILD, "1")
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&child.stdout);
        assert!(child.status.success(), "{said}");
        assert!(said.contains("1 passed"), "{said}");
        return;
    }

    let captured = Captured::default();
    log::set_boxed_logger(Box::new(captured.clone())).unwrap();
    log::set_max_level(log::LevelFilter::Trace);
    tracing::subscriber::set_global_default(subscriber(&captured)).unwrap();

    let chain = vec![
        CertificateDer::from_pem_file(format!("{FIXTURES}/test-only-tls-server.pem")).unwrap(),
    ];
    let key =
        PrivateKeyDer::from_pem_file(format!("{FIXTURES}/test-only-tls-server-key.pem")).unwrap();
    let provider = Arc::new(aws_lc_rs::default_provider());
    let config = ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(chain, key)
        .unwrap();
    let bearers = runtime().block_on(act_as_the_app(Some(Arc::new(config).into())));

    let logs = captured.text();
    // The capture reached the client's side of the TLS library and the HTTP client,
    // through `log`, and the connections between them, through `tracing`.
    for expected in [
        "log TRACE rustls::client",
        "log DEBUG rustls",
        "log DEBUG reqwest::connect",
        "hyper_util::client::legacy::pool",
    ] {
        assert!(logs.contains(expected), "no {expected} in:\n{logs}");
    }
    assert_nothing_secret(&logs, &bearers);
}
