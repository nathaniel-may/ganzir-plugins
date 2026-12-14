use std::{borrow::Cow, convert::Infallible};

use ganzir::{
    Answer, App, AppBuilder, Canceled, ExitReason, HoldKey, Logic, LogicDefinition, Out, Plugins,
    Reply, RequestId, Route, Started, Stopping, Wiring,
};
use ganzir_ecosystem_sim::{Sim, VirtualTime};
use ganzir_sim::{Recorder, Replay, SimConfig, SimExit, run, run_replay};
use ganzir_suspend::{Decisions, RESUMED, SuspendOptions, messages::*};
use ganzir_time::{TimeIs, TimeLogic, TimeOutcome, TimerFired, TimerRequested, When};
use ganzir_time_sim::SimTime;

mod support;
use support::{Action, Control, Preparation};

#[derive(Debug, Clone, PartialEq, Eq)]
struct OnDemand;
#[derive(Debug, Clone, PartialEq, Eq)]
struct Served;
ganzir_macros::request!(OnDemand => Served);

mod application_input {
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct Stopping;
    ganzir_macros::fact!(Stopping);
}

ganzir_macros::messages! {
    enum Msg {
        TimeIs(TimeIs),
        TimeOutcome(TimeOutcome),
        TimerFired(TimerFired),
        TimerRequested(TimerRequested),
        Suspended(Suspended),
        SuspendStatus(SuspendStatus),
        Resumed(Resumed),
        SuspendConfirmed(ganzir_suspend::messages::SuspendConfirmed),
        SuspendHold(ganzir_suspend::messages::SuspendHold),
        SuspendHoldEnded(ganzir_suspend::messages::SuspendHoldEnded),
        UpdateSuspendHold(ganzir_suspend::messages::UpdateSuspendHold),
        SuspendHoldUpdated(ganzir_suspend::messages::SuspendHoldUpdated),
        ClockTick(ClockTick),
        Recover(Recover),
        Suspend(Suspend),
        SuspendDone(SuspendDone),
        Resume(Resume),
        ResumeDone(ResumeDone),
        PrepareRecovery(PrepareRecovery),
        RecoveryPrepared(RecoveryPrepared),
        RecoverStarted(RecoverStarted),
        Recovered(Recovered),
        OnDemand(OnDemand),
        Served(Served),
        ApplicationStopping(application_input::Stopping),
        WorkFinished(WorkFinished),
    }
}

struct Provider;
impl LogicDefinition for Provider {
    type Command = Infallible;
    type Outcome = Infallible;

    fn name() -> Cow<'static, str> {
        "on-demand".into()
    }
}
impl Logic<Msg> for Provider {
    fn wire(w: &mut Wiring<Self, Msg>) {
        w.on(
            |_: &mut Self, _: &OnDemand, reply: Reply<OnDemand>, out: &mut Out<Msg, Self>| {
                out.respond(reply, Served);
            },
        );
    }
}

struct Autonomous;
impl LogicDefinition for Autonomous {
    type Command = Infallible;
    type Outcome = Infallible;

