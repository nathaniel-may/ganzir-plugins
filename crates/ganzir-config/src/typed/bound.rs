//! Connects startup assembly to typed reloads of the same config file.
//!
//! Use [`Startup::assemble`] to build Adapters from typed bootstrap config.
//! The resulting [`BoundFile`] retains the startup baseline and compares each
//! subsequent revision with the last one it accepted.
// design-basis:ganzir-config/live-config-contract

use std::collections::BTreeSet;
use std::fmt::{self, Debug};
use std::marker::PhantomData;
use std::path::Path;

use ganzir_configurable::{FileChanges, NoLive, SectionSchema};
use ganzir_run::DriverDefaults;

use super::{
    Declared, Registration, RegistrationError, Registrations, Sealed, Snapshot, TypedLoader,
};
use crate::{DRIVER_SECTION, Document, DriverConfig, LoadError, RejectReason};

/// A watched section registration for constructing live updates when its values change.
///
/// Create one with [`section`] and pass it to [`TypedLoader::new`].
pub struct Section<P: SectionSchema, U> {
    registration: Registration<P>,
    update: fn(String, P::Live) -> U,
}

impl<P: SectionSchema, U> Section<P, U> {
    /// The section's name.
    pub fn name(&self) -> &str {
        self.registration.name()
    }
}

impl<P: SectionSchema, U> Debug for Section<P, U> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Section")
            .field("name", &self.registration.name())
            .field("plugin", &std::any::type_name::<P>())
            .finish_non_exhaustive()
    }
}

/// Expect plugin `P`'s declared section under `name`, and build a `U` from
/// its new `Live` values whenever a reload changes them.
///
/// `name` is the plugin's name ([`LogicDefinition::name`](ganzir::LogicDefinition::name)),
/// or the name `main` gave it with [`AppBuilder::add_plugin_as`](ganzir::AppBuilder::add_plugin_as). `update` is
/// usually a variant of the application's own update enum, such as
/// `Update::Github`, called with the section's name and its new values.
///
/// `P::Config` is `Send`, as `P::Live` already is, so the [`BoundFile`]
/// can move into a watcher's thread. Use [`restart_only`] for a section
/// declared without a live struct.
///
/// # Examples
///
/// ```
/// use ganzir_config::{config_section, typed::section};
///
/// struct Worker;
/// config_section! {
///     plugin Worker;
///     restart struct Startup {}
///     live struct Settings { paused: bool => "paused" }
/// }
///
/// let registration = section::<Worker, _>("worker", |name, settings| (name, settings));
/// assert_eq!(registration.name(), "worker");
/// ```
///
/// # Panics
///
/// Propagates a panic from converting `name` into a [`String`]. A panic
/// in `update` surfaces from [`BoundFile::reload`].
// https://github.com/nathaniel-may/ganzir/blob/v0.5.0/docs/design-basis/product/plugin-names.md
pub fn section<P, U>(name: impl Into<String>, update: fn(String, P::Live) -> U) -> Section<P, U>
where
    P: SectionSchema,
    P::Config: Send,
{
    Section {
        registration: super::plugin_as::<P>(name),
        update,
    }
}

impl<P: SectionSchema, U> Registrations for Section<P, U> {
    type Snapshot = Declared<P>;
}

impl<P: SectionSchema, U> Sealed<Declared<P>> for Section<P, U> {
    fn register(&self, names: &mut BTreeSet<String>) -> Result<(), RegistrationError> {
        self.registration.register(names)
    }

    fn parse(&self, file: &mut toml::Table) -> Result<Declared<P>, LoadError> {
        self.registration.parse(file)
    }
}

/// A watched section whose edits only take effect on restart.
///
/// Construct one with [`restart_only`].
pub struct RestartOnly<P, U> {
    registration: Registration<P>,
    update: PhantomData<fn() -> U>,
}

impl<P, U> Debug for RestartOnly<P, U> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("RestartOnly")
            .field(&self.registration)
            .finish()
    }
}

