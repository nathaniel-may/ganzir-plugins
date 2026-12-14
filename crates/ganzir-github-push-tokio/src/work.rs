//! Carry out each piece of work with git.

use std::{
    io,
    path::{Path, PathBuf},
    process::Stdio,
    sync::Arc,
    time::Duration,
};

use base64::{Engine, engine::general_purpose::STANDARD};
use ganzir_github_app::{InstallationToken, MintError, TokenSource};
use ganzir_github_push::{
    BundleRef, End, Event, Fault, Found, GitPush, Guard, History, Located, NoLogin, Opened, Pushed,
    Remote, Unpacked, token_was_refused, workflow_files,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    process::Command,
    time::{Instant, timeout_at},
};

use crate::git::{Git, Ran, isolate, run, run_between};

const WORKFLOWS: &str = ".github/workflows";
/// What a server's answer has in place of a branch that doesn't exist.
const NO_COMMIT: &str = "0000000000000000000000000000000000000000";
/// The hook writes one of these files when git asks it about the branch.
const SENDING: &str = "push-may-be-sent";
const REFUSED: &str = "push-refused";
/// Where the branch is fetched to, to read its history.
const LOCATED: &str = "refs/github-push/located";

/// Flaws in old but honest commits that don't affect which files a commit has.
///
/// The oldest git that the plugin accepts knows them all. Git stops at an unknown one.
const HARMLESS_FLAWS: [&str; 10] = [
    "badDate",
    "badDateOverflow",
    "badEmail",
    "badTimezone",
    "missingEmail",
    "missingNameBeforeEmail",
    "missingSpaceBeforeDate",
    "missingSpaceBeforeEmail",
    "zeroPaddedDate",
    "zeroPaddedFilemode",
];

pub(crate) fn local(what: &str, error: impl std::fmt::Display) -> Fault {
    Fault::Local {
        reason: format!("{what}: {error}"),
    }
}

fn unreadable(reason: impl std::fmt::Display) -> Fault {
    Fault::Unreadable {
        reason: reason.to_string(),
    }
}

/// Runs git, and tells its absence from its other troubles.
async fn git(command: Command) -> Result<Ran, Fault> {
    run(command).await.map_err(not_run)
}

fn not_run(error: io::Error) -> Fault {
    match error.kind() {
        io::ErrorKind::NotFound | io::ErrorKind::PermissionDenied => Fault::GitMissing,
        _ => local("could not run git", error),
    }
}

/// Runs git, which has to succeed.
async fn git_ok(command: Command, what: &str) -> Result<Ran, Fault> {
    git(command).await?.expect_success(what)
}

impl Ran {
    fn expect_success(self, what: &str) -> Result<Self, Fault> {
        if self.succeeded() {
            return Ok(self);
        }
        let errors = self.errors();
        Err(local(what, errors.lines().next().unwrap_or("git failed")))
    }
}

fn copied_bundle(directory: &Path) -> PathBuf {
    directory.join("pushed.bundle")
}

/// Copies the bundle and lists what it holds.
pub(crate) async fn open(
    program: &Git,
    directory: &Path,
    bundle: &str,
    max_bytes: u64,
) -> Result<Opened, Fault> {
    let mut version = program.command(directory, "");
    version.arg("version");
    let version = git_ok(version, "git version failed").await?;
    let copy = copied_bundle(directory);
    copy_bundle(Path::new(bundle), &copy, max_bytes).await?;
    let mut init = program.command(directory, "");
    init.args(["init", "--quiet", "--bare", "--template="]);
    git_ok(init, "could not make a repository").await?;
    let mut list = program.command(directory, "file");
    list.args(["bundle", "list-heads"]).arg(&copy);
    let listed = git(list).await?;
    if !listed.succeeded() {
        return Err(unreadable("the file isn't a git bundle"));
    }
    // The logic has to see every ref, or it would take the first for the only one.
    if listed.cut {
        return Err(unreadable("the bundle lists more than 1 MiB of refs"));
    }
    let refs = String::from_utf8_lossy(&listed.stdout)
        .lines()
        .filter_map(|line| line.split_once(' '))
        .map(|(commit, name)| BundleRef {
            name: name.into(),
            commit: commit.into(),
        })
        .collect();
    Ok(Opened {
        git: String::from_utf8_lossy(&version.stdout).trim().into(),
        refs,
    })
}

