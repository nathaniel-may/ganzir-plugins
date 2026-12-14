//! Repository identities and permission declarations for GitHub App installation tokens.
//!
//! Declare the permissions next to the operation that needs them. Each set
//! includes the metadata read permission GitHub grants to every token.
//!
//! ```
//! use ganzir_github_permissions::{Level, Permission, Permissions, permissions};
//!
//! const READ_SOURCE: Permissions = permissions![(Permission::CONTENTS, Level::Read)];
//! assert!(READ_SOURCE.covers(Permissions::METADATA));
//! ```
#![no_std]
#![forbid(unsafe_code)]
#![deny(missing_docs)]

extern crate alloc;

use alloc::{string::String, vec::Vec};
use core::{cmp::Ordering, fmt};
use serde::Serialize;

/// Identifies a GitHub repository by its owner and name.
///
/// ```
/// use ganzir_github_permissions::Repository;
/// let repo = Repository { owner: "octo".into(), name: "widgets".into() };
/// assert_eq!(repo.to_string(), "octo/widgets");
/// ```
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
pub struct Repository {
    /// The user or organization that owns the repo.
    pub owner: String,
    /// The repo's name within its owner.
    pub name: String,
}

impl fmt::Display for Repository {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}/{}", self.owner, self.name)
    }
}

/// Selects the repositories a limited handle can access.
#[derive(Debug, Clone)]
pub enum Repositories {
    /// Allows only the listed repositories.
    Only(Vec<Repository>),
    /// Allows every repository except those listed.
    Except(Vec<Repository>),
}

impl Repositories {
    /// Tests membership using GitHub's case-insensitive repository names.
    pub fn allows(&self, repo: &Repository) -> bool {
        let has = |repos: &[Repository]| {
            repos.iter().any(|other| {
                other.owner.eq_ignore_ascii_case(&repo.owner)
                    && other.name.eq_ignore_ascii_case(&repo.name)
            })
        };
        match self {
            Self::Only(repos) => has(repos),
            Self::Except(repos) => !has(repos),
        }
    }
}

/// Names a GitHub repository permission.
///
/// The constants use the names documented by the
/// [installation token endpoint](https://docs.github.com/en/rest/apps/apps#create-an-installation-access-token-for-an-app).
/// Use [`Self::new`] for additional permission names.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Permission(&'static str);

macro_rules! repository_permissions {
    ($($(#[$doc:meta])* $constant:ident = $name:literal;)*) => {
        impl Permission {
            $($(#[$doc])* pub const $constant: Self = Self::new($name);)*
        }
    };
}

repository_permissions! {
    /// Manage Actions runs, workflows, and artifacts.
    ACTIONS = "actions";
    /// Manage repository settings, access, and rules.
    ADMINISTRATION = "administration";
    /// Manage build artifact metadata.
    ARTIFACT_METADATA = "artifact_metadata";
    /// Manage artifact attestations.
    ATTESTATIONS = "attestations";
    /// Manage checks.
    CHECKS = "checks";
    /// Access code quality data.
    CODE_QUALITY = "code_quality";
    /// Manage Codespaces.
    CODESPACES = "codespaces";
    /// Access repository content, branches, and releases.
    CONTENTS = "contents";
    /// Manage repository Dependabot secrets.
    DEPENDABOT_SECRETS = "dependabot_secrets";
    /// Manage deployments.
    DEPLOYMENTS = "deployments";
    /// Manage discussions.
    DISCUSSIONS = "discussions";
    /// Manage Actions environments.
    ENVIRONMENTS = "environments";
    /// Manage repository interaction limits.
    INTERACTION_LIMITS = "interaction_limits";
    /// Manage repository issues.
    ISSUES = "issues";
    /// Manage merge queues.
    MERGE_QUEUES = "merge_queues";
    /// Read repository metadata.
    METADATA = "metadata";
    /// Manage packages published to GitHub Packages.
    PACKAGES = "packages";
    /// Manage GitHub Pages.
    PAGES = "pages";
    /// Manage pull requests.
    PULL_REQUESTS = "pull_requests";
    /// Access custom repository properties.
    REPOSITORY_CUSTOM_PROPERTIES = "repository_custom_properties";
    /// Manage repository projects.
    REPOSITORY_PROJECTS = "repository_projects";
    /// Manage secret scanning alerts.
    SECRET_SCANNING_ALERTS = "secret_scanning_alerts";
    /// Manage Actions secrets.
    SECRETS = "secrets";
    /// Manage repository security events such as code scanning alerts.
    SECURITY_EVENTS = "security_events";
    /// Access a designated file.
    SINGLE_FILE = "single_file";
    /// Manage commit statuses.
    STATUSES = "statuses";
    /// Manage Dependabot alerts.
    VULNERABILITY_ALERTS = "vulnerability_alerts";
    /// Manage repository webhooks.
    WEBHOOKS = "repository_hooks";
    /// Update Actions workflow files.
    WORKFLOWS = "workflows";
}

impl Permission {
    /// Names a permission, including one added by GitHub after this release.
    pub const fn new(name: &'static str) -> Self {
        Self(name)
    }

    /// Returns GitHub's API name for this permission.
    pub const fn as_str(self) -> &'static str {
        self.0
    }
}

/// Specifies a repository permission's access level, in increasing order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Level {
    /// Read access.
    Read,
    /// Read and write access.
    Write,
    /// Administrative access.
    Admin,
}

impl Level {
    /// Returns GitHub's API name for this level.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::Write => "write",
            Self::Admin => "admin",
        }
    }
}

