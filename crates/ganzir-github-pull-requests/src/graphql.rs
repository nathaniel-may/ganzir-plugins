//! Interpret GraphQL errors, which arrive with a successful HTTP status.

use ganzir_github::{Failure, HttpAnswer, HttpCall};
use serde_json::{Value, json};

/// What a GraphQL mutation's answer establishes.
pub(crate) enum Mutated<'a, F> {
    /// The mutation's own result.
    Payload(&'a Value),
    /// GitHub definitively refused the mutation.
    Refused(Failure<F>),
    /// The answer doesn't establish whether the mutation landed.
    Unclear,
}

pub(crate) fn mutation(query: &str, variables: Value) -> HttpCall {
    HttpCall::post(
        "/graphql",
        json!({ "query": query, "variables": variables }),
    )
}

pub(crate) fn mutated<'a, F>(answer: &'a HttpAnswer, field: &str) -> Mutated<'a, F> {
    let data = answer.body.get("data").filter(|data| !data.is_null());
    let payload = data.and_then(|data| data.get(field));
    let errors = match answer.body.get("errors") {
        None => &[],
        Some(Value::Array(errors)) => errors.as_slice(),
        Some(_) => return Mutated::Unclear,
    };
    if errors.is_empty() {
        return payload.map_or(Mutated::Unclear, Mutated::Payload);
    }
    if !payload.is_some_and(Value::is_null) && data.is_some() {
        return Mutated::Unclear;
    }
    let all = |kind| {
        errors
            .iter()
            .all(|error| error.get("type").and_then(Value::as_str) == Some(kind))
    };
    if all("FORBIDDEN") {
        Mutated::Refused(Failure::AccessDenied)
    } else if all("NOT_FOUND") {
        Mutated::Refused(Failure::NotFound)
    } else if all("RATE_LIMITED") {
        Mutated::Refused(Failure::RateLimited {
            retry_at: answer.retry_at,
        })
    } else if all("UNPROCESSABLE") {
        Mutated::Refused(Failure::Refused {
            status: answer.status,
            message: answer.refusal_message(),
        })
    } else {
        Mutated::Unclear
    }
}
