//! Loads typed bootstrap config from an optional TOML file.
//!
//! In `main`, register the plugin sections with [`typed::TypedLoader`],
//! then load a [`typed::Snapshot`]. Pass each plugin its section through
//! its constructor and give the runtime the snapshot for its Witness.
//! Missing fields use declared defaults. Missing required fields, unknown
//! sections or keys, and invalid values produce a [`LoadError`].
//!
//! The file uses one named TOML table per section and reserves [`DRIVER_SECTION`]
//! for the driver's settings. Use the same section name at registration
//! and when constructing the plugin.
//!
//! For live reloads, load with [`typed::TypedLoader::start`]. Use
//! [`typed::Startup::assemble`] to build the Adapters from the startup
//! snapshot. Give the resulting [`typed::BoundFile`] to the file watcher.
//! Each [`reload`](typed::BoundFile::reload) compares a complete revision
//! against the last one accepted and reports changed live values and
//! restart-only key locations in [`FileChanges`].
//!
//! # Examples
//!
//! Load a startup revision from memory, apply the defaults, and compare a
//! later revision. The command reference stays unresolved during both loads.
//!
//! ```
//! use ganzir_config::config_section;
//! use ganzir_config::typed::{TypedLoader, section};
//! use ganzir_config::{Document, SecretRef, TimeLimit};
//! use ganzir_ecosystem_sim::Sim;
//!
//! pub struct Github;
//! config_section! {
//!     plugin Github;
//!     /// Read once, at startup.
//!     restart pub struct GithubConfig {
//!         /// The token's secret reference.
//!         pub token: SecretRef => "token",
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
//! /// The application's own update type: one variant per live section.
//! #[derive(Debug, PartialEq)]
//! enum Update {
//!     Github(String, GithubLive),
//! }
//!
//! let startup = TypedLoader::<Sim, _>::new(section::<Github, _>("github", Update::Github))?
//!     .start_document(Document::parse(Some(
//!         "[github]\ntoken = { secret = 'printenv GH_TOKEN' }\n",
//!     ))?)?;
//!
//! let ((command, poll), mut file) = startup.assemble(|snapshot| {
//!     let github = snapshot.sections();
//!     Ok::<_, std::convert::Infallible>((github.config.token.command().to_owned(), github.live.poll))
//! })?;
//! assert_eq!(command, "printenv GH_TOKEN");
//! assert_eq!(poll, TimeLimit::After(60_000));
//!
//! // The explicit duration matches the loaded default.
//! let changes = file.reload(Document::parse(Some(
//!     "[github]\ntoken = { secret = 'printenv GH_TOKEN' }\npoll = '1 minute'\n",
//! )));
//! assert!(changes.is_ok_and(|changes| changes.is_empty()));
//!
//! // A live edit is one typed update; a changed reference is a location.
//! let changes = file.reload(Document::parse(Some(
//!     "[github]\ntoken = { secret = 'printenv ROTATED_GH_TOKEN' }\npoll = '5 seconds'\n",
//! )))
//! .map_err(|reason| reason.to_string())?;
//! assert_eq!(
//!     changes.live,
//!     [Update::Github("github".into(), GithubLive { poll: TimeLimit::After(5_000) })],
//! );
//! assert_eq!(changes.restart, [("github".to_owned(), "token".to_owned())]);
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
//!
//! # Document
//!
//! Use a [`Document`] when `main` needs to inspect the keys explicitly set
//! in the file before loading the same revision with [`typed::TypedLoader::load_document`].
//! [`Document::read`] accepts an optional path and [`Document::parse`] accepts
//! TOML already in memory.
//!
//! ```
//! use ganzir_config::{Document, typed::TypedLoader};
//! use ganzir_ecosystem_sim::Sim;
//!
//! let document = Document::parse(Some("[driver]\nquantum = 4\n"))?;
//! let quantum_is_set = document
//!     .table()
//!     .get("driver")
//!     .and_then(|driver| driver.get("quantum"))
//!     .is_some();
//! let config = TypedLoader::<Sim, _>::new(())?.load_document(document)?;
//!
//! assert!(quantum_is_set);
//! assert_eq!(config.driver_config().quantum.get(), 4);
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
//!
//! # Secrets
//!
//! Use a secret reference for a credential supplied by a command.
//! The loaded snapshot records the command text verbatim. Keep sensitive literals in the referenced source.
//!
//! ```toml
//! [github]
//! token = { secret = "security find-generic-password -s gh-token -w" }
//! ```
//!
//! A plugin's config names the field [`SecretRef`], and loading runs
//! nothing: the field holds the command's text, and the loaded [`typed::Snapshot`]
//! shows it as that. The secret is resolved once, at startup, where it is
//! used, typically as `main` builds the adapter that needs it, with
//! [`ResolveSecret::resolve`], into a [`Secret`]. This resolved value redacts
//! its Debug output. Give references their own restart-only keys so a change
//! takes effect on restart.
//!
//! # Derived values
//!
//! A value a command prints that isn't secret, such as a port, is a
//! derived value: a [`Derived<T>`](Derived) field, given as
//! `{ command = "<command>" }`.
//!
//! ```toml
//! [server]
//! port = { command = "printenv PORT" }
//! ```
//!
//! Loading reads it as a secret reference is read, as the command's text,
//! and runs nothing; the loaded [`typed::Snapshot`] shows the command. The plugin
//! derives the value where it is used, typically as `main` builds its
//! adapter, with [`ResolveDerived::resolve`] for a `T: FromStr`, or
//! [`ResolveDerived::resolve_with`] and a parser of its own. Like a secret
//! reference, it belongs in `Config` and never in `Live`, so a changed
//! command takes effect on restart and a reload runs nothing.
//!
//! A field is a literal `T`, a `Derived<T>` or a [`SecretRef`], and the
//! plugin chooses in its types: a literal for a value the operator writes,
//! a `Derived<T>` for one a command prints, and a `SecretRef` for one a
//! command prints that is secret. A derived value that is secret must be a
//! `SecretRef`: a `Derived<T>`'s value is ordinary, and its parse error
//! may quote it.
//!
//! # Registering a file
//!
//! When watching a file, use [`typed::section`] for live config and
//! [`typed::restart_only`] for sections declared without live keys.
//!
// design-basis:ganzir-config/config-file, design-basis:ganzir-config/secrets-from-commands
// https://github.com/nathaniel-may/ganzir/blob/v0.4.0/docs/design-basis/product/instance-id.md
// https://github.com/nathaniel-may/ganzir/blob/v0.4.0/docs/design-basis/product/plugin-names.md
#![forbid(unsafe_code)]
#![warn(missing_docs)]
#![deny(dead_code)]

