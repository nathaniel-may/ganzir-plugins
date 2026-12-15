//! Shares live output levels and coordinates tracing callsite interest.
//!
//! The layer's gate uses the most verbose level across stdout and any
//! attached file output. After a level change, the handle publishes both
//! thresholds before rebuilding tracing's process-wide interest cache.
//! The lock serializes updates with their rebuilds.
//!
//! Tracing can finish registering a callsite after a concurrent rebuild and
//! overwrite the interest that rebuild cached. For an adjustable level,
//! registration outside a serialized rebuild returns `Interest::sometimes()`
//! so tracing checks the current gate in `enabled`. A serialized rebuild
//! can cache an enable or skip until the next update.

use std::cell::Cell;
use std::sync::atomic::{AtomicU8, AtomicUsize, Ordering::SeqCst};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};

use ganzir_log::{Level, LogLevel, LogLevels};
use tracing::dispatcher::{self, Dispatch, WeakDispatch};

// Threshold and destination changes rebuild a process-wide cache. Serialize
// our rebuilds so a slower update cannot overwrite newer cached interest.
static REBUILD: Mutex<()> = Mutex::new(());

pub(crate) fn lock_interest_cache() -> MutexGuard<'static, ()> {
    REBUILD
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

thread_local! {
    // Only a serialized rebuild may cache a decision that can change. An
    // ordinary registration can publish its result after a rebuild completes.
    static REBUILDING: Cell<bool> = const { Cell::new(false) };
}

pub(crate) fn rebuilding_interest() -> bool {
    REBUILDING.get()
}

struct RebuildInterest;

impl Drop for RebuildInterest {
    fn drop(&mut self) {
        REBUILDING.set(false);
    }
}

/// Updates shared severity thresholds for a subscriber and all its sinks.
///
/// Obtain a handle with [`Logging::levels`](crate::Logging::levels).
/// Clones update the same thresholds.
#[derive(Clone)]
pub struct LevelHandle(Arc<Levels>);

struct Levels {
    // A single store publishes both thresholds to all outputs.
    thresholds: AtomicU8,
    files: AtomicUsize,
    scoped: OnceLock<WeakDispatch>,
}

impl LevelHandle {
    pub(crate) fn new(levels: LogLevels, has_file: bool) -> Self {
        Self(Arc::new(Levels {
            thresholds: AtomicU8::new(encode(levels)),
            files: AtomicUsize::new(usize::from(has_file)),
            scoped: OnceLock::new(),
        }))
    }

    pub(crate) fn attach_scoped(&self, dispatch: &Dispatch) {
        let _ = self.0.scoped.set(dispatch.downgrade());
    }

    /// Updates the shared stdout and file thresholds together.
    ///
    /// An update that changes either threshold refreshes tracing's
    /// process-wide callsite cache while the subscriber is live.
    ///
    /// # Panics
    ///
    /// A tracing subscriber's callsite registration callback can panic
    /// during the cache refresh, after the new thresholds take effect.
    pub fn set(&self, levels: LogLevels) {
        let thresholds = encode(levels);
        self.rebuild_if(|| self.0.thresholds.swap(thresholds, SeqCst) != thresholds);
    }

    pub(crate) fn refresh(&self) {
        self.rebuild_if(|| true);
    }

    pub(crate) fn enabled(&self, level: Level) -> bool {
        let levels = self.current();
        level >= Level::from(levels.level)
            || (self.0.files.load(SeqCst) != 0 && level >= Level::from(levels.file_level))
    }

    pub(crate) fn current(&self) -> LogLevels {
        let thresholds = self.0.thresholds.load(SeqCst);
        LogLevels {
            level: decode(thresholds & 0b11),
            file_level: decode(thresholds >> 2),
        }
    }

    pub(crate) fn add_file(&self) {
        self.rebuild_if(|| self.0.files.fetch_add(1, SeqCst) == 0);
    }

    pub(crate) fn remove_file(&self) {
        self.rebuild_if(|| self.0.files.fetch_sub(1, SeqCst) == 1);
    }

    fn rebuild_if(&self, changed: impl FnOnce() -> bool) {
        let _guard = lock_interest_cache();
        if !changed() {
            return;
        }
        // When only one subscriber exists, tracing rebuilds against the
        // current dispatcher. Select the scoped subscriber even if its
        // handle is being updated or its sink dropped on another thread.
        let _scoped = if let Some(scoped) = self.0.scoped.get() {
            let Some(dispatch) = scoped.upgrade() else {
                return;
            };
            Some(dispatcher::set_default(&dispatch))
        } else {
            None
        };
        REBUILDING.set(true);
        let _interest = RebuildInterest;
        tracing_core::callsite::rebuild_interest_cache();
    }
}

fn encode(levels: LogLevels) -> u8 {
    fn threshold(level: LogLevel) -> u8 {
        match level {
            LogLevel::Error => 0,
            LogLevel::Warn => 1,
            LogLevel::Info => 2,
            LogLevel::Debug => 3,
        }
    }
    threshold(levels.level) | (threshold(levels.file_level) << 2)
}

fn decode(value: u8) -> LogLevel {
    match value {
        0 => LogLevel::Error,
        1 => LogLevel::Warn,
        2 => LogLevel::Info,
        _ => LogLevel::Debug,
    }
}
