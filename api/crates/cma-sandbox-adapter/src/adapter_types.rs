//! Bind the provider-neutral SandboxAdapter to its concrete provider ports.

use std::collections::BTreeSet;

use cma_sandbox_contract::{
    adapter::SandboxAdapterTypes, browser::BrowserAdapter, stale_turn::StaleTurnProducer,
};

use crate::{
    agent_capacity_recovery::CapacityRecoveryConnection,
    create_allocation::{AllocationRollbackJournal, CreateAllocationClaim, CreateAllocationFinality},
    native::{NativePoolBinding, NativePoolClaimRequest, NativePoolControl},
    HomeVolumeStore, Result,
};

/// The single concrete family used by the hosted and Codex adapters.
pub struct ConcreteSandboxAdapterTypes;

#[async_trait::async_trait]
impl SandboxAdapterTypes for ConcreteSandboxAdapterTypes {
    type ClaimRequest = NativePoolClaimRequest;
    type HomeStore = dyn HomeVolumeStore;
    type NativePools = dyn NativePoolControl;
    type NativePoolBinding = NativePoolBinding;
    type AllocationClaim = CreateAllocationClaim;
    type AllocationRollbackJournal = dyn AllocationRollbackJournal;
    type AllocationFinality = CreateAllocationFinality;
    type Browser = dyn BrowserAdapter;
    type StaleTurnProducer = dyn StaleTurnProducer;
    type CapacityRecoveryConnection = CapacityRecoveryConnection;

    // formal: no decision — Return the exact native census result from the supplied port.
    async fn native_sandbox_census(
        pools: &Self::NativePools,
        sandbox_ids: &BTreeSet<String>,
    ) -> Result<Vec<String>> {
        pools.sandbox_census(sandbox_ids).await
    }
}
