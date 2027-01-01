use std::sync::Arc;
use std::time::Duration;

use tokio::sync::mpsc;

use crate::ingress_budget::{
    AdmissionRefusal, AdmittedError, AdmittedOperation, IngressOwnershipPolicy, OwnedWork,
};

#[cfg(test)]
use super::deployment::SANDBOX_METADATA;
use super::deployment::{
    provider_metadata_identity, provider_request_identity, ProviderIdentity, CONTROL_PLANE_METADATA,
};
use super::{
    CheckpointArchiveStoreFactory, HostedAgentOpenSettings, HostedBackend, HostedControlTransport,
    ProviderHostedControlTransport,
};
use crate::provider::{
    ProviderDeleteTarget, ProviderSandbox, ProviderSandboxRequest, SandboxClient,
};
use crate::wire::{RequestFrame, ResponseFrame};
use crate::{
    AdapterError, ConversationChannel, ConversationUpdate, RuntimeHandle, RuntimeObservation,
};

use cma_sandbox_adapter::hosted_provider_backend as backend_state;
use cma_sandbox_adapter::hosted_provider_backend_policy::{
    created_runtime_choice, CreatedRuntimeChoice,
};

/// Production backend: provider lifecycle plus an injected supervisor link.
pub struct ProviderHostedBackend(
    backend_state::ProviderState<SandboxClient, Arc<dyn HostedControlTransport>>,
);

impl ProviderHostedBackend {
    pub fn new(
        client: SandboxClient,
        transport: Arc<dyn HostedControlTransport>,
        created_by: impl Into<String>,
    ) -> crate::Result<Self> {
        let created_by = created_by.into();
        if !cma_sandbox_adapter::hosted_provider_address_policy::provider_creator_allowed(
            &created_by,
        ) {
            return Err(AdapterError::Rejected(
                "provider inventory requires a control-plane identity".into(),
            ));
        }
        Ok(Self(backend_state::ProviderState::new(
            client, transport, created_by,
        )))
    }

    pub fn production(
        client: SandboxClient,
        archive_factory: Arc<dyn CheckpointArchiveStoreFactory>,
        created_by: impl Into<String>,
    ) -> crate::Result<Self> {
        let transport = ProviderHostedControlTransport::new(client.clone(), archive_factory)?;
        Self::new(client, Arc::new(transport), created_by)
    }

    #[must_use]
    pub fn with_readiness(mut self, timeout: Duration, poll: Duration) -> Self {
        self.0.ready_timeout = timeout;
        self.0.ready_poll = poll;
        self
    }

    pub fn client(&self) -> &SandboxClient {
        &self.0.client
    }

    fn require_creator(&self, request: &ProviderSandboxRequest) -> crate::Result<()> {
        if !backend_state::creator_matches(request, &self.0.created_by) {
            return Err(identity_mismatch());
        }
        Ok(())
    }

    async fn scoped_inventory(&self) -> crate::Result<Vec<RuntimeObservation>> {
        creator_inventory(&self.0.created_by, self.0.client.list().await?)
    }

    async fn await_running(
        &self,
        request: &ProviderSandboxRequest,
        initial: crate::provider::ProviderSandbox,
    ) -> crate::Result<RuntimeHandle> {
        let handle = RuntimeHandle(initial.id.clone());
        if initial.is_running() {
            return Ok(handle);
        }
        let deadline = tokio::time::Instant::now() + self.0.ready_timeout;
        loop {
            if tokio::time::Instant::now() >= deadline {
                return Err(AdapterError::Unavailable(format!(
                    "sandbox {} did not start within {} seconds",
                    handle.0,
                    self.0.ready_timeout.as_secs()
                )));
            }
            tokio::time::sleep(self.0.ready_poll).await;
            let sandbox =
                validate_sandbox_identity(request, self.0.client.get(handle.as_str()).await?)?;
            if sandbox.is_running() {
                return Ok(handle);
            }
        }
    }

    async fn reconcile(
        &self,
        request: &ProviderSandboxRequest,
    ) -> crate::Result<Option<ProviderSandbox>> {
        self.require_creator(request)?;
        matching_sandbox(request, self.0.client.list().await?)
    }
}

#[async_trait::async_trait]
impl HostedBackend for ProviderHostedBackend {
    async fn read_sandbox_owner_watermark(
        &self,
        handle: &RuntimeHandle,
        receiver: &crate::wire::v4::RuntimeIdentity,
    ) -> crate::Result<crate::owner_protocol::SandboxOwnerWatermark> {
        self.0
            .transport
            .read_sandbox_owner_watermark(handle, receiver)
            .await
    }

    async fn challenge_sandbox_owner(
        &self,
        handle: &RuntimeHandle,
        owner: &crate::owner_protocol::SandboxTransportOwner,
    ) -> crate::Result<crate::owner_protocol::SandboxOwnerChallenge> {
        self.0
            .transport
            .challenge_sandbox_owner(handle, owner)
            .await
    }

