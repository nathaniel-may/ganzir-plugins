//! The answer to each way that a push can go, and what it leaves on the server.

use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use ganzir::Canceled;
use ganzir_github::{Failure, WriteAnswer};
use ganzir_github_push::{
    BundleRef, Expected, Found, GitVersion, Limits, PushAnswer, PushBundle, PushRefusal,
};
use ganzir_github_push_tokio::Git;

use crate::{
    server::{Act, SilentClose},
    world::{Interrupt, TOKEN, Tokens, World, git, running},
};

const DONE: PushAnswer = WriteAnswer::Done(());

#[test]
fn a_new_branch_and_an_update_are_pushed() {
    let world = World::new();
    let push = world.topic();
    assert_eq!(world.answer(&push), DONE);
    assert_eq!(world.served("topic"), Some(push.commit.clone()));
    assert_eq!(world.served("main"), Some(world.base.clone()));
    assert_eq!(world.server.pushes(), 1);

    world.write("README.md", "more\n");
    let next = PushBundle {
        expected: Expected::At(push.commit),
        ..world.push(&world.commit("another change"))
    };
    assert_eq!(world.answer(&next), DONE);
    assert_eq!(world.served("topic"), Some(next.commit));
    assert_eq!(world.server.pushes(), 2);
}

/// Does what `World::topic` does, with a push that git has to stream.
fn large(world: &World) -> PushBundle {
    world.switch("topic", &world.base);
    // Text that doesn't compress, beyond the size at which git streams a push.
    let mut state = 1_u64;
    let noise: String = (0..3 * 1024 * 1024)
        .map(|_| {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1);
            char::from(b' ' + u8::try_from((state >> 33) % 95).unwrap())
        })
        .collect();
    world.write("noise.txt", &noise);
    let push = world.push(&world.commit("large"));
    assert!(std::fs::metadata(&push.bundle).unwrap().len() > 2 * 1024 * 1024);
    push
}

#[test]
fn a_push_too_large_for_one_request_body_lands() {
    let world = World::new();
    let push = large(&world);
    assert_eq!(world.answer(&push), DONE);
    assert_eq!(world.served("topic"), Some(push.commit));
}

#[test]
fn a_branch_that_is_already_there_is_done_without_a_push() {
    let world = World::new();
    let push = world.topic();
    world.serve("topic", &push.commit);
    assert_eq!(world.answer(&push), DONE);
    assert_eq!(world.server.pushes(), 0);
}

#[test]
fn a_branch_that_moved_before_the_push_is_refused() {
    let world = World::new();
    let update = world.update();
    let elsewhere = {
        world.switch("other", &world.base);
        world.commit("diverged")
    };
    let moved = |now| PushRefusal::BranchMoved { now: Some(now) };

    // A branch that the bundle's history doesn't hold.
    world.serve("topic", &elsewhere);
    let there = || Found::At(elsewhere.clone());
    assert_eq!(world.refusal(&update), moved(there()));
    let fresh = PushBundle {
        expected: Expected::Absent {
            starts_from: Some(world.base.clone()),
        },
        ..update.clone()
    };
    assert_eq!(world.refusal(&fresh), moved(there()));
    assert_eq!(world.served("topic"), Some(elsewhere.clone()));

    // A new branch exists already, at a commit that the push would fast-forward from.
    world.serve("topic", &world.base);
    let base = Found::At(world.base.clone());
    assert_eq!(world.refusal(&fresh), moved(base));
    assert_eq!(world.served("topic"), Some(world.base.clone()));

    // A branch to update is gone. The push would create it.
    git(
        &world.repository(),
        &["update-ref", "-d", "refs/heads/topic"],
    );
    assert_eq!(world.refusal(&update), moved(Found::Absent));
    assert_eq!(world.served("topic"), None);
    assert_eq!(world.server.pushes(), 0);
}

#[test]
fn a_branch_that_moves_during_the_push_is_refused() {
    let world = World::new();
    let update = world.update();
    world.switch("other", &world.base);
    let elsewhere = world.commit("diverged");
    world.serve("other", &elsewhere);
    let moves = Act::MoveFirst("refs/heads/topic".into(), elsewhere.clone());
    world.server.on_push(moves);
    assert_eq!(
        world.refusal(&update),
        PushRefusal::BranchMoved {
            now: Some(Found::At(elsewhere.clone()))
        }
    );
    assert_eq!(world.served("topic"), Some(elsewhere));
    assert_eq!(world.server.pushes(), 1);
}

