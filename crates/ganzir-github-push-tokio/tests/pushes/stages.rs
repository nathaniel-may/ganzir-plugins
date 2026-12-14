//! Observes each stage of a push through the Tokio adapter's Outcomes.

use std::sync::Arc;

use ganzir::Canceled;
use ganzir_github::{Failure, WriteAnswer};
use ganzir_github_push::{End, Event, Fault, Found, GitPush, Located, NoLogin, Pushed, Unpacked};
use ganzir_github_push_tokio::Git;

use crate::{
    server::Act,
    world::{Interrupt, TOKEN, Tokens, World, git},
};

fn wrap_git(world: &mut World, subcommand: &str, action: &str) {
    let script = format!(
        r#"#!/bin/sh
set -eu
case " $* " in
    *" {subcommand} "*) {action};;
esac
exec git "$@"
"#
    );
    let path = world.directory.path().join("test-git");
    ganzir_exec_file::write_executable(&path, script.as_bytes(), 0o700).unwrap();
    world.git = Git::at(path).with_temp_dir(world.directory.path().join("temporary"));
}

fn events(world: &World) -> Vec<Event> {
    let outcomes = world.progress.borrow();
    let id = outcomes.first().expect("an adapter Outcome").id;
    assert!(outcomes.iter().all(|outcome| outcome.id == id));
    outcomes
        .iter()
        .map(|outcome| outcome.event.clone())
        .collect()
}

#[test]
fn a_push_uses_the_staged_bundle_after_the_original_is_replaced() {
    let mut world = World::new();
    let push = world.topic();

    world.switch("topic", &world.base);
    world.write("README.md", "replacement\n");
    let replacement = world.commit("replacement");
    assert_ne!(replacement, push.commit);
    let path = world.directory.path().join("replacement.bundle");
    git(
        &world.work(),
        &["bundle", "create", path.to_str().unwrap(), "topic"],
    );

    // Git initializes the temporary repository after the copy and before listing any refs.
    wrap_git(
        &mut world,
        "init --quiet --bare --template=",
        r#"mv "${0%/*}/replacement.bundle" "${0%/*}/1.bundle""#,
    );
    assert_eq!(world.answer(&push), WriteAnswer::Done(()));
    assert_eq!(world.served("topic"), Some(push.commit));
    assert_eq!(
        git(&world.work(), &["bundle", "list-heads", &push.bundle]),
        format!("{replacement} refs/heads/topic")
    );
    assert!(!path.exists());
}

#[test]
fn a_landed_push_reports_each_stage_once_in_order() {
    for lost in [false, true] {
        let world = World::new();
        let push = world.topic();
        if lost {
            world.server.on_push(Act::DropAfter);
        }
        assert_eq!(world.answer(&push), WriteAnswer::Done(()));
        assert_landed(&world, &push.commit, lost);
    }
}

fn assert_landed(world: &World, commit: &str, located: bool) {
    assert_eq!(world.served("topic").as_deref(), Some(commit));
    assert_eq!(world.server.pushes(), 1);
    let reported = events(world);
    if located {
        assert!(
            matches!(
                reported.as_slice(),
                [Event::Opened(Ok(_)), Event::Unpacked(Ok(Unpacked::Whole { .. })),
                 Event::Pushed(Pushed::Ran(GitPush { end: End::Failed, .. })),
                 Event::Located(Located::Found(Found::At(found)))] if found == commit
            ),
            "{reported:?}"
        );
    } else {
        assert!(
            matches!(
                reported.as_slice(),
                [
                    Event::Opened(Ok(_)),
                    Event::Unpacked(Ok(Unpacked::Whole { .. })),
                    Event::Pushed(Pushed::Ran(GitPush {
                        end: End::Succeeded,
                        ..
                    }))
                ]
            ),
            "{reported:?}"
        );
    }
}

