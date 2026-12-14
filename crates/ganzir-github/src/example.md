Define a write operation that locks a pull request conversation. Authorize
it for one repository and run it on a shared HTTP simulation network.

~~~
use core::convert::Infallible;
use ganzir::{Answer, App, ExitReason, Logic, LogicDefinition, Out, RequestId,
    ShutdownRequested, Started, Wiring};
use ganzir_sim::{Recorder, SimConfig, SimExit, run};
use ganzir_github::{Access, Github, HttpAnswer, HttpCall, Level, Method, NoRefusal, Operation,
    Permission, Permissions, Repositories, Repository, Request, Response,
    Settings, Step, Write, WriteAnswer, permissions};
use ganzir_time::{TimeIs, TimeOutcome, TimerFired, TimerRequested};
use ganzir_time_sim::SimTime;
use ganzir_http_client::{Header, LoginRequest};
use ganzir_http_client_sim::{Network, Plan, Route, WireResponse};

#[derive(Clone, PartialEq, Eq)]
struct AppLogin(ganzir_github::Login);

impl From<ganzir_github::Login> for AppLogin {
    fn from(login: ganzir_github::Login) -> Self { Self(login) }
}

impl ganzir_http_client::Login for AppLogin {
    fn name(&self) -> &str { "github" }

    fn redact(text: &str) -> std::borrow::Cow<'_, str> {
        <ganzir_github::Login as ganzir_http_client::Login>::redact(text)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Lock {
    repo: Repository,
    number: u64,
}

impl Lock {
    fn call(&self) -> HttpCall {
        HttpCall {
            method: Method::Put,
            path: format!("/repos/{}/issues/{}/lock", self.repo, self.number),
            body: None,
        }
    }
}

impl Operation for Lock {
    const REQUEST_NAME: &'static str = "lock-conversation";
    const RESPONSE_NAME: &'static str = "conversation-locked";
    const PERMISSION_SETS: &'static [Permissions] =
        &[permissions![(Permission::ISSUES, Level::Write)]];
    type Mode = Write;
    type Output = ();
    type Refusal = NoRefusal;
    type State = ();

    fn repository(&self) -> &Repository { &self.repo }

    fn permissions(&self) -> Permissions { permissions![(Permission::ISSUES, Level::Write)] }

    fn start(&self) -> ((), Step<Self>) { ((), Step::Write(self.call())) }

    fn advance(&self, _: &mut (), answer: &HttpAnswer) -> Step<Self> {
        if answer.status == 204 { Step::Complete(()) } else { Step::Observe }
    }
}

ganzir_macros::messages! {
    enum Msg {
        Lock(Request<Lock>),
        Locked(Response<Lock>),
        HttpRequest(ganzir_http_client::Request<AppLogin>),
        HttpResponse(ganzir_http_client::Response<AppLogin>),
        HttpOutcome(ganzir_http_client::Outcome<AppLogin>),
        TimeIs(TimeIs),
        TimerRequested(TimerRequested),
        TimerFired(TimerFired),
        TimeOutcome(TimeOutcome),
    }
}

struct Moderator(Request<Lock>);
impl LogicDefinition for Moderator {
    type Command = Infallible;
    type Outcome = Infallible;
    fn name() -> std::borrow::Cow<'static, str> { "moderator".into() }
}

impl Logic<Msg> for Moderator {
    fn wire(w: &mut Wiring<Self, Msg>) {
        w.on(|moderator: &mut Self, _: &Started, out: &mut Out<Msg, Self>| {
            let _ = out.request(moderator.0.clone());
        });
        w.on(|_: &mut Self, answer: Answer<'_, Request<Lock>>, _: RequestId<Request<Lock>>,
              out: &mut Out<Msg, Self>| {
            assert!(matches!(answer, Answer::Response(Response(WriteAnswer::Done(())))));
            out.send(ShutdownRequested);
        });
    }
}

let repo = Repository { owner: "octo".into(), name: "widgets".into() };
let lock = Lock { repo: repo.clone(), number: 3 };
let moderator = Access::full()
    .limited(Repositories::Only(vec![repo]))
    .allow::<Lock>()?
    .build();
let network = Network::default();
let api = "https://code.example/api/v3";
let url = format!("{api}{}", lock.call().path);
network.push(Route::new(
    move |wire| wire.method() == "PUT" && wire.url() == url,
    Plan::Answer(WireResponse::new(204, vec![], Ok(vec![]))),
).act_after_ms(0));

let http = ganzir_http_client_sim::plugin(
    network.clone(),
    |login: &AppLogin, mut request: LoginRequest<'_>| {
        assert_eq!(login.0.repo.name, "widgets");
        assert!(Lock::PERMISSION_SETS.contains(&login.0.permissions));
        request.set_header(Header::new("authorization", "Bearer sample-token"));
        Ok(None)
    },
    ganzir_http_client::Settings::default(),
);

let app = App::builder()
    .add_plugin(ganzir_time::plugin(SimTime))
    .add_plugin(http)
    .add_plugin(Github::<Lock, AppLogin>::new(Settings::new(api, "moderator")))
    .add_plugin(Moderator(moderator.request(lock)?))
    .build()?;
let exit = run(app, SimConfig::default(), &mut Recorder::new());
assert_eq!(exit.exit, SimExit::Exited(ExitReason::Clean));
assert_eq!(
    network.received("https://code.example").iter().filter(|attempt| attempt.action_at.is_some()).count(),
    1,
);
# Ok::<(), Box<dyn std::error::Error>>(())
~~~
