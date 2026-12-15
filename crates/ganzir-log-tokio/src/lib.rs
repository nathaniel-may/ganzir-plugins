//! Send Witness lines and tracing events to stdout and an optional file.
//!
//! Call [`install`] once from `main` to set the process-wide tracing
//! subscriber. Create a [`LogSink`] with [`Logging::sink`] for each instance
//! and give it to [`LogWitness::for_app`](ganzir_log::LogWitness::for_app).
//! The sink receives both its Witness records and its adapter events.
//! Events outside an instance go to the default outputs. Each destination
//! uses its own threshold, format and digest history.
//!
//! To change thresholds through the log plugin at runtime, give
//! [`TokioLog`] to [`ganzir_log::plugin`]. For a scoped subscriber with custom
//! writers, start with [`Logging::with_outputs`].
//!
//! # Examples
//!
//! ```
//! use ganzir_log::LogConfig;
//!
//! let config = LogConfig::default();
//! let logging = ganzir_log_tokio::install(&config)?;
//! let _sink = logging.sink(&config)?;
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
#![forbid(unsafe_code)]
#![deny(dead_code)]
#![warn(missing_docs)]

mod layer;
mod levels;
mod output;

use std::collections::{BTreeMap, HashMap};
use std::fs::OpenOptions;
use std::io::{self, Write};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use ganzir::Adapter;
use ganzir_ecosystem_tokio::{Tokio, TokioCx};
use ganzir_log::{
    Format, Head, Kind, Level, LogConfig, LogLevels, LogLevelsApplied, Payload, Sink,
};
use ganzir_run::InstanceId;
use tracing::dispatcher::{self, DefaultGuard, Dispatch, SetGlobalDefaultError};
use tracing_subscriber::{Registry, prelude::*};

use layer::{LogLayer, Registration, Routing};
use levels::lock_interest_cache;
use output::Output;

#[doc(inline)]
pub use levels::LevelHandle;

/// Pairs a line format with an owned writer for one output.
///
/// Pass a boxed [`Write`] implementation to supply a custom destination.
/// Writers run synchronously. Keep write callbacks from logging back into
/// the same output, where they would wait for the write already in progress.
pub type OutputWriter = (Format, Box<dyn Write + Send>);

/// Installs the process-wide tracing subscriber and configures its default outputs.
///
/// The initial thresholds come from `config`. The configured file is opened
/// for append and created if absent. The presence of `RUST_LOG` triggers
/// a startup warning, sent to stderr if both configured outputs filter it.
/// The subscriber stays installed for the life of the process.
///
/// # Errors
///
/// Returns [`InstallError::File`] if the configured file cannot be opened or
/// created, or [`InstallError::Subscriber`] if the process already has a
/// global subscriber. The file is opened before the subscriber is installed,
/// so it can be created even when installation fails.
///
/// # Panics
///
/// Propagates a panic from a tracing subscriber's callsite registration
/// callback during subscriber creation or refresh. A panic during refresh
/// can occur after the global subscriber is installed.
pub fn install(config: &LogConfig) -> Result<Logging, InstallError> {
    let levels = LevelHandle::new(config.levels(), config.file.is_some());
    let output = production_output(config, levels.clone()).map_err(InstallError::File)?;
    let logging = Logging::new(levels, output);
    dispatcher::set_global_default(logging.dispatch.clone()).map_err(InstallError::Subscriber)?;
    logging.routing.levels.refresh();
    if std::env::var_os("RUST_LOG").is_some() {
        const MESSAGE: &str = "RUST_LOG is ignored. Set [log] level and file-level.";
        let output = &logging.routing.default;
        if output.enabled(Level::Warn) {
            let head = Head::new(output.now_ms(), Level::Warn, Kind::Log);
            output.write(&head, &Payload::adapter_line(MESSAGE, BTreeMap::new()));
        } else {
            let _ = writeln!(io::stderr().lock(), "WARN {MESSAGE}");
        }
    }
    Ok(logging)
}

/// Distinguishes output setup failures from a conflicting global subscriber.
#[derive(Debug)]
pub enum InstallError {
    /// The configured file could not be opened.
    File(io::Error),
    /// The process already has a global subscriber.
    Subscriber(SetGlobalDefaultError),
}

impl std::fmt::Display for InstallError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::File(err) => write!(f, "could not open the log file: {err}"),
            Self::Subscriber(err) => write!(f, "could not install the log subscriber: {err}"),
        }
    }
}

