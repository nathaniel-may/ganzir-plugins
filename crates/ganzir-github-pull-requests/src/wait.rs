//! Look at a pull request's checks until a rule settles them.

use alloc::{borrow::Cow, boxed::Box, collections::BTreeMap, string::String};
use core::{convert::Infallible, marker::PhantomData, num::NonZeroU64};
use ganzir::{
    Answer, Contains, Fact, Kind, Logic, LogicDefinition, Message, Messages, Out, Reply, RequestId,
    Stopping, Wiring,
};
use ganzir_github::{Access, AccessError, Failure, Repository, Request, Response};
use ganzir_time::{Instant, TimerFired, TimerRequested, When};

use crate::{
    AllChecksPass, CheckedPull, Checks, Incomplete, PullState, ReadChecks, ReadChecksRefusal, Rule,
    Verdict,
};

/// Asks to be told once the checks on one head of a pull request settle.
///
/// [WaitForChecks] answers with [ChecksConcluded]. Canceling the Request ends
/// the wait at once with [Stopped](ganzir::Canceled::Stopped), and so does the
/// application's [Stopping](ganzir::Stopping).
///
/// # Examples
///
/// ```
/// use ganzir_github::Repository;
/// use ganzir_github_pull_requests::ChecksAwaited;
///
/// let repo = Repository { owner: "octo".into(), name: "widgets".into() };
/// let head = "6dcb09b5b57875f334f61aebed695e2e4193db5e";
/// let wait: ChecksAwaited = ChecksAwaited::new(repo, 42, head).with_limit_ms(3_600_000);
/// assert_eq!(wait.limit_ms, Some(3_600_000));
/// ```
#[cfg_attr(feature = "serde", derive(serde::Serialize), serde(bound = ""))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChecksAwaited<R: Rule = AllChecksPass> {
    /// The base repository.
    pub repo: Repository,
    /// The pull request number.
    pub number: u64,
    /// The full SHA of the commit whose checks matter.
    pub head_sha: String,
    /// How long to wait at most, counted from when the wait begins.
    pub limit_ms: Option<u64>,
    #[cfg_attr(feature = "serde", serde(skip))]
    rule: PhantomData<fn() -> R>,
}

impl<R: Rule> ChecksAwaited<R> {
    /// Waits for the checks on this head, with no time limit.
    pub fn new(repo: Repository, number: u64, head_sha: impl Into<String>) -> Self {
        Self {
            repo,
            number,
            head_sha: head_sha.into(),
            limit_ms: None,
            rule: PhantomData,
        }
    }

    /// Ends the wait with [Conclusion::TimeRanOut] after this many milliseconds.
    pub fn with_limit_ms(mut self, limit_ms: u64) -> Self {
        self.limit_ms = Some(limit_ms);
        self
    }
}

/// Says how a wait for checks ended.
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize),
    serde(
        transparent,
        bound(serialize = "R::Waiting: serde::Serialize, R::Refusal: serde::Serialize")
    )
)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChecksConcluded<R: Rule = AllChecksPass>(
    /// What ended it.
    pub Conclusion<R>,
);

/// What ended a wait for checks.
///
/// Whether the pull request was merged, closed, a draft or at another head is
/// looked at in that order, and before the rule.
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize),
    serde(bound(serialize = "R::Waiting: serde::Serialize, R::Refusal: serde::Serialize"))
)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Conclusion<R: Rule = AllChecksPass> {
    /// The rule accepted these checks, which are complete and on the head asked about.
    GoodEnough(Box<Checks>),
    /// The rule says that the checks will never be good enough.
    Refused(R::Refusal),
    /// The pull request has another head now.
    HeadMoved {
        /// The full SHA of the new head.
        head_sha: String,
    },
    /// The pull request was merged already.
    Merged {
        /// The full SHA of the head it was merged at, which may not be the one asked about.
        head_sha: String,
    },
    /// The pull request was closed without being merged.
    Closed,
    /// The pull request is a draft.
    Draft,
    /// The rule accepted checks that weren't all read.
    ///
    /// [AllChecksPass] refuses such a read itself.
    Incomplete(Incomplete),
    /// The limit passed first.
    TimeRanOut {
        /// What the last look found, or None if no look had finished.
        last_look: Option<LastLook<R>>,
    },
    /// Reading the checks failed in a way that trying again doesn't change.
    Unreadable(Failure<ReadChecksRefusal>),
    /// The plugin's access handle doesn't cover this read.
    NotAllowed(AccessError),
}