    fn name() -> Cow<'static, str> {
        "autonomous".into()
    }
}
impl Logic<Msg> for Autonomous {
    fn wire(w: &mut Wiring<Self, Msg>) {
        w.on(|_: &mut Self, _: &Started, _: &mut Out<Msg, Self>| {});
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct WorkFinished;
ganzir_macros::fact!(WorkFinished);

fn group(item: &str) -> Vec<SuspendGroup> {
    vec![SuspendGroup {
        items: vec![item.into()],
        singular: "item",
        plural: "items",
        empty: None,
    }]
}

/// Runs one timed piece of work and has up to two progress updates before it finishes.
struct Busy {
    name: &'static str,
    delay: u64,
    work: Option<RequestId<TimerRequested>>,
    updates: Vec<RequestId<TimerRequested>>,
    hold: Option<RequestId<SuspendHold>>,
}

impl Busy {
    fn new(name: &'static str, delay: u64) -> Self {
        Self {
            name,
            delay,
            work: None,
            updates: Vec::new(),
            hold: None,
        }
    }
}

impl LogicDefinition for Busy {
    type Command = Infallible;
    type Outcome = Infallible;

    fn name() -> Cow<'static, str> {
        "busy".into()
    }
}

impl Logic<Msg> for Busy {
    fn wire(w: &mut Wiring<Self, Msg>) {
        w.on(|this: &mut Self, _: &Started, out: &mut Out<Msg, Self>| {
            if this.delay == 0 {
                return;
            }
            this.work = Some(out.request(TimerRequested {
                when: When::After(this.delay),
            }));
            if this.delay >= 300 {
                for delay in [this.delay / 3, this.delay * 2 / 3] {
                    this.updates.push(out.request(TimerRequested {
                        when: When::After(delay),
                    }));
                }
            }
        })
        .on(|this: &mut Self, _: &Suspended, out: &mut Out<Msg, Self>| {
            if this.work.is_some() {
                this.hold = Some(out.request(SuspendHold {
                    groups: group(this.name),
                }));
            }
        })
        .on(
            |this: &mut Self,
             _: Answer<'_, TimerRequested>,
             id: RequestId<TimerRequested>,
             out: &mut Out<Msg, Self>| {
                if this.work == Some(id) {
                    this.work = None;
                    if let Some(hold) = this.hold.take() {
                        out.send(WorkFinished);
                        out.cancel(hold);
                    }
                } else if let Some(session) = this.hold
                    && let Some(step) = this.updates.iter().position(|update| *update == id)
                {
                    let _ = out.request(UpdateSuspendHold {
                        session,
                        groups: group(&format!("{} {}", this.name, step + 1)),
                    });
                }
            },
        )
        .on(|this: &mut Self, _: &Stopping, out: &mut Out<Msg, Self>| {
            if let Some(hold) = this.hold.take() {
                out.cancel(hold);
            }
        })
        .on(
            |_: &mut Self,
             _: Answer<'_, SuspendHold>,
             _: RequestId<SuspendHold>,
             _: &mut Out<Msg, Self>| {},
        )
        .on(
            |_: &mut Self,
             _: Answer<'_, UpdateSuspendHold>,
             _: RequestId<UpdateSuspendHold>,
             _: &mut Out<Msg, Self>| {},
        );
    }
}

fn decisions() -> Decisions {
    Decisions::default()
        .keeps_running::<TimeLogic>()
        .keeps_running::<Control>()
}

fn controls() -> Control {
    Control::new([
        (100, Action::Suspend),
        (110, Action::Detach),
        (120, Action::Resume),
    ])
}

fn config(seed: u64) -> SimConfig {
    SimConfig {
        seed,
        shutdown_at: Some(VirtualTime(10_000)),
        ..SimConfig::default()
    }
}

fn simulate<P: Plugins<Sim, Msg>>(app: AppBuilder<Sim, Msg, P>, seed: u64) -> Vec<Msg> {
    record(app, config(seed))
        .delivered()
        .filter(|envelope| !matches!(envelope.route, Route::Late { .. }))
        .map(|envelope| envelope.msg.clone())
        .collect()
}

fn record<P: Plugins<Sim, Msg>>(app: AppBuilder<Sim, Msg, P>, config: SimConfig) -> Recorder<Msg> {
    let mut recorder = Recorder::new();
    let result = run(app.build().expect("valid wiring"), config, &mut recorder);
    assert_eq!(result.exit, SimExit::Exited(ExitReason::Clean), "{result}");
    recorder
}

fn application() -> AppBuilder<Sim, Msg, impl Plugins<Sim, Msg>> {
    App::builder()
        .add_plugin(ganzir_suspend::plugin_with(
            decisions().keeps_running::<Preparation>(),
            SuspendOptions::default().with_settle_ms(400),
        ))
        .add_plugin_as("download", Busy::new("item 1", 1_000))
        .add_plugin_as("upload", Busy::new("item 2", 200))
        .add_plugin_as("background", Busy::new("idle", 0))
        .add_plugin(Provider)
        .add_plugin(ganzir_time::plugin(SimTime))
        .add_plugin(controls())
        .add_plugin(Preparation(500))
}

ganzir_test::determinism_test!(suspend_is_deterministic, application(), config(0));

#[test]
fn confirmation_follows_both_holds_before_the_timer_requested_resume() {
    for seed in 0..32 {
        let normal = simulate(application(), seed);
        let reversed = simulate(
            App::builder()
                .add_plugin(Preparation(500))
                .add_plugin(controls())
                .add_plugin(ganzir_time::plugin(SimTime))
                .add_plugin(Provider)
                .add_plugin_as("background", Busy::new("idle", 0))
                .add_plugin_as("upload", Busy::new("item 2", 200))
                .add_plugin_as("download", Busy::new("item 1", 1_000))
                .add_plugin(ganzir_suspend::plugin_with(
                    decisions().keeps_running::<Preparation>(),
                    SuspendOptions::default().with_settle_ms(400),
                )),
            seed,
        );
        for messages in [normal, reversed] {
            let index = |matches: &dyn Fn(&Msg) -> bool| {
                messages
                    .iter()
                    .position(matches)
                    .expect("message delivered")
            };
            let confirmed = index(&|m| matches!(m, Msg::SuspendConfirmed(_)));
            let holds: Vec<_> = messages
                .iter()
                .enumerate()
                .filter_map(|(i, m)| matches!(m, Msg::SuspendHold(_)).then_some(i))
                .collect();
            assert_eq!(holds.len(), 2, "the idle handler opens no hold");
            assert!(holds.iter().all(|i| *i < confirmed));
            let done = index(&|m| matches!(m, Msg::SuspendDone(SuspendDone::Started)));
            assert!(confirmed < done);
            assert_eq!(
                messages[..done]
                    .iter()
                    .filter(|m| matches!(m, Msg::WorkFinished(_)))
                    .count(),
                2
            );
            assert!(done < index(&|m| matches!(m, Msg::Resumed(_))));
            assert!(
                index(&|m| matches!(m, Msg::RecoveryPrepared(_)))
                    < index(&|m| matches!(m, Msg::Recovered(_)))
            );
            assert!(
                index(&|m| matches!(m, Msg::Recovered(_)))
                    < index(&|m| matches!(m, Msg::ResumeDone(_)))
            );
        }
    }
}

#[test]
fn preflight_requires_a_decision_for_autonomous_logic_and_names_the_edit() {
    for (exception, should_pass) in [
        (Decisions::default(), false),
        (Decisions::default().keeps_running::<Autonomous>(), true),
    ] {
        let result = App::<Sim, Msg>::builder()
            .add_plugin_as("self-starting", Autonomous)
            .add_plugin(Provider)
            .add_plugin(ganzir_time::plugin(SimTime))
            .add_plugin(ganzir_suspend::plugin(
                exception.keeps_running::<TimeLogic>(),
            ))
            .build();
        if should_pass {
            assert!(result.is_ok());
        } else {
            let report = result
                .map(|_| ())
                .expect_err("autonomous plugin is missing a decision")
                .to_string();
            assert!(
                report.contains("self-starting") && report.contains("keeps_running"),
                "{report}"
            );
            assert!(!report.contains("on-demand"), "{report}");
        }
    }
}

#[test]
fn preflight_rejects_absent_or_incompatible_decisions() {
    let report = App::<Sim, Msg>::builder()
        .add_plugin_as("download", Busy::new("item 1", 100))
        .add_plugin(ganzir_time::plugin(SimTime))
        .add_plugin(ganzir_suspend::plugin(
            Decisions::default()
                .keeps_running::<TimeLogic>()
                .keeps_running::<Autonomous>()
                .keeps_running::<Busy>(),
        ))
        .build()
        .map(|_| ())
        .expect_err("invalid decisions")
        .to_string();
    assert!(
        report.contains("absent plugin logic") && report.contains("Autonomous"),
        "{report}"
    );
    assert!(
        report.contains("download") && report.contains("remove keeps_running"),
        "{report}"
    );
}

#[test]
fn replay_preserves_confirmation_and_session_transitions() {
    for seed in 0..32 {
        let config = config(seed);
        let original = record(application(), config);
        let mut replay = Recorder::new();
        let result = run_replay(
            application().build().expect("valid wiring"),
            &mut Replay::from(original.runs().unwrap().first().unwrap()),
            &(),
            &mut replay,
        );
        assert_eq!(result.exit, SimExit::Exited(ExitReason::Clean));
        assert_eq!(replay.records, original.records);
    }
}

#[test]
fn concurrent_suspend_requests_name_which_one_started_the_suspend() {
    let messages = simulate(
        App::builder()
            .add_plugin(ganzir_time::plugin(SimTime))
            .add_plugin(Busy::new("item 1", 450))
            .add_plugin(Control::new([
                (100, Action::Suspend),
                (200, Action::Suspend),
                (1_000, Action::Suspend),
            ]))
            .add_plugin(ganzir_suspend::plugin(decisions())),
        0,
    );
    let responses: Vec<_> = messages
        .iter()
        .filter_map(|m| match m {
            Msg::SuspendDone(answer) => Some(*answer),
            _ => None,
        })
        .collect();
    assert_eq!(
        responses,
        [
            SuspendDone::Started,
            SuspendDone::AlreadySuspended,
            SuspendDone::AlreadySuspended
        ]
    );
}

#[test]
fn opposite_requests_keep_their_place_and_detaching_does_not_end_a_suspend() {
    for seed in 0..32 {
        let messages = simulate(
            App::builder()
                .add_plugin(ganzir_time::plugin(SimTime))
                .add_plugin(Busy::new("item 1", 450))
                .add_plugin(Control::new([
                    (100, Action::Detach),
                    (200, Action::Resume),
                    (300, Action::Suspend),
                    (400, Action::Resume),
                ]))
                .add_plugin(ganzir_suspend::plugin(decisions())),
            seed,
        );
        let phases: Vec<_> = messages
            .iter()
            .filter_map(|msg| match msg {
                Msg::SuspendDone(SuspendDone::Started) => Some("suspend done"),
                Msg::Suspended(_) => Some("suspend"),
                Msg::Resumed(_) => Some("resume"),
                Msg::Recovered(_) => Some("recovered"),
                Msg::ResumeDone(_) => Some("resume done"),
                _ => None,
            })
            .collect();
        assert_eq!(
            phases,
            [
                "suspend",
                "resume",
                "recovered",
                "resume done",
                "suspend",
                "suspend done",
                "resume",
                "recovered",
                "resume done"
            ]
        );
        assert!(messages.iter().any(|msg| matches!(
            msg,
            Msg::Cancellation(cancel) if cancel.how == ganzir::Canceled::Detached
        )));
    }
}

struct CustomStopListener;

impl LogicDefinition for CustomStopListener {
    type Command = Infallible;
    type Outcome = Infallible;

