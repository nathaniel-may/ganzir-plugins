//! The bound file: startup assembly, typed comparison on reload, routing to
//! each registration, and reloading running no command.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "tests"
)]

use std::convert::Infallible;
use std::path::{Path, PathBuf};

use ganzir_ecosystem_sim::Sim;

use super::*;
use crate::{
    Derived, FileChanges, RejectReason, ResolveDerived, ResolveSecret, SecretRef, TimeLimit,
    config_section,
};

/// A section with restart-only and live keys, all defaulted.
pub struct Client;
config_section! {
    plugin Client;
    /// Startup.
    restart pub struct ClientConfig {
        /// How many runs. Defaults to 1.
        pub runs: u32 => "runs" default = one,
        /// How many steps. Defaults to 1.
        pub steps: u32 => "steps" default = one,
    }
    /// Live.
    live pub struct ClientLive {
        /// How long to wait. Defaults to a minute.
        pub wait: TimeLimit => "wait" default = minute,
        /// The level. Defaults to `info`.
        pub level: String => "level" default = info,
    }
}

fn one() -> u32 {
    1
}
fn minute() -> TimeLimit {
    TimeLimit::After(60_000)
}
fn info() -> String {
    "info".into()
}

/// The application's update type in these tests.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Update {
    Client(String, ClientLive),
}

fn client(name: &str) -> Section<Client, Update> {
    section::<Client, _>(name, Update::Client)
}

fn doc(text: &str) -> Result<Document, LoadError> {
    Document::parse(Some(text))
}

/// Loads `text` for startup with `registrations`, assembles nothing, and
/// returns the bound file.
fn bound<R: Routes>(registrations: R, text: &str) -> BoundFile<Sim, R> {
    let ((), file) = TypedLoader::<Sim, _>::new(registrations)
        .unwrap()
        .start_document(doc(text).unwrap())
        .unwrap()
        .assemble(|_| Ok::<_, Infallible>(()))
        .unwrap();
    file
}

fn restart(locations: &[(&str, &str)]) -> Vec<(String, String)> {
    locations
        .iter()
        .map(|(s, k)| ((*s).to_owned(), (*k).to_owned()))
        .collect()
}

fn live(wait: TimeLimit, level: &str) -> ClientLive {
    ClientLive {
        wait,
        level: level.into(),
    }
}

/// The section and path of an `Invalid` rejection, as text.
fn invalid(reason: &RejectReason) -> (String, String) {
    match reason {
        RejectReason::Invalid { section, at } => (section.to_string(), at.to_string()),
        other => panic!("expected Invalid, got {other:?}"),
    }
}

#[test]
fn two_spellings_of_one_time_limit_are_no_change() {
    let mut file = bound(client("client"), "[client]\nwait = '60 seconds'\n");
    let changes = file.reload(doc("[client]\nwait = '1 minute'\n")).unwrap();
    assert!(changes.is_empty(), "{changes:?}");
}

#[test]
fn a_defaulted_key_deleted_or_written_out_is_no_change() {
    let mut file = bound(client("client"), "[client]\nwait = '1 minute'\nruns = 1\n");
    let deleted = file.reload(doc("[client]\n")).unwrap();
    assert!(deleted.is_empty(), "{deleted:?}");
    let written = file
        .reload(doc(
            "[client]\nwait = '1 minute'\nruns = 1\nlevel = 'info'\nsteps = 1\n",
        ))
        .unwrap();
    assert!(written.is_empty(), "{written:?}");
    let gone = file.reload(Document::read(None)).unwrap();
    assert!(gone.is_empty(), "{gone:?}");
}

#[test]
fn an_identical_revision_is_no_change() {
    let text = "[client]\nwait = '5 seconds'\nruns = 3\n# a comment\n";
    let mut file = bound(client("client"), text);
    assert!(file.reload(doc(text)).unwrap().is_empty());
    let commented = format!("{text}# another comment\n");
    assert!(file.reload(doc(&commented)).unwrap().is_empty());
}

#[test]
fn a_comment_or_reformatting_changes_nothing() {
    let mut file = bound(client("client"), "[client]\nruns = 3\nlevel = 'debug'\n");
    let changes = file
        .reload(doc("[client] # comment\nlevel='debug'\nruns=3\n"))
        .unwrap();
    assert!(changes.is_empty());
}

