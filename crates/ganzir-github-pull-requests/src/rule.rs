//! Decide whether a pull request's checks are good enough.

use alloc::{
    boxed::Box,
    collections::{BTreeMap, BTreeSet},
    string::String,
    vec::Vec,
};
use core::fmt::Debug;

use crate::{
    CheckResult, CheckRun, CheckState, Checks, CommitStatus, Incomplete, StateCount, WorkflowRun,
    supersede::{Supersession, fails_rollup, supersede},
};

/// What a rule makes of the checks it was shown.
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict<W, R> {
    /// The checks are good enough.
    GoodEnough,
    /// They aren't yet, and later checks can still change that.
    NotYet(W),
    /// They aren't, and waiting won't change that.
    Never(R),
}

/// An application's rule for when checks are good enough.
///
/// Implementations are pure. The same checks and time always give the same
/// verdict. A rule judges only the checks. Whether the pull request is still
/// open and at the expected head is up to whoever applies the rule, and
/// [WaitForChecks](crate::WaitForChecks) sees to both.
///
/// A read can be [incomplete](Checks::incomplete), and a rule must not call
/// that good enough. [WaitForChecks](crate::WaitForChecks) doesn't accept it
/// from one that does.
///
/// # Examples
///
/// Wrap the default rule to require a workflow by name.
///
/// ```
/// use ganzir_github_pull_requests::{
///     AllChecksPass, CheckResult, Checks, DidNotPass, NotPassedYet, Rule, Verdict,
/// };
///
/// #[derive(Debug, Clone, PartialEq, Eq)]
/// struct Requires {
///     workflow: String,
///     rule: AllChecksPass,
/// }
///
/// #[derive(Debug, Clone, PartialEq, Eq)]
/// enum Waiting {
///     Missing { workflow: String },
///     Checks(NotPassedYet),
/// }
///
/// impl Rule for Requires {
///     type Waiting = Waiting;
///     type Refusal = DidNotPass;
///
///     fn judge(&self, checks: &Checks, waited_ms: u64) -> Verdict<Waiting, DidNotPass> {
///         match self.rule.judge(checks, waited_ms) {
///             Verdict::GoodEnough => {}
///             Verdict::NotYet(waiting) => return Verdict::NotYet(Waiting::Checks(waiting)),
///             Verdict::Never(refusal) => return Verdict::Never(refusal),
///         }
///         let succeeded = checks.workflow_runs.items.iter().any(|run| {
///             run.name.as_ref() == Some(&self.workflow) && run.state.is(CheckResult::Success)
///         });
///         if succeeded {
///             Verdict::GoodEnough
///         } else {
///             Verdict::NotYet(Waiting::Missing { workflow: self.workflow.clone() })
///         }
///     }
/// }
/// ```
pub trait Rule: Debug + Clone + Eq + 'static {
    /// Why the checks aren't good enough yet.
    type Waiting: Debug + Clone + Eq + 'static;
    /// Why they never will be.
    type Refusal: Debug + Clone + Eq + 'static;

    /// Judges checks that were read this long after waiting for them began.
    fn judge(&self, checks: &Checks, waited_ms: u64) -> Verdict<Self::Waiting, Self::Refusal>;
}

/// The identity a required check must come from.
///
/// Compare by ID. App slugs and account logins can be renamed and reused.
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CheckPoster {
    /// The GitHub App ID on a check run's suite.
    App(u64),
    /// The account ID of a commit status creator, including an App's bot account.
    StatusAccount(u64),
}

/// A named check run or commit status that must succeed.
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RequiredCheck {
    /// The exact check run name or case-insensitive commit status context.
    pub name: String,
    /// The required poster, or None to accept any poster.
    pub poster: Option<CheckPoster>,
}

impl RequiredCheck {
    fn succeeded<'a>(
        &self,
        mut runs: impl Iterator<Item = &'a CheckRun>,
        statuses: &[CommitStatus],
    ) -> bool {
        let run_succeeded = |run: &CheckRun| {
            run.name == self.name
                && run.state.is(CheckResult::Success)
                && match self.poster {
                    None => true,
                    Some(CheckPoster::App(id)) => {
                        run.app.as_ref().is_some_and(|app| app.id == Some(id))
                    }
                    Some(CheckPoster::StatusAccount(_)) => false,
                }
        };
        let context = self.name.to_lowercase();
        let status_matches = |status: &&CommitStatus| {
            status.context.to_lowercase() == context
                && match self.poster {
                    None => true,
                    Some(CheckPoster::StatusAccount(id)) => status
                        .creator
                        .as_ref()
                        .is_some_and(|creator| creator.account.id == id),
                    Some(CheckPoster::App(_)) => false,
                }
        };
        runs.any(run_succeeded)
            || statuses
                .iter()
                .find(status_matches)
                .is_some_and(|status| status.state.is(CheckResult::Success))
    }
}

