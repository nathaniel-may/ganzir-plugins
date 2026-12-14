//! Workflow files in a push that may not change them.

use ganzir_github::{WorkflowChanges, WriteAnswer};
use ganzir_github_push::{Expected, PushBundle, PushRefusal, WorkflowChange, WorkflowFile};

use crate::world::{World, git, isolated};

/// How a push changes workflow files, and the files that a refusal names.
type Change = (
    &'static str,
    fn(&World),
    &'static [(&'static str, WorkflowChange)],
);

const CI: &str = ".github/workflows/ci.yml";
const NEW: &str = ".github/workflows/new.yml";

const CHANGES: [Change; 10] = [
    (
        "adds one",
        |world| {
            world.write(NEW, "on: push\n");
            world.commit("add");
        },
        &[(NEW, WorkflowChange::Added)],
    ),
    (
        "adds one in a folder",
        |world| {
            world.write(".github/workflows/a/b.yml", "on: push\n");
            world.commit("add");
        },
        &[(".github/workflows/a/b.yml", WorkflowChange::Added)],
    ),
    (
        "changes one",
        |world| {
            world.write(CI, "on: [push, pull_request_target]\n");
            world.commit("change");
        },
        &[(CI, WorkflowChange::Changed)],
    ),
    (
        "removes one",
        |world| {
            git(&world.work(), &["rm", "--quiet", CI]);
            world.commit("remove");
        },
        &[(CI, WorkflowChange::Removed)],
    ),
    (
        "renames one in",
        |world| {
            git(&world.work(), &["mv", "README.md", NEW]);
            world.commit("rename");
        },
        &[(NEW, WorkflowChange::Added)],
    ),
    (
        "renames one out",
        |world| {
            git(&world.work(), &["mv", CI, "ci.yml"]);
            world.commit("rename");
        },
        &[(CI, WorkflowChange::Removed)],
    ),
    (
        "adds one and takes it back",
        |world| {
            world.write(NEW, "on: push\n");
            world.commit("add");
            git(&world.work(), &["rm", "--quiet", NEW]);
            world.commit("take back");
        },
        &[(NEW, WorkflowChange::Added)],
    ),
    (
        "adds one in a merge",
        |world| {
            world.switch("side", &world.base);
            world.commit("side");
            world.switch("topic", "topic");
            git(
                &world.work(),
                &["merge", "--quiet", "--no-ff", "--no-commit", "side"],
            );
            world.write(NEW, "on: push\n");
            world.commit("merge");
        },
        &[(NEW, WorkflowChange::Added)],
    ),
    (
        "adds one beside the branch and merges without it",
        |world| {
            world.switch("side", &format!("{}^", world.base));
            world.write(NEW, "on: push\n");
            world.commit("add");
            world.switch("topic", "topic");
            git(&world.work(), &["merge", "--quiet", "-s", "ours", "side"]);
        },
        &[(NEW, WorkflowChange::Added)],
    ),
    (
        "brings an old one back in a merge and drops it in another",
        |world| {
            // Each merge has the files of one of its parents.
            let old = format!("{}^", world.base);
            for (tree, parent) in [(&old, &old), (&world.base, &world.base)] {
                let tree = format!("{tree}^{{tree}}");
                let merge = ["commit-tree", &tree, "-p", "topic", "-p", parent, "-m", "x"];
                let merge = git(&world.work(), &merge);
                world.switch("topic", &merge);
            }
        },
        &[(CI, WorkflowChange::Changed)],
    ),
];

/// Commits a change on `topic` and returns the push as a new branch and as an update.
fn pushes(world: &World, change: fn(&World)) -> [(Option<String>, PushBundle); 2] {
    world.switch("topic", &world.base);
    world.write("src/lib.rs", "// new\n");
    world.commit("code");
    change(world);
    let commit = git(&world.work(), &["rev-parse", "topic"]);
    let fresh = world.push(&commit);
    let update = PushBundle {
        expected: Expected::At(world.base.clone()),
        ..fresh.clone()
    };
    [(None, fresh), (Some(world.base.clone()), update)]
}

