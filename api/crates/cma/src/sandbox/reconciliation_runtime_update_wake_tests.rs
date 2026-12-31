use super::*;
use crate::agent_manager::shard_router::{DispatchRouting, ShardRouter};
use crate::background::{BackgroundBudget, BackgroundWork};
use crate::sandbox::reconciliation::binding_observation::{BindingObservation, Publication};
use crate::sandbox::reconciliation::startup::{ScopedBindingStore, StartupPage};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use layer2_core::agent_ownership::{
    ConfirmedMembership, Member, Membership, MembershipUpdate, ScopedCursor, WorkScope,
    PROTOCOL_VERSION,
};
use layer2_core::binding_diagnostics::HoldReason;
use layer2_core::sandbox::{
    lifecycle::ActiveOpLease,
    store::{
        InMemorySandboxStore, Page, PageRequest, ReconciliationSandbox,
        SandboxImageRotationRequest, SandboxInactivityPauseRequest, SandboxMaintenanceOutcome,
        SandboxMaintenanceStore, SandboxReconciliationStore, SandboxRuntimeLossOutcome,
        SandboxRuntimeLossRequest, SandboxStore, SandboxStoreError,
    },
    Sandbox, SandboxPolicy, SandboxRuntimeUpdateService, SandboxStatus,
};
use layer2_core::{rfc3339_at, Authorization, Caller, Capability, SandboxId, SubjectId};
use layer3_adapter::{
    AdapterCapabilities, AgentOpenRequest, ConversationChannel, ConversationUpdate,
    ResourceReading, RuntimeAdoptionRequest, RuntimeHandle, RuntimeInspection, RuntimeLifecycle,
    RuntimeObservation, SandboxAdapter,
};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc, Mutex,
};
use tokio::sync::{watch, Notify};

fn pinned_target() -> String {
    format!("registry.example/runtime@sha256:{}", "b".repeat(64))
}

fn retained_active(index: usize) -> Sandbox {
    let mut row = policy_tests::active(index, false);
    row.work.settle(row.updated_at.clone());
    let runtime = row.runtime.as_mut().unwrap();
    runtime.runtime_id = format!("agent-sandbox:member:sandbox-uid-{index}");
    runtime.boot_id = None;
    row.lifecycle.home = Some(Box::new(recovery_tests::home(&row.id)));
    row.validate().unwrap();
    row
}

fn publish_membership(router: &ShardRouter, instance_id: &str, sequence: u64) {
    let now = Instant::now();
    router
        .replace_membership(
            &MembershipUpdate::Confirmed(ConfirmedMembership {
                sequence,
                routing_generation: sequence,
                membership: Membership {
                    now_ms: 0,
                    members: vec![Member {
                        instance_id: instance_id.into(),
                        protocol: PROTOCOL_VERSION,
                        relay_address: "https://example.invalid".into(),
                        expires_at_ms: 60_000,
                        draining: false,
                        owned_agents: 0,
                        max_owned_agents: 8,
                    }],
                },
                sample_started_at: now,
                valid_until: now + Duration::from_secs(60),
            }),
            now,
        )
        .unwrap();
}

struct InspectAdapter {
    boot_id: String,
    inspections: AtomicUsize,
}

impl InspectAdapter {
    fn new() -> Self {
        Self {
            boot_id: "b".repeat(32),
            inspections: AtomicUsize::new(0),
        }
    }
}

#[async_trait::async_trait]
impl SandboxAdapter for InspectAdapter {
    fn capabilities(&self) -> AdapterCapabilities {
        AdapterCapabilities::default()
    }

    async fn inspect_runtime(
        &self,
        request: &RuntimeAdoptionRequest,
    ) -> layer3_adapter::Result<Option<RuntimeInspection>> {
        self.inspections.fetch_add(1, Ordering::SeqCst);
        let image = request.expected_image.as_deref().unwrap_or("image-v1");
        let home_identity = request
            .spec
            .home_volume
            .as_ref()
            .unwrap()
            .identity()
            .unwrap();
        let status = serde_json::from_value(serde_json::json!({
            "sandbox_id": request.spec.sandbox_id,
            "generation": request.generation,
            "home_identity": home_identity,
            "boot_id": self.boot_id,
            "installation_ready": true,
            "credential_ready": true,
            "restore_pending": false,
            "agent_processes": 0,
        }))
        .unwrap();
        Ok(Some(RuntimeInspection {
            observation: RuntimeObservation {
                sandbox_id: request.spec.sandbox_id.clone(),
                generation: request.generation,
                handle: request.handle.clone(),
                image_sha256: URL_SAFE_NO_PAD.encode(Sha256::digest(image.as_bytes())),
                spec_fingerprint: "fixture-spec".into(),
                runtime_contract: layer3_adapter::RUNTIME_CONTRACT_VERSION.to_string(),
                lifecycle: RuntimeLifecycle {
                    state: "Running".into(),
                    reason: None,
                },
            },
            status: Some(status),
        }))
    }

    async fn provision(&self, _: &SandboxSpec) -> layer3_adapter::Result<RuntimeHandle> {
        panic!("test adapter does not provision runtimes");
    }

    async fn reconnect_agent(
        &self,
        _: &RuntimeHandle,
        _: u64,
        _: &AgentOpenRequest,
        _retained_settings: layer3_adapter::RetainedAgentSettings,
        _: &str,
        _: tokio::sync::mpsc::Sender<ConversationUpdate>,
    ) -> layer3_adapter::Result<ConversationChannel> {
        panic!("test adapter does not reconnect agents");
    }

