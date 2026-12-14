//! Open a pull request and recover it by its source and destination branches.

use alloc::{collections::BTreeSet, format, string::String, vec::Vec};
use ganzir_github::{
    Failure, HttpAnswer, HttpCall, Operation, Permissions, Repository, Step, Write,
};
use serde::Deserialize;
use serde_json::json;

use crate::PullRequest;
use crate::{OPEN_PULLS, encode, get_pull, page_path, read_json, repo_path, valid_repo};

/// A precondition that prevented opening a pull request.
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OpenRefusal {
    /// The branches already have an open pull request.
    AlreadyOpen,
}

/// Opens a pull request between two branches of the same repository.
///
/// Requires Pull requests write and Contents read. GitHub reads both branches
/// when it creates the pull request.
///
/// After a reported success, fetches the new pull request by number. If that
/// read fails, a complete creation response still establishes the result.
/// After a lost response, searches by both branches and compares with a baseline
/// of every prior pull request from the head, including requests targeting
/// other bases. A paginated snapshot leaves the result unknown. Positive
/// attribution assumes nobody concurrently opens an identical pull request
/// from the same branches.
///
/// Sending the same Request again after Unknown is harmless while the first
/// pull request is open. It answers [OpenRefusal::AlreadyOpen] if the first one landed.
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenPullRequest {
    /// The repository containing both branches.
    pub repo: Repository,
    /// The source branch.
    pub head: String,
    /// The destination branch.
    pub base: String,
    /// The title for the new pull request.
    pub title: String,
    /// The description for the new pull request.
    pub body: String,
    /// Whether to open the pull request as a draft.
    pub draft: bool,
}

struct Candidate {
    pull: PullRequest,
    head: CandidateHead,
}

impl<'de> Deserialize<'de> for Candidate {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = serde_json::Value::deserialize(deserializer)?;
        let head = value
            .get("head")
            .ok_or_else(|| serde::de::Error::missing_field("head"))?;
        let head = CandidateHead::deserialize(head).map_err(serde::de::Error::custom)?;
        let pull = PullRequest::deserialize(value).map_err(serde::de::Error::custom)?;
        Ok(Self { pull, head })
    }
}

#[derive(Deserialize)]
struct CandidateHead {
    repo: Option<CandidateRepo>,
}
#[derive(Deserialize)]
struct CandidateRepo {
    full_name: String,
}

enum Phase {
    Baseline,
    Mutation,
    Find,
    Verify(u64),
}

/// Working data for the baseline and recovery reads.
pub struct Opening {
    phase: Phase,
    before: BTreeSet<u64>,
    complete_baseline: bool,
}

impl Operation for OpenPullRequest {
    const REQUEST_NAME: &'static str = "github-open-pull-request";
    const RESPONSE_NAME: &'static str = "github-pull-request-opened";
    const PERMISSION_SETS: &'static [Permissions] = &[OPEN_PULLS];
    type Mode = Write;
    type Output = PullRequest;
    type Refusal = OpenRefusal;
    type State = Opening;

    fn repository(&self) -> &Repository {
        &self.repo
    }

    fn permissions(&self) -> Permissions {
        OPEN_PULLS
    }

    fn start(&self) -> (Opening, Step<Self>) {
        let step = if valid_repo(&self.repo) {
            Step::Read(self.list(false))
        } else {
            Step::Fail(Failure::InvalidStep)
        };
        (
            Opening {
                phase: Phase::Baseline,
                before: BTreeSet::new(),
                complete_baseline: false,
            },
            step,
        )
    }

