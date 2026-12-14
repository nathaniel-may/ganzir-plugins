//! Coordinates suspend and resume Requests across an application's plugins.
//!
//! [`plugin`] checks the roster during Preflight. Each [`Suspended`] handler
//! stops starting work and opens a [`SuspendHold`] if it needs time to settle.
//! [`SuspendStatus`] publishes progress until all holds close.
//! The time plugin provides the clock for progress and recovery after the host sleeps.
//!
//! # Wiring participants
//!
//! Include the Messages in [`SuspendMessages`] in the application's Message
//! enum. Preflight checks self-starting plugins for a [`Suspended`] handler
//! or a [`Decisions::keeps_running`] entry. On-demand providers need no
//! entry. Registration order can vary.
//!
//! Stop starting work in the [`Suspended`] handler. Open a [`SuspendHold`]
//! only while work needs to settle. Keep its Request ID private, use it
//! with [`UpdateSuspendHold`] to change the reported groups, and cancel
//! the hold when quiet or on Stopping. Cancel any outstanding long-running
//! Requests your plugin owns. For example, the caller of a check wait
//! cancels its own Request and the provider handles the cancellation.
//! Use [`messages::SuspendState`] to defer new work until [`Recovered`].
//!
//! Send [`Suspend`] or [`Resume`] from the application logic that controls
//! the transition. A resume requested during settlement waits its turn.
//! Use [`SuspendStatus`] to report open groups and elapsed time. A
//! [`SuspendOptions::with_settle_ms`] override controls when the status
//! flags a slow suspend.
//!
//! # Examples
//!
//! ```
//! use ganzir_suspend::{Decisions, plugin};
//! use ganzir_time::TimeLogic;
//!
//! let suspend = plugin(Decisions::default().keeps_running::<TimeLogic>());
//! # let _ = suspend;
//! ```

#![no_std]
#![forbid(unsafe_code)]
#![deny(missing_docs)]

extern crate alloc;

use alloc::{borrow::Cow, collections::VecDeque, string::String, vec::Vec};
use core::{cell::Cell, convert::Infallible};

use ganzir::{
    Answer, Canceled, Logic, LogicDefinition, Out, PluginId, Reply, RequestId, Roster, Started,
    Stopping, Wiring,
};
use ganzir_requests::OpenRequests;
use ganzir_time::{Instant, TimerFired, TimerRequested, When};

mod composition;
pub mod messages;

#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct Readme;

pub use composition::Decisions;
use messages::{
    ClockTick, PrepareRecovery, Recover, RecoverStarted, Recovered, RecoveryPrepared,
    RecoveryReason, Resume, ResumeDone, Resumed, Suspend, SuspendConfirmed, SuspendDone,
    SuspendGroup, SuspendHold, SuspendHoldEnded, SuspendHoldUpdated, SuspendStatus, Suspended,
    UpdateSuspendHold,
};

/// The default delay of five seconds before reporting a slow suspend.
///
/// Set a different delay with [`SuspendOptions::with_settle_ms`].
// design-basis:ganzir-suspend/suspend-waits-for-participants, design-basis:ganzir-suspend/status-reports-what-it-waits-for
pub const SUSPEND_SETTLE_MS: u64 = 5_000;

/// How often the plugin's clock ticks, in milliseconds: every 5 seconds.
///
/// A participant checking a wall-clock deadline against [`ClockTick`] runs
/// within this long of it. Shorter ticks cost more Messages; longer ones
/// delay what fell due while the host slept.
pub const CLOCK_TICK_MS: u64 = 5_000;

/// How far past its tick the clock must move to count as a host sleep, in milliseconds: a minute.
///
/// A busy runtime never delays a 5-second timer by a minute, so a larger gap
/// means the host was asleep, as long as its wall clock is right on waking.
// design-basis:ganzir-suspend/recovery-triggers-and-step
pub const CLOCK_JUMP_MS: u64 = 60_000;

/// The reason the plugin gives a recovery it starts after a clock jump: `host-slept`.
///
/// # Examples
///
/// ```
/// assert_eq!(ganzir_suspend::HOST_SLEPT.name(), "host-slept");
/// ```
pub const HOST_SLEPT: RecoveryReason = RecoveryReason("host-slept");

