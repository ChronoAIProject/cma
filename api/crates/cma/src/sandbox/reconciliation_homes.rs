//! Reclaim late allocations using fresh warm authority before owned authority.

use futures_util::future::BoxFuture;
use layer2_core::sandbox::store::{ReconciliationHomeReservation, ReconciliationSandbox};
use layer2_core::sandbox::SandboxStoreError;
use layer2_core::SandboxId;
use layer3_adapter::{
    agent_sandbox::NativePoolClaim, HomeVolumeAttachment, HomeVolumeRequest, InventoryCursor,
    RuntimeObservation,
};
use std::{collections::VecDeque, time::Duration};
use tokio::time::Instant;

use super::{corrupt, provider_error, SandboxReconciler};
use cma_sandbox_ops::reconciliation_binding_holds::BindingResources;
use cma_sandbox_ops::reconciliation_runtime_proof::{RuntimeProof, RUNTIME_PROOF_AGE};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct OrphanLease {
    pub(super) member_instance_id: String,
    pub(super) placement_revision: u64,
    pub(super) fence: u64,
}

#[async_trait::async_trait]
pub(super) trait OrphanLeaseCheck: Send + Sync {
    /// Confirm rank zero and the exact durable claim from the current generation.
    async fn is_current(&self, lease: &OrphanLease) -> Result<bool, SandboxStoreError>;
}

type RuntimeScan = BoxFuture<'static, layer3_adapter::Result<Vec<RuntimeObservation>>>;

#[cfg(test)]
type ExactRuntimeRead =
    Box<dyn FnOnce(String) -> BoxFuture<'static, layer3_adapter::Result<bool>> + Send + Sync>;

struct PendingRuntimeScan {
    started_at: Option<Instant>,
    read: RuntimeScan,
}

pub(super) struct HomeInventory {
    lease: OrphanLease,
    custody: BindingResources,
    phase: HomeInventoryPhase,
    claims: VecDeque<NativePoolClaim>,
    homes: VecDeque<HomeVolumeAttachment>,
    runtime_scan: Option<PendingRuntimeScan>,
    runtime_proof: Option<RuntimeProof>,
    use_exact_proof: bool,
    #[cfg(test)]
    exact_runtime_read: Option<ExactRuntimeRead>,
}

enum HomeInventoryPhase {
    ListClaims(Option<Box<dyn InventoryCursor<NativePoolClaim>>>),
    ListHomes(Option<Box<dyn InventoryCursor<HomeVolumeAttachment>>>),
    Reclaim,
    Complete,
    Invalidated,
}

const EXACT_RUNTIME_READ: Duration = Duration::from_secs(4);

#[derive(Debug, Eq, PartialEq)]
pub(super) enum HomeInventoryStep {
    Yielded,
    Complete,
    AuthorityLost,
}

impl HomeInventory {
    pub(super) fn new(lease: OrphanLease, custody: BindingResources) -> Self {
        Self {
            lease,
            custody,
            phase: HomeInventoryPhase::ListClaims(None),
            claims: VecDeque::new(),
            homes: VecDeque::new(),
            runtime_scan: None,
            runtime_proof: None,
            use_exact_proof: false,
            #[cfg(test)]
            exact_runtime_read: None,
        }
    }

    #[cfg(test)]
    pub(super) fn has_runtime_proof(&self) -> bool {
        self.runtime_proof.is_some()
    }

    #[cfg(test)]
    pub(super) fn install_runtime_scan(&mut self, scan: RuntimeScan) {
        self.install_runtime_scan_at(scan, None);
    }

    #[cfg(test)]
    pub(super) fn install_runtime_scan_at(
        &mut self,
        scan: RuntimeScan,
        started_at: Option<Instant>,
    ) {
        self.runtime_scan = Some(PendingRuntimeScan {
            started_at,
            read: scan,
        });
    }

    #[cfg(test)]
    pub(super) fn install_exact_runtime_read(&mut self, read: ExactRuntimeRead) {
        self.exact_runtime_read = Some(read);
    }

    #[cfg(test)]
    pub(super) fn install_claims(&mut self, claims: Vec<NativePoolClaim>) {
        self.claims = claims.into();
    }

