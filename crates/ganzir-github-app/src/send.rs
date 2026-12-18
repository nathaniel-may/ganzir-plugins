//! Sends the App's requests through the application's HTTP client, and keeps
//! the JWT out of what comes back.

use std::sync::Arc;

use ganzir_http_client::{
    Answer, BodyError, Header, Login, LoginRequest, NeverSent, Request, Response, Settings,
    Uncertain,
};
use ganzir_http_client_tokio::{Client, LoginError, Logins, OnRejected, Task, exchange};
use serde_json::Value;

use crate::hiding::HIDDEN;
use crate::http::{REQUEST_TIMEOUT, timed_out};
use crate::key::Jwt;
use crate::provider::HttpAnswer;

const SETTINGS: Settings = Settings {
    timeout_ms: REQUEST_TIMEOUT.as_secs() * 1_000,
    // Far above a mint for the 500 repositories GitHub allows in one, whose
    // answer describes each of them.
    max_body_bytes: 32 * 1024 * 1024,
};

/// The App, as a Request names it. [`Bearer`] adds the JWT to each Request.
#[derive(Clone, PartialEq, Eq)]
struct TheApp;

impl Login for TheApp {
    fn name(&self) -> &str {
        "GitHub App"
    }
}

/// One request's JWT.
// design-basis:ganzir-github-app/credentials-stay-out-of-output
struct Bearer(Jwt);

impl Logins<TheApp> for Bearer {
    fn complete<'a>(
        &'a self,
        _: &'a TheApp,
        mut request: LoginRequest<'a>,
    ) -> Task<'a, Result<Option<OnRejected>, LoginError>> {
        let bearer = format!("Bearer {}", self.0.expose());
        request.set_header(Header::new("authorization", bearer));
        Box::pin(async { Ok(None) })
    }
}

/// GitHub's API at one base URL, through the application's client.
pub(crate) struct Api {
    client: Arc<dyn Client>,
    url: String,
}

impl Api {
    pub(crate) fn new(client: impl Client, url: String) -> Self {
        Self {
            client: Arc::new(client),
            url,
        }
    }

    /// Sends one request with `jwt` as the bearer. What it returns doesn't
    /// hold the JWT. A redirect is an answer, and isn't followed.
    ///
    /// # Errors
    ///
    /// Returns a one-line reason if the exchange has no readable answer.
    /// The reason can name `path`.
    pub(crate) async fn send(
        &self,
        jwt: Jwt,
        method: &str,
        path: &str,
        body: Option<&Value>,
    ) -> Result<HttpAnswer, String> {
        let what = format!("{method} {path}");
        // Anything else could change the host once it follows the base URL.
        if !path.starts_with('/') {
            return Err(format!("{what}: the path does not start with a slash"));
        }
        let url = format!("{}{path}", self.url.trim_end_matches('/'));
        let mut request = Request::new(method, url)
            .with_login(TheApp)
            // GitHub refuses a request without one.
            .with_header(Header::new("user-agent", "ganzir-github-app"));
        if let Some(body) = body {
            request = request
                .with_header(Header::new("content-type", "application/json"))
                .with_body(body.to_string());
        }
        let bearer = Bearer(jwt);
        let response = exchange(&*self.client, &bearer, request, SETTINGS).await;
        answer(&response, &bearer.0, what)
    }
}

/// What `response` says, without `jwt`, or why there is no whole answer to
/// the request `what`.
// design-basis:ganzir-github-app/credentials-stay-out-of-output
fn answer(response: &Response<TheApp>, jwt: &Jwt, what: String) -> Result<HttpAnswer, String> {
    let reason = match response.answer() {
        Answer::Answered {
            status,
            headers,
            body,
            ..
        }
        | Answer::Redirect {
            status,
            headers,
            body: Ok(body),
            ..
        } => match std::str::from_utf8(body) {
            Ok(body) => {
                let repeated_json_key = matches!(
                    ganzir_json::decode(body.as_bytes()),
                    Err(ganzir_json::DecodeError::RepeatedKey)
                );
                let jwt = jwt.expose();
                let mut body = body.replace(jwt, HIDDEN);
                // A JSON reader can recover a JWT from a Unicode escape.
                if !repeated_json_key
                    && body.contains(r"\u")
                    && let Ok(value) = ganzir_json::decode(body.as_bytes())
                {
                    let decoded = value.to_string();
                    if decoded.contains(jwt) {
                        body = decoded.replace(jwt, HIDDEN);
                    }
                }
                return Ok(HttpAnswer {
                    status: *status,
                    body,
                    repeated_json_key,
                    rate_limited: rate_limited(headers),
                });
            }
            Err(_) => "reading GitHub's answer failed: it is not text",
        },
        Answer::NeverSent(NeverSent::Deadline)
        | Answer::MayHaveBeenReceived(Uncertain::Deadline)
        | Answer::BodyUnreadable {
            reason: BodyError::Deadline,
            ..
        }
        | Answer::Redirect {
            body: Err(BodyError::Deadline),
            ..
        } => return Err(timed_out(what)),
        Answer::BodyUnreadable { reason, .. }
        | Answer::Redirect {
            body: Err(reason), ..
        } => match reason {
            BodyError::TooLarge => "GitHub's answer is too large",
            _ => "GitHub's answer was cut off",
        },
        Answer::NeverSent(NeverSent::InvalidRequest) => {
            "the request is not valid: check the API's base URL"
        }
        Answer::NeverSent(_) => "could not connect to GitHub",
        _ => "the connection failed before GitHub answered",
    };
    Err(format!("{what}: {reason}"))
}

