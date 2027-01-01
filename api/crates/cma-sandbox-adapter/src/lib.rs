//! Provider-specific policy for the control plane's native sandbox adapter.

#![cfg_attr(verus_keep_ghost, feature(proc_macro_hygiene))]

pub mod acp_correlation_plan;
pub mod acp_credit_evidence;
pub mod acp_session_validation;
pub mod archive_source;
pub mod permanent_custody;

pub use archive_source::attributes::read as read_archive_attributes;
pub use archive_source::socket::restore as restore_archive_socket;
pub use archive_source::socket_policy as archive_socket_policy;
pub use agent_sandbox::connection;
pub use agent_sandbox::{idle_bootstrap, idle_bootstrap_policy};
pub use agent_sandbox::{receiver_incarnation, receiver_incarnation_policy};
pub use agent_sandbox::pool::{native_home_recovery as native_vct_recovery, native_vct_recovery_policy};
pub use agent_sandbox::pool::{home_recovery_policy, recovery as native_claim_home_recovery};
pub use agent_sandbox::pool::{
    claim_inventory as native_claim_inventory, claim_inventory_policy,
};
mod agent_sandbox;
#[path = "ingress_budget/source_erasure.rs"]
mod ingress_source_erasure;
pub use agent_sandbox::pool::{native_home_store, native_home_store_policy};
pub use agent_sandbox::{allocation_dispatch as native_allocation_dispatch, allocation_dispatch_policy};
mod hosted;
pub mod hosted_identity_policy;
mod codex;
pub use codex::{config as codex_config, config_policy as codex_config_policy};
mod create;
pub mod kube_request_fields;
pub mod kube_requests;
mod provider {
    pub mod client;
    pub mod client_policy;
    pub mod response_policy;
    pub mod runtime_dispatch_policy;
    pub mod home_snapshot_identity;
    pub mod home_snapshots;
    pub mod home_snapshot_capture_progress;
    pub mod home_snapshot_identity_policy;
    pub mod home_volume_identity;
    pub mod home_volume_identity_policy;
    pub mod home_volume_store_policy;
    pub mod home_volumes;
    pub mod home_snapshot_view_identity;
    pub mod home_snapshot_views;
    pub mod home_view_lifecycle_policy;
    pub mod home_snapshot_view_policy;
    pub mod home_snapshot_jobs;
    pub mod home_export_job_release_policy;
    pub mod home_snapshot_job_cleanup;
    pub mod home_export_observation_policy;
    pub mod home_export_transfer_policy;
    pub mod home_snapshot_job_transfer;
    pub mod home_export_job_shape;
    pub mod home_export_phase;
    pub mod home_export_pod_identity;
    mod home_export_pod_projection;
    pub mod home_snapshot_job_identity;
    pub mod home_creation_policy;
    pub mod home_delete_policy;
    pub mod home_finality_receipts;
    pub mod home_export_job_name;
    pub mod home_inventory;
    pub mod home_inventory_policy;
    pub mod home_native_recovery;
    pub mod home_native_recovery_policy;
    pub mod home_original_claim;
    pub mod home_snapshot_job_manifest;
    pub mod metadata;
    pub mod model;
    pub mod model_policy;
    pub mod volume_policy;
    pub mod volumes;
}
pub use provider::{
    client as provider_client, client_policy as provider_client_policy,
    response_policy as provider_response_policy,
    runtime_dispatch_policy,
    home_snapshot_identity, home_snapshot_identity_policy,
    home_snapshots, home_snapshot_capture_progress,
    home_snapshot_view_identity, home_snapshot_view_policy, home_volume_identity,
    home_volume_identity_policy, home_volume_store_policy, home_volumes,
    home_snapshot_views, home_view_lifecycle_policy,
    home_snapshot_jobs, home_export_observation_policy,
    home_export_job_release_policy, home_snapshot_job_cleanup,
    home_snapshot_job_transfer, home_export_transfer_policy,
    home_export_job_shape, home_export_phase, home_export_pod_identity, home_snapshot_job_identity,
    home_creation_policy, home_delete_policy, home_finality_receipts, home_original_claim,
    home_export_job_name, home_snapshot_job_manifest as home_snapshot_job_spec,
    home_inventory, home_inventory_policy,
    home_native_recovery, home_native_recovery_policy,
    metadata as provider_metadata, volume_policy as provider_volume_policy,
    model as provider_model, model_policy as provider_model_policy,
    volumes as provider_volumes,
};
pub mod receiver_renewal;
mod retry;
mod scheduling;

