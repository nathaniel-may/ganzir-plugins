//! Snapshot tests: each expected line is written out in full, in both
//! outputs.

#![allow(clippy::expect_used, clippy::panic, reason = "tests")]
#![allow(
    clippy::std_instead_of_alloc,
    clippy::std_instead_of_core,
    reason = "tests"
)]

mod common;

use std::collections::BTreeMap;

use common::{Msg, T, both, check, delivery, head, lines, reply_of, sleeps};
use ganzir::{Cancel, Canceled, Cancellation, Reply, Started};
use ganzir_log::{
    DigestOver, DigestReport, Error, Format, Head, Kind, Level, Name, Payload, PluginRef, Value,
    format_from_args, render, report_line, roster_line, run_line,
};
use ganzir_run::InstanceId;
use ganzir_time::{Instant, TimeCommand, TimeIs, TimeOutcome, TimerFired, TimerRequested, When};
use serde::Serialize;

const TS: &str = "2026-11-22T06:10:37.882Z";

fn time_plugin() -> Option<PluginRef<'static>> {
    Some(PluginRef {
        order: 0,
        name: "time",
    })
}

// ---- Kinds and glyphs ----

#[test]
fn glyphs_by_code_point() {
    let glyphs = [
        (Kind::Request, 0x2192, "request"),
        (Kind::Response, 0x2190, "response"),
        (Kind::Cancel, 0x2298, "cancel"),
        (Kind::Late, 0x21E0, "late"),
        (Kind::Command, 0x2193, "command"),
        (Kind::Outcome, 0x2191, "outcome"),
        (Kind::Fact, 0x2022, "fact"),
        (Kind::Confirmation, 0x2713, "confirmation"),
        (Kind::Log, 0x00B6, "log"),
    ];
    for (kind, code_point, word) in glyphs {
        assert_eq!(u32::from(kind.glyph()), code_point, "{word}");
        assert_eq!(kind.word(), word);
    }
}

