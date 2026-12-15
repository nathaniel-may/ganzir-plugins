//! Resolves secret command references where their values are needed.
// design-basis:ganzir-config/secrets-from-commands

use std::fmt;
use std::io;

use ganzir_configurable::SecretRef;

use crate::run::{RunFailure, run};

/// Defines how a [`Secret`] clears its wrapped value on drop.
///
/// Overwrite the value's owned buffer, including spare capacity, before
/// releasing it. The supplied implementations perform a best-effort wipe
/// and leave the value empty.
///
/// # Examples
///
/// ```
/// use ganzir_config::Wipe;
///
/// let mut bytes = vec![1_u8, 2, 3];
/// bytes.wipe();
/// assert!(bytes.is_empty());
/// ```
pub trait Wipe {
    /// Overwrites the value with zeros and leaves it empty.
    fn wipe(&mut self);
}

impl Wipe for Vec<u8> {
    fn wipe(&mut self) {
        // Growing within the capacity never reallocates, so this writes
        // zeros over every byte the buffer owns, spare ones included.
        self.resize(self.capacity(), 0);
        self.fill(0);
        // Keeps the writes: the buffer is freed right after, and without
        // this the compiler may drop them as dead.
        std::hint::black_box(&mut *self);
        self.clear();
    }
}

impl Wipe for String {
    fn wipe(&mut self) {
        let mut bytes = std::mem::take(self).into_bytes();
        bytes.wipe();
    }
}

impl Wipe for Box<str> {
    fn wipe(&mut self) {
        let mut bytes = String::from(std::mem::take(self)).into_bytes();
        bytes.wipe();
    }
}

/// Wraps a secret with redacted Debug output and a best-effort wipe on drop.
///
/// Resolve a [`SecretRef`] with [`ResolveSecret::resolve`] where the Adapter
/// needs it. Debug includes the original command when present, so keep
/// sensitive literals out of the command. Use [`expose_secret`](Self::expose_secret)
/// to borrow the value. Dropping the wrapper calls [`Wipe::wipe`] on the
/// wrapped value. Copies created by the caller are outside that wipe.
///
/// # Examples
///
/// ```
/// use ganzir_config::Secret;
///
/// let token = Secret::new(String::from("ghp_fake"));
/// assert_eq!(token.expose_secret(), "ghp_fake");
/// assert_eq!(format!("{token:?}"), "Secret(<redacted>)");
/// ```
// design-basis:code-in-the-process-is-trusted
pub struct Secret<T: Wipe> {
    value: T,
    /// The command that printed it, when it was resolved from a reference.
    reference: Option<String>,
}

impl<T: Wipe> Secret<T> {
    /// Wraps a value that came from somewhere other than a secret reference,
    /// such as a fake one in a test. It has no reference.
    pub fn new(value: T) -> Self {
        Self {
            value,
            reference: None,
        }
    }

    /// Borrows the unredacted secret for the caller that needs it.
    pub fn expose_secret(&self) -> &T {
        &self.value
    }

    /// Returns the recorded command, or `None` for [`Secret::new`].
    ///
    /// This is the original text, so the caller must keep sensitive literals
    /// out of the command when creating the reference.
    pub fn reference(&self) -> Option<&str> {
        self.reference.as_deref()
    }
}

impl<T: Wipe> Drop for Secret<T> {
    /// Wipes the wrapped value before release.
    ///
    /// # Panics
    ///
    /// Propagates a panic from the value's [`Wipe`] implementation.
    fn drop(&mut self) {
        self.value.wipe();
    }
}

impl<T: Wipe> fmt::Debug for Secret<T> {
    /// A redaction, and the reference if there is one: never the value.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.reference {
            None => f.write_str("Secret(<redacted>)"),
            Some(reference) => write!(f, "Secret(<redacted> from `{reference}`)"),
        }
    }
}

/// Reports which command failed to resolve a secret and why.
///
/// Display and Debug may show the command text. Store sensitive literals
/// in the referenced source. The error omits stdout, stderr and errors
/// returned by the secret's value parser.
#[derive(Debug)]
pub struct ResolveError {
    /// The original command text, which may be displayed when reporting the error.
    pub command: String,
    /// What went wrong.
    pub failure: ResolveFailure,
}

