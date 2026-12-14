//! Defines the Messages for requesting a suspend or resume, reporting held work, the clock, and recovery.
//!
//! A handler of [`Suspended`] stops starting work and opens a [`SuspendHold`]
//! if its in-flight work must settle. [`SuspendStatus`] publishes the groups
//! of the open holds.
//! [`Recovered`] tells them to recover, after a resume, a clock jump or a
//! [`Recover`] Request, and [`SuspendState`] tracks the cycle for a participant.
//! [`ClockTick`] gives every participant the wall clock every few seconds.
//!
//! # Examples
//!
//! An application names its own reason for asking the plugin to recover:
//!
//! ```
//! use ganzir_suspend::messages::{Recover, RecoveryReason};
//!
//! const NETWORK_CHANGED: RecoveryReason = RecoveryReason("network-changed");
//! let request = Recover {
//!     reason: NETWORK_CHANGED,
//! };
//! assert_eq!(request.reason.name(), "network-changed");
//! ```

use alloc::{string::String, vec::Vec};

use ganzir::RequestId;
use serde::Serialize;

/// Requests a suspend and waits for its confirmation and the closure of every hold.
///
/// Stopping ends a waiting or newly received Request with
/// [`Canceled::Stopped`](ganzir::Canceled::Stopped). A caller that cancels its
/// wait receives [`Canceled::Detached`](ganzir::Canceled::Detached). The
/// suspend carries on and the caller gives up its [`SuspendDone`] Response.
/// An OS sleep hook can let its deadline pass while keeping the Request
/// open if it needs that Response after wake.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Suspend;

/// Confirms that the suspend requested by [`Suspend`] has settled.
// design-basis:ganzir-suspend/suspend-by-request
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum SuspendDone {
    /// This Request started the suspend and can take responsibility for resuming it.
    ///
    /// Clear that responsibility if [`Resumed`] arrives before requesting a resume.
    Started,
    /// A suspend was already underway or settled when the Request was applied.
    AlreadySuspended,
}

/// Requests a resume and waits for the plugin to be running.
///
/// If the resume requires recovery, the Response follows [`Recovered`].
/// Stopping ends a waiting or newly received Request with
/// [`Canceled::Stopped`](ganzir::Canceled::Stopped). A caller may cancel
/// its wait and receive [`Canceled::Detached`](ganzir::Canceled::Detached).
/// The resume carries on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Resume;

/// Confirms that the plugin is running after a [`Resume`] Request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct ResumeDone;

/// Asks participants to stop starting work and begin settling the suspend.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Suspended;

/// Announces that a resume has started.
///
/// [`Recovered`] follows after any application preparation. Its
/// reason is [`RESUMED`](crate::RESUMED), unless the resume
/// [merges into a pending recovery](Recover). It then carries that
/// recovery's reason.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Resumed;

/// Confirms to the suspend plugin that delivery of [`Suspended`] has settled.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct SuspendConfirmed(pub(super) ());

/// Opens a hold for work that was in flight when [`Suspended`] arrived.
///
/// Send this Request directly from the handler of [`Suspended`]. The hold
/// remains open even when its groups are empty. Keep the returned RequestId
/// private and cancel it once the work is quiet, including on Stopping. The
/// provider ends an accepted hold with [`Canceled::Stopped`](ganzir::Canceled::Stopped).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SuspendHold {
    /// In-flight work to display while the hold is open.
    pub groups: Vec<SuspendGroup>,
}

/// Declines a hold Request that arrived outside the suspend delivery interval.
///
/// An accepted hold remains open until canceled or until Stopping.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct SuspendHoldEnded;

/// Replaces the groups of an open [`SuspendHold`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct UpdateSuspendHold {
    /// The session returned when the sender opened its hold.
    pub session: RequestId<SuspendHold>,
    /// The new groups, in the sender's chosen display order.
    pub groups: Vec<SuspendGroup>,
}

/// Reports whether a hold accepted the supplied groups.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum SuspendHoldUpdated {
    /// The hold is still open and stores the supplied groups.
    Updated,
    /// The named hold was already closed or never opened.
    Closed,
}

/// Reports the suspend phase and progress whenever the snapshot changes.
///
/// The plugin publishes its current state on Started if it has yet to send a
/// snapshot. Elapsed time is sampled from the time plugin while a suspend
/// waits. No snapshots are sent after Stopping.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub enum SuspendStatus {
    /// New work may start.
    Running,
    /// The confirmation or an open hold is still pending.
    Suspending {
        /// The groups currently reported by open holds.
        held: Vec<SuspendGroup>,
        /// The time since the suspend began, in milliseconds.
        elapsed_ms: u64,
        /// Whether the configured delay for a slow suspend has elapsed.
        slow: bool,
    },
    /// The confirmation has arrived and all holds have closed.
    Suspended,
    /// The resume has started and recovery is pending.
    Resuming,
}

/// Asks the application's optional preparation plugin to prepare for recovery.
///
/// If present, that plugin must handle this Fact and send [`RecoveryPrepared`]
/// after every preparation, including one that overlaps Stopping.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct PrepareRecovery;

