//! Read every check on a pull request's head as one consistent account.

use alloc::{boxed::Box, collections::BTreeSet, format, string::String, vec::Vec};
use ganzir_github::{
    Failure, HttpAnswer, HttpCall, Level, Operation, Permission, Permissions, Read, Repository,
    Step, permissions,
};
use serde::Deserialize;

use crate::{
    Account, Branch, Listed, PAGE_SIZE,
    check_state::CheckState,
    encode, get_pull,
    list::{Entry, Paged, Pages},
    read_json, repo_path,
    rollup::{Rollup, RollupPages, RollupStep},
    start_at,
};

/// How many pages of each list are read: GitHub gives at most 1,000 workflow runs for a commit.
pub(crate) const MOST_PAGES: usize = 10;
const MOST: usize = MOST_PAGES * PAGE_SIZE;

/// Whether a pull request is open, closed or merged.
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PullState {
    /// It is open, as a draft or not.
    Open,
    /// It was closed without being merged.
    Closed,
    /// It was merged, which also closed it.
    Merged,
}

/// The parts of a pull request that decide whether its checks still matter.
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckedPull {
    /// The pull request's number in its base repository.
    pub number: u64,
    /// Whether it is open, closed or merged.
    pub state: PullState,
    /// Whether it is a draft.
    pub draft: bool,
    /// The source branch.
    pub head: Branch,
    /// The destination branch.
    pub base: Branch,
}

#[derive(Deserialize)]
struct RawPull {
    number: u64,
    state: String,
    draft: bool,
    merged: bool,
    head: Branch,
    base: Branch,
}

/// One run of a GitHub Actions workflow on a commit.
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(from = "RawRun")]
pub struct WorkflowRun {
    /// GitHub's identifier for the run, which its attempts share.
    pub id: u64,
    /// The workflow it is a run of.
    pub workflow_id: u64,
    /// The workflow's name, if GitHub gave one.
    pub name: Option<String>,
    /// The event that started it, such as `push` or `pull_request`.
    pub event: String,
    /// Its place among the workflow's runs. A later run has a higher number.
    pub run_number: u64,
    /// Which attempt this is. Running it again raises this number only.
    pub run_attempt: u64,
    /// Where it has got to.
    pub state: CheckState,
}

#[derive(Deserialize)]
struct RawRun {
    id: u64,
    workflow_id: u64,
    name: Option<String>,
    event: String,
    run_number: u64,
    #[serde(default = "first_attempt")]
    run_attempt: u64,
    status: String,
    conclusion: Option<String>,
}

fn first_attempt() -> u64 {
    1
}

impl From<RawRun> for WorkflowRun {
    fn from(raw: RawRun) -> Self {
        Self {
            id: raw.id,
            workflow_id: raw.workflow_id,
            name: raw.name,
            event: raw.event,
            run_number: raw.run_number,
            run_attempt: raw.run_attempt,
            state: CheckState::of_run(&raw.status, raw.conclusion.as_deref()),
        }
    }
}

impl Entry for WorkflowRun {
    type Id = u64;

    fn id(&self) -> u64 {
        self.id
    }

    fn page(answer: &HttpAnswer) -> Option<Vec<Self>> {
        Vec::deserialize(answer.body.get("workflow_runs")?).ok()
    }
}

/// A commit status submitted under one context.
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(from = "RawStatus")]
pub struct CommitStatus {
    /// The case-insensitive name that tells the commit's statuses apart.
    pub context: String,
    /// Where it has got to.
    pub state: CheckState,
    /// The account that submitted the status, if GitHub identified it.
    pub creator: Option<StatusCreator>,
}

/// The GitHub account that submitted a commit status.
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct StatusCreator {
    /// The creator's account ID and display login.
    ///
    /// Compare by ID. Logins can be renamed and reused. A bot account ID
    /// belongs to the account namespace, separate from the GitHub App ID.
    #[serde(flatten)]
    pub account: Account,
    /// GitHub's account type, such as `Bot` for an App's bot or `User` for a person.
    #[serde(rename = "type")]
    pub account_type: Option<String>,
}

