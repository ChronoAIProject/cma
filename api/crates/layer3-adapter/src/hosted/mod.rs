//! Hosted sandbox implementation shared by agent providers.

#[path = "acp_port.rs"]
mod acp;
pub use acp::ingress::conversation_bounds;
#[path = "acp_context_refresh_caller.rs"]
mod acp_context_refresh;
mod acp_correlation {
    #[cfg(test)]
    pub(super) use cma_runtime_wire::hosted::acp_inbound::valid_call;
    pub(super) use cma_sandbox_adapter::acp_correlation::{permission_call, valid_call_with_policy};

    #[cfg(test)]
    mod tests;
}
#[cfg(test)]
mod acp_credit_diagnostic_tests;
#[cfg(test)]
mod acp_credit_failure_tests;
#[path = "acp_port_handshake.rs"]
mod acp_handshake;
#[path = "acp_inbound_caller.rs"]
mod acp_inbound;
#[path = "observation_bridge.rs"]
mod acp_observations;
#[path = "acp_port_open_completion.rs"]
mod acp_open_completion;
#[path = "acp_open_reply_loss_bridge.rs"]
mod acp_open_reply_loss;
#[path = "acp_port_permission.rs"]
mod acp_permission;
#[path = "acp_provider_failure_bridge.rs"]
mod acp_provider_failure;
mod acp_session_identity {
    use crate::ingress_budget::diagnostic::text;
    use crate::AdapterError;
    use cma_sandbox_adapter::acp_session_validation::{self, Refusal};
    use serde_json::Value;

    pub(super) use acp_session_validation::MAX_BYTES;

    pub(super) fn validate(session: &str) -> crate::Result<()> {
        acp_session_validation::validate(session).map_err(rejection)
    }

    pub(super) fn read(result: &Value, bounded: bool) -> crate::Result<String> {
        cma_sandbox_adapter::acp_session_identity::read(result, bounded).map_err(rejection)
    }

    fn rejection(refusal: Refusal) -> AdapterError {
        AdapterError::Rejected(text(refusal.reason()))
    }
}
#[cfg(test)]
mod acp_session_identity_tests;
#[path = "acp_port_settings.rs"]
mod acp_settings;
#[path = "acp_port_turn.rs"]
mod acp_turn;
#[path = "serving.rs"]
mod adapter;
mod agent_resources {
    pub(super) use super::adapter::worktree_branch_operation;
}
#[path = "agent_sandbox_backend_caller.rs"]
mod agent_sandbox_backend;
#[path = "backend_binding.rs"]
mod backend;
#[path = "retained_startup_policy_binding.rs"]
mod retained_startup_policy;
pub use retained_startup_policy::HostedRetainedStartupPolicy;
#[path = "capacity_recovery_caller.rs"]
mod capacity_recovery;
pub use capacity_recovery::CapacityRecoveryNativeTransport;
#[path = "channel_tools_binding.rs"]
mod channel_tools;
use cma_sandbox_contract::hosted::checkpoint_store;
#[path = "context_goal_caller.rs"]
mod context_goal;
#[path = "control_correlation_bridge.rs"]
mod control_correlation;
#[cfg(test)]
mod credit_error_json_allocation_tests;
#[cfg(test)]
mod credit_error_json_tests;
use cma_sandbox_adapter::deployment_bridge as deployment;
use cma_sandbox_adapter::deployment_request_binding as deployment_request;
#[cfg(test)]
use cma_sandbox_adapter::home_mount_bridge as home;
#[cfg(test)]
mod home_tests;
#[path = "hosted_control_transport_caller.rs"]
mod hosted_control_transport;
#[cfg(test)]
mod indexed_ledger_hold_tests;
mod inspection_timing {
    use std::future::Future;

