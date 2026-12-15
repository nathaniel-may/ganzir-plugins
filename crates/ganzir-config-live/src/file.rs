//! Publishes typed config Facts from one file watcher.

use alloc::borrow::Cow;
use alloc::vec::Vec;
use core::fmt::Debug;
use core::marker::PhantomData;

use ganzir::{
    AdapterFor, Contains, Kind, Logic, LogicDefinition, Message, Messages, Out, Outcome, Started,
    Stopping, Wiring,
};
use ganzir_configurable::FileChanges;

use crate::{
    ConfigCommand, ConfigRejected, ConfigWatchDegraded, ConfigWatchFailure, RejectReason,
    TakesEffectOnRestart,
};

/// Carries a config revision or watch failure from an Adapter to the logic.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize), serde(untagged))]
pub enum FileOutcome<U> {
    /// Typed changes from the last accepted revision or the reason it was rejected.
    Revision(Result<FileChanges<U>, RejectReason>),
    /// A failure that may prevent later edits from reaching the application.
    WatchFailed {
        /// The failure, without filesystem diagnostics.
        reason: ConfigWatchFailure,
    },
}

impl<U: Clone + Debug + Eq + 'static> Message for FileOutcome<U> {
    const NAME: &'static str = "ConfigFileOutcome";
    const KIND: Kind = Kind::Outcome;
    type Paired = Self;
}
impl<U: Clone + Debug + Eq + 'static> Outcome for FileOutcome<U> {}

/// Dispatches each variant of an application's update enum to its typed live Fact.
///
/// # Examples
///
/// Forward the update to the plugin instances that handle its Fact.
///
/// ```
/// use ganzir::Out;
/// use ganzir_config_live::{FileLogic, LiveConfig, Publish};
/// # use ganzir_config_live::{ConfigRejected, ConfigWatchDegraded, FileOutcome, TakesEffectOnRestart};
/// # use ganzir_configurable::{Configurable, LiveConfigurable};
/// # #[derive(Debug)]
/// # struct Mirror;
/// # impl Configurable for Mirror { type Config = (); }
/// # impl LiveConfigurable for Mirror { type Live = bool; }
/// # ganzir_macros::messages! {
/// #     enum Msg {
/// #         Live(LiveConfig<Mirror>),
/// #         File(FileOutcome<Update>),
/// #         Rejected(ConfigRejected),
/// #         WatchDegraded(ConfigWatchDegraded),
/// #         Restart(TakesEffectOnRestart),
/// #     }
/// # }
///
/// #[derive(Clone, Debug, PartialEq, Eq)]
/// enum Update {
///     Mirror(LiveConfig<Mirror>),
/// }
///
/// impl Publish<Msg> for Update {
///     fn publish(&self, out: &mut Out<Msg, FileLogic<Self>>) {
///         match self {
///             Self::Mirror(fact) => out.send(fact.clone()),
///         }
///     }
/// }
///
/// let _update = Update::Mirror(LiveConfig { section: "mirror".into(), values: true });
/// ```
pub trait Publish<M: Messages>: Clone + Debug + Eq + 'static {
    /// Sends the update's typed Fact with the registered section name.
    ///
    /// Carry the full live values supplied by the registration so a
    /// receiver can replace its values after checking the section name.
    fn publish(&self, out: &mut Out<M, FileLogic<Self>>);
}

/// Builds a plugin that publishes config Facts for every registration in the Adapter's bound file.
///
/// Pass the pair to [`AppBuilder::add_plugin`](ganzir::AppBuilder::add_plugin). The
/// Adapter handles [`ConfigCommand`] and reports [`FileOutcome<U>`]
/// while the logic sends the registered Facts.
pub fn file_plugin<U, A>(adapter: A) -> (FileLogic<U>, A)
where
    U: Clone + Debug + Eq + 'static,
    A: AdapterFor<FileLogic<U>>,
{
    (FileLogic::default(), adapter)
}

/// Sends config Facts for revisions and failures reported by one file watcher.
///
/// Use [`file_plugin`] to pair this logic with its Adapter. The plugin
/// processes Outcomes from [`Started`] until [`Stopping`].
#[derive(Debug)]
pub struct FileLogic<U> {
    watching: bool,
    reported_failure: Option<ConfigWatchFailure>,
    rejected: Vec<RejectReason>,
    update: PhantomData<fn() -> U>,
}

