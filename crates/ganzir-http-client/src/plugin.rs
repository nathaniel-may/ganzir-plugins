//! Connect Requests, adapter effects, cancellation and Stopping Holds.

use alloc::{borrow::Cow, boxed::Box, collections::BTreeMap};
use core::fmt;
use ganzir::{
    Contains, HoldKey, Kind, Logic, LogicDefinition, Message, Messages, Out, Reply, RequestId,
    Stopping, Wiring,
};

use crate::{Login, Request, Response};

/// An effect requested of the HTTP adapter.
pub enum Command<L: Login> {
    /// Start the deadline and prepare the HTTP exchange.
    Start {
        /// Identifies this Request for adapter events and cancellation.
        id: RequestId<Request<L>>,
        /// Supplies the HTTP operation.
        request: Request<L>,
    },
    /// Stop pending work if still safe to stop.
    Cancel {
        /// Identifies the work to stop.
        id: RequestId<Request<L>>,
        /// Allows stopping even if sending has started.
        after_send: bool,
    },
    /// Releases adapter state once the Request has a terminal answer.
    Finish(RequestId<Request<L>>),
    /// Advances a scheduled adapter step if the Request is still active.
    Advance {
        /// Identifies the work to advance.
        id: RequestId<Request<L>>,
        /// Identifies the adapter's scheduled step.
        step: u64,
    },
}

impl<L: Login> fmt::Debug for Command<L> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Start { id, request } => f.debug_tuple("Start").field(id).field(request).finish(),
            Self::Cancel { id, after_send } => {
                f.debug_tuple("Cancel").field(id).field(after_send).finish()
            }
            Self::Finish(id) => f.debug_tuple("Finish").field(id).finish(),
            Self::Advance { id, step } => f.debug_tuple("Advance").field(id).field(step).finish(),
        }
    }
}

/// An adapter observation about one HTTP Request.
#[derive(Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[cfg_attr(feature = "serde", serde(bound(serialize = "")))]
pub enum Event<L: Login> {
    /// The Request has an HTTP answer.
    Finished(Box<Response<L>>),
    /// The adapter stopped the Request and will dispatch no further exchanges.
    Stopped,
    /// A previously scheduled adapter step is due.
    Ready(u64),
}

/// Carries the adapter's observation without exposing credentials.
#[derive(Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[cfg_attr(feature = "serde", serde(bound(serialize = "")))]
pub struct Outcome<L: Login> {
    /// Identifies the corresponding Request.
    pub id: RequestId<Request<L>>,
    /// Supplies the adapter's observation.
    pub event: Event<L>,
}

impl<L: Login> fmt::Debug for Event<L> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Finished(response) => f.debug_tuple("Finished").field(response).finish(),
            Self::Stopped => f.write_str("Stopped"),
            Self::Ready(step) => f.debug_tuple("Ready").field(step).finish(),
        }
    }
}

impl<L: Login> fmt::Debug for Outcome<L> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Outcome")
            .field("id", &self.id)
            .field("event", &self.event)
            .finish()
    }
}

impl<L: Login> Message for Outcome<L> {
    const NAME: &'static str = "HttpOutcome";
    const KIND: Kind = Kind::Outcome;
    type Paired = Self;
}
impl<L: Login> ganzir::Outcome for Outcome<L> {}

struct Pending<L: Login> {
    reply: Reply<Request<L>>,
    mutation: bool,
}

/// Routes HTTP Requests and settles outstanding work during Stopping.
///
/// On cancellation, a read may be stopped after sending. If a write ends
/// with [ganzir::Canceled::Stopped], sending never began. An in-flight write
/// continues to its HTTP answer or deadline. On entering Stopping, the
/// same rules apply to all pending Requests. Requests arriving during
/// Stopping are served while that phase remains open.
// design-basis:ganzir-http-client/a-sent-change-is-waited-for, design-basis:ganzir-http-client/one-request-is-one-exchange
pub struct Http<L: Login = ()> {
    pending: BTreeMap<RequestId<Request<L>>, Pending<L>>,
    stopping: bool,
    hold: Option<HoldKey>,
}

impl<L: Login> Default for Http<L> {
    fn default() -> Self {
        Self {
            pending: BTreeMap::new(),
            stopping: false,
            hold: None,
        }
    }
}

trait Used<L: Login>:
    Messages + Contains<Request<L>> + Contains<Response<L>> + Contains<Outcome<L>>
{
}
impl<L: Login, M> Used<L> for M where
    M: Messages + Contains<Request<L>> + Contains<Response<L>> + Contains<Outcome<L>>
{
}

impl<L: Login> LogicDefinition for Http<L> {
    type Command = Command<L>;
    type Outcome = Outcome<L>;

    fn name() -> Cow<'static, str> {
        "http-client".into()
    }
}

impl<L: Login, M: Used<L>> Logic<M> for Http<L> {
    fn wire(w: &mut Wiring<Self, M>) {
        w.on(Self::request)
            .on(Self::cancel)
            .on(Self::stopping)
            .on(Self::outcome);
    }
}

impl<L: Login> Http<L> {
    fn request<M: Used<L>>(
        &mut self,
        request: &Request<L>,
        reply: Reply<Request<L>>,
        out: &mut Out<M, Self>,
    ) {
        let id = reply.id();
        self.pending.insert(
            id,
            Pending {
                reply,
                mutation: request.may_change(),
            },
        );
        self.ensure_hold(out);
        out.command(Command::Start {
            id,
            request: request.clone(),
        });
    }

    fn cancel<M: Used<L>>(&mut self, reply: Reply<Request<L>>, out: &mut Out<M, Self>) {
        if let Some(pending) = self.pending.get(&reply.id()) {
            out.command(Command::Cancel {
                id: reply.id(),
                after_send: !pending.mutation,
            });
        }
    }

    fn stopping<M: Used<L>>(&mut self, _: &Stopping, out: &mut Out<M, Self>) {
        self.stopping = true;
        self.ensure_hold(out);
        for (id, pending) in &self.pending {
            out.command(Command::Cancel {
                id: *id,
                after_send: !pending.mutation,
            });
        }
    }

    fn ensure_hold<M: Used<L>>(&mut self, out: &mut Out<M, Self>) {
        if self.stopping && !self.pending.is_empty() && self.hold.is_none() {
            self.hold = out.hold("HTTP Requests in flight");
        }
    }

    fn outcome<M: Used<L>>(&mut self, outcome: &Outcome<L>, out: &mut Out<M, Self>) {
        if let Event::Ready(step) = &outcome.event {
            if self.pending.contains_key(&outcome.id) {
                out.command(Command::Advance {
                    id: outcome.id,
                    step: *step,
                });
            }
            return;
        }
        let Some(pending) = self.pending.remove(&outcome.id) else {
            return;
        };
        match &outcome.event {
            Event::Finished(response) => out.respond(pending.reply, (**response).clone()),
            Event::Stopped => out.stopped(pending.reply),
            Event::Ready(_) => {}
        }
        out.command(Command::Finish(outcome.id));
        if self.pending.is_empty()
            && let Some(hold) = self.hold.take()
        {
            out.release(hold);
        }
    }
}
