//! Handler-level checks for clock and transition boundaries.

use ganzir_test::Seed;

use super::*;

ganzir_macros::messages! {
    enum Msg {
        Suspended(Suspended),
        Resumed(Resumed),
        SuspendConfirmed(SuspendConfirmed),
        SuspendHold(SuspendHold),
        SuspendHoldEnded(SuspendHoldEnded),
        UpdateSuspendHold(UpdateSuspendHold),
        SuspendHoldUpdated(SuspendHoldUpdated),
        SuspendStatus(SuspendStatus),
        TimerRequested(TimerRequested),
        TimerFired(TimerFired),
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
    }
}

#[test]
fn ticks_publish_time_and_only_forward_jumps_past_the_threshold_recover() {
    let mut seed = Seed::new();
    let mut suspend = plugin(Decisions::default());
    let started = seed
        .deliver(&mut suspend, Msg::Started(Started))
        .expect("wired");
    assert!(
        started
            .sent()
            .any(|msg| matches!(msg, Msg::SuspendStatus(SuspendStatus::Running)))
    );

    let threshold = CLOCK_TICK_MS + CLOCK_JUMP_MS;
    for (now, recovers) in [
        (1_000, false),
        (1_000 + threshold, false),
        (1_001 + 2 * threshold, true),
        (0, false),
    ] {
        let id = suspend.tick.expect("next tick");
        let out = seed
            .respond(&mut suspend, id, TimerFired { now: Instant(now) })
            .expect("wired");
        assert!(
            out.sent()
                .any(|msg| msg == &Msg::ClockTick(ClockTick { now_ms: now }))
        );
        assert_eq!(
            out.sent().any(|msg| msg
                == &Msg::Recovered(Recovered {
                    reason: HOST_SLEPT,
                    now_ms: Some(now),
                })),
            recovers
        );
    }
}

#[test]
fn a_confirmation_without_holds_settles_and_withdraws_the_slow_timer() {
    let mut seed = Seed::new();
    let mut suspend = plugin(Decisions::default());
    let out = seed
        .deliver(&mut suspend, Msg::Suspend(Suspend))
        .expect("wired");
    assert!(matches!(
        out.confirmations().next(),
        Some((Msg::Suspended(_), Msg::SuspendConfirmed(_)))
    ));
    assert!(!out.sent().any(|msg| matches!(msg, Msg::SuspendDone(_))));
    let timer = suspend.settle.expect("slow timer");
    let out = seed
        .deliver(&mut suspend, Msg::SuspendConfirmed(SuspendConfirmed(())))
        .expect("wired");
    assert_eq!(out.cancels::<TimerRequested>().next(), Some(timer));
    assert!(
        out.sent()
            .any(|msg| matches!(msg, Msg::SuspendStatus(SuspendStatus::Suspended)))
    );
    assert!(
        out.sent()
            .any(|msg| matches!(msg, Msg::SuspendDone(SuspendDone::Started)))
    );
    assert!(suspend.settle.is_none());
}

#[test]
fn the_tick_continues_when_the_time_plugin_stops_its_old_timer() {
    let mut seed = Seed::new();
    let mut suspend = plugin(Decisions::default());
    let _ = seed
        .deliver(&mut suspend, Msg::Started(Started))
        .expect("wired");
    let old = suspend.tick.expect("next tick");
    let _ = seed
        .canceled(&mut suspend, old, Canceled::Stopped)
        .expect("wired");
    assert!(suspend.tick.is_some_and(|id| id != old));
}
