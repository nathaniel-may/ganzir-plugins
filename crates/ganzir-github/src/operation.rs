//! Declare typed Messages and the pure steps of one GitHub operation.

use alloc::{string::String, vec::Vec};
use core::fmt::Debug;
use ganzir::{Kind, Message};
use serde_json::Value;

use crate::{HttpAnswer, HttpCall, Permissions, Repository};

// design-basis:ganzir-github/applications-add-operations
/// Describes a GitHub operation, including its HTTP steps and token scope.
///
/// Implementations are pure. Keep repository selection and steps deterministic
/// and direct calls only at that repository. A step may request any number of
/// reads as needed and at most one mutation. A GraphQL POST that only queries
/// data is a read. A mutation must always use [Step::Write].
pub trait Operation: Debug + Clone + Eq + 'static {
    /// A unique name for the Request Message.
    const REQUEST_NAME: &'static str;
    /// A unique name for the Response Message.
    const RESPONSE_NAME: &'static str;
    /// Every permission set that a Request of this type can ask for.
    ///
    /// An application reads it at startup to decide what its token source
    /// allows. Most operations have one set. A Request fails with
    /// [Failure::InvalidStep], and nothing is sent, if [Operation::permissions]
    /// answers with a set that isn't listed here.
    ///
    /// # Examples
    ///
    /// List what the installed operations can ask for:
    ///
    /// ```
    /// use ganzir_github::{Operation, Permissions};
    ///
    /// fn ceilings<A: Operation, B: Operation>() -> Vec<Permissions> {
    ///     [A::PERMISSION_SETS, B::PERMISSION_SETS].concat()
    /// }
    /// ```
    const PERMISSION_SETS: &'static [Permissions];
    /// Chooses whether a Response carries a read result or a write answer.
    type Mode: Mode;
    /// The data delivered on success.
    type Output: Debug + Clone + Eq + 'static;
    /// A refusal specific to this operation, or [NoRefusal] when it has none.
    type Refusal: Debug + Clone + Eq + 'static;
    /// Working data kept across steps of one Request.
    type State;

    /// Returns the repository for both access checks and every token request.
    fn repository(&self) -> &Repository;

    /// Returns the exact permissions that every call of this Request is sent with.
    ///
    /// Depend only on the Request's own fields, and choose one of
    /// [Operation::PERMISSION_SETS].
    fn permissions(&self) -> Permissions;

    /// Initializes the working data and chooses the first step.
    fn start(&self) -> (Self::State, Step<Self>);

    /// Interprets a successful HTTP response and chooses the next step.
    fn advance(&self, state: &mut Self::State, answer: &HttpAnswer) -> Step<Self>;

    /// Interprets a definitive non-success answer to a read, including observation reads.
    ///
    /// Return None to use the shared HTTP failure. This hook receives not-found
    /// and other definitive resource refusals. Inspect the original fields in
    /// [HttpAnswer::body] and use [HttpAnswer::refusal_message] for diagnostics.
    /// The plugin handles authentication, rate limits, transport failures and
    /// ambiguous mutation answers itself.
    fn on_read_refusal(
        &self,
        _state: &mut Self::State,
        _answer: &HttpAnswer,
    ) -> Option<Step<Self>> {
        None
    }

    /// Names the refusal carried by a definitive non-success answer to the mutation.
    ///
    /// Return None to use the shared HTTP failure. Use this hook when only the
    /// answer to the write reveals a refusal the requester must recognize. It
    /// receives the not-found and other definitive resource refusals that
    /// [Operation::on_read_refusal] receives, in the same form, and
    /// also an HTTP 403 that isn't a rate limit. The Request then ends as a
    /// write that was not done.
    fn on_write_refusal(
        &self,
        _state: &mut Self::State,
        _answer: &HttpAnswer,
    ) -> Option<Self::Refusal> {
        None
    }

    /// Chooses a read that can say more exactly why GitHub refused the mutation.
    ///
    /// The plugin calls this once, with the failure it would answer, after a
    /// definitive refusal other than a rate limit, a redirect or HTTP 401. The
    /// answer to the read goes to [Operation::advance], which names the reason
    /// with [Step::Refused]. The Request ends as a write that was not done in
    /// every case. It keeps `failure` when the read fails or `advance` returns
    /// another step.
    ///
    /// Return None, the default, to answer `failure` without a read.
    fn explain(
        &self,
        _state: &mut Self::State,
        _failure: &Failure<Self::Refusal>,
    ) -> Option<HttpCall> {
        None
    }

    /// Starts a fresh observation of an ambiguous write.
    ///
    /// Preserve any baseline captured before the mutation. The default
    /// yields an unknown answer because there is no observation to make.
    fn observe(&self, _state: &mut Self::State) -> Step<Self> {
        Step::Indeterminate
    }
}