/// Explains why a permission declaration cannot form a set.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InvalidPermissions {
    /// The same API name was listed more than once.
    Duplicate(Permission),
    /// Metadata was declared at a level other than read.
    MetadataLevel,
}

impl fmt::Display for InvalidPermissions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Duplicate(permission) => write!(f, "{} appears twice", permission.as_str()),
            Self::MetadataLevel => f.write_str("metadata must be read"),
        }
    }
}

impl core::error::Error for InvalidPermissions {}

/// A set of repository permissions including `metadata: read`.
///
/// Declaration order has no effect on equality or the order of iteration.
/// Use [`permissions!`] to declare a constant set.
// design-basis:ganzir-github-app/operations-declare-their-access
#[derive(Clone, Copy)]
pub struct Permissions(&'static [(Permission, Level)]);

impl Permissions {
    /// Grants read access to repository metadata alone.
    pub const METADATA: Self = Self(&[]);

    /// Builds a permission set, adding metadata read access implicitly.
    ///
    /// # Errors
    ///
    /// Returns [`InvalidPermissions::Duplicate`] for repeated permission
    /// names or [`InvalidPermissions::MetadataLevel`] for elevated metadata access.
    pub const fn new(entries: &'static [(Permission, Level)]) -> Result<Self, InvalidPermissions> {
        let mut rest = entries;
        while let Some((&(permission, level), after)) = rest.split_first() {
            if same_name(permission, Permission::METADATA) && !matches!(level, Level::Read) {
                return Err(InvalidPermissions::MetadataLevel);
            }
            let mut subsequent = after;
            while let Some((&(other, _), tail)) = subsequent.split_first() {
                if same_name(permission, other) {
                    return Err(InvalidPermissions::Duplicate(permission));
                }
                subsequent = tail;
            }
            rest = after;
        }
        Ok(Self(entries))
    }

    /// Iterates over permissions in API name order, including metadata.
    pub fn iter(self) -> impl Iterator<Item = (Permission, Level)> {
        let mut previous = None;
        core::iter::from_fn(move || {
            let entry = self
                .0
                .iter()
                .copied()
                .filter(|(permission, _)| *permission != Permission::METADATA)
                .chain([(Permission::METADATA, Level::Read)])
                .filter(|(permission, _)| previous.is_none_or(|last| *permission > last))
                .min_by_key(|(permission, _)| *permission)?;
            previous = Some(entry.0);
            Some(entry)
        })
    }

    /// Tests whether this set grants every requested permission at its level or higher.
    ///
    /// # Examples
    ///
    /// ```
    /// use ganzir_github_permissions::{Level, Permission, permissions};
    ///
    /// let read = permissions![(Permission::CONTENTS, Level::Read)];
    /// let write = permissions![(Permission::CONTENTS, Level::Write)];
    /// assert!(write.covers(read));
    /// assert!(!read.covers(write));
    /// ```
    // design-basis:ganzir-github-app/limits-refuse-first-and-only-narrow
    pub fn covers(self, requested: Self) -> bool {
        requested.iter().all(|(permission, level)| {
            permission == Permission::METADATA
                || self
                    .0
                    .iter()
                    .any(|(allowed, maximum)| *allowed == permission && *maximum >= level)
        })
    }
}

const fn same_name(a: Permission, b: Permission) -> bool {
    let mut a = a.as_str().as_bytes();
    let mut b = b.as_str().as_bytes();
    while let (Some((&left, a_rest)), Some((&right, b_rest))) = (a.split_first(), b.split_first()) {
        if left != right {
            return false;
        }
        a = a_rest;
        b = b_rest;
    }
    a.is_empty() && b.is_empty()
}

impl PartialEq for Permissions {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}

impl Eq for Permissions {}

impl PartialOrd for Permissions {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Permissions {
    fn cmp(&self, other: &Self) -> Ordering {
        self.iter().cmp(other.iter())
    }
}

impl fmt::Display for Permissions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (index, (permission, level)) in self.iter().enumerate() {
            if index > 0 {
                f.write_str(", ")?;
            }
            write!(f, "{}: {}", permission.as_str(), level.as_str())?;
        }
        Ok(())
    }
}

