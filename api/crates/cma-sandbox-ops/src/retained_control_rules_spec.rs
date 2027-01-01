verus! {
pub open spec fn close_parent_authority_rule(f: CloseParents, result: bool) -> bool {
    let same_parents = f.agent_sandbox@ == f.sandbox@ && f.workspace_sandbox@ == f.sandbox@
        && f.agent_workspace@ == f.workspace@ && f.sandbox_owner@ == f.agent_owner@ && f.workspace_owner@ == f.agent_owner@;
    let sandbox_available = f.sandbox_status == SandboxStatus::Active && f.runtime_present && !f.operation_pending;
    let workspace_available = f.workspace_status == WorkspaceStatus::Ready
        || (f.workspace_status == WorkspaceStatus::Removing && f.purpose == CloseProofPurpose::SettleStop);
    result == (same_parents && sandbox_available && workspace_available)
}
pub open spec fn stop_runtime_binding_rule(sandbox: &str, receipt_sandbox: &str, generation: Option<u64>, receipt_generation: u64, boot: Option<&str>, receipt_boot: &str, result: bool) -> bool {
    result == (sandbox@ == receipt_sandbox@ && generation == Some(receipt_generation)
        && boot.is_some() && boot.unwrap()@ == receipt_boot@)
}
pub open spec fn stop_home_identity_rule(home: Option<&str>, expected: &str, result: bool) -> bool {
    result == (home.is_some() && home.unwrap()@ == expected@)
}
pub open spec fn missing_restart_stop_rule(turn: bool, owner_first_message: bool, result: MissingRestartStop) -> bool {
    match result {
        MissingRestartStop::TurnUnsettled => turn || owner_first_message,
        MissingRestartStop::ControlConflict => !turn && !owner_first_message,
    }
}
pub open spec fn restart_stop_evidence_rule<T>(observed: Option<T>, turn: bool, owner_first_message: bool, outcome: Result<T, MissingRestartStop>) -> bool {
    match outcome {
        Ok(stop) => observed == Some(stop),
        Err(refusal) => observed is None && missing_restart_stop_rule(turn, owner_first_message, refusal),
    }
}
pub open spec fn retained_grant_owner_rule(owner: &str, revision: u64, expected_owner: &str, expected_revision: u64, result: bool) -> bool {
    result == (expected_owner@ == owner@ && expected_revision == revision)
}
pub open spec fn retained_grant_capacity_rule(cpu: u32, memory: u32, release_cpu: u32, release_memory: u32, supported: bool, result: bool) -> bool {
    result == (supported && cpu == release_cpu && memory == release_memory)
}
pub open spec fn retained_predecessor_allowed_rule(paused: bool, revive_eligible: bool, result: bool) -> bool {
    result == (paused && revive_eligible)
}
pub open spec fn retained_grant_proposal_rule(plan: RetainedProposal, proposal: RetainedProposal, result: bool) -> bool {
    result == (plan.sandbox@ == proposal.sandbox@ && plan.owner@ == proposal.owner@
        && plan.sandbox_revision == proposal.sandbox_revision && plan.policy_revision == proposal.policy_revision
        && plan.journal_recovery == proposal.journal_recovery)
}
pub open spec fn retained_policy_open_rule(open: bool, scope_enabled: bool, result: bool) -> bool {
    result == (open ==> scope_enabled)
}
pub open spec fn retained_redemption_refusal_rule<T>(store_conflict: bool, preflight: Option<T>, store_error: T, result: T) -> bool {
    if store_conflict && preflight.is_some() { result == preflight.unwrap() }
    else { result == store_error }
}
}
