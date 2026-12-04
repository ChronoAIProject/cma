use super::ColdPoolHold;
use super::{
    AgentSandboxPools, NativePoolBinding, NativePoolClaim, NativePoolClaimRequest,
    NativePoolCleanup, NativePoolConfiguration, NativePoolSpec, NativePoolStatus, Result,
};
use super::{ColdPoolMutation, ColdPoolOperation, ColdPoolResponse};
use crate::HomeVolumeAttachment;

/// Durable allocation evidence for a fenced spare drain.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct NativePoolDrain {
    pub homes: Vec<HomeVolumeAttachment>,
    pub claims: Vec<NativePoolClaim>,
    /// Assigned Claims whose terminal Sandbox can no longer need the absent pair.
    pub terminal_claim_uids: std::collections::BTreeSet<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NativePoolDrainStatus {
    Confirmed,
    Pending,
}

/// Outcome of attempting to delete retired immutable pool definitions.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NativePoolRetirement {
    Removed,
    PendingDeletion,
    PendingDrain,
}

/// Recheck revocable control-plane authority immediately before a cold-pool mutation.
#[async_trait::async_trait]
pub trait ColdPoolMutationGuard: Send + Sync {
    async fn allows(&self, binding: &NativePoolBinding) -> Result<bool>;

    /// Elect and record the exact provider request before returning a single-send key.
    async fn admit_dispatch(
        &self,
        binding: &NativePoolBinding,
        operation: ColdPoolOperation,
        namespace: &str,
        resource_version: &str,
    ) -> Result<Option<String>>;

    async fn observe(
        &self,
        _: &NativePoolBinding,
        _: &ColdPoolMutation,
        response: ColdPoolResponse,
    ) -> Result<bool> {
        Ok((200..300).contains(&response.status))
    }

    async fn marker_confirmed(&self, _: &NativePoolBinding) -> Result<bool> {
        Ok(true)
    }