#[test]
fn levels() {
    let levels = [
        (Level::Trace, 'T', "trace"),
        (Level::Debug, 'D', "debug"),
        (Level::Info, 'I', "info"),
        (Level::Warn, 'W', "warn"),
        (Level::Error, 'E', "error"),
    ];
    for (level, letter, word) in levels {
        assert_eq!(level.letter(), letter);
        assert_eq!(level.word(), word);
        let (text, json) = both(&head(level, Kind::Fact), &Msg::Started(Started));
        assert_eq!(text, format!("{TS} {letter} - - - • Started -"));
        assert_eq!(
            json,
            format!(r#"{{"ts":"{TS}","level":"{word}","kind":"fact","name":"Started"}}"#)
        );
    }
}

#[test]
fn request() {
    check(
        &Head {
            rid: Some(22),
            ..delivery(Kind::Request)
        },
        &Msg::TimerRequested(TimerRequested {
            when: When::After(60_000),
        }),
        "2026-11-22T06:10:37.882Z D #85 84 3:demo → TimerRequested r22 when.After=60000",
        r#"{"ts":"2026-11-22T06:10:37.882Z","level":"debug","seq":85,"cause":84,"plugin":"3:demo","kind":"request","name":"TimerRequested","rid":22,"msg":{"when":{"After":60000}}}"#,
    );
}

#[test]
fn response_with_took_first() {
    check(
        &Head {
            seq: Some(90),
            cause: Some(88),
            rid: Some(22),
            took_ms: Some(60_000),
            ..delivery(Kind::Response)
        },
        &Msg::TimerFired(TimerFired {
            now: Instant(61_000),
        }),
        "2026-11-22T06:10:37.882Z D #90 88 3:demo ← TimerFired r22 took=60000ms now=61000",
        r#"{"ts":"2026-11-22T06:10:37.882Z","level":"debug","seq":90,"cause":88,"plugin":"3:demo","kind":"response","name":"TimerFired","rid":22,"took_ms":60000,"msg":{"now":61000}}"#,
    );
}

#[test]
fn cancellation_arrives_as_a_response_with_took() {
    check(
        &Head {
            seq: Some(91),
            cause: Some(89),
            rid: Some(22),
            took_ms: Some(5),
            ..delivery(Kind::Response)
        },
        &Msg::Cancellation(Cancellation {
            request: 1,
            how: Canceled::Detached,
        }),
        "2026-11-22T06:10:37.882Z D #91 89 3:demo ← Cancellation r22 took=5ms how=Detached request=1",
        r#"{"ts":"2026-11-22T06:10:37.882Z","level":"debug","seq":91,"cause":89,"plugin":"3:demo","kind":"response","name":"Cancellation","rid":22,"took_ms":5,"msg":{"how":"Detached","request":1}}"#,
    );
}

#[test]
fn cancel() {
    check(
        &Head {
            seq: Some(89),
            cause: Some(88),
            rid: Some(22),
            ..delivery(Kind::Cancel)
        },
        &Msg::Cancel(Cancel { request: 1 }),
        "2026-11-22T06:10:37.882Z D #89 88 3:demo ⊘ Cancel r22 request=1",
        r#"{"ts":"2026-11-22T06:10:37.882Z","level":"debug","seq":89,"cause":88,"plugin":"3:demo","kind":"cancel","name":"Cancel","rid":22,"msg":{"request":1}}"#,
    );
}

#[test]
fn late_answer_has_no_took() {
    check(
        &Head {
            seq: Some(92),
            plugin: time_plugin(),
            rid: Some(22),
            ..head(Level::Debug, Kind::Late)
        },
        &Msg::TimerFired(TimerFired {
            now: Instant(61_000),
        }),
        "2026-11-22T06:10:37.882Z D #92 - 0:time ⇠ TimerFired r22 now=61000",
        r#"{"ts":"2026-11-22T06:10:37.882Z","level":"debug","seq":92,"plugin":"0:time","kind":"late","name":"TimerFired","rid":22,"msg":{"now":61000}}"#,
    );
}

#[test]
fn command_takes_its_rid_from_the_reply() {
    let [sleep] = sleeps(22, 1).try_into().expect("one Sleep");
    check(
        &Head {
            cause: Some(85),
            plugin: time_plugin(),
            ..head(Level::Debug, Kind::Command)
        },
        &sleep,
        "2026-11-22T06:10:37.882Z D - 85 0:time ↓ Sleep r22 when.After=60000",
        r#"{"ts":"2026-11-22T06:10:37.882Z","level":"debug","cause":85,"plugin":"0:time","kind":"command","name":"Sleep","rid":22,"msg":{"when":{"After":60000}}}"#,
    );
}

#[test]
fn outcome_takes_its_rid_from_the_reply() {
    let [sleep] = sleeps(22, 1).try_into().expect("one Sleep");
    check(
        &Head {
            seq: Some(86),
            plugin: time_plugin(),
            ..head(Level::Debug, Kind::Outcome)
        },
        &Msg::TimeOutcome(TimeOutcome::Elapsed {
            now: Instant(61_000),
            reply: reply_of(&sleep),
        }),
        "2026-11-22T06:10:37.882Z D #86 - 0:time ↑ Elapsed r22 now=61000",
        r#"{"ts":"2026-11-22T06:10:37.882Z","level":"debug","seq":86,"plugin":"0:time","kind":"outcome","name":"Elapsed","rid":22,"msg":{"now":61000}}"#,
    );
}

#[test]
fn fact_from_a_plugin() {
    check(
        &Head {
            seq: Some(2),
            cause: Some(1),
            plugin: time_plugin(),
            ..head(Level::Info, Kind::Fact)
        },
        &Msg::TimeIs(TimeIs { now: Instant(0) }),
        "2026-11-22T06:10:37.882Z I #2 1 0:time • TimeIs - now=0",
        r#"{"ts":"2026-11-22T06:10:37.882Z","level":"info","seq":2,"cause":1,"plugin":"0:time","kind":"fact","name":"TimeIs","msg":{"now":0}}"#,
    );
}

#[test]
fn kernel_sent_fact_has_no_plugin() {
    check(
        &Head {
            seq: Some(1),
            ..head(Level::Info, Kind::Fact)
        },
        &Msg::Started(Started),
        "2026-11-22T06:10:37.882Z I #1 - - • Started -",
        r#"{"ts":"2026-11-22T06:10:37.882Z","level":"info","seq":1,"kind":"fact","name":"Started"}"#,
    );
}

#[test]
fn adapter_line() {
    let head = Head {
        plugin: Some(PluginRef {
            order: 2,
            name: "http",
        }),
        ..head(Level::Info, Kind::Log)
    };
    let fields = BTreeMap::from([("port".into(), Value::UInt(8080))]);
    let payload = Payload::adapter_line("listening on port", fields);
    let (text, json) = lines(&head, &payload);
    assert_eq!(
        text,
        r#"2026-11-22T06:10:37.882Z I - - 2:http ¶ "listening on port" - port=8080"#
    );
    assert_eq!(
        json,
        r#"{"ts":"2026-11-22T06:10:37.882Z","level":"info","plugin":"2:http","kind":"log","name":"listening on port","msg":{"port":8080}}"#
    );
}

#[test]
fn json_carries_the_instance_and_text_does_not() {
    let instance = InstanceId::from_seed(7);
    let (text, json) = both(
        &Head {
            instance: Some(instance),
            ..head(Level::Info, Kind::Fact)
        },
        &Msg::Started(Started),
    );
    assert_eq!(text, "2026-11-22T06:10:37.882Z I - - - • Started -");
    assert_eq!(
        json,
        r#"{"ts":"2026-11-22T06:10:37.882Z","level":"info","kind":"fact","name":"Started","instance":"d6bcf3ad-e774-46a0-aef8-1cf1a3f73610"}"#
    );
}

// ---- The tail's rules ----

#[derive(Serialize)]
struct WorkOrderNumber(u64);

#[derive(Serialize)]
enum Merge {
    Merged,
}

#[derive(Serialize)]
enum Write {
    Close { pr: u64 },
}

#[derive(Serialize)]
struct Failure {
    code: u32,
    reason: &'static str,
}

#[derive(Serialize)]
struct Item {
    key: &'static str,
}

#[derive(Serialize)]
struct Rules {
    number: WorkOrderNumber,
    result: Merge,
    write: Write,
    ok: Result<u32, &'static str>,
    bad: Result<u32, &'static str>,
    failed: Result<u32, Failure>,
    missing: Option<u32>,
    present: Option<u32>,
    unit: (),
    tags: Vec<&'static str>,
    empty: Vec<u32>,
    items: Vec<Item>,
    map: BTreeMap<&'static str, u32>,
    bare: &'static str,
    quoted: &'static str,
    blank: &'static str,
    big: u64,
    neg: i32,
}

#[derive(Serialize)]
enum TestMsg {
    Rules(Rules),
}

#[test]
fn tail_rules() {
    let rules = Rules {
        number: WorkOrderNumber(7),
        result: Merge::Merged,
        write: Write::Close { pr: 3 },
        ok: Ok(5),
        bad: Err("boom"),
        failed: Err(Failure {
            code: 2,
            reason: "no space",
        }),
        missing: None,
        present: Some(4),
        unit: (),
        tags: vec!["a", "b"],
        empty: vec![],
        items: vec![Item { key: "x" }, Item { key: "y" }],
        map: BTreeMap::from([("plain", 1), ("a.b", 5), ("x=1", 5)]),
        bare: "main",
        quoted: "two words",
        blank: "",
        big: u64::MAX,
        neg: -3,
    };
    check(
        &head(Level::Info, Kind::Fact),
        &TestMsg::Rules(rules),
        r#"2026-11-22T06:10:37.882Z I - - - • Rules - bad.err=boom bare=main big=18446744073709551615 blank="" empty=[] failed.err.code=2 failed.err.reason="no space" items.0.key=x items.1.key=y map."a.b"=5 map.plain=1 map."x=1"=5 neg=-3 number=7 ok=5 present=4 quoted="two words" result=Merged tags=[a,b] write.Close.pr=3"#,
        r#"{"ts":"2026-11-22T06:10:37.882Z","level":"info","kind":"fact","name":"Rules","msg":{"bad":{"err":"boom"},"bare":"main","big":18446744073709551615,"blank":"","empty":[],"failed":{"err":{"code":2,"reason":"no space"}},"items":[{"key":"x"},{"key":"y"}],"map":{"a.b":5,"plain":1,"x=1":5},"neg":-3,"number":7,"ok":5,"present":4,"quoted":"two words","result":"Merged","tags":["a","b"],"write":{"Close":{"pr":3}}}}"#,
    );
}

#[derive(Serialize)]
struct Scalars {
    nan: f64,
    inf: f64,
    neg_inf: f64,
    tenth: f64,
    whole: f64,
    huge: f64,
    single: f32,
    yes: bool,
    letter: char,
    holes: Vec<Option<u32>>,
}

#[test]
fn floats_bools_chars_and_holes() {
    check(
        &head(Level::Info, Kind::Fact),
        &Scalars {
            nan: f64::NAN,
            inf: f64::INFINITY,
            neg_inf: f64::NEG_INFINITY,
            tenth: 0.1,
            whole: 1.0,
            huge: 1e21,
            single: 0.1,
            yes: true,
            letter: 'x',
            holes: vec![Some(1), None],
        },
        "2026-11-22T06:10:37.882Z I - - - • Scalars - holes=[1,-] huge=1000000000000000000000.0 inf=inf letter=x nan=NaN neg_inf=-inf single=0.1 tenth=0.1 whole=1.0 yes=true",
        r#"{"ts":"2026-11-22T06:10:37.882Z","level":"info","kind":"fact","name":"Scalars","msg":{"holes":[1,null],"huge":1000000000000000000000.0,"inf":"inf","letter":"x","nan":"NaN","neg_inf":"-inf","single":0.1,"tenth":0.1,"whole":1.0,"yes":true}}"#,
    );
}

#[derive(Serialize)]
struct LooksLike {
    id: &'static str,
    n: u64,
    t: &'static str,
    f: &'static str,
    dash: &'static str,
    nan: &'static str,
    inf: &'static str,
    neg_inf: &'static str,
    decimal: &'static str,
    digest: &'static str,
    word: &'static str,
}

#[test]
fn strings_that_read_as_other_values_are_quoted() {
    check(
        &head(Level::Info, Kind::Fact),
        &LooksLike {
            id: "42",
            n: 42,
            t: "true",
            f: "false",
            dash: "-",
            nan: "NaN",
            inf: "inf",
            neg_inf: "-inf",
            decimal: "1.5",
            digest: "sha:0123abcd/5B",
            word: "sha:words",
        },
        r#"2026-11-22T06:10:37.882Z I - - - • LooksLike - dash="-" decimal="1.5" digest="sha:0123abcd/5B" f="false" id="42" inf="inf" n=42 nan="NaN" neg_inf="-inf" t="true" word=sha:words"#,
        r#"{"ts":"2026-11-22T06:10:37.882Z","level":"info","kind":"fact","name":"LooksLike","msg":{"dash":"-","decimal":"1.5","digest":"sha:0123abcd/5B","f":"false","id":"42","inf":"inf","n":42,"nan":"NaN","neg_inf":"-inf","t":"true","word":"sha:words"}}"#,
    );
}

#[test]
fn escaping_keeps_one_line() {
    #[derive(Serialize)]
    struct Note {
        text: &'static str,
    }
    check(
        &head(Level::Info, Kind::Fact),
        &Note {
            text: "line one\nline \"two\"\t\\",
        },
        r#"2026-11-22T06:10:37.882Z I - - - • Note - text="line one\nline \"two\"\t\\""#,
        r#"{"ts":"2026-11-22T06:10:37.882Z","level":"info","kind":"fact","name":"Note","msg":{"text":"line one\nline \"two\"\t\\"}}"#,
    );
}

#[test]
fn keys_that_need_quoting() {
    #[derive(Serialize)]
    struct Keys {
        m: BTreeMap<&'static str, u32>,
        by_number: BTreeMap<u32, &'static str>,
    }
    check(
        &head(Level::Info, Kind::Fact),
        &Keys {
            m: BTreeMap::from([("1", 1), ("a b", 2), ("ok", 3), ("", 4)]),
            by_number: BTreeMap::from([(1, "one")]),
        },
        r#"2026-11-22T06:10:37.882Z I - - - • Keys - by_number."1"=one m.""=4 m."1"=1 m."a b"=2 m.ok=3"#,
        r#"{"ts":"2026-11-22T06:10:37.882Z","level":"info","kind":"fact","name":"Keys","msg":{"by_number":{"1":"one"},"m":{"":4,"1":1,"a b":2,"ok":3}}}"#,
    );
}

#[test]
fn plugin_names_that_need_quoting() {
    check(
        &Head {
            plugin: Some(PluginRef {
                order: 3,
                name: "my plugin",
            }),
            ..head(Level::Info, Kind::Fact)
        },
        &Msg::Started(Started),
        r#"2026-11-22T06:10:37.882Z I - - 3:"my plugin" • Started -"#,
        r#"{"ts":"2026-11-22T06:10:37.882Z","level":"info","plugin":"3:my plugin","kind":"fact","name":"Started"}"#,
    );
}

#[test]
fn bytes_are_a_list_of_integers() {
    struct Blob;
    impl Serialize for Blob {
        fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
            s.serialize_bytes(&[0, 7, 255])
        }
    }
    #[derive(Serialize)]
    struct Upload {
        data: Blob,
    }
    check(
        &head(Level::Info, Kind::Fact),
        &Upload { data: Blob },
        "2026-11-22T06:10:37.882Z I - - - • Upload - data=[0,7,255]",
        r#"{"ts":"2026-11-22T06:10:37.882Z","level":"info","kind":"fact","name":"Upload","msg":{"data":[0,7,255]}}"#,
    );
}

