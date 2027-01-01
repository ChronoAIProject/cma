use super::*;
use crate::agent_manager::takeover::SandboxEpochReceiver;
use layer3_adapter::owner_protocol::{
    SandboxOwnerAcknowledgement, SandboxOwnerChallenge, SandboxOwnerConfirmation,
    SandboxTransportOwner, SANDBOX_RECEIVER_LEASE_MS,
};

pub(super) struct Receiver {
    adapter: Arc<dyn SandboxAdapter<layer3_adapter::ConcreteSandboxAdapterTypes>>,
    store: Arc<MongoSandboxStore>,
    challenge: Mutex<Option<(RuntimeHandle, SandboxOwnerChallenge)>>,
}

impl Receiver {
    pub(super) fn new(adapter: Arc<dyn SandboxAdapter<layer3_adapter::ConcreteSandboxAdapterTypes>>, store: Arc<MongoSandboxStore>) -> Self {
        Self {
            adapter,
            store,
            challenge: Mutex::new(None),
        }
    }

    async fn observe(
        &self,
        handle: &RuntimeHandle,
        owner: &SandboxTransportOwner,
    ) -> Result<(), SandboxStoreError> {
        let status = match self.adapter.runtime_status(handle).await {
            Ok(status) => status,
            Err(_) => {
                let id = SandboxId(owner.runtime.sandbox_id.clone());
                let parent = self
                    .store
                    .get_sandbox(&id)
                    .await?
                    .ok_or(SandboxStoreError::NotFound)?;
                let binding = parent.runtime.as_ref().ok_or(SandboxStoreError::Conflict)?;
                if binding.runtime_id != handle.0
                    || binding.provision_generation != Some(owner.runtime.generation)
                    || binding.boot_id.as_deref() != Some(owner.runtime.boot_id.as_str())
                {
                    return Err(SandboxStoreError::Conflict);
                }
                crate::sandbox::runtime_attachment::adopt_bound_runtime(
                    self.adapter.as_ref(),
                    &parent,
                    "test",
                )
                .await
                .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?;
                self.adapter
                    .runtime_status(handle)
                    .await
                    .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?
            }
        };
        if status.sandbox_id != owner.runtime.sandbox_id
            || status.generation != owner.runtime.generation
            || status.home_identity != owner.runtime.home_identity
            || status.boot_id != owner.runtime.boot_id
        {
            return Err(SandboxStoreError::Conflict);
        }
        Ok(())
    }
}

#[async_trait::async_trait]
impl SandboxEpochReceiver for Receiver {
    async fn challenge(
        &self,
        handle: &RuntimeHandle,
        owner: &SandboxTransportOwner,
        _startup_receiver: bool,
    ) -> Result<SandboxOwnerChallenge, SandboxStoreError> {
        self.observe(handle, owner).await?;
        let challenge = SandboxOwnerChallenge {
            owner: owner.clone(),
            nonce: uuid::Uuid::new_v4().to_string(),
            valid_for_ms: SANDBOX_RECEIVER_LEASE_MS,
        };
        *self.challenge.lock().unwrap() = Some((handle.clone(), challenge.clone()));
        Ok(challenge)
    }

    async fn confirm(
        &self,
        handle: &RuntimeHandle,
        confirmation: &SandboxOwnerConfirmation,
    ) -> Result<SandboxOwnerAcknowledgement, SandboxStoreError> {
        let admitted = self.challenge.lock().unwrap().take();
        let Some((expected_handle, challenge)) = admitted else {
            return Err(SandboxStoreError::Conflict);
        };
        if &expected_handle != handle
            || challenge.owner != confirmation.owner
            || challenge.nonce != confirmation.nonce
        {
            return Err(SandboxStoreError::Conflict);
        }
        self.observe(handle, &confirmation.owner).await?;
        Ok(SandboxOwnerAcknowledgement {
            owner: confirmation.owner.clone(),
        })
    }
}