/// The reason the plugin gives a recovery it starts on a resume: `resumed`.
///
/// # Examples
///
/// ```
/// assert_eq!(ganzir_suspend::RESUMED.name(), "resumed");
/// ```
pub const RESUMED: RecoveryReason = RecoveryReason("resumed");

/// Returns the gap between ticks at `previous` and `now`, if it is a clock jump.
///
/// A jump is a gap of more than [`CLOCK_TICK_MS`]` + `[`CLOCK_JUMP_MS`]
/// milliseconds. A clock that went backwards is none.
///
/// # Examples
///
/// ```
/// use ganzir_suspend::{CLOCK_JUMP_MS, CLOCK_TICK_MS, jumped};
///
/// assert_eq!(jumped(1_000, 1_000 + CLOCK_TICK_MS + CLOCK_JUMP_MS), None);
/// assert_eq!(
///     jumped(1_000, 1_001 + CLOCK_TICK_MS + CLOCK_JUMP_MS),
///     Some(1 + CLOCK_TICK_MS + CLOCK_JUMP_MS)
/// );
/// assert_eq!(jumped(1_000, 0), None);
/// ```
pub fn jumped(previous: u64, now: u64) -> Option<u64> {
    let gap = now.checked_sub(previous)?;
    (gap > CLOCK_TICK_MS.saturating_add(CLOCK_JUMP_MS)).then_some(gap)
}

ganzir_macros::uses!(
    /// The Messages required to coordinate suspend, resume, and recovery.
    pub trait SuspendMessages: Suspended, Resumed, SuspendConfirmed, SuspendHold, SuspendHoldEnded,
        UpdateSuspendHold, SuspendHoldUpdated, SuspendStatus, TimerRequested, TimerFired, ClockTick, Recover,
        RecoverStarted, Recovered, PrepareRecovery, RecoveryPrepared, Suspend, SuspendDone,
        Resume, ResumeDone
);

/// Builds the suspend plugin using the given roster exceptions.
///
/// Add the returned logic alongside the time plugin. Preflight reports any
/// missing or invalid [`Decisions`].
pub fn plugin(decisions: Decisions) -> SuspendLogic {
    plugin_with(decisions, SuspendOptions::default())
}

/// Configures when a slow suspend is reported.
#[derive(Debug, Clone, Copy)]
pub struct SuspendOptions {
    settle_ms: u64,
}

impl Default for SuspendOptions {
    fn default() -> Self {
        Self {
            settle_ms: SUSPEND_SETTLE_MS,
        }
    }
}

impl SuspendOptions {
    /// Sets the wait in milliseconds before reporting a slow suspend.
    ///
    /// # Examples
    ///
    /// ```
    /// use ganzir_suspend::{Decisions, SuspendOptions, plugin_with};
    ///
    /// let suspend = plugin_with(Decisions::default(), SuspendOptions::default().with_settle_ms(500));
    /// # let _ = suspend;
    /// ```
    #[must_use]
    pub const fn with_settle_ms(mut self, settle_ms: u64) -> Self {
        self.settle_ms = settle_ms;
        self
    }
}

/// Builds the suspend plugin with a custom delay before slow-suspend reporting.
pub fn plugin_with(decisions: Decisions, options: SuspendOptions) -> SuspendLogic {
    SuspendLogic::new(decisions, options)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    Running,
    Suspending,
    Suspended,
    Resuming,
    Stopping,
}

impl Phase {
    /// Returns whether a clock jump waits for the resume's recovery.
    // design-basis:ganzir-suspend/suspend-waits-for-participants
    fn defers_recovery(self) -> bool {
        matches!(self, Self::Suspending | Self::Suspended)
    }
}

/// A recovery waiting for the application to send [`RecoveryPrepared`].
#[derive(Debug, Clone, Copy)]
struct Recovery {
    /// The first reason, when recoveries merged.
    reason: RecoveryReason,
    /// The latest tick's time when the recovery started.
    now_ms: Option<u64>,
}

