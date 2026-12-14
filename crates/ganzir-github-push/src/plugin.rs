//! Check a bundle, push it once, and find out what became of it.

use alloc::{borrow::Cow, boxed::Box, collections::BTreeMap, string::String, vec::Vec};
use ganzir::{
    Contains, HoldKey, Kind, Logic, LogicDefinition, Message, Messages, Out, Reply, RequestId,
    Stopping, Wiring,
};
use ganzir_github::{Allowable, Failure, Login, Request, Response, WorkflowChanges, WriteAnswer};

use crate::{
    BundleRef, Found, OLDEST_GIT, PushAnswer, PushBundle, PushRefusal, Settings, WorkflowFile,
    report::{self, Verdict},
    request::not_done,
};

/// Identifies one push to the adapter.
type Id = RequestId<Request<PushBundle>>;

/// A branch on a server, and the login to use there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Remote {
    /// The repository's address, which is the only one to connect to.
    pub url: String,
    /// The server's address. The login goes to addresses below it, and to no other.
    pub server: String,
    /// The repository and permissions that the token must be for.
    pub login: Login,
    /// The full name of the branch's ref.
    pub name: String,
}

/// A piece of work for the adapter.
///
/// Each one but [Cancel](Self::Cancel) and [Finish](Self::Finish) ends with
/// one [Event]. An adapter keeps the unpacked bundle from one piece of work to
/// the next, until Finish.
#[derive(Debug)]
pub enum Command {
    /// Copy a bundle and list what it holds.
    Open {
        /// Identifies the push.
        id: Id,
        /// The bundle's path.
        bundle: String,
        /// The largest bundle to copy.
        max_bytes: u64,
        /// The time limit.
        limit_ms: u64,
    },
    /// Unpack the copy in an empty repository and look at its commits.
    Unpack {
        /// Identifies the push.
        id: Id,
        /// The full name of the one ref in the bundle.
        name: String,
        /// The commit that the ref is at.
        commit: String,
        /// The commit that it should build on, if any.
        base: Option<String>,
        /// Whether to list the workflow files that change from the base.
        list_workflows: bool,
        /// The time limit.
        limit_ms: u64,
    },
    /// Push the commit if the server says that the branch is where it should be.
    ///
    /// This is the only work that changes anything. A plugin does it once.
    Push {
        /// Identifies the push.
        id: Id,
        /// Where to push.
        remote: Box<Remote>,
        /// The commit to push.
        commit: String,
        /// Where the branch has to be.
        expected: Found,
        /// The time limit.
        limit_ms: u64,
    },
    /// Read where the branch is.
    Locate {
        /// Identifies the push.
        id: Id,
        /// Where to read.
        remote: Box<Remote>,
        /// How long to wait first.
        after_ms: u64,
        /// The time limit, which begins after the wait.
        limit_ms: u64,
    },
    /// Fetch the branch into the push's repository, and look for the commit in its history.
    ///
    /// Only that branch's history is fetched. To fetch only what the
    /// repository lacks, git names commits that it holds to the server, the
    /// pushed one among them. Nothing is written to the server.
    ReadHistory {
        /// Identifies the push.
        id: Id,
        /// Where to read.
        remote: Box<Remote>,
        /// The commit to look for.
        commit: String,
        /// The time limit.
        limit_ms: u64,
    },
    /// Stop the work in hand, unless git has started to push.
    Cancel(Id),
    /// Forget the push and delete what was made for it.
    Finish(Id),
    /// Go on with a scheduled step, if it is still the next one.
    Advance {
        /// Identifies the push.
        id: Id,
        /// The step that an [Event::Ready] named.
        step: u64,
    },
}

/// What happened to a piece of work.
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// The bundle was listed, or couldn't be.
    Opened(Result<Opened, Fault>),
    /// The bundle was unpacked, or couldn't be.
    Unpacked(Result<Unpacked, Fault>),
    /// The push ended, or never began.
    Pushed(Pushed),
    /// The read of where the branch is ended.
    Located(Located),
    /// The read of the branch's history ended.
    HistoryRead(History),
    /// The work was stopped, and git hadn't started to push.
    Stopped,
    /// A step that the adapter scheduled is due.
    Ready(u64),
}

