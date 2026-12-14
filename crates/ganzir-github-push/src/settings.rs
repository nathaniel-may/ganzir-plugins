//! Where to push to, and the limits on it.

use alloc::{string::String, vec::Vec};
use core::fmt;
use ganzir_github::Repository;

/// The server to push to and the limits on each push.
///
/// # Examples
///
/// ```
/// use ganzir_github_push::{Limits, Settings};
///
/// let settings = Settings::new("https://github.com")?.with_limits(Limits {
///     push_ms: 60_000,
///     max_bundle_bytes: 50 * 1024 * 1024,
///     ..Limits::default()
/// });
/// # let _ = settings;
/// # Ok::<(), ganzir_github_push::InvalidServer>(())
/// ```
#[derive(Debug, Clone)]
pub struct Settings {
    server: String,
    pub(crate) limits: Limits,
}

/// The time and size that a push may take.
///
/// A push that has begun can take up to [push_ms](Self::push_ms), then
/// an immediate read to explain a moved branch, the scheduled reads, and a
/// read of the branch's history.
/// Give the application's driver a Stopping deadline that covers this.
#[derive(Debug, Clone)]
pub struct Limits {
    /// Maximum time to copy and list the bundle, and again to unpack and check it.
    pub check_ms: u64,
    /// Maximum time for the push, including getting a token.
    pub push_ms: u64,
    /// Maximum time for each read of where the branch is, and for the read of its history.
    pub read_ms: u64,
    /// Delays before reads after a lost reply or a failed read of a moved branch.
    ///
    /// A moved-branch refusal gets an immediate read. If it fails and the push
    /// may have been sent, this schedule governs the retries. Each delay starts
    /// after the preceding step finishes.
    pub reads_after_ms: Vec<u64>,
    /// The largest bundle to accept.
    ///
    /// The plugin copies the bundle and unpacks the copy, so a push can need
    /// more than twice this much space while it runs.
    pub max_bundle_bytes: u64,
}

impl Default for Limits {
    /// Allows ten minutes for each step, and bundles of 1 GiB.
    fn default() -> Self {
        Self {
            check_ms: 600_000,
            push_ms: 600_000,
            read_ms: 10_000,
            reads_after_ms: alloc::vec![0, 1_000, 2_000, 4_000],
            max_bundle_bytes: 1024 * 1024 * 1024,
        }
    }
}

/// Explains that a server's address can't be used.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InvalidServer;

impl fmt::Display for InvalidServer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(
            "a git server's address is http or https, a host and perhaps a path, \
             with no user, query or fragment",
        )
    }
}

impl core::error::Error for InvalidServer {}

impl Settings {
    /// Pushes to the repositories of this server, with the default [Limits].
    ///
    /// It is `https://github.com`, or the address of a GitHub Enterprise
    /// Server. This is not the address of the API. The token crosses the
    /// network unencrypted to an `http` address.
    ///
    /// # Errors
    ///
    /// Returns [InvalidServer] unless the address is `http` or `https` with a
    /// host, and without a user, a query or a fragment.
    pub fn new(server: impl Into<String>) -> Result<Self, InvalidServer> {
        let server = server.into();
        let server = server.trim_end_matches('/');
        let rest = server
            .strip_prefix("https://")
            .or_else(|| server.strip_prefix("http://"))
            .ok_or(InvalidServer)?;
        let host = rest.split('/').next().unwrap_or_default();
        let plain = rest
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-._~:/[]".contains(&b));
        if host.is_empty() || host.starts_with(':') || !plain || rest.contains("..") {
            return Err(InvalidServer);
        }
        Ok(Self {
            server: server.into(),
            limits: Limits::default(),
        })
    }

    /// Sets the time and size that a push may take.
    #[must_use]
    pub fn with_limits(mut self, limits: Limits) -> Self {
        self.limits = limits;
        self
    }

    /// Returns the address that the login is sent to, and no other.
    pub(crate) fn server(&self) -> &str {
        &self.server
    }

    pub(crate) fn url(&self, repo: &Repository) -> String {
        alloc::format!("{}/{repo}.git", self.server)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_that_could_lead_elsewhere_is_invalid() {
        for server in [
            "",
            "github.com",
            "ssh://github.com",
            "ext::sh -c id",
            "file:///srv",
            "https://",
            "https:///x",
            "https://:80",
            "https://user@github.com",
            "https://user:word@github.com",
            "https://github.com?x",
            "https://github.com#x",
            "https://git hub.com",
            "https://github.com/a/../b",
            "https://github.com\n",
            "https://github.com/%2e%2e",
        ] {
            assert_eq!(Settings::new(server).err(), Some(InvalidServer), "{server}");
        }
        let repo = Repository {
            owner: "octo".into(),
            name: "widgets".into(),
        };
        let url = |server| Settings::new(server).map(|settings| settings.url(&repo));
        assert_eq!(
            url("https://github.com/").as_deref(),
            Ok("https://github.com/octo/widgets.git")
        );
        assert_eq!(
            url("http://127.0.0.1:80/git").as_deref(),
            Ok("http://127.0.0.1:80/git/octo/widgets.git")
        );
    }
}