/// Puts `topic` on the server where the push expects it.
fn place(world: &World, at: Option<&str>) {
    match at {
        Some(commit) => world.serve("topic", commit),
        None => {
            git(
                &world.repository(),
                &["update-ref", "-d", "refs/heads/topic"],
            );
        }
    }
}

#[test]
fn a_push_that_changes_workflow_files_is_refused_with_the_files() {
    for (how, change, files) in CHANGES {
        let world = World::new();
        let files: Vec<_> = files
            .iter()
            .map(|(path, change)| WorkflowFile {
                path: (*path).into(),
                change: *change,
            })
            .collect();
        for (at, push) in pushes(&world, change) {
            place(&world, at.as_deref());
            let refusal = world.refusal(&push);
            let files = files.clone();
            assert_eq!(refusal, PushRefusal::ChangesWorkflows { files }, "{how}");
        }
        assert!(world.server.seen().is_empty(), "{how}");
    }
}

#[test]
fn a_list_of_files_that_is_cut_still_refuses_and_names_no_wrong_file() {
    let world = World::new();
    world.switch("topic", &world.base);
    let blob = git(&world.work(), &["rev-parse", "topic:README.md"]);
    // Two MiB of names. The first commit's alone are cut, and the second commit has more.
    let folder = ".github/workflows/".to_owned() + &"long-name/".repeat(20);
    let index: String = (0..10_000)
        .map(|file| format!("100644 {blob}\t{folder}{file}.yml\n"))
        .collect();
    let list = world.directory.path().join("index");
    std::fs::write(&list, index).unwrap();
    let added = isolated(&world.work())
        .args(["update-index", "--add", "--index-info"])
        .stdin(std::fs::File::open(&list).unwrap())
        .status()
        .unwrap();
    assert!(added.success());
    for message in ["many", "more"] {
        git(
            &world.work(),
            &[
                "-c",
                "user.name=T",
                "commit",
                "--quiet",
                "--allow-empty",
                "-m",
                message,
            ],
        );
    }
    let commit = git(&world.work(), &["rev-parse", "topic"]);
    let PushRefusal::ChangesWorkflows { files } = world.refusal(&world.push(&commit)) else {
        panic!("another refusal");
    };
    assert!(files.len() > 1_000);
    for file in files {
        let named = file.path.starts_with(".github/workflows/");
        assert!(named || file.path.is_empty(), "{:?}", file.path);
    }
}

/// Writes a tree from its raw entries, also one that git itself would never write.
fn raw_tree(world: &World, entries: &[(&str, &str, &str)]) -> String {
    let mut tree = Vec::new();
    for (mode, name, id) in entries {
        tree.extend(format!("{mode} {name}\0").as_bytes());
        tree.extend(
            (0..40)
                .step_by(2)
                .map(|at| u8::from_str_radix(&id[at..at + 2], 16).unwrap()),
        );
    }
    let file = world.directory.path().join("tree");
    std::fs::write(&file, tree).unwrap();
    let file = file.to_str().unwrap();
    git(
        &world.work(),
        &["hash-object", "-t", "tree", "--literally", "-w", file],
    )
}

