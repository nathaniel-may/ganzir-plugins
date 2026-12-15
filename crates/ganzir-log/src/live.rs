//! Translate live config Facts into Commands for the log adapter.

use alloc::{borrow::Cow, string::String};

use ganzir::{AdapterFor, Contains, Logic, LogicDefinition, Messages, Out, Wiring};
use ganzir_config_live::LiveConfig;

use crate::LogLevels;

/// Sends new severity thresholds to the log adapter when its config section changes.
///
/// Add the plugin with [`plugin`] for the default section or with
/// [`Log::new`] and an adapter for a named section. Include
/// [`LiveConfig<Log>`](LiveConfig) and [`LogLevelsApplied`] in the application's Message
/// enum. The adapter receives a [`LogLevels`] Command for a matching Fact.
pub struct Log {
    section: String,
}

/// Pairs the live level plugin for the `log` config section with its adapter.
///
/// Pass the pair to [`AppBuilder::add_plugin`](ganzir::AppBuilder::add_plugin).
///
/// # Examples
///
/// ```
/// use ganzir::App;
/// # use ganzir_config_live::LiveConfig;
/// use ganzir_log::{Format, LogLevels};
/// use ganzir_log_sim::SimLog;
/// # ganzir_macros::messages! {
/// #     enum Msg {
/// #         LiveConfig(LiveConfig<ganzir_log::Log>),
/// #         LogLevelsApplied(ganzir_log::LogLevelsApplied),
/// #     }
/// # }
///
/// let logging = ganzir_log_sim::install(LogLevels::default(), Format::Text, None);
/// let app = App::<_, Msg>::builder().add_plugin(ganzir_log::plugin(SimLog::new(&logging)));
/// ```
pub fn plugin<A: AdapterFor<Log>>(adapter: A) -> (Log, A) {
    (Log::new(Log::name().into_owned()), adapter)
}

impl Log {
    /// Binds the named config section that supplies this plugin's live levels.
    ///
    /// Use the same section name as the config loader. When the loader uses
    /// the plugin name from [`AppBuilder::add_plugin_as`](ganzir::AppBuilder::add_plugin_as),
    /// pass that name here.
    ///
    /// # Panics
    ///
    /// Propagates a panic from the supplied section name's conversion.
    pub fn new(section: impl Into<String>) -> Self {
        Self {
            section: section.into(),
        }
    }

    fn on_config<M: Messages>(&mut self, config: &LiveConfig<Self>, out: &mut Out<M, Self>) {
        if let Some(levels) = config.values_for(&self.section) {
            out.command(*levels);
        }
    }

    fn on_applied<M: Messages>(&mut self, _: &LogLevelsApplied, _: &mut Out<M, Self>) {}
}

impl LogicDefinition for Log {
    type Command = LogLevels;
    type Outcome = LogLevelsApplied;

    fn name() -> Cow<'static, str> {
        "log".into()
    }
}

impl<M> Logic<M> for Log
where
    M: Messages + Contains<LiveConfig<Self>> + Contains<LogLevelsApplied>,
{
    fn wire(w: &mut Wiring<Self, M>) {
        w.on(Self::on_config).on(Self::on_applied);
    }
}

/// Outcome confirming the log adapter applied both severity thresholds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub struct LogLevelsApplied;

ganzir_macros::outcome!(LogLevelsApplied);

// Exercise section binding one delivery at a time.
#[cfg(test)]
#[allow(clippy::expect_used, reason = "tests")]
mod tests {
    use ganzir_config_live::LiveConfig;

    use super::*;
    use crate::{LogLevel, LogLevels};

    ganzir_macros::messages! {
        enum Msg {
            LiveConfig(LiveConfig<Log>),
            LogLevelsApplied(LogLevelsApplied),
        }
    }

    const QUIET: LogLevels = LogLevels {
        level: LogLevel::Error,
        file_level: LogLevel::Warn,
    };

    fn levels_in(section: &str) -> Msg {
        Msg::LiveConfig(LiveConfig {
            section: section.into(),
            values: QUIET,
        })
    }

    #[test]
    fn it_applies_live_levels_for_its_own_section() {
        let out = ganzir_test::deliver(&mut Log::new("log"), levels_in("log")).expect("wired");
        assert_eq!(out.commands(), [QUIET]);
    }

    #[test]
    fn it_ignores_live_levels_for_another_section() {
        let out =
            ganzir_test::deliver(&mut Log::new("log"), levels_in("log-audit")).expect("wired");
        assert!(out.commands().is_empty());
    }
}
