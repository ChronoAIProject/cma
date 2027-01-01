//! What a worker may claim, and what it does when another worker holds the lane.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("claim_rules_spec.rs");

#[cfg(verus_keep_ghost)]
use super::waiting_rules::queue_ended_rule;
use super::waiting_rules::{queue_ended, Waiting, WorkKind};

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LeaseEnd {
    /// The queue of a Stop has ended. Nothing is claimed.
    QueueEnded,
    AtDeadline,
    Full,
}

// Rule — The lease of a Stop never runs past the end of its queue. Every other command gets the full lease.
#[cfg_attr(verus_keep_ghost, verus_spec(end => ensures lease_end_rule(work, requested, proposed, end)))]
pub fn lease_end(work: Waiting, requested: Option<u64>, proposed: Option<u64>) -> LeaseEnd {
    if !matches!(work.kind, WorkKind::Interrupt) {
        LeaseEnd::Full
    } else if queue_ended(work.deadline, requested) {
        LeaseEnd::QueueEnded
    } else if queue_ended(work.deadline, proposed) {
        LeaseEnd::AtDeadline
    } else {
        LeaseEnd::Full
    }
}

// Rule — A Stop is claimed inside its dispatch only when its lease ends exactly at its queue deadline and its authority is present.
#[cfg_attr(verus_keep_ghost, verus_spec(planned => ensures planned_stop_rule(kind, expires_at, deadline, authorized, planned)))]
pub fn planned_stop(kind: WorkKind, expires_at: &str, deadline: &str, authorized: bool) -> bool {
    matches!(kind, WorkKind::Interrupt) && authorized && expires_at == deadline
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct ClaimView<'a> {
    pub holder: &'a str,
    pub agent: &'a str,
    pub key: &'a str,
    pub target_turn: Option<u64>,
    pub revision: u64,
}

// Rule — A claim is accepted only from this worker, for the observed Agent, key, turn and receipt, one revision after the observed one and without a dispatch.
#[cfg_attr(verus_keep_ghost, verus_spec(exact => ensures claim_matches_rule(observed, claimed, same_receipt, dispatched, exact)))]
pub fn claim_matches(
    observed: ClaimView<'_>,
    claimed: ClaimView<'_>,
    same_receipt: bool,
    dispatched: bool,
) -> bool {
    let same_turn = match (observed.target_turn, claimed.target_turn) {
        (Some(observed), Some(claimed)) => observed == claimed,
        (None, None) => true,
        _ => false,
    };
    claimed.holder == observed.holder
        && claimed.agent == observed.agent
        && same_receipt
        && claimed.key == observed.key
        && same_turn
        && observed.revision < u64::MAX
        && claimed.revision == observed.revision + 1
        && !dispatched
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LastOperation {
    Absent,
    Stop { blocks: bool },
    Other { blocks: bool },
}

// Rule — A follow-up that could not be claimed asks the store to retire an earlier Stop only when its Sandbox is active, its Agent is ready and that Stop still blocks the lane.
#[cfg_attr(verus_keep_ghost, verus_spec(asks => ensures ended_stop_recovery_rule(kind, sandbox_active, agent_ready, last, asks)))]
pub fn ended_stop_recovery(
    kind: WorkKind,
    sandbox_active: bool,
    agent_ready: bool,
    last: LastOperation,
) -> bool {
    matches!(kind, WorkKind::Followup)
        && sandbox_active
        && agent_ready
        && matches!(last, LastOperation::Stop { blocks: true })
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LaneWait {
    Operation,
    Timeout,
    Message,
    Lane,
}

// Rule — The wait for the lane names the first reason that holds: the last operation, a turn timeout, an undelivered message, or the lane itself.
#[cfg_attr(verus_keep_ghost, verus_spec(wait => ensures lane_wait_rule(last, timeout_blocks, undelivered, wait)))]
pub fn lane_wait(last: LastOperation, timeout_blocks: bool, undelivered: bool) -> LaneWait {
    match last {
        LastOperation::Stop { blocks: true } | LastOperation::Other { blocks: true } => {
            LaneWait::Operation
        }
        _ if timeout_blocks => LaneWait::Timeout,
        _ if undelivered => LaneWait::Message,
        _ => LaneWait::Lane,
    }
}

// Rule — A Stop whose queue ends before the normal recheck looks at the lane again soon.
#[cfg_attr(verus_keep_ghost, verus_spec(late => ensures late_stop_rule(work, recheck_at, late)))]
pub fn late_stop(work: Waiting, recheck_at: Option<u64>) -> bool {
    matches!(work.kind, WorkKind::Interrupt) && queue_ended(work.deadline, recheck_at)
}
