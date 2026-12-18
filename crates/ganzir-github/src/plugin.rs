//! Execute typed operations using HTTP Requests and timers.

use alloc::{
    borrow::Cow,
    collections::BTreeMap,
    format,
    string::{String, ToString},
    vec::Vec,
};
use core::convert::Infallible;
use ganzir::{
    Answer, Canceled, Contains, HoldKey, Logic, LogicDefinition, Messages, Out, Reply, RequestId,
    Stopping, Wiring,
};
use ganzir_http_client::{BodyError, Header, LoginError, NeverSent, Uncertain};
use ganzir_time::{Instant, TimerFired, TimerRequested, When};

use crate::{
    Failure, HttpAnswer, HttpCall, Login, Mode, Operation, Permissions, Repository, Request,
    Response, Step,
};

/// The deadline and observation schedule shared by the operation plugins.
#[derive(Debug, Clone)]
pub struct Timing {
    /// Maximum time allowed for a Request, including read-back.
    pub request_ms: u64,
    /// Maximum time allowed for one HTTP Request, including login completion.
    pub call_ms: u64,
    /// Delays before successive observations, measured after the previous probe.
    pub probes_ms: Vec<u64>,
}

impl Default for Timing {
    fn default() -> Self {
        Self {
            request_ms: 24_000,
            call_ms: 10_000,
            probes_ms: alloc::vec![0, 1_000, 2_000, 4_000],
        }
    }
}

/// The HTTP endpoint, User-Agent and timing shared across operation plugins.
#[derive(Debug, Clone)]
pub struct Settings {
    base_url: Option<String>,
    user_agent: String,
    timing: Timing,
}

impl Settings {
    /// Uses an absolute API base URL and the application's User-Agent.
    ///
    /// Use an HTTP or HTTPS URL with an optional GitHub Enterprise API path
    /// prefix. An invalid base URL, including one with a query or fragment,
    /// causes operations to fail with [Failure::Unavailable] before sending.
    /// The default timing allows 24 seconds overall and 10 per HTTP Request.
    pub fn new(base_url: impl Into<String>, user_agent: impl Into<String>) -> Self {
        let base = base_url.into();
        let base_url = if base.contains(['?', '#', '\\']) || has_unescaped_url_bytes(&base) {
            None
        } else {
            ganzir_http_client::WireRequest::new("GET", &base, Vec::new(), Vec::new())
                .ok()
                .map(|wire| wire.url().trim_end_matches('/').into())
        };
        Self {
            base_url,
            user_agent: user_agent.into(),
            timing: Timing::default(),
        }
    }

    /// Sets the Request and observation timing.
    pub fn with_timing(mut self, timing: Timing) -> Self {
        self.timing = timing;
        self
    }
}

#[derive(Clone, Copy)]
enum Purpose {
    Read,
    Mutation,
    Observe,
    Verify,
    Explain,
}

struct Call {
    request: HttpCall,
    purpose: Purpose,
}

#[derive(Clone, Copy)]
enum Wake {
    Sample { delay: u64 },
    ObserveAt(Instant),
}

impl Wake {
    fn when(self) -> When {
        match self {
            Self::Sample { .. } => When::After(0),
            Self::ObserveAt(at) => When::At(at),
        }
    }
}

enum Phase<L: ganzir_http_client::Login> {
    Waiting(RequestId<TimerRequested>, Call, Wake),
    Calling(RequestId<ganzir_http_client::Request<L>>, Call),
    Transition,
}

type CallId<O> = RequestId<Request<O>>;
type ResultOf<O> =
    <<O as Operation>::Mode as Mode>::Answer<<O as Operation>::Output, <O as Operation>::Refusal>;

struct Pending<O: Operation, L: ganzir_http_client::Login> {
    reply: Reply<Request<O>>,
    operation: O,
    repo: Repository,
    permissions: Permissions,
    state: O::State,
    phase: Phase<L>,
    deadline: Option<(Instant, RequestId<TimerRequested>)>,
    expired: bool,
    canceled: bool,
    attempted_write: bool,
    confirmed: Option<O::Output>,
    /// Why GitHub definitively refused the mutation, while a read looks for more.
    refused: Option<Failure<O::Refusal>>,
    probes: usize,
}

/// Runs one operation type using the application's HTTP login type and timer.
pub struct Github<O: Operation, L: ganzir_http_client::Login = Login> {
    settings: Settings,
    requests: BTreeMap<CallId<O>, Pending<O, L>>,
    stopping: bool,
    hold: Option<HoldKey>,
}

