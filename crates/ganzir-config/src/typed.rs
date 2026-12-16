//! Composes named section registrations into a typed bootstrap config snapshot.
//!
//! A plugin declares its section once with
//! [`config_section!`](crate::config_section): each top-level key, its TOML
//! name, its type, and whether it is restart-only or live. `main` names
//! every declared section it expects with [`plugin`] (the plugin's name,
//! [`LogicDefinition::name`]) or [`plugin_as`] (the name it gave the plugin
//! with [`AppBuilder::add_plugin_as`](ganzir::AppBuilder::add_plugin_as)).
//!
//! # Examples
//!
//! Load two named instances of the same section schema.
//!
//! ```
//! use ganzir_config::config_section;
//! use ganzir_config::typed::{TypedLoader, plugin_as};
//! use ganzir_config::{Document, SecretRef, TimeLimit};
//! use ganzir_ecosystem_sim::Sim;
//!
//! pub struct Github;
//! config_section! {
//!     plugin Github;
//!     /// Read once, at startup.
//!     restart pub struct GithubConfig {
//!         /// The repository. Required.
//!         pub repository: String => "repository",
//!         /// The token's secret reference, declared restart-only.
//!         pub token: Option<SecretRef> => "token" default = Option::default,
//!     }
//!     /// May change while running.
//!     live pub struct GithubLive {
//!         /// How often to poll. Defaults to a minute.
//!         pub poll: TimeLimit => "poll" default = one_minute,
//!     }
//! }
//! fn one_minute() -> TimeLimit {
//!     TimeLimit::After(60_000)
//! }
//!
//! // Checked before any file is read: no section twice, none named `driver`.
//! let loader = TypedLoader::<Sim, _>::new((
//!     plugin_as::<Github>("upstream"),
//!     plugin_as::<Github>("fork"),
//! ))?;
//!
//! let snapshot = loader.load_document(Document::parse(Some(
//!     "[upstream]\nrepository = 'octo/upstream'\n\
//!      [fork]\nrepository = 'me/fork'\npoll = '5 seconds'\n",
//! ))?)?;
//!
//! // Each section's values are reached through the registration that
//! // declared them: a tuple of the same shape, typed by the plugin.
//! let (upstream, fork) = snapshot.sections();
//! assert_eq!(upstream.name, "upstream");
//! assert_eq!(upstream.live.poll, TimeLimit::After(60_000));
//! assert_eq!(fork.config.repository, "me/fork");
//! assert_eq!(fork.live.poll, TimeLimit::After(5_000));
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
//!
//! [`TypedLoader::new`] checks registration conflicts before loading.
//! [`TypedLoader::load_document`] accepts a named table per section and
//! reports unknown sections or keys, missing required fields, and invalid
//! values. Error locations use table keys and array indices. A quoted
//! key such as `'a.b'` differs from key `b` inside table `a`.
//!
//! The [`Snapshot`] holds the driver's settings and a [`Declared`] value
//! for each registration. It includes defaults and unresolved references
//! so the runtime's Witness can record the bootstrap config.
//!
//! # Assembling and reloading
//!
//! An application whose file is watched registers live config with [`section`],
//! supplying a constructor for its update type. It registers sections
//! declared without a live struct with [`restart_only`].
//! [`TypedLoader::start`] loads the startup revision, and
//! [`Startup::assemble`] builds the adapters from it and returns the one
//! [`BoundFile`], whose [`reload`](BoundFile::reload) returns typed
//! [`FileChanges`](crate::FileChanges). The crate docs walk through the
//! stages.

// design-basis:ganzir-config/config-file, design-basis:ganzir-config/config-contract
// design-basis:ganzir-config/secrets-from-commands
// https://github.com/nathaniel-may/ganzir/blob/v0.5.0/docs/design-basis/product/plugin-names.md
// https://github.com/nathaniel-may/ganzir/blob/v0.5.0/docs/design-basis/product/instance-id.md

use std::collections::BTreeSet;
use std::fmt::{self, Debug};
use std::marker::PhantomData;
use std::path::Path;

use ganzir::{DriverSettings, LogicDefinition};
use ganzir_run::DriverDefaults;

use crate::{
    DRIVER_SECTION, Document, DriverConfig, FieldPath, LoadError, SectionSchema, driver_settings,
    read, read_driver,
};

