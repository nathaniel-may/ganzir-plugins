//! Send bounded HTTP Requests from Ganzir logic through an application-selected adapter.
//!
//! Each Request performs at most one exchange. The client manages connection
//! pools, TLS, proxies, DNS and HTTP versions. The plugin adds cancellation,
//! Stopping Holds, delivery certainty and deterministic simulation.
//!
//! The adapter completes the optional login before sending. The application
//! receives response headers, Location and bounded bodies as supplied by the
//! server. Treat them as untrusted data. Debug and optional serde recording
//! show metadata, with the application's [Login::redact] rule applied.
//! Requests record the origin, path and query parameter names. Redirect
//! Responses record the target origin and path. When a login changes the
//! address, its redirect and subsequent helper-built follow-ups record just
//! their origins. Recordings include
//! server header names. Credentials placed in server-chosen header names or
//! redirect addresses rely on the application's [Login::redact] rule for hiding.
//!
//! | Answer | What the application can do |
//! | --- | --- |
//! | Answered | Use the status and body, including for non-success statuses. |
//! | Never sent | Correct the cause and submit again if appropriate. |
//! | May have been received | Repeat a read, or a change that is safe to repeat. Otherwise check remote state first. A change that is not there yet can still happen. |
//! | Body unreadable | Use the known status and headers. |
//! | Redirect | Inspect the target and use [Response::redirect_request] to build a new Request. |
//!
//! For a change with uncertain delivery, reuse the same idempotency key if the
//! service supports one. A PUT to an application-chosen address can also be
//! safe to repeat. Use an address that other writers leave alone so a late
//! retry cannot overwrite newer data.
//!
//! Use [`ConnectionFailure`] to distinguish a configuration problem from a
//! transient connection failure. For example, a certificate name mismatch can
//! point the user to the configured address. A timeout can call for waiting
//! before the next attempt.
//!
//! Set defaults with [`Settings`]. A Request's [`Request::with_timeout_ms`] or
//! [`Request::with_max_body_bytes`] takes precedence. The body is buffered in
//! memory. If a dispatched write must finish during Stopping, allow enough
//! time for it in the driver's `stopping_deadline`. Use
//! [`Request::with_mutation`] if the method gives the wrong classification.
//!
//! # Examples
//!
//! ```
//! use ganzir_http_client::Request;
//!
//! let read = Request::<()>::get("https://weather.example/today").for_purpose("Read today's forecast");
//! assert_eq!(read.method(), "GET");
//! assert!(!read.may_change());
//! ```
//! Applications with no credentials can use `()` for the login type. If an
//! application needs to hide its own identifiers, define a login type with
//! [Login::redact] and leave the login unset on its Requests.
//!
//! ```
//! use ganzir_http_client::{Login, Request};
//! use std::borrow::Cow;
//!
//! #[derive(Clone, PartialEq, Eq)]
//! struct NoLogin;
//!
//! impl Login for NoLogin {
//!     fn name(&self) -> &str { "none" }
//!
//!     fn redact(text: &str) -> Cow<'_, str> {
//!         Cow::Owned(text.replace("account-123", "<account>"))
//!     }
//! }
//!
//! let request = Request::<NoLogin>::get("https://example.com/accounts/account-123");
//! assert!(format!("{request:?}").contains("<account>"));
//! ```
#![no_std]
#![forbid(unsafe_code)]
#![deny(missing_docs, rustdoc::broken_intra_doc_links)]

extern crate alloc;

mod exchange;
mod messages;
mod plugin;
mod redirect;

pub use exchange::{Exchange, LoginRequest, WireRequest, WireResponse};
pub use messages::{
    Answer, BodyError, ConnectionFailure, Header, Login, LoginError, NeverSent, Request, Response,
    Settings, Uncertain,
};
pub use plugin::{Command, Event, Http, Outcome};
pub use redirect::{RedirectBody, RedirectError};
