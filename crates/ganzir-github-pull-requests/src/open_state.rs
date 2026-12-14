//! Close and reopen pull requests.

use alloc::string::String;
use ganzir_github::{Failure, HttpAnswer, HttpCall, Repository};
use serde_json::{Value, json};

use crate::{
    PullRequest,
    edit::{patch, read_pull},
    setting::{Reading, Setting, setting_operation},
};

/// A reason a pull request was not closed.
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CloseRefusal {
    /// The pull request was merged, which can't be undone by closing it.
    Merged,
}

/// Closes a pull request without merging it.
///
/// Closing one that is already closed succeeds and changes nothing.
///
/// After a lost reply, reads the pull request and counts the write as landed
/// if it is closed, whoever closed it. That assumes nobody reopens it
/// meanwhile. One that was merged instead answers [CloseRefusal::Merged].
/// Sending the same write again is harmless unless someone has deliberately
/// reopened the pull request since.
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClosePullRequest {
    /// The base repository.
    pub repo: Repository,
    /// The pull request number.
    pub number: u64,
}

setting_operation!(
    ClosePullRequest,
    PullRequest,
    CloseRefusal,
    ["github-close-pull-request", "github-pull-request-closed"]
);

impl Setting for ClosePullRequest {
    const CHECKS: bool = true;

    fn number(&self) -> u64 {
        self.number
    }

    fn check(&self, pull: &Value) -> Result<(), Failure<CloseRefusal>> {
        unmerged(pull, CloseRefusal::Merged)
    }

    fn write(&self) -> HttpCall {
        patch(&self.repo, self.number, json!({ "state": "closed" }))
    }

    fn answered(&self, body: &Value) -> Reading<Self> {
        self.observed(body)
    }

    fn observed(&self, body: &Value) -> Reading<Self> {
        match read_pull(body, self.number) {
            Some(pull) if pull.merged == Some(true) => Reading::Refused(CloseRefusal::Merged),
            Some(pull) if pull.state == "closed" => Reading::Holds(pull),
            Some(_) => Reading::Unmet,
            None => Reading::Unreadable,
        }
    }
}

/// A reason a pull request was not reopened.
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReopenRefusal {
    /// The pull request was merged.
    Merged,
    /// GitHub won't reopen the pull request.
    ///
    /// For example, its source branch was deleted or rewritten, or another
    /// pull request is open between the same branches.
    NotReopenable {
        /// GitHub's explanation after applying the application's hiding rule.
        reason: String,
    },
}

/// Reopens a closed pull request.
///
/// Reopening one that is already open succeeds and changes nothing.
///
/// After a lost reply, reads the pull request and counts the write as landed
/// if it is open, whoever reopened it. That assumes nobody closes or merges it
/// meanwhile. Sending the same write again is harmless unless someone has
/// deliberately closed the pull request since.
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReopenPullRequest {
    /// The base repository.
    pub repo: Repository,
    /// The pull request number.
    pub number: u64,
}

setting_operation!(
    ReopenPullRequest,
    PullRequest,
    ReopenRefusal,
    ["github-reopen-pull-request", "github-pull-request-reopened"],
    fn on_write_refusal(&self, _: &mut Self::State, answer: &HttpAnswer) -> Option<ReopenRefusal> {
        // The state is the write's only field, so validation can only reject reopening.
        (answer.status == 422).then(|| ReopenRefusal::NotReopenable {
            reason: answer.refusal_message(),
        })
    }
);

impl Setting for ReopenPullRequest {
    const CHECKS: bool = true;

    fn number(&self) -> u64 {
        self.number
    }

    fn check(&self, pull: &Value) -> Result<(), Failure<ReopenRefusal>> {
        unmerged(pull, ReopenRefusal::Merged)
    }

    fn write(&self) -> HttpCall {
        patch(&self.repo, self.number, json!({ "state": "open" }))
    }

    fn answered(&self, body: &Value) -> Reading<Self> {
        self.observed(body)
    }

    fn observed(&self, body: &Value) -> Reading<Self> {
        match read_pull(body, self.number) {
            Some(pull) if pull.state == "open" => Reading::Holds(pull),
            Some(_) => Reading::Unmet,
            None => Reading::Unreadable,
        }
    }
}

fn unmerged<R>(pull: &Value, refusal: R) -> Result<(), Failure<R>> {
    match pull.get("merged").and_then(Value::as_bool) {
        Some(false) => Ok(()),
        Some(true) => Err(Failure::Operation(refusal)),
        None => Err(Failure::InvalidAnswer),
    }
}
