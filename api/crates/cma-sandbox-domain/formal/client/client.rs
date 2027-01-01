mod queued_message_equality_client;
mod retained_launch_protocol_client;
mod trigger_first_message_binding_client;
mod agent_conversation_settings_client;
mod workspace_bootstrap_client;
mod workspace_admission_client;
mod agent_preference_record_client;
mod connection_scope_client;
mod agent_connection_rules_client;
use cma_sandbox_domain::{status::*, SandboxCredentialRefusal, SandboxModelError};
mod agent_creation_title_client;
use vstd::prelude::*;

mod agent_operation_delivery_client;
mod open_send_client;
mod agent_store_client;
mod agent_work_fence_client;
mod agent_retirement_stop_client;
mod agent_transition_client;
mod creation_admission_client;
mod retired_cleanup_client;
mod binding_authority_client;
mod provider_binding_equality_client;
mod background_checkpoint_record_client;
mod background_checkpoint_plan_client;
mod background_checkpoint_phase_client;
mod background_checkpoint_progress_client;
mod background_checkpoint_work_client;
mod checkpoint_capture_preservation_client;
mod checkpoint_claim_reader_client;
mod checkpoint_history_client;
mod checkpoint_release_client;
mod checkpoint_writer_lease_client;
mod checkpoint_writer_renewal_client;
mod binding_profile_equality_client;
mod binding_conversation_identity_client;
mod binding_error_client;
mod binding_generation_client;
mod binding_profile_client;
mod transfer_identity_client;
mod binding_cases;
mod interruption_client;
mod hierarchy_selection_client;
mod home_custody_client;
mod home_recovery_records_client;
mod budget_error_client;
mod command_failure_code_client;
mod event_sequence_client;
mod exact_lease_copy_client;
mod failed_provision_preservation_client;
mod first_message_delivery_client;
mod first_message_shape_client;
mod provenance_comparison_client;
mod provisioning_client;
mod profile_snapshot_client;
mod profile_workspace_repository_client;
mod workspace_checks_client;
mod profile_sandbox_admission_client;
mod profile_visibility_client;
mod profile_connections_client;
mod original_open_receipt_client;
mod home_restore_custody_client;
mod migration_window_client;
mod migration_home_equality_client;
mod page_client;
mod quota_client;
mod recovery_save_disposition_client;
mod recovery_generation_client;
mod sandbox_operation_client;
mod sandbox_origin_client;
mod sandbox_store_client;
mod record_write_client;
mod retry_step_client;
mod retirement_credential_client;
mod retirement_archive_record_client;
mod released_lane_client;
mod pending_update_client;
mod runtime_binding_client;
mod runtime_generation_validation_client;
mod runtime_generation_policy_client;
mod resource_lineage_client;
mod runtime_image_origin_client;
mod runtime_loss_disposition_client;
mod service_access_floor_client;
mod service_access_replay_client;
mod service_access_rules_client;
mod service_grants_client;
mod service_scope_client;
mod service_access_successor_client;
mod credential_state_equality_client;
mod service_access_delivery_client;
mod service_reaches_client;
mod session_client;
mod runtime_update_records_client;
mod runtime_activity_client;
mod capture_status_client;
mod runtime_activity_order_client;
mod runtime_activity_evidence_client;
mod runtime_activity_rows_client;
mod runtime_activity_vector_client;
mod stop_reason_client;
mod store_names_client;
mod worktree_client;

include!("access_audit_client.rs");
include!("access_services_client.rs");
include!("backup_retention_client.rs");
include!("command_ledger_client.rs");
include!("command_parent_client.rs");
include!("command_readiness_client.rs");
include!("home_backup_client.rs");
mod home_backup_model_client;
mod home_backup_orphan_client;
include!("key_expiry_client.rs");
include!("lease_client.rs");
include!("ownership_client.rs");
include!("placement_client.rs");
include!("queued_message_client.rs");
include!("work_retry_client.rs");
include!("workspace_commit_client.rs");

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

mod agent_profile_equality_client;

mod consented_pause_client;
mod workspace_profile_equality_client;
mod sandbox_profile_equality_client;
mod image_rotation_client;

mod durable_event_client;

mod retained_operation_recovery_client;

mod restart_ready_client;

mod title_log_projection_client;
mod creation_worktree_client;
mod worktree_recovery_identity_client;
mod work_lease_client;
mod provision_work_schedule_client;
mod answer_context_client;
mod service_admission_client;
mod agent_restart_client;
mod agent_bootstrap_client;
mod startup_interruption_client;
mod agent_worktree_validation_client;

mod reprovision_input_client;

mod revive_failure_client;
mod revocation_debt_client;
mod binding_credential_retirement_client;
mod ordinary_work_facts_client;
mod credential_source_client;
mod work_custody_client;
mod workspace_ordinary_client;
mod agent_effect_client;
mod agent_read_filter_client;
mod rotation_accounting_client;
mod rotation_validation_client;
mod agent_settlement_client;
mod approval_checks_client;
mod approval_events_client;
mod approval_waits_client;
mod turn_timeout_identity_client;
mod agent_admission_client;
mod agent_lifecycle_client;
mod agent_work_authority_client;
mod lifecycle_metadata_client;
mod agent_selection_client;
mod agent_records_client;
mod owner_restart_client;
mod dependency_diagnostics_client;
mod maintenance_input_client;
mod owner_stop_client;
mod runtime_health_client;
mod suspended_runtime_client;
mod lifecycle_eligibility_client;
mod sandbox_runtime_image_origin_client;
mod agent_recovery_client;
mod worktree_naming_client;

mod turn_timeout_state_client;

mod turn_timeout_stored_forms_client;
mod skill_material_client;
mod skill_reference_client;
mod skill_capacity_client;
mod retained_skill_client;
mod retained_history_client;
mod skill_resolution_client;
mod skill_claim_client;
mod work_effect_retirement_client;
mod agent_operation_failure_client;
mod agent_operation_admission_client;
mod agent_operation_confirmation_client;
mod agent_operation_service_origin_client;
mod agent_settings_validation_client;
mod agent_operation_intent_text_client;
mod agent_operation_intent_validation_client;
mod agent_operation_kind_client;
mod agent_operation_record_validation_client;
mod agent_operation_terminal_delivery_client;
mod admission_records_client;
mod idle_sandbox_client;
mod quiet_pause_client;
mod task_experience_client;
mod worktree_record_client;
mod workspace_record_client;
mod workspace_removal_client;
mod workspace_preparation_client;
mod task_acceptance_client;

mod home_recovery_client;

mod mutation_guard_client;

mod profile_roster_client;
