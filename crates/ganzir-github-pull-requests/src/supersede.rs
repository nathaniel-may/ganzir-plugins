//! Set aside the check runs that a superseded workflow run left behind.
//!
//! A superseded run is a canceled workflow run after which the same workflow
//! ran again on the commit for the same event. A repository's concurrency
//! setting cancels the earlier run that way, and its check runs stay on the
//! commit for good.
//!
//! - The same workflow means the same workflow ID and the same event. A later
//!   run has a higher run number.
//! - A run with a later one is superseded once both the run and its check
//!   suite were canceled. While either hasn't finished, it is settling. A run
//!   that finished any other way is judged like one with no later run.
//! - Of a superseded run's check runs, those canceled, skipped, neutral or
//!   successful are ignored. One in any other state is ignored only if the
//!   workflow's latest run has a successful check run of the same name. If it
//!   would refuse, it is held while the latest run hasn't finished.
//! - Of a settling run's check runs, the refusing ones are held.
//! - Only the suite ties a check run to a workflow run, never its name.
//!
//! Nothing is set aside unless every check run GitHub counts is listed.

use alloc::{
    collections::{BTreeMap, BTreeSet},
    vec::Vec,
};

use crate::{CheckResult, CheckRun, CheckState, Rollup, StateCount, WorkflowRun};

type Counts = BTreeMap<CheckState, u64>;

/// What a rollup's check runs come to once superseded ones are set aside.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Supersession<'a> {
    /// The counts without the ignored check runs. Held ones are still included.
    pub(crate) shown: Counts,
    /// The counts that decide, without the ignored and the held check runs.
    pub(crate) judged: Counts,
    /// The listed check runs behind [Self::judged], if the list is complete.
    pub(crate) kept: Vec<&'a CheckRun>,
    /// The check runs whose verdict waits for another workflow run.
    pub(crate) held: Vec<&'a CheckRun>,
    pub(crate) ignored: u64,
    /// How many workflow runs the ignored check runs belong to.
    pub(crate) superseded_runs: u64,
    /// Whether a check run set aside makes GitHub's overall state a failure.
    pub(crate) explains_failure: bool,
}

/// How a workflow run that has a later one ended.
enum Followed {
    Superseded,
    Settling,
    Judged,
}

enum Fate {
    Kept,
    Ignored,
    Held,
}

/// Returns whether GitHub's overall state is a failure on account of this state.
pub(crate) fn fails_rollup(state: &CheckState) -> bool {
    !state.is_pending()
        && ![
            CheckResult::Success,
            CheckResult::Skipped,
            CheckResult::Neutral,
        ]
        .into_iter()
        .any(|result| state.is(result))
}

/// Sorts out the rollup's check runs, where `refuses` says which states end a wait.
pub(crate) fn supersede<'a>(
    runs: &[WorkflowRun],
    rollup: &'a Rollup,
    refuses: impl Fn(&CheckState) -> bool,
) -> Supersession<'a> {
    let counts: Counts = rollup
        .counts
        .iter()
        .map(|StateCount { state, count }| (state.clone(), *count))
        .collect();
    let mut out = Supersession {
        shown: counts.clone(),
        judged: counts,
        kept: Vec::new(),
        held: Vec::new(),
        ignored: 0,
        superseded_runs: 0,
        explains_failure: false,
    };
    if rollup.check_runs.more || !rollup.is_accounted_for() {
        return out;
    }
    let listed = &rollup.check_runs.items;
    let latest = latest(runs);
    let followed: BTreeMap<u64, (Followed, &WorkflowRun)> = runs
        .iter()
        .filter_map(|run| {
            let last = (*latest.get(&workflow(run))?)?;
            (last.run_number > run.run_number).then(|| (run.id, (follow(run, listed), last)))
        })
        .collect();

    let mut superseded = BTreeSet::new();
    for check in listed {
        let of = check.suite.as_ref().map(|suite| suite.workflow_run);
        let fate = match of.and_then(|run| followed.get(&run)) {
            Some((Followed::Superseded, last)) => {
                if is_leftover(&check.state) || succeeded_in(listed, last.id, &check.name) {
                    Fate::Ignored
                } else if refuses(&check.state) && last.state.is_pending() {
                    Fate::Held
                } else {
                    Fate::Kept
                }
            }
            Some((Followed::Settling, _)) if refuses(&check.state) => Fate::Held,
            _ => Fate::Kept,
        };
        match fate {
            Fate::Kept => {
                out.kept.push(check);
                continue;
            }
            Fate::Ignored => {
                take_one(&mut out.shown, &check.state);
                out.ignored = out.ignored.saturating_add(1);
                superseded.extend(of);
            }
            Fate::Held => out.held.push(check),
        }
        take_one(&mut out.judged, &check.state);
        out.explains_failure |= fails_rollup(&check.state);
    }
    out.superseded_runs = u64::try_from(superseded.len()).unwrap_or(u64::MAX);
    out
}

