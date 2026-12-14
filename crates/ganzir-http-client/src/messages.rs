//! Define HTTP Messages and their shared metadata projection.

use alloc::{borrow::Cow, string::String, vec::Vec};
use core::fmt;
use ganzir::{Kind, Message};

use crate::redirect::Redirect;

/// Names a login whose credentials are resolved inside an adapter.
///
/// The name must be safe to show in logs. Use an enum or an opaque reference
/// and keep the resolved credentials out of the value.
pub trait Login: Clone + Eq + Send + Sync + 'static {
    /// Returns the display name used in recordings.
    fn name(&self) -> &str;

    /// Hides application-specific text in recordings and diagnostics.
    ///
    /// This rule runs even when the Request has no login. It receives text
    /// from the metadata projection and must be deterministic. Return
    /// borrowed text when no substitution is needed. The rule leaves the
    /// outgoing request and the application's HTTP answer unchanged.
    fn redact(text: &str) -> Cow<'_, str> {
        Cow::Borrowed(text)
    }
}

impl Login for () {
    fn name(&self) -> &str {
        "none"
    }
}

/// Carries one header value and its cross-origin forwarding preference.
///
/// Debug shows the name. A header received in a Response uses the
/// application's hiding rule for that name.
///
/// # Examples
///
/// Debug never shows the value:
///
/// ```
/// use ganzir_http_client::Header;
///
/// let key = Header::new("x-api-key", "not-a-real-key");
/// assert_eq!(format!("{key:?}"), r#"Header { name: "x-api-key", .. }"#);
/// ```
#[derive(Clone)]
pub struct Header {
    name: String,
    value: Vec<u8>,
    sensitive: bool,
    recorded_name: Option<String>,
}

impl Header {
    /// Creates a header. The adapter validates its name and value before sending.
    pub fn new(name: impl Into<String>, value: impl Into<Vec<u8>>) -> Self {
        Self {
            name: name.into(),
            value: value.into(),
            sensitive: false,
            recorded_name: None,
        }
    }

    /// Restricts this header to the original origin.
    #[must_use]
    pub fn sensitive(mut self) -> Self {
        self.sensitive = true;
        self
    }

    /// Borrows the header name.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Borrows the header value. Treat it as untrusted application data.
    pub fn value(&self) -> &[u8] {
        &self.value
    }

    /// Reports whether the value must stay on the original origin.
    pub fn is_sensitive(&self) -> bool {
        self.sensitive
            || ["authorization", "proxy-authorization", "cookie", "cookie2"]
                .iter()
                .any(|name| self.name.eq_ignore_ascii_case(name))
    }

    pub(crate) fn record_response_name<L: Login>(&mut self) {
        let name = L::redact(&self.name);
        self.recorded_name = (name != self.name).then(|| name.into_owned());
    }

    pub(crate) fn recorded_name(&self) -> &str {
        self.recorded_name.as_deref().unwrap_or(&self.name)
    }
}

impl PartialEq for Header {
    fn eq(&self, other: &Self) -> bool {
        self.name == other.name && self.value == other.value && self.sensitive == other.sensitive
    }
}

impl Eq for Header {}

impl fmt::Debug for Header {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Header")
            .field("name", &self.recorded_name())
            .finish_non_exhaustive()
    }
}

/// Holds the default for each limit that a Request leaves unset.
///
/// Defaults to 24 seconds and 1 MiB. A Request's own limit wins over the one
/// here, whether it is higher or lower, and each limit is settled on its own.
///
/// # Examples
///
/// ```
/// use ganzir_http_client::{Exchange, Request, Settings};
///
/// let settings = Settings { timeout_ms: 1_000, max_body_bytes: 100 };
/// let request = Request::<()>::get("https://example.com");
///
/// let default = Exchange::new(request.clone(), settings);
/// assert_eq!((default.timeout_ms(), default.max_body_bytes()), (1_000, 100));
///
/// let less = request.clone().with_timeout_ms(500).with_max_body_bytes(50);
/// let less = Exchange::new(less, settings);
/// assert_eq!((less.timeout_ms(), less.max_body_bytes()), (500, 50));
///
/// let more = request.clone().with_timeout_ms(9_000).with_max_body_bytes(900);
/// let more = Exchange::new(more, settings);
/// assert_eq!((more.timeout_ms(), more.max_body_bytes()), (9_000, 900));
///
/// // A Request that sets only its time limit keeps the default body limit.
/// let slow = Exchange::new(request.with_timeout_ms(9_000), settings);
/// assert_eq!((slow.timeout_ms(), slow.max_body_bytes()), (9_000, 100));
/// ```
// design-basis:ganzir-http-client/every-request-has-limits
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Settings {
    /// Limits elapsed milliseconds for login completion, dispatch and body
    /// reading, for a Request that sets no time limit of its own.
    pub timeout_ms: u64,
    /// Limits response body bytes retained in memory, for a Request that sets
    /// no body limit of its own.
    pub max_body_bytes: usize,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            timeout_ms: 24_000,
            max_body_bytes: 1024 * 1024,
        }
    }
}

