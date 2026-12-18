//! Describe GitHub API paths and interpret HTTP answers as JSON.

use alloc::string::String;
use core::fmt::{self, Write as _};
use ganzir_http_client::{Header, Login};
use serde_json::Value;

/// The HTTP method of one GitHub call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Method {
    /// Fetch an API resource.
    Get,
    /// Submit a JSON payload.
    Post,
    /// Replace an API resource.
    Put,
    /// Update an API resource.
    Patch,
    /// Remove an API resource.
    Delete,
}

impl Method {
    /// Returns the uppercase HTTP method name.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Get => "GET",
            Self::Post => "POST",
            Self::Put => "PUT",
            Self::Patch => "PATCH",
            Self::Delete => "DELETE",
        }
    }
}

/// Describes one call to a path relative to the configured GitHub API.
#[derive(Clone, PartialEq, Eq)]
pub struct HttpCall {
    /// The HTTP method. A read-only GraphQL query can use POST.
    pub method: Method,
    /// The origin-relative path, including any percent-encoded query parameters.
    ///
    /// Use a leading slash and omit dot segments, including percent-encoded ones.
    pub path: String,
    /// The optional JSON payload.
    pub body: Option<Value>,
}

impl fmt::Debug for HttpCall {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HttpCall")
            .field("method", &self.method)
            .field("path", &self.path)
            .field("body_bytes", &self.body.as_ref().map_or(0, json_size))
            .finish()
    }
}

impl HttpCall {
    /// Fetches an already encoded API path.
    pub fn get(path: impl Into<String>) -> Self {
        Self {
            method: Method::Get,
            path: path.into(),
            body: None,
        }
    }

    /// Posts a JSON payload to an already encoded API path.
    pub fn post(path: impl Into<String>, body: Value) -> Self {
        Self {
            method: Method::Post,
            path: path.into(),
            body: Some(body),
        }
    }
}

/// A GitHub API answer with parsed JSON and pagination and rate-limit metadata.
///
/// Debug omits the body and shows its compact JSON size.
#[derive(Clone, PartialEq, Eq)]
pub struct HttpAnswer {
    /// The HTTP status code.
    pub status: u16,
    /// The parsed body, or null if it was missing or unreadable.
    ///
    /// An object with a repeated key makes the body unreadable.
    pub body: Value,
    /// GitHub's Date header in Unix seconds, if present and valid.
    pub date: Option<u64>,
    /// Whether the Link header advertised a next page.
    pub next_page: bool,
    /// Whether the status and headers identify a rate limit.
    pub rate_limited: bool,
    /// When GitHub permits another request, in Unix seconds, if known.
    pub retry_at: Option<u64>,
    recorded_refusal: Option<String>,
    pub(crate) repeated_key: bool,
}

impl HttpAnswer {
    /// Returns the diagnostic followed by its validation errors.
    ///
    /// The plugin applies the application's rule to this text. Use [Self::body]
    /// to inspect the original fields when choosing how to handle the answer.
    /// An answer built with [Self::new] uses the text supplied by its caller.
    pub fn refusal_message(&self) -> String {
        self.recorded_refusal
            .clone()
            .unwrap_or_else(|| bounded_diagnostic(&self.raw_refusal_message()))
    }

    /// Returns the original refusal text for interpreting GitHub's decision.
    ///
    /// Use [Self::refusal_message] when displaying or recording the refusal.
    pub fn raw_refusal_message(&self) -> String {
        crate::operation::github_message(&self.body)
    }

