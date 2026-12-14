#![cfg(feature = "reqwest")]

use std::{
    io::{self, Write},
    sync::{Arc, Mutex},
    time::Duration,
};

use ganzir_http_client::{Uncertain, WireRequest};
use ganzir_http_client_tokio::{Client, Dispatch, Incoming, Reqwest, SendError};
use tokio::{
    io::{AsyncBufRead, AsyncBufReadExt, AsyncWrite, AsyncWriteExt, BufReader},
    net::TcpListener,
    sync::{mpsc, oneshot, watch},
    task::JoinSet,
    time::{Instant, timeout},
};

async fn read_request(socket: &mut (impl AsyncBufRead + Unpin)) -> Option<String> {
    let mut request = String::new();
    let mut line = String::new();
    loop {
        if socket.read_line(&mut line).await.unwrap() == 0 {
            assert!(request.is_empty(), "incomplete request: {request}");
            return None;
        }
        request.push_str(&line);
        if line == "\r\n" {
            return Some(request);
        }
        line.clear();
    }
}

async fn answer(socket: &mut (impl AsyncWrite + Unpin)) {
    socket
        .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok")
        .await
        .unwrap();
    socket.flush().await.unwrap();
}

async fn send(client: &Reqwest, url: &str) -> Result<Incoming, SendError> {
    let wire = WireRequest::new("POST", url, vec![], vec![]).unwrap();
    timeout(
        Duration::from_secs(5),
        client.send(wire, Dispatch::default()),
    )
    .await
    .expect("timed out waiting for response")
}

fn client() -> Reqwest {
    Reqwest::new(reqwest::Client::builder().no_proxy().http1_only()).unwrap()
}

async fn assert_answer(result: Result<Incoming, SendError>) {
    let incoming = result.expect("expected an answer");
    assert_eq!(incoming.status(), 200);
    assert_eq!(
        incoming
            .read_body(2, Instant::now() + Duration::from_secs(5))
            .await
            .unwrap(),
        b"ok"
    );
}

#[derive(Clone)]
struct PoolNotice(mpsc::UnboundedSender<()>);

impl Write for PoolNotice {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let pooled = b"pooling idle connection";
        if bytes.windows(pooled.len()).any(|part| part == pooled) {
            let _ = self.0.send(());
        }
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

// The reuse tests use current-thread runtimes. Hyper finishes inserting the
// connection before the task waiting for this trace event can resume.
fn watch_pool() -> (
    tracing::subscriber::DefaultGuard,
    mpsc::UnboundedReceiver<()>,
) {
    let (notify, idle) = mpsc::unbounded_channel();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::DEBUG)
        .with_writer(move || PoolNotice(notify.clone()))
        .finish();
    (tracing::subscriber::set_default(subscriber), idle)
}

async fn wait_for_pool(idle: &mut mpsc::UnboundedReceiver<()>) {
    timeout(Duration::from_secs(5), idle.recv())
        .await
        .expect("connection should become idle")
        .expect("pool trace writer should still be active");
}

#[tokio::test]
async fn ten_consecutive_requests_share_one_connection() {
    let (_trace, mut idle) = watch_pool();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let (finish, finished) = oneshot::channel();
    let server = tokio::spawn(async move {
        let mut socket = BufReader::new(listener.accept().await.unwrap().0);
        for i in 0..10 {
            let request = read_request(&mut socket).await.unwrap();
            assert!(request.starts_with(&format!("POST /{i} HTTP/1.1\r\n")));
            answer(&mut socket).await;
        }
        finished.await.unwrap();
    });

    let client = client();
    for i in 0..10 {
        assert_answer(send(&client, &format!("http://{address}/{i}")).await).await;
        wait_for_pool(&mut idle).await;
    }
    finish.send(()).unwrap();
    server.await.unwrap();
}

#[tokio::test]
async fn closed_idle_connection_is_replaced_without_replaying() {
    let (_trace, mut pooled) = watch_pool();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let (close, idle) = oneshot::channel();
    let (closed, wait_closed) = oneshot::channel();
    let server = tokio::spawn(async move {
        let mut before = BufReader::new(listener.accept().await.unwrap().0);
        let first = read_request(&mut before).await.unwrap();
        answer(&mut before).await;
        idle.await.unwrap();
        before.shutdown().await.unwrap();
        assert!(read_request(&mut before).await.is_none());
        closed.send(()).unwrap();

        let mut after = BufReader::new(listener.accept().await.unwrap().0);
        let second = read_request(&mut after).await.unwrap();
        answer(&mut after).await;
        [first, second]
    });

    let client = client();
    assert_answer(send(&client, &format!("http://{address}/before")).await).await;
    wait_for_pool(&mut pooled).await;
    close.send(()).unwrap();
    timeout(Duration::from_secs(5), wait_closed)
        .await
        .unwrap()
        .unwrap();
    assert_answer(send(&client, &format!("http://{address}/after")).await).await;
    let requests = server.await.unwrap();
    assert!(requests[0].starts_with("POST /before HTTP/1.1\r\n"));
    assert!(requests[1].starts_with("POST /after HTTP/1.1\r\n"));
}

