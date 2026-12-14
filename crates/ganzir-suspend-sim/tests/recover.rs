//! The suspend plugin's clock and recovery in an application under simulation,
//! with the time plugin on a host that sleeps ([`SleepingSimTime`]) and a
//! requester that asks for recovery. Every test runs under several seeds.
#![allow(
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    reason = "tests"
)]

#[path = "support/log_capture.rs"]
mod log_capture;

use std::borrow::Cow;
use std::convert::Infallible;

use ganzir_suspend::messages::{
    ClockTick, PrepareRecovery, Recover, RecoverStarted, Recovered, RecoveryPrepared,
    RecoveryReason, Resumed, SuspendStatus, Suspended,
};
use ganzir_suspend::{CLOCK_JUMP_MS, CLOCK_TICK_MS, Decisions, HOST_SLEPT, RESUMED};
use ganzir_suspend_sim::SleepingSimTime;

mod support;
use ganzir::{
    Answer, App, AppBuilder, ExitReason, HoldKey, Logic, LogicDefinition, Out, Plugins, RequestId,
    Started, Stopping, Wiring,
};
use ganzir_ecosystem_sim::{Sim, VirtualTime};
use ganzir_sim::{Record, Recorder, SimConfig, SimExit, run};
use ganzir_time::{TimeIs, TimeOutcome, TimerFired, TimerRequested};
use ganzir_time_sim::SimTime;
use support::{Action, Control, Preparation};

const SEEDS: core::ops::Range<u64> = 0..4;
const MINUTE: u64 = 60_000;
const HOUR: u64 = 60 * MINUTE;

/// A reason the application defines, as any consumer of the plugin does.
const ASKED: RecoveryReason = RecoveryReason("asked");

ganzir_macros::messages! {
    pub enum Msg {
        TimeIs(TimeIs),
        TimerRequested(TimerRequested),
        TimerFired(TimerFired),
        TimeOutcome(TimeOutcome),
        ClockTick(ClockTick),
        Suspended(Suspended),
        Resumed(Resumed),
        SuspendConfirmed(ganzir_suspend::messages::SuspendConfirmed),
        SuspendHold(ganzir_suspend::messages::SuspendHold),
        SuspendHoldEnded(ganzir_suspend::messages::SuspendHoldEnded),
        UpdateSuspendHold(ganzir_suspend::messages::UpdateSuspendHold),
        SuspendHoldUpdated(ganzir_suspend::messages::SuspendHoldUpdated),
        SuspendStatus(SuspendStatus),
        PrepareRecovery(PrepareRecovery),
        RecoveryPrepared(RecoveryPrepared),
        Recovered(Recovered),
        Recover(Recover),
        Suspend(ganzir_suspend::messages::Suspend),
        SuspendDone(ganzir_suspend::messages::SuspendDone),
        Resume(ganzir_suspend::messages::Resume),
        ResumeDone(ganzir_suspend::messages::ResumeDone),
        RecoverStarted(RecoverStarted),
    }
}

/// Sends one [`Recover`] for each reason in its script on Started.
struct Requester(Vec<RecoveryReason>);

impl LogicDefinition for Requester {
    type Command = Infallible;
    type Outcome = Infallible;
    fn name() -> Cow<'static, str> {
        "requester".into()
    }
}

impl Logic<Msg> for Requester {
    fn wire(w: &mut Wiring<Self, Msg>) {
        w.on(|r: &mut Self, _: &Started, out: &mut Out<Msg, Self>| {
            for reason in &r.0 {
                let _ = out.request(Recover { reason: *reason });
            }
        })
        .on(
            |_: &mut Self,
             _: Answer<'_, Recover>,
             _: RequestId<Recover>,
             _: &mut Out<Msg, Self>| {},
        );
    }
}

/// A requester that never asks.
fn quiet() -> Requester {
    Requester(Vec::new())
}