fn workflow(run: &WorkflowRun) -> (u64, &str) {
    (run.workflow_id, &run.event)
}

/// Finds each workflow's latest run, or None where two runs share the highest number.
fn latest(runs: &[WorkflowRun]) -> BTreeMap<(u64, &str), Option<&WorkflowRun>> {
    let mut highest = BTreeMap::<_, (u64, Option<&WorkflowRun>)>::new();
    for run in runs {
        highest
            .entry(workflow(run))
            .and_modify(|(number, last)| {
                if run.run_number > *number {
                    (*number, *last) = (run.run_number, Some(run));
                } else if run.run_number == *number && last.is_some_and(|last| last.id != run.id) {
                    *last = None;
                }
            })
            .or_insert((run.run_number, Some(run)));
    }
    highest
        .into_iter()
        .map(|(workflow, (_, last))| (workflow, last))
        .collect()
}

fn follow(run: &WorkflowRun, listed: &[CheckRun]) -> Followed {
    let suites: Vec<_> = listed
        .iter()
        .filter_map(|check| check.suite.as_ref())
        .filter(|suite| suite.workflow_run == run.id)
        .map(|suite| &suite.state)
        .collect();
    let canceled = |state: &CheckState| state.is(CheckResult::Cancelled);
    if run.state.is_pending() || suites.iter().any(|state| state.is_pending()) {
        Followed::Settling
    } else if canceled(&run.state)
        && !suites.is_empty()
        && suites.iter().all(|state| canceled(state))
    {
        Followed::Superseded
    } else {
        Followed::Judged
    }
}

/// Returns whether a superseded run's check run in this state says nothing more.
fn is_leftover(state: &CheckState) -> bool {
    state.is(CheckResult::Cancelled) || !(fails_rollup(state) || state.is_pending())
}

fn succeeded_in(listed: &[CheckRun], run: u64, name: &str) -> bool {
    listed.iter().any(|check| {
        check
            .suite
            .as_ref()
            .is_some_and(|suite| suite.workflow_run == run)
            && check.name == name
            && check.state.is(CheckResult::Success)
    })
}

fn take_one(counts: &mut Counts, state: &CheckState) {
    if let Some(count) = counts.get_mut(state) {
        *count = count.saturating_sub(1);
    }
}

#[cfg(test)]
mod tests {
    use alloc::{string::ToString, vec};

    use super::*;
    use crate::{
        Listed,
        check_state::{PendingState, tally},
        rollup::ActionsSuite,
        rule::passes_by_default,
    };
    use CheckResult::{Cancelled, Failure, Neutral, Skipped, Success};

    const RUNNING: CheckState = CheckState::Pending(PendingState::InProgress);
    const QUEUED: CheckState = CheckState::Pending(PendingState::Queued);

    fn done(result: CheckResult) -> CheckState {
        CheckState::Finished(result)
    }

    fn run(id: u64, workflow_id: u64, run_number: u64, state: CheckState) -> WorkflowRun {
        WorkflowRun {
            id,
            workflow_id,
            name: None,
            event: "pull_request".into(),
            run_number,
            run_attempt: 1,
            state,
        }
    }

    type Suite = Option<(u64, CheckState)>;

    fn listed(id: u64, name: &str, state: CheckState, suite: Suite) -> CheckRun {
        CheckRun {
            node_id: id.to_string(),
            app: None,
            name: name.into(),
            state,
            suite: suite.map(|(workflow_run, state)| ActionsSuite {
                workflow_run,
                state,
            }),
        }
    }

    /// A rollup that counts exactly the check runs listed.
    fn rollup(items: Vec<CheckRun>) -> Rollup {
        Rollup {
            state: done(Failure),
            counts: tally(items.iter().map(|run| (run.state.clone(), 1))),
            check_runs: Listed { items, more: false },
        }
    }

