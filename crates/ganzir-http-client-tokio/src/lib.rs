//! Run HTTP exchanges on Tokio with an application-selected client and login source.
//!
//! Use [plugin] for a client you already have or `reqwest_plugin` with a
//! Reqwest builder when the default `reqwest` feature is enabled. Use
//! [exchange] to complete a Request without the plugin.
//! The adapter cancels read-only exchanges and bounds in-flight writes
//! during Stopping. Login completion happens in the adapter, before
//! dispatch. If a client, login or redactor unwinds during an exchange,
//! the adapter returns an answer based on whether dispatch began.
//!
//! # Configuring logins
//!
//! Use [`NoLogins`] and `Request<()>` for unauthenticated services. For several
//! services, match the login variant in [`Logins::complete`] and check the
//! destination before attaching each service's credentials. Fetch a token
//! there if needed. That time counts toward the Request deadline. Use
//! [`LoginError::Refused`] for a permanent refusal and
//! [`LoginError::Unavailable`] for a temporary failure. The adapter
//! reports either as `NeverSent::LoginFailed`. If a service token can expire
//! early, return an [`OnRejected`] callback that invalidates the token on a
//! 401. When sharing a cache, remove the entry only if it still holds that
//! token so a late response leaves a refreshed entry alone.
//!
//! # Configuring clients
//!
//! The default Reqwest adapter takes a builder for certificates, proxies,
//! pooling and DNS. Reqwest can use a proxy from the environment or, with its
//! `system-proxy` feature, the system settings. Set a proxy explicitly or call
//! `no_proxy` when the application needs a different policy. Add credentials in
//! the login, since the builder's default headers apply to every destination.
//!
//! To use a custom transport, disable the default features and implement
//! [`Client`]. Call [`Dispatch::begin`] as late as possible before sending.
//! When it refuses, return without sending. Return
//! [`Incoming::new`] when the response head is available so the caller can
//! still learn the status if reading the body fails.
//!
//! # Examples
//!
//! The `tokio` Cargo example shows a complete application that issues a Request.
//!
#![forbid(unsafe_code)]
#![deny(missing_docs, rustdoc::broken_intra_doc_links)]

use std::{
    collections::BTreeMap,
    future::Future,
    panic::AssertUnwindSafe,
    pin::Pin,
    sync::{Arc, Mutex, MutexGuard},
    time::Duration,
};

use futures_util::FutureExt;
use ganzir::{Adapter, RequestId};
use ganzir_ecosystem_tokio::{Tokio, TokioCx};
pub use ganzir_http_client::LoginError;
use ganzir_http_client::{
    BodyError, Command, Event, Exchange, Header, Http, Login, LoginRequest, NeverSent, Outcome,
    Request, Response, Settings, Uncertain, WireRequest, WireResponse,
};
use tokio::{task::JoinHandle, time::Instant};

/// Provides the Reqwest builder and types accepted by this adapter.
///
/// Use this re-export to build the bundled client without declaring a
/// separate dependency that must match the adapter’s Reqwest version.
#[cfg(feature = "reqwest")]
pub use reqwest;

#[cfg(feature = "reqwest")]
mod reqwest_client;
#[cfg(feature = "reqwest")]
pub use reqwest_client::{BuildError, Reqwest, reqwest_plugin};

// Compiles the HTTP plugin's README, and runs the examples that need no network.
#[cfg(all(doctest, feature = "reqwest"))]
#[doc = include_str!("../../ganzir-http-client/README.md")]
struct Readme;

/// Couples HTTP logic and a Tokio adapter for a chosen client and login source.
pub type Plugin<L, C, A> = (Http<L>, TokioAdapter<L, C, A>);

/// Represents asynchronous adapter work that can be canceled by dropping it.
pub type Task<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// Explains what a client knows when it cannot return HTTP response headers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum SendError {
    /// The client can establish that no bytes of the application's HTTP request were sent.
    NeverSent(NeverSent),
    /// The client cannot establish that the HTTP request was never sent.
    MayHaveBeenReceived(Uncertain),
}

