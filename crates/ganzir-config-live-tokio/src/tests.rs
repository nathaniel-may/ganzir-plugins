//! Exercises watch failures and recovery through a Tokio application.

use std::borrow::Cow;
use std::convert::Infallible;
use std::sync::{Arc, Mutex};

use ganzir::{
    Answer, App, ChoicePoint, Envelope, ExitReason, Logic, LogicDefinition, Out, PluginId,
    RequestId, ShutdownRequested, Start, Started, Stopping, Wiring, Witness,
};
use ganzir_config::{
    config_section,
    typed::{Section, TypedLoader, restart_only, section},
};
use ganzir_config_live::{
    ConfigRejected, ConfigWatchDegraded, FileLogic, LiveConfig, Publish, TakesEffectOnRestart,
    file_plugin,
};
use ganzir_run::{InstanceId, RunStart, RunWitness};
use ganzir_time::{TimeIs, TimeOutcome, TimerFired, TimerRequested, When};
use ganzir_time_tokio::TokioTime;
use ganzir_tokio::{MultiThread, TokioConfig, run};
use serde::{Deserialize, Deserializer};

use super::*;

ganzir_macros::messages! {
    enum Msg {
        ConfigRejected(ConfigRejected),
        ConfigWatchDegraded(ConfigWatchDegraded),
        TakesEffectOnRestart(TakesEffectOnRestart),
        FileOutcome(FileOutcome<LiveConfig<Settings>>),
        LiveConfig(LiveConfig<Settings>),
        TimeIs(TimeIs),
        TimeOutcome(TimeOutcome),
        TimerFired(TimerFired),
        TimerRequested(TimerRequested),
    }
}

impl Publish<Msg> for LiveConfig<Settings> {
    fn publish(&self, out: &mut Out<Msg, FileLogic<Self>>) {
        out.send(self.clone());
    }
}

struct Settings;
config_section! {
    plugin Settings;
    restart struct Startup {}
    live struct SettingsLive {
        port: Port => "port" default = Port::default,
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Port(u16);

impl<'de> Deserialize<'de> for Port {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let port = u16::deserialize(deserializer)?;
        assert_ne!(port, 1, "injected reload panic");
        Ok(Self(port))
    }
}

struct Stop {
    on_failure: bool,
}

impl LogicDefinition for Stop {
    type Command = Infallible;
    type Outcome = Infallible;

    fn name() -> Cow<'static, str> {
        "stop-watch-test".into()
    }
}

impl Logic<Msg> for Stop {
    fn wire(w: &mut Wiring<Self, Msg>) {
        w.on(|_: &mut Self, _: &Started, out: &mut Out<Msg, Self>| {
            let _ = out.request(TimerRequested {
                when: When::After(2_000),
            });
        })
        .on(
            |this: &mut Self, _: &ConfigWatchDegraded, out: &mut Out<Msg, Self>| {
                if this.on_failure {
                    out.send(ShutdownRequested);
                }
            },
        )
        .on(
            |_: &mut Self, _: &LiveConfig<Settings>, out: &mut Out<Msg, Self>| {
                out.send(ShutdownRequested);
            },
        )
        .on(
            |_: &mut Self,
             _: Answer<'_, TimerRequested>,
             _: RequestId<TimerRequested>,
             out: &mut Out<Msg, Self>| {
                out.send(ShutdownRequested);
            },
        );
    }
}

struct Dir(PathBuf);

impl Dir {
    fn new(test: &str) -> Self {
        let path = std::env::temp_dir().join(format!("ganzir-watch-{}-{test}", std::process::id()));
        std::fs::create_dir(&path).expect("create test directory");
        Self(path)
    }

