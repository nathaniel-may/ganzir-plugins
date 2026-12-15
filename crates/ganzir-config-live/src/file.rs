//! Broadcasts typed updates from a single watcher after the whole file is accepted.

use alloc::borrow::Cow;
use alloc::vec::Vec;
use core::fmt::Debug;
use core::marker::PhantomData;

use ganzir::{
    AdapterFor, Contains, Kind, Logic, LogicDefinition, Message, Messages, Out, Outcome, Started,
    Stopping, Wiring,
};
use ganzir_configurable::FileChanges;

use crate::{ConfigCommand, ConfigRejected, RejectReason, TakesEffectOnRestart};

/// Carries an Adapter's reload result to the config plugin.
///
/// When the plugin is watching, an accepted revision clears rejection
/// suppression and publishes its changes. A rejected revision can yield
/// [`ConfigRejected`] without changing the effective config.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct FileOutcome<U>(
    /// Typed changes from the last accepted revision or the reason this edit was rejected.
    pub Result<FileChanges<U>, RejectReason>,
);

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
/// # use ganzir_config_live::{ConfigRejected, FileOutcome, TakesEffectOnRestart};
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

/// Sends config Facts for revisions reported by one file watcher.
///
/// Use [`file_plugin`] to pair this logic with its Adapter. The plugin
/// processes Outcomes from [`Started`] until [`Stopping`].
#[derive(Debug)]
pub struct FileLogic<U> {
    watching: bool,
    rejected: Vec<RejectReason>,
    update: PhantomData<fn() -> U>,
}

impl<U> Default for FileLogic<U> {
    fn default() -> Self {
        Self {
            watching: false,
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
        + Contains<ConfigRejected>
        + Contains<TakesEffectOnRestart>,
{
    fn wire(w: &mut Wiring<Self, M>) {
        w.on(Self::on_started)
            .on(Self::on_stopping)
            .on(Self::on_edit);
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

    fn on_edit<M>(&mut self, edit: &FileOutcome<U>, out: &mut Out<M, Self>)
    where
        U: Publish<M>,
        M: Messages + Contains<ConfigRejected> + Contains<TakesEffectOnRestart>,
    {
        if !self.watching {
            return;
        }
        match &edit.0 {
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

#[cfg(test)]
#[allow(clippy::expect_used, reason = "tests")]
mod tests {
    use ganzir_test::deliver;

    use super::*;

    ganzir_macros::messages! {
        enum Msg {
            FileOutcome(FileOutcome<()>),
            ConfigRejected(ConfigRejected),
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
        deliver(logic, Msg::FileOutcome(FileOutcome(result)))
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
