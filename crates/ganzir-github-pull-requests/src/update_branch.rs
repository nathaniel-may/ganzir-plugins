//! Bring a pull request's branch up to date and watch its head until it is.

use alloc::{format, string::String};
use ganzir_github::{
    Failure, HttpAnswer, HttpCall, Method, Operation, Permissions, Repository, Step, Write,
};
use serde::Deserialize;
use serde_json::json;

use crate::{
    WRITE_PULLS_AND_CONTENTS, encode, get_pull, preparation::Candidate, pull_path, read_json,
    repo_path, send, start_at, workflows::refused_for_workflows,
};

/// The pull request's branch after its base was merged into it.
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdatedBranch {
    /// The full commit ID of the new head.
    pub head_sha: String,
}

/// A reason a pull request's branch was not updated.
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateBranchRefusal {
    /// The pull request was merged.
    Merged,
    /// The pull request was closed without merging.
    Closed,
    /// The pull request's head is no longer the commit to update.
    HeadMoved {
        /// The full commit ID of the current head.
        head: String,
    },
    /// The branch already contains every commit on its base.
    AlreadyUpToDate,
    /// The branch conflicts with its base.
    Conflicts,
    /// GitHub requires its permission to change workflow files for this update.
    ///
    /// The base changed a file under `.github/workflows`. This operation
    /// never asks for that permission.
    WorkflowsNotPermitted {
        /// GitHub's explanation after applying the application's hiding rule.
        reason: String,
    },
}

/// Merges the base into a pull request's branch if its head is still the given commit.
///
/// GitHub accepts this before doing it. The answer is done once the head has
/// moved to a commit that contains the base as it was just before the write.
/// If that can't be seen within the plugin's
/// [observations](ganzir_github::Timing::probes_ms), the answer is
/// [Unknown](ganzir_github::WriteAnswer::Unknown) and the branch may still be updated.
///
/// The same reads follow a lost reply. They also count a head that someone
/// else moved to a commit containing the base. Sending the same write again is
/// safe, because GitHub refuses it once the head has moved.
///
/// The App also needs write access to the repository the branch is in, which
/// for a fork isn't the base repository.
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateBranch {
    /// The base repository.
    pub repo: Repository,
    /// The pull request number.
    pub number: u64,
    /// The full commit ID the branch must still be at.
    pub head_sha: String,
}

#[derive(Deserialize)]
struct Commit {
    sha: String,
}

#[derive(Deserialize)]
struct Comparison {
    base_commit: Commit,
    /// How many commits of the base the head lacks.
    behind_by: u64,
}

enum Phase {
    Look,
    Compare,
    Sent,
    Explain,
    Watch,
    Contains(String),
}

/// Working data for a branch update.
pub struct Updating {
    phase: Phase,
    /// The base's commit just before the write.
    base: String,
}

impl UpdateBranch {
    fn pull(&self) -> HttpCall {
        get_pull(&self.repo, self.number)
    }

    fn compare(&self, base: &str, head: &str) -> HttpCall {
        // Only the first page lists files, whose patches could exceed the answer limit.
        HttpCall::get(format!(
            "{}/compare/{}...{}?per_page=1&page=2",
            repo_path(&self.repo),
            encode(base),
            encode(head)
        ))
    }

    fn refusal(&self, pull: &Candidate) -> Option<UpdateBranchRefusal> {
        if pull.merged {
            Some(UpdateBranchRefusal::Merged)
        } else if !pull.is_open() {
            Some(UpdateBranchRefusal::Closed)
        } else if pull.head.sha != self.head_sha {
            Some(UpdateBranchRefusal::HeadMoved {
                head: pull.head.sha.clone(),
            })
        } else if pull.conflicts() {
            Some(UpdateBranchRefusal::Conflicts)
        } else {
            None
        }
    }

    fn write(&self) -> HttpCall {
        let path = format!("{}/update-branch", pull_path(&self.repo, self.number));
        send(
            Method::Put,
            path,
            json!({ "expected_head_sha": self.head_sha }),
        )
    }
}

