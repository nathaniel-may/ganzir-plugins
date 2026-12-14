//! The answer to each way that a push can go.

use super::*;

const DONE: PushAnswer = WriteAnswer::Done(());

#[test]
fn an_update_and_a_new_branch_are_pushed_once() {
    let scene = Scene::plain();
    let (answer, now) = scene.run();
    assert_eq!(answer, Ok(DONE));
    assert_eq!(scene.sent(), 1);
    assert_eq!(scene.server.branch(now, &repo(), "topic"), Found::At(new()));

    let mut scene = Scene::update(Bundle::new("fresh", new()));
    scene.push.branch = "fresh".into();
    scene.push.expected = Expected::Absent {
        starts_from: Some(old()),
    };
    let (answer, now) = scene.run();
    assert_eq!(answer, Ok(DONE));
    assert_eq!(scene.sent(), 1);
    assert_eq!(scene.server.branch(now, &repo(), "fresh"), Found::At(new()));
}

#[test]
fn a_branch_that_is_already_there_is_done_and_nothing_is_sent() {
    let scene = Scene::plain();
    let there = Found::At(new());
    scene.server.change(VirtualTime(0), &repo(), "topic", there);
    assert_eq!(scene.answer(), DONE);
    assert_eq!(scene.sent(), 0);
}

#[test]
fn a_branch_that_moved_is_refused_with_where_it_is() {
    // Before git reads it, and after, as the server applies the push.
    for (at, sent) in [(5, 0), (15, 1)] {
        for now in [Found::At(commit("c")), Found::Absent] {
            let scene = Scene::planned(Plan {
                connect_ms: 10,
                land_ms: 10,
                ..Plan::default()
            });
            scene
                .server
                .change(VirtualTime(at), &repo(), "topic", now.clone());
            let now = Some(now);
            assert_eq!(scene.refusal(), PushRefusal::BranchMoved { now });
            assert_eq!(scene.sent(), sent);
        }
    }
}

#[test]
fn a_branch_that_moved_before_the_push_is_refused_even_if_the_read_fails() {
    let scene = Scene::plain();
    scene
        .server
        .change(VirtualTime(0), &repo(), "topic", Found::Absent);
    scene.server.plan_read(0, false);
    assert_eq!(scene.refusal(), PushRefusal::BranchMoved { now: None });
    assert_eq!(scene.sent(), 0);
}

#[test]
fn a_resent_push_with_unreadable_branch_is_unknown() {
    let scene = Scene::planned(Plan {
        fate: Fate::Resent,
        ..Plan::default()
    });
    for _ in 0..=scene.limits.reads_after_ms.len() {
        scene.server.plan_read(0, false);
    }
    let (answer, now) = scene.run();
    assert_eq!(answer, Ok(WriteAnswer::Unknown));
    assert_eq!(scene.sent(), 2);
    assert!(scene.server.has_landed(0, now));
    assert!(!scene.server.has_landed(1, now));
    assert_eq!(now.0, scene.limits.reads_after_ms.iter().sum::<u64>());
}

#[test]
fn a_resent_push_can_be_confirmed_after_a_failed_read() {
    let scene = Scene::planned(Plan {
        fate: Fate::Resent,
        ..Plan::default()
    });
    scene.server.plan_read(0, false);
    assert_eq!(scene.answer(), DONE);
    assert_eq!(scene.sent(), 2);
}

#[test]
fn a_resent_push_can_be_followed_by_another_move() {
    let scene = Scene::planned(Plan {
        fate: Fate::Resent,
        land_ms: 5,
        reply_ms: 5,
        ..Plan::default()
    });
    let now = Found::At(commit("c"));
    scene
        .server
        .change(VirtualTime(8), &repo(), "topic", now.clone());
    assert_eq!(scene.refusal(), PushRefusal::BranchMoved { now: Some(now) });
    assert_eq!(scene.sent(), 2);
    assert!(scene.server.has_landed(0, VirtualTime(8)));
}

#[test]
fn a_landed_push_that_someone_built_on_is_done() {
    let built = commit("d");
    // Curl repeats the push and the first copy lands, or the reply is lost.
    for fate in [Fate::Resent, Fate::LosesReply] {
        let scene = Scene::planned(Plan {
            fate,
            land_ms: 5,
            reply_ms: 5,
            ..Plan::default()
        });
        scene.server.builds_on(built.clone(), new());
        let there = Found::At(built.clone());
        scene.server.change(VirtualTime(8), &repo(), "topic", there);
        let (answer, now) = scene.run();
        assert_eq!(answer, Ok(DONE));
        assert!(scene.server.has_landed(0, now));
        assert!(scene.server.holds(now, &repo(), "topic", &new()));
    }
}