impl<O: Operation, L: ganzir_http_client::Login + From<Login>> Github<O, L> {
    /// Creates an operation plugin that sends HTTP Requests with logins of type `L`.
    pub fn new(settings: Settings) -> Self {
        Self {
            settings,
            requests: BTreeMap::new(),
            stopping: false,
            hold: None,
        }
    }

    fn request<M: Used<O, L>>(
        &mut self,
        request: &Request<O>,
        reply: Reply<Request<O>>,
        out: &mut Out<M, Self>,
    ) {
        if self.stopping {
            out.stopped(reply);
            return;
        }
        let operation = request.operation().clone();
        // design-basis:ganzir-github/each-request-chooses-its-permissions
        let permissions = operation.permissions();
        let (state, step) = operation.start();
        let step = if O::PERMISSION_SETS.contains(&permissions) {
            step
        } else {
            Step::Fail(Failure::InvalidStep)
        };
        let pending = Pending {
            reply,
            operation,
            repo: request.repository().clone(),
            permissions,
            state,
            phase: Phase::Transition,
            deadline: None,
            expired: false,
            canceled: false,
            attempted_write: false,
            confirmed: None,
            refused: None,
            probes: 0,
        };
        self.step(pending, step, Purpose::Read, out);
    }

    fn cancel<M: Used<O, L>>(&mut self, reply: Reply<Request<O>>, out: &mut Out<M, Self>) {
        if let Some(pending) = self.requests.remove(&reply.id()) {
            self.withdraw(pending, out);
        }
    }

    fn withdraw<M: Used<O, L>>(&mut self, mut pending: Pending<O, L>, out: &mut Out<M, Self>) {
        match &pending.phase {
            Phase::Calling(id, call)
                if !pending.attempted_write || matches!(call.purpose, Purpose::Mutation) =>
            {
                // Wait for HTTP to settle cancellation. A sent mutation can still land.
                pending.canceled = true;
                out.cancel(*id);
                self.keep(pending);
            }
            _ if pending.attempted_write => self.keep(pending),
            _ => {
                match pending.phase {
                    Phase::Calling(..) | Phase::Transition => {}
                    Phase::Waiting(id, _, _) => out.cancel(id),
                }
                self.stopped(pending, out);
            }
        }
    }

    fn stopping<M: Used<O, L>>(&mut self, _: &Stopping, out: &mut Out<M, Self>) {
        self.stopping = true;
        if !self.requests.is_empty() {
            for (_, pending) in core::mem::take(&mut self.requests) {
                self.withdraw(pending, out);
            }
            if !self.requests.is_empty() {
                self.hold = out.hold("GitHub Requests in flight");
            }
        }
    }

    fn timer<M: Used<O, L>>(
        &mut self,
        answer: Answer<'_, TimerRequested>,
        id: RequestId<TimerRequested>,
        out: &mut Out<M, Self>,
    ) {
        let parent = self.requests.iter().find_map(|(parent, pending)| {
            (pending.deadline.is_some_and(|(_, deadline)| id == deadline)
                || matches!(&pending.phase, Phase::Waiting(wait, _, _) if id == *wait))
            .then_some(*parent)
        });
        let Some(mut pending) = parent.and_then(|parent| self.requests.remove(&parent)) else {
            return;
        };
        if let Some((at, deadline)) = pending.deadline
            && id == deadline
        {
            if matches!(answer, Answer::Canceled(Canceled::Stopped)) {
                // The first timer was settled by Stopping. Keep its original deadline.
                pending.deadline = Some((at, out.request(TimerRequested { when: When::At(at) })));
                self.keep(pending);
            } else {
                pending.deadline = None;
                pending.expired = true;
                if let Phase::Calling(http, call) = &pending.phase
                    && (pending.canceled || matches!(call.purpose, Purpose::Mutation))
                {
                    out.cancel(*http);
                    self.keep(pending);
                } else {
                    if let Phase::Calling(http, _) = &pending.phase {
                        out.cancel(*http);
                    } else if let Phase::Waiting(wait, _, _) = &pending.phase {
                        out.cancel(*wait);
                    }
                    self.failed(pending, Failure::Deadline, out);
                }
            }
            return;
        }
        let Phase::Waiting(_, call, wake) =
            core::mem::replace(&mut pending.phase, Phase::Transition)
        else {
            return;
        };
        match answer {
            Answer::Response(fired) => match wake {
                Wake::Sample { delay } if delay > 0 => {
                    self.arm_wait(
                        pending,
                        call,
                        Wake::ObserveAt(fired.now.plus_ms(delay)),
                        out,
                    );
                }
                _ => self.send(pending, call, fired.now, out),
            },
            Answer::Canceled(Canceled::Stopped) if pending.attempted_write => {
                self.arm_wait(pending, call, wake, out);
            }
            Answer::Canceled(_) => self.failed(pending, Failure::Unavailable, out),
        }
    }