#[derive(Deserialize)]
struct RawStatus {
    context: String,
    state: String,
    creator: Option<StatusCreator>,
}

impl From<RawStatus> for CommitStatus {
    fn from(raw: RawStatus) -> Self {
        Self {
            state: CheckState::of_status(&raw.state),
            context: raw.context,
            creator: raw.creator,
        }
    }
}

#[derive(Deserialize)]
struct StatusEntry {
    id: u64,
    #[serde(flatten)]
    status: CommitStatus,
}

impl Entry for StatusEntry {
    type Id = u64;

    fn id(&self) -> u64 {
        self.id
    }
}

fn latest_statuses(listed: Listed<StatusEntry>) -> Listed<CommitStatus> {
    let mut seen = BTreeSet::new();
    let items = listed
        .items
        .into_iter()
        .map(|entry| entry.status)
        .filter(|status| {
            let account = status.creator.as_ref().map(|creator| creator.account.id);
            seen.insert((status.context.to_lowercase(), account))
        })
        .collect();
    Listed {
        items,
        more: listed.more,
    }
}

/// Everything GitHub knew about the checks on a pull request's head.
///
/// Each list says in [Listed::more] whether GitHub holds more than was read.
/// [Checks::incomplete] answers that for all of them.
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Checks {
    /// The base repository.
    pub repo: Repository,
    /// The pull request, read after the checks. They belong to its head.
    pub pull: CheckedPull,
    /// Every run of every GitHub Actions workflow, earlier runs included.
    pub workflow_runs: Listed<WorkflowRun>,
    /// Every app's check runs, or None if GitHub has no rollup for the commit.
    pub rollup: Option<Rollup>,
    /// The latest status per context and creator, newest first.
    /// Entries with an unidentified creator share one slot per context.
    pub statuses: Listed<CommitStatus>,
}

/// Names the lists that don't hold everything GitHub has.
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Incomplete {
    /// There are more workflow runs than were read.
    pub workflow_runs: bool,
    /// There are check runs that were not read, or that GitHub conceals.
    pub check_runs: bool,
    /// There are more commit statuses than were read.
    pub statuses: bool,
}

impl Checks {
    /// Returns which lists are incomplete, or None if every check was read.
    ///
    /// The check runs also count as incomplete when they don't match
    /// [Rollup::counts] state for state.
    pub fn incomplete(&self) -> Option<Incomplete> {
        let incomplete = Incomplete {
            workflow_runs: self.workflow_runs.more,
            check_runs: self
                .rollup
                .as_ref()
                .is_some_and(|rollup| rollup.check_runs.more || !rollup.is_accounted_for()),
            statuses: self.statuses.more,
        };
        (incomplete.workflow_runs || incomplete.check_runs || incomplete.statuses)
            .then_some(incomplete)
    }
}

/// Explains why the checks could not be read as one consistent account.
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReadChecksRefusal {
    /// The pull request's head changed during the read.
    HeadMoved {
        /// The commit whose checks were being read.
        from: String,
        /// The pull request as it stood after the move.
        pull: Box<CheckedPull>,
    },
    /// A list changed between its pages, so a check could be missing.
    ///
    /// Sending the Request again reads everything afresh.
    Shifted,
}

/// Reads all checks on the head a pull request has now.
///
/// The read never judges. An application applies a [Rule](crate::Rule) to the
/// [Checks], or sends [ChecksAwaited](crate::ChecksAwaited) to have that done
/// until the checks settle.
///
/// The head is read before and after the checks, and a head that moved answers
/// [ReadChecksRefusal::HeadMoved]. One that moved and returned in between can't
/// be detected, but the checks still belong to the commit named. GitHub gives
/// at most 1,000 workflow runs for a commit, and this operation reads at most
/// 1,000 of each kind of check. Each commit status submission counts
/// toward the limit, even when an account submits the same context twice.
///
/// A check that its app hasn't created yet is invisible to this read.
///
/// It sends at least five calls, with more for additional pages and to
/// confirm earlier pages of commit statuses, all within the Request deadline.
/// A page of workflow runs can exceed the HTTP adapter's default size limit, which answers
/// [TooLarge](ganzir_github::Failure::TooLarge).
///
/// # Examples
///
/// ```
/// use ganzir_github::{Access, Repository};
/// use ganzir_github_pull_requests::ReadChecks;
///
/// let repo = Repository { owner: "octo".into(), name: "widgets".into() };
/// let request = Access::full().request(ReadChecks { repo, number: 42 })?;
/// # let _ = request;
/// # Ok::<(), ganzir_github::AccessError>(())
/// ```
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadChecks {
    /// The base repository.
    pub repo: Repository,
    /// The pull request number.
    pub number: u64,
}

