//! Hosted provider adapter helpers.

pub mod nonexecuting;

pub mod acp_correlation;
mod acp_choice_refusal;
pub mod acp_handshake_rules;
pub mod acp_loaded_choices_rules;
pub mod acp_settings_rules;
pub mod acp_credit_diagnostic;
pub mod acp_credit_diagnostic_policy;
pub mod acp_credit_failure;
pub mod acp_session_identity;
pub mod adapter_runtime_identity;
pub mod inspection_timing;
pub(super) mod inspection_timing_policy;
pub mod credit_error_json;
pub mod managed_context;
pub mod retained_metadata_receipt;

pub mod guarded_close_telemetry;
pub mod guarded_mutation_policy;

#[path = "adapter_credential.rs"]
pub mod credential_rotation;
pub mod credential_rotation_policy;

pub mod memory_preparation;

pub mod runtime_routing_backend_ingress;
pub mod acp_ownership;
pub(super) mod acp_ownership_policy;
#[path = "adapter_attachment.rs"]
pub mod attachment_upload;
pub mod attachment_upload_policy;
pub mod tool_confirmation;
pub mod tool_confirmation_policy;

pub mod exchange_policy;
#[path = "adapter_exchange.rs"]
pub mod hosted_exchange;


pub mod agent_resource_policy;
#[path = "adapter_agent_resources.rs"]
pub mod prepared_agent_resources;

#[path = "adapter_runtime_status.rs"]
pub mod hosted_runtime_status;
pub mod runtime_status_policy;

#[path = "adapter_context.rs"]
pub mod hosted_context;
pub mod hydration_policy;

pub mod context_policy;

#[path = "home.rs"]
pub mod hosted_home;
pub mod home_mount_policy;

#[path = "adapter_provider_tools.rs"]
pub mod hosted_provider_tools;
pub mod provider_tool_policy;

pub mod hosted_provider_relay;
pub mod provider_relay_policy;

#[path = "provider_tools.rs"]
pub mod hosted_provider_binding;
pub mod provider_binding_policy;

#[path = "reply.rs"]
pub mod hosted_reply;
pub mod reply_policy;

pub mod runtime_decode;
pub mod runtime_decode_policy;

pub mod acp_observations;
pub mod observation_policy;
pub mod observation_retention;

pub mod sign_in_policy;
pub mod sign_in_retention;

#[path = "acp_handshake_errors.rs"]
pub mod hosted_handshake_errors;

pub mod acp_ingress_components;
pub mod acp_provider_failure;
pub mod acp_provider_failure_policy;

pub mod open_notice;
pub mod provider_capacity_policy;
pub mod provider_capacity_proof;
pub mod provider_history;
pub mod provider_history_policy;
pub mod acp_write;
pub mod acp_write_policy;
pub mod acp_open_reply_loss;
pub mod acp_settings_support;
pub mod acp_declaration;
pub mod provider_identity;
pub mod provider_identity_policy;

pub mod sandbox_owner;
pub mod sandbox_owner_policy;

pub mod provider_address_policy;

pub mod capacity_recovery;

pub mod provider_attachment_scan;

pub mod provider_endpoint;
pub mod provider_endpoint_policy;

pub mod hosted_control_transport;

pub mod provider_http;
pub mod provider_http_policy;

pub mod native_http_lane;
#[path = "native_http_pool/telemetry.rs"]
pub mod native_http_telemetry;
pub mod native_http_telemetry_policy;

pub mod attachment_order_policy;

pub mod provider_attachment_order;

pub mod link_registration_policy;

pub mod provider_link_registration;

pub mod attachment_discovery_policy;

pub mod provider_discovery;

pub mod provider_open_policy;

pub mod provider_open;

pub mod provider_desktop;
pub mod provider_desktop_control;
pub mod provider_desktop_io;
pub mod provider_desktop_policy;
#[path = "provider_transport_impl/desktop_connection.rs"]
pub mod desktop_socket;

pub mod provider_backend;
pub mod provider_backend_policy;
pub mod provider_binding;
pub mod provider_control;

pub mod provider_ownership_retry_policy;

pub mod provider_receiver_selection_policy;

pub mod provider_ownership_recovery_policy;

pub mod native_session_admission_policy;

#[path = "native_transport/witness_policy.rs"]
pub mod native_caller_witness_policy;
#[path = "native_transport/caller_witness.rs"]
pub mod native_caller_witness;
#[path = "native_transport.rs"]
pub mod native_http_observation;
#[path = "native_transport/observation_policy.rs"]
pub mod native_http_observation_policy;
pub mod native_status;
mod native_status_policy;
#[path = "native_transport/ephemeral.rs"]
pub mod native_http_exchange;
#[path = "native_transport/ephemeral_policy.rs"]
mod ephemeral_policy;