use std::fmt;
use std::io;
use std::num::NonZeroU32;
use std::path::{Path, PathBuf};

use ganzir::DriverSettings;
use ganzir_run::DriverDefaults;
use serde::Deserialize;
use serde::de::DeserializeOwned;

pub use derived::{DeriveError, DeriveFailure, ResolveDerived};
pub use ganzir_configurable::{
    Configurable, Derived, FieldPath, FileChanges, InvalidTimeLimit, LiveConfigurable, NoLive,
    RejectReason, SecretRef, SectionName, SectionSchema, TimeLimit, config_section,
};
pub use secret::{ResolveError, ResolveFailure, ResolveSecret, Secret, Wipe};

use ganzir_configurable::PathStep;

pub mod typed;

mod derived;
mod run;
mod secret;

/// The section the driver's settings are read from. No plugin may claim it.
pub const DRIVER_SECTION: &str = "driver";

/// One parsed revision of the optional config file, before defaults are applied.
///
/// The default document is empty.
#[derive(Clone, Default)]
pub struct Document(toml::Table);

impl Document {
    /// Reads and parses the config file once, using an empty document if it is absent.
    ///
    /// A missing path and a path to a missing file both give an empty document.
    ///
    /// # Errors
    ///
    /// Returns [`LoadError::Read`] if the file cannot be read as UTF-8 and
    /// [`LoadError::Parse`] if its text is invalid TOML.
    pub fn read(path: Option<&Path>) -> Result<Self, LoadError> {
        let Some(path) = path else {
            return Ok(Self::default());
        };
        match std::fs::read_to_string(path) {
            Ok(text) => Self::parse(Some(&text)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(error) => Err(LoadError::Read {
                path: path.to_owned(),
                error,
            }),
        }
    }

    /// Parses TOML in memory, using an empty document when `text` is `None`.
    ///
    /// # Examples
    ///
    /// ```
    /// use ganzir_config::Document;
    ///
    /// let doc = Document::parse(Some("[driver]\nquantum = 4"))?;
    /// assert_eq!(doc.table()["driver"]["quantum"].as_integer(), Some(4));
    /// # Ok::<(), ganzir_config::LoadError>(())
    /// ```
    ///
    /// # Errors
    ///
    /// Returns [`LoadError::Parse`] if the text is invalid TOML.
    pub fn parse(text: Option<&str>) -> Result<Self, LoadError> {
        let Some(text) = text else {
            return Ok(Self::default());
        };
        text.parse().map(Self).map_err(|e| parse_error(text, &e))
    }

    /// Borrows the parsed TOML as written, before defaults are applied.
    pub fn table(&self) -> &toml::Table {
        &self.0
    }
}

/// Identifies why the bootstrap config could not be loaded.
///
/// Use the variant and its location fields for programmatic handling.
/// Display includes the diagnostic for the operator. For a reload Fact,
/// use [`reject_reason`](Self::reject_reason) to retain the structural
/// location while omitting values and deserializer messages.
///
/// # Examples
///
/// ```
/// use ganzir_config::{Document, LoadError};
///
/// let result = Document::parse(Some("[server"));
/// assert!(matches!(result, Err(LoadError::Parse { line: Some(1), .. })));
/// ```
// design-basis:ganzir-config/config-file
#[derive(Debug)]
#[non_exhaustive]
pub enum LoadError {
    /// The file could not be read for a reason other than its absence.
    ///
    /// A missing file supplies an empty document. Loading that document still
    /// checks for required fields.
    Read {
        /// The file.
        path: PathBuf,
        /// Why it could not be read.
        error: io::Error,
    },
    /// The file is not valid TOML.
    Parse {
        /// The line, from 1, if the parser gave one.
        line: Option<usize>,
        /// The column, from 1, if the parser gave one.
        column: Option<usize>,
        /// The parser's description. It leaves out the line itself, which
        /// may hold a value.
        message: String,
    },
    /// The section's config type rejected what the file has: a value of
    /// the wrong type or out of range, or a required field (one with no
    /// default) left out.
    Invalid {
        /// The section.
        section: String,
        /// Where deserializing stopped inside the section.
        ///
        /// The path can include table keys, array indices and enum labels
        /// from the file. A missing key is never read, so the path ends at
        /// the table missing it. An empty path refers to the section itself.
        path: Vec<String>,
        /// Why the field's type rejected the input or which required key is missing.
        ///
        /// The diagnostic may quote the rejected input of an ordinary field.
        /// An invalid [`SecretRef`] reports the expected reference syntax.
        message: String,
        /// The structural part of `path`: its table keys and array indices,
        /// up to the first step that is neither, such as an enum variant's
        /// label, which may come from a value.
        at: FieldPath,
    },
    /// A section no plugin claims, which is usually a typo or a plugin
    /// `main` forgot to register.
    UnknownSection {
        /// The section.
        section: String,
    },
    /// A key the section's config does not have. With defaults filling
    /// every gap, a typo would otherwise be silently ignored.
    UnknownKey {
        /// The section it is in.
        section: String,
        /// The key, dotted if it is nested.
        key: String,
        /// The key's structural path: its table keys and array indices, up
        /// to the first step that is neither, such as an `Option`'s.
        at: FieldPath,
    },
}

impl fmt::Display for LoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Read { path, error } => {
                write!(f, "cannot read config file {}: {error}", path.display())
            }
            Self::Parse {
                line: Some(line),
                column: Some(column),
                message,
            } => write!(
                f,
                "config file is not valid TOML: line {line}, column {column}: {message}"
            ),
            Self::Parse { message, .. } => write!(f, "config file is not valid TOML: {message}"),
            Self::Invalid {
                section,
                path,
                message,
                ..
            } => {
                write!(f, "[{section}")?;
                for step in path {
                    write!(f, ".{step}")?;
                }
                write!(f, "]: {message}")
            }
            Self::UnknownSection { section } => {
                write!(
                    f,
                    "[{section}] is not a section any registered plugin reads"
                )
            }
            Self::UnknownKey { section, key, .. } => write!(f, "[{section}] has no key `{key}`"),
        }
    }
}

