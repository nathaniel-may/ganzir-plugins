//! Stores command references for secrets resolved during startup.
// design-basis:code-in-the-process-is-trusted, design-basis:ganzir-config/secrets-from-commands

use alloc::string::String;

use serde::Serialize;
use serde::de::{Deserialize, Deserializer};

use crate::command_table;

/// What a user writes in a config file in place of a secret's value.
const HOW_TO_GIVE_ONE: &str = "a secret is given as a reference, \
    `{ secret = \"<command>\" }`, whose command prints it; \
    never as a plain value";

/// Stores the command used to retrieve a secret such as a token or private key.
///
/// A plugin's config names a secret field `SecretRef`, and a user gives it
/// as a command:
///
/// ```toml
/// [github]
/// token = { secret = "security find-generic-password -s gh-token -w" }
/// ```
///
/// Loading accepts only a table of the form `{ secret = "<command>" }` and
/// stores the command text as supplied. Debug and serialization include that
/// text. Keep sensitive literals in the referenced source. An invalid
/// reference reports the expected table syntax without echoing the rejected
/// value.
///
/// At startup, `ganzir-config`'s `ResolveSecret::resolve` can run the command
/// and return a redacting `Secret<T>` for the Adapter that needs it. A reload compares the command text
/// without executing it. Declare references under restart-only keys in
/// [`Configurable::Config`](crate::Configurable::Config) so that a changed
/// reference yields a restart location. The loader treats an entire key as
/// live when it is in [`LiveConfigurable::Live`](crate::LiveConfigurable::Live).
///
/// # Examples
///
/// ```
/// use ganzir_configurable::{SecretRef, config_section};
///
/// pub struct Github;
/// config_section! {
///     plugin Github;
///     restart pub struct GithubConfig {
///         pub token: SecretRef => "token",
///     }
/// }
///
/// let token = SecretRef::new("printenv GH_TOKEN");
/// assert_eq!(token.command(), "printenv GH_TOKEN");
/// ```
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
pub struct SecretRef {
    secret: String,
}

impl SecretRef {
    /// Stores a command that prints a secret when explicitly resolved.
    ///
    /// Keep sensitive literals out of `command`. Debug, serialization and
    /// resolution errors can expose its text.
    ///
    /// # Panics
    ///
    /// Propagates a panic from converting `command` into a [`String`].
    pub fn new(command: impl Into<String>) -> Self {
        Self {
            secret: command.into(),
        }
    }

    /// Returns the stored command text.
    ///
    /// The text can appear in recordings and errors. Keep the secret in
    /// the referenced source.
    pub fn command(&self) -> &str {
        &self.secret
    }
}

impl<'de> Deserialize<'de> for SecretRef {
    /// Parses a single `secret` entry containing the command text.
    ///
    /// # Errors
    ///
    /// Returns the deserializer's error if the input lacks a string
    /// `secret` entry or includes any other entry.
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        command_table::deserialize(deserializer, "secret", HOW_TO_GIVE_ONE)
            .map(|secret| SecretRef { secret })
    }
}