fn application<T>(
    time: T,
    preparation: Preparation,
    requester: Requester,
    control: Control,
    decisions: Decisions,
) -> AppBuilder<Sim, Msg, impl Plugins<Sim, Msg> + use<T>>
where
    T: ganzir::AdapterFor<ganzir_time::TimeLogic, Ecosystem = Sim>,
{
    App::builder()
        .add_plugin(ganzir_suspend::plugin(
            decisions
                .keeps_running::<ganzir_time::TimeLogic>()
                .keeps_running::<Requester>()
                .keeps_running::<Preparation>()
                .keeps_running::<Control>(),
        ))
        .add_plugin(preparation)
        .add_plugin(control)
        .add_plugin(ganzir_time::plugin(time))
        .add_plugin(requester)
}

fn config(seed: u64, shutdown_at: u64) -> SimConfig {
    SimConfig {
        seed,
        shutdown_at: Some(VirtualTime(shutdown_at)),
        driver: ganzir::DriverSettings {
            starting_deadline: None,
            stopping_deadline: None,
            ..SimConfig::default().driver
        },
        ..SimConfig::default()
    }
}

/// What a test sees of one run.
struct Ran {
    rec: Recorder<Msg>,
}

impl Ran {
    /// Every delivered Message `pick` picks out, in delivery order.
    fn delivered<T: Clone>(&self, pick: impl Fn(&Msg) -> Option<T>) -> Vec<T> {
        self.rec.delivered().filter_map(|e| pick(&e.msg)).collect()
    }

    fn recovered(&self) -> Vec<Recovered> {
        self.delivered(|m| match m {
            Msg::Recovered(r) => Some(*r),
            _ => None,
        })
    }

    fn ticks(&self) -> Vec<u64> {
        self.delivered(|m| match m {
            Msg::ClockTick(t) => Some(t.now_ms),
            _ => None,
        })
    }

    fn preparations(&self) -> usize {
        self.delivered(|m| matches!(m, Msg::PrepareRecovery(_)).then_some(()))
            .len()
    }

    /// The index in the records of the first record `matches` picks out.
    fn first(&self, matches: impl Fn(&Record<Msg>) -> bool) -> Option<usize> {
        self.rec.records.iter().position(matches)
    }

    /// The index of the first delivery `matches` picks out.
    fn first_delivered(&self, matches: impl Fn(&Msg) -> bool) -> Option<usize> {
        self.first(|r| matches!(r, Record::Delivered(e) if matches(&e.msg)))
    }
}

/// Runs the application once per seed until `shutdown_at`, on a host that
/// sleeps as `time` says, checking each run with `check`.
fn each_seed(
    time: &SleepingSimTime,
    preparation: Preparation,
    requester: impl Fn() -> Requester,
    shutdown_at: u64,
    check: impl Fn(&Ran),
) {
    for seed in SEEDS {
        let mut rec = Recorder::new();
        let exit = run(
            application(
                time.clone(),
                preparation.clone(),
                requester(),
                Control::default(),
                Decisions::default(),
            )
            .build()
            .expect("valid wiring"),
            config(seed, shutdown_at),
            &mut rec,
        );
        assert_eq!(
            exit.exit,
            SimExit::Exited(ExitReason::Clean),
            "seed {seed}: {exit}"
        );
        check(&Ran { rec });
    }
}

#[test]
fn the_application_passes_preflight() -> Result<(), ganzir::PreflightReport> {
    let _ = application(
        SleepingSimTime::default(),
        Preparation(0),
        quiet(),
        Control::default(),
        Decisions::default(),
    )
    .build()?;
    Ok(())
}
ganzir_test::determinism_test!(
    the_application_is_deterministic,
    application(
        SleepingSimTime::new([(10 * MINUTE, 2 * HOUR), (3 * HOUR, 30_000)]),
        Preparation(0),
        Requester(vec![ASKED]),
        Control::default(),
        Decisions::default(),
    ),
    SimConfig {
        shutdown_at: Some(VirtualTime(4 * HOUR)),
        driver: ganzir::DriverSettings {
            starting_deadline: None,
            stopping_deadline: None,
            ..SimConfig::default().driver
        },
        ..SimConfig::default()
    }
);

