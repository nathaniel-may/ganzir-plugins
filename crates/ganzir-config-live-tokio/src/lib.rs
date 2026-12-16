//! Reloads config on filesystem events and periodic reads in a Tokio runtime.
//!
//! Give [`FileWatcher::new`] the startup file's path and its assembled
//! revision, then pair it with [`file_plugin`](ganzir_config_live::file_plugin).
//! When the plugin starts watching, the Adapter registers a filesystem
//! watch and starts a thread to read the file. The thread re-reads the path
//! every 30 seconds by default, including after a watch registration failure.
//! Register [`FileWatcherSection`] to let operators change `poll-interval` or
//! set it to `"none"` at startup.
//!
//! # Examples
//!
//! Register the restart-only settings under a name chosen by the application,
//! bind the startup snapshot to a path, and pair the watcher with the plugin.
//!
//! ```
//! use ganzir_config::{Document, typed::{TypedLoader, restart_only}};
//! use ganzir_config_live::file_plugin;
//! use ganzir_config_live_tokio::{FileWatcher, FileWatcherSection};
//! use ganzir_ecosystem_tokio::Tokio;
//!
//! let registration = restart_only::<FileWatcherSection, ()>("config-watch");
//! let document = Document::parse(Some("[config-watch]\npoll-interval = \"10 seconds\""))?;
//! let startup = TypedLoader::<Tokio, _>::new(registration)?.start_document(document)?;
//! let (interval, file) = startup.assemble(|snapshot| {
//!     Ok::<_, core::convert::Infallible>(snapshot.sections().config.poll_interval())
//! })?;
//! let _plugin = file_plugin(FileWatcher::with_poll_interval("app.toml", file, interval)?);
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
#![forbid(unsafe_code)]
#![warn(missing_docs)]
#![deny(dead_code)]

use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Weak, mpsc};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use ganzir::Adapter;
use ganzir_config::typed::{BoundFile, Routes};
use ganzir_config::{Document, LoadError, TimeLimit};
use ganzir_config_live::{ConfigCommand, ConfigWatchFailure, FileOutcome};
use ganzir_ecosystem_tokio::{Reporter, Tokio, TokioCx};
use notify::event::{ModifyKind, RenameMode};
use notify::{EventKind, RecommendedWatcher, RecursiveMode, Watcher};

mod config;

use config::PollInterval;
#[doc(inline)]
pub use config::{FileWatcherConfig, FileWatcherSection, InvalidPollInterval};

/// The quiet period before a reload after an event or a changed periodic read.
///
/// This lets writes from one save settle before the new config is applied.
pub const SETTLE: Duration = Duration::from_millis(100);

/// Watches one config file for every registration bound at startup.
///
/// On the first [`ConfigCommand::Watch`], registers a watch on the
/// parent directory so it can observe file replacement as well as writes.
/// It reloads once to pick up changes since startup and again after each
/// burst of relevant events settles for [`SETTLE`]. It also re-reads the
/// configured path periodically and reloads when the read changes and settles.
/// A periodic read of a missing file keeps the current values and reports
/// no revision. When the file returns, changed contents reload after settling.
/// The first reload and reloads prompted by filesystem events or lost-event
/// notices treat a missing file as an empty document. A rejected revision
/// reports a typed [`FileOutcome`].
///
/// The Adapter logs watch and reload thread failures, and the plugin publishes
/// [`ConfigWatchDegraded`](ganzir_config_live::ConfigWatchDegraded) for the first
/// one and for a later failure that ends reloading. Periodic reads continue
/// after a watch failure when polling is enabled.
/// An edit that the watch misses can apply on the next read after settling.
/// With polling disabled, later edits may need an instance restart. A moved or
/// removed watched directory counts as a watch error when the backend reports
/// it. A reload panic ends the thread after reporting the failure during
/// unwinding. [`ConfigCommand::Unwatch`] cancels the wait for the next read.
///
/// # Abort
///
/// With `panic = "abort"`, a reload panic aborts the process before the
/// Adapter can report the failure.
pub struct FileWatcher<R: Routes> {
    directory: DirectoryWatch,
    file: Option<BoundFile<Tokio, R>>,
    poll_interval: PollInterval,
}

