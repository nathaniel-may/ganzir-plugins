//! Move a pull request in and out of draft and check its flag after an ambiguous answer.

use alloc::{format, string::String};
use ganzir_github::{Failure, HttpAnswer, Operation, Permissions, Repository, Step, Write};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{
    WRITE_PULLS_AND_CONTENTS, get_pull,
    graphql::{Mutated, mutated, mutation},
    read_json, start_at,
};

/// A precondition that prevented a ready-for-review mutation.
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MarkReadyRefusal {
    /// The pull request was already ready for review.
    AlreadyReady,
}

/// Marks a draft pull request ready for review using a GraphQL mutation.
///
/// GitHub also requires Contents write permission for this mutation. After
/// an ambiguous answer a ready flag is evidence of success only if this
/// application controls the draft transition during the Request. Sending the
/// same write again is harmless unless someone has deliberately converted the
/// pull request back to draft since. It answers
/// [AlreadyReady](MarkReadyRefusal::AlreadyReady) if the first one landed.
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MarkReady {
    /// The base repository.
    pub repo: Repository,
    /// The pull request number.
    pub number: u64,
}

/// A precondition that prevented converting a pull request to draft.
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConvertToDraftRefusal {
    /// The pull request was already a draft.
    AlreadyDraft,
}

/// Converts a pull request to draft using a GraphQL mutation.
///
/// GitHub documents no permissions for this mutation. This operation asks for
/// the same ones as [MarkReady], including Contents write.
///
/// After a lost reply, reads the pull request and counts the write as landed
/// if it is a draft. That assumes nobody else changes the draft flag
/// during the Request. Sending the same write again is harmless unless someone
/// has deliberately marked the pull request ready since. It answers
/// [AlreadyDraft](ConvertToDraftRefusal::AlreadyDraft) if the first one landed.
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConvertToDraft {
    /// The base repository.
    pub repo: Repository,
    /// The pull request number.
    pub number: u64,
}

/// The outstanding step of a change to the draft flag.
pub enum Flagging {
    /// Reading the node ID and initial draft flag.
    Baseline,
    /// Waiting for the mutation answer.
    Mutation(String),
    /// Waiting for confirmation of the observed flag.
    Observe(String),
}

#[derive(Deserialize)]
struct Draft {
    number: u64,
    node_id: String,
    draft: bool,
}

/// A mutation that sets the draft flag to one value.
trait DraftFlag: Operation<State = Flagging, Output = (), Mode = Write> {
    /// The flag's value once the mutation landed.
    const DRAFT: bool;
    /// The GraphQL mutation's name.
    const MUTATION: &'static str;

    fn number(&self) -> u64;
    fn already() -> Self::Refusal;

    fn begin(&self) -> (Flagging, Step<Self>) {
        let read = get_pull(self.repository(), self.number());
        (Flagging::Baseline, start_at(self.repository(), read))
    }

    fn read(&self, answer: &HttpAnswer) -> Option<Draft> {
        read_json::<Draft>(answer)
            .filter(|pull| pull.number == self.number() && !pull.node_id.is_empty())
    }

    fn flag(&self, state: &mut Flagging, answer: &HttpAnswer) -> Step<Self> {
        match state {
            Flagging::Baseline => match self.read(answer) {
                Some(pull) if pull.draft == Self::DRAFT => {
                    Step::Fail(Failure::Operation(Self::already()))
                }
                Some(pull) => {
                    let query = format!(
                        "mutation($id: ID!) {{ {}(input: {{ pullRequestId: $id }}) {{ pullRequest {{ id isDraft }} }} }}",
                        Self::MUTATION
                    );
                    let call = mutation(&query, json!({ "id": pull.node_id }));
                    *state = Flagging::Mutation(pull.node_id);
                    Step::Write(call)
                }
                None => Step::Fail(Failure::InvalidAnswer),
            },
            Flagging::Mutation(node_id) => match mutated(answer, Self::MUTATION) {
                Mutated::Refused(failure) => Step::Refused(failure),
                Mutated::Payload(payload)
                    if payload.pointer("/pullRequest/id").and_then(Value::as_str)
                        == Some(node_id)
                        && payload
                            .pointer("/pullRequest/isDraft")
                            .and_then(Value::as_bool)
                            == Some(Self::DRAFT) =>
                {
                    Step::Complete(())
                }
                _ => Step::Observe,
            },
            Flagging::Observe(node_id) => match self.read(answer) {
                Some(pull) if pull.node_id == *node_id => {
                    if pull.draft == Self::DRAFT {
                        Step::Complete(())
                    } else {
                        Step::Absent
                    }
                }
                _ => Step::Indeterminate,
            },
        }
    }

    fn look(&self, state: &mut Flagging) -> Step<Self> {
        match state {
            Flagging::Mutation(node_id) => *state = Flagging::Observe(core::mem::take(node_id)),
            Flagging::Observe(_) => {}
            Flagging::Baseline => return Step::Indeterminate,
        }
        Step::Read(get_pull(self.repository(), self.number()))
    }
}

macro_rules! draft_operation {
    (
        $operation:ty, $refusal:ty, $already:expr, $mutation:literal, $draft:literal,
        [$request:literal, $response:literal]
    ) => {
        impl Operation for $operation {
            const REQUEST_NAME: &'static str = $request;
            const RESPONSE_NAME: &'static str = $response;
            const PERMISSION_SETS: &'static [Permissions] = &[WRITE_PULLS_AND_CONTENTS];
            type Mode = Write;
            type Output = ();
            type Refusal = $refusal;
            type State = Flagging;

            fn repository(&self) -> &Repository {
                &self.repo
            }

            fn permissions(&self) -> Permissions {
                WRITE_PULLS_AND_CONTENTS
            }

            fn start(&self) -> (Flagging, Step<Self>) {
                self.begin()
            }

            fn advance(&self, state: &mut Flagging, answer: &HttpAnswer) -> Step<Self> {
                self.flag(state, answer)
            }

            fn observe(&self, state: &mut Flagging) -> Step<Self> {
                self.look(state)
            }
        }

        impl DraftFlag for $operation {
            const DRAFT: bool = $draft;
            const MUTATION: &'static str = $mutation;

            fn number(&self) -> u64 {
                self.number
            }

            fn already() -> $refusal {
                $already
            }
        }
    };
}

draft_operation!(
    MarkReady,
    MarkReadyRefusal,
    MarkReadyRefusal::AlreadyReady,
    "markPullRequestReadyForReview",
    false,
    [
        "github-mark-pull-request-ready",
        "github-pull-request-marked-ready"
    ]
);

draft_operation!(
    ConvertToDraft,
    ConvertToDraftRefusal,
    ConvertToDraftRefusal::AlreadyDraft,
    "convertPullRequestToDraft",
    true,
    [
        "github-convert-pull-request-to-draft",
        "github-pull-request-converted-to-draft"
    ]
);