#[test]
fn a_host_that_slept_two_hours_recovers_once_after_the_step() {
    // Asleep from 10:02.5, part-way between two ticks, for 2 hours.
    let asleep = 10 * MINUTE + 2_500;
    let awake = asleep + 2 * HOUR;
    each_seed(
        &SleepingSimTime::new([(asleep, 2 * HOUR)]),
        Preparation(0),
        quiet,
        awake + 10 * MINUTE,
        |ran| {
            let after = ran
                .ticks()
                .into_iter()
                .find(|t| *t > asleep)
                .expect("a tick");
            assert!((awake..=awake + CLOCK_TICK_MS).contains(&after), "{after}");
            assert_eq!(
                ran.recovered(),
                [Recovered {
                    reason: HOST_SLEPT,
                    now_ms: Some(after),
                }]
            );
            assert_eq!(ran.preparations(), 1);
            // The step runs before `Recovered`, which comes only once it
            // has reported.
            let prepare = ran
                .first_delivered(|m| matches!(m, Msg::PrepareRecovery(_)))
                .expect("prepare");
            let prepared = ran
                .first_delivered(|m| matches!(m, Msg::RecoveryPrepared(_)))
                .expect("prepared");
            let recovered = ran
                .first_delivered(|m| matches!(m, Msg::Recovered(_)))
                .expect("recovered");
            assert!(
                prepare < prepared && prepared < recovered,
                "{prepare} {prepared} {recovered}"
            );
        },
    );
}

#[test]
fn a_sleep_under_the_threshold_recovers_nothing() {
    each_seed(
        &SleepingSimTime::new([(10 * MINUTE, CLOCK_JUMP_MS - CLOCK_TICK_MS)]),
        Preparation(0),
        quiet,
        HOUR,
        |ran| {
            assert!(ran.recovered().is_empty());
            assert_eq!(ran.preparations(), 0);
            // The ticks went on through it.
            assert!(ran.ticks().len() > 600, "{}", ran.ticks().len());
        },
    );
}

#[test]
fn a_recover_request_with_its_own_reason_is_answered_after_one_recovered() {
    each_seed(
        &SleepingSimTime::default(),
        Preparation(0),
        || Requester(vec![ASKED]),
        MINUTE,
        |ran| {
            assert_eq!(ran.preparations(), 1);
            // Asked before the first tick, so there is no time yet.
            assert_eq!(
                ran.recovered(),
                [Recovered {
                    reason: ASKED,
                    now_ms: None
                }]
            );
            let recovered = ran
                .first_delivered(|m| matches!(m, Msg::Recovered(_)))
                .expect("recovered");
            let started = ran
                .first_delivered(|m| matches!(m, Msg::RecoverStarted(_)))
                .expect("answered");
            assert!(recovered < started);
        },
    );
}

#[test]
fn the_callers_step_runs_to_completion_before_recovered() {
    // The step takes longer than a tick, so the first tick is delivered
    // while recovery waits for it.
    each_seed(
        &SleepingSimTime::default(),
        Preparation(CLOCK_TICK_MS + 2_000),
        || Requester(vec![ASKED]),
        MINUTE,
        |ran| {
            assert_eq!(ran.preparations(), 1);
            let first_tick = ran
                .first_delivered(|m| matches!(m, Msg::ClockTick(_)))
                .expect("a tick");
            let prepared = ran
                .first_delivered(|m| matches!(m, Msg::RecoveryPrepared(_)))
                .expect("prepared");
            let recovered = ran
                .first_delivered(|m| matches!(m, Msg::Recovered(_)))
                .expect("recovered");
            assert!(
                first_tick < prepared && prepared < recovered,
                "{first_tick} {prepared} {recovered}"
            );
            // The time is the one when recovery started, before any tick.
            assert_eq!(ran.recovered()[0].now_ms, None);
        },
    );
}

