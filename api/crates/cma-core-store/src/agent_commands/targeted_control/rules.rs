//! Which targeted control is admitted, and when its transaction is tried again.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

use crate::agent_access_requests::collections::bytes_precede;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ControlStart {
    WriteFirst,
    ReadFirst,
}

// Rule — A control under a conversation binding writes the fence of that binding first. Every other one takes its snapshot with its first read.
#[cfg_attr(verus_keep_ghost, verus_spec(start => ensures control_start_rule(bound, start)))]
pub fn control_start(bound: bool) -> ControlStart {
    if bound {
        ControlStart::WriteFirst
    } else {
        ControlStart::ReadFirst
    }
}

/// How one transaction of a control ended without its result.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ControlEnd {
    /// The driver stopped it before the commit.
    Driver { certainly_aborted: bool },
    /// MongoDB aborted the commit.
    CommitAborted,
    /// The commit failed, or its result is unknown.
    CommitUncertain,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NextControl {
    Again,
    Unavailable,
}

// Rule — A control is tried again only after an attempt that certainly wrote nothing. An uncertain commit is reported and never repeated.
#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures control_attempt_rule(end, next)))]
pub fn next_control(end: ControlEnd) -> NextControl {
    match end {
        ControlEnd::Driver { certainly_aborted } => {
            if certainly_aborted {
                NextControl::Again
            } else {
                NextControl::Unavailable
            }
        }
        ControlEnd::CommitAborted => NextControl::Again,
        ControlEnd::CommitUncertain => NextControl::Unavailable,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ControlMode {
    Lookup,
    Reserve,
    Inspect,
}

// Rule — A reservation that promotes a queued message repeats only a control that promoted one, and the other way round. A lookup and an inspection do not ask.
#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures control_source_rule(mode, promotes, promoted, same)))]
pub fn control_keeps_source(mode: ControlMode, promotes: bool, promoted: bool) -> bool {
    match mode {
        ControlMode::Reserve => promotes == promoted,
        ControlMode::Lookup | ControlMode::Inspect => true,
    }
}

/// The revision that the caller observed beside the stored Agent, and the
/// first revision from which only output has changed the Agent.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ObservedRevision {
    pub expected: u64,
    pub current: u64,
    pub output_floor: Option<u64>,
    pub has_presentation: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MissingControl {
    Missing { fenced: bool },
    MissingAfterOutput { fenced: bool },
    NeverAdmitted,
    Reserve { output_advanced: bool },
}

// Rule — A lookup reports a missing control behind both fences. An inspection proves that an older revision can never be admitted, unless only output has advanced the Agent since. An observation of the current turn with a recorded presentation takes no fence, because it grants nothing. Only a reservation admits.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures missing_control_rule(mode, seen, step)))]
pub fn missing_control(mode: ControlMode, seen: ObservedRevision) -> MissingControl {
    let output_advanced = match seen.output_floor {
        Some(floor) => floor <= seen.expected && seen.expected < seen.current,
        None => false,
    };
    match mode {
        ControlMode::Lookup => MissingControl::Missing { fenced: true },
        ControlMode::Reserve => MissingControl::Reserve { output_advanced },
        ControlMode::Inspect => {
            if output_advanced {
                MissingControl::MissingAfterOutput {
                    fenced: !seen.has_presentation,
                }
            } else if seen.expected < seen.current {
                MissingControl::NeverAdmitted
            } else {
                MissingControl::Missing {
                    fenced: !seen.has_presentation || seen.expected != seen.current,
                }
            }
        }
    }
}

// Rule — A Stop reaches only the runtime to which its message was sent. Other controls do not ask for the runtime.
#[cfg_attr(verus_keep_ghost, verus_spec(held => ensures control_runtime_rule(stop, sent_to, running, held)))]
pub fn control_holds_runtime(stop: bool, sent_to: Option<u64>, running: Option<u64>) -> bool {
    let same = match (sent_to, running) {
        (Some(sent_to), Some(running)) => sent_to == running,
        (None, None) => true,
        _ => false,
    };
    !stop || same
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StopDeadline {
    Passed,
    Requested,
    Limit,
}

// Rule — A Stop is refused unless its deadline comes after its admission. Otherwise it ends at the earlier one of its own deadline and the limit of a turn. The times are compared in the order of their stored texts.
#[cfg_attr(verus_keep_ghost, verus_spec(deadline => ensures stop_deadline_rule(requested, admitted, limit, deadline)))]
pub fn stop_deadline(requested: &str, admitted: &str, limit: &str) -> StopDeadline {
    let requested = requested.as_bytes();
    if !bytes_precede(admitted.as_bytes(), requested) {
        StopDeadline::Passed
    } else if bytes_precede(limit.as_bytes(), requested) {
        StopDeadline::Limit
    } else {
        StopDeadline::Requested
    }
}

// Rule — A Stop whose deadline passed while it was reserved is not committed.
#[cfg_attr(verus_keep_ghost, verus_spec(live => ensures live_stop_rule(stop, expired, live)))]
pub fn stop_is_live(stop: bool, expired: bool) -> bool {
    !stop || !expired
}
