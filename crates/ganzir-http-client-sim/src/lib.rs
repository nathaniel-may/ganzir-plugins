//! Run the HTTP plugin against a scripted network using Ganzir virtual time.
//!
//! Queue [Route]s for several hosts on one [Network]. The network records
//! attempts, server receipts and the time at which a server action lands.
//! Login completion and answer recording share the same rules as a live adapter.
//!
//! A [`Route`] answers one exchange. Set its delays to model a slow head,
//! slow body, or delayed effect. Use [`Plan::ConnectionFailed`] to simulate a
//! failure before sending. Check [`Network::attempts`] for what went out
//! and [`Network::received`] for what reached a destination.
//!
//! If your login source attaches credentials on Tokio, extract the request
//! edits into a function and call it from both implementations. The simulated
//! [`Logins`] receives the same login request with an in-memory test
//! credential and completes synchronously.
//!
#![doc = include_str!("example.md")]
#![forbid(unsafe_code)]
#![deny(missing_docs, rustdoc::broken_intra_doc_links)]

use std::{
    cell::RefCell,
    collections::{BTreeMap, VecDeque},
    rc::Rc,
};

use ganzir::{Adapter, RequestId};
use ganzir_ecosystem_sim::{Sim, SimCx, VirtualTime};
use ganzir_http_client::{
    BodyError, Command, ConnectionFailure, Event, Exchange, Http, Login, LoginRequest, NeverSent,
    Outcome, Request, Settings, Uncertain, WireRequest,
};
pub use ganzir_http_client::{LoginError, WireResponse};

/// Handles a 401 for the credentials used by one simulated exchange.
pub type OnRejected = Box<dyn FnOnce()>;

/// Supplies a deterministic login implementation to the simulated adapter.
pub trait Logins<L: Login>: 'static {
    /// Returns the time to resolve the login before completion runs.
    fn delay_ms(&self, _login: &L) -> u64 {
        0
    }

    /// Completes an outgoing request and optionally handles a 401 for this attempt.
    ///
    /// # Errors
    ///
    /// Returns [LoginError] when the login cannot be applied.
    fn complete(
        &self,
        login: &L,
        request: LoginRequest<'_>,
    ) -> Result<Option<OnRejected>, LoginError>;
}

impl<L: Login, F> Logins<L> for F
where
    F: Fn(&L, LoginRequest<'_>) -> Result<Option<OnRejected>, LoginError> + 'static,
{
    fn complete(
        &self,
        login: &L,
        request: LoginRequest<'_>,
    ) -> Result<Option<OnRejected>, LoginError> {
        self(login, request)
    }
}

/// Allows Requests with no login to run without a login implementation.
#[derive(Debug, Default, Clone, Copy)]
pub struct NoLogins;

impl Logins<()> for NoLogins {
    fn complete(&self, _: &(), _: LoginRequest<'_>) -> Result<Option<OnRejected>, LoginError> {
        Ok(None)
    }
}

/// Determines what happens on one matching HTTP attempt.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub enum Plan {
    /// A server accepted the request and returns a status, headers and body.
    Answer(WireResponse),
    /// The transport refused the connection before anything reached the server.
    RefuseConnection,
    /// Connection setup failed for the given reason before sending the request.
    ConnectionFailed(ConnectionFailure),
    /// The connection was lost before any status was received.
    Lost {
        /// Whether the request reached the server before the connection was lost.
        received: bool,
    },
}

type Respond = Box<dyn FnOnce(&[Attempt], VirtualTime) -> Plan>;

/// Matches one wire attempt and describes its virtual-time behavior.
///
/// Among matches, the first queued route wins. Each match consumes the route.
pub struct Route {
    matches: Rc<dyn Fn(&WireRequest) -> bool>,
    respond: Respond,
    headers_ms: u64,
    body_ms: u64,
    action_ms: Option<u64>,
}

struct Dispatch {
    plan: Plan,
    headers_ms: u64,
    body_ms: u64,
}

impl Route {
    /// Creates a route that answers immediately and records no server action.
    ///
    /// A matcher can inspect earlier receipts or queue routes on the network.
    /// Newly queued routes become eligible on the next attempt.
    pub fn new(matches: impl Fn(&WireRequest) -> bool + 'static, plan: Plan) -> Self {
        Self::responding(matches, |_, _| plan)
    }

    /// Chooses a response at dispatch using earlier attempts and the current virtual time.
    ///
    /// Use the attempts' action times to model a read of state changed by an earlier write.
    pub fn responding(
        matches: impl Fn(&WireRequest) -> bool + 'static,
        respond: impl FnOnce(&[Attempt], VirtualTime) -> Plan + 'static,
    ) -> Self {
        Self {
            matches: Rc::new(matches),
            respond: Box::new(respond),
            headers_ms: 0,
            body_ms: 0,
            action_ms: None,
        }
    }

