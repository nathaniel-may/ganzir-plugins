//! Declare typed plugin config sections and the values they can carry.
//!
//! Use [`config_section!`] to declare each top-level TOML key as restart-only
//! or live, with a type and an optional default. In `main`, register those
//! sections with the `ganzir-config` loader. It supplies the plugin's initial
//! values for its constructor. The section can use the plugin name or a name
//! selected by the application.
//!
//! This crate can be used in `no_std` logic. It defines the schemas and values
//! without reading files or running processes. Use [`TimeLimit`] for durations
//! such as `"25 seconds"` or `"none"`, [`SecretRef`] for a reference to a
//! command that prints a secret, and [`Derived`] for other command-supplied
//! values. Keep both command reference types under restart-only keys.
//!
//! # Examples
//!
//! Declare a startup deadline and a flag that the config plugin can update.
//!
//! ```
//! use ganzir_configurable::{SectionSchema, TimeLimit, config_section};
//!
//! struct Worker;
//! config_section! {
//!     plugin Worker;
//!     restart struct Startup { deadline: TimeLimit => "deadline" }
//!     live struct Settings { paused: bool => "paused" default = bool::default }
//! }
//!
//! assert_eq!(Worker::KEYS, &["deadline", "paused"]);
//! ```
// design-basis:ganzir-config/config-file, design-basis:ganzir-config/secrets-from-commands
#![no_std]
#![forbid(unsafe_code)]
#![warn(missing_docs)]
#![deny(dead_code)]

extern crate alloc;

mod command_table;
mod derived;
mod file_changes;
mod reject;
mod secret_ref;
mod section;
mod time_limit;

use core::fmt::Debug;

/// What [`config_section!`]'s expansion names, so a plugin crate needs no
/// path of its own to serde or `alloc`.
#[doc(hidden)]
pub mod __private {
    pub use crate::section::distinct;
    pub use alloc::string::String;
    pub use serde;
}

use serde::de::DeserializeOwned;

pub use derived::Derived;
pub use file_changes::FileChanges;
#[doc(hidden)]
pub use reject::PathStep;
pub use reject::{FieldPath, RejectReason, SectionName};
pub use secret_ref::SecretRef;
pub use section::SectionSchema;
pub use time_limit::{InvalidTimeLimit, TimeLimit};

/// Associates a plugin with the typed restart-only values it receives at startup.
///
/// Declare the section with [`config_section!`]. The application's `main`
/// registers it by plugin name or by an application-selected name and passes
/// the loaded [`Config`](Self::Config) to the plugin's constructor. A marker
/// type can also declare a named section for application settings.
///
/// # Examples
///
/// ```
/// use ganzir_configurable::{Configurable, config_section};
///
/// struct Server;
/// config_section! {
///     plugin Server;
///     restart struct Startup { port: u16 => "port" }
/// }
///
/// let startup: <Server as Configurable>::Config = Startup { port: 8080 };
/// assert_eq!(startup.port, 8080);
/// ```
// https://github.com/nathaniel-may/ganzir/blob/v0.5.0/docs/design-basis/product/plugin-names.md
pub trait Configurable {
    /// The plugin's typed config, read from its section.
    ///
    /// Each field either has a serde default, which a key left out of the
    /// file takes, or none, which makes it required: leaving it out is a
    /// load error. Use a required field only when no default makes sense,
    /// such as a repository address.
    type Config: DeserializeOwned + Debug + Clone + 'static;
}

/// Associates a plugin with the typed values it can receive on reload.
///
/// A plugin's section has two halves. [`Configurable::Config`] is read
/// once and passed to the constructor. [`Live`](Self::Live) holds the live
/// keys. `main` passes their starting values to the constructor too.
/// When the application wires the config plugin and registers the
/// section for live reloads, an accepted change to its live values
/// yields a Fact carrying the new values. In a [`SectionSchema`], each declared top-level key belongs
/// to exactly one half. Keys in [`Live`](Self::Live) update on reload, keys in
/// [`Config`](Configurable::Config) take effect at startup, and undeclared keys
/// cause load errors.
///
/// Live is decided per top-level key, since a live key is applied as a
/// whole: if a `Live` field reads anything under a top-level key, a change
/// anywhere under it is live. So put a restart-only setting, a [`SecretRef`]
/// or a [`Derived<T>`](Derived) included, under a top-level key that no `Live` field reads.
///
/// Declare the section with [`config_section!`]. A declaration without a
/// `live` struct uses [`NoLive`].
///
/// # Examples
///
/// ```
/// use ganzir_configurable::{LiveConfigurable, config_section};
///
/// struct Worker;
/// config_section! {
///     plugin Worker;
///     restart struct Startup {}
///     live struct Settings { paused: bool => "paused" }
/// }
///
/// let update: <Worker as LiveConfigurable>::Live = Settings { paused: true };
/// assert!(update.paused);
/// ```
pub trait LiveConfigurable: Configurable {
    /// The plugin's live values, read from the same section as its
    /// [`Config`](Configurable::Config).
    ///
    /// They travel in a Message, so they are a plain value: `Eq` and
    /// `Send` as well as `Clone` and `Debug`. Give every field a default
    /// unless no default makes sense.
    type Live: DeserializeOwned + Debug + Clone + Eq + Send + 'static;
}

/// The [`Live`](LiveConfigurable::Live) type of a section with no live keys.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
pub struct NoLive {}
