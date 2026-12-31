//! Reclaim an observed runtime only after rereading both authority sources.

use layer2_core::{
    sandbox::{store::ReconciliationSandbox, SandboxStoreError},
    SandboxId,
};
use layer3_adapter::RuntimeObservation;

use super::reconciliation_orphan_rules::{
    retain_orphan_runtime, OrphanBinding, OrphanRuntimeAuthority,
};

#[async_trait::async_trait]
pub trait OrphanRuntimeStore: Sync {
    async fn unowned_runtime_authority(
        &self,
        id: &SandboxId,
        generation: u64,
        handle: &str,
    ) -> Result<bool, SandboxStoreError>;

    async fn reconciliation_sandbox(
        &self,
        id: &SandboxId,
    ) -> Result<ReconciliationSandbox, SandboxStoreError>;

    async fn check_orphan_claim(&self) -> Result<(), SandboxStoreError>;

    async fn reclaim_runtime(
        &self,
        observation: &RuntimeObservation,
    ) -> Result<(), SandboxStoreError>;
}

// formal: blocked — Await the original pool and durable authority reads, validate the durable record, apply retain_orphan_runtime, then require the live orphan claim before the provider effect. | reconciliation_orphan_runtime::pool_and_claim_checks_fence_reclaim
pub async fn reconcile_orphan_runtime(
    store: &dyn OrphanRuntimeStore,
    observation: &RuntimeObservation,
) -> Result<(), SandboxStoreError> {
    let id = SandboxId(observation.sandbox_id.clone());
    // A concurrent pool claim publishes its owned Sandbox before the fresh read.
    if store
        .unowned_runtime_authority(&id, observation.generation, observation.handle.as_str())
        .await?
    {
        return Ok(());
    }

    match store.reconciliation_sandbox(&id).await? {
        ReconciliationSandbox::Quarantined => return Ok(()),
        ReconciliationSandbox::Missing => (),
        ReconciliationSandbox::Present(current) => {
            current
                .validate()
                .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
            let authority = OrphanRuntimeAuthority {
                status: current.status,
                current: current.runtime.as_ref().map(|binding| OrphanBinding {
                    handle: binding.runtime_id.as_bytes(),
                    generation: binding.provision_generation,
                }),
                suspended_handle: current
                    .lifecycle
                    .suspended_runtime
                    .as_ref()
                    .map(|binding| binding.runtime_id.as_bytes()),
                high_water: current.lifecycle.runtime_generation_high_water,
                has_provision: current.lifecycle.runtime_provision.is_some(),
                has_live_operation: current.in_flight_operation().is_some(),
                has_checkpoint: current.lifecycle.checkpoint_capture.is_some(),
                home_released: current.lifecycle.home.as_ref().map(|home| home.released),
            };
            if retain_orphan_runtime(
                &authority,
                observation.handle.as_str().as_bytes(),
                observation.generation,
            ) {
                return Ok(());
            }
        }
    }

    store.check_orphan_claim().await?;
    store.reclaim_runtime(observation).await
}
