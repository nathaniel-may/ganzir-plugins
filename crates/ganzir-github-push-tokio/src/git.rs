//! Run git with nothing of the machine's or the bundle's own configuration.

use std::{
    io,
    path::{Path, PathBuf},
    process::Stdio,
};

use futures_util::future::try_join;
use nix::{
    sys::signal::{Signal, killpg},
    unistd::Pid,
};
use tokio::{
    io::{AsyncRead, AsyncReadExt},
    process::Command,
};

/// The most output of a git command to keep. The rest is read and dropped.
const MAX_OUTPUT: usize = 1024 * 1024;

/// Where git is, and where pushes are prepared.
///
/// # Examples
///
/// ```
/// use ganzir_github_push_tokio::Git;
///
/// let installed = Git::default();
/// let chosen = Git::at("/opt/git/bin/git").with_temp_dir("/var/tmp");
/// # let _ = (installed, chosen);
/// ```
#[derive(Debug, Clone)]
pub struct Git {
    program: PathBuf,
    temp_dir: Option<PathBuf>,
}

impl Default for Git {
    /// Looks for `git` on the application's `PATH`.
    fn default() -> Self {
        Self::at("git")
    }
}

impl Git {
    /// Runs the git at this absolute path, or looks for this name on the `PATH`.
    ///
    /// It has to be git 2.34 or later. If it can't be run, each push answers
    /// [GitMissing](ganzir_github_push::PushRefusal::GitMissing).
    pub fn at(program: impl Into<PathBuf>) -> Self {
        Self {
            program: program.into(),
            temp_dir: None,
        }
    }

    /// Prepares pushes in directories under this one instead of the system's.
    ///
    /// It needs room for the largest bundles, twice over, and for the branch's
    /// history that a read after a push may fetch. Programs in it must
    /// be allowed to run, because git's hook is one. Otherwise each push
    /// answers [LocalFailure](ganzir_github_push::PushRefusal::LocalFailure).
    #[must_use]
    pub fn with_temp_dir(mut self, directory: impl Into<PathBuf>) -> Self {
        self.temp_dir = Some(directory.into());
        self
    }

    /// Makes a directory that only this user can enter.
    pub(crate) fn directory(&self) -> io::Result<tempfile::TempDir> {
        // `tempdir` gives only this user access on Unix.
        let name = "git-push-";
        match &self.temp_dir {
            Some(parent) => tempfile::Builder::new().prefix(name).tempdir_in(parent),
            None => tempfile::Builder::new().prefix(name).tempdir(),
        }
    }

    /// Prepares a git command for the bare repository in `directory`.
    ///
    /// `protocol` is the one kind of address that git may open.
    pub(crate) fn command(&self, directory: &Path, protocol: &str) -> Command {
        let mut command = Command::new(&self.program);
        isolate(&mut command, directory);
        command
            .env("GIT_DIR", directory)
            .env("GIT_ALLOW_PROTOCOL", protocol)
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_ATTR_NOSYSTEM", "1")
            .env("GIT_NO_LAZY_FETCH", "1")
            .args(["-c", "credential.helper="])
            .args(["-c", "core.askPass="])
            // Git would leave these running in the background.
            .args(["-c", "gc.auto=0"])
            .args(["-c", "maintenance.auto=false"]);
        command
    }
}

/// Gives a program an environment of its own.
pub(crate) fn isolate(command: &mut Command, directory: &Path) {
    command
        .current_dir(directory)
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .env("HOME", directory)
        // The plugin reads what git writes, which is translated otherwise.
        .env("LC_ALL", "C");
}

/// What a program that ended wrote, and its exit status.
pub(crate) struct Ran {
    /// The exit status, or None if a signal ended it.
    pub(crate) code: Option<i32>,
    pub(crate) stdout: Vec<u8>,
    pub(crate) stderr: Vec<u8>,
    /// Whether it wrote more to its standard output than is kept.
    pub(crate) cut: bool,
}

impl Ran {
    pub(crate) fn succeeded(&self) -> bool {
        self.code == Some(0)
    }

    pub(crate) fn errors(&self) -> String {
        String::from_utf8_lossy(&self.stderr).into_owned()
    }
}

/// Kills a process group unless it has ended.
struct Group(Option<Pid>);

impl Drop for Group {
    fn drop(&mut self) {
        if let Some(group) = self.0 {
            // It may just have ended.
            let _ = killpg(group, Signal::SIGKILL);
        }
    }
}

/// Runs a program to its end.
///
/// If the future is dropped first, the program is killed with every process it
/// started, so that none goes on sending or keeps the login.
pub(crate) async fn run(command: Command) -> io::Result<Ran> {
    run_between(command, Stdio::null(), Stdio::piped()).await
}

/// Does the same with an input, and an output that can be a file.
pub(crate) async fn run_between(
    mut command: Command,
    input: Stdio,
    output: Stdio,
) -> io::Result<Ran> {
    let mut child = command
        .stdin(input)
        .stdout(output)
        .stderr(Stdio::piped())
        .process_group(0)
        .kill_on_drop(true)
        .spawn()?;
    // Dropped before `child`, whose ID can't be reused until then.
    let mut group = Group(
        child
            .id()
            .and_then(|id| i32::try_from(id).ok())
            .map(Pid::from_raw),
    );
    let (stdout, stderr) = (child.stdout.take(), child.stderr.take());
    let ((stdout, cut), (stderr, _)) = try_join(read(stdout), read(stderr)).await?;
    let status = child.wait().await?;
    group.0 = None;
    Ok(Ran {
        code: status.code(),
        stdout,
        stderr,
        cut,
    })
}

/// Reads to the end, keeps the first whole lines, and says whether there were more.
///
/// A pipe that isn't there holds none.
async fn read(pipe: Option<impl AsyncRead + Unpin>) -> io::Result<(Vec<u8>, bool)> {
    let Some(mut pipe) = pipe else {
        return Ok((Vec::new(), false));
    };
    let mut kept = Vec::new();
    let limit = u64::try_from(MAX_OUTPUT).unwrap_or(u64::MAX);
    (&mut pipe).take(limit).read_to_end(&mut kept).await?;
    let cut = tokio::io::copy(&mut pipe, &mut tokio::io::sink()).await? > 0;
    if cut {
        // Half a line could hold half a credential, which nothing would recognize.
        let whole = kept.iter().rposition(|byte| *byte == b'\n' || *byte == 0);
        kept.truncate(whole.map_or(0, |end| end + 1));
    }
    Ok((kept, cut))
}
