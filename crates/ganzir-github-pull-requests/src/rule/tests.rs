use alloc::{
    string::{String, ToString},
    vec,
    vec::Vec,
};

use super::*;
use crate::{ActionsSuite, Branch, CheckedPull, Listed, PullState, Rollup, check_state::tally};
use ganzir_github::Repository;

const ALLOWANCE: u64 = DEFAULT_ALLOWANCE_MS;

type Judged = Verdict<NotPassedYet, DidNotPass>;
type Refusal = (Vec<String>, Vec<(String, u64)>, (u64, u64));

fn state(word: &str) -> CheckState {
    CheckState::counted(word)
}

fn complete<T>(items: Vec<T>) -> Listed<T> {
    Listed { items, more: false }
}

fn status(context: &str, word: &str) -> CommitStatus {
    CommitStatus {
        context: context.into(),
        creator: None,
        state: state(word),
    }
}

/// Checks made of commit statuses and a rollup.
fn rolled(statuses: Vec<CommitStatus>, rollup: Option<Rollup>) -> Checks {
    let branch = |name: &str| Branch {
        name: name.into(),
        sha: "abc".into(),
    };
    let repo = Repository {
        owner: "octo".into(),
        name: "widgets".into(),
    };
    Checks {
        repo,
        pull: CheckedPull {
            number: 7,
            state: PullState::Open,
            draft: false,
            head: branch("topic"),
            base: branch("main"),
        },
        workflow_runs: complete(vec![]),
        rollup,
        statuses: complete(statuses),
    }
}

/// A rollup that counts exactly the check runs listed.
fn rollup(overall: &str, listed: Vec<CheckRun>) -> Rollup {
    Rollup {
        state: state(overall),
        counts: tally(listed.iter().map(|run| (run.state.clone(), 1))),
        check_runs: complete(listed),
    }
}

/// Statuses next to a successful rollup with no check runs.
fn named(statuses: &[(&str, &str)]) -> Checks {
    rolled(
        statuses
            .iter()
            .map(|(name, word)| status(name, word))
            .collect(),
        Some(rollup("success", vec![])),
    )
}

/// Only check runs, so many in each state, that no workflow run explains.
fn unnamed(overall: &str, counts: &[(&str, u64)]) -> Checks {
    let words = counts
        .iter()
        .flat_map(|(word, count)| (0..*count).map(move |_| *word));
    let listed = (0u64..)
        .zip(words)
        .map(|(id, word)| job(id, "app", word, None))
        .collect();
    rolled(vec![], Some(rollup(overall, listed)))
}

fn job(id: u64, name: &str, word: &str, suite: Option<(u64, &str)>) -> CheckRun {
    CheckRun {
        node_id: id.to_string(),
        name: name.into(),
        state: state(word),
        app: None,
        suite: suite.map(|(workflow_run, word)| ActionsSuite {
            workflow_run,
            state: state(word),
        }),
    }
}

fn judge(checks: &Checks, waited_ms: u64) -> Judged {
    AllChecksPass::default().judge(checks, waited_ms)
}

/// The names of the checks that refused, how many check runs are in each state,
/// and how many were ignored, from how many workflow runs.
#[track_caller]
fn refused(verdict: Judged) -> Refusal {
    let Verdict::Never(DidNotPass::Checks { refusing, tally }) = verdict else {
        panic!("expected checks to refuse, got {verdict:?}");
    };
    let names = refusing
        .iter()
        .map(|check| match check {
            JudgedCheck::WorkflowRun(run) => run.name.clone().unwrap_or_default(),
            JudgedCheck::Status(status) => status.context.clone(),
            JudgedCheck::CheckRun(run) => run.name.clone(),
        })
        .collect();
    let (counts, aside) = shown(&tally);
    (names, counts, aside)
}

fn shown(tally: &Tally) -> (Vec<(String, u64)>, (u64, u64)) {
    let counts = tally
        .counts
        .iter()
        .map(|StateCount { state, count }| match state {
            CheckState::Finished(result) => (alloc::format!("{result:?}"), *count),
            other => (alloc::format!("{other:?}"), *count),
        })
        .collect();
    (counts, (tally.ignored, tally.superseded_runs))
}

