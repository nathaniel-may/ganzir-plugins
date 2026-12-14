//! Turn auto-merge on at a pinned head, and off again.

use alloc::{boxed::Box, string::String, vec::Vec};
use ganzir_github::{
    Failure, HttpAnswer, HttpCall, Level, Operation, Permission, Permissions, Repository, Step,
    Write, permissions,
};
use serde_json::{Value, json};

use crate::{
    ChangedFile, MergeMethod, WRITE_PULLS_AND_CONTENTS, WorkflowChanges, get_pull,
    graphql::{Mutated, mutated, mutation},
    preparation::{Candidate, Merges, Next, Obstacle, Preparation},
    start_at,
    workflows::refused_for_workflows,
};

const ENABLE_WITH_WORKFLOWS: Permissions = permissions![
    (Permission::PULL_REQUESTS, Level::Write),
    (Permission::CONTENTS, Level::Write),
    (Permission::WORKFLOWS, Level::Write),
];

/// A reason auto-merge was not turned on.
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EnableAutoMergeRefusal {
    /// The pull request was merged.
    Merged,
    /// The pull request was closed without merging.
    Closed,
    /// The pull request's head is no longer the given commit.
    HeadMoved {
        /// The full commit ID of the current head.
        head: String,
    },
    /// The base branch or its commit changed while this Request was reading.
    ///
    /// The rules and files it had read may no longer apply. Sending the
    /// Request again reads them afresh.
    BaseChanged,
    /// Auto-merge was already on.
    ///
    /// It may have been turned on at an earlier head.
    AlreadyOn {
        /// The method GitHub will merge with.
        method: MergeMethod,
    },
    /// The repository doesn't allow auto-merge.
    NotAllowedByRepository,
    /// Nothing holds the merge back, so GitHub has nothing to wait for.
    ///
    /// Use [MergePullRequest](crate::MergePullRequest) instead.
    ReadyToMerge,
    /// The base branch only takes pull requests through a merge queue.
    ///
    /// The queue would ignore the method.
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
    /// GitHub requires its permission to change workflow files.
    WorkflowsNotPermitted {
        /// GitHub's explanation after applying the application's hiding rule.
        reason: String,
    },
}

/// Has GitHub merge a pull request once the branch's rules allow it.
///
/// The output is the method GitHub will merge with, chosen as
/// [MergePullRequest](crate::MergePullRequest) chooses it.
///
/// # Limits
///
/// GitHub merges later, and this operation checks only the given head. A
/// commit that someone with write access pushes afterwards keeps auto-merge
/// on, and nothing here checks it, not even for workflow files under
/// [WorkflowChanges::Refuse]. To merge only what was checked, use
/// [MergePullRequest](crate::MergePullRequest), which pins the merge itself.
///
/// # Lost replies
///
/// After a lost reply, reads the pull request and counts the write as landed
/// if auto-merge is on with the chosen method at the given head. That assumes
/// nobody else turns it on during the Request. If the pull request was merged
/// meanwhile, the answer is [Unknown](ganzir_github::WriteAnswer::Unknown). Sending
/// the same write again is harmless unless someone has deliberately turned
/// auto-merge off since. It answers
/// [AlreadyOn](EnableAutoMergeRefusal::AlreadyOn) if the first one landed.
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnableAutoMerge {
    /// The base repository.
    pub repo: Repository,
    /// The pull request number.
    pub number: u64,
    /// The full commit ID the head must be at when auto-merge is turned on.
    pub head_sha: String,
    /// The methods to accept, most preferred first.
    pub methods: Vec<MergeMethod>,
    /// The title of the merge commit, or None for GitHub's default.
    ///
    /// A rebase makes no commit of its own and ignores it.
    pub commit_title: Option<String>,
    /// The message below that title, or None for GitHub's default.
    pub commit_message: Option<String>,
    /// Whether the given head may change workflow files.
    pub workflow_changes: WorkflowChanges,
}

struct Sent {
    node_id: String,
    method: MergeMethod,
}

enum EnablePhase {
    Prepare(Box<Preparation>),
    Sent(Sent),
    Explain,
    Observe(MergeMethod),
}

/// Working data for turning auto-merge on.
pub struct Enabling(EnablePhase);

impl Merges for EnableAutoMerge {
    fn number(&self) -> u64 {
        self.number
    }

