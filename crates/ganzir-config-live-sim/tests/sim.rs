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
use ganzir_config_live::{ConfigRejected, FileLogic, FileOutcome, Publish, TakesEffectOnRestart};
use ganzir_config_live_sim::SimFile;
use ganzir_ecosystem_sim::{Sim, VirtualTime};
use ganzir_sim::SimConfig;

ganzir_macros::messages! {
    enum Msg {
        ConfigRejected(ConfigRejected),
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