/// What a wait knew when its time ran out.
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize),
    serde(bound(serialize = "R::Waiting: serde::Serialize"))
)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LastLook<R: Rule = AllChecksPass> {
    /// The rule was still waiting, for this reason.
    NotYet(R::Waiting),
    /// The checks could not be read, and the next look might have worked.
    Unreadable(Failure<ReadChecksRefusal>),
}

/// Reports that a wait can't read the checks, and goes on trying.
///
/// Each wait sends this once, with the first failure, and again only after a
/// [CheckReadsRecovered]. A wait that ends while its reads fail sends no
/// [CheckReadsRecovered], and its [ChecksConcluded] says how it ended.
#[cfg_attr(feature = "serde", derive(serde::Serialize), serde(bound = ""))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckReadsFailing<R: Rule = AllChecksPass> {
    /// The wait this is about.
    pub wait: RequestId<ChecksAwaited<R>>,
    /// The base repository.
    pub repo: Repository,
    /// The pull request number.
    pub number: u64,
    /// Why the read failed.
    pub failure: Failure<ReadChecksRefusal>,
}

/// Reports that a wait can read the checks again after [CheckReadsFailing].
#[cfg_attr(feature = "serde", derive(serde::Serialize), serde(bound = ""))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckReadsRecovered<R: Rule = AllChecksPass> {
    /// The wait this is about.
    pub wait: RequestId<ChecksAwaited<R>>,
    /// The base repository.
    pub repo: Repository,
    /// The pull request number.
    pub number: u64,
}

impl<R: Rule> Message for ChecksAwaited<R> {
    const NAME: &'static str = "github-checks-awaited";
    const KIND: Kind = Kind::Request;
    type Paired = ChecksConcluded<R>;
}

impl<R: Rule> ganzir::Request for ChecksAwaited<R> {
    type Response = ChecksConcluded<R>;
}

impl<R: Rule> Message for ChecksConcluded<R> {
    const NAME: &'static str = "github-checks-concluded";
    const KIND: Kind = Kind::Response;
    type Paired = ChecksAwaited<R>;
}

impl<R: Rule> ganzir::Response for ChecksConcluded<R> {
    type Request = ChecksAwaited<R>;
}

impl<R: Rule> Message for CheckReadsFailing<R> {
    const NAME: &'static str = "github-check-reads-failing";
    const KIND: Kind = Kind::Fact;
    type Paired = Self;
}

impl<R: Rule> Fact for CheckReadsFailing<R> {}

impl<R: Rule> Message for CheckReadsRecovered<R> {
    const NAME: &'static str = "github-check-reads-recovered";
    const KIND: Kind = Kind::Fact;
    type Paired = Self;
}

impl<R: Rule> Fact for CheckReadsRecovered<R> {}

/// Waits for checks by sending [ReadChecks] again and again.
///
/// The plugin is pure logic and needs no adapter. It serves any number of
/// [ChecksAwaited] at once under one [Rule]. Install [Github](ganzir_github::Github)
/// for [ReadChecks] and the [time plugin](ganzir_time) next to it.
///
/// # How a wait goes
///
/// A wait looks at the checks when it begins, and again each time the interval
/// has passed since the last read ended. The time given to
/// [Rule::judge] runs from the beginning of the wait to the beginning of the
/// look.
///
/// - GitHub's rate limit puts off the next look until the time GitHub gave,
///   or for at least a minute if it gave none. That time is in Unix seconds,
///   so the clock must count from the Unix epoch, as Tokio's does.
/// - Other failures that can pass, such as a lost reply or a head that moved
///   to the pinned commit during the read, are tried again after the
///   interval. [CheckReadsFailing] and [CheckReadsRecovered] report them.
/// - A failure that stays, such as denied access, ends the wait with
///   [Conclusion::Unreadable].
///
/// # Stopping and suspending
///
/// Every wait ends at once when the application stops, and none delays that.
/// A wait doesn't outlive the application either. One that suspends its work
/// and resumes it later must do one of two things with each wait: cancel it
/// and send the Request again afterwards, which starts its limit and the
/// rule's allowance anew, or let it run on.
///
/// # Examples
///
/// ```
/// use core::num::NonZeroU64;
/// use ganzir_github::{Access, Repositories, Repository};
/// use ganzir_github_pull_requests::{AllChecksPass, ReadChecks, WaitForChecks};
///
/// let repo = Repository { owner: "octo".into(), name: "widgets".into() };
/// let access = Access::full()
///     .limited(Repositories::Only(vec![repo]))
///     .allow::<ReadChecks>()?
///     .build();
/// let every_30_s = NonZeroU64::new(30_000).ok_or("the interval is zero")?;
/// let plugin = WaitForChecks::new(access, AllChecksPass::default(), every_30_s);
/// # let _ = plugin;
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
pub struct WaitForChecks<R: Rule = AllChecksPass> {
    access: Access,
    rule: R,
    interval_ms: u64,
    waits: BTreeMap<RequestId<ChecksAwaited<R>>, Wait<R>>,
    stopping: bool,
}