    fn methods(&self) -> &[MergeMethod] {
        &self.methods
    }

    fn workflow_changes(&self) -> WorkflowChanges {
        self.workflow_changes
    }

    fn check(&self, pull: &Candidate) -> Result<(), Failure<EnableAutoMergeRefusal>> {
        let Some(auto_merge) = &pull.auto_merge else {
            return Err(Failure::InvalidAnswer);
        };
        let refusal = if pull.merged {
            EnableAutoMergeRefusal::Merged
        } else if !pull.is_open() {
            EnableAutoMergeRefusal::Closed
        } else if pull.head.sha != self.head_sha {
            EnableAutoMergeRefusal::HeadMoved {
                head: pull.head.sha.clone(),
            }
        } else if let Some(on) = auto_merge {
            EnableAutoMergeRefusal::AlreadyOn {
                method: on.merge_method,
            }
        } else {
            return Ok(());
        };
        Err(Failure::Operation(refusal))
    }

    fn check_auto_merge_setting(
        allowed: Option<bool>,
    ) -> Result<(), Failure<EnableAutoMergeRefusal>> {
        if allowed == Some(false) {
            let refusal = EnableAutoMergeRefusal::NotAllowedByRepository;
            return Err(Failure::Operation(refusal));
        }
        Ok(())
    }

    fn refusal(obstacle: Obstacle) -> EnableAutoMergeRefusal {
        use EnableAutoMergeRefusal as Refusal;
        match obstacle {
            Obstacle::BaseChanged => Refusal::BaseChanged,
            Obstacle::MergeQueueRequired => Refusal::MergeQueueRequired,
            Obstacle::NoMethodAllowed { allowed } => Refusal::NoMethodAllowed { allowed },
            Obstacle::ChangesWorkflows { files } => Refusal::ChangesWorkflows { files },
            Obstacle::WorkflowChangesUnknown => Refusal::WorkflowChangesUnknown,
        }
    }
}

impl EnableAutoMerge {
    fn write(&self, sent: &Sent) -> HttpCall {
        let mut input = json!({
            "pullRequestId": sent.node_id,
            "expectedHeadOid": self.head_sha,
            "mergeMethod": sent.method.graphql_name(),
        });
        if let Some(fields) = input.as_object_mut() {
            let texts = [
                ("commitHeadline", &self.commit_title),
                ("commitBody", &self.commit_message),
            ];
            for (name, text) in texts {
                if let Some(text) = text {
                    fields.insert(name.into(), text.as_str().into());
                }
            }
        }
        let query = "mutation($input: EnablePullRequestAutoMergeInput!) { \
            enablePullRequestAutoMerge(input: $input) { \
            pullRequest { id autoMergeRequest { mergeMethod } } } }";
        mutation(query, json!({ "input": input }))
    }

    /// Reads the refusals that GitHub tells apart only in words.
    fn worded(answer: &HttpAnswer) -> Option<EnableAutoMergeRefusal> {
        if let Some(reason) = refused_for_workflows(answer) {
            return Some(EnableAutoMergeRefusal::WorkflowsNotPermitted { reason });
        }
        let says = answer.raw_refusal_message().to_ascii_lowercase();
        let ready = ["clean status", "unstable status", "has_hooks status"];
        if ready.iter().any(|status| says.contains(status)) {
            Some(EnableAutoMergeRefusal::ReadyToMerge)
        } else if says.contains("auto merge is not allowed")
            || says.contains("auto-merge is not allowed")
        {
            Some(EnableAutoMergeRefusal::NotAllowedByRepository)
        } else {
            None
        }
    }
}

/// Returns the pull request in a mutation's payload if it is the one asked for.
fn changed<'a>(payload: &'a Value, node_id: &str) -> Option<&'a Value> {
    payload
        .get("pullRequest")
        .filter(|pull| pull.get("id").and_then(Value::as_str) == Some(node_id))
}

impl Operation for EnableAutoMerge {
    const REQUEST_NAME: &'static str = "github-enable-auto-merge";
    const RESPONSE_NAME: &'static str = "github-auto-merge-enabled";
    const PERMISSION_SETS: &'static [Permissions] =
        &[WRITE_PULLS_AND_CONTENTS, ENABLE_WITH_WORKFLOWS];
    type Mode = Write;
    type Output = MergeMethod;
    type Refusal = EnableAutoMergeRefusal;
    type State = Enabling;

