//! The typed `[log]` section loaded by an application's main.

use alloc::string::String;

use ganzir_configurable::{Configurable, LiveConfigurable, SectionSchema, config_section};
use serde::{Deserialize, Serialize};

use crate::{Format, Level, Log};

impl Configurable for Log {
    type Config = LogConfig;
}

impl LiveConfigurable for Log {
    type Live = LogLevels;
}

/// An output's minimum severity.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum LogLevel {
    /// Failures requiring attention.
    Error,
    /// Conditions operators may need to address.
    Warn,
    /// Routine operational information.
    Info,
    /// Detail for diagnosing bugs, including Messages and Commands logged at debug.
    Debug,
}

impl From<LogLevel> for Level {
    fn from(level: LogLevel) -> Self {
        match level {
            LogLevel::Error => Self::Error,
            LogLevel::Warn => Self::Warn,
            LogLevel::Info => Self::Info,
            LogLevel::Debug => Self::Debug,
        }
    }
}

// The declaration owns each key once. LogConfig remains the startup
// type used by install and by the per-plugin loader, including its levels.
struct LogSection;

config_section! {
    plugin LogSection;
    restart struct LogRestart: Default {
        file: Option<String> => "file",
        stdout: Format => "stdout",
        file_format: Format => "file-format",
        digest_over: Option<usize> => "digest-over",
    }
    /// Sets independent severity thresholds for stdout and file output.
    ///
    /// # Examples
    ///
    /// ```
    /// use ganzir_log::{LogLevel, LogLevels};
    ///
    /// let levels = LogLevels { level: LogLevel::Warn, ..LogLevels::default() };
    /// assert_eq!(levels.file_level, LogLevel::Debug);
    /// ```
    #[derive(Copy, Serialize)]
    #[serde(rename_all = "kebab-case")]
    live pub struct LogLevels: Default {
        /// Standard output level. Defaults to info.
        pub level: LogLevel => "level",
        /// File level. Defaults to debug and only applies to a configured file.
        pub file_level: LogLevel => "file-level",
    }
}

impl Default for LogRestart {
    fn default() -> Self {
        Self {
            file: None,
            stdout: Format::Text,
            file_format: Format::Json,
            digest_over: None,
        }
    }
}

impl SectionSchema for Log {
    const KEYS: &'static [&'static str] = LogSection::KEYS;

    /// Reads the startup config and its live levels together, filling in omitted fields.
    ///
    /// Unrecognized keys are passed to the deserializer as
    /// [`IgnoredAny`](serde::de::IgnoredAny), so a loader tracking ignored
    /// keys can report them.
    ///
    /// # Errors
    ///
    /// Returns the deserializer's error for invalid section values or a
    /// failure reading the section.
    ///
    /// # Panics
    ///
    /// Propagates a panic from the supplied deserializer.
    fn deserialize_section<'de, D: serde::Deserializer<'de>>(
        input: D,
    ) -> Result<(LogConfig, LogLevels), D::Error> {
        let (restart, live) = LogSection::deserialize_section(input)?;
        Ok((LogConfig::from_parts(restart, live), live))
    }

    fn restart_changes(old: &LogConfig, new: &LogConfig, changed: impl FnMut(&'static str)) {
        LogSection::restart_changes(&LogRestart::from(old), &LogRestart::from(new), changed);
    }
}

impl From<&LogConfig> for LogRestart {
    fn from(config: &LogConfig) -> Self {
        Self {
            file: config.file.clone(),
            stdout: config.stdout,
            file_format: config.file_format,
            digest_over: config.digest_over,
        }
    }
}

impl Default for LogLevels {
    fn default() -> Self {
        Self {
            level: LogLevel::Info,
            file_level: LogLevel::Debug,
        }
    }
}

/// Configures log destinations, formats, severity thresholds and digesting at startup.
///
/// Use this type for the `[log]` section of bootstrap config. Omitted fields
/// use defaults, and direct deserialization rejects unknown fields. Only
/// [`Self::level`] and [`Self::file_level`] can be applied through live config.
///
/// # Examples
///
/// ```
/// use ganzir_log::{Format, LogConfig, LogLevel};
///
/// let config = LogConfig {
///     stdout: Format::Json,
///     level: LogLevel::Warn,
///     ..LogConfig::default()
/// };
/// assert_eq!(config.levels().level, LogLevel::Warn);
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "kebab-case")]
pub struct LogConfig {
    /// Appends to this path when configured and creates the file if absent.
    pub file: Option<String>,
    /// Standard output format. Defaults to text.
    pub stdout: Format,
    /// File format. Defaults to JSON.
    pub file_format: Format,
    /// Standard output level. Defaults to info.
    pub level: LogLevel,
    /// File level. Defaults to debug and only applies to a configured file.
    pub file_level: LogLevel,
    /// Replaces longer payload strings with a digest at this byte limit.
    ///
    /// The default, `None`, disables digesting.
    pub digest_over: Option<usize>,
}

impl Default for LogConfig {
    fn default() -> Self {
        Self::from_parts(LogRestart::default(), LogLevels::default())
    }
}

impl LogConfig {
    fn from_parts(restart: LogRestart, live: LogLevels) -> Self {
        let LogRestart {
            file,
            stdout,
            file_format,
            digest_over,
        } = restart;
        let LogLevels { level, file_level } = live;
        Self {
            file,
            stdout,
            file_format,
            digest_over,
            level,
            file_level,
        }
    }

    /// Returns the startup values of both live log levels.
    pub fn levels(&self) -> LogLevels {
        LogLevels {
            level: self.level,
            file_level: self.file_level,
        }
    }
}