#[test]
fn a_bare_scalar_at_the_top_is_value() {
    #[derive(Serialize)]
    enum Counter {
        Count(u32),
    }
    check(
        &head(Level::Info, Kind::Fact),
        &Counter::Count(5),
        "2026-11-22T06:10:37.882Z I - - - • Count - value=5",
        r#"{"ts":"2026-11-22T06:10:37.882Z","level":"info","kind":"fact","name":"Count","msg":{"value":5}}"#,
    );
}

// ---- NAME ----

#[derive(Serialize)]
enum WorkOrdersOutcome {
    Checked {
        number: WorkOrderNumber,
        result: Merge,
    },
}

#[derive(Serialize)]
struct Report {
    pr: u64,
}

#[derive(Serialize)]
struct Done(Result<Report, &'static str>);

#[derive(Serialize)]
struct DoneWith(Result<Report, Failure>);

#[derive(Serialize)]
struct DoneEmpty(Result<Report, ()>);

#[derive(Serialize)]
enum Flow {
    WorkOrdersOutcome(WorkOrdersOutcome),
    Done(Done),
    DoneWith(DoneWith),
    DoneEmpty(DoneEmpty),
}

#[test]
fn name_is_the_innermost_variant_through_the_wrappers() {
    check(
        &head(Level::Info, Kind::Outcome),
        &Flow::WorkOrdersOutcome(WorkOrdersOutcome::Checked {
            number: WorkOrderNumber(7),
            result: Merge::Merged,
        }),
        "2026-11-22T06:10:37.882Z I - - - ↑ Checked - number=7 result=Merged",
        r#"{"ts":"2026-11-22T06:10:37.882Z","level":"info","kind":"outcome","name":"Checked","msg":{"number":7,"result":"Merged"}}"#,
    );
}

#[test]
fn a_unit_variant_is_the_name_with_no_tail() {
    check(
        &head(Level::Debug, Kind::Command),
        &TimeCommand::ReadClock,
        "2026-11-22T06:10:37.882Z D - - - ↓ ReadClock -",
        r#"{"ts":"2026-11-22T06:10:37.882Z","level":"debug","kind":"command","name":"ReadClock"}"#,
    );
}

#[test]
fn descent_stops_at_ok() {
    check(
        &head(Level::Info, Kind::Outcome),
        &Flow::Done(Done(Ok(Report { pr: 3 }))),
        "2026-11-22T06:10:37.882Z I - - - ↑ Done - pr=3",
        r#"{"ts":"2026-11-22T06:10:37.882Z","level":"info","kind":"outcome","name":"Done","msg":{"pr":3}}"#,
    );
}

#[test]
fn descent_stops_at_err() {
    check(
        &head(Level::Info, Kind::Outcome),
        &Flow::Done(Done(Err("merge conflict"))),
        r#"2026-11-22T06:10:37.882Z I - - - ↑ Done - err="merge conflict""#,
        r#"{"ts":"2026-11-22T06:10:37.882Z","level":"info","kind":"outcome","name":"Done","msg":{"err":"merge conflict"}}"#,
    );
    check(
        &head(Level::Info, Kind::Outcome),
        &Flow::DoneWith(DoneWith(Err(Failure {
            code: 2,
            reason: "no space",
        }))),
        r#"2026-11-22T06:10:37.882Z I - - - ↑ DoneWith - err.code=2 err.reason="no space""#,
        r#"{"ts":"2026-11-22T06:10:37.882Z","level":"info","kind":"outcome","name":"DoneWith","msg":{"err":{"code":2,"reason":"no space"}}}"#,
    );
    check(
        &head(Level::Info, Kind::Outcome),
        &Flow::DoneEmpty(DoneEmpty(Err(()))),
        "2026-11-22T06:10:37.882Z I - - - ↑ DoneEmpty - err={}",
        r#"{"ts":"2026-11-22T06:10:37.882Z","level":"info","kind":"outcome","name":"DoneEmpty","msg":{"err":{}}}"#,
    );
}

#[test]
fn a_struct_with_no_variant_names_itself() {
    check(
        &head(Level::Info, Kind::Fact),
        &Report { pr: 3 },
        "2026-11-22T06:10:37.882Z I - - - • Report - pr=3",
        r#"{"ts":"2026-11-22T06:10:37.882Z","level":"info","kind":"fact","name":"Report","msg":{"pr":3}}"#,
    );
}

#[test]
fn a_bare_value_has_no_name() {
    check(
        &head(Level::Info, Kind::Fact),
        &7_u32,
        "2026-11-22T06:10:37.882Z I - - - • - - value=7",
        r#"{"ts":"2026-11-22T06:10:37.882Z","level":"info","kind":"fact","msg":{"value":7}}"#,
    );
}

// ---- RID from a Reply ----

#[derive(Serialize)]
enum TwoReplies {
    Both {
        first: Reply<TimerRequested>,
        second: Reply<TimerRequested>,
    },
}

#[test]
fn two_replies_give_no_rid_and_both_stay() {
    let [a, b] = sleeps(22, 2).try_into().expect("two Sleeps");
    check(
        &Head {
            cause: Some(85),
            plugin: time_plugin(),
            ..head(Level::Debug, Kind::Command)
        },
        &TwoReplies::Both {
            first: reply_of(&a),
            second: reply_of(&b),
        },
        "2026-11-22T06:10:37.882Z D - 85 0:time ↓ Both - first=22 second=23",
        r#"{"ts":"2026-11-22T06:10:37.882Z","level":"debug","cause":85,"plugin":"0:time","kind":"command","name":"Both","msg":{"first":22,"second":23}}"#,
    );
}

#[test]
fn the_heads_rid_wins_over_a_reply() {
    let [sleep] = sleeps(22, 1).try_into().expect("one Sleep");
    check(
        &Head {
            rid: Some(9),
            ..head(Level::Debug, Kind::Command)
        },
        &sleep,
        "2026-11-22T06:10:37.882Z D - - - ↓ Sleep r9 reply=22 when.After=60000",
        r#"{"ts":"2026-11-22T06:10:37.882Z","level":"debug","kind":"command","name":"Sleep","rid":9,"msg":{"reply":22,"when":{"After":60000}}}"#,
    );
}

#[test]
fn a_reply_that_is_the_whole_payload_is_only_the_rid() {
    let [sleep] = sleeps(22, 1).try_into().expect("one Sleep");
    check(
        &head(Level::Debug, Kind::Command),
        &reply_of(&sleep),
        "2026-11-22T06:10:37.882Z D - - - ↓ - r22",
        r#"{"ts":"2026-11-22T06:10:37.882Z","level":"debug","kind":"command","rid":22}"#,
    );
}

#[test]
fn a_reply_map_key_is_its_number_as_a_name() {
    let [sleep] = sleeps(22, 1).try_into().expect("one Sleep");
    check(
        &head(Level::Debug, Kind::Command),
        &Pairs(vec![(reply_of(&sleep), 7)]),
        r#"2026-11-22T06:10:37.882Z D - - - ↓ - - "22"=7"#,
        r#"{"ts":"2026-11-22T06:10:37.882Z","level":"debug","kind":"command","msg":{"22":7}}"#,
    );
}

#[test]
fn a_lone_reply_in_a_list_is_the_rid_and_keeps_its_index() {
    #[derive(Serialize)]
    enum Batch {
        Wait {
            replies: Vec<Reply<TimerRequested>>,
        },
        Pairs {
            items: Vec<(u32, Reply<TimerRequested>)>,
        },
    }
    let [sleep] = sleeps(7, 1).try_into().expect("one Sleep");
    let reply = reply_of(&sleep);
    check(
        &head(Level::Debug, Kind::Command),
        &Batch::Wait {
            replies: vec![reply],
        },
        "2026-11-22T06:10:37.882Z D - - - ↓ Wait r7 replies=[-]",
        r#"{"ts":"2026-11-22T06:10:37.882Z","level":"debug","kind":"command","name":"Wait","rid":7,"msg":{"replies":[null]}}"#,
    );
    check(
        &head(Level::Debug, Kind::Command),
        &Batch::Pairs {
            items: vec![(1, reply)],
        },
        "2026-11-22T06:10:37.882Z D - - - ↓ Pairs r7 items.0=[1,-]",
        r#"{"ts":"2026-11-22T06:10:37.882Z","level":"debug","kind":"command","name":"Pairs","rid":7,"msg":{"items":[[1,null]]}}"#,
    );
}

// ---- digest-over ----

fn http() -> Head<'static> {
    Head {
        plugin: Some(PluginRef {
            order: 2,
            name: "http",
        }),
        ..head(Level::Info, Kind::Log)
    }
}