/// Sends one HTTP exchange without redirecting or resending.
///
/// Implementations must keep credentials and wire data out of tracing and
/// error diagnostics, and abandon work when the future is dropped. Return
/// status and headers as soon as they arrive so a body timeout preserves them.
// design-basis:ganzir-http-client/the-client-is-the-applications, design-basis:ganzir-http-client/one-request-is-one-exchange
pub trait Client: Send + Sync + 'static {
    /// Sends the request once and returns the response head with a readable body.
    ///
    /// Call [Dispatch::begin] immediately before handing work to the transport
    /// where it could be sent. Waiting for client capacity or preparing the
    /// request can happen before this point. If the permit is declined, return
    /// without sending anything.
    ///
    /// # Errors
    ///
    /// Returns [SendError::NeverSent] only when the client can prove that it
    /// sent no bytes of the application's HTTP request. For failed connection setup, use
    /// [NeverSent::NoConnection] with a reason the client can establish, or
    /// [ganzir_http_client::ConnectionFailure::Unknown]. Otherwise use
    /// [SendError::MayHaveBeenReceived] when there is doubt about delivery.
    fn send(
        &self,
        request: WireRequest,
        dispatch: Dispatch,
    ) -> Task<'_, Result<Incoming, SendError>>;
}

impl<C: Client + ?Sized> Client for Arc<C> {
    fn send(
        &self,
        request: WireRequest,
        dispatch: Dispatch,
    ) -> Task<'_, Result<Incoming, SendError>> {
        (**self).send(request, dispatch)
    }
}

/// Reads a response body in chunks after status and headers have arrived.
pub trait Body: Send + 'static {
    /// Reads the next chunk or returns `None` at the end of the body.
    ///
    /// # Errors
    ///
    /// Returns [BodyError] when reading cannot continue.
    fn next(&mut self) -> Task<'_, Result<Option<Vec<u8>>, BodyError>>;
}

struct Complete(Option<Vec<u8>>);

impl Body for Complete {
    fn next(&mut self) -> Task<'_, Result<Option<Vec<u8>>, BodyError>> {
        Box::pin(async { Ok(self.0.take()) })
    }
}

/// Returns the server's HTTP status, headers and deferred body to the adapter.
pub struct Incoming {
    status: u16,
    headers: Vec<Header>,
    body: Box<dyn Body>,
}

impl Incoming {
    /// Couples a known HTTP response head with a body reader.
    pub fn new(status: u16, headers: Vec<Header>, body: impl Body) -> Self {
        Self {
            status,
            headers,
            body: Box::new(body),
        }
    }

    /// Couples a known HTTP response head with bytes already read by a client.
    pub fn complete(status: u16, headers: Vec<Header>, body: Vec<u8>) -> Self {
        Self::new(status, headers, Complete(Some(body)))
    }

    /// Returns the status before the body is read.
    pub fn status(&self) -> u16 {
        self.status
    }

    /// Borrows the original headers from the client.
    ///
    /// Treat header values as untrusted application data.
    pub fn headers(&self) -> &[Header] {
        &self.headers
    }

    /// Consumes the body up to a byte ceiling and an absolute Tokio deadline.
    ///
    /// Reading stops at the first chunk that would pass the ceiling.
    ///
    /// # Examples
    ///
    /// ```
    /// use std::time::Duration;
    ///
    /// use ganzir_http_client::BodyError;
    /// use ganzir_http_client_tokio::Incoming;
    /// use tokio::time::Instant;
    ///
    /// # #[tokio::main(flavor = "current_thread")]
    /// # async fn main() {
    /// let deadline = Instant::now() + Duration::from_secs(5);
    /// let answer = || Incoming::complete(200, vec![], b"sunny".to_vec());
    /// assert_eq!(answer().read_body(5, deadline).await, Ok(b"sunny".to_vec()));
    /// assert_eq!(answer().read_body(4, deadline).await, Err(BodyError::TooLarge));
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// Returns [BodyError] if the limit is exceeded, the stream fails or the
    /// deadline is reached.
    ///
    /// # Panics
    ///
    /// Panics when polled outside a Tokio runtime with time enabled.
    pub async fn read_body(
        mut self,
        ceiling: usize,
        deadline: Instant,
    ) -> Result<Vec<u8>, BodyError> {
        let mut bytes = Vec::new();
        loop {
            let next = tokio::time::timeout_at(deadline, self.body.next())
                .await
                .map_err(|_| BodyError::Deadline)??;
            let Some(chunk) = next else {
                return Ok(bytes);
            };
            if chunk.len() > ceiling.saturating_sub(bytes.len()) {
                return Err(BodyError::TooLarge);
            }
            bytes.extend(chunk);
            if Instant::now() >= deadline {
                return Err(BodyError::Deadline);
            }
        }
    }
}