/// Why [`TypedLoader::new`] refused the registrations, before any file was
/// read.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum RegistrationError {
    /// Two registrations name one section. Give one of them another name
    /// with [`plugin_as`].
    SectionTwice {
        /// The section.
        section: String,
    },
    /// A registration names the driver's section, [`DRIVER_SECTION`].
    DriverSection {
        /// The plugin registered for it, by type path.
        plugin: &'static str,
    },
    /// A declared section owns one TOML name twice. A section declared
    /// with [`config_section!`](crate::config_section) can't: this is a
    /// [`SectionSchema`] implemented by hand.
    KeyOwnedTwice {
        /// The section.
        section: String,
        /// The TOML name.
        key: &'static str,
    },
}

impl fmt::Display for RegistrationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::SectionTwice { section } => {
                write!(f, "[{section}] is registered more than once")
            }
            Self::DriverSection { plugin } => write!(
                f,
                "[{DRIVER_SECTION}] is the driver's section, so {plugin} cannot be registered for it"
            ),
            Self::KeyOwnedTwice { section, key } => {
                write!(f, "[{section}] declares the key `{key}` more than once")
            }
        }
    }
}

impl std::error::Error for RegistrationError {}

/// One declared section `main` expects: plugin `P`'s, under a name.
///
/// Make one with [`plugin`] or [`plugin_as`], and pass it, or a tuple of
/// them, to [`TypedLoader::new`].
pub struct Registration<P> {
    name: String,
    plugin: PhantomData<fn() -> P>,
}

impl<P> Registration<P> {
    /// The section's name.
    pub fn name(&self) -> &str {
        &self.name
    }
}

impl<P> Debug for Registration<P> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Registration")
            .field("name", &self.name)
            .field("plugin", &std::any::type_name::<P>())
            .finish()
    }
}

/// Registers the section under the plugin's [`LogicDefinition::name`].
///
/// Use [`plugin_as`] when the application chose a different name.
///
/// # Panics
///
/// Propagates a panic from the plugin's [`LogicDefinition::name`].
pub fn plugin<P: SectionSchema + LogicDefinition>() -> Registration<P> {
    plugin_as::<P>(P::name())
}

/// Registers config for a renamed plugin or for the application's own named section.
///
/// Use the same name as [`AppBuilder::add_plugin_as`](ganzir::AppBuilder::add_plugin_as)
/// for a renamed plugin, or name a section that supplies application settings.
///
/// # Panics
///
/// Propagates a panic from converting `name` into a [`String`].
pub fn plugin_as<P: SectionSchema>(name: impl Into<String>) -> Registration<P> {
    Registration {
        name: name.into(),
        plugin: PhantomData,
    }
}

/// One declared section as loaded: its name, its restart-only `Config` and
/// its `Live` values, defaults applied.
pub struct Declared<P: SectionSchema> {
    /// The section's name: the plugin's name or the one `main` gave it.
    pub name: String,
    /// The restart-only keys, passed to the plugin's constructor.
    pub config: P::Config,
    /// The live keys' values, passed to the plugin's constructor too.
    pub live: P::Live,
}

impl<P: SectionSchema> Debug for Declared<P> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Declared")
            .field("name", &self.name)
            .field("config", &self.config)
            .field("live", &self.live)
            .finish()
    }
}

impl<P: SectionSchema> Clone for Declared<P> {
    fn clone(&self) -> Self {
        Self {
            name: self.name.clone(),
            config: self.config.clone(),
            live: self.live.clone(),
        }
    }
}

impl<P: SectionSchema> PartialEq for Declared<P> {
    fn eq(&self, other: &Self) -> bool {
        self.name == other.name && self.config == other.config && self.live == other.live
    }
}

impl<P: SectionSchema> Eq for Declared<P> {}

/// The declared sections the application registers with a loader.
///
/// This trait is sealed. It is implemented by [`Registration`], `()`,
/// [`Section`], [`RestartOnly`], and tuples of these types, including nested tuples.
///
/// Its [`Snapshot`](Self::Snapshot) has the same shape, with a
/// [`Declared`] for each registered section.
///
/// # Examples
///
/// An application-defined type cannot implement this trait.
///
/// ```compile_fail,E0277
/// use ganzir_config::typed::Registrations;
///
/// struct Custom;
/// impl Registrations for Custom {
///     type Snapshot = ();
/// }
/// ```
pub trait Registrations: private::Sealed<Self::Snapshot> {
    /// The loaded sections, in the registrations' shape.
    type Snapshot: Debug;
}

