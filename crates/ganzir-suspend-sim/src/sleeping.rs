//! The time plugin's simulation adapter for a host that sleeps.

use alloc::vec::Vec;

use ganzir::Adapter;
use ganzir_ecosystem_sim::{Sim, SimCx, VirtualTime};
use ganzir_time::{Instant, TimeCommand, TimeOutcome, When};

/// Simulates the time plugin on a host that sleeps, where timers count only awake time.
///
/// Virtual time is the wall clock, and a timer counts only the time the host
/// is awake, as the Tokio adapter's timers do on a host that sleeps.
///
/// It is built with a list of sleeps, each `(asleep_at_ms, for_ms)`: the
/// host is asleep from virtual time `asleep_at_ms` for `for_ms`
/// milliseconds.
///
/// - [`TimeCommand::ReadClock`] and every
///   [`TimeOutcome::Elapsed`]'s `now` report the virtual time unchanged:
///   the wall clock is right on waking.
/// - A timer's delay is `ms` for `When::After(ms)`, and `at − now`,
///   saturating, for `When::At(at)`, since the tokio adapter waits for both
///   in monotonic time. The timer fires at the first virtual time by which
///   that much awake time has passed since its `Sleep` ran. Time inside a
///   sleep doesn't count.
/// - [`TimeCommand::Settle`] is as in Ganzir's `SimTime`: each timer's
///   `Elapsed` goes on the virtual timeline when its `Sleep` runs, so
///   `Settle` only submits `Settled` now. A due timer's `Elapsed` was
///   scheduled earlier and leaves first, and a future one's arrives later
///   and answers nobody.
///
/// Only timers sleep. The other simulation adapters keep answering while
/// the host is asleep, which no test relies on.
///
/// With no sleeps it behaves exactly as `SimTime`.
///
/// # Examples
///
/// ```
/// use ganzir_suspend_sim::SleepingSimTime;
/// use ganzir::App;
/// use ganzir_ecosystem_sim::Sim;
/// # use ganzir_suspend::messages::*;
/// # use ganzir_time::{TimeIs, TimeOutcome, TimerFired, TimerRequested};
/// # ganzir_macros::messages! {
/// #     enum Msg {
/// #         TimeIs(TimeIs), TimeOutcome(TimeOutcome), TimerFired(TimerFired),
/// #         TimerRequested(TimerRequested), SuspendStatus(SuspendStatus),
/// #         PrepareRecovery(PrepareRecovery), RecoveryPrepared(RecoveryPrepared),
/// #         Suspended(Suspended), Resumed(Resumed), SuspendConfirmed(SuspendConfirmed),
/// #         SuspendHold(SuspendHold), SuspendHoldEnded(SuspendHoldEnded), UpdateSuspendHold(UpdateSuspendHold),
/// #         SuspendHoldUpdated(SuspendHoldUpdated), ClockTick(ClockTick), Recover(Recover),
/// #         RecoverStarted(RecoverStarted), Recovered(Recovered),
/// #         Suspend(Suspend), SuspendDone(SuspendDone), Resume(Resume), ResumeDone(ResumeDone),
/// #     }
/// # }
///
/// // Asleep for two hours from the tenth minute.
/// let time = SleepingSimTime::new([(600_000, 7_200_000)]);
/// // A 5-second timer set a second before the sleep fires 4 seconds after it.
/// assert_eq!(time.fires_at(599_000, 5_000), 600_000 + 7_200_000 + 4_000);
///
/// let app = App::<Sim, Msg>::builder()
///     .add_plugin(ganzir_time::plugin(time))
///     .add_plugin(ganzir_suspend::plugin(ganzir_suspend::Decisions::default().keeps_running::<ganzir_time::TimeLogic>()));
/// let _ = app.build()?;
/// # Ok::<(), ganzir::PreflightReport>(())
/// ```
// design-basis:ganzir-suspend/recovery-triggers-and-step
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SleepingSimTime {
    /// The sleeps, as `(asleep_at_ms, for_ms)`, sorted by when they start.
    sleeps: Vec<(u64, u64)>,
}

