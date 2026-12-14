//! The Request to push a bundle, and its answers.

use alloc::{string::String, vec::Vec};
use ganzir_github::{
    Allowable, Failure, Level, Permission, Permissions, Repository, WorkflowChanges, Write,
    WriteAnswer, permissions,
};

const PUSH: Permissions = permissions![(Permission::CONTENTS, Level::Write)];
const PUSH_WORKFLOWS: Permissions = permissions![
    (Permission::CONTENTS, Level::Write),
    (Permission::WORKFLOWS, Level::Write),
];

/// Puts the one branch in a git bundle onto a repository.
///
/// The bundle must hold exactly [branch](Self::branch) at
/// [commit](Self::commit), with its whole history. It is checked before
/// anything is sent. The push then lands only if the branch is where
/// [expected](Self::expected) says when the server applies it, and only as a
/// fast-forward. Nothing is ever forced.
///
/// Done means the commit was in the branch's history when the plugin read it.
/// That includes a branch that was at the commit already. The adapter starts
/// at most one git push. If the response is lost, the plugin reads the branch,
/// and answers [Unknown](WriteAnswer::Unknown) if its history lacks the
/// commit, because the push may still land. If the server reports that the
/// branch moved after a push may have been sent, the plugin retries a failed
/// branch read within [Limits](crate::Limits) and answers Unknown if none of
/// the reads succeed.
/// The expected old ref protects a concurrent update while the ref differs
/// from that expectation. The same Request can apply again if someone
/// restores the expected old commit or removes a branch expected to be absent.
///
/// # Examples
///
/// ```
/// use ganzir_github::{Access, Repositories, Repository, WorkflowChanges};
/// use ganzir_github_push::{Expected, PushBundle};
///
/// let repo = Repository { owner: "octo".into(), name: "widgets".into() };
/// let access = Access::full()
///     .limited(Repositories::Only(vec![repo.clone()]))
///     .allow::<PushBundle>()?
///     .build();
/// let request = access.request(PushBundle {
///     repo,
///     bundle: "/srv/incoming/fix-typo.bundle".into(),
///     branch: "fix-typo".into(),
///     commit: "6dcb09b5b57875f334f61aebed695e2e4193db5e".into(),
///     expected: Expected::Absent {
///         starts_from: Some("c5b97d5ae6c19d5c5df71a34c7fbeeda2479ccbc".into()),
///     },
///     workflow_changes: WorkflowChanges::Refuse,
/// })?;
/// # let _ = request;
/// # Ok::<(), ganzir_github::AccessError>(())
/// ```
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PushBundle {
    /// The repository to push to.
    pub repo: Repository,
    /// The absolute path of the bundle, which must be a regular file.
    ///
    /// The plugin copies the file and never changes or deletes it.
    pub bundle: String,
    /// The branch's name, without `refs/heads/`.
    pub branch: String,
    /// The full commit ID, in lowercase, that the bundle puts on the branch.
    pub commit: String,
    /// What the branch should be on the server now.
    pub expected: Expected,
    /// Whether the push may change files under `.github/workflows`.
    ///
    /// With [WorkflowChanges::Refuse], the bundle's files are compared with
    /// the commit the branch is at now, or with the commit that a new branch
    /// [starts from](Expected::Absent::starts_from). So is every pushed commit
    /// that builds on that one, and a pushed commit beside it is compared with
    /// its own parents. A change that a later commit takes back is refused
    /// too. A renamed file counts as one removed and one added.
    pub workflow_changes: WorkflowChanges,
}

/// What a branch should be on the server before a push.
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Expected {
    /// The branch doesn't exist yet.
    Absent {
        /// The full commit ID that the new branch starts from.
        ///
        /// The bundle's branch must build on it. Workflow files are compared
        /// with it, so name a commit that the repository already has and
        /// trusts. The plugin doesn't check that it has it. With None, a push
        /// that refuses workflow changes answers
        /// [WorkflowChangesUnknown](PushRefusal::WorkflowChangesUnknown).
        starts_from: Option<String>,
    },
    /// The branch is at this full commit ID.
    At(String),
}

