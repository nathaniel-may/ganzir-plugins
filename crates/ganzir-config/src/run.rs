//! The command runner a [`SecretRef`](crate::SecretRef) and a
//! [`Derived`](crate::Derived) share: once through `sh -c`, stdout read,
//! stderr dropped unread.

use std::io;
use std::process::{Command, Stdio};

use crate::secret::Wipe;

/// Why a command gave no output to read. None of these hold its stdout or
/// stderr.
pub(crate) enum RunFailure {
    /// `sh` could not be started.
    Spawn(io::Error),
    /// A non-zero status, or a signal (`code` is `None`).
    Exit { code: Option<i32> },
    /// The command succeeded, but its output is not UTF-8.
    NotUtf8,
}

/// The command's stdout, overwritten with zeros when it goes out of scope,
/// whichever way [`run`] returns.
struct Output(Vec<u8>);

impl Drop for Output {
    fn drop(&mut self) {
        self.0.wipe();
    }
}

/// Runs `command` once through `sh -c`, with stdin and stderr on
/// `/dev/null`, and hands its stdout, with one trailing newline (`\n` or
/// `\r\n`) trimmed, to `read`.
///
/// The output stays in a buffer this function owns and overwrites with
/// zeros on every path; `read` only borrows it.
pub(crate) fn run<R>(command: &str, read: impl FnOnce(&str) -> R) -> Result<R, RunFailure> {
    let output = Command::new("sh")
        .arg("-c")
        .arg(command)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .map_err(RunFailure::Spawn)?;
    let stdout = Output(output.stdout);
    if !output.status.success() {
        return Err(RunFailure::Exit {
            code: output.status.code(),
        });
    }
    let text = std::str::from_utf8(&stdout.0).map_err(|_| RunFailure::NotUtf8)?;
    let text = match text.strip_suffix('\n') {
        Some(text) => text.strip_suffix('\r').unwrap_or(text),
        None => text,
    };
    Ok(read(text))
}
