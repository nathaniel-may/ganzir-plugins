//! Fetch the current state and branch identities of a pull request.

use alloc::string::String;
use ganzir_github::{
    Failure, HttpAnswer, NoRefusal, Operation, Permissions, Read, Repository, Step,
};
use serde::Deserialize;

use crate::{READ_PULLS, get_pull, read_json, valid_repo};

/// A pull request's branch name and current commit.
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Branch {
    /// The unqualified branch name.
    #[serde(rename = "ref")]
    pub name: String,
    /// The full commit object ID.
    pub sha: String,
}

/// The state GitHub reported for one pull request.
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct PullRequest {
    /// The pull request's number in its base repository.
    pub number: u64,
    /// The node ID used for GraphQL mutations.
    pub node_id: String,
    /// The browser URL of the pull request.
    #[serde(rename = "html_url")]
    pub url: String,
    /// The displayed title.
    pub title: String,
    /// The description, if any.
    pub body: Option<String>,
    /// GitHub's open or closed state.
    pub state: String,
    /// Whether the pull request is a draft.
    pub draft: bool,
    /// Whether the pull request was merged, or None if GitHub's answer doesn't say.
    ///
    /// Reading one pull request and listing them both supply it.
    pub merged: Option<bool>,
    /// The source branch.
    pub head: Branch,
    /// The destination branch.
    pub base: Branch,
    /// The changed file count, when the endpoint supplies it.
    pub changed_files: Option<u64>,
}

/// Reads one pull request by its number in the base repository.
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadPullRequest {
    /// The base repository.
    pub repo: Repository,
    /// The pull request number.
    pub number: u64,
}

impl Operation for ReadPullRequest {
    const REQUEST_NAME: &'static str = "github-read-pull-request";
    const RESPONSE_NAME: &'static str = "github-pull-request-read";
    const PERMISSION_SETS: &'static [Permissions] = &[READ_PULLS];
    type Mode = Read;
    type Output = PullRequest;
    type Refusal = NoRefusal;
    type State = ();

    fn repository(&self) -> &Repository {
        &self.repo
    }

    fn permissions(&self) -> Permissions {
        READ_PULLS
    }

    fn start(&self) -> ((), Step<Self>) {
        (
            (),
            if valid_repo(&self.repo) {
                Step::Read(get_pull(&self.repo, self.number))
            } else {
                Step::Fail(Failure::InvalidStep)
            },
        )
    }

    fn advance(&self, (): &mut (), answer: &HttpAnswer) -> Step<Self> {
        match read_json::<PullRequest>(answer) {
            Some(pull) if pull.number == self.number => Step::Complete(pull),
            _ => Step::Fail(Failure::InvalidAnswer),
        }
    }
}
