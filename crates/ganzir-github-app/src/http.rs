//! The time limits every client that talks to GitHub keeps.

use std::fmt;
use std::time::Duration;

/// How long connecting to GitHub may take, on every client that talks to
/// it. Set it on the client you give [`AppAuth`](crate::AppAuth), which can't
/// set it itself.
pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

/// How long a stalled read from GitHub may wait, on every client that talks
/// to it. Set it on the client you give [`AppAuth`](crate::AppAuth), which
/// can't set it itself. It times out one stalled read only, and a client can
/// retry a transport failure, so it does not bound a request:
/// [`REQUEST_TIMEOUT`] does.
pub const READ_TIMEOUT: Duration = Duration::from_secs(60);

/// The deadline for one whole GitHub request as an adapter sends it: a
/// client's own retries and reading the body included. This library keeps it for
/// the requests it sends, and each adapter enforces it at its one send path,
/// so a request sent on a connection that died while the host slept fails at
/// most this long after it was sent, counted in awake time.
///
/// A request past it fails exactly as a transport failure does on its
/// path, with [`timed_out`]'s text: a read is an error, and a write is
/// unconfirmed, because it may have landed.
pub const REQUEST_TIMEOUT: Duration = Duration::from_secs(90);

/// The error for request `what` (such as `GET /repos/o/n/issues`) that
/// passed [`REQUEST_TIMEOUT`]: `what` as its path names it, followed by
/// `GitHub did not answer within 90 s`.
///
/// ```
/// assert_eq!(
///     ganzir_github_app::timed_out("GET /app"),
///     "GET /app: GitHub did not answer within 90 s"
/// );
/// ```
pub fn timed_out(what: impl fmt::Display) -> String {
    format!(
        "{what}: GitHub did not answer within {} s",
        REQUEST_TIMEOUT.as_secs()
    )
}
