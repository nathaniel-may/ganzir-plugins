//! A model of one pull request on GitHub, which changes as virtual time passes.

use std::{cell::RefCell, rc::Rc};

use ganzir_github::{Level, Permission};
use ganzir_github_sim::json_response;
use ganzir_http_client::{Header, WireRequest};
use ganzir_http_client_sim::{Network, Plan, Route, WireResponse};
use serde_json::{Value, json};

use crate::script::{API, SeenLogins, SimGithub};

/// The head every Request is pinned to.
pub const HEAD: &str = "aaa";
/// The commit a merge or update by the operation under test leaves behind.
pub const OURS: &str = "ours";
/// The commit someone else's merge leaves behind.
pub const THEIRS: &str = "theirs";
/// The longest GitHub takes to answer a call.
pub const LATENCY: u64 = 8;

pub const WORKFLOW_REFUSAL: &str = "refusing to allow a GitHub App to create or update \
    workflow `.github/workflows/ci.yml` without `workflows` permission";

/// The pull request at some moment.
#[derive(Clone)]
pub struct Pull {
    pub open: bool,
    /// The commit a merge left on the base.
    pub merged: Option<&'static str>,
    pub draft: bool,
    pub head: &'static str,
    /// How many of the base's commits the head contains.
    pub contains: u64,
    pub base: &'static str,
    /// How many commits the base has.
    pub tip: u64,
    pub mergeable: Option<bool>,
    pub mergeable_state: &'static str,
    /// The method auto-merge is on with, as REST spells it.
    pub auto: Option<String>,
    pub files: Vec<Value>,
    /// The file count GitHub gives, if not that of the list.
    pub counted: Option<usize>,
}

pub fn file(status: &str, path: &str, before: Option<&str>) -> Value {
    let mut file = json!({"filename":path, "status":status});
    if let Some(before) = before {
        file["previous_filename"] = json!(before);
    }
    file
}

/// What becomes of the write's reply.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reply {
    Arrives,
    /// The connection fails before GitHub receives the write.
    LostBefore,
    /// GitHub acts this long after it received the write, and its answer is lost.
    LostAfter(u64),
    /// GitHub acts at once, and a proxy answers with a server error.
    BadGateway,
}

pub type Change = Rc<dyn Fn(&mut Pull)>;

#[derive(Clone)]
pub enum Write {
    Merge { sha: String },
    Update { sha: String },
    Enable { sha: String, method: String },
    Disable,
}

/// GitHub, with what happens to the pull request from outside.
#[derive(Clone)]
pub struct Hub {
    pub first: Pull,
    pub changes: Vec<(u64, Change)>,
    pub settings: Value,
    pub rules: Vec<Value>,
    pub reply: Reply,
    /// How long after accepting a branch update GitHub does it, if ever.
    pub update_after: Option<u64>,
    /// A refusal of the write for a reason outside the model.
    pub refusal: Option<(u16, &'static str)>,
    /// When the write lands, the write, and whether its token may change workflows.
    pub written: Rc<RefCell<Option<(u64, Write, bool)>>>,
}

impl Hub {
    pub fn new() -> Self {
        Self {
            first: Pull {
                open: true,
                merged: None,
                draft: false,
                head: HEAD,
                contains: 1,
                base: "main",
                tip: 2,
                mergeable: Some(true),
                mergeable_state: "clean",
                auto: None,
                files: vec![file("modified", "src/lib.rs", None)],
                counted: None,
            },
            changes: Vec::new(),
            settings: json!({"allow_merge_commit":true, "allow_squash_merge":true,
                "allow_rebase_merge":true, "allow_auto_merge":true}),
            rules: Vec::new(),
            reply: Reply::Arrives,
            update_after: Some(0),
            refusal: None,
            written: Rc::default(),
        }
    }

    /// Changes how the pull request stands from the beginning.
    pub fn with(mut self, change: impl FnOnce(&mut Pull)) -> Self {
        change(&mut self.first);
        self
    }

