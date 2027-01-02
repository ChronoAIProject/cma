mod runtime_loss_client;
mod home_restore_custody_client;
mod agent_creation_title_client;
mod agent_observations_client;
mod agent_title_client;
mod agent_preference_record_client;
mod connection_scope_client;
mod credential_endpoint_client;
mod credential_reaches_client;
mod credential_scope_client;
mod owner_pause_client;
mod credit_drain_client;
mod credit_pause_drain_agent_client;
mod home_recovery_client;
mod sandbox_operation_client;
mod profile_roster_client;
mod runtime_binding_client;
mod work_lease_authority_client;
mod workspace_bootstrap_client;

use cma_sandbox_domain::{status::*, SandboxCredentialRefusal, SandboxModelError};
use vstd::prelude::*;

mod agent_transition_client;
mod first_message_shape_client;
mod mutation_guard_client;
mod startup_claim_scope_client;
mod startup_custody_client;

include!("access_audit_client.rs");
include!("access_services_client.rs");
include!("backup_retention_client.rs");
include!("command_ledger_client.rs");
include!("command_parent_client.rs");
include!("command_readiness_client.rs");
include!("home_backup_client.rs");
include!("key_expiry_client.rs");
include!("lease_client.rs");
include!("ownership_client.rs");
include!("placement_client.rs");

