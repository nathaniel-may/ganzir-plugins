//! The head: what the runtime knows about a record, apart from its payload.

use ganzir_run::InstanceId;

/// Supplies a log record's timestamp, severity, routing and timing metadata.
///
/// Use [`Head::new`] and struct-update syntax to set the optional fields.
/// Text uses `-` for missing sequence, cause, plugin, or Request number
/// after any Request number inferred from the payload. Duration appears
/// in the tail when present, and the instance id appears in JSON. JSON
/// omits fields with no value.
///
/// # Examples
///
/// ```
/// use ganzir_log::{Head, Kind, Level};
///
/// let delivery = Head {
///     seq: Some(12),
///     cause: Some(10),
///     ..Head::new(42, Level::Debug, Kind::Fact)
/// };
/// assert_eq!(delivery.cause, Some(10));
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Head<'a> {
    /// Unix time in milliseconds, written as UTC with milliseconds.
    pub time_ms: u64,
    /// How severe the record is.
    pub level: Level,
    /// The delivery's [sequence number](ganzir::Envelope::seq).
    pub seq: Option<u64>,
    /// The `seq` of the Message being handled when this one was emitted,
    /// as [`Envelope::cause`](ganzir::Envelope::cause) says: for a Message
    /// the driver built, what caused it, such as the last tracked delivery
    /// for a confirmation.
    pub cause: Option<u64>,
    /// The plugin the record is about, or `None`, as for a Fact the kernel
    /// sent.
    pub plugin: Option<PluginRef<'a>>,
    /// What the record is.
    pub kind: Kind,
    /// The Request's number, from the route of a Request, Response, Cancel
    /// or Late answer. It wins over a `Reply` found in the payload.
    pub rid: Option<u64>,
    /// The `seq` of the Fact a confirmation confirms, from
    /// [`Route::Confirmation`](ganzir::Route::Confirmation). Written first
    /// in the tail, as `of=<seq>`, before `took` when a caller sets both.
    pub of: Option<u64>,
    /// How long the Request was open, in milliseconds, on a Response
    /// (a Cancellation included). Written in the tail as `took=<n>ms`:
    /// first, or right after `of` when a caller sets both.
    pub took_ms: Option<u64>,
    /// The instance the record comes from. JSON carries it; a text line
    /// does not.
    pub instance: Option<InstanceId>,
}

impl Head<'_> {
    /// Creates a head with the supplied time, level, and kind.
    ///
    /// Every optional field starts unset.
    pub fn new(time_ms: u64, level: Level, kind: Kind) -> Self {
        Self {
            time_ms,
            level,
            seq: None,
            cause: None,
            plugin: None,
            kind,
            rid: None,
            of: None,
            took_ms: None,
            instance: None,
        }
    }
}

/// Identifies a plugin in a record or roster by its position and name.
///
/// The position distinguishes plugins with the same name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PluginRef<'a> {
    /// The plugin's position, counting from zero.
    pub order: usize,
    /// The plugin's name.
    pub name: &'a str,
}

/// Orders log severities from most verbose to most severe.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    /// Written `T` in text and `trace` in JSON.
    Trace,
    /// Written `D` in text and `debug` in JSON.
    Debug,
    /// Written `I` in text and `info` in JSON.
    Info,
    /// Written `W` in text and `warn` in JSON.
    Warn,
    /// Written `E` in text and `error` in JSON.
    Error,
}

impl Level {
    /// Returns the severity initial used in the text head.
    pub fn letter(self) -> char {
        match self {
            Level::Trace => 'T',
            Level::Debug => 'D',
            Level::Info => 'I',
            Level::Warn => 'W',
            Level::Error => 'E',
        }
    }

    /// Returns the lowercase severity used in JSON.
    pub fn word(self) -> &'static str {
        match self {
            Level::Trace => "trace",
            Level::Debug => "debug",
            Level::Info => "info",
            Level::Warn => "warn",
            Level::Error => "error",
        }
    }
}

/// Classifies a record by its Message route, Command or log origin.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// A Request. Glyph `→`.
    Request,
    /// A Response, or a Cancellation, which arrives on the Response route.
    /// Glyph `←`.
    Response,
    /// A requester's Cancel. Glyph `⊘` (U+2298).
    Cancel,
    /// A Late answer. Glyph `⇠` (U+21E0).
    Late,
    /// A Command, from logic to its adapter. Glyph `↓`.
    Command,
    /// An Outcome, from an adapter back to its logic. Glyph `↑`.
    Outcome,
    /// A Fact. Glyph `•`.
    Fact,
    /// A confirmation, which a plugin named with
    /// [`Out::send_then`](ganzir::Out::send_then). Glyph `✓` (U+2713).
    Confirmation,
    /// An adapter line, or one of the log's own lines. Glyph `¶`.
    Log,
}

impl Kind {
    /// Returns the glyph used for this kind of record in the text head.
    pub fn glyph(self) -> char {
        match self {
            Kind::Request => '\u{2192}',
            Kind::Response => '\u{2190}',
            Kind::Cancel => '\u{2298}',
            Kind::Late => '\u{21E0}',
            Kind::Command => '\u{2193}',
            Kind::Outcome => '\u{2191}',
            Kind::Fact => '\u{2022}',
            Kind::Confirmation => '\u{2713}',
            Kind::Log => '\u{00B6}',
        }
    }

    /// Returns the lowercase record kind used in JSON.
    pub fn word(self) -> &'static str {
        match self {
            Kind::Request => "request",
            Kind::Response => "response",
            Kind::Cancel => "cancel",
            Kind::Late => "late",
            Kind::Command => "command",
            Kind::Outcome => "outcome",
            Kind::Fact => "fact",
            Kind::Confirmation => "confirmation",
            Kind::Log => "log",
        }
    }
}