    fn http<M: Used<O, L>>(
        &mut self,
        answer: Answer<'_, ganzir_http_client::Request<L>>,
        id: RequestId<ganzir_http_client::Request<L>>,
        out: &mut Out<M, Self>,
    ) {
        let parent = self.requests.iter().find_map(|(parent, pending)| {
            matches!(&pending.phase, Phase::Calling(http, _) if *http == id).then_some(*parent)
        });
        let Some(mut pending) = parent.and_then(|parent| self.requests.remove(&parent)) else {
            return;
        };
        let Phase::Calling(_, call) = core::mem::replace(&mut pending.phase, Phase::Transition)
        else {
            return;
        };
        if pending.canceled && !pending.attempted_write {
            self.stopped(pending, out);
            return;
        }
        match answer {
            Answer::Response(response) => self.http_answer(pending, call.purpose, response, out),
            Answer::Canceled(Canceled::Stopped)
                if pending.attempted_write && !matches!(call.purpose, Purpose::Mutation) =>
            {
                self.wait(pending, call, 0, out);
            }
            Answer::Canceled(Canceled::Stopped) if pending.canceled || self.stopping => {
                self.stopped(pending, out);
            }
            Answer::Canceled(Canceled::Stopped) if pending.expired => {
                pending.attempted_write = false;
                self.failed(pending, Failure::Deadline, out);
            }
            Answer::Canceled(_) => self.failed(pending, Failure::Unavailable, out),
        }
    }

    fn http_answer<M: Used<O, L>>(
        &mut self,
        mut pending: Pending<O, L>,
        purpose: Purpose,
        response: &ganzir_http_client::Response<L>,
        out: &mut Out<M, Self>,
    ) {
        let mutation = matches!(purpose, Purpose::Mutation);
        let (status, headers, body) = match response.answer() {
            ganzir_http_client::Answer::Answered {
                status,
                headers,
                body,
                ..
            } => (*status, headers.as_slice(), Some(body.as_slice())),
            ganzir_http_client::Answer::BodyUnreadable {
                status,
                headers,
                reason,
                ..
            } => {
                // The read transport did not require bodies for 401 or server errors.
                if !mutation && *status != 401 && !(500..600).contains(status) {
                    let failure = match reason {
                        BodyError::Deadline => Failure::Deadline,
                        BodyError::TooLarge => Failure::TooLarge,
                        _ => Failure::Unavailable,
                    };
                    self.failed(pending, failure, out);
                    return;
                }
                (*status, headers.as_slice(), None)
            }
            ganzir_http_client::Answer::Redirect { status: 303, .. } => {
                if mutation {
                    // See Other can identify a representation of an already completed write.
                    self.observe(pending, out);
                } else {
                    self.failed(pending, Failure::Unavailable, out);
                }
                return;
            }
            ganzir_http_client::Answer::Redirect { .. } => {
                self.definite_failure(pending, purpose, Failure::RepositoryMoved, out);
                return;
            }
            ganzir_http_client::Answer::NeverSent(reason) => {
                let failure = match reason {
                    NeverSent::LoginFailed(LoginError::Refused) => Failure::AccessDenied,
                    NeverSent::LoginFailed(LoginError::Unavailable) => Failure::TokenUnavailable,
                    NeverSent::Deadline => Failure::Deadline,
                    _ => Failure::Unavailable,
                };
                if mutation && pending.canceled {
                    self.stopped(pending, out);
                } else {
                    self.definite_failure(pending, purpose, failure, out);
                }
                return;
            }
            ganzir_http_client::Answer::MayHaveBeenReceived(_) if mutation => {
                self.observe(pending, out);
                return;
            }
            ganzir_http_client::Answer::MayHaveBeenReceived(Uncertain::Deadline) => {
                self.failed(pending, Failure::Deadline, out);
                return;
            }
            _ => {
                self.failed(pending, Failure::Unavailable, out);
                return;
            }
        };
        let answer = HttpAnswer::from_response::<L>(status, headers, body);
        if (200..300).contains(&status) {
            if answer.repeated_key {
                if mutation {
                    self.observe(pending, out);
                } else {
                    self.failed(pending, Failure::RepeatedJsonKey, out);
                }
                return;
            }
            let step = pending.operation.advance(&mut pending.state, &answer);
            self.step(pending, step, purpose, out);
            return;
        }
        let mut failure = Failure::from_http(&answer);
        if mutation && matches!(failure, Failure::Unavailable) {
            self.observe(pending, out);
            return;
        }
        let refused_write = mutation
            && (status == 403 && matches!(failure, Failure::AccessDenied)
                || matches!(failure, Failure::NotFound | Failure::Refused { .. }));
        if refused_write {
            if let Some(refusal) = pending
                .operation
                .on_write_refusal(&mut pending.state, &answer)
            {
                failure = Failure::Operation(refusal);
            }
            self.refused(pending, failure, out);
            return;
        }
        if matches!(failure, Failure::NotFound | Failure::Refused { .. })
            && matches!(purpose, Purpose::Read | Purpose::Observe)
            && let Some(step) = pending
                .operation
                .on_read_refusal(&mut pending.state, &answer)
        {
            self.step(pending, step, purpose, out);
            return;
        }
        self.definite_failure(pending, purpose, failure, out);
    }