fn counts(expected: &[(&str, u64)]) -> Vec<(String, u64)> {
    expected
        .iter()
        .map(|(name, count)| ((*name).to_string(), *count))
        .collect()
}

fn unfinished(verdict: &Judged) -> bool {
    matches!(verdict, Verdict::NotYet(NotPassedYet::Unfinished { .. }))
}

#[test]
fn every_check_succeeded_is_good_enough() {
    let checks = named(&[("ci", "success"), ("lint", "success")]);
    assert_eq!(judge(&checks, 0), Verdict::GoodEnough);
}

#[test]
fn a_skipped_or_neutral_check_next_to_a_success_is_good_enough() {
    for word in ["skipped", "neutral"] {
        let checks = named(&[("ci", "success"), ("x", word)]);
        assert_eq!(judge(&checks, 0), Verdict::GoodEnough, "{word}");
    }
}

#[test]
fn a_check_that_finished_any_other_way_refuses_and_is_named() {
    for word in [
        "failure",
        "cancelled",
        "timed_out",
        "action_required",
        "stale",
        "startup_failure",
        "error",
        "completed",
        "a_conclusion_github_adds_later",
    ] {
        let checks = named(&[("ci", "success"), ("x", word)]);
        assert_eq!(refused(judge(&checks, 0)).0, ["x"], "{word}");
    }
}

#[test]
fn a_failure_refuses_even_while_another_check_is_pending() {
    let checks = named(&[("slow", "pending"), ("ci", "failure")]);
    assert_eq!(refused(judge(&checks, 0)).0, ["ci"]);
}

#[test]
fn a_pending_check_waits_and_is_named() {
    let checks = named(&[("ci", "success"), ("slow", "pending")]);
    assert_eq!(
        judge(&checks, u64::MAX),
        Verdict::NotYet(NotPassedYet::Unfinished {
            pending: vec![JudgedCheck::Status(status("slow", "pending"))],
            held: vec![],
            overall: Some(state("success")),
        })
    );
}

#[test]
fn no_checks_waits_through_the_allowance_then_refuses() {
    let checks = named(&[]);
    let waiting = Verdict::NotYet(NotPassedYet::NoSuccess(NoSuccess::NoChecks));
    assert_eq!(judge(&checks, ALLOWANCE - 1), waiting);
    assert_eq!(
        judge(&checks, ALLOWANCE),
        Verdict::Never(DidNotPass::NoSuccess {
            found: NoSuccess::NoChecks,
            allowance_ms: ALLOWANCE,
        })
    );
    let patient = AllChecksPass {
        allowance_ms: None,
        ..AllChecksPass::default()
    };
    assert_eq!(patient.judge(&checks, u64::MAX), waiting);
}

#[test]
fn check_runs_with_a_failure_refuse_and_give_the_counts() {
    let checks = Checks {
        statuses: complete(vec![status("ci", "success")]),
        ..unnamed("failure", &[("success", 2), ("failure", 1), ("queued", 0)])
    };
    let (names, tally, aside) = refused(judge(&checks, 0));
    assert_eq!(names, ["app"]);
    assert_eq!(tally, counts(&[("Success", 2), ("Failure", 1)]));
    assert_eq!(aside, (0, 0));
}

#[test]
fn a_named_check_comes_before_the_check_runs_in_a_refusal() {
    let checks = Checks {
        statuses: complete(vec![status("ci", "failure")]),
        ..unnamed("failure", &[("failure", 1)])
    };
    assert_eq!(refused(judge(&checks, 0)).0, ["ci", "app"]);
}

#[test]
fn a_single_pending_check_run_waits() {
    for word in [
        "requested",
        "in_progress",
        "queued",
        "pending",
        "waiting",
        "expected",
    ] {
        let checks = unnamed("pending", &[("success", 1), (word, 1)]);
        assert!(unfinished(&judge(&checks, u64::MAX)), "{word}");
    }
}

