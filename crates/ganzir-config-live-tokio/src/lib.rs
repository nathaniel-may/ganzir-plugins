//! Reloads the application's config when the watched file changes in a Tokio runtime.
//!
//! Give [`FileWatcher::new`] the startup file's path and its assembled
//! revision, then pair it with [`file_plugin`](ganzir_config_live::file_plugin).
//! When the plugin starts watching, the Adapter registers a filesystem
//! watch and starts a thread to read the file.
//!
//! # Examples
//!
//! Bind a file path to the startup snapshot and pair the watcher with the live-config plugin.
//! The watcher starts on [`ConfigCommand::Watch`].
//!
//! ```
//! use ganzir_config::{Document, config_section, typed::{TypedLoader, restart_only}};
//! use ganzir_config_live::file_plugin;
//! use ganzir_config_live_tokio::FileWatcher;
//! use ganzir_ecosystem_tokio::Tokio;
//!
//! # struct Settings;
//! # config_section! { plugin Settings; restart struct Startup {} }
//! let registration = restart_only::<Settings, ()>("settings");
//! let document = Document::parse(Some("[settings]"))?;
//! let startup = TypedLoader::<Tokio, _>::new(registration)?.start_document(document)?;
//! let ((), file) = startup.assemble(|_| Ok::<_, core::convert::Infallible>(()))?;
//! let _plugin = file_plugin(FileWatcher::new("app.toml", file));
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
#![forbid(unsafe_code)]
#![warn(missing_docs)]
#![deny(dead_code)]

use std::io;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::thread::{self, JoinHandle};
use std::time::Duration;

use ganzir::Adapter;
use ganzir_config::Document;
use ganzir_config::typed::{BoundFile, Routes};
use ganzir_config_live::{ConfigCommand, ConfigWatchFailure, FileOutcome};
use ganzir_ecosystem_tokio::{Reporter, Tokio, TokioCx};
use notify::event::{ModifyKind, RenameMode};
use notify::{EventKind, RecommendedWatcher, RecursiveMode, Watcher};

/// The quiet period after relevant filesystem events before a reload.
///
/// This groups bursts of events from one save into a single read.
pub const SETTLE: Duration = Duration::from_millis(100);

/// Watches one config file for every registration bound at startup.
///
/// On the first [`ConfigCommand::Watch`], registers a watch on the
/// parent directory so it can observe file replacement as well as writes.
/// It reloads once to pick up changes since startup and again after each
/// burst of relevant events settles for [`SETTLE`]. A reload that
/// rejects the file reports a typed [`FileOutcome`].
///
/// The Adapter logs watch and reload thread failures, and the plugin publishes
/// [`ConfigWatchDegraded`](ganzir_config_live::ConfigWatchDegraded) for the first
/// one. Tell operators that later edits may need an instance restart. A watch
/// error can be followed by successful reloads. A notification that the watched
/// directory moved or was removed counts as a watch error. A reload panic
/// ends the reload thread after reporting the failure during unwinding.
/// [`ConfigCommand::Unwatch`] stops watching.
///
/// # Abort
///
/// With `panic = "abort"`, a reload panic aborts the process before the
/// Adapter can report the failure.
pub struct FileWatcher<R: Routes> {
    directory: DirectoryWatch,
    file: Option<BoundFile<Tokio, R>>,
}

impl<R: Routes> FileWatcher<R> {
    /// Binds the startup file's `path` to its assembled revision without opening it.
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
        Self {
            directory: DirectoryWatch::new(path.into()),
            file: Some(file),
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
    /// Starts or stops the filesystem watch and reports revisions and failures.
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
        self.directory.start(register, reporter, move |path, rx| {
            spawn(Box::new(move || {
                let _panic = ReportReloadPanic(&reload_reporter);
                reload_on_change(rx, || {
                    reload_reporter.report(FileOutcome::Revision(
                        file.reload(Document::read(Some(&path))),
                    ));
                });
            }))
        });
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
    watcher: Option<RecommendedWatcher>,
}

impl DirectoryWatch {
    fn new(path: PathBuf) -> Self {
        Self {
            path,
            watcher: None,
        }
    }

    fn start<U: 'static>(
        &mut self,
        register: impl FnOnce(&Path, WatchEvent) -> notify::Result<RecommendedWatcher>,
        reporter: Reporter<FileOutcome<U>>,
        spawn: impl FnOnce(PathBuf, mpsc::Receiver<()>) -> io::Result<JoinHandle<()>>,
    ) {
        // The reload thread groups events and reads the file off the runtime's workers.
        let (tx, rx) = mpsc::channel();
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
        let reason = match watched {
            Ok(watcher) => match spawn(self.path.clone(), rx) {
                Ok(_) => {
                    self.watcher = Some(watcher);
                    return;
                }
                Err(error) => {
                    self.warn_start_failure("start the reload thread", error);
                    ConfigWatchFailure::ReloadThreadStartFailed
                }
            },
            Err(error) => {
                self.warn_start_failure("watch the config file", error);
                ConfigWatchFailure::WatchStartFailed
            }
        };
        reporter.report(FileOutcome::WatchFailed { reason });
    }

    fn warn_start_failure(&self, action: &str, error: impl std::fmt::Display) {
        tracing::warn!(
            path = %self.path.display(),
            error = %error,
            "live config is off: cannot {action}; restart the application to try again"
        );
    }

    fn stop(&mut self) {
        self.watcher = None;
    }
}

fn reload_on_change(rx: mpsc::Receiver<()>, mut reload: impl FnMut()) {
    // Pick up edits made since startup before waiting for further changes.
    reload();
    while rx.recv().is_ok() {
        // A save can emit several events and leave a partial file between
        // writes. Wait for a quiet period before reading.
        loop {
            match rx.recv_timeout(SETTLE) {
                Ok(()) => {}
                Err(mpsc::RecvTimeoutError::Timeout) => break,
                Err(mpsc::RecvTimeoutError::Disconnected) => return,
            }
        }
        reload();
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
