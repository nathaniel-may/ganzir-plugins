//! Compare the names GitHub reports on a pull request with the names asked for.

use alloc::{string::String, vec::Vec};
use serde_json::Value;

/// Collects one text field from every entry of an array.
pub(crate) fn names(entries: Option<&Value>, key: &str) -> Option<Vec<String>> {
    entries?
        .as_array()?
        .iter()
        .map(|entry| Some(entry.get(key)?.as_str()?.into()))
        .collect()
}

/// Splits off the names that GitHub's list includes, ignoring case as GitHub does.
pub(crate) fn present(asked: &[String], actual: &[String]) -> Vec<String> {
    asked
        .iter()
        .filter(|name| has(actual, name))
        .cloned()
        .collect()
}

/// Returns the names that GitHub's list lacks, ignoring case as GitHub does.
pub(crate) fn missing(asked: &[String], actual: &[String]) -> Vec<String> {
    asked
        .iter()
        .filter(|name| !has(actual, name))
        .cloned()
        .collect()
}

pub(crate) fn has(actual: &[String], name: &str) -> bool {
    // GitHub folds case beyond ASCII in label names.
    actual
        .iter()
        .any(|other| other.to_lowercase() == name.to_lowercase())
}