/// Confirms that the application's optional preparation step has finished.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct RecoveryPrepared;

/// Describes one counted group of items in a participant's status.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub struct SuspendGroup {
    /// Display-ready item names in the participant's chosen order.
    pub items: Vec<String>,
    /// Text between a count of one and the item list, such as `file open`.
    pub singular: &'static str,
    /// Text between a count of two or more and the item list, such as `files open`.
    pub plural: &'static str,
    /// Complete text for an empty group, or `None` to omit the group.
    pub empty: Option<&'static str>,
}

/// Reports the wall clock, every [`CLOCK_TICK_MS`](crate::CLOCK_TICK_MS) from Started until the application exits, Stopping included.
///
/// A participant whose timer guards a wall-clock deadline checks it against
/// each tick: timers count only the time the host is awake, so whatever fell
/// due while the host slept runs within one tick of waking.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct ClockTick {
    /// The tick's time in milliseconds, as the time plugin reports it: since
    /// the Unix epoch under its Tokio adapter.
    pub now_ms: u64,
}

/// Names why a recovery started, for logs and tests.
///
/// The reason is open: the plugin's own triggers are the constants
/// [`HOST_SLEPT`](crate::HOST_SLEPT) and [`RESUMED`](crate::RESUMED), and an
/// application declares its own the same way. Nothing in the plugin branches
/// on it.
///
/// # Examples
///
/// ```
/// use ganzir_suspend::{HOST_SLEPT, messages::RecoveryReason};
///
/// const ASKED: RecoveryReason = RecoveryReason("asked");
/// assert_ne!(ASKED, HOST_SLEPT);
/// assert_eq!(HOST_SLEPT.name(), "host-slept");
/// ```
// design-basis:ganzir-suspend/recovery-triggers-and-step
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub struct RecoveryReason(
    /// The reason's name.
    pub &'static str,
);

impl RecoveryReason {
    /// Returns the reason's name.
    pub const fn name(self) -> &'static str {
        self.0
    }
}

/// Requests a recovery, answered with [`RecoverStarted`] once its [`Recovered`] is sent.
///
/// A Request made while a recovery is pending merges into it: one
/// [`Recovered`], carrying the first reason, answers every waiting Request.
///
/// A Request made while suspended still requests any application preparation
/// and sends [`Recovered`]. Participants that use
/// [`SuspendState::recover`] ignore a [`Recovered`] that arrives while they are
/// suspended, and recover on the resume's instead.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Recover {
    /// Why the application asks for recovery.
    pub reason: RecoveryReason,
}

/// Confirms that the [`Recovered`] a [`Recover`] Request asked for has been sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct RecoverStarted;

/// Tells participants to recover after any application preparation.
///
/// Sent once per recovery, merged recoveries included.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Recovered {
    /// Why recovery started: the first reason, when recoveries merged.
    pub reason: RecoveryReason,
    /// The latest [`ClockTick`]'s time when recovery started, or `None`
    /// before the first tick.
    pub now_ms: Option<u64>,
}

ganzir_macros::fact!(
    Suspended,
    Resumed,
    SuspendConfirmed,
    SuspendStatus,
    PrepareRecovery,
    RecoveryPrepared,
    ClockTick,
    Recovered
);
ganzir_macros::request!(
    Recover => RecoverStarted,
    Suspend => SuspendDone,
    Resume => ResumeDone,
    SuspendHold => SuspendHoldEnded,
    UpdateSuspendHold => SuspendHoldUpdated,
);

/// Tracks when a participant can start work during the suspend and resume cycle.
///
/// # Examples
///
/// ```
/// use ganzir_suspend::messages::SuspendState;
///
/// let mut state = SuspendState::default();
/// state = SuspendState::Suspended; // on Suspended
/// assert!(state.is_suspended());
/// assert!(!state.recover(), "a recovery with no resume changes nothing");
/// state.resume(); // on Resumed
/// assert!(state.is_suspended(), "work waits for recovery");
/// assert!(state.recover()); // on Recovered
/// assert!(!state.is_suspended());
/// ```
// design-basis:ganzir-suspend/suspend-waits-for-participants, design-basis:ganzir-suspend/resume-recovers-first
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum SuspendState {
    /// Work may start.
    #[default]
    Running,
    /// Work is suspended.
    Suspended,
    /// Work waits for [`Recovered`].
    Resuming,
}

impl SuspendState {
    /// Returns whether new work must wait.
    pub fn is_suspended(self) -> bool {
        self != Self::Running
    }

    /// Records [`Resumed`] while work is suspended.
    pub fn resume(&mut self) {
        if *self == Self::Suspended {
            *self = Self::Resuming;
        }
    }

    /// Applies [`Recovered`] unless work is still suspended.
    ///
    /// Returns whether the participant may recover and start work. While
    /// suspended it returns `false`: a recovery then is not the resume's, and
    /// the resume brings its own.
    pub fn recover(&mut self) -> bool {
        if *self == Self::Suspended {
            return false;
        }
        *self = Self::Running;
        true
    }
}
