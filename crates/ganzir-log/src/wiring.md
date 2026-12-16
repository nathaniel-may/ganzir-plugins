```no_run
// This example reads app.toml and waits for a process shutdown signal.
use std::path::Path;

use ganzir_config::typed::{TypedLoader, section};
use ganzir_config_live::{ConfigRejected, ConfigWatchDegraded, FileLogic, FileOutcome, LiveConfig, Publish, TakesEffectOnRestart, file_plugin};
use ganzir_config_live_tokio::FileWatcher;
use ganzir_ecosystem_tokio::Tokio;
use ganzir::{App, Out};
use ganzir_log::{Level, Log, LogLevelsApplied, LogWitness, format_from_args};
use ganzir_log_tokio::TokioLog;
use ganzir_run::InstanceId;
use ganzir_tokio::{MultiThread, TokioConfig, run};
use ganzir_signal::SignalOutcome;
use ganzir_signal_tokio::TokioSignal;

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
struct Update(LiveConfig<Log>);

impl Publish<Msg> for Update {
    fn publish(&self, out: &mut Out<Msg, FileLogic<Self>>) {
        out.send(self.0.clone());
    }
}

ganzir_macros::messages! {
    #[derive(serde::Serialize)]
    enum Msg {
        SignalOutcome(SignalOutcome),
        FileOutcome(FileOutcome<Update>),
        LiveConfig(LiveConfig<Log>),
        ConfigRejected(ConfigRejected),
        ConfigWatchDegraded(ConfigWatchDegraded),
        TakesEffectOnRestart(TakesEffectOnRestart),
        LogLevelsApplied(LogLevelsApplied),
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = Path::new("app.toml");
    let startup = TypedLoader::<Tokio, _>::new(section::<Log, _>("log", |section, values| {
        Update(LiveConfig { section, values })
    }))?
    .start(Some(path))?;
    let ((config, log, logging), bound) = startup.assemble(|config| {
        let mut log = config.sections().config.clone();
        if let Some(format) = format_from_args(std::env::args()) {
            log.stdout = format;
        }
        let logging = ganzir_log_tokio::install(&log)?;
        Ok::<_, ganzir_log_tokio::InstallError>((config.clone(), log, logging))
    })?;
    let instance = InstanceId::random()?;
    let app = App::<Tokio, Msg>::builder()
        .add_plugin(ganzir_signal::plugin(TokioSignal))
        .add_plugin(file_plugin(FileWatcher::new(path, bound)))
        .add_plugin(ganzir_log::plugin(TokioLog::new(&logging)))
        .build()?;
    let mut witness = LogWitness::for_app(&app, |_| Level::Info, logging.sink(&log)?);
    let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().build()?;
    let settings = TokioConfig { driver: config.driver() };
    let result = run(MultiThread::try_from(runtime)?, app, settings, &config, instance, &mut witness);
    assert_eq!(result.exit, ganzir::ExitReason::Clean);
    Ok(())
}
```
