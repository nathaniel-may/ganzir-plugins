//! Prepare single HTTP exchanges and project their answers for recording.

use alloc::{string::String, vec::Vec};
use core::fmt;
use url::Url;

use crate::redirect::{Redirect, redirect_status};
use crate::{Answer, BodyError, Header, Login, NeverSent, Request, Response, Settings, Uncertain};

/// Carries one prepared HTTP request from the adapter to a single-attempt client.
///
/// The accessors expose wire data, including credentials. Debug omits all
/// fields because method, URL, headers and body can contain login input.
///
/// # Examples
///
/// ```
/// use ganzir_http_client::{Header, WireRequest};
///
/// let key = Header::new("x-api-key", "example-key").sensitive();
/// let wire = WireRequest::new("GET", "https://example.com/?key=example-key", vec![key], vec![])?;
/// assert_eq!(wire.headers()[0].value(), b"example-key");
/// assert_eq!(format!("{wire:?}"), "WireRequest { .. }");
/// # Ok::<(), ganzir_http_client::NeverSent>(())
/// ```
// design-basis:ganzir-http-client/shows-only-what-is-safe
#[derive(Clone, PartialEq, Eq)]
pub struct WireRequest {
    method: String,
    url: Url,
    headers: Vec<Header>,
    body: Vec<u8>,
}

impl WireRequest {
    /// Creates a single unauthenticated wire request for direct client use.
    ///
    /// Empty POST, PUT and PATCH requests get `Content-Length: 0` when
    /// neither Content-Length nor Transfer-Encoding was supplied.
    ///
    /// # Errors
    ///
    /// Returns [NeverSent::InvalidRequest] for a malformed method, URL or header.
    pub fn new(
        method: impl Into<String>,
        url: &str,
        headers: Vec<Header>,
        body: Vec<u8>,
    ) -> Result<Self, NeverSent> {
        let mut wire = Self::validated(method.into(), url, headers, body)?;
        wire.frame_empty_body();
        Ok(wire)
    }

    fn validated(
        method: String,
        url: &str,
        headers: Vec<Header>,
        body: Vec<u8>,
    ) -> Result<Self, NeverSent> {
        let wire = Self {
            method,
            url: parse_url(url).ok_or(NeverSent::InvalidRequest)?,
            headers,
            body,
        };
        if !wire.valid_headers_and_method() {
            return Err(NeverSent::InvalidRequest);
        }
        Ok(wire)
    }

    fn valid_headers_and_method(&self) -> bool {
        token(&self.method)
            && self.headers.iter().all(|header| {
                token(header.name())
                    && header
                        .value()
                        .iter()
                        .all(|byte| *byte == b'\t' || *byte >= 32 && *byte != 127)
            })
    }

    fn frame_empty_body(&mut self) {
        if self.body.is_empty()
            && matches!(self.method.as_str(), "POST" | "PUT" | "PATCH")
            && !self.headers.iter().any(|header| {
                header.name().eq_ignore_ascii_case("content-length")
                    || header.name().eq_ignore_ascii_case("transfer-encoding")
            })
        {
            self.headers.push(Header::new("content-length", "0"));
        }
    }

    /// Returns the method token.
    pub fn method(&self) -> &str {
        &self.method
    }

    /// Returns the absolute wire URL, which may contain a login query or path.
    pub fn url(&self) -> &str {
        self.url.as_str()
    }

    /// Returns the normalized scheme, host and effective port.
    pub fn origin(&self) -> String {
        self.url.origin().ascii_serialization()
    }

    /// Returns headers in supplied order, including repeated names.
    pub fn headers(&self) -> &[Header] {
        &self.headers
    }

    /// Returns the exact bytes to send.
    pub fn body(&self) -> &[u8] {
        &self.body
    }
}

impl fmt::Debug for WireRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WireRequest").finish_non_exhaustive()
    }
}