    fn advance(&self, state: &mut Opening, answer: &HttpAnswer) -> Step<Self> {
        match state.phase {
            Phase::Baseline => self.baseline(state, answer),
            Phase::Mutation => {
                if answer.status == 201
                    && let Some(number) = answer
                        .body
                        .get("number")
                        .and_then(serde_json::Value::as_u64)
                    && number > 0
                    && !state.before.contains(&number)
                {
                    state.phase = Phase::Verify(number);
                    let read = get_pull(&self.repo, number);
                    return match read_json::<Candidate>(answer) {
                        Some(candidate) if self.same_branches(&candidate) => Step::Verify {
                            read,
                            confirmed: candidate.pull,
                        },
                        _ => Step::Read(read),
                    };
                }
                Step::Observe
            }
            Phase::Find => self.find(state, answer),
            Phase::Verify(number) => match read_json::<Candidate>(answer) {
                Some(candidate)
                    if candidate.pull.number == number && self.same_branches(&candidate) =>
                {
                    Step::Complete(candidate.pull)
                }
                _ => Step::Indeterminate,
            },
        }
    }

    fn observe(&self, state: &mut Opening) -> Step<Self> {
        state.phase = Phase::Find;
        Step::Read(self.list(true))
    }
}

impl OpenPullRequest {
    fn list(&self, filter_base: bool) -> HttpCall {
        // An older pull request can be retargeted to the desired base during dispatch.
        let mut filters = format!(
            "{}/pulls?state=all&head={}",
            repo_path(&self.repo),
            encode(&format!("{}:{}", self.repo.owner, self.head)),
        );
        if filter_base {
            filters.push_str("&base=");
            filters.push_str(&encode(&self.base));
        }
        HttpCall::get(page_path(&filters, '&', 1))
    }

    fn same_branches(&self, candidate: &Candidate) -> bool {
        candidate.pull.head.name == self.head
            && candidate.pull.base.name == self.base
            && candidate.head.repo.as_ref().is_some_and(|repo| {
                repo.full_name
                    .eq_ignore_ascii_case(&format!("{}", self.repo))
            })
    }

    fn baseline(&self, state: &mut Opening, answer: &HttpAnswer) -> Step<Self> {
        let Some(candidates) = read_json::<Vec<Candidate>>(answer) else {
            return Step::Fail(Failure::InvalidAnswer);
        };
        for candidate in candidates {
            if self.same_branches(&candidate) && candidate.pull.state == "open" {
                return Step::Fail(Failure::Operation(OpenRefusal::AlreadyOpen));
            }
            state.before.insert(candidate.pull.number);
        }
        state.complete_baseline = !answer.next_page;
        state.phase = Phase::Mutation;
        Step::Write(HttpCall::post(
            format!("{}/pulls", repo_path(&self.repo)),
            json!({
                "head": self.head, "base": self.base, "title": self.title, "body": self.body, "draft": self.draft,
            }),
        ))
    }

    fn find(&self, state: &mut Opening, answer: &HttpAnswer) -> Step<Self> {
        if !state.complete_baseline || answer.next_page {
            return Step::Indeterminate;
        }
        let Some(candidates) = read_json::<Vec<Candidate>>(answer) else {
            return Step::Indeterminate;
        };
        let mut found = None;
        for candidate in candidates {
            let pull = &candidate.pull;
            if !state.before.contains(&pull.number) && self.same_branches(&candidate) {
                if pull.title != self.title
                    || pull.body.as_deref().unwrap_or_default() != self.body
                    || pull.draft != self.draft
                {
                    return Step::Indeterminate;
                }
                if found.is_some_and(|number| number != pull.number) {
                    return Step::Indeterminate;
                }
                found = Some(pull.number);
            }
        }
        if let Some(number) = found {
            state.phase = Phase::Verify(number);
            Step::Read(get_pull(&self.repo, number))
        } else {
            Step::Absent
        }
    }
}

#[cfg(test)]
mod tests {
    use ganzir_github::{Level, Permission, permissions};

    use super::{OpenPullRequest, Operation};

    #[test]
    fn opening_declares_pull_requests_write_and_contents_read() {
        // Without Contents read, GitHub returns 422 with "not all refs are readable".
        assert_eq!(
            OpenPullRequest::PERMISSION_SETS,
            &[permissions![
                (Permission::PULL_REQUESTS, Level::Write),
                (Permission::CONTENTS, Level::Read),
            ]]
        );
    }
}
