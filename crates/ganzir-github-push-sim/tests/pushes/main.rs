//! Every way a push can go, on virtual time.
#![allow(
    clippy::expect_used,
    clippy::panic,
    clippy::std_instead_of_alloc,
    clippy::std_instead_of_core,
    reason = "tests"
)]

use std::{borrow::Cow, cell::RefCell, rc::Rc};

use ganzir::{
    Adapter, Answer, App, AppBuilder, Canceled, ExitReason, Logic, LogicDefinition, Out, Plugins,
    RequestId, ShutdownRequested, Started, Wiring,
};
use ganzir_ecosystem_sim::{Sim, SimCx, VirtualTime};
use ganzir_github::{
    Access, AccessError, Failure, Repositories, Repository, Request, Response, WorkflowChanges,
    WriteAnswer,
};
use ganzir_github_push::{
    BundleRef, Expected, Found, GitVersion, InvalidPart, Limits, NoLogin, Progress, PushAnswer,
    PushBundle, PushRefusal, Settings, WorkflowChange, WorkflowFile,
};
use ganzir_github_push_sim::{Bundle, Fate, Plan, Server, plugin};
use ganzir_sim::{Recorder, SimConfig, SimExit, run};

mod answers;
mod sweep;

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
struct CancelNow;
ganzir_macros::outcome!(CancelNow);

ganzir_macros::messages! {
    #[derive(serde::Serialize)]
    enum Messages {
        Push(Request<PushBundle>),
        Pushed(Response<PushBundle>),
        Progress(Progress),
        CancelNow(CancelNow),
    }
}

type Answered = Rc<RefCell<Option<Result<PushAnswer, Canceled>>>>;

/// Makes one Request, perhaps cancels it, and keeps its one answer.
struct Caller {
    request: Request<PushBundle>,
    pending: Option<RequestId<Request<PushBundle>>>,
    cancel_at: Option<u64>,
    answer: Answered,
}

impl LogicDefinition for Caller {
    type Command = u64;
    type Outcome = CancelNow;

    fn name() -> Cow<'static, str> {
        "caller".into()
    }
}

impl Logic<Messages> for Caller {
    fn wire(w: &mut Wiring<Self, Messages>) {
        w.on(
            |this: &mut Self, _: &Started, out: &mut Out<Messages, Self>| {
                this.pending = Some(out.request(this.request.clone()));
                if let Some(at) = this.cancel_at {
                    out.command(at);
                }
            },
        );
        w.on(
            |this: &mut Self, _: &CancelNow, out: &mut Out<Messages, Self>| {
                if let Some(id) = this.pending.take() {
                    out.cancel(id);
                }
            },
        );
        w.on(
            |this: &mut Self,
             answer: Answer<'_, Request<PushBundle>>,
             _: RequestId<Request<PushBundle>>,
             out: &mut Out<Messages, Self>| {
                let answer = match answer {
                    Answer::Response(response) => Ok(response.0.clone()),
                    Answer::Canceled(reason) => Err(reason),
                };
                let earlier = this.answer.borrow_mut().replace(answer);
                assert!(earlier.is_none(), "a second answer after {earlier:?}");
                out.send(ShutdownRequested);
            },
        );
    }
}

struct CancelTimer;

impl Adapter for CancelTimer {
    type Ecosystem = Sim;
    type Command = u64;
    type Outcome = CancelNow;

    fn execute(&mut self, at: u64, cx: &mut SimCx<CancelNow>) {
        cx.schedule_at(VirtualTime(at), CancelNow);
    }
}

/// One push, with everything around it.
#[derive(Clone)]
struct Scene {
    server: Server,
    push: PushBundle,
    limits: Limits,
    cancel_at: Option<u64>,
    stop_at: Option<u64>,
    seed: u64,
}

fn repo() -> Repository {
    Repository {
        owner: "octo".into(),
        name: "widgets".into(),
    }
}

fn commit(letter: &str) -> String {
    letter.repeat(40)
}

/// The commit that the branch is at first.
fn old() -> String {
    commit("a")
}

/// The commit that the bundle puts there.
fn new() -> String {
    commit("b")
}

fn workflow() -> WorkflowFile {
    WorkflowFile {
        path: ".github/workflows/ci.yml".into(),
        change: WorkflowChange::Changed,
    }
}

impl Scene {
    /// Updates the branch `topic` from [old] to [new] with a bundle.
    fn update(bundle: Bundle) -> Self {
        let server = Server::default();
        server.change(VirtualTime(0), &repo(), "topic", Found::At(old()));
        server.store("/in/1.bundle", bundle.builds_on(old()));
        Self {
            server,
            push: PushBundle {
                repo: repo(),
                bundle: "/in/1.bundle".into(),
                branch: "topic".into(),
                commit: new(),
                expected: Expected::At(old()),
                workflow_changes: WorkflowChanges::Refuse,
            },
            limits: Limits {
                check_ms: 100,
                push_ms: 100,
                read_ms: 10,
                reads_after_ms: vec![0, 10, 20],
                max_bundle_bytes: 1_000,
            },
            cancel_at: None,
            stop_at: None,
            seed: 0,
        }
    }

    fn plain() -> Self {
        Self::update(Bundle::new("topic", new()))
    }

    fn planned(plan: Plan) -> Self {
        let scene = Self::plain();
        scene.server.plan(plan);
        scene
    }

    fn app(
        &self,
        answer: Answered,
    ) -> AppBuilder<Sim, Messages, impl Plugins<Sim, Messages> + use<>> {
        let settings = Settings::new("https://github.com")
            .expect("a server")
            .with_limits(self.limits.clone());
        let caller = Caller {
            request: Access::full().request(self.push.clone()).expect("allowed"),
            pending: None,
            cancel_at: self.cancel_at,
            answer,
        };
        App::builder()
            .add_plugin(plugin(self.server.clone(), settings))
            .add_plugin((caller, CancelTimer))
    }

    /// Runs the application to its clean end and returns the answer and the time.
    fn run(&self) -> (Result<PushAnswer, Canceled>, VirtualTime) {
        let answer = Answered::default();
        let config = SimConfig {
            seed: self.seed,
            shutdown_at: self.stop_at.map(VirtualTime),
            ..SimConfig::default()
        };
        let mut recorder = Recorder::new();
        let ended = run(
            self.app(Rc::clone(&answer)).build().expect("valid wiring"),
            config,
            &mut recorder,
        );
        assert_eq!(ended.exit, SimExit::Exited(ExitReason::Clean), "{ended}");
        let answer = answer.take().expect("one answer");
        (answer, ended.now)
    }

    fn answer(&self) -> PushAnswer {
        self.run().0.expect("a Response")
    }

    fn refusal(&self) -> PushRefusal {
        match self.answer() {
            WriteAnswer::NotDone(Failure::Operation(refusal)) => refusal,
            other => panic!("{other:?}"),
        }
    }

    fn sent(&self) -> usize {
        self.server.pushes().len()
    }
}

#[test]
fn an_application_that_pushes_passes_preflight() -> Result<(), ganzir::PreflightReport> {
    let _ = Scene::plain().app(Answered::default()).build()?;
    Ok(())
}
ganzir_test::determinism_test!(
    an_application_that_pushes_is_deterministic,
    Scene::planned(Plan {
        login_ms: 2,
        connect_ms: 3,
        land_ms: 5,
        reply_ms: 7,
        fate: Fate::LosesReply,
    })
    .app(Answered::default()),
    SimConfig::default()
);