/// Describes an HTTP Request and holds only the name of its optional login.
///
/// Supply credential-free URLs, purposes, headers and bodies. The adapter
/// completes logins before dispatch. Valid methods are case-sensitive HTTP
/// tokens. The default treats GET, HEAD, OPTIONS and TRACE as read-only.
///
/// # Examples
///
/// Debug shows names and sizes. Requests that differ only in a header's
/// value, a query's value and the body's bytes print alike:
///
/// ```
/// use ganzir_http_client::{Header, Request};
///
/// let request = |value: &str| -> Request {
///     Request::new("POST", format!("https://example.com/orders?page={value}"))
///         .with_header(Header::new("x-batch", value))
///         .with_body(value)
/// };
/// assert_ne!(request("17"), request("42"));
/// assert_eq!(format!("{:?}", request("17")), format!("{:?}", request("42")));
/// ```
#[derive(Clone, PartialEq, Eq)]
pub struct Request<L: Login = ()> {
    pub(crate) method: String,
    pub(crate) url: String,
    pub(crate) headers: Vec<Header>,
    pub(crate) body: Vec<u8>,
    pub(crate) login: Option<L>,
    pub(crate) purpose: Option<String>,
    pub(crate) mutation: Option<bool>,
    pub(crate) timeout_ms: Option<u64>,
    pub(crate) login_changed_address: bool,
    pub(crate) max_body_bytes: Option<usize>,
}

impl<L: Login> Request<L> {
    /// Builds a Request with an empty body and no login.
    pub fn new(method: impl Into<String>, url: impl Into<String>) -> Self {
        Self {
            method: method.into(),
            url: url.into(),
            headers: Vec::new(),
            body: Vec::new(),
            login: None,
            purpose: None,
            mutation: None,
            timeout_ms: None,
            login_changed_address: false,
            max_body_bytes: None,
        }
    }

    /// Builds a GET Request with an empty body and no login.
    pub fn get(url: impl Into<String>) -> Self {
        Self::new("GET", url)
    }

    /// Adds a header without removing any existing values of the same name.
    #[must_use]
    pub fn with_header(mut self, header: Header) -> Self {
        self.headers.push(header);
        self
    }

    /// Sets the bytes to send in the Request body.
    #[must_use]
    pub fn with_body(mut self, body: impl Into<Vec<u8>>) -> Self {
        self.body = body.into();
        self
    }

    /// Selects the login the adapter completes before dispatch.
    #[must_use]
    pub fn with_login(mut self, login: L) -> Self {
        self.login = Some(login);
        self
    }

    /// Describes the Request with short, credential-free text.
    #[must_use]
    pub fn for_purpose(mut self, purpose: impl Into<String>) -> Self {
        self.purpose = Some(purpose.into());
        self
    }

    /// Overrides whether the operation may change server state.
    #[must_use]
    pub fn with_mutation(mut self, may_change: bool) -> Self {
        self.mutation = Some(may_change);
        self
    }

    /// Sets this Request's time limit, in place of the one in [Settings].
    ///
    /// It can be higher or lower. The limit covers login completion,
    /// dispatch and reading the body.
    ///
    /// # Examples
    ///
    /// One slow export gets five minutes, and every other Request keeps the
    /// plugin's default:
    ///
    /// ```
    /// use ganzir_http_client::Request;
    ///
    /// let export = Request::<()>::get("https://example.com/export").with_timeout_ms(300_000);
    /// # let _ = export;
    /// ```
    #[must_use]
    pub fn with_timeout_ms(mut self, milliseconds: u64) -> Self {
        self.timeout_ms = Some(milliseconds);
        self
    }

    /// Sets the largest answer body this Request keeps, in place of the one in
    /// [Settings].
    ///
    /// It can be higher or lower. The whole body is held in memory.
    #[must_use]
    pub fn with_max_body_bytes(mut self, bytes: usize) -> Self {
        self.max_body_bytes = Some(bytes);
        self
    }

