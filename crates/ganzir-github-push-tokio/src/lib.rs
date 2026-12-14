//! Push bundles to GitHub with git, on Tokio and with GitHub App tokens.
//!
//! [plugin] pairs the [PushBundles] logic with an adapter that runs git. It
//! needs Unix, git 2.34 or later with its HTTP support, and a [TokenSource]. It
//! brings no HTTP client. The `push_bundle` example is a complete application.
//!
//! # What git may touch
//!
//! A bundle comes from something that isn't trusted. Every git command runs
//!
//! - in an empty repository in a private temporary directory, which is deleted
//!   when the Request ends. No files are checked out of the bundle, so none of
//!   its attributes, filters, submodules or programs is used.
//! - with an environment of its own. Of the application's it only gets `PATH`.
//!   No global or system configuration is read, so a proxy or certificate
//!   authority that is configured there isn't used either.
//! - without credential helpers, prompts, or any hook but the one that this
//!   plugin writes, which checks the branch.
//! - with one kind of address allowed. Git reads the copied bundle as a file.
//!   When it pushes, reads the branch or fetches its history, it connects to the address of
//!   [Settings], follows no redirect, and gets no other address from the
//!   bundle or the server.
//! - within a time limit. At the limit, git and every process it started are
//!   killed.
//!
//! Git checks the form of every object that the bundle holds. One with a
//! malformed tree, or a submodule setting that git knows for an attack, is
//! refused. Flaws in the dates and names of old commits are let through.
//!
//! This isn't a sandbox. Git runs as the application's user, and has to parse
//! the bundle and the server's answers, so a flaw in git itself isn't
//! contained. Limit memory, and space beyond
//! [max_bundle_bytes](ganzir_github_push::Limits::max_bundle_bytes), from outside: a
//! small bundle can unpack to much more. If the application is killed
//! outright, a running push goes on, and the temporary directory stays.
//!
//! # The login
//!
//! The token reaches git as an HTTP header in environment variables of the git
//! process, which its own child processes inherit. It is never in an argument,
//! a file or a Message, and it is cut from the output that the plugin reports.
//! While git runs, the operating system lets the same user and the
//! administrator read a process's environment, and nobody else. Git sends the
//! header to the server in [Settings] alone.
//!
//! # When git sends a request again
//!
//! The plugin runs `git push` once. Curl, which git sends HTTP with, keeps a
//! connection open for its next request. If that connection breaks before an
//! answer, curl sends the request again by itself, even if the server had acted
//! on it. So every request asks the server to close the connection after it.
//!
//! That works if the server announces the close, with `Connection: close` in
//! its answer, as
//! [HTTP recommends](https://www.rfc-editor.org/rfc/rfc9112#section-9.6). The
//! push then gets a new connection. Curl doesn't go by the request, and no
//! setting of git keeps it from using a connection again. With a server that
//! doesn't announce the close:
//!
//! - Curl can send a small push again. If the first copy landed, the server
//!   refuses the second while the ref differs from the expected old value.
//!   If the plugin can't read the branch after that refusal within its
//!   limits, it answers [Unknown](ganzir_github::WriteAnswer::Unknown).
//! - Git streams a push over 1 MiB, and curl can't send it again. If its
//!   response is lost, the plugin reads the remote ref and can return
//!   [Unknown](ganzir_github::WriteAnswer::Unknown) if it cannot confirm the push.
//!
//! [PushBundles]: ganzir_github_push::PushBundles

#![cfg(unix)]
#![forbid(unsafe_code)]
#![deny(missing_docs, rustdoc::broken_intra_doc_links)]

mod git;
mod work;

use std::{
    collections::BTreeMap,
    future::Future,
    panic::AssertUnwindSafe,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::Duration,
};

use futures_util::FutureExt;
use ganzir::{Adapter, RequestId};
use ganzir_ecosystem_tokio::{Tokio, TokioCx};
use ganzir_github::Request;
pub use ganzir_github_app::{InstallationToken, TokenSource};
use ganzir_github_push::{
    Command, End, Event, Fault, GitPush, Guard, History, Located, Progress, PushBundle,
    PushBundles, Pushed, Settings,
};
use tempfile::TempDir;
use tokio::{
    task::JoinHandle,
    time::{Instant, timeout_at},
};

#[doc(inline)]
pub use git::Git;
use work::Connection;

type Id = RequestId<Request<PushBundle>>;

