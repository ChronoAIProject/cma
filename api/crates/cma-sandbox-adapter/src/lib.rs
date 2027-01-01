//! Provider-specific policy for the control plane's native sandbox adapter.

#![cfg_attr(verus_keep_ghost, feature(proc_macro_hygiene))]

pub mod create_allocation;
pub mod create_allocation_rules;
pub mod acp_correlation_plan;
pub mod acp_credit_evidence;
pub mod acp_session_validation;
pub mod archive_source;
pub mod adapter_error;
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
pub use agent_sandbox::native;
#[path = "agent_sandbox/pool/spec_admission.rs"]
pub mod native_pool_spec_admission;
pub use agent_sandbox::pool::{native_home_store, native_home_store_policy};
pub use agent_sandbox::{allocation_dispatch as native_allocation_dispatch, allocation_dispatch_policy};
mod hosted;
pub mod hosted_identity_policy;
mod codex;
pub use codex::{config as codex_config, config_policy as codex_config_policy};
mod create;
pub mod kube_request_fields;
pub mod kube_requests;
mod provider;
#[cfg(any(test, feature = "test-support"))]
#[path = "provider/request_test_support.rs"]
pub mod provider_test_support;
pub use provider::{
    ProviderDeleteTarget, SandboxClient, BatchSandboxReclaimer, dispatch_marker, DISPATCH_LABEL,
    client as provider_client, client_policy as provider_client_policy,
    reclaimer as provider_reclaimer,
    reclaimer_refresh as provider_reclaimer_refresh,
    response_policy as provider_response_policy,
    reclaimer_capture_scope as provider_reclaimer_capture_scope,
    reclaimer_capture_fields as provider_reclaimer_capture_fields,
    reclaimer_delete_failure as provider_reclaimer_delete_failure,
    reclaimer_confirmation as provider_reclaimer_confirmation,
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
pub mod released_runtime;
pub(crate) use cma_sandbox_contract::{prompt_permission, RetainedAgentSettings, RetainedChoiceRestore};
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

pub use hosted::{sandbox_owner, sandbox_owner_policy};

pub use hosted::provider_address_policy as hosted_provider_address_policy;

pub use hosted::capacity_recovery as hosted_capacity_recovery;

pub use hosted::provider_attachment_scan as hosted_provider_attachment_scan;

pub use hosted::{provider_endpoint as hosted_provider_endpoint, provider_endpoint_policy as hosted_provider_endpoint_policy};

pub use hosted::hosted_control_transport as hosted_control_values;
pub use hosted_control_values::{attachment_ready as hosted_attachment_ready,
    attachment_ready_policy as hosted_attachment_ready_policy};

pub use hosted::{provider_http as hosted_provider_http, provider_http_policy as hosted_provider_http_policy};

pub use hosted::{native_http_lane as hosted_native_http_lane, native_http_telemetry as hosted_native_http_telemetry,
    native_http_telemetry_policy as hosted_native_http_telemetry_policy};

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

pub use hosted::attachment_order_policy as hosted_attachment_order_policy;

pub use hosted::provider_attachment_order as hosted_attachment_order;

pub use hosted::link_registration_policy as hosted_link_registration_policy;

pub use hosted::provider_link_registration as hosted_link_registration;

pub use hosted::attachment_discovery_policy as hosted_attachment_discovery_policy;

pub use hosted::provider_discovery as hosted_provider_discovery;

pub use hosted::provider_open_policy as hosted_provider_open_policy;

pub use hosted::provider_open as hosted_provider_open;

pub use hosted::{provider_desktop as hosted_provider_desktop, provider_desktop_control as hosted_provider_desktop_control, provider_desktop_io as hosted_provider_desktop_io, provider_desktop_policy as hosted_provider_desktop_policy};
pub use hosted::desktop_socket;

pub use hosted::{provider_backend as hosted_provider_backend, provider_backend_policy as hosted_provider_backend_policy, provider_binding as hosted_provider_binding_state, provider_control as hosted_provider_control};

pub use hosted::provider_ownership_retry_policy as hosted_provider_ownership_retry_policy;

pub use hosted::provider_receiver_selection_policy as hosted_provider_receiver_selection_policy;

pub use hosted::provider_ownership_recovery_policy as hosted_provider_ownership_recovery_policy;

pub use hosted::native_session_admission_policy as hosted_native_session_admission_policy;
pub use hosted::{native_caller_witness, native_caller_witness_policy};
pub use hosted::{native_http_observation, native_http_observation_policy};
pub use hosted::native_status;
pub use hosted::native_http_exchange;
pub use hosted::hosted_conversation_transport;
pub use hosted::{hosted_link_policy, hosted_transport_policy};

#[cfg(any(test, feature = "test-support"))]
#[path = "hosted/provider_transport_test_support.rs"]
pub mod provider_transport_test_support;

pub use hosted::stale_turn_transport_policy as hosted_stale_turn_transport_policy;

pub use hosted::context_goal_policy as hosted_context_goal_policy;
pub use hosted::retained_json_policy as hosted_retained_json_policy;
pub use hosted::managed_context_policy as hosted_managed_context_policy;
pub use hosted::context_goal as hosted_context_goal;

pub use hosted::permission_retention_policy as hosted_permission_retention_policy;

pub use hosted::output_json_budget_boundary as hosted_output_json_budget_boundary;
pub use hosted::{output_json_budget as hosted_output_json_budget, output_json_budget_policy as hosted_output_json_budget_policy};

pub use hosted::{acp_shared as hosted_acp_shared, acp_shared_policy as hosted_acp_shared_policy};

pub use hosted::{acp_mutex as hosted_acp_mutex, acp_mutex_policy as hosted_acp_mutex_policy};

pub use hosted::adapter as hosted_adapter;

pub use hosted::adapter_filesystem as hosted_files;

pub use hosted::adapter_access as hosted_access;

pub use hosted::adapter_workspace as hosted_workspace;

pub use hosted::adapter_install as hosted_install;

pub use hosted::adapter_agent as hosted_agent_methods;

pub use hosted::adapter_runtime as hosted_inventory;

pub use hosted::adapter_runtime_transition as hosted_transition;

pub use hosted::adapter_finality as hosted_finality;

pub use hosted::adapter_nonexecuting as hosted_suspension;

pub use hosted::adapter_sandbox as hosted_sandbox_methods;

pub use hosted::adapter_retained_policy as hosted_retained_admission;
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
pub use hosted::{startup_timing, startup_timing_policy};

pub use hosted::deployment as hosted_deployment;
pub use hosted::deployment_policy;
pub use hosted::control_correlation as hosted_control_correlation;
pub use hosted::backend_policy as hosted_backend_policy;

pub use hosted::deployment_request as hosted_deployment_request;
pub use hosted::control_correlation_policy as hosted_control_correlation_policy;
pub use hosted::install_request_framing;
pub use hosted::deployment_route_policy;
pub use hosted::retained_deployment_policy;
pub use hosted::deployment_metadata_policy;
pub use hosted::provider_fingerprint_framing;
pub use hosted::runtime_route_policy;
pub use hosted::update_capture_policy::hosted_capture_offer;
pub use hosted::update_capture_policy;
pub use hosted::tool_binding_policy;
pub use hosted::memory_authority_policy;
pub use hosted::acp_evidence;

pub use hosted::acp_open_completion;

pub use hosted::acp_recovery;

pub use hosted::acp_open_channel;

pub use hosted::acp_output_memory;

pub use hosted::acp;

pub use hosted::acp_settings;

pub use hosted::acp_reader;

pub use hosted::acp_calls;

pub use hosted::acp_retained_resume;

pub use hosted::acp_settings_admitted;

pub use hosted::acp_open;

pub use hosted::acp_handshake;
pub use hosted::{acp_handshake_rules, acp_loaded_choices_rules, acp_settings_rules};

pub use hosted::acp_permission;

pub use hosted::acp_turn;

pub use hosted::acp_output;

pub use hosted::permission_state as hosted_permission_state;

pub use hosted::{acp_watch as hosted_acp_watch, acp_watch_policy as hosted_acp_watch_policy};

pub use hosted::{subscriptions as hosted_subscription_owner, subscription_policy as hosted_subscription_policy};

pub use hosted::{subscriptions_binding as hosted_subscription_binding, subscriptions_reply as hosted_subscription_reply};

pub use hosted::{acp_ingress_split as hosted_acp_split, acp_split_policy as hosted_acp_split_policy};

pub use hosted::acp_context_refresh_mode as hosted_context_refresh_mode;

pub use hosted::{acp_ingress_socket as hosted_acp_socket, acp_socket_policy as hosted_acp_socket_policy};

pub use hosted::{acp_ingress_identity as hosted_acp_identity, acp_identity_policy as hosted_acp_identity_policy};

pub use hosted::{acp_ingress_typed as hosted_acp_typed, acp_typed_policy as hosted_acp_typed_policy};

pub use hosted::{acp_inbound as hosted_acp_inbound, acp_inbound_policy as hosted_acp_inbound_policy};

pub use hosted::{acp_ingress as hosted_acp_ingress, acp_ingress_policy as hosted_acp_ingress_policy};

pub use hosted::retained_json as hosted_retained_json;

pub use hosted::acp_context_refresh as hosted_acp_context_refresh;
pub use hosted::managed_context::{
    Binding as ManagedContextBinding, GuidanceRefusal, replace_managed_prefix,
    binding as managed_context_binding,
    guidance_admission as managed_context_guidance,
    instructions_admission as managed_context_instructions,
    receipt_admission as managed_context_status,
    transport as managed_context_transport,
    transport_admission as managed_context_admitted_transport,
    transport_goal as managed_context_goal,
    transport_goal_admission as managed_context_admitted_goal,
};

pub use hosted::managed_context::relocation_policy as managed_context_relocation_policy;

mod home_snapshot_export;
pub use home_snapshot_export::conversations::{snapshot_conversation_set_allowed, snapshot_identity_is_fresh};
pub use home_snapshot_export::order::snapshot_agent_before;
pub use home_snapshot_export::validation::{snapshot_export_capture, snapshot_export_clock, snapshot_export_count_valid, snapshot_export_agent_valid};

mod home_volume;
mod home_finality;
mod home_snapshot;
mod home_snapshot_job;
mod home_snapshot_view;
mod home_volume_router;
pub use home_volume::{HomePreparation, HomeVolumeAttachment, HomeVolumeMode, HomeVolumePolicy, HomeVolumeReceipt, HomeVolumeRequest, HomeVolumeScope, HomeVolumeStore, NativeHomeFinality};
pub use home_finality::{HomeCleanupScope, HomeDeleteReceipt, HomeFinalityReceipt, HomeProvisionReceipt};
pub use home_snapshot::{HomeSnapshotInventoryEntry, HomeSnapshotObservation, HomeSnapshotReceipt, HomeSnapshotRequest, HomeSnapshotStore};
pub use home_snapshot_job::{HomeSnapshotExportJobInventoryEntry, HomeSnapshotExportJobObservation, HomeSnapshotExportJobPhase, HomeSnapshotExportJobReceipt, HomeSnapshotExportJobRequest, HomeSnapshotExportJobStore};
pub use home_snapshot_view::{HomeSnapshotViewInventoryEntry, HomeSnapshotViewObservation, HomeSnapshotViewReceipt, HomeSnapshotViewStore};
pub use home_volume_router::RoutedHomeVolumes;
pub use provider::PersistentHomeVolumes;

// Bind one concrete Home port to the same native request identity used by the provider.
mod native_home_types;


type NativePoolClaimRequest = pool_model_records::NativePoolClaimRequest<pool_model_records::NativePoolSpec, cma_runtime_wire::agent_sandbox::network_policy::NativeTemplateNetworkPolicy>;
pub type HomeSnapshotExportRequest = cma_runtime_wire::home_snapshot_export::HomeSnapshotExportRequest<NativePoolClaimRequest>;
pub use cma_runtime_wire::home_snapshot_export::{HomeSnapshotConversationIdentity, HomeSnapshotExportConversation, HomeSnapshotExportReceipt, MAX_SNAPSHOT_EXPORT_CONVERSATIONS};
use cma_runtime_wire::provider_finality::provider_request_digest;
pub use cma_runtime_wire::runtime::{RuntimeHandle, RuntimeImage};
pub use cma_sandbox_contract::released_runtime::{released_image, ReleasedRuntime};
pub type SandboxSpec = cma_sandbox_contract::runtime::SandboxSpec<HomeVolumeAttachment>;
pub type RuntimeProvisionRequest = cma_sandbox_contract::runtime::RuntimeProvisionRequest<HomeVolumeAttachment, ReleasedRuntime>;
pub type RuntimeAdoptionRequest = cma_sandbox_contract::runtime::RuntimeAdoptionRequest<RuntimeHandle, HomeVolumeAttachment>;

use cma_sandbox_contract::{error::{AdapterError, Result}, inventory_cursor::{self, InventoryCursor}};

pub mod home_port_rules;

pub use hosted::{deployment_adoption_policy, deployment_bridge, deployment_request_binding, home_mount_bridge, HostedDeployment};

pub(crate) use cma_sandbox_contract::owner_protocol;

pub use hosted::runtime_recovery_command;
pub use hosted::{acp_mutex_binding, acp_shared_binding, acp_watch_binding, permission_state_binding};

pub(crate) use cma_sandbox_contract::{desktop_ownership, DesktopConnection, DesktopConnectionHandle, DesktopFrame};
pub(crate) use cma_sandbox_contract::desktop_ownership::{DesktopOwnership, DesktopOwnershipChallenge, DesktopOwnershipControl};

pub mod agent_capacity_recovery;
pub mod stale_turn;
pub(crate) use cma_sandbox_contract::{browser::BrowserAdapter, owner_control};


// Canonical lower records used by the concrete Hosted and Codex roots.
pub use hosted::live as hosted_live;
pub use codex::live as codex_live;
pub(crate) use cma_runtime_wire::{
    agent::{
        AgentCloseRequest, AgentHomePlan, AgentHomeRemoveRequest, AgentHomeRequest, AgentLaunch,
        AgentOpenRequest, AgentSkill, AgentSlot, ConversationSnapshot, HomeFile, HomeSymlink,
        PermissionLevel, ReasoningEffort, RuntimeOptions, SkillArchive, ThinkingEffort,
    },
    agent_attachment::{
        AgentAttachmentReceipt, AgentAttachmentRequest, AgentAttachmentUpload,
        AGENT_ATTACHMENT_DIRECTORY, MAX_AGENT_ATTACHMENT_BYTES,
    },
    agent_filesystem::{
        valid_identity as valid_agent_filesystem_identity, valid_path as valid_agent_file_path,
        AgentFileDeleteReceipt, AgentFileDeleteRequest, AgentFileEntry, AgentFileKind,
        AgentFileListReceipt, AgentFileListRequest, AgentFileReadReceipt, AgentFileReadRequest,
        AgentFileRenameReceipt, AgentFileRenameRequest, AgentFileWriteReceipt, AgentFileWriteRequest,
        MAX_AGENT_FILE_BYTES, MAX_AGENT_FILE_ENTRIES,
    },
    agent_skill_install::{
        AgentSkillInstallReceipt, AgentSkillInstallRequest, AgentSkillUpgrade,
        AgentSkillUpgradeRefusal, MAX_AGENT_SKILL_UPGRADE_PREPARATION_ATTEMPTS,
    },
    browser::{BrowserFrame, BrowserObservation, BrowserOperation, BrowserReceipt, BrowserRequest, BrowserState},
    browser_control::*,
    capabilities::{AdapterCapabilities, RuntimeContract, RUNTIME_CONTRACT_LABEL},
    checkpoint::{CheckpointReceipt, WriterState},
    conversation::PermissionLocator,
    github_repository_scope::{GithubRepositoryScope, GithubRepositoryScopeNeed},
    prepared_agent_status::{PreparedAgentStatus, PreparedAgentStatusRequest},
    prompt_identity::PromptIdentity,
    runtime::{
        CommandReceipt, GithubCredentialRoute, PlatformServiceRoute, RuntimeCredential,
        DEFAULT_COMMAND_OUTPUT_LIMIT_BYTES, DEFAULT_COMMAND_TIMEOUT_SECONDS, DEFAULT_HOME_DIRECTORY,
        DEFAULT_SUPERVISOR_PROGRAM, DEFAULT_TOTAL_TIMEOUT_SECONDS,
    },
    runtime_ledger_status::{
        RuntimeLedgerCounters, RuntimeLedgerObservation, RuntimeLedgerStatus, RUNTIME_LEDGER_STATUS_MEDIA_TYPE,
    },
    runtime_status::{valid_home_identity, ResourceReading, RuntimeStatus, RuntimeStatusRequest},
    runtime_startup_policy::{RuntimeStartupPolicyObservation, RUNTIME_STARTUP_POLICY_STATUS_MEDIA_TYPE},
    tool_proxy::{ToolProxyRequest, ToolProxyStatus, LOCAL_TOOL_PROXY_URL},
    wire,
    workspace::{
        public_repository_archive_url, SetupReceipt, WorkspaceReceipt, WorkspaceRemoveReceipt,
        WorkspaceRemoveRequest, WorkspaceRequest, WorkspaceSetupRequest, WorkspaceSource,
        WorktreeReceipt, WorktreeRef, WorktreeRemoveReceipt, WorktreeRequest,
    },
};
pub(crate) use cma_runtime_wire::{
    agent_process_identity, runtime_bootstrap, runtime_control_relay, runtime_ledger_status,
};
pub(crate) use cma_sandbox_contract::{
    binding_diagnostics, browser, conversation_channel, conversation_observation,
    file_read_diagnostics, file_receiver_retry, ingress_budget,
    recovery_diagnostics, reopen_diagnostics, resource_execution_control, terminal_observation,
    runtime_output, runtime_output_update, runtime_startup_policy,
    tool_diff, workspace_prepare_observation, workspace_removal,
    agent_provider::ModelConnectionServices,
    conversation::{
        ConversationInput, PermissionDecision, PermissionRequest, TurnEvidence, TurnScopedEvidence,
        reported_tool_exit_code,
    },
    conversation_channel::{
        ConversationChannel, ConversationInputGuard, ConversationInputSender, ConversationSendOutcome,
        ConversationSettingsSupport,
    },
    conversation_observation::{
        ConversationDescriptionInput, ConversationDescriptionSource, ConversationMetadata, ConversationUsage,
    },
    conversation_output::{has_reported_initial_output, reported_tool_call_text, reported_tool_text},
    error::{RuntimeCapacityKind, RuntimeContractMismatch, RuntimeTargetStartupExit, RuntimeStartupFailure, RuntimeStartupFailureClass, RuntimeStartupProbe},
    inspection_admission::{InspectionAdmission, InspectionRelease},
    provider_selection::AgentProvider,
    revive_receiver::PreparedReviveScope,
    runtime::{RuntimeLifecycle, RuntimeTermination, RuntimeTransitionAction, SandboxCapacity},
    runtime_retirement::{RetirementPod, RetirementReceiverProbe, RuntimeAllocationAbsence},
    runtime_startup_policy::{
        RetainedStartupPolicyExpectation, RetainedStartupPolicyPredecessor, RetainedStartupPolicyUpgrade,
    },
    workspace_removal::{
        same_runtime_writer, WorkspaceRemovalObservation, WorkspaceRemovalOutcome,
        WorkspaceRemovalRequest, WorkspaceRemovalSupport, WORKSPACE_REMOVAL_PROTOCOL,
    },
    RuntimeOutputReceipt, RuntimeOutputSource, RuntimeOutputUpdate, ConversationUpdate,
};
pub(crate) type RuntimeObservation = cma_sandbox_contract::runtime::RuntimeObservation<RuntimeHandle>;
pub(crate) type RuntimeTransitionPermit = cma_sandbox_contract::runtime::RuntimeTransitionPermit<RuntimeHandle>;
pub(crate) type RuntimeInspection = cma_sandbox_contract::runtime::RuntimeInspection<RuntimeHandle, RuntimeStatus>;
pub(crate) type RetainedStartupPolicyReadback<'a> =
    cma_sandbox_contract::runtime_startup_policy::RetainedStartupPolicyReadback<'a, RuntimeStatusRequest>;
pub(crate) use cma_sandbox_contract::released_runtime::{
    PinnedReleasedRuntime, ReleasedLaneRevisions, ReleasedRuntimeSource, StaleReleasedRuntime,
};
pub(crate) use cma_sandbox_contract::provider_finality::{
    RuntimeFinalityReceipt, RuntimeProviderIncarnation, RuntimeProvisionReceipt,
};
pub(crate) use agent_client_protocol_schema::v1::{
    AvailableCommand, AvailableCommandsUpdate, ContentBlock, ContentChunk, MessageId,
    PermissionOption, PermissionOptionId, PermissionOptionKind, PromptResponse,
    RequestPermissionRequest, SessionId as ConversationId, SessionUpdate,
    StopReason as TurnStopReason, ToolCall, ToolCallContent, ToolCallId, ToolCallStatus,
    ToolCallUpdate, ToolCallUpdateFields, ToolKind, Usage as TurnUsage, UsageUpdate,
};
pub mod receiver_failure;
pub mod receiver_failure_rules;
mod receiver_settlement;
mod runtime_request_audit;

#[cfg(test)]
#[path = "../../cma-sandbox-contract/src/allocation_probe.rs"]
mod allocation_probe;

mod adapter_types;
pub use adapter_types::ConcreteSandboxAdapterTypes;
pub(crate) use cma_sandbox_contract::adapter::SandboxAdapter;
pub(crate) use cma_sandbox_contract::runtime::RetainedRuntimeAuthority;
pub(crate) use cma_sandbox_contract::runtime_recovery::{
    RecoveryConversation, RuntimeRecovery, RuntimeRecoveryInspection, RuntimeRecoveryInspectionError,
    RuntimeRecoveryQuiescence,
};
pub(crate) type RuntimeRecoveryInspectionRequest =
    cma_sandbox_contract::runtime_recovery::RuntimeRecoveryInspectionRequest<
        RuntimeHandle,
        RuntimeStatusRequest,
    >;
pub(crate) type RuntimeRecoveryQuiescenceRequest =
    cma_sandbox_contract::runtime_recovery::RuntimeRecoveryQuiescenceRequest<
        RuntimeHandle,
        RuntimeStatusRequest,
    >;
pub(crate) type NonexecutingRecoveryVerification =
    cma_sandbox_contract::runtime_recovery::NonexecutingRecoveryVerification<RuntimeAdoptionRequest>;
pub(crate) use cma_sandbox_contract::runtime_retirement::RuntimeRetirement;
pub(crate) use cma_sandbox_contract::runtime_startup_policy::RetainedStartupPolicyControl;

#[cfg(test)]
pub(crate) use cma_runtime_wire::runtime_versions::RUNTIME_CONTRACT_VERSION;