/// Carries response headers and an optional body from one HTTP exchange.
///
/// The client reports the status even when body reading fails. The exchange
/// passes the received headers to the application, plus the complete body
/// when it produces [Answer::Answered] or [Answer::Redirect]. Debug shows
/// the status alone.
///
/// # Examples
///
/// ```
/// use ganzir_http_client::WireResponse;
///
/// let response = WireResponse::new(403, vec![], Ok(b"example-key is not valid".to_vec()));
/// assert_eq!(format!("{response:?}"), "WireResponse { status: 403, .. }");
/// ```
// design-basis:ganzir-http-client/shows-only-what-is-safe
#[derive(Clone, PartialEq, Eq)]
pub struct WireResponse {
    status: u16,
    headers: Vec<Header>,
    body: Result<Vec<u8>, BodyError>,
}

impl WireResponse {
    /// Creates a complete or partial response for an observed HTTP status.
    pub fn new(status: u16, headers: Vec<Header>, body: Result<Vec<u8>, BodyError>) -> Self {
        Self {
            status,
            headers,
            body,
        }
    }

    /// Returns the status supplied by the server.
    pub fn status(&self) -> u16 {
        self.status
    }

    /// Replaces the body with a read failure while retaining its status and headers.
    #[must_use]
    pub fn with_body_error(mut self, error: BodyError) -> Self {
        self.body = Err(error);
        self
    }
}

impl fmt::Debug for WireResponse {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WireResponse")
            .field("status", &self.status)
            .finish_non_exhaustive()
    }
}

/// Lets a login complete a wire request at the application's original origin.
///
/// The login can change the path, query, headers and body.
// design-basis:ganzir-http-client/logins-are-named-in-messages
pub struct LoginRequest<'a> {
    wire: &'a mut WireRequest,
}

impl LoginRequest<'_> {
    /// Borrows the current method, URL, headers and body for signing.
    pub fn request(&self) -> &WireRequest {
        self.wire
    }

    /// Replaces all values for a header and marks the new value sensitive.
    pub fn set_header(&mut self, header: Header) {
        self.replace_header(header.sensitive());
    }

    /// Replaces a header such as the public date used when signing.
    ///
    /// Any sensitivity set on the header still applies.
    pub fn set_public_header(&mut self, header: Header) {
        self.replace_header(header);
    }

    fn replace_header(&mut self, header: Header) {
        self.wire
            .headers
            .retain(|h| !h.name().eq_ignore_ascii_case(header.name()));
        self.wire.headers.push(header);
    }

    /// Appends an encoded query parameter.
    pub fn append_query(&mut self, name: &str, value: &str) {
        self.wire.url.query_pairs_mut().append_pair(name, value);
    }

    /// Replaces the path at the original origin.
    pub fn set_path(&mut self, path: &str) {
        self.wire.url.set_path(path);
    }

    /// Replaces the bytes to send in the body.
    pub fn set_body(&mut self, body: Vec<u8>) {
        self.wire.body = body;
    }
}

/// Holds the application's Request and effective limits for one HTTP exchange.
///
/// Obtain the prepared request with [Self::wire], complete its login with
/// [Self::login_request], then call [Self::prepare] before dispatch.
// design-basis:ganzir-http-client/adapters-share-the-exchange-rules
pub struct Exchange<L: Login> {
    request: Request<L>,
    wire: Option<WireRequest>,
    settings: Settings,
}

impl<L: Login> Exchange<L> {
    /// Sets up one exchange with the Request's limits, or the defaults in
    /// `settings` for a limit the Request leaves unset.
    // design-basis:ganzir-http-client/every-request-has-limits
    pub fn new(request: Request<L>, mut settings: Settings) -> Self {
        settings.timeout_ms = request.timeout_ms.unwrap_or(settings.timeout_ms);
        settings.max_body_bytes = request.max_body_bytes.unwrap_or(settings.max_body_bytes);
        let wire = WireRequest::validated(
            request.method.clone(),
            &request.url,
            request.headers.clone(),
            request.body.clone(),
        )
        .ok();
        Self {
            request,
            wire,
            settings,
        }
    }