#[test]
fn each_check_run_that_finished_another_way_refuses() {
    for word in [
        "stale",
        "startup_failure",
        "action_required",
        "timed_out",
        "cancelled",
        "failure",
        "completed",
    ] {
        let checks = unnamed("success", &[("success", 1), (word, 1)]);
        assert_eq!(refused(judge(&checks, 0)).0, ["app"], "{word}");
    }
}

#[test]
fn a_state_nobody_has_heard_of_refuses_wherever_it_is() {
    let checks = unnamed("success", &[("success", 1), ("added_later", 1)]);
    assert_eq!(refused(judge(&checks, 0)).0, ["app"]);

    let checks = unnamed("added_later", &[("success", 1)]);
    let verdict = judge(&checks, 0);
    let Verdict::Never(DidNotPass::Overall { state, .. }) = verdict else {
        panic!("expected the overall state to refuse, got {verdict:?}");
    };
    assert_eq!(state, CheckState::Unknown("added_later".into()));
}

#[test]
fn check_runs_alone_are_good_enough() {
    let checks = unnamed("success", &[("success", 1), ("skipped", 3), ("neutral", 1)]);
    assert_eq!(judge(&checks, 0), Verdict::GoodEnough);
}

#[test]
fn nothing_but_skipped_or_neutral_waits_out_the_allowance_then_refuses() {
    for checks in [
        named(&[("ci", "skipped"), ("lint", "skipped")]),
        named(&[("ci", "neutral"), ("lint", "neutral")]),
        unnamed("success", &[("skipped", 2)]),
        unnamed("success", &[("neutral", 2)]),
    ] {
        let found = NoSuccess::NoneSucceeded;
        assert_eq!(
            judge(&checks, ALLOWANCE - 1),
            Verdict::NotYet(NotPassedYet::NoSuccess(found))
        );
        assert_eq!(
            judge(&checks, ALLOWANCE),
            Verdict::Never(DidNotPass::NoSuccess {
                found,
                allowance_ms: ALLOWANCE
            })
        );
    }
}

#[test]
fn no_rollup_waits_out_the_allowance_even_when_a_named_check_succeeded() {
    for (statuses, found) in [
        (vec![status("ci", "success")], NoSuccess::NoRollup),
        (vec![], NoSuccess::NoChecks),
    ] {
        let checks = rolled(statuses, None);
        assert_eq!(
            judge(&checks, ALLOWANCE - 1),
            Verdict::NotYet(NotPassedYet::NoSuccess(found))
        );
        assert_eq!(
            judge(&checks, ALLOWANCE),
            Verdict::Never(DidNotPass::NoSuccess {
                found,
                allowance_ms: ALLOWANCE
            })
        );
    }
}

#[test]
fn no_rollup_still_refuses_a_failed_named_check_at_once() {
    let checks = rolled(vec![status("ci", "failure")], None);
    assert_eq!(refused(judge(&checks, 0)).0, ["ci"]);
}

#[test]
fn an_overall_state_that_is_not_success_blocks_even_when_every_check_passes() {
    for (word, waits) in [
        ("failure", false),
        ("error", false),
        ("skipped", false),
        ("pending", true),
        ("expected", true),
    ] {
        let checks = Checks {
            statuses: complete(vec![status("ci", "success")]),
            ..unnamed(word, &[("success", 2)])
        };
        let verdict = judge(&checks, u64::MAX);
        if waits {
            assert!(unfinished(&verdict), "{word}");
        } else {
            let Verdict::Never(DidNotPass::Overall { state: gave, tally }) = verdict else {
                panic!("{word}: {verdict:?}");
            };
            assert_eq!(gave, state(word));
            assert_eq!(shown(&tally), (counts(&[("Success", 2)]), (0, 0)));
        }
    }
}