impl<R: Routes> FileWatcher<R> {
    /// Binds the startup file and enables periodic reads every 30 seconds.
    ///
    /// This constructor performs no I/O.
    ///
    /// # Examples
    ///
    /// Pass the application's config path and its assembled startup revision.
    ///
    /// ```
    /// use std::path::Path;
    /// use ganzir_config_live_tokio::FileWatcher;
    /// # use ganzir_config::{config_section, typed::{TypedLoader, restart_only}};
    /// # use ganzir_ecosystem_tokio::Tokio;
    /// # struct Settings;
    /// # config_section! { plugin Settings; restart struct Startup {} }
    /// # let startup = TypedLoader::<Tokio, _>::new(restart_only::<Settings, ()>("settings"))?
    /// #     .start(None)?;
    /// # let ((), file) = startup.assemble(|_| Ok::<_, core::convert::Infallible>(()))?;
    ///
    /// let path = Path::new("app.toml");
    /// let _watcher = FileWatcher::new(path, file);
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    ///
    /// # Panics
    ///
    /// Propagates a panic from converting `path` into a [`PathBuf`].
    pub fn new(path: impl Into<PathBuf>, file: BoundFile<Tokio, R>) -> Self {
        Self::bind(path.into(), file, PollInterval::DEFAULT)
    }

    /// Binds the startup file and sets the interval between periodic reads.
    ///
    /// Pass [`TimeLimit::None`] to rely on filesystem events. This constructor
    /// performs no I/O. The application's main can load the value with
    /// [`FileWatcherSection`] and [`FileWatcherConfig::poll_interval`].
    ///
    /// # Errors
    ///
    /// Returns [`InvalidPollInterval`] for a zero duration.
    ///
    /// # Panics
    ///
    /// Propagates a panic from converting `path` into a [`PathBuf`].
    pub fn with_poll_interval(
        path: impl Into<PathBuf>,
        file: BoundFile<Tokio, R>,
        poll_interval: TimeLimit,
    ) -> Result<Self, InvalidPollInterval> {
        let interval = PollInterval::new(poll_interval)?;
        Ok(Self::bind(path.into(), file, interval))
    }

    fn bind(path: PathBuf, file: BoundFile<Tokio, R>, poll_interval: PollInterval) -> Self {
        Self {
            directory: DirectoryWatch::new(path),
            file: Some(file),
            poll_interval,
        }
    }
}

impl<R> Adapter for FileWatcher<R>
where
    R: Routes + Send + 'static,
    R::Snapshot: Send + 'static,
    R::Update: Clone + std::fmt::Debug + Eq + Send + 'static,
{
    type Ecosystem = Tokio;
    type Command = ConfigCommand;
    type Outcome = FileOutcome<R::Update>;
    /// Starts or stops the filesystem watch and periodic reads.
    fn execute(&mut self, cmd: ConfigCommand, cx: &mut TokioCx<Self::Outcome>) {
        match cmd {
            ConfigCommand::Watch => self.start(cx, register_watch, |work| {
                thread::Builder::new().spawn(work)
            }),
            ConfigCommand::Unwatch => self.directory.stop(),
        }
    }
}

type WatchEvent = Box<dyn FnMut(notify::Result<notify::Event>) + Send>;
type ReloadWork = Box<dyn FnOnce() + Send>;

impl<R> FileWatcher<R>
where
    R: Routes + Send + 'static,
    R::Snapshot: Send + 'static,
    R::Update: Clone + std::fmt::Debug + Eq + Send + 'static,
{
    fn start(
        &mut self,
        cx: &TokioCx<FileOutcome<R::Update>>,
        register: impl FnOnce(&Path, WatchEvent) -> notify::Result<RecommendedWatcher>,
        spawn: impl FnOnce(ReloadWork) -> io::Result<JoinHandle<()>>,
    ) {
        let Some(mut file) = self.file.take() else {
            return;
        };
        let reporter = cx.reporter();
        let reload_reporter = reporter.clone();
        let interval = self.poll_interval.duration();
        self.directory.start(
            register,
            reporter,
            interval.is_some(),
            move |path, rx, active| {
                spawn(Box::new(move || {
                    let _panic = ReportReloadPanic(&reload_reporter);
                    reload_on_change(
                        rx,
                        interval,
                        || FileRead::at(&path),
                        |read| {
                            if active.strong_count() != 0 {
                                let revision = file.reload(read.document(&path));
                                if active.strong_count() != 0 {
                                    reload_reporter.report(FileOutcome::Revision(revision));
                                }
                            }
                        },
                    );
                }))
            },
        );
    }
}

