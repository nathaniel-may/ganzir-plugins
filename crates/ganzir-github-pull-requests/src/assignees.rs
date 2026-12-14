//! Assign users to a pull request and unassign them.

use alloc::{format, string::String, vec::Vec};
use ganzir_github::{Failure, HttpCall, Method, Repository};
use serde_json::{Value, json};

use crate::{
    issue_path,
    members::{missing, names, present},
    send,
    setting::{Reading, Setting, is_pull, setting_operation, unless_refused},
};

/// A reason users were not all assigned.
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AddAssigneesRefusal {
    /// The Request named no users.
    NobodyNamed,
    /// GitHub accepted the write without assigning these users.
    ///
    /// GitHub ignores users who can't be assigned and anyone past its limit of
    /// 10 assignees. Everyone else named is assigned.
    NotAssigned {
        /// The logins that aren't assigned.
        users: Vec<String>,
    },
}

/// Assigns users to a pull request, keeping those already assigned.
///
/// After a lost reply, reads the pull request and counts the write as landed
/// if everyone named is assigned, whoever assigned them. If GitHub ignored some
/// of them the result stays unknown. Sending the same write again is harmless
/// unless someone has deliberately unassigned the same users since.
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AddAssignees {
    /// The base repository.
    pub repo: Repository,
    /// The pull request number.
    pub number: u64,
    /// The logins of the users to assign.
    pub users: Vec<String>,
}

setting_operation!(
    AddAssignees,
    (),
    AddAssigneesRefusal,
    [
        "github-add-pull-request-assignees",
        "github-pull-request-assignees-added"
    ]
);

impl Setting for AddAssignees {
    const CHECKS: bool = true;

    fn number(&self) -> u64 {
        self.number
    }

    fn complete(&self) -> Result<(), Failure<AddAssigneesRefusal>> {
        if self.users.is_empty() {
            return Err(Failure::Operation(AddAssigneesRefusal::NobodyNamed));
        }
        Ok(())
    }

    fn write(&self) -> HttpCall {
        call(Method::Post, &self.repo, self.number, &self.users)
    }

    fn answered(&self, body: &Value) -> Reading<Self> {
        match assigned(body, self.number).map(|actual| missing(&self.users, &actual)) {
            None => Reading::Unreadable,
            Some(users) if users.is_empty() => Reading::Holds(()),
            Some(users) => Reading::Refused(AddAssigneesRefusal::NotAssigned { users }),
        }
    }

    fn observed(&self, body: &Value) -> Reading<Self> {
        unless_refused(self.answered(body))
    }
}

/// A reason users were not all unassigned.
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RemoveAssigneesRefusal {
    /// The Request named no users.
    NobodyNamed,
    /// GitHub accepted the write but these users are still assigned.
    ///
    /// Everyone else named is no longer assigned.
    StillAssigned {
        /// The logins that are still assigned.
        users: Vec<String>,
    },
}

/// Unassigns users from a pull request.
///
/// Someone who wasn't assigned counts as removed.
///
/// After a lost reply, reads the pull request and counts the write as landed
/// if nobody named is assigned, whoever unassigned them. Sending the same write
/// again is harmless unless someone has deliberately assigned the same
/// users since.
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoveAssignees {
    /// The base repository.
    pub repo: Repository,
    /// The pull request number.
    pub number: u64,
    /// The logins of the users to unassign.
    pub users: Vec<String>,
}

setting_operation!(
    RemoveAssignees,
    (),
    RemoveAssigneesRefusal,
    [
        "github-remove-pull-request-assignees",
        "github-pull-request-assignees-removed"
    ]
);

impl Setting for RemoveAssignees {
    const CHECKS: bool = true;

    fn number(&self) -> u64 {
        self.number
    }

    fn complete(&self) -> Result<(), Failure<RemoveAssigneesRefusal>> {
        if self.users.is_empty() {
            return Err(Failure::Operation(RemoveAssigneesRefusal::NobodyNamed));
        }
        Ok(())
    }

    fn write(&self) -> HttpCall {
        call(Method::Delete, &self.repo, self.number, &self.users)
    }

    fn answered(&self, body: &Value) -> Reading<Self> {
        match assigned(body, self.number).map(|actual| present(&self.users, &actual)) {
            None => Reading::Unreadable,
            Some(users) if users.is_empty() => Reading::Holds(()),
            Some(users) => Reading::Refused(RemoveAssigneesRefusal::StillAssigned { users }),
        }
    }

    fn observed(&self, body: &Value) -> Reading<Self> {
        unless_refused(self.answered(body))
    }
}

fn call(method: Method, repo: &Repository, number: u64, users: &[String]) -> HttpCall {
    send(
        method,
        format!("{}/assignees", issue_path(repo, number)),
        json!({ "assignees": users }),
    )
}

// The write answers with an issue and the read with a pull request. Both carry
// the same number and list of assignees.
fn assigned(body: &Value, number: u64) -> Option<Vec<String>> {
    is_pull(body, number)
        .then(|| names(body.get("assignees"), "login"))
        .flatten()
}