/// Why a local step couldn't be carried out.
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fault {
    /// Git isn't there or can't be run.
    GitMissing,
    /// The bundle couldn't be read, or git says it isn't one.
    Unreadable {
        /// What went wrong.
        reason: String,
    },
    /// The bundle is larger than allowed.
    TooLarge,
    /// The time limit passed.
    Deadline,
    /// Something else on this machine failed.
    Local {
        /// What failed.
        reason: String,
    },
}

/// The contents of a bundle, by its own account.
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Opened {
    /// What `git version` printed.
    pub git: String,
    /// Every ref in the bundle.
    pub refs: Vec<BundleRef>,
}

/// A bundle's commits, after git tried to unpack them.
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Unpacked {
    /// Git refused the bundle.
    NotFetched {
        /// What git wrote about it.
        errors: String,
    },
    /// The branch was unpacked with its whole history.
    Whole {
        /// Whether the branch builds on the base, or no base was given.
        on_base: bool,
        /// The workflow files that change, if they were asked for.
        workflow_files: Vec<WorkflowFile>,
    },
}

/// How a push ended.
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Pushed {
    /// There was no token, so git wasn't started.
    NoLogin(NoLogin),
    /// Something failed before git was started.
    NotStarted(Fault),
    /// Git ran.
    Ran(GitPush),
}

/// Why there was no token for a push.
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoLogin {
    /// The token source or GitHub refuses a token with this access.
    Refused,
    /// A token couldn't be had this time.
    Unavailable,
}

/// The output of a `git push --porcelain`, without the login.
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitPush {
    /// What the check of the server's branch decided.
    pub guard: Guard,
    /// How git ended.
    pub end: End,
    /// What git wrote about the branch.
    pub stdout: String,
    /// What git and the server wrote besides.
    pub stderr: String,
}

/// The outcome of the check that runs between reading the server's branch and sending.
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Guard {
    /// Git didn't get as far as the check, so nothing was sent.
    NotReached,
    /// The branch wasn't where it should be, so nothing was sent.
    Refused,
    /// The branch was where it should be, so the push may have been sent.
    Passed,
}

/// How a git command ended.
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum End {
    /// It reported success.
    Succeeded,
    /// It reported a failure.
    Failed,
    /// It was killed at the time limit.
    TimedOut,
}

/// The result of reading where a branch is.
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Located {
    /// The server answered.
    Found(Found),
    /// The server couldn't be asked, or its answer couldn't be read.
    Failed,
}

/// What the branch's history showed about the requested commit.
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum History {
    /// The history holds the commit.
    Holds,
    /// The history lacks the commit.
    Lacks {
        /// The commit that the branch was at when its history was read.
        now: String,
    },
    /// The history couldn't be read, or the branch was gone.
    Unread,
}

/// Carries what happened to one push from the adapter to the plugin.
///
/// No login is in it.
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Progress {
    /// Identifies the push.
    pub id: Id,
    /// What happened.
    pub event: Event,
}

impl Message for Progress {
    const NAME: &'static str = "github-push-progress";
    const KIND: Kind = Kind::Outcome;
    type Paired = Self;
}
impl ganzir::Outcome for Progress {}

/// The work that a push waits for.
enum Phase {
    Opening,
    Unpacking,
    Pushing,
    /// Reading the branch after the push may have landed.
    Observing {
        reads: usize,
    },
    /// Reading the branch to say where it moved to.
    Explaining {
        reason: String,
        /// The next retry, when the push may have been sent.
        retry: Option<usize>,
    },
    /// Reading the branch's history, after it was found at another commit.
    Tracing {
        /// Where the branch was found.
        found: String,
        /// The server's reason, if it refused the push rather than its reply being lost.
        refused: Option<String>,
    },
}

struct Pending {
    reply: Reply<Request<PushBundle>>,
    push: PushBundle,
    phase: Phase,
    canceled: bool,
}

/// Serves [PushBundle] Requests, each in a repository of its own.
///
/// Get it together with an adapter from the `plugin` function of
/// `ganzir-github-push-tokio` or `ganzir-github-push-sim`.
pub struct PushBundles {
    settings: Settings,
    pending: BTreeMap<Id, Pending>,
    stopping: bool,
    hold: Option<HoldKey>,
}

