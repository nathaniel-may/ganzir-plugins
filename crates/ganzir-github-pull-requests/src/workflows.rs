//! Recognize changes to workflow files and GitHub's refusal to make them.

use alloc::{string::String, vec::Vec};
use ganzir_github::HttpAnswer;

use crate::ChangedFile;

const WORKFLOWS: &str = ".github/workflows";

/// Keeps the files that a workflow change touches, including a rename's old path.
pub(crate) fn workflow_files(files: Vec<ChangedFile>) -> Vec<ChangedFile> {
    let inside = |path: &str| {
        path.strip_prefix(WORKFLOWS)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
    };
    files
        .into_iter()
        .filter(|file| inside(&file.path) || file.previous_path.as_deref().is_some_and(inside))
        .collect()
}

/// Returns GitHub's explanation if it refused for lack of the workflow permission.
///
/// GitHub doesn't document this refusal. It answers that it is "refusing to
/// allow a GitHub App to create or update workflow … without `workflows`
/// permission".
pub(crate) fn refused_for_workflows(answer: &HttpAnswer) -> Option<String> {
    let says = answer.raw_refusal_message().to_ascii_lowercase();
    (says.contains("workflow") && says.contains("permission")).then(|| answer.refusal_message())
}
