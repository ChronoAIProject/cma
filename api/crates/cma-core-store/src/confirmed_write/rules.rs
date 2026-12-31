//! Pure decisions between the attempt of a write and its answer.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// What one attempt left in its open transaction.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum Attempted<T, W> {
    /// The answer was stored before, so nothing is committed.
    Kept(T),
    /// The commit stores this answer. The record finds it when the commit has no reply.
    Written { answer: T, record: W },
}

/// How the round of an attempt goes on.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum RoundStep<T, W, E> {
    /// Abort the transaction and give this answer.
    Keep(T),
    Commit {
        answer: T,
        record: W,
    },
    /// No commit was sent. `unsent_write_step` judges the error.
    Unsent(E),
}

/// Rule — Only an attempt that wrote something is committed, with its own answer and record. An answer that was stored before is given without a commit. A failed attempt keeps its error.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures attempted_round_rule(attempted, step)))]
pub fn attempted_round<T, W, E>(attempted: Result<Attempted<T, W>, E>) -> RoundStep<T, W, E> {
    match attempted {
        Ok(Attempted::Kept(answer)) => RoundStep::Keep(answer),
        Ok(Attempted::Written { answer, record }) => RoundStep::Commit { answer, record },
        Err(error) => RoundStep::Unsent(error),
    }
}

/// How the stored result of a commit without a reply is found.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum Readback<T, E> {
    /// Read it at this operation time of the session.
    At { time: T, error: E },
    /// Read nothing. The commit stays unknown.
    Untimed(E),
}

/// Rule — A commit without a reply is read back only when its session has an operation time, and at exactly this time. Its error is kept either way.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures lost_commit_readback_rule(time, error, plan)))]
pub fn lost_commit_readback<T, E>(time: Option<T>, error: E) -> Readback<T, E> {
    match time {
        Some(time) => Readback::At { time, error },
        None => Readback::Untimed(error),
    }
}

/// Why an attempt sent no commit. `transient` is the driver's own label.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum UnsentWrite<R, E> {
    /// The transaction did not start. Its starter has cleaned up.
    NotStarted {
        transient: bool,
        error: E,
    },
    Driver {
        transient: bool,
        error: E,
    },
    Refused(R),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum UnsentEnd<R, E> {
    Again(E),
    Unavailable(E),
    Refused(R),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct UnsentStep<R, E> {
    pub abort: bool,
    pub end: UnsentEnd<R, E>,
}

/// Rule — Every started transaction without a commit is aborted. Only a failure that the driver calls transient is repeated. Every other failure and every refusal keeps its own error.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures unsent_write_step_rule(unsent, step)))]
pub fn unsent_write_step<R, E>(unsent: UnsentWrite<R, E>) -> UnsentStep<R, E> {
    let (abort, transient, error) = match unsent {
        UnsentWrite::Refused(refusal) => {
            return UnsentStep {
                abort: true,
                end: UnsentEnd::Refused(refusal),
            }
        }
        UnsentWrite::NotStarted { transient, error } => (false, transient, error),
        UnsentWrite::Driver { transient, error } => (true, transient, error),
    };
    let end = if transient {
        UnsentEnd::Again(error)
    } else {
        UnsentEnd::Unavailable(error)
    };
    UnsentStep { abort, end }
}