    fn name() -> Cow<'static, str> {
        "custom-stop-listener".into()
    }
}

impl Logic<Msg> for CustomStopListener {
    fn wire(w: &mut Wiring<Self, Msg>) {
        w.on(|_: &mut Self, _: &application_input::Stopping, _: &mut Out<Msg, Self>| {});
    }
}

#[test]
fn a_fact_with_the_name_of_a_lifecycle_fact_still_needs_a_decision() {
    let report = App::<Sim, Msg>::builder()
        .add_plugin(CustomStopListener)
        .add_plugin(ganzir_time::plugin(SimTime))
        .add_plugin(ganzir_suspend::plugin(
            Decisions::default().keeps_running::<TimeLogic>(),
        ))
        .build()
        .map(|_| ())
        .expect_err("a diagnostic message name cannot identify its type")
        .to_string();
    assert!(
        report.contains("custom-stop-listener") && report.contains("keeps_running"),
        "{report}"
    );
}

const ASKED: RecoveryReason = RecoveryReason("application-asked");

fn recovery_sequence(messages: &[Msg]) -> Vec<&'static str> {
    messages
        .iter()
        .filter_map(|msg| match msg {
            Msg::Suspended(_) => Some("suspend"),
            Msg::SuspendDone(SuspendDone::Started) => Some("suspend done"),
            Msg::WorkFinished(_) => Some("settled"),
            Msg::PrepareRecovery(_) => Some("prepare"),
            Msg::Recovered(recovered) => Some(recovered.reason.name()),
            Msg::RecoverStarted(_) => Some("recover response"),
            Msg::Resumed(_) => Some("resume"),
            Msg::ResumeDone(_) => Some("resume done"),
            _ => None,
        })
        .collect()
}