/// Describes what a [Request] asks of GitHub, whatever carries it out.
///
/// An [Access](crate::Access) handle allows and refuses these. Every
/// [Operation] is one already, and the [Github](crate::Github) plugin runs it.
/// Implement this trait directly for something that HTTP steps can't describe,
/// such as a push that git sends, and serve its [Request] with a plugin of its
/// own. The answer keeps the shape that every other Request has.
///
/// # Examples
///
/// ```
/// use ganzir_github::{
///     Access, Allowable, Level, NoRefusal, Permission, Permissions, Read, Repositories,
///     Repository, permissions,
/// };
///
/// /// Copies a repository to a directory.
/// #[derive(Debug, Clone, PartialEq, Eq)]
/// struct Download { repo: Repository, directory: String }
///
/// const READ: Permissions = permissions![(Permission::CONTENTS, Level::Read)];
///
/// impl Allowable for Download {
///     const REQUEST_NAME: &'static str = "download-repository";
///     const RESPONSE_NAME: &'static str = "repository-downloaded";
///     const PERMISSION_SETS: &'static [Permissions] = &[READ];
///     type Mode = Read;
///     type Output = ();
///     type Refusal = NoRefusal;
///     fn repository(&self) -> &Repository { &self.repo }
///     fn permissions(&self) -> Permissions { READ }
/// }
///
/// let repo = Repository { owner: "octo".into(), name: "widgets".into() };
/// let access = Access::full()
///     .limited(Repositories::Only(vec![repo.clone()]))
///     .allow::<Download>()?
///     .build();
/// let request = access.request(Download { repo, directory: "/srv/widgets".into() })?;
/// assert_eq!(request.operation().directory, "/srv/widgets");
/// # Ok::<(), ganzir_github::AccessError>(())
/// ```
pub trait Allowable: Debug + Clone + Eq + 'static {
    /// A unique name for the Request Message.
    const REQUEST_NAME: &'static str;
    /// A unique name for the Response Message.
    const RESPONSE_NAME: &'static str;
    /// Every permission set that a Request of this type can ask for.
    const PERMISSION_SETS: &'static [Permissions];
    /// Chooses whether a Response carries a read result or a write answer.
    type Mode: Mode;
    /// The data delivered on success.
    type Output: Debug + Clone + Eq + 'static;
    /// A refusal specific to this type, or [NoRefusal] when it has none.
    type Refusal: Debug + Clone + Eq + 'static;

    /// Returns the repository for both access checks and every token request.
    fn repository(&self) -> &Repository;

    /// Returns the exact permissions that this Request's token carries.
    ///
    /// Depend only on the Request's own fields, and choose one of
    /// [Allowable::PERMISSION_SETS].
    fn permissions(&self) -> Permissions;
}

impl<O: Operation> Allowable for O {
    const REQUEST_NAME: &'static str = <O as Operation>::REQUEST_NAME;
    const RESPONSE_NAME: &'static str = <O as Operation>::RESPONSE_NAME;
    const PERMISSION_SETS: &'static [Permissions] = <O as Operation>::PERMISSION_SETS;
    type Mode = <O as Operation>::Mode;
    type Output = <O as Operation>::Output;
    type Refusal = <O as Operation>::Refusal;

    fn repository(&self) -> &Repository {
        Operation::repository(self)
    }

    fn permissions(&self) -> Permissions {
        Operation::permissions(self)
    }
}

/// The pure instruction returned by an operation's state machine.
#[derive(Debug)]
pub enum Step<O: Operation> {
    /// Sends a side-effect-free call and feeds its answer back to the operation.
    Read(HttpCall),
    /// Sends the operation's single mutation and feeds its answer back.
    Write(HttpCall),
    /// Reads back an acknowledged mutation and retains the confirmed output if verification fails.
    ///
    /// Return this step only from the mutation's HTTP answer. A Complete step
    /// from the verification read can supply fresher output.
    Verify {
        /// The side-effect-free verification call.
        read: HttpCall,
        /// The output already established by the mutation's answer.
        confirmed: O::Output,
    },
    /// Returns the read output or positive evidence the mutation landed.
    Complete(O::Output),
    /// Reports a failure. After dispatch, a failed mutation response triggers observation.
    Fail(Failure<O::Refusal>),
    /// Reports a definitive refusal carried by a successful HTTP mutation response.
    ///
    /// Also names the reason found by the read that [Operation::explain] chose.
    Refused(Failure<O::Refusal>),
    /// Starts observation after an unconfirmed mutation response.
    Observe,
    /// Reports absence during observation and allows another probe.
    Absent,
    /// Establishes that the ambiguous write did not land and cannot land later.
    NotLanded(O::Refusal),
    /// Ends observation because the result cannot be attributed or established.
    Indeterminate,
}