#[test]
fn an_invalid_restart_only_value_rejects_the_whole_revision_and_keeps_the_baseline() {
    let mut file = bound((client("live"), client("other")), "");

    // A valid live change in one section, an invalid restart-only value in
    // another.
    let mixed = file.reload(doc("[live]\nwait = '5 seconds'\n[other]\nruns = 'many'\n"));
    assert_eq!(
        invalid(&mixed.unwrap_err()),
        ("other".into(), "runs".into())
    );

    // The corrected retry reports both, once each, from the baseline the
    // rejection kept.
    let corrected = "[live]\nwait = '5 seconds'\n[other]\nruns = 2\n";
    let changes = file.reload(doc(corrected)).unwrap();
    assert_eq!(
        changes.live,
        [Update::Client(
            "live".into(),
            live(TimeLimit::After(5_000), "info")
        )]
    );
    assert_eq!(changes.restart, restart(&[("other", "runs")]));

    // And a repeat of it is no change.
    assert!(file.reload(doc(corrected)).unwrap().is_empty());
}

#[test]
fn nan_is_invalid_for_every_field() {
    let mut file = bound(client("client"), "");
    for (text, section, at) in [
        ("[client]\nwait = nan\n", "client", "wait"),
        ("[client]\nlevel = nan\n", "client", "level"),
        ("[client]\nruns = nan\n", "client", "runs"),
        ("[driver]\nquantum = nan\n", "driver", "quantum"),
        (
            "[driver]\nstopping-deadline = nan\n",
            "driver",
            "stopping-deadline",
        ),
    ] {
        let reason = file.reload(doc(text)).unwrap_err();
        assert_eq!(invalid(&reason), (section.into(), at.into()), "{text}");
    }
    // Nothing above moved the baseline.
    assert!(file.reload(doc("")).unwrap().is_empty());
}

#[test]
fn an_unreadable_or_unparsable_revision_is_rejected_and_keeps_the_baseline() {
    let mut file = bound(client("client"), "[client]\nruns = 2\n");
    let unreadable = file.reload(Err(LoadError::Read {
        path: "app.toml".into(),
        error: std::io::ErrorKind::PermissionDenied.into(),
    }));
    assert_eq!(unreadable, Err(RejectReason::Unreadable));
    assert!(matches!(
        file.reload(doc("[client")),
        Err(RejectReason::Parse { .. })
    ));
    assert!(matches!(
        file.reload(doc("[nobody]\n")),
        Err(RejectReason::UnknownSection { .. })
    ));
    assert!(matches!(
        file.reload(doc("[client]\nrun = 2\n")),
        Err(RejectReason::UnknownKey { .. })
    ));
    assert!(file.reload(doc("[client]\nruns = 2\n")).unwrap().is_empty());
}

#[test]
fn an_edit_to_one_of_two_registrations_of_one_plugin_updates_only_it() {
    let mut file = bound((client("upstream"), client("fork")), "");
    let changes = file.reload(doc("[fork]\nlevel = 'debug'\n")).unwrap();
    assert_eq!(
        changes,
        FileChanges {
            live: vec![Update::Client("fork".into(), live(minute(), "debug"))],
            restart: Vec::new(),
        }
    );
    let changes = file
        .reload(doc("[fork]\nlevel = 'debug'\n[upstream]\nsteps = 4\n"))
        .unwrap();
    assert_eq!(changes.live, []);
    assert_eq!(changes.restart, restart(&[("upstream", "steps")]));
}

#[test]
fn live_updates_follow_registration_order_and_restart_locations_are_sorted() {
    let mut file = bound((client("zeta"), client("alpha")), "");
    let changes = file
        .reload(doc("[alpha]\nsteps = 2\nruns = 2\nlevel = 'warn'\n\
             [zeta]\nruns = 3\nwait = 'none'\n\
             [driver]\nstopping-deadline = '1 second'\nquantum = 9\n"))
        .unwrap();
    assert_eq!(
        changes.live,
        [
            Update::Client("zeta".into(), live(TimeLimit::None, "info")),
            Update::Client("alpha".into(), live(minute(), "warn")),
        ]
    );
    assert_eq!(
        changes.restart,
        restart(&[
            ("alpha", "runs"),
            ("alpha", "steps"),
            ("driver", "quantum"),
            ("driver", "stopping-deadline"),
            ("zeta", "runs"),
        ])
    );
}

#[test]
fn an_edit_between_load_and_the_first_reload_is_reported_once() {
    // `main` reads one revision, and that is the baseline; the file is
    // edited before the watcher's first reload.
    let path = std::env::temp_dir().join(format!(
        "ganzir-config-bound-first-reload-{}.toml",
        std::process::id()
    ));
    std::fs::write(&path, "[client]\nlevel = 'info'\n").unwrap();
    let startup = TypedLoader::<Sim, _>::new(client("client"))
        .unwrap()
        .start_document(Document::read(Some(&path)).unwrap())
        .unwrap();
    std::fs::write(&path, "[client]\nlevel = 'trace'\n").unwrap();
    let (level, mut file) = startup
        .assemble(|snapshot| Ok::<_, Infallible>(snapshot.sections().live.level.clone()))
        .unwrap();
    assert_eq!(level, "info");

    let changes = file.reload(Document::read(Some(&path))).unwrap();
    assert_eq!(
        changes.live,
        [Update::Client("client".into(), live(minute(), "trace"))]
    );
    assert!(file.reload(Document::read(Some(&path))).unwrap().is_empty());
    let _ = std::fs::remove_file(&path);
}

