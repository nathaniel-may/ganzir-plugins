//! List commits while checking them against the pull request's own count.

use alloc::string::String;
use ganzir_github::{
    Failure, HttpAnswer, HttpCall, Operation, Permissions, Read, Repository, Step,
};
use serde::Deserialize;

use crate::{
    Account, Branch, ListRefusal, Listed, READ_PULLS, get_pull,
    list::{Entry, Paged, Pages, pull_list},
    read_json, start_at,
};

/// A commit that a pull request would add to its base branch.
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(from = "RawCommit")]
pub struct PullRequestCommit {
    /// The full commit object ID.
    pub sha: String,
    /// The browser URL of the commit.
    pub url: String,
    /// The whole commit message.
    pub message: String,
    /// The GitHub account matched to the commit's author, if any.
    pub author: Option<Account>,
}

#[derive(Deserialize)]
struct RawCommit {
    sha: String,
    html_url: String,
    commit: Message,
    author: Option<RawAccount>,
}

#[derive(Deserialize)]
struct Message {
    message: String,
}

// GitHub can answer with an empty object where no account matches.
#[derive(Deserialize)]
struct RawAccount {
    login: Option<String>,
    id: Option<u64>,
}

impl From<RawCommit> for PullRequestCommit {
    fn from(raw: RawCommit) -> Self {
        Self {
            sha: raw.sha,
            url: raw.html_url,
            message: raw.commit.message,
            author: raw.author.and_then(|author| {
                Some(Account {
                    login: author.login?,
                    id: author.id?,
                })
            }),
        }
    }
}

impl Entry for PullRequestCommit {
    type Id = String;
    fn id(&self) -> String {
        self.sha.clone()
    }
}

/// Lists a pull request's commits, oldest first.
///
/// GitHub lists at most 250 commits, whatever the limit. [Listed::more]
/// compares the result with the pull request's own count, so it is also true
/// when that cap hides commits. The pull request is read before and after the
/// list, and a changed head, base or count answers [ListRefusal::Shifted]. A
/// change that was undone in between can't be detected.
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListCommits {
    /// The base repository.
    pub repo: Repository,
    /// The pull request number.
    pub number: u64,
    /// The most items to return.
    pub limit: usize,
}

#[derive(PartialEq, Eq, Deserialize)]
struct Pin {
    number: u64,
    commits: usize,
    head: Branch,
    base: Branch,
}

enum Phase {
    Pin,
    Commits(Pin),
    Verify(Pin, Listed<PullRequestCommit>),
}

/// Working data for the bracketed commit listing.
pub struct Listing {
    phase: Phase,
    pages: Pages<PullRequestCommit>,
}

impl Operation for ListCommits {
    const REQUEST_NAME: &'static str = "github-list-pull-request-commits";
    const RESPONSE_NAME: &'static str = "github-pull-request-commits-listed";
    const PERMISSION_SETS: &'static [Permissions] = &[READ_PULLS];
    type Mode = Read;
    type Output = Listed<PullRequestCommit>;
    type Refusal = ListRefusal;
    type State = Listing;

    fn repository(&self) -> &Repository {
        &self.repo
    }

    fn permissions(&self) -> Permissions {
        READ_PULLS
    }

    fn start(&self) -> (Listing, Step<Self>) {
        let path = pull_list(&self.repo, self.number, "commits");
        (
            Listing {
                phase: Phase::Pin,
                pages: Pages::new(path, self.limit),
            },
            start_at(&self.repo, self.pull()),
        )
    }

    fn advance(&self, state: &mut Listing, answer: &HttpAnswer) -> Step<Self> {
        match core::mem::replace(&mut state.phase, Phase::Pin) {
            Phase::Pin => {
                let Some(pin) = self.pin(answer) else {
                    return Step::Fail(Failure::InvalidAnswer);
                };
                state.phase = Phase::Commits(pin);
                Step::Read(state.pages.first())
            }
            Phase::Commits(pin) => match state.pages.collect(answer) {
                Paged::Next(call) => {
                    state.phase = Phase::Commits(pin);
                    Step::Read(call)
                }
                Paged::Done(listed) => {
                    state.phase = Phase::Verify(pin, listed);
                    Step::Read(self.pull())
                }
                Paged::Shifted => Step::Fail(Failure::Operation(ListRefusal::Shifted)),
                Paged::Invalid => Step::Fail(Failure::InvalidAnswer),
            },
            Phase::Verify(before, mut listed) => match self.pin(answer) {
                Some(after) if after == before && listed.items.len() <= after.commits => {
                    listed.more = listed.items.len() < after.commits;
                    Step::Complete(listed)
                }
                Some(_) => Step::Fail(Failure::Operation(ListRefusal::Shifted)),
                None => Step::Fail(Failure::InvalidAnswer),
            },
        }
    }
}

impl ListCommits {
    fn pull(&self) -> HttpCall {
        get_pull(&self.repo, self.number)
    }

    fn pin(&self, answer: &HttpAnswer) -> Option<Pin> {
        read_json::<Pin>(answer).filter(|pin| pin.number == self.number)
    }
}
