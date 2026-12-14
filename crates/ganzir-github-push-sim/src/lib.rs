//! Push bundles to a simulated git server on Ganzir's virtual time.
//!
//! A [Server] holds bundles and branches. Tell it what happens to the
//! branches from outside, which commits build on which, and how each push
//! fares, with [Plan]. The plugin's
//! logic is the one that runs in production. [Server::pushes] says what was
//! sent and whether it landed.
//!
#![doc = include_str!("example.md")]
#![no_std]
#![forbid(unsafe_code)]
#![deny(missing_docs, rustdoc::broken_intra_doc_links)]

extern crate alloc;

mod server;

use alloc::{boxed::Box, collections::BTreeMap, format, rc::Rc, string::String};

use ganzir::{Adapter, RequestId};
use ganzir_ecosystem_sim::{Sim, SimCx, VirtualTime};
use ganzir_github::{Permission, Request};
use ganzir_github_push::{
    Command, End, Event, Fault, Found, GitPush, Guard, History, Located, Opened, Progress,
    PushBundle, PushBundles, Pushed, Remote, Settings, Unpacked,
};
#[doc(inline)]
pub use server::{Bundle, Fate, Plan, Server, SimPush};

type Id = RequestId<Request<PushBundle>>;

/// Builds the push plugin on a simulated server.
#[must_use]
pub fn plugin(server: Server, settings: Settings) -> (PushBundles, SimAdapter) {
    let adapter = SimAdapter {
        server,
        active: BTreeMap::new(),
        steps: 0,
    };
    (PushBundles::new(settings), adapter)
}

/// Carries out the plugin's work on a [Server], with the delays of each [Plan].
pub struct SimAdapter {
    server: Server,
    active: BTreeMap<Id, Active>,
    steps: u64,
}

#[derive(Default)]
struct Active {
    bundle: Option<Rc<Bundle>>,
    work: Option<(u64, Work)>,
}

/// What happens when the scheduled step is due.
enum Work {
    Report(Event),
    StartPush(Box<Push>),
    ReadBranch(Box<Push>),
    EndPush(Box<Push>, PushEnding),
    Locate {
        remote: Box<Remote>,
        answers: bool,
    },
    ReadHistory {
        remote: Box<Remote>,
        commit: String,
        answers: bool,
    },
}

enum PushEnding {
    Sent(usize),
    Resend(Box<SimPush>),
}

struct Push {
    plan: Plan,
    remote: Box<Remote>,
    commit: String,
    expected: Found,
    deadline: u64,
}

impl Work {
    /// Reports whether git hasn't started to push.
    fn can_stop(&self) -> bool {
        match self {
            Self::StartPush(_) => true,
            Self::Report(event) => !matches!(
                event,
                Event::Pushed(Pushed::Ran(_)) | Event::Located(_) | Event::HistoryRead(_)
            ),
            Self::ReadBranch(_)
            | Self::EndPush(..)
            | Self::Locate { .. }
            | Self::ReadHistory { .. } => false,
        }
    }
}

impl Adapter for SimAdapter {
    type Ecosystem = Sim;
    type Command = Command;
    type Outcome = Progress;