pub use agent_sandbox::{model_pod_binding, pod_binding_policy};
pub use agent_sandbox::{capacity, capacity_config_rules, capacity_model};
pub use agent_sandbox::{create_outcome, native_connection_retry, pods, readiness_observation};
pub use agent_sandbox::pool::{
    model_verify as pool_model_verify, model_verify_policy as pool_model_verify_policy,
    quantity as pool_quantity, retiring_pod, retiring_pod_policy,
};
pub use agent_sandbox::{termination, termination_policy};
pub use agent_sandbox::pool::{
    association as pool_association, metric_controller, metric_controller_policy, v2_trace,
    NATIVE_HOME_ANNOTATION, OWNER_LABEL,
};
pub use agent_sandbox::{
    observation, observation_policy, provision_timing, resume_timing, target_startup,
    target_startup_policy,
};
pub use codex::recovery_refusal_code;
pub use hosted::{
    acp_correlation, acp_credit_diagnostic, acp_credit_diagnostic_policy, acp_credit_failure,
    acp_session_identity,
    adapter_runtime_identity,
};
pub use create::{
    allocation_create_action, create_disposition, AllocationCreateAction, CreateDisposition,
    CreateEvidence, CreatePolicy,
};
pub use hosted::inspection_timing;
pub use hosted::credit_error_json;
pub use retry::{native_pool_write, NATIVE_POOL_API_VERSION};
pub use scheduling::classes as scheduling_classes;

#[cfg(verus_keep_ghost)]
include!("lib_spec.rs");

pub use hosted::managed_context::{receipt as managed_context_receipt, receipt_policy as managed_context_receipt_policy};

pub use codex::{
    home as codex_home, home_identity as codex_home_identity, home_plan as codex_home_plan,
    prepared_paths as codex_prepared_paths,
};

pub use codex::adapter::prepared_adoption::checked_prepared_adoption;
pub use codex::prepared_adoption_policy as codex_prepared_adoption_policy;
pub use codex::{filesystem as codex_filesystem, filesystem_policy as codex_filesystem_policy};
pub use codex::{hosted_runtime as codex_hosted_runtime, hosted_runtime_policy as codex_hosted_runtime_policy};
pub use codex::provider as codex_provider;
pub use codex::{history_policy as codex_history_policy, recovery as codex_recovery, recovery_policy as codex_recovery_policy};
pub use agent_sandbox::{runtime_exec, runtime_exec_policy};
pub use agent_sandbox::{resume_affinity, resume_affinity_policy};
pub use agent_sandbox::{resume_placement, resume_placement_policy};
pub use agent_sandbox::{runtime_stream, runtime_stream_policy};
pub use agent_sandbox::{runtime_stream_receiver, runtime_stream_receiver_policy};
pub use agent_sandbox::{metric_candidates, metric_observation, metric_policy};
pub use agent_sandbox::{relay_readiness_retry, relay_readiness_retry_policy};
pub use agent_sandbox::pool::{pod_policy as native_pool_pod_policy, pod_policy_rules as native_pool_pod_policy_rules};

pub use hosted::retained_metadata_receipt;

pub use hosted::{guarded_close_telemetry, guarded_mutation_policy};

pub use hosted::{credential_rotation, credential_rotation_policy};
pub use hosted::{attachment_upload, attachment_upload_policy};
pub use agent_sandbox::pool::{native_home_snapshot_policy, native_home_snapshot_validation, native_home_snapshots};

pub use hosted::memory_preparation;
pub use hosted::runtime_routing_backend_ingress;
pub use hosted::acp_ownership;
pub use hosted::{tool_confirmation, tool_confirmation_policy};

pub use hosted::{exchange_policy, hosted_exchange};

pub use hosted::{agent_resource_policy, prepared_agent_resources};

pub use hosted::{hosted_runtime_status, runtime_status_policy};

pub use hosted::{hosted_context, hydration_policy};

pub use hosted::context_policy;

pub use hosted::{home_mount_policy, hosted_home};

pub use hosted::{hosted_provider_tools, provider_tool_policy};

pub use hosted::{hosted_provider_relay, provider_relay_policy};

pub use hosted::{hosted_provider_binding, provider_binding_policy};

pub use hosted::{hosted_reply, reply_policy as hosted_reply_policy};

pub use hosted::{runtime_decode, runtime_decode_policy};
pub use hosted::nonexecuting as nonexecuting_evidence;

pub use hosted::{acp_observations as hosted_observations,
    observation_policy as hosted_observation_policy,
    observation_retention as hosted_observation_retention};

pub use hosted::{sign_in_policy as hosted_sign_in_policy, sign_in_retention as hosted_sign_in};

pub mod acp_handshake_settings;
pub use hosted::hosted_handshake_errors;
pub use hosted::acp_ingress_components as hosted_acp_ingress_components;
pub mod acp_provider_status;
pub use hosted::{acp_provider_failure, acp_provider_failure_policy};

pub use hosted::open_notice as hosted_open_notice;
pub use hosted::{provider_capacity_policy, provider_capacity_proof};
pub use hosted::{provider_history as hosted_provider_history, provider_history_policy};
pub use hosted::{acp_write as hosted_acp_write, acp_write_policy as hosted_acp_write_policy};
pub use hosted::acp_open_reply_loss as hosted_acp_open_reply_loss;
pub use hosted::acp_settings_support as hosted_acp_settings_support;
pub use hosted::acp_declaration as hosted_acp_declaration;
pub use hosted::provider_identity as hosted_provider_identity;
pub use hosted::provider_identity_policy as hosted_provider_identity_policy;

