//! Express the operation scenarios as ordered routes on a shared HTTP network.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use ganzir_github::{Github, HttpAnswer, HttpCall, Login, Operation, Settings, Timing};
use ganzir_github_sim::{json_response, matches_call};
use ganzir_http_client::{Header, LoginError, LoginRequest, WireRequest};
use ganzir_http_client_sim::{
    Attempt, Logins, Network, OnRejected, Plan, Route, SimAdapter, WireResponse,
};
use time::{OffsetDateTime, format_description::well_known::Rfc2822};

pub(crate) const API: &str = "https://github.example/api/v3";
pub(crate) const USER_AGENT: &str = "github-simulation";
pub(crate) const TOKEN: &str = "ghs_synthetic_installation_credential";

enum ScriptedAnswer {
    Fixed(Plan),
    WhenLanded {
        write: HttpCall,
        absent: HttpAnswer,
        present: HttpAnswer,
    },
}

pub(crate) struct Exchange {
    expected: HttpCall,
    after_ms: u64,
    land_after_ms: Option<u64>,
    answer: ScriptedAnswer,
}

impl Exchange {
    pub(crate) fn answer(expected: HttpCall, after_ms: u64, answer: HttpAnswer) -> Self {
        Self::planned(expected, after_ms, Plan::Answer(wire_answer(&answer)))
    }

    pub(crate) fn planned(expected: HttpCall, after_ms: u64, plan: Plan) -> Self {
        Self {
            expected,
            after_ms,
            land_after_ms: None,
            answer: ScriptedAnswer::Fixed(plan),
        }
    }

    pub(crate) fn lost(expected: HttpCall, after_ms: u64, land_after_ms: Option<u64>) -> Self {
        Self {
            land_after_ms,
            ..Self::planned(
                expected,
                after_ms,
                Plan::Lost {
                    received: land_after_ms.is_some(),
                },
            )
        }
    }

    pub(crate) fn when_landed(
        expected: HttpCall,
        after_ms: u64,
        write: HttpCall,
        absent: HttpAnswer,
        present: HttpAnswer,
    ) -> Self {
        Self {
            expected,
            after_ms,
            land_after_ms: None,
            answer: ScriptedAnswer::WhenLanded {
                write,
                absent,
                present,
            },
        }
    }

    pub(crate) fn landing_after(mut self, after_ms: u64) -> Self {
        self.land_after_ms = Some(after_ms);
        self
    }
}

fn wire_answer(answer: &HttpAnswer) -> WireResponse {
    let mut headers = Vec::new();
    if let Some(date) = answer.date.or_else(|| answer.retry_at.map(|_| 0)) {
        headers.push(Header::new(
            "date",
            OffsetDateTime::from_unix_timestamp(i64::try_from(date).expect("test date fits"))
                .expect("valid test date")
                .format(&Rfc2822)
                .expect("date header")
                .replace(" +0000", " GMT"),
        ));
    }
    if let Some(retry_at) = answer.retry_at {
        headers.push(Header::new(
            "retry-after",
            (retry_at - answer.date.unwrap_or_default()).to_string(),
        ));
    }
    if answer.next_page {
        headers.push(Header::new(
            "link",
            "<https://github.example/next>; rel=\"next\"",
        ));
    }
    json_response(answer.status, headers, &answer.body)
}

/// Every login that a call was sent with, in order.
pub(crate) type SeenLogins = Rc<RefCell<Vec<Login>>>;

#[derive(Clone, Default)]
pub(crate) struct ScriptLogins {
    completed: SeenLogins,
    delay_ms: u64,
    failure: Option<LoginError>,
}

impl Logins<Login> for ScriptLogins {
    fn delay_ms(&self, _: &Login) -> u64 {
        self.delay_ms
    }

    fn complete(
        &self,
        login: &Login,
        mut request: LoginRequest<'_>,
    ) -> Result<Option<OnRejected>, LoginError> {
        if let Some(failure) = self.failure {
            return Err(failure);
        }
        self.completed.borrow_mut().push(login.clone());
        request.set_header(Header::new("authorization", format!("Bearer {TOKEN}")));
        Ok(None)
    }
}

#[derive(Default)]
pub(crate) struct SimGithub {
    network: Network,
    matched: Rc<Cell<usize>>,
    /// How many exchanges the script has, unless a model answers instead.
    exchanges: Option<usize>,
    timing: Timing,
    base_url: Option<&'static str>,
    logins: ScriptLogins,
}