impl Operation for UpdateBranch {
    const REQUEST_NAME: &'static str = "github-update-pull-request-branch";
    const RESPONSE_NAME: &'static str = "github-pull-request-branch-updated";
    const PERMISSION_SETS: &'static [Permissions] = &[WRITE_PULLS_AND_CONTENTS];
    type Mode = Write;
    type Output = UpdatedBranch;
    type Refusal = UpdateBranchRefusal;
    type State = Updating;

    fn repository(&self) -> &Repository {
        &self.repo
    }

    fn permissions(&self) -> Permissions {
        WRITE_PULLS_AND_CONTENTS
    }

    fn start(&self) -> (Updating, Step<Self>) {
        let state = Updating {
            phase: Phase::Look,
            base: String::new(),
        };
        (state, start_at(&self.repo, self.pull()))
    }

    fn advance(&self, state: &mut Updating, answer: &HttpAnswer) -> Step<Self> {
        let refused = |refusal| Step::Fail(Failure::Operation(refusal));
        let pull = || Candidate::read(answer, self.number);
        match &state.phase {
            Phase::Look => match pull() {
                None => Step::Fail(Failure::InvalidAnswer),
                Some(pull) => match self.refusal(&pull) {
                    Some(refusal) => refused(refusal),
                    None => {
                        state.phase = Phase::Compare;
                        Step::Read(self.compare(&pull.base.name, &self.head_sha))
                    }
                },
            },
            Phase::Compare => match read_json::<Comparison>(answer) {
                None => Step::Fail(Failure::InvalidAnswer),
                Some(comparison) if comparison.behind_by == 0 => {
                    refused(UpdateBranchRefusal::AlreadyUpToDate)
                }
                Some(comparison) => {
                    state.base = comparison.base_commit.sha;
                    state.phase = Phase::Sent;
                    Step::Write(self.write())
                }
            },
            // Accepted isn't done, whatever the answer says.
            Phase::Sent => Step::Observe,
            Phase::Explain => match pull().and_then(|pull| self.refusal(&pull)) {
                Some(refusal) => Step::Refused(Failure::Operation(refusal)),
                None => Step::Fail(Failure::InvalidAnswer),
            },
            Phase::Watch => match pull() {
                None => Step::Indeterminate,
                Some(pull) if pull.head.sha == self.head_sha => Step::Absent,
                Some(pull) => {
                    let compare = self.compare(&state.base, &pull.head.sha);
                    state.phase = Phase::Contains(pull.head.sha);
                    Step::Read(compare)
                }
            },
            Phase::Contains(head) => match read_json::<Comparison>(answer) {
                None => Step::Indeterminate,
                Some(comparison) if comparison.behind_by == 0 => Step::Complete(UpdatedBranch {
                    head_sha: head.clone(),
                }),
                Some(_) => Step::Absent,
            },
        }
    }

    fn on_read_refusal(&self, state: &mut Updating, _: &HttpAnswer) -> Option<Step<Self>> {
        // GitHub can report the new head before it can compare it.
        matches!(state.phase, Phase::Contains(_)).then_some(Step::Absent)
    }

    fn on_write_refusal(
        &self,
        _: &mut Updating,
        answer: &HttpAnswer,
    ) -> Option<UpdateBranchRefusal> {
        if let Some(reason) = refused_for_workflows(answer) {
            return Some(UpdateBranchRefusal::WorkflowsNotPermitted { reason });
        }
        // GitHub answers 422 for every other refusal and tells them apart only in words.
        let says = answer.raw_refusal_message().to_ascii_lowercase();
        if answer.status != 422 {
            None
        } else if says.contains("no new commits") {
            Some(UpdateBranchRefusal::AlreadyUpToDate)
        } else if says.contains("merge conflict") {
            Some(UpdateBranchRefusal::Conflicts)
        } else {
            None
        }
    }

    fn explain(
        &self,
        state: &mut Updating,
        failure: &Failure<UpdateBranchRefusal>,
    ) -> Option<HttpCall> {
        matches!(failure, Failure::Refused { .. }).then(|| {
            state.phase = Phase::Explain;
            self.pull()
        })
    }

    fn observe(&self, state: &mut Updating) -> Step<Self> {
        state.phase = Phase::Watch;
        Step::Read(self.pull())
    }
}