impl SleepingSimTime {
    /// Builds a host that sleeps for each `(asleep_at_ms, for_ms)` in `sleeps`.
    ///
    /// Overlapping sleeps merge.
    ///
    /// # Examples
    ///
    /// ```
    /// use ganzir_suspend_sim::SleepingSimTime;
    ///
    /// let time = SleepingSimTime::new([(30, 10), (10, 10)]);
    /// // Awake 0..10, asleep 10..20, awake 20..30, asleep 30..40.
    /// assert_eq!(time.fires_at(0, 25), 45);
    /// ```
    pub fn new(sleeps: impl IntoIterator<Item = (u64, u64)>) -> Self {
        let mut sleeps: Vec<(u64, u64)> = sleeps.into_iter().collect();
        sleeps.sort_unstable();
        Self { sleeps }
    }

    /// Returns the first virtual time at or after `from` by which `delay` milliseconds of awake time have passed.
    ///
    /// # Examples
    ///
    /// ```
    /// use ganzir_suspend_sim::SleepingSimTime;
    ///
    /// // Asleep from 10 to 110: a timer set at 50 counts from the wake.
    /// let time = SleepingSimTime::new([(10, 100)]);
    /// assert_eq!(time.fires_at(50, 5), 115);
    /// ```
    pub fn fires_at(&self, from: u64, delay: u64) -> u64 {
        if delay == 0 {
            return from;
        }
        let mut t = from;
        let mut remaining = delay;
        for &(asleep_at, for_ms) in &self.sleeps {
            let awake_at = asleep_at.saturating_add(for_ms);
            if awake_at <= t {
                continue;
            }
            if asleep_at > t {
                let awake = asleep_at - t;
                if remaining <= awake {
                    return t.saturating_add(remaining);
                }
                remaining -= awake;
            }
            t = awake_at;
        }
        t.saturating_add(remaining)
    }
}

impl Adapter for SleepingSimTime {
    type Ecosystem = Sim;
    type Command = TimeCommand;
    type Outcome = TimeOutcome;

    fn execute(&mut self, cmd: TimeCommand, cx: &mut SimCx<TimeOutcome>) {
        match cmd {
            TimeCommand::ReadClock => cx.submit_now(TimeOutcome::ClockRead {
                now: Instant(cx.now().0),
            }),
            TimeCommand::Sleep { when, reply } => {
                let now = cx.now().0;
                let delay = match when {
                    When::At(at) => at.0.saturating_sub(now),
                    When::After(ms) => ms,
                };
                let fires = self.fires_at(now, delay);
                cx.schedule_at(
                    VirtualTime(fires),
                    TimeOutcome::Elapsed {
                        now: Instant(fires),
                        reply,
                    },
                );
            }
            // Outcomes due at the same time leave in the order they were
            // scheduled, so every due `Elapsed` leaves before this.
            TimeCommand::Settle => cx.submit_now(TimeOutcome::Settled),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn with_no_sleeps_a_delay_is_virtual_time() {
        let time = SleepingSimTime::default();
        assert_eq!(time.fires_at(0, 0), 0);
        assert_eq!(time.fires_at(7, 5), 12);
        assert_eq!(time.fires_at(7, u64::MAX), u64::MAX);
    }

    #[test]
    fn time_asleep_does_not_count() {
        // Asleep from 10 to 110.
        let time = SleepingSimTime::new([(10, 100)]);
        // Due before the sleep starts.
        assert_eq!(time.fires_at(0, 5), 5);
        // Due the moment the host falls asleep.
        assert_eq!(time.fires_at(0, 10), 10);
        // Spans the sleep: 10 awake before it, 5 after.
        assert_eq!(time.fires_at(0, 15), 115);
        // Asked for during the sleep: counts from the wake.
        assert_eq!(time.fires_at(50, 5), 115);
        // Asked for after the sleep.
        assert_eq!(time.fires_at(200, 5), 205);
        // A zero delay fires at once, even while asleep.
        assert_eq!(time.fires_at(50, 0), 50);
    }

    #[test]
    fn several_sleeps_each_stop_the_timer() {
        let time = SleepingSimTime::new([(30, 10), (10, 10)]);
        // Awake 0..10, asleep 10..20, awake 20..30, asleep 30..40.
        assert_eq!(time.fires_at(0, 25), 45);
        // Overlapping sleeps merge.
        let time = SleepingSimTime::new([(10, 20), (15, 30)]);
        assert_eq!(time.fires_at(0, 15), 50);
    }
}