impl LoadError {
    /// Why the file was rejected, as a reload's rejection takes it as a
    /// Fact. It keeps the file's structural names, its section names, table
    /// keys and array indices, and omits every value, command output and
    /// deserializer message.
    pub fn reject_reason(&self) -> RejectReason {
        let section = |s: &str| SectionName::from_table_key(s);
        match self {
            Self::Read { .. } => RejectReason::Unreadable,
            Self::Parse { line, column, .. } => RejectReason::Parse {
                line: *line,
                column: *column,
            },
            Self::Invalid { section: s, at, .. } => RejectReason::Invalid {
                section: section(s),
                at: at.clone(),
            },
            Self::UnknownSection { section: s } => RejectReason::UnknownSection {
                section: section(s),
            },
            Self::UnknownKey { section: s, at, .. } => RejectReason::UnknownKey {
                section: section(s),
                key: at.clone(),
            },
        }
    }
}

impl std::error::Error for LoadError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Read { error, .. } => Some(error),
            _ => None,
        }
    }
}

/// The driver's settings as loaded: the file's value for each key it sets,
/// and otherwise the Ecosystem's default, from its
/// [`DriverDefaults`].
///
/// [`typed::Snapshot::driver`] converts it to [`DriverSettings`] for
/// [`Driver::start`](ganzir::Driver::start).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DriverConfig {
    /// How many Messages a flow delivers in its turn of a round.
    pub quantum: NonZeroU32,
    /// How long Starting may last, set by the `starting-deadline` TOML key.
    pub starting_deadline: TimeLimit,
    /// How long Stopping may last, set by the `stopping-deadline` TOML key.
    pub stopping_deadline: TimeLimit,
}