impl PushBundles {
    /// Creates the plugin's logic, to be paired with an adapter.
    #[must_use]
    pub fn new(settings: Settings) -> Self {
        Self {
            settings,
            pending: BTreeMap::new(),
            stopping: false,
            hold: None,
        }
    }

    fn request<M: Used>(
        &mut self,
        request: &Request<PushBundle>,
        reply: Reply<Request<PushBundle>>,
        out: &mut Out<M, Self>,
    ) {
        if self.stopping {
            out.stopped(reply);
            return;
        }
        let push = request.operation().clone();
        if let Some(refusal) = push.unusable() {
            out.respond(reply, Response(not_done(refusal)));
            return;
        }
        let limits = &self.settings.limits;
        out.command(Command::Open {
            id: reply.id(),
            bundle: push.bundle.clone(),
            max_bytes: limits.max_bundle_bytes,
            limit_ms: limits.check_ms,
        });
        self.keep(Pending {
            reply,
            push,
            phase: Phase::Opening,
            canceled: false,
        });
    }

    fn cancel<M: Used>(&mut self, reply: Reply<Request<PushBundle>>, out: &mut Out<M, Self>) {
        if let Some(pending) = self.pending.get_mut(&reply.id()) {
            pending.withdraw(out);
        }
    }

    fn stopping<M: Used>(&mut self, _: &Stopping, out: &mut Out<M, Self>) {
        self.stopping = true;
        if !self.pending.is_empty() {
            self.hold = out.hold("pushes in flight");
        }
        for pending in self.pending.values_mut() {
            pending.withdraw(out);
        }
    }

    fn progress<M: Used>(&mut self, progress: &Progress, out: &mut Out<M, Self>) {
        let id = progress.id;
        if let Event::Ready(step) = progress.event {
            if self.pending.contains_key(&id) {
                out.command(Command::Advance { id, step });
            }
            return;
        }
        let Some(mut pending) = self.pending.remove(&id) else {
            return;
        };
        let next = match &progress.event {
            Event::Stopped => Next::Stop,
            Event::Opened(_) | Event::Unpacked(_) if pending.canceled => Next::Stop,
            Event::Opened(opened) => self.opened(&pending, opened),
            Event::Unpacked(unpacked) => self.unpacked(&pending, unpacked),
            Event::Pushed(pushed) => self.pushed(&pending, pushed),
            Event::Located(located) => self.located(&pending, located),
            Event::HistoryRead(history) => Self::traced(&pending, history),
            Event::Ready(_) => return,
        };
        match next {
            Next::Go(phase, command) => {
                pending.phase = phase;
                self.keep(pending);
                out.command(command);
            }
            Next::Answer(answer) => {
                out.respond(pending.reply, Response(answer));
                self.finish(id, out);
            }
            Next::Stop => {
                out.stopped(pending.reply);
                self.finish(id, out);
            }
        }
    }

    // design-basis:ganzir-github/bundle-pushes-verify-before-sending
    fn opened(&self, pending: &Pending, opened: &Result<Opened, Fault>) -> Next {
        let opened = match opened {
            Ok(opened) => opened,
            Err(fault) => return Next::Answer(self.fault(fault)),
        };
        if report::version(&opened.git).is_none_or(|version| version < OLDEST_GIT) {
            return Next::refuse(PushRefusal::GitTooOld {
                found: opened.git.clone(),
                needed: OLDEST_GIT,
            });
        }
        let push = &pending.push;
        let wanted = BundleRef {
            name: ref_name(&push.branch),
            commit: push.commit.clone(),
        };
        if opened.refs.as_slice() != core::slice::from_ref(&wanted) {
            return Next::refuse(PushRefusal::OtherContents {
                refs: opened.refs.clone(),
            });
        }
        let command = Command::Unpack {
            id: pending.reply.id(),
            name: wanted.name,
            commit: wanted.commit,
            base: push.expected.base().map(Into::into),
            list_workflows: push.workflow_changes == WorkflowChanges::Refuse,
            limit_ms: self.settings.limits.check_ms,
        };
        Next::Go(Phase::Unpacking, command)
    }