#[test]
fn a_recover_while_suspended_leaves_the_suspend_in_place() {
    for seed in 0..32 {
        let messages = simulate(
            App::builder()
                .add_plugin(ganzir_suspend::plugin(
                    decisions().keeps_running::<Preparation>(),
                ))
                .add_plugin(ganzir_time::plugin(SimTime))
                .add_plugin(Control::new([
                    (100, Action::Suspend),
                    (200, Action::Recover(ASKED)),
                ]))
                .add_plugin(Preparation(500)),
            seed,
        );
        assert_eq!(
            recovery_sequence(&messages),
            [
                "suspend",
                "suspend done",
                "prepare",
                ASKED.name(),
                "recover response",
            ]
        );
        assert!(matches!(
            messages
                .iter()
                .rfind(|msg| matches!(msg, Msg::SuspendStatus(_))),
            Some(Msg::SuspendStatus(SuspendStatus::Suspended))
        ));
    }
}

#[test]
fn a_resume_joins_pending_recovery_and_keeps_its_reason_before_answering() {
    for seed in 0..32 {
        let messages = simulate(
            App::builder()
                .add_plugin(ganzir_suspend::plugin(
                    decisions().keeps_running::<Preparation>(),
                ))
                .add_plugin(ganzir_time::plugin(SimTime))
                .add_plugin(Control::new([
                    (100, Action::Suspend),
                    (200, Action::Recover(ASKED)),
                    (300, Action::Resume),
                ]))
                .add_plugin(Preparation(500)),
            seed,
        );
        assert_eq!(
            recovery_sequence(&messages),
            [
                "suspend",
                "suspend done",
                "prepare",
                "resume",
                ASKED.name(),
                "recover response",
                "resume done",
            ]
        );
        let prepared = messages
            .iter()
            .position(|msg| matches!(msg, Msg::RecoveryPrepared(_)));
        let running = messages
            .iter()
            .rposition(|msg| matches!(msg, Msg::SuspendStatus(SuspendStatus::Running)));
        assert!(prepared.expect("preparation completed") < running.expect("resume is running"));
    }
}

