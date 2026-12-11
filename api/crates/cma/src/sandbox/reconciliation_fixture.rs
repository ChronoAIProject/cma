use super::*;
use crate::sandbox::reconciliation::{
    binding_holds::observation::{BindingObservation, Publication},
    startup::ScopedBindingStore,
};
use layer2_core::{agent_ownership::WorkScope, sandbox::lifecycle::ActiveOpLease};

#[async_trait::async_trait]
impl ScopedBindingStore for SandboxReconciler {
    async fn observed_lease(
        &self,
        _: &WorkScope<'_>,
        row: &Sandbox,
    ) -> Result<Option<ActiveOpLease>, SandboxStoreError> {
        let current = self
            .store
            .get_sandbox(&row.id)
            .await?
            .filter(|current| current.revision == row.revision)
            .ok_or(SandboxStoreError::Conflict)?;
        Ok(current.operation_lease().cloned())
    }

    async fn publish_binding(
        &self,
        _: &WorkScope<'_>,
        observation: BindingObservation<'_>,
    ) -> Result<Publication, SandboxStoreError> {
        let row = observation.sandbox;
        let current = self.store.get_sandbox(&row.id).await?;
        if current.as_ref() != Some(row) || row.operation_lease() != observation.lease {
            return Ok(Publication::StaleFence);
        }
        let mut next = row.clone();
        let result = observation.apply_status(&mut next)?;
        if result == Publication::Published {
            self.store.save_sandbox(row.revision, next).await?;
        }
        Ok(result)
    }

    fn wake_sandbox(&self, _: &SandboxId) {
        self.store.wake_sandbox_executor();
    }
}
impl SandboxReconciler {
    pub(crate) async fn run_startup_binding_fixture(&self) -> Result<bool, SandboxStoreError> {
        let view = self
            .current_placement()
            .ok_or(SandboxStoreError::Conflict)?;
        let (_signal, shutdown) = tokio::sync::watch::channel(false);
        Ok(matches!(
            self.scoped_binding_page(&view, None, &shutdown).await?,
            super::super::startup::StartupPage::Settled { next: None }
        ))
    }

    pub(crate) fn binding_held(&self, id: &str) -> bool {
        self.binding_holds.contains(id)
    }

    pub(crate) fn startup_binding_schedule(
        &self,
        authority: &std::collections::BTreeMap<SandboxId, Sandbox>,
        inventory: &[RuntimeObservation],
        exclusive: bool,
    ) -> (usize, &'static str) {
        if !exclusive {
            return (1, "nonexclusive_context");
        }
        match startup::targets::independent(authority.values(), inventory) {
            Ok(h) => match self.adapter.startup_binding_headroom(&h) {
                Some(n) if n >= authority.len() => (8, "none"),
                Some(_) => (1, "capacity_limited"),
                None => (1, "capacity_unknown"),
            },
            Err(reason) => (1, reason),
        }
    }

    pub(crate) async fn initialize(&self, _: SystemTime) -> Result<(), SandboxStoreError> {
        let inventory = self
            .adapter
            .runtime_inventory()
            .await
            .map_err(provider_error)?;
        let authority = self.authority().await?;
        let routing = DispatchRouting::fixture();
        let view = routing
            .snapshot(tokio::time::Instant::now())
            .ok_or(SandboxStoreError::Conflict)?;
        let scope = view.work_scope().ok_or(SandboxStoreError::Conflict)?;
        let mut request = layer2_core::sandbox::store::PageRequest::new(32, None)?;
        loop {
            let page = self
                .settle_discovered_binding_page(
                    &scope,
                    &request,
                    self.store.sandbox_runtime_authority(&request),
                    self,
                    &|| true,
                )
                .await?;
            match page {
                startup::StartupPage::Settled { next: Some(next) } => {
                    request.cursor = Some(next.after)
                }
                startup::StartupPage::Settled { next: None } => break,
                _ => return Err(SandboxStoreError::Conflict),
            }
        }
        for observed in &inventory {
            if !self.binding_holds.protects_runtime(observed) {
                self.reconcile_runtime(observed).await?;
            }
        }
        let custody =
            binding_holds::BindingResources::from_global_authority(authority.values(), &inventory);
        self.finish_fixture_home_inventory(custody).await
    }

    pub(in crate::sandbox::reconciliation) async fn exercise_scoped_candidate(
        &self,
        row: &Sandbox,
    ) -> Result<bool, SandboxStoreError> {
        let routing = DispatchRouting::fixture();
        let view = routing
            .snapshot(tokio::time::Instant::now())
            .ok_or(SandboxStoreError::Conflict)?;
        let scope = view.work_scope().ok_or(SandboxStoreError::Conflict)?;
        self.recover_binding_candidate(&scope, self, row, &|| true)
            .await
    }

    async fn finish_fixture_home_inventory(
        &self,
        custody: binding_holds::BindingResources,
    ) -> Result<(), SandboxStoreError> {
        use crate::sandbox::reconciliation::homes::{
            HomeInventory, HomeInventoryStep, OrphanLease,
        };
        let mut inventory = HomeInventory::new(
            OrphanLease {
                member_instance_id: "fixture-member".into(),
                placement_revision: 0,
                fence: 0,
            },
            custody,
        );
        loop {
            match inventory.advance(self, self).await? {
                HomeInventoryStep::Yielded => {}
                HomeInventoryStep::Complete => return Ok(()),
                HomeInventoryStep::AuthorityLost => return Err(SandboxStoreError::Conflict),
            }
        }
    }
}