#[test]
fn a_section_registered_twice_is_refused_before_any_file_is_read() {
    let twice = TypedLoader::<Sim, _>::new((client("client"), client("client")));
    assert_eq!(
        twice.err(),
        Some(RegistrationError::SectionTwice {
            section: "client".into()
        })
    );
    let driver = TypedLoader::<Sim, _>::new(client("driver"));
    assert!(matches!(
        driver.err(),
        Some(RegistrationError::DriverSection { .. })
    ));
}

struct Settings;

config_section! {
    plugin Settings;
    restart struct SettingsConfig {
        port: u16 => "port" default = u16::default,
    }
}

#[test]
fn restart_only_routes_report_changes_without_updates_and_keep_rejected_baselines() {
    let mut file = bound(
        (restart_only::<Settings, _>("settings"), client("client")),
        "",
    );
    let changed = file.reload(doc("[settings]\nport = 80\n")).unwrap();
    assert_eq!(changed.restart, restart(&[("settings", "port")]));
    assert!(changed.live.is_empty());

    let invalid = file.reload(doc("[settings]\nport = 81\nlevel = 'warn'\n"));
    let Err(RejectReason::UnknownKey { section, key }) = invalid else {
        panic!("expected an unknown key: {invalid:?}");
    };
    assert_eq!(section.as_str(), "settings");
    assert_eq!(key.to_string(), "level");

    let changed = file.reload(doc("[settings]\nport = 81\n")).unwrap();
    assert_eq!(changed.restart, restart(&[("settings", "port")]));
    assert!(changed.live.is_empty());

    let changed = file
        .reload(doc("[settings]\nport = 81\n[client]\nlevel = 'warn'\n"))
        .unwrap();
    assert!(changed.restart.is_empty());
    assert_eq!(
        changed.live,
        [Update::Client(
            "client".into(),
            ClientLive {
                wait: minute(),
                level: "warn".into(),
            }
        )]
    );
}

#[test]
fn a_deleted_file_reloads_as_every_default() {
    let mut file = bound(client("client"), "[client]\nruns = 3\nlevel = 'debug'\n");
    let reset = file.reload(Document::parse(None)).unwrap();
    assert_eq!(reset.restart, restart(&[("client", "runs")]));
    assert_eq!(
        reset.live,
        [Update::Client(
            "client".into(),
            ClientLive {
                wait: minute(),
                level: info(),
            }
        )]
    );
    assert!(file.reload(Document::parse(None)).unwrap().is_empty());
}

#[test]
fn the_bound_file_is_send() {
    fn send<T: Send>(_: &T) {}
    send(&bound(
        (
            restart_only::<Settings, _>("settings"),
            (client("b"), client("c")),
        ),
        "",
    ));
    send(&bound(
        restart_only::<Settings, std::rc::Rc<()>>("settings"),
        "",
    ));

    let commands = "[refs]\ntoken = { secret = 'echo t' }\nhost = { command = 'echo h' }\n";
    send(&bound(references(), commands));
}

/// A section with a secret reference and a derived value, both
/// restart-only, and a live key.
pub struct References;
config_section! {
    plugin References;
    /// Startup.
    restart pub struct ReferencesConfig {
        /// A secret reference.
        pub token: SecretRef => "token",
        /// A derived value.
        pub host: Derived<String> => "host",
        /// A plain restart-only key.
        pub runs: u32 => "runs" default = one,
    }
    /// Live.
    #[derive(serde::Serialize)]
    live pub struct ReferencesLive {
        /// The level.
        pub level: String => "level" default = info,
    }
}

/// The application's update type for [`References`], serializable.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
enum RefUpdate {
    References(String, ReferencesLive),
}

fn references() -> Section<References, RefUpdate> {
    section::<References, _>("refs", RefUpdate::References)
}

/// A file unique to this test, removed first, for a command to append to.
fn counter(name: &str) -> PathBuf {
    let path =
        std::env::temp_dir().join(format!("ganzir-config-bound-{name}-{}", std::process::id()));
    let _ = std::fs::remove_file(&path);
    path
}

