//! Discover and reconcile durable runtime bindings under worker supervision.

#[cfg(test)]
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use layer2_core::sandbox::store::{
    ReconciliationSandbox, SandboxMaintenanceStore, SandboxReconciliationStore,
    SandboxRuntimeLossOutcome, SandboxRuntimeLossRequest, SandboxStoreError,
};
use layer2_core::sandbox::{AgentService, Sandbox, SandboxPolicySource, SandboxStatus};
use layer2_core::{SandboxId, StoreError};
#[cfg(test)]
use layer2_core::rfc3339_at;
use layer3_adapter::{RuntimeObservation, SandboxAdapter};
use mongodb::bson::Document;

use self::transient::provider_error;
use crate::agent_manager::shard_router::{DispatchRouting, ShardView};

#[path = "reconciliation_supervision.rs"]
mod supervision;

#[path = "reconciliation_startup_port.rs"]
mod startup;


#[path = "reconciliation_homes.rs"]
mod homes;

#[path = "reconciliation_recovery.rs"]
#[cfg(test)]
mod recovery;

#[path = "reconciliation_checkpoint_port.rs"]
mod authority;
use cma_sandbox_ops::reconciliation_binding_holds as binding_holds;
#[path = "reconciliation_binding_observation.rs"]
mod binding_observation;
use cma_sandbox_ops::reconciliation_diagnostics as diagnostics;
use cma_sandbox_ops::reconciliation_direct_update as direct_update;
#[path = "reconciliation_loss_port.rs"]
mod loss_observation;
use cma_sandbox_ops::sandbox::reconciliation_orphan_runtime::{
    reconcile_orphan_runtime, OrphanRuntimeStore,
};
use cma_sandbox_ops::sandbox::reconciliation_pending_homes::{
    PendingHomesPage, PendingHomesSchedule, PendingHomesSweep,
};
use crate::store::pending_launch_homes::PendingLaunchHomes;

#[path = "reconciliation_platform_port.rs"]
pub(crate) mod platform;
#[path = "reconciliation_sweep.rs"]
mod sweep;
use cma_sandbox_ops::reconciliation_telemetry as telemetry;
use cma_sandbox_ops::reconciliation_transient as transient;

pub(crate) trait ReconciliationStore:
    SandboxReconciliationStore + SandboxMaintenanceStore
{
}
impl<T: SandboxReconciliationStore + SandboxMaintenanceStore> ReconciliationStore for T {}

pub(crate) struct SandboxReconciler {
    store: Arc<dyn ReconciliationStore>,
    adapter: Arc<dyn SandboxAdapter>,
    policy: Arc<dyn SandboxPolicySource>,
    deployment_id: String,
    profile_agents: Option<Arc<AgentService>>,
    #[cfg(test)]
    failed_runtime_recovery: Option<Arc<layer2_core::sandbox::SandboxRuntimeUpdateService>>,
    #[cfg(test)]
    recovery_schedule: tokio::sync::Mutex<recovery::Schedule>,
    progress: tokio::sync::Mutex<Option<sweep::Progress>>,
    startup_revision: std::sync::Mutex<Option<u64>>,
    routing: Option<DispatchRouting>,
    revive_recovery_worker: Option<Arc<super::worker::SandboxWorker>>,
    binding_publisher: Option<loss_observation::BindingPublisher>,
    binding_holds: Arc<binding_holds::BindingHolds>,
    platform_spend: Option<Arc<dyn platform::PlatformSpendSweep>>,
    platform_schedule: platform::PlatformSpendSchedule,
    background_work: crate::background::BackgroundWork,
    startup_work: Option<crate::background::BackgroundWork>,
    wake: Arc<tokio::sync::Notify>,
    runtime_update_handoff: Arc<crate::agent_manager::relay::RuntimeUpdateHandoff>,
    resume_background: bool,
    pending_homes: Option<Arc<dyn PendingHomesSweep<Document, Error = StoreError>>>,
    pending_homes_schedule: tokio::sync::Mutex<PendingHomesSchedule<Document>>,
    skip_k8s_orphan_inventory: AtomicBool,
}

#[async_trait::async_trait]
impl PendingHomesSweep<Document> for PendingLaunchHomes {
    type Error = StoreError;

    async fn sweep_pending_homes(
        &self,
        after: Option<Document>,
        progress: &std::sync::Mutex<Option<Document>>,
    ) -> Result<PendingHomesPage<Document>, Self::Error> {
        let report = self.sweep_with_progress(after, Some(progress)).await?;
        Ok(PendingHomesPage {
            scanned: report.scanned,
            released: report.released,
            missing_launches: report.missing_launches,
            next: report.next,
        })
    }
}

impl SandboxReconciler {
    pub(crate) fn with_pending_homes(
        mut self,
        sweep: Arc<dyn PendingHomesSweep<Document, Error = StoreError>>,
    ) -> Self {
        self.pending_homes = Some(sweep);
        self
    }

