use cma_types::ids::AgentCommandId;
use cma_types::{AgentId, SandboxId};

use crate::status::AgentStatus;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("command_ledger_spec.rs");

/// The retained identity of a worker's command claim.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct CommandClaim {
    pub agent_id: AgentId,
    pub command_id: AgentCommandId,
    pub holder: String,
    pub fence: u64,
}

/// A read-only scheduling observation for command reconciliation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandReconcileHead {
    pub agent_id: AgentId,
    pub sandbox_id: Option<SandboxId>,
    pub last_seq: u64,
    pub status: AgentStatus,
    pub working_without_approval: bool,
    pub runtime_generation: Option<u64>,
    pub active_turn: Option<u64>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReplayDecision {
    Existing,
    Corrupt,
    NotFound,
    IdempotencyConflict,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ReplayIdentity<'a> {
    pub scope: &'a str,
    pub key: &'a str,
    pub fingerprint: &'a str,
}

// Rule — Replay a retained command only for the same key scope, owner and intent.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures exact_replay(&requested, &stored, same_owner, same_continuation, result)))]
pub fn replay_decision(
    requested: ReplayIdentity<'_>,
    stored: ReplayIdentity<'_>,
    same_owner: bool,
    same_continuation: bool,
) -> ReplayDecision {
    if stored.scope != requested.scope || stored.key != requested.key {
        ReplayDecision::Corrupt
    } else if !same_owner {
        ReplayDecision::NotFound
    } else if stored.fingerprint != requested.fingerprint || !same_continuation {
        ReplayDecision::IdempotencyConflict
    } else {
        ReplayDecision::Existing
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LaneClaimPlan {
    Corrupt,
    Busy,
    Claim { fence: u64, following_fence: u64 },
}

// Rule — Claim only within the retained order and allocate one BSON-storable fence successor.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lane_claim_effect(last_order, command_order, lease_live, next_fence, result)))]
pub fn plan_lane_claim(
    last_order: u64,
    command_order: u64,
    lease_live: bool,
    next_fence: u64,
) -> LaneClaimPlan {
    if command_order > last_order {
        LaneClaimPlan::Corrupt
    } else if lease_live {
        LaneClaimPlan::Busy
    } else if next_fence >= i64::MAX as u64 {
        LaneClaimPlan::Corrupt
    } else {
        LaneClaimPlan::Claim {
            fence: next_fence,
            following_fence: next_fence + 1,
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ClaimIdentity<'a> {
    pub agent: &'a str,
    pub command: &'a str,
    pub holder: &'a str,
    pub fence: u64,
}

// Rule — A live lease grants only the recorded Agent, command, holder and fence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == live_claim_authority(&expected, &current, lease_live)))]
pub fn permits_claim(
    expected: ClaimIdentity<'_>,
    current: ClaimIdentity<'_>,
    lease_live: bool,
) -> bool {
    lease_live
        && expected.agent == current.agent
        && expected.command == current.command
        && expected.holder == current.holder
        && expected.fence == current.fence
}
