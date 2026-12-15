//! Shared by the integration tests: a Message enum over the time plugin's
//! types, and real `Reply`s minted through `Outside`.

#![allow(dead_code, reason = "each test binary uses part of this")]
#![allow(clippy::expect_used, clippy::panic, reason = "tests")]

use ganzir::{Outside, Reply};
use ganzir_log::{Format, Head, Kind, Level, Payload, PluginRef, render};
use ganzir_time::{TimeCommand, TimeIs, TimeOutcome, TimerFired, TimerRequested, When};
use ganzir_time_sim::SimTime;

ganzir_macros::messages! {
    #[derive(serde::Serialize)]
    pub enum Msg {
        TimeIs(TimeIs),
        TimerRequested(TimerRequested),
        TimerFired(TimerFired),
        TimeOutcome(TimeOutcome),
    }
}

/// 2026-11-22T06:10:37.882Z.
pub const T: u64 = 1_795_327_837_882;

/// `n` `Sleep` Commands for `After(60000)`, from the time plugin's own
/// handler, whose Replies are numbered from `first`.
pub fn sleeps(first: u64, n: usize) -> Vec<TimeCommand> {
    let mut outside = Outside::<Msg>::new();
    for _ in 0..first {
        outside.pending::<TimerRequested>();
    }
    let (mut time, _) = ganzir_time::plugin(SimTime);
    (0..n)
        .map(|_| {
            let out = outside
                .deliver(
                    &mut time,
                    Msg::TimerRequested(TimerRequested {
                        when: When::After(60_000),
                    }),
                    None,
                    false,
                )
                .expect("time handles TimerRequested");
            match out.commands() {
                [command @ TimeCommand::Sleep { .. }] => command.clone(),
                other => panic!("expected one Sleep, got {other:?}"),
            }
        })
        .collect()
}

/// The Reply a `Sleep` carries.
pub fn reply_of(command: &TimeCommand) -> Reply<TimerRequested> {
    match command {
        TimeCommand::Sleep { reply, .. } => *reply,
        other => panic!("expected a Sleep, got {other:?}"),
    }
}

/// A head at [`T`] with only the required fields.
pub fn head(level: Level, kind: Kind) -> Head<'static> {
    Head::new(T, level, kind)
}

/// The usual delivery head: `D #85 84 3:demo`.
pub fn delivery(kind: Kind) -> Head<'static> {
    Head {
        seq: Some(85),
        cause: Some(84),
        plugin: Some(PluginRef {
            order: 3,
            name: "demo",
        }),
        ..head(Level::Debug, kind)
    }
}

/// Both renderings of `value` under `head`.
pub fn both<T: serde::Serialize + ?Sized>(head: &Head<'_>, value: &T) -> (String, String) {
    let payload = Payload::from_serialize(value).expect("serializable payload");
    lines(head, &payload)
}

/// Both renderings of `payload` under `head`.
pub fn lines(head: &Head<'_>, payload: &Payload) -> (String, String) {
    let text = render(Format::Text, head, payload, None);
    let json = render(Format::Json, head, payload, None);
    (text.line, json.line)
}

/// Asserts both renderings of `value` under `head`.
#[track_caller]
pub fn check<T: serde::Serialize + ?Sized>(head: &Head<'_>, value: &T, text: &str, json: &str) {
    let (got_text, got_json) = both(head, value);
    assert_eq!(got_text, text);
    assert_eq!(got_json, json);
}