fn long_body() -> Payload {
    let fields = BTreeMap::from([
        ("short".into(), Value::Str("tiny".into())),
        ("body".into(), Value::Str("a long string value here".into())),
    ]);
    Payload::adapter_line("fetched", fields)
}

#[test]
fn digest_over_in_text_reports_once() {
    let mut over = DigestOver::new(8);
    let first = render(Format::Text, &http(), &long_body(), Some(&mut over));
    assert_eq!(
        first.line,
        r#"2026-11-22T06:10:37.882Z I - - 2:http ¶ "fetched" - body=sha:16cbf66e/24B short=tiny"#
    );
    let report = DigestReport {
        digest: "sha:16cbf66e/24B".into(),
        value: "a long string value here".into(),
    };
    assert_eq!(first.reports, vec![report.clone()]);
    let second = render(Format::Text, &http(), &long_body(), Some(&mut over));
    assert_eq!(second.line, first.line);
    assert_eq!(second.reports, vec![]);
    assert_eq!(
        report_line(Format::Text, &http(), &report),
        r#"2026-11-22T06:10:37.882Z I - - 2:http ¶ "digest" - digest=sha:16cbf66e/24B value="a long string value here""#
    );
}

#[test]
fn digest_over_in_json_reports_once() {
    let mut over = DigestOver::new(8);
    let first = render(Format::Json, &http(), &long_body(), Some(&mut over));
    assert_eq!(
        first.line,
        r#"{"ts":"2026-11-22T06:10:37.882Z","level":"info","plugin":"2:http","kind":"log","name":"fetched","msg":{"body":"sha:16cbf66e/24B","short":"tiny"}}"#
    );
    let report = DigestReport {
        digest: "sha:16cbf66e/24B".into(),
        value: "a long string value here".into(),
    };
    assert_eq!(first.reports, vec![report.clone()]);
    let second = render(Format::Json, &http(), &long_body(), Some(&mut over));
    assert_eq!(second.reports, vec![]);
    assert_eq!(
        report_line(Format::Json, &http(), &report),
        r#"{"ts":"2026-11-22T06:10:37.882Z","level":"info","plugin":"2:http","kind":"log","name":"digest","msg":{"digest":"sha:16cbf66e/24B","value":"a long string value here"}}"#
    );
}