#[test]
fn a_lost_reply_is_answered_by_where_the_branch_is_and_never_sent_again() {
    for (act, landed) in [(Act::DropAfter, true), (Act::DropBefore, false)] {
        for make in [World::topic, World::update] {
            let world = World::new();
            let push = make(&world);
            world.server.on_push(act.clone());
            let answer = world.answer(&push);
            assert_eq!(world.server.pushes(), 1);
            if landed {
                assert_eq!(answer, DONE);
                assert_eq!(world.served("topic"), Some(push.commit));
            } else {
                assert_eq!(answer, WriteAnswer::Unknown);
                assert_ne!(world.served("topic"), Some(push.commit));
            }
        }
    }
}

#[test]
fn a_server_that_closes_without_saying_so_gets_no_false_answer() {
    for when in [SilentClose::BeforeActing, SilentClose::AfterActing] {
        for (make, streamed) in [(World::topic as fn(&World) -> _, false), (large, true)] {
            let world = World::new();
            let push = make(&world);
            let repository = world.repository();
            git(&repository, &["config", "core.logAllRefUpdates", "always"]);
            world.server.close_silently(when);
            let answer = world.answer(&push);
            // Git did use connections a second time.
            assert!(world.server.cut() > 0);
            if when == SilentClose::AfterActing && !streamed {
                // curl sent again the push that the server had acted on.
                assert_eq!(world.server.pushes(), 2);
            }

            let moves = std::fs::read_to_string(repository.join("logs/refs/heads/topic"))
                .map_or(0, |log| log.lines().count());
            let landed = world.served("topic") == Some(push.commit);
            assert_eq!(moves, usize::from(landed), "{when:?}");
            match answer {
                DONE => assert!(landed, "{when:?}"),
                WriteAnswer::Unknown => {}
                WriteAnswer::NotDone(_) => panic!("{when:?}: {answer:?}"),
            }
        }
    }
}

/// How a push that may have been sent goes on, before the plugin reads the branch.
struct After {
    /// Curl repeats the push and the server refuses the copy, or else the reply is lost.
    resent: bool,
    /// Where someone moves the branch after the first copy landed: on a commit built on it,
    /// or by force on one that isn't.
    built_on: bool,
    /// The server fails every read after the first one.
    fetch_fails: bool,
}

impl After {
    /// Runs the push and returns the answer, where the branch was moved to, and the world.
    fn run(&self) -> (PushAnswer, String, World) {
        let world = World::new();
        let push = world.topic();
        let later = if self.built_on {
            world.switch("later", &push.commit);
            world.write("README.md", "built on it\n");
            world.commit("built on it")
        } else {
            world.switch("later", &world.base);
            world.commit("diverged")
        };
        let (work, repository) = (world.work(), world.repository());
        let refspec = format!("+{later}:refs/heads/topic");
        let move_branch = move || {
            git(
                &work,
                &["push", "--quiet", repository.to_str().unwrap(), &refspec],
            );
        };
        let server = world.server.clone();
        let (resent, fetch_fails) = (self.resent, self.fetch_fails);
        let landed = push.commit.clone();
        let served = world.repository();
        let reads = std::sync::atomic::AtomicUsize::new(0);
        let pushed = AtomicBool::new(false);
        if resent {
            world.server.close_silently(SilentClose::AfterActing);
        }
        world.server.on_request(move |seen| {
            let read = seen.path.ends_with("/info/refs");
            if seen.is_push() {
                pushed.store(true, Ordering::Relaxed);
                if !resent {
                    return Act::DropAfter;
                }
                // This is curl's repeat. The first copy landed, so the repeat is refused.
                server.close_normally();
                assert_eq!(git(&served, &["rev-parse", "refs/heads/topic"]), landed);
                move_branch();
            } else if read && pushed.load(Ordering::Relaxed) {
                let count = reads.fetch_add(1, Ordering::Relaxed);
                if !resent && count == 0 {
                    assert_eq!(git(&served, &["rev-parse", "refs/heads/topic"]), landed);
                    move_branch();
                }
                if fetch_fails && count > 0 {
                    return Act::Status(503, None);
                }
            }
            Act::Serve
        });
        let answer = world.answer(&push);
        assert_eq!(world.server.pushes(), 1 + usize::from(self.resent));
        assert_eq!(world.served("topic"), Some(later.clone()));
        (answer, later, world)
    }
}