    /// Returns the effective deadline in milliseconds.
    pub fn timeout_ms(&self) -> u64 {
        self.settings.timeout_ms
    }

    /// Returns the effective response body limit in bytes.
    pub fn max_body_bytes(&self) -> usize {
        self.settings.max_body_bytes
    }

    /// Returns the prepared wire request, or none if the original was invalid.
    pub fn wire(&self) -> Option<WireRequest> {
        self.wire.clone()
    }

    /// Borrows the login selected by the application.
    pub fn login(&self) -> Option<&L> {
        self.request.login.as_ref()
    }

    /// Gives the login access to the wire request.
    pub fn login_request<'a>(&self, wire: &'a mut WireRequest) -> LoginRequest<'a> {
        LoginRequest { wire }
    }

    /// Validates a login-completed request and supplies empty-body framing.
    ///
    /// Adds `Content-Length: 0` to empty POST, PUT and PATCH requests
    /// unless the application or login supplied framing.
    ///
    /// # Errors
    ///
    /// Returns [NeverSent::InvalidRequest] if the method or headers are malformed.
    pub fn prepare(wire: &mut WireRequest) -> Result<(), NeverSent> {
        if !wire.valid_headers_and_method() {
            return Err(NeverSent::InvalidRequest);
        }
        wire.frame_empty_body();
        Ok(())
    }

    /// Builds an answer when the adapter can establish that nothing was sent.
    pub fn never_sent(&self, reason: NeverSent) -> Response<L> {
        Response::new(&self.request, Answer::NeverSent(reason), None)
    }

    /// Builds an uncertain answer when the client cannot establish non-delivery.
    pub fn uncertain(&self, reason: Uncertain) -> Response<L> {
        Response::new(&self.request, Answer::MayHaveBeenReceived(reason), None)
    }

    /// Returns the HTTP answer for the single exchange.
    ///
    /// Pass the wire request that actually went to the client so a relative
    /// Location can be resolved against the address completed by the login.
    pub fn receive(&self, sent: &WireRequest, response: WireResponse) -> Response<L> {
        let WireResponse {
            status,
            mut headers,
            body,
        } = response;
        let body = body.and_then(|body| {
            if body.len() > self.max_body_bytes() {
                Err(BodyError::TooLarge)
            } else {
                Ok(body)
            }
        });
        for header in &mut headers {
            header.record_response_name::<L>();
        }
        let final_url = self.request.url.clone();
        let (answer, redirect) = if redirect_status(status) {
            let location = headers
                .iter()
                .find(|h| h.name().eq_ignore_ascii_case("location"))
                .map(|h| h.value().to_vec());
            let address_changed = self.wire.as_ref().is_some_and(|wire| wire.url != sent.url);
            let redirect = Redirect::new(
                &self.request,
                &sent.url,
                status,
                location.as_deref(),
                address_changed,
            );
            (
                Answer::Redirect {
                    status,
                    headers,
                    final_url,
                    location,
                    address_changed,
                    body,
                },
                Some(redirect),
            )
        } else {
            let answer = match body {
                Ok(body) => Answer::Answered {
                    status,
                    headers,
                    final_url,
                    body,
                },
                Err(reason) => Answer::BodyUnreadable {
                    status,
                    headers,
                    final_url,
                    reason,
                },
            };
            (answer, None)
        };
        Response::new(&self.request, answer, redirect)
    }
}

pub(crate) fn valid_url(mut url: Url) -> Option<Url> {
    if !matches!(url.scheme(), "http" | "https")
        || !url.has_host()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return None;
    }
    url.set_fragment(None);
    Some(url)
}

pub(crate) fn parse_url(value: &str) -> Option<Url> {
    let (_, authority) = value.split_once("://")?;
    let authority = authority.split(['/', '?', '#']).next()?;
    if authority.is_empty() || authority.contains('@') {
        return None;
    }
    Url::parse(value).ok().and_then(valid_url)
}

fn token(value: &str) -> bool {
    !value.is_empty()
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"!#$%&'*+-.^`_|~".contains(&byte))
}