    /// Changes the pull request from outside at this time.
    pub fn then(mut self, at: u64, change: impl Fn(&mut Pull) + 'static) -> Self {
        self.changes.push((at, Rc::new(change)));
        self
    }

    pub fn replying(mut self, reply: Reply) -> Self {
        self.reply = reply;
        self
    }

    /// Forgets the write, so that the model can serve another run.
    pub fn forget(&self) {
        self.written.take();
    }

    /// Returns the pull request at this time, and whether the write had landed.
    pub fn at(&self, now: u64) -> (Pull, bool) {
        let mut pull = self.first.clone();
        let mut landed = false;
        let written = self.written.borrow().clone();
        let mut due = written.filter(|(at, ..)| *at <= now);
        let mut changes: Vec<_> = self.changes.iter().filter(|(at, _)| *at <= now).collect();
        changes.sort_by_key(|(at, _)| *at);
        let mut land = |pull: &mut Pull, write: &Write, trusted| {
            if self.judge(pull, write, trusted).is_ok() {
                landed = true;
                write.apply(pull);
            }
        };
        for (at, change) in changes {
            if let Some((_, write, trusted)) = due.take_if(|(landing, ..)| *landing < *at) {
                land(&mut pull, &write, trusted);
            }
            change(&mut pull);
        }
        if let Some((_, write, trusted)) = due {
            land(&mut pull, &write, trusted);
        }
        (pull, landed)
    }

    /// Decides whether GitHub would do the write, or with what answer it refuses.
    fn judge(&self, pull: &Pull, write: &Write, trusted: bool) -> Result<(), (u16, &'static str)> {
        if let Some(refusal) = self.refusal {
            return Err(refusal);
        }
        let refuse = |status, message| Err((status, message));
        let touches = |file: &Value| {
            let inside = |name| {
                file[name]
                    .as_str()
                    .is_some_and(|path| path.starts_with(".github/workflows/"))
            };
            inside("filename") || inside("previous_filename")
        };
        let gone = !pull.open || pull.merged.is_some();
        match write {
            Write::Merge { .. } if gone => refuse(405, "Pull Request is not mergeable"),
            Write::Merge { sha } if sha != pull.head => refuse(
                409,
                "Head branch was modified. Review and try the merge again.",
            ),
            Write::Merge { .. } if !trusted && pull.files.iter().any(touches) => {
                refuse(403, WORKFLOW_REFUSAL)
            }
            Write::Merge { .. } if pull.draft => refuse(405, "Pull Request is still a draft"),
            Write::Merge { .. } if pull.mergeable == Some(false) => {
                refuse(405, "Pull Request is not mergeable")
            }
            Write::Merge { .. } if pull.mergeable_state == "blocked" => {
                refuse(405, "At least 1 approving review is required")
            }
            Write::Update { .. } if gone => refuse(422, "Validation Failed"),
            Write::Update { sha } if sha != pull.head => {
                refuse(422, "expected head sha didn’t match current head ref.")
            }
            Write::Update { .. } if pull.contains == pull.tip => {
                refuse(422, "There are no new commits on the base branch.")
            }
            Write::Update { .. } if pull.mergeable == Some(false) => {
                refuse(422, "merge conflict between base and head")
            }
            Write::Enable { .. } if gone => refuse(200, "Pull request is closed"),
            Write::Enable { sha, .. } if sha != pull.head => {
                refuse(200, "Head sha didn't match expected head oid")
            }
            Write::Enable { .. } if pull.auto.is_some() => {
                refuse(200, "Auto merge is already enabled")
            }
            Write::Enable { .. } if pull.mergeable_state == "clean" => {
                refuse(200, "Pull request Pull request is in clean status")
            }
            Write::Disable if gone || pull.auto.is_none() => {
                refuse(200, "Can't disable auto-merge for this pull request")
            }
            _ => Ok(()),
        }
    }

