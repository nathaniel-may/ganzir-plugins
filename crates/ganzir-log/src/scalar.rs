//! How a string, a key and a float are written.

use alloc::string::String;
use core::fmt::Write;

/// Rule 5's bare set: `[A-Za-z0-9_.:/@+-]+`.
pub(crate) fn is_bare(s: &str) -> bool {
    !s.is_empty()
        && s.bytes().all(|b| {
            b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b':' | b'/' | b'@' | b'+' | b'-')
        })
}

/// Whether a bare `s` would read as another value: a number, `true`,
/// `false`, `-`, `NaN`, `inf`, `-inf`, or a digest.
pub(crate) fn reads_as_other(s: &str) -> bool {
    matches!(s, "true" | "false" | "-") || s.parse::<f64>().is_ok() || is_digest_shaped(s)
}

/// `sha:<8 hex>/<n>B`.
pub(crate) fn is_digest_shaped(s: &str) -> bool {
    let Some(rest) = s.strip_prefix("sha:") else {
        return false;
    };
    let Some((hex, len)) = rest.split_once('/') else {
        return false;
    };
    let Some(digits) = len.strip_suffix('B') else {
        return false;
    };
    hex.len() == 8
        && hex.bytes().all(|b| b.is_ascii_hexdigit())
        && !digits.is_empty()
        && digits.bytes().all(|b| b.is_ascii_digit())
}

/// Writes `s` as a JSON string.
pub(crate) fn json_str(out: &mut String, s: &str) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if u32::from(c) < 0x20 || c == '\u{7f}' || c == '\u{2028}' || c == '\u{2029}' => {
                let _ = write!(out, "\\u{:04x}", u32::from(c));
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

/// Writes a string value in text: bare by rule 5 unless it reads as another
/// value, and JSON-quoted otherwise.
pub(crate) fn text_str(out: &mut String, s: &str) {
    if is_bare(s) && !reads_as_other(s) {
        out.push_str(s);
    } else {
        json_str(out, s);
    }
}

/// Writes a string path segment: bare by rule 5 without `.`, which
/// separates segments, unless it reads as an integer, `true` or `false`,
/// which a bare segment would be taken for; JSON-quoted otherwise.
pub(crate) fn segment(out: &mut String, s: &str) {
    let reads_as_key =
        matches!(s, "true" | "false") || s.parse::<i128>().is_ok() || s.parse::<u128>().is_ok();
    if is_bare(s) && !s.contains('.') && !reads_as_key {
        out.push_str(s);
    } else {
        json_str(out, s);
    }
}

/// Writes a plugin as `<order>:<name>`, the name JSON-quoted when it isn't
/// bare by rule 5.
pub(crate) fn plugin(out: &mut String, order: usize, name: &str) {
    let _ = write!(out, "{order}:");
    if is_bare(name) {
        out.push_str(name);
    } else {
        json_str(out, name);
    }
}

/// Writes a plugin as JSON's `plugin` string holds it: `<order>:<name>` with
/// the raw name. The caller JSON-quotes the result once. The order is the
/// digits before the first `:`, so no inner quoting is needed.
pub(crate) fn plugin_json(out: &mut String, order: usize, name: &str) {
    let _ = write!(out, "{order}:{name}");
}

/// The text form of a non-finite float, or `None` for a finite one.
fn non_finite(nan: bool, infinite: bool, negative: bool) -> Option<&'static str> {
    match (nan, infinite, negative) {
        (true, _, _) => Some("NaN"),
        (false, true, false) => Some("inf"),
        (false, true, true) => Some("-inf"),
        (false, false, _) => None,
    }
}

/// Writes a float in its shortest round-trip decimal form (`Display`, which
/// never uses an exponent), with `.0` added to an integral value so it
/// never reads as an integer. Non-finite values are `NaN`, `inf` and `-inf`,
/// quoted when `json` is set.
pub(crate) fn float(out: &mut String, x: Float, json: bool) {
    let special = match x {
        Float::F32(x) => non_finite(x.is_nan(), x.is_infinite(), x.is_sign_negative()),
        Float::F64(x) => non_finite(x.is_nan(), x.is_infinite(), x.is_sign_negative()),
    };
    match (special, json) {
        (Some(s), true) => json_str(out, s),
        (Some(s), false) => out.push_str(s),
        (None, _) => {
            let start = out.len();
            let _ = match x {
                Float::F32(x) => write!(out, "{x}"),
                Float::F64(x) => write!(out, "{x}"),
            };
            // `Display` writes `1.0` as `1`; keep it a float, so it never
            // reads as an integer.
            if !out.get(start..).is_some_and(|digits| digits.contains('.')) {
                out.push_str(".0");
            }
        }
    }
}

/// Either width of float.
#[derive(Clone, Copy)]
pub(crate) enum Float {
    F32(f32),
    F64(f64),
}