/// Copies a regular file, so that nobody can change it while git reads it.
async fn copy_bundle(from: &Path, to: &Path, max_bytes: u64) -> Result<(), Fault> {
    // Don't follow a link, and don't wait for someone to write to a pipe.
    let flags = nix::libc::O_NOFOLLOW | nix::libc::O_NONBLOCK;
    let mut source = tokio::fs::OpenOptions::new()
        .read(true)
        .custom_flags(flags)
        .open(from)
        .await
        .map_err(unreadable)?;
    let opened = source.metadata().await.map_err(unreadable)?;
    if !opened.is_file() {
        return Err(unreadable("the bundle isn't a regular file"));
    }
    let full = |error| local("could not copy the bundle", error);
    let mut target = tokio::fs::File::create_new(to).await.map_err(full)?;
    let mut copied = 0_u64;
    let mut buffer = vec![0; 256 * 1024];
    loop {
        let length = source.read(&mut buffer).await.map_err(unreadable)?;
        if length == 0 {
            break;
        }
        copied = copied.saturating_add(u64::try_from(length).unwrap_or(u64::MAX));
        if copied > max_bytes {
            return Err(Fault::TooLarge);
        }
        target.write_all(&buffer[..length]).await.map_err(full)?;
    }
    target.flush().await.map_err(full)
}

/// Unpacks the copied bundle in its empty repository and looks at its commits.
pub(crate) async fn unpack(
    program: &Git,
    directory: &Path,
    name: &str,
    commit: &str,
    base: Option<&str>,
    list_workflows: bool,
) -> Result<Unpacked, Fault> {
    let mut fetch = program.command(directory, "file");
    fetch
        .args(["fetch", "--quiet", "--no-tags", "--no-recurse-submodules"])
        .arg("--")
        .arg(copied_bundle(directory))
        .arg(format!("{name}:{name}"));
    let fetched = git(fetch).await?;
    if !fetched.succeeded() {
        return Ok(Unpacked::NotFetched {
            errors: fetched.errors(),
        });
    }
    // Git compares malformed trees wrongly, which could hide a file from the checks below.
    // `fetch.fsckObjects` doesn't apply to bundles before git 2.46.
    let mut check = program.command(directory, "");
    for flaw in HARMLESS_FLAWS {
        check.args(["-c", &format!("fsck.{flaw}=ignore")]);
    }
    check.args(["fsck", "--strict", "--no-dangling", "--no-progress"]);
    let checked = git(check).await?;
    if !checked.succeeded() {
        return Ok(Unpacked::NotFetched {
            errors: checked.errors(),
        });
    }
    let mut resolve = program.command(directory, "");
    resolve.args(["rev-parse", "--verify", &format!("{name}^{{commit}}")]);
    let resolved = git_ok(resolve, "could not read the branch").await?;
    if String::from_utf8_lossy(&resolved.stdout).trim() != commit {
        return Ok(Unpacked::NotFetched {
            errors: "fatal: the bundle's branch isn't at the commit that it lists".into(),
        });
    }
    let Some(base) = base else {
        return Ok(Unpacked::Whole {
            on_base: true,
            workflow_files: Vec::new(),
        });
    };
    let mut ancestry = program.command(directory, "");
    ancestry.args(["merge-base", "--is-ancestor", base, commit]);
    let ancestry = git(ancestry).await?;
    let errors = ancestry.errors();
    // The repository holds the branch's whole history and nothing else.
    let unheld = errors.starts_with("fatal: Not a valid commit name");
    let on_base = match ancestry.code {
        Some(0) => true,
        Some(1) => false,
        _ if unheld => false,
        _ => {
            let why = errors.lines().next().unwrap_or("git failed");
            return Err(local("could not compare commits", why));
        }
    };
    let mut output = Vec::new();
    if on_base && list_workflows {
        output = changed_workflows(program, directory, base, commit).await?;
    }
    Ok(Unpacked::Whole {
        on_base,
        workflow_files: workflow_files(&output),
    })
}