#[test]
fn a_hand_built_report_cannot_break_the_line() {
    let report = DigestReport {
        digest: "bad\nsecond-line".into(),
        value: "v".into(),
    };
    assert_eq!(
        report_line(Format::Text, &http(), &report),
        r#"2026-11-22T06:10:37.882Z I - - 2:http ¶ "digest" - digest="bad\nsecond-line" value=v"#
    );
}

#[test]
fn without_digest_over_long_strings_stay() {
    let (text, _) = lines(&http(), &long_body());
    assert_eq!(
        text,
        r#"2026-11-22T06:10:37.882Z I - - 2:http ¶ "fetched" - body="a long string value here" short=tiny"#
    );
}

// ---- The startup lines ----

#[test]
fn run_line_in_both_outputs() {
    let instance = InstanceId::from_seed(7);
    assert_eq!(
        run_line(Format::Text, T, instance),
        r#"2026-11-22T06:10:37.882Z I - - - ¶ "run" - instance=d6bcf3ad-e774-46a0-aef8-1cf1a3f73610 log-format=2"#
    );
    assert_eq!(
        run_line(Format::Json, T, instance),
        r#"{"ts":"2026-11-22T06:10:37.882Z","level":"info","kind":"log","name":"run","instance":"d6bcf3ad-e774-46a0-aef8-1cf1a3f73610","msg":{"instance":"d6bcf3ad-e774-46a0-aef8-1cf1a3f73610","log-format":2}}"#
    );
}