    /// Each turn advances one provider page or one exact candidate. Until every
    /// route has ended, the retained rows are observations only.
    pub(super) async fn advance(
        &mut self,
        reconciler: &SandboxReconciler,
        authority: &dyn OrphanLeaseCheck,
    ) -> Result<HomeInventoryStep, SandboxStoreError> {
        if matches!(self.phase, HomeInventoryPhase::Invalidated)
            || !authority.is_current(&self.lease).await?
        {
            self.phase = HomeInventoryPhase::Invalidated;
            self.claims.clear();
            self.homes.clear();
            self.runtime_scan = None;
            self.runtime_proof = None;
            return Ok(HomeInventoryStep::AuthorityLost);
        }

        match &mut self.phase {
            HomeInventoryPhase::ListClaims(cursor) => {
                if let Some(pools) = reconciler.adapter.native_pools() {
                    if cursor.is_none() {
                        *cursor = pools.claim_inventory_cursor();
                    }
                    let claims = match cursor.as_mut() {
                        Some(cursor) => cursor.advance().await.map_err(provider_error)?,
                        #[cfg(test)]
                        None if self.lease.fence == 0 => {
                            Some(pools.inventory_claims().await.map_err(provider_error)?)
                        }
                        None => {
                            return Err(SandboxStoreError::Unavailable(
                                "resumable claim inventory is unavailable".into(),
                            ))
                        }
                    };
                    let Some(claims) = claims else {
                        return Ok(HomeInventoryStep::Yielded);
                    };
                    self.claims = claims.into();
                }
                self.phase = HomeInventoryPhase::ListHomes(None);
            }
            HomeInventoryPhase::ListHomes(cursor) => {
                if let Some(homes) = reconciler.adapter.home_volumes() {
                    if cursor.is_none() {
                        *cursor = homes.inventory_cursor();
                    }
                    let homes = match cursor.as_mut() {
                        Some(cursor) => cursor.advance().await.map_err(provider_error)?,
                        #[cfg(test)]
                        None if self.lease.fence == 0 => {
                            Some(homes.inventory().await.map_err(provider_error)?)
                        }
                        None => {
                            return Err(SandboxStoreError::Unavailable(
                                "resumable home inventory is unavailable".into(),
                            ))
                        }
                    };
                    let Some(homes) = homes else {
                        return Ok(HomeInventoryStep::Yielded);
                    };
                    self.homes = homes.into();
                }
                self.phase = HomeInventoryPhase::Reclaim;
            }
            HomeInventoryPhase::Reclaim => {
                return self.reclaim_next(reconciler, authority).await;
            }
            HomeInventoryPhase::Complete => return Ok(HomeInventoryStep::Complete),
            HomeInventoryPhase::Invalidated => unreachable!("invalidated above"),
        }
        Ok(HomeInventoryStep::Yielded)
    }

    async fn reclaim_next(
        &mut self,
        reconciler: &SandboxReconciler,
        authority: &dyn OrphanLeaseCheck,
    ) -> Result<HomeInventoryStep, SandboxStoreError> {
        let claim = self.claims.front();
        let home = self.homes.front();
        let (sandbox_id, protected) = match (claim, home) {
            (Some(claim), _) => (
                &claim.request.home.sandbox_id,
                self.custody.protects_claim(claim)
                    || reconciler.binding_holds.protects_claim(claim),
            ),
            (None, Some(home)) => (
                &home.request.sandbox_id,
                self.custody.protects_home(home) || reconciler.binding_holds.protects_home(home),
            ),
            (None, None) => {
                self.phase = HomeInventoryPhase::Complete;
                return Ok(HomeInventoryStep::Complete);
            }
        };
        if protected {
            self.finish_candidate();
            return Ok(HomeInventoryStep::Yielded);
        }
        if self
            .runtime_proof
            .as_ref()
            .is_some_and(|proof| proof.candidate_expired(sandbox_id))
        {
            self.runtime_proof = None;
            self.finish_candidate();
            return Ok(HomeInventoryStep::Yielded);
        }
        let Some(proof) = self
            .runtime_proof
            .as_mut()
            .filter(|proof| proof.is_current_for(sandbox_id))
        else {
            if self
                .runtime_proof
                .as_ref()
                .is_some_and(RuntimeProof::fleet_expired)
            {
                self.use_exact_proof = true;
            }
            let sandbox_id = sandbox_id.clone();
            if let Err(error) = self
                .refresh_runtime_proof(reconciler, sandbox_id.clone())
                .await
            {
                if !self.use_exact_proof {
                    return Err(error);
                }
                tracing::warn!(%sandbox_id, %error, "retaining storage after an indeterminate runtime lookup");
                self.finish_candidate();
            }
            return Ok(HomeInventoryStep::Yielded);
        };
        let guard = (&self.lease, authority);
        let finished = match (claim, home) {
            (Some(claim), _) => reconciler.reclaim_claim(claim, guard, proof).await?,
            (None, Some(home)) => reconciler.reclaim_home(home, guard, proof).await?,
            (None, None) => unreachable!("candidate was selected above"),
        };
        if finished {
            proof.consume();
        } else {
            // The provider will list the deferred item again on the next sweep.
            // A slow custody check must not pin the other inventory candidates.
            self.use_exact_proof = true;
            self.runtime_proof = None;
        }
        self.finish_candidate();
        Ok(HomeInventoryStep::Yielded)
    }