    fn unpacked(&self, pending: &Pending, unpacked: &Result<Unpacked, Fault>) -> Next {
        let unpacked = match unpacked {
            Ok(unpacked) => unpacked,
            Err(fault) => return Next::Answer(self.fault(fault)),
        };
        let push = &pending.push;
        let new_branch = push.expected.found() == Found::Absent;
        if let Some(refusal) = report::unfit(unpacked, new_branch) {
            return Next::refuse(refusal);
        }
        let command = Command::Push {
            id: pending.reply.id(),
            remote: self.remote(push),
            commit: push.commit.clone(),
            expected: push.expected.found(),
            limit_ms: self.settings.limits.push_ms,
        };
        Next::Go(Phase::Pushing, command)
    }

    fn pushed(&self, pending: &Pending, pushed: &Pushed) -> Next {
        let failed = |failure| Next::Answer(WriteAnswer::NotDone(failure));
        match pushed {
            Pushed::NoLogin(NoLogin::Refused) => failed(Failure::AccessDenied),
            Pushed::NoLogin(NoLogin::Unavailable) => failed(Failure::TokenUnavailable),
            Pushed::NotStarted(fault) => Next::Answer(self.fault(fault)),
            Pushed::Ran(push) => match report::verdict(push, &pending.push.branch) {
                Verdict::Landed => Next::Answer(WriteAnswer::Done(())),
                Verdict::NotDone(failure) => failed(failure),
                Verdict::Moved(reason) => {
                    let retry = (push.guard == Guard::Passed).then_some(0);
                    Next::Go(Phase::Explaining { reason, retry }, self.locate(pending, 0))
                }
                Verdict::Lost => self.observe(pending, 0),
            },
        }
    }

    fn located(&self, pending: &Pending, located: &Located) -> Next {
        let done = Found::At(pending.push.commit.clone());
        let expected = pending.push.expected.found();
        match (&pending.phase, located) {
            (_, Located::Found(found)) if *found == done => Next::Answer(WriteAnswer::Done(())),
            (Phase::Explaining { reason, .. }, Located::Found(found)) if *found == expected => {
                // It is where it should be, so saying that it moved would mislead.
                Next::refuse(PushRefusal::Rejected {
                    reason: reason.clone(),
                })
            }
            // The push may have been sent, and someone may have built on it since.
            (
                Phase::Explaining { retry: Some(_), .. } | Phase::Observing { .. },
                Located::Found(Found::At(found)),
            ) if Found::At(found.clone()) != expected => {
                let refused = match &pending.phase {
                    Phase::Explaining { reason, .. } => Some(reason.clone()),
                    _ => None,
                };
                let command = Command::ReadHistory {
                    id: pending.reply.id(),
                    remote: self.remote(&pending.push),
                    commit: pending.push.commit.clone(),
                    limit_ms: self.settings.limits.read_ms,
                };
                let phase = Phase::Tracing {
                    found: found.clone(),
                    refused,
                };
                Next::Go(phase, command)
            }
            (Phase::Explaining { .. }, Located::Found(found)) => {
                Next::refuse(PushRefusal::BranchMoved {
                    now: Some(found.clone()),
                })
            }
            (
                Phase::Explaining {
                    reason,
                    retry: Some(reads),
                },
                Located::Failed,
            ) => self.read_again(pending, *reads, |next| Phase::Explaining {
                reason: reason.clone(),
                retry: Some(next),
            }),
            (Phase::Explaining { retry: None, .. }, Located::Failed) => {
                Next::refuse(PushRefusal::BranchMoved { now: None })
            }
            (Phase::Observing { reads }, Located::Failed) => self.observe(pending, *reads),
            (Phase::Observing { reads }, Located::Found(found)) if *found == expected => {
                self.observe(pending, *reads)
            }
            // The push can have landed before the branch moved on.
            _ => Next::Answer(WriteAnswer::Unknown),
        }
    }