/// Handles a 401 for the credentials used by one HTTP exchange.
pub type OnRejected = Box<dyn FnOnce() + Send>;

/// Resolves login references and completes outgoing requests inside the adapter.
///
/// Implementations must keep resolved values out of tracing and diagnostics.
/// A login may fetch a token asynchronously. It shares the HTTP Request's
/// deadline and must tolerate cancellation by dropping the future.
// design-basis:ganzir-http-client/logins-are-named-in-messages
pub trait Logins<L: Login>: Send + Sync + 'static {
    /// Completes the outgoing request at the original origin.
    ///
    /// The optional callback runs if this attempt receives an HTTP 401.
    ///
    /// # Errors
    ///
    /// Returns [LoginError] when the login cannot be applied.
    fn complete<'a>(
        &'a self,
        login: &'a L,
        request: LoginRequest<'a>,
    ) -> Task<'a, Result<Option<OnRejected>, LoginError>>;
}

/// Supplies no login credentials for an unauthenticated application.
#[derive(Debug, Default, Clone, Copy)]
pub struct NoLogins;

impl Logins<()> for NoLogins {
    fn complete<'a>(
        &'a self,
        _: &'a (),
        _: LoginRequest<'a>,
    ) -> Task<'a, Result<Option<OnRejected>, LoginError>> {
        Box::pin(async { Ok(None) })
    }
}

/// Borrows secret text for use inside a login.
pub trait SecretText {
    /// Returns the secret text. Keep it out of logs and Messages.
    fn secret_text(&self) -> &str;
}

impl<T: ganzir_config::Wipe + AsRef<str>> SecretText for ganzir_config::Secret<T> {
    fn secret_text(&self) -> &str {
        self.expose_secret().as_ref()
    }
}

/// Builds an HTTP plugin from a client, login source and explicit limits.
///
/// Pass an `Arc<C>` when sharing a client. The adapter retains the supplied
/// type and exposes it through [TokioAdapter::client].
pub fn plugin<L: Login, C: Client, A: Logins<L>>(
    client: C,
    logins: A,
    settings: Settings,
) -> Plugin<L, C, A> {
    (
        Http::default(),
        TokioAdapter {
            client: Arc::new(client),
            logins: Arc::new(logins),
            settings,
            active: BTreeMap::new(),
        },
    )
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    Preparing,
    Sent,
    Canceled,
    Finished,
}