    pub(super) async fn reconcile_pending_homes(&self, now: SystemTime) {
        if let Some(sweep) = &self.pending_homes {
            self.pending_homes_schedule
                .lock()
                .await
                .run(sweep.as_ref(), now)
                .await;
        }
    }

    #[cfg(test)]
    pub(crate) fn binding_is_held(&self, id: &SandboxId) -> bool {
        self.binding_holds.contains(id.as_str())
    }

    pub(crate) fn new(
        store: Arc<dyn ReconciliationStore>,
        adapter: Arc<dyn SandboxAdapter>,
        policy: Arc<dyn SandboxPolicySource>,
        deployment_id: String,
    ) -> Self {
        Self {
            store,
            adapter,
            policy,
            deployment_id,
            profile_agents: None,
            #[cfg(test)]
            failed_runtime_recovery: None,
            #[cfg(test)]
            recovery_schedule: tokio::sync::Mutex::new(recovery::Schedule::default()),
            progress: tokio::sync::Mutex::new(None),
            startup_revision: Default::default(),
            routing: None,
            revive_recovery_worker: None,
            binding_publisher: None,
            binding_holds: Default::default(),
            platform_spend: None,
            platform_schedule: Default::default(),
            background_work: crate::background::BackgroundWork::new(
                crate::background::shared(),
                "sandbox_reconciliation",
                Duration::from_secs(30),
                Duration::from_secs(15),
            ),
            startup_work: None,
            wake: Arc::new(tokio::sync::Notify::new()),
            runtime_update_handoff: Arc::default(),
            resume_background: false,
            pending_homes: None,
            pending_homes_schedule: Default::default(),
            skip_k8s_orphan_inventory: AtomicBool::new(false),
        }
    }

    pub(crate) fn set_skip_k8s_orphan_inventory(&self, skip: bool) {
        self.skip_k8s_orphan_inventory
            .store(skip, Ordering::Relaxed);
    }

    pub(super) fn skip_k8s_orphan_inventory(&self) -> bool {
        self.skip_k8s_orphan_inventory.load(Ordering::Relaxed)
    }

    pub(crate) fn with_background_work(mut self, work: crate::background::BackgroundWork) -> Self {
        self.background_work = work;
        self
    }

    pub(crate) fn attach_wake(&mut self, wake: Arc<tokio::sync::Notify>) {
        self.wake = wake;
    }

    pub(crate) fn attach_runtime_update_handoff(
        &mut self,
        handoff: Arc<crate::agent_manager::relay::RuntimeUpdateHandoff>,
    ) {
        self.runtime_update_handoff = handoff;
    }

    #[cfg(test)]
    pub(crate) fn with_wake(mut self, wake: Arc<tokio::sync::Notify>) -> Self {
        self.wake = wake;
        self
    }

    pub(crate) fn reserve_startup_attempt(mut self) -> Result<Self, String> {
        self.startup_work = Some(
            self.background_work
                .reserve_startup_attempt()
                .ok_or("cannot reserve the first Sandbox reconciliation attempt")?,
        );
        Ok(self)
    }

    pub(crate) fn with_dispatch_routing(
        mut self,
        routing: DispatchRouting,
        store: Arc<crate::store::MongoSandboxStore>,
        registered_membership: bool,
    ) -> Self {
        self.binding_publisher = Some(loss_observation::BindingPublisher::new(
            store,
            registered_membership,
        ));
        self.routing = Some(routing);
        self
    }

    pub(crate) fn with_revive_recovery_worker(
        mut self,
        worker: Arc<super::worker::SandboxWorker>,
    ) -> Self {
        self.revive_recovery_worker = Some(worker);
        self
    }

    pub(super) async fn reconcile_dispatched_revive(
        &self,
        scope: &layer2_core::agent_ownership::WorkScope<'_>,
        sandbox: &Sandbox,
        current: &(impl Fn() -> bool + Sync),
    ) -> Result<bool, SandboxStoreError> {
        let (Some(worker), Some(routing), Some(publisher), Some(lease)) = (
            self.revive_recovery_worker.as_ref(),
            self.routing.as_ref(),
            self.binding_publisher.as_ref(),
            sandbox.in_flight_operation(),
        ) else {
            return Ok(true);
        };
        if !publisher
            .store
            .dispatched_revive_rollback_due(sandbox, lease)
            .await?
        {
            return Ok(true);
        }
        if !current() {
            return Ok(false);
        }
        // Settle through the ordinary fenced worker. Its deadline and provider
        // quiescence checks still control the terminal write.
        worker
            .run_scoped_operation(&sandbox.id, routing, SystemTime::now(), Some(&lease.op_id))
            .await?;
        if !current() {
            return Ok(false);
        }
        let ReconciliationSandbox::Present(settled) =
            self.store.reconciliation_sandbox(&sandbox.id).await?
        else {
            return Ok(true);
        };
        if settled.status == SandboxStatus::Paused {
            self.store.recover_lost_revive(&settled, scope).await?;
        }
        Ok(current())
    }