    pub(crate) fn from_response<L: Login>(
        status: u16,
        headers: &[Header],
        raw_body: Option<&[u8]>,
    ) -> Self {
        let values = |name: &'static str| {
            headers
                .iter()
                .filter(move |header| header.name().eq_ignore_ascii_case(name))
                .filter_map(|header| core::str::from_utf8(header.value()).ok())
        };
        let seconds = |name| {
            values(name)
                .next()
                .and_then(|text| text.trim().parse::<u64>().ok())
        };
        let date = values("date").next().and_then(http_date);
        let exhausted = seconds("x-ratelimit-remaining") == Some(0);
        let retry_after = values("retry-after").next().map(str::trim);
        let retry_delay = retry_after.and_then(|text| text.parse::<u64>().ok());
        let retry_date = retry_after.and_then(http_date);
        let retry_at = retry_delay
            .and_then(|delay| date.map(|date| date.saturating_add(delay)))
            .or(retry_date)
            .or_else(|| exhausted.then(|| seconds("x-ratelimit-reset")).flatten());
        let next_page = values("link").any(|link| {
            link.split(',').any(|entry| {
                entry.rsplit_once('>').is_some_and(|(_, params)| {
                    params
                        .split(';')
                        .any(|param| matches!(param.trim(), "rel=\"next\"" | "rel=next"))
                })
            })
        });
        let (body, repeated_key) = match raw_body.map(ganzir_json::decode) {
            Some(Ok(body)) => (body, false),
            Some(Err(ganzir_json::DecodeError::RepeatedKey)) => (Value::Null, true),
            _ => (Value::Null, false),
        };
        let secondary_limit = body
            .get("message")
            .and_then(Value::as_str)
            .is_some_and(|message| {
                message
                    .to_ascii_lowercase()
                    .contains("secondary rate limit")
            });
        let rate_limited = status == 429
            || (status == 403
                && (exhausted || retry_delay.is_some() || retry_date.is_some() || secondary_limit));
        let diagnostic = if repeated_key {
            "JSON contains a repeated object key".into()
        } else {
            crate::operation::github_message(&body)
        };
        let recorded_refusal = Some(bounded_diagnostic(&L::redact(&diagnostic)));
        Self {
            status,
            body,
            date,
            next_page,
            rate_limited,
            retry_at,
            recorded_refusal,
            repeated_key,
        }
    }

    /// Creates an answer with raw data and no pagination or rate-limit metadata.
    pub fn new(status: u16, body: Value) -> Self {
        Self {
            status,
            body,
            date: None,
            next_page: false,
            rate_limited: status == 429,
            retry_at: None,
            recorded_refusal: None,
            repeated_key: false,
        }
    }
}

impl fmt::Debug for HttpAnswer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HttpAnswer")
            .field("status", &self.status)
            .field("rate_limited", &self.rate_limited)
            .field("retry_at", &self.retry_at)
            .field("body_bytes", &json_size(&self.body))
            .finish()
    }
}

fn bounded_diagnostic(text: &str) -> String {
    const MAX_MESSAGE_CHARS: usize = 512;
    text.chars().take(MAX_MESSAGE_CHARS).collect()
}

fn http_date(text: &str) -> Option<u64> {
    let format = time::macros::format_description!(
        "[weekday repr:short], [day] [month repr:short] [year] [hour]:[minute]:[second] GMT"
    );
    let date = time::PrimitiveDateTime::parse(text, format)
        .ok()?
        .assume_utc();
    u64::try_from(date.unix_timestamp()).ok()
}

fn json_size(value: &Value) -> usize {
    #[derive(Default)]
    struct Count(usize);

    impl fmt::Write for Count {
        fn write_str(&mut self, text: &str) -> fmt::Result {
            self.0 = self.0.saturating_add(text.len());
            Ok(())
        }
    }

    let mut size = Count::default();
    let _ = write!(size, "{value}");
    size.0
}

#[cfg(test)]
mod tests {
    use super::HttpAnswer;
    use alloc::borrow::Cow;
    use ganzir_http_client::Login;

    #[derive(Clone, PartialEq, Eq)]
    struct AppLogin;

    impl Login for AppLogin {
        fn name(&self) -> &str {
            "custom"
        }

        fn redact(text: &str) -> Cow<'_, str> {
            Cow::Owned(text.replace("custom-secret", "<hidden>"))
        }
    }

    #[test]
    fn refusal_uses_only_the_selected_hiding_rule() {
        let body = br#"{"message":"custom-secret for ghp_public_example"}"#;
        let answer = HttpAnswer::from_response::<AppLogin>(422, &[], Some(body));
        assert_eq!(
            answer.raw_refusal_message(),
            "custom-secret for ghp_public_example"
        );
        assert_eq!(answer.refusal_message(), "<hidden> for ghp_public_example");
    }
}