#[test]
fn two_requests_while_one_is_pending_give_one_recovered_and_answer_both() {
    each_seed(
        &SleepingSimTime::default(),
        // The second arrives while the first's step is still running.
        Preparation(1_000),
        || Requester(vec![ASKED, RecoveryReason("again")]),
        MINUTE,
        |ran| {
            assert_eq!(ran.preparations(), 1);
            assert_eq!(
                ran.recovered(),
                [Recovered {
                    reason: ASKED,
                    now_ms: None
                }]
            );
            let answered = ran.delivered(|m| match m {
                Msg::RecoverStarted(s) => Some(*s),
                _ => None,
            });
            assert_eq!(answered, [RecoverStarted, RecoverStarted]);
        },
    );
}

#[test]
fn with_no_sleeps_it_matches_sim_time_record_for_record() {
    for seed in SEEDS {
        let records = |rec: &Recorder<Msg>| -> Vec<String> {
            rec.records.iter().map(|r| format!("{r:?}")).collect()
        };
        let mut sim = Recorder::new();
        let _ = run(
            application(
                SimTime,
                Preparation(0),
                Requester(vec![ASKED]),
                Control::default(),
                Decisions::default(),
            )
            .build()
            .expect("valid wiring"),
            config(seed, 2 * HOUR),
            &mut sim,
        );
        let mut sleeping = Recorder::new();
        let _ = run(
            application(
                SleepingSimTime::default(),
                Preparation(0),
                Requester(vec![ASKED]),
                Control::default(),
                Decisions::default(),
            )
            .build()
            .expect("valid wiring"),
            config(seed, 2 * HOUR),
            &mut sleeping,
        );
        assert!(records(&sim).len() > 1_000, "seed {seed}");
        let (sim, sleeping) = (records(&sim), records(&sleeping));
        let differ = sim.iter().zip(&sleeping).position(|(a, b)| a != b);
        assert_eq!(differ.map(|i| (&sim[i], &sleeping[i])), None, "seed {seed}");
        assert_eq!(sim.len(), sleeping.len(), "seed {seed}");
    }
}

#[test]
fn a_sleep_while_suspended_recovers_only_at_the_resume_with_the_resumed_reason() {
    let asleep = 2 * MINUTE;
    let resume = asleep + 3 * HOUR + MINUTE;
    for seed in SEEDS {
        // The control uses a timer measured in awake time.
        let control = Control::new([
            (MINUTE, Action::Suspend),
            (resume - 3 * HOUR, Action::Resume),
        ]);
        let app = application(
            SleepingSimTime::new([(asleep, 3 * HOUR)]),
            Preparation(0),
            quiet(),
            control,
            Decisions::default(),
        );
        let mut rec = Recorder::new();
        let logs = LogBuffer::default();
        let writer = logs.clone();
        let subscriber = tracing_subscriber::fmt()
            .with_ansi(false)
            .without_time()
            .with_writer(move || writer.clone())
            .finish();
        let exit = tracing::dispatcher::with_default(&log_capture::dispatch(subscriber), || {
            run(
                app.build().expect("valid wiring"),
                config(seed, resume + MINUTE),
                &mut rec,
            )
        });
        let logs = String::from_utf8(logs.0.lock().expect("lock").clone()).expect("utf8");
        let deferred: Vec<_> = logs
            .lines()
            .filter(|line| line.contains("recovery deferred while suspended"))
            .collect();
        assert_eq!(deferred.len(), 1, "{logs}");
        assert!(deferred[0].contains("gap_minutes=180"), "{}", deferred[0]);
        assert!(!logs.contains("clock jumped"), "{logs}");
        let recovered = logs
            .lines()
            .find(|line| line.contains("recovered"))
            .expect("recovered log");
        assert!(
            recovered.contains("reason=\"resumed\"") && !recovered.contains("gap_minutes"),
            "{recovered}"
        );
        let resumed = logs
            .lines()
            .find(|line| line.contains("ganzir_suspend: resumed"))
            .expect("resume log");
        assert!(resumed.contains("suspended_minutes="), "{resumed}");
        assert_eq!(exit.exit, SimExit::Exited(ExitReason::Clean), "{exit}");
        assert_eq!(
            rec.delivered()
                .filter(|e| matches!(e.msg, Msg::PrepareRecovery(_)))
                .count(),
            1
        );
        let sequence: Vec<_> = rec
            .delivered()
            .filter_map(|e| match e.msg {
                Msg::Resumed(_) => Some("resumed"),
                Msg::Recovered(recovered) => Some(recovered.reason.name()),
                _ => None,
            })
            .collect();
        assert_eq!(sequence, ["resumed", RESUMED.name()]);
    }
}