#[derive(Debug, Clone)]
enum TransitionRequest {
    Suspend(Reply<Suspend>),
    Resume(Reply<Resume>),
}

/// Coordinates suspend, resume, clock ticks, and recovery.
///
/// Add the value returned by [`plugin`] to the application alongside the time plugin.
#[derive(Debug, Clone)]
pub struct SuspendLogic {
    options: SuspendOptions,
    phase: Phase,
    decisions: Decisions,
    prepares_recovery: Cell<bool>,
    last_status: Option<SuspendStatus>,
    elapsed_ms: u64,
    settle_warned: bool,
    queued: VecDeque<TransitionRequest>,
    suspends: Vec<(Reply<Suspend>, SuspendDone)>,
    resumes: Vec<Reply<Resume>>,
    confirmed: bool,
    holds: OpenRequests<SuspendHold, Vec<SuspendGroup>>,
    settle: Option<RequestId<TimerRequested>>,
    suspend_clock: Option<RequestId<TimerRequested>>,
    resume_clocks: Vec<(RequestId<TimerRequested>, Instant)>,
    suspended_at: Option<Instant>,
    /// The timer for the next clock tick, while it is out.
    tick: Option<RequestId<TimerRequested>>,
    last_tick: Option<u64>,
    recovering: Option<Recovery>,
    /// The [`Recover`] Requests the pending recovery answers.
    requested: Vec<Reply<Recover>>,
}

impl LogicDefinition for SuspendLogic {
    type Command = Infallible;
    type Outcome = Infallible;

    fn name() -> Cow<'static, str> {
        "suspend".into()
    }
    // design-basis:ganzir-suspend/participants-from-the-roster
    fn check(&self, id: PluginId, roster: &Roster) -> Vec<String> {
        let mut findings = self.decisions.check(id, roster);
        let mut preparers: Vec<_> = roster
            .labels()
            .filter(|label| roster.handles::<PrepareRecovery>(label.id))
            .map(|label| label.name.as_ref())
            .collect();
        self.prepares_recovery.set(!preparers.is_empty());
        if preparers.len() > 1 {
            preparers.sort_unstable();
            findings.push(alloc::format!(
                "only one plugin may handle PrepareRecovery: {}",
                preparers.join(", ")
            ));
        }
        findings
    }
}

impl<M: SuspendMessages> Logic<M> for SuspendLogic {
    fn wire(w: &mut Wiring<Self, M>) {
        w.on(Self::on_started)
            .on(Self::on_stopping)
            .on(Self::on_prepared)
            .confirmation::<SuspendConfirmed>()
            .on(Self::on_confirmed)
            .on(Self::on_hold)
            .on(Self::on_update_hold)
            .on(Self::on_cancel_hold)
            .on(Self::on_timer)
            .on(Self::on_recover)
            .on(Self::on_suspend)
            .on(Self::on_resume);
    }
}

impl SuspendLogic {
    fn new(decisions: Decisions, options: SuspendOptions) -> Self {
        Self {
            options,
            decisions,
            prepares_recovery: Cell::default(),
            last_status: None,
            elapsed_ms: 0,
            phase: Phase::Running,
            settle_warned: false,
            queued: VecDeque::new(),
            suspends: Vec::new(),
            resumes: Vec::new(),
            confirmed: false,
            holds: OpenRequests::new(),
            settle: None,
            suspend_clock: None,
            resume_clocks: Vec::new(),
            suspended_at: None,
            tick: None,
            last_tick: None,
            recovering: None,
            requested: Vec::new(),
        }
    }

    fn held_groups(&self) -> Vec<SuspendGroup> {
        let mut groups: Vec<_> = self.holds.iter().map(|(_, groups)| groups).collect();
        groups.sort_unstable();
        groups.into_iter().flatten().cloned().collect()
    }

