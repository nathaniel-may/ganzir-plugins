//! Stores command references for values resolved during startup.
// design-basis:ganzir-config/secrets-from-commands

use alloc::string::String;
use core::fmt;
use core::hash::{Hash, Hasher};
use core::marker::PhantomData;

use serde::de::{Deserialize, Deserializer};
use serde::ser::{Serialize, SerializeStruct, Serializer};

use crate::command_table;

/// What a user writes in a config file for a derived value.
const HOW_TO_GIVE_ONE: &str = "a derived value is given as \
    `{ command = \"<command>\" }`, whose command prints it; \
    never as a plain value, and never as `{ secret = … }`: \
    a secret is a `SecretRef` field";

/// Stores the command that supplies a non-secret config value of type `T`.
///
/// Declare the field under a restart-only key in
/// [`Configurable::Config`](crate::Configurable::Config). In TOML, supply
/// `{ command = "<command>" }`. Deserialization accepts a single string key
/// named `command` and stores its text. Debug output and serialization
/// include the command. Equality compares the command text.
///
/// Resolve the value at startup with `ganzir-config`'s
/// `ResolveDerived::resolve` or `ResolveDerived::resolve_with`.
/// Parser errors can include the command's output. For output that needs
/// redaction, use [`SecretRef`](crate::SecretRef).
///
/// # Examples
///
/// ```
/// use ganzir_configurable::{Derived, config_section};
///
/// pub struct Server;
/// config_section! {
///     plugin Server;
///     restart pub struct ServerConfig {
///         pub port: Derived<u16> => "port",
///     }
/// }
///
/// let port = Derived::<u16>::new("printenv PORT");
/// assert_eq!(port.command(), "printenv PORT");
/// ```
pub struct Derived<T> {
    command: String,
    _value: PhantomData<T>,
}

impl<T> Derived<T> {
    /// Stores `command` for later resolution without executing it.
    ///
    /// # Panics
    ///
    /// Propagates a panic from converting `command` into a [`String`].
    pub fn new(command: impl Into<String>) -> Self {
        Self {
            command: command.into(),
            _value: PhantomData,
        }
    }

    /// Returns the original command text used to resolve the value.
    pub fn command(&self) -> &str {
        &self.command
    }
}

// Keep these implementations independent of the command output type.

impl<T> fmt::Debug for Derived<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Derived")
            .field("command", &self.command)
            .finish()
    }
}

impl<T> Clone for Derived<T> {
    fn clone(&self) -> Self {
        Self::new(self.command.clone())
    }
}

impl<T> PartialEq for Derived<T> {
    fn eq(&self, other: &Self) -> bool {
        self.command == other.command
    }
}

impl<T> Eq for Derived<T> {}

impl<T> Hash for Derived<T> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.command.hash(state);
    }
}

impl<T> Serialize for Derived<T> {
    /// Encodes the reference as a table with a single `command` entry.
    ///
    /// # Errors
    ///
    /// Returns the serializer's error if it cannot encode the value.
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut table = serializer.serialize_struct("Derived", 1)?;
        table.serialize_field("command", &self.command)?;
        table.end()
    }
}

impl<'de, T> Deserialize<'de> for Derived<T> {
    /// Parses a single `command` entry containing the command text.
    ///
    /// # Errors
    ///
    /// Returns the deserializer's error if the input lacks a string
    /// `command` entry or includes any other entry.
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        command_table::deserialize(deserializer, "command", HOW_TO_GIVE_ONE).map(Self::new)
    }
}
