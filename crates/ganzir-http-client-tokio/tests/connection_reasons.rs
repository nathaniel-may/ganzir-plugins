#![cfg(feature = "reqwest")]

use std::{io, sync::Arc, time::Duration};

use ganzir_http_client::{ConnectionFailure, NeverSent, Uncertain, WireRequest};
use ganzir_http_client_tokio::{Client, Dispatch, Reqwest, SendError};

use reqwest::{
    ClientBuilder,
    dns::{Name, Resolve, Resolving},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
    time::timeout,
};
use tokio_rustls::{
    TlsAcceptor,
    rustls::{
        ClientConfig, RootCertStore, ServerConfig,
        crypto::aws_lc_rs,
        pki_types::{CertificateDer, PrivateKeyDer, UnixTime, pem::PemObject},
        time_provider::TimeProvider,
    },
};

const LOOPBACK_PEM: &[u8] = include_bytes!("fixtures/loopback.pem");
const TEST_LIMIT: Duration = Duration::from_secs(5);

fn builder() -> ClientBuilder {
    reqwest::Client::builder().no_proxy().http1_only()
}

async fn send(builder: ClientBuilder, url: &str) -> SendError {
    let client = Reqwest::new(builder).unwrap();
    let wire = WireRequest::new("POST", url, vec![], b"request payload".to_vec()).unwrap();
    match timeout(TEST_LIMIT, client.send(wire, Dispatch::default())).await {
        Ok(Err(error)) => error,
        Ok(Ok(answer)) => panic!("expected no answer, received status {}", answer.status()),
        Err(_) => panic!("timed out waiting for a transport failure"),
    }
}

async fn check(builder: ClientBuilder, url: &str, reason: ConnectionFailure) {
    assert_eq!(
        send(builder, url).await,
        SendError::NeverSent(NeverSent::NoConnection(reason)),
    );
}

struct FailedResolver(io::ErrorKind);

impl Resolve for FailedResolver {
    fn resolve(&self, _: Name) -> Resolving {
        let kind = self.0;
        Box::pin(async move { Err(io::Error::from(kind).into()) })
    }
}

#[tokio::test]
async fn dns_failures() {
    for kind in [io::ErrorKind::NotFound, io::ErrorKind::NetworkUnreachable] {
        check(
            builder().dns_resolver(Arc::new(FailedResolver(kind))),
            "http://unresolved.invalid/",
            ConnectionFailure::DnsResolutionFailed,
        )
        .await;
    }
}

#[tokio::test]
async fn closed_port_and_unreachable_proxy() {
    let bound = tokio::net::TcpSocket::new_v4().unwrap();
    bound.bind("127.0.0.1:0".parse().unwrap()).unwrap();
    let address = bound.local_addr().unwrap();
    let url = format!("http://{address}");
    check(builder(), &url, ConnectionFailure::ConnectionRefused).await;
    let proxy = reqwest::Proxy::all(&url).unwrap();
    check(
        builder().proxy(proxy),
        "https://origin.invalid/",
        ConnectionFailure::ConnectionRefused,
    )
    .await;
}

struct EmptyResolver;

impl Resolve for EmptyResolver {
    fn resolve(&self, _: Name) -> Resolving {
        Box::pin(async { Ok(Box::new(std::iter::empty()) as reqwest::dns::Addrs) })
    }
}

#[tokio::test]
async fn unclassified_connection_failure_keeps_certainty() {
    check(
        builder().dns_resolver(Arc::new(EmptyResolver)),
        "https://origin.invalid/",
        ConnectionFailure::Unknown,
    )
    .await;
}

#[tokio::test]
async fn proxy_refuses_tunnel() {
    for (response, reason) in [
        (
            &b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\n\r\n"[..],
            ConnectionFailure::ProxyTunnelFailed,
        ),
        (
            &b"HTTP/1.1 407 Proxy Authentication Required\r\nContent-Length: 0\r\n\r\n"[..],
            ConnectionFailure::ProxyAuthenticationRequired,
        ),
        (
            &b"malformed proxy response\r\n\r\n"[..],
            ConnectionFailure::ProxyTunnelFailed,
        ),
    ] {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let proxy =
            reqwest::Proxy::all(format!("http://{}", listener.local_addr().unwrap())).unwrap();
        let server = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut request = Vec::new();
            while !request.ends_with(b"\r\n\r\n") {
                request.push(socket.read_u8().await.unwrap());
            }
            assert!(request.starts_with(b"CONNECT origin.invalid:443 "));
            socket.write_all(response).await.unwrap();
            assert_eq!(socket.read(&mut [0; 1]).await.unwrap(), 0);
        });
        check(builder().proxy(proxy), "https://origin.invalid/", reason).await;
        timeout(TEST_LIMIT, server).await.unwrap().unwrap();
    }
}

