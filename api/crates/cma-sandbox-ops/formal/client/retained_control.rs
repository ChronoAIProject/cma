use cma_sandbox_domain::status::{SandboxStatus, WorkspaceStatus};
use cma_sandbox_ops::{close_proof_purpose::CloseProofPurpose, retained_control_rules::*};
use vstd::prelude::*;

verus! {
pub fn check_close_parent_authority_rule(facts: CloseParents<'_>) {
    let ghost pending = facts.operation_pending;
    let ghost active = facts.sandbox_status == SandboxStatus::Active;
    let ghost runtime = facts.runtime_present;
    let admitted = close_parent_authority(facts);
    assert(admitted ==> active && !pending && runtime);
    let stop = close_parent_authority(CloseParents {
        agent_sandbox: "sandbox", agent_owner: "owner", agent_workspace: "workspace",
        sandbox: "sandbox", sandbox_owner: "owner", sandbox_status: SandboxStatus::Active, operation_pending: false,
        runtime_present: true, workspace: "workspace", workspace_sandbox: "sandbox", workspace_owner: "owner",
        workspace_status: WorkspaceStatus::Removing, purpose: CloseProofPurpose::SettleStop,
    });
    assert(stop);
    let restart = close_parent_authority(CloseParents {
        agent_sandbox: "sandbox", agent_owner: "owner", agent_workspace: "workspace",
        sandbox: "sandbox", sandbox_owner: "owner", sandbox_status: SandboxStatus::Active, operation_pending: false,
        runtime_present: true, workspace: "workspace", workspace_sandbox: "sandbox", workspace_owner: "owner",
        workspace_status: WorkspaceStatus::Removing, purpose: CloseProofPurpose::AdmitRestart,
    });
    assert(!restart); // checks close_parent_authority_rule with retained_control::check_close_parent_authority_rule in retained_control::close_parent_authority_rule
}

pub fn check_stop_runtime_binding_rule(generation: Option<u64>, boot: Option<&str>) {
    let admitted = stop_runtime_binding("sandbox", "sandbox", generation, 7, boot, "boot");
    assert(admitted ==> generation == Some(7));
    let admitted = stop_runtime_binding("sandbox", "sandbox", Some(7), 7, Some("boot"), "boot");
    assert(admitted);
    let missing = stop_runtime_binding("sandbox", "sandbox", Some(7), 7, None, "boot");
    assert(!missing); // checks stop_runtime_binding_rule with retained_control::check_stop_runtime_binding_rule in retained_control::stop_runtime_binding_rule
}

pub fn check_stop_home_identity_rule(home: Option<&str>, original: &str) {
    let admitted = stop_home_identity(home, original);
    assert(admitted && home.is_some() ==> home.unwrap()@ == original@);
    let admitted = stop_home_identity(Some("home"), "home");
    assert(admitted);
    let missing = stop_home_identity(None, "home");
    assert(!missing); // checks stop_home_identity_rule with retained_control::check_stop_home_identity_rule in retained_control::stop_home_identity_rule
}

pub fn check_missing_restart_stop_rule(turn: bool, first: bool) {
    let outcome = missing_restart_stop(turn, first);
    assert(outcome is ControlConflict ==> !turn && !first);
    let outcome = missing_restart_stop(false, true);
    assert(outcome is TurnUnsettled);
    let outcome = missing_restart_stop(false, false);
    assert(outcome is ControlConflict); // checks missing_restart_stop_rule with retained_control::check_missing_restart_stop_rule in retained_control::missing_restart_stop_rule
}

pub fn check_restart_stop_evidence_rule(observed: Option<u64>, turn: bool, first: bool) {
    let outcome = restart_stop_evidence(observed, turn, first);
    let original = restart_stop_evidence(Some(42u64), true, true);
    let missing = restart_stop_evidence(None::<u64>, false, true);
    let ghost exact = match observed {
        Some(record) => outcome == Ok(record),
        None => if turn || first {
            outcome == Err(MissingRestartStop::TurnUnsettled)
        } else {
            outcome == Err(MissingRestartStop::ControlConflict)
        },
    };
    assert(exact && original == Ok(42u64) && missing == Err(MissingRestartStop::TurnUnsettled)); // checks restart_stop_evidence_rule with retained_control::check_restart_stop_evidence_rule in retained_control::restart_uses_original_stop_or_exact_missing_evidence_refusal
}

pub fn check_retained_grant_owner_rule(owner: &str, revision: u64, original: &str, expected: u64) {
    let admitted = retained_grant_owner(owner, revision, original, expected);
    assert(admitted ==> owner@ == original@);
    let admitted = retained_grant_owner("owner", 4, "owner", 4);
    assert(admitted);
    let changed = retained_grant_owner("owner", 5, "owner", 4);
    assert(!changed); // checks retained_grant_owner_rule with retained_control::check_retained_grant_owner_rule in retained_control::retained_grant_owner_rule
}

pub fn check_retained_grant_capacity_rule(cpu: u32, memory: u32, target_cpu: u32, target_memory: u32, supported: bool) {
    let admitted = retained_grant_capacity(cpu, memory, target_cpu, target_memory, supported);
    assert(admitted ==> cpu == target_cpu && supported);
    let admitted = retained_grant_capacity(1000, 2048, 1000, 2048, true);
    assert(admitted);
    let changed = retained_grant_capacity(1000, 2048, 1000, 4096, true);
    assert(!changed); // checks retained_grant_capacity_rule with retained_control::check_retained_grant_capacity_rule in retained_control::retained_grant_capacity_rule
}

pub fn check_retained_predecessor_allowed_rule(paused: bool, eligible: bool) {
    let admitted = retained_predecessor_allowed(paused, eligible);
    assert(admitted ==> paused);
    let admitted = retained_predecessor_allowed(true, true);
    assert(admitted);
    let busy = retained_predecessor_allowed(true, false);
    assert(!busy); // checks retained_predecessor_allowed_rule with retained_control::check_retained_predecessor_allowed_rule in retained_control::retained_predecessor_allowed_rule
}

pub fn check_retained_grant_proposal_rule(plan: RetainedProposal<'_>, proposal: RetainedProposal<'_>) {
    let ghost current = plan.sandbox_revision;
    let ghost admitted = proposal.sandbox_revision;
    let matches = retained_grant_proposal(plan, proposal);
    assert(matches ==> current == admitted);
    let plan = RetainedProposal { sandbox: "sandbox", owner: "owner", sandbox_revision: 4, policy_revision: 3, journal_recovery: false };
    let exact = RetainedProposal { sandbox: "sandbox", owner: "owner", sandbox_revision: 4, policy_revision: 3, journal_recovery: false };
    let matches = retained_grant_proposal(plan, exact);
    assert(matches);
    let plan = RetainedProposal { sandbox: "sandbox", owner: "owner", sandbox_revision: 4, policy_revision: 3, journal_recovery: false };
    let changed = RetainedProposal { sandbox: "sandbox", owner: "owner", sandbox_revision: 4, policy_revision: 3, journal_recovery: true };
    let matches = retained_grant_proposal(plan, changed);
    assert(!matches); // checks retained_grant_proposal_rule with retained_control::check_retained_grant_proposal_rule in retained_control::retained_grant_proposal_rule
}

pub fn check_retained_policy_open_rule(open: bool, scope: bool) {
    let accepted = retained_policy_open(open, scope);
    assert(!open ==> accepted);
    let close = retained_policy_open(false, false);
    assert(close);
    let open = retained_policy_open(true, false);
    assert(!open); // checks retained_policy_open_rule with retained_control::check_retained_policy_open_rule in retained_control::retained_policy_open_rule
}

pub fn check_retained_redemption_refusal_rule(conflict: bool, preflight: Option<u8>, store: u8) {
    let error = retained_redemption_refusal(conflict, preflight, store);
    assert(preflight.is_none() ==> error == store);
    let conflict = retained_redemption_refusal(true, Some(1_u8), 2);
    assert(conflict == 1);
    let unresolved = retained_redemption_refusal(false, Some(1_u8), 2);
    assert(unresolved == 2); // checks retained_redemption_refusal_rule with retained_control::check_retained_redemption_refusal_rule in retained_control::retained_redemption_refusal_rule
}
}