/// Registers a section without a live struct for a watched file.
///
/// Its changed keys are reported as taking effect on restart. The update
/// type `U` is shared with the other registrations in the file.
///
/// # Examples
///
/// ```
/// use ganzir_config::{config_section, typed::{TypedLoader, restart_only, section}};
/// use ganzir_ecosystem_sim::Sim;
///
/// struct Server;
/// config_section! {
///     plugin Server;
///     restart struct ServerConfig { port: u16 => "port" default = u16::default }
/// }
///
/// struct Log;
/// config_section! {
///     plugin Log;
///     restart struct LogConfig {}
///     live struct LogLive { verbose: bool => "verbose" default = bool::default }
/// }
///
/// let loader = TypedLoader::<Sim, _>::new((
///     restart_only::<Server, _>("server"),
///     section::<Log, _>("log", |name, live| (name, live)),
/// ))?;
/// let _startup = loader.start(None)?;
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
///
/// A declaration with an explicit live struct uses that type even if it
/// has no fields.
///
/// ```compile_fail
/// use ganzir_config::{config_section, typed::restart_only};
/// struct Server;
/// config_section! {
///     plugin Server;
///     restart struct ServerConfig {}
///     live struct ServerLive {}
/// }
/// let _ = restart_only::<Server, ()>("server");
/// ```
///
/// ```
/// use ganzir_config::{config_section, typed::restart_only};
/// struct Server;
/// config_section! {
///     plugin Server;
///     restart struct ServerConfig {}
/// }
/// let _ = restart_only::<Server, ()>("server");
/// ```
///
/// # Panics
///
/// Propagates a panic from converting `name` into a [`String`].
pub fn restart_only<P, U>(name: impl Into<String>) -> RestartOnly<P, U>
where
    P: SectionSchema<Live = NoLive>,
    P::Config: Send,
{
    RestartOnly {
        registration: super::plugin_as::<P>(name),
        update: PhantomData,
    }
}

impl<P: SectionSchema<Live = NoLive>, U> Registrations for RestartOnly<P, U> {
    type Snapshot = Declared<P>;
}

impl<P: SectionSchema<Live = NoLive>, U> Sealed<Declared<P>> for RestartOnly<P, U> {
    fn register(&self, names: &mut BTreeSet<String>) -> Result<(), RegistrationError> {
        self.registration.register(names)
    }

    fn parse(&self, file: &mut toml::Table) -> Result<Declared<P>, LoadError> {
        self.registration.parse(file)
    }
}

impl<P, U> Routes for RestartOnly<P, U>
where
    P: SectionSchema<Live = NoLive>,
    P::Config: Send,
{
    type Update = U;

    fn diff(&self, old: &Declared<P>, new: &Declared<P>, changes: &mut FileChanges<U>) {
        restart_changes(old, new, changes);
    }
}

fn restart_changes<P: SectionSchema, U>(
    old: &Declared<P>,
    new: &Declared<P>,
    changes: &mut FileChanges<U>,
) {
    P::restart_changes(&old.config, &new.config, |key| {
        changes.restart.push((new.name.clone(), key.to_owned()));
    });
}

/// Registrations a [`BoundFile`] routes reloads to.
///
/// This trait is sealed. It is implemented by [`Section`], [`RestartOnly`],
/// and tuples of these types, including nested tuples. Every registration
/// in a tuple shares the same update type.
pub trait Routes: Registrations {
    /// The application's update type, built by each live registration's constructor.
    type Update;

    /// Records, in `changes`, each restart-only key that differs between
    /// `old` and `new` and one update per registration whose `Live` values
    /// differ, in registration order.
    #[doc(hidden)]
    fn diff(
        &self,
        old: &Self::Snapshot,
        new: &Self::Snapshot,
        changes: &mut FileChanges<Self::Update>,
    );
}

impl<P, U> Routes for Section<P, U>
where
    P: SectionSchema,
    P::Config: Send,
{
    type Update = U;

    fn diff(&self, old: &Declared<P>, new: &Declared<P>, changes: &mut FileChanges<U>) {
        restart_changes(old, new, changes);
        if old.live != new.live {
            changes
                .live
                .push((self.update)(new.name.clone(), new.live.clone()));
        }
    }
}