    fn write(&self, write: Write, now: u64, trusted: bool) -> Plan {
        let delay = match (&write, self.reply) {
            (_, Reply::LostBefore) => return Plan::Lost { received: false },
            (_, Reply::LostAfter(delay)) => Some(delay),
            (Write::Update { .. }, _) => self.update_after,
            _ => Some(0),
        };
        let judged = self.judge(&self.at(now).0, &write, trusted);
        let success = write.success();
        if let Some(delay) = delay {
            *self.written.borrow_mut() = Some((now + delay, write.clone(), trusted));
        }
        match (self.reply, judged) {
            (Reply::LostAfter(_), _) => Plan::Lost { received: true },
            (Reply::BadGateway, _) => Plan::Answer(json_response(502, vec![], &Value::Null)),
            (_, Ok(())) => Plan::Answer(success),
            (_, Err((200, message))) => {
                let name = match write {
                    Write::Enable { .. } => "enablePullRequestAutoMerge",
                    _ => "disablePullRequestAutoMerge",
                };
                let body = json!({"data":{name:null},
                    "errors":[{"type":"UNPROCESSABLE", "message":message}]});
                Plan::Answer(json_response(200, vec![], &body))
            }
            (_, Err((status, message))) => {
                Plan::Answer(json_response(status, vec![], &json!({ "message":message })))
            }
        }
    }

    fn answer(&self, wire: &WireRequest, now: u64, trusted: bool) -> Plan {
        if wire.method() != "GET" {
            return self.write(Write::read(wire), now, trusted);
        }
        let (pull, _) = self.at(now);
        let path = wire
            .url()
            .strip_prefix(API)
            .and_then(|path| path.strip_prefix("/repos/octo/widgets"))
            .expect("the repository");
        Plan::Answer(if path.is_empty() {
            json_response(200, vec![], &self.settings)
        } else if path.starts_with("/rules/branches/main?") {
            page(&self.rules, path)
        } else if path.starts_with("/pulls/3/files?") {
            page(&pull.files, path)
        } else if let Some(range) = path.strip_prefix("/compare/") {
            assert_eq!(range.split_once('?').unwrap().1, "per_page=1&page=2");
            compare(&pull, range.split_once('?').unwrap().0)
        } else {
            assert_eq!(path, "/pulls/3");
            json_response(200, vec![], &pull.body())
        })
    }

    /// Serves this model, with delays that depend on the seed.
    pub fn serve(&self, seed: u64) -> SimGithub {
        SimGithub::modeled(|logins: SeenLogins| {
            let network = Network::default();
            // More than any run here needs. A route serves one call.
            for index in 0..60u64 {
                let hub = self.clone();
                let logins = logins.clone();
                let seen = Rc::new(RefCell::new(None));
                let keep = seen.clone();
                let mixed = (seed + 1).wrapping_mul(index + 7).wrapping_mul(0x9E37_79B9);
                network.push(
                    Route::responding(
                        move |wire| keep.borrow_mut().replace(wire.clone()).is_none(),
                        move |_, now| {
                            let wire = seen.borrow_mut().take().expect("the matched call");
                            let trusted = logins.borrow().last().is_some_and(|login| {
                                login
                                    .permissions
                                    .iter()
                                    .any(|entry| entry == (Permission::WORKFLOWS, Level::Write))
                            });
                            hub.answer(&wire, now.0, trusted)
                        },
                    )
                    .after_ms(1 + (mixed >> 8) % LATENCY),
                );
            }
            network
        })
    }
}

impl Write {
    fn read(wire: &WireRequest) -> Self {
        let body: Value = serde_json::from_slice(wire.body()).expect("a JSON body");
        let text = |value: &Value| value.as_str().expect("text").to_owned();
        let url = wire.url();
        if url.ends_with("/pulls/3/merge") {
            Self::Merge {
                sha: text(&body["sha"]),
            }
        } else if url.ends_with("/pulls/3/update-branch") {
            Self::Update {
                sha: text(&body["expected_head_sha"]),
            }
        } else if body["query"]
            .as_str()
            .expect("a query")
            .contains("enablePullRequestAutoMerge")
        {
            let input = &body["variables"]["input"];
            assert_eq!(input["pullRequestId"], "PR_3");
            Self::Enable {
                sha: text(&input["expectedHeadOid"]),
                method: text(&input["mergeMethod"]),
            }
        } else {
            assert_eq!(body["variables"], json!({"id":"PR_3"}));
            Self::Disable
        }
    }

