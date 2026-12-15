//! [`FileChanges`]: what one accepted revision of the config file changed.

use alloc::string::String;
use alloc::vec::Vec;

/// Reports typed live updates and restart-only locations from an accepted config revision.
///
/// Changes are relative to the previous accepted revision, using equality
/// on the loaded values with defaults applied.
///
/// Each changed live section builds an application update of type `U`
/// from the section name and its current live values. Changes to
/// restart-only keys contribute their locations to [`restart`](Self::restart).
/// Declare command references under restart-only keys for location-only
/// reporting.
///
/// An edit that changes no typed value, such as `"60 seconds"` rewritten
/// as `"1 minute"`, a comment, or a key deleted that equalled its default,
/// gives empty changes.
///
/// # Examples
///
/// ```
/// use ganzir_configurable::FileChanges;
///
/// let mut changes = FileChanges::<()>::empty();
/// changes.restart.push(("server".into(), "port".into()));
/// assert!(!changes.is_empty());
/// ```
// design-basis:ganzir-config/live-config-contract
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct FileChanges<U> {
    /// One update per registration whose `Live` values changed, in
    /// registration order.
    pub live: Vec<U>,
    /// Each restart-only key that changed, as `(section, key)`: the key's
    /// TOML name at the top level of its section. Sorted by section, then
    /// key. A `[driver]` key is restart-only.
    pub restart: Vec<(String, String)>,
}

impl<U> FileChanges<U> {
    /// Creates a report with no live updates or restart locations.
    pub const fn empty() -> Self {
        Self {
            live: Vec::new(),
            restart: Vec::new(),
        }
    }

    /// Returns whether the report contains neither live updates nor restart locations.
    pub fn is_empty(&self) -> bool {
        self.live.is_empty() && self.restart.is_empty()
    }
}

impl<U> Default for FileChanges<U> {
    fn default() -> Self {
        Self::empty()
    }
}