struct RecoveringParticipant {
    state: SuspendState,
    delay: u64,
    settling: Option<RequestId<TimerRequested>>,
    hold: Option<RequestId<SuspendHold>>,
}

impl LogicDefinition for RecoveringParticipant {
    type Command = Infallible;
    type Outcome = Infallible;

    fn name() -> Cow<'static, str> {
        "recovering-participant".into()
    }
}

impl Logic<Msg> for RecoveringParticipant {
    fn wire(w: &mut Wiring<Self, Msg>) {
        w.on(|this: &mut Self, _: &Suspended, out: &mut Out<Msg, Self>| {
            this.state = SuspendState::Suspended;
            this.hold = Some(out.request(SuspendHold {
                groups: group("recovering"),
            }));
            this.settling = Some(out.request(TimerRequested {
                when: When::After(this.delay),
            }));
        })
        .on(
            |this: &mut Self,
             answer: Answer<'_, TimerRequested>,
             id: RequestId<TimerRequested>,
             out: &mut Out<Msg, Self>| {
                if this.settling == Some(id)
                    && matches!(answer, Answer::Response(_))
                    && let Some(hold) = this.hold.take()
                {
                    out.send(WorkFinished);
                    out.cancel(hold);
                }
            },
        )
        .on(
            |_: &mut Self,
             _: Answer<'_, SuspendHold>,
             _: RequestId<SuspendHold>,
             _: &mut Out<Msg, Self>| {},
        )
        .on(|this: &mut Self, _: &Resumed, _: &mut Out<Msg, Self>| this.state.resume())
        .on(|this: &mut Self, _: &Recovered, out: &mut Out<Msg, Self>| {
            if this.state.recover() {
                let _ = out.request(TimerRequested {
                    when: When::After(77),
                });
            }
        });
    }
}