#[test]
fn a_landed_push_that_someone_built_on_is_done() {
    for resent in [true, false] {
        let after = After {
            resent,
            built_on: true,
            fetch_fails: false,
        };
        let (answer, _, world) = after.run();
        assert_eq!(answer, DONE, "resent: {resent}");
        let read = |progress: &ganzir_github_push::Progress| {
            progress.event
                == ganzir_github_push::Event::HistoryRead(ganzir_github_push::History::Holds)
        };
        assert!(world.progress.borrow().iter().any(read));
    }
}

#[test]
fn a_branch_whose_history_lacks_the_commit_is_moved_or_unknown() {
    // A force-push removes the landed commit before the read.
    for resent in [true, false] {
        let after = After {
            resent,
            built_on: false,
            fetch_fails: false,
        };
        let (answer, later, _) = after.run();
        let expected = if resent {
            let now = Some(Found::At(later));
            WriteAnswer::NotDone(Failure::Operation(PushRefusal::BranchMoved { now }))
        } else {
            WriteAnswer::Unknown
        };
        assert_eq!(answer, expected, "resent: {resent}");
    }
}

#[test]
fn a_history_that_cannot_be_fetched_leaves_the_answers_as_they_were() {
    for resent in [true, false] {
        let after = After {
            resent,
            built_on: true,
            fetch_fails: true,
        };
        let (answer, later, world) = after.run();
        let expected = if resent {
            let now = Some(Found::At(later));
            WriteAnswer::NotDone(Failure::Operation(PushRefusal::BranchMoved { now }))
        } else {
            WriteAnswer::Unknown
        };
        assert_eq!(answer, expected, "resent: {resent}");
        let unread = |progress: &ganzir_github_push::Progress| {
            progress.event
                == ganzir_github_push::Event::HistoryRead(ganzir_github_push::History::Unread)
        };
        assert!(world.progress.borrow().iter().any(unread));
    }
}

#[test]
fn a_silent_close_after_acting_with_failed_branch_reads_is_unknown() {
    let world = World::new();
    let push = world.topic();
    world.server.close_silently(SilentClose::AfterActing);
    let resent = AtomicBool::new(false);
    world.server.on_request(move |seen| {
        if seen.is_push() {
            // The silently closed connection bypasses this callback.
            // This is the resend on a new connection.
            resent.store(true, Ordering::Relaxed);
        }
        if resent.load(Ordering::Relaxed) && seen.path.ends_with("/info/refs") {
            Act::Status(503, None)
        } else {
            Act::Serve
        }
    });

    let answer = world.answer(&push);
    assert_eq!(world.server.pushes(), 2);
    assert_eq!(world.served("topic"), Some(push.commit));
    assert_eq!(answer, WriteAnswer::Unknown);
    let reads = world
        .server
        .seen()
        .iter()
        .rev()
        .take_while(|seen| !seen.is_push())
        .filter(|seen| seen.path.ends_with("/info/refs"))
        .count();
    assert_eq!(reads, 1 + World::limits().reads_after_ms.len());
}

#[test]
fn at_the_time_limit_a_push_is_judged_by_where_the_branch_is() {
    let world = World::new();
    let push = world.topic();
    let limits = |push_ms| Limits {
        push_ms,
        ..World::limits()
    };
    world.server.on_push(Act::Hang);
    // Enough for the push to land on a busy machine.
    let answer = world.run(&push, limits(6_000), Interrupt::Cancel);
    assert_eq!(answer, Ok(DONE));
    assert_eq!(world.server.pushes(), 1);
    // Git runs a program of its own to connect, which has to be gone as well.
    assert!(!running().contains(&world.server.origin));

    // Nothing can have been sent before git read the branch.
    world.server.on_request(|_| Act::Hang);
    world.write("README.md", "more\n");
    let next = PushBundle {
        expected: Expected::At(push.commit),
        ..world.push(&world.commit("another change"))
    };
    let answer = world.run(&next, limits(500), Interrupt::Cancel);
    assert_eq!(answer, Ok(WriteAnswer::NotDone(Failure::Deadline)));
    assert_eq!(world.server.pushes(), 1);
}

