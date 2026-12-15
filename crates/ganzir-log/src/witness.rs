//! Attribute Messages and Commands to their instance and plugin.

use alloc::collections::BTreeMap;
use alloc::string::ToString;
use alloc::vec::Vec;
use core::any::{Any, TypeId};
use core::fmt::Debug;

use ganzir::{
    Adapted, App, Cancel, Canceled, Cancellation, ChoicePoint, Cons, Contains, Envelope, Message,
    Messages, Nil, PluginId, Roster, Route, Start, Witness,
};
use ganzir_run::{InstanceId, RunStart, RunWitness};
use serde::Serialize;

use crate::{Error, Head, Kind, Level, Name, Payload, PluginRef, Value};

/// Supplies a clock and receives log records for a [`LogWitness`].
///
/// Implement this trait to write records to a custom destination. A
/// Witness can test the severity before building the payload. A sink may
/// apply stricter thresholds to individual destinations in [`Self::write`].
pub trait Sink {
    /// Returns whether the Witness should prepare records of this severity.
    fn enabled(&self, level: Level) -> bool;
    /// Reads the timestamp in Unix milliseconds.
    ///
    /// The Witness also uses readings to measure how long Requests stay open.
    fn now_ms(&self) -> u64;
    /// Associates this sink with an instance and its roster of plugin positions and names.
    ///
    /// A sink that routes adapter events can use this association to send
    /// them to the same destination as the Witness records.
    fn register(&mut self, instance: InstanceId, roster: &[(usize, &str)]);
    /// Removes the association made by [`Self::register`].
    fn deregister(&mut self);
    /// Receives the record metadata and payload for one log record.
    ///
    /// Use [`crate::render`] for the log formats and keep a separate
    /// [`DigestOver`](crate::DigestOver) for each output that uses digesting.
    fn write(&mut self, head: &Head<'_>, payload: &Payload);
}

type Render = fn(&dyn Any) -> Result<Payload, Error>;
// The private constructor keeps the sealed method out of downstream code.
pub struct Registry(BTreeMap<TypeId, Render>);

/// A plugin list whose every adapted plugin has a serializable Command.
///
/// This trait is sealed. Ganzir supplies the implementations for plugin
/// lists composed through [`AppBuilder`](ganzir::AppBuilder).
///
/// # Examples
///
/// Code outside this crate cannot invoke Command registration through the bound.
///
/// ```compile_fail,E0308
/// use ganzir_log::AllCommandsSerialize;
/// use std::collections::BTreeMap;
///
/// fn register_commands<P: AllCommandsSerialize>() {
///     P::register(&mut BTreeMap::new());
/// }
/// ```
#[diagnostic::on_unimplemented(
    message = "the log Witness requires every adapted plugin's Command to implement `serde::Serialize`",
    label = "this plugin list contains a Command that the log Witness cannot serialize",
    note = "derive or implement `serde::Serialize` for every adapted plugin's Command; an opaque plugin list must also name `+ AllCommandsSerialize`"
)]
pub trait AllCommandsSerialize: sealed::Register {}

impl AllCommandsSerialize for Nil {}
#[diagnostic::do_not_recommend]
impl<X, C, T: AllCommandsSerialize> AllCommandsSerialize for Cons<X, (), C, T> {}
#[diagnostic::do_not_recommend]
impl<X, A, C: Serialize + Any, T: AllCommandsSerialize> AllCommandsSerialize
    for Cons<X, Adapted<A>, C, T>
{
}

mod sealed {
    // Register is reachable only as the sealed bound on AllCommandsSerialize.
    use super::*;

    pub trait Register {
        fn register(registry: &mut Registry);
    }

    impl Register for Nil {
        fn register(_: &mut Registry) {}
    }

    impl<X, C, T: AllCommandsSerialize> Register for Cons<X, (), C, T> {
        fn register(registry: &mut Registry) {
            T::register(registry);
        }
    }

    impl<X, A, C: Serialize + Any, T: AllCommandsSerialize> Register for Cons<X, Adapted<A>, C, T> {
        fn register(registry: &mut Registry) {
            registry.0.insert(TypeId::of::<C>(), |cmd| {
                let cmd = cmd
                    .downcast_ref::<C>()
                    .ok_or_else(|| Error::Serialize("Command type mismatch".into()))?;
                Payload::from_serialize(cmd)
            });
            T::register(registry);
        }
    }
}

/// Sends an instance's Message deliveries and Commands to a [`Sink`].
///
/// Construct one with [`Self::for_app`] and pass it to the runtime as its
/// [`RunWitness`]. At instance start it registers the sink and offers the
/// run and roster records at info. It deregisters the sink on drop or when
/// it starts another instance.
///
/// When a selected Message or Command cannot be serialized, the Witness
/// offers a `serialization error` record at error severity if enabled.
/// Panics from the sink, the message level function or a serializer
/// propagate through the runtime's calls to the Witness.
pub struct LogWitness<M, S: Sink> {
    levels: fn(&M) -> Level,
    sink: S,
    registry: Registry,
    roster: Option<Roster>,
    instance: Option<InstanceId>,
    last_delivery: Option<u64>,
    requests: BTreeMap<u64, u64>,
}

