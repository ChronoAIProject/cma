//! Bind the public adapter and its provider effects to the Hosted drivers.
use cma_sandbox_adapter::hosted_adapter::Refusal;
use std::collections::BTreeMap;

// formal: no decision — Project each named refusal to its corresponding public variant without changing the diagnostic.
impl From<Refusal> for AdapterError {
    fn from(value: Refusal) -> Self {
        match value {
            Refusal::Rejected(text) => Self::Rejected(text.into()),
            Refusal::Unsupported(text) => Self::Unsupported(text.into()),
            Refusal::Unavailable(text) => Self::Unavailable(text.into()),
        }
    }
}
use std::sync::Arc;

use tokio::sync::{mpsc, Mutex};

use super::reply::{failure_error, operation_name};
use super::{HostedAgentRuntime, HostedBackend, HostedDeployment};
use crate::wire::{RequestFrame, ResponseFrame};
use crate::{
    AdapterCapabilities, AdapterError, AgentOpenRequest, AgentSlot, ConversationChannel,
    ConversationUpdate, DesktopConnectionHandle, ResourceReading, RuntimeAdoptionRequest,
    RuntimeHandle, RuntimeObservation, RuntimeProvisionRequest, SandboxAdapter, SandboxSpec,
};
use cma_sandbox_adapter::hosted_exchange::{self, ExchangeRefusal, RetainedRuntime};

#[path = "serving_agent.rs"]
mod agent;
mod agent_resources {
    use super::HostedAdapter;
    use crate::hosted::hosted_control_transport::with_mutation_home;
    use crate::wire::v4::{
        AgentResourcePlan, PrepareAgentResourcesRequest, PrepareAgentResourcesResponse,
        PreparedAgentResources,
    };
    use crate::{AdapterError, Result, RuntimeHandle};
    pub(super) use cma_sandbox_adapter::prepared_agent_resources::worktree_branch_operation;
    use cma_sandbox_adapter::prepared_agent_resources::{
        self as resources, PreparedResourceRefusal,
    };

    // formal: blocked — Supply the original verified runtime Home and provider mutation. | HostedBackend and cross-crate Adapter | Prepare using the original request and scoped transport. | v4_hosted_prepared_adoption_keeps_the_seeded_conversation
    pub(super) async fn prepare(
        adapter: &HostedAdapter,
        handle: &RuntimeHandle,
        request: &PrepareAgentResourcesRequest,
    ) -> Result<PrepareAgentResourcesResponse> {
        resources::prepare(
            request,
            async {
                Ok(adapter
                    .verify_mutation_target(handle, request)
                    .await?
                    .home_directory)
            },
            async |home| {
                with_mutation_home(
                    handle,
                    home,
                    adapter.backend.prepare_agent_resources(handle, request),
                )
                .await
            },
            refusal,
        )
        .await
    }

    // formal: blocked — Keep Layer 3's original resource receipt result. | Cross-crate Adapter and AdapterError | Return the checked receipt disposition and project its original refusal. | v4_hosted_prepared_adoption_keeps_the_seeded_conversation
    pub(super) fn validate_receipt(
        home: &str,
        plan: &AgentResourcePlan,
        receipt: &PreparedAgentResources,
        operation: Option<&str>,
    ) -> Result<()> {
        if resources::validate_receipt(home, plan, receipt, operation) {
            Ok(())
        } else {
            Err(refusal(PreparedResourceRefusal::Resources))
        }
    }

    // formal: blocked — Return the original typed error for each prepared receipt refusal. | Layer 3 AdapterError | Check each refusal against its original diagnostic. | prepared_resource_refusals_keep_the_original_rejected_text
    fn refusal(value: PreparedResourceRefusal) -> AdapterError {
        let message = match value {
            PreparedResourceRefusal::MutationReceipt => {
                "runtime receipt changed mutation authority or operation identity"
            }
            PreparedResourceRefusal::Resources => "runtime returned mismatched agent resources",
            PreparedResourceRefusal::Conversation => {
                "prepared resources returned another conversation"
            }
            PreparedResourceRefusal::OutputStream => {
                "prepared resources returned an invalid output stream"
            }
        };
        AdapterError::Rejected(message.into())
    }

