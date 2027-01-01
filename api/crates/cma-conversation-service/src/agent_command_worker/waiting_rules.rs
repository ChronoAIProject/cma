//! What a command record says about its wait for a worker. Times are whole seconds.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("waiting_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WorkKind {
    Interrupt,
    /// A message from a person who waits in an open conversation.
    Followup,
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WorkState {
    Queued,
    Running,
    Ended,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WorkLease {
    Free,
    Until(Option<u64>),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Waiting {
    pub kind: WorkKind,
    pub state: WorkState,
    pub dispatched: bool,
    pub lease: WorkLease,
    pub deadline: Option<u64>,
}

// Rule — The queue of a command ends at its deadline. A time that cannot be read ends nothing.
#[cfg_attr(verus_keep_ghost, verus_spec(ended => ensures queue_ended_rule(deadline, now, ended)))]
pub fn queue_ended(deadline: Option<u64>, now: Option<u64>) -> bool {
    match (deadline, now) {
        (Some(deadline), Some(now)) => now >= deadline,
        _ => false,
    }
}

// Rule — A worker may claim a queued command that has no dispatch and no lease that still runs.
#[cfg_attr(verus_keep_ghost, verus_spec(free => ensures claimable_rule(work, now, free)))]
pub fn claimable(work: Waiting, now: Option<u64>) -> bool {
    let leased = match (work.lease, now) {
        (WorkLease::Until(Some(until)), Some(now)) => now < until,
        _ => false,
    };
    matches!(work.state, WorkState::Queued) && !work.dispatched && !leased
}
