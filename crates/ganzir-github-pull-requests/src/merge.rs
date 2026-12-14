//! Merge a pull request at a pinned head and establish whether it merged.

use alloc::{boxed::Box, format, string::String, vec::Vec};
use ganzir_github::{
    Failure, HttpAnswer, HttpCall, Level, Method, Operation, Permission, Permissions, Repository,
    Step, Write, permissions,
};
use serde::Deserialize;
use serde_json::json;

use crate::{
    ChangedFile, MergeMethod, WorkflowChanges, get_pull,
    preparation::{Candidate, Merges, Next, Obstacle, Preparation},
    pull_path, read_json, send,
    workflows::refused_for_workflows,
};

const MERGE: Permissions = permissions![
    (Permission::CONTENTS, Level::Write),
    (Permission::PULL_REQUESTS, Level::Read),
];
const MERGE_WORKFLOWS: Permissions = permissions![
    (Permission::CONTENTS, Level::Write),
    (Permission::PULL_REQUESTS, Level::Read),
    (Permission::WORKFLOWS, Level::Write),
];

/// A pull request that was merged.
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergedPullRequest {
    /// The full commit ID that the merge left on the base.
    ///
    /// A rebase can leave several commits. This is the last one.
    pub commit_sha: String,
    /// The method the merge was sent with.
    pub method: MergeMethod,
}

/// A reason a pull request was not merged.
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MergeRefusal {
    /// The pull request was already merged, not by this Request.
    AlreadyMerged {
        /// The full commit ID of the head that was merged.
        head_sha: String,
        /// The full commit ID that the merge left on the base, if GitHub gave it.
        commit_sha: Option<String>,
    },
    /// The pull request was closed without merging.
    Closed,
    /// The pull request's head is no longer the commit to merge.
    ///
    /// If GitHub refuses the merge with HTTP 409 and the head then turns out
    /// to be the commit to merge, the answer is GitHub's message in
    /// [Refused](ganzir_github::Failure::Refused) instead.
    HeadMoved {
        /// The full commit ID of the current head, if it could be read.
        head: Option<String>,
    },
    /// The base branch or its commit changed while this Request ran.
    ///
    /// The rules and files it had read may no longer apply. Sending the
    /// Request again reads them afresh.
    BaseChanged,
    /// The pull request is a draft.
    Draft,
    /// The branch conflicts with its base.
    Conflicts,
    /// The branch's rules don't allow the merge yet.
    ///
    /// For example, a required review or check is missing, or the branch must
    /// be brought up to date with its base first.
    NotAllowedYet {
        /// GitHub's explanation after applying the application's hiding rule.
        reason: String,
    },
    /// The base branch only takes pull requests through a merge queue.
    MergeQueueRequired,
    /// The repository and the branch's rules allow none of the methods given.
    NoMethodAllowed {
        /// The methods they do allow.
        allowed: Vec<MergeMethod>,
    },
    /// The pull request changes workflow files, and the Request refuses that.
    ChangesWorkflows {
        /// The changed files that are or were under `.github/workflows`.
        files: Vec<ChangedFile>,
    },
    /// The list of changed files couldn't be read whole.
    ///
    /// GitHub lists at most 3000 files, so a workflow change can't be ruled
    /// out, and the Request refuses one.
    WorkflowChangesUnknown,
    /// GitHub requires its permission to change workflow files for this merge.
    WorkflowsNotPermitted {
        /// GitHub's explanation after applying the application's hiding rule.
        reason: String,
    },
}