    #[test]
    fn prepared_resource_refusals_keep_the_original_rejected_text() {
        use PreparedResourceRefusal::*;
        for (value, text) in [
            (
                MutationReceipt,
                "runtime receipt changed mutation authority or operation identity",
            ),
            (Resources, "runtime returned mismatched agent resources"),
            (
                Conversation,
                "prepared resources returned another conversation",
            ),
            (
                OutputStream,
                "prepared resources returned an invalid output stream",
            ),
        ] {
            assert_eq!(
                refusal(value),
                AdapterError::Rejected(text.into()),
                "{value:?}"
            );
        }
    }
}
#[path = "adapter_context_calls.rs"]
mod context;
#[cfg(test)]
mod exchange {
    use crate::{AdapterError, Result};
    use cma_sandbox_adapter::exchange_policy;

    // formal: blocked — Map the checked receipt result to the original typed refusal. | Cross-crate Adapter and Layer 3 AdapterError | Call hosted::exchange_policy::mutation_receipt_matches with the original fence and operation. | hosted::adapter::exchange_boundary_tests::exchange_projections_keep_layer3_results
    pub(super) fn require_mutation_receipt(
        expected_fence: u64,
        expected_id: &str,
        actual_fence: u64,
        actual_id: &str,
    ) -> Result<()> {
        if exchange_policy::mutation_receipt_matches(
            (expected_fence, expected_id),
            (actual_fence, actual_id),
        ) {
            Ok(())
        } else {
            Err(AdapterError::Rejected(
                "runtime receipt changed mutation authority or operation identity".into(),
            ))
        }
    }

    // formal: blocked — Validate the original path component bytes through Adapter. | Cross-crate Adapter path_component | Use the complete original UTF-8 byte sequence. | hosted::adapter::exchange_boundary_tests::exchange_projections_keep_layer3_results
    pub(super) fn valid_path_component(value: &str) -> bool {
        exchange_policy::path_component(value.as_bytes())
    }
}
#[path = "serving_filesystem.rs"]
mod filesystem;
#[path = "serving_finality.rs"]
mod finality;
#[path = "serving_install.rs"]
mod install;
#[path = "serving_nonexecuting.rs"]
mod nonexecuting;
#[path = "adapter_provider_tool_bindings.rs"]
mod provider_tools;
mod runtime_identity {
    use super::super::deployment::ProviderIdentity;
    use crate::{AdapterError, RuntimeHandle, RuntimeObservation};
    use cma_sandbox_adapter::adapter_runtime_identity as identity;

    pub(super) fn exact_identity_predicate(
        observed: &RuntimeObservation,
        handle: &RuntimeHandle,
        expected: &ProviderIdentity,
    ) -> Option<&'static str> {
        identity::exact_identity_predicate(
            observed,
            handle,
            &identity::ProviderIdentityRef {
                sandbox_id: &expected.sandbox_id,
                generation: expected.generation,
                image_sha256: &expected.image_sha256,
                spec_fingerprint: &expected.spec_fingerprint,
                runtime_contract: &expected.runtime_contract,
            },
        )
    }

    pub(super) fn identity_rejection(predicate: &'static str) -> AdapterError {
        identity::identity_rejection(predicate, AdapterError::Rejected)
    }
}
#[path = "serving_runtime.rs"]
mod runtime_lifecycle;
#[path = "serving_workspace.rs"]
mod workspace;

pub(super) fn worktree_branch_operation<'a>(name: &str, branch: &'a str) -> Option<&'a str> {
    agent_resources::worktree_branch_operation(name, branch)
}