    async fn resources(&self, _: &RuntimeHandle) -> layer3_adapter::Result<ResourceReading> {
        panic!("test adapter does not read resources");
    }

    async fn teardown(&self, _: &RuntimeHandle) -> layer3_adapter::Result<()> {
        panic!("test adapter does not tear down runtimes");
    }
}

#[derive(Default)]
struct RaceStore {
    inner: InMemorySandboxStore,
    loss_error: Mutex<Option<SandboxStoreError>>,
    maintenance_reads: Mutex<Vec<SandboxId>>,
    quarantined: Mutex<Option<SandboxId>>,
    queued_wakes: Mutex<Vec<SandboxId>>,
    rotation_attempts: Mutex<Vec<SandboxId>>,
    rotation_scheduled: Mutex<Vec<SandboxId>>,
    conflict_rotation_on: Mutex<Option<SandboxId>>,
    churn_rotation_conflicts: Mutex<BTreeMap<SandboxId, usize>>,
    admit_then_conflict_once: Mutex<Option<SandboxId>>,
    drain_on_rotation: Mutex<Option<Arc<ShardRouter>>>,
}

#[async_trait::async_trait]
impl SandboxStore for RaceStore {
    async fn create_sandbox(&self, sandbox: Sandbox) -> Result<(), SandboxStoreError> {
        self.inner.create_sandbox(sandbox).await
    }

    async fn get_sandbox(&self, id: &SandboxId) -> Result<Option<Sandbox>, SandboxStoreError> {
        self.inner.get_sandbox(id).await
    }

    async fn save_sandbox(
        &self,
        expected_revision: u64,
        sandbox: Sandbox,
    ) -> Result<(), SandboxStoreError> {
        self.inner.save_sandbox(expected_revision, sandbox).await
    }

    fn notify_runtime_update_queued(&self, id: &SandboxId) {
        self.queued_wakes.lock().unwrap().push(id.clone());
    }

    async fn list_sandboxes(
        &self,
        owner: &SubjectId,
        page: &PageRequest,
    ) -> Result<Page<Sandbox>, SandboxStoreError> {
        self.inner.list_sandboxes(owner, page).await
    }
}

#[async_trait::async_trait]
impl SandboxReconciliationStore for RaceStore {
    async fn reconciliation_sandbox(
        &self,
        id: &SandboxId,
    ) -> Result<ReconciliationSandbox, SandboxStoreError> {
        self.maintenance_reads.lock().unwrap().push(id.clone());
        if self.quarantined.lock().unwrap().as_ref() == Some(id) {
            return Ok(ReconciliationSandbox::Quarantined);
        }
        Ok(match self.inner.get_sandbox(id).await? {
            Some(row) => ReconciliationSandbox::Present(Box::new(row)),
            None => ReconciliationSandbox::Missing,
        })
    }

    async fn sandbox_runtime_authority(
        &self,
        page: &PageRequest,
    ) -> Result<Page<Sandbox>, SandboxStoreError> {
        self.inner.sandbox_runtime_authority(page).await
    }

    async fn sandbox_runtime_authority_in(
        &self,
        scope: &WorkScope<'_>,
        page: &ScopedCursor<PageRequest>,
    ) -> Result<Page<Sandbox>, SandboxStoreError> {
        self.inner.sandbox_runtime_authority_in(scope, page).await
    }

    async fn recover_runtime_loss(
        &self,
        request: SandboxRuntimeLossRequest,
    ) -> Result<SandboxRuntimeLossOutcome, SandboxStoreError> {
        if let Some(error) = self.loss_error.lock().unwrap().take() {
            return Err(error);
        }
        self.inner.recover_runtime_loss(request).await
    }
}

#[async_trait::async_trait]
impl SandboxMaintenanceStore for RaceStore {
    async fn sandbox_maintenance_candidates(
        &self,
        page: &PageRequest,
    ) -> Result<Page<SandboxId>, SandboxStoreError> {
        let authority = self.inner.sandbox_runtime_authority(page).await?;
        Ok(Page {
            items: authority
                .items
                .into_iter()
                .filter(|sandbox| {
                    matches!(
                        sandbox.status,
                        SandboxStatus::Active | SandboxStatus::Paused
                    )
                })
                .map(|sandbox| sandbox.id)
                .collect(),
            next: authority.next,
        })
    }

    async fn schedule_inactivity_pause(
        &self,
        _: SandboxInactivityPauseRequest,
    ) -> Result<SandboxMaintenanceOutcome, SandboxStoreError> {
        Ok(SandboxMaintenanceOutcome::NotEligible)
    }