/// Builds the push plugin from a token source, a git program and the settings.
///
/// The source must allow what
/// [PushBundle::PERMISSION_SETS](ganzir_github::Allowable::PERMISSION_SETS) lists, for
/// the Requests that the application makes.
///
/// # Examples
///
/// ```
/// use std::sync::Arc;
/// use ganzir_github_push::Settings;
/// use ganzir_github_push_tokio::{Git, TokenSource, plugin};
///
/// # fn assemble(tokens: Arc<dyn TokenSource>) -> Result<(), ganzir_github_push::InvalidServer> {
/// let pushes = plugin(tokens, Git::default(), Settings::new("https://github.com")?);
/// # let _ = pushes;
/// # Ok(())
/// # }
/// ```
pub fn plugin(
    tokens: Arc<dyn TokenSource>,
    git: Git,
    settings: Settings,
) -> (PushBundles, TokioAdapter) {
    let adapter = TokioAdapter {
        tokens,
        git: Arc::new(git),
        active: BTreeMap::new(),
    };
    (PushBundles::new(settings), adapter)
}

/// Runs git for each push, in a repository of its own.
pub struct TokioAdapter {
    tokens: Arc<dyn TokenSource>,
    git: Arc<Git>,
    active: BTreeMap<Id, Active>,
}

/// How far a piece of work is.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    /// It can be stopped.
    Stoppable,
    /// It has to end by itself.
    Committed,
    Canceled,
    Finished,
}

struct Active {
    directory: Arc<TempDir>,
    work: Option<Work>,
}

struct Work {
    task: JoinHandle<()>,
    phase: Arc<Mutex<Phase>>,
}

impl Drop for Work {
    fn drop(&mut self) {
        self.task.abort();
    }
}

fn lock(phase: &Mutex<Phase>) -> MutexGuard<'_, Phase> {
    phase.lock().unwrap_or_else(PoisonError::into_inner)
}

fn after(milliseconds: u64) -> Instant {
    let now = Instant::now();
    now.checked_add(Duration::from_millis(milliseconds))
        // About a century, which every clock can represent.
        .unwrap_or_else(|| now + Duration::from_secs(100 * 365 * 24 * 60 * 60))
}

impl Adapter for TokioAdapter {
    type Ecosystem = Tokio;
    type Command = Command;
    type Outcome = Progress;

    fn execute(&mut self, command: Command, cx: &mut TokioCx<Progress>) {
        match command {
            Command::Open {
                id,
                bundle,
                max_bytes,
                limit_ms,
            } => {
                let directory = match self.git.directory() {
                    Ok(directory) => Arc::new(directory),
                    Err(error) => {
                        let fault = work::local("could not make a temporary directory", error);
                        let event = Event::Opened(Err(fault));
                        return cx.report(Progress { id, event });
                    }
                };
                let active = Active {
                    directory: Arc::clone(&directory),
                    work: None,
                };
                self.active.insert(id, active);
                let git = Arc::clone(&self.git);
                let deadline = after(limit_ms);
                self.start(id, Job::Open, cx, |_| async move {
                    let work = work::open(&git, directory.path(), &bundle, max_bytes);
                    let opened = timeout_at(deadline, work).await;
                    Event::Opened(opened.unwrap_or(Err(Fault::Deadline)))
                });
            }
            Command::Unpack {
                id,
                name,
                commit,
                base,
                list_workflows,
                limit_ms,
            } => {
                let Some(directory) = self.directory(id) else {
                    return;
                };
                let git = Arc::clone(&self.git);
                let deadline = after(limit_ms);
                self.start(id, Job::Unpack, cx, |_| async move {
                    let base = base.as_deref();
                    let path = directory.path();
                    let work = work::unpack(&git, path, &name, &commit, base, list_workflows);
                    let unpacked = timeout_at(deadline, work).await;
                    Event::Unpacked(unpacked.unwrap_or(Err(Fault::Deadline)))
                });
            }
            Command::Push {
                id,
                remote,
                commit,
                expected,
                limit_ms,
            } => {
                let Some(directory) = self.directory(id) else {
                    return;
                };
                let (git, tokens) = (Arc::clone(&self.git), Arc::clone(&self.tokens));
                let deadline = after(limit_ms);
                self.start(id, Job::Push, cx, |phase| async move {
                    let begin = || {
                        let mut phase = lock(&phase);
                        let allowed = *phase == Phase::Stoppable;
                        if allowed {
                            *phase = Phase::Committed;
                        }
                        allowed
                    };
                    let connection = Connection {
                        git: &git,
                        tokens: &*tokens,
                        directory: directory.path(),
                        remote: &remote,
                    };
                    connection.push(&commit, &expected, deadline, begin).await
                });
            }
            Command::Locate {
                id,
                remote,
                after_ms,
                limit_ms,
            } => {
                let Some(directory) = self.directory(id) else {
                    return;
                };
                let (git, tokens) = (Arc::clone(&self.git), Arc::clone(&self.tokens));
                let (wait, limit) = (
                    Duration::from_millis(after_ms),
                    Duration::from_millis(limit_ms),
                );
                self.start(id, Job::Locate, cx, |_| async move {
                    let connection = Connection {
                        git: &git,
                        tokens: &*tokens,
                        directory: directory.path(),
                        remote: &remote,
                    };
                    Event::Located(connection.locate(wait, limit).await)
                });
            }
            Command::ReadHistory {
                id,
                remote,
                commit,
                limit_ms,
            } => {
                let Some(directory) = self.directory(id) else {
                    return;
                };
                let (git, tokens) = (Arc::clone(&self.git), Arc::clone(&self.tokens));
                let limit = Duration::from_millis(limit_ms);
                self.start(id, Job::ReadHistory, cx, |_| async move {
                    let connection = Connection {
                        git: &git,
                        tokens: &*tokens,
                        directory: directory.path(),
                        remote: &remote,
                    };
                    Event::HistoryRead(connection.history(&commit, limit).await)
                });
            }
            Command::Cancel(id) => self.cancel(id, cx),
            Command::Finish(id) => {
                self.active.remove(&id);
            }
            Command::Advance { .. } => {}
        }
    }
}

