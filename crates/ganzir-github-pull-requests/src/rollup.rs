//! Page through every app's check runs on a commit with one GraphQL query.

use alloc::{collections::BTreeSet, string::String, vec::Vec};
use ganzir_github::{Failure, HttpAnswer, HttpCall, Repository};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{
    Listed, PAGE_SIZE,
    check_state::{CheckState, StateCount, tally},
    checks::{MOST_PAGES, ReadChecksRefusal},
};

/// GitHub's summary of every app's check runs and commit statuses on a commit.
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rollup {
    /// GitHub's one state for the check runs and commit statuses together.
    ///
    /// It counts the check runs of superseded workflow runs too.
    pub state: CheckState,
    /// How many check runs are in each state, whether listed or not.
    pub counts: Vec<StateCount>,
    /// The check runs themselves.
    ///
    /// [Listed::more] is also true when GitHub conceals one from the token.
    pub check_runs: Listed<CheckRun>,
}

impl Rollup {
    /// Returns whether the listed check runs are exactly the ones GitHub counts.
    pub(crate) fn is_accounted_for(&self) -> bool {
        let mut ids = BTreeSet::new();
        let runs = &self.check_runs.items;
        runs.iter().all(|run| ids.insert(&run.node_id))
            && tally(runs.iter().map(|run| (run.state.clone(), 1)))
                == tally(
                    self.counts
                        .iter()
                        .map(|StateCount { state, count }| (state.clone(), *count)),
                )
    }
}

/// One app's check run, which for GitHub Actions is a job.
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckRun {
    /// GitHub's node ID, unique among check runs.
    pub node_id: String,
    /// The check run's name, which other check runs can share.
    pub name: String,
    /// Where it has got to.
    pub state: CheckState,
    /// The check suite that ties it to a workflow run, for GitHub Actions only.
    pub suite: Option<ActionsSuite>,
    /// The GitHub App that posted the run, if GitHub identified it.
    pub app: Option<CheckApp>,
}

/// The GitHub App that posted a check run.
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct CheckApp {
    /// The numeric App ID if GitHub supplied it.
    ///
    /// It shares a namespace with GitHub's REST App ID.
    ///
    /// Compare by ID. Slugs can be renamed and reused.
    #[serde(rename(deserialize = "databaseId"))]
    pub id: Option<u64>,
    /// The App's slug at the time of the read, for display.
    pub slug: String,
}

/// The check suite that holds one workflow run's check runs.
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActionsSuite {
    /// The [WorkflowRun::id](crate::WorkflowRun::id) it belongs to.
    pub workflow_run: u64,
    /// Where the suite as a whole has got to.
    pub state: CheckState,
}

const QUERY: &str = "query($owner: String!, $name: String!, $sha: GitObjectID!, $after: String) { \
repository(owner: $owner, name: $name) { object(oid: $sha) { ... on Commit { \
statusCheckRollup { state contexts(first: 100, after: $after) { \
checkRunCount checkRunCountsByState { state count } pageInfo { hasNextPage endCursor } \
nodes { __typename ... on CheckRun { id name status conclusion \
checkSuite { app { databaseId slug } status conclusion workflowRun { databaseId } } } } } } } } } }";

// An error inside this path concerns one check run. The counts still include it.
const NODES: [&str; 5] = [
    "repository",
    "object",
    "statusCheckRollup",
    "contexts",
    "nodes",
];

#[derive(Deserialize)]
struct RawRollup {
    state: String,
    contexts: RawContexts,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawContexts {
    check_run_count: u64,
    check_run_counts_by_state: Option<Vec<RawCount>>,
    page_info: RawPageInfo,
    nodes: Option<Vec<Value>>,
}

#[derive(Deserialize)]
struct RawCount {
    state: String,
    count: u64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawPageInfo {
    has_next_page: bool,
    end_cursor: Option<String>,
}

#[derive(Deserialize)]
struct RawCheckRun {
    id: String,
    name: String,
    status: String,
    conclusion: Option<String>,
    #[serde(rename = "checkSuite")]
    suite: Option<Value>,
}

/// Working data for the paged rollup.
pub struct RollupPages {
    found: Option<Rollup>,
    pages: usize,
}

/// What a page of the rollup leads to.
pub(crate) enum RollupStep {
    Next(HttpCall),
    /// The whole rollup, or None when GitHub has none for the commit.
    Done(Option<Rollup>),
    Failed(Failure<ReadChecksRefusal>),
}

impl RollupPages {
    pub(crate) fn new() -> Self {
        Self {
            found: None,
            pages: 0,
        }
    }

    pub(crate) fn query(repo: &Repository, sha: &str, after: Option<&str>) -> HttpCall {
        HttpCall::post(
            "/graphql",
            json!({ "query": QUERY, "variables":
                { "owner": repo.owner, "name": repo.name, "sha": sha, "after": after } }),
        )
    }