    // formal: blocked — Read the current routing snapshot and select its exact assigned bucket. | cma_sandbox_ops::reconciliation_direct_attempt_rules::direct_bucket_assigned
    fn owns_direct_update_sandbox(&self, id: &SandboxId) -> Option<Option<Arc<ShardView>>> {
        if self.routing.is_none() {
            return Some(None);
        }
        let view = self.current_placement()?;
        let bucket = layer2_core::sandbox_shard_id(id.as_str());
        cma_sandbox_ops::reconciliation_direct_attempt_rules::direct_bucket_assigned(
            view.my_assigned_buckets(),
            bucket,
        )
        .then_some(Some(view))
    }

    // formal: core — Supply the existing stores, placement, lazy spend observation and exact clocks. | cma_sandbox_ops::reconciliation_direct_attempt::attempt_direct_runtime_update
    async fn attempt_direct_runtime_update(
        &self,
        entry: &mut direct_update::TrackedUpdate,
        now: SystemTime,
        mono_now: tokio::time::Instant,
    ) -> direct_update::DirectAttemptOutcome {
        cma_sandbox_ops::reconciliation_direct_attempt::attempt_direct_runtime_update(
            self.store.as_ref(),
            self.binding_holds.as_ref(),
            |id| self.owns_direct_update_sandbox(id),
            |view| view.work_scope(),
            self.platform_spend_stop(now),
            entry,
            (now, mono_now),
        )
        .await
    }

    fn current_placement(&self) -> Option<Arc<ShardView>> {
        self.routing
            .as_ref()?
            .snapshot(tokio::time::Instant::now())
            .filter(|view| !view.my_assigned_buckets().is_empty())
    }

    pub(crate) fn with_background_resumption(mut self, enabled: bool) -> Self {
        self.resume_background = enabled;
        self
    }

    pub(crate) fn with_runtime_policy(self, policy: Arc<cma_runtime_policy::SnapshotCell>) -> Self {
        self.binding_holds.install_policy(Arc::new(move || {
            crate::runtime_policy::enabled(
                policy.as_ref(),
                cma_runtime_policy::RuntimeSwitchKey::SandboxBindingHoldMetrics,
            )
        }));
        self
    }

    #[cfg(test)]
    pub(crate) fn with_binding_hold_metrics(self, enabled: bool) -> Self {
        self.binding_holds.set_metrics(enabled);
        self
    }

    pub(crate) fn binding_diagnostics(&self) -> Arc<dyn crate::binding_diagnostics::LocalSource> {
        self.binding_holds.enable_diagnostics();
        self.binding_holds.clone()
    }

    pub(crate) fn with_profile_agents(mut self, agents: Arc<AgentService>) -> Self {
        self.profile_agents = Some(agents);
        self
    }

    #[cfg(test)]
    pub(crate) fn with_failed_runtime_recovery(
        mut self,
        service: Arc<layer2_core::sandbox::SandboxRuntimeUpdateService>,
    ) -> Self {
        self.failed_runtime_recovery = Some(service);
        self
    }

    // Each resumed cleanup item repeats this complete pool-first/owned fence.
    async fn reconcile_runtime(
        &self,
        observation: &RuntimeObservation,
    ) -> Result<(), SandboxStoreError> {
        reconcile_orphan_runtime(self, observation).await
    }

    #[cfg(test)]
    async fn authority(&self) -> Result<BTreeMap<SandboxId, Sandbox>, SandboxStoreError> {
        let mut authority = authority::Authority::default();
        loop {
            let page = self
                .store
                .sandbox_runtime_authority(&authority.request)
                .await?;
            if authority.accept(page)? {
                return Ok(authority.items);
            }
        }
    }
}

#[async_trait::async_trait]
impl OrphanRuntimeStore for SandboxReconciler {
    async fn unowned_runtime_authority(
        &self,
        id: &SandboxId,
        generation: u64,
        handle: &str,
    ) -> Result<bool, SandboxStoreError> {
        self.store
            .unowned_runtime_authority(id, generation, handle)
            .await
    }

    async fn reconciliation_sandbox(
        &self,
        id: &SandboxId,
    ) -> Result<ReconciliationSandbox, SandboxStoreError> {
        self.store.reconciliation_sandbox(id).await
    }

    async fn check_orphan_claim(&self) -> Result<(), SandboxStoreError> {
        Self::check_orphan_claim(self).await
    }

    async fn reclaim_runtime(
        &self,
        observation: &RuntimeObservation,
    ) -> Result<(), SandboxStoreError> {
        self.adapter
            .reclaim_runtime(observation)
            .await
            .map_err(provider_error)
    }
}

fn corrupt(detail: &str) -> SandboxStoreError {
    SandboxStoreError::Corrupt(detail.into())
}