#[test]
fn a_bundle_with_two_branches_or_another_one_is_refused_with_what_it_holds() {
    let world = World::new();
    let push = world.topic();
    let held = |name: &str, commit: &str| BundleRef {
        name: format!("refs/heads/{name}"),
        commit: commit.into(),
    };
    for (branches, refs) in [
        (
            &["topic", "main"][..],
            vec![held("main", &world.base), held("topic", &push.commit)],
        ),
        (&["main"], vec![held("main", &world.base)]),
    ] {
        world.bundle(branches);
        let PushRefusal::OtherContents { refs: mut found } = world.refusal(&push) else {
            panic!("another refusal");
        };
        found.sort_by(|a, b| a.name.cmp(&b.name));
        assert_eq!(found, refs);
    }
    let claim = PushBundle {
        commit: world.base.clone(),
        ..world.push(&push.commit)
    };
    assert!(matches!(
        world.refusal(&claim),
        PushRefusal::OtherContents { .. }
    ));
    assert!(world.server.seen().is_empty());
}

#[test]
fn a_second_branch_with_an_endless_name_is_not_overlooked() {
    let world = World::new();
    let push = world.topic();
    let bundle = std::fs::read(&push.bundle).unwrap();
    // The refs are lines, and an empty line ends them.
    let end = bundle.windows(2).position(|end| end == b"\n\n").unwrap() + 1;
    let second = format!(
        "{} refs/heads/{}\n",
        push.commit,
        "x/".repeat(600_000) + "x"
    );
    let hostile = [&bundle[..end], second.as_bytes(), &bundle[end..]].concat();
    std::fs::write(&push.bundle, hostile).unwrap();
    let PushRefusal::BundleUnreadable { reason } = world.refusal(&push) else {
        panic!("another refusal");
    };
    assert!(reason.contains("refs"), "{reason}");
    assert!(world.server.seen().is_empty());
}

#[test]
fn a_bundle_that_lacks_history_is_refused_with_the_missing_commits() {
    let world = World::new();
    let push = world.topic();
    world.bundle(&["topic", "^main"]);
    assert_eq!(
        world.refusal(&push),
        PushRefusal::MissingCommits {
            commits: vec![world.base.clone()]
        }
    );

    // From a shallow clone, whose bundles don't say what they lack.
    let origin = format!("file://{}", world.work().display());
    let shallow = world.directory.path().join("shallow");
    git(
        &world.work(),
        &[
            "clone",
            "--quiet",
            "--depth=1",
            "--branch=topic",
            &origin,
            shallow.to_str().unwrap(),
        ],
    );
    git(
        &shallow,
        &["bundle", "create", "--quiet", &push.bundle, "topic"],
    );
    assert_eq!(
        world.refusal(&push),
        PushRefusal::MissingCommits {
            commits: Vec::new()
        }
    );
    assert!(world.server.seen().is_empty());
}

#[test]
fn a_corrupt_bundle_is_refused() {
    let world = World::new();
    let push = world.topic();
    let whole = std::fs::read(&push.bundle).unwrap();
    let mut flipped = whole.clone();
    let middle = whole.len() - 40;
    flipped[middle] ^= 0xff;
    for contents in [&whole[..whole.len() - 30], &flipped, b"not a bundle", b""] {
        std::fs::write(&push.bundle, contents).unwrap();
        assert!(matches!(
            world.refusal(&push),
            PushRefusal::BundleUnreadable { .. }
        ));
    }
    std::fs::remove_file(&push.bundle).unwrap();
    let PushRefusal::BundleUnreadable { reason } = world.refusal(&push) else {
        panic!("another refusal");
    };
    assert!(reason.contains("No such file"), "{reason}");
    assert!(world.server.seen().is_empty());
}