    fn repository(&self) -> &Repository {
        &self.repo
    }

    fn permissions(&self) -> Permissions {
        match self.workflow_changes {
            WorkflowChanges::Allow => ENABLE_WITH_WORKFLOWS,
            WorkflowChanges::Refuse => WRITE_PULLS_AND_CONTENTS,
        }
    }

    fn start(&self) -> (Enabling, Step<Self>) {
        let (preparation, step) = Preparation::start(self);
        (Enabling(EnablePhase::Prepare(Box::new(preparation))), step)
    }

    fn advance(&self, state: &mut Enabling, answer: &HttpAnswer) -> Step<Self> {
        match &mut state.0 {
            EnablePhase::Prepare(preparation) => match preparation.advance(self, answer) {
                Ok(Next::Read(call)) => Step::Read(call),
                Ok(Next::Write(pull, method)) => {
                    let sent = Sent {
                        node_id: pull.node_id,
                        method,
                    };
                    let write = self.write(&sent);
                    state.0 = EnablePhase::Sent(sent);
                    Step::Write(write)
                }
                Err(failure) => Step::Fail(failure),
            },
            EnablePhase::Sent(sent) => match mutated(answer, "enablePullRequestAutoMerge") {
                Mutated::Refused(failure) => {
                    Step::Refused(Self::worded(answer).map_or(failure, Failure::Operation))
                }
                Mutated::Payload(payload)
                    if changed(payload, &sent.node_id)
                        .and_then(|pull| pull.pointer("/autoMergeRequest/mergeMethod"))
                        .and_then(Value::as_str)
                        == Some(sent.method.graphql_name()) =>
                {
                    Step::Complete(sent.method)
                }
                _ => Step::Observe,
            },
            EnablePhase::Explain => {
                let pull = Candidate::read(answer, self.number);
                match pull.map(|pull| (self.check(&pull), pull.is_ready())) {
                    Some((Err(failure @ Failure::Operation(_)), _)) => Step::Refused(failure),
                    Some((Ok(()), true)) => {
                        Step::Refused(Failure::Operation(EnableAutoMergeRefusal::ReadyToMerge))
                    }
                    _ => Step::Fail(Failure::InvalidAnswer),
                }
            }
            EnablePhase::Observe(method) => match Candidate::read(answer, self.number) {
                // Either auto-merge or a person could have merged it.
                Some(pull) if pull.merged => Step::Indeterminate,
                Some(pull) => match &pull.auto_merge {
                    None => Step::Indeterminate,
                    Some(Some(on))
                        if on.merge_method == *method
                            && pull.is_open()
                            && pull.head.sha == self.head_sha =>
                    {
                        Step::Complete(*method)
                    }
                    Some(_) => Step::Absent,
                },
                None => Step::Indeterminate,
            },
        }
    }

    fn explain(
        &self,
        state: &mut Enabling,
        failure: &Failure<EnableAutoMergeRefusal>,
    ) -> Option<HttpCall> {
        matches!(failure, Failure::Refused { .. }).then(|| {
            state.0 = EnablePhase::Explain;
            get_pull(&self.repo, self.number)
        })
    }

    fn observe(&self, state: &mut Enabling) -> Step<Self> {
        let method = match &state.0 {
            EnablePhase::Sent(sent) => sent.method,
            EnablePhase::Observe(method) => *method,
            EnablePhase::Prepare(_) | EnablePhase::Explain => return Step::Indeterminate,
        };
        state.0 = EnablePhase::Observe(method);
        Step::Read(get_pull(&self.repo, self.number))
    }
}

/// A reason auto-merge was not turned off.
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DisableAutoMergeRefusal {
    /// The pull request was merged, so it is too late.
    Merged,
    /// The pull request was closed without merging.
    Closed,
    /// Auto-merge was already off.
    AlreadyOff,
}