    async fn confirm_sandbox_owner(
        &self,
        handle: &RuntimeHandle,
        confirmation: &crate::owner_protocol::SandboxOwnerConfirmation,
    ) -> crate::Result<crate::owner_protocol::SandboxOwnerAcknowledgement> {
        self.0
            .transport
            .confirm_sandbox_owner(handle, confirmation)
            .await
    }

    fn desktop_ownership(
        &self,
        _: &RuntimeHandle,
    ) -> Option<&dyn crate::desktop_ownership::DesktopOwnedRuntime> {
        self.0.transport.desktop_ownership()
    }
    fn capacity_recovery_transport(
        &self,
        _handle: &RuntimeHandle,
    ) -> Option<&dyn super::CapacityRecoveryNativeTransport> {
        Some(self)
    }

    async fn open_desktop(
        &self,
        handle: &RuntimeHandle,
    ) -> crate::Result<crate::DesktopConnectionHandle> {
        self.0.transport.open_desktop(handle).await
    }

    async fn provision_receipted(
        &self,
        mut request: ProviderSandboxRequest,
        operation_id: &str,
        request_sha256: &str,
    ) -> crate::Result<crate::RuntimeProvisionReceipt> {
        let reclaimer = self.0.client.finality_reclaimer()?;
        reclaimer.require_finality_scope()?;
        let sandbox_id = provider_request_identity(&request)?.sandbox_id;
        if self.reconcile(&request).await?.is_some() {
            return Err(AdapterError::Unavailable(
                "existing runtime cannot acquire a receipt for this dispatch".into(),
            ));
        }
        let marker = crate::provider::dispatch_marker(operation_id)?;
        let pre_dispatch = reclaimer.observe_before_dispatch(operation_id).await?;
        request
            .metadata
            .insert(crate::provider::DISPATCH_LABEL.to_owned(), marker.clone());
        // Exactly one POST. A failed or lost response cannot authorize a receipt.
        let (created, response_sha256) = self.0.client.create_receipted(&request).await?;
        let created = validate_sandbox_identity(&request, created)?;
        if !cma_sandbox_adapter::runtime_dispatch_policy::dispatch_metadata_matches(
            request.metadata.iter().map(|(key, expected)| {
                (
                    expected.as_str(),
                    created.metadata.get(key).map(String::as_str),
                )
            }),
        ) {
            return Err(identity_mismatch());
        }
        let handle = RuntimeHandle(created.id.clone());
        let original = reclaimer
            .capture_for_binding(
                &handle,
                operation_id,
                request_sha256,
                &response_sha256,
                &request.metadata,
                pre_dispatch,
            )
            .await?;
        let handle = self.await_running(&request, created).await?;
        reclaimer.require_bound_runtime(&original).await?;
        self.0.transport.bind_runtime(&handle, &sandbox_id).await?;
        Ok(original)
    }

    async fn finalize_runtime(
        &self,
        original: &crate::RuntimeProvisionReceipt,
        operation_id: &str,
    ) -> crate::Result<crate::RuntimeFinalityReceipt> {
        let reclaimer = self.0.client.finality_reclaimer()?;
        reclaimer.require_bound_runtime(original).await?;
        self.0.transport.retire(original.handle()).await?;
        reclaimer
            .finalize_bound_runtime(original, operation_id)
            .await
    }

    async fn provision(&self, request: ProviderSandboxRequest) -> crate::Result<RuntimeHandle> {
        let sandbox_id = provider_request_identity(&request)?.sandbox_id;
        let sandbox = match self.reconcile(&request).await? {
            Some(sandbox) => sandbox,
            None => match self.0.client.create(&request).await {
                Ok(sandbox) => {
                    let created = validate_sandbox_identity(&request, sandbox)?;
                    let observed = self.reconcile(&request).await?;
                    match created_runtime_choice(
                        &created.id,
                        observed.as_ref().map(|row| row.id.as_str()),
                    ) {
                        CreatedRuntimeChoice::Reconciled => {
                            observed.expect("reconciled row exists")
                        }
                        CreatedRuntimeChoice::Created => created,
                        CreatedRuntimeChoice::Refuse => return Err(identity_mismatch()),
                    }
                }
                Err(create_error) => match self.reconcile(&request).await? {
                    Some(sandbox) => sandbox,
                    None => return Err(create_error.into()),
                },
            },
        };
        let handle = self.await_running(&request, sandbox).await?;
        self.0.transport.bind_runtime(&handle, &sandbox_id).await?;
        Ok(handle)
    }

    async fn runtime_exists_for_sandbox(&self, sandbox_id: &str) -> crate::Result<bool> {
        Ok(backend_state::inventory_contains_sandbox(
            &self.inventory().await?,
            sandbox_id,
        ))
    }

