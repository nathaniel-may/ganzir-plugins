//! Waits for checks against a GitHub whose state changes over virtual time.

use std::{borrow::Cow, cell::RefCell, collections::BTreeMap, num::NonZeroU64, rc::Rc};

use ganzir::{
    Adapter, Answer, App, AppBuilder, Canceled, ExitReason, Logic, LogicDefinition, Out, Plugins,
    RequestId, ShutdownRequested, Started, Wiring,
};
use ganzir_ecosystem_sim::{Sim, SimCx, VirtualTime};
use ganzir_github::{
    Access, AccessError, Failure, Login, Repositories, Repository, Request, Response,
};
use ganzir_github_pull_requests::{
    AllChecksPass, CheckReadsFailing, CheckReadsRecovered, Checks, ChecksAwaited, ChecksConcluded,
    Conclusion, DidNotPass, LastLook, NoSuccess, NotPassedYet, ReadChecks, ReadChecksRefusal, Rule,
    Verdict, WaitForChecks,
};
use ganzir_sim::{Recorder, SimConfig, SimExit};
use ganzir_time::{TimeIs, TimeOutcome, TimerFired, TimerRequested};
use ganzir_time_sim::SimTime;
use hub::{Commit, Fault, Hub, Moment, START};

mod hub;
mod waits;

const HEAD: &str = "aaa";
const SECOND: u64 = 1_000;
const MINUTE: u64 = 60 * SECOND;
const INTERVAL: u64 = 30 * SECOND;
/// The longest GitHub takes to answer a call.
const LATENCY: u64 = 40;
/// Longer than any look takes here.
const LOOK: u64 = 500;
const SEEDS: std::ops::Range<u64> = 0..32;

/// The default rule, or one that accepts whatever it is shown.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Judge {
    Default(AllChecksPass),
    Anything,
}

impl Rule for Judge {
    type Waiting = NotPassedYet;
    type Refusal = DidNotPass;

    fn judge(&self, checks: &Checks, waited_ms: u64) -> Verdict<NotPassedYet, DidNotPass> {
        match self {
            Self::Default(rule) => rule.judge(checks, waited_ms),
            Self::Anything => Verdict::GoodEnough,
        }
    }
}

type Awaited = ChecksAwaited<Judge>;
type Ended = Result<Conclusion<Judge>, Canceled>;

#[derive(Debug, Clone, PartialEq, Eq)]
struct CancelNow;
ganzir_macros::outcome!(CancelNow);

ganzir_macros::messages! {
    enum Msg {
        Awaited(ChecksAwaited<Judge>),
        Concluded(ChecksConcluded<Judge>),
        Failing(CheckReadsFailing<Judge>),
        Recovered(CheckReadsRecovered<Judge>),
        Read(Request<ReadChecks>),
        ReadAnswer(Response<ReadChecks>),
        HttpRequest(ganzir_http_client::Request<Login>),
        HttpResponse(ganzir_http_client::Response<Login>),
        HttpOutcome(ganzir_http_client::Outcome<Login>),
        TimeIs(TimeIs),
        TimerRequested(TimerRequested),
        TimerFired(TimerFired),
        TimeOutcome(TimeOutcome),
        CancelNow(CancelNow),
    }
}

/// What the application saw, in order. Times count from [START].
#[derive(Debug, Clone, PartialEq, Eq)]
enum Seen {
    Failing(Failure<ReadChecksRefusal>),
    Recovered,
}

#[derive(Default)]
struct Log {
    seen: Vec<Seen>,
    ended: Vec<(usize, Ended)>,
}

/// Sends the waits when the application starts, and stops it once all have ended.
struct Caller {
    waits: Vec<Awaited>,
    cancel_at: Option<u64>,
    open: BTreeMap<RequestId<Awaited>, usize>,
    log: Rc<RefCell<Log>>,
}

impl LogicDefinition for Caller {
    type Command = u64;
    type Outcome = CancelNow;

    fn name() -> Cow<'static, str> {
        "caller".into()
    }
}

impl Logic<Msg> for Caller {
    fn wire(w: &mut Wiring<Self, Msg>) {
        w.on(Self::started)
            .on(Self::cancel)
            .on(Self::failing)
            .on(Self::recovered)
            .on(Self::ended);
    }
}

impl Caller {
    fn started(&mut self, _: &Started, out: &mut Out<Msg, Self>) {
        for (index, wait) in self.waits.iter().enumerate() {
            self.open.insert(out.request(wait.clone()), index);
        }
        if let Some(at) = self.cancel_at {
            out.command(at);
        }
    }

    fn cancel(&mut self, _: &CancelNow, out: &mut Out<Msg, Self>) {
        for id in self.open.keys() {
            out.cancel(*id);
        }
    }

    fn failing(&mut self, fact: &CheckReadsFailing<Judge>, _: &mut Out<Msg, Self>) {
        assert!(self.open.contains_key(&fact.wait));
        assert_eq!((&fact.repo, fact.number), (&repo(), 3));
        let seen = Seen::Failing(fact.failure.clone());
        self.log.borrow_mut().seen.push(seen);
    }

    fn recovered(&mut self, fact: &CheckReadsRecovered<Judge>, _: &mut Out<Msg, Self>) {
        assert_eq!((&fact.repo, fact.number), (&repo(), 3));
        self.log.borrow_mut().seen.push(Seen::Recovered);
    }