impl fmt::Debug for Permissions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}

/// Declares a const [`Permissions`] set and rejects invalid declarations at compile time.
///
/// ```
/// use ganzir_github_permissions::{Level, Permission, permissions};
///
/// let read = permissions![(Permission::ISSUES, Level::Read)];
/// assert_eq!(read.to_string(), "issues: read, metadata: read");
/// ```
///
/// ```compile_fail
/// use ganzir_github_permissions::{Level, Permission, permissions};
///
/// let ambiguous = permissions![(Permission::ISSUES, Level::Read), (Permission::ISSUES, Level::Write)];
/// ```
///
/// Metadata is always read, so declaring it at another level is rejected too:
///
/// ```compile_fail
/// use ganzir_github_permissions::{Level, Permission, permissions};
///
/// let elevated = permissions![(Permission::METADATA, Level::Write)];
/// ```
// design-basis:ganzir-github-app/operations-declare-their-access
#[macro_export]
macro_rules! permissions {
    ($($entry:expr),* $(,)?) => {
        const {
            match $crate::Permissions::new(&[$($entry),*]) {
                Ok(permissions) => permissions,
                Err(_) => panic!("invalid repository permission set"),
            }
        }
    };
}

/// Returns `<redacted>` if any of `text` looks like a GitHub credential, and `text` as it is otherwise.
///
/// It looks for these, and for nothing else:
///
/// - GitHub's token prefixes: `ghs_`, `ghp_`, `gho_`, `ghu_`, `ghr_` and `github_pat_`;
/// - the header or footer of a PEM private key;
/// - three parts joined by dots of which the first starts with `eyJ`, as a JWT's do;
/// - a word of exactly 40 hexadecimal digits, which is also what a commit id looks like.
///
/// All of `text` is replaced, because a match can be wrong about where a credential ends.
///
/// # Examples
///
/// ```
/// use ganzir_github_permissions::redact_credentials;
///
/// assert_eq!(redact_credentials("ghp_abc may not push"), "<redacted>");
/// assert_eq!(redact_credentials("hunter2 may not push"), "hunter2 may not push");
/// ```
// design-basis:ganzir-github-app/credentials-stay-out-of-output
pub fn redact_credentials(text: &str) -> String {
    if text.contains("PRIVATE KEY-----")
        || ["ghs_", "ghp_", "gho_", "ghu_", "ghr_", "github_pat_"]
            .iter()
            .any(|prefix| text.contains(prefix))
        || text
            .split(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_')))
            // A sentence can end with a credential.
            .map(|word| word.trim_matches('.'))
            .any(|word| {
                (word.starts_with("eyJ") && word.split('.').count() == 3)
                    || (word.len() == 40 && word.bytes().all(|byte| byte.is_ascii_hexdigit()))
            })
    {
        "<redacted>".into()
    } else {
        text.into()
    }
}

#[cfg(test)]
mod credentials_tests {
    use super::redact_credentials;
    use alloc::{format, string::String};

    #[test]
    fn every_known_credential_shape_redacts_the_whole_message() {
        let digits = "0123456789abcdef0123456789ABCDEF01234567";
        assert_eq!(digits.len(), 40);
        for credential in [
            "ghs_x",
            "ghp_x",
            "gho_x",
            "ghu_x",
            "ghr_x",
            "github_pat_x",
            "-----BEGIN RSA PRIVATE KEY-----",
            "-----END PRIVATE KEY-----",
            "eyJhbGciOi.eyJpc3Mi.c2ln-_",
            digits,
        ] {
            for text in [
                String::from(credential),
                format!("refused {credential}"),
                format!("refused {credential}."),
                format!("refused ({credential}...)"),
                format!("token={credential}, try again"),
            ] {
                assert_eq!(redact_credentials(&text), "<redacted>", "{text}");
            }
        }
        for harmless in [
            "eyJ is how a JWT starts.",
            "version 1.2.3 is not supported.",
            "0123456789abcdef is not a commit.",
        ] {
            assert_eq!(redact_credentials(harmless), harmless);
        }
    }
}