/// How many times a command that appends a line to `path` ran.
fn runs(path: &PathBuf) -> usize {
    std::fs::read_to_string(path).map_or(0, |s| s.lines().count())
}

/// The sentinel the commands print, which no command's text contains.
const SENTINEL: &str = "SEN-TINEL";

/// A `[refs]` section whose two commands append a line to `ran` and print
/// the sentinel, built from parts, after `tag`.
fn refs_text(ran: &Path, tag: &str, rest: &str) -> String {
    let token = format!("echo {tag} >> {}; printf '%s-%s' SEN TINEL", ran.display());
    let host = format!("echo {tag} >> {}; printf '%s-%s' SEN TINEL", ran.display());
    assert!(!token.contains(SENTINEL) && !host.contains(SENTINEL));
    format!("[refs]\ntoken = {{ secret = {token:?} }}\nhost = {{ command = {host:?} }}\n{rest}")
}

/// Checks that neither the `Debug` nor the JSON of `value` holds the
/// sentinel.
fn holds_no_sentinel<T: std::fmt::Debug + serde::Serialize>(value: &T) {
    let debug = format!("{value:?}");
    let json = serde_json::to_string(value).unwrap();
    assert!(!debug.contains(SENTINEL), "{debug}");
    assert!(!json.contains(SENTINEL), "{json}");
}

#[test]
fn assembly_resolves_each_reference_once_and_reloads_run_nothing() {
    let ran = counter("references");
    let startup = TypedLoader::<Sim, _>::new(references())
        .unwrap()
        .start_document(doc(&refs_text(&ran, "a", "")).unwrap())
        .unwrap();
    assert_eq!(runs(&ran), 0, "loading ran a command");

    let ((token, host), mut file) = startup
        .assemble(|snapshot| {
            let refs = snapshot.sections();
            let token = refs.config.token.resolve::<String>()?;
            let host = refs
                .config
                .host
                .resolve()
                .map_err(|e| format!("derive: {}", e.command))?;
            Ok::<_, Box<dyn std::error::Error>>((token, host))
        })
        .unwrap();
    assert_eq!(token.expose_secret(), SENTINEL);
    assert_eq!(host, SENTINEL);
    assert_eq!(runs(&ran), 2);

    // Changed references, and other keys, live and restart-only.
    let mut seen = Vec::new();
    for (tag, rest) in [
        ("b", "level = 'debug'\n"),
        ("c", "level = 'warn'\nruns = 4\n"),
        ("c", "level = 'warn'\nruns = 4\n"),
        ("d", ""),
    ] {
        let changes = file.reload(doc(&refs_text(&ran, tag, rest))).unwrap();
        holds_no_sentinel(&changes);
        seen.push(changes);
    }
    let rejected = file
        .reload(doc(&refs_text(&ran, "e", "runs = 'x'\n")))
        .unwrap_err();
    holds_no_sentinel(&rejected);
    assert_eq!(runs(&ran), 2, "a reload ran a command");

    // A changed reference is a restart-only location.
    let [first, second, third, fourth] = seen.as_slice() else {
        panic!("four reloads, got {seen:?}");
    };
    let references = restart(&[("refs", "host"), ("refs", "token")]);
    assert_eq!(first.restart, references);
    assert_eq!(
        first.live,
        [RefUpdate::References(
            "refs".into(),
            ReferencesLive {
                level: "debug".into()
            }
        )]
    );
    assert_eq!(
        second.restart,
        restart(&[("refs", "host"), ("refs", "runs"), ("refs", "token")])
    );
    assert!(third.is_empty());
    assert_eq!(fourth.live.len(), 1);
    let _ = std::fs::remove_file(&ran);
}

/// A section with a derived port.
pub struct Port;
config_section! {
    plugin Port;
    /// Startup.
    restart pub struct PortConfig {
        /// A derived port.
        pub port: Derived<u16> => "port",
    }
}

#[test]
fn a_failed_resolve_fails_assembly_and_gives_no_bound_file() {
    let secret = TypedLoader::<Sim, _>::new(references())
        .unwrap()
        .start_document(
            doc("[refs]\ntoken = { secret = 'exit 3' }\nhost = { command = 'echo h' }\n").unwrap(),
        )
        .unwrap()
        .assemble(|snapshot| {
            snapshot
                .sections()
                .config
                .token
                .resolve::<String>()
                .map(drop)
        });
    assert!(secret.is_err());

    let port = TypedLoader::<Sim, _>::new(restart_only::<Port, ()>("port"))
        .unwrap()
        .start_document(doc("[port]\nport = { command = 'echo not-a-port' }\n").unwrap())
        .unwrap()
        .assemble(|snapshot| snapshot.sections().config.port.resolve().map(drop));
    assert!(port.is_err());
}
