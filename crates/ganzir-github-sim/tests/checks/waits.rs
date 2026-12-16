//! How a wait ends, and what it reports on the way.

use super::*;

fn job(name: &str, word: &'static str, run: Option<u64>) -> hub::Job {
    (name.into(), word, run, None)
}

/// A commit with one workflow run and its one job, both in this state.
fn one(word: &'static str) -> Commit {
    Commit {
        runs: vec![(1, word)],
        jobs: vec![job("test", word, Some(1))],
        ..Commit::default()
    }
}

/// A check that runs until this time and then succeeds.
pub fn finishing(at: u64) -> Hub {
    Hub::new(Moment::new(one("in_progress"))).then(at, Moment::new(one("success")))
}

fn steady(commit: Commit) -> Hub {
    Hub::new(Moment::new(commit))
}

fn good(conclusion: &Conclusion<Judge>) -> bool {
    matches!(conclusion, Conclusion::GoodEnough(_))
}

#[test]
fn a_check_that_finishes_between_two_looks_is_found_by_the_next() {
    for seed in SEEDS {
        let ran = Scene::new(finishing(45 * SECOND)).run(seed);
        let Conclusion::GoodEnough(checks) = ran.conclusion() else {
            panic!("{:?}", ran.ended);
        };
        assert_eq!(checks.workflow_runs.items.len(), 1);
        assert_eq!(ran.seen, []);
        let [first, second, third] = ran.looks[..] else {
            panic!("{:?}", ran.looks);
        };
        // An interval lies between the end of one look and the next.
        assert!(first == 0 && second >= INTERVAL && third >= second + INTERVAL);
        assert!(ran.at < 2 * (INTERVAL + LOOK) + LOOK);
    }
}

#[test]
fn a_check_that_finishes_during_a_look_is_never_half_seen() {
    for seed in SEEDS {
        // The change lands at every point of the first look.
        for at in (0..240).step_by(7) {
            let ran = Scene::new(finishing(at)).run(seed);
            assert!(good(ran.conclusion()), "{at}: {:?}", ran.ended);
            assert!(ran.looks.len() <= 2);
        }
    }
}

#[test]
fn a_shifted_read_is_retried_even_when_the_rule_accepts_anything() {
    let before = Commit {
        jobs: (0..101)
            .map(|id| job(&format!("job {id}"), "success", None))
            .collect(),
        ..Commit::default()
    };
    let mut after = before.clone();
    after.jobs.push(job("new job", "success", None));
    // With seed zero the rollup pages are requested at 50 and 80 ms.
    let hub = steady(before).then(65, Moment::new(after));
    let mut scene = Scene::new(hub);
    scene.rule = Judge::Anything;

    let ran = scene.clone().limited_to(LOOK).run(0);
    let shifted = Failure::Operation(ReadChecksRefusal::Shifted);
    assert_eq!(
        *ran.conclusion(),
        Conclusion::TimeRanOut {
            last_look: Some(LastLook::Unreadable(shifted.clone())),
        }
    );
    assert_eq!(ran.seen, [Seen::Failing(shifted.clone())]);
    assert_eq!(ran.looks, [0]);

    let ran = scene.limited_to(2 * INTERVAL).run(0);
    assert_eq!(ran.seen, [Seen::Failing(shifted), Seen::Recovered]);
    assert!(matches!(ran.looks.as_slice(), [0, next] if *next >= INTERVAL));
    let Conclusion::GoodEnough(checks) = ran.conclusion() else {
        panic!("{:?}", ran.ended);
    };
    assert_eq!(checks.rollup.as_ref().unwrap().check_runs.items.len(), 102);
}

