//! Request reviews from users and teams, and withdraw those requests.

use alloc::{format, string::String, vec::Vec};
use ganzir_github::{Failure, HttpCall, Method, Repository};
use serde_json::{Value, json};

use crate::{
    members::{missing, names, present},
    pull_path, send,
    setting::{Reading, Setting, is_pull, setting_operation, unless_refused},
};

/// A reason reviews were not requested from everyone named.
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RequestReviewersRefusal {
    /// The Request named no users and no teams.
    NobodyNamed,
    /// GitHub accepted the write without requesting these reviews.
    ///
    /// Reviews were requested from everyone else named.
    NotRequested {
        /// The logins that aren't requested reviewers.
        users: Vec<String>,
        /// The slugs of the teams that aren't requested reviewers.
        teams: Vec<String>,
    },
}

/// Requests reviews from users and teams.
///
/// GitHub refuses a user who isn't a collaborator as
/// [Failure::Refused](ganzir_github::Failure::Refused).
///
/// After a lost reply, reads the pull request and counts the write as landed
/// if everyone named is a requested reviewer, whoever asked them. Someone who
/// reviews at once is no longer a requested reviewer, which leaves the
/// result unknown. Sending the same write again leaves pending requests in
/// place. It asks anyone who has reviewed meanwhile to review again, and
/// GitHub may notify people twice.
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RequestReviewers {
    /// The base repository.
    pub repo: Repository,
    /// The pull request number.
    pub number: u64,
    /// The logins of the users to ask.
    pub users: Vec<String>,
    /// The slugs of the teams to ask, without the organization.
    pub teams: Vec<String>,
}

setting_operation!(
    RequestReviewers,
    (),
    RequestReviewersRefusal,
    [
        "github-request-pull-request-reviewers",
        "github-pull-request-reviewers-requested"
    ]
);

impl Setting for RequestReviewers {
    const CHECKS: bool = false;

    fn number(&self) -> u64 {
        self.number
    }

    fn complete(&self) -> Result<(), Failure<RequestReviewersRefusal>> {
        if self.users.is_empty() && self.teams.is_empty() {
            return Err(Failure::Operation(RequestReviewersRefusal::NobodyNamed));
        }
        Ok(())
    }

    fn write(&self) -> HttpCall {
        call(
            Method::Post,
            &self.repo,
            self.number,
            &self.users,
            &self.teams,
        )
    }

    fn answered(&self, body: &Value) -> Reading<Self> {
        let Some((users, teams)) = requested(body, self.number) else {
            return Reading::Unreadable;
        };
        let (users, teams) = (missing(&self.users, &users), missing(&self.teams, &teams));
        if users.is_empty() && teams.is_empty() {
            Reading::Holds(())
        } else {
            Reading::Refused(RequestReviewersRefusal::NotRequested { users, teams })
        }
    }

    fn observed(&self, body: &Value) -> Reading<Self> {
        unless_refused(self.answered(body))
    }
}

/// A reason review requests were not all withdrawn.
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RemoveReviewersRefusal {
    /// The Request named no users and no teams.
    NobodyNamed,
    /// GitHub accepted the write but these reviews are still requested.
    ///
    /// Everyone else named is no longer a requested reviewer.
    StillRequested {
        /// The logins that are still requested reviewers.
        users: Vec<String>,
        /// The slugs of the teams that are still requested reviewers.
        teams: Vec<String>,
    },
}

/// Withdraws review requests from users and teams.
///
/// Someone who wasn't a requested reviewer counts as removed.
///
/// After a lost reply, reads the pull request and counts the write as landed
/// if nobody named is a requested reviewer. That also holds if they reviewed
/// or someone else withdrew the requests. Sending the same write again is
/// harmless unless someone has deliberately asked the same reviewers since.
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoveReviewerRequests {
    /// The base repository.
    pub repo: Repository,
    /// The pull request number.
    pub number: u64,
    /// The logins of the users to remove.
    pub users: Vec<String>,
    /// The slugs of the teams to remove, without the organization.
    pub teams: Vec<String>,
}

setting_operation!(
    RemoveReviewerRequests,
    (),
    RemoveReviewersRefusal,
    [
        "github-remove-pull-request-reviewers",
        "github-pull-request-reviewers-removed"
    ]
);

impl Setting for RemoveReviewerRequests {
    const CHECKS: bool = false;

    fn number(&self) -> u64 {
        self.number
    }

    fn complete(&self) -> Result<(), Failure<RemoveReviewersRefusal>> {
        if self.users.is_empty() && self.teams.is_empty() {
            return Err(Failure::Operation(RemoveReviewersRefusal::NobodyNamed));
        }
        Ok(())
    }

    fn write(&self) -> HttpCall {
        call(
            Method::Delete,
            &self.repo,
            self.number,
            &self.users,
            &self.teams,
        )
    }

    fn answered(&self, body: &Value) -> Reading<Self> {
        let Some((users, teams)) = requested(body, self.number) else {
            return Reading::Unreadable;
        };
        let (users, teams) = (present(&self.users, &users), present(&self.teams, &teams));
        if users.is_empty() && teams.is_empty() {
            Reading::Holds(())
        } else {
            Reading::Refused(RemoveReviewersRefusal::StillRequested { users, teams })
        }
    }

    fn observed(&self, body: &Value) -> Reading<Self> {
        unless_refused(self.answered(body))
    }
}

fn call(
    method: Method,
    repo: &Repository,
    number: u64,
    users: &[String],
    teams: &[String],
) -> HttpCall {
    send(
        method,
        format!("{}/requested_reviewers", pull_path(repo, number)),
        json!({ "reviewers": users, "team_reviewers": teams }),
    )
}

fn requested(pull: &Value, number: u64) -> Option<(Vec<String>, Vec<String>)> {
    if !is_pull(pull, number) {
        return None;
    }
    Some((
        names(pull.get("requested_reviewers"), "login")?,
        names(pull.get("requested_teams"), "slug")?,
    ))
}