impl std::error::Error for InstallError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::File(err) => Some(err),
            Self::Subscriber(err) => Some(err),
        }
    }
}

/// Creates instance sinks and controls the tracing subscriber that routes their events.
///
/// Create production logging with [`install`] or use [`Self::with_outputs`]
/// to supply a scoped subscriber's writers and clock.
pub struct Logging {
    dispatch: Dispatch,
    routing: Arc<Routing>,
}

impl Logging {
    fn new(levels: LevelHandle, default: Output) -> Self {
        let routing = Arc::new(Routing {
            default: Arc::new(default),
            instances: Mutex::new(HashMap::new()),
            levels,
        });
        let dispatch = {
            let _cache = lock_interest_cache();
            Dispatch::new(Registry::default().with(LogLayer {
                routing: Arc::clone(&routing),
            }))
        };
        Self { dispatch, routing }
    }

    /// Builds a scoped subscriber with custom writers for events outside an instance.
    ///
    /// The clock supplies Unix milliseconds. The writers receive complete
    /// newline-terminated records and use independent thresholds from
    /// `levels`. An optional `digest_over` sets the maximum undigested size
    /// in bytes for payload strings. The subscriber takes ownership of the
    /// writers. Install it on the current thread with [`Self::set_default`].
    ///
    /// # Examples
    ///
    /// ```
    /// use ganzir_log::{Format, LogLevels};
    /// use ganzir_log_tokio::Logging;
    ///
    /// let logging = Logging::with_outputs(
    ///     LogLevels::default(),
    ///     || 0,
    ///     (Format::Text, Box::new(std::io::sink())),
    ///     None,
    ///     None,
    /// );
    /// let _guard = logging.set_default();
    /// tracing::info!("handled by the scoped subscriber");
    /// ```
    ///
    /// # Panics
    ///
    /// Propagates a panic from a tracing subscriber's callsite registration
    /// callback during subscriber creation.
    pub fn with_outputs(
        levels: LogLevels,
        clock: impl Fn() -> u64 + Send + Sync + 'static,
        stdout: OutputWriter,
        file: Option<OutputWriter>,
        digest_over: Option<usize>,
    ) -> Self {
        let levels = LevelHandle::new(levels, file.is_some());
        let output = Output::new(clock, stdout, file, digest_over, levels.clone());
        let logging = Self::new(levels, output);
        logging.routing.levels.attach_scoped(&logging.dispatch);
        logging
    }

    /// Returns a handle that applies live levels to this subscriber and its sinks.
    pub fn levels(&self) -> LevelHandle {
        self.routing.levels.clone()
    }

    /// Sets the current thread's subscriber and returns a guard that restores the previous one.
    ///
    /// Keep the guard alive for the scope that emits tracing events.
    /// The thread-local default applies to events emitted on this thread.
    ///
    /// # Panics
    ///
    /// Propagates a panic from a tracing subscriber's callsite registration
    /// callback during refresh.
    pub fn set_default(&self) -> DefaultGuard {
        let guard = dispatcher::set_default(&self.dispatch);
        self.routing.levels.refresh();
        guard
    }

    /// Creates an instance sink using stdout and the configured optional file.
    ///
    /// The sink shares [`Self::levels`] with the subscriber. The config
    /// supplies its destinations, formats and digest limit. The file is
    /// opened for append and created if absent.
    ///
    /// # Errors
    ///
    /// Returns the underlying IO error if the configured file cannot be
    /// opened or created.
    ///
    /// # Panics
    ///
    /// Adding the first file destination can refresh tracing's callsite
    /// cache and propagate a panic from a subscriber's registration callback.
    pub fn sink(&self, config: &LogConfig) -> io::Result<LogSink> {
        production_output(config, self.levels()).map(|output| self.make_sink(output))
    }

    /// Creates an instance sink with a custom Unix-millisecond clock and writers.
    ///
    /// The sink takes ownership of the writers, shares the subscriber's
    /// thresholds and enables digesting for strings longer than `digest_over`
    /// bytes when a limit is supplied. See [`Self::with_outputs`] for the
    /// writer contract.
    ///
    /// # Panics
    ///
    /// Adding the first file destination can refresh tracing's callsite
    /// cache and propagate a panic from a subscriber's registration callback.
    pub fn sink_with_outputs(
        &self,
        clock: impl Fn() -> u64 + Send + Sync + 'static,
        stdout: OutputWriter,
        file: Option<OutputWriter>,
        digest_over: Option<usize>,
    ) -> LogSink {
        self.make_sink(Output::new(clock, stdout, file, digest_over, self.levels()))
    }