    // formal: blocked — Keep reopen observation inside the moved inspection timer. | Monotonic clock and tracing | Call Adapter inspection_timing::measure with the original target and future, where inspection_trace_fields owns completion. | native_inspection_reports_the_original_target_and_all_completion_outcomes
    pub(super) async fn measure<T>(
        sandbox_id: &str,
        phase: &'static str,
        operation: impl Future<Output = crate::Result<T>>,
    ) -> crate::Result<T> {
        cma_sandbox_adapter::inspection_timing::measure(
            sandbox_id,
            phase,
            crate::reopen_diagnostics::measure(phase, operation),
        )
        .await
    }
}
#[cfg(test)]
mod inspection_timing_tests;
#[cfg(test)]
mod ledger_hold_tests;
#[path = "managed_context_caller.rs"]
mod managed_context;
#[cfg(any(test, feature = "test-support"))]
#[path = "memory_binding.rs"]
mod memory;
#[path = "observation_retention_bridge.rs"]
mod observation_retention;
use cma_sandbox_adapter::hosted_output_json_budget_boundary as output_json_budget;
#[cfg(test)]
mod owner_forwarding_tests;
#[path = "permission_state_caller.rs"]
mod permission_state;
#[path = "provider_backend_caller.rs"]
mod provider_backend;
#[path = "provider_endpoint_caller.rs"]
mod provider_endpoint;
#[path = "provider_http_caller.rs"]
mod provider_http;
#[path = "provider_tools/adapter_bindings.rs"]
mod provider_tools;
#[path = "provider_transport_caller.rs"]
mod provider_transport;
pub(crate) use provider_transport::NativeHttpObservation;
#[cfg(test)]
mod released_selection_tests;
#[path = "reply_bridge.rs"]
mod reply;
#[path = "retained_json_caller.rs"]
mod retained_json;
#[path = "runtime_decode_bridge.rs"]
mod runtime_decode;
#[path = "sandbox_owner_caller.rs"]
mod sandbox_owner;
#[path = "sign_in_retention_bridge.rs"]
mod sign_in_retention;
#[path = "startup_timing_bridge.rs"]
mod startup_timing;
#[path = "subscriptions_caller.rs"]
mod subscriptions;
// formal: blocked — Project the original unavailable category and timeout detail into the moved retry driver. | Layer 3 AdapterError and Tokio | Keep exact diagnostics and permission refusal. | tool_confirmation_tests::only_unavailable_retries_for_every_adapter_error
async fn confirm_agent_tool<F, Fut>(operation: F) -> crate::Result<()>
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = crate::Result<()>>,
{
    cma_sandbox_adapter::tool_confirmation::confirm(
        operation,
        |error| matches!(
            crate::agent_sandbox::relay_readiness_retry::relay_error_kind(error),
            cma_sandbox_adapter::relay_readiness_retry_policy::RelayErrorKind::Unavailable
        ),
        || crate::AdapterError::Unavailable("completed Agent tool confirmation timed out".into()),
    )
    .await
}

#[cfg(test)]
mod tool_confirmation_tests;
#[path = "update_relay_binding.rs"]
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
pub(crate) use deployment_request::{RetainedPredecessor, JOURNAL_RECOVERY};
pub use deployment_request::RetainedStartupPolicyRequest;
pub use hosted_control_transport::{
    with_hosted_attachment_identity, HostedAttachmentIdentity, HostedControlTransport,
    HostedMutation, HostedMutationReceipt,
};
pub use managed_context::HostedContextRefresh;
#[cfg(any(test, feature = "test-support"))]
pub use memory::{InMemoryHostedBackend, InMemoryRuntimeSnapshot};
pub(crate) use cma_sandbox_adapter::nonexecuting_evidence::IdleBootstrapProof;
#[doc(hidden)]
pub use cma_sandbox_adapter::nonexecuting_evidence::NonexecutingRuntimeProof;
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

#[path = "access_tools_binding.rs"]
mod access_tools;
pub use access_tools::{
    with_numbered_access_tool_request, HostedAccessToolBinding, HostedAccessToolSource,
    NumberedAccessToolOpen,
};

pub use cma_runtime_wire::hosted::acp_inbound::observed_permission_id;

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