    /// Ends a definitively refused mutation, after a read that may say why.
    fn refused<M: Used<O, L>>(
        &mut self,
        mut pending: Pending<O, L>,
        failure: Failure<O::Refusal>,
        out: &mut Out<M, Self>,
    ) {
        match pending.operation.explain(&mut pending.state, &failure) {
            Some(request) => {
                pending.refused = Some(failure);
                let purpose = Purpose::Explain;
                self.wait(pending, Call { request, purpose }, 0, out);
            }
            None => self.respond(pending, O::Mode::failed(failure), out),
        }
    }

    fn definite_failure<M: Used<O, L>>(
        &mut self,
        pending: Pending<O, L>,
        purpose: Purpose,
        failure: Failure<O::Refusal>,
        out: &mut Out<M, Self>,
    ) {
        if matches!(purpose, Purpose::Mutation) {
            self.respond(pending, O::Mode::failed(failure), out);
        } else {
            self.failed(pending, failure, out);
        }
    }

    fn step<M: Used<O, L>>(
        &mut self,
        mut pending: Pending<O, L>,
        step: Step<O>,
        purpose: Purpose,
        out: &mut Out<M, Self>,
    ) {
        if matches!(purpose, Purpose::Verify) && !matches!(step, Step::Complete(_)) {
            self.failed(pending, Failure::InvalidAnswer, out);
            return;
        }
        if matches!(purpose, Purpose::Explain) {
            if let Step::Refused(reason) = step {
                pending.refused = Some(reason);
            }
            self.failed(pending, Failure::InvalidAnswer, out);
            return;
        }
        match step {
            Step::Read(request) => {
                let purpose = if matches!(purpose, Purpose::Observe) {
                    Purpose::Observe
                } else {
                    Purpose::Read
                };
                self.wait(pending, Call { request, purpose }, 0, out);
            }
            // design-basis:ganzir-github/one-write-and-an-honest-answer
            Step::Write(request) if O::Mode::WRITES && !pending.attempted_write => {
                self.wait(
                    pending,
                    Call {
                        request,
                        purpose: Purpose::Mutation,
                    },
                    0,
                    out,
                );
            }
            Step::Verify { read, confirmed } if matches!(purpose, Purpose::Mutation) => {
                pending.confirmed = Some(confirmed);
                self.wait(
                    pending,
                    Call {
                        request: read,
                        purpose: Purpose::Verify,
                    },
                    0,
                    out,
                );
            }
            Step::Complete(value) if !O::Mode::WRITES || pending.attempted_write => {
                self.respond(pending, O::Mode::done(value), out);
            }
            Step::Refused(failure) if matches!(purpose, Purpose::Mutation) => {
                if matches!(failure, Failure::RateLimited { .. }) {
                    self.respond(pending, O::Mode::failed(failure), out);
                } else {
                    self.refused(pending, failure, out);
                }
            }
            Step::Fail(_) if matches!(purpose, Purpose::Mutation) => self.observe(pending, out),
            Step::Fail(failure) => self.failed(pending, failure, out),
            Step::Observe if pending.attempted_write && !matches!(purpose, Purpose::Observe) => {
                self.observe(pending, out);
            }
            Step::Absent if matches!(purpose, Purpose::Observe) => self.observe(pending, out),
            Step::NotLanded(reason) if matches!(purpose, Purpose::Observe) => {
                self.respond(pending, O::Mode::failed(Failure::Operation(reason)), out);
            }
            Step::Indeterminate if pending.attempted_write => {
                self.respond(pending, O::Mode::uncertain(), out);
            }
            _ => self.failed(pending, Failure::InvalidStep, out),
        }
    }

