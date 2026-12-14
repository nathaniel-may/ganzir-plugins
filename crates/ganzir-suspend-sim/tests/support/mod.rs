//! Test logic that starts transitions on timers and optionally delays recovery.

use std::{borrow::Cow, convert::Infallible};

use ganzir::{Answer, Logic, LogicDefinition, Out, RequestId, Started, Wiring};
use ganzir_suspend::messages::{
    PrepareRecovery, Recover, RecoverStarted, RecoveryPrepared, RecoveryReason, Resume, ResumeDone,
    Suspend, SuspendDone,
};
use ganzir_time::{TimerFired, TimerRequested, When};

ganzir_macros::uses!(
    pub trait TestMessages: PrepareRecovery, Recover, RecoverStarted, RecoveryPrepared, Resume, ResumeDone, Suspend,
        SuspendDone, TimerRequested, TimerFired
);

#[derive(Debug, Clone, Copy)]
pub enum Action {
    Suspend,
    Resume,
    Detach,
    #[allow(dead_code, reason = "used by the suspend integration test")]
    Recover(RecoveryReason),
}

#[derive(Debug, Clone, Default)]
pub struct Control {
    schedule: Vec<(u64, Action)>,
    timers: Vec<(RequestId<TimerRequested>, Action)>,
}

impl Control {
    pub fn new(schedule: impl IntoIterator<Item = (u64, Action)>) -> Self {
        Self {
            schedule: schedule.into_iter().collect(),
            timers: Vec::new(),
        }
    }
}

impl LogicDefinition for Control {
    type Command = Infallible;
    type Outcome = Infallible;

    fn name() -> Cow<'static, str> {
        "control".into()
    }
}

impl<M: TestMessages> Logic<M> for Control {
    fn wire(w: &mut Wiring<Self, M>) {
        w.on(|this: &mut Self, _: &Started, out: &mut Out<M, Self>| {
            for (at, action) in this.schedule.drain(..) {
                let timer = out.request(TimerRequested {
                    when: When::After(at),
                });
                this.timers.push((timer, action));
            }
        })
        .on(
            |this: &mut Self,
             answer: Answer<'_, TimerRequested>,
             id: RequestId<TimerRequested>,
             out: &mut Out<M, Self>| {
                let Some(index) = this.timers.iter().position(|(timer, _)| *timer == id) else {
                    return;
                };
                let (_, action) = this.timers.remove(index);
                if matches!(answer, Answer::Response(_)) {
                    match action {
                        Action::Suspend => {
                            let _ = out.request(Suspend);
                        }
                        Action::Resume => {
                            let _ = out.request(Resume);
                        }
                        Action::Recover(reason) => {
                            let _ = out.request(Recover { reason });
                        }
                        Action::Detach => {
                            let id = out.request(Suspend);
                            out.cancel(id);
                        }
                    }
                }
            },
        )
        .on(|_: &mut Self, _: Answer<'_, Suspend>, _: RequestId<Suspend>, _: &mut Out<M, Self>| {})
        .on(|_: &mut Self, _: Answer<'_, Resume>, _: RequestId<Resume>, _: &mut Out<M, Self>| {})
        .on(|_: &mut Self, _: Answer<'_, Recover>, _: RequestId<Recover>, _: &mut Out<M, Self>| {});
    }
}

#[derive(Debug, Clone)]
pub struct Preparation(pub u64);

impl LogicDefinition for Preparation {
    type Command = Infallible;
    type Outcome = Infallible;

    fn name() -> Cow<'static, str> {
        "preparation".into()
    }
}

impl<M: TestMessages> Logic<M> for Preparation {
    fn wire(w: &mut Wiring<Self, M>) {
        w.on(
            |this: &mut Self, _: &PrepareRecovery, out: &mut Out<M, Self>| {
                if this.0 == 0 {
                    out.send(RecoveryPrepared);
                } else {
                    let _ = out.request(TimerRequested {
                        when: When::After(this.0),
                    });
                }
            },
        )
        .on(
            |_: &mut Self,
             _: Answer<'_, TimerRequested>,
             _: RequestId<TimerRequested>,
             out: &mut Out<M, Self>| {
                out.send(RecoveryPrepared);
            },
        );
    }
}