/// Implements [`Routes`] for a tuple of routed registrations, each diffed
/// in order.
macro_rules! tuple_routes {
    ($first:ident $(, $r:ident)*) => {
        impl<$first: Routes, $($r: Routes<Update = $first::Update>),*> Routes for ($first, $($r,)*) {
            type Update = $first::Update;

            #[allow(non_snake_case, reason = "one binding per type parameter")]
            fn diff(
                &self,
                old: &Self::Snapshot,
                new: &Self::Snapshot,
                changes: &mut FileChanges<Self::Update>,
            ) {
                let ($first, $($r,)*) = self;
                $first.diff(&old.0, &new.0, changes);
                tuple_routes!(@rest changes, old, new, 1, $($r),*);
            }
        }
    };
    (@rest $changes:ident, $old:ident, $new:ident, $index:tt, ) => {};
    (@rest $changes:ident, $old:ident, $new:ident, 1, $r:ident $(, $rest:ident)*) => {
        $r.diff(&$old.1, &$new.1, $changes);
        tuple_routes!(@rest $changes, $old, $new, 2, $($rest),*);
    };
    (@rest $changes:ident, $old:ident, $new:ident, 2, $r:ident $(, $rest:ident)*) => {
        $r.diff(&$old.2, &$new.2, $changes);
        tuple_routes!(@rest $changes, $old, $new, 3, $($rest),*);
    };
    (@rest $changes:ident, $old:ident, $new:ident, 3, $r:ident $(, $rest:ident)*) => {
        $r.diff(&$old.3, &$new.3, $changes);
        tuple_routes!(@rest $changes, $old, $new, 4, $($rest),*);
    };
    (@rest $changes:ident, $old:ident, $new:ident, 4, $r:ident $(, $rest:ident)*) => {
        $r.diff(&$old.4, &$new.4, $changes);
        tuple_routes!(@rest $changes, $old, $new, 5, $($rest),*);
    };
    (@rest $changes:ident, $old:ident, $new:ident, 5, $r:ident $(, $rest:ident)*) => {
        $r.diff(&$old.5, &$new.5, $changes);
        tuple_routes!(@rest $changes, $old, $new, 6, $($rest),*);
    };
    (@rest $changes:ident, $old:ident, $new:ident, 6, $r:ident $(, $rest:ident)*) => {
        $r.diff(&$old.6, &$new.6, $changes);
        tuple_routes!(@rest $changes, $old, $new, 7, $($rest),*);
    };
    (@rest $changes:ident, $old:ident, $new:ident, 7, $r:ident $(, $rest:ident)*) => {
        $r.diff(&$old.7, &$new.7, $changes);
    };
}

tuple_routes!(A);
tuple_routes!(A, B);
tuple_routes!(A, B, C);
tuple_routes!(A, B, C, D);
tuple_routes!(A, B, C, D, F);
tuple_routes!(A, B, C, D, F, G);
tuple_routes!(A, B, C, D, F, G, H);
tuple_routes!(A, B, C, D, F, G, H, I);

impl<E: DriverDefaults, R: Routes> TypedLoader<E, R> {
    /// Reads the file at `path`, if there is one, and loads it for
    /// startup: the revision [`Startup::assemble`] builds from and the
    /// [`BoundFile`]'s first baseline.
    ///
    /// With no path or a missing file, the loader uses the declared defaults.
    /// A missing required field still produces a [`LoadError::Invalid`].
    ///
    /// # Errors
    ///
    /// A [`LoadError`] for a file that exists but can't be read or isn't
    /// TOML, and every error [`load_document`](Self::load_document) gives.
    ///
    /// # Panics
    ///
    /// Propagates application-supplied panics as described by
    /// [`load_document`](Self::load_document).
    pub fn start(self, path: Option<&Path>) -> Result<Startup<E, R>, LoadError> {
        self.start_document(Document::read(path)?)
    }

