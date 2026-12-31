//! Decide when a publication needs its retiring Sandbox as the proof of an absent runtime.

use cma_sandbox_domain::status::AgentStatus;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// A Stop below a retiring Sandbox, and what its rows say about the runtime.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct AbsentRuntime {
    pub stops: bool,
    /// The Sandbox itself proves that no process is left.
    pub process_absent: bool,
    /// The runtime is missing, and only its provider could confirm that.
    pub runtime_missing: bool,
    /// The deployment accepts the Stop of a missing runtime.
    pub accepted: bool,
}

// Rule — A numbered Delete ends only from a deleting to a deleted Agent.
#[cfg_attr(verus_keep_ghost, verus_spec(ends => ensures final_delete_rule(numbered, current, next, ends)))]
pub fn final_delete(numbered: bool, current: AgentStatus, next: AgentStatus) -> bool {
    numbered && matches!(current, AgentStatus::Deleting) && matches!(next, AgentStatus::Deleted)
}

// Rule — A Stop or a final Delete that adds no runtime receipt needs its Sandbox as proof.
#[cfg_attr(verus_keep_ghost, verus_spec(needed => ensures sandbox_proof_rule(stops, deletes, same_receipts, needed)))]
pub fn needs_sandbox(stops: bool, deletes: bool, same_receipts: bool) -> bool {
    (stops || deletes) && same_receipts
}

// Rule — A Stop whose runtime is only missing is refused, unless the Sandbox proves the absence or the deployment accepts it.
#[cfg_attr(verus_keep_ghost, verus_spec(refused => ensures missing_runtime_rule(stop, refused)))]
pub fn refuses_missing_runtime(stop: &AbsentRuntime) -> bool {
    stop.stops && !stop.process_absent && stop.runtime_missing && !stop.accepted
}
