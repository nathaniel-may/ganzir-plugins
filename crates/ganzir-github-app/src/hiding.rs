//! What the library keeps out of the text it reports: the credentials it
//! knows by their exact text, and whatever the application's rules hide.

use std::collections::BTreeSet;
use std::fmt::{self, Write as _};
use std::ops::{Deref, Range};

use serde_json::Value;

/// What replaces a credential, or a text that held one.
pub(crate) const HIDDEN: &str = "<redacted>";

/// A true value that prints only what may be shown of it.
///
/// The library's errors and findings hold one wherever an application's
/// [hiding rule](crate::AppAuth::with_hiding_rule) can change what is printed.
/// `Display` and `Debug` give what the rule left. Code that acts on the value
/// gets the true one: it dereferences to it, and [`Hidden::into_inner`] returns
/// it. Two compare as their true values do.
///
/// Printing the true value itself, such as `*repo`, shows all of it.
///
/// # Examples
///
/// ```
/// use ganzir_github_app::{Hidden, MintError, Repository};
///
/// let repo = Repository { owner: "acme".into(), name: "shop".into() };
/// let error = MintError::NotInstalled {
///     repo: Hidden::new(repo.clone(), |text| text.replace("acme", "a customer")),
/// };
/// assert_eq!(error.to_string(), "the GitHub App isn't installed on a customer/shop");
/// let MintError::NotInstalled { repo: found } = error else { unreachable!() };
/// assert_eq!(*found, repo);
/// ```
// design-basis:plugins-hide-what-they-are-told, design-basis:a-false-answer
#[derive(Clone)]
pub struct Hidden<T> {
    value: T,
    shown: String,
}

impl<T: fmt::Display> Hidden<T> {
    /// `value`, printed as `hide` leaves its text.
    ///
    /// # Panics
    ///
    /// Panics if `hide` or the `Display` of `value` does.
    pub fn new(value: T, hide: impl FnOnce(&str) -> String) -> Self {
        let shown = hide(&value.to_string());
        Self { value, shown }
    }
}

impl<T> Hidden<T> {
    /// The true value.
    pub fn into_inner(self) -> T {
        self.value
    }
}

/// A value with nothing to hide.
impl<T: fmt::Display> From<T> for Hidden<T> {
    /// `value`, printed whole.
    ///
    /// # Panics
    ///
    /// Panics if the `Display` of `value` does.
    fn from(value: T) -> Self {
        Self::new(value, str::to_owned)
    }
}

impl<T> Deref for Hidden<T> {
    type Target = T;

    fn deref(&self) -> &T {
        &self.value
    }
}

impl<T> fmt::Display for Hidden<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.shown)
    }
}

impl<T> fmt::Debug for Hidden<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:?}", self.shown)
    }
}

impl<T: PartialEq> PartialEq for Hidden<T> {
    fn eq(&self, other: &Self) -> bool {
        self.value == other.value
    }
}

impl<T: Eq> Eq for Hidden<T> {}

impl<T: PartialOrd> PartialOrd for Hidden<T> {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        self.value.partial_cmp(&other.value)
    }
}

impl<T: Ord> Ord for Hidden<T> {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.value.cmp(&other.value)
    }
}

/// Hides an echoed JWT without changing which JSON object keys compare equal.
// design-basis:ganzir-github-app/credentials-stay-out-of-output
pub(crate) fn hide_jwt_in_body(body: &str, jwt: &str) -> String {
    if !body.contains(jwt) {
        return body.to_owned();
    }
    let keys = object_keys(body);
    let mut rewritten = keys
        .iter()
        .filter(|(span, key)| key.contains(jwt) || body[span.clone()].contains(jwt))
        .peekable();
    if rewritten.peek().is_none() {
        return body.replace(jwt, HIDDEN);
    }
    let replacement = key_replacement(&keys);
    let mut result = String::with_capacity(body.len());
    let mut end = 0;
    for (span, key) in rewritten {
        result.push_str(&body[end..span.start].replace(jwt, HIDDEN));
        let redacted_key = Value::String(key.replace(jwt, &replacement));
        let quoted = redacted_key.to_string();
        if quoted.contains(jwt)
            && let Value::String(redacted_key) = redacted_key
        {
            // A raw JWT spelling can start inside a Unicode escape.
            result.push('"');
            for unit in redacted_key.encode_utf16() {
                let _ = write!(result, r"\u{unit:04X}");
            }
            result.push('"');
        } else {
            result.push_str(&quoted);
        }
        end = span.end;
    }
    result.push_str(&body[end..].replace(jwt, HIDDEN));
    result
}