    /// Returns the verb exactly as supplied.
    pub fn method(&self) -> &str {
        &self.method
    }

    /// Borrows the Request's URL before login completion.
    ///
    /// A Request built by [Response::redirect_request] carries the resolved
    /// Location. Debug and serde omit query values and fragments and show
    /// only the origin after a login changes an address in that redirect chain.
    pub fn url(&self) -> &str {
        &self.url
    }

    /// Reports whether a successful dispatch may change the server.
    pub fn may_change(&self) -> bool {
        self.mutation.unwrap_or(!matches!(
            self.method(),
            "GET" | "HEAD" | "OPTIONS" | "TRACE"
        ))
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[allow(dead_code)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
struct Metadata {
    purpose: Option<String>,
    method: String,
    url: String,
    login: Option<String>,
    header_names: Vec<String>,
    body_bytes: usize,
}

impl<L: Login> Request<L> {
    // design-basis:ganzir-http-client/shows-only-what-is-safe
    fn metadata(&self) -> Metadata {
        let redact = |text: &str| L::redact(text).into_owned();
        let url = crate::exchange::parse_url(&self.url).map_or_else(
            || "<invalid URL>".into(),
            |url| {
                let mut shown = url.origin().ascii_serialization();
                if !self.login_changed_address {
                    shown.push_str(url.path());
                    if url.query().is_some() {
                        shown.push('?');
                        for (index, (name, _)) in url.query_pairs().enumerate() {
                            if index != 0 {
                                shown.push('&');
                            }
                            shown.extend(url::form_urlencoded::byte_serialize(name.as_bytes()));
                        }
                    }
                }
                shown
            },
        );
        Metadata {
            purpose: self.purpose.as_deref().map(redact),
            method: redact(&self.method),
            url: redact(&url),
            login: self.login.as_ref().map(|login| redact(login.name())),
            header_names: self.headers.iter().map(|h| redact(h.name())).collect(),
            body_bytes: self.body.len(),
        }
    }
}

impl<L: Login> fmt::Debug for Request<L> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.metadata().fmt(f)
    }
}

#[cfg(feature = "serde")]
impl<L: Login> serde::Serialize for Request<L> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.metadata().serialize(serializer)
    }
}

/// Explains why the adapter could not complete a login.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[non_exhaustive]
pub enum LoginError {
    /// The login is unrecognized or its credentials were refused.
    Refused,
    /// The login could not obtain or apply credentials now.
    Unavailable,
}

impl fmt::Display for LoginError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Refused => "login refused",
            Self::Unavailable => "login unavailable",
        })
    }
}

impl core::error::Error for LoginError {}

/// Describes what the client learned while trying to establish a connection.
///
/// The reason describes the transport failure. With a proxy configured it may
/// concern the proxy or the origin. Reasons carry no transport error text,
/// addresses, or certificate data. A new reason is added whenever the client
/// can distinguish a cause with certainty. Match the reasons your application
/// handles explicitly and use `_` for the rest.
///
/// # Examples
///
/// ```
/// use ganzir_http_client::{ConnectionFailure, NeverSent};
///
/// let failure = NeverSent::NoConnection(ConnectionFailure::CertificateExpired);
/// assert!(matches!(
///     failure,
///     NeverSent::NoConnection(ConnectionFailure::CertificateExpired)
/// ));
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[non_exhaustive]
pub enum ConnectionFailure {
    /// The client could not resolve a name through DNS.
    DnsResolutionFailed,
    /// The transport reported that the host or network could not be reached.
    NetworkUnreachable,
    /// The transport reported that the connection attempt was refused.
    ConnectionRefused,
    /// The connection ended or was reset during setup.
    ConnectionInterrupted,
    /// Connection setup timed out before any bytes of the application's request were sent.
    ///
    /// This covers only setup, including TCP connection and the TLS handshake.
    /// A transport timeout after setup while waiting for response headers gives
    /// [`Answer::MayHaveBeenReceived`]. If the Request's own limit elapsed, the
    /// reason is `Deadline` for that phase of the exchange.
    ConnectTimedOut,
    /// The certificate's issuer could not be verified against the trust store.
    UntrustedCertificate,
    /// The certificate did not identify the name or IP address being verified.
    CertificateNameMismatch,
    /// The certificate was past its validity period according to the client.
    CertificateExpired,
    /// The client rejected the certificate for another validation failure.
    InvalidCertificate,
    /// TLS setup failed with a protocol or handshake error.
    TlsHandshakeFailed,
    /// The HTTP proxy requires authentication before it will open a tunnel.
    ProxyAuthenticationRequired,
    /// The client could not set up an HTTP proxy tunnel.
    ProxyTunnelFailed,
    /// The client did not provide a reason that could be reported.
    Unknown,
}

