//! Exercises watch failures and lost-event recovery through a Tokio application.

use std::borrow::Cow;
use std::convert::Infallible;
use std::sync::{Arc, Mutex};

use ganzir::{
    Answer, App, ChoicePoint, Envelope, ExitReason, Logic, LogicDefinition, Out, PluginId,
    RequestId, ShutdownRequested, Start, Started, Stopping, Wiring, Witness,
};
use ganzir_config::{
    config_section,
    typed::{Section, TypedLoader, section},
};
use ganzir_config_live::{
    ConfigRejected, ConfigWatchDegraded, FileLogic, LiveConfig, Publish, TakesEffectOnRestart,
    file_plugin,
};
use ganzir_run::{InstanceId, RunStart, RunWitness};
use ganzir_time::{TimeIs, TimeOutcome, TimerFired, TimerRequested, When};
use ganzir_time_tokio::TokioTime;
use ganzir_tokio::{TokioConfig, run};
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

type Spawn = fn(ReloadWork) -> io::Result<JoinHandle<()>>;

struct InjectedWatcher<R: Routes, F> {
    watcher: FileWatcher<R>,
    register: Option<F>,
    spawn: Spawn,
    expected_registered: bool,
}

impl<R, F> Adapter for InjectedWatcher<R, F>
where
    R: Routes<Update = LiveConfig<Settings>> + Send + 'static,
    R::Snapshot: Send + 'static,
    F: FnOnce(&Path, WatchEvent) -> notify::Result<RecommendedWatcher> + Send + 'static,
{
    type Ecosystem = Tokio;
    type Command = ConfigCommand;
    type Outcome = FileOutcome<LiveConfig<Settings>>;

    fn execute(&mut self, cmd: ConfigCommand, cx: &mut TokioCx<Self::Outcome>) {
        match cmd {
            ConfigCommand::Watch => {
                let register = self.register.take().expect("one Watch command");
                self.watcher.start(cx, register, self.spawn);
                assert_eq!(
                    self.watcher.directory.watcher.is_some(),
                    self.expected_registered
                );
            }
            ConfigCommand::Unwatch => {
                self.watcher.execute(cmd, cx);
                assert!(self.watcher.directory.watcher.is_none());
            }
        }
    }
}

#[derive(Default)]
struct Seen {
    reasons: Vec<ConfigWatchFailure>,
    outcomes: Vec<ConfigWatchFailure>,
    live: Option<Port>,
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
                if let Some(edit) = self.after_first_revision.take() {
                    edit();
                }
            }
            Msg::LiveConfig(fact) => {
                self.live = fact
                    .values_for("settings")
                    .map(|values| values.port.clone());
            }
            _ => {}
        }
    }
}

fn check_watch<A>(
    path: &Path,
    on_failure: bool,
    make_adapter: impl FnOnce(FileWatcher<Section<Settings, LiveConfig<Settings>>>) -> A,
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
        .start(None)
        .expect("loads");
    let (config, file) = startup
        .assemble(|snapshot| Ok::<_, Infallible>(snapshot.clone()))
        .expect("assemble");
    let app = App::<Tokio, Msg, _>::builder()
        .add_plugin(ganzir_time::plugin(TokioTime::default()))
        .add_plugin(file_plugin(make_adapter(FileWatcher::new(path, file))))
        .add_plugin(Stop { on_failure })
        .build()
        .expect("preflight");
    let mut seen = Seen {
        after_first_revision,
        ..Seen::default()
    };
    let runtime = tokio::runtime::Runtime::new().expect("runtime");
    let result = run(
        runtime,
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
    let seen = check_watch(
        &path,
        true,
        |watcher| InjectedWatcher {
            watcher,
            register: Some(register_watch),
            expected_registered: false,
            spawn: |_| panic!("reload thread started without a watch"),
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
            spawn: |_| Err(io::Error::other("injected thread spawn failure")),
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
            spawn: |work| thread::Builder::new().spawn(work),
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
            spawn: |work| thread::Builder::new().spawn(work),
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