#[derive(Debug)]
struct AfterCertificateExpiry;

impl TimeProvider for AfterCertificateExpiry {
    fn current_time(&self) -> Option<UnixTime> {
        // The loopback certificate expires in 2040. This local clock reads 2041-01-01 UTC.
        Some(UnixTime::since_unix_epoch(Duration::from_secs(
            2_240_611_200,
        )))
    }
}

#[tokio::test]
async fn certificate_failures() {
    let certificate = CertificateDer::from_pem_slice(LOOPBACK_PEM).unwrap();
    let key = PrivateKeyDer::from_pem_slice(LOOPBACK_PEM).unwrap();
    let provider = Arc::new(aws_lc_rs::default_provider());
    let tls = TlsAcceptor::from(Arc::new(
        ServerConfig::builder_with_provider(provider.clone())
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(vec![certificate.clone()], key)
            .unwrap(),
    ));
    let root = reqwest::Certificate::from_pem(LOOPBACK_PEM).unwrap();
    let mut roots = RootCertStore::empty();
    roots.add(certificate).unwrap();
    let expired = ClientConfig::builder_with_details(provider, Arc::new(AfterCertificateExpiry))
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_root_certificates(roots)
        .with_no_client_auth();
    for (reason, builder, hostname) in [
        (
            ConnectionFailure::UntrustedCertificate,
            builder().tls_certs_only([]),
            "127.0.0.1",
        ),
        (
            ConnectionFailure::CertificateNameMismatch,
            builder()
                .tls_certs_only([root])
                .resolve("wrong.invalid", "127.0.0.1:0".parse().unwrap()),
            "wrong.invalid",
        ),
        (
            ConnectionFailure::CertificateExpired,
            builder().tls_backend_preconfigured(expired),
            "127.0.0.1",
        ),
    ] {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let tls = tls.clone();
        let server = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            assert!(tls.accept(stream).await.is_err());
        });
        check(builder, &format!("https://{hostname}:{port}"), reason).await;
        timeout(TEST_LIMIT, server).await.unwrap().unwrap();
    }
}

#[tokio::test]
async fn tls_setup_failures() {
    for (reason, reply) in [
        (
            ConnectionFailure::TlsHandshakeFailed,
            &b"HTTP/1.1 400 Bad Request\r\n\r\n"[..],
        ),
        (ConnectionFailure::ConnectionInterrupted, &b""[..]),
    ] {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut header = [0; 5];
            socket.read_exact(&mut header).await.unwrap();
            assert_eq!(header[0], 22);
            let mut record = vec![0; u16::from_be_bytes([header[3], header[4]]) as usize];
            socket.read_exact(&mut record).await.unwrap();
            socket.write_all(reply).await.unwrap();
            socket.shutdown().await.unwrap();
            let mut remaining = Vec::new();
            socket.read_to_end(&mut remaining).await.unwrap();
            assert!(remaining.is_empty() || remaining[0] == 21);
        });
        check(builder(), &format!("https://{address}"), reason).await;
        timeout(TEST_LIMIT, server).await.unwrap().unwrap();
    }
}

#[tokio::test]
async fn connect_timeout() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut handshake = Vec::new();
        socket.read_to_end(&mut handshake).await.unwrap();
        assert_eq!(handshake.first(), Some(&22));
    });
    check(
        builder().connect_timeout(Duration::from_millis(500)),
        &format!("https://{address}"),
        ConnectionFailure::ConnectTimedOut,
    )
    .await;
    timeout(TEST_LIMIT, server).await.unwrap().unwrap();
}

#[tokio::test]
async fn timeout_waiting_for_an_answer_stays_uncertain() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut request = Vec::new();
        socket.read_to_end(&mut request).await.unwrap();
        assert!(request.starts_with(b"POST / HTTP/1.1\r\n"));
        assert!(request.ends_with(b"request payload"));
    });
    assert_eq!(
        send(
            builder().read_timeout(Duration::from_millis(500)),
            &format!("http://{address}/")
        )
        .await,
        SendError::MayHaveBeenReceived(Uncertain::ConnectionLost),
    );
    timeout(TEST_LIMIT, server).await.unwrap().unwrap();
}