// Locate object member names without decoding any values. A closing string
// quote followed by a colon identifies a key in JSON text.
fn object_keys(body: &str) -> Vec<(Range<usize>, String)> {
    let mut keys = Vec::new();
    let mut delimiters = body.match_indices(['"', '\\']);
    while let Some((start, delimiter)) = delimiters.next() {
        if delimiter != "\"" {
            continue;
        }
        while let Some((offset, delimiter)) = delimiters.next() {
            if delimiter == "\\" {
                // Skip the quote or backslash immediately after this escape.
                if body
                    .as_bytes()
                    .get(offset + 1)
                    .is_some_and(|byte| matches!(byte, b'"' | b'\\'))
                {
                    delimiters.next();
                }
                continue;
            }
            let end = offset + 1;
            if body[end..].trim_ascii_start().starts_with(':')
                && let Ok(key) = serde_json::from_str(&body[start..end])
            {
                keys.push((start..end, key));
            }
            break;
        }
    }
    keys
}

// A placeholder absent from all original names makes the rewrite injective.
// Its opening delimiter occurs only at the start, so a rewritten name
// cannot contain a placeholder overlapping the one inserted.
fn key_replacement(keys: &[(Range<usize>, String)]) -> String {
    if keys.iter().all(|(_, key)| !key.contains(HIDDEN)) {
        return HIDDEN.into();
    }
    const PREFIX: &str = "<redacted:";
    let mut used = BTreeSet::new();
    for (_, key) in keys {
        for (start, _) in key.match_indices(PREFIX) {
            let digits = key[start + PREFIX.len()..]
                .split(|c: char| !c.is_ascii_digit())
                .next();
            if let Some(number) = digits.and_then(|digits| digits.parse::<usize>().ok()) {
                used.insert(number);
            }
        }
    }
    let first_unused = used
        .iter()
        .copied()
        .zip(0..)
        .take_while(|(a, b)| a == b)
        .count();
    format!("{PREFIX}{first_unused}>")
}

/// GitHub's diagnostic in an error `body`, and nothing else of that body. A
/// token the body holds is replaced in it.
// Error bodies can include credential fields as well as diagnostics.
// design-basis:ganzir-github-app/credentials-stay-out-of-output
pub(crate) fn github_message(body: &str) -> String {
    let answer = match ganzir_json::decode(body.as_bytes()) {
        Ok(answer) => answer,
        Err(ganzir_json::DecodeError::RepeatedKey) => {
            return "error body contains a repeated JSON object key".into();
        }
        Err(ganzir_json::DecodeError::Invalid(_)) => return "no readable error message".into(),
    };
    let Some(message) = answer.get("message").and_then(Value::as_str) else {
        return "no readable error message".into();
    };
    let mut message = message.to_owned();
    each_token(&answer, &mut |token| {
        message = message.replace(token, HIDDEN);
    });
    message
}

/// Gives `found` the text of every field named `token` in `value`.
fn each_token(value: &Value, found: &mut impl FnMut(&str)) {
    match value {
        Value::Object(fields) => {
            if let Some(token) = fields
                .get("token")
                .and_then(Value::as_str)
                .filter(|token| !token.is_empty())
            {
                found(token);
            }
            for value in fields.values() {
                each_token(value, found);
            }
        }
        Value::Array(values) => {
            for value in values {
                each_token(value, found);
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn non_message_error_bodies_and_token_fields_are_never_quoted() {
        let message = github_message;
        assert_eq!(
            message(r#"{"details":{"token":"secret"}}"#),
            "no readable error message"
        );
        assert_eq!(
            message(r#"{"message":"echoed secret","details":[{"token":"secret"}]}"#),
            "echoed <redacted>"
        );
        assert_eq!(
            message(r#"{"message":"request was refused"}"#),
            "request was refused"
        );
    }

    #[test]
    fn a_hidden_value_prints_what_the_rule_left_and_is_still_the_true_one() {
        let hidden = |name: &str| Hidden::new(name.to_owned(), |_| "one name".to_owned());
        let shop = hidden("shop");
        assert_eq!(format!("{shop} {shop:?}"), "one name \"one name\"");
        assert_eq!(*shop, "shop");
        assert!(shop != hidden("store") && shop < hidden("store"));
        assert_eq!(shop, Hidden::from("shop".to_owned()));
        assert_eq!(shop.into_inner(), "shop");
    }
}