/// Turns auto-merge off, so that GitHub no longer merges the pull request by itself.
///
/// After a lost reply, reads the pull request and counts the write as landed
/// if it is open with auto-merge off, whoever turned it off. If the pull
/// request was merged or closed meanwhile, the answer is
/// [Unknown](ganzir_github::WriteAnswer::Unknown). Sending the same write again is
/// harmless unless someone has deliberately turned auto-merge on since. It
/// answers [AlreadyOff](DisableAutoMergeRefusal::AlreadyOff) if the first one
/// landed.
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DisableAutoMerge {
    /// The base repository.
    pub repo: Repository,
    /// The pull request number.
    pub number: u64,
}

/// The outstanding step of turning auto-merge off.
pub enum Disabling {
    /// Reading the pull request before the write.
    Check,
    /// Waiting for the mutation's answer about this node ID.
    Sent(String),
    /// Reading why GitHub refused.
    Explain,
    /// Reading whether auto-merge is off after a lost answer.
    Observe,
}

impl DisableAutoMerge {
    fn check(&self, pull: &Candidate) -> Result<(), Failure<DisableAutoMergeRefusal>> {
        let refusal = if pull.merged {
            DisableAutoMergeRefusal::Merged
        } else if !pull.is_open() {
            DisableAutoMergeRefusal::Closed
        } else {
            match pull.auto_merge {
                None => return Err(Failure::InvalidAnswer),
                Some(Some(_)) => return Ok(()),
                Some(None) => DisableAutoMergeRefusal::AlreadyOff,
            }
        };
        Err(Failure::Operation(refusal))
    }
}

impl Operation for DisableAutoMerge {
    const REQUEST_NAME: &'static str = "github-disable-auto-merge";
    const RESPONSE_NAME: &'static str = "github-auto-merge-disabled";
    const PERMISSION_SETS: &'static [Permissions] = &[WRITE_PULLS_AND_CONTENTS];
    type Mode = Write;
    type Output = ();
    type Refusal = DisableAutoMergeRefusal;
    type State = Disabling;

    fn repository(&self) -> &Repository {
        &self.repo
    }

    fn permissions(&self) -> Permissions {
        WRITE_PULLS_AND_CONTENTS
    }

    fn start(&self) -> (Disabling, Step<Self>) {
        let read = get_pull(&self.repo, self.number);
        (Disabling::Check, start_at(&self.repo, read))
    }

    fn advance(&self, state: &mut Disabling, answer: &HttpAnswer) -> Step<Self> {
        let pull = || Candidate::read(answer, self.number);
        match state {
            Disabling::Check => {
                let Some(pull) = pull() else {
                    return Step::Fail(Failure::InvalidAnswer);
                };
                if let Err(failure) = self.check(&pull) {
                    return Step::Fail(failure);
                }
                let query = "mutation($id: ID!) { \
                    disablePullRequestAutoMerge(input: { pullRequestId: $id }) { \
                    pullRequest { id autoMergeRequest { mergeMethod } } } }";
                let write = mutation(query, json!({ "id": pull.node_id }));
                *state = Disabling::Sent(pull.node_id);
                Step::Write(write)
            }
            Disabling::Sent(node_id) => match mutated(answer, "disablePullRequestAutoMerge") {
                Mutated::Refused(failure) => Step::Refused(failure),
                Mutated::Payload(payload)
                    if changed(payload, node_id)
                        .and_then(|pull| pull.get("autoMergeRequest"))
                        .is_some_and(Value::is_null) =>
                {
                    Step::Complete(())
                }
                _ => Step::Observe,
            },
            Disabling::Explain => match pull().map(|pull| self.check(&pull)) {
                Some(Err(failure @ Failure::Operation(_))) => Step::Refused(failure),
                _ => Step::Fail(Failure::InvalidAnswer),
            },
            Disabling::Observe => match pull() {
                Some(pull) if pull.is_open() => match pull.auto_merge {
                    Some(None) => Step::Complete(()),
                    Some(Some(_)) => Step::Absent,
                    None => Step::Indeterminate,
                },
                _ => Step::Indeterminate,
            },
        }
    }

    fn explain(
        &self,
        state: &mut Disabling,
        failure: &Failure<DisableAutoMergeRefusal>,
    ) -> Option<HttpCall> {
        matches!(failure, Failure::Refused { .. }).then(|| {
            *state = Disabling::Explain;
            get_pull(&self.repo, self.number)
        })
    }

    fn observe(&self, state: &mut Disabling) -> Step<Self> {
        *state = Disabling::Observe;
        Step::Read(get_pull(&self.repo, self.number))
    }
}