#[tokio::test]
async fn closing_a_reused_connection_after_receipt_keeps_the_answer_uncertain() {
    let (_trace, mut idle) = watch_pool();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let (received, requests) = oneshot::channel();
    let (finish, finished) = oneshot::channel();
    let server = tokio::spawn(async move {
        let mut socket = BufReader::new(listener.accept().await.unwrap().0);
        let first = read_request(&mut socket).await.unwrap();
        answer(&mut socket).await;
        let second = read_request(&mut socket).await.unwrap();
        drop(socket);
        received.send([first, second]).unwrap();

        tokio::select! {
            accepted = listener.accept() => {
                // Answer a replay so the client can report what it received.
                let mut replay = BufReader::new(accepted.unwrap().0);
                let _ = read_request(&mut replay).await.unwrap();
                answer(&mut replay).await;
                panic!("request was replayed");
            }
            result = finished => result.unwrap(),
        }
    });

    let client = client();
    assert_answer(send(&client, &format!("http://{address}/before")).await).await;
    wait_for_pool(&mut idle).await;
    let result = send(&client, &format!("http://{address}/close")).await;
    assert!(matches!(
        result,
        Err(SendError::MayHaveBeenReceived(Uncertain::ConnectionLost))
    ));
    let requests = requests.await.unwrap();
    assert!(requests[0].starts_with("POST /before HTTP/1.1\r\n"));
    assert!(requests[1].starts_with("POST /close HTTP/1.1\r\n"));
    finish.send(()).unwrap();
    server.await.unwrap();
}

mod diagnostics {
    use super::*;

    use std::net::SocketAddr;

    use ganzir_http_client::{Exchange, Header, Login, NeverSent, Request, Settings};
    use tokio_rustls::{
        TlsAcceptor,
        rustls::{
            ServerConfig,
            crypto::aws_lc_rs,
            pki_types::{CertificateDer, PrivateKeyDer, pem::PemObject},
        },
    };

    // The checked-in key identifies only the loopback test server.
    const LOOPBACK_PEM: &[u8] = include_bytes!("fixtures/loopback.pem");
    const HEADER_SECRET: &str = "test-header-credential";
    const QUERY_SECRET: &str = "test-query-credential";
    const PATH_SECRET: &str = "test-path-credential";

    #[derive(Clone, PartialEq, Eq)]
    struct Account;

    impl Login for Account {
        fn name(&self) -> &str {
            "loopback-account"
        }
    }

    #[derive(Clone)]
    struct Traces {
        output: Arc<Mutex<Vec<u8>>>,
        pool: PoolNotice,
    }

    impl Write for Traces {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.output.lock().unwrap().extend_from_slice(bytes);
            self.pool.write(bytes)
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    struct Logger(Mutex<Vec<String>>);
    static LOGGER: Logger = Logger(Mutex::new(Vec::new()));

    impl log::Log for Logger {
        fn enabled(&self, _: &log::Metadata<'_>) -> bool {
            true
        }

        fn log(&self, event: &log::Record<'_>) {
            self.0.lock().unwrap().push(format!(
                "{} {} {}",
                event.level(),
                event.target(),
                event.args(),
            ));
        }

        fn flush(&self) {}
    }

    async fn serve(
        mut stream: impl AsyncBufRead + AsyncWrite + Unpin,
        address: SocketAddr,
        mut stop: watch::Receiver<bool>,
    ) -> [usize; 2] {
        let mut counts = [0, 0];
        loop {
            let request = tokio::select! {
                _ = stop.changed() => break,
                request = read_request(&mut stream) => request,
            };
            let Some(request) = request else {
                break;
            };
            assert!(request.contains(&format!("x-token: {HEADER_SECRET}\r\n")));
            if request.starts_with("POST ") {
                assert!(request.starts_with(&format!(
                    "POST /{PATH_SECRET}?key={QUERY_SECRET} HTTP/1.1\r\n"
                )));
                let response = format!(
                    "HTTP/1.1 200 OK\r\nX-Echo: {HEADER_SECRET}\r\nContent-Length: 2\r\n\r\nok"
                );
                stream.write_all(response.as_bytes()).await.unwrap();
                stream.flush().await.unwrap();
                counts[0] += 1;
            } else {
                assert!(request.starts_with(&format!("CONNECT {address} HTTP/1.1\r\n")));
                stream
                    .write_all(
                        b"HTTP/1.1 403 Forbidden\r\nConnection: close\r\nContent-Length: 0\r\n\r\n",
                    )
                    .await
                    .unwrap();
                stream.flush().await.unwrap();
                counts[1] += 1;
                break;
            }
        }
        stream.shutdown().await.unwrap();
        counts
    }

