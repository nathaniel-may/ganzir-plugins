//! Runs the config plugin with a scripted malformed file revision.
#![deny(dead_code)]

use core::convert::Infallible;
use std::borrow::Cow;

use ganzir::{
    App, AppBuilder, Logic, LogicDefinition, Out, Plugins, PreflightReport, ShutdownRequested,
    Wiring,
};
use ganzir_config::{
    config_section,
    typed::{TypedLoader, restart_only},
};
use ganzir_config_live::{
    ConfigRejected, ConfigWatchDegraded, ConfigWatchFailure, FileLogic, FileOutcome, Publish,
    TakesEffectOnRestart,
};
use ganzir_config_live_sim::SimFile;
use ganzir_ecosystem_sim::{Sim, VirtualTime};
use ganzir_sim::{Recorder, SimConfig};

ganzir_macros::messages! {
    enum Msg {
        ConfigRejected(ConfigRejected),
        ConfigWatchDegraded(ConfigWatchDegraded),
        FileOutcome(FileOutcome<()>),
        TakesEffectOnRestart(TakesEffectOnRestart),
    }
}

impl Publish<Msg> for () {
    fn publish(&self, _: &mut Out<Msg, FileLogic<Self>>) {}
}

struct Settings;
config_section! {
    plugin Settings;
    restart struct StartupConfig {}
}

struct StopOnRejection;

impl LogicDefinition for StopOnRejection {
    type Command = Infallible;
    type Outcome = Infallible;

    fn name() -> Cow<'static, str> {
        "stop-on-rejection".into()
    }
}

impl Logic<Msg> for StopOnRejection {
    fn wire(wiring: &mut Wiring<Self, Msg>) {
        wiring.on(
            |_: &mut Self, _: &ConfigRejected, out: &mut Out<Msg, Self>| {
                out.send(ShutdownRequested);
            },
        );
    }
}

fn application() -> AppBuilder<Sim, Msg, impl Plugins<Sim, Msg>> {
    let startup = TypedLoader::new(restart_only::<Settings, ()>("settings"))
        .expect("unique section")
        .start(None)
        .expect("default driver");
    let ((), file) = startup
        .assemble(|_| Ok::<_, Infallible>(()))
        .expect("infallible assembly");
    let edits = [(VirtualTime(1_000), Some("[".into()))];
    App::builder()
        .add_plugin(ganzir_config_live::file_plugin(SimFile::new(file, edits)))
        .add_plugin(StopOnRejection)
}

#[test]
fn live_config_passes_preflight() -> Result<(), PreflightReport> {
    let _ = application().build()?;
    Ok(())
}

ganzir_test::determinism_test!(
    rejected_config_edit_is_deterministic,
    application(),
    SimConfig::default()
);

#[test]
fn each_scripted_failure_reaches_the_application() {
    for reason in [
        ConfigWatchFailure::WatchStartFailed,
        ConfigWatchFailure::ReloadThreadStartFailed,
        ConfigWatchFailure::WatchError,
        ConfigWatchFailure::ReloadPanicked,
    ] {
        let startup = TypedLoader::new(restart_only::<Settings, ()>("settings"))
            .expect("unique section")
            .start(None)
            .expect("default settings");
        let ((), file) = startup
            .assemble(|_| Ok::<_, Infallible>(()))
            .expect("infallible assembly");
        let edits = [
            (VirtualTime(500), Some("[settings]".into())),
            (VirtualTime(1_500), Some("[".into())),
        ];
        let adapter = SimFile::new(file, edits).with_watch_failure(VirtualTime(1_000), reason);
        let app = App::<Sim, Msg, _>::builder()
            .add_plugin(ganzir_config_live::file_plugin(adapter))
            .build()
            .expect("preflight");
        let mut trace = Recorder::new();
        let config = SimConfig {
            start: VirtualTime(1_250),
            shutdown_at: Some(VirtualTime(2_000)),
            ..SimConfig::default()
        };
        let result = ganzir_sim::run(app, config, &mut trace);
        assert_eq!(
            result.exit,
            ganzir_sim::SimExit::Exited(ganzir::ExitReason::Clean)
        );
        let mut outcomes = trace.delivered().filter_map(|event| match &event.msg {
            Msg::FileOutcome(outcome) => Some(outcome),
            _ => None,
        });
        assert!(matches!(
            outcomes.next(),
            Some(FileOutcome::Revision(Ok(_)))
        ));
        assert_eq!(outcomes.next(), Some(&FileOutcome::WatchFailed { reason }));

        let facts: Vec<_> = trace
            .delivered()
            .filter_map(|event| match &event.msg {
                Msg::ConfigWatchDegraded(fact) => Some(fact.reason),
                _ => None,
            })
            .collect();
        assert_eq!(facts, [reason]);
        assert_eq!(
            trace
                .delivered()
                .any(|event| matches!(event.msg, Msg::ConfigRejected(_))),
            reason == ConfigWatchFailure::WatchError,
        );
    }
}