struct ReportReloadPanic<'a, U>(&'a Reporter<FileOutcome<U>>);

impl<U> Drop for ReportReloadPanic<'_, U> {
    fn drop(&mut self) {
        if thread::panicking() {
            tracing::error!(
                "the config reload thread panicked; restart the application to reload edits"
            );
            self.0.report(FileOutcome::WatchFailed {
                reason: ConfigWatchFailure::ReloadPanicked,
            });
        }
    }
}

fn register_watch(path: &Path, event: WatchEvent) -> notify::Result<RecommendedWatcher> {
    let mut watcher = notify::recommended_watcher(event)?;
    watcher.watch(path, RecursiveMode::NonRecursive)?;
    Ok(watcher)
}

struct DirectoryWatch {
    path: PathBuf,
    signal: Option<Arc<mpsc::Sender<()>>>,
    watcher: Option<RecommendedWatcher>,
}

impl DirectoryWatch {
    fn new(path: PathBuf) -> Self {
        Self {
            path,
            signal: None,
            watcher: None,
        }
    }

    fn start<U: 'static>(
        &mut self,
        register: impl FnOnce(&Path, WatchEvent) -> notify::Result<RecommendedWatcher>,
        reporter: Reporter<FileOutcome<U>>,
        polling: bool,
        spawn: impl FnOnce(
            PathBuf,
            mpsc::Receiver<()>,
            Weak<mpsc::Sender<()>>,
        ) -> io::Result<JoinHandle<()>>,
    ) {
        // The reload thread groups events and reads the file off the runtime's workers.
        let (tx, rx) = mpsc::channel();
        let signal = Arc::new(tx);
        let watch_signal = Arc::downgrade(&signal);
        let path = self.path.clone();
        let watch_reporter = reporter.clone();
        let watched = std::path::absolute(directory(&self.path))
            .map_err(notify::Error::io)
            .and_then(|directory| {
                let watched_directory = directory.clone();
                let canonical_directory = directory.canonicalize().ok();
                register(
                    &directory,
                    Box::new(move |event| {
                        let Some(tx) = watch_signal.upgrade() else {
                            return;
                        };
                        match event {
                            Ok(event)
                                if !event.need_rescan()
                                    && lost_directory(
                                        &event,
                                        &watched_directory,
                                        canonical_directory.as_deref(),
                                    ) =>
                            {
                                tracing::error!(
                                    path = %watched_directory.display(),
                                    "the config directory was moved or removed"
                                );
                            }
                            Ok(event) => {
                                if event.need_rescan() || concerns(&event, &path) {
                                    let _ = tx.send(());
                                }
                                return;
                            }
                            Err(e) => {
                                tracing::error!(error = %e, "watching the config file failed");
                            }
                        }
                        watch_reporter.report(FileOutcome::WatchFailed {
                            reason: ConfigWatchFailure::WatchError,
                        });
                    }),
                )
            });
        let watcher = match watched {
            Ok(watcher) => Some(watcher),
            Err(error) => {
                if polling {
                    tracing::warn!(
                        path = %self.path.display(),
                        error = %error,
                        "cannot watch the config file; starting periodic reads"
                    );
                } else {
                    self.warn_start_failure("watch the config file", error);
                }
                if !polling {
                    reporter.report(FileOutcome::WatchFailed {
                        reason: ConfigWatchFailure::WatchStartFailed,
                    });
                    return;
                }
                None
            }
        };
        let watch_failed = watcher.is_none();
        match spawn(self.path.clone(), rx, Arc::downgrade(&signal)) {
            Ok(_) => {
                self.signal = Some(signal);
                self.watcher = watcher;
            }
            Err(error) => {
                self.warn_start_failure("start the reload thread", error);
                reporter.report(FileOutcome::WatchFailed {
                    reason: ConfigWatchFailure::ReloadThreadStartFailed,
                });
            }
        }
        if watch_failed {
            reporter.report(FileOutcome::WatchFailed {
                reason: ConfigWatchFailure::WatchStartFailed,
            });
        }
    }

    fn warn_start_failure(&self, action: &str, error: impl std::fmt::Display) {
        tracing::warn!(
            path = %self.path.display(),
            error = %error,
            "live config is off: cannot {action}; restart the application to try again"
        );
    }

    fn stop(&mut self) {
        self.signal = None;
        self.watcher = None;
    }
}

