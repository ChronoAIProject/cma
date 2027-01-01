//! Decide who may claim the skill work of an Agent, and how its write ends.

use cma_sandbox_domain::status::AgentStatus;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// How one attempt to write a claim continues.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClaimEnd<E> {
    Claimed,
    Refused,
    /// Another write came first. Read the Agent again.
    Again,
    Failed(E),
}

// Rule — A Workspace wait is retried only below a current authority of the asking member.
#[cfg_attr(verus_keep_ghost, verus_spec(held => ensures wait_retry_authority_rule(current, member, holder, held)))]
pub fn retry_held(current: bool, member: &str, holder: &str) -> bool {
    current && member == holder
}

// Rule — The authority must be placed on exactly the Agent of this retry.
#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures wait_retry_agent_rule(placed, agent, same)))]
pub fn retry_placed(placed: Option<&str>, agent: &str) -> bool {
    match placed {
        Some(placed) => placed == agent,
        None => false,
    }
}

// Rule — A retry runs in the placement of its own member only.
#[cfg_attr(verus_keep_ghost, verus_spec(placement => ensures wait_retry_placement_rule(member, revision, holder, placement)))]
pub fn retry_placement(member: &str, revision: u64, holder: &str) -> Option<u64> {
    if member == holder {
        Some(revision)
    } else {
        None
    }
}

// Rule — A row that a startup owns is not claimed as skill work.
#[cfg_attr(verus_keep_ghost, verus_spec(starts => ensures work_startup_row_rule(operation, starts)))]
pub fn starts(operation: Option<&str>) -> bool {
    match operation {
        Some(operation) => operation == "start_agent",
        None => false,
    }
}

// Rule — Work is parked only when its row names a park and that park is still active.
#[cfg_attr(verus_keep_ghost, verus_spec(holds => ensures work_parked_rule(named, active, holds)))]
pub fn park_holds(named: bool, active: bool) -> bool {
    named && active
}

// Rule — After an expired adoption was retired, the row is read again while adoption is in use.
#[cfg_attr(verus_keep_ghost, verus_spec(again => ensures work_retired_adoption_rule(retired, adoption, again)))]
pub fn read_again(retired: bool, adoption: bool) -> bool {
    retired && adoption
}

// Rule — Work is held while its stored lease ends after this time.
#[cfg_attr(verus_keep_ghost, verus_spec(held =>
    requires until matches Some(until) ==> crate::rules::answers_one_result_for(later, until, now),
    ensures work_lease_held_rule(until, now, later, held),
))]
pub fn work_held<T>(until: Option<&T>, now: &T, later: impl FnOnce(&T, &T) -> bool) -> bool {
    match until {
        Some(until) => later(until, now),
        None => false,
    }
}

// Rule — Only a ready Agent without a requested stop gets its due skill installed.
#[cfg_attr(verus_keep_ghost, verus_spec(claims => ensures work_claimable_rule(status, stop_requested, skill_due, claims)))]
pub fn claimable(status: AgentStatus, stop_requested: bool, skill_due: bool) -> bool {
    matches!(status, AgentStatus::Ready) && !stop_requested && skill_due
}

// Rule — A claim writes the directly following revision, or none after the last one.
#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures work_claim_revision_rule(revision, next)))]
pub fn next_revision(revision: u64) -> Option<u64> {
    revision.checked_add(1)
}

// Rule — A written claim is given out and a lost one is refused. Only a conflict is tried again.
#[cfg_attr(verus_keep_ghost, verus_spec(end =>
    requires written matches Err(error) ==> crate::rules::answers_one_result_to(conflicts, &error),
    ensures work_claim_end_rule(written, conflicts, end),
))]
pub fn claim_end<E>(written: Result<bool, E>, conflicts: impl FnOnce(&E) -> bool) -> ClaimEnd<E> {
    match written {
        Ok(true) => ClaimEnd::Claimed,
        Ok(false) => ClaimEnd::Refused,
        Err(error) => {
            if conflicts(&error) {
                ClaimEnd::Again
            } else {
                ClaimEnd::Failed(error)
            }
        }
    }
}
