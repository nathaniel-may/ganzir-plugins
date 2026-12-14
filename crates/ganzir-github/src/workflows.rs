//! The choice of what to do about changes to workflow files.

/// Says what to do about a write that changes workflow files.
///
/// A file under `.github/workflows` runs with the repository's secrets, so
/// a change to one is a bigger step than a change to other code.
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkflowChanges {
    /// Goes ahead whether or not a workflow file changes.
    ///
    /// The Request's token carries GitHub's permission to change workflow
    /// files, so the App's installation must have been granted it.
    Allow,
    /// Refuses when a file under `.github/workflows` changes.
    ///
    /// The changed files are read before the write, which isn't sent if one
    /// was added, changed, removed, or renamed into or out of that directory,
    /// or if the list can't be read whole. The token doesn't carry GitHub's
    /// permission to change workflow files.
    Refuse,
}