/// Lets a client atomically commit one attempt while honoring cancellation.
///
/// For direct [Client] use, create a fresh permit with [Default] for each
/// attempt. The plugin supplies a deadline-bound permit.
///
/// # Examples
///
/// This client takes the permit for a change, and its server never answers.
/// Canceling the Request then no longer stops it, and once the time is up
/// the answer is that it may have been received.
///
/// ```
/// # use std::{borrow::Cow, convert::Infallible, sync::mpsc};
/// # use ganzir::{
/// #     Answer as Terminal, App, Logic, LogicDefinition, Out, RequestId, ShutdownRequested,
/// #     Started, Wiring,
/// # };
/// # use ganzir_run::{InstanceId, NoWitness};
/// # use ganzir_http_client::{Answer, Outcome, Request, Response, Settings, Uncertain, WireRequest};
/// # use ganzir_http_client_tokio::{Client, Dispatch, Incoming, NoLogins, SendError, Task, plugin};
/// # use tokio::sync::Notify;
/// # ganzir_macros::messages! {
/// #     enum Msg {
/// #         HttpRequest(Request<()>),
/// #         HttpResponse(Response<()>),
/// #         HttpOutcome(Outcome<()>),
/// #     }
/// # }
/// #[derive(Default)]
/// struct Unanswered {
///     sent: Notify,
/// }
///
/// impl Client for Unanswered {
///     fn send(
///         &self,
///         request: WireRequest,
///         dispatch: Dispatch,
///     ) -> Task<'_, Result<Incoming, SendError>> {
///         Box::pin(async move {
///             if request.method() == "POST" {
///                 assert!(dispatch.begin());
///                 self.sent.notify_one();
///                 std::future::pending::<()>().await;
///             }
///             // A read that is answered once the change has been sent.
///             self.sent.notified().await;
///             assert!(dispatch.begin());
///             Ok(Incoming::complete(204, vec![], vec![]))
///         })
///     }
/// }
/// # struct Caller {
/// #     change: Option<RequestId<Request<()>>>,
/// #     answer: mpsc::Sender<Option<Answer>>,
/// # }
/// # impl LogicDefinition for Caller {
/// #     type Command = Infallible;
/// #     type Outcome = Infallible;
/// #     fn name() -> Cow<'static, str> {
/// #         "caller".into()
/// #     }
/// # }
/// # impl Logic<Msg> for Caller {
/// #     fn wire(w: &mut Wiring<Self, Msg>) {
/// #         w.on(|this: &mut Self, _: &Started, out: &mut Out<Msg, Self>| {
/// #             let change = Request::new("POST", "https://example.com").with_timeout_ms(500);
/// #             this.change = Some(out.request(change));
/// #             let _ = out.request(Request::get("https://example.com"));
/// #         })
/// #         .on(
/// #             |this: &mut Self,
/// #              answer: Terminal<'_, Request<()>>,
/// #              id: RequestId<Request<()>>,
/// #              out: &mut Out<Msg, Self>| {
/// #                 if this.change != Some(id) {
/// #                     if let Some(change) = this.change {
/// #                         out.cancel(change);
/// #                     }
/// #                     return;
/// #                 }
/// #                 let _ = this.answer.send(match answer {
/// #                     Terminal::Response(response) => Some(response.answer().clone()),
/// #                     Terminal::Canceled(_) => None,
/// #                 });
/// #                 out.send(ShutdownRequested);
/// #             },
/// #         );
/// #     }
/// # }
/// # let (sender, answers) = mpsc::channel();
/// # let app = App::builder()
/// #     .add_plugin(plugin(Unanswered::default(), NoLogins, Settings::default()))
/// #     .add_plugin(Caller { change: None, answer: sender })
/// #     .build()
/// #     .map_err(|report| format!("{report:?}"))?;
/// # let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().build()?;
/// # let runtime = ganzir_tokio::MultiThread::try_from(runtime)?;
/// # let instance = InstanceId::from_seed(0);
/// # ganzir_tokio::run(runtime, app, Default::default(), &(), instance, &mut NoWitness);
/// # let canceled_after_it_was_sent = answers.recv()?;
/// assert_eq!(
///     canceled_after_it_was_sent,
///     Some(Answer::MayHaveBeenReceived(Uncertain::Deadline)),
/// );
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
// design-basis:ganzir-http-client/one-permit-decides-what-was-sent, design-basis:ganzir-http-client/the-answer-says-what-is-known
pub struct Dispatch {
    phase: Arc<Mutex<Phase>>,
    deadline: Option<Instant>,
}

impl Default for Dispatch {
    fn default() -> Self {
        Self {
            phase: Arc::new(Mutex::new(Phase::Preparing)),
            deadline: None,
        }
    }
}

