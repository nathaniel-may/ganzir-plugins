//! Simulates a host that sleeps while the application's timers stand still.

#![no_std]
#![forbid(unsafe_code)]
#![deny(missing_docs)]

extern crate alloc;

mod sleeping;

pub use sleeping::SleepingSimTime;

use alloc::borrow::Cow;
use core::convert::Infallible;

use ganzir::{Contains, Logic, LogicDefinition, Messages, Out, Reply, Wiring};
use ganzir_suspend::messages::{SuspendHold, SuspendHoldEnded};

/// Supplies the hold provider for tests that exercise other behavior in isolation.
///
/// Use the real suspend plugin in applications that exercise suspend settlement.
pub struct UnusedSuspendHolds;

impl LogicDefinition for UnusedSuspendHolds {
    type Command = Infallible;
    type Outcome = Infallible;

    fn name() -> Cow<'static, str> {
        "unused-suspend-holds".into()
    }
}

impl<M: Messages + Contains<SuspendHold> + Contains<SuspendHoldEnded>> Logic<M>
    for UnusedSuspendHolds
{
    fn wire(w: &mut Wiring<Self, M>) {
        w.on(
            |_: &mut Self, _: &SuspendHold, reply: Reply<SuspendHold>, out: &mut Out<M, Self>| {
                out.respond(reply, SuspendHoldEnded);
            },
        );
    }
}
