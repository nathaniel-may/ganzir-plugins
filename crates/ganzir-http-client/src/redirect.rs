//! Construct the next Request from one observed redirect.

use alloc::{string::String, vec::Vec};
use core::fmt;
use url::Url;

use crate::{Login, Request, Response, exchange::valid_url};

/// Selects when a redirect that preserves the method may carry the original body.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RedirectBody {
    /// Keep the body only on the original origin.
    SameOrigin,
    /// Keep the body even when the origin changes.
    AnyOrigin,
}

/// Explains why a Response cannot produce a redirect Request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum RedirectError {
    /// The HTTP answer was not a redirect.
    NotRedirect,
    /// The redirect omitted Location.
    MissingLocation,
    /// Location was empty, malformed or contained URL user information.
    InvalidLocation,
    /// Location resolved to a scheme other than HTTP or HTTPS.
    UnsupportedScheme,
    /// Location points to another origin after a login changed an address in the redirect chain.
    AddressChanged,
}

impl fmt::Display for RedirectError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::NotRedirect => "the answer is not a redirect",
            Self::MissingLocation => "the redirect has no Location",
            Self::InvalidLocation => "the redirect Location is invalid",
            Self::UnsupportedScheme => "the redirect requires HTTP or HTTPS",
            Self::AddressChanged => "the login changed the address before a cross-origin redirect",
        })
    }
}

impl core::error::Error for RedirectError {}