/// Lists the workflow files that any pushed commit changes.
///
/// Each commit that builds on the base is compared with the base, the branch's
/// own commit first. A commit beside that line, which a merge brought in, may
/// have older files, so it is compared with its own parents.
async fn changed_workflows(
    program: &Git,
    directory: &Path,
    base: &str,
    commit: &str,
) -> Result<Vec<u8>, Fault> {
    let what = "could not compare the workflow files";
    let range = format!("{base}..{commit}");
    // Without renames, a file that moves in or out is one added or removed.
    let listing = ["--no-renames", "--name-status", "-z"];

    let path = directory.join("pushed-commits");
    let full = |error| local(what, error);
    let file = std::fs::File::create_new(&path).map_err(full)?;
    let mut descendants = program.command(directory, "");
    // `git diff-tree` takes the second commit on a line for the first one's parent.
    let line = format!("--format=%H {base}");
    descendants.args(["log", "--ancestry-path", &line, &range]);
    run_between(descendants, Stdio::null(), file.into())
        .await
        .map_err(not_run)?
        .expect_success(what)?;
    let mut compare = program.command(directory, "");
    compare
        .args(["diff-tree", "--stdin", "--no-commit-id", "-r"])
        .args(listing)
        .args(["--", WORKFLOWS]);
    let file = std::fs::File::open(&path).map_err(full)?;
    let mut output = run_between(compare, file.into(), Stdio::piped())
        .await
        .map_err(not_run)?
        .expect_success(what)?
        .stdout;
    // Too long a listing is cut after a field. A status without its file still counts.
    if output.iter().filter(|byte| **byte == 0).count() % 2 == 1 {
        output.push(0);
    }

    let mut each = program.command(directory, "");
    // For a merge, `-c` lists what differs from every parent.
    each.args(["log", "--full-history", "-c", "--format="])
        .args(listing)
        .args([&range, "--", WORKFLOWS]);
    output.extend(git_ok(each, what).await?.stdout);
    Ok(output)
}

/// A branch on the server, with what it takes to reach it.
pub(crate) struct Connection<'a> {
    pub(crate) git: &'a Git,
    pub(crate) tokens: &'a dyn TokenSource,
    /// The bundle's repository.
    pub(crate) directory: &'a Path,
    pub(crate) remote: &'a Remote,
}

/// A token, as git is given it.
struct Credential {
    token: Arc<InstallationToken>,
    basic: String,
}

impl Credential {
    fn new(token: Arc<InstallationToken>) -> Option<Self> {
        let text = token.expose();
        if text.is_empty() || text.contains(|c: char| c.is_control()) {
            return None;
        }
        let basic = STANDARD.encode(format!("x-access-token:{text}"));
        Some(Self { token, basic })
    }

    fn hide(&self, text: &[u8]) -> String {
        String::from_utf8_lossy(text)
            .replace(&self.basic, "<redacted>")
            .replace(self.token.expose(), "<redacted>")
    }
}