pub(super) fn validate_agent_resource_receipt(
    home: &str,
    plan: &crate::wire::v4::AgentResourcePlan,
    receipt: &crate::wire::v4::PreparedAgentResources,
    operation: Option<&str>,
) -> crate::Result<()> {
    agent_resources::validate_receipt(home, plan, receipt, operation)
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct RuntimeState {
    own_credential: bool,
    home_directory: String,
    provision: super::deployment::ProviderIdentity,
    home_volume: Option<Box<crate::HomeVolumeAttachment>>,
}

/// Shared hosted implementation of the complete sandbox lifecycle.
pub struct HostedAdapter {
    backend: Arc<dyn HostedBackend>,
    runtime: Arc<dyn HostedAgentRuntime>,
    deployment: HostedDeployment,
    native_runtime_images: BTreeMap<String, crate::RuntimeImage>,
    home_volumes: Option<Arc<dyn crate::HomeVolumeStore>>,
    channel_tools: Option<Arc<dyn super::HostedChannelToolSource>>,
    pub(super) access_tools: Option<Arc<dyn super::HostedAccessToolSource>>,
    provider_tools: Option<Arc<dyn super::HostedProviderToolSource>>,
    states: Mutex<BTreeMap<RuntimeHandle, RuntimeState>>,
    runtime_publications: cma_sandbox_adapter::hosted_context::RuntimePublications,
}

impl HostedAdapter {
    pub fn new(
        backend: Arc<dyn HostedBackend>,
        runtime: Arc<dyn HostedAgentRuntime>,
        deployment: HostedDeployment,
    ) -> Self {
        Self {
            backend,
            runtime,
            deployment,
            native_runtime_images: BTreeMap::new(),
            home_volumes: None,
            channel_tools: None,
            access_tools: None,
            provider_tools: None,
            states: Mutex::new(BTreeMap::new()),
            runtime_publications: Default::default(),
        }
    }

    pub fn deployment(&self) -> &HostedDeployment {
        &self.deployment
    }

    /// Admit an additional deployment-owned image for native cold allocation.
    /// The caller must verify the installed image's contract before registration.
    pub fn with_native_runtime_image(mut self, image: crate::RuntimeImage) -> crate::Result<Self> {
        super::validate_runtime_image(&image.uri)?;
        crate::runtime_bootstrap::admit_pool_image(&image)?;
        self.native_runtime_images.insert(image.uri.clone(), image);
        Ok(self)
    }

    async fn select_native_pool_request(
        &self,
        request: &RuntimeProvisionRequest,
        home: &crate::HomeVolumeRequest,
    ) -> crate::Result<Option<crate::agent_sandbox::NativePoolBinding>> {
        let rendered = self.deployment.render_request(request)?;
        if let Some(image) = &request.native_canary_image {
            return self
                .backend
                .select_native_canary_pool(&rendered, image, home)
                .await
                .map(Some);
        }
        let image = match self.native_runtime_images.get(&rendered.image.uri) {
            Some(image) => image.clone(),
            // An image of the admitted release carries this build's contract.
            None => request
                .released
                .as_ref()
                .and_then(|released| released.image(&rendered.image.uri))
                .unwrap_or_else(|| self.deployment.image.clone()),
        };
        self.backend
            .select_native_pool(&rendered, &image, home)
            .await
    }

    pub(crate) async fn run_recovery_command(
        &self,
        handle: &RuntimeHandle,
        command: &super::RuntimeRecoveryCommand,
    ) -> crate::Result<Vec<u8>> {
        self.backend.run_recovery_command(handle, command).await
    }

    pub fn with_home_volumes(mut self, store: Arc<dyn crate::HomeVolumeStore>) -> Self {
        self.home_volumes = Some(store);
        self
    }

    pub fn with_access_tools(mut self, source: Arc<dyn super::HostedAccessToolSource>) -> Self {
        self.access_tools = Some(source);
        self
    }

    pub fn with_channel_tools(mut self, source: Arc<dyn super::HostedChannelToolSource>) -> Self {
        self.channel_tools = Some(source);
        self
    }

    async fn known_state(&self, handle: &RuntimeHandle) -> crate::Result<RuntimeState> {
        self.states
            .lock()
            .await
            .get(handle)
            .cloned()
            .ok_or_else(|| AdapterError::Unavailable(format!("unknown runtime {}", handle.0)))
    }

    pub(crate) async fn open_desktop(
        &self,
        handle: &RuntimeHandle,
    ) -> crate::Result<crate::DesktopConnectionHandle> {
        self.backend.open_desktop(handle).await
    }
}

#[path = "serving_sandbox.rs"]
mod sandbox;

#[path = "serving_retained_policy.rs"]
mod retained_policy;

#[path = "adapter_backend_macros.rs"]
mod backend_macros;
pub(super) use backend_macros::{hosted_backend, native_hosted_backend, routing_hosted_backend};

impl HostedAdapter {
    // formal: blocked — Supply the original transport and typed refusal constructors. | Cross-crate Adapter exchange_control and provider transport | Retain the exact hosted operation classification. | hosted::adapter::exchange_boundary_tests::exchange_forwarder_keeps_the_runtime_reply
    async fn exchange(
        &self,
        handle: &RuntimeHandle,
        frame: RequestFrame,
    ) -> crate::Result<ResponseFrame> {
        hosted_exchange::exchange_control(
            frame,
            |frame| self.backend.exchange(handle, frame),
            failure_error,
            |operation| AdapterError::unexpected_reply(operation_name(operation)),
        )
        .await
    }

    // formal: blocked — Supply the original retained state and Home identity read. | Cross-crate Adapter verify_mutation_target and state lookup | Return the unchanged retained state from the checked driver. | v4_hosted_records_reopen_before_workspace_initialization
    async fn verify_mutation_target<T>(
        &self,
        handle: &RuntimeHandle,
        request: &crate::wire::FencedRequest<T>,
    ) -> crate::Result<RuntimeState> {
        hosted_exchange::verify_mutation_target(
            request,
            self.known_state(handle),
            |state| RetainedRuntime {
                sandbox: &state.provision.sandbox_id,
                generation: state.provision.generation,
                home: state.home_volume.as_deref(),
            },
            |home| home.identity(),
            exchange_refusal,
        )
        .await
    }

    // formal: blocked — Supply the original live receiver status call. | Cross-crate Adapter inspect_mutation_receiver and provider status | Return the original status from the checked driver. | v4_hosted_receiver_observes_typed_workspace_and_open_readbacks
    async fn inspect_mutation_receiver<T>(
        &self,
        handle: &RuntimeHandle,
        request: &crate::wire::FencedRequest<T>,
    ) -> crate::Result<crate::RuntimeStatus> {
        hosted_exchange::inspect_mutation_receiver(
            request,
            self.inspect_runtime_status(handle),
            exchange_refusal,
        )
        .await
    }

    // formal: blocked — Supply the original retained credential mode. | Cross-crate Adapter validate_options and state lookup | Read the actual mode and pass the same options. | v4_hosted_invalid_launch_does_not_displace_open_authority
    pub(in crate::hosted) async fn validate_options(
        &self,
        handle: &RuntimeHandle,
        options: &crate::RuntimeOptions,
    ) -> crate::Result<()> {
        hosted_exchange::validate_options(
            options,
            async { Ok(self.known_state(handle).await?.own_credential) },
            exchange_refusal,
        )
        .await
    }
}

// formal: blocked — Preserve Layer 3's original typed refusals. | Layer 3 AdapterError | Directly project each original exchange decision into its dedicated typed error. | hosted::adapter::exchange_boundary_tests::exchange_projections_keep_layer3_results
fn exchange_refusal(refusal: ExchangeRefusal) -> AdapterError {
    match refusal {
        ExchangeRefusal::MissingProvenance => {
            AdapterError::Rejected("runtime mutation requires receiver provenance".into())
        }
        ExchangeRefusal::InvalidAuthority => {
            AdapterError::Rejected("invalid runtime mutation authority".into())
        }
        ExchangeRefusal::AccessRevoked => AdapterError::AccessRevoked,
        ExchangeRefusal::CredentialMode => {
            AdapterError::Rejected("agent credential mode differs from its sandbox".into())
        }
        ExchangeRefusal::RequiredFields => AdapterError::Rejected(
            "agent slot, working directory, and home directory are required".into(),
        ),
    }
}

#[cfg(test)]
mod exchange_boundary_tests {
    use super::{
        exchange::{require_mutation_receipt, valid_path_component},
        exchange_refusal, AdapterError, ExchangeRefusal, RequestFrame, ResponseFrame,
    };

    #[tokio::test]
    async fn exchange_forwarder_keeps_the_runtime_reply() {
        let (adapter, _, handle, _) = crate::hosted::memory::lifecycle_tests::fixture().await;
        let reply = adapter
            .hosted()
            .exchange(&handle, RequestFrame::Resources)
            .await
            .unwrap();
        assert!(matches!(reply, ResponseFrame::Resources(reading) if reading.uptime_ms == 1));
    }

    #[test]
    fn exchange_projections_keep_layer3_results() {
        for (refusal, expected) in [
            (
                ExchangeRefusal::MissingProvenance,
                AdapterError::Rejected("runtime mutation requires receiver provenance".into()),
            ),
            (
                ExchangeRefusal::InvalidAuthority,
                AdapterError::Rejected("invalid runtime mutation authority".into()),
            ),
            (ExchangeRefusal::AccessRevoked, AdapterError::AccessRevoked),
            (
                ExchangeRefusal::CredentialMode,
                AdapterError::Rejected("agent credential mode differs from its sandbox".into()),
            ),
            (
                ExchangeRefusal::RequiredFields,
                AdapterError::Rejected(
                    "agent slot, working directory, and home directory are required".into(),
                ),
            ),
        ] {
            assert_eq!(exchange_refusal(refusal), expected);
        }
        assert_eq!(require_mutation_receipt(7, "fixture", 7, "fixture"), Ok(()));
        let changed = Err(AdapterError::Rejected(
            "runtime receipt changed mutation authority or operation identity".into(),
        ));
        assert_eq!(
            require_mutation_receipt(7, "fixture", 6, "fixture"),
            changed
        );
        assert_eq!(require_mutation_receipt(7, "fixture", 7, "other"), changed);
        assert!(valid_path_component("name.txt"));
        assert!(!valid_path_component(".name"));
        assert!(!valid_path_component("name/file"));
    }
}