    async fn schedule_image_rotation(
        &self,
        request: SandboxImageRotationRequest,
    ) -> Result<SandboxMaintenanceOutcome, SandboxStoreError> {
        self.rotation_attempts
            .lock()
            .unwrap()
            .push(request.sandbox_id.clone());
        if let Some(router) = self.drain_on_rotation.lock().unwrap().take() {
            router.drain();
            return Err(SandboxStoreError::Conflict);
        }
        let admit_then_conflict = {
            let mut guard = self.admit_then_conflict_once.lock().unwrap();
            if guard.as_ref() == Some(&request.sandbox_id) {
                guard.take();
                true
            } else {
                false
            }
        };
        if admit_then_conflict {
            let id = request.sandbox_id.clone();
            let outcome = self.inner.schedule_image_rotation(request).await?;
            if outcome == SandboxMaintenanceOutcome::Scheduled {
                self.rotation_scheduled.lock().unwrap().push(id);
            }
            return Err(SandboxStoreError::Conflict);
        }
        let churn_conflict = {
            let mut remaining = self.churn_rotation_conflicts.lock().unwrap();
            match remaining.get_mut(&request.sandbox_id) {
                Some(count) if *count > 0 => {
                    *count -= 1;
                    true
                }
                _ => false,
            }
        };
        if churn_conflict {
            let mut raced = self.inner.get_sandbox(&request.sandbox_id).await?.unwrap();
            let prev = raced.revision;
            raced.revision += 1;
            self.inner.save_sandbox(prev, raced).await?;
            return Err(SandboxStoreError::Conflict);
        }
        if self
            .conflict_rotation_on
            .lock()
            .unwrap()
            .as_ref()
            .is_some_and(|id| *id == request.sandbox_id)
        {
            return Err(SandboxStoreError::Conflict);
        }
        let id = request.sandbox_id.clone();
        let outcome = self.inner.schedule_image_rotation(request).await?;
        if outcome == SandboxMaintenanceOutcome::Scheduled {
            self.rotation_scheduled.lock().unwrap().push(id);
        }
        Ok(outcome)
    }

    async fn preview_inactivity_pause(
        &self,
        request: SandboxInactivityPauseRequest,
    ) -> Result<SandboxMaintenanceOutcome, SandboxStoreError> {
        self.inner.preview_inactivity_pause(request).await
    }

    async fn set_sandbox_always_on(
        &self,
        sandbox_id: SandboxId,
        expected_revision: u64,
        always_on: bool,
    ) -> Result<Sandbox, SandboxStoreError> {
        self.inner
            .set_sandbox_always_on(sandbox_id, expected_revision, always_on)
            .await
    }
}

enum LeaseHook {
    None,
    QueueUpdateOnce {
        service: Arc<SandboxRuntimeUpdateService>,
        caller: Caller,
        target: String,
    },
    AlwaysConflict(SandboxId),
    ChurnRevision(SandboxId),
    DrainRouter(Arc<ShardRouter>),
}

enum PublishHook {
    None,
    BumpRevisionOnce { id: SandboxId },
}

struct MockPublisher {
    store: Arc<RaceStore>,
    lease_hook: Mutex<LeaseHook>,
    publish_hook: Mutex<PublishHook>,
    lease_calls: Mutex<BTreeMap<SandboxId, usize>>,
    publish_calls: Mutex<BTreeMap<SandboxId, usize>>,
    wakes: Mutex<Vec<SandboxId>>,
}

impl MockPublisher {
    fn new(store: Arc<RaceStore>) -> Self {
        Self {
            store,
            lease_hook: Mutex::new(LeaseHook::None),
            publish_hook: Mutex::new(PublishHook::None),
            lease_calls: Mutex::default(),
            publish_calls: Mutex::default(),
            wakes: Mutex::default(),
        }
    }

    fn lease_count(&self, id: &SandboxId) -> usize {
        *self.lease_calls.lock().unwrap().get(id).unwrap_or(&0)
    }

    fn publish_count(&self, id: &SandboxId) -> usize {
        *self.publish_calls.lock().unwrap().get(id).unwrap_or(&0)
    }
}

#[async_trait::async_trait]
impl ScopedBindingStore for MockPublisher {
    async fn observed_lease(
        &self,
        _: &WorkScope<'_>,
        sandbox: &Sandbox,
    ) -> Result<Option<ActiveOpLease>, SandboxStoreError> {
        *self
            .lease_calls
            .lock()
            .unwrap()
            .entry(sandbox.id.clone())
            .or_default() += 1;
        let action = {
            let mut hook = self.lease_hook.lock().unwrap();
            match &*hook {
                LeaseHook::AlwaysConflict(id) if *id == sandbox.id => {
                    return Err(SandboxStoreError::Conflict);
                }
                LeaseHook::ChurnRevision(id) if *id == sandbox.id => {
                    LeaseHook::ChurnRevision(id.clone())
                }
                LeaseHook::QueueUpdateOnce { .. } | LeaseHook::DrainRouter(_) => {
                    std::mem::replace(&mut *hook, LeaseHook::None)
                }
                _ => LeaseHook::None,
            }
        };
        match action {
            LeaseHook::QueueUpdateOnce {
                service,
                caller,
                target,
            } => {
                service
                    .request(&caller, &sandbox.id, &target)
                    .await
                    .unwrap();
            }
            LeaseHook::ChurnRevision(id) => {
                let mut raced = self.store.get_sandbox(&id).await?.unwrap();
                let prev = raced.revision;
                raced.revision += 1;
                self.store.save_sandbox(prev, raced).await?;
                return Err(SandboxStoreError::Conflict);
            }
            LeaseHook::DrainRouter(router) => {
                router.drain();
                return Err(SandboxStoreError::Conflict);
            }
            _ => {}
        }
        let current = self
            .store
            .get_sandbox(&sandbox.id)
            .await?
            .ok_or(SandboxStoreError::Conflict)?;
        if current.revision != sandbox.revision {
            return Err(SandboxStoreError::Conflict);
        }
        Ok(current.operation_lease().cloned())
    }

