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
    type HomeStore<'a> = dyn HomeVolumeStore + 'a;
    type NativePools<'a> = dyn NativePoolControl + 'a;
    type NativePoolBinding = NativePoolBinding;
    type AllocationClaim = CreateAllocationClaim;
    type AllocationRollbackJournal<'a> = dyn AllocationRollbackJournal + 'a;
    type AllocationFinality = CreateAllocationFinality;
    type Browser<'a> = dyn BrowserAdapter + 'a;
    type StaleTurnProducer<'a> = dyn StaleTurnProducer + 'a;
    type CapacityRecoveryConnection = CapacityRecoveryConnection;

    // formal: no decision — Return the exact native census result from the supplied port.
    async fn native_sandbox_census<'p>(
        pools: &'p Self::NativePools<'p>,
        sandbox_ids: &BTreeSet<String>,
    ) -> Result<Vec<String>> {
        pools.sandbox_census(sandbox_ids).await
    }
}