#[test]
fn roster_line_keeps_duplicate_names_distinct_by_order() {
    let instance = InstanceId::from_seed(7);
    let plugins = [
        PluginRef {
            order: 0,
            name: "time",
        },
        PluginRef {
            order: 1,
            name: "demo",
        },
        PluginRef {
            order: 2,
            name: "demo",
        },
        PluginRef {
            order: 3,
            name: "my plugin",
        },
    ];
    assert_eq!(
        roster_line(Format::Text, T, instance, &plugins),
        r#"2026-11-22T06:10:37.882Z I - - - ¶ "roster" - plugins=[0:time,1:demo,2:demo,3:"my plugin"]"#
    );
    assert_eq!(
        roster_line(Format::Json, T, instance, &plugins),
        r#"{"ts":"2026-11-22T06:10:37.882Z","level":"info","kind":"log","name":"roster","instance":"d6bcf3ad-e774-46a0-aef8-1cf1a3f73610","msg":{"plugins":["0:time","1:demo","2:demo","3:my plugin"]}}"#
    );
}

// ---- Errors ----

struct Refuses;

impl Serialize for Refuses {
    fn serialize<S: serde::Serializer>(&self, _: S) -> Result<S::Ok, S::Error> {
        Err(serde::ser::Error::custom("refused"))
    }
}