#[test]
fn a_head_that_moves_between_pages_ends_the_wait_with_the_new_head() {
    let many = Commit {
        jobs: (0..150)
            .map(|id| job(&format!("job {id}"), "success", None))
            .collect(),
        statuses: (0..150)
            .map(|id| (format!("status {id}"), "success", None))
            .collect(),
        ..Commit::default()
    };
    let moved = Moment {
        head: "ddd",
        ..Moment::new(many.clone())
    };
    let mut ends = [0, 0];
    for seed in 0..12 {
        for at in (1..320).step_by(13) {
            let ran = Scene::new(steady(many.clone()).then(at, moved.clone())).run(seed);
            match ran.conclusion() {
                Conclusion::HeadMoved { head_sha } => {
                    assert_eq!(head_sha, "ddd");
                    ends[0] += 1;
                }
                // GitHub had answered the whole look before the head moved.
                conclusion => {
                    assert!(
                        good(conclusion) && ran.at <= at + LATENCY,
                        "{at}: {}",
                        ran.at
                    );
                    ends[1] += 1;
                }
            }
        }
    }
    assert!(ends.iter().all(|count| *count > 0), "{ends:?}");
}

#[test]
fn a_head_that_reaches_the_pinned_commit_during_a_look_is_looked_at_again() {
    let before = Moment {
        head: "older",
        ..Moment::new(one("success"))
    };
    let arrived = |failure: &Failure<ReadChecksRefusal>| {
        matches!(failure, Failure::Operation(ReadChecksRefusal::HeadMoved { from, pull })
            if from == "older" && pull.head.sha == HEAD)
    };
    let mut kinds = [0, 0];
    for seed in SEEDS {
        for at in (1..200).step_by(9) {
            let hub = Hub::new(before.clone()).then(at, Moment::new(one("success")));
            let ran = Scene::new(hub.clone()).run(seed);
            if let Conclusion::HeadMoved { head_sha } = ran.conclusion() {
                assert_eq!(head_sha, "older");
                assert_eq!(ran.seen, []);
                kinds[0] += 1;
                continue;
            }
            assert!(good(ran.conclusion()));
            if ran.looks.len() == 1 {
                continue;
            }
            // The read that saw the move is a failed one, and says so.
            let [Seen::Failing(failure), Seen::Recovered] = &ran.seen[..] else {
                panic!("{:?}", ran.seen);
            };
            assert!(arrived(failure));
            let ran = Scene::new(hub).limited_to(10 * SECOND).run(seed);
            let Conclusion::TimeRanOut { last_look } = ran.conclusion() else {
                panic!("{:?}", ran.ended);
            };
            assert!(matches!(last_look, Some(LastLook::Unreadable(failure)) if arrived(failure)));
            kinds[1] += 1;
        }
    }
    assert!(kinds.iter().all(|count| *count > 0), "{kinds:?}");
}

#[test]
fn a_head_that_arrives_after_failing_reads_is_no_recovery() {
    let before = Moment {
        head: "older",
        ..Moment::new(one("success"))
    };
    let mut found = 0;
    for seed in SEEDS {
        for at in (0..240).step_by(20) {
            let hub = Hub::new(before.clone())
                .then(INTERVAL + at, Moment::new(one("success")))
                .failing(0..SECOND, Fault::Lost);
            // The limit passes after the second look and before a third.
            let ran = Scene::new(hub).limited_to(2 * INTERVAL - 1).run(seed);
            let Conclusion::TimeRanOut { last_look } = ran.conclusion() else {
                continue;
            };
            assert!(matches!(
                last_look,
                Some(LastLook::Unreadable(Failure::Operation(
                    ReadChecksRefusal::HeadMoved { .. }
                )))
            ));
            assert_eq!(ran.seen, [Seen::Failing(Failure::Unavailable)]);
            found += 1;
        }
    }
    assert!(found > 0);
}