impl Connection<'_> {
    async fn credential(&self) -> Result<Credential, NoLogin> {
        let login = &self.remote.login;
        let token = self.tokens.token(&login.repo, login.permissions).await;
        let token = token.map_err(|error| match error {
            MintError::NotInstalled { .. } | MintError::Refused(_) => NoLogin::Refused,
            MintError::Failed(_) => NoLogin::Unavailable,
        })?;
        Credential::new(token).ok_or(NoLogin::Unavailable)
    }

    /// Prepares a command that talks to the server, and to nobody else.
    fn command(&self, credential: &Credential) -> Command {
        let server = &self.remote.server;
        let scheme = server.split(':').next().unwrap_or_default();
        let mut command = self.git.command(self.directory, scheme);
        let header = format!("http.{server}/.extraHeader");
        command
            .args(["-c", "http.followRedirects=false"])
            // curl sends a request again by itself when a connection that it had used
            // before breaks. It doesn't use one again if the server's answer says
            // `Connection: close`, which the header below asks for. Without that answer it
            // can, whatever the request says, and no setting of git prevents it.
            // HTTP/2 has no header for that.
            .args(["-c", "http.version=HTTP/1.1"])
            .env("GIT_CONFIG_COUNT", "2")
            .env("GIT_CONFIG_KEY_0", &header)
            .env(
                "GIT_CONFIG_VALUE_0",
                format!("Authorization: Basic {}", credential.basic),
            )
            .env("GIT_CONFIG_KEY_1", &header)
            .env("GIT_CONFIG_VALUE_1", "Connection: close");
        command
    }

    /// Has the token source forget a token that the server refused.
    fn judge(&self, credential: &Credential, ran: &Ran) {
        if token_was_refused(&ran.errors()) {
            let login = &self.remote.login;
            let token = &credential.token;
            self.tokens.rejected(&login.repo, login.permissions, token);
        }
    }

    /// Pushes once, if `begin` allows git to start.
    pub(crate) async fn push(
        &self,
        commit: &str,
        expected: &Found,
        deadline: Instant,
        begin: impl FnOnce() -> bool,
    ) -> Event {
        let late = Event::Pushed(Pushed::NotStarted(Fault::Deadline));
        match timeout_at(deadline, guard_branch(self.directory, expected)).await {
            Ok(Ok(())) => {}
            Ok(Err(fault)) => return Event::Pushed(Pushed::NotStarted(fault)),
            Err(_) => return late,
        }
        let credential = match timeout_at(deadline, self.credential()).await {
            Ok(Ok(credential)) => credential,
            Ok(Err(reason)) => return Event::Pushed(Pushed::NoLogin(reason)),
            Err(_) => return late,
        };
        let mut command = self.command(&credential);
        command
            // Asks the server which commits it has, to send only the others.
            .args(["-c", "push.negotiate=true"])
            .args(["push", "--porcelain", "--no-recurse-submodules", "--"])
            .arg(&self.remote.url)
            .arg(format!("{commit}:{}", self.remote.name));
        if !begin() {
            return Event::Stopped;
        }
        let ran = timeout_at(deadline, git(command)).await;
        // Git has ended or been killed. If the hook outlived it, git can't hear of it.
        let guard = if self.directory.join(SENDING).exists() {
            Guard::Passed
        } else if self.directory.join(REFUSED).exists() {
            Guard::Refused
        } else {
            Guard::NotReached
        };
        let ended = |end, stdout, stderr| {
            Event::Pushed(Pushed::Ran(GitPush {
                guard,
                end,
                stdout,
                stderr,
            }))
        };
        match ran {
            Ok(Ok(ran)) => {
                self.judge(&credential, &ran);
                let end = if ran.succeeded() {
                    End::Succeeded
                } else {
                    End::Failed
                };
                let (stdout, stderr) = (credential.hide(&ran.stdout), credential.hide(&ran.stderr));
                ended(end, stdout, stderr)
            }
            Ok(Err(fault)) if guard == Guard::NotReached => {
                Event::Pushed(Pushed::NotStarted(fault))
            }
            Ok(Err(_)) => ended(End::Failed, String::new(), String::new()),
            Err(_) => ended(End::TimedOut, String::new(), String::new()),
        }
    }

    /// Asks the server where the branch is, after a wait.
    pub(crate) async fn locate(&self, after: Duration, limit: Duration) -> Located {
        tokio::time::sleep(after).await;
        match tokio::time::timeout(limit, self.find()).await {
            Ok(Some(found)) => Located::Found(found),
            _ => Located::Failed,
        }
    }

    async fn find(&self) -> Option<Found> {
        let credential = self.credential().await.ok()?;
        let mut command = self.command(&credential);
        command
            .args(["ls-remote", "--refs", "--"])
            .arg(&self.remote.url)
            .arg(&self.remote.name);
        let ran = git(command).await.ok()?;
        self.judge(&credential, &ran);
        // Git also lists longer names that end in this one, so a part of the list
        // doesn't show that the branch is gone.
        if !ran.succeeded() || ran.cut {
            return None;
        }
        let commit = String::from_utf8_lossy(&ran.stdout)
            .lines()
            .filter_map(|line| line.split_once('\t'))
            .find(|(_, name)| *name == self.remote.name)
            .map(|(commit, _)| commit.to_owned());
        Some(commit.map_or(Found::Absent, Found::At))
    }
}

