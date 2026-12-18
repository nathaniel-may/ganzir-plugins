//! What the library keeps out of the text it reports: the credentials it
//! knows by their exact text, and whatever the application's rules hide.

use std::fmt;
use std::ops::Deref;

use serde_json::Value;

use crate::provider::HttpAnswer;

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

/// GitHub's diagnostic in an error answer, and nothing else of its body. A
/// token the body holds is replaced in it.
// Error bodies can include credential fields as well as diagnostics.
// design-basis:ganzir-github-app/credentials-stay-out-of-output
pub(crate) fn github_message(answer: &HttpAnswer) -> String {
    let answer = match answer.decode_json() {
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
        let message = |body: &str| {
            github_message(&HttpAnswer {
                status: 400,
                body: body.into(),
                rate_limited: false,
                repeated_json_key: false,
            })
        };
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