pub use agent_sandbox::pool::runtime_upgrade_policy as native_runtime_upgrade_policy;
pub use agent_sandbox::pool::claim_admission as pool_claim_admission;
pub use agent_sandbox::pool::{
    model_records as pool_model_records, model_records_policy as pool_model_records_policy,
};
pub use agent_sandbox::pool::{management_status, management_status_policy};
pub use agent_sandbox::pool::{management_inventory, management_inventory_policy};
pub use agent_sandbox::pool::management_selection;
pub use agent_sandbox::pool::{management_definition, management_observation};
pub use agent_sandbox::pool::{management_seed, management_target, management_target_policy};
pub use agent_sandbox::pool::management_plan_policy;

mod sandbox_metrics;
pub use sandbox_metrics::{monitoring_transport, monitoring_transport_policy};

pub use agent_sandbox::{suspend_handoff, suspend_handoff_policy, suspension_patch, suspension_policy, suspension_wait};

pub use agent_sandbox::{watch_ready, watch_ready_policy, watch_timing, watch_timing_policy};

pub use agent_sandbox::{claim_guard as claim_readiness, claim_readiness_policy};

pub use agent_sandbox::pool::{claim_guard as pool_claim_guard, pool_claim_guard_policy};

pub use agent_sandbox::{startup_termination, startup_termination_policy};
pub use agent_sandbox::{startup_breaker, startup_breaker_policy};

pub use agent_sandbox::{nonexecuting, nonexecuting_policy};

pub use agent_sandbox::pool::{native_proof as native_home_proof, native_proof_policy};
pub use agent_sandbox::{native_runtime_proof, runtime_proof_policy, runtime_recovery, runtime_recovery_policy};
pub use agent_sandbox::native_file_read_policy;
pub use agent_sandbox::{allocation_rollback as native_allocation_rollback, allocation_rollback_policy};
pub use agent_sandbox::pool::{cleanup_inventory as native_cleanup_inventory, cleanup_inventory_policy};
pub use agent_sandbox::native_context_policy;
pub use agent_sandbox::{retirement, retirement_policy};

pub use agent_sandbox::{assignment, assignment_policy, native_assignment, native_assignment_policy};

pub use agent_sandbox::pool::{reflector_cache, reflector_cache_policy};
pub use agent_sandbox::pool::{reflector_watch, reflector_watch_policy};
pub use agent_sandbox::pool::discovery_policy;
pub use agent_sandbox::pool::home_origin_policy as native_home_origin_policy;
pub use agent_sandbox::pool::{legacy_home, legacy_home_policy};
pub use agent_sandbox::pool::{runtime_admission as native_pool_runtime_admission, runtime_admission_policy as native_pool_runtime_admission_policy};
pub use agent_sandbox::pool::{native_home_adoption, native_home_adoption_policy, native_pvc, native_pvc_policy};
pub use agent_sandbox::pool::{claims as native_claims, claims_policy as native_claims_policy, reconciliation_policy};

pub use agent_sandbox::{funding, funding_policy};
pub use agent_sandbox::{sandbox_model, sandbox_model_policy};

pub use agent_sandbox::pool::{static_network_policy as native_static_network_policy, static_network_policy_rules};
pub use agent_sandbox::pool::{home_annotation_patch as native_home_annotation_patch, home_annotation_patch_policy};
pub use agent_sandbox::pool::{home_annotation_watch as native_home_annotation_watch, home_annotation_watch_policy};

pub use agent_sandbox::{lifecycle, lifecycle_policy};
pub use agent_sandbox::pool::{runtime_rendering as native_runtime_rendering, runtime_rendering_policy as native_runtime_rendering_policy};
#[cfg(feature = "test-support")]
pub use agent_sandbox::pool::retained_runtime_fixture as native_runtime_fixture;
pub use agent_sandbox::pool::{v2_claim_ownership, v2_claim_ownership_policy};
pub use agent_sandbox::pool::{cleanup_pod_metadata as native_cleanup_pod_metadata, cleanup_pod_metadata_policy};
pub use agent_sandbox::pool::{cleanup as native_pool_cleanup, cleanup_policy as native_pool_cleanup_policy};
pub use agent_sandbox::pool::{create_rollback as native_claim_rollback, create_rollback_policy as native_claim_rollback_policy};
pub use agent_sandbox::pool::{home_inventory as native_home_inventory, home_inventory_policy as native_home_inventory_policy};

pub use agent_sandbox::pool::{sandbox_census as native_sandbox_census, sandbox_census_policy};

pub use agent_sandbox::pool::{v2_cleanup as native_v2_cleanup, v2_cleanup_policy};

pub use agent_sandbox::pool::reconciliation as native_reconciliation;