#[test]
fn a_recovery_under_way_does_not_end_a_suspend_or_restart_its_participant() {
    for (delay, first) in [(200, "settled"), (700, ASKED.name())] {
        for seed in 0..32 {
            let messages = simulate(
                App::builder()
                    .add_plugin(ganzir_suspend::plugin(
                        decisions().keeps_running::<Preparation>(),
                    ))
                    .add_plugin(ganzir_time::plugin(SimTime))
                    .add_plugin(Control::new([
                        (100, Action::Recover(ASKED)),
                        (200, Action::Suspend),
                        (1_500, Action::Resume),
                    ]))
                    .add_plugin(Preparation(500))
                    .add_plugin(RecoveringParticipant {
                        state: SuspendState::default(),
                        delay,
                        settling: None,
                        hold: None,
                    }),
                seed,
            );
            let sequence = recovery_sequence(&messages);
            assert_eq!(sequence.get(2), Some(&first));
            assert_eq!(
                &sequence[sequence.len() - 4..],
                ["resume", "prepare", RESUMED.name(), "resume done"]
            );
            let restarts: Vec<_> = messages
                .iter()
                .enumerate()
                .filter_map(|(index, msg)| {
                    matches!(
                        msg,
                        Msg::TimerRequested(TimerRequested {
                            when: When::After(77)
                        })
                    )
                    .then_some(index)
                })
                .collect();
            let resumed = messages
                .iter()
                .position(
                    |msg| matches!(msg, Msg::Recovered(recovered) if recovered.reason == RESUMED),
                )
                .expect("resume recovery");
            assert!(matches!(restarts.as_slice(), [restart] if *restart > resumed));
        }
    }
}

#[test]
fn open_groups_change_and_disappear_before_settlement() {
    for seed in 0..32 {
        let messages = simulate(
            App::builder()
                .add_plugin(ganzir_suspend::plugin_with(
                    decisions(),
                    SuspendOptions::default().with_settle_ms(250),
                ))
                .add_plugin(ganzir_time::plugin(SimTime))
                .add_plugin(Control::new([(100, Action::Suspend)]))
                .add_plugin_as("first", Busy::new("first", 270))
                .add_plugin_as("second", Busy::new("second", 900)),
            seed,
        );
        let snapshots: Vec<_> = messages
            .iter()
            .filter_map(|msg| match msg {
                Msg::SuspendStatus(SuspendStatus::Suspending {
                    held, slow: true, ..
                }) => Some(held),
                _ => None,
            })
            .collect();
        assert!(
            snapshots
                .iter()
                .any(|snapshot| **snapshot == group("second 1"))
        );
        assert!(
            snapshots
                .iter()
                .any(|snapshot| **snapshot == group("second 2"))
        );
        assert_eq!(
            messages
                .iter()
                .filter(|m| matches!(m, Msg::SuspendHoldUpdated(SuspendHoldUpdated::Updated)))
                .count(),
            2
        );
        let settled = messages
            .iter()
            .position(|m| matches!(m, Msg::SuspendDone(_)))
            .expect("suspend response");
        assert!(matches!(
            messages[settled - 1],
            Msg::SuspendStatus(SuspendStatus::Suspended)
        ));
    }
}

fn cancellation_for(recorder: &Recorder<Msg>, id: u64) -> Option<Canceled> {
    recorder
        .delivered()
        .find_map(|envelope| match (envelope.route, &envelope.msg) {
            (Route::Response { id: response, .. }, Msg::Cancellation(cancel)) if response == id => {
                Some(cancel.how)
            }
            _ => None,
        })
}

struct RequestsDuringStopping(Option<HoldKey>);

impl LogicDefinition for RequestsDuringStopping {
    type Command = Infallible;
    type Outcome = Infallible;

    fn name() -> Cow<'static, str> {
        "requests-during-stopping".into()
    }
}

