//! Read what decides whether and how a pull request can merge, before the write.

use alloc::{format, string::String, vec::Vec};
use ganzir_github::{Failure, HttpAnswer, HttpCall, Operation, Repository, Step};
use serde::{Deserialize, Deserializer};

use crate::{
    Branch, ChangedFile, MAX_PAGES, MergeMethod, WorkflowChanges, encode,
    files::{FilePages, Pin, Shortfall},
    get_pull,
    methods::{BranchRule, MergeFlags},
    page_path, read_json, repo_path, start_at,
    workflows::workflow_files,
};

/// A pull request with the fields that decide whether it can merge.
#[derive(Deserialize)]
pub(crate) struct Candidate {
    number: u64,
    pub(crate) node_id: String,
    state: String,
    pub(crate) draft: bool,
    pub(crate) merged: bool,
    pub(crate) merge_commit_sha: Option<String>,
    mergeable: Option<bool>,
    mergeable_state: Option<String>,
    pub(crate) head: Branch,
    pub(crate) base: Branch,
    /// None if the answer doesn't say, and Some(None) if auto-merge is off.
    #[serde(default, deserialize_with = "stated")]
    pub(crate) auto_merge: Option<Option<AutoMerge>>,
}

/// GitHub's record that auto-merge is on.
#[derive(Deserialize)]
pub(crate) struct AutoMerge {
    pub(crate) merge_method: MergeMethod,
}

fn stated<'de, D: Deserializer<'de>>(value: D) -> Result<Option<Option<AutoMerge>>, D::Error> {
    Option::deserialize(value).map(Some)
}

impl Candidate {
    pub(crate) fn read(answer: &HttpAnswer, number: u64) -> Option<Self> {
        read_json::<Self>(answer).filter(|pull| pull.number == number && !pull.node_id.is_empty())
    }

    pub(crate) fn is_open(&self) -> bool {
        self.state == "open" && !self.merged
    }

    pub(crate) fn conflicts(&self) -> bool {
        self.mergeable == Some(false)
    }

    /// Reports whether reviews, checks or an out-of-date branch hold the merge back.
    pub(crate) fn is_held_back(&self) -> bool {
        matches!(self.mergeable_state.as_deref(), Some("blocked" | "behind"))
    }

    /// Reports whether nothing is left for auto-merge to wait for.
    pub(crate) fn is_ready(&self) -> bool {
        matches!(
            self.mergeable_state.as_deref(),
            Some("clean" | "unstable" | "has_hooks")
        )
    }
}

/// What the reads found in the way of the merge.
pub(crate) enum Obstacle {
    BaseChanged,
    MergeQueueRequired,
    NoMethodAllowed { allowed: Vec<MergeMethod> },
    ChangesWorkflows { files: Vec<ChangedFile> },
    WorkflowChangesUnknown,
}

/// An operation that leads to a merge, now or later.
pub(crate) trait Merges: Operation {
    fn number(&self) -> u64;
    fn methods(&self) -> &[MergeMethod];
    fn workflow_changes(&self) -> WorkflowChanges;
    /// Refuses on account of the pull request's own state.
    fn check(&self, pull: &Candidate) -> Result<(), Failure<Self::Refusal>>;
    /// Refuses on account of the repository's auto-merge setting, if GitHub showed it.
    fn check_auto_merge_setting(_allowed: Option<bool>) -> Result<(), Failure<Self::Refusal>> {
        Ok(())
    }
    fn refusal(obstacle: Obstacle) -> Self::Refusal;
}

enum Phase {
    Look,
    Repository,
    Rules(u32),
    Files(FilePages),
    Confirm(Option<FilePages>),
}

/// The reads before the write, in order.
///
/// The pull request is read first and last, so that the write follows a fresh
/// look at it and the pages of files lie between two looks.
pub(crate) struct Preparation {
    phase: Phase,
    base: Option<Branch>,
    pin: Option<Pin>,
    allowed: Vec<MergeMethod>,
    auto_merge: Option<bool>,
}

/// Where the reads lead.
pub(crate) enum Next {
    Read(HttpCall),
    Write(Candidate, MergeMethod),
}

// design-basis:ganzir-github/workflow-changes-are-per-request
impl Preparation {
    pub(crate) fn start<O: Merges>(operation: &O) -> (Self, Step<O>) {
        let read = get_pull(operation.repository(), operation.number());
        let preparation = Self {
            phase: Phase::Look,
            base: None,
            pin: None,
            allowed: Vec::new(),
            auto_merge: None,
        };
        (preparation, start_at(operation.repository(), read))
    }