/// The default rule: every check passes, and at least one succeeded.
///
/// The fields hold what an application can choose. The rest follows from the
/// checks:
///
/// - A check passes when its result is success or one in [Self::also_pass]. A
///   pending check means not yet. Any other state, known or not, means never.
/// - Workflow runs, commit statuses and every app's check runs count alike. Of
///   each workflow and event only the latest run counts.
/// - A canceled workflow run is superseded if the same workflow ran again on
///   the commit for the same event. Its leftover check runs are ignored, and
///   GitHub's overall state no longer refuses on their account. One that
///   finished some other way than canceled, skipped, neutral or successful is
///   ignored only if the latest run has a successful check run of that name.
///   While either workflow run hasn't finished, such a check run means not yet.
/// - With no check that refuses or is pending, at least one must have
///   succeeded. Until [Self::allowance_ms] has passed its absence means not
///   yet, and afterwards never.
/// - Each [Self::required] check must succeed. A success from a superseded
///   run is ignored. A status requirement uses the latest submission for
///   the context and, if specified, the creator. When the other checks
///   would pass, a requirement without a success keeps the wait open.
/// - An incomplete read means never, because waiting doesn't shorten it.
///
/// # Examples
///
/// Refuse skipped checks, and wait an hour for the first check to succeed.
///
/// ```
/// use ganzir_github_pull_requests::{AllChecksPass, CheckResult};
///
/// let rule = AllChecksPass {
///     also_pass: [CheckResult::Neutral].into(),
///     allowance_ms: Some(60 * 60 * 1_000),
///     ..AllChecksPass::default()
/// };
/// assert_ne!(rule, AllChecksPass::default());
/// ```
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AllChecksPass {
    /// The results that pass besides success.
    ///
    /// By default skipped and neutral. Skipping is how a repository keeps a
    /// small change from running a large test suite.
    pub also_pass: BTreeSet<CheckResult>,
    /// How long to allow for a first check to succeed, or None for no limit.
    ///
    /// By default ten minutes. It covers a commit with no checks at all.
    pub allowance_ms: Option<u64>,
    /// The named checks that must succeed in addition to the default conditions.
    ///
    /// By default no particular check is required. A requirement for a poster
    /// can only be satisfied when GitHub reports that poster's ID.
    pub required: Vec<RequiredCheck>,
}

/// Long enough for GitHub to start the checks of a new commit on a busy day.
const DEFAULT_ALLOWANCE_MS: u64 = 10 * 60 * 1_000;

impl Default for AllChecksPass {
    fn default() -> Self {
        Self {
            also_pass: [CheckResult::Skipped, CheckResult::Neutral].into(),
            allowance_ms: Some(DEFAULT_ALLOWANCE_MS),
            required: Vec::new(),
        }
    }
}

/// One check and the state that decided something.
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JudgedCheck {
    /// The latest run of a workflow for one event.
    WorkflowRun(WorkflowRun),
    /// A commit status.
    Status(CommitStatus),
    /// An app's check run.
    CheckRun(CheckRun),
}

impl JudgedCheck {
    /// Returns where the check had got to.
    pub fn state(&self) -> &CheckState {
        match self {
            Self::WorkflowRun(run) => &run.state,
            Self::Status(status) => &status.state,
            Self::CheckRun(run) => &run.state,
        }
    }
}

/// The check runs on the commit, with those of superseded runs left out.
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Tally {
    /// How many check runs are in each state, without the ignored ones.
    pub counts: Vec<StateCount>,
    /// How many check runs were ignored.
    pub ignored: u64,
    /// How many superseded workflow runs the ignored check runs belong to.
    pub superseded_runs: u64,
}