impl Expected {
    /// Returns the commit that the bundle's branch has to build on, if any.
    pub(crate) fn base(&self) -> Option<&str> {
        match self {
            Self::Absent { starts_from } => starts_from.as_deref(),
            Self::At(commit) => Some(commit),
        }
    }

    /// Returns where the branch has to be on the server.
    pub(crate) fn found(&self) -> Found {
        match self {
            Self::Absent { .. } => Found::Absent,
            Self::At(commit) => Found::At(commit.clone()),
        }
    }
}

/// Where a branch was found on the server.
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Found {
    /// The branch doesn't exist.
    Absent,
    /// The branch is at this full commit ID.
    At(String),
}

/// A ref that a bundle holds.
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BundleRef {
    /// The full name of the ref, such as `refs/heads/main` or `HEAD`.
    pub name: String,
    /// The ID of the object it points to.
    pub commit: String,
}

/// What a push does to a workflow file.
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkflowChange {
    /// The file is new, or was renamed to this path.
    Added,
    /// The file has other contents or another mode.
    Changed,
    /// The file is gone, or was renamed from this path.
    Removed,
}

/// A file under `.github/workflows` that a push would change.
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkflowFile {
    /// The file's path in the repository.
    ///
    /// Bytes that aren't UTF-8 are replaced. It is empty for a file that isn't
    /// named because the list was too long.
    pub path: String,
    /// What the push does to it.
    pub change: WorkflowChange,
}

/// A secret that GitHub found in the pushed commits.
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FoundSecret {
    /// What GitHub takes it for, such as "GitHub Personal Access Token".
    pub kind: String,
    /// Each place where GitHub says it is.
    pub locations: Vec<SecretLocation>,
}

/// A place where GitHub found a secret.
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SecretLocation {
    /// The commit ID, as GitHub gives it.
    pub commit: String,
    /// The file's path, followed by a colon and the line.
    pub path: String,
}

/// The part of a [PushBundle] that can't be used as it is.
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InvalidPart {
    /// The owner or name has a character that GitHub doesn't allow in one.
    Repository,
    /// The bundle's path isn't absolute.
    BundlePath,
    /// Git or GitHub doesn't allow a branch of this name, or it starts with a hyphen.
    Branch,
    /// The commit isn't 40 lowercase hexadecimal digits.
    Commit,
    /// The commit in [Expected] isn't 40 lowercase hexadecimal digits.
    Expected,
}

