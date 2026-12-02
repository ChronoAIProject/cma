//! Preserve the same native Home and in-memory receiver across worker replacement.

use std::sync::Arc;

use layer3_adapter::agent_sandbox::{NativePoolBinding, NativePoolControl};
use layer3_adapter::hosted::{
    HostedAgentOpenSettings, HostedBackend, HostedMutation, HostedMutationReceipt,
    InMemoryHostedBackend,
};
use layer3_adapter::wire::{RequestFrame, WireOperation};
use layer3_adapter::{
    AgentSlot, ConversationChannel, ConversationUpdate, HomeVolumeRequest, HomeVolumeStore,
    RuntimeHandle,
};
use tokio::sync::mpsc;

use super::{lifecycle, Pools};

#[derive(Clone)]
pub(super) struct Backend {
    pub(super) pools: Arc<Pools>,
    pub(super) backend: InMemoryHostedBackend,
}

#[async_trait::async_trait]
impl HostedBackend for Backend {
    async fn reserve_home_request(
        &self,
        _: &layer3_adapter::provider::ProviderSandboxRequest,
        home: &HomeVolumeRequest,
    ) -> layer3_adapter::Result<HomeVolumeRequest> {
        let mut home = home.clone();
        home.scope = self.pools.allocation_scope();
        if !home.policy.is_native_vct() {
            home.policy.template_name = "remote-seed".into();
            home.policy.template_generation = "remote-seed-uid".into();
        }
        Ok(home)
    }
    fn native_pools(&self) -> Option<&dyn NativePoolControl> {
        Some(self.pools.as_ref())
    }
    async fn select_native_pool(
        &self,
        request: &layer3_adapter::provider::ProviderSandboxRequest,
        image: &layer3_adapter::RuntimeImage,
        home: &HomeVolumeRequest,
    ) -> layer3_adapter::Result<Option<NativePoolBinding>> {
        self.pools.lose("select")?;
        let mut binding = Pools::binding(home);
        if let Some(selections) = &self.pools.released_selections {
            assert_eq!(request.image.uri, image.uri);
            selections.lock().unwrap().push(image.uri.clone());
            binding.spec.image = image.clone();
        }
        Ok(Some(binding))
    }
    async fn provision(
        &self,
        request: layer3_adapter::provider::ProviderSandboxRequest,
    ) -> layer3_adapter::Result<RuntimeHandle> {
        let home = self.pools.disk.lock().unwrap().clone().unwrap();
        let reserved = self.pools.home(&home.request).await;
        assert_eq!(reserved.attachment().as_ref(), Some(&home));
        assert_eq!(
            request.image.uri,
            reserved.native_pool.unwrap().request.pool.spec.image.uri
        );
        self.backend.provision(request).await
    }
    async fn exchange(
        &self,
        handle: &RuntimeHandle,
        request: RequestFrame,
    ) -> layer3_adapter::Result<layer3_adapter::wire::ResponseFrame> {
        let operation = request.operation();
        let reply = self.backend.exchange(handle, request).await?;
        if operation == WireOperation::RuntimeStatus {
            lifecycle::hold_runtime_status(&self.pools).await;
        }
        Ok(reply)
    }
    async fn exchange_mutation(
        &self,
        handle: &RuntimeHandle,
        request: &HostedMutation,
    ) -> layer3_adapter::Result<HostedMutationReceipt> {
        self.backend.exchange_mutation(handle, request).await
    }
    async fn attach_agent(
        &self,
        handle: &RuntimeHandle,
        slot: &AgentSlot,
        authority_fence: u64,
        conversation_id: &str,
        cwd: &str,
        settings: HostedAgentOpenSettings,
        updates: mpsc::Sender<ConversationUpdate>,
    ) -> layer3_adapter::Result<ConversationChannel> {
        self.backend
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

    async fn teardown(&self, handle: &RuntimeHandle) -> layer3_adapter::Result<()> {
        self.backend.teardown(handle).await
    }
    async fn inventory(&self) -> layer3_adapter::Result<Vec<layer3_adapter::RuntimeObservation>> {
        self.backend.inventory().await
    }
    async fn adopt(
        &self,
        handle: &RuntimeHandle,
        request: &layer3_adapter::provider::ProviderSandboxRequest,
    ) -> layer3_adapter::Result<Option<layer3_adapter::RuntimeObservation>> {
        self.backend.adopt(handle, request).await
    }
}
