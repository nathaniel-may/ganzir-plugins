//! The cost of one rendered line on the production path: allocations, and
//! a rough time per line, for the `Sleep` example.
//!
//! It asserts nothing about the numbers, only prints them. For a timing
//! that means anything, run it optimised:
//! `cargo test --release -p ganzir-log --test cost -- --nocapture`.

#![allow(clippy::expect_used, clippy::panic, reason = "tests")]
#![allow(
    clippy::print_stdout,
    reason = "reports allocation measurements when run with --nocapture"
)]
#![allow(
    clippy::std_instead_of_alloc,
    clippy::std_instead_of_core,
    reason = "tests"
)]

mod common;

use std::alloc::System;
use std::time::Instant;

use common::{T, sleeps};
use ganzir_log::{Format, Head, Kind, Level, Payload, PluginRef, render};
use stats_alloc::{INSTRUMENTED_SYSTEM, Region, StatsAlloc};

#[global_allocator]
static GLOBAL: &StatsAlloc<System> = &INSTRUMENTED_SYSTEM;

const LINES: u32 = 10_000;

#[test]
fn sleep_line_cost() {
    let [sleep] = sleeps(22, 1).try_into().expect("one Sleep");
    let head = Head {
        cause: Some(85),
        plugin: Some(PluginRef {
            order: 0,
            name: "time",
        }),
        ..Head::new(T, Level::Debug, Kind::Command)
    };
    for format in [Format::Text, Format::Json] {
        // One line from the value: building the payload, then rendering it.
        let region = Region::new(GLOBAL);
        let payload = Payload::from_serialize(&sleep).expect("serializable");
        let built = region.change();
        let line = render(format, &head, &payload, None);
        let total = region.change();
        assert!(!line.line.is_empty());

        let start = Instant::now();
        for _ in 0..LINES {
            let payload = Payload::from_serialize(&sleep).expect("serializable");
            let line = render(format, &head, &payload, None);
            std::hint::black_box(line);
        }
        let per_line = start.elapsed() / LINES;
        println!(
            "{format:?}: {} allocations per line ({} building the payload, {} rendering), {} bytes; {per_line:?} per line",
            total.allocations,
            built.allocations,
            total.allocations - built.allocations,
            total.bytes_allocated,
        );
    }
}
