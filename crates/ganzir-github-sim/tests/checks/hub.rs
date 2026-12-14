//! A model of the checks GitHub holds, which change as virtual time passes.

use std::{cell::RefCell, collections::BTreeSet, ops::Range, rc::Rc};

use ganzir_github::{Github, Login, Settings};
use ganzir_github_pull_requests::ReadChecks;
use ganzir_github_sim::json_response;
use ganzir_http_client::{Header, LoginError, LoginRequest, WireRequest};
use ganzir_http_client_sim::{Logins, Network, OnRejected, Plan, Route, SimAdapter, WireResponse};
use serde_json::{Value, json};

const API: &str = "https://github.example/api/v3";

/// When every run starts, in milliseconds since the Unix epoch.
pub const START: u64 = 1_796_947_210_000;

/// The checks on one commit. A word is a status or a conclusion, as GitHub gives them.
#[derive(Clone, Default)]
pub struct Commit {
    /// Each run of one workflow with its number, which is also its ID.
    pub runs: Vec<(u64, &'static str)>,
    /// Each check run's name, state, workflow run and posting App.
    pub jobs: Vec<Job>,
    /// The status submissions, newest first.
    pub statuses: Vec<Status>,
    /// How many check runs GitHub conceals from the token.
    pub concealed: usize,
}

pub type Job = (
    String,
    &'static str,
    Option<u64>,
    Option<(Option<u64>, &'static str)>,
);
pub type Status = (
    String,
    &'static str,
    Option<(u64, &'static str, &'static str)>,
);

/// The pull request at some moment.
#[derive(Clone)]
pub struct Moment {
    pub state: &'static str,
    pub draft: bool,
    pub head: &'static str,
    /// The checks on whichever commit is asked about.
    pub commit: Commit,
}

impl Moment {
    /// An open pull request at the head the tests wait on.
    pub fn new(commit: Commit) -> Self {
        Self {
            state: "open",
            draft: false,
            head: super::HEAD,
            commit,
        }
    }
}

/// What goes wrong with a call.
#[derive(Clone, Copy)]
pub enum Fault {
    Lost,
    Status(u16),
    /// A rate limit, with the Unix second GitHub names for its end.
    RateLimited(Option<u64>),
}

/// GitHub's timeline. Times count from [START].
#[derive(Clone)]
pub struct Hub {
    moments: Vec<(u64, Moment)>,
    faults: Vec<(Range<u64>, Fault)>,
}

fn finished(word: &str) -> bool {
    !matches!(word, "queued" | "in_progress" | "pending")
}

/// Splits a word into GitHub's status and conclusion.
fn described(word: &str) -> (&str, Option<&str>) {
    if finished(word) {
        ("completed", Some(word))
    } else {
        (word, None)
    }
}

impl Hub {
    pub fn new(first: Moment) -> Self {
        Self {
            moments: vec![(0, first)],
            faults: Vec::new(),
        }
    }

    /// Changes everything at this time.
    pub fn then(mut self, at: u64, moment: Moment) -> Self {
        self.moments.push((at, moment));
        self
    }

    /// Fails each call made during this time.
    pub fn failing(mut self, during: Range<u64>, fault: Fault) -> Self {
        self.faults.push((during, fault));
        self
    }

    /// Returns the pull request as it stands at this time.
    pub fn at(&self, now: u64) -> &Moment {
        let (_, moment) = self
            .moments
            .iter()
            .rfind(|(at, _)| *at <= now)
            .expect("a first moment");
        moment
    }

    fn answer(&self, wire: &WireRequest, now: u64) -> Plan {
        if let Some((_, fault)) = self.faults.iter().find(|(during, _)| during.contains(&now)) {
            let fail = |status, headers| json_response(status, headers, &json!({"message":"no"}));
            return match fault {
                Fault::Lost => Plan::Lost { received: true },
                Fault::Status(status) => Plan::Answer(fail(*status, vec![])),
                Fault::RateLimited(until) => Plan::Answer(fail(
                    403,
                    until
                        .map(|until| Header::new("x-ratelimit-reset", until.to_string()))
                        .into_iter()
                        .chain([Header::new("x-ratelimit-remaining", "0")])
                        .collect(),
                )),
            };
        }
        let moment = self.at(now);
        let url = wire.url();
        Plan::Answer(if url.ends_with("/graphql") {
            rollup(&moment.commit, wire)
        } else if url.contains("/actions/runs") {
            let runs = moment.commit.runs.iter().map(|(number, word)| {
                let (status, conclusion) = described(word);
                json!({"id":number, "workflow_id":7, "name":"CI", "event":"pull_request",
                    "run_number":number, "run_attempt":1, "status":status, "conclusion":conclusion})
            });
            listed("workflow_runs", runs.collect(), url)
        } else if url.contains("/statuses") {
            let total = moment.commit.statuses.len();
            let statuses =
                moment
                    .commit
                    .statuses
                    .iter()
                    .enumerate()
                    .map(|(index, (name, word, account))| {
                        let creator = account
                            .map(|(id, login, kind)| json!({"id":id,"login":login,"type":kind}));
                        json!({"id":total-index, "context":name, "state":word, "creator":creator})
                    });
            let (headers, items) = page(statuses.collect(), url);
            json_response(200, headers, &json!(items))
        } else {
            let body = json!({"number":3, "state":if moment.state == "open" { "open" } else { "closed" },
                "merged":moment.state == "merged", "draft":moment.draft,
                "head":{"ref":"change", "sha":moment.head}, "base":{"ref":"main", "sha":"bbb"}});
            json_response(200, vec![], &body)
        })
    }

    /// Serves this timeline, with delays that depend on the seed.
    pub fn network(&self, seed: u64) -> Network {
        let network = Network::default();
        let hub = Rc::new(self.clone());
        // More than any run here needs. A route serves one call.
        for index in 0..400u64 {
            let hub = hub.clone();
            let seen = Rc::new(RefCell::new(None));
            let keep = seen.clone();
            let mixed = (seed + 1).wrapping_mul(index + 7).wrapping_mul(0x9E37_79B9);
            network.push(
                Route::responding(
                    move |wire| keep.borrow_mut().replace(wire.clone()).is_none(),
                    move |_, now| {
                        let wire = seen.borrow_mut().take().expect("the matched call");
                        hub.answer(&wire, now.0 - START)
                    },
                )
                .after_ms((mixed >> 8) % (super::LATENCY + 1)),
            );
        }
        network
    }
}

/// One page of a REST list, with the total GitHub puts next to it.
fn listed(name: &str, items: Vec<Value>, url: &str) -> WireResponse {
    let total = items.len();
    let (headers, items) = page(items, url);
    json_response(200, headers, &json!({"total_count":total, name:items}))
}

fn page(items: Vec<Value>, url: &str) -> (Vec<Header>, Vec<Value>) {
    let page: usize = url
        .rsplit_once("&page=")
        .and_then(|(_, page)| page.parse().ok())
        .expect("a page");
    let total = items.len();
    let mut headers = Vec::new();
    if total > page * 100 {
        headers.push(Header::new(
            "link",
            "<https://github.example/>; rel=\"next\"",
        ));
    }
    let items: Vec<_> = items.into_iter().skip((page - 1) * 100).take(100).collect();
    (headers, items)
}

fn rollup(commit: &Commit, wire: &WireRequest) -> WireResponse {
    let words = || {
        let jobs = commit.jobs.iter().map(|(_, word, _, _)| *word);
        let mut contexts = BTreeSet::new();
        let statuses = commit
            .statuses
            .iter()
            .filter(move |(name, _, _)| contexts.insert(name.to_lowercase()))
            .map(|(_, word, _)| *word);
        jobs.chain(statuses)
    };
    let overall = if words().any(|word| matches!(word, "failure" | "cancelled")) {
        "FAILURE"
    } else if words().all(finished) {
        "SUCCESS"
    } else {
        "PENDING"
    };
    let query: Value = serde_json::from_slice(wire.body()).expect("a query");
    let from: usize = query["variables"]["after"]
        .as_str()
        .map_or(0, |after| after.parse().expect("a cursor"));
    let nodes: Vec<_> = (0..)
        .zip(&commit.jobs)
        .skip(from)
        .take(100)
        .map(|(id, (name, word, run, app))| {
            let (status, conclusion) = described(word);
            let workflow =
                run.and_then(|run| commit.runs.iter().find(|(number, _)| *number == run));
            let app = app.map(|(id, slug)| json!({"databaseId":id,"slug":slug}));
            let suite = match workflow {
                Some((number, word)) => {
                    let (status, conclusion) = described(word);
                    json!({"status":status.to_uppercase(),
                        "conclusion":conclusion.map(str::to_uppercase),
                        "workflowRun":{"databaseId":number}, "app":app})
                }
                None => json!({"app":app}),
            };
            json!({"__typename":"CheckRun", "id":format!("CR_{id}"), "name":name,
                "status":status.to_uppercase(), "conclusion":conclusion.map(str::to_uppercase),
                "checkSuite":suite})
        })
        .collect();
    let mut counts = std::collections::BTreeMap::<String, usize>::new();
    for (_, word, _, _) in &commit.jobs {
        *counts.entry(word.to_uppercase()).or_default() += 1;
    }
    *counts.entry("SUCCESS".into()).or_default() += commit.concealed;
    let counts: Vec<_> = counts
        .iter()
        .map(|(state, count)| json!({"state":state, "count":count}))
        .collect();
    let next = (commit.jobs.len() > from + 100).then(|| (from + 100).to_string());
    let errors: Vec<_> = (0..commit.concealed)
        .map(|index| {
            json!({"type":"FORBIDDEN",
                "path":["repository", "object", "statusCheckRollup", "contexts", "nodes", index]})
        })
        .collect();
    let mut nodes = nodes;
    nodes.extend((0..commit.concealed).map(|_| Value::Null));
    let found = !commit.jobs.is_empty() || !commit.statuses.is_empty() || commit.concealed > 0;
    let rollup = found.then(|| {
        json!({"state":overall, "contexts":{
            "checkRunCount":commit.jobs.len() + commit.concealed, "checkRunCountsByState":counts,
            "pageInfo":{"hasNextPage":next.is_some(), "endCursor":next}, "nodes":nodes}})
    });
    let body = json!({"data":{"repository":{"object":{"statusCheckRollup":rollup}}},
        "errors":errors});
    json_response(200, vec![], &body)
}

pub struct Anyone;

impl Logins<Login> for Anyone {
    fn complete(&self, _: &Login, _: LoginRequest<'_>) -> Result<Option<OnRejected>, LoginError> {
        Ok(None)
    }
}

pub fn http(network: Network) -> (ganzir_http_client::Http<Login>, SimAdapter<Login, Anyone>) {
    let settings = ganzir_http_client::Settings::default();
    ganzir_http_client_sim::plugin(network, Anyone, settings)
}

pub fn github() -> Github<ReadChecks> {
    Github::new(Settings::new(API, "checks-simulation"))
}