#[test]
fn a_head_that_moves_away_after_failing_reads_is_no_recovery() {
    let mut found = [0, 0];
    for seed in SEEDS {
        for at in (0..240).step_by(20) {
            for state in ["open", "closed", "merged"] {
                let moved = Moment {
                    state,
                    head: "ddd",
                    ..Moment::new(one("success"))
                };
                let hub = steady(one("in_progress"))
                    .then(INTERVAL + at, moved)
                    .failing(0..SECOND, Fault::Lost);
                let ran = Scene::new(hub).run(seed);
                match ran.conclusion() {
                    Conclusion::HeadMoved { .. } => assert_eq!(state, "open"),
                    Conclusion::Closed => assert_eq!(state, "closed"),
                    Conclusion::Merged { .. } => assert_eq!(state, "merged"),
                    other => panic!("{other:?}"),
                }
                let failing = Seen::Failing(Failure::Unavailable);
                if ran.seen == [failing.clone()] {
                    // The head moved during the second look, which read no checks.
                    found[0] += 1;
                } else {
                    assert_eq!(ran.seen, [failing, Seen::Recovered]);
                    found[1] += 1;
                }
            }
        }
    }
    assert!(found.iter().all(|count| *count > 0), "{found:?}");
}

#[test]
fn a_failing_check_that_a_later_run_replaces_does_not_refuse() {
    let replaced = |word, later| Commit {
        runs: vec![(2, later), (1, word)],
        jobs: vec![
            // This job sums up the others, and fails when they are canceled.
            job("all", "failure", Some(1)),
            job("test", "cancelled", Some(1)),
            job("all", later, Some(2)),
            job("test", later, Some(2)),
        ],
        ..Commit::default()
    };
    for seed in SEEDS {
        let hub = steady(one("in_progress"))
            .then(20 * SECOND, Moment::new(replaced("in_progress", "queued")))
            .then(
                50 * SECOND,
                Moment::new(replaced("cancelled", "in_progress")),
            )
            .then(80 * SECOND, Moment::new(replaced("cancelled", "success")));
        let ran = Scene::new(hub).run(seed);
        assert!(good(ran.conclusion()), "{:?}", ran.ended);
        assert_eq!(ran.looks.len(), 4);

        // The later run fails by itself.
        let hub = steady(replaced("cancelled", "in_progress"))
            .then(20 * SECOND, Moment::new(replaced("cancelled", "failure")));
        let ran = Scene::new(hub).run(seed);
        let Conclusion::Refused(DidNotPass::Checks { refusing, .. }) = ran.conclusion() else {
            panic!("{:?}", ran.ended);
        };
        assert!(!refusing.is_empty());
    }
}

#[test]
fn no_checks_at_all_waits_until_the_allowance_has_passed() {
    for seed in SEEDS {
        let ran = Scene::new(steady(Commit::default())).run(seed);
        assert_eq!(
            *ran.conclusion(),
            Conclusion::Refused(DidNotPass::NoSuccess {
                found: NoSuccess::NoChecks,
                allowance_ms: 10 * MINUTE,
            })
        );
        assert!((10 * MINUTE..10 * MINUTE + INTERVAL + 2 * LOOK).contains(&ran.at));

        // A first check that turns up within it counts.
        let late = steady(Commit::default()).then(9 * MINUTE, Moment::new(one("success")));
        let ran = Scene::new(late).run(seed);
        assert!(good(ran.conclusion()));
        assert!(ran.at > 9 * MINUTE && ran.at < 10 * MINUTE);
    }
}

#[test]
fn reads_that_fail_and_recover_are_reported_once_each() {
    for seed in SEEDS {
        for (fault, failure) in [
            (Fault::Lost, Failure::Unavailable),
            (Fault::Status(502), Failure::Unavailable),
            (
                Fault::RateLimited(None),
                Failure::RateLimited { retry_at: None },
            ),
        ] {
            // Two spells of several failing looks each, with a look that works in between.
            let hub = finishing(8 * MINUTE)
                .failing(20 * SECOND..3 * MINUTE, fault)
                .failing(5 * MINUTE..7 * MINUTE, fault);
            let ran = Scene::new(hub).run(seed);
            assert!(good(ran.conclusion()), "{:?}", ran.ended);
            let failing = Seen::Failing(failure);
            let spell = [failing.clone(), Seen::Recovered];
            assert_eq!(ran.seen, [spell.clone(), spell].concat());
        }
    }
}

