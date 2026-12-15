//! Resolves ordinary config values from command output.
// design-basis:ganzir-config/secrets-from-commands

use std::fmt;
use std::io;
use std::str::FromStr;

use ganzir_configurable::Derived;

use crate::run::{RunFailure, run};

/// Identifies which command failed and how resolution failed.
///
/// A failed command's error holds its command and its exit status, never
/// its stdout or stderr: run the command by hand to see what it printed.
/// A parse failure holds the command and the parser's own error, which is
/// whatever the parser chose to say; this crate never adds the output to
/// it.
#[derive(Debug)]
pub struct DeriveError<E> {
    /// The original command text, which may be displayed when reporting the error.
    pub command: String,
    /// What went wrong.
    pub failure: DeriveFailure<E>,
}

/// Distinguishes command failures, invalid UTF-8 and parser errors.
#[derive(Debug)]
#[non_exhaustive]
pub enum DeriveFailure<E> {
    /// Running or waiting for `sh` failed with an I/O error.
    Spawn(io::Error),
    /// The command exited with a non-zero status, or was ended by a signal
    /// (`code` is `None`). Its stdout and stderr are dropped unread.
    Exit {
        /// The exit code, or `None` if a signal ended it.
        code: Option<i32>,
    },
    /// The command succeeded, but its output is not UTF-8.
    NotUtf8,
    /// The parser refused the output, with this error.
    Parse(E),
}

impl<E: fmt::Display> fmt::Display for DeriveError<E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let command = &self.command;
        match &self.failure {
            DeriveFailure::Spawn(error) => {
                write!(f, "derived value `{command}`: could not run `sh`: {error}")
            }
            DeriveFailure::Exit { code } => {
                write!(f, "derived value `{command}` ")?;
                match code {
                    Some(code) => write!(f, "exited with status {code}")?,
                    None => write!(f, "was ended by a signal")?,
                }
                write!(
                    f,
                    "; its output isn't kept: run the command by hand to see why"
                )
            }
            DeriveFailure::NotUtf8 => {
                write!(
                    f,
                    "derived value `{command}` printed output that is not UTF-8"
                )
            }
            DeriveFailure::Parse(error) => {
                write!(
                    f,
                    "derived value `{command}` printed a value that could not be read: {error}"
                )
            }
        }
    }
}

impl<E: fmt::Display + fmt::Debug> std::error::Error for DeriveError<E> {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match &self.failure {
            DeriveFailure::Spawn(error) => Some(error),
            _ => None,
        }
    }
}

/// Resolves a [`Derived<T>`] from the output of its configured command.
///
/// Call it once, at startup, where the value is used: typically when `main`
/// builds the Adapter that takes it. Loading and reloading leave the reference unresolved.
///
/// # Examples
///
/// ```
/// use ganzir_config::{Derived, ResolveDerived};
///
/// let port = Derived::<u16>::new("echo 8080");
/// assert_eq!(port.resolve()?, 8080);
/// # Ok::<(), ganzir_config::DeriveError<std::num::ParseIntError>>(())
/// ```
pub trait ResolveDerived<T> {
    /// Runs the command and parses its output using [`FromStr`].
    ///
    /// The command has the same input and output handling as
    /// [`resolve_with`](Self::resolve_with).
    ///
    /// # Errors
    ///
    /// Returns the failures described by [`resolve_with`](Self::resolve_with).
    /// [`DeriveFailure::Parse`] carries the error from [`FromStr::from_str`].
    ///
    /// # Panics
    ///
    /// Propagates a panic from [`FromStr::from_str`].
    fn resolve(&self) -> Result<T, DeriveError<T::Err>>
    where
        T: FromStr,
        T::Err: fmt::Display;

    /// Runs the command and gives its output to the supplied parser.
    ///
    /// Waits for `sh -c` to finish, discards stdin and stderr, and passes
    /// UTF-8 stdout to `parse` after trimming one trailing LF or CRLF.
    ///
    /// Use it for a value with no [`FromStr`], or one the command prints in
    /// its own form.
    ///
    /// # Examples
    ///
    /// Read a list with one item per line.
    ///
    /// ```
    /// use ganzir_config::{Derived, ResolveDerived};
    ///
    /// let hosts = Derived::<Vec<String>>::new("printf 'a.example\\nb.example\\n'");
    /// let hosts = hosts.resolve_with(|out| {
    ///     Ok::<_, std::convert::Infallible>(out.lines().map(String::from).collect())
    /// })?;
    /// assert_eq!(hosts, ["a.example", "b.example"]);
    /// # Ok::<(), ganzir_config::DeriveError<std::convert::Infallible>>(())
    /// ```
    ///
    /// An enum over a finite set of strings, whose error names the accepted
    /// ones rather than repeating what it was given:
    ///
    /// ```
    /// use ganzir_config::{Derived, DeriveFailure, ResolveDerived};
    ///
    /// #[derive(Debug, PartialEq)]
    /// enum Tier {
    ///     Free,
    ///     Pro,
    /// }
    /// fn tier(out: &str) -> Result<Tier, &'static str> {
    ///     match out {
    ///         "free" => Ok(Tier::Free),
    ///         "pro" => Ok(Tier::Pro),
    ///         _ => Err("expected `free` or `pro`"),
    ///     }
    /// }
    ///
    /// assert_eq!(Derived::<Tier>::new("echo pro").resolve_with(tier)?, Tier::Pro);
    ///
    /// let result = Derived::<Tier>::new("echo gold").resolve_with(tier);
    /// assert!(matches!(result, Err(error) if matches!(error.failure,
    ///     DeriveFailure::Parse("expected `free` or `pro`"))));
    /// # Ok::<(), ganzir_config::DeriveError<&'static str>>(())
    /// ```
    ///
    /// # Errors
    ///
    /// The [`DeriveError::failure`] distinguishes a process launch or
    /// wait failure ([`DeriveFailure::Spawn`]), an unsuccessful exit
    /// ([`DeriveFailure::Exit`]), invalid UTF-8 ([`DeriveFailure::NotUtf8`])
    /// and a parser error ([`DeriveFailure::Parse`]). The parser's error
    /// can contain stdout. Stderr is omitted.
    ///
    /// # Panics
    ///
    /// Propagates a panic from `parse`.
    fn resolve_with<E, F>(&self, parse: F) -> Result<T, DeriveError<E>>
    where
        E: fmt::Display,
        F: FnOnce(&str) -> Result<T, E>;
}

impl<T> ResolveDerived<T> for Derived<T> {
    fn resolve(&self) -> Result<T, DeriveError<T::Err>>
    where
        T: FromStr,
        T::Err: fmt::Display,
    {
        self.resolve_with(T::from_str)
    }

    fn resolve_with<E, F>(&self, parse: F) -> Result<T, DeriveError<E>>
    where
        E: fmt::Display,
        F: FnOnce(&str) -> Result<T, E>,
    {
        let failed = |failure| DeriveError {
            command: self.command().to_owned(),
            failure,
        };
        run(self.command(), parse)
            .map_err(|failure| {
                failed(match failure {
                    RunFailure::Spawn(e) => DeriveFailure::Spawn(e),
                    RunFailure::Exit { code } => DeriveFailure::Exit { code },
                    RunFailure::NotUtf8 => DeriveFailure::NotUtf8,
                })
            })?
            .map_err(|e| failed(DeriveFailure::Parse(e)))
    }
}