    /// Sets the delay until response headers, refusal or a lost connection.
    #[must_use]
    pub fn after_ms(mut self, milliseconds: u64) -> Self {
        self.headers_ms = milliseconds;
        self
    }

    /// Sets the delay from receiving headers to finishing the body.
    #[must_use]
    pub fn with_body_delay(mut self, milliseconds: u64) -> Self {
        self.body_ms = milliseconds;
        self
    }

    /// Schedules a server-side action relative to receipt, even after client timeout.
    #[must_use]
    pub fn act_after_ms(mut self, milliseconds: u64) -> Self {
        self.action_ms = Some(milliseconds);
        self
    }
}

/// Records one attempt from the network's perspective.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Attempt {
    /// Time at which the adapter tried to send the request.
    pub at: VirtualTime,
    /// Wire data, including credentials, for assertions in tests.
    pub wire: WireRequest,
    /// Whether a server received the request.
    pub received: bool,
    /// When an accepted request's scheduled action lands, if any.
    pub action_at: Option<VirtualTime>,
}

#[derive(Default)]
struct Script {
    routes: RefCell<VecDeque<Route>>,
    attempts: RefCell<Vec<Attempt>>,
}

/// Shares scripted routes and observations across hosts and the simulation test.
///
/// An unmatched attempt is recorded without a server receipt and loses its
/// connection. Use [Self::attempts] to detect unexpected traffic in tests.
#[derive(Clone, Default)]
pub struct Network(Rc<Script>);

impl Network {
    /// Queues a single-use route for an application request.
    pub fn push(&self, route: Route) {
        self.0.routes.borrow_mut().push_back(route);
    }

    /// Returns attempts, including ones that never reached their server.
    pub fn attempts(&self) -> Vec<Attempt> {
        self.0.attempts.borrow().clone()
    }

    /// Returns only the attempts received by the specified URL origin.
    pub fn received(&self, origin: &str) -> Vec<Attempt> {
        self.0
            .attempts
            .borrow()
            .iter()
            .filter(|attempt| attempt.received && attempt.wire.origin() == origin)
            .cloned()
            .collect()
    }

    fn dispatch(&self, wire: &WireRequest, at: VirtualTime) -> Dispatch {
        let queued = self.0.routes.borrow().len();
        let index = (0..queued).find(|&index| {
            let matches = self
                .0
                .routes
                .borrow()
                .get(index)
                .map(|route| Rc::clone(&route.matches));
            matches.is_some_and(|matches| matches(wire))
        });
        let Route {
            respond,
            headers_ms,
            body_ms,
            action_ms,
            ..
        } = index
            .and_then(|index| self.0.routes.borrow_mut().remove(index))
            .unwrap_or_else(|| Route::new(|_| false, Plan::Lost { received: false }));
        let plan = respond(&self.0.attempts.borrow(), at);
        let received = matches!(plan, Plan::Answer(_) | Plan::Lost { received: true });
        self.0.attempts.borrow_mut().push(Attempt {
            at,
            wire: wire.clone(),
            received,
            action_at: action_ms
                .filter(|_| received)
                .map(|ms| VirtualTime(at.0.saturating_add(ms))),
        });
        Dispatch {
            plan,
            headers_ms,
            body_ms,
        }
    }
}

/// Builds a deterministic HTTP plugin with a scripted network and explicit limits.
pub fn plugin<L: Login, A: Logins<L>>(
    network: Network,
    logins: A,
    settings: Settings,
) -> (Http<L>, SimAdapter<L, A>) {
    (
        Http::default(),
        SimAdapter {
            network,
            logins,
            settings,
            active: BTreeMap::new(),
        },
    )
}

/// Drives HTTP exchanges with virtual time and the supplied script.
pub struct SimAdapter<L: Login, A> {
    network: Network,
    logins: A,
    settings: Settings,
    active: BTreeMap<RequestId<Request<L>>, Active<L>>,
}

impl<L: Login, A> SimAdapter<L, A> {
    /// Borrows the simulated network shared by this adapter.
    pub fn network(&self) -> &Network {
        &self.network
    }
}

struct Active<L: Login> {
    exchange: Exchange<L>,
    deadline: u64,
    step: u64,
    sent: bool,
    next: Next,
}

enum Next {
    Prepare,
    BeforeSendDeadline,
    Headers(WireRequest, Dispatch, Option<OnRejected>),
    AfterSendDeadline,
    Body(WireRequest, WireResponse),
}

impl<L: Login, A: Logins<L>> Adapter for SimAdapter<L, A> {
    type Ecosystem = Sim;
    type Command = Command<L>;
    type Outcome = Outcome<L>;