#[test]
fn recovery_is_reported_before_the_wait_ends() {
    for seed in SEEDS {
        let hub = steady(one("success")).failing(0..10 * SECOND, Fault::Lost);
        let ran = Scene::new(hub).run(seed);
        assert!(good(ran.conclusion()));
        let failing = Seen::Failing(Failure::Unavailable);
        assert_eq!(ran.seen, [failing, Seen::Recovered]);
    }
}

#[test]
fn a_failure_that_stays_ends_the_wait() {
    for seed in SEEDS {
        for (status, failure) in [(401, Failure::AccessDenied), (404, Failure::NotFound)] {
            let hub =
                steady(one("in_progress")).failing(45 * SECOND..MINUTE * 60, Fault::Status(status));
            let ran = Scene::new(hub).run(seed);
            assert_eq!(*ran.conclusion(), Conclusion::Unreadable(failure));
            // The Response says it, so no Fact does.
            assert_eq!(ran.seen, []);
            assert_eq!(ran.looks.len(), 3);
        }
    }
}

#[test]
fn a_rate_limit_is_waited_out_until_githubs_time() {
    for seed in SEEDS {
        let until = 4 * MINUTE;
        let reset = (START + until) / SECOND;
        let hub = steady(one("success")).failing(0..until, Fault::RateLimited(Some(reset)));
        let ran = Scene::new(hub).run(seed);
        assert!(good(ran.conclusion()));
        assert_eq!(ran.looks, [0, until]);
        let failure = Failure::RateLimited {
            retry_at: Some(reset),
        };
        assert_eq!(ran.seen, [Seen::Failing(failure), Seen::Recovered]);

        // A time that has passed already doesn't hurry the next look.
        let hub =
            steady(one("success")).failing(0..SECOND, Fault::RateLimited(Some(START / SECOND)));
        let ran = Scene::new(hub).run(seed);
        let [0, second] = ran.looks[..] else {
            panic!("{:?}", ran.looks);
        };
        assert!((INTERVAL + 1..INTERVAL + LOOK).contains(&second));

        // Without a time the pause is a minute.
        let hub = steady(one("success")).failing(0..SECOND, Fault::RateLimited(None));
        let ran = Scene::new(hub).run(seed);
        let [0, second] = ran.looks[..] else {
            panic!("{:?}", ran.looks);
        };
        assert!((MINUTE..MINUTE + LOOK).contains(&second));
    }
}

#[test]
fn a_limit_ends_the_wait_with_what_the_last_look_found() {
    let last = |ran: &Ran| match ran.conclusion() {
        Conclusion::TimeRanOut { last_look } => last_look.clone(),
        other => panic!("{other:?}"),
    };
    for seed in SEEDS {
        // At rest, at the beginning of a look, and within one.
        for limit in [10 * SECOND, INTERVAL + 100, 5 * MINUTE] {
            let ran = Scene::new(steady(one("in_progress")))
                .limited_to(limit)
                .run(seed);
            assert!(matches!(
                last(&ran),
                Some(LastLook::NotYet(NotPassedYet::Unfinished { .. }))
            ));
            assert_eq!(ran.at, limit);
        }
        for limit in [0, 1] {
            let ran = Scene::new(steady(one("success")))
                .limited_to(limit)
                .run(seed);
            assert_eq!((last(&ran), ran.at), (None, limit));
        }
        // The limit ends a wait that is sitting out a rate limit, too.
        let reset = (START + 60 * MINUTE) / SECOND;
        let fault = Fault::RateLimited(Some(reset));
        let hub = steady(one("success")).failing(0..60 * MINUTE, fault);
        let ran = Scene::new(hub).limited_to(MINUTE).run(seed);
        let failure = Failure::RateLimited {
            retry_at: Some(reset),
        };
        assert_eq!(last(&ran), Some(LastLook::Unreadable(failure)));
        assert_eq!(ran.at, MINUTE);
    }
}

