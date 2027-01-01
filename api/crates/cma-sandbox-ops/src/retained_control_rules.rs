//! Admission of retained Agent control and explicit runtime changes.

use crate::close_proof_purpose::CloseProofPurpose;
use cma_sandbox_domain::status::{SandboxStatus, WorkspaceStatus};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("retained_control_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct CloseParents<'a> {
    pub agent_sandbox: &'a str,
    pub agent_owner: &'a str,
    pub agent_workspace: &'a str,
    pub sandbox: &'a str,
    pub sandbox_owner: &'a str,
    pub sandbox_status: SandboxStatus,
    pub operation_pending: bool,
    pub runtime_present: bool,
    pub workspace: &'a str,
    pub workspace_sandbox: &'a str,
    pub workspace_owner: &'a str,
    pub workspace_status: WorkspaceStatus,
    pub purpose: CloseProofPurpose,
}

// Rule — Retained control requires the same owned parents and an active Sandbox without an in-flight operation. Only Stop settlement permits a removing Workspace.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures close_parent_authority_rule(facts, result)))]
pub fn close_parent_authority(facts: CloseParents<'_>) -> bool {
    facts.agent_sandbox == facts.sandbox
        && facts.agent_owner == facts.sandbox_owner
        && matches!(facts.sandbox_status, SandboxStatus::Active)
        && !facts.operation_pending
        && facts.runtime_present
        && matches!(
            (facts.workspace_status, facts.purpose),
            (WorkspaceStatus::Ready, _)
                | (WorkspaceStatus::Removing, CloseProofPurpose::SettleStop)
        )
        && facts.workspace == facts.agent_workspace
        && facts.workspace_sandbox == facts.sandbox
        && facts.workspace_owner == facts.agent_owner
}

// Rule — A retained Stop must identify the current Sandbox and its exact recorded generation and boot.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures stop_runtime_binding_rule(sandbox, receipt_sandbox, generation, receipt_generation, boot, receipt_boot, result)))]
pub fn stop_runtime_binding(
    sandbox: &str,
    receipt_sandbox: &str,
    generation: Option<u64>,
    receipt_generation: u64,
    boot: Option<&str>,
    receipt_boot: &str,
) -> bool {
    sandbox == receipt_sandbox
        && generation == Some(receipt_generation)
        && boot == Some(receipt_boot)
}

// Rule — Retained Stop evidence requires a present and exactly matching Home identity.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures stop_home_identity_rule(home, expected, result)))]
pub fn stop_home_identity(home: Option<&str>, expected: &str) -> bool {
    home == Some(expected)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MissingRestartStop {
    TurnUnsettled,
    ControlConflict,
}

// Rule — Without a Stop acknowledgement, either an active conversation turn or the owner restart first message must retain the unsettled-turn refusal.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures missing_restart_stop_rule(turn, owner_first_message, result)))]
pub fn missing_restart_stop(turn: bool, owner_first_message: bool) -> MissingRestartStop {
    if turn || owner_first_message {
        MissingRestartStop::TurnUnsettled
    } else {
        MissingRestartStop::ControlConflict
    }
}

// Rule — A recorded Stop returns its original evidence. A missing Stop refuses as unsettled only while a conversation turn remains.
#[cfg_attr(verus_keep_ghost, verus_spec(outcome => ensures restart_stop_evidence_rule(observed, turn, owner_first_message, outcome)))]
pub fn restart_stop_evidence<T>(
    observed: Option<T>,
    turn: bool,
    owner_first_message: bool,
) -> Result<T, MissingRestartStop> {
    match observed {
        Some(stop) => Ok(stop),
        None => Err(missing_restart_stop(turn, owner_first_message)),
    }
}

// Rule — Preview and fresh redemption require the same Sandbox owner and admitted revision.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retained_grant_owner_rule(owner, revision, expected_owner, expected_revision, result)))]
pub fn retained_grant_owner(
    owner: &str,
    revision: u64,
    expected_owner: &str,
    expected_revision: u64,
) -> bool {
    owner == expected_owner && revision == expected_revision
}

// Rule — Retained runtime changes preserve the exact admitted CPU and memory and require the Sandbox's update support.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retained_grant_capacity_rule(cpu, memory, release_cpu, release_memory, supported, result)))]
pub fn retained_grant_capacity(
    cpu: u32,
    memory: u32,
    release_cpu: u32,
    release_memory: u32,
    supported: bool,
) -> bool {
    cpu == release_cpu && memory == release_memory && supported
}

// Rule — Retained predecessor observation may begin only for a paused Sandbox eligible for revival.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retained_predecessor_allowed_rule(paused, revive_eligible, result)))]
pub fn retained_predecessor_allowed(paused: bool, revive_eligible: bool) -> bool {
    paused && revive_eligible
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RetainedProposal<'a> {
    pub sandbox: &'a str,
    pub owner: &'a str,
    pub sandbox_revision: u64,
    pub policy_revision: u64,
    pub journal_recovery: bool,
}

// Rule — Replayed grants keep the same Sandbox, owner, revision, policy revision and journal intent before the digest is checked.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retained_grant_proposal_rule(plan, proposal, result)))]
pub fn retained_grant_proposal(plan: RetainedProposal<'_>, proposal: RetainedProposal<'_>) -> bool {
    plan.sandbox == proposal.sandbox
        && plan.owner == proposal.owner
        && plan.sandbox_revision == proposal.sandbox_revision
        && plan.policy_revision == proposal.policy_revision
        && plan.journal_recovery == proposal.journal_recovery
}

// Rule — Closing retained write policy is always allowed; opening requires a configured write scope.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retained_policy_open_rule(open, scope_enabled, result)))]
pub fn retained_policy_open(open: bool, scope_enabled: bool) -> bool {
    !open || scope_enabled
}

// Rule — A failed preflight explains a redemption conflict, while an unresolved store outcome retains the store failure itself.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retained_redemption_refusal_rule(store_conflict, preflight, store_error, result)))]
pub fn retained_redemption_refusal<T>(
    store_conflict: bool,
    preflight: Option<T>,
    store_error: T,
) -> T {
    match (store_conflict, preflight) {
        (true, Some(error)) => error,
        _ => store_error,
    }
}