/// GitHub asks for at least a minute's pause when it names no time to resume.
///
/// Its [guidance](https://docs.github.com/en/rest/using-the-rest-api/best-practices-for-using-the-rest-api#handle-rate-limit-errors-appropriately)
/// says that calling sooner can get an integration banned.
const RATE_LIMIT_PAUSE_MS: u64 = 60_000;

struct Wait<R: Rule> {
    reply: Reply<ChecksAwaited<R>>,
    asked: ChecksAwaited<R>,
    step: Step,
    /// When the wait began and the timer for its limit, once the clock was read.
    began: Option<(Instant, Option<RequestId<TimerRequested>>)>,
    /// GitHub's rate limit allows no look before this time.
    not_before: Instant,
    last_look: Option<LastLook<R>>,
    failing: bool,
}

enum Step {
    /// The next look begins when this timer fires.
    Resting(RequestId<TimerRequested>),
    Looking {
        read: RequestId<Request<ReadChecks>>,
        since: Instant,
    },
}

/// How long a wait rests after a read.
struct Pause {
    ms: u64,
    not_before: Instant,
}

/// What follows from a read that ended.
enum Next<R: Rule> {
    Conclude(Conclusion<R>),
    LookAgain(Pause, LastLook<R>),
}

impl<R: Rule> WaitForChecks<R> {
    /// Applies a rule to checks read through this handle, this often.
    ///
    /// The handle must allow [ReadChecks] for each repository waited on.
    /// A wait on any other ends with [Conclusion::NotAllowed].
    pub fn new(access: Access, rule: R, interval_ms: NonZeroU64) -> Self {
        Self {
            access,
            rule,
            interval_ms: interval_ms.get(),
            waits: BTreeMap::new(),
            stopping: false,
        }
    }

    fn begin<M: Used<R>>(
        &mut self,
        asked: &ChecksAwaited<R>,
        reply: Reply<ChecksAwaited<R>>,
        out: &mut Out<M, Self>,
    ) {
        if self.stopping {
            out.stopped(reply);
            return;
        }
        // A timer due at once tells the time.
        let now = out.request(TimerRequested {
            when: When::After(0),
        });
        let wait = Wait {
            reply,
            asked: asked.clone(),
            step: Step::Resting(now),
            began: None,
            not_before: Instant(0),
            last_look: None,
            failing: false,
        };
        self.waits.insert(reply.id(), wait);
    }

    fn cancel<M: Used<R>>(&mut self, reply: Reply<ChecksAwaited<R>>, out: &mut Out<M, Self>) {
        if let Some(wait) = self.waits.remove(&reply.id()) {
            wait.withdraw(out);
            out.stopped(reply);
        }
    }

    fn stopping<M: Used<R>>(&mut self, _: &Stopping, out: &mut Out<M, Self>) {
        self.stopping = true;
        for wait in core::mem::take(&mut self.waits).into_values() {
            wait.withdraw(out);
            out.stopped(wait.reply);
        }
    }

