//! Reclaim late allocations using fresh warm authority before owned authority.

use layer2_core::sandbox::store::{ReconciliationHomeReservation, ReconciliationSandbox};
use layer2_core::sandbox::SandboxStoreError;
use layer2_core::SandboxId;
use layer3_adapter::{
    agent_sandbox::NativePoolClaim, HomeVolumeAttachment, HomeVolumeRequest, InventoryCursor,
};
use std::collections::VecDeque;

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

pub(super) struct HomeInventory {
    lease: OrphanLease,
    custody: BindingResources,
    phase: HomeInventoryPhase,
    claims: VecDeque<NativePoolClaim>,
    homes: VecDeque<HomeVolumeAttachment>,
}

enum HomeInventoryPhase {
    ListClaims(Option<Box<dyn InventoryCursor<NativePoolClaim>>>),
    ListHomes(Option<Box<dyn InventoryCursor<HomeVolumeAttachment>>>),
    Reclaim,
    Complete,
    Invalidated,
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
        }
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
            return Ok(HomeInventoryStep::AuthorityLost);
        }

        match &mut self.phase {
            HomeInventoryPhase::ListClaims(cursor) => {
                if let Some(pools) = reconciler.adapter.native_pools() {
                    if cursor.is_none() {
                        *cursor = pools.claim_inventory_cursor();
                    }
                    let cursor = cursor.as_mut().ok_or_else(|| {
                        SandboxStoreError::Unavailable(
                            "resumable claim inventory is unavailable".into(),
                        )
                    })?;
                    let Some(claims) = cursor.advance().await.map_err(provider_error)? else {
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
                    let cursor = cursor.as_mut().ok_or_else(|| {
                        SandboxStoreError::Unavailable(
                            "resumable home inventory is unavailable".into(),
                        )
                    })?;
                    let Some(homes) = cursor.advance().await.map_err(provider_error)? else {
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
                    if !self.custody.protects_home(home) {
                        reconciler
                            .reclaim_home(home, (&self.lease, authority))
                            .await?;
                    }
                    self.homes.pop_front();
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
        self.reclaim_home(observed, (&fixture_guard::LEASE, &fixture_guard::Confirmed))
            .await
    }

    async fn reclaim_home(
        &self,
        observed: &HomeVolumeAttachment,
        guard: CleanupGuard<'_>,
    ) -> Result<(), SandboxStoreError> {
        let Some(homes) = self.adapter.home_volumes() else {
            return Ok(());
        };
        observed
            .validate_for(&observed.request.sandbox_id)
            .map_err(provider_error)?;
        if self.binding_holds.protects_home(observed) {
            return Ok(());
        }
        require_leader(guard).await?;
        // A delayed provision can have finished after deletion was recorded.
        // Let runtime reconciliation remove it before requesting disk release.
        if self
            .adapter
            .runtime_inventory()
            .await
            .map_err(provider_error)?
            .iter()
            .any(|runtime| runtime.sandbox_id == observed.request.sandbox_id)
        {
            return Ok(());
        }
        let pools = self
            .adapter
            .native_pools_for_home(&observed.request)
            .map_err(provider_error)?;
        if !self.home_is_orphaned(&observed.request).await?
            || self.binding_holds.protects_home(observed)
        {
            return Ok(());
        }
        if let Some(pools) = pools {
            require_leader(guard).await?;
            pools
                .cleanup_retained_home(observed)
                .await
                .map_err(provider_error)?;
            // Native finality can take long enough for a new custodian to appear.
            if !self.home_is_orphaned(&observed.request).await?
                || self.binding_holds.protects_home(observed)
            {
                return Ok(());
            }
        }
        require_leader(guard).await?;
        homes
            .remove(&observed.request, Some(&observed.receipt))
            .await
            .map_err(provider_error)?;
        Ok(())
    }

    #[cfg(test)]
    pub(super) async fn reconcile_native_claim(
        &self,
        claim: &NativePoolClaim,
    ) -> Result<(), SandboxStoreError> {
        self.reclaim_claim(claim, (&fixture_guard::LEASE, &fixture_guard::Confirmed))
            .await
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
}

#[cfg(test)]
pub(super) mod inventory_fixture {
    use layer3_adapter::{
        HomeVolumeAttachment, HomeVolumePolicy, HomeVolumeReceipt, HomeVolumeRequest,
        HomeVolumeScope, HomeVolumeStore, InventoryCursor,
    };
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    #[derive(Clone, Copy)]
    pub(crate) enum InventoryFailure {
        Deadline,
        Corrupt,
    }

    #[derive(Clone)]
    pub(crate) struct Homes {
        scope: HomeVolumeScope,
        pub(crate) rows: Vec<HomeVolumeAttachment>,
        pub(crate) calls: Arc<Mutex<Vec<usize>>>,
        pub(crate) removed: Arc<Mutex<Vec<String>>>,
        pub(crate) failure: Arc<Mutex<Option<(usize, InventoryFailure)>>>,
    }

    impl Homes {
        pub(crate) fn new(route: &str, count: usize) -> Self {
            let scope = HomeVolumeScope::from_authority("kubernetes-pvc-v1", &[route]).unwrap();
            let rows = (0..count)
                .map(|i| {
                    let request = HomeVolumeRequest {
                        scope: Some(scope.clone()),
                        volume_id: format!("home-{route}-{i}"),
                        sandbox_id: format!("sbx_{route}_{i}"),
                        policy: policy(),
                    };
                    let receipt = HomeVolumeReceipt {
                        native_authority: None,
                        volume_id: request.volume_id.clone(),
                        request_sha256: request.computed_sha256(),
                        storage_reference: format!("pvc-{route}-{i}"),
                        storage_generation: format!("uid-{route}-{i}"),
                    };
                    HomeVolumeAttachment { request, receipt }
                })
                .collect();
            Self {
                scope,
                rows,
                calls: Default::default(),
                removed: Default::default(),
                failure: Default::default(),
            }
        }
    }

    pub(crate) fn policy() -> HomeVolumePolicy {
        HomeVolumePolicy {
            mode: Default::default(),
            storage_class: "disk".into(),
            capacity_gib: 1,
            template_name: "seed".into(),
            template_generation: "seed-uid".into(),
        }
    }

    struct Cursor {
        homes: Homes,
        index: usize,
        items: Vec<HomeVolumeAttachment>,
    }

    #[async_trait::async_trait]
    impl InventoryCursor<HomeVolumeAttachment> for Cursor {
        async fn advance(&mut self) -> layer3_adapter::Result<Option<Vec<HomeVolumeAttachment>>> {
            if self.index == self.homes.rows.len() {
                return Ok(Some(std::mem::take(&mut self.items)));
            }
            self.homes.calls.lock().unwrap().push(self.index);
            let failure = {
                let mut failure = self.homes.failure.lock().unwrap();
                if failure.is_some_and(|(index, _)| index == self.index) {
                    failure.take()
                } else {
                    None
                }
            };
            match failure.map(|(_, failure)| failure) {
                Some(InventoryFailure::Deadline) => std::future::pending::<()>().await,
                Some(_) => {
                    return Err(layer3_adapter::AdapterError::Rejected(
                        "invalid inventory fixture".into(),
                    ))
                }
                None => tokio::time::sleep(Duration::from_secs(2)).await,
            }
            self.items.push(self.homes.rows[self.index].clone());
            self.index += 1;
            Ok(None)
        }
    }

    #[async_trait::async_trait]
    impl HomeVolumeStore for Homes {
        fn allocation_scope(&self) -> Option<HomeVolumeScope> {
            Some(self.scope.clone())
        }
        fn inventory_cursor(&self) -> Option<Box<dyn InventoryCursor<HomeVolumeAttachment>>> {
            Some(Box::new(Cursor {
                homes: self.clone(),
                index: 0,
                items: vec![],
            }))
        }
        async fn inventory(&self) -> layer3_adapter::Result<Vec<HomeVolumeAttachment>> {
            panic!("bounded maintenance must use the incremental provider path")
        }
        async fn prepare(
            &self,
            _: &HomeVolumeRequest,
        ) -> layer3_adapter::Result<HomeVolumeReceipt> {
            unreachable!()
        }
        async fn verify(&self, _: &HomeVolumeAttachment) -> layer3_adapter::Result<()> {
            unreachable!()
        }
        async fn remove(
            &self,
            request: &HomeVolumeRequest,
            _: Option<&HomeVolumeReceipt>,
        ) -> layer3_adapter::Result<()> {
            self.removed.lock().unwrap().push(request.volume_id.clone());
            Ok(())
        }
    }
}