#[test]
fn a_bundle_over_the_size_limit_is_refused() {
    let world = World::new();
    let push = world.topic();
    let size = std::fs::metadata(&push.bundle).unwrap().len();
    let run = |max_bundle_bytes| {
        let limits = Limits {
            max_bundle_bytes,
            ..World::limits()
        };
        world.run(&push, limits, Interrupt::Cancel)
    };
    let refused = PushRefusal::BundleTooLarge {
        max_bytes: size - 1,
    };
    assert_eq!(
        run(size - 1),
        Ok(WriteAnswer::NotDone(Failure::Operation(refused)))
    );
    assert!(world.server.seen().is_empty());
    assert_eq!(run(size), Ok(DONE));
}

#[test]
fn a_branch_that_does_not_build_on_its_base_is_refused() {
    let world = World::new();
    let push = world.topic();
    world.switch("other", &world.base);
    let elsewhere = world.commit("diverged");
    world.serve("topic", &elsewhere);
    let update = PushBundle {
        expected: Expected::At(elsewhere.clone()),
        ..push.clone()
    };
    assert_eq!(world.refusal(&update), PushRefusal::NotFastForward);
    let fresh = PushBundle {
        expected: Expected::Absent {
            starts_from: Some(elsewhere),
        },
        ..push.clone()
    };
    assert_eq!(world.refusal(&fresh), PushRefusal::NotFromStart);
    // The bundle holds this one, but not below the branch.
    world.write("README.md", "more\n");
    let later = world.commit("later");
    world.switch("topic", &push.commit);
    git(&world.work(), &["merge", "--quiet", "-s", "ours", &later]);
    let backwards = PushBundle {
        commit: world.base.clone(),
        expected: Expected::At(push.commit.clone()),
        ..push
    };
    git(
        &world.work(),
        &["checkout", "--quiet", "-B", "topic", &world.base],
    );
    world.bundle(&["topic"]);
    assert_eq!(world.refusal(&backwards), PushRefusal::NotFastForward);
    assert!(world.server.seen().is_empty());
}

#[test]
fn the_servers_refusal_is_told_with_its_words() {
    let refused = |script: &str| {
        let world = World::new();
        let push = world.topic();
        let hook = world.repository().join("hooks/pre-receive");
        ganzir_exec_file::write_executable(&hook, script.as_bytes(), 0o700).unwrap();
        let refusal = world.refusal(&push);
        assert_eq!(world.served("topic"), None);
        assert_eq!(world.server.pushes(), 1);
        refusal
    };
    assert_eq!(
        refused("#!/bin/sh\necho 'No pushes on Fridays.' >&2\nexit 1\n"),
        PushRefusal::Rejected {
            reason: "No pushes on Fridays.; pre-receive hook declined".into()
        }
    );
    let rule = refused(
        "#!/bin/sh\necho 'error: GH013: Repository rule violations found for refs/heads/topic.' >&2\nexit 1\n",
    );
    assert!(matches!(rule, PushRefusal::RuleViolation { reason } if reason.contains("GH013")));
    let secret = refused(
        "#!/bin/sh\ncat >&2 <<'END'\n\
         error: GH013: Repository rule violations found for refs/heads/topic.\n\n\
         - GITHUB PUSH PROTECTION\n\
         \x20 ——————————————————————————\n\
         \x20   Push cannot contain secrets\n\n\
         \x20   —— GitHub Personal Access Token ——————————————————————\n\
         \x20    locations:\n\
         \x20      - commit: 8728dbe67\n\
         \x20        path: README.md:4\n\
         END\nexit 1\n",
    );
    let PushRefusal::SecretsFound { secrets } = secret else {
        panic!("{secret:?}");
    };
    assert_eq!(secrets[0].kind, "GitHub Personal Access Token");
    assert_eq!(secrets[0].locations[0].commit, "8728dbe67");
    assert_eq!(secrets[0].locations[0].path, "README.md:4");
}

