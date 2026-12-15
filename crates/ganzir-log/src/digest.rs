//! `digest-over`: long strings written as a short digest, each reported
//! once.

use alloc::collections::BTreeSet;
use alloc::string::String;
use alloc::vec::Vec;
use core::fmt::Write;

use sha2::{Digest, Sha256};

use crate::format::Format;
use crate::head::{Head, Kind, Level};
use crate::value::Name;
use crate::{json, scalar, text};

/// Tracks the byte limit for digesting payload strings and their first appearances.
///
/// In both formats, a string longer than [`Self::limit`] is written as
/// `sha:<first 8 hex digits of SHA-256>/<len>B`. Reuse the same history on
/// each call to [`render`](crate::render) for one output. Equal digests,
/// including collisions, produce a single first-appearance report.
/// Use `None` at the render call to disable digesting.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DigestOver {
    /// Strings longer than this many bytes are digested.
    pub limit: usize,
    /// Digests already encountered in this output.
    ///
    /// Remove a digest to collect its report again the next time it appears.
    pub seen: BTreeSet<String>,
}

impl DigestOver {
    /// Starts a fresh digest history for strings exceeding `limit` bytes.
    ///
    /// A zero limit digests every nonempty payload string.
    pub fn new(limit: usize) -> Self {
        Self {
            limit,
            seen: BTreeSet::new(),
        }
    }
}

/// Pairs a first-seen digest with the original string for [`report_line`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DigestReport {
    /// The rendered replacement in the form `sha:<8 hex>/<len>B`.
    pub digest: String,
    /// The full string.
    pub value: String,
}

/// The digest of `s`: `sha:<first 8 hex digits of its SHA-256>/<len>B`.
pub(crate) fn digest_of(s: &str) -> String {
    let hash = Sha256::digest(s.as_bytes());
    let mut out = String::with_capacity(24);
    out.push_str("sha:");
    for byte in hash.iter().take(4) {
        let _ = write!(out, "{byte:02x}");
    }
    let _ = write!(out, "/{}B", s.len());
    out
}

/// One render's view of the caller's [`DigestOver`].
pub(crate) struct Digests<'a> {
    over: Option<&'a mut DigestOver>,
    reports: &'a mut Vec<DigestReport>,
}

impl<'a> Digests<'a> {
    pub(crate) fn new(
        over: Option<&'a mut DigestOver>,
        reports: &'a mut Vec<DigestReport>,
    ) -> Self {
        Self { over, reports }
    }

    /// The digest to write in place of `s`, if `s` is over the limit,
    /// reporting it the first time it is seen.
    pub(crate) fn apply(&mut self, s: &str) -> Option<String> {
        let over = self.over.as_deref_mut()?;
        if s.len() <= over.limit {
            return None;
        }
        let digest = digest_of(s);
        if over.seen.insert(digest.clone()) {
            self.reports.push(DigestReport {
                digest: digest.clone(),
                value: s.into(),
            });
        }
        Some(digest)
    }
}

/// Renders an info record with the digest and its original value.
///
/// The record uses the triggering time, plugin and instance. It writes
/// the original string in the `value` field. The returned line has no
/// trailing newline.
///
/// # Examples
///
/// ```
/// use ganzir_log::{DigestReport, Format, Head, Kind, Level, report_line};
///
/// let head = Head::new(0, Level::Debug, Kind::Fact);
/// let report = DigestReport { digest: "sha:ba7816bf/3B".into(), value: "abc".into() };
/// let line = report_line(Format::Text, &head, &report);
/// assert!(line.ends_with("digest=sha:ba7816bf/3B value=abc"));
/// ```
pub fn report_line(format: Format, trigger: &Head<'_>, report: &DigestReport) -> String {
    let head = Head {
        plugin: trigger.plugin,
        instance: trigger.instance,
        ..Head::new(trigger.time_ms, Level::Info, Kind::Log)
    };
    let name = Name::Text("digest".into());
    match format {
        Format::Text => {
            let mut out = text::head(&head, &name, None);
            out.push_str(" digest=");
            // Bare only in its canonical shape; anything else a caller
            // built is quoted, so the line stays one line.
            if scalar::is_digest_shaped(&report.digest) {
                out.push_str(&report.digest);
            } else {
                scalar::json_str(&mut out, &report.digest);
            }
            out.push_str(" value=");
            scalar::text_str(&mut out, &report.value);
            out
        }
        Format::Json => {
            let mut out = json::head(&head, &name, None);
            out.push_str(",\"msg\":{\"digest\":");
            scalar::json_str(&mut out, &report.digest);
            out.push_str(",\"value\":");
            scalar::json_str(&mut out, &report.value);
            out.push_str("}}");
            out
        }
    }
}