/// Keeps Stopping open until a recovery.
struct Drain {
    hold: Option<HoldKey>,
    late_suspend: bool,
}

impl LogicDefinition for Drain {
    type Command = Infallible;
    type Outcome = Infallible;
    fn name() -> Cow<'static, str> {
        "drain".into()
    }
}

impl Logic<Msg> for Drain {
    fn wire(w: &mut Wiring<Self, Msg>) {
        w.on(|this: &mut Self, _: &Stopping, out: &mut Out<Msg, Self>| {
            this.hold = out.hold("waiting for the sleeping host");
            if this.late_suspend {
                // A Suspended Fact from another flow arriving after Stopping.
                out.send(Suspended);
            }
        })
        .on(|this: &mut Self, _: &Recovered, out: &mut Out<Msg, Self>| {
            if let Some(hold) = this.hold.take() {
                out.release(hold);
            }
        });
    }
}

#[test]
fn stopping_after_a_suspend_detects_a_later_sleep() {
    let stopping = 2 * MINUTE;
    let asleep = stopping + 2 * CLOCK_TICK_MS + CLOCK_TICK_MS / 2;
    for (seed, late_suspend) in SEEDS.flat_map(|seed| [(seed, false), (seed, true)]) {
        let control = Control::new([(MINUTE, Action::Detach)]);
        let app = application(
            SleepingSimTime::new([(asleep, 2 * HOUR)]),
            Preparation(0),
            quiet(),
            control,
            Decisions::default().keeps_running::<Drain>(),
        )
        .add_plugin(Drain {
            hold: None,
            late_suspend,
        });
        let mut rec = Recorder::new();
        let exit = run(
            app.build().expect("valid wiring"),
            SimConfig {
                driver: ganzir::DriverSettings {
                    stopping_deadline: Some(ganzir_ecosystem_sim::VirtualDuration(3 * HOUR)),
                    ..SimConfig::default().driver
                },
                ..config(seed, stopping)
            },
            &mut rec,
        );
        assert_eq!(
            exit.exit,
            SimExit::Exited(ExitReason::Clean),
            "seed {seed}: {exit}"
        );
        let phases: Vec<_> = rec
            .delivered()
            .filter_map(|e| match e.msg {
                Msg::Suspended(_) => Some("suspended"),
                Msg::Stopping(_) => Some("stopping"),
                Msg::Recovered(Recovered {
                    reason: HOST_SLEPT, ..
                }) => Some("recovered"),
                _ => None,
            })
            .collect();
        let expected: &[_] = if late_suspend {
            &["suspended", "stopping", "suspended", "recovered"]
        } else {
            &["suspended", "stopping", "recovered"]
        };
        assert_eq!(phases, expected);
        let awake = asleep + 2 * HOUR;
        assert!(rec.delivered().any(|e| matches!(
            e.msg,
            Msg::Recovered(Recovered { now_ms: Some(at), .. }) if (awake..=awake + CLOCK_TICK_MS).contains(&at)
        )));
    }
}

#[derive(Clone, Default)]
struct LogBuffer(std::sync::Arc<std::sync::Mutex<Vec<u8>>>);

impl std::io::Write for LogBuffer {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().expect("lock").extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}
