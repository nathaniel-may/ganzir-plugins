//! No rendered line reveals that the application is written in Rust.
//!
//! The payloads come from the time plugin's own types and a few nested
//! test types. Every string value and map key the payload supplies is
//! recorded as it is generated, and removed from the line, bare or quoted,
//! before the check, so the strings needn't be narrowed for it to pass.

#![allow(clippy::expect_used, clippy::panic, reason = "tests")]
#![allow(
    clippy::std_instead_of_alloc,
    clippy::std_instead_of_core,
    reason = "tests"
)]

mod common;

use std::collections::BTreeMap;

use common::{Msg, delivery, reply_of, sleeps};
use ganzir::{Cancel, Canceled, Cancellation, Reply, Started};
use ganzir_log::{DigestOver, Format, Head, Kind, Payload, render};
use ganzir_time::{Instant, TimeCommand, TimeIs, TimeOutcome, TimerFired, TimerRequested, When};
use proptest::prelude::*;
use serde::Serialize;

#[path = "common/no_rust.rs"]
mod no_rust;
use no_rust::violation;

#[derive(Debug, Clone, Serialize)]
struct Label(String);

#[derive(Debug, Clone, Serialize)]
enum Shape {
    Empty,
    Point(i64),
    Pair(u8, Option<Label>),
    Boxed { inner: Box<Nested> },
}

#[derive(Debug, Clone, Serialize)]
struct Nested {
    label: Label,
    maybe: Option<u32>,
    shapes: Vec<Shape>,
    by_name: BTreeMap<String, Option<i32>>,
    outcome: Result<Label, Label>,
    unit: (),
    ratio: f64,
}

#[derive(Debug, Clone, Serialize)]
struct Wrapper(Nested);

#[derive(Debug, Clone, Serialize)]
enum TestMsg {
    Wrapped(Wrapper),
    Plain(Nested),
    Replied {
        reply: Reply<TimerRequested>,
        extra: Option<Reply<TimerRequested>>,
    },
}

/// A generated payload and the strings it supplies.
#[derive(Debug, Clone)]
struct Case {
    payload: Payload,
    debug: String,
    supplied: Vec<String>,
}

impl Case {
    fn new<T: Serialize + core::fmt::Debug>(value: &T, supplied: Vec<String>) -> Self {
        Self {
            payload: Payload::from_serialize(value).expect("serializable payload"),
            debug: format!("{value:?}"),
            supplied,
        }
    }
}

fn label() -> impl Strategy<Value = Label> {
    any::<String>().prop_map(Label)
}

fn nested(depth: u32) -> BoxedStrategy<Nested> {
    let shape = if depth == 0 {
        prop_oneof![
            Just(Shape::Empty),
            any::<i64>().prop_map(Shape::Point),
            (any::<u8>(), proptest::option::of(label())).prop_map(|(a, b)| Shape::Pair(a, b)),
        ]
        .boxed()
    } else {
        prop_oneof![
            Just(Shape::Empty),
            any::<i64>().prop_map(Shape::Point),
            (any::<u8>(), proptest::option::of(label())).prop_map(|(a, b)| Shape::Pair(a, b)),
            nested(depth - 1).prop_map(|inner| Shape::Boxed {
                inner: Box::new(inner)
            }),
        ]
        .boxed()
    };
    (
        label(),
        proptest::option::of(any::<u32>()),
        proptest::collection::vec(shape, 0..3),
        proptest::collection::btree_map(any::<String>(), proptest::option::of(any::<i32>()), 0..3),
        prop_oneof![label().prop_map(Ok), label().prop_map(Err)],
        any::<f64>(),
    )
        .prop_map(|(label, maybe, shapes, by_name, outcome, ratio)| Nested {
            label,
            maybe,
            shapes,
            by_name,
            outcome,
            unit: (),
            ratio,
        })
        .boxed()
}