#[test]
fn a_failing_serialize_is_an_error_not_a_panic() {
    #[derive(Serialize)]
    struct Holder {
        inner: Refuses,
    }
    assert_eq!(
        Payload::from_serialize(&Holder { inner: Refuses }),
        Err(Error::Serialize("refused".into()))
    );
}

#[test]
fn a_map_with_a_struct_key_is_an_error() {
    #[derive(Serialize, PartialEq, Eq, PartialOrd, Ord)]
    struct Point {
        x: u32,
    }
    let map = BTreeMap::from([(Point { x: 1 }, 2)]);
    assert_eq!(Payload::from_serialize(&map), Err(Error::MapKey));
}

/// A map of the given entries in order, repeats included, so a test can
/// mix key types that no Rust map type holds together.
struct Pairs<K, V>(Vec<(K, V)>);

impl<K: Serialize, V: Serialize> Serialize for Pairs<K, V> {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_map(self.0.iter().map(|(k, v)| (k, v)))
    }
}

#[test]
fn keys_that_render_the_same_are_an_error() {
    #[derive(Serialize)]
    #[serde(untagged)]
    enum Mixed {
        Str(&'static str),
        Int(i32),
        UInt(u32),
        Bool(bool),
    }
    let cases = [
        (vec![(Mixed::Int(1), 1), (Mixed::Str("1"), 2)], "1"),
        (
            vec![(Mixed::Bool(true), 1), (Mixed::Str("true"), 2)],
            "true",
        ),
        (vec![(Mixed::Int(1), 1), (Mixed::UInt(1), 2)], "1"),
        (vec![(Mixed::Str("a"), 1), (Mixed::Str("a"), 2)], "a"),
    ];
    for (entries, key) in cases {
        assert_eq!(
            Payload::from_serialize(&Pairs(entries)),
            Err(Error::DuplicateField(key.into()))
        );
    }
}

#[test]
fn a_repeated_key_is_reported_before_its_value_is_read() {
    /// A value whose map key is a float, which `from_serialize` refuses.
    #[derive(Serialize)]
    struct FloatKeyed(Pairs<f64, u32>);
    #[derive(Serialize)]
    #[serde(untagged)]
    enum Either {
        Plain(u32),
        Bad(FloatKeyed),
    }
    let map = Pairs(vec![
        ("dup", Either::Plain(1)),
        ("dup", Either::Bad(FloatKeyed(Pairs(vec![(1.5, 2)])))),
    ]);
    assert_eq!(
        Payload::from_serialize(&map),
        Err(Error::DuplicateField("dup".into()))
    );
    #[derive(Serialize)]
    struct Renamed {
        dup: u32,
        #[serde(rename = "dup")]
        bad: FloatKeyed,
    }
    assert_eq!(
        Payload::from_serialize(&Renamed {
            dup: 1,
            bad: FloatKeyed(Pairs(vec![(1.5, 2)])),
        }),
        Err(Error::DuplicateField("dup".into()))
    );
}

#[test]
fn a_struct_field_that_repeats_a_name_is_an_error() {
    #[derive(Serialize)]
    struct Inner {
        id: u32,
    }
    #[derive(Serialize)]
    struct Outer {
        id: u32,
        #[serde(flatten)]
        inner: Inner,
    }
    #[derive(Serialize)]
    struct Renamed {
        a: u32,
        #[serde(rename = "a")]
        b: u32,
    }
    assert_eq!(
        Payload::from_serialize(&Outer {
            id: 1,
            inner: Inner { id: 2 },
        }),
        Err(Error::DuplicateField("id".into()))
    );
    assert_eq!(
        Payload::from_serialize(&Renamed { a: 1, b: 2 }),
        Err(Error::DuplicateField("a".into()))
    );
}

#[test]
fn keys_of_different_maps_may_render_the_same() {
    #[derive(Serialize)]
    struct Two {
        by_number: BTreeMap<u32, u32>,
        by_name: BTreeMap<&'static str, u32>,
    }
    check(
        &head(Level::Info, Kind::Fact),
        &Two {
            by_number: BTreeMap::from([(1, 1)]),
            by_name: BTreeMap::from([("1", 2)]),
        },
        r#"2026-11-22T06:10:37.882Z I - - - • Two - by_name."1"=2 by_number."1"=1"#,
        r#"{"ts":"2026-11-22T06:10:37.882Z","level":"info","kind":"fact","name":"Two","msg":{"by_name":{"1":2},"by_number":{"1":1}}}"#,
    );
}

#[test]
fn errors_name_what_went_wrong() {
    assert_eq!(
        Error::Serialize("refused".into()).to_string(),
        "the value failed to serialize: refused"
    );
    assert_eq!(
        Error::MapKey.to_string(),
        "a map key is not a string, integer, bool or unit variant"
    );
    assert_eq!(
        Error::DuplicateField("1".into()).to_string(),
        r#"two fields of one object have the same name "1""#
    );
}

// ---- Payload parts and the --json helper ----

#[test]
fn payload_exposes_its_name_and_body() {
    let payload =
        Payload::from_serialize(&Msg::TimeIs(TimeIs { now: Instant(5) })).expect("serializable");
    assert_eq!(payload.name(), &Name::Ident("TimeIs".into()));
    assert_eq!(
        payload.body(),
        &Value::Map(BTreeMap::from([("now".into(), Value::UInt(5))]))
    );
}

#[test]
fn json_flag() {
    let args: Vec<String> = vec!["app".into(), "--json".into()];
    assert_eq!(format_from_args(&args), Some(Format::Json));
    assert_eq!(format_from_args(["app", "--verbose"]), None);
    assert_eq!(format_from_args(Vec::<String>::new()), None);
}

// ---- Field names and their order ----

#[test]
fn an_integer_key_and_its_string_render_the_same() {
    let head = head(Level::Info, Kind::Fact);
    let by_number = Payload::from_serialize(&BTreeMap::from([(1u64, "one")])).expect("one key");
    let by_name = Payload::from_serialize(&BTreeMap::from([("1", "one")])).expect("one key");
    let (text, json) = lines(&head, &by_number);
    assert_eq!(lines(&head, &by_name), (text.clone(), json.clone()));
    assert_eq!(text, r#"2026-11-22T06:10:37.882Z I - - - • - - "1"=one"#);
    assert_eq!(
        json,
        r#"{"ts":"2026-11-22T06:10:37.882Z","level":"info","kind":"fact","msg":{"1":"one"}}"#
    );
}

#[test]
fn an_integer_key_and_its_string_in_one_map_are_an_error() {
    #[derive(Serialize)]
    #[serde(untagged)]
    enum Mixed {
        Str(&'static str),
        UInt(u64),
    }
    assert_eq!(
        Payload::from_serialize(&Pairs(vec![(Mixed::UInt(1), 1), (Mixed::Str("1"), 2)])),
        Err(Error::DuplicateField("1".into()))
    );
}

#[test]
fn fields_render_in_lexical_order() {
    let fields = BTreeMap::from([("b".into(), Value::UInt(1)), ("a".into(), Value::UInt(2))]);
    let (text, json) = lines(
        &head(Level::Info, Kind::Log),
        &Payload::adapter_line("ordered", fields),
    );
    assert_eq!(
        text,
        r#"2026-11-22T06:10:37.882Z I - - - ¶ "ordered" - a=2 b=1"#
    );
    assert_eq!(
        json,
        r#"{"ts":"2026-11-22T06:10:37.882Z","level":"info","kind":"log","name":"ordered","msg":{"a":2,"b":1}}"#
    );
    #[derive(Serialize)]
    struct Fields {
        b: u32,
        a: u32,
    }
    check(
        &head(Level::Info, Kind::Fact),
        &Fields { b: 1, a: 2 },
        r#"2026-11-22T06:10:37.882Z I - - - • Fields - a=2 b=1"#,
        r#"{"ts":"2026-11-22T06:10:37.882Z","level":"info","kind":"fact","name":"Fields","msg":{"a":2,"b":1}}"#,
    );
}

#[test]
fn a_name_that_reads_as_a_scalar_is_quoted_in_text() {
    let fields = BTreeMap::from([
        ("1".into(), Value::Str("number".into())),
        ("true".into(), Value::Str("bool".into())),
        ("plain".into(), Value::Str("word".into())),
    ]);
    let (text, json) = lines(
        &head(Level::Info, Kind::Log),
        &Payload::adapter_line("keys", fields),
    );
    assert_eq!(
        text,
        r#"2026-11-22T06:10:37.882Z I - - - ¶ "keys" - "1"=number plain=word "true"=bool"#
    );
    assert_eq!(
        json,
        r#"{"ts":"2026-11-22T06:10:37.882Z","level":"info","kind":"log","name":"keys","msg":{"1":"number","plain":"word","true":"bool"}}"#
    );
}