#[test]
fn a_branch_whose_history_lacks_the_commit_is_moved_or_unknown() {
    // A force-push to someone else's commit removes the landed one.
    let elsewhere = commit("c");
    for (fate, refused) in [(Fate::Resent, true), (Fate::LosesReply, false)] {
        let scene = Scene::planned(Plan {
            fate,
            land_ms: 5,
            reply_ms: 5,
            ..Plan::default()
        });
        scene.server.builds_on(elsewhere.clone(), old());
        let there = Found::At(elsewhere.clone());
        scene.server.change(VirtualTime(8), &repo(), "topic", there);
        let (answer, now) = scene.run();
        assert!(scene.server.has_landed(0, now));
        assert!(!scene.server.holds(now, &repo(), "topic", &new()));
        let expected = if refused {
            let now = Some(Found::At(elsewhere.clone()));
            WriteAnswer::NotDone(Failure::Operation(PushRefusal::BranchMoved { now }))
        } else {
            WriteAnswer::Unknown
        };
        assert_eq!(answer, Ok(expected));
    }
}

#[test]
fn a_history_that_cannot_be_read_leaves_the_answers_as_they_were() {
    let built = commit("d");
    for (fate, expected) in [
        (
            Fate::Resent,
            WriteAnswer::NotDone(Failure::Operation(PushRefusal::BranchMoved {
                now: Some(Found::At(built.clone())),
            })),
        ),
        (Fate::LosesReply, WriteAnswer::Unknown),
    ] {
        for (takes_ms, succeeds) in [(0, false), (10, true)] {
            let scene = Scene::planned(Plan {
                fate: fate.clone(),
                land_ms: 5,
                reply_ms: 5,
                ..Plan::default()
            });
            scene.server.builds_on(built.clone(), new());
            let there = Found::At(built.clone());
            scene.server.change(VirtualTime(8), &repo(), "topic", there);
            scene.server.plan_history_read(takes_ms, succeeds);
            assert_eq!(scene.answer(), expected);
        }
    }
    // A branch that is gone has no history to read.
    let scene = Scene::planned(Plan {
        fate: Fate::LosesReply,
        land_ms: 5,
        reply_ms: 5,
        ..Plan::default()
    });
    scene
        .server
        .change(VirtualTime(8), &repo(), "topic", Found::Absent);
    assert_eq!(scene.answer(), WriteAnswer::Unknown);
}

#[test]
fn a_refusal_names_where_the_history_was_read() {
    // The branch moves again between the read of where it is and the read of its history.
    let (first, second) = (commit("c"), commit("e"));
    for (succeeds, now) in [(true, second.clone()), (false, first.clone())] {
        let scene = Scene::planned(Plan {
            fate: Fate::Resent,
            land_ms: 5,
            reply_ms: 5,
            ..Plan::default()
        });
        let at = |time, commit: &String| {
            let there = Found::At(commit.clone());
            scene
                .server
                .change(VirtualTime(time), &repo(), "topic", there);
        };
        at(8, &first);
        at(12, &second);
        scene.server.plan_history_read(5, succeeds);
        let now = Some(Found::At(now));
        assert_eq!(scene.refusal(), PushRefusal::BranchMoved { now });
    }
}

#[test]
fn a_branch_put_back_before_its_history_is_read_is_rejected() {
    let scene = Scene::planned(Plan {
        fate: Fate::Resent,
        land_ms: 5,
        reply_ms: 5,
        ..Plan::default()
    });
    let elsewhere = Found::At(commit("c"));
    scene
        .server
        .change(VirtualTime(8), &repo(), "topic", elsewhere);
    let back = Found::At(old());
    scene.server.change(VirtualTime(12), &repo(), "topic", back);
    scene.server.plan_history_read(5, true);
    assert!(matches!(scene.refusal(), PushRefusal::Rejected { .. }));
}

#[test]
fn a_pushed_commit_keeps_the_history_that_its_bundle_holds() {
    let scene = Scene::plain();
    let (answer, now) = scene.run();
    assert_eq!(answer, Ok(DONE));
    // Someone pushes on top of it with a Request of their own.
    let later = commit("d");
    scene.server.builds_on(later.clone(), new());
    let there = Found::At(later);
    scene.server.change(now, &repo(), "topic", there);
    assert!(scene.server.holds(now, &repo(), "topic", &old()));
}