fn strings_of(nested: &Nested, out: &mut Vec<String>) {
    out.push(nested.label.0.clone());
    for shape in &nested.shapes {
        match shape {
            Shape::Pair(_, Some(label)) => out.push(label.0.clone()),
            Shape::Boxed { inner } => strings_of(inner, out),
            Shape::Empty | Shape::Point(_) | Shape::Pair(_, None) => {}
        }
    }
    out.extend(nested.by_name.keys().cloned());
    match &nested.outcome {
        Ok(label) | Err(label) => out.push(label.0.clone()),
    }
}

fn case() -> impl Strategy<Value = Case> {
    let [first, second] = sleeps(22, 2).try_into().expect("two Sleeps");
    let (a, b) = (reply_of(&first), reply_of(&second));
    prop_oneof![
        nested(2).prop_map(|n| {
            let mut supplied = Vec::new();
            strings_of(&n, &mut supplied);
            Case::new(&TestMsg::Wrapped(Wrapper(n)), supplied)
        }),
        nested(2).prop_map(|n| {
            let mut supplied = Vec::new();
            strings_of(&n, &mut supplied);
            Case::new(&TestMsg::Plain(n), supplied)
        }),
        any::<bool>().prop_map(move |two| Case::new(
            &TestMsg::Replied {
                reply: a,
                extra: two.then_some(b),
            },
            vec![]
        )),
        any::<u64>().prop_map(|n| Case::new(&Msg::TimeIs(TimeIs { now: Instant(n) }), vec![])),
        any::<u64>().prop_map(|n| Case::new(
            &Msg::TimerRequested(TimerRequested {
                when: When::At(Instant(n)),
            }),
            vec![]
        )),
        any::<u64>()
            .prop_map(|n| Case::new(&Msg::TimerFired(TimerFired { now: Instant(n) }), vec![])),
        any::<u64>().prop_map(move |n| Case::new(
            &Msg::TimeOutcome(TimeOutcome::Elapsed {
                now: Instant(n),
                reply: a,
            }),
            vec![]
        )),
        Just(Case::new(&Msg::TimeOutcome(TimeOutcome::Settled), vec![])),
        Just(Case::new(&first, vec![])),
        Just(Case::new(&TimeCommand::ReadClock, vec![])),
        Just(Case::new(&TimeCommand::Settle, vec![])),
        Just(Case::new(&Msg::Started(Started), vec![])),
        Just(Case::new(&Msg::Cancel(Cancel { request: 1 }), vec![])),
        Just(Case::new(
            &Msg::Cancellation(Cancellation {
                request: 1,
                how: Canceled::Stopped,
            }),
            vec![]
        )),
    ]
}

fn kind() -> impl Strategy<Value = Kind> {
    prop_oneof![
        Just(Kind::Request),
        Just(Kind::Response),
        Just(Kind::Cancel),
        Just(Kind::Late),
        Just(Kind::Command),
        Just(Kind::Outcome),
        Just(Kind::Fact),
        Just(Kind::Log),
    ]
}

proptest! {
    #[test]
    fn no_line_reveals_rust(case in case(), kind in kind(), digest in any::<bool>()) {
        let head = Head { rid: None, ..delivery(kind) };
        for format in [Format::Text, Format::Json] {
            let mut over = DigestOver::new(16);
            let rendered = render(format, &head, &case.payload, digest.then_some(&mut over));
            let found = violation(&rendered.line, &case.supplied);
            prop_assert!(found.is_none(), "{found:?} in {}", rendered.line);
        }
    }
}

/// The negative control: the check catches `Debug` output, so it would
/// fail if a renderer fell back to it.
#[test]
fn the_check_catches_debug_output() {
    let [sleep] = sleeps(22, 1).try_into().expect("one Sleep");
    let nested = Nested {
        label: Label("x".into()),
        maybe: None,
        shapes: vec![Shape::Point(1)],
        by_name: BTreeMap::new(),
        outcome: Ok(Label("y".into())),
        unit: (),
        ratio: 0.5,
    };
    for case in [
        Case::new(&sleep, vec![]),
        Case::new(
            &TestMsg::Wrapped(Wrapper(nested.clone())),
            vec!["x".into(), "y".into()],
        ),
    ] {
        assert!(
            violation(&case.debug, &case.supplied).is_some(),
            "missed Debug output: {}",
            case.debug
        );
    }
}
