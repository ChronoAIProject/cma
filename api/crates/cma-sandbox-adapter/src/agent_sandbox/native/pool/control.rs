use super::{
    cleanup, AgentSandboxPools, NativePoolBinding, NativePoolClaim, NativePoolClaimRequest,
    NativePoolCleanup, NativePoolSpec, NativePoolStatus, Result,
};
type HomeVolumeAttachment = cma_runtime_wire::home_volume::HomeVolumeAttachment<NativePoolClaimRequest>;

/// Native pool effects exposed to durable control-plane workers and operators.
#[async_trait::async_trait]
pub trait NativePoolControl: Send + Sync {
    /// Prove that a prepared Create's original Claim, its assigned member and
    /// every owned Pod are gone. Home storage stays with the caller's outbox.
    async fn finalize_prepared_claim(
        &self,
        _rollback: &crate::create_allocation::CreateAllocationRollback,
        _member: &super::NativePoolMember,
        _journal: &dyn crate::create_allocation::PreparedClaimRollbackJournal,
    ) -> Result<Option<crate::create_allocation::CreateAllocationFinality>> {
        Err(cma_sandbox_contract::error::AdapterError::Unsupported(
            "prepared Claim rollback is unavailable".into(),
        ))
    }

    async fn inventory_claims(&self) -> Result<Vec<NativePoolClaim>> {
        Err(cma_sandbox_contract::error::AdapterError::Unsupported(
            "native claim inventory is unavailable".into(),
        ))
    }
    fn claim_inventory_cursor(&self) -> Option<Box<dyn crate::InventoryCursor<NativePoolClaim>>> {
        None
    }
    async fn reclaim_claim(&self, _claim: &NativePoolClaim) -> Result<()> {
        Err(cma_sandbox_contract::error::AdapterError::Unsupported(
            "native claim reclamation is unavailable".into(),
        ))
    }
    async fn cleanup_retained_home(&self, _home: &HomeVolumeAttachment) -> Result<()> {
        Err(cma_sandbox_contract::error::AdapterError::Unsupported(
            "native home finality is unavailable".into(),
        ))
    }
    fn plan(&self, spec: &NativePoolSpec) -> Result<super::NativePoolConfiguration>;
    async fn configure_planned(
        &self,
        plan: &super::NativePoolConfiguration,
        replicas: u32,
    ) -> Result<NativePoolStatus>;
    async fn inventory(&self) -> Result<Vec<NativePoolStatus>>;
    async fn resize(&self, binding: &NativePoolBinding, replicas: u32) -> Result<NativePoolStatus>;
    async fn claim(&self, request: &NativePoolClaimRequest) -> Result<NativePoolClaim>;
    /// Claim using the allocation key derived by the control plane.
    async fn claim_named(
        &self,
        _request: &NativePoolClaimRequest,
        _allocation_key: &str,
    ) -> Result<NativePoolClaim> {
        Err(cma_sandbox_contract::error::AdapterError::Unsupported(
            "named native pool claims are unavailable".into(),
        ))
    }
    async fn observe_claim(&self, original: &NativePoolClaim) -> Result<NativePoolClaim>;
    async fn adopt_home(&self, original: &NativePoolClaim) -> Result<HomeVolumeAttachment>;
    async fn plan_cleanup(&self, original: &NativePoolCleanup) -> Result<NativePoolCleanup>;
    async fn cleanup(&self, original: &NativePoolCleanup) -> Result<()>;
    /// Permanent release under the allocation fence, with a durably recorded plan.
    async fn cleanup_permanent_home(&self, original: &NativePoolCleanup) -> Result<()> {
        self.cleanup(original).await
    }
    /// Whether Warm Pool v2 zero-LIST mode disables legacy fleet LIST endpoints.
    // formal: no decision — Return the literal zero-LIST default for this trait.
    fn zero_list_enabled(&self) -> bool {
        false
    }
    /// Every Claim, member Sandbox, Pod and PVC still attributed to these CMA
    /// Sandboxes, from complete listings of each kind.
    async fn sandbox_census(
        &self,
        _sandbox_ids: &std::collections::BTreeSet<String>,
    ) -> Result<Vec<String>> {
        Err(cma_sandbox_contract::error::AdapterError::Unsupported(
            "native Sandbox census is unavailable".into(),
        ))
    }
}

#[async_trait::async_trait]
impl NativePoolControl for AgentSandboxPools {
    // formal: no decision — Return the same flag from the inherent pool getter.
    fn zero_list_enabled(&self) -> bool {
        self.zero_list_enabled()
    }

    async fn sandbox_census(
        &self,
        sandbox_ids: &std::collections::BTreeSet<String>,
    ) -> Result<Vec<String>> {
        self.sandbox_census(sandbox_ids).await
    }

    async fn finalize_prepared_claim(
        &self,
        rollback: &crate::create_allocation::CreateAllocationRollback,
        member: &super::NativePoolMember,
        journal: &dyn crate::create_allocation::PreparedClaimRollbackJournal,
    ) -> Result<Option<crate::create_allocation::CreateAllocationFinality>> {
        self.finalize_prepared_claim(rollback, member, journal)
            .await
    }

    async fn inventory_claims(&self) -> Result<Vec<NativePoolClaim>> {
        self.inventory_claims().await
    }
    fn claim_inventory_cursor(&self) -> Option<Box<dyn crate::InventoryCursor<NativePoolClaim>>> {
        Some(self.claim_inventory_cursor())
    }
    async fn reclaim_claim(&self, claim: &NativePoolClaim) -> Result<()> {
        self.reclaim_claim(claim).await
    }
    async fn cleanup_retained_home(&self, home: &HomeVolumeAttachment) -> Result<()> {
        self.cleanup_retained_home(home).await
    }
    fn plan(&self, spec: &NativePoolSpec) -> Result<super::NativePoolConfiguration> {
        self.plan(spec)
    }
    async fn configure_planned(
        &self,
        plan: &super::NativePoolConfiguration,
        replicas: u32,
    ) -> Result<NativePoolStatus> {
        self.configure_planned(plan, replicas).await
    }
    async fn inventory(&self) -> Result<Vec<NativePoolStatus>> {
        self.inventory().await
    }
    async fn resize(&self, binding: &NativePoolBinding, replicas: u32) -> Result<NativePoolStatus> {
        self.resize(binding, replicas).await
    }

    async fn claim(&self, request: &NativePoolClaimRequest) -> Result<NativePoolClaim> {
        self.claim(request).await
    }
    async fn claim_named(
        &self,
        request: &NativePoolClaimRequest,
        allocation_key: &str,
    ) -> Result<NativePoolClaim> {
        self.claim_named(request, allocation_key).await
    }
    async fn observe_claim(&self, original: &NativePoolClaim) -> Result<NativePoolClaim> {
        self.observe_claim(original).await
    }
    async fn adopt_home(&self, original: &NativePoolClaim) -> Result<HomeVolumeAttachment> {
        self.adopt_home(original).await
    }
    async fn plan_cleanup(&self, original: &NativePoolCleanup) -> Result<NativePoolCleanup> {
        self.plan_cleanup(original).await
    }
    async fn cleanup(&self, original: &NativePoolCleanup) -> Result<()> {
        self.cleanup(original).await
    }
    async fn cleanup_permanent_home(&self, original: &NativePoolCleanup) -> Result<()> {
        self.cleanup_home(original, cleanup::CleanupCause::PermanentRelease)
            .await
    }
}