verus! {

pub fn check_sandbox_credential_prerequisite_code(refusal: SandboxCredentialRefusal) {
    let setup = SandboxCredentialRefusal::SetupRequired.code();
    assert(setup@ == "sandbox_credential_setup_required"@); // checks sandbox_credential_prerequisite_code with check_sandbox_credential_prerequisite_code in sandbox_credential_prerequisite_codes
    let connections = SandboxCredentialRefusal::ConnectionsRequired.code();
    assert(connections@ == "connections_required"@);
    let unavailable = SandboxCredentialRefusal::Unavailable.code();
    assert(unavailable@ == "connection_unavailable"@);
    let code = refusal.code();
    assert((refusal is SetupRequired) == (code@ == "sandbox_credential_setup_required"@));
    assert((refusal is ConnectionsRequired) == (code@ == "connections_required"@));
    assert((refusal is Unavailable) == (code@ == "connection_unavailable"@));
}

pub fn check_sandbox_status_tag() {
    let tag = SandboxStatus::Reviving.as_str();
    assert(tag@ == "reviving"@); // checks sandbox_status_tag with check_sandbox_status_tag in sandbox_status_traits
    assert(sandbox_status_tag(SandboxStatus::Reviving, "reviving"));
    assert(!sandbox_status_tag(SandboxStatus::Reviving, "resuming"));
}

pub fn check_sandbox_status_at_place(place: u32) {
    let first = stored_sandbox_status(0);
    let last = stored_sandbox_status(8);
    let any = stored_sandbox_status(place);
    assert(first == Some(SandboxStatus::Provisioning) && last == Some(SandboxStatus::Retired) && (any is None <==> place >= 9) && (place == 5 ==> any == Some(SandboxStatus::Rotating))); // checks sandbox_status_at_place with check_sandbox_status_at_place in sandbox_status_keeps_every_stored_form
}

pub fn check_sandbox_status_form() {
    let pausing = sandbox_status_form(SandboxStatus::Pausing);
    let paused = sandbox_status_form(SandboxStatus::Paused);
    assert(pausing.0 == 2 && pausing.1@ == "pausing"@ && paused.0 == 3 && paused.1@ == "paused"@); // checks sandbox_status_form_rule with check_sandbox_status_form in sandbox_status_keeps_every_stored_form
}

pub fn check_sandbox_status_name() {
    let tag = SandboxStatus::Active.name();
    assert(tag@ == "active"@); // checks sandbox_status_name with check_sandbox_status_name in sandbox_transitions
    assert(sandbox_status_name(SandboxStatus::Active, "active"));
    assert(!sandbox_status_name(SandboxStatus::Active, "ready"));
}

pub fn check_workspace_status_tag() {
    let tag = WorkspaceStatus::Removing.as_str();
    assert(tag@ == "removing"@); // checks workspace_status_tag with check_workspace_status_tag in workspace_status_traits
    assert(workspace_status_tag(WorkspaceStatus::Removing, "removing"));
    assert(!workspace_status_tag(WorkspaceStatus::Removing, "removed"));
}

pub fn check_workspace_status_name() {
    let tag = WorkspaceStatus::Ready.name();
    assert(tag@ == "ready"@); // checks workspace_status_name with check_workspace_status_name in workspace_transitions
    assert(workspace_status_name(WorkspaceStatus::Ready, "ready"));
    assert(!workspace_status_name(WorkspaceStatus::Ready, "active"));
}

pub fn check_worktree_status_name() {
    let tag = WorktreeStatus::Creating.name();
    assert(tag@ == "creating"@); // checks worktree_status_name with check_worktree_status_name in worktree_transitions
    assert(worktree_status_name(WorktreeStatus::Creating, "creating"));
    assert(!worktree_status_name(WorktreeStatus::Creating, "preparing"));
}

pub fn check_agent_status_tag() {
    let tag = AgentStatus::WaitingApproval.as_str();
    assert(tag@ == "waiting_approval"@); // checks agent_status_tag with check_agent_status_tag in agent_status_traits
    assert(agent_status_tag(AgentStatus::WaitingApproval, "waiting_approval"));
    assert(!agent_status_tag(AgentStatus::WaitingApproval, "working"));
}

pub fn check_agent_status_name() {
    let tag = AgentStatus::Ready.name();
    assert(tag@ == "ready"@); // checks agent_status_name with check_agent_status_name in agent_transitions
    assert(agent_status_name(AgentStatus::Ready, "ready"));
    assert(!agent_status_name(AgentStatus::Ready, "active"));
}

pub fn check_sandbox_accepts_work(status: SandboxStatus) {
    let accepted = status.accepts_work();
    assert(accepted == (status is Active)); // checks sandbox_accepts_work with check_sandbox_accepts_work in sandbox_status_traits
    assert(sandbox_accepts_work(SandboxStatus::Active, true));
    assert(sandbox_accepts_work(SandboxStatus::Paused, false));
}

pub fn check_sandbox_terminal(status: SandboxStatus) {
    let terminal = status.is_terminal();
    assert(terminal == (status is Retired)); // checks sandbox_terminal with check_sandbox_terminal in sandbox_status_traits
    assert(sandbox_terminal(SandboxStatus::Retired, true));
    assert(sandbox_terminal(SandboxStatus::Retiring, false));
    assert(sandbox_terminal(SandboxStatus::Failed, false));
}

pub fn check_workspace_terminal(status: WorkspaceStatus) {
    let terminal = status.is_terminal();
    assert(terminal == (status is Removed)); // checks workspace_terminal with check_workspace_terminal in workspace_status_traits
    assert(workspace_terminal(WorkspaceStatus::Removed, true));
    assert(workspace_terminal(WorkspaceStatus::Removing, false));
}

pub fn check_agent_live(status: AgentStatus) {
    let live = status.is_live();
    assert(live == (!(status is Stopping || status is Stopped || status is Restarting || status is Deleting || status is Failed || status is Deleted))); // checks agent_live with check_agent_live in agent_status_traits
    assert(agent_live(AgentStatus::Paused, true));
    assert(agent_live(AgentStatus::Stopping, false));
}

pub fn check_agent_terminal(status: AgentStatus) {
    let terminal = status.is_terminal();
    assert(terminal == (status is Deleted)); // checks agent_terminal with check_agent_terminal in agent_status_traits
    assert(agent_terminal(AgentStatus::Deleted, true));
    assert(agent_terminal(AgentStatus::Deleting, false));
}

pub fn check_sandbox_transition() {
    let retired = SandboxStatus::Retiring.transition(SandboxStatus::Retired);
    assert(retired is Ok && retired->Ok_0 is Retired); // checks sandbox_transition_result with check_sandbox_transition in sandbox_transitions
    let refused = SandboxStatus::Retired.transition(SandboxStatus::Failed);
    assert(match refused {
        Err(SandboxModelError::InvalidTransition { resource, from, to }) =>
            resource@ == "sandbox"@ && from@ == "retired"@ && to@ == "failed"@,
        _ => false,
    });
    assert(sandbox_edge(SandboxStatus::Retiring, SandboxStatus::Retired));
    assert(!sandbox_edge(SandboxStatus::Retired, SandboxStatus::Failed));
}

pub fn check_workspace_transition() {
    let removed = WorkspaceStatus::Removing.transition(WorkspaceStatus::Removed);
    assert(removed is Ok && removed->Ok_0 is Removed); // checks workspace_transition_result with check_workspace_transition in workspace_transitions
    let refused = WorkspaceStatus::Ready.transition(WorkspaceStatus::Removed);
    assert(match refused {
        Err(SandboxModelError::InvalidTransition { resource, from, to }) =>
            resource@ == "workspace"@ && from@ == "ready"@ && to@ == "removed"@,
        _ => false,
    });
    assert(workspace_edge(WorkspaceStatus::Removing, WorkspaceStatus::Removed));
    assert(!workspace_edge(WorkspaceStatus::Ready, WorkspaceStatus::Removed));
}

pub fn check_worktree_transition() {
    let removed = WorktreeStatus::Removing.transition(WorktreeStatus::Removed);
    assert(removed is Ok && removed->Ok_0 is Removed); // checks worktree_transition_result with check_worktree_transition in worktree_transitions
    let refused = WorktreeStatus::Creating.transition(WorktreeStatus::Removed);
    assert(match refused {
        Err(SandboxModelError::InvalidTransition { resource, from, to }) =>
            resource@ == "worktree"@ && from@ == "creating"@ && to@ == "removed"@,
        _ => false,
    });
    assert(worktree_edge(WorktreeStatus::Removing, WorktreeStatus::Removed));
    assert(!worktree_edge(WorktreeStatus::Creating, WorktreeStatus::Removed));
}

pub fn check_agent_transition() {
    let stopped = AgentStatus::WaitingApproval.transition(AgentStatus::Stopped);
    assert(stopped is Ok && stopped->Ok_0 is Stopped); // checks agent_transition_result with check_agent_transition in agent_transitions
    let refused = AgentStatus::Deleted.transition(AgentStatus::Restarting);
    assert(match refused {
        Err(SandboxModelError::InvalidTransition { resource, from, to }) =>
            resource@ == "agent"@ && from@ == "deleted"@ && to@ == "restarting"@,
        _ => false,
    });
    assert(agent_edge(AgentStatus::WaitingApproval, AgentStatus::Stopped));
    assert(!agent_edge(AgentStatus::Deleted, AgentStatus::Restarting));
}

pub fn check_sandbox_update_refusal() {
    let refused = SandboxStatus::Retired.runtime_update_blocked_reason();
    assert(refused is Some && refused->Some_0@ == "The Sandbox is retired. Runtime updates are unavailable."@); // checks sandbox_update_refusal with check_sandbox_update_refusal in update_refusals
    let allowed = SandboxStatus::Paused.runtime_update_blocked_reason();
    assert(allowed is None);
    assert(sandbox_update_refusal(SandboxStatus::Paused, None));
    assert(!sandbox_update_refusal(SandboxStatus::Retired, None));
}


pub fn check_admission_order() {
    use cma_sandbox_domain::admission::{admission_result, classify_request, AdmissionDecision, AdmissionRequest, AdmissionState};

    let retiring = AdmissionState {
        sandbox: SandboxStatus::Retiring,
        in_flight_update_target: Some("image-b"),
        has_working_agent: true,
    };
    let deletion = classify_request(retiring, AdmissionRequest::DeleteAgent(AgentStatus::Working));
    assert(deletion is Idempotent); // checks admission_result with check_admission_order in admission_cases::retirement_precedes_child_and_update_classification
    let update = classify_request(retiring, AdmissionRequest::Update { target_image: "image-b" });
    assert(update is Gone410);
    let stopped = classify_request(retiring, AdmissionRequest::StopAgent(AgentStatus::Deleted));
    assert(stopped is Gone410);

    let active = AdmissionState { sandbox: SandboxStatus::Active, ..retiring };
    let replay = classify_request(active, AdmissionRequest::Update { target_image: "image-b" });
    assert(replay is Idempotent);
    let conflict = classify_request(active, AdmissionRequest::Update { target_image: "Image-b" });
    assert(conflict is Conflict409);

    assert(admission_result(retiring, AdmissionRequest::DeleteAgent(AgentStatus::Working), AdmissionDecision::Idempotent));
    assert(!admission_result(retiring, AdmissionRequest::DeleteAgent(AgentStatus::Working), AdmissionDecision::Conflict409));
}

pub fn check_destructive_admission() {
    use cma_sandbox_domain::admission::{classify_request, destructive_choice, AdmissionDecision, AdmissionRequest, AdmissionState};

    let paused = AdmissionState { sandbox: SandboxStatus::Paused, in_flight_update_target: None, has_working_agent: false };
    let pausing = AdmissionState { sandbox: SandboxStatus::Pausing, ..paused };
    let admitted = classify_request(paused, AdmissionRequest::Retire);
    assert(admitted is Admit); // checks destructive_choice with check_destructive_admission in admission_cases::destructive_requests_use_the_parent_transition_boundary definition of admission::classify_request
    let preempted = classify_request(pausing, AdmissionRequest::Retire);
    assert(preempted is Preempt);

    assert(destructive_choice(SandboxStatus::Pausing) == AdmissionDecision::Preempt);
    assert(destructive_choice(SandboxStatus::Paused) == AdmissionDecision::Admit);
}

}

include!("pause_client.rs");

mod answer_context_client;

mod bootstrap_inputs_client;

mod background_checkpoint_validation_client;
mod retained_checkpoint_validation_client;
mod retained_home_validation_client;
#[path = "first_message_validation_client.rs"]
mod first_message_validation_client;
#[path = "first_message_failure_client.rs"]
mod first_message_failure_client;
#[path = "agent_preferences_client.rs"]
mod agent_preferences_client;

mod sandbox_credential_state_client;
mod sandbox_credential_validation_client;

mod sandbox_entry_validation_client;

mod sandbox_lifecycle_order_client;
mod sandbox_lifecycle_validation_client;

mod sandbox_runtime_validation_client;

mod sandbox_service_validation_client;

mod validation_stage_order_client;
mod sandbox_validation_order_client;
mod sandbox_validation_client;

mod rotation_agent_roster_client;

mod custom_runtime_authority_client;
mod startup_parents_client;
mod runtime_image_client;

mod custom_runtime_validation_client;
mod retained_checkpoint_callers_client;
mod retained_home_callers_client;
mod sandbox_service_rosters_client;