/// Says why no check counts as a success yet.
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoSuccess {
    /// The commit has no checks.
    NoChecks,
    /// Every check passed some other way, such as by being skipped.
    NoneSucceeded,
    /// Workflow runs or statuses exist, but GitHub gave no account of check runs.
    NoRollup,
}

/// Why [AllChecksPass] is still waiting.
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotPassedYet {
    /// A check hasn't finished.
    Unfinished {
        /// The checks that haven't finished.
        pending: Vec<JudgedCheck>,
        /// Check runs that would refuse, but may turn out to be superseded.
        held: Vec<CheckRun>,
        /// GitHub's state for all the checks together.
        ///
        /// It can be pending by itself, as for a required status that nobody
        /// has reported.
        overall: Option<CheckState>,
    },
    /// Nothing refuses or is pending, and no check succeeded.
    NoSuccess(NoSuccess),
    /// These required names and posters lack a successful check.
    Required {
        /// The required checks that have yet to succeed.
        checks: Vec<RequiredCheck>,
        /// Why the default conditions would also keep waiting, if any.
        waiting: Option<Box<NotPassedYet>>,
    },
}

/// Why [AllChecksPass] refuses.
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DidNotPass {
    /// At least one check finished in a state that doesn't pass.
    Checks {
        /// Those checks, except check runs that could not all be listed.
        ///
        /// [Self::Checks::tally] counts every one of them.
        refusing: Vec<JudgedCheck>,
        /// Every app's check runs.
        tally: Tally,
    },
    /// GitHub's state for all the checks is a failure that no check explains.
    ///
    /// A commit status can have failed after GitHub gave that state.
    Overall {
        /// The state GitHub gave.
        state: CheckState,
        /// Every app's check runs.
        tally: Tally,
    },
    /// The read doesn't cover every check.
    Incomplete(Incomplete),
    /// No check succeeded within the allowance.
    NoSuccess {
        /// What was there instead.
        found: NoSuccess,
        /// The allowance that passed.
        allowance_ms: u64,
    },
    /// The default conditions refused while required checks still lacked a success.
    Required {
        /// The required checks that have yet to succeed.
        checks: Vec<RequiredCheck>,
        /// The reason the default conditions refused.
        refusal: Box<DidNotPass>,
    },
}

impl Rule for AllChecksPass {
    type Waiting = NotPassedYet;
    type Refusal = DidNotPass;