impl Connection<'_> {
    /// Fetches the branch and reports whether its history holds the commit.
    pub(crate) async fn history(&self, commit: &str, limit: Duration) -> History {
        tokio::time::timeout(limit, self.trace(commit))
            .await
            .ok()
            .flatten()
            .unwrap_or(History::Unread)
    }

    async fn trace(&self, commit: &str) -> Option<History> {
        let credential = self.credential().await.ok()?;
        let mut fetch = self.command(&credential);
        fetch
            .args(["fetch", "--quiet", "--no-tags", "--no-recurse-submodules"])
            .args(["--no-write-fetch-head", "--"])
            .arg(&self.remote.url)
            .arg(format!("+{}:{LOCATED}", self.remote.name));
        let fetched = git(fetch).await.ok()?;
        self.judge(&credential, &fetched);
        // A branch that is gone fails here too.
        if !fetched.succeeded() {
            return None;
        }
        let mut resolve = self.git.command(self.directory, "");
        resolve.args(["rev-parse", "--verify", &format!("{LOCATED}^{{commit}}")]);
        let resolved = git_ok(resolve, "could not read the branch").await.ok()?;
        let now = String::from_utf8_lossy(&resolved.stdout).trim().to_owned();
        let mut ancestry = self.git.command(self.directory, "");
        ancestry.args(["merge-base", "--is-ancestor", commit, &now]);
        match git(ancestry).await.ok()?.code {
            Some(0) => Some(History::Holds),
            Some(1) => Some(History::Lacks { now }),
            _ => None,
        }
    }
}

/// Writes the hook that refuses to push unless the server's branch is where it should be.
///
/// Git runs the hook after it read the server's branches and before it sends
/// anything, and passes the commit that the server gave. Git then names that
/// same commit in the push, and the server moves the branch only from there.
async fn guard_branch(directory: &Path, expected: &Found) -> Result<(), Fault> {
    let expected = match expected {
        Found::Absent => NO_COMMIT,
        Found::At(commit) => commit,
    };
    if expected.len() != 40 || !expected.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err(local("could not check the branch", "invalid commit ID"));
    }
    let program = format!(
        "#!/bin/sh\n\
         while read -r local_ref local_oid remote_ref remote_oid; do\n\
         if test \"$remote_oid\" != '{expected}'; then : > {REFUSED}; exit 1; fi\n\
         : > {SENDING} || exit 1\n\
         done\n"
    );
    let hook = directory.join("hooks").join("pre-push");
    let written = {
        let hook = hook.clone();
        tokio::task::spawn_blocking(move || {
            std::fs::create_dir(hook.parent().unwrap_or(&hook))?;
            ganzir_exec_file::write_executable(&hook, program.as_bytes(), 0o700)
        })
        .await
    };
    written
        .map_err(|error| local("could not write the push hook", error))?
        .map_err(|error| local("could not write the push hook", error))?;
    // Git skips a hook that it can't run, as in a file system that allows no
    // programs, and would push without the check.
    let mut trial = Command::new(&hook);
    isolate(&mut trial, directory);
    match run(trial).await {
        Ok(ran) if ran.succeeded() => Ok(()),
        Ok(ran) => Err(local("the push hook doesn't run", ran.errors())),
        Err(error) => Err(local("the push hook doesn't run", error)),
    }
}