/// Times that cover each step of a wait: each call of a look, and the rest after it.
///
/// The first is 1 ms. A shutdown due at once can stop the application before
/// it reaches Running, so no wait would begin.
fn moments() -> impl Iterator<Item = u64> {
    (0..250)
        .step_by(5)
        .map(|at: u64| at.max(1))
        .chain([SECOND, INTERVAL - 1])
        .chain((INTERVAL..INTERVAL + 400).step_by(20))
}

/// A wait that never ends by itself, healthy or failing in either way.
fn endless() -> [Hub; 3] {
    let hub = steady(one("in_progress"));
    let reset = (START + 60 * MINUTE) / SECOND;
    [
        hub.clone(),
        hub.clone().failing(0..60 * MINUTE, Fault::Lost),
        hub.failing(0..60 * MINUTE, Fault::RateLimited(Some(reset))),
    ]
}

#[test]
fn canceling_ends_the_wait_at_once_in_every_state() {
    for seed in 0..8 {
        for hub in endless() {
            for at in moments() {
                let mut scene = Scene::new(hub.clone()).limited_to(60 * MINUTE);
                scene.cancel_at = Some(at);
                let ran = scene.run(seed);
                assert_eq!(*ran.only(), Err(Canceled::Stopped), "{at}");
                assert_eq!(ran.at, at);
            }
        }
    }
}

#[test]
fn stopping_ends_every_wait_at_once_in_every_state() {
    for seed in 0..8 {
        for hub in endless() {
            for at in moments() {
                let mut scene = Scene::new(hub.clone());
                scene.waits = vec![wait(), wait().with_limit_ms(60 * MINUTE), wait()];
                scene.stop_at = Some(at);
                let ran = scene.run(seed);
                for (_, ended) in &ran.ended {
                    assert_eq!(*ended, Err(Canceled::Stopped), "{at}");
                }
                // No Hold kept the application from exiting.
                assert_eq!(ran.at, at);
            }
        }
    }
}

#[test]
fn a_pull_request_that_is_merged_closed_or_a_draft_ends_the_wait_whatever_its_checks() {
    let green = Moment::new(one("success"));
    let elsewhere = || "ddd".to_string();
    for seed in SEEDS {
        for (moment, conclusion) in [
            (
                Moment {
                    state: "merged",
                    head: "ddd",
                    ..green.clone()
                },
                Conclusion::Merged {
                    head_sha: elsewhere(),
                },
            ),
            (
                Moment {
                    state: "merged",
                    draft: true,
                    ..Moment::new(one("failure"))
                },
                Conclusion::Merged {
                    head_sha: HEAD.into(),
                },
            ),
            (
                Moment {
                    state: "closed",
                    draft: true,
                    head: "ddd",
                    ..green.clone()
                },
                Conclusion::Closed,
            ),
            (
                Moment {
                    draft: true,
                    head: "ddd",
                    ..green.clone()
                },
                Conclusion::Draft,
            ),
            (
                Moment {
                    head: "ddd",
                    ..green.clone()
                },
                Conclusion::HeadMoved {
                    head_sha: elsewhere(),
                },
            ),
        ] {
            let ran = Scene::new(Hub::new(moment.clone())).run(seed);
            assert_eq!(*ran.conclusion(), conclusion);
            // The same when it happens while the wait goes on.
            let hub = steady(one("in_progress")).then(10 * SECOND, moment);
            let ran = Scene::new(hub).run(seed);
            assert_eq!(*ran.conclusion(), conclusion);
            assert_eq!(ran.looks.len(), 2);
        }
    }
}