#[test]
fn an_incomplete_read_is_never_good_enough() {
    let green = || unnamed("success", &[("success", 1)]);
    assert_eq!(judge(&green(), 0), Verdict::GoodEnough);
    let none = Incomplete {
        workflow_runs: false,
        check_runs: false,
        statuses: false,
    };
    let mut runs = green();
    runs.workflow_runs.more = true;
    let mut statuses = green();
    statuses.statuses.more = true;
    let mut listed = green();
    let mut short = green();
    if let (Some(listed), Some(short)) = (&mut listed.rollup, &mut short.rollup) {
        listed.check_runs.more = true;
        short.check_runs.items.clear();
    }
    let check_runs = Incomplete {
        check_runs: true,
        ..none
    };
    for (checks, missing) in [
        (
            runs,
            Incomplete {
                workflow_runs: true,
                ..none
            },
        ),
        (
            statuses,
            Incomplete {
                statuses: true,
                ..none
            },
        ),
        (listed, check_runs),
        (short, check_runs),
    ] {
        assert_eq!(
            judge(&checks, 0),
            Verdict::Never(DidNotPass::Incomplete(missing))
        );
    }
}

#[test]
fn the_results_that_pass_are_the_applications_to_choose() {
    let strict = AllChecksPass {
        also_pass: BTreeSet::new(),
        ..AllChecksPass::default()
    };
    let checks = unnamed("success", &[("success", 1), ("skipped", 1)]);
    assert_eq!(refused(strict.judge(&checks, 0)).0, ["app"]);

    // GitHub's overall state fails for a result this rule lets pass.
    let lenient = AllChecksPass {
        also_pass: [CheckResult::Cancelled].into(),
        ..AllChecksPass::default()
    };
    let checks = unnamed("failure", &[("success", 1), ("cancelled", 1)]);
    assert_eq!(lenient.judge(&checks, 0), Verdict::GoodEnough);
    let status = named(&[("ci", "success"), ("x", "cancelled")]);
    assert_eq!(lenient.judge(&status, 0), Verdict::GoodEnough);
    // Nothing it lets pass explains this failure.
    let checks = unnamed("failure", &[("success", 2)]);
    assert!(matches!(
        lenient.judge(&checks, 0),
        Verdict::Never(DidNotPass::Overall { .. })
    ));
}

#[test]
fn only_the_latest_attempt_of_the_latest_run_is_judged_by_name() {
    let mut checks = unnamed("success", &[("success", 1)]);
    let attempt = |id, number, attempt, word| WorkflowRun {
        run_attempt: attempt,
        ..run(id, "CI", number, word)
    };
    checks.workflow_runs.items = vec![
        attempt(3, 6, 2, "success"),
        attempt(2, 6, 1, "failure"),
        attempt(1, 5, 9, "failure"),
    ];
    assert_eq!(judge(&checks, 0), Verdict::GoodEnough);
    checks.workflow_runs.items.push(attempt(4, 7, 1, "failure"));
    assert_eq!(refused(judge(&checks, 0)).0, ["CI"]);
}

// A commit on which two workflows each ran twice, because the second run
// canceled the first. Besides its own jobs, each workflow has one job that
// sums the others up, and it fails when they are canceled.

const CI_5: u64 = 530;
const CI_6: u64 = 531;
const KIT_2: u64 = 242;
const KIT_3: u64 = 243;

/// The first one sums up the rest.
const CI_JOBS: [&str; 13] = [
    "CI All",
    "fmt",
    "clippy",
    "test",
    "doc",
    "tools fmt",
    "tools clippy",
    "tools test",
    "ruff",
    "pytest",
    "shellcheck",
    "markdown",
    "links",
];
const KIT_JOBS: [&str; 4] = ["Kit Build", "Kit Setup", "Kit Smoke", "Kit Report"];

fn run(id: u64, name: &str, run_number: u64, word: &str) -> WorkflowRun {
    WorkflowRun {
        id,
        workflow_id: if name == "CI" { 1 } else { 2 },
        name: Some(name.into()),
        event: "pull_request".into(),
        run_number,
        run_attempt: 1,
        state: state(word),
    }
}

/// A workflow run's jobs, given the state of its suite and of each job.
fn suite(id: u64, word: &str, names: &[&str], words: &[&str]) -> Vec<CheckRun> {
    names
        .iter()
        .zip(words)
        .zip(1u64..)
        .map(|((name, state), index)| job(id * 100 + index, name, state, Some((id, word))))
        .collect()
}