#[test]
fn a_refusal_at_each_stage_reports_the_completed_prefix_once() {
    let world = World::new();
    let push = world.topic();
    std::fs::remove_file(&push.bundle).unwrap();
    assert!(matches!(world.answer(&push), WriteAnswer::NotDone(_)));
    let reported = events(&world);
    assert!(
        matches!(
            reported.as_slice(),
            [Event::Opened(Err(Fault::Unreadable { .. }))]
        ),
        "{reported:?}"
    );
    assert_eq!(world.server.pushes(), 0);

    let mut world = World::new();
    let push = world.topic();
    wrap_git(&mut world, "fetch --quiet", "exit 1");
    assert!(matches!(world.answer(&push), WriteAnswer::NotDone(_)));
    let reported = events(&world);
    assert!(
        matches!(
            reported.as_slice(),
            [
                Event::Opened(Ok(_)),
                Event::Unpacked(Ok(Unpacked::NotFetched { .. }))
            ]
        ),
        "{reported:?}"
    );
    assert_eq!(world.server.pushes(), 0);

    let mut world = World::new();
    let push = world.topic();
    world.tokens = Arc::new(Tokens {
        stub: ganzir_github_app::StubTokens::new(TOKEN).not_installed(push.repo.clone()),
        ..Tokens::new(TOKEN)
    });
    assert_eq!(
        world.answer(&push),
        WriteAnswer::NotDone(Failure::AccessDenied)
    );
    let reported = events(&world);
    assert!(
        matches!(
            reported.as_slice(),
            [
                Event::Opened(Ok(_)),
                Event::Unpacked(Ok(Unpacked::Whole { .. })),
                Event::Pushed(Pushed::NoLogin(NoLogin::Refused))
            ]
        ),
        "{reported:?}"
    );
    assert_eq!(world.server.pushes(), 0);

    let mut world = World::new();
    let push = world.topic();
    world.server.on_push(Act::DropAfter);
    wrap_git(&mut world, "ls-remote --refs", "exit 1");
    let mut limits = World::limits();
    limits.reads_after_ms = vec![0];
    assert_eq!(
        world.run(&push, limits, Interrupt::Cancel),
        Ok(WriteAnswer::Unknown)
    );
    let reported = events(&world);
    assert!(
        matches!(
            reported.as_slice(),
            [
                Event::Opened(Ok(_)),
                Event::Unpacked(Ok(Unpacked::Whole { .. })),
                Event::Pushed(Pushed::Ran(GitPush {
                    end: End::Failed,
                    ..
                })),
                Event::Located(Located::Failed)
            ]
        ),
        "{reported:?}"
    );
    assert_eq!(world.server.pushes(), 1);
}

fn pause_git(world: &mut World, subcommand: &str, wait_for_shutdown: bool) {
    let action = if wait_for_shutdown {
        r#": > "${0%/*}/git-entered"; until [ -f "${0%/*}/git-release" ]; do sleep 0.01; done"#
    } else {
        r#": > "${0%/*}/git-entered"; exec sleep 60"#
    };
    wrap_git(world, subcommand, action);
    world.git_entered = Some(world.directory.path().join("git-entered"));
    if wait_for_shutdown {
        world.release_git = Some(world.directory.path().join("git-release"));
    }
}

#[test]
fn shutdown_stops_each_stoppable_stage_once() {
    let mut world = World::new();
    let push = world.topic();
    pause_git(&mut world, "version", false);
    assert_eq!(
        world.run(&push, World::limits(), Interrupt::Stop),
        Err(Canceled::Stopped)
    );
    assert_eq!(events(&world), [Event::Stopped]);
    assert_eq!(world.server.pushes(), 0);

    let mut world = World::new();
    let push = world.topic();
    pause_git(&mut world, "fetch --quiet", false);
    assert_eq!(
        world.run(&push, World::limits(), Interrupt::Stop),
        Err(Canceled::Stopped)
    );
    let reported = events(&world);
    assert!(
        matches!(reported.as_slice(), [Event::Opened(Ok(_)), Event::Stopped]),
        "{reported:?}"
    );
    assert_eq!(world.server.pushes(), 0);

    let mut world = World::new();
    let push = world.topic();
    world.tokens = Arc::new(Tokens {
        blocks: Some(Arc::clone(&world.trigger)),
        ..Tokens::new(TOKEN)
    });
    assert_eq!(
        world.run(&push, World::limits(), Interrupt::Stop),
        Err(Canceled::Stopped)
    );
    let reported = events(&world);
    assert!(
        matches!(
            reported.as_slice(),
            [
                Event::Opened(Ok(_)),
                Event::Unpacked(Ok(Unpacked::Whole { .. })),
                Event::Stopped
            ]
        ),
        "{reported:?}"
    );
    assert_eq!(world.server.pushes(), 0);
}

#[test]
fn shutdown_allows_a_committed_push_and_its_branch_read_to_report_once() {
    for locating in [false, true] {
        let mut world = World::new();
        let push = world.topic();
        if locating {
            world.server.on_push(Act::DropAfter);
            pause_git(&mut world, "ls-remote --refs", true);
        } else {
            pause_git(&mut world, "push --porcelain", true);
        }
        assert_eq!(
            world.run(&push, World::limits(), Interrupt::Stop),
            Ok(WriteAnswer::Done(()))
        );
        assert!(world.git_entered.as_ref().unwrap().exists());
        assert_landed(&world, &push.commit, locating);
    }
}