    fn judge(&self, checks: &Checks, waited_ms: u64) -> Verdict<NotPassedYet, DidNotPass> {
        let refuses = |state: &CheckState| !state.is_pending() && !self.passes(state);
        let mut contexts = BTreeSet::new();
        let named: Vec<JudgedCheck> = latest(&checks.workflow_runs.items)
            .cloned()
            .map(JudgedCheck::WorkflowRun)
            .chain(
                checks
                    .statuses
                    .items
                    .iter()
                    .filter(|status| contexts.insert(status.context.to_lowercase()))
                    .cloned()
                    .map(JudgedCheck::Status),
            )
            .collect();
        let rollup = checks.rollup.as_ref().map(|rollup| {
            let sorted = supersede(&checks.workflow_runs.items, rollup, refuses);
            (rollup, sorted)
        });
        let sorted = rollup.as_ref().map(|(_, sorted)| sorted);
        let counted = |test: &dyn Fn(&CheckState) -> bool| {
            sorted.is_some_and(|sorted| {
                sorted
                    .judged
                    .iter()
                    .any(|(state, count)| *count > 0 && test(state))
            })
        };
        let select = |test: &dyn Fn(&CheckState) -> bool| -> Vec<JudgedCheck> {
            let runs = sorted.iter().flat_map(|sorted| &sorted.kept);
            named
                .iter()
                .cloned()
                .chain(runs.map(|run| JudgedCheck::CheckRun((*run).clone())))
                .filter(|check| test(check.state()))
                .collect()
        };

        let required: Vec<_> = self
            .required
            .iter()
            .filter(|required| {
                let runs = sorted.iter().flat_map(|sorted| sorted.kept.iter().copied());
                !required.succeeded(runs, &checks.statuses.items)
            })
            .cloned()
            .collect();
        let finish = |verdict| with_required(verdict, required);

        let refusing = select(&refuses);
        if !refusing.is_empty() || counted(&refuses) {
            return finish(Verdict::Never(DidNotPass::Checks {
                refusing,
                tally: sorted.map(tally).unwrap_or_default(),
            }));
        }
        let overall = rollup.as_ref().map(|(rollup, _)| &rollup.state);
        // GitHub's one state also counts what this rule ignores or lets pass.
        let explained = sorted.is_some_and(|sorted| sorted.explains_failure)
            || counted(&fails_rollup)
            || named.iter().any(|check| fails_rollup(check.state()));
        if let Some(state) = overall
            && !state.is_pending()
            && !state.is(CheckResult::Success)
            && !(explained && (state.is(CheckResult::Failure) || state.is(CheckResult::Error)))
        {
            return finish(Verdict::Never(DidNotPass::Overall {
                state: state.clone(),
                tally: sorted.map(tally).unwrap_or_default(),
            }));
        }
        if let Some(incomplete) = checks.incomplete() {
            return Verdict::Never(DidNotPass::Incomplete(incomplete));
        }
        let pending = select(&CheckState::is_pending);
        let held = sorted.map(|sorted| &sorted.held);
        if !pending.is_empty()
            || held.is_some_and(|held| !held.is_empty())
            || overall.is_some_and(CheckState::is_pending)
        {
            return finish(Verdict::NotYet(NotPassedYet::Unfinished {
                pending,
                held: held.into_iter().flatten().copied().cloned().collect(),
                overall: overall.cloned(),
            }));
        }
        let succeeded = |state: &CheckState| state.is(CheckResult::Success);
        let found = match checks.rollup {
            Some(_)
                if counted(&succeeded) || named.iter().any(|check| succeeded(check.state())) =>
            {
                return finish(Verdict::GoodEnough);
            }
            Some(ref rollup) if named.is_empty() && rollup.counts.is_empty() => NoSuccess::NoChecks,
            Some(_) => NoSuccess::NoneSucceeded,
            None if named.is_empty() => NoSuccess::NoChecks,
            None => NoSuccess::NoRollup,
        };
        finish(match self.allowance_ms {
            Some(allowance_ms) if waited_ms >= allowance_ms => {
                Verdict::Never(DidNotPass::NoSuccess {
                    found,
                    allowance_ms,
                })
            }
            _ => Verdict::NotYet(NotPassedYet::NoSuccess(found)),
        })
    }
}

fn with_required(
    verdict: Verdict<NotPassedYet, DidNotPass>,
    checks: Vec<RequiredCheck>,
) -> Verdict<NotPassedYet, DidNotPass> {
    if checks.is_empty() {
        return verdict;
    }
    match verdict {
        Verdict::GoodEnough => Verdict::NotYet(NotPassedYet::Required {
            checks,
            waiting: None,
        }),
        Verdict::NotYet(waiting) => Verdict::NotYet(NotPassedYet::Required {
            checks,
            waiting: Some(Box::new(waiting)),
        }),
        Verdict::Never(refusal) => Verdict::Never(DidNotPass::Required {
            checks,
            refusal: Box::new(refusal),
        }),
    }
}

impl AllChecksPass {
    fn passes(&self, state: &CheckState) -> bool {
        match state {
            CheckState::Finished(result) => {
                *result == CheckResult::Success || self.also_pass.contains(result)
            }
            _ => false,
        }
    }
}

fn tally(sorted: &Supersession<'_>) -> Tally {
    Tally {
        counts: crate::check_state::tally(
            sorted
                .shown
                .iter()
                .map(|(state, count)| (state.clone(), *count)),
        ),
        ignored: sorted.ignored,
        superseded_runs: sorted.superseded_runs,
    }
}

/// Returns the latest attempt of the latest run of each workflow and event.
fn latest(runs: &[WorkflowRun]) -> impl Iterator<Item = &WorkflowRun> {
    let order = |run: &WorkflowRun| (run.run_number, run.run_attempt);
    let mut latest = BTreeMap::<(u64, &str), &WorkflowRun>::new();
    for run in runs {
        latest
            .entry((run.workflow_id, &run.event))
            .and_modify(|kept| {
                if order(run) > order(kept) {
                    *kept = run;
                }
            })
            .or_insert(run);
    }
    latest.into_values()
}

#[cfg(test)]
pub(crate) fn passes_by_default(state: &CheckState) -> bool {
    AllChecksPass::default().passes(state)
}

#[cfg(test)]
#[allow(clippy::indexing_slicing, clippy::panic, reason = "tests")]
mod tests;
