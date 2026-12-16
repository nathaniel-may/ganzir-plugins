#![deny(dead_code)]

#[path = "../../ganzir-log/tests/common/no_rust.rs"]
mod no_rust;

use std::borrow::Cow;
use std::convert::Infallible;

use ganzir::{
    Adapter, Answer, App, ExitReason, Logic, LogicDefinition, Out, RequestId, Started, Wiring,
};
use ganzir_config::{
    config_section,
    typed::{TypedLoader, section},
};
use ganzir_config_live::{
    ConfigRejected, ConfigWatchDegraded, FileLogic, FileOutcome, LiveConfig, Publish,
    TakesEffectOnRestart, file_plugin,
};
use ganzir_config_live_sim::SimFile;
use ganzir_ecosystem_sim::{Sim, SimCx, VirtualTime};
use ganzir_log::{Format, Level, LogLevel, LogLevels, LogWitness};
use ganzir_log_sim::{Capture, Installed};
use ganzir_run::InstanceId;
use ganzir_signal::SignalOutcome;
use ganzir_sim::{SimConfig, SimExit, run_with};
use ganzir_time::{TimeIs, TimeOutcome, TimerFired, TimerRequested, When};
use serde::Serialize;
use serde_json::Value;

ganzir_macros::messages! {
    #[derive(Serialize)]
    enum Msg {
        TimeIs(TimeIs),
        TimerRequested(TimerRequested),
        TimerFired(TimerFired),
        TimeOutcome(TimeOutcome),
        SignalOutcome(SignalOutcome),
        LiveConfig(LiveConfig<Requester>),
        FileOutcome(FileOutcome<Update>),
        ConfigRejected(ConfigRejected),
        ConfigWatchDegraded(ConfigWatchDegraded),
        TakesEffectOnRestart(TakesEffectOnRestart),
        ProbeDone(ProbeDone),
    }
}

struct Requester;

config_section! {
    plugin Requester;
    restart struct Config {}
    #[derive(Serialize)]
    live struct Live {
        count: u64 => "count" default = u64::default,
    }
}
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
struct Update(LiveConfig<Requester>);

impl Publish<Msg> for Update {
    fn publish(&self, out: &mut Out<Msg, FileLogic<Self>>) {
        out.send(self.0.clone());
    }
}

impl LogicDefinition for Requester {
    type Command = Infallible;
    type Outcome = Infallible;
    fn name() -> Cow<'static, str> {
        "requester".into()
    }
}
impl Logic<Msg> for Requester {
    fn wire(w: &mut Wiring<Self, Msg>) {
        w.on(Self::on_started).on(Self::on_answer);
    }
}
impl Requester {
    fn on_started(&mut self, _: &Started, out: &mut Out<Msg, Self>) {
        let _ = out.request(TimerRequested {
            when: When::After(5),
        });
        let cancel = out.request(TimerRequested {
            when: When::After(20),
        });
        out.cancel(cancel);
    }

    fn on_answer(
        &mut self,
        _: Answer<'_, TimerRequested>,
        _: RequestId<TimerRequested>,
        _: &mut Out<Msg, Self>,
    ) {
    }
}

#[derive(Debug, Serialize)]
struct ProbeCommand;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
struct ProbeDone;
ganzir_macros::outcome!(ProbeDone);

struct Probe;

impl LogicDefinition for Probe {
    type Command = ProbeCommand;
    type Outcome = ProbeDone;
    fn name() -> Cow<'static, str> {
        "probe".into()
    }
}
impl Logic<Msg> for Probe {
    fn wire(w: &mut Wiring<Self, Msg>) {
        w.on(Self::on_started).on(Self::on_done);
    }
}
impl Probe {
    fn on_started(&mut self, _: &Started, out: &mut Out<Msg, Self>) {
        out.command(ProbeCommand);
    }

    fn on_done(&mut self, _: &ProbeDone, _: &mut Out<Msg, Self>) {}
}

