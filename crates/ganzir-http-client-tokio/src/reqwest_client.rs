//! Run single-attempt Reqwest exchanges on the application's Tokio runtime.

use std::{error::Error, io};

use ganzir_http_client::{
    BodyError, ConnectionFailure, Header, Login, NeverSent, Settings, Uncertain, WireRequest,
};
use hyper_util::client::legacy::connect::{HttpConnector, proxy::Tunnel};
use rustls::CertificateError;
use tower_service::Service;

use crate::{Body, Client, Dispatch, Incoming, Logins, Plugin, SendError, Task, plugin};

/// Indicates that the Reqwest client could not be configured.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BuildError;

impl std::fmt::Display for BuildError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("could not build the HTTP client")
    }
}

impl std::error::Error for BuildError {}

/// Sends one attempt with Reqwest and reuses connections on the application's runtime.
///
/// Configure trust, proxies and transport through the builder. Keep
/// authentication and HTTP defaults on Requests and in the login source.
/// Reqwest's builder-level default headers and proxy or TLS credentials apply
/// to every origin the builder selects, outside the login rules. A CONNECT
/// request uses the URL authority as its target, omitting the path and query.
pub struct Reqwest {
    client: reqwest::Client,
}

/// Builds an HTTP plugin from a Reqwest builder and login source.
///
/// Use the builder for transport settings, including connection pooling. The
/// adapter disables Reqwest redirects, request retries and wire logging. HTTP
/// default credentials must be supplied through the login source to scope them
/// to the original origin.
///
/// # Examples
///
/// ```
/// use ganzir_http_client::Settings;
/// use ganzir_http_client_tokio::{NoLogins, reqwest, reqwest_plugin};
///
/// let plugin = reqwest_plugin(
///     reqwest::Client::builder().no_proxy(),
///     NoLogins,
///     Settings::default(),
/// )?;
/// # let _ = plugin;
/// # Ok::<(), ganzir_http_client_tokio::BuildError>(())
/// ```
///
/// # Errors
///
/// Returns [BuildError] if Reqwest cannot use the transport configuration.
pub fn reqwest_plugin<L: Login, A: Logins<L>>(
    builder: reqwest::ClientBuilder,
    logins: A,
    settings: Settings,
) -> Result<Plugin<L, Reqwest, A>, BuildError> {
    Ok(plugin(Reqwest::new(builder)?, logins, settings))
}

impl Reqwest {
    /// Builds the single-attempt client without starting any HTTP exchanges.
    ///
    /// # Errors
    ///
    /// Returns [BuildError] if Reqwest cannot use the transport configuration.
    pub fn new(builder: reqwest::ClientBuilder) -> Result<Self, BuildError> {
        let client = builder
            // design-basis:ganzir-http-client/one-request-is-one-exchange, design-basis:ganzir-http-client/the-client-is-the-applications
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never())
            .referer(false)
            .connection_verbose(false)
            .no_gzip()
            .no_brotli()
            .no_zstd()
            .no_deflate()
            .build()
            .map_err(|_| BuildError)?;
        Ok(Self { client })
    }
}