    async fn inventory(&self) -> crate::Result<Vec<RuntimeObservation>> {
        self.scoped_inventory().await
    }

    async fn adopt(
        &self,
        handle: &RuntimeHandle,
        request: &ProviderSandboxRequest,
    ) -> crate::Result<Option<RuntimeObservation>> {
        self.require_creator(request)?;
        let expected = provider_request_identity(request)?;
        let observation = select_adoption(handle, &expected, self.scoped_inventory().await?)?;
        if observation.is_some() {
            self.0
                .transport
                .bind_runtime(handle, &expected.sandbox_id)
                .await?;
        }
        Ok(observation)
    }

    async fn reclaim(&self, observation: &RuntimeObservation) -> crate::Result<()> {
        let Some(target) = self
            .0
            .client
            .capture_delete_target(&observation.handle)
            .await?
        else {
            return Ok(());
        };
        let current = self
            .scoped_inventory()
            .await?
            .into_iter()
            .find(|current| current.handle == observation.handle);
        if current.as_ref() != Some(observation) {
            return Err(identity_mismatch());
        }
        self.0.transport.retire(&observation.handle).await?;
        self.0.client.delete_captured(target).await?;
        Ok(())
    }

    async fn read_open_agent_notice(
        &self,
        handle: &RuntimeHandle,
        request: &crate::wire::v4::ReadOpenAgentNoticeRequest,
    ) -> crate::Result<crate::wire::v4::ReadOpenAgentNoticeResponse> {
        self.0
            .transport
            .read_open_agent_notice(handle, request)
            .await
    }

    async fn exchange_mutation(
        &self,
        handle: &RuntimeHandle,
        request: &crate::hosted::HostedMutation,
    ) -> crate::Result<crate::hosted::HostedMutationReceipt> {
        self.0.transport.exchange_mutation(handle, request).await
    }

    async fn exchange(
        &self,
        handle: &RuntimeHandle,
        request: RequestFrame,
    ) -> crate::Result<ResponseFrame> {
        self.0.transport.exchange(handle, request).await
    }

    fn exchange_admitted<'a>(
        &'a self,
        handle: &'a RuntimeHandle,
        request: OwnedWork<RequestFrame>,
        policy: &IngressOwnershipPolicy,
    ) -> Result<AdmittedOperation<'a, ResponseFrame>, AdmittedError> {
        if !request.belongs_to(policy) {
            return Err(AdmissionRefusal::InvalidPlan {
                phase: "provider exchange request ownership",
            }
            .into());
        }
        self.0.transport.exchange_admitted(handle, request, policy)
    }

    #[allow(clippy::too_many_arguments)]
    async fn attach_agent(
        &self,
        handle: &RuntimeHandle,
        slot: &crate::AgentSlot,
        authority_fence: u64,
        conversation_id: &str,
        cwd: &str,
        settings: HostedAgentOpenSettings,
        updates: mpsc::Sender<ConversationUpdate>,
    ) -> crate::Result<ConversationChannel> {
        self.0
            .transport
            .attach_agent(
                handle,
                slot,
                authority_fence,
                conversation_id,
                cwd,
                settings,
                updates,
            )
            .await
    }

    async fn export_agent_history(
        &self,
        handle: &RuntimeHandle,
        agent: &crate::AgentSlot,
    ) -> crate::Result<Vec<u8>> {
        self.0.transport.export_agent_history(handle, agent).await
    }

    async fn teardown(&self, handle: &RuntimeHandle) -> crate::Result<()> {
        // Capture immutable provider authority before waiting on local link
        // retirement. A reused provider name can never redirect this delete.
        let target: Option<ProviderDeleteTarget> =
            self.0.client.capture_delete_target(handle).await?;
        self.0.transport.retire(handle).await?;
        if let Some(target) = target {
            self.0.client.delete_captured(target).await?;
        }
        Ok(())
    }

    async fn release_idle_transport(&self, handle: &RuntimeHandle) {
        self.0.transport.release_idle_transport(handle).await;
    }
}

#[async_trait::async_trait]
impl super::CapacityRecoveryNativeTransport for ProviderHostedBackend {
    async fn reattach_existing(
        &self,
        request: &crate::agent_capacity_recovery::CapacityRecoveryRequest,
        updates: mpsc::Sender<ConversationUpdate>,
    ) -> crate::agent_capacity_recovery::CapacityRecoveryResult<(
        ConversationChannel,
        crate::agent_capacity_recovery::CapacityRecoveryConfirmation,
    )> {
        self.0
            .transport
            .reattach_existing_capacity_recovery(request, updates)
            .await
    }
}

#[path = "provider_identity_bridge.rs"]
mod identity;
use identity::*;

#[cfg(test)]
#[path = "provider_backend_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "provider_backend_ingress_tests.rs"]
pub(super) mod ingress_tests;