/// Two check runs of an app that isn't GitHub Actions.
fn scanner() -> Vec<CheckRun> {
    vec![
        job(1, "Scanner: Report", "success", None),
        job(2, "Scanner: Alerts", "success", None),
    ]
}

fn checks(overall: &str, listed: Vec<CheckRun>, runs: Vec<WorkflowRun>) -> Checks {
    Checks {
        workflow_runs: complete(runs),
        ..rolled(vec![], Some(rollup(overall, listed)))
    }
}

fn ci_5_canceled() -> Vec<CheckRun> {
    let mut words = vec!["failure"];
    words.extend(["cancelled"; 4]);
    words.extend(["success"; 8]);
    suite(CI_5, "cancelled", &CI_JOBS, &words)
}

fn kit_2_canceled() -> Vec<CheckRun> {
    let words = ["failure", "cancelled", "cancelled", "success"];
    suite(KIT_2, "cancelled", &KIT_JOBS, &words)
}

fn kit_3_done() -> Vec<CheckRun> {
    let words = ["success", "success", "skipped", "success"];
    suite(KIT_3, "success", &KIT_JOBS, &words)
}

/// Every run is in progress, and the earlier ones are being canceled.
fn mid_cancel() -> Checks {
    let mut listed = scanner();
    let mut words = vec!["cancelled", "cancelled", "in_progress"];
    words.extend(["success"; 7]);
    listed.extend(suite(CI_5, "in_progress", &CI_JOBS[3..], &words));
    let words = ["success", "in_progress"];
    listed.extend(suite(KIT_2, "in_progress", &KIT_JOBS[1..3], &words));
    listed.extend(suite(CI_6, "in_progress", &["test"], &["in_progress"]));
    listed.extend(suite(KIT_3, "in_progress", &["Kit Setup"], &["success"]));
    let runs = vec![
        run(CI_5, "CI", 5, "in_progress"),
        run(CI_6, "CI", 6, "in_progress"),
        run(KIT_2, "Kit", 2, "in_progress"),
        run(KIT_3, "Kit", 3, "in_progress"),
    ];
    checks("failure", listed, runs)
}

/// CI's later run is still going, and has no "CI All" yet.
fn later_unfinished() -> Checks {
    let mut listed = scanner();
    listed.extend(ci_5_canceled());
    let mut words = vec!["in_progress"; 3];
    words.extend(["success"; 5]);
    listed.extend(suite(CI_6, "in_progress", &CI_JOBS[1..9], &words));
    listed.extend(kit_2_canceled());
    listed.extend(kit_3_done());
    let mut runs = runs_settled();
    runs[1] = run(CI_6, "CI", 6, "in_progress");
    checks("failure", listed, runs)
}

fn listed_settled() -> Vec<CheckRun> {
    let mut listed = scanner();
    listed.extend(ci_5_canceled());
    listed.extend(suite(CI_6, "success", &CI_JOBS, &["success"; 13]));
    listed.extend(kit_2_canceled());
    listed.extend(kit_3_done());
    listed
}

fn runs_settled() -> Vec<WorkflowRun> {
    vec![
        run(CI_5, "CI", 5, "cancelled"),
        run(CI_6, "CI", 6, "success"),
        run(KIT_2, "Kit", 2, "cancelled"),
        run(KIT_3, "Kit", 3, "success"),
    ]
}

fn settled() -> Checks {
    checks("failure", listed_settled(), runs_settled())
}

#[test]
fn replaced_runs_wait_until_their_later_runs_settle() {
    for (checks, held) in [(mid_cancel(), 2), (later_unfinished(), 1)] {
        assert_eq!(checks.incomplete(), None);
        let verdict = judge(&checks, 0);
        let Verdict::NotYet(NotPassedYet::Unfinished { held: found, .. }) = verdict else {
            panic!("{verdict:?}");
        };
        assert_eq!(found.len(), held);
    }
    assert_eq!(settled().incomplete(), None);
    assert_eq!(judge(&settled(), 0), Verdict::GoodEnough);
}