/// Merges a pull request if its head is still the given commit.
///
/// It reads the pull request, the repository's merge settings and the rules
/// of the base branch, and sends the merge with the first of the given methods
/// that they allow. The head is pinned, so GitHub refuses the merge if it
/// has moved. It doesn't look at checks. Use [WaitForChecks](crate::WaitForChecks)
/// first. GitHub applies the branch's own rules.
///
/// With [WorkflowChanges::Refuse] it reads the changed files first, then the
/// pull request once more. GitHub can't pin the base, so a base branch that
/// is swapped for another after that last read goes unnoticed. The token is a
/// second safeguard, because GitHub refuses to merge a workflow change
/// without its permission.
///
/// A method that only a classic branch protection forbids, or that a setting
/// hidden from the token forbids, is refused by GitHub at the merge. No other
/// method is tried then.
///
/// After a lost reply, reads the pull request and counts the write as landed
/// if it is merged at the given head. If someone else merged that head
/// meanwhile, [MergedPullRequest::method] can differ from theirs. While the
/// pull request isn't merged, the write may still land, so the answer is
/// [Unknown](ganzir_github::WriteAnswer::Unknown). Sending the same merge again is
/// safe. It answers [AlreadyMerged](MergeRefusal::AlreadyMerged) if the first
/// one landed.
///
/// # Examples
///
/// ```
/// use ganzir_github::{Access, Repository};
/// use ganzir_github_pull_requests::{MergeMethod, MergePullRequest, WorkflowChanges};
///
/// let merge = MergePullRequest {
///     repo: Repository { owner: "octo".into(), name: "widgets".into() },
///     number: 42,
///     head_sha: "6dcb09b5b57875f334f61aebed695e2e4193db5e".into(),
///     methods: vec![MergeMethod::Squash, MergeMethod::Merge],
///     commit_title: None,
///     commit_message: None,
///     workflow_changes: WorkflowChanges::Refuse,
/// };
/// let request = Access::full().request(merge)?;
/// # let _ = request;
/// # Ok::<(), ganzir_github::AccessError>(())
/// ```
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergePullRequest {
    /// The base repository.
    pub repo: Repository,
    /// The pull request number.
    pub number: u64,
    /// The full commit ID to merge.
    pub head_sha: String,
    /// The methods to accept, most preferred first.
    pub methods: Vec<MergeMethod>,
    /// The title of the merge commit, or None for GitHub's default.
    ///
    /// A rebase makes no commit of its own and ignores it.
    pub commit_title: Option<String>,
    /// The message below that title, or None for GitHub's default.
    pub commit_message: Option<String>,
    /// Whether the merge may change workflow files.
    pub workflow_changes: WorkflowChanges,
}

#[derive(Deserialize)]
struct Merged {
    merged: bool,
    sha: String,
}

enum Phase {
    Prepare(Box<Preparation>),
    Sent(MergeMethod),
    /// GitHub refused, with the answer to give if the pull request shows no reason.
    Explain(Failure<MergeRefusal>),
    Observe(MergeMethod),
}

/// Working data for a merge.
pub struct Merging(Phase);

impl Merges for MergePullRequest {
    fn number(&self) -> u64 {
        self.number
    }

    fn methods(&self) -> &[MergeMethod] {
        &self.methods
    }

    fn workflow_changes(&self) -> WorkflowChanges {
        self.workflow_changes
    }

    fn check(&self, pull: &Candidate) -> Result<(), Failure<MergeRefusal>> {
        let refusal = self.settled(pull).or_else(|| Self::unfit(pull));
        refusal.map_or(Ok(()), |refusal| Err(Failure::Operation(refusal)))
    }

    fn refusal(obstacle: Obstacle) -> MergeRefusal {
        match obstacle {
            Obstacle::BaseChanged => MergeRefusal::BaseChanged,
            Obstacle::MergeQueueRequired => MergeRefusal::MergeQueueRequired,
            Obstacle::NoMethodAllowed { allowed } => MergeRefusal::NoMethodAllowed { allowed },
            Obstacle::ChangesWorkflows { files } => MergeRefusal::ChangesWorkflows { files },
            Obstacle::WorkflowChangesUnknown => MergeRefusal::WorkflowChangesUnknown,
        }
    }
}

impl MergePullRequest {
    /// Names what rules out a merge at the given head for good, or until it moves back.
    fn settled(&self, pull: &Candidate) -> Option<MergeRefusal> {
        if pull.merged {
            Some(MergeRefusal::AlreadyMerged {
                head_sha: pull.head.sha.clone(),
                commit_sha: pull.merge_commit_sha.clone(),
            })
        } else if !pull.is_open() {
            Some(MergeRefusal::Closed)
        } else if pull.head.sha != self.head_sha {
            Some(MergeRefusal::HeadMoved {
                head: Some(pull.head.sha.clone()),
            })
        } else {
            None
        }
    }

    /// Names what must be fixed before the given head can merge.
    fn unfit(pull: &Candidate) -> Option<MergeRefusal> {
        if pull.draft {
            Some(MergeRefusal::Draft)
        } else if pull.conflicts() {
            Some(MergeRefusal::Conflicts)
        } else {
            None
        }
    }

    /// Returns why GitHub refused the merge, judging by the pull request read since.
    fn reason(&self, pull: &Candidate, failure: &Failure<MergeRefusal>) -> Option<MergeRefusal> {
        if let Some(refusal) = self.settled(pull) {
            return Some(refusal);
        }
        // GitHub documents 405 alone for a pull request that can't be merged.
        let Failure::Refused {
            status: 405,
            message,
        } = failure
        else {
            return None;
        };
        Self::unfit(pull).or_else(|| {
            let held =
                pull.is_held_back() || message.to_ascii_lowercase().contains("rule violation");
            held.then(|| MergeRefusal::NotAllowedYet {
                reason: message.clone(),
            })
        })
    }

