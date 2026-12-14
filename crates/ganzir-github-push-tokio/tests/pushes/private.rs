//! Where the login goes, and where it never does.

use std::{
    io::Write,
    path::Path,
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
};

use base64::{Engine, engine::general_purpose::STANDARD};
use ganzir_github::{Failure, WriteAnswer};
use ganzir_github_push::PushRefusal;
use ganzir_github_push_tokio::Git;

use crate::{
    server::Act,
    world::{World, git, started_here},
};

#[derive(Clone, Default)]
struct Logs(Arc<Mutex<Vec<u8>>>);

impl Write for Logs {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl log::Log for Logs {
    fn enabled(&self, _: &log::Metadata<'_>) -> bool {
        true
    }

    fn log(&self, record: &log::Record<'_>) {
        let line = format!("log {} {}\n", record.target(), record.args());
        self.0.lock().unwrap().extend(line.as_bytes());
    }

    fn flush(&self) {}
}

/// Captures everything that this process logs, from all of its threads.
fn logs() -> &'static Logs {
    static LOGS: OnceLock<Logs> = OnceLock::new();
    LOGS.get_or_init(|| {
        let logs = Logs::default();
        let writer = logs.clone();
        let subscriber = tracing_subscriber::fmt()
            .with_max_level(tracing::Level::TRACE)
            .with_writer(move || writer.clone())
            .finish();
        tracing::subscriber::set_global_default(subscriber).unwrap();
        log::set_boxed_logger(Box::new(logs.clone())).unwrap();
        log::set_max_level(log::LevelFilter::Trace);
        logs
    })
}

/// Returns the contents of every file below a directory.
fn files(directory: &Path, contents: &mut Vec<u8>) {
    // Git may delete one meanwhile.
    for entry in std::fs::read_dir(directory).into_iter().flatten().flatten() {
        match entry.file_type() {
            Ok(kind) if kind.is_dir() => files(&entry.path(), contents),
            _ => contents.extend(std::fs::read(entry.path()).unwrap_or_default()),
        }
    }
}

#[test]
fn the_token_is_in_no_log_message_argument_or_file() {
    let token = "ghs_private9876543210zyxwvutsrqponmlkji";
    let basic = STANDARD.encode(format!("x-access-token:{token}"));
    let logs = logs();
    tracing::trace!("tracing is captured");
    log::trace!("log is captured");
    let world = World::with_token(token);
    let push = world.topic();
    // The server repeats the login in its refusal, which the plugin then reports.
    let hook = world.repository().join("hooks/pre-receive");
    let refusal = format!("#!/bin/sh\necho 'you are {token} or {basic}' >&2\nexit 1\n");
    ganzir_exec_file::write_executable(&hook, refusal.as_bytes(), 0o700).unwrap();

    // The server is asked while git runs, so it can look at git.
    let arguments = Arc::new(Mutex::new(String::new()));
    let written = Arc::new(Mutex::new(Vec::new()));
    let temporary = world.directory.path().join("temporary");
    let (listed, found) = (Arc::clone(&arguments), Arc::clone(&written));
    world.server.on_request(move |_| {
        listed.lock().unwrap().push_str(&started_here());
        files(&temporary, &mut found.lock().unwrap());
        Act::Serve
    });
    let WriteAnswer::NotDone(Failure::Operation(PushRefusal::Rejected { reason })) =
        world.answer(&push)
    else {
        panic!("another answer");
    };
    assert_eq!(
        reason,
        "you are <redacted> or <redacted>; pre-receive hook declined"
    );
    let arguments = arguments.lock().unwrap();
    let written = String::from_utf8_lossy(&written.lock().unwrap()).into_owned();
    let logged = String::from_utf8_lossy(&logs.0.lock().unwrap()).into_owned();
    let messages = world.messages.borrow();
    let url = format!("{}/octo/widgets.git", world.server.origin);
    assert!(
        arguments
            .lines()
            .any(|line| line.contains("push --porcelain") && line.contains(&url)),
        "the test saw no push to its own server"
    );
    for (what, text, sign) in [
        ("argument lists", arguments.as_str(), "push --porcelain"),
        ("files", &written, "#!/bin/sh"),
        ("logs from tracing", &logged, "tracing is captured"),
        ("logs from log", &logged, "log is captured"),
        ("Messages", &messages, "Pushed"),
    ] {
        assert!(text.contains(sign), "the test saw no {what}");
        for secret in [token, basic.as_str()] {
            assert!(!text.contains(secret), "the login is in the {what}");
        }
    }
    let seen = world.server.seen();
    assert!(
        seen.iter()
            .any(|seen| seen.authorization == Some(format!("Basic {basic}")))
    );
}