    async fn serve_diagnostics(
        listener: TcpListener,
        tls: Option<TlsAcceptor>,
        mut stop: watch::Receiver<bool>,
    ) -> [usize; 2] {
        let address = listener.local_addr().unwrap();
        let mut connections = JoinSet::new();
        let mut counts = [0, 0];
        loop {
            tokio::select! {
                _ = stop.changed() => break,
                accepted = listener.accept() => {
                    let (socket, _) = accepted.unwrap();
                    let tls = tls.clone();
                    let stop = stop.clone();
                    connections.spawn(async move {
                        if let Some(tls) = tls {
                            serve(BufReader::new(tls.accept(socket).await.unwrap()), address, stop).await
                        } else {
                            serve(BufReader::new(socket), address, stop).await
                        }
                    });
                }
            }
        }
        while let Some(connection) = connections.join_next().await {
            let [posts, connects] = connection.unwrap();
            counts[0] += posts;
            counts[1] += connects;
        }
        counts
    }

    fn with_login(method: &str, origin: &str) -> WireRequest {
        let request = Request::new(method, origin).with_login(Account);
        let exchange = Exchange::new(request, Settings::default());
        let mut wire = exchange.wire().unwrap();
        let mut login = exchange.login_request(&mut wire);
        login.set_path(&format!("/{PATH_SECRET}"));
        login.append_query("key", QUERY_SECRET);
        login.set_header(Header::new("x-token", HEADER_SECRET.as_bytes()));
        wire
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn http_and_https_transport_diagnostics_do_not_expose_logins() {
        let (notify, mut idle) = mpsc::unbounded_channel();
        let output = Arc::new(Mutex::new(Vec::new()));
        let sink = Traces {
            output: output.clone(),
            pool: PoolNotice(notify),
        };
        tracing::subscriber::set_global_default(
            tracing_subscriber::fmt()
                .with_max_level(tracing::Level::TRACE)
                .with_ansi(false)
                .without_time()
                .with_writer(move || sink.clone())
                .finish(),
        )
        .unwrap();
        log::set_logger(&LOGGER).unwrap();
        log::set_max_level(log::LevelFilter::Trace);

        let certificate = CertificateDer::from_pem_slice(LOOPBACK_PEM).unwrap();
        let key = PrivateKeyDer::from_pem_slice(LOOPBACK_PEM).unwrap();
        let tls = TlsAcceptor::from(Arc::new(
            ServerConfig::builder_with_provider(Arc::new(aws_lc_rs::default_provider()))
                .with_safe_default_protocol_versions()
                .unwrap()
                .with_no_client_auth()
                .with_single_cert(vec![certificate], key)
                .unwrap(),
        ));

        for (encrypted, separate_connection) in
            [(false, false), (false, true), (true, false), (true, true)]
        {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let address = listener.local_addr().unwrap();
            let scheme = if encrypted { "https" } else { "http" };
            let origin = format!("{scheme}://{address}");
            let (stop, stopped) = watch::channel(false);
            let server = tokio::spawn(serve_diagnostics(
                listener,
                encrypted.then(|| tls.clone()),
                stopped,
            ));
            let root = reqwest::Certificate::from_pem(LOOPBACK_PEM).unwrap();
            let client = || {
                Reqwest::new(
                    reqwest::Client::builder()
                        .no_proxy()
                        .http1_only()
                        .connection_verbose(true)
                        .timeout(Duration::from_secs(5))
                        .tls_certs_only([root.clone()]),
                )
                .unwrap()
            };
            let post_client = client();
            assert_answer(
                post_client
                    .send(with_login("POST", &origin), Dispatch::default())
                    .await,
            )
            .await;
            wait_for_pool(&mut idle).await;
            let fresh_client = separate_connection.then(client);
            let connect_client = fresh_client.as_ref().unwrap_or(&post_client);
            let connect = connect_client
                .send(with_login("CONNECT", &origin), Dispatch::default())
                .await
                .expect("expected the server to refuse the CONNECT request");
            assert_eq!(connect.status(), 403);
            stop.send(true).unwrap();
            assert_eq!(
                timeout(Duration::from_secs(5), server)
                    .await
                    .unwrap()
                    .unwrap(),
                [1, 1]
            );
        }

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let (socket, _) = listener.accept().await.unwrap();
            assert!(tls.accept(socket).await.is_err());
        });
        let untrusted = Reqwest::new(
            reqwest::Client::builder()
                .no_proxy()
                .timeout(Duration::from_secs(5))
                .tls_certs_only([]),
        )
        .unwrap();
        let result = untrusted
            .send(
                with_login("POST", &format!("https://{address}")),
                Dispatch::default(),
            )
            .await;
        assert!(matches!(
            result,
            Err(SendError::NeverSent(NeverSent::NoConnection(
                ganzir_http_client::ConnectionFailure::UntrustedCertificate
            )))
        ));
        timeout(Duration::from_secs(5), server)
            .await
            .unwrap()
            .unwrap();

        let traces = String::from_utf8(output.lock().unwrap().clone()).unwrap();
        let logs = LOGGER.0.lock().unwrap().join("\n");
        assert!(traces.contains("pooling idle connection"), "{traces}");
        assert!(logs.contains("starting new connection"), "{logs}");
        assert!(logs.contains("rustls::client"), "{logs}");
        for secret in [HEADER_SECRET, QUERY_SECRET, PATH_SECRET] {
            assert!(!traces.contains(secret), "{traces}");
            assert!(!logs.contains(secret), "{logs}");
        }
    }
}
