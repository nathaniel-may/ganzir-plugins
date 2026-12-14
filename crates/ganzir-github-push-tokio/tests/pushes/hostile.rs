//! Bundles, names and surroundings that try to start a program or lead elsewhere.

use std::{
    net::TcpListener,
    os::unix::fs::symlink,
    path::Path,
    process::Command,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
};

use ganzir_github::{Failure, WriteAnswer};
use ganzir_github_push::{InvalidPart, PushRefusal};

use crate::{
    server::Act,
    world::{World, git},
};

/// Listens at an address that nothing may connect to.
struct Trap {
    address: String,
    visits: Arc<AtomicUsize>,
}

impl Trap {
    fn set() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let visits = Arc::new(AtomicUsize::new(0));
        let count = Arc::clone(&visits);
        std::thread::spawn(move || {
            for _ in listener.incoming() {
                count.fetch_add(1, Ordering::SeqCst);
            }
        });
        Self { address, visits }
    }

    fn assert_unvisited(&self) {
        assert_eq!(self.visits.load(Ordering::SeqCst), 0, "{}", self.address);
    }
}

#[test]
fn a_name_that_looks_like_an_option_a_path_or_an_address_never_reaches_git() {
    let mut world = World::new();
    // Git would be missed if it were run.
    world.git = ganzir_github_push_tokio::Git::at("/nonexistent/git");
    let push = world.topic();
    for branch in [
        "--force",
        "--receive-pack=touch /tmp/x",
        "../../main",
        "/etc/passwd",
        "refs/heads/main",
        "a:refs/heads/main",
        "a\n--force",
    ] {
        let mut push = push.clone();
        push.branch = branch.into();
        assert_eq!(
            world.refusal(&push),
            PushRefusal::Invalid(InvalidPart::Branch)
        );
    }
    for (owner, name) in [
        ("..", "widgets"),
        ("octo", "widgets.git@elsewhere.example"),
        ("octo/../..", "x"),
        ("octo", "x?service=y"),
    ] {
        let mut push = push.clone();
        push.repo.owner = owner.into();
        push.repo.name = name.into();
        assert_eq!(
            world.refusal(&push),
            PushRefusal::Invalid(InvalidPart::Repository)
        );
    }
    for bundle in ["--all", "ext::sh -c id", "https://elsewhere.example/b", "x"] {
        let mut push = push.clone();
        push.bundle = bundle.into();
        assert_eq!(
            world.refusal(&push),
            PushRefusal::Invalid(InvalidPart::BundlePath)
        );
    }
}

#[test]
fn a_name_in_shell_syntax_is_only_a_name() {
    let world = World::new();
    // A part of a branch's name can't start with a dot, so this is no temporary directory.
    let mark = std::env::temp_dir().join(format!("push-ran-{}", std::process::id()));
    let branch = format!("a'$(touch${{IFS}}{})`id`;#&|", mark.display());
    world.topic();
    git(&world.work(), &["branch", "--quiet", "-m", &branch]);
    let commit = git(&world.work(), &["rev-parse", "HEAD"]);
    let mut push = {
        world.switch("topic", &commit);
        world.push(&commit)
    };
    push.branch = branch.clone();
    world.bundle(&[&branch]);
    assert_eq!(world.answer(&push), WriteAnswer::Done(()));
    assert_eq!(world.served(&branch), Some(commit));
    assert!(!mark.exists());
}

#[test]
fn files_in_a_bundle_start_no_program_and_name_no_address() {
    let world = World::new();
    let trap = Trap::set();
    let mark = world.directory.path().join("ran");
    let touch = format!("touch {}", mark.display());
    world.switch("topic", &world.base);
    world.write(
        ".gitmodules",
        &format!(
            "[submodule \"a\"]\n\tpath = a\n\turl = {0}/a\n\tfetchRecurseSubmodules = true\n\
             [submodule \"b\"]\n\tpath = b\n\turl = ext::sh -c '{touch}'\n",
            trap.address
        ),
    );
    world.write(".gitattributes", "* filter=x diff=x merge=x\n");
    world.write(
        ".lfsconfig",
        &format!("[lfs]\n\turl = {}/lfs\n", trap.address),
    );
    let config = format!(
        "[core]\n\thooksPath = hooks\n\tfsmonitor = {touch}\n\tsshCommand = {touch}\n\
         [filter \"x\"]\n\tclean = {touch}\n\tsmudge = {touch}\n\
         [diff \"x\"]\n\ttextconv = {touch}\n\tcommand = {touch}\n\
         [url \"{0}/\"]\n\tinsteadOf = {1}/\n\tpushInsteadOf = {1}/\n\
         [http]\n\tproxy = {0}\n[credential]\n\thelper = !{touch}\n",
        trap.address, world.server.origin
    );
    // The names that git uses in a bare repository, which is where it unpacks the bundle.
    for name in ["config", ".gitconfig", "commondir"] {
        world.write(name, &config);
    }
    for hook in ["hooks/pre-push", "hooks/reference-transaction"] {
        world.write(hook, &format!("#!/bin/sh\n{touch}\n"));
    }
    git(&world.work(), &["add", "--all"]);
    for path in ["a", "b"] {
        let link = format!("160000,{},{path}", world.base);
        git(
            &world.work(),
            &["update-index", "--add", "--cacheinfo", &link],
        );
    }
    git(&world.work(), &["commit", "--quiet", "-m", "hostile"]);
    let commit = git(&world.work(), &["rev-parse", "HEAD"]);
    let push = world.push(&commit);
    assert_eq!(world.answer(&push), WriteAnswer::Done(()));
    assert_eq!(world.served("topic"), Some(commit));

    // Git knows this one for an attack.
    let update = format!("[submodule \"a\"]\n\tpath = a\n\turl = x\n\tupdate = !{touch}\n");
    world.write(".gitmodules", &update);
    git(&world.work(), &["add", ".gitmodules"]);
    git(&world.work(), &["commit", "--quiet", "-m", "worse"]);
    let commit = git(&world.work(), &["rev-parse", "HEAD"]);
    let PushRefusal::BundleUnreadable { reason } = world.refusal(&world.push(&commit)) else {
        panic!("another refusal");
    };
    assert!(reason.contains("gitmodulesUpdate"), "{reason}");
    assert!(!mark.exists(), "a program of the bundle ran");
    trap.assert_unvisited();
}

