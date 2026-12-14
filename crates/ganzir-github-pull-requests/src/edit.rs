//! Change a pull request's title and description.

use alloc::string::String;
use ganzir_github::{Failure, HttpCall, Method, Repository};
use serde::Deserialize;
use serde_json::{Map, Value};

use crate::{
    PullRequest, pull_path, send,
    setting::{Reading, Setting, is_pull, setting_operation, unless_refused},
};

/// A reason an edit did not take effect in full.
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EditRefusal {
    /// The Request named neither a title nor a description.
    NothingToChange,
    /// GitHub accepted the write but the pull request has other text.
    ///
    /// A field that isn't marked here either has the requested text or wasn't named.
    NotApplied {
        /// Whether the title differs from the one requested.
        title: bool,
        /// Whether the description differs from the one requested.
        body: bool,
    },
}

/// Changes a pull request's title, its description or both.
///
/// Answers with the pull request as GitHub stored it. The title can differ from
/// the Request in surrounding whitespace, and the description in its line
/// endings and in spaces or blank lines at its end.
///
/// After a lost reply, reads the pull request and counts the edit as landed
/// if every named field has the requested text. That assumes nobody else
/// makes the same edit, or a further one, meanwhile. A further edit leaves the
/// result unknown. Sending the same edit again is harmless unless someone
/// else has edited the text since, whose change it would overwrite.
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditPullRequest {
    /// The base repository.
    pub repo: Repository,
    /// The pull request number.
    pub number: u64,
    /// The new title, or None to keep the current one.
    pub title: Option<String>,
    /// The new description, or None to keep the current one.
    ///
    /// Empty text clears the description.
    pub body: Option<String>,
}

setting_operation!(
    EditPullRequest,
    PullRequest,
    EditRefusal,
    ["github-edit-pull-request", "github-pull-request-edited"]
);

impl Setting for EditPullRequest {
    const CHECKS: bool = false;

    fn number(&self) -> u64 {
        self.number
    }

    fn complete(&self) -> Result<(), Failure<EditRefusal>> {
        if self.title.is_none() && self.body.is_none() {
            return Err(Failure::Operation(EditRefusal::NothingToChange));
        }
        Ok(())
    }

    fn write(&self) -> HttpCall {
        let mut fields = Map::new();
        for (name, text) in [("title", &self.title), ("body", &self.body)] {
            if let Some(text) = text {
                fields.insert(name.into(), Value::String(text.clone()));
            }
        }
        patch(&self.repo, self.number, Value::Object(fields))
    }

    fn answered(&self, body: &Value) -> Reading<Self> {
        let Some(pull) = read_pull(body, self.number) else {
            return Reading::Unreadable;
        };
        let title = self
            .title
            .as_ref()
            .is_some_and(|title| title.trim() != pull.title.trim());
        let body = self
            .body
            .as_ref()
            .is_some_and(|body| tidied(body) != tidied(pull.body.as_deref().unwrap_or_default()));
        if title || body {
            Reading::Refused(EditRefusal::NotApplied { title, body })
        } else {
            Reading::Holds(pull)
        }
    }

    fn observed(&self, body: &Value) -> Reading<Self> {
        unless_refused(self.answered(body))
    }
}

/// Returns a description without the differences GitHub introduces when it stores one.
fn tidied(body: &str) -> String {
    let body = body.replace("\r\n", "\n").replace('\r', "\n");
    body.trim_end_matches([' ', '\n']).into()
}

pub(crate) fn patch(repo: &Repository, number: u64, fields: Value) -> HttpCall {
    send(Method::Patch, pull_path(repo, number), fields)
}

pub(crate) fn read_pull(body: &Value, number: u64) -> Option<PullRequest> {
    is_pull(body, number)
        .then(|| PullRequest::deserialize(body).ok())
        .flatten()
}
