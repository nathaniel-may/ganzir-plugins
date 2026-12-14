# Examples

Push a bundle whose reply is lost. The push landed, so the answer is Done.

~~~
use core::convert::Infallible;
use ganzir::{Answer, App, ExitReason, Logic, LogicDefinition, Out, RequestId, ShutdownRequested,
    Started, Wiring};
use ganzir_ecosystem_sim::VirtualTime;
use ganzir_sim::{Recorder, SimConfig, SimExit, run};
use ganzir_github::{Access, Repositories, Repository, Request, Response, WorkflowChanges, WriteAnswer};
use ganzir_github_push::{Expected, Found, Progress, PushBundle, Settings};
use ganzir_github_push_sim::{Bundle, Fate, Plan, Server, plugin};

ganzir_macros::messages! {
    enum Msg {
        Push(Request<PushBundle>),
        Pushed(Response<PushBundle>),
        Progress(Progress),
    }
}

/// Publishes one change that was handed in.
struct Publisher(Request<PushBundle>);

impl LogicDefinition for Publisher {
    type Command = Infallible;
    type Outcome = Infallible;
    fn name() -> std::borrow::Cow<'static, str> { "publisher".into() }
}

impl Logic<Msg> for Publisher {
    fn wire(w: &mut Wiring<Self, Msg>) {
        w.on(|this: &mut Self, _: &Started, out: &mut Out<Msg, Self>| {
            let _ = out.request(this.0.clone());
        });
        w.on(|_: &mut Self, answer: Answer<'_, Request<PushBundle>>,
              _: RequestId<Request<PushBundle>>, out: &mut Out<Msg, Self>| {
            assert!(matches!(answer, Answer::Response(Response(WriteAnswer::Done(())))));
            out.send(ShutdownRequested);
        });
    }
}

let repo = Repository { owner: "octo".into(), name: "widgets".into() };
let (old, new) = ("a".repeat(40), "b".repeat(40));

let server = Server::default();
server.change(VirtualTime(0), &repo, "topic", Found::At(old.clone()));
server.store("/srv/incoming/1.bundle", Bundle::new("topic", new.clone()).builds_on(old.clone()));
server.plan(Plan { land_ms: 20, reply_ms: 500, fate: Fate::LosesReply, ..Plan::default() });

let access = Access::full()
    .limited(Repositories::Only(vec![repo.clone()]))
    .allow::<PushBundle>()?
    .build();
let request = access.request(PushBundle {
    repo: repo.clone(),
    bundle: "/srv/incoming/1.bundle".into(),
    branch: "topic".into(),
    commit: new.clone(),
    expected: Expected::At(old),
    workflow_changes: WorkflowChanges::Refuse,
})?;

let app = App::builder()
    .add_plugin(plugin(server.clone(), Settings::new("https://github.com")?))
    .add_plugin(Publisher(request))
    .build()?;
let exit = run(app, SimConfig::default(), &mut Recorder::new());
assert_eq!(exit.exit, SimExit::Exited(ExitReason::Clean));
assert_eq!(server.pushes().len(), 1);
assert_eq!(server.branch(exit.now, &repo, "topic"), Found::At(new));
# Ok::<(), Box<dyn std::error::Error>>(())
~~~
