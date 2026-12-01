//! Reclaim late allocations using fresh warm authority before owned authority.

use futures_util::future::BoxFuture;
use layer2_core::sandbox::store::{ReconciliationHomeReservation, ReconciliationSandbox};
use layer2_core::sandbox::SandboxStoreError;
use layer2_core::SandboxId;
use layer3_adapter::{
    agent_sandbox::NativePoolClaim, HomeVolumeAttachment, HomeVolumeRequest, InventoryCursor,
    RuntimeObservation,
};
use std::{
    collections::{HashSet, VecDeque},
    time::Duration,
};
use tokio::time::Instant;

use super::{binding_holds::BindingResources, corrupt, provider_error, SandboxReconciler};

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

const RUNTIME_PROOF_AGE: Duration = Duration::from_secs(5);
const RELEASES_PER_PROOF: usize = 32;

struct RuntimeProof {
    live_sandboxes: HashSet<String>,
    exact_sandbox: Option<String>,
    valid_until: Instant,
    remaining: usize,
}

impl RuntimeProof {
    fn new(runtimes: Vec<RuntimeObservation>, started_at: Instant) -> Self {
        Self {
            live_sandboxes: runtimes
                .into_iter()
                .map(|runtime| runtime.sandbox_id)
                .collect(),
            exact_sandbox: None,
            valid_until: started_at + RUNTIME_PROOF_AGE,
            remaining: RELEASES_PER_PROOF,
        }
    }

    fn for_candidate(sandbox_id: String, present: bool, started_at: Instant) -> Self {
        let live_sandboxes = if present {
            HashSet::from([sandbox_id.clone()])
        } else {
            HashSet::new()
        };
        Self {
            live_sandboxes,
            exact_sandbox: Some(sandbox_id),
            valid_until: started_at + RUNTIME_PROOF_AGE,
            remaining: 1,
        }
    }

    fn is_current_for(&self, sandbox_id: &str) -> bool {
        self.remaining != 0
            && Instant::now() < self.valid_until
            && self
                .exact_sandbox
                .as_deref()
                .is_none_or(|exact| exact == sandbox_id)
    }
}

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
        self.runtime_scan = Some(PendingRuntimeScan {
            started_at: None,
            read: scan,
        });
    }

    #[cfg(test)]
    pub(super) fn install_exact_runtime_read(&mut self, read: ExactRuntimeRead) {
        self.exact_runtime_read = Some(read);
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
                if let Some(claim) = self.claims.front() {
                    if !self.custody.protects_claim(claim) {
                        reconciler
                            .reclaim_claim(claim, (&self.lease, authority))
                            .await?;
                    }
                    self.claims.pop_front();
                } else if let Some(home) = self.homes.front() {
                    if self.custody.protects_home(home) {
                        self.homes.pop_front();
                        return Ok(HomeInventoryStep::Yielded);
                    }
                    if self
                        .runtime_proof
                        .as_ref()
                        .is_none_or(|proof| !proof.is_current_for(&home.request.sandbox_id))
                    {
                        if self.runtime_proof.as_ref().is_some_and(|proof| {
                            proof.exact_sandbox.is_none() && Instant::now() >= proof.valid_until
                        }) {
                            self.use_exact_proof = true;
                        }
                        let sandbox_id = home.request.sandbox_id.clone();
                        self.refresh_runtime_proof(reconciler, sandbox_id).await?;
                        return Ok(HomeInventoryStep::Yielded);
                    }
                    let proof = self.runtime_proof.as_mut().expect("fresh runtime proof");
                    if reconciler
                        .reclaim_home(home, (&self.lease, authority), proof)
                        .await?
                    {
                        proof.remaining -= 1;
                        self.homes.pop_front();
                    }
                } else {
                    self.phase = HomeInventoryPhase::Complete;
                    return Ok(HomeInventoryStep::Complete);
                }
            }
            HomeInventoryPhase::Complete => return Ok(HomeInventoryStep::Complete),
            HomeInventoryPhase::Invalidated => unreachable!("invalidated above"),
        }
        Ok(HomeInventoryStep::Yielded)
    }

    async fn refresh_runtime_proof(
        &mut self,
        reconciler: &SandboxReconciler,
        sandbox_id: String,
    ) -> Result<(), SandboxStoreError> {
        if self.use_exact_proof {
            let started_at = Instant::now();
            let read = reconciler.adapter.runtime_exists_for_sandbox(&sandbox_id);
            #[cfg(test)]
            let read = match self.exact_runtime_read.take() {
                Some(fixture_read) => fixture_read(sandbox_id.clone()),
                None => read,
            };
            let present = tokio::time::timeout(RUNTIME_PROOF_AGE, read)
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
            || proof.live_sandboxes.contains(&observed.request.sandbox_id)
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
    ) -> Result<(), SandboxStoreError> {
        let request = &claim.request.home;
        let id = SandboxId(request.sandbox_id.clone());
        if self.binding_holds.protects_claim(claim) {
            return Ok(());
        }
        match self.store.unowned_home_reservation(&id).await? {
            ReconciliationHomeReservation::Held => return Ok(()),
            ReconciliationHomeReservation::Present(home)
                if !home.released
                    && home.native_pool.as_ref().is_some_and(|native| {
                        !native.cleaned && native.request == claim.request
                    }) =>
            {
                return Ok(())
            }
            _ => {}
        }
        let owner = self
            .adapter
            .native_pools_for_home(request)
            .map_err(provider_error)?
            .ok_or_else(|| corrupt("native claim belongs to another home authority"))?;
        if !self.home_is_orphaned(request).await? || self.binding_holds.protects_claim(claim) {
            return Ok(());
        }
        require_leader(guard).await?;
        owner.reclaim_claim(claim).await.map_err(provider_error)?;
        Ok(())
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

// Historical overlap fixtures exercise effect custody independently of rank.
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
