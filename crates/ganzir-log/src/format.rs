//! Which of the two outputs a line is rendered in.

/// Selects text for terminal output or JSON for structured log consumers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Format {
    /// The text line: a fixed head and a `key=value` tail. The default
    /// for stdout.
    #[default]
    Text,
    /// One JSON object per line. The default for a file.
    Json,
}

/// Returns a [`Format::Json`] override if any argument exactly matches `--json`.
///
/// Pass `std::env::args()` directly or pass a borrowed iterator with `&mut`.
/// The scan stops at the first match. Apply the returned override to
/// [`LogConfig::stdout`](crate::LogConfig::stdout), or keep the configured
/// format when it returns `None`. Use `std::env::args_os()` and handle
/// non-Unicode values separately when the application accepts them.
///
/// # Examples
///
/// ```
/// use ganzir_log::{Format, format_from_args};
///
/// assert_eq!(format_from_args(["app", "--json"]), Some(Format::Json));
/// assert_eq!(format_from_args(["app"]), None);
/// ```
///
/// # Panics
///
/// Propagates panics from the supplied iterator or its argument conversions.
/// For example, iterating `std::env::args()` panics on non-Unicode arguments.
pub fn format_from_args<I>(args: I) -> Option<Format>
where
    I: IntoIterator,
    I::Item: AsRef<str>,
{
    args.into_iter()
        .any(|arg| arg.as_ref() == "--json")
        .then_some(Format::Json)
}
