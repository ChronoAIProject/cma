use super::{
    cleanup, AgentSandboxPools, NativePoolBinding, NativePoolClaim, NativePoolClaimRequest,
    NativePoolCleanup, NativePoolSpec, NativePoolStatus, Result,
};
use crate::HomeVolumeAttachment;

/// Native pool effects exposed to durable control-plane workers and operators.
#[async_trait::async_trait]
pub trait NativePoolControl: Send + Sync {
    /// Prove that a prepared Create's original Claim, its assigned member and
    /// every owned Pod are gone. Home storage stays with the caller's outbox.
    // formal: no decision — Return the original fixed unsupported prepared Claim rollback refusal.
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

    // formal: no decision — Return the original fixed unsupported native Claim inventory refusal.
    async fn inventory_claims(&self) -> Result<Vec<NativePoolClaim>> {
        Err(cma_sandbox_contract::error::AdapterError::Unsupported(
            "native claim inventory is unavailable".into(),
        ))
    }
    // formal: no decision — Return the original absent inventory cursor.
    fn claim_inventory_cursor(&self) -> Option<Box<dyn crate::InventoryCursor<NativePoolClaim>>> {
        None
    }
    // formal: no decision — Return the original fixed unsupported native Claim reclamation refusal.
    async fn reclaim_claim(&self, _claim: &NativePoolClaim) -> Result<()> {
        Err(cma_sandbox_contract::error::AdapterError::Unsupported(
            "native claim reclamation is unavailable".into(),
        ))
    }
    // formal: no decision — Return the original fixed unsupported native Home finality refusal.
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
    // formal: no decision — Return the original fixed unsupported named native Claim refusal.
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
    // formal: no decision — Forward the original retained plan to the implementation’s cleanup method.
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
    // formal: no decision — Return the original fixed unsupported native Sandbox census refusal.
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

    // formal: no decision — Delegate to the existing inherent method with its original inputs and result.
    async fn sandbox_census(
        &self,
        sandbox_ids: &std::collections::BTreeSet<String>,
    ) -> Result<Vec<String>> {
        self.sandbox_census(sandbox_ids).await
    }

    // formal: no decision — Delegate to the existing inherent method with its original inputs and result.
    async fn finalize_prepared_claim(
        &self,
        rollback: &crate::create_allocation::CreateAllocationRollback,
        member: &super::NativePoolMember,
        journal: &dyn crate::create_allocation::PreparedClaimRollbackJournal,
    ) -> Result<Option<crate::create_allocation::CreateAllocationFinality>> {
        self.finalize_prepared_claim(rollback, member, journal)
            .await
    }

    // formal: no decision — Delegate to the existing inherent method with its original inputs and result.
    async fn inventory_claims(&self) -> Result<Vec<NativePoolClaim>> {
        self.inventory_claims().await
    }
    // formal: no decision — Wrap the original concrete inventory cursor as present.
    fn claim_inventory_cursor(&self) -> Option<Box<dyn crate::InventoryCursor<NativePoolClaim>>> {
        Some(self.claim_inventory_cursor())
    }
    // formal: no decision — Delegate to the existing inherent method with its original inputs and result.
    async fn reclaim_claim(&self, claim: &NativePoolClaim) -> Result<()> {
        self.reclaim_claim(claim).await
    }
    // formal: no decision — Delegate to the existing inherent method with its original inputs and result.
    async fn cleanup_retained_home(&self, home: &HomeVolumeAttachment) -> Result<()> {
        self.cleanup_retained_home(home).await
    }
    // formal: no decision — Delegate to the existing inherent method with its original inputs and result.
    fn plan(&self, spec: &NativePoolSpec) -> Result<super::NativePoolConfiguration> {
        self.plan(spec)
    }
    // formal: no decision — Delegate to the existing inherent method with its original inputs and result.
    async fn configure_planned(
        &self,
        plan: &super::NativePoolConfiguration,
        replicas: u32,
    ) -> Result<NativePoolStatus> {
        self.configure_planned(plan, replicas).await
    }
    // formal: no decision — Delegate to the existing inherent method with its original inputs and result.
    async fn inventory(&self) -> Result<Vec<NativePoolStatus>> {
        self.inventory().await
    }
    // formal: no decision — Delegate to the existing inherent method with its original inputs and result.
    async fn resize(&self, binding: &NativePoolBinding, replicas: u32) -> Result<NativePoolStatus> {
        self.resize(binding, replicas).await
    }

    // formal: no decision — Delegate to the existing inherent method with its original inputs and result.
    async fn claim(&self, request: &NativePoolClaimRequest) -> Result<NativePoolClaim> {
        self.claim(request).await
    }
    // formal: no decision — Delegate to the existing inherent method with its original inputs and result.
    async fn claim_named(
        &self,
        request: &NativePoolClaimRequest,
        allocation_key: &str,
    ) -> Result<NativePoolClaim> {
        self.claim_named(request, allocation_key).await
    }
    // formal: no decision — Delegate to the existing inherent method with its original inputs and result.
    async fn observe_claim(&self, original: &NativePoolClaim) -> Result<NativePoolClaim> {
        self.observe_claim(original).await
    }
    // formal: no decision — Delegate to the existing inherent method with its original inputs and result.
    async fn adopt_home(&self, original: &NativePoolClaim) -> Result<HomeVolumeAttachment> {
        self.adopt_home(original).await
    }
    // formal: no decision — Delegate to the existing inherent method with its original inputs and result.
    async fn plan_cleanup(&self, original: &NativePoolCleanup) -> Result<NativePoolCleanup> {
        self.plan_cleanup(original).await
    }
    // formal: no decision — Delegate to the existing inherent method with its original inputs and result.
    async fn cleanup(&self, original: &NativePoolCleanup) -> Result<()> {
        self.cleanup(original).await
    }
    // formal: no decision — Forward the original plan with the existing permanent-release cause.
    async fn cleanup_permanent_home(&self, original: &NativePoolCleanup) -> Result<()> {
        self.cleanup_home(original, cleanup::CleanupCause::PermanentRelease)
            .await
    }
}