impl Dispatch {
    /// Claims the permission to start transport work once.
    ///
    /// Returns false if cancellation, the deadline or an earlier claim
    /// consumed the permit. The client must leave the request unsent then.
    ///
    /// # Examples
    ///
    /// This client takes its permits too late: one after the Request was
    /// canceled, and one after its time was up. Both are refused, so it has to
    /// leave the requests unsent:
    ///
    /// ```
    /// # use std::{borrow::Cow, convert::Infallible, sync::mpsc, time::Duration};
    /// # use ganzir::{
    /// #     Answer as Terminal, App, Logic, LogicDefinition, Out, RequestId, ShutdownRequested,
    /// #     Started, Wiring,
    /// # };
    /// # use ganzir_run::{InstanceId, NoWitness};
    /// # use ganzir_http_client::{Answer, NeverSent, Outcome, Request, Response, Settings, WireRequest};
    /// # use ganzir_http_client_tokio::{Client, Dispatch, Incoming, NoLogins, SendError, Task, plugin};
    /// # use tokio::{sync::Notify, task::block_in_place};
    /// # ganzir_macros::messages! {
    /// #     enum Msg {
    /// #         HttpRequest(Request<()>),
    /// #         HttpResponse(Response<()>),
    /// #         HttpOutcome(Outcome<()>),
    /// #     }
    /// # }
    /// struct Slow {
    ///     waiting: Notify,
    ///     held: mpsc::Sender<Dispatch>,
    ///     permits: mpsc::Sender<bool>,
    /// }
    ///
    /// impl Client for Slow {
    ///     fn send(
    ///         &self,
    ///         request: WireRequest,
    ///         dispatch: Dispatch,
    ///     ) -> Task<'_, Result<Incoming, SendError>> {
    ///         Box::pin(async move {
    ///             match request.url() {
    ///                 // Another thread will take the permit, after the Request is canceled.
    ///                 "https://example.com/canceled" => {
    ///                     let _ = self.held.send(dispatch);
    ///                     self.waiting.notify_one();
    ///                 }
    ///                 // This thread is busy until the time is up.
    ///                 "https://example.com/late" => {
    ///                     block_in_place(|| std::thread::sleep(Duration::from_millis(600)));
    ///                     let _ = self.permits.send(dispatch.begin());
    ///                 }
    ///                 // A read that is answered once the first Request is waiting.
    ///                 _ => {
    ///                     self.waiting.notified().await;
    ///                     assert!(dispatch.begin());
    ///                     return Ok(Incoming::complete(204, vec![], vec![]));
    ///                 }
    ///             }
    ///             std::future::pending().await
    ///         })
    ///     }
    /// }
    /// # struct Caller {
    /// #     change: Option<RequestId<Request<()>>>,
    /// #     late: Option<RequestId<Request<()>>>,
    /// #     left: u8,
    /// #     canceled: mpsc::Sender<bool>,
    /// #     answer: mpsc::Sender<Option<Answer>>,
    /// # }
    /// # impl LogicDefinition for Caller {
    /// #     type Command = Infallible;
    /// #     type Outcome = Infallible;
    /// #     fn name() -> Cow<'static, str> {
    /// #         "caller".into()
    /// #     }
    /// # }
    /// # impl Logic<Msg> for Caller {
    /// #     fn wire(w: &mut Wiring<Self, Msg>) {
    /// #         w.on(|this: &mut Self, _: &Started, out: &mut Out<Msg, Self>| {
    /// #             this.change = Some(out.request(Request::new("POST", "https://example.com/canceled")));
    /// #             let late = Request::new("POST", "https://example.com/late").with_timeout_ms(500);
    /// #             this.late = Some(out.request(late));
    /// #             let _ = out.request(Request::get("https://example.com/started"));
    /// #         })
    /// #         .on(
    /// #             |this: &mut Self,
    /// #              answer: Terminal<'_, Request<()>>,
    /// #              id: RequestId<Request<()>>,
    /// #              out: &mut Out<Msg, Self>| {
    /// #                 if this.change == Some(id) {
    /// #                     let _ = this.canceled.send(matches!(answer, Terminal::Canceled(_)));
    /// #                 } else if this.late == Some(id) {
    /// #                     let _ = this.answer.send(match answer {
    /// #                         Terminal::Response(response) => Some(response.answer().clone()),
    /// #                         Terminal::Canceled(_) => None,
    /// #                     });
    /// #                 } else {
    /// #                     if let Some(change) = this.change {
    /// #                         out.cancel(change);
    /// #                     }
    /// #                     return;
    /// #                 }
    /// #                 this.left -= 1;
    /// #                 if this.left == 0 {
    /// #                     out.send(ShutdownRequested);
    /// #                 }
    /// #             },
    /// #         );
    /// #     }
    /// # }
    /// # let (cancel, canceled) = mpsc::channel();
    /// # let (hold, held) = mpsc::channel();
    /// # let (permits, taken) = mpsc::channel();
    /// # let (sender, answers) = mpsc::channel();
    /// # let client = Slow { waiting: Notify::new(), held: hold, permits };
    /// # let caller = Caller { change: None, late: None, left: 2, canceled: cancel, answer: sender };
    /// # let app = App::builder()
    /// #     .add_plugin(plugin(client, NoLogins, Settings::default()))
    /// #     .add_plugin(caller)
    /// #     .build()
    /// #     .map_err(|report| format!("{report:?}"))?;
    /// # let runtime = tokio::runtime::Builder::new_multi_thread()
    /// #     .enable_all()
    /// #     .build()?;
    /// # let runtime = ganzir_tokio::MultiThread::try_from(runtime)?;
    /// # let instance = InstanceId::from_seed(0);
    /// # ganzir_tokio::run(runtime, app, Default::default(), &(), instance, &mut NoWitness);
    /// # let (canceled, late) = (canceled.recv()?, answers.recv()?);
    /// # let (after_cancel, after_deadline) = (held.recv()?.begin(), taken.recv()?);
    /// assert!(canceled && !after_cancel);
    /// assert_eq!(late, Some(Answer::NeverSent(NeverSent::Deadline)));
    /// assert!(!after_deadline);
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn begin(&self) -> bool {
        let mut phase = lock(&self.phase);
        if *phase != Phase::Preparing
            || self
                .deadline
                .is_some_and(|deadline| Instant::now() >= deadline)
        {
            return false;
        }
        *phase = Phase::Sent;
        true
    }
}