/// An uninhabited refusal type for operations with no operation-specific refusal.
///
/// Implements serialization when the serde feature is enabled.
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NoRefusal {}

/// A failure that a requester can handle without interpreting diagnostic text.
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Failure<F> {
    /// The token source or GitHub denied access to the requested operation.
    AccessDenied,
    /// GitHub could not find the resource or concealed it from the token.
    NotFound,
    /// GitHub redirected the request without applying it.
    ///
    /// Look up the repository's current name before sending another Request.
    RepositoryMoved,
    /// GitHub rejected the call as invalid or in conflict with its state.
    Refused {
        /// The HTTP status that carried the refusal.
        status: u16,
        /// GitHub's diagnostic and validation errors after the application's hiding rule.
        message: String,
    },
    /// GitHub refused the call due to a rate limit.
    RateLimited {
        /// When GitHub permits another call, in Unix seconds, if known.
        retry_at: Option<u64>,
    },
    /// A token could not be acquired for a reason other than denied access.
    TokenUnavailable,
    /// The deadline expired.
    Deadline,
    /// A response was lost or the service did not return a usable status.
    Unavailable,
    /// The answer to a read was larger than the HTTP plugin accepts.
    ///
    /// Sending the Request again gives the same result. Raise
    /// [max_body_bytes](ganzir_http_client::Settings::max_body_bytes) in the settings
    /// of the application's HTTP adapter, which allows 1 MiB by default.
    TooLarge,
    /// The service's answer could not be interpreted.
    InvalidAnswer,
    /// The operation violated the step protocol.
    InvalidStep,
    /// The operation's own typed refusal.
    Operation(F),
    /// A successful HTTP answer contained a repeated JSON object key.
    RepeatedJsonKey,
}

impl<F> Failure<F> {
    pub(crate) fn from_http(answer: &HttpAnswer) -> Self {
        match answer.status {
            301 | 302 | 307 | 308 => Self::RepositoryMoved,
            401 => Self::AccessDenied,
            429 => Self::RateLimited {
                retry_at: answer.retry_at,
            },
            403 if answer.rate_limited => Self::RateLimited {
                retry_at: answer.retry_at,
            },
            403 => Self::AccessDenied,
            404 => Self::NotFound,
            400 | 405 | 409..=411 | 413..=415 | 422 | 451 => Self::Refused {
                status: answer.status,
                message: answer.refusal_message(),
            },
            _ => Self::Unavailable,
        }
    }
}

// Keep diagnostics readable even when a proxy reports many errors.
const MAX_ERRORS: usize = 16;

pub(crate) fn github_message(body: &Value) -> String {
    let message = body.get("message").and_then(Value::as_str);
    let errors = body.get("errors").and_then(Value::as_array);
    let details: Vec<_> = errors
        .into_iter()
        .flatten()
        .take(MAX_ERRORS)
        .filter_map(error_text)
        .collect();
    // GitHub's top-level message is often only "Validation Failed", and GraphQL has none.
    let mut text = match message {
        None if !details.is_empty() => String::new(),
        _ => message.unwrap_or("no readable error message").into(),
    };
    for (index, detail) in details.iter().enumerate() {
        if !text.is_empty() {
            text.push_str(if index == 0 { ": " } else { "; " });
        }
        text.push_str(detail);
    }
    text
}

fn error_text(error: &Value) -> Option<String> {
    let field = |name| error.get(name).and_then(Value::as_str);
    if let Some(text) = error.as_str().or_else(|| field("message")) {
        return Some(text.into());
    }
    let name = field("field")?;
    let code = field("code")?;
    Some(alloc::format!("{name} is {code}"))
}

/// The typed answer to a write Request.
///
/// A Cancel received before dispatch ends the Request with
/// [Canceled::Stopped](ganzir::Canceled::Stopped) outside this enum.
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WriteAnswer<T, F> {
    /// The mutation succeeded, directly or as established by read-back.
    Done(T),
    /// No mutation was applied, or GitHub definitively refused all or part of it.
    ///
    /// A refusal that names only part of what was asked says what became of the rest.
    NotDone(Failure<F>),
    /// The write may have landed or may still land.
    Unknown,
}

mod sealed {
    pub trait Sealed {}
}