    pub(crate) fn advance<O: Merges>(
        &mut self,
        operation: &O,
        answer: &HttpAnswer,
    ) -> Result<Next, Failure<O::Refusal>> {
        let repo = operation.repository();
        let refuse = |obstacle| Failure::Operation(O::refusal(obstacle));
        let short = |shortfall| match shortfall {
            // The operation's own check refuses a moved head before this.
            Shortfall::HeadMoved | Shortfall::Unreadable => Failure::InvalidAnswer,
            Shortfall::BaseMoved => refuse(Obstacle::BaseChanged),
            Shortfall::Incomplete => refuse(Obstacle::WorkflowChangesUnknown),
        };
        let pull = || {
            let pull = Candidate::read(answer, operation.number()).ok_or(Failure::InvalidAnswer)?;
            operation.check(&pull)?;
            Ok::<_, Failure<O::Refusal>>(pull)
        };
        let again = || get_pull(repo, operation.number());
        match core::mem::replace(&mut self.phase, Phase::Look) {
            Phase::Look => {
                self.base = Some(pull()?.base);
                self.pin = read_json(answer);
                self.phase = Phase::Repository;
                Ok(Next::Read(HttpCall::get(repo_path(repo))))
            }
            Phase::Repository => {
                let flags = read_json::<MergeFlags>(answer).ok_or(Failure::InvalidAnswer)?;
                self.allowed = flags.methods();
                self.auto_merge = flags.allow_auto_merge;
                self.phase = Phase::Rules(1);
                Ok(Next::Read(self.rules(repo, 1)?))
            }
            Phase::Rules(page) => {
                let rules = read_json::<Vec<BranchRule>>(answer).ok_or(Failure::InvalidAnswer)?;
                if rules.iter().any(BranchRule::requires_merge_queue) {
                    return Err(refuse(Obstacle::MergeQueueRequired));
                }
                for rule in &rules {
                    rule.narrow(&mut self.allowed);
                }
                if answer.next_page {
                    if page == MAX_PAGES {
                        return Err(Failure::InvalidAnswer);
                    }
                    self.phase = Phase::Rules(page + 1);
                    return Ok(Next::Read(self.rules(repo, page + 1)?));
                }
                O::check_auto_merge_setting(self.auto_merge)?;
                self.method(operation)?;
                let call = match operation.workflow_changes() {
                    WorkflowChanges::Allow => {
                        self.phase = Phase::Confirm(None);
                        again()
                    }
                    WorkflowChanges::Refuse => {
                        let pin = self.pin.take().ok_or(Failure::InvalidAnswer)?;
                        let (pages, call) = FilePages::start(repo, pin).map_err(short)?;
                        self.phase = Phase::Files(pages);
                        call
                    }
                };
                Ok(Next::Read(call))
            }
            Phase::Files(mut pages) => {
                let next = pages.take(answer).map_err(short)?;
                self.phase = if next.is_some() {
                    Phase::Files(pages)
                } else {
                    Phase::Confirm(Some(pages))
                };
                Ok(Next::Read(next.unwrap_or_else(again)))
            }
            Phase::Confirm(pages) => {
                let pull = pull()?;
                // The rules were read for the first look's base branch.
                if self.base.as_ref().map(|base| &base.name) != Some(&pull.base.name) {
                    return Err(refuse(Obstacle::BaseChanged));
                }
                if let Some(pages) = pages {
                    let pin = read_json::<Pin>(answer).ok_or(Failure::InvalidAnswer)?;
                    let files = workflow_files(pages.finish(&pin).map_err(short)?);
                    if !files.is_empty() {
                        return Err(refuse(Obstacle::ChangesWorkflows { files }));
                    }
                }
                let method = self.method(operation)?;
                Ok(Next::Write(pull, method))
            }
        }
    }

    /// Returns the first method in the application's list that GitHub allows.
    fn method<O: Merges>(&self, operation: &O) -> Result<MergeMethod, Failure<O::Refusal>> {
        operation
            .methods()
            .iter()
            .copied()
            .find(|method| self.allowed.contains(method))
            .ok_or_else(|| {
                Failure::Operation(O::refusal(Obstacle::NoMethodAllowed {
                    allowed: self.allowed.clone(),
                }))
            })
    }

    fn rules<F>(&self, repo: &Repository, page: u32) -> Result<HttpCall, Failure<F>> {
        let base = self.base.as_ref().ok_or(Failure::InvalidAnswer)?;
        let path = format!("{}/rules/branches/{}", repo_path(repo), encode(&base.name));
        Ok(HttpCall::get(page_path(&path, '?', page)))
    }
}