struct SimProbe(&'static str);

impl Adapter for SimProbe {
    type Ecosystem = Sim;
    type Command = ProbeCommand;
    type Outcome = ProbeDone;
    fn execute(&mut self, _: ProbeCommand, cx: &mut SimCx<ProbeDone>) {
        tracing::debug!(target: "probe_adapter", "optional adapter detail");
        tracing::info!(
            target: "probe_adapter",
            marker = self.0,
            elapsed = 7_u64,
            display = %self.0,
            debug = ?Some(7),
            unit = ?None::<u8>,
            "adapter probe"
        );
        cx.submit_now(ProbeDone);
    }
}

fn run(
    logging: &Installed,
    seed: u64,
    format: Format,
    marker: &'static str,
) -> (LogWitness<Msg, ganzir_log_sim::LogSink>, Capture) {
    let startup =
        TypedLoader::<Sim, _>::new(section::<Requester, _>("requester", |section, values| {
            Update(LiveConfig { section, values })
        }))
        .expect("registration")
        .start(None)
        .expect("config");
    let (config, bound) = startup
        .assemble(|snapshot| Ok::<_, Infallible>(snapshot.clone()))
        .expect("assemble");
    let watcher = SimFile::new(
        bound,
        [(VirtualTime(2), Some("[requester]\ncount = 3\n".into()))],
    );
    let app = App::<Sim, Msg>::builder()
        .add_plugin(ganzir_time::plugin(ganzir_time_sim::SimTime))
        .add_plugin(ganzir_signal::plugin(ganzir_signal_sim::SimSignal::at(
            VirtualTime(30),
        )))
        .add_plugin(file_plugin(watcher))
        .add_plugin(Requester)
        .add_plugin((Probe, SimProbe(marker)))
        .add_plugin((Probe, SimProbe(marker)))
        .build()
        .expect("preflight");
    let (sink, capture) = logging.capture(format, None);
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
    (witness, capture)
}

fn json_lines(capture: &Capture) -> Vec<Value> {
    capture
        .lines()
        .iter()
        .map(|line| serde_json::from_str(line).expect("JSON log line"))
        .collect()
}

#[test]
fn real_app_snapshots_both_formats() {
    let logging = ganzir_log_sim::install(debug_levels(), Format::Text, None);
    for (format, snapshot) in [
        (Format::Text, include_str!("snapshots/app.txt")),
        (Format::Json, include_str!("snapshots/app.jsonl")),
    ] {
        let (_, capture) = run(&logging, 7, format, "alpha");
        let lines = capture.lines();
        for line in &lines {
            match format {
                Format::Text => assert_eq!(
                    no_rust::violation_outside_quoted_strings(line),
                    None,
                    "{line}"
                ),
                Format::Json => assert_eq!(
                    no_rust::violation(line, &["Some(7)".into(), "None".into()]),
                    None,
                    "{line}"
                ),
            }
        }
        if format == Format::Text {
            let debug = lines
                .iter()
                .find(|line| line.contains("debug="))
                .expect("adapter line");
            assert!(debug.contains(" debug=\"Some(7)\" "), "{debug}");
            assert!(debug.ends_with(" unit=\"None\""), "{debug}");
            assert_eq!(
                no_rust::violation_outside_quoted_strings(&debug.replace("\"Some(7)\"", "Some(7)")),
                Some("Some("),
            );
        }
        let actual = lines.join("\n") + "\n";
        assert_eq!(actual, snapshot, "{actual}");
    }
}

#[test]
fn routes_and_causes_hold_under_the_exploring_scheduler() {
    let logging = ganzir_log_sim::install(debug_levels(), Format::Json, None);
    for seed in 0..6 {
        let (_, one) = run(&logging, seed, Format::Json, "alpha");
        let (_, two) = run(&logging, seed, Format::Json, "alpha");
        assert_eq!(one.lines(), two.lines());
        let lines = json_lines(&one);
        let find = |name| lines.iter().find(|line| line["name"] == name).expect(name);
        let response = find("TimerFired");
        let id = &response["rid"];
        let request = lines
            .iter()
            .find(|line| line["kind"] == "request" && &line["rid"] == id)
            .expect("Request");
        let command = lines
            .iter()
            .find(|line| line["kind"] == "command" && &line["rid"] == id)
            .expect("Command");
        let outcome = lines
            .iter()
            .find(|line| line["kind"] == "outcome" && &line["rid"] == id)
            .expect("Outcome");
        assert_eq!(request["plugin"], "3:requester");
        assert_eq!(response["plugin"], request["plugin"]);
        assert_eq!(command["cause"], request["seq"]);
        assert_eq!(command["plugin"], "0:time");
        assert_eq!(command["plugin"], outcome["plugin"]);
        assert!(response["took_ms"].as_u64().is_some_and(|ms| ms > 0));
        let cancel = find("Cancel");
        let cancelled = lines
            .iter()
            .find(|line| line["kind"] == "response" && line["name"] == "Cancellation")
            .expect("Cancellation");
        assert_eq!(cancel["rid"], cancelled["rid"]);
        assert_eq!(cancel["msg"]["request"], "TimerRequested");
        assert_eq!(cancelled["msg"]["request"], "TimerRequested");
        assert!(cancelled["took_ms"].as_u64().is_some_and(|ms| ms > 0));
        let late = lines
            .iter()
            .find(|line| line["kind"] == "late")
            .expect("Late answer");
        assert_eq!(late["rid"], cancelled["rid"]);
        assert!(late.get("took_ms").is_none());
        assert!(find("Started").get("plugin").is_none());
        let started = &find("Started")["seq"];
        for plugin in ["4:probe", "5:probe"] {
            let command = lines
                .iter()
                .find(|line| line["kind"] == "command" && line["plugin"] == plugin)
                .expect("probe Command");
            assert_eq!(&command["cause"], started);
        }
    }
}

#[test]
fn instances_keep_their_own_events_and_share_the_levels() {
    let logging = ganzir_log_sim::install(LogLevels::default(), Format::Json, None);
    tracing::info!("before starting");
    let (_a, a) = run(&logging, 7, Format::Json, "alpha");
    let (_b, b) = run(&logging, 10, Format::Json, "beta");
    let default = json_lines(logging.default_capture());
    assert_eq!(default.len(), 1);
    assert_eq!(default[0]["name"], "before starting");
    assert!(default[0].get("instance").is_none());
    assert!(default[0].get("plugin").is_none());
    for (seed, capture, marker) in [(7, a, "alpha"), (10, b, "beta")] {
        let lines = json_lines(&capture);
        let mut plugins = Vec::new();
        for line in lines {
            assert_eq!(line["instance"], InstanceId::from_seed(seed).to_string());
            assert_eq!(line["level"], "info");
            if line["name"] == "adapter probe" {
                assert_eq!(line["msg"]["marker"], marker);
                plugins.push(line["plugin"].as_str().expect("plugin label").to_owned());
            }
        }
        plugins.sort();
        assert_eq!(plugins, ["4:probe", "5:probe"]);
    }
}

fn debug_levels() -> LogLevels {
    LogLevels {
        level: LogLevel::Debug,
        ..LogLevels::default()
    }
}
