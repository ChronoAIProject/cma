//! Hosted sandbox implementation shared by agent providers.

mod retained_output_identity;
#[cfg(verus_keep_ghost)]
pub use retained_output_identity::{
    retained_control_approval_matches, retained_control_output_covers, retained_ready_matches,
};
mod acp;
mod acp_choice_refusal;
mod acp_context_refresh;
mod acp_correlation;
mod acp_credit_diagnostic;
mod acp_credit_failure;
mod acp_handshake;
mod acp_handshake_rules;
mod acp_inbound;
mod acp_loaded_choices;
mod acp_observations;
mod acp_open_completion;
mod acp_open_reply_loss;
mod acp_permission;
mod acp_provider_failure;
mod acp_session_identity;
mod acp_settings;
mod acp_turn;
mod adapter;
mod agent_resources {
    pub(super) use super::adapter::worktree_branch_operation;
}
mod agent_sandbox_backend;
mod backend;
mod retained_startup_policy;
pub use retained_startup_policy::HostedRetainedStartupPolicy;
mod capacity_recovery;
pub use capacity_recovery::CapacityRecoveryNativeTransport;
mod channel_tools;
mod checkpoint_store;
mod context_goal;
mod control_correlation;
mod credit_error_json;
mod deployment;
mod deployment_request;
mod home;
#[cfg(test)]
mod home_tests;
mod hosted_control_transport;
#[cfg(test)]
mod indexed_ledger_hold_tests;
mod inspection_timing;
#[cfg(test)]
mod ledger_hold_tests;
mod managed_context;
mod memory;
mod nonexecuting;
mod observation_retention;
mod output_json_budget;
#[cfg(test)]
mod owner_forwarding_tests;
mod permission_state;
mod provider_backend;
mod provider_endpoint;
mod provider_http;
mod provider_tools;
mod provider_transport;
pub(crate) use provider_transport::NativeHttpObservation;
#[cfg(test)]
mod released_selection_tests;
mod reply;
mod retained_json;
mod runtime_decode;
mod sandbox_owner;
mod sign_in_retention;
mod startup_timing;
mod subscriptions;
mod tool_confirmation;
mod update_relay;

pub use acp_open_completion::HostedOpenCompletionProtocol;
pub use acp_open_reply_loss::HostedOpenReplyLoss;
pub use adapter::HostedAdapter;
pub use agent_sandbox_backend::{
    AgentSandboxBackend, NativeRuntimeHydration, NativeStatusInspection, RuntimeBackends,
    RuntimeRoutingStore,
};
pub use backend::{HostedAgentOpenSettings, HostedAgentRuntime, HostedBackend};
pub use channel_tools::{HostedChannelToolBinding, HostedChannelToolSource};
pub use checkpoint_store::{
    CheckpointArchiveDownload, CheckpointArchiveReceipt, CheckpointArchiveStore,
    CheckpointArchiveStoreFactory, CheckpointArchiveUpload, MAX_CHECKPOINT_ARCHIVE_BYTES,
};
pub(crate) use deployment::{
    image_sha256, provider_request_fingerprint, provider_request_identity, scoped_model_base_url,
    validate_runtime_image,
};
pub use deployment::{
    HostedDeployment, MODEL_PROXY_BASE_URL, NYXID_PROXY_BASE_URL, PLACEHOLDER_CREDENTIAL,
    SERVICE_CREDENTIAL_ENVIRONMENT_NAMES,
};
pub(crate) use deployment_request::JOURNAL_RECOVERY;
pub use hosted_control_transport::{
    with_hosted_attachment_identity, with_retained_control_output, HostedAttachmentIdentity,
    HostedControlTransport, HostedMutation, HostedMutationReceipt, RetainedControlCheck, RetainedControlOutput,
};
pub use managed_context::HostedContextRefresh;
pub use memory::{InMemoryHostedBackend, InMemoryRuntimeSnapshot};
pub(crate) use nonexecuting::IdleBootstrapProof;
#[doc(hidden)]
pub use nonexecuting::NonexecutingRuntimeProof;
pub use provider_backend::ProviderHostedBackend;
pub use provider_tools::{
    HostedProviderToolBinding, HostedProviderToolSource, HostedToolOpenReceipt,
};
pub use provider_transport::{
    arm_prepared_revive_confirm, arm_prepared_revive_send, bind_prepared_revive_placement,
    has_prepared_revive_receiver, qualify_prepared_revive_receiver,
    with_pinned_sandbox_owner_renewal, PreparedReviveReceiver,
};

pub use provider_transport::{NativeRuntimeTransport, ProviderHostedControlTransport};
pub use sandbox_owner::{matching_sandbox_owner, with_acknowledged_sandbox_owner};
pub use subscriptions::{HostedSubscriptionCredential, HostedSubscriptionSource};

#[cfg(test)]
#[path = "lifecycle_tests.rs"]
mod tests;

#[cfg(test)]
mod process_ingress_test_support;

#[cfg(test)]
#[path = "provision_tests.rs"]
mod provision_tests;

#[cfg(test)]
#[path = "receipt_tests.rs"]
mod receipt_tests;

#[cfg(test)]
#[path = "cleanup_tests.rs"]
mod cleanup_tests;

#[cfg(test)]
#[path = "recovery_tests.rs"]
mod recovery_tests;

mod access_tools;
pub use access_tools::{
    with_numbered_access_tool_request, HostedAccessToolBinding, HostedAccessToolSource,
    NumberedAccessToolOpen,
};

pub use cma_runtime_wire::hosted::acp_inbound::{
    observed_permission_id, permission_id, permission_locator, valid_call, HostedPermissionLocator,
    PERMISSION_LOCATOR_VERSION,
};

/// Trusted provider-rendered maintenance command; never user-supplied exec.
/// The lifecycle adapter supplies authority for inspection or admitted recovery.
/// Configuration belongs on stdin, not in Kubernetes command arguments.
/// Fields are crate-private to keep command construction inside the adapter.
#[doc(hidden)]
pub struct RuntimeRecoveryCommand {
    pub(crate) program: String,
    pub(crate) args: Vec<String>,
    pub(crate) input: Vec<u8>,
}
