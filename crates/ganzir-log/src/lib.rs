//! Record a Ganzir instance's Messages, Commands, and adapter events.
//!
//! To log an application, construct a [`LogWitness`] with [`LogWitness::for_app`]
//! and pass it to the runtime. Use a sink from the log crate for your
//! Ecosystem to collect the Witness records and adapter events.
//! To render a record directly, build a [`Head`] and a [`Payload`] and
//! pass them to [`render`] with the selected [`Format`].
//!
//! In `[log]`, `level` sets the stdout threshold (default `info`) and
//! `file-level` sets the file threshold (default `debug`). Error, warn and
//! info cover operation. Debug adds detail for finding the root cause of a bug,
//! including every Message and Command at its assigned level. Trace is reserved
//! for developer optimization detail and is unavailable in config.
//!
//! With the config plugin, [`Log`] applies changes to the two levels through
//! its adapter. Edits to `file`, `stdout`, `file-format` and `digest-over`
//! take effect on restart.
//!
//! A record is a [`Head`] plus a [`Payload`]. The head holds what the
//! runtime knows about a delivery: the time, the level, `seq`, `cause`, the
//! plugin, the [`Kind`], the RID, `of`, `took` and the instance id. The payload is
//! the Message, Command or adapter line itself, built from any
//! [`serde::Serialize`] value with [`Payload::from_serialize`], or from an
//! adapter line's text and fields with [`Payload::adapter_line`].
//! Reuse a [`DigestOver`] for each output whose long values you want to
//! digest. Rendering uses the supplied timestamp and performs no IO.
//!
//! # Examples
//!
//! ```
//! use ganzir_log::{Format, Head, Kind, Level, Payload, PluginRef, render};
//!
//! #[derive(serde::Serialize)]
//! enum When {
//!     After(u64),
//! }
//! #[derive(serde::Serialize)]
//! struct TimerRequested {
//!     when: When,
//! }
//! #[derive(serde::Serialize)]
//! enum Msg {
//!     TimerRequested(TimerRequested),
//! }
//!
//! let payload = Payload::from_serialize(&Msg::TimerRequested(TimerRequested {
//!     when: When::After(60_000),
//! }))?;
//! let head = Head {
//!     seq: Some(85),
//!     cause: Some(84),
//!     plugin: Some(PluginRef { order: 3, name: "demo" }),
//!     rid: Some(22),
//!     ..Head::new(1_795_327_837_882, Level::Debug, Kind::Request)
//! };
//! let text = render(Format::Text, &head, &payload, None);
//! assert_eq!(
//!     text.line,
//!     "2026-11-22T06:10:37.882Z D #85 84 3:demo → TimerRequested r22 when.After=60000",
//! );
//! let json = render(Format::Json, &head, &payload, None);
//! assert_eq!(
//!     json.line,
//!     r#"{"ts":"2026-11-22T06:10:37.882Z","level":"debug","seq":85,"cause":84,"plugin":"3:demo","kind":"request","name":"TimerRequested","rid":22,"msg":{"when":{"After":60000}}}"#,
//! );
//! # Ok::<(), ganzir_log::Error>(())
//! ```

// design-basis:ganzir-log/log-format

#![no_std]
#![forbid(unsafe_code)]
#![deny(dead_code)]
#![warn(missing_docs)]

extern crate alloc;

mod config;
mod digest;
mod format;
mod head;
mod json;
mod live;
mod scalar;
mod ser;
mod startup;
mod text;
mod time;
mod value;
mod witness;

pub use config::{LogConfig, LogLevel, LogLevels};
pub use digest::{DigestOver, DigestReport, report_line};
pub use format::{Format, format_from_args};
pub use head::{Head, Kind, Level, PluginRef};
pub use live::{Log, LogLevelsApplied, plugin};
pub use startup::{LOG_FORMAT, roster_line, run_line};
pub use time::format_time;
pub use value::{Error, Name, Payload, Value};
pub use witness::{AllCommandsSerialize, LogWitness, Sink};

use alloc::string::String;
use alloc::vec::Vec;

/// A formatted record and the first appearances of its digested values.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rendered {
    /// The line, with no trailing newline. A text line is always one line,
    /// and a JSON line is one object.
    pub line: String,
    /// First appearances in traversal order, already added to [`DigestOver::seen`].
    ///
    /// Use [`report_line`] to write each original value at info. Without a
    /// digest history this list is empty.
    pub reports: Vec<DigestReport>,
}

/// Renders a record as one text or JSON line and collects any new digests.
///
/// Pass the same mutable [`DigestOver`] on successive calls for one output.
/// Long payload strings are replaced with their digests, and each new digest
/// is added to [`DigestOver::seen`] and returned in [`Rendered::reports`].
/// Startup records from the Witness are exempt from digesting.
/// Use [`Payload::from_serialize`] to build a payload from a serializable value.
///
/// # Examples
///
/// ```
/// use std::collections::BTreeMap;
///
/// use ganzir_log::{DigestOver, Format, Head, Kind, Level, Payload, Value, render};
///
/// let head = Head::new(0, Level::Info, Kind::Log);
/// let fields = BTreeMap::from([("host".into(), Value::Str("example.org".into()))]);
/// let payload = Payload::adapter_line("connected", fields);
/// let mut history = DigestOver::new(8);
/// let first = render(Format::Text, &head, &payload, Some(&mut history));
/// assert_eq!(first.reports[0].value, "example.org");
/// assert!(render(Format::Text, &head, &payload, Some(&mut history)).reports.is_empty());
/// ```
///
/// # Abort
///
/// Sufficiently deep payload nesting can exhaust the thread's stack.
pub fn render(
    format: Format,
    head: &Head<'_>,
    payload: &Payload,
    digest: Option<&mut DigestOver>,
) -> Rendered {
    if let Some(line) = payload.startup_line(format, head) {
        return Rendered {
            line,
            reports: Vec::new(),
        };
    }
    let mut reports = Vec::new();
    let mut digests = digest::Digests::new(digest, &mut reports);
    let line = match format {
        Format::Text => text::line(head, payload, &mut digests),
        Format::Json => json::line(head, payload, &mut digests),
    };
    Rendered { line, reports }
}