    fn write(&self, method: MergeMethod) -> HttpCall {
        let mut body = json!({ "sha": self.head_sha, "merge_method": method.rest_name() });
        if let Some(fields) = body.as_object_mut() {
            let texts = [
                ("commit_title", &self.commit_title),
                ("commit_message", &self.commit_message),
            ];
            for (name, text) in texts {
                if let Some(text) = text {
                    fields.insert(name.into(), text.as_str().into());
                }
            }
        }
        let path = format!("{}/merge", pull_path(&self.repo, self.number));
        send(Method::Put, path, body)
    }
}

impl Operation for MergePullRequest {
    const REQUEST_NAME: &'static str = "github-merge-pull-request";
    const RESPONSE_NAME: &'static str = "github-pull-request-merged";
    const PERMISSION_SETS: &'static [Permissions] = &[MERGE, MERGE_WORKFLOWS];
    type Mode = Write;
    type Output = MergedPullRequest;
    type Refusal = MergeRefusal;
    type State = Merging;

    fn repository(&self) -> &Repository {
        &self.repo
    }

    fn permissions(&self) -> Permissions {
        match self.workflow_changes {
            WorkflowChanges::Allow => MERGE_WORKFLOWS,
            WorkflowChanges::Refuse => MERGE,
        }
    }

    fn start(&self) -> (Merging, Step<Self>) {
        let (preparation, step) = Preparation::start(self);
        (Merging(Phase::Prepare(Box::new(preparation))), step)
    }

    fn advance(&self, state: &mut Merging, answer: &HttpAnswer) -> Step<Self> {
        match &mut state.0 {
            Phase::Prepare(preparation) => match preparation.advance(self, answer) {
                Ok(Next::Read(call)) => Step::Read(call),
                Ok(Next::Write(_, method)) => {
                    state.0 = Phase::Sent(method);
                    Step::Write(self.write(method))
                }
                Err(failure) => Step::Fail(failure),
            },
            Phase::Sent(method) => match read_json::<Merged>(answer) {
                Some(merged) if merged.merged && !merged.sha.is_empty() => {
                    Step::Complete(MergedPullRequest {
                        commit_sha: merged.sha,
                        method: *method,
                    })
                }
                _ => Step::Observe,
            },
            Phase::Explain(failure) => match Candidate::read(answer, self.number) {
                Some(pull) => Step::Refused(
                    self.reason(&pull, failure)
                        .map_or_else(|| failure.clone(), Failure::Operation),
                ),
                None => Step::Fail(Failure::InvalidAnswer),
            },
            Phase::Observe(method) => match Candidate::read(answer, self.number) {
                None => Step::Indeterminate,
                Some(pull) if !pull.merged => Step::Absent,
                Some(pull) if pull.head.sha != self.head_sha => {
                    // A pull request merges once, so the pinned merge can't land any more.
                    Step::NotLanded(MergeRefusal::AlreadyMerged {
                        head_sha: pull.head.sha,
                        commit_sha: pull.merge_commit_sha,
                    })
                }
                Some(pull) => match pull.merge_commit_sha {
                    Some(commit_sha) => Step::Complete(MergedPullRequest {
                        commit_sha,
                        method: *method,
                    }),
                    None => Step::Absent,
                },
            },
        }
    }

    fn on_write_refusal(&self, state: &mut Merging, answer: &HttpAnswer) -> Option<MergeRefusal> {
        // GitHub documents neither these texts nor the status of each.
        if let Some(reason) = refused_for_workflows(answer) {
            return Some(MergeRefusal::WorkflowsNotPermitted { reason });
        }
        let says = answer.raw_refusal_message().to_ascii_lowercase();
        if says.contains("merge queue") {
            Some(MergeRefusal::MergeQueueRequired)
        } else if says.contains("base branch was modified") {
            Some(MergeRefusal::BaseChanged)
        } else if answer.status == 409 {
            // GitHub answers 409 for a moved head, so that stands unless a read disproves it.
            state.0 = Phase::Explain(Failure::Refused {
                status: answer.status,
                message: answer.refusal_message(),
            });
            Some(MergeRefusal::HeadMoved { head: None })
        } else {
            None
        }
    }

    fn explain(&self, state: &mut Merging, failure: &Failure<MergeRefusal>) -> Option<HttpCall> {
        match failure {
            Failure::Operation(MergeRefusal::HeadMoved { .. }) => {}
            Failure::Refused { .. } => state.0 = Phase::Explain(failure.clone()),
            _ => return None,
        }
        Some(get_pull(&self.repo, self.number))
    }

    fn observe(&self, state: &mut Merging) -> Step<Self> {
        match state.0 {
            Phase::Sent(method) | Phase::Observe(method) => {
                state.0 = Phase::Observe(method);
                Step::Read(get_pull(&self.repo, self.number))
            }
            Phase::Prepare(_) | Phase::Explain(_) => Step::Indeterminate,
        }
    }
}
