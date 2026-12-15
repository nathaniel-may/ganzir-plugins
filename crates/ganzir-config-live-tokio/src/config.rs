//! Startup settings for periodic config file reads.

use std::time::Duration;

use ganzir_config::{TimeLimit, config_section};
use serde::{Deserialize, Deserializer, de};

/// Registers the Tokio file watcher's restart-only settings.
///
/// Use `ganzir_config::typed::restart_only::<FileWatcherSection, _>(name)`
/// with the section name the application gives its operators.
pub struct FileWatcherSection;

config_section! {
    plugin FileWatcherSection;

    /// Controls the interval between config file reads when no watch event arrives.
    ///
    /// The `poll-interval` key defaults to `"30 seconds"`, and `"none"`
    /// leaves the watcher dependent on filesystem events. Changes take effect
    /// on restart. Pass [`Self::poll_interval`] to
    /// [`FileWatcher::with_poll_interval`](crate::FileWatcher::with_poll_interval).
    restart pub struct FileWatcherConfig: Default {
        poll_interval: PollInterval => "poll-interval",
    }
}

impl FileWatcherConfig {
    /// Returns the configured interval to pass to the watcher.
    pub fn poll_interval(&self) -> TimeLimit {
        self.poll_interval.0
    }
}

impl Default for FileWatcherConfig {
    fn default() -> Self {
        Self {
            poll_interval: PollInterval::DEFAULT,
        }
    }
}

/// Reports a zero config polling interval.
///
/// Use a positive duration for periodic reads or [`TimeLimit::None`]
/// to use filesystem events alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InvalidPollInterval;

impl std::fmt::Display for InvalidPollInterval {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("poll-interval must be a positive duration such as \"30 seconds\", or \"none\"")
    }
}

impl std::error::Error for InvalidPollInterval {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PollInterval(TimeLimit);

impl PollInterval {
    // File events keep ordinary saves responsive, so periodic reads can be infrequent.
    pub(crate) const DEFAULT: Self = Self(TimeLimit::After(30_000));

    pub(crate) fn new(value: TimeLimit) -> Result<Self, InvalidPollInterval> {
        match value {
            TimeLimit::After(0) => Err(InvalidPollInterval),
            _ => Ok(Self(value)),
        }
    }

    pub(crate) fn duration(self) -> Option<Duration> {
        match self.0 {
            TimeLimit::None => None,
            TimeLimit::After(ms) => Some(Duration::from_millis(ms)),
        }
    }
}

impl<'de> Deserialize<'de> for PollInterval {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Self::new(TimeLimit::deserialize(deserializer)?).map_err(de::Error::custom)
    }
}