    // design-basis:ganzir-suspend/status-reports-what-it-waits-for
    fn publish_status<M: SuspendMessages>(&mut self, out: &mut Out<M, Self>) {
        let status = match self.phase {
            Phase::Running => SuspendStatus::Running,
            Phase::Suspending => SuspendStatus::Suspending {
                held: self.held_groups(),
                elapsed_ms: self.elapsed_ms,
                slow: self.settle_warned,
            },
            Phase::Suspended => SuspendStatus::Suspended,
            Phase::Resuming => SuspendStatus::Resuming,
            Phase::Stopping => return,
        };
        if self.last_status.as_ref() != Some(&status) {
            self.last_status = Some(status.clone());
            out.send(status);
        }
    }

    fn on_started<M: SuspendMessages>(&mut self, _: &Started, out: &mut Out<M, Self>) {
        self.publish_status(out);
        self.request_tick(out);
    }

    fn request_tick<M: SuspendMessages>(&mut self, out: &mut Out<M, Self>) {
        self.tick = Some(out.request(TimerRequested {
            when: When::After(CLOCK_TICK_MS),
        }));
    }

    fn on_tick<M: SuspendMessages>(
        &mut self,
        answer: Answer<'_, TimerRequested>,
        out: &mut Out<M, Self>,
    ) {
        self.tick = None;
        match answer {
            Answer::Response(TimerFired { now }) => {
                let now_ms = now.0;
                out.send(ClockTick { now_ms });
                self.update_elapsed(*now, out);
                let previous = self.last_tick.replace(now_ms);
                if let Some(gap_ms) = previous.and_then(|previous| jumped(previous, now_ms)) {
                    let gap_minutes = gap_ms / 60_000;
                    if self.phase.defers_recovery() {
                        tracing::info!(gap_minutes, "recovery deferred while suspended");
                    } else {
                        tracing::info!(gap_minutes, "clock jumped");
                        self.start_recovery(HOST_SLEPT, out);
                    }
                }
                self.request_tick(out);
            }
            // The time plugin settled it on Stopping: keep ticking through
            // the drain.
            Answer::Canceled(Canceled::Stopped) => self.request_tick(out),
            // The plugin never cancels its tick.
            Answer::Canceled(Canceled::Detached) => {}
        }
    }

    fn on_recover<M: SuspendMessages>(
        &mut self,
        recover: &Recover,
        reply: Reply<Recover>,
        out: &mut Out<M, Self>,
    ) {
        self.requested.push(reply);
        self.start_recovery(recover.reason, out);
    }

    /// Starts a recovery for `reason`, unless one is pending, which it merges into.
    // design-basis:ganzir-suspend/recovery-triggers-and-step
    fn start_recovery<M: SuspendMessages>(
        &mut self,
        reason: RecoveryReason,
        out: &mut Out<M, Self>,
    ) {
        if self.recovering.is_some() {
            return;
        }
        self.recovering = Some(Recovery {
            reason,
            now_ms: self.last_tick,
        });
        if self.prepares_recovery.get() {
            out.send(PrepareRecovery);
        } else {
            self.finish_recovery(out);
        }
    }

    // design-basis:ganzir-suspend/resume-recovers-first, design-basis:ganzir-suspend/recovery-triggers-and-step
    fn on_prepared<M: SuspendMessages>(&mut self, _: &RecoveryPrepared, out: &mut Out<M, Self>) {
        self.finish_recovery(out);
        self.apply_requests(out);
    }

    fn finish_recovery<M: SuspendMessages>(&mut self, out: &mut Out<M, Self>) {
        let Some(Recovery { reason, now_ms }) = self.recovering.take() else {
            return;
        };
        tracing::info!(reason = reason.name(), "recovered");
        out.send(Recovered { reason, now_ms });
        for reply in core::mem::take(&mut self.requested) {
            out.respond(reply, RecoverStarted);
        }
        if self.phase == Phase::Resuming {
            self.finish_resume(out);
        }
    }

    fn on_suspend<M: SuspendMessages>(
        &mut self,
        _: &Suspend,
        response: Reply<Suspend>,
        out: &mut Out<M, Self>,
    ) {
        self.queued.push_back(TransitionRequest::Suspend(response));
        self.apply_requests(out);
    }