    fn wait<M: Used<O, L>>(
        &mut self,
        pending: Pending<O, L>,
        call: Call,
        delay: u64,
        out: &mut Out<M, Self>,
    ) {
        if pending.expired {
            self.failed(pending, Failure::Deadline, out);
        } else if self.stopping && !pending.attempted_write {
            self.stopped(pending, out);
        } else {
            self.arm_wait(pending, call, Wake::Sample { delay }, out);
        }
    }

    fn arm_wait<M: Used<O, L>>(
        &mut self,
        mut pending: Pending<O, L>,
        call: Call,
        wake: Wake,
        out: &mut Out<M, Self>,
    ) {
        let id = out.request(TimerRequested { when: wake.when() });
        pending.phase = Phase::Waiting(id, call, wake);
        self.keep(pending);
    }

    fn send<M: Used<O, L>>(
        &mut self,
        mut pending: Pending<O, L>,
        call: Call,
        now: Instant,
        out: &mut Out<M, Self>,
    ) {
        if self.stopping && !pending.attempted_write {
            self.stopped(pending, out);
            return;
        }
        let deadline = match pending.deadline {
            Some((at, _)) => at,
            None => {
                let at = now.plus_ms(self.settings.timing.request_ms);
                pending.deadline = Some((at, out.request(TimerRequested { when: When::At(at) })));
                at
            }
        };
        let remaining = deadline.0.saturating_sub(now.0);
        if remaining == 0 {
            self.failed(pending, Failure::Deadline, out);
            return;
        }
        let path = &call.request.path;
        if !valid_call_path(path) {
            self.failed(pending, Failure::InvalidStep, out);
            return;
        }
        let Some(base) = self.settings.base_url.as_deref() else {
            self.failed(pending, Failure::Unavailable, out);
            return;
        };
        // Enterprise REST ends in /api/v3 and GraphQL is under /api.
        let base = if path == "/graphql" {
            base.strip_suffix("/v3").unwrap_or(base)
        } else {
            base
        };
        let mutation = matches!(call.purpose, Purpose::Mutation);
        let mut request =
            ganzir_http_client::Request::new(call.request.method.as_str(), format!("{base}{path}"))
                .with_header(Header::new(
                    "user-agent",
                    self.settings.user_agent.as_bytes(),
                ))
                .with_header(Header::new("accept", "application/vnd.github+json"))
                .with_header(Header::new("x-github-api-version", "2022-11-28"))
                .with_login(L::from(Login {
                    repo: pending.repo.clone(),
                    permissions: pending.permissions,
                }))
                .with_timeout_ms(self.settings.timing.call_ms.min(remaining))
                .with_mutation(mutation)
                .for_purpose(format!("{} on {}", O::REQUEST_NAME, pending.repo));
        if let Some(body) = &call.request.body {
            request = request
                .with_header(Header::new("content-type", "application/json"))
                .with_body(body.to_string().into_bytes());
        }
        let id = out.request(request);
        pending.attempted_write |= mutation;
        pending.phase = Phase::Calling(id, call);
        self.keep(pending);
    }

    fn observe<M: Used<O, L>>(&mut self, mut pending: Pending<O, L>, out: &mut Out<M, Self>) {
        let Some(&wait_ms) = self.settings.timing.probes_ms.get(pending.probes) else {
            self.respond(pending, O::Mode::uncertain(), out);
            return;
        };
        pending.probes += 1;
        match pending.operation.observe(&mut pending.state) {
            Step::Read(request) => self.wait(
                pending,
                Call {
                    request,
                    purpose: Purpose::Observe,
                },
                wait_ms,
                out,
            ),
            _ => self.respond(pending, O::Mode::uncertain(), out),
        }
    }

