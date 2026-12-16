#![deny(dead_code)]
#![allow(clippy::expect_used, reason = "tests")]

extern crate alloc;

use alloc::borrow::Cow;

use core::convert::Infallible;

use ganzir::{
    Adapter, App, AppBuilder, ExitReason, Logic, LogicDefinition, Out, Plugins, PreflightReport,
    Started, Wiring,
};
use ganzir_config::typed::{BoundFile, Declared, Section, Snapshot, TypedLoader, plugin, section};
use ganzir_config_live::{
    ConfigRejected, ConfigWatchDegraded, FileLogic, FileOutcome, LiveConfig, Publish,
    TakesEffectOnRestart, file_plugin,
};
use ganzir_config_live_sim::SimFile;
use ganzir_ecosystem_sim::{Sim, SimCx, VirtualTime};
use ganzir_log::{
    AllCommandsSerialize, Format, Level, Log, LogLevels, LogLevelsApplied, LogWitness,
};
use ganzir_log_sim::{Capture, Installed, LogSink, SimLog};
use ganzir_signal::SignalOutcome;
use ganzir_signal_sim::SimSignal;
use ganzir_sim::{SimConfig, SimExit, run_with};
use serde::Serialize;
use serde_json::Value;

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
struct Update(String, LogLevels);

impl Publish<Msg> for Update {
    fn publish(&self, out: &mut Out<Msg, FileLogic<Self>>) {
        out.send(LiveConfig::<Log> {
            section: self.0.clone(),
            values: self.1,
        });
    }
}

ganzir_macros::messages! {
    #[derive(Serialize)]
    enum Msg {
        FileOutcome(FileOutcome<Update>),
        LiveConfig(LiveConfig<Log>),
        ConfigRejected(ConfigRejected),
        ConfigWatchDegraded(ConfigWatchDegraded),
        TakesEffectOnRestart(TakesEffectOnRestart),
        LogLevelsApplied(LogLevelsApplied),
        SignalOutcome(SignalOutcome),
        ProbeDue(ProbeDue),
    }
}

#[derive(Debug, Serialize)]
enum ProbeCommand {
    Schedule,
    Emit,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
struct ProbeDue;
ganzir_macros::outcome!(ProbeDue);

struct Probe;

impl LogicDefinition for Probe {
    type Command = ProbeCommand;
    type Outcome = ProbeDue;

    fn name() -> Cow<'static, str> {
        "probe".into()
    }
}

impl Logic<Msg> for Probe {
    fn wire(w: &mut Wiring<Self, Msg>) {
        w.on(Self::on_started).on(Self::on_due);
    }
}

impl Probe {
    fn on_started(&mut self, _: &Started, out: &mut Out<Msg, Self>) {
        out.command(ProbeCommand::Schedule);
    }

    fn on_due(&mut self, _: &ProbeDue, out: &mut Out<Msg, Self>) {
        out.command(ProbeCommand::Emit);
    }
}

struct SimProbe;

impl Adapter for SimProbe {
    type Ecosystem = Sim;
    type Command = ProbeCommand;
    type Outcome = ProbeDue;

    fn execute(&mut self, command: ProbeCommand, cx: &mut SimCx<ProbeDue>) {
        match command {
            ProbeCommand::Schedule => {
                for time in [1, 5, 9, 13] {
                    cx.schedule_at(VirtualTime(time), ProbeDue);
                }
            }
            ProbeCommand::Emit => {
                let at = cx.now().0;
                tracing::debug!(
                    at = {
                        tracing::info!(at, "debug field evaluated");
                        at
                    },
                    "live debug probe"
                );
            }
        }
    }
}

type Config = Snapshot<Sim, Declared<Log>>;

fn config() -> Config {
    TypedLoader::<Sim, _>::new(plugin::<Log>())
        .expect("registration")
        .load(None)
        .expect("config")
}

fn logging(config: &Config) -> Installed {
    ganzir_log_sim::install(config.sections().live, Format::Json, None)
}

