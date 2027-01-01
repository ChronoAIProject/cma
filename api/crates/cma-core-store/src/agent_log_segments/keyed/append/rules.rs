//! What a failed step or a commit leaves of the durable claim of one append.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

use cma_kit_mongo::transactions::CommitResolution;

/// What the labels of a driver error tell about its transaction.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DriverFault {
    /// A commit may be stored.
    pub unknown: bool,
    pub transient: bool,
}

/// What becomes of the claim when its transaction did not start.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum StartEnd<R> {
    /// Release it and start another attempt.
    Again,
    /// Release it and refuse.
    Refuse(R),
    /// Keep it and report the driver error.
    Keep,
}

/// Only a known abort or a typed refusal releases the claim. An unknown result always keeps it.
#[cfg_attr(verus_keep_ghost, verus_spec(end => ensures keyed_start_end_rule(fault, refusal, end)))]
pub fn start_end<R>(fault: DriverFault, refusal: Option<R>) -> StartEnd<R> {
    if fault.unknown {
        return StartEnd::Keep;
    }
    if fault.transient {
        return StartEnd::Again;
    }
    match refusal {
        Some(refusal) => StartEnd::Refuse(refusal),
        None => StartEnd::Keep,
    }
}

/// The two steps that write in the transaction.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Step {
    Publish,
    Enqueue,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StepFault {
    Conflict,
    Refused,
    Driver(DriverFault),
}

/// What becomes of the claim when a step failed before the commit.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StepEnd {
    /// Release it and start another attempt.
    Again,
    /// Release it and refuse.
    Refuse,
    /// Keep it and refuse.
    Keep,
}

/// A changed Agent repeats only its publication. An unknown result keeps the claim of every step.
#[cfg_attr(verus_keep_ghost, verus_spec(end => ensures keyed_step_end_rule(step, fault, end)))]
pub fn step_end(step: Step, fault: StepFault) -> StepEnd {
    match (fault, step) {
        (StepFault::Driver(DriverFault { unknown: true, .. }), _) => StepEnd::Keep,
        (
            StepFault::Driver(DriverFault {
                transient: true, ..
            }),
            _,
        ) => StepEnd::Again,
        (StepFault::Conflict, Step::Publish) => StepEnd::Again,
        _ => StepEnd::Refuse,
    }
}

/// A commit, or why none was sent.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum Sent<R, D> {
    Answered(CommitResolution<D>),
    /// The work ended first, and the abort is acknowledged.
    Aborted(R),
    /// The work ended first, and the abort has no answer.
    Unacknowledged(D),
}

/// What becomes of the claim after the commit.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum CommitEnd<R, D> {
    /// The publication consumed it.
    Stored,
    /// Release it and start another attempt.
    Again,
    /// Only a read-back can tell.
    ReadBack,
    /// Release it and refuse.
    Refuse(R),
    /// Keep it and report the driver error.
    Keep(D),
}

/// Only a known abort releases the claim. A commit or an abort without an answer never does.
#[cfg_attr(verus_keep_ghost, verus_spec(end => ensures keyed_commit_end_rule(sent, end)))]
pub fn commit_end<R, D>(sent: Sent<R, D>) -> CommitEnd<R, D> {
    match sent {
        Sent::Answered(CommitResolution::Committed) => CommitEnd::Stored,
        Sent::Answered(CommitResolution::Retry(_)) => CommitEnd::Again,
        Sent::Answered(CommitResolution::Unknown(_)) => CommitEnd::ReadBack,
        Sent::Aborted(refusal) => CommitEnd::Refuse(refusal),
        Sent::Answered(CommitResolution::Failed(error)) | Sent::Unacknowledged(error) => {
            CommitEnd::Keep(error)
        }
    }
}