#[test]
fn a_tree_that_hides_workflow_files_by_its_form_is_refused() {
    for (flaw, named) in [
        ("a second entry", "treeNotSorted"),
        ("a path for a name", "fullPathname"),
    ] {
        let world = World::new();
        let id = |of: &str| {
            git(
                &world.work(),
                &["rev-parse", &format!("{}:{of}", world.base)],
            )
        };
        let (github, readme) = (id(".github"), id("README.md"));
        world.write(CI, "on: [push, pull_request_target]\n");
        git(&world.work(), &["add", "--all"]);
        let hostile = git(&world.work(), &["write-tree", "--prefix=.github/"]);
        let file = git(&world.work(), &["rev-parse", &format!(":{CI}")]);
        let (mode, name, object) = match flaw {
            "a second entry" => ("40000", ".github", &hostile),
            _ => ("100644", CI, &file),
        };
        let tree = raw_tree(
            &world,
            &[
                ("40000", ".github", &github),
                ("100644", "README.md", &readme),
                (mode, name, object),
            ],
        );
        let commit = git(
            &world.work(),
            &["commit-tree", &tree, "-p", &world.base, "-m", "x"],
        );
        git(&world.work(), &["update-ref", "refs/heads/topic", &commit]);
        let fresh = world.push(&commit);
        let update = PushBundle {
            expected: Expected::At(world.base.clone()),
            ..fresh.clone()
        };
        for (at, push) in [(None, fresh), (Some(world.base.as_str()), update)] {
            place(&world, at);
            let PushRefusal::BundleUnreadable { reason } = world.refusal(&push) else {
                panic!("another refusal of {flaw}");
            };
            assert!(reason.contains(named), "{reason}");
        }
        assert!(world.server.seen().is_empty());
    }
}

#[test]
fn old_history_with_harmless_flaws_lands() {
    let world = World::new();
    let id = git(
        &world.work(),
        &["rev-parse", &format!("{}:.github", world.base)],
    );
    let tree = raw_tree(&world, &[("040000", ".github", &id)]);
    let commit = format!(
        "tree {tree}\nparent {}\nauthor A<a@example.org> 0123 +051800\n\
         committer <a@example.org> 123 +0000\n\nold\n",
        world.base
    );
    let file = world.directory.path().join("commit");
    std::fs::write(&file, commit).unwrap();
    let write = ["hash-object", "-t", "commit", "--literally", "-w"];
    let commit = git(
        &world.work(),
        &[&write[..], &[file.to_str().unwrap()]].concat(),
    );
    git(&world.work(), &["update-ref", "refs/heads/topic", &commit]);
    assert_eq!(world.answer(&world.push(&commit)), WriteAnswer::Done(()));
}

#[test]
fn a_push_that_may_change_workflow_files_lands_with_that_permission() {
    let (_, change, _) = CHANGES[0];
    let world = World::new();
    for (at, mut push) in pushes(&world, change) {
        place(&world, at.as_deref());
        push.workflow_changes = WorkflowChanges::Allow;
        assert_eq!(world.answer(&push), WriteAnswer::Done(()));
        let asked = world.tokens.asked.lock().unwrap().pop().unwrap();
        assert!(asked.to_string().contains("workflows: write"), "{asked}");
    }
}

#[test]
fn a_push_that_leaves_workflow_files_alone_lands_without_that_permission() {
    let world = World::new();
    let near = |world: &World| {
        world.write(".github/dependabot.yml", "version: 2\n");
        world.write("workflows/ci.yml", "not one\n");
        world.commit("near");
        // A side branch from before the base's change to a workflow file.
        world.switch("side", &format!("{}^", world.base));
        world.write("side.txt", "side\n");
        world.commit("side");
        world.switch("topic", "topic");
        git(&world.work(), &["merge", "--quiet", "--no-edit", "side"]);
    };
    for (at, push) in pushes(&world, near) {
        place(&world, at.as_deref());
        assert_eq!(world.answer(&push), WriteAnswer::Done(()));
        let asked = world.tokens.asked.lock().unwrap().pop().unwrap();
        assert!(!asked.to_string().contains("workflows"), "{asked}");
    }
}

#[test]
fn a_new_branch_with_nothing_to_compare_with_is_refused_unless_changes_are_allowed() {
    let world = World::new();
    let mut push = world.topic();
    push.expected = Expected::Absent { starts_from: None };
    assert_eq!(world.refusal(&push), PushRefusal::WorkflowChangesUnknown);
    assert!(world.server.seen().is_empty());
    push.workflow_changes = WorkflowChanges::Allow;
    assert_eq!(world.answer(&push), WriteAnswer::Done(()));
}