impl SimGithub {
    pub(crate) fn scripted(exchanges: impl IntoIterator<Item = Exchange>) -> Self {
        let mut client = Self::default();
        let mut count = 0;
        for (index, exchange) in exchanges.into_iter().enumerate() {
            let Exchange {
                expected,
                after_ms,
                land_after_ms,
                answer,
            } = exchange;
            let matched = client.matched.clone();
            let dispatched = matched.clone();
            let mut route = Route::responding(
                move |wire| matched.get() == index && matches_call(API, &expected, wire),
                move |attempts, now| {
                    dispatched.set(index + 1);
                    match answer {
                        ScriptedAnswer::Fixed(plan) => plan,
                        ScriptedAnswer::WhenLanded {
                            write,
                            absent,
                            present,
                        } => {
                            let landed = attempts.iter().any(|attempt| {
                                matches_call(API, &write, &attempt.wire)
                                    && attempt.action_at.is_some_and(|at| at.0 <= now.0 + after_ms)
                            });
                            Plan::Answer(wire_answer(if landed { &present } else { &absent }))
                        }
                    }
                },
            )
            .after_ms(after_ms);
            if let Some(after) = land_after_ms {
                route = route.act_after_ms(after);
            }
            client.network.push(route);
            count += 1;
        }
        client.exchanges = Some(count);
        client
    }

    /// Answers from a model of GitHub, which can see the logins its calls carry.
    pub(crate) fn modeled(serve: impl FnOnce(SeenLogins) -> Network) -> Self {
        let logins = ScriptLogins::default();
        Self {
            network: serve(logins.completed.clone()),
            logins,
            ..Self::default()
        }
    }

    pub(crate) fn with_base_url(mut self, base_url: &'static str) -> Self {
        self.base_url = Some(base_url);
        self
    }

    pub(crate) fn with_timing(mut self, timing: Timing) -> Self {
        self.timing = timing;
        self
    }

    pub(crate) fn with_token_delay(mut self, delay_ms: u64) -> Self {
        self.logins.delay_ms = delay_ms;
        self
    }

    pub(crate) fn with_login_failure(mut self, failure: LoginError) -> Self {
        self.logins.failure = Some(failure);
        self
    }

    pub(crate) fn operation<O: Operation>(&self) -> Github<O> {
        Github::new(
            Settings::new(self.base_url.unwrap_or(API), USER_AGENT)
                .with_timing(self.timing.clone()),
        )
    }

    pub(crate) fn http(
        &self,
    ) -> (
        ganzir_http_client::Http<Login>,
        SimAdapter<Login, ScriptLogins>,
    ) {
        ganzir_http_client_sim::plugin(
            self.network.clone(),
            self.logins.clone(),
            ganzir_http_client::Settings::default(),
        )
    }

    pub(crate) fn sent(&self) -> Vec<Attempt> {
        self.network.attempts()
    }

    pub(crate) fn mutations(&self) -> impl Iterator<Item = Attempt> {
        self.sent()
            .into_iter()
            .filter(|attempt| is_mutation(&attempt.wire))
    }

    pub(crate) fn landings(&self) -> Vec<u64> {
        self.sent()
            .into_iter()
            .filter_map(|attempt| attempt.action_at.map(|at| at.0))
            .collect()
    }

    pub(crate) fn assert_complete(&self, login: Login) {
        if let Some(exchanges) = self.exchanges {
            assert_eq!(self.matched.get(), exchanges, "unconsumed script");
            assert_eq!(self.sent().len(), exchanges, "unexpected HTTP attempt");
        }
        for actual in self.logins.completed.borrow().iter() {
            assert_eq!(actual, &login);
        }
        for attempt in self.sent() {
            assert!(
                attempt
                    .wire
                    .headers()
                    .iter()
                    .any(|h| { h.name() == "user-agent" && h.value() == USER_AGENT.as_bytes() })
            );
        }
    }
}

fn is_mutation(wire: &WireRequest) -> bool {
    match wire.method() {
        "GET" | "HEAD" => false,
        "POST" if wire.url().ends_with("/graphql") => {
            serde_json::from_slice::<serde_json::Value>(wire.body())
                .ok()
                .and_then(|body| {
                    body.get("query")?
                        .as_str()
                        .map(str::trim_start)
                        .map(|query| query.starts_with("mutation"))
                })
                .expect("GraphQL document")
        }
        _ => true,
    }
}