    fn ended(
        &mut self,
        answer: Answer<'_, Awaited>,
        id: RequestId<Awaited>,
        out: &mut Out<Msg, Self>,
    ) {
        let index = self.open.remove(&id).expect("one answer to each Request");
        let ended = match answer {
            Answer::Response(ChecksConcluded(conclusion)) => Ok(conclusion.clone()),
            Answer::Canceled(how) => Err(how),
        };
        self.log.borrow_mut().ended.push((index, ended));
        if self.open.is_empty() {
            out.send(ShutdownRequested);
        }
    }
}

struct CancelTimer;

impl Adapter for CancelTimer {
    type Ecosystem = Sim;
    type Command = u64;
    type Outcome = CancelNow;

    fn execute(&mut self, at: u64, cx: &mut SimCx<CancelNow>) {
        cx.schedule_at(VirtualTime(START + at), CancelNow);
    }
}

fn repo() -> Repository {
    Repository {
        owner: "octo".into(),
        name: "widgets".into(),
    }
}

fn wait() -> Awaited {
    ChecksAwaited::new(repo(), 3, HEAD)
}

/// An application that waits on one timeline, and what becomes of it.
#[derive(Clone)]
struct Scene {
    hub: Hub,
    waits: Vec<Awaited>,
    rule: Judge,
    access: Access,
    cancel_at: Option<u64>,
    stop_at: Option<u64>,
}

struct Ran {
    seen: Vec<Seen>,
    /// How each wait ended, in the order they ended.
    ended: Vec<(usize, Ended)>,
    /// When the application exited.
    at: u64,
    /// When each read of the pull request that began a look was sent.
    looks: Vec<u64>,
}

impl Ran {
    fn only(&self) -> &Ended {
        let [(_, ended)] = &self.ended[..] else {
            panic!("one wait was sent: {:?}", self.ended);
        };
        ended
    }

    fn conclusion(&self) -> &Conclusion<Judge> {
        self.only().as_ref().expect("a Response")
    }
}

impl Scene {
    fn new(hub: Hub) -> Self {
        Self {
            hub,
            waits: vec![wait()],
            rule: Judge::Default(AllChecksPass::default()),
            access: Access::full(),
            cancel_at: None,
            stop_at: None,
        }
    }

    fn limited_to(mut self, limit_ms: u64) -> Self {
        self.waits = vec![wait().with_limit_ms(limit_ms)];
        self
    }

    fn app(
        &self,
        network: ganzir_http_client_sim::Network,
        log: Rc<RefCell<Log>>,
    ) -> AppBuilder<Sim, Msg, impl Plugins<Sim, Msg> + use<>> {
        let interval = NonZeroU64::new(INTERVAL).expect("not zero");
        let caller = Caller {
            waits: self.waits.clone(),
            cancel_at: self.cancel_at,
            open: BTreeMap::new(),
            log,
        };
        App::builder()
            .add_plugin(ganzir_time::plugin(SimTime))
            .add_plugin(hub::http(network))
            .add_plugin(hub::github())
            .add_plugin(WaitForChecks::new(
                self.access.clone(),
                self.rule.clone(),
                interval,
            ))
            .add_plugin((caller, CancelTimer))
    }

    fn config(&self, seed: u64) -> SimConfig {
        SimConfig {
            seed,
            start: VirtualTime(START),
            shutdown_at: self.stop_at.map(|at| VirtualTime(START + at)),
            ..SimConfig::default()
        }
    }

    /// Runs the scene and checks what holds for every run.
    fn run(&self, seed: u64) -> Ran {
        let network = self.hub.network(seed);
        let log = Rc::<RefCell<Log>>::default();
        let app = self.app(network.clone(), log.clone());
        let mut recorder = Recorder::new();
        let run = ganzir_sim::run(
            app.build().expect("valid wiring"),
            self.config(seed),
            &mut recorder,
        );
        assert_eq!(run.exit, SimExit::Exited(ExitReason::Clean), "{run}");

        let Log { seen, ended } = log.take();
        assert_eq!(ended.len(), self.waits.len(), "every wait ends");
        let at = run.now.0 - START;
        for (index, ended) in &ended {
            if let Ok(Conclusion::GoodEnough(checks)) = ended {
                assert_eq!(checks.pull.head.sha, self.waits[*index].head_sha);
                assert_eq!(checks.incomplete(), None);
            }
        }
        // Failing and recovered take turns, beginning with failing.
        for (index, seen) in seen.iter().enumerate() {
            let failing = matches!(seen, Seen::Failing(_));
            assert!(self.waits.len() > 1 || failing == (index % 2 == 0));
        }
        let sent = network.attempts();
        let pulls = |url: &str| url.ends_with("/pulls/3");
        let looks = sent
            .iter()
            .enumerate()
            // A look's second read of the pull request follows the statuses.
            .filter(|(index, call)| {
                pulls(call.wire.url())
                    && (*index == 0 || !sent[index - 1].wire.url().contains("/status"))
            })
            .map(|(_, call)| call.at.0 - START)
            .collect();
        Ran {
            seen,
            ended,
            at,
            looks,
        }
    }
}

fn example() -> AppBuilder<Sim, Msg, impl Plugins<Sim, Msg>> {
    let hub = waits::finishing(45 * SECOND);
    Scene::new(hub.clone()).app(hub.network(0), Rc::default())
}

#[test]
fn waiting_passes_preflight() -> Result<(), ganzir::PreflightReport> {
    let _ = example().build()?;
    Ok(())
}
ganzir_test::determinism_test!(
    waiting_is_deterministic,
    example(),
    SimConfig {
        start: VirtualTime(START),
        ..SimConfig::default()
    }
);
