//! Change the branch a pull request would merge into.

use alloc::string::String;
use ganzir_github::{Failure, HttpCall, Repository};
use serde_json::{Value, json};

use crate::{
    PullRequest,
    edit::{patch, read_pull},
    setting::{Reading, Setting, setting_operation},
};

/// A precondition that prevented changing the base branch.
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChangeBaseRefusal {
    /// The pull request is closed or merged, so its base is fixed.
    NotOpen,
}

/// Changes the branch of the same repository that a pull request would merge into.
///
/// The new base changes which commits and files would be merged. GitHub
/// refuses a branch that doesn't exist, or that leaves nothing to merge, as
/// [Failure::Refused](ganzir_github::Failure::Refused).
///
/// After a lost reply, reads the pull request and counts the change as landed
/// if it has the requested base. That assumes nobody else changes the base
/// meanwhile. Sending the same change again is harmless while that holds.
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangeBase {
    /// The base repository.
    pub repo: Repository,
    /// The pull request number.
    pub number: u64,
    /// The new destination branch.
    pub base: String,
}

setting_operation!(
    ChangeBase,
    PullRequest,
    ChangeBaseRefusal,
    [
        "github-change-pull-request-base",
        "github-pull-request-base-changed"
    ]
);

impl Setting for ChangeBase {
    const CHECKS: bool = true;

    fn number(&self) -> u64 {
        self.number
    }

    fn check(&self, pull: &Value) -> Result<(), Failure<ChangeBaseRefusal>> {
        match pull.get("state").and_then(Value::as_str) {
            Some("open") => Ok(()),
            Some(_) => Err(Failure::Operation(ChangeBaseRefusal::NotOpen)),
            None => Err(Failure::InvalidAnswer),
        }
    }

    fn write(&self) -> HttpCall {
        patch(&self.repo, self.number, json!({ "base": self.base }))
    }

    fn answered(&self, body: &Value) -> Reading<Self> {
        self.observed(body)
    }

    fn observed(&self, body: &Value) -> Reading<Self> {
        match read_pull(body, self.number) {
            Some(pull) if pull.base.name == self.base => Reading::Holds(pull),
            Some(_) => Reading::Unmet,
            None => Reading::Unreadable,
        }
    }
}