pub(crate) fn redirect_status(status: u16) -> bool {
    matches!(status, 301 | 302 | 303 | 307 | 308)
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Redirect<L: Login> {
    request: Request<L>,
    status: u16,
    target: Result<Url, RedirectError>,
    cross_origin: bool,
    pub(crate) recorded_location: Option<String>,
}

impl<L: Login> Redirect<L> {
    pub(crate) fn new(
        request: &Request<L>,
        sent: &Url,
        status: u16,
        location: Option<&[u8]>,
        address_changed: bool,
    ) -> Self {
        let mut base = sent.clone();
        if request.method() == "CONNECT" {
            base.set_path("/");
            base.set_query(None);
        }
        let target = resolve(&base, location);
        let cross_origin = target
            .as_ref()
            .is_ok_and(|url| url.origin() != base.origin());
        let mut request = request.clone();
        request.login_changed_address |= address_changed;
        let recorded_location = target.as_ref().ok().map(|url| {
            let mut shown = url.origin().ascii_serialization();
            if !request.login_changed_address {
                shown.push_str(url.path());
            }
            L::redact(&shown).into_owned()
        });
        let target = if request.login_changed_address && cross_origin {
            Err(RedirectError::AddressChanged)
        } else {
            target
        };
        Self {
            request,
            status,
            target,
            cross_origin,
            recorded_location,
        }
    }
}

impl<L: Login> Response<L> {
    /// Builds the next Request for an HTTP redirect without sending it.
    ///
    /// Count redirect steps in the application. Inspect the raw Location in
    /// [crate::Answer::Redirect] first. It can echo a credential in its host,
    /// path or query, and a relative reference can inherit the sent path or
    /// query. The helper cannot establish that the destination is trustworthy
    /// or predict what the next login will add.
    ///
    /// This helper handles 301, 302, 303, 307 and 308.
    /// A 301 or 302 rewrites POST to GET. A 303 requests retrieval with
    /// GET (or HEAD for an original HEAD) and clears the body. A 307 or 308
    /// preserves the method. Across origins, the helper removes the login and
    /// credential headers. It keeps every other header, so mark one that holds
    /// a credential with [crate::Header::sensitive]. The body follows the
    /// supplied [RedirectBody] policy.
    ///
    /// Redirect handling has exposed credentials in [follow-redirects],
    /// [urllib] and [Go's net/http]. A fresh Request also gives a signing
    /// login the new address to sign, as described in [AWS's SigV4 guidance].
    ///
    /// [follow-redirects]: https://osv.dev/vulnerability/GHSA-r4q5-vmmm-2653
    /// [urllib]: https://advisories.gitlab.com/npm/urllib/CVE-2026-55553/
    /// [Go's net/http]: https://access.redhat.com/security/cve/cve-2024-45336
    /// [AWS's SigV4 guidance]: https://aws.amazon.com/blogs/developer/introducing-a-standalone-sigv4-signer-for-the-aws-sdk-for-net/
    ///
    /// If a login adds a query key, rebuild the approved destination without
    /// the echoed query before running that login again. Check the origin
    /// before creating the new Request and copy the needed headers, purpose,
    /// and limits. Copy only server query parameters that you recognize and
    /// validate. If the service echoes a key in the path, follow only when you
    /// can verify that the path is safe. For a write, check what the new method
    /// means for the service before sending a follow-up.
    ///
    /// # Examples
    ///
    /// ```
    /// use ganzir_http_client::{Exchange, Header, RedirectBody, Request, Settings, WireResponse};
    ///
    /// let request = Request::<()>::get("https://example.com/old");
    /// let exchange = Exchange::new(request, Settings::default());
    /// # let wire = exchange.wire().ok_or("invalid request")?;
    /// let answer = exchange.receive(&wire, WireResponse::new(
    ///     307, vec![Header::new("location", "/current")], Ok(vec![]),
    /// ));
    /// let next = answer.redirect_request(RedirectBody::SameOrigin)?;
    /// assert_eq!(next.url(), "https://example.com/current");
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    ///
    /// # Errors
    ///
    /// Returns [RedirectError] for a non-redirect answer, missing or invalid
    /// Location or an unsupported scheme. Returns [RedirectError::AddressChanged]
    /// for a cross-origin redirect if a login changed the sent address in this
    /// exchange or any earlier exchange in the chain built by this helper.
    /// An application-built Request starts a new chain.
    // design-basis:ganzir-http-client/a-redirect-is-followed-by-a-new-request
    pub fn redirect_request(&self, body: RedirectBody) -> Result<Request<L>, RedirectError> {
        let redirect = self.redirect.as_ref().ok_or(RedirectError::NotRedirect)?;
        let target = redirect.target.as_ref().map_err(|error| *error)?;
        let mut next = redirect.request.clone();
        let retrieval =
            redirect.status == 303 || matches!(redirect.status, 301 | 302) && next.method == "POST";
        if retrieval && !matches!(next.method.as_str(), "GET" | "HEAD") {
            next.method = "GET".into();
            next.mutation = None;
        }
        if retrieval || redirect.cross_origin && body == RedirectBody::SameOrigin {
            next.body = Vec::new();
            next.headers.retain(|h| {
                !h.name()
                    .get(..8)
                    .is_some_and(|prefix| prefix.eq_ignore_ascii_case("content-"))
                    && !["transfer-encoding", "trailer", "digest", "last-modified"]
                        .iter()
                        .any(|name| h.name().eq_ignore_ascii_case(name))
            });
        }
        if redirect.cross_origin {
            next.login = None;
            next.headers.retain(|h| {
                !h.is_sensitive()
                    && !["host", "referer", "origin"]
                        .iter()
                        .any(|name| h.name().eq_ignore_ascii_case(name))
            });
        }
        next.url = target.as_str().into();
        Ok(next)
    }
}

fn resolve(base: &Url, location: Option<&[u8]>) -> Result<Url, RedirectError> {
    let location = location.ok_or(RedirectError::MissingLocation)?;
    let location = core::str::from_utf8(location)
        .map_err(|_| RedirectError::InvalidLocation)?
        .trim_matches([' ', '\t']);
    if location.is_empty()
        || location
            .bytes()
            .any(|byte| byte.is_ascii_control() || matches!(byte, b' ' | b'\\'))
        || location.split('%').skip(1).any(|suffix| {
            !suffix
                .as_bytes()
                .get(..2)
                .is_some_and(|digits| digits.iter().all(u8::is_ascii_hexdigit))
        })
    {
        return Err(RedirectError::InvalidLocation);
    }
    let mut authority = location.strip_prefix("//");
    if let Some((scheme, rest)) = location.split_once(':')
        && (scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https"))
    {
        authority = Some(
            rest.strip_prefix("//")
                .ok_or(RedirectError::InvalidLocation)?,
        );
    }
    if authority
        .and_then(|tail| tail.split(['/', '?', '#']).next())
        .is_some_and(|host| host.is_empty() || host.contains('@'))
    {
        return Err(RedirectError::InvalidLocation);
    }
    let url = base
        .join(location)
        .map_err(|_| RedirectError::InvalidLocation)?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err(RedirectError::UnsupportedScheme);
    }
    valid_url(url).ok_or(RedirectError::InvalidLocation)
}
