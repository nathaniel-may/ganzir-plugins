#![allow(
    dead_code,
    reason = "the renderer and integration tests use different entry points"
)]

/// What a line must never contain, apart from payload-supplied strings.
const FORBIDDEN: &[&str] = &[
    "Some(",
    "None",
    "::",
    "{ ",
    " }",
    // Rust type names from the payloads, which no rule writes.
    "Msg",
    "TimeCommand",
    "TimeOutcome",
    "When",
    "Instant",
    "Reply",
    "Option",
    "Result",
    "Vec",
    "String",
    "BTreeMap",
    "Nested",
    "Wrapper",
    "Shape",
    "Label",
];

/// The first forbidden pattern in `line` once every supplied string is
/// removed from it, if any.
pub(crate) fn violation(line: &str, supplied: &[String]) -> Option<&'static str> {
    let mut line = line.to_owned();
    let mut supplied = supplied.to_vec();
    // Longest first, so a string that contains another is removed whole.
    supplied.sort_by_key(|s| std::cmp::Reverse(s.len()));
    for s in &supplied {
        let quoted = serde_json_like_quote(s);
        line = line.replace(&quoted, "\u{0}");
        if !s.is_empty() {
            line = line.replace(s.as_str(), "\u{0}");
        }
    }
    FORBIDDEN.iter().copied().find(|bad| line.contains(bad))
}

/// The crate's JSON quoting, re-derived here so the test doesn't trust it.
fn serde_json_like_quote(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if u32::from(c) < 0x20 || c == '\u{7f}' || c == '\u{2028}' || c == '\u{2029}' => {
                out.push_str(&format!("\\u{:04x}", u32::from(c)));
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Checks the fixed log syntax, ignoring text inside JSON quotes.
pub(crate) fn violation_outside_quoted_strings(line: &str) -> Option<&'static str> {
    let mut outside = String::new();
    let mut quoted = false;
    let mut escaped = false;
    for c in line.chars() {
        match (quoted, escaped, c) {
            (true, true, _) => escaped = false,
            (true, false, '\\') => escaped = true,
            (_, false, '"') => {
                quoted = !quoted;
                outside.push('"');
            }
            (false, _, _) => outside.push(c),
            (true, false, _) => {}
        }
    }
    FORBIDDEN.iter().copied().find(|bad| outside.contains(bad))
}