    fn execute(&mut self, command: Command<L>, cx: &mut SimCx<Outcome<L>>) {
        match command {
            Command::Start { id, request } => {
                let now = cx.now().0;
                let exchange = Exchange::new(request, self.settings);
                let deadline = now.saturating_add(exchange.timeout_ms());
                let mut active = Active {
                    exchange,
                    deadline,
                    step: 0,
                    sent: false,
                    next: Next::Prepare,
                };
                self.prepare(id, &mut active, cx);
                self.active.insert(id, active);
            }
            Command::Cancel { id, after_send } => {
                if self
                    .active
                    .get(&id)
                    .is_some_and(|active| !active.sent || after_send)
                {
                    self.active.remove(&id);
                    cx.submit_now(Outcome {
                        id,
                        event: Event::Stopped,
                    });
                }
            }
            Command::Finish(id) => {
                self.active.remove(&id);
            }
            Command::Advance { id, step } => {
                if self
                    .active
                    .get(&id)
                    .is_some_and(|active| active.step == step)
                    && let Some(active) = self.active.remove(&id)
                {
                    self.advance(id, active, cx);
                }
            }
        }
    }
}

impl<L: Login, A: Logins<L>> SimAdapter<L, A> {
    fn prepare(
        &self,
        id: RequestId<Request<L>>,
        active: &mut Active<L>,
        cx: &mut SimCx<Outcome<L>>,
    ) {
        let at = cx.now().0.saturating_add(
            active
                .exchange
                .login()
                .map_or(0, |login| self.logins.delay_ms(login)),
        );
        active.next = if at < active.deadline {
            Next::Prepare
        } else {
            Next::BeforeSendDeadline
        };
        schedule(id, active, at, cx);
    }

    fn advance(
        &mut self,
        id: RequestId<Request<L>>,
        mut active: Active<L>,
        cx: &mut SimCx<Outcome<L>>,
    ) {
        match std::mem::replace(&mut active.next, Next::Prepare) {
            Next::Prepare => {
                let Some(mut wire) = active.exchange.wire() else {
                    return finish(
                        id,
                        active.exchange.never_sent(NeverSent::InvalidRequest),
                        cx,
                    );
                };
                let completion = active.exchange.login().cloned().map_or(Ok(None), |login| {
                    self.logins
                        .complete(&login, active.exchange.login_request(&mut wire))
                });
                let on_rejected = match completion {
                    Ok(on_rejected) => on_rejected,
                    Err(reason) => {
                        return finish(
                            id,
                            active.exchange.never_sent(NeverSent::LoginFailed(reason)),
                            cx,
                        );
                    }
                };
                if let Err(reason) = Exchange::<L>::prepare(&mut wire) {
                    return finish(id, active.exchange.never_sent(reason), cx);
                }
                active.sent = true;
                let route = self.network.dispatch(&wire, cx.now());
                let at = cx.now().0.saturating_add(route.headers_ms);
                active.next = if at < active.deadline {
                    Next::Headers(wire, route, on_rejected)
                } else {
                    Next::AfterSendDeadline
                };
                schedule(id, &mut active, at, cx);
            }
            Next::BeforeSendDeadline => {
                return finish(id, active.exchange.never_sent(NeverSent::Deadline), cx);
            }
            Next::AfterSendDeadline => {
                return finish(id, active.exchange.uncertain(Uncertain::Deadline), cx);
            }
            Next::Headers(wire, route, on_rejected) => match route.plan {
                Plan::Answer(response) => {
                    if response.status() == 401
                        && let Some(on_rejected) = on_rejected
                    {
                        on_rejected();
                    }
                    let at = cx.now().0.saturating_add(route.body_ms);
                    let response = if at >= active.deadline {
                        response.with_body_error(BodyError::Deadline)
                    } else {
                        response
                    };
                    active.next = Next::Body(wire, response);
                    schedule(id, &mut active, at, cx);
                }
                Plan::RefuseConnection => {
                    return finish(
                        id,
                        active.exchange.never_sent(NeverSent::NoConnection(
                            ConnectionFailure::ConnectionRefused,
                        )),
                        cx,
                    );
                }
                Plan::ConnectionFailed(reason) => {
                    return finish(
                        id,
                        active.exchange.never_sent(NeverSent::NoConnection(reason)),
                        cx,
                    );
                }
                Plan::Lost { .. } => {
                    return finish(id, active.exchange.uncertain(Uncertain::ConnectionLost), cx);
                }
            },
            Next::Body(wire, response) => {
                return finish(id, active.exchange.receive(&wire, response), cx);
            }
        }
        self.active.insert(id, active);
    }
}

fn schedule<L: Login>(
    id: RequestId<Request<L>>,
    active: &mut Active<L>,
    at: u64,
    cx: &mut SimCx<Outcome<L>>,
) {
    active.step += 1;
    cx.schedule_at(
        VirtualTime(at.min(active.deadline)),
        Outcome {
            id,
            event: Event::Ready(active.step),
        },
    );
}

fn finish<L: Login>(
    id: RequestId<Request<L>>,
    response: ganzir_http_client::Response<L>,
    cx: &mut SimCx<Outcome<L>>,
) {
    cx.submit_now(Outcome {
        id,
        event: Event::Finished(Box::new(response)),
    });
}