    async fn confirm_absence(&self, _: &NativePoolBinding, _: ColdPoolOperation) -> Result<bool> {
        Ok(true)
    }
}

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
        Err(crate::AdapterError::Unsupported(
            "prepared Claim rollback is unavailable".into(),
        ))
    }

    async fn cold_pool_discovery(
        &self,
        _bindings: &[NativePoolBinding],
        _created_before: i64,
    ) -> Result<Vec<Option<ColdPoolHold>>> {
        Err(crate::AdapterError::Unsupported(
            "cold pool discovery is unavailable".into(),
        ))
    }

    async fn cold_pool_hold(
        &self,
        _binding: &NativePoolBinding,
        _created_before: i64,
        _resuming: bool,
    ) -> Result<Option<ColdPoolHold>> {
        Err(crate::AdapterError::Unsupported(
            "cold pool retirement is unavailable".into(),
        ))
    }

    async fn begin_cold_retirement(
        &self,
        _binding: &NativePoolBinding,
        _created_before: i64,
        _guard: &dyn ColdPoolMutationGuard,
    ) -> Result<bool> {
        Err(crate::AdapterError::Unsupported(
            "cold pool retirement is unavailable".into(),
        ))
    }

    async fn retire_cold_pool_outcome(
        &self,
        _binding: &NativePoolBinding,
        _guard: &dyn ColdPoolMutationGuard,
    ) -> Result<NativePoolRetirement> {
        Err(crate::AdapterError::Unsupported(
            "cold pool retirement is unavailable".into(),
        ))
    }

    /// Freeze new admission before the caller rechecks its durable allocations.
    async fn begin_retirement(&self, _binding: &NativePoolBinding) -> Result<()> {
        Err(crate::AdapterError::Unsupported(
            "native pool retirement is unavailable".into(),
        ))
    }
    /// Read the exact recorded pool name for display after a confirmed drain.
    async fn retirement_pool_absent(&self, _binding: &NativePoolBinding) -> Result<bool> {
        Err(crate::AdapterError::Unsupported(
            "native retirement pool absence observation is unavailable".into(),
        ))
    }
    /// Drain spare capacity after the marker and a fresh complete durable scan.
    /// Retained homes may still block final definition retirement.
    async fn drain_pool(
        &self,
        _binding: &NativePoolBinding,
        _evidence: &NativePoolDrain,
    ) -> Result<()> {
        Err(crate::AdapterError::Unsupported(
            "native pool drain is unavailable".into(),
        ))
    }
    /// Request guarded spare deletion and report whether the provider has confirmed it.
    async fn request_spare_drain(
        &self,
        binding: &NativePoolBinding,
        evidence: &NativePoolDrain,
    ) -> Result<NativePoolDrainStatus> {
        self.drain_pool(binding, evidence)
            .await
            .map(|()| NativePoolDrainStatus::Confirmed)
    }
    /// Called only after the durable admission barrier and guarded drain.
    /// False means controller drain or definition deletion is pending.
    async fn retire_pool(
        &self,
        _binding: &NativePoolBinding,
        _retained_homes: &[HomeVolumeAttachment],
    ) -> Result<bool> {
        Err(crate::AdapterError::Unsupported(
            "native pool retirement is unavailable".into(),
        ))
    }
    /// Distinguish pending foreground garbage collection from pending spare
    /// drain so callers do not attempt to patch a terminating pool.
    async fn retire_pool_outcome(
        &self,
        binding: &NativePoolBinding,
        retained_homes: &[HomeVolumeAttachment],
    ) -> Result<NativePoolRetirement> {
        if self.retire_pool(binding, retained_homes).await? {
            Ok(NativePoolRetirement::Removed)
        } else {
            Ok(NativePoolRetirement::PendingDrain)
        }
    }
    /// Recover the exact original binding, or prove its definitions and dependants absent.
    async fn recover_retirement_binding(
        &self,
        plan: &NativePoolConfiguration,
    ) -> Result<Option<NativePoolBinding>> {
        let mut matches = self
            .inventory()
            .await?
            .into_iter()
            .map(|status| status.binding)
            .filter(|binding| {
                binding.config_sha256 == plan.config_sha256
                    && binding.spec == plan.spec
                    && binding.pod_policy == plan.pod_policy
            });
        let binding = matches.next().ok_or_else(|| {
            crate::AdapterError::Unsupported("native retirement absence is unavailable".into())
        })?;
        if matches.next().is_some() {
            return Err(crate::AdapterError::Rejected(
                "native retirement binding is ambiguous".into(),
            ));
        }
        Ok(Some(binding))
    }

    async fn inventory_claims(&self) -> Result<Vec<NativePoolClaim>> {
        Err(crate::AdapterError::Unsupported(
            "native claim inventory is unavailable".into(),
        ))
    }
    fn claim_inventory_cursor(&self) -> Option<Box<dyn crate::InventoryCursor<NativePoolClaim>>> {
        None
    }
    async fn reclaim_claim(&self, _claim: &NativePoolClaim) -> Result<()> {
        Err(crate::AdapterError::Unsupported(
            "native claim reclamation is unavailable".into(),
        ))
    }
    async fn cleanup_retained_home(&self, _home: &HomeVolumeAttachment) -> Result<()> {
        Err(crate::AdapterError::Unsupported(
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
    /// Observe the one immutable plan without creating or resizing its provider resources.
    async fn observe_planned_pool(
        &self,
        configuration: &NativePoolConfiguration,
        _target: &super::NativePoolTarget,
        _fenced: bool,
    ) -> Result<Option<NativePoolStatus>> {
        let mut matching = self.inventory().await?.into_iter().filter(|status| {
            status.binding.spec == configuration.spec
                && status.binding.pod_policy == configuration.pod_policy
                && status.binding.config_sha256 == configuration.config_sha256
        });
        let found = matching.next();
        if matching.next().is_some() {
            return Err(crate::AdapterError::Rejected(
                "native pool plan is ambiguous".into(),
            ));
        }
        Ok(found)
    }
    /// Read the exact pool and its admission barrier from the provider.
    async fn observe_admitting_pool(
        &self,
        _binding: &NativePoolBinding,
        _target: &super::NativePoolTarget,
        _fenced: bool,
    ) -> Result<NativePoolStatus> {
        Err(crate::AdapterError::Unsupported(
            "native pool admission observation is unavailable".into(),
        ))
    }
    async fn resize(&self, binding: &NativePoolBinding, replicas: u32) -> Result<NativePoolStatus>;
    /// Apply the original durable target generation, retaining it across retries.
    /// A provider without receiver fencing cannot serve replica-mode resizing.
    async fn resize_fenced(
        &self,
        _binding: &NativePoolBinding,
        _target: &super::NativePoolTarget,
    ) -> Result<NativePoolStatus> {
        Err(crate::AdapterError::Unsupported(
            "native pool target fencing is unavailable".into(),
        ))
    }
    /// Apply a revision authorized by an explicit operator resize.
    async fn resize_operator_fenced(
        &self,
        binding: &NativePoolBinding,
        target: &super::NativePoolTarget,
    ) -> Result<NativePoolStatus> {
        self.resize_fenced(binding, target).await
    }
    async fn claim(&self, request: &NativePoolClaimRequest) -> Result<NativePoolClaim>;
    /// Claim using the allocation key derived by the control plane.
    async fn claim_named(
        &self,
        _request: &NativePoolClaimRequest,
        _allocation_key: &str,
    ) -> Result<NativePoolClaim> {
        Err(crate::AdapterError::Unsupported(
            "named native pool claims are unavailable".into(),
        ))
    }
    async fn observe_claim(&self, original: &NativePoolClaim) -> Result<NativePoolClaim>;
    async fn adopt_home(&self, original: &NativePoolClaim) -> Result<HomeVolumeAttachment>;
    async fn plan_cleanup(&self, original: &NativePoolCleanup) -> Result<NativePoolCleanup>;
    async fn cleanup(&self, original: &NativePoolCleanup) -> Result<()>;
    /// Every Claim, member Sandbox, Pod and PVC still attributed to these CMA
    /// Sandboxes, from complete listings of each kind.
    async fn sandbox_census(
        &self,
        _sandbox_ids: &std::collections::BTreeSet<String>,
    ) -> Result<Vec<String>> {
        Err(crate::AdapterError::Unsupported(
            "native Sandbox census is unavailable".into(),
        ))
    }
}

#[async_trait::async_trait]
impl NativePoolControl for AgentSandboxPools {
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

    async fn cold_pool_discovery(
        &self,
        bindings: &[NativePoolBinding],
        created_before: i64,
    ) -> Result<Vec<Option<ColdPoolHold>>> {
        self.cold_pool_discovery(bindings, created_before).await
    }

    async fn cold_pool_hold(
        &self,
        binding: &NativePoolBinding,
        created_before: i64,
        resuming: bool,
    ) -> Result<Option<ColdPoolHold>> {
        self.cold_pool_hold(binding, created_before, resuming).await
    }

    async fn begin_cold_retirement(
        &self,
        binding: &NativePoolBinding,
        created_before: i64,
        guard: &dyn ColdPoolMutationGuard,
    ) -> Result<bool> {
        self.begin_cold_retirement(binding, created_before, guard)
            .await
    }

    async fn retire_cold_pool_outcome(
        &self,
        binding: &NativePoolBinding,
        guard: &dyn ColdPoolMutationGuard,
    ) -> Result<NativePoolRetirement> {
        self.retire_cold_pool_outcome(binding, guard).await
    }

    async fn begin_retirement(&self, binding: &NativePoolBinding) -> Result<()> {
        self.begin_retirement(binding).await
    }
    async fn retirement_pool_absent(&self, binding: &NativePoolBinding) -> Result<bool> {
        self.retirement_pool_absent(binding).await
    }
    async fn drain_pool(
        &self,
        binding: &NativePoolBinding,
        evidence: &NativePoolDrain,
    ) -> Result<()> {
        self.drain_pool(binding, &evidence.homes, &evidence.claims)
            .await
    }
    async fn request_spare_drain(
        &self,
        binding: &NativePoolBinding,
        evidence: &NativePoolDrain,
    ) -> Result<NativePoolDrainStatus> {
        self.request_spare_drain_with_evidence(
            binding,
            &evidence.homes,
            &evidence.claims,
            &evidence.terminal_claim_uids,
        )
        .await
    }
    async fn retire_pool(
        &self,
        binding: &NativePoolBinding,
        retained_homes: &[HomeVolumeAttachment],
    ) -> Result<bool> {
        self.retire_pool(binding, retained_homes).await
    }
    async fn retire_pool_outcome(
        &self,
        binding: &NativePoolBinding,
        retained_homes: &[HomeVolumeAttachment],
    ) -> Result<NativePoolRetirement> {
        self.retire_pool_outcome(binding, retained_homes).await
    }
    async fn recover_retirement_binding(
        &self,
        plan: &NativePoolConfiguration,
    ) -> Result<Option<NativePoolBinding>> {
        self.recover_retirement_binding(plan).await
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
    async fn observe_planned_pool(
        &self,
        configuration: &NativePoolConfiguration,
        target: &super::NativePoolTarget,
        fenced: bool,
    ) -> Result<Option<NativePoolStatus>> {
        self.observe_planned_pool(configuration, target, fenced)
            .await
    }
    async fn observe_admitting_pool(
        &self,
        binding: &NativePoolBinding,
        target: &super::NativePoolTarget,
        fenced: bool,
    ) -> Result<NativePoolStatus> {
        self.observe_admitting_pool(binding, target, fenced).await
    }
    async fn resize(&self, binding: &NativePoolBinding, replicas: u32) -> Result<NativePoolStatus> {
        self.resize(binding, replicas).await
    }
    async fn resize_fenced(
        &self,
        binding: &NativePoolBinding,
        target: &super::NativePoolTarget,
    ) -> Result<NativePoolStatus> {
        self.resize_fenced(binding, target).await
    }
    async fn resize_operator_fenced(
        &self,
        binding: &NativePoolBinding,
        target: &super::NativePoolTarget,
    ) -> Result<NativePoolStatus> {
        self.resize_operator_fenced(binding, target).await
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
}
