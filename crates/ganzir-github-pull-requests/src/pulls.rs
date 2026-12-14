//! List a repository's pull requests by state and branches.

use alloc::{format, string::String, vec::Vec};
use ganzir_github::{Failure, HttpAnswer, Operation, Permissions, Read, Repository, Step};

use crate::{
    ListRefusal, Listed, PullRequest, READ_PULLS, encode,
    list::{Entry, Pages},
    read_json, repo_path, start_at,
};

/// Selects pull requests by whether they are open.
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StateFilter {
    /// Only open pull requests.
    Open,
    /// Only closed pull requests, including merged ones.
    Closed,
    /// Pull requests in either state.
    All,
}

/// Lists a repository's pull requests, newest first.
///
/// Above 100 items the read takes several pages. It then reads the earlier
/// pages a second time and answers [ListRefusal::Shifted] if a pull request
/// was opened, or entered or left the filter, meanwhile. It can't detect a
/// change that was undone before the second read.
///
/// An empty branch filter is refused as [Failure::InvalidStep] without a call.
/// GitHub omits [PullRequest::changed_files] from lists.
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListPullRequests {
    /// The base repository.
    pub repo: Repository,
    /// Whether to include open pull requests, closed ones or both.
    pub state: StateFilter,
    /// The source branch to match, if any.
    ///
    /// Write `owner:branch` for a branch in a fork. A name alone means a
    /// branch of the base repository's owner.
    pub head: Option<String>,
    /// The destination branch to match, if any.
    pub base: Option<String>,
    /// The most items to return.
    pub limit: usize,
}

impl Entry for PullRequest {
    type Id = u64;

    fn id(&self) -> u64 {
        self.number
    }

    fn page(answer: &HttpAnswer) -> Option<Vec<Self>> {
        let mut pulls = read_json::<Vec<Self>>(answer)?;
        // A list reports when a pull request merged instead of whether it did.
        for (pull, value) in pulls.iter_mut().zip(answer.body.as_array()?) {
            let merged = value.get("merged_at").map(|at| !at.is_null());
            pull.merged = pull.merged.or(merged);
        }
        Some(pulls)
    }
}

impl Operation for ListPullRequests {
    const REQUEST_NAME: &'static str = "github-list-pull-requests";
    const RESPONSE_NAME: &'static str = "github-pull-requests-listed";
    const PERMISSION_SETS: &'static [Permissions] = &[READ_PULLS];
    type Mode = Read;
    type Output = Listed<PullRequest>;
    type Refusal = ListRefusal;
    type State = Pages<PullRequest>;

    fn repository(&self) -> &Repository {
        &self.repo
    }

    fn permissions(&self) -> Permissions {
        READ_PULLS
    }

    fn start(&self) -> (Self::State, Step<Self>) {
        let pages = Pages::new(self.path(), self.limit);
        let step = if self.filters_are_complete() {
            start_at(&self.repo, pages.first())
        } else {
            Step::Fail(Failure::InvalidStep)
        };
        (pages, step)
    }

    fn advance(&self, state: &mut Self::State, answer: &HttpAnswer) -> Step<Self> {
        state.advance(answer)
    }
}

impl ListPullRequests {
    // GitHub ignores a filter it can't read and lists every pull request instead.
    fn filters_are_complete(&self) -> bool {
        let named = |part: &str| !part.is_empty();
        self.base.as_deref().is_none_or(named)
            && self
                .head
                .as_deref()
                .is_none_or(|head| head.split(':').all(named))
    }

    fn path(&self) -> String {
        let state = match self.state {
            StateFilter::Open => "open",
            StateFilter::Closed => "closed",
            StateFilter::All => "all",
        };
        let mut path = format!("{}/pulls?state={state}", repo_path(&self.repo));
        if let Some(head) = &self.head {
            let head = if head.contains(':') {
                encode(head)
            } else {
                encode(&format!("{}:{head}", self.repo.owner))
            };
            path.push_str("&head=");
            path.push_str(&head);
        }
        if let Some(base) = &self.base {
            path.push_str("&base=");
            path.push_str(&encode(base));
        }
        path
    }
}