impl TokioAdapter {
    fn directory(&self, id: Id) -> Option<Arc<TempDir>> {
        self.active
            .get(&id)
            .map(|active| Arc::clone(&active.directory))
    }

    /// Runs a piece of work and reports its one event, whatever happens in it.
    fn start<F>(
        &mut self,
        id: Id,
        job: Job,
        cx: &TokioCx<Progress>,
        work: impl FnOnce(Arc<Mutex<Phase>>) -> F,
    ) where
        F: Future<Output = Event> + Send + 'static,
    {
        let Some(active) = self.active.get_mut(&id) else {
            return;
        };
        let phase = Arc::new(Mutex::new(match job {
            Job::Locate | Job::ReadHistory => Phase::Committed,
            _ => Phase::Stoppable,
        }));
        let reporter = cx.reporter();
        let state = Arc::clone(&phase);
        // A token source is the application's code, and may panic.
        let work = AssertUnwindSafe(work(Arc::clone(&phase))).catch_unwind();
        let task = cx.handle().spawn(async move {
            let ended = work.await;
            let event = {
                let mut current = lock(&state);
                if *current == Phase::Canceled {
                    return;
                }
                let committed = *current == Phase::Committed;
                *current = Phase::Finished;
                ended.unwrap_or_else(|_| job.panicked(committed))
            };
            reporter.report(Progress { id, event });
        });
        active.work = Some(Work { task, phase });
    }

    fn cancel(&mut self, id: Id, cx: &TokioCx<Progress>) {
        let Some(active) = self.active.get_mut(&id) else {
            return;
        };
        let Some(mut work) = active.work.take_if(|work| {
            let mut phase = lock(&work.phase);
            let stoppable = *phase == Phase::Stoppable;
            if stoppable {
                *phase = Phase::Canceled;
            }
            stoppable
        }) else {
            return;
        };
        work.task.abort();
        let reporter = cx.reporter();
        cx.handle().spawn(async move {
            // Its processes are killed by then.
            let _ = (&mut work.task).await;
            let event = Event::Stopped;
            reporter.report(Progress { id, event });
        });
    }
}

/// The kind of a piece of work, which decides the event that ends it.
#[derive(Clone, Copy)]
enum Job {
    Open,
    Unpack,
    Push,
    Locate,
    ReadHistory,
}

impl Job {
    /// Reports a panic as what it leaves certain.
    fn panicked(self, committed: bool) -> Event {
        let fault = Fault::Local {
            reason: "the token source or the adapter panicked".into(),
        };
        match self {
            Self::Open => Event::Opened(Err(fault)),
            Self::Unpack => Event::Unpacked(Err(fault)),
            Self::Locate => Event::Located(Located::Failed),
            Self::ReadHistory => Event::HistoryRead(History::Unread),
            Self::Push if committed => Event::Pushed(Pushed::Ran(GitPush {
                guard: Guard::Passed,
                end: End::Failed,
                stdout: String::new(),
                stderr: String::new(),
            })),
            Self::Push => Event::Pushed(Pushed::NotStarted(fault)),
        }
    }
}
