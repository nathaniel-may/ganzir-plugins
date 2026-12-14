//! Choose the merge method from the application's list and what GitHub allows.

use alloc::vec::Vec;
use serde::Deserialize;
use serde_json::Value;

/// A way to merge a pull request into its base.
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all(deserialize = "lowercase"))]
pub enum MergeMethod {
    /// Adds a merge commit that keeps the branch's commits.
    Merge,
    /// Combines the branch's commits into one commit on the base.
    Squash,
    /// Replays the branch's commits onto the base one by one.
    Rebase,
}

impl MergeMethod {
    const ALL: [Self; 3] = [Self::Merge, Self::Squash, Self::Rebase];

    /// Returns the name in GitHub's REST API.
    pub(crate) fn rest_name(self) -> &'static str {
        match self {
            Self::Merge => "merge",
            Self::Squash => "squash",
            Self::Rebase => "rebase",
        }
    }

    /// Returns the name in GitHub's GraphQL API.
    pub(crate) fn graphql_name(self) -> &'static str {
        match self {
            Self::Merge => "MERGE",
            Self::Squash => "SQUASH",
            Self::Rebase => "REBASE",
        }
    }
}

/// The merge settings in GitHub's answer about a repository.
///
/// GitHub leaves a setting out when the token may not see it.
#[derive(Deserialize)]
pub(crate) struct MergeFlags {
    allow_merge_commit: Option<bool>,
    allow_squash_merge: Option<bool>,
    allow_rebase_merge: Option<bool>,
    pub(crate) allow_auto_merge: Option<bool>,
}

impl MergeFlags {
    /// Lists the methods that aren't switched off.
    pub(crate) fn methods(&self) -> Vec<MergeMethod> {
        MergeMethod::ALL
            .into_iter()
            .filter(|method| {
                let flag = match method {
                    MergeMethod::Merge => self.allow_merge_commit,
                    MergeMethod::Squash => self.allow_squash_merge,
                    MergeMethod::Rebase => self.allow_rebase_merge,
                };
                // GitHub refuses the merge itself if a hidden setting forbids the method.
                flag != Some(false)
            })
            .collect()
    }
}

/// One rule that applies to the base branch.
#[derive(Deserialize)]
pub(crate) struct BranchRule {
    #[serde(rename = "type")]
    kind: alloc::string::String,
    #[serde(default)]
    parameters: Value,
}

impl BranchRule {
    pub(crate) fn requires_merge_queue(&self) -> bool {
        self.kind == "merge_queue"
    }

    /// Takes the methods that this rule forbids out of the list.
    pub(crate) fn narrow(&self, methods: &mut Vec<MergeMethod>) {
        match self.kind.as_str() {
            "required_linear_history" => methods.retain(|method| *method != MergeMethod::Merge),
            "pull_request" => {
                let named = self.parameters.get("allowed_merge_methods");
                if let Some(named) = named.and_then(Value::as_array) {
                    methods.retain(|method| {
                        named
                            .iter()
                            .any(|name| name.as_str() == Some(method.rest_name()))
                    });
                }
            }
            _ => {}
        }
    }
}