mod private {
    use super::{BTreeSet, LoadError, RegistrationError};

    pub trait Sealed<S> {
        fn register(&self, names: &mut BTreeSet<String>) -> Result<(), RegistrationError>;
        fn parse(&self, file: &mut toml::Table) -> Result<S, LoadError>;
    }
}

use private::Sealed;

/// A section's two halves, read at once.
struct Halves<P: SectionSchema>(P::Config, P::Live);

impl<'de, P: SectionSchema> serde::Deserialize<'de> for Halves<P> {
    fn deserialize<D: serde::Deserializer<'de>>(input: D) -> Result<Self, D::Error> {
        P::deserialize_section(input).map(|(config, live)| Self(config, live))
    }
}

impl<P: SectionSchema> Registrations for Registration<P> {
    type Snapshot = Declared<P>;
}

impl<P: SectionSchema> Sealed<Declared<P>> for Registration<P> {
    fn register(&self, names: &mut BTreeSet<String>) -> Result<(), RegistrationError> {
        if self.name == DRIVER_SECTION {
            return Err(RegistrationError::DriverSection {
                plugin: std::any::type_name::<P>(),
            });
        }
        if !names.insert(self.name.clone()) {
            return Err(RegistrationError::SectionTwice {
                section: self.name.clone(),
            });
        }
        let mut keys = BTreeSet::new();
        match P::KEYS.iter().find(|key| !keys.insert(**key)) {
            Some(key) => Err(RegistrationError::KeyOwnedTwice {
                section: self.name.clone(),
                key,
            }),
            None => Ok(()),
        }
    }

    fn parse(&self, file: &mut toml::Table) -> Result<Declared<P>, LoadError> {
        let value = file
            .remove(&self.name)
            .unwrap_or_else(|| toml::Value::Table(toml::Table::new()));
        if !value.is_table() {
            return Err(LoadError::Invalid {
                section: self.name.clone(),
                path: Vec::new(),
                message: format!(
                    "a declared section is a table of named keys: write it as `[{0}]` with its keys \
                     below it, not as a value or as `[[{0}]]`",
                    self.name
                ),
                at: FieldPath::default(),
            });
        }
        let Halves(config, live) = read::<Halves<P>>(&self.name, value)?;
        Ok(Declared {
            name: self.name.clone(),
            config,
            live,
        })
    }
}

impl Registrations for () {
    type Snapshot = ();
}

impl Sealed<()> for () {
    fn register(&self, _: &mut BTreeSet<String>) -> Result<(), RegistrationError> {
        Ok(())
    }

    fn parse(&self, _: &mut toml::Table) -> Result<(), LoadError> {
        Ok(())
    }
}

/// Implements [`Registrations`] for a tuple of registrations, each read in
/// order.
macro_rules! tuple_registrations {
    ($($r:ident),+) => {
        impl<$($r: Registrations),+> Registrations for ($($r,)+) {
            type Snapshot = ($($r::Snapshot,)+);
        }

        impl<$($r: Registrations),+> Sealed<($($r::Snapshot,)+)> for ($($r,)+) {
            #[allow(non_snake_case, reason = "one binding per type parameter")]
            fn register(&self, names: &mut BTreeSet<String>) -> Result<(), RegistrationError> {
                let ($($r,)+) = self;
                $($r.register(names)?;)+
                Ok(())
            }

            #[allow(non_snake_case, reason = "one binding per type parameter")]
            fn parse(&self, file: &mut toml::Table) -> Result<($($r::Snapshot,)+), LoadError> {
                let ($($r,)+) = self;
                Ok(($($r.parse(file)?,)+))
            }
        }
    };
}

tuple_registrations!(A);
tuple_registrations!(A, B);
tuple_registrations!(A, B, C);
tuple_registrations!(A, B, C, D);
tuple_registrations!(A, B, C, D, F);
tuple_registrations!(A, B, C, D, F, G);
tuple_registrations!(A, B, C, D, F, G, H);
tuple_registrations!(A, B, C, D, F, G, H, I);

/// The declared sections `main` expects, checked, and how to load them.
///
/// `E` is the Ecosystem whose [`DriverDefaults`] fill the driver's
/// settings. Build one with [`new`](Self::new), then
/// [`load`](Self::load) or [`load_document`](Self::load_document).
pub struct TypedLoader<E, R> {
    registrations: R,
    /// Every registered section's name, and the driver's.
    names: BTreeSet<String>,
    ecosystem: PhantomData<fn() -> E>,
}