    /// Loads one parsed revision for startup, the one `main` inspected:
    /// the revision [`Startup::assemble`] builds from and the
    /// [`BoundFile`]'s first baseline, so no second read can come between
    /// them.
    ///
    /// # Errors
    ///
    /// Every error [`load_document`](Self::load_document) gives.
    ///
    /// # Panics
    ///
    /// Propagates application-supplied panics as described by
    /// [`load_document`](Self::load_document).
    pub fn start_document(self, document: Document) -> Result<Startup<E, R>, LoadError> {
        let snapshot = self.load_document(document)?;
        Ok(Startup {
            loader: self,
            snapshot,
        })
    }
}

/// The revision the application starts from, before its adapters are built.
///
/// Call [`assemble`](Self::assemble) to use the loaded values and bind
/// the startup revision as the [`BoundFile`]'s first baseline.
pub struct Startup<E, R: Registrations> {
    loader: TypedLoader<E, R>,
    snapshot: Snapshot<E, R::Snapshot>,
}

impl<E, R: Registrations + Debug> Debug for Startup<E, R> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Startup")
            .field("loader", &self.loader)
            .finish_non_exhaustive()
    }
}

impl<E, R: Routes> Startup<E, R> {
    /// Builds the application's adapters from the startup revision with
    /// `build`, and on success returns them with the [`BoundFile`].
    ///
    /// `build` gets the whole typed [`Snapshot`], restart-only values
    /// included. It is where `main` resolves each
    /// [`SecretRef`](crate::SecretRef) with
    /// [`ResolveSecret::resolve`](crate::ResolveSecret::resolve) and each
    /// [`Derived<T>`](crate::Derived) with
    /// [`ResolveDerived::resolve`](crate::ResolveDerived::resolve) for the
    /// Adapter that needs it, and returns an error if resolution fails.
    ///
    /// # Errors
    ///
    /// `build`'s own error, such as a failed resolve. There is then no
    /// bound file.
    ///
    /// # Panics
    ///
    /// Propagates a panic from `build`.
    // design-basis:ganzir-config/secrets-from-commands
    pub fn assemble<A, F>(
        self,
        build: impl FnOnce(&Snapshot<E, R::Snapshot>) -> Result<A, F>,
    ) -> Result<(A, BoundFile<E, R>), F> {
        let assembled = build(&self.snapshot)?;
        Ok((
            assembled,
            BoundFile {
                loader: self.loader,
                baseline: self.snapshot,
            },
        ))
    }
}

/// Compares config revisions to report live updates and keys that take effect on restart.
///
/// Only a successful [`Startup::assemble`] returns one, holding the startup
/// revision as its first baseline. An adapter can move it to a watcher thread
/// when its registrations and their loaded snapshot are both [`Send`].
///
/// # Examples
///
/// A loaded startup revision needs assembly before it can reload.
///
/// ```compile_fail
/// use ganzir_config::config_section;
/// use ganzir_config::typed::{BoundFile, TypedLoader, section};
/// use ganzir_config::{Document, TimeLimit};
/// use ganzir_ecosystem_sim::Sim;
///
/// pub struct Poll;
/// config_section! {
///     plugin Poll;
///     /// Startup.
///     restart pub struct PollConfig {}
///     /// Live.
///     live pub struct PollLive {
///         /// How often.
///         pub every: TimeLimit => "every" default = minute,
///     }
/// }
/// fn minute() -> TimeLimit {
///     TimeLimit::After(60_000)
/// }
///
/// let startup = TypedLoader::<Sim, _>::new(section::<Poll, _>("poll", |_, live| live))?
///     .start_document(Document::parse(None)?)?;
/// let mut file: BoundFile<Sim, _> = startup;
/// let changes = file.reload(Document::parse(Some("[poll]\nevery = '5 seconds'\n")));
/// assert_eq!(changes.map(|c| c.live.len()), Ok(1));
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
///
/// Use [`Startup::assemble`] to bind the startup revision before loading edits.
///
/// ```
/// use ganzir_config::config_section;
/// use ganzir_config::typed::{BoundFile, TypedLoader, section};
/// use ganzir_config::{Document, TimeLimit};
/// use ganzir_ecosystem_sim::Sim;
///
/// pub struct Poll;
/// config_section! {
///     plugin Poll;
///     /// Startup.
///     restart pub struct PollConfig {}
///     /// Live.
///     live pub struct PollLive {
///         /// How often.
///         pub every: TimeLimit => "every" default = minute,
///     }
/// }
/// fn minute() -> TimeLimit {
///     TimeLimit::After(60_000)
/// }
///
/// let startup = TypedLoader::<Sim, _>::new(section::<Poll, _>("poll", |_, live| live))?
///     .start_document(Document::parse(None)?)?;
/// let ((), mut file): ((), BoundFile<Sim, _>) = startup.assemble(|_| Ok::<_, std::convert::Infallible>(()))?;
/// let changes = file.reload(Document::parse(Some("[poll]\nevery = '5 seconds'\n")));
/// assert_eq!(changes.map(|c| c.live.len()), Ok(1));
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
pub struct BoundFile<E, R: Registrations> {
    loader: TypedLoader<E, R>,
    baseline: Snapshot<E, R::Snapshot>,
}