/// Explains why no bytes of the application's request were sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[non_exhaustive]
pub enum NeverSent {
    /// The method, URL or headers were invalid.
    InvalidRequest,
    /// The adapter could not complete the login.
    LoginFailed(LoginError),
    /// The client could not establish a connection and sent no bytes of the application's request.
    NoConnection(ConnectionFailure),
    /// The deadline elapsed before dispatch.
    Deadline,
    /// The adapter could not complete the Request before dispatch.
    AdapterFailed,
}

/// Explains why the caller needs to account for possible receipt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[non_exhaustive]
pub enum Uncertain {
    /// The client lost the connection without confirming an answer.
    ConnectionLost,
    /// The deadline elapsed after dispatch began.
    Deadline,
    /// The adapter failed after dispatch may have begun.
    AdapterFailed,
}

/// Explains why a known HTTP status has no complete body.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[non_exhaustive]
pub enum BodyError {
    /// The body exceeded its configured byte limit.
    TooLarge,
    /// The stream failed before the body was complete.
    CutOff,
    /// The deadline elapsed while reading the body.
    Deadline,
}

/// Carries the HTTP data or delivery certainty available after a Request.
///
/// Debug and optional `serde` serialization show only the variant and any
/// failure reason. The headers, Location, final URL and body are application
/// data. They can contain credentials supplied by the server, including echoes.
// design-basis:ganzir-http-client/the-answer-says-what-is-known
#[derive(Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Answer {
    /// The server supplied a complete answer, regardless of its status.
    Answered {
        /// The HTTP status supplied by the server.
        status: u16,
        /// The response headers as received.
        headers: Vec<Header>,
        /// The application's original URL, before login completion.
        final_url: String,
        /// The complete body as received.
        body: Vec<u8>,
    },
    /// No bytes of the application's request were sent.
    NeverSent(NeverSent),
    /// The server may have received a request.
    MayHaveBeenReceived(Uncertain),
    /// The server supplied an HTTP status and headers before the body failed.
    BodyUnreadable {
        /// The HTTP status supplied by the server.
        status: u16,
        /// The response headers as received.
        headers: Vec<Header>,
        /// The application's original URL, before login completion.
        final_url: String,
        /// The reason a complete body is unavailable.
        reason: BodyError,
    },
    /// The server supplied a redirect status.
    Redirect {
        /// The HTTP redirect status supplied by the server.
        status: u16,
        /// The response headers as received.
        headers: Vec<Header>,
        /// The application's original URL, before login completion.
        final_url: String,
        /// The first Location value as received, if present.
        location: Option<Vec<u8>>,
        /// Whether login completion changed the outgoing address.
        address_changed: bool,
        /// The complete body or the reason it could not be read.
        body: Result<Vec<u8>, BodyError>,
    },
}

#[derive(Debug)]
#[allow(dead_code)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[cfg_attr(feature = "serde", serde(rename = "Answer"))]
enum RecordedAnswer {
    Answered,
    NeverSent(NeverSent),
    MayHaveBeenReceived(Uncertain),
    BodyUnreadable(BodyError),
    Redirect,
}

impl Answer {
    fn recorded(&self) -> RecordedAnswer {
        match self {
            Self::Answered { .. } => RecordedAnswer::Answered,
            Self::NeverSent(reason) => RecordedAnswer::NeverSent(*reason),
            Self::MayHaveBeenReceived(reason) => RecordedAnswer::MayHaveBeenReceived(*reason),
            Self::BodyUnreadable { reason, .. } => RecordedAnswer::BodyUnreadable(*reason),
            Self::Redirect { .. } => RecordedAnswer::Redirect,
        }
    }
}

impl fmt::Debug for Answer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.recorded().fmt(f)
    }
}

#[cfg(feature = "serde")]
impl serde::Serialize for Answer {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.recorded().serialize(serializer)
    }
}