impl Client for Reqwest {
    fn send(&self, wire: WireRequest, dispatch: Dispatch) -> Task<'_, Result<Incoming, SendError>> {
        Box::pin(async move {
            let invalid = |_| SendError::NeverSent(NeverSent::InvalidRequest);
            let method = reqwest::Method::from_bytes(wire.method().as_bytes()).map_err(invalid)?;
            let mut request = self
                .client
                .request(method, wire.url())
                .body(wire.body().to_vec());
            for header in wire.headers() {
                let mut value = reqwest::header::HeaderValue::from_bytes(header.value())
                    .map_err(|_| SendError::NeverSent(NeverSent::InvalidRequest))?;
                value.set_sensitive(header.is_sensitive());
                request = request.header(header.name(), value);
            }
            let mut request = request
                .build()
                .map_err(|_| SendError::NeverSent(NeverSent::InvalidRequest))?;
            // CONNECT uses authority-form. Remove the unused path and query
            // before Hyper can log what it strips from an HTTP/1.1 CONNECT.
            if request.method() == reqwest::Method::CONNECT {
                request.url_mut().set_path("/");
                request.url_mut().set_query(None);
            }
            if !dispatch.begin() {
                return Err(SendError::NeverSent(NeverSent::Deadline));
            }
            // Hyper can recover an unsent request from a stale pooled connection.
            // Once writing starts, it no longer returns the request for dispatch.
            let response = self.client.execute(request).await.map_err(|error| {
                if error.is_connect() {
                    SendError::NeverSent(NeverSent::NoConnection(connection_failure(&error)))
                } else {
                    SendError::MayHaveBeenReceived(Uncertain::ConnectionLost)
                }
            })?;
            let status = response.status().as_u16();
            let headers = response
                .headers()
                .iter()
                .map(|(name, value)| Header::new(name.as_str(), value.as_bytes()))
                .collect();
            Ok(Incoming::new(status, headers, ReqwestBody(response)))
        })
    }
}

// Hyper-util exposes the tunnel error through its Service implementation.
type TunnelError = <Tunnel<HttpConnector> as Service<http::Uri>>::Error;

// design-basis:ganzir-http-client/the-answer-says-what-is-known
fn connection_failure(error: &reqwest::Error) -> ConnectionFailure {
    if error.is_dns() {
        return ConnectionFailure::DnsResolutionFailed;
    }
    if error.is_timeout() {
        return ConnectionFailure::ConnectTimedOut;
    }

    let mut fallback = ConnectionFailure::Unknown;
    let mut next = error.source();
    while let Some(cause) = next {
        if let Some(error) = cause.downcast_ref::<TunnelError>() {
            if matches!(error, TunnelError::ProxyAuthRequired) {
                return ConnectionFailure::ProxyAuthenticationRequired;
            }
            fallback = ConnectionFailure::ProxyTunnelFailed;
        }
        if let Some(error) = cause.downcast_ref::<rustls::Error>() {
            return match error {
                rustls::Error::InvalidCertificate(CertificateError::UnknownIssuer) => {
                    ConnectionFailure::UntrustedCertificate
                }
                rustls::Error::InvalidCertificate(
                    CertificateError::NotValidForName
                    | CertificateError::NotValidForNameContext { .. },
                ) => ConnectionFailure::CertificateNameMismatch,
                rustls::Error::InvalidCertificate(
                    CertificateError::Expired | CertificateError::ExpiredContext { .. },
                ) => ConnectionFailure::CertificateExpired,
                rustls::Error::InvalidCertificate(_) => ConnectionFailure::InvalidCertificate,
                _ => ConnectionFailure::TlsHandshakeFailed,
            };
        }
        if let Some(error) = cause.downcast_ref::<io::Error>() {
            match error.kind() {
                io::ErrorKind::TimedOut => return ConnectionFailure::ConnectTimedOut,
                io::ErrorKind::ConnectionRefused => return ConnectionFailure::ConnectionRefused,
                io::ErrorKind::NetworkUnreachable | io::ErrorKind::HostUnreachable => {
                    return ConnectionFailure::NetworkUnreachable;
                }
                io::ErrorKind::UnexpectedEof
                | io::ErrorKind::ConnectionReset
                | io::ErrorKind::ConnectionAborted => {
                    return ConnectionFailure::ConnectionInterrupted;
                }
                _ => {}
            }
            // io::Error::source skips the wrapped custom error itself.
            if let Some(inner) = error.get_ref() {
                next = Some(inner);
                continue;
            }
        }
        next = cause.source();
    }
    fallback
}

struct ReqwestBody(reqwest::Response);

impl Body for ReqwestBody {
    fn next(&mut self) -> Task<'_, Result<Option<Vec<u8>>, BodyError>> {
        Box::pin(async {
            self.0
                .chunk()
                .await
                .map(|chunk| chunk.map(|bytes| bytes.to_vec()))
                .map_err(|_| BodyError::CutOff)
        })
    }
}
