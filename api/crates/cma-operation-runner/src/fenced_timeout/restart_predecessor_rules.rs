//! Verify the exact saved Stop predecessor used by a claimed Restart.

#[cfg(verus_keep_ghost)]
use super::control_helper_rules::{comparison_equal, control_comparison};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("restart_predecessor_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct AcceptedStopPredecessor<'a, Evidence> {
    pub revision: u64,
    pub conversation: &'a str,
    pub generation: u64,
    pub incarnation: u64,
    pub agent: &'a str,
    pub operation: &'a str,
    pub evidence_agent: &'a str,
    pub evidence_operation: &'a str,
    pub evidence: &'a Evidence,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct SavedStopPredecessor<'a, Evidence> {
    pub revision: i64,
    pub conversation: &'a str,
    pub generation: u64,
    pub closed_incarnation: u64,
    pub restart_incarnation: u64,
    pub close_operation: Option<&'a str>,
    pub close_digest: Option<&'a str>,
    pub evidence: Option<&'a Evidence>,
    pub command_operation: Option<&'a str>,
    pub stopped_at: Option<&'a str>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct PredecessorTimes {
    pub stopped: Option<u64>,
    pub completed: Option<u64>,
    pub accepted: Option<u64>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RestartPredecessorStep<'a> {
    Refuse,
    ReadTimes(&'a str),
    Confirmed,
}

// Rule — Require the original saved Stop and its exact retained acceptance before reading ordered timestamps.
#[cfg_attr(verus_keep_ghost, verus_spec(step =>
    requires saved matches Some(record)
        ==> (record.evidence matches Some(evidence)
            ==> control_comparison((evidence, accepted.evidence), same)),
    ensures restart_predecessor_rule(accepted, saved, times, same, step)
))]
pub fn restart_predecessor<'a, E, F: FnOnce(&'a E, &'a E) -> bool>(
    accepted: &AcceptedStopPredecessor<'a, E>,
    saved: Option<&SavedStopPredecessor<'a, E>>,
    times: Option<PredecessorTimes>,
    same: F,
) -> RestartPredecessorStep<'a> {
    let Some(saved) = saved else {
        return RestartPredecessorStep::Refuse;
    };
    if saved.revision < 0
        || saved.revision as u64 != accepted.revision
        || saved.conversation != accepted.conversation
        || saved.generation != accepted.generation
        || saved.closed_incarnation.checked_add(1) != Some(accepted.incarnation)
        || saved.restart_incarnation != accepted.incarnation
        || saved.close_operation.is_some()
        || saved.close_digest.is_some()
        || !matches!(saved.evidence, Some(evidence) if same(evidence, accepted.evidence))
        || accepted.evidence_agent != accepted.agent
        || accepted.evidence_operation != accepted.operation
        || matches!(saved.command_operation, Some(command) if command != accepted.operation)
    {
        return RestartPredecessorStep::Refuse;
    }
    let Some(stopped_at) = saved.stopped_at else {
        return RestartPredecessorStep::Refuse;
    };
    let Some(times) = times else {
        return RestartPredecessorStep::ReadTimes(stopped_at);
    };
    if matches!((times.stopped, times.completed, times.accepted),
        (Some(stopped), Some(completed), Some(accepted)) if completed <= stopped && stopped <= accepted)
    {
        RestartPredecessorStep::Confirmed
    } else {
        RestartPredecessorStep::Refuse
    }
}