struct FileRead(Result<Option<String>, io::Error>);

impl FileRead {
    fn at(path: &Path) -> Self {
        Self(match std::fs::read_to_string(path) {
            Ok(text) => Ok(Some(text)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error),
        })
    }

    fn is_missing(&self) -> bool {
        matches!(self.0, Ok(None))
    }

    fn same_as(&self, other: &Self) -> bool {
        match (&self.0, &other.0) {
            (Ok(left), Ok(right)) => left == right,
            (Err(left), Err(right)) => {
                left.kind() == right.kind() && left.raw_os_error() == right.raw_os_error()
            }
            _ => false,
        }
    }

    fn document(&self, path: &Path) -> Result<Document, LoadError> {
        match &self.0 {
            Ok(text) => Document::parse(text.as_deref()),
            Err(error) => Err(LoadError::Read {
                path: path.to_owned(),
                error: match error.raw_os_error() {
                    Some(code) => io::Error::from_raw_os_error(code),
                    None => io::Error::new(error.kind(), error.to_string()),
                },
            }),
        }
    }
}

// design-basis:ganzir-config/live-config-contract
fn reload_on_change(
    rx: mpsc::Receiver<()>,
    interval: Option<Duration>,
    mut read_file: impl FnMut() -> FileRead,
    mut reload: impl FnMut(&FileRead),
) {
    use mpsc::RecvTimeoutError::{Disconnected, Timeout};

    // Open the configured path even if the watcher still sees an old directory.
    let next_poll = || interval.and_then(|delay| Instant::now().checked_add(delay));
    let mut last = read_file();
    reload(&last);
    let mut poll_at = next_poll();
    let mut quiet_at = None;
    let mut candidate = None;
    loop {
        let now = Instant::now();
        if poll_at.is_some_and(|when| when <= now) {
            let read = read_file();
            if read.is_missing() || read.same_as(&last) {
                candidate = None;
                poll_at = next_poll();
            } else if candidate
                .as_ref()
                .is_some_and(|before| read.same_as(before))
            {
                reload(&read);
                last = read;
                candidate = None;
                poll_at = next_poll();
                quiet_at = None;
            } else {
                // Confirm changing contents across SETTLE, even if a stale
                // watch keeps sending events for a different directory.
                candidate = Some(read);
                poll_at = Some(Instant::now() + SETTLE);
            }
            continue;
        }

        let event_deadline = quiet_at.filter(|_| candidate.is_none());
        let deadline = poll_at.into_iter().chain(event_deadline).min();
        let signal = match deadline {
            Some(deadline) => rx.recv_timeout(deadline.saturating_duration_since(Instant::now())),
            None => rx.recv().map_err(|_| Disconnected),
        };
        match signal {
            Ok(()) => quiet_at = Some(Instant::now() + SETTLE),
            Err(Timeout) if deadline == event_deadline => {
                let read = read_file();
                reload(&read);
                last = read;
                quiet_at = None;
            }
            Err(Timeout) => {}
            Err(Disconnected) => return,
        }
    }
}

/// The directory holding `path`: `.` for a bare file name.
fn directory(path: &Path) -> &Path {
    match path.parent() {
        Some(dir) if !dir.as_os_str().is_empty() => dir,
        _ => Path::new("."),
    }
}

// Some backends announce loss of the directory watch as a filesystem event.
fn lost_directory(event: &notify::Event, directory: &Path, canonical: Option<&Path>) -> bool {
    let is_directory = |path: &PathBuf| path == directory || canonical == Some(path.as_path());
    match event.kind {
        EventKind::Remove(_) => event.paths.iter().any(is_directory),
        EventKind::Modify(ModifyKind::Name(
            RenameMode::From | RenameMode::Both | RenameMode::Any,
        )) => event.paths.first().is_some_and(is_directory),
        _ => false,
    }
}

/// Whether `event` may have changed the file at `path`: its contents, or
/// whether it exists. Access alone changes nothing.
fn concerns(event: &notify::Event, path: &Path) -> bool {
    !matches!(event.kind, EventKind::Access(_))
        && event
            .paths
            .iter()
            .any(|p| p.file_name() == path.file_name())
}

#[cfg(test)]
mod tests;