impl<U> Default for FileLogic<U> {
    fn default() -> Self {
        Self {
            watching: false,
            reported_failure: None,
            rejected: Vec::new(),
            update: PhantomData,
        }
    }
}

impl<U: Clone + Debug + Eq + 'static> LogicDefinition for FileLogic<U> {
    type Command = ConfigCommand;
    type Outcome = FileOutcome<U>;
    fn name() -> Cow<'static, str> {
        "config".into()
    }
}

impl<M, U> Logic<M> for FileLogic<U>
where
    U: Publish<M>,
    M: Messages
        + Contains<FileOutcome<U>>
        + Contains<ConfigWatchDegraded>
        + Contains<ConfigRejected>
        + Contains<TakesEffectOnRestart>,
{
    fn wire(w: &mut Wiring<Self, M>) {
        w.on(Self::on_started)
            .on(Self::on_stopping)
            .on(Self::on_outcome);
    }
}

impl<U: Clone + Debug + Eq + 'static> FileLogic<U> {
    fn on_started<M: Messages>(&mut self, _: &Started, out: &mut Out<M, Self>) {
        self.watching = true;
        out.command(ConfigCommand::Watch);
    }

    fn on_stopping<M: Messages>(&mut self, _: &Stopping, out: &mut Out<M, Self>) {
        self.watching = false;
        out.command(ConfigCommand::Unwatch);
    }

    fn on_outcome<M>(&mut self, outcome: &FileOutcome<U>, out: &mut Out<M, Self>)
    where
        U: Publish<M>,
        M: Messages
            + Contains<ConfigRejected>
            + Contains<ConfigWatchDegraded>
            + Contains<TakesEffectOnRestart>,
    {
        if !self.watching {
            return;
        }
        match outcome {
            FileOutcome::WatchFailed { reason } => {
                let should_report = match self.reported_failure {
                    None => true,
                    Some(previous) => !ends_reloading(previous) && ends_reloading(*reason),
                };
                if should_report {
                    self.reported_failure = Some(*reason);
                    out.send(ConfigWatchDegraded { reason: *reason });
                }
            }
            FileOutcome::Revision(result) => self.publish_revision(result, out),
        }
    }

    fn publish_revision<M>(
        &mut self,
        result: &Result<FileChanges<U>, RejectReason>,
        out: &mut Out<M, Self>,
    ) where
        U: Publish<M>,
        M: Messages + Contains<ConfigRejected> + Contains<TakesEffectOnRestart>,
    {
        match result {
            Ok(changes) => {
                self.rejected.clear();
                for update in &changes.live {
                    update.publish(out);
                }
                for (section, key) in &changes.restart {
                    out.send(TakesEffectOnRestart {
                        section: section.clone(),
                        key: key.clone(),
                    });
                }
            }
            Err(reason) if !self.rejected.contains(reason) => {
                self.rejected.push(reason.clone());
                out.send(ConfigRejected {
                    reason: reason.clone(),
                });
            }
            Err(_) => {}
        }
    }
}

fn ends_reloading(reason: ConfigWatchFailure) -> bool {
    matches!(
        reason,
        ConfigWatchFailure::ReloadThreadStartFailed | ConfigWatchFailure::ReloadPanicked
    )
}

#[cfg(test)]
#[allow(clippy::expect_used, reason = "tests")]
mod tests {
    use ganzir_test::deliver;

    use super::*;

    ganzir_macros::messages! {
        enum Msg {
            FileOutcome(FileOutcome<()>),
            ConfigRejected(ConfigRejected),
            ConfigWatchDegraded(ConfigWatchDegraded),
            TakesEffectOnRestart(TakesEffectOnRestart),
        }
    }

    impl Publish<Msg> for () {
        fn publish(&self, _: &mut Out<Msg, FileLogic<Self>>) {}
    }

    fn reported(
        logic: &mut FileLogic<()>,
        result: Result<FileChanges<()>, RejectReason>,
    ) -> Vec<Msg> {
        deliver(logic, Msg::FileOutcome(FileOutcome::Revision(result)))
            .expect("wired")
            .sent()
            .cloned()
            .collect()
    }

