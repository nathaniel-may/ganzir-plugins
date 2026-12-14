//! Name the states GitHub gives workflow runs, check runs and commit statuses.

use alloc::{string::String, vec::Vec};

/// Where a check has got to.
///
/// GitHub describes a check by a status and, once it has completed, a
/// conclusion. This type covers both, for all three kinds of check.
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum CheckState {
    /// It hasn't finished.
    Pending(PendingState),
    /// It finished with this result.
    Finished(CheckResult),
    /// It completed, and GitHub gave no conclusion.
    NoResult,
    /// GitHub gave a state this crate doesn't know, shown in lower case.
    ///
    /// For a check run it can be a status or a conclusion, because GitHub
    /// counts check runs by the two together.
    Unknown(String),
}

/// Why a check hasn't finished.
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum PendingState {
    /// It was asked for and not queued yet.
    Requested,
    /// It waits for a machine.
    Queued,
    /// It is running.
    InProgress,
    /// It was reported as pending.
    Pending,
    /// It waits for a deployment protection rule, such as an approval.
    Waiting,
    /// It is a required commit status that nobody has reported yet.
    Expected,
    /// A workflow run hasn't completed, in a status this crate doesn't know.
    Other(String),
}

/// How a check finished, among the results this crate knows.
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[allow(missing_docs, reason = "GitHub's own names say it all")]
pub enum CheckResult {
    Success,
    Skipped,
    Neutral,
    Failure,
    /// A commit status reported an error instead of a failure.
    Error,
    Cancelled,
    TimedOut,
    ActionRequired,
    /// GitHub gave up on a check that stayed unfinished for two weeks.
    Stale,
    StartupFailure,
}

impl CheckState {
    /// Reads the status and conclusion of a workflow run or check suite.
    pub(crate) fn of_run(status: &str, conclusion: Option<&str>) -> Self {
        let status = status.to_ascii_lowercase();
        if status == COMPLETED {
            Self::concluded(conclusion)
        } else {
            Self::Pending(pending(&status).unwrap_or(PendingState::Other(status)))
        }
    }

    /// Reads the status and conclusion of a check run.
    pub(crate) fn of_check_run(status: &str, conclusion: Option<&str>) -> Self {
        if status.eq_ignore_ascii_case(COMPLETED) {
            Self::concluded(conclusion)
        } else {
            Self::counted(status)
        }
    }

    /// Reads the one word GitHub counts check runs by, or sums them up with.
    pub(crate) fn counted(state: &str) -> Self {
        let state = state.to_ascii_lowercase();
        match pending(&state) {
            Some(pending) => Self::Pending(pending),
            None if state == COMPLETED => Self::NoResult,
            None => Self::concluded(Some(&state)),
        }
    }

    /// Reads a commit status, which is pending or has a result.
    pub(crate) fn of_status(state: &str) -> Self {
        if state.eq_ignore_ascii_case("pending") {
            Self::Pending(PendingState::Pending)
        } else {
            Self::concluded(Some(state))
        }
    }

    fn concluded(conclusion: Option<&str>) -> Self {
        let Some(conclusion) = conclusion else {
            return Self::NoResult;
        };
        let conclusion = conclusion.to_ascii_lowercase();
        Self::Finished(match conclusion.as_str() {
            "success" => CheckResult::Success,
            "skipped" => CheckResult::Skipped,
            "neutral" => CheckResult::Neutral,
            "failure" => CheckResult::Failure,
            "error" => CheckResult::Error,
            "cancelled" => CheckResult::Cancelled,
            "timed_out" => CheckResult::TimedOut,
            "action_required" => CheckResult::ActionRequired,
            "stale" => CheckResult::Stale,
            "startup_failure" => CheckResult::StartupFailure,
            _ => return Self::Unknown(conclusion),
        })
    }

    /// Returns whether the check hasn't finished.
    pub fn is_pending(&self) -> bool {
        matches!(self, Self::Pending(_))
    }

    /// Returns whether the check finished with this result.
    pub fn is(&self, result: CheckResult) -> bool {
        *self == Self::Finished(result)
    }
}

/// The status both of GitHub's APIs give a check that has a conclusion.
const COMPLETED: &str = "completed";

fn pending(status: &str) -> Option<PendingState> {
    Some(match status {
        "requested" => PendingState::Requested,
        "queued" => PendingState::Queued,
        "in_progress" => PendingState::InProgress,
        "pending" => PendingState::Pending,
        "waiting" => PendingState::Waiting,
        "expected" => PendingState::Expected,
        _ => return None,
    })
}

/// How many check runs are in one state.
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StateCount {
    /// The state.
    pub state: CheckState,
    /// The number of check runs in it, never zero.
    pub count: u64,
}

/// Adds up states into one entry each, in a fixed order, leaving out zeros.
pub(crate) fn tally(states: impl IntoIterator<Item = (CheckState, u64)>) -> Vec<StateCount> {
    let mut counts = alloc::collections::BTreeMap::<CheckState, u64>::new();
    for (state, count) in states {
        let total = counts.entry(state).or_default();
        *total = total.saturating_add(count);
    }
    counts
        .into_iter()
        .filter(|(_, count)| *count > 0)
        .map(|(state, count)| StateCount { state, count })
        .collect()
}