impl<E, R: Registrations + Debug> Debug for BoundFile<E, R> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("BoundFile")
            .field("loader", &self.loader)
            .finish_non_exhaustive()
    }
}

impl<E: DriverDefaults, R: Routes> BoundFile<E, R> {
    /// Loads a new revision of the file whole, and says what it changed
    /// from the baseline.
    ///
    /// `revision` is the result of [`Document::read`]: the file's new
    /// contents, an empty document if it is gone, or why it couldn't be
    /// read. The revision is parsed with the typed loader, restart-only
    /// values included, and compared with the baseline by the typed
    /// values' own `Eq`, defaults applied. The changes are one update per
    /// registration whose `Live` values differ, in registration order, and
    /// each restart-only key that differs, a `[driver]` key included, by
    /// section and then key. Then the revision becomes the baseline.
    ///
    /// Reloading leaves references unresolved. A changed reference declared
    /// under a restart-only key produces the key's location. A reference
    /// declared under a live key travels with that key's live values.
    ///
    /// # Errors
    ///
    /// The [`RejectReason`] of the revision's [`LoadError`], which holds
    /// locations only. A warning gives the operator the full loader error,
    /// which may quote a rejected ordinary value. The baseline stays, so
    /// a corrected revision reports every change from the last one accepted.
    ///
    /// # Panics
    ///
    /// Propagates application-supplied panics from loading the revision,
    /// comparing typed values or constructing a live update.
    pub fn reload(
        &mut self,
        revision: Result<Document, LoadError>,
    ) -> Result<FileChanges<R::Update>, RejectReason> {
        let next = revision
            .and_then(|document| self.loader.load_document(document))
            .map_err(|error| {
                tracing::warn!(
                    error = %error,
                    "fix the config file; the previous values stay in effect"
                );
                error.reject_reason()
            })?;
        let mut changes = FileChanges::empty();
        driver_changes(
            self.baseline.driver_config(),
            next.driver_config(),
            &mut changes.restart,
        );
        self.loader
            .registrations
            .diff(self.baseline.sections(), next.sections(), &mut changes);
        changes.restart.sort();
        self.baseline = next;
        Ok(changes)
    }
}

/// Records each `[driver]` key that differs between `old` and `new`. Every
/// one is restart-only.
fn driver_changes(old: &DriverConfig, new: &DriverConfig, restart: &mut Vec<(String, String)>) {
    let DriverConfig {
        quantum,
        starting_deadline,
        stopping_deadline,
    } = old;
    for (key, changed) in [
        ("quantum", *quantum != new.quantum),
        (
            "starting-deadline",
            *starting_deadline != new.starting_deadline,
        ),
        (
            "stopping-deadline",
            *stopping_deadline != new.stopping_deadline,
        ),
    ] {
        if changed {
            restart.push((DRIVER_SECTION.to_owned(), key.to_owned()));
        }
    }
}