#[test]
fn an_incomplete_read_is_never_good_enough_under_any_rule() {
    let concealing = Commit {
        concealed: 1,
        ..one("success")
    };
    for seed in SEEDS {
        let mut scene = Scene::new(steady(concealing.clone()));
        let ran = scene.run(seed);
        let Conclusion::Refused(DidNotPass::Incomplete(missing)) = ran.conclusion() else {
            panic!("{:?}", ran.ended);
        };
        assert!(missing.check_runs && !missing.workflow_runs && !missing.statuses);

        scene.rule = Judge::Anything;
        let incomplete = Conclusion::Incomplete(*missing);
        assert_eq!(*scene.run(seed).conclusion(), incomplete);
        // Nor does such a rule see a commit that isn't the one asked about.
        scene.hub = Hub::new(Moment {
            head: "ddd",
            ..Moment::new(one("success"))
        });
        let ran = scene.run(seed);
        assert!(matches!(ran.conclusion(), Conclusion::HeadMoved { .. }));
    }
}

#[test]
fn waits_run_side_by_side_and_end_by_themselves() {
    for seed in SEEDS {
        let mut scene = Scene::new(finishing(45 * SECOND));
        let elsewhere = ChecksAwaited::new(repo(), 3, "other");
        scene.waits = vec![wait(), elsewhere, wait().with_limit_ms(10 * SECOND)];
        let ran = scene.run(seed);
        let ended: BTreeMap<_, _> = ran.ended.iter().cloned().collect();
        assert!(ended[&0].as_ref().is_ok_and(good));
        assert!(matches!(&ended[&1], Ok(Conclusion::HeadMoved { head_sha }) if head_sha == HEAD));
        assert!(matches!(&ended[&2], Ok(Conclusion::TimeRanOut { .. })));
    }
}

#[test]
fn a_wait_outside_the_access_handle_is_not_allowed() {
    let elsewhere = Repository {
        name: "gadgets".into(),
        ..repo()
    };
    let narrow = Access::full().limited(Repositories::Only(vec![elsewhere]));
    let mut scene = Scene::new(steady(one("success")));
    scene.access = narrow.allow::<ReadChecks>().expect("allowed").build();
    let ran = scene.run(0);
    let refused = AccessError::Repository(repo());
    assert_eq!(*ran.conclusion(), Conclusion::NotAllowed(refused));
    assert!(ran.looks.is_empty());
}

#[test]
fn a_required_check_uses_the_named_posters_id() {
    use ganzir_github_pull_requests::{CheckPoster, RequiredCheck};

    let name = "company/ci";
    let job = |app| (name.into(), "success", None, app);
    let status = |word, creator| (name.into(), word, creator);
    let app = CheckPoster::App(42);
    let account = CheckPoster::StatusAccount(42);
    let trusted_job = job(Some((Some(42), "renamed-ci")));
    let other_job = job(Some((Some(7), "company-ci")));
    let actions_job = job(Some((Some(15368), "github-actions")));
    let unknown_job = job(None);
    let trusted = Some((42, "renamed-ci[bot]", "Bot"));
    let other = Some((7, "company-ci[bot]", "Bot"));
    let actions = Some((41898282, "github-actions[bot]", "Bot"));
    let person = Some((8, "octocat", "User"));

    for (poster, jobs, statuses, passes) in [
        (Some(app), vec![trusted_job.clone()], vec![], true),
        (Some(app), vec![other_job.clone()], vec![], false),
        (Some(app), vec![actions_job.clone()], vec![], false),
        (Some(app), vec![unknown_job.clone()], vec![], false),
        (
            Some(app),
            vec![job(Some((None, "renamed-ci")))],
            vec![],
            false,
        ),
        (
            Some(app),
            vec![
                other_job.clone(),
                actions_job,
                unknown_job,
                trusted_job.clone(),
            ],
            vec![],
            true,
        ),
        (Some(app), vec![], vec![status("success", trusted)], false),
        (None, vec![other_job], vec![], true),
        (None, vec![], vec![status("success", other)], true),
        (Some(account), vec![trusted_job], vec![], false),
        (
            Some(account),
            vec![],
            vec![status("success", trusted)],
            true,
        ),
        (Some(account), vec![], vec![status("success", other)], false),
        (
            Some(account),
            vec![],
            vec![status("success", actions)],
            false,
        ),
        (
            Some(account),
            vec![],
            vec![status("success", person)],
            false,
        ),
        (Some(account), vec![], vec![status("success", None)], false),
        (
            Some(account),
            vec![],
            vec![
                status("success", other),
                status("success", None),
                status("success", trusted),
            ],
            true,
        ),
        (
            Some(account),
            vec![],
            vec![
                status("success", other),
                status("failure", trusted),
                status("success", trusted),
            ],
            false,
        ),
    ] {
        let requirement = RequiredCheck {
            name: name.into(),
            poster,
        };
        let mut scene = Scene::new(steady(Commit {
            jobs,
            statuses,
            ..Commit::default()
        }))
        .limited_to(LOOK);
        scene.rule = Judge::Default(AllChecksPass {
            required: vec![requirement.clone()],
            ..AllChecksPass::default()
        });
        let ran = scene.run(0);
        if passes {
            assert!(
                good(ran.conclusion()),
                "{requirement:?}: {:?}",
                ran.conclusion()
            );
        } else {
            assert_eq!(
                *ran.conclusion(),
                Conclusion::TimeRanOut {
                    last_look: Some(LastLook::NotYet(NotPassedYet::Required {
                        checks: vec![requirement],
                        waiting: None,
                    })),
                }
            );
        }
    }
}

