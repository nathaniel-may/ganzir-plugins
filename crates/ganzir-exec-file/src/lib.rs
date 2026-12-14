//! Writes files that can be executed immediately after creation.
//!
//! A child forked by another thread can inherit a write descriptor until it execs, causing
//! Linux to reject a concurrent exec of that inode with `ETXTBSY` (see [golang/go#22315]).
//! A separate copy process writes the executable inode and exits before it is published.
//!
//! [golang/go#22315]: https://github.com/golang/go/issues/22315

#![deny(missing_docs)]

use std::fs::{self, Permissions};
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::Command;

/// Writes `contents` to a new file at `path` with Unix permissions `mode`.
///
/// With execute bits set, the caller can execute the file as soon as this returns,
/// even while other threads in this process fork. The destination directory must
/// support hard links, and the host must provide `/bin/cp`.
///
/// # Examples
///
/// ```
/// use std::process::Command;
///
/// let dir = tempfile::tempdir()?;
/// let script = dir.path().join("check");
/// ganzir_exec_file::write_executable(&script, b"#!/bin/sh\nexit 0\n", 0o700)?;
/// assert!(Command::new(script).status()?.success());
/// # Ok::<(), std::io::Error>(())
/// ```
///
/// # Errors
///
/// Returns [`io::ErrorKind::AlreadyExists`] if another file or symlink occupies
/// `path`. Returns an I/O error if it cannot stage, copy, set the mode, or
/// publish the executable.
#[expect(
    clippy::disallowed_methods,
    reason = "The staging directory needs private permissions, and the executable mode is set after the copy process exits"
)]
pub fn write_executable(path: &Path, contents: &[u8], mode: u32) -> io::Result<()> {
    let parent = path.parent().ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "executable path needs a parent",
        )
    })?;
    let parent = if parent.as_os_str().is_empty() {
        Path::new(".")
    } else {
        parent
    };
    let staging = tempfile::Builder::new()
        .permissions(Permissions::from_mode(0o700))
        .tempdir_in(parent)?;
    fs::write(staging.path().join("source"), contents)?;
    let output = Command::new("/bin/cp")
        .current_dir(staging.path())
        .args(["source", "executable"])
        .output()?;
    if !output.status.success() {
        return Err(io::Error::other(format!(
            "cp exited with {}: {}",
            output.status,
            String::from_utf8_lossy(&output.stderr).trim_end()
        )));
    }

    let executable = staging.path().join("executable");
    fs::set_permissions(&executable, Permissions::from_mode(mode))?;
    fs::hard_link(executable, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scripts_written_and_run_on_many_threads_all_start() {
        let dir = tempfile::tempdir().unwrap();
        let start = std::sync::Barrier::new(8);
        std::thread::scope(|scope| {
            for thread in 0..8 {
                let dir = &dir;
                let start = &start;
                scope.spawn(move || {
                    start.wait();
                    for iteration in 0..25 {
                        let script = dir.path().join(format!("script-{thread}-{iteration}"));
                        write_executable(&script, b"#!/bin/sh\nexit 0\n", 0o700).unwrap();
                        let status = Command::new(&script)
                            .status()
                            .unwrap_or_else(|error| panic!("{}: {error}", script.display()));
                        assert!(status.success(), "{}: {status}", script.display());
                    }
                });
            }
        });
    }

    #[test]
    fn existing_executable_keeps_its_contents_and_mode() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("script");
        write_executable(&path, b"#!/bin/sh\nexit 0\n", 0o751).unwrap();
        let error = write_executable(&path, b"#!/bin/sh\nexit 1\n", 0o700).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(fs::read(&path).unwrap(), b"#!/bin/sh\nexit 0\n");
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o751
        );
    }
}