/// `driver` as the `DriverSettings` `Driver::start` takes, each deadline
/// converted by [`DriverDefaults::from_millis`].
fn driver_settings<E: DriverDefaults>(driver: &DriverConfig) -> DriverSettings<E> {
    DriverSettings {
        quantum: driver.quantum,
        starting_deadline: driver.starting_deadline.millis().map(E::from_millis),
        stopping_deadline: driver.stopping_deadline.millis().map(E::from_millis),
    }
}

/// The `[driver]` section as the file has it: a key it leaves out is
/// `None`, and is filled from the Ecosystem's defaults before `load`
/// returns.
#[derive(Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
struct DriverFile {
    quantum: Option<NonZeroU32>,
    starting_deadline: Option<TimeLimit>,
    stopping_deadline: Option<TimeLimit>,
}

/// Takes `[driver]` out of `file` and reads it, filling each key it leaves
/// out from `E`'s [`DriverDefaults`].
fn read_driver<E: DriverDefaults>(file: &mut toml::Table) -> Result<DriverConfig, LoadError> {
    let driver: DriverFile = read(
        DRIVER_SECTION,
        file.remove(DRIVER_SECTION)
            .unwrap_or_else(|| toml::Value::Table(toml::Table::new())),
    )?;
    Ok(DriverConfig {
        quantum: driver.quantum.unwrap_or(E::QUANTUM),
        starting_deadline: driver
            .starting_deadline
            .unwrap_or(TimeLimit::from_millis(E::STARTING_DEADLINE_MS)),
        stopping_deadline: driver
            .stopping_deadline
            .unwrap_or(TimeLimit::from_millis(E::STOPPING_DEADLINE_MS)),
    })
}

/// A key a type ignored, with paths for the operator and the reload rejection.
struct Ignored {
    key: String,
    at: FieldPath,
}

impl Ignored {
    fn new(path: &serde_ignored::Path<'_>) -> Self {
        let mut steps = Vec::new();
        let mut cut = None;
        collect_steps(path, &mut steps, &mut cut);
        let structural = steps.iter().take(cut.unwrap_or(steps.len())).cloned();
        Self {
            // Rendered from the steps, so an `Option`'s `Some` adds nothing.
            key: FieldPath::from_steps(steps.iter().cloned()).to_string(),
            at: FieldPath::from_steps(structural),
        }
    }

    /// The `UnknownKey` error for it, in `section`.
    fn unknown_in(self, section: &str) -> LoadError {
        LoadError::UnknownKey {
            section: section.to_owned(),
            key: self.key,
            at: self.at,
        }
    }
}