    fn on_resume<M: SuspendMessages>(
        &mut self,
        _: &Resume,
        response: Reply<Resume>,
        out: &mut Out<M, Self>,
    ) {
        self.queued.push_back(TransitionRequest::Resume(response));
        self.apply_requests(out);
    }

    // design-basis:ganzir-suspend/suspend-by-request, design-basis:ganzir-suspend/suspend-waits-for-participants
    fn apply_requests<M: SuspendMessages>(&mut self, out: &mut Out<M, Self>) {
        while let Some(request) = self.queued.pop_front() {
            match (self.phase, request) {
                // Keep every later Request behind one waiting for the opposite transition.
                (Phase::Suspending, request @ TransitionRequest::Resume(_))
                | (Phase::Resuming, request @ TransitionRequest::Suspend(_)) => {
                    self.queued.push_front(request);
                    break;
                }
                (Phase::Running, TransitionRequest::Suspend(response)) => {
                    self.suspends.push((response, SuspendDone::Started));
                    self.start_suspend(out);
                }
                (Phase::Suspending, TransitionRequest::Suspend(response)) => {
                    self.suspends
                        .push((response, SuspendDone::AlreadySuspended));
                }
                (Phase::Suspended, TransitionRequest::Suspend(response)) => {
                    out.respond(response, SuspendDone::AlreadySuspended);
                }
                (Phase::Running, TransitionRequest::Resume(response)) => {
                    out.respond(response, ResumeDone);
                }
                (Phase::Suspended, TransitionRequest::Resume(response)) => {
                    self.resumes.push(response);
                    self.start_resume(out);
                }
                (Phase::Resuming, TransitionRequest::Resume(response)) => {
                    self.resumes.push(response);
                }
                (Phase::Stopping, TransitionRequest::Suspend(response)) => out.stopped(response),
                (Phase::Stopping, TransitionRequest::Resume(response)) => out.stopped(response),
            }
        }
    }

    fn on_stopping<M: SuspendMessages>(&mut self, _: &Stopping, out: &mut Out<M, Self>) {
        // A pending recovery still finishes, and the clock keeps ticking.
        self.phase = Phase::Stopping;
        self.holds.stopped_all(out);
        for (response, _) in self.suspends.drain(..) {
            out.stopped(response);
        }
        for response in self.resumes.drain(..) {
            out.stopped(response);
        }
        self.apply_requests(out);
        if let Some(timer) = self.suspend_clock.take() {
            out.cancel(timer);
        }
        for (timer, _) in self.resume_clocks.drain(..) {
            out.cancel(timer);
        }
        if let Some(timer) = self.settle.take() {
            out.cancel(timer);
        }
    }

    fn start_suspend<M: SuspendMessages>(&mut self, out: &mut Out<M, Self>) {
        self.phase = Phase::Suspending;
        self.confirmed = false;
        self.elapsed_ms = 0;
        self.suspended_at = None;
        self.settle_warned = false;
        self.suspend_clock = Some(out.request(TimerRequested {
            when: When::After(0),
        }));
        out.send_then(Suspended, SuspendConfirmed(()));
        self.publish_status(out);
        tracing::info!("suspending");
        self.settle = Some(out.request(TimerRequested {
            when: When::After(self.options.settle_ms),
        }));
    }

    // design-basis:ganzir-suspend/resume-recovers-first
    fn start_resume<M: SuspendMessages>(&mut self, out: &mut Out<M, Self>) {
        out.send(Resumed);
        self.phase = Phase::Resuming;
        self.publish_status(out);
        tracing::info!("resuming");
        self.start_recovery(RESUMED, out);
    }

    // design-basis:ganzir-suspend/suspend-waits-for-participants
    fn on_confirmed<M: SuspendMessages>(&mut self, _: &SuspendConfirmed, out: &mut Out<M, Self>) {
        self.confirmed = true;
        self.try_settle(out);
    }

    fn try_settle<M: SuspendMessages>(&mut self, out: &mut Out<M, Self>) {
        if self.phase == Phase::Suspending {
            if self.confirmed && self.holds.is_empty() {
                self.finish_suspend(out);
                self.apply_requests(out);
            } else {
                self.publish_status(out);
            }
        }
    }