    fn finish_candidate(&mut self) {
        if self.claims.pop_front().is_none() {
            self.homes.pop_front();
        }
    }

    async fn refresh_runtime_proof(
        &mut self,
        reconciler: &SandboxReconciler,
        sandbox_id: String,
    ) -> Result<(), SandboxStoreError> {
        if self.use_exact_proof {
            let started_at = Instant::now();
            #[cfg(not(test))]
            let read = reconciler.adapter.runtime_exists_for_sandbox(&sandbox_id);
            #[cfg(test)]
            let read = match self.exact_runtime_read.take() {
                Some(fixture_read) => fixture_read(sandbox_id.clone()),
                None => reconciler.adapter.runtime_exists_for_sandbox(&sandbox_id),
            };
            let present = tokio::time::timeout(EXACT_RUNTIME_READ, read)
                .await
                .map_err(|_| {
                    SandboxStoreError::Unavailable("exact runtime lookup deadline exceeded".into())
                })?
                .map_err(provider_error)?;
            self.runtime_proof = Some(RuntimeProof::for_candidate(sandbox_id, present, started_at));
            return Ok(());
        }
        // The provider's future owns its pagination progress. Store it before
        // polling so an expired scheduling slice cannot restart the inventory.
        let scan = self.runtime_scan.get_or_insert_with(|| {
            let adapter = reconciler.adapter.clone();
            PendingRuntimeScan {
                started_at: None,
                read: Box::pin(async move { adapter.runtime_inventory().await }),
            }
        });
        let started_at = *scan.started_at.get_or_insert_with(Instant::now);
        let runtime = scan.read.as_mut().await;
        self.runtime_scan = None;
        let runtime = runtime.map_err(provider_error)?;
        self.custody.include_runtime_aliases(&runtime);
        if Instant::now() < started_at + RUNTIME_PROOF_AGE {
            self.runtime_proof = Some(RuntimeProof::new(runtime, started_at));
        } else {
            self.runtime_proof = None;
            self.use_exact_proof = true;
        }
        Ok(())
    }
}

type CleanupGuard<'a> = (&'a OrphanLease, &'a dyn OrphanLeaseCheck);

async fn require_leader(guard: CleanupGuard<'_>) -> Result<(), SandboxStoreError> {
    if guard.1.is_current(guard.0).await? {
        Ok(())
    } else {
        Err(SandboxStoreError::Conflict)
    }
}

impl SandboxReconciler {
    #[cfg(test)]
    pub(super) async fn reconcile_home(
        &self,
        observed: &HomeVolumeAttachment,
    ) -> Result<(), SandboxStoreError> {
        self.reclaim_home(
            observed,
            (&fixture_guard::LEASE, &fixture_guard::Confirmed),
            &RuntimeProof::new(Vec::new(), Instant::now()),
        )
        .await
        .map(|_| ())
    }