impl Logic<Msg> for RequestsDuringStopping {
    fn wire(w: &mut Wiring<Self, Msg>) {
        w.on(|this: &mut Self, _: &Stopping, out: &mut Out<Msg, Self>| {
            this.0 = out.hold("waiting for Requests sent during Stopping");
            let _ = out.request(Suspend);
            let _ = out.request(Resume);
        })
        .on(
            |_: &mut Self,
             _: Answer<'_, Suspend>,
             _: RequestId<Suspend>,
             _: &mut Out<Msg, Self>| {},
        )
        .on(
            |this: &mut Self,
             _: Answer<'_, Resume>,
             _: RequestId<Resume>,
             out: &mut Out<Msg, Self>| {
                out.release(this.0.take().expect("Stopping Hold"));
            },
        );
    }
}

#[test]
fn stopping_ends_active_queued_and_new_suspend_and_resume_requests() {
    for seed in 0..32 {
        let mut cfg = config(seed);
        cfg.shutdown_at = Some(VirtualTime(1_000));
        let recorder = record(
            App::builder()
                .add_plugin(ganzir_suspend::plugin(
                    decisions().keeps_running::<RequestsDuringStopping>(),
                ))
                .add_plugin(ganzir_time::plugin(SimTime))
                .add_plugin(Control::new([
                    (100, Action::Suspend),
                    (200, Action::Resume),
                ]))
                .add_plugin(Busy::new("item 1", 5_000))
                .add_plugin(RequestsDuringStopping(None)),
            cfg,
        );
        let mut stopping = false;
        let mut phases = Vec::new();
        for envelope in recorder.delivered() {
            if matches!(envelope.msg, Msg::Stopping(_)) {
                stopping = true;
            }
            if let Route::Request { id, .. } = envelope.route
                && matches!(envelope.msg, Msg::Suspend(_) | Msg::Resume(_))
            {
                phases.push(stopping);
                assert_eq!(cancellation_for(&recorder, id), Some(Canceled::Stopped));
            }
            assert!(!matches!(
                envelope.msg,
                Msg::SuspendDone(_) | Msg::ResumeDone(_) | Msg::Resumed(_)
            ));
        }
        assert_eq!(phases, [false, false, true, true]);
        let hold = recorder
            .delivered()
            .find_map(|envelope| match (&envelope.msg, envelope.route) {
                (Msg::SuspendHold(_), Route::Request { id, .. }) => Some(id),
                _ => None,
            })
            .expect("participant held the suspend open at Stopping");
        assert_eq!(cancellation_for(&recorder, hold), Some(Canceled::Stopped));
    }
}

#[test]
fn stopping_cancels_the_resume_while_its_pending_recovery_finishes() {
    for seed in 0..32 {
        let mut cfg = config(seed);
        cfg.shutdown_at = Some(VirtualTime(1_000));
        let recorder = record(
            App::builder()
                .add_plugin(ganzir_suspend::plugin(
                    decisions().keeps_running::<Preparation>(),
                ))
                .add_plugin(ganzir_time::plugin(SimTime))
                .add_plugin(Control::new([
                    (100, Action::Suspend),
                    (200, Action::Resume),
                ]))
                .add_plugin(Preparation(5_000)),
            cfg,
        );
        let resume = recorder
            .delivered()
            .find_map(|envelope| match (envelope.route, &envelope.msg) {
                (Route::Request { id, .. }, Msg::Resume(_)) => Some(id),
                _ => None,
            })
            .expect("resume request");
        assert_eq!(cancellation_for(&recorder, resume), Some(Canceled::Stopped));
        let steps: Vec<_> = recorder
            .delivered()
            .filter_map(|e| match &e.msg {
                Msg::PrepareRecovery(_) => Some("prepare"),
                Msg::Stopping(_) => Some("stopping"),
                Msg::RecoveryPrepared(_) => Some("prepared"),
                Msg::Recovered(recovered) => Some(recovered.reason.name()),
                Msg::ResumeDone(_) | Msg::SuspendStatus(SuspendStatus::Running)
                    if e.cause.is_some() =>
                {
                    Some("running")
                }
                _ => None,
            })
            .collect();
        assert_eq!(
            steps,
            ["running", "prepare", "stopping", "prepared", RESUMED.name()]
        );
    }
}

struct SleepHook {
    wakes_at_ms: u64,
    woke: bool,
    owns_suspend: bool,
}

impl SleepHook {
    /// A hook that suspends on Started and wakes after `wakes_at_ms`.
    fn waking_at(wakes_at_ms: u64) -> Self {
        Self {
            wakes_at_ms,
            woke: false,
            owns_suspend: false,
        }
    }
}

