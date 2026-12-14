//! Put existing labels on a pull request and take them off.

use alloc::{format, string::String, vec::Vec};
use ganzir_github::{
    Failure, HttpAnswer, HttpCall, Method, Operation, Permissions, Repository, Step, Write,
};
use serde_json::{Value, json};

use crate::{
    WRITE_PULLS, encode, get_pull, issue_path,
    members::{has, missing, names},
    repo_path,
    setting::{Reading, Setting, is_pull, setting_operation, unless_refused},
    start_at,
};

/// A reason labels were not all added.
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AddLabelsRefusal {
    /// The Request named no labels.
    NothingNamed,
    /// The repository has no such labels, so none were added.
    NoSuchLabels {
        /// The labels the repository lacks.
        labels: Vec<String>,
    },
    /// GitHub accepted the write without adding these labels.
    ///
    /// The pull request has every other label named.
    NotAdded {
        /// The labels the pull request lacks.
        labels: Vec<String>,
    },
}

/// Adds existing labels to a pull request, keeping those it has.
///
/// GitHub doesn't document what happens to a label the repository lacks. This
/// operation looks up each label first and adds none if one is missing, so it
/// doesn't create labels by accident. A label deleted between the lookup and
/// the write escapes that check.
///
/// After a lost reply, reads the pull request and counts the write as landed
/// if it has every label named, whoever added them. Sending the same write
/// again is harmless unless someone has deliberately removed the same labels since.
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AddLabels {
    /// The base repository.
    pub repo: Repository,
    /// The pull request number.
    pub number: u64,
    /// The names of the labels to add.
    pub labels: Vec<String>,
}

/// The outstanding step of adding labels.
pub enum Adding {
    /// Reading the labels the pull request has.
    Check,
    /// Looking up the last of the remaining labels.
    Lookup {
        /// The labels still to look up.
        remaining: Vec<String>,
        /// The labels the repository lacks.
        unknown: Vec<String>,
    },
    /// Waiting for the answer to the write.
    Write,
    /// Reading the labels back after a lost answer.
    Observe,
}

impl Operation for AddLabels {
    const REQUEST_NAME: &'static str = "github-add-pull-request-labels";
    const RESPONSE_NAME: &'static str = "github-pull-request-labels-added";
    const PERMISSION_SETS: &'static [Permissions] = &[WRITE_PULLS];
    type Mode = Write;
    type Output = ();
    type Refusal = AddLabelsRefusal;
    type State = Adding;

    fn repository(&self) -> &Repository {
        &self.repo
    }

    fn permissions(&self) -> Permissions {
        WRITE_PULLS
    }

    fn start(&self) -> (Adding, Step<Self>) {
        let step = if self.labels.is_empty() {
            Step::Fail(Failure::Operation(AddLabelsRefusal::NothingNamed))
        } else if !self.labels.iter().all(|label| addressable(label)) {
            Step::Fail(Failure::InvalidStep)
        } else {
            start_at(&self.repo, get_pull(&self.repo, self.number))
        };
        (Adding::Check, step)
    }

    fn advance(&self, state: &mut Adding, answer: &HttpAnswer) -> Step<Self> {
        match state {
            Adding::Check => {
                let Some(current) = on_pull(&answer.body, self.number) else {
                    return Step::Fail(Failure::InvalidAnswer);
                };
                *state = Adding::Lookup {
                    remaining: missing(&self.labels, &current),
                    unknown: Vec::new(),
                };
                self.look_up(state)
            }
            Adding::Lookup { remaining, .. } => {
                let found = answer.body.get("name").and_then(Value::as_str);
                let asked = remaining.pop();
                match (found, asked) {
                    (Some(found), Some(asked)) if has(&[found.into()], &asked) => {
                        self.look_up(state)
                    }
                    _ => Step::Fail(Failure::InvalidAnswer),
                }
            }
            Adding::Write => self.compare(names(Some(&answer.body), "name")).answered(),
            Adding::Observe => {
                unless_refused(self.compare(on_pull(&answer.body, self.number))).observed()
            }
        }
    }

    fn on_read_refusal(&self, state: &mut Adding, answer: &HttpAnswer) -> Option<Step<Self>> {
        let Adding::Lookup { remaining, unknown } = state else {
            return None;
        };
        if answer.status != 404 {
            return None;
        }
        unknown.extend(remaining.pop());
        Some(self.look_up(state))
    }

    fn observe(&self, state: &mut Adding) -> Step<Self> {
        *state = Adding::Observe;
        Step::Read(get_pull(&self.repo, self.number))
    }
}