impl<M: Messages + Serialize, S: Sink> LogWitness<M, S> {
    /// Prepares a Witness for the application's Message and Command types.
    ///
    /// Use the same plugin composition when running the Witness. The
    /// Message type and every adapted plugin's Command must implement
    /// [`Serialize`]. The `levels` function assigns Message severity and runs
    /// on each delivery. Commands use [`Level::Debug`].
    ///
    /// # Examples
    ///
    /// Capture the startup records of a simulation.
    ///
    /// ```
    /// use ganzir::App;
    /// use ganzir_ecosystem_sim::{Sim, VirtualTime};
    /// use ganzir_log::{Format, Level, LogLevels, LogWitness};
    /// use ganzir_sim::{SimConfig, run_with};
    /// # ganzir_macros::messages! {
    /// #     #[derive(serde::Serialize)]
    /// #     enum Msg {}
    /// # }
    ///
    /// let logging = ganzir_log_sim::install(LogLevels::default(), Format::Text, None);
    /// let (sink, capture) = logging.capture(Format::Text, None);
    /// let app = App::<Sim, Msg>::builder().build()?;
    /// let mut witness = LogWitness::for_app(&app, |_| Level::Info, sink);
    /// let config = SimConfig { shutdown_at: Some(VirtualTime(1)), ..SimConfig::default() };
    /// run_with(app, config, &(), &mut witness);
    /// assert!(capture.lines().iter().any(|line| line.contains("log-format=")));
    /// # Ok::<(), ganzir::PreflightReport>(())
    /// ```
    ///
    /// On Tokio, load the bootstrap config before composing the application.
    /// The same log configuration supplies startup output and live levels.
    ///
    #[doc = include_str!("wiring.md")]
    ///
    /// An adapted Command without [`Serialize`] fails at this constructor.
    ///
    /// ```compile_fail,E0277
    /// # use std::borrow::Cow;
    /// # use ganzir_ecosystem_sim::{Sim, SimCx};
    /// # use ganzir::{Adapter, App, Logic, LogicDefinition, Out, Wiring};
    /// # use ganzir_log::{Head, Level, LogWitness, Payload, Sink};
    /// # use ganzir_run::InstanceId;
    /// # struct Discard;
    /// # impl Sink for Discard {
    /// #     fn enabled(&self, _: Level) -> bool { true }
    /// #     fn now_ms(&self) -> u64 { 0 }
    /// #     fn register(&mut self, _: InstanceId, _: &[(usize, &str)]) {}
    /// #     fn deregister(&mut self) {}
    /// #     fn write(&mut self, _: &Head<'_>, _: &Payload) {}
    /// # }
    /// # #[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
    /// # pub struct Done;
    /// # ganzir_macros::outcome!(Done);
    /// # ganzir_macros::messages! {
    /// #     #[derive(serde::Serialize)]
    /// #     pub enum Msg { Done(Done) }
    /// # }
    /// # struct Clock;
    /// # impl LogicDefinition for Clock {
    /// #     type Command = Opaque;
    /// #     type Outcome = Done;
    /// #     fn name() -> Cow<'static, str> { "clock".into() }
    /// # }
    /// # impl Logic<Msg> for Clock {
    /// #     fn wire(w: &mut Wiring<Self, Msg>) {
    /// #         w.on(|_: &mut Self, _: &Done, _: &mut Out<Msg, Self>| {});
    /// #     }
    /// # }
    /// # struct SimClock;
    /// # impl Adapter for SimClock {
    /// #     type Ecosystem = Sim;
    /// #     type Command = Opaque;
    /// #     type Outcome = Done;
    /// #     fn execute(&mut self, _: Opaque, _: &mut SimCx<Done>) {}
    /// # }
    /// #[derive(Debug)]
    /// struct Opaque;
    ///
    /// let app = App::<Sim, Msg>::builder().add_plugin((Clock, SimClock)).build()?;
    /// let witness = LogWitness::for_app(&app, |_| Level::Info, Discard);
    /// # Ok::<(), ganzir::PreflightReport>(())
    /// ```
    pub fn for_app<E, P: AllCommandsSerialize>(
        _: &App<E, M, P>,
        levels: fn(&M) -> Level,
        sink: S,
    ) -> Self {
        let mut registry = Registry(BTreeMap::new());
        P::register(&mut registry);
        Self {
            levels,
            sink,
            registry,
            roster: None,
            instance: None,
            last_delivery: None,
            requests: BTreeMap::new(),
        }
    }

    fn write(&mut self, owner: Option<PluginId>, head: Head<'_>, payload: Result<Payload, Error>) {
        let plugin = owner.and_then(|id| {
            self.roster.as_ref()?.name(id).map(|name| PluginRef {
                order: id.index(),
                name,
            })
        });
        let head = Head { plugin, ..head };
        match payload {
            Ok(payload) => self.sink.write(&head, &payload),
            Err(_) if self.sink.enabled(Level::Error) => {
                // Serializer error strings can contain the rejected data.
                self.sink.write(
                    &Head {
                        level: Level::Error,
                        kind: Kind::Log,
                        ..head
                    },
                    &Payload::adapter_line("serialization error", BTreeMap::new()),
                );
            }
            Err(_) => {}
        }
    }
}