    #[test]
    fn watches_only_between_started_and_stopping() {
        let mut logic = FileLogic::default();
        let bad = RejectReason::Unreadable;
        assert!(reported(&mut logic, Err(bad.clone())).is_empty());
        let started = deliver(&mut logic, Msg::Started(Started)).expect("wired");
        assert_eq!(started.commands(), [ConfigCommand::Watch]);
        assert_eq!(started.placed().count(), 0);
        assert_eq!(
            reported(&mut logic, Err(bad.clone())),
            [Msg::ConfigRejected(ConfigRejected {
                reason: bad.clone()
            })]
        );
        let stopping = deliver(&mut logic, Msg::Stopping(Stopping)).expect("wired");
        assert_eq!(stopping.commands(), [ConfigCommand::Unwatch]);
        assert!(
            reported(
                &mut logic,
                Err(RejectReason::UnknownSection {
                    section: crate::SectionName::from_table_key("driver"),
                })
            )
            .is_empty()
        );
        let mut changes = FileChanges::empty();
        changes.restart.push(("log".into(), "file".into()));
        assert!(reported(&mut logic, Ok(changes)).is_empty());
    }

    #[test]
    fn watch_failures_are_reported_once_per_severity_while_watching() {
        let mut logic = FileLogic::default();
        let failure = |reason| Msg::FileOutcome(FileOutcome::WatchFailed { reason });

        let early =
            deliver(&mut logic, failure(ConfigWatchFailure::WatchStartFailed)).expect("wired");
        assert_eq!(early.sent().count(), 0);

        deliver(&mut logic, Msg::Started(Started)).expect("wired");
        let first = deliver(&mut logic, failure(ConfigWatchFailure::WatchError)).expect("wired");
        assert!(
            first
                .sent()
                .eq([&Msg::ConfigWatchDegraded(ConfigWatchDegraded {
                    reason: ConfigWatchFailure::WatchError,
                })])
        );
        assert!(reported(&mut logic, Ok(FileChanges::empty())).is_empty());
        let repeated =
            deliver(&mut logic, failure(ConfigWatchFailure::WatchStartFailed)).expect("wired");
        assert_eq!(repeated.sent().count(), 0);

        let terminal =
            deliver(&mut logic, failure(ConfigWatchFailure::ReloadPanicked)).expect("wired");
        assert!(
            terminal
                .sent()
                .eq([&Msg::ConfigWatchDegraded(ConfigWatchDegraded {
                    reason: ConfigWatchFailure::ReloadPanicked,
                })])
        );
        for reason in [
            ConfigWatchFailure::WatchError,
            ConfigWatchFailure::ReloadPanicked,
        ] {
            let later = deliver(&mut logic, failure(reason)).expect("wired");
            assert_eq!(later.sent().count(), 0);
        }

        let mut logic = FileLogic::default();
        deliver(&mut logic, Msg::Started(Started)).expect("wired");
        deliver(&mut logic, Msg::Stopping(Stopping)).expect("wired");
        let late = deliver(&mut logic, failure(ConfigWatchFailure::WatchError)).expect("wired");
        assert_eq!(late.sent().count(), 0);
    }

    #[test]
    fn each_reason_is_reported_once_until_a_revision_loads() {
        let mut logic = FileLogic::default();
        deliver(&mut logic, Msg::Started(Started)).expect("wired");
        let unreadable = RejectReason::Unreadable;
        let parse = RejectReason::Parse {
            line: None,
            column: None,
        };
        for reason in [&unreadable, &parse] {
            assert_eq!(
                reported(&mut logic, Err(reason.clone())),
                [Msg::ConfigRejected(ConfigRejected {
                    reason: reason.clone()
                })]
            );
        }
        assert!(reported(&mut logic, Err(unreadable.clone())).is_empty());
        assert!(reported(&mut logic, Ok(FileChanges::empty())).is_empty());
        assert_eq!(
            reported(&mut logic, Err(unreadable.clone())),
            [Msg::ConfigRejected(ConfigRejected { reason: unreadable })]
        );
    }
}
