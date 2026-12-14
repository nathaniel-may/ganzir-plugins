//! Match GitHub calls and supply JSON answers on a shared HTTP simulation network.
//!
//! Use [route] to queue a GitHub endpoint's next answer alongside routes for
//! other services. The network and HTTP adapter own delivery, timing and login.

#![forbid(unsafe_code)]
#![deny(missing_docs, rustdoc::broken_intra_doc_links)]

use ganzir_github::HttpCall;
use ganzir_http_client::{Header, WireRequest};
use ganzir_http_client_sim::{Plan, Route, WireResponse};
use serde_json::Value;

/// Matches a method, API-relative path and optional JSON body on a simulated wire.
///
/// For GitHub Enterprise, pass the REST base URL. GraphQL calls match under its
/// sibling GraphQL endpoint.
pub fn matches_call(api: &str, call: &HttpCall, wire: &WireRequest) -> bool {
    let api = api.trim_end_matches('/');
    let base = if call.path == "/graphql" {
        api.strip_suffix("/v3").unwrap_or(api)
    } else {
        api
    };
    wire.method() == call.method.as_str()
        && wire.url().strip_prefix(base) == Some(call.path.as_str())
        && match &call.body {
            Some(body) => serde_json::from_slice::<Value>(wire.body()).ok().as_ref() == Some(body),
            None => wire.body().is_empty(),
        }
}

/// Creates a route for the named GitHub call on the shared HTTP network.
///
/// # Examples
///
/// ```
/// use ganzir_github::HttpCall;
/// use ganzir_github_sim::{json_response, route};
/// use ganzir_http_client_sim::{Network, Plan};
/// use serde_json::json;
///
/// let network = Network::default();
/// network.push(route(
///     "https://api.example.com",
///     HttpCall::get("/repos/octo/widgets/pulls/3"),
///     Plan::Answer(json_response(200, vec![], &json!({"number": 3}))),
/// ));
/// ```
pub fn route(api: impl Into<String>, call: HttpCall, plan: Plan) -> Route {
    let api = api.into();
    Route::new(move |wire| matches_call(&api, &call, wire), plan)
}

/// Answers with a GitHub JSON body and any additional response headers.
pub fn json_response(status: u16, mut headers: Vec<Header>, body: &Value) -> WireResponse {
    headers.push(Header::new("content-type", "application/vnd.github+json"));
    WireResponse::new(status, headers, Ok(body.to_string().into_bytes()))
}