/// A paged list whose body also says how many items there are.
pub struct Counted<T: Entry> {
    pages: Pages<T>,
    total: Option<usize>,
}

#[derive(Deserialize)]
struct Total {
    total_count: usize,
}

impl<T: Entry> Counted<T> {
    fn new(path: String) -> Self {
        Self {
            pages: Pages::new(path, MOST),
            total: None,
        }
    }

    fn collect(&mut self, answer: &HttpAnswer) -> Paged<T> {
        let Some(Total { total_count: total }) = read_json(answer) else {
            return Paged::Invalid;
        };
        if self
            .total
            .replace(total)
            .is_some_and(|before| before != total)
        {
            return Paged::Shifted;
        }
        match self.pages.collect(answer) {
            Paged::Done(mut listed) => {
                // GitHub ends a list at its cap without saying that it continues.
                listed.more |= total > MOST;
                if listed.more || listed.items.len() == total {
                    Paged::Done(listed)
                } else {
                    Paged::Shifted
                }
            }
            paged => paged,
        }
    }
}

// The order of the reads is what makes the account safe without a snapshot:
//
// - Workflow runs come before check runs. A run created in between isn't known,
//   so it can't make another one superseded, and its check runs are judged as
//   they are. A run started again in between reads as unfinished in its suite.
// - Commit statuses come after the rollup. A status that fails after the
//   rollup's one state was read is still seen, and judged by itself.
// - The pull request comes first, to name the commit, and last, to confirm it.
enum Phase {
    Pull,
    Runs(CheckedPull, Counted<WorkflowRun>),
    Rollup(CheckedPull, Listed<WorkflowRun>, RollupPages),
    Statuses(
        CheckedPull,
        Listed<WorkflowRun>,
        Option<Rollup>,
        Pages<StatusEntry>,
    ),
    Confirm(Checks),
}

/// Working data for a read of the checks.
pub struct Reading(Phase);

// GraphQL reaches the check runs through the commit, which needs Contents.
const READ_CHECKS: Permissions = permissions![
    (Permission::ACTIONS, Level::Read),
    (Permission::CHECKS, Level::Read),
    (Permission::CONTENTS, Level::Read),
    (Permission::PULL_REQUESTS, Level::Read),
    (Permission::STATUSES, Level::Read),
];

impl Operation for ReadChecks {
    const REQUEST_NAME: &'static str = "github-read-checks";
    const RESPONSE_NAME: &'static str = "github-checks-read";
    const PERMISSION_SETS: &'static [Permissions] = &[READ_CHECKS];
    type Mode = Read;
    type Output = Checks;
    type Refusal = ReadChecksRefusal;
    type State = Reading;

    fn repository(&self) -> &Repository {
        &self.repo
    }

    fn permissions(&self) -> Permissions {
        READ_CHECKS
    }

    fn start(&self) -> (Reading, Step<Self>) {
        (Reading(Phase::Pull), start_at(&self.repo, self.pull()))
    }

    fn advance(&self, state: &mut Reading, answer: &HttpAnswer) -> Step<Self> {
        match self.take(core::mem::replace(&mut state.0, Phase::Pull), answer) {
            Ok((phase, call)) => {
                state.0 = phase;
                Step::Read(call)
            }
            Err(Ended::Read(checks)) => Step::Complete(*checks),
            Err(Ended::Failed(failure)) => Step::Fail(failure),
        }
    }
}