impl LogicDefinition for SleepHook {
    type Command = Infallible;
    type Outcome = Infallible;

    fn name() -> Cow<'static, str> {
        "sleep-hook".into()
    }
}

impl Logic<Msg> for SleepHook {
    fn wire(w: &mut Wiring<Self, Msg>) {
        w.on(|hook: &mut Self, _: &Started, out: &mut Out<Msg, Self>| {
            let _ = out.request(Suspend);
            // Model the application receiving its wake event.
            let _ = out.request(TimerRequested {
                when: When::After(hook.wakes_at_ms),
            });
        })
        .on(|hook: &mut Self, _: &Resumed, _: &mut Out<Msg, Self>| hook.owns_suspend = false)
        .on(
            |hook: &mut Self,
             answer: Answer<'_, TimerRequested>,
             _: RequestId<TimerRequested>,
             out: &mut Out<Msg, Self>| {
                if matches!(answer, Answer::Response(_)) {
                    hook.woke = true;
                    hook.resume_if_ready(out);
                }
            },
        )
        .on(
            |hook: &mut Self,
             answer: Answer<'_, Suspend>,
             _: RequestId<Suspend>,
             out: &mut Out<Msg, Self>| {
                hook.owns_suspend = matches!(answer, Answer::Response(SuspendDone::Started));
                hook.resume_if_ready(out);
            },
        )
        .on(|_: &mut Self, _: Answer<'_, Resume>, _: RequestId<Resume>, _: &mut Out<Msg, Self>| {});
    }
}

impl SleepHook {
    fn resume_if_ready(&mut self, out: &mut Out<Msg, Self>) {
        if self.woke && std::mem::take(&mut self.owns_suspend) {
            let _ = out.request(Resume);
        }
    }
}

#[test]
fn waking_before_the_suspend_settles_resumes_after_the_ownership_response() {
    for seed in 0..32 {
        let messages = simulate(
            App::builder()
                .add_plugin(ganzir_suspend::plugin(
                    Decisions::default()
                        .keeps_running::<TimeLogic>()
                        .keeps_running::<SleepHook>(),
                ))
                .add_plugin(ganzir_time::plugin(SimTime))
                .add_plugin(Busy::new("item 1", 200))
                .add_plugin(SleepHook::waking_at(100)),
            seed,
        );
        let wake = messages
            .iter()
            .position(|msg| matches!(msg, Msg::TimerFired(TimerFired { now }) if now.0 == 100))
            .expect("wake");
        let answer = messages
            .iter()
            .position(|msg| matches!(msg, Msg::SuspendDone(SuspendDone::Started)))
            .expect("ownership answer");
        assert!(wake < answer);
        assert_eq!(
            recovery_sequence(&messages),
            [
                "suspend",
                "settled",
                "suspend done",
                "resume",
                RESUMED.name(),
                "resume done",
            ]
        );
    }
}

#[test]
fn a_hook_drops_its_claim_when_someone_else_resumes() {
    for seed in 0..32 {
        let messages = simulate(
            App::builder()
                .add_plugin(ganzir_suspend::plugin(
                    decisions().keeps_running::<SleepHook>(),
                ))
                .add_plugin(ganzir_time::plugin(SimTime))
                .add_plugin(Control::new([
                    (1_000, Action::Resume),
                    (2_000, Action::Suspend),
                ]))
                .add_plugin(SleepHook::waking_at(3_000)),
            seed,
        );
        assert!(
            messages
                .iter()
                .any(|msg| matches!(msg, Msg::TimerFired(TimerFired { now }) if now.0 == 3_000))
        );
        assert_eq!(
            recovery_sequence(&messages),
            [
                "suspend",
                "suspend done",
                "resume",
                RESUMED.name(),
                "resume done",
                "suspend",
                "suspend done",
            ]
        );
        assert!(matches!(
            messages
                .iter()
                .rfind(|msg| matches!(msg, Msg::SuspendStatus(_))),
            Some(Msg::SuspendStatus(SuspendStatus::Suspended))
        ));
    }
}