#[test]
fn without_the_list_replaced_runs_refuse_on_the_counts() {
    for (mut checks, expected) in [
        (
            settled(),
            counts(&[
                ("Success", 27),
                ("Skipped", 1),
                ("Failure", 2),
                ("Cancelled", 6),
            ]),
        ),
        (
            mid_cancel(),
            counts(&[
                ("Pending(InProgress)", 3),
                ("Success", 11),
                ("Cancelled", 2),
            ]),
        ),
    ] {
        if let Some(rollup) = &mut checks.rollup {
            rollup.check_runs.items.clear();
        }
        // No check can be named, and the counts still refuse.
        assert_eq!(refused(judge(&checks, 0)), (vec![], expected, (0, 0)));
    }
}

#[test]
fn a_real_failure_left_over_refuses_with_what_was_ignored() {
    let mut listed = listed_settled();
    listed.push(job(9, "Some App", "failure", None));
    assert_eq!(
        refused(judge(&checks("failure", listed, runs_settled()), 0)),
        (
            vec!["Some App".into()],
            counts(&[("Success", 18), ("Skipped", 1), ("Failure", 1)]),
            (17, 2)
        )
    );
}

#[test]
fn a_canceled_run_with_no_later_run_still_refuses() {
    let listed = suite(CI_5, "cancelled", &CI_JOBS[..2], &["failure", "cancelled"]);
    let checks = checks("failure", listed, vec![run(CI_5, "CI", 5, "cancelled")]);
    assert_eq!(
        refused(judge(&checks, 0)),
        (
            vec!["CI".into(), "CI All".into(), "fmt".into()],
            counts(&[("Failure", 1), ("Cancelled", 1)]),
            (0, 0)
        )
    );
}

#[test]
fn a_later_run_that_fails_still_refuses() {
    let mut runs = runs_settled();
    runs[1] = run(CI_6, "CI", 6, "failure");
    let failed = checks("failure", listed_settled(), runs);
    assert_eq!(refused(judge(&failed, 0)).0, ["CI"]);

    // The same when only the check runs say so.
    let mut listed = listed_settled();
    for job in &mut listed {
        let of = job.suite.as_ref().map(|suite| suite.workflow_run);
        if of == Some(CI_6) && job.name == "test" {
            job.state = state("failure");
        }
    }
    let failed = checks("failure", listed, runs_settled());
    assert_eq!(refused(judge(&failed, 0)).0, ["test"]);
}

#[test]
fn a_later_run_of_another_workflow_or_event_supersedes_nothing() {
    // CI was canceled, and only the other workflow ran again.
    let mut only_kit = settled();
    only_kit.workflow_runs.items.remove(1);
    // CI ran again, but for another event.
    let mut push = settled();
    push.workflow_runs.items[1].event = "push".into();
    for checks in [only_kit, push] {
        let (names, _, aside) = refused(judge(&checks, 0));
        assert_eq!(names, ["CI", "CI All", "fmt", "clippy", "test", "doc"]);
        assert_eq!(aside, (4, 1));
    }
}

#[test]
fn another_apps_check_run_named_like_a_superseded_job_still_refuses() {
    let mut listed = listed_settled();
    listed.push(job(9, "Kit Build", "cancelled", None));
    assert_eq!(
        refused(judge(&checks("failure", listed, runs_settled()), 0)),
        (
            vec!["Kit Build".into()],
            counts(&[("Success", 18), ("Skipped", 1), ("Cancelled", 1)]),
            (17, 2)
        )
    );
}

#[test]
fn a_superseded_suite_that_runs_again_waits() {
    let mut listed = listed_settled();
    for suite in listed.iter_mut().filter_map(|job| job.suite.as_mut()) {
        if suite.workflow_run == KIT_2 {
            suite.state = state("in_progress");
        }
    }
    let checks = checks("failure", listed, runs_settled());
    assert!(unfinished(&judge(&checks, u64::MAX)));
}