#[test]
fn the_token_is_in_nothing_reported_when_the_branchs_history_is_fetched() {
    let token = "ghs_history9876543210zyxwvutsrqponmlkji";
    let basic = STANDARD.encode(format!("x-access-token:{token}"));
    let logs = logs();
    tracing::trace!("tracing is captured for the history");
    let world = World::with_token(token);
    let push = world.topic();
    // Someone builds on the push after it landed and its reply was lost.
    world.switch("later", &push.commit);
    world.write("README.md", "built on it\n");
    let later = world.commit("built on it");
    let (work, repository) = (world.work(), world.repository());
    let refspec = format!("{later}:refs/heads/topic");
    let pushed = AtomicBool::new(false);
    let moved = AtomicBool::new(false);

    let arguments = Arc::new(Mutex::new(String::new()));
    let written = Arc::new(Mutex::new(Vec::new()));
    let temporary = world.directory.path().join("temporary");
    let (listed, found) = (Arc::clone(&arguments), Arc::clone(&written));
    world.server.on_request(move |seen| {
        listed.lock().unwrap().push_str(&started_here());
        files(&temporary, &mut found.lock().unwrap());
        if seen.is_push() {
            pushed.store(true, Ordering::Relaxed);
            return Act::DropAfter;
        }
        if pushed.load(Ordering::Relaxed) && !moved.swap(true, Ordering::Relaxed) {
            let path = repository.to_str().unwrap();
            git(&work, &["push", "--quiet", path, &refspec]);
        }
        Act::Serve
    });
    assert_eq!(world.answer(&push), WriteAnswer::Done(()));
    assert_eq!(world.served("topic"), Some(later));
    let arguments = arguments.lock().unwrap();
    let written = String::from_utf8_lossy(&written.lock().unwrap()).into_owned();
    let logged = String::from_utf8_lossy(&logs.0.lock().unwrap()).into_owned();
    let messages = world.messages.borrow();
    let url = format!("{}/octo/widgets.git", world.server.origin);
    assert!(
        arguments
            .lines()
            .any(|line| line.contains("fetch --quiet") && line.contains(&url)),
        "the test saw no fetch from its own server"
    );
    for (what, text, sign) in [
        ("argument lists", arguments.as_str(), "fetch --quiet"),
        ("files", &written, "#!/bin/sh"),
        ("Messages", &messages, "HistoryRead"),
        ("logs", &logged, "tracing is captured for the history"),
    ] {
        assert!(text.contains(sign), "the test saw no {what}");
        for secret in [token, basic.as_str()] {
            let lines: Vec<_> = text.lines().filter(|l| l.contains(secret)).collect();
            assert!(
                !text.contains(secret),
                "the login is in the {what}: {lines:?}"
            );
        }
    }
}

#[test]
fn the_login_is_set_for_the_servers_address_alone_and_a_push_is_never_forced() {
    let mut world = World::new();
    let push = world.update();
    let record = world.directory.path().join("record");
    let wrapper = world.directory.path().join("git");
    let script = format!(
        "#!/bin/sh\n{{ printf '%s\\n' \"$@\"; echo \"key $GIT_CONFIG_KEY_0\"; }} >> '{}'\nexec git \"$@\"\n",
        record.display()
    );
    ganzir_exec_file::write_executable(&wrapper, script.as_bytes(), 0o700).unwrap();
    world.git = Git::at(wrapper).with_temp_dir(world.directory.path().join("temporary"));
    assert_eq!(world.answer(&push), WriteAnswer::Done(()));
    let record = std::fs::read_to_string(record).unwrap();
    let url = format!("{}/octo/widgets.git", world.server.origin);
    assert_eq!(record.lines().filter(|line| *line == url).count(), 1);
    let refspec = format!("{}:refs/heads/topic", push.commit);
    assert!(record.lines().any(|line| line == refspec));
    assert!(
        !record
            .lines()
            .any(|line| line.contains("force") || line == "-f")
    );
    let keys: Vec<_> = record
        .lines()
        .filter_map(|line| line.strip_prefix("key "))
        .filter(|key| !key.is_empty())
        .collect();
    assert_eq!(
        keys,
        [format!("http.{}/.extraHeader", world.server.origin)],
        "only the push has the login"
    );
}

#[test]
fn a_token_that_could_add_a_header_is_not_used() {
    for token in ["", "ghs_a\r\nX-Other: 1", "ghs_a\0b"] {
        let world = World::with_token(token);
        let push = world.topic();
        let unusable = WriteAnswer::NotDone(Failure::TokenUnavailable);
        assert_eq!(world.answer(&push), unusable);
        assert!(world.server.seen().is_empty());
    }
}