#[test]
fn a_lost_reply_is_judged_by_where_the_branch_is_and_never_sent_again() {
    let lost = |fate, land_ms, reply_ms| {
        Scene::planned(Plan {
            fate,
            land_ms,
            reply_ms,
            ..Plan::default()
        })
    };
    // It landed, also when the first reads fail, take too long or are too early.
    let scene = lost(Fate::LosesReply, 5, 5);
    scene.server.plan_read(0, false);
    scene.server.plan_read(50, true);
    assert_eq!(scene.answer(), DONE);
    assert_eq!(scene.sent(), 1);
    let scene = lost(Fate::LosesReply, 115, 5);
    assert_eq!(scene.answer(), DONE, "landed after the time limit");
    assert_eq!(scene.sent(), 1);

    // It never arrived, which no read can prove.
    let scene = lost(Fate::NeverArrives, 5, 5);
    assert_eq!(scene.answer(), WriteAnswer::Unknown);
    assert_eq!(scene.sent(), 1);

    // It landed, and the branch moved on before the read.
    let scene = lost(Fate::LosesReply, 5, 5);
    scene
        .server
        .change(VirtualTime(8), &repo(), "topic", Found::At(commit("c")));
    assert_eq!(scene.answer(), WriteAnswer::Unknown);
    assert_eq!(scene.sent(), 1);
}

#[test]
fn a_bundle_that_is_not_what_the_request_says_is_never_sent() {
    let main = || BundleRef {
        name: "refs/heads/main".into(),
        commit: old(),
    };
    let topic = |commit| BundleRef {
        name: "refs/heads/topic".into(),
        commit,
    };
    let plain = || Bundle::new("topic", new());
    for (bundle, expected) in [
        (
            plain().with_ref("refs/heads/main", old()),
            PushRefusal::OtherContents {
                refs: vec![topic(new()), main()],
            },
        ),
        (
            Bundle::new("main", old()),
            PushRefusal::OtherContents { refs: vec![main()] },
        ),
        (
            Bundle::new("topic", commit("c")),
            PushRefusal::OtherContents {
                refs: vec![topic(commit("c"))],
            },
        ),
        (
            plain().lacks(commit("d")),
            PushRefusal::MissingCommits {
                commits: vec![commit("d")],
            },
        ),
        (
            plain().with_bytes(1_001),
            PushRefusal::BundleTooLarge { max_bytes: 1_000 },
        ),
        (
            plain().changes_workflow(workflow()),
            PushRefusal::ChangesWorkflows {
                files: vec![workflow()],
            },
        ),
    ] {
        let scene = Scene::update(bundle);
        assert_eq!(scene.refusal(), expected);
        assert_eq!(scene.sent(), 0);
    }
    let mut scene = Scene::plain();
    scene.push.bundle = "/in/2.bundle".into();
    assert!(matches!(
        scene.refusal(),
        PushRefusal::BundleUnreadable { .. }
    ));
}

#[test]
fn a_branch_that_does_not_build_on_its_base_is_never_sent() {
    let mut scene = Scene::plain();
    scene.push.expected = Expected::At(commit("c"));
    assert_eq!(scene.refusal(), PushRefusal::NotFastForward);
    scene.push.expected = Expected::Absent {
        starts_from: Some(commit("c")),
    };
    assert_eq!(scene.refusal(), PushRefusal::NotFromStart);
    assert_eq!(scene.sent(), 0);
}

#[test]
fn workflow_changes_need_the_requests_word_and_the_tokens_permission() {
    let allows = |scene: &Scene| {
        let push = scene.server.pushes().pop().expect("a push");
        push.permissions.to_string().contains("workflows: write")
    };
    let mut scene = Scene::update(Bundle::new("topic", new()).changes_workflow(workflow()));
    scene.push.workflow_changes = WorkflowChanges::Allow;
    assert_eq!(scene.answer(), DONE);
    assert!(allows(&scene));

    let scene = Scene::plain();
    assert_eq!(scene.answer(), DONE);
    assert!(!allows(&scene));

    // With nothing to compare with, the workflow files can't be judged.
    let mut scene = Scene::plain();
    scene.push.expected = Expected::Absent { starts_from: None };
    assert_eq!(scene.refusal(), PushRefusal::WorkflowChangesUnknown);
    assert_eq!(scene.sent(), 0);
}

#[test]
fn githubs_refusal_is_the_answer_and_changes_nothing() {
    let refused = |reason: &str, remote: &str| {
        let fate = Fate::Refuses {
            reason: reason.into(),
            remote: remote.into(),
        };
        let scene = Scene::planned(Plan {
            fate,
            ..Plan::default()
        });
        let refusal = scene.refusal();
        assert_eq!(scene.sent(), 1);
        refusal
    };
    assert!(matches!(
        refused(
            "push declined due to repository rule violations",
            "remote: error: GH013: Repository rule violations found for refs/heads/topic.\n"
        ),
        PushRefusal::RuleViolation { .. }
    ));
    assert_eq!(
        refused("pre-receive hook declined", "remote: Not today.\n"),
        PushRefusal::Rejected {
            reason: "Not today.; pre-receive hook declined".into()
        }
    );
}