/// Reports why a bundle push was refused.
///
/// [Rejected](Self::Rejected) can describe a refusal of curl's repeated
/// copy, even if the first copy landed, when someone moved the branch back to
/// where the Request expected it before the read.
///
/// A login that lacks access to the repository isn't among them. It answers
/// [Failure::AccessDenied], or [Failure::NotFound] where GitHub conceals the
/// repository.
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PushRefusal {
    /// A part of the Request can't be used, so git was never run.
    Invalid(InvalidPart),
    /// The bundle couldn't be read, isn't a bundle, is damaged, or holds a malformed object.
    BundleUnreadable {
        /// What was wrong with it.
        reason: String,
    },
    /// The bundle is larger than the application's limit.
    BundleTooLarge {
        /// The limit, in bytes.
        max_bytes: u64,
    },
    /// The bundle holds something else, or more than the one branch.
    OtherContents {
        /// Everything that the bundle holds.
        refs: Vec<BundleRef>,
    },
    /// The bundle builds on history that it doesn't hold.
    MissingCommits {
        /// The commits it says it needs.
        ///
        /// Empty if it doesn't say so, as when it was made from a shallow clone.
        commits: Vec<String>,
    },
    /// The branch isn't where the Request said.
    ///
    /// Done means the commit was in the branch's history when the plugin read it.
    /// After a push may have been sent, this refusal doesn't show that it didn't
    /// land: the branch may have lost the commit since, or its history couldn't
    /// be read. Read the branch before pushing again.
    BranchMoved {
        /// Where it was found. None means no push was sent and the read failed.
        now: Option<Found>,
    },
    /// The bundle's commit doesn't build on the commit the branch should be at.
    NotFastForward,
    /// The new branch doesn't build on the commit it should start from.
    NotFromStart,
    /// The push changes workflow files, and the Request refuses that.
    ChangesWorkflows {
        /// The files under `.github/workflows` that it changes.
        files: Vec<WorkflowFile>,
    },
    /// The Request refuses workflow changes and gives nothing to compare a new branch with.
    ///
    /// Set [starts_from](Expected::Absent::starts_from).
    WorkflowChangesUnknown,
    /// GitHub requires its permission to change workflow files for this push.
    WorkflowsNotPermitted {
        /// GitHub's credential-redacted explanation.
        reason: String,
    },
    /// GitHub found secrets in the pushed commits.
    SecretsFound {
        /// The secrets and where they are, if GitHub said so in a known form.
        secrets: Vec<FoundSecret>,
    },
    /// A branch protection or a rule of the repository forbids the push.
    RuleViolation {
        /// GitHub's credential-redacted explanation.
        reason: String,
    },
    /// The server refused the push for another reason.
    Rejected {
        /// The server's credential-redacted explanation.
        reason: String,
    },
    /// Git isn't where the application said, or can't be run.
    GitMissing,
    /// The installed git lacks something that the plugin relies on.
    GitTooOld {
        /// What git said its version was.
        found: String,
        /// The oldest version that works.
        needed: GitVersion,
    },
    /// Something on this machine failed, such as a full disk, before anything was sent.
    LocalFailure {
        /// What failed.
        reason: String,
    },
}

/// A version of git, without its patch level.
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct GitVersion {
    /// The first number.
    pub major: u32,
    /// The second number.
    pub minor: u32,
}

/// Reports the outcome of a [PushBundle] Request.
///
/// Done means the commit was in the branch's history when the plugin read it.
/// Git's report that the server moved the branch to the commit is such a read.
/// [Unknown](WriteAnswer::Unknown), and [PushRefusal::BranchMoved] or
/// [PushRefusal::Rejected] after a push may have been sent, don't show that the
/// push didn't land. Read the branch before sending it again.
pub type PushAnswer = WriteAnswer<(), PushRefusal>;

impl Allowable for PushBundle {
    const REQUEST_NAME: &'static str = "github-push-bundle";
    const RESPONSE_NAME: &'static str = "github-bundle-pushed";
    const PERMISSION_SETS: &'static [Permissions] = &[PUSH, PUSH_WORKFLOWS];
    type Mode = Write;
    type Output = ();
    type Refusal = PushRefusal;

    fn repository(&self) -> &Repository {
        &self.repo
    }

    fn permissions(&self) -> Permissions {
        match self.workflow_changes {
            WorkflowChanges::Allow => PUSH_WORKFLOWS,
            WorkflowChanges::Refuse => PUSH,
        }
    }
}

impl PushBundle {
    /// Returns what rules the Request out before git is run.
    pub(crate) fn unusable(&self) -> Option<PushRefusal> {
        let invalid = |part| Some(PushRefusal::Invalid(part));
        if !is_repo_part(&self.repo.owner) || !is_repo_part(&self.repo.name) {
            invalid(InvalidPart::Repository)
        } else if !self.bundle.starts_with('/') || self.bundle.contains('\0') {
            invalid(InvalidPart::BundlePath)
        } else if !is_branch(&self.branch) {
            invalid(InvalidPart::Branch)
        } else if !is_commit(&self.commit) {
            invalid(InvalidPart::Commit)
        } else if self.expected.base().is_some_and(|base| !is_commit(base)) {
            invalid(InvalidPart::Expected)
        } else if self.workflow_changes == WorkflowChanges::Refuse && self.expected.base().is_none()
        {
            Some(PushRefusal::WorkflowChangesUnknown)
        } else {
            None
        }
    }
}

