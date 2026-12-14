//! Drive a write that sets a state and can be confirmed by reading that state.

use ganzir_github::{Failure, HttpAnswer, HttpCall, Operation, Step, Write};
use serde_json::Value;

use crate::{get_pull, valid_repo};

/// The outstanding step of a write that sets a state.
pub enum Phase {
    /// Reading the pull request before the write.
    Check,
    /// Waiting for the answer to the write.
    Write,
    /// Reading the state back after a lost answer.
    Observe,
}

/// How a body from GitHub compares with what was asked.
pub enum Reading<O: Operation> {
    /// The requested state holds.
    Holds(O::Output),
    /// GitHub won't bring about the requested state, or all of it.
    Refused(O::Refusal),
    /// The requested state doesn't hold.
    Unmet,
    /// The body doesn't describe the state.
    Unreadable,
}

impl<O: Operation> Reading<O> {
    /// Judges the answer to the write itself.
    pub(crate) fn answered(self) -> Step<O> {
        match self {
            Self::Holds(output) => Step::Complete(output),
            Self::Refused(refusal) => Step::Refused(Failure::Operation(refusal)),
            Self::Unmet | Self::Unreadable => Step::Observe,
        }
    }

    /// Judges the state read back after a lost answer.
    pub(crate) fn observed(self) -> Step<O> {
        match self {
            Self::Holds(output) => Step::Complete(output),
            Self::Refused(refusal) => Step::NotLanded(refusal),
            Self::Unmet => Step::Absent,
            Self::Unreadable => Step::Indeterminate,
        }
    }
}

/// Treats a shortfall in a later read as a write that may still land.
pub(crate) fn unless_refused<O: Operation>(reading: Reading<O>) -> Reading<O> {
    match reading {
        Reading::Refused(_) => Reading::Unmet,
        reading => reading,
    }
}

/// A write whose effect shows in the pull request it changes.
pub trait Setting: Operation<State = Phase, Mode = Write> {
    /// Whether to read the pull request and check it before the write.
    const CHECKS: bool;

    /// Returns the pull request number.
    fn number(&self) -> u64;

    /// Refuses a Request that names nothing GitHub could act on.
    fn complete(&self) -> Result<(), Failure<Self::Refusal>> {
        Ok(())
    }

    /// Refuses the write on account of the pull request read before it.
    fn check(&self, _pull: &Value) -> Result<(), Failure<Self::Refusal>> {
        Ok(())
    }

    /// Returns the write.
    fn write(&self) -> HttpCall;

    /// Compares the body of the write's answer with what was asked.
    fn answered(&self, body: &Value) -> Reading<Self>;

    /// Compares the pull request read back with what was asked.
    fn observed(&self, pull: &Value) -> Reading<Self>;
}

pub(crate) fn start<O: Setting>(op: &O) -> (Phase, Step<O>) {
    if !valid_repo(op.repository()) {
        return (Phase::Check, Step::Fail(Failure::InvalidStep));
    }
    match op.complete() {
        Err(failure) => (Phase::Check, Step::Fail(failure)),
        Ok(()) if O::CHECKS => (Phase::Check, Step::Read(pull(op))),
        Ok(()) => (Phase::Write, Step::Write(op.write())),
    }
}

pub(crate) fn advance<O: Setting>(op: &O, phase: &mut Phase, answer: &HttpAnswer) -> Step<O> {
    match phase {
        Phase::Write => op.answered(&answer.body).answered(),
        _ if !is_pull(&answer.body, op.number()) => match phase {
            Phase::Check => Step::Fail(Failure::InvalidAnswer),
            _ => Step::Indeterminate,
        },
        Phase::Check => match op.check(&answer.body) {
            Ok(()) => {
                *phase = Phase::Write;
                Step::Write(op.write())
            }
            Err(failure) => Step::Fail(failure),
        },
        Phase::Observe => op.observed(&answer.body).observed(),
    }
}

pub(crate) fn observe<O: Setting>(op: &O, phase: &mut Phase) -> Step<O> {
    *phase = Phase::Observe;
    Step::Read(pull(op))
}

fn pull<O: Setting>(op: &O) -> HttpCall {
    get_pull(op.repository(), op.number())
}

pub(crate) fn is_pull(body: &Value, number: u64) -> bool {
    body.get("number").and_then(Value::as_u64) == Some(number)
}

/// Implements [Operation] for a [Setting].
macro_rules! setting_operation {
    (
        $operation:ty, $output:ty, $refusal:ty,
        [$request:literal, $response:literal]
        $(, $on_write_refusal:item)?
    ) => {
        impl ganzir_github::Operation for $operation {
            const REQUEST_NAME: &'static str = $request;
            const RESPONSE_NAME: &'static str = $response;
            const PERMISSION_SETS: &'static [ganzir_github::Permissions] = &[$crate::WRITE_PULLS];
            type Mode = ganzir_github::Write;
            type Output = $output;
            type Refusal = $refusal;
            type State = $crate::setting::Phase;

            fn repository(&self) -> &ganzir_github::Repository {
                &self.repo
            }

            fn permissions(&self) -> ganzir_github::Permissions {
                $crate::WRITE_PULLS
            }

            fn start(&self) -> (Self::State, ganzir_github::Step<Self>) {
                $crate::setting::start(self)
            }

            fn advance(
                &self,
                state: &mut Self::State,
                answer: &ganzir_github::HttpAnswer,
            ) -> ganzir_github::Step<Self> {
                $crate::setting::advance(self, state, answer)
            }

            fn observe(&self, state: &mut Self::State) -> ganzir_github::Step<Self> {
                $crate::setting::observe(self, state)
            }

            $($on_write_refusal)?
        }
    };
}
pub(crate) use setting_operation;