    fn timer<M: Used<R>>(
        &mut self,
        answer: Answer<'_, TimerRequested>,
        id: RequestId<TimerRequested>,
        out: &mut Out<M, Self>,
    ) {
        // Only Stopping cancels a timer of a wait that is still here, and it ends the wait too.
        let Answer::Response(TimerFired { now }) = answer else {
            return;
        };
        let found = self.waits.iter().find_map(|(key, wait)| {
            let is_limit = wait.began.is_some_and(|(_, limit)| limit == Some(id));
            let is_rest = matches!(wait.step, Step::Resting(rest) if rest == id);
            (is_limit || is_rest).then_some((*key, is_limit))
        });
        let Some((key, is_limit)) = found else {
            return;
        };
        let Some(mut wait) = self.waits.remove(&key) else {
            return;
        };
        if is_limit {
            wait.time_ran_out(out);
            return;
        }
        let limit_ms = wait.asked.limit_ms;
        let (start, _) = *wait.began.get_or_insert_with(|| {
            let limit = limit_ms.map(|limit_ms| {
                out.request(TimerRequested {
                    when: When::At(now.plus_ms(limit_ms)),
                })
            });
            (*now, limit)
        });
        // The limit's own timer can be due and not have fired yet.
        if limit_ms.is_some_and(|limit_ms| *now >= start.plus_ms(limit_ms)) {
            wait.time_ran_out(out);
            return;
        }
        if *now < wait.not_before {
            let when = When::At(wait.not_before);
            wait.step = Step::Resting(out.request(TimerRequested { when }));
            self.waits.insert(key, wait);
            return;
        }
        let read = self.access.request(ReadChecks {
            repo: wait.asked.repo.clone(),
            number: wait.asked.number,
        });
        match read {
            Ok(read) => {
                wait.step = Step::Looking {
                    read: out.request(read),
                    since: *now,
                };
                self.waits.insert(key, wait);
            }
            Err(error) => wait.conclude(Conclusion::NotAllowed(error), out),
        }
    }

    fn read<M: Used<R>>(
        &mut self,
        answer: Answer<'_, Request<ReadChecks>>,
        id: RequestId<Request<ReadChecks>>,
        out: &mut Out<M, Self>,
    ) {
        // As with timers, only Stopping cancels a read that a wait still needs.
        let Answer::Response(Response(result)) = answer else {
            return;
        };
        let found = self.waits.iter().find_map(|(key, wait)| match wait.step {
            Step::Looking { read, since } if read == id => Some((*key, since)),
            _ => None,
        });
        let Some((key, since)) = found else {
            return;
        };
        let Some(mut wait) = self.waits.remove(&key) else {
            return;
        };
        let next = self.weigh(&wait, since, result);
        // Only checks that were read are a recovery, however the wait goes on.
        if result.is_ok() {
            wait.recovered(out);
        }
        match next {
            Next::Conclude(conclusion) => wait.conclude(conclusion, out),
            Next::LookAgain(pause, last_look) => {
                if let LastLook::Unreadable(failure) = &last_look {
                    wait.failed(failure, out);
                }
                wait.last_look = Some(last_look);
                wait.not_before = pause.not_before;
                let when = When::After(pause.ms);
                wait.step = Step::Resting(out.request(TimerRequested { when }));
                self.waits.insert(key, wait);
            }
        }
    }

    fn weigh(
        &self,
        wait: &Wait<R>,
        since: Instant,
        result: &Result<Checks, Failure<ReadChecksRefusal>>,
    ) -> Next<R> {
        let soon = Pause {
            ms: self.interval_ms,
            not_before: Instant(0),
        };
        let checks = match result {
            Ok(checks) => checks,
            Err(failure) => {
                // A head that moved to the one asked about leaves a read to try again.
                if let Failure::Operation(ReadChecksRefusal::HeadMoved { pull, .. }) = failure
                    && let Some(conclusion) = wait.settled_by(pull)
                {
                    return Next::Conclude(conclusion);
                }
                let pause = match failure {
                    Failure::AccessDenied
                    | Failure::NotFound
                    | Failure::RepositoryMoved
                    | Failure::Refused { .. }
                    | Failure::TooLarge
                    | Failure::InvalidStep => {
                        return Next::Conclude(Conclusion::Unreadable(failure.clone()));
                    }
                    Failure::RateLimited {
                        retry_at: Some(seconds),
                    } => Pause {
                        not_before: Instant(seconds.saturating_mul(1_000)),
                        ..soon
                    },
                    Failure::RateLimited { retry_at: None } => Pause {
                        ms: self.interval_ms.max(RATE_LIMIT_PAUSE_MS),
                        ..soon
                    },
                    Failure::TokenUnavailable
                    | Failure::Deadline
                    | Failure::Unavailable
                    | Failure::RepeatedJsonKey
                    | Failure::InvalidAnswer
                    | Failure::Operation(_) => soon,
                };
                return Next::LookAgain(pause, LastLook::Unreadable(failure.clone()));
            }
        };
        if let Some(conclusion) = wait.settled_by(&checks.pull) {
            return Next::Conclude(conclusion);
        }
        let start = wait.began.map_or(since, |(start, _)| start);
        match self.rule.judge(checks, since.0.saturating_sub(start.0)) {
            // design-basis:ganzir-github/complete-checks-use-the-applications-rule
            Verdict::GoodEnough => Next::Conclude(match checks.incomplete() {
                Some(incomplete) => Conclusion::Incomplete(incomplete),
                None => Conclusion::GoodEnough(Box::new(checks.clone())),
            }),
            Verdict::NotYet(waiting) => Next::LookAgain(soon, LastLook::NotYet(waiting)),
            Verdict::Never(refusal) => Next::Conclude(Conclusion::Refused(refusal)),
        }
    }
}