enum Ended {
    Read(Box<Checks>),
    Failed(Failure<ReadChecksRefusal>),
}

impl From<Failure<ReadChecksRefusal>> for Ended {
    fn from(failure: Failure<ReadChecksRefusal>) -> Self {
        Self::Failed(failure)
    }
}

/// Splits off the two ways a page ends the whole read.
fn going<T>(paged: Paged<T>) -> Result<Result<HttpCall, Listed<T>>, Ended> {
    match paged {
        Paged::Next(call) => Ok(Ok(call)),
        Paged::Done(listed) => Ok(Err(listed)),
        Paged::Shifted => Err(Failure::Operation(ReadChecksRefusal::Shifted).into()),
        Paged::Invalid => Err(Failure::InvalidAnswer.into()),
    }
}

impl ReadChecks {
    fn pull(&self) -> HttpCall {
        get_pull(&self.repo, self.number)
    }

    fn take(&self, phase: Phase, answer: &HttpAnswer) -> Result<(Phase, HttpCall), Ended> {
        match phase {
            Phase::Pull => {
                let pull = self.read_pull(answer)?;
                let runs = Counted::new(format!(
                    "{}/actions/runs?head_sha={}",
                    repo_path(&self.repo),
                    encode(&pull.head.sha)
                ));
                let call = runs.pages.first();
                Ok((Phase::Runs(pull, runs), call))
            }
            Phase::Runs(pull, mut pages) => match going(pages.collect(answer))? {
                Ok(call) => Ok((Phase::Runs(pull, pages), call)),
                Err(runs) => {
                    let call = RollupPages::query(&self.repo, &pull.head.sha, None);
                    Ok((Phase::Rollup(pull, runs, RollupPages::new()), call))
                }
            },
            Phase::Rollup(pull, runs, mut pages) => {
                match pages.collect(&self.repo, &pull.head.sha, answer) {
                    RollupStep::Next(call) => Ok((Phase::Rollup(pull, runs, pages), call)),
                    RollupStep::Done(rollup) => {
                        let statuses = Pages::new(
                            format!(
                                "{}/commits/{}/statuses",
                                repo_path(&self.repo),
                                encode(&pull.head.sha)
                            ),
                            MOST,
                        );
                        let call = statuses.first();
                        Ok((Phase::Statuses(pull, runs, rollup, statuses), call))
                    }
                    RollupStep::Failed(failure) => Err(failure.into()),
                }
            }
            Phase::Statuses(pull, workflow_runs, rollup, mut pages) => {
                match going(pages.collect_checked(answer))? {
                    Ok(call) => Ok((Phase::Statuses(pull, workflow_runs, rollup, pages), call)),
                    Err(statuses) => {
                        let checks = Checks {
                            repo: self.repo.clone(),
                            pull,
                            workflow_runs,
                            rollup,
                            statuses: latest_statuses(statuses),
                        };
                        Ok((Phase::Confirm(checks), self.pull()))
                    }
                }
            }
            Phase::Confirm(mut checks) => {
                let pull = self.read_pull(answer)?;
                let before = core::mem::replace(&mut checks.pull, pull);
                Err(if before.head.sha == checks.pull.head.sha {
                    Ended::Read(Box::new(checks))
                } else {
                    Ended::Failed(Failure::Operation(ReadChecksRefusal::HeadMoved {
                        from: before.head.sha,
                        pull: Box::new(checks.pull),
                    }))
                })
            }
        }
    }

    fn read_pull(&self, answer: &HttpAnswer) -> Result<CheckedPull, Ended> {
        let raw = read_json::<RawPull>(answer)
            .filter(|pull| pull.number == self.number && !pull.head.sha.is_empty())
            .ok_or(Failure::InvalidAnswer)?;
        let state = match raw.state.as_str() {
            _ if raw.merged => PullState::Merged,
            "open" => PullState::Open,
            _ => PullState::Closed,
        };
        Ok(CheckedPull {
            number: raw.number,
            state,
            draft: raw.draft,
            head: raw.head,
            base: raw.base,
        })
    }
}
