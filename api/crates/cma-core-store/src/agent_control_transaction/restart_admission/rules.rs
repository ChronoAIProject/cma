//! Decide who may restart an Agent, which fence the Restart gets and what a repeated request answers.
use crate::agent_log_segments::writer_plan::capacity::AppendCapacity;
use cma_sandbox_domain::{lease::MajorOpKind, status::AgentStatus};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// A request to restart an Agent, with the operation that its claim has to name.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct AskedRestart<'a> {
    pub owner: &'a str,
    pub caller: &'a str,
    pub claimed_by: &'a str,
    pub operation: &'a str,
    pub expected: &'a str,
}

/// A stored acceptance that answers a repeated request.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct RepeatedRestart<'a> {
    pub agent: &'a str,
    pub revision: u64,
    /// The time of the acceptance can be read.
    pub timed: bool,
    pub incarnation: u64,
    pub stop: &'a str,
}

/// A Stop with the Agent and the parents that it names.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct NamedStop<'a> {
    pub agent: &'a str,
    pub workspace: &'a str,
    pub sandbox: &'a str,
    pub operation: &'a str,
}

/// What the admission of a Restart does with the record of a later runtime.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RuntimeRecord {
    /// The Stop ran on the runtime that the Restart continues. There is no record.
    Unneeded,
    /// This admission repaired the record and stores it.
    Stored,
    /// The record was there and has to stay unchanged until the write.
    Expected,
}

// Rule — Only the authorized owner restarts an Agent, with an own claim on exactly this operation and a valid key.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures restart_caller_rule(asks, authorized, valid_key, allowed)))]
pub fn restart_allowed(asks: &AskedRestart<'_>, authorized: bool, valid_key: bool) -> bool {
    asks.caller == asks.owner
        && authorized
        && asks.claimed_by == asks.caller
        && asks.operation == asks.expected
        && valid_key
}

// Rule — A stored acceptance answers only for its own Agent, from a revision that the Agent has reached, and only when it is complete.
#[cfg_attr(verus_keep_ghost, verus_spec(answers => ensures restart_repeated_rule(stored, agent, revision, answers)))]
pub fn acceptance_answers(stored: &RepeatedRestart<'_>, agent: &str, revision: u64) -> bool {
    stored.agent == agent
        && stored.revision != 0
        && stored.revision <= revision
        && stored.timed
        && stored.incarnation > 1
        && stored.stop != ""
}

// Rule — The Stop behind an acceptance is the named one of the same Agent and the same parents, and it held a fence.
#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures restart_stop_rule(stop, fence, expected, same)))]
pub fn stop_named(stop: &NamedStop<'_>, fence: u64, expected: &NamedStop<'_>) -> bool {
    stop.agent == expected.agent
        && stop.workspace == expected.workspace
        && stop.sandbox == expected.sandbox
        && stop.operation == expected.operation
        && fence != 0
}

// Rule — While the Agent still has the accepted revision, its row carries this acceptance below a lease that qualifies it.
#[cfg_attr(verus_keep_ghost, verus_spec(kept =>
    requires lease matches Some(lease) ==> qualified.requires((lease,)) && crate::rules::answers_once_to(qualified, lease),
    ensures restart_schedule_rule(accepted, current, active, lease, qualified, kept),
))]
pub fn schedule_kept<'a, L, F: FnOnce(&'a L) -> bool>(
    accepted: u64,
    current: u64,
    active: bool,
    lease: Option<&'a L>,
    qualified: F,
) -> bool {
    if accepted != current {
        true
    } else if !active {
        false
    } else {
        match lease {
            Some(lease) => qualified(lease),
            None => false,
        }
    }
}

// Rule — The Stop is repaired before the admission only for a source that names a later runtime.
#[cfg_attr(verus_keep_ghost, verus_spec(named => ensures restart_later_rule(source, later, named)))]
pub fn later_source<S>(source: Option<S>, later: bool) -> Option<S> {
    if later {
        source
    } else {
        None
    }
}

// Rule — A later runtime needs its record: the repaired one is stored, and an old one has to stay unchanged.
#[cfg_attr(verus_keep_ghost, verus_spec(record => ensures restart_record_rule(later, repaired, record)))]
pub fn runtime_record(later: bool, repaired: bool) -> RuntimeRecord {
    if !later {
        RuntimeRecord::Unneeded
    } else if repaired {
        RuntimeRecord::Stored
    } else {
        RuntimeRecord::Expected
    }
}

// Rule — A Stop is proved by its acknowledgement and a cancelled Restart by its own end. No other operation precedes a Restart.
#[cfg_attr(verus_keep_ghost, verus_spec(proof => ensures restart_proof_rule(previous, acknowledged, rolled_back, proof)))]
pub fn proof_of<T>(previous: MajorOpKind, acknowledged: T, rolled_back: T) -> Option<T> {
    match previous {
        MajorOpKind::StopAgent => Some(acknowledged),
        MajorOpKind::RestartAgent => Some(rolled_back),
        _ => None,
    }
}

// Rule — The order of the commands never falls below the one that an earlier Restart recorded.
#[cfg_attr(verus_keep_ghost, verus_spec(kept => ensures restart_order_rule(stored, recorded, kept)))]
pub fn order_kept(stored: Option<u64>, recorded: Option<u64>) -> bool {
    match (recorded, stored) {
        (None, _) => true,
        (Some(recorded), Some(stored)) => stored >= recorded,
        (Some(_), None) => false,
    }
}

// Rule — A Workspace with as many live Agents as its limit refuses the Restart and names their number, at most 255.
#[cfg_attr(verus_keep_ghost, verus_spec(full => ensures restart_limit_rule(live, limit, full)))]
pub fn workspace_full(live: u64, limit: u8) -> Option<u8> {
    if live < limit as u64 {
        None
    } else if live > 255 {
        Some(255)
    } else {
        Some(live as u8)
    }
}

// Rule — Only an Agent that still restarts wakes the workers of its Sandbox.
#[cfg_attr(verus_keep_ghost, verus_spec(woken => ensures restart_wake_rule(status, sandbox, woken)))]
pub fn woken_sandbox<T>(status: AgentStatus, sandbox: T) -> Option<T> {
    if matches!(status, AgentStatus::Restarting) {
        Some(sandbox)
    } else {
        None
    }
}

// Rule — An admission that ends an open first message may use the log room of a Stop. One without entries needs no extra room.
#[cfg_attr(verus_keep_ghost, verus_spec(capacity => ensures restart_capacity_rule(entries, capacity)))]
pub fn restart_capacity(entries: usize) -> AppendCapacity {
    if entries == 0 {
        AppendCapacity::Normal
    } else {
        AppendCapacity::StopOrFailure
    }
}