/// Returns an HTTP answer with metadata-only Debug and recording.
///
/// # Examples
///
/// Header values and the body never change what is shown. These two answers
/// differ in both, and print alike:
///
/// ```
/// use ganzir_http_client::{Exchange, Header, Request, Response, Settings, WireResponse};
///
/// let answer = |secret: &str| -> Option<Response> {
///     let exchange = Exchange::new(Request::get("https://example.com"), Settings::default());
///     let headers = vec![Header::new("x-echo", secret)];
///     let body = Ok(secret.as_bytes().to_vec());
///     let sent = exchange.wire()?;
///     Some(exchange.receive(&sent, WireResponse::new(403, headers, body)))
/// };
/// assert_ne!(answer("first-key"), answer("other-key"));
/// assert_eq!(format!("{:?}", answer("first-key")), format!("{:?}", answer("other-key")));
/// ```
#[derive(Clone, PartialEq, Eq)]
pub struct Response<L: Login = ()> {
    answer: Answer,
    request: Metadata,
    pub(crate) redirect: Option<Redirect<L>>,
}

impl<L: Login> Response<L> {
    pub(crate) fn new(request: &Request<L>, answer: Answer, redirect: Option<Redirect<L>>) -> Self {
        Self {
            answer,
            request: request.metadata(),
            redirect,
        }
    }

    /// Builds a terminal answer when an adapter cannot complete the exchange.
    ///
    /// Pass whether the exchange crossed the client's dispatch boundary.
    pub fn adapter_failed(may_have_sent: bool) -> Self {
        let answer = if may_have_sent {
            Answer::MayHaveBeenReceived(Uncertain::AdapterFailed)
        } else {
            Answer::NeverSent(NeverSent::AdapterFailed)
        };
        Self {
            answer,
            request: Metadata::default(),
            redirect: None,
        }
    }

    /// Borrows the HTTP answer for this Request.
    pub fn answer(&self) -> &Answer {
        &self.answer
    }
}

#[derive(Debug)]
#[allow(dead_code)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
struct ResponseMetadata<'a> {
    request: &'a Metadata,
    answer: &'a Answer,
    status: Option<u16>,
    header_names: Vec<&'a str>,
    location: Option<&'a str>,
    address_changed: Option<bool>,
    body_bytes: Option<usize>,
    body_error: Option<BodyError>,
}

impl<L: Login> Response<L> {
    // design-basis:ganzir-http-client/shows-only-what-is-safe
    fn metadata(&self) -> ResponseMetadata<'_> {
        let mut metadata = ResponseMetadata {
            request: &self.request,
            answer: &self.answer,
            status: None,
            header_names: Vec::new(),
            location: None,
            address_changed: None,
            body_bytes: None,
            body_error: None,
        };
        let (status, headers) = match &self.answer {
            Answer::Answered {
                status,
                headers,
                body,
                ..
            } => {
                metadata.body_bytes = Some(body.len());
                (status, headers)
            }
            Answer::BodyUnreadable {
                status,
                headers,
                reason,
                ..
            } => {
                metadata.body_error = Some(*reason);
                (status, headers)
            }
            Answer::Redirect {
                status,
                headers,
                body,
                address_changed,
                ..
            } => {
                metadata.address_changed = Some(*address_changed);
                metadata.location = self
                    .redirect
                    .as_ref()
                    .and_then(|redirect| redirect.recorded_location.as_deref());
                match body {
                    Ok(body) => metadata.body_bytes = Some(body.len()),
                    Err(reason) => metadata.body_error = Some(*reason),
                }
                (status, headers)
            }
            Answer::NeverSent(_) | Answer::MayHaveBeenReceived(_) => return metadata,
        };
        metadata.status = Some(*status);
        metadata.header_names = headers.iter().map(Header::recorded_name).collect();
        metadata
    }
}

impl<L: Login> fmt::Debug for Response<L> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.metadata().fmt(f)
    }
}

#[cfg(feature = "serde")]
impl<L: Login> serde::Serialize for Response<L> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.metadata().serialize(serializer)
    }
}

impl<L: Login> Message for Request<L> {
    const NAME: &'static str = "HttpRequest";
    const KIND: Kind = Kind::Request;
    type Paired = Response<L>;
}

impl<L: Login> ganzir::Request for Request<L> {
    type Response = Response<L>;
}

impl<L: Login> Message for Response<L> {
    const NAME: &'static str = "HttpResponse";
    const KIND: Kind = Kind::Response;
    type Paired = Request<L>;
}

impl<L: Login> ganzir::Response for Response<L> {
    type Request = Request<L>;
}