    fn file(&self) -> PathBuf {
        self.0.join("app.toml")
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct InjectedWatcher<R: Routes, F, S> {
    watcher: FileWatcher<R>,
    register: Option<F>,
    spawn: Option<S>,
    after_unwatch: Option<Box<dyn FnOnce() + Send>>,
    expected_registered: bool,
}

impl<R, F, S> Adapter for InjectedWatcher<R, F, S>
where
    R: Routes<Update = LiveConfig<Settings>> + Send + 'static,
    R::Snapshot: Send + 'static,
    F: FnOnce(&Path, WatchEvent) -> notify::Result<RecommendedWatcher> + Send + 'static,
    S: FnOnce(ReloadWork) -> io::Result<JoinHandle<()>> + Send + 'static,
{
    type Ecosystem = Tokio;
    type Command = ConfigCommand;
    type Outcome = FileOutcome<LiveConfig<Settings>>;

    fn execute(&mut self, cmd: ConfigCommand, cx: &mut TokioCx<Self::Outcome>) {
        match cmd {
            ConfigCommand::Watch => {
                let register = self.register.take().expect("one Watch command");
                let spawn = self.spawn.take().expect("one Watch command");
                self.watcher.start(cx, register, spawn);
                assert_eq!(
                    self.watcher.directory.watcher.is_some(),
                    self.expected_registered
                );
            }
            ConfigCommand::Unwatch => {
                self.watcher.execute(cmd, cx);
                assert!(self.watcher.directory.watcher.is_none());
                if let Some(after_unwatch) = self.after_unwatch.take() {
                    after_unwatch();
                }
            }
        }
    }
}

#[derive(Default)]
struct Seen {
    reasons: Vec<ConfigWatchFailure>,
    outcomes: Vec<ConfigWatchFailure>,
    live: Option<Port>,
    revisions: usize,
    rejections: usize,
    stopping: bool,
    after_first_revision: Option<Box<dyn FnOnce()>>,
}

impl RunWitness<Msg> for Seen {
    fn run_started(&mut self, _: &RunStart<'_>) {}
}

impl Witness<Msg> for Seen {
    fn chose(&mut self, _: &ChoicePoint<'_>, _: usize) {}
    fn started(&mut self, _: &Start<'_>) {}
    fn commanded<C: std::fmt::Debug>(&mut self, _: PluginId, _: &C) {}
    fn delivered(&mut self, envelope: &Envelope<Msg>) {
        match &envelope.msg {
            Msg::Stopping(Stopping) => self.stopping = true,
            Msg::ConfigWatchDegraded(fact) => {
                assert!(
                    !self.stopping,
                    "watch Fact reached the application during shutdown"
                );
                self.reasons.push(fact.reason);
            }
            Msg::FileOutcome(FileOutcome::WatchFailed { reason }) => self.outcomes.push(*reason),
            Msg::FileOutcome(FileOutcome::Revision(_)) => {
                self.revisions += 1;
                if let Some(edit) = self.after_first_revision.take() {
                    edit();
                }
            }
            Msg::ConfigRejected(_) => self.rejections += 1,
            Msg::LiveConfig(fact) => {
                self.live = fact
                    .values_for("settings")
                    .map(|values| values.port.clone());
            }
            _ => {}
        }
    }
}

type SettingsWatcher = FileWatcher<Section<Settings, LiveConfig<Settings>>>;

fn check_watch<A>(
    path: &Path,
    on_failure: bool,
    make_adapter: impl FnOnce(SettingsWatcher) -> A,
    after_first_revision: Option<Box<dyn FnOnce()>>,
) -> Seen
where
    A: Adapter<
            Ecosystem = Tokio,
            Command = ConfigCommand,
            Outcome = FileOutcome<LiveConfig<Settings>>,
        >,
{
    check_watch_at(path, on_failure, None, make_adapter, after_first_revision)
}

fn check_watch_at<A>(
    path: &Path,
    on_failure: bool,
    interval: Option<TimeLimit>,
    make_adapter: impl FnOnce(SettingsWatcher) -> A,
    after_first_revision: Option<Box<dyn FnOnce()>>,
) -> Seen
where
    A: Adapter<
            Ecosystem = Tokio,
            Command = ConfigCommand,
            Outcome = FileOutcome<LiveConfig<Settings>>,
        >,
{
    check_watch_with_startup(
        path,
        None,
        on_failure,
        interval,
        make_adapter,
        after_first_revision,
    )
}

fn check_watch_with_startup<A>(
    path: &Path,
    startup_path: Option<&Path>,
    on_failure: bool,
    interval: Option<TimeLimit>,
    make_adapter: impl FnOnce(SettingsWatcher) -> A,
    after_first_revision: Option<Box<dyn FnOnce()>>,
) -> Seen
where
    A: Adapter<
            Ecosystem = Tokio,
            Command = ConfigCommand,
            Outcome = FileOutcome<LiveConfig<Settings>>,
        >,
{
    let startup =
        TypedLoader::<Tokio, _>::new(section::<Settings, _>("settings", |section, values| {
            LiveConfig::<Settings> { section, values }
        }))
        .expect("registration")
        .start(startup_path)
        .expect("loads");
    let (config, file) = startup
        .assemble(|snapshot| Ok::<_, Infallible>(snapshot.clone()))
        .expect("assemble");
    let watcher = match interval {
        Some(interval) => FileWatcher::with_poll_interval(path, file, interval).expect("interval"),
        None => FileWatcher::new(path, file),
    };
    let app = App::<Tokio, Msg, _>::builder()
        .add_plugin(ganzir_time::plugin(TokioTime::default()))
        .add_plugin(file_plugin(make_adapter(watcher)))
        .add_plugin(Stop { on_failure })
        .build()
        .expect("preflight");
    let mut seen = Seen {
        after_first_revision,
        ..Seen::default()
    };
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .expect("runtime");
    let result = run(
        MultiThread::try_from(runtime).expect("multi-thread runtime"),
        app,
        TokioConfig::default(),
        &config,
        InstanceId::from_seed(0),
        &mut seen,
    );
    assert_eq!(result.exit, ExitReason::Clean, "{result}");
    assert!(seen.stopping);
    seen
}

#[test]
fn an_unwatchable_path_reports_the_failure() {
    let dir = Dir::new("unwatchable");
    let path = dir.0.join("missing").join("app.toml");
    let seen = check_watch_at(
        &path,
        true,
        Some(TimeLimit::None),
        |watcher| InjectedWatcher {
            watcher,
            register: Some(register_watch),
            expected_registered: false,
            spawn: Some(|_| panic!("reload thread started without a watch")),
            after_unwatch: None,
        },
        None,
    );
    assert_eq!(seen.reasons, [ConfigWatchFailure::WatchStartFailed]);
}

#[test]
fn a_failed_reload_thread_reports_the_failure() {
    let dir = Dir::new("failed-thread");
    let seen = check_watch(
        &dir.file(),
        true,
        |watcher| InjectedWatcher {
            watcher,
            register: Some(register_watch),
            expected_registered: false,
            spawn: Some(|_| Err(io::Error::other("injected thread spawn failure"))),
            after_unwatch: None,
        },
        None,
    );
    assert_eq!(seen.reasons, [ConfigWatchFailure::ReloadThreadStartFailed]);
}

#[cfg(panic = "unwind")]
#[test]
fn a_reload_panic_reports_the_failure() {
    let dir = Dir::new("reload-panic");
    let path = dir.file();
    let edit_path = path.clone();
    let seen = check_watch(
        &path,
        true,
        |watcher| watcher,
        Some(Box::new(move || {
            std::fs::write(edit_path, "[settings]\nport = 1").expect("panicking edit");
        })),
    );
    assert_eq!(seen.reasons, [ConfigWatchFailure::ReloadPanicked]);
}

#[test]
fn a_watch_error_reports_the_failure_and_later_edits_apply() {
    let dir = Dir::new("watch-error");
    let path = dir.file();
    let edit_path = path.clone();
    let (events, running_watch) = mpsc::channel::<Arc<Mutex<WatchEvent>>>();
    let seen = check_watch(
        &path,
        false,
        |watcher| InjectedWatcher {
            watcher,
            register: Some(move |path: &Path, event: WatchEvent| {
                let event = Arc::new(Mutex::new(event));
                let on_notify = Arc::clone(&event);
                let watcher = register_watch(
                    path,
                    Box::new(move |result| on_notify.lock().expect("event handler")(result)),
                )?;
                events.send(event).expect("test receives running watch");
                Ok(watcher)
            }),
            spawn: Some(spawn_reload),
            after_unwatch: None,
            expected_registered: true,
        },
        Some(Box::new(move || {
            let events = running_watch
                .try_recv()
                .expect("watch registered before first reload");
            let mut event = events.lock().expect("event handler");
            event(Err(notify::Error::generic("first watch error")));
            event(Err(notify::Error::generic("second watch error")));
            std::fs::write(edit_path, "[settings]\nport = 2").expect("later edit");
        })),
    );
    assert_eq!(seen.reasons, [ConfigWatchFailure::WatchError]);
    assert_eq!(seen.outcomes, [ConfigWatchFailure::WatchError; 2]);
    assert_eq!(
        seen.live,
        Some(Port(2)),
        "the later edit never reached the application"
    );
}

#[test]
fn a_pathless_rescan_notice_applies_a_missed_edit() {
    let dir = Dir::new("rescan");
    let path = dir.file();
    std::fs::write(&path, "[settings]\nport = 0").expect("initial config");
    let edit_path = path.clone();
    let handler = Arc::new(Mutex::new(None::<WatchEvent>));
    let registered = Arc::clone(&handler);
    let rescan = Arc::clone(&handler);
    let seen = check_watch(
        &path,
        false,
        |watcher| InjectedWatcher {
            watcher,
            register: Some(move |_: &Path, event: WatchEvent| {
                *registered.lock().expect("event handler") = Some(event);
                // Leave the native watcher unregistered so only the rescan can trigger a reload.
                notify::recommended_watcher(|_| {})
            }),
            spawn: Some(spawn_reload),
            after_unwatch: None,
            expected_registered: true,
        },
        Some(Box::new(move || {
            let mut handler = rescan.lock().expect("event handler");
            let event = handler
                .as_mut()
                .expect("handler installed before first reload");
            std::fs::write(edit_path, "[settings]\nport = 2").expect("missed edit");
            event(Ok(
                notify::Event::new(EventKind::Other).set_flag(notify::event::Flag::Rescan)
            ));
        })),
    );
    assert_eq!(
        seen.live,
        Some(Port(2)),
        "the missed edit never reached the application"
    );
    assert!(seen.reasons.is_empty());
    assert!(seen.outcomes.is_empty());
}

#[cfg(target_os = "linux")]
#[test]
fn replacing_the_watched_directory_reports_the_failure() {
    for (name, rename) in [("directory-removed", false), ("directory-renamed", true)] {
        let dir = Dir::new(name);
        let watched = dir.0.join("watched");
        std::fs::create_dir(&watched).expect("create watched directory");
        let path = watched.join("app.toml");
        let moved = dir.0.join("moved");
        let seen = check_watch(
            &path,
            true,
            |watcher| watcher,
            Some(Box::new(move || {
                if rename {
                    std::fs::rename(&watched, moved).expect("move the watched directory");
                } else {
                    std::fs::remove_dir(&watched).expect("remove the watched directory");
                }
                std::fs::create_dir(watched).expect("replace the watched directory");
            })),
        );
        assert_eq!(seen.reasons, [ConfigWatchFailure::WatchError], "{name}");
    }
}

const FAST_POLL: TimeLimit = TimeLimit::After(40);

fn spawn_reload(work: ReloadWork) -> io::Result<JoinHandle<()>> {
    thread::Builder::new().spawn(work)
}

#[test]
fn polling_applies_an_edit_after_watch_registration_fails() {
    let dir = Dir::new("poll-without-watch");
    let path = dir.0.join("missing").join("app.toml");
    let edit_path = path.clone();
    let seen = check_watch_at(
        &path,
        false,
        Some(FAST_POLL),
        |watcher| InjectedWatcher {
            watcher,
            register: Some(register_watch),
            spawn: Some(spawn_reload),
            after_unwatch: None,
            expected_registered: false,
        },
        Some(Box::new(move || {
            std::fs::create_dir(edit_path.parent().expect("config directory"))
                .expect("make config directory");
            std::fs::write(edit_path, "[settings]\nport = 2").expect("edit config");
        })),
    );
    assert_eq!(seen.live, Some(Port(2)));
    assert_eq!(seen.reasons, [ConfigWatchFailure::WatchStartFailed]);
    assert_eq!(seen.outcomes, [ConfigWatchFailure::WatchStartFailed]);
}

#[test]
fn a_thread_start_failure_takes_precedence_when_neither_source_can_start() {
    let dir = Dir::new("failed-watch-and-thread");
    let path = dir.0.join("missing").join("app.toml");
    let seen = check_watch(
        &path,
        true,
        |watcher| InjectedWatcher {
            watcher,
            register: Some(register_watch),
            spawn: Some(|_| Err(io::Error::other("injected thread spawn failure"))),
            after_unwatch: None,
            expected_registered: false,
        },
        None,
    );
    assert_eq!(seen.reasons, [ConfigWatchFailure::ReloadThreadStartFailed]);
}

#[test]
fn unchanged_periodic_reads_report_nothing_after_the_first_read() {
    for (name, content, rejections) in [
        ("unchanged-valid", Some("[settings]\nport = 0"), 0),
        ("unchanged-invalid", Some("[settings"), 1),
        ("unchanged-read-failure", None, 1),
    ] {
        let dir = Dir::new(name);
        let path = dir.file();
        match content {
            Some(text) => std::fs::write(&path, text).expect("write file"),
            None => std::fs::create_dir(&path).expect("make file unreadable as text"),
        }
        let seen = check_watch_at(&path, false, Some(FAST_POLL), |watcher| watcher, None);
        assert_eq!(seen.revisions, 1, "{name}");
        assert_eq!(seen.rejections, rejections, "{name}");
    }
}

#[test]
fn unwatch_interrupts_the_wait_for_the_next_periodic_read() {
    let dir = Dir::new("unwatch-periodic");
    let path = dir.file();
    let edit_path = path.clone();
    let (finished, stopped) = mpsc::channel();
    let seen = check_watch(
        &path,
        false,
        |watcher| InjectedWatcher {
            watcher,
            register: Some(register_watch),
            spawn: Some(move |work: ReloadWork| {
                thread::Builder::new().spawn(move || {
                    work();
                    finished.send(()).expect("test waits for the worker");
                })
            }),
            after_unwatch: Some(Box::new(move || {
                std::fs::write(edit_path, "[settings]\nport = 2").expect("edit after Unwatch");
                stopped
                    .recv_timeout(Duration::from_secs(1))
                    .expect("Unwatch should wake the worker before its 30-second interval");
            })),
            expected_registered: true,
        },
        None,
    );
    assert_eq!(seen.revisions, 1);
    assert_eq!(seen.live, None);
}

#[test]
fn poll_interval_is_a_restart_setting_with_a_positive_duration_or_none() {
    let loader = TypedLoader::<Tokio, _>::new(restart_only::<FileWatcherSection, ()>("my-watcher"))
        .expect("registration");
    for (text, expected) in [
        ("[my-watcher]", TimeLimit::After(30_000)),
        ("[my-watcher]\npoll-interval = \"none\"", TimeLimit::None),
        (
            "[my-watcher]\npoll-interval = \"2 seconds\"",
            TimeLimit::After(2_000),
        ),
    ] {
        let document = Document::parse(Some(text)).expect("TOML");
        let snapshot = loader.load_document(document).expect("valid section");
        assert_eq!(snapshot.sections().config.poll_interval(), expected);
    }
    let document =
        Document::parse(Some("[my-watcher]\npoll-interval = \"0 seconds\"")).expect("TOML");
    let error = loader.load_document(document).expect_err("zero is invalid");
    assert!(error.to_string().contains("positive duration"));
    assert!(error.to_string().contains("\"none\""));

    let startup = loader.start(None).expect("defaults");
    let (interval, mut file) = startup
        .assemble(|snapshot| Ok::<_, Infallible>(snapshot.sections().config.poll_interval()))
        .expect("assemble");
    let changes = file
        .reload(Document::parse(Some(
            "[my-watcher]\npoll-interval = \"none\"",
        )))
        .expect("valid revision");
    assert!(changes.live.is_empty());
    assert_eq!(
        changes.restart,
        [("my-watcher".into(), "poll-interval".into())]
    );
    assert_eq!(interval, TimeLimit::After(30_000));
}

#[cfg(target_os = "linux")]
mod polling_paths {
    use super::*;
    use std::os::unix::fs::symlink;

    fn replace_parent(interval: TimeLimit, name: &str) -> Seen {
        let dir = Dir::new(name);
        let parent = dir.0.join("parent");
        let watched = parent.join("watched");
        std::fs::create_dir_all(&watched).expect("make watched directory");
        let path = watched.join("app.toml");
        let edit_path = path.clone();
        let moved = dir.0.join("moved");
        check_watch_at(
            &path,
            false,
            Some(interval),
            |watcher| watcher,
            Some(Box::new(move || {
                std::fs::rename(parent, moved).expect("move parent directory");
                std::fs::create_dir_all(watched).expect("replace watched directory");
                std::fs::write(edit_path, "[settings]\nport = 2").expect("edit replacement");
            })),
        )
    }

    #[test]
    fn polling_follows_a_replaced_parent_directory() {
        let seen = replace_parent(FAST_POLL, "poll-replaced-parent");
        assert_eq!(seen.live, Some(Port(2)), "missed edit in replaced parent");
    }

    #[test]
    fn disabling_polling_leaves_a_replaced_parent_unwatched() {
        let seen = replace_parent(TimeLimit::None, "no-poll-replaced-parent");
        assert_eq!(seen.live, None);
        assert_eq!(seen.revisions, 1);
    }

    fn restore_after_missing_parent(name: &str, restored_port: u16) -> Seen {
        let dir = Dir::new(name);
        let parent = dir.0.join("parent");
        let watched = parent.join("watched");
        std::fs::create_dir_all(&watched).expect("create watched directory");
        let path = watched.join("app.toml");
        std::fs::write(&path, "[settings]\nport = 2").expect("write startup file");
        let moved = dir.0.join("moved");
        let replacement = path.clone();
        let (removed, missing) = mpsc::channel();
        thread::scope(|scope| {
            scope.spawn(move || {
                missing
                    .recv_timeout(Duration::from_secs(2))
                    .expect("application moved the parent");
                // Hold the path absent across several polls and the settling period.
                thread::sleep(SETTLE * 4);
                std::fs::create_dir_all(watched).expect("replace watched directory");
                std::fs::write(replacement, format!("[settings]\nport = {restored_port}"))
                    .expect("write replacement file");
            });
            check_watch_with_startup(
                &path,
                Some(&path),
                false,
                Some(FAST_POLL),
                |watcher| watcher,
                Some(Box::new(move || {
                    std::fs::rename(parent, moved).expect("move parent aside");
                    removed.send(()).expect("coordinate outage");
                })),
            )
        })
    }

    #[test]
    fn polling_keeps_live_values_until_a_changed_file_returns() {
        let seen = restore_after_missing_parent("poll-missing-then-changed", 3);
        assert_eq!(
            seen.live,
            Some(Port(3)),
            "only the replacement file may change the live value"
        );
        assert_eq!(seen.revisions, 2);
        assert_eq!(seen.rejections, 0);
    }

    #[test]
    fn polling_reports_nothing_when_a_missing_file_returns_unchanged() {
        let seen = restore_after_missing_parent("poll-missing-then-same", 2);
        assert_eq!(seen.live, None, "the absent and restored file are silent");
        assert_eq!(seen.revisions, 1);
        assert_eq!(seen.rejections, 0);
    }

    #[test]
    fn polling_follows_a_config_map_symlink_swap() {
        let dir = Dir::new("poll-config-map");
        let first = dir.0.join("version1");
        let second = dir.0.join("version2");
        for (folder, port) in [(&first, 0), (&second, 2)] {
            std::fs::create_dir(folder).expect("create version directory");
            std::fs::write(
                folder.join("app.toml"),
                format!("[settings]\nport = {port}"),
            )
            .expect("write version");
        }
        symlink("version1", dir.0.join("..data")).expect("link initial version");
        let path = dir.file();
        symlink("..data/app.toml", &path).expect("link config");
        let replacement = dir.0.join("..data_tmp");
        let current = dir.0.join("..data");
        let seen = check_watch_at(
            &path,
            false,
            Some(FAST_POLL),
            |watcher| watcher,
            Some(Box::new(move || {
                symlink("version2", &replacement).expect("link next version");
                std::fs::rename(replacement, current).expect("swap ..data");
            })),
        );
        assert_eq!(seen.live, Some(Port(2)), "missed edit after ConfigMap swap");
    }

    #[test]
    fn polling_reads_edits_to_an_external_symlink_target() {
        let dir = Dir::new("poll-external-target");
        let watched = dir.0.join("watched");
        std::fs::create_dir(&watched).expect("create watched directory");
        let target = dir.file();
        std::fs::write(&target, "[settings]\nport = 0").expect("write initial config");
        let path = watched.join("app.toml");
        symlink(&target, &path).expect("link config");
        let seen = check_watch_at(
            &path,
            false,
            Some(FAST_POLL),
            |watcher| watcher,
            Some(Box::new(move || {
                std::fs::write(target, "[settings]\nport = 2").expect("edit external target");
            })),
        );
        assert_eq!(seen.live, Some(Port(2)), "missed edit to external target");
    }
}

#[test]
fn a_periodic_read_waits_for_contents_to_settle() {
    let (keep_running, rx) = mpsc::channel();
    let (reloaded, revisions) = mpsc::channel();
    let worker = thread::spawn(move || {
        let mut samples = ["initial", "partial", "complete"].into_iter();
        reload_on_change(
            rx,
            Some(Duration::from_millis(20)),
            || FileRead(Ok(Some(samples.next().unwrap_or("complete").into()))),
            |read| {
                reloaded
                    .send(read.0.as_ref().expect("read").clone())
                    .expect("test observes reload");
            },
        );
    });
    let deadline = Duration::from_secs(2);
    assert_eq!(
        revisions.recv_timeout(deadline).expect("initial load"),
        Some("initial".into())
    );
    assert_eq!(
        revisions.recv_timeout(deadline).expect("settled load"),
        Some("complete".into())
    );
    drop(keep_running);
    worker.join().expect("worker exits on channel close");
}

#[test]
fn a_busy_watch_cannot_delay_periodic_reads() {
    let (events, rx) = mpsc::channel();
    let (stop_events, stop) = mpsc::channel::<()>();
    let (reloaded, revisions) = mpsc::channel();
    let event_source = thread::spawn(move || {
        while stop.recv_timeout(Duration::from_millis(5)) == Err(mpsc::RecvTimeoutError::Timeout) {
            events.send(()).expect("worker receives watch events");
        }
    });
    let worker = thread::spawn(move || {
        let mut samples = ["initial", "replacement"].into_iter();
        reload_on_change(
            rx,
            Some(Duration::from_millis(20)),
            || FileRead(Ok(Some(samples.next().unwrap_or("replacement").into()))),
            |read| {
                reloaded
                    .send(read.0.as_ref().expect("read").clone())
                    .expect("test observes reload");
            },
        );
    });
    let deadline = Duration::from_secs(2);
    assert_eq!(
        revisions.recv_timeout(deadline).expect("initial load"),
        Some("initial".into())
    );
    let replacement = revisions.recv_timeout(deadline);
    drop(stop_events);
    event_source.join().expect("event source exits");
    worker.join().expect("worker exits");
    assert_eq!(
        replacement.expect("periodic read with the watch still busy"),
        Some("replacement".into())
    );
}

#[cfg(panic = "unwind")]
#[test]
fn a_reload_panic_after_a_watch_failure_reaches_the_application() {
    let dir = Dir::new("panic-after-watch-failure");
    let path = dir.0.join("missing").join("app.toml");
    let edit_path = path.clone();
    let seen = check_watch_at(
        &path,
        false,
        Some(FAST_POLL),
        |watcher| watcher,
        Some(Box::new(move || {
            std::fs::create_dir(edit_path.parent().expect("config directory"))
                .expect("make config directory");
            std::fs::write(edit_path, "[settings]\nport = 1").expect("write panicking edit");
        })),
    );
    assert_eq!(
        seen.reasons,
        [
            ConfigWatchFailure::WatchStartFailed,
            ConfigWatchFailure::ReloadPanicked
        ]
    );
}

#[test]
fn polling_applies_a_file_that_was_missing_at_startup() {
    let dir = Dir::new("poll-first-file");
    let path = dir.file();
    let new_file = path.clone();
    let seen = check_watch_at(
        &path,
        false,
        Some(FAST_POLL),
        |watcher| InjectedWatcher {
            watcher,
            // Keep the native watcher unregistered so only the timer sees the file.
            register: Some(|_: &Path, _: WatchEvent| notify::recommended_watcher(|_| {})),
            spawn: Some(spawn_reload),
            after_unwatch: None,
            expected_registered: true,
        },
        Some(Box::new(move || {
            std::fs::write(new_file, "[settings]\nport = 2").expect("create config file");
        })),
    );
    assert_eq!(seen.live, Some(Port(2)));
    assert_eq!(seen.revisions, 2);
    assert_eq!(seen.rejections, 0);
}

#[test]
fn an_event_or_rescan_still_reloads_a_missing_file_as_empty() {
    for (name, rescan) in [("missing-on-event", false), ("missing-on-rescan", true)] {
        let dir = Dir::new(name);
        let path = dir.file();
        let removed_file = path.clone();
        std::fs::write(&path, "[settings]\nport = 2").expect("write startup file");
        let (registered, handler) = mpsc::channel::<WatchEvent>();
        let seen = check_watch_with_startup(
            &path,
            Some(&path),
            false,
            Some(FAST_POLL),
            |watcher| InjectedWatcher {
                watcher,
                register: Some(move |_: &Path, event: WatchEvent| {
                    registered.send(event).expect("capture watch handler");
                    notify::recommended_watcher(|_| {})
                }),
                spawn: Some(spawn_reload),
                after_unwatch: None,
                expected_registered: true,
            },
            Some(Box::new(move || {
                std::fs::remove_file(&removed_file).expect("remove config file");
                let event = if rescan {
                    notify::Event::new(EventKind::Other).set_flag(notify::event::Flag::Rescan)
                } else {
                    notify::Event::new(EventKind::Remove(notify::event::RemoveKind::File))
                        .add_path(removed_file)
                };
                handler.try_recv().expect("watch registered")(Ok(event));
            })),
        );
        assert_eq!(seen.live, Some(Port(0)), "{name}");
        assert_eq!(seen.revisions, 2, "{name}");
    }
}