#[path = "provider_link_policy.rs"]
pub mod hosted_link_policy;
#[path = "provider_transport.rs"]
pub mod hosted_conversation_transport;
#[path = "provider_transport_impl.rs"]
pub mod hosted_transport_policy;

pub mod stale_turn_transport_policy;

pub mod context_goal_policy;
pub mod retained_json_policy;
pub mod managed_context_policy;
pub mod context_goal;

pub mod permission_retention_policy;

pub mod output_json_budget_policy;
pub mod output_json_budget;
pub mod output_json_budget_boundary;

pub mod acp_shared_policy;
pub mod acp_shared;

pub mod acp_mutex_policy;
pub mod acp_mutex;

pub mod adapter;

pub mod adapter_filesystem;

pub mod adapter_access;

pub mod adapter_workspace;

pub mod adapter_install;

pub mod adapter_agent;

pub mod adapter_runtime;

pub mod adapter_runtime_transition;

pub mod adapter_finality;

pub mod adapter_nonexecuting;

pub mod adapter_sandbox;

pub mod adapter_retained_policy;
pub mod startup_timing;
pub mod startup_timing_policy;

pub mod deployment;
pub mod deployment_policy;

mod adapter_backend_macros;
mod backend;
pub mod deployment_request;
mod retained_startup_policy;
mod retained_startup_policy_native;
mod retained_startup_policy_routing;
mod runtime_routing_backend;
mod runtime_routing_provider;
mod runtime_routing_selection;
pub mod control_correlation;
pub mod backend_policy;
pub mod control_correlation_policy;
pub mod install_request_framing;
pub mod deployment_route_policy;
pub mod retained_deployment_policy;
pub mod deployment_metadata_policy;
pub mod provider_fingerprint_framing;
pub mod runtime_route_policy;
pub mod update_capture_policy;
mod update_relay;

pub mod tool_binding_policy;
mod access_tools;
mod channel_tools;
#[cfg(any(test, feature = "test-support"))]
mod test_support;
pub mod memory_authority_policy;
pub mod acp_evidence;

pub mod acp_open_completion;

pub mod acp_recovery;

pub mod acp_open_channel;

pub mod acp_output_memory;

pub mod acp;

pub mod acp_settings;

pub mod acp_reader;

pub mod acp_calls;

pub mod acp_retained_resume;

pub mod acp_settings_admitted;

pub mod acp_open;

pub mod acp_handshake;

pub mod acp_permission;

pub mod acp_turn;

pub mod acp_output;

pub mod permission_state;

pub mod acp_watch;
pub mod acp_watch_policy;

pub mod subscriptions;
pub mod subscription_policy;

pub mod subscriptions_binding;
pub mod subscriptions_reply;

pub mod acp_ingress_split;
pub mod acp_split_policy;

pub mod acp_context_refresh_mode;

pub mod acp_ingress_socket;
pub mod acp_socket_policy;

pub mod acp_ingress_identity;
pub mod acp_identity_policy;

pub mod acp_ingress_typed;
pub mod acp_typed_policy;

pub mod acp_inbound;
pub mod acp_inbound_policy;

pub mod acp_ingress;
pub mod acp_ingress_policy;

pub mod retained_json;

pub mod acp_context_refresh;

pub mod deployment_bridge;
pub mod deployment_adoption_policy;
pub mod deployment_request_binding;
pub mod home_mount_bridge;
pub use deployment_bridge::HostedDeployment;
pub(crate) use deployment_bridge::{image_sha256, provider_request_fingerprint, provider_request_identity, scoped_model_base_url, validate_runtime_image};
pub(crate) use deployment_request_binding::{RetainedPredecessor, JOURNAL_RECOVERY};
pub use deployment_request_binding::RetainedStartupPolicyRequest;

pub mod runtime_recovery_command;
pub use runtime_recovery_command::RuntimeRecoveryCommand;
pub mod acp_mutex_binding;
pub mod acp_shared_binding;
pub mod acp_watch_binding;
pub mod permission_state_binding;


pub mod live;

pub(crate) use live::{
    AgentSandboxBackend, HostedAdapter, HostedAgentOpenSettings, HostedAgentRuntime, HostedBackend,
    HostedControlTransport, NativeRuntimeHydration, NativeStatusInspection, ProviderHostedBackend,
    ProviderHostedControlTransport, RuntimeBackends, RuntimeRoutingStore, CapacityRecoveryNativeTransport,
    HostedMutation, HostedMutationReceipt, HostedRetainedStartupPolicy,
};
#[cfg(any(test, feature = "test-support"))]
pub(crate) use live::{InMemoryHostedBackend, InMemoryRuntimeSnapshot};