    async fn reclaim_home(
        &self,
        observed: &HomeVolumeAttachment,
        guard: CleanupGuard<'_>,
        proof: &RuntimeProof,
    ) -> Result<bool, SandboxStoreError> {
        let Some(homes) = self.adapter.home_volumes() else {
            return Ok(true);
        };
        observed
            .validate_for(&observed.request.sandbox_id)
            .map_err(provider_error)?;
        if self.binding_holds.protects_home(observed)
            || proof.protects(&observed.request.sandbox_id)
        {
            return Ok(true);
        }
        let pools = self
            .adapter
            .native_pools_for_home(&observed.request)
            .map_err(provider_error)?;
        if !self.home_is_orphaned(&observed.request).await?
            || self.binding_holds.protects_home(observed)
        {
            return Ok(true);
        }
        if let Some(pools) = pools {
            require_leader(guard).await?;
            if self.binding_holds.protects_home(observed) {
                return Ok(true);
            }
            if !proof.is_current_for(&observed.request.sandbox_id) {
                return Ok(false);
            }
            pools
                .cleanup_retained_home(observed)
                .await
                .map_err(provider_error)?;
            // Native finality can take long enough for a new custodian to appear.
            if !self.home_is_orphaned(&observed.request).await?
                || self.binding_holds.protects_home(observed)
            {
                return Ok(true);
            }
        }
        require_leader(guard).await?;
        if self.binding_holds.protects_home(observed) {
            return Ok(true);
        }
        if !proof.is_current_for(&observed.request.sandbox_id) {
            return Ok(false);
        }
        homes
            .remove(&observed.request, Some(&observed.receipt))
            .await
            .map_err(provider_error)?;
        Ok(true)
    }

    async fn reclaim_claim(
        &self,
        claim: &NativePoolClaim,
        guard: CleanupGuard<'_>,
        proof: &RuntimeProof,
    ) -> Result<bool, SandboxStoreError> {
        let request = &claim.request.home;
        let id = SandboxId(request.sandbox_id.clone());
        if self.binding_holds.protects_claim(claim) || proof.protects(&request.sandbox_id) {
            return Ok(true);
        }
        match self.store.unowned_home_reservation(&id).await? {
            ReconciliationHomeReservation::Held => return Ok(true),
            ReconciliationHomeReservation::Present(home)
                if !home.released
                    && (home.native_pool.as_ref().is_some_and(|native| {
                        !native.cleaned && native.request == claim.request
                    }) || home
                        .retained_native_claim()
                        .is_some_and(|retained| retained == claim)) =>
            {
                return Ok(true)
            }
            _ => {}
        }
        let owner = self
            .adapter
            .native_pools_for_home(request)
            .map_err(provider_error)?
            .ok_or_else(|| corrupt("native claim belongs to another home authority"))?;
        if !self.home_is_orphaned(request).await? || self.binding_holds.protects_claim(claim) {
            return Ok(true);
        }
        require_leader(guard).await?;
        if self.binding_holds.protects_claim(claim) {
            return Ok(true);
        }
        if !proof.is_current_for(&request.sandbox_id) {
            return Ok(false);
        }
        owner.reclaim_claim(claim).await.map_err(provider_error)?;
        Ok(true)
    }

    async fn home_is_orphaned(
        &self,
        request: &HomeVolumeRequest,
    ) -> Result<bool, SandboxStoreError> {
        // A warm-to-owned transfer publishes the Sandbox atomically. Read the
        // warm side first so a concurrent transfer cannot appear absent twice.
        if self.store.unowned_home_authority(request).await? {
            return Ok(false);
        }
        let id = SandboxId(request.sandbox_id.clone());
        Ok(matches!(
            self.store.reconciliation_sandbox(&id).await?,
            ReconciliationSandbox::Missing
        ))
    }
}

#[cfg(test)]
mod fixture_guard {
    use super::*;

    pub(super) static LEASE: OrphanLease = OrphanLease {
        member_instance_id: String::new(),
        placement_revision: 0,
        fence: 0,
    };

    pub(super) struct Confirmed;

    #[async_trait::async_trait]
    impl OrphanLeaseCheck for Confirmed {
        async fn is_current(&self, _: &OrphanLease) -> Result<bool, SandboxStoreError> {
            Ok(true)
        }
    }

    #[tokio::test(start_paused = true)]
    async fn completed_inventory_expires_from_the_first_page() {
        let started = Instant::now();
        tokio::time::advance(RUNTIME_PROOF_AGE - Duration::from_secs(1)).await;
        let proof = RuntimeProof::new(Vec::new(), started);
        assert!(proof.is_current_for("fixture"));
        tokio::time::advance(Duration::from_secs(1)).await;
        assert!(!proof.is_current_for("fixture"));
    }
}
