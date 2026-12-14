//! Run typed GitHub operations as Ganzir Requests with scoped access.
//!
//! Add one [Github] plugin per operation with shared [Settings], alongside
//! the HTTP and time plugins. List each operation's [Request] and [Response]
//! with the shared plugins' Messages. Convert [Login] into the application's
//! login type with `From<Login>`; the HTTP adapter resolves credentials.
//! The Tokio example in the `ganzir-github-tokio` crate shows that setup.
//!
//! Create Requests through [Access]. Restrict the repositories and operation
//! types before sharing the handle. The handle guards against mistakes and
//! misled agents. Code in the same process can call [Access::full] or define
//! its own operation, so the handle is no security boundary against that code.
//!
//! A participant suspends by ceasing to issue new Requests and canceling or
//! waiting for each outstanding Request. During Stopping this plugin stops
//! reads and preparatory work, then waits under a Hold for dispatched writes,
//! including read-back for those writes, within the Request deadline.
//! Configure the application driver's Stopping deadline to cover this
//! interval if it must deliver every dispatched write's answer.
//!
//! GitHub operation calls set their HTTP timeout to the smaller of
//! [Timing::call_ms] and the operation's remaining time. This per-call limit
//! takes precedence over the adapter default, higher or lower.
//!
//! # Large answers
//!
//! GitHub operation calls use the HTTP adapter's default body limit of 1 MiB
//! unless the application configures another default. A page of changed
//! files or workflow runs can be larger. A read that exceeds the limit answers
//! [Failure::TooLarge]. Raise
//! [max_body_bytes](ganzir_http_client::Settings::max_body_bytes) in the adapter's
//! settings; 32 MiB fits a full page of large diffs.
//!
//! # Recording Messages
//!
//! Enable the serde feature to serialize these Messages in an application
//! Message enum. A custom operation implements Serialize for its Request
//! payload and for the output and refusal carried in its Response. Use
//! [NoRefusal] when the operation has no specific refusal. HTTP Messages
//! record exchange metadata. Operations interpret the original HTTP body.
//! The plugin applies the application's [redact](ganzir_http_client::Login::redact)
//! rule to GitHub refusal diagnostics before they reach a recorded Response.
//! [Login] supplies a rule for GitHub credential formats. If you wrap [Login]
//! in your own type, choose a rule for that type as shown below.
//!
//! # Handling write answers
//!
//! After [`WriteAnswer::Unknown`], read the remote state before sending the
//! write again. For a merge, check whether it landed at the requested head.
//! For a comment, inspect the conversation. An empty read can still mean
//! the write is in flight. If the process dies during a write, do the read
//! on restart. Consult the operation's retry contract before repeating it.
//!
//! # Checking permissions at startup
//!
//! List each installed operation's [`Operation::PERMISSION_SETS`], including
//! custom operations. The App needs the highest level of each permission
//! your application can select. Optional Workflows write, for example, is
//! unnecessary if all your merges use [`WorkflowChanges::Refuse`].
//!
//! # Examples
//!
#![doc = include_str!("example.md")]
#![no_std]
#![forbid(unsafe_code)]
#![deny(missing_docs, rustdoc::broken_intra_doc_links)]

extern crate alloc;

mod access;
mod http;
mod operation;
mod plugin;
mod workflows;

#[doc(inline)]
pub use access::{Access, AccessError, Limit};
pub use ganzir_github_permissions::{
    Level, Permission, Permissions, Repositories, Repository, permissions,
};
#[doc(inline)]
pub use http::{HttpAnswer, HttpCall, Method};
#[doc(inline)]
pub use operation::{
    Allowable, Failure, Mode, NoRefusal, Operation, Read, Request, Response, Step, Write,
    WriteAnswer,
};
#[doc(inline)]
pub use plugin::{Github, Settings, Timing};
#[doc(inline)]
pub use workflows::WorkflowChanges;

/// Identifies the repository and exact permissions required for a GitHub exchange.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Login {
    /// The repository the installation token must be scoped to.
    pub repo: Repository,
    /// The required repository permissions.
    pub permissions: Permissions,
}

impl ganzir_http_client::Login for Login {
    fn name(&self) -> &str {
        "github-installation"
    }

    fn redact(text: &str) -> alloc::borrow::Cow<'_, str> {
        let redacted = ganzir_github_permissions::redact_credentials(text);
        if redacted == text {
            alloc::borrow::Cow::Borrowed(text)
        } else {
            alloc::borrow::Cow::Owned(redacted)
        }
    }
}