#[test]
fn a_server_that_does_not_let_the_login_in_is_told_apart() {
    let world = World::new();
    let push = world.topic();
    for (status, failure) in [
        (403, Failure::AccessDenied),
        (404, Failure::NotFound),
        (429, Failure::RateLimited { retry_at: None }),
        (500, Failure::Unavailable),
    ] {
        world.server.on_request(move |_| Act::Status(status, None));
        assert_eq!(world.answer(&push), WriteAnswer::NotDone(failure));
    }
    assert_eq!(world.tokens.stub.rejections(), 0);

    // The server refuses the token itself, so the source has to forget it.
    let mut world = World::new();
    let push = world.topic();
    world.tokens = Arc::new(Tokens::new("ghs_another"));
    let denied = WriteAnswer::NotDone(Failure::AccessDenied);
    assert_eq!(world.answer(&push), denied);
    assert_eq!(world.tokens.stub.rejections(), 1);
    assert_eq!(world.server.pushes(), 0);

    world.tokens = Arc::new(Tokens {
        stub: ganzir_github_app::StubTokens::new(TOKEN).not_installed(push.repo.clone()),
        ..Tokens::new(TOKEN)
    });
    let before = world.server.seen().len();
    assert_eq!(world.answer(&push), denied);
    assert_eq!(world.server.seen().len(), before);
}

#[test]
fn a_git_that_is_missing_or_too_old_is_named() {
    let mut world = World::new();
    let push = world.topic();
    world.git = Git::at("/nonexistent/git");
    assert_eq!(world.refusal(&push), PushRefusal::GitMissing);

    let old = world.directory.path().join("old-git");
    let script = b"#!/bin/sh\ncase \"$*\" in\n*' version') echo git version 2.33.8;;\n\
        *) exec git \"$@\";;\nesac\n";
    ganzir_exec_file::write_executable(&old, script, 0o700).unwrap();
    world.git = Git::at(old);
    assert_eq!(
        world.refusal(&push),
        PushRefusal::GitTooOld {
            found: "git version 2.33.8".into(),
            needed: GitVersion {
                major: 2,
                minor: 34
            }
        }
    );
    assert!(world.server.seen().is_empty());
}

#[test]
fn a_push_is_stopped_before_git_starts_and_finishes_after_that() {
    for interrupt in [Interrupt::Cancel, Interrupt::Stop] {
        let mut world = World::new();
        let push = world.topic();
        // While the token is fetched, git hasn't started.
        world.tokens = Arc::new(Tokens {
            blocks: Some(Arc::clone(&world.trigger)),
            ..Tokens::new(TOKEN)
        });
        let answer = world.run(&push, World::limits(), interrupt);
        assert_eq!(answer, Err(Canceled::Stopped));
        assert!(world.server.seen().is_empty());

        // As the server receives the push, git has started, so it is left to finish.
        world.tokens = Arc::new(Tokens::new(TOKEN));
        let trigger = Arc::clone(&world.trigger);
        world.server.on_request(move |seen| {
            if seen.is_push() {
                trigger.notify_one();
                std::thread::sleep(std::time::Duration::from_millis(200));
            }
            Act::Serve
        });
        assert_eq!(world.run(&push, World::limits(), interrupt), Ok(DONE));
        assert_eq!(world.served("topic"), Some(push.commit));
    }
}

#[test]
fn a_token_source_that_panics_is_a_failure_and_nothing_is_sent() {
    struct Panics;
    impl ganzir_github_push_tokio::TokenSource for Panics {
        fn token<'a>(
            &'a self,
            _: &'a ganzir_github::Repository,
            _: ganzir_github::Permissions,
        ) -> ganzir_github_app::TokenFuture<'a> {
            Box::pin(async { panic!("the source's own trouble") })
        }
        fn rejected(
            &self,
            _: &ganzir_github::Repository,
            _: ganzir_github::Permissions,
            _: &Arc<ganzir_github_push_tokio::InstallationToken>,
        ) {
        }
    }
    let world = World::new();
    let push = world.topic();
    let answer = world.run_with(Arc::new(Panics), &push, World::limits(), Interrupt::Cancel);
    assert!(matches!(
        answer,
        Ok(WriteAnswer::NotDone(Failure::Operation(
            PushRefusal::LocalFailure { .. }
        )))
    ));
    assert!(world.server.seen().is_empty());
}