#[test]
fn a_push_that_cannot_begin_is_not_done() {
    let failure = |plan| {
        let scene = Scene::planned(plan);
        let WriteAnswer::NotDone(failure) = scene.answer() else {
            panic!("a push that never began");
        };
        assert_eq!(scene.sent(), 0);
        failure
    };
    let ends = |fate| {
        failure(Plan {
            fate,
            ..Plan::default()
        })
    };
    assert_eq!(ends(Fate::NoLogin(NoLogin::Refused)), Failure::AccessDenied);
    assert_eq!(
        ends(Fate::NoLogin(NoLogin::Unavailable)),
        Failure::TokenUnavailable
    );
    assert_eq!(
        ends(Fate::FailsToConnect {
            error: "fatal: repository 'https://github.com/octo/widgets.git/' not found".into()
        }),
        Failure::NotFound
    );
    for (login_ms, connect_ms) in [(100, 0), (50, 50)] {
        let late = failure(Plan {
            login_ms,
            connect_ms,
            ..Plan::default()
        });
        assert_eq!(late, Failure::Deadline);
    }
    let scene = Scene::update(Bundle::new("topic", new()).checked_in_ms(100));
    assert_eq!(scene.answer(), WriteAnswer::NotDone(Failure::Deadline));
}

#[test]
fn a_missing_or_old_git_is_named() {
    let scene = Scene::plain();
    scene.server.set_git(None);
    assert_eq!(scene.refusal(), PushRefusal::GitMissing);
    for version in ["git version 2.33.9", "git version 1.99", "what"] {
        scene.server.set_git(Some(version));
        assert_eq!(
            scene.refusal(),
            PushRefusal::GitTooOld {
                found: version.into(),
                needed: GitVersion {
                    major: 2,
                    minor: 34
                }
            }
        );
    }
    assert_eq!(scene.sent(), 0);
    scene
        .server
        .set_git(Some("git version 2.34.1 (Apple Git-133)"));
    assert_eq!(scene.answer(), DONE);
}

#[test]
fn a_request_that_cannot_be_used_is_refused_before_git_runs() {
    let refused = |change: fn(&mut PushBundle)| {
        let mut scene = Scene::plain();
        // If git were asked for, the answer would be that it is missing.
        scene.server.set_git(None);
        change(&mut scene.push);
        scene.refusal()
    };
    type Change = fn(&mut PushBundle);
    let changes: [(Change, InvalidPart); 6] = [
        (|push| push.branch = "--force".into(), InvalidPart::Branch),
        (|push| push.branch = "../main".into(), InvalidPart::Branch),
        (|push| push.commit = "main".into(), InvalidPart::Commit),
        (
            |push| push.expected = Expected::At("HEAD".into()),
            InvalidPart::Expected,
        ),
        (
            |push| push.bundle = "--upload-pack=x".into(),
            InvalidPart::BundlePath,
        ),
        (
            |push| push.repo.name = "widgets/../../else".into(),
            InvalidPart::Repository,
        ),
    ];
    for (change, part) in changes {
        assert_eq!(refused(change), PushRefusal::Invalid(part));
    }
}

#[test]
fn a_push_is_only_made_through_access() {
    let push = Scene::plain().push;
    let others = Repository {
        owner: "octo".into(),
        name: "gadgets".into(),
    };
    let access = Access::full()
        .limited(Repositories::Only(vec![others]))
        .allow::<PushBundle>()
        .expect("allowed")
        .build();
    assert_eq!(
        access.request(push.clone()).err(),
        Some(AccessError::Repository(repo()))
    );
    let access = Access::full()
        .limited(Repositories::Only(vec![repo()]))
        .build();
    assert!(matches!(
        access.request(push),
        Err(AccessError::NotAllowed(_))
    ));
}

#[test]
fn a_push_is_stopped_until_git_starts_and_finishes_after_that() {
    let plan = Plan {
        login_ms: 10,
        connect_ms: 10,
        land_ms: 10,
        reply_ms: 10,
        ..Plan::default()
    };
    // Checked at 5 and 10, with a login at 20, sent at 30, landed at 40, answered at 50.
    for at in [0, 3, 7, 12, 19, 22, 35, 45] {
        for stops in [false, true] {
            for fate in [Fate::Answers, Fate::LosesReply] {
                let scene = Scene {
                    cancel_at: (!stops).then_some(at),
                    stop_at: stops.then_some(at),
                    ..Scene::update(Bundle::new("topic", new()).checked_in_ms(5))
                };
                scene.server.plan(Plan {
                    fate,
                    ..plan.clone()
                });
                let (answer, _) = scene.run();
                if at < 20 {
                    assert_eq!(answer, Err(Canceled::Stopped), "at {at}");
                    assert_eq!(scene.sent(), 0, "at {at}");
                } else {
                    assert_eq!(answer, Ok(DONE), "at {at}");
                    assert_eq!(scene.sent(), 1, "at {at}");
                }
            }
        }
    }
}