#[test]
fn commit_status_contexts_are_case_insensitive() {
    use ganzir_github_pull_requests::{CheckPoster, RequiredCheck};

    let creator = Some((42, "ci[bot]", "Bot"));
    let commit = Commit {
        statuses: vec![
            ("Company/CI".into(), "success", creator),
            ("company/ci".into(), "failure", creator),
        ],
        ..Commit::default()
    };
    let mut scene = Scene::new(steady(commit)).limited_to(LOOK);
    scene.rule = Judge::Default(AllChecksPass {
        required: vec![RequiredCheck {
            name: "COMPANY/CI".into(),
            poster: Some(CheckPoster::StatusAccount(42)),
        }],
        ..AllChecksPass::default()
    });
    let ran = scene.run(0);
    let Conclusion::GoodEnough(checks) = ran.conclusion() else {
        panic!("{:?}", ran.conclusion());
    };
    assert_eq!(checks.statuses.items.len(), 1);
    assert_eq!(checks.statuses.items[0].context, "Company/CI");
}

#[test]
fn a_wrong_poster_is_reported_alongside_waiting_or_refusing_checks() {
    use ganzir_github_pull_requests::{CheckPoster, RequiredCheck};

    let name = "company/ci";
    let requirement = RequiredCheck {
        name: name.into(),
        poster: Some(CheckPoster::App(42)),
    };
    for word in ["in_progress", "failure"] {
        let commit = Commit {
            jobs: vec![(name.into(), word, None, Some((Some(7), "other-ci")))],
            ..Commit::default()
        };
        let mut scene = Scene::new(steady(commit)).limited_to(LOOK);
        scene.rule = Judge::Default(AllChecksPass {
            required: vec![requirement.clone()],
            ..AllChecksPass::default()
        });
        let ran = scene.run(0);
        match ran.conclusion() {
            Conclusion::TimeRanOut {
                last_look: Some(LastLook::NotYet(NotPassedYet::Required { checks, waiting })),
            } if word == "in_progress" => {
                assert_eq!(checks.as_slice(), std::slice::from_ref(&requirement));
                assert!(matches!(
                    waiting.as_deref(),
                    Some(NotPassedYet::Unfinished { .. })
                ));
            }
            Conclusion::Refused(DidNotPass::Required { checks, refusal }) if word == "failure" => {
                assert_eq!(checks.as_slice(), std::slice::from_ref(&requirement));
                assert!(matches!(refusal.as_ref(), DidNotPass::Checks { .. }));
            }
            other => panic!("{word}: {other:?}"),
        }
    }
}