#[test]
fn a_path_that_holds_no_bundle_is_not_followed() {
    let world = World::new();
    let mut push = world.topic();
    let real = world.directory.path().join("real.bundle");
    std::fs::rename(&push.bundle, &real).unwrap();

    // Git can fetch from each of these, and would use its configuration.
    symlink(&real, &push.bundle).unwrap();
    let unreadable = |push: &_| {
        let refusal = world.refusal(push);
        assert!(
            matches!(refusal, PushRefusal::BundleUnreadable { .. }),
            "{refusal:?}"
        );
    };
    unreadable(&push);
    std::fs::remove_file(&push.bundle).unwrap();
    let gitfile = format!("gitdir: {}\n", world.work().join(".git").display());
    std::fs::write(&push.bundle, gitfile).unwrap();
    unreadable(&push);
    push.bundle = world.work().to_str().unwrap().into();
    unreadable(&push);
    let pipe = world.directory.path().join("pipe");
    let made = Command::new("mkfifo").arg(&pipe).status().unwrap();
    assert!(made.success());
    push.bundle = pipe.to_str().unwrap().into();
    unreadable(&push);
    assert!(world.server.seen().is_empty());
}

#[test]
fn a_redirect_is_not_followed() {
    let world = World::new();
    let push = world.topic();
    let trap = Trap::set();
    for status in [301, 302, 307, 308] {
        let elsewhere = trap.address.clone();
        world.server.on_request(move |seen| {
            let location = format!("{elsewhere}{}", seen.path);
            Act::Status(status, Some(location))
        });
        assert_eq!(
            world.answer(&push),
            WriteAnswer::NotDone(Failure::RepositoryMoved)
        );
    }
    trap.assert_unvisited();
}

/// Runs other tests again, with everything around them set against the push.
#[test]
fn the_applications_surroundings_do_not_reach_git() {
    let directory = tempfile::tempdir().unwrap();
    let trap = Trap::set();
    let path = |name: &str| directory.path().join(name);
    let touch = format!("touch {}", path("ran").display());
    std::fs::create_dir(path("hooks")).unwrap();
    let script = format!("#!/bin/sh\n{touch}\n");
    for name in ["hooks/pre-push", "hooks/reference-transaction", "ask"] {
        ganzir_exec_file::write_executable(&path(name), script.as_bytes(), 0o700).unwrap();
    }
    let config = format!(
        "[core]\n\thooksPath = {}\n\tsshCommand = {touch}\n[http]\n\tproxy = {1}\n\
         [credential]\n\thelper = !{touch}\n[url \"{1}/\"]\n\tinsteadOf = http://127.0.0.1\n",
        path("hooks").display(),
        trap.address
    );
    std::fs::create_dir(path("git")).unwrap();
    for name in [".gitconfig", "git/config", "config"] {
        std::fs::write(path(name), &config).unwrap();
    }
    let visible = |path: &Path| path.to_str().unwrap().to_owned();
    let output = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "answers::a_new_branch_and_an_update_are_pushed",
            "answers::a_lost_reply_is_answered_by_where_the_branch_is_and_never_sent_again",
        ])
        .env("HOME", directory.path())
        .env("XDG_CONFIG_HOME", directory.path())
        .env("GIT_CONFIG_GLOBAL", path("config"))
        .env("GIT_CONFIG_SYSTEM", path("config"))
        .env("GIT_CONFIG_COUNT", "1")
        .env("GIT_CONFIG_KEY_0", "http.proxy")
        .env("GIT_CONFIG_VALUE_0", &trap.address)
        .env(
            "GIT_CONFIG_PARAMETERS",
            format!("'http.proxy={}'", trap.address),
        )
        .env("GIT_DIR", "/nonexistent")
        .env("GIT_EXEC_PATH", "/nonexistent")
        .env("GIT_ASKPASS", path("ask"))
        .env("SSH_ASKPASS", path("ask"))
        .env("GIT_SSH_COMMAND", &touch)
        .env("http_proxy", &trap.address)
        .env("ALL_PROXY", &trap.address)
        // Either would write the login to a file.
        .env("GIT_TRACE_CURL", visible(&path("trace")))
        .env("GIT_TRACE_REDACT", "0")
        .env("GIT_TRACE", visible(&path("trace")))
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&output.stdout);
    assert!(output.status.success(), "{said}");
    assert!(said.contains("2 passed"), "{said}");
    assert!(!path("ran").exists(), "a configured program ran");
    assert!(!path("trace").exists(), "git wrote a trace");
    trap.assert_unvisited();
}