/// Pushes `path`'s table keys and array indices from the root onto `steps`,
/// skipping every step that is neither, such as an `Option`'s `Some`. `cut`
/// is set to how many steps came before the first such step: the part a
/// reload's rejection may carry, since what follows it may come from a
/// value.
fn collect_steps(
    path: &serde_ignored::Path<'_>,
    steps: &mut Vec<PathStep>,
    cut: &mut Option<usize>,
) {
    let (parent, step) = match path {
        serde_ignored::Path::Root => return,
        serde_ignored::Path::Map { parent, key } => (parent, Some(PathStep::Key(key.clone()))),
        serde_ignored::Path::Seq { parent, index } => (parent, Some(PathStep::Index(*index))),
        serde_ignored::Path::Some { parent }
        | serde_ignored::Path::NewtypeStruct { parent }
        | serde_ignored::Path::NewtypeVariant { parent } => (parent, None),
    };
    collect_steps(parent, steps, cut);
    match step {
        Some(step) => steps.push(step),
        None => {
            cut.get_or_insert(steps.len());
        }
    }
}

/// Deserializes `value` as `T`, with the path of every key `T` ignored.
///
/// The ignored keys are complete even when deserializing fails, as long as
/// it failed after reading them.
fn read_ignoring<T: DeserializeOwned>(
    value: toml::Value,
) -> (
    Result<T, serde_path_to_error::Error<toml::de::Error>>,
    Vec<Ignored>,
) {
    let mut ignored = Vec::new();
    let result = {
        let mut on_ignored = |path: serde_ignored::Path<'_>| ignored.push(Ignored::new(&path));
        serde_path_to_error::deserialize(serde_ignored::Deserializer::new(value, &mut on_ignored))
    };
    (result, ignored)
}

fn invalid(section: &str, error: &serde_path_to_error::Error<toml::de::Error>) -> LoadError {
    let path: Vec<String> = error.path().iter().map(segment).collect();
    // The structural part only: a table key or array index, up to the
    // first step that is neither.
    let at = FieldPath::from_steps(error.path().iter().map_while(|step| match step {
        serde_path_to_error::Segment::Map { key } => Some(PathStep::Key(key.clone())),
        serde_path_to_error::Segment::Seq { index } => Some(PathStep::Index(*index)),
        serde_path_to_error::Segment::Enum { .. } | serde_path_to_error::Segment::Unknown => None,
    }));
    LoadError::Invalid {
        section: section.to_owned(),
        path,
        message: error.inner().message().to_owned(),
        at,
    }
}

/// Deserializes `value`, the whole of `section`, as `T`, naming where any
/// error is.
///
/// Both locations are structural, as in Cargo and axum: `serde_ignored`
/// reports the path of each key the type ignored, which is an unknown key,
/// and `serde_path_to_error` reports the path where deserializing failed.
/// serde's message is carried for display and never parsed.
fn read<T: DeserializeOwned>(section: &str, value: toml::Value) -> Result<T, LoadError> {
    let (result, unknown) = read_ignoring::<T>(value);
    // An unknown key first: a misspelt key also leaves the real one
    // missing, and the misspelling is what to fix.
    if let Some(ignored) = unknown.into_iter().next() {
        return Err(ignored.unknown_in(section));
    }
    result.map_err(|error| invalid(section, &error))
}

/// One step of a path into a section: a table key or an array index.
fn segment(segment: &serde_path_to_error::Segment) -> String {
    match segment {
        serde_path_to_error::Segment::Map { key } => key.clone(),
        serde_path_to_error::Segment::Seq { index } => index.to_string(),
        serde_path_to_error::Segment::Enum { variant } => variant.clone(),
        serde_path_to_error::Segment::Unknown => "?".to_owned(),
    }
}

#[cfg(test)]
mod tests;

/// A TOML parse error: toml's description and where it is, but not the
/// line itself, which may hold a value.
fn parse_error(text: &str, e: &toml::de::Error) -> LoadError {
    let (line, column) = match e.span() {
        Some(span) => {
            let before = text.get(..span.start).unwrap_or(text);
            let line = before.matches('\n').count().saturating_add(1);
            let column = before
                .rsplit('\n')
                .next()
                .unwrap_or(before)
                .chars()
                .count()
                .saturating_add(1);
            (Some(line), Some(column))
        }
        None => (None, None),
    };
    LoadError::Parse {
        line,
        column,
        message: e.message().trim_end().to_owned(),
    }
}

#[cfg(test)]
mod derived_tests;
#[cfg(test)]
mod secret_tests;