/// What went wrong resolving a secret reference.
#[derive(Debug)]
#[non_exhaustive]
pub enum ResolveFailure {
    /// Running or waiting for `sh` failed with an I/O error.
    Spawn(io::Error),
    /// The command exited with a non-zero status, or was ended by a signal
    /// (`code` is `None`). Its stdout and stderr are dropped unread: a
    /// secret provider's diagnostics may hold the secret.
    Exit {
        /// The exit code, or `None` if a signal ended it.
        code: Option<i32>,
    },
    /// The command succeeded, but its output is not UTF-8.
    NotUtf8,
    /// The output is not a valid value of the secret's type. The type's own
    /// error is dropped, since it may repeat the value.
    Invalid {
        /// The secret's type.
        type_name: &'static str,
    },
}

impl fmt::Display for ResolveError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let command = &self.command;
        match &self.failure {
            ResolveFailure::Spawn(error) => {
                write!(f, "secret `{command}`: could not run `sh`: {error}")
            }
            ResolveFailure::Exit { code } => {
                write!(f, "secret `{command}` ")?;
                match code {
                    Some(code) => write!(f, "exited with status {code}")?,
                    None => write!(f, "was ended by a signal")?,
                }
                write!(
                    f,
                    "; its output isn't kept, since it may hold the secret: \
                     run the command by hand to see why"
                )
            }
            ResolveFailure::NotUtf8 => {
                write!(f, "secret `{command}` printed output that is not UTF-8")
            }
            ResolveFailure::Invalid { type_name } => write!(
                f,
                "secret `{command}` printed a value that is not a valid `{type_name}`"
            ),
        }
    }
}

impl std::error::Error for ResolveError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match &self.failure {
            ResolveFailure::Spawn(error) => Some(error),
            _ => None,
        }
    }
}

/// Runs a secret reference's command when the Adapter needs the value.
///
/// # Examples
///
/// ```
/// use ganzir_config::{ResolveSecret, SecretRef};
///
/// let token = SecretRef::new("printf '%s' demo-token");
/// let secret = token.resolve::<String>()?;
/// assert_eq!(secret.expose_secret(), "demo-token");
/// # Ok::<(), ganzir_config::ResolveError>(())
/// ```
pub trait ResolveSecret {
    /// Runs the command through `sh -c` and wraps the parsed value.
    ///
    /// Waits for the command to finish and converts its UTF-8 stdout to
    /// `T` after trimming one trailing LF or CRLF. Stdin and stderr are
    /// discarded. The conversion borrows the decoded stdout. The resolver
    /// wipes its own stdout buffer on a best-effort basis before freeing it.
    ///
    /// Call it once, at startup, where the secret is used: typically when
    /// `main` builds the adapter that takes it. A reload never calls it.
    ///
    /// # Errors
    ///
    /// The [`ResolveError::failure`] distinguishes a process launch or
    /// wait failure ([`ResolveFailure::Spawn`]), an unsuccessful exit
    /// ([`ResolveFailure::Exit`]), invalid UTF-8 ([`ResolveFailure::NotUtf8`])
    /// and a conversion error ([`ResolveFailure::Invalid`]). The error
    /// omits process output and the conversion's original error.
    ///
    /// # Panics
    ///
    /// Propagates a panic from `T`'s conversion.
    fn resolve<T: for<'a> TryFrom<&'a str> + Wipe>(&self) -> Result<Secret<T>, ResolveError>;
}

impl ResolveSecret for SecretRef {
    fn resolve<T: for<'a> TryFrom<&'a str> + Wipe>(&self) -> Result<Secret<T>, ResolveError> {
        let failed = |failure| ResolveError {
            command: self.command().to_owned(),
            failure,
        };
        // The type's error is dropped here, since it may repeat the value.
        let value = run(self.command(), |text| T::try_from(text).ok())
            .map_err(|failure| {
                failed(match failure {
                    RunFailure::Spawn(e) => ResolveFailure::Spawn(e),
                    RunFailure::Exit { code } => ResolveFailure::Exit { code },
                    RunFailure::NotUtf8 => ResolveFailure::NotUtf8,
                })
            })?
            .ok_or_else(|| {
                failed(ResolveFailure::Invalid {
                    type_name: std::any::type_name::<T>(),
                })
            })?;
        Ok(Secret {
            value,
            reference: Some(self.command().to_owned()),
        })
    }
}
