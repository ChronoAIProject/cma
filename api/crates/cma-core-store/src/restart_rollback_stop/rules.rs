#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

// Rule — Only deletion of a restarting Agent carries its predecessor's closure.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures rollback_closure_needed_rule(restarting, deleting, result)))]
pub fn closure_needed(restarting: bool, deleting: bool) -> bool {
    restarting && deleting
}

// Rule — Carry only the exact completion time attested by the qualified Stop.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures rollback_closure_match_rule(closed, stored, result)))]
pub fn closure_matches(closed: &str, stored: &str) -> bool {
    closed == stored
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct AgentEvidence<'a> {
    pub stopped: bool,
    pub owner_stop: bool,
    pub pending_stop: bool,
    pub active_lease: bool,
    pub stopped_at: Option<&'a str>,
    pub conversation: Option<&'a str>,
    pub workspace: &'a str,
    pub sandbox: &'a str,
    pub slot: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct StopWitness<'a> {
    pub completed_at: &'a str,
    pub time_valid: bool,
    pub conversation: &'a str,
    pub conversation_nonblank: bool,
    pub workspace: Option<&'a str>,
    pub sandbox: &'a str,
    pub slot: &'a str,
    pub runtime_generation: u64,
    pub boot: &'a str,
    pub home: &'a str,
    pub processes: u32,
}

// Rule — Require the exact stopped owner, Agent and runtime lineage, with no live processes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures rollback_agent_witness_rule(agent, witness, result)))]
pub fn valid_agent_witness(agent: AgentEvidence<'_>, witness: StopWitness<'_>) -> bool {
    agent.stopped
        && agent.owner_stop
        && !agent.pending_stop
        && !agent.active_lease
        && agent.stopped_at == Some(witness.completed_at)
        && witness.time_valid
        && witness.conversation_nonblank
        && agent.conversation == Some(witness.conversation)
        && witness.workspace == Some(agent.workspace)
        && witness.sandbox == agent.sandbox
        && witness.slot == agent.slot
        && witness.runtime_generation != 0
        && !witness.boot.is_empty()
        && !witness.home.is_empty()
        && witness.processes == 0
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct LeaseEvidence<'a> {
    pub restart: bool,
    pub rollback: bool,
    pub operation: &'a str,
    pub current_fence: u64,
    pub fence: u64,
    pub originating_fence: u64,
    pub action: &'a str,
    pub revision: u64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct RollbackEvidence<'a> {
    pub reserved_operation: &'a str,
    pub reserved_origin: u64,
    pub write_fence: u64,
    pub reserved_authority: u64,
    pub reserved_action: &'a str,
    pub settled_operation: &'a str,
    pub settled_fence: u64,
    pub settled_revision: u64,
    pub response_authority: u64,
    pub response_action: &'a str,
    pub provenance_origin: u64,
}

// Rule — Require the retained Restart's successor fence and exact reserved and settled identities.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures rollback_authority_rule(lease, evidence, result)))]
pub fn valid_rollback_fence(lease: LeaseEvidence<'_>, evidence: RollbackEvidence<'_>) -> bool {
    lease.restart
        && lease.rollback
        && !lease.operation.is_empty()
        && lease.originating_fence != 0
        && lease.current_fence == lease.fence
        && evidence.reserved_operation == lease.operation
        && evidence.settled_operation == lease.operation
        && evidence.reserved_origin == lease.originating_fence
        && evidence.provenance_origin == evidence.reserved_origin
        && evidence.write_fence >= evidence.reserved_origin
        && evidence.write_fence.checked_add(1) == Some(evidence.reserved_authority)
        && evidence.reserved_authority == lease.fence
        && evidence.response_authority == evidence.reserved_authority
        && evidence.settled_fence == lease.fence
        && evidence.reserved_action == lease.action
        && evidence.response_action == lease.action
        && evidence.settled_revision > 0
        && evidence.settled_revision <= lease.revision
}
