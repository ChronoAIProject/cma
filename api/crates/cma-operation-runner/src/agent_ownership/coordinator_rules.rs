//! Decide the scheduling and maintenance steps of the ownership coordinator.

use super::validity::Validity;
use super::{MaintenancePolicy, RetirementIntent};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("coordinator_rules_spec.rs");

/// What a maintenance step does at a point where it checks its member.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MaintenancePoint {
    Continue,
    Stop,
    Fail,
}

/// Rule — Failures are contained only under the containment policy.
#[cfg_attr(verus_keep_ghost, verus_spec(contained => ensures contained_failures_result(policy, contained)))]
pub fn failures_are_contained(policy: MaintenancePolicy) -> bool {
    match policy {
        MaintenancePolicy::Legacy => false,
        MaintenancePolicy::ContainFailures => true,
    }
}

/// Rule — A step goes on while its member serves. Otherwise it stops for a planned drain and fails for every other reason.
#[cfg_attr(verus_keep_ghost, verus_spec(point => ensures maintenance_point_result(serving, planned_stop, point)))]
pub fn maintenance_point(serving: bool, planned_stop: bool) -> MaintenancePoint {
    if serving {
        MaintenancePoint::Continue
    } else if planned_stop {
        MaintenancePoint::Stop
    } else {
        MaintenancePoint::Fail
    }
}

/// Rule — A tracked Agent waits only while its lease write runs. An untracked one waits after a skipped heartbeat.
#[cfg_attr(verus_keep_ghost, verus_spec(deferred => ensures deferred_acquisition_result(write_runs, skipped, deferred)))]
pub fn acquisition_is_deferred(write_runs: Option<bool>, skipped: u32) -> bool {
    match write_runs {
        Some(running) => running,
        None => skipped > 0,
    }
}

/// Rule — An acquisition is traced only for a named request about the same Agent, and only while diagnostics are on.
#[cfg_attr(verus_keep_ghost, verus_spec(traced => ensures traced_acquisition_result(request_length, same_agent, enabled, traced)))]
pub fn acquisition_is_traced(request_length: usize, same_agent: bool, enabled: bool) -> bool {
    request_length > 0 && same_agent && enabled
}

/// Rule — A local authority is handed out only by a serving member and only while it is current.
#[cfg_attr(verus_keep_ghost, verus_spec(counts => ensures local_authority_result(serving, current, counts)))]
pub fn local_authority_counts(serving: bool, current: bool) -> bool {
    serving && current
}

/// Rule — A pass over a page starts at its cursor and wraps around once, so it names every entry exactly once.
#[cfg_attr(verus_keep_ghost, verus_spec(index => ensures rotation_index_result(start, offset, count, index)))]
pub fn rotation_index(start: usize, offset: usize, count: usize) -> Option<usize> {
    if start >= count || offset >= count {
        None
    } else if offset < count - start {
        Some(start + offset)
    } else {
        Some(offset - (count - start))
    }
}

/// Rule — A handoff is considered only for a current owner that is not retiring.
#[cfg_attr(verus_keep_ghost, verus_spec(considered => ensures considered_handoff_result(current, retiring, considered)))]
pub fn handoff_is_considered(current: bool, retiring: bool) -> bool {
    current && !retiring
}

/// Rule — A handoff is hinted only if placement prefers another member that can take the Agent now.
#[cfg_attr(verus_keep_ghost, verus_spec(other => ensures preferred_elsewhere_result(preferred, own, other)))]
pub fn another_member_is_preferred(preferred: Option<(&str, bool)>, own: &str) -> bool {
    match preferred {
        Some((member, can_claim)) => member != own && can_claim,
        None => false,
    }
}

/// Rule — With contained failures a pending retirement asks for cleanup. Otherwise a cancelled receiver does.
#[cfg_attr(verus_keep_ghost, verus_spec(due => ensures cleanup_due_result(contained, retirement_pending, receiver_cancelled, due)))]
pub fn cleanup_is_due(contained: bool, retirement_pending: bool, receiver_cancelled: bool) -> bool {
    if contained {
        retirement_pending
    } else {
        receiver_cancelled
    }
}

/// Rule — A live authority has no retirement source. Every other state keeps the name of what ended it.
#[cfg_attr(verus_keep_ghost, verus_spec(source => ensures retirement_source_result(state, source)))]
pub fn retirement_source<Deadline>(state: Validity<Deadline>) -> Option<&'static str> {
    match state {
        Validity::Live { .. } => None,
        Validity::ReceiverCancelled { source, .. } => Some(source),
        Validity::Revoked(source) => Some(source),
        Validity::Expired { .. } => Some("lease_expired"),
        Validity::RetryExpired { .. } => Some("lease_expired"),
        Validity::Retiring { intent } => match intent {
            RetirementIntent::Inactive => Some("inactive"),
            RetirementIntent::Cooperative => Some("cooperative"),
        },
        Validity::Unpublished => Some("unpublished"),
    }
}

/// Rule — A command waits for its Agent turn only before dispatch and only for a follow-up, first message or interrupt.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures waits_for_agent_turn_result(dispatched, followup, first, interrupt, result)))]
pub fn waits_for_agent_turn(dispatched: bool, followup: bool, first: bool, interrupt: bool) -> bool {
    !dispatched && (followup || first || interrupt)
}

/// Rule — Leave a prompt to another preferred member only for a live Agent without a turn or owner and with a confirmed preference.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures defer_idle_prompt_result(live, turn, unowned, preferred, result)))]
pub fn defer_idle_prompt(live: bool, turn: Option<u64>, unowned: bool, preferred: Option<bool>) -> bool {
    live && turn.is_none() && unowned && matches!(preferred, Some(true))
}

/// Rule — Read preference for the actual parent only when the Agent is live, idle and unowned.
#[cfg_attr(verus_keep_ghost, verus_spec(read => ensures preference_parent_result(live, turn, unowned, parent, read)))]
pub fn preference_parent<'a, P>(
    live: bool,
    turn: Option<u64>,
    unowned: bool,
    parent: Option<&'a P>,
) -> Option<&'a P> {
    if live && turn.is_none() && unowned {
        parent
    } else {
        None
    }
}