    fn sort<'a>(runs: &[WorkflowRun], rollup: &'a Rollup) -> Supersession<'a> {
        supersede(runs, rollup, |state| {
            !state.is_pending() && !passes_by_default(state)
        })
    }

    fn count(counts: &Counts, state: CheckState) -> u64 {
        counts.get(&state).copied().unwrap_or(0)
    }

    fn untouched(sorted: &Supersession<'_>) -> bool {
        sorted.ignored == 0
            && sorted.held.is_empty()
            && sorted.superseded_runs == 0
            && !sorted.explains_failure
            && sorted.shown == sorted.judged
    }

    fn old() -> Suite {
        Some((10, done(Cancelled)))
    }

    fn new() -> Suite {
        Some((11, done(Success)))
    }

    fn canceled_then_success() -> Vec<WorkflowRun> {
        vec![run(10, 1, 5, done(Cancelled)), run(11, 1, 6, done(Success))]
    }

    #[test]
    fn the_list_accounts_only_when_every_state_matches_and_no_id_repeats() {
        let both = vec![
            listed(1, "a", done(Success), None),
            listed(2, "b", done(Failure), None),
        ];
        assert!(rollup(both.clone()).is_accounted_for());
        let counting = |counts: &[(CheckResult, u64)]| Rollup {
            counts: tally(counts.iter().map(|(result, count)| (done(*result), *count))),
            ..rollup(both.clone())
        };
        assert!(counting(&[(Success, 1), (Failure, 1), (Skipped, 0)]).is_accounted_for());
        assert!(!counting(&[(Success, 2), (Failure, 1)]).is_accounted_for());
        assert!(!counting(&[(Success, 2)]).is_accounted_for());
        let repeated = vec![
            listed(1, "a", done(Success), None),
            listed(1, "b", done(Success), None),
        ];
        assert!(!rollup(repeated).is_accounted_for());
        assert!(rollup(vec![]).is_accounted_for());
    }

    #[test]
    fn a_superseded_runs_passing_and_canceled_check_runs_are_ignored() {
        let rollup = rollup(vec![
            listed(1, "build", done(Cancelled), old()),
            listed(2, "lint", done(Success), old()),
            listed(3, "docs", done(Skipped), old()),
            listed(4, "x", done(Neutral), old()),
            listed(5, "build", done(Success), new()),
        ]);
        let sorted = sort(&canceled_then_success(), &rollup);
        assert_eq!((sorted.ignored, sorted.superseded_runs), (4, 1));
        assert!(sorted.held.is_empty() && sorted.explains_failure);
        assert_eq!(count(&sorted.shown, done(Success)), 1);
        assert_eq!(count(&sorted.shown, done(Cancelled)), 0);
        assert_eq!(sorted.judged, sorted.shown);
    }

    #[test]
    fn only_passing_ignored_check_runs_do_not_explain_a_failure() {
        let rollup = rollup(vec![
            listed(1, "lint", done(Success), old()),
            listed(2, "lint", done(Success), new()),
        ]);
        let sorted = sort(&canceled_then_success(), &rollup);
        assert_eq!(sorted.ignored, 1);
        assert!(!sorted.explains_failure);
    }

    #[test]
    fn a_superseded_failure_needs_a_success_of_the_same_name_in_the_latest_run() {
        for (state, latest, ignored, held, judged) in [
            (done(Success), done(Success), 1, 0, 0),
            // Skipped is no success. It is judged once the latest run finished.
            (done(Skipped), done(Success), 0, 0, 1),
            (done(Skipped), RUNNING, 0, 1, 0),
        ] {
            let runs = [run(10, 1, 5, done(Cancelled)), run(11, 1, 6, latest)];
            let rollup = rollup(vec![
                listed(1, "summary", done(Failure), old()),
                listed(2, "summary", state, new()),
            ]);
            let sorted = sort(&runs, &rollup);
            assert_eq!((sorted.ignored, sorted.held.len()), (ignored, held));
            assert_eq!(count(&sorted.judged, done(Failure)), judged);
            assert_eq!(count(&sorted.shown, done(Failure)), 1 - ignored);
        }
    }

    #[test]
    fn a_success_of_the_same_name_outside_the_latest_run_does_not_count() {
        let rollup = rollup(vec![
            listed(1, "summary", done(Failure), old()),
            listed(2, "summary", done(Success), None),
            listed(3, "other", done(Success), new()),
        ]);
        assert!(untouched(&sort(&canceled_then_success(), &rollup)));
    }

    #[test]
    fn a_settling_runs_refusing_check_runs_are_held() {
        for (state, suite) in [
            (RUNNING, RUNNING),
            (done(Cancelled), RUNNING),
            (RUNNING, done(Cancelled)),
        ] {
            let runs = [run(10, 1, 5, state), run(11, 1, 6, QUEUED)];
            let of = || Some((10, suite.clone()));
            let rollup = rollup(vec![
                listed(1, "a", done(Cancelled), of()),
                listed(2, "b", done(Success), of()),
                listed(3, "c", RUNNING, of()),
            ]);
            let sorted = sort(&runs, &rollup);
            assert_eq!((sorted.ignored, sorted.held.len()), (0, 1));
            assert!(sorted.explains_failure);
            assert_eq!(count(&sorted.judged, done(Cancelled)), 0);
            assert_eq!(count(&sorted.judged, done(Success)), 1);
        }
    }

    #[test]
    fn a_run_that_finished_any_other_way_is_judged() {
        for (state, suite) in [
            (Failure, Failure),
            (Cancelled, Failure),
            (Failure, Cancelled),
        ] {
            let runs = [run(10, 1, 5, done(state)), run(11, 1, 6, done(Success))];
            let rollup = rollup(vec![
                listed(1, "a", done(Cancelled), Some((10, done(suite)))),
                listed(2, "a", done(Success), new()),
            ]);
            assert!(untouched(&sort(&runs, &rollup)), "{state:?} {suite:?}");
        }
    }

    #[test]
    fn only_a_later_run_of_the_same_workflow_and_event_supersedes() {
        let rollup = rollup(vec![
            listed(1, "a", done(Cancelled), old()),
            listed(2, "a", done(Success), new()),
        ]);
        let canceled = |number| run(10, 1, number, done(Cancelled));
        let mut push = run(11, 1, 6, done(Success));
        push.event = "push".into();
        for runs in [
            vec![canceled(5)],
            vec![canceled(5), run(11, 2, 6, done(Success))],
            vec![canceled(5), push],
            vec![canceled(7), run(11, 1, 6, done(Success))],
        ] {
            assert!(untouched(&sort(&runs, &rollup)), "{runs:?}");
        }
    }

    #[test]
    fn a_check_run_with_no_suite_or_an_unknown_run_is_never_set_aside() {
        let rollup = rollup(vec![
            listed(1, "bundle", done(Cancelled), None),
            listed(2, "x", done(Cancelled), Some((99, done(Cancelled)))),
            listed(3, "y", done(Cancelled), old()),
        ]);
        let sorted = sort(&canceled_then_success(), &rollup);
        assert_eq!((sorted.ignored, sorted.held.len()), (1, 0));
        assert_eq!(count(&sorted.judged, done(Cancelled)), 2);
    }

    #[test]
    fn an_incomplete_list_sets_nothing_aside() {
        let complete = rollup(vec![listed(1, "a", done(Cancelled), old())]);
        let mut short = complete.clone();
        short.counts = tally([(done(Cancelled), 2)]);
        let mut continues = complete;
        continues.check_runs.more = true;
        for rollup in [short, continues] {
            assert!(untouched(&sort(&canceled_then_success(), &rollup)));
        }
    }

    #[test]
    fn two_runs_sharing_the_highest_number_set_nothing_aside() {
        let mut runs = canceled_then_success();
        runs.push(run(12, 1, 6, done(Success)));
        let rollup = rollup(vec![listed(1, "a", done(Cancelled), old())]);
        assert!(untouched(&sort(&runs, &rollup)));
    }

    #[test]
    fn a_tie_below_the_latest_run_does_not_depend_on_the_order_of_the_runs() {
        let a = run(10, 1, 6, done(Cancelled));
        let b = run(20, 1, 6, done(Cancelled));
        let last = run(30, 1, 7, done(Success));
        let rollup = rollup(vec![
            listed(1, "a", done(Cancelled), old()),
            listed(2, "a", done(Cancelled), Some((20, done(Cancelled)))),
            listed(3, "a", done(Success), Some((30, done(Success)))),
        ]);
        for runs in [
            [a.clone(), b.clone(), last.clone()],
            [last.clone(), a.clone(), b.clone()],
            [a, last, b],
        ] {
            let sorted = sort(&runs, &rollup);
            assert_eq!((sorted.ignored, sorted.superseded_runs), (2, 2));
        }
    }

    #[test]
    fn several_superseded_runs_are_counted_once_each() {
        let runs = [
            run(10, 1, 5, done(Cancelled)),
            run(20, 1, 6, done(Cancelled)),
            run(30, 1, 7, done(Success)),
        ];
        let rollup = rollup(vec![
            listed(1, "a", done(Cancelled), old()),
            listed(2, "b", done(Cancelled), old()),
            listed(3, "a", done(Cancelled), Some((20, done(Cancelled)))),
            listed(4, "a", done(Success), Some((30, done(Success)))),
        ]);
        let sorted = sort(&runs, &rollup);
        assert_eq!((sorted.ignored, sorted.superseded_runs), (3, 2));
    }
}
