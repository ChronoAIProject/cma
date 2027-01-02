use cma_conversation_service::media_continuations::protocol::MediaContinuationKind;
use cma_conversation_service::retry_after_invalidation;
use vstd::prelude::*;

include!("attachment_path_client.rs");
include!("continuation_policy_client.rs");
include!("artifact_policy_client.rs");
include!("attestation_policy_client.rs");
include!("body_intake_client.rs");
include!("capacity_client.rs");
include!("command_entry_client.rs");
include!("execution_policy_client.rs");
include!("failure_policy_client.rs");
include!("file_read_client.rs");
include!("file_write_client.rs");
include!("forward_client.rs");
include!("handoff_recovery_client.rs");
include!("ingress_client.rs");
include!("observation_admission_client.rs");
include!("observation_trace_client.rs");
include!("observation_control_client.rs");
mod provider_tool_policy_client;
mod scheduler_pickup_client;
mod missing_recovery_client;
include!("ownership_client.rs");
include!("live_recovery_selection_client.rs");
include!("public_streams_client.rs");
include!("relay_control_client.rs");
include!("relay_capacity_client.rs");
include!("queued_cancellation_client.rs");
include!("media_source_policy_client.rs");
include!("protocol_client.rs");
include!("suggestion_generation_client.rs");
include!("title_service_client.rs");
include!("upload_intent_client.rs");
include!("upload_policy_client.rs");

include!("reconcile_folds_client.rs");
include!("resource_participant_route_client.rs");

mod first_message_client;
mod operation_parent_client;
mod linear_input_client;
mod claimed_service_rules_client;
mod managed_refresh_client;
mod operation_commit_client;
mod operation_outcome_client;
mod operation_funding_client;
mod operation_authority_client;
mod operation_admission_client;
mod operation_prewrite_client;
mod operation_queue_client;
mod settings_replay_client;

verus! {

pub fn full_retry_cache_keeps_existing_entries_only() {
    let missing = retry_after_invalidation(true, None, 4096);
    let retained = retry_after_invalidation(true, Some(5), 4096);
    let disabled = retry_after_invalidation(false, Some(4), 4095);
    assert(missing.remember is None && missing.delay_ms == 250 && retained.remember == Some(6) && retained.delay_ms == 5000 && disabled.remember is None && disabled.delay_ms == 0); // checks retry_after_invalidation_rule with full_retry_cache_keeps_existing_entries_only in retry_plan_keeps_existing_entries_at_capacity
}

} // verus!

mod call_failure_client;

mod service_skill_client;

mod file_identity_client;
mod poke_inbound_policy_client;
mod poke_outbound_policy_client;
mod prepared_wake_policy_client;
mod reconcile_wake_policy_client;
mod live_attachment_rules_client;
mod relay_diagnostic_policy_client;
mod relay_diagnostics_client;
mod relay_live_policy_client;
mod relay_public_access_policy_client;
mod runtime_update_wake_policy_client;

mod observation_route_policy_client;
mod observation_query_policy_client;

mod observation_custody_policy_client;

mod relay_maintenance_policy_client;

mod sandbox_scheduler_rules_client;

mod live_budget_stop_policy_client;

mod agent_schedule_rules_client;

mod agent_log_fleet_policy_client;

mod cohort_preparation_rules_client;

mod live_registry_rules_client;

mod output_receipt_rules_client;

mod resource_effect_rules_client;
mod effect_intent_identity_client;

mod revocation_rules_client;

mod sweep_rules_client;

mod relay_auth_rules_client;

mod relay_http_rules_client;
mod relay_http_admission_client;

mod relay_assembly_rules_client;

mod browser_control_rules_client;
mod browser_observation_rules_client;
mod environment_rules_client;
mod environment_release_rules_client;
mod file_rename_rules_client;
mod outbound_wake_admission_client;
mod observation_batch_rules_client;
mod observation_cache_admission_rules_client;
mod observation_generation_rules_client;
mod observation_command_rules_client;
mod observation_refresh_rules_client;
mod observation_release_rules_client;
mod observation_renewal_rules_client;
mod observation_subscription_rules_client;
mod external_event_read_policy_client;
mod external_event_diagnostic_policy_client;
mod replay_identity_client;
mod command_status_rules_client;
mod queued_cancellation_read_rules_client;
mod receipt_rules_client;
