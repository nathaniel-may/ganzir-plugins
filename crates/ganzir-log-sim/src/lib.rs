//! Capture deterministic log lines from the simulation runtime.
//!
//! Call [`install`] on the simulation thread and keep the returned
//! [`Installed`] alive during the run. Give each [`LogWitness`](ganzir_log::LogWitness)
//! a sink from [`Installed::capture`], then read the recording from
//! [`Capture::lines`]. Each sink and the default output have separate
//! clocks that start at zero and advance one millisecond per read,
//! independently of virtual time.
//!
//! # Examples
//!
//! ```
//! use ganzir_log::{Format, LogLevels};
//!
//! let logging = ganzir_log_sim::install(LogLevels::default(), Format::Text, None);
//! tracing::info!("ready");
//! assert!(logging.default_capture().lines().iter().any(|line| line.contains("ready")));
//! ```
#![forbid(unsafe_code)]
#![deny(dead_code)]
#![warn(missing_docs)]

use std::io::{self, Write};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use ganzir::Adapter;
use ganzir_ecosystem_sim::{Sim, SimCx};
use ganzir_log::{Format, LogLevels, LogLevelsApplied};
use ganzir_log_tokio::{LevelHandle, Logging};
use tracing::dispatcher::DefaultGuard;

/// The instance sink returned by [`Installed::capture`] and [`Installed::capture_with_file`].
pub use ganzir_log_tokio::LogSink;

/// Installs a subscriber on this thread and captures events outside an instance.
///
/// The returned handle keeps that subscriber installed until dropped. The
/// default capture uses `format`, the stdout threshold in `levels`, and an
/// optional byte limit for digesting long payload strings. Instance sinks
/// share the subscriber's live thresholds.
///
/// # Panics
///
/// Propagates a panic from a tracing subscriber's callsite registration
/// callback during subscriber creation or refresh.
pub fn install(levels: LogLevels, format: Format, digest_over: Option<usize>) -> Installed {
    let capture = Capture::default();
    let logging = Logging::with_outputs(
        levels,
        clock(),
        (format, capture.writer()),
        None,
        digest_over,
    );
    let guard = logging.set_default();
    Installed {
        _guard: guard,
        logging,
        capture,
    }
}

/// Keeps the current thread's capture subscriber installed until dropped.
///
/// Use [`Self::capture`] for an instance and [`Self::default_capture`] for
/// events outside an instance.
pub struct Installed {
    _guard: DefaultGuard,
    logging: Logging,
    capture: Capture,
}

impl Installed {
    /// Creates an instance sink and its in-memory stdout recording.
    ///
    /// Give the sink to a [`LogWitness`](ganzir_log::LogWitness) and retain the
    /// [`Capture`] to inspect the lines. When supplied, `digest_over` sets
    /// the maximum undigested size in bytes for payload strings.
    pub fn capture(&self, format: Format, digest_over: Option<usize>) -> (LogSink, Capture) {
        let capture = Capture::default();
        let sink =
            self.logging
                .sink_with_outputs(clock(), (format, capture.writer()), None, digest_over);
        (sink, capture)
    }

    /// Creates an instance sink followed by its stdout and file captures.
    ///
    /// Both destinations are in memory. Each uses its supplied format and
    /// its own live level threshold and digest history. The optional
    /// `digest_over` limit applies to both destinations.
    ///
    /// # Panics
    ///
    /// Adding the first file capture can refresh tracing's callsite cache
    /// and propagate a panic from a subscriber's registration callback.
    pub fn capture_with_file(
        &self,
        stdout_format: Format,
        file_format: Format,
        digest_over: Option<usize>,
    ) -> (LogSink, Capture, Capture) {
        let stdout = Capture::default();
        let file = Capture::default();
        let sink = self.logging.sink_with_outputs(
            clock(),
            (stdout_format, stdout.writer()),
            Some((file_format, file.writer())),
            digest_over,
        );
        (sink, stdout, file)
    }

    /// Borrows the capture for events emitted outside an instance.
    pub fn default_capture(&self) -> &Capture {
        &self.capture
    }
}

/// Applies live severity thresholds to a simulation subscriber and its captures.
///
/// Pass this adapter to [`ganzir_log::plugin`] to apply [`LogLevels`] Commands
/// during the simulation. Each update submits a [`LogLevelsApplied`] Outcome
/// at the current virtual time.
pub struct SimLog(LevelHandle);

impl SimLog {
    /// Connects the adapter to the installed subscriber and its captures.
    pub fn new(installed: &Installed) -> Self {
        Self(installed.logging.levels())
    }
}

impl Adapter for SimLog {
    type Ecosystem = Sim;
    type Command = LogLevels;
    type Outcome = LogLevelsApplied;

    /// Applies both thresholds, then submits [`LogLevelsApplied`] at the current virtual time.
    ///
    /// # Panics
    ///
    /// Propagates a panic from a tracing subscriber's callsite registration
    /// callback when a changed threshold triggers a cache refresh.
    fn execute(&mut self, levels: LogLevels, cx: &mut SimCx<LogLevelsApplied>) {
        self.0.set(levels);
        cx.submit_now(LogLevelsApplied);
    }
}

fn clock() -> impl Fn() -> u64 {
    let counter = AtomicU64::new(0);
    move || counter.fetch_add(1, Ordering::Relaxed)
}

/// Shares an in-memory record of one log destination.
///
/// Clone the handle to read the same recording from another owner. A
/// default-constructed capture starts empty.
#[derive(Clone, Default)]
pub struct Capture(Arc<Mutex<Vec<String>>>);

impl Capture {
    /// Copies the recording so far in write order, with newline terminators removed.
    pub fn lines(&self) -> Vec<String> {
        self.0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    fn writer(&self) -> Box<dyn Write + Send> {
        Box::new(CaptureWriter(self.clone()))
    }
}

struct CaptureWriter(Capture);

impl Write for CaptureWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let line = std::str::from_utf8(buf).map_err(io::Error::other)?;
        let line = line
            .strip_suffix('\n')
            .ok_or_else(|| io::Error::other("incomplete log line"))?;
        self.0
            .0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .push(line.to_owned());
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