fn app(
    bound: BoundFile<Sim, Section<Log, Update>>,
    log: SimLog,
) -> AppBuilder<Sim, Msg, impl Plugins<Sim, Msg> + AllCommandsSerialize + use<>> {
    let watcher = SimFile::new(
        bound,
        [
            (
                VirtualTime(3),
                Some("[log]\nlevel = 'debug'\nfile-level = 'error'\nstdout = 'json'\n".into()),
            ),
            (
                VirtualTime(7),
                Some("[log]\nlevel = 'info'\nfile-level = 'trace'\n".into()),
            ),
            (
                VirtualTime(11),
                Some("[log]\nlevel = 'info'\nstdout = 'json'\n".into()),
            ),
        ],
    );
    App::builder()
        .add_plugin(file_plugin(watcher))
        .add_plugin(ganzir_log::plugin(log))
        .add_plugin((Probe, SimProbe))
        .add_plugin(ganzir_signal::plugin(SimSignal::at(VirtualTime(20))))
}

fn watch() -> (Config, BoundFile<Sim, Section<Log, Update>>) {
    TypedLoader::<Sim, _>::new(section::<Log, _>("log", Update))
        .expect("registration")
        .start(None)
        .expect("startup")
        .assemble(|snapshot| Ok::<_, Infallible>(snapshot.clone()))
        .expect("assemble")
}

fn fixture() -> AppBuilder<Sim, Msg, impl Plugins<Sim, Msg>> {
    let (config, bound) = watch();
    app(bound, SimLog::new(&logging(&config)))
}

#[test]
fn log_plugin_preflight() -> Result<(), PreflightReport> {
    let _ = fixture().build()?;
    Ok(())
}

ganzir_test::determinism_test!(log_plugin_is_deterministic, fixture(), SimConfig::default());

fn run(logging: &Installed, sink: LogSink, seed: u64) {
    let (config, bound) = watch();
    let app = app(bound, SimLog::new(logging)).build().expect("preflight");
    let mut witness = LogWitness::for_app(&app, |_| Level::Info, sink);
    let exit = run_with(
        app,
        SimConfig {
            driver: config.driver(),
            seed,
            ..SimConfig::default()
        },
        &config,
        &mut witness,
    );
    assert_eq!(exit.exit, SimExit::Exited(ExitReason::Clean));
}

fn records(capture: &Capture) -> Vec<Value> {
    capture
        .lines()
        .iter()
        .map(|line| serde_json::from_str(line).expect("log line"))
        .collect()
}

fn times(lines: &[Value], name: &str) -> Vec<u64> {
    lines
        .iter()
        .filter(|line| line["name"] == name)
        .map(|line| {
            line.get("msg")
                .and_then(|msg| msg.get("at"))
                .and_then(Value::as_u64)
                .expect("time")
        })
        .collect()
}

#[test]
fn live_levels_refresh_the_adapter_callsite_and_rejected_edits_keep_the_levels() {
    let config = config();
    for seed in 0..6 {
        let logging = logging(&config);
        let (sink, stdout) = logging.capture(Format::Json, None);
        run(&logging, sink, seed);
        let lines = records(&stdout);
        for name in ["live debug probe", "debug field evaluated"] {
            assert_eq!(times(&lines, name), [5, 9], "{name}, seed {seed}");
        }
        let count = |name: &str| lines.iter().filter(|line| line["name"] == name).count();
        assert_eq!(count("ConfigRejected"), 1);
        assert_eq!(count("LiveConfig"), 2);
        assert_eq!(count("LogLevelsApplied"), 2);
        assert_eq!(count("TakesEffectOnRestart"), 1);
    }
}

#[test]
fn live_edits_update_stdout_and_file_independently() {
    let config = config();
    let logging = logging(&config);
    let (sink, stdout, file) = logging.capture_with_file(Format::Json, Format::Json, None);
    run(&logging, sink, 0);
    assert_eq!(times(&records(&stdout), "live debug probe"), [5, 9]);
    assert_eq!(times(&records(&file), "live debug probe"), [1, 13]);
}