    async fn publish_binding(
        &self,
        _: &WorkScope<'_>,
        observation: BindingObservation<'_>,
    ) -> Result<Publication, SandboxStoreError> {
        *self
            .publish_calls
            .lock()
            .unwrap()
            .entry(observation.sandbox.id.clone())
            .or_default() += 1;
        let bump = {
            let mut hook = self.publish_hook.lock().unwrap();
            match &*hook {
                PublishHook::BumpRevisionOnce { id } if *id == observation.sandbox.id => {
                    *hook = PublishHook::None;
                    true
                }
                _ => false,
            }
        };
        if bump {
            let mut raced = self
                .store
                .get_sandbox(&observation.sandbox.id)
                .await?
                .unwrap();
            let prev = raced.revision;
            raced.revision += 1;
            self.store.save_sandbox(prev, raced).await?;
            return Ok(Publication::Superseded);
        }
        let current = self
            .store
            .get_sandbox(&observation.sandbox.id)
            .await?
            .ok_or(SandboxStoreError::Conflict)?;
        if current.revision != observation.sandbox.revision {
            return Ok(Publication::Superseded);
        }
        let mut next = current.clone();
        let runtime = next.runtime.clone().unwrap();
        next.record_runtime_boot(
            &runtime,
            observation.status,
            rfc3339_at(observation.observed_at),
        )
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        if next == current {
            return Ok(Publication::AlreadyObserved);
        }
        self.store.save_sandbox(current.revision, next).await?;
        Ok(Publication::Published)
    }

    fn wake_sandbox(&self, id: &SandboxId) {
        self.wakes.lock().unwrap().push(id.clone());
    }
}

async fn settle() {
    for _ in 0..40 {
        tokio::task::yield_now().await;
    }
}

#[tokio::test(start_paused = true)]
async fn post_runtime_update_race_with_authority_scan_recovers_on_fresh_read_and_admits_once() {
    let store = Arc::new(RaceStore::default());
    let row = retained_active(0);
    let id = row.id.clone();
    let owner = row.owner.clone();
    store.create_sandbox(row).await.unwrap();

    let target = pinned_target();
    let update_service = Arc::new(SandboxRuntimeUpdateService::new(
        store.clone(),
        target.clone(),
    ));
    let caller = Caller::new(owner, Authorization::new([Capability::UseOwnSandboxes]));

    let adapter = Arc::new(InspectAdapter::new());
    let reconciler = SandboxReconciler::new(
        store.clone(),
        adapter.clone(),
        Arc::new(SandboxPolicy::default()),
        "test".into(),
    );
    let routing = DispatchRouting::fixture();
    let view = routing.snapshot(Instant::now()).unwrap();
    let scope = view.work_scope().unwrap();
    let (_stop, shutdown) = watch::channel(false);

    // Race 1: POST /runtime-update commits right between authority scan and observed_lease.
    // Race 2: another metadata revision bump races right before publish_binding.
    let publisher = MockPublisher::new(store.clone());
    *publisher.lease_hook.lock().unwrap() = LeaseHook::QueueUpdateOnce {
        service: update_service.clone(),
        caller,
        target: target.clone(),
    };
    *publisher.publish_hook.lock().unwrap() = PublishHook::BumpRevisionOnce { id: id.clone() };

    let page = reconciler
        .recover_binding_page(&routing, &scope, None, &publisher, &shutdown)
        .await
        .unwrap();
    assert!(matches!(page, StartupPage::Settled { next: None }));
    assert_eq!(*store.queued_wakes.lock().unwrap(), [id.clone()]);
    assert_eq!(publisher.lease_count(&id), 3);
    assert_eq!(adapter.inspections.load(Ordering::SeqCst), 2);
    assert_eq!(publisher.publish_count(&id), 2);
    assert_eq!(*publisher.wakes.lock().unwrap(), [id.clone()]);
    assert!(!reconciler.binding_is_held(&id));

    // Maintenance runs immediately after the settled binding page and admits the update once.
    *reconciler.progress.lock().await = Some(Progress {
        sweep: Sweep {
            phase: Phase::PlatformSpend,
            ..Sweep::default()
        },
        ..Progress::default()
    });
    let at = SystemTime::now();
    assert!(reconciler.run_due(at).await.unwrap());
    let admitted = store.get_sandbox(&id).await.unwrap().unwrap();
    assert_eq!(admitted.status, SandboxStatus::Rotating);
    assert_eq!(
        admitted.admitted_runtime_update_target(),
        Some(target.as_str())
    );
    assert_eq!(*store.rotation_scheduled.lock().unwrap(), [id.clone()]);

    // A follow-up pass never re-admits the already-admitted rotation.
    *reconciler.progress.lock().await = Some(Progress {
        sweep: Sweep {
            phase: Phase::PlatformSpend,
            ..Sweep::default()
        },
        ..Progress::default()
    });
    assert!(reconciler.run_due(at).await.unwrap());
    assert_eq!(*store.rotation_scheduled.lock().unwrap(), [id]);
}