struct Active {
    task: JoinHandle<()>,
    phase: Arc<Mutex<Phase>>,
}

impl Drop for Active {
    fn drop(&mut self) {
        self.task.abort();
    }
}

fn lock(phase: &Mutex<Phase>) -> MutexGuard<'_, Phase> {
    phase
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Performs HTTP effects while retaining the application's concrete client.
pub struct TokioAdapter<L: Login, C, A> {
    client: Arc<C>,
    logins: Arc<A>,
    settings: Settings,
    active: BTreeMap<RequestId<Request<L>>, Active>,
}

impl<L: Login, C, A> TokioAdapter<L, C, A> {
    /// Borrows the client supplied when constructing the plugin.
    pub fn client(&self) -> &C {
        &self.client
    }
}

impl<L: Login, C: Client, A: Logins<L>> Adapter for TokioAdapter<L, C, A> {
    type Ecosystem = Tokio;
    type Command = Command<L>;
    type Outcome = Outcome<L>;

    fn execute(&mut self, command: Command<L>, cx: &mut TokioCx<Outcome<L>>) {
        match command {
            Command::Start { id, request } => {
                let start = Instant::now();
                let exchange = Exchange::new(request, self.settings);
                let phase = Arc::new(Mutex::new(Phase::Preparing));
                let client = Arc::clone(&self.client);
                let logins = Arc::clone(&self.logins);
                let state = Arc::clone(&phase);
                let reporter = cx.reporter();
                let task = cx.handle().spawn(async move {
                    let result = AssertUnwindSafe(run(exchange, &*client, &*logins, start, &state))
                        .catch_unwind()
                        .await;
                    let response = {
                        let mut current = lock(&state);
                        if *current == Phase::Canceled {
                            return;
                        }
                        let response = result
                            .unwrap_or_else(|_| Response::adapter_failed(*current == Phase::Sent));
                        *current = Phase::Finished;
                        response
                    };
                    // A subscriber must not be able to suppress the terminal Outcome.
                    let _ = std::panic::catch_unwind(AssertUnwindSafe(|| {
                        tracing::debug!(?response, "HTTP Request completed");
                    }));
                    reporter.report(Outcome {
                        id,
                        event: Event::Finished(Box::new(response)),
                    });
                });
                self.active.insert(id, Active { task, phase });
            }
            Command::Cancel { id, after_send } => {
                let Some(active) = self.active.get(&id) else {
                    return;
                };
                {
                    let mut phase = lock(&active.phase);
                    if *phase != Phase::Preparing && !(*phase == Phase::Sent && after_send) {
                        return;
                    }
                    *phase = Phase::Canceled;
                }
                if let Some(mut active) = self.active.remove(&id) {
                    active.task.abort();
                    let reporter = cx.reporter();
                    cx.handle().spawn(async move {
                        let _ = (&mut active.task).await;
                        reporter.report(Outcome {
                            id,
                            event: Event::Stopped,
                        });
                    });
                }
            }
            Command::Finish(id) => {
                self.active.remove(&id);
            }
            Command::Advance { .. } => {}
        }
    }
}