/// Whether GitHub's headers say it is throttling the App.
// design-basis:a-false-answer
fn rate_limited(headers: &[Header]) -> bool {
    headers.iter().any(|header| {
        header.name().eq_ignore_ascii_case("retry-after")
            || header.name().eq_ignore_ascii_case("x-ratelimit-remaining") && header.value() == b"0"
    })
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;
    use std::time::Duration;

    use ganzir_github_permissions::{Permissions, Repository};
    use ganzir_http_client::WireRequest;
    use ganzir_http_client_tokio::{Body, Dispatch, Incoming, Reqwest, SendError};
    use serde_json::json;

    use tokio::time::Instant;

    use super::*;
    use crate::key::tests::test_key;
    use crate::{AppAuth, GithubApp, Installation, MintError, system_clock};

    const API: &str = "https://api.github.com";

    fn jwt() -> Jwt {
        test_key().jwt(42, 1_800_000_000).expect("signed")
    }

    fn block_on<F: Future>(paused: bool, f: F) -> F::Output {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .start_paused(paused)
            .build()
            .unwrap()
            .block_on(f)
    }

    /// Answers every request with one status and body, and keeps what it was sent.
    struct Fixed {
        status: u16,
        body: String,
        sent: Mutex<Vec<WireRequest>>,
    }

    impl Fixed {
        fn new(status: u16, body: &str) -> Arc<Self> {
            Arc::new(Self {
                status,
                body: body.to_owned(),
                sent: Mutex::default(),
            })
        }
    }

    impl Client for Fixed {
        fn send(
            &self,
            wire: WireRequest,
            dispatch: Dispatch,
        ) -> Task<'_, Result<Incoming, SendError>> {
            assert!(dispatch.begin());
            self.sent.lock().unwrap().push(wire);
            let body = self.body.clone().into_bytes();
            Box::pin(async { Ok(Incoming::complete(self.status, vec![], body)) })
        }
    }

    fn send(
        client: &Arc<Fixed>,
        api: &str,
        path: &str,
        body: Option<&Value>,
    ) -> Result<HttpAnswer, String> {
        let api = Api::new(Arc::clone(client), api.to_owned());
        let method = if body.is_some() { "POST" } else { "GET" };
        block_on(false, api.send(jwt(), method, path, body))
    }

    #[test]
    fn the_header_that_carries_the_jwt_prints_a_placeholder() {
        let github = Fixed::new(200, "{}");
        send(&github, API, "/app", Some(&json!({}))).expect("answered");
        let sent = github.sent.lock().unwrap();
        let mut headers = sent[0].headers().iter();
        let header = headers
            .find(|h| h.name() == "authorization")
            .expect("a bearer");
        let bearer = format!("Bearer {}", jwt().expose());
        assert_eq!(header.value(), bearer.as_bytes());
        // The shared client marks it for the libraries below when this is true.
        assert!(header.is_sensitive());
        let shown = format!("{header:?} {:?}", sent[0]);
        assert!(!shown.contains("eyJ"), "{shown}");
    }

    #[test]
    fn a_request_names_its_sender_and_follows_the_base_url() {
        let body = json!({"repositories": ["widgets"]});
        for api in [
            "https://github.example/api/v3",
            "https://github.example/api/v3/",
        ] {
            let github = Fixed::new(200, "{}");
            send(&github, api, "/app", Some(&body)).expect("answered");
            let sent = github.sent.lock().unwrap();
            assert_eq!(sent[0].url(), "https://github.example/api/v3/app");
            assert_eq!(sent[0].body(), body.to_string().as_bytes());
            for (name, value) in [
                ("user-agent", "ganzir-github-app"),
                ("content-type", "application/json"),
            ] {
                let mut headers = sent[0].headers().iter();
                let header = headers.find(|h| h.name() == name).expect(name);
                assert_eq!(header.value(), value.as_bytes());
            }
        }
    }

    #[test]
    fn neither_a_path_nor_a_bad_base_url_sends_the_jwt_elsewhere() {
        for (api, path) in [
            (API, ".example.com/app"),
            (API, "@example.com/app"),
            (API, "https://example.com/app"),
            (API, ""),
            ("api.github.com", "/app"),
            ("https://octo@api.github.com", "/app"),
        ] {
            let github = Fixed::new(200, "{}");
            send(&github, api, path, None).expect_err(path);
            assert!(github.sent.lock().unwrap().is_empty(), "{api} {path}");
        }
    }

    #[test]
    fn an_answer_that_repeats_the_jwt_comes_back_without_it() {
        for status in [200, 201, 301, 401, 500] {
            let body = format!(
                r#"{{"message": "bad {}", "id": 1, "id": 2}}"#,
                jwt().expose()
            );
            let github = Fixed::new(status, &body);
            let answer = send(&github, API, "/app", None).expect("answered");
            assert_eq!(answer.status, status);
            // All else that GitHub sent is kept, duplicates too.
            assert_eq!(
                answer.body,
                r#"{"message": "bad <redacted>", "id": 1, "id": 2}"#
            );
        }
    }

    /// Answers with `status` after `head`, and ends its body `body` later.
    struct Slow {
        status: u16,
        head: Duration,
        body: Duration,
    }

    impl Client for Slow {
        fn send(
            &self,
            _: WireRequest,
            dispatch: Dispatch,
        ) -> Task<'_, Result<Incoming, SendError>> {
            assert!(dispatch.begin());
            Box::pin(async {
                tokio::time::sleep(self.head).await;
                let location = vec![Header::new("location", "/moved")];
                Ok(Incoming::new(self.status, location, Ends(self.body)))
            })
        }
    }

    struct Ends(Duration);

    impl Body for Ends {
        fn next(&mut self) -> Task<'_, Result<Option<Vec<u8>>, BodyError>> {
            Box::pin(async {
                tokio::time::sleep(self.0).await;
                Ok(None)
            })
        }
    }

    #[test]
    fn a_slow_answer_and_its_slow_body_share_one_deadline() {
        // Seconds until the answer starts, and from then until its body ends.
        for (head, body, in_time) in [(50, 39, true), (50, 50, false), (100, 0, false)] {
            for status in [200, 307] {
                for method in ["GET", "POST"] {
                    let [head, body] = [head, body].map(Duration::from_secs);
                    let api = Api::new(Slow { status, head, body }, API.into());
                    block_on(true, async {
                        let started = Instant::now();
                        let answer = api.send(jwt(), method, "/app", None).await;
                        if in_time {
                            assert_eq!(answer.expect("in time").status, status);
                        } else {
                            let late = format!("{method} /app: GitHub did not answer within 90 s");
                            assert_eq!(answer, Err(late));
                            assert_eq!(started.elapsed(), REQUEST_TIMEOUT);
                        }
                    });
                }
            }
        }
    }

    #[test]
    fn a_mint_against_a_github_that_never_answers_fails_within_the_deadline() {
        // It accepts connections in its backlog and never writes.
        let silent = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let api = format!("http://{}", silent.local_addr().unwrap());
        let client = Reqwest::new(
            reqwest::Client::builder()
                .no_proxy()
                .connect_timeout(crate::CONNECT_TIMEOUT)
                .read_timeout(crate::READ_TIMEOUT),
        )
        .unwrap();
        block_on(true, async {
            let installation = Installation {
                id: 7,
                account: "octo".into(),
            };
            let auth = AppAuth::new(test_key(), 42, client, api, system_clock());
            let app = GithubApp::new(auth, installation);
            let widgets = Repository {
                owner: "octo".into(),
                name: "widgets".into(),
            };
            let started = tokio::time::Instant::now();
            let minted = tokio::time::timeout(
                Duration::from_secs(600),
                app.token(&widgets, Permissions::METADATA),
            )
            .await
            .expect("the mint did not answer within the test's bound");
            let elapsed = started.elapsed();
            assert!(elapsed <= REQUEST_TIMEOUT, "{elapsed:?}");
            assert!(matches!(minted, Err(MintError::Failed(_))), "{minted:?}");
        });
    }
}