    fn apply(&self, pull: &mut Pull) {
        match self {
            Self::Merge { .. } => {
                pull.open = false;
                pull.merged = Some(OURS);
            }
            Self::Update { .. } => {
                pull.head = OURS;
                pull.contains = pull.tip;
            }
            Self::Enable { method, .. } => pull.auto = Some(method.to_lowercase()),
            Self::Disable => pull.auto = None,
        }
    }

    fn success(&self) -> WireResponse {
        let (status, body) = match self {
            Self::Merge { .. } => (
                200,
                json!({"sha":OURS, "merged":true, "message":"Pull Request successfully merged"}),
            ),
            Self::Update { .. } => (202, json!({"message":"Updating pull request branch."})),
            Self::Enable { method, .. } => (
                200,
                json!({"data":{"enablePullRequestAutoMerge":{"pullRequest":{
                    "id":"PR_3", "autoMergeRequest":{"mergeMethod":method}}}}}),
            ),
            Self::Disable => (
                200,
                json!({"data":{"disablePullRequestAutoMerge":{"pullRequest":{
                    "id":"PR_3", "autoMergeRequest":null}}}}),
            ),
        };
        json_response(status, vec![], &body)
    }
}

impl Pull {
    /// Moves the head, which GitHub stops following once the pull request is merged.
    pub fn push(&mut self, sha: &'static str) {
        if self.merged.is_none() {
            self.head = sha;
        }
    }

    fn body(&self) -> Value {
        let auto = self.auto.as_ref();
        json!({"number":3, "node_id":"PR_3", "draft":self.draft,
            "state":if self.open { "open" } else { "closed" }, "merged":self.merged.is_some(),
            // Before a merge this is a test merge, which must not be taken for one.
            "merge_commit_sha":self.merged.unwrap_or("test-merge"),
            "mergeable":self.mergeable, "mergeable_state":self.mergeable_state,
            "head":{"ref":"change", "sha":self.head},
            "base":{"ref":self.base, "sha":format!("base{}", self.tip)},
            "changed_files":self.counted.unwrap_or(self.files.len()),
            "auto_merge":auto.map(|method| json!({"merge_method":method}))})
    }
}

fn compare(pull: &Pull, range: &str) -> WireResponse {
    let (base, head) = range.split_once("...").expect("two commits");
    let tip = match base.strip_prefix("base") {
        Some(number) => number.parse().expect("a base commit"),
        None => {
            assert_eq!(base, pull.base);
            pull.tip
        }
    };
    // Only the current head's history is known here.
    let contains = if head == pull.head { pull.contains } else { 1 };
    json_response(
        200,
        vec![],
        &json!({"base_commit":{"sha":format!("base{tip}")},
            "behind_by":tip.saturating_sub(contains)}),
    )
}

fn page(items: &[Value], path: &str) -> WireResponse {
    let (_, page) = path.rsplit_once("per_page=100&page=").expect("a page");
    let page: usize = page.parse().expect("a page number");
    let mut headers = Vec::new();
    if items.len() > page * 100 {
        headers.push(Header::new(
            "link",
            "<https://github.example/>; rel=\"next\"",
        ));
    }
    let items: Vec<_> = items.iter().skip((page - 1) * 100).take(100).collect();
    json_response(200, headers, &json!(items))
}