/// Completes one Request without the plugin and returns its answer.
///
/// Use it inside an adapter whose answer must stay out of Messages, such as
/// one that holds a new credential. It performs at most one exchange, under
/// the plugin's login, deadline and body rules. A redirect is an answer, and
/// [Response::redirect_request] builds the next Request. Nothing is written
/// to tracing. Dropping the future abandons the exchange, even when sending
/// has begun.
///
/// # Examples
///
/// ```
/// use ganzir_http_client::{Answer, Request, Settings, WireRequest};
/// use ganzir_http_client_tokio::{Client, Dispatch, Incoming, NoLogins, SendError, Task, exchange};
///
/// /// Stands in for a client the application shares with the plugin.
/// struct Fixed;
///
/// impl Client for Fixed {
///     fn send(&self, _: WireRequest, dispatch: Dispatch) -> Task<'_, Result<Incoming, SendError>> {
///         Box::pin(async move {
///             assert!(dispatch.begin());
///             Ok(Incoming::complete(200, vec![], b"sunny".to_vec()))
///         })
///     }
/// }
///
/// # let runtime = tokio::runtime::Builder::new_current_thread().enable_time().build()?;
/// # runtime.block_on(async {
/// let request = Request::get("https://weather.example/today");
/// let response = exchange(&Fixed, &NoLogins, request, Settings::default()).await;
/// assert!(matches!(response.answer(), Answer::Answered { status: 200, .. }));
/// # });
/// # Ok::<(), std::io::Error>(())
/// ```
///
/// # Panics
///
/// Panics if the client, the login source or the login's `redact` does, and
/// when polled outside a Tokio runtime with time enabled.
pub async fn exchange<L: Login, C: Client + ?Sized, A: Logins<L>>(
    client: &C,
    logins: &A,
    request: Request<L>,
    settings: Settings,
) -> Response<L> {
    let phase = Arc::new(Mutex::new(Phase::Preparing));
    let exchange = Exchange::new(request, settings);
    run(exchange, client, logins, Instant::now(), &phase).await
}

async fn run<L: Login>(
    exchange: Exchange<L>,
    client: &(impl Client + ?Sized),
    logins: &impl Logins<L>,
    start: Instant,
    phase: &Arc<Mutex<Phase>>,
) -> Response<L> {
    let duration = Duration::from_millis(exchange.timeout_ms());
    let deadline = start
        .checked_add(duration)
        .unwrap_or_else(|| start + Duration::from_secs(365 * 24 * 60 * 60));

    let Some(mut wire) = exchange.wire() else {
        return exchange.never_sent(NeverSent::InvalidRequest);
    };
    if Instant::now() >= deadline {
        return exchange.never_sent(NeverSent::Deadline);
    }
    let on_rejected = if let Some(login) = exchange.login() {
        let completion = logins.complete(login, exchange.login_request(&mut wire));
        match tokio::time::timeout_at(deadline, completion).await {
            Ok(Ok(on_rejected)) => on_rejected,
            Ok(Err(reason)) => return exchange.never_sent(NeverSent::LoginFailed(reason)),
            Err(_) => return exchange.never_sent(NeverSent::Deadline),
        }
    } else {
        None
    };
    if let Err(reason) = Exchange::<L>::prepare(&mut wire) {
        return exchange.never_sent(reason);
    }
    let dispatch = Dispatch {
        phase: Arc::clone(phase),
        deadline: Some(deadline),
    };
    let mut incoming =
        match tokio::time::timeout_at(deadline, client.send(wire.clone(), dispatch)).await {
            Ok(Ok(value)) => value,
            Ok(Err(SendError::NeverSent(reason))) => return exchange.never_sent(reason),
            Ok(Err(SendError::MayHaveBeenReceived(reason))) => return exchange.uncertain(reason),
            Err(_) => {
                // A client on another executor may be claiming the permit.
                if *lock(phase) == Phase::Sent {
                    return exchange.uncertain(Uncertain::Deadline);
                }
                return exchange.never_sent(NeverSent::Deadline);
            }
        };
    if incoming.status == 401
        && let Some(on_rejected) = on_rejected
    {
        on_rejected();
    }
    let status = incoming.status;
    let headers = std::mem::take(&mut incoming.headers);
    let body = incoming
        .read_body(exchange.max_body_bytes(), deadline)
        .await;
    exchange.receive(&wire, WireResponse::new(status, headers, body))
}