impl<R: Rule> Wait<R> {
    /// Returns the conclusion if the pull request makes its checks irrelevant.
    fn settled_by(&self, pull: &CheckedPull) -> Option<Conclusion<R>> {
        let head_sha = || pull.head.sha.clone();
        match pull.state {
            PullState::Merged => Some(Conclusion::Merged {
                head_sha: head_sha(),
            }),
            PullState::Closed => Some(Conclusion::Closed),
            PullState::Open if pull.draft => Some(Conclusion::Draft),
            PullState::Open if pull.head.sha != self.asked.head_sha => {
                Some(Conclusion::HeadMoved {
                    head_sha: head_sha(),
                })
            }
            PullState::Open => None,
        }
    }

    fn failed<M: Used<R>>(
        &mut self,
        failure: &Failure<ReadChecksRefusal>,
        out: &mut Out<M, WaitForChecks<R>>,
    ) {
        if !core::mem::replace(&mut self.failing, true) {
            out.send(CheckReadsFailing {
                wait: self.reply.id(),
                repo: self.asked.repo.clone(),
                number: self.asked.number,
                failure: failure.clone(),
            });
        }
    }

    fn recovered<M: Used<R>>(&mut self, out: &mut Out<M, WaitForChecks<R>>) {
        if core::mem::take(&mut self.failing) {
            out.send(CheckReadsRecovered {
                wait: self.reply.id(),
                repo: self.asked.repo.clone(),
                number: self.asked.number,
            });
        }
    }

    fn time_ran_out<M: Used<R>>(mut self, out: &mut Out<M, WaitForChecks<R>>) {
        let last_look = self.last_look.take();
        self.conclude(Conclusion::TimeRanOut { last_look }, out);
    }

    fn conclude<M: Used<R>>(self, conclusion: Conclusion<R>, out: &mut Out<M, WaitForChecks<R>>) {
        self.withdraw(out);
        out.respond(self.reply, ChecksConcluded(conclusion));
    }

    /// Cancels what the wait still has open. An answered Request ignores its Cancel.
    fn withdraw<M: Used<R>>(&self, out: &mut Out<M, WaitForChecks<R>>) {
        match self.step {
            Step::Resting(timer) => out.cancel(timer),
            Step::Looking { read, .. } => out.cancel(read),
        }
        if let Some((_, Some(limit))) = self.began {
            out.cancel(limit);
        }
    }
}

trait Used<R: Rule>:
    Messages
    + Contains<ChecksAwaited<R>>
    + Contains<ChecksConcluded<R>>
    + Contains<CheckReadsFailing<R>>
    + Contains<CheckReadsRecovered<R>>
    + Contains<Request<ReadChecks>>
    + Contains<Response<ReadChecks>>
    + Contains<TimerRequested>
    + Contains<TimerFired>
{
}

impl<M, R> Used<R> for M
where
    M: Messages
        + Contains<ChecksAwaited<R>>
        + Contains<ChecksConcluded<R>>
        + Contains<CheckReadsFailing<R>>
        + Contains<CheckReadsRecovered<R>>
        + Contains<Request<ReadChecks>>
        + Contains<Response<ReadChecks>>
        + Contains<TimerRequested>
        + Contains<TimerFired>,
    R: Rule,
{
}

impl<R: Rule> LogicDefinition for WaitForChecks<R> {
    type Command = Infallible;
    type Outcome = Infallible;

    fn name() -> Cow<'static, str> {
        "github-wait-for-checks".into()
    }
}

impl<M: Used<R>, R: Rule> Logic<M> for WaitForChecks<R> {
    fn wire(w: &mut Wiring<Self, M>) {
        w.on(Self::begin)
            .on(Self::cancel)
            .on(Self::stopping)
            .on(Self::timer)
            .on(Self::read);
    }
}