    /// Answers by whether the branch's history held the commit when it was read.
    fn traced(pending: &Pending, history: &History) -> Next {
        let Phase::Tracing { found, refused } = &pending.phase else {
            return Next::Answer(WriteAnswer::Unknown);
        };
        let now = match history {
            History::Holds => return Next::Answer(WriteAnswer::Done(())),
            History::Lacks { now } => Found::At(now.clone()),
            History::Unread => Found::At(found.clone()),
        };
        match refused {
            // It is back where it should be, so saying that it moved would mislead.
            Some(reason) if now == pending.push.expected.found() => {
                Next::refuse(PushRefusal::Rejected {
                    reason: reason.clone(),
                })
            }
            Some(_) => Next::refuse(PushRefusal::BranchMoved { now: Some(now) }),
            // The push may still land.
            None => Next::Answer(WriteAnswer::Unknown),
        }
    }

    fn observe(&self, pending: &Pending, reads: usize) -> Next {
        self.read_again(pending, reads, |reads| Phase::Observing { reads })
    }

    fn read_again(
        &self,
        pending: &Pending,
        reads: usize,
        phase: impl FnOnce(usize) -> Phase,
    ) -> Next {
        match self.settings.limits.reads_after_ms.get(reads) {
            Some(after_ms) => Next::Go(
                phase(reads.saturating_add(1)),
                self.locate(pending, *after_ms),
            ),
            None => Next::Answer(WriteAnswer::Unknown),
        }
    }

    fn locate(&self, pending: &Pending, after_ms: u64) -> Command {
        Command::Locate {
            id: pending.reply.id(),
            remote: self.remote(&pending.push),
            after_ms,
            limit_ms: self.settings.limits.read_ms,
        }
    }

    fn remote(&self, push: &PushBundle) -> Box<Remote> {
        Box::new(Remote {
            url: self.settings.url(&push.repo),
            server: self.settings.server().into(),
            login: Login {
                repo: push.repo.clone(),
                permissions: push.permissions(),
            },
            name: ref_name(&push.branch),
        })
    }

    /// Answers for a step that failed before git started to push.
    fn fault(&self, fault: &Fault) -> PushAnswer {
        not_done(match fault {
            Fault::Deadline => return WriteAnswer::NotDone(Failure::Deadline),
            Fault::GitMissing => PushRefusal::GitMissing,
            Fault::Unreadable { reason } => PushRefusal::BundleUnreadable {
                reason: reason.clone(),
            },
            Fault::TooLarge => PushRefusal::BundleTooLarge {
                max_bytes: self.settings.limits.max_bundle_bytes,
            },
            Fault::Local { reason } => PushRefusal::LocalFailure {
                reason: reason.clone(),
            },
        })
    }

    fn keep(&mut self, pending: Pending) {
        self.pending.insert(pending.reply.id(), pending);
    }

    fn finish<M: Used>(&mut self, id: Id, out: &mut Out<M, Self>) {
        out.command(Command::Finish(id));
        if self.pending.is_empty()
            && let Some(hold) = self.hold.take()
        {
            out.release(hold);
        }
    }
}

impl Pending {
    /// Stops the work if git hasn't started to push, which the adapter knows.
    fn withdraw<M: Used>(&mut self, out: &mut Out<M, PushBundles>) {
        if matches!(
            self.phase,
            Phase::Opening | Phase::Unpacking | Phase::Pushing
        ) {
            self.canceled = true;
            out.command(Command::Cancel(self.reply.id()));
        }
    }
}

/// What to do after an event.
enum Next {
    Go(Phase, Command),
    Answer(PushAnswer),
    Stop,
}

impl Next {
    fn refuse(refusal: PushRefusal) -> Self {
        Self::Answer(not_done(refusal))
    }
}

fn ref_name(branch: &str) -> String {
    alloc::format!("refs/heads/{branch}")
}

trait Used:
    Messages + Contains<Request<PushBundle>> + Contains<Response<PushBundle>> + Contains<Progress>
{
}
impl<M> Used for M where
    M: Messages
        + Contains<Request<PushBundle>>
        + Contains<Response<PushBundle>>
        + Contains<Progress>
{
}

impl LogicDefinition for PushBundles {
    type Command = Command;
    type Outcome = Progress;

    fn name() -> Cow<'static, str> {
        "github-push".into()
    }
}

impl<M: Used> Logic<M> for PushBundles {
    fn wire(w: &mut Wiring<Self, M>) {
        w.on(Self::request)
            .on(Self::cancel)
            .on(Self::stopping)
            .on(Self::progress);
    }
}