    fn execute(&mut self, command: Command, cx: &mut SimCx<Progress>) {
        let now = cx.now().0;
        match command {
            Command::Open {
                id,
                bundle,
                max_bytes,
                limit_ms,
            } => {
                let stored = self.server.bundle(&bundle);
                let event = Event::Opened(self.open(stored.as_deref(), max_bytes));
                let takes = stored.as_ref().map_or(0, |bundle| bundle.check_ms);
                self.active.insert(
                    id,
                    Active {
                        bundle: stored,
                        work: None,
                    },
                );
                let event = in_time(takes, limit_ms, event, Event::Opened(Err(Fault::Deadline)));
                self.schedule(
                    id,
                    now.saturating_add(takes.min(limit_ms)),
                    Work::Report(event),
                    cx,
                );
            }
            Command::Unpack {
                id,
                base,
                list_workflows,
                limit_ms,
                ..
            } => {
                let bundle = self
                    .active
                    .get(&id)
                    .and_then(|active| active.bundle.clone());
                let takes = bundle.as_ref().map_or(0, |bundle| bundle.check_ms);
                let unpacked = bundle.map_or_else(
                    || Unpacked::NotFetched {
                        errors: "fatal: no bundle".into(),
                    },
                    |bundle| bundle.unpack(base.as_deref(), list_workflows),
                );
                let event = in_time(
                    takes,
                    limit_ms,
                    Event::Unpacked(Ok(unpacked)),
                    Event::Unpacked(Err(Fault::Deadline)),
                );
                self.schedule(
                    id,
                    now.saturating_add(takes.min(limit_ms)),
                    Work::Report(event),
                    cx,
                );
            }
            Command::Push {
                id,
                remote,
                commit,
                expected,
                limit_ms,
            } => {
                let plan = self.server.next_plan();
                let push = Box::new(Push {
                    plan,
                    remote,
                    commit,
                    expected,
                    deadline: now.saturating_add(limit_ms),
                });
                let starts = now.saturating_add(push.plan.login_ms);
                let late = Event::Pushed(Pushed::NotStarted(Fault::Deadline));
                if starts >= push.deadline {
                    self.schedule(id, push.deadline, Work::Report(late), cx);
                } else {
                    self.schedule(id, starts, Work::StartPush(push), cx);
                }
            }
            Command::Locate {
                id,
                remote,
                after_ms,
                limit_ms,
            } => {
                let (takes, answers) = self.server.next_read();
                let begins = now.saturating_add(after_ms);
                let work = Work::Locate {
                    remote,
                    answers: answers && takes < limit_ms,
                };
                self.schedule(id, begins.saturating_add(takes.min(limit_ms)), work, cx);
            }
            Command::ReadHistory {
                id,
                remote,
                commit,
                limit_ms,
            } => {
                let (takes, answers) = self.server.next_history_read();
                let work = Work::ReadHistory {
                    remote,
                    commit,
                    answers: answers && takes < limit_ms,
                };
                self.schedule(id, now.saturating_add(takes.min(limit_ms)), work, cx);
            }
            Command::Cancel(id) => {
                if let Some(active) = self.active.get_mut(&id)
                    && active
                        .work
                        .as_ref()
                        .is_some_and(|(_, work)| work.can_stop())
                {
                    active.work = None;
                    report(id, Event::Stopped, cx);
                }
            }
            Command::Finish(id) => {
                self.active.remove(&id);
            }
            Command::Advance { id, step } => {
                let due = self
                    .active
                    .get_mut(&id)
                    .and_then(|active| active.work.take_if(|(next, _)| *next == step));
                if let Some((_, work)) = due {
                    self.advance(id, work, cx);
                }
            }
        }
    }
}

impl SimAdapter {
    fn open(&self, stored: Option<&Bundle>, max_bytes: u64) -> Result<Opened, Fault> {
        let git = self.server.git().ok_or(Fault::GitMissing)?;
        let bundle = stored.ok_or(Fault::Unreadable {
            reason: "No such file or directory".into(),
        })?;
        if bundle.bytes > max_bytes {
            return Err(Fault::TooLarge);
        }
        Ok(Opened {
            git,
            refs: bundle.refs.clone(),
        })
    }

    fn advance(&mut self, id: Id, work: Work, cx: &mut SimCx<Progress>) {
        let now = cx.now().0;
        match work {
            Work::Report(event) => report(id, event, cx),
            Work::StartPush(push) => match push.plan.fate {
                Fate::NoLogin(reason) => {
                    report(id, Event::Pushed(Pushed::NoLogin(reason)), cx);
                }
                _ => {
                    let reads = now.saturating_add(push.plan.connect_ms);
                    if reads >= push.deadline {
                        let event = ran(Guard::NotReached, End::TimedOut, String::new(), "");
                        self.schedule(id, push.deadline, Work::Report(event), cx);
                    } else {
                        self.schedule(id, reads, Work::ReadBranch(push), cx);
                    }
                }
            },
            Work::ReadBranch(push) => self.send(id, push, cx),
            Work::EndPush(push, ending) => {
                let sent = match ending {
                    PushEnding::Sent(sent) => sent,
                    PushEnding::Resend(copy) => self.server.receive(*copy),
                };
                let line = |flag: &str, summary: &str| {
                    format!(
                        "To {}\n{flag}\t{}:{}\t{summary}\nDone\n",
                        push.remote.url, push.commit, push.remote.name
                    )
                };
                let event = match &push.plan.fate {
                    Fate::Refuses { reason, remote } => ran(
                        Guard::Passed,
                        End::Failed,
                        line("!", &format!("[remote rejected] ({reason})")),
                        remote,
                    ),
                    Fate::Answers | Fate::Resent if self.server.landed(sent, now) => {
                        ran(Guard::Passed, End::Succeeded, line(" ", "old..new"), "")
                    }
                    Fate::Answers | Fate::Resent if !self.server.permitted(sent) => {
                        let refusal = "[remote rejected] (refusing to allow a GitHub App to \
                            create or update workflow `.github/workflows/ci.yml` without \
                            `workflows` permission)";
                        ran(Guard::Passed, End::Failed, line("!", refusal), "")
                    }
                    Fate::Answers | Fate::Resent => {
                        let refusal = "[remote rejected] (incorrect old value provided)";
                        ran(Guard::Passed, End::Failed, line("!", refusal), "")
                    }
                    _ => {
                        let error = "fatal: the remote end hung up unexpectedly";
                        ran(Guard::Passed, End::Failed, String::new(), error)
                    }
                };
                report(id, event, cx);
            }
            Work::Locate { remote, answers } => {
                let located = if answers {
                    Located::Found(self.server.find(&remote, now))
                } else {
                    Located::Failed
                };
                report(id, Event::Located(located), cx);
            }
            Work::ReadHistory {
                remote,
                commit,
                answers,
            } => {
                let history = match self.server.find(&remote, now) {
                    Found::At(tip) if answers => {
                        if self.server.descends(&tip, &commit) {
                            History::Holds
                        } else {
                            History::Lacks { now: tip }
                        }
                    }
                    _ => History::Unread,
                };
                report(id, Event::HistoryRead(history), cx);
            }
        }
    }