pub(crate) fn not_done(refusal: PushRefusal) -> PushAnswer {
    WriteAnswer::NotDone(Failure::Operation(refusal))
}

/// Accepts a full SHA-1 object ID other than the null one, which would delete the branch.
fn is_commit(text: &str) -> bool {
    text.len() == 40
        && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        && text.bytes().any(|b| b != b'0')
}

fn is_repo_part(text: &str) -> bool {
    !matches!(text, "" | "." | "..")
        && text
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

/// Applies the rules of `git check-ref-format --branch`, and GitHub's against `refs/`.
fn is_branch(name: &str) -> bool {
    let parts = || name.split('/');
    !name.is_empty()
        && name != "HEAD"
        && name != "@"
        && !name.starts_with('-')
        && !name.starts_with("refs/")
        && !name.ends_with('.')
        && !name.contains("..")
        && !name.contains("@{")
        && !name
            .chars()
            .any(|c| c.is_control() || " ~^:?*[\\".contains(c))
        && parts()
            .all(|part| !part.is_empty() && !part.starts_with('.') && !part.ends_with(".lock"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::string::ToString;

    #[test]
    fn a_branch_name_that_looks_like_an_option_a_path_or_a_refspec_is_not_usable() {
        for name in [
            "",
            "-f",
            "--upload-pack=touch /tmp/x",
            "../other",
            "a/../b",
            "/etc/passwd",
            "a//b",
            "a/",
            ".hidden",
            "a/.b",
            "a.lock",
            "a/b.lock/c",
            "a.",
            "a:b",
            "a:refs/heads/main",
            "a b",
            "a\tb",
            "a\nb",
            "a\0b",
            "a\u{7f}",
            "a*",
            "a?",
            "a[b",
            "a~1",
            "a^",
            "a\\b",
            "a@{1}",
            "@",
            "HEAD",
            "refs/heads/main",
        ] {
            assert!(!is_branch(name), "{name:?}");
        }
        for name in [
            "main",
            "release/1.x",
            "a-b_c",
            "x@y",
            "füü",
            "+a",
            "'$(id)'",
        ] {
            assert!(is_branch(name), "{name:?}");
        }
    }

    #[test]
    fn a_commit_is_a_full_lowercase_id_and_never_the_null_one() {
        assert!(is_commit("6dcb09b5b57875f334f61aebed695e2e4193db5e"));
        for id in [
            "0000000000000000000000000000000000000000",
            "6DCB09B5B57875F334F61AEBED695E2E4193DB5E",
            "6dcb09b",
            "main",
            "-dcb09b5b57875f334f61aebed695e2e4193db5e",
        ] {
            assert!(!is_commit(id), "{id}");
        }
    }

    #[test]
    fn a_repository_name_cannot_lead_to_another_address() {
        for name in [
            "", ".", "..", "a/b", "a?b", "a#b", "a@b", "a%2fb", "a b", "a\nb",
        ] {
            assert!(!is_repo_part(name), "{name:?}");
        }
        assert!(is_repo_part("my.repo_1-x"));
    }

    #[test]
    fn only_a_push_that_allows_workflow_changes_asks_for_that_permission() {
        let mut push = PushBundle {
            repo: Repository {
                owner: "octo".into(),
                name: "widgets".into(),
            },
            bundle: "/b".into(),
            branch: "b".into(),
            commit: "a".repeat(40),
            expected: Expected::Absent { starts_from: None },
            workflow_changes: WorkflowChanges::Allow,
        };
        assert_eq!(
            push.permissions().to_string(),
            "contents: write, metadata: read, workflows: write"
        );
        push.workflow_changes = WorkflowChanges::Refuse;
        assert_eq!(
            push.permissions().to_string(),
            "contents: write, metadata: read"
        );
        assert!(
            !push
                .permissions()
                .covers(permissions![(Permission::WORKFLOWS, Level::Read)])
        );
    }
}