#[tokio::test(start_paused = true)]
async fn repeated_conflicts_on_one_sandbox_hold_only_that_sandbox_and_advance_unrelated_update() {
    let store = Arc::new(RaceStore::default());
    let target = pinned_target();
    let update_service = SandboxRuntimeUpdateService::new(store.clone(), target.clone());
    let mut rows = Vec::new();
    for index in 0..4 {
        let row = retained_active(index);
        let caller = Caller::new(
            row.owner.clone(),
            Authorization::new([Capability::UseOwnSandboxes]),
        );
        store.create_sandbox(row.clone()).await.unwrap();
        update_service
            .request(&caller, &row.id, &target)
            .await
            .unwrap();
        rows.push(row.id);
    }

    let adapter = Arc::new(InspectAdapter::new());
    let reconciler = SandboxReconciler::new(
        store.clone(),
        adapter,
        Arc::new(SandboxPolicy::default()),
        "test".into(),
    );
    let sampler = reconciler.binding_diagnostics();
    let routing = DispatchRouting::fixture();
    let view = routing.snapshot(Instant::now()).unwrap();
    let scope = view.work_scope().unwrap();
    let (_stop, shutdown) = watch::channel(false);

    let publisher = MockPublisher::new(store.clone());
    *publisher.lease_hook.lock().unwrap() = LeaseHook::AlwaysConflict(rows[0].clone());

    let page = reconciler
        .recover_binding_page(&routing, &scope, None, &publisher, &shutdown)
        .await
        .unwrap();
    assert!(matches!(page, StartupPage::Settled { next: None }));
    assert_eq!(publisher.lease_count(&rows[0]), 3);
    assert!(reconciler.binding_is_held(&rows[0]));
    assert!(!reconciler.binding_is_held(&rows[1]));
    let holds = sampler.sample().holds;
    assert_eq!(holds.len(), 1);
    assert_eq!(holds[0].sandbox_id, rows[0]);
    assert_eq!(holds[0].reason, HoldReason::Raced);

    // While rows[0] stays held in backoff, the next binding page settles without stalling.
    let second_page = reconciler
        .recover_binding_page(&routing, &scope, None, &publisher, &shutdown)
        .await
        .unwrap();
    assert!(matches!(second_page, StartupPage::Settled { next: None }));
    assert_eq!(publisher.lease_count(&rows[0]), 3);

    // Also inject a per-sandbox Conflict during Phase::ManualUpdate on rows[2].
    *store.conflict_rotation_on.lock().unwrap() = Some(rows[2].clone());
    *reconciler.progress.lock().await = Some(Progress {
        sweep: Sweep {
            phase: Phase::PlatformSpend,
            ..Sweep::default()
        },
        ..Progress::default()
    });
    let at = SystemTime::now();
    assert!(reconciler.run_due(at).await.unwrap());

    // rows[0] (held) and rows[2] (conflicted) stay Active, while rows[1] and rows[3] rotate!
    assert_eq!(
        store.get_sandbox(&rows[0]).await.unwrap().unwrap().status,
        SandboxStatus::Active
    );
    assert_eq!(
        store.get_sandbox(&rows[1]).await.unwrap().unwrap().status,
        SandboxStatus::Rotating
    );
    assert_eq!(
        store.get_sandbox(&rows[2]).await.unwrap().unwrap().status,
        SandboxStatus::Active
    );
    assert_eq!(
        store.get_sandbox(&rows[3]).await.unwrap().unwrap().status,
        SandboxStatus::Rotating
    );
}

#[tokio::test(start_paused = true)]
async fn stale_owner_cannot_dispatch_after_revision_conflict_or_placement_loss() {
    let store = Arc::new(RaceStore::default());
    let target = pinned_target();
    let update_service = SandboxRuntimeUpdateService::new(store.clone(), target.clone());
    let first = retained_active(0);
    let second = retained_active(1);
    for row in [&first, &second] {
        let caller = Caller::new(
            row.owner.clone(),
            Authorization::new([Capability::UseOwnSandboxes]),
        );
        store.create_sandbox(row.clone()).await.unwrap();
        update_service
            .request(&caller, &row.id, &target)
            .await
            .unwrap();
    }

    // (a) Placement loss during binding conflict aborts the page without retrying or publishing.
    let (router, routing) = DispatchRouting::standalone("fixture".into());
    publish_membership(&router, "fixture", 1);
    let view = routing.snapshot(Instant::now()).unwrap();
    let scope = view.work_scope().unwrap();
    let adapter = Arc::new(InspectAdapter::new());
    let reconciler = SandboxReconciler::new(
        store.clone(),
        adapter.clone(),
        Arc::new(SandboxPolicy::default()),
        "test".into(),
    );
    let (_stop, shutdown) = watch::channel(false);
    let publisher = MockPublisher::new(store.clone());
    *publisher.lease_hook.lock().unwrap() = LeaseHook::DrainRouter(router.clone());

    let page = reconciler
        .recover_binding_page(&routing, &scope, None, &publisher, &shutdown)
        .await
        .unwrap();
    assert!(matches!(page, StartupPage::AuthorityLost));
    assert_eq!(publisher.lease_count(&first.id), 1);
    assert_eq!(publisher.publish_count(&first.id), 0);
    assert!(publisher.wakes.lock().unwrap().is_empty());

    // (b) Placement loss during Phase::ManualUpdate aborts on Conflict instead of continuing.
    let (router2, routing2) = DispatchRouting::standalone("fixture".into());
    publish_membership(&router2, "fixture", 1);
    let placement_revision = routing2
        .snapshot(Instant::now())
        .unwrap()
        .placement_revision();
    let mut routed = SandboxReconciler::new(
        store.clone(),
        adapter,
        Arc::new(SandboxPolicy::default()),
        "test".into(),
    );
    routed.routing = Some(routing2);
    *routed.progress.lock().await = Some(Progress {
        placement_revision: Some(placement_revision),
        sweep: Sweep {
            phase: Phase::PlatformSpend,
            ..Sweep::default()
        },
        ..Progress::default()
    });
    *store.drain_on_rotation.lock().unwrap() = Some(router2);

    let at = SystemTime::now();
    let err = routed
        .run_due_supervised(at, &shutdown, None)
        .await
        .unwrap_err();
    assert_eq!(err, SandboxStoreError::Conflict);
    assert_eq!(*store.rotation_attempts.lock().unwrap(), [first.id.clone()]);
    assert!(store.rotation_scheduled.lock().unwrap().is_empty());
    assert_eq!(
        store.get_sandbox(&second.id).await.unwrap().unwrap().status,
        SandboxStatus::Active
    );
}