    /// Reads the server's branch, and sends the push if it is where it should be.
    fn send(&mut self, id: Id, push: Box<Push>, cx: &mut SimCx<Progress>) {
        let now = cx.now().0;
        if let Fate::FailsToConnect { error } = &push.plan.fate {
            return report(
                id,
                ran(Guard::NotReached, End::Failed, String::new(), error),
                cx,
            );
        }
        let found = self.server.find(&push.remote, now);
        if found == Found::At(push.commit.clone()) {
            let stdout = format!(
                "=\t{}:{}\t[up to date]\nDone\n",
                push.commit, push.remote.name
            );
            return report(id, ran(Guard::NotReached, End::Succeeded, stdout, ""), cx);
        }
        if found != push.expected {
            return report(id, ran(Guard::Refused, End::Failed, String::new(), ""), cx);
        }
        let changes_workflows = self
            .active
            .get(&id)
            .and_then(|active| active.bundle.as_ref())
            .is_some_and(|bundle| !bundle.workflow_files.is_empty());
        let allowed = push
            .remote
            .login
            .permissions
            .iter()
            .any(|(permission, _)| permission == Permission::WORKFLOWS);
        let lands_at = match push.plan.fate {
            Fate::Answers | Fate::LosesReply | Fate::Resent => {
                Some(now.saturating_add(push.plan.land_ms))
            }
            _ => None,
        };
        let write = SimPush {
            sent_at: VirtualTime(now),
            repo: push.remote.login.repo.clone(),
            permissions: push.remote.login.permissions,
            name: push.remote.name.clone(),
            commit: push.commit.clone(),
            expected: push.expected.clone(),
            lands_at: lands_at.map(VirtualTime),
            permitted: allowed || !changes_workflows,
        };
        let replies = now
            .saturating_add(push.plan.land_ms)
            .saturating_add(push.plan.reply_ms);
        let repeated =
            (replies < push.deadline && matches!(push.plan.fate, Fate::Resent)).then(|| SimPush {
                sent_at: VirtualTime(replies),
                lands_at: Some(VirtualTime(replies)),
                ..write.clone()
            });
        // The server holds the pushed commits from now on, with their ancestry.
        if let Some(bundle) = self
            .active
            .get(&id)
            .and_then(|active| active.bundle.as_ref())
        {
            for parent in bundle.history() {
                self.server.builds_on(push.commit.clone(), parent.clone());
            }
        }
        let sent = self.server.receive(write);
        if replies >= push.deadline {
            let event = ran(Guard::Passed, End::TimedOut, String::new(), "");
            self.schedule(id, push.deadline, Work::Report(event), cx);
        } else {
            let ending = repeated.map_or(PushEnding::Sent(sent), |copy| {
                PushEnding::Resend(Box::new(copy))
            });
            self.schedule(id, replies, Work::EndPush(push, ending), cx);
        }
    }

    fn schedule(&mut self, id: Id, at: u64, work: Work, cx: &mut SimCx<Progress>) {
        self.steps = self.steps.saturating_add(1);
        if let Some(active) = self.active.get_mut(&id) {
            active.work = Some((self.steps, work));
            let event = Event::Ready(self.steps);
            cx.schedule_at(VirtualTime(at), Progress { id, event });
        }
    }
}

fn in_time(takes: u64, limit: u64, event: Event, late: Event) -> Event {
    if takes < limit { event } else { late }
}

fn report(id: Id, event: Event, cx: &mut SimCx<Progress>) {
    cx.submit_now(Progress { id, event });
}

fn ran(guard: Guard, end: End, stdout: String, stderr: &str) -> Event {
    Event::Pushed(Pushed::Ran(GitPush {
        guard,
        end,
        stdout,
        stderr: stderr.into(),
    }))
}