impl<M: Messages + Serialize, S: Sink> Witness<M> for LogWitness<M, S> {
    fn started(&mut self, start: &Start<'_>) {
        self.roster = Some(start.roster.clone());
        self.last_delivery = None;
        self.requests.clear();
    }

    fn delivered(&mut self, env: &Envelope<M>) {
        self.last_delivery = Some(env.seq);
        let level = (self.levels)(&env.msg);
        let enabled = self.sink.enabled(level);
        let (kind, owner, rid, of) = match env.route {
            Route::Fact { from } => (Kind::Fact, from, None, None),
            Route::Request { from, id } => (Kind::Request, Some(from), Some(id), None),
            Route::Response { to, id } => (Kind::Response, Some(to), Some(id), None),
            Route::Cancel { from, id } => (Kind::Cancel, Some(from), Some(id), None),
            Route::Late { to, id } => (Kind::Late, Some(to), Some(id), None),
            Route::Outcome { to } => (Kind::Outcome, Some(to), None, None),
            // `of` names the confirmed Fact; the line's `cause` names the
            // last delivery the confirmation waited for.
            Route::Confirmation { to, of } => (Kind::Confirmation, Some(to), None, Some(of)),
        };
        let sent_at = match env.route {
            Route::Response { id, .. } => self.requests.remove(&id),
            _ => None,
        };
        if !enabled && !matches!(env.route, Route::Request { .. }) {
            return;
        }
        let time = self.sink.now_ms();
        if let Route::Request { id, .. } = env.route {
            self.requests.insert(id, time);
        }
        if enabled {
            self.write(
                owner,
                Head {
                    seq: Some(env.seq),
                    cause: env.cause,
                    rid,
                    of,
                    took_ms: sent_at.map(|sent| time.saturating_sub(sent)),
                    instance: self.instance,
                    ..Head::new(time, level, kind)
                },
                message_payload(&env.msg),
            );
        }
    }

    fn commanded<C: Debug + Any>(&mut self, plugin: PluginId, cmd: &C) {
        if self.sink.enabled(Level::Debug) {
            let payload = self.registry.0.get(&TypeId::of::<C>()).map_or_else(
                || Err(Error::Serialize("Command missing from registry".into())),
                |render| render(cmd),
            );
            self.write(
                Some(plugin),
                Head {
                    cause: self.last_delivery,
                    instance: self.instance,
                    ..Head::new(self.sink.now_ms(), Level::Debug, Kind::Command)
                },
                payload,
            );
        }
    }

    fn chose(&mut self, _: &ChoicePoint<'_>, _: usize) {}
}

fn message_payload<M: Messages + Serialize>(msg: &M) -> Result<Payload, Error> {
    let (name, request, how) = if let Some(cancel) = <M as Contains<Cancel>>::project(msg) {
        (Cancel::NAME, cancel.request, None)
    } else if let Some(cancel) = <M as Contains<Cancellation>>::project(msg) {
        (Cancellation::NAME, cancel.request, Some(cancel.how))
    } else {
        return Payload::from_serialize(msg);
    };

    let request = M::NAMES
        .get(request)
        .ok_or_else(|| Error::Serialize("unknown Request".into()))?;
    let mut fields = BTreeMap::from([("request".into(), Value::Str((*request).into()))]);
    if let Some(how) = how {
        let how = match how {
            Canceled::Stopped => "Stopped",
            Canceled::Detached => "Detached",
        };
        fields.insert("how".into(), Value::Str(how.into()));
    }
    Ok(Payload::new(Name::Ident(name.into()), Value::Map(fields)))
}

impl<M: Messages + Serialize, S: Sink> RunWitness<M> for LogWitness<M, S> {
    fn run_started(&mut self, start: &RunStart<'_>) {
        if self.instance.replace(start.instance).is_some() {
            self.sink.deregister();
        }
        let roster: Vec<_> = self
            .roster
            .iter()
            .flat_map(Roster::iter)
            .map(|(id, name)| (id.index(), name))
            .collect();
        self.sink.register(start.instance, &roster);
        if self.sink.enabled(Level::Info) {
            let roster = Payload::roster(
                roster
                    .into_iter()
                    .map(|(id, name)| (id, name.to_string()))
                    .collect(),
            );
            for payload in [Payload::run(start.instance), roster] {
                let head = Head {
                    instance: self.instance,
                    ..Head::new(self.sink.now_ms(), Level::Info, Kind::Log)
                };
                self.sink.write(&head, &payload);
            }
        }
    }
}

impl<M, S: Sink> Drop for LogWitness<M, S> {
    fn drop(&mut self) {
        if self.instance.is_some() {
            self.sink.deregister();
        }
    }
}