impl AddLabels {
    /// Looks up the next label, or adds them all once every one is known.
    fn look_up(&self, state: &mut Adding) -> Step<Self> {
        let Adding::Lookup { remaining, unknown } = state else {
            return Step::Fail(Failure::InvalidStep);
        };
        if let Some(label) = remaining.last() {
            return Step::Read(HttpCall::get(format!(
                "{}/labels/{}",
                repo_path(&self.repo),
                encode(label)
            )));
        }
        if !unknown.is_empty() {
            unknown.reverse();
            return Step::Fail(Failure::Operation(AddLabelsRefusal::NoSuchLabels {
                labels: core::mem::take(unknown),
            }));
        }
        *state = Adding::Write;
        Step::Write(HttpCall::post(
            labels_path(&self.repo, self.number),
            json!({ "labels": self.labels }),
        ))
    }

    fn compare(&self, actual: Option<Vec<String>>) -> Reading<Self> {
        match actual.map(|actual| missing(&self.labels, &actual)) {
            None => Reading::Unreadable,
            Some(labels) if labels.is_empty() => Reading::Holds(()),
            Some(labels) => Reading::Refused(AddLabelsRefusal::NotAdded { labels }),
        }
    }
}

/// A reason a label was not removed.
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RemoveLabelRefusal {
    /// The pull request doesn't have the label.
    NotPresent,
    /// GitHub accepted the write but the pull request still has the label.
    StillPresent,
}

/// Takes one label off a pull request.
///
/// After a lost reply, reads the pull request and counts the write as landed
/// if the label is gone, whoever removed it. Sending the same write again is
/// harmless unless someone has deliberately added the label since. It answers
/// [NotPresent](RemoveLabelRefusal::NotPresent) if the first one landed.
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoveLabel {
    /// The base repository.
    pub repo: Repository,
    /// The pull request number.
    pub number: u64,
    /// The name of the label to remove.
    pub label: String,
}

setting_operation!(
    RemoveLabel,
    (),
    RemoveLabelRefusal,
    [
        "github-remove-pull-request-label",
        "github-pull-request-label-removed"
    ],
    fn on_write_refusal(
        &self,
        _: &mut Self::State,
        answer: &HttpAnswer,
    ) -> Option<RemoveLabelRefusal> {
        // The read before the write found the pull request, so only the label can be missing.
        (answer.status == 404).then_some(RemoveLabelRefusal::NotPresent)
    }
);

impl Setting for RemoveLabel {
    const CHECKS: bool = true;

    fn number(&self) -> u64 {
        self.number
    }

    fn complete(&self) -> Result<(), Failure<RemoveLabelRefusal>> {
        if addressable(&self.label) {
            Ok(())
        } else {
            Err(Failure::InvalidStep)
        }
    }

    fn check(&self, pull: &Value) -> Result<(), Failure<RemoveLabelRefusal>> {
        match on_pull(pull, self.number) {
            Some(labels) if has(&labels, &self.label) => Ok(()),
            Some(_) => Err(Failure::Operation(RemoveLabelRefusal::NotPresent)),
            None => Err(Failure::InvalidAnswer),
        }
    }

    fn write(&self) -> HttpCall {
        HttpCall {
            method: Method::Delete,
            path: format!(
                "{}/{}",
                labels_path(&self.repo, self.number),
                encode(&self.label)
            ),
            body: None,
        }
    }

    fn answered(&self, body: &Value) -> Reading<Self> {
        self.compare(names(Some(body), "name"))
    }

    fn observed(&self, body: &Value) -> Reading<Self> {
        unless_refused(self.compare(on_pull(body, self.number)))
    }
}

impl RemoveLabel {
    fn compare(&self, actual: Option<Vec<String>>) -> Reading<Self> {
        match actual {
            None => Reading::Unreadable,
            Some(labels) if has(&labels, &self.label) => {
                Reading::Refused(RemoveLabelRefusal::StillPresent)
            }
            Some(_) => Reading::Holds(()),
        }
    }
}

/// Whether a label's path can name only that label.
///
/// Removing an empty name would address every label on the pull request, and a
/// dot segment would address another resource.
fn addressable(label: &str) -> bool {
    !matches!(label, "" | "." | "..")
}

fn labels_path(repo: &Repository, number: u64) -> String {
    format!("{}/labels", issue_path(repo, number))
}

fn on_pull(pull: &Value, number: u64) -> Option<Vec<String>> {
    is_pull(pull, number)
        .then(|| names(pull.get("labels"), "name"))
        .flatten()
}