#[test]
fn a_list_that_misses_a_check_run_ignores_nothing() {
    let mut short = settled();
    if let Some(rollup) = &mut short.rollup {
        rollup.check_runs.items.pop();
    }
    let (_, tally, aside) = refused(judge(&short, 0));
    assert_eq!(
        tally,
        counts(&[
            ("Success", 27),
            ("Skipped", 1),
            ("Failure", 2),
            ("Cancelled", 6)
        ])
    );
    assert_eq!(aside, (0, 0));

    for word in ["cancelled", "failure"] {
        let mut more = settled();
        if let Some(rollup) = &mut more.rollup {
            for counted in &mut rollup.counts {
                counted.count += u64::from(counted.state == state(word));
            }
        }
        assert_eq!(refused(judge(&more, 0)).2, (0, 0), "{word}");
    }
}

#[test]
fn a_queued_later_run_with_no_suite_yet_waits() {
    for word in ["cancelled", "in_progress"] {
        let mut listed = scanner();
        let words = ["failure", "cancelled", "success"];
        listed.extend(suite(CI_5, word, &CI_JOBS[..3], &words));
        let runs = vec![run(CI_5, "CI", 5, word), run(CI_6, "CI", 6, "queued")];
        let checks = checks("failure", listed, runs);
        assert!(unfinished(&judge(&checks, u64::MAX)), "{word}");
    }
}

#[test]
fn a_replaced_run_that_ends_as_a_failure_refuses() {
    let mut listed = scanner();
    listed.extend(suite(
        CI_5,
        "failure",
        &CI_JOBS[..2],
        &["failure", "success"],
    ));
    listed.extend(suite(CI_6, "success", &CI_JOBS[..2], &["success"; 2]));
    let runs = vec![run(CI_5, "CI", 5, "failure"), run(CI_6, "CI", 6, "success")];
    assert_eq!(
        refused(judge(&checks("failure", listed, runs), 0)),
        (
            vec!["CI All".into()],
            counts(&[("Success", 5), ("Failure", 1)]),
            (0, 0)
        )
    );
}

#[test]
fn a_superseded_failure_needs_a_success_of_the_same_name() {
    for absent in [false, true] {
        let mut listed = listed_settled();
        for job in &mut listed {
            let of = job.suite.as_ref().map(|suite| suite.workflow_run);
            if of == Some(CI_6) && job.name == "CI All" {
                if absent {
                    job.name = "CI Summary".into();
                } else {
                    job.state = state("skipped");
                }
            }
        }
        let checks = checks("failure", listed, runs_settled());
        let (names, _, aside) = refused(judge(&checks, 0));
        assert_eq!(names, ["CI All"]);
        assert_eq!(aside, (16, 2));
    }
}

#[test]
fn a_failed_status_refuses_next_to_ignored_check_runs() {
    let mut checks = settled();
    checks.statuses.items = vec![status("deploy/preview", "failure")];
    assert_eq!(refused(judge(&checks, 0)).0, ["deploy/preview"]);
}

#[test]
fn ignored_check_runs_that_passed_do_not_excuse_a_failed_overall_state() {
    let listed = listed_settled()
        .into_iter()
        .filter(|job| !fails_rollup(&job.state))
        .collect();
    let verdict = judge(&checks("failure", listed, runs_settled()), 0);
    let Verdict::Never(DidNotPass::Overall { state: gave, tally }) = verdict else {
        panic!("{verdict:?}");
    };
    assert_eq!(gave, state("failure"));
    assert_eq!(
        shown(&tally),
        (counts(&[("Success", 18), ("Skipped", 1)]), (9, 2))
    );
}

#[test]
fn a_success_that_was_ignored_does_not_count() {
    let mut listed = suite(CI_5, "cancelled", &CI_JOBS[..2], &["cancelled", "success"]);
    listed.extend(suite(CI_6, "skipped", &CI_JOBS[..1], &["skipped"]));
    let runs = vec![
        run(CI_5, "CI", 5, "cancelled"),
        run(CI_6, "CI", 6, "skipped"),
    ];
    let checks = checks("failure", listed, runs);
    let found = NoSuccess::NoneSucceeded;
    assert_eq!(
        judge(&checks, ALLOWANCE - 1),
        Verdict::NotYet(NotPassedYet::NoSuccess(found))
    );
    assert_eq!(
        judge(&checks, ALLOWANCE),
        Verdict::Never(DidNotPass::NoSuccess {
            found,
            allowance_ms: ALLOWANCE
        })
    );
}