#[tokio::test(start_paused = true)]
async fn post_commit_wake_shortens_idle_wait_coalesces_bursts_and_dropped_wake_converges() {
    for resume in [false, true] {
        let (store, reconciler) = setup(1, Duration::ZERO).await;
        let wake = Arc::new(Notify::new());
        let shared = BackgroundBudget::new();
        let budget = if resume {
            shared.reserve(1).unwrap()
        } else {
            shared
        };
        let work = BackgroundWork::new(
            budget,
            "sandbox_reconciliation",
            Duration::from_secs(30),
            Duration::from_secs(15),
        );
        let reconciler = reconciler
            .with_background_work(work.clone())
            .with_background_resumption(resume)
            .with_wake(wake.clone());
        let activity = crate::worker_supervision::Workers::new().get("sandbox_reconciliation");
        let (stop, signal) = watch::channel(false);
        let scheduler = reconciler.spawn_supervised(signal, activity);

        // Initial startup sweep completes immediately at t = 0.
        settle().await;
        assert_eq!(store.keys("authority").len(), 1);

        // Still idle after 1s (< 15s periodic interval).
        tokio::time::advance(Duration::from_secs(1)).await;
        settle().await;
        assert_eq!(store.keys("authority").len(), 1);

        // A burst of post-commit wakes shortens the idle wait immediately and coalesces.
        for _ in 0..8 {
            wake.notify_one();
        }
        settle().await;
        assert_eq!(store.keys("authority").len(), 2);
        tokio::time::advance(Duration::from_millis(50)).await;
        settle().await;
        assert_eq!(store.keys("authority").len(), 2);

        // If a wake is dropped, periodic 15s discovery still converges.
        tokio::time::advance(Duration::from_secs(16)).await;
        settle().await;
        assert!(store.keys("authority").len() >= 3);

        stop.send(true).unwrap();
        scheduler.await.unwrap();
    }

    // Failure backoff is never bypassed by wake_idle().
    let backoff_work = BackgroundWork::new(
        BackgroundBudget::new(),
        "sandbox_reconciliation",
        Duration::from_secs(30),
        Duration::from_secs(15),
    );
    let failed: Result<Option<bool>, SandboxStoreError> = backoff_work
        .run_resumable(|| async { Err(SandboxStoreError::Unavailable("fixture".into())) })
        .await;
    assert!(failed.is_err());
    assert!(!backoff_work.wake_idle());

    // An unplaced routed reconciler ignores post-commit wakes without running a sweep.
    let (store, mut unplaced) = setup(1, Duration::ZERO).await;
    let (_router, routing) = DispatchRouting::standalone("fixture".into());
    unplaced.routing = Some(routing);
    let wake = Arc::new(Notify::new());
    let unplaced = unplaced.with_wake(wake.clone());
    let activity = crate::worker_supervision::Workers::new().get("sandbox_reconciliation");
    let (stop, signal) = watch::channel(false);
    let scheduler = unplaced.spawn_supervised(signal, activity);
    settle().await;
    wake.notify_one();
    tokio::time::advance(Duration::from_secs(1)).await;
    settle().await;
    assert!(store.keys("authority").is_empty());
    stop.send(true).unwrap();
    scheduler.await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn authority_page_retry_budget_is_bounded_and_never_runs_orphan_cleanup_on_partial_authority()
{
    let mut sweep = Sweep {
        phase: Phase::Authority,
        scoped_binding_cursor: Some(ScopedCursor {
            placement_revision: 1,
            after: "sbx_010".into(),
        }),
        ..Sweep::default()
    };
    let leader_fence = Some(7);

    // AuthorityLost never burns retry budget or advances to maintenance.
    assert_eq!(
        sweep.apply_scoped_binding_page(StartupPage::AuthorityLost, leader_fence),
        Err(SandboxStoreError::Conflict)
    );
    assert_eq!(sweep.authority_page_retries, 0);
    assert_eq!(sweep.phase, Phase::Authority);

    // Retries below MAX_AUTHORITY_PAGE_RETRIES preserve cursor and return Conflict.
    for expected_retries in 1..MAX_AUTHORITY_PAGE_RETRIES {
        assert_eq!(
            sweep.apply_scoped_binding_page(StartupPage::Retry, leader_fence),
            Err(SandboxStoreError::Conflict)
        );
        assert_eq!(sweep.authority_page_retries, expected_retries);
        assert_eq!(sweep.phase, Phase::Authority);
        assert!(sweep.scoped_binding_cursor.is_some());
    }

    // Exhausting MAX_AUTHORITY_PAGE_RETRIES resets cursor & counter and advances to
    // Phase::PlatformSpend — NEVER Phase::OrphanInventory, even for a rank-zero leader.
    sweep
        .apply_scoped_binding_page(StartupPage::Retry, leader_fence)
        .unwrap();
    assert_eq!(sweep.authority_page_retries, 0);
    assert!(sweep.scoped_binding_cursor.is_none());
    assert_eq!(sweep.phase, Phase::PlatformSpend);
    assert!(!sweep.phase.is_orphan_scan());

    // Stepping the resulting sweep admits a queued runtime update while keeping an orphan intact.
    let (store, reconciler) = setup(0, Duration::ZERO).await;
    let target = pinned_target();
    let row = retained_active(0);
    let id = row.id.clone();
    store.create_sandbox(row.clone()).await.unwrap();
    let caller = Caller::new(
        row.owner.clone(),
        Authorization::new([Capability::UseOwnSandboxes]),
    );
    SandboxRuntimeUpdateService::new(store.clone(), target.clone())
        .request(&caller, &id, &target)
        .await
        .unwrap();
    let orphan = reconciler
        .adapter
        .provision(&SandboxSpec {
            sandbox_id: "sbx_orphan".into(),
            ..Default::default()
        })
        .await
        .unwrap();

    *reconciler.progress.lock().await = Some(Progress {
        sweep,
        ..Progress::default()
    });
    let at = SystemTime::now();
    assert!(reconciler.run_due(at).await.unwrap());

    assert_eq!(
        store.get_sandbox(&id).await.unwrap().unwrap().status,
        SandboxStatus::Rotating
    );
    let still_present = reconciler
        .adapter
        .runtime_inventory()
        .await
        .unwrap()
        .iter()
        .any(|item| item.handle == orphan);
    assert!(
        still_present,
        "partial authority must never reclaim orphans"
    );

    // By contrast, Settled { next: None } with a leader fence resets retries and enters OrphanInventory.
    let mut healthy = Sweep {
        phase: Phase::Authority,
        authority_page_retries: 2,
        ..Sweep::default()
    };
    healthy
        .apply_scoped_binding_page(StartupPage::Settled { next: None }, leader_fence)
        .unwrap();
    assert_eq!(healthy.authority_page_retries, 0);
    assert_eq!(healthy.phase, Phase::OrphanInventory);
}

#[tokio::test(start_paused = true)]
async fn repeated_revision_churn_and_lost_wake_still_admit_same_sandbox_once_on_fresh_authority() {
    let store = Arc::new(RaceStore::default());
    let target = pinned_target();
    let update_service = SandboxRuntimeUpdateService::new(store.clone(), target.clone());

    let churned = retained_active(0);
    let unrelated = retained_active(1);
    let refused = retained_active(2);
    let raced_by_peer = retained_active(3);
    for row in [&churned, &unrelated, &refused, &raced_by_peer] {
        let caller = Caller::new(
            row.owner.clone(),
            Authorization::new([Capability::UseOwnSandboxes]),
        );
        store.create_sandbox(row.clone()).await.unwrap();
        update_service
            .request(&caller, &row.id, &target)
            .await
            .unwrap();
    }
    // Simulate a lost post-commit wake: discard the queued wake notifications.
    store.queued_wakes.lock().unwrap().clear();

    let adapter = Arc::new(InspectAdapter::new());
    let reconciler = SandboxReconciler::new(
        store.clone(),
        adapter,
        Arc::new(SandboxPolicy::default()),
        "test".into(),
    );
    let sampler = reconciler.binding_diagnostics();
    let routing = DispatchRouting::fixture();
    let view = routing.snapshot(Instant::now()).unwrap();
    let scope = view.work_scope().unwrap();
    let (_stop, shutdown) = watch::channel(false);

    // Put `refused` on a non-churn refused hold to verify unverified/refused holds stay blocked.
    reconciler
        .binding_holds
        .begin(&refused, &[])
        .unwrap()
        .refused();

    // Repeated revision churn during Phase::Authority exhausts binding retries on `churned`,
    // placing it on a 30s `raced` hold while preserving orphan protection.
    let publisher = MockPublisher::new(store.clone());
    *publisher.lease_hook.lock().unwrap() = LeaseHook::ChurnRevision(churned.id.clone());
    let page = reconciler
        .recover_binding_page(&routing, &scope, None, &publisher, &shutdown)
        .await
        .unwrap();
    assert!(matches!(page, StartupPage::Settled { next: None }));
    assert_eq!(publisher.lease_count(&churned.id), 3);
    assert!(reconciler.binding_is_held(&churned.id));
    assert!(reconciler.binding_holds.allows_manual_update(&churned.id));
    assert!(reconciler.binding_is_held(&refused.id));
    assert!(!reconciler.binding_holds.allows_manual_update(&refused.id));
    assert!(reconciler
        .binding_holds
        .protects_runtime(&RuntimeObservation {
            sandbox_id: churned.id.to_string(),
            generation: 1,
            handle: RuntimeHandle::new(churned.runtime.as_ref().unwrap().runtime_id.clone()),
            image_sha256: "fixture".into(),
            spec_fingerprint: "fixture-spec".into(),
            runtime_contract: layer3_adapter::RUNTIME_CONTRACT_VERSION.to_string(),
            lifecycle: RuntimeLifecycle {
                state: "Running".into(),
                reason: None,
            },
        }));
    assert!(sampler
        .sample()
        .holds
        .iter()
        .any(|hold| hold.sandbox_id == churned.id && hold.reason == HoldReason::Raced));

    // Inject 5 consecutive revision-churn conflicts during Phase::ManualUpdate on `churned`:
    // Sweep 1 burns 3 bounded fresh-read retries and defers `churned` while `unrelated` rotates.
    // On `raced_by_peer`, another writer commits admission while returning Conflict; retry sees
    // the fresh Rotating state and never calls schedule_image_rotation a second time.
    store
        .churn_rotation_conflicts
        .lock()
        .unwrap()
        .insert(churned.id.clone(), 5);
    *store.admit_then_conflict_once.lock().unwrap() = Some(raced_by_peer.id.clone());

    let at = SystemTime::now();
    *reconciler.progress.lock().await = Some(Progress {
        sweep: Sweep {
            phase: Phase::PlatformSpend,
            ..Sweep::default()
        },
        ..Progress::default()
    });
    assert!(reconciler.run_due(at).await.unwrap());

    assert_eq!(
        store
            .get_sandbox(&churned.id)
            .await
            .unwrap()
            .unwrap()
            .status,
        SandboxStatus::Active
    );
    assert_eq!(
        store
            .get_sandbox(&unrelated.id)
            .await
            .unwrap()
            .unwrap()
            .status,
        SandboxStatus::Rotating
    );
    assert_eq!(
        store
            .get_sandbox(&refused.id)
            .await
            .unwrap()
            .unwrap()
            .status,
        SandboxStatus::Active
    );
    assert_eq!(
        store
            .get_sandbox(&raced_by_peer.id)
            .await
            .unwrap()
            .unwrap()
            .status,
        SandboxStatus::Rotating
    );
    assert_eq!(
        store
            .rotation_attempts
            .lock()
            .unwrap()
            .iter()
            .filter(|id| **id == churned.id)
            .count(),
        3
    );
    assert_eq!(
        store
            .rotation_attempts
            .lock()
            .unwrap()
            .iter()
            .filter(|id| **id == raced_by_peer.id)
            .count(),
        1
    );

    // Periodic sweep 15s later (despite the lost wake and still inside the 30s binding hold):
    // binding page stays in backoff without stalling, then Phase::ManualUpdate gives `churned`
    // another bounded opportunity (2 more conflicts + 3rd fresh-authority read succeeds once).
    tokio::time::advance(Duration::from_secs(15)).await;
    let second_page = reconciler
        .recover_binding_page(&routing, &scope, None, &publisher, &shutdown)
        .await
        .unwrap();
    assert!(matches!(second_page, StartupPage::Settled { next: None }));
    assert_eq!(publisher.lease_count(&churned.id), 3);
    assert!(reconciler.binding_is_held(&churned.id));

    *reconciler.progress.lock().await = Some(Progress {
        sweep: Sweep {
            phase: Phase::PlatformSpend,
            ..Sweep::default()
        },
        ..Progress::default()
    });
    assert!(reconciler
        .run_due(at + Duration::from_secs(15))
        .await
        .unwrap());

    let admitted = store.get_sandbox(&churned.id).await.unwrap().unwrap();
    assert_eq!(admitted.status, SandboxStatus::Rotating);
    assert_eq!(
        admitted.admitted_runtime_update_target(),
        Some(target.as_str())
    );
    assert!(reconciler.binding_is_held(&churned.id));
    assert_eq!(
        store
            .rotation_attempts
            .lock()
            .unwrap()
            .iter()
            .filter(|id| **id == churned.id)
            .count(),
        6
    );
    assert_eq!(
        store
            .rotation_scheduled
            .lock()
            .unwrap()
            .iter()
            .filter(|id| **id == churned.id)
            .count(),
        1
    );

    // A follow-up sweep never re-admits `churned`.
    *reconciler.progress.lock().await = Some(Progress {
        sweep: Sweep {
            phase: Phase::PlatformSpend,
            ..Sweep::default()
        },
        ..Progress::default()
    });
    assert!(reconciler
        .run_due(at + Duration::from_secs(30))
        .await
        .unwrap());
    assert_eq!(
        store
            .rotation_attempts
            .lock()
            .unwrap()
            .iter()
            .filter(|id| **id == churned.id)
            .count(),
        6
    );
    assert_eq!(
        store
            .rotation_scheduled
            .lock()
            .unwrap()
            .iter()
            .filter(|id| **id == churned.id)
            .count(),
        1
    );
}

#[path = "reconciliation_replaced_process_tests.rs"]
mod replaced_process;

#[tokio::test(start_paused = true)]
async fn maintenance_runtime_update_consumes_quarantine_and_only_retries_three_conflicts() {
    let store = Arc::new(RaceStore::default());
    let reconciler = SandboxReconciler::new(
        store.clone(),
        Arc::new(InspectAdapter::new()),
        Arc::new(SandboxPolicy::default()),
        "test".into(),
    );
    let now = SystemTime::now();
    let missing = SandboxId("sbx_missing".into());
    let quarantined = SandboxId("sbx_quarantined".into());
    *store.quarantined.lock().unwrap() = Some(quarantined.clone());
    assert!(!reconciler
        .reconcile_runtime_update(&missing, now)
        .await
        .unwrap());
    assert!(reconciler
        .reconcile_runtime_update(&quarantined, now)
        .await
        .unwrap());
    assert!(store.rotation_attempts.lock().unwrap().is_empty());

    let sandbox = retained_active(0);
    let target = pinned_target();
    let caller = Caller::new(
        sandbox.owner.clone(),
        Authorization::new([Capability::UseOwnSandboxes]),
    );
    store.create_sandbox(sandbox.clone()).await.unwrap();
    SandboxRuntimeUpdateService::new(store.clone(), target.clone())
        .request(&caller, &sandbox.id, &target)
        .await
        .unwrap();
    *store.conflict_rotation_on.lock().unwrap() = Some(sandbox.id.clone());
    store.maintenance_reads.lock().unwrap().clear();

    assert!(reconciler
        .reconcile_runtime_update(&sandbox.id, now)
        .await
        .unwrap());
    assert_eq!(
        *store.rotation_attempts.lock().unwrap(),
        [sandbox.id.clone(), sandbox.id.clone(), sandbox.id.clone()]
    );
    assert_eq!(
        *store.maintenance_reads.lock().unwrap(),
        [sandbox.id.clone(), sandbox.id.clone(), sandbox.id]
    );
}