impl<E, R: Debug> Debug for TypedLoader<E, R> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TypedLoader")
            .field("registrations", &self.registrations)
            .finish_non_exhaustive()
    }
}

impl<E: DriverDefaults, R: Registrations> TypedLoader<E, R> {
    /// Checks `registrations` before any file is read.
    ///
    /// # Errors
    ///
    /// Returns [`RegistrationError::SectionTwice`] for a repeated section,
    /// [`RegistrationError::DriverSection`] for a claim on [`DRIVER_SECTION`],
    /// or [`RegistrationError::KeyOwnedTwice`] for a repeated schema key.
    pub fn new(registrations: R) -> Result<Self, RegistrationError> {
        let mut names = BTreeSet::from([DRIVER_SECTION.to_owned()]);
        registrations.register(&mut names)?;
        Ok(Self {
            registrations,
            names,
            ecosystem: PhantomData,
        })
    }

    /// Reads and loads the file at `path`, if there is one.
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
    pub fn load(&self, path: Option<&Path>) -> Result<Snapshot<E, R::Snapshot>, LoadError> {
        self.load_document(Document::read(path)?)
    }

    /// Loads one parsed revision of the file, the one `main` inspected.
    ///
    /// # Errors
    ///
    /// Returns [`LoadError::UnknownSection`] or [`LoadError::UnknownKey`]
    /// for an unrecognized section or key. Returns [`LoadError::Invalid`]
    /// for a rejected value, a missing required field or a non-table section.
    ///
    /// # Panics
    ///
    /// Propagates panics from a registered section's defaults, its fields'
    /// deserializers or a [`SectionSchema`] implemented by hand.
    pub fn load_document(&self, document: Document) -> Result<Snapshot<E, R::Snapshot>, LoadError> {
        let Document(mut file) = document;
        if let Some(section) = file.keys().find(|s| !self.names.contains(s.as_str())) {
            return Err(LoadError::UnknownSection {
                section: section.clone(),
            });
        }
        let driver = read_driver::<E>(&mut file)?;
        let sections = self.registrations.parse(&mut file)?;
        Ok(Snapshot {
            driver,
            sections,
            ecosystem: PhantomData,
        })
    }
}

/// Holds the driver settings and every registered section with defaults applied.
///
/// Pass it to the runtime for its Witness. Debug shows the loaded driver
/// settings and sections, including the text of command references.
pub struct Snapshot<E, S> {
    driver: DriverConfig,
    sections: S,
    ecosystem: PhantomData<fn() -> E>,
}

impl<E: DriverDefaults, S> Snapshot<E, S> {
    /// Supplies settings for [`Driver::start`](ganzir::Driver::start).
    ///
    /// Deadlines use the Ecosystem's duration type.
    ///
    /// # Panics
    ///
    /// Propagates panics from the Ecosystem's [`DriverDefaults::from_millis`].
    pub fn driver(&self) -> DriverSettings<E> {
        driver_settings(&self.driver)
    }
}

impl<E, S> Snapshot<E, S> {
    /// The driver's settings as loaded, in milliseconds.
    pub fn driver_config(&self) -> &DriverConfig {
        &self.driver
    }

    /// Every declared section, in the registrations' shape.
    pub fn sections(&self) -> &S {
        &self.sections
    }

    /// Every declared section, by value, to hand each plugin its own.
    pub fn into_sections(self) -> S {
        self.sections
    }
}

impl<E, S: Debug> Debug for Snapshot<E, S> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Snapshot")
            .field("driver", &self.driver)
            .field("sections", &self.sections)
            .finish()
    }
}

impl<E, S: Clone> Clone for Snapshot<E, S> {
    fn clone(&self) -> Self {
        Self {
            driver: self.driver,
            sections: self.sections.clone(),
            ecosystem: PhantomData,
        }
    }
}

impl<E, S: PartialEq> PartialEq for Snapshot<E, S> {
    fn eq(&self, other: &Self) -> bool {
        self.driver == other.driver && self.sections == other.sections
    }
}

impl<E, S: Eq> Eq for Snapshot<E, S> {}

mod bound;

pub use bound::{BoundFile, RestartOnly, Routes, Section, Startup, restart_only, section};

#[cfg(test)]
mod tests;

#[cfg(test)]
mod bound_tests;