/// Selects the Response shape and whether a mutation is permitted.
///
/// This trait is sealed. Select [Read] or [Write] in an operation.
pub trait Mode: sealed::Sealed + Debug + Clone + Eq + 'static {
    /// The Response payload for this mode.
    type Answer<T: Debug + Clone + Eq, F: Debug + Clone + Eq>: Debug + Clone + Eq;
    /// Whether the operation may dispatch a mutation.
    const WRITES: bool;
    /// Wraps the output of a successful operation.
    fn done<T: Debug + Clone + Eq, F: Debug + Clone + Eq>(value: T) -> Self::Answer<T, F>;
    /// Wraps a definite failure.
    fn failed<T: Debug + Clone + Eq, F: Debug + Clone + Eq>(
        failure: Failure<F>,
    ) -> Self::Answer<T, F>;
    /// Wraps a result that cannot be established.
    fn uncertain<T: Debug + Clone + Eq, F: Debug + Clone + Eq>() -> Self::Answer<T, F>;
}

/// Selects the Response shape for a read-only operation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Read;
impl sealed::Sealed for Read {}
impl Mode for Read {
    type Answer<T: Debug + Clone + Eq, F: Debug + Clone + Eq> = Result<T, Failure<F>>;
    const WRITES: bool = false;
    fn done<T: Debug + Clone + Eq, F: Debug + Clone + Eq>(value: T) -> Self::Answer<T, F> {
        Ok(value)
    }
    fn failed<T: Debug + Clone + Eq, F: Debug + Clone + Eq>(
        failure: Failure<F>,
    ) -> Self::Answer<T, F> {
        Err(failure)
    }
    fn uncertain<T: Debug + Clone + Eq, F: Debug + Clone + Eq>() -> Self::Answer<T, F> {
        Err(Failure::InvalidStep)
    }
}

/// Selects the Response shape for an operation that can send a mutation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Write;
impl sealed::Sealed for Write {}
impl Mode for Write {
    type Answer<T: Debug + Clone + Eq, F: Debug + Clone + Eq> = WriteAnswer<T, F>;
    const WRITES: bool = true;
    fn done<T: Debug + Clone + Eq, F: Debug + Clone + Eq>(value: T) -> Self::Answer<T, F> {
        WriteAnswer::Done(value)
    }
    fn failed<T: Debug + Clone + Eq, F: Debug + Clone + Eq>(
        failure: Failure<F>,
    ) -> Self::Answer<T, F> {
        WriteAnswer::NotDone(failure)
    }
    fn uncertain<T: Debug + Clone + Eq, F: Debug + Clone + Eq>() -> Self::Answer<T, F> {
        WriteAnswer::Unknown
    }
}

/// Carries one authorized operation to the plugin that serves its type.
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request<O: Allowable> {
    repo: Repository,
    operation: O,
}
impl<O: Allowable> Request<O> {
    pub(crate) fn new(repo: Repository, operation: O) -> Self {
        Self { repo, operation }
    }

    /// Returns what was asked for, for the plugin that serves it.
    pub fn operation(&self) -> &O {
        &self.operation
    }

    pub(crate) fn repository(&self) -> &Repository {
        &self.repo
    }
}

impl<O: Allowable> Message for Request<O> {
    const NAME: &'static str = O::REQUEST_NAME;
    const KIND: Kind = Kind::Request;
    type Paired = Response<O>;
}

impl<O: Allowable> ganzir::Request for Request<O> {
    type Response = Response<O>;
}

/// The operation's typed terminal result, delivered only to its requester.
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[cfg_attr(
    feature = "serde",
    serde(
        transparent,
        bound(serialize = "<O::Mode as Mode>::Answer<O::Output, O::Refusal>: serde::Serialize")
    )
)]
pub struct Response<O: Allowable>(
    /// The read result or write answer chosen by the operation's mode.
    pub <O::Mode as Mode>::Answer<O::Output, O::Refusal>,
);
impl<O: Allowable> Debug for Response<O> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        self.0.fmt(f)
    }
}
impl<O: Allowable> Clone for Response<O> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}
impl<O: Allowable> PartialEq for Response<O> {
    fn eq(&self, other: &Self) -> bool {
        self.0 == other.0
    }
}
impl<O: Allowable> Eq for Response<O> {}

impl<O: Allowable> Message for Response<O> {
    const NAME: &'static str = O::RESPONSE_NAME;
    const KIND: Kind = Kind::Response;
    type Paired = Request<O>;
}

impl<O: Allowable> ganzir::Response for Response<O> {
    type Request = Request<O>;
}