    fn make_sink(&self, output: Output) -> LogSink {
        if output.has_file {
            self.routing.levels.add_file();
        }
        LogSink {
            output: Arc::new(output),
            routing: Arc::clone(&self.routing),
            registration: None,
        }
    }
}

fn wall_time_ms() -> u64 {
    let elapsed = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX)
}

fn production_output(config: &LogConfig, levels: LevelHandle) -> io::Result<Output> {
    let stdout: OutputWriter = (config.stdout, Box::new(io::stdout()));
    let file: Option<OutputWriter> = if let Some(path) = &config.file {
        let file = OpenOptions::new().create(true).append(true).open(path)?;
        Some((config.file_format, Box::new(file)))
    } else {
        None
    };
    Ok(Output::new(
        wall_time_ms,
        stdout,
        file,
        config.digest_over,
        levels,
    ))
}

/// Applies live log thresholds to the subscriber and its destinations on Tokio.
///
/// Construct it from [`Logging`] and pass it to [`ganzir_log::plugin`].
/// Each [`LogLevels`] Command applies both thresholds before the adapter
/// reports [`LogLevelsApplied`].
pub struct TokioLog(LevelHandle);

impl TokioLog {
    /// Connects the adapter to the subscriber and its sinks.
    pub fn new(logging: &Logging) -> Self {
        Self(logging.levels())
    }
}

impl Adapter for TokioLog {
    type Ecosystem = Tokio;
    type Command = LogLevels;
    type Outcome = LogLevelsApplied;

    /// Applies the requested thresholds, then reports [`LogLevelsApplied`].
    ///
    /// # Panics
    ///
    /// See [`LevelHandle::set`] for panics during tracing's callsite refresh.
    fn execute(&mut self, levels: LogLevels, cx: &mut TokioCx<LogLevelsApplied>) {
        self.0.set(levels);
        cx.reporter().report(LogLevelsApplied);
    }
}

/// Writes a Witness's records and the tracing events routed to its instance.
///
/// A [`ganzir_log::LogWitness`] registers the sink for the instance at
/// startup. Registration for a given instance id replaces any previous
/// registration for that id in this subscriber. Dropping the sink removes
/// its own registration.
///
/// Output errors are handled inside the sink. When the outputs are released,
/// counted dropped lines are reported to stderr. A custom writer's panic
/// propagates to the caller and its callbacks must avoid logging into
/// the same output.
///
/// # Panics
///
/// Dropping the last sink with a file destination can refresh tracing's
/// callsite cache and propagate a panic from a subscriber's registration
/// callback.
pub struct LogSink {
    output: Arc<Output>,
    routing: Arc<Routing>,
    registration: Option<InstanceId>,
}

impl Sink for LogSink {
    /// Checks the subscriber-wide gate across stdout and any attached file destinations.
    ///
    /// The sink applies its own destination thresholds when writing.
    fn enabled(&self, level: Level) -> bool {
        self.routing.levels.enabled(level)
    }

    /// Reads the sink's configured clock.
    ///
    /// # Panics
    ///
    /// Propagates a panic from a custom clock.
    fn now_ms(&self) -> u64 {
        self.output.now_ms()
    }

    fn register(&mut self, instance: InstanceId, roster: &[(usize, &str)]) {
        self.deregister();
        let roster = roster
            .iter()
            .map(|&(id, name)| (id, name.to_owned()))
            .collect();
        let entry = Registration {
            roster,
            output: Arc::clone(&self.output),
        };
        self.routing
            .instances
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert(instance, Arc::new(entry));
        self.registration = Some(instance);
    }

    fn deregister(&mut self) {
        if let Some(id) = self.registration.take() {
            let mut table = self
                .routing
                .instances
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if table
                .get(&id)
                .is_some_and(|entry| Arc::ptr_eq(&entry.output, &self.output))
            {
                table.remove(&id);
            }
        }
    }

    /// Writes the record to each destination that admits its level.
    ///
    /// # Panics
    ///
    /// Propagates a panic from a custom writer.
    ///
    /// # Abort
    ///
    /// See [`ganzir_log::render`] for the nesting limit imposed by the call stack.
    fn write(&mut self, head: &Head<'_>, payload: &Payload) {
        self.output.write(head, payload);
    }
}

impl Drop for LogSink {
    fn drop(&mut self) {
        self.deregister();
        if self.output.has_file {
            self.routing.levels.remove_file();
        }
    }
}