    fn finish_suspend<M: SuspendMessages>(&mut self, out: &mut Out<M, Self>) {
        self.phase = Phase::Suspended;
        if let Some(timer) = self.settle.take() {
            out.cancel(timer);
        }
        self.publish_status(out);
        tracing::info!("suspended");
        for (response, done) in self.suspends.drain(..) {
            out.respond(response, done);
        }
    }

    fn on_hold<M: SuspendMessages>(
        &mut self,
        hold: &SuspendHold,
        response: Reply<SuspendHold>,
        out: &mut Out<M, Self>,
    ) {
        if self.phase == Phase::Suspending && !self.confirmed {
            self.holds.insert(response, hold.groups.clone());
            self.publish_status(out);
        } else {
            out.respond(response, SuspendHoldEnded);
        }
    }

    fn on_update_hold<M: SuspendMessages>(
        &mut self,
        update: &UpdateSuspendHold,
        response: Reply<UpdateSuspendHold>,
        out: &mut Out<M, Self>,
    ) {
        let Some((_, groups)) = self.holds.get_mut(update.session) else {
            out.respond(response, SuspendHoldUpdated::Closed);
            return;
        };
        groups.clone_from(&update.groups);
        self.publish_status(out);
        out.respond(response, SuspendHoldUpdated::Updated);
    }

    fn on_cancel_hold<M: SuspendMessages>(
        &mut self,
        response: Reply<SuspendHold>,
        out: &mut Out<M, Self>,
    ) {
        if self.holds.stopped(out, response.id()).is_some() {
            self.try_settle(out);
        }
    }

    fn on_timer<M: SuspendMessages>(
        &mut self,
        answer: Answer<'_, TimerRequested>,
        id: RequestId<TimerRequested>,
        out: &mut Out<M, Self>,
    ) {
        if self.tick == Some(id) {
            self.on_tick(answer, out);
            return;
        }
        if self.suspend_clock == Some(id) {
            self.suspend_clock = None;
            if let Answer::Response(fired) = answer {
                self.suspended_at = Some(fired.now);
            }
            return;
        }
        if let Some(index) = self
            .resume_clocks
            .iter()
            .position(|(timer, _)| *timer == id)
        {
            let (_, then) = self.resume_clocks.swap_remove(index);
            match answer {
                Answer::Response(fired) => {
                    let suspended_minutes = fired.now.0.saturating_sub(then.0) / 60_000;
                    tracing::info!(suspended_minutes, "resumed");
                }
                Answer::Canceled(_) => tracing::info!("resumed"),
            }
            return;
        }
        if self.settle != Some(id) {
            return;
        }
        self.settle = None;
        if let Answer::Response(fired) = answer
            && self.phase == Phase::Suspending
        {
            self.read_elapsed(fired.now);
            tracing::warn!(held = ?self.held_groups(), "the suspend has not settled");
            self.settle_warned = true;
            self.publish_status(out);
        }
    }

    fn read_elapsed(&mut self, now: Instant) {
        if let Some(start) = self.suspended_at {
            self.elapsed_ms = self.elapsed_ms.max(now.0.saturating_sub(start.0));
        }
    }

    fn update_elapsed<M: SuspendMessages>(&mut self, now: Instant, out: &mut Out<M, Self>) {
        if self.phase == Phase::Suspending {
            self.read_elapsed(now);
            self.publish_status(out);
        }
    }

    fn finish_resume<M: SuspendMessages>(&mut self, out: &mut Out<M, Self>) {
        self.phase = Phase::Running;
        self.publish_status(out);
        if let Some(timer) = self.suspend_clock.take() {
            out.cancel(timer);
        }
        if let Some(then) = self.suspended_at.take() {
            let timer = out.request(TimerRequested {
                when: When::After(0),
            });
            self.resume_clocks.push((timer, then));
        } else {
            tracing::info!("resumed");
        }
        for response in self.resumes.drain(..) {
            out.respond(response, ResumeDone);
        }
    }
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::panic, reason = "tests")]
mod tests;