    fn keep(&mut self, pending: Pending<O, L>) {
        self.requests.insert(pending.reply.id(), pending);
    }

    fn failed<M: Used<O, L>>(
        &mut self,
        mut pending: Pending<O, L>,
        failure: Failure<O::Refusal>,
        out: &mut Out<M, Self>,
    ) {
        let answer = if let Some(confirmed) = pending.confirmed.take() {
            O::Mode::done(confirmed)
        } else if let Some(refused) = pending.refused.take() {
            O::Mode::failed(refused)
        } else if pending.attempted_write {
            O::Mode::uncertain()
        } else {
            O::Mode::failed(failure)
        };
        self.respond(pending, answer, out);
    }

    fn stopped<M: Used<O, L>>(&mut self, pending: Pending<O, L>, out: &mut Out<M, Self>) {
        out.stopped(pending.reply);
        self.finish(pending, out);
    }

    fn respond<M: Used<O, L>>(
        &mut self,
        pending: Pending<O, L>,
        answer: ResultOf<O>,
        out: &mut Out<M, Self>,
    ) {
        out.respond(pending.reply, Response(answer));
        self.finish(pending, out);
    }

    fn finish<M: Used<O, L>>(&mut self, pending: Pending<O, L>, out: &mut Out<M, Self>) {
        if let Some((_, id)) = pending.deadline {
            out.cancel(id);
        }
        if self.requests.is_empty()
            && let Some(hold) = self.hold.take()
        {
            out.release(hold);
        }
    }
}

fn valid_call_path(path: &str) -> bool {
    if !path.starts_with('/')
        || path.starts_with("//")
        || path.contains(['#', '\\'])
        || has_unescaped_url_bytes(path)
    {
        return false;
    }
    let route = path.split_once('?').map_or(path, |(route, _)| route);
    // The HTTP URL parser would resolve these segments and change the target.
    let dot_segments = [".", "..", "%2e", ".%2e", "%2e.", "%2e%2e"];
    !route.split('/').any(|part| {
        dot_segments
            .iter()
            .any(|dot| part.eq_ignore_ascii_case(dot))
    })
}

fn has_unescaped_url_bytes(value: &str) -> bool {
    value
        .bytes()
        .any(|byte| byte.is_ascii_control() || byte == b' ')
}

trait Used<O: Operation, L: ganzir_http_client::Login>:
    Messages
    + Contains<Request<O>>
    + Contains<Response<O>>
    + Contains<ganzir_http_client::Request<L>>
    + Contains<ganzir_http_client::Response<L>>
    + Contains<TimerRequested>
    + Contains<TimerFired>
{
}

impl<M, O, L> Used<O, L> for M
where
    M: Messages
        + Contains<Request<O>>
        + Contains<Response<O>>
        + Contains<ganzir_http_client::Request<L>>
        + Contains<ganzir_http_client::Response<L>>
        + Contains<TimerRequested>
        + Contains<TimerFired>,
    O: Operation,
    L: ganzir_http_client::Login,
{
}

impl<O: Operation, L: ganzir_http_client::Login> LogicDefinition for Github<O, L> {
    type Command = Infallible;
    type Outcome = Infallible;

    fn name() -> Cow<'static, str> {
        O::REQUEST_NAME.into()
    }
}

impl<M: Used<O, L>, O: Operation, L: ganzir_http_client::Login + From<Login>> Logic<M>
    for Github<O, L>
{
    fn wire(w: &mut Wiring<Self, M>) {
        w.on(Self::request)
            .on(Self::cancel)
            .on(Self::stopping)
            .on(Self::http)
            .on(Self::timer);
    }
}

#[cfg(test)]
mod tests {
    use super::valid_call_path;

    #[test]
    fn call_paths_cannot_change_target_when_dot_segments_are_normalized() {
        for invalid in [
            "/repos/owner/repo/.",
            "/repos/owner/repo/../other",
            "/repos/owner/%2e/repo",
            "/repos/owner/.%2E/other",
            "/repos/owner/%2e./other",
            "/repos/owner/%2E%2E/other",
            "/repos/owner/.\t./other",
            "/repos/owner/%2\re/other",
            "/repos/ow\nner/repo",
            "/repos/owner/re po",
        ] {
            assert!(!valid_call_path(invalid), "{invalid}");
        }
        assert!(valid_call_path("/repos/owner/repo/a.b?base=.."));
    }
}
