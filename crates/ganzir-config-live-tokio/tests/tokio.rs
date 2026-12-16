//! The config plugin with its tokio adapter, on the tokio runtime: real
//! edits to a real file become Facts.
#![allow(clippy::expect_used, clippy::panic, reason = "tests")]

use std::convert::Infallible;
use std::fmt::{self, Write};
use std::path::PathBuf;
use std::sync::mpsc;

use ganzir::{
    Answer, App, ChoicePoint, Contains, Envelope, ExitReason, Logic, LogicDefinition, Out,
    PluginId, RequestId, ShutdownRequested, Start, Started, Wiring, Witness,
};
use ganzir_config::{
    config_section,
    typed::{TypedLoader, section},
};
use ganzir_config_live::{
    ConfigRejected, ConfigWatchDegraded, FileLogic, FileOutcome, LiveConfig, Publish,
    TakesEffectOnRestart, file_plugin,
};
use ganzir_config_live_tokio::FileWatcher;
use ganzir_ecosystem_tokio::Tokio;
use ganzir_run::{InstanceId, RunStart, RunWitness};
use ganzir_time::{TimeIs, TimeOutcome, TimerFired, TimerRequested, When};
use ganzir_time_tokio::TokioTime;
use ganzir_tokio::{MultiThread, TokioConfig, run};
use tracing::field::{Field, Visit};
use tracing::{Event, Level, Subscriber};
use tracing_subscriber::layer::{Context, Layer, SubscriberExt};

struct Log;
config_section! {
    plugin Log;
    restart struct LogConfig {
        json: bool => "json" default = bool::default,
    }
    live struct LogLive {
        level: String => "level" default = info,
    }
}
fn info() -> String {
    "info".into()
}
#[derive(Debug, Clone, PartialEq, Eq)]
struct Update(String, LogLive);

impl Publish<Msg> for Update {
    fn publish(&self, out: &mut Out<Msg, FileLogic<Self>>) {
        out.send(LiveConfig::<Log> {
            section: self.0.clone(),
            values: self.1.clone(),
        });
    }
}

ganzir_macros::messages! {
    enum Msg {
        TimeIs(TimeIs),
        TimerRequested(TimerRequested),
        TimerFired(TimerFired),
        TimeOutcome(TimeOutcome),
        LiveConfig(LiveConfig<Log>),
        TakesEffectOnRestart(TakesEffectOnRestart),
        ConfigRejected(ConfigRejected),
        ConfigWatchDegraded(ConfigWatchDegraded),
        FileOutcome(FileOutcome<Update>),
    }
}

/// Stops the application at its first live values, or after `GIVE_UP` if none
/// arrive: the only length of time in the test, and it bounds only how long
/// a broken watch takes to fail.
struct StopOnLive;
const GIVE_UP: u64 = 10_000;
impl LogicDefinition for StopOnLive {
    type Command = core::convert::Infallible;
    type Outcome = core::convert::Infallible;
    fn name() -> std::borrow::Cow<'static, str> {
        "stop-on-live".into()
    }
}
impl Logic<Msg> for StopOnLive {
    fn wire(w: &mut Wiring<Self, Msg>) {
        w.on(Self::on_started).on(Self::on_live).on(Self::on_fired);
    }
}
impl StopOnLive {
    fn on_started(&mut self, _: &Started, out: &mut Out<Msg, Self>) {
        let _ = out.request(TimerRequested {
            when: When::After(GIVE_UP),
        });
    }
    fn on_live(&mut self, _: &LiveConfig<Log>, out: &mut Out<Msg, Self>) {
        out.send(ShutdownRequested);
    }
    fn on_fired(
        &mut self,
        _: Answer<'_, TimerRequested>,
        _: RequestId<TimerRequested>,
        out: &mut Out<Msg, Self>,
    ) {
        out.send(ShutdownRequested);
    }
}

/// A point the editing thread waits for before its next write.
#[derive(Debug, PartialEq, Eq)]
enum Step {
    /// The adapter's first report, made once the watch is in place.
    Watching,
    /// The bad edit has been reported.
    Rejected,
}