    pub(crate) fn collect(
        &mut self,
        repo: &Repository,
        sha: &str,
        answer: &HttpAnswer,
    ) -> RollupStep {
        const SHIFTED: Failure<ReadChecksRefusal> = Failure::Operation(ReadChecksRefusal::Shifted);
        let page = match read_page(answer) {
            Ok(page) => page,
            Err(failure) => return RollupStep::Failed(failure),
        };
        self.pages = self.pages.saturating_add(1);
        let Some((page, next)) = page else {
            return match self.found {
                None => RollupStep::Done(None),
                Some(_) => RollupStep::Failed(SHIFTED),
            };
        };
        let mut rollup = match self.found.take() {
            None => page,
            Some(mut before) => {
                if before.state != page.state || before.counts != page.counts {
                    return RollupStep::Failed(SHIFTED);
                }
                before.check_runs.items.extend(page.check_runs.items);
                before.check_runs.more |= page.check_runs.more;
                before
            }
        };
        if let Some(after) = next {
            if self.pages < MOST_PAGES {
                self.found = Some(rollup);
                return RollupStep::Next(Self::query(repo, sha, Some(&after)));
            }
            rollup.check_runs.more = true;
        }
        if rollup.check_runs.more || rollup.is_accounted_for() {
            RollupStep::Done(Some(rollup))
        } else {
            RollupStep::Failed(SHIFTED)
        }
    }
}

type Page = Option<(Rollup, Option<String>)>;

/// Reads one page and the cursor of the next.
fn read_page(answer: &HttpAnswer) -> Result<Page, Failure<ReadChecksRefusal>> {
    let errors = match answer.body.get("errors") {
        None | Some(Value::Null) => &[],
        Some(Value::Array(errors)) => errors.as_slice(),
        Some(_) => return Err(Failure::InvalidAnswer),
    };
    if let Some(error) = errors.iter().find(|error| !is_concealed_node(error)) {
        return Err(match error.get("type").and_then(Value::as_str) {
            Some("FORBIDDEN") => Failure::AccessDenied,
            Some("NOT_FOUND") => Failure::NotFound,
            Some("RATE_LIMITED") => Failure::RateLimited {
                retry_at: answer.retry_at,
            },
            _ => Failure::Unavailable,
        });
    }
    // A commit can be missing for a moment after a push, so its absence isn't NotFound.
    let rollup = answer
        .body
        .pointer("/data/repository/object/statusCheckRollup")
        .ok_or(Failure::InvalidAnswer)?;
    if rollup.is_null() {
        return Ok(None);
    }
    let RawRollup { state, contexts } =
        RawRollup::deserialize(rollup).map_err(|_| Failure::InvalidAnswer)?;
    let counts = match contexts.check_run_counts_by_state {
        Some(counts) => counts,
        None if contexts.check_run_count == 0 => Vec::new(),
        None => return Err(Failure::InvalidAnswer),
    };
    let next = match contexts.page_info {
        RawPageInfo {
            has_next_page: false,
            ..
        } => None,
        RawPageInfo { end_cursor, .. } => Some(end_cursor.ok_or(Failure::InvalidAnswer)?),
    };
    let nodes = contexts.nodes.unwrap_or_default();
    if nodes.len() > PAGE_SIZE {
        return Err(Failure::InvalidAnswer);
    }
    let mut check_runs = Listed {
        items: Vec::new(),
        more: false,
    };
    for node in &nodes {
        // Statuses are read in full from their own endpoint.
        if node.get("__typename").and_then(Value::as_str) == Some("StatusContext") {
            continue;
        }
        match read_check_run(node) {
            Some(run) => check_runs.items.push(run),
            None => check_runs.more = true,
        }
    }
    let rollup = Rollup {
        state: CheckState::counted(&state),
        counts: tally(
            counts
                .iter()
                .map(|RawCount { state, count }| (CheckState::counted(state), *count)),
        ),
        check_runs,
    };
    Ok(Some((rollup, next)))
}

fn read_check_run(node: &Value) -> Option<CheckRun> {
    let raw = RawCheckRun::deserialize(node).ok()?;
    // Without a readable suite nothing ties the check run to a workflow run.
    let app = raw
        .suite
        .as_ref()
        .and_then(|suite| CheckApp::deserialize(suite.get("app")?).ok());
    let suite = raw.suite.and_then(|suite| {
        Some(ActionsSuite {
            workflow_run: suite.pointer("/workflowRun/databaseId")?.as_u64()?,
            state: CheckState::of_run(
                suite.get("status")?.as_str()?,
                suite.get("conclusion").and_then(Value::as_str),
            ),
        })
    });
    Some(CheckRun {
        state: CheckState::of_check_run(&raw.status, raw.conclusion.as_deref()),
        node_id: raw.id,
        name: raw.name,
        suite,
        app,
    })
}

/// Returns whether an error only hides one check run, or something inside it.
fn is_concealed_node(error: &Value) -> bool {
    let path = error.get("path").and_then(Value::as_array);
    error.get("type").and_then(Value::as_str) == Some("FORBIDDEN")
        && path.is_some_and(|path| {
            let names: Vec<_> = path.iter().filter_map(Value::as_str).collect();
            names.starts_with(&NODES)
        })
}