/// Every Fact the config plugin sent, and each [`Step`] as it happens.
struct Seen {
    facts: Vec<Msg>,
    steps: mpsc::Sender<Step>,
    watching: bool,
}
impl RunWitness<Msg> for Seen {
    fn run_started(&mut self, _: &RunStart<'_>) {}
}
impl Witness<Msg> for Seen {
    // Tokio runs in plugin order, so it never makes a choice:
    // https://github.com/nathaniel-may/ganzir/blob/v0.5.0/docs/design-basis/architecture/choice-points.md
    fn chose(&mut self, _: &ChoicePoint<'_>, _: usize) {}
    fn started(&mut self, _: &Start<'_>) {}
    fn commanded<C: core::fmt::Debug>(&mut self, _: PluginId, _: &C) {}
    fn delivered(&mut self, env: &Envelope<Msg>) {
        let msg = &env.msg;
        assert!(
            !matches!(
                msg,
                Msg::ConfigWatchDegraded(_) | Msg::FileOutcome(FileOutcome::WatchFailed { .. })
            ),
            "edits and normal shutdown must leave the watch healthy: {msg:?}"
        );
        if Contains::<FileOutcome<Update>>::project(msg).is_some() && !self.watching {
            self.watching = true;
            let _ = self.steps.send(Step::Watching);
        }
        if Contains::<ConfigRejected>::project(msg).is_some() {
            let _ = self.steps.send(Step::Rejected);
        }
        if Contains::<LiveConfig<Log>>::project(msg).is_some()
            || Contains::<TakesEffectOnRestart>::project(msg).is_some()
            || Contains::<ConfigRejected>::project(msg).is_some()
        {
            self.facts.push(msg.clone());
        }
    }
}

/// A directory of its own, removed afterwards.
struct Dir(PathBuf);
impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct Warnings(mpsc::Sender<String>);

impl<S: Subscriber> Layer<S> for Warnings {
    fn on_event(&self, event: &Event<'_>, _: Context<'_, S>) {
        if *event.metadata().level() == Level::WARN {
            let mut text = WarningText(String::new());
            event.record(&mut text);
            let _ = self.0.send(text.0);
        }
    }
}

struct WarningText(String);

impl Visit for WarningText {
    fn record_debug(&mut self, _: &Field, value: &dyn fmt::Debug) {
        let _ = writeln!(self.0, "{value:?}");
    }
}

#[test]
fn edits_to_the_file_become_facts() {
    let (warnings, observed_warnings) = mpsc::channel();
    // This integration test runs alone in its process. The global subscriber
    // captures warnings from the watcher's reload thread.
    tracing::subscriber::set_global_default(
        tracing_subscriber::registry().with(Warnings(warnings)),
    )
    .expect("install test subscriber");

    let dir =
        Dir(std::env::temp_dir().join(format!("ganzir-config-live-tokio-{}", std::process::id())));
    std::fs::create_dir_all(&dir.0).expect("temp dir");
    let path = dir.0.join("app.toml");
    std::fs::write(&path, "[log]\njson = false\n").expect("write");

    let startup = TypedLoader::<Tokio, _>::new(section::<Log, _>("log", Update))
        .expect("registration")
        .start(Some(&path))
        .expect("loads");
    let (cfg, bound) = startup
        .assemble(|snapshot| Ok::<_, Infallible>(snapshot.clone()))
        .expect("assemble");
    let app = App::<Tokio, Msg, _>::builder()
        .add_plugin(ganzir_time::plugin(TokioTime::default()))
        .add_plugin(file_plugin(FileWatcher::new(&path, bound)))
        .add_plugin(StopOnLive)
        .build()
        .expect("preflight");

    // A bad edit once the watch is in place, then a good one once the bad
    // one has been reported. Each write waits for what the application saw,
    // never for a length of time, so the edits cannot merge into one
    // reload however slow the host.
    let (steps, seen_steps) = mpsc::channel();
    let editor = {
        let path = path.clone();
        std::thread::spawn(move || {
            // Each `recv` fails only once the run is over, if it gave up.
            if seen_steps.recv() != Ok(Step::Watching) {
                return;
            }
            std::fs::write(&path, "[log]\njson = 'compact'\n").expect("write");
            if seen_steps.recv() != Ok(Step::Rejected) {
                return;
            }
            std::fs::write(&path, "[log]\njson = true\nlevel = \"debug\"\n").expect("write");
        })
    };
    let rt = tokio::runtime::Runtime::new().expect("runtime");
    let mut seen = Seen {
        facts: Vec::new(),
        steps,
        watching: false,
    };
    let result = run(
        MultiThread::try_from(rt).expect("multi-thread runtime"),
        app,
        TokioConfig::default(),
        &cfg,
        InstanceId::from_seed(0),
        &mut seen,
    );
    let facts = seen.facts;
    // Dropping the sender ends the editor if it is still waiting.
    drop(seen.steps);
    editor.join().expect("editor");

    assert_eq!(result.exit, ExitReason::Clean, "{result}");
    let [
        Msg::ConfigRejected(rejected),
        Msg::LiveConfig(live),
        Msg::TakesEffectOnRestart(restart),
    ] = facts.as_slice()
    else {
        panic!("{facts:?}")
    };
    let shown = rejected.reason.to_string();
    assert!(shown.contains("[log.json]"), "{shown}");
    assert!(!format!("{rejected:?}").contains("compact"), "{rejected:?}");
    assert!(!shown.contains("compact"), "{shown}");

    let warnings: Vec<_> = observed_warnings.try_iter().collect();
    assert!(
        warnings.iter().any(|warning| {
            warning.contains("[log.json]")
                && warning.contains("\"compact\"")
                && warning.contains("expected a boolean")
                && warning.contains("fix the config file")
                && warning.contains("the previous values stay in effect")
        }),
        "{warnings:?}"
    );
    assert_eq!(
        (restart.section.as_str(), restart.key.as_str()),
        ("log", "json")
    );
    assert_eq!(live.values.level, "debug");
}
